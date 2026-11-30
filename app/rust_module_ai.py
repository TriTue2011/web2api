"""Cầu nối module AI tùy chọn: off mặc định, shadow giữ Python, new có đường lùi.

Không sở hữu catalog, tài khoản hay luồng; chỉ nhận dữ liệu thuần để trả bytes SSE.
Module Git cũ không cần cầu nối; module mới vẫn chạy trên lõi thiếu extension.
"""
from __future__ import annotations

import importlib.util
import logging
import os
from functools import lru_cache
from importlib.machinery import EXTENSION_SUFFIXES
from pathlib import Path

from app import module_ai_thuan as _python
from app.rust_kieu_chat import _cung_loi, _nguon_moi_nhat as _nguon_moi_nhat_crate, _so_cu as _so_cu_crate

log = logging.getLogger("web2api.rust_module_ai")
CO = "WEB2API_RUST_MODULE_AI_SSE"


def _nguon_moi_nhat():
    """mtime moi nhat cua cac file nguon Rust; None neu khong doc duoc."""
    return _nguon_moi_nhat_crate('module-ai-rs')


def _so_cu(path, now=None):
    """True neu file .so cu hon bat ky file nguon Rust nao, hoac mtime khong dang tin."""
    return _so_cu_crate(path, 'module-ai-rs', now=now)


@lru_cache(maxsize=1)
def _nap_rust():
    folder = Path(__file__).resolve().parents[1] / "rust/module-ai-rs/python/module_ai_thuan_rs"
    for suffix in EXTENSION_SUFFIXES:
        path = folder / ("_native" + suffix)
        try:
            if not path.is_file():
                continue
            if _so_cu(path):
                log.warning("rust_module_ai_so_cu")
                continue
            spec = importlib.util.spec_from_file_location("_web2api_module_ai._native", path)
            if spec is None or spec.loader is None:
                continue
            module = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(module)
            if all(callable(getattr(module, name, None)) for name in
                   ("dong_sse", "ma_hoa_sse", "chunk_sse")):
                return module
        except BaseException as exc:
            if isinstance(exc, (KeyboardInterrupt, SystemExit, GeneratorExit)):
                raise
            continue
    log.warning("rust_module_ai_khong_san_sang")
    return None


def _ket_qua(fn, args):
    try:
        return fn(*args), None
    except BaseException as exc:
        if isinstance(exc, (KeyboardInterrupt, SystemExit, GeneratorExit)):
            raise
        return None, exc


def _goi(name, args):
    mode = os.environ.get(CO, "off")
    original = getattr(_python, name)
    if mode not in ("new", "shadow"):
        return original(*args)
    native = _nap_rust()
    if native is None:
        return original(*args)
    if mode == "new":
        value, error = _ket_qua(getattr(native, name), args)
        if error is None and type(value) is bytes:
            return value
        log.warning("rust_module_ai_loi: dung_python")
        return original(*args)
    old, old_error = _ket_qua(original, args)
    new, new_error = _ket_qua(getattr(native, name), args)
    try:
        equal = (type(old) is type(new) and old == new if old_error is new_error is None
                 else _cung_loi(old_error, new_error))
    except Exception:
        equal = False
    if not equal:
        log.error("rust_module_ai_lech: giu_python")
    if old_error is not None:
        raise old_error
    return old


def dong_sse(du_lieu: str) -> bytes:
    return _goi("dong_sse", (du_lieu,))


def ma_hoa_sse(doi_tuong: dict) -> bytes:
    return _goi("ma_hoa_sse", (doi_tuong,))


def chunk_sse(model: str, ma_hoi: str, luc: int, delta: dict,
              ket_thuc: str | None = None) -> bytes:
    return _goi("chunk_sse", (model, ma_hoi, luc, delta, ket_thuc))
