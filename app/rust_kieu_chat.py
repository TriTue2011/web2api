"""Nạp đơn vị Rust thử nghiệm; không tải module khi cờ tắt.

Shadow chỉ ghi mã sự kiện cố định, không log đầu vào/thông báo lỗi của khách.
Bản gốc luôn quyết định kết quả shadow, kể cả khi Rust ném lỗi khác.
"""
from __future__ import annotations

import importlib.util
import logging
import math
import time
from functools import lru_cache
from importlib.machinery import EXTENSION_SUFFIXES
from pathlib import Path

log = logging.getLogger("web2api.rust_kieu_chat")

# Dung sai cho dong ho lech / do phan giai timestamp: .so hoac nguon co mtime
# trong tuong lai vuot qua muc nay thi bang chung mtime khong dang tin.
_DUNG_SAI_TUONG_LAI = 5.0


def _nguon_moi_nhat(crate):
    """mtime moi nhat cua cac file nguon Rust trong crate; None neu khong doc duoc."""
    goc = Path(__file__).resolve().parents[1] / 'rust' / crate
    try:
        return max(p.stat().st_mtime for p in
                   [goc / 'Cargo.toml', goc / 'build.rs', *goc.glob('src/**/*.rs')])
    except OSError:
        return None


def _so_cu(path, crate, now=None):
    """True neu .so cu hon bat ky file nguon Rust nao, hoac mtime khong dang tin.

    Khong dang tin: nguon moi nhat hoac chinh .so co mtime trong tuong lai vuot
    qua dung sai (dong ho lech, touch -d tuong lai) — khi do khong the chung
    minh .so moi, an toan nhat la bo qua no va lui ve Python.

    M1 (sua1): kiem mtime .so RIENG, ca khi khong doc duoc nguon — thieu nguon
    khong duoc lam vo hieu guard mtime tuong lai cua .so. Chi khi thieu nguon
    VA .so binh thuong thi giu chinh sach cu (tin .so); stat .so that bai thi
    van giu guard nguon tuong lai.
    """
    if now is None:
        now = time.time()
    try:
        mtime_so = path.stat().st_mtime
    except OSError:
        mtime_so = None
    if mtime_so is not None and mtime_so > now + _DUNG_SAI_TUONG_LAI:
        return True
    nguon_moi = _nguon_moi_nhat(crate)
    if nguon_moi is None:
        return False
    if nguon_moi > now + _DUNG_SAI_TUONG_LAI:
        return True
    if mtime_so is None:
        return False
    return mtime_so < nguon_moi


@lru_cache(maxsize=1)
def _nap_rust():
    thu_muc = Path(__file__).resolve().parents[1] / "rust/kieu-chat-rs/python/kieu_chat_rs"
    for hau_to in EXTENSION_SUFFIXES:
        tep = thu_muc / ("_native" + hau_to)
        try:
            if not tep.is_file():
                continue
            if _so_cu(tep, 'kieu-chat-rs'):
                log.warning("rust_kieu_chat_so_cu")
                continue
            spec = importlib.util.spec_from_file_location("_web2api_kieu_chat._native", tep)
            if spec is None or spec.loader is None:
                continue
            module = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(module)
            if not callable(getattr(module, "so_nguyen_chat", None)):
                continue
            return module.so_nguyen_chat
        except BaseException as exc:
            if isinstance(exc, (KeyboardInterrupt, SystemExit, GeneratorExit)):
                raise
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
    return bool(type(a) is type(b) and a.args == b.args
            and getattr(a, "ma", None) == getattr(b, "ma", None)
            and getattr(a, "than", None) == getattr(b, "than", None)
            and getattr(a, "headers", None) == getattr(b, "headers", None))


def _cung_gia_tri(a, b):
    """So kiểu lồng nhau và thứ tự dict; caller giữ lỗi equality trong try."""
    if type(a) is not type(b):
        return False
    if isinstance(a, dict):
        return len(a) == len(b) and all(
            _cung_gia_tri(ka, kb) and _cung_gia_tri(va, vb)
            for (ka, va), (kb, vb) in zip(a.items(), b.items()))
    if isinstance(a, (list, tuple)):
        return len(a) == len(b) and all(_cung_gia_tri(x, y) for x, y in zip(a, b))
    if isinstance(a, (set, frozenset)):
        # Tap hop khong co thu tu: ghep tung phan tu theo _cung_gia_tri.
        # (== tho coi {1} == {True}; kieu phan tu phai giong nhau.)
        if len(a) != len(b):
            return False
        con_lai = list(b)
        for x in a:
            for i, y in enumerate(con_lai):
                if _cung_gia_tri(x, y):
                    del con_lai[i]
                    break
            else:
                return False
        return True
    if isinstance(a, float):
        # -0.0 == 0.0 theo == tho nhung la hai gia tri khac nhau (Rust phan biet -0).
        return bool(a == b and (a != 0 or math.copysign(1, a) == math.copysign(1, b)))
    return bool(a is b or a == b)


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
    except BaseException as exc:
        if isinstance(exc, (KeyboardInterrupt, SystemExit, GeneratorExit)):
            raise
        khop = False
    if not khop:
        log.error("rust_kieu_chat_lech: giữ kết quả Python")
    if loi_cu is not None:
        raise loi_cu
    return cu
