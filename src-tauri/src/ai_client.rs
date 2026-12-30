use crate::api_server::RuntimeFile;
use crate::config::load_config_readonly;
use crate::core_service::{
    build_transcript_payload, export_task_core, export_tasks_batch_core, get_config_payload,
    search_history_payload, ApiError, TaskSummary, API_VERSION, DEFAULT_TRANSCRIPT_LIMIT_CHARS,
};
use crate::db::Database;
use crate::models::normalize_model_id;
use crate::paths::{apply_no_window_std, config_path, db_path, runtime_path};
use crate::preflight::check_models;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

#[cfg(windows)]
pub fn ensure_console_utf8() {
    unsafe {
        windows_sys::Win32::System::Console::SetConsoleOutputCP(65001);
        windows_sys::Win32::System::Console::SetConsoleCP(65001);
    }
}

#[cfg(not(windows))]
pub fn ensure_console_utf8() {}

#[cfg(windows)]
fn is_voiceink_pid_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, WaitForSingleObject,
        PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    };

    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, 0, pid);
        if handle.is_null() {
            return false;
        }
        let wait = WaitForSingleObject(handle, 0);
        if wait == WAIT_OBJECT_0 {
            CloseHandle(handle);
            return false;
        }
        let mut buf = [0u16; 1024];
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut size);
        CloseHandle(handle);
        if ok == 0 {
            return false;
        }
        let exe_path = String::from_utf16_lossy(&buf[..size as usize]).to_ascii_lowercase();
        exe_path.ends_with("\\voiceink.exe") || exe_path == "voiceink.exe"
    }
}

#[cfg(not(windows))]
fn is_voiceink_pid_alive(_pid: u32) -> bool {
    false
}

#[cfg(windows)]
struct LaunchMutexGuard {
    handle: windows_sys::Win32::Foundation::HANDLE,
}

#[cfg(windows)]
impl LaunchMutexGuard {
    fn acquire(timeout_ms: u32) -> Option<Self> {
        use windows_sys::Win32::Foundation::{WAIT_ABANDONED, WAIT_OBJECT_0};
        use windows_sys::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};

        let name: Vec<u16> = "Local\\VoiceInk_Headless_Launch_Mutex\0"
            .encode_utf16()
            .collect();
        unsafe {
            let handle = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
            if handle.is_null() {
                return None;
            }
            let wait = WaitForSingleObject(handle, timeout_ms);
            if wait == WAIT_OBJECT_0 || wait == WAIT_ABANDONED {
                Some(Self { handle })
            } else {
                windows_sys::Win32::Foundation::CloseHandle(handle);
                None
            }
        }
    }
}

#[cfg(windows)]
impl Drop for LaunchMutexGuard {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::System::Threading::ReleaseMutex(self.handle);
            windows_sys::Win32::Foundation::CloseHandle(self.handle);
        }
    }
}

#[cfg(not(windows))]
struct LaunchMutexGuard;

#[cfg(not(windows))]
impl LaunchMutexGuard {
    fn acquire(_timeout_ms: u32) -> Option<Self> {
        Some(Self)
    }
}

fn read_runtime_file() -> Option<RuntimeFile> {
    let raw = std::fs::read_to_string(runtime_path()).ok()?;
    serde_json::from_str(raw.trim_start_matches('\u{feff}')).ok()
}

fn verify_live_runtime(rt: &RuntimeFile) -> Result<bool, Value> {
    if rt.pid == 0 || !is_voiceink_pid_alive(rt.pid) {
        return Ok(false);
    }
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_millis(700))
        .build();
    let url = format!("http://{}:{}/v1/health", rt.host, rt.port);
    let Ok(resp) = agent.get(&url).call() else {
        return Ok(false);
    };
    let Ok(body): Result<Value, _> = resp.into_json() else {
        return Ok(false);
    };
    let api_ver = body
        .pointer("/data/apiVersion")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if api_ver != API_VERSION {
        return Err(make_error_envelope(
            "API_VERSION_MISMATCH",
            &format!("协议版本不匹配，当前客户端 v{}，宿主 v{}", API_VERSION, api_ver),
            false,
            Some("请升级 VoiceInk 或配套 CLI/MCP 程序"),
        ));
    }
    let inst_id = body
        .pointer("/data/instanceId")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    Ok(inst_id == rt.instance_id)
}

pub fn discover_live_runtime() -> Result<Option<RuntimeFile>, Value> {
    let Some(rt) = read_runtime_file() else {
        return Ok(None);
    };
    match verify_live_runtime(&rt)? {
        true => Ok(Some(rt)),
        false => Ok(None),
    }
}

pub fn find_voiceink_exe() -> Option<PathBuf> {
    if let Ok(cur) = std::env::current_exe() {
        if let Some(dir) = cur.parent() {
            let direct = dir.join("voiceink.exe");
            if direct.is_file() {
                return Some(direct);
            }
            if let Some(parent) = dir.parent() {
                let up = parent.join("voiceink.exe");
                if up.is_file() {
                    return Some(up);
                }
            }
        }
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let base = PathBuf::from(local);
        for candidate in [
            base.join("Programs").join("VoiceInk").join("voiceink.exe"),
            base.join("VoiceInk").join("voiceink.exe"),
        ] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

pub fn ensure_live_runtime(allow_spawn: bool) -> Result<RuntimeFile, Value> {
    if let Some(rt) = discover_live_runtime()? {
        return Ok(rt);
    }
    let cfg = load_config_readonly(&config_path());
    if !cfg.ai_control.enabled {
        return Err(make_error_envelope(
            "AI_CONTROL_DISABLED",
            "AI 控制接口尚未开启",
            false,
            Some("请先在 VoiceInk 设置中开启启用 AI 控制接口"),
        ));
    }
    if !allow_spawn || !cfg.ai_control.allow_headless_launch {
        return Err(make_error_envelope(
            "APP_NOT_RUNNING",
            "VoiceInk 未运行，且未启用后台静默启动",
            false,
            Some("请先启动 VoiceInk，或在设置中开启允许后台静默启动"),
        ));
    }

    let _guard = LaunchMutexGuard::acquire(15_000).ok_or_else(|| {
        make_error_envelope(
            "LAUNCH_LOCK_TIMEOUT",
            "等待后台服务启动锁超时",
            true,
            Some("请稍后重试"),
        )
    })?;

    // Double-check after acquiring mutex to avoid thundering herd
    if let Some(rt) = discover_live_runtime()? {
        return Ok(rt);
    }

    let exe = find_voiceink_exe().ok_or_else(|| {
        make_error_envelope(
            "VOICEINK_EXE_NOT_FOUND",
            "未找到 voiceink.exe 主程序",
            false,
            Some("请确认 voiceink-cli 与 voiceink.exe 位于同一安装目录"),
        )
    })?;

    let mut cmd = Command::new(&exe);
    cmd.arg("--headless");
    apply_no_window_std(&mut cmd);
    cmd.spawn().map_err(|e| {
        make_error_envelope(
            "HEADLESS_LAUNCH_FAILED",
            &format!("启动无头后台模式失败: {}", e),
            false,
            Some("请手动启动 VoiceInk 桌面端后重试"),
        )
    })?;

    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(12) {
        if let Some(rt) = discover_live_runtime()? {
            return Ok(rt);
        }
        std::thread::sleep(Duration::from_millis(150));
    }

    Err(make_error_envelope(
        "HEADLESS_LAUNCH_TIMEOUT",
        "等待无头后台服务就绪超时",
        true,
        Some("请检查配置或手动启动 VoiceInk 查看日志"),
    ))
}

pub fn make_error_envelope(
    code: &str,
    message: &str,
    retryable: bool,
    suggested_action: Option<&str>,
) -> Value {
    let mut err = json!({
        "code": code,
        "message": message,
        "retryable": retryable,
    });
    if let Some(act) = suggested_action {
        err["suggestedAction"] = json!(act);
    }
    json!({
        "ok": false,
        "error": err,
        "meta": {
            "apiVersion": API_VERSION
        }
    })
}

fn api_err_to_envelope(e: ApiError) -> Value {
    json!({
        "ok": false,
        "error": e,
        "meta": {
            "apiVersion": API_VERSION
        }
    })
}

pub fn ok_offline_envelope(data: Value, warnings: Vec<Value>) -> Value {
    let mut body = json!({
        "ok": true,
        "data": data,
        "meta": {
            "apiVersion": API_VERSION,
            "mode": "offline"
        }
    });
    if !warnings.is_empty() {
        body["warnings"] = Value::Array(warnings);
    }
    body
}

pub fn call_api_json(
    method: &str,
    path_and_query: &str,
    body: Option<&Value>,
    allow_spawn: bool,
    timeout_secs: u64,
) -> Value {
    let mut rt = match ensure_live_runtime(allow_spawn) {
        Ok(r) => r,
        Err(err) => return err,
    };

    for attempt in 0..2 {
        let agent = ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(timeout_secs.max(5)))
            .build();
        let url = format!("http://{}:{}{}", rt.host, rt.port, path_and_query);
        let auth = format!("Bearer {}", rt.token);
        let req = match method {
            "POST" => agent.post(&url),
            "PATCH" => agent.request("PATCH", &url),
            "DELETE" => agent.delete(&url),
            _ => agent.get(&url),
        }
        .set("Authorization", &auth);

        let result = match body {
            Some(b) => req.set("Content-Type", "application/json").send_json(b.clone()),
            None => req.call(),
        };

        match result {
            Ok(resp) => {
                return resp.into_json::<Value>().unwrap_or_else(|e| {
                    make_error_envelope("INVALID_RESPONSE", &format!("解析响应失败: {}", e), false, None)
                });
            }
            Err(ureq::Error::Status(401, _)) if attempt == 0 => {
                if let Ok(Some(fresh)) = discover_live_runtime() {
                    rt = fresh;
                    continue;
                }
                return make_error_envelope(
                    "UNAUTHORIZED",
                    "访问密钥已失效",
                    false,
                    Some("请重试以重新同步 runtime.json"),
                );
            }
            Err(ureq::Error::Status(_status, resp)) => {
                return resp.into_json::<Value>().unwrap_or_else(|_| {
                    make_error_envelope("HTTP_ERROR", "请求被宿主拒绝", false, None)
                });
            }
            Err(ureq::Error::Transport(t)) => {
                return make_error_envelope(
                    "TRANSPORT_ERROR",
                    &format!("连接本地服务失败: {}", t),
                    true,
                    Some("请检查 VoiceInk 是否仍在运行"),
                );
            }
        }
    }

    make_error_envelope("UNAUTHORIZED", "访问密钥校验失败", false, None)
}

pub fn offline_status() -> Value {
    let cfg = load_config_readonly(&config_path());
    let db_exists = db_path().is_file();
    let count = if db_exists {
        Database::open_readonly(&db_path())
            .and_then(|db| db.count_queue_tasks())
            .unwrap_or(0)
    } else {
        0
    };
    let active_model_id = normalize_model_id(&cfg.model_id);
    let (model_status, _) = check_models(&cfg.models_dir, &active_model_id);
    ok_offline_envelope(
        json!({
            "runtime": {
                "apiVersion": API_VERSION,
                "mode": "offline",
                "running": false,
                "aiControlEnabled": cfg.ai_control.enabled,
                "allowHeadlessLaunch": cfg.ai_control.allow_headless_launch,
                "allowDestructive": cfg.ai_control.allow_destructive,
            },
            "model": {
                "activeModelId": active_model_id,
                "modelsDir": cfg.models_dir,
                "available": model_status.available_models,
            },
            "queue": {
                "busy": false,
                "count": count,
            }
        }),
        Vec::new(),
    )
}

pub fn offline_get_config(task_id: Option<&str>) -> Value {
    let cfg = load_config_readonly(&config_path());
    let db_opt = if task_id.map(|s| !s.trim().is_empty()).unwrap_or(false) && db_path().is_file() {
        match Database::open_readonly(&db_path()) {
            Ok(d) => Some(d),
            Err(e) => return make_error_envelope("DB_ERROR", &e, false, None),
        }
    } else {
        None
    };
    match get_config_payload(&cfg, db_opt.as_ref(), task_id) {
        Ok(data) => ok_offline_envelope(data, Vec::new()),
        Err(e) => api_err_to_envelope(e),
    }
}

pub fn offline_list_tasks(
    archived: Option<bool>,
    state: Option<&str>,
    query: Option<&str>,
    limit: usize,
    offset: usize,
) -> Value {
    if !db_path().is_file() {
        return ok_offline_envelope(json!({ "tasks": [], "count": 0 }), Vec::new());
    }
    let db = match Database::open_readonly(&db_path()) {
        Ok(d) => d,
        Err(e) => return make_error_envelope("DB_ERROR", &e, false, None),
    };
    match db.list_tasks_filtered(archived, state, query, limit, offset) {
        Ok(rows) => {
            let summaries: Vec<TaskSummary> = rows.iter().map(TaskSummary::from).collect();
            ok_offline_envelope(json!({ "tasks": summaries, "count": summaries.len() }), Vec::new())
        }
        Err(e) => make_error_envelope("DB_ERROR", &e, false, None),
    }
}

pub fn offline_get_task(task_id: &str) -> Value {
    let db = match Database::open_readonly(&db_path()) {
        Ok(d) => d,
        Err(e) => return make_error_envelope("DB_ERROR", &e, false, None),
    };
    match db.get_task(task_id) {
        Ok(Some(t)) => ok_offline_envelope(serde_json::to_value(TaskSummary::from(&t)).unwrap_or(json!({})), Vec::new()),
        Ok(None) => make_error_envelope("TASK_NOT_FOUND", "任务不存在", false, None),
        Err(e) => make_error_envelope("DB_ERROR", &e, false, None),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn offline_get_transcript(
    task_id: &str,
    format: &str,
    apply_filter: Option<bool>,
    offset_chars: usize,
    limit_chars: usize,
    start_segment: Option<i64>,
    end_segment: Option<i64>,
    output_mode: &str,
) -> Value {
    let cfg = load_config_readonly(&config_path());
    let db = match Database::open_readonly(&db_path()) {
        Ok(d) => d,
        Err(e) => return make_error_envelope("DB_ERROR", &e, false, None),
    };
    match build_transcript_payload(
        &db,
        &cfg,
        task_id,
        format,
        apply_filter.unwrap_or(cfg.filler_on),
        offset_chars,
        limit_chars.max(1).min(200_000).min(if limit_chars == 0 { DEFAULT_TRANSCRIPT_LIMIT_CHARS } else { limit_chars }),
        start_segment,
        end_segment,
        output_mode,
    ) {
        Ok(p) => {
            let mut warnings = Vec::new();
            if !p.is_complete {
                warnings.push(json!({
                    "code": "TRANSCRIPT_INCOMPLETE",
                    "message": format!("任务当前状态为 {}，文稿尚未全部识别完成", p.state)
                }));
            }
            ok_offline_envelope(serde_json::to_value(p).unwrap_or(json!({})), warnings)
        }
        Err(e) => api_err_to_envelope(e),
    }
}

pub fn offline_search(query: &str, archived: Option<bool>, limit: usize, snippet_chars: usize) -> Value {
    if !db_path().is_file() {
        return ok_offline_envelope(json!({ "hits": [], "count": 0 }), Vec::new());
    }
    let db = match Database::open_readonly(&db_path()) {
        Ok(d) => d,
        Err(e) => return make_error_envelope("DB_ERROR", &e, false, None),
    };
    match search_history_payload(&db, query, archived, limit, snippet_chars) {
        Ok(hits) => ok_offline_envelope(json!({ "hits": hits, "count": hits.len() }), Vec::new()),
        Err(e) => api_err_to_envelope(e),
    }
}

pub fn offline_export(
    task_id: &str,
    format: &str,
    output_path: Option<&str>,
    apply_filter: Option<bool>,
    overwrite: bool,
) -> Value {
    let cfg = load_config_readonly(&config_path());
    let db = match Database::open_readonly(&db_path()) {
        Ok(d) => d,
        Err(e) => return make_error_envelope("DB_ERROR", &e, false, None),
    };
    match export_task_core(
        &db,
        &cfg,
        task_id,
        format,
        output_path,
        apply_filter.unwrap_or(cfg.filler_on),
        overwrite,
        cfg.ai_control.allow_destructive,
    ) {
        Ok(path) => ok_offline_envelope(json!({ "outputPath": path }), Vec::new()),
        Err(e) => api_err_to_envelope(e),
    }
}

pub fn offline_export_batch(
    task_ids: &[String],
    format: &str,
    output_dir: Option<&str>,
    apply_filter: Option<bool>,
    overwrite: bool,
) -> Value {
    let cfg = load_config_readonly(&config_path());
    let db = match Database::open_readonly(&db_path()) {
        Ok(d) => d,
        Err(e) => return make_error_envelope("DB_ERROR", &e, false, None),
    };
    match export_tasks_batch_core(
        &db,
        &cfg,
        task_ids,
        format,
        output_dir,
        apply_filter.unwrap_or(cfg.filler_on),
        overwrite,
        cfg.ai_control.allow_destructive,
    ) {
        Ok(data) => ok_offline_envelope(data, Vec::new()),
        Err(e) => api_err_to_envelope(e),
    }
}

pub fn resolve_to_abs_string(raw: &str) -> String {
    let p = PathBuf::from(raw.trim());
    if p.is_absolute() {
        return p.to_string_lossy().to_string();
    }
    std::env::current_dir()
        .map(|cwd| cwd.join(&p).to_string_lossy().to_string())
        .unwrap_or_else(|_| p.to_string_lossy().to_string())
}

pub fn url_encode_component(input: &str) -> String {
    let mut out = String::new();
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}
