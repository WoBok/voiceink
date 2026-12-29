use serde_json::{json, Value};
use std::io::{self, BufRead, Write};
use voiceink_lib::ai_client::{
    call_api_json, discover_live_runtime, ensure_console_utf8, offline_export, offline_get_task,
    offline_get_transcript, offline_list_tasks, offline_search, offline_status,
    resolve_to_abs_string, url_encode_component,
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
            "description": "控制任务状态：pause、resume、cancel 或 rerun。",
            "inputSchema": {
                "type": "object",
                "required": ["taskId", "action"],
                "properties": {
                    "taskId": { "type": "string" },
                    "action": { "type": "string", "enum": ["pause", "resume", "cancel", "rerun"] },
                    "strategy": { "type": "string", "enum": ["restart", "continue", "switch_back"] },
                    "hotwords": { "type": "array", "items": { "type": "string" } },
                    "useCurrentModel": { "type": "boolean" }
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
            "name": "export_transcript",
            "description": "导出任务文稿为 txt、srt 或 md 文件。覆盖已有文件需要 L3 权限。",
            "inputSchema": {
                "type": "object",
                "required": ["taskId"],
                "properties": {
                    "taskId": { "type": "string" },
                    "format": { "type": "string", "enum": ["txt", "srt", "md"] },
                    "outputPath": { "type": "string" },
                    "applyFilter": { "type": "boolean" },
                    "overwrite": { "type": "boolean" }
                }
            }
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
            "name": "update_rules",
            "description": "更新全局热词、口水词过滤规则或指定任务热词，写入前校验正则语法。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "globalHotwords": { "type": "string" },
                    "fillerOn": { "type": "boolean" },
                    "fillerTiers": { "type": "object" },
                    "fillerWords": { "type": "string" },
                    "fillerRules": { "type": "string" },
                    "taskId": { "type": "string" },
                    "taskHotwords": { "type": "array", "items": { "type": "string" } }
                }
            }
        }),
    ]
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
            let mut body = args.clone();
            if let Some(arr) = args.get("paths").and_then(|v| v.as_array()) {
                let abs: Vec<String> = arr
                    .iter()
                    .filter_map(|v| v.as_str())
                    .map(resolve_to_abs_string)
                    .collect();
                body["paths"] = json!(abs);
            }
            let wait = args.get("waitSeconds").and_then(|v| v.as_u64()).unwrap_or(0).min(120);
            call_api_json("POST", "/v1/tasks", Some(&body), true, wait + 30)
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
            let tid = args.get("taskId").and_then(|v| v.as_str()).unwrap_or("");
            let format = args.get("format").and_then(|v| v.as_str()).unwrap_or("txt");
            let out_path = args.get("outputPath").and_then(|v| v.as_str()).map(resolve_to_abs_string);
            let apply_filter = args.get("applyFilter").and_then(|v| v.as_bool());
            let overwrite = args.get("overwrite").and_then(|v| v.as_bool()).unwrap_or(false);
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
        "switch_model" => call_api_json("POST", "/v1/models/switch", Some(args), true, 120),
        "release_vram" => call_api_json("POST", "/v1/models/release", Some(&json!({})), true, 30),
        "download_model" => call_api_json("POST", "/v1/models/download", Some(args), true, 30),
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
    fn mcp_initialize_and_tools_list_return_15_tools() {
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
        assert_eq!(tools.len(), 15);
    }
}
