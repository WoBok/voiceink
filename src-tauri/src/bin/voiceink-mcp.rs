use serde_json::{json, Value};
use std::io::{self, BufRead, Write};
use voiceink_lib::ai_client::{
    call_api_json, discover_live_runtime, ensure_console_utf8, make_error_envelope,
    offline_export, offline_export_batch, offline_get_config, offline_get_task,
    offline_get_transcript, offline_list_tasks, offline_search, offline_status,
    url_encode_component,
};

pub fn tool_definitions() -> Vec<Value> {
    vec![
        json!({
            "name": "get_status",
            "description": "获取 VoiceInk 运行状态、当前模型、显存与队列概况。应用未运行时返回离线状态。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "includePreflight": { "type": "boolean", "description": "是否同时执行完整环境体检" }
                }
            }
        }),
        json!({
            "name": "run_preflight",
            "description": "执行 Python、PyTorch CUDA、FunASR、FFmpeg 与 NVIDIA 驱动 5 项环境体检。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "reloadConfig": { "type": "boolean" }
                }
            }
        }),
        json!({
            "name": "transcribe",
            "description": "提交音视频文件或文件夹进行本地转写。默认异步立即返回 taskId；短音频可设置 waitSeconds。",
            "inputSchema": {
                "type": "object",
                "required": ["paths"],
                "properties": {
                    "paths": { "type": "array", "items": { "type": "string" }, "description": "Windows 绝对路径列表" },
                    "modelId": { "type": "string", "enum": ["fun-asr-nano", "sensevoice-small"] },
                    "hotwords": { "type": "array", "items": { "type": "string" } },
                    "autoStart": { "type": "boolean" },
                    "waitSeconds": { "type": "integer", "minimum": 0, "maximum": 120 },
                    "idempotencyKey": { "type": "string" },
                    "dedupe": { "type": "string", "enum": ["reuse_active", "none"] },
                    "maxFiles": { "type": "integer" }
                }
            }
        }),
        json!({
            "name": "list_tasks",
            "description": "查询队列与历史记录列表，支持零启动离线直读。不返回波形和全文分段。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "archived": { "type": "boolean" },
                    "state": { "type": "string" },
                    "query": { "type": "string" },
                    "limit": { "type": "integer" },
                    "offset": { "type": "integer" }
                }
            }
        }),
        json!({
            "name": "get_task",
            "description": "获取单个任务的精简元数据与进度，支持零启动离线直读。",
            "inputSchema": {
                "type": "object",
                "required": ["taskId"],
                "properties": {
                    "taskId": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "wait_task",
            "description": "长轮询等待任务到达终态或指定状态。",
            "inputSchema": {
                "type": "object",
                "required": ["taskId"],
                "properties": {
                    "taskId": { "type": "string" },
                    "timeoutSeconds": { "type": "integer", "minimum": 1, "maximum": 300 },
                    "untilStates": { "type": "array", "items": { "type": "string" } }
                }
            }
        }),
        json!({
            "name": "control_task",
            "description": "控制单个任务：pause、resume、cancel、rerun、prioritize（插队置顶）、archive 或 unarchive。",
            "inputSchema": {
                "type": "object",
                "required": ["taskId", "action"],
                "properties": {
                    "taskId": { "type": "string" },
                    "action": { "type": "string", "enum": ["pause", "resume", "cancel", "rerun", "prioritize", "archive", "unarchive"] },
                    "strategy": { "type": "string", "enum": ["restart", "continue", "switch_back"] },
                    "hotwords": { "type": "array", "items": { "type": "string" } },
                    "useCurrentModel": { "type": "boolean" }
                }
            }
        }),
        json!({
            "name": "manage_queue",
            "description": "批量管理当前队列：start_all（全部开始）、pause_all（全部暂停）、cancel_all（全部取消）、reorder（按 taskIds 自定义排序）、clear_stopped 或 clear_queue（后两项需 L3 权限）。",
            "inputSchema": {
                "type": "object",
                "required": ["action"],
                "properties": {
                    "action": { "type": "string", "enum": ["start_all", "pause_all", "cancel_all", "clear_stopped", "clear_queue", "reorder"] },
                    "taskIds": { "type": "array", "items": { "type": "string" }, "description": "仅 action=reorder 时使用，按期望执行顺序排列的任务 ID 列表" }
                }
            }
        }),
        json!({
            "name": "delete_task",
            "description": "永久删除指定任务记录。属于 L3 破坏性操作，默认关闭。",
            "inputSchema": {
                "type": "object",
                "required": ["taskId"],
                "properties": {
                    "taskId": { "type": "string" },
                    "deleteCache": { "type": "boolean" }
                }
            }
        }),
        json!({
            "name": "get_transcript",
            "description": "分页读取任务文稿或导出为文件路径，避免超长课程撑爆上下文。支持零启动离线直读。",
            "inputSchema": {
                "type": "object",
                "required": ["taskId"],
                "properties": {
                    "taskId": { "type": "string" },
                    "format": { "type": "string", "enum": ["plain", "srt", "segments"] },
                    "applyFilter": { "type": "boolean" },
                    "offsetChars": { "type": "integer" },
                    "limitChars": { "type": "integer" },
                    "startSegment": { "type": "integer" },
                    "endSegment": { "type": "integer" },
                    "outputMode": { "type": "string", "enum": ["inline", "file"] }
                }
            }
        }),
        json!({
            "name": "search_history",
            "description": "全文检索历史与队列文稿，中文短词自动降级子串匹配。支持零启动离线直读。",
            "inputSchema": {
                "type": "object",
                "required": ["query"],
                "properties": {
                    "query": { "type": "string" },
                    "archived": { "type": "boolean" },
                    "limit": { "type": "integer" },
                    "snippetChars": { "type": "integer" }
                }
            }
        }),
        json!({
            "name": "update_segments",
            "description": "批量回写校对后的分段文稿到数据库并刷新全文检索索引与字数。",
            "inputSchema": {
                "type": "object",
                "required": ["taskId", "updates"],
                "properties": {
                    "taskId": { "type": "string" },
                    "updates": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "required": ["idx", "text"],
                            "properties": {
                                "idx": { "type": "integer" },
                                "text": { "type": "string" }
                            }
                        }
                    }
                }
            }
        }),
        json!({
            "name": "export_transcript",
            "description": "导出单个（taskId）或多个（taskIds）任务文稿为 txt、srt 或 md。outputPath/outputDir 支持直接传文件夹并自动按原视频名命名。覆盖已有文件需要 L3 权限。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "taskId": { "type": "string" },
                    "taskIds": { "type": "array", "items": { "type": "string" } },
                    "format": { "type": "string", "enum": ["txt", "srt", "md"] },
                    "outputPath": { "type": "string", "description": "Windows 绝对文件路径或文件夹路径" },
                    "outputDir": { "type": "string", "description": "批量导出目标文件夹绝对路径" },
                    "applyFilter": { "type": "boolean" },
                    "overwrite": { "type": "boolean" }
                }
            }
        }),
        json!({
            "name": "load_model",
            "description": "提前将当前识别模型加载到显存。",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "switch_model",
            "description": "切换识别模型 fun-asr-nano 或 sensevoice-small。",
            "inputSchema": {
                "type": "object",
                "required": ["modelId"],
                "properties": {
                    "modelId": { "type": "string", "enum": ["fun-asr-nano", "sensevoice-small"] },
                    "forcePause": { "type": "boolean" },
                    "pauseDownload": { "type": "boolean" },
                    "autoLoad": { "type": "boolean" }
                }
            }
        }),
        json!({
            "name": "release_vram",
            "description": "卸载推理进程并彻底释放显存。",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "download_model",
            "description": "从 ModelScope 下载指定识别模型权重。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "modelIds": { "type": "array", "items": { "type": "string" } },
                    "targetDir": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "pause_model_download",
            "description": "暂停当前正在进行的模型下载。",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "get_config",
            "description": "读取当前热词、口水词过滤规则、自动保存与性能配置，可选读取指定任务热词。支持零启动离线直读。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "taskId": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "update_config",
            "description": "更新安全范围内的软件设置（加载策略、闲置释放时间、批处理档位、自动保存与导出目录）。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "loadPolicy": { "type": "string", "enum": ["auto", "lazy"] },
                    "idleUnloadMinutes": { "type": ["integer", "null"] },
                    "batchProfile": { "type": "string", "enum": ["eco", "balanced", "fast"] },
                    "autoSave": { "type": "boolean" },
                    "autoSaveFormats": { "type": "array", "items": { "type": "string", "enum": ["txt", "srt", "md"] } },
                    "saveMode": { "type": "string", "enum": ["source", "custom"] },
                    "outputDir": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "update_rules",
            "description": "更新或增量增删全局热词、口水词过滤词、替换规则或任务热词，写入前校验正则语法。fillerTiers 支持部分字段更新。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "globalHotwords": { "type": "string" },
                    "addGlobalHotwords": { "type": "array", "items": { "type": "string" } },
                    "removeGlobalHotwords": { "type": "array", "items": { "type": "string" } },
                    "fillerOn": { "type": "boolean" },
                    "fillerTiers": {
                        "type": "object",
                        "properties": {
                            "modal": { "type": "boolean" },
                            "stutter": { "type": "boolean" },
                            "phrase": { "type": "boolean" }
                        }
                    },
                    "fillerWords": { "type": "string" },
                    "addFillerWords": { "type": "array", "items": { "type": "string" } },
                    "removeFillerWords": { "type": "array", "items": { "type": "string" } },
                    "fillerRules": { "type": "string" },
                    "addFillerRules": { "type": "array", "items": { "type": "string" } },
                    "removeFillerRules": { "type": "array", "items": { "type": "string" } },
                    "taskId": { "type": "string" },
                    "taskHotwords": { "type": "array", "items": { "type": "string" } },
                    "addTaskHotwords": { "type": "array", "items": { "type": "string" } },
                    "removeTaskHotwords": { "type": "array", "items": { "type": "string" } }
                }
            }
        }),
    ]
}

fn validate_abs_path(raw: &str, label: &str) -> Result<(), Value> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    if !std::path::Path::new(trimmed).is_absolute() {
        return Err(make_error_envelope(
            "RELATIVE_PATH_NOT_ALLOWED",
            &format!("{}必须为绝对路径: {}", label, trimmed),
            false,
            Some("请改传完整的 Windows 绝对路径，或使用 voiceink-cli 自动解析当前目录"),
        ));
    }
    Ok(())
}

fn dispatch_tool(name: &str, args: &Value) -> Value {
    let online = matches!(discover_live_runtime(), Ok(Some(_)));
    match name {
        "get_status" => {
            let inc = args.get("includePreflight").and_then(|v| v.as_bool()).unwrap_or(false);
            if online {
                call_api_json("GET", &format!("/v1/status?includePreflight={}", inc), None, false, 30)
            } else if inc {
                call_api_json("GET", "/v1/status?includePreflight=true", None, true, 90)
            } else {
                offline_status()
            }
        }
        "run_preflight" => call_api_json("POST", "/v1/preflight", Some(args), true, 90),
        "transcribe" => {
            if let Some(arr) = args.get("paths").and_then(|v| v.as_array()) {
                for p in arr.iter().filter_map(|v| v.as_str()) {
                    if let Err(err) = validate_abs_path(p, "音视频路径") {
                        return err;
                    }
                }
            }
            let wait = args.get("waitSeconds").and_then(|v| v.as_u64()).unwrap_or(0).min(120);
            call_api_json("POST", "/v1/tasks", Some(args), true, wait + 30)
        }
        "list_tasks" => {
            let archived = args.get("archived").and_then(|v| v.as_bool());
            let state = args.get("state").and_then(|v| v.as_str());
            let query = args.get("query").and_then(|v| v.as_str());
            let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(50) as usize;
            let offset = args.get("offset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            if online {
                let mut qs = format!("limit={}&offset={}", limit, offset);
                if let Some(a) = archived {
                    qs.push_str(&format!("&archived={}", a));
                }
                if let Some(s) = state {
                    qs.push_str(&format!("&state={}", url_encode_component(s)));
                }
                if let Some(q) = query {
                    qs.push_str(&format!("&query={}", url_encode_component(q)));
                }
                call_api_json("GET", &format!("/v1/tasks?{}", qs), None, false, 20)
            } else {
                offline_list_tasks(archived, state, query, limit, offset)
            }
        }
        "get_task" => {
            let tid = args.get("taskId").and_then(|v| v.as_str()).unwrap_or("");
            if online {
                call_api_json("GET", &format!("/v1/tasks/{}", url_encode_component(tid)), None, false, 20)
            } else {
                offline_get_task(tid)
            }
        }
        "wait_task" => {
            let tid = args.get("taskId").and_then(|v| v.as_str()).unwrap_or("");
            let timeout = args.get("timeoutSeconds").and_then(|v| v.as_u64()).unwrap_or(60).clamp(1, 300);
            let mut qs = format!("timeoutSeconds={}", timeout);
            if let Some(arr) = args.get("untilStates").and_then(|v| v.as_array()) {
                let joined: Vec<&str> = arr.iter().filter_map(|v| v.as_str()).collect();
                if !joined.is_empty() {
                    qs.push_str(&format!("&untilStates={}", url_encode_component(&joined.join(","))));
                }
            }
            call_api_json(
                "GET",
                &format!("/v1/tasks/{}/wait?{}", url_encode_component(tid), qs),
                None,
                true,
                timeout + 20,
            )
        }
        "control_task" => {
            let tid = args.get("taskId").and_then(|v| v.as_str()).unwrap_or("");
            call_api_json(
                "POST",
                &format!("/v1/tasks/{}/control", url_encode_component(tid)),
                Some(args),
                true,
                60,
            )
        }
        "manage_queue" => {
            let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("");
            if action == "reorder" {
                let ids = args.get("taskIds").cloned().unwrap_or_else(|| json!([]));
                call_api_json("POST", "/v1/queue/reorder", Some(&json!({ "taskIds": ids })), true, 30)
            } else {
                call_api_json("POST", "/v1/queue/control", Some(&json!({ "action": action })), true, 30)
            }
        }
        "update_segments" => {
            let tid = args.get("taskId").and_then(|v| v.as_str()).unwrap_or("");
            let updates = args.get("updates").cloned().unwrap_or_else(|| json!([]));
            call_api_json(
                "PATCH",
                &format!("/v1/tasks/{}/segments", url_encode_component(tid)),
                Some(&json!({ "updates": updates })),
                true,
                30,
            )
        }
        "delete_task" => {
            let tid = args.get("taskId").and_then(|v| v.as_str()).unwrap_or("");
            let del_cache = args.get("deleteCache").and_then(|v| v.as_bool()).unwrap_or(true);
            call_api_json(
                "DELETE",
                &format!("/v1/tasks/{}?deleteCache={}", url_encode_component(tid), del_cache),
                None,
                true,
                30,
            )
        }
        "get_transcript" => {
            let tid = args.get("taskId").and_then(|v| v.as_str()).unwrap_or("");
            let format = args.get("format").and_then(|v| v.as_str()).unwrap_or("plain");
            let apply_filter = args.get("applyFilter").and_then(|v| v.as_bool());
            let offset_chars = args.get("offsetChars").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            let limit_chars = args.get("limitChars").and_then(|v| v.as_u64()).unwrap_or(8000) as usize;
            let start_seg = args.get("startSegment").and_then(|v| v.as_i64());
            let end_seg = args.get("endSegment").and_then(|v| v.as_i64());
            let output_mode = args.get("outputMode").and_then(|v| v.as_str()).unwrap_or("inline");
            if online {
                let mut qs = format!(
                    "format={}&offsetChars={}&limitChars={}&outputMode={}",
                    url_encode_component(format),
                    offset_chars,
                    limit_chars,
                    url_encode_component(output_mode)
                );
                if let Some(af) = apply_filter {
                    qs.push_str(&format!("&applyFilter={}", af));
                }
                if let Some(st) = start_seg {
                    qs.push_str(&format!("&startSegment={}", st));
                }
                if let Some(ed) = end_seg {
                    qs.push_str(&format!("&endSegment={}", ed));
                }
                call_api_json(
                    "GET",
                    &format!("/v1/tasks/{}/transcript?{}", url_encode_component(tid), qs),
                    None,
                    false,
                    30,
                )
            } else {
                offline_get_transcript(
                    tid,
                    format,
                    apply_filter,
                    offset_chars,
                    limit_chars,
                    start_seg,
                    end_seg,
                    output_mode,
                )
            }
        }
        "search_history" => {
            let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
            let archived = args.get("archived").and_then(|v| v.as_bool());
            let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(20) as usize;
            let snippet_chars = args.get("snippetChars").and_then(|v| v.as_u64()).unwrap_or(120) as usize;
            if online {
                let mut qs = format!(
                    "query={}&limit={}&snippetChars={}",
                    url_encode_component(query),
                    limit,
                    snippet_chars
                );
                if let Some(a) = archived {
                    qs.push_str(&format!("&archived={}", a));
                }
                call_api_json("GET", &format!("/v1/search?{}", qs), None, false, 20)
            } else {
                offline_search(query, archived, limit, snippet_chars)
            }
        }
        "export_transcript" => {
            let format = args.get("format").and_then(|v| v.as_str()).unwrap_or("txt");
            let apply_filter = args.get("applyFilter").and_then(|v| v.as_bool());
            let overwrite = args.get("overwrite").and_then(|v| v.as_bool()).unwrap_or(false);
            if let Some(arr) = args.get("taskIds").and_then(|v| v.as_array()) {
                let ids: Vec<String> = arr
                    .iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect();
                let out_dir = args
                    .get("outputDir")
                    .or_else(|| args.get("outputPath"))
                    .and_then(|v| v.as_str())
                    .map(String::from);
                if let Some(ref d) = out_dir {
                    if let Err(err) = validate_abs_path(d, "导出目录") {
                        return err;
                    }
                }
                if online {
                    let mut body = json!({
                        "taskIds": ids,
                        "format": format,
                        "overwrite": overwrite,
                    });
                    if let Some(ref d) = out_dir {
                        body["outputDir"] = json!(d);
                    }
                    if let Some(af) = apply_filter {
                        body["applyFilter"] = json!(af);
                    }
                    call_api_json("POST", "/v1/tasks/export-batch", Some(&body), false, 60)
                } else {
                    offline_export_batch(&ids, format, out_dir.as_deref(), apply_filter, overwrite)
                }
            } else {
                let tid = args.get("taskId").and_then(|v| v.as_str()).unwrap_or("");
                if tid.trim().is_empty() {
                    return json!({
                        "ok": false,
                        "error": { "code": "MISSING_TASK_ID", "message": "请提供 taskId 或 taskIds" }
                    });
                }
                let out_path = args
                    .get("outputPath")
                    .or_else(|| args.get("outputDir"))
                    .and_then(|v| v.as_str())
                    .map(String::from);
                if let Some(ref p) = out_path {
                    if let Err(err) = validate_abs_path(p, "导出路径") {
                        return err;
                    }
                }
                if online {
                    let mut body = args.clone();
                    if let Some(ref p) = out_path {
                        body["outputPath"] = json!(p);
                    }
                    call_api_json(
                        "POST",
                        &format!("/v1/tasks/{}/export", url_encode_component(tid)),
                        Some(&body),
                        false,
                        30,
                    )
                } else {
                    offline_export(tid, format, out_path.as_deref(), apply_filter, overwrite)
                }
            }
        }
        "load_model" => call_api_json("POST", "/v1/models/load", Some(&json!({})), true, 120),
        "switch_model" => call_api_json("POST", "/v1/models/switch", Some(args), true, 120),
        "release_vram" => call_api_json("POST", "/v1/models/release", Some(&json!({})), true, 30),
        "download_model" => {
            if let Some(dir) = args.get("targetDir").and_then(|v| v.as_str()) {
                if let Err(err) = validate_abs_path(dir, "模型存放目录") {
                    return err;
                }
            }
            call_api_json("POST", "/v1/models/download", Some(args), true, 30)
        }
        "pause_model_download" => call_api_json("POST", "/v1/models/download/pause", Some(&json!({})), true, 30),
        "get_config" => {
            let tid = args.get("taskId").and_then(|v| v.as_str());
            if online {
                let path = match tid.filter(|s| !s.trim().is_empty()) {
                    Some(t) => format!("/v1/config?taskId={}", url_encode_component(t)),
                    None => "/v1/config".to_string(),
                };
                call_api_json("GET", &path, None, false, 20)
            } else {
                offline_get_config(tid)
            }
        }
        "update_config" => {
            if let Some(dir) = args.get("outputDir").and_then(|v| v.as_str()) {
                if let Err(err) = validate_abs_path(dir, "默认导出目录") {
                    return err;
                }
            }
            call_api_json("PATCH", "/v1/config", Some(args), true, 30)
        }
        "update_rules" => call_api_json("PATCH", "/v1/rules", Some(args), true, 30),
        _ => json!({
            "ok": false,
            "error": { "code": "UNKNOWN_TOOL", "message": format!("未知工具: {}", name) }
        }),
    }
}

pub fn handle_rpc_request(req: &Value) -> Option<Value> {
    let id = req.get("id").cloned();
    let method = req.get("method").and_then(|v| v.as_str()).unwrap_or("");

    // Notifications (no id) produce no response
    let resp_id = id?;

    let response = match method {
        "initialize" => json!({
            "jsonrpc": "2.0",
            "id": resp_id,
            "result": {
                "protocolVersion": "2024-11-05",
                "capabilities": { "tools": {} },
                "serverInfo": {
                    "name": "voiceink-mcp",
                    "version": env!("CARGO_PKG_VERSION")
                }
            }
        }),
        "ping" => json!({
            "jsonrpc": "2.0",
            "id": resp_id,
            "result": {}
        }),
        "tools/list" => json!({
            "jsonrpc": "2.0",
            "id": resp_id,
            "result": {
                "tools": tool_definitions()
            }
        }),
        "tools/call" => {
            let params = req.get("params").cloned().unwrap_or(json!({}));
            let tool_name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            let result = dispatch_tool(tool_name, &args);
            let is_err = result.get("ok").and_then(|v| v.as_bool()) == Some(false);
            let text = serde_json::to_string_pretty(&result).unwrap_or_else(|_| "{}".to_string());
            json!({
                "jsonrpc": "2.0",
                "id": resp_id,
                "result": {
                    "content": [{ "type": "text", "text": text }],
                    "isError": is_err
                }
            })
        }
        _ => json!({
            "jsonrpc": "2.0",
            "id": resp_id,
            "error": {
                "code": -32601,
                "message": format!("Method not found: {}", method)
            }
        }),
    };
    Some(response)
}

fn main() {
    ensure_console_utf8();
    let stdin = io::stdin();
    let mut stdout = io::stdout().lock();
    for line in stdin.lock().lines() {
        let Ok(raw) = line else { break };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(req) = serde_json::from_str::<Value>(trimmed) else {
            let err = json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": { "code": -32700, "message": "Parse error" }
            });
            let _ = writeln!(stdout, "{}", err);
            let _ = stdout.flush();
            continue;
        };
        if let Some(resp) = handle_rpc_request(&req) {
            let _ = writeln!(stdout, "{}", resp);
            let _ = stdout.flush();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_initialize_and_tools_list_return_21_tools() {
        let init_resp = handle_rpc_request(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {}
        }))
        .unwrap();
        assert_eq!(init_resp["result"]["serverInfo"]["name"], "voiceink-mcp");

        let list_resp = handle_rpc_request(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/list"
        }))
        .unwrap();
        let tools = list_resp["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 21);
    }

    #[test]
    fn mcp_export_transcript_rejects_relative_path() {
        let resp = dispatch_tool(
            "export_transcript",
            &json!({
                "taskId": "nonexistent_for_validation",
                "outputPath": "relative.txt"
            }),
        );
        assert_eq!(resp["ok"], false);
        assert_eq!(resp["error"]["code"], "RELATIVE_PATH_NOT_ALLOWED");

        let batch = dispatch_tool(
            "export_transcript",
            &json!({
                "taskIds": ["t1"],
                "outputDir": "relative\\dir"
            }),
        );
        assert_eq!(batch["ok"], false);
        assert_eq!(batch["error"]["code"], "RELATIVE_PATH_NOT_ALLOWED");
    }

    #[test]
    fn mcp_transcribe_rejects_relative_path() {
        let resp = dispatch_tool(
            "transcribe",
            &json!({
                "paths": ["relative\\demo.mp4"]
            }),
        );
        assert_eq!(resp["ok"], false);
        assert_eq!(resp["error"]["code"], "RELATIVE_PATH_NOT_ALLOWED");
    }
}
