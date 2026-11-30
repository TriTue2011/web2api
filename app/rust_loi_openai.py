"""Nạp thử nghiệm; shadow luôn giữ kết quả gốc, chỉ log mã cố định."""
from __future__ import annotations

import importlib.util
import logging
import unicodedata
from functools import lru_cache
from importlib.machinery import EXTENSION_SUFFIXES
from pathlib import Path

from app.rust_kieu_chat import _cung_loi, _cung_gia_tri, _so_cu

log = logging.getLogger('web2api.rust_loi_openai')


@lru_cache(maxsize=1)
def _nap_rust():
    folder = Path(__file__).resolve().parents[1] / 'rust/loi-openai-rs/python/loi_openai_thuan_rs'
    for suffix in EXTENSION_SUFFIXES:
        path = folder / ('_native' + suffix)
        try:
            if not path.is_file():
                continue
            if _so_cu(path, 'loi-openai-rs'):
                log.warning('rust_loi_openai_so_cu')
                continue
            spec = importlib.util.spec_from_file_location('_web2api_loi_openai._native', path)
            if spec is None or spec.loader is None:
                continue
            module = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(module)
            if module.UNICODE_VERSION != unicodedata.unidata_version:
                continue
            for name in ('lam_sach_thong_diep', 'nhac_lai', 'loai_theo_ma', 'than_loi'):
                if not callable(getattr(module, name)):
                    raise TypeError('invalid native API')
            return module
        except BaseException as exc:
            if isinstance(exc, (KeyboardInterrupt, SystemExit, GeneratorExit)):
                raise
            continue
    log.warning('rust_loi_openai_khong_san_sang: dùng Python')
    return None


def goi(mode, name, old, *args, **kwargs):
    module = _nap_rust()
    if module is None:
        return old(*args, **kwargs)
    if mode == 'new':
        return getattr(module, name)(*args, **kwargs)
    try:
        native = getattr(module, name)
    except AttributeError:
        return old(*args, **kwargs)
    try:
        result, error = old(*args, **kwargs), None
    except Exception as exc:
        result, error = None, exc
    try:
        value, native_error = native(*args, **kwargs), None
    except BaseException as exc:
        if isinstance(exc, (KeyboardInterrupt, SystemExit, GeneratorExit)):
            raise
        value, native_error = None, exc
    try:
        match = (_cung_loi(error, native_error) if error is not None and native_error is not None
                 else error is native_error and _cung_gia_tri(result, value))
    except BaseException as exc:
        if isinstance(exc, (KeyboardInterrupt, SystemExit, GeneratorExit)):
            raise
        match = False
    if not match:
        log.error('rust_loi_openai_lech: giữ kết quả Python')
    if error is not None:
        raise error
    return result
