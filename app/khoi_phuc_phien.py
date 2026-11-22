"""Bộ máy khôi phục phiên/tài khoản nhiều tầng (NV88).

Khi một tài khoản hỏng, lõi thử theo thứ tự rẻ → đắt, mỗi tầng là một khả năng
tuỳ chọn do MODULE triển khai (lõi không chứa tên nhà cung cấp nào):

  (a) ``lam_moi_phien(khoa)`` — làm mới phiên/token bằng cookie đang có;
  (b) ``dang_nhap_tu_dong(tai_khoan, trinh_duyet)`` — đăng nhập lại tự động bằng
      mật khẩu đã lưu; HAI lần hỏng liên tiếp → ngừng tự đăng nhập tài khoản đó
      (tránh bị khoá), cần người bấm tiếp;
  (c) ``tai_khoan_ke(khoa)`` — chuyển sang tài khoản/khoá kế khoẻ;
  (d) ``can_nguoi`` — hết cách: thông báo tiếng Việt + mở noVNC đúng workspace.

Tín hiệu «cần người» (CAPTCHA / 2FA / xác minh thiết bị) do MODULE phát hiện và
báo qua ``can_nguoi=True`` — lõi không dò chữ, không cố vượt, không xây bộ né
phát hiện bot. Gặp ở tầng nào thì dừng tài khoản đó ngay ở tầng đó.

An toàn bí mật: mật khẩu chỉ tồn tại trong `BiMatTam`, bị xoá khỏi bộ nhớ ngay
sau khi tầng (b) dùng xong (kể cả khi lỗi); không log, không trả trong kết quả,
không vào nhật ký. Trạng thái khôi phục lưu ở
`<WEB2API_DATA>/bi_mat/khoi_phuc_phien.json` (0600).
"""

from __future__ import annotations

import abc
import asyncio
import contextlib
import fcntl
import hashlib
import logging
import math
import os
import re
import threading
import time
import uuid
from dataclasses import dataclass, field, replace
from datetime import datetime, timezone
from pathlib import Path
from typing import Any, Literal

from app import kho, nhat_ky
from app import danh_tinh as danh_tinh_mod
from app.tai_khoan_hang_loat import BiMatTam, phan_loai_loi

log = logging.getLogger("web2api.khoi_phuc_phien")

#: Các tầng khôi phục, rẻ → đắt.
TANG_A = "a"
TANG_B = "b"
TANG_C = "c"
TANG_D = "d"

#: Mã «cần người» — tín hiệu xuyên tầng: module gặp CAPTCHA/2FA/xác minh thiết bị
#: thì báo can_nguoi=True (kèm ma_loi này để batch runner cũng hiểu).
MA_CAN_NGUOI = "can_nguoi"

#: Chốt dừng: ngần này lần hỏng LIÊN TIẾP ở tầng (b) thì ngừng tự đăng nhập
#: tài khoản đó (tránh bị nhà cung cấp khoá tài khoản).
HONG_B_TOI_DA = 2

#: Chặn trên bền cho các lượt rơi xuống tầng (d) «không khôi phục được tự động»
#: (kể cả khi tầng (b) bị bỏ qua hoặc lỗi hạ tầng không đốt ngân sách b).
HONG_D_TOI_DA = 2

#: Khuôn mã hồ sơ trình duyệt: THỐNG NHẤT ở app/danh_tinh.MAU_HO_SO_TRINH_DUYET
#: (hex 16–64, do novnc.sinh_ho_so_id sinh). Mọi nơi khác dùng chung, không
#: định nghĩa riêng (NV94-d: từng có 3 regex khác nhau ở 3 file).
MAU_HO_SO_TRINH_DUYET = danh_tinh_mod.MAU_HO_SO_TRINH_DUYET

#: noVNC cũ (người mở tay): workspace "<module>-<hex>" giữ nguyên khuôn
#: rộng để tương thích ngược (NV94-d: chỉ đường điều khiển thật mới
#: bắt buộc hex thuần của danh tính).
_MAU_ID_WORKSPACE_NOVNC = re.compile(r"[A-Za-z0-9][A-Za-z0-9_-]{0,63}")

#: Khoá tài khoản trong API: mờ (opaque), không chứa bí mật, không dấu gạch chéo.
_MAU_KHOA = re.compile(r"[A-Za-z0-9][A-Za-z0-9_-]{0,63}")

_TEN_KHO_TRANG_THAI = "khoi_phuc_phien"
_PHIEN_BAN_TRANG_THAI = 1
_HUONG_DAN_CAN_NGUOI = "Hãy mở noVNC để đăng nhập tay rồi bấm «Đã xử lý xong»."
_HUONG_DAN_TINH_HUONG = {
    "ho_so_dang_mo": "Hồ sơ trình duyệt đang mở. Hãy đóng hồ sơ (giữ phiên) rồi thử lại.",
    "ho_so_khong_con": "Hồ sơ trình duyệt không còn khả dụng. Hãy tái dùng hồ sơ hoặc đăng nhập lại, rồi bấm «Đã xử lý xong».",
    "anh_xa_thieu": "Hãy gắn danh tính với đúng hồ sơ và tài khoản trong Khu tài khoản, rồi thử lại.",
    "cau_hinh_thieu": "Hãy cấu hình dịch vụ trình duyệt cho hồ sơ đã gắn, hoặc đăng nhập tay.",
}
_CAC_TANG_TRANG_THAI = frozenset((TANG_A, TANG_B, TANG_C, TANG_D))
_MA_LY_DO_MAC_DINH = "khong_tu_khoi_phuc_duoc"
_MA_LY_DO_CHO_PHEP = {
    "can_nguoi": MA_CAN_NGUOI,
    "man_hinh_can_nguoi": "gặp màn hình cần người xử lý",
    "thu_thach_truy_cap": "gặp thử thách truy cập cần người xử lý",
    _MA_LY_DO_MAC_DINH: "không khôi phục được tự động",
}
_HUONG_DAN_T2_XAC_MINH = "Mở noVNC xử lý bước xác minh rồi bấm «Kiểm tra lại»."
_CAC_LUOT_T2_CHO_PHEP = frozenset((
    "T0-kiem-phien", "T1-kiem-lai-1", "T1-kiem-lai-2",
    "T2-dang-nhap-lai", "T3-kiem-lai-1", "T3-kiem-lai-2",
))
_TANG_BO_QUA_CHO_PHEP = frozenset((
    "dừng sau tín hiệu cần người ở tầng (a)",
    "dừng sau tín hiệu cần người ở tầng (b)",
    "dừng do thử thách cần người xử lý trước khi đăng nhập tự động",
    "đã đạt ngưỡng dừng sau các lần đăng nhập tự động hỏng",
    "không bật dùng mật khẩu đã lưu",
    "không có mật khẩu để đăng nhập tự động",
    "không giành được trình duyệt; đăng nhập tự động chưa chạy",
    "không đọc được mật khẩu đã lưu",
    "chưa lưu mật khẩu; hãy lưu mật khẩu ở Khu tài khoản hoặc đăng nhập tay",
    "module không cung cấp mật khẩu đã lưu",
    "module không hỗ trợ đăng nhập tự động",
    "module không hỗ trợ chuyển sang tài khoản kế",
    "module không hỗ trợ làm mới phiên",
    "module không trả mật khẩu lưu theo kiểu an toàn",
    "chưa gắn đúng danh tính và hồ sơ trình duyệt của tài khoản",
    "chưa cấu hình được bộ điều khiển cho hồ sơ đã gắn",
    "tầng (a) thành công nên không cần chạy tiếp",
    "tầng (b) thành công nên không cần chạy tiếp",
    "tầng (c) thành công nên không cần chạy tiếp",
))
_KET_QUA_TANG_CHO_PHEP = frozenset((
    "cần người xử lý",
    "cần người xử lý trước khi đăng nhập tự động",
    "đã chuyển sang tài khoản kế",
    "không còn tài khoản kế khả dụng",
    "không thành công",
    "không tra cứu được tài khoản kế",
    "tài khoản kế trả về mã không hợp lệ",
    "thành công",
))

# Hợp đồng quan sát G2: các mã này là tín hiệu của lõi, không phải văn bản
# module. Giá trị lạ bị đổi thành mã trung lập ở biên module.
NguonLoi = Literal[
    "nha_cung_cap", "dich_vu_phu", "cau_hinh", "mang", "parser",
    "dieu_phoi", "khong_xac_dinh",
]
NguyenNhan = Literal[
    "thanh_cong", "phien_bi_tu_choi", "loi_mang", "loi_may_chu",
    "sai_cau_truc", "thieu_mat_khau", "thieu_email",
    "anh_xa_thieu", "cau_hinh_thieu", "loi_dich_vu",
    "ho_so_dang_mo", "ho_so_khong_con", "het_tai_khoan",
    "ngung_sau_hai_loi", "thu_thach", "can_nguoi",
    "khong_ho_tro", "tang_truoc_ok", "het_duong",
    "khong_co_khoa", "dang_nghi", "chua_xet", "khong_the_kiem_tra",
    "truy_cap_bi_tu_choi", "dich_vu_tu_choi", "dang_chay",
    "khong_xac_dinh",
]
_NGUON_LOI_CHO_PHEP = frozenset(NguonLoi.__args__)
_NGUYEN_NHAN_CHO_PHEP = frozenset(NguyenNhan.__args__)
_TRANG_THAI_BAN_GHI = frozenset(("da_chay", "bo_qua"))
_KET_QUA_BAN_GHI = frozenset(("thanh_cong", "that_bai", "bo_qua", "can_nguoi"))
_MA_LOI_BAN_GHI = frozenset((
    "", "thanh_cong", "bo_qua", "can_nguoi", "sai_chung_thuc", "bi_cam",
    "khong_tim_thay", "han_muc", "yeu_cau_sai", "loi_may_chu", "loi_mang",
    "loi_khong_ro", "het_han", "khoa_khong_co", "loi_module", "sai_mat_khau",
    "thieu_mat_khau", "trinh_duyet_none", "trinh_duyet_ban", "captcha_hoan",
    "khong_lay_phien", "het_tai_khoan", "loi_dich_vu",
    "cau_hinh_thieu", "ngung_sau_hai_loi", "phien_bi_tu_choi",
    "anh_xa_thieu", "ho_so_dang_mo", "ho_so_khong_con", "het_tran_thu",
))
_MAU_LUOT_ID = re.compile(r"[0-9a-f]{8}(?:\.[0-9a-f]{8}){3}")
_MAU_LUC = re.compile(r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d{3})?Z")


def _luc_utc() -> str:
    return datetime.now(timezone.utc).isoformat(timespec="milliseconds").replace(
        "+00:00", "Z")


def _tao_luot_id() -> str:
    raw = uuid.uuid4().hex
    # Dấu chấm giữ định danh lượt vô nghĩa với bí mật khi qua bộ che chuỗi
    # chung của nhật ký, nhưng vẫn là mã ổn định để nối bốn sự kiện.
    return ".".join(raw[i:i + 8] for i in range(0, 32, 8))


def _nguon_loi_an_toan(gia_tri: Any, mac_dinh: NguonLoi = "khong_xac_dinh") -> NguonLoi:
    return gia_tri if type(gia_tri) is str and gia_tri in _NGUON_LOI_CHO_PHEP else mac_dinh


def _nguyen_nhan_an_toan(
        gia_tri: Any,
        mac_dinh: NguyenNhan = "khong_xac_dinh") -> NguyenNhan:
    return gia_tri if type(gia_tri) is str and gia_tri in _NGUYEN_NHAN_CHO_PHEP else mac_dinh


def _ma_loi_ban_ghi_an_toan(gia_tri: Any, mac_dinh: str = "loi_khong_ro") -> str:
    return gia_tri if type(gia_tri) is str and gia_tri in _MA_LOI_BAN_GHI else mac_dinh


def _luot_id_an_toan(gia_tri: Any) -> str:
    return gia_tri if type(gia_tri) is str and _MAU_LUOT_ID.fullmatch(gia_tri) else ""


def _chuan_hoa_ban_ghi(gia_tri: Any) -> dict | None:
    if not isinstance(gia_tri, dict):
        return None
    tang = gia_tri.get("tang")
    trang_thai = gia_tri.get("trang_thai")
    ket_qua = gia_tri.get("ket_qua")
    luc = gia_tri.get("luc")
    if (not isinstance(tang, str) or tang not in _CAC_TANG_TRANG_THAI
            or not isinstance(trang_thai, str) or trang_thai not in _TRANG_THAI_BAN_GHI
            or not isinstance(ket_qua, str) or ket_qua not in _KET_QUA_BAN_GHI
            or not isinstance(luc, str)
            or not _MAU_LUC.fullmatch(luc)):
        return None
    ms = gia_tri.get("ms")
    if isinstance(ms, bool) or not isinstance(ms, (int, float)) \
            or ms < 0 or ms > 3_600_000 or not math.isfinite(float(ms)):
        return None
    ma_trang_thai = gia_tri.get("ma_trang_thai")
    if type(ma_trang_thai) is not int or not 100 <= ma_trang_thai <= 599:
        ma_trang_thai = None
    return {
        "tang": tang,
        "trang_thai": trang_thai,
        "ket_qua": ket_qua,
        "ma_loi": _ma_loi_ban_ghi_an_toan(gia_tri.get("ma_loi"), "loi_khong_ro"),
        "ma_trang_thai": ma_trang_thai,
        "nguon_loi": _nguon_loi_an_toan(gia_tri.get("nguon_loi")),
        "nguyen_nhan": _nguyen_nhan_an_toan(gia_tri.get("nguyen_nhan")),
        "luc": luc,
        "ms": int(round(float(ms))),
    }


def _chuan_hoa_cac_ban_ghi(gia_tri: Any) -> list[dict]:
    if not isinstance(gia_tri, list):
        return []
    ra: list[dict] = []
    da_co = set()
    for muc in gia_tri[:4]:
        sach = _chuan_hoa_ban_ghi(muc)
        if sach is None or sach["tang"] in da_co:
            continue
        da_co.add(sach["tang"])
        ra.append(sach)
    return ra


def _nguyen_nhan_tu_ma(ma_loi: Any, ma_trang_thai: int | None,
                       can_nguoi: bool) -> NguyenNhan:
    if ma_loi == "" and ma_trang_thai is None and not can_nguoi:
        return "thanh_cong"
    if can_nguoi:
        return "can_nguoi"
    if ma_trang_thai == 401 or (
            ma_trang_thai is None and ma_loi in ("het_han", "sai_mat_khau")):
        return "phien_bi_tu_choi"
    if ma_trang_thai == 403:
        return "truy_cap_bi_tu_choi"
    if ma_loi == "loi_mang":
        return "loi_mang"
    if ma_loi == "loi_may_chu":
        return "loi_may_chu"
    return "khong_xac_dinh"


def kiem_khoa(khoa: Any) -> str:
    """Khoá tài khoản phải là chuỗi mờ đúng khuôn; sai → ValueError (route đổi thành 400)."""
    if not isinstance(khoa, str) or not _MAU_KHOA.fullmatch(khoa):
        raise ValueError("khoá tài khoản không hợp lệ")
    return khoa


# ── Kết quả ──────────────────────────────────────────────────────────────────

@dataclass(frozen=True)
class KetQuaKhoiPhuc:
    """Kết quả một bước/tầng khôi phục. KHÔNG bao giờ chứa bí mật thô.

    Module triển khai các khả năng (a)/(b) thì trả về kiểu này (import từ
    `app.khoi_phuc_phien`). `can_nguoi=True` nghĩa là gặp CAPTCHA/2FA/xác minh
    thiết bị — lõi dừng tài khoản đó ngay, không thử tầng đắt hơn. Khi xuất
    báo cáo, lõi tự dựng mã lỗi, hướng dẫn và vé noVNC từ tín hiệu có cấu trúc.
    """

    thanh_cong: bool
    tang: str | None = None
    ma_loi: str = ""
    ma_trang_thai: int | None = None
    can_nguoi: bool = False
    huong_dan: str = ""
    khoa_moi: str | None = None
    url_novnc: str | None = None
    tang_da_chay: list[str] = field(default_factory=list)
    tang_bo_qua: dict[str, str] = field(default_factory=dict)
    tang_ket_qua: dict[str, str] = field(default_factory=dict)
    tinh_huong: str | None = None
    luot_id: str = ""
    tang_chi_tiet: list[dict] = field(default_factory=list)
    nguon_loi: NguonLoi = "khong_xac_dinh"
    nguyen_nhan: NguyenNhan = "khong_xac_dinh"

    def sang_dict(self) -> dict:
        """dict JSON được — chỉ các trường an toàn, không bí mật."""
        return {
            "thanh_cong": bool(self.thanh_cong),
            "tang": self.tang,
            "ma_loi": self.ma_loi,
            "ma_trang_thai": self.ma_trang_thai,
            "can_nguoi": bool(self.can_nguoi),
            "huong_dan": self.huong_dan,
            "khoa_moi": self.khoa_moi,
            "url_novnc": self.url_novnc,
            "tang_da_chay": list(self.tang_da_chay),
            "tang_bo_qua": dict(self.tang_bo_qua),
            "tang_ket_qua": dict(self.tang_ket_qua),
            "tinh_huong": self.tinh_huong if self.can_nguoi is True
            and isinstance(self.tinh_huong, str)
            and self.tinh_huong in _HUONG_DAN_TINH_HUONG else None,
            "luot_id": _luot_id_an_toan(self.luot_id),
            "tang_chi_tiet": _chuan_hoa_cac_ban_ghi(self.tang_chi_tiet),
            "nguon_loi": _nguon_loi_an_toan(self.nguon_loi),
            "nguyen_nhan": _nguyen_nhan_an_toan(self.nguyen_nhan),
        }


def ket_qua_dung_tham_do(kq: KetQuaKhoiPhuc, tang: str) -> KetQuaKhoiPhuc | None:
    """Kết thúc thang ở phép thử hiện tại khi phiên sống, cần người hoặc lỗi chung."""
    ma = kq.ma_trang_thai
    if kq.can_nguoi:
        return replace(kq, tang=tang, thanh_cong=False)
    if (kq.thanh_cong or kq.nguon_loi in ("mang", "parser", "dich_vu_phu")
            or ma in (403, 429) or (ma is not None and 500 <= ma < 600)):
        return replace(kq, tang=tang)
    # 401 nhà cung cấp và ID kho cũ chưa có khóa thử đều được đi tiếp.
    return None


@dataclass
class TaiKhoanCanKhoiPhuc:
    """Tài khoản cần khôi phục. Mật khẩu/TOTP (nếu có) nằm trong bộ đệm tạm."""

    khoa: str
    email: str = ""
    mat_khau: BiMatTam | None = None
    totp: Any = None

    def __repr__(self) -> str:  # pragma: no cover - hiển thị
        return f"TaiKhoanCanKhoiPhuc(khoa={self.khoa!r})"


def _chuan_hoa_ket_qua(kq: Any, tang: str, *, module: Any = None) -> KetQuaKhoiPhuc:
    """Biên module: chỉ nhận tín hiệu có cấu trúc, không chuyển văn bản thô."""
    if not isinstance(kq, KetQuaKhoiPhuc):
        log.warning("khoi-phuc: module trả kiểu lạ ở tầng %s (%s) — coi như hỏng tầng",
                    tang, type(kq).__name__)
        return KetQuaKhoiPhuc(False, tang=tang, ma_loi="ket_qua_sai_kieu")
    ma = kq.ma_trang_thai
    if type(ma) is not int or not 100 <= ma <= 599:
        ma = None
    # `can_nguoi` còn là tín hiệu chung của hợp đồng đăng nhập; đầu ra luôn
    # dùng hằng của lõi, không sao chép mã lỗi dù nó hợp khuôn định danh.
    can_nguoi = kq.can_nguoi is True or kq.ma_loi == MA_CAN_NGUOI
    thanh_cong = kq.thanh_cong is True and not can_nguoi
    khoa_moi = kq.khoa_moi
    if not thanh_cong or not _khoa_duoc_xac_nhan(module, khoa_moi):
        khoa_moi = None
    tinh_huong = kq.tinh_huong
    if (not can_nguoi or not isinstance(tinh_huong, str)
            or tinh_huong not in _HUONG_DAN_TINH_HUONG):
        tinh_huong = None
    nguon_loi = _nguon_loi_an_toan(kq.nguon_loi)
    if nguon_loi == "khong_xac_dinh":
        nguon_loi = "nha_cung_cap" if ma in (401, 403, 429) else (
            "mang" if ma is None and kq.ma_loi == "loi_mang" else nguon_loi)
    nguyen_nhan = _nguyen_nhan_an_toan(kq.nguyen_nhan)
    if nguyen_nhan == "khong_xac_dinh":
        if nguon_loi == "dich_vu_phu" and ma in (401, 403):
            nguyen_nhan = "dich_vu_tu_choi"
        elif nguon_loi in ("khong_xac_dinh", "nha_cung_cap", "mang"):
            nguyen_nhan = _nguyen_nhan_tu_ma(kq.ma_loi, ma, can_nguoi)
    if not thanh_cong and nguyen_nhan == "thanh_cong":
        nguyen_nhan = "khong_xac_dinh"
    # Mã xác thực của hợp đồng cũ vẫn có nghĩa khi module không kèm HTTP.
    # Nguồn đã khai rõ (dịch vụ phụ/cấu hình/...) luôn được giữ nguyên.
    if nguon_loi == "khong_xac_dinh" and nguyen_nhan == "phien_bi_tu_choi":
        nguon_loi = "nha_cung_cap"
    ma_loi = "" if thanh_cong else (
        "loi_khong_ro" if nguon_loi == "cau_hinh" else (
            phan_loai_loi(ma) if ma is not None else "loi_khong_ro"))
    if not thanh_cong and ma is None and nguon_loi == "nha_cung_cap" \
            and nguyen_nhan == "phien_bi_tu_choi":
        ma_loi = "sai_chung_thuc"
    return KetQuaKhoiPhuc(
        thanh_cong=thanh_cong,
        tang=tang,
        ma_loi=MA_CAN_NGUOI if can_nguoi else ma_loi,
        ma_trang_thai=ma,
        can_nguoi=can_nguoi,
        khoa_moi=khoa_moi,
        tinh_huong=tinh_huong,
        nguon_loi=nguon_loi,
        nguyen_nhan=nguyen_nhan,
    )


def _khoa_duoc_xac_nhan(module: Any, khoa: Any) -> bool:
    if module is None or not isinstance(khoa, str) or not _MAU_KHOA.fullmatch(khoa):
        return False
    liet_ke = getattr(module, "khoa_tai_khoan", None)
    if not callable(liet_ke):
        return False
    try:
        danh_sach = liet_ke()
        if not isinstance(danh_sach, (list, tuple)):
            return False
        return khoa in danh_sach
    except Exception as e:
        log.warning("khoi-phuc: khoa_tai_khoan lỗi: %s", type(e).__name__)
        return False


async def _goi_an_toan(fn, tang: str, *args, module: Any = None) -> KetQuaKhoiPhuc:
    """Gọi khả năng của module; ngoại lệ lạ → hỏng tầng đó, không vỡ lõi."""
    try:
        ket_qua = fn(*args)
        if asyncio.iscoroutine(ket_qua):
            ket_qua = await ket_qua
        return _chuan_hoa_ket_qua(ket_qua, tang, module=module)
    except Exception as e:
        log.warning("khoi-phuc: ngoại lệ ở tầng %s: %s", tang, type(e).__name__)
        return KetQuaKhoiPhuc(False, tang=tang, ma_loi="loi_module")


# ── Bộ điều khiển trình duyệt (trừu tượng) ───────────────────────────────────

class BoDieuKhienTrinhDuyet(abc.ABC):
    """Giao diện tối thiểu để module điền form đăng nhập.

    Cài đặt thật nối tới workspace trình duyệt từ xa qua CDP (chưa có trong lượt này —
    xem báo cáo NV88); test dùng `TrinhDuyetGia` dưới đây. Module chỉ dùng các
    phương thức này, không tự mở trình duyệt.
    """

    @abc.abstractmethod
    async def mo_trang(self, url: str) -> None: ...

    @abc.abstractmethod
    async def dien(self, bo_chon: str, gia_tri: str) -> None: ...

    @abc.abstractmethod
    async def bam(self, bo_chon: str) -> None: ...

    @abc.abstractmethod
    async def doc_cookie(self, mien: str) -> dict: ...

    async def doc_cookie_ho_so_da_dong(self, mien: str) -> dict | None:
        """Cookie của `mien` trong KHO của hồ sơ ĐÃ ĐÓNG (chưa mở trình duyệt).

        Khác `doc_cookie` (đọc từ phiên đang mở qua điều khiển trực tiếp):
        đường này đọc kho cookie lưu trên đĩa của hồ sơ — dùng để kiểm tín
        hiệu phiên của workspace ĐÃ ĐÓNG. Mặc định trả None = «không hỗ trợ /
        không kiểm được» (bộ điều khiển cũ, dịch vụ lỗi, hồ sơ đang mở, hồ sơ
        Chromium…); cài đặt thật trả dict (rỗng = đã đọc được kho, miền đó
        không có cookie nào). Giá trị cookie là bí mật — KHÔNG vào log.
        """
        return None

    @abc.abstractmethod
    async def tin_hieu(self, quy_tac: list | None = None) -> set:
        """Tín hiệu trang hiện tại: script cấu trúc chung (mã mở) ∪ quy tắc của module.

        `quy_tac`: danh sách quy tắc CẤU TRÚC do module khai (kiểu
        ``module.quy_tac_tin_hieu()``): mỗi quy tắc có ``loai`` thuộc
        {"cookie", "url_chua", "tieu_de_chua", "bo_chon"} và ``tin_hieu`` là
        tên tín hiệu mã mở ([a-z0-9_]). KHÔNG dò chữ trên trang. None/[] →
        chỉ tín hiệu chung.
        """

    async def dong(self) -> None:
        """Đóng phiên điều khiển (mặc định không làm gì)."""


class TrinhDuyetGia(BoDieuKhienTrinhDuyet):
    """Trình duyệt giả cho test: các trang được lập kịch bản trước.

    `trang`: {url: {"tin_hieu": [...], "cookie": {ten: gia_tri}, ...}}.
    `tin_hieu()` trả hợp các tín hiệu của trang hiện tại, ví dụ {"captcha"},
    {"2fa"}, {"thanh_cong"}, {"thu_thach_truy_cap"} (thử thách truy cập kiểu
    trang chặn truy cập — mã mở, lõi không biết tên nhà cung cấp nào). Nhật ký
    `hanh_dong` chỉ ghi TÊN hành động (không ghi giá trị điền vào — tránh lộ
    bí mật nếu ai đó log nó).
    """

    def __init__(self, trang: dict | None = None,
                 cookie_theo_mien: dict | None = None):
        self._trang = dict(trang or {})
        self._hien_tai: str | None = None
        self.hanh_dong: list[tuple] = []
        #: Kho cookie giả của hồ sơ ĐÃ ĐÓNG: {mien: {ten: gia_tri}} — test đặt
        #: riêng; None → ghép từ cookie mọi trang đã lập kịch bản.
        self._cookie_theo_mien = (
            None if cookie_theo_mien is None
            else {str(m): dict(c) for m, c in cookie_theo_mien.items()})

    async def mo_trang(self, url: str) -> None:
        self._hien_tai = url
        self.hanh_dong.append(("mo_trang", url))

    async def dien(self, bo_chon: str, gia_tri: str) -> None:
        self.hanh_dong.append(("dien", bo_chon))

    async def bam(self, bo_chon: str) -> None:
        self.hanh_dong.append(("bam", bo_chon))

    async def doc_cookie(self, mien: str) -> dict:
        cau_hinh = self._trang.get(self._hien_tai or "", {})
        return dict(cau_hinh.get("cookie") or {})

    async def doc_cookie_ho_so_da_dong(self, mien: str) -> dict | None:
        if self._cookie_theo_mien is not None:
            return dict(self._cookie_theo_mien.get(str(mien), {}))
        gop: dict = {}
        for cau_hinh in self._trang.values():
            if isinstance(cau_hinh, dict):
                ck = cau_hinh.get("cookie")
                if isinstance(ck, dict):
                    for ten, gia_tri in ck.items():
                        gop.setdefault(str(ten), gia_tri)
        return gop

    async def tin_hieu(self, quy_tac: list | None = None) -> set:
        cau_hinh = self._trang.get(self._hien_tai or "", {})
        ra = set(cau_hinh.get("tin_hieu") or [])
        url = self._hien_tai or ""
        cookie = dict(cau_hinh.get("cookie") or {})
        tieu_de = str(cau_hinh.get("tieu_de") or "")
        phan_tu = cau_hinh.get("phan_tu") or []
        for q in (quy_tac or []):
            if not isinstance(q, dict):
                continue
            ten_th = q.get("tin_hieu")
            if not isinstance(ten_th, str) or not ten_th:
                continue
            loai = q.get("loai")
            if loai == "cookie" and q.get("ten") in cookie:
                ra.add(ten_th)
            elif loai == "url_chua" and isinstance(q.get("gia_tri"), str) \
                    and q["gia_tri"] in url:
                ra.add(ten_th)
            elif loai == "tieu_de_chua" and isinstance(q.get("gia_tri"), str) \
                    and q["gia_tri"] in tieu_de:
                ra.add(ten_th)
            elif loai == "bo_chon" and q.get("bo_chon") in phan_tu:
                ra.add(ten_th)
        return ra


def la_captcha_chu(tin_hieu) -> bool:
    """Nhận diện captcha chữ (hình ảnh chữ méo cần đọc) bằng CẤU TRÚC.

    Mã MỞ, không tên nhà cung cấp: chỉ kiểm tín hiệu «captcha» trong tập tín
    hiệu do trình duyệt báo. Trả True → bên gọi PHẢI trả «cần người» NGAY,
    KHÔNG được cố giải: (a) ràng buộc cấm thêm gói mới nên không có OCR;
    (b) cấm dịch vụ giải hộ. «Phát hiện được, không giải được — cần người».
    """
    try:
        return "captcha" in set(tin_hieu or [])
    except Exception:
        return False


# ── Cầu nối lõi: bộ điều khiển trình duyệt thật (NV92 P1) ────────────────────

def _quy_tac_cua(module: Any) -> list:
    """Quy tắc tín hiệu cấu trúc do module khai (NV94-b); không khai → [].

    Mã mở, không tên nhà cung cấp: lõi chỉ truyền tiếp cho
    `trinh_duyet.tin_hieu(quy_tac)`, dịch vụ thực thi bằng cấu trúc.
    """
    fn = getattr(module, "quy_tac_tin_hieu", None)
    if not callable(fn):
        return []
    try:
        q = fn()
    except Exception as e:
        log.warning("khoi-phuc: quy_tac_tin_hieu lỗi: %s", type(e).__name__)
        return []
    return list(q) if isinstance(q, list) else []


_TIN_HIEU_THU_THACH_CHUNG = frozenset({
    "thu_thach_truy_cap", "captcha", "xac_minh", "xac_minh_thiet_bi",
})


def _tin_hieu_thu_thach_cua(module: Any) -> set[str]:
    """Tập mã tín hiệu thử thách luôn dừng `can_nguoi` trước tầng (b).

    Gộp tập chung của lõi với mã bổ sung do module khai báo qua phương thức
    tuỳ chọn ``tin_hieu_thu_thach()`` (mã mở — lõi không mang tên nhà cung
    cấp hay dịch vụ trung gian). Riêng ``2fa`` luôn do nhánh kiểm TOTP quyết định.
    """
    tap = set(_TIN_HIEU_THU_THACH_CHUNG)
    fn = getattr(module, "tin_hieu_thu_thach", None)
    if callable(fn):
        try:
            them = fn()
            if isinstance(them, (set, frozenset, list, tuple)):
                for ma in them:
                    if isinstance(ma, str) and ma.strip():
                        tap.add(ma.strip())
        except Exception as e:
            log.warning("khoi-phuc: tin_hieu_thu_thach lỗi: %s", type(e).__name__)
    tap.discard("2fa")
    return tap


async def _tin_hieu_an_toan(trinh_duyet: Any, quy_tac: list) -> set:
    """Đọc tín hiệu, tương thích bộ điều khiển cũ chưa nhận `quy_tac`."""
    try:
        return set(await trinh_duyet.tin_hieu(quy_tac) or [])
    except TypeError:
        try:
            r = trinh_duyet.tin_hieu()
            if asyncio.iscoroutine(r):
                r = await r
            return set(r or [])
        except Exception:
            return set()
    except Exception:
        return set()


def _thong_tin_tai_khoan_module(module: Any, khoa: str) -> tuple[str, str]:
    """Đọc (email, ho_so) không bí mật của `khoa` từ hợp đồng module (không đoán)."""
    tra = getattr(module, "tai_khoan_cua", None)
    if callable(tra):
        try:
            muc = tra(khoa)
            if isinstance(muc, dict):
                return str(muc.get("email") or "").strip(), str(muc.get("ho_so") or "").strip()
        except Exception as e:
            log.warning("khoi-phuc: tai_khoan_cua lỗi: %s", type(e).__name__)
            return "", ""
    liet_ke = getattr(module, "liet_ke_tai_khoan", None)
    if callable(liet_ke):
        try:
            ds = liet_ke()
            if isinstance(ds, list):
                for muc in ds:
                    if isinstance(muc, dict) and muc.get("khoa") == khoa:
                        return str(muc.get("email") or "").strip(), str(muc.get("ho_so") or "").strip()
        except Exception as e:
            log.warning("khoi-phuc: liet_ke_tai_khoan lỗi: %s", type(e).__name__)
    return "", ""


def danh_tinh_cua(module: Any, khoa: str) -> dict | None:
    """Bản ghi sở hữu (id, email, ho_so_trinh_duyet) của một tài khoản.

    Đi đúng nguyên tắc: không đoán từ tên hồ sơ hay hậu tố token.
    - Nếu module còn khai ``danh_tinh_id_cua(khoa)`` (tương thích ngược/test) → dùng sổ danh tính.
    - Nếu không → lấy (email, ho_so) từ ``tai_khoan_cua`` / ``liet_ke_tai_khoan`` của module rồi
      đối chiếu chính xác 3 thuộc tính (module_id, email, ho_so hex) trong sổ danh tính hoặc
      kho tài khoản (`app/kho_tai_khoan.py`). Thiếu/lệch → None (đóng cửa).
    """
    module_id = _id_cua_module(module)
    lay_dt = getattr(module, "danh_tinh_id_cua", None)
    if callable(lay_dt):
        try:
            dt_id = lay_dt(khoa)
        except Exception as e:
            log.warning("khoi-phuc: danh_tinh_id_cua lỗi: %s", type(e).__name__)
            return None
        if not dt_id:
            return None
        try:
            ban_ghi = danh_tinh_mod.lay(dt_id)
        except Exception as e:
            log.warning("khoi-phuc: đọc danh tính lỗi: %s", type(e).__name__)
            return None
        if ban_ghi and (not ban_ghi.get("gan") or module_id in ban_ghi["gan"]):
            return ban_ghi
        return None
    email, ho_so = _thong_tin_tai_khoan_module(module, khoa)
    if not email or not ho_so or not MAU_HO_SO_TRINH_DUYET.fullmatch(ho_so):
        return None
    try:
        dt_id = danh_tinh_mod.id_cua_tai_khoan(module_id, email, ho_so)
        if dt_id:
            ban_ghi = danh_tinh_mod.lay(dt_id)
            if ban_ghi and module_id in ban_ghi["gan"]:
                return ban_ghi
    except Exception as e:
        log.warning("khoi-phuc: đối chiếu danh tính lỗi: %s", type(e).__name__)
    try:
        from app import kho_tai_khoan
        tk_luu = kho_tai_khoan.tim_theo_email(email, module_id)
        if (tk_luu and tk_luu.get("module_id") == module_id
                and str(tk_luu.get("email") or "").strip().casefold() == email.casefold()
                and kho_tai_khoan.ho_so_cua(tk_luu) == ho_so):
            return {
                "id": tk_luu["id"],
                "email": tk_luu["email"],
                "ho_so_trinh_duyet": ho_so,
                "gan": [module_id],
            }
    except Exception as e:
        log.warning("khoi-phuc: đối chiếu kho tài khoản lỗi: %s", type(e).__name__)
    return None


def _ho_so_that_cua(module: Any, khoa: str) -> str | None:
    return (danh_tinh_cua(module, khoa) or {}).get("ho_so_trinh_duyet") or None


def lay_trinh_duyet_that(ho_so: str, dang_chay: dict | None = None,
                         ) -> BoDieuKhienTrinhDuyet | None:
    """Xin bộ điều khiển trình duyệt THẬT cho một hồ sơ (NV92 P1).

    Tìm trong `dang_chay` (ánh xạ id → thể hiện module đang chạy) module đầu
    tiên khai khả năng ``trinh_duyet`` trong ``manifest["cung_cap"]`` và gọi
    ``trinh_duyet_that(ho_so)`` của nó — KHÔNG gọi tên module cụ thể nào, lõi
    không biết module đó là module nào.

    Trả None (đóng cửa, không đoán) khi: `ho_so` sai khuôn; không có module
    nào có khả năng ``trinh_duyet``; module chưa cấu hình dịch vụ; module ném
    ngoại lệ. Người gọi tự quyết mã lỗi trả ra (thường 503).
    """
    if not isinstance(ho_so, str) or not MAU_HO_SO_TRINH_DUYET.fullmatch(ho_so):
        return None
    for mod in (dang_chay or {}).values():
        try:
            cung_cap = (getattr(mod, "manifest", None) or {}).get("cung_cap") or []
            lay = getattr(mod, "trinh_duyet_that", None)
            if "trinh_duyet" not in cung_cap or not callable(lay):
                continue
            td = lay(ho_so)
        except Exception as e:
            log.warning("lay-trinh-duyet-that: module lỗi: %s", type(e).__name__)
            return None
        if isinstance(td, BoDieuKhienTrinhDuyet):
            return td
        log.warning("lay-trinh-duyet-that: module trả kiểu lạ (%s) — đóng cửa",
                    type(td).__name__)
        return None
    return None


def tim_module_trinh_duyet(dang_chay: dict | None = None):
    """Module trình duyệt đầu tiên trong `dang_chay` (NV309-a).

    Cùng cách chọn như `lay_trinh_duyet_that` (khả năng ``trinh_duyet`` trong
    ``manifest["cung_cap"]`` + có ``trinh_duyet_that``), nhưng trả thể hiện
    module để người gọi còn dùng ``trinh_duyet_tao``/``trinh_duyet_dong``.
    Không gọi tên module cụ thể nào.
    """
    for mod in (dang_chay or {}).values():
        cung_cap = (getattr(mod, "manifest", None) or {}).get("cung_cap") or []
        if "trinh_duyet" in cung_cap and callable(
                getattr(mod, "trinh_duyet_that", None)):
            return mod
    return None


class _TrinhDuyetTheoMien:
    """Giới hạn miền cookie và giao diện controller cấp cho một module."""

    def __init__(self, td, mien_cookie: set[str]):
        self.__td = td
        self.__mien_cookie = mien_cookie

    def __getattr__(self, ten):
        if ten == "ho_so_id":
            return getattr(self.__td, "ho_so_id", "")
        if ten == "da_gianh":
            return bool(getattr(self.__td, "_da_gianh", False))
        if ten in {"mo_trang", "dien", "bam", "cho", "tin_hieu",
                   "gianh", "nha", "dong"}:
            return getattr(self.__td, ten)
        raise AttributeError(ten)

    def _kiem_mien(self, mien):
        if not isinstance(mien, str) or mien.strip().lower().strip(".") not in self.__mien_cookie:
            raise PermissionError("Module chưa khai miền cookie này.")

    async def doc_cookie(self, mien):
        self._kiem_mien(mien)
        return await self.__td.doc_cookie(mien)

    async def doc_cookie_ho_so_da_dong(self, mien):
        self._kiem_mien(mien)
        return await self.__td.doc_cookie_ho_so_da_dong(mien)


def _mien_cookie_module(module) -> set[str]:
    quy_tac = getattr(module, "quy_tac_tin_hieu", None)
    if not callable(quy_tac):
        return set()
    try:
        ds = quy_tac()
    except Exception as e:
        log.warning("lay-trinh-duyet: đọc miền cookie module lỗi: %s",
                    type(e).__name__)
        return set()
    return {
        q["mien"].strip().lower().strip(".")
        for q in ds if isinstance(q, dict) and q.get("loai") == "cookie"
        and isinstance(q.get("mien"), str) and q["mien"].strip()
    }


async def lay_trinh_duyet_cho_tai_khoan(dang_chay: dict | None = None, *,
                                        ho_so: str = "", email: str = "",
                                        module=None):
    """Cầu nối lõi cho MỘT tài khoản (NV309-a) — lõi cấp controller trước khi
    gọi module, thay vì module tự lấy từ hook test (SAI S1: hook mặc định
    None → ``trinh_duyet_none``/``can_nguoi`` mà chưa từng mở trình duyệt).

    Thứ tự: (1) `ho_so` hợp lệ → `lay_trinh_duyet_that` (tái dùng workspace
    sẵn, KHÔNG tạo mới, KHÔNG đóng sau lượt); (2) không có `ho_so` mà có
    `email` → tạo workspace mới qua module trình duyệt (``trinh_duyet_tao``)
    rồi lấy controller cho workspace đó; (3) không có đường nào → (None, "",
    False).

    Trả (controller, ho_so, da_tao_moi). Người gọi: bọc lượt gọi trong
    `phien_dieu_khien_that` + `dong()` sau lượt; workspace MỚI tạo chỉ đóng
    bằng `dong_workspace_moi` khi lượt kết thúc ở trạng thái cuối — KHÔNG
    đóng khi ``can_nguoi`` (người vẫn có thể hoàn tất bằng tay), KHÔNG BAO
    GIỜ đóng workspace sẵn có (ví dụ hồ sơ SSO thật — xoá nó là phá hoại).
    """
    mod_td = tim_module_trinh_duyet(dang_chay)
    if mod_td is None:
        return None, "", False
    if module is not None and (not any(m is module for m in (dang_chay or {}).values())
                               or not _mien_cookie_module(module)):
        return None, "", False

    def gioi_han(td):
        return (_TrinhDuyetTheoMien(td, _mien_cookie_module(module))
                if module is not None else td)
    hs = (ho_so or "").strip()
    if hs:
        td = lay_trinh_duyet_that(hs, dang_chay)
        if td is not None:
            return gioi_han(td), hs, False
    email = (email or "").strip()
    if not email:
        return None, "", False
    tao = getattr(mod_td, "trinh_duyet_tao", None)
    if not callable(tao):
        return None, "", False
    try:
        kq = tao(email)
        if asyncio.iscoroutine(kq):
            kq = await kq
    except Exception as e:
        log.warning("lay-trinh-duyet-cho-tai-khoan: tạo workspace lỗi: %s",
                    type(e).__name__)
        return None, "", False
    hs_moi = kq.get("ho_so", "") if isinstance(kq, dict) else ""
    if not hs_moi:
        return None, "", False
    td = lay_trinh_duyet_that(hs_moi, dang_chay)
    if td is None:
        await dong_workspace_moi(dang_chay, hs_moi)
        return None, "", False
    return gioi_han(td), hs_moi, True


async def dong_workspace_moi(dang_chay: dict | None = None,
                             ho_so: str = "") -> None:
    """Đóng workspace do lượt này TẠO (NV309-a; best-effort, không ném).

    Chỉ gọi cho workspace `da_tao_moi=True` từ `lay_trinh_duyet_cho_tai_khoan`
    — workspace sẵn có KHÔNG BAO GIỜ được đóng ở đây. `giu_phien=False`:
    workspace một lượt không cần giữ phiên (module đã tự lưu cookie/phiên
    vào kho của nó trong lượt).
    """
    if not ho_so:
        return
    mod_td = tim_module_trinh_duyet(dang_chay)
    dong = getattr(mod_td, "trinh_duyet_dong", None) if mod_td else None
    if not callable(dong):
        return
    try:
        kq = dong(ho_so, False)
        if asyncio.iscoroutine(kq):
            await kq
    except Exception as e:
        log.warning("dong-workspace-moi: %s", type(e).__name__)


@contextlib.asynccontextmanager
async def phien_dieu_khien_that(td: BoDieuKhienTrinhDuyet):
    """Phiên dùng bộ điều khiển trình duyệt thật: giành quyền trước, NHẢ LUÔN sau.

    `td` có `gianh`/`nha` (TrinhDuyetThat gọi dịch vụ qua HTTP) → gọi chúng;
    bộ điều khiển GIẢ trong test (không có hai phương thức này) → dùng trực
    tiếp. Ngoại lệ ở bất kỳ bước nào (kể cả khi giành lỗi) cũng phải nhả quyền
    trước khi lan ra — hồ sơ không bao giờ kẹt ở trạng thái «đang bận» làm
    noVNC/người khác không mở được.
    """
    gianh = getattr(td, "gianh", None)
    nha = getattr(td, "nha", None)
    da_gianh = False
    try:
        if callable(gianh):
            await gianh()
            da_gianh = True
        yield td
    except asyncio.CancelledError:
        da_gianh = da_gianh or bool(
            getattr(td, "da_gianh", getattr(td, "_da_gianh", False)))
        raise
    finally:
        if callable(nha) and (da_gianh or bool(
                getattr(td, "da_gianh", getattr(td, "_da_gianh", False)))):
            try:
                await nha()
            except Exception as e:
                log.warning("phien-dieu-khien-that: nha() lỗi: %s",
                            type(e).__name__)


async def tin_hieu_tu_cookie_ho_so_da_dong(trinh_duyet: BoDieuKhienTrinhDuyet,
                                          quy_tac: list | None) -> set | None:
    """Đánh giá quy tắc tín hiệu bằng KHO COOKIE của hồ sơ ĐÃ ĐÓNG.

    Dịch vụ trình duyệt chỉ cho `tin_hieu()` qua phiên sống (hồ sơ phải MỞ và
    đã giành quyền); hồ sơ đã đóng → 404 nên đường kiểm cũ luôn «chua_dang_nhap».
    Kho cookie trên đĩa (API hồ sơ, không mở trình duyệt) cho phép kiểm đúng
    với dịch vụ thật ở trạng thái ĐÃ ĐÓNG mà nhan-ho-so yêu cầu.

    NGUYÊN TẮC (không bịa): chỉ quy tắc loai «cookie» (cần `mien` + `ten`) là
    đánh giá được từ kho; quy tắc url/tieu_de/bo_chon cần trang sống → bỏ qua.
    (Trong kho này mọi quy tắc «da_dang_nhap» đều là quy tắc cookie.) Mỗi miền
    chỉ đọc MỘT lần; bất kỳ miền nào đọc lỗi → cả lượt là «không kiểm được».

    Trả:
    - tập tín hiệu chứng minh được (có thể rỗng = đã kiểm, không khớp cookie);
    - None = không kiểm được (không có quy tắc cookie nào, bộ điều khiển
      không hỗ trợ, kho không đọc được).
    """
    quy_tac_cookie = [
        q for q in (quy_tac or [])
        if isinstance(q, dict) and q.get("loai") == "cookie"
        and isinstance(q.get("mien"), str) and isinstance(q.get("ten"), str)
        and isinstance(q.get("tin_hieu"), str) and q["tin_hieu"]
    ]
    if not quy_tac_cookie:
        return None
    doc = getattr(trinh_duyet, "doc_cookie_ho_so_da_dong", None)
    if not callable(doc):
        return None
    ra: set = set()
    for mien in sorted({q["mien"] for q in quy_tac_cookie}):
        try:
            r = doc(mien)
            if asyncio.iscoroutine(r):
                r = await r
        except Exception:
            return None
        if r is None:
            return None
        if not isinstance(r, dict):
            return None
        for q in quy_tac_cookie:
            if q["mien"] == mien and q["ten"] in r:
                ra.add(q["tin_hieu"])
    return ra


async def kiem_da_dang_nhap(trinh_duyet: BoDieuKhienTrinhDuyet,
                            quy_tac: list | None) -> tuple[bool, str]:
    """Kiểm «đã đăng nhập» của một hồ sơ bằng bộ kiểm tín hiệu đúng mọi đường.

    1. ĐƯỜNG ƯU TIÊN — kho cookie của hồ sơ ĐÃ ĐÓNG (không mở trình duyệt):
       đúng với dịch vụ trình duyệt thật ở đúng trạng thái nhan-ho-so yêu cầu.
    2. DỰ PHÒNG — phiên sống có kiểm soát: giành quyền (dịch vụ TỰ MỞ hồ sơ
       Firefox đóng, NV94-a) → đọc tín hiệu trang → nhả quyền LUÔN. Chỉ dùng
       khi đường (1) «không kiểm được» (hồ sơ Chromium, dịch vụ lỗi…).
    3. Cả hai đều không kiểm được → (False, «khong_kiem_duoc») — ĐÓNG CỬA.

    Trả (ket_qua, nguon) với nguon thuộc {"cookie_ho_so", "phien_truc_tiep",
    "khong_kiem_duoc"}. NV179 («Kiểm lại đăng nhập») dùng lại helper này.
    """
    th_cookie = await tin_hieu_tu_cookie_ho_so_da_dong(trinh_duyet, quy_tac)
    if th_cookie is not None:
        return "da_dang_nhap" in th_cookie, "cookie_ho_so"
    try:
        async with phien_dieu_khien_that(trinh_duyet):
            th = await _tin_hieu_an_toan(trinh_duyet, list(quy_tac or []))
    except Exception:
        return False, "khong_kiem_duoc"
    return "da_dang_nhap" in th, "phien_truc_tiep"


# ── Đường tới hồ sơ trình duyệt (chống đi ngược thư mục) ─────────────────────

def duong_ho_so_trinh_duyet(ten_id: str) -> Path:
    """Đường tới hồ sơ trình duyệt của một workspace: ghép từ ID đã kiểm,
    sau resolve() phải nằm dưới thư mục gốc. Sai khuôn/vượt gốc → ValueError."""
    if not isinstance(ten_id, str) or not MAU_HO_SO_TRINH_DUYET.fullmatch(ten_id):
        raise ValueError(f"id hồ sơ trình duyệt không hợp lệ: {ten_id!r}")
    goc = (kho.thu_muc_du_lieu() / "ho-so-trinh-duyet").resolve()
    p = (goc / ten_id).resolve()
    if not p.is_relative_to(goc):
        raise ValueError(f"đường hồ sơ vượt ngoài thư mục gốc: {ten_id!r}")
    return p


# ── Trạng thái khôi phục (lưu 0600) ──────────────────────────────────────────

_GIAO_DICH_CUC_BO = threading.local()


@contextlib.contextmanager
def _khoa_giao_dich():
    """Khoá liên luồng + liên tiến trình (fcntl.flock) tái nhập được theo luồng, fail-closed."""
    with kho.giu_khoa_kho():
        do_sau = getattr(_GIAO_DICH_CUC_BO, "do_sau", 0)
        if do_sau > 0:
            _GIAO_DICH_CUC_BO.do_sau = do_sau + 1
            try:
                yield
            finally:
                _GIAO_DICH_CUC_BO.do_sau -= 1
            return
        duong = kho.thu_muc_du_lieu() / "bi_mat" / f".{_TEN_KHO_TRANG_THAI}.lock"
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
        _GIAO_DICH_CUC_BO.do_sau = 1
        try:
            yield
        finally:
            _GIAO_DICH_CUC_BO.do_sau = 0
            try:
                fcntl.flock(fd, fcntl.LOCK_UN)
            finally:
                os.close(fd)


def _doc_tat_ca(*, nem_khi_hong: bool = False) -> dict:
    try:
        du_lieu = kho.doc_bi_mat(_TEN_KHO_TRANG_THAI)
    except kho.KhoHong:
        log.warning("khoi-phuc: kho trạng thái hỏng — đóng cửa, không ghi đè")
        if nem_khi_hong:
            raise
        return {}
    try:
        sach = chuan_hoa_kho_trang_thai(du_lieu)
    except ValueError:
        return {}
    return {k: v for k, v in sach.items() if k != "phien_ban"}


def _chuan_hoa_muc_trang_thai(muc: dict, phien_ban_hien_hanh: bool) -> dict:
    tt = _muc_trang_thai_mac_dinh()
    if type(muc.get("hong_b_lien_tiep")) is int and muc["hong_b_lien_tiep"] >= 0:
        tt["hong_b_lien_tiep"] = min(muc["hong_b_lien_tiep"], HONG_B_TOI_DA)
    if type(muc.get("hong_d_lien_tiep")) is int and muc["hong_d_lien_tiep"] >= 0:
        tt["hong_d_lien_tiep"] = min(muc["hong_d_lien_tiep"], HONG_D_TOI_DA)
    for ten in ("ngung_tu_dang_nhap", "can_nguoi"):
        if type(muc.get(ten)) is bool:
            tt[ten] = muc[ten]
    if tt["hong_b_lien_tiep"] >= HONG_B_TOI_DA:
        tt["ngung_tu_dang_nhap"] = True
    tinh_huong = muc.get("tinh_huong")
    if not isinstance(tinh_huong, str) or tinh_huong not in _HUONG_DAN_TINH_HUONG:
        tinh_huong = None
    tt["tinh_huong"] = tinh_huong

    if phien_ban_hien_hanh:
        da_chay = muc.get("tang_da_chay")
        if isinstance(da_chay, list):
            tt["tang_da_chay"] = [t for t in da_chay[:4]
                                  if isinstance(t, str) and t in _CAC_TANG_TRANG_THAI]
        for ten, tap_cau in (("tang_bo_qua", _TANG_BO_QUA_CHO_PHEP),
                             ("tang_ket_qua", _KET_QUA_TANG_CHO_PHEP)):
            gia_tri = muc.get(ten)
            if isinstance(gia_tri, dict):
                sach = {}
                for tang, cau in gia_tri.items():
                    if (isinstance(tang, str) and tang in _CAC_TANG_TRANG_THAI
                            and isinstance(cau, str) and len(cau) <= 160 and cau in tap_cau):
                        sach[tang] = cau
                tt[ten] = sach

        ma_ly_do = muc.get("ma_ly_do")
        if isinstance(ma_ly_do, str) and ma_ly_do in _MA_LY_DO_CHO_PHEP:
            tt["ma_ly_do"] = ma_ly_do
        elif tt["can_nguoi"]:
            tt["ma_ly_do"] = _MA_LY_DO_MAC_DINH
        tt["huong_dan_workspace_mac_dinh"] = (
            muc.get("huong_dan_workspace_mac_dinh") is True)
        tt["novnc_da_cap_ve"] = muc.get("novnc_da_cap_ve") is True
        tt["t2_xac_minh"] = muc.get("t2_xac_minh") is True
        tt["luot_id"] = _luot_id_an_toan(muc.get("luot_id"))
        tt["tang_chi_tiet"] = _chuan_hoa_cac_ban_ghi(muc.get("tang_chi_tiet"))
        luot_t2 = muc.get("t2_da_thu")
        if isinstance(luot_t2, list):
            tt["t2_da_thu"] = [x for x in luot_t2[:6]
                                if isinstance(x, str) and x in _CAC_LUOT_T2_CHO_PHEP]
    elif tt["can_nguoi"]:
        # Kho cũ chỉ được giữ các điều khiển có cấu trúc; văn bản cũ bị bỏ qua.
        tt["ma_ly_do"] = "can_nguoi"

    if not tt["can_nguoi"]:
        tt["tinh_huong"] = None
        tt["ma_ly_do"] = ""
        tt["hong_d_lien_tiep"] = 0
        tt["huong_dan_workspace_mac_dinh"] = False
        tt["novnc_da_cap_ve"] = False
        tt["t2_xac_minh"] = False
        tt["t2_da_thu"] = []
    return tt


def chuan_hoa_kho_trang_thai(du_lieu: Any) -> dict:
    """Chuẩn hoá cả kho cũ, kho hiện hành và nội dung nhập backup."""
    if not isinstance(du_lieu, dict):
        raise ValueError("kho trạng thái phải là đối tượng")
    phien_ban_hien_hanh = (type(du_lieu.get("phien_ban")) is int
                           and du_lieu["phien_ban"] == _PHIEN_BAN_TRANG_THAI)
    ra = {"phien_ban": _PHIEN_BAN_TRANG_THAI}
    for khoa, muc in du_lieu.items():
        if (khoa == "phien_ban" or not isinstance(khoa, str) or len(khoa) > 129
                or khoa.count("\x00") != 1 or not isinstance(muc, dict)):
            continue
        module_id, tai_khoan = khoa.split("\x00", 1)
        if not _MAU_KHOA.fullmatch(module_id) or not _MAU_KHOA.fullmatch(tai_khoan):
            continue
        ra[khoa] = _chuan_hoa_muc_trang_thai(muc, phien_ban_hien_hanh)
    # Liên kết một bước, trong cùng module; không nhận chuỗi/vòng liên kết.
    # Cùng bộ chuẩn hoá này được đường nhập backup sử dụng.
    for khoa in list(ra):
        if khoa == "phien_ban":
            continue
        dt_id = du_lieu[khoa].get("danh_tinh_id")
        if not isinstance(dt_id, str) or not _MAU_KHOA.fullmatch(dt_id):
            continue
        dich = _khoa_trang_thai(khoa.split("\x00", 1)[0], dt_id)
        muc_dich = du_lieu.get(dich)
        if (dich == khoa or dich not in ra or not isinstance(muc_dich, dict)
                or "danh_tinh_id" in muc_dich):
            continue
        # Giữ cả điều khiển của mục nhập cũ nếu alias kèm trạng thái.
        ra[dich] = _gop_chot(ra[dich], ra[khoa], cong=False)
        ra[khoa] = {"danh_tinh_id": dt_id}
    return ra


def _ghi_tat_ca(du_lieu: dict) -> None:
    kho.ghi_bi_mat(_TEN_KHO_TRANG_THAI,
                   chuan_hoa_kho_trang_thai({"phien_ban": _PHIEN_BAN_TRANG_THAI, **du_lieu}))


def _khoa_trang_thai(module_id: str, khoa: str) -> str:
    return f"{module_id}\x00{khoa}"


def _khoa_ben(du_lieu: dict, module_id: str, khoa: str) -> str:
    key = _khoa_trang_thai(module_id, khoa)
    dt_id = du_lieu.get(key, {}).get("danh_tinh_id")
    return _khoa_trang_thai(module_id, dt_id) if dt_id else key


def _gop_chot(dich: dict, cu: dict, *, cong: bool = True) -> dict:
    """Gộp bảo thủ các sổ độc lập khi xác nhận cùng một danh tính."""
    tt = dict(dich)
    tt["hong_b_lien_tiep"] = min(HONG_B_TOI_DA,
        dich["hong_b_lien_tiep"] + cu["hong_b_lien_tiep"] if cong else
        max(dich["hong_b_lien_tiep"], cu["hong_b_lien_tiep"]))
    tt["hong_d_lien_tiep"] = min(HONG_D_TOI_DA,
        dich.get("hong_d_lien_tiep", 0) + cu.get("hong_d_lien_tiep", 0) if cong else
        max(dich.get("hong_d_lien_tiep", 0), cu.get("hong_d_lien_tiep", 0)))
    tt["ngung_tu_dang_nhap"] = (
        dich["ngung_tu_dang_nhap"] or cu["ngung_tu_dang_nhap"]
        or tt["hong_b_lien_tiep"] >= HONG_B_TOI_DA)
    if cu["can_nguoi"] and not dich["can_nguoi"]:
        tt.update({k: v for k, v in cu.items()
                   if k not in ("hong_b_lien_tiep", "hong_d_lien_tiep", "ngung_tu_dang_nhap")})
    return tt


def gan_danh_tinh(module_id: str, khoa: str, *, module=None,
                  ban_ghi: dict | None = None) -> str:
    """Gắn khóa vào ID bền chỉ khi có chứng cứ sở hữu, không suy từ email."""
    from app import kho_tai_khoan

    kiem_khoa(module_id)
    kiem_khoa(khoa)
    dt = danh_tinh_cua(module, khoa) if module is not None else None
    if (dt is None and isinstance(ban_ghi, dict) and ban_ghi.get("id") == khoa
            and ban_ghi.get("module_id") == module_id):
        hs_bg = kho_tai_khoan.ho_so_cua(ban_ghi)
        dt_id = danh_tinh_mod.id_cua_tai_khoan(
            module_id, ban_ghi.get("email"), hs_bg)
        dt = danh_tinh_mod.lay(dt_id) if dt_id else None
        if dt is None and hs_bg and MAU_HO_SO_TRINH_DUYET.fullmatch(hs_bg) and ban_ghi.get("email"):
            dt = {
                "id": ban_ghi["id"],
                "email": ban_ghi["email"],
                "ho_so_trinh_duyet": hs_bg,
                "gan": [module_id],
            }
    dt_id = (dt or {}).get("id")
    # Engine/JWT cũng phải nhập budget của tài khoản lưu, trước khi caller
    # đó có dịp chạy. Chỉ nối khi cả ba thuộc tính sở hữu khớp chính xác.
    so_huu = None
    if dt:
        ung_vien = (ban_ghi if isinstance(ban_ghi, dict) else
                    kho_tai_khoan.tim_theo_email(dt["email"], module_id))
        if (ung_vien and ung_vien.get("module_id") == module_id
                and ung_vien.get("email") == dt["email"]
                and kho_tai_khoan.ho_so_cua(ung_vien) == dt["ho_so_trinh_duyet"]
                and dt["ho_so_trinh_duyet"]):
            so_huu = ung_vien
    with _khoa_giao_dich():
        try:
            du_lieu = _doc_tat_ca(nem_khi_hong=True)
        except kho.KhoHong:
            return khoa
        key = _khoa_trang_thai(module_id, khoa)
        da_gan = du_lieu.get(key, {}).get("danh_tinh_id")
        # Liên kết đã xác nhận không đổi chủ theo metadata của phiên mới.
        if ((da_gan and da_gan != dt_id) or not isinstance(dt_id, str)
                or not _MAU_KHOA.fullmatch(dt_id)):
            if isinstance(ban_ghi, dict) and ban_ghi.get("id") == khoa:
                kho_tai_khoan._nhap_ngan_sach_cu(module_id, khoa)
            return da_gan or khoa
        dich = _khoa_trang_thai(module_id, dt_id)
        cac_khoa = [khoa]
        if so_huu and so_huu["id"] != khoa:
            cac_khoa.append(kiem_khoa(so_huu["id"]))
        for khoa_gan in cac_khoa:
            key = _khoa_trang_thai(module_id, khoa_gan)
            if dich == key or du_lieu.get(key, {}).get("danh_tinh_id"):
                continue
            du_lieu[dich] = _gop_chot(
                du_lieu.get(dich, _muc_trang_thai_mac_dinh()),
                du_lieu.get(key, _muc_trang_thai_mac_dinh()))
            du_lieu[key] = {"danh_tinh_id": dt_id}
        _ghi_tat_ca(du_lieu)
        if so_huu:
            kho_tai_khoan._nhap_ngan_sach_cu(module_id, so_huu["id"])
        return dt_id


def _muc_trang_thai_mac_dinh() -> dict:
    return {"hong_b_lien_tiep": 0, "hong_d_lien_tiep": 0,
            "ngung_tu_dang_nhap": False,
            "can_nguoi": False,
            "ma_ly_do": "", "huong_dan_workspace_mac_dinh": False,
            "novnc_da_cap_ve": False, "t2_xac_minh": False,
            "t2_da_thu": [],
            "tang_da_chay": [], "tang_bo_qua": {}, "tang_ket_qua": {},
            "tinh_huong": None, "luot_id": "", "tang_chi_tiet": []}


def _trang_thai_mac_dinh() -> dict:
    return {"hong_b_lien_tiep": 0, "hong_d_lien_tiep": 0,
            "ngung_tu_dang_nhap": False,
            "can_nguoi": False, "huong_dan": "", "ly_do": "",
            "tang_da_chay": [], "tang_bo_qua": {}, "tang_ket_qua": {},
            "tinh_huong": None, "luot_id": "", "tang_chi_tiet": []}


def _trinh_bay_trang_thai(tt: dict, khoa_trang_thai: str) -> dict:
    """Dựng các chuỗi trả ra từ trường cấu trúc; không dùng văn bản đã lưu."""
    ra = _trang_thai_mac_dinh()
    for k in ra:
        if k in tt:
            ra[k] = list(tt[k]) if k == "tang_da_chay" and isinstance(tt[k], list) else (
                dict(tt[k]) if k in ("tang_bo_qua", "tang_ket_qua")
                and isinstance(tt[k], dict) else (
                    _chuan_hoa_cac_ban_ghi(tt[k]) if k == "tang_chi_tiet"
                    else tt[k]))
    ra["luot_id"] = _luot_id_an_toan(tt.get("luot_id"))
    ra["huong_dan"] = ""
    ra["ly_do"] = ""
    if not tt["can_nguoi"]:
        return ra

    ma_ly_do = tt["ma_ly_do"] if tt["ma_ly_do"] in _MA_LY_DO_CHO_PHEP \
        else _MA_LY_DO_MAC_DINH
    ly_do = _MA_LY_DO_CHO_PHEP[ma_ly_do]
    co_tien_trinh = any((tt["tang_da_chay"], tt["tang_bo_qua"], tt["tang_ket_qua"]))
    tom_tat = _tom_tat_tien_trinh(
        tt["tang_da_chay"], tt["tang_bo_qua"], tt["tang_ket_qua"]
    ) if co_tien_trinh else ""
    ra["ly_do"] = f"{ly_do}; {tom_tat}" if tom_tat else ly_do

    tinh_huong = tt["tinh_huong"]
    huong_dan = _HUONG_DAN_TINH_HUONG.get(tinh_huong)
    if huong_dan is None and tt["huong_dan_workspace_mac_dinh"]:
        module_id, sep, khoa = khoa_trang_thai.partition("\x00")
        ho_so = f"{module_id}-{khoa}" if sep and _MAU_KHOA.fullmatch(module_id) \
            and _MAU_KHOA.fullmatch(khoa) else ""
        if ho_so and _MAU_ID_WORKSPACE_NOVNC.fullmatch(ho_so):
            huong_dan = (
                f"Tài khoản cần bạn thao tác trực tiếp ({ly_do}). "
                f"Hãy mở noVNC cho workspace «{ho_so}» "
                "rồi đăng nhập tay; xong quay lại bấm «Đã xử lý xong»."
            )
    if huong_dan is None:
        huong_dan = _HUONG_DAN_CAN_NGUOI
    if tt["t2_xac_minh"] and tinh_huong is None:
        huong_dan = _HUONG_DAN_T2_XAC_MINH + " " + huong_dan
    if tt["t2_da_thu"]:
        huong_dan += " Đã thử: " + " → ".join(tt["t2_da_thu"]) + "."
    if tom_tat:
        huong_dan += f" {tom_tat}"
    ra["huong_dan"] = huong_dan
    return ra


def lay_trang_thai(module_id: str, khoa: str) -> dict:
    """Trạng thái khôi phục của một tài khoản (bản sao; không thấy → mặc định)."""
    du_lieu = _doc_tat_ca()
    tt = du_lieu.get(_khoa_ben(du_lieu, module_id, khoa))
    if not isinstance(tt, dict):
        return _trang_thai_mac_dinh()
    return _trinh_bay_trang_thai(tt, _khoa_trang_thai(module_id, khoa))


def _ban_ghi_tho(du_lieu: dict, module_id: str, khoa: str) -> dict:
    muc = du_lieu.get(_khoa_ben(du_lieu, module_id, khoa))
    return muc if isinstance(muc, dict) else _muc_trang_thai_mac_dinh()


def _co_the_tiep_tuc_sau_can_nguoi(module_id: str, khoa: str,
                                   ban_ghi: dict | None = None) -> bool:
    """Chỉ cho tiếp tục sau tầng (d) «hết cách» khi còn trong cả hai ngân sách bền.

    Mọi trạng thái cần người do CAPTCHA / thử thách / màn hình cần người / tình huống
    (ma_ly_do != _MA_LY_DO_MAC_DINH hoặc tinh_huong != None) đều dừng hẳn.
    """
    if isinstance(ban_ghi, dict) and "ma_ly_do" in ban_ghi:
        tt = ban_ghi
    else:
        try:
            du_lieu = _doc_tat_ca(nem_khi_hong=True)
        except kho.KhoHong:
            return False
        tt = _ban_ghi_tho(du_lieu, module_id, khoa)
    return (
        tt.get("can_nguoi") is True
        and tt.get("ma_ly_do") == _MA_LY_DO_MAC_DINH
        and tt.get("tinh_huong") is None
        and not tt.get("ngung_tu_dang_nhap")
        and int(tt.get("hong_b_lien_tiep", 0)) < HONG_B_TOI_DA
        and int(tt.get("hong_d_lien_tiep", 0)) < HONG_D_TOI_DA
    )


def ly_do_dung(module_id: str, khoa: str) -> NguyenNhan | None:
    try:
        du_lieu = _doc_tat_ca(nem_khi_hong=True)
    except kho.KhoHong:
        return "can_nguoi"
    tt = _ban_ghi_tho(du_lieu, module_id, khoa)
    if tt["ngung_tu_dang_nhap"]:
        return "ngung_sau_hai_loi"
    return "can_nguoi" if tt["can_nguoi"] else None


_LUOT_DANG_CHAY: set[tuple[str, str]] = set()
_KHOA_LUOT = threading.Lock()


def _duong_khoa_luot(module_id: str, dinh_danh: str) -> Path:
    """Đường tệp khoá single-flight liên tiến trình (băm cố định, an toàn đường dẫn)."""
    bam = hashlib.sha256(f"{module_id}\x00{dinh_danh}".encode("utf-8")).hexdigest()[:32]
    thu_muc = kho.thu_muc_du_lieu() / "bi_mat" / ".luot"
    thu_muc.mkdir(parents=True, exist_ok=True)
    try:
        os.chmod(thu_muc.parent, 0o700)
        os.chmod(thu_muc, 0o700)
    except OSError:
        pass
    return thu_muc / f"{bam}.lock"


@contextlib.contextmanager
def giu_luot(module_id: str, khoa: str, *, cho_phep_kiem: bool = False,
             cho_phep_tiep_tuc: bool = False, bo_qua_chot: bool = False,
             module=None, ban_ghi: dict | None = None):
    """Giữ một lượt kiểm/khôi phục cho một tài khoản (single-flight liên luồng + liên tiến trình)."""
    dinh_danh = gan_danh_tinh(module_id, khoa, module=module, ban_ghi=ban_ghi)
    key = (module_id, dinh_danh)
    fd_luot: int | None = None
    with _KHOA_LUOT:
        with _khoa_giao_dich():
            try:
                du_lieu = _doc_tat_ca(nem_khi_hong=True)
            except kho.KhoHong:
                du_lieu = None
        if bo_qua_chot:
            ly_do = None
        elif du_lieu is None:
            ly_do = "can_nguoi"
        else:
            tt = _ban_ghi_tho(du_lieu, module_id, khoa)
            if tt["ngung_tu_dang_nhap"]:
                ly_do = "ngung_sau_hai_loi"
            elif tt["can_nguoi"]:
                ly_do = "can_nguoi"
            else:
                ly_do = None
            if ly_do == "can_nguoi" and cho_phep_tiep_tuc \
                    and _co_the_tiep_tuc_sau_can_nguoi(module_id, khoa, tt):
                ly_do = None
            elif cho_phep_kiem and ly_do == "ngung_sau_hai_loi" \
                    and not tt["can_nguoi"]:
                ly_do = None
        if ly_do is None:
            # Một lượt đã giữ trước khi biết danh tính vẫn phải được nhận ra
            # sau khi caller khác vừa xác nhận liên kết cho khóa đó.
            du_lieu_kiem = du_lieu if du_lieu is not None else {}
            dich = _khoa_trang_thai(module_id, dinh_danh)
            if any(mid == module_id and (
                    k == khoa or k == dinh_danh
                    or _khoa_ben(du_lieu_kiem, mid, k) == dich)
                   for mid, k in _LUOT_DANG_CHAY):
                ly_do = "dang_chay"
            else:
                # Khoá tệp không chặn cho single-flight liên tiến trình (đa worker).
                duong_lock = _duong_khoa_luot(module_id, dinh_danh)
                fd = os.open(duong_lock, os.O_CREAT | os.O_RDWR, 0o600)
                try:
                    os.fchmod(fd, 0o600)
                    fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
                    fd_luot = fd
                    _LUOT_DANG_CHAY.add(key)
                except BlockingIOError:
                    os.close(fd)
                    ly_do = "dang_chay"
                except BaseException:
                    os.close(fd)
                    raise
    try:
        yield ly_do
    finally:
        if ly_do is None:
            with _KHOA_LUOT:
                _LUOT_DANG_CHAY.discard(key)
                if fd_luot is not None:
                    try:
                        fcntl.flock(fd_luot, fcntl.LOCK_UN)
                    finally:
                        os.close(fd_luot)


def _cap_nhat(module_id: str, khoa: str, **truong) -> dict:
    # Đọc-sửa-ghi phải là một giao dịch: vòng nền và request API có thể cùng
    # cập nhật các khóa khác nhau trong cùng kho trạng thái.
    with _khoa_giao_dich():
        try:
            du_lieu = _doc_tat_ca(nem_khi_hong=True)
        except kho.KhoHong:
            return _trang_thai_mac_dinh()
        khoa_tt = _khoa_ben(du_lieu, module_id, khoa)
        tt = dict(du_lieu.get(khoa_tt, _muc_trang_thai_mac_dinh()))
        tt.update(truong)
        du_lieu[khoa_tt] = tt
        _ghi_tat_ca(du_lieu)
        return _trinh_bay_trang_thai(_chuan_hoa_muc_trang_thai(tt, True), khoa_tt)


def _tang_hong_b(module_id: str, khoa: str) -> int:
    with _khoa_giao_dich():
        tt = lay_trang_thai(module_id, khoa)
        return _cap_nhat(module_id, khoa,
                          hong_b_lien_tiep=tt["hong_b_lien_tiep"] + 1)["hong_b_lien_tiep"]


def _tang_hong_d(module_id: str, khoa: str) -> int:
    with _khoa_giao_dich():
        try:
            du_lieu = _doc_tat_ca(nem_khi_hong=True)
        except kho.KhoHong:
            return HONG_D_TOI_DA
        tt = _ban_ghi_tho(du_lieu, module_id, khoa)
        return min(HONG_D_TOI_DA, int(tt.get("hong_d_lien_tiep", 0)) + 1)


def ghi_ket_qua_dang_nhap(module_id: str, khoa: str, ket_qua: Any) -> int:
    """Chốt/budget chung tại biên một lượt đăng nhập; hạ tầng không đốt lượt."""
    def lay(ten, mac_dinh=None):
        return ket_qua.get(ten, mac_dinh) if isinstance(ket_qua, dict) else getattr(
            ket_qua, ten, mac_dinh)

    kq = _chuan_hoa_ket_qua(KetQuaKhoiPhuc(
        thanh_cong=lay("thanh_cong", False), ma_loi=lay("ma_loi", ""),
        can_nguoi=lay("can_nguoi", False), ma_trang_thai=lay("ma_trang_thai"),
        nguon_loi=lay("nguon_loi", "khong_xac_dinh"),
        nguyen_nhan=lay("nguyen_nhan", "khong_xac_dinh")), TANG_B)
    with _khoa_giao_dich():
        if kq.can_nguoi:
            dat_can_nguoi(module_id, khoa)
        elif kq.thanh_cong:
            # Thao tác kiểm/token không được mở chốt người vừa đặt trong lúc chờ.
            if ly_do_dung(module_id, khoa) is None:
                _dat_lai_hong_b(module_id, khoa)
        elif (kq.nguon_loi not in ("cau_hinh", "mang", "parser", "dich_vu_phu")
              and kq.nguyen_nhan in ("phien_bi_tu_choi", "khong_xac_dinh")
              and (kq.ma_trang_thai is None or kq.ma_trang_thai == 401)):
            _tang_hong_b(module_id, khoa)
        return lay_trang_thai(module_id, khoa)["hong_b_lien_tiep"]


def _dat_lai_hong_b(module_id: str, khoa: str) -> None:
    _cap_nhat(module_id, khoa, hong_b_lien_tiep=0)


def dat_can_nguoi(module_id: str, khoa: str, *,
                  tinh_huong: str | None = None) -> None:
    """Tín hiệu từ module/vòng nền; chỉ lõi dựng lý do và hướng dẫn công khai."""
    if not isinstance(tinh_huong, str) or tinh_huong not in _HUONG_DAN_TINH_HUONG:
        tinh_huong = None
    _cap_nhat(module_id, khoa, can_nguoi=True, ma_ly_do="can_nguoi",
              huong_dan_workspace_mac_dinh=False, novnc_da_cap_ve=False,
              t2_xac_minh=False, t2_da_thu=[], tinh_huong=tinh_huong,
              tang_da_chay=[], tang_bo_qua={}, tang_ket_qua={})


def xoa_can_nguoi(module_id: str, khoa: str) -> None:
    """Người đã xử lý tay xong → xoá trạng thái can_nguoi và bộ đếm."""
    _cap_nhat(module_id, khoa, can_nguoi=False, ma_ly_do="",
              huong_dan_workspace_mac_dinh=False, novnc_da_cap_ve=False,
              t2_xac_minh=False, t2_da_thu=[],
              hong_b_lien_tiep=0, hong_d_lien_tiep=0,
              ngung_tu_dang_nhap=False,
              tang_da_chay=[], tang_bo_qua={}, tang_ket_qua={},
              tinh_huong=None)


def xoa_can_nguoi_theo_khoa(khoa: str) -> None:
    """Xoá chốt/bộ đếm hỏng cho cùng một mã tài khoản lưu ở mọi module sở hữu.

    Khi tài khoản lưu chưa gắn module_id lúc tạo (module_id="") nhưng được thử
    qua một module cụ thể, chốt nằm dưới (<module_id>, id_). Đổi mật khẩu hoặc
    xoá tài khoản phải đặt lại mọi mục của chính id_ đó trong một giao dịch.
    """
    kiem_khoa(khoa)
    duoi = f"\x00{khoa}"
    with _khoa_giao_dich():
        try:
            du_lieu = _doc_tat_ca(nem_khi_hong=True)
        except kho.KhoHong:
            return
        cac_dich = set()
        for k in list(du_lieu):
            if k.endswith(duoi):
                mid = k[:-len(duoi)]
                cac_dich.add(_khoa_ben(du_lieu, mid, khoa))
        if not cac_dich:
            return
        for dich in cac_dich:
            du_lieu[dich] = _muc_trang_thai_mac_dinh()
        _ghi_tat_ca(du_lieu)


# ── Mở noVNC ─────────────────────────────────────────────────────────────────

def mo_novnc_mac_dinh(module_id: str, ho_so: str,
                      nguoi_dung_id: str | None = None) -> str | None:
    """Cấp vé noVNC cho workspace và trả đường mở. Vé không bao giờ vào log.

    Trả None nếu không cấp được vé (workspace chưa mở) — người gọi vẫn trả
    hướng dẫn chữ cho người dùng.
    """
    try:
        from app import novnc
        ve = novnc.cap_ve(module_id, ho_so, nguoi_dung_id)
    except Exception as e:
        log.warning("khoi-phuc: không cấp được vé noVNC cho %s/%s: %s",
                    module_id, ho_so, type(e).__name__)
        return None
    return f"/novnc/dang-nhap?ve={ve}"


# ── Bộ máy chính ─────────────────────────────────────────────────────────────

def _id_cua_module(module: Any) -> str:
    manifest = getattr(module, "manifest", None)
    if isinstance(manifest, dict):
        for truong in ("id", "tien_to"):
            gia_tri = manifest.get(truong)
            if isinstance(gia_tri, str) and gia_tri:
                return gia_tri
    return type(module).__name__


def _tom_tat_tien_trinh(tang_da_chay: list[str], tang_bo_qua: dict[str, str],
                        tang_ket_qua: dict[str, str]) -> str:
    phan = []
    if tang_da_chay:
        phan.append("Đã chạy " + ", ".join(f"tầng ({t})" for t in tang_da_chay))
    else:
        phan.append("Chưa chạy tầng khôi phục nào")
    phan.extend(f"kết quả tầng ({t}): {ket_qua}" for t, ket_qua in tang_ket_qua.items())
    phan.extend(f"bỏ qua tầng ({t}): {ly_do}" for t, ly_do in tang_bo_qua.items())
    return "; ".join(phan) + "."


def _tao_ban_ghi_tang(tang: str, trang_thai: str, ket_qua: str, *,
                       ma_loi: str = "", ma_trang_thai: int | None = None,
                       nguon_loi: NguonLoi = "dieu_phoi",
                       nguyen_nhan: NguyenNhan = "khong_xac_dinh",
                       luc_bat_dau: float | None = None) -> dict:
    if type(ma_trang_thai) is not int or not 100 <= ma_trang_thai <= 599:
        ma_trang_thai = None
    ms = max(0, round((time.perf_counter() - luc_bat_dau) * 1000)) \
        if luc_bat_dau is not None else 0
    ma_loi_sach = _ma_loi_ban_ghi_an_toan(ma_loi, "loi_khong_ro")
    if not ma_loi and ket_qua == "thanh_cong":
        ma_loi_sach = "thanh_cong"
    elif not ma_loi and ket_qua == "bo_qua":
        ma_loi_sach = "bo_qua"
    return {
        "tang": tang,
        "trang_thai": trang_thai if trang_thai in _TRANG_THAI_BAN_GHI else "bo_qua",
        "ket_qua": ket_qua if ket_qua in _KET_QUA_BAN_GHI else "bo_qua",
        "ma_loi": ma_loi_sach,
        "ma_trang_thai": ma_trang_thai,
        "nguon_loi": _nguon_loi_an_toan(nguon_loi, "dieu_phoi"),
        "nguyen_nhan": _nguyen_nhan_an_toan(nguyen_nhan),
        "luc": _luc_utc(),
        "ms": min(ms, 3_600_000),
    }


def _ghi_ban_ghi_tang(module_id: str, luot_id: str, ban_ghi: dict) -> None:
    """Ghi sự kiện cấu trúc đã chuẩn hoá; không có định danh hay chuỗi module."""
    nhat_ky.ghi(
        "quan_tri", "canh_bao" if ban_ghi["ket_qua"] == "can_nguoi" else "thong_tin",
        f"Khôi phục tầng {ban_ghi['tang']}: {ban_ghi['ket_qua']}.",
        module=module_id,
        luot_id=luot_id,
        **ban_ghi,
    )


def _gan_tien_trinh(kq: KetQuaKhoiPhuc, tang_da_chay: list[str],
                    tang_bo_qua: dict[str, str],
                    tang_ket_qua: dict[str, str]) -> KetQuaKhoiPhuc:
    tien_trinh = _tom_tat_tien_trinh(tang_da_chay, tang_bo_qua, tang_ket_qua)
    return replace(kq, huong_dan=" ".join(x for x in (kq.huong_dan, tien_trinh) if x),
                   tang_da_chay=list(tang_da_chay), tang_bo_qua=dict(tang_bo_qua),
                   tang_ket_qua=dict(tang_ket_qua))


async def _vao_can_nguoi(module_id: str, khoa: str, ma_ly_do: str,
                         mo_novnc=None, nguoi_dung_id: str | None = None,
                         ho_so: str | None = None,
                          tang_da_chay: list[str] | None = None,
                          tang_bo_qua: dict[str, str] | None = None,
                          tang_ket_qua: dict[str, str] | None = None, *,
                          luot_id: str = "",
                          tang_chi_tiet: list[dict] | None = None,
                          nguon_loi: NguonLoi = "dieu_phoi",
                          nguyen_nhan: NguyenNhan = "het_duong",
                          t2_xac_minh: bool = False,
                         t2_da_thu: list[str] | None = None,
                         tinh_huong: str | None = None) -> KetQuaKhoiPhuc:
    """Tầng (d): ghi trạng thái can_nguoi, mở noVNC, trả hướng dẫn tiếng Việt."""
    bat_dau_d = time.perf_counter()
    ghi_tien_trinh = any(x is not None for x in
                         (tang_da_chay, tang_bo_qua, tang_ket_qua))
    tang_da_chay = list(tang_da_chay or [])
    tang_bo_qua = dict(tang_bo_qua or {})
    tang_ket_qua = dict(tang_ket_qua or {})
    tang_chi_tiet = list(tang_chi_tiet or [])
    luot_id = _luot_id_an_toan(luot_id) or _tao_luot_id()
    t2_da_thu = [x for x in (t2_da_thu or [])
                 if isinstance(x, str) and x in _CAC_LUOT_T2_CHO_PHEP][:6]
    if ghi_tien_trinh:
        if TANG_D not in tang_da_chay:
            tang_da_chay.append(TANG_D)
        tien_trinh = _tom_tat_tien_trinh(tang_da_chay, tang_bo_qua, tang_ket_qua)
    else:
        tien_trinh = ""
    ho_so = ho_so or f"{module_id}-{khoa}"
    # NV94-d: workspace noVNC ("<module>-<khoa>") dùng khuôn RỘNG tương thích
    # ngược — khuôn hex thuần chỉ áp cho đường điều khiển trình duyệt thật.
    if not isinstance(ho_so, str) or not _MAU_ID_WORKSPACE_NOVNC.fullmatch(ho_so):
        ho_so = f"{module_id}-mac-dinh"
    if not isinstance(tinh_huong, str) or tinh_huong not in _HUONG_DAN_TINH_HUONG:
        tinh_huong = None
    if not isinstance(ma_ly_do, str) or ma_ly_do not in _MA_LY_DO_CHO_PHEP:
        ma_ly_do = _MA_LY_DO_MAC_DINH
    ly_do = _MA_LY_DO_CHO_PHEP[ma_ly_do]
    url = None
    if tinh_huong not in ("ho_so_dang_mo", "anh_xa_thieu", "cau_hinh_thieu"):
        mo = mo_novnc or mo_novnc_mac_dinh
        try:
            url = mo(module_id, ho_so, nguoi_dung_id)
        except Exception as e:
            log.warning("khoi-phuc: mở noVNC lỗi: %s", type(e).__name__)
    if ghi_tien_trinh and not any(m.get("tang") == TANG_D for m in tang_chi_tiet):
        ban_ghi_d = _tao_ban_ghi_tang(
            TANG_D, "da_chay", "can_nguoi", ma_loi=MA_CAN_NGUOI,
            nguon_loi="dieu_phoi", nguyen_nhan="can_nguoi",
            luc_bat_dau=bat_dau_d)
        tang_chi_tiet.append(ban_ghi_d)
        _ghi_ban_ghi_tang(module_id, luot_id, ban_ghi_d)
    huong_dan = _HUONG_DAN_TINH_HUONG.get(tinh_huong)
    if huong_dan is None:
        huong_dan = (
            f"Tài khoản cần bạn thao tác trực tiếp ({ly_do}). "
            f"Hãy mở noVNC cho workspace «{ho_so}»"
            + (" theo đường đã cấp" if url else "")
            + " rồi đăng nhập tay; xong quay lại bấm «Đã xử lý xong»."
        )
    if t2_xac_minh and tinh_huong is None:
        huong_dan = _HUONG_DAN_T2_XAC_MINH + " " + huong_dan
    if tien_trinh:
        huong_dan = f"{huong_dan} {tien_trinh}"
    if t2_da_thu:
        huong_dan += " Đã thử: " + " → ".join(t2_da_thu) + "."
    with _khoa_giao_dich():
        hong_d_moi = (_tang_hong_d(module_id, khoa)
                      if ma_ly_do == _MA_LY_DO_MAC_DINH and tinh_huong is None
                      else 0)
        _cap_nhat(module_id, khoa, can_nguoi=True, ma_ly_do=ma_ly_do,
                  hong_d_lien_tiep=hong_d_moi,
                  huong_dan_workspace_mac_dinh=tinh_huong is None and ho_so == f"{module_id}-{khoa}",
                  novnc_da_cap_ve=bool(url), t2_xac_minh=t2_xac_minh,
                  t2_da_thu=t2_da_thu,
                  tinh_huong=tinh_huong, tang_da_chay=tang_da_chay,
                  tang_bo_qua=tang_bo_qua, tang_ket_qua=tang_ket_qua,
                  luot_id=luot_id, tang_chi_tiet=tang_chi_tiet)
    if tien_trinh:
        log.warning("khoi-phuc: module %s can_nguoi (%s; %s)",
                    module_id, ly_do, tien_trinh)
    else:
        log.warning("khoi-phuc: module %s can_nguoi (%s)", module_id, ly_do)
    return KetQuaKhoiPhuc(False, tang=TANG_D, ma_loi=MA_CAN_NGUOI,
                          can_nguoi=True, huong_dan=huong_dan, url_novnc=url,
                          tang_da_chay=tang_da_chay, tang_bo_qua=tang_bo_qua,
                          tang_ket_qua=tang_ket_qua, tinh_huong=tinh_huong,
                          luot_id=luot_id, tang_chi_tiet=tang_chi_tiet,
                          nguon_loi=_nguon_loi_an_toan(nguon_loi, "dieu_phoi"),
                          nguyen_nhan=_nguyen_nhan_an_toan(nguyen_nhan))


async def khoi_phuc(module: Any, tai_khoan: TaiKhoanCanKhoiPhuc, *,
                    trinh_duyet: BoDieuKhienTrinhDuyet | None = None,
                    dung_mat_khau_luu: bool = True,
                    mo_novnc=None,
                    nguoi_dung_id: str | None = None,
                    dang_chay: dict | None = None,
                    tao_trinh_duyet=None, dinh_ky: bool = False,
                    cho_phep_tiep_tuc: bool = False,
                    module_id: str | None = None) -> KetQuaKhoiPhuc:
    try:
        mid = kiem_khoa(module_id) if module_id else _id_cua_module(module)
        khoa = kiem_khoa(tai_khoan.khoa)
        with giu_luot(mid, khoa, cho_phep_kiem=not dinh_ky,
                      cho_phep_tiep_tuc=cho_phep_tiep_tuc,
                      module=module) as ly_do:
            if ly_do:
                tt = lay_trang_thai(mid, khoa)
                return KetQuaKhoiPhuc(
                    False, tang=TANG_D if tt["can_nguoi"] else None,
                    ma_loi=MA_CAN_NGUOI if tt["can_nguoi"] else ly_do,
                    can_nguoi=tt["can_nguoi"], huong_dan=tt["huong_dan"],
                    luot_id=tt["luot_id"], tang_chi_tiet=tt["tang_chi_tiet"],
                    tinh_huong=tt["tinh_huong"], tang_da_chay=tt["tang_da_chay"],
                    tang_bo_qua=tt["tang_bo_qua"], tang_ket_qua=tt["tang_ket_qua"],
                    nguon_loi="dieu_phoi", nguyen_nhan=ly_do)
            return await _khoi_phuc(
                module, tai_khoan, trinh_duyet=trinh_duyet,
                dung_mat_khau_luu=dung_mat_khau_luu, mo_novnc=mo_novnc,
                nguoi_dung_id=nguoi_dung_id, dang_chay=dang_chay,
                tao_trinh_duyet=tao_trinh_duyet, dinh_ky=dinh_ky,
                cho_phep_tiep_tuc=cho_phep_tiep_tuc, module_id=mid)
    finally:
        if tai_khoan.mat_khau is not None:
            tai_khoan.mat_khau.xoa()
        if getattr(tai_khoan, "totp", None) is not None:
            try:
                tai_khoan.totp.xoa()
            except Exception as e:
                log.warning("khoi-phuc: xoá TOTP tạm lỗi: %s", type(e).__name__)


async def _khoi_phuc(module, tai_khoan, *, trinh_duyet, dung_mat_khau_luu,
                     mo_novnc, nguoi_dung_id, dang_chay, tao_trinh_duyet,
                     dinh_ky, cho_phep_tiep_tuc=False, module_id: str | None = None) -> KetQuaKhoiPhuc:
    """Chạy các tầng khôi phục rẻ → đắt cho một tài khoản.

    - `tai_khoan.mat_khau`: mật khẩu tạm của lần gọi này (BiMatTam) — bị engine
      xoá khỏi bộ nhớ ngay sau khi tầng (b) dùng xong. None +
      `dung_mat_khau_luu=True` → hỏi module `mat_khau_da_luu(khoa)` (bản sao
      module đưa ra cũng bị engine xoá); «chỉ dùng cookie» thì đặt cả hai về
      tắt/bỏ qua.
    - `trinh_duyet`: bộ điều khiển trình duyệt cho tầng (b); None thì module tự
      quyết (thường → can_nguoi kèm hướng dẫn mở noVNC).
    - `dang_chay`: ánh xạ id → thể hiện module đang chạy (NV92 P1). Khi
      `trinh_duyet` là None mà có `dang_chay`, lõi TỰ lấy bộ điều khiển thật
      qua cầu nối `lay_trinh_duyet_that` (hồ sơ hex lấy từ bản ghi danh tính
      qua `danh_tinh_id_cua(khoa)` — NV94-d); không lấy được → giữ None
      (đóng cửa, không đoán).
    - Không ném ngoại lệ của module ra ngoài: tầng hỏng thì sang tầng kế.
    """
    module_id = module_id or _id_cua_module(module)
    khoa = kiem_khoa(tai_khoan.khoa)
    td_tu_cau_noi = False  # NV92 P1: bộ điều khiển do lõi tự lấy → lõi tự giành/nhả
    if trinh_duyet is None and dang_chay is not None and tao_trinh_duyet is None:
        # NV92 P1 + NV94-d: người gọi chưa có bộ điều khiển → thử cầu nối lõi.
        # Hồ sơ THẬT (hex) đi qua danh tính, không đoán từ "<module>-<hex>".
        ho_so = _ho_so_that_cua(module, khoa)
        td = lay_trinh_duyet_that(ho_so or "", dang_chay)
        if td is not None:
            trinh_duyet = td
            td_tu_cau_noi = True
            log.info("khoi-phuc: module %s dùng cầu nối trình duyệt thật", module_id)
    log.info("khoi-phuc: bắt đầu module=%s", module_id)
    ma_loi_cuoi = ""
    ma_loi_phien = ""  # Chỉ giữ bằng chứng phiên bị provider từ chối, tách khỏi lỗi dịch vụ.
    tang_da_chay: list[str] = []
    tang_bo_qua: dict[str, str] = {}
    tang_ket_qua: dict[str, str] = {}
    luot_id = _tao_luot_id()
    tang_chi_tiet: list[dict] = []
    nguon_loi_cuoi: NguonLoi = "khong_xac_dinh"
    nguyen_nhan_cuoi: NguyenNhan = "khong_xac_dinh"
    hoan_khoi_phuc = False
    tinh_huong = None

    def ghi_tang(tang: str, trang_thai: str, ket_qua: str, *,
                 ma_loi: str = "", ma_trang_thai: int | None = None,
                 nguon_loi: NguonLoi = "dieu_phoi",
                 nguyen_nhan: NguyenNhan = "khong_xac_dinh",
                 luc_bat_dau: float | None = None) -> None:
        ban_ghi = _tao_ban_ghi_tang(
            tang, trang_thai, ket_qua, ma_loi=ma_loi,
            ma_trang_thai=ma_trang_thai, nguon_loi=nguon_loi,
            nguyen_nhan=nguyen_nhan, luc_bat_dau=luc_bat_dau)
        tang_chi_tiet.append(ban_ghi)
        _ghi_ban_ghi_tang(module_id, luot_id, ban_ghi)

    def bo_qua_tang(tang: str, nguyen_nhan: NguyenNhan = "khong_xac_dinh",
                    nguon_loi: NguonLoi = "dieu_phoi") -> None:
        ghi_tang(tang, "bo_qua", "bo_qua", ma_loi="bo_qua",
                 nguon_loi=nguon_loi, nguyen_nhan=nguyen_nhan)

    def ghi_ket_qua_tang(kq_tang: KetQuaKhoiPhuc, ket_qua: str,
                         luc_bat_dau: float | None = None) -> None:
        ghi_tang(kq_tang.tang or "a", "da_chay", ket_qua,
                 ma_loi=kq_tang.ma_loi, ma_trang_thai=kq_tang.ma_trang_thai,
                 nguon_loi=kq_tang.nguon_loi, nguyen_nhan=kq_tang.nguyen_nhan,
                 luc_bat_dau=luc_bat_dau)

    def ket_qua_cuoi(kq_cuoi: KetQuaKhoiPhuc) -> KetQuaKhoiPhuc:
        cac_ban_ghi = _chuan_hoa_cac_ban_ghi(
            kq_cuoi.tang_chi_tiet or tang_chi_tiet)
        kq_cuoi = replace(kq_cuoi, luot_id=luot_id,
                          tang_chi_tiet=cac_ban_ghi)
        _cap_nhat(module_id, khoa, luot_id=luot_id,
                  tang_chi_tiet=cac_ban_ghi)
        return kq_cuoi

    # ── Tầng (a): làm mới phiên/token bằng cookie đang có ──
    lam_moi = getattr(module, "lam_moi_phien", None)
    if callable(lam_moi):
        tang_da_chay.append(TANG_A)
        bat_dau_a = time.perf_counter()
        kq = await _goi_an_toan(lam_moi, TANG_A, khoa, module=module)
        if kq.can_nguoi:
            tang_ket_qua[TANG_A] = "cần người xử lý"
            tang_bo_qua[TANG_B] = "dừng sau tín hiệu cần người ở tầng (a)"
            tang_bo_qua[TANG_C] = "dừng sau tín hiệu cần người ở tầng (a)"
            ghi_ket_qua_tang(kq, "can_nguoi", bat_dau_a)
            bo_qua_tang(TANG_B, "can_nguoi")
            bo_qua_tang(TANG_C, "can_nguoi")
            return ket_qua_cuoi(await _vao_can_nguoi(module_id, khoa, "man_hinh_can_nguoi",
                                        mo_novnc, nguoi_dung_id,
                                        _ho_so_cua(module, module_id, khoa),
                                        tang_da_chay, tang_bo_qua, tang_ket_qua,
                                         luot_id=luot_id,
                                         tang_chi_tiet=tang_chi_tiet,
                                         nguon_loi=kq.nguon_loi,
                                         nguyen_nhan=kq.nguyen_nhan,
                                         tinh_huong=kq.tinh_huong))
        if kq.thanh_cong:
            tang_ket_qua[TANG_A] = "thành công"
            tang_bo_qua[TANG_B] = "tầng (a) thành công nên không cần chạy tiếp"
            tang_bo_qua[TANG_C] = "tầng (a) thành công nên không cần chạy tiếp"
            tang_bo_qua[TANG_D] = "tầng (a) thành công nên không cần chạy tiếp"
            ghi_ket_qua_tang(kq, "thanh_cong", bat_dau_a)
            bo_qua_tang(TANG_B, "tang_truoc_ok")
            bo_qua_tang(TANG_C, "tang_truoc_ok")
            bo_qua_tang(TANG_D, "tang_truoc_ok")
            if cho_phep_tiep_tuc and _co_the_tiep_tuc_sau_can_nguoi(module_id, khoa):
                xoa_can_nguoi(module_id, khoa)
            else:
                _dat_lai_hong_b(module_id, khoa)
            kq = _gan_tien_trinh(kq, tang_da_chay, tang_bo_qua, tang_ket_qua)
            log.info("khoi-phuc: module %s xong ở tầng (a); %s", module_id,
                     _tom_tat_tien_trinh(tang_da_chay, tang_bo_qua, tang_ket_qua))
            return ket_qua_cuoi(kq)
        ma_loi_cuoi = kq.ma_loi
        nguon_loi_cuoi = kq.nguon_loi
        nguyen_nhan_cuoi = kq.nguyen_nhan
        if kq.nguon_loi == "nha_cung_cap" and kq.nguyen_nhan == "phien_bi_tu_choi":
            ma_loi_phien = kq.ma_loi
        hoan_khoi_phuc = kq.nguyen_nhan in (
            "truy_cap_bi_tu_choi", "loi_mang", "sai_cau_truc", "loi_may_chu",
            "dich_vu_tu_choi", "loi_dich_vu") or kq.nguon_loi in (
            "mang", "parser", "dich_vu_phu")
        tang_ket_qua[TANG_A] = "không thành công"
        ghi_ket_qua_tang(kq, "that_bai", bat_dau_a)
        log.info("khoi-phuc: module %s tầng (a) không thành công", module_id)
        if dinh_ky and (kq.nguon_loi != "nha_cung_cap"
                        or kq.nguyen_nhan != "phien_bi_tu_choi"):
            for tang in (TANG_B, TANG_C, TANG_D):
                bo_qua_tang(tang, kq.nguyen_nhan, kq.nguon_loi)
            return ket_qua_cuoi(_gan_tien_trinh(
                kq, tang_da_chay, tang_bo_qua, tang_ket_qua))
    else:
        tang_bo_qua[TANG_A] = "module không hỗ trợ làm mới phiên"
        bo_qua_tang(TANG_A, "khong_ho_tro")

    # ── Tầng (b): đăng nhập lại tự động bằng mật khẩu đã lưu ──
    tt = lay_trang_thai(module_id, khoa)
    mat_khau_truc_tiep = tai_khoan.mat_khau
    totp_truc_tiep = getattr(tai_khoan, "totp", None)
    mat_khau_kho: BiMatTam | None = None
    totp_kho: Any = None
    try:
        dt = danh_tinh_cua(module, khoa) if tao_trinh_duyet else None
        bat_buoc_so_huu = tao_trinh_duyet is not None and (
            callable(getattr(module, "danh_tinh_id_cua", None))
            or callable(getattr(module, "tai_khoan_cua", None))
            or callable(getattr(module, "liet_ke_tai_khoan", None))
            or bool((getattr(module, "manifest", None) or {}).get("dang_nhap_bang")))
        duoc_chay_b = (
            not tt.get("ngung_tu_dang_nhap")
            and (not tt.get("can_nguoi")
                 or (cho_phep_tiep_tuc
                     and _co_the_tiep_tuc_sau_can_nguoi(module_id, khoa)))
        )
        if hoan_khoi_phuc:
            bo_qua_tang(TANG_B, nguyen_nhan_cuoi, nguon_loi_cuoi)
        elif bat_buoc_so_huu and not (dt and dt.get("ho_so_trinh_duyet") and dt.get("email")):
            tinh_huong = "anh_xa_thieu"
            tang_bo_qua[TANG_B] = "chưa gắn đúng danh tính và hồ sơ trình duyệt của tài khoản"
            bo_qua_tang(TANG_B, "anh_xa_thieu", "cau_hinh")
        elif duoc_chay_b:
            mat_khau_dung = mat_khau_truc_tiep
            totp_dung = totp_truc_tiep
            sso = False
            if dt:
                can_mk = getattr(module, "khoi_phuc_can_mat_khau", None)
                sso = callable(can_mk) and can_mk(khoa, dt["email"]) is False
            ly_do_bo_qua_b = ""
            if mat_khau_dung is None and dung_mat_khau_luu and not sso:
                lay_mk = getattr(module, "mat_khau_da_luu", None)
                if callable(lay_mk):
                    try:
                        mat_khau_kho = lay_mk(khoa)
                    except Exception as e:
                        log.warning("khoi-phuc: đọc mật khẩu lưu lỗi: %s", type(e).__name__)
                        mat_khau_kho = None
                        ly_do_bo_qua_b = "không đọc được mật khẩu đã lưu"
                    if mat_khau_kho is not None and not isinstance(mat_khau_kho, BiMatTam):
                        mat_khau_kho = None
                        ly_do_bo_qua_b = "module không trả mật khẩu lưu theo kiểu an toàn"
                    elif mat_khau_kho is None and not ly_do_bo_qua_b:
                        ly_do_bo_qua_b = "chưa lưu mật khẩu; hãy lưu mật khẩu ở Khu tài khoản hoặc đăng nhập tay"
                    mat_khau_dung = mat_khau_kho
                else:
                    ly_do_bo_qua_b = "module không cung cấp mật khẩu đã lưu"
            elif mat_khau_dung is None and not sso:
                ly_do_bo_qua_b = "không bật dùng mật khẩu đã lưu"
            dang_nhap_td = getattr(module, "dang_nhap_tu_dong", None)
            if dt and dung_mat_khau_luu and not sso and (mat_khau_dung is None or totp_dung is None):
                from app import kho_tai_khoan
                if kho_tai_khoan.tu_dang_nhap_lai_bat():
                    ban_ghi = kho_tai_khoan.tim_theo_email(dt["email"], module_id)
                    if (ban_ghi and kho_tai_khoan.ho_so_cua(ban_ghi) == dt["ho_so_trinh_duyet"]
                            and ban_ghi.get("trang_thai") != kho_tai_khoan.TRANG_THAI_TAM_DUNG):
                        bi_mat = kho_tai_khoan.lay_bi_mat_dang_nhap(ban_ghi["id"])
                        if bi_mat:
                            mk_tu_kho, totp_tu_kho = bi_mat
                            if mat_khau_dung is None:
                                mat_khau_kho = mk_tu_kho
                                mat_khau_dung = mk_tu_kho
                            elif mk_tu_kho is not None:
                                mk_tu_kho.xoa()
                            if totp_dung is None and totp_tu_kho is not None:
                                totp_kho = totp_tu_kho
                                totp_dung = totp_tu_kho
                            elif totp_tu_kho is not None:
                                totp_tu_kho.xoa()
            if totp_dung is None and not sso:
                lay_totp = getattr(module, "totp_da_luu", None)
                if callable(lay_totp):
                    try:
                        email_tra = dt["email"] if dt else tai_khoan.email
                        totp_kho = lay_totp(khoa) or (lay_totp(email_tra) if email_tra else None)
                        totp_dung = totp_kho
                    except Exception as e:
                        log.warning("khoi-phuc: đọc TOTP lưu lỗi: %s", type(e).__name__)
            if bat_buoc_so_huu and callable(dang_nhap_td) and (mat_khau_dung or sso):
                trinh_duyet = tao_trinh_duyet(module, dt["ho_so_trinh_duyet"], dang_chay)
                td_tu_cau_noi = trinh_duyet is not None
            if not callable(dang_nhap_td):
                tang_bo_qua[TANG_B] = "module không hỗ trợ đăng nhập tự động"
                bo_qua_tang(TANG_B, "khong_ho_tro")
            elif mat_khau_dung is None and not sso:
                tang_bo_qua[TANG_B] = ly_do_bo_qua_b or "không có mật khẩu để đăng nhập tự động"
                bo_qua_tang(TANG_B, "thieu_mat_khau")
            elif bat_buoc_so_huu and not td_tu_cau_noi:
                tinh_huong = "cau_hinh_thieu"
                tang_bo_qua[TANG_B] = "chưa cấu hình được bộ điều khiển cho hồ sơ đã gắn"
                bo_qua_tang(TANG_B, "cau_hinh_thieu", "dich_vu_phu")
            else:
                # NV94-b: quy tắc tín hiệu cấu trúc và tín hiệu thử thách do module khai (mã mở).
                quy_tac_b = _quy_tac_cua(module)
                chan_thu_thach_b = _tin_hieu_thu_thach_cua(module)

                async def _thu_thach_con() -> bool:
                    """Còn tín hiệu thử thách truy cập không (đọc an toàn).

                    CAPTCHA/thử thách truy cập/xác minh thiết bị luôn dừng ngay;
                    2FA chỉ dừng khi KHÔNG có TOTP đã lưu để tự điền.
                    """
                    if trinh_duyet is None:
                        return False
                    th = await _tin_hieu_an_toan(trinh_duyet, quy_tac_b)
                    chan = set(chan_thu_thach_b)
                    if totp_dung is None:
                        chan.add("2fa")
                    return bool(chan & th)

                async def _can_nguoi_thu_thach():
                    tang_bo_qua[TANG_B] = "dừng do thử thách cần người xử lý trước khi đăng nhập tự động"
                    tang_bo_qua[TANG_C] = "dừng sau tín hiệu cần người ở tầng (b)"
                    tang_ket_qua[TANG_B] = "cần người xử lý trước khi đăng nhập tự động"
                    bo_qua_tang(TANG_B, "thu_thach")
                    bo_qua_tang(TANG_C, "thu_thach")
                    return ket_qua_cuoi(await _vao_can_nguoi(
                        module_id, khoa, "thu_thach_truy_cap",
                        mo_novnc, nguoi_dung_id,
                         _ho_so_cua(module, module_id, khoa),
                         tang_da_chay, tang_bo_qua, tang_ket_qua,
                         luot_id=luot_id,
                         tang_chi_tiet=tang_chi_tiet,
                         nguon_loi="dieu_phoi",
                         nguyen_nhan="thu_thach",
                         tinh_huong=kq_b.tinh_huong if kq_b else None))

                tk_b = TaiKhoanCanKhoiPhuc(khoa=khoa, email=dt["email"] if dt else tai_khoan.email,
                                           mat_khau=mat_khau_dung, totp=totp_dung)
                kq_b: KetQuaKhoiPhuc | None = None
                if td_tu_cau_noi:
                    # Bộ điều khiển do lõi tự lấy → lõi giành/nhả quyền cho
                    # đúng lượt này; người gọi tự đưa thì tự quản vòng đời.
                    # NV94-P3: dùng xong DONG luôn (đóng httpx.Client, chống
                    # rò rỉ socket — mỗi lượt một thể hiện mới).
                    try:
                        async with phien_dieu_khien_that(trinh_duyet):
                            # NV94-P3: kiểm tín hiệu SAU khi đã giành quyền.
                            # (Trước đây kiểm trước khi giành → với trình duyệt
                            # thật luôn 409 và bị nuốt thành «không thử thách».)
                            if await _thu_thach_con():
                                return await _can_nguoi_thu_thach()
                            tang_da_chay.append(TANG_B)
                            bat_dau_b = time.perf_counter()
                            kq_b = await _goi_an_toan(dang_nhap_td, TANG_B, tk_b,
                                                      trinh_duyet, module=module)
                    except Exception as e:
                        if TANG_B in tang_da_chay:
                            # Đăng nhập đã được gọi; lỗi lúc thoát phiên không
                            # biến tầng (b) thành tầng bị bỏ qua.
                            log.warning("khoi-phuc: kết thúc phiên trình duyệt lỗi: %s",
                                        type(e).__name__)
                            kq_b = kq_b or KetQuaKhoiPhuc(
                                False, tang=TANG_B, ma_loi="loi_module")
                        else:
                            # Chưa gọi đăng nhập: giành/kiểm trình duyệt thất bại.
                            log.warning("khoi-phuc: không giành được trình duyệt: %s",
                                        type(e).__name__)
                            tang_bo_qua[TANG_B] = (
                                "không giành được trình duyệt; đăng nhập tự động chưa chạy")
                            ma = getattr(e, "ma", None)
                            nguyen_nhan = ("dich_vu_tu_choi" if ma in (401, 403)
                                           else "khong_the_kiem_tra")
                            ghi_tang(TANG_B, "bo_qua", "bo_qua", ma_loi="loi_dich_vu",
                                     ma_trang_thai=ma, nguon_loi="dich_vu_phu",
                                     nguyen_nhan=nguyen_nhan)
                            kq_b = KetQuaKhoiPhuc(
                                False, tang=TANG_B, ma_loi="loi_dich_vu",
                                nguon_loi="dich_vu_phu", nguyen_nhan=nguyen_nhan)
                    finally:
                        dong = getattr(trinh_duyet, "dong", None)
                        if callable(dong):
                            try:
                                await dong()
                            except Exception as e:
                                log.warning("khoi-phuc: đóng trình duyệt lỗi: %s",
                                            type(e).__name__)
                    kq = kq_b
                else:
                    # Người gọi tự quản vòng đời trình duyệt: kiểm trước khi
                    # gọi module như cũ (không có giành/409 ở đây).
                    if await _thu_thach_con():
                        return await _can_nguoi_thu_thach()
                    tang_da_chay.append(TANG_B)
                    bat_dau_b = time.perf_counter()
                    kq = await _goi_an_toan(dang_nhap_td, TANG_B, tk_b, trinh_duyet,
                                            module=module)
                if kq.can_nguoi:
                    tang_ket_qua[TANG_B] = "cần người xử lý"
                    tang_bo_qua[TANG_C] = "dừng sau tín hiệu cần người ở tầng (b)"
                    ghi_ket_qua_tang(kq, "can_nguoi", bat_dau_b)
                    bo_qua_tang(TANG_C, "can_nguoi")
                    return ket_qua_cuoi(await _vao_can_nguoi(module_id, khoa, "man_hinh_can_nguoi",
                                                mo_novnc, nguoi_dung_id,
                                                 _ho_so_cua(module, module_id, khoa),
                                                 tang_da_chay, tang_bo_qua, tang_ket_qua,
                                                 luot_id=luot_id,
                                                 tang_chi_tiet=tang_chi_tiet,
                                                 nguon_loi=kq.nguon_loi,
                                                 nguyen_nhan=kq.nguyen_nhan,
                                                 tinh_huong=kq.tinh_huong))
                if kq.thanh_cong:
                    tang_ket_qua[TANG_B] = "thành công"
                    tang_bo_qua[TANG_C] = "tầng (b) thành công nên không cần chạy tiếp"
                    tang_bo_qua[TANG_D] = "tầng (b) thành công nên không cần chạy tiếp"
                    ghi_ket_qua_tang(kq, "thanh_cong", bat_dau_b)
                    bo_qua_tang(TANG_C, "tang_truoc_ok")
                    bo_qua_tang(TANG_D, "tang_truoc_ok")
                    if cho_phep_tiep_tuc and _co_the_tiep_tuc_sau_can_nguoi(module_id, khoa):
                        xoa_can_nguoi(module_id, khoa)
                    else:
                        _dat_lai_hong_b(module_id, khoa)
                    if kq.khoa_moi and kq.khoa_moi != khoa:
                        gan_danh_tinh(module_id, kq.khoa_moi, module=module)
                        if cho_phep_tiep_tuc and _co_the_tiep_tuc_sau_can_nguoi(module_id, kq.khoa_moi):
                            xoa_can_nguoi(module_id, kq.khoa_moi)
                        else:
                            _dat_lai_hong_b(module_id, kq.khoa_moi)
                    kq = _gan_tien_trinh(kq, tang_da_chay, tang_bo_qua, tang_ket_qua)
                    log.info("khoi-phuc: module %s xong ở tầng (b); %s", module_id,
                             _tom_tat_tien_trinh(tang_da_chay, tang_bo_qua, tang_ket_qua))
                    return ket_qua_cuoi(kq)
                ma_loi_cuoi = kq.ma_loi
                nguon_loi_cuoi = kq.nguon_loi
                nguyen_nhan_cuoi = kq.nguyen_nhan
                if TANG_B in tang_da_chay:
                    tang_ket_qua[TANG_B] = "không thành công"
                    ghi_ket_qua_tang(kq, "that_bai", bat_dau_b)
                else:
                    tang_bo_qua[TANG_B] = (
                        "không giành được trình duyệt; đăng nhập tự động chưa chạy")
                if TANG_B in tang_da_chay:
                    ghi_ket_qua_dang_nhap(module_id, khoa, kq)
                    if kq.nguon_loi == "nha_cung_cap" and kq.nguyen_nhan == "phien_bi_tu_choi":
                        ma_loi_phien = kq.ma_loi
        else:
            log.info("khoi-phuc: module %s đã ngừng tự đăng nhập — bỏ qua tầng (b)", module_id)
            tang_bo_qua[TANG_B] = "đã đạt ngưỡng dừng sau các lần đăng nhập tự động hỏng"
            bo_qua_tang(TANG_B, "ngung_sau_hai_loi")
    finally:
        # Xoá mọi bản mật khẩu/TOTP engine đã chạm tới trong tầng (b).
        if mat_khau_kho is not None:
            mat_khau_kho.xoa()
        if mat_khau_truc_tiep is not None:
            mat_khau_truc_tiep.xoa()
        for _t in (totp_kho, totp_truc_tiep):
            if _t is not None:
                try:
                    _t.xoa()
                except Exception as e:
                    log.warning("khoi-phuc: xoá TOTP tầng (b) lỗi: %s", type(e).__name__)

    # ── Tầng (c): chuyển tài khoản/khoá kế ──
    if hoan_khoi_phuc and TANG_B not in tang_da_chay:
        bo_qua_tang(TANG_C, nguyen_nhan_cuoi, nguon_loi_cuoi)
        bo_qua_tang(TANG_D, nguyen_nhan_cuoi, nguon_loi_cuoi)
        return ket_qua_cuoi(KetQuaKhoiPhuc(
            False, tang=TANG_A, ma_loi=ma_loi_cuoi,
            nguon_loi=nguon_loi_cuoi, nguyen_nhan=nguyen_nhan_cuoi))
    ke_fn = getattr(module, "tai_khoan_ke", None)
    khoa_moi: str | None = None
    loi_tra_cuu_ke = False
    khoa_ke_sai_khuon = False
    bat_dau_c = time.perf_counter()
    if callable(ke_fn):
        tang_da_chay.append(TANG_C)
        try:
            khoa_moi = ke_fn(khoa)
        except Exception as e:
            log.warning("khoi-phuc: tai_khoan_ke lỗi: %s", type(e).__name__)
            loi_tra_cuu_ke = True
            khoa_moi = None
    if khoa_moi is not None:
        try:
            kiem_khoa(khoa_moi)
        except ValueError:
            khoa_ke_sai_khuon = True
            khoa_moi = None
    if khoa_moi is not None and not _khoa_duoc_xac_nhan(module, khoa_moi):
        khoa_moi = None
    if khoa_moi:
        tang_ket_qua[TANG_C] = "đã chuyển sang tài khoản kế"
        tang_bo_qua[TANG_D] = "tầng (c) thành công nên không cần chạy tiếp"
        ghi_tang(TANG_C, "da_chay", "thanh_cong", ma_loi="thanh_cong",
                 nguon_loi="dieu_phoi", nguyen_nhan="thanh_cong",
                 luc_bat_dau=bat_dau_c)
        danh_dau = getattr(module, "danh_dau_hong", None)
        if ma_loi_phien and callable(danh_dau):
            try:
                danh_dau(khoa, ma_loi_phien)
            except Exception as e:
                log.warning("khoi-phuc: danh_dau_hong lỗi: %s", type(e).__name__)
        bo_qua_tang(TANG_D, "tang_truoc_ok")
        kq = KetQuaKhoiPhuc(True, tang=TANG_C, ma_loi=ma_loi_cuoi,
                            khoa_moi=khoa_moi,
                            huong_dan="Đã chuyển sang tài khoản kế.",
                            nguon_loi=nguon_loi_cuoi,
                            nguyen_nhan=nguyen_nhan_cuoi)
        kq = _gan_tien_trinh(kq, tang_da_chay, tang_bo_qua, tang_ket_qua)
        log.info("khoi-phuc: module %s chuyển sang tài khoản kế ở tầng (c); %s",
                 module_id,
                 _tom_tat_tien_trinh(tang_da_chay, tang_bo_qua, tang_ket_qua))
        return ket_qua_cuoi(kq)
    if loi_tra_cuu_ke:
        tang_ket_qua[TANG_C] = "không tra cứu được tài khoản kế"
        ghi_tang(TANG_C, "da_chay", "that_bai", ma_loi="loi_khong_ro",
                 nguon_loi="dieu_phoi", nguyen_nhan="khong_xac_dinh",
                 luc_bat_dau=bat_dau_c)
    elif khoa_ke_sai_khuon:
        tang_ket_qua[TANG_C] = "tài khoản kế trả về mã không hợp lệ"
        ghi_tang(TANG_C, "da_chay", "that_bai", ma_loi="loi_khong_ro",
                 nguon_loi="dieu_phoi", nguyen_nhan="khong_xac_dinh",
                 luc_bat_dau=bat_dau_c)
    elif callable(ke_fn):
        tang_ket_qua[TANG_C] = "không còn tài khoản kế khả dụng"
        ghi_tang(TANG_C, "da_chay", "that_bai", ma_loi="het_tai_khoan",
                 nguon_loi="dieu_phoi", nguyen_nhan="het_tai_khoan",
                 luc_bat_dau=bat_dau_c)
    else:
        tang_bo_qua[TANG_C] = "module không hỗ trợ chuyển sang tài khoản kế"
        bo_qua_tang(TANG_C, "khong_ho_tro")

    # ── Tầng (d): hết cách → cần người ──
    kq = await _vao_can_nguoi(
        module_id, khoa, _MA_LY_DO_MAC_DINH,
        mo_novnc, nguoi_dung_id, _ho_so_cua(module, module_id, khoa),
        tang_da_chay=tang_da_chay, tang_bo_qua=tang_bo_qua,
        tang_ket_qua=tang_ket_qua, luot_id=luot_id,
        tang_chi_tiet=tang_chi_tiet,
        nguon_loi=nguon_loi_cuoi,
        nguyen_nhan=nguyen_nhan_cuoi, tinh_huong=tinh_huong)
    return ket_qua_cuoi(kq)


def _ho_so_cua(module: Any, module_id: str, khoa: str) -> str:
    """ID workspace cho noVNC: module khai `ho_so_trinh_duyet(khoa)` thì dùng,
    không thì `<module_id>-<khoa>` (đã qua kiểm khuôn ở _vao_can_nguoi)."""
    ho_so = _ho_so_that_cua(module, khoa)
    if ho_so:
        return ho_so
    fn = getattr(module, "ho_so_trinh_duyet", None)
    if callable(fn):
        try:
            hs = fn(khoa)
            if isinstance(hs, str) and _MAU_ID_WORKSPACE_NOVNC.fullmatch(hs):
                return hs
        except Exception as e:
            log.warning("khoi-phuc: ho_so_trinh_duyet lỗi: %s", type(e).__name__)
    return f"{module_id}-{khoa}"


# ── NV235-b5: thang khôi phục T0–T3 theo đúng c2a ──────────────────────────
# Ánh xạ từ c2a ``services/account_recovery.py::_dang_nhap_lai_theo_thang``:
#   T0  kiểm phiên rẻ (không trình duyệt) — provider tự định nghĩa
#       ``kiem_phien() -> 'ok'|'mat'|'ban'|'chua_ro'``; 'ban'/'chua_ro' = hoãn
#       im lặng, không báo động (đúng c2a).
#   T1  nghỉ rồi kiểm lại (rẻ, không mời captcha) — tối đa 2 lượt.
#   T2  đăng nhập lại (``dang_nhap_tu_dong`` của module; với tài khoản
#       SSO phía dịch vụ đi đường đăng nhập lại của dịch vụ).
#   T3  đăng nhập xong kiểm lại vài lượt; chỉ 'ok' mới xác nhận khôi phục.
# Debounce 1800s/(module, khoá); ngân sách 1200s KHÔNG tính giờ xếp hàng.

#: T1/T3: nghỉ giữa các lượt kiểm lại (giây) — c2a ``_FLOW_NGHI_S``.
T1_NGHI_GIAY = 45.0
#: T1/T3: tối đa lượt kiểm lại — c2a ``_FLOW_KIEM_LAI``.
T1_KIEM_LAI_TOI_DA = 2
#: Debounce mỗi (module, khoá) — c2a ``_GRELOGIN_COOLDOWN_S``.
T_DEBOUNCE_GIAY = 1800.0
#: Ngân sách khôi phục — c2a ``_RECOVER_BUDGET_S`` (không tính giờ xếp hàng).
T_NGAN_SACH_GIAY = 1200.0

_LAN_KHOI_PHUC_THEO_KHOA: dict[str, float] = {}


def _khoa_debounce(module_id: str, khoa: str) -> str:
    return f"{module_id}:{khoa}"


def _qua_debounce(module_id: str, khoa: str) -> bool:
    """Còn trong debounce 1800s không (c2a: bỏ lượt im lặng)."""
    lan = _LAN_KHOI_PHUC_THEO_KHOA.get(_khoa_debounce(module_id, khoa), 0.0)
    return time.time() - lan < T_DEBOUNCE_GIAY


def _ghi_debounce(module_id: str, khoa: str) -> None:
    _LAN_KHOI_PHUC_THEO_KHOA[_khoa_debounce(module_id, khoa)] = time.time()


async def khoi_phuc_theo_tang_c2a(
        module: Any, tai_khoan: TaiKhoanCanKhoiPhuc, *,
        kiem_phien=None,
        mo_novnc=None,
        nguoi_dung_id: str | None = None) -> KetQuaKhoiPhuc:
    """Khôi phục một tài khoản theo thang T0–T3 của c2a.

    - ``kiem_phien``: hàm async ``-> 'ok'|'mat'|'ban'|'chua_ro'`` do provider
      định nghĩa, RẺ và không mở trình duyệt (vd: đọc sessionKey trên
      đĩa + verify thật; kiểm JWT trong kho). None → dùng tầng (a)
      ``lam_moi_phien`` của module làm T0.
    - Mỗi tầng ghi log; hết đường → tầng (d) cần người kèm danh sách đã thử.
    - Tín hiệu ``need_manual`` → «cần người» + hướng dẫn noVNC,
      KHÔNG thử lại vòng (đúng c2a).
    Không ném ngoại lệ ra ngoài.
    """
    try:
        module_id = _id_cua_module(module)
        khoa = kiem_khoa(tai_khoan.khoa)
        with giu_luot(module_id, khoa, module=module) as ly_do:
            if ly_do:
                tt = lay_trang_thai(module_id, khoa)
                return KetQuaKhoiPhuc(
                    False, tang=TANG_D if tt["can_nguoi"] else "T0",
                    ma_loi=MA_CAN_NGUOI if tt["can_nguoi"] else ly_do,
                    can_nguoi=tt["can_nguoi"], huong_dan=tt["huong_dan"],
                    tinh_huong=tt["tinh_huong"],
                    nguon_loi="dieu_phoi", nguyen_nhan=ly_do)
            if _qua_debounce(module_id, khoa):
                log.info("khoi-phuc-t0t3: module %s còn trong debounce, bỏ lượt", module_id)
                return KetQuaKhoiPhuc(False, tang="T0", ma_loi="dang_trong_debounce")
            _ghi_debounce(module_id, khoa)

            bat_dau = time.time()
            da_thu: list[str] = []

            def _con_gio() -> bool:
                return time.time() - bat_dau < T_NGAN_SACH_GIAY

            async def _kiem() -> str:
                """'ok'|'mat'|'ban'|'chua_ro' — không ném."""
                if kiem_phien is not None:
                    try:
                        tt = await kiem_phien()
                    except Exception as e:
                        log.warning("khoi-phuc-t0t3: kiem_phien lỗi: %s",
                                    type(e).__name__)
                        return "chua_ro"
                    return tt if tt in ("ok", "mat", "ban", "chua_ro") else "chua_ro"
                fn = getattr(module, "lam_moi_phien", None)
                if not callable(fn):
                    return "chua_ro"
                kq = await _goi_an_toan(fn, TANG_A, khoa)
                if kq.thanh_cong:
                    return "ok"
                if kq.can_nguoi:
                    return "ban"
                return "mat"

            # ── T0: phiên còn sống không? ──
            tt = await _kiem()
            if tt in ("ban", "chua_ro"):
                log.info("khoi-phuc-t0t3: module %s hoãn (phiên %s)", module_id, tt)
                return KetQuaKhoiPhuc(False, tang="T0", ma_loi="hoan_phien_ban")
            da_thu.append("T0-kiem-phien")
            if tt == "ok":
                _dat_lai_hong_b(module_id, khoa)
                log.info("khoi-phuc-t0t3: module %s xong ở T0 (phiên còn sống)", module_id)
                return KetQuaKhoiPhuc(True, tang="T0")

            # ── T1: nghỉ rồi kiểm lại — rẻ, không mời captcha ──
            for lan in range(1, T1_KIEM_LAI_TOI_DA + 1):
                if not _con_gio():
                    break
                da_thu.append(f"T1-kiem-lai-{lan}")
                await asyncio.sleep(T1_NGHI_GIAY)
                tt = await _kiem()
                if tt == "ok":
                    _dat_lai_hong_b(module_id, khoa)
                    log.info("khoi-phuc-t0t3: module %s xong ở T1 (phiên lên lại)", module_id)
                    return KetQuaKhoiPhuc(True, tang="T1")
                if tt in ("ban", "chua_ro"):
                    return KetQuaKhoiPhuc(False, tang="T1", ma_loi="hoan_phien_ban")

            # ── T2: đăng nhập lại ──
            dang_nhap_td = getattr(module, "dang_nhap_tu_dong", None)
            dang_nhap_ok = False
            if _con_gio() and callable(dang_nhap_td):
                da_thu.append("T2-dang-nhap-lai")
                tk = TaiKhoanCanKhoiPhuc(khoa=khoa, email=tai_khoan.email,
                                         mat_khau=tai_khoan.mat_khau,
                                         totp=getattr(tai_khoan, "totp", None))
                kq = await _goi_an_toan(dang_nhap_td, TANG_B, tk, None)
                if kq.can_nguoi:
                    # Tín hiệu need_manual và mọi tín hiệu cần người khác:
                    # dừng ngay, hướng dẫn noVNC, KHÔNG thử lại vòng.
                    return await _vao_can_nguoi(
                        module_id, khoa, MA_CAN_NGUOI, mo_novnc, nguoi_dung_id,
                        _ho_so_cua(module, module_id, khoa), t2_xac_minh=kq.tinh_huong is None,
                        tinh_huong=kq.tinh_huong)
                ghi_ket_qua_dang_nhap(module_id, khoa, kq)
                dang_nhap_ok = kq.thanh_cong

            # ── T3: đăng nhập xong kiểm lại vài lượt ──
            if dang_nhap_ok:
                for lan in range(1, T1_KIEM_LAI_TOI_DA + 1):
                    if not _con_gio():
                        break
                    da_thu.append(f"T3-kiem-lai-{lan}")
                    tt = await _kiem()
                    if tt in ("ban", "chua_ro"):
                        return KetQuaKhoiPhuc(False, tang="T3", ma_loi="hoan_phien_ban")
                    if tt == "ok":
                        _dat_lai_hong_b(module_id, khoa)
                        log.info("khoi-phuc-t0t3: module %s xong ở T3", module_id)
                        return KetQuaKhoiPhuc(True, tang="T3")
                    if lan < T1_KIEM_LAI_TOI_DA:
                        await asyncio.sleep(T1_NGHI_GIAY)

            # ── Hết đường: nói ĐÃ THỬ GÌ ──
            return await _vao_can_nguoi(
                module_id, khoa, _MA_LY_DO_MAC_DINH, mo_novnc, nguoi_dung_id,
                _ho_so_cua(module, module_id, khoa), t2_da_thu=da_thu)
    finally:
        if tai_khoan.mat_khau is not None:
            tai_khoan.mat_khau.xoa()
        if getattr(tai_khoan, "totp", None) is not None:
            try:
                tai_khoan.totp.xoa()
            except Exception as e:
                log.warning("khoi-phuc-t0t3: xoá TOTP tạm lỗi: %s", type(e).__name__)
