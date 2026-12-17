"""Cờ opt-in các hàm thuần chuyển tiếp; shadow luôn giữ kết quả Python."""
from functools import lru_cache
from importlib.machinery import EXTENSION_SUFFIXES
import importlib.util
import logging
import math
import os
from pathlib import Path

from app import chuyen_tiep_thuan as legacy
from app.rust_kieu_chat import _cung_gia_tri, _cung_loi, _so_cu

log = logging.getLogger("web2api.rust_chuyen_tiep_thuan")
_CONTROL = (KeyboardInterrupt, SystemExit, GeneratorExit)
_EXPORTS = (
    "ds_khoa",
    "lam_sach_content_type",
    "lam_sach_ten_tep",
    "phan_loai_loi_mac_dinh",
    "phan_loai",
    "cat_duong",
    "che_khoa",
    "nhan_khoa",
    "doc_retry_after_so",
)


@lru_cache(maxsize=1)
def _nap_rust():
    """Nạp `_native` của `chuyen-tiep-thuan-rs` nếu tồn tại, mới hơn nguồn và đủ hàm."""
    folder = Path(__file__).resolve().parents[1] / "rust/chuyen-tiep-thuan-rs/python/chuyen_tiep_thuan_rs"
    for suffix in EXTENSION_SUFFIXES:
        try:
            path = folder / ("_native" + suffix)
            if not path.is_file():
                continue
            if _so_cu(path, "chuyen-tiep-thuan-rs"):
                log.warning("rust_chuyen_tiep_thuan_so_cu")
                continue
            spec = importlib.util.spec_from_file_location("_web2api_chuyen_tiep_thuan._native", path)
            if spec is None or spec.loader is None:
                continue
            module = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(module)
            if all(callable(getattr(module, name, None)) for name in _EXPORTS):
                return module
        except BaseException as exc:
            if isinstance(exc, _CONTROL):
                raise
    log.warning("rust_chuyen_tiep_thuan_khong_san_sang: dùng Python")
    return None


def _capture(fn, *args):
    """Chạy `fn(*args)` và bắt mọi lỗi không phải tín hiệu điều khiển."""
    try:
        return fn(*args), None
    except BaseException as exc:
        if isinstance(exc, _CONTROL):
            raise
        return None, exc


def _cung_ket_qua(a, b):
    """So khớp kết quả trả về, coi hai giá trị float NaN là khớp nhau."""
    if type(a) is float and type(b) is float and math.isnan(a) and math.isnan(b):
        return True
    return _cung_gia_tri(a, b)


def goi(name, *args):
    """Điều phối theo `WEB2API_RUST_CHUYEN_TIEP_THUAN` (`off`/`new`/`shadow`)."""
    mode = os.environ.get("WEB2API_RUST_CHUYEN_TIEP_THUAN", "off").strip().lower()
    old = getattr(legacy, name)
    if mode not in ("new", "shadow"):
        return old(*args)
    module = _nap_rust()
    if module is None:
        return old(*args)
    if mode == "new":
        return getattr(module, name)(*args)
    try:
        native = getattr(module, name)
    except AttributeError:
        return old(*args)
    result, error = _capture(old, *args)
    value, native_error = _capture(native, *args)
    try:
        match = (_cung_loi(error, native_error) if error is not None and native_error is not None
                 else error is native_error and _cung_ket_qua(result, value))
    except BaseException as exc:
        if isinstance(exc, _CONTROL):
            raise
        match = False
    if not match:
        log.error("rust_chuyen_tiep_thuan_lech: giữ kết quả Python")
    if error is not None:
        raise error
    return result
