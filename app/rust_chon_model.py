"""Cờ opt-in chọn model và kiểm tra khả năng; shadow luôn giữ kết quả Python."""
from functools import lru_cache
from importlib.machinery import EXTENSION_SUFFIXES
import importlib.util
import logging
import os
from pathlib import Path

from app import chon_model as legacy
from app.rust_kieu_chat import _cung_loi, _cung_gia_tri, _so_cu

log = logging.getLogger('web2api.rust_chon_model')
_CONTROL = (KeyboardInterrupt, SystemExit, GeneratorExit)


@lru_cache(maxsize=1)
def _nap_rust():
    """Nạp `_native` của `chon-model-rs` nếu tồn tại, mới hơn nguồn và đủ hàm."""
    folder = Path(__file__).resolve().parents[1] / 'rust/chon-model-rs/python/chon_model_rs'
    for suffix in EXTENSION_SUFFIXES:
        try:
            path = folder / ('_native' + suffix)
            if not path.is_file():
                continue
            if _so_cu(path, 'chon-model-rs'):
                log.warning('rust_chon_model_so_cu')
                continue
            spec = importlib.util.spec_from_file_location('_web2api_chon_model._native', path)
            if spec is None or spec.loader is None:
                continue
            module = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(module)
            if all(callable(getattr(module, name, None)) for name in
                   ('chon_module_cho_model', 'chon_theo_model', 'kiem_kha_nang')):
                return module
        except BaseException as exc:
            if isinstance(exc, _CONTROL):
                raise
    log.warning('rust_chon_model_khong_san_sang: dùng Python')
    return None


def _capture(fn, *args):
    """Chạy `fn(*args)` và bắt mọi lỗi không phải tín hiệu điều khiển."""
    try:
        return fn(*args), None
    except BaseException as exc:
        if isinstance(exc, _CONTROL):
            raise
        return None, exc


def goi(name, *args):
    """Điều phối theo `WEB2API_RUST_CHON_MODEL` (`off`/`new`/`shadow`)."""
    mode = os.environ.get('WEB2API_RUST_CHON_MODEL', 'off').strip().lower()
    old = getattr(legacy, name)
    if mode not in ('new', 'shadow'):
        return old(*args)
    module = _nap_rust()
    if module is None:
        return old(*args)
    if mode == 'new':
        return getattr(module, name)(*args)
    try:
        native = getattr(module, name)
    except AttributeError:
        return old(*args)
    result, error = _capture(old, *args)
    value, native_error = _capture(native, *args)
    try:
        match = (_cung_loi(error, native_error) if error is not None and native_error is not None
                 else error is native_error and _cung_gia_tri(result, value))
    except BaseException as exc:
        if isinstance(exc, _CONTROL):
            raise
        match = False
    if not match:
        log.error('rust_chon_model_lech: giữ kết quả Python')
    if error is not None:
        raise error
    return result
