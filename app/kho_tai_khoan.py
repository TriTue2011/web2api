"""Kho tài khoản đã lưu (NV144): email + nhãn + MẬT KHẨU + TOTP SECRET.

Người dùng thêm tài khoản theo ô trên giao diện; kho lưu bí mật để sau này
đăng nhập lại mà không cần gõ lại. Tệp kho nằm ở
``<WEB2API_DATA>/bi_mat/_tai_khoan_da_luu.json``, ghi qua ``app.kho``
(quyền 0600, tự động mã hoá khi nghỉ nếu đã đặt ``WEB2API_KHOA_CHINH``).

Lõi dùng chữ trung lập «tài khoản»/«nhà cung cấp», không tên nhà cung cấp nào.

Quy ước bảo mật:
- Bí mật chỉ rời kho qua :func:`lay_bi_mat_dang_nhap` dưới dạng ``BiMatTam``/
  ``BiMatTotp`` (bộ nhớ, xoá sau dùng); KHÔNG BAO GIỜ qua API liệt kê.
- Kho hỏng (không phải JSON / không đúng lược đồ) → ném ``LoiKhoTaiKhoan``
  (mã ``kho_hong``): người gọi phải ĐÓNG CỬA, không lưu một phần.
"""

from __future__ import annotations

import contextlib
import fcntl
import hashlib
import hmac
import html
import inspect
import logging
import os
import re
import threading
import time
import urllib.parse

from app import ham_khoa, kho
from app.tai_khoan_hang_loat import (
    _MAU_EMAIL,
    BiMatTam,
    BiMatTotp,
    DongDaTach,
    kiem_tra_va_tao_otp,
)

log = logging.getLogger("web2api.kho_tai_khoan")

#: Tên tệp trong ``bi_mat/`` (hợp lệ với ``ten_bi_mat_hop_le``).
TEN_KHO = "_tai_khoan_da_luu"
#: Tệp công tắc «tự đăng nhập lại» (không chứa bí mật).
TEN_CONG_TAC = "_tu_dang_nhap_lai"
#: Tệp trạng thái thử lại (số lần hỏng liên tiếp, lần thử cuối).
TEN_TRANG_THAI = "_tai_khoan_da_luu_trang_thai"
#: Tệp sổ phụ KẾT QUẢ ĐĂNG NHẬP (NV283): cùng cơ chế sổ phụ như
#: ``TEN_TRANG_THAI`` (kho bí mật, quyền 0600, không chứa bí mật — chỉ
#: ket_qua/ma_loi/luc/co_phien/phien_het_han, khoá theo id tài khoản).
TEN_KET_QUA_DANG_NHAP = "_tai_khoan_da_luu_ket_qua_dang_nhap"

#: Trạng thái «tạm dừng» (NV197b): tài khoản còn lưu trong kho nhưng bị lõi
#: BỎ QUA khi chọn/đăng nhập (lấy ý từ c2a `account_service.update_account`
#: {"status": "disabled"}). Không tự bật lại theo giờ.
TRANG_THAI_TAM_DUNG = "tam_dung"

#: Trạng thái TỪNG ĐƯỜNG DÙNG của một tài khoản (NV232) — danh sách ĐÓNG.
#: Một tài khoản có nhiều đường (đích dùng trong ``dung_cho``), mỗi đường một
#: trạng thái riêng: «san_sang» dùng được ngay; «het_han_muc» bỏ qua tới
#: ``moc_hoi_lai`` (epoch) rồi tự hồi; «can_xac_minh_dien_thoai» và
#: «can_dang_nhap_lai» cần người xử lý, không tự thử lại; «chua_lien_ket»
#: đường chưa gắn thông tin đăng nhập riêng. Bảng hành vi/hiển thị của các
#: trạng thái này nằm ở ``app/duong_dung.py`` (bảng khai báo).
TRANG_THAI_DUONG_HOP_LE = (
    "san_sang",
    "het_han_muc",
    "can_xac_minh_dien_thoai",
    "can_dang_nhap_lai",
    "chua_lien_ket",
)

DOI_DAI_EMAIL = 254
DOI_DAI_MAT_KHAU = 256
DOI_DAI_TOTP = 256
DOI_DAI_NHAN = 120
DOI_DAI_MODULE_ID = 64
DOI_DAI_NHOM = 64
DOI_DAI_BAC_GOI = 64
DOI_DAI_LOAI_TK = 64
DOI_DAI_DICH_DUNG = 64

# ── Phân loại AI theo thiết kế chủ máy 21/10/2026 (NV218) ────────────────────
# «Tài khoản» lưu theo NHÓM; mỗi nhóm có các LOẠI; một số (nhóm, loại) có
# ĐÍCH DÙNG. Tất cả là BẢNG KHAI BÁO (dữ liệu), kiểm hợp lệ tra bảng — không
# rải if theo tên cụ thể.
#
# NV256 (cổng kiến trúc): tên cụ thể KHÔNG còn chép cứng trong mã lõi —
# nguồn duy nhất là tệp dữ liệu ``du_lieu/phan_loai_ai.json`` ở gốc repo
# (đọc lúc import) + trường ``nhom`` trong ``manifest.json`` của từng module
# (hợp nhất lúc import: module khai nhóm mới thì nhóm đó tự thành nhóm hợp
# lệ mà không phải sửa mã lõi; bảng trong tệp dữ liệu vẫn là gốc cho
# loại/đích dùng/tên hiển thị/thứ tự ưu tiên).

def _tai_bang_phan_loai_ai() -> dict:
    """Đọc bảng phân loại AI từ tệp dữ liệu + hợp nhất ``nhom`` của module."""
    import json
    from pathlib import Path

    goc = Path(__file__).resolve().parent.parent
    try:
        bang = json.loads((goc / "du_lieu" / "phan_loai_ai.json").read_text(encoding="utf-8"))
    except (OSError, ValueError) as e:
        raise RuntimeError(f"không đọc được bảng phân loại AI: {e}") from e
    try:
        thu_muc_module = goc / "modules"
        if thu_muc_module.is_dir():
            for man in sorted(thu_muc_module.glob("*/manifest.json")):
                try:
                    nhom = json.loads(man.read_text(encoding="utf-8")).get("nhom") or {}
                except (OSError, ValueError):
                    continue
                nid = nhom.get("id")
                if isinstance(nid, str) and nid and nid not in bang["nhom"]:
                    bang["nhom"].append(nid)
                    nten = nhom.get("ten")
                    bang["ten_nhom"][nid] = nten if isinstance(nten, str) and nten else nid
    except OSError:
        pass
    return bang


_BANG_PHAN_LOAI_AI = _tai_bang_phan_loai_ai()

#: Nhóm tài khoản AI — đọc từ dữ liệu (giữ đúng thứ tự trong tệp).
NHOM_AI = tuple(_BANG_PHAN_LOAI_AI["nhom"])

#: Loại tài khoản theo nhóm AI.
LOAI_TAI_KHOAN_THEO_NHOM = {
    nhom: tuple(_BANG_PHAN_LOAI_AI["loai_theo_nhom"].get(nhom, ()))
    for nhom in NHOM_AI
}

#: Đích dùng theo (nhóm, loại); (nhóm, loại) chưa khai báo thì không có
#: đích dùng (chỉ nhận "").
DICH_DUNG_THEO_NHOM_LOAI = {
    (nhom, loai): tuple(ds)
    for nhom, theo_loai in _BANG_PHAN_LOAI_AI["dich_dung"].items()
    for loai, ds in theo_loai.items()
}

#: Bí danh nhóm CŨ → nhóm AI hiện hành (NV224) — BẢNG KHAI BÁO. Bản ghi cũ
#: mang nhóm cũ vẫn đọc được: nhãn hiệu lực đổi êm sang nhóm hiện hành ở
#: lớp đọc (``ban_cong_khai``), dữ liệu gốc trong kho không bị viết lại/mất.
NHOM_CU_SANG_NHOM_AI = dict(_BANG_PHAN_LOAI_AI["nhom_cu_sang_nhom_ai"])

#: Thứ tự ưu tiên ĐÍCH DÙNG khi chọn «đang dùng #1» (NV224) — BẢNG KHAI BÁO:
#: trong một nhóm, tài khoản đích đứng trước trong bảng được ưu tiên.
#: Đích không có trong bảng (kể cả "") xếp sau cùng, giữ thứ tự liệt kê.
THU_TU_UU_TIEN_DICH_DUNG = tuple(_BANG_PHAN_LOAI_AI["thu_tu_uu_tien_dich_dung"])


def nhom_hieu_luc(nhom: str) -> str:
    """Nhóm hiệu lực của một bản ghi: bí danh cũ → nhóm hiện hành (NV224)."""
    return NHOM_CU_SANG_NHOM_AI.get(nhom, nhom)


def _thu_tu_dich_dung(dich_dung) -> int:
    """Vị trí ưu tiên của một đích dùng trong bảng khai báo (NV224)."""
    try:
        return THU_TU_UU_TIEN_DICH_DUNG.index(dich_dung)
    except ValueError:
        return len(THU_TU_UU_TIEN_DICH_DUNG)
#: Tên HIỂN THỊ của nhóm/loại/đích dùng (NV225) — dữ liệu trình bày đi kèm
#: bảng phân loại, để giao diện lõi chỉ việc dùng, không chép tên cụ thể
#: vào mã trang (luật độc lập mã lõi).
TEN_NHOM_AI = dict(_BANG_PHAN_LOAI_AI["ten_nhom"])
TEN_LOAI_TAI_KHOAN = dict(_BANG_PHAN_LOAI_AI["ten_loai"])
TEN_DICH_DUNG = dict(_BANG_PHAN_LOAI_AI["ten_dich_dung"])

#: Giá trị hiển thị khi chưa biết bậc gói (NV197c) — KHÔNG đoán từ dữ liệu khác.
BAC_GOI_KHONG_BIET = "khong_biet"

_MAU_KY_TU_CAM = re.compile(r"[\x00-\x08\x0b\x0c\x0e-\x1f\x7f]")
_TIEN_TO_ID = "tk-"


class LoiKhoTaiKhoan(ValueError):
    """Lỗi kho tài khoản. ``ma`` là mã lỗi rút gọn cho API (không lộ giá trị)."""

    def __init__(self, ma: str):
        super().__init__(ma)
        self.ma = ma


def _kiem_ky_tu(gia_tri: str, ten_truong: str) -> str:
    """Từ chối ký tự điều khiển / surrogate → ``LoiKhoTaiKhoan("invalid_value")``."""
    if _MAU_KY_TU_CAM.search(gia_tri):
        raise LoiKhoTaiKhoan("invalid_value")
    try:
        gia_tri.encode("utf-8")
    except (UnicodeEncodeError, UnicodeError):
        raise LoiKhoTaiKhoan("invalid_value")
    for ch in gia_tri:
        if 0xD800 <= ord(ch) <= 0xDFFF:
            raise LoiKhoTaiKhoan("invalid_value")
    return gia_tri


def chuan_hoa_email(email) -> str:
    """Chuẩn hoá + kiểm email theo khuôn hẹp của ``tai_khoan_hang_loat``."""
    if isinstance(email, bool) or not isinstance(email, str):
        raise LoiKhoTaiKhoan("invalid_value")
    e = email.strip().casefold()
    _kiem_ky_tu(email, "email")
    if not e or len(e) > DOI_DAI_EMAIL or not _MAU_EMAIL.fullmatch(e):
        raise LoiKhoTaiKhoan("invalid_email")
    return e


def kiem_mat_khau(mat_khau) -> str:
    """Kiểm mật khẩu: chuỗi, không rỗng, có trần độ dài."""
    if isinstance(mat_khau, bool) or not isinstance(mat_khau, str):
        raise LoiKhoTaiKhoan("invalid_value")
    _kiem_ky_tu(mat_khau, "mat_khau")
    if not mat_khau or len(mat_khau) > DOI_DAI_MAT_KHAU:
        raise LoiKhoTaiKhoan("invalid_value")
    return mat_khau


def kiem_totp_secret(totp_secret) -> str | None:
    """Kiểm TOTP secret: None/"" → None (không tích); phải là KHOÁ Base32.

    Mã 6–8 chữ số dùng một lần bị TỪ CHỐI (lưu lại vô nghĩa); chỉ nhận khoá
    Base32 qua ``kiem_tra_va_tao_otp`` rồi ép kiểu ``BiMatTotp``.
    """
    if totp_secret is None:
        return None
    if isinstance(totp_secret, bool) or not isinstance(totp_secret, str):
        raise LoiKhoTaiKhoan("invalid_value")
    _kiem_ky_tu(totp_secret, "totp_secret")
    s = totp_secret.strip()
    if not s:
        return None
    if len(s) > DOI_DAI_TOTP:
        raise LoiKhoTaiKhoan("invalid_value")
    try:
        bm = kiem_tra_va_tao_otp(s)
    except ValueError:
        raise LoiKhoTaiKhoan("invalid_value") from None
    if bm is None:
        return None
    if not isinstance(bm, BiMatTotp):
        # Mã số dùng một lần (BiMatTam) — không lưu.
        bm.xoa()
        raise LoiKhoTaiKhoan("invalid_value")
    # Lấy KHOÁ Base32 đã chuẩn hoá (BiMatTotp.lay() tính mã 6 số thời điểm đó —
    # không phải khoá; đọc _buf mới là khoá mà kiem_tra_va_tao_otp đã kiểm).
    try:
        khoa = bytes(bm._buf).decode("ascii")
    finally:
        bm.xoa()
    return khoa


def kiem_nhan(nhan) -> str:
    """Kiểm nhãn: chuỗi ngắn, không bắt buộc."""
    if nhan is None:
        return ""
    if isinstance(nhan, bool) or not isinstance(nhan, str):
        raise LoiKhoTaiKhoan("invalid_value")
    _kiem_ky_tu(nhan, "nhan")
    n = nhan.strip()
    if len(n) > DOI_DAI_NHAN:
        raise LoiKhoTaiKhoan("invalid_value")
    return n


def kiem_trang_thai(trang_thai) -> str:
    """Kiểm trạng thái tài khoản (NV197b): "" (đang dùng) hoặc "tam_dung".

    None → "" (mặc định bật). Giá trị liệt kê đóng — không dò chuỗi tự do.
    """
    if trang_thai is None:
        return ""
    if isinstance(trang_thai, bool) or not isinstance(trang_thai, str):
        raise LoiKhoTaiKhoan("invalid_value")
    t = trang_thai.strip()
    if t not in ("", TRANG_THAI_TAM_DUNG):
        raise LoiKhoTaiKhoan("invalid_value")
    return t


def kiem_module_id(module_id) -> str:
    """Kiểm id module sở hữu tài khoản (NV197c): "" = chưa gắn module nào.

    None → "". Không liệt kê đóng — module nào đã cài cũng nhận (tầng route
    kiểm module đã cài trước khi truyền vào).
    """
    if module_id is None:
        return ""
    if isinstance(module_id, bool) or not isinstance(module_id, str):
        raise LoiKhoTaiKhoan("invalid_value")
    _kiem_ky_tu(module_id, "module_id")
    m = module_id.strip()
    if len(m) > DOI_DAI_MODULE_ID:
        raise LoiKhoTaiKhoan("invalid_value")
    return m


def kiem_nhom(nhom) -> str:
    """Kiểm nhóm tài khoản (NV197c): "" = chưa có nhóm.

    None → "". Không liệt kê đóng theo từ khoá — nhóm suy từ
    ``manifest.nhom.id`` của module sở hữu ở tầng route, kho chỉ lưu.
    """
    if nhom is None:
        return ""
    if isinstance(nhom, bool) or not isinstance(nhom, str):
        raise LoiKhoTaiKhoan("invalid_value")
    _kiem_ky_tu(nhom, "nhom")
    n = nhom.strip()
    if len(n) > DOI_DAI_NHOM:
        raise LoiKhoTaiKhoan("invalid_value")
    return n


def kiem_bac_goi(bac_goi) -> str:
    """Kiểm bậc gói (NV197c): "" = chưa biết (hiển thị ``khong_biet``).

    None → "". Chỉ nhận giá trị đã biết (người dùng nhập tay hoặc nguồn tin
    cậy cung cấp) — KHÔNG đoán từ email/token/tên miền.
    """
    if bac_goi is None:
        return ""
    if isinstance(bac_goi, bool) or not isinstance(bac_goi, str):
        raise LoiKhoTaiKhoan("invalid_value")
    _kiem_ky_tu(bac_goi, "bac_goi")
    b = bac_goi.strip()
    if len(b) > DOI_DAI_BAC_GOI:
        raise LoiKhoTaiKhoan("invalid_value")
    return b


def kiem_loai_tai_khoan(loai, nhom) -> str:
    """Kiểm loại tài khoản (NV218): "" = chưa phân loại.

    None → "". Loại phải thuộc bảng ``LOAI_TAI_KHOAN_THEO_NHOM[nhom]`` —
    tra BẢNG DỮ LIỆU, không rải if theo tên nhà cung cấp. Nhóm ngoài 5 nhóm
    AI (hoặc chưa có nhóm) thì chưa phân loại được → chỉ nhận "".
    """
    if loai is None:
        return ""
    if isinstance(loai, bool) or not isinstance(loai, str):
        raise LoiKhoTaiKhoan("invalid_value")
    _kiem_ky_tu(loai, "loai_tai_khoan")
    l = loai.strip()
    if len(l) > DOI_DAI_LOAI_TK:
        raise LoiKhoTaiKhoan("invalid_value")
    if not l:
        return ""
    cho_phep = LOAI_TAI_KHOAN_THEO_NHOM.get(nhom, ())
    if l not in cho_phep:
        raise LoiKhoTaiKhoan("invalid_value")
    return l


def kiem_dich_dung(dich_dung, nhom, loai) -> str:
    """Kiểm đích dùng (NV218): "" = chưa khai báo.

    None → "". Đích dùng phải thuộc bảng
    ``DICH_DUNG_THEO_NHOM_LOAI[(nhom, loai)]`` — tra BẢNG DỮ LIỆU.
    (nhóm, loại) chưa khai báo thì chỉ nhận "".
    """
    if dich_dung is None:
        return ""
    if isinstance(dich_dung, bool) or not isinstance(dich_dung, str):
        raise LoiKhoTaiKhoan("invalid_value")
    _kiem_ky_tu(dich_dung, "dich_dung")
    d = dich_dung.strip()
    if len(d) > DOI_DAI_DICH_DUNG:
        raise LoiKhoTaiKhoan("invalid_value")
    if not d:
        return ""
    cho_phep = DICH_DUNG_THEO_NHOM_LOAI.get((nhom, loai), ())
    if d not in cho_phep:
        raise LoiKhoTaiKhoan("invalid_value")
    return d
#: Kiểu bí mật của bản ghi (NV258): «mat_khau» = mật khẩu đăng nhập
#: (mặc định; bản ghi CŨ không có trường này được đọc như kiểu mat_khau);
#: «khoa_api»/«token»/«cookie» = khoá API, token, cookie của nhà cung cấp —
#: bản ghi kiểu này KHÔNG bắt buộc email (lưu được một khoá API đơn lẻ).
#: Danh sách ĐÓNG.
KIEU_BI_MAT_CHO_PHEP = ("mat_khau", "khoa_api", "token", "cookie")

#: Tên HIỂN THỊ của kiểu bí mật (NV258) — dữ liệu trình bày đi kèm bảng,
#: giao diện lõi chỉ việc dùng.
TEN_KIEU_BI_MAT = {
    "mat_khau": "Mật khẩu",
    "khoa_api": "Khoá API",
    "token": "Token",
    "cookie": "Cookie",
}

DOI_DAI_DIA_CHI = 2048
DOI_DAI_BI_MAT = 4096


def ma_bi_mat(kieu_bi_mat: str, bi_mat: str) -> str:
    """ID ổn định cho bản ghi KHÔNG email (NV258): ``tk-`` + 16 hex SHA-256
    của ``"nv258" + kieu + bi_mat`` (phân tách bằng NUL để không lẫn với
    ``ma_tai_khoan`` theo email). Cùng một khoá lưu lại → cùng id → cập nhật,
    không trùng lặp."""
    goc = "nv258\x00" + str(kieu_bi_mat or "") + "\x00" + str(bi_mat or "")
    return _TIEN_TO_ID + hashlib.sha256(goc.encode("utf-8")).hexdigest()[:16]


def kiem_kieu_bi_mat(kieu_bi_mat) -> str:
    """Kiểm kiểu bí mật (NV258): None/"" → "" (người gọi đổi thành mặc định
    «mat_khau» cho bản ghi mới, giữ nguyên cũ cho cập nhật). Giá trị phải
    thuộc ``KIEU_BI_MAT_CHO_PHEP`` — danh sách đóng."""
    if kieu_bi_mat is None:
        return ""
    if isinstance(kieu_bi_mat, bool) or not isinstance(kieu_bi_mat, str):
        raise LoiKhoTaiKhoan("invalid_value")
    _kiem_ky_tu(kieu_bi_mat, "kieu_bi_mat")
    k = kieu_bi_mat.strip()
    if not k:
        return ""
    if k not in KIEU_BI_MAT_CHO_PHEP:
        raise LoiKhoTaiKhoan("invalid_value")
    return k


def kiem_bi_mat(bi_mat) -> str:
    """Kiểm bí mật chung (NV258): khoá API/token/cookie — chuỗi không rỗng,
    trần 4096 ký tự (cookie/token có thể rất dài). Không strip (bí mật giữ
    nguyên từng byte như mật khẩu)."""
    if isinstance(bi_mat, bool) or not isinstance(bi_mat, str):
        raise LoiKhoTaiKhoan("invalid_value")
    _kiem_ky_tu(bi_mat, "bi_mat")
    if not bi_mat or len(bi_mat) > DOI_DAI_BI_MAT:
        raise LoiKhoTaiKhoan("invalid_value")
    return bi_mat


def kiem_dia_chi(dia_chi, loai) -> str:
    """Kiểm địa chỉ của bản ghi (NV258): None/"" → "" (chưa khai — mặc định
    theo đích dùng).

    - loai == "api": địa chỉ là URL gốc — kiểm bằng bộ kiểm URL của lõi
      (``app.dia_chi.kiem_tra_va_chuan_hoa_url``: chỉ http/https, không
      user:pass/query/fragment) rồi trả dạng đã chuẩn hoá.
    - loại khác (gmail/web): địa chỉ là email — kiểm như email đăng nhập.
    - loai chưa khai (""/None): tự nhận dạng — chuỗi là URL http(s) hợp lệ
      theo bộ kiểm của lõi → URL; ngược lại → kiểm như email.
    Sai → ``LoiKhoTaiKhoan("invalid_value")`` (không lộ giá trị)."""
    if dia_chi is None:
        return ""
    if isinstance(dia_chi, bool) or not isinstance(dia_chi, str):
        raise LoiKhoTaiKhoan("invalid_value")
    _kiem_ky_tu(dia_chi, "dia_chi")
    d = dia_chi.strip()
    if not d:
        return ""
    if len(d) > DOI_DAI_DIA_CHI:
        raise LoiKhoTaiKhoan("invalid_value")
    try:
        if loai == "api":
            from app import dia_chi as dia_chi_mod
            return dia_chi_mod.kiem_tra_va_chuan_hoa_url(d)
        if not loai:
            # NV258: chưa khai loại — tự nhận dạng để form không bắt buộc
            # chọn loại trước khi nhập địa chỉ.
            try:
                from app import dia_chi as dia_chi_mod
                return dia_chi_mod.kiem_tra_va_chuan_hoa_url(d)
            except LoiKhoTaiKhoan:
                pass
        return chuan_hoa_email(d)
    except LoiKhoTaiKhoan:
        raise
    except Exception:
        raise LoiKhoTaiKhoan("invalid_value") from None


def che_dia_chi(dia_chi: str) -> str:
    """Che địa chỉ để hiển thị (NV258): email → như ``che_email`` (chỉ chừa
    tên miền); URL → giữ scheme, che tên máy một phần (giữ ký tự đầu và
    đuôi tên miền), bỏ đường dẫn. Không bao giờ lộ toàn bộ địa chỉ."""
    d = str(dia_chi or "").strip()
    if not d:
        return ""
    if "@" in d and "://" not in d:
        return che_email(d)
    try:
        tach = urllib.parse.urlsplit(d if "://" in d else "https://" + d)
    except ValueError:
        return "…"
    may = tach.hostname or ""
    if not may:
        return "…"
    scheme = tach.scheme or "https"
    if ":" in may or may.replace(".", "").isdigit():
        # IP (v4/v6): che toàn bộ tên máy.
        return f"{scheme}://***"
    nhan = may.split(".")
    duoi = ".".join(nhan[-2:]) if len(nhan) >= 2 else may
    return f"{scheme}://{may[0]}***.{duoi}"


#: NV223: cách đăng nhập của tài khoản dịch vụ — «truc_tiep» = đăng nhập
#: thẳng bằng bí mật của chính tài khoản; giá trị «qua tài khoản lưu» (xem
#: ``DANG_NHAP_BANG_QUA_TAI_KHOAN_LUU``) = đăng nhập QUA một tài khoản đã
#: lưu khác (xem trường id tài khoản đăng nhập hộ). "" = chưa khai (giữ hành vi cũ theo
#: module sở hữu). Danh sách ĐÓNG — không dò chuỗi email.
_DANG_NHAP_BANG = _BANG_PHAN_LOAI_AI["dang_nhap_bang"]
DANG_NHAP_BANG_CHO_PHEP = tuple(_DANG_NHAP_BANG["cho_phep"])

#: Giá trị «đăng nhập bằng» nghĩa là qua một tài khoản đã lưu khác — mã so
#: sánh bằng hằng này, không chép cứng giá trị cụ thể (cổng kiến trúc).
DANG_NHAP_BANG_QUA_TAI_KHOAN_LUU = _DANG_NHAP_BANG["qua_tai_khoan_luu"]

#: Nhóm của tài khoản được dùng để đăng nhập hộ.
DANG_NHAP_BANG_NHOM_TAI_KHOAN_LUU = _DANG_NHAP_BANG["nhom_tai_khoan_luu"]

#: Tuỳ chọn «đăng nhập bằng» cho giao diện — danh sách (id, nhãn), nguồn
#: duy nhất cho API ``/api/tai-khoan/bang-phan-loai`` và trang quản trị.
DANG_NHAP_BANG_TUY_CHON = tuple(
    (tuy_chon["id"], tuy_chon["nhan"]) for tuy_chon in _DANG_NHAP_BANG["tuy_chon"]
)

# ── NV262: tên trường id tài khoản đăng nhập hộ ───────────────────────────
# Lõi dùng tên CHUNG (không nêu nhà cung cấp); tên khoá cũ nằm trong DỮ LIỆU
# (``bi_danh_cu``) để lõi đọc lúc import — không chép cứng trong mã (cổng
# kiến trúc). Bản ghi thật đã lưu từ NV223 mang khoá cũ vẫn đọc được ở lớp
# đọc; ghi/cập nhật luôn dùng tên mới và xoá khoá cũ.
_TAI_KHOAN_DNH = _BANG_PHAN_LOAI_AI["tai_khoan_dnh"]

#: Tên trường mới — id bản ghi tài khoản dùng để đăng nhập hộ.
TRUONG_TAI_KHOAN_DNH_ID = _TAI_KHOAN_DNH["ten_moi"]

#: Bí danh tên trường CŨ (bản ghi thật đã lưu từ NV223).
BI_DANH_CU_TAI_KHOAN_DNH = tuple(_TAI_KHOAN_DNH.get("bi_danh_cu", ()))


def lay_tai_khoan_dnh_id(ban_ghi: dict) -> str:
    """Đọc id tài khoản đăng nhập hộ, tương thích ngược (NV262).

    Bản ghi có tên mới thì dùng; không thì thử các bí danh cũ theo thứ tự;
    vắng → "". Không ném với bản ghi lạ (kẻ gọi quyết định tiếp).
    """
    if not isinstance(ban_ghi, dict):
        return ""
    v = ban_ghi.get(TRUONG_TAI_KHOAN_DNH_ID)
    if isinstance(v, str) and v:
        return v
    for bi_danh in BI_DANH_CU_TAI_KHOAN_DNH:
        v = ban_ghi.get(bi_danh)
        if isinstance(v, str) and v:
            return v
    return ""


def kiem_dang_nhap_bang(dang_nhap_bang) -> str:
    """Kiểm trường «đăng nhập bằng» (NV223): None → "" (chưa khai)."""
    if dang_nhap_bang is None:
        return ""
    if isinstance(dang_nhap_bang, bool) or not isinstance(dang_nhap_bang, str):
        raise LoiKhoTaiKhoan("invalid_value")
    s = dang_nhap_bang.strip().lower()
    if s not in DANG_NHAP_BANG_CHO_PHEP:
        raise LoiKhoTaiKhoan("invalid_value")
    return s


#: NV300: cách đăng nhập của TỪNG tài khoản đã lưu — ho_so = qua hồ sơ
#: đã đăng nhập (tái dùng hồ sơ, không nhập mật khẩu); email = email +
#: mật khẩu (+ TOTP nếu có) qua trình duyệt. "" = chưa khai.
#: Giá trị đọc từ bảng dữ liệu (du_lieu/phan_loai_ai.json, mục
#: cach_dang_nhap) như NV223 — KHÔNG gõ cứng tên phương thức vào mã lõi
#: (quy tắc ghi trong _ghi_chu của bảng, cổng test_loi_khong_mang_dac_thu).
_CACH_DANG_NHAP_BANG = _BANG_PHAN_LOAI_AI.get("cach_dang_nhap") or {}
CACH_HO_SO = _CACH_DANG_NHAP_BANG.get("ho_so", "")
CACH_EMAIL = _CACH_DANG_NHAP_BANG.get("email", "")
#: Tên trường id hồ sơ trong bản ghi/API (đọc từ bảng dữ liệu — mã lõi
#: không gõ cứng tên trường, cùng quy tắc như giá trị cách ở trên).
TRUONG_HO_SO = _CACH_DANG_NHAP_BANG.get("truong_ho_so", "")
CACH_DANG_NHAP_CHO_PHEP = tuple(
    v for v in (CACH_HO_SO, CACH_EMAIL) if v)


def kiem_cach_dang_nhap(cach_dang_nhap) -> str:
    """Kiểm trường «cách đăng nhập» (NV300): None → "" (chưa khai)."""
    if cach_dang_nhap is None:
        return ""
    if isinstance(cach_dang_nhap, bool) or not isinstance(cach_dang_nhap, str):
        raise LoiKhoTaiKhoan("invalid_value")
    s = cach_dang_nhap.strip().lower()
    if s not in ("", *CACH_DANG_NHAP_CHO_PHEP):
        raise LoiKhoTaiKhoan("invalid_value")
    return s


def kiem_ho_so(ho_so) -> str:
    """Kiểm id hồ sơ đã lưu (NV300): None → "" (chưa chọn)."""
    if ho_so is None:
        return ""
    if isinstance(ho_so, bool) or not isinstance(ho_so, str):
        raise LoiKhoTaiKhoan("invalid_value")
    _kiem_ky_tu(ho_so, TRUONG_HO_SO)
    s = ho_so.strip()
    if len(s) > DOI_DAI_MODULE_ID:
        raise LoiKhoTaiKhoan("invalid_value")
    return s


def cach_dang_nhap_cua(ban_ghi: dict, mac_dinh: str = "") -> str:
    """Cách đăng nhập HIỆU LỰC của một bản ghi (NV300).

    Giá trị đã ghi thắng; chưa ghi thì suy từ dữ liệu cũ: có mật khẩu →
    «email»; không có gì → mac_dinh (module giữ hành vi cũ của nó).

    CỐ TÌNH không suy từ NV223: ``dang_nhap_bang`` qua tài khoản lưu là
    «đăng nhập HỘ bằng bí mật của tài khoản hồ sơ» (vẫn đi đường mật
    khẩu — NV271 A2/C3), KHÁC với cach hồ sơ của NV300 là «tái dùng
    hồ sơ đã đăng nhập, không cần mật khẩu». Trộn hai thứ sẽ phá
    đường đăng nhập hộ.
    """
    if not isinstance(ban_ghi, dict):
        return mac_dinh
    v = ban_ghi.get("cach_dang_nhap")
    if isinstance(v, str) and v.strip().lower() in CACH_DANG_NHAP_CHO_PHEP:
        return v.strip().lower()
    if ban_ghi.get("bi_mat") or ban_ghi.get("mat_khau"):
        return "email"
    return mac_dinh


def gan_cach_dang_nhap(dong, ban_ghi: dict | None) -> None:
    """NV300 — MỘT chỗ gắn «cách đăng nhập» của bản ghi vào dòng chạy (``DongDaTach``).

    Mọi đường dựng dòng từ tài khoản ĐÃ LƯU (đăng nhập đơn, hàng loạt theo
    module, tự đăng nhập lại nền) đi qua đây, để bên thực thi chọn đường theo
    cách CỦA TÀI KHOẢN chứ không rơi về mặc định (lỗi thật: email bị đưa sang đường của cách
    khác). Không có bản ghi → không gắn gì."""
    if not isinstance(ban_ghi, dict):
        return
    # Chỉ cách ĐÃ LƯU tường minh (không suy từ «có mật khẩu»): bản ghi cũ chưa
    # khai giữ đúng đường cũ của nó, không bị đổi đường ngầm.
    cach = str(ban_ghi.get("cach_dang_nhap") or "").strip().lower()
    if cach in CACH_DANG_NHAP_CHO_PHEP:
        dong.cach_dang_nhap = cach
    setattr(dong, TRUONG_HO_SO, ho_so_cua(ban_ghi))
    if ban_ghi.get("module_id") and not getattr(dong, "module_cua_tai_khoan", ""):
        dong.module_cua_tai_khoan = ban_ghi["module_id"]


def ho_so_cua(ban_ghi: dict) -> str:
    """Id hồ sơ đã lưu của một bản ghi (NV300); chưa chọn → ""."""
    if not isinstance(ban_ghi, dict):
        return ""
    v = ban_ghi.get(TRUONG_HO_SO)
    return v if isinstance(v, str) else ""


def kiem_tai_khoan_dnh_id(tai_khoan_dnh_id) -> str:
    """Kiểm id bản ghi tài khoản dùng để đăng nhập hộ (NV223, đổi tên NV262).

    None → "". Chỉ là một id bản ghi trong kho — kho không tự kiểm sự tồn
    tại ở đây (tầng route kiểm khi đăng nhập: thiếu/tạm dừng → lỗi rõ).
    """
    if tai_khoan_dnh_id is None:
        return ""
    if isinstance(tai_khoan_dnh_id, bool) \
            or not isinstance(tai_khoan_dnh_id, str):
        raise LoiKhoTaiKhoan("invalid_value")
    _kiem_ky_tu(tai_khoan_dnh_id, TRUONG_TAI_KHOAN_DNH_ID)
    s = tai_khoan_dnh_id.strip()
    if len(s) > DOI_DAI_MODULE_ID:
        raise LoiKhoTaiKhoan("invalid_value")
    return s


def kiem_dung_cho(dung_cho, nhom, loai) -> list:
    """Kiểm DANH SÁCH đích dùng (NV224): một tài khoản dùng cho nhiều đích.

    Phải là list/tuple; mỗi mục kiểm như ``kiem_dich_dung`` của đúng
    (nhóm, loại); khử trùng giữ thứ tự; mục "" bị bỏ (chưa khai báo).
    """
    if isinstance(dung_cho, (str, bytes)) or not isinstance(dung_cho, (list, tuple)):
        raise LoiKhoTaiKhoan("invalid_value")
    kq: list[str] = []
    for muc in dung_cho:
        d = kiem_dich_dung(muc, nhom, loai)
        if d and d not in kq:
            kq.append(d)
    return kq


def _dung_cho_hieu_luc(ban_ghi: dict) -> list:
    """Danh sách đích dùng hiệu lực của bản ghi (NV224).

    Bản ghi cũ chưa có trường ``dung_cho``: suy từ ``dich_dung`` đơn đã lưu
    (không mất đích nào). ``dich_dung`` hiện tại luôn có mặt trong danh sách.
    """
    tho = ban_ghi.get("dung_cho")
    kq = [d for d in tho if isinstance(d, str) and d] if isinstance(tho, list) else []
    dd = ban_ghi.get("dich_dung") or ""
    if dd and dd not in kq:
        kq.append(dd)
    return kq


def _dich_duong_cua_ban_ghi(ban_ghi: dict) -> list:
    """Mọi đường dùng của bản ghi (NV232): đích đã khai báo cho (nhóm, loại)
    của bản ghi CỘNG các đích trong ``dung_cho`` hiệu lực."""
    nhom = nhom_hieu_luc(ban_ghi.get("nhom", "") or "")
    loai = ban_ghi.get("loai_tai_khoan", "") or ""
    kq = list(DICH_DUNG_THEO_NHOM_LOAI.get((nhom, loai), ()))
    for d in _dung_cho_hieu_luc(ban_ghi):
        if d not in kq:
            kq.append(d)
    return kq


def lay_trang_thai_duong(id_hoac_ban_ghi) -> dict:
    """Trạng thái TỪNG ĐƯỜNG của một tài khoản (NV232), đã CHUẨN HOÁ.

    Nhận id (chuỗi) hoặc chính bản ghi nội bộ. Trả
    ``{dich: {"trang_thai": <giá trị đóng>, "moc_hoi_lai": epoch}}`` cho
    mọi đường của tài khoản. Đường chưa từng ghi trạng thái: đường trùng
    ``dich_dung`` chính → ``san_sang`` (đã có thông tin đăng nhập của chính
    tài khoản), đường khác → ``chua_lien_ket``. ``het_han_muc`` đã qua
    ``moc_hoi_lai`` → đọc thành ``san_sang`` (tự hồi, không cần ghi lại).
    Id lạ/bản ghi nhập → {}.
    """
    if isinstance(id_hoac_ban_ghi, dict):
        ban_ghi = id_hoac_ban_ghi
    elif isinstance(id_hoac_ban_ghi, str) and not isinstance(id_hoac_ban_ghi, bool):
        ban_ghi = tim_theo_id(id_hoac_ban_ghi)
    else:
        return {}
    if not isinstance(ban_ghi, dict) or ban_ghi.get("loai") == "nhap":
        return {}
    luu = ban_ghi.get("trang_thai_duong")
    luu = luu if isinstance(luu, dict) else {}
    bay_gio = int(time.time())
    dich_chinh = ban_ghi.get("dich_dung") or ""
    kq: dict = {}
    for dich in _dich_duong_cua_ban_ghi(ban_ghi):
        muc = luu.get(dich)
        if isinstance(muc, dict) and muc.get("trang_thai") in TRANG_THAI_DUONG_HOP_LE:
            tt = muc["trang_thai"]
            moc = muc.get("moc_hoi_lai", 0)
            moc = moc if isinstance(moc, int) and not isinstance(moc, bool) else 0
            if tt == "het_han_muc" and (not moc or moc <= bay_gio):
                tt, moc = "san_sang", 0
            kq[dich] = {"trang_thai": tt, "moc_hoi_lai": moc if tt == "het_han_muc" else 0}
        else:
            kq[dich] = {
                "trang_thai": "san_sang" if dich == dich_chinh else "chua_lien_ket",
                "moc_hoi_lai": 0,
            }
    return kq


def dat_trang_thai_duong(id_, duong, trang_thai, moc=None):
    """Đặt trạng thái MỘT ĐƯỜNG của tài khoản (NV232).

    ``trang_thai`` phải thuộc ``TRANG_THAI_DUONG_HOP_LE``; ``duong`` phải là
    đường dùng của bản ghi (đã khai báo cho (nhóm, loại) hoặc trong
    ``dung_cho`` hiệu lực). ``het_han_muc`` bắt buộc ``moc`` là số nguyên
    dương (epoch giây — thời điểm đường tự hồi ``san_sang`` khi đọc);
    trạng thái khác luôn lưu ``moc_hoi_lai = 0`` (bỏ qua moc truyền vào).
    Id lạ → None (không tạo bản ghi mới). Bản ghi nhập → lỗi invalid_value
    (bản ghi nhập không có mô hình đường dùng). Trả dạng công khai đã cập nhật.
    """
    if not isinstance(id_, str) or not id_:
        return None
    du_lieu = _doc()
    ban_ghi = du_lieu.get(id_)
    if ban_ghi is None:
        return None
    if not isinstance(ban_ghi, dict) or ban_ghi.get("loai") == "nhap":
        raise LoiKhoTaiKhoan("invalid_value")
    if not isinstance(duong, str) or duong not in _dich_duong_cua_ban_ghi(ban_ghi):
        raise LoiKhoTaiKhoan("invalid_value")
    if not isinstance(trang_thai, str) or trang_thai not in TRANG_THAI_DUONG_HOP_LE:
        raise LoiKhoTaiKhoan("invalid_value")
    if trang_thai == "het_han_muc":
        if isinstance(moc, bool) or not isinstance(moc, int) or moc <= 0:
            raise LoiKhoTaiKhoan("invalid_value")
        moc_luu = moc
    else:
        moc_luu = 0
    tt = ban_ghi.get("trang_thai_duong")
    tt = dict(tt) if isinstance(tt, dict) else {}
    tt[duong] = {"trang_thai": trang_thai, "moc_hoi_lai": moc_luu}
    ban_ghi["trang_thai_duong"] = tt
    _ghi(du_lieu)
    return ban_cong_khai(ban_ghi)


def them_dung_cho(id_, dich):
    """Thêm đích dùng vào ``dung_cho`` (NV232) + tạo mục trạng thái đường.

    ``dich`` phải thuộc bảng khai báo của (nhóm, loại) hiệu lực của bản ghi,
    nếu không → ``LoiKhoTaiKhoan("invalid_value")``. Thêm trùng → giữ nguyên
    (không nhân đôi). Đường mới chưa có mục trạng thái → ``chua_lien_ket``
    (trừ khi đã có mục hợp lệ — giữ nguyên). Id lạ → None. Bản ghi nhập →
    lỗi invalid_value. Trả dạng công khai đã cập nhật.
    """
    if not isinstance(id_, str) or not id_:
        return None
    du_lieu = _doc()
    ban_ghi = du_lieu.get(id_)
    if ban_ghi is None:
        return None
    if not isinstance(ban_ghi, dict) or ban_ghi.get("loai") == "nhap":
        raise LoiKhoTaiKhoan("invalid_value")
    nhom = nhom_hieu_luc(ban_ghi.get("nhom", "") or "")
    loai = ban_ghi.get("loai_tai_khoan", "") or ""
    if not isinstance(dich, str) \
            or dich not in DICH_DUNG_THEO_NHOM_LOAI.get((nhom, loai), ()):
        raise LoiKhoTaiKhoan("invalid_value")
    dung_cho = _dung_cho_hieu_luc(ban_ghi)
    if dich not in dung_cho:
        dung_cho.append(dich)
    ban_ghi["dung_cho"] = dung_cho
    tt = ban_ghi.get("trang_thai_duong")
    tt = dict(tt) if isinstance(tt, dict) else {}
    muc = tt.get(dich)
    if not (isinstance(muc, dict)
            and muc.get("trang_thai") in TRANG_THAI_DUONG_HOP_LE):
        tt[dich] = {"trang_thai": "chua_lien_ket", "moc_hoi_lai": 0}
    ban_ghi["trang_thai_duong"] = tt
    _ghi(du_lieu)
    return ban_cong_khai(ban_ghi)


def ma_tai_khoan(email_chuan: str, phan_vung: str = "") -> str:
    """ID ổn định từ email đã chuẩn hoá (``tk-`` + 16 hex SHA-256).

    NV300: kho phân vùng THEO PROVIDER (module). ``phan_vung`` rỗng → id cũ
    (chỉ theo email, bản ghi cũ vẫn đọc được); có giá trị → id riêng của cặp
    (email, phân vùng), để cùng một Gmail ở nhiều provider là các bản ghi độc
    lập (NUL phân tách, không lẫn với id theo email)."""
    goc = email_chuan if not phan_vung else email_chuan + "\x00" + phan_vung
    return _TIEN_TO_ID + hashlib.sha256(goc.encode("utf-8")).hexdigest()[:16]


def _phan_vung_cua(ban_ghi: dict) -> str:
    """Phân vùng đặt lúc tạo bản ghi (bất biến); bản ghi cũ → "" (id theo email)."""
    pv = ban_ghi.get("phan_vung", "")
    return pv if isinstance(pv, str) else ""


def _nhom_cua_ban_ghi(ban_ghi: dict) -> str:
    """Nhóm (nhà cung cấp) HIỆU LỰC của bản ghi — bí danh cũ đã quy về hiện hành (NV224)."""
    n = ban_ghi.get("nhom") or ""
    return nhom_hieu_luc(n) if isinstance(n, str) and n else ""


def _co_provider(ban_ghi: dict) -> bool:
    return bool(ban_ghi.get("nhom") or ban_ghi.get("module_id"))


def _khop_provider(ban_ghi: dict, nhom: str, module_id: str) -> bool:
    """Bản ghi có thuộc provider (nhóm / module) này không.

    Provider = NHÓM của module: các module cùng một hãng (cùng ``nhom``) dùng
    CHUNG một bản ghi cho cùng email — mô hình NV224 («dung_cho» tích luỹ các
    đích); hãng khác nhau là bản ghi ĐỘC LẬP (NV300). Bản ghi cũ chỉ có
    ``module_id`` (chưa có nhóm) khớp theo đúng module đó."""
    nh = nhom_hieu_luc(nhom) if nhom else ""
    if nh and _nhom_cua_ban_ghi(ban_ghi) == nh:
        return True
    return bool(module_id) and ban_ghi.get("module_id") == module_id


def _cung_email(du_lieu: dict, email_chuan: str) -> list:
    """Id mọi bản ghi (không phải loại nhập) mang email này — mọi provider."""
    return [k for k, b in du_lieu.items()
            if b.get("loai") != "nhap" and email_chuan
            and b.get("email") == email_chuan]


def _chon_ban_ghi_theo_phan_vung(du_lieu: dict, email_chuan: str,
                                 nhom: str, module_id: str) -> tuple:
    """NV300 — chọn bản ghi cho (email, provider ``pv``). Trả ``(id, phan_vung)``;
    ``id`` là bản ghi ĐÃ CÓ (phải cập nhật) hoặc id mới cho bản ghi sắp tạo.

    - Có ``pv``: khớp bản ghi cùng provider; không có thì nhận bản ghi cũ CHƯA
      gắn provider (cách làm cũ); còn lại tạo mới (id cũ theo email nếu chỗ đó
      trống, ngược lại id riêng theo cặp).
    - Không ``pv``: đúng một bản ghi mang email → cập nhật nó (cách cũ); nhiều
      bản ghi → mơ hồ, từ chối (``invalid_value``), không đoán.
    """
    cung = _cung_email(du_lieu, email_chuan)
    pv = (nhom_hieu_luc(nhom) if nhom else "") or module_id
    if pv:
        for k in cung:
            if _khop_provider(du_lieu[k], nhom, module_id):
                return k, _phan_vung_cua(du_lieu[k])
        for k in cung:
            if not _co_provider(du_lieu[k]):
                return k, _phan_vung_cua(du_lieu[k])
        id_cu = ma_tai_khoan(email_chuan)
        if id_cu not in du_lieu:
            return id_cu, ""
        return ma_tai_khoan(email_chuan, pv), pv
    if len(cung) > 1:
        raise LoiKhoTaiKhoan("invalid_value")
    if cung:
        return cung[0], _phan_vung_cua(du_lieu[cung[0]])
    return ma_tai_khoan(email_chuan), ""


def _xung_dot_phan_vung(du_lieu: dict, email_chuan: str, nhom: str,
                        module_id: str, tru_id: str) -> bool:
    """Có bản ghi KHÁC cùng (email, provider) không — đổi provider mà trùng
    thì hai bản ghi sẽ đè nhau ở mọi tra cứu theo (email, provider)."""
    if not (email_chuan and (nhom or module_id)):
        return False
    return any(k != tru_id and _khop_provider(du_lieu[k], nhom, module_id)
               for k in _cung_email(du_lieu, email_chuan))


def che_email(email: str) -> str:
    """Che email: ``…***@example.com`` — chỉ chừa tên miền.

    Không bao giờ lộ toàn bộ hay một phần định danh người dùng.
    """
    try:
        _dau, mien = str(email).split("@", 1)
    except ValueError:
        return "…"
    return ("…***@" + mien) if mien else "…"


def _doc() -> dict:
    """Đọc toàn bộ kho. Hỏng → ``LoiKhoTaiKhoan("kho_hong")`` (đóng cửa)."""
    try:
        du_lieu = kho.doc_bi_mat(TEN_KHO)
    except Exception as e:
        raise LoiKhoTaiKhoan("kho_hong") from e
    if not isinstance(du_lieu, dict):
        raise LoiKhoTaiKhoan("kho_hong")
    for id_, ban_ghi in du_lieu.items():
        if not isinstance(id_, str) or not isinstance(ban_ghi, dict):
            raise LoiKhoTaiKhoan("kho_hong")
        if ban_ghi.get("loai") == "nhap":
            # Bản ghi token nhập từ dịch vụ khác (NV197e): định danh bằng
            # (nguon, dinh_danh), không bắt buộc email.
            try:
                dinh_danh = ban_ghi.get("dinh_danh")
                nguon = ban_ghi.get("nguon")
                hop_le = (
                    id_ == ma_tai_khoan_nhap(nguon, dinh_danh)
                    and isinstance(nguon, str) and nguon in NGUON_NHAP_CHO_PHEP
                    and isinstance(dinh_danh, str) and dinh_danh
                    and isinstance(ban_ghi.get("bi_mat"), str) and ban_ghi.get("bi_mat")
                    and isinstance(ban_ghi.get("email"), str)
                    and isinstance(ban_ghi.get("nhan"), str)
                )
            except Exception:
                hop_le = False
            if not hop_le:
                raise LoiKhoTaiKhoan("kho_hong")
            continue
        if (
            not isinstance(ban_ghi.get("email"), str)
            or not isinstance(ban_ghi.get("mat_khau"), str)
        ):
            raise LoiKhoTaiKhoan("kho_hong")
        # NV258: bản ghi kiểu khoá API/token/cookie không bắt buộc email —
        # id theo bí mật (ma_bi_mat); bản ghi kiểu mat_khau (kể cả bản ghi CŨ
        # chưa có trường kieu_bi_mat) vẫn id theo email như trước.
        kieu_bm = ban_ghi.get("kieu_bi_mat", "mat_khau")
        if not isinstance(kieu_bm, str) or kieu_bm not in KIEU_BI_MAT_CHO_PHEP:
            raise LoiKhoTaiKhoan("kho_hong")
        email_bm = ban_ghi.get("email", "")
        if kieu_bm == "mat_khau":
            if id_ != ma_tai_khoan(email_bm, _phan_vung_cua(ban_ghi)):
                raise LoiKhoTaiKhoan("kho_hong")
        else:
            bi_mat_bm = ban_ghi.get("bi_mat", "")
            if not isinstance(bi_mat_bm, str):
                raise LoiKhoTaiKhoan("kho_hong")
            hop_le_bm = (
                id_ == ma_tai_khoan(email_bm, _phan_vung_cua(ban_ghi))
                and email_bm
            ) or id_ == ma_bi_mat(kieu_bm, bi_mat_bm)
            if not hop_le_bm:
                raise LoiKhoTaiKhoan("kho_hong")
        # Trường bi_mat/dia_chi (NV258, tuỳ chọn, bản ghi cũ không có):
        # có thì phải là chuỗi.
        for truong in ("bi_mat", "dia_chi"):
            if truong in ban_ghi and not isinstance(ban_ghi[truong], str):
                raise LoiKhoTaiKhoan("kho_hong")
        # Trường NV197c (tuỳ chọn, bản ghi cũ không có): có thì phải là chuỗi.
        for truong in ("module_id", "nhom", "bac_goi", "phan_vung"):
            if truong in ban_ghi and not isinstance(ban_ghi[truong], str):
                raise LoiKhoTaiKhoan("kho_hong")
        # Trường NV218 (tuỳ chọn, bản ghi cũ không có): có thì phải là chuỗi.
        for truong in ("loai_tai_khoan", "dich_dung"):
            if truong in ban_ghi and not isinstance(ban_ghi[truong], str):
                raise LoiKhoTaiKhoan("kho_hong")
        # Trường NV300 (tuỳ chọn, bản ghi cũ không có): có thì phải là chuỗi.
        for truong in ("cach_dang_nhap", TRUONG_HO_SO):
            if truong in ban_ghi and not isinstance(ban_ghi[truong], str):
                raise LoiKhoTaiKhoan("kho_hong")
        # Trường NV224 (tuỳ chọn, bản ghi cũ không có): danh sách chuỗi.
        if "dung_cho" in ban_ghi:
            dc = ban_ghi["dung_cho"]
            if not isinstance(dc, list) or any(
                    not isinstance(x, str) for x in dc):
                raise LoiKhoTaiKhoan("kho_hong")
        # Trường NV232 (tuỳ chọn, bản ghi cũ không có): bản đồ đích dùng →
        # {"trang_thai": <giá trị đóng>, "moc_hoi_lai": epoch >= 0}.
        if "trang_thai_duong" in ban_ghi:
            tt_duong = ban_ghi["trang_thai_duong"]
            if not isinstance(tt_duong, dict):
                raise LoiKhoTaiKhoan("kho_hong")
            for dich, muc in tt_duong.items():
                if not isinstance(dich, str) or not isinstance(muc, dict):
                    raise LoiKhoTaiKhoan("kho_hong")
                if muc.get("trang_thai") not in TRANG_THAI_DUONG_HOP_LE:
                    raise LoiKhoTaiKhoan("kho_hong")
                moc = muc.get("moc_hoi_lai", 0)
                if isinstance(moc, bool) or not isinstance(moc, int) or moc < 0:
                    raise LoiKhoTaiKhoan("kho_hong")
    return du_lieu


_KHOA_TEP_CUC_BO = threading.local()


@contextlib.contextmanager
def _khoa_tep():
    """Khoá liên luồng + liên tiến trình (fcntl.flock) tái nhập theo luồng, fail-closed."""
    khoa_luong = kho.giu_khoa_kho()
    with khoa_luong:
        do_sau = getattr(_KHOA_TEP_CUC_BO, "do_sau", 0)
        if do_sau > 0:
            _KHOA_TEP_CUC_BO.do_sau = do_sau + 1
            try:
                yield
            finally:
                _KHOA_TEP_CUC_BO.do_sau -= 1
            return
        duong = kho.thu_muc_du_lieu() / "bi_mat" / f".{TEN_KHO}.lock"
        duong.parent.mkdir(parents=True, exist_ok=True)
        try:
            os.chmod(duong.parent, 0o700)
        except OSError:
            pass
        fd = os.open(duong, os.O_CREAT | os.O_RDWR, 0o600)
        try:
            os.fchmod(fd, 0o600)
            fcntl.flock(fd, fcntl.LOCK_EX)
        except BaseException:
            os.close(fd)
            raise
        _KHOA_TEP_CUC_BO.do_sau = 1
        try:
            yield
        finally:
            _KHOA_TEP_CUC_BO.do_sau = 0
            try:
                fcntl.flock(fd, fcntl.LOCK_UN)
            finally:
                os.close(fd)


def _co_bi_mat_dang_nhap(du_lieu: dict) -> bool:
    """True nếu kho có ít nhất một bản ghi chứa mật khẩu, TOTP, cookie hoặc token."""
    for bg in du_lieu.values():
        if not isinstance(bg, dict):
            continue
        if bg.get("mat_khau") or bg.get("totp_secret"):
            return True
        kieu = bg.get("kieu_bi_mat") or "mat_khau"
        if bg.get("bi_mat") and kieu in ("mat_khau", "cookie", "token"):
            return True
        if bg.get("loai") == "nhap" and bg.get("bi_mat"):
            return True
    return False


def _ghi(du_lieu: dict) -> None:
    """Ghi toàn bộ kho (nguyên tử qua ``app.kho``).

    Từ chối lưu dạng rõ (``thieu_khoa_chinh``) nếu kho chứa mật khẩu/TOTP/cookie/token
    mà chưa cấu hình ``WEB2API_KHOA_CHINH`` / ``WEB2API_KHOA_CHINH_TEP``.
    """
    bat_buoc = _co_bi_mat_dang_nhap(du_lieu)
    with _khoa_tep():
        try:
            kho.ghi_bi_mat(TEN_KHO, du_lieu, yeu_cau_ma_hoa=bat_buoc)
        except ham_khoa.ThieuKhoaChinh as e:
            raise LoiKhoTaiKhoan("thieu_khoa_chinh") from e


# ── NV283: sổ kết quả đăng nhập thật + loại hiển thị ────────────────────────
# Một chỗ ghi duy nhất cho MỌI đường đăng nhập (xem
# ``ghi_ket_qua_dang_nhap_tu_ket_qua``): lõi ghi kết quả THẬT (thành công /
# cần người / thất bại) vào sổ phụ ``TEN_KET_QUA_DANG_NHAP`` để giao diện
# tô chấm đúng màu mà không đoán. Sổ phụ chỉ chứa dữ liệu KHÔNG bí mật:
# {ket_qua, ma_loi, luc, co_phien, phien_het_han} — không email ngoài id,
# không cookie/token/lý do tự do.

#: Kết quả đăng nhập — danh sách ĐÓNG (như ``kiem_trang_thai``).
KET_QUA_DANG_NHAP_CHO_PHEP = ("thanh_cong", "can_nguoi", "that_bai")

#: Mã lỗi an toàn: đúng hình ``[A-Za-z0-9_-]{1,64}`` mới được lưu, còn lại
#: suy từ mã trạng thái HTTP (như ``_ma_loi_an_toan`` của hợp đồng đăng nhập).
_MAU_MA_LOI_KET_QUA = re.compile(r"^[A-Za-z0-9_-]{1,64}$")

#: Mã lỗi mà theo hợp đồng có nghĩa là «cần người» (CAPTCHA/2FA/xác minh/
#: mã qua email) — danh sách ĐÓNG theo MÃ, không theo tên module.
MA_LOI_CAN_NGUOI = ("can_nguoi", "cho_2fa", "can_ma_email",
                    "thu_thach_truoc_khi_dien")


def _doc_ket_qua() -> dict:
    """Đọc sổ phụ kết quả đăng nhập; hỏng/sai hình → {} (không đóng cửa
    đường đọc chính — kết quả đăng nhập là dữ liệu phụ, thiếu thì «chua»)."""
    try:
        du_lieu = kho.doc_bi_mat(TEN_KET_QUA_DANG_NHAP)
    except Exception:
        return {}
    if not isinstance(du_lieu, dict):
        return {}
    ra = {}
    for id_, muc in du_lieu.items():
        if isinstance(id_, str) and isinstance(muc, dict):
            ra[id_] = muc
    return ra


def _ghi_ket_qua(du_lieu: dict) -> None:
    kho.ghi_bi_mat(TEN_KET_QUA_DANG_NHAP, du_lieu)


def _ma_loi_ket_qua_an_toan(ma_loi, ma_trang_thai=None) -> str:
    """Mã lỗi lưu được: đúng hình thì giữ, không thì suy từ mã HTTP
    (``phan_loai_loi`` của hợp đồng), cuối cùng là «loi_module»."""
    if isinstance(ma_loi, str) and _MAU_MA_LOI_KET_QUA.fullmatch(ma_loi.strip()):
        return ma_loi.strip()
    try:
        from app.tai_khoan_hang_loat import phan_loai_loi
        if isinstance(ma_trang_thai, int) and not isinstance(ma_trang_thai, bool):
            return phan_loai_loi(ma_trang_thai)
    except Exception as e:
        # Rơi về mã chung nhưng ghi log kiểu lỗi, không nuốt im.
        log.warning("ma_loi_an_toan: loi phan loai: %s", type(e).__name__)
    return "loi_module"


def kiem_ket_qua_dang_nhap(ket_qua) -> str:
    """Kiểm kết quả đăng nhập: phải thuộc danh sách đóng, không thì
    ``LoiKhoTaiKhoan("invalid_value")``."""
    if isinstance(ket_qua, bool) or not isinstance(ket_qua, str):
        raise LoiKhoTaiKhoan("invalid_value")
    k = ket_qua.strip()
    if k not in KET_QUA_DANG_NHAP_CHO_PHEP:
        raise LoiKhoTaiKhoan("invalid_value")
    return k


def ghi_ket_qua_dang_nhap(id_, ket_qua, ma_loi="", co_phien=None) -> dict | None:
    """Ghi MỘT kết quả đăng nhập vào sổ phụ (NV283) — hàm duy nhất ghi sổ này.

    ``id_`` lạ → None (không tạo bản ghi mới). ``co_phien`` phải là
    bool/None. Ghi thành công → xoá cờ ``phien_het_han`` cũ (lần đăng nhập
    mới nhất thay thế quan sát hết hạn trước đó; quan sát hết hạn mới do
    ``danh_dau_phien_het_han`` ghi riêng). Lỗi kho → ném ``LoiKhoTaiKhoan``
    (người gọi qua hàm bọc ``ghi_ket_qua_dang_nhap_tu_ket_qua`` sẽ chỉ
    log.warning, không làm hỏng kết quả đăng nhập). Trả mục đã ghi.
    """
    ket_qua_sach = kiem_ket_qua_dang_nhap(ket_qua)
    if co_phien is not None and not isinstance(co_phien, bool):
        raise LoiKhoTaiKhoan("invalid_value")
    ma_sach = _ma_loi_ket_qua_an_toan(ma_loi) if ket_qua_sach != "thanh_cong" else ""
    if not isinstance(id_, str) or not id_:
        return None
    with _khoa_tep():
        du_lieu = _doc()
        muc_tieu = None
        for k in du_lieu:
            if hmac.compare_digest(k, id_):
                muc_tieu = k
                break
        if muc_tieu is None:
            return None
        ket_qua_luu = _doc_ket_qua()
        muc = {
            "ket_qua": ket_qua_sach,
            "ma_loi": ma_sach,
            "luc": int(time.time()),
            "co_phien": co_phien,
            "phien_het_han": False,
        }
        ket_qua_luu[muc_tieu] = muc
        _ghi_ket_qua(ket_qua_luu)
        return dict(muc)


def lay_ket_qua_dang_nhap(id_) -> dict | None:
    """Mục kết quả đăng nhập đã chuẩn hoá của một tài khoản; không có → None."""
    if not isinstance(id_, str) or not id_:
        return None
    muc = _doc_ket_qua().get(id_)
    if not isinstance(muc, dict):
        return None
    ket_qua = muc.get("ket_qua")
    if ket_qua not in KET_QUA_DANG_NHAP_CHO_PHEP:
        return None
    luc = muc.get("luc")
    luc = luc if isinstance(luc, int) and not isinstance(luc, bool) else 0
    co_phien = muc.get("co_phien")
    co_phien = co_phien if isinstance(co_phien, bool) else None
    return {
        "ket_qua": ket_qua,
        "ma_loi": muc.get("ma_loi") if isinstance(muc.get("ma_loi"), str) else "",
        "luc": luc,
        "co_phien": co_phien,
        "phien_het_han": bool(muc.get("phien_het_han")),
    }


def danh_dau_phien_het_han(id_) -> bool:
    """Đánh dấu phiên của tài khoản ĐÃ HẾT HẠN THẬT (NV283 §2c).

    Chỉ gọi khi một lượt dùng/kiểm CÓ SẴN thấy 401 (không gọi mạng thêm,
    không kiểm hàng loạt). Tài khoản lạ → False. Không có mục kết quả nào
    vẫn đánh dấu được (phiên hết hạn là dữ liệu thật, không phải đoán «ok»):
    ``dang_nhap_cong_khai`` khi đó trả «can_xu_ly». Trả True khi đã ghi.
    """
    if not isinstance(id_, str) or not id_:
        return False
    with _khoa_tep():
        du_lieu = _doc()
        muc_tieu = None
        for k in du_lieu:
            if hmac.compare_digest(k, id_):
                muc_tieu = k
                break
        if muc_tieu is None:
            return False
        ket_qua_luu = _doc_ket_qua()
        muc = dict(ket_qua_luu.get(muc_tieu) or {})
        muc["phien_het_han"] = True
        if muc.get("ket_qua") not in KET_QUA_DANG_NHAP_CHO_PHEP:
            muc.setdefault("ket_qua", "")
            muc.setdefault("ma_loi", "")
            muc.setdefault("luc", 0)
            muc.setdefault("co_phien", False)
        ket_qua_luu[muc_tieu] = muc
        _ghi_ket_qua(ket_qua_luu)
        return True


def xoa_ket_qua_dang_nhap(id_) -> None:
    """Xoá mục kết quả đăng nhập (vòng đời: tài khoản xoá ⇒ kết quả xoá theo).
    Không bao giờ ném."""
    try:
        if not isinstance(id_, str) or not id_:
            return
        with _khoa_tep():
            ket_qua_luu = _doc_ket_qua()
            if id_ in ket_qua_luu:
                del ket_qua_luu[id_]
                _ghi_ket_qua(ket_qua_luu)
    except Exception as e:
        log.warning("xoá kết quả đăng nhập hỏng: %s", type(e).__name__)


def dang_nhap_cong_khai(ban_ghi: dict, ket_qua: dict | None = None) -> dict:
    """Hợp đồng cứng NV283 §3 cho một bản ghi (không bí mật).

    - ok = lần gần nhất thành công VÀ chưa thấy phiên hết hạn.
    - can_xu_ly = cần người HOẶC phiên hết hạn thật.
    - loi = lần gần nhất thất bại.
    - chua = chưa có số liệu (KHÔNG đoán «ok»).
    ``ket_qua`` truyền vào để liệt kê hàng loạt chỉ đọc sổ phụ một lần;
    không truyền thì tự đọc.
    """
    id_ = ban_ghi.get("id", "") if isinstance(ban_ghi, dict) else ""
    muc = ket_qua if isinstance(ket_qua, dict) else lay_ket_qua_dang_nhap(id_)
    if muc is None:
        return {"trang_thai": "chua", "luc": 0, "ma_loi": "", "co_phien": None}
    kq = muc.get("ket_qua")
    het_han = bool(muc.get("phien_het_han"))
    if kq == "that_bai":
        tt = "loi"
    elif kq == "can_nguoi" or het_han:
        tt = "can_xu_ly"
    elif kq == "thanh_cong":
        tt = "ok"
    else:
        # Chỉ có cờ hết hạn mà chưa từng ghi kết quả → vẫn là can_xu_ly
        # (phiên hết hạn là dữ liệu thật); còn lại là chua.
        tt = "can_xu_ly" if het_han else "chua"
    luc = muc.get("luc")
    luc = luc if isinstance(luc, int) and not isinstance(luc, bool) else 0
    co_phien = muc.get("co_phien")
    co_phien = co_phien if isinstance(co_phien, bool) else None
    return {
        "trang_thai": tt,
        "luc": luc,
        "ma_loi": muc.get("ma_loi") if isinstance(muc.get("ma_loi"), str) else "",
        "co_phien": co_phien,
    }


def _tai_loai_manifest() -> dict:
    """Nhãn loại tài khoản theo module, đọc từ ``manifest.json`` lúc import
    (cùng cơ chế hợp nhất manifest như ``_tai_bang_phan_loai_ai``).

    Module khai ``loai_tai_khoan_ten`` (chuỗi ≤ 40 ký tự) thì nhãn đó được
    dùng; không khai → không có trong bảng (lõi rơi về ``kieu_bi_mat``).
    Lỗi đọc/bỏ qua từng manifest, không làm hỏng import.
    """
    import json
    from pathlib import Path

    bang: dict[str, str] = {}
    try:
        thu_muc = Path(__file__).resolve().parent.parent / "modules"
        if thu_muc.is_dir():
            for man in sorted(thu_muc.glob("*/manifest.json")):
                try:
                    du_lieu = json.loads(man.read_text(encoding="utf-8"))
                    mid = du_lieu.get("id")
                    ten = du_lieu.get("loai_tai_khoan_ten")
                except (OSError, ValueError):
                    continue
                if isinstance(mid, str) and mid \
                        and isinstance(ten, str) and ten.strip() \
                        and len(ten.strip()) <= 40:
                    bang[mid] = ten.strip()
    except OSError:
        pass
    return bang


#: Nhãn loại theo module sở hữu (NV283 §2d) — BẢNG DỮ LIỆU từ manifest,
#: không phải bảng từ khoá tên module trong lõi.
LOAI_TAI_KHOAN_TEN_THEO_MODULE = _tai_loai_manifest()


def loai_hien_thi(ban_ghi: dict) -> str:
    """«Loại hiển thị» KHÔNG BAO GIỜ rỗng (NV283 §2d), suy theo NGUYÊN TẮC:

    1. ``loai_tai_khoan`` người dùng đã đặt → tên hiển thị trong bảng
       phân loại (``TEN_LOAI_TAI_KHOAN``).
    2. Không có → nhãn ``loai_tai_khoan_ten`` trong manifest của module
       sở hữu (``LOAI_TAI_KHOAN_TEN_THEO_MODULE``).
    3. Không module → theo ``kieu_bi_mat``: mat_khau → «Mật khẩu»,
       khoá/token/cookie → «API».
    Bản ghi nhập (loại «nhap») không có module: dùng tên nhóm theo nguồn nhập.
    """
    if not isinstance(ban_ghi, dict):
        return "Mật khẩu"
    loai = ban_ghi.get("loai_tai_khoan") or ""
    if isinstance(loai, str) and loai:
        return TEN_LOAI_TAI_KHOAN.get(loai, loai)
    if ban_ghi.get("loai") == "nhap":
        nguon = ban_ghi.get("nguon") or ""
        return TEN_NHOM_AI.get(nguon, nguon) if nguon else "Nhập"
    module_id = ban_ghi.get("module_id") or ""
    if isinstance(module_id, str) and module_id:
        ten = LOAI_TAI_KHOAN_TEN_THEO_MODULE.get(module_id)
        if ten:
            return ten
    kieu = ban_ghi.get("kieu_bi_mat") or "mat_khau"
    return "Mật khẩu" if kieu == "mat_khau" else "API"


def phan_loai_ket_qua_dang_nhap(kq) -> tuple[str, str, bool | None]:
    """Phân loại một kết quả đăng nhập (object hợp đồng hoặc dict) thành
    (ket_qua, ma_loi, co_phien) cho ``ghi_ket_qua_dang_nhap``.

    - thanh_cong → («thanh_cong», «», True).
    - can_nguoi/cho_2fa (cờ hoặc mã trong ``MA_LOI_CAN_NGUOI``) →
      («can_nguoi», mã, None) — phiên chưa rõ, không đoán có/không.
    - còn lại → («that_bai», mã an toàn, False).
    Không đọc cookie/token trong kết quả (chỉ cờ, không giá trị).
    """
    if isinstance(kq, dict):
        lay = lambda k: kq.get(k)
    else:
        lay = lambda k: getattr(kq, k, None)
    thanh_cong = bool(lay("thanh_cong"))
    if thanh_cong:
        return ("thanh_cong", "", True)
    ma_loi = lay("ma_loi") or ""
    ma_trang_thai = lay("ma_trang_thai")
    if bool(lay("can_nguoi")) or bool(lay("cho_2fa")) \
            or (isinstance(ma_loi, str) and ma_loi.strip() in MA_LOI_CAN_NGUOI):
        return ("can_nguoi", _ma_loi_ket_qua_an_toan(ma_loi, ma_trang_thai), None)
    return ("that_bai", _ma_loi_ket_qua_an_toan(ma_loi, ma_trang_thai), False)


def ghi_ket_qua_dang_nhap_tu_ket_qua(id_, kq) -> dict | None:
    """HÀM BỌC CHUNG (NV283 §2a): mọi đường đăng nhập ghi qua đây, đúng
    một lần cho một lượt đăng nhập.

    Phân loại kết quả rồi gọi ``ghi_ket_qua_dang_nhap``. Lỗi ghi sổ KHÔNG
    làm hỏng kết quả đăng nhập: chỉ ``log.warning`` có KIỂU lỗi (không nuốt
    âm thầm, không ghi nội dung ngoại lệ/bí mật), trả None. Id lạ → None.
    """
    try:
        ket_qua, ma_loi, co_phien = phan_loai_ket_qua_dang_nhap(kq)
        return ghi_ket_qua_dang_nhap(id_, ket_qua, ma_loi, co_phien)
    except Exception as e:
        log.warning("ghi kết quả đăng nhập hỏng: %s", type(e).__name__)
        return None


def ghi_ket_qua_theo_email(email, kq, module_id=None, nhom=None) -> str | None:
    """Ghi kết quả đăng nhập cho tài khoản đã lưu khớp email (dùng ở các
    đường hàng loạt — dòng chạy chỉ mang email, không mang id kho).

    Email không khớp tài khoản đã lưu nào → không ghi gì (tài khoản dán
    ngoài kho không có bản ghi để gắn), trả None. Không bao giờ ném.
    NV300: ``module_id`` chọn đúng bản ghi của provider đó khi cùng email có
    ở nhiều provider (không nêu mà mơ hồ → không ghi).
    """
    try:
        ban_ghi = (tim_theo_email(email, module_id, nhom)
                   if isinstance(email, str) and email else None)
    except Exception as e:
        # Không ghi gì khi không tìm được tài khoản, nhưng ghi log kiểu lỗi.
        log.warning("ghi_theo_email: loi tim tai khoan: %s", type(e).__name__)
        return None
    if ban_ghi is None:
        return None
    ghi_ket_qua_dang_nhap_tu_ket_qua(ban_ghi.get("id", ""), kq)
    return ban_ghi.get("id")


def ban_cong_khai(ban_ghi: dict, *, hien_email: bool = False,
                  ket_qua_dang_nhap: dict | None = None) -> dict:
    """Dạng công khai (xem ``_ban_cong_khai_goc``): email CHE, cờ có/không bí mật, KHÔNG bí mật thô.

    ``hien_email=True`` (chỉ giao diện quản trị xin, qua ``GET /api/tai-khoan/da-luu?hien_email=true``) thêm trường ``email`` đầy đủ: ``email_che``
    chỉ chừa tên miền nên các tài khoản cùng miền (gmail…) không phân biệt được. Mặc định KHÔNG có trường ``email``; MCP, nhật ký và mọi đường khác
    gọi không kèm cờ này. Email được escape HTML ở biên ra như nhãn.
    ``ket_qua_dang_nhap`` (NV283): mục sổ phụ đã đọc sẵn cho bản ghi này —
    liệt kê hàng loạt truyền vào để chỉ đọc sổ phụ một lần; không truyền thì
    tự đọc. Thêm hai trường hợp đồng cứng: ``dang_nhap`` + ``loai_hien_thi``.
    """
    ra = _ban_cong_khai_goc(ban_ghi, ket_qua_dang_nhap=ket_qua_dang_nhap)
    if hien_email:
        email = ban_ghi.get("email", "")
        if isinstance(email, str) and email:
            ra["email"] = html.escape(email, quote=False)
    return ra


def _ban_cong_khai_goc(ban_ghi: dict, ket_qua_dang_nhap: dict | None = None) -> dict:
    """Dạng công khai: email CHE, cờ có/không bí mật — KHÔNG bí mật thô.

    Nhãn được escape HTML ở biên ra (chống XSS khi giao diện chèn vào DOM).
    NV197c: thêm ``module_id``/``nhom``/``bac_goi`` (nhóm suy từ module sở
    hữu, bậc gói chỉ khi đã biết — chưa biết hiển thị ``khong_biet``).
    """
    if ban_ghi.get("loai") == "nhap":
        # Bản ghi token nhập (NV197e): không bao giờ lộ bi_mat hay dinh_danh thô
        # (dinh_danh thường chính là email ở nguồn ngoài).
        # NV197c: bản ghi nhập nhóm theo NGUỒN NHẬP (danh sách đóng
        # NGUON_NHAP_CHO_PHEP), không ghi đè bằng module.
        email = ban_ghi.get("email", "")
        id_ = ban_ghi.get("id", "")
        nguon = ban_ghi.get("nguon", "")
        return {
            "id": id_,
            "loai": "nhap",
            "nguon": nguon,
            "nhom": nguon,
            "bac_goi": ban_ghi.get("bac_goi") or BAC_GOI_KHONG_BIET,
            # NV218: bản ghi nhập chưa phân loại AI.
            "loai_tai_khoan": "",
            "dich_dung": "",
            "dung_cho": [],
            # NV300: bản ghi nhập không có cách đăng nhập theo tài khoản.
            "cach_dang_nhap": "",
            TRUONG_HO_SO: "",
            # NV232: bản ghi nhập không có mô hình đường dùng.
            "trang_thai_duong": {},
            "module_id": "",
            "email_che": che_email(email) if email else None,
            "nhan": html.escape(ban_ghi.get("nhan", ""), quote=False),
            "co_bi_mat": bool(ban_ghi.get("bi_mat")),
            "trang_thai": ban_ghi.get("trang_thai", ""),
            "cap_nhat": ban_ghi.get("cap_nhat", 0),
            # NV197d: lượng dùng hôm nay/7 ngày + hạn mức thụ động («khong_biet» khi chưa có số liệu).
            **_tom_tat_dung(id_),
            # NV283: trạng thái đăng nhập thật + loại hiển thị (không bao giờ rỗng).
            "dang_nhap": dang_nhap_cong_khai(ban_ghi, ket_qua_dang_nhap),
            "loai_hien_thi": loai_hien_thi(ban_ghi),
        }
    email = ban_ghi.get("email", "")
    id_ = ban_ghi.get("id", "")
    return {
        "id": id_,
        "email_che": che_email(email),
        "nhan": html.escape(ban_ghi.get("nhan", ""), quote=False),
        "module_id": ban_ghi.get("module_id", ""),
        # NV224: nhãn nhóm hiệu lực — bí danh nhóm cũ đổi êm sang nhóm
        # hiện hành ở lớp đọc, dữ liệu gốc không đổi.
        "nhom": nhom_hieu_luc(ban_ghi.get("nhom", "")),
        "bac_goi": ban_ghi.get("bac_goi") or BAC_GOI_KHONG_BIET,
        # NV218: loại + đích dùng theo bảng khai báo ("" = chưa phân loại).
        "loai_tai_khoan": ban_ghi.get("loai_tai_khoan", ""),
        "dich_dung": ban_ghi.get("dich_dung", ""),
        # NV223: cách đăng nhập + id tài khoản đăng nhập hộ (không bí mật).
        # NV262: tên trường chung; kèm bí danh cũ CÙNG giá trị trong giai
        # đoạn chuyển để giao diện cũ/ứng dụng khác không vỡ.
        "dang_nhap_bang": ban_ghi.get("dang_nhap_bang", ""),
        TRUONG_TAI_KHOAN_DNH_ID: lay_tai_khoan_dnh_id(ban_ghi),
        # NV300: cách đăng nhập HIỆU LỰC theo từng tài khoản (đã suy từ dữ
        # liệu cũ khi chưa ghi) + hồ sơ đã chọn (không bí mật).
        "cach_dang_nhap": cach_dang_nhap_cua(ban_ghi),
        TRUONG_HO_SO: ho_so_cua(ban_ghi),
        **{bd: lay_tai_khoan_dnh_id(ban_ghi) for bd in BI_DANH_CU_TAI_KHOAN_DNH},
        # NV258: địa chỉ (CHE một phần — email/URL), kiểu bí mật + cờ «đã có»
        # bí mật. KHÔNG BAO GIỜ trả bí mật thô (bi_mat/mat_khau/totp_secret).
        # Bản ghi CŨ chưa có các trường này: dia_chi = "", kieu_bi_mat đọc
        # như "mat_khau".
        "dia_chi_che": che_dia_chi(ban_ghi.get("dia_chi", "") or ""),
        "kieu_bi_mat": ban_ghi.get("kieu_bi_mat", "") or "mat_khau",
        "co_bi_mat": bool(ban_ghi.get("bi_mat") or ban_ghi.get("mat_khau")),
        # NV224: MỌI đích dùng của bản ghi (tích lũy, không đè).
        "dung_cho": _dung_cho_hieu_luc(ban_ghi),
        # NV232: trạng thái TỪNG ĐƯỜNG (đã chuẩn hoá: het_han_muc quá mốc
        # đọc thành san_sang) — giao diện hiện theo từng đường.
        "trang_thai_duong": lay_trang_thai_duong(ban_ghi),
        "co_mat_khau": bool(ban_ghi.get("mat_khau")),
        "co_totp": bool(ban_ghi.get("totp_secret")),
        "trang_thai": ban_ghi.get("trang_thai", ""),
        "cap_nhat": ban_ghi.get("cap_nhat", 0),
        # NV197d: lượng dùng hôm nay/7 ngày + hạn mức thụ động («khong_biet» khi chưa có số liệu).
        **_tom_tat_dung(id_),
        # NV283: trạng thái đăng nhập thật + loại hiển thị (không bao giờ rỗng).
        "dang_nhap": dang_nhap_cong_khai(ban_ghi, ket_qua_dang_nhap),
        "loai_hien_thi": loai_hien_thi(ban_ghi),
    }


def _tom_tat_dung(id_: str) -> dict:
    """Tóm tắt lượng dùng/hạn mức cho ban_cong_khai — không bao giờ ném."""
    try:
        from app import luong_dung_tai_khoan as ldtk
        tt = ldtk.tom_tat(id_)
        return {"dung": tt["dung"], "han_muc": tt["han_muc"]}
    except Exception:
        return {"dung": {"hom_nay": 0, "7_ngay": 0}, "han_muc": "khong_biet"}


def luu_tai_khoan(email, mat_khau, totp_secret=None, nhan="",
                  trang_thai=None, id=None, module_id=None, nhom=None,
                  bac_goi=None, loai_tai_khoan=None, dich_dung=None, dang_nhap_bang=None,
                  tai_khoan_dnh_id=None, dung_cho=None,
                  dia_chi=None, bi_mat=None, kieu_bi_mat=None,
                  cach_dang_nhap=None, ho_so=None) -> dict:
    """Lưu mới hoặc cập nhật theo email hoặc id (trùng email → cập nhật, không trùng lặp).

    `trang_thai`: None → giữ nguyên cũ (mặc định bật); "" hoặc "tam_dung"
    → đặt mới (kiểm qua ``kiem_trang_thai``, giá trị khác → invalid_value).
    `module_id`/`nhom`/`bac_goi` (NV197c): None → giữ nguyên cũ; "" hoặc chuỗi
    hợp lệ → đặt mới. `nhom` do tầng route suy từ manifest module trước khi
    truyền vào — kho không tự suy.
    `loai_tai_khoan`/`dich_dung` (NV218): None → giữ nguyên cũ; "" hoặc giá trị
    trong bảng khai báo của đúng (nhóm, loại) → đặt mới.
    `dang_nhap_bang`/`tai_khoan_dnh_id` (NV223, đổi tên NV262): None → giữ
    nguyên cũ; kiểm chéo SAU khi hợp nhất: ``dang_nhap_bang`` ở chế độ qua
    tài khoản lưu (hằng ``DANG_NHAP_BANG_QUA_TAI_KHOAN_LUU``, giá trị đọc từ
    dữ liệu) mà thiếu id tài khoản đăng nhập hộ → ``invalid_value``
    (không lưu dở).
    `dung_cho` (NV224): danh sách MỌI đích dùng của bản ghi — None → giữ
    nguyên; truyền vào thì CỘNG THÊM (khử trùng, không đè mất đích cũ);
    `dich_dung` đặt mới cũng được cộng vào danh sách.
    `dia_chi` (NV258): địa chỉ của bản ghi — email với loại gmail/web, URL gốc
    với loại api (để trống = mặc định theo đích dùng; URL kiểm bằng bộ kiểm
    URL của lõi, chỉ http/https). None → giữ nguyên cũ; "" → xoá.
    `bi_mat`/`kieu_bi_mat` (NV258): bí mật + kiểu ∈ {mat_khau, khoa_api,
    token, cookie}. Đường cũ (chỉ truyền `mat_khau`) đọc như kiểu mat_khau —
    tương thích ngược. Kiểu khoa_api/token/cookie KHÔNG bắt buộc email
    (lưu được một khoá API đơn lẻ, id theo bí mật). `bi_mat=None` → giữ bí
    mật cũ (cập nhật không đổi khoá).
    `cach_dang_nhap`/`ho_so` (NV300): None → giữ nguyên cũ; "" hoặc
    giá trị hợp lệ → đặt mới. Chế độ hồ sơ KHÔNG bắt buộc mật khẩu (tái
    dùng hồ sơ đã đăng nhập) nhưng bắt buộc `ho_so`; thiếu → không
    lưu dở. Bản ghi cũ chưa có trường vẫn đọc được qua suy luận ở
    ``cach_dang_nhap_cua`` (không cần di chuyển dữ liệu).
    Trả bản công khai. Kho hỏng → ném ``LoiKhoTaiKhoan`` (không lưu dở).
    """
    totp = kiem_totp_secret(totp_secret)
    nhan_sach = kiem_nhan(nhan)
    # NV258: kiểu bí mật — None/"" → giữ nguyên cũ (bản ghi mới: "mat_khau").
    kieu_moi = kiem_kieu_bi_mat(kieu_bi_mat)
    with _khoa_tep():
        du_lieu = _doc()
        cu = None
        if id is not None:
            if isinstance(id, bool) or not isinstance(id, str):
                raise LoiKhoTaiKhoan("invalid_value")
            for k, ban_ghi_cu in du_lieu.items():
                if hmac.compare_digest(k, id):
                    cu = ban_ghi_cu
                    break
            if cu is None:
                raise LoiKhoTaiKhoan("khong_tim_thay")
            if not kieu_moi:
                kieu_moi = cu.get("kieu_bi_mat", "") or "mat_khau"
            # NV258: bản ghi không email — email None/"" (hoặc dạng che của
            # "") → giữ nguyên; có email mới khác email cũ → từ chối (định
            # danh không đổi khi cập nhật theo id, như đường cũ).
            email_cu = cu.get("email", "")
            if email is None or (
                    isinstance(email, str) and email == che_email(email_cu)):
                email_chuan = email_cu
            elif isinstance(email, str) and not email.strip() \
                    and not email_cu:
                email_chuan = ""
            else:
                email_chuan = chuan_hoa_email(email)
                if email_chuan != email_cu:
                    raise LoiKhoTaiKhoan("invalid_value")
            id_ = cu["id"]
            phan_vung_moi = _phan_vung_cua(cu)
        else:
            if not kieu_moi:
                kieu_moi = "mat_khau"
            # NV258: kiểu khoá API/token/cookie không bắt buộc email — id
            # theo bí mật (cùng khoá lưu lại → cập nhật, không trùng).
            email_tho = email.strip() if isinstance(email, str) else email
            mid_tim = kiem_module_id(module_id)
            nhom_tim = kiem_nhom(nhom) if nhom is not None else ""
            phan_vung_moi = ""
            if email_tho:
                email_chuan = chuan_hoa_email(email_tho)
                id_, phan_vung_moi = _chon_ban_ghi_theo_phan_vung(
                    du_lieu, email_chuan, nhom_tim, mid_tim)
            elif kieu_moi in ("khoa_api", "token", "cookie"):
                email_chuan = ""
                id_ = None  # chốt sau khi có bí mật
            else:
                # Đường cũ: email bắt buộc với kiểu mat_khau.
                email_chuan = chuan_hoa_email(email)
                id_, phan_vung_moi = _chon_ban_ghi_theo_phan_vung(
                    du_lieu, email_chuan, nhom_tim, mid_tim)
            cu = du_lieu.get(id_) if id_ else None

        # NV300: cách đăng nhập theo từng tài khoản — None → giữ nguyên cũ;
        # "" / giá trị hợp lệ → đặt mới. Kiểm chéo sau hợp nhất: hồ sơ mà
        # thiếu hồ sơ → không lưu dở (mẫu NV223).
        cach_moi = cu.get("cach_dang_nhap", "") if cu else ""
        if cach_dang_nhap is not None:
            cach_moi = kiem_cach_dang_nhap(cach_dang_nhap)
        ho_so_moi = cu.get(TRUONG_HO_SO, "") if cu else ""
        if ho_so is not None:
            ho_so_moi = kiem_ho_so(ho_so)
        if cach_moi == CACH_HO_SO and not ho_so_moi:
            raise LoiKhoTaiKhoan("invalid_value")
        # NV258: bí mật — bi_mat mới (đường mới) thắng; không truyền gì và
        # đang cập nhật → giữ bí mật cũ; đường cũ (mat_khau) luôn là mật khẩu.
        # NV300: bản ghi hồ sơ mới được phép không có mật khẩu (tái dùng hồ
        # sơ đã đăng nhập, không nhập mật khẩu).
        if bi_mat is not None:
            bi_mat_moi = kiem_bi_mat(bi_mat)
        elif mat_khau is not None:
            bi_mat_moi = kiem_mat_khau(mat_khau)
            kieu_moi = "mat_khau"
        elif cu:
            bi_mat_moi = cu.get("bi_mat") or cu.get("mat_khau", "")
        elif cach_moi == CACH_HO_SO:
            bi_mat_moi = ""
        else:
            raise LoiKhoTaiKhoan("invalid_value")
        if kieu_moi == "mat_khau":
            mat_khau_moi = bi_mat_moi
        else:
            # Kiểu khoá/token/cookie: trường mat_khau cũ để "" (chuỗi, _doc
            # vẫn duyệt); bí mật nằm ở bi_mat.
            mat_khau_moi = ""
        if id_ is None:
            id_ = ma_bi_mat(kieu_moi, bi_mat_moi)
            cu = du_lieu.get(id_)

        # Bảo toàn TOTP secret nếu không truyền trường totp_secret
        if totp_secret is None and cu:
            totp_cuoi = cu.get("totp_secret", "")
        else:
            totp_cuoi = totp or ""

        tt_moi = cu.get("trang_thai", "") if cu else ""
        if trang_thai is not None:
            tt_moi = kiem_trang_thai(trang_thai)

        # NV197c: None → giữ nguyên cũ; "" / chuỗi hợp lệ → đặt mới.
        module_moi = cu.get("module_id", "") if cu else ""
        if module_id is not None:
            module_moi = kiem_module_id(module_id)
        nhom_moi = cu.get("nhom", "") if cu else ""
        if nhom is not None:
            nhom_moi = kiem_nhom(nhom)
        # NV300: đổi/gắn provider mà cặp (email, provider) đã có bản ghi khác
        # → từ chối (không đè bản ghi của provider kia).
        if _xung_dot_phan_vung(du_lieu, email_chuan, nhom_moi, module_moi, id_):
            raise LoiKhoTaiKhoan("invalid_value")
        bac_goi_moi = cu.get("bac_goi", "") if cu else ""
        if bac_goi is not None:
            bac_goi_moi = kiem_bac_goi(bac_goi)

        # NV218: None → giữ nguyên cũ; "" / giá trị trong bảng → đặt mới.
        # Kiểm chéo với NHÓM MỚI (nhom_moi đã chốt ở trên). Đổi nhóm làm loại/
        # đích dùng cũ mất hiệu lực → xoá phân loại (không đoán loại mới).
        loai_moi = cu.get("loai_tai_khoan", "") if cu else ""
        if loai_tai_khoan is not None:
            loai_moi = kiem_loai_tai_khoan(loai_tai_khoan, nhom_moi)
        elif loai_moi and loai_moi not in LOAI_TAI_KHOAN_THEO_NHOM.get(nhom_moi, ()):
            loai_moi = ""
        dich_dung_moi = cu.get("dich_dung", "") if cu else ""
        if dich_dung is not None:
            dich_dung_moi = kiem_dich_dung(dich_dung, nhom_moi, loai_moi)
        elif dich_dung_moi and dich_dung_moi not in DICH_DUNG_THEO_NHOM_LOAI.get(
                (nhom_moi, loai_moi), ()):
            dich_dung_moi = ""
        # NV223: None → giữ nguyên cũ; kiểm chéo sau hợp nhất.
        dnb_moi = cu.get("dang_nhap_bang", "") if cu else ""
        if dang_nhap_bang is not None:
            dnb_moi = kiem_dang_nhap_bang(dang_nhap_bang)
        tk_dnh_moi = lay_tai_khoan_dnh_id(cu) if cu else ""
        if tai_khoan_dnh_id is not None:
            tk_dnh_moi = kiem_tai_khoan_dnh_id(tai_khoan_dnh_id)
        if dnb_moi == DANG_NHAP_BANG_QUA_TAI_KHOAN_LUU and not tk_dnh_moi:
            raise LoiKhoTaiKhoan("invalid_value")

        # NV224: dung_cho TÍCH LŨY — bắt đầu từ danh sách hiệu lực cũ, cộng
        # thêm các đích truyền vào (đã kiểm theo bảng của (nhóm, loại) MỚI),
        # cộng cả dich_dung vừa đặt; cuối cùng lọc theo bảng của (nhóm,
        # loại) mới như NV218 (đổi nhóm/loại làm đích cũ mất hiệu lực).
        dung_cho_moi = _dung_cho_hieu_luc(cu) if cu else []
        if dung_cho is not None:
            for d in kiem_dung_cho(dung_cho, nhom_moi, loai_moi):
                if d not in dung_cho_moi:
                    dung_cho_moi.append(d)
        if dich_dung_moi and dich_dung_moi not in dung_cho_moi:
            dung_cho_moi.append(dich_dung_moi)
        _cho_phep_dc = set(DICH_DUNG_THEO_NHOM_LOAI.get((nhom_moi, loai_moi), ()))
        dung_cho_moi = [d for d in dung_cho_moi if d in _cho_phep_dc]

        # NV232: trạng thái từng đường — giữ nguyên mục đã lưu còn hợp lệ;
        # đường thuộc (nhóm, loại) MỚI hoặc dung_cho MỚI mà chưa có mục thì
        # mặc định: đường trùng đích chính → san_sang, còn lại chua_lien_ket.
        # Đường không còn thuộc bản ghi (đổi nhóm/loại) bị loại khỏi bản đồ.
        tt_duong_moi: dict = {}
        if cu and isinstance(cu.get("trang_thai_duong"), dict):
            for d, muc in cu["trang_thai_duong"].items():
                if (isinstance(d, str) and isinstance(muc, dict)
                        and muc.get("trang_thai") in TRANG_THAI_DUONG_HOP_LE):
                    moc_cu = muc.get("moc_hoi_lai", 0)
                    tt_duong_moi[d] = {
                        "trang_thai": muc["trang_thai"],
                        "moc_hoi_lai": moc_cu if isinstance(moc_cu, int)
                        and not isinstance(moc_cu, bool) and moc_cu >= 0 else 0,
                    }
        _dich_ban_ghi_moi = list(
            DICH_DUNG_THEO_NHOM_LOAI.get((nhom_moi, loai_moi), ()))
        for d in dung_cho_moi:
            if d not in _dich_ban_ghi_moi:
                _dich_ban_ghi_moi.append(d)
        for d in _dich_ban_ghi_moi:
            if d not in tt_duong_moi:
                tt_duong_moi[d] = {
                    "trang_thai": "san_sang" if d == dich_dung_moi
                    else "chua_lien_ket",
                    "moc_hoi_lai": 0,
                }
        tt_duong_moi = {d: m for d, m in tt_duong_moi.items()
                        if d in _dich_ban_ghi_moi}
        # NV258: địa chỉ — None → giữ nguyên cũ; "" → xoá; có giá trị →
        # kiểm theo LOẠI MỚI (loai_moi đã chốt ở trên: api → URL qua bộ kiểm
        # của lõi, gmail/web → email).
        dia_chi_moi = cu.get("dia_chi", "") if cu else ""
        if dia_chi is not None:
            dia_chi_moi = kiem_dia_chi(dia_chi, loai_moi)
        ban_ghi = {
            "id": id_,
            "email": email_chuan,
            # NV300: phân vùng provider đặt lúc tạo (bất biến) — id = f(email, phân vùng).
            "phan_vung": phan_vung_moi,
            "nhan": nhan_sach,
            "mat_khau": mat_khau_moi,
            # NV258: bí mật + kiểu + địa chỉ. Bản ghi kiểu mat_khau giữ
            # mat_khau như cũ (tương thích ngược); kiểu khác để mat_khau "".
            "bi_mat": bi_mat_moi,
            "kieu_bi_mat": kieu_moi,
            "dia_chi": dia_chi_moi,
            "totp_secret": totp_cuoi,
            "trang_thai": tt_moi,
            "module_id": module_moi,
            "nhom": nhom_moi,
            "bac_goi": bac_goi_moi,
            "loai_tai_khoan": loai_moi,
            "dich_dung": dich_dung_moi,
            "dang_nhap_bang": dnb_moi,
            # NV262: luôn ghi tên mới; bản ghi cũ mang khoá cũ được chuyển
            # êm sang tên mới ở lần cập nhật (khoá cũ bị loại khỏi bản lưu).
            TRUONG_TAI_KHOAN_DNH_ID: tk_dnh_moi,
            # NV300: cách đăng nhập theo từng tài khoản + hồ sơ đã chọn.
            "cach_dang_nhap": cach_moi,
            TRUONG_HO_SO: ho_so_moi,
            "dung_cho": dung_cho_moi,
            "trang_thai_duong": tt_duong_moi,
            "cap_nhat": int(time.time()),
        }
        du_lieu[id_] = ban_ghi
        _ghi(du_lieu)

        # Nguyên tắc vòng đời: đổi thông tin đăng nhập ⇒ trạng thái thử lại về gốc
        thong_tin_doi = (
            cu is None
            or (cu.get("bi_mat") or cu.get("mat_khau", "")) != bi_mat_moi
            or cu.get("totp_secret", "") != totp_cuoi
        )
        if thong_tin_doi:
            tt = _doc_trang_thai()
            if id_ in tt:
                del tt[id_]
                _ghi_trang_thai(tt)
            from app import khoi_phuc_phien as kp
            try:
                kp.xoa_can_nguoi_theo_khoa(id_)
            except Exception as e:
                log.warning("luu-tai-khoan: xoá chốt khôi phục lỗi: %s", type(e).__name__)
    return ban_cong_khai(ban_ghi)


def liet_ke(*, hien_email: bool = False) -> list[dict]:
    """Liệt kê mọi tài khoản đã lưu (dạng công khai, không bí mật). ``hien_email``: xem ``ban_cong_khai``."""
    du_lieu = _doc()
    # NV283: đọc sổ phụ kết quả đăng nhập MỘT lần cho cả danh sách.
    ket_qua_map = _doc_ket_qua()
    ds = [ban_cong_khai(b, hien_email=hien_email,
                        ket_qua_dang_nhap=ket_qua_map.get(b.get("id", "")))
          for b in du_lieu.values()]
    ds.sort(key=lambda d: d["cap_nhat"], reverse=True)
    return ds


def dem_can_xu_ly(*, hien_email: bool = False) -> int:
    """Tổng «cần xử lý» (NV283 §2e): số tài khoản có ``dang_nhap`` ở trạng
    thái «can_xu_ly» (cần người / phiên hết hạn thật) hoặc «loi» — tức mọi
    tài khoản không dùng được ngay vì đăng nhập, để bảng «Cần xử lý» không
    phải tự đếm. Tạm dừng KHÔNG tính (giao diện tô riêng)."""
    # NB: brief §2e ghi «can_nguoi/that_bai/phien_het_han»; hợp đồng §3 gộp
    # chúng thành hai trạng thái công khai can_xu_ly + loi — đếm cả hai.
    try:
        ds = liet_ke(hien_email=hien_email)
    except LoiKhoTaiKhoan:
        return 0
    return sum(1 for b in ds
               if b.get("trang_thai") != TRANG_THAI_TAM_DUNG
               and b.get("dang_nhap", {}).get("trang_thai") in ("can_xu_ly", "loi"))


def gom_theo_nhom_loai(*, hien_email: bool = False) -> dict:
    """Gom tài khoản theo nhóm → loại (NV218, thiết kế chủ máy 21/10).

    Trả ``{nhom: {loai: {"tai_khoan": [...], "dang_dung": <id>|None}}}``.
    ``dang_dung`` = id tài khoản đang được chọn đầu trong (nhóm, loại):
    bỏ qua ``tam_dung`` và tài khoản đang hết hạn mức theo
    ``luong_dung_tai_khoan``; trong số còn lại ƯU TIÊN theo đích dùng —
    bảng ``THU_TU_UU_TIEN_DICH_DUNG`` (NV224: Codex trước web), hoà thì
    giữ thứ tự liệt kê. None khi không có tài khoản dùng được. Mỗi tài
    khoản mang thêm cờ ``dang_dung``. Nhóm là nhãn HIỆU LỰC (bản ghi cũ
    mang bí danh nhóm cũ được gom về nhóm hiện hành — NV224).
    """
    try:
        from app import luong_dung_tai_khoan as ldtk
    except Exception:
        ldtk = None
    gom: dict[str, dict[str, dict]] = {}
    for b in liet_ke(hien_email=hien_email):
        nhom = b.get("nhom") or ""
        loai = b.get("loai_tai_khoan") or ""
        muc = gom.setdefault(nhom, {}).setdefault(
            loai, {"tai_khoan": [], "dang_dung": None})
        muc["tai_khoan"].append(b)
    for g_nhom in gom.values():
        for muc in g_nhom.values():
            chon = None
            # NV224: xét theo thứ tự ưu tiên đích dùng trước (bảng khai
            # báo), ổn định theo thứ tự liệt kê khi hoà.
            thu_tu_xet = sorted(
                enumerate(muc["tai_khoan"]),
                key=lambda p: (_thu_tu_dich_dung(p[1].get("dich_dung")), p[0]))
            for _i, b in thu_tu_xet:
                if b.get("trang_thai") == TRANG_THAI_TAM_DUNG:
                    continue
                if ldtk is not None:
                    try:
                        if ldtk.con_het_han_muc(b["id"]):
                            continue
                    except Exception:
                        pass
                chon = b["id"]
                break
            muc["dang_dung"] = chon
            for b in muc["tai_khoan"]:
                b["dang_dung"] = (chon is not None and b["id"] == chon)
    return gom


def tat_ca_ban_ghi() -> list[dict]:
    """Mọi bản ghi NỘI BỘ (NV285: tính tổng quan/hạng cần email + module_id
    của mọi tài khoản trong một lần đọc — CHỈ dùng trong lõi, KHÔNG BAO
    GIỜ trả ra API; đường API dùng ``liet_ke``/``ban_cong_khai``)."""
    return list(_doc().values())


def tim_theo_id(id_) -> dict | None:
    """Tìm bản ghi nội bộ theo id (so bằng ``hmac.compare_digest``, chống IDOR)."""
    if isinstance(id_, bool) or not isinstance(id_, str):
        return None
    du_lieu = _doc()
    for k, ban_ghi in du_lieu.items():
        if hmac.compare_digest(k, id_):
            return ban_ghi
    return None


def tim_theo_email(email, module_id=None, nhom=None) -> dict | None:
    """Tìm bản ghi nội bộ theo email (đã chuẩn hoá) và provider (NV300).

    Có ``module_id``/``nhom``: bản ghi cùng provider (nhóm hoặc module); không
    có thì bản ghi CHƯA gắn provider; không có nữa thì bản ghi duy nhất mang
    email (cách cũ: tài khoản của module A đăng nhập qua module B). Email có ở
    nhiều provider mà không xác định được provider → ``None`` (không đoán,
    không đụng bản của provider khác)."""
    try:
        email_chuan = chuan_hoa_email(email)
    except LoiKhoTaiKhoan:
        return None
    du_lieu = _doc()
    cung = _cung_email(du_lieu, email_chuan)
    mid = module_id if isinstance(module_id, str) else ""
    nh = nhom if isinstance(nhom, str) else ""
    if mid or nh:
        for k in cung:
            if _khop_provider(du_lieu[k], nh, mid):
                return du_lieu[k]
        for k in cung:
            if not _co_provider(du_lieu[k]):
                return du_lieu[k]
    return du_lieu[cung[0]] if len(cung) == 1 else None


# ── Nhập tài khoản token từ dịch vụ khác (NV197e) ────────────────────────────
# Ý từ c2a (services/cpa_service.py CPAImportService + services/sub2api_service.py
# Sub2APIImportService @ d879b03, CHỈ ĐỌC): nhập chạy theo lô, từng mục lấy
# token rồi gọi add_accounts — kết quả từng mục: added/skipped/failed, lỗi
# từng mục không chặn cả lô. web2api: cùng kho TEN_KHO (không kho thứ hai),
# bản ghi loại "nhap" (token/cookie, không phải email+mật khẩu), khử trùng
# theo (nguon, dinh_danh), ghi NGUYÊN TỬ một lần dưới khoá kho.

#: Nguồn nhập cho phép — danh sách ĐÓNG (đúng các nguồn module đọc được),
#: không suy luận theo từ khoá.
NGUON_NHAP_CHO_PHEP = ("ninerouter", "sub2api", "cpa")
DOI_DAI_DINH_DANH_NHAP = 256
DOI_DAI_BI_MAT_NHAP = 4096


def ma_tai_khoan_nhap(nguon, dinh_danh) -> str:
    """ID ổn định cho tài khoản nhập: ``tk-`` + 16 hex SHA-256 của
    ``"nhap" + nguon + dinh_danh`` (phân tách bằng NUL để không lẫn)."""
    goc = "nhap\x00" + str(nguon or "") + "\x00" + str(dinh_danh or "")
    return _TIEN_TO_ID + hashlib.sha256(goc.encode("utf-8")).hexdigest()[:16]


def _kiem_nguon_nhap(nguon) -> str:
    if isinstance(nguon, bool) or not isinstance(nguon, str):
        raise LoiKhoTaiKhoan("nguon_khong_ho_tro")
    g = nguon.strip()
    if g not in NGUON_NHAP_CHO_PHEP:
        raise LoiKhoTaiKhoan("nguon_khong_ho_tro")
    return g


def _kiem_dinh_danh_nhap(dinh_danh) -> str:
    if isinstance(dinh_danh, bool) or not isinstance(dinh_danh, str):
        raise LoiKhoTaiKhoan("invalid_value")
    _kiem_ky_tu(dinh_danh, "dinh_danh")
    d = dinh_danh.strip()
    if not d or len(d) > DOI_DAI_DINH_DANH_NHAP:
        raise LoiKhoTaiKhoan("invalid_value")
    return d


def _kiem_bi_mat_nhap(bi_mat) -> str:
    if isinstance(bi_mat, bool) or not isinstance(bi_mat, str):
        raise LoiKhoTaiKhoan("invalid_value")
    _kiem_ky_tu(bi_mat, "bi_mat")
    b = bi_mat.strip()
    if not b or len(b) > DOI_DAI_BI_MAT_NHAP:
        raise LoiKhoTaiKhoan("invalid_value")
    return b


def nhap_nhieu_tai_khoan(danh_sach: list) -> list:
    """Ghi NGUYÊN TỬ một lô tài khoản nhập vào cùng kho.

    Mỗi mục: dict {"nguon", "dinh_danh", "bi_mat", "email"|None, "nhan"|""}.
    Trả list kết quả từng mục {"ket_qua": "da_them"|"trung"|"loi", "loi"?: mã}.
    Trùng (nguon, dinh_danh) → "trung", KHÔNG ghi đè bí mật cũ. Toàn bộ lô
    đọc-sửa-ghi MỘT lần dưới khoá kho, một lần `_ghi` → kho hỏng giữa chừng
    thì không có gì được ghi (không nửa vời).
    """
    with _khoa_tep():
        du_lieu = _doc()
        da_thay = set()
        ket_qua = []
        for muc in danh_sach:
            try:
                nguon = _kiem_nguon_nhap(muc.get("nguon"))
                dinh_danh = _kiem_dinh_danh_nhap(muc.get("dinh_danh"))
                bi_mat = _kiem_bi_mat_nhap(muc.get("bi_mat"))
                email_tho = muc.get("email")
                email_chuan = chuan_hoa_email(email_tho) if email_tho else ""
                nhan_sach = kiem_nhan(muc.get("nhan") or "")
            except LoiKhoTaiKhoan as e:
                ket_qua.append({"ket_qua": "loi", "loi": e.ma})
                continue
            id_ = ma_tai_khoan_nhap(nguon, dinh_danh)
            if id_ in du_lieu or id_ in da_thay:
                ket_qua.append({"ket_qua": "trung"})
                continue
            du_lieu[id_] = {
                "id": id_,
                "loai": "nhap",
                "nguon": nguon,
                "dinh_danh": dinh_danh,
                "email": email_chuan,
                "nhan": nhan_sach,
                "bi_mat": bi_mat,
                "trang_thai": "",
                "cap_nhat": int(time.time()),
            }
            da_thay.add(id_)
            ket_qua.append({"ket_qua": "da_them"})
        if da_thay:
            _ghi(du_lieu)
    return ket_qua


def xoa_tai_khoan(id_) -> bool:
    """Xoá tài khoản theo id. Không có → False (người gọi đổi thành 404)."""
    if isinstance(id_, bool) or not isinstance(id_, str):
        return False
    with _khoa_tep():
        du_lieu = _doc()
        muc_tieu = None
        for k in du_lieu:
            if hmac.compare_digest(k, id_):
                muc_tieu = k
                break
        if muc_tieu is None:
            return False
        ban_ghi_cu = du_lieu[muc_tieu]
        del du_lieu[muc_tieu]
        _ghi(du_lieu)
        # Nguyên tắc vòng đời: tài khoản xoá ⇒ trạng thái thử lại bị xoá theo
        tt = _doc_trang_thai()
        if muc_tieu in tt:
            del tt[muc_tieu]
            _ghi_trang_thai(tt)
        from app import khoi_phuc_phien as kp
        try:
            kp.xoa_can_nguoi_theo_khoa(muc_tieu)
        except Exception as e:
            log.warning("xoa-tai-khoan: xoá chốt khôi phục lỗi: %s", type(e).__name__)
        # NV283: kết quả đăng nhập xoá theo (không để lại chấm màu của
        # tài khoản đã mất).
        xoa_ket_qua_dang_nhap(muc_tieu)
    return True


def dat_tam_dung(id_, tam_dung: bool) -> dict | None:
    """Đặt/gỡ cờ tạm dừng theo id, ghi nguyên tử dưới khoá kho (NV197b).

    ``tam_dung=True`` → ``trang_thai="tam_dung"``; False → "" (đang dùng).
    Tra cứu bằng ``hmac.compare_digest`` như mọi nơi khác (chống IDOR dò id).
    Trả bản công khai; không có → None (người gọi đổi thành 404).
    Đổi trạng thái KHÔNG reset trạng thái thử lại (không phải đổi bí mật).
    """
    if not isinstance(tam_dung, bool):
        raise LoiKhoTaiKhoan("invalid_value")
    if isinstance(id_, bool) or not isinstance(id_, str):
        return None
    with _khoa_tep():
        du_lieu = _doc()
        muc_tieu = None
        for k in du_lieu:
            if hmac.compare_digest(k, id_):
                muc_tieu = k
                break
        if muc_tieu is None:
            return None
        ban_ghi = du_lieu[muc_tieu]
        ban_ghi["trang_thai"] = TRANG_THAI_TAM_DUNG if tam_dung else ""
        ban_ghi["cap_nhat"] = int(time.time())
        _ghi(du_lieu)
        return ban_cong_khai(ban_ghi)


def da_tam_dung(id_) -> bool:
    """Tài khoản có đang tạm dừng không (id lạ → False)."""
    ban_ghi = tim_theo_id(id_)
    return bool(ban_ghi) and ban_ghi.get("trang_thai") == TRANG_THAI_TAM_DUNG


def dat_module(id_, module_id, nhom) -> dict | None:
    """Ghi nhận module sở hữu tài khoản (NV197c) — gọi sau ĐĂNG NHẬP THÀNH CÔNG.

    `module_id`/`nhom` đã được kiểm ở tầng route (module đã cài, `nhom` suy từ
    ``manifest.nhom.id``). Ghi nguyên tử dưới khoá kho; bản ghi nhập (loại
    "nhap") giữ nhóm theo nguồn nhập, không ghi đè. Trả bản công khai;
    id lạ → None.
    """
    mid = kiem_module_id(module_id)
    nh = kiem_nhom(nhom)
    if isinstance(id_, bool) or not isinstance(id_, str):
        return None
    with _khoa_tep():
        du_lieu = _doc()
        muc_tieu = None
        for k in du_lieu:
            if hmac.compare_digest(k, id_):
                muc_tieu = k
                break
        if muc_tieu is None:
            return None
        ban_ghi = du_lieu[muc_tieu]
        if ban_ghi.get("loai") == "nhap":
            return ban_cong_khai(ban_ghi)
        # NV300: provider đó đã có bản ghi khác cùng email → không đè.
        if _xung_dot_phan_vung(du_lieu, ban_ghi.get("email", ""), nh, mid, muc_tieu):
            raise LoiKhoTaiKhoan("invalid_value")
        ban_ghi["module_id"] = mid
        ban_ghi["nhom"] = nh
        ban_ghi["cap_nhat"] = int(time.time())
        _ghi(du_lieu)
        return ban_cong_khai(ban_ghi)


def lay_bi_mat_dang_nhap(id_: str) -> tuple[BiMatTam, BiMatTotp | None] | None:
    """Lấy bí mật đăng nhập dưới dạng ``BiMatTam``/``BiMatTotp`` (nội bộ).

    Chỉ dùng cho đường «đăng nhập bằng tài khoản đã lưu» và tự đăng nhập lại.
    Người gọi phải ``xoa()`` sau khi dùng xong.
    """
    ban_ghi = tim_theo_id(id_)
    if ban_ghi is None:
        return None
    # NV258: bí mật nằm ở bi_mat (bản ghi mới) hoặc mat_khau (bản ghi CŨ
    # chưa có trường bi_mat — đọc như kiểu mat_khau, tương thích ngược).
    bi_mat_tho = ban_ghi.get("bi_mat") or ban_ghi.get("mat_khau") or ""
    if not bi_mat_tho:
        return None
    mat_khau = BiMatTam(bi_mat_tho)
    totp = None
    if ban_ghi.get("totp_secret"):
        totp = BiMatTotp(ban_ghi["totp_secret"])
    return mat_khau, totp


# ── Công tắc «tự đăng nhập lại» ──────────────────────────────────────────────

def tu_dang_nhap_lai_bat() -> bool:
    """Công tắc tự đăng nhập lại khi phiên hết hạn. Mặc định BẬT."""
    try:
        du_lieu = kho.doc_bi_mat(TEN_CONG_TAC)
    except Exception:
        return True
    if not isinstance(du_lieu, dict) or "bat" not in du_lieu:
        return True
    return bool(du_lieu["bat"])


def dat_tu_dang_nhap_lai(bat: bool) -> bool:
    """Đặt công tắc tự đăng nhập lại. Trả trạng thái mới."""
    if not isinstance(bat, bool):
        raise LoiKhoTaiKhoan("invalid_value")
    kho.ghi_bi_mat(TEN_CONG_TAC, {"bat": bat, "cap_nhat": int(time.time())})
    return bat


def gian_cach_giay() -> float:
    """Giãn cách giữa hai lần tự đăng nhập lại (giây)."""
    try:
        return max(0.0, float(os.environ.get("WEB2API_DANG_NHAP_GIAN_CACH_GIAY", "300")))
    except (TypeError, ValueError):
        return 300.0


def _con_het_han_muc(id_: str) -> int:
    """Epoch «hết hạn mức tới» còn hiệu lực, 0 nếu hết/không có (NV197d). Không bao giờ ném."""
    try:
        from app import luong_dung_tai_khoan as ldtk
        return ldtk.con_het_han_muc(id_)
    except Exception:
        return 0


def _doc_trang_thai() -> dict:
    try:
        du_lieu = kho.doc_bi_mat(TEN_TRANG_THAI)
    except Exception:
        return {}
    return du_lieu if isinstance(du_lieu, dict) else {}


def _ghi_trang_thai(du_lieu: dict) -> None:
    kho.ghi_bi_mat(TEN_TRANG_THAI, du_lieu)


def _nhap_ngan_sach_cu(module_id: str, id_: str) -> None:
    """Chuyển bộ đếm cũ vào chốt chung đúng một lần, dưới khóa kho."""
    from app import khoi_phuc_phien as kp

    with _khoa_tep():
        cac_tt = _doc_trang_thai()
        tt = cac_tt.get(id_, {})
        if tt and tt.get("chot_chung") is not True:
            cu = tt.get("hong_lien_tiep")
            if type(cu) is int and cu > 0:
                chung = kp.lay_trang_thai(module_id, id_)["hong_b_lien_tiep"]
                kp._cap_nhat(module_id, id_, hong_b_lien_tiep=chung + cu)
            tt["chot_chung"] = True
            _ghi_trang_thai(cac_tt)


async def thu_dang_nhap_lai(*, module, module_id: str, dinh_danh: str,
                              dang_chay: dict | None = None) -> dict:
    """Tự đăng nhập lại bằng tài khoản đã lưu (NV144 §4).

    NV309-a: `dang_chay` — lõi cấp controller trước khi gọi (ho_so của bản
    ghi → workspace mới theo email); None → giữ hành vi cũ (module nhận
    None → can_nguoi mà chưa từng mở trình duyệt, SAI S1).

    `dinh_danh` là email của phiên cần khôi phục. Trả dict:
    - `{"thu": False, "ly_do": "da_tat"}` — công tắc đang TẮT.
    - `{"thu": False, "ly_do": "khong_co_tai_khoan"}` — không có tài khoản
      đã lưu khớp email (hoặc thiếu mật khẩu).
    - `{"thu": False, "ly_do": "tam_dung"}` — tài khoản đã tạm dừng (NV197b):
      bị BỎ QUA, không chạm bí mật, không gọi module; lỗi rõ ràng để tầng trên
      biết không còn tài khoản khả dụng.
    - `{"thu": False, "ly_do": "het_han_muc"}` — tài khoản hết hạn mức tới một
      giờ nào đó (NV197d): bị BỎ QUA đúng đến lúc đặt lại, không chạm bí mật.
    - `{"thu": False, "ly_do": "hong_2_lien_tiep"}` — đã hỏng 2 liên tiếp,
      dừng hẳn.
    - `{"thu": False, "ly_do": "gian_cach"}` — chưa hết giãn cách
      `WEB2API_DANG_NHAP_GIAN_CACH_GIAY` từ lần thử trước.
    - `{"thu": False, "ly_do": "khong_co_dang_nhap"}` — module không có hàm
      `dang_nhap` theo hợp đồng chung.
    - `{"thu": True, "thanh_cong": bool}` — đã thử gọi module.

    Chỉ gọi khi module báo phiên hết hạn/đăng nhập hỏng. Luồng: công tắc BẬT
    → tìm tài khoản đã lưu khớp email → giãn cách → dừng khi hỏng 2 liên
    tiếp → gọi `module.dang_nhap(dong)` với `BiMatTam`/`BiMatTotp` (hợp đồng
    chung, CHỈ GỌI, không sửa module). Bí mật được xoá khỏi bộ nhớ ngay sau
    lượt gọi.
    """
    if not tu_dang_nhap_lai_bat():
        return {"thu": False, "ly_do": "da_tat"}
    email = dinh_danh if isinstance(dinh_danh, str) else ""
    nhom_phien = ((getattr(module, "manifest", None) or {}).get("nhom") or {}).get("id") \
        if isinstance((getattr(module, "manifest", None) or {}).get("nhom"), dict) else None
    ban_ghi = tim_theo_email(email, module_id, nhom_phien) if email else None
    if ban_ghi is None or not ban_ghi.get("mat_khau"):
        return {"thu": False, "ly_do": "khong_co_tai_khoan"}
    if ban_ghi.get("trang_thai") == TRANG_THAI_TAM_DUNG:
        # NV197b: tài khoản tạm dừng bị BỎ QUA khi chọn — không chạm bí mật,
        # không gọi module.dang_nhap; lỗi rõ ràng, không âm thầm dùng.
        return {"thu": False, "ly_do": "tam_dung"}
    id_ = ban_ghi["id"]
    if _con_het_han_muc(id_):
        # NV197d: tài khoản hết hạn mức tới một giờ nào đó bị BỎ QUA đúng đến lúc
        # đặt lại — không chạm bí mật, không gọi module; lõi chọn tài khoản khác.
        return {"thu": False, "ly_do": "het_han_muc"}
    from app import khoi_phuc_phien as kp
    with kp.giu_luot(module_id, id_, module=module, ban_ghi=ban_ghi) as ly_do:
        if ly_do:
            return {"thu": False, "ly_do": (
                "hong_2_lien_tiep" if ly_do == "ngung_sau_hai_loi" else ly_do)}
        return await _thu_dang_nhap_lai_co_luot(
            module, module_id, ban_ghi, dang_chay)


async def _thu_dang_nhap_lai_co_luot(module, module_id, ban_ghi, dang_chay):
    from app import khoi_phuc_phien as kp
    id_ = ban_ghi["id"]
    email = ban_ghi["email"]
    cap_nhat_dau = ban_ghi.get("cap_nhat", 0)
    bi_mat_dau = (
        ban_ghi.get("bi_mat") or ban_ghi.get("mat_khau", ""),
        ban_ghi.get("totp_secret", ""),
    )
    bay_gio = time.time()
    tt = _doc_trang_thai().get(id_, {})
    lan_cuoi = float(tt.get("lan_cuoi", 0.0))
    if lan_cuoi > 0 and bay_gio - lan_cuoi < gian_cach_giay():
        return {"thu": False, "ly_do": "gian_cach"}

    dang_nhap = getattr(module, "dang_nhap", None)
    if not callable(dang_nhap):
        return {"thu": False, "ly_do": "khong_co_dang_nhap"}
    bi_mat = lay_bi_mat_dang_nhap(id_)
    if bi_mat is None:
        return {"thu": False, "ly_do": "khong_co_tai_khoan"}
    mat_khau, totp = bi_mat
    dong = DongDaTach(dong=0, email=ban_ghi["email"], loai="mat_khau",
                      mat_khau=mat_khau, totp=totp)
    gan_cach_dang_nhap(dong, ban_ghi)
    # NV309-a: lõi cấp controller trước khi gọi (SAI S1). Không có dang_chay
    # → giữ hành vi cũ. Thứ tự hồ sơ: ho_so của bản ghi → workspace mới
    # theo email (đường này luôn là mat_khau nên tạo mới được).
    td = None
    hs_moi = ""
    da_tao = False
    thanh_cong = False
    ma_loi = ""
    kq = None
    try:
        if dang_chay is not None:
            td, hs_moi, da_tao = await kp.lay_trinh_duyet_cho_tai_khoan(
                dang_chay, ho_so=ho_so_cua(ban_ghi), email=ban_ghi["email"],
                module=(module if callable(getattr(module, "quy_tac_tin_hieu", None))
                        else None))
        nhan_td = False
        if td is not None:
            try:
                nhan_td = "trinh_duyet" in inspect.signature(dang_nhap).parameters
            except (TypeError, ValueError):
                nhan_td = False
        if nhan_td:
            async with kp.phien_dieu_khien_that(td):
                kq = await dang_nhap(dong, trinh_duyet=td)
        else:
            kq = await dang_nhap(dong)
        thanh_cong = bool(getattr(kq, "thanh_cong", False))
        ma_loi = getattr(kq, "ma_loi", "") or ""
        # NV283: tự đăng nhập lại cũng ghi kết quả thật qua hàm bọc chung
        # (đúng một lần cho lượt này; lỗi ghi chỉ log, không hỏng kết quả).
        ghi_ket_qua_dang_nhap_tu_ket_qua(id_, kq)
    except Exception as e:
        log.warning("tu-dang-nhap-lai: %s lỗi: %s", che_email(email), type(e).__name__)
        thanh_cong = False
        ma_loi = "loi_module"
        ghi_ket_qua_dang_nhap_tu_ket_qua(
            id_, {"thanh_cong": False, "ma_loi": "loi_module"})
    finally:
        dong.xoa_bi_mat()
        if td is not None:
            try:
                await td.dong()
            except Exception as e:
                log.warning("tu-dang-nhap-lai: đóng controller lỗi: %s",
                            type(e).__name__)
        # Workspace MỚI tạo chỉ đóng khi lượt kết thúc ở trạng thái cuối;
        # can_nguoi → giữ lại để người hoàn tất bằng tay.
        if da_tao and (thanh_cong or ma_loi != "can_nguoi"):
            await kp.dong_workspace_moi(dang_chay, hs_moi)
    # Ghi trạng thái cuối DƯỚI KHOÁ KHO, đọc lại bản ghi trước: trong lúc
    # lượt thử đang chạy (await ở trên), quản trị có thể đã đổi thông tin
    # (reset xoá trạng thái) hoặc xoá hẳn tài khoản. Chỉ ghi ngân sách khi
    # thông tin đăng nhập (mật khẩu/TOTP) KHÔNG đổi; đổi mật khẩu thì trạng
    # thái của cấu hình cũ không được hồi sinh chặn oan mật khẩu mới.
    with _khoa_tep():
        try:
            ban_ghi_moi = _doc().get(id_)
        except LoiKhoTaiKhoan:
            ban_ghi_moi = None
        if ban_ghi_moi is not None:
            bi_mat_moi = (
                ban_ghi_moi.get("bi_mat") or ban_ghi_moi.get("mat_khau", ""),
                ban_ghi_moi.get("totp_secret", ""),
            )
            if bi_mat_moi == bi_mat_dau and kq is not None:
                kp.ghi_ket_qua_dang_nhap(module_id, id_, kq)
        if ban_ghi_moi is not None and ban_ghi_moi.get("cap_nhat", 0) == cap_nhat_dau:
            tt_moi = _doc_trang_thai()
            tt_moi[id_] = {
                "hong_lien_tiep": kp.lay_trang_thai(module_id, id_)["hong_b_lien_tiep"],
                "lan_cuoi": bay_gio,
                "chot_chung": True,
            }
            _ghi_trang_thai(tt_moi)
    log.info("tu-dang-nhap-lai: %s %s", che_email(email),
             "xong" if thanh_cong else "hỏng")
    return {"thu": True, "thanh_cong": thanh_cong}


def email_cua_phien(module, khoa: str) -> str:
    """Email của phiên (module_id, khoa) qua đối chiếu sở hữu ở lõi; không có → ""."""
    try:
        from app import khoi_phuc_phien as kp
        ban_ghi = kp.danh_tinh_cua(module, khoa)
        if isinstance(ban_ghi, dict) and isinstance(ban_ghi.get("email"), str):
            return ban_ghi["email"]
    except Exception as e:
        log.warning("tu-dang-nhap-lai: không lấy được email phiên: %s",
                    type(e).__name__)
    return ""
