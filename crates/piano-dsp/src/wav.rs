//! Pure Rust 16-Bit Stereo PCM RIFF `.wav` Master Recorder & Encoder

pub struct WavRecorder {
    pub is_recording: bool,
    sample_rate: u32,
    max_frames: usize,
    pcm_interleaved_i16: Vec<i16>,
    last_encoded_wav: Vec<u8>,
}

impl WavRecorder {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            is_recording: false,
            sample_rate,
            max_frames: (sample_rate as usize) * 180, // up to 3 minutes stereo
            pcm_interleaved_i16: Vec::new(),
            last_encoded_wav: Vec::new(),
        }
    }

    pub fn set_sample_rate(&mut self, sr: u32) {
        self.sample_rate = sr;
        self.max_frames = (sr as usize) * 180;
    }

    pub fn start(&mut self) {
        self.pcm_interleaved_i16.clear();
        self.last_encoded_wav.clear();
        self.is_recording = true;
    }

    #[inline]
    pub fn push_stereo(&mut self, l: f32, r: f32) {
        if !self.is_recording {
            return;
        }
        if self.pcm_interleaved_i16.len() / 2 >= self.max_frames {
            self.is_recording = false;
            return;
        }
        let il = (l.clamp(-1.0, 1.0) * 32767.0) as i16;
        let ir = (r.clamp(-1.0, 1.0) * 32767.0) as i16;
        self.pcm_interleaved_i16.push(il);
        self.pcm_interleaved_i16.push(ir);
    }

    pub fn recorded_seconds(&self) -> f32 {
        (self.pcm_interleaved_i16.len() / 2) as f32 / (self.sample_rate.max(1) as f32)
    }

    pub fn stop_and_encode(&mut self) -> &[u8] {
        self.is_recording = false;
        let num_samples = self.pcm_interleaved_i16.len();
        let data_bytes = (num_samples * 2) as u32;
        let mut wav = Vec::with_capacity(44 + data_bytes as usize);

        let num_channels: u16 = 2;
        let bits_per_sample: u16 = 16;
        let block_align: u16 = num_channels * (bits_per_sample / 8);
        let byte_rate: u32 = self.sample_rate * (block_align as u32);

        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16_u32.to_le_bytes());
        wav.extend_from_slice(&1_u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&num_channels.to_le_bytes());
        wav.extend_from_slice(&self.sample_rate.to_le_bytes());
        wav.extend_from_slice(&byte_rate.to_le_bytes());
        wav.extend_from_slice(&block_align.to_le_bytes());
        wav.extend_from_slice(&bits_per_sample.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_bytes.to_le_bytes());

        for &sample in &self.pcm_interleaved_i16 {
            wav.extend_from_slice(&sample.to_le_bytes());
        }

        self.pcm_interleaved_i16.clear();
        self.last_encoded_wav = wav;
        &self.last_encoded_wav
    }

    pub fn last_wav_bytes(&self) -> &[u8] {
        &self.last_encoded_wav
    }
}
