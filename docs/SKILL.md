# VoiceInk AI 控制技能说明

`voiceink-cli.exe` 是 **声印 · VoiceInk** 的本地命令行接口，供 Agent 或脚本以结构化 JSON 驱动本地音视频转写、历史检索、文稿读取与规则维护。

## 核心特点

- **零启动只读**：查询历史、全文检索、读取已有文稿、导出新文件时直接以只读模式读取本地 SQLite，不启动桌面窗口，零显存占用。
- **按需无头后台**：提交转写、切换模型、更新规则等写操作在软件未打开时，会自动以 `--headless` 无窗口模式启动后台服务，并在闲置超时后自动释放显存并退出。
- **单实例共享**：与桌面端共享同一推理进程与任务队列，绝不重复加载模型。

## 前置条件

1. 在 VoiceInk 设置页「AI 控制接口」中开启「启用 AI 控制接口」。
2. 若希望在软件未打开时也能执行转写，请保持「允许后台静默启动」为开启状态。
3. 所有命令建议加上 `--json` 参数，输出纯 UTF-8 JSON（适合 PowerShell / 脚本解析）。

## 常用命令

### 1. 查看状态与环境

```powershell
voiceink-cli.exe status --json
voiceink-cli.exe preflight --json
```

### 2. 提交转写任务

默认异步返回 `taskId`；短音频可附带 `--wait-seconds` 直接等待完成：

```powershell
voiceink-cli.exe transcribe "D:\Videos\demo.mp4" --json
voiceink-cli.exe transcribe "D:\Videos\short.mp3" --wait-seconds 60 --json
voiceink-cli.exe tasks wait <task_id> --timeout-seconds 120 --json
```

### 3. 查询历史与全文检索

```powershell
voiceink-cli.exe tasks list --archived true --json
voiceink-cli.exe search "冷暖关系" --json
```

### 4. 分页读取超长文稿或落盘读取

```powershell
voiceink-cli.exe transcript <task_id> --format plain --offset-chars 0 --limit-chars 8000 --json
voiceink-cli.exe transcript <task_id> --format srt --output-mode file --json
```

### 5. 导出文稿

```powershell
voiceink-cli.exe export <task_id> --format md --output-path "D:\Notes\demo.md" --json
```

### 6. 模型管理与规则维护

```powershell
voiceink-cli.exe model switch sensevoice-small --json
voiceink-cli.exe model release --json
voiceink-cli.exe rules set --global-hotwords "声印`nVoiceInk" --json
voiceink-cli.exe rules set --filler-rules "马提斯 = 马蒂斯" --json
```

### 7. 实时事件流

```powershell
voiceink-cli.exe events --task-id <task_id>
```

## 边界处理提示

- 切换模型时若存在活跃 `asr` 任务，默认返回 `MODEL_SWITCH_BLOCKED_BY_ACTIVE_ASR`，需确认后再传 `--force-pause`。
- 恢复与当前模型不一致的断点任务，需显式传入 `--strategy restart|continue|switch_back`。
- 删除任务（`tasks delete`）和覆盖导出（`export --overwrite`）需要用户在设置中显式开启「允许删除与覆盖操作」。
