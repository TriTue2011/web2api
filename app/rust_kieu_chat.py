"""Nạp đơn vị Rust thử nghiệm; không tải module khi cờ tắt.

Shadow chỉ ghi mã sự kiện cố định, không log đầu vào/thông báo lỗi của khách.
Bản gốc luôn quyết định kết quả shadow, kể cả khi Rust ném lỗi khác.
"""
from __future__ import annotations

import importlib.util
import logging
from functools import lru_cache
from importlib.machinery import EXTENSION_SUFFIXES
from pathlib import Path

log = logging.getLogger("web2api.rust_kieu_chat")


@lru_cache(maxsize=1)
def _nap_rust():
    thu_muc = Path(__file__).resolve().parents[1] / "rust/kieu-chat-rs/python/kieu_chat_rs"
    for hau_to in EXTENSION_SUFFIXES:
        tep = thu_muc / ("_native" + hau_to)
        if not tep.is_file():
            continue
        try:
            spec = importlib.util.spec_from_file_location("_web2api_kieu_chat._native", tep)
            if spec is None or spec.loader is None:
                continue
            module = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(module)
            return module.so_nguyen_chat
        except Exception:
            continue
    log.warning("rust_kieu_chat_khong_san_sang: dùng Python")
    return None


def _ket_qua(ham, gia_tri, ten, toi_thieu, toi_da):
    try:
        return ham(gia_tri, ten, toi_thieu=toi_thieu, toi_da=toi_da), None
    except BaseException as e:
        if isinstance(e, (KeyboardInterrupt, SystemExit, GeneratorExit)):
            raise
        return None, e


def _cung_loi(a, b):
    return (type(a) is type(b) and a.args == b.args
            and getattr(a, "ma", None) == getattr(b, "ma", None)
            and getattr(a, "than", None) == getattr(b, "than", None)
            and getattr(a, "headers", None) == getattr(b, "headers", None))


def goi(che_do, ban_goc, gia_tri, ten, toi_thieu, toi_da):
    native = _nap_rust()
    if native is None:
        return ban_goc(gia_tri, ten, toi_thieu=toi_thieu, toi_da=toi_da)
    if che_do == "new":
        return native(gia_tri, ten, toi_thieu=toi_thieu, toi_da=toi_da)
    cu, loi_cu = _ket_qua(ban_goc, gia_tri, ten, toi_thieu, toi_da)
    moi, loi_moi = _ket_qua(native, gia_tri, ten, toi_thieu, toi_da)
    try:
        khop = (_cung_loi(loi_cu, loi_moi) if loi_cu is not None and loi_moi is not None
            else loi_cu is loi_moi and type(cu) is type(moi) and bool(cu is moi or cu == moi))
    except Exception:
        khop = False
    if not khop:
        log.error("rust_kieu_chat_lech: giữ kết quả Python")
    if loi_cu is not None:
        raise loi_cu
    return cu
