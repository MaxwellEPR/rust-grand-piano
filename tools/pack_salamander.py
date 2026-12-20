#!/usr/bin/env python3
"""Pack the 30 chromatic Yamaha C5 (Salamander Grand Piano, CC-BY 3.0) MP3 samples into one binary pack.

Format:
  magic:   4 bytes  b"YMC5"
  count:   u32 LE   number of samples (30)
  entries: repeated `count` times:
    midi:  u8       root MIDI note (21..=108)
    size:  u32 LE   MP3 byte length
    data:  [u8; size]
"""
import pathlib, struct

PITCH_OFFSET = {"C": 0, "Ds": 3, "Fs": 6, "A": 9}

def note_to_midi(name: str) -> int:
    for prefix, semi in sorted(PITCH_OFFSET.items(), key=lambda kv: -len(kv[0])):
        if name.startswith(prefix):
            octv = int(name[len(prefix):])
            return (octv + 1) * 12 + semi
    raise ValueError(f"Unknown note {name}")

def main():
    root = pathlib.Path(__file__).resolve().parent.parent
    src_dir = root / "assets" / "salamander"
    entries = []
    for mp3_path in sorted(src_dir.glob("*.mp3")):
        midi = note_to_midi(mp3_path.stem)
        data = mp3_path.read_bytes()
        entries.append((midi, mp3_path.stem, data))
    entries.sort(key=lambda e: e[0])
    assert len(entries) == 30, f"Expected 30 samples, got {len(entries)}"

    out = bytearray(b"YMC5")
    out += struct.pack("<I", len(entries))
    for midi, stem, data in entries:
        out += struct.pack("<BI", midi, len(data))
        out += data

    pak_path = root / "assets" / "salamander_c5.pak"
    pak_path.write_bytes(out)
    web_pak = root / "web" / "salamander_c5.pak"
    web_pak.write_bytes(out)
    print(f"Packed {len(entries)} Yamaha C5 samples -> {pak_path} ({len(out)/1024:.1f} KB)")
    print("MIDI roots:", [e[0] for e in entries])

if __name__ == "__main__":
    main()
