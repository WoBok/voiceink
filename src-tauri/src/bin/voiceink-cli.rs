use clap::{Parser, Subcommand};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::time::Duration;
use voiceink_lib::ai_client::{
    call_api_json, discover_live_runtime, ensure_console_utf8, ensure_live_runtime,
    make_error_envelope, offline_export, offline_export_batch, offline_get_config,
    offline_get_task, offline_get_transcript, offline_list_tasks, offline_search, offline_status,
    resolve_to_abs_string, url_encode_component,
};

#[derive(Parser)]
#[command(name = "voiceink-cli", version, about = "VoiceInk 本地转写 CLI 工具")]
struct Cli {
    /// 输出纯 JSON 结果
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// 查看运行状态、模型与队列概况
    Status {
        #[arg(long)]
        include_preflight: bool,
    },
    /// 执行 5 项运行环境体检
    Preflight {
        #[arg(long, default_value_t = true)]
        reload_config: bool,
    },
    /// 提交音视频文件或文件夹进行本地转写
    Transcribe {
        /// 音视频文件或目录路径，支持相对路径自动解析
        #[arg(required = true)]
        paths: Vec<String>,
        #[arg(long)]
        model: Option<String>,
        #[arg(long = "hotword")]
        hotwords: Vec<String>,
        #[arg(long)]
        wait_seconds: Option<u64>,
        #[arg(long)]
        idempotency_key: Option<String>,
        #[arg(long, default_value = "reuse_active")]
        dedupe: String,
        #[arg(long)]
        max_files: Option<usize>,
        #[arg(long)]
        no_auto_start: bool,
    },
    /// 任务队列与历史记录操作
    Tasks {
        #[command(subcommand)]
        action: TaskCommands,
    },
    /// 读取指定任务的转写文稿
    Transcript {
        task_id: String,
        #[arg(long, default_value = "plain")]
        format: String,
        #[arg(long)]
        raw: bool,
        #[arg(long, default_value_t = 0)]
        offset_chars: usize,
        #[arg(long, default_value_t = 8000)]
        limit_chars: usize,
        #[arg(long)]
        start_segment: Option<i64>,
        #[arg(long)]
        end_segment: Option<i64>,
        #[arg(long, default_value = "inline")]
        output_mode: String,
    },
    /// 全文检索历史与队列文稿
    Search {
        query: String,
        #[arg(long)]
        archived: Option<bool>,
        #[arg(long, default_value_t = 20)]
        limit: usize,
        #[arg(long, default_value_t = 120)]
        snippet_chars: usize,
    },
    /// 导出任务文稿为文件（支持传入文件夹及多个 taskId 批量导出）
    Export {
        #[arg(required = true)]
        task_ids: Vec<String>,
        #[arg(long, default_value = "txt")]
        format: String,
        #[arg(long)]
        output_path: Option<String>,
        #[arg(long)]
        raw: bool,
        #[arg(long)]
        overwrite: bool,
    },
    /// 回写校对后的分段文本
    Segments {
        #[command(subcommand)]
        action: SegmentCommands,
    },
    /// 模型加载、切换、显存释放与下载管理
    Model {
        #[command(subcommand)]
        action: ModelCommands,
    },
    /// 读取或更新全局/任务配置
    Config {
        #[command(subcommand)]
        action: ConfigCommands,
    },
    /// 查询或更新全局/任务级热词与过滤规则
    Rules {
        #[command(subcommand)]
        action: RulesCommands,
    },
    /// 订阅实时 SSE 事件流
    Events {
        #[arg(long)]
        task_id: Option<String>,
        #[arg(long)]
        types: Option<String>,
    },
}

#[derive(Subcommand)]
enum TaskCommands {
    List {
        #[arg(long)]
        archived: Option<bool>,
        #[arg(long)]
        state: Option<String>,
        #[arg(long)]
        query: Option<String>,
        #[arg(long, default_value_t = 50)]
        limit: usize,
        #[arg(long, default_value_t = 0)]
        offset: usize,
    },
    Get {
        task_id: String,
    },
    Wait {
        task_id: String,
        #[arg(long, default_value_t = 60)]
        timeout_seconds: u64,
        #[arg(long)]
        until_states: Option<String>,
    },
    Pause {
        task_id: String,
    },
    Resume {
        task_id: String,
        #[arg(long)]
        strategy: Option<String>,
    },
    Cancel {
        task_id: String,
    },
    Rerun {
        task_id: String,
        #[arg(long = "hotword")]
        hotwords: Vec<String>,
        #[arg(long)]
        use_current_model: bool,
    },
    Delete {
        task_id: String,
        #[arg(long)]
        keep_cache: bool,
    },
    Prioritize {
        task_id: String,
    },
    Archive {
        task_id: String,
    },
    Unarchive {
        task_id: String,
    },
    StartAll,
    PauseAll,
    CancelAll,
    ClearStopped,
    ClearQueue,
    Reorder {
        #[arg(required = true)]
        task_ids: Vec<String>,
    },
}

#[derive(Subcommand)]
enum SegmentCommands {
    Update {
        task_id: String,
        #[arg(long)]
        idx: Option<i64>,
        #[arg(long)]
        text: Option<String>,
        #[arg(long)]
        from_json: Option<String>,
    },
}

#[derive(Subcommand)]
enum ModelCommands {
    Load,
    Switch {
        model_id: String,
        #[arg(long)]
        force_pause: bool,
        #[arg(long)]
        pause_download: bool,
        #[arg(long)]
        auto_load: bool,
    },
    Release,
    Download {
        #[arg(required = true)]
        model_ids: Vec<String>,
        #[arg(long)]
        target_dir: Option<String>,
    },
    PauseDownload,
}

#[derive(Subcommand)]
enum ConfigCommands {
    Get {
        #[arg(long)]
        task_id: Option<String>,
    },
    Set {
        #[arg(long)]
        load_policy: Option<String>,
        #[arg(long)]
        idle_unload_minutes: Option<String>,
        #[arg(long)]
        batch_profile: Option<String>,
        #[arg(long)]
        auto_save: Option<bool>,
        #[arg(long)]
        auto_save_formats: Option<String>,
        #[arg(long)]
        save_mode: Option<String>,
        #[arg(long)]
        output_dir: Option<String>,
    },
}

#[derive(Subcommand)]
enum RulesCommands {
    Get {
        #[arg(long)]
        task_id: Option<String>,
    },
    Set {
        #[arg(long)]
        global_hotwords: Option<String>,
        #[arg(long = "add-hotword")]
        add_global_hotwords: Vec<String>,
        #[arg(long = "remove-hotword")]
        remove_global_hotwords: Vec<String>,
        #[arg(long)]
        filler_on: Option<bool>,
        #[arg(long)]
        filler_modal: Option<bool>,
        #[arg(long)]
        filler_stutter: Option<bool>,
        #[arg(long)]
        filler_phrase: Option<bool>,
        #[arg(long)]
        filler_words: Option<String>,
        #[arg(long = "add-filler-word")]
        add_filler_words: Vec<String>,
        #[arg(long = "remove-filler-word")]
        remove_filler_words: Vec<String>,
        #[arg(long)]
        filler_rules: Option<String>,
        #[arg(long = "add-filler-rule")]
        add_filler_rules: Vec<String>,
        #[arg(long = "remove-filler-rule")]
        remove_filler_rules: Vec<String>,
        #[arg(long)]
        task_id: Option<String>,
        #[arg(long = "task-hotword")]
        task_hotwords: Vec<String>,
        #[arg(long = "add-task-hotword")]
        add_task_hotwords: Vec<String>,
        #[arg(long = "remove-task-hotword")]
        remove_task_hotwords: Vec<String>,
    },
}

fn print_result(val: &Value, json_mode: bool) {
    if json_mode {
        println!("{}", serde_json::to_string(val).unwrap_or_else(|_| "{}".to_string()));
    } else {
        println!("{}", serde_json::to_string_pretty(val).unwrap_or_else(|_| "{}".to_string()));
    }
    if val.get("ok").and_then(|v| v.as_bool()) == Some(false) {
        std::process::exit(1);
    }
}

fn main() {
    ensure_console_utf8();
    let cli = Cli::parse();

    let result: Value = match cli.command {
        Commands::Status { include_preflight } => {
            if let Ok(Some(_)) = discover_live_runtime() {
                call_api_json(
                    "GET",
                    &format!("/v1/status?includePreflight={}", include_preflight),
                    None,
                    false,
                    30,
                )
            } else if include_preflight {
                call_api_json("GET", "/v1/status?includePreflight=true", None, true, 90)
            } else {
                offline_status()
            }
        }
        Commands::Preflight { reload_config } => call_api_json(
            "POST",
            "/v1/preflight",
            Some(&json!({ "reloadConfig": reload_config })),
            true,
            90,
        ),
        Commands::Transcribe {
            paths,
            model,
            hotwords,
            wait_seconds,
            idempotency_key,
            dedupe,
            max_files,
            no_auto_start,
        } => {
            let abs_paths: Vec<String> = paths.iter().map(|p| resolve_to_abs_string(p)).collect();
            let mut body = json!({
                "paths": abs_paths,
                "autoStart": !no_auto_start,
                "dedupe": dedupe,
            });
            if let Some(m) = model {
                body["modelId"] = json!(m);
            }
            if !hotwords.is_empty() {
                body["hotwords"] = json!(hotwords);
            }
            if let Some(w) = wait_seconds {
                body["waitSeconds"] = json!(w);
            }
            if let Some(k) = idempotency_key {
                body["idempotencyKey"] = json!(k);
            }
            if let Some(mx) = max_files {
                body["maxFiles"] = json!(mx);
            }
            let timeout = wait_seconds.unwrap_or(0).min(120) + 30;
            call_api_json("POST", "/v1/tasks", Some(&body), true, timeout)
        }
        Commands::Tasks { action } => match action {
            TaskCommands::List {
                archived,
                state,
                query,
                limit,
                offset,
            } => {
                if let Ok(Some(_)) = discover_live_runtime() {
                    let mut qs = format!("limit={}&offset={}", limit, offset);
                    if let Some(a) = archived {
                        qs.push_str(&format!("&archived={}", a));
                    }
                    if let Some(s) = state {
                        qs.push_str(&format!("&state={}", url_encode_component(&s)));
                    }
                    if let Some(q) = query {
                        qs.push_str(&format!("&query={}", url_encode_component(&q)));
                    }
                    call_api_json("GET", &format!("/v1/tasks?{}", qs), None, false, 20)
                } else {
                    offline_list_tasks(archived, state.as_deref(), query.as_deref(), limit, offset)
                }
            }
            TaskCommands::Get { task_id } => {
                if let Ok(Some(_)) = discover_live_runtime() {
                    call_api_json(
                        "GET",
                        &format!("/v1/tasks/{}", url_encode_component(&task_id)),
                        None,
                        false,
                        20,
                    )
                } else {
                    offline_get_task(&task_id)
                }
            }
            TaskCommands::Wait {
                task_id,
                timeout_seconds,
                until_states,
            } => {
                let mut qs = format!("timeoutSeconds={}", timeout_seconds);
                if let Some(u) = until_states {
                    qs.push_str(&format!("&untilStates={}", url_encode_component(&u)));
                }
                call_api_json(
                    "GET",
                    &format!("/v1/tasks/{}/wait?{}", url_encode_component(&task_id), qs),
                    None,
                    true,
                    timeout_seconds + 20,
                )
            }
            TaskCommands::Pause { task_id } => call_api_json(
                "POST",
                &format!("/v1/tasks/{}/control", url_encode_component(&task_id)),
                Some(&json!({ "action": "pause" })),
                true,
                30,
            ),
            TaskCommands::Resume { task_id, strategy } => {
                let mut body = json!({ "action": "resume" });
                if let Some(s) = strategy {
                    body["strategy"] = json!(s);
                }
                call_api_json(
                    "POST",
                    &format!("/v1/tasks/{}/control", url_encode_component(&task_id)),
                    Some(&body),
                    true,
                    60,
                )
            }
            TaskCommands::Cancel { task_id } => call_api_json(
                "POST",
                &format!("/v1/tasks/{}/control", url_encode_component(&task_id)),
                Some(&json!({ "action": "cancel" })),
                true,
                30,
            ),
            TaskCommands::Rerun {
                task_id,
                hotwords,
                use_current_model,
            } => {
                let mut body = json!({
                    "action": "rerun",
                    "useCurrentModel": use_current_model,
                });
                if !hotwords.is_empty() {
                    body["hotwords"] = json!(hotwords);
                }
                call_api_json(
                    "POST",
                    &format!("/v1/tasks/{}/control", url_encode_component(&task_id)),
                    Some(&body),
                    true,
                    30,
                )
            }
            TaskCommands::Delete {
                task_id,
                keep_cache,
            } => call_api_json(
                "DELETE",
                &format!(
                    "/v1/tasks/{}?deleteCache={}",
                    url_encode_component(&task_id),
                    !keep_cache
                ),
                None,
                true,
                30,
            ),
            TaskCommands::Prioritize { task_id } => call_api_json(
                "POST",
                &format!("/v1/tasks/{}/control", url_encode_component(&task_id)),
                Some(&json!({ "action": "prioritize" })),
                true,
                30,
            ),
            TaskCommands::Archive { task_id } => call_api_json(
                "POST",
                &format!("/v1/tasks/{}/control", url_encode_component(&task_id)),
                Some(&json!({ "action": "archive" })),
                true,
                30,
            ),
            TaskCommands::Unarchive { task_id } => call_api_json(
                "POST",
                &format!("/v1/tasks/{}/control", url_encode_component(&task_id)),
                Some(&json!({ "action": "unarchive" })),
                true,
                30,
            ),
            TaskCommands::StartAll => call_api_json(
                "POST",
                "/v1/queue/control",
                Some(&json!({ "action": "start_all" })),
                true,
                30,
            ),
            TaskCommands::PauseAll => call_api_json(
                "POST",
                "/v1/queue/control",
                Some(&json!({ "action": "pause_all" })),
                true,
                30,
            ),
            TaskCommands::CancelAll => call_api_json(
                "POST",
                "/v1/queue/control",
                Some(&json!({ "action": "cancel_all" })),
                true,
                30,
            ),
            TaskCommands::ClearStopped => call_api_json(
                "POST",
                "/v1/queue/control",
                Some(&json!({ "action": "clear_stopped" })),
                true,
                30,
            ),
            TaskCommands::ClearQueue => call_api_json(
                "POST",
                "/v1/queue/control",
                Some(&json!({ "action": "clear_queue" })),
                true,
                30,
            ),
            TaskCommands::Reorder { task_ids } => call_api_json(
                "POST",
                "/v1/queue/reorder",
                Some(&json!({ "taskIds": task_ids })),
                true,
                30,
            ),
        },
        Commands::Transcript {
            task_id,
            format,
            raw,
            offset_chars,
            limit_chars,
            start_segment,
            end_segment,
            output_mode,
        } => {
            let apply_filter = if raw { Some(false) } else { None };
            if let Ok(Some(_)) = discover_live_runtime() {
                let mut qs = format!(
                    "format={}&offsetChars={}&limitChars={}&outputMode={}",
                    url_encode_component(&format),
                    offset_chars,
                    limit_chars,
                    url_encode_component(&output_mode)
                );
                if raw {
                    qs.push_str("&applyFilter=false");
                }
                if let Some(st) = start_segment {
                    qs.push_str(&format!("&startSegment={}", st));
                }
                if let Some(ed) = end_segment {
                    qs.push_str(&format!("&endSegment={}", ed));
                }
                call_api_json(
                    "GET",
                    &format!("/v1/tasks/{}/transcript?{}", url_encode_component(&task_id), qs),
                    None,
                    false,
                    30,
                )
            } else {
                offline_get_transcript(
                    &task_id,
                    &format,
                    apply_filter,
                    offset_chars,
                    limit_chars,
                    start_segment,
                    end_segment,
                    &output_mode,
                )
            }
        }
        Commands::Search {
            query,
            archived,
            limit,
            snippet_chars,
        } => {
            if let Ok(Some(_)) = discover_live_runtime() {
                let mut qs = format!(
                    "query={}&limit={}&snippetChars={}",
                    url_encode_component(&query),
                    limit,
                    snippet_chars
                );
                if let Some(a) = archived {
                    qs.push_str(&format!("&archived={}", a));
                }
                call_api_json("GET", &format!("/v1/search?{}", qs), None, false, 20)
            } else {
                offline_search(&query, archived, limit, snippet_chars)
            }
        }
        Commands::Export {
            task_ids,
            format,
            output_path,
            raw,
            overwrite,
        } => {
            let abs_out = output_path.as_deref().map(resolve_to_abs_string);
            let apply_filter = if raw { Some(false) } else { None };
            if task_ids.len() == 1 {
                let task_id = &task_ids[0];
                if let Ok(Some(_)) = discover_live_runtime() {
                    let mut body = json!({
                        "format": format,
                        "overwrite": overwrite,
                    });
                    if let Some(ref p) = abs_out {
                        body["outputPath"] = json!(p);
                    }
                    if raw {
                        body["applyFilter"] = json!(false);
                    }
                    call_api_json(
                        "POST",
                        &format!("/v1/tasks/{}/export", url_encode_component(task_id)),
                        Some(&body),
                        false,
                        30,
                    )
                } else {
                    offline_export(task_id, &format, abs_out.as_deref(), apply_filter, overwrite)
                }
            } else if let Ok(Some(_)) = discover_live_runtime() {
                let mut body = json!({
                    "taskIds": task_ids,
                    "format": format,
                    "overwrite": overwrite,
                });
                if let Some(ref p) = abs_out {
                    body["outputDir"] = json!(p);
                }
                if raw {
                    body["applyFilter"] = json!(false);
                }
                call_api_json("POST", "/v1/tasks/export-batch", Some(&body), false, 60)
            } else {
                offline_export_batch(&task_ids, &format, abs_out.as_deref(), apply_filter, overwrite)
            }
        }
        Commands::Segments { action } => match action {
            SegmentCommands::Update {
                task_id,
                idx,
                text,
                from_json,
            } => {
                let updates: Result<Value, Value> = if let Some(path) = from_json {
                    match std::fs::read_to_string(&path) {
                        Ok(raw) => serde_json::from_str::<Value>(raw.trim_start_matches('\u{feff}'))
                            .map_err(|e| make_error_envelope("INVALID_JSON", &format!("解析 JSON 文件失败: {}", e), false, None)),
                        Err(e) => Err(make_error_envelope("IO_ERROR", &format!("读取文件失败: {}", e), false, None)),
                    }
                } else if let (Some(i), Some(t)) = (idx, text) {
                    Ok(json!([{ "idx": i, "text": t }]))
                } else {
                    Err(make_error_envelope(
                        "INVALID_ARGS",
                        "请同时提供 --idx 与 --text，或使用 --from-json <path>",
                        false,
                        None,
                    ))
                };
                match updates {
                    Ok(arr) => call_api_json(
                        "PATCH",
                        &format!("/v1/tasks/{}/segments", url_encode_component(&task_id)),
                        Some(&json!({ "updates": arr })),
                        true,
                        30,
                    ),
                    Err(err) => err,
                }
            }
        },
        Commands::Model { action } => match action {
            ModelCommands::Load => call_api_json("POST", "/v1/models/load", Some(&json!({})), true, 120),
            ModelCommands::Switch {
                model_id,
                force_pause,
                pause_download,
                auto_load,
            } => call_api_json(
                "POST",
                "/v1/models/switch",
                Some(&json!({
                    "modelId": model_id,
                    "forcePause": force_pause,
                    "pauseDownload": pause_download,
                    "autoLoad": auto_load,
                })),
                true,
                120,
            ),
            ModelCommands::Release => call_api_json("POST", "/v1/models/release", Some(&json!({})), true, 30),
            ModelCommands::Download {
                model_ids,
                target_dir,
            } => {
                let mut body = json!({ "modelIds": model_ids });
                if let Some(d) = target_dir {
                    body["targetDir"] = json!(resolve_to_abs_string(&d));
                }
                call_api_json("POST", "/v1/models/download", Some(&body), true, 30)
            }
            ModelCommands::PauseDownload => call_api_json("POST", "/v1/models/download/pause", Some(&json!({})), true, 30),
        },
        Commands::Config { action } => match action {
            ConfigCommands::Get { task_id } => {
                if let Ok(Some(_)) = discover_live_runtime() {
                    let path = match task_id.as_deref().filter(|s| !s.trim().is_empty()) {
                        Some(t) => format!("/v1/config?taskId={}", url_encode_component(t)),
                        None => "/v1/config".to_string(),
                    };
                    call_api_json("GET", &path, None, false, 20)
                } else {
                    offline_get_config(task_id.as_deref())
                }
            }
            ConfigCommands::Set {
                load_policy,
                idle_unload_minutes,
                batch_profile,
                auto_save,
                auto_save_formats,
                save_mode,
                output_dir,
            } => {
                let mut body = json!({});
                if let Some(v) = load_policy {
                    body["loadPolicy"] = json!(v);
                }
                if let Some(raw_idle) = idle_unload_minutes {
                    let t = raw_idle.trim().to_ascii_lowercase();
                    if t == "never" || t == "null" || t == "0" {
                        body["idleUnloadMinutes"] = Value::Null;
                    } else if let Ok(n) = t.parse::<u32>() {
                        body["idleUnloadMinutes"] = json!(n);
                    } else {
                        print_result(
                            &make_error_envelope("INVALID_CONFIG", "idle-unload-minutes 仅支持正整数或 never", false, None),
                            cli.json,
                        );
                        return;
                    }
                }
                if let Some(v) = batch_profile {
                    body["batchProfile"] = json!(v);
                }
                if let Some(v) = auto_save {
                    body["autoSave"] = json!(v);
                }
                if let Some(csv) = auto_save_formats {
                    let list: Vec<String> = csv
                        .split(',')
                        .map(|s| s.trim().trim_start_matches('.').to_string())
                        .filter(|s| !s.is_empty())
                        .collect();
                    body["autoSaveFormats"] = json!(list);
                }
                if let Some(v) = save_mode {
                    body["saveMode"] = json!(v);
                }
                if let Some(v) = output_dir {
                    body["outputDir"] = json!(resolve_to_abs_string(&v));
                }
                call_api_json("PATCH", "/v1/config", Some(&body), true, 30)
            }
        },
        Commands::Rules { action } => match action {
            RulesCommands::Get { task_id } => {
                if let Ok(Some(_)) = discover_live_runtime() {
                    let path = match task_id.as_deref().filter(|s| !s.trim().is_empty()) {
                        Some(t) => format!("/v1/rules?taskId={}", url_encode_component(t)),
                        None => "/v1/rules".to_string(),
                    };
                    call_api_json("GET", &path, None, false, 20)
                } else {
                    offline_get_config(task_id.as_deref())
                }
            }
            RulesCommands::Set {
                global_hotwords,
                add_global_hotwords,
                remove_global_hotwords,
                filler_on,
                filler_modal,
                filler_stutter,
                filler_phrase,
                filler_words,
                add_filler_words,
                remove_filler_words,
                filler_rules,
                add_filler_rules,
                remove_filler_rules,
                task_id,
                task_hotwords,
                add_task_hotwords,
                remove_task_hotwords,
            } => {
                let mut body = json!({});
                if let Some(v) = global_hotwords {
                    body["globalHotwords"] = json!(v);
                }
                if !add_global_hotwords.is_empty() {
                    body["addGlobalHotwords"] = json!(add_global_hotwords);
                }
                if !remove_global_hotwords.is_empty() {
                    body["removeGlobalHotwords"] = json!(remove_global_hotwords);
                }
                if let Some(v) = filler_on {
                    body["fillerOn"] = json!(v);
                }
                if filler_modal.is_some() || filler_stutter.is_some() || filler_phrase.is_some() {
                    let mut tiers = json!({});
                    if let Some(v) = filler_modal {
                        tiers["modal"] = json!(v);
                    }
                    if let Some(v) = filler_stutter {
                        tiers["stutter"] = json!(v);
                    }
                    if let Some(v) = filler_phrase {
                        tiers["phrase"] = json!(v);
                    }
                    body["fillerTiers"] = tiers;
                }
                if let Some(v) = filler_words {
                    body["fillerWords"] = json!(v);
                }
                if !add_filler_words.is_empty() {
                    body["addFillerWords"] = json!(add_filler_words);
                }
                if !remove_filler_words.is_empty() {
                    body["removeFillerWords"] = json!(remove_filler_words);
                }
                if let Some(v) = filler_rules {
                    body["fillerRules"] = json!(v);
                }
                if !add_filler_rules.is_empty() {
                    body["addFillerRules"] = json!(add_filler_rules);
                }
                if !remove_filler_rules.is_empty() {
                    body["removeFillerRules"] = json!(remove_filler_rules);
                }
                if let Some(v) = task_id {
                    body["taskId"] = json!(v);
                    if !task_hotwords.is_empty() {
                        body["taskHotwords"] = json!(task_hotwords);
                    }
                    if !add_task_hotwords.is_empty() {
                        body["addTaskHotwords"] = json!(add_task_hotwords);
                    }
                    if !remove_task_hotwords.is_empty() {
                        body["removeTaskHotwords"] = json!(remove_task_hotwords);
                    }
                }
                call_api_json("PATCH", "/v1/rules", Some(&body), true, 30)
            }
        },
        Commands::Events { task_id, types } => {
            let rt = match ensure_live_runtime(false) {
                Ok(r) => r,
                Err(e) => {
                    print_result(&e, cli.json);
                    return;
                }
            };
            let mut qs = Vec::new();
            if let Some(tid) = task_id {
                qs.push(format!("taskId={}", url_encode_component(&tid)));
            }
            if let Some(t) = types {
                qs.push(format!("types={}", url_encode_component(&t)));
            }
            let suffix = if qs.is_empty() {
                String::new()
            } else {
                format!("?{}", qs.join("&"))
            };
            let agent = ureq::AgentBuilder::new()
                .timeout_read(Duration::from_secs(3600))
                .build();
            let url = format!("http://{}:{}/v1/events{}", rt.host, rt.port, suffix);
            match agent
                .get(&url)
                .set("Authorization", &format!("Bearer {}", rt.token))
                .call()
            {
                Ok(resp) => {
                    let reader = BufReader::new(resp.into_reader());
                    for line in reader.lines().map_while(Result::ok) {
                        if let Some(data) = line.strip_prefix("data:") {
                            println!("{}", data.trim());
                        }
                    }
                    return;
                }
                Err(e) => make_error_envelope("SSE_ERROR", &format!("订阅事件流失败: {}", e), true, None),
            }
        }
    };

    print_result(&result, cli.json);
}
