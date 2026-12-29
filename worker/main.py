"""VoiceInk Python worker — stdin/stdout NDJSON RPC daemon.

CRITICAL: OS fd 1 is duplicated for pure NDJSON RPC BEFORE any third-party
imports, and fd 1 is redirected to fd 2 so Python prints, warnings, tqdm,
and C/C++ stdout chatter go solely to stderr (captured in worker.log).
"""

from __future__ import annotations

import os
import sys

# --- Strict stdout isolation MUST happen before any other import ---
_RPC_FD = os.dup(1)
_RPC_OUT = os.fdopen(_RPC_FD, "w", encoding="utf-8", buffering=1)
os.dup2(2, 1)
sys.stdout = sys.stderr

os.environ.setdefault("PYTHONUTF8", "1")
os.environ.setdefault("PYTHONIOENCODING", "utf-8")
os.environ.setdefault("TOKENIZERS_PARALLELISM", "false")
os.environ.setdefault("TQDM_DISABLE", "1")

# Allow sibling imports when executed as `python worker/main.py`
_WORKER_DIR = os.path.dirname(os.path.abspath(__file__))
if _WORKER_DIR not in sys.path:
    sys.path.insert(0, _WORKER_DIR)

import json
import queue
import threading
import traceback
from typing import Any

from asr_runner import AsrRunner
from downloader import download_repos
from vad_runner import VadRunner

WORKER_VERSION = "0.2.0"

_WRITE_LOCK = threading.Lock()
_CANCEL_TASKS: set[str] = set()
_CANCEL_LOCK = threading.Lock()
_ACTIVE_CANCEL_EVENT = threading.Event()
_SHUTDOWN_EVENT = threading.Event()
_TASK_QUEUE: queue.Queue[dict[str, Any] | None] = queue.Queue()

_VAD = VadRunner()
_ASR = AsrRunner()


class RpcError(Exception):
    def __init__(self, code: str, message: str, detail: str = "") -> None:
        super().__init__(message)
        self.code = code
        self.message = message
        self.detail = detail


def emit(payload: dict[str, Any]) -> None:
    line = json.dumps(payload, ensure_ascii=False, separators=(",", ":"))
    with _WRITE_LOCK:
        _RPC_OUT.write(line + "\n")
        _RPC_OUT.flush()


def send_ok(req_id: str, result: Any) -> None:
    emit({"type": "response", "id": req_id, "ok": True, "result": result})


def send_err(req_id: str, code: str, message: str, detail: str = "") -> None:
    emit(
        {
            "type": "response",
            "id": req_id,
            "ok": False,
            "error": {"code": code, "message": message, "detail": detail},
        }
    )


def emit_event(event: str, data: dict[str, Any], task_id: str | None = None) -> None:
    msg: dict[str, Any] = {"type": "event", "event": event, "data": data}
    if task_id is not None:
        msg["task_id"] = task_id
    emit(msg)


def is_cancelled(task_id: str | None = None) -> bool:
    if _SHUTDOWN_EVENT.is_set() or _ACTIVE_CANCEL_EVENT.is_set():
        return True
    if task_id:
        with _CANCEL_LOCK:
            return task_id in _CANCEL_TASKS
    return False


def clear_cancel(task_id: str | None = None) -> None:
    _ACTIVE_CANCEL_EVENT.clear()
    if task_id:
        with _CANCEL_LOCK:
            _CANCEL_TASKS.discard(task_id)


def _classify_exception(exc: BaseException) -> tuple[str, str]:
    name = type(exc).__name__
    msg = str(exc) or name
    low = msg.lower()
    if "out of memory" in low or name == "OutOfMemoryError":
        return "CUDA_OOM", msg
    if "no cuda" in low or "cuda unavailable" in low or "driver" in low and "cuda" in low:
        return "CUDA_UNAVAILABLE", msg
    if isinstance(exc, FileNotFoundError):
        return "MODEL_NOT_FOUND", msg
    if isinstance(exc, (ImportError, ModuleNotFoundError)):
        return "ENV_ERROR", msg
    return "UNKNOWN", msg


def _handle_load_models(req_id: str, params: dict[str, Any]) -> None:
    asr_repo_dir = str(params.get("asr_repo_dir", "")).strip()
    vad_repo_dir = str(params.get("vad_repo_dir", "")).strip()
    model_id = str(params.get("model_id", "fun-asr-nano")).strip() or "fun-asr-nano"
    device = str(params.get("device", "cuda:0")).strip() or "cuda:0"

    if not asr_repo_dir or not os.path.isdir(asr_repo_dir):
        send_err(req_id, "MODEL_NOT_FOUND", f"识别模型目录不存在：{model_id}", asr_repo_dir)
        return
    if not vad_repo_dir or not os.path.isdir(vad_repo_dir):
        send_err(req_id, "MODEL_NOT_FOUND", "fsmn-vad 模型目录不存在", vad_repo_dir)
        return

    try:
        import torch

        if device.startswith("cuda") and not torch.cuda.is_available():
            send_err(req_id, "CUDA_UNAVAILABLE", "当前 PyTorch 无法使用 CUDA 设备")
            return

        _VAD.load(vad_repo_dir, device=device)
        _ASR.load(asr_repo_dir, device=device, model_id=model_id)

        vram_mb = 0
        if device.startswith("cuda") and torch.cuda.is_available():
            vram_mb = int(torch.cuda.memory_allocated(0) / (1024 * 1024))

        send_ok(
            req_id,
            {
                "vram_allocated_mb": vram_mb,
                "asr_loaded": _ASR.is_loaded,
                "vad_loaded": _VAD.is_loaded,
                "model_id": _ASR.model_id,
                "device": device,
            },
        )
    except Exception as exc:
        code, message = _classify_exception(exc)
        send_err(req_id, code, message, traceback.format_exc())


def _handle_run_vad(req_id: str, params: dict[str, Any]) -> None:
    task_id = str(params.get("task_id", ""))
    wav_path = str(params.get("wav_path", ""))
    max_ms = int(params.get("max_single_segment_ms", 30000))
    clear_cancel(task_id)

    if not wav_path or not os.path.isfile(wav_path):
        send_err(req_id, "AUDIO_DECODE_ERROR", "待切片音频文件不存在", wav_path)
        return
    if not _VAD.is_loaded:
        send_err(req_id, "MODEL_NOT_FOUND", "VAD 模型尚未加载")
        return

    try:
        segments = _VAD.run(
            wav_path,
            max_single_segment_ms=max_ms,
            is_cancelled=lambda: is_cancelled(task_id),
            on_progress=lambda pct: emit_event("vad_progress", {"percent": pct}, task_id=task_id),
        )
        if is_cancelled(task_id):
            send_err(req_id, "CANCELLED", "任务已取消")
            return
        send_ok(req_id, {"count": len(segments), "segments": segments})
    except RuntimeError as exc:
        if str(exc) == "CANCELLED":
            send_err(req_id, "CANCELLED", "任务已取消")
            return
        code, message = _classify_exception(exc)
        send_err(req_id, code, message, traceback.format_exc())
    except Exception as exc:
        code, message = _classify_exception(exc)
        send_err(req_id, code, message, traceback.format_exc())


def _handle_run_asr(req_id: str, params: dict[str, Any]) -> None:
    task_id = str(params.get("task_id", ""))
    wav_path = str(params.get("wav_path", ""))
    segments = params.get("segments") or []
    start_index = int(params.get("start_index", 0))
    batch_size = max(1, int(params.get("batch_size", 4)))
    language = str(params.get("language", "中文"))
    itn = bool(params.get("itn", True))
    hotwords = [str(w).strip() for w in (params.get("hotwords") or []) if str(w).strip()]
    clear_cancel(task_id)

    if not wav_path or not os.path.isfile(wav_path):
        send_err(req_id, "AUDIO_DECODE_ERROR", "待识别音频文件不存在", wav_path)
        return
    if not _ASR.is_loaded:
        send_err(req_id, "MODEL_NOT_FOUND", "ASR 模型尚未加载")
        return
    if not segments:
        send_ok(req_id, {"processed": 0, "total": 0})
        return

    try:
        processed = _ASR.run_streaming(
            wav_path=wav_path,
            segments=segments,
            start_index=start_index,
            batch_size=batch_size,
            language=language,
            itn=itn,
            hotwords=hotwords,
            is_cancelled=lambda: is_cancelled(task_id),
            on_batch=lambda data: emit_event("asr_batch", data, task_id=task_id),
        )
        if is_cancelled(task_id):
            send_err(req_id, "CANCELLED", "任务已暂停或取消", f"processed={processed}")
            return
        send_ok(req_id, {"processed": processed, "total": len(segments)})
    except RuntimeError as exc:
        code, message = _classify_exception(exc)
        if str(exc) == "CANCELLED":
            code = "CANCELLED"
            message = "任务已暂停或取消"
        send_err(req_id, code, message, traceback.format_exc())
    except Exception as exc:
        code, message = _classify_exception(exc)
        send_err(req_id, code, message, traceback.format_exc())


def _handle_download_models(req_id: str, params: dict[str, Any]) -> None:
    models_dir = str(params.get("models_dir", "")).strip()
    repos = [str(r).strip() for r in (params.get("repos") or []) if str(r).strip()]
    clear_cancel(None)

    if not models_dir:
        send_err(req_id, "DOWNLOAD_FAILED", "模型保存目录不能为空")
        return
    if not repos:
        send_err(req_id, "DOWNLOAD_FAILED", "未指定待下载模型列表")
        return

    try:
        results = download_repos(
            models_dir=models_dir,
            repos=repos,
            is_cancelled=lambda: is_cancelled(None),
            on_progress=lambda data: emit_event("download_progress", data),
            on_repo_done=lambda data: emit_event("download_done", data),
        )
        if is_cancelled(None):
            send_err(req_id, "CANCELLED", "下载已暂停")
            return
        send_ok(req_id, {"repos": results})
    except InterruptedError:
        send_err(req_id, "CANCELLED", "下载已暂停")
    except Exception as exc:
        code, message = _classify_exception(exc)
        if code == "UNKNOWN":
            code = "DOWNLOAD_FAILED"
        send_err(req_id, code, message, traceback.format_exc())


def _worker_loop() -> None:
    while True:
        req = _TASK_QUEUE.get()
        if req is None:
            break
        req_id = str(req.get("id", ""))
        method = str(req.get("method", ""))
        params = req.get("params") or {}
        if not isinstance(params, dict):
            params = {}
        try:
            if method == "load_models":
                _handle_load_models(req_id, params)
            elif method == "run_vad":
                _handle_run_vad(req_id, params)
            elif method == "run_asr":
                _handle_run_asr(req_id, params)
            elif method == "download_models":
                _handle_download_models(req_id, params)
            else:
                send_err(req_id, "UNKNOWN", f"未知方法: {method}")
        except Exception as exc:
            send_err(req_id, "UNKNOWN", str(exc), traceback.format_exc())


def _stdin_loop() -> None:
    try:
        while True:
            raw_line = sys.stdin.readline()
            if not raw_line:
                break
            line = raw_line.strip()
            if not line:
                continue
            try:
                req = json.loads(line)
            except json.JSONDecodeError as exc:
                sys.stderr.write(f"[worker] Invalid JSON request: {exc}\n")
                sys.stderr.flush()
                continue

            req_id = str(req.get("id", ""))
            method = str(req.get("method", ""))
            params = req.get("params") or {}

            if method == "ping":
                send_ok(
                    req_id,
                    {
                        "version": WORKER_VERSION,
                        "pid": os.getpid(),
                        "python": sys.version.split()[0],
                        "asr_loaded": _ASR.is_loaded,
                        "vad_loaded": _VAD.is_loaded,
                        "model_id": _ASR.model_id,
                    },
                )
            elif method == "cancel":
                task_id = str(params.get("task_id", "")) if isinstance(params, dict) else ""
                if task_id:
                    with _CANCEL_LOCK:
                        _CANCEL_TASKS.add(task_id)
                _ACTIVE_CANCEL_EVENT.set()
                send_ok(req_id, {"cancelled": True, "task_id": task_id})
            elif method == "shutdown":
                _SHUTDOWN_EVENT.set()
                _ACTIVE_CANCEL_EVENT.set()
                send_ok(req_id, {"bye": True})
                break
            else:
                _TASK_QUEUE.put(req)
    except Exception as exc:
        sys.stderr.write(f"[worker] stdin loop error: {exc}\n")
        sys.stderr.flush()
    finally:
        _SHUTDOWN_EVENT.set()
        _ACTIVE_CANCEL_EVENT.set()
        _TASK_QUEUE.put(None)


def _preload_ml_modules() -> None:
    # On Windows, importing numpy/torch while another thread holds a pending
    # synchronous ReadFile on stdin deadlocks inside CRT/DLL initialization.
    # Pre-import heavy native modules on the main thread before starting stdin reader.
    for mod in ("numpy", "torch", "soundfile", "transformers", "funasr"):
        try:
            __import__(mod)
        except Exception:
            pass


def main() -> int:
    _preload_ml_modules()
    # Read stdin on a daemon thread and execute torch/numpy/funasr on the MAIN thread.
    reader_thread = threading.Thread(target=_stdin_loop, name="voiceink-stdin", daemon=True)
    reader_thread.start()

    try:
        _worker_loop()
    except KeyboardInterrupt:
        _SHUTDOWN_EVENT.set()
        _ACTIVE_CANCEL_EVENT.set()

    reader_thread.join(timeout=1.0)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
