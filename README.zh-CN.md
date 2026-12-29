<p align="center">
  <img src="assets/icon.svg" width="80" alt="VoiceInk Icon" />
</p>

<h1 align="center">声印 · VoiceInk</h1>

<p align="center">
  基于 <strong>Fun-ASR-Nano-2512</strong> 与 <strong>fsmn-vad</strong> 的 Windows 11 本地音视频转文字桌面工具<br />
  Tauri v2 · React 19 · SQLite
</p>

<p align="center">
  <a href="README.md">English</a> | <strong>简体中文</strong>
</p>

---

## 核心特性

- **本地音视频转写**：支持拖入单/多音视频文件或文件夹，经 FFmpeg 提取 16 kHz 音轨并由 `fsmn-vad` 切片，使用 `Fun-ASR-Nano-2512` 本地流式识别中英文内容。
- **轻量安装包**：NSIS 安装包约 2.4 MB，仅包含桌面客户端与 Worker 脚本，不捆绑 Python、PyTorch、CUDA、FFmpeg 及模型权重。
- **环境检测与配置**：自动探测本机 Python 与 FFmpeg；缺失依赖时可生成包含本机诊断信息的配置提示词，供编程 Agent 搭建独立运行环境并写入 `config.json`。
- **独立推理进程**：推理任务运行于 Windows Job Object 托管的独立 Python 进程中，在手动释放、闲置超时或退出程序时终止进程以回收显存。
- **校对与无损过滤**：提供纯文本与时间轴双视图、句级编辑及复用缓存的热词重跑；内置基于规则的无损口水词过滤，支持自定义词表与正则替换，不改动原始识别文本。
- **队列管理与导出**：支持暂停断点续传、取消原地重跑、历史记录全文检索，以及 `.txt`、`.srt`、`.md`（UTF-8 with BOM、CRLF）手动导出与自动保存。

## 下载与快速上手

1. 前往 [Releases](https://github.com/WoBok/voiceink/releases) 下载 `VoiceInk_0.1.0_x64-setup.exe`。
2. 安装并启动声印。若环境未就绪，点击底部状态栏进行环境体检，或一键复制修复提示词交给本地编程 Agent 自动配置独立环境。
3. 选择模型存放目录下载 `Fun-ASR-Nano-2512` 与 `fsmn-vad`，拖入视频或音频即可开始本地识别。

## 运行要求

- Windows 11 x64
- 支持 CUDA 的 NVIDIA 显卡及驱动
- Python 3.10–3.12 x64（推荐使用独立虚拟环境），含 CUDA 版 PyTorch 及 `funasr`、`modelscope`、`torchaudio`、`soundfile`、`numpy`
- FFmpeg（包含 `ffmpeg.exe` 与 `ffprobe.exe`）

## 从源码构建

```powershell
npm install
npm run tauri dev
```

打包 Windows NSIS 安装包：

```powershell
npx tauri build --bundles nsis
```

安装包输出于 `src-tauri\target\release\bundle\nsis\`。

完整架构与技术规格见 [docs/SPEC.md](docs/SPEC.md)。

## 开源协议

[MIT](LICENSE) © 2026 WoBok
