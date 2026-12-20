// Render a classical piano demo through the Rust Wasm engine (with real Yamaha C5 recordings!) to WAV.
// usage: node tools/render_demo.js out.wav [instrument]
const fs = require('fs');
const path = require('path');
const out = process.argv[2] || 'demo.wav';
const inst = Number(process.argv[3] || 0);
const root = path.join(__dirname, '..');
const web = path.join(root, 'web');

const wasmBytes = fs.readFileSync(path.join(web, 'piano_wasm.wasm'));
const packBytes = fs.readFileSync(path.join(root, 'assets', 'salamander_c5.pak'));
const e = new WebAssembly.Instance(new WebAssembly.Module(wasmBytes), {}).exports;

const SR = 48000;
e.piano_init(SR);
const packPtr = e.piano_alloc_pack(packBytes.length);
new Uint8Array(e.memory.buffer, packPtr, packBytes.length).set(packBytes);
const zones = e.piano_load_pack();

e.piano_set_instrument(inst);
e.piano_set_reverb(0.18);
e.piano_start_recording();

// Classical excerpt: Bach BWV 846 opening arpeggio + warm Chopin-style Cmaj7/G13 chords + full-register notes
const evs = [];
// Bar 1 of Bach Prelude in C Major (BWV 846) with sustain pedal
[60, 64, 67, 72, 76, 67, 72, 76, 60, 64, 67, 72, 76, 67, 72, 76].forEach((m, i) => {
  evs.push([0.08 + i * 0.19, m, i % 8 === 0 ? 0.72 : (i % 8 === 1 ? 0.65 : 0.60), 0.35]);
});
// Bar 2 (Dm7/C)
[60, 62, 69, 74, 77, 69, 74, 77, 60, 62, 69, 74, 77, 69, 74, 77].forEach((m, i) => {
  evs.push([3.20 + i * 0.19, m, i % 8 === 0 ? 0.74 : 0.62, 0.35]);
});
// Rich sustained classical C Major concert grand chord
[[36, 0.78], [48, 0.75], [55, 0.72], [64, 0.76], [67, 0.74], [72, 0.82]].forEach(([m, v], i) => {
  evs.push([6.45 + i * 0.018, m, v, 3.1]);
});

const total = 10.2;
const block = 480;
let t = 0;
const L = [];
const offs = [];
const t0 = Date.now();
e.piano_set_pedal(1);
while (t < total) {
  if (Math.abs(t - 3.16) < 0.012 || Math.abs(t - 6.38) < 0.012) e.piano_set_pedal(0);
  if (Math.abs(t - 3.22) < 0.012 || Math.abs(t - 6.46) < 0.012) e.piano_set_pedal(1);
  for (const ev of evs) {
    if (ev[0] >= t && ev[0] < t + block / SR) {
      e.piano_note_on(ev[1], ev[2]);
      offs.push([ev[0] + ev[3], ev[1]]);
    }
  }
  for (let i = offs.length - 1; i >= 0; i--) {
    if (offs[i][0] < t + block / SR) {
      e.piano_note_off(offs[i][1]);
      offs.splice(i, 1);
    }
  }
  const n = e.piano_render(block);
  L.push(...new Float32Array(e.memory.buffer, e.piano_left_ptr(), n));
  t += n / SR;
}
const ms = Date.now() - t0;
const len = e.piano_stop_recording();
fs.writeFileSync(out, Buffer.from(new Uint8Array(e.memory.buffer, e.piano_wav_ptr(), len)));
let peak = 0;
for (const x of L) peak = Math.max(peak, Math.abs(x));
console.log(`Yamaha C5 (${zones} zones) inst${inst}: peak=${peak.toFixed(3)}, wav=${(len/1024).toFixed(0)}KB, rendered ${total}s in ${ms}ms`);
