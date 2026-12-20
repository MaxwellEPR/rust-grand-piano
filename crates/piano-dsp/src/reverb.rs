//! Stereo Schroeder-Moorer / Freeverb Concert Hall Reverb
//! 8 parallel lowpass-feedback comb filters + 4 series allpass diffusers per channel.

const COMB_TUNINGS_L: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
const ALLPASS_TUNINGS_L: [usize; 4] = [556, 441, 341, 225];
const STEREO_SPREAD: usize = 23;

struct CombFilter {
    buf: Vec<f32>,
    idx: usize,
    filter_store: f32,
}

impl CombFilter {
    fn new(size: usize) -> Self {
        Self {
            buf: vec![0.0; size.max(64)],
            idx: 0,
            filter_store: 0.0,
        }
    }

    #[inline]
    fn process(&mut self, input: f32, feedback: f32, damp1: f32, damp2: f32) -> f32 {
        let output = self.buf[self.idx];
        self.filter_store = output * damp2 + self.filter_store * damp1;
        // Prevent denormals
        if self.filter_store.abs() < 1e-18 {
            self.filter_store = 0.0;
        }
        self.buf[self.idx] = input + self.filter_store * feedback;
        self.idx += 1;
        if self.idx >= self.buf.len() {
            self.idx = 0;
        }
        output
    }
}

struct AllpassFilter {
    buf: Vec<f32>,
    idx: usize,
}

impl AllpassFilter {
    fn new(size: usize) -> Self {
        Self {
            buf: vec![0.0; size.max(32)],
            idx: 0,
        }
    }

    #[inline]
    fn process(&mut self, input: f32) -> f32 {
        let buf_out = self.buf[self.idx];
        let output = -input + buf_out;
        let next = input + buf_out * 0.5;
        self.buf[self.idx] = if next.abs() < 1e-18 { 0.0 } else { next };
        self.idx += 1;
        if self.idx >= self.buf.len() {
            self.idx = 0;
        }
        output
    }
}

pub struct HallReverb {
    combs_l: Vec<CombFilter>,
    combs_r: Vec<CombFilter>,
    allpass_l: Vec<AllpassFilter>,
    allpass_r: Vec<AllpassFilter>,
    feedback: f32,
    damp1: f32,
    damp2: f32,
    pub mix: f32,
}

impl HallReverb {
    pub fn new(sample_rate: f32) -> Self {
        let scale = (sample_rate / 44100.0).clamp(0.5, 4.0);
        let combs_l = COMB_TUNINGS_L
            .iter()
            .map(|&n| CombFilter::new((n as f32 * scale) as usize))
            .collect();
        let combs_r = COMB_TUNINGS_L
            .iter()
            .map(|&n| CombFilter::new(((n + STEREO_SPREAD) as f32 * scale) as usize))
            .collect();
        let allpass_l = ALLPASS_TUNINGS_L
            .iter()
            .map(|&n| AllpassFilter::new((n as f32 * scale) as usize))
            .collect();
        let allpass_r = ALLPASS_TUNINGS_L
            .iter()
            .map(|&n| AllpassFilter::new(((n + STEREO_SPREAD) as f32 * scale) as usize))
            .collect();

        Self {
            combs_l,
            combs_r,
            allpass_l,
            allpass_r,
            feedback: 0.835,
            damp1: 0.48,
            damp2: 0.52,
            mix: 0.18,
        }
    }

    pub fn set_pedal_resonance(&mut self, pedal_down: bool) {
        // Lifting all piano dampers increases sympathetic string resonance decay slightly
        self.feedback = if pedal_down { 0.875 } else { 0.835 };
    }

    #[inline]
    pub fn process_stereo(&mut self, in_l: f32, in_r: f32) -> (f32, f32) {
        if self.mix <= 0.001 {
            return (in_l, in_r);
        }
        let mono_in = (in_l + in_r) * 0.016;
        let mut out_l = 0.0_f32;
        let mut out_r = 0.0_f32;

        for i in 0..8 {
            out_l += self.combs_l[i].process(mono_in, self.feedback, self.damp1, self.damp2);
            out_r += self.combs_r[i].process(mono_in, self.feedback, self.damp1, self.damp2);
        }

        for i in 0..4 {
            out_l = self.allpass_l[i].process(out_l);
            out_r = self.allpass_r[i].process(out_r);
        }

        let wet = self.mix;
        let dry = 1.0 - wet * 0.24;
        // Subtle stereo cross-mix for realistic concert hall width
        let wet_l = out_l * 0.92 + out_r * 0.08;
        let wet_r = out_r * 0.92 + out_l * 0.08;

        (in_l * dry + wet_l * wet * 1.45, in_r * dry + wet_r * wet * 1.45)
    }
}
