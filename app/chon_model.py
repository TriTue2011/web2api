"""Chọn model/combo và kiểm tra khả năng trên snapshot thuần; không I/O hay FastAPI."""
import re

_ID_HOP_LE = re.compile(r"^[a-z0-9][a-z0-9_-]{1,40}\Z")


def _muc_catalog(snapshot: dict) -> list:
    items = snapshot.get("catalog")
    return items if isinstance(items, list) else []


def _muc_tu_xa(snapshot: dict) -> list:
    items = snapshot.get("tu_xa")
    return items if isinstance(items, list) else []


def _dang_chay(snapshot: dict) -> list[str]:
    items = snapshot.get("dang_chay")
    if not isinstance(items, list):
        return []
    return [x for x in items if isinstance(x, str)]


def _tim_theo_tien_to(snapshot: dict, tien_to: str) -> str | None:
    for muc in _muc_catalog(snapshot):
        if isinstance(muc, dict):
            tt = muc.get("tien_to")
            id_ = muc.get("id")
            if isinstance(tt, str) and tt == tien_to and isinstance(id_, str):
                return id_
    for muc in _muc_tu_xa(snapshot):
        if isinstance(muc, dict):
            tt = muc.get("tien_to")
            id_ = muc.get("id")
            if isinstance(tt, str) and tt == tien_to and isinstance(id_, str):
                return id_
    return None


def _tien_to_cua(snapshot: dict, id_: str) -> str | None:
    for muc in _muc_catalog(snapshot):
        if isinstance(muc, dict) and muc.get("id") == id_:
            tt = muc.get("tien_to")
            return tt if isinstance(tt, str) else None
    for muc in _muc_tu_xa(snapshot):
        if isinstance(muc, dict) and muc.get("id") == id_:
            tt = muc.get("tien_to")
            return tt if isinstance(tt, str) else None
    return None


def _ten_catalog(snapshot: dict, id_: str) -> str:
    for muc in _muc_catalog(snapshot):
        if isinstance(muc, dict) and muc.get("id") == id_:
            ten = muc.get("ten")
            return ten if isinstance(ten, str) else id_
    return id_


def chon_module_cho_model(snapshot: dict, model: str, model_tat: list | None = None) -> dict:
    """Chọn `(id, tien_to)` từ snapshot `SoModule` cho `model` dạng `<tiền tố>/<tên>`."""
    if not isinstance(snapshot, dict):
        raise TypeError("snapshot phải là dict")
    if not isinstance(model, str):
        raise TypeError("model phải là chuỗi")
    tien_to, co_gach, _ = model.partition("/")
    id_ = _tim_theo_tien_to(snapshot, tien_to) if co_gach else None
    if id_ is None:
        cai = ", ".join(sorted(f"{_tien_to_cua(snapshot, i)}/" for i in _dang_chay(snapshot)))
        if not cai:
            cai = "(chưa có module nào đã liên kết)"
        return {
            "ok": False,
            "ma": 404,
            "code": "model_not_found",
            "thong_diep": (
                f"Model {model!r} không thuộc module nào. Model phải có dạng <tiền tố>/<tên>; "
                f"tiền tố đang dùng được: {cai}. Xem GET /v1/models."
            ),
        }
    if id_ not in _dang_chay(snapshot):
        ten = _ten_catalog(snapshot, id_)
        return {
            "ok": False,
            "ma": 404,
            "code": "module_not_configured",
            "thong_diep": (
                f"Module {id_!r} (tiền tố {tien_to}/) đã cài nhưng chưa có khoá/cấu hình — mở "
                f"Hệ thống → tab Module → ô «{ten}» trên trang web2api để "
                f"thêm khoá (hoặc POST /api/modules/{id_}/cai)"
            ),
        }
    if isinstance(model_tat, list) and any(isinstance(x, str) and x == model for x in model_tat):
        return {
            "ok": False,
            "ma": 404,
            "code": "model_not_found",
            "thong_diep": f"Model {model!r} đã tắt trong Hệ thống → AI (xem GET /v1/models).",
        }
    return {
        "ok": True,
        "id": id_,
        "tien_to": _tien_to_cua(snapshot, id_),
    }


def chon_theo_model(
    snapshot: dict,
    model,
    combo_ton_tai: bool | None = None,
    model_tat: list | None = None,
) -> dict:
    """Phân giải `model` của request theo thứ tự: thiếu/rỗng → module tiền tố trùng → combo → module."""
    if not isinstance(snapshot, dict):
        raise TypeError("snapshot phải là dict")
    la_chuoi = isinstance(model, str)
    if not la_chuoi or not model:
        return {
            "loai": "loi",
            "ghi_model_khach": la_chuoi,
            "ma": 400,
            "code": "missing_model",
            "thong_diep": "Thiếu trường «model» (dạng <tiền tố>/<tên>; danh sách ở GET /v1/models)",
        }
    tien_to, co_gach, ten = model.partition("/")
    la_ung_vien_combo = not (
        co_gach and (tien_to != "combo" or _tim_theo_tien_to(snapshot, tien_to) is not None)
    )
    if la_ung_vien_combo:
        ten_cb = ten if co_gach else model
        if _ID_HOP_LE.fullmatch(ten_cb):
            if combo_ton_tai is None:
                return {
                    "loai": "can_combo",
                    "ten": ten_cb,
                    "bat_buoc": bool(co_gach),
                    "ghi_model_khach": True,
                }
            if combo_ton_tai:
                return {
                    "loai": "combo",
                    "id": f"combo/{ten_cb}",
                    "ten": ten_cb,
                    "ghi_model_khach": True,
                }
            if co_gach:
                return {
                    "loai": "loi",
                    "ghi_model_khach": True,
                    "ma": 404,
                    "code": "model_not_found",
                    "thong_diep": f"Không có combo {ten_cb!r} (xem GET /v1/models).",
                }
    kq = chon_module_cho_model(snapshot, model, model_tat)
    if not kq["ok"]:
        return {
            "loai": "loi",
            "ghi_model_khach": True,
            "ma": kq["ma"],
            "code": kq["code"],
            "thong_diep": kq["thong_diep"],
        }
    return {
        "loai": "module",
        "id": kq["id"],
        "tien_to": kq["tien_to"],
        "ghi_model_khach": True,
    }


def kiem_kha_nang(phuong_thuc_co: list, id_: str, viec: str, can: list) -> dict:
    """Kiểm tra danh sách phương thức khả dụng có đủ mọi phương thức trong `can` không."""
    if not isinstance(phuong_thuc_co, list):
        raise TypeError("phuong_thuc_co phải là list")
    if not isinstance(id_, str):
        raise TypeError("id_ phải là chuỗi")
    if not isinstance(viec, str):
        raise TypeError("viec phải là chuỗi")
    if not isinstance(can, list):
        raise TypeError("can phải là list")
    for t in can:
        if not isinstance(t, str):
            raise TypeError("tên phương thức phải là chuỗi")
    co_set = {x for x in phuong_thuc_co if isinstance(x, str)}
    if not all(t in co_set for t in can):
        return {
            "ok": False,
            "ma": 501,
            "code": "capability_not_supported",
            "thong_diep": f"Module {id_!r} không hỗ trợ {viec} (không có phương thức {', '.join(can)}).",
        }
    return {"ok": True}
