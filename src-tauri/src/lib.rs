pub mod ai_client;
mod api_server;
pub mod config;
mod core_service;
pub mod db;
mod event_sink;
pub mod export;
pub mod filler;
mod media;
pub mod models;
pub mod paths;
mod preflight;
mod prompt;
mod scheduler;
mod worker;

use config::{AppConfig, ConfigLoadOutcome, ConfigManager};
use core_service::{
    enqueue_tasks_core, ensure_main_window, get_ai_control_status_snapshot, graceful_shutdown,
    remove_orphan_cache_dirs, run_preflight_core, AiControlStatus, EnqueueRequest,
};
use db::{now_ms, Database, TaskDetail, TaskRecord};
use export::{format_paragraphs, write_export_file};
use filler::FillerOptions;
use paths::{config_path, db_path, ensure_dirs};
use preflight::{run_preflight, PreflightReport};
use scheduler::{
    check_models_ready, make_task_id, spawn_background_monitors, trigger_queue_runner, AppState,
    ModelLifecycleState,
};
use serde_json::json;
use std::path::{Path, PathBuf};
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, State, WindowEvent,
};
use tauri_plugin_opener::OpenerExt;

#[tauri::command]
async fn get_config(state: State<'_, AppState>, force_reload: bool) -> Result<ConfigLoadOutcome, String> {
    let mut cm = state.config.lock().await;
    Ok(cm.reload_if_changed(force_reload))
}

#[tauri::command]
async fn save_config(
    app: AppHandle,
    state: State<'_, AppState>,
    next: AppConfig,
) -> Result<AppConfig, String> {
    let old = state.config.lock().await.get();
    let target_model = models::normalize_model_id(&next.model_id);
    let model_changed = old.model_id != target_model;
    let mut to_save = next;
    if model_changed {
        // Defer modelId switch to switch_model() for safe worker teardown/isolation
        to_save.model_id = old.model_id.clone();
    }
    let saved = {
        let mut cm = state.config.lock().await;
        cm.save(to_save)?
    };
    state.events.emit_event(&app, "config-updated", &saved);

    if old.ai_control.enabled != saved.ai_control.enabled {
        if saved.ai_control.enabled {
            let _ = api_server::start_api_server(&app).await;
        } else {
            api_server::stop_api_server(&app).await;
        }
    } else if old.ai_control.allow_destructive != saved.ai_control.allow_destructive {
        api_server::refresh_runtime_permissions(&app).await;
    } else if old.ai_control.fixed_port != saved.ai_control.fixed_port && saved.ai_control.enabled {
        api_server::stop_api_server(&app).await;
        let _ = api_server::start_api_server(&app).await;
    }

    if old.python_path != saved.python_path || old.ffmpeg_path != saved.ffmpeg_path {
        state.clear_preflight_cache().await;
    }

    if model_changed {
        let _ = state.switch_model(&app, target_model, false, saved.load_policy == "auto").await;
        return Ok(state.config.lock().await.get());
    }

    if old.load_policy != saved.load_policy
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
    Ok(saved)
}

#[tauri::command]
async fn run_preflight_check(
    app: AppHandle,
    reload_config: bool,
) -> Result<PreflightReport, String> {
    run_preflight_core(&app, reload_config).await.map_err(|e| e.message)
}

#[tauri::command]
async fn use_detected_model_cache(
    app: AppHandle,
    state: State<'_, AppState>,
    dir: String,
) -> Result<AppConfig, String> {
    let trimmed = dir.trim().to_string();
    if trimmed.is_empty() || !Path::new(&trimmed).is_dir() {
        return Err("缓存目录不存在。".to_string());
    }
    let saved = {
        let mut cm = state.config.lock().await;
        let mut next = cm.get();
        next.models_dir = trimmed;
        cm.save(next)?
    };
    let _ = app.emit("config-updated", saved.clone());
    Ok(saved)
}

#[tauri::command]
async fn get_model_state(state: State<'_, AppState>) -> Result<ModelLifecycleState, String> {
    Ok(state.model_state.lock().await.clone())
}

#[tauri::command]
async fn load_model(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let _ = state.ensure_models_loaded(&app).await?;
    Ok(())
}

#[tauri::command]
async fn release_vram(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    state.shutdown_worker(&app, "待机 · 显存已释放").await;
    Ok(())
}

#[tauri::command]
async fn start_model_download(
    app: AppHandle,
    state: State<'_, AppState>,
    target_dir: String,
    model_ids: Vec<String>,
) -> Result<(), String> {
    state.start_model_download(&app, target_dir, model_ids).await
}

#[tauri::command]
async fn switch_model(
    app: AppHandle,
    state: State<'_, AppState>,
    target_model_id: String,
    pause_download: bool,
    auto_load: Option<bool>,
) -> Result<String, String> {
    state
        .switch_model(&app, target_model_id, pause_download, auto_load.unwrap_or(false))
        .await
}

#[tauri::command]
async fn pause_model_download(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    state.pause_model_download(&app).await;
    Ok(())
}

#[tauri::command]
async fn list_tasks(
    state: State<'_, AppState>,
    archived: bool,
    query: Option<String>,
) -> Result<Vec<TaskRecord>, String> {
    let db = state.db.lock().await;
    db.list_tasks(archived, query.as_deref())
}

#[tauri::command]
async fn get_task_detail(
    state: State<'_, AppState>,
    task_id: String,
) -> Result<Option<TaskDetail>, String> {
    let db = state.db.lock().await;
    db.get_task_detail(&task_id)
}

#[tauri::command]
async fn enqueue_paths(
    app: AppHandle,
    paths: Vec<String>,
) -> Result<Vec<TaskRecord>, String> {
    let (created, _, _) = enqueue_tasks_core(
        &app,
        EnqueueRequest {
            paths,
            model_id: None,
            hotwords: None,
            auto_start: Some(true),
            idempotency_key: None,
            dedupe: Some("none".to_string()),
            max_files: Some(5000),
            origin: Some("ui".to_string()),
        },
    )
    .await
    .map_err(|e| e.message)?;
    Ok(created)
}

#[tauri::command]
async fn pause_or_resume_task(
    app: AppHandle,
    state: State<'_, AppState>,
    task_id: String,
) -> Result<String, String> {
    let current_state = {
        let db = state.db.lock().await;
        db.get_task(&task_id)?
            .ok_or_else(|| "任务不存在".to_string())?
            .state
    };

    if matches!(current_state.as_str(), "audio" | "vad" | "asr") {
        {
            let db = state.db.lock().await;
            db.update_task_state(&task_id, "paused", None, None)?;
        }
        state.abort_active_task(&task_id).await;
        let _ = app.emit("task-updated", json!({ "taskId": task_id, "state": "paused" }));
        Ok("paused".to_string())
    } else if current_state == "paused" {
        let db = state.db.lock().await;
        db.update_task_state(&task_id, "wait", None, None)?;
        db.move_task_to_top(&task_id)?;
        drop(db);
        let _ = app.emit("task-updated", json!({ "taskId": task_id, "state": "wait" }));
        trigger_queue_runner(app);
        Ok("wait".to_string())
    } else if matches!(current_state.as_str(), "cancel" | "error") {
        let mut db = state.db.lock().await;
        db.reset_task_for_restart(&task_id, None)?;
        db.move_task_to_top(&task_id)?;
        drop(db);
        let _ = app.emit("task-updated", json!({ "taskId": task_id, "state": "wait" }));
        trigger_queue_runner(app);
        Ok("wait".to_string())
    } else {
        Ok(current_state)
    }
}

#[tauri::command]
async fn resume_task_with_strategy(
    app: AppHandle,
    state: State<'_, AppState>,
    task_id: String,
    strategy: String,
) -> Result<String, String> {
    let task = {
        let db = state.db.lock().await;
        db.get_task(&task_id)?
            .ok_or_else(|| "任务不存在".to_string())?
    };
    let active_model_id = models::normalize_model_id(&state.config.lock().await.get().model_id);
    match strategy.as_str() {
        "rerun_new" => {
            let mut db = state.db.lock().await;
            db.reset_task_for_restart(&task_id, Some(&active_model_id))?;
            db.move_task_to_top(&task_id)?;
            drop(db);
            let _ = app.emit("task-updated", json!({ "taskId": task_id, "state": "wait", "modelId": active_model_id }));
            trigger_queue_runner(app);
            Ok("rerun_new".to_string())
        }
        "continue_new" => {
            let db = state.db.lock().await;
            db.update_task_model_id(&task_id, &active_model_id)?;
            db.update_task_state(&task_id, "wait", None, None)?;
            db.move_task_to_top(&task_id)?;
            drop(db);
            let _ = app.emit("task-updated", json!({ "taskId": task_id, "state": "wait", "modelId": active_model_id }));
            trigger_queue_runner(app);
            Ok("continue_new".to_string())
        }
        "switch_back" => {
            let orig_id = models::normalize_model_id(&task.model_id);
            state.switch_model(&app, orig_id.clone(), false, true).await?;
            let db = state.db.lock().await;
            db.update_task_state(&task_id, "wait", None, None)?;
            db.move_task_to_top(&task_id)?;
            drop(db);
            let _ = app.emit("task-updated", json!({ "taskId": task_id, "state": "wait", "modelId": orig_id }));
            trigger_queue_runner(app);
            Ok("switch_back".to_string())
        }
        _ => Err("未知的续传策略".to_string()),
    }
}

#[tauri::command]
async fn requeue_task(
    app: AppHandle,
    state: State<'_, AppState>,
    task_id: String,
) -> Result<serde_json::Value, String> {
    let reused_cache = {
        let mut db = state.db.lock().await;
        let task = db
            .get_task(&task_id)?
            .ok_or_else(|| "任务不存在".to_string())?;
        let has_cache = task
            .cache_dir
            .as_ref()
            .map(|d| {
                let p = PathBuf::from(d);
                p.join("audio.wav").is_file() && p.join("vad.json").is_file()
            })
            .unwrap_or(false);
        db.reset_task_for_restart(&task_id, None)?;
        db.move_task_to_top(&task_id)?;
        has_cache
    };
    let _ = app.emit("task-updated", json!({ "taskId": task_id, "state": "wait" }));
    trigger_queue_runner(app);
    Ok(json!({ "reusedCache": reused_cache }))
}

#[tauri::command]
async fn cancel_task(
    app: AppHandle,
    state: State<'_, AppState>,
    task_id: String,
) -> Result<(), String> {
    {
        let db = state.db.lock().await;
        db.update_task_state(&task_id, "cancel", None, None)?;
    }
    state.abort_active_task(&task_id).await;
    let _ = app.emit("task-updated", json!({ "taskId": task_id, "state": "cancel" }));
    Ok(())
}

#[tauri::command]
async fn set_ai_control_enabled(
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<AiControlStatus, String> {
    let saved = {
        let mut cm = state.config.lock().await;
        let mut next = cm.get();
        next.ai_control.enabled = enabled;
        cm.save(next)?
    };
    state.events.emit_event(&app, "config-updated", &saved);

    if enabled {
        if let Err(err) = api_server::start_api_server(&app).await {
            let mut cm = state.config.lock().await;
            let mut reverted = cm.get();
            reverted.ai_control.enabled = false;
            if let Ok(rev_saved) = cm.save(reverted) {
                state.events.emit_event(&app, "config-updated", &rev_saved);
            }
            return Err(err);
        }
    } else {
        api_server::stop_api_server(&app).await;
    }

    Ok(get_ai_control_status_snapshot(&app).await)
}

#[tauri::command]
async fn start_all_queue_tasks(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<usize, String> {
    let started = {
        let mut db = state.db.lock().await;
        let paused_ids = db.list_queue_task_ids_by_states(&["paused"])?;
        let stopped_ids = db.list_queue_task_ids_by_states(&["cancel", "error"])?;
        for id in &paused_ids {
            db.update_task_state(id, "wait", None, None)?;
        }
        for id in &stopped_ids {
            db.reset_task_for_restart(id, None)?;
        }
        paused_ids.len() + stopped_ids.len()
    };
    if started > 0 {
        state.events.emit_event(&app, "task-updated", &json!({ "bulk": true }));
        trigger_queue_runner(app);
    }
    Ok(started)
}

#[tauri::command]
async fn cancel_all_queue_tasks(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<usize, String> {
    let ids = {
        let db = state.db.lock().await;
        let ids = db.list_queue_task_ids_by_states(&["audio", "vad", "asr", "wait", "paused"])?;
        for id in &ids {
            db.update_task_state(id, "cancel", None, None)?;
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
        state.events.emit_event(&app, "task-updated", &json!({ "bulk": true }));
    }
    Ok(ids.len())
}

#[tauri::command]
async fn clear_stopped_queue_tasks(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<String>, String> {
    let (ids, orphans) = {
        let mut db = state.db.lock().await;
        let ids = db.list_queue_task_ids_by_states(&["cancel", "error"])?;
        let orphans = db.delete_tasks_by_ids(&ids)?;
        (ids, orphans)
    };
    remove_orphan_cache_dirs(orphans);
    if !ids.is_empty() {
        state.events.emit_event(&app, "tasks-cleared", &json!({ "deletedIds": ids }));
    }
    Ok(ids)
}

#[tauri::command]
async fn clear_queue(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<String>, String> {
    let ids = {
        let db = state.db.lock().await;
        db.list_task_ids_by_archived(false)?
    };
    let active_id = state.active_task_id.lock().await.clone();
    if let Some(aid) = active_id {
        if ids.iter().any(|id| id == &aid) {
            state.abort_active_task(&aid).await;
        }
    }
    let orphans = {
        let mut db = state.db.lock().await;
        db.delete_tasks_by_ids(&ids)?
    };
    remove_orphan_cache_dirs(orphans);
    if !ids.is_empty() {
        state.events.emit_event(&app, "tasks-cleared", &json!({ "deletedIds": ids }));
    }
    Ok(ids)
}

#[tauri::command]
async fn clear_history(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<String>, String> {
    let (ids, orphans) = {
        let mut db = state.db.lock().await;
        let ids = db.list_task_ids_by_archived(true)?;
        let orphans = db.delete_tasks_by_ids(&ids)?;
        (ids, orphans)
    };
    remove_orphan_cache_dirs(orphans);
    if !ids.is_empty() {
        state.events.emit_event(&app, "tasks-cleared", &json!({ "deletedIds": ids }));
    }
    Ok(ids)
}

#[tauri::command]
async fn prioritize_task(
    app: AppHandle,
    state: State<'_, AppState>,
    task_id: String,
) -> Result<(), String> {
    let db = state.db.lock().await;
    db.move_task_to_top(&task_id)?;
    drop(db);
    state
        .events
        .emit_event(&app, "task-updated", &json!({ "taskId": task_id, "reordered": true }));
    Ok(())
}

#[tauri::command]
async fn reorder_queue_tasks(
    app: AppHandle,
    state: State<'_, AppState>,
    task_ids: Vec<String>,
) -> Result<usize, String> {
    let order = {
        let mut db = state.db.lock().await;
        db.reorder_queue_tasks(&task_ids)?
    };
    state
        .events
        .emit_event(&app, "task-updated", &json!({ "bulk": true, "reordered": true }));
    Ok(order.len())
}

#[tauri::command]
async fn rerun_with_hotwords(
    app: AppHandle,
    state: State<'_, AppState>,
    parent_task_id: String,
    hotwords: Vec<String>,
) -> Result<TaskRecord, String> {
    let active_model_id = models::normalize_model_id(&state.config.lock().await.get().model_id);
    let spec = models::get_model_spec(&active_model_id);
    if !spec.supports_hotwords {
        return Err(format!("当前模型 {} 不支持热词", spec.name));
    }

    let parent = {
        let db = state.db.lock().await;
        db.get_task(&parent_task_id)?
            .ok_or_else(|| "原任务不存在".to_string())?
    };

    // Reuse parent cache if audio.wav + vad.json still exist
    let reuse_cache = parent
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
        parent_task_id: Some(parent.id.clone()),
        file_name: parent.file_name,
        source_path: parent.source_path,
        source_dir: parent.source_dir,
        file_size_bytes: parent.file_size_bytes,
        duration_ms: parent.duration_ms,
        state: "wait".to_string(),
        error_code: None,
        error_message: None,
        total_segments: 0,
        done_segments: 0,
        elapsed_ms: 0,
        model_id: active_model_id,
        hotwords: Some(hotwords),
        waveform: if reuse_cache { parent.waveform } else { Vec::new() },
        saved_paths: Vec::new(),
        cache_dir: if reuse_cache { parent.cache_dir } else { None },
        is_archived: false,
        created_at: now,
        updated_at: now,
        char_count: 0,
        vad_segments: None,
        origin: "ui".to_string(),
    };

    let db = state.db.lock().await;
    db.insert_task(&new_task)?;
    db.move_task_to_top(&new_task.id)?;
    drop(db);

    state.events.emit_event(&app, "tasks-enqueued", &vec![new_task.clone()]);
    trigger_queue_runner(app);
    Ok(new_task)
}

#[tauri::command]
async fn rerun_with_current_model(
    app: AppHandle,
    state: State<'_, AppState>,
    parent_task_id: String,
) -> Result<TaskRecord, String> {
    let active_model_id = models::normalize_model_id(&state.config.lock().await.get().model_id);
    let parent = {
        let db = state.db.lock().await;
        db.get_task(&parent_task_id)?
            .ok_or_else(|| "原任务不存在".to_string())?
    };

    let reuse_cache = parent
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
        parent_task_id: Some(parent.id.clone()),
        file_name: parent.file_name,
        source_path: parent.source_path,
        source_dir: parent.source_dir,
        file_size_bytes: parent.file_size_bytes,
        duration_ms: parent.duration_ms,
        state: "wait".to_string(),
        error_code: None,
        error_message: None,
        total_segments: 0,
        done_segments: 0,
        elapsed_ms: 0,
        model_id: active_model_id,
        hotwords: None,
        waveform: if reuse_cache { parent.waveform } else { Vec::new() },
        saved_paths: Vec::new(),
        cache_dir: if reuse_cache { parent.cache_dir } else { None },
        is_archived: false,
        created_at: now,
        updated_at: now,
        char_count: 0,
        vad_segments: None,
        origin: "ui".to_string(),
    };

    let db = state.db.lock().await;
    db.insert_task(&new_task)?;
    db.move_task_to_top(&new_task.id)?;
    drop(db);

    state.events.emit_event(&app, "tasks-enqueued", &vec![new_task.clone()]);
    trigger_queue_runner(app);
    Ok(new_task)
}

#[tauri::command]
async fn archive_task(
    app: AppHandle,
    state: State<'_, AppState>,
    task_id: String,
    archived: bool,
) -> Result<(), String> {
    let db = state.db.lock().await;
    db.set_task_archived(&task_id, archived)?;
    let _ = app.emit("task-updated", json!({ "taskId": task_id }));
    Ok(())
}

#[tauri::command]
async fn delete_task(
    app: AppHandle,
    state: State<'_, AppState>,
    task_id: String,
    remove_cache: bool,
) -> Result<(), String> {
    state.abort_active_task(&task_id).await;
    let orphans = {
        let mut db = state.db.lock().await;
        db.delete_tasks_by_ids(&[task_id.clone()])?
    };
    if remove_cache {
        remove_orphan_cache_dirs(orphans);
    }
    let _ = app.emit("task-deleted", json!({ "taskId": task_id }));
    Ok(())
}

#[tauri::command]
async fn update_segment_text(
    state: State<'_, AppState>,
    task_id: String,
    idx: i64,
    new_text: String,
) -> Result<i64, String> {
    let db = state.db.lock().await;
    db.update_segment_text(&task_id, idx, &new_text)
}

#[tauri::command]
async fn update_task_hotwords(
    app: AppHandle,
    state: State<'_, AppState>,
    task_id: String,
    hotwords: Vec<String>,
) -> Result<(), String> {
    let cleaned: Vec<String> = {
        let mut out = Vec::new();
        for w in hotwords {
            let t = w.trim().to_string();
            if !t.is_empty() && !out.contains(&t) {
                out.push(t);
            }
        }
        out
    };
    let db = state.db.lock().await;
    db.update_task_hotwords(&task_id, &cleaned)?;
    drop(db);
    let _ = app.emit("task-updated", json!({ "taskId": task_id }));
    Ok(())
}

#[tauri::command]
async fn get_task_plain_text(
    state: State<'_, AppState>,
    task_id: String,
) -> Result<String, String> {
    let cfg = state.config.lock().await.get();
    let db = state.db.lock().await;
    let segs = db.get_segments(&task_id)?;
    Ok(format_paragraphs(&segs, &FillerOptions::from_config(&cfg)))
}

#[tauri::command]
async fn export_task_to_path(
    state: State<'_, AppState>,
    task_id: String,
    format: String,
    target_path: String,
) -> Result<String, String> {
    let cfg = state.config.lock().await.get();
    let (file_name, segs) = {
        let db = state.db.lock().await;
        let t = db.get_task(&task_id)?.ok_or_else(|| "任务不存在".to_string())?;
        let s = db.get_segments(&task_id)?;
        (t.file_name, s)
    };
    let path = PathBuf::from(target_path.trim());
    write_export_file(&path, &file_name, &segs, &format, &FillerOptions::from_config(&cfg))?;
    Ok(path.to_string_lossy().to_string())
}

#[tauri::command]
async fn open_path_in_shell(app: AppHandle, path: String) -> Result<(), String> {
    let p = Path::new(path.trim());
    if !p.exists() {
        return Err("目标路径不存在。".to_string());
    }
    app.opener()
        .open_path(p.to_string_lossy().to_string(), None::<&str>)
        .map_err(|e| format!("打开目录失败: {}", e))
}

#[tauri::command]
async fn has_active_work(state: State<'_, AppState>) -> Result<bool, String> {
    let busy = *state.queue_busy.lock().await;
    let dl = *state.download_active.lock().await;
    Ok(busy || dl)
}

#[tauri::command]
async fn quit_app(app: AppHandle) -> Result<(), String> {
    graceful_shutdown(&app, "应用正在退出…").await;
    Ok(())
}

#[tauri::command]
async fn get_ai_control_status(app: AppHandle) -> Result<AiControlStatus, String> {
    Ok(get_ai_control_status_snapshot(&app).await)
}

#[tauri::command]
async fn reset_ai_control_token(app: AppHandle) -> Result<AiControlStatus, String> {
    api_server::reset_api_token(&app).await?;
    Ok(get_ai_control_status_snapshot(&app).await)
}

#[tauri::command]
fn get_config_file_path() -> String {
    config_path().to_string_lossy().to_string()
}

fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    let show = MenuItem::with_id(app, "show", "显示主窗口", true, None::<&str>)?;
    let release = MenuItem::with_id(app, "release", "释放显存", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "退出并释放显存", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &release, &quit])?;

    let mut builder = TrayIconBuilder::new()
        .menu(&menu)
        .tooltip("声印 · VoiceInk")
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => {
                let _ = ensure_main_window(app);
            }
            "release" => {
                let app_clone = app.clone();
                tauri::async_runtime::spawn(async move {
                    let st = app_clone.state::<AppState>();
                    st.shutdown_worker(&app_clone, "待机 · 显存已释放").await;
                });
            }
            "quit" => {
                let app_clone = app.clone();
                tauri::async_runtime::spawn(async move {
                    graceful_shutdown(&app_clone, "应用正在退出…").await;
                });
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let _ = ensure_main_window(tray.app_handle());
            }
        });

    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    let _ = builder.build(app)?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = ensure_dirs();
    let is_headless = std::env::args().any(|a| a == "--headless");
    std::panic::set_hook(Box::new(|info| {
        let log_path = paths::logs_dir().join("panic.log");
        if let Some(parent) = log_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
        {
            use std::io::Write;
            let ts = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
            let _ = writeln!(f, "[{}] PANIC: {}", ts, info);
        }
    }));
    let cfg_mgr = ConfigManager::load_or_init(config_path());
    let initial_ai_cfg = cfg_mgr.get().ai_control.clone();
    if is_headless && !initial_ai_cfg.enabled {
        std::process::exit(2);
    }

    let db = Database::open(&db_path()).expect("无法初始化 SQLite 数据库");
    let app_state = AppState::new(
        cfg_mgr,
        db,
        if is_headless { "headless" } else { "gui" },
        is_headless,
    );

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            let arg_headless = argv.iter().any(|a| a == "--headless");
            if !arg_headless {
                let _ = ensure_main_window(app);
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .manage(app_state)
        .setup(move |app| {
            if !is_headless || initial_ai_cfg.headless_show_tray {
                let _ = setup_tray(app.handle());
            }
            if !is_headless {
                let _ = ensure_main_window(app.handle());
            }

            if initial_ai_cfg.enabled {
                let app_api = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    let _ = api_server::start_api_server(&app_api).await;
                });
            }

            spawn_background_monitors(app.handle().clone());

            // Auto preload model if policy == auto and environment + weights are ready
            let app_clone = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let st = app_clone.state::<AppState>();
                let cfg = st.config.lock().await.get();
                if cfg.load_policy == "auto" {
                    let cfg_for_cache = cfg.clone();
                    let report = tauri::async_runtime::spawn_blocking(move || run_preflight(&cfg))
                        .await
                        .ok();
                    if let Some(r) = report {
                        st.update_preflight_cache(&cfg_for_cache, &r).await;
                        if r.all_ok && r.models.ready {
                            let _ = st.ensure_models_loaded(&app_clone).await;
                        }
                    }
                }
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::Focused(true) = event {
                let app = window.app_handle().clone();
                tauri::async_runtime::spawn(async move {
                    let st = app.state::<AppState>();
                    let outcome = st.config.lock().await.reload_if_changed(false);
                    if outcome.changed {
                        let _ = app.emit("config-updated", outcome.config);
                    }
                    if let Some(err) = outcome.error {
                        let _ = app.emit("config-error", err);
                    }
                });
            } else if let WindowEvent::CloseRequested { api, .. } = event {
                let app = window.app_handle().clone();
                api.prevent_close();
                tauri::async_runtime::spawn(async move {
                    let st = app.state::<AppState>();
                    let close_behavior = st.config.lock().await.get().close_behavior;
                    if close_behavior == "tray" {
                        if let Some(w) = app.get_webview_window("main") {
                            let _ = w.hide();
                        }
                    } else {
                        let busy = *st.queue_busy.lock().await || *st.download_active.lock().await;
                        if busy {
                            let _ = app.emit("request-quit-confirm", true);
                        } else {
                            graceful_shutdown(&app, "应用正在退出…").await;
                        }
                    }
                });
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_config,
            save_config,
            run_preflight_check,
            use_detected_model_cache,
            get_model_state,
            load_model,
            release_vram,
            start_model_download,
            pause_model_download,
            switch_model,
            list_tasks,
            get_task_detail,
            enqueue_paths,
            pause_or_resume_task,
            resume_task_with_strategy,
            requeue_task,
            cancel_task,
            start_all_queue_tasks,
            cancel_all_queue_tasks,
            clear_stopped_queue_tasks,
            clear_queue,
            clear_history,
            prioritize_task,
            reorder_queue_tasks,
            rerun_with_hotwords,
            rerun_with_current_model,
            archive_task,
            delete_task,
            update_segment_text,
            update_task_hotwords,
            get_task_plain_text,
            export_task_to_path,
            open_path_in_shell,
            has_active_work,
            quit_app,
            get_ai_control_status,
            set_ai_control_enabled,
            reset_ai_control_token,
            get_config_file_path,
        ])
        .run(tauri::generate_context!())
        .expect("error while running VoiceInk");
}
