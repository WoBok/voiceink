"""Local fsmn-vad runner wrapping funasr.AutoModel with chunked progress."""

from __future__ import annotations

import sys
from typing import Any, Callable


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

    @staticmethod
    def _normalize_segments(res: Any) -> list[list[int]]:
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

    def run(
        self,
        wav_path: str,
        max_single_segment_ms: int = 30000,
        is_cancelled: Callable[[], bool] | None = None,
        on_progress: Callable[[int], None] | None = None,
    ) -> list[list[int]]:
        if self._model is None:
            raise RuntimeError("VAD model is not loaded")

        try:
            import soundfile as sf

            audio, sr = sf.read(wav_path, dtype="float32")
            if getattr(audio, "ndim", 1) > 1:
                audio = audio.mean(axis=1)
        except Exception as exc:
            sys.stderr.write(f"[vad] soundfile read failed ({exc}); falling back to whole-file call\n")
            sys.stderr.flush()
            if on_progress:
                on_progress(0)
            res = self._model.generate(
                input=wav_path,
                max_single_segment_time=max_single_segment_ms,
            )
            if is_cancelled and is_cancelled():
                raise RuntimeError("CANCELLED")
            if on_progress:
                on_progress(100)
            return self._normalize_segments(res)

        total_samples = len(audio)
        if total_samples == 0:
            if on_progress:
                on_progress(100)
            return []

        # Stream in 30-second chunks sharing a single cache so long media reports real progress
        # and responds promptly to pause/cancel requests.
        chunk_ms = 30000
        chunk_samples = max(1, int(round(sr * chunk_ms / 1000.0)))
        cache: dict[str, Any] = {}
        segments: list[list[int]] = []
        last_pct = -1

        if on_progress:
            on_progress(0)
            last_pct = 0

        cursor = 0
        while cursor < total_samples:
            if is_cancelled and is_cancelled():
                raise RuntimeError("CANCELLED")

            end_sample = min(total_samples, cursor + chunk_samples)
            is_last = end_sample >= total_samples
            chunk = audio[cursor:end_sample]

            res = self._model.generate(
                input=chunk,
                cache=cache,
                chunk_size=chunk_ms,
                is_streaming_input=False,
                is_final=is_last,
                max_single_segment_time=max_single_segment_ms,
            )
            segments.extend(self._normalize_segments(res))

            pct = 100 if is_last else min(99, int(round(end_sample / total_samples * 100)))
            if on_progress and pct != last_pct:
                on_progress(pct)
                last_pct = pct

            cursor = end_sample

        return segments
