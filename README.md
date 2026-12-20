# CONCERT // Rust 古典三角钢琴模拟器 (Yamaha C5 实录采样 · Desktop + Web)

零 Electron、零电子琴合成音色的跨平台 **纯 Rust 古典原声三角钢琴模拟器**。内置录音室实录 **Yamaha C5 三角钢琴**（Salamander Grand Piano, CC-BY 3.0 by Alexander Holm）全 88 键 30 音区立体声采样，同一套 `piano-dsp` Rust 声学核心同时编译为 **原生桌面二进制程序 (`cpal` 声卡直出 + `midir` 硬件 MIDI)** 与 **WebAssembly 网页端 (`piano_wasm.wasm`)**。

## Workspace 架构

```text
rust-grand-piano/
├── Cargo.toml                  # Rust Workspace (opt-level=3, LTO, panic=abort)
├── assets/
│   └── salamander_c5.pak       # 30 音区 Yamaha C5 实录立体声采样包 (A0..C8, 最大变调 ±1 半音)
├── crates/
│   ├── piano-dsp/              # 纯安全 Rust (#![forbid(unsafe_code)]) MP3 解码、三次 Hermite 插值采样器、混响、曲库音序器与 WAV 编码器
│   ├── piano-wasm/             # 零拷贝 WebAssembly C-ABI 导出模块 (~168KB .wasm)
│   └── piano-desktop/          # 原生桌面应用 (~2.6MB 单文件含全部真琴采样：cpal 声卡直出 + midir USB MIDI + 内嵌服务)
├── tools/
│   ├── pack_salamander.py      # 打包 30 音区 Yamaha C5 MP3 为 YMC5 二进制包
│   ├── build_standalone.py     # 构建单文件离线 HTML (内嵌 .wasm + 真琴采样 + 源码导出)
│   └── render_demo.js          # 使用 Rust Wasm 离线渲染无损 WAV 试听
└── web/                        # 3D 钢琴键盘、60fps 双向音符瀑布流、PWA 离线桌面支持
```

## 核心声学与功能亮点

1. **88 键 Yamaha C5 真琴实录多音区采样 (`crates/piano-dsp/src/sampler.rs` & `voice.rs`)**：
   - 纯 Rust 解码 30 个音区实录采样，`f64` 相位精度 4 点 Catmull-Rom 三次 Hermite 样条插值。
   - **4 档纯古典原声调校**（无电子琴音色）：`古典三角钢琴`（默认原声）、`音乐厅大钢琴`、`柔和古典立式琴`、`明亮独奏钢琴`。
   - 还原真钢琴高音区（`G6` / MIDI 91 及以上）无制音器自然余振、羊毛毡制音器落弦阻尼及力度动态槌毡低通响应。
2. **自然木质音乐厅混响 (`reverb.rs`)**：踩下延音踏板自动增强交感共鸣。
3. **双向 60fps 瀑布流 & 5 首古典名曲跟弹教学 (`repertoire.rs`)**：
   - 内置 *巴赫 C 大调前奏曲 (BWV 846)*、*帕赫贝尔 D 大调卡农*、*贝多芬 致爱丽丝*、*德彪西 月光曲*、*欢乐颂*，支持 **自动演奏** 与 **跟弹教学（左手自动伴奏，右手等待按键）**。
4. **Rust 16-bit 无损立体声 WAV 录音导出 (`wav.rs`)** + **双排电脑键盘 (`Z-M` / `Q-]`) + 空格延音踏板 + 硬件 USB MIDI**。

## 本地编译与运行

> **Linux 依赖提示**：首次在 Ubuntu/Debian 编译原生音频版需安装 ALSA 开发头文件：`sudo apt-get install -y libasound2-dev pkg-config`（Windows 与 macOS 无需额外依赖）。

### 1. 原生桌面模式（Windows / macOS / Linux）
```bash
cargo run --release -p piano-desktop
```
自动加载内嵌的 30 音区 Yamaha C5 真琴采样，连接系统低延迟声卡（WASAPI / CoreAudio / ALSA）与 USB MIDI 键盘，并弹出独立桌面窗口。

### 2. 重新编译 WebAssembly 与单文件离线网页
```bash
rustup target add wasm32-unknown-unknown
cargo build --release --target wasm32-unknown-unknown -p piano-wasm
cp target/wasm32-unknown-unknown/release/piano_wasm.wasm web/piano_wasm.wasm
python3 tools/build_standalone.py
```
生成的 `dist/concert_rust_piano.html` 双击即可在任何浏览器离线运行。
