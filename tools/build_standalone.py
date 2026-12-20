#!/usr/bin/env python3
"""Bundle web/ (HTML + CSS + JS + Rust .wasm + 30 Yamaha C5 Grand Piano samples + Rust Cargo workspace source)
into one self-contained HTML file."""
import base64, json, pathlib, re, sys

root = pathlib.Path(__file__).resolve().parent.parent
web = root / "web"
out = pathlib.Path(sys.argv[1]) if len(sys.argv) > 1 else root / "dist" / "concert_rust_piano.html"

html = (web / "index.html").read_text()
css = (web / "style.css").read_text()
js = (web / "app.js").read_text()
wasm_b64 = base64.b64encode((web / "piano_wasm.wasm").read_bytes()).decode()
pak_b64 = base64.b64encode((root / "assets" / "salamander_c5.pak").read_bytes()).decode()

# Collect all text source files so clicking "⬇ 源码" inside the standalone HTML exports a full buildable Cargo .zip!
source_files = {}
for rel in ["Cargo.toml", "Cargo.lock", "README.md"]:
    p = root / rel
    if p.exists():
        source_files[rel] = p.read_text()
for pattern in [
    "crates/**/*.toml",
    "crates/**/*.rs",
    "tools/*.py",
    "tools/*.js",
    "web/*.html",
    "web/*.css",
    "web/*.js",
    "web/*.webmanifest",
]:
    for p in sorted(root.glob(pattern)):
        rel = p.relative_to(root).as_posix()
        source_files[rel] = p.read_text()
src_json = json.dumps(source_files, ensure_ascii=False)

# Standalone: no desktop /api probing, no external fetch of .wasm or .pak, no service worker.
js = js.replace(
    "const res = await fetch('/api/mode', { cache: 'no-store' });",
    "if (window.__STANDALONE_WASM_B64__) throw 0;\n      const res = await fetch('/api/mode', { cache: 'no-store' });",
)
js, n = re.subn(
    r"const wasmResp = await fetch\('\./piano_wasm\.wasm'\);\s*const wasmBytes = await wasmResp\.arrayBuffer\(\);",
    "let wasmBytes;\n      if (window.__STANDALONE_WASM_B64__) {\n        const bin = atob(window.__STANDALONE_WASM_B64__);\n        window.__STANDALONE_WASM_B64__ = null;\n        wasmBytes = new Uint8Array(bin.length);\n        for (let i = 0; i < bin.length; i++) wasmBytes[i] = bin.charCodeAt(i);\n      } else {\n        wasmBytes = await (await fetch('./piano_wasm.wasm')).arrayBuffer();\n      }",
    js,
)
assert n == 1, "wasm loader patch failed"
js = js.replace(
    "if ('serviceWorker' in navigator && location.protocol.startsWith('http'))",
    "if (false && 'serviceWorker' in navigator)",
)

html = re.sub(r'\s*<link rel="manifest"[^>]*>', "", html)
html = html.replace('<link rel="stylesheet" href="./style.css" />', "<style>\n" + css + "\n</style>")

# Classic (non-module) script: robust across file:// and embedded sandboxed preview hosts.
js = re.sub(r"^export (function|class|const)", r"\1", js, flags=re.M)
js = "(function () {\n" + js + "\n})();"
data_js = (web / "repertoire_data.js").read_text()
engine_js = (web / "js_engine.js").read_text()
esc = lambda s: s.replace("</script", "<\\/script")

html = html.replace('<script src="./repertoire_data.js"></script>', "<script>\n" + esc(data_js) + "\n</script>")
html = html.replace('<script src="./js_engine.js"></script>', "<script>\n" + esc(engine_js) + "\n</script>")
html = html.replace(
    '<script type="module" src="./app.js"></script>',
    "<script>\nwindow.__RUST_SOURCE_FILES__ = " + esc(src_json) + ";\n"
    'window.__SALAMANDER_PAK_B64__ = "' + pak_b64 + '";\n'
    'window.__STANDALONE_WASM_B64__ = "' + wasm_b64 + '";\n</script>\n'
    "<script>\n" + esc(js) + "\n</script>",
)
assert 'src="./' not in html, "unbundled local reference left"
out.parent.mkdir(parents=True, exist_ok=True)
out.write_text(html)
print(f"wrote {out} ({out.stat().st_size / 1024 / 1024:.2f} MB, {len(source_files)} source files embedded)")
