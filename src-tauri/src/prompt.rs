use crate::config::AppConfig;
use crate::models::{get_model_spec, VAD_REPO_ID};
use crate::paths::{config_path, local_data_dir};
use crate::preflight::PreflightReport;

pub fn build_agent_prompt(cfg: &AppConfig, report: &PreflightReport) -> String {
    let cfg_path = config_path().to_string_lossy().to_string();
    let default_root = local_data_dir().to_string_lossy().to_string();
    let active_spec = get_model_spec(&cfg.model_id);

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

    let verify_py = if !cfg.python_path.trim().is_empty() {
        cfg.python_path.trim().to_string()
    } else if let Some(p) = report.tools.python_path.as_deref() {
        p.to_string()
    } else {
        "<实际 python.exe 绝对路径>".to_string()
    };
    let verify_ff = if !cfg.ffmpeg_path.trim().is_empty() {
        cfg.ffmpeg_path.trim().to_string()
    } else if let Some(f) = report.tools.ffmpeg_path.as_deref() {
        f.to_string()
    } else {
        "<实际 ffmpeg.exe 绝对路径>".to_string()
    };

    format!(
        r#"# 修复 声印 (VoiceInk) 的 Windows 本地推理环境

请先复核下列本机体检快照，仅修复缺失或异常项。修复完成后逐项汇报实际路径、依赖版本与验收命令输出。

## 硬件与当前配置快照
- 系统：Windows 11 x64
- 显卡与驱动：{gpu_line}
- 配置文件路径：`{cfg_path}`（支持 Agent 增量更新工具路径）
- 当前探测到的 Python 候选：`{detected_py}`
- 用户手动配置的 Python 路径：{manual_py}
- 当前探测到的 FFmpeg：`{detected_ff}`
- 用户配置的模型缓存目录：{models_dir}
- 默认建议根目录：`{default_root}`
- 当前选用识别模型：`{active_model_name}`（`{active_model_repo}`）
- 支持的识别模型：`FunAudioLLM/Fun-ASR-Nano-2512`、`iic/SenseVoiceSmall`
- 共用切片模型：`{vad_repo}`

## 环境检测结果（{passed}/{total} 通过）
{checks_md}

---

## 执行步骤与约束（务必按顺序遵守）

### 第 1 步：只读盘点，优先复用本机已有资源
在新建目录或下载任何大文件前，请先只读检查本机已有资源，能安全复用则优先复用：
1. **已有独立虚拟环境**：检查本机是否已有可用的隔离环境（venv / Conda，Python 3.10–3.12 x64），若已装好可用 CUDA 版 `torch` / `funasr` 则直接复用。
2. **已有 FFmpeg**：检查 PATH 或常见工具目录（Scoop / Winget / Chocolatey 等）中是否已有可用的 `ffmpeg.exe` 与 `ffprobe.exe`。
3. **已有模型缓存**：检查用户已有目录或 `%USERPROFILE%\.cache\modelscope` 中是否已下载 `FunAudioLLM/Fun-ASR-Nano-2512`、`iic/SenseVoiceSmall` 与 `{vad_repo}`。
4. **本地包缓存**：安装依赖时允许复用本机已有 `pip` / `uv` wheel 缓存，减少重复下载。
5. **复用安全红线**：禁止直接向系统全局 Python 或用户其他项目的虚拟环境中安装、升级或降级依赖；禁止修改显卡驱动或系统全局 PATH；禁止删除用户原有模型或项目文件。

### 第 2 步：若需新建环境或下载，一次向用户确认安装位置与模型选择
如果第 1 步已能全部复用、无需新建目录或下载大文件，可跳过询问直接进入验收与配置回写。
否则，**在创建目录或下载前必须先暂停，在同一次提问中向用户确认以下两项**：

1. **安装位置**（仅运行环境约需 4～6 GB）：
   - **选项 A（默认用户目录）**：`{default_root}`
   - **选项 B（自定义独立目录）**：请用户输入完整的自定义文件夹路径（例如 `D:\Projects\AIProjects\VoiceInkEnvironment`）
2. **是否顺便下载模型**（若第 1 步未发现可复用缓存，未经用户明确同意禁止擅自预下载全部模型）：
   - **暂不下载**：只配好运行环境，稍后在声印软件内按需勾选下载
   - **精准模型**：下载 `FunAudioLLM/Fun-ASR-Nano-2512` 与 `{vad_repo}`（约 1.7 GB）
   - **极速模型**：下载 `iic/SenseVoiceSmall` 与 `{vad_repo}`（约 1.0 GB）
   - **两个都要**：下载 `FunAudioLLM/Fun-ASR-Nano-2512`、`iic/SenseVoiceSmall` 与 `{vad_repo}`（约 2.6 GB）

待用户确认根目录 `<ROOT>` 后，将所有新建内容统一收口到 `<ROOT>` 下，保持完全独立、不受外部环境破坏影响：
```text
<ROOT>\
├── python\             # 独立 Python 3.11/3.12 x64 运行时（与系统 Python 完全解耦）
├── venv\               # 声印专属虚拟环境（基于 <ROOT>\python 创建，确保 sys.prefix != sys.base_prefix）
├── tools\ffmpeg\bin\   # ffmpeg.exe + ffprobe.exe（仅在需要下载时放入）
├── models\             # 模型目录（新建或复用后同步写入 config.json 的 modelsDir）
└── .cache\             # 安装期临时重定向 PIP_CACHE_DIR / UV_CACHE_DIR / TEMP，验收后清理，不占 C 盘
```
> 说明：优先使用独立 Python 运行时（例如通过 `uv` 获取 `python-build-standalone` 放入 `<ROOT>\python\`，或官方独立解释器）再创建 `<ROOT>\venv\`，确保即使系统原有 Python / Conda 被卸载或损坏，声印仍可正常运行。

### 第 3 步：需要下载时，优先使用国内安全可信的镜像源
所有下载必须满足：**仅使用国内知名高校或云厂商的官方 HTTPS 镜像**，禁止使用来路不明的第三方网盘或私人反代，禁止跳过 TLS/SSL 证书校验，且仅在当前命令或进程环境变量中临时指定源（不修改用户全局 pip / uv 配置）。若镜像缺少目标版本，自动平滑回退到官方源：

1. **普通 PyPI 依赖**（`funasr`、`modelscope`、`soundfile`、`numpy`、`sentencepiece` 等）：
   - 优先顺序：
     1. 清华 TUNA：`https://pypi.tuna.tsinghua.edu.cn/simple`
     2. 阿里云：`https://mirrors.aliyun.com/pypi/simple/`
     3. 中科大：`https://pypi.mirrors.ustc.edu.cn/simple/`
   - 回退源：`https://pypi.org/simple`
2. **PyTorch CUDA 轮子**（`torch`、`torchaudio`）：
   - 注意：普通 PyPI 镜像通常不含 Windows CUDA 轮子，请使用专门的 PyTorch wheel 镜像，并根据本机 `nvidia-smi` 显示的最高 CUDA 版本向下匹配 `<cu版本>`（例如 `cu124` / `cu126` / `cu128`）：
     1. 南京大学镜像：`https://mirror.nju.edu.cn/pytorch/whl/<cu版本>`
     2. 阿里云镜像：`https://mirrors.aliyun.com/pytorch-wheels/<cu版本>/`
   - 回退源：`https://download.pytorch.org/whl/<cu版本>`
   - 若升级或重装 PyTorch，先记录 `pip freeze`；遇到依赖冲突先向用户报告，禁止盲目强制覆盖。
3. **独立 Python 运行时**（若使用 `uv` 安装）：
   - 优先通过国内可信镜像（如南京大学镜像 `UV_PYTHON_INSTALL_MIRROR=https://mirror.nju.edu.cn/github-release/astral-sh/python-build-standalone`）加速；不可达时回退官方源。
4. **模型权重**（仅在用户第 2 步同意顺便下载时执行）：
   - 使用阿里魔搭社区（ModelScope，`modelscope.cn`，国内直连高速），不走 HuggingFace。
   - 使用 `snapshot_download(repo_id, local_dir='<ROOT>\\models\\<repo_id>')` 下载，确保软件可直接识别复用。
5. **FFmpeg Windows x64**（需同时包含 `ffmpeg.exe` 与 `ffprobe.exe`）：
   - 仅使用 FFmpeg 官网认可的构建来源（Gyan.dev / BtbN，可通过 `winget` 的 `Gyan.FFmpeg` 或国内可信开源镜像获取原包），解压到 `<ROOT>\tools\ffmpeg\bin\` 并校验版本输出。

### 第 4 步：验收、清理临时缓存并自动回写配置
1. 将下方脚本中的路径替换为**实际复用或新建的绝对路径**并执行验收：
```powershell
$py = '{verify_py}'
$ffmpeg = '{verify_ff}'
nvidia-smi
& $py -m pip check
& $py -c "import sys,torch,torchaudio,funasr,modelscope,soundfile,numpy,sentencepiece; assert sys.prefix != sys.base_prefix, 'not in venv'; print(sys.executable, torch.__version__, torchaudio.__version__); assert torch.cuda.is_available(); print(torch.cuda.get_device_name(0)); print(torch.ones(1, device='cuda'))"
& $ffmpeg -version
```
2. 验收通过后，若创建了 `<ROOT>\.cache\`，将其清理以释放磁盘空间（不要删除用户原本的全局缓存）。
3. 读取 `{cfg_path}`（若不存在则按规范创建），**严格保留其余所有用户设置字段**，仅将验收通过的实际绝对路径写入：
   - `pythonPath`
   - `ffmpegPath`
   - `modelsDir`（若本次在 `<ROOT>\models` 新建或确认了可复用的模型目录）
   - 若用户第 2 步仅选择下载了 `iic/SenseVoiceSmall`，可同时将 `modelId` 设为 `"sensevoice-small"`
   以合法 UTF-8 JSON 保存。
4. 完成后提醒用户在声印（VoiceInk）内直接点击「重新检测」；软件会先热重载 `config.json` 再复检确认 5/5 通过。"#,
        gpu_line = gpu_line,
        cfg_path = cfg_path,
        detected_py = detected_py,
        manual_py = manual_py,
        detected_ff = detected_ff,
        models_dir = models_dir,
        default_root = default_root,
        active_model_name = active_spec.name,
        active_model_repo = active_spec.repo_id,
        vad_repo = VAD_REPO_ID,
        passed = report.passed,
        total = report.total,
        checks_md = checks_md,
        verify_py = verify_py.replace('\'', "''"),
        verify_ff = verify_ff.replace('\'', "''"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preflight::{CheckItem, GpuTelemetry, ModelEntryStatus, ModelStatus, ResolvedTools};

    #[test]
    fn prompt_contains_reuse_dir_choice_mirrors_and_dynamic_values() {
        let cfg = AppConfig::default();
        let report = PreflightReport {
            passed: 2,
            total: 5,
            all_ok: false,
            checks: vec![CheckItem {
                key: "gpu".to_string(),
                title: "NVIDIA 显卡与驱动".to_string(),
                ok: true,
                warn: false,
                detail: "Test GPU · 驱动 560.00".to_string(),
                code: "ok".to_string(),
            }],
            gpu: GpuTelemetry {
                available: true,
                name: "Test GPU".to_string(),
                used_mb: 1024,
                total_mb: 8192,
                driver_version: "560.00".to_string(),
                cuda_version: "12.6".to_string(),
            },
            tools: ResolvedTools {
                python_path: None,
                python_source: "none".to_string(),
                ffmpeg_path: None,
                ffmpeg_source: "none".to_string(),
                models_dir: None,
                models_source: "none".to_string(),
                python_is_global: false,
            },
            models: ModelStatus {
                ready: false,
                any_ready: false,
                active_model_id: "fun-asr-nano".to_string(),
                active_dir: String::new(),
                asr_dir: None,
                vad_dir: None,
                vad_ready: false,
                detected_cache_dir: None,
                available_models: vec![ModelEntryStatus {
                    id: "fun-asr-nano".to_string(),
                    name: "Fun-ASR-Nano-2512".to_string(),
                    repo_id: "FunAudioLLM/Fun-ASR-Nano-2512".to_string(),
                    ready: false,
                    dir: None,
                }],
            },
            agent_prompt: String::new(),
            checked_at: 0,
        };

        let out = build_agent_prompt(&cfg, &report);

        assert!(out.contains("只读盘点，优先复用本机已有资源"));
        assert!(out.contains("选项 A（默认用户目录）"));
        assert!(out.contains("选项 B（自定义独立目录）"));
        assert!(out.contains("是否顺便下载模型"));
        assert!(out.contains("iic/SenseVoiceSmall"));
        assert!(out.contains("sentencepiece"));
        assert!(out.contains("D:\\Projects\\AIProjects\\VoiceInkEnvironment"));

        for part in ["python\\", "venv\\", "tools\\ffmpeg\\bin\\", "models\\", ".cache\\"] {
            assert!(out.contains(part), "missing layout entry: {part}");
        }

        for url in [
            "https://pypi.tuna.tsinghua.edu.cn/simple",
            "https://mirrors.aliyun.com/pypi/simple/",
            "https://pypi.mirrors.ustc.edu.cn/simple/",
            "https://pypi.org/simple",
            "https://mirror.nju.edu.cn/pytorch/whl/<cu版本>",
            "https://mirrors.aliyun.com/pytorch-wheels/<cu版本>/",
            "https://download.pytorch.org/whl/<cu版本>",
            "https://mirror.nju.edu.cn/github-release/astral-sh/python-build-standalone",
            "modelscope.cn",
        ] {
            assert!(out.contains(url), "missing mirror/source url: {url}");
        }

        assert!(out.contains("sys.prefix != sys.base_prefix"));
        assert!(out.contains("soundfile,numpy,sentencepiece"));
        assert!(out.contains("pythonPath"));
        assert!(out.contains("ffmpegPath"));
        assert!(out.contains("modelsDir"));
        assert!(out.contains("modelId"));
        assert!(out.contains("config.json"));
        assert!(out.contains("Test GPU"));
        assert!(out.contains("<实际 python.exe 绝对路径>"));
        assert!(out.contains("<实际 ffmpeg.exe 绝对路径>"));

        assert!(!out.contains("4070"));
        assert!(!out.contains("NVIDIA GeForce"));
    }
}
