use crate::config::ConfigManager;
use crate::db::{compute_paragraph_idx, now_ms, Database, SegmentRecord, TaskRecord};
use crate::export::auto_save_task;
use crate::filler::FillerOptions;
use crate::media::{cleanup_cache, compute_waveform_bins, extract_audio_wav, probe_media, AudioExtractError};
use crate::paths::cache_dir;
use crate::preflight::{check_models, resolve_ffmpeg, run_preflight, ASR_REPO_ID, VAD_REPO_ID};
use crate::worker::{WorkerClient, WorkerStreamItem};
use serde::Serialize;
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_notification::NotificationExt;
use tokio::sync::{mpsc, Mutex};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelLifecycleState {
    pub status: String, // "idle" | "loading" | "ready" | "downloading" | "unloading" | "error"
    pub message: String,
    pub vram_allocated_mb: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadProgressPayload {
    pub repo: String,
    pub repo_index: usize,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub percent: f64,
    pub status: String, // "downloading" | "done" | "paused" | "error"
    pub message: String,
}

pub struct AppState {
    pub config: Arc<Mutex<ConfigManager>>,
    pub db: Arc<Mutex<Database>>,
    pub worker: Arc<Mutex<Option<Arc<WorkerClient>>>>,
    pub model_state: Arc<Mutex<ModelLifecycleState>>,
    pub last_used: Arc<Mutex<Instant>>,
    pub active_task_id: Arc<Mutex<Option<String>>>,
    pub audio_cancel_tx: Arc<Mutex<Option<(String, tokio::sync::oneshot::Sender<()>)>>>,
    pub queue_busy: Arc<Mutex<bool>>,
    pub download_active: Arc<Mutex<bool>>,
}

impl AppState {
    pub fn new(config: ConfigManager, db: Database) -> Self {
        Self {
            config: Arc::new(Mutex::new(config)),
            db: Arc::new(Mutex::new(db)),
            worker: Arc::new(Mutex::new(None)),
            model_state: Arc::new(Mutex::new(ModelLifecycleState {
                status: "idle".to_string(),
                message: "待机 · 显存已释放".to_string(),
                vram_allocated_mb: 0,
            })),
            last_used: Arc::new(Mutex::new(Instant::now())),
            active_task_id: Arc::new(Mutex::new(None)),
            audio_cancel_tx: Arc::new(Mutex::new(None)),
            queue_busy: Arc::new(Mutex::new(false)),
            download_active: Arc::new(Mutex::new(false)),
        }
    }

    pub async fn abort_active_task(&self, task_id: &str) {
        {
            let mut guard = self.audio_cancel_tx.lock().await;
            if let Some((tid, _)) = guard.as_ref() {
                if tid == task_id {
                    if let Some((_, tx)) = guard.take() {
                        let _ = tx.send(());
                    }
                }
            }
        }
        if self.active_task_id.lock().await.as_deref() == Some(task_id) {
            if let Some(w) = self.worker.lock().await.clone() {
                let _ = w.call("cancel", json!({ "task_id": task_id })).await;
            }
        }
    }

    pub async fn emit_model_state(&self, app: &AppHandle, status: &str, message: &str, vram_mb: u64) {
        let state = ModelLifecycleState {
            status: status.to_string(),
            message: message.to_string(),
            vram_allocated_mb: vram_mb,
        };
        *self.model_state.lock().await = state.clone();
        let _ = app.emit("model-state", state);
    }

    pub async fn touch_last_used(&self) {
        *self.last_used.lock().await = Instant::now();
    }

    pub async fn shutdown_worker(&self, app: &AppHandle, reason: &str) {
        self.emit_model_state(app, "unloading", "正在释放显存…", 0).await;

        let active_id = self.active_task_id.lock().await.clone();
        if let Some(tid) = active_id {
            self.abort_active_task(&tid).await;
            let db = self.db.lock().await;
            if let Ok(Some(task)) = db.get_task(&tid) {
                if task.state != "cancel" && task.state != "done" {
                    let _ = db.update_task_state(&tid, "paused", None, None);
                    let _ = app.emit("task-updated", json!({ "taskId": tid, "state": "paused" }));
                }
            }
        }

        let taken = self.worker.lock().await.take();
        if let Some(worker) = taken {
            worker.shutdown().await;
        }
        *self.download_active.lock().await = false;
        self.emit_model_state(app, "idle", reason, 0).await;
    }

    pub async fn ensure_models_loaded(&self, app: &AppHandle) -> Result<Arc<WorkerClient>, String> {
        {
            let guard = self.worker.lock().await;
            if let Some(w) = guard.as_ref() {
                if w.is_alive().await && self.model_state.lock().await.status == "ready" {
                    return Ok(Arc::clone(w));
                }
            }
        }

        let cfg = {
            let mut cm = self.config.lock().await;
            cm.reload_if_changed(false).config
        };

        let report = tauri::async_runtime::spawn_blocking(move || run_preflight(&cfg))
            .await
            .map_err(|e| format!("环境探测异常: {}", e))?;

        if !report.all_ok {
            return Err("环境体检未全部通过，请先修复缺失依赖。".to_string());
        }
        if !report.models.ready {
            return Err("模型权重尚未就绪，请先下载或选择已有模型目录。".to_string());
        }
        let Some(python_exe) = report.tools.python_path.clone() else {
            return Err("未找到可用的 Python 解释器。".to_string());
        };
        let Some(asr_dir) = report.models.asr_dir.clone() else {
            return Err("未找到 Fun-ASR-Nano-2512 模型目录。".to_string());
        };
        let Some(vad_dir) = report.models.vad_dir.clone() else {
            return Err("未找到 fsmn-vad 模型目录。".to_string());
        };

        self.emit_model_state(app, "loading", "正在加载模型…", 0).await;

        let script = WorkerClient::locate_worker_script(app)?;
        let (event_tx, event_rx) = mpsc::unbounded_channel();
        let worker = match WorkerClient::spawn(&python_exe, &script, event_tx).await {
            Ok(w) => Arc::new(w),
            Err(err) => {
                self.emit_model_state(app, "error", &err, 0).await;
                return Err(err);
            }
        };

        spawn_event_pump(app.clone(), event_rx);

        // Ping handshake (accommodates cold-start ML module pre-imports in worker)
        if let Err(err) = worker
            .call_with_timeout("ping", json!({}), Duration::from_secs(60))
            .await
        {
            worker.shutdown().await;
            let msg = format!("Worker 握手失败：{}", err.message);
            self.emit_model_state(app, "error", &msg, 0).await;
            return Err(msg);
        }

        // Load models
        let load_res = worker
            .call_with_timeout(
                "load_models",
                json!({
                    "asr_repo_dir": asr_dir,
                    "vad_repo_dir": vad_dir,
                    "device": "cuda:0"
                }),
                Duration::from_secs(180),
            )
            .await;

        match load_res {
            Ok(val) => {
                let vram_mb = val
                    .get("vram_allocated_mb")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                *self.worker.lock().await = Some(Arc::clone(&worker));
                self.touch_last_used().await;
                self.emit_model_state(app, "ready", "Fun-ASR-Nano-2512 就绪 · CUDA", vram_mb)
                    .await;
                Ok(worker)
            }
            Err(err) => {
                worker.shutdown().await;
                let msg = format!("模型加载失败：{}", err.message);
                self.emit_model_state(app, "error", &msg, 0).await;
                Err(msg)
            }
        }
    }

    pub async fn start_model_download(&self, app: &AppHandle, target_dir: String) -> Result<(), String> {
        let dir = target_dir.trim().to_string();
        if dir.is_empty() {
            return Err("请先选择模型保存目录。".to_string());
        }

        // Stop existing worker if running to avoid concurrent downloads
        if self.worker.lock().await.is_some() {
            self.shutdown_worker(app, "准备下载模型…").await;
        }

        let cfg = {
            let mut cm = self.config.lock().await;
            cm.reload_if_changed(false).config
        };
        let report = tauri::async_runtime::spawn_blocking(move || run_preflight(&cfg))
            .await
            .map_err(|e| format!("环境探测异常: {}", e))?;

        if !report.all_ok {
            return Err("请先确保 5 项环境体检全部通过后再下载模型。".to_string());
        }
        let Some(python_exe) = report.tools.python_path else {
            return Err("未找到可用的 Python 解释器。".to_string());
        };

        let script = WorkerClient::locate_worker_script(app)?;
        let (event_tx, event_rx) = mpsc::unbounded_channel();
        let worker = Arc::new(WorkerClient::spawn(&python_exe, &script, event_tx).await?);
        spawn_event_pump(app.clone(), event_rx);

        *self.worker.lock().await = Some(Arc::clone(&worker));
        *self.download_active.lock().await = true;
        self.emit_model_state(app, "downloading", "正在下载模型权重…", 0).await;

        let app_clone = app.clone();
        let target_clone = dir.clone();
        tauri::async_runtime::spawn(async move {
            let res = worker
                .call(
                    "download_models",
                    json!({
                        "models_dir": target_clone,
                        "repos": [ASR_REPO_ID, VAD_REPO_ID]
                    }),
                )
                .await;

            let state = app_clone.state::<AppState>();
            *state.download_active.lock().await = false;

            match res {
                Ok(_) => {
                    // Save chosen modelsDir into config.json
                    {
                        let mut cm = state.config.lock().await;
                        let mut next = cm.get();
                        next.models_dir = target_clone.clone();
                        let _ = cm.save(next.clone());
                        let _ = app_clone.emit("config-updated", next);
                    }
                    let _ = app_clone.emit(
                        "download-finished",
                        json!({ "ok": true, "modelsDir": target_clone }),
                    );
                }
                Err(err) => {
                    let cancelled = err.code == "CANCELLED";
                    let _ = app_clone.emit(
                        "download-finished",
                        json!({
                            "ok": false,
                            "cancelled": cancelled,
                            "message": err.message
                        }),
                    );
                }
            }

            // Shut down download worker cleanly so memory/handles are freed
            if let Some(w) = state.worker.lock().await.take() {
                w.shutdown().await;
            }
            state
                .emit_model_state(&app_clone, "idle", "待机 · 显存已释放", 0)
                .await;
        });

        Ok(())
    }

    pub async fn pause_model_download(&self, app: &AppHandle) {
        if *self.download_active.lock().await {
            if let Some(w) = self.worker.lock().await.take() {
                let _ = w.call("cancel", json!({})).await;
                w.shutdown().await;
            }
            *self.download_active.lock().await = false;
            self.emit_model_state(app, "idle", "下载已暂停", 0).await;
        }
    }
}

fn spawn_event_pump(app: AppHandle, mut rx: mpsc::UnboundedReceiver<WorkerStreamItem>) {
    tauri::async_runtime::spawn(async move {
        let mut last_para_chars: usize = 0;
        while let Some(item) = rx.recv().await {
            let ev = match item {
                WorkerStreamItem::Flush(tx) => {
                    let _ = tx.send(());
                    continue;
                }
                WorkerStreamItem::Event(ev) => ev,
            };
            let state = app.state::<AppState>();
            match ev.event.as_str() {
                "asr_batch" => {
                    if let Some(tid) = ev.task_id.clone() {
                        let oom_fallback = ev
                            .data
                            .get("oom_fallback")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false);
                        let items_raw = ev
                            .data
                            .get("items")
                            .and_then(|v| v.as_array())
                            .cloned()
                            .unwrap_or_default();

                        let mut db = state.db.lock().await;
                        let Some(task_row) = db.get_task(&tid).ok().flatten() else {
                            continue;
                        };
                        if matches!(task_row.state.as_str(), "cancel" | "done") {
                            continue;
                        }
                        let (mut prev_end, mut prev_para, mut prev_text) = match db.get_last_segment_info(&tid) {
                            Ok(Some((_, e, p, t))) => {
                                last_para_chars = db.paragraph_char_len(&tid, p).unwrap_or(0);
                                (Some(e), p, t)
                            }
                            _ => {
                                last_para_chars = 0;
                                (None, 0, String::new())
                            }
                        };

                        let mut batch_records = Vec::new();
                        for raw in items_raw {
                            let idx = raw.get("idx").and_then(|v| v.as_i64()).unwrap_or(0);
                            let start_ms = raw.get("start_ms").and_then(|v| v.as_i64()).unwrap_or(0);
                            let end_ms = raw.get("end_ms").and_then(|v| v.as_i64()).unwrap_or(0);
                            let text = raw.get("text").and_then(|v| v.as_str()).unwrap_or("").to_string();
                            let p_idx = compute_paragraph_idx(
                                prev_end,
                                prev_para,
                                last_para_chars,
                                &prev_text,
                                start_ms,
                            );
                            if p_idx != prev_para {
                                last_para_chars = 0;
                            }
                            last_para_chars += text.chars().count();
                            prev_end = Some(end_ms);
                            prev_para = p_idx;
                            prev_text = text.clone();

                            batch_records.push(SegmentRecord {
                                idx,
                                start_ms,
                                end_ms,
                                paragraph_idx: p_idx,
                                raw_text: text.clone(),
                                edited_text: text,
                            });
                        }

                        let elapsed_ms = db
                            .get_task(&tid)
                            .ok()
                            .flatten()
                            .map(|t| t.elapsed_ms)
                            .unwrap_or(0);
                        let done = db
                            .insert_segments_batch(&tid, &batch_records, elapsed_ms)
                            .unwrap_or(0);
                        drop(db);

                        state.touch_last_used().await;
                        let _ = app.emit(
                            "task-asr-batch",
                            json!({
                                "taskId": tid,
                                "items": batch_records,
                                "doneSegments": done,
                                "oomFallback": oom_fallback
                            }),
                        );
                    }
                }
                "download_progress" => {
                    let repo = ev.data.get("repo").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let repo_index = if repo == VAD_REPO_ID { 1 } else { 0 };
                    let payload = DownloadProgressPayload {
                        repo,
                        repo_index,
                        downloaded_bytes: ev.data.get("downloaded_bytes").and_then(|v| v.as_u64()).unwrap_or(0),
                        total_bytes: ev.data.get("total_bytes").and_then(|v| v.as_u64()).unwrap_or(0),
                        percent: ev.data.get("percent").and_then(|v| v.as_f64()).unwrap_or(0.0),
                        status: "downloading".to_string(),
                        message: String::new(),
                    };
                    let _ = app.emit("download-progress", payload);
                }
                "download_done" => {
                    let repo = ev.data.get("repo").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let repo_index = if repo == VAD_REPO_ID { 1 } else { 0 };
                    let payload = DownloadProgressPayload {
                        repo,
                        repo_index,
                        downloaded_bytes: 0,
                        total_bytes: 0,
                        percent: 100.0,
                        status: "done".to_string(),
                        message: "已完成".to_string(),
                    };
                    let _ = app.emit("download-progress", payload);
                }
                _ => {}
            }
        }
    });
}

pub fn trigger_queue_runner(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        {
            let mut busy = state.queue_busy.lock().await;
            if *busy {
                return;
            }
            *busy = true;
        }

        loop {
            if *state.download_active.lock().await {
                break;
            }
            let next_task = {
                let db = state.db.lock().await;
                db.next_waiting_task().ok().flatten()
            };
            let Some(task) = next_task else {
                break;
            };

            let _ = run_single_task(&app, task).await;
        }

        *state.active_task_id.lock().await = None;
        *state.queue_busy.lock().await = false;
    });
}

async fn run_single_task(app: &AppHandle, task: TaskRecord) -> Result<(), String> {
    let state = app.state::<AppState>();
    let task_id = task.id.clone();
    *state.active_task_id.lock().await = Some(task_id.clone());

    let started = Instant::now();
    let base_elapsed = task.elapsed_ms;

    let cfg = {
        let mut cm = state.config.lock().await;
        cm.reload_if_changed(false).config
    };

    // Resolve FFmpeg
    let (ffmpeg_opt, _) = resolve_ffmpeg(&cfg.ffmpeg_path);
    let Some(ffmpeg_exe) = ffmpeg_opt else {
        fail_task(app, &task_id, "ENV_ERROR", "未检测到可用的 FFmpeg 工具，请先在环境体检中修复。").await;
        return Err("ffmpeg missing".to_string());
    };

    // Determine cache directory (reuse parent cache on hotword rerun if valid)
    let task_cache_dir = task
        .cache_dir
        .as_ref()
        .map(PathBuf::from)
        .unwrap_or_else(|| cache_dir().join(&task_id));
    let wav_path = task_cache_dir.join("audio.wav");
    let vad_path = task_cache_dir.join("vad.json");

    // Stage 1: Probe & extract audio if not cached
    if !wav_path.is_file() {
        {
            let db = state.db.lock().await;
            let _ = db.update_task_state(&task_id, "audio", None, None);
        }
        let _ = app.emit("task-updated", json!({ "taskId": task_id, "state": "audio", "progress": 0 }));

        let src = PathBuf::from(&task.source_path);
        let probe = probe_media(&ffmpeg_exe, &src);
        let duration_ms = match probe {
            Ok(p) => {
                if !p.has_audio {
                    fail_task(app, &task_id, "AUDIO_DECODE_ERROR", "该媒体文件不包含音轨，无法转写。").await;
                    return Err("no audio track".to_string());
                }
                if p.duration_ms > 0 { p.duration_ms } else { task.duration_ms }
            }
            Err(e) => {
                fail_task(app, &task_id, "AUDIO_DECODE_ERROR", &e).await;
                return Err(e);
            }
        };

        let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel();
        {
            *state.audio_cancel_tx.lock().await = Some((task_id.clone(), cancel_tx));
        }
        if current_state_is_stopped_or_missing(app, &task_id).await {
            let mut guard = state.audio_cancel_tx.lock().await;
            if guard.as_ref().map(|(tid, _)| tid.as_str()) == Some(task_id.as_str()) {
                guard.take();
            }
            return Ok(());
        }

        let app_prog = app.clone();
        let tid_prog = task_id.clone();
        let extract_res = extract_audio_wav(&ffmpeg_exe, &src, &wav_path, duration_ms, cancel_rx, move |pct| {
            let _ = app_prog.emit(
                "task-progress",
                json!({ "taskId": tid_prog, "state": "audio", "progress": pct }),
            );
        })
        .await;

        {
            let mut guard = state.audio_cancel_tx.lock().await;
            if guard.as_ref().map(|(tid, _)| tid.as_str()) == Some(task_id.as_str()) {
                guard.take();
            }
        }

        match extract_res {
            Ok(()) => {}
            Err(AudioExtractError::Cancelled) => return Ok(()),
            Err(AudioExtractError::Failed(err)) => {
                if !current_state_is_stopped_or_missing(app, &task_id).await {
                    fail_task(app, &task_id, "AUDIO_DECODE_ERROR", &err).await;
                }
                return Err(err);
            }
        }

        if current_state_is_stopped_or_missing(app, &task_id).await {
            return Ok(());
        }

        let wf = compute_waveform_bins(&wav_path, 150);
        let cache_str = task_cache_dir.to_string_lossy().to_string();
        {
            let db = state.db.lock().await;
            let _ = db.update_task_waveform_and_cache(&task_id, duration_ms, &wf, &cache_str);
        }
        let _ = app.emit(
            "task-progress",
            json!({ "taskId": task_id, "state": "audio", "progress": 100 }),
        );
        let _ = app.emit(
            "task-waveform",
            json!({ "taskId": task_id, "durationMs": duration_ms, "waveform": wf }),
        );
    }

    // Ensure Worker & models ready
    let worker = match state.ensure_models_loaded(app).await {
        Ok(w) => w,
        Err(err) => {
            let db = state.db.lock().await;
            let _ = db.update_task_state(&task_id, "paused", Some("ENV_ERROR"), Some(&err));
            let _ = app.emit(
                "task-updated",
                json!({ "taskId": task_id, "state": "paused", "errorMessage": err }),
            );
            return Err(err);
        }
    };

    // Check if paused/cancelled/deleted while loading model
    if current_state_is_stopped_or_missing(app, &task_id).await {
        return Ok(());
    }

    // Stage 2: VAD segmentation (reuse cached vad.json if present)
    let segments: Vec<[i64; 2]> = if vad_path.is_file() {
        let content = std::fs::read_to_string(&vad_path).unwrap_or_default();
        let parsed: Vec<[i64; 2]> = serde_json::from_str(&content).unwrap_or_default();
        if !parsed.is_empty() {
            let db = state.db.lock().await;
            let _ = db.update_task_total_segments(&task_id, parsed.len() as i64);
            let _ = db.update_task_state(&task_id, "asr", None, None);
            let _ = app.emit(
                "task-vad-done",
                json!({ "taskId": task_id, "totalSegments": parsed.len() }),
            );
        }
        parsed
    } else {
        {
            let db = state.db.lock().await;
            let _ = db.update_task_state(&task_id, "vad", None, None);
        }
        let _ = app.emit("task-updated", json!({ "taskId": task_id, "state": "vad", "progress": 0 }));

        let vad_val = match worker
            .call(
                "run_vad",
                json!({
                    "task_id": task_id,
                    "wav_path": wav_path.to_string_lossy().to_string(),
                    "max_single_segment_ms": 30000
                }),
            )
            .await
        {
            Ok(v) => v,
            Err(err) => {
                if err.code == "CANCELLED" {
                    return Ok(());
                }
                fail_task(app, &task_id, &err.code, &err.message).await;
                return Err(err.message);
            }
        };

        if current_state_is_stopped_or_missing(app, &task_id).await {
            return Ok(());
        }

        let parsed: Vec<[i64; 2]> = vad_val
            .get("segments")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();

        if let Some(parent) = vad_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json_str) = serde_json::to_string(&parsed) {
            let _ = std::fs::write(&vad_path, json_str);
        }

        if !parsed.is_empty() {
            let db = state.db.lock().await;
            let _ = db.update_task_total_segments(&task_id, parsed.len() as i64);
            let _ = db.update_task_state(&task_id, "asr", None, None);
            let _ = app.emit(
                "task-vad-done",
                json!({ "taskId": task_id, "totalSegments": parsed.len() }),
            );
        }

        parsed
    };

    if current_state_is_stopped_or_missing(app, &task_id).await {
        return Ok(());
    }

    if segments.is_empty() {
        let elapsed_ms = base_elapsed + started.elapsed().as_millis() as i64;
        let db = state.db.lock().await;
        let _ = db.update_task_elapsed(&task_id, elapsed_ms);
        let _ = db.update_task_state(&task_id, "done", Some("NO_SPEECH_DETECTED"), Some("未检测到有效人声"));
        let _ = db.set_task_archived(&task_id, true);
        let _ = app.emit(
            "task-completed",
            json!({
                "taskId": task_id,
                "elapsedMs": elapsed_ms,
                "noSpeech": true,
                "archived": true,
                "savedPaths": []
            }),
        );
        return Ok(());
    }

    // Resume from next missing segment index
    let start_index = {
        let db = state.db.lock().await;
        db.get_last_segment_info(&task_id)
            .ok()
            .flatten()
            .map(|(idx, _, _, _)| (idx + 1) as usize)
            .unwrap_or(0)
    };

    let hotwords = task
        .hotwords
        .clone()
        .unwrap_or_else(|| cfg.global_hotword_list());

    // Stage 3: Batched streaming ASR
    let asr_res = worker
        .call(
            "run_asr",
            json!({
                "task_id": task_id,
                "wav_path": wav_path.to_string_lossy().to_string(),
                "segments": segments,
                "start_index": start_index,
                "batch_size": cfg.batch_size(),
                "language": "中文",
                "itn": true,
                "hotwords": hotwords
            }),
        )
        .await;

    // Guarantee all queued asr_batch events are persisted to SQLite before reading/saving/archiving
    worker.flush_events().await;

    let elapsed_ms = base_elapsed + started.elapsed().as_millis() as i64;

    match asr_res {
        Ok(_) => {
            if current_state_is_stopped_or_missing(app, &task_id).await {
                return Ok(());
            }
            let mut saved_paths = Vec::new();
            let segs = {
                let db = state.db.lock().await;
                let _ = db.update_task_elapsed(&task_id, elapsed_ms);
                let _ = db.update_task_state(&task_id, "done", None, None);
                let _ = db.set_task_archived(&task_id, true);
                db.get_segments(&task_id).unwrap_or_default()
            };

            if cfg.auto_save && !cfg.auto_save_formats.is_empty() && !segs.is_empty() {
                let filler_opts = FillerOptions::from_config(&cfg);
                if let Ok(paths) = auto_save_task(
                    &task.source_dir,
                    &cfg.save_mode,
                    &cfg.output_dir,
                    &task.file_name,
                    &segs,
                    &cfg.auto_save_formats,
                    &filler_opts,
                ) {
                    let db = state.db.lock().await;
                    let _ = db.update_task_saved_paths(&task_id, &paths);
                    saved_paths = paths;
                }
            }

            state.touch_last_used().await;
            let _ = app.emit(
                "task-completed",
                json!({
                    "taskId": task_id,
                    "elapsedMs": elapsed_ms,
                    "noSpeech": false,
                    "archived": true,
                    "savedPaths": saved_paths
                }),
            );

            // Best-effort Windows Toast notification when window unfocused or hidden
            if let Some(win) = app.get_webview_window("main") {
                let focused = win.is_focused().unwrap_or(true);
                let visible = win.is_visible().unwrap_or(true);
                if !focused || !visible {
                    let _ = app
                        .notification()
                        .builder()
                        .title("声印 · 转录完成")
                        .body(&task.file_name)
                        .show();
                }
            }

            // Cleanup stale caches opportunistically
            let root = cache_dir();
            tauri::async_runtime::spawn_blocking(move || cleanup_cache(&root));
            Ok(())
        }
        Err(err) => {
            let db = state.db.lock().await;
            let Some(existing) = db.get_task(&task_id).ok().flatten() else {
                return Ok(());
            };
            let _ = db.update_task_elapsed(&task_id, elapsed_ms);
            if err.code == "CANCELLED" {
                if existing.state != "cancel" && existing.state != "paused" {
                    let _ = db.update_task_state(&task_id, "paused", None, None);
                    let _ = app.emit(
                        "task-updated",
                        json!({ "taskId": task_id, "state": "paused", "elapsedMs": elapsed_ms }),
                    );
                }
                Ok(())
            } else if existing.state == "cancel" || existing.state == "paused" {
                Ok(())
            } else {
                let _ = db.update_task_state(&task_id, "error", Some(&err.code), Some(&err.message));
                let _ = app.emit(
                    "task-updated",
                    json!({
                        "taskId": task_id,
                        "state": "error",
                        "errorCode": err.code,
                        "errorMessage": err.message,
                        "elapsedMs": elapsed_ms
                    }),
                );
                Err(err.message)
            }
        }
    }
}

async fn fail_task(app: &AppHandle, task_id: &str, code: &str, message: &str) {
    let state = app.state::<AppState>();
    let db = state.db.lock().await;
    let _ = db.update_task_state(task_id, "error", Some(code), Some(message));
    let _ = app.emit(
        "task-updated",
        json!({
            "taskId": task_id,
            "state": "error",
            "errorCode": code,
            "errorMessage": message
        }),
    );
}

async fn current_state_is_stopped_or_missing(app: &AppHandle, task_id: &str) -> bool {
    let state = app.state::<AppState>();
    let db = state.db.lock().await;
    match db.get_task(task_id).ok().flatten().map(|t| t.state) {
        None => true,
        Some(s) => matches!(s.as_str(), "paused" | "cancel" | "error" | "done"),
    }
}

pub fn spawn_background_monitors(app: AppHandle) {
    // 1. GPU telemetry poller (1s when busy, 2s when idle)
    let app_gpu = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            let state = app_gpu.state::<AppState>();
            let busy = *state.queue_busy.lock().await;
            let gpu = tauri::async_runtime::spawn_blocking(crate::preflight::query_gpu)
                .await
                .ok();
            if let Some(telemetry) = gpu {
                let _ = app_gpu.emit("gpu-telemetry", telemetry);
            }
            tokio::time::sleep(Duration::from_secs(if busy { 1 } else { 2 })).await;
        }
    });

    // 2. Idle auto-unload watcher
    let app_idle = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(15)).await;
            let state = app_idle.state::<AppState>();
            let model_status = state.model_state.lock().await.status.clone();
            let busy = *state.queue_busy.lock().await;
            let downloading = *state.download_active.lock().await;
            if model_status != "ready" || busy || downloading {
                continue;
            }
            let idle_min = state.config.lock().await.get().idle_unload_minutes;
            let Some(minutes) = idle_min else {
                continue;
            };
            let elapsed = state.last_used.lock().await.elapsed();
            if elapsed >= Duration::from_secs((minutes as u64) * 60) {
                state.shutdown_worker(&app_idle, "闲置超时 · 显存已自动释放").await;
            }
        }
    });
}

pub fn make_task_id() -> String {
    let ts = now_ms();
    let short = uuid::Uuid::new_v4().simple().to_string();
    format!("t_{}_{}", ts, &short[..6])
}

pub fn check_models_ready(models_dir: &str) -> bool {
    check_models(models_dir).0.ready
}
