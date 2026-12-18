"""Điều phối các phép thuần thiết bị theo cờ Rust mặc định tắt."""
from functools import lru_cache
from importlib.machinery import EXTENSION_SUFFIXES
import importlib.util
import logging
import os
from pathlib import Path

from app import thiet_bi_thuan
from app.rust_kieu_chat import _cung_gia_tri, _so_cu

log = logging.getLogger("web2api.rust_thiet_bi_thuan")
_CRATE = "thiet-bi-thuan-rs"
_HAM = ("ma_bo_loc", "ma_su_kien_hop_le", "dong_sse", "rui_ro_hop_le", "ly_do_qua_dai")


@lru_cache(maxsize=1)
def _nap_rust():
    thu_muc = Path(__file__).resolve().parents[1] / "rust" / _CRATE / "python/thiet_bi_thuan_rs"
    for hau_to in EXTENSION_SUFFIXES:
        tep = thu_muc / ("_native" + hau_to)
        try:
            if not tep.is_file() or _so_cu(tep, _CRATE):
                continue
            dac_ta = importlib.util.spec_from_file_location("_web2api_thiet_bi_thuan._native", tep)
            if dac_ta is None or dac_ta.loader is None:
                continue
            module = importlib.util.module_from_spec(dac_ta)
            dac_ta.loader.exec_module(module)
            if all(callable(getattr(module, ten, None)) for ten in _HAM):
                return module
        except BaseException as loi:
            if isinstance(loi, (KeyboardInterrupt, SystemExit, GeneratorExit)):
                raise
    log.warning("rust_thiet_bi_thuan_khong_san_sang")
    return None


def goi(ten, *args):
    """Chạy Rust khi có cờ và đầu vào đúng kiểu cầu nối PyO3."""
    python = getattr(thiet_bi_thuan, ten)
    che_do = os.environ.get("WEB2API_RUST_THIET_BI_THUAN", "off").strip().lower()
    if che_do not in ("new", "shadow") or not all(
        type(x) is str or (type(x) is list and all(type(ma) is str for ma in x))
        for x in args
    ):
        return python(*args)
    module = _nap_rust()
    if module is None:
        return python(*args)

    if che_do == "shadow":
        goc = python(*args)
    try:
        ket_qua = getattr(module, ten)(*args)
    except UnicodeError:
        # Một số chuỗi Python có surrogate lẻ, nằm ngoài miền str của Rust.
        pass
    except BaseException as loi:
        if isinstance(loi, (KeyboardInterrupt, SystemExit, GeneratorExit)):
            raise
        log.error("rust_thiet_bi_thuan_loi")
    else:
        if che_do == "new":
            return ket_qua
        if not _cung_gia_tri(goc, ket_qua):
            log.error("rust_thiet_bi_thuan_lech")
    if che_do == "shadow":
        return goc
    return python(*args)
