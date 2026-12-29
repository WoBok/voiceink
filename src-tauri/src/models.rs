use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const MODEL_FUN_ASR_NANO: &str = "fun-asr-nano";
pub const MODEL_SENSEVOICE_SMALL: &str = "sensevoice-small";
pub const VAD_REPO_ID: &str = "iic/speech_fsmn_vad_zh-cn-16k-common-pytorch";

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelSpec {
    pub id: &'static str,
    pub name: &'static str,
    pub repo_id: &'static str,
    pub badge: &'static str,
    pub size_label: &'static str,
    pub langs: &'static str,
    pub desc: &'static str,
    pub supports_hotwords: bool,
    pub default_language: &'static str,
    pub batch_eco: usize,
    pub batch_balanced: usize,
    pub batch_fast: usize,
}

const MODEL_SPECS: [ModelSpec; 2] = [
    ModelSpec {
        id: MODEL_FUN_ASR_NANO,
        name: "Fun-ASR-Nano-2512",
        repo_id: "FunAudioLLM/Fun-ASR-Nano-2512",
        badge: "精准",
        size_label: "约 1.6 GB",
        langs: "中英混合",
        desc: "中英混讲准确度高，支持自定义热词",
        supports_hotwords: true,
        default_language: "中文",
        batch_eco: 1,
        batch_balanced: 4,
        batch_fast: 8,
    },
    ModelSpec {
        id: MODEL_SENSEVOICE_SMALL,
        name: "SenseVoiceSmall",
        repo_id: "iic/SenseVoiceSmall",
        badge: "极速",
        size_label: "约 900 MB",
        langs: "中英日韩粤",
        desc: "非自回归极速识别，显存占用低，仅输出纯文字，不支持热词",
        supports_hotwords: false,
        default_language: "auto",
        batch_eco: 2,
        batch_balanced: 8,
        batch_fast: 16,
    },
];

pub fn all_models() -> &'static [ModelSpec] {
    &MODEL_SPECS
}

pub fn normalize_model_id(id: &str) -> String {
    match id.trim() {
        MODEL_SENSEVOICE_SMALL => MODEL_SENSEVOICE_SMALL.to_string(),
        _ => MODEL_FUN_ASR_NANO.to_string(),
    }
}

pub fn get_model_spec(id: &str) -> &'static ModelSpec {
    let norm = id.trim();
    MODEL_SPECS
        .iter()
        .find(|m| m.id == norm)
        .unwrap_or(&MODEL_SPECS[0])
}

pub fn batch_size_for(model_id: &str, profile: &str) -> usize {
    let spec = get_model_spec(model_id);
    match profile {
        "eco" => spec.batch_eco,
        "fast" => spec.batch_fast,
        _ => spec.batch_balanced,
    }
}

pub fn is_model_dir_complete(dir: &Path, model_id: &str) -> bool {
    if !dir.is_dir() {
        return false;
    }
    let has_weight = std::fs::read_dir(dir)
        .ok()
        .map(|rd| {
            rd.filter_map(|e| e.ok()).any(|e| {
                let name = e.file_name().to_string_lossy().to_lowercase();
                name.ends_with(".pt") || name.ends_with(".safetensors") || name.ends_with(".bin")
            })
        })
        .unwrap_or(false);
    if !has_weight {
        return false;
    }

    match model_id {
        MODEL_SENSEVOICE_SMALL => {
            let has_cfg = dir.join("config.yaml").is_file() || dir.join("configuration.json").is_file();
            let has_tok = std::fs::read_dir(dir)
                .ok()
                .map(|rd| {
                    rd.filter_map(|e| e.ok()).any(|e| {
                        let name = e.file_name().to_string_lossy().to_lowercase();
                        name.ends_with(".bpe.model") || name == "tokens.json"
                    })
                })
                .unwrap_or(false);
            has_cfg && has_tok
        }
        _ => {
            let has_meta = dir.join("model.py").is_file()
                || dir.join("config.yaml").is_file()
                || dir.join("configuration.json").is_file();
            has_meta
        }
    }
}

pub fn is_vad_dir_complete(dir: &Path) -> bool {
    if !dir.is_dir() {
        return false;
    }
    let has_cfg = dir.join("configuration.json").is_file() || dir.join("config.yaml").is_file();
    let has_weight = dir.join("model.pt").is_file()
        || std::fs::read_dir(dir)
            .ok()
            .map(|rd| {
                rd.filter_map(|e| e.ok()).any(|e| {
                    let name = e.file_name().to_string_lossy().to_lowercase();
                    name.ends_with(".pt") || name.ends_with(".bin")
                })
            })
            .unwrap_or(false);
    has_cfg && has_weight
}

pub fn find_model_dir(base: &Path, model_id: &str) -> Option<PathBuf> {
    let spec = get_model_spec(model_id);
    let parts: Vec<&str> = spec.repo_id.split('/').collect();
    if parts.len() == 2 {
        let candidates = [
            base.join(parts[0]).join(parts[1]),
            base.join("models").join(parts[0]).join(parts[1]),
            base.join(parts[1]),
        ];
        return candidates
            .into_iter()
            .find(|d| is_model_dir_complete(d, spec.id));
    }
    None
}

pub fn find_vad_dir(base: &Path) -> Option<PathBuf> {
    let candidates = [
        base.join("iic").join("speech_fsmn_vad_zh-cn-16k-common-pytorch"),
        base.join("models")
            .join("iic")
            .join("speech_fsmn_vad_zh-cn-16k-common-pytorch"),
        base.join("speech_fsmn_vad_zh-cn-16k-common-pytorch"),
    ];
    candidates.into_iter().find(|d| is_vad_dir_complete(d))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_model_id_and_batch_sizes() {
        assert_eq!(normalize_model_id("sensevoice-small"), MODEL_SENSEVOICE_SMALL);
        assert_eq!(normalize_model_id("fun-asr-nano"), MODEL_FUN_ASR_NANO);
        assert_eq!(normalize_model_id("unknown-model"), MODEL_FUN_ASR_NANO);

        assert_eq!(batch_size_for(MODEL_FUN_ASR_NANO, "eco"), 1);
        assert_eq!(batch_size_for(MODEL_FUN_ASR_NANO, "balanced"), 4);
        assert_eq!(batch_size_for(MODEL_FUN_ASR_NANO, "fast"), 8);
        assert_eq!(batch_size_for(MODEL_SENSEVOICE_SMALL, "eco"), 2);
        assert_eq!(batch_size_for(MODEL_SENSEVOICE_SMALL, "balanced"), 8);
        assert_eq!(batch_size_for(MODEL_SENSEVOICE_SMALL, "fast"), 16);
    }

    #[test]
    fn validates_distinct_model_layouts() {
        let root = std::env::temp_dir().join(format!("voiceink_models_test_{}", uuid::Uuid::new_v4()));
        let nano_dir = root.join("FunAudioLLM").join("Fun-ASR-Nano-2512");
        let sv_dir = root.join("iic").join("SenseVoiceSmall");
        let vad_dir = root.join("iic").join("speech_fsmn_vad_zh-cn-16k-common-pytorch");
        std::fs::create_dir_all(&nano_dir).unwrap();
        std::fs::create_dir_all(&sv_dir).unwrap();
        std::fs::create_dir_all(&vad_dir).unwrap();

        // Nano complete with model.py + weight
        std::fs::write(nano_dir.join("model.py"), "").unwrap();
        std::fs::write(nano_dir.join("model.pt"), "").unwrap();
        assert!(find_model_dir(&root, MODEL_FUN_ASR_NANO).is_some());

        // SenseVoice incomplete without tokenizer file
        std::fs::write(sv_dir.join("config.yaml"), "").unwrap();
        std::fs::write(sv_dir.join("model.pt"), "").unwrap();
        assert!(find_model_dir(&root, MODEL_SENSEVOICE_SMALL).is_none());

        // SenseVoice complete once bpe model is present
        std::fs::write(sv_dir.join("chn_jpn_yue_eng_ko_spectok.bpe.model"), "").unwrap();
        assert!(find_model_dir(&root, MODEL_SENSEVOICE_SMALL).is_some());

        // VAD complete
        std::fs::write(vad_dir.join("configuration.json"), "").unwrap();
        std::fs::write(vad_dir.join("model.pt"), "").unwrap();
        assert!(find_vad_dir(&root).is_some());

        let _ = std::fs::remove_dir_all(&root);
    }
}
