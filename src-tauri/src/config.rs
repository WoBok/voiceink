use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct FillerTiers {
    pub modal: bool,
    pub stutter: bool,
    pub phrase: bool,
}

impl Default for FillerTiers {
    fn default() -> Self {
        Self {
            modal: true,
            stutter: true,
            phrase: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct AiControlConfig {
    pub enabled: bool,
    pub allow_headless_launch: bool,
    pub headless_idle_exit_minutes: u32,
    pub headless_show_tray: bool,
    pub allow_destructive: bool,
    pub fixed_port: Option<u16>,
    pub max_files_per_dir: usize,
}

impl Default for AiControlConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            allow_headless_launch: true,
            headless_idle_exit_minutes: 15,
            headless_show_tray: true,
            allow_destructive: false,
            fixed_port: None,
            max_files_per_dir: 100,
        }
    }
}

impl AiControlConfig {
    pub fn sanitize(&mut self) {
        self.headless_idle_exit_minutes = self.headless_idle_exit_minutes.clamp(1, 1440);
        if self.fixed_port == Some(0) {
            self.fixed_port = None;
        }
        self.max_files_per_dir = self.max_files_per_dir.clamp(1, 5000);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct AppConfig {
    pub version: u32,
    pub load_policy: String,              // "auto" | "lazy"
    pub idle_unload_minutes: Option<u32>, // 5 | 10 | 30 | null
    pub batch_profile: String,            // "eco" | "balanced" | "fast"
    pub model_id: String,                 // "fun-asr-nano" | "sensevoice-small"
    pub global_hotwords: String,
    pub filler_on: bool,
    pub filler_tiers: FillerTiers,
    pub filler_words: String,
    pub filler_rules: String,
    pub auto_save: bool,
    pub auto_save_formats: Vec<String>,   // ["txt", "srt", "md"]
    pub save_mode: String,                // "source" | "custom"
    pub output_dir: String,
    pub theme: String,                    // "light" | "dark" | "system"
    pub close_behavior: String,           // "quit" | "tray"
    pub models_dir: String,
    pub python_path: String,
    pub ffmpeg_path: String,
    pub ai_control: AiControlConfig,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            version: 1,
            load_policy: "lazy".to_string(),
            idle_unload_minutes: Some(10),
            batch_profile: "balanced".to_string(),
            model_id: crate::models::MODEL_FUN_ASR_NANO.to_string(),
            global_hotwords: String::new(),
            filler_on: true,
            filler_tiers: FillerTiers::default(),
            filler_words: String::new(),
            filler_rules: String::new(),
            auto_save: true,
            auto_save_formats: vec!["txt".to_string()],
            save_mode: "source".to_string(),
            output_dir: String::new(),
            theme: "light".to_string(),
            close_behavior: "quit".to_string(),
            models_dir: String::new(),
            python_path: String::new(),
            ffmpeg_path: String::new(),
            ai_control: AiControlConfig::default(),
        }
    }
}

impl AppConfig {
    pub fn batch_size_for_model(&self, model_id: &str) -> usize {
        crate::models::batch_size_for(model_id, &self.batch_profile)
    }

    pub fn global_hotword_list(&self) -> Vec<String> {
        parse_hotwords(&self.global_hotwords)
    }

    pub fn sanitize(&mut self) {
        if self.version == 0 {
            self.version = 1;
        }
        if !matches!(self.load_policy.as_str(), "auto" | "lazy") {
            self.load_policy = "lazy".to_string();
        }
        if !matches!(self.batch_profile.as_str(), "eco" | "balanced" | "fast") {
            self.batch_profile = "balanced".to_string();
        }
        self.model_id = crate::models::normalize_model_id(&self.model_id);
        if !matches!(self.save_mode.as_str(), "source" | "custom") {
            self.save_mode = "source".to_string();
        }
        if !matches!(self.theme.as_str(), "light" | "dark" | "system") {
            self.theme = "light".to_string();
        }
        if !matches!(self.close_behavior.as_str(), "quit" | "tray") {
            self.close_behavior = "quit".to_string();
        }
        let valid_fmts: Vec<String> = self
            .auto_save_formats
            .iter()
            .filter(|f| matches!(f.as_str(), "txt" | "srt" | "md"))
            .cloned()
            .collect();
        self.auto_save_formats = if valid_fmts.is_empty() && self.auto_save {
            vec!["txt".to_string()]
        } else {
            valid_fmts
        };
        self.models_dir = self.models_dir.trim().to_string();
        self.python_path = self.python_path.trim().to_string();
        self.ffmpeg_path = self.ffmpeg_path.trim().to_string();
        self.output_dir = self.output_dir.trim().to_string();
        self.ai_control.sanitize();
    }
}

pub fn parse_hotwords(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in raw.split(|c| c == '\n' || c == '\r' || c == ',' || c == '，') {
        let trimmed = part.trim();
        if !trimmed.is_empty() && !out.iter().any(|x: &String| x == trimmed) {
            out.push(trimmed.to_string());
        }
    }
    out
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigLoadOutcome {
    pub config: AppConfig,
    pub changed: bool,
    pub error: Option<String>,
    pub path: String,
}

#[derive(Debug)]
pub struct ConfigManager {
    path: PathBuf,
    current: AppConfig,
    last_mtime: Option<SystemTime>,
}

impl ConfigManager {
    pub fn load_or_init(path: PathBuf) -> Self {
        if !path.exists() {
            let cfg = AppConfig::default();
            let _ = write_atomic(&path, &cfg);
            let mtime = file_mtime(&path);
            return Self {
                path,
                current: cfg,
                last_mtime: mtime,
            };
        }

        let mtime = file_mtime(&path);
        match read_config(&path) {
            Ok(cfg) => Self {
                path,
                current: cfg,
                last_mtime: mtime,
            },
            Err(_) => Self {
                path,
                current: AppConfig::default(),
                last_mtime: mtime,
            },
        }
    }

    #[allow(dead_code)]
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn get(&self) -> AppConfig {
        self.current.clone()
    }

    pub fn save(&mut self, mut next: AppConfig) -> Result<AppConfig, String> {
        next.sanitize();
        if next.auto_save && next.auto_save_formats.is_empty() {
            return Err("请至少选择一种导出格式，或关闭自动保存。".to_string());
        }
        if next.auto_save && next.save_mode == "custom" && next.output_dir.is_empty() {
            return Err("请先选择指定保存目录。".to_string());
        }
        write_atomic(&self.path, &next)?;
        self.last_mtime = file_mtime(&self.path);
        self.current = next.clone();
        Ok(next)
    }

    pub fn reload_if_changed(&mut self, force: bool) -> ConfigLoadOutcome {
        let path_str = self.path.to_string_lossy().to_string();
        if !self.path.exists() {
            return ConfigLoadOutcome {
                config: self.current.clone(),
                changed: false,
                error: None,
                path: path_str,
            };
        }

        let disk_mtime = file_mtime(&self.path);
        if !force && disk_mtime == self.last_mtime {
            return ConfigLoadOutcome {
                config: self.current.clone(),
                changed: false,
                error: None,
                path: path_str,
            };
        }

        match read_config(&self.path) {
            Ok(cfg) => {
                let changed = cfg != self.current;
                self.current = cfg.clone();
                self.last_mtime = disk_mtime;
                ConfigLoadOutcome {
                    config: cfg,
                    changed,
                    error: None,
                    path: path_str,
                }
            }
            Err(err) => {
                // Keep previous valid in-memory config; never wipe or overwrite user/Agent file
                self.last_mtime = disk_mtime;
                ConfigLoadOutcome {
                    config: self.current.clone(),
                    changed: false,
                    error: Some(format!("配置文件 JSON 格式有误，已保留上次有效配置：{}", err)),
                    path: path_str,
                }
            }
        }
    }
}

fn file_mtime(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|m| m.modified()).ok()
}

pub fn load_config_readonly(path: &Path) -> AppConfig {
    if !path.exists() {
        return AppConfig::default();
    }
    read_config(path).unwrap_or_default()
}

fn read_config(path: &Path) -> Result<AppConfig, String> {
    let raw = fs::read_to_string(path).map_err(|e| format!("读取失败: {}", e))?;
    let trimmed = raw.trim_start_matches('\u{feff}');
    let mut cfg: AppConfig =
        serde_json::from_str(trimmed).map_err(|e| format!("第 {} 行第 {} 列: {}", e.line(), e.column(), e))?;
    cfg.sanitize();
    Ok(cfg)
}

fn write_atomic(path: &Path, cfg: &AppConfig) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建配置目录失败: {}", e))?;
    }
    let tmp = path.with_extension("json.tmp");
    let json = serde_json::to_string_pretty(cfg).map_err(|e| format!("序列化失败: {}", e))?;
    fs::write(&tmp, format!("{}\n", json)).map_err(|e| format!("写入临时配置失败: {}", e))?;
    if path.exists() {
        let _ = fs::remove_file(path);
    }
    fs::rename(&tmp, path).map_err(|e| format!("替换配置文件失败: {}", e))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_has_empty_paths_and_hotwords() {
        let cfg = AppConfig::default();
        assert_eq!(cfg.models_dir, "");
        assert_eq!(cfg.python_path, "");
        assert_eq!(cfg.ffmpeg_path, "");
        assert_eq!(cfg.output_dir, "");
        assert_eq!(cfg.global_hotwords, "");
        assert!(cfg.filler_on);
        assert!(cfg.filler_tiers.modal);
        assert!(cfg.filler_tiers.stutter);
        assert!(!cfg.filler_tiers.phrase);
        assert_eq!(cfg.filler_words, "");
        assert_eq!(cfg.filler_rules, "");
        assert!(!cfg.ai_control.enabled);
        assert!(cfg.ai_control.allow_headless_launch);
        assert_eq!(cfg.ai_control.headless_idle_exit_minutes, 15);
        assert!(cfg.ai_control.headless_show_tray);
        assert!(!cfg.ai_control.allow_destructive);
        assert_eq!(cfg.ai_control.fixed_port, None);
        assert_eq!(cfg.ai_control.max_files_per_dir, 100);
    }

    #[test]
    fn legacy_config_json_deserializes_with_default_ai_control() {
        let raw = r#"{"version":1,"modelId":"sensevoice-small","autoSave":true}"#;
        let mut cfg: AppConfig = serde_json::from_str(raw).unwrap();
        cfg.sanitize();
        assert_eq!(cfg.model_id, "sensevoice-small");
        assert!(!cfg.ai_control.enabled);
        assert_eq!(cfg.ai_control.headless_idle_exit_minutes, 15);
        assert_eq!(cfg.ai_control.max_files_per_dir, 100);
    }

    #[test]
    fn atomic_save_and_hot_reload_and_malformed_fallback() {
        let dir = std::env::temp_dir().join(format!("voiceink_cfg_test_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");

        let mut mgr = ConfigManager::load_or_init(path.clone());
        assert!(path.exists());

        // Simulate external Agent patching pythonPath
        let mut external = mgr.get();
        external.python_path = r"D:\Env\python.exe".to_string();
        fs::write(&path, serde_json::to_string_pretty(&external).unwrap()).unwrap();

        let reloaded = mgr.reload_if_changed(true);
        assert!(reloaded.error.is_none());
        assert!(reloaded.changed);
        assert_eq!(reloaded.config.python_path, r"D:\Env\python.exe");

        // Malformed JSON must preserve previous valid config
        fs::write(&path, "{ invalid json").unwrap();
        let bad = mgr.reload_if_changed(true);
        assert!(bad.error.is_some());
        assert_eq!(bad.config.python_path, r"D:\Env\python.exe");
        assert_eq!(fs::read_to_string(&path).unwrap(), "{ invalid json");

        let _ = fs::remove_dir_all(&dir);
    }
}
