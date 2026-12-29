use crate::config::AppConfig;
use crate::paths::{config_path, recommended_ffmpeg_exe, recommended_venv_python};
use crate::preflight::PreflightReport;

pub fn build_agent_prompt(cfg: &AppConfig, report: &PreflightReport) -> String {
    let cfg_path = config_path().to_string_lossy().to_string();
    let rec_py = recommended_venv_python().to_string_lossy().to_string();
    let rec_ff = recommended_ffmpeg_exe().to_string_lossy().to_string();

    let gpu_line = if report.gpu.available {
        let gb = report.gpu.total_mb as f64 / 1024.0;
        let cuda = if report.gpu.cuda_version.is_empty() {
            "未知".to_string()
        } else {
            report.gpu.cuda_version.clone()
        };
        format!(
            "{} ({:.1} GB) · 驱动 {} · nvidia-smi CUDA {}",
            report.gpu.name, gb, report.gpu.driver_version, cuda
        )
    } else {
        "未检测到 NVIDIA GPU 或驱动不可用".to_string()
    };

    let detected_py = report
        .tools
        .python_path
        .as_deref()
        .unwrap_or("未检测到可用 Python 3.10–3.12 x64");
    let manual_py = if cfg.python_path.trim().is_empty() {
        "未手动配置（自动识别模式）"
    } else {
        cfg.python_path.trim()
    };
    let detected_ff = report
        .tools
        .ffmpeg_path
        .as_deref()
        .unwrap_or("未检测到可用 ffmpeg.exe");
    let models_dir = if cfg.models_dir.trim().is_empty() {
        "尚未配置（可在软件首次下载模型弹窗中选择）"
    } else {
        cfg.models_dir.trim()
    };

    let checks_md = report
        .checks
        .iter()
        .map(|c| {
            let icon = if c.ok { "通过" } else { "异常/缺失" };
            format!("- **{}** [{}]：{}", c.title, icon, c.detail)
        })
        .collect::<Vec<_>>()
        .join("\n");

    let resolved_or_rec_ff = report
        .tools
        .ffmpeg_path
        .as_deref()
        .unwrap_or(rec_ff.as_str());

    let verify_py = if !cfg.python_path.trim().is_empty() {
        cfg.python_path.trim().to_string()
    } else {
        rec_py.clone()
    };

    format!(
        r#"# 修复 声印 (VoiceInk) 的 Windows 本地推理环境

请先复核下列检测快照，仅修复缺失或异常项。修复完成后逐项汇报实际版本、路径和验收命令输出。

## 硬件与当前配置快照
- 系统：Windows 11 x64
- 显卡与驱动：{gpu_line}
- 配置文件路径：`{cfg_path}`（支持 Agent 增量更新工具路径）
- 当前探测到的 Python 候选：`{detected_py}`
- 用户手动配置的 Python 路径：{manual_py}
- 建议隔离虚拟环境路径：`{rec_py}`
- 当前探测到的 FFmpeg：`{detected_ff}`
- 建议 FFmpeg 放置路径：`{rec_ff}`
- 用户配置的模型缓存目录：{models_dir}
- 目标模型：`FunAudioLLM/Fun-ASR-Nano-2512` 与 `iic/speech_fsmn_vad_zh-cn-16k-common-pytorch`

## 环境检测结果（{passed}/{total} 通过）
{checks_md}

## 修复约束（务必遵守）
1. **隔离优先**：如需新建环境或安装/升级依赖，请使用独立虚拟环境 `%LOCALAPPDATA%\VoiceInk\venv`（推荐 Python 3.11 x64，操作前确认 `sys.prefix != sys.base_prefix`）。禁止修改系统全局 Python、显卡驱动或全局 PATH，禁止删除现有模型缓存或项目文件。
2. 如需修复 PyTorch，先记录 `pip freeze`。目标为带 CUDA 支持的 `torch` / `torchaudio`（例如 PyTorch 官方 cu124 索引 `https://download.pytorch.org/whl/cu124`）；若现有依赖存在版本冲突，先报告冲突，禁止盲目强制覆盖。
3. 如缺失核心依赖，在独立虚拟环境内安装：`funasr`、`modelscope`、`soundfile`（以及 `Fun-ASR-Nano-2512` 所需运行依赖）。
4. 如缺失 `ffmpeg.exe`，从 FFmpeg 官网列出的 Windows 构建来源获取 x64 版本（含 `ffprobe.exe`），解压放置到 `%LOCALAPPDATA%\VoiceInk\tools\ffmpeg\bin\`，无需改动全局 PATH，也不要将其打入 Tauri 安装包。
5. **修复后自动回写配置**：验收命令全部通过后，读取 `{cfg_path}`（若不存在则按规范创建），严格保留其他所有用户设置字段，仅将验收通过的实际绝对路径写入 `pythonPath`、`ffmpegPath`（如同时配置或校验了模型目录，也可写入 `modelsDir`），以合法 UTF-8 JSON 保存。

## 验收命令（PowerShell）
```powershell
$py = '{verify_py}'
$ffmpeg = '{resolved_or_rec_ff}'
nvidia-smi
& $py -m pip check
& $py -c "import sys,torch,torchaudio,funasr,modelscope,soundfile; print(sys.executable, torch.__version__, torchaudio.__version__); assert torch.cuda.is_available(); print(torch.cuda.get_device_name(0)); print(torch.ones(1, device='cuda'))"
& $ffmpeg -version
```

执行完并完成 `config.json` 回写后，请提醒用户在声印（VoiceInk）内直接点击「重新检测」；软件会先热重载 `config.json` 再复检确认 5/5 通过。"#,
        gpu_line = gpu_line,
        cfg_path = cfg_path,
        detected_py = detected_py,
        manual_py = manual_py,
        rec_py = rec_py,
        detected_ff = detected_ff,
        rec_ff = rec_ff,
        models_dir = models_dir,
        passed = report.passed,
        total = report.total,
        checks_md = checks_md,
        verify_py = verify_py.replace('\'', "''"),
        resolved_or_rec_ff = resolved_or_rec_ff.replace('\'', "''"),
    )
}
