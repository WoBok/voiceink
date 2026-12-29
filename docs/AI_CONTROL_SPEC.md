# 声印 · VoiceInk — AI 操控能力架构设计文档

> **文档版本**：v1.0（设计评审稿）  
> **适用基线**：VoiceInk `v0.2.0`（Tauri v2 + Rust + React 19 + SQLite WAL/FTS5 + 独立 Python Worker）  
> **目标平台**：Windows 11 x64  
> **关联规格**：[SPEC.md](./SPEC.md)  
> **文档状态**：v1.0 已实现（本地 HTTP API、无头单实例、voiceink-cli 与 voiceink-mcp）。

---

## 1. 设计目标与核心原则

将 VoiceInk 的全部核心业务能力（队列调度、模型生命周期、文稿读写、全文检索、规则维护、导出）以**结构化、单实例、安全可控**的方式开放给外部 AI Agent 与自动化脚本，同时保证与桌面 GUI 用户的并发操作互不干扰、显存不冲突、数据不损坏。

1. **拒绝 GUI 自动化**：不依赖截图与模拟点击，直接调用后端结构化服务层，降低 Token 消耗并避免窗口缩放、模态弹窗与长文本滚屏导致的脆弱性。
2. **全局单推理实例**：桌面 GUI 与 AI 入口始终共享同一个 Rust 核心服务与 Python 推理 Worker，杜绝双进程同时加载 `Fun-ASR-Nano-2512` / `SenseVoiceSmall` 撑爆 8 GB / 12 GB 显存或争抢 SQLite 写锁。
3. **未启动 GUI 也可操作**：读操作零进程直读本地库；写操作与 GPU 转写按需拉起无 WebView2 窗口的 `--headless` 后台模式，用完自动退出。
4. **状态实时双向同步**：AI 发起的任务、模型切换与规则变更通过统一事件总线广播到桌面窗口；用户在界面里的暂停、编辑与切模型也立刻对 AI 可见。
5. **安全默认收紧**：AI 控制接口默认关闭；仅监听 `127.0.0.1`；启用动态 Bearer Token、`Host` 校验与三级权限模型，破坏性操作默认禁止。
6. **界面文案精简无括号**：所有面向用户的界面标题、开关名称、标签、说明文字与弹窗提示**严禁使用解释性括号**。

---

## 2. 核心问题：软件未完全启动时，Agent 如何后台操作？

**结论：完全不需要先打开完整桌面窗口，Agent 也可以安全地操控 VoiceInk。**

### 2.1 三种技术路线对比

| 方案 | 原理 | 优点 | 缺点与否决原因 | 结论 |
| :--- | :--- | :--- | :--- | :--- |
| 独立 CLI 直调 Python Worker | 每次命令自行启动 Worker 与读写 DB | 无需主程序通信 | 用户若同时打开桌面端，**双份模型加载直接 OOM**；两套调度/迁移/SQLite 写逻辑易漂移 | 不采用 |
| Windows 系统服务（Session 0） | 注册常驻后台服务进程 | 开机即用 | 涉及管理员提权、Session 0 与桌面/CUDA/托盘隔离、安装卸载与升级复杂、长期占用内存 | 不采用 |
| **分层双通道：零启动只读 + 无头单实例 `--headless`** | 只读直连 SQLite；有状态/GPU 操作按需静默拉起无 WebView2 的单实例主机 | **读操作零开销**；写操作仅约 15–20 MB 内存；单推理实例绝不冲突；**双击图标可无缝升级为完整界面** | 需将静态窗口改为懒创建并接入单实例插件（改动小且可控） | **推荐采用** |

### 2.2 三态运行模型

```mermaid
stateDiagram-v2
    [*] --> Offline: "软件未运行"
    Offline --> Offline: "只读操作: 直读 history.db 与 config.json"
    Offline --> Headless: "AI 触发写/GPU 操作: 静默拉起 --headless"
    Headless --> Offline: "任务完成 + 显存释放 + 闲置超时自动退出"
    Headless --> GUI: "用户双击图标: 懒创建 main 窗口并翻转 ephemeral=false"
    Offline --> GUI: "用户双击图标: 正常启动 GUI"
    GUI --> Offline: "用户退出且无活跃任务"
```

#### 形态 0：零启动直读（Zero-Launch Read-Only）
- **适用操作**：查历史列表、搜关键字、读已有文稿、导出已有文稿、读配置、查询模型目录与文件完整性。
- **实现方式**：`voiceink-cli` / `voiceink-mcp` 检测到无运行中实例时，直接以只读方式打开 `%APPDATA%\VoiceInk\history.db`：
  - 连接参数：`SQLITE_OPEN_READ_ONLY` + `PRAGMA query_only = ON;` + `PRAGMA busy_timeout = 5000;`
  - 配置文件：直接读取 `%APPDATA%\VoiceInk\config.json`（不修改、不创建）。
- **开销**：不拉起 `voiceink.exe`、不创建 WebView2、不占用显存；响应耗时 `< 50 ms`，内存 `< 10 MB`。

#### 形态 1：无头后台托管（Headless Daemon，`voiceink.exe --headless`）
- **适用操作**：提交转写任务、控制任务状态、切换/下载模型、释放显存、更新热词或口水词规则、执行完整环境体检。
- **实现方式**：
  1. 若无运行实例且配置 `aiControl.allowHeadlessLaunch == true`，由调用方通过 `CREATE_NO_WINDOW` 静默启动 `voiceink.exe --headless`。
  2. 将 `tauri.conf.json` 中的静态 `app.windows` 配置改为在 Rust `setup()` 中按启动参数动态创建——携带 `--headless` 时**跳过创建 WebView2 `main` 窗口**，无弹窗、不抢焦点、不出现在任务栏。
  3. 仅初始化 `AppState`、SQLite、本地 HTTP API 服务、Job Object 监管与可选的轻量托盘图标；基础内存占用仅约 **15–20 MB**（远低于完整 WebView2 窗口的 120–250 MB）。
  4. 标记 `ephemeral = true`：当队列无运行/等待任务、无活跃下载、无活跃 SSE/长轮询等待请求时，先按策略释放显存（见 6.3 兜底规则），连续闲置达到 `headlessIdleExitMinutes`（默认 **15 分钟**）后自动优雅退出并清理 `runtime.json`。

#### 形态 2：无缝升级为桌面窗口（Seamless Upgrade to GUI）
- 无头后台正在运行期间，如果用户双击桌面图标或开始菜单快捷方式：
  1. 借助 `tauri-plugin-single-instance` 与 Windows 命名互斥体 `Local\VoiceInk_SingleInstance_Mutex`，新进程立即将激活信号转发给已有无头实例后自身退出。
  2. 已有实例按需懒创建 `main` WebView2 窗口并置顶聚焦，同时将内部状态从 `mode = "headless", ephemeral = true` 翻转为 `mode = "gui", ephemeral = false`。
  3. **整个过程零任务中断、零显存重加载**，界面瞬间接管当前正在跑的抽音/切片/识别实时流。

---

## 3. 总体分层架构与现有代码改造点

### 3.1 分层架构图

```mermaid
flowchart TD
    subgraph Clients["调用入口"]
        UI["React 19 桌面窗口"]
        CLI["voiceink-cli + SKILL.md"]
        MCP["voiceink-mcp stdio 代理"]
    end

    subgraph Transport["本地通信层"]
        IPC["Tauri IPC Commands"]
        HTTP["Local HTTP API 127.0.0.1 + Bearer Token"]
        RO["离线只读直连 SQLite ReadOnly"]
    end

    subgraph Core["VoiceInk Rust 核心宿主 (AppState)"]
        SVC["core_service.rs 统一业务门面"]
        EVT["EventSink 事件总线"]
        SCHED["队列调度 / 模型切换 / 预检缓存"]
        DB["SQLite WAL + FTS5 / config.json"]
        EXP["过滤与导出引擎"]
    end

    subgraph Runtime["底层执行单元"]
        FF["FFmpeg 抽音与探测"]
        PY["Python Worker NDJSON + Job Object"]
        FS["本地文件系统"]
    end

    UI <--> IPC
    IPC --> SVC
    CLI --> HTTP
    CLI -.->|"未运行时只读查询"| RO
    MCP --> HTTP
    MCP -.->|"未运行时只读查询"| RO
    HTTP --> SVC
    RO --> DB
    SVC --> SCHED
    SVC --> DB
    SVC --> EXP
    SCHED --> FF
    SCHED --> PY
    EXP --> FS
    SCHED --> EVT
    EVT -->|"main 窗口存在时 emit"| UI
    EVT -->|"broadcast 推送 SSE"| HTTP
```

### 3.2 现有代码映射与重构点

基于当前 `<repo>\src-tauri\src\` 的模块结构，最小侵入改造点如下：

| 现有文件 | 需新增 / 改造内容 | 目的 |
| :--- | :--- | :--- |
| [lib.rs](file:///E:/AIProjects/VoiceInk/src-tauri/src/lib.rs) | 拆出协议无关的 `core_service.rs`；`#[tauri::command]` 改为薄包装调用 `core_service`；接入 `tauri-plugin-single-instance`；`setup()` 按 `--headless` 动态决定是否创建 `main` 窗口 | 消除 IPC 与 HTTP 两套重复业务逻辑；实现单实例与懒建窗 |
| [tauri.conf.json](file:///E:/AIProjects/VoiceInk/src-tauri/tauri.conf.json) | 移除 `app.windows` 下的静态 `main` 窗口定义（或改为运行时 `WebviewWindowBuilder` 创建） | 保证 `--headless` 模式不拉起 WebView2 进程 |
| 新增 `api_server.rs` | 基于 `axum` 监听 `127.0.0.1:0`（或可选固定端口）；实现 Bearer Token 中间件、`Host` 头校验、权限分级拦截、SSE `/v1/events` 与全量 `/v1/*` 路由 | 为 CLI 与 MCP 提供统一本地 REST + SSE 接口 |
| 新增 `event_sink.rs` | 定义 `EventSink`（同时持有一份 `tokio::sync::broadcast::Sender<AppEvent>` 与 `AppHandle`），窗体未创建时自动跳过 WebView `emit` | 无头模式下不向不存在的窗口发事件，升级 GUI 后立刻恢复推送 |
| [paths.rs](file:///E:/AIProjects/VoiceInk/src-tauri/src/paths.rs) | 新增 `runtime_path()` → `%APPDATA%\VoiceInk\runtime.json`；新增 `ai_audit_log_path()` → `%LOCALAPPDATA%\VoiceInk\logs\ai-control.log` | 统一运行时发现文件与审计日志路径 |
| [config.rs](file:///E:/AIProjects/VoiceInk/src-tauri/src/config.rs) | `AppConfig` 增加 `ai_control: AiControlConfig`（含 `Default` 兼容旧版 `config.json`） | 默认关闭 AI 控制，支持平滑升级 |
| [db.rs](file:///E:/AIProjects/VoiceInk/src-tauri/src/db.rs) | 打开连接时追加 `PRAGMA busy_timeout = 5000;`；`tasks` 表平滑迁移增加可选 `origin TEXT NOT NULL DEFAULT 'ui'` 与 `idempotency_key TEXT`（唯一索引仅限非空值）；优化检索在 FTS5 `unicode61` 未命中中文短词时降级 `LIKE` 子串匹配 | 支撑并发只读、任务来源追踪、幂等防重复入队与中文检索精度 |
| [scheduler.rs](file:///E:/AIProjects/VoiceInk/src-tauri/src/scheduler.rs) | 所有状态变更统一走 `EventSink`；在 `ensure_models_loaded` 与 `run_single_task` 入口复用现有 `model_load_lock`、`CachedPreflight` 与队列互斥；新增无头闲置退出看门狗 | 保障人机并发一致与无头显存/进程自动回收 |

> **关键设计**：`voiceink-mcp` 不包含任何业务实现，仅是 `voiceink-cli` 共享的薄发现层 + 本地 HTTP 代理。这样所有规则、校验与状态机永远只有 Rust `core_service.rs` 一份真相源。

---

## 4. 服务发现与生命周期契约

### 4.1 `runtime.json` 结构

位置：`%APPDATA%\VoiceInk\runtime.json`  
写入时机：HTTP 服务成功 `bind` 端口后**原子写入**（先写 `runtime.json.tmp`，`flush` 后 `rename` 覆盖）。  
清理时机：优雅退出时校验 `instanceId` 与自身一致后删除；启动前若发现旧文件则做僵尸检测。

```json
{
  "apiVersion": "1",
  "appVersion": "0.2.0",
  "pid": 18432,
  "instanceId": "f47ac10b-58cc-4372-a567-0e02b2c3d479",
  "mode": "headless",
  "ephemeral": true,
  "host": "127.0.0.1",
  "port": 51842,
  "token": "64-hex-csprng-secret-token",
  "startedAt": 1798586400000,
  "permissions": {
    "read": true,
    "control": true,
    "destructive": false
  }
}
```

### 4.2 客户端发现与按需冷启动流程

1. 检查 `runtime.json` 是否存在：
   - 存在 → 校验 PID 存活且映像名为 `voiceink.exe`（防止 Windows PID 复用误判）→ 调用 `GET /v1/health`（超时 500 ms）验证响应体中的 `instanceId` 与文件一致。
   - 验证失败 → 视为僵尸文件，忽略并准备冷启动（新实例启动时会覆盖该文件）。
2. 若当前操作为**只读**且支持离线执行：直接走只读 SQLite 模式，不拉起进程。
3. 若当前操作需要**在线实例**：
   - 先读取 `config.json`：若 `aiControl.enabled == false` 返回 `AI_CONTROL_DISABLED`；若 `aiControl.allowHeadlessLaunch == false` 返回 `APP_NOT_RUNNING`。
   - 获取 Windows 命名互斥体 `Local\VoiceInk_Headless_Launch_Mutex`（等待最多 15 秒）：
     - 获得锁后**二次检查** `runtime.json` 与 `/v1/health`（防止并发冷启动惊群）。
     - 若仍无可用实例，使用 `CREATE_NO_WINDOW` 启动 `voiceink.exe --headless`，轮询 `runtime.json` + `/v1/health`（最多 10 秒）直到就绪后释放互斥体。
4. 若运行中发现 `401 UNAUTHORIZED`（例如用户在界面里点击了「重置访问密钥」）：客户端重新读取 `runtime.json` 后**仅重试一次**。

---

## 5. 面向 AI 的接口契约设计

接口按**业务意图**收敛为 4 大分组、12 个高内聚能力，不机械照搬前端的 30+ 细碎命令。

### 5.1 权限分级定义

| 级别 | 含义 | 默认状态 | 涵盖能力 |
| :--- | :--- | :--- | :--- |
| **L1 只读** | 查看状态、任务、文稿、检索、配置 | 启用控制接口后默认开启 | `get_status`、`list_tasks`、`get_task`、`get_transcript`、`search_history`、`run_preflight` |
| **L2 业务操作** | 提交转写、队列控制、导出新文件、切换/下载模型、释放显存、更新热词与过滤规则 | 启用控制接口后默认开启 | `transcribe`、`wait_task`、`control_task`、`export_transcript`、`switch_model`、`release_vram`、`download_model`、`update_rules` |
| **L3 破坏性操作** | 永久删除单条任务或历史记录、清空队列或历史、修改 Python/FFmpeg/模型根目录路径、覆盖已有导出文件 | **默认关闭**（需用户显式授权） | `delete_task`、`clear_queue`、`clear_history`、`overwrite=true`、`update_env_paths` |

### 5.2 统一接口映射表

| 分组 | HTTP 路由 | CLI 子命令 | MCP Tool 名 | 核心参数 | 离线只读 | 权限 |
| :--- | :--- | :--- | :--- | :--- | :---: | :---: |
| 状态 | `GET /v1/health` | — | — | 无（免 Token，仅返回版本与 `instanceId`） | 否 | 公开 |
| 状态 | `GET /v1/status` | `voiceink status` | `get_status` | 可选 `include_preflight` | 部分 | L1 |
| 状态 | `POST /v1/preflight` | `voiceink preflight` | `run_preflight` | `reload_config` | 否 | L1 |
| 任务 | `POST /v1/tasks` | `voiceink transcribe <paths...>` | `transcribe` | `paths[]`、`model_id?`、`hotwords?`、`auto_start?`、`wait_seconds?`、`idempotency_key?`、`dedupe?` | 否 | L2 |
| 任务 | `GET /v1/tasks` | `voiceink tasks list` | `list_tasks` | `archived?`、`state?`、`query?`、`limit?`、`offset?` | **是** | L1 |
| 任务 | `GET /v1/tasks/:id` | `voiceink tasks get <id>` | `get_task` | `task_id`（不含波形大数组与全文分段） | **是** | L1 |
| 任务 | `GET /v1/tasks/:id/wait` | `voiceink tasks wait <id>` | `wait_task` | `timeout_seconds`（默认 60，上限 300）、`until_states?` | 否 | L1 |
| 任务 | `GET /v1/events` | `voiceink events` | — | SSE 实时流，支持 `?task_id=`、`?types=` 过滤 | 否 | L1 |
| 任务 | `POST /v1/tasks/:id/control` | `voiceink tasks <pause\|resume\|cancel\|rerun>` | `control_task` | `action`、`strategy?`（`restart\|continue\|switch_back`）、`hotwords?`、`use_current_model?` | 否 | L2 |
| 任务 | `DELETE /v1/tasks/:id` | `voiceink tasks delete <id>` | `delete_task` | `task_id`、`delete_cache?` | 否 | **L3** |
| 文稿 | `GET /v1/tasks/:id/transcript` | `voiceink transcript <id>` | `get_transcript` | `format`（`plain\|srt\|segments`）、`apply_filter`、`offset_chars?`、`limit_chars?`（默认 8000）、`start_segment?`、`end_segment?`、`output_mode`（`inline\|file`） | **是** | L1 |
| 文稿 | `GET /v1/search` | `voiceink search <query>` | `search_history` | `query`、`archived?`、`limit?`、`snippet_chars?` | **是** | L1 |
| 文稿 | `POST /v1/tasks/:id/export` | `voiceink export <id>` | `export_transcript` | `format`、`output_path?`、`apply_filter`、`overwrite?`（默认 `false`） | **是**（纯读库写新文件） | L2（覆盖需 L3） |
| 模型 | `POST /v1/models/switch` | `voiceink model switch <id>` | `switch_model` | `model_id`、`force_pause?`、`pause_download?`、`auto_load?` | 否 | L2 |
| 模型 | `POST /v1/models/release` | `voiceink model release` | `release_vram` | 无 | 否 | L2 |
| 模型 | `POST /v1/models/download` | `voiceink model download` | `download_model` | `model_ids[]`、`target_dir?` | 否 | L2 |
| 规则 | `PATCH /v1/rules` | `voiceink rules set` | `update_rules` | `global_hotwords?`、`filler_on?`、`filler_tiers?`、`filler_words?`、`filler_rules?`、`task_id?`、`task_hotwords?` | 否 | L2 |

### 5.3 统一响应包络

成功响应：
```json
{
  "ok": true,
  "data": { "taskId": "tsk_...", "state": "wait" },
  "warnings": [
    {
      "code": "HOTWORDS_IGNORED_BY_MODEL",
      "message": "当前模型 SenseVoiceSmall 不支持热词，已忽略本次热词参数"
    }
  ],
  "meta": {
    "apiVersion": "1",
    "mode": "headless",
    "requestId": "req_01J..."
  }
}
```

错误响应：
```json
{
  "ok": false,
  "error": {
    "code": "MODEL_SWITCH_BLOCKED_BY_ACTIVE_ASR",
    "message": "当前有任务正在识别中，无法直接切换模型",
    "retryable": false,
    "details": { "activeTaskId": "tsk_123", "doneSegments": 49, "totalSegments": 120 },
    "suggestedAction": "先等待任务完成，或在确认中断风险后携带 force_pause=true 重新调用"
  },
  "meta": { "apiVersion": "1", "requestId": "req_01J..." }
}
```

### 5.4 核心错误码字典

| 错误码 | HTTP | 可重试 | 语义与处理指引 |
| :--- | :---: | :---: | :--- |
| `AI_CONTROL_DISABLED` | 403 | 否 | 设置中未开启 AI 控制接口 |
| `APP_NOT_RUNNING` | 503 | 否 | 应用未运行且未开启允许后台静默拉起 |
| `UNAUTHORIZED` | 401 | 否 | Bearer Token 缺失或已吊销，重新读取 `runtime.json` |
| `PERMISSION_DENIED` | 403 | 否 | 操作需要 L3 破坏性权限，默认拒绝 |
| `INVALID_HOST_HEADER` | 403 | 否 | 拒绝非 `127.0.0.1` / `localhost` 的请求，防 DNS Rebinding |
| `ENV_NOT_READY` | 412 | 否 | Python / FFmpeg / CUDA 环境体检未通过，附带诊断项 |
| `MODEL_NOT_DOWNLOADED` | 412 | 否 | 目标模型权重缺失，返回待下载模型 ID 与建议调用 `download_model` |
| `MODEL_SWITCH_BLOCKED_BY_ACTIVE_ASR` | 409 | 否 | `asr` 阶段切模型未传 `force_pause=true` |
| `MODEL_MISMATCH_ON_RESUME` | 409 | 否 | 断点恢复任务与当前模型不一致，必须显式传入 `strategy` |
| `MODEL_DOWNLOAD_IN_PROGRESS` | 409 | 否 | 正在下载模型，切往已下载模型需显式传入 `pause_download=true` |
| `RELATIVE_PATH_NOT_ALLOWED` | 400 | 否 | 传入了相对路径，要求绝对路径 |
| `SOURCE_FILE_NOT_FOUND` | 404 | 否 | 音视频文件不存在或无读取权限 |
| `SOURCE_FILE_LOCKED` | 423 | 是 | 文件正在被其他程序写入或锁定，稍后重试 |
| `TOO_MANY_FILES_IN_DIRECTORY` | 400 | 否 | 单次文件夹扫描超过上限（默认 100 个文件） |
| `OUTPUT_FILE_EXISTS` | 409 | 否 | 导出目标已存在且未传 `overwrite=true` |
| `INVALID_REGEX` | 400 | 否 | 自定义过滤替换规则存在非法正则表达式或 ReDoS 风险 |
| `QUEUE_CAPACITY_REACHED` | 429 | 是 | 队列待处理任务已达上限（默认 500 条） |
| `CUDA_OOM` | 500 | 否 | 显存不足，建议改用 `eco` 档位或切换至 `sensevoice-small` |
| `WORKER_EXITED` | 500 | 是 | 推理子进程异常退出，详情附带 `worker.log` 尾部摘要 |
| `SERVICE_SHUTTING_DOWN` | 503 | 是 | 宿主正在退出，中断长轮询/SSE |
| `API_VERSION_MISMATCH` | 426 | 否 | CLI/MCP 与宿主主协议版本不兼容 |

---

## 6. 全维度边界情况与防护矩阵

以下覆盖 10 大维度、34 项实际落地中最容易踩坑的边界条件。

### 6.1 进程启动、单实例与硬件生命周期

| 编号 | 边界场景 | 风险后果 | 防护策略 |
| :---: | :--- | :--- | :--- |
| B01 | 3 个 Agent 并发调用 `transcribe` 且应用未启动 | 并发冷启动惊群，拉起 3 个 `voiceink.exe` 争抢端口与显存 | 使用命名互斥体 `Local\VoiceInk_Headless_Launch_Mutex` 串行化启动，加锁后二次检查 `/v1/health` |
| B02 | 进程被强杀或断电，残留旧 `runtime.json` | 客户端误连死端口或误判 PID 存活 | 健康检查三重校验：PID 存活 + 映像名校验 `voiceink.exe` + `/v1/health` 返回的 `instanceId` 匹配 |
| B03 | 用户配置固定端口被其他软件占用 | HTTP 服务启动失败 | 默认 `port = 0` 由系统动态分配；若用户设了固定端口被占用，自动回退动态端口并在 `runtime.json` 与 UI 状态栏记录真实端口与警告 |
| B04 | 无头后台运行期间用户双击桌面图标 | 另起第二个进程或无反应 | `tauri-plugin-single-instance` 捕获二启信号 → 现有实例懒创建 `main` 窗口 → `mode="gui"`, `ephemeral=false` |
| B05 | 电脑睡眠/休眠唤醒后 CUDA 上下文失效 | 下一次 AI 转写报错或 Worker 卡死 | `worker` 心跳/推理失败捕获 CUDA 上下文错误后，自动清理 `CachedPreflight` 并重建 Worker 重试 1 次 |
| B06 | NSIS 安装新版本覆盖升级时存在无头进程 | 安装包报错文件被占用无法覆盖 | 安装脚本与 `voiceink-cli` 提供退出指令；`tauri.conf.json` 已开启单实例锁，NSIS 升级前可向 `runtime.json` 发送优雅关闭或提示退出后台实例 |

### 6.2 人机并发与状态机冲突

| 编号 | 边界场景 | 风险后果 | 防护策略 |
| :---: | :--- | :--- | :--- |
| B07 | 任务在 `asr` 阶段时 AI 调用 `switch_model` | 静默中断用户正在跑的识别任务，或卡死等待弹窗 | 默认拒绝并返回 `MODEL_SWITCH_BLOCKED_BY_ACTIVE_ASR`；仅显式传 `force_pause=true` 时才安全暂停、落盘已完成段落并切换 |
| B08 | 任务在 `audio` / `vad` 阶段时 AI 调用 `switch_model` | 打断 FFmpeg 抽音或 VAD 切片 | 复用现有 `v0.2.0` 延迟切换机制：不中断当前抽音/切片，记录目标模型并在进入 `asr` 前平滑切换 |
| B09 | 恢复已暂停任务时当前模型与 `task.model_id` 不同 | 无头模式下弹不出 3 选 1 模态框导致永久挂起 | 返回 `MODEL_MISMATCH_ON_RESUME`，要求显式传 `strategy`: `restart` / `continue` / `switch_back`；UI 侧仍保持 3 选 1 弹窗 |
| B10 | 下载模型期间 AI 调用 `switch_model` 或 `transcribe` | 误断下载或报错信息模糊 | 切往已下载模型且未传 `pause_download=true` 时返回 `MODEL_DOWNLOAD_IN_PROGRESS`；传 `true` 后可断点续传暂停下载 |
| B11 | 用户在桌面端双击编辑某段文字时，AI 读取或重跑该任务 | 覆盖用户人工校对内容 | `rerun` / `rerun_with_current_model` 始终**创建新子任务（`parent_task_id`）**，永不覆盖原任务已编辑文本；`get_transcript` 返回每段 `is_edited` 标志与 `updated_at` |
| B12 | 多 Agent 或 UI+AI 同时批量提交任务 | GPU 并发推理 OOM | 所有任务统一进入同一个 SQLite 串行队列，调度器全局单 Worker 串行执行 `asr`；并发提交超过上限返回 `QUEUE_CAPACITY_REACHED` |
| B13 | `transcribe` 显式传了 `model_id` 但与当前加载模型不同 | 隐式强制切模型打断其他任务 | 若队列空闲可直接切换；若队列有活跃任务则返回 `MODEL_SWITCH_BLOCKED_BY_ACTIVE_ASR` 或在参数支持下排队（MVP 阶段建议拒绝并提示，避免状态机复杂化） |

### 6.3 关窗、托盘常驻与无头自动退出交织

| 编号 | 边界场景 | 风险后果 | 防护策略 |
| :---: | :--- | :--- | :--- |
| B14 | AI 正在无头模式下后台跑任务，用户突然点击了 GUI 的关闭按钮（退出模式） | 直接杀进程导致 AI 任务中断 | 复用现有 `request-quit-confirm` 机制：有活跃 AI 任务时提示「仍有队列任务正在执行」；用户确认强制退出时先发送 `SERVICE_SHUTTING_DOWN` 给所有 SSE/长轮询 |
| B15 | 用户配置了 `closeBehavior = "tray"`（关窗最小化到托盘） | 无头闲置计时器误把用户的常驻软件退出 | 仅 `ephemeral == true`（由 Agent 自动拉起且用户从未打开 GUI 窗口）的实例启用无头自动退出；一旦用户打开过窗口即转为 `ephemeral = false` |
| B16 | 用户配置了「永不自动释放显存」（`idleUnloadMinutes = null`），但本次是无头临时拉起 | AI 跑完后无头进程永久霸占 4 GB+ 显存 | 无头临时实例（`ephemeral == true`）在队列清空且达到 `headlessIdleExitMinutes` 后，**无视“永不释放显存”设置**，强制卸载 Worker 归零显存后退出 |
| B17 | 正在有 `wait_task` 或 SSE 订阅时，无头实例到达闲置时间 | 长轮询连接被突然断掉 | 活跃的 `wait_task` / SSE 客户端计入“活跃引用”，延缓自动退出；若收到手动退出或关机信号，先推送 `503 SERVICE_SHUTTING_DOWN` |

### 6.4 长任务超时、中断与幂等性

| 编号 | 边界场景 | 风险后果 | 防护策略 |
| :---: | :--- | :--- | :--- |
| B18 | 2 小时视频转写耗时数分钟，超过 AI 工具默认 30–120 秒超时 | Tool 调用失败，Agent 以为没提交成功 | `transcribe` 默认**异步立即返回 `task_id`**；可选 `wait_seconds`（上限 120 秒）供短音频一次拿结果，长视频返回 `still_running: true` + `progress` |
| B19 | Agent 因网络抖动或超时重复调用 `transcribe` 传同一视频 | 200 MB 大视频被重复入队转写多次 | 支持 `idempotency_key`（基于 SQLite 唯一索引幂等返回原任务）；默认 `dedupe: "reuse_active"`（若同一规范化路径已有未完成任务则直接复用返回，避免重复消耗 GPU） |
| B20 | 任务还在 `asr` 进行中时 AI 调用 `get_transcript` | Agent 误把半成品当成完整文稿拿去总结 | 响应中显式携带 `isComplete: false`、`doneSegments`、`totalSegments`、`state` 与警告字段 |
| B21 | 系统重启后残留中断的任务状态（`audio` / `vad` / `asr`） | 队列卡死在假运行状态 | 启动恢复沿用现有逻辑：将未完成运行态归位为 `paused` 或 `error`，并保留已落盘缓存可供断点续跑 |

### 6.5 超长文稿与上下文窗口爆炸

| 编号 | 边界场景 | 风险后果 | 防护策略 |
| :---: | :--- | :--- | :--- |
| B22 | 2 小时课程转写约 2–3 万字，一次性返回给 AI | 直接撑爆上下文窗口或触发截断 | `list_tasks` / `get_task` **绝不返回 `waveform` 大数组与 `segments` 明细**；`get_transcript` 默认 `limit_chars = 8000` 并返回 `nextOffsetChars`、`hasMore` 游标 |
| B23 | Agent 需要全文分析或做跨文件笔记处理 | 分多次 RPC 拉取效率低 | `get_transcript` 支持 `output_mode: "file"`，直接将过滤/格式化后的 `.txt/.srt/.md` 写入缓存导出路径并返回文件路径，由 Agent 本地分块读取 |

### 6.6 Windows 文件系统、路径与终端编码

| 编号 | 边界场景 | 风险后果 | 防护策略 |
| :---: | :--- | :--- | :--- |
| B24 | AI 传入相对路径（如 `./demo.mp4`） | CLI 工作目录与后台宿主工作目录不一致导致找不到文件 | API 层统一拒绝相对路径并返回 `RELATIVE_PATH_NOT_ALLOWED`；CLI 层在发请求前自动用自身 `cwd` 解析为规范化绝对路径 |
| B25 | 路径含中文、空格、`/` 与 `\` 混用、超长路径（>260 字符）或 UNC 网络路径 | 去重失效、FFmpeg 或 Python 读取失败 | 统一通过 Rust 规范化路径（`\\?\` 前缀仅在必要时兼容传递给支持的 API；去重对比统一按 Windows 大小写不敏感标准化） |
| B26 | AI 一次性传入根目录或超大文件夹 | 扫描数万个文件拖死进程与磁盘 | 复用 `expand_media_paths` 并增加单次上限（默认 100 个文件），超限返回 `TOO_MANY_FILES_IN_DIRECTORY` 并建议拆分或传 `max_files` |
| B27 | 传入正在录制/下载中的视频文件（被占用或持续增长） | FFmpeg 抽音失败或转写半截视频 | 入队前检测共享读锁与文件大小；失败返回 `SOURCE_FILE_LOCKED` 并标记 `retryable: true` |
| B28 | 导出文件与现有文稿同名 | 默默覆盖用户手工整理的文件 | 默认 `overwrite = false`，冲突返回 `OUTPUT_FILE_EXISTS`；覆盖需 L3 权限并显式传 `overwrite = true` |
| B29 | Windows PowerShell 5.1 默认 GBK 编码与 ANSI 转义符 | CLI 输出中文乱码或 JSON 解析失败 | CLI 提供 `--json` 机器模式（强制纯 UTF-8 写入 stdout、无颜色、无进度条）；非 TTY 环境自动禁用 ANSI 控制码 |

### 6.7 SQLite 并发读写与全文检索边界

| 编号 | 边界场景 | 风险后果 | 防护策略 |
| :---: | :--- | :--- | :--- |
| B30 | 离线 CLI 只读查询的同时，桌面端刚启动开始大量写入 | `SQLITE_BUSY` 报错 | 主库与离线只读连接均设置 `PRAGMA busy_timeout = 5000;`；离线连接强制 `SQLITE_OPEN_READ_ONLY` + `PRAGMA query_only = ON;` |
| B31 | 试图在离线 CLI 中直接写 `history.db` 改任务/规则 | 破坏 FTS5 同步、状态机与内存缓存 | **严禁任何离线直写 DB 行为**；一切写操作必须经过正在运行的 VoiceInk 宿主 `core_service` |
| B32 | SQLite FTS5 `unicode61` 对中文无空格短词匹配不准确 | AI 搜索“冷暖关系”或“色质”漏搜 | `search_history` 优先查询 `segments_fts`；命中为 0 且含 CJK 字符时自动降级为 `LIKE %query%` 扫描并返回带前后文偏移的高亮摘要 |

### 6.8 环境缺失、模型差异与硬件异常

| 编号 | 边界场景 | 风险后果 | 防护策略 |
| :---: | :--- | :--- | :--- |
| B33 | 新机器未装 Python/FFmpeg 或模型未下载 | AI 调用 `transcribe` 无头失败且不知如何恢复 | 分别返回 `ENV_NOT_READY` 或 `MODEL_NOT_DOWNLOADED`，详情包含缺失项与 `suggestedAction`；也可返回脱敏后的 Agent 修复指引 |
| B34 | 当前模型为 `SenseVoiceSmall` 但 AI 传入了 `hotwords` | 参数被静默忽略导致 AI 误判已生效 | 仍正常执行转写，但在响应 `warnings` 中明确附带 `HOTWORDS_IGNORED_BY_MODEL` |
| B35 | 传入的自定义过滤替换规则含非法正则或灾难性回溯正则 | 过滤崩溃或主线程卡死 | `PATCH /v1/rules` 写入前用 `regex::RegexBuilder::new(...).size_limit(...)` 预编译校验，非法则返回 `INVALID_REGEX` 并拒绝落盘 |

### 6.9 安全、隐私与协议演进

| 编号 | 边界场景 | 风险后果 | 防护策略 |
| :---: | :--- | :--- | :--- |
| B36 | 浏览器中打开的恶意网页尝试访问 `http://127.0.0.1:<port>`（CSRF / DNS Rebinding） | 恶意网页触发本地转写或偷读历史文稿 | 1. 默认不返回宽泛 CORS 头（拒绝跨域预检）；2. 校验 `Host` 头仅允许 `127.0.0.1:<port>` / `localhost:<port>`；3. 所有非 `/v1/health` 路由强制校验 CSPRNG 随机 Bearer Token |
| B37 | AI 误操作清空用户所有历史或篡改系统路径 | 不可逆数据丢失 | 删除、清空、覆盖、改系统路径均归入 L3 破坏性权限，**默认关闭**；每次敏感写操作记录精简审计日志 `ai-control.log`（不含文稿正文，避免日志泄密） |
| B38 | CLI/MCP 版本与桌面端版本不一致 | 字段解析失败或未知枚举 | 所有 HTTP 路由以 `/v1/` 前缀版本化；`health` 暴露 `apiVersion`，主版本不匹配时立即返回 `API_VERSION_MISMATCH` |

---

## 7. 配置模型与界面设置草案

### 7.1 `config.json` 扩展字段（向后兼容旧版）

```json
{
  "aiControl": {
    "enabled": false,
    "allowHeadlessLaunch": true,
    "headlessIdleExitMinutes": 15,
    "headlessShowTray": true,
    "allowDestructive": false,
    "fixedPort": null,
    "maxFilesPerDir": 100
  }
}
```

### 7.2 设置抽屉交互草案（无括号精简文案）

在设置抽屉新增「**AI 控制接口**」分组：

- **启用 AI 控制接口**（开关，默认关）：允许本地 CLI 或 MCP 客户端读取历史并提交转写
- **当前服务状态**：显示 `未启用` / `运行中 · 端口 51842` / `后台模式运行中`
- **允许后台静默启动**（开关，默认开）：未打开软件时，由 Agent 按需启动无窗口后台服务
- **后台闲置自动退出**：分段选项 `5 分钟` / `15 分钟` / `30 分钟`
- **后台模式显示托盘图标**（开关，默认开）：方便随时查看任务或手动退出
- **允许删除与覆盖操作**（开关，默认关）：开启后 AI 可删除历史记录或覆盖已有导出文件
- **操作按钮**：
  - `复制 MCP 配置`
  - `复制 CLI 指引`
  - `重置访问密钥`（立刻吊销旧 Token，重新生成并原子更新 `runtime.json`）

> 备注：上述所有用户可见文案均遵循去括号规范，不含任何 `（）` 或 `()` 解释文字。

---

## 8. 分阶段实施路线

### 阶段 1：核心底座与无头单实例（Rust 宿主）
- 拆分 `core_service.rs` 与 `event_sink.rs`，消除业务逻辑重复。
- 接入 `tauri-plugin-single-instance`，改为按启动参数懒创建 `main` 窗口，支持 `--headless` 与双击图标无缝升级。
- 在 `db.rs` 补齐 `busy_timeout`、`idempotency_key`、`origin` 与中文检索 `LIKE` 降级。
- 新增 `api_server.rs`（`axum`）、`runtime.json` 原子管理、`ai-control.log` 审计日志与设置页「AI 控制接口」开关。
- **验收标准**：无头启动不弹出 WebView2 窗口且内存 `< 30 MB`；`curl` 调通 `/v1/status`、`/v1/tasks`、`/v1/tasks/:id/transcript`、`/v1/search`；双击桌面图标后无缝弹出界面并实时看到正在跑的进度。

### 阶段 2：`voiceink-cli` 与 `SKILL.md`
- 编写轻量 Rust 二进制 `voiceink-cli.exe`（可作为同仓库 Cargo workspace member 编译），内置离线只读 SQLite 模块与命名互斥体冷启动逻辑。
- 支持 `--json` 纯 UTF-8 输出、相对路径自动转绝对路径与 `events` SSE 流。
- 随包提供一份精简的 `SKILL.md`，让终端类 Agent 开箱即用。
- **验收标准**：软件未打开时执行 `voiceink search` 毫秒级返回结果且不拉起进程；执行 `voiceink transcribe` 自动拉起无头实例、转写完返回文稿路径并在闲置后自动退出且显存归零。

### 阶段 3：`voiceink-mcp`（stdio 代理）
- 编写极薄的 `voiceink-mcp.exe`（复用阶段 2 的服务发现与离线只读库），注册表 12 个 Tool 与 `/v1/*` 一一对应。
- 在设置页打通「复制 MCP 配置」一键生成客户端 JSON。
- **验收标准**：任意 MCP 客户端无需额外配置即可查询历史、提交视频转写、等待完成并回写热词与过滤规则。

---

## 9. 待确认的关键决策

在进入代码实施前，请确认以下 4 项默认策略：

1. **未打开软件时，是否允许 Agent 自动静默拉起后台服务？**  
   - 推荐默认：**允许**（仅当用户主动开启「AI 控制接口」后才生效；若希望更保守，可默认关闭，仅支持只读离线查询）。
2. **后台无头模式闲置多久后自动释放显存并退出？**  
   - 推荐默认：**15 分钟**（兼顾连续批量调用免重复加载模型与显存及时归零）。
3. **无头模式运行时，是否显示系统托盘图标？**  
   - 推荐默认：**显示**（便于随时感知后台在跑任务，也可右键手动显示主窗口或退出）。
4. **交付优先级**：  
   - 推荐先完成 **阶段 1 + 阶段 2**（本地 API + 无头单实例 + CLI/Skill），稳定后再补 **阶段 3**（MCP 代理），还是希望一次性把 MCP 也同步做出来？

