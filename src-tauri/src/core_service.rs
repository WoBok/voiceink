use crate::config::{parse_hotwords, AppConfig};
use crate::db::{now_ms, Database, SearchHit, SegmentRecord, TaskRecord};
use crate::export::{format_paragraphs, render_content, resolve_non_conflicting_path, write_export_file};
use crate::filler::{validate_hot_rules, FillerOptions};
use crate::media::{expand_media_paths, probe_media};
use crate::models::{get_model_spec, normalize_model_id};
use crate::paths::{ai_audit_log_path, ai_exports_dir, cache_dir, runtime_path};
use crate::preflight::{resolve_ffmpeg, run_preflight, PreflightReport};
use crate::scheduler::{check_models_ready, make_task_id, trigger_queue_runner, AppState};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};

pub const API_VERSION: &str = "1";
pub const MAX_QUEUE_CAPACITY: usize = 500;
pub const DEFAULT_TRANSCRIPT_LIMIT_CHARS: usize = 8000;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiWarning {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiError {
    #[serde(skip_serializing)]
    pub status: u16,
    pub code: &'static str,
    pub message: String,
    pub retryable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggested_action: Option<String>,
}

impl ApiError {
    pub fn new(status: u16, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
            retryable: false,
            details: None,
            suggested_action: None,
        }
    }

    pub fn with_retryable(mut self, retryable: bool) -> Self {
        self.retryable = retryable;
        self
    }

    pub fn with_details(mut self, details: Value) -> Self {
        self.details = Some(details);
        self
    }

    pub fn with_action(mut self, action: impl Into<String>) -> Self {
        self.suggested_action = Some(action.into());
        self
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskSummary {
    pub id: String,
    pub parent_task_id: Option<String>,
    pub file_name: String,
    pub source_path: String,
    pub source_dir: String,
    pub file_size_bytes: i64,
    pub duration_ms: i64,
    pub state: String,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub total_segments: i64,
    pub done_segments: i64,
    pub elapsed_ms: i64,
    pub model_id: String,
    pub hotwords: Option<Vec<String>>,
    pub saved_paths: Vec<String>,
    pub is_archived: bool,
    pub created_at: i64,
    pub updated_at: i64,
    pub char_count: i64,
    pub origin: String,
}

impl From<&TaskRecord> for TaskSummary {
    fn from(t: &TaskRecord) -> Self {
        Self {
            id: t.id.clone(),
            parent_task_id: t.parent_task_id.clone(),
            file_name: t.file_name.clone(),
            source_path: t.source_path.clone(),
            source_dir: t.source_dir.clone(),
            file_size_bytes: t.file_size_bytes,
            duration_ms: t.duration_ms,
            state: t.state.clone(),
            error_code: t.error_code.clone(),
            error_message: t.error_message.clone(),
            total_segments: t.total_segments,
            done_segments: t.done_segments,
            elapsed_ms: t.elapsed_ms,
            model_id: t.model_id.clone(),
            hotwords: t.hotwords.clone(),
            saved_paths: t.saved_paths.clone(),
            is_archived: t.is_archived,
            created_at: t.created_at,
            updated_at: t.updated_at,
            char_count: t.char_count,
            origin: t.origin.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiControlStatus {
    pub enabled: bool,
    pub running: bool,
    pub mode: String,
    pub ephemeral: bool,
    pub port: u16,
    pub host: String,
    pub runtime_path: String,
    pub allow_destructive: bool,
    pub warning: Option<String>,
    pub cli_path: Option<String>,
    pub mcp_path: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptPayload {
    pub task_id: String,
    pub file_name: String,
    pub state: String,
    pub is_complete: bool,
    pub total_segments: i64,
    pub done_segments: i64,
    pub format: String,
    pub apply_filter: bool,
    pub output_mode: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub segments: Option<Vec<Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_path: Option<String>,
    pub total_chars: usize,
    pub offset_chars: usize,
    pub limit_chars: usize,
    pub has_more: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_offset_chars: Option<usize>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnqueueRequest {
    pub paths: Vec<String>,
    pub model_id: Option<String>,
    pub hotwords: Option<Vec<String>>,
    pub auto_start: Option<bool>,
    pub idempotency_key: Option<String>,
    pub dedupe: Option<String>,
    pub max_files: Option<usize>,
    pub origin: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct FillerTiersPatch {
    pub modal: Option<bool>,
    pub stutter: Option<bool>,
    pub phrase: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RulesPatch {
    pub global_hotwords: Option<String>,
    pub add_global_hotwords: Option<Vec<String>>,
    pub remove_global_hotwords: Option<Vec<String>>,
    pub filler_on: Option<bool>,
    pub filler_tiers: Option<FillerTiersPatch>,
    pub filler_words: Option<String>,
    pub add_filler_words: Option<Vec<String>>,
    pub remove_filler_words: Option<Vec<String>>,
    pub filler_rules: Option<String>,
    pub add_filler_rules: Option<Vec<String>>,
    pub remove_filler_rules: Option<Vec<String>>,
    pub task_id: Option<String>,
    pub task_hotwords: Option<Vec<String>>,
    pub add_task_hotwords: Option<Vec<String>>,
    pub remove_task_hotwords: Option<Vec<String>>,
}

fn deserialize_double_option<'de, D>(de: D) -> Result<Option<Option<u32>>, D::Error>
where
    D: Deserializer<'de>,
{
    Option::<u32>::deserialize(de).map(Some)
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ConfigPatch {
    pub load_policy: Option<String>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub idle_unload_minutes: Option<Option<u32>>,
    pub batch_profile: Option<String>,
    pub auto_save: Option<bool>,
    pub auto_save_formats: Option<Vec<String>>,
    pub save_mode: Option<String>,
    pub output_dir: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SegmentTextUpdate {
    pub idx: i64,
    pub text: String,
}

pub fn generate_token() -> String {
    let mut bytes = [0u8; 32];
    if getrandom::getrandom(&mut bytes).is_err() {
        let u1 = uuid::Uuid::new_v4();
        let u2 = uuid::Uuid::new_v4();
        bytes[..16].copy_from_slice(u1.as_bytes());
        bytes[16..].copy_from_slice(u2.as_bytes());
    }
    let mut hex = String::with_capacity(64);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{:02x}", b);
    }
    hex
}

pub fn write_audit_log(action: &str, detail: &str) {
    let path = ai_audit_log_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        use std::io::Write;
        let ts = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
        let _ = writeln!(f, "[{}] {} {}", ts, action, detail);
    }
}

pub fn companion_exe_path(name: &str) -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let candidate = dir.join(name);
    if candidate.is_file() {
        return Some(candidate.to_string_lossy().to_string());
    }
    let fallback = dir.join("resources").join(name);
    if fallback.is_file() {
        return Some(fallback.to_string_lossy().to_string());
    }
    None
}

pub async fn get_ai_control_status_snapshot(app: &AppHandle) -> AiControlStatus {
    let state = app.state::<AppState>();
    let cfg = state.config.lock().await.get();
    let rt = state.runtime_info.lock().await.clone();
    AiControlStatus {
        enabled: cfg.ai_control.enabled,
        running: rt.running,
        mode: rt.mode,
        ephemeral: rt.ephemeral,
        port: rt.port,
        host: "127.0.0.1".to_string(),
        runtime_path: runtime_path().to_string_lossy().to_string(),
        allow_destructive: cfg.ai_control.allow_destructive,
        warning: rt.warning,
        cli_path: companion_exe_path("voiceink-cli.exe"),
        mcp_path: companion_exe_path("voiceink-mcp.exe"),
    }
}

pub fn ensure_main_window(app: &AppHandle) -> Result<(), String> {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    } else {
        let mut builder = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
            .title("声印 · VoiceInk")
            .inner_size(1280.0, 820.0)
            .min_inner_size(960.0, 640.0)
            .decorations(false)
            .resizable(true)
            .center()
            .drag_and_drop(true);
        if let Some(icon) = app.default_window_icon() {
            builder = builder
                .icon(icon.clone())
                .map_err(|e| format!("设置窗口图标失败: {}", e))?;
        }
        builder.build().map_err(|e| format!("创建主窗口失败: {}", e))?;
    }

    let app_clone = app.clone();
    tauri::async_runtime::spawn(async move {
        let st = app_clone.state::<AppState>();
        let mut rt = st.runtime_info.lock().await;
        if rt.mode != "gui" || rt.ephemeral {
            rt.mode = "gui".to_string();
            rt.ephemeral = false;
            let info = rt.clone();
            let perms = st.config.lock().await.get().ai_control.allow_destructive;
            drop(rt);
            if info.running {
                let _ = crate::api_server::write_runtime_file(&info, perms);
            }
        }
    });
    Ok(())
}

pub async fn graceful_shutdown(app: &AppHandle, reason: &str) {
    let state = app.state::<AppState>();
    {
        let mut sd = state.shutting_down.lock().await;
        if *sd {
            return;
        }
        *sd = true;
    }

    state.events.publish_raw(
        "service-shutting-down",
        json!({ "reason": reason, "code": "SERVICE_SHUTTING_DOWN" }),
    );
    crate::api_server::stop_api_server(app).await;
    state.shutdown_worker(app, reason).await;
    app.exit(0);
}

pub fn remove_orphan_cache_dirs(dirs: Vec<String>) {
    let root = cache_dir();
    for dir in dirs {
        let p = PathBuf::from(&dir);
        if p.starts_with(&root) && p != root {
            let _ = std::fs::remove_dir_all(p);
        }
    }
}

pub fn check_file_readable(path: &Path) -> Result<(), ApiError> {
    if !path.exists() {
        return Err(ApiError::new(404, "SOURCE_FILE_NOT_FOUND", format!("文件不存在: {}", path.to_string_lossy())));
    }
    if path.is_file() {
        std::fs::File::open(path).map_err(|e| {
            let code = if e.raw_os_error() == Some(32) || e.raw_os_error() == Some(33) {
                "SOURCE_FILE_LOCKED"
            } else {
                "SOURCE_FILE_NOT_FOUND"
            };
            let status = if code == "SOURCE_FILE_LOCKED" { 423 } else { 404 };
            ApiError::new(status, code, format!("无法读取文件: {}", e))
                .with_retryable(code == "SOURCE_FILE_LOCKED")
        })?;
    }
    Ok(())
}

pub fn normalize_absolute_paths(paths: &[String]) -> Result<Vec<PathBuf>, ApiError> {
    let mut out = Vec::new();
    for raw in paths {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let p = PathBuf::from(trimmed);
        if !p.is_absolute() {
            return Err(ApiError::new(
                400,
                "RELATIVE_PATH_NOT_ALLOWED",
                format!("仅支持绝对路径: {}", trimmed),
            )
            .with_action("请改传完整的 Windows 绝对路径，或使用 voiceink-cli 自动解析当前目录"));
        }
        out.push(p);
    }
    Ok(out)
}

pub async fn enqueue_tasks_core(
    app: &AppHandle,
    req: EnqueueRequest,
) -> Result<(Vec<TaskRecord>, Vec<ApiWarning>, bool), ApiError> {
    let state = app.state::<AppState>();
    let origin = req.origin.clone().unwrap_or_else(|| "ui".to_string());
    let mut warnings = Vec::new();

    let cfg = {
        let mut cm = state.config.lock().await;
        cm.reload_if_changed(false).config
    };

    // Idempotency shortcut for AI requests
    if let Some(ref key) = req.idempotency_key {
        if !key.trim().is_empty() {
            let db = state.db.lock().await;
            if let Ok(Some(existing)) = db.find_task_by_idempotency_key(key) {
                return Ok((vec![existing], warnings, true));
            }
        }
    }

    let abs_paths = if origin == "ai" {
        normalize_absolute_paths(&req.paths)?
    } else {
        req.paths
            .iter()
            .map(|s| PathBuf::from(s.trim()))
            .filter(|p| !p.as_os_str().is_empty())
            .collect()
    };
    if abs_paths.is_empty() {
        return Err(ApiError::new(400, "SOURCE_FILE_NOT_FOUND", "未提供有效的音视频路径"));
    }
    for p in &abs_paths {
        check_file_readable(p)?;
    }

    let path_strings: Vec<String> = abs_paths.iter().map(|p| p.to_string_lossy().to_string()).collect();
    let media_files = expand_media_paths(&path_strings);
    if media_files.is_empty() {
        return Err(ApiError::new(400, "SOURCE_FILE_NOT_FOUND", "未找到支持的音视频文件"));
    }

    let max_files = req
        .max_files
        .unwrap_or(cfg.ai_control.max_files_per_dir)
        .clamp(1, 5000);
    if origin == "ai" && media_files.len() > max_files {
        return Err(ApiError::new(
            400,
            "TOO_MANY_FILES_IN_DIRECTORY",
            format!("单次扫描文件数 {} 超过上限 {}", media_files.len(), max_files),
        )
        .with_action("请拆分目录批次或提高 maxFiles 参数"));
    }

    let target_model = req
        .model_id
        .as_deref()
        .map(normalize_model_id)
        .unwrap_or_else(|| normalize_model_id(&cfg.model_id));
    let active_model = normalize_model_id(&cfg.model_id);
    if req.model_id.is_some() && target_model != active_model {
        let busy = *state.queue_busy.lock().await;
        if busy {
            return Err(ApiError::new(
                409,
                "MODEL_SWITCH_BLOCKED_BY_ACTIVE_ASR",
                format!("当前模型为 {} 且队列正在执行，无法隐式切换至 {}", active_model, target_model),
            )
            .with_action("请先等待队列完成，或调用 switch_model 切换模型"));
        }
        if !cfg.models_dir.is_empty() && !check_models_ready(&cfg.models_dir, &target_model) {
            return Err(ApiError::new(
                412,
                "MODEL_NOT_DOWNLOADED",
                format!("目标模型 {} 尚未下载", get_model_spec(&target_model).name),
            )
            .with_action("请先调用 download_model 下载模型权重"));
        }
        state
            .switch_model(app, target_model.clone(), false, false)
            .await
            .map_err(|e| ApiError::new(409, "MODEL_SWITCH_BLOCKED_BY_ACTIVE_ASR", e))?;
    }

    let spec = get_model_spec(&target_model);
    let cleaned_hotwords: Option<Vec<String>> = req.hotwords.map(|list| {
        let mut out = Vec::new();
        for w in list {
            let t = w.trim().to_string();
            if !t.is_empty() && !out.contains(&t) {
                out.push(t);
            }
        }
        out
    });
    if let Some(ref hw) = cleaned_hotwords {
        if !hw.is_empty() && !spec.supports_hotwords {
            warnings.push(ApiWarning {
                code: "HOTWORDS_IGNORED_BY_MODEL".to_string(),
                message: format!("当前模型 {} 不支持热词，已忽略本次热词参数", spec.name),
            });
        }
    }

    // Check queue capacity
    {
        let db = state.db.lock().await;
        let q_count = db.count_queue_tasks().unwrap_or(0);
        if origin == "ai" && q_count + media_files.len() > MAX_QUEUE_CAPACITY {
            return Err(ApiError::new(
                429,
                "QUEUE_CAPACITY_REACHED",
                format!("队列已满，当前 {} 条，上限 {} 条", q_count, MAX_QUEUE_CAPACITY),
            )
            .with_retryable(true));
        }
    }

    let dedupe_mode = req.dedupe.as_deref().unwrap_or(if origin == "ai" { "reuse_active" } else { "none" });
    let (ffmpeg_opt, _) = resolve_ffmpeg(&cfg.ffmpeg_path);

    let mut created = Vec::new();
    let mut reused = Vec::new();
    let use_idem_key = if media_files.len() == 1 {
        req.idempotency_key.as_deref().filter(|s| !s.trim().is_empty())
    } else {
        None
    };

    let db = state.db.lock().await;
    for path in media_files {
        let source_path = path.to_string_lossy().to_string();
        if dedupe_mode == "reuse_active" {
            if let Ok(Some(active)) = db.find_active_task_by_source_path(&source_path) {
                reused.push(active);
                continue;
            }
        }
        let file_name = path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "untitled".to_string());
        let source_dir = path
            .parent()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        let file_size_bytes = std::fs::metadata(&path).map(|m| m.len() as i64).unwrap_or(0);
        let duration_ms = ffmpeg_opt
            .as_deref()
            .and_then(|ff| probe_media(ff, &path).ok())
            .map(|p| p.duration_ms)
            .unwrap_or(0);
        let now = now_ms();
        let task = TaskRecord {
            id: make_task_id(),
            parent_task_id: None,
            file_name,
            source_path,
            source_dir,
            file_size_bytes,
            duration_ms,
            state: "wait".to_string(),
            error_code: None,
            error_message: None,
            total_segments: 0,
            done_segments: 0,
            elapsed_ms: 0,
            model_id: target_model.clone(),
            hotwords: if spec.supports_hotwords { cleaned_hotwords.clone() } else { None },
            waveform: Vec::new(),
            saved_paths: Vec::new(),
            cache_dir: None,
            is_archived: false,
            created_at: now,
            updated_at: now,
            char_count: 0,
            vad_segments: None,
            origin: origin.clone(),
        };
        db.insert_task_with_idempotency(&task, use_idem_key)
            .map_err(|e| ApiError::new(500, "DB_ERROR", e))?;
        created.push(task);
    }
    drop(db);

    if !created.is_empty() {
        state.events.emit_event(app, "tasks-enqueued", &created);
        if req.auto_start.unwrap_or(true) {
            trigger_queue_runner(app.clone());
        }
    }

    let mut all_out = created;
    let had_reused = !reused.is_empty() && all_out.is_empty();
    all_out.extend(reused);
    Ok((all_out, warnings, had_reused))
}

pub async fn control_task_core(
    app: &AppHandle,
    task_id: &str,
    action: &str,
    strategy: Option<&str>,
    hotwords: Option<Vec<String>>,
    use_current_model: bool,
) -> Result<Value, ApiError> {
    let state = app.state::<AppState>();
    let task = {
        let db = state.db.lock().await;
        db.get_task(task_id)
            .map_err(|e| ApiError::new(500, "DB_ERROR", e))?
            .ok_or_else(|| ApiError::new(404, "TASK_NOT_FOUND", "任务不存在"))?
    };
    let active_model_id = normalize_model_id(&state.config.lock().await.get().model_id);

    match action {
        "pause" => {
            if matches!(task.state.as_str(), "audio" | "vad" | "asr") {
                {
                    let db = state.db.lock().await;
                    db.update_task_state(task_id, "paused", None, None)
                        .map_err(|e| ApiError::new(500, "DB_ERROR", e))?;
                }
                state.abort_active_task(task_id).await;
                state.events.emit_event(app, "task-updated", &json!({ "taskId": task_id, "state": "paused" }));
            }
            Ok(json!({ "taskId": task_id, "state": "paused" }))
        }
        "cancel" => {
            {
                let db = state.db.lock().await;
                db.update_task_state(task_id, "cancel", None, None)
                    .map_err(|e| ApiError::new(500, "DB_ERROR", e))?;
            }
            state.abort_active_task(task_id).await;
            state.events.emit_event(app, "task-updated", &json!({ "taskId": task_id, "state": "cancel" }));
            Ok(json!({ "taskId": task_id, "state": "cancel" }))
        }
        "resume" => {
            let task_model = normalize_model_id(&task.model_id);
            if task.state == "paused" && task.done_segments > 0 && task_model != active_model_id {
                let strat = strategy.unwrap_or("").trim();
                let mapped = match strat {
                    "restart" | "rerun_new" => "rerun_new",
                    "continue" | "continue_new" => "continue_new",
                    "switch_back" => "switch_back",
                    _ => {
                        return Err(ApiError::new(
                            409,
                            "MODEL_MISMATCH_ON_RESUME",
                            format!(
                                "该任务已由 {} 识别 {} 段，当前模型为 {}",
                                get_model_spec(&task_model).name,
                                task.done_segments,
                                get_model_spec(&active_model_id).name
                            ),
                        )
                        .with_details(json!({
                            "taskModelId": task_model,
                            "activeModelId": active_model_id,
                            "doneSegments": task.done_segments,
                            "totalSegments": task.total_segments
                        }))
                        .with_action("请显式传入 strategy: restart、continue 或 switch_back"));
                    }
                };
                match mapped {
                    "rerun_new" => {
                        let mut db = state.db.lock().await;
                        db.reset_task_for_restart(task_id, Some(&active_model_id))
                            .map_err(|e| ApiError::new(500, "DB_ERROR", e))?;
                        db.move_task_to_top(task_id).map_err(|e| ApiError::new(500, "DB_ERROR", e))?;
                    }
                    "continue_new" => {
                        let db = state.db.lock().await;
                        db.update_task_model_id(task_id, &active_model_id)
                            .map_err(|e| ApiError::new(500, "DB_ERROR", e))?;
                        db.update_task_state(task_id, "wait", None, None)
                            .map_err(|e| ApiError::new(500, "DB_ERROR", e))?;
                        db.move_task_to_top(task_id).map_err(|e| ApiError::new(500, "DB_ERROR", e))?;
                    }
                    "switch_back" => {
                        state
                            .switch_model(app, task_model.clone(), false, true)
                            .await
                            .map_err(|e| ApiError::new(409, "MODEL_SWITCH_BLOCKED_BY_ACTIVE_ASR", e))?;
                        let db = state.db.lock().await;
                        db.update_task_state(task_id, "wait", None, None)
                            .map_err(|e| ApiError::new(500, "DB_ERROR", e))?;
                        db.move_task_to_top(task_id).map_err(|e| ApiError::new(500, "DB_ERROR", e))?;
                    }
                    _ => unreachable!(),
                }
                state.events.emit_event(app, "task-updated", &json!({ "taskId": task_id, "state": "wait" }));
                trigger_queue_runner(app.clone());
                return Ok(json!({ "taskId": task_id, "state": "wait", "strategy": mapped }));
            }

            if matches!(task.state.as_str(), "cancel" | "error") {
                let mut db = state.db.lock().await;
                db.reset_task_for_restart(task_id, None)
                    .map_err(|e| ApiError::new(500, "DB_ERROR", e))?;
                db.move_task_to_top(task_id).map_err(|e| ApiError::new(500, "DB_ERROR", e))?;
            } else if task.state == "paused" {
                let db = state.db.lock().await;
                db.update_task_state(task_id, "wait", None, None)
                    .map_err(|e| ApiError::new(500, "DB_ERROR", e))?;
                db.move_task_to_top(task_id).map_err(|e| ApiError::new(500, "DB_ERROR", e))?;
            }
            state.events.emit_event(app, "task-updated", &json!({ "taskId": task_id, "state": "wait" }));
            trigger_queue_runner(app.clone());
            Ok(json!({ "taskId": task_id, "state": "wait" }))
        }
        "rerun" => {
            let model_for_rerun = if use_current_model || hotwords.is_some() {
                active_model_id.clone()
            } else {
                normalize_model_id(&task.model_id)
            };
            let spec = get_model_spec(&model_for_rerun);
            if hotwords.is_some() && !spec.supports_hotwords {
                return Err(ApiError::new(
                    400,
                    "HOTWORDS_NOT_SUPPORTED",
                    format!("当前模型 {} 不支持热词", spec.name),
                ));
            }
            let reuse_cache = task
                .cache_dir
                .as_ref()
                .map(|d| {
                    let p = PathBuf::from(d);
                    p.join("audio.wav").is_file() && p.join("vad.json").is_file()
                })
                .unwrap_or(false);
            let now = now_ms();
            let new_task = TaskRecord {
                id: make_task_id(),
                parent_task_id: Some(task.id.clone()),
                file_name: task.file_name,
                source_path: task.source_path,
                source_dir: task.source_dir,
                file_size_bytes: task.file_size_bytes,
                duration_ms: task.duration_ms,
                state: "wait".to_string(),
                error_code: None,
                error_message: None,
                total_segments: 0,
                done_segments: 0,
                elapsed_ms: 0,
                model_id: model_for_rerun,
                hotwords,
                waveform: if reuse_cache { task.waveform } else { Vec::new() },
                saved_paths: Vec::new(),
                cache_dir: if reuse_cache { task.cache_dir } else { None },
                is_archived: false,
                created_at: now,
                updated_at: now,
                char_count: 0,
                vad_segments: None,
                origin: "ai".to_string(),
            };
            let db = state.db.lock().await;
            db.insert_task(&new_task).map_err(|e| ApiError::new(500, "DB_ERROR", e))?;
            db.move_task_to_top(&new_task.id).map_err(|e| ApiError::new(500, "DB_ERROR", e))?;
            drop(db);
            state.events.emit_event(app, "tasks-enqueued", &vec![new_task.clone()]);
            trigger_queue_runner(app.clone());
            Ok(json!({ "task": TaskSummary::from(&new_task), "reusedCache": reuse_cache }))
        }
        "prioritize" => {
            let db = state.db.lock().await;
            db.move_task_to_top(task_id)
                .map_err(|e| ApiError::new(500, "DB_ERROR", e))?;
            drop(db);
            state
                .events
                .emit_event(app, "task-updated", &json!({ "taskId": task_id, "reordered": true }));
            Ok(json!({ "taskId": task_id, "prioritized": true }))
        }
        "archive" => {
            let db = state.db.lock().await;
            db.set_task_archived(task_id, true)
                .map_err(|e| ApiError::new(500, "DB_ERROR", e))?;
            drop(db);
            state
                .events
                .emit_event(app, "task-updated", &json!({ "taskId": task_id, "archived": true }));
            Ok(json!({ "taskId": task_id, "archived": true }))
        }
        "unarchive" => {
            let db = state.db.lock().await;
            db.set_task_archived(task_id, false)
                .map_err(|e| ApiError::new(500, "DB_ERROR", e))?;
            drop(db);
            state
                .events
                .emit_event(app, "task-updated", &json!({ "taskId": task_id, "archived": false }));
            Ok(json!({ "taskId": task_id, "archived": false }))
        }
        _ => Err(ApiError::new(400, "INVALID_ACTION", format!("不支持的操作: {}", action))),
    }
}

pub async fn queue_control_core(
    app: &AppHandle,
    action: &str,
    allow_destructive: bool,
) -> Result<Value, ApiError> {
    let state = app.state::<AppState>();
    match action {
        "start_all" => {
            let started = {
                let mut db = state.db.lock().await;
                let paused_ids = db
                    .list_queue_task_ids_by_states(&["paused"])
                    .map_err(|e| ApiError::new(500, "DB_ERROR", e))?;
                let stopped_ids = db
                    .list_queue_task_ids_by_states(&["cancel", "error"])
                    .map_err(|e| ApiError::new(500, "DB_ERROR", e))?;
                for id in &paused_ids {
                    db.update_task_state(id, "wait", None, None)
                        .map_err(|e| ApiError::new(500, "DB_ERROR", e))?;
                }
                for id in &stopped_ids {
                    db.reset_task_for_restart(id, None)
                        .map_err(|e| ApiError::new(500, "DB_ERROR", e))?;
                }
                paused_ids.len() + stopped_ids.len()
            };
            if started > 0 {
                state
                    .events
                    .emit_event(app, "task-updated", &json!({ "bulk": true }));
                trigger_queue_runner(app.clone());
            }
            Ok(json!({ "action": "start_all", "affectedCount": started }))
        }
        "pause_all" => {
            let ids = {
                let db = state.db.lock().await;
                let ids = db
                    .list_queue_task_ids_by_states(&["audio", "vad", "asr", "wait"])
                    .map_err(|e| ApiError::new(500, "DB_ERROR", e))?;
                for id in &ids {
                    db.update_task_state(id, "paused", None, None)
                        .map_err(|e| ApiError::new(500, "DB_ERROR", e))?;
                }
                ids
            };
            let active_id = state.active_task_id.lock().await.clone();
            if let Some(aid) = active_id {
                if ids.iter().any(|id| id == &aid) {
                    state.abort_active_task(&aid).await;
                }
            }
            if !ids.is_empty() {
                state
                    .events
                    .emit_event(app, "task-updated", &json!({ "bulk": true }));
            }
            Ok(json!({ "action": "pause_all", "affectedCount": ids.len() }))
        }
        "cancel_all" => {
            let ids = {
                let db = state.db.lock().await;
                let ids = db
                    .list_queue_task_ids_by_states(&["audio", "vad", "asr", "wait", "paused"])
                    .map_err(|e| ApiError::new(500, "DB_ERROR", e))?;
                for id in &ids {
                    db.update_task_state(id, "cancel", None, None)
                        .map_err(|e| ApiError::new(500, "DB_ERROR", e))?;
                }
                ids
            };
            let active_id = state.active_task_id.lock().await.clone();
            if let Some(aid) = active_id {
                if ids.iter().any(|id| id == &aid) {
                    state.abort_active_task(&aid).await;
                }
            }
            if !ids.is_empty() {
                state
                    .events
                    .emit_event(app, "task-updated", &json!({ "bulk": true }));
            }
            Ok(json!({ "action": "cancel_all", "affectedCount": ids.len() }))
        }
        "clear_stopped" => {
            if !allow_destructive {
                return Err(ApiError::new(
                    403,
                    "PERMISSION_DENIED",
                    "清理已停任务属于破坏性操作，请在设置中开启允许删除与覆盖操作",
                ));
            }
            let (ids, orphans) = {
                let mut db = state.db.lock().await;
                let ids = db
                    .list_queue_task_ids_by_states(&["cancel", "error"])
                    .map_err(|e| ApiError::new(500, "DB_ERROR", e))?;
                let orphans = db
                    .delete_tasks_by_ids(&ids)
                    .map_err(|e| ApiError::new(500, "DB_ERROR", e))?;
                (ids, orphans)
            };
            remove_orphan_cache_dirs(orphans);
            if !ids.is_empty() {
                state
                    .events
                    .emit_event(app, "tasks-cleared", &json!({ "deletedIds": ids }));
            }
            Ok(json!({ "action": "clear_stopped", "deletedIds": ids, "affectedCount": ids.len() }))
        }
        "clear_queue" => {
            if !allow_destructive {
                return Err(ApiError::new(
                    403,
                    "PERMISSION_DENIED",
                    "清空队列属于破坏性操作，请在设置中开启允许删除与覆盖操作",
                ));
            }
            let ids = {
                let db = state.db.lock().await;
                db.list_task_ids_by_archived(false)
                    .map_err(|e| ApiError::new(500, "DB_ERROR", e))?
            };
            let active_id = state.active_task_id.lock().await.clone();
            if let Some(aid) = active_id {
                if ids.iter().any(|id| id == &aid) {
                    state.abort_active_task(&aid).await;
                }
            }
            let orphans = {
                let mut db = state.db.lock().await;
                db.delete_tasks_by_ids(&ids)
                    .map_err(|e| ApiError::new(500, "DB_ERROR", e))?
            };
            remove_orphan_cache_dirs(orphans);
            if !ids.is_empty() {
                state
                    .events
                    .emit_event(app, "tasks-cleared", &json!({ "deletedIds": ids }));
            }
            Ok(json!({ "action": "clear_queue", "deletedIds": ids, "affectedCount": ids.len() }))
        }
        _ => Err(ApiError::new(
            400,
            "INVALID_ACTION",
            format!("不支持的队列操作: {}", action),
        )),
    }
}

pub async fn reorder_queue_core(app: &AppHandle, task_ids: Vec<String>) -> Result<Value, ApiError> {
    let state = app.state::<AppState>();
    let order = {
        let mut db = state.db.lock().await;
        db.reorder_queue_tasks(&task_ids)
            .map_err(|e| ApiError::new(500, "DB_ERROR", e))?
    };
    state
        .events
        .emit_event(app, "task-updated", &json!({ "bulk": true, "reordered": true }));
    Ok(json!({ "updatedCount": order.len(), "queueOrder": order }))
}

pub async fn update_segments_core(
    app: &AppHandle,
    task_id: &str,
    updates: Vec<SegmentTextUpdate>,
) -> Result<Value, ApiError> {
    if updates.is_empty() {
        return Err(ApiError::new(400, "EMPTY_UPDATES", "updates 不能为空"));
    }
    let pairs: Vec<(i64, String)> = updates.into_iter().map(|u| (u.idx, u.text)).collect();
    let state = app.state::<AppState>();
    let (updated_count, char_count) = {
        let mut db = state.db.lock().await;
        db.update_segments_batch(task_id, &pairs).map_err(|e| {
            if e.contains("任务不存在") {
                ApiError::new(404, "TASK_NOT_FOUND", e)
            } else if e.contains("分段不存在") {
                ApiError::new(404, "SEGMENT_NOT_FOUND", e)
            } else {
                ApiError::new(500, "DB_ERROR", e)
            }
        })?
    };
    state.events.emit_event(
        app,
        "task-updated",
        &json!({
            "taskId": task_id,
            "segmentsUpdated": true,
            "updatedCount": updated_count,
            "charCount": char_count
        }),
    );
    Ok(json!({
        "taskId": task_id,
        "updatedCount": updated_count,
        "charCount": char_count
    }))
}

pub async fn switch_model_core(
    app: &AppHandle,
    target_model_id: String,
    force_pause: bool,
    pause_download: bool,
    auto_load: bool,
) -> Result<Value, ApiError> {
    let state = app.state::<AppState>();
    let target_id = normalize_model_id(&target_model_id);
    let cfg = state.config.lock().await.get();
    if cfg.models_dir.trim().is_empty() || !check_models_ready(&cfg.models_dir, &target_id) {
        return Err(ApiError::new(
            412,
            "MODEL_NOT_DOWNLOADED",
            format!("模型 {} 尚未下载", get_model_spec(&target_id).name),
        )
        .with_details(json!({ "modelId": target_id }))
        .with_action("请先调用 download_model 下载模型权重"));
    }

    if *state.download_active.lock().await && !pause_download {
        return Err(ApiError::new(
            409,
            "MODEL_DOWNLOAD_IN_PROGRESS",
            "当前正在下载模型，无法直接切换",
        )
        .with_action("请显式传入 pauseDownload=true 暂停下载后切换"));
    }

    let active_id = state.active_task_id.lock().await.clone();
    if let Some(ref tid) = active_id {
        let task_opt = state.db.lock().await.get_task(tid).ok().flatten();
        if let Some(t) = task_opt {
            if t.state == "asr" && !force_pause {
                return Err(ApiError::new(
                    409,
                    "MODEL_SWITCH_BLOCKED_BY_ACTIVE_ASR",
                    "当前有任务正在识别中，无法直接切换模型",
                )
                .with_details(json!({
                    "activeTaskId": t.id,
                    "doneSegments": t.done_segments,
                    "totalSegments": t.total_segments
                }))
                .with_action("请等待任务完成，或在确认中断后传入 forcePause=true 重新调用"));
            }
        }
    }

    let outcome = state
        .switch_model(app, target_id.clone(), pause_download, auto_load)
        .await
        .map_err(|e| ApiError::new(500, "MODEL_SWITCH_FAILED", e))?;
    Ok(json!({ "modelId": target_id, "outcome": outcome }))
}

fn merge_string_list(base: Vec<String>, add: Option<&[String]>, remove: Option<&[String]>) -> Vec<String> {
    let mut out = Vec::new();
    for item in base {
        let t = item.trim().to_string();
        if !t.is_empty() && !out.contains(&t) {
            out.push(t);
        }
    }
    if let Some(items) = add {
        for raw in items {
            for part in parse_hotwords(raw) {
                if !out.contains(&part) {
                    out.push(part);
                }
            }
        }
    }
    if let Some(items) = remove {
        let rem: std::collections::HashSet<String> = items
            .iter()
            .flat_map(|raw| parse_hotwords(raw))
            .collect();
        out.retain(|x| !rem.contains(x));
    }
    out
}

fn merge_rule_lines(base: &str, add: Option<&[String]>, remove: Option<&[String]>) -> String {
    let mut lines: Vec<String> = base
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    if let Some(items) = add {
        for raw in items {
            for line in raw.lines() {
                let t = line.trim().to_string();
                if !t.is_empty() && !lines.contains(&t) {
                    lines.push(t);
                }
            }
        }
    }
    if let Some(items) = remove {
        let rem: std::collections::HashSet<String> = items
            .iter()
            .flat_map(|raw| raw.lines())
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect();
        lines.retain(|x| !rem.contains(x));
    }
    lines.join("\n")
}

pub fn get_config_payload(
    cfg: &AppConfig,
    db: Option<&Database>,
    task_id: Option<&str>,
) -> Result<Value, ApiError> {
    let mut payload = json!({
        "modelId": cfg.model_id,
        "loadPolicy": cfg.load_policy,
        "idleUnloadMinutes": cfg.idle_unload_minutes,
        "batchProfile": cfg.batch_profile,
        "globalHotwords": cfg.global_hotwords,
        "globalHotwordList": parse_hotwords(&cfg.global_hotwords),
        "fillerOn": cfg.filler_on,
        "fillerTiers": cfg.filler_tiers,
        "fillerWords": cfg.filler_words,
        "fillerWordList": parse_hotwords(&cfg.filler_words),
        "fillerRules": cfg.filler_rules,
        "autoSave": cfg.auto_save,
        "autoSaveFormats": cfg.auto_save_formats,
        "saveMode": cfg.save_mode,
        "outputDir": cfg.output_dir,
        "modelsDir": cfg.models_dir,
        "aiControl": {
            "enabled": cfg.ai_control.enabled,
            "allowHeadlessLaunch": cfg.ai_control.allow_headless_launch,
            "headlessIdleExitMinutes": cfg.ai_control.headless_idle_exit_minutes,
            "headlessShowTray": cfg.ai_control.headless_show_tray,
            "allowDestructive": cfg.ai_control.allow_destructive,
            "maxFilesPerDir": cfg.ai_control.max_files_per_dir
        }
    });
    if let Some(tid) = task_id.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        let Some(database) = db else {
            return Err(ApiError::new(500, "DB_ERROR", "数据库不可用"));
        };
        let task = database
            .get_task(tid)
            .map_err(|e| ApiError::new(500, "DB_ERROR", e))?
            .ok_or_else(|| ApiError::new(404, "TASK_NOT_FOUND", "任务不存在"))?;
        payload["taskId"] = json!(task.id);
        payload["taskHotwords"] = json!(task.hotwords.unwrap_or_default());
    }
    Ok(payload)
}

pub async fn update_config_core(app: &AppHandle, patch: ConfigPatch) -> Result<Value, ApiError> {
    let state = app.state::<AppState>();
    if let Some(ref lp) = patch.load_policy {
        if !matches!(lp.as_str(), "auto" | "lazy") {
            return Err(ApiError::new(400, "INVALID_CONFIG", "loadPolicy 仅支持 auto 或 lazy"));
        }
    }
    if let Some(ref bp) = patch.batch_profile {
        if !matches!(bp.as_str(), "eco" | "balanced" | "fast") {
            return Err(ApiError::new(400, "INVALID_CONFIG", "batchProfile 仅支持 eco、balanced 或 fast"));
        }
    }
    if let Some(ref sm) = patch.save_mode {
        if !matches!(sm.as_str(), "source" | "custom") {
            return Err(ApiError::new(400, "INVALID_CONFIG", "saveMode 仅支持 source 或 custom"));
        }
    }
    if let Some(ref fmts) = patch.auto_save_formats {
        for f in fmts {
            if !matches!(f.as_str(), "txt" | "srt" | "md") {
                return Err(ApiError::new(
                    400,
                    "INVALID_FORMAT",
                    format!("autoSaveFormats 包含不支持的格式: {}", f),
                ));
            }
        }
    }
    if let Some(ref dir) = patch.output_dir {
        let trimmed = dir.trim();
        if !trimmed.is_empty() && !Path::new(trimmed).is_absolute() {
            return Err(ApiError::new(
                400,
                "RELATIVE_PATH_NOT_ALLOWED",
                "outputDir 必须为绝对路径",
            ));
        }
    }

    let (old_load_policy, saved) = {
        let mut cm = state.config.lock().await;
        let old = cm.get();
        let mut next = old.clone();
        if let Some(lp) = patch.load_policy {
            next.load_policy = lp;
        }
        if let Some(idle) = patch.idle_unload_minutes {
            next.idle_unload_minutes = match idle {
                None | Some(0) => None,
                Some(n) => Some(n.clamp(1, 1440)),
            };
        }
        if let Some(bp) = patch.batch_profile {
            next.batch_profile = bp;
        }
        if let Some(auto_save) = patch.auto_save {
            next.auto_save = auto_save;
        }
        if let Some(fmts) = patch.auto_save_formats {
            let mut dedup = Vec::new();
            for f in fmts {
                if !dedup.contains(&f) {
                    dedup.push(f);
                }
            }
            next.auto_save_formats = dedup;
        }
        if let Some(sm) = patch.save_mode {
            next.save_mode = sm;
        }
        if let Some(dir) = patch.output_dir {
            next.output_dir = dir.trim().to_string();
        }
        if next.auto_save && next.auto_save_formats.is_empty() {
            return Err(ApiError::new(
                400,
                "INVALID_CONFIG",
                "开启自动保存时 autoSaveFormats 不能为空",
            ));
        }
        if next.auto_save && next.save_mode == "custom" && next.output_dir.trim().is_empty() {
            return Err(ApiError::new(
                400,
                "INVALID_CONFIG",
                "自动保存位置为 custom 时必须先设置 outputDir",
            ));
        }
        let saved = cm
            .save(next)
            .map_err(|e| ApiError::new(400, "CONFIG_SAVE_ERROR", e))?;
        (old.load_policy, saved)
    };
    state.events.emit_event(app, "config-updated", &saved);

    if old_load_policy != saved.load_policy
        && saved.load_policy == "auto"
        && state.model_state.lock().await.status == "idle"
        && !saved.models_dir.is_empty()
        && check_models_ready(&saved.models_dir, &saved.model_id)
    {
        let app_clone = app.clone();
        tauri::async_runtime::spawn(async move {
            let st = app_clone.state::<AppState>();
            let _ = st.ensure_models_loaded(&app_clone).await;
        });
    }

    get_config_payload(&saved, None, None)
}

pub async fn update_rules_core(app: &AppHandle, patch: RulesPatch) -> Result<Value, ApiError> {
    let state = app.state::<AppState>();
    let saved = {
        let mut cm = state.config.lock().await;
        let mut next = cm.get();
        if let Some(hw) = patch.global_hotwords {
            next.global_hotwords = parse_hotwords(&hw).join("\n");
        }
        if patch.add_global_hotwords.is_some() || patch.remove_global_hotwords.is_some() {
            let base = parse_hotwords(&next.global_hotwords);
            next.global_hotwords = merge_string_list(
                base,
                patch.add_global_hotwords.as_deref(),
                patch.remove_global_hotwords.as_deref(),
            )
            .join("\n");
        }
        if let Some(on) = patch.filler_on {
            next.filler_on = on;
        }
        if let Some(tiers) = patch.filler_tiers {
            if let Some(m) = tiers.modal {
                next.filler_tiers.modal = m;
            }
            if let Some(s) = tiers.stutter {
                next.filler_tiers.stutter = s;
            }
            if let Some(p) = tiers.phrase {
                next.filler_tiers.phrase = p;
            }
        }
        if let Some(fw) = patch.filler_words {
            next.filler_words = parse_hotwords(&fw).join("\n");
        }
        if patch.add_filler_words.is_some() || patch.remove_filler_words.is_some() {
            let base = parse_hotwords(&next.filler_words);
            next.filler_words = merge_string_list(
                base,
                patch.add_filler_words.as_deref(),
                patch.remove_filler_words.as_deref(),
            )
            .join("\n");
        }
        if let Some(rules) = patch.filler_rules {
            if let Err((line, reason)) = validate_hot_rules(&rules) {
                return Err(ApiError::new(
                    400,
                    "INVALID_REGEX",
                    format!("第 {} 行替换规则无效: {}", line, reason),
                )
                .with_details(json!({ "line": line, "reason": reason })));
            }
            next.filler_rules = rules;
        }
        if patch.add_filler_rules.is_some() || patch.remove_filler_rules.is_some() {
            let merged = merge_rule_lines(
                &next.filler_rules,
                patch.add_filler_rules.as_deref(),
                patch.remove_filler_rules.as_deref(),
            );
            if let Err((line, reason)) = validate_hot_rules(&merged) {
                return Err(ApiError::new(
                    400,
                    "INVALID_REGEX",
                    format!("第 {} 行替换规则无效: {}", line, reason),
                )
                .with_details(json!({ "line": line, "reason": reason })));
            }
            next.filler_rules = merged;
        }
        cm.save(next).map_err(|e| ApiError::new(400, "CONFIG_SAVE_ERROR", e))?
    };
    state.events.emit_event(app, "config-updated", &saved);

    let mut warnings = Vec::new();
    let mut updated_task_hotwords: Option<Vec<String>> = None;
    let has_task_hw_op = patch.task_hotwords.is_some()
        || patch.add_task_hotwords.is_some()
        || patch.remove_task_hotwords.is_some();
    if let Some(tid) = patch.task_id {
        if has_task_hw_op {
            let (task_model, final_hw) = {
                let db = state.db.lock().await;
                let t = db
                    .get_task(&tid)
                    .map_err(|e| ApiError::new(500, "DB_ERROR", e))?
                    .ok_or_else(|| ApiError::new(404, "TASK_NOT_FOUND", "任务不存在"))?;
                let base = match patch.task_hotwords {
                    Some(list) => list,
                    None => t.hotwords.unwrap_or_default(),
                };
                let cleaned = merge_string_list(
                    base,
                    patch.add_task_hotwords.as_deref(),
                    patch.remove_task_hotwords.as_deref(),
                );
                db.update_task_hotwords(&tid, &cleaned)
                    .map_err(|e| ApiError::new(500, "DB_ERROR", e))?;
                (t.model_id, cleaned)
            };
            let spec = get_model_spec(&task_model);
            if !spec.supports_hotwords && !final_hw.is_empty() {
                warnings.push(ApiWarning {
                    code: "HOTWORDS_IGNORED_BY_MODEL".to_string(),
                    message: format!("该任务模型 {} 不支持热词，已保存但不会影响识别", spec.name),
                });
            }
            updated_task_hotwords = Some(final_hw);
            state.events.emit_event(app, "task-updated", &json!({ "taskId": tid }));
        }
    }

    let mut resp = json!({
        "config": {
            "globalHotwords": saved.global_hotwords,
            "globalHotwordList": parse_hotwords(&saved.global_hotwords),
            "fillerOn": saved.filler_on,
            "fillerTiers": saved.filler_tiers,
            "fillerWords": saved.filler_words,
            "fillerWordList": parse_hotwords(&saved.filler_words),
            "fillerRules": saved.filler_rules
        },
        "warnings": warnings
    });
    if let Some(hw) = updated_task_hotwords {
        resp["taskHotwords"] = json!(hw);
    }
    Ok(resp)
}

pub fn build_transcript_payload(
    db: &Database,
    cfg: &AppConfig,
    task_id: &str,
    format: &str,
    apply_filter: bool,
    offset_chars: usize,
    limit_chars: usize,
    start_segment: Option<i64>,
    end_segment: Option<i64>,
    output_mode: &str,
) -> Result<TranscriptPayload, ApiError> {
    let task = db
        .get_task(task_id)
        .map_err(|e| ApiError::new(500, "DB_ERROR", e))?
        .ok_or_else(|| ApiError::new(404, "TASK_NOT_FOUND", "任务不存在"))?;
    let all_segs = db
        .get_segments(task_id)
        .map_err(|e| ApiError::new(500, "DB_ERROR", e))?;
    let segs: Vec<SegmentRecord> = all_segs
        .into_iter()
        .filter(|s| {
            start_segment.map(|st| s.idx >= st).unwrap_or(true)
                && end_segment.map(|ed| s.idx <= ed).unwrap_or(true)
        })
        .collect();

    let filler = if apply_filter {
        FillerOptions::from_config(cfg)
    } else {
        FillerOptions::default()
    };
    let fmt = match format {
        "srt" => "srt",
        "segments" => "segments",
        _ => "plain",
    };

    if output_mode == "file" {
        let dir = ai_exports_dir();
        let _ = std::fs::create_dir_all(&dir);
        let stem = Path::new(&task.file_name)
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| task.id.clone());
        let ext = if fmt == "srt" { "srt" } else if fmt == "segments" { "json" } else { "txt" };
        let path = resolve_non_conflicting_path(&dir, &format!("{}_{}", stem, task.id), ext);
        if fmt == "segments" {
            let items: Vec<Value> = segs
                .iter()
                .map(|s| {
                    let text = if apply_filter {
                        crate::filler::clean_sentence(&s.edited_text, &filler).text
                    } else {
                        s.edited_text.clone()
                    };
                    json!({
                        "idx": s.idx,
                        "startMs": s.start_ms,
                        "endMs": s.end_ms,
                        "paragraphIdx": s.paragraph_idx,
                        "rawText": s.raw_text,
                        "text": text,
                        "isEdited": s.edited_text != s.raw_text
                    })
                })
                .collect();
            let raw = serde_json::to_string_pretty(&items)
                .map_err(|e| ApiError::new(500, "SERIALIZE_ERROR", e.to_string()))?;
            std::fs::write(&path, raw.as_bytes())
                .map_err(|e| ApiError::new(500, "EXPORT_ERROR", format!("写入文件失败: {}", e)))?;
        } else {
            write_export_file(&path, &task.file_name, &segs, fmt, &filler)
                .map_err(|e| ApiError::new(500, "EXPORT_ERROR", e))?;
        }
        return Ok(TranscriptPayload {
            task_id: task.id,
            file_name: task.file_name,
            state: task.state.clone(),
            is_complete: task.state == "done",
            total_segments: task.total_segments,
            done_segments: task.done_segments,
            format: fmt.to_string(),
            apply_filter,
            output_mode: "file".to_string(),
            content: None,
            segments: None,
            output_path: Some(path.to_string_lossy().to_string()),
            total_chars: task.char_count.max(0) as usize,
            offset_chars: 0,
            limit_chars: 0,
            has_more: false,
            next_offset_chars: None,
        });
    }

    let safe_limit = limit_chars.clamp(1, 200_000);
    if fmt == "segments" {
        let mut out = Vec::new();
        let mut total_chars = 0usize;
        let mut skipped = 0usize;
        let mut used = 0usize;
        let mut has_more = false;
        for s in &segs {
            let text = if apply_filter {
                crate::filler::clean_sentence(&s.edited_text, &filler).text
            } else {
                s.edited_text.clone()
            };
            let len = text.chars().count();
            total_chars += len;
            if skipped < offset_chars {
                skipped += len;
                continue;
            }
            if !out.is_empty() && used + len > safe_limit {
                has_more = true;
                continue;
            }
            used += len;
            out.push(json!({
                "idx": s.idx,
                "startMs": s.start_ms,
                "endMs": s.end_ms,
                "paragraphIdx": s.paragraph_idx,
                "text": text,
                "isEdited": s.edited_text != s.raw_text
            }));
        }
        let next = if has_more { Some(offset_chars + used) } else { None };
        return Ok(TranscriptPayload {
            task_id: task.id,
            file_name: task.file_name,
            state: task.state.clone(),
            is_complete: task.state == "done",
            total_segments: task.total_segments,
            done_segments: task.done_segments,
            format: fmt.to_string(),
            apply_filter,
            output_mode: "inline".to_string(),
            content: None,
            segments: Some(out),
            output_path: None,
            total_chars,
            offset_chars,
            limit_chars: safe_limit,
            has_more,
            next_offset_chars: next,
        });
    }

    let full = if fmt == "srt" {
        render_content(&task.file_name, &segs, "srt", &filler)
            .trim_start_matches('\u{feff}')
            .replace("\r\n", "\n")
    } else {
        format_paragraphs(&segs, &filler)
    };
    let chars: Vec<char> = full.chars().collect();
    let total_chars = chars.len();
    let start = offset_chars.min(total_chars);
    let end = (start + safe_limit).min(total_chars);
    let slice: String = chars[start..end].iter().collect();
    let has_more = end < total_chars;
    Ok(TranscriptPayload {
        task_id: task.id,
        file_name: task.file_name,
        state: task.state.clone(),
        is_complete: task.state == "done",
        total_segments: task.total_segments,
        done_segments: task.done_segments,
        format: fmt.to_string(),
        apply_filter,
        output_mode: "inline".to_string(),
        content: Some(slice),
        segments: None,
        output_path: None,
        total_chars,
        offset_chars: start,
        limit_chars: safe_limit,
        has_more,
        next_offset_chars: if has_more { Some(end) } else { None },
    })
}

pub fn export_task_core(
    db: &Database,
    cfg: &AppConfig,
    task_id: &str,
    format: &str,
    output_path: Option<&str>,
    apply_filter: bool,
    overwrite: bool,
    allow_destructive: bool,
) -> Result<String, ApiError> {
    if !matches!(format, "txt" | "srt" | "md") {
        return Err(ApiError::new(400, "INVALID_FORMAT", "导出格式仅支持 txt、srt 或 md"));
    }
    if overwrite && !allow_destructive {
        return Err(ApiError::new(
            403,
            "PERMISSION_DENIED",
            "覆盖已有文件属于破坏性操作，请在设置中开启允许删除与覆盖操作",
        ));
    }
    if let Some(raw) = output_path.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        if !Path::new(raw).is_absolute() {
            return Err(ApiError::new(
                400,
                "RELATIVE_PATH_NOT_ALLOWED",
                "导出路径必须为绝对路径",
            ));
        }
    }
    let task = db
        .get_task(task_id)
        .map_err(|e| ApiError::new(500, "DB_ERROR", e))?
        .ok_or_else(|| ApiError::new(404, "TASK_NOT_FOUND", "任务不存在"))?;
    let segs = db
        .get_segments(task_id)
        .map_err(|e| ApiError::new(500, "DB_ERROR", e))?;
    let target = match output_path.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        Some(raw) => {
            let p = PathBuf::from(raw);
            if !p.is_absolute() {
                return Err(ApiError::new(400, "RELATIVE_PATH_NOT_ALLOWED", "导出路径必须为绝对路径"));
            }
            let treat_as_dir = p.is_dir() || raw.ends_with('\\') || raw.ends_with('/');
            if treat_as_dir {
                std::fs::create_dir_all(&p)
                    .map_err(|e| ApiError::new(500, "EXPORT_ERROR", format!("创建导出目录失败: {}", e)))?;
                let stem = Path::new(&task.file_name)
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| task.id.clone());
                if overwrite {
                    p.join(format!("{}.{}", stem, format))
                } else {
                    resolve_non_conflicting_path(&p, &stem, format)
                }
            } else {
                if p.exists() && !overwrite {
                    return Err(ApiError::new(
                        409,
                        "OUTPUT_FILE_EXISTS",
                        format!("目标文件已存在: {}", p.to_string_lossy()),
                    )
                    .with_action("请更换文件名、传入目标文件夹路径，或在授权后传入 overwrite=true"));
                }
                p
            }
        }
        None => {
            let dir = if cfg.save_mode == "custom" && !cfg.output_dir.trim().is_empty() {
                PathBuf::from(cfg.output_dir.trim())
            } else {
                PathBuf::from(&task.source_dir)
            };
            let stem = Path::new(&task.file_name)
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| task.id.clone());
            resolve_non_conflicting_path(&dir, &stem, format)
        }
    };
    let filler = if apply_filter {
        FillerOptions::from_config(cfg)
    } else {
        FillerOptions::default()
    };
    write_export_file(&target, &task.file_name, &segs, format, &filler)
        .map_err(|e| ApiError::new(500, "EXPORT_ERROR", e))?;
    Ok(target.to_string_lossy().to_string())
}

pub fn export_tasks_batch_core(
    db: &Database,
    cfg: &AppConfig,
    task_ids: &[String],
    format: &str,
    output_dir: Option<&str>,
    apply_filter: bool,
    overwrite: bool,
    allow_destructive: bool,
) -> Result<Value, ApiError> {
    if !matches!(format, "txt" | "srt" | "md") {
        return Err(ApiError::new(400, "INVALID_FORMAT", "导出格式仅支持 txt、srt 或 md"));
    }
    if overwrite && !allow_destructive {
        return Err(ApiError::new(
            403,
            "PERMISSION_DENIED",
            "覆盖已有文件属于破坏性操作，请在设置中开启允许删除与覆盖操作",
        ));
    }
    let mut unique_ids = Vec::new();
    for raw in task_ids {
        let t = raw.trim().to_string();
        if !t.is_empty() && !unique_ids.contains(&t) {
            unique_ids.push(t);
        }
    }
    if unique_ids.is_empty() {
        return Err(ApiError::new(400, "EMPTY_TASK_IDS", "taskIds 不能为空"));
    }
    let normalized_dir = match output_dir.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        Some(raw) => {
            let p = PathBuf::from(raw);
            if !p.is_absolute() {
                return Err(ApiError::new(
                    400,
                    "RELATIVE_PATH_NOT_ALLOWED",
                    "批量导出目录必须为绝对路径",
                ));
            }
            if p.is_file() {
                return Err(ApiError::new(
                    400,
                    "OUTPUT_DIR_IS_FILE",
                    format!("批量导出目标必须是文件夹，而非文件: {}", raw),
                ));
            }
            std::fs::create_dir_all(&p)
                .map_err(|e| ApiError::new(500, "EXPORT_ERROR", format!("创建导出目录失败: {}", e)))?;
            let mut s = p.to_string_lossy().to_string();
            if !s.ends_with('\\') && !s.ends_with('/') {
                s.push('\\');
            }
            Some(s)
        }
        None => None,
    };

    let mut exported = Vec::new();
    let mut failed = Vec::new();
    for tid in &unique_ids {
        let file_name = db
            .get_task(tid)
            .ok()
            .flatten()
            .map(|t| t.file_name)
            .unwrap_or_default();
        match export_task_core(
            db,
            cfg,
            tid,
            format,
            normalized_dir.as_deref(),
            apply_filter,
            overwrite,
            allow_destructive,
        ) {
            Ok(out_path) => exported.push(json!({
                "taskId": tid,
                "fileName": file_name,
                "outputPath": out_path
            })),
            Err(e) => failed.push(json!({
                "taskId": tid,
                "code": e.code,
                "message": e.message
            })),
        }
    }

    Ok(json!({
        "exported": exported,
        "failed": failed,
        "exportedCount": exported.len(),
        "failedCount": failed.len()
    }))
}

pub fn search_history_payload(
    db: &Database,
    query: &str,
    archived: Option<bool>,
    limit: usize,
    snippet_chars: usize,
) -> Result<Vec<SearchHit>, ApiError> {
    db.search_segments(query, archived, limit, snippet_chars)
        .map_err(|e| ApiError::new(500, "DB_ERROR", e))
}

pub async fn run_preflight_core(app: &AppHandle, reload_config: bool) -> Result<PreflightReport, ApiError> {
    let state = app.state::<AppState>();
    let _guard = state.preflight_lock.lock().await;
    let cfg = {
        let mut cm = state.config.lock().await;
        let outcome = cm.reload_if_changed(reload_config);
        if outcome.changed {
            state.events.emit_event(app, "config-updated", &outcome.config);
        }
        if let Some(err) = outcome.error {
            state.events.emit_event(app, "config-error", &err);
        }
        outcome.config
    };
    let key = format!(
        "{}|{}|{}|{}",
        cfg.python_path.trim(),
        cfg.ffmpeg_path.trim(),
        cfg.models_dir.trim(),
        normalize_model_id(&cfg.model_id)
    );
    {
        let cached = state.last_preflight.lock().await;
        if let Some((ts, ref cached_key, ref rep)) = *cached {
            if cached_key == &key && ts.elapsed() < Duration::from_millis(1500) {
                return Ok(rep.clone());
            }
        }
    }
    let cfg_for_cache = cfg.clone();
    let report = tauri::async_runtime::spawn_blocking(move || run_preflight(&cfg))
        .await
        .map_err(|e| ApiError::new(500, "PREFLIGHT_FAILED", format!("环境探测失败: {}", e)))?;
    state.update_preflight_cache(&cfg_for_cache, &report).await;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_helpers_deduplicate_and_remove() {
        let hw = merge_string_list(
            vec!["乔托".into(), "切尼尼".into()],
            Some(&["切尼尼, 马蒂斯".into()]),
            Some(&["乔托".into()]),
        );
        assert_eq!(hw, vec!["切尼尼", "马蒂斯"]);

        let rules = merge_rule_lines(
            "马提斯 = 马蒂斯\n色制 = 色质",
            Some(&["色制 = 色质".into(), "暖色系 = 暖调".into()]),
            Some(&["马提斯 = 马蒂斯".into()]),
        );
        assert_eq!(rules, "色制 = 色质\n暖色系 = 暖调");
    }

    #[test]
    fn export_supports_directory_path_and_batch_export() {
        let dir = std::env::temp_dir().join(format!("voiceink_export_dir_test_{}", uuid::Uuid::new_v4()));
        let out_dir = dir.join("out");
        std::fs::create_dir_all(&dir).unwrap();
        let db_file = dir.join("history.db");
        let mut db = Database::open(&db_file).unwrap();

        for (id, name, txt) in [("e1", "第一课.mp4", "第一课内容"), ("e2", "第二课.mp4", "第二课内容")] {
            let t = TaskRecord {
                id: id.into(),
                parent_task_id: None,
                file_name: name.into(),
                source_path: dir.join(name).to_string_lossy().to_string(),
                source_dir: dir.to_string_lossy().to_string(),
                file_size_bytes: 100,
                duration_ms: 1000,
                state: "done".into(),
                error_code: None,
                error_message: None,
                total_segments: 1,
                done_segments: 1,
                elapsed_ms: 10,
                model_id: "fun-asr-nano".into(),
                hotwords: None,
                waveform: vec![],
                saved_paths: vec![],
                cache_dir: None,
                is_archived: true,
                created_at: 100,
                updated_at: 100,
                char_count: 5,
                vad_segments: None,
                origin: "ui".into(),
            };
            db.insert_task(&t).unwrap();
            db.insert_segments_batch(
                id,
                &[SegmentRecord {
                    idx: 0,
                    start_ms: 0,
                    end_ms: 1000,
                    paragraph_idx: 0,
                    raw_text: txt.into(),
                    edited_text: txt.into(),
                }],
                10,
            )
            .unwrap();
        }

        let cfg = AppConfig::default();
        std::fs::create_dir_all(&out_dir).unwrap();
        // Existing folder passed directly must auto-name the file inside it
        let p1 = export_task_core(
            &db,
            &cfg,
            "e1",
            "txt",
            Some(out_dir.to_str().unwrap()),
            false,
            false,
            false,
        )
        .unwrap();
        assert!(p1.ends_with("第一课.txt"));
        assert!(Path::new(&p1).is_file());

        // Batch export creates non-conflicting copy for e1 and exports e2 + records missing e3
        let batch = export_tasks_batch_core(
            &db,
            &cfg,
            &["e1".into(), "e2".into(), "e3".into()],
            "txt",
            Some(out_dir.to_str().unwrap()),
            false,
            false,
            false,
        )
        .unwrap();
        assert_eq!(batch["exportedCount"], 2);
        assert_eq!(batch["failedCount"], 1);
        assert_eq!(batch["failed"][0]["taskId"], "e3");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
