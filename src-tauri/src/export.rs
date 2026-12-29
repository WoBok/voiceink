use crate::db::SegmentRecord;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub fn format_paragraphs(segments: &[SegmentRecord]) -> String {
    let mut paras: BTreeMap<i64, String> = BTreeMap::new();
    for seg in segments {
        let text = seg.edited_text.trim();
        if text.is_empty() {
            continue;
        }
        let entry = paras.entry(seg.paragraph_idx).or_default();
        if !entry.is_empty() && needs_space(entry, text) {
            entry.push(' ');
        }
        entry.push_str(text);
    }
    paras.into_values().collect::<Vec<_>>().join("\n\n")
}

fn needs_space(prev: &str, next: &str) -> bool {
    let p = prev.chars().last();
    let n = next.chars().next();
    matches!(
        (p, n),
        (Some(a), Some(b)) if a.is_ascii_alphanumeric() && b.is_ascii_alphanumeric()
    )
}

pub fn format_srt_time(ms: i64) -> String {
    let clamped = ms.max(0);
    let h = clamped / 3_600_000;
    let m = (clamped % 3_600_000) / 60_000;
    let s = (clamped % 60_000) / 1_000;
    let milli = clamped % 1_000;
    format!("{:02}:{:02}:{:02},{:03}", h, m, s, milli)
}

pub fn render_content(file_name: &str, segments: &[SegmentRecord], format: &str) -> String {
    let stem = Path::new(file_name)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| file_name.to_string());
    let body = match format {
        "md" => format!("# {}\n\n{}\n", stem, format_paragraphs(segments)),
        "srt" => {
            let mut blocks = Vec::new();
            for (i, seg) in segments.iter().enumerate() {
                let text = seg.edited_text.trim();
                blocks.push(format!(
                    "{}\n{} --> {}\n{}",
                    i + 1,
                    format_srt_time(seg.start_ms),
                    format_srt_time(seg.end_ms),
                    text
                ));
            }
            format!("{}\n", blocks.join("\n\n"))
        }
        _ => format!("{}\n", format_paragraphs(segments)),
    };
    let crlf = body.replace("\r\n", "\n").replace('\n', "\r\n");
    format!("\u{feff}{}", crlf)
}

pub fn resolve_non_conflicting_path(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let candidate = dir.join(format!("{}.{}", stem, ext));
    if !candidate.exists() {
        return candidate;
    }
    let mut n = 1usize;
    loop {
        let next = dir.join(format!("{} ({}).{}", stem, n, ext));
        if !next.exists() {
            return next;
        }
        n += 1;
    }
}

pub fn write_export_file(path: &Path, file_name: &str, segments: &[SegmentRecord], format: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建导出目录失败: {}", e))?;
    }
    let content = render_content(file_name, segments, format);
    fs::write(path, content.as_bytes()).map_err(|e| format!("写入导出文件失败: {}", e))?;
    Ok(())
}

pub fn auto_save_task(
    source_dir: &str,
    save_mode: &str,
    output_dir: &str,
    file_name: &str,
    segments: &[SegmentRecord],
    formats: &[String],
) -> Result<Vec<String>, String> {
    let target_dir = if save_mode == "custom" && !output_dir.trim().is_empty() {
        PathBuf::from(output_dir.trim())
    } else {
        PathBuf::from(source_dir)
    };
    fs::create_dir_all(&target_dir).map_err(|e| format!("创建自动保存目录失败: {}", e))?;

    let stem = Path::new(file_name)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| file_name.to_string());

    let mut saved = Vec::new();
    for fmt in formats {
        if !matches!(fmt.as_str(), "txt" | "srt" | "md") {
            continue;
        }
        let target = resolve_non_conflicting_path(&target_dir, &stem, fmt);
        write_export_file(&target, file_name, segments, fmt)?;
        saved.push(target.to_string_lossy().to_string());
    }
    Ok(saved)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn srt_and_bom_crlf_and_conflict_naming() {
        assert_eq!(format_srt_time(315), "00:00:00,315");
        assert_eq!(format_srt_time(3_661_042), "01:01:01,042");

        let segs = vec![SegmentRecord {
            idx: 0,
            start_ms: 315,
            end_ms: 4820,
            paragraph_idx: 0,
            raw_text: "大家好。".into(),
            edited_text: "大家好。".into(),
        }];
        let rendered = render_content("demo.mp4", &segs, "srt");
        assert!(rendered.starts_with('\u{feff}'));
        assert!(rendered.contains("00:00:00,315 --> 00:00:04,820\r\n大家好。"));

        let dir = std::env::temp_dir().join(format!("voiceink_exp_test_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let p0 = resolve_non_conflicting_path(&dir, "demo", "txt");
        assert!(p0.ends_with("demo.txt"));
        fs::write(&p0, "a").unwrap();
        let p1 = resolve_non_conflicting_path(&dir, "demo", "txt");
        assert!(p1.ends_with("demo (1).txt"));
        let _ = fs::remove_dir_all(&dir);
    }
}
