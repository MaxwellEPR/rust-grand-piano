//! Multi-Sampled Acoustic Grand Piano Bank (`Salamander Grand Piano` — Yamaha C5, CC-BY 3.0)
//! Decodes the `YMC5` MP3 sample bundle in pure safe Rust (`nanomp3`) and provides
//! 4-point Catmull-Rom cubic Hermite stereo resampling with `f64` phase accuracy.

use nanomp3::Channels;

pub struct SampleZone {
    pub root_midi: u8,
    pub sample_rate: u32,
    pub left: Vec<f32>,
    pub right: Vec<f32>,
}

impl SampleZone {
    #[inline]
    pub fn len(&self) -> usize {
        self.left.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.left.is_empty()
    }

    /// 4-point Catmull-Rom cubic Hermite stereo interpolation at fractional frame `pos`.
    /// Returns `None` once `pos` reaches the end of the recording.
    #[inline]
    pub fn sample_cubic(&self, pos: f64) -> Option<(f32, f32)> {
        let len = self.left.len();
        if pos < 0.0 {
            return Some((0.0, 0.0));
        }
        let idx = pos as usize;
        if idx + 1 >= len {
            return None;
        }
        let frac = (pos - (idx as f64)) as f32;

        let i0 = idx.saturating_sub(1);
        let i1 = idx;
        let i2 = idx + 1;
        let i3 = (idx + 2).min(len - 1);

        let l = hermite4(
            frac,
            self.left[i0],
            self.left[i1],
            self.left[i2],
            self.left[i3],
        );
        let r = hermite4(
            frac,
            self.right[i0],
            self.right[i1],
            self.right[i2],
            self.right[i3],
        );
        Some((l, r))
    }
}

#[inline]
fn hermite4(t: f32, y0: f32, y1: f32, y2: f32, y3: f32) -> f32 {
    let c0 = y1;
    let c1 = 0.5 * (y2 - y0);
    let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
    let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
    ((c3 * t + c2) * t + c1) * t + c0
}

pub struct SampleBank {
    pub zones: Vec<SampleZone>,
    nearest_lut: [u8; 128],
}

impl SampleBank {
    pub fn empty() -> Self {
        Self {
            zones: Vec::new(),
            nearest_lut: [0; 128],
        }
    }

    pub fn is_loaded(&self) -> bool {
        !self.zones.is_empty()
    }

    /// Decode a `YMC5` binary pack containing chromatic MP3 grand piano recordings.
    pub fn from_ymc5_pack(pack: &[u8]) -> Result<Self, &'static str> {
        if pack.len() < 8 || &pack[0..4] != b"YMC5" {
            return Err("Invalid YMC5 sample pack header");
        }
        let count = u32::from_le_bytes([pack[4], pack[5], pack[6], pack[7]]) as usize;
        if count == 0 || count > 128 {
            return Err("Invalid YMC5 sample count");
        }

        let mut cursor = 8usize;
        let mut zones = Vec::with_capacity(count);

        for _ in 0..count {
            if cursor + 5 > pack.len() {
                return Err("Truncated YMC5 entry header");
            }
            let root_midi = pack[cursor];
            let byte_len = u32::from_le_bytes([
                pack[cursor + 1],
                pack[cursor + 2],
                pack[cursor + 3],
                pack[cursor + 4],
            ]) as usize;
            cursor += 5;
            if cursor + byte_len > pack.len() {
                return Err("Truncated YMC5 MP3 payload");
            }
            let mp3_bytes = &pack[cursor..cursor + byte_len];
            cursor += byte_len;

            if let Some(zone) = decode_mp3_zone(root_midi, mp3_bytes) {
                zones.push(zone);
            }
        }

        if zones.is_empty() {
            return Err("No valid MP3 zones decoded");
        }
        zones.sort_by_key(|z| z.root_midi);

        let mut bank = Self {
            zones,
            nearest_lut: [0; 128],
        };
        bank.rebuild_lut();
        Ok(bank)
    }

    fn rebuild_lut(&mut self) {
        if self.zones.is_empty() {
            return;
        }
        for midi in 0..128usize {
            let mut best_idx = 0usize;
            let mut best_dist = i32::MAX;
            for (idx, z) in self.zones.iter().enumerate() {
                let dist = (midi as i32 - z.root_midi as i32).abs();
                if dist < best_dist {
                    best_dist = dist;
                    best_idx = idx;
                }
            }
            self.nearest_lut[midi] = best_idx as u8;
        }
    }

    #[inline]
    pub fn zone_for_midi(&self, midi: u8) -> Option<&SampleZone> {
        if self.zones.is_empty() {
            return None;
        }
        let idx = self.nearest_lut[(midi.min(127)) as usize] as usize;
        self.zones.get(idx)
    }

    #[inline]
    pub fn zone_index_for_midi(&self, midi: u8) -> Option<usize> {
        if self.zones.is_empty() {
            return None;
        }
        Some(self.nearest_lut[(midi.min(127)) as usize] as usize)
    }
}

fn decode_mp3_zone(root_midi: u8, mp3_bytes: &[u8]) -> Option<SampleZone> {
    let decoded = nanomp3::decode_all::<f32>(mp3_bytes);
    if decoded.sample_rate == 0 || decoded.samples.is_empty() {
        return None;
    }
    let is_stereo = matches!(decoded.channels, Some(Channels::Stereo));
    let frames = if is_stereo {
        decoded.samples.len() / 2
    } else {
        decoded.samples.len()
    };
    if frames < 64 {
        return None;
    }

    let mut raw_l = Vec::with_capacity(frames);
    let mut raw_r = Vec::with_capacity(frames);
    if is_stereo {
        for chunk in decoded.samples.chunks_exact(2) {
            raw_l.push(chunk[0]);
            raw_r.push(chunk[1]);
        }
    } else {
        raw_l.extend_from_slice(&decoded.samples);
        raw_r.extend_from_slice(&decoded.samples);
    }

    // Trim any leading near-silence before hammer contact so key response is instantaneous (<0.3 ms)
    let threshold = 0.0028_f32;
    let onset = raw_l
        .iter()
        .zip(raw_r.iter())
        .position(|(&l, &r)| l.abs().max(r.abs()) > threshold)
        .unwrap_or(0);
    let start = onset.saturating_sub(10);

    let mut left = raw_l.split_off(start);
    let mut right = raw_r.split_off(start);

    // Micro 10-sample de-click ramp at sample 0
    let ramp = left.len().min(10);
    for i in 0..ramp {
        let g = (i as f32) / (ramp as f32);
        left[i] *= g;
        right[i] *= g;
    }

    Some(SampleZone {
        root_midi,
        sample_rate: decoded.sample_rate,
        left,
        right,
    })
}
