"""ModelScope downloader with periodic directory byte-size progress events."""

from __future__ import annotations

import os
import sys
import threading
import time
from typing import Any, Callable


def _dir_size_bytes(path: str) -> int:
    total = 0
    if not os.path.isdir(path):
        return 0
    for root, _dirs, files in os.walk(path):
        for name in files:
            try:
                total += os.path.getsize(os.path.join(root, name))
            except OSError:
                pass
    return total


def _estimate_repo_size_and_file(repo_id: str) -> int:
    """Best-effort lookup of total repo size via ModelScope HubApi."""
    try:
        from modelscope.hub.api import HubApi

        api = HubApi()
        files = api.get_model_files(repo_id)
        total = 0
        for item in files or []:
            if isinstance(item, dict):
                size = item.get("Size") or item.get("size") or 0
                if isinstance(size, (int, float)):
                    total += int(size)
        return total
    except Exception as exc:
        sys.stderr.write(f"[downloader] Could not estimate size for {repo_id}: {exc}\n")
        sys.stderr.flush()
        return 0


def _import_snapshot_download() -> Callable[..., str]:
    try:
        from modelscope.hub.snapshot_download import snapshot_download

        return snapshot_download
    except ImportError:
        from modelscope import snapshot_download

        return snapshot_download


def download_repos(
    models_dir: str,
    repos: list[str],
    is_cancelled: Callable[[], bool],
    on_progress: Callable[[dict[str, Any]], None],
    on_repo_done: Callable[[dict[str, Any]], None],
) -> list[dict[str, str]]:
    os.makedirs(models_dir, exist_ok=True)
    snapshot_download = _import_snapshot_download()
    results: list[dict[str, str]] = []

    for repo_id in repos:
        if is_cancelled():
            raise InterruptedError("cancelled")

        parts = [p for p in repo_id.replace("\\", "/").split("/") if p]
        target_dir = os.path.join(models_dir, *parts)
        os.makedirs(target_dir, exist_ok=True)

        total_bytes = _estimate_repo_size_and_file(repo_id)
        done_flag = threading.Event()
        err_holder: list[BaseException] = []

        def _monitor() -> None:
            while not done_flag.is_set():
                if is_cancelled():
                    return
                downloaded = _dir_size_bytes(target_dir)
                pct = (
                    min(99.0, round(downloaded / total_bytes * 100.0, 1))
                    if total_bytes > 0
                    else 0.0
                )
                on_progress(
                    {
                        "repo": repo_id,
                        "downloaded_bytes": downloaded,
                        "total_bytes": total_bytes,
                        "file": "",
                        "percent": pct,
                    }
                )
                time.sleep(0.25)

        def _run_download() -> None:
            try:
                snapshot_download(repo_id, local_dir=target_dir)
            except BaseException as exc:  # noqa: BLE001
                err_holder.append(exc)
            finally:
                done_flag.set()

        mon_thread = threading.Thread(target=_monitor, name=f"dl-mon-{parts[-1]}", daemon=True)
        dl_thread = threading.Thread(target=_run_download, name=f"dl-run-{parts[-1]}", daemon=True)
        mon_thread.start()
        dl_thread.start()

        while not done_flag.is_set():
            if is_cancelled():
                # Allow cooperative exit; host terminates worker process if download blocks in I/O
                raise InterruptedError("cancelled")
            time.sleep(0.1)

        dl_thread.join(timeout=1.0)
        mon_thread.join(timeout=1.0)

        if err_holder:
            raise err_holder[0]

        final_size = _dir_size_bytes(target_dir)
        on_progress(
            {
                "repo": repo_id,
                "downloaded_bytes": final_size,
                "total_bytes": max(total_bytes, final_size),
                "file": "",
                "percent": 100.0,
            }
        )
        on_repo_done({"repo": repo_id, "local_dir": target_dir})
        results.append({"repo": repo_id, "local_dir": target_dir})

    return results
