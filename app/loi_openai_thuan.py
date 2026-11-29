"""Bốn hàm lỗi thuần; không phụ thuộc FastAPI. Python là chuẩn đối chiếu."""
from __future__ import annotations

import re

#: Loại lỗi OpenAI theo mã HTTP; mã ≥500 không có trong bảng → api_error.
LOAI_THEO_MA = {
    400: "invalid_request_error",
    401: "authentication_error",
    403: "permission_error",
    404: "not_found_error",
    409: "invalid_request_error",
    413: "invalid_request_error",
    422: "invalid_request_error",
    429: "rate_limit_error",
}

#: Trần ký tự cho toàn bộ thông báo lỗi trả về khách. Đủ lớn để mọi thông báo lõi hiện có
#: không bị cắt, đủ nhỏ để không phản chiếu chuỗi khách điều khiển hàng nghìn ký tự.
TRAN_THONG_DIEP = 400
#: Trần cho một token liền mạch (không khoảng trắng) tránh phản chiếu chuỗi ID/đường dẫn độc hại.
TRAN_TOKEN = 120

#: Mã thoát ANSI terminal (\x1b[...m)
_ANSI_ESCAPE = re.compile(r"\x1b\[[0-9;]*[a-zA-Z]")
#: Ký tự xuống dòng, về đầu dòng, tab
_DIEU_KHIEN_KHOANG_TRANG = re.compile(r"[\r\n\t]+")
#: Khoảng trắng lặp (2+ dấu cách liên tiếp) — thu gọn thành một.
_KHOANG_TRANG_LAP = re.compile(r"  +")
#: Token liền mạch không có khoảng trắng dài quá trần TRAN_TOKEN (120 ký tự)
_TOKEN_DAI = re.compile(r"\S{121,}")


def _lam_sach_thong_diep_python(thong_diep: str | None, tran: int = TRAN_THONG_DIEP) -> str:
    """Làm sạch thông báo lỗi trước khi trả về khách hoặc ghi nhật ký:
    - Bỏ mã màu/thoát ANSI, ký tự điều khiển (\\r, \\n, \\t, null byte...).
    - Thu gọn khoảng trắng lặp.
    - Cắt các token liền mạch không khoảng trắng dài quá TRAN_TOKEN (120 ký tự).
    - Cắt toàn bộ thông báo ở trần `tran` (mặc định 400 ký tự).

    Chuỗi hợp lệ ngắn không đổi một ký tự; chuỗi rỗng hoặc None trả về chuỗi rỗng."""
    if not thong_diep:
        return ""
    # 1. Bỏ mã màu ANSI
    sach = _ANSI_ESCAPE.sub("", str(thong_diep))
    # 2. Đổi ký tự xuống dòng, tab thành dấu cách để không dính chữ
    sach = _DIEU_KHIEN_KHOANG_TRANG.sub(" ", sach)
    # 3. Loại bỏ mọi ký tự không in được khác (null byte, backspace, chuông...)
    sach = "".join(k for k in sach if k.isprintable())
    # 4. Thu gọn khoảng trắng lặp và cắt khoảng trắng đầu/cuối
    sach = _KHOANG_TRANG_LAP.sub(" ", sach).strip()
    # 5. Cắt token liền mạch dài > TRAN_TOKEN (chống phản chiếu chuỗi dài khách gửi)
    sach = _TOKEN_DAI.sub(lambda m: m.group()[:TRAN_TOKEN] + "…", sach)
    # 6. Cắt trần toàn bộ thông báo
    if len(sach) > tran:
        sach = sach[:tran] + "…"
    return sach


def _nhac_lai_python(chuoi: str | None, tran: int = TRAN_TOKEN) -> str:
    """Chuỗi khách điều khiển (đường dẫn, id, tên model...) để nêu lại trong thông báo lỗi hoặc log:
    bỏ ký tự điều khiển, cắt trần (mặc định TRAN_TOKEN = 120 ký tự)."""
    return _lam_sach_thong_diep_python(chuoi, tran=tran)


def _loai_theo_ma_python(ma: int) -> str:
    return LOAI_THEO_MA.get(ma, "api_error" if ma >= 500 else "invalid_request_error")


def _than_loi_python(ma: int, thong_diep: str, loai: str | None = None, code=None) -> dict:
    return {"error": {"message": _lam_sach_thong_diep_python(thong_diep), "type": loai or _loai_theo_ma_python(ma), "code": code if code is not None else ma}}



def _goi(ten, ban_goc, *args, **kwargs):
    import os
    che_do = os.environ.get("WEB2API_RUST_LOI_OPENAI", "off")
    if che_do in {"shadow", "new"}:
        from app.rust_loi_openai import goi
        return goi(che_do, ten, ban_goc, *args, **kwargs)
    return ban_goc(*args, **kwargs)


def lam_sach_thong_diep(thong_diep: str | None, tran: int = TRAN_THONG_DIEP) -> str:
    return _goi("lam_sach_thong_diep", _lam_sach_thong_diep_python, thong_diep, tran)


def nhac_lai(chuoi: str | None, tran: int = TRAN_TOKEN) -> str:
    return _goi("nhac_lai", _nhac_lai_python, chuoi, tran)


def loai_theo_ma(ma: int) -> str:
    return _goi("loai_theo_ma", _loai_theo_ma_python, ma)


def than_loi(ma: int, thong_diep: str, loai: str | None = None, code=None) -> dict:
    return _goi("than_loi", _than_loi_python, ma, thong_diep, loai, code)
