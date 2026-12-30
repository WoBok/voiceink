<p align="center">
  <img src="assets/icon.svg" width="80" alt="VoiceInk Icon" />
</p>

<h1 align="center">VoiceInk · 声印</h1>

<p align="center">
  Local Windows 11 desktop video/audio-to-text app powered by <strong>Fun-ASR-Nano-2512</strong>, <strong>SenseVoiceSmall</strong> &amp; <strong>fsmn-vad</strong><br />
  Tauri v2 · React 19 · SQLite · MCP / CLI
</p>

<p align="center">
  <strong>English</strong> | <a href="README.zh-CN.md">简体中文</a>
</p>

---

## Features

- **Dual-Model Local Transcription**: Drag and drop audio, video, or folders to extract 16 kHz audio via FFmpeg, segment speech with `fsmn-vad`, and transcribe locally with high-accuracy `Fun-ASR-Nano-2512` or high-speed `SenseVoiceSmall`.
- **AI Agent Control (MCP / CLI / HTTP)**: Full programmatic control for AI agents and scripts—covering transcription, progress waiting, history search, transcript proofreading write-back, batch export, queue management, and model/rule configuration. Read/export operations run offline with zero startup overhead; write operations launch a headless background service on demand and auto-exit when idle.
- **Lightweight Installer**: The NSIS package is ~3.2 MB and ships the desktop app, worker scripts, `voiceink-mcp.exe`, and `voiceink-cli.exe`, without bundling Python, PyTorch, CUDA, FFmpeg, or model weights.
- **Environment Check & Setup**: Automatically locates local Python and FFmpeg installations. When dependencies are missing, generates a diagnostic prompt for coding agents to configure an isolated environment and update `config.json`.
- **Isolated Worker Process**: Runs inference in a separate Python process managed by a Windows Job Object, terminating the worker to release VRAM on manual unload, idle timeout, or exit.
- **Review & Lossless Filtering**: Provides plain-text and timeline views, inline sentence editing, and cached hotword re-runs. Includes tiered lossless filler filtering with custom terms and regex rules without altering raw transcripts.
- **Queue & Export**: Supports drag-and-drop queue reordering, prioritization, checkpoint pause/resume, full-text history search, and single-file, directory, or batch export to `.txt`, `.srt`, and `.md` (UTF-8 with BOM, CRLF).

## Download & Quick Start

1. Download `VoiceInk_0.2.0_x64-setup.exe` from [Releases](https://github.com/WoBok/voiceink/releases) and install.
2. Launch VoiceInk. If your environment is not ready, click the status bar to run the preflight check or copy the Agent repair prompt to set up an isolated environment automatically.
3. Select a model directory to download your preferred ASR model and `fsmn-vad`, then drag in any video or audio file to start transcribing.

## AI Agent Integration & Usage

The installation directory (default: `%LOCALAPPDATA%\VoiceInk\`) includes `voiceink-mcp.exe` (MCP server) and `voiceink-cli.exe` (CLI tool).

### 1. Enable AI Control

Open **Settings → AI Control Interface** and toggle **Enable AI Control Interface** (takes effect immediately):
- **Allow Headless Background Launch**: Allows agents to start a windowless background service on demand when the desktop app is closed, with automatic idle shutdown.
- **Allow Delete & Overwrite Operations**: Disabled by default; enable only if agents should be permitted to delete history records, clear queues, or overwrite existing exported files.

### 2. Connect via MCP (Recommended)

Click **Copy MCP Config** in Settings and paste it into your MCP-compatible client (e.g., Claude Desktop, Cursor, Codex, Antigravity):

```json
{
  "mcpServers": {
    "voiceink": {
      "command": "C:\\Users\\<Username>\\AppData\\Local\\VoiceInk\\voiceink-mcp.exe",
      "args": []
    }
  }
}
```

Exposes 21 built-in tools for natural-language control:
- **Transcription & Queue**: Submit files or folders for transcription, wait for completion, control task execution, prioritize items, and batch-manage or reorder queues.
- **Search, Proofreading & Export**: List tasks and history, run full-text search, read transcripts in pages, write back proofread edits, and export single files, directories, or batches.
- **Config, Rules & Models**: Read and update app settings, manage hotwords and filler rules incrementally, run preflight diagnostics, load, switch, or download models, and release VRAM.

### 3. Use via CLI

Click **Copy CLI Guide** in Settings or invoke directly from a terminal (`--json` recommended for structured output):

```powershell
voiceink-cli.exe status --json
voiceink-cli.exe transcribe "D:\Videos\demo.mp4" --wait-seconds 60 --json
voiceink-cli.exe search "keyword" --json
voiceink-cli.exe export <task_id> --format txt --output-path "D:\Notes" --json
voiceink-cli.exe rules set --add-filler-word "um" --json
```

See [docs/SKILL.md](docs/SKILL.md) and [docs/AI_CONTROL_SPEC.md](docs/AI_CONTROL_SPEC.md) for the complete command reference and protocol specification.

## Requirements

- Windows 11 x64
- NVIDIA GPU with CUDA-capable driver
- Python 3.10–3.12 x64 (isolated virtual environment recommended) with CUDA PyTorch, `funasr`, `modelscope`, `torchaudio`, `soundfile`, `numpy`, and `sentencepiece`
- FFmpeg (`ffmpeg.exe` + `ffprobe.exe`)

## Build from Source

```powershell
npm install
npm run tauri dev
```

Build the Windows NSIS installer bundled with CLI and MCP binaries:

```powershell
cargo build --release --manifest-path src-tauri/Cargo.toml --bin voiceink-cli --bin voiceink-mcp
npx tauri build --config src-tauri/tauri.bundle.conf.json
```

The installer is output to `src-tauri\target\release\bundle\nsis\`. For architecture and specifications, see [docs/SPEC.md](docs/SPEC.md).

## License

[MIT](LICENSE) © 2026 WoBok
