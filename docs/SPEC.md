# 声印 / VoiceInk — 设计与技术规格文档

> **文档状态**：v1.3（已补充队列管理、暂停/取消闭环、自动归档、并发竞态修复、纯规则口水词过滤、工具栏单行自适应收起、单句边框与搜索换行修复、统一圆角图标与桌面端交互打磨）  
> **目标平台**：Windows 11 x64（不兼容 macOS / Linux 界面规范与进程语义）  
> **原型参照**：[index.html](file:///C:/Users/WKC_F/AppData/Roaming/Open%20Design/namespaces/release-stable-win/data/projects/funasr-video2text-win-tauri/index.html)（OpenDesign 定型交互原型）  
> **图标定稿**：[01-wave-to-text.svg](file:///C:/Users/WKC_F/AppData/Roaming/Open%20Design/namespaces/release-stable-win/data/projects/funasr-app-icons-win11/icons/01-wave-to-text.svg)（编号 `01` · 声波化字）

---

## 1. 产品定位与核心原则

### 1.1 目标用户场景
在配备 NVIDIA GPU 的 Windows 11 桌面端，**拖入视频/音频或文件夹即可自动开始本地中英文混合转写**，实时流式输出带句级时间戳的文稿，支持纯文本/时间轴双视图就地校对、热词定向重跑与自动导出 `.txt / .srt / .md`。

### 1.2 核心架构原则
1. **极简轻量安装包**：NSIS 安装包目标 `< 15 MB`，仅包含 Tauri 原生壳层、WebView2 前端资源与纯文本 Python Worker 脚本；**严禁**将 Python、PyTorch、CUDA、FFmpeg 或模型权重打包进安装器。
2. **环境零侵入 + Agent 友好修复**：不修改系统全局 Python、显卡驱动或全局 `PATH`。检测到环境缺失或异常时，生成基于当前机器真实探测快照的 Markdown 修复提示词，一键复制给本地编程 Agent 在用户独立 `.venv` 中修复，再一键复检闭环。
3. **零预设路径与零预设热词**：首次启动时所有本地路径字段（`modelsDir`、`pythonPath`、`ffmpegPath`、`outputDir`）与热词字段（`globalHotwords`、任务热词）在配置中**全部留空**（绝不预填假目录或默认热词）；其中 `pythonPath` / `ffmpegPath` 留空即表示**启用自动识别**，详见 6.1。
4. **显存彻底归零**：通过“按需拉起 + 退出销毁”的独立 Python Worker 进程设计，结合 Windows Job Object 强约束，确保点击「释放显存」、闲置超时回收、正常退出或主进程异常崩溃时，显存占用真正回到 **0.0 GB**。

### 1.3 品牌标识与路径约定
| 配置项 | 当前定值 | 说明 |
| :--- | :--- | :--- |
| 应用图标 | `01-wave-to-text.svg`（声波化字） | 使用 `npx tauri icon` 生成 `32x32.png`、`128x128.png`、`128x128@2x.png` 与多分辨率 `icon.ico` |
| 应用名称 | **声印 / VoiceInk** | 中文显示名 `声印`，英文名 `VoiceInk`，标题栏与窗口标题默认 `声印 · VoiceInk`（集中定义于 `tauri.conf.json` 与 `src/constants/brand.ts`） |
| 应用标识符 | `com.voiceink.desktop` | Tauri bundle identifier |
| 数据目录 | `%APPDATA%\VoiceInk\` | 存放 `config.json`、`history.db` |
| 本地缓存与建议环境目录 | `%LOCALAPPDATA%\VoiceInk\` | 存放 `cache\`（音频/VAD 缓存）、`logs\`（运行日志），以及 Agent 修复时的建议隔离目录 `venv\` 与 `tools\ffmpeg\` |

---

## 2. 系统总体架构

### 2.1 技术栈选型（已锁定）
- **桌面壳层**：**Tauri v2**（Rust + WebView2）
- **前端界面**：**React 19 + TypeScript + Vite** + CSS Custom Properties（1:1 复刻定型原型 Fluent 视觉体系与浅/深双色变量）
- **前后端通信**：Tauri `invoke` 命令 + `emit` 事件（单向流式推送）
- **推理通信**：Rust 与本地 `.venv` Python Worker 之间采用 **stdin/stdout JSON-Lines（NDJSON）RPC**
- **进程守护**：Windows 原生 **Job Object**（`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`）
- **数据存储**：`config.json`（配置） + **SQLite（`rusqlite` `bundled` + FTS5 全文索引）**（任务、分段与可编辑文本）
- **本地模型**：`FunAudioLLM/Fun-ASR-Nano-2512`（主识别，内置标点与 ITN）+ `iic/speech_fsmn_vad_zh-cn-16k-common-pytorch`（语音活动检测）

### 2.2 分层架构图

```mermaid
flowchart TD
    subgraph UI["WebView2 前端 (React 19 + TypeScript)"]
        Views["工作台 / 队列与历史 / 校对编辑器 / 设置抽屉 / 环境体检与下载弹窗"]
        Store["状态管理 (任务队列 / 实时段落 / 模型状态 / 主题)"]
    end

    subgraph Rust["Tauri v2 宿主进程 (Rust)"]
        Cmd["IPC Command / Event 总线"]
        Preflight["独立环境探测模块 (nvidia-smi / python / torch / funasr / ffmpeg)"]
        PromptGen["Agent 修复提示词生成器"]
        QueueMgr["任务队列与调度器 + 文件递归扫描"]
        FFmpeg["FFmpeg 抽音与 150-bin 波形提取"]
        JobObj["Worker 监管与 Windows Job Object"]
        DB["SQLite (rusqlite + FTS5) & config.json"]
        Export["导出引擎 (.txt / .srt / .md, UTF-8 BOM + CRLF)"]
        Tray["无边框窗口 / 系统托盘 / Toast 通知"]
    end

    subgraph Py["本地独立 .venv Python Worker"]
        RPC["NDJSON RPC 主循环 (fd1 隔离)"]
        VAD["fsmn-vad 切片引擎"]
        ASR["Fun-ASR-Nano-2512 批量推理引擎"]
        DL["ModelScope 下载器 (snapshot_download)"]
    end

    Views <--> Store
    Store <--> Cmd
    Cmd --> Preflight --> PromptGen
    Cmd --> QueueMgr
    QueueMgr --> FFmpeg
    QueueMgr --> JobObj
    QueueMgr --> DB
    QueueMgr --> Export
    Cmd --> Tray
    JobObj <-->|"stdin / stdout (纯 NDJSON) + stderr 日志"| RPC
    RPC --> VAD
    RPC --> ASR
    RPC --> DL
    ASR -->|"CUDA:0"| GPU["NVIDIA GPU (显存按需驻留 / 退出归零)"]
```

### 2.3 建议目录结构

```text
<ProjectRoot>/
├── package.json
├── index.html
├── vite.config.ts
├── tsconfig.json
├── src/                        # React 19 + TS 前端
│   ├── constants/brand.ts      # APP_NAME 等占位常量
│   ├── styles/tokens.css       # 原型完整浅/深主题 CSS Variables 与基础布局
│   ├── types/ipc.ts            # 与 Rust 严格对齐的 DTO 与事件类型
│   ├── services/tauri.ts       # invoke / listen 封装
│   ├── store/appStore.ts       # 任务/环境/模型/配置状态机
│   └── components/
│       ├── TitleBar.tsx        # 无边框标题栏 (品牌 + 设置 + ─ □ ×)
│       ├── DropZone.tsx        # 拖放区 + 选择文件/文件夹
│       ├── TaskList.tsx        # 当前队列 / 历史记录 + 悬浮快捷操作
│       ├── ResultPane.tsx      # 标题/元信息/工具栏/纯文本与时间轴编辑/波形条
│       ├── StatusBar.tsx       # 模型状态/显存条/加载卸载/环境入口/自动保存浮层
│       ├── HotwordPopover.tsx  # 单任务热词编辑与重跑
│       ├── AutoSavePopover.tsx # 底部原地向上弹出浮层
│       ├── HealthModal.tsx     # 5 项环境体检 + Agent 修复提示词 + 重检
│       ├── DownloadModal.tsx   # ModelScope 首次下载引导
│       └── SettingsDrawer.tsx  # 右侧滑出设置抽屉
├── src-tauri/
│   ├── Cargo.toml              # tauri v2, rusqlite(bundled), serde, tokio, windows-sys
│   ├── tauri.conf.json         # 无边框窗口、NSIS 配置、resources 打包 worker/
│   ├── capabilities/           # Tauri v2 最小权限声明
│   ├── icons/                  # 由 01-wave-to-text.svg 生成的各尺寸图标
│   └── src/
│       ├── main.rs / lib.rs
│       ├── config.rs           # config.json 读写与校验
│       ├── db.rs               # SQLite schema、迁移、FTS5 搜索、段级更新
│       ├── preflight.rs        # 5 项独立检测 + nvidia-smi 显存轮询
│       ├── prompt.rs           # 动态 Markdown 修复提示词渲染
│       ├── media.rs            # 文件夹扫描、ffprobe、ffmpeg 抽音与波形计算
│       ├── worker.rs           # 子进程拉起、Job Object 绑定、NDJSON RPC 收发
│       ├── scheduler.rs        # 队列状态机、断点续传、闲置计时释放
│       └── export.rs           # UTF-8 BOM + CRLF 导出与重名保护
└── worker/                     # 随安装包以 resource 释放的纯 Python 脚本
    ├── main.py                 # 入口、fd1 隔离、RPC 路由
    ├── vad_runner.py           # fsmn-vad 本地推理封装
    ├── asr_runner.py           # Fun-ASR-Nano-2512 批量推理与 OOM 回退
    └── downloader.py           # ModelScope snapshot_download 进度钩子
```

---

## 3. 模型与显存生命周期设计

### 3.1 为什么“退出 Worker”而不是只 `empty_cache()`
在 PyTorch CUDA 中，即使执行 `del model; gc.collect(); torch.cuda.empty_cache()`，CUDA Runtime Context 仍会常驻约 `300–600 MB` 显存。采用**独立的短命/按需 Worker 进程**，在用户点击「释放显存」或闲置超时后向 Worker 发送 `shutdown` 并等待进程退出（超时 `3s` 则终止 Job Object），可确保 `nvidia-smi` 中显存真实归零至 **0.0 GB**。

### 3.2 状态机

```mermaid
stateDiagram-v2
    [*] --> Idle: 应用启动 (lazy 策略)
    [*] --> Starting: 应用启动 (auto 策略且环境 5/5 + 模型完整)
    Idle --> Starting: 拖入任务 / 点击「加载模型」 / 首次下载模型
    Starting --> Downloading: 调用 model.download
    Downloading --> Idle: 下载完成或取消
    Starting --> Loading: 拉起 Worker + load_models
    Loading --> Ready: Fun-ASR-Nano-2512 与 fsmn-vad 就绪
    Loading --> Error: 权重缺失 / CUDA OOM / 进程异常
    Ready --> Busy: 执行 VAD 或 ASR 推理
    Busy --> Ready: 队列完成或任务取消
    Busy --> Unloading: 用户点击「释放显存」(当前任务置为已暂停并落盘进度)
    Ready --> Unloading: 用户点击「释放显存」 / 闲置超时
    Unloading --> Idle: Worker 退出，显存归 0.0 GB
    Error --> Idle: 清理进程并提示用户
```

### 3.3 显存监控来源
Rust 端每 `2s`（推理中 `1s`）调用轻量命令：
```text
nvidia-smi --query-gpu=name,memory.used,memory.total,driver_version --format=csv,noheader,nounits
```
用于驱动底部状态栏的真实显卡型号、已用/总显存（如 `2.8 / 12.0 GB`）及进度条。注意：无可用 GPU 或命令失败时降级显示不可用状态，不阻塞 UI。

---

## 4. 进程通信协议（Tauri ↔ Python Worker）

### 4.1 关键约束：Stdout 通道绝对隔离
PyTorch、FunASR、ModelScope、tqdm 及底层 C++ 库会向 stdout 输出进度条、提示文本或警告，若混入 JSON 流将直接破坏 RPC 解析。

**强制规则**：`worker/main.py` 在**任何第三方库导入之前**必须完成 OS 文件描述符重定向：

```python
import os, sys

# 1. 复制原始 stdout (fd 1) 作为唯一 NDJSON RPC 输出通道
_rpc_fd = os.dup(1)
RPC_OUT = os.fdopen(_rpc_fd, "w", encoding="utf-8", buffering=1)

# 2. 将 OS 级 fd 1 整体重定向到 stderr (fd 2)，隔离 C/C++ 与 Python 所有杂项输出
os.dup2(2, 1)
sys.stdout = sys.stderr

# 3. Windows 下强制 stdin/stderr UTF-8，避免中文路径乱码
os.environ.setdefault("PYTHONUTF8", "1")
os.environ.setdefault("PYTHONIOENCODING", "utf-8")
```

- **Rust 端**：同时异步读取 `stdout`（严格按行解析 JSON）与 `stderr`（写入滚动日志文件 `%LOCALAPPDATA%\VoiceInk\logs\worker.log` 供排错查看，不污染前端主状态）。
- **子进程环境**：启动时设置 `CREATE_NO_WINDOW`（`0x08000000`），避免弹出黑色控制台窗口。

### 4.2 Windows Job Object 强约束
Rust 拉起 Python Worker 后立即执行：
1. 调用 `CreateJobObjectW` 创建匿名 Job Object；
2. 设置 `JOBOBJECT_EXTENDED_LIMIT_INFORMATION`，开启 `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`；
3. 调用 `AssignProcessToJobObject` 将 Python Worker 进程句柄加入该 Job；
4. Rust 持有 Job 句柄直至应用真正退出。即使主程序崩溃或被任务管理器强杀，Windows 内核也会自动回收整个 Python 进程树及其 CUDA 显存。

### 4.3 NDJSON 消息信封规范

所有消息为单行 UTF-8 JSON，以 `\n` 结尾，统一携带 `type` 字段。

#### Rust → Python（Requests / Commands）
```jsonc
// 1. 握手与版本确认
{"id": "req-1", "method": "ping"}

// 2. 加载模型（全部走本地路径 + disable_update=True，防止隐式联网）
{
  "id": "req-2",
  "method": "load_models",
  "params": {
    "models_dir": "D:\\Models\\FunASR",
    "asr_repo_dir": "D:\\Models\\FunASR\\FunAudioLLM\\Fun-ASR-Nano-2512",
    "vad_repo_dir": "D:\\Models\\FunASR\\iic\\speech_fsmn_vad_zh-cn-16k-common-pytorch",
    "device": "cuda:0"
  }
}

// 3. 阶段二：执行 fsmn-vad 切片
{
  "id": "req-3",
  "method": "run_vad",
  "params": {
    "task_id": "t_20261229_001",
    "wav_path": "C:\\Users\\...\\cache\\t_20261229_001\\audio.wav",
    "max_single_segment_ms": 30000
  }
}

// 4. 阶段三：批量推理并流式回传（支持从 start_index 断点续跑）
{
  "id": "req-4",
  "method": "run_asr",
  "params": {
    "task_id": "t_20261229_001",
    "wav_path": "C:\\Users\\...\\cache\\t_20261229_001\\audio.wav",
    "segments": [[315, 4820], [5100, 12340]],
    "start_index": 0,
    "batch_size": 4,
    "language": "中文",
    "itn": true,
    "hotwords": ["Unreal Engine", "Roughness"]
  }
}

// 5. 协作式取消当前任务（检查点在每个 mini-batch 之间）
{"id": "req-5", "method": "cancel", "params": {"task_id": "t_20261229_001"}}

// 6. 首次模型下载
{
  "id": "req-6",
  "method": "download_models",
  "params": {
    "models_dir": "D:\\Models\\FunASR",
    "repos": [
      "FunAudioLLM/Fun-ASR-Nano-2512",
      "iic/speech_fsmn_vad_zh-cn-16k-common-pytorch"
    ]
  }
}

// 7. 优雅退出释放显存
{"id": "req-7", "method": "shutdown"}
```

#### Python → Rust（Responses & Streaming Events）
```jsonc
// 响应成功
{"type": "response", "id": "req-2", "ok": true, "result": {"vram_allocated_mb": 2640, "asr_loaded": true, "vad_loaded": true}}

// 响应失败（统一错误码）
{"type": "response", "id": "req-4", "ok": false, "error": {"code": "CUDA_OOM", "message": "CUDA out of memory", "detail": "..."}}

// 流式事件：VAD 完成
{"type": "event", "event": "vad_done", "task_id": "t_20261229_001", "data": {"segments": [[315, 4820], [5100, 12340]]}}

// 流式事件：ASR 单批完成
{
  "type": "event",
  "event": "asr_batch",
  "task_id": "t_20261229_001",
  "data": {
    "items": [
      {"idx": 0, "start_ms": 315, "end_ms": 4820, "text": "大家好，欢迎回来。"},
      {"idx": 1, "start_ms": 5100, "end_ms": 12340, "text": "今天我们在 Unreal Engine 5 里做一个材质效果。"}
    ],
    "effective_batch_size": 4,
    "oom_fallback": false
  }
}

// 流式事件：模型下载进度
{"type": "event", "event": "download_progress", "data": {"repo": "FunAudioLLM/Fun-ASR-Nano-2512", "downloaded_bytes": 412000000, "total_bytes": 1650000000, "file": "model.pt", "percent": 25.0}}

// 流式事件：下载完成
{"type": "event", "event": "download_done", "data": {"repo": "FunAudioLLM/Fun-ASR-Nano-2512", "local_dir": "D:\\Models\\FunASR\\FunAudioLLM\\Fun-ASR-Nano-2512"}}
```

**统一错误码枚举**：`ENV_ERROR`、`MODEL_NOT_FOUND`、`CUDA_UNAVAILABLE`、`CUDA_OOM`、`AUDIO_DECODE_ERROR`、`NO_SPEECH_DETECTED`、`CANCELLED`、`DOWNLOAD_FAILED`、`WORKER_CRASHED`、`UNKNOWN`。

---

## 5. 显式两阶段转录流水线

```mermaid
sequenceDiagram
    participant U as 用户拖放
    participant R as Rust 调度器
    participant F as FFmpeg / ffprobe
    participant W as Python Worker
    participant DB as SQLite
    participant UI as React UI

    U->>R: onDragDropEvent (真实 Windows 路径列表)
    R->>R: 递归扫描支持格式 + 生成 task_id
    R->>F: ffprobe 读取时长与音轨存在性
    R->>DB: 插入 tasks (state=wait)
    R-->>UI: 推送任务入队

    Note over R,W: 若 Worker 未启动且环境 5/5，自动拉起并 load_models

    R->>F: 抽取 16kHz 单声道 16-bit PCM WAV + 提取 150-bin 波形
    R->>DB: 更新 state=vad, waveform_json
    R-->>UI: 推送波形与进度

    R->>W: run_vad(wav_path)
    W-->>R: vad_done([[start_ms, end_ms], ...])
    R->>R: 写入 cache/<task_id>/vad.json
    R->>DB: 更新 total_segments, state=asr

    loop 按 batch_size 循环 (支持 cancel / OOM 回退)
        R->>W: run_asr(segments, start_index, batch_size, hotwords)
        W-->>R: asr_batch(items[])
        R->>R: 计算 paragraph_idx (静音间隔/字数规则)
        R->>DB: 事务写入 segments + 更新 FTS5 + 更新 done_segments
        R-->>UI: 实时流式推送新段落与进度
    end

    R->>DB: 更新 state=done, elapsed_ms
    R->>R: 若开启 autoSave，写出 .txt/.srt/.md 并记录 saved_paths
    R-->>UI: 任务完成 + 可选系统 Toast 通知
```

### 5.1 阶段 0：文件扫描与元数据探测
- **支持扩展名**：
  - 视频：`.mp4`、`.mkv`、`.mov`、`.avi`、`.webm`、`.m4v`
  - 音频：`.mp3`、`.wav`、`.m4a`、`.flac`、`.aac`、`.ogg`
- 拖入文件夹时递归扫描（跳过隐藏目录，去重规范化路径）。
- 使用 `ffprobe`（位于 `ffmpeg.exe` 同目录或 `PATH`）读取时长与是否存在音轨；若 `ffprobe` 不可用则回退解析 `ffmpeg -i <input>` stderr 中的 `Duration:` 与 `Audio:` 行。无音轨文件直接标为失败并给出明确提示。

### 5.2 阶段 1：FFmpeg 抽音与波形峰值
- **命令**（`CREATE_NO_WINDOW`，参数数组调用避免路径注入与空格问题）：
  ```text
  ffmpeg -y -i <input_path> -vn -ac 1 -ar 16000 -c:a pcm_s16le <cache_dir>/<task_id>/audio.wav
  ```
- **进度解析**：通过 `-progress pipe:1` 读取 `out_time_us`，除以总时长得到抽音进度 `0–100%`。
- **即时中止**：抽音过程通过 `tokio::sync::oneshot` 与 `tokio::select!` 监听取消信号；用户暂停、取消或清空队列时立即 `kill` FFmpeg 子进程并清理半成品 `audio.wav`，避免遗留损坏缓存。
- **波形数据**：Rust 读取生成的 16-bit PCM WAV，均分 150 个区间计算归一化 RMS/峰值数组（`Vec<f32>`，`0.05..=1.0`），存入 `tasks.waveform_json`，供底部进度波形条真实渲染（取代原型中的正弦模拟波形）。

### 5.3 阶段 2：显式 `fsmn-vad` 切片
- 本地加载（禁止自动联网检查更新）：
  ```python
  vad_model = AutoModel(
      model=vad_repo_dir,
      device="cuda:0",
      disable_update=True,
  )
  res = vad_model.generate(
      input=wav_path,
      max_single_segment_time=30000,
  )
  # res[0]["value"] => [[start_ms, end_ms], ...]
  ```
- **同步返回防竞态**：`worker/main.py` 在 `run_vad` 的 RPC 响应中**直接同步返回 `segments`**（不再通过异步 `vad_done` 事件写盘），由 Rust 主调度流程拿到真实切片清单后立即落盘到 `<cache_dir>/<task_id>/vad.json`，再将总段数 `N` 推送到前端并切换至 `asr` 状态，彻底杜绝提前读空文件导致的误报「未发现人声」与提前归档。
- **边界情况**：仅当 `segments == []`（真正全程静音或无对白）时，任务才正常结束并标为「已完成（未检测到人声）」并自动归档，文案区给出明确空状态提示。

### 5.4 阶段 3：`Fun-ASR-Nano-2512` 批量推理与流式回传
- **模型加载**：
  ```python
  asr_model = AutoModel(
      model=asr_repo_dir,
      trust_remote_code=True,
      remote_code=os.path.join(asr_repo_dir, "model.py"),
      device="cuda:0",
      disable_update=True,
  )
  ```
- **批处理档位与 OOM 自动降级**：

  | 档位 (`batchProfile`) | 界面标签 | 默认 `batch_size` | 适用场景 |
  | :--- | :--- | :---: | :--- |
  | `eco` | 省显存 | `1` | 与 UE / Blender / 游戏并行运行，最低显存波动 |
  | `balanced` | 均衡（默认） | `4` | 4070 Super 等 12 GB 显卡日常推荐 |
  | `fast` | 极速 | `8` | 独占显卡批量处理长视频 |

  - **OOM 保护**：捕获 `torch.cuda.OutOfMemoryError` 时执行 `torch.cuda.empty_cache()`，自动将该批次降级至 `batch_size=1` 重试，并在事件中标记 `oom_fallback: true` 供 UI 轻提示；若 `batch_size=1` 仍 OOM，返回 `CUDA_OOM` 并暂停任务。
  - **M1 验证项**：须在 M1 实测确认 `Fun-ASR-Nano-2512` 的 `model.py` 在 `batch_size > 1` 时是否正确支持多切片 `input=[np_chunk_1, np_chunk_2, ...]` 及 `hotwords` 传参；若存在限制则记录并调整为长度分桶或兼容封装。
- **推理参数**：
  - `input`: 当前 mini-batch 的 16kHz float32/int16 切片（由 `soundfile`/`numpy` 按 `[start_ms, end_ms]` 内存切片，避免频繁写小 WAV 临时文件）
  - `language`: `"中文"`（覆盖中英混合，保留原生标点）
  - `itn`: `True`（逆文本正则化，如口语数字转阿拉伯数字）
  - `hotwords`: 当前任务有效热词列表（优先任务热词，否则全局默认热词）
- **流式推进与取消**：每个 mini-batch 完成后立即推送 `asr_batch` 并检查取消标志，Rust 收到后立即在事务中落盘 SQLite（并校验任务未被取消、删除或完成，防止脏写），因此**暂停/取消/释放显存/崩溃重启**后均可从 `next_segment_idx = max(idx) + 1` 无缝断点续传。
- **收尾同步屏障**：`run_asr` 返回后，Rust 先调用 `worker.flush_events()` 冲刷 FIFO 事件通道，确保最后一批 `asr_batch` 100% 写入 SQLite 后，再执行自动保存与自动归档入「历史记录」。
- **启动自愈**：每次应用启动打开 SQLite 时，将上次中断遗留的 `audio / vad / asr` 任务重置为 `paused` 且 `is_archived = 0`，并将任何 `is_archived = 1` 但 `state != 'done'` 的异常记录移回当前队列。

### 5.5 段落合并规则（纯文本视图）
按时间顺序遍历切片，满足以下任一条件时切开新段落（`paragraph_idx + 1`）：
1. 相邻切片静默间隔 `curr.start_ms - prev.end_ms >= 1500` ms；
2. 当前段落累计字符数 `>= 180` 且上一句末尾为句末标点（`。！？.!?`）。

时间轴视图忽略段落合并，逐切片展示 `HH:MM:SS,mmm` 与单句文本。

### 5.6 热词重跑缓存复用
- 点击「热词」→「应用热词重跑」或列表快捷「热词重跑」时，**新建任务记录**（`parent_task_id` 指向原任务），完整保留原有转写结果与人工修改。
- 若原任务的 `<cache_dir>/<parent_task_id>/audio.wav` 与 `vad.json` 仍存在，新任务直接复用缓存，跳过 Stage 1 与 Stage 2，数秒内直接进入 Stage 3 重新识别。
- 缓存目录 `%LOCALAPPDATA%\VoiceInk\cache\` 保留策略：默认保留已完成任务的音频/VAD 缓存 7 天或总容量上限 `2 GB`（LRU 清理，绝不删除 SQLite 中的转写结果）；删除单条或批量任务时通过引用计数检查 `tasks.cache_dir`，仅在无其他任务共享同一缓存目录时才删除磁盘缓存。

### 5.7 纯规则无损口水词过滤引擎
参考 **CapsWriter-Offline** `hot-rule.txt` 安全边界正则、**Subtitle Edit** 标点自愈与空字幕剔除，以及 **WhisperX-Workstation** 分级过滤设计，全程零显存、零额外模型延迟：

1. **分级内置规则**（避免过多括号说明，界面用简洁正文描述）：
   - **语气填充词**（默认开启）：过滤呃、额、嗯、哎、唉、诶、唔以及英文 `um`、`uh`、`erm`、`hmm` 等纯填充语气词，避开「额度」「金额」等实词；
   - **卡顿叠词去重**（默认开启）：白名单合并 `它它它`、`几个几个`、`我、我` 等口吃重复，不误伤「慢慢」「一层一层」等正常叠词；
   - **口语垫话**（默认关闭）：仅过滤句首或标点孤立处的 `那个`、`就是说`、`然后呢`、`怎么说呢`。
2. **自定义口头禅**：默认留空，不预填个人口头禅；用户添加如 `对吧` 后，仅过滤句首、句末及停顿标点位，并将 `，对吧？` 自然收尾为 `。`。
3. **自定义替换规则**（默认留空，折叠收纳在高级区）：沿用 `查找模式 = 替换结果` 语法，等号两侧各留一个空格，支持正则表达式与 `\1` 捕获组。界面采用「左侧中文说明 + 右侧纯规则」列表展示（不放易误解的 `#` 注释行，底层仍兼容 `#` 注释）：
   - 固定错词纠正：`马提斯 = 马蒂斯`
   - 多种误识别归并：`色制|设置 = 色质`
   - 保留前标点删「其实吧」：`([，。！？])其实吧[，]? = \1`
4. **标点自愈与无损契约**：过滤后自动去掉句首孤立标点并合并连续标点；数据库 `segments.raw_text` 与 `edited_text` 永远保留原样，过滤逻辑实时作用于展示、复制、手动导出与自动保存。导出 `.srt` 时自动跳过过滤后变为空白的片段，防止出现空白字幕条。

---

## 6. 环境体检、自动发现、Agent 修复提示词与首次模型下载

### 6.1 本地工具路径的自动发现与手动覆盖策略
核心原则：**`config.json` 中 `modelsDir`、`pythonPath`、`ffmpegPath` 默认保持 `""`（空字符串）**；空值不等于报错，而是表示“**自动识别 / 待选择**”。不会往配置文件或输入框里硬塞任何预设目录，仅在探测到真实可用路径时于界面下方以只读状态行回显。

| 字段 | 手动配置时（非空） | 留空时（`""`）的自动发现优先级与处理规则 |
| :--- | :--- | :--- |
| **FFmpeg 路径**<br>(`ffmpegPath`) | 直接校验并使用用户指定的 `ffmpeg.exe` | 按顺序探测：<br>1. 声印专用工具目录：`%LOCALAPPDATA%\VoiceInk\tools\ffmpeg\bin\ffmpeg.exe`<br>2. 系统 `PATH`：`where ffmpeg`<br>若电脑已将 FFmpeg 配进系统 `PATH`，**零手动配置即可直接通过**。 |
| **Python 解释器**<br>(`pythonPath`) | 直接校验并使用用户指定的 `python.exe` | 枚举候选解释器（**强制过滤** Windows 应用商店空壳别名 `*\Microsoft\WindowsApps\python*.exe`）：<br>1. 声印独立虚拟环境：`%LOCALAPPDATA%\VoiceInk\venv\Scripts\python.exe`（及主程序同级 `.venv\Scripts\python.exe`）<br>2. 当前会话环境变量：`%VIRTUAL_ENV%\Scripts\python.exe`、`%CONDA_PREFIX%\python.exe`<br>3. 本机已安装的 Python `3.10–3.12 x64`：通过 `py -0p`（Python Launcher）与 `where python` 获取<br>**择优逻辑**：并行轻量探测候选解释器，优先选中已同时具备 `torch(CUDA) + funasr + modelscope + soundfile` 的解释器；若均未配齐依赖，则选取版本最匹配的 Python（优先 `3.11 > 3.12 > 3.10`），让体检弹窗准确报告缺失依赖项。 |
| **模型存放目录**<br>(`modelsDir`) | 直接校验并使用用户指定的目录 | **主入口在「首次模型下载」弹窗**：由用户主动选择存放盘符/目录，开始或完成下载后自动回写 `config.json.modelsDir` 并同步到设置抽屉。<br>**已有缓存只读探测**：当 `modelsDir` 为空时，只读扫描 `%MODELSCOPE_CACHE%` 与 `%USERPROFILE%\.cache\modelscope\hub`（含 `hub\models`）；若**同时**发现完整的 `FunAudioLLM/Fun-ASR-Nano-2512` 与 `iic/speech_fsmn_vad_zh-cn-16k-common-pytorch`，则提示用户**一键直接复用**（免除重复下载数 GB 权重）；否则保持留空，绝不默认写到 C 盘。设置抽屉中的该项主要用于查看或后续迁移模型目录。 |

**“宽检严修”策略（兼顾已装环境免配与系统零污染）**：
- **体检判定（宽）**：只要任一已发现或手动指定的 Python `3.10–3.12 x64`（无论是 `.venv`、Conda 还是用户提前装好的全局 Python）能通过 `torch.cuda.is_available()` 并导入核心依赖，即判为 **5/5 通过**、可直接识别；若命中的是全局系统 Python，仅展示一条非阻塞提示（「当前使用全局 Python，建议后续迁移至独立虚拟环境以防依赖冲突」），不拦截正常使用。
- **Agent 修复（严）**：当体检未通过需要装包或补齐环境时，修复提示词引导 Agent 按「只读盘点优先复用 → 询问默认用户目录或自定义独立目录 → 国内安全 HTTPS 镜像源优先（缺版本回退官方源）→ 验收清理临时缓存并增量回写 `config.json`」四步执行。禁止向系统全局 Python 或其他项目环境装包，也不修改全局 `PATH`。若按用户意愿建在自定义目录，则将独立 Python 运行时、`venv\`、`tools\ffmpeg\bin\`、`models\` 与临时 `.cache\` 全部收口到 `<ROOT>` 下，避免污染 C 盘并彻底与外部 Python 解耦。
- **Agent 自动回写与零手工闭环（双保险）**：
  1. 若 Agent 按推荐路径安装了环境（`%LOCALAPPDATA%\VoiceInk\venv` / `tools\ffmpeg`），即使 `config.json` 保持留空，软件也能直接自动识别；
  2. 若 Agent 按用户意愿将环境装到了其他盘符（如 `D:\`）或修复了现有的 Conda / 自定义 `.venv`，提示词会授权 Agent **增量回写 `%APPDATA%\VoiceInk\config.json` 的 `pythonPath`、`ffmpegPath`（及可选 `modelsDir`）**，严格保留其他所有用户设置。
  3. 用户回到软件点击「重新检测」时，Rust 端**先从磁盘热重载 `config.json`** 再探测，全程无需手工复制粘贴路径。

### 6.2 5 项独立探测规范（Rust 侧执行，不依赖 Worker）

| # | 检查项 | 探测命令 / 方式 | 通过标准 | 失败分类 |
| :-: | :--- | :--- | :--- | :--- |
| 1 | NVIDIA 显卡与驱动 | `nvidia-smi --query-gpu=name,memory.total,driver_version --format=csv,noheader,nounits` 及 CUDA 版本解析 | 退出码 0，存在有效 NVIDIA GPU | `no_driver` / `no_gpu` |
| 2 | Python 3.10–3.12 x64 运行环境 | 遵循 6.1 自动发现或手动路径，执行 `& $py -c "import sys,platform; print(...)"` | 文件存在、`x64`、Python `3.10–3.12`（`.venv` / Conda / 全局 Python 均可；全局环境仅给非阻塞提示） | `not_found` / `store_stub_only` / `wrong_version` |
| 3 | PyTorch CUDA 加速 | `& $py -c "import torch; ...; torch.ones(1, device='cuda')"` | 可导入、`torch.cuda.is_available() == True`、最小张量分配成功 | `missing_torch` / `cpu_only` / `cuda_init_failed` |
| 4 | FunASR 核心依赖 | `& $py -c "import funasr, modelscope, torchaudio, soundfile, numpy; ..."` | 全部模块均可正常导入，返回各包版本号 | `missing_deps`（列出缺失项） |
| 5 | FFmpeg 命令行工具 | 遵循 6.1 自动发现或手动路径，执行 `-version` | 退出码 0 且解析到版本号 | `not_found` / `exec_failed` |

> **关键细节**：所有探测项即使前项失败也尽量并行跑完（单项超时 `10s`），以保证一次性向用户与 Agent 呈报完整的 5 项快照。若未发现任何可用 Python 解释器，项 3、4 标记为「待前置 Python 环境就绪后检测」，并在提示词中明确指导先安装或创建 `%LOCALAPPDATA%\VoiceInk\venv`。

### 6.3 模型权重完整性检查
在 5/5 全部通过后，按 6.1 确定 `modelsDir`（若为空且未探测到完整 ModelScope 缓存，则引导打开「首次模型下载」）：
- 检查 `FunAudioLLM/Fun-ASR-Nano-2512` 目录下是否存在 `model.py`、`config.yaml`（或 `configuration.json`）及权重文件；
- 检查 `iic/speech_fsmn_vad_zh-cn-16k-common-pytorch` 目录下是否存在 `configuration.json` 与 `model.pt`。
- 任一缺失时底部状态栏保持环境 5/5 正常（避免与依赖错误混淆），提示模型待下载，点击进入下载引导弹窗。

### 6.4 动态 Markdown Agent 修复提示词模板
严格从真实探测快照动态渲染，**禁止硬编码显卡型号、驱动版本或用户个人目录**（与 `src-tauri/src/prompt.rs` 一致）：

````markdown
# 修复 声印 (VoiceInk) 的 Windows 本地推理环境

请先复核下列本机体检快照，仅修复缺失或异常项。修复完成后逐项汇报实际路径、依赖版本与验收命令输出。

## 硬件与当前配置快照
- 系统：Windows 11 x64
- 显卡与驱动：{{GPU_NAME}} ({{VRAM_GB}} GB) · 驱动 {{DRIVER_VERSION}} · nvidia-smi CUDA {{CUDA_VERSION}}
- 配置文件路径：`{{CONFIG_PATH}}`（支持 Agent 增量更新工具路径）
- 当前探测到的 Python 候选：`{{DETECTED_PYTHON_OR_NONE}}`
- 用户手动配置的 Python 路径：{{PYTHON_PATH_OR_AUTO}}
- 当前探测到的 FFmpeg：`{{DETECTED_FFMPEG_OR_NONE}}`
- 用户配置的模型缓存目录：{{MODELS_DIR_OR_UNSET}}
- 默认建议根目录：`{{DEFAULT_ROOT}}`
- 目标模型：`FunAudioLLM/Fun-ASR-Nano-2512` 与 `iic/speech_fsmn_vad_zh-cn-16k-common-pytorch`

## 环境检测结果（{{PASS_COUNT}}/{{TOTAL_COUNT}} 通过）
{{BULLET_LIST_OF_ALL_5_CHECKS_WITH_ACTUAL_VERSIONS_OR_ERROR_TEXT}}

---

## 执行步骤与约束（务必按顺序遵守）

### 第 1 步：只读盘点，优先复用本机已有资源
在新建目录或下载任何大文件前，请先只读检查本机已有资源，能安全复用则优先复用：
1. **已有独立虚拟环境**：检查本机是否已有可用的隔离环境（venv / Conda，Python 3.10–3.12 x64），若已装好可用 CUDA 版 `torch` / `funasr` 则直接复用。
2. **已有 FFmpeg**：检查 PATH 或常见工具目录（Scoop / Winget / Chocolatey 等）中是否已有可用的 `ffmpeg.exe` 与 `ffprobe.exe`。
3. **已有模型缓存**：检查用户已有目录或 `%USERPROFILE%\.cache\modelscope` 中是否已下载目标模型。
4. **本地包缓存**：安装依赖时允许复用本机已有 `pip` / `uv` wheel 缓存，减少重复下载。
5. **复用安全红线**：禁止直接向系统全局 Python 或用户其他项目的虚拟环境中安装、升级或降级依赖；禁止修改显卡驱动或系统全局 PATH；禁止删除用户原有模型或项目文件。

### 第 2 步：若需新建或下载依赖，先询问用户安装位置
如果第 1 步已能全部复用、无需新建目录或下载大文件，可跳过询问直接进入验收与配置回写。
否则（完整新建约需 **4～6 GB** 空间），**在创建目录或下载前必须先暂停并向用户确认**：
- **选项 A（默认用户目录）**：安装到 `{{DEFAULT_ROOT}}`
- **选项 B（自定义独立目录）**：请用户输入一个完整的自定义文件夹路径（例如 `D:\Projects\AIProjects\VoiceInkEnvironment`）

待用户确认根目录 `<ROOT>` 后，将所有新建内容统一收口到 `<ROOT>` 下，保持完全独立、不受外部环境破坏影响：
```text
<ROOT>\
├── python\             # 独立 Python 3.11/3.12 x64 运行时（与系统 Python 完全解耦）
├── venv\               # 声印专属虚拟环境（基于 <ROOT>\python 创建，确保 sys.prefix != sys.base_prefix）
├── tools\ffmpeg\bin\   # ffmpeg.exe + ffprobe.exe（仅在需要下载时放入）
├── models\             # 模型目录（新建或复用后同步写入 config.json 的 modelsDir）
└── .cache\             # 安装期临时重定向 PIP_CACHE_DIR / UV_CACHE_DIR / TEMP，验收后清理，不占 C 盘
```
> 说明：优先使用独立 Python 运行时（例如通过 `uv` 获取 `python-build-standalone` 放入 `<ROOT>\python\`，或官方独立解释器）再创建 `<ROOT>\venv\`，确保即使系统原有 Python / Conda 被卸载或损坏，声印仍可正常运行。

### 第 3 步：需要下载时，优先使用国内安全可信的镜像源
所有下载必须满足：**仅使用国内知名高校或云厂商的官方 HTTPS 镜像**，禁止使用来路不明的第三方网盘或私人反代，禁止跳过 TLS/SSL 证书校验，且仅在当前命令或进程环境变量中临时指定源（不修改用户全局 pip / uv 配置）。若镜像缺少目标版本，自动平滑回退到官方源：

1. **普通 PyPI 依赖**（`funasr`、`modelscope`、`soundfile`、`numpy` 等）：
   - 优先顺序：
     1. 清华 TUNA：`https://pypi.tuna.tsinghua.edu.cn/simple`
     2. 阿里云：`https://mirrors.aliyun.com/pypi/simple/`
     3. 中科大：`https://pypi.mirrors.ustc.edu.cn/simple/`
   - 回退源：`https://pypi.org/simple`
2. **PyTorch CUDA 轮子**（`torch`、`torchaudio`）：
   - 注意：普通 PyPI 镜像通常不含 Windows CUDA 轮子，请使用专门的 PyTorch wheel 镜像，并根据本机 `nvidia-smi` 显示的最高 CUDA 版本向下匹配 `<cu版本>`（例如 `cu124` / `cu126` / `cu128`）：
     1. 南京大学镜像：`https://mirror.nju.edu.cn/pytorch/whl/<cu版本>`
     2. 阿里云镜像：`https://mirrors.aliyun.com/pytorch-wheels/<cu版本>/`
   - 回退源：`https://download.pytorch.org/whl/<cu版本>`
   - 若升级或重装 PyTorch，先记录 `pip freeze`；遇到依赖冲突先向用户报告，禁止盲目强制覆盖。
3. **独立 Python 运行时**（若使用 `uv` 安装）：
   - 优先通过国内可信镜像（如南京大学镜像 `UV_PYTHON_INSTALL_MIRROR=https://mirror.nju.edu.cn/github-release/astral-sh/python-build-standalone`）加速；不可达时回退官方源。
4. **模型权重**：
   - 使用阿里魔搭社区（ModelScope，`modelscope.cn`，国内直连高速），不走 HuggingFace。
5. **FFmpeg Windows x64**（需同时包含 `ffmpeg.exe` 与 `ffprobe.exe`）：
   - 仅使用 FFmpeg 官网认可的构建来源（Gyan.dev / BtbN，可通过 `winget` 的 `Gyan.FFmpeg` 或国内可信开源镜像获取原包），解压到 `<ROOT>\tools\ffmpeg\bin\` 并校验版本输出。

### 第 4 步：验收、清理临时缓存并自动回写配置
1. 将下方脚本中的路径替换为**实际复用或新建的绝对路径**并执行验收：
```powershell
$py = '{{VERIFY_PYTHON_OR_PLACEHOLDER}}'
$ffmpeg = '{{VERIFY_FFMPEG_OR_PLACEHOLDER}}'
nvidia-smi
& $py -m pip check
& $py -c "import sys,torch,torchaudio,funasr,modelscope,soundfile,numpy; assert sys.prefix != sys.base_prefix, 'not in venv'; print(sys.executable, torch.__version__, torchaudio.__version__); assert torch.cuda.is_available(); print(torch.cuda.get_device_name(0)); print(torch.ones(1, device='cuda'))"
& $ffmpeg -version
```
2. 验收通过后，若创建了 `<ROOT>\.cache\`，将其清理以释放磁盘空间（不要删除用户原本的全局缓存）。
3. 读取 `{{CONFIG_PATH}}`（若不存在则按规范创建），**严格保留其余所有用户设置字段**，仅将验收通过的实际绝对路径写入：
   - `pythonPath`
   - `ffmpegPath`
   - `modelsDir`（若本次在 `<ROOT>\models` 新建或确认了可复用的模型目录）
   以合法 UTF-8 JSON 保存。
4. 完成后提醒用户在声印（VoiceInk）内直接点击「重新检测」；软件会先热重载 `config.json` 再复检确认 5/5 通过。
````

### 6.5 首次模型下载流程
- 由 Python Worker 的 `downloader.py` 调用 `modelscope.hub.snapshot_download.snapshot_download(repo_id, local_dir=target_dir)`；
- `modelscope` 原生支持分片断点续传；暂停/取消时通过子进程退出或中断信号中止，再次点击「继续下载」自动续传已完成文件；
- 进度计算通过后台采样 `target_dir` 已落盘字节数（结合 repo file list 总大小）每 `250ms` 推送一次 `download_progress`，避免 `tqdm` 污染 stdout；
- 下载完成后更新 `config.json` 中的 `modelsDir`，通过校验后即可点击「返回工作台」并按策略预加载模型。

---

## 7. 数据持久化与导出规范

### 7.1 配置文件（`%APPDATA%\VoiceInk\config.json`）

所有路径与热词默认值**严格为空字符串**：

```json
{
  "version": 1,
  "loadPolicy": "lazy",
  "idleUnloadMinutes": 10,
  "batchProfile": "balanced",
  "globalHotwords": "",
  "fillerOn": true,
  "fillerTiers": {
    "modal": true,
    "stutter": true,
    "phrase": false
  },
  "fillerWords": "",
  "fillerRules": "",
  "autoSave": true,
  "autoSaveFormats": ["txt"],
  "saveMode": "source",
  "outputDir": "",
  "theme": "light",
  "closeBehavior": "quit",
  "modelsDir": "",
  "pythonPath": "",
  "ffmpegPath": ""
}
```

- 字段约束：
  - `loadPolicy`: `"auto" | "lazy"`
  - `idleUnloadMinutes`: `5 | 10 | 30 | null`（`null` 表示不自动释放）
  - `batchProfile`: `"eco" | "balanced" | "fast"`
  - `autoSaveFormats`: `Array<"txt" | "srt" | "md">`，当 `autoSave == true` 时至少保留 1 项
  - `saveMode`: `"source" | "custom"`，当 `autoSave == true && saveMode == "custom"` 时必须校验 `outputDir` 非空
  - `theme`: `"light" | "dark" | "system"`
  - `closeBehavior`: `"quit" | "tray"`
- 写入方式：先写临时文件 `config.json.tmp` 再原子重命名替换，防止意外断电损坏配置。
- **Agent 协同读写与热重载契约**：
  - **首次启动初始化**：首次启动且 `config.json` 不存在时自动落盘干净的默认 JSON，确保外部 Agent 随时可读取并做增量修改。
  - **磁盘热重载（防旧内存覆盖）**：点击「重新检测」、打开「设置」抽屉、或窗口重新获焦且检测到文件 `mtime` 变更时，Rust 优先从磁盘重新读取并同步到前端状态；确保 Agent 改完立即可见，且后续在界面保存设置时不会冲掉 Agent 的改动。
  - **非法 JSON 容错**：若外部修改意外引入 JSON 语法错误，绝不崩溃或清空原文件，回退使用上一份有效内存配置并弹出明确错误提示（含位置说明）。

### 7.2 SQLite 数据库（`%APPDATA%\VoiceInk\history.db`）

```sql
PRAGMA journal_mode = WAL;
PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS tasks (
  id              TEXT PRIMARY KEY,          -- 例: t_20261229_ab12cd
  parent_task_id  TEXT REFERENCES tasks(id) ON DELETE SET NULL,
  file_name       TEXT NOT NULL,
  source_path     TEXT NOT NULL,
  source_dir      TEXT NOT NULL,
  file_size_bytes INTEGER NOT NULL,
  duration_ms     INTEGER NOT NULL,
  state           TEXT NOT NULL CHECK (state IN ('wait','audio','vad','asr','done','paused','cancel','error')),
  error_code      TEXT,
  error_message   TEXT,
  total_segments  INTEGER NOT NULL DEFAULT 0,
  done_segments   INTEGER NOT NULL DEFAULT 0,
  elapsed_ms      INTEGER NOT NULL DEFAULT 0,
  hotwords_json   TEXT,                      -- null 表示继承全局热词；JSON 数组表示任务快照
  waveform_json   TEXT,                      -- 150-bin 归一化振幅数组
  saved_paths_json TEXT NOT NULL DEFAULT '[]',
  cache_dir       TEXT,                      -- audio.wav 与 vad.json 所在路径
  is_archived     INTEGER NOT NULL DEFAULT 0,-- 0=当前队列 1=历史记录
  created_at      INTEGER NOT NULL,          -- Unix ms
  updated_at      INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS segments (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  task_id       TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
  idx           INTEGER NOT NULL,            -- 切片序号（0-based）
  start_ms      INTEGER NOT NULL,
  end_ms        INTEGER NOT NULL,
  paragraph_idx INTEGER NOT NULL DEFAULT 0,
  raw_text      TEXT NOT NULL,               -- 模型原始识别输出
  edited_text   TEXT NOT NULL,               -- 用户校对后文本（初始等于 raw_text）
  UNIQUE(task_id, idx)
);

CREATE INDEX IF NOT EXISTS idx_tasks_archived_created ON tasks(is_archived, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_segments_task_idx ON segments(task_id, idx);

-- FTS5 全文索引：支持历史文件名与正文秒搜
CREATE VIRTUAL TABLE IF NOT EXISTS segments_fts USING fts5(
  task_id UNINDEXED,
  file_name,
  content,
  tokenize = 'unicode61'
);
```

- **CJK 搜索兼容说明**：SQLite `unicode61` 对连续中文不做词切分，历史搜索在 Rust 端组合使用：`tasks.file_name LIKE '%q%'` + `segments.edited_text LIKE '%q%'`（个人本地历史库万级段落内毫秒级响应），FTS5 辅助英文/数字词项加速。
- **编辑落盘**：前端就地修改单句（`Enter` / `blur`）触发 `update_segment_text(task_id, idx, new_text)`，只更新 `edited_text`，保留 `raw_text` 以便未来支持“还原原文”。

### 7.3 导出与自动保存规则
- **编码与换行**：统一 **UTF-8 with BOM (`\uFEFF`) + CRLF (`\r\n`)**，确保 Windows 记事本、Excel 与 Premiere/剪映/达芬奇正确识别中文。
- **格式规范**：
  - `.txt`：按 `paragraph_idx` 拼接纯文本，段间空一行；
  - `.md`：`# <不含扩展名的文件名>\n\n` + 纯文本段落；
  - `.srt`：严格按真实 VAD 毫秒区间输出：
    ```text
    1
    00:00:00,315 --> 00:00:04,820
    大家好，欢迎回来。

    2
    00:00:05,100 --> 00:00:12,340
    今天我们在 Unreal Engine 5 里做一个材质效果。
    ```
- **保存位置与重名保护**：
  - `saveMode == "source"`：写入原视频所在目录；
  - `saveMode == "custom"`：写入 `outputDir`；
  - 若目标文件已存在，**绝不静默覆盖**：依次尝试 `<stem> (1).<ext>`、`<stem> (2).<ext>`……，并将实际写入路径数组存入 `tasks.saved_paths_json`。
- **手动导出**：工作台「导出 ▾」菜单调用 Tauri 原生保存文件对话框（允许用户临时另存到任意路径），并支持导出已完成全文或进行中已识别部分。

---

## 8. UI / UX 交互规格（对齐定型原型）

### 8.1 窗口 chrome 与布局约束
- **Windows 11 无边框窗口**：`decorations: false`，`minWidth: 960`，`minHeight: 640`，默认 `1280 × 820`，最大化时取消外圆角贴边。
- **顶部标题栏**（高 `54–60px`，可拖拽区 `data-tauri-drag-region`，双击切换最大化）：
  - 左侧：图标 `01` + 应用名；
  - 右侧：设置齿轮按钮 + 分割线 + Windows 原生风格 `─ □ ×` 窗口按钮（关闭按钮 hover 红底 `#c42b1c`）。
  - **不包含**顶部 `工作台 / 环境体检` 导航 tab，**不包含**顶部深色模式切换按钮。
- **主工作区**：左 `32fr` / 右 `68fr` 栅格（宽屏自适应内边距）。
  - **左栏**：拖放投放区（标题为 `拖入视频或音频`，`onDragDropEvent` 全窗口拖拽蒙层 + 「选择文件」「选择文件夹」按钮）→ `当前队列 / 历史记录` Tab（历史 Tab 带条数角标与归档脉冲动画；当前队列右侧提供 **`管理 ▾`** 2+2 批量菜单：`全部开始`、`全部取消` / `清除已取消与失败`、`清空当前队列`；历史 Tab 右侧提供 **`清空历史`**）→ 历史搜索框（仅历史 Tab 可见）→ 任务卡片列表（统一圆润视频/音频图标、时长/大小或日期、阶段徽章、进度条、悬浮快捷操作：按状态展示置顶/暂停/继续/重新开始/取消/热词重跑/打开目录/删除与更多菜单）。
    - **暂停 vs 取消语义**：暂停保留已识别进度并顺延处理下一条排队任务，继续时从断点续跑；取消立即中止当前步骤（含 FFmpeg 子进程），再次点击「重新开始」时原地清空半截文字并复用已有音频/VAD 缓存从第 0 段重跑，不克隆重复卡片。
    - **完成自动归档**：任务完成后自动移入「历史记录」，若用户正停留在它的正文页则继续保留展示不跳空。
    - **分级删除确认**：排队中、已取消、失败条目点击移除直接删除；历史记录、已完成及已有识别文字的已暂停条目弹出二次确认框防误删，并明确提示不删除磁盘导出文件。
  - **右栏**：结果头（文件名最多 2 行，点击可展开 + 状态徽章 + 时长/耗时/字数/语言元信息）→ 工具栏（**强制单行 `flex-wrap: nowrap`**，包含 `纯文本 / 时间轴` 分段切换、正文搜索框且匹配计数 `white-space: nowrap` 不折行、`过滤` 按钮与数字角标、`热词` 按钮、`复制全文`、`导出 ▾`；窄窗口渐进隐藏文字仅保留图标 + `title` 提示：`<= 1220px` 隐藏 `过滤 / 热词 / 导出` 文字，`<= 1060px` 同步隐藏 `纯文本 / 时间轴 / 复制全文` 文字，确保至最小宽度 `960px` 均不换行）→ 可滚动正文区（单句保持直接点击可编辑、允许出现光标；移除外扩 `outline`，改用 `box-decoration-break: clone` 与 `inset` 内边框避免穿插相邻句子；支持左键拖动划选部分文字与 `Ctrl+C` 复制，光标在句内未拖选时按 `Ctrl+C` 复制当前整句，`Esc` 还原，`Enter` 保存）→ 底部真实 150-bin 波形进度条与暂停/继续/重新开始操作栏。
  - **原生桌面交互**：全局禁用 WebView2 默认浏览器右键菜单；界面框架默认禁用鼠标拖选与图标拖拽，仅在输入框、文本域与转写正文区域保留文字选中和编辑能力。
  - **「口水词过滤」浮层文案约束**：开关、三级规则及高级区统一使用「过滤」表述，避免冗余括号说明；移除底部长免责声明文案，仅保留顶部开关、三级规则、自定义口头禅、高级自定义替换规则（左中文说明 + 右纯规则，无 `#` 符号）与实时过滤统计条。
- **底部状态栏**（唯一入口集中收口）：
  - 左侧：模型状态圆点与文案 + 显卡名与真实显存占用条；
  - 右侧：`加载模型 / 释放显存` 按钮（图标分别为 `bolt` / `eject` / 加载中 `spin`）→ `环境正常 (5/5)` 或红底高亮 `环境异常 (X/5) · 点击修复` → `自动保存：原目录/指定目录 .txt ...`（点击原地**向上弹出**自动保存浮层，含开关、`.txt/.srt/.md`、位置切换与目录选择，无分割线、无「更多设置」）。

### 8.2 设置抽屉（右侧滑出，`width: min(480px, 94vw)`）
共 6 个分组：
1. **模型与性能**：模型加载策略、显存自动回收时长、性能批处理档位（`省显存 / 均衡 / 极速`）。
2. **全局热词**：多行文本框（默认空，无预设词）。
3. **口水词过滤**：默认开启开关（同步作用于自动保存）、三级内置规则勾选、默认自定义口头禅（默认空）、折叠的高级默认替换规则（左说明 + 右纯规则示例，无 `#` 符号，保持简洁少括号）。
4. **自动导出**：总开关、导出格式勾选、保存位置分段切换（`原视频所在目录 / 指定保存目录`）、指定目录输入框 + 原生目录选择按钮。
5. **外观与窗口**：界面主题（`浅色 / 深色 / 跟随系统`，实时预览，点击取消可回滚）、关闭窗口行为（`直接退出并释放显存 / 最小化到系统托盘`）。
6. **本地工具路径**（与 6.1 自动发现策略一致）：
   - `Python 解释器` 与 `FFmpeg 路径`：默认留空，占位文案为 **`自动识别（留空）· 或点击右侧手动指定`**。
   - `模型存放目录`：默认留空，占位文案为 **`下载模型时选择，或点击右侧手动指定`**。
   - **实时只读状态回显行**：每个输入框下方显示当前生效来源（例如绿色 `已自动识别：C:\...\ffmpeg.exe`、蓝色 `已探测到完整缓存（点击直接复用）` 或灰色 `未检测到，请在环境体检中修复 / 下载模型时选择`）。
   - **手动覆盖与恢复自动**：手动选择文件/目录后出现清除按钮（`×`），点击清空即恢复自动识别；分组标题右侧提供 **`重新探测`** 按钮。

### 8.3 系统托盘与通知
- 启用 `closeBehavior == "tray"` 时点击 `×` 隐藏主窗口至托盘；托盘菜单提供：`显示主窗口`、`释放显存`、`退出并释放显存`。
- 若 `closeBehavior == "quit"` 且存在进行中任务或下载任务，弹出二次确认弹窗（取消 / 退出并释放显存）。
- 任务在窗口失焦或最小化至托盘期间完成时，发送 Windows 原生 Toast 通知，点击恢复窗口并定位该任务。

### 8.4 原型中必须移除的演示元素（生产版清零）
- 顶部 `#preview` 原型状态预览条；
- 拖放区的 `模拟拖入新视频` 按钮；
- 任何硬编码的演示任务（`demoUE` 等）、演示文案与「原型仅演示……」说明文字；
- 所有示例/预设路径与预设热词；
- 波形渲染中的正弦假数据（替换为真实 150-bin PCM 峰值）。

---

## 9. 开发里程碑与验收清单

| 里程碑 | 交付范围 | 核心验收标准 |
| :--- | :--- | :--- |
| **M1：骨架 + 体检 + Worker 握手** | 初始化 Tauri v2 + React 19 + Vite 工程；落实无边框窗口、主题 CSS tokens、icon 01 集成；实现 `config.json`、`preflight.rs`（5 项探测）、动态 Agent 修复提示词、Windows Job Object + `worker/main.py` fd1 隔离与 `ping` 握手。 | 1. 故意配错路径/缺失 FFmpeg 时 5 项快照准确、提示词真实无硬编码；<br>2. 实测 `Fun-ASR-Nano-2512` 的 `model.py` 在 `batch_size=1/4/8` 下的批量调用与 `hotwords` 传参行为；<br>3. 任务管理器强杀 Tauri 进程后，Python Worker 随之立即退出且显存归零。 |
| **M2：完整流水线 + 流式 UI + SQLite** | 实现 `onDragDropEvent` 文件夹递归扫描、`media.rs` 抽音与 150-bin 波形、`vad_runner.py`、`asr_runner.py`（流式 `asr_batch` + OOM 回退）、`db.rs`（SQLite + 编辑落盘 + 历史检索）、队列与正文流式展示。 | 1. 拖入中英混合长视频（>10 分钟）与纯静音文件均能正确完成；<br>2. 识别过程中文字逐批上屏、波形真实推进；<br>3. 暂停/释放显存后 `nvidia-smi` 显存回落 `0.0 GB`，恢复后从断点续跑不重跑已完成切片。 |
| **M3：热词重跑 + 下载 + 自动保存 + 托盘** | 实现 `downloader.py`（ModelScope 下载与续传）、热词编辑与缓存复用重跑、`.txt/.srt/.md` 自动保存与手动导出（UTF-8 BOM + CRLF + 重名保护）、设置抽屉、自动保存上弹浮层、托盘与 Toast 通知。 | 1. 热词重跑复用 `audio.wav` 与 `vad.json`，明显跳过抽音与 VAD；<br>2. 导出 `.srt` 可正常导入剪辑软件且时间戳准确，Windows 记事本打开无乱码；<br>3. 主题取消能准确回滚，路径与热词默认全空；<br>4. 首次下载中断后再次启动可续传。 |
| **M4：健壮性测试 + 轻量打包** | 边界与压力测试（中文/空格/长路径、无音轨视频、高分辨率多屏 DPI 缩放、OOM 模拟、闲置超时回收）；构建 Windows NSIS 安装包。 | 1. 安装包体积 `< 15 MB`，解包检查不含 Python / PyTorch / FFmpeg / 模型文件；<br>2. 干净路径下首次启动→体检→配置→下载→拖入转写→导出→退出释放显存全链路通过。 |

---

## 10. 风险与应对

| 风险 | 影响 | 应对措施 |
| :--- | :--- | :--- |
| `Fun-ASR-Nano-2512` `model.py` 对 `batch_size > 1` 或多段 `hotwords` 支持差异 | M2 批量推理报错或吞吐不如预期 | 在 M1 阶段直接用本地 `.venv` 实测 `model.py` 接口；若不兼容批量列表输入，优先按 `model.generate` 文档格式适配或退回串行流式，同时保留 `eco/balanced/fast` 档位配置口。 |
| 第三方库往 stdout 打印内容污染 NDJSON | RPC 解析断连 | 在 `worker/main.py` 导入任何包之前完成 `os.dup(1)` + `os.dup2(2, 1)` 硬隔离，并在 Rust 解析层对非 JSON 行做容错告警记录而非 panic。 |
| 视频路径含中文、emoji、空格或超长路径 | FFmpeg / Python 报找不到文件 | 全程使用参数数组传参（禁拼接 shell 字符串），Python 侧强制 `PYTHONUTF8=1`，Rust 路径使用 `PathBuf` 处理。 |
| ModelScope 下载过程网络波动或国内镜像超时 | 首次下载失败 | 利用 `snapshot_download` 自带续传能力，向 UI 透传具体失败文件与错误原因，支持一键重试继续。 |
| PyTorch / CUDA 版本在用户机器上组合不一 | 用户修复环境受阻 | 修复提示词基于真实 `nvidia-smi` 与 `pip freeze` 信息动态生成，不强行锁定不兼容的旧版本，优先引导 Agent 核对兼容性并执行验证命令。 |
