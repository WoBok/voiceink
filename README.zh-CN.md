<p align="center">
  <img src="assets/icon.svg" width="80" alt="VoiceInk Icon" />
</p>

<h1 align="center">声印 · VoiceInk</h1>

<p align="center">
  基于 <strong>Fun-ASR-Nano-2512</strong>、<strong>SenseVoiceSmall</strong> 与 <strong>fsmn-vad</strong> 的 Windows 11 本地音视频转文字桌面工具<br />
  Tauri v2 · React 19 · SQLite · MCP / CLI
</p>

<p align="center">
  <a href="README.md">English</a> | <strong>简体中文</strong>
</p>

---

## 核心特性

- **双模型本地转写**：支持拖入单/多音视频文件或文件夹，经 FFmpeg 提取 16 kHz 音轨并由 `fsmn-vad` 切片，可在高精度的 `Fun-ASR-Nano-2512` 与极速的 `SenseVoiceSmall` 之间按需切换。
- **AI Agent 控制（MCP / CLI / HTTP）**：原生支持外部 AI Agent 与脚本调用，覆盖转写提交、进度等待、历史检索、分段校对回写、批量导出、队列管理及模型与规则配置。查询与导出支持零启动离线直读，写操作可按需无头拉起后台服务并在闲置后自动退出。
- **轻量安装包**：NSIS 安装包约 3.2 MB，包含桌面客户端、Worker 脚本以及 `voiceink-mcp.exe` / `voiceink-cli.exe`，不捆绑 Python、PyTorch、CUDA、FFmpeg 及模型权重。
- **环境检测与配置**：自动探测本机 Python 与 FFmpeg；缺失依赖时可生成包含本机诊断信息的配置提示词，供编程 Agent 搭建独立运行环境并写入 `config.json`。
- **独立推理进程**：推理任务运行于 Windows Job Object 托管的独立 Python 进程中，在手动释放、闲置超时或退出程序时终止进程以回收显存。
- **校对与无损过滤**：提供纯文本与时间轴双视图、句级编辑及复用缓存的热词重跑；内置分级无损口水词过滤，支持自定义词表与正则替换，不改动原始识别文本。
- **队列管理与导出**：支持队列卡片拖拽排序、置顶插队、断点暂停/续传、历史全文检索，以及 `.txt`、`.srt`、`.md`（UTF-8 with BOM、CRLF）单文件、目录与批量导出。

## 下载与快速上手

1. 前往 [Releases](https://github.com/WoBok/voiceink/releases) 下载 `VoiceInk_0.2.0_x64-setup.exe` 并安装。
2. 启动声印。若环境未就绪，点击底部状态栏进行环境体检，或一键复制修复提示词交给本地编程 Agent 自动配置独立环境。
3. 选择模型存放目录下载所需识别模型与 `fsmn-vad`，拖入音视频即可开始本地识别。

## AI Agent 接入与使用

安装完成后，程序目录（默认 `%LOCALAPPDATA%\VoiceInk\`）自带 `voiceink-mcp.exe`（MCP 服务端）与 `voiceink-cli.exe`（命令行工具）。

### 1. 开启接口

打开声印「设置 → AI 控制接口」，勾选 **启用 AI 控制接口**（即时生效）：
- **允许后台静默启动**：未打开桌面窗口时，允许 Agent 按需以无头模式拉起后台服务并在闲置后自动退出。
- **允许删除与覆盖操作**：默认关闭；仅在需要允许 Agent 删除历史记录、清空队列或覆盖已有导出文件时手动开启。

### 2. MCP 客户端接入（推荐）

在设置页点击 **复制 MCP 配置**，粘贴到支持 MCP 的客户端（如 Claude Desktop、Cursor、Codex、Antigravity 等）配置文件中：

```json
{
  "mcpServers": {
    "voiceink": {
      "command": "C:\\Users\\<用户名>\\AppData\\Local\\VoiceInk\\voiceink-mcp.exe",
      "args": []
    }
  }
}
```

接入后内置 21 项工具，可直接通过自然语言驱动声印完成以下操作：
- **转写与队列**：提交音视频或文件夹转写、等待任务完成、控制任务启停与插队，以及批量管理与重排队列。
- **检索、校对与导出**：查询队列与历史记录、全文检索、分页读取文稿、回写校对文本，以及单文件、目录与批量导出。
- **配置、规则与模型**：读写保存与性能设置、增删热词与口水词过滤规则、执行环境体检、切换或下载模型及释放显存。

### 3. CLI 命令行使用

在设置页点击 **复制 CLI 指引**，或直接在终端调用（建议附带 `--json` 输出结构化结果）：

```powershell
voiceink-cli.exe status --json
voiceink-cli.exe transcribe "D:\Videos\demo.mp4" --wait-seconds 60 --json
voiceink-cli.exe search "关键词" --json
voiceink-cli.exe export <task_id> --format txt --output-path "D:\Notes" --json
voiceink-cli.exe rules set --add-filler-word "对吧" --json
```

完整 CLI 指令与接口规范见 [docs/SKILL.md](docs/SKILL.md) 与 [docs/AI_CONTROL_SPEC.md](docs/AI_CONTROL_SPEC.md)。

## 运行要求

- Windows 11 x64
- 支持 CUDA 的 NVIDIA 显卡及驱动
- Python 3.10–3.12 x64（推荐使用独立虚拟环境），含 CUDA 版 PyTorch 及 `funasr`、`modelscope`、`torchaudio`、`soundfile`、`numpy`、`sentencepiece`
- FFmpeg（包含 `ffmpeg.exe` 与 `ffprobe.exe`）

## 从源码构建

```powershell
npm install
npm run tauri dev
```

打包包含 CLI 与 MCP 的 Windows NSIS 安装包：

```powershell
cargo build --release --manifest-path src-tauri/Cargo.toml --bin voiceink-cli --bin voiceink-mcp
npx tauri build --config src-tauri/tauri.bundle.conf.json
```

安装包输出于 `src-tauri\target\release\bundle\nsis\`。完整架构说明见 [docs/SPEC.md](docs/SPEC.md)。

## 开源协议

[MIT](LICENSE) © 2026 WoBok
