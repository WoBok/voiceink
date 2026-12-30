use crate::core_service::{
    build_transcript_payload, control_task_core, enqueue_tasks_core, export_task_core,
    export_tasks_batch_core, generate_token, get_config_payload, queue_control_core,
    remove_orphan_cache_dirs, reorder_queue_core, run_preflight_core, search_history_payload,
    switch_model_core, update_config_core, update_rules_core, update_segments_core,
    write_audit_log, ApiError, ApiWarning, ConfigPatch, EnqueueRequest, RulesPatch,
    SegmentTextUpdate, TaskSummary, API_VERSION, DEFAULT_TRANSCRIPT_LIMIT_CHARS,
};
use crate::models::{get_model_spec, normalize_model_id, MODEL_FUN_ASR_NANO, MODEL_SENSEVOICE_SMALL};
use crate::paths::runtime_path;
use crate::preflight::check_models;
use crate::scheduler::{AppState, RuntimeInfo};
use axum::extract::{Path as AxumPath, Query, State as AxumState};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashSet;
use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};
use tokio::net::TcpListener;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::StreamExt;

#[derive(Clone)]
struct ApiCtx {
    app: AppHandle,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimePermissions {
    pub read: bool,
    pub control: bool,
    pub destructive: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeFile {
    pub api_version: String,
    pub app_version: String,
    pub pid: u32,
    pub instance_id: String,
    pub mode: String,
    pub ephemeral: bool,
    pub host: String,
    pub port: u16,
    pub token: String,
    pub started_at: i64,
    pub permissions: RuntimePermissions,
}

struct WaiterGuard {
    app: AppHandle,
}

impl WaiterGuard {
    fn new(app: AppHandle) -> Self {
        app.state::<AppState>()
            .active_waiters
            .fetch_add(1, Ordering::Relaxed);
        Self { app }
    }
}

impl Drop for WaiterGuard {
    fn drop(&mut self) {
        self.app
            .state::<AppState>()
            .active_waiters
            .fetch_sub(1, Ordering::Relaxed);
    }
}

pub fn write_runtime_file(info: &RuntimeInfo, allow_destructive: bool) -> Result<(), String> {
    let path = runtime_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建 runtime 目录失败: {}", e))?;
    }
    let file = RuntimeFile {
        api_version: API_VERSION.to_string(),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        pid: std::process::id(),
        instance_id: info.instance_id.clone(),
        mode: info.mode.clone(),
        ephemeral: info.ephemeral,
        host: "127.0.0.1".to_string(),
        port: info.port,
        token: info.token.clone(),
        started_at: info.started_at,
        permissions: RuntimePermissions {
            read: true,
            control: true,
            destructive: allow_destructive,
        },
    };
    let tmp = path.with_extension("json.tmp");
    let raw = serde_json::to_string_pretty(&file).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, format!("{}\n", raw)).map_err(|e| format!("写入 runtime.json.tmp 失败: {}", e))?;
    if path.exists() {
        let _ = std::fs::remove_file(&path);
    }
    std::fs::rename(&tmp, &path).map_err(|e| format!("替换 runtime.json 失败: {}", e))?;
    Ok(())
}

pub fn remove_runtime_file_if_owned(instance_id: &str) {
    let path = runtime_path();
    if let Ok(raw) = std::fs::read_to_string(&path) {
        if let Ok(parsed) = serde_json::from_str::<RuntimeFile>(raw.trim_start_matches('\u{feff}')) {
            if parsed.instance_id == instance_id {
                let _ = std::fs::remove_file(&path);
            }
        }
    }
}

fn ok_response<T: Serialize>(mode: &str, data: T, warnings: Vec<ApiWarning>) -> Response {
    let req_id = format!("req_{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
    let mut body = json!({
        "ok": true,
        "data": data,
        "meta": {
            "apiVersion": API_VERSION,
            "mode": mode,
            "requestId": req_id
        }
    });
    if !warnings.is_empty() {
        body["warnings"] = serde_json::to_value(warnings).unwrap_or(json!([]));
    }
    (StatusCode::OK, Json(body)).into_response()
}

fn err_response(err: ApiError) -> Response {
    let status = StatusCode::from_u16(err.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let req_id = format!("req_{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
    let body = json!({
        "ok": false,
        "error": err,
        "meta": {
            "apiVersion": API_VERSION,
            "requestId": req_id
        }
    });
    (status, Json(body)).into_response()
}

pub fn constant_time_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn is_allowed_host_header(host: &str, port: u16) -> bool {
    let h = host.trim().to_ascii_lowercase();
    if h.is_empty() {
        return true;
    }
    h == format!("127.0.0.1:{}", port)
        || h == format!("localhost:{}", port)
        || h == "127.0.0.1"
        || h == "localhost"
}

async fn authorize(
    ctx: &ApiCtx,
    headers: &HeaderMap,
    require_destructive: bool,
) -> Result<String, ApiError> {
    let state = ctx.app.state::<AppState>();
    let rt = state.runtime_info.lock().await.clone();
    if let Some(host_val) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) {
        if !is_allowed_host_header(host_val, rt.port) {
            return Err(ApiError::new(403, "INVALID_HOST_HEADER", "仅允许来自本机回环地址的请求"));
        }
    }
    let cfg = state.config.lock().await.get();
    if !cfg.ai_control.enabled {
        return Err(ApiError::new(403, "AI_CONTROL_DISABLED", "AI 控制接口已在设置中关闭"));
    }
    let auth_header = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let provided = auth_header
        .strip_prefix("Bearer ")
        .or_else(|| auth_header.strip_prefix("bearer "))
        .unwrap_or("")
        .trim();
    if provided.is_empty() || !constant_time_eq(provided, &rt.token) {
        return Err(ApiError::new(401, "UNAUTHORIZED", "访问密钥缺失或已失效"));
    }
    if require_destructive && !cfg.ai_control.allow_destructive {
        return Err(ApiError::new(
            403,
            "PERMISSION_DENIED",
            "该操作需要破坏性权限，请在设置中开启允许删除与覆盖操作",
        ));
    }
    state.touch_api_activity().await;
    Ok(rt.mode)
}

async fn health_handler(AxumState(ctx): AxumState<ApiCtx>, headers: HeaderMap) -> Response {
    let state = ctx.app.state::<AppState>();
    let rt = state.runtime_info.lock().await.clone();
    if let Some(host_val) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) {
        if !is_allowed_host_header(host_val, rt.port) {
            return err_response(ApiError::new(
                403,
                "INVALID_HOST_HEADER",
                "仅允许来自本机回环地址的请求",
            ));
        }
    }
    ok_response(
        &rt.mode,
        json!({
            "apiVersion": API_VERSION,
            "appVersion": env!("CARGO_PKG_VERSION"),
            "instanceId": rt.instance_id,
            "mode": rt.mode,
            "ephemeral": rt.ephemeral,
            "pid": std::process::id(),
        }),
        Vec::new(),
    )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StatusQuery {
    include_preflight: Option<bool>,
}

async fn status_handler(
    AxumState(ctx): AxumState<ApiCtx>,
    headers: HeaderMap,
    Query(q): Query<StatusQuery>,
) -> Response {
    let mode = match authorize(&ctx, &headers, false).await {
        Ok(m) => m,
        Err(e) => return err_response(e),
    };
    let state = ctx.app.state::<AppState>();
    let cfg = state.config.lock().await.get();
    let model_state = state.model_state.lock().await.clone();
    let rt = state.runtime_info.lock().await.clone();
    let queue_busy = *state.queue_busy.lock().await;
    let active_task_id = state.active_task_id.lock().await.clone();
    let download_active = *state.download_active.lock().await;
    let download_repos = state.active_download_repos.lock().await.clone();
    let download_progress = state.download_progress.lock().await.clone();
    let queue_count = state.db.lock().await.count_queue_tasks().unwrap_or(0);
    let active_model_id = normalize_model_id(&cfg.model_id);
    let (model_status, _) = check_models(&cfg.models_dir, &active_model_id);
    let gpu = tauri::async_runtime::spawn_blocking(crate::preflight::query_gpu)
        .await
        .ok();
    let preflight = if q.include_preflight.unwrap_or(false) {
        run_preflight_core(&ctx.app, false).await.ok()
    } else {
        None
    };

    ok_response(
        &mode,
        json!({
            "runtime": {
                "apiVersion": API_VERSION,
                "appVersion": env!("CARGO_PKG_VERSION"),
                "mode": rt.mode,
                "ephemeral": rt.ephemeral,
                "port": rt.port,
                "allowDestructive": cfg.ai_control.allow_destructive,
                "warning": rt.warning,
            },
            "model": {
                "activeModelId": active_model_id,
                "activeModelName": get_model_spec(&active_model_id).name,
                "lifecycle": model_state,
                "modelsDir": cfg.models_dir,
                "available": model_status.available_models,
                "downloadRepos": download_repos,
                "downloadProgress": download_progress,
            },
            "queue": {
                "busy": queue_busy,
                "activeTaskId": active_task_id,
                "count": queue_count,
                "downloadActive": download_active,
            },
            "gpu": gpu,
            "preflight": preflight,
        }),
        Vec::new(),
    )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PreflightReq {
    reload_config: Option<bool>,
}

async fn preflight_handler(
    AxumState(ctx): AxumState<ApiCtx>,
    headers: HeaderMap,
    body: Option<Json<PreflightReq>>,
) -> Response {
    let mode = match authorize(&ctx, &headers, false).await {
        Ok(m) => m,
        Err(e) => return err_response(e),
    };
    let reload = body.and_then(|b| b.0.reload_config).unwrap_or(true);
    match run_preflight_core(&ctx.app, reload).await {
        Ok(report) => ok_response(&mode, report, Vec::new()),
        Err(e) => err_response(e),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateTasksHttpReq {
    paths: Vec<String>,
    model_id: Option<String>,
    hotwords: Option<Vec<String>>,
    auto_start: Option<bool>,
    wait_seconds: Option<u64>,
    idempotency_key: Option<String>,
    dedupe: Option<String>,
    max_files: Option<usize>,
}

async fn create_tasks_handler(
    AxumState(ctx): AxumState<ApiCtx>,
    headers: HeaderMap,
    Json(req): Json<CreateTasksHttpReq>,
) -> Response {
    let mode = match authorize(&ctx, &headers, false).await {
        Ok(m) => m,
        Err(e) => return err_response(e),
    };
    write_audit_log("POST /v1/tasks", &format!("paths={} model={:?}", req.paths.len(), req.model_id));
    let wait_secs = req.wait_seconds.unwrap_or(0).min(120);
    let enq = EnqueueRequest {
        paths: req.paths,
        model_id: req.model_id,
        hotwords: req.hotwords,
        auto_start: req.auto_start,
        idempotency_key: req.idempotency_key,
        dedupe: req.dedupe,
        max_files: req.max_files,
        origin: Some("ai".to_string()),
    };
    let (tasks, warnings, reused) = match enqueue_tasks_core(&ctx.app, enq).await {
        Ok(v) => v,
        Err(e) => return err_response(e),
    };
    let summaries: Vec<TaskSummary> = tasks.iter().map(TaskSummary::from).collect();

    if wait_secs > 0 && summaries.len() == 1 {
        let tid = summaries[0].id.clone();
        let waited = wait_for_task(&ctx.app, &tid, wait_secs, &["done", "error", "cancel", "paused"]).await;
        match waited {
            Ok((task_opt, completed, shutting_down)) => {
                if shutting_down {
                    return err_response(ApiError::new(503, "SERVICE_SHUTTING_DOWN", "服务正在退出").with_retryable(true));
                }
                let final_task = task_opt.map(|t| TaskSummary::from(&t)).unwrap_or_else(|| summaries[0].clone());
                return ok_response(
                    &mode,
                    json!({
                        "taskId": final_task.id,
                        "task": final_task,
                        "tasks": vec![final_task.clone()],
                        "reused": reused,
                        "stillRunning": !completed
                    }),
                    warnings,
                );
            }
            Err(e) => return err_response(e),
        }
    }

    ok_response(
        &mode,
        json!({
            "taskId": summaries.first().map(|t| t.id.clone()),
            "tasks": summaries,
            "reused": reused,
            "stillRunning": true
        }),
        warnings,
    )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListTasksQuery {
    archived: Option<bool>,
    state: Option<String>,
    query: Option<String>,
    limit: Option<usize>,
    offset: Option<usize>,
}

async fn list_tasks_handler(
    AxumState(ctx): AxumState<ApiCtx>,
    headers: HeaderMap,
    Query(q): Query<ListTasksQuery>,
) -> Response {
    let mode = match authorize(&ctx, &headers, false).await {
        Ok(m) => m,
        Err(e) => return err_response(e),
    };
    let state = ctx.app.state::<AppState>();
    let db = state.db.lock().await;
    match db.list_tasks_filtered(
        q.archived,
        q.state.as_deref(),
        q.query.as_deref(),
        q.limit.unwrap_or(50),
        q.offset.unwrap_or(0),
    ) {
        Ok(rows) => {
            let summaries: Vec<TaskSummary> = rows.iter().map(TaskSummary::from).collect();
            ok_response(&mode, json!({ "tasks": summaries, "count": summaries.len() }), Vec::new())
        }
        Err(e) => err_response(ApiError::new(500, "DB_ERROR", e)),
    }
}

async fn get_task_handler(
    AxumState(ctx): AxumState<ApiCtx>,
    headers: HeaderMap,
    AxumPath(task_id): AxumPath<String>,
) -> Response {
    let mode = match authorize(&ctx, &headers, false).await {
        Ok(m) => m,
        Err(e) => return err_response(e),
    };
    let state = ctx.app.state::<AppState>();
    let db = state.db.lock().await;
    match db.get_task(&task_id) {
        Ok(Some(t)) => ok_response(&mode, TaskSummary::from(&t), Vec::new()),
        Ok(None) => err_response(ApiError::new(404, "TASK_NOT_FOUND", "任务不存在")),
        Err(e) => err_response(ApiError::new(500, "DB_ERROR", e)),
    }
}

async fn wait_for_task(
    app: &AppHandle,
    task_id: &str,
    timeout_secs: u64,
    until_states: &[&str],
) -> Result<(Option<crate::db::TaskRecord>, bool, bool), ApiError> {
    let _guard = WaiterGuard::new(app.clone());
    let state = app.state::<AppState>();
    let mut rx = state.events.subscribe();
    let deadline = Instant::now() + Duration::from_secs(timeout_secs.clamp(1, 300));

    loop {
        if *state.shutting_down.lock().await {
            return Ok((None, false, true));
        }
        let current = state
            .db
            .lock()
            .await
            .get_task(task_id)
            .map_err(|e| ApiError::new(500, "DB_ERROR", e))?;
        match current {
            None => return Err(ApiError::new(404, "TASK_NOT_FOUND", "任务不存在")),
            Some(t) if until_states.iter().any(|s| *s == t.state) => return Ok((Some(t), true, false)),
            Some(t) => {
                let now = Instant::now();
                if now >= deadline {
                    return Ok((Some(t), false, false));
                }
                let remain = (deadline - now).min(Duration::from_secs(1));
                match tokio::time::timeout(remain, rx.recv()).await {
                    Ok(Ok(ev)) if ev.event == "service-shutting-down" => {
                        return Ok((Some(t), false, true));
                    }
                    _ => {}
                }
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WaitQuery {
    timeout_seconds: Option<u64>,
    until_states: Option<String>,
}

async fn wait_task_handler(
    AxumState(ctx): AxumState<ApiCtx>,
    headers: HeaderMap,
    AxumPath(task_id): AxumPath<String>,
    Query(q): Query<WaitQuery>,
) -> Response {
    let mode = match authorize(&ctx, &headers, false).await {
        Ok(m) => m,
        Err(e) => return err_response(e),
    };
    let timeout = q.timeout_seconds.unwrap_or(60).clamp(1, 300);
    let custom_owned: Vec<String> = q
        .until_states
        .unwrap_or_default()
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let targets: Vec<&str> = if custom_owned.is_empty() {
        vec!["done", "error", "cancel", "paused"]
    } else {
        custom_owned.iter().map(|s| s.as_str()).collect()
    };

    match wait_for_task(&ctx.app, &task_id, timeout, &targets).await {
        Ok((_, _, true)) => err_response(
            ApiError::new(503, "SERVICE_SHUTTING_DOWN", "服务正在退出").with_retryable(true),
        ),
        Ok((Some(t), done, false)) => ok_response(
            &mode,
            json!({
                "task": TaskSummary::from(&t),
                "reachedTarget": done,
                "timedOut": !done,
            }),
            Vec::new(),
        ),
        Ok((None, _, false)) => err_response(ApiError::new(404, "TASK_NOT_FOUND", "任务不存在")),
        Err(e) => err_response(e),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EventsQuery {
    task_id: Option<String>,
    types: Option<String>,
}

async fn events_sse_handler(
    AxumState(ctx): AxumState<ApiCtx>,
    headers: HeaderMap,
    Query(q): Query<EventsQuery>,
) -> Response {
    if let Err(e) = authorize(&ctx, &headers, false).await {
        return err_response(e);
    }
    let state = ctx.app.state::<AppState>();
    let rx = state.events.subscribe();
    let task_filter = q.task_id.filter(|s| !s.trim().is_empty());
    let type_filter: Option<HashSet<String>> = q.types.map(|raw| {
        raw.split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect()
    });
    let waiter_guard = WaiterGuard::new(ctx.app.clone());
    let stream = BroadcastStream::new(rx).filter_map(move |res| {
        let _guard = &waiter_guard;
        match res {
            Ok(ev) => {
                if let Some(ref tf) = type_filter {
                    if !tf.is_empty() && !tf.contains(&ev.event) && ev.event != "service-shutting-down" {
                        return None;
                    }
                }
                if let Some(ref tid) = task_filter {
                    let ev_tid = ev.data.get("taskId").and_then(|v| v.as_str());
                    if ev.event != "service-shutting-down" && ev_tid.is_some() && ev_tid != Some(tid.as_str()) {
                        return None;
                    }
                }
                let data = serde_json::to_string(&ev).unwrap_or_else(|_| "{}".to_string());
                Some(Ok::<SseEvent, Infallible>(
                    SseEvent::default().event(ev.event).id(ev.seq.to_string()).data(data),
                ))
            }
            Err(_) => None,
        }
    });
    Sse::new(stream)
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(15)).text("ping"))
        .into_response()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ControlTaskReq {
    action: String,
    strategy: Option<String>,
    hotwords: Option<Vec<String>>,
    use_current_model: Option<bool>,
}

async fn control_task_handler(
    AxumState(ctx): AxumState<ApiCtx>,
    headers: HeaderMap,
    AxumPath(task_id): AxumPath<String>,
    Json(req): Json<ControlTaskReq>,
) -> Response {
    let mode = match authorize(&ctx, &headers, false).await {
        Ok(m) => m,
        Err(e) => return err_response(e),
    };
    write_audit_log("POST /v1/tasks/control", &format!("task={} action={}", task_id, req.action));
    match control_task_core(
        &ctx.app,
        &task_id,
        &req.action,
        req.strategy.as_deref(),
        req.hotwords,
        req.use_current_model.unwrap_or(false),
    )
    .await
    {
        Ok(v) => ok_response(&mode, v, Vec::new()),
        Err(e) => err_response(e),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeleteTaskQuery {
    delete_cache: Option<bool>,
}

async fn delete_task_handler(
    AxumState(ctx): AxumState<ApiCtx>,
    headers: HeaderMap,
    AxumPath(task_id): AxumPath<String>,
    Query(q): Query<DeleteTaskQuery>,
) -> Response {
    let mode = match authorize(&ctx, &headers, true).await {
        Ok(m) => m,
        Err(e) => return err_response(e),
    };
    write_audit_log("DELETE /v1/tasks", &format!("task={}", task_id));
    let state = ctx.app.state::<AppState>();
    state.abort_active_task(&task_id).await;
    let orphans = {
        let mut db = state.db.lock().await;
        match db.delete_tasks_by_ids(&[task_id.clone()]) {
            Ok(o) => o,
            Err(e) => return err_response(ApiError::new(500, "DB_ERROR", e)),
        }
    };
    if q.delete_cache.unwrap_or(true) {
        remove_orphan_cache_dirs(orphans);
    }
    state
        .events
        .emit_event(&ctx.app, "task-deleted", &json!({ "taskId": task_id }));
    ok_response(&mode, json!({ "deleted": true, "taskId": task_id }), Vec::new())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TranscriptQuery {
    format: Option<String>,
    apply_filter: Option<bool>,
    offset_chars: Option<usize>,
    limit_chars: Option<usize>,
    start_segment: Option<i64>,
    end_segment: Option<i64>,
    output_mode: Option<String>,
}

async fn transcript_handler(
    AxumState(ctx): AxumState<ApiCtx>,
    headers: HeaderMap,
    AxumPath(task_id): AxumPath<String>,
    Query(q): Query<TranscriptQuery>,
) -> Response {
    let mode = match authorize(&ctx, &headers, false).await {
        Ok(m) => m,
        Err(e) => return err_response(e),
    };
    let state = ctx.app.state::<AppState>();
    let cfg = state.config.lock().await.get();
    let db = state.db.lock().await;
    match build_transcript_payload(
        &db,
        &cfg,
        &task_id,
        q.format.as_deref().unwrap_or("plain"),
        q.apply_filter.unwrap_or(cfg.filler_on),
        q.offset_chars.unwrap_or(0),
        q.limit_chars.unwrap_or(DEFAULT_TRANSCRIPT_LIMIT_CHARS),
        q.start_segment,
        q.end_segment,
        q.output_mode.as_deref().unwrap_or("inline"),
    ) {
        Ok(p) => {
            let mut warnings = Vec::new();
            if !p.is_complete {
                warnings.push(ApiWarning {
                    code: "TRANSCRIPT_INCOMPLETE".to_string(),
                    message: format!("任务当前状态为 {}，文稿尚未全部识别完成", p.state),
                });
            }
            ok_response(&mode, p, warnings)
        }
        Err(e) => err_response(e),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SearchQuery {
    query: String,
    archived: Option<bool>,
    limit: Option<usize>,
    snippet_chars: Option<usize>,
}

async fn search_handler(
    AxumState(ctx): AxumState<ApiCtx>,
    headers: HeaderMap,
    Query(q): Query<SearchQuery>,
) -> Response {
    let mode = match authorize(&ctx, &headers, false).await {
        Ok(m) => m,
        Err(e) => return err_response(e),
    };
    let state = ctx.app.state::<AppState>();
    let db = state.db.lock().await;
    match search_history_payload(
        &db,
        &q.query,
        q.archived,
        q.limit.unwrap_or(20),
        q.snippet_chars.unwrap_or(120),
    ) {
        Ok(hits) => ok_response(&mode, json!({ "hits": hits, "count": hits.len() }), Vec::new()),
        Err(e) => err_response(e),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExportReq {
    format: Option<String>,
    output_path: Option<String>,
    apply_filter: Option<bool>,
    overwrite: Option<bool>,
}

async fn export_handler(
    AxumState(ctx): AxumState<ApiCtx>,
    headers: HeaderMap,
    AxumPath(task_id): AxumPath<String>,
    Json(req): Json<ExportReq>,
) -> Response {
    let overwrite = req.overwrite.unwrap_or(false);
    let mode = match authorize(&ctx, &headers, overwrite).await {
        Ok(m) => m,
        Err(e) => return err_response(e),
    };
    write_audit_log("POST /v1/tasks/export", &format!("task={} overwrite={}", task_id, overwrite));
    let state = ctx.app.state::<AppState>();
    let cfg = state.config.lock().await.get();
    let db = state.db.lock().await;
    match export_task_core(
        &db,
        &cfg,
        &task_id,
        req.format.as_deref().unwrap_or("txt"),
        req.output_path.as_deref(),
        req.apply_filter.unwrap_or(cfg.filler_on),
        overwrite,
        cfg.ai_control.allow_destructive,
    ) {
        Ok(path) => ok_response(&mode, json!({ "outputPath": path }), Vec::new()),
        Err(e) => err_response(e),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExportBatchReq {
    task_ids: Vec<String>,
    format: Option<String>,
    output_dir: Option<String>,
    output_path: Option<String>,
    apply_filter: Option<bool>,
    overwrite: Option<bool>,
}

async fn export_batch_handler(
    AxumState(ctx): AxumState<ApiCtx>,
    headers: HeaderMap,
    Json(req): Json<ExportBatchReq>,
) -> Response {
    let overwrite = req.overwrite.unwrap_or(false);
    let mode = match authorize(&ctx, &headers, overwrite).await {
        Ok(m) => m,
        Err(e) => return err_response(e),
    };
    write_audit_log(
        "POST /v1/tasks/export-batch",
        &format!("count={} overwrite={}", req.task_ids.len(), overwrite),
    );
    let dir = req.output_dir.as_deref().or(req.output_path.as_deref());
    let state = ctx.app.state::<AppState>();
    let cfg = state.config.lock().await.get();
    let db = state.db.lock().await;
    match export_tasks_batch_core(
        &db,
        &cfg,
        &req.task_ids,
        req.format.as_deref().unwrap_or("txt"),
        dir,
        req.apply_filter.unwrap_or(cfg.filler_on),
        overwrite,
        cfg.ai_control.allow_destructive,
    ) {
        Ok(data) => ok_response(&mode, data, Vec::new()),
        Err(e) => err_response(e),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateSegmentsReq {
    updates: Vec<SegmentTextUpdate>,
}

async fn update_segments_handler(
    AxumState(ctx): AxumState<ApiCtx>,
    headers: HeaderMap,
    AxumPath(task_id): AxumPath<String>,
    Json(req): Json<UpdateSegmentsReq>,
) -> Response {
    let mode = match authorize(&ctx, &headers, false).await {
        Ok(m) => m,
        Err(e) => return err_response(e),
    };
    write_audit_log(
        "PATCH /v1/tasks/segments",
        &format!("task={} count={}", task_id, req.updates.len()),
    );
    match update_segments_core(&ctx.app, &task_id, req.updates).await {
        Ok(v) => ok_response(&mode, v, Vec::new()),
        Err(e) => err_response(e),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct QueueControlReq {
    action: String,
}

async fn queue_control_handler(
    AxumState(ctx): AxumState<ApiCtx>,
    headers: HeaderMap,
    Json(req): Json<QueueControlReq>,
) -> Response {
    let needs_destructive = matches!(req.action.as_str(), "clear_stopped" | "clear_queue");
    let mode = match authorize(&ctx, &headers, needs_destructive).await {
        Ok(m) => m,
        Err(e) => return err_response(e),
    };
    let allow_destructive = ctx.app.state::<AppState>().config.lock().await.get().ai_control.allow_destructive;
    write_audit_log("POST /v1/queue/control", &format!("action={}", req.action));
    match queue_control_core(&ctx.app, &req.action, allow_destructive).await {
        Ok(v) => ok_response(&mode, v, Vec::new()),
        Err(e) => err_response(e),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReorderQueueReq {
    task_ids: Vec<String>,
}

async fn reorder_queue_handler(
    AxumState(ctx): AxumState<ApiCtx>,
    headers: HeaderMap,
    Json(req): Json<ReorderQueueReq>,
) -> Response {
    let mode = match authorize(&ctx, &headers, false).await {
        Ok(m) => m,
        Err(e) => return err_response(e),
    };
    write_audit_log("POST /v1/queue/reorder", &format!("count={}", req.task_ids.len()));
    match reorder_queue_core(&ctx.app, req.task_ids).await {
        Ok(v) => ok_response(&mode, v, Vec::new()),
        Err(e) => err_response(e),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SwitchModelReq {
    model_id: String,
    force_pause: Option<bool>,
    pause_download: Option<bool>,
    auto_load: Option<bool>,
}

async fn switch_model_handler(
    AxumState(ctx): AxumState<ApiCtx>,
    headers: HeaderMap,
    Json(req): Json<SwitchModelReq>,
) -> Response {
    let mode = match authorize(&ctx, &headers, false).await {
        Ok(m) => m,
        Err(e) => return err_response(e),
    };
    write_audit_log("POST /v1/models/switch", &format!("model={}", req.model_id));
    match switch_model_core(
        &ctx.app,
        req.model_id,
        req.force_pause.unwrap_or(false),
        req.pause_download.unwrap_or(false),
        req.auto_load.unwrap_or(false),
    )
    .await
    {
        Ok(v) => ok_response(&mode, v, Vec::new()),
        Err(e) => err_response(e),
    }
}

async fn release_vram_handler(AxumState(ctx): AxumState<ApiCtx>, headers: HeaderMap) -> Response {
    let mode = match authorize(&ctx, &headers, false).await {
        Ok(m) => m,
        Err(e) => return err_response(e),
    };
    write_audit_log("POST /v1/models/release", "ok");
    let state = ctx.app.state::<AppState>();
    state.shutdown_worker(&ctx.app, "待机 · 显存已释放").await;
    ok_response(&mode, json!({ "released": true }), Vec::new())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DownloadModelReq {
    model_ids: Option<Vec<String>>,
    target_dir: Option<String>,
}

async fn download_model_handler(
    AxumState(ctx): AxumState<ApiCtx>,
    headers: HeaderMap,
    Json(req): Json<DownloadModelReq>,
) -> Response {
    let mode = match authorize(&ctx, &headers, false).await {
        Ok(m) => m,
        Err(e) => return err_response(e),
    };
    let state = ctx.app.state::<AppState>();
    let cfg = state.config.lock().await.get();
    let target_dir = req
        .target_dir
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| cfg.models_dir.clone());
    if target_dir.trim().is_empty() {
        return err_response(
            ApiError::new(400, "MODELS_DIR_REQUIRED", "尚未配置模型存放目录，请传入 targetDir")
                .with_action("指定模型存放目录后重试"),
        );
    }
    if !std::path::Path::new(target_dir.trim()).is_absolute() {
        return err_response(ApiError::new(
            400,
            "RELATIVE_PATH_NOT_ALLOWED",
            "模型存放目录必须为绝对路径",
        ));
    }
    let ids = req.model_ids.unwrap_or_else(|| vec![MODEL_FUN_ASR_NANO.to_string()]);
    for id in &ids {
        if id != MODEL_FUN_ASR_NANO && id != MODEL_SENSEVOICE_SMALL {
            return err_response(ApiError::new(400, "INVALID_MODEL_ID", format!("未知模型 ID: {}", id)));
        }
    }
    write_audit_log("POST /v1/models/download", &format!("models={:?}", ids));
    match state.start_model_download(&ctx.app, target_dir, ids.clone()).await {
        Ok(()) => ok_response(&mode, json!({ "started": true, "modelIds": ids }), Vec::new()),
        Err(e) => err_response(ApiError::new(500, "DOWNLOAD_START_FAILED", e)),
    }
}

async fn load_model_handler(AxumState(ctx): AxumState<ApiCtx>, headers: HeaderMap) -> Response {
    let mode = match authorize(&ctx, &headers, false).await {
        Ok(m) => m,
        Err(e) => return err_response(e),
    };
    write_audit_log("POST /v1/models/load", "ok");
    let state = ctx.app.state::<AppState>();
    match state.ensure_models_loaded(&ctx.app).await {
        Ok(_) => {
            let model_state = state.model_state.lock().await.clone();
            ok_response(&mode, json!({ "loaded": true, "lifecycle": model_state }), Vec::new())
        }
        Err(e) => err_response(ApiError::new(500, "MODEL_LOAD_FAILED", e)),
    }
}

async fn pause_model_download_handler(AxumState(ctx): AxumState<ApiCtx>, headers: HeaderMap) -> Response {
    let mode = match authorize(&ctx, &headers, false).await {
        Ok(m) => m,
        Err(e) => return err_response(e),
    };
    write_audit_log("POST /v1/models/download/pause", "ok");
    let state = ctx.app.state::<AppState>();
    state.pause_model_download(&ctx.app).await;
    ok_response(&mode, json!({ "paused": true }), Vec::new())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConfigQuery {
    task_id: Option<String>,
}

async fn get_config_handler(
    AxumState(ctx): AxumState<ApiCtx>,
    headers: HeaderMap,
    Query(q): Query<ConfigQuery>,
) -> Response {
    let mode = match authorize(&ctx, &headers, false).await {
        Ok(m) => m,
        Err(e) => return err_response(e),
    };
    let state = ctx.app.state::<AppState>();
    let cfg = state.config.lock().await.get();
    let res = if q.task_id.as_deref().map(|s| !s.trim().is_empty()).unwrap_or(false) {
        let db = state.db.lock().await;
        get_config_payload(&cfg, Some(&db), q.task_id.as_deref())
    } else {
        get_config_payload(&cfg, None, None)
    };
    match res {
        Ok(v) => ok_response(&mode, v, Vec::new()),
        Err(e) => err_response(e),
    }
}

async fn update_config_handler(
    AxumState(ctx): AxumState<ApiCtx>,
    headers: HeaderMap,
    Json(patch): Json<ConfigPatch>,
) -> Response {
    let mode = match authorize(&ctx, &headers, false).await {
        Ok(m) => m,
        Err(e) => return err_response(e),
    };
    write_audit_log("PATCH /v1/config", "ok");
    match update_config_core(&ctx.app, patch).await {
        Ok(v) => ok_response(&mode, v, Vec::new()),
        Err(e) => err_response(e),
    }
}

async fn update_rules_handler(
    AxumState(ctx): AxumState<ApiCtx>,
    headers: HeaderMap,
    Json(patch): Json<RulesPatch>,
) -> Response {
    let mode = match authorize(&ctx, &headers, false).await {
        Ok(m) => m,
        Err(e) => return err_response(e),
    };
    write_audit_log("PATCH /v1/rules", &format!("task={:?}", patch.task_id));
    match update_rules_core(&ctx.app, patch).await {
        Ok(v) => ok_response(&mode, v, Vec::new()),
        Err(e) => err_response(e),
    }
}

fn build_router(ctx: ApiCtx) -> Router {
    Router::new()
        .route("/v1/health", get(health_handler))
        .route("/v1/status", get(status_handler))
        .route("/v1/preflight", post(preflight_handler))
        .route("/v1/config", get(get_config_handler).patch(update_config_handler))
        .route("/v1/tasks", get(list_tasks_handler).post(create_tasks_handler))
        .route("/v1/tasks/export-batch", post(export_batch_handler))
        .route("/v1/tasks/:task_id", get(get_task_handler).delete(delete_task_handler))
        .route("/v1/tasks/:task_id/wait", get(wait_task_handler))
        .route("/v1/tasks/:task_id/control", post(control_task_handler))
        .route("/v1/tasks/:task_id/transcript", get(transcript_handler))
        .route("/v1/tasks/:task_id/segments", patch(update_segments_handler))
        .route("/v1/tasks/:task_id/export", post(export_handler))
        .route("/v1/queue/control", post(queue_control_handler))
        .route("/v1/queue/reorder", post(reorder_queue_handler))
        .route("/v1/events", get(events_sse_handler))
        .route("/v1/search", get(search_handler))
        .route("/v1/models/load", post(load_model_handler))
        .route("/v1/models/switch", post(switch_model_handler))
        .route("/v1/models/release", post(release_vram_handler))
        .route("/v1/models/download", post(download_model_handler))
        .route("/v1/models/download/pause", post(pause_model_download_handler))
        .route("/v1/rules", get(get_config_handler).patch(update_rules_handler))
        .with_state(ctx)
}

pub async fn start_api_server(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    {
        let rt = state.runtime_info.lock().await;
        if rt.running {
            return Ok(());
        }
    }

    let cfg = state.config.lock().await.get();
    let desired_port = cfg.ai_control.fixed_port.unwrap_or(0);
    let mut warning = None;
    let listener = match TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], desired_port))).await {
        Ok(l) => l,
        Err(e) if desired_port != 0 => {
            warning = Some(format!("固定端口 {} 被占用，已自动切换为动态端口", desired_port));
            TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))
                .await
                .map_err(|e2| format!("绑定本地 API 端口失败: {} / {}", e, e2))?
        }
        Err(e) => return Err(format!("绑定本地 API 端口失败: {}", e)),
    };

    let bound_port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let token = generate_token();
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();

    let info_snapshot = {
        let mut rt = state.runtime_info.lock().await;
        rt.port = bound_port;
        rt.token = token;
        rt.running = true;
        rt.warning = warning;
        rt.clone()
    };
    *state.api_shutdown_tx.lock().await = Some(shutdown_tx);
    write_runtime_file(&info_snapshot, cfg.ai_control.allow_destructive)?;

    let router = build_router(ApiCtx { app: app.clone() });
    let instance_id = info_snapshot.instance_id.clone();
    let app_done = app.clone();
    tauri::async_runtime::spawn(async move {
        let _ = axum::serve(listener, router)
            .with_graceful_shutdown(async move {
                let _ = shutdown_rx.await;
            })
            .await;
        remove_runtime_file_if_owned(&instance_id);
        let st = app_done.state::<AppState>();
        let mut rt = st.runtime_info.lock().await;
        rt.running = false;
        rt.port = 0;
    });

    Ok(())
}

pub async fn stop_api_server(app: &AppHandle) {
    let state = app.state::<AppState>();
    let instance_id = state.runtime_info.lock().await.instance_id.clone();
    if let Some(tx) = state.api_shutdown_tx.lock().await.take() {
        let _ = tx.send(());
    }
    remove_runtime_file_if_owned(&instance_id);
    let mut rt = state.runtime_info.lock().await;
    rt.running = false;
    rt.port = 0;
    rt.warning = None;
}

pub async fn reset_api_token(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    let cfg = state.config.lock().await.get();
    let mut rt = state.runtime_info.lock().await;
    rt.token = generate_token();
    let info = rt.clone();
    drop(rt);
    if info.running {
        write_runtime_file(&info, cfg.ai_control.allow_destructive)?;
    }
    write_audit_log("TOKEN_RESET", "ok");
    Ok(())
}

pub async fn refresh_runtime_permissions(app: &AppHandle) {
    let state = app.state::<AppState>();
    let cfg = state.config.lock().await.get();
    let rt = state.runtime_info.lock().await.clone();
    if rt.running {
        let _ = write_runtime_file(&rt, cfg.ai_control.allow_destructive);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_header_and_constant_time_token_checks() {
        assert!(is_allowed_host_header("127.0.0.1:51234", 51234));
        assert!(is_allowed_host_header("localhost:51234", 51234));
        assert!(is_allowed_host_header("127.0.0.1", 51234));
        assert!(!is_allowed_host_header("evil.com", 51234));
        assert!(!is_allowed_host_header("127.0.0.1:9999", 51234));
        assert!(constant_time_eq("abc123", "abc123"));
        assert!(!constant_time_eq("abc123", "abc124"));
        assert!(!constant_time_eq("abc", "abcd"));
    }

    #[test]
    fn token_generation_produces_64_hex_chars() {
        let t1 = generate_token();
        let t2 = generate_token();
        assert_eq!(t1.len(), 64);
        assert_eq!(t2.len(), 64);
        assert_ne!(t1, t2);
        assert!(t1.chars().all(|c| c.is_ascii_hexdigit()));
    }
}
