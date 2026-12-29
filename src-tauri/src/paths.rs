use std::path::PathBuf;

#[cfg(windows)]
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn app_data_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join("AppData").join("Roaming")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("VoiceInk")
}

pub fn local_data_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join("AppData").join("Local")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("VoiceInk")
}

pub fn config_path() -> PathBuf {
    app_data_dir().join("config.json")
}

pub fn db_path() -> PathBuf {
    app_data_dir().join("history.db")
}

pub fn cache_dir() -> PathBuf {
    local_data_dir().join("cache")
}

pub fn logs_dir() -> PathBuf {
    local_data_dir().join("logs")
}

pub fn recommended_venv_python() -> PathBuf {
    local_data_dir().join("venv").join("Scripts").join("python.exe")
}

pub fn recommended_ffmpeg_exe() -> PathBuf {
    local_data_dir().join("tools").join("ffmpeg").join("bin").join("ffmpeg.exe")
}

pub fn worker_log_path() -> PathBuf {
    logs_dir().join("worker.log")
}

pub fn runtime_path() -> PathBuf {
    app_data_dir().join("runtime.json")
}

pub fn ai_audit_log_path() -> PathBuf {
    logs_dir().join("ai-control.log")
}

pub fn ai_exports_dir() -> PathBuf {
    cache_dir().join("ai-exports")
}

pub fn ensure_dirs() -> std::io::Result<()> {
    std::fs::create_dir_all(app_data_dir())?;
    std::fs::create_dir_all(cache_dir())?;
    std::fs::create_dir_all(logs_dir())?;
    Ok(())
}

pub fn apply_no_window_std(cmd: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let _ = cmd;
}

pub fn apply_no_window_tokio(cmd: &mut tokio::process::Command) {
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let _ = cmd;
}
