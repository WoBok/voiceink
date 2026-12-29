# 声印 / VoiceInk

Windows 11 本地视频/音频转文字桌面应用（Tauri v2 + React 19 + Fun-ASR-Nano-2512 + fsmn-vad）。

## 核心特性
- **拖入即识别**：支持单/多音视频文件与文件夹递归扫描，自动抽取 16kHz 单声道音轨、VAD 切片并流式转写中英文混合内容。
- **极简轻量安装包**：安装包仅包含桌面壳层、前端界面与纯 Python Worker 脚本，**不包含** Python、PyTorch、CUDA、FFmpeg 或模型权重。
- **环境自动识别 + Agent 修复闭环**：自动发现本机 Python 与 FFmpeg，若缺失则生成基于真实硬件/环境快照的 Markdown 修复提示词；支持 Agent 修复后增量回写 `%APPDATA%\VoiceInk\config.json`，点击「重新检测」热重载即刻通过。
- **显存彻底归零**：通过 Windows Job Object 守护的独立 Python Worker 进程按需拉起/销毁，释放显存、闲置超时或崩溃退出时显存回到 `0.0 GB`。
- **双视图就地校对与导出**：纯文本 / 时间轴切换、句级就地编辑（SQLite 持久化）、热词定向重跑（复用缓存）、`.txt / .srt / .md`（UTF-8 with BOM + CRLF）自动保存与手动导出。

## 开发与构建
```powershell
npm install
npm run build
npm run tauri dev
```

打包 Windows NSIS 安装包：
```powershell
npx tauri build --bundles nsis
```

安装包输出于 `src-tauri\target\release\bundle\nsis\`。
详细设计与技术规格见 [docs/SPEC.md](docs/SPEC.md)。
