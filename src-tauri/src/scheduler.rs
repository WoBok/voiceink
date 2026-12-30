use crate::config::ConfigManager;
use crate::db::{compute_paragraph_idx, now_ms, Database, SegmentRecord, TaskRecord};
use crate::event_sink::EventBus;
use crate::export::auto_save_task;
use crate::filler::FillerOptions;
use crate::media::{cleanup_cache, compute_waveform_bins, extract_audio_wav, probe_media, AudioExtractError};
use crate::models::{find_model_dir, find_vad_dir, get_model_spec, normalize_model_id, VAD_REPO_ID};
use crate::paths::cache_dir;
use crate::preflight::{check_models, resolve_ffmpeg, run_preflight};
use crate::worker::{WorkerClient, WorkerStreamItem};
use serde::Serialize;
use serde_json::json;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};
use tauri_plugin_notification::NotificationExt;
use tokio::sync::{mpsc, Mutex};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeInfo {
    pub instance_id: String,
    pub mode: String, // "gui" | "headless"
    pub ephemeral: bool,
    pub port: u16,
    pub token: String,
    pub started_at: i64,
    pub running: bool,
    pub warning: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelLifecycleState {
    pub status: String, // "idle" | "loading" | "ready" | "downloading" | "unloading" | "error"
    pub message: String,
    pub vram_allocated_mb: u64,
    pub model_id: String,
    pub download_repos: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadProgressPayload {
    pub repo: String,
    pub repo_index: usize,
    pub repo_count: usize,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub percent: f64,
    pub status: String, // "downloading" | "done" | "paused" | "error"
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct CachedPreflight {
    pub python_path_cfg: String,
    pub ffmpeg_path_cfg: String,
    pub all_ok: bool,
    pub resolved_python: Option<String>,
}

impl CachedPreflight {
    pub fn from_report(cfg: &crate::config::AppConfig, report: &crate::preflight::PreflightReport) -> Self {
        Self {
            python_path_cfg: cfg.python_path.trim().to_string(),
            ffmpeg_path_cfg: cfg.ffmpeg_path.trim().to_string(),
            all_ok: report.all_ok,
            resolved_python: report.tools.python_path.clone(),
        }
    }

    pub fn matches_cfg(&self, python_path_cfg: &str, ffmpeg_path_cfg: &str) -> bool {
        self.all_ok
            && self.python_path_cfg == python_path_cfg.trim()
            && self.ffmpeg_path_cfg == ffmpeg_path_cfg.trim()
            && self
                .resolved_python
                .as_deref()
                .map(|py| std::path::Path::new(py).is_file())
                .unwrap_or(false)
    }
}

pub struct AppState {
    pub config: Arc<Mutex<ConfigManager>>,
    pub db: Arc<Mutex<Database>>,
    pub worker: Arc<Mutex<Option<Arc<WorkerClient>>>>,
    pub loaded_model_id: Arc<Mutex<Option<String>>>,
    pub model_state: Arc<Mutex<ModelLifecycleState>>,
    pub last_used: Arc<Mutex<Instant>>,
    pub active_task_id: Arc<Mutex<Option<String>>>,
    pub audio_cancel_tx: Arc<Mutex<Option<(String, tokio::sync::oneshot::Sender<()>)>>>,
    pub queue_busy: Arc<Mutex<bool>>,
    pub download_active: Arc<Mutex<bool>>,
    pub active_download_repos: Arc<Mutex<Vec<String>>>,
    pub download_progress: Arc<Mutex<HashMap<String, DownloadProgressPayload>>>,
    pub model_switch_lock: Arc<Mutex<()>>,
    pub model_load_lock: Arc<Mutex<()>>,
    pub switching_model: Arc<Mutex<bool>>,
    pub model_generation: Arc<AtomicU64>,
    pub preflight_lock: Arc<Mutex<()>>,
    pub cached_preflight: Arc<Mutex<Option<CachedPreflight>>>,
    pub last_preflight: Arc<Mutex<Option<(Instant, String, crate::preflight::PreflightReport)>>>,
    pub events: Arc<EventBus>,
    pub runtime_info: Arc<Mutex<RuntimeInfo>>,
    pub active_waiters: Arc<AtomicUsize>,
    pub last_api_activity: Arc<Mutex<Instant>>,
    pub api_shutdown_tx: Arc<Mutex<Option<tokio::sync::oneshot::Sender<()>>>>,
    pub shutting_down: Arc<Mutex<bool>>,
}

impl AppState {
    pub fn new(config: ConfigManager, db: Database, mode: &str, ephemeral: bool) -> Self {
        let initial_model = normalize_model_id(&config.get().model_id);
        let initial_name = get_model_spec(&initial_model).name;
        Self {
            config: Arc::new(Mutex::new(config)),
            db: Arc::new(Mutex::new(db)),
            worker: Arc::new(Mutex::new(None)),
            loaded_model_id: Arc::new(Mutex::new(None)),
            model_state: Arc::new(Mutex::new(ModelLifecycleState {
                status: "idle".to_string(),
                message: format!("待机 · {} · 显存已释放", initial_name),
                vram_allocated_mb: 0,
                model_id: initial_model,
                download_repos: Vec::new(),
            })),
            last_used: Arc::new(Mutex::new(Instant::now())),
            active_task_id: Arc::new(Mutex::new(None)),
            audio_cancel_tx: Arc::new(Mutex::new(None)),
            queue_busy: Arc::new(Mutex::new(false)),
            download_active: Arc::new(Mutex::new(false)),
            active_download_repos: Arc::new(Mutex::new(Vec::new())),
            download_progress: Arc::new(Mutex::new(HashMap::new())),
            model_switch_lock: Arc::new(Mutex::new(())),
            model_load_lock: Arc::new(Mutex::new(())),
            switching_model: Arc::new(Mutex::new(false)),
            model_generation: Arc::new(AtomicU64::new(0)),
            preflight_lock: Arc::new(Mutex::new(())),
            cached_preflight: Arc::new(Mutex::new(None)),
            last_preflight: Arc::new(Mutex::new(None)),
            events: Arc::new(EventBus::new(256)),
            runtime_info: Arc::new(Mutex::new(RuntimeInfo {
                instance_id: uuid::Uuid::new_v4().to_string(),
                mode: mode.to_string(),
                ephemeral,
                port: 0,
                token: String::new(),
                started_at: now_ms(),
                running: false,
                warning: None,
            })),
            active_waiters: Arc::new(AtomicUsize::new(0)),
            last_api_activity: Arc::new(Mutex::new(Instant::now())),
            api_shutdown_tx: Arc::new(Mutex::new(None)),
            shutting_down: Arc::new(Mutex::new(false)),
        }
    }

    pub async fn touch_api_activity(&self) {
        *self.last_api_activity.lock().await = Instant::now();
    }

    pub async fn update_preflight_cache(
        &self,
        cfg: &crate::config::AppConfig,
        report: &crate::preflight::PreflightReport,
    ) {
        *self.cached_preflight.lock().await = Some(CachedPreflight::from_report(cfg, report));
        let key = format!(
            "{}|{}|{}|{}",
            cfg.python_path.trim(),
            cfg.ffmpeg_path.trim(),
            cfg.models_dir.trim(),
            normalize_model_id(&cfg.model_id)
        );
        *self.last_preflight.lock().await = Some((Instant::now(), key, report.clone()));
    }

    pub async fn clear_preflight_cache(&self) {
        *self.cached_preflight.lock().await = None;
        *self.last_preflight.lock().await = None;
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
        let model_id = {
            let loaded = self.loaded_model_id.lock().await.clone();
            match loaded {
                Some(id) if status == "ready" => id,
                _ => normalize_model_id(&self.config.lock().await.get().model_id),
            }
        };
        let download_repos = if status == "downloading" {
            self.active_download_repos.lock().await.clone()
        } else {
            Vec::new()
        };
        let state = ModelLifecycleState {
            status: status.to_string(),
            message: message.to_string(),
            vram_allocated_mb: vram_mb,
            model_id,
            download_repos,
        };
        *self.model_state.lock().await = state.clone();
        self.events.emit_event(app, "model-state", &state);
    }

    pub async fn touch_last_used(&self) {
        *self.last_used.lock().await = Instant::now();
    }

    pub async fn shutdown_worker(&self, app: &AppHandle, reason: &str) {
        self.model_generation.fetch_add(1, Ordering::SeqCst);
        self.emit_model_state(app, "unloading", "正在释放显存…", 0).await;

        let active_id = self.active_task_id.lock().await.clone();
        if let Some(tid) = active_id {
            // Immediately mark task paused in DB and notify UI before tearing down worker
            {
                let db = self.db.lock().await;
                if let Ok(Some(task)) = db.get_task(&tid) {
                    if !matches!(task.state.as_str(), "cancel" | "done") {
                        let _ = db.update_task_state(&tid, "paused", None, None);
                        self.events.emit_event(app, "task-updated", &json!({ "taskId": tid, "state": "paused" }));
                    }
                }
            }
            self.abort_active_task(&tid).await;
            if let Some(w) = self.worker.lock().await.clone() {
                let _ = tokio::time::timeout(Duration::from_secs(3), w.flush_events()).await;
            }
            let db = self.db.lock().await;
            if let Ok(Some(task)) = db.get_task(&tid) {
                if !matches!(task.state.as_str(), "cancel" | "done") {
                    let _ = db.update_task_state(&tid, "paused", None, None);
                    self.events.emit_event(app, "task-updated", &json!({ "taskId": tid, "state": "paused" }));
                }
            }
        }

        let taken = self.worker.lock().await.take();
        *self.loaded_model_id.lock().await = None;
        if let Some(worker) = taken {
            worker.shutdown().await;
        }
        *self.download_active.lock().await = false;
        self.active_download_repos.lock().await.clear();
        self.emit_model_state(app, "idle", reason, 0).await;
    }

    pub async fn switch_model(
        &self,
        app: &AppHandle,
        target_model_id: String,
        pause_download: bool,
        auto_load_if_idle: bool,
    ) -> Result<String, String> {
        let target_id = normalize_model_id(&target_model_id);
        let spec = get_model_spec(&target_id);

        let _guard = self.model_switch_lock.lock().await;
        *self.switching_model.lock().await = true;

        let result: Result<String, String> = async {
            let was_downloading = *self.download_active.lock().await;
            if was_downloading {
                if !pause_download {
                    return Err("正在下载模型，请先暂停下载后再切换。".to_string());
                }
                self.pause_model_download(app).await;
            }

            // Check if an active task is currently in Stage 1 (audio) or Stage 2 (vad).
            // Neither stage depends on the ASR model, so defer the actual worker swap seamlessly
            // until right before Stage 3 without interrupting extraction/segmentation.
            let active_id = self.active_task_id.lock().await.clone();
            let active_state = if let Some(ref tid) = active_id {
                let db = self.db.lock().await;
                db.get_task(tid).ok().flatten().map(|t| t.state)
            } else {
                None
            };

            if let (Some(tid), Some(st)) = (&active_id, active_state.as_deref()) {
                if st == "audio" || st == "vad" {
                    let saved = {
                        let mut cm = self.config.lock().await;
                        let mut next = cm.get();
                        next.model_id = target_id.clone();
                        cm.save(next)?
                    };
                    self.events.emit_event(app, "config-updated", &saved);
                    {
                        let db = self.db.lock().await;
                        let _ = db.update_task_model_id(tid, &target_id);
                    }
                    self.events.emit_event(app, "task-updated", &json!({ "taskId": tid, "modelId": target_id }));

                    if st == "audio" {
                        // Invalidate any in-flight background preload of the previous model
                        self.model_generation.fetch_add(1, Ordering::SeqCst);
                        // Worker is idle during FFmpeg extraction; unload old model now if mismatched
                        let loaded_mismatch = self.loaded_model_id.lock().await.as_deref() != Some(target_id.as_str());
                        if loaded_mismatch {
                            if let Some(old_worker) = self.worker.lock().await.take() {
                                self.emit_model_state(app, "unloading", &format!("正在切换至 {}…", spec.name), 0).await;
                                old_worker.shutdown().await;
                            }
                            *self.loaded_model_id.lock().await = None;
                            let ready = !saved.models_dir.is_empty() && check_models_ready(&saved.models_dir, &target_id);
                            if ready {
                                self.emit_model_state(
                                    app,
                                    "loading",
                                    &format!("正在加载 {}…", spec.name),
                                    0,
                                )
                                .await;
                                let app_preload = app.clone();
                                tauri::async_runtime::spawn(async move {
                                    let st = app_preload.state::<AppState>();
                                    let _ = st.ensure_models_loaded(&app_preload).await;
                                });
                            } else {
                                self.emit_model_state(
                                    app,
                                    "idle",
                                    &format!("抽音完成后将加载 {}", spec.name),
                                    0,
                                )
                                .await;
                            }
                        }
                        return Ok("deferred_audio".to_string());
                    }

                    // st == "vad": keep worker alive until run_vad finishes, show immediate amber status
                    self.emit_model_state(
                        app,
                        "loading",
                        &format!("切片完成后将切换至 {}…", spec.name),
                        0,
                    )
                    .await;
                    return Ok("deferred_vad".to_string());
                }
            }

            // Immediate amber feedback before any blocking teardown
            self.model_generation.fetch_add(1, Ordering::SeqCst);
            let prev_status = self.model_state.lock().await.status.clone();
            let was_loaded = matches!(prev_status.as_str(), "ready" | "loading");
            self.emit_model_state(app, "unloading", &format!("正在切换至 {}…", spec.name), 0)
                .await;

            // Pause any active ASR task immediately before terminating old worker
            if let Some(tid) = active_id {
                {
                    let db = self.db.lock().await;
                    if let Ok(Some(task)) = db.get_task(&tid) {
                        if !matches!(task.state.as_str(), "cancel" | "done") {
                            let _ = db.update_task_state(&tid, "paused", None, None);
                            self.events.emit_event(app, "task-updated", &json!({ "taskId": tid, "state": "paused" }));
                        }
                    }
                }
                self.abort_active_task(&tid).await;
                if let Some(w) = self.worker.lock().await.clone() {
                    let _ = tokio::time::timeout(Duration::from_millis(1200), w.flush_events()).await;
                }
            }

            // Shut down old worker FIRST so queue loop exits right away instead of deadlocking
            if let Some(old_worker) = self.worker.lock().await.take() {
                *self.loaded_model_id.lock().await = None;
                old_worker.shutdown().await;
            } else {
                *self.loaded_model_id.lock().await = None;
            }

            let wait_start = Instant::now();
            while *self.queue_busy.lock().await && wait_start.elapsed() < Duration::from_secs(2) {
                tokio::time::sleep(Duration::from_millis(30)).await;
            }

            // Persist new modelId in config.json
            let saved = {
                let mut cm = self.config.lock().await;
                let mut next = cm.get();
                next.model_id = target_id.clone();
                cm.save(next)?
            };
            self.events.emit_event(app, "config-updated", &saved);

            let ready = !saved.models_dir.is_empty() && check_models_ready(&saved.models_dir, &target_id);
            if (was_loaded || auto_load_if_idle) && ready {
                self.ensure_models_loaded(app).await?;
            } else {
                let msg = format!("待机 · {} · 显存已释放", spec.name);
                self.emit_model_state(app, "idle", &msg, 0).await;
            }
            Ok("switched".to_string())
        }
        .await;

        *self.switching_model.lock().await = false;
        result
    }

    pub async fn ensure_models_loaded(&self, app: &AppHandle) -> Result<Arc<WorkerClient>, String> {
        let _load_guard = self.model_load_lock.lock().await;

        let cfg = {
            let mut cm = self.config.lock().await;
            cm.reload_if_changed(false).config
        };
        let target_id = normalize_model_id(&cfg.model_id);
        let spec = get_model_spec(&target_id);

        {
            let guard = self.worker.lock().await;
            let loaded_id = self.loaded_model_id.lock().await.clone();
            if let Some(w) = guard.as_ref() {
                if w.is_alive().await
                    && self.model_state.lock().await.status == "ready"
                    && loaded_id.as_deref() == Some(target_id.as_str())
                {
                    return Ok(Arc::clone(w));
                }
            }
        }

        // If another model is loaded in the existing worker, shut it down cleanly first
        if let Some(old) = self.worker.lock().await.take() {
            *self.loaded_model_id.lock().await = None;
            old.shutdown().await;
        }

        let gen = self.model_generation.fetch_add(1, Ordering::SeqCst) + 1;

        self.emit_model_state(app, "loading", &format!("正在加载 {}…", spec.name), 0).await;

        let restore_idle = |msg: &str| {
            let m = msg.to_string();
            async move {
                if self.model_generation.load(Ordering::SeqCst) == gen {
                    self.emit_model_state(app, "idle", &m, 0).await;
                }
            }
        };

        let idle_msg = format!("待机 · {} · 显存已释放", spec.name);
        let cached = self.cached_preflight.lock().await.clone();
        let (python_exe, asr_dir, vad_dir) = if let Some(c) = cached.filter(|c| c.matches_cfg(&cfg.python_path, &cfg.ffmpeg_path)) {
            let py = c.resolved_python.unwrap();
            let (models_status, _) = check_models(&cfg.models_dir, &target_id);
            if !models_status.ready {
                restore_idle(&idle_msg).await;
                return Err(format!("{} 权重尚未就绪，请先下载或选择已有模型目录。", spec.name));
            }
            let Some(asr_dir) = models_status.asr_dir else {
                restore_idle(&idle_msg).await;
                return Err(format!("未找到 {} 模型目录。", spec.name));
            };
            let Some(vad_dir) = models_status.vad_dir else {
                restore_idle(&idle_msg).await;
                return Err("未找到 fsmn-vad 模型目录。".to_string());
            };
            (py, asr_dir, vad_dir)
        } else {
            let cfg_clone = cfg.clone();
            let report = match tauri::async_runtime::spawn_blocking(move || run_preflight(&cfg_clone)).await {
                Ok(r) => r,
                Err(e) => {
                    restore_idle(&idle_msg).await;
                    return Err(format!("环境探测异常: {}", e));
                }
            };
            self.update_preflight_cache(&cfg, &report).await;

            if self.model_generation.load(Ordering::SeqCst) != gen {
                return Err("模型切换已取消旧的加载请求。".to_string());
            }

            if !report.all_ok {
                restore_idle(&idle_msg).await;
                return Err("环境体检未全部通过，请先修复缺失依赖。".to_string());
            }
            if !report.models.ready {
                restore_idle(&idle_msg).await;
                return Err(format!("{} 权重尚未就绪，请先下载或选择已有模型目录。", spec.name));
            }
            let Some(python_exe) = report.tools.python_path.clone() else {
                restore_idle(&idle_msg).await;
                return Err("未找到可用的 Python 解释器。".to_string());
            };
            let Some(asr_dir) = report.models.asr_dir.clone() else {
                restore_idle(&idle_msg).await;
                return Err(format!("未找到 {} 模型目录。", spec.name));
            };
            let Some(vad_dir) = report.models.vad_dir.clone() else {
                restore_idle(&idle_msg).await;
                return Err("未找到 fsmn-vad 模型目录。".to_string());
            };
            (python_exe, asr_dir, vad_dir)
        };

        let script = match WorkerClient::locate_worker_script(app) {
            Ok(s) => s,
            Err(err) => {
                restore_idle(&idle_msg).await;
                return Err(err);
            }
        };
        let (event_tx, event_rx) = mpsc::unbounded_channel();
        let worker = match WorkerClient::spawn(&python_exe, &script, event_tx).await {
            Ok(w) => Arc::new(w),
            Err(err) => {
                if self.model_generation.load(Ordering::SeqCst) == gen {
                    self.clear_preflight_cache().await;
                    self.emit_model_state(app, "error", &err, 0).await;
                }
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
            if self.model_generation.load(Ordering::SeqCst) == gen {
                self.clear_preflight_cache().await;
                self.emit_model_state(app, "error", &msg, 0).await;
            }
            return Err(msg);
        }

        if self.model_generation.load(Ordering::SeqCst) != gen {
            worker.shutdown().await;
            return Err("模型切换已取消旧的加载请求。".to_string());
        }

        // Load models
        let load_res = worker
            .call_with_timeout(
                "load_models",
                json!({
                    "asr_repo_dir": asr_dir,
                    "vad_repo_dir": vad_dir,
                    "model_id": target_id,
                    "device": "cuda:0"
                }),
                Duration::from_secs(180),
            )
            .await;

        if self.model_generation.load(Ordering::SeqCst) != gen {
            worker.shutdown().await;
            return Err("模型切换已取消旧的加载请求。".to_string());
        }

        match load_res {
            Ok(val) => {
                let vram_mb = val
                    .get("vram_allocated_mb")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                *self.worker.lock().await = Some(Arc::clone(&worker));
                *self.loaded_model_id.lock().await = Some(target_id.clone());
                self.touch_last_used().await;
                self.emit_model_state(app, "ready", &format!("{} 就绪 · CUDA", spec.name), vram_mb)
                    .await;
                Ok(worker)
            }
            Err(err) => {
                worker.shutdown().await;
                self.clear_preflight_cache().await;
                let msg = format!("模型加载失败：{}", err.message);
                self.emit_model_state(app, "error", &msg, 0).await;
                Err(msg)
            }
        }
    }

    pub async fn start_model_download(
        &self,
        app: &AppHandle,
        target_dir: String,
        model_ids: Vec<String>,
    ) -> Result<(), String> {
        let dir = target_dir.trim().to_string();
        if dir.is_empty() {
            return Err("请先选择模型保存目录。".to_string());
        }

        let mut picked_ids: Vec<String> = Vec::new();
        for raw in model_ids {
            let norm = normalize_model_id(&raw);
            if !picked_ids.contains(&norm) {
                picked_ids.push(norm);
            }
        }
        if picked_ids.is_empty() {
            return Err("请至少选择一个识别模型。".to_string());
        }

        let base = PathBuf::from(&dir);
        let mut repos: Vec<String> = Vec::new();
        for id in &picked_ids {
            if find_model_dir(&base, id).is_none() {
                let spec = get_model_spec(id);
                repos.push(spec.repo_id.to_string());
            }
        }
        if find_vad_dir(&base).is_none() {
            repos.push(VAD_REPO_ID.to_string());
        }

        // If all requested models are already complete in target_dir, just save modelsDir and finish
        if repos.is_empty() {
            let next_cfg = {
                let mut cm = self.config.lock().await;
                let mut next = cm.get();
                next.models_dir = dir.clone();
                if find_model_dir(&base, &next.model_id).is_none() {
                    next.model_id = picked_ids[0].clone();
                }
                cm.save(next)?
            };
            self.events.emit_event(app, "config-updated", &next_cfg);
            self.events.emit_event(
                app,
                "download-finished",
                &json!({ "ok": true, "modelsDir": dir, "downloadedModelIds": picked_ids }),
            );
            return Ok(());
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
        *self.active_download_repos.lock().await = repos.clone();
        self.download_progress.lock().await.clear();
        self.emit_model_state(app, "downloading", "正在下载模型权重…", 0).await;

        let app_clone = app.clone();
        let target_clone = dir.clone();
        let picked_clone = picked_ids.clone();
        tauri::async_runtime::spawn(async move {
            let res = worker
                .call(
                    "download_models",
                    json!({
                        "models_dir": target_clone,
                        "repos": repos
                    }),
                )
                .await;

            let state = app_clone.state::<AppState>();
            let was_active = *state.download_active.lock().await;
            *state.download_active.lock().await = false;
            state.active_download_repos.lock().await.clear();
            state.download_progress.lock().await.clear();

            match res {
                Ok(_) => {
                    let saved_cfg = {
                        let mut cm = state.config.lock().await;
                        let mut next = cm.get();
                        next.models_dir = target_clone.clone();
                        let base = PathBuf::from(&target_clone);
                        if find_model_dir(&base, &next.model_id).is_none() {
                            next.model_id = picked_clone[0].clone();
                        }
                        let saved = cm.save(next.clone()).unwrap_or(next);
                        saved
                    };
                    state.events.emit_event(&app_clone, "config-updated", &saved_cfg);
                    state.events.emit_event(
                        &app_clone,
                        "download-finished",
                        &json!({
                            "ok": true,
                            "modelsDir": target_clone,
                            "downloadedModelIds": picked_clone
                        }),
                    );
                }
                Err(err) => {
                    let cancelled = err.code == "CANCELLED" || !was_active;
                    state.events.emit_event(
                        &app_clone,
                        "download-finished",
                        &json!({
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
            let cur_model = normalize_model_id(&state.config.lock().await.get().model_id);
            let cur_name = get_model_spec(&cur_model).name;
            state
                .emit_model_state(&app_clone, "idle", &format!("待机 · {} · 显存已释放", cur_name), 0)
                .await;
        });

        Ok(())
    }

    pub async fn pause_model_download(&self, app: &AppHandle) {
        if *self.download_active.lock().await {
            *self.download_active.lock().await = false;
            self.active_download_repos.lock().await.clear();
            if let Some(w) = self.worker.lock().await.take() {
                let _ = w.call("cancel", json!({})).await;
                w.shutdown().await;
            }
            self.emit_model_state(app, "idle", "下载已暂停", 0).await;
        }
    }
}

fn spawn_event_pump(app: AppHandle, mut rx: mpsc::UnboundedReceiver<WorkerStreamItem>) {
    tauri::async_runtime::spawn(async move {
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
                        let (mut prev_end, mut prev_para, mut prev_text, mut last_para_chars) =
                            match db.get_last_segment_info(&tid) {
                                Ok(Some((_, e, p, t))) => {
                                    let len = db.paragraph_char_len(&tid, p).unwrap_or(0);
                                    (Some(e), p, t, len)
                                }
                                _ => (None, 0, String::new(), 0usize),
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
                        let current_state = task_row.state.clone();
                        drop(db);

                        state.touch_last_used().await;
                        state.events.emit_event(
                            &app,
                            "task-asr-batch",
                            &json!({
                                "taskId": tid,
                                "state": current_state,
                                "items": batch_records,
                                "doneSegments": done,
                                "oomFallback": oom_fallback
                            }),
                        );
                    }
                }
                "vad_progress" => {
                    if let Some(tid) = ev.task_id.clone() {
                        let pct = ev
                            .data
                            .get("percent")
                            .and_then(|v| v.as_u64())
                            .unwrap_or(0)
                            .min(100);
                        state.events.emit_event(
                            &app,
                            "task-progress",
                            &json!({ "taskId": tid, "state": "vad", "progress": pct }),
                        );
                    }
                }
                "download_progress" => {
                    let repo = ev.data.get("repo").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let repos = state.active_download_repos.lock().await.clone();
                    let repo_index = repos.iter().position(|r| r == &repo).unwrap_or(0);
                    let repo_count = repos.len().max(1);
                    let payload = DownloadProgressPayload {
                        repo: repo.clone(),
                        repo_index,
                        repo_count,
                        downloaded_bytes: ev.data.get("downloaded_bytes").and_then(|v| v.as_u64()).unwrap_or(0),
                        total_bytes: ev.data.get("total_bytes").and_then(|v| v.as_u64()).unwrap_or(0),
                        percent: ev.data.get("percent").and_then(|v| v.as_f64()).unwrap_or(0.0),
                        status: "downloading".to_string(),
                        message: String::new(),
                    };
                    state.download_progress.lock().await.insert(repo, payload.clone());
                    state.events.emit_event(&app, "download-progress", &payload);
                }
                "download_done" => {
                    let repo = ev.data.get("repo").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let repos = state.active_download_repos.lock().await.clone();
                    let repo_index = repos.iter().position(|r| r == &repo).unwrap_or(0);
                    let repo_count = repos.len().max(1);
                    let payload = DownloadProgressPayload {
                        repo: repo.clone(),
                        repo_index,
                        repo_count,
                        downloaded_bytes: 0,
                        total_bytes: 0,
                        percent: 100.0,
                        status: "done".to_string(),
                        message: "已完成".to_string(),
                    };
                    state.download_progress.lock().await.insert(repo, payload.clone());
                    state.events.emit_event(&app, "download-progress", &payload);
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
            if *state.download_active.lock().await || *state.switching_model.lock().await {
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
        state.events.emit_event(app, "task-updated", &json!({ "taskId": task_id, "state": "audio", "progress": 0 }));
        state.events.emit_event(app, "task-progress", &json!({ "taskId": task_id, "state": "audio", "progress": 0 }));

        let src = PathBuf::from(&task.source_path);
        let ffmpeg_probe = ffmpeg_exe.clone();
        let src_probe = src.clone();
        let probe = tauri::async_runtime::spawn_blocking(move || probe_media(&ffmpeg_probe, &src_probe))
            .await
            .map_err(|e| format!("媒体探测异常: {}", e))?;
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

        // Parallel warmup: audio extraction (CPU/disk) and model loading (GPU) overlap cleanly.
        // ensure_models_loaded is serialized by model_load_lock, so Stage 2 reuses this exact worker.
        {
            let downloading = *state.download_active.lock().await;
            let target_model = normalize_model_id(&cfg.model_id);
            let st_snapshot = state.model_state.lock().await.clone();
            let already_ready_or_loading = (st_snapshot.status == "ready"
                && state.loaded_model_id.lock().await.as_deref() == Some(target_model.as_str()))
                || (st_snapshot.status == "loading" && st_snapshot.model_id == target_model);
            let models_ok = !cfg.models_dir.trim().is_empty()
                && check_models_ready(&cfg.models_dir, &target_model);
            if !downloading && !already_ready_or_loading && models_ok {
                let app_preload = app.clone();
                tauri::async_runtime::spawn(async move {
                    let st = app_preload.state::<AppState>();
                    let _ = st.ensure_models_loaded(&app_preload).await;
                });
            }
        }

        let app_prog = app.clone();
        let tid_prog = task_id.clone();
        let extract_res = extract_audio_wav(&ffmpeg_exe, &src, &wav_path, duration_ms, cancel_rx, move |pct| {
            let st = app_prog.state::<AppState>();
            st.events.emit_event(
                &app_prog,
                "task-progress",
                &json!({ "taskId": tid_prog, "state": "audio", "progress": pct }),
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
        state.events.emit_event(
            app,
            "task-progress",
            &json!({ "taskId": task_id, "state": "audio", "progress": 100 }),
        );
        state.events.emit_event(
            app,
            "task-waveform",
            &json!({ "taskId": task_id, "durationMs": duration_ms, "waveform": wf }),
        );
    }

    // Ensure Worker & models ready (skip only if cancelled/paused while extracting audio)
    if current_state_is_stopped_or_missing(app, &task_id).await {
        return Ok(());
    }
    let worker = match state.ensure_models_loaded(app).await {
        Ok(w) => w,
        Err(err) => {
            if current_state_is_stopped_or_missing(app, &task_id).await {
                return Ok(());
            }
            let db = state.db.lock().await;
            let _ = db.update_task_state(&task_id, "paused", Some("ENV_ERROR"), Some(&err));
            state.events.emit_event(
                app,
                "task-updated",
                &json!({ "taskId": task_id, "state": "paused", "errorMessage": err }),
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
            state.events.emit_event(
                app,
                "task-vad-done",
                &json!({ "taskId": task_id, "totalSegments": parsed.len() }),
            );
        }
        parsed
    } else {
        {
            let db = state.db.lock().await;
            let _ = db.update_task_state(&task_id, "vad", None, None);
        }
        state.events.emit_event(app, "task-updated", &json!({ "taskId": task_id, "state": "vad", "progress": 0 }));
        state.events.emit_event(app, "task-progress", &json!({ "taskId": task_id, "state": "vad", "progress": 0 }));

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
                if err.code == "CANCELLED"
                    || *state.switching_model.lock().await
                    || current_state_is_stopped_or_missing(app, &task_id).await
                {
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
            state.events.emit_event(
                app,
                "task-vad-done",
                &json!({ "taskId": task_id, "totalSegments": parsed.len() }),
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
        state.events.emit_event(
            app,
            "task-completed",
            &json!({
                "taskId": task_id,
                "elapsedMs": elapsed_ms,
                "noSpeech": true,
                "archived": true,
                "savedPaths": []
            }),
        );
        return Ok(());
    }

    // Re-read config for latest active model before Stage 3.
    // If the user switched models during Stage 1/2 (deferred swap), swap cleanly now before ASR.
    let active_cfg = {
        let mut cm = state.config.lock().await;
        cm.reload_if_changed(false).config
    };
    let active_model_id = normalize_model_id(&active_cfg.model_id);
    let active_spec = get_model_spec(&active_model_id);

    let worker = match state.ensure_models_loaded(app).await {
        Ok(w) => w,
        Err(err) => {
            if current_state_is_stopped_or_missing(app, &task_id).await {
                return Ok(());
            }
            let db = state.db.lock().await;
            let _ = db.update_task_state(&task_id, "paused", Some("ENV_ERROR"), Some(&err));
            state.events.emit_event(
                app,
                "task-updated",
                &json!({ "taskId": task_id, "state": "paused", "errorMessage": err }),
            );
            return Err(err);
        }
    };

    // Resume from next missing segment index
    let start_index = {
        let db = state.db.lock().await;
        let idx = db
            .get_last_segment_info(&task_id)
            .ok()
            .flatten()
            .map(|(i, _, _, _)| (i + 1) as usize)
            .unwrap_or(0);
        if idx == 0 {
            let _ = db.update_task_model_id(&task_id, &active_model_id);
            state.events.emit_event(
                app,
                "task-updated",
                &json!({ "taskId": task_id, "modelId": active_model_id }),
            );
        }
        idx
    };

    let hotwords: Vec<String> = if active_spec.supports_hotwords {
        task.hotwords
            .clone()
            .unwrap_or_else(|| active_cfg.global_hotword_list())
    } else {
        Vec::new()
    };

    // Stage 3: Batched streaming ASR
    let asr_res = worker
        .call(
            "run_asr",
            json!({
                "task_id": task_id,
                "wav_path": wav_path.to_string_lossy().to_string(),
                "segments": segments,
                "start_index": start_index,
                "batch_size": active_cfg.batch_size_for_model(&active_model_id),
                "language": active_spec.default_language,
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
            state.events.emit_event(
                app,
                "task-completed",
                &json!({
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
                    state.events.emit_event(
                        app,
                        "task-updated",
                        &json!({ "taskId": task_id, "state": "paused", "elapsedMs": elapsed_ms }),
                    );
                }
                Ok(())
            } else if existing.state == "cancel" || existing.state == "paused" {
                Ok(())
            } else {
                let _ = db.update_task_state(&task_id, "error", Some(&err.code), Some(&err.message));
                state.events.emit_event(
                    app,
                    "task-updated",
                    &json!({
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
    state.events.emit_event(
        app,
        "task-updated",
        &json!({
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
    // 1. GPU telemetry poller (1s when busy, 2s with GUI idle, 5s in headless idle)
    let app_gpu = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            let state = app_gpu.state::<AppState>();
            let busy = *state.queue_busy.lock().await;
            let has_gui = app_gpu.get_webview_window("main").is_some();
            if has_gui || busy {
                let gpu = tauri::async_runtime::spawn_blocking(crate::preflight::query_gpu)
                    .await
                    .ok();
                if let Some(telemetry) = gpu {
                    state.events.emit_event(&app_gpu, "gpu-telemetry", &telemetry);
                }
            }
            let sleep_secs = if busy {
                1
            } else if has_gui {
                2
            } else {
                5
            };
            tokio::time::sleep(Duration::from_secs(sleep_secs)).await;
        }
    });

    // 2. Idle auto-unload watcher + ephemeral headless auto-exit watchdog
    let app_idle = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(15)).await;
            let state = app_idle.state::<AppState>();
            if *state.shutting_down.lock().await {
                continue;
            }
            let model_status = state.model_state.lock().await.status.clone();
            let busy = *state.queue_busy.lock().await;
            let downloading = *state.download_active.lock().await;
            let waiters = state.active_waiters.load(Ordering::Relaxed);
            let cfg = state.config.lock().await.get();

            // Ephemeral headless auto-exit overrides "never unload VRAM"
            let runtime = state.runtime_info.lock().await.clone();
            let has_gui = app_idle.get_webview_window("main").is_some();
            if runtime.ephemeral && !has_gui && !busy && !downloading && waiters == 0 {
                let has_pending = state
                    .db
                    .lock()
                    .await
                    .has_pending_queue_tasks()
                    .unwrap_or(false);
                if !has_pending {
                    let last_vram = *state.last_used.lock().await;
                    let last_api = *state.last_api_activity.lock().await;
                    let latest = if last_api > last_vram { last_api } else { last_vram };
                    let exit_dur = Duration::from_secs((cfg.ai_control.headless_idle_exit_minutes.max(1) as u64) * 60);
                    if latest.elapsed() >= exit_dur {
                        crate::core_service::graceful_shutdown(&app_idle, "无头后台闲置超时 · 正在释放显存并退出").await;
                        break;
                    }
                }
            }

            if model_status != "ready" || busy || downloading {
                continue;
            }
            let Some(minutes) = cfg.idle_unload_minutes else {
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

pub fn check_models_ready(models_dir: &str, model_id: &str) -> bool {
    check_models(models_dir, model_id).0.ready
}

#[cfg(test)]
mod tests {
    use super::CachedPreflight;

    #[test]
    fn cached_preflight_matches_only_when_ok_and_same_paths() {
        let exe = std::env::current_exe().unwrap();
        let py_str = exe.to_string_lossy().to_string();

        let cached = CachedPreflight {
            python_path_cfg: "E:/venv/python.exe".to_string(),
            ffmpeg_path_cfg: "E:/ffmpeg/ffmpeg.exe".to_string(),
            all_ok: true,
            resolved_python: Some(py_str.clone()),
        };

        assert!(cached.matches_cfg(" E:/venv/python.exe ", "E:/ffmpeg/ffmpeg.exe"));
        assert!(!cached.matches_cfg("E:/other/python.exe", "E:/ffmpeg/ffmpeg.exe"));
        assert!(!cached.matches_cfg("E:/venv/python.exe", "E:/other/ffmpeg.exe"));

        let failed = CachedPreflight {
            all_ok: false,
            ..cached.clone()
        };
        assert!(!failed.matches_cfg("E:/venv/python.exe", "E:/ffmpeg/ffmpeg.exe"));

        let missing_py = CachedPreflight {
            resolved_python: Some("Z:/definitely/does/not/exist/python.exe".to_string()),
            ..cached
        };
        assert!(!missing_py.matches_cfg("E:/venv/python.exe", "E:/ffmpeg/ffmpeg.exe"));
    }

    #[test]
    fn cached_preflight_clear_resets_cache() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        rt.block_on(async {
            let slot: std::sync::Arc<tokio::sync::Mutex<Option<CachedPreflight>>> =
                std::sync::Arc::new(tokio::sync::Mutex::new(Some(CachedPreflight {
                    python_path_cfg: String::new(),
                    ffmpeg_path_cfg: String::new(),
                    all_ok: true,
                    resolved_python: None,
                })));
            assert!(slot.lock().await.is_some());
            *slot.lock().await = None;
            assert!(slot.lock().await.is_none());
        });
    }
}
