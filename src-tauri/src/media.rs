use crate::paths::apply_no_window_std;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};
use tokio::io::{AsyncBufReadExt, BufReader};
use walkdir::WalkDir;

pub const SUPPORTED_EXTENSIONS: &[&str] = &[
    "mp4", "mkv", "mov", "avi", "webm", "m4v",
    "mp3", "wav", "m4a", "flac", "aac", "ogg",
];

pub const MAX_CACHE_BYTES: u64 = 2 * 1024 * 1024 * 1024; // 2 GB
pub const MAX_CACHE_AGE_SECS: u64 = 7 * 24 * 3600;       // 7 days

pub fn is_supported_media(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|ext| SUPPORTED_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

pub fn expand_media_paths(inputs: &[String]) -> Vec<PathBuf> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for raw in inputs {
        let p = PathBuf::from(raw);
        if !p.exists() {
            continue;
        }
        if p.is_file() {
            if is_supported_media(&p) {
                let key = p.to_string_lossy().to_lowercase();
                if seen.insert(key) {
                    out.push(p);
                }
            }
        } else if p.is_dir() {
            for entry in WalkDir::new(&p)
                .into_iter()
                .filter_entry(|e| {
                    if e.depth() == 0 {
                        return true;
                    }
                    let name = e.file_name().to_string_lossy();
                    !name.starts_with('.')
                })
                .filter_map(|e| e.ok())
            {
                let ep = entry.path();
                if ep.is_file() && is_supported_media(ep) {
                    let key = ep.to_string_lossy().to_lowercase();
                    if seen.insert(key) {
                        out.push(ep.to_path_buf());
                    }
                }
            }
        }
    }
    out
}

#[derive(Debug, Clone)]
pub struct MediaProbe {
    pub duration_ms: i64,
    pub has_audio: bool,
    #[allow(dead_code)]
    pub file_size_bytes: i64,
}

fn find_ffprobe_sibling(ffmpeg_exe: &str) -> Option<PathBuf> {
    let p = Path::new(ffmpeg_exe);
    if let Some(parent) = p.parent() {
        let probe = parent.join("ffprobe.exe");
        if probe.is_file() {
            return Some(probe);
        }
    }
    None
}

pub fn probe_media(ffmpeg_exe: &str, input: &Path) -> Result<MediaProbe, String> {
    let file_size_bytes = fs::metadata(input).map(|m| m.len() as i64).unwrap_or(0);

    // 1. Prefer ffprobe next to ffmpeg.exe or in PATH
    let ffprobe_cmd = find_ffprobe_sibling(ffmpeg_exe)
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| "ffprobe".to_string());

    let mut cmd = Command::new(&ffprobe_cmd);
    apply_no_window_std(&mut cmd);
    cmd.args([
        "-v",
        "error",
        "-show_entries",
        "format=duration:stream=codec_type",
        "-of",
        "json",
    ])
    .arg(input)
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());

    if let Ok(output) = cmd.output() {
        if output.status.success() {
            if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&output.stdout) {
                let duration_ms = val
                    .pointer("/format/duration")
                    .and_then(|v| v.as_str().and_then(|s| s.parse::<f64>().ok()).or_else(|| v.as_f64()))
                    .map(|sec| (sec * 1000.0).round() as i64)
                    .unwrap_or(0);
                let has_audio = val
                    .get("streams")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .any(|s| s.get("codec_type").and_then(|t| t.as_str()) == Some("audio"))
                    })
                    .unwrap_or(false);
                return Ok(MediaProbe {
                    duration_ms,
                    has_audio,
                    file_size_bytes,
                });
            }
        }
    }

    // 2. Fallback: parse `ffmpeg -i <input>` stderr
    let mut fcmd = Command::new(ffmpeg_exe);
    apply_no_window_std(&mut fcmd);
    fcmd.arg("-i")
        .arg(input)
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

    let output = fcmd
        .output()
        .map_err(|e| format!("无法调用 FFmpeg 探测媒体信息: {}", e))?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    let duration_ms = parse_ffmpeg_duration_ms(&stderr).unwrap_or(0);
    let has_audio = stderr.contains("Audio:");

    Ok(MediaProbe {
        duration_ms,
        has_audio,
        file_size_bytes,
    })
}

fn parse_ffmpeg_duration_ms(stderr: &str) -> Option<i64> {
    let idx = stderr.find("Duration:")?;
    let after = stderr[idx + 9..].trim_start();
    let token = after.split(',').next()?.trim();
    let mut parts = token.split(':');
    let h: f64 = parts.next()?.parse().ok()?;
    let m: f64 = parts.next()?.parse().ok()?;
    let s: f64 = parts.next()?.parse().ok()?;
    Some(((h * 3600.0 + m * 60.0 + s) * 1000.0).round() as i64)
}

#[derive(Debug)]
pub enum AudioExtractError {
    Cancelled,
    Failed(String),
}

pub async fn extract_audio_wav<F>(
    ffmpeg_exe: &str,
    input: &Path,
    output_wav: &Path,
    duration_ms: i64,
    mut cancel_rx: tokio::sync::oneshot::Receiver<()>,
    on_progress: F,
) -> Result<(), AudioExtractError>
where
    F: Fn(u8) + Send,
{
    if let Some(parent) = output_wav.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| AudioExtractError::Failed(format!("创建缓存目录失败: {}", e)))?;
    }

    let mut cmd = tokio::process::Command::new(ffmpeg_exe);
    crate::paths::apply_no_window_tokio(&mut cmd);
    cmd.args(["-y", "-i"])
        .arg(input)
        .args([
            "-vn",
            "-ac",
            "1",
            "-ar",
            "16000",
            "-c:a",
            "pcm_s16le",
            "-progress",
            "pipe:1",
            "-nostats",
        ])
        .arg(output_wav)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| AudioExtractError::Failed(format!("启动 FFmpeg 失败: {}", e)))?;

    if let Some(stdout) = child.stdout.take() {
        let mut lines = BufReader::new(stdout).lines();
        loop {
            tokio::select! {
                biased;
                _ = &mut cancel_rx => {
                    let _ = child.kill().await;
                    let _ = child.wait().await;
                    let _ = fs::remove_file(output_wav);
                    return Err(AudioExtractError::Cancelled);
                }
                res = lines.next_line() => {
                    match res {
                        Ok(Some(line)) => {
                            if let Some(val) = line.strip_prefix("out_time_us=") {
                                if duration_ms > 0 {
                                    if let Ok(us) = val.trim().parse::<i64>() {
                                        let pct = ((us as f64) / (duration_ms as f64 * 1000.0) * 100.0)
                                            .clamp(0.0, 99.0) as u8;
                                        on_progress(pct);
                                    }
                                }
                            }
                        }
                        _ => break,
                    }
                }
            }
        }
    }

    let status = tokio::select! {
        biased;
        _ = &mut cancel_rx => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            let _ = fs::remove_file(output_wav);
            return Err(AudioExtractError::Cancelled);
        }
        res = child.wait() => {
            res.map_err(|e| AudioExtractError::Failed(format!("等待 FFmpeg 退出失败: {}", e)))?
        }
    };
    if !status.success() {
        return Err(AudioExtractError::Failed(format!(
            "FFmpeg 抽音失败（退出码 {:?}）",
            status.code()
        )));
    }
    on_progress(100);
    Ok(())
}

/// Compute 150-bin normalized peak amplitudes (0.05..=1.0) from a 16-bit PCM WAV file.
pub fn compute_waveform_bins(wav_path: &Path, bins: usize) -> Vec<f32> {
    let bytes = match fs::read(wav_path) {
        Ok(b) => b,
        Err(_) => return vec![0.15; bins],
    };
    let data_offset = find_wav_data_offset(&bytes).unwrap_or(44);
    if bytes.len() <= data_offset + 2 {
        return vec![0.12; bins];
    }
    let pcm = &bytes[data_offset..];
    let sample_count = pcm.len() / 2;
    if sample_count == 0 {
        return vec![0.12; bins];
    }

    let mut raw_peaks = vec![0.0f32; bins];
    let mut max_peak = 0.0f32;

    for b in 0..bins {
        let start = b * sample_count / bins;
        let end = ((b + 1) * sample_count / bins).max(start + 1).min(sample_count);
        let step = ((end - start) / 256).max(1);
        let mut peak = 0.0f32;
        let mut i = start;
        while i < end {
            let lo = pcm[i * 2];
            let hi = pcm[i * 2 + 1];
            let sample = i16::from_le_bytes([lo, hi]) as f32 / 32768.0;
            let amp = sample.abs();
            if amp > peak {
                peak = amp;
            }
            i += step;
        }
        raw_peaks[b] = peak;
        if peak > max_peak {
            max_peak = peak;
        }
    }

    let norm = if max_peak > 0.001 { max_peak } else { 1.0 };
    raw_peaks
        .into_iter()
        .map(|p| (p / norm).clamp(0.06, 1.0))
        .collect()
}

fn find_wav_data_offset(bytes: &[u8]) -> Option<usize> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let mut pos = 12;
    while pos + 8 <= bytes.len() {
        let chunk_id = &bytes[pos..pos + 4];
        let chunk_size =
            u32::from_le_bytes([bytes[pos + 4], bytes[pos + 5], bytes[pos + 6], bytes[pos + 7]])
                as usize;
        if chunk_id == b"data" {
            return Some(pos + 8);
        }
        pos = pos.saturating_add(8).saturating_add(chunk_size);
        if chunk_size % 2 == 1 {
            pos = pos.saturating_add(1);
        }
    }
    None
}

/// Remove completed task audio caches older than 7 days or exceeding 2 GB LRU.
pub fn cleanup_cache(cache_root: &Path) {
    if !cache_root.is_dir() {
        return;
    }
    let now = SystemTime::now();
    let mut entries: Vec<(PathBuf, SystemTime, u64)> = Vec::new();
    let Ok(rd) = fs::read_dir(cache_root) else {
        return;
    };
    for entry in rd.filter_map(|e| e.ok()) {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let mtime = entry
            .metadata()
            .and_then(|m| m.modified())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        let age = now.duration_since(mtime).unwrap_or(Duration::ZERO);
        if age.as_secs() > MAX_CACHE_AGE_SECS {
            let _ = fs::remove_dir_all(&p);
            continue;
        }
        let size = dir_size(&p);
        entries.push((p, mtime, size));
    }

    entries.sort_by_key(|(_, mtime, _)| *mtime);
    let mut total: u64 = entries.iter().map(|(_, _, s)| *s).sum();
    for (p, _, s) in entries {
        if total <= MAX_CACHE_BYTES {
            break;
        }
        if fs::remove_dir_all(&p).is_ok() {
            total = total.saturating_sub(s);
        }
    }
}

fn dir_size(dir: &Path) -> u64 {
    WalkDir::new(dir)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter_map(|e| e.metadata().ok())
        .filter(|m| m.is_file())
        .map(|m| m.len())
        .sum()
}
