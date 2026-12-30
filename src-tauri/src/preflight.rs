use crate::config::AppConfig;
use crate::models::{all_models, find_model_dir, find_vad_dir, get_model_spec, normalize_model_id};
use crate::paths::{apply_no_window_std, recommended_ffmpeg_exe, recommended_venv_python};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelEntryStatus {
    pub id: String,
    pub name: String,
    pub repo_id: String,
    pub ready: bool,
    pub dir: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuTelemetry {
    pub available: bool,
    pub name: String,
    pub used_mb: u64,
    pub total_mb: u64,
    pub driver_version: String,
    pub cuda_version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckItem {
    pub key: String,
    pub title: String,
    pub ok: bool,
    pub warn: bool,
    pub detail: String,
    pub code: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelStatus {
    pub ready: bool,
    pub any_ready: bool,
    pub active_model_id: String,
    pub active_dir: String,
    pub asr_dir: Option<String>,
    pub vad_dir: Option<String>,
    pub vad_ready: bool,
    pub detected_cache_dir: Option<String>,
    pub available_models: Vec<ModelEntryStatus>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedTools {
    pub python_path: Option<String>,
    pub python_source: String, // "manual" | "auto" | "none"
    pub ffmpeg_path: Option<String>,
    pub ffmpeg_source: String, // "manual" | "auto" | "none"
    pub models_dir: Option<String>,
    pub models_source: String, // "manual" | "cache" | "none"
    pub python_is_global: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreflightReport {
    pub passed: usize,
    pub total: usize,
    pub all_ok: bool,
    pub checks: Vec<CheckItem>,
    pub gpu: GpuTelemetry,
    pub tools: ResolvedTools,
    pub models: ModelStatus,
    pub agent_prompt: String,
    pub checked_at: i64,
}

#[derive(Debug, Clone)]
struct PythonProbe {
    path: String,
    exists: bool,
    version: String,
    is_x64: bool,
    is_venv: bool,
    torch_version: Option<String>,
    torch_cuda_ok: bool,
    torch_cuda_err: Option<String>,
    missing_deps: Vec<String>,
    deps_versions: String,
    probe_error: Option<String>,
}

pub fn query_gpu() -> GpuTelemetry {
    let mut output = None;
    for attempt in 0..2 {
        let mut cmd = Command::new("nvidia-smi");
        apply_no_window_std(&mut cmd);
        cmd.args([
            "--query-gpu=name,memory.used,memory.total,driver_version",
            "--format=csv,noheader,nounits",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

        if let Some(o) = run_command_with_timeout(cmd, Duration::from_secs(5)) {
            if o.status.success() {
                output = Some(o);
                break;
            }
        }
        if attempt == 0 {
            std::thread::sleep(Duration::from_millis(300));
        }
    }
    let output = match output {
        Some(o) => o,
        None => {
            return GpuTelemetry {
                available: false,
                name: "未检测到 NVIDIA GPU".to_string(),
                used_mb: 0,
                total_mb: 0,
                driver_version: String::new(),
                cuda_version: String::new(),
            };
        }
    };

    let text = String::from_utf8_lossy(&output.stdout);
    let first = text.lines().next().unwrap_or("").trim();
    let cols: Vec<&str> = first.split(',').map(|s| s.trim()).collect();
    if cols.len() < 4 {
        return GpuTelemetry {
            available: false,
            name: "NVIDIA GPU 信息解析失败".to_string(),
            used_mb: 0,
            total_mb: 0,
            driver_version: String::new(),
            cuda_version: String::new(),
        };
    }

    let cuda_version = query_nvidia_cuda_version();
    GpuTelemetry {
        available: true,
        name: cols[0].to_string(),
        used_mb: cols[1].parse::<u64>().unwrap_or(0),
        total_mb: cols[2].parse::<u64>().unwrap_or(0),
        driver_version: cols[3].to_string(),
        cuda_version,
    }
}

fn parse_cuda_version_from_nvidia_smi(output: &str) -> String {
    let Ok(re) = regex::Regex::new(r"CUDA(?:\s+[A-Za-z]+)*\s+Version:\s*([0-9]+(?:\.[0-9]+)*)") else {
        return String::new();
    };
    re.captures(output)
        .and_then(|caps| caps.get(1))
        .map(|m| m.as_str().to_string())
        .unwrap_or_default()
}

fn query_nvidia_cuda_version() -> String {
    static CACHED_CUDA_VERSION: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    if let Ok(guard) = CACHED_CUDA_VERSION.lock() {
        if let Some(ref cached) = *guard {
            if !cached.is_empty() {
                return cached.clone();
            }
        }
    }
    let mut cmd = Command::new("nvidia-smi");
    apply_no_window_std(&mut cmd);
    cmd.stdout(Stdio::piped()).stderr(Stdio::null());
    if let Some(o) = run_command_with_timeout(cmd, Duration::from_secs(5)) {
        let s = String::from_utf8_lossy(&o.stdout);
        let ver = parse_cuda_version_from_nvidia_smi(&s);
        if !ver.is_empty() {
            if let Ok(mut guard) = CACHED_CUDA_VERSION.lock() {
                *guard = Some(ver.clone());
            }
            return ver;
        }
    }
    String::new()
}

pub fn is_windows_store_stub(path: &str) -> bool {
    let norm = path.replace('/', "\\").to_lowercase();
    norm.contains("\\microsoft\\windowsapps\\python")
}

fn discover_python_candidates() -> Vec<String> {
    let mut cands: Vec<String> = Vec::new();
    let mut seen = std::collections::HashSet::new();

    let mut push = |p: String| {
        let trimmed = p.trim().trim_matches('"').to_string();
        if trimmed.is_empty() || is_windows_store_stub(&trimmed) {
            return;
        }
        if !Path::new(&trimmed).is_file() {
            return;
        }
        let key = trimmed.to_lowercase();
        if seen.insert(key) {
            cands.push(trimmed);
        }
    };

    // 1. VoiceInk dedicated venv
    push(recommended_venv_python().to_string_lossy().to_string());

    // 2. Sibling .venv next to executable
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            push(dir.join(".venv").join("Scripts").join("python.exe").to_string_lossy().to_string());
        }
    }

    // 3. Active virtual / conda env
    if let Ok(venv) = std::env::var("VIRTUAL_ENV") {
        push(PathBuf::from(venv).join("Scripts").join("python.exe").to_string_lossy().to_string());
    }
    if let Ok(conda) = std::env::var("CONDA_PREFIX") {
        push(PathBuf::from(conda).join("python.exe").to_string_lossy().to_string());
    }

    // 4. Windows Python Launcher `py -0p`
    let mut py_cmd = Command::new("py");
    apply_no_window_std(&mut py_cmd);
    py_cmd.args(["-0p"]).stdout(Stdio::piped()).stderr(Stdio::null());
    if let Some(o) = run_command_with_timeout(py_cmd, Duration::from_secs(5)) {
        let text = String::from_utf8_lossy(&o.stdout);
        for line in text.lines() {
            if let Some(idx) = line.find(|c: char| c.is_ascii_alphabetic()) {
                // Find Windows path starting with X:\
                if let Some(pos) = line.find(":\\") {
                    if pos >= 1 {
                        let start = pos - 1;
                        let _ = idx;
                        push(line[start..].trim().to_string());
                    }
                }
            }
        }
    }

    // 5. `where python`
    let mut where_cmd = Command::new("where");
    apply_no_window_std(&mut where_cmd);
    where_cmd.arg("python").stdout(Stdio::piped()).stderr(Stdio::null());
    if let Some(o) = run_command_with_timeout(where_cmd, Duration::from_secs(5)) {
        let text = String::from_utf8_lossy(&o.stdout);
        for line in text.lines() {
            push(line.trim().to_string());
        }
    }

    cands
}

fn probe_python(py_path: &str) -> PythonProbe {
    let p = Path::new(py_path);
    if !p.is_file() {
        return PythonProbe {
            path: py_path.to_string(),
            exists: false,
            version: String::new(),
            is_x64: false,
            is_venv: false,
            torch_version: None,
            torch_cuda_ok: false,
            torch_cuda_err: None,
            missing_deps: vec!["funasr", "modelscope", "torchaudio", "soundfile", "numpy"]
                .into_iter()
                .map(String::from)
                .collect(),
            deps_versions: String::new(),
            probe_error: None,
        };
    }

    let script = r#"
import json, platform, sys, importlib.util, importlib.metadata
info = {
    "version": platform.python_version(),
    "is_x64": platform.machine().lower() in ("amd64", "x86_64") and sys.maxsize > 2**32,
    "is_venv": sys.prefix != sys.base_prefix or "conda" in sys.executable.lower() or "envs" in sys.executable.lower(),
    "torch_version": None,
    "torch_cuda_ok": False,
    "torch_cuda_err": None,
    "missing_deps": [],
    "deps_versions": {},
}
try:
    import torch
    info["torch_version"] = getattr(torch, "__version__", "unknown")
    if torch.cuda.is_available():
        _ = torch.ones(1, device="cuda")
        info["torch_cuda_ok"] = True
    else:
        info["torch_cuda_err"] = "torch.cuda.is_available() == False"
except Exception as e:
    info["torch_cuda_err"] = f"{type(e).__name__}: {e}"

for pkg in ("funasr", "modelscope", "torchaudio", "soundfile", "numpy", "sentencepiece"):
    try:
        if importlib.util.find_spec(pkg) is None:
            info["missing_deps"].append(pkg)
            continue
        try:
            ver = importlib.metadata.version(pkg)
        except Exception:
            ver = "ok"
        info["deps_versions"][pkg] = str(ver)
    except Exception:
        info["missing_deps"].append(pkg)

print("__VOICEINK_JSON__" + json.dumps(info, ensure_ascii=False))
"#;

    let mut cmd = Command::new(py_path);
    apply_no_window_std(&mut cmd);
    cmd.env("PYTHONUTF8", "1")
        .args(["-c", script])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let Some(output) = run_command_with_timeout(cmd, Duration::from_secs(60)) else {
        return PythonProbe {
            path: py_path.to_string(),
            exists: true,
            version: String::new(),
            is_x64: false,
            is_venv: false,
            torch_version: None,
            torch_cuda_ok: false,
            torch_cuda_err: None,
            missing_deps: Vec::new(),
            deps_versions: String::new(),
            probe_error: Some("Python 探测超时（>60s）".to_string()),
        };
    };

    let stdout = String::from_utf8_lossy(&output.stdout);
    let json_line = stdout
        .lines()
        .find_map(|l| l.strip_prefix("__VOICEINK_JSON__"));
    let Some(raw) = json_line else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let first_err = stderr.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
        let detail = if first_err.is_empty() {
            "无法解析 Python 探测输出".to_string()
        } else {
            format!("无法解析 Python 探测输出（{}）", first_err)
        };
        return PythonProbe {
            path: py_path.to_string(),
            exists: true,
            version: String::new(),
            is_x64: false,
            is_venv: false,
            torch_version: None,
            torch_cuda_ok: false,
            torch_cuda_err: None,
            missing_deps: Vec::new(),
            deps_versions: String::new(),
            probe_error: Some(detail),
        };
    };

    let val: serde_json::Value = serde_json::from_str(raw).unwrap_or_default();
    let missing_deps = val
        .get("missing_deps")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let deps_versions = val
        .get("deps_versions")
        .and_then(|v| v.as_object())
        .map(|obj| {
            obj.iter()
                .map(|(k, v)| format!("{} {}", k, v.as_str().unwrap_or("")))
                .collect::<Vec<_>>()
                .join(" · ")
        })
        .unwrap_or_default();

    PythonProbe {
        path: py_path.to_string(),
        exists: true,
        version: val.get("version").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        is_x64: val.get("is_x64").and_then(|v| v.as_bool()).unwrap_or(false),
        is_venv: val.get("is_venv").and_then(|v| v.as_bool()).unwrap_or(false),
        torch_version: val.get("torch_version").and_then(|v| v.as_str()).map(String::from),
        torch_cuda_ok: val.get("torch_cuda_ok").and_then(|v| v.as_bool()).unwrap_or(false),
        torch_cuda_err: val.get("torch_cuda_err").and_then(|v| v.as_str()).map(String::from),
        missing_deps,
        deps_versions,
        probe_error: None,
    }
}

fn is_supported_py_version(ver: &str) -> bool {
    let mut parts = ver.split('.');
    let major = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
    let minor = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
    major == 3 && (10..=12).contains(&minor)
}

fn score_python_probe(p: &PythonProbe) -> i32 {
    if !p.exists || p.probe_error.is_some() || p.version.is_empty() {
        return -100;
    }
    let mut score = 0;
    if p.is_x64 {
        score += 10;
    }
    if is_supported_py_version(&p.version) {
        score += 20;
        if p.version.starts_with("3.11") {
            score += 4;
        } else if p.version.starts_with("3.12") {
            score += 3;
        } else if p.version.starts_with("3.10") {
            score += 2;
        }
    }
    if p.is_venv {
        score += 15;
    }
    if p.torch_cuda_ok {
        score += 100;
    }
    if p.missing_deps.is_empty() {
        score += 80;
    } else {
        score += (6 - p.missing_deps.len() as i32).max(0) * 5;
    }
    score
}

pub fn resolve_ffmpeg(manual: &str) -> (Option<String>, String) {
    let trimmed = manual.trim();
    if !trimmed.is_empty() {
        return (Some(trimmed.to_string()), "manual".to_string());
    }
    let rec = recommended_ffmpeg_exe();
    if rec.is_file() {
        return (Some(rec.to_string_lossy().to_string()), "auto".to_string());
    }
    let mut cmd = Command::new("where");
    apply_no_window_std(&mut cmd);
    cmd.arg("ffmpeg").stdout(Stdio::piped()).stderr(Stdio::null());
    if let Some(o) = run_command_with_timeout(cmd, Duration::from_secs(5)) {
        if o.status.success() {
            let text = String::from_utf8_lossy(&o.stdout);
            if let Some(first) = text.lines().next().map(|s| s.trim()).filter(|s| !s.is_empty()) {
                return (Some(first.to_string()), "auto".to_string());
            }
        }
    }
    (None, "none".to_string())
}

fn check_ffmpeg_version(exe: &str) -> Result<String, String> {
    if !Path::new(exe).is_file() && !exe.eq_ignore_ascii_case("ffmpeg") {
        return Err("文件不存在".to_string());
    }
    let mut cmd = Command::new(exe);
    apply_no_window_std(&mut cmd);
    cmd.arg("-version").stdout(Stdio::piped()).stderr(Stdio::piped());
    let Some(o) = run_command_with_timeout(cmd, Duration::from_secs(8)) else {
        return Err("执行超时".to_string());
    };
    if !o.status.success() {
        return Err(format!("退出码 {:?}", o.status.code()));
    }
    let first = String::from_utf8_lossy(&o.stdout)
        .lines()
        .next()
        .unwrap_or("ffmpeg")
        .trim()
        .to_string();
    Ok(first)
}

fn inspect_models_in_base(base: &Path, active_model_id: &str) -> (Vec<ModelEntryStatus>, Option<PathBuf>, Option<PathBuf>) {
    let entries: Vec<ModelEntryStatus> = all_models()
        .iter()
        .map(|spec| {
            let dir = find_model_dir(base, spec.id);
            ModelEntryStatus {
                id: spec.id.to_string(),
                name: spec.name.to_string(),
                repo_id: spec.repo_id.to_string(),
                ready: dir.is_some(),
                dir: dir.map(|p| p.to_string_lossy().to_string()),
            }
        })
        .collect();
    let active_asr = entries
        .iter()
        .find(|e| e.id == active_model_id)
        .and_then(|e| e.dir.as_ref().map(PathBuf::from));
    let vad = find_vad_dir(base);
    (entries, active_asr, vad)
}

fn empty_model_entries() -> Vec<ModelEntryStatus> {
    all_models()
        .iter()
        .map(|spec| ModelEntryStatus {
            id: spec.id.to_string(),
            name: spec.name.to_string(),
            repo_id: spec.repo_id.to_string(),
            ready: false,
            dir: None,
        })
        .collect()
}

pub fn check_models(manual_models_dir: &str, active_model_id: &str) -> (ModelStatus, String) {
    let active_id = normalize_model_id(active_model_id);
    let trimmed = manual_models_dir.trim();
    if !trimmed.is_empty() {
        let base = PathBuf::from(trimmed);
        let (entries, active_asr, vad) = inspect_models_in_base(&base, &active_id);
        let vad_ready = vad.is_some();
        let any_asr_ready = entries.iter().any(|e| e.ready);
        let ready = active_asr.is_some() && vad_ready;
        let any_ready = any_asr_ready && vad_ready;
        return (
            ModelStatus {
                ready,
                any_ready,
                active_model_id: active_id,
                active_dir: trimmed.to_string(),
                asr_dir: active_asr.map(|p| p.to_string_lossy().to_string()),
                vad_dir: vad.map(|p| p.to_string_lossy().to_string()),
                vad_ready,
                detected_cache_dir: None,
                available_models: entries,
            },
            "manual".to_string(),
        );
    }

    // Read-only scan of existing ModelScope caches
    let mut cache_roots: Vec<PathBuf> = Vec::new();
    if let Ok(ms_cache) = std::env::var("MODELSCOPE_CACHE") {
        let p = PathBuf::from(ms_cache);
        cache_roots.push(p.join("hub").join("models"));
        cache_roots.push(p.join("hub"));
        cache_roots.push(p);
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let hub = PathBuf::from(profile).join(".cache").join("modelscope").join("hub");
        cache_roots.push(hub.join("models"));
        cache_roots.push(hub);
    }

    for root in cache_roots {
        if !root.is_dir() {
            continue;
        }
        let (entries, active_asr, vad) = inspect_models_in_base(&root, &active_id);
        let vad_ready = vad.is_some();
        let any_asr_ready = entries.iter().any(|e| e.ready);
        if vad_ready && any_asr_ready {
            return (
                ModelStatus {
                    ready: false,
                    any_ready: true,
                    active_model_id: active_id,
                    active_dir: String::new(),
                    asr_dir: active_asr.map(|p| p.to_string_lossy().to_string()),
                    vad_dir: vad.map(|p| p.to_string_lossy().to_string()),
                    vad_ready: true,
                    detected_cache_dir: Some(root.to_string_lossy().to_string()),
                    available_models: entries,
                },
                "cache".to_string(),
            );
        }
    }

    (
        ModelStatus {
            ready: false,
            any_ready: false,
            active_model_id: active_id,
            active_dir: String::new(),
            asr_dir: None,
            vad_dir: None,
            vad_ready: false,
            detected_cache_dir: None,
            available_models: empty_model_entries(),
        },
        "none".to_string(),
    )
}

pub fn run_preflight(cfg: &AppConfig) -> PreflightReport {
    // Run GPU & FFmpeg & model probes on threads while probing Python candidates
    let manual_ffmpeg = cfg.ffmpeg_path.clone();
    let manual_models = cfg.models_dir.clone();
    let active_model_id = normalize_model_id(&cfg.model_id);
    let _active_spec = get_model_spec(&active_model_id);

    let gpu_handle = std::thread::spawn(query_gpu);
    let ffmpeg_handle = std::thread::spawn(move || {
        let (resolved, source) = resolve_ffmpeg(&manual_ffmpeg);
        let check = match &resolved {
            Some(exe) => match check_ffmpeg_version(exe) {
                Ok(ver) => (true, ver, "ok".to_string()),
                Err(err) => (false, format!("{} · {}", exe, err), "exec_failed".to_string()),
            },
            None => (
                false,
                "推荐路径及系统 PATH 中均未找到 ffmpeg.exe".to_string(),
                "not_found".to_string(),
            ),
        };
        (resolved, source, check)
    });
    let models_handle = std::thread::spawn(move || check_models(&manual_models, &active_model_id));

    // Python selection
    let manual_py = cfg.python_path.trim();
    let (selected_py, python_source): (Option<PythonProbe>, String) = if !manual_py.is_empty() {
        (Some(probe_python(manual_py)), "manual".to_string())
    } else {
        let cands = discover_python_candidates();
        if cands.is_empty() {
            (None, "none".to_string())
        } else {
            let handles: Vec<_> = cands
                .into_iter()
                .map(|c| std::thread::spawn(move || probe_python(&c)))
                .collect();
            let mut probes: Vec<PythonProbe> = handles
                .into_iter()
                .filter_map(|h| h.join().ok())
                .collect();
            probes.sort_by_key(|p| -score_python_probe(p));
            (probes.into_iter().next(), "auto".to_string())
        }
    };

    let gpu = gpu_handle.join().unwrap_or(GpuTelemetry {
        available: false,
        name: "GPU 探测异常".to_string(),
        used_mb: 0,
        total_mb: 0,
        driver_version: String::new(),
        cuda_version: String::new(),
    });
    let (ffmpeg_path, ffmpeg_source, (ff_ok, ff_detail, ff_code)) =
        ffmpeg_handle.join().unwrap_or((
            None,
            "none".to_string(),
            (false, "FFmpeg 探测异常".to_string(), "exec_failed".to_string()),
        ));
    let (models, models_source) = models_handle.join().unwrap_or((
        ModelStatus {
            ready: false,
            any_ready: false,
            active_model_id: normalize_model_id(&cfg.model_id),
            active_dir: String::new(),
            asr_dir: None,
            vad_dir: None,
            vad_ready: false,
            detected_cache_dir: None,
            available_models: empty_model_entries(),
        },
        "none".to_string(),
    ));

    // Build 5 check items
    let gpu_item = if gpu.available {
        let gb = gpu.total_mb as f64 / 1024.0;
        let cuda = if gpu.cuda_version.is_empty() {
            String::new()
        } else {
            format!(" · CUDA {}", gpu.cuda_version)
        };
        CheckItem {
            key: "gpu".to_string(),
            title: "NVIDIA 显卡与驱动".to_string(),
            ok: true,
            warn: false,
            detail: format!("{} · {:.1} GB · 驱动 {}{}", gpu.name, gb, gpu.driver_version, cuda),
            code: "ok".to_string(),
        }
    } else {
        CheckItem {
            key: "gpu".to_string(),
            title: "NVIDIA 显卡与驱动".to_string(),
            ok: false,
            warn: false,
            detail: "未检测到可用的 NVIDIA 显卡或 nvidia-smi 命令".to_string(),
            code: "no_driver".to_string(),
        }
    };

    let (py_item, torch_item, deps_item, python_is_global) =
        build_python_check_items(selected_py.as_ref());

    let ffmpeg_item = CheckItem {
        key: "ffmpeg".to_string(),
        title: "FFmpeg 命令行工具".to_string(),
        ok: ff_ok,
        warn: false,
        detail: ff_detail,
        code: ff_code,
    };

    let checks = vec![gpu_item, py_item, torch_item, deps_item, ffmpeg_item];
    let passed = checks.iter().filter(|c| c.ok).count();
    let total = checks.len();
    let all_ok = passed == total;

    let tools = ResolvedTools {
        python_path: selected_py.as_ref().map(|p| p.path.clone()),
        python_source,
        ffmpeg_path,
        ffmpeg_source,
        models_dir: if models.active_dir.is_empty() {
            None
        } else {
            Some(models.active_dir.clone())
        },
        models_source,
        python_is_global,
    };

    let mut report = PreflightReport {
        passed,
        total,
        all_ok,
        checks,
        gpu,
        tools,
        models,
        agent_prompt: String::new(),
        checked_at: chrono::Utc::now().timestamp_millis(),
    };
    report.agent_prompt = crate::prompt::build_agent_prompt(cfg, &report);
    report
}

fn build_python_check_items(selected_py: Option<&PythonProbe>) -> (CheckItem, CheckItem, CheckItem, bool) {
    match selected_py {
        None => (
            CheckItem {
                key: "python".to_string(),
                title: "Python 3.10–3.12 x64 运行环境".to_string(),
                ok: false,
                warn: false,
                detail: "未检测到可用的 Python 3.10–3.12 x64 解释器".to_string(),
                code: "not_found".to_string(),
            },
            CheckItem {
                key: "torch".to_string(),
                title: "PyTorch CUDA 加速".to_string(),
                ok: false,
                warn: false,
                detail: "待前置 Python 环境就绪后检测".to_string(),
                code: "pending_python".to_string(),
            },
            CheckItem {
                key: "deps".to_string(),
                title: "FunASR 核心依赖".to_string(),
                ok: false,
                warn: false,
                detail: "待前置 Python 环境就绪后检测".to_string(),
                code: "pending_python".to_string(),
            },
            false,
        ),
        Some(p) if p.probe_error.is_some() => (
            CheckItem {
                key: "python".to_string(),
                title: "Python 3.10–3.12 x64 运行环境".to_string(),
                ok: false,
                warn: false,
                detail: format!("{} · {}", p.probe_error.as_deref().unwrap_or("探测失败"), p.path),
                code: "probe_failed".to_string(),
            },
            CheckItem {
                key: "torch".to_string(),
                title: "PyTorch CUDA 加速".to_string(),
                ok: false,
                warn: false,
                detail: "前置 Python 探测未完成，无法检测".to_string(),
                code: "pending_python".to_string(),
            },
            CheckItem {
                key: "deps".to_string(),
                title: "FunASR 核心依赖".to_string(),
                ok: false,
                warn: false,
                detail: "前置 Python 探测未完成，无法检测".to_string(),
                code: "pending_python".to_string(),
            },
            false,
        ),
        Some(p) => {
            let py_ok = p.exists && p.is_x64 && is_supported_py_version(&p.version);
            let py_code = if !p.exists {
                "not_found"
            } else if !p.is_x64 || !is_supported_py_version(&p.version) {
                "wrong_version"
            } else {
                "ok"
            };
            let env_note = if py_ok && !p.is_venv {
                " · 全局 Python"
            } else {
                ""
            };
            let py_detail = if !p.exists {
                format!("解释器不存在：{}", p.path)
            } else if !p.is_x64 {
                format!("非 64 位 Python {}：{}", p.version, p.path)
            } else if !is_supported_py_version(&p.version) {
                format!("版本 {} 不在 3.10–3.12 支持范围：{}", p.version, p.path)
            } else {
                format!("Python {} x64 · {}{}", p.version, p.path, env_note)
            };

            let (t_ok, t_detail, t_code) = if p.torch_cuda_ok {
                (
                    true,
                    format!("torch {} · CUDA 加速可用", p.torch_version.as_deref().unwrap_or("")),
                    "ok",
                )
            } else if let Some(ref ver) = p.torch_version {
                if ver.contains("+cpu") {
                    (false, format!("已安装 torch {}，仅支持 CPU，无法调用 CUDA", ver), "cpu_only")
                } else {
                    (
                        false,
                        format!(
                            "torch {} CUDA 初始化失败：{}",
                            ver,
                            p.torch_cuda_err.as_deref().unwrap_or("未知错误")
                        ),
                        "cuda_init_failed",
                    )
                }
            } else {
                (false, "当前环境尚未安装 PyTorch".to_string(), "missing_torch")
            };

            let (d_ok, d_detail, d_code) = if p.missing_deps.is_empty() {
                (
                    true,
                    if p.deps_versions.is_empty() {
                        "funasr、modelscope、torchaudio、soundfile、numpy、sentencepiece 均可导入".to_string()
                    } else {
                        p.deps_versions.clone()
                    },
                    "ok",
                )
            } else {
                (
                    false,
                    format!("缺失依赖：{}", p.missing_deps.join(", ")),
                    "missing_deps",
                )
            };

            (
                CheckItem {
                    key: "python".to_string(),
                    title: "Python 3.10–3.12 x64 运行环境".to_string(),
                    ok: py_ok,
                    warn: py_ok && !p.is_venv,
                    detail: py_detail,
                    code: py_code.to_string(),
                },
                CheckItem {
                    key: "torch".to_string(),
                    title: "PyTorch CUDA 加速".to_string(),
                    ok: t_ok,
                    warn: false,
                    detail: t_detail,
                    code: t_code.to_string(),
                },
                CheckItem {
                    key: "deps".to_string(),
                    title: "FunASR 核心依赖".to_string(),
                    ok: d_ok,
                    warn: false,
                    detail: d_detail,
                    code: d_code.to_string(),
                },
                py_ok && !p.is_venv,
            )
        }
    }
}

fn run_command_with_timeout(mut cmd: Command, timeout: Duration) -> Option<std::process::Output> {
    use std::io::Read;
    let mut child = cmd.spawn().ok()?;
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    let stdout_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut r) = stdout_pipe {
            let _ = r.read_to_end(&mut buf);
        }
        buf
    });
    let stderr_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut r) = stderr_pipe {
            let _ = r.read_to_end(&mut buf);
        }
        buf
    });

    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if start.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = stdout_handle.join();
                    let _ = stderr_handle.join();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = stdout_handle.join();
                let _ = stderr_handle.join();
                return None;
            }
        }
    };

    let stdout = stdout_handle.join().unwrap_or_default();
    let stderr = stderr_handle.join().unwrap_or_default();
    Some(std::process::Output {
        status,
        stdout,
        stderr,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_windows_store_python_stub() {
        assert!(is_windows_store_stub(
            r"C:\Users\Demo\AppData\Local\Microsoft\WindowsApps\python.exe"
        ));
        assert!(is_windows_store_stub(
            r"C:\Users\Demo\AppData\Local\Microsoft\WindowsApps\python3.exe"
        ));
        assert!(!is_windows_store_stub(
            r"C:\Users\Demo\AppData\Local\Programs\Python\Python312\python.exe"
        ));
    }

    #[test]
    fn supported_python_version_range() {
        assert!(is_supported_py_version("3.10.11"));
        assert!(is_supported_py_version("3.11.9"));
        assert!(is_supported_py_version("3.12.9"));
        assert!(!is_supported_py_version("3.9.13"));
        assert!(!is_supported_py_version("3.13.1"));
    }

    #[test]
    fn probe_error_avoids_cascading_false_negatives() {
        let timed_out = PythonProbe {
            path: r"E:\Env\venv\Scripts\python.exe".to_string(),
            exists: true,
            version: String::new(),
            is_x64: false,
            is_venv: false,
            torch_version: None,
            torch_cuda_ok: false,
            torch_cuda_err: None,
            missing_deps: Vec::new(),
            deps_versions: String::new(),
            probe_error: Some("Python 探测超时（>60s）".to_string()),
        };
        let (py, torch, deps, is_global) = build_python_check_items(Some(&timed_out));
        assert!(!py.ok);
        assert_eq!(py.code, "probe_failed");
        assert!(py.detail.contains("Python 探测超时（>60s）"));
        assert!(!py.detail.contains("非 64 位 Python（）"));
        assert_eq!(torch.code, "pending_python");
        assert_eq!(deps.code, "pending_python");
        assert!(!is_global);
        assert_eq!(score_python_probe(&timed_out), -100);
    }

    #[test]
    fn run_command_with_timeout_handles_large_stdout_without_deadlock() {
        let mut cmd = Command::new("cmd");
        apply_no_window_std(&mut cmd);
        cmd.args([
            "/C",
            "for /L %i in (1,1,400) do @echo 01234567890123456789012345678901234567890123456789",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

        let start = Instant::now();
        let out = run_command_with_timeout(cmd, Duration::from_secs(5))
            .expect("command producing >16KB stdout must not deadlock");
        assert!(out.status.success());
        assert!(start.elapsed() < Duration::from_secs(5));
        assert!(
            out.stdout.len() > 8192,
            "expected >8192 bytes, got {}",
            out.stdout.len()
        );
    }

    #[test]
    fn parses_cuda_and_cuda_umd_version_headers() {
        let legacy = "| NVIDIA-SMI 560.94   Driver Version: 560.94   CUDA Version: 12.6     |";
        assert_eq!(parse_cuda_version_from_nvidia_smi(legacy), "12.6");
        let modern = "| NVIDIA-SMI 621.24                 KMD Version: 621.24        CUDA UMD Version: 13.5     |";
        assert_eq!(parse_cuda_version_from_nvidia_smi(modern), "13.5");
        assert_eq!(parse_cuda_version_from_nvidia_smi("no cuda header here"), "");
    }

    #[test]
    fn live_user_config_preflight_if_present() {
        let cfg_path = crate::paths::config_path();
        let Ok(raw) = std::fs::read_to_string(&cfg_path) else {
            return;
        };
        let Ok(cfg) = serde_json::from_str::<AppConfig>(&raw) else {
            return;
        };
        if cfg.python_path.trim().is_empty() {
            return;
        }
        let start = Instant::now();
        let report = run_preflight(&cfg);
        let elapsed = start.elapsed();
        assert!(
            report.all_ok,
            "Expected 5/5 pass for live config, got {}/{} in {:?}: {:?}",
            report.passed, report.total, elapsed, report.checks
        );
        if report.gpu.available {
            assert!(
                !report.gpu.cuda_version.is_empty(),
                "Expected non-empty gpu.cuda_version when GPU is available"
            );
        }
        assert!(elapsed < Duration::from_secs(60));
    }
}
