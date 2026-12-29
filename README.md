<p align="center">
  <img src="assets/icon.svg" width="80" alt="VoiceInk Icon" />
</p>

<h1 align="center">VoiceInk · 声印</h1>

<p align="center">
  Local Windows 11 desktop video/audio-to-text app powered by <strong>Fun-ASR-Nano-2512</strong> &amp; <strong>fsmn-vad</strong><br />
  Tauri v2 · React 19 · SQLite
</p>

<p align="center">
  <strong>English</strong> | <a href="README.zh-CN.md">简体中文</a>
</p>

---

## Features

- **Local Transcription**: Drag and drop audio, video, or folders to extract 16 kHz audio via FFmpeg, segment speech with `fsmn-vad`, and transcribe Chinese/English content locally with `Fun-ASR-Nano-2512`.
- **Lightweight Installer**: The NSIS package is ~2.4 MB and ships only the desktop application and worker scripts, without bundling Python, PyTorch, CUDA, FFmpeg, or model weights.
- **Environment Check & Setup**: Automatically locates local Python and FFmpeg installations. When dependencies are missing, generates a diagnostic prompt for coding agents to configure an isolated environment and update `config.json`.
- **Isolated Worker Process**: Runs inference in a separate Python process managed by a Windows Job Object, terminating the worker to release VRAM on manual unload, idle timeout, or exit.
- **Review & Filtering**: Provides plain-text and timeline views, inline sentence editing, and cached hotword re-runs. Includes lossless rule-based filler filtering with custom terms and regex rules without altering raw transcripts.
- **Queue & Export**: Supports checkpoint pause/resume, in-place restart, full-text history search, and manual or automatic export to `.txt`, `.srt`, and `.md` (UTF-8 with BOM, CRLF).

## Download & Quick Start

1. Download `VoiceInk_0.1.0_x64-setup.exe` from [Releases](https://github.com/WoBok/voiceink/releases).
2. Install and launch VoiceInk. If your environment is not ready, click the status bar to run the preflight check or copy the Agent repair prompt to set up an isolated environment automatically.
3. Select a model directory to download `Fun-ASR-Nano-2512` and `fsmn-vad`, then drag in any video or audio file to start transcribing.

## Requirements

- Windows 11 x64
- NVIDIA GPU with CUDA-capable driver
- Python 3.10–3.12 x64 (isolated virtual environment recommended) with CUDA PyTorch, `funasr`, `modelscope`, `torchaudio`, `soundfile`, and `numpy`
- FFmpeg (`ffmpeg.exe` + `ffprobe.exe`)

## Build from Source

```powershell
npm install
npm run tauri dev
```

Build the Windows NSIS installer:

```powershell
npx tauri build --bundles nsis
```

The installer will be output to `src-tauri\target\release\bundle\nsis\`.

For architecture and detailed specifications, see [docs/SPEC.md](docs/SPEC.md).

## License

[MIT](LICENSE) © 2026 WoBok
