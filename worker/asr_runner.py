"""Local Fun-ASR-Nano-2512 streaming batch runner with OOM/batch fallback."""

from __future__ import annotations

import os
import re
import sys
import tempfile
from contextlib import contextmanager
from typing import Any, Callable


@contextmanager
def _skip_random_init():
    """Skip expensive CPU random weight initialization that is immediately
    overwritten when FunASR loads model.pt (~42s -> ~0.6s on Qwen3-0.6B)."""
    ctx = None
    try:
        from transformers import initialization as _ti

        ctx = _ti.no_init_weights()
    except Exception:
        ctx = None

    if ctx is not None:
        with ctx:
            yield
        return

    import torch

    saved = {}
    for name in (
        "kaiming_uniform_",
        "kaiming_normal_",
        "xavier_uniform_",
        "xavier_normal_",
        "normal_",
        "uniform_",
    ):
        fn = getattr(torch.nn.init, name, None)
        if fn is not None:
            saved[name] = fn
            setattr(torch.nn.init, name, lambda tensor, *a, **kw: tensor)
    try:
        yield
    finally:
        for name, fn in saved.items():
            setattr(torch.nn.init, name, fn)


_TAG_RE = re.compile(r"<\|[^|>]+\|>")


def _clean_text(raw: Any) -> str:
    if raw is None:
        return ""
    text = str(raw)
    text = _TAG_RE.sub("", text)
    return text.strip()


def _is_oom_error(exc: BaseException) -> bool:
    name = type(exc).__name__.lower()
    msg = str(exc).lower()
    return "outofmemory" in name or "out of memory" in msg or "cuda error" in msg


def _clear_cuda_cache() -> None:
    try:
        import torch

        if torch.cuda.is_available():
            torch.cuda.empty_cache()
    except Exception:
        pass


class AsrRunner:
    def __init__(self) -> None:
        self._model: Any = None
        self._device: str = "cuda:0"
        self._repo_dir: str = ""
        self._model_id: str = ""

    @property
    def is_loaded(self) -> bool:
        return self._model is not None

    @property
    def model_id(self) -> str:
        return self._model_id

    def load(self, asr_repo_dir: str, device: str = "cuda:0", model_id: str = "fun-asr-nano") -> None:
        os.environ["HF_HUB_OFFLINE"] = "1"
        os.environ["TRANSFORMERS_OFFLINE"] = "1"

        from funasr import AutoModel

        self._device = device
        self._repo_dir = asr_repo_dir
        self._model_id = model_id or "fun-asr-nano"

        if self._model_id == "sensevoice-small":
            # SenseVoiceSmall uses FunASR built-in architecture; load cleanly without remote_code
            # or hooking torch.nn.init / chdir.
            self._model = AutoModel(
                model=asr_repo_dir,
                trust_remote_code=False,
                device=device,
                disable_update=True,
            )
            return

        model_py = os.path.join(asr_repo_dir, "model.py")
        kwargs: dict[str, Any] = {
            "model": asr_repo_dir,
            "device": device,
            "disable_update": True,
        }
        if os.path.isfile(model_py):
            kwargs["trust_remote_code"] = True
            kwargs["remote_code"] = model_py
        else:
            kwargs["trust_remote_code"] = False

        # Fun-ASR-Nano-2512/config.yaml references relative `init_param_path: Qwen3-0.6B`;
        # chdir into the repo directory so transformers resolves local files offline instead
        # of hanging on huggingface.co network requests.
        prev_cwd = os.getcwd()
        os.chdir(asr_repo_dir)
        try:
            with _skip_random_init():
                self._model = AutoModel(**kwargs)
        finally:
            os.chdir(prev_cwd)

    def _generate_paths(
        self,
        chunk_paths: list[str],
        batch_size: int,
        language: str,
        itn: bool,
        hotwords: list[str],
    ) -> list[str]:
        if self._model_id == "sensevoice-small":
            # SenseVoiceSmall expects `use_itn` and ISO/auto language codes, and rejects `hotwords`.
            sv_lang = language if language in ("auto", "zh", "en", "yue", "ja", "ko", "nospeech") else "auto"
            res = self._model.generate(
                input=chunk_paths,
                cache={},
                batch_size=batch_size,
                language=sv_lang,
                use_itn=itn,
            )
        else:
            kwargs: dict[str, Any] = {
                "input": chunk_paths,
                "cache": {},
                "batch_size": batch_size,
                "language": language,
                "itn": itn,
            }
            if hotwords:
                kwargs["hotwords"] = hotwords

            try:
                res = self._model.generate(**kwargs)
            except TypeError as exc:
                # Older/variant model.py may reject `hotwords` or `itn` kwargs
                msg = str(exc)
                retried = False
                if "hotwords" in msg and "hotwords" in kwargs:
                    kwargs.pop("hotwords")
                    retried = True
                if "itn" in msg and "itn" in kwargs:
                    kwargs.pop("itn")
                    retried = True
                if not retried:
                    raise
                sys.stderr.write(f"[asr] Retrying generate without unsupported kwarg: {msg}\n")
                sys.stderr.flush()
                res = self._model.generate(**kwargs)

        texts: list[str] = []
        if isinstance(res, list):
            for item in res:
                if isinstance(item, dict):
                    texts.append(_clean_text(item.get("text", "")))
                else:
                    texts.append(_clean_text(item))
        return texts

    def run_streaming(
        self,
        wav_path: str,
        segments: list[list[int]],
        start_index: int,
        batch_size: int,
        language: str,
        itn: bool,
        hotwords: list[str],
        is_cancelled: Callable[[], bool],
        on_batch: Callable[[dict[str, Any]], None],
    ) -> int:
        if self._model is None:
            raise RuntimeError("ASR model is not loaded")

        import soundfile as sf

        audio, sr = sf.read(wav_path, dtype="float32")
        if getattr(audio, "ndim", 1) > 1:
            audio = audio.mean(axis=1)

        total_samples = len(audio)
        total = len(segments)
        cursor = max(0, min(start_index, total))
        processed = 0
        current_batch = max(1, batch_size)

        with tempfile.TemporaryDirectory(prefix="voiceink_chunks_") as tmp_dir:
            while cursor < total:
                if is_cancelled():
                    break

                end_cursor = min(total, cursor + current_batch)
                batch_meta: list[tuple[int, int, int, str]] = []
                chunk_paths: list[str] = []

                for idx in range(cursor, end_cursor):
                    seg = segments[idx]
                    s_ms = max(0, int(seg[0]))
                    e_ms = max(s_ms + 1, int(seg[1]))
                    s_sample = min(total_samples, int(round(s_ms * sr / 1000.0)))
                    e_sample = min(total_samples, max(s_sample + 1, int(round(e_ms * sr / 1000.0))))
                    chunk_audio = audio[s_sample:e_sample]
                    chunk_path = os.path.join(tmp_dir, f"seg_{idx}.wav")
                    sf.write(chunk_path, chunk_audio, sr, subtype="PCM_16")
                    batch_meta.append((idx, s_ms, e_ms, chunk_path))
                    chunk_paths.append(chunk_path)

                oom_fallback = False
                eff_batch = len(chunk_paths)
                texts: list[str] = []

                try:
                    texts = self._generate_paths(
                        chunk_paths=chunk_paths,
                        batch_size=eff_batch,
                        language=language,
                        itn=itn,
                        hotwords=hotwords,
                    )
                    if len(texts) != len(batch_meta):
                        raise RuntimeError(
                            f"Batch result length mismatch: expected {len(batch_meta)}, got {len(texts)}"
                        )
                except Exception as exc:
                    if len(chunk_paths) == 1:
                        if _is_oom_error(exc):
                            _clear_cuda_cache()
                        raise
                    sys.stderr.write(
                        f"[asr] Batch size {eff_batch} failed ({type(exc).__name__}: {exc}); falling back to 1\n"
                    )
                    sys.stderr.flush()
                    _clear_cuda_cache()
                    oom_fallback = _is_oom_error(exc)
                    current_batch = 1
                    eff_batch = 1
                    texts = []
                    for _idx, _s_ms, _e_ms, path in batch_meta:
                        if is_cancelled():
                            raise RuntimeError("CANCELLED") from None
                        single = self._generate_paths(
                            chunk_paths=[path],
                            batch_size=1,
                            language=language,
                            itn=itn,
                            hotwords=hotwords,
                        )
                        texts.append(single[0] if single else "")

                items = []
                for (idx, s_ms, e_ms, path), txt in zip(batch_meta, texts):
                    items.append(
                        {
                            "idx": idx,
                            "start_ms": s_ms,
                            "end_ms": e_ms,
                            "text": txt,
                        }
                    )
                    try:
                        os.remove(path)
                    except OSError:
                        pass

                on_batch(
                    {
                        "items": items,
                        "effective_batch_size": eff_batch,
                        "oom_fallback": oom_fallback,
                    }
                )
                processed += len(items)
                cursor = end_cursor

        return processed
