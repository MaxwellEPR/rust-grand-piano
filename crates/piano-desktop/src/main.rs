//! `piano-desktop` — Native Rust Desktop Grand Piano Application (Zero Electron!)
//!
//! Architecture:
//! 1. Connects directly to the OS low-latency audio subsystem via `cpal` (CoreAudio on macOS,
//!    WASAPI on Windows, ALSA on Linux) and runs `piano_dsp::PianoEngine` on a real-time thread.
//! 2. Connects directly to hardware USB MIDI keyboards via `midir` (Note On/Off & CC64 Damper Pedal).
//! 3. Hosts an ultra-lightweight embedded Rust HTTP + Native IPC studio server (`std::net::TcpListener`)
//!    and automatically opens a native borderless desktop `--app` window (or falls back gracefully to
//!    WebAssembly DSP mode when launched with `--web-only` or on headless cloud VMs without a soundcard).

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use midir::{Ignore, MidiInput, MidiInputConnection};
use piano_dsp::repertoire::{repertoire_summary_json, song_to_json, PlayMode};
use piano_dsp::PianoEngine;
use std::env;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;

const SALAMANDER_YMC5_PACK: &[u8] = include_bytes!("../../../assets/salamander_c5.pak");

struct DesktopState {
    engine: Arc<Mutex<PianoEngine>>,
    native_audio_active: bool,
    midi_device_name: Option<String>,
    web_root: PathBuf,
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let web_only = args.iter().any(|a| a == "--web-only");
    let no_open = args.iter().any(|a| a == "--no-open") || web_only;
    let port: u16 = args
        .windows(2)
        .find(|w| w[0] == "--port")
        .and_then(|w| w[1].parse().ok())
        .unwrap_or(8788);
    let bind_addr = format!("127.0.0.1:{}", port);

    let web_root = locate_web_root();
    println!("==========================================================");
    println!("  CONCERT // Yamaha C5 Classical Grand Piano Studio (Rust)");
    println!("==========================================================");

    let mut initial_engine = PianoEngine::new(48000.0);
    if !web_only {
        if let Ok(zones) = initial_engine.load_ymc5_pack(SALAMANDER_YMC5_PACK) {
            println!(
                "[Samples] Loaded {} studio Yamaha C5 grand piano zones in pure Rust",
                zones
            );
        }
    }
    let engine = Arc::new(Mutex::new(initial_engine));

    // 1. Initialize Native Low-Latency OS Audio Output (`cpal`) unless `--web-only`
    let (_audio_stream, native_audio_active) = if web_only {
        println!("[Audio] Running in --web-only mode (Browser Rust WebAssembly DSP active)");
        (None, false)
    } else {
        init_native_cpal_audio(Arc::clone(&engine))
    };

    // 2. Initialize Hardware USB MIDI Input (`midir`) when native audio is active
    let (_midi_conn, midi_device_name) = if native_audio_active {
        init_hardware_midi(Arc::clone(&engine))
    } else {
        (None, None)
    };

    let state = Arc::new(DesktopState {
        engine,
        native_audio_active,
        midi_device_name,
        web_root,
    });

    let listener = TcpListener::bind(&bind_addr).unwrap_or_else(|e| {
        eprintln!("Failed to bind studio server on {}: {}", bind_addr, e);
        std::process::exit(1);
    });

    let url = format!("http://localhost:{}", port);
    println!("[Studio] Serving UI & Rust Wasm at {}", url);
    if state.native_audio_active {
        println!("[Audio]  Native OS Soundcard (cpal) ACTIVE — Sub-6ms direct Rust DSP");
    } else {
        println!("[Audio]  In-Browser Rust WebAssembly (.wasm) DSP ACTIVE");
    }
    if let Some(ref m) = state.midi_device_name {
        println!("[MIDI]   Connected to hardware MIDI keyboard: {}", m);
    }

    if !no_open {
        let launch_url = url.clone();
        thread::spawn(move || {
            thread::sleep(std::time::Duration::from_millis(250));
            open_desktop_app_window(&launch_url);
        });
    }

    for stream in listener.incoming().flatten() {
        let st = Arc::clone(&state);
        thread::spawn(move || {
            let _ = handle_http_connection(stream, &st);
        });
    }
}

fn locate_web_root() -> PathBuf {
    let exe_dir = env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()));
    let mut candidates = vec![PathBuf::from("web"), PathBuf::from("../../web")];
    if let Some(ref d) = exe_dir {
        candidates.push(d.join("web"));
        candidates.push(d.join("../../web"));
    }
    for c in candidates {
        if c.join("index.html").exists() {
            return c;
        }
    }
    PathBuf::from("web")
}

fn init_native_cpal_audio(engine: Arc<Mutex<PianoEngine>>) -> (Option<cpal::Stream>, bool) {
    let host = cpal::default_host();
    let Some(device) = host.default_output_device() else {
        println!("[Audio] No physical soundcard found; seamlessly using Rust WebAssembly DSP.");
        return (None, false);
    };
    let Ok(config) = device.default_output_config() else {
        println!("[Audio] Could not query default output config; falling back to Rust Wasm DSP.");
        return (None, false);
    };

    let sample_rate = config.sample_rate().0 as f32;
    let channels = config.channels() as usize;
    if let Ok(mut eng) = engine.lock() {
        eng.set_sample_rate(sample_rate);
    }

    let err_fn = |err| eprintln!("[cpal stream error]: {}", err);
    let stream_res = match config.sample_format() {
        cpal::SampleFormat::F32 => {
            let eng = Arc::clone(&engine);
            device.build_output_stream(
                &config.into(),
                move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                    if let Ok(mut e) = eng.lock() {
                        e.render_interleaved(data, channels);
                    }
                },
                err_fn,
                None,
            )
        }
        cpal::SampleFormat::I16 => {
            let eng = Arc::clone(&engine);
            device.build_output_stream(
                &config.into(),
                move |data: &mut [i16], _: &cpal::OutputCallbackInfo| {
                    let mut tmp = vec![0.0_f32; data.len()];
                    if let Ok(mut e) = eng.lock() {
                        e.render_interleaved(&mut tmp, channels);
                    }
                    for (dst, &src) in data.iter_mut().zip(tmp.iter()) {
                        *dst = (src.clamp(-1.0, 1.0) * 32767.0) as i16;
                    }
                },
                err_fn,
                None,
            )
        }
        _ => return (None, false),
    };

    match stream_res {
        Ok(stream) => {
            if stream.play().is_ok() {
                let dev_name = device.name().unwrap_or_else(|_| "Default Output".into());
                println!(
                    "[Audio] Initialized cpal device '{}' @ {} Hz ({} ch)",
                    dev_name, sample_rate, channels
                );
                (Some(stream), true)
            } else {
                (None, false)
            }
        }
        Err(_) => {
            println!("[Audio] Soundcard unavailable in sandbox; using Rust WebAssembly DSP.");
            (None, false)
        }
    }
}

fn init_hardware_midi(
    engine: Arc<Mutex<PianoEngine>>,
) -> (Option<MidiInputConnection<()>>, Option<String>) {
    let Ok(mut midi_in) = MidiInput::new("rust-grand-piano") else {
        return (None, None);
    };
    midi_in.ignore(Ignore::ActiveSense | Ignore::Time);
    let ports = midi_in.ports();
    let Some(port) = ports.first() else {
        return (None, None);
    };
    let port_name = midi_in
        .port_name(port)
        .unwrap_or_else(|_| "USB MIDI".into());

    let conn = midi_in
        .connect(
            port,
            "piano-midi-in",
            move |_stamp, msg, _| {
                if msg.len() < 3 {
                    return;
                }
                let status = msg[0] & 0xF0;
                let d1 = msg[1];
                let d2 = msg[2];
                if let Ok(mut eng) = engine.lock() {
                    match status {
                        0x90 if d2 > 0 => eng.note_on(d1, (d2 as f32) / 127.0),
                        0x90 | 0x80 => eng.note_off(d1),
                        0xB0 if d1 == 64 => eng.set_pedal(d2 >= 64),
                        _ => {}
                    }
                }
            },
            (),
        )
        .ok();

    if conn.is_some() {
        (conn, Some(port_name))
    } else {
        (None, None)
    }
}

fn open_desktop_app_window(url: &str) {
    // Prefer borderless native --app window if Chromium/Edge/Chrome is installed on desktop
    #[cfg(target_os = "macos")]
    {
        let chrome = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
        if std::path::Path::new(chrome).exists() {
            let _ = Command::new(chrome)
                .arg(format!("--app={}", url))
                .arg("--window-size=1280,760")
                .spawn();
            return;
        }
        let _ = Command::new("open").arg(url).spawn();
    }
    #[cfg(target_os = "windows")]
    {
        let app_arg = format!("--app={}", url);
        let status = Command::new("cmd")
            .args(["/C", "start", "", "msedge", &app_arg])
            .status();
        if status.map(|s| !s.success()).unwrap_or(true) {
            let _ = Command::new("cmd").args(["/C", "start", "", url]).spawn();
        }
    }
    #[cfg(target_os = "linux")]
    {
        for bin in ["google-chrome", "chromium", "chromium-browser", "brave-browser"] {
            if Command::new("which")
                .arg(bin)
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
            {
                let _ = Command::new(bin)
                    .arg(format!("--app={}", url))
                    .arg("--window-size=1280,760")
                    .spawn();
                return;
            }
        }
        let _ = Command::new("xdg-open").arg(url).spawn();
    }
}

fn handle_http_connection(
    mut stream: std::net::TcpStream,
    state: &DesktopState,
) -> std::io::Result<()> {
    let mut buf = [0_u8; 8192];
    let n = stream.read(&mut buf)?;
    if n == 0 {
        return Ok(());
    }
    let req = String::from_utf8_lossy(&buf[..n]);
    let first_line = req.lines().next().unwrap_or("");
    let mut parts = first_line.split_whitespace();
    let _method = parts.next().unwrap_or("GET");
    let raw_path = parts.next().unwrap_or("/");
    let (path, query) = raw_path.split_once('?').unwrap_or((raw_path, ""));

    // Native Rust Desktop IPC Endpoints
    if path == "/api/mode" {
        let midi_str = state
            .midi_device_name
            .as_deref()
            .unwrap_or("");
        let body = format!(
            "{{\"nativeAudio\":{},\"midiDevice\":\"{}\"}}",
            state.native_audio_active,
            midi_str.replace('"', "")
        );
        return write_response(&mut stream, "200 OK", "application/json", body.as_bytes());
    }

    if path == "/api/repertoire" {
        let json = if let Ok(eng) = state.engine.lock() {
            repertoire_summary_json(&eng.songs)
        } else {
            "[]".into()
        };
        return write_response(&mut stream, "200 OK", "application/json", json.as_bytes());
    }

    if path == "/api/song" {
        let id: usize = parse_query_param(query, "id")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let json = if let Ok(eng) = state.engine.lock() {
            let safe_id = id.min(eng.songs.len().saturating_sub(1));
            song_to_json(&eng.songs[safe_id])
        } else {
            "{}".into()
        };
        return write_response(&mut stream, "200 OK", "application/json", json.as_bytes());
    }

    if path == "/api/cmd" {
        if let Ok(mut eng) = state.engine.lock() {
            apply_native_cmd(&mut eng, query);
        }
        return write_response(&mut stream, "200 OK", "application/json", b"{\"ok\":true}");
    }

    if path == "/api/state" {
        let json = if let Ok(eng) = state.engine.lock() {
            let dep = eng.depressed_keys_mask();
            let wait = eng.waiting_keys_mask();
            format!(
                "{{\"voices\":{},\"beat\":{:.3},\"mode\":{},\"bpm\":{:.1},\"rec\":{},\"recSec\":{:.1},\"dep\":[{},{},{},{}],\"wait\":[{},{},{},{}]}}",
                eng.active_voice_count(),
                eng.song_beat,
                eng.play_mode as u8,
                eng.bpm,
                eng.recorder.is_recording,
                eng.recorder.recorded_seconds(),
                (dep & 0xFFFF_FFFF) as u32,
                ((dep >> 32) & 0xFFFF_FFFF) as u32,
                ((dep >> 64) & 0xFFFF_FFFF) as u32,
                ((dep >> 96) & 0xFFFF_FFFF) as u32,
                (wait & 0xFFFF_FFFF) as u32,
                ((wait >> 32) & 0xFFFF_FFFF) as u32,
                ((wait >> 64) & 0xFFFF_FFFF) as u32,
                ((wait >> 96) & 0xFFFF_FFFF) as u32,
            )
        } else {
            "{}".into()
        };
        return write_response(&mut stream, "200 OK", "application/json", json.as_bytes());
    }

    if path == "/api/stop-wav" {
        let wav_bytes = if let Ok(mut eng) = state.engine.lock() {
            eng.recorder.stop_and_encode().to_vec()
        } else {
            Vec::new()
        };
        return write_response(&mut stream, "200 OK", "audio/wav", &wav_bytes);
    }

    if path == "/salamander_c5.pak" {
        return write_response(
            &mut stream,
            "200 OK",
            "application/octet-stream",
            SALAMANDER_YMC5_PACK,
        );
    }

    // Serve static files from `web/`
    let rel = if path == "/" { "index.html" } else { path.trim_start_matches('/') };
    if rel.contains("..") {
        return write_response(&mut stream, "403 Forbidden", "text/plain", b"Forbidden");
    }
    let file_path = state.web_root.join(rel);
    if let Ok(bytes) = fs::read(&file_path) {
        let mime = mime_for_path(rel);
        write_response(&mut stream, "200 OK", mime, &bytes)
    } else if let Some(embedded) = embedded_web_asset(rel) {
        let mime = mime_for_path(rel);
        write_response(&mut stream, "200 OK", mime, embedded)
    } else {
        write_response(&mut stream, "404 Not Found", "text/plain", b"Not Found")
    }
}

fn mime_for_path(rel: &str) -> &'static str {
    if rel.ends_with(".html") {
        "text/html; charset=utf-8"
    } else if rel.ends_with(".css") {
        "text/css; charset=utf-8"
    } else if rel.ends_with(".js") {
        "application/javascript; charset=utf-8"
    } else if rel.ends_with(".wasm") {
        "application/wasm"
    } else if rel.ends_with(".webmanifest") || rel.ends_with(".json") {
        "application/manifest+json; charset=utf-8"
    } else if rel.ends_with(".svg") {
        "image/svg+xml"
    } else {
        "application/octet-stream"
    }
}

fn embedded_web_asset(rel: &str) -> Option<&'static [u8]> {
    match rel {
        "index.html" => Some(include_bytes!("../../../web/index.html")),
        "style.css" => Some(include_bytes!("../../../web/style.css")),
        "app.js" => Some(include_bytes!("../../../web/app.js")),
        "js_engine.js" => Some(include_bytes!("../../../web/js_engine.js")),
        "repertoire_data.js" => Some(include_bytes!("../../../web/repertoire_data.js")),
        "piano_wasm.wasm" => Some(include_bytes!("../../../web/piano_wasm.wasm")),
        "manifest.webmanifest" => Some(include_bytes!("../../../web/manifest.webmanifest")),
        "sw.js" => Some(include_bytes!("../../../web/sw.js")),
        _ => None,
    }
}

fn parse_query_param<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == key {
                return Some(v);
            }
        }
    }
    None
}

fn apply_native_cmd(eng: &mut PianoEngine, query: &str) {
    let Some(op) = parse_query_param(query, "op") else {
        return;
    };
    match op {
        "on" => {
            let m: u8 = parse_query_param(query, "m").and_then(|v| v.parse().ok()).unwrap_or(60);
            let vel: f32 = parse_query_param(query, "v").and_then(|v| v.parse().ok()).unwrap_or(0.8);
            eng.note_on(m, vel);
        }
        "off" => {
            let m: u8 = parse_query_param(query, "m").and_then(|v| v.parse().ok()).unwrap_or(60);
            eng.note_off(m);
        }
        "pedal" => {
            let d: u8 = parse_query_param(query, "d").and_then(|v| v.parse().ok()).unwrap_or(0);
            eng.set_pedal(d != 0);
        }
        "inst" => {
            let id: u8 = parse_query_param(query, "id").and_then(|v| v.parse().ok()).unwrap_or(0);
            eng.set_instrument(id);
        }
        "vol" => {
            if let Some(v) = parse_query_param(query, "v").and_then(|s| s.parse::<f32>().ok()) {
                eng.volume = v.clamp(0.0, 1.2);
            }
        }
        "rev" => {
            if let Some(v) = parse_query_param(query, "v").and_then(|s| s.parse::<f32>().ok()) {
                eng.set_reverb_mix(v);
            }
        }
        "trans" => {
            if let Some(t) = parse_query_param(query, "v").and_then(|s| s.parse::<i8>().ok()) {
                eng.transpose = t.clamp(-12, 12);
            }
        }
        "bpm" => {
            if let Some(b) = parse_query_param(query, "v").and_then(|s| s.parse::<f32>().ok()) {
                eng.bpm = b.clamp(30.0, 240.0);
            }
        }
        "metro" => {
            let on: u8 = parse_query_param(query, "v").and_then(|v| v.parse().ok()).unwrap_or(0);
            eng.metronome_enabled = on != 0;
        }
        "load_song" => {
            let id: usize = parse_query_param(query, "id").and_then(|v| v.parse().ok()).unwrap_or(0);
            let mode: u8 = parse_query_param(query, "mode").and_then(|v| v.parse().ok()).unwrap_or(0);
            eng.load_song(id, PlayMode::from_u8(mode));
        }
        "mode" => {
            let mode: u8 = parse_query_param(query, "v").and_then(|v| v.parse().ok()).unwrap_or(0);
            eng.set_play_mode(PlayMode::from_u8(mode));
        }
        "seek" => {
            if let Some(b) = parse_query_param(query, "b").and_then(|s| s.parse::<f32>().ok()) {
                eng.seek_song_beat(b);
            }
        }
        "rec_start" => eng.recorder.start(),
        "panic" => eng.panic_all_off(),
        _ => {}
    }
}

fn write_response(
    stream: &mut std::net::TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
) -> std::io::Result<()> {
    let header = format!(
        "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n",
        status,
        content_type,
        body.len()
    );
    stream.write_all(header.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}
