/**
 * CONCERT // Rust Physical-Modeling Grand Piano Studio Frontend
 * Connects to:
 *  1) Native Rust `cpal` Low-Latency OS Audio (`/api/mode` -> `nativeAudio: true`) on Desktop, OR
 *  2) Compiled Rust WebAssembly `piano_wasm.wasm` zero-copy planar DSP in Browser / PWA!
 */

const NOTE_NAMES = ['C', 'C#', 'D', 'D#', 'E', 'F', 'F#', 'G', 'G#', 'A', 'A#', 'B'];
const BLACK_SEMITONES = new Set([1, 3, 6, 8, 10]);

export function isBlack(midi) {
  return BLACK_SEMITONES.has(midi % 12);
}

export function midiName(midi) {
  return `${NOTE_NAMES[midi % 12]}${Math.floor(midi / 12) - 1}`;
}

// 2-Row Polyphonic Computer Keyboard Mapping (offsets from baseMidi, default C3=48)
const KEYBOARD_OFFSETS = {
  // Lower Row: Left-Hand Bass & Chords (C3 .. E4)
  KeyZ: 0,
  KeyS: 1,
  KeyX: 2,
  KeyD: 3,
  KeyC: 4,
  KeyV: 5,
  KeyG: 6,
  KeyB: 7,
  KeyH: 8,
  KeyN: 9,
  KeyJ: 10,
  KeyM: 11,
  Comma: 12,
  KeyL: 13,
  Period: 14,
  Semicolon: 15,
  Slash: 16,
  // Upper Row: Right-Hand Melody & Harmonies (C4 .. G5)
  KeyQ: 12,
  Digit2: 13,
  KeyW: 14,
  Digit3: 15,
  KeyE: 16,
  KeyR: 17,
  Digit5: 18,
  KeyT: 19,
  Digit6: 20,
  KeyY: 21,
  Digit7: 22,
  KeyU: 23,
  KeyI: 24,
  Digit9: 25,
  KeyO: 26,
  Digit0: 27,
  KeyP: 28,
  BracketLeft: 29,
  Equal: 30,
  BracketRight: 31
};

const SHORTCUT_LABELS = {
  0: 'Z',
  1: 'S',
  2: 'X',
  3: 'D',
  4: 'C',
  5: 'V',
  6: 'G',
  7: 'B',
  8: 'H',
  9: 'N',
  10: 'J',
  11: 'M',
  12: 'Q',
  13: '2',
  14: 'W',
  15: '3',
  16: 'E',
  17: 'R',
  18: '5',
  19: 'T',
  20: '6',
  21: 'Y',
  22: '7',
  23: 'U',
  24: 'I',
  25: '9',
  26: 'O',
  27: '0',
  28: 'P',
  29: '[',
  30: '=',
  31: ']'
};

/**
 * Compute authentic Steinway key geometry in normalized [0..1] width fractions
 * Shared identically by the 3D DOM Keybed and the 60fps Waterfall Canvas!
 */
function computeKeyGeometry(startMidi, endMidi) {
  const whites = [];
  for (let m = startMidi; m <= endMidi; m++) {
    if (!isBlack(m)) whites.push(m);
  }
  const numWhite = Math.max(1, whites.length);
  const wWidth = 1 / numWhite;
  const bWidth = wWidth * 0.62;

  const map = new Map();
  let wIdx = 0;
  for (let m = startMidi; m <= endMidi; m++) {
    if (!isBlack(m)) {
      map.set(m, { midi: m, black: false, left: wIdx * wWidth, width: wWidth });
      wIdx++;
    } else {
      const seam = wIdx * wWidth;
      const semi = m % 12;
      const shift =
        semi === 1
          ? 0.57
          : semi === 3
          ? 0.43
          : semi === 6
          ? 0.58
          : semi === 8
          ? 0.5
          : 0.42;
      map.set(m, { midi: m, black: true, left: seam - bWidth * shift, width: bWidth });
    }
  }
  return map;
}

class RustPianoBridge {
  constructor() {
    this.isNativeDesktop = false;
    this.wasm = null;
    this.audioCtx = null;
    this.scriptNode = null;
    this.analyser = null;
    this.waveData = new Uint8Array(128);
    this.decoder = new TextDecoder();

    this._inst = 0;
    this._rev = 0.18;
    this._bpm = 76;
    this._metro = false;

    this.cachedState = {
      voices: 0,
      beat: 0,
      mode: 0,
      bpm: 76,
      rec: false,
      recSec: 0,
      dep: [0, 0, 0, 0],
      wait: [0, 0, 0, 0]
    };
  }

  async _loadSamplePackBytes() {
    if (window.__SALAMANDER_PAK_B64__) {
      const b64 = window.__SALAMANDER_PAK_B64__;
      window.__SALAMANDER_PAK_B64__ = null;
      const bin = atob(b64);
      const u8 = new Uint8Array(bin.length);
      for (let i = 0; i < bin.length; i++) u8[i] = bin.charCodeAt(i);
      return u8;
    }
    try {
      const resp = await fetch('./salamander_c5.pak');
      if (resp.ok) return new Uint8Array(await resp.arrayBuffer());
    } catch (_) {}
    return null;
  }

  async init() {
    // 1. Probe if served by `piano-desktop` with active native `cpal` OS soundcard
    try {
      const res = await fetch('/api/mode', { cache: 'no-store' });
      if (res.ok) {
        const info = await res.json();
        if (info && info.nativeAudio) {
          this.isNativeDesktop = true;
          this._startNativeStatePoller();
          return { mode: 'native', zones: 30, midiDevice: info.midiDevice || '' };
        }
      }
    } catch (_) {
      // Static web or standalone mode -> proceed to Rust WebAssembly DSP
    }

    const packBytes = await this._loadSamplePackBytes();
    this.rawPackBytes = packBytes;

    // 2. Load compiled Rust `piano_wasm.wasm` module + Yamaha C5 sample pack
    try {
      const wasmResp = await fetch('./piano_wasm.wasm');
      const wasmBytes = await wasmResp.arrayBuffer();
      this.rawWasmBytes = new Uint8Array(wasmBytes);
      const { instance } = await WebAssembly.instantiate(wasmBytes, {});
      this.wasm = instance.exports;
      this.wasm.piano_init(48000.0);
      let zones = 0;
      if (packBytes && this.wasm.piano_alloc_pack && this.wasm.piano_load_pack) {
        const ptr = this.wasm.piano_alloc_pack(packBytes.byteLength);
        new Uint8Array(this.wasm.memory.buffer, ptr, packBytes.byteLength).set(packBytes);
        zones = this.wasm.piano_load_pack();
      }
      return { mode: 'wasm', zones, midiDevice: '' };
    } catch (err) {
      // 3. Sandboxed hosts (CSP without 'wasm-unsafe-eval') -> browser native MP3 decode + Yamaha C5 sampler
      console.warn('[CONCERT] WebAssembly unavailable, using browser Yamaha C5 sampler:', err);
      if (!window.JsPianoShim) throw err;
      this.wasm = new window.JsPianoShim();
      this.wasm.piano_init(48000.0);
      let zones = 0;
      if (packBytes && this.wasm.loadYmc5Pack) {
        zones = await this.wasm.loadYmc5Pack(packBytes);
      }
      return { mode: 'js', zones, midiDevice: '' };
    }
  }

  ensureWebAudioStarted() {
    if (this.isNativeDesktop || !this.wasm) return;
    if (this.audioCtx) {
      if (this.audioCtx.state === 'suspended') this.audioCtx.resume();
      return;
    }

    const AudioCtx = window.AudioContext || window.webkitAudioContext;
    if (!AudioCtx) return;

    this.audioCtx = new AudioCtx();
    const sr = this.audioCtx.sampleRate;
    if (Math.abs(sr - 48000) > 100) {
      this.wasm.piano_init(sr);
      this.wasm.piano_set_instrument(this._inst);
      this.wasm.piano_set_reverb(this._rev);
      this.wasm.piano_set_bpm(this._bpm);
      this.wasm.piano_set_metronome(this._metro ? 1 : 0);
    }

    this.analyser = this.audioCtx.createAnalyser();
    this.analyser.fftSize = 256;
    this.waveData = new Uint8Array(this.analyser.frequencyBinCount);

    // Low-latency 1024-sample stereo streaming directly from Rust Wasm linear memory
    const blockSize = 1024;
    this.scriptNode = this.audioCtx.createScriptProcessor(blockSize, 0, 2);
    this.scriptNode.onaudioprocess = (ev) => {
      const outL = ev.outputBuffer.getChannelData(0);
      const outR = ev.outputBuffer.getChannelData(1);
      const n = this.wasm.piano_render(outL.length);
      const ptrL = this.wasm.piano_left_ptr();
      const ptrR = this.wasm.piano_right_ptr();
      const memBuf = this.wasm.memory.buffer;
      outL.set(new Float32Array(memBuf, ptrL, n));
      outR.set(new Float32Array(memBuf, ptrR, n));
    };

    this.scriptNode.connect(this.analyser);
    this.analyser.connect(this.audioCtx.destination);
    if (this.audioCtx.state === 'suspended') this.audioCtx.resume();
  }

  _startNativeStatePoller() {
    const poll = async () => {
      if (!this.isNativeDesktop) return;
      try {
        const res = await fetch('/api/state', { cache: 'no-store' });
        if (res.ok) {
          this.cachedState = await res.json();
        }
      } catch (_) {}
      setTimeout(poll, 28);
    };
    poll();
  }

  _sendNative(qs) {
    fetch(`/api/cmd?${qs}`, { cache: 'no-store' }).catch(() => {});
  }

  async getRepertoireList() {
    if (this.isNativeDesktop) {
      const r = await fetch('/api/repertoire');
      return r.json();
    }
    const len = this.wasm.piano_prepare_repertoire_json();
    const ptr = this.wasm.piano_json_ptr();
    const bytes = new Uint8Array(this.wasm.memory.buffer, ptr, len);
    return JSON.parse(this.decoder.decode(bytes));
  }

  async getSongScore(songId) {
    if (this.isNativeDesktop) {
      const r = await fetch(`/api/song?id=${songId}`);
      return r.json();
    }
    const len = this.wasm.piano_prepare_song_json(songId);
    const ptr = this.wasm.piano_json_ptr();
    const bytes = new Uint8Array(this.wasm.memory.buffer, ptr, len);
    return JSON.parse(this.decoder.decode(bytes));
  }

  noteOn(midi, velocity = 0.8) {
    this.ensureWebAudioStarted();
    if (this.isNativeDesktop) {
      this._sendNative(`op=on&m=${midi}&v=${velocity.toFixed(2)}`);
    } else if (this.wasm) {
      this.wasm.piano_note_on(midi, velocity);
    }
  }

  noteOff(midi) {
    if (this.isNativeDesktop) {
      this._sendNative(`op=off&m=${midi}`);
    } else if (this.wasm) {
      this.wasm.piano_note_off(midi);
    }
  }

  setPedal(down) {
    this.ensureWebAudioStarted();
    if (this.isNativeDesktop) {
      this._sendNative(`op=pedal&d=${down ? 1 : 0}`);
    } else if (this.wasm) {
      this.wasm.piano_set_pedal(down ? 1 : 0);
    }
  }

  setInstrument(id) {
    this._inst = id;
    this.ensureWebAudioStarted();
    if (this.isNativeDesktop) {
      this._sendNative(`op=inst&id=${id}`);
    } else if (this.wasm) {
      this.wasm.piano_set_instrument(id);
    }
  }

  setReverb(mix) {
    this._rev = mix;
    if (this.isNativeDesktop) {
      this._sendNative(`op=rev&v=${mix.toFixed(2)}`);
    } else if (this.wasm) {
      this.wasm.piano_set_reverb(mix);
    }
  }

  setBpm(bpm) {
    this._bpm = bpm;
    if (this.isNativeDesktop) {
      this._sendNative(`op=bpm&v=${bpm}`);
    } else if (this.wasm) {
      this.wasm.piano_set_bpm(bpm);
    }
  }

  setMetronome(enabled) {
    this._metro = enabled;
    this.ensureWebAudioStarted();
    if (this.isNativeDesktop) {
      this._sendNative(`op=metro&v=${enabled ? 1 : 0}`);
    } else if (this.wasm) {
      this.wasm.piano_set_metronome(enabled ? 1 : 0);
    }
  }

  loadSong(songId, mode) {
    this.ensureWebAudioStarted();
    if (this.isNativeDesktop) {
      this._sendNative(`op=load_song&id=${songId}&mode=${mode}`);
    } else if (this.wasm) {
      this.wasm.piano_load_song(songId, mode);
    }
  }

  setPlayMode(mode) {
    this.ensureWebAudioStarted();
    if (this.isNativeDesktop) {
      this._sendNative(`op=mode&v=${mode}`);
    } else if (this.wasm) {
      this.wasm.piano_set_play_mode(mode);
    }
  }

  seekBeat(beat) {
    if (this.isNativeDesktop) {
      this._sendNative(`op=seek&b=${beat.toFixed(2)}`);
    } else if (this.wasm) {
      this.wasm.piano_seek_beat(beat);
    }
  }

  startRecording() {
    this.ensureWebAudioStarted();
    if (this.isNativeDesktop) {
      this._sendNative('op=rec_start');
    } else if (this.wasm) {
      this.wasm.piano_start_recording();
    }
  }

  async stopRecordingWAV() {
    if (this.isNativeDesktop) {
      const res = await fetch('/api/stop-wav');
      return res.blob();
    }
    if (!this.wasm) return null;
    const len = this.wasm.piano_stop_recording();
    if (len <= 44) return null;
    const ptr = this.wasm.piano_wav_ptr();
    const wavCopy = new Uint8Array(this.wasm.memory.buffer, ptr, len).slice();
    return new Blob([wavCopy], { type: 'audio/wav' });
  }

  readLiveState() {
    if (this.isNativeDesktop) {
      return this.cachedState;
    }
    if (!this.wasm) return this.cachedState;
    return {
      voices: this.wasm.piano_active_voices(),
      beat: this.wasm.piano_get_song_beat(),
      mode: this.wasm.piano_get_play_mode(),
      bpm: this.wasm.piano_get_bpm(),
      rec: this.wasm.piano_is_recording() !== 0,
      recSec: this.wasm.piano_recorded_sec(),
      dep: [
        this.wasm.piano_depressed_mask_word(0) >>> 0,
        this.wasm.piano_depressed_mask_word(1) >>> 0,
        this.wasm.piano_depressed_mask_word(2) >>> 0,
        this.wasm.piano_depressed_mask_word(3) >>> 0
      ],
      wait: [
        this.wasm.piano_waiting_mask_word(0) >>> 0,
        this.wasm.piano_waiting_mask_word(1) >>> 0,
        this.wasm.piano_waiting_mask_word(2) >>> 0,
        this.wasm.piano_waiting_mask_word(3) >>> 0
      ]
    };
  }

  getWaveform() {
    if (!this.analyser) return null;
    this.analyser.getByteTimeDomainData(this.waveData);
    return this.waveData;
  }
}

function isBitSet(words, midi) {
  const w = midi >>> 5;
  const b = midi & 31;
  return ((words[w] >>> b) & 1) !== 0;
}

class ConcertPianoStudioUI {
  constructor() {
    this.bridge = new RustPianoBridge();
    this.keybedEl = document.getElementById('piano-keybed');
    this.wfCanvas = document.getElementById('waterfall-canvas');
    this.wfCtx = this.wfCanvas.getContext('2d');
    this.scopeCanvas = document.getElementById('scope-canvas');
    this.scopeCtx = this.scopeCanvas ? this.scopeCanvas.getContext('2d') : null;

    // Default responsive key range
    this.keyCount = window.innerWidth < 680 ? 25 : 49;
    this.baseOctave = 3; // Computer keyboard lower row starts at C3 (48)
    this.startMidi = 36;
    this.endMidi = 84;
    this.keyGeom = new Map();
    this.keyDomElements = new Map();

    // Interactive state
    this.pedalSpaceHeld = false;
    this.pedalLocked = false;
    this.metronomeOn = false;
    this.activeComputerKeys = new Map(); // code -> midi
    this.activePointerNotes = new Map(); // pointerId -> midi

    // Rising Free-Play Waterfall Note Bars
    this.risingBars = []; // { midi, yBottom, height, active, color }
    this.activeRisingByMidi = new Map();
    this.particles = [];

    // Repertoire & Song Score for Cascading Waterfall
    this.songs = [];
    this.currentSong = null;
    this.isSeeking = false;
    this.toastTimer = null;
    this.lastMs = performance.now();
  }

  async start() {
    const engineInfo = await this.bridge.init();
    const badgeText = document.getElementById('engine-status-text');
    if (engineInfo.mode === 'native') {
      badgeText.textContent = engineInfo.midiDevice
        ? `YAMAHA C5 · CPAL + ${engineInfo.midiDevice}`
        : 'YAMAHA C5 · RUST CPAL';
    } else if (engineInfo.mode === 'js') {
      badgeText.textContent = engineInfo.zones > 0
        ? `YAMAHA C5 · ${engineInfo.zones} 实录采样`
        : 'YAMAHA C5 · 古典原声';
    } else {
      badgeText.textContent = engineInfo.zones > 0
        ? `RUST WASM · YAMAHA C5`
        : 'RUST WASM DSP';
    }

    this.songs = await this.bridge.getRepertoireList();
    this._populateSongSelect();
    if (this.songs.length > 0) {
      this.currentSong = await this.bridge.getSongScore(0);
    }

    document.getElementById('select-key-count').value = String(this.keyCount);
    this._recomputeRangeAndBuildKeybed();
    this._bindControls();
    this._initWebMIDI();
    this._initPWAInstall();
    this._resizeWaterfall();
    window.addEventListener('resize', () => this._resizeWaterfall());

    requestAnimationFrame((ts) => this._frameLoop(ts));
  }

  _showToast(text) {
    const el = document.getElementById('studio-toast');
    if (!el) return;
    el.textContent = text;
    el.classList.add('visible');
    if (this.toastTimer) clearTimeout(this.toastTimer);
    this.toastTimer = setTimeout(() => el.classList.remove('visible'), 2400);
  }

  _populateSongSelect() {
    const sel = document.getElementById('select-song');
    sel.innerHTML = this.songs
      .map((s) => `<option value="${s.id}">${s.title}</option>`)
      .join('');
  }

  _recomputeRangeAndBuildKeybed() {
    const baseMidi = (this.baseOctave + 1) * 12; // e.g. baseOctave 3 -> C3 = 48
    if (this.keyCount === 25) {
      this.startMidi = baseMidi;
      this.endMidi = baseMidi + 24;
    } else if (this.keyCount === 37) {
      this.startMidi = Math.max(24, baseMidi);
      this.endMidi = this.startMidi + 36;
    } else if (this.keyCount === 49) {
      this.startMidi = Math.max(24, baseMidi - 12);
      this.endMidi = this.startMidi + 48;
    } else {
      this.startMidi = 36; // C2
      this.endMidi = 96; // C7
    }

    document.getElementById('val-octave').textContent = `C${this.baseOctave}`;
    this.keyGeom = computeKeyGeometry(this.startMidi, this.endMidi);
    this.keyDomElements.clear();
    this.keybedEl.innerHTML = '';

    // Map MIDI -> computer shortcut badge relative to baseMidi
    const shortcutForMidi = new Map();
    for (const [offsetStr, label] of Object.entries(SHORTCUT_LABELS)) {
      shortcutForMidi.set(baseMidi + Number(offsetStr), label);
    }

    for (let m = this.startMidi; m <= this.endMidi; m++) {
      const g = this.keyGeom.get(m);
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = `piano-key ${g.black ? 'black' : 'white'}`;
      btn.dataset.midi = String(m);
      btn.style.left = `${(g.left * 100).toFixed(4)}%`;
      btn.style.width = `${(g.width * 100).toFixed(4)}%`;
      btn.setAttribute('aria-label', midiName(m));

      const sc = shortcutForMidi.get(m);
      const showNote = m % 12 === 0 || m === this.startMidi;
      btn.innerHTML = `
        ${sc ? `<span class="key-shortcut">${sc}</span>` : ''}
        ${showNote ? `<span class="key-note">${midiName(m)}</span>` : ''}
      `;

      this.keybedEl.appendChild(btn);
      this.keyDomElements.set(m, btn);
    }
  }

  _resizeWaterfall() {
    const rect = this.wfCanvas.parentElement.getBoundingClientRect();
    const dpr = Math.min(2, window.devicePixelRatio || 1);
    this.wfCanvas.width = Math.max(300, Math.floor(rect.width * dpr));
    this.wfCanvas.height = Math.max(120, Math.floor(rect.height * dpr));
    this.wfView = { w: rect.width, h: rect.height, dpr };
  }

  _pressUserNote(midi, velocity = 0.82) {
    this.bridge.noteOn(midi, velocity);
    // Spawn rising free-play waterfall bar
    const prev = this.activeRisingByMidi.get(midi);
    if (prev) prev.active = false;
    const bar = {
      midi,
      yBottom: 0,
      height: 4,
      active: true,
      isRightHand: midi >= 60
    };
    this.risingBars.push(bar);
    this.activeRisingByMidi.set(midi, bar);

    // Subtle keybed spark particles
    const g = this.keyGeom.get(midi);
    if (g && this.wfView && this.particles.length < 70) {
      const cx = (g.left + g.width * 0.5) * this.wfView.w;
      for (let i = 0; i < 4; i++) {
        this.particles.push({
          x: cx + (Math.random() - 0.5) * 12,
          y: this.wfView.h - 2,
          vx: (Math.random() - 0.5) * 45,
          vy: -(35 + Math.random() * 65),
          life: 0.45 + Math.random() * 0.3,
          gold: midi >= 60
        });
      }
    }
  }

  _releaseUserNote(midi) {
    this.bridge.noteOff(midi);
    const bar = this.activeRisingByMidi.get(midi);
    if (bar) {
      bar.active = false;
      this.activeRisingByMidi.delete(midi);
    }
  }

  _updateSustainState() {
    const down = this.pedalSpaceHeld || this.pedalLocked;
    this.bridge.setPedal(down);
    const btn = document.getElementById('btn-sustain-pedal');
    btn.classList.toggle('active', down);
    btn.textContent = this.pedalLocked
      ? '延音已锁定 [Space]'
      : down
      ? '延音踩下 ●'
      : '延音踏板 [Space]';
  }

  _bindControls() {
    // Pointer glissando across 3D piano keybed
    this.keybedEl.addEventListener('pointerdown', (e) => {
      const keyEl = e.target.closest('.piano-key');
      if (!keyEl) return;
      e.preventDefault();
      this.keybedEl.setPointerCapture(e.pointerId);
      const midi = Number(keyEl.dataset.midi);
      // Estimate touch velocity slightly from vertical strike point on key
      const rect = keyEl.getBoundingClientRect();
      const relY = Math.max(0, Math.min(1, (e.clientY - rect.top) / rect.height));
      const vel = 0.58 + relY * 0.38;
      this.activePointerNotes.set(e.pointerId, midi);
      this._pressUserNote(midi, vel);
    });

    this.keybedEl.addEventListener('pointermove', (e) => {
      if (!this.activePointerNotes.has(e.pointerId)) return;
      const el = document.elementFromPoint(e.clientX, e.clientY);
      const keyEl = el ? el.closest('.piano-key') : null;
      if (!keyEl) return;
      const nextMidi = Number(keyEl.dataset.midi);
      const curMidi = this.activePointerNotes.get(e.pointerId);
      if (nextMidi !== curMidi) {
        this._releaseUserNote(curMidi);
        this.activePointerNotes.set(e.pointerId, nextMidi);
        this._pressUserNote(nextMidi, 0.76);
      }
    });

    const endPointer = (e) => {
      if (!this.activePointerNotes.has(e.pointerId)) return;
      const midi = this.activePointerNotes.get(e.pointerId);
      this.activePointerNotes.delete(e.pointerId);
      this._releaseUserNote(midi);
    };
    window.addEventListener('pointerup', endPointer);
    window.addEventListener('pointercancel', endPointer);

    // 2-Row Polyphonic Computer Keyboard + Sustain Pedal
    window.addEventListener('keydown', (e) => {
      if (e.target && ['INPUT', 'SELECT', 'TEXTAREA'].includes(e.target.tagName)) return;
      if (e.code === 'Space') {
        e.preventDefault();
        if (!this.pedalSpaceHeld) {
          this.pedalSpaceHeld = true;
          this._updateSustainState();
        }
        return;
      }
      if (e.repeat || e.ctrlKey || e.metaKey || e.altKey) return;

      if (e.code === 'ArrowLeft') {
        document.getElementById('btn-oct-down').click();
        return;
      }
      if (e.code === 'ArrowRight') {
        document.getElementById('btn-oct-up').click();
        return;
      }

      const offset = KEYBOARD_OFFSETS[e.code];
      if (offset !== undefined && !this.activeComputerKeys.has(e.code)) {
        e.preventDefault();
        const baseMidi = (this.baseOctave + 1) * 12;
        const midi = Math.max(21, Math.min(108, baseMidi + offset));
        this.activeComputerKeys.set(e.code, midi);
        this._pressUserNote(midi, 0.82);
      }
    });

    window.addEventListener('keyup', (e) => {
      if (e.code === 'Space') {
        this.pedalSpaceHeld = false;
        this._updateSustainState();
        return;
      }
      if (this.activeComputerKeys.has(e.code)) {
        const midi = this.activeComputerKeys.get(e.code);
        this.activeComputerKeys.delete(e.code);
        this._releaseUserNote(midi);
      }
    });

    // Instrument selector
    document.querySelectorAll('[data-inst]').forEach((btn) => {
      btn.addEventListener('click', () => {
        const id = Number(btn.dataset.inst);
        document.querySelectorAll('[data-inst]').forEach((b) => b.classList.remove('active'));
        btn.classList.add('active');
        this.bridge.setInstrument(id);
        this._showToast(`已切换音色：${btn.textContent}`);
      });
    });

    // Sustain button (click toggles pedal lock)
    document.getElementById('btn-sustain-pedal').addEventListener('click', () => {
      this.pedalLocked = !this.pedalLocked;
      this._updateSustainState();
    });

    // BPM, Metronome & Hall Reverb
    const bpmSlider = document.getElementById('slider-bpm');
    bpmSlider.addEventListener('input', () => {
      const bpm = Number(bpmSlider.value);
      document.getElementById('val-bpm').textContent = String(bpm);
      this.bridge.setBpm(bpm);
    });

    const metroBtn = document.getElementById('btn-metronome');
    metroBtn.addEventListener('click', () => {
      this.metronomeOn = !this.metronomeOn;
      metroBtn.classList.toggle('active', this.metronomeOn);
      this.bridge.setMetronome(this.metronomeOn);
    });

    const revSlider = document.getElementById('slider-reverb');
    revSlider.addEventListener('input', () => {
      const pct = Number(revSlider.value);
      document.getElementById('val-reverb').textContent = `${pct}%`;
      this.bridge.setReverb(pct / 100);
    });

    // Octave & Key Count
    document.getElementById('btn-oct-down').addEventListener('click', () => {
      this.baseOctave = Math.max(1, this.baseOctave - 1);
      this._recomputeRangeAndBuildKeybed();
    });
    document.getElementById('btn-oct-up').addEventListener('click', () => {
      this.baseOctave = Math.min(5, this.baseOctave + 1);
      this._recomputeRangeAndBuildKeybed();
    });

    document.getElementById('select-key-count').addEventListener('change', (e) => {
      this.keyCount = Number(e.target.value);
      this._recomputeRangeAndBuildKeybed();
    });

    // Key shortcut labels toggle
    const labelBtn = document.getElementById('btn-key-labels');
    labelBtn.addEventListener('click', () => {
      const hidden = this.keybedEl.classList.toggle('hide-labels');
      labelBtn.classList.toggle('active', !hidden);
    });

    // Chord Companion Strip
    const chordStrip = document.getElementById('chord-companion-strip');
    const chordToggleBtn = document.getElementById('btn-chord-strip');
    chordToggleBtn.addEventListener('click', () => {
      const hidden = chordStrip.classList.toggle('hidden');
      chordToggleBtn.classList.toggle('active', !hidden);
      setTimeout(() => this._resizeWaterfall(), 20);
    });

    document.querySelectorAll('.chord-pad-btn').forEach((pad) => {
      const notes = pad.dataset.chord.split(',').map(Number);
      const releaseChord = () => {
        if (!pad.classList.contains('playing')) return;
        pad.classList.remove('playing');
        notes.forEach((m) => this._releaseUserNote(m));
      };
      pad.addEventListener('pointerdown', (e) => {
        e.preventDefault();
        pad.setPointerCapture(e.pointerId);
        pad.classList.add('playing');
        notes.forEach((m, idx) => {
          setTimeout(() => this._pressUserNote(m, 0.72 + idx * 0.03), idx * 14);
        });
      });
      pad.addEventListener('pointerup', releaseChord);
      pad.addEventListener('pointercancel', releaseChord);
    });

    // Classical Repertoire & Waterfall Practice Controls
    const songSelect = document.getElementById('select-song');
    const autoBtn = document.getElementById('btn-auto-play');
    const waitBtn = document.getElementById('btn-wait-practice');
    const stopBtn = document.getElementById('btn-stop-song');

    const syncModeButtons = (mode) => {
      autoBtn.classList.toggle('active', mode === 1);
      waitBtn.classList.toggle('teal-active', mode === 2);
      stopBtn.style.display = mode !== 0 ? 'inline-flex' : 'none';
    };

    songSelect.addEventListener('change', async () => {
      const id = Number(songSelect.value);
      this.currentSong = await this.bridge.getSongScore(id);
      const curMode = this.bridge.readLiveState().mode;
      this.bridge.loadSong(id, curMode);
      document.getElementById('slider-bpm').value = String(Math.round(this.currentSong.bpm));
      document.getElementById('val-bpm').textContent = String(Math.round(this.currentSong.bpm));
    });

    autoBtn.addEventListener('click', async () => {
      const id = Number(songSelect.value);
      if (!this.currentSong || this.currentSong.id !== id) {
        this.currentSong = await this.bridge.getSongScore(id);
      }
      const curMode = this.bridge.readLiveState().mode;
      const nextMode = curMode === 1 ? 0 : 1;
      if (curMode === 0) {
        this.bridge.loadSong(id, nextMode);
        document.getElementById('slider-bpm').value = String(Math.round(this.currentSong.bpm));
        document.getElementById('val-bpm').textContent = String(Math.round(this.currentSong.bpm));
      } else {
        this.bridge.setPlayMode(nextMode);
      }
      syncModeButtons(nextMode);
    });

    waitBtn.addEventListener('click', async () => {
      const id = Number(songSelect.value);
      if (!this.currentSong || this.currentSong.id !== id) {
        this.currentSong = await this.bridge.getSongScore(id);
      }
      const curMode = this.bridge.readLiveState().mode;
      const nextMode = curMode === 2 ? 0 : 2;
      if (curMode === 0) {
        this.bridge.loadSong(id, nextMode);
        document.getElementById('slider-bpm').value = String(Math.round(this.currentSong.bpm));
        document.getElementById('val-bpm').textContent = String(Math.round(this.currentSong.bpm));
      } else {
        this.bridge.setPlayMode(nextMode);
      }
      syncModeButtons(nextMode);
      if (nextMode === 2) {
        this._showToast('跟弹模式：左手自动伴奏，按瀑布流提示敲击高亮琴键！');
      }
    });

    stopBtn.addEventListener('click', () => {
      this.bridge.setPlayMode(0);
      this.bridge.seekBeat(0);
      syncModeButtons(0);
    });

    const seekSlider = document.getElementById('slider-song-seek');
    seekSlider.addEventListener('pointerdown', () => {
      this.isSeeking = true;
    });
    seekSlider.addEventListener('input', () => {
      if (!this.currentSong) return;
      const beat = (Number(seekSlider.value) / 100) * this.currentSong.totalBeats;
      this.bridge.seekBeat(beat);
    });
    window.addEventListener('pointerup', () => {
      this.isSeeking = false;
    });

    // Rust 16-bit Stereo WAV Master Recorder
    const recBtn = document.getElementById('btn-rec-wav');
    recBtn.addEventListener('click', async () => {
      const st = this.bridge.readLiveState();
      if (!st.rec) {
        this.bridge.startRecording();
        recBtn.classList.add('recording');
        recBtn.textContent = '■ 00:00';
        this._showToast('Rust WAV 录音已启动，再次点击导出无损音频');
      } else {
        const blob = await this.bridge.stopRecordingWAV();
        recBtn.classList.remove('recording');
        recBtn.textContent = '● 录音';
        if (blob) {
          const url = URL.createObjectURL(blob);
          const a = document.createElement('a');
          const stamp = new Date().toISOString().slice(11, 19).replace(/:/g, '');
          a.href = url;
          a.download = `concert-rust-piano-${stamp}.wav`;
          document.body.appendChild(a);
          a.click();
          a.remove();
          setTimeout(() => URL.revokeObjectURL(url), 4000);
          this._showToast('已导出 Rust 编码 16-bit 无损立体声 WAV');
        }
      }
    });

    // One-click Complete Rust Cargo Workspace Source Code (.zip) Exporter
    const dlSrcBtn = document.getElementById('btn-dl-source');
    if (dlSrcBtn) {
      dlSrcBtn.addEventListener('click', async () => {
        try {
          this._showToast('正在打包完整 Rust 源码与 Yamaha C5 采样库…');
          let blob = null;
          if (window.__RUST_SOURCE_FILES__) {
            const enc = new TextEncoder();
            const entries = [];
            for (const [relPath, text] of Object.entries(window.__RUST_SOURCE_FILES__)) {
              entries.push({ name: `rust-grand-piano/${relPath}`, data: enc.encode(text) });
            }
            if (this.bridge.rawPackBytes) {
              entries.push({
                name: 'rust-grand-piano/assets/salamander_c5.pak',
                data: this.bridge.rawPackBytes
              });
            }
            if (this.bridge.rawWasmBytes) {
              entries.push({
                name: 'rust-grand-piano/web/piano_wasm.wasm',
                data: this.bridge.rawWasmBytes
              });
            }
            blob = buildPkZipBlob(entries);
          } else {
            const res = await fetch('./rust-grand-piano-source.zip');
            if (!res.ok) throw new Error(`HTTP ${res.status}`);
            blob = await res.blob();
          }
          const url = URL.createObjectURL(blob);
          const a = document.createElement('a');
          a.href = url;
          a.download = 'rust-grand-piano-source.zip';
          document.body.appendChild(a);
          a.click();
          a.remove();
          setTimeout(() => URL.revokeObjectURL(url), 6000);
          this._showToast('已开始下载 rust-grand-piano-source.zip');
        } catch (err) {
          console.error('[CONCERT] source zip export failed:', err);
          this._showToast(`下载失败：${err.message || err}`);
        }
      });
    }
  }

  _initWebMIDI() {
    if (!navigator.requestMIDIAccess) return;
    navigator
      .requestMIDIAccess()
      .then((access) => {
        const attachInputs = () => {
          for (const input of access.inputs.values()) {
            input.onmidimessage = (msg) => {
              const [status, d1, d2] = msg.data;
              const cmd = status & 0xf0;
              if (cmd === 0x90 && d2 > 0) {
                this._pressUserNote(d1, d2 / 127);
              } else if (cmd === 0x80 || (cmd === 0x90 && d2 === 0)) {
                this._releaseUserNote(d1);
              } else if (cmd === 0xb0 && d1 === 64) {
                this.pedalSpaceHeld = d2 >= 64;
                this._updateSustainState();
              }
            };
          }
        };
        attachInputs();
        access.onstatechange = attachInputs;
      })
      .catch(() => {});
  }

  _initPWAInstall() {
    if ('serviceWorker' in navigator && location.protocol.startsWith('http')) {
      navigator.serviceWorker.register('./sw.js').catch(() => {});
    }
    let deferredPrompt = null;
    const installBtn = document.getElementById('btn-install-pwa');
    window.addEventListener('beforeinstallprompt', (e) => {
      e.preventDefault();
      deferredPrompt = e;
      installBtn.style.display = 'inline-flex';
    });
    installBtn.addEventListener('click', async () => {
      if (!deferredPrompt) return;
      deferredPrompt.prompt();
      await deferredPrompt.userChoice;
      deferredPrompt = null;
      installBtn.style.display = 'none';
    });
  }

  _frameLoop(nowMs) {
    const dt = Math.min(0.05, (nowMs - this.lastMs) / 1000);
    this.lastMs = nowMs;

    const st = this.bridge.readLiveState();

    // 1. Update 3D DOM Keybed pressed & Wait-for-Note teacher highlights
    const waitingNames = [];
    for (const [midi, el] of this.keyDomElements.entries()) {
      const pressed = isBitSet(st.dep, midi);
      const waiting = isBitSet(st.wait, midi);
      el.classList.toggle('pressed', pressed);
      el.classList.toggle('guide-wait', waiting && !pressed);
      if (waiting) {
        const sc = el.querySelector('.key-shortcut')?.textContent;
        waitingNames.push(sc ? `${midiName(midi)} [键 ${sc}]` : midiName(midi));
      }
    }

    // Also check waiting notes outside current visible range
    if (st.mode === 2 && waitingNames.length === 0) {
      for (let m = 21; m <= 108; m++) {
        if (isBitSet(st.wait, m)) waitingNames.push(midiName(m));
      }
    }

    const promptEl = document.getElementById('wait-note-prompt');
    if (st.mode === 2 && waitingNames.length > 0) {
      promptEl.textContent = `请按下高亮琴键: ${waitingNames.join(' + ')}`;
      promptEl.classList.add('visible');
    } else {
      promptEl.classList.remove('visible');
    }

    // 2. Update HUD, Recording timer & Song Seek slider
    document.getElementById('polyphony-readout').textContent = `${st.voices} VOICES · 双排键盘: 左手 Z-M / 右手 Q-]`;

    if (st.rec) {
      const sec = Math.floor(st.recSec);
      const mm = String(Math.floor(sec / 60)).padStart(2, '0');
      const ss = String(sec % 60).padStart(2, '0');
      document.getElementById('btn-rec-wav').textContent = `■ ${mm}:${ss}`;
    }

    if (this.currentSong && !this.isSeeking) {
      const pct = Math.min(100, Math.max(0, (st.beat / Math.max(1, this.currentSong.totalBeats)) * 100));
      document.getElementById('slider-song-seek').value = pct.toFixed(1);
      document.getElementById('song-progress-text').textContent = `${String(Math.round(pct)).padStart(2, '0')}%`;
    }

    // 3. Render 60fps Waterfall Stage & Oscilloscope
    this._drawWaterfall(dt, st);
    this._drawScope(st.rec);

    requestAnimationFrame((ts) => this._frameLoop(ts));
  }

  _drawScope(isRec) {
    if (!this.scopeCtx || !this.scopeCanvas) return;
    const w = this.scopeCanvas.width;
    const h = this.scopeCanvas.height;
    this.scopeCtx.clearRect(0, 0, w, h);
    const data = this.bridge.getWaveform();
    this.scopeCtx.strokeStyle = isRec ? '#d93c32' : '#d89a36';
    this.scopeCtx.lineWidth = 1.8;
    this.scopeCtx.beginPath();
    if (!data) {
      this.scopeCtx.moveTo(0, h * 0.5);
      this.scopeCtx.lineTo(w, h * 0.5);
    } else {
      const slice = w / data.length;
      for (let i = 0; i < data.length; i++) {
        const v = (data[i] - 128) / 128;
        const y = h * 0.5 + v * (h * 0.42);
        if (i === 0) this.scopeCtx.moveTo(0, y);
        else this.scopeCtx.lineTo(i * slice, y);
      }
    }
    this.scopeCtx.stroke();
  }

  _drawWaterfall(dt, st) {
    if (!this.wfView) return;
    const ctx = this.wfCtx;
    const { w, h, dpr } = this.wfView;

    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, w, h);

    // Subtle vertical octave guide lines aligned with every 'C' key seam
    ctx.strokeStyle = 'rgba(255, 255, 255, 0.045)';
    ctx.lineWidth = 1;
    ctx.beginPath();
    for (let m = this.startMidi; m <= this.endMidi; m++) {
      if (m % 12 === 0) {
        const g = this.keyGeom.get(m);
        if (g) {
          const x = g.left * w;
          ctx.moveTo(x, 0);
          ctx.lineTo(x, h);
        }
      }
    }
    ctx.stroke();

    // A) Update & Draw Free-Play Rising Note Bars
    const riseSpeed = 135; // px/sec
    for (let i = this.risingBars.length - 1; i >= 0; i--) {
      const bar = this.risingBars[i];
      if (bar.active) {
        bar.height += riseSpeed * dt;
      } else {
        bar.yBottom += riseSpeed * dt;
      }
      if (bar.yBottom > h + 20) {
        this.risingBars.splice(i, 1);
        continue;
      }

      const g = this.keyGeom.get(bar.midi);
      if (!g) continue;
      const x = g.left * w + 1.5;
      const bw = Math.max(4, g.width * w - 3);
      const yTop = h - bar.yBottom - bar.height;

      ctx.fillStyle = bar.isRightHand ? '#df9f38' : '#28a891';
      ctx.globalAlpha = 0.86;
      roundRect(ctx, x, yTop, bw, bar.height, 4);
      ctx.fill();
    }
    ctx.globalAlpha = 1;

    // B) Draw Cascading Song Score Waterfall when AutoConcert (1) or WaitForNote (2) is active
    if (st.mode !== 0 && this.currentSong && Array.isArray(this.currentSong.notes)) {
      const lookaheadBeats = 3.6;
      const pxPerBeat = h / lookaheadBeats;
      const curBeat = st.beat;

      // Subtle horizontal measure beat lines
      const firstBeatLine = Math.ceil(curBeat);
      ctx.strokeStyle = 'rgba(255, 255, 255, 0.05)';
      ctx.beginPath();
      for (let b = firstBeatLine; b < curBeat + lookaheadBeats; b += 1) {
        const y = h - (b - curBeat) * pxPerBeat;
        ctx.moveTo(0, y);
        ctx.lineTo(w, y);
      }
      ctx.stroke();

      for (const n of this.currentSong.notes) {
        const [startB, durB, midi, _vel, rh] = n;
        const endB = startB + durB;
        if (endB < curBeat - 0.05 || startB > curBeat + lookaheadBeats) continue;

        const g = this.keyGeom.get(midi);
        if (!g) continue;

        const x = g.left * w + 1.5;
        const bw = Math.max(4, g.width * w - 3);
        const yBottom = h - Math.max(0, startB - curBeat) * pxPerBeat;
        const yTop = h - (endB - curBeat) * pxPerBeat;
        const bh = Math.max(5, yBottom - yTop);

        const hitting = startB <= curBeat + 0.03 && endB >= curBeat;
        ctx.fillStyle = rh ? (hitting ? '#f7c36a' : '#d89a36') : hitting ? '#54d9c0' : '#249c86';
        ctx.globalAlpha = hitting ? 0.96 : 0.8;
        roundRect(ctx, x, yTop, bw, bh, 4);
        ctx.fill();
      }
      ctx.globalAlpha = 1;
    }

    // C) Keybed Strike Spark Particles
    for (let i = this.particles.length - 1; i >= 0; i--) {
      const p = this.particles[i];
      p.x += p.vx * dt;
      p.y += p.vy * dt;
      p.life -= dt;
      if (p.life <= 0) {
        this.particles.splice(i, 1);
        continue;
      }
      ctx.globalAlpha = Math.max(0, p.life * 1.6);
      ctx.fillStyle = p.gold ? '#f0b654' : '#3dd1b6';
      ctx.beginPath();
      ctx.arc(p.x, p.y, 2.1, 0, Math.PI * 2);
      ctx.fill();
    }
    ctx.globalAlpha = 1;
  }
}

const ZIP_CRC_TABLE = (() => {
  const t = new Uint32Array(256);
  for (let i = 0; i < 256; i++) {
    let c = i;
    for (let k = 0; k < 8; k++) c = (c & 1) ? (0xedb88320 ^ (c >>> 1)) : (c >>> 1);
    t[i] = c >>> 0;
  }
  return t;
})();

function crc32Bytes(u8) {
  let c = 0xffffffff;
  for (let i = 0; i < u8.length; i++) {
    c = ZIP_CRC_TABLE[(c ^ u8[i]) & 0xff] ^ (c >>> 8);
  }
  return (c ^ 0xffffffff) >>> 0;
}

function buildPkZipBlob(entries) {
  const enc = new TextEncoder();
  const localParts = [];
  const centralParts = [];
  let offset = 0;

  for (const entry of entries) {
    const nameBytes = enc.encode(entry.name);
    const data = entry.data instanceof Uint8Array ? entry.data : new Uint8Array(entry.data);
    const crc = crc32Bytes(data);
    const size = data.byteLength;

    const lh = new ArrayBuffer(30 + nameBytes.length);
    const ldv = new DataView(lh);
    ldv.setUint32(0, 0x04034b50, true);
    ldv.setUint16(4, 20, true);
    ldv.setUint16(6, 0x0800, true); // UTF-8
    ldv.setUint16(8, 0, true);      // STORE
    ldv.setUint16(10, 0x6000, true);
    ldv.setUint16(12, 0x5994, true);
    ldv.setUint32(14, crc, true);
    ldv.setUint32(18, size, true);
    ldv.setUint32(22, size, true);
    ldv.setUint16(26, nameBytes.length, true);
    ldv.setUint16(28, 0, true);
    new Uint8Array(lh, 30).set(nameBytes);
    localParts.push(new Uint8Array(lh), data);

    const ch = new ArrayBuffer(46 + nameBytes.length);
    const cdv = new DataView(ch);
    cdv.setUint32(0, 0x02014b50, true);
    cdv.setUint16(4, 20, true);
    cdv.setUint16(6, 20, true);
    cdv.setUint16(8, 0x0800, true);
    cdv.setUint16(10, 0, true);
    cdv.setUint16(12, 0x6000, true);
    cdv.setUint16(14, 0x5994, true);
    cdv.setUint32(16, crc, true);
    cdv.setUint32(20, size, true);
    cdv.setUint32(24, size, true);
    cdv.setUint16(28, nameBytes.length, true);
    cdv.setUint16(30, 0, true);
    cdv.setUint16(32, 0, true);
    cdv.setUint16(34, 0, true);
    cdv.setUint16(36, 0, true);
    cdv.setUint32(38, 0, true);
    cdv.setUint32(42, offset, true);
    new Uint8Array(ch, 46).set(nameBytes);
    centralParts.push(new Uint8Array(ch));

    offset += 30 + nameBytes.length + size;
  }

  let cdSize = 0;
  for (const p of centralParts) cdSize += p.byteLength;
  const eocd = new ArrayBuffer(22);
  const edv = new DataView(eocd);
  edv.setUint32(0, 0x06054b50, true);
  edv.setUint16(8, entries.length, true);
  edv.setUint16(10, entries.length, true);
  edv.setUint32(12, cdSize, true);
  edv.setUint32(16, offset, true);

  return new Blob([...localParts, ...centralParts, new Uint8Array(eocd)], {
    type: 'application/zip'
  });
}

function roundRect(ctx, x, y, w, h, r) {
  const rad = Math.min(r, w * 0.5, h * 0.5);
  ctx.beginPath();
  ctx.moveTo(x + rad, y);
  ctx.arcTo(x + w, y, x + w, y + h, rad);
  ctx.arcTo(x + w, y + h, x, y + h, rad);
  ctx.arcTo(x, y + h, x, y, rad);
  ctx.arcTo(x, y, x + w, y, rad);
  ctx.closePath();
}

function bootConcertStudio() {
  if (window.__concertBooted) return;
  window.__concertBooted = true;
  const app = new ConcertPianoStudioUI();
  window.__concertApp = app;
  Promise.resolve()
    .then(() => app.start())
    .catch((err) => {
      console.error('[CONCERT] startup failed:', err);
      const t = document.getElementById('studio-toast');
      if (t) {
        t.textContent = `启动失败：${err && err.message ? err.message : err}`;
        t.classList.add('visible', 'show');
        t.style.opacity = '1';
      }
    });
}

if (document.readyState === 'loading') {
  window.addEventListener('DOMContentLoaded', bootConcertStudio);
} else {
  bootConcertStudio();
}
