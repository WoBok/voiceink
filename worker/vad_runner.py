"""Local fsmn-vad runner wrapping funasr.AutoModel."""

from __future__ import annotations

from typing import Any


class VadRunner:
    def __init__(self) -> None:
        self._model: Any = None
        self._device: str = "cuda:0"

    @property
    def is_loaded(self) -> bool:
        return self._model is not None

    def load(self, vad_repo_dir: str, device: str = "cuda:0") -> None:
        from funasr import AutoModel

        self._device = device
        self._model = AutoModel(
            model=vad_repo_dir,
            device=device,
            disable_update=True,
        )

    def run(self, wav_path: str, max_single_segment_ms: int = 30000) -> list[list[int]]:
        if self._model is None:
            raise RuntimeError("VAD model is not loaded")

        res = self._model.generate(
            input=wav_path,
            max_single_segment_time=max_single_segment_ms,
        )
        if not res:
            return []

        first = res[0]
        raw_segments = first.get("value", []) if isinstance(first, dict) else []
        normalized: list[list[int]] = []
        for pair in raw_segments:
            if not isinstance(pair, (list, tuple)) or len(pair) < 2:
                continue
            start_ms = max(0, int(pair[0]))
            end_ms = max(start_ms + 1, int(pair[1]))
            normalized.append([start_ms, end_ms])
        return normalized
