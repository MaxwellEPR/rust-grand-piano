//! Authentic Classical Acoustic Grand Piano Voice Engine
//! Primary engine: Multi-sampled studio Yamaha C5 Grand Piano (`Salamander Grand Piano`, CC-BY 3.0)
//! with 4-point Catmull-Rom cubic Hermite `f64` resampling, velocity-sensitive hammer-felt filter,
//! undamped upper treble (MIDI >= 90), stereo width voicing, and wool damper release.
//! Fallback engine (only when no `SampleBank` is loaded): Inharmonic stiff-string modal model.
//! Zero electronic keyboard / FM synth voices — all 4 voicings are pure acoustic classical pianos.

use std::f32::consts::{PI, TAU};

use crate::sampler::SampleBank;

pub const MAX_MODES: usize = 48;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Instrument {
    /// 古典三角钢琴 — Pure, uncolored studio Yamaha C5 acoustic grand piano (default)
    ClassicalGrand = 0,
    /// 音乐厅大钢琴 — Open-lid concert hall grand with wider projection
    ConcertHallGrand = 1,
    /// 柔和古典立式琴 — Intimate warm wool-felt classical upright / nocturne voicing
    WarmUpright = 2,
    /// 明亮独奏钢琴 — Crisp, articulate chamber recital grand for Bach & Mozart
    ChamberRecital = 3,
}

impl Instrument {
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::ConcertHallGrand,
            2 => Self::WarmUpright,
            3 => Self::ChamberRecital,
            _ => Self::ClassicalGrand,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum VoiceState {
    Inactive,
    Held,
    Sustained, // Key released while damper pedal is held
    Releasing, // Wool damper felt engaging string
}

#[derive(Clone, Copy)]
struct DampedPhasor {
    re: f32,
    im: f32,
    step_re: f32,
    step_im: f32,
}

impl DampedPhasor {
    const fn zero() -> Self {
        Self {
            re: 0.0,
            im: 0.0,
            step_re: 1.0,
            step_im: 0.0,
        }
    }

    fn init(&mut self, freq: f32, amp: f32, tau_sec: f32, sample_rate: f32) {
        let omega = TAU * freq / sample_rate;
        let decay = (-1.0 / (tau_sec.max(0.015) * sample_rate)).exp();
        self.re = amp;
        self.im = 0.0;
        self.step_re = decay * omega.cos();
        self.step_im = decay * omega.sin();
    }

    #[inline]
    fn tick(&mut self) -> f32 {
        let next_re = self.re * self.step_re - self.im * self.step_im;
        let next_im = self.re * self.step_im + self.im * self.step_re;
        self.re = next_re;
        self.im = next_im;
        next_im
    }
}

pub struct PianoVoice {
    pub state: VoiceState,
    pub logical_midi: u8,
    sounded_midi: u8,
    pub age_samples: u64,
    instrument: Instrument,
    sample_rate: f32,

    // Multi-sampled Yamaha C5 playback state
    use_sampler: bool,
    zone_idx: usize,
    sample_pos: f64,
    sample_step: f64,
    voice_gain: f32,
    stereo_width: f32,
    pan_l: f32,
    pan_r: f32,

    // Two-pole cascaded critically-damped hammer-felt dynamic lowpass + optional bass highpass
    lp_alpha: f32,
    lp1_l: f32,
    lp2_l: f32,
    lp1_r: f32,
    lp2_r: f32,
    hp_alpha: f32,
    hp_l: f32,
    hp_r: f32,

    // De-click attack & wool-felt damper release envelope
    attack_env: f32,
    attack_inc: f32,
    release_env: f32,
    release_mul: f32,

    // Physical stiff-string fallback (used only if SampleBank is empty)
    num_modes: usize,
    modes: [DampedPhasor; MAX_MODES],
}

impl PianoVoice {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            state: VoiceState::Inactive,
            logical_midi: 60,
            sounded_midi: 60,
            age_samples: 0,
            instrument: Instrument::ClassicalGrand,
            sample_rate,
            use_sampler: false,
            zone_idx: 0,
            sample_pos: 0.0,
            sample_step: 1.0,
            voice_gain: 0.85,
            stereo_width: 1.0,
            pan_l: 1.0,
            pan_r: 1.0,
            lp_alpha: 1.0,
            lp1_l: 0.0,
            lp2_l: 0.0,
            lp1_r: 0.0,
            lp2_r: 0.0,
            hp_alpha: 0.0,
            hp_l: 0.0,
            hp_r: 0.0,
            attack_env: 0.0,
            attack_inc: 0.02,
            release_env: 1.0,
            release_mul: 0.999,
            num_modes: 0,
            modes: [DampedPhasor::zero(); MAX_MODES],
        }
    }

    pub fn trigger(
        &mut self,
        logical_midi: u8,
        sounded_midi: u8,
        velocity: f32,
        instrument: Instrument,
        bank: &SampleBank,
    ) {
        self.state = VoiceState::Held;
        self.logical_midi = logical_midi;
        self.sounded_midi = sounded_midi;
        self.instrument = instrument;
        self.age_samples = 0;

        let sr = self.sample_rate;
        let vel = velocity.clamp(0.08, 1.0);

        // Attack cushion: near-instantaneous for grand piano so real hammer transient comes through intact
        let attack_sec = match instrument {
            Instrument::WarmUpright => 0.0028,
            _ => 0.0006,
        };
        self.attack_env = 0.0;
        self.attack_inc = 1.0 / (attack_sec * sr).max(1.0);
        self.release_env = 1.0;

        // Register-scaled wool damper release tau (C4 ~ 60 ms; faster in ChamberRecital)
        let key_norm = ((sounded_midi as f32 - 21.0) / 87.0).clamp(0.0, 1.0);
        let base_rel_tau = 0.072 - 0.022 * key_norm;
        let rel_tau = match instrument {
            Instrument::ChamberRecital => base_rel_tau * 0.78,
            Instrument::ConcertHallGrand => base_rel_tau * 1.08,
            _ => base_rel_tau,
        };
        self.release_mul = (-1.0 / (rel_tau * sr)).exp();

        // Reset dynamic filter states
        self.lp1_l = 0.0;
        self.lp2_l = 0.0;
        self.lp1_r = 0.0;
        self.lp2_r = 0.0;
        self.hp_l = 0.0;
        self.hp_r = 0.0;

        // Dynamic velocity lowpass filter (models soft vs firm hammer-felt brightness naturally)
        let cutoff_hz = match instrument {
            Instrument::ClassicalGrand => (1450.0 + 18500.0 * vel.powf(1.55)).min(sr * 0.45),
            Instrument::ConcertHallGrand => (1900.0 + 19500.0 * vel.powf(1.35)).min(sr * 0.46),
            Instrument::WarmUpright => (900.0 + 4500.0 * vel.powf(1.50)).min(sr * 0.42),
            Instrument::ChamberRecital => (1850.0 + 18800.0 * vel.powf(1.40)).min(sr * 0.46),
        };
        self.lp_alpha = (1.0 - (-TAU * cutoff_hz / sr).exp()).clamp(0.02, 1.0);

        // Gentle clarity highpass for ChamberRecital so fast contrapuntal left-hand passages stay crisp
        let hp_hz = match instrument {
            Instrument::ChamberRecital => 62.0,
            _ => 0.0,
        };
        self.hp_alpha = if hp_hz > 0.0 {
            (1.0 - (-TAU * hp_hz / sr).exp()).clamp(0.0, 0.25)
        } else {
            0.0
        };

        // Subtle pianist keybed stereo perspective + acoustic width
        let pan = (((sounded_midi as f32 - 60.0) / 42.0) * 0.22).clamp(-0.28, 0.28);
        self.pan_l = (1.0 - pan).clamp(0.7, 1.25);
        self.pan_r = (1.0 + pan).clamp(0.7, 1.25);
        self.stereo_width = match instrument {
            Instrument::ClassicalGrand => 1.0,
            Instrument::ConcertHallGrand => 1.18,
            Instrument::WarmUpright => 0.72,
            Instrument::ChamberRecital => 0.95,
        };

        if let Some(zone_idx) = bank.zone_index_for_midi(sounded_midi) {
            let zone = &bank.zones[zone_idx];
            let pitch_ratio = 2.0_f64.powf((sounded_midi as f64 - zone.root_midi as f64) / 12.0);
            self.use_sampler = true;
            self.zone_idx = zone_idx;
            self.sample_pos = 0.0;
            self.sample_step = (zone.sample_rate as f64 / sr as f64) * pitch_ratio;

            let voicing_trim = match instrument {
                Instrument::ClassicalGrand => 0.92,
                Instrument::ConcertHallGrand => 0.96,
                Instrument::WarmUpright => 1.02,
                Instrument::ChamberRecital => 0.90,
            };
            self.voice_gain = voicing_trim * (0.14 + 0.86 * vel.powf(1.28));
            return;
        }

        // Physical stiff-string acoustic grand fallback (if no SampleBank loaded)
        self.use_sampler = false;
        self.init_physical_fallback(sounded_midi, vel);
    }

    fn init_physical_fallback(&mut self, sounded_midi: u8, vel: f32) {
        let sr = self.sample_rate;
        let freq = 440.0 * 2.0_f32.powf((sounded_midi as f32 - 69.0) / 12.0);
        let key = (sounded_midi as f32 - 21.0).max(0.0);
        let b_coeff = (0.000036 * (0.052 * key).exp()).min(0.004);
        let tau_after = 8.5 * (-0.042 * key).exp() + 0.35;
        let hammer_fc = (freq * (3.5 + 14.0 * vel.powf(1.5))).clamp(700.0, 9500.0);
        let max_freq = (sr * 0.43).min(13500.0);
        let strike = 1.0 / 8.3;

        let mut amps = [0.0_f32; MAX_MODES];
        let mut freqs = [0.0_f32; MAX_MODES];
        let mut taus = [0.0_f32; MAX_MODES];
        let mut n = 0usize;
        let mut energy = 0.0_f32;

        for k in 1..=36usize {
            if n + 2 > MAX_MODES {
                break;
            }
            let kf = k as f32;
            let fk = freq * kf * (1.0 + b_coeff * kf * kf).sqrt();
            if fk >= max_freq {
                break;
            }
            let comb = (PI * kf * strike).sin().abs().max(0.05);
            let rolloff = 1.0 / (1.0 + (fk / hammer_fc).powi(4)).sqrt();
            let a = comb * kf.powf(-0.9) * rolloff;
            let tau_k = tau_after / (1.0 + (fk / 2600.0).powf(1.35) + 0.05 * (kf - 1.0));
            amps[n] = a;
            freqs[n] = fk;
            taus[n] = tau_k * 0.45;
            n += 1;
            energy += a * a;
        }
        let norm = 0.26 * vel.powf(1.15) / energy.sqrt().max(1e-6);
        for i in 0..n {
            self.modes[i].init(freqs[i], amps[i] * norm, taus[i], sr);
        }
        self.num_modes = n;
        self.voice_gain = 1.0;
    }

    pub fn release(&mut self, pedal_down: bool) {
        // Real grand pianos have NO dampers on the top 18 strings (G6 / MIDI 91 .. C8 / MIDI 108),
        // so those short high strings always ring out naturally!
        if self.use_sampler && self.sounded_midi >= 91 {
            return;
        }
        match self.state {
            VoiceState::Held => {
                if pedal_down {
                    self.state = VoiceState::Sustained;
                } else {
                    self.state = VoiceState::Releasing;
                }
            }
            VoiceState::Sustained if !pedal_down => {
                self.state = VoiceState::Releasing;
            }
            _ => {}
        }
    }

    pub fn quick_steal_fade(&mut self) {
        self.state = VoiceState::Releasing;
        self.release_mul = (-1.0 / (0.018 * self.sample_rate)).exp();
    }

    #[inline]
    pub fn next_stereo_sample(&mut self, bank: &SampleBank) -> (f32, f32) {
        if self.state == VoiceState::Inactive {
            return (0.0, 0.0);
        }
        self.age_samples += 1;

        if self.attack_env < 1.0 {
            self.attack_env = (self.attack_env + self.attack_inc).min(1.0);
        }

        if self.state == VoiceState::Releasing {
            self.release_env *= self.release_mul;
            if self.release_env < 0.00012 {
                self.state = VoiceState::Inactive;
                return (0.0, 0.0);
            }
        }

        let env = self.attack_env * self.release_env * self.voice_gain;

        if self.use_sampler {
            let Some(zone) = bank.zones.get(self.zone_idx) else {
                self.state = VoiceState::Inactive;
                return (0.0, 0.0);
            };
            let Some((raw_l, raw_r)) = zone.sample_cubic(self.sample_pos) else {
                self.state = VoiceState::Inactive;
                return (0.0, 0.0);
            };
            self.sample_pos += self.sample_step;

            // Two-pole smooth dynamic hammer-felt lowpass
            let a = self.lp_alpha;
            self.lp1_l += a * (raw_l - self.lp1_l);
            self.lp2_l += a * (self.lp1_l - self.lp2_l);
            self.lp1_r += a * (raw_r - self.lp1_r);
            self.lp2_r += a * (self.lp1_r - self.lp2_r);

            let mut l = self.lp2_l;
            let mut r = self.lp2_r;

            if self.hp_alpha > 0.0 {
                self.hp_l += self.hp_alpha * (l - self.hp_l);
                self.hp_r += self.hp_alpha * (r - self.hp_r);
                l -= self.hp_l;
                r -= self.hp_r;
            }

            // Mid/Side stereo width shaping + subtle keybed perspective
            let mid = (l + r) * 0.5;
            let side = (l - r) * 0.5 * self.stereo_width;
            let out_l = (mid + side) * env * self.pan_l;
            let out_r = (mid - side) * env * self.pan_r;
            return (out_l, out_r);
        }

        // Physical fallback path
        let mut sig = 0.0_f32;
        for i in 0..self.num_modes {
            sig += self.modes[i].tick();
        }
        if self.age_samples > (self.sample_rate as u64) && (self.age_samples & 255) == 0 {
            let mut e = 0.0_f32;
            for i in 0..self.num_modes {
                e += self.modes[i].re.abs() + self.modes[i].im.abs();
            }
            if e < 0.00008 {
                self.state = VoiceState::Inactive;
            }
        }
        let out = sig * env;
        (out * self.pan_l * 0.7, out * self.pan_r * 0.7)
    }
}
