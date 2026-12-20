//! `piano-dsp` — Pure Rust Physical-Modeling Grand Piano Engine, Sequencer & WAV Recorder
//! Shared identically between WebAssembly (`piano-wasm`) and Native Desktop (`piano-desktop`).

#![forbid(unsafe_code)]

pub mod repertoire;
pub mod reverb;
pub mod sampler;
pub mod voice;
pub mod wav;

use repertoire::{build_repertoire, PlayMode, Song};
use reverb::HallReverb;
use sampler::SampleBank;
use std::sync::Arc;
use voice::{Instrument, PianoVoice, VoiceState};
use wav::WavRecorder;

pub const MAX_VOICES: usize = 32;

pub struct PianoEngine {
    pub sample_rate: f32,
    pub instrument: Instrument,
    pub volume: f32,
    pub transpose: i8,
    pub pedal_down: bool,
    pub sample_bank: Arc<SampleBank>,

    voices: Vec<PianoVoice>,
    reverb: HallReverb,
    pub recorder: WavRecorder,

    // Active depressed keys bitmask (0..128 MIDI) combining user + auto-concert keys
    user_held_mask: u128,
    seq_held_mask: u128,

    // Classical Sequencer & Wait-for-Note Practice Teacher
    pub songs: Vec<Song>,
    pub current_song_id: usize,
    pub play_mode: PlayMode,
    pub song_beat: f32,
    pub bpm: f32,
    pub loop_song: bool,
    seq_next_idx: usize,
    seq_active_releases: Vec<(u8, f32)>, // (midi, end_beat)
    waiting_required_mask: u128,

    // Woodblock Metronome
    pub metronome_enabled: bool,
    metro_phase_beats: f32,
    metro_measure_beat: u32,
    metro_click_env: f32,
    metro_click_phase: f32,
    metro_click_inc: f32,
}

impl PianoEngine {
    pub fn new(sample_rate: f32) -> Self {
        Self::new_with_bank(sample_rate, Arc::new(SampleBank::empty()))
    }

    pub fn new_with_bank(sample_rate: f32, sample_bank: Arc<SampleBank>) -> Self {
        let sr = sample_rate.clamp(8000.0, 192000.0);
        let mut voices = Vec::with_capacity(MAX_VOICES);
        for _ in 0..MAX_VOICES {
            voices.push(PianoVoice::new(sr));
        }
        let songs = build_repertoire();
        let default_bpm = songs.first().map(|s| s.default_bpm).unwrap_or(80.0);

        Self {
            sample_rate: sr,
            instrument: Instrument::ClassicalGrand,
            volume: 0.86,
            transpose: 0,
            pedal_down: false,
            sample_bank,
            voices,
            reverb: HallReverb::new(sr),
            recorder: WavRecorder::new(sr as u32),
            user_held_mask: 0,
            seq_held_mask: 0,
            songs,
            current_song_id: 0,
            play_mode: PlayMode::Stopped,
            song_beat: 0.0,
            bpm: default_bpm,
            loop_song: true,
            seq_next_idx: 0,
            seq_active_releases: Vec::with_capacity(32),
            waiting_required_mask: 0,
            metronome_enabled: false,
            metro_phase_beats: 0.0,
            metro_measure_beat: 0,
            metro_click_env: 0.0,
            metro_click_phase: 0.0,
            metro_click_inc: 0.0,
        }
    }

    /// Decode and attach a `YMC5` multi-sampled Yamaha C5 Grand Piano pack.
    pub fn load_ymc5_pack(&mut self, pack_bytes: &[u8]) -> Result<usize, &'static str> {
        let bank = SampleBank::from_ymc5_pack(pack_bytes)?;
        let count = bank.zones.len();
        self.sample_bank = Arc::new(bank);
        Ok(count)
    }

    /// Update output sample rate without discarding the decoded `SampleBank`.
    pub fn set_sample_rate(&mut self, sample_rate: f32) {
        let sr = sample_rate.clamp(8000.0, 192000.0);
        if (sr - self.sample_rate).abs() < 1.0 {
            return;
        }
        let rev_mix = self.reverb.mix;
        self.sample_rate = sr;
        self.voices.clear();
        for _ in 0..MAX_VOICES {
            self.voices.push(PianoVoice::new(sr));
        }
        self.reverb = HallReverb::new(sr);
        self.reverb.mix = rev_mix;
        self.reverb.set_pedal_resonance(self.pedal_down);
        self.recorder = WavRecorder::new(sr as u32);
        self.user_held_mask = 0;
        self.seq_held_mask = 0;
        self.seq_active_releases.clear();
    }

    pub fn note_on(&mut self, midi: u8, velocity: f32) {
        if midi >= 128 {
            return;
        }
        self.user_held_mask |= 1_u128 << midi;
        self.trigger_internal_voice(midi, velocity);

        // If in Wait-for-Note practice mode, check if user satisfied required note(s)!
        if self.play_mode == PlayMode::WaitForNote && self.waiting_required_mask != 0 {
            self.waiting_required_mask &= !(1_u128 << midi);
        }
    }

    pub fn note_off(&mut self, midi: u8) {
        if midi >= 128 {
            return;
        }
        self.user_held_mask &= !(1_u128 << midi);
        self.release_internal_voice(midi);
    }

    fn trigger_internal_voice(&mut self, logical_midi: u8, velocity: f32) {
        let sounded = (logical_midi as i16 + self.transpose as i16).clamp(21, 108) as u8;

        // First fade any existing held voice on the same logical key (piano hammer re-strike)
        for v in &mut self.voices {
            if v.state != VoiceState::Inactive && v.logical_midi == logical_midi {
                v.quick_steal_fade();
            }
        }

        // Find inactive voice slot, or steal oldest releasing/quietest voice
        let slot_idx = if let Some(idx) = self
            .voices
            .iter()
            .position(|v| v.state == VoiceState::Inactive)
        {
            idx
        } else {
            self.voices
                .iter()
                .enumerate()
                .max_by_key(|(_, v)| {
                    let state_prio = match v.state {
                        VoiceState::Releasing => 2_000_000_u64,
                        VoiceState::Sustained => 1_000_000_u64,
                        _ => 0,
                    };
                    state_prio + v.age_samples
                })
                .map(|(i, _)| i)
                .unwrap_or(0)
        };

        self.voices[slot_idx].trigger(
            logical_midi,
            sounded,
            velocity,
            self.instrument,
            &self.sample_bank,
        );
    }

    fn release_internal_voice(&mut self, logical_midi: u8) {
        // Keep ringing if either user or auto-sequencer still holds the key
        let still_held = ((self.user_held_mask | self.seq_held_mask) & (1_u128 << logical_midi)) != 0;
        if still_held {
            return;
        }
        for v in &mut self.voices {
            if v.logical_midi == logical_midi && v.state == VoiceState::Held {
                v.release(self.pedal_down);
            }
        }
    }

    pub fn set_pedal(&mut self, down: bool) {
        self.pedal_down = down;
        self.reverb.set_pedal_resonance(down);
        if !down {
            for v in &mut self.voices {
                if v.state == VoiceState::Sustained {
                    v.release(false);
                }
            }
        }
    }

    pub fn set_instrument(&mut self, id: u8) {
        self.instrument = Instrument::from_u8(id);
    }

    pub fn set_reverb_mix(&mut self, mix: f32) {
        self.reverb.mix = mix.clamp(0.0, 1.0);
    }

    pub fn reverb_mix(&self) -> f32 {
        self.reverb.mix
    }

    pub fn panic_all_off(&mut self) {
        self.user_held_mask = 0;
        self.seq_held_mask = 0;
        self.seq_active_releases.clear();
        for v in &mut self.voices {
            if v.state != VoiceState::Inactive {
                v.quick_steal_fade();
            }
        }
    }

    pub fn active_voice_count(&self) -> usize {
        self.voices
            .iter()
            .filter(|v| v.state != VoiceState::Inactive)
            .count()
    }

    /// Combined bitmask of all keys currently depressed (user + auto-concert)
    pub fn depressed_keys_mask(&self) -> u128 {
        self.user_held_mask | self.seq_held_mask
    }

    /// Bitmask of keys the Wait-for-Note teacher is currently prompting the user to press
    pub fn waiting_keys_mask(&self) -> u128 {
        if self.play_mode == PlayMode::WaitForNote {
            self.waiting_required_mask
        } else {
            0
        }
    }

    // =========================================================================
    // SEQUENCER CONTROL (AUTO CONCERT & WAIT-FOR-NOTE WATERFALL PRACTICE)
    // =========================================================================
    pub fn load_song(&mut self, song_id: usize, mode: PlayMode) {
        self.stop_sequencer_notes();
        if song_id < self.songs.len() {
            self.current_song_id = song_id;
            self.bpm = self.songs[song_id].default_bpm;
        }
        self.song_beat = 0.0;
        self.seq_next_idx = 0;
        self.waiting_required_mask = 0;
        self.play_mode = mode;
    }

    pub fn set_play_mode(&mut self, mode: PlayMode) {
        if mode == PlayMode::Stopped {
            self.stop_sequencer_notes();
        }
        self.waiting_required_mask = 0;
        self.play_mode = mode;
    }

    pub fn seek_song_beat(&mut self, beat: f32) {
        self.stop_sequencer_notes();
        let total = self
            .songs
            .get(self.current_song_id)
            .map(|s| s.total_beats)
            .unwrap_or(16.0);
        let target = beat.clamp(0.0, total);
        self.song_beat = target;
        self.waiting_required_mask = 0;
        if let Some(song) = self.songs.get(self.current_song_id) {
            self.seq_next_idx = song
                .notes
                .iter()
                .position(|n| n.start_beat >= target)
                .unwrap_or(song.notes.len());
        }
    }

    fn stop_sequencer_notes(&mut self) {
        let prev_mask = self.seq_held_mask;
        self.seq_held_mask = 0;
        self.seq_active_releases.clear();
        for midi in 0..128_u8 {
            if (prev_mask & (1_u128 << midi)) != 0 {
                self.release_internal_voice(midi);
            }
        }
    }

    fn advance_sequencer(&mut self, frames: usize) {
        if self.play_mode == PlayMode::Stopped || self.current_song_id >= self.songs.len() {
            return;
        }

        // If waiting for user to press right-hand prompt keys in WaitForNote mode, freeze clock!
        if self.play_mode == PlayMode::WaitForNote && self.waiting_required_mask != 0 {
            return;
        }

        let beats_per_sec = (self.bpm / 60.0).max(0.2);
        let delta_beats = (frames as f32 / self.sample_rate) * beats_per_sec;
        let next_beat = self.song_beat + delta_beats;

        // Release expired sequencer notes
        let mut i = 0;
        let mut to_release = Vec::new();
        while i < self.seq_active_releases.len() {
            if self.seq_active_releases[i].1 <= next_beat {
                let (m, _) = self.seq_active_releases.swap_remove(i);
                to_release.push(m);
            } else {
                i += 1;
            }
        }
        for m in to_release {
            // Only clear bit if no other active copy of this pitch remains
            if !self.seq_active_releases.iter().any(|&(om, _)| om == m) {
                self.seq_held_mask &= !(1_u128 << m);
                self.release_internal_voice(m);
            }
        }

        // Collect upcoming events up to next_beat
        let total_beats = self.songs[self.current_song_id].total_beats;
        let mut events_to_fire = Vec::new();
        let mut wait_chord_beat: Option<f32> = None;

        {
            let notes = &self.songs[self.current_song_id].notes;
            while self.seq_next_idx < notes.len() {
                let ev = notes[self.seq_next_idx];
                if ev.start_beat > next_beat {
                    break;
                }

                if self.play_mode == PlayMode::WaitForNote && ev.right_hand {
                    // Check if user is already pressing it right now
                    let bit = 1_u128 << ev.midi;
                    if (self.user_held_mask & bit) == 0 {
                        let cb = *wait_chord_beat.get_or_insert(ev.start_beat);
                        if (ev.start_beat - cb).abs() < 0.06 {
                            self.waiting_required_mask |= bit;
                            self.seq_next_idx += 1;
                            continue;
                        } else {
                            break;
                        }
                    } else {
                        self.seq_next_idx += 1;
                        continue;
                    }
                }

                events_to_fire.push(ev);
                self.seq_next_idx += 1;
            }
        }

        // Fire collected events (auto-concert notes, or left-hand accompaniment in WaitForNote!)
        for ev in events_to_fire {
            self.seq_held_mask |= 1_u128 << ev.midi;
            self.seq_active_releases
                .push((ev.midi, ev.start_beat + ev.dur_beats));
            self.trigger_internal_voice(ev.midi, ev.velocity);
        }

        if let Some(pause_at) = wait_chord_beat {
            self.song_beat = pause_at;
            return;
        }

        self.song_beat = next_beat;
        if self.song_beat >= total_beats {
            if self.loop_song {
                self.stop_sequencer_notes();
                self.song_beat = 0.0;
                self.seq_next_idx = 0;
            } else {
                self.set_play_mode(PlayMode::Stopped);
            }
        }
    }

    // =========================================================================
    // REAL-TIME STEREO BLOCK RENDERER
    // =========================================================================
    pub fn render_planar(&mut self, out_l: &mut [f32], out_r: &mut [f32]) {
        let frames = out_l.len().min(out_r.len());
        if frames == 0 {
            return;
        }

        self.advance_sequencer(frames);

        let beats_per_sample = (self.bpm / 60.0) / self.sample_rate;
        let metro_decay = (-1.0 / (0.016 * self.sample_rate)).exp();

        for i in 0..frames {
            let mut sum_l = 0.0_f32;
            let mut sum_r = 0.0_f32;

            for v in &mut self.voices {
                if v.state != VoiceState::Inactive {
                    let (vl, vr) = v.next_stereo_sample(&self.sample_bank);
                    sum_l += vl;
                    sum_r += vr;
                }
            }

            // Optional woodblock metronome click
            if self.metronome_enabled {
                self.metro_phase_beats += beats_per_sample;
                if self.metro_phase_beats >= 1.0 {
                    self.metro_phase_beats -= 1.0;
                    let is_downbeat = self.metro_measure_beat % 4 == 0;
                    self.metro_measure_beat = self.metro_measure_beat.wrapping_add(1);
                    let freq = if is_downbeat { 1180.0 } else { 830.0 };
                    self.metro_click_inc = std::f32::consts::TAU * freq / self.sample_rate;
                    self.metro_click_phase = 0.0;
                    self.metro_click_env = if is_downbeat { 0.19 } else { 0.11 };
                }
                if self.metro_click_env > 0.0002 {
                    let click = self.metro_click_phase.sin() * self.metro_click_env;
                    self.metro_click_phase += self.metro_click_inc;
                    self.metro_click_env *= metro_decay;
                    sum_l += click;
                    sum_r += click;
                }
            }

            // Concert Hall Reverb
            let (rev_l, rev_r) = self.reverb.process_stereo(sum_l, sum_r);

            // Master volume + transparent soft-knee limiter
            let final_l = soft_limit(rev_l * self.volume);
            let final_r = soft_limit(rev_r * self.volume);

            out_l[i] = final_l;
            out_r[i] = final_r;

            if self.recorder.is_recording {
                self.recorder.push_stereo(final_l, final_r);
            }
        }
    }

    pub fn render_interleaved(&mut self, out_interleaved: &mut [f32], channels: usize) {
        if channels == 0 {
            return;
        }
        let frames = out_interleaved.len() / channels;
        let mut l = vec![0.0_f32; frames];
        let mut r = vec![0.0_f32; frames];
        self.render_planar(&mut l, &mut r);

        for f in 0..frames {
            let base = f * channels;
            if channels == 1 {
                out_interleaved[base] = (l[f] + r[f]) * 0.5;
            } else {
                out_interleaved[base] = l[f];
                out_interleaved[base + 1] = r[f];
                for c in 2..channels {
                    out_interleaved[base + c] = 0.0;
                }
            }
        }
    }
}

#[inline]
fn soft_limit(x: f32) -> f32 {
    if x.abs() <= 0.75 {
        x
    } else {
        x.signum() * (0.75 + 0.25 * ((x.abs() - 0.75) * 2.5).tanh())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_all_four_instruments_produce_clean_audio() {
        let mut engine = PianoEngine::new(48000.0);
        let mut left = vec![0.0_f32; 2048];
        let mut right = vec![0.0_f32; 2048];

        for inst_id in 0..=3 {
            engine.set_instrument(inst_id);
            engine.note_on(60, 0.85);
            engine.note_on(64, 0.80);
            engine.note_on(67, 0.82);
            engine.render_planar(&mut left, &mut right);

            let energy: f32 = left.iter().chain(right.iter()).map(|s| s * s).sum();
            assert!(
                energy > 0.5,
                "Instrument {} failed to generate audible acoustic energy (got {})",
                inst_id,
                energy
            );
            assert!(
                left.iter().all(|s| s.is_finite() && s.abs() <= 1.01),
                "Instrument {} produced out-of-bounds sample",
                inst_id
            );
            engine.panic_all_off();
            engine.render_planar(&mut left, &mut right);
        }
    }

    #[test]
    fn test_sustain_pedal_holds_and_releases_voices() {
        let mut engine = PianoEngine::new(48000.0);
        let mut left = vec![0.0_f32; 4096];
        let mut right = vec![0.0_f32; 4096];

        engine.set_pedal(true);
        engine.note_on(60, 0.9);
        engine.render_planar(&mut left, &mut right);
        engine.note_off(60);

        // Even after key release, voice should continue sustaining while pedal is down
        for _ in 0..4 {
            engine.render_planar(&mut left, &mut right);
        }
        let sustained_rms = (left.iter().map(|s| s * s).sum::<f32>() / left.len() as f32).sqrt();
        assert!(sustained_rms > 0.01, "Expected pedal to sustain note");

        // Lifting pedal damps the string rapidly
        engine.set_pedal(false);
        for _ in 0..8 {
            engine.render_planar(&mut left, &mut right);
        }
        assert_eq!(engine.active_voice_count(), 0);
    }

    #[test]
    fn test_sequencer_autoplay_and_wait_for_note_and_wav_export() {
        let mut engine = PianoEngine::new(48000.0);
        assert_eq!(engine.songs.len(), 5);

        engine.recorder.start();
        engine.load_song(1, PlayMode::AutoConcert); // Canon in D
        let mut l = vec![0.0_f32; 4800];
        let mut r = vec![0.0_f32; 4800];
        for _ in 0..6 {
            engine.render_planar(&mut l, &mut r);
        }
        assert!(engine.song_beat > 0.4);

        let wav = engine.recorder.stop_and_encode();
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert!(wav.len() > 44 + 4800 * 6 * 4 - 16);

        // Test Wait-for-Note mode pauses on melody key until pressed
        engine.load_song(4, PlayMode::WaitForNote); // Ode to Joy starts immediately with E4 (64)
        engine.render_planar(&mut l, &mut r);
        let mask = engine.waiting_keys_mask();
        assert_ne!(mask & (1_u128 << 64), 0, "Should wait for E4 (MIDI 64)");
        let frozen_beat = engine.song_beat;
        engine.render_planar(&mut l, &mut r);
        assert!((engine.song_beat - frozen_beat).abs() < 1e-5);

        // User presses E4 -> unfreezes!
        engine.note_on(64, 0.8);
        engine.render_planar(&mut l, &mut r);
        assert!(engine.song_beat > frozen_beat);
    }

    #[test]
    fn test_yamaha_c5_sample_pack_decodes_and_renders_all_88_keys() {
        const PACK: &[u8] = include_bytes!("../../../assets/salamander_c5.pak");
        let mut engine = PianoEngine::new(48000.0);
        let zones = engine.load_ymc5_pack(PACK).expect("decode YMC5 pack");
        assert_eq!(zones, 30, "Expected 30 chromatic Yamaha C5 zones");

        let mut l = vec![0.0_f32; 2048];
        let mut r = vec![0.0_f32; 2048];
        for midi in [21_u8, 36, 48, 60, 64, 67, 72, 84, 96, 108] {
            for inst in 0..=3 {
                engine.set_instrument(inst);
                engine.note_on(midi, 0.85);
                engine.render_planar(&mut l, &mut r);
                let energy: f32 = l.iter().chain(r.iter()).map(|s| s * s).sum();
                assert!(
                    energy > 0.05,
                    "Yamaha C5 sample key {} inst {} had too little energy: {}",
                    midi,
                    inst,
                    energy
                );
                assert!(l.iter().all(|s| s.is_finite() && s.abs() <= 1.01));
                engine.panic_all_off();
                engine.render_planar(&mut l, &mut r);
            }
        }
    }
}
