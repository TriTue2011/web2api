"""Cờ opt-in chuẩn hoá chat/SSE; shadow cô lập trạng thái và giữ kết quả Python."""
from functools import lru_cache
from importlib.machinery import EXTENSION_SUFFIXES
import importlib.util
import logging
import os
from pathlib import Path

from app import chuan_hoa_chat as legacy
from app.rust_kieu_chat import _cung_loi, _cung_gia_tri, _so_cu

log = logging.getLogger('web2api.rust_chuan_hoa_chat')
_CONTROL = (KeyboardInterrupt, SystemExit, GeneratorExit)


@lru_cache(maxsize=1)
def _nap_rust():
    folder = Path(__file__).resolve().parents[1] / 'rust/chuan-hoa-chat-rs/python/chuan_hoa_chat_rs'
    for suffix in EXTENSION_SUFFIXES:
        try:
            path = folder / ('_native' + suffix)
            if not path.is_file():
                continue
            if _so_cu(path, 'chuan-hoa-chat-rs'):
                log.warning('rust_chuan_hoa_chat_so_cu')
                continue
            spec = importlib.util.spec_from_file_location('_web2api_chuan_hoa_chat._native', path)
            if spec is None or spec.loader is None:
                continue
            module = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(module)
            if all(callable(getattr(module, name, None)) for name in
                   ('chuan_hoa_chat_thuong', 'chuan_hoa_khuc_stream', 'chuan_hoa_sse')):
                return module
        except BaseException as exc:
            if isinstance(exc, _CONTROL):
                raise
    log.warning('rust_chuan_hoa_chat_khong_san_sang: dùng Python')
    return None


def _capture(fn, *args):
    try:
        return fn(*args), None
    except BaseException as exc:
        if isinstance(exc, _CONTROL):
            raise
        return None, exc


def goi(name, body, state=None):
    mode = os.environ.get('WEB2API_RUST_CHUAN_HOA_CHAT', 'off').strip().lower()
    old = (legacy.chuan_hoa_chat_thuong if state is None else legacy._chuan_hoa_khuc_stream)
    args = (body,) if state is None else (body, state)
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
    before = None if state is None else set(state)
    result, error = _capture(old, *args)
    value, native_error = _capture(native, *((body,) if state is None else (body, before)))
    try:
        match = (_cung_loi(error, native_error) if error is not None and native_error is not None
                 else error is native_error and _cung_gia_tri(result, value))
        match = bool(match and (state is None or state == before))
    except BaseException as exc:
        if isinstance(exc, _CONTROL):
            raise
        match = False
    if not match:
        log.error('rust_chuan_hoa_chat_lech: giữ kết quả Python')
    if error is not None:
        raise error
    return result
