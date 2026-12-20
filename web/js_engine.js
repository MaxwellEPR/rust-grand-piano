/*
 * CONCERT — Browser Classical Grand Piano Engine (CSP-safe mirror of `piano-dsp` + `piano-wasm`).
 *
 * Unpacks the `YMC5` studio Yamaha C5 Grand Piano multi-sample bundle (30 chromatic recordings
 * across A0..C8, CC-BY 3.0 by Alexander Holm) via native `OfflineAudioContext.decodeAudioData`,
 * and renders 32-voice stereo polyphony with 4-point Catmull-Rom cubic Hermite interpolation,
 * hammer-felt dynamic velocity lowpass filtering, undamped upper treble (MIDI >= 91),
 * wool damper release, warm wooden hall Freeverb, sequencer, wait-for-note teacher, and WAV export.
 * Zero electronic keyboard / FM synth voices — all 4 voicings are pure acoustic classical pianos.
 */
(function () {
  'use strict';
  const TAU = Math.PI * 2;
  const MAX_VOICES = 32;
  const BLOCK_MAX = 8192;
  const OFF_L = 0, OFF_R = BLOCK_MAX * 4, OFF_JSON = BLOCK_MAX * 8;
  const JSON_CAP = 256 * 1024;
  const OFF_WAV = OFF_JSON + JSON_CAP;
  const ST_INACTIVE = 0, ST_HELD = 1, ST_SUST = 2, ST_REL = 3;
  const PM_STOP = 0, PM_AUTO = 1, PM_WAIT = 2;

  function hermite4(t, y0, y1, y2, y3) {
    const c0 = y1;
    const c1 = 0.5 * (y2 - y0);
    const c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
    const c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
    return ((c3 * t + c2) * t + c1) * t + c0;
  }

  class SampleBank {
    constructor() {
      this.zones = [];
      this.lut = new Uint8Array(128);
    }
    isLoaded() { return this.zones.length > 0; }
    rebuildLut() {
      if (!this.zones.length) return;
      this.zones.sort((a, b) => a.rootMidi - b.rootMidi);
      for (let m = 0; m < 128; m++) {
        let best = 0, bestDist = 999;
        for (let i = 0; i < this.zones.length; i++) {
          const d = Math.abs(m - this.zones[i].rootMidi);
          if (d < bestDist) { bestDist = d; best = i; }
        }
        this.lut[m] = best;
      }
    }
    async decodeYmc5Pack(packBytes) {
      const u8 = packBytes instanceof Uint8Array ? packBytes : new Uint8Array(packBytes);
      if (u8.byteLength < 8) return 0;
      if (u8[0] !== 0x59 || u8[1] !== 0x4d || u8[2] !== 0x43 || u8[3] !== 0x35) return 0; // "YMC5"
      const dv = new DataView(u8.buffer, u8.byteOffset, u8.byteLength);
      const count = dv.getUint32(4, true);
      const OfflineCtx = window.OfflineAudioContext || window.webkitOfflineAudioContext;
      if (!OfflineCtx) return 0;
      const decoderCtx = new OfflineCtx(2, 1, 44100);

      let cursor = 8;
      const jobs = [];
      for (let i = 0; i < count; i++) {
        if (cursor + 5 > u8.byteLength) break;
        const rootMidi = u8[cursor];
        const len = dv.getUint32(cursor + 1, true);
        cursor += 5;
        if (cursor + len > u8.byteLength) break;
        const mp3Copy = u8.slice(cursor, cursor + len).buffer;
        cursor += len;
        jobs.push(
          decoderCtx.decodeAudioData(mp3Copy).then((audioBuf) => {
            const ch0 = audioBuf.getChannelData(0);
            const ch1 = audioBuf.numberOfChannels > 1 ? audioBuf.getChannelData(1) : ch0;
            const n = ch0.length;
            let onset = 0;
            for (let k = 0; k < n; k++) {
              if (Math.abs(ch0[k]) > 0.0028 || Math.abs(ch1[k]) > 0.0028) { onset = k; break; }
            }
            const start = Math.max(0, onset - 10);
            const left = ch0.slice(start);
            const right = ch1.slice(start);
            const ramp = Math.min(10, left.length);
            for (let r = 0; r < ramp; r++) {
              const g = r / ramp;
              left[r] *= g; right[r] *= g;
            }
            return { rootMidi, sampleRate: audioBuf.sampleRate, left, right };
          }).catch(() => null)
        );
      }
      const results = await Promise.all(jobs);
      this.zones = results.filter(Boolean);
      this.rebuildLut();
      return this.zones.length;
    }
  }

  class Voice {
    constructor() {
      this.state = ST_INACTIVE;
      this.logical = 60;
      this.sounded = 60;
      this.age = 0;
      this.useSampler = false;
      this.zoneIdx = 0;
      this.pos = 0;
      this.step = 1;
      this.voiceGain = 0.85;
      this.width = 1.0;
      this.panL = 1.0;
      this.panR = 1.0;
      this.lpAlpha = 1.0;
      this.lp1L = 0; this.lp2L = 0; this.lp1R = 0; this.lp2R = 0;
      this.hpAlpha = 0.0;
      this.hpL = 0; this.hpR = 0;
      this.att = 0; this.attInc = 0.05;
      this.relEnv = 1; this.relMul = 0.999;
      this.modes = [];
    }

    trigger(logical, sounded, vel, inst, sr, bank) {
      this.state = ST_HELD;
      this.logical = logical;
      this.sounded = sounded;
      this.age = 0;
      const v = Math.max(0.08, Math.min(1.0, vel));

      const attSec = inst === 2 ? 0.0028 : 0.0006;
      this.att = 0;
      this.attInc = 1 / Math.max(1, attSec * sr);
      this.relEnv = 1;

      const keyNorm = Math.max(0, Math.min(1, (sounded - 21) / 87));
      const baseRelTau = 0.072 - 0.022 * keyNorm;
      const relTau = inst === 3 ? baseRelTau * 0.78 : (inst === 1 ? baseRelTau * 1.08 : baseRelTau);
      this.relMul = Math.exp(-1 / (relTau * sr));

      this.lp1L = 0; this.lp2L = 0; this.lp1R = 0; this.lp2R = 0;
      this.hpL = 0; this.hpR = 0;

      let cutoff;
      if (inst === 1) cutoff = Math.min(sr * 0.46, 1900 + 19500 * Math.pow(v, 1.35));
      else if (inst === 2) cutoff = Math.min(sr * 0.42, 900 + 4500 * Math.pow(v, 1.50));
      else if (inst === 3) cutoff = Math.min(sr * 0.46, 1850 + 18800 * Math.pow(v, 1.40));
      else cutoff = Math.min(sr * 0.45, 1450 + 18500 * Math.pow(v, 1.55));
      this.lpAlpha = Math.max(0.02, Math.min(1.0, 1 - Math.exp(-TAU * cutoff / sr)));
      this.hpAlpha = inst === 3 ? Math.min(0.25, 1 - Math.exp(-TAU * 62 / sr)) : 0.0;

      const pan = Math.max(-0.28, Math.min(0.28, ((sounded - 60) / 42) * 0.22));
      this.panL = Math.max(0.7, Math.min(1.25, 1 - pan));
      this.panR = Math.max(0.7, Math.min(1.25, 1 + pan));
      this.width = inst === 1 ? 1.18 : (inst === 2 ? 0.72 : (inst === 3 ? 0.95 : 1.0));

      if (bank && bank.isLoaded()) {
        const zIdx = bank.lut[Math.min(127, sounded)];
        const zone = bank.zones[zIdx];
        const ratio = Math.pow(2, (sounded - zone.rootMidi) / 12);
        this.useSampler = true;
        this.zoneIdx = zIdx;
        this.pos = 0.0;
        this.step = (zone.sampleRate / sr) * ratio;
        const trim = inst === 1 ? 0.96 : (inst === 2 ? 1.02 : (inst === 3 ? 0.90 : 0.92));
        this.voiceGain = trim * (0.14 + 0.86 * Math.pow(v, 1.28));
        return;
      }

      // Acoustic stiff-string fallback (only if sample pack hasn't loaded)
      this.useSampler = false;
      this.modes = [];
      const f0 = 440 * Math.pow(2, (sounded - 69) / 12);
      const key = Math.max(0, sounded - 21);
      const B = Math.min(0.004, 0.000036 * Math.exp(0.052 * key));
      const tauAfter = 8.5 * Math.exp(-0.042 * key) + 0.35;
      const fc = Math.min(9500, Math.max(700, f0 * (3.5 + 14.0 * Math.pow(v, 1.5))));
      const maxF = Math.min(sr * 0.43, 13500);
      let energy = 0;
      const parts = [];
      for (let k = 1; k <= 36; k++) {
        const fk = f0 * k * Math.sqrt(1 + B * k * k);
        if (fk >= maxF) break;
        const comb = Math.max(0.05, Math.abs(Math.sin(Math.PI * k / 8.3)));
        const roll = 1 / Math.sqrt(1 + Math.pow(fk / fc, 4));
        const a = comb * Math.pow(k, -0.9) * roll;
        const tk = (tauAfter / (1 + Math.pow(fk / 2600, 1.35) + 0.05 * (k - 1))) * 0.45;
        parts.push([fk, a, tk]);
        energy += a * a;
      }
      const norm = 0.26 * Math.pow(v, 1.15) / Math.max(1e-6, Math.sqrt(energy));
      for (const p of parts) {
        const w = TAU * p[0] / sr, d = Math.exp(-1 / (Math.max(0.015, p[2]) * sr));
        this.modes.push({ re: p[1] * norm, im: 0, sr_: d * Math.cos(w), si: d * Math.sin(w) });
      }
      this.voiceGain = 1.0;
    }

    release(pedal) {
      if (this.state === ST_INACTIVE) return;
      // Top 18 strings of a real grand piano (MIDI >= 91) have no dampers
      if (this.useSampler && this.sounded >= 91) return;
      if (pedal) {
        if (this.state === ST_HELD) this.state = ST_SUST;
      } else {
        this.state = ST_REL;
      }
    }

    steal(sr) {
      this.state = ST_REL;
      this.relMul = Math.exp(-1 / (0.018 * sr));
    }

    tick(bank) {
      this.age++;
      if (this.att < 1) this.att = Math.min(1, this.att + this.attInc);
      if (this.state === ST_REL) {
        this.relEnv *= this.relMul;
        if (this.relEnv < 0.00012) {
          this.state = ST_INACTIVE;
          return [0, 0];
        }
      }
      const env = this.att * this.relEnv * this.voiceGain;

      if (this.useSampler) {
        const zone = bank.zones[this.zoneIdx];
        if (!zone) { this.state = ST_INACTIVE; return [0, 0]; }
        const len = zone.left.length;
        const idx = this.pos | 0;
        if (idx + 1 >= len) { this.state = ST_INACTIVE; return [0, 0]; }
        const frac = this.pos - idx;
        const i0 = idx > 0 ? idx - 1 : 0;
        const i2 = idx + 1;
        const i3 = idx + 2 < len ? idx + 2 : len - 1;
        const rawL = hermite4(frac, zone.left[i0], zone.left[idx], zone.left[i2], zone.left[i3]);
        const rawR = hermite4(frac, zone.right[i0], zone.right[idx], zone.right[i2], zone.right[i3]);
        this.pos += this.step;

        const a = this.lpAlpha;
        this.lp1L += a * (rawL - this.lp1L);
        this.lp2L += a * (this.lp1L - this.lp2L);
        this.lp1R += a * (rawR - this.lp1R);
        this.lp2R += a * (this.lp1R - this.lp2R);
        let l = this.lp2L, r = this.lp2R;

        if (this.hpAlpha > 0) {
          this.hpL += this.hpAlpha * (l - this.hpL);
          this.hpR += this.hpAlpha * (r - this.hpR);
          l -= this.hpL; r -= this.hpR;
        }
        const mid = (l + r) * 0.5;
        const side = (l - r) * 0.5 * this.width;
        return [(mid + side) * env * this.panL, (mid - side) * env * this.panR];
      }

      let s = 0;
      for (let i = 0; i < this.modes.length; i++) {
        const m = this.modes[i];
        const re = m.re * m.sr_ - m.im * m.si;
        m.im = m.re * m.si + m.im * m.sr_;
        m.re = re;
        s += m.im;
      }
      const out = s * env * 0.7;
      return [out * this.panL, out * this.panR];
    }

    checkSilence() {
      if (this.state === ST_INACTIVE || this.useSampler) return;
      if (this.age > 48000 && (this.age & 255) === 0) {
        let e = 0;
        for (const m of this.modes) e += Math.abs(m.re) + Math.abs(m.im);
        if (e < 0.00008) this.state = ST_INACTIVE;
      }
    }
  }

  class Comb {
    constructor(n) { this.b = new Float32Array(Math.max(64, n)); this.i = 0; this.f = 0; }
    p(x, fb, d1, d2) {
      const o = this.b[this.i];
      this.f = o * d2 + this.f * d1;
      this.b[this.i] = x + this.f * fb;
      this.i = (this.i + 1) % this.b.length;
      return o;
    }
  }
  class Allpass {
    constructor(n) { this.b = new Float32Array(Math.max(32, n)); this.i = 0; }
    p(x) { const bo = this.b[this.i]; this.b[this.i] = x + bo * 0.5; this.i = (this.i + 1) % this.b.length; return bo - x; }
  }
  class Freeverb {
    constructor(sr) {
      const sc = sr / 44100, CL = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617], AL = [556, 441, 341, 225], SP = 23;
      this.cl = CL.map(n => new Comb(Math.round(n * sc))); this.cr = CL.map(n => new Comb(Math.round((n + SP) * sc)));
      this.al = AL.map(n => new Allpass(Math.round(n * sc))); this.ar = AL.map(n => new Allpass(Math.round((n + SP) * sc)));
      this.mix = 0.18; this.fb = 0.835; this.d1 = 0.48; this.d2 = 0.52;
    }
    setPedal(d) { this.fb = d ? 0.875 : 0.835; }
    p(l, r) {
      if (this.mix <= 0.001) return [l, r];
      const inp = (l + r) * 0.016; let ol = 0, or = 0;
      for (let k = 0; k < 8; k++) { ol += this.cl[k].p(inp, this.fb, this.d1, this.d2); or += this.cr[k].p(inp, this.fb, this.d1, this.d2); }
      for (let k = 0; k < 4; k++) { ol = this.al[k].p(ol); or = this.ar[k].p(or); }
      const wet = this.mix, dry = 1 - wet * 0.24;
      const wl = ol * 0.92 + or * 0.08, wr = or * 0.92 + ol * 0.08;
      return [l * dry + wl * wet * 1.45, r * dry + wr * wet * 1.45];
    }
  }

  function softLimit(x) { const a = Math.abs(x); return a <= 0.75 ? x : Math.sign(x) * (0.75 + 0.25 * Math.tanh((a - 0.75) * 2.5)); }

  class JsPianoShim {
    constructor() {
      const data = window.__CONCERT_REPERTOIRE__ || { list: [], songs: [] };
      this._list = data.list;
      this._songs = data.songs.map(s => ({ bpm: s.bpm, total: s.totalBeats, notes: s.notes.map(n => ({ start: n[0], dur: n[1], midi: n[2], vel: n[3], rh: !!n[4] })) }));
      this._songJson = data.songs.map(s => JSON.stringify(s));
      this.bank = new SampleBank();
      this.memory = { buffer: new ArrayBuffer(OFF_WAV + 1024) };
      this.piano_init(48000);
    }
    async loadYmc5Pack(packBytes) {
      return this.bank.decodeYmc5Pack(packBytes);
    }
    piano_loaded_zones() { return this.bank.zones.length; }
    _ensureMem(bytes) {
      if (this.memory.buffer.byteLength < bytes) {
        const nb = new ArrayBuffer(Math.ceil(bytes * 1.5));
        new Uint8Array(nb).set(new Uint8Array(this.memory.buffer));
        this.memory.buffer = nb;
      }
    }
    piano_init(sr) {
      this.sr = Math.max(8000, Math.min(192000, sr));
      this.voices = Array.from({ length: MAX_VOICES }, () => new Voice());
      this.reverb = new Freeverb(this.sr);
      this.inst = 0; this.volume = 0.86; this.transpose = 0; this.pedal = false;
      this.userMask = 0n; this.seqMask = 0n; this.waitMask = 0n;
      this.songId = 0; this.mode = PM_STOP; this.beat = 0; this.bpm = this._songs[0] ? this._songs[0].bpm : 80;
      this.nextIdx = 0; this.releases = [];
      this.metro = false; this.mPhase = 0; this.mBeat = 0; this.mEnv = 0; this.mPh = 0; this.mInc = 0;
      this.rec = false; this.recL = []; this.recR = []; this.recN = 0;
    }
    _bit(m) { return 1n << BigInt(m); }
    piano_note_on(midi, vel) {
      if (midi >= 128) return;
      this.userMask |= this._bit(midi);
      this._trigger(midi, vel);
      if (this.mode === PM_WAIT && this.waitMask !== 0n) this.waitMask &= ~this._bit(midi);
    }
    piano_note_off(midi) { if (midi >= 128) return; this.userMask &= ~this._bit(midi); this._release(midi); }
    _trigger(logical, vel) {
      const sounded = Math.max(21, Math.min(108, logical + this.transpose));
      for (const v of this.voices) if (v.state !== ST_INACTIVE && v.logical === logical) v.steal(this.sr);
      let slot = this.voices.findIndex(v => v.state === ST_INACTIVE);
      if (slot < 0) {
        let best = -1; slot = 0;
        this.voices.forEach((v, i) => { const p = (v.state === ST_REL ? 2e6 : v.state === ST_SUST ? 1e6 : 0) + v.age; if (p > best) { best = p; slot = i; } });
      }
      this.voices[slot].trigger(logical, sounded, vel, this.inst, this.sr, this.bank);
    }
    _release(logical) {
      if (((this.userMask | this.seqMask) & this._bit(logical)) !== 0n) return;
      for (const v of this.voices) if (v.logical === logical && v.state === ST_HELD) v.release(this.pedal);
    }
    piano_set_pedal(d) {
      this.pedal = !!d; this.reverb.setPedal(this.pedal);
      if (!this.pedal) for (const v of this.voices) if (v.state === ST_SUST) v.release(false);
    }
    piano_set_instrument(id) { this.inst = id >= 0 && id <= 3 ? id : 0; }
    piano_set_volume(v) { this.volume = v; }
    piano_set_reverb(m) { this.reverb.mix = Math.max(0, Math.min(1, m)); }
    piano_set_transpose(s) { this.transpose = s | 0; }
    piano_set_bpm(b) { this.bpm = Math.max(20, Math.min(300, b)); }
    piano_get_bpm() { return this.bpm; }
    piano_set_metronome(e) { this.metro = !!e; }
    piano_panic() { this.userMask = 0n; this.seqMask = 0n; this.releases = []; for (const v of this.voices) if (v.state !== ST_INACTIVE) v.steal(this.sr); }
    _stopSeq() {
      const prev = this.seqMask; this.seqMask = 0n; this.releases = [];
      for (let m = 0; m < 128; m++) if (prev & this._bit(m)) this._release(m);
    }
    piano_load_song(id, mode) {
      this._stopSeq();
      if (id < this._songs.length) { this.songId = id; this.bpm = this._songs[id].bpm; }
      this.beat = 0; this.nextIdx = 0; this.waitMask = 0n; this.mode = mode;
    }
    piano_set_play_mode(mode) { if (mode === PM_STOP) this._stopSeq(); this.waitMask = 0n; this.mode = mode; }
    piano_get_play_mode() { return this.mode; }
    piano_seek_beat(b) {
      this._stopSeq();
      const s = this._songs[this.songId]; const total = s ? s.total : 16;
      this.beat = Math.max(0, Math.min(total, b)); this.waitMask = 0n;
      if (s) { const i = s.notes.findIndex(n => n.start >= this.beat); this.nextIdx = i < 0 ? s.notes.length : i; }
    }
    piano_get_song_beat() { return this.beat; }
    piano_active_voices() { return this.voices.filter(v => v.state !== ST_INACTIVE).length; }
    _word(mask, w) { return Number((mask >> BigInt(w * 32)) & 0xffffffffn) >>> 0; }
    piano_depressed_mask_word(w) { return this._word(this.userMask | this.seqMask, w); }
    piano_waiting_mask_word(w) { return this.mode === PM_WAIT ? this._word(this.waitMask, w) : 0; }
    _advance(frames) {
      const song = this._songs[this.songId];
      if (this.mode === PM_STOP || !song) return;
      if (this.mode === PM_WAIT && this.waitMask !== 0n) return;
      const next = this.beat + (frames / this.sr) * Math.max(0.2, this.bpm / 60);
      const expired = [];
      this.releases = this.releases.filter(r => { if (r[1] <= next) { expired.push(r[0]); return false; } return true; });
      for (const m of expired) if (!this.releases.some(r => r[0] === m)) { this.seqMask &= ~this._bit(m); this._release(m); }
      const fire = []; let waitBeat = null;
      while (this.nextIdx < song.notes.length) {
        const ev = song.notes[this.nextIdx];
        if (ev.start > next) break;
        if (this.mode === PM_WAIT && ev.rh) {
          const bit = this._bit(ev.midi);
          if ((this.userMask & bit) === 0n) {
            if (waitBeat === null) waitBeat = ev.start;
            if (Math.abs(ev.start - waitBeat) < 0.06) { this.waitMask |= bit; this.nextIdx++; continue; }
            break;
          }
          this.nextIdx++; continue;
        }
        fire.push(ev); this.nextIdx++;
      }
      for (const ev of fire) { this.seqMask |= this._bit(ev.midi); this.releases.push([ev.midi, ev.start + ev.dur]); this._trigger(ev.midi, ev.vel); }
      if (waitBeat !== null) { this.beat = waitBeat; return; }
      this.beat = next;
      if (this.beat >= song.total) { this._stopSeq(); this.beat = 0; this.nextIdx = 0; }
    }
    piano_render(frames) {
      frames = Math.min(frames, BLOCK_MAX);
      this._advance(frames);
      const L = new Float32Array(this.memory.buffer, OFF_L, frames), R = new Float32Array(this.memory.buffer, OFF_R, frames);
      const bps = (this.bpm / 60) / this.sr, mDecay = Math.exp(-1 / (0.016 * this.sr));
      const active = this.voices.filter(v => v.state !== ST_INACTIVE);
      for (let i = 0; i < frames; i++) {
        let l = 0, r = 0;
        for (let k = 0; k < active.length; k++) {
          if (active[k].state !== ST_INACTIVE) {
            const o = active[k].tick(this.bank);
            l += o[0]; r += o[1];
          }
        }
        if (this.metro) {
          this.mPhase += bps;
          if (this.mPhase >= 1) {
            this.mPhase -= 1; const down = this.mBeat % 4 === 0; this.mBeat++;
            this.mInc = TAU * (down ? 1180 : 830) / this.sr; this.mPh = 0; this.mEnv = down ? 0.19 : 0.11;
          }
          if (this.mEnv > 2e-4) { const c = Math.sin(this.mPh) * this.mEnv; this.mPh += this.mInc; this.mEnv *= mDecay; l += c; r += c; }
        }
        const o = this.reverb.p(l, r);
        L[i] = softLimit(o[0] * this.volume); R[i] = softLimit(o[1] * this.volume);
      }
      for (const v of active) v.checkSilence();
      if (this.rec) { this.recL.push(L.slice()); this.recR.push(R.slice()); this.recN += frames; }
      return frames;
    }
    piano_left_ptr() { return OFF_L; }
    piano_right_ptr() { return OFF_R; }
    _writeJson(str) {
      const bytes = new TextEncoder().encode(str);
      new Uint8Array(this.memory.buffer, OFF_JSON, Math.min(bytes.length, JSON_CAP)).set(bytes.subarray(0, JSON_CAP));
      return Math.min(bytes.length, JSON_CAP);
    }
    piano_prepare_repertoire_json() { return this._writeJson(JSON.stringify(this._list)); }
    piano_prepare_song_json(id) { return this._writeJson(this._songJson[id] || '{"notes":[]}'); }
    piano_json_ptr() { return OFF_JSON; }
    piano_start_recording() { this.rec = true; this.recL = []; this.recR = []; this.recN = 0; }
    piano_is_recording() { return this.rec ? 1 : 0; }
    piano_recorded_sec() { return this.recN / this.sr; }
    piano_stop_recording() {
      this.rec = false;
      const n = this.recN, len = 44 + n * 4;
      this._ensureMem(OFF_WAV + len);
      const dv = new DataView(this.memory.buffer, OFF_WAV, len);
      const w4 = (o, s) => { for (let i = 0; i < 4; i++) dv.setUint8(o + i, s.charCodeAt(i)); };
      w4(0, 'RIFF'); dv.setUint32(4, 36 + n * 4, true); w4(8, 'WAVE'); w4(12, 'fmt ');
      dv.setUint32(16, 16, true); dv.setUint16(20, 1, true); dv.setUint16(22, 2, true);
      dv.setUint32(24, this.sr, true); dv.setUint32(28, this.sr * 4, true); dv.setUint16(32, 4, true); dv.setUint16(34, 16, true);
      w4(36, 'data'); dv.setUint32(40, n * 4, true);
      let o = 44;
      for (let b = 0; b < this.recL.length; b++) {
        const l = this.recL[b], r = this.recR[b];
        for (let i = 0; i < l.length; i++) {
          dv.setInt16(o, Math.max(-1, Math.min(1, l[i])) * 32767, true);
          dv.setInt16(o + 2, Math.max(-1, Math.min(1, r[i])) * 32767, true); o += 4;
        }
      }
      this.recL = []; this.recR = [];
      return len;
    }
    piano_wav_ptr() { return OFF_WAV; }
  }

  window.JsPianoShim = JsPianoShim;
})();
