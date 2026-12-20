//! `piano-wasm` — Direct C-ABI WebAssembly Audio DSP & Sequencer Module
//! Exposes zero-copy planar `f32` audio buffers directly in Wasm linear memory.

use piano_dsp::repertoire::{repertoire_summary_json, song_to_json, PlayMode};
use piano_dsp::sampler::SampleBank;
use piano_dsp::PianoEngine;
use std::cell::RefCell;
use std::sync::Arc;

pub const MAX_BLOCK_FRAMES: usize = 4096;

struct WasmPianoContext {
    engine: PianoEngine,
    left_buf: Vec<f32>,
    right_buf: Vec<f32>,
    json_scratch: Vec<u8>,
    pack_scratch: Vec<u8>,
}

impl WasmPianoContext {
    fn new(sample_rate: f32, bank: Arc<SampleBank>) -> Self {
        Self {
            engine: PianoEngine::new_with_bank(sample_rate, bank),
            left_buf: vec![0.0_f32; MAX_BLOCK_FRAMES],
            right_buf: vec![0.0_f32; MAX_BLOCK_FRAMES],
            json_scratch: Vec::new(),
            pack_scratch: Vec::new(),
        }
    }
}

thread_local! {
    static CTX: RefCell<Option<WasmPianoContext>> = const { RefCell::new(None) };
}

fn with_ctx<R>(f: impl FnOnce(&mut WasmPianoContext) -> R) -> R {
    CTX.with(|cell| {
        let mut borrow = cell.borrow_mut();
        if borrow.is_none() {
            *borrow = Some(WasmPianoContext::new(48000.0, Arc::new(SampleBank::empty())));
        }
        f(borrow.as_mut().unwrap())
    })
}

#[no_mangle]
pub extern "C" fn piano_init(sample_rate: f32) {
    CTX.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let existing_bank = borrow
            .as_ref()
            .map(|c| Arc::clone(&c.engine.sample_bank))
            .unwrap_or_else(|| Arc::new(SampleBank::empty()));
        *borrow = Some(WasmPianoContext::new(sample_rate, existing_bank));
    });
}

#[no_mangle]
pub extern "C" fn piano_alloc_pack(byte_len: u32) -> *mut u8 {
    with_ctx(|c| {
        c.pack_scratch.clear();
        c.pack_scratch.resize(byte_len as usize, 0);
        c.pack_scratch.as_mut_ptr()
    })
}

#[no_mangle]
pub extern "C" fn piano_load_pack() -> u32 {
    with_ctx(|c| {
        let pack = std::mem::take(&mut c.pack_scratch);
        match c.engine.load_ymc5_pack(&pack) {
            Ok(zones) => zones as u32,
            Err(_) => 0,
        }
    })
}

#[no_mangle]
pub extern "C" fn piano_loaded_zones() -> u32 {
    with_ctx(|c| c.engine.sample_bank.zones.len() as u32)
}

#[no_mangle]
pub extern "C" fn piano_note_on(midi: u8, velocity: f32) {
    with_ctx(|c| c.engine.note_on(midi, velocity));
}

#[no_mangle]
pub extern "C" fn piano_note_off(midi: u8) {
    with_ctx(|c| c.engine.note_off(midi));
}

#[no_mangle]
pub extern "C" fn piano_set_pedal(down: u8) {
    with_ctx(|c| c.engine.set_pedal(down != 0));
}

#[no_mangle]
pub extern "C" fn piano_set_instrument(id: u8) {
    with_ctx(|c| c.engine.set_instrument(id));
}

#[no_mangle]
pub extern "C" fn piano_set_volume(vol: f32) {
    with_ctx(|c| c.engine.volume = vol.clamp(0.0, 1.2));
}

#[no_mangle]
pub extern "C" fn piano_set_reverb(mix: f32) {
    with_ctx(|c| c.engine.set_reverb_mix(mix));
}

#[no_mangle]
pub extern "C" fn piano_set_transpose(semitones: i32) {
    with_ctx(|c| c.engine.transpose = semitones.clamp(-12, 12) as i8);
}

#[no_mangle]
pub extern "C" fn piano_set_bpm(bpm: f32) {
    with_ctx(|c| c.engine.bpm = bpm.clamp(30.0, 240.0));
}

#[no_mangle]
pub extern "C" fn piano_get_bpm() -> f32 {
    with_ctx(|c| c.engine.bpm)
}

#[no_mangle]
pub extern "C" fn piano_set_metronome(enabled: u8) {
    with_ctx(|c| c.engine.metronome_enabled = enabled != 0);
}

#[no_mangle]
pub extern "C" fn piano_panic() {
    with_ctx(|c| c.engine.panic_all_off());
}

#[no_mangle]
pub extern "C" fn piano_load_song(song_id: u32, mode: u8) {
    with_ctx(|c| c.engine.load_song(song_id as usize, PlayMode::from_u8(mode)));
}

#[no_mangle]
pub extern "C" fn piano_set_play_mode(mode: u8) {
    with_ctx(|c| c.engine.set_play_mode(PlayMode::from_u8(mode)));
}

#[no_mangle]
pub extern "C" fn piano_get_play_mode() -> u8 {
    with_ctx(|c| c.engine.play_mode as u8)
}

#[no_mangle]
pub extern "C" fn piano_seek_beat(beat: f32) {
    with_ctx(|c| c.engine.seek_song_beat(beat));
}

#[no_mangle]
pub extern "C" fn piano_get_song_beat() -> f32 {
    with_ctx(|c| c.engine.song_beat)
}

#[no_mangle]
pub extern "C" fn piano_active_voices() -> u32 {
    with_ctx(|c| c.engine.active_voice_count() as u32)
}

#[no_mangle]
pub extern "C" fn piano_depressed_mask_word(word_idx: u32) -> u32 {
    with_ctx(|c| {
        let mask = c.engine.depressed_keys_mask();
        let shift = (word_idx.min(3)) * 32;
        ((mask >> shift) & 0xFFFF_FFFF) as u32
    })
}

#[no_mangle]
pub extern "C" fn piano_waiting_mask_word(word_idx: u32) -> u32 {
    with_ctx(|c| {
        let mask = c.engine.waiting_keys_mask();
        let shift = (word_idx.min(3)) * 32;
        ((mask >> shift) & 0xFFFF_FFFF) as u32
    })
}

#[no_mangle]
pub extern "C" fn piano_render(frames: u32) -> u32 {
    let n = (frames as usize).min(MAX_BLOCK_FRAMES);
    with_ctx(|c| {
        c.engine
            .render_planar(&mut c.left_buf[..n], &mut c.right_buf[..n]);
    });
    n as u32
}

#[no_mangle]
pub extern "C" fn piano_left_ptr() -> *const f32 {
    with_ctx(|c| c.left_buf.as_ptr())
}

#[no_mangle]
pub extern "C" fn piano_right_ptr() -> *const f32 {
    with_ctx(|c| c.right_buf.as_ptr())
}

#[no_mangle]
pub extern "C" fn piano_prepare_repertoire_json() -> u32 {
    with_ctx(|c| {
        let s = repertoire_summary_json(&c.engine.songs);
        c.json_scratch = s.into_bytes();
        c.json_scratch.len() as u32
    })
}

#[no_mangle]
pub extern "C" fn piano_prepare_song_json(song_id: u32) -> u32 {
    with_ctx(|c| {
        let id = (song_id as usize).min(c.engine.songs.len().saturating_sub(1));
        let s = song_to_json(&c.engine.songs[id]);
        c.json_scratch = s.into_bytes();
        c.json_scratch.len() as u32
    })
}

#[no_mangle]
pub extern "C" fn piano_json_ptr() -> *const u8 {
    with_ctx(|c| c.json_scratch.as_ptr())
}

#[no_mangle]
pub extern "C" fn piano_start_recording() {
    with_ctx(|c| c.engine.recorder.start());
}

#[no_mangle]
pub extern "C" fn piano_is_recording() -> u8 {
    with_ctx(|c| u8::from(c.engine.recorder.is_recording))
}

#[no_mangle]
pub extern "C" fn piano_recorded_sec() -> f32 {
    with_ctx(|c| c.engine.recorder.recorded_seconds())
}

#[no_mangle]
pub extern "C" fn piano_stop_recording() -> u32 {
    with_ctx(|c| c.engine.recorder.stop_and_encode().len() as u32)
}

#[no_mangle]
pub extern "C" fn piano_wav_ptr() -> *const u8 {
    with_ctx(|c| c.engine.recorder.last_wav_bytes().as_ptr())
}
