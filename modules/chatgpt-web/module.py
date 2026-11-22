"""Module chatgpt-web: trò chuyện với ChatGPT bản web (chatgpt.com).

Xác thực bằng Bearer access token: NGƯỜI DÙNG dán vào (trường ``tai_khoan``)
hoặc tái dùng hồ sơ Google đã đăng nhập qua ``tai_dung_ho_so`` (NV93: mở trang
đăng nhập trong hồ sơ → bấm «Đăng nhập bằng Google» → đọc access_token từ
cookie; không nhập lại email/mật khẩu/2FA; CAPTCHA/Cloudflare → can_nguoi).
Hỗ trợ nhiều token và tự chuyển tài khoản khi lỗi, phân loại lỗi bằng mã HTTP
(không dò chữ). Model định tuyến theo GÓI tài khoản (bảng MO_HINH_THEO_GOI —
CHƯA KIỂM trên dịch vụ thật); model không tài khoản nào có → lỗi rõ, không
fallback âm thầm.

Luồng giao tiếp học từ kho tham khảo chatgpt2api
(``services/openai_backend_api.py``, ``services/account_service.py``,
``services/codex_token_refresh.py``): GET /backend-api/me kiểm token →
POST /backend-api/conversation → bóc SSE. Xem client.py để biết chi tiết.
CHƯA KIỂM với dịch vụ thật.
"""

from __future__ import annotations

import asyncio
import hashlib
import json
import logging
import re
import threading
import time
from datetime import datetime, timezone
from pathlib import Path

from app import khoa_dang_nhap_serial as khoa_serial
from app.kho import che
from app.khoi_phuc_phien import KetQuaKhoiPhuc, TaiKhoanCanKhoiPhuc, ket_qua_dung_tham_do
from app.loi_openai import loai_theo_ma, nhac_lai, than_loi
from app.tai_khoan_hang_loat import BiMatTam, BiMatTotp, DongDaTach, KetQuaDangNhap
from app import tu_lam_moi
from app.tu_xa import kiem_url_lan

from app.lam_moi_model import (
    TOI_DA_MODEL,
    LoiLamMoiModel,
    chuan_hoa_ma_model,
    chuan_hoa_nhan,
)

from .client import (
    MAY_CHU_MAC_DINH,
    MODEL_MAC_DINH,
    MO_HINH_HO_TRO,
    ChatGPTWebClient,
    LoiChatGPTWeb,
    LoiChanBot,
    LoiHanMuc,
    LoiHetGio,
    LoiMayChu,
    LoiSaiKhuon,
    LoiXacThuc,
    ModelKhongCo,
    chuyen_thanh_tin_nhan,
    slug_cua_model,
    ten_tu_slug,
)
from .converter import (
    TIEN_TO,
    chunk_delta,
    chunk_ket_thuc,
    chunk_loi,
    chunk_vai_tro,
    dong_done,
    giai_quyet_model_day_du,
    id_day_du,
    phan_hoi_json,
    tach_tien_to,
    tao_hoan_thanh_id,
)
from .lam_moi_jwt import (
    NGUONG_NGAY_MAC_DINH as _JWT_NGUONG_MAC_DINH,
    TRAN_THU_NGAY_MAC_DINH as _JWT_TRAN_MAC_DINH,
    BoLamMoiJWT,
    con_lai_ngay as _jwt_con_lai_ngay,
    exp_cua as _jwt_exp_cua,
    het_han_iso as _jwt_het_han_iso,
)

log = logging.getLogger("web2api.module.chatgpt-web")


class _LoiTrinhDuyetTruocSubmit(KetQuaDangNhap):
    nguon_loi = "dich_vu_phu"

#: NV207: id module + thư mục module (đọc manifest khi cần trường cấu hình).
MODULE_ID = "chatgpt-web"
_THU_MUC_MODULE = Path(__file__).resolve().parent


class _TaiKhoan:
    """Một Bearer token: client tạo lười, trạng thái sức khoẻ do module giữ.

    NV93: bản ghi làm giàu thêm email/gói/hồ sơ (từ phiên), lưu vào kho riêng
    của module để khởi động lại không mất (xem Module._luu_ban_ghi_tai_khoan).
    """

    def __init__(self, token: str):
        self.token = token
        self.client: ChatGPTWebClient | None = None
        self.khoe = True
        self.loai_loi: str | None = None  # khoa_hong | het_han_muc | may_chu_loi | None
        # -- bản ghi NV93 (làm giàu từ phiên; không mạng thì trống) -----------
        self.email: str = ""
        self.ho_so: str | None = None
        self.goi: str = "khong_ro"  # free | plus | pro | khong_ro | ...
        self.trang_thai: str = "hoat_dong"
        self.lan_dung_cuoi: str | None = None
        self.model_that: list[dict] | None = None
        # NV285: hạn mức từng tính năng giữ từ bước init gần nhất (CHỈ BỘ
        # NHỚ + mốc đo — không ghi vào kho riêng của module, không gọi
        # mạng khi chỉ đọc qua chi_tiet_tai_khoan).
        self.han_muc: list[dict] | None = None
        self.han_muc_luc: float = 0.0

    def ten_che(self) -> str:
        return che(self.token)

    def model_duoc(self) -> list[str]:
        """Tên thân thiện các model tài khoản này dùng được (ưu tiên nguồn thật khi có, ngược lại theo gói)."""
        if self.model_that:
            return [ten_tu_slug(m["slug"]) for m in self.model_that if isinstance(m, dict) and "slug" in m]
        return _model_theo_goi(self.goi)

    def ban_ghi(self, khoa: str) -> dict:
        """Bản ghi đầy đủ để lưu kho riêng (gồm phien — kho đã mã hoá, 0600)."""
        return {
            "khoa": khoa,
            "email": self.email,
            "ho_so": self.ho_so,
            "phien": self.token,
            "goi": self.goi,
            "trang_thai": self.trang_thai,
            "lan_dung_cuoi": self.lan_dung_cuoi,
            "model_that": self.model_that,
        }

    def ap_dung_ban_ghi(self, ban_ghi: dict) -> None:
        """Khôi phục trường làm giàu từ kho (không đụng token/client)."""
        if not isinstance(ban_ghi, dict):
            return
        email = ban_ghi.get("email")
        if isinstance(email, str) and email:
            self.email = email
        ho_so = ban_ghi.get("ho_so")
        if isinstance(ho_so, str) and ho_so:
            self.ho_so = ho_so
        goi = ban_ghi.get("goi")
        if isinstance(goi, str) and goi:
            self.goi = goi
        trang_thai = ban_ghi.get("trang_thai")
        if isinstance(trang_thai, str) and trang_thai:
            self.trang_thai = trang_thai
        lan = ban_ghi.get("lan_dung_cuoi")
        if isinstance(lan, str) and lan:
            self.lan_dung_cuoi = lan
        mt = ban_ghi.get("model_that")
        if isinstance(mt, list):
            ds_mt = []
            da_thay: set[str] = set()
            for it in mt:
                if not isinstance(it, dict):
                    continue
                s = chuan_hoa_ma_model(it.get("slug"))
                if s is None or s in da_thay:
                    continue
                da_thay.add(s)
                nhan = chuan_hoa_nhan(it.get("nhan"))
                ds_mt.append({"slug": s, "nhan": nhan})
                if len(ds_mt) >= TOI_DA_MODEL:
                    break
            if ds_mt:
                self.model_that = ds_mt


def _gio_utc() -> str:
    """Giờ hiện tại dạng ISO UTC (cho lan_dung_cuoi)."""
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def _so_thuc_duong(gia_tri: object, mac_dinh: float) -> float:
    """Số thực dương từ cấu hình; sai khuôn/không dương → mặc định + cảnh báo."""
    try:
        v = float(str(gia_tri).strip())
    except (TypeError, ValueError, AttributeError):
        v = mac_dinh
    if not (v > 0):
        if str(gia_tri or "").strip():
            log.warning("chatgpt-web: jwt_nguong_ngay %r sai khuôn — dùng mặc định %s",
                        gia_tri, mac_dinh)
        v = mac_dinh
    return v


def _so_nguyen_duong(gia_tri: object, mac_dinh: int) -> int:
    """Số nguyên dương từ cấu hình; sai khuôn/không dương → mặc định + cảnh báo."""
    try:
        v = int(float(str(gia_tri).strip()))
    except (TypeError, ValueError, AttributeError):
        v = mac_dinh
    if not (v > 0):
        if str(gia_tri or "").strip():
            log.warning("chatgpt-web: jwt_tran_thu_ngay %r sai khuôn — dùng mặc định %s",
                        gia_tri, mac_dinh)
        v = mac_dinh
    return v


# ---------------------------------------------------------------------------
# Bảng model theo gói (dự phòng khi nguồn thật thất bại) — CHƯA KIỂM trên dịch vụ thật.
#
# Suy từ web app công khai của ChatGPT (không dò chữ trong đáp án, chỉ là bảng
# tĩnh trong mã, dùng làm dự phòng khi gọi nguồn thật thất bại). OpenAI đổi gói/model bất cứ lúc nào — cập nhật bảng khi có
# đo thật. Gói lạ hoặc không rõ → cho phép toàn bộ (tài khoản vẫn dùng được
# khi cai() không có mạng; định tuyến lúc đó dựa vào lỗi 4xx thực tế).
# ---------------------------------------------------------------------------

MO_HINH_THEO_GOI: dict[str, tuple[tuple[str, str], ...]] = {
    "free": (
        ("4o-mini", "GPT-4o mini"),
        ("4.1-mini", "GPT-4.1 mini"),
    ),
    "plus": (
        ("4o-mini", "GPT-4o mini"),
        ("4.1-mini", "GPT-4.1 mini"),
        ("4o", "GPT-4o"),
        ("4.1", "GPT-4.1"),
        ("o3", "o3"),
        ("o4-mini", "o4-mini"),
    ),
    "pro": (
        ("4o-mini", "GPT-4o mini"),
        ("4.1-mini", "GPT-4.1 mini"),
        ("4o", "GPT-4o"),
        ("4.1", "GPT-4.1"),
        ("o3", "o3"),
        ("o4-mini", "o4-mini"),
    ),
}
_THU_TU_GOI = ("free", "plus", "pro")


def _model_theo_goi(goi: str | None) -> list[str]:
    """Tên thân thiện các model theo gói; gói lạ/không rõ → toàn bộ."""
    goi = str(goi or "").strip().lower()
    if goi in MO_HINH_THEO_GOI:
        return [ten for ten, _nhan in MO_HINH_THEO_GOI[goi]]
    thay = []
    for g in _THU_TU_GOI:
        for ten, _nhan in MO_HINH_THEO_GOI[g]:
            if ten not in thay:
                thay.append(ten)
    return thay


def _nhan_model(ten: str) -> str:
    """Nhãn hiển thị của model (tách khỏi id ổn định)."""
    for g in _THU_TU_GOI:
        for t, nhan in MO_HINH_THEO_GOI[g]:
            if t == ten:
                return nhan
    return ten


def _goi_toi_thieu(ten: str) -> str:
    """Gói rẻ nhất có model này (theo bảng tĩnh)."""
    for g in _THU_TU_GOI:
        if any(t == ten for t, _nhan in MO_HINH_THEO_GOI[g]):
            return g
    return "plus"


_QUY_TAC_TIN_HIEU = [{'loai': 'cookie', 'mien': 'chatgpt.com', 'ten': '__Secure-next-auth.session-token', 'tin_hieu': 'da_dang_nhap'}, {'loai': 'url_chua', 'gia_tri': 'auth/login', 'tin_hieu': 'chua_dang_nhap'}]

def _so_han_muc(gia_tri):
    if isinstance(gia_tri, bool) or not isinstance(gia_tri, (int, float)):
        return None
    if gia_tri != gia_tri or abs(gia_tri) == float("inf"):
        return None
    return gia_tri


def _muc_tu_limits_progress(lp) -> list[dict] | None:
    """``limits_progress`` từ thân /backend-api/me → danh sách mục chuẩn NV285.

    Chấp nhận hai hình: danh sách các mục, hoặc bản đồ tên tính năng →
    giá trị mục. Mỗi mục đọc các khoá số đã biết (remaining/limit/
    used_percent/reset_at/reset_after_seconds và biến thể tên); khoá lạ
    bị bỏ, mục không có tên/không có số nào bị bỏ. Hình lạ → None (lõi
    trả «khong_biet», không bịa). HÌNH DẠNG THẬT từ nhà cung cấp chưa
    được kiểm bằng tài khoản thật — xem hoi-nv285.md.
    """
    if isinstance(lp, dict):
        muc_tho = [{"ten": k, **(v if isinstance(v, dict) else {})}
                   for k, v in lp.items()]
    elif isinstance(lp, list):
        muc_tho = lp
    else:
        return None
    ra: list[dict] = []
    for m in muc_tho:
        if not isinstance(m, dict):
            continue
        ten = None
        for k in ("feature_name", "name", "ten", "feature", "id"):
            if isinstance(m.get(k), str) and m[k].strip():
                ten = m[k].strip()
                break
        if ten is None or not re.fullmatch(r"[A-Za-z0-9_.-]{1,64}", ten):
            continue
        nhan = None
        for k in ("label", "nhan", "title"):
            if isinstance(m.get(k), str) and m[k].strip():
                nhan = m[k].strip()
                break
        con_lai = _so_han_muc(m.get("remaining", m.get("con_lai")))
        tong = _so_han_muc(m.get("limit", m.get("tong")))
        pct = _so_han_muc(m.get("used_percent", m.get("da_dung_pct",
                                       m.get("percent_used"))))
        if pct is None and tong and tong > 0:
            da_dung = _so_han_muc(m.get("used", m.get("da_dung")))
            if da_dung is not None:
                pct = da_dung / tong * 100.0
            elif con_lai is not None:
                pct = (tong - con_lai) / tong * 100.0
        if pct is not None:
            pct = min(100.0, max(0.0, float(pct)))
        reset_luc = _so_han_muc(m.get("reset_at", m.get("reset_luc")))
        reset_sau = _so_han_muc(m.get("reset_after_seconds",
                                      m.get("reset_sau_giay",
                                            m.get("reset_in_seconds"))))
        if con_lai is None and tong is None and pct is None:
            continue
        ra.append({
            "ten": ten,
            "nhan": (nhan or ten)[:80],
            "con_lai": int(con_lai) if con_lai is not None else None,
            "tong": int(tong) if tong is not None else None,
            "da_dung_pct": pct,
            "reset_luc": int(reset_luc) if reset_luc is not None else None,
            "reset_sau_giay": int(reset_sau) if reset_sau is not None and reset_sau >= 0 else None,
        })
    return ra or None


class Module:
    """Lớp Module theo hợp đồng app/kham_pha.py."""

    #: NV300: cách đăng nhập module này hỗ trợ theo từng tài khoản.
    CACH_DANG_NHAP_HO_TRO = ("google", "email")

    def __init__(self, manifest: dict):
        self.manifest = manifest
        self.tien_to = manifest.get("tien_to", TIEN_TO)
        self.kho = None  # lõi gán sau khi tạo (kho riêng của module)
        self._khoa = threading.Lock()
        self._tai_khoan: list[_TaiKhoan] = []
        self._co_so_url: str | None = None
        # NV207: cấu hình dịch vụ may-dang-nhap cho vòng làm mới JWT.
        self._dich_vu_dang_nhap_url: str | None = None
        self._khoa_dich_vu_dang_nhap: str = ""
        self._jwt_nguong_ngay: float = _JWT_NGUONG_MAC_DINH
        self._jwt_tran_thu_ngay: int = _JWT_TRAN_MAC_DINH
        # NV207: khoá single-flight cho từng khoá đang làm mới JWT.
        self._khoa_lam_moi_jwt: dict[str, object] = {}
        self._bo_lam_moi_jwt = BoLamMoiJWT(self)
        # Khoá tài khoản đã đánh dấu hỏng (tầng c bỏ qua khi chọn kế).
        self._hong: set[str] = set()
        # Bộ điều khiển trình duyệt cho đăng nhập bằng mật khẩu (NV88):
        # test gán; triển khai thật nối workspace vnc-xa (chưa có trong lượt này).
        self._tao_trinh_duyet = None
        # Trình duyệt vừa dùng (test kiểm tra thứ tự bước).
        self._trinh_duyet_da_dung = None
        # Trạng thái đăng nhập tự động RIÊNG của module này (không chia sẻ với module khác).
        self._ham_tao_trinh_duyet_rieng = None
        self._khoa_tu_dong = None
        self._captcha_den_het = 0.0
        self._captcha_den_khoa = None
        self._captcha_hoan_giay = 1800.0
        self._lan_t2 = {}
        self._t2_gian_cach_giay = 0.0

    async def _lay_goi(self, token: str) -> str:
        """Gói tài khoản qua /backend-api/accounts/check (accounts.default.plan_type).

        Suy từ CẤU TRÚC JSON, không dò chữ. Không đọc được → "khong_ro"
        (tài khoản vẫn dùng được, định tuyến lúc đó cho phép toàn bộ).
        """
        try:
            goi = await self._tao_client(token).thong_tin_goi()
        except Exception:
            return "khong_ro"
        goi = str(goi or "").strip().lower()
        return goi or "khong_ro"

    # -- tái dùng hồ sơ Google (NV92 P3 → NV93) ---------------------------------

    _URL_TAI_DUNG = "https://chatgpt.com/auth/login"
    _BO_CHON_DANG_NHAP = 'button[data-testid="login-button"], a[href*="auth/login"]'
    # Đo trên trang đăng nhập THẬT (18/10/2026): nút Google là <button type="button"> KHÔNG có data-provider/aria-label, nằm đầu tiên trong
    # form của [data-testid="login-form"] (trước Apple, điện thoại). CSS không chọn theo chữ nên dùng vị trí cấu trúc làm dự phòng.
    _BO_CHON_GOOGLE = ('button[data-provider="google"], button[aria-label*="Google" i], '
                       '[data-testid="login-form"] form > div > button:first-of-type')
    _TIN_HIEU_CAN_NGUOI = {"captcha", "2fa", "xac_minh", "xac_minh_thiet_bi",
                           "cloudflare", "thu_thach_truy_cap"}
    _TIN_HIEU_CAPTCHA = khoa_serial.TIN_HIEU_CAPTCHA | {"cloudflare"}

    def tin_hieu_thu_thach(self) -> set[str]:
        """Tín hiệu thử thách cần dừng can_nguoi trước tầng (b) (trừ 2fa do TOTP quyết định)."""
        return set(self._TIN_HIEU_CAN_NGUOI) - {"2fa"}

    async def tai_dung_ho_so(self, ho_so, trinh_duyet,
                             chu_giu="") -> KetQuaDangNhap:
        """Đăng nhập bằng Google TRONG hồ sơ đã đăng nhập Google (NV93).

        NV309-c: điểm chặn duy nhất của đường Google — chạy trong khóa
        serial toàn cục của lõi + kiểm giữ captcha toàn cục (xem grok-web
        để biết đầy đủ ngữ nghĩa; `chu_giu` là email, nếu không thì id hồ
        sơ; cả hai rỗng → chỉ serial, không đặt hold).
        """
        if trinh_duyet is None:
            return KetQuaDangNhap(False, ma_loi="can_nguoi")
        chu = (chu_giu or "").strip()
        try:
            async with khoa_serial.phien_dang_nhap(chu):
                return await self._tai_dung_ho_so_chay(ho_so, trinh_duyet,
                                                      chu)
        except khoa_serial.BiGiuTrangThai:
            return KetQuaDangNhap(False, ma_loi=khoa_serial.MA_LOI_GIU)

    async def _tai_dung_ho_so_chay(self, ho_so, trinh_duyet,
                                   chu_giu="") -> KetQuaDangNhap:
        """Đăng nhập bằng Google TRONG hồ sơ đã đăng nhập Google (NV93).

        Hợp đồng NV92-P3: ``tai_dung_ho_so(ho_so, trinh_duyet)`` — module tự làm
        bước «Đăng nhập bằng Google» của nó trong hồ sơ, lấy phiên, làm giàu
        email/gói/hồ sơ, thêm tài khoản vào kho của CHÍNH mình, trả
        ``KetQuaDangNhap`` với ``cookie`` là chuỗi phiên thô (route tái dùng
        lưu nó qua đường cai() có sẵn). Không nhập lại email/mật khẩu/2FA —
        KHÔNG BAO GIỜ ``dien()``. Gặp CAPTCHA/Cloudflare/2FA/xác minh →
        can_nguoi NGAY (không cố vượt, không thử lại).

        HỌC TỪ c2a (chỉ đọc lấy hiểu, tự viết lại): TriTue2011/chatgpt2api,
        ``captcha-solver/src/chatgpt_login.py`` — các bước: mở trang đăng nhập
        → bấm «Log in» → bấm «Continue with Google» → chờ phiên hình thành →
        đọc JSON phiên của chatgpt.com → kiểm Bearer qua /backend-api/me.
        """
        hs_id = ho_so.get("id") if isinstance(ho_so, dict) else str(ho_so or "")
        hs_id = str(hs_id or "").strip() or None
        if trinh_duyet is None:
            return KetQuaDangNhap(False, ma_loi="can_nguoi")
        try:
            await trinh_duyet.mo_trang(self._URL_TAI_DUNG)
            tin_hieu = set(await trinh_duyet.tin_hieu(self.quy_tac_tin_hieu()) or set())
        except Exception:
            return _LoiTrinhDuyetTruocSubmit(False, ma_loi="loi_module")
        if tin_hieu & self._TIN_HIEU_CAN_NGUOI:
            # CAPTCHA/Cloudflare/2FA/xác minh thiết bị: dừng, KHÔNG cố vượt.
            # NV309-c: chỉ tín hiệu captcha mới đặt hold toàn cục.
            if tin_hieu & self._TIN_HIEU_CAPTCHA:
                khoa_serial.dat_giu_captcha(chu_giu)
            return KetQuaDangNhap(False, ma_loi="can_nguoi")
        try:
            cookies = await trinh_duyet.doc_cookie("chatgpt.com")
        except Exception:
            return _LoiTrinhDuyetTruocSubmit(False, ma_loi="loi_module")
        try:
            token = await self._doi_cookie_lay_bearer(cookies)
            if not token and "da_dang_nhap" in tin_hieu and isinstance(cookies, dict):
                truc_tiep = cookies.get("access_token")
                if isinstance(truc_tiep, str) and truc_tiep.strip():
                    token = truc_tiep.strip()
            if not token:
                # Bước «bấm Google»: đăng nhập bằng Google trong hồ sơ.
                try:
                    await trinh_duyet.bam(self._BO_CHON_DANG_NHAP)
                except Exception:
                    return _LoiTrinhDuyetTruocSubmit(False, ma_loi="loi_module")
                await trinh_duyet.bam(self._BO_CHON_GOOGLE)
                # Bước «chờ phiên»: Google chuyển về với phiên đã đăng nhập.
                for _ in range(20):
                    tin_hieu = set(await trinh_duyet.tin_hieu(self.quy_tac_tin_hieu()) or set())
                    if tin_hieu & self._TIN_HIEU_CAN_NGUOI:
                        # NV309-c: như điểm kiểm đầu (chỉ captcha mới giữ chung).
                        if tin_hieu & self._TIN_HIEU_CAPTCHA:
                            khoa_serial.dat_giu_captcha(chu_giu)
                        return KetQuaDangNhap(False, ma_loi="can_nguoi")
                    if "da_dang_nhap" in tin_hieu:
                        token = await self._doc_bearer_trinh_duyet(trinh_duyet)
                        if token:
                            break
                    await asyncio.sleep(1)
        except Exception:
            return KetQuaDangNhap(False, ma_loi="loi_module")
        if not token:
            return KetQuaDangNhap(False, ma_loi="khong_lay_duoc_phien")
        me = await self._kiem_token(token)
        if me is None:
            return KetQuaDangNhap(False, ma_loi="phien_khong_dung_duoc")
        email = str(me.get("email") or "") if isinstance(me, dict) else ""
        goi = await self._lay_goi(token)
        await self._them_tai_khoan_tu_ho_so(token, hs_id, email, goi)
        log.info("chatgpt-web: tái dùng hồ sơ %s → tài khoản %s (gói %s)",
                 hs_id, self._khoa_tu_token(token), goi)
        # NV309-c: chủ hold đăng nhập xong → gỡ hold toàn cục.
        khoa_serial.bo_giu_neu_chu(chu_giu)
        return KetQuaDangNhap(True, cookie=token)

    # -- liệt kê / gỡ tài khoản (NV93) ------------------------------------------

    def liet_ke_tai_khoan(self) -> list[dict]:
        """Danh sách tài khoản KHÔNG bí mật: khoa/email/ho_so/goi/trạng thái."""
        with self._khoa:
            ds = list(self._tai_khoan)
        return [{
            "khoa": self._khoa_tu_token(tk.token),
            "email": tk.email,
            "ho_so": tk.ho_so,
            "goi": tk.goi,
            "trang_thai": tk.trang_thai,
            "lan_dung_cuoi": tk.lan_dung_cuoi,
        } for tk in ds]

    def _ap_dung_han_muc_tu_me(self, tk, me) -> None:
        """Giữ limits_progress/gói từ thân /backend-api/me vào đối tượng
        tài khoản trong bộ nhớ + mốc đo (NV285). Thân không có
        limits_progress → giữ nguyên giá trị cũ (không xoá)."""
        if not isinstance(me, dict):
            return
        muc = _muc_tu_limits_progress(me.get("limits_progress"))
        if muc is not None:
            tk.han_muc = muc
            tk.han_muc_luc = time.time()

    def chi_tiet_tai_khoan(self, email: str) -> dict | None:
        """Khả năng tuỳ chọn NV285: hạn mức đã BIẾT của một tài khoản,
        CHỈ ĐỌC từ bộ đệm của lượt init gần nhất — không gọi mạng.
        Chưa từng init có limits_progress → None (lõi trả «khong_biet»)."""
        em = str(email or "").strip().casefold()
        if not em:
            return None
        with self._khoa:
            ds = list(self._tai_khoan)
        for tk in ds:
            if str(tk.email or "").strip().casefold() == em:
                if tk.han_muc is None:
                    return None
                return {"goi": tk.goi, "cap_nhat_luc": int(tk.han_muc_luc),
                        "muc": [dict(m) for m in tk.han_muc]}
        return None

    async def lam_moi_han_muc(self, email: str) -> dict | None:
        """Khả năng tuỳ chọn NV285: làm mới hạn mức MỘT tài khoản bằng
        đúng MỘT lần gọi init (/backend-api/me) rồi giữ limits_progress.
        Token hỏng → init ném LoiXacThuc (lõi đổi thành 502, không tiêu
        giãn cách); email lạ → None."""
        em = str(email or "").strip().casefold()
        if not em:
            return None
        with self._khoa:
            ds = list(self._tai_khoan)
        tk = next((t for t in ds if str(t.email or "").strip().casefold() == em), None)
        if tk is None:
            return None
        if tk.client is None:
            tk.client = self._tao_client(tk.token)
        me = await tk.client.init()
        self._ap_dung_han_muc_tu_me(tk, me)
        return self.chi_tiet_tai_khoan(email)

    def go_tai_khoan(self, khoa: str) -> bool:
        """Gỡ đúng MỘT tài khoản của module này; ghi sổ gỡ bỏ vào kho riêng để
        khởi động lại không dựng lại. Không động module khác, không động hồ sơ."""
        khoa = str(khoa or "")
        with self._khoa:
            con_lai = [tk for tk in self._tai_khoan
                       if self._khoa_tu_token(tk.token) != khoa]
            da_go = len(con_lai) != len(self._tai_khoan)
            self._tai_khoan = con_lai
        if da_go:
            tap = self._doc_go_bo()
            tap.add(khoa)
            self._luu_go_bo(tap)
            self._luu_ban_ghi_tai_khoan()
            log.info("chatgpt-web: đã gỡ tài khoản %s", khoa)
        return da_go

    # -- khoá tài khoản mờ (NV88) -------------------------------------------

    @staticmethod
    def _khoa_tu_token(token: str) -> str:
        """Khoá mờ của một token: «tk-» + 12 ký tự hex của SHA-256."""
        return "tk-" + hashlib.sha256(str(token).encode("utf-8")).hexdigest()[:12]

    def _tim_token(self, khoa: str) -> str | None:
        with self._khoa:
            for tk in self._tai_khoan:
                if self._khoa_tu_token(tk.token) == khoa:
                    return tk.token
        return None

    def _them_token(self, token: str) -> None:
        with self._khoa:
            if not any(t.token == token for t in self._tai_khoan):
                self._tai_khoan.append(_TaiKhoan(token))
        # Thêm tường minh = người dùng muốn dùng lại → xoá khỏi sổ gỡ bỏ.
        self._xoa_khoi_go_bo(self._khoa_tu_token(token))

    # -- kho riêng: bản ghi làm giàu + sổ gỡ bỏ (NV93) -------------------------

    def _doc_ban_ghi(self) -> dict:
        """{khoa: bản ghi} từ kho riêng; kho chưa gán/hỏng → {} (không vỡ)."""
        if self.kho is None:
            return {}
        try:
            du_lieu = self.kho.doc("tai_khoan") or {}
        except Exception as e:
            log.warning("chatgpt-web: không đọc được bản ghi tài khoản: %s",
                        type(e).__name__)
            return {}
        ban_ghi = du_lieu.get("ban_ghi") if isinstance(du_lieu, dict) else None
        return ban_ghi if isinstance(ban_ghi, dict) else {}

    def _luu_ban_ghi_tai_khoan(self) -> None:
        """Lưu bản ghi (kèm phien — kho riêng đã mã hoá, 0600). Không vỡ."""
        if self.kho is None:
            return
        try:
            with self._khoa:
                ban_ghi = {self._khoa_tu_token(tk.token): tk.ban_ghi(self._khoa_tu_token(tk.token))
                           for tk in self._tai_khoan}
            self.kho.luu("tai_khoan", {"ban_ghi": ban_ghi})
        except Exception as e:
            log.warning("chatgpt-web: không lưu được bản ghi tài khoản: %s",
                        type(e).__name__)

    def _doc_go_bo(self) -> set:
        """Tập khoá đã bị go_tai_khoan gỡ (để nap() không dựng lại)."""
        if self.kho is None:
            return set()
        try:
            du_lieu = self.kho.doc("go_bo") or {}
        except Exception:
            return set()
        ds = du_lieu.get("khoa") if isinstance(du_lieu, dict) else None
        return {str(k) for k in ds} if isinstance(ds, list) else set()

    def _luu_go_bo(self, tap: set) -> None:
        if self.kho is None:
            return
        try:
            self.kho.luu("go_bo", {"khoa": sorted(tap)})
        except Exception as e:
            log.warning("chatgpt-web: không lưu được sổ gỡ bỏ: %s",
                        type(e).__name__)

    def _xoa_khoi_go_bo(self, khoa: str) -> None:
        tap = self._doc_go_bo()
        if khoa in tap:
            tap.discard(khoa)
            self._luu_go_bo(tap)

    async def _them_tai_khoan_tu_ho_so(self, token: str, hs_id: str | None,
                                       email: str, goi: str) -> _TaiKhoan:
        """Thêm/cập nhật bản ghi từ phiên tái dùng hồ sơ (chống trùng token)."""
        with self._khoa:
            tk = next((t for t in self._tai_khoan if t.token == token), None)
            if tk is None:
                tk = _TaiKhoan(token)
                self._tai_khoan.append(tk)
            if email:
                tk.email = email
            if hs_id:
                tk.ho_so = hs_id
            tk.goi = goi or "khong_ro"
            tk.trang_thai = "hoat_dong"
            tk.khoe = True
            tk.loai_loi = None
            tk.lan_dung_cuoi = _gio_utc()
        self._xoa_khoi_go_bo(self._khoa_tu_token(token))
        self._luu_ban_ghi_tai_khoan()
        return tk

    # -- mật khẩu đã lưu (NV88) ----------------------------------------------

    def mat_khau_da_luu(self, khoa: str) -> BiMatTam | None:
        """Mật khẩu đã lưu cho một khoá/email (kho riêng mã hoá của module)."""
        if self.kho is None:
            return None
        try:
            ds = self.kho.doc("mat_khau") or {}
        except Exception:
            return None
        mk = ds.get(str(khoa or "").strip().lower()) if isinstance(ds, dict) else None
        return BiMatTam(mk) if isinstance(mk, str) and mk else None

    def _luu_mat_khau(self, khoa: str, email: str, mat_khau: BiMatTam) -> None:
        """Lưu mật khẩu theo cả khoá-token và email (dang_nhap_lai chỉ có email)."""
        if self.kho is None:
            return
        try:
            ds = self.kho.doc("mat_khau") or {}
            if not isinstance(ds, dict):
                ds = {}
            gia_tri = mat_khau.lay()
            ds[str(khoa).strip().lower()] = gia_tri
            if email:
                ds[str(email).strip().lower()] = gia_tri
            self.kho.luu("mat_khau", ds)
        except Exception as e:
            log.warning("chatgpt-web: không lưu được mật khẩu: %s", type(e).__name__)

    def co_tai_khoan(self, khoa: str) -> bool:
        """Module có biết khoá/email này không?"""
        khoa = str(khoa or "").strip().lower()
        if self._tim_token(khoa) is not None:
            return True
        return self.mat_khau_da_luu(khoa) is not None


    # -- đăng nhập tự động ĐỘC LẬP trong module này (sửa 2026-10-27, bản module) --
    # Kiến trúc, ghi rõ để không bị hiểu nhầm thành logic lõi:
    # - web2api (app/) chỉ là phiên dịch/chuyển tiếp: nó gọi
    #   module.khoi_phuc_tu_dong() nếu module có, rồi dịch kết quả sang
    #   phiên MCP, không tự quyết tầng, khóa hay hoãn captcha.
    # - Mọi quyết định đăng nhập của module này sống Ở ĐÂY, trong chính
    #   file module này, không import logic của module kia, không dùng
    #   logic khôi phục chung của lõi. Bản này có thể trông giống bản
    #   của module kia, nhưng đó là hai bản riêng, độc lập: hỏng module
    #   này không làm hỏng module kia, sửa module này không động module kia.
    # - Dịch vụ máy đăng nhập (dich-vu/may-dang-nhap, BrowserPool/solver)
    #   chỉ cung cấp bộ điều khiển trình duyệt qua factory đã đăng ký;
    #   nó không quyết tầng T0-T3 của module này.
    # - Tầng (a) của module này chỉ KIỂM phiên, không bịa endpoint làm mới:
    #   chatgpt-web gọi /backend-api/me, gemini-web kiểm cookie PSID.
    #   Nhà cung cấp nào có đường refresh-token thật thì mới dùng đường đó,
    #   còn hai module web này thì đường cứu chính vẫn là T2 trình duyệt.

    def dang_ky_trinh_duyet(self, ham_tao) -> None:
        """Đăng ký factory bộ điều khiển trình duyệt RIÊNG cho module này.

        Chủ máy gọi hàm này trên chính thể hiện module (không qua lõi):
        ``module.dang_ky_trinh_duyet(lambda: controller)``. Factory có thể
        trả controller trực tiếp hoặc coroutine. Chưa đăng ký -> None.
        """
        self._ham_tao_trinh_duyet_rieng = ham_tao

    async def _lay_trinh_duyet_module(self):
        """Lấy controller: _tao_trinh_duyet (test) trước, rồi factory đã đăng ký.

        Lỗi ở factory -> None (fail-closed), module trả trinh_duyet_none.
        """
        tao = getattr(self, "_tao_trinh_duyet", None)
        td = tao() if callable(tao) else None
        if td is not None:
            return td
        ham = getattr(self, "_ham_tao_trinh_duyet_rieng", None)
        if not callable(ham):
            return None
        try:
            td = ham()
            if asyncio.iscoroutine(td):
                td = await td
            return td
        except Exception as _loi:
            log.warning("%s: %s bỏ qua lỗi kiểu %s", self.tien_to, "_lay_trinh_duyet_module", type(_loi).__name__)
            return None

    def totp_da_luu(self, khoa: str):
        """TOTP đã lưu cho một khoá/email, từ kho riêng mã hoá của module này.

        Trả BiMatTotp (mã được tính lúc gọi, không lưu mã), hoặc None nếu
        chưa lưu. Không bao giờ trả secret thô, không log secret.
        """
        if self.kho is None:
            return None
        try:
            ds = self.kho.doc("totp") or {}
        except Exception as _loi:
            log.warning("%s: %s bỏ qua lỗi kiểu %s", self.tien_to, "totp_da_luu", type(_loi).__name__)
            return None
        mk = ds.get(str(khoa or "").strip().lower()) if isinstance(ds, dict) else None
        return BiMatTotp(mk) if isinstance(mk, str) and mk else None

    def luu_totp(self, khoa: str, email: str, secret: str) -> bool:
        """Lưu secret TOTP (Base32) vào kho riêng của module này. Sai khuôn -> False.

        Secret chỉ được lưu khi chủ máy gọi tường minh hàm này; module KHÔNG
        tự trích secret từ đối tượng mã TOTP (mã chỉ là mã 6 số, không phải
        secret), và không bao giờ log secret.
        """
        if self.kho is None:
            return False
        s = str(secret or "").strip().upper().replace(" ", "").replace("-", "")
        if not (16 <= len(s) <= 128) or any(c not in "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567" for c in s):
            return False
        try:
            ds = self.kho.doc("totp") or {}
            if not isinstance(ds, dict):
                ds = {}
            ds[str(khoa).strip().lower()] = s
            if email:
                ds[str(email).strip().lower()] = s
            self.kho.luu("totp", ds)
            return True
        except Exception as e:
            log.warning("%s: không lưu được TOTP: %s", self.tien_to, type(e).__name__)
            return False

    async def _xu_ly_2fa(self, trinh_duyet, totp) -> str:
        """Kênh TOTP trong module: gặp 2FA mà có TOTP đã lưu thì tự điền mã.

        Trả "" nếu đã điền mã, "can_nguoi" nếu không có TOTP/mã rỗng,
        "loi_module" nếu điền/bấm lỗi. Mã được tính đúng lúc gọi, rồi
        ghi đè biến mã và xoá totp ngay sau khi dùng. Không có TOTP ->
        dừng ở can_nguoi, KHÔNG cố vượt bằng cách khác.
        CAPTCHA/selfie/điện thoại/khóa/tap/code không có TOTP không đi
        qua hàm này, chúng dừng ở can_nguoi ở tầng gọi.
        """
        if totp is None:
            return "can_nguoi"
        try:
            ma = totp.lay() if callable(getattr(totp, "lay", None)) else str(totp)
        except Exception:
            ma = ""
        if not ma:
            try:
                totp.xoa()
            except Exception as _loi:
                log.warning("%s: %s bỏ qua lỗi kiểu %s", self.tien_to, "_xu_ly_2fa", type(_loi).__name__)
                pass
            return "can_nguoi"
        try:
            await trinh_duyet.dien("ma_xac_minh", ma)
            await trinh_duyet.bam("xac_nhan_2fa")
            return ""
        except Exception as _loi:
            log.warning("%s: %s bỏ qua lỗi kiểu %s", self.tien_to, "_xu_ly_2fa", type(_loi).__name__)
            return "loi_module"
        finally:
            ma = None  # noqa: F841
            try:
                totp.xoa()
            except Exception as _loi:
                log.warning("%s: %s bỏ qua lỗi kiểu %s", self.tien_to, "_xu_ly_2fa", type(_loi).__name__)
                pass

    def _lay_khoa_tu_dong(self):
        """Khóa serial RIÊNG của module này, tạo lười (không gắn vòng lặp lúc import)."""
        if getattr(self, "_khoa_tu_dong", None) is None:
            self._khoa_tu_dong = asyncio.Lock()
        return self._khoa_tu_dong

    def dat_lai_trang_thai_tu_dong(self) -> None:
        """Dùng cho test: xoá khóa serial, cửa sổ hoãn captcha, mốc T2 của module này."""
        self._khoa_tu_dong = None
        self._captcha_den_het = 0.0
        self._captcha_den_khoa = None
        self._lan_t2 = {}

    async def khoi_phuc_tu_dong(self, khoa: str, email: str = "",
                                mat_khau=None, totp=None, trinh_duyet=None,
                                nghi_t1_giay: float = 0.0,
                                cach_dang_nhap=None,
                                ho_so_google=None) -> KetQuaKhoiPhuc:
        """Thang T0-T3 ĐẦY ĐỦ, tự chứa trong module này. Gọi trực tiếp cũng chạy.

        - T0: lam_moi_phien(khoa) — chỉ kiểm, không bịa refresh endpoint.
        - T1: nghỉ nghi_t1_giay rồi kiểm lại (mặc định 0 để test không chờ).
        - T2: khóa serial riêng + hoãn captcha riêng + đăng nhập lại bằng
          mật khẩu và TOTP đã lưu qua trình duyệt (xem _dang_nhap_bang_trinh_duyet).
        - T3: kiểm lại bằng lam_moi_phien; nếu khoa là id ngoài module
          (vd: id kho MCP, không phải khoá nội bộ) mà lam_moi không nhận,
          thì lấy luôn kết quả xác minh phiên của T2 (module đã kiểm token/
          cookie trong lúc đăng nhập), không báo hỏng giả.
        - Tầng (c) vẫn là tai_khoan_ke() riêng, người gọi tự chọn khoá kế;
          khoi_phuc_tu_dong không tự đổi tài khoản âm thầm.
        Trả KetQuaKhoiPhuc với tang T0/T1/T2/T3 và mã riêng, không bí mật.
        """
        khoa = str(khoa or "")
        email = str(email or "")
        mat_khau_dung = mat_khau
        totp_dung = totp
        try:
            # T0
            if khoa:
                try:
                    kq0 = await self.lam_moi_phien(khoa)
                except Exception:
                    kq0 = None
                if kq0 is not None and (dung := ket_qua_dung_tham_do(kq0, "T0")) is not None:
                    return dung
            # T1
            if nghi_t1_giay and nghi_t1_giay > 0:
                await asyncio.sleep(float(nghi_t1_giay))
                if khoa:
                    try:
                        kq1 = await self.lam_moi_phien(khoa)
                    except Exception:
                        kq1 = None
                    if kq1 is not None and (dung := ket_qua_dung_tham_do(kq1, "T1")) is not None:
                        return dung
            # T2, trong khóa serial riêng của module này
            async with self._lay_khoa_tu_dong():
                bay_gio = time.time()
                if bay_gio < getattr(self, "_captcha_den_het", 0.0):  # chặn cả khoá vừa gặp captcha: thử lại ngay chỉ thêm một lần gặp captcha
                    return KetQuaKhoiPhuc(False, tang="T2", ma_loi="captcha_hoan")
                # NV300: cách theo từng tài khoản — google thì tái dùng hồ
                # sơ, không cần mật khẩu; không truyền cách thì giữ đường
                # mật khẩu như cũ.
                cach = cach_dang_nhap \
                    if cach_dang_nhap in ("google", "email") else "email"
                if mat_khau_dung is None:
                    mat_khau_dung = self.mat_khau_da_luu(khoa) or self.mat_khau_da_luu(email)
                if mat_khau_dung is None and cach != "google":
                    return KetQuaKhoiPhuc(False, tang="T2", ma_loi="thieu_mat_khau")
                if totp_dung is None:
                    totp_dung = self.totp_da_luu(khoa) or self.totp_da_luu(email)
                td = trinh_duyet if trinh_duyet is not None else await self._lay_trinh_duyet_module()
                self._trinh_duyet_da_dung = td
                if cach == "google":
                    if td is None:
                        return KetQuaKhoiPhuc(False, tang="T2", ma_loi="trinh_duyet_none",
                                              nguon_loi="dich_vu_phu")
                    kq2 = await self.tai_dung_ho_so(
                        ho_so_google or "", td,
                        chu_giu=khoa_serial.dinh_danh_chu(
                            email, ho_so_google or ""))
                else:
                    kq2 = await self._dang_nhap_bang_trinh_duyet(email, mat_khau_dung, td, totp=totp_dung)
                self._lan_t2[khoa] = time.time()
                if not kq2.thanh_cong:
                    ma = kq2.ma_loi or "loi_module"
                    if ma in ("captcha", "thu_thach_truoc_khi_dien"):
                        self._captcha_den_het = time.time() + float(getattr(self, "_captcha_hoan_giay", 1800.0))
                        self._captcha_den_khoa = khoa
                    return KetQuaKhoiPhuc(False, tang="T2", ma_loi=ma,
                                          ma_trang_thai=kq2.ma_trang_thai,
                                          nguon_loi=getattr(kq2, "nguon_loi", "khong_xac_dinh"),
                                          can_nguoi=(ma in ("can_nguoi", "thu_thach_truoc_khi_dien")))
                # T3
                if khoa:
                    try:
                        kq3 = await self.lam_moi_phien(khoa)
                    except Exception:
                        kq3 = None
                    if kq3 is not None and (dung := ket_qua_dung_tham_do(kq3, "T3")) is not None:
                        return dung
                # T2 đã tự xác minh phiên trong lúc đăng nhập, nên vẫn tính thành công.
                return KetQuaKhoiPhuc(True, tang="T2")
        finally:
            if mat_khau_dung is not None:
                try:
                    mat_khau_dung.xoa()
                except Exception as _loi:
                    log.warning("%s: %s bỏ qua lỗi kiểu %s", self.tien_to, "khoi_phuc_tu_dong", type(_loi).__name__)
                    pass
            if totp_dung is not None:
                try:
                    totp_dung.xoa()
                except Exception as _loi:
                    log.warning("%s: %s bỏ qua lỗi kiểu %s", self.tien_to, "khoi_phuc_tu_dong", type(_loi).__name__)
                    pass

    def quy_tac_tin_hieu(self) -> list:
        """Quy tắc tín hiệu bằng CẤU TRÚC (NV94-b): module KHAI, mã tín hiệu MỞ.

        Dịch vụ thực thi: cookie đặc trưng có/không, URL đích — không dò chữ.
        Chỉ NHẬN RA thử thách → can_nguoi (không tự vượt).
        """
        return [dict(q) for q in _QUY_TAC_TIN_HIEU]
    def ho_so_trinh_duyet(self, khoa: str) -> str:
        """ID workspace cho noVNC: đúng khuôn chữ/số/gạch ngang/gạch dưới."""
        bam = hashlib.sha256(str(khoa).encode("utf-8")).hexdigest()[:16]
        return f"chatgpt-web-{bam}"

    def tai_khoan_cua(self, khoa: str) -> dict | None:
        tk = self._tim__tai_khoan_obj(khoa)
        return {"email": tk.email, "ho_so": tk.ho_so} if tk else None


    # -- đăng nhập theo hợp đồng NV67 (NV88 mở rộng) ---------------------------

    _URL_DANG_NHAP = "https://chatgpt.com/auth/login"

    async def _doc_bearer_trinh_duyet(self, trinh_duyet) -> str | None:
        try:
            cookies = await trinh_duyet.doc_cookie("chatgpt.com")
        except Exception as e:
            log.warning("chatgpt-web: đọc cookie trình duyệt lỗi: %s", type(e).__name__)
            return None
        token = await self._doi_cookie_lay_bearer(cookies)
        if token:
            return token
        if isinstance(cookies, dict):
            truc_tiep = cookies.get("access_token")
            if isinstance(truc_tiep, str) and truc_tiep.strip():
                return truc_tiep.strip()
        return None

    async def _doi_cookie_lay_bearer(self, cookies) -> str | None:
        if not isinstance(cookies, dict) or not cookies:
            return None
        try:
            client = self._tao_client("")
            try:
                return await client.doc_bearer_tu_phien(cookies)
            finally:
                await client.close()
        except Exception as e:
            log.warning("chatgpt-web: đổi cookie lấy bearer lỗi: %s", type(e).__name__)
            return None

    async def _kiem_token(self, token: str, *, nem_loi: bool = False) -> dict | None:
        """Kiểm token qua /backend-api/me; chỉ ném lỗi khi nơi gọi cần mã gốc."""
        try:
            me = await self._tao_client(token).init()
        except Exception:
            if nem_loi:
                raise
            return None
        if isinstance(me, dict):
            # NV285: cùng bước init này cũng giữ limits_progress (nếu có).
            with self._khoa:
                for tk in self._tai_khoan:
                    if tk.token == token:
                        self._ap_dung_han_muc_tu_me(tk, me)
        return me if isinstance(me, dict) else {}

    async def _dang_nhap_bang_trinh_duyet(self, email: str, mat_khau: BiMatTam,
                                          trinh_duyet, totp=None, *, khoa_cu=None) -> KetQuaDangNhap:
        """Điền form và lấy Bearer từ JSON phiên sau đăng nhập."""
        # Mã lỗi RIÊNG của module này (không chìm thành can_nguoi):
        # trinh_duyet_none (chưa nối controller), het_gio (hết thời gian),
        # thu_thach_truoc_khi_dien (trang đã có thử thách trước khi điền).
        # 2FA có TOTP đã lưu thì tự điền mã; không có TOTP hoặc gặp
        # CAPTCHA/Cloudflare/xác minh thiết bị thì dừng ở can_nguoi.
        if trinh_duyet is None:
            return _LoiTrinhDuyetTruocSubmit(False, ma_loi="trinh_duyet_none")
        try:
            await trinh_duyet.mo_trang(self._URL_DANG_NHAP)
            tin_hieu = await trinh_duyet.tin_hieu(self.quy_tac_tin_hieu())
        except TimeoutError:
            return _LoiTrinhDuyetTruocSubmit(False, ma_loi="het_gio")
        except Exception:
            return _LoiTrinhDuyetTruocSubmit(False, ma_loi="loi_module")
        if ("captcha" in tin_hieu or "xac_minh" in tin_hieu
                or "xac_minh_thiet_bi" in tin_hieu
                or "cloudflare" in tin_hieu
                or "thu_thach_truy_cap" in tin_hieu):
            # CAPTCHA/xác minh/xác minh thiết bị/Cloudflare/thử thách truy
            # cập: dừng, KHÔNG cố vượt. NV309-chatgpt: tập dừng này bằng
            # _TIN_HIEU_CAN_NGUOI trừ "2fa".
            # — trước đây thiếu xac_minh_thiet_bi + thu_thach_truy_cap nên hai
            # thử thách đó lọt qua bước điền (lỗi cùng lớp với Cloudflare của
            # Claude trước NV309-claude).
            return KetQuaDangNhap(False, ma_loi="thu_thach_truoc_khi_dien")
        if "2fa" in tin_hieu:
            if totp is None:
                return KetQuaDangNhap(False, ma_loi="thu_thach_truoc_khi_dien")
            loi_2fa = await self._xu_ly_2fa(trinh_duyet, totp)
            if loi_2fa:
                return KetQuaDangNhap(False, ma_loi=loi_2fa)
        else:
            mat_khau_tho = mat_khau.lay()
            try:
                await trinh_duyet.dien("email", email)
                await trinh_duyet.dien("mat_khau", mat_khau_tho)
            except TimeoutError:
                return _LoiTrinhDuyetTruocSubmit(False, ma_loi="het_gio")
            except Exception:
                return _LoiTrinhDuyetTruocSubmit(False, ma_loi="loi_module")
            else:
                try:
                    await trinh_duyet.bam("dang_nhap")
                except TimeoutError:
                    return KetQuaDangNhap(False, ma_loi="het_gio")
                except Exception:
                    return KetQuaDangNhap(False, ma_loi="loi_module")
            finally:
                mat_khau_tho = None  # noqa: F841
            try:
                tin_hieu_sau = await trinh_duyet.tin_hieu(self.quy_tac_tin_hieu())
            except Exception:
                tin_hieu_sau = set()
            if ("captcha" in tin_hieu_sau or "xac_minh" in tin_hieu_sau
                    or "xac_minh_thiet_bi" in tin_hieu_sau
                    or "cloudflare" in tin_hieu_sau
                    or "thu_thach_truy_cap" in tin_hieu_sau):
                return KetQuaDangNhap(False, ma_loi="thu_thach_truoc_khi_dien")
            if "2fa" in tin_hieu_sau:
                if totp is None:
                    return KetQuaDangNhap(False, ma_loi="thu_thach_truoc_khi_dien")
                loi_2fa = await self._xu_ly_2fa(trinh_duyet, totp)
                if loi_2fa:
                    return KetQuaDangNhap(False, ma_loi=loi_2fa)
        token = await self._doc_bearer_trinh_duyet(trinh_duyet)
        if not token:
            return KetQuaDangNhap(False, ma_loi="khong_lay_duoc_phien")
        me = await self._kiem_token(token)
        if me is None:
            return KetQuaDangNhap(False, ma_loi="phien_khong_dung_duoc")
        if khoa_cu:
            email_moi = me.get("email")
            if not isinstance(email_moi, str) or email_moi.strip().casefold() != email.casefold():
                return KetQuaDangNhap(False, ma_loi="can_nguoi")
            if token != self._tim_token(khoa_cu):
                gan = self._thay_token_jwt(khoa_cu, token)
                if not gan.get("ok"):
                    return KetQuaDangNhap(False, ma_loi="loi_module")
            khoa_moi = self._khoa_tu_token(token)
            self._luu_mat_khau(khoa_moi, email, mat_khau)
            return KetQuaDangNhap(True, cookie=token)
        # Ghi bền token như chatgpt2api ghi JWT vào pool: đường NV210
        # gan_jwt_tu_dang_nhap đã có sẵn trong module này (thay khoá cũ
        # cùng email, hoặc thêm mới; nhiều khoá cùng email thì từ chối).
        # Ghi bền hỏng thì rơi về bộ nhớ, không làm hỏng lần đăng nhập
        # vừa thành công — token vẫn dùng được trong phiên đang chạy.
        try:
            gan = self.gan_jwt_tu_dang_nhap(email, token)
        except Exception:
            gan = {"ok": False}
        if not (isinstance(gan, dict) and gan.get("ok")):
            self._them_token(token)
        khoa = self._khoa_tu_token(token)
        self._luu_mat_khau(khoa, email, mat_khau)
        return KetQuaDangNhap(True, cookie=token)

    async def dang_nhap(self, tai_khoan: DongDaTach,
                        trinh_duyet=None) -> KetQuaDangNhap:
        """Hợp đồng NV67: cookie → kiểm; mat_khau → trình duyệt; dang_nhap_lai →
        mật khẩu đã lưu. BiMatTam luôn bị xoá sau khi dùng (kể cả lỗi).
        NV309-a: `trinh_duyet` — controller lõi cấp trước khi gọi (thắng
        factory/hook đã đăng ký); None → hỏi `_lay_trinh_duyet_module()."""
        loai = tai_khoan.loai
        # NV300: lần gọi mang cách tường minh (đường lõi gắn từ bản ghi) thì
        # đổi đường tương ứng: google → tái dùng hồ sơ, không đòi mật khẩu.
        if loai in ("mat_khau", "dang_nhap_lai") \
                and getattr(tai_khoan, "cach_dang_nhap", "") == "google":
            loai = "google"
        try:
            if loai == "google":
                td = (trinh_duyet if trinh_duyet is not None
                      else await self._lay_trinh_duyet_module())
                self._trinh_duyet_da_dung = td
                return await self.tai_dung_ho_so(
                    getattr(tai_khoan, "ho_so_google", "") or "", td,
                    chu_giu=khoa_serial.dinh_danh_chu(
                        tai_khoan.email,
                        getattr(tai_khoan, "ho_so_google", "") or ""))
            if loai == "cookie":
                token = tai_khoan.cookie.lay() if tai_khoan.cookie else ""
                if not token:
                    return KetQuaDangNhap(False, ma_loi="thieu_cookie")
                try:
                    await self._kiem_token(token, nem_loi=True)
                except (LoiHetGio, LoiMayChu):
                    return KetQuaDangNhap(False, ma_loi="loi_mang")
                except LoiSaiKhuon as e:
                    return KetQuaDangNhap(False, ma_loi="sai_khuon", ma_trang_thai=e.ma)
                except LoiXacThuc as e:
                    return KetQuaDangNhap(False, ma_loi="phien_khong_dung_duoc", ma_trang_thai=e.ma)
                except LoiChatGPTWeb as e:
                    return KetQuaDangNhap(False, ma_loi="loi_may_chu", ma_trang_thai=e.ma)
                except Exception:
                    return KetQuaDangNhap(False, ma_loi="loi_mang")
                self._them_token(token)
                return KetQuaDangNhap(True, cookie=token)
            if loai == "mat_khau":
                if tai_khoan.mat_khau is None:
                    return KetQuaDangNhap(False, ma_loi="thieu_mat_khau")
                td = (trinh_duyet if trinh_duyet is not None
                      else await self._lay_trinh_duyet_module())
                self._trinh_duyet_da_dung = td
                return await self._dang_nhap_bang_trinh_duyet(
                    tai_khoan.email, tai_khoan.mat_khau, td, totp=tai_khoan.totp)
            if loai == "dang_nhap_lai":
                bm = self.mat_khau_da_luu(tai_khoan.email)
                if bm is None:
                    return KetQuaDangNhap(False, ma_loi="khong_co_mat_khau_luu")
                td = (trinh_duyet if trinh_duyet is not None
                      else await self._lay_trinh_duyet_module())
                self._trinh_duyet_da_dung = td
                totp_dung = tai_khoan.totp or self.totp_da_luu(tai_khoan.email)
                try:
                    return await self._dang_nhap_bang_trinh_duyet(
                        tai_khoan.email, bm, td, totp=totp_dung)
                finally:
                    bm.xoa()
                    if totp_dung is not None:
                        try:
                            totp_dung.xoa()
                        except Exception as _loi:
                            log.warning("%s: %s bỏ qua lỗi kiểu %s", self.tien_to, "dang_nhap", type(_loi).__name__)
            return KetQuaDangNhap(False, ma_loi="loai_khong_ho_tro")
        finally:
            tai_khoan.xoa_bi_mat()

    # -- các tầng khôi phục NV88 ------------------------------------------------

    async def lam_moi_phien(self, khoa: str) -> KetQuaKhoiPhuc:
        """Tầng (a): kiểm token còn sống bằng /backend-api/me.

        chatgpt.com không có endpoint làm mới token công khai (kho tham khảo
        cũng phải đăng nhập lại khi token chết) — tầng này chỉ kiểm tra.
        """
        token = self._tim_token(khoa)
        if token is None:
            return KetQuaKhoiPhuc(False, tang="a", ma_loi="khoa_khong_co")
        try:
            me = await self._tao_client(token).init()
        except LoiXacThuc as e:
            return KetQuaKhoiPhuc(False, tang="a", ma_loi="het_han",
                                  ma_trang_thai=e.ma, nguon_loi="nha_cung_cap",
                                  nguyen_nhan="phien_bi_tu_choi")
        except LoiSaiKhuon as e:
            return KetQuaKhoiPhuc(False, tang="a", ma_trang_thai=e.ma,
                                  nguon_loi="parser", nguyen_nhan="sai_cau_truc")
        except LoiChatGPTWeb as e:
            if isinstance(e, LoiHetGio) or isinstance(e, LoiMayChu):
                return KetQuaKhoiPhuc(False, tang="a", ma_loi="loi_mang",
                                      nguon_loi="mang", nguyen_nhan="loi_mang")
            return KetQuaKhoiPhuc(False, tang="a", ma_loi="loi_may_chu",
                                  ma_trang_thai=e.ma, nguon_loi="nha_cung_cap",
                                  nguyen_nhan=("truy_cap_bi_tu_choi" if e.ma == 403
                                               else "loi_may_chu"))
        except Exception:
            return KetQuaKhoiPhuc(False, tang="a", ma_loi="loi_mang", nguon_loi="mang")
        if not isinstance(me, dict):
            return KetQuaKhoiPhuc(False, tang="a", ma_loi="loi_module", nguon_loi="parser")
        return KetQuaKhoiPhuc(True, tang="a")

    async def dang_nhap_tu_dong(self, tai_khoan: TaiKhoanCanKhoiPhuc,
                                trinh_duyet, totp=None) -> KetQuaKhoiPhuc:
        """Tầng (b): đăng nhập lại bằng mật khẩu đã lưu qua trình duyệt.

        Tầng này nay cũng đi qua kênh TOTP của module (totp truyền vào, hoặc
        totp đã lưu nếu không truyền), và dùng controller đã đăng ký riêng
        cho module này nếu trinh_duyet không được truyền vào. Mã lỗi riêng
        của module được giữ nguyên, không gộp thành can_nguoi.
        """
        totp_dung = totp or getattr(tai_khoan, "totp", None)
        if totp_dung is None:
            totp_dung = self.totp_da_luu(tai_khoan.khoa) or self.totp_da_luu(tai_khoan.email)
        try:
            bm = tai_khoan.mat_khau
            if bm is None:
                return KetQuaKhoiPhuc(False, tang="b", ma_loi="thieu_mat_khau")
            td = trinh_duyet if trinh_duyet is not None else await self._lay_trinh_duyet_module()
            kq = await self._dang_nhap_bang_trinh_duyet(
                tai_khoan.email, bm, td, totp=totp_dung,
                khoa_cu=tai_khoan.khoa if getattr(td, "ho_so_id", "") else None)
            if kq.thanh_cong:
                return KetQuaKhoiPhuc(True, tang="b", khoa_moi=self._khoa_tu_token(kq.cookie))
            return KetQuaKhoiPhuc(False, tang="b", ma_loi=kq.ma_loi or "loi_module",
                                  ma_trang_thai=kq.ma_trang_thai,
                                  nguon_loi=getattr(kq, "nguon_loi", "khong_xac_dinh"),
                                  can_nguoi=(kq.ma_loi in ("can_nguoi", "thu_thach_truoc_khi_dien")))
        finally:
            if tai_khoan.mat_khau is not None:
                tai_khoan.mat_khau.xoa()
            if totp_dung is not None:
                try:
                    totp_dung.xoa()
                except Exception as _loi:
                    log.warning("%s: %s bỏ qua lỗi kiểu %s", self.tien_to, "dang_nhap_tu_dong", type(_loi).__name__)
                    pass

    def tai_khoan_ke(self, khoa: str) -> str | None:
        """Tầng (c): khoá kế còn khoẻ (chưa bị đánh dấu hỏng); hết → None."""
        with self._khoa:
            ds = [self._khoa_tu_token(tk.token) for tk in self._tai_khoan]
        khoa = str(khoa)
        con_khoe = [k for k in ds if k != khoa and k not in self._hong]
        if con_khoe:
            return con_khoe[0]
        # Chỉ còn chính nó và nó khoẻ → không có «kế».
        return None

    def danh_dau_hong(self, khoa: str, ma_loi: str) -> None:
        """Đánh dấu tài khoản hỏng để tầng (c) bỏ qua."""
        self._hong.add(str(khoa))

    def khoa_tai_khoan(self) -> list[str]:
        """NV91-P2: khoá mờ mọi tài khoản (vòng làm mới định kỳ của lõi liệt kê)."""
        with self._khoa:
            return [self._khoa_tu_token(tk.token) for tk in self._tai_khoan]

    def danh_dau_khoe(self, khoa: str) -> None:
        """NV91-P2: tài khoản khoẻ lại sau tự khôi phục → bỏ đánh dấu hỏng."""
        self._hong.discard(str(khoa))

    # -- tự làm mới JWT (NV207) ------------------------------------------------
    # Hợp đồng với vòng nền app/lam_moi_jwt.py: `lam_moi_jwt(khoa) -> dict`
    # (không ném; dict có `ma` nêu kết quả). Các móc nối gạch dưới do
    # modules/chatgpt-web/lam_moi_jwt.py gọi qua getattr.

    async def lam_moi_jwt(self, khoa: str) -> dict:
        """NV207: một lượt làm mới JWT cho một khoá (vòng nền gọi)."""
        try:
            return await self._bo_lam_moi_jwt.lam_moi(khoa)
        except Exception as e:  # không để vòng nền vỡ vì một khoá
            log.warning("chatgpt-web: lam_moi_jwt(%s) lỗi không ngờ: %s",
                        khoa, type(e).__name__)
            return {"ok": False, "khoa": str(khoa), "ma": "loi_noi_bo"}

    def _tim__tai_khoan_obj(self, khoa: str):
        """_TaiKhoan có khoá mờ == khoa, hoặc None."""
        khoa = str(khoa or "")
        with self._khoa:
            for tk in self._tai_khoan:
                if self._khoa_tu_token(tk.token) == khoa:
                    return tk
        return None

    def _truong_cau_hinh_jwt(self) -> list:
        """Định nghĩa trường cấu hình từ manifest (dùng cho ghep/luu_cai_dat)."""
        global _TRUONG_CAU_HINH_CACHE
        try:
            return _TRUONG_CAU_HINH_CACHE
        except NameError:
            pass
        try:
            with open(_THU_MUC_MODULE / "manifest.json", encoding="utf-8") as f:
                man = json.load(f)
            _TRUONG_CAU_HINH_CACHE = man.get("truong_cau_hinh") or []
        except Exception:
            _TRUONG_CAU_HINH_CACHE = []
        return _TRUONG_CAU_HINH_CACHE

    def _thay_token_jwt(self, khoa_cu: str, token_moi: str) -> dict:
        """Thay token cũ bằng token mới BẰNG ĐƯỜNG cai {giu, them}.

        Đọc-ghép-lưu trong khoá module (không để hai lượt làm mới đè nhau):
        đọc cấu hình đã lưu → `kho.ghep_cau_hinh` với {giu: mọi chỉ số trừ
        mục cũ, them: [token mới]} → `kho.luu_cai_dat`. Rồi cập nhật bộ nhớ
        + bản ghi kho riêng. Không log token.
        """
        from app import kho as kho_loi
        khoa_cu = str(khoa_cu or "")
        token_moi = str(token_moi or "")
        if not token_moi:
            return {"ok": False, "ma_loi": "token_moi_rong"}
        loi = None
        with self._khoa:
            ds_khoa = [self._khoa_tu_token(tk.token) for tk in self._tai_khoan]
            if khoa_cu not in ds_khoa:
                return {"ok": False, "ma_loi": "token_da_doi"}
            token_cu = self._tai_khoan[ds_khoa.index(khoa_cu)].token
            if token_cu == token_moi:
                return {"ok": False, "ma_loi": "token_da_doi"}
            # Đọc-ghép-lưu cấu hình đã lưu (đường {giu, them} của kho).
            try:
                truong = self._truong_cau_hinh_jwt()
                muc = None
                ds_mod, _canh_bao = kho_loi.doc_modules()
                for m in ds_mod or []:
                    if isinstance(m, dict) and m.get("id") == MODULE_ID:
                        muc = m
                        break
                da_luu = kho_loi.doc_cau_hinh(MODULE_ID, truong, muc) \
                    if muc else {}
                cu = da_luu.get("tai_khoan")
                cu = list(cu) if isinstance(cu, list) else []
                try:
                    idx_luu = cu.index(token_cu)
                except ValueError:
                    idx_luu = None
                if idx_luu is None:
                    # Cấu hình lưu lệch khỏi bộ nhớ (ai đó vừa sửa tay):
                    # giữ nguyên đã lưu + thêm mới (ghep tự khử trùng).
                    giu = list(range(len(cu)))
                else:
                    giu = [i for i in range(len(cu)) if i != idx_luu]
                ghep = kho_loi.ghep_cau_hinh(
                    truong, da_luu,
                    {"tai_khoan": {"giu": giu, "them": [token_moi]}})
                kho_loi.luu_cai_dat(MODULE_ID, truong, ghep)
            except Exception as e:
                loi = type(e).__name__
            else:
                # Cập nhật bộ nhớ (giữ email/gói/hồ sơ đã làm giàu).
                ds_khoa = [self._khoa_tu_token(tk.token) for tk in self._tai_khoan]
                if khoa_cu not in ds_khoa:  # ai đó đã thay trong lúc mình lưu
                    return {"ok": False, "ma_loi": "token_da_doi"}
                tk = self._tai_khoan[ds_khoa.index(khoa_cu)]
                tk.token = token_moi
                tk.client = None
                tk.khoe = True
                tk.loai_loi = None
        if loi is not None:
            log.warning("lam-moi-jwt: lưu cấu hình sau thay token lỗi: %s", loi)
            return {"ok": False, "ma_loi": "loi_luu_cau_hinh"}
        self._luu_ban_ghi_tai_khoan()
        return {"ok": True, "khoa_moi": self._khoa_tu_token(token_moi)}

    def gan_jwt_tu_dang_nhap(self, email: str, token: str, ho_so: str | None = None) -> dict:
        """NV210 (điều phối nối): đưa JWT vừa đăng nhập thành công vào khoá sổ và GẮN ``ho_so``.

        Nhận diện tài khoản bằng EMAIL (claim trong JWT / email của chính tài khoản vừa đăng nhập —
        dữ liệu chắc chắn, không đoán chuỗi). Đúng MỘT khoá cùng email → thay token cũ bằng token mới
        (``_thay_token_jwt``: đọc-ghép-lưu cấu hình bền trong khoá module); chưa có khoá nào → thêm mới;
        NHIỀU khoá cùng email → từ chối (mơ hồ, không đoán). Rồi gắn email/hồ sơ vào bản ghi để NV207
        làm mới được về sau. Không log token. Trả {ok, khoa?, thay_the?, ma_loi?}."""
        token = str(token or "").strip()
        email_chuan = str(email or "").strip().lower()
        if not token or not email_chuan:
            return {"ok": False, "ma_loi": "thieu_du_lieu"}
        with self._khoa:
            da_co = any(tk.token == token for tk in self._tai_khoan)
            khop = [tk for tk in self._tai_khoan
                    if (tk.email or "").strip().lower() == email_chuan and tk.token != token]
            khoa_cu = self._khoa_tu_token(khop[0].token) if len(khop) == 1 else None
        if len(khop) > 1:
            return {"ok": False, "ma_loi": "mo_ho_nhieu_khoa_cung_email"}
        thay_the = False
        if not da_co:
            if khoa_cu is not None:
                kq = self._thay_token_jwt(khoa_cu, token)
                if not kq.get("ok"):
                    return {"ok": False, "ma_loi": kq.get("ma_loi") or "loi_thay_token"}
                thay_the = True
            else:
                kq = self._them_token_ben(token)
                if not kq.get("ok"):
                    return {"ok": False, "ma_loi": kq.get("ma_loi") or "loi_them_token"}
        with self._khoa:
            tk = next((t for t in self._tai_khoan if t.token == token), None)
            if tk is None:
                return {"ok": False, "ma_loi": "khong_thay_khoa_sau_khi_gan"}
            if not tk.email:
                tk.email = email_chuan
            if ho_so:
                tk.ho_so = str(ho_so)
        self._luu_ban_ghi_tai_khoan()
        return {"ok": True, "khoa": self._khoa_tu_token(token), "thay_the": thay_the}

    def _them_token_ben(self, token: str) -> dict:
        """Thêm MỘT token mới vào cấu hình bền (giữ nguyên các token đang có) rồi vào bộ nhớ.
        Cùng đường đọc-ghép-lưu với ``_thay_token_jwt``; không log token."""
        from app import kho as kho_loi
        loi = None
        with self._khoa:
            try:
                truong = self._truong_cau_hinh_jwt()
                muc = None
                ds_mod, _canh_bao = kho_loi.doc_modules()
                for m in ds_mod or []:
                    if isinstance(m, dict) and m.get("id") == MODULE_ID:
                        muc = m
                        break
                da_luu = kho_loi.doc_cau_hinh(MODULE_ID, truong, muc) if muc else {}
                cu = da_luu.get("tai_khoan")
                cu = list(cu) if isinstance(cu, list) else []
                ghep = kho_loi.ghep_cau_hinh(
                    truong, da_luu,
                    {"tai_khoan": {"giu": list(range(len(cu))), "them": [token]}})
                kho_loi.luu_cai_dat(MODULE_ID, truong, ghep)
            except Exception as e:
                loi = type(e).__name__
            else:
                if not any(t.token == token for t in self._tai_khoan):
                    self._tai_khoan.append(_TaiKhoan(token))
        if loi is not None:
            log.warning("chatgpt-web: lưu cấu hình khi thêm khoá lỗi: %s", loi)
            return {"ok": False, "ma_loi": "loi_luu_cau_hinh"}
        self._xoa_khoi_go_bo(self._khoa_tu_token(token))
        return {"ok": True}

    def _doc_trang_thai_jwt(self) -> dict:
        """Sổ trạng thái làm mới JWT (kho riêng, không bí mật)."""
        if self.kho is None:
            return {}
        try:
            tt = self.kho.doc("jwt_lam_moi") or {}
        except Exception:
            return {}
        return tt if isinstance(tt, dict) else {}

    def _luu_trang_thai_jwt(self, tt: dict) -> None:
        if self.kho is None:
            return
        try:
            self.kho.luu("jwt_lam_moi", dict(tt))
        except Exception as e:
            log.warning("lam-moi-jwt: không lưu được trạng thái: %s",
                        type(e).__name__)

    def _sau_lam_moi_jwt(self, khoa_moi: str, email_moi: str,
                         ho_so: str | None) -> None:
        """Làm giàu bản ghi sau làm mới (email đọc từ claim token mới)."""
        tk = self._tim__tai_khoan_obj(khoa_moi)
        if tk is None:
            return
        with self._khoa:
            if email_moi and not tk.email:
                tk.email = email_moi
            if ho_so and not tk.ho_so:
                tk.ho_so = ho_so
        self._luu_ban_ghi_tai_khoan()

    def jwt_trang_thai(self) -> dict:
        """NV207: trạng thái JWT từng khoá cho giao diện (không bí mật).

        Mỗi mục: khoa (mờ), email, het_han (ISO từ exp), con_lai_ngay,
        lam_moi {trang_thai, lan_lam_moi, ma_loi}, canh_bao (còn < ngưỡng
        mà chưa làm mới được).
        """
        from .lam_moi_jwt import con_lai_ngay as _con_lai, exp_cua as _exp, \
            het_han_iso as _iso
        nguong = float(getattr(self, "_jwt_nguong_ngay", 2.0) or 2.0)
        tt = self._doc_trang_thai_jwt()
        ra = []
        with self._khoa:
            ds = list(self._tai_khoan)
        for tk in ds:
            khoa = self._khoa_tu_token(tk.token)
            exp = _exp(tk.token)
            con_lai = _con_lai(exp)
            muc = tt.get(khoa) if isinstance(tt.get(khoa), dict) else {}
            trang_thai = str(muc.get("trang_thai") or "")
            da_lam_moi = trang_thai == "da_lam_moi"
            canh_bao = bool(exp is not None and con_lai is not None
                            and con_lai <= nguong and not da_lam_moi)
            ra.append({
                "khoa": khoa,
                "email": tk.email,
                "het_han": _iso(exp),
                "con_lai_ngay": round(con_lai, 2) if con_lai is not None else None,
                "lam_moi": {
                    "trang_thai": trang_thai or None,
                    "lan_lam_moi": muc.get("lan_lam_moi"),
                    "ma_loi": muc.get("ma_loi"),
                },
                "canh_bao": canh_bao,
            })
        return {"khoa": ra, "nguong_ngay": nguong}

    # -- tạo client: mối nối để test chích máy chủ giả ---------------------

    def _tao_client(self, token: str) -> ChatGPTWebClient:
        return ChatGPTWebClient(token, base_url=self._co_so_url or MAY_CHU_MAC_DINH)

    # -- hợp đồng lõi -------------------------------------------------------

    def nap(self, cau_hinh: dict) -> None:
        """Nạp cấu hình ĐÃ KIỂM — không gọi mạng, chỉ tách token.

        NV93: bỏ qua token đã bị go_tai_khoan gỡ (sổ go_bo trong kho riêng);
        khôi phục email/gói/hồ sơ đã làm giàu từ bản ghi kho riêng (không cần
        mạng). Làm giàu lại khi có mạng ở cai().
        """
        cau_hinh = cau_hinh or {}
        danh_sach = cau_hinh.get("tai_khoan") or []
        if isinstance(danh_sach, str):
            danh_sach = [danh_sach]
        go_bo = self._doc_go_bo()
        ban_ghi = self._doc_ban_ghi()
        tai_khoan = []
        for t in danh_sach:
            if not isinstance(t, str) or not str(t).strip():
                continue
            token = str(t).strip()
            khoa = self._khoa_tu_token(token)
            if khoa in go_bo:
                continue  # đã bị gỡ tường minh — không dựng lại
            tk = _TaiKhoan(token)
            tk.ap_dung_ban_ghi(ban_ghi.get(khoa))
            tai_khoan.append(tk)
        co_so = str(cau_hinh.get("co_so_url") or "").strip().rstrip("/") or None
        # NV207: cấu hình vòng làm mới JWT (số sai khuôn → mặc định + cảnh báo).
        url_dn = str(cau_hinh.get("dich_vu_dang_nhap_url") or "").strip().rstrip("/") or None
        khoa_dn = str(cau_hinh.get("khoa_dich_vu_dang_nhap") or "")
        nguong = _so_thuc_duong(cau_hinh.get("jwt_nguong_ngay"), _JWT_NGUONG_MAC_DINH)
        tran = _so_nguyen_duong(cau_hinh.get("jwt_tran_thu_ngay"), _JWT_TRAN_MAC_DINH)
        with self._khoa:
            self._tai_khoan = tai_khoan
            self._co_so_url = co_so
            self._dich_vu_dang_nhap_url = url_dn
            self._khoa_dich_vu_dang_nhap = khoa_dn
            self._jwt_nguong_ngay = nguong
            self._jwt_tran_thu_ngay = tran
        log.info("chatgpt-web: đã nạp %d tài khoản", len(tai_khoan))

    async def _kiem_co_so_url(self) -> None:
        if self._co_so_url:
            try:
                self._co_so_url = await kiem_url_lan(self._co_so_url)
            except ValueError as e:
                raise ValueError(f"co_so_url không hợp lệ: {e}") from None

    async def _init_tai_khoan(self, tk: _TaiKhoan) -> None:
        """Kiểm token + làm giàu email/gói khi mạng cho phép.

        Không mạng/không đọc được gói → tài khoản vẫn dùng được, email/gói
        giữ nguyên (hoặc "khong_ro"). Không bao giờ lộ token trong log.
        """
        if tk.client is None:
            tk.client = self._tao_client(tk.token)
        me = await tk.client.init()
        if isinstance(me, dict):
            email = str(me.get("email") or "").strip()
            if email and not tk.email:
                tk.email = email
            # NV285: giữ limits_progress từ chính bước init này.
            self._ap_dung_han_muc_tu_me(tk, me)
        if not tk.goi or tk.goi == "khong_ro":
            tk.goi = await self._lay_goi(tk.token)
        try:
            kq = await tk.client.lay_model()
            if kq:
                tk.model_that = kq
        except LoiXacThuc:
            raise
        except Exception as e:
            log.warning("chatgpt-web: không lấy được model ở _init_tai_khoan cho %s: %s",
                        tk.ten_che(), type(e).__name__)
        tk.trang_thai = "hoat_dong"
        self._luu_ban_ghi_tai_khoan()

    async def cai(self, cau_hinh: dict) -> dict:
        """Kiểm từng token bằng /backend-api/me (rẻ, không tốn lượt chat)."""
        self.nap(cau_hinh)
        try:
            await self._kiem_co_so_url()
        except ValueError as e:
            return {"ok": False, "ket_qua_tung_khoa": [], "loi": str(e)}
        # NV207: kiểm URL dịch vụ may-dang-nhap bằng cùng bộ kiểm SSRF của lõi.
        if self._dich_vu_dang_nhap_url:
            try:
                self._dich_vu_dang_nhap_url = await kiem_url_lan(
                    self._dich_vu_dang_nhap_url)
            except ValueError as e:
                return {"ok": False, "ket_qua_tung_khoa": [],
                        "loi": f"dich_vu_dang_nhap_url không hợp lệ: {e}"}
        with self._khoa:
            ds = list(self._tai_khoan)
        if not ds:
            return {"ok": False, "ket_qua_tung_khoa": [],
                    "loi": "Chưa nhập token nào (trường tai_khoan)."}
        ket_qua = []
        tot = []
        for i, tk in enumerate(ds):
            bat_dau = time.monotonic()
            try:
                await self._init_tai_khoan(tk)
            except LoiXacThuc:
                tk.khoe = False
                tk.loai_loi = "khoa_hong"
                ket_qua.append({"khoa": tk.ten_che(), "ok": False,
                                "do_tre_ms": int((time.monotonic() - bat_dau) * 1000),
                                "loi": "Token bị từ chối (401/403) — dán lại token mới."})
                log.warning("chatgpt-web: tài khoản %s bị từ chối ở bước cài", tk.ten_che())
            except LoiChatGPTWeb as e:
                tk.khoe = False
                tk.loai_loi = "may_chu_loi"
                ma_http = getattr(e, "http", None) or getattr(e, "ma", None)
                chi_tiet = f"HTTP {ma_http}" if isinstance(ma_http, int) else type(e).__name__
                ket_qua.append({"khoa": tk.ten_che(), "ok": False,
                                "do_tre_ms": int((time.monotonic() - bat_dau) * 1000),
                                "loi": f"Tạm thời không kiểm được ({chi_tiet})"})
            except Exception as e:  # không để ngoại lệ lạ vỡ bước cài
                tk.khoe = False
                tk.loai_loi = "may_chu_loi"
                ket_qua.append({"khoa": tk.ten_che(), "ok": False,
                                "do_tre_ms": int((time.monotonic() - bat_dau) * 1000),
                                "loi": f"Lỗi không ngờ: {type(e).__name__}"})
                log.warning("chatgpt-web: tài khoản %s lỗi không ngờ ở bước cài: %s",
                            tk.ten_che(), type(e).__name__)
            else:
                tk.khoe = True
                tk.loai_loi = None
                tot.append(i)
                ket_qua.append({"khoa": tk.ten_che(), "ok": True,
                                "do_tre_ms": int((time.monotonic() - bat_dau) * 1000),
                                "loi": None})
        if not tot:
            return {"ok": False, "ket_qua_tung_khoa": ket_qua,
                    "loi": "Không tài khoản nào dùng được (xem chi tiết từng khoá)."}
        ds_token = cau_hinh.get("tai_khoan") or []
        luu = {"tai_khoan": [ds_token[i] for i in tot if i < len(ds_token)]}
        if self._co_so_url:
            luu["co_so_url"] = self._co_so_url
        return {"ok": True, "ket_qua_tung_khoa": ket_qua, "loi": None,
                "cau_hinh_luu": luu}

    def phan_loai_loi(self, ma: int, loi: dict, boi_canh: dict) -> str | None:
        """Phân loại bằng mã HTTP — không dò chữ trong thông điệp."""
        if ma in (401, 403):
            return "khoa_hong"
        if ma == 429:
            return "het_han_muc"
        if ma == 400:
            return "yeu_cau_sai"
        if 500 <= ma <= 599:
            return "may_chu_loi"
        return None  # để lõi dùng phân loại mặc định

    # -- chat ---------------------------------------------------------------

    def _thu_tu_tai_khoan(self) -> list[_TaiKhoan]:
        """Tài khoản khoẻ trước; tài khoản từng lỗi đứng sau nhưng KHÔNG BAO GIỜ
        bị chặn hẳn — hết lựa chọn khoẻ thì vẫn thử chúng (lựa chọn cuối)."""
        with self._khoa:
            ds = list(self._tai_khoan)
        return sorted(ds, key=lambda t: 0 if t.khoe else 1)

    def _danh_dau_loi(self, tk: _TaiKhoan, loai: str, chi_so: int) -> None:
        tk.khoe = False
        tk.loai_loi = loai
        log.warning("chatgpt-web: tài khoản #%d (%s) lỗi %s, chuyển tài khoản",
                    chi_so, tk.ten_che(), loai)
        if loai == "khoa_hong":
            # NV91-P2: lỗi phiên nhận ra bằng CẤU TRÚC (LoiXacThuc = 401/403, không
            # dò chữ) → kích hoạt tự khôi phục MỘT lần cho ĐÚNG tài khoản này
            # (single-flight trong app/tu_lam_moi; module vẫn chuyển tài khoản kế ngay).
            tu_lam_moi.bao_loi_phien(self, self._khoa_tu_token(tk.token))

    def _tai_khoan_cho_model(self, ten_than_thien: str) -> list[_TaiKhoan]:
        """Tài khoản khoẻ trước, CHỈ những tài khoản có model này (theo gói).

        Không có → danh sách rỗng; người gọi trả lỗi rõ, KHÔNG fallback âm thầm
        sang model khác.
        """
        with self._khoa:
            ds = list(self._tai_khoan)
        co = [tk for tk in ds if ten_than_thien in tk.model_duoc()]
        return sorted(co, key=lambda t: 0 if t.khoe else 1)

    def _model_mac_dinh_kha_dung(self) -> str | None:
        """Model mặc định cho yêu cầu rỗng/auto: 4o nếu tài khoản nào có,
        ngược lại model đầu của tài khoản khoẻ nhất; không có tài khoản → None."""
        ds = self._thu_tu_tai_khoan()
        if not ds:
            return None
        for tk in ds:
            if MODEL_MAC_DINH in tk.model_duoc():
                return MODEL_MAC_DINH
        for tk in ds:
            ds_model = tk.model_duoc()
            if ds_model:
                return ds_model[0]
        return None

    def co_tai_khoan_email(self, email: str) -> bool:
        """Module có token của tài khoản mang email đó không (so sánh casefold)."""
        em = str(email or "").casefold()
        if not em:
            return False
        with self._khoa:
            return any(str(tk.email or "").casefold() == em for tk in self._tai_khoan)

    async def chat(self, body: dict, stream: bool, *,
                   tai_khoan_email: str | None = None):
        body = dict(body or {})
        model_goc = str(body.get("model") or "")
        yeu_cau_trong = not model_goc.strip() or model_goc.strip().lower() == "auto"
        with self._khoa:
            ds_tk = list(self._tai_khoan)
        biet_them = set()
        for tk in ds_tk:
            if tk.model_that:
                for m in tk.model_that:
                    if isinstance(m, dict) and "slug" in m:
                        biet_them.add(ten_tu_slug(m["slug"]))
                        biet_them.add(m["slug"])
        try:
            ten_model = giai_quyet_model_day_du(model_goc, biet_them=biet_them)
        except ModelKhongCo:
            dang_co = [m["id"] for m in await self.models()]
            thong_diep = (f"model {nhac_lai(tach_tien_to(model_goc))} không có; "
                          f"chọn trong: {', '.join(dang_co) if dang_co else ', '.join(id_day_du(m) for m in MO_HINH_HO_TRO)}")
            return 400, {"Content-Type": "application/json"}, \
                json.dumps(than_loi(400, thong_diep), ensure_ascii=False).encode("utf-8")
        tat_ca = self._thu_tu_tai_khoan()
        if not tat_ca:
            return 401, {"Content-Type": "application/json"}, \
                json.dumps(than_loi(401, "chatgpt-web chưa có tài khoản nào: "
                                         "thêm token ở trường tai_khoan rồi cài lại."),
                           ensure_ascii=False).encode("utf-8")
        if yeu_cau_trong:
            mac_dinh = self._model_mac_dinh_kha_dung()
            if mac_dinh is not None:
                ten_model = mac_dinh
        ds = self._tai_khoan_cho_model(ten_model)
        if not ds:
            # Định tuyến theo gói: không tài khoản nào có model này → lỗi rõ,
            # KHÔNG chạy model khác thay thế.
            model_id = id_day_du(ten_model)
            dang_co = [m["id"] for m in await self.models()]
            thong_diep = (
                f"model {model_id} không khả dụng: không tài khoản chatgpt-web "
                f"nào đang có model này (cần gói {_goi_toi_thieu(ten_model)} trở lên). "
                f"Các model đang có: {', '.join(dang_co) or 'không có'}.")
            return 400, {"Content-Type": "application/json"}, \
                json.dumps(than_loi(400, thong_diep), ensure_ascii=False).encode("utf-8")

        if tai_khoan_email is not None:
            em_ghim = str(tai_khoan_email).casefold()
            ds = [tk for tk in ds if str(tk.email or "").casefold() == em_ghim]
            if not ds:
                return 503, {"Content-Type": "application/json"}, \
                    json.dumps(than_loi(503, "không còn tài khoản chatgpt-web cho email này dùng được"),
                               ensure_ascii=False).encode("utf-8")

        model_id = id_day_du(ten_model)
        tin_nhan = chuyen_thanh_tin_nhan(body)
        if not tin_nhan:
            return 400, {"Content-Type": "application/json"}, \
                json.dumps(than_loi(400, "thiếu messages (danh sách hội thoại rỗng)"),
                           ensure_ascii=False).encode("utf-8")

        slug_da_giai = slug_cua_model(ten_model)
        if stream:
            tieu_de = {"Content-Type": "text/event-stream", "Cache-Control": "no-cache",
                       "X-Accel-Buffering": "no"}
            return 200, tieu_de, self._luong_chat(ds, tin_nhan, model_id, ten_model, slug_da_giai=slug_da_giai)

        loi_cuoi: LoiChatGPTWeb | None = None
        for i, tk in enumerate(ds):
            try:
                if tk.client is None:
                    tk.client = self._tao_client(tk.token)
                van_ban = await tk.client.generate_content(tin_nhan, ten_model, slug_da_giai=slug_da_giai)
            except LoiChanBot as e:
                # Chặn lượt tự động: không phải lỗi khoá → không đánh dấu hỏng,
                # không thử tiếp các khoá khác (cùng bị chặn, chỉ tốn lượt).
                loi_cuoi = e
                break
            except LoiXacThuc as e:
                self._danh_dau_loi(tk, "khoa_hong", i)
                loi_cuoi = e
                continue
            except LoiHanMuc as e:
                self._danh_dau_loi(tk, "het_han_muc", i)
                loi_cuoi = e
                continue
            except LoiHetGio as e:
                self._danh_dau_loi(tk, "may_chu_loi", i)
                loi_cuoi = e
                continue
            except LoiMayChu as e:
                self._danh_dau_loi(tk, "may_chu_loi", i)
                loi_cuoi = e
                continue
            except Exception as e:  # phòng thủ: không để ngoại lệ lạ thành 500 vỡ lõi
                log.warning("chatgpt-web: lỗi không ngờ ở tài khoản #%d: %s", i, type(e).__name__)
                loi_cuoi = LoiMayChu(f"lỗi không ngờ: {type(e).__name__}")
                continue
            tk.khoe = True
            tk.loai_loi = None
            tk.lan_dung_cuoi = _gio_utc()
            self._luu_ban_ghi_tai_khoan()
            return 200, {"Content-Type": "application/json"}, phan_hoi_json(model_id, van_ban)

        # Hết tài khoản: mã theo lỗi cuối (không bao giờ lộ token hay đáp án thô).
        ma = loi_cuoi.ma if loi_cuoi else 502
        hd_tra = {"Content-Type": "application/json"}
        if isinstance(loi_cuoi, LoiChanBot):
            hd_tra["X-Web2api-Loi-Loai"] = "chan_bot"
        thong_diep = {
            401: "Mọi tài khoản chatgpt-web đều bị từ chối — token hết hạn hoặc không hợp lệ, dán lại.",
            403: "chatgpt.com chặn lượt chat tự động — không phải lỗi token. Dùng module openaicodex hoặc khoá API để chat ChatGPT.",
            429: "Mọi tài khoản chatgpt-web đều bị giới hạn lượt — thử lại sau.",
            504: "chatgpt.com không phản hồi kịp.",
        }.get(ma, "chatgpt.com lỗi phía máy chủ.")
        return ma, hd_tra, \
            json.dumps(than_loi(ma, thong_diep), ensure_ascii=False).encode("utf-8")

    async def _luong_chat(self, ds: list[_TaiKhoan], tin_nhan: list[dict],
                          model_id: str, ten_model: str, slug_da_giai: str | None = None):
        """SSE OpenAI; xoay tài khoản ngay trong luồng khi tài khoản đầu hỏng."""
        hoan_thanh_id = tao_hoan_thanh_id()
        tao_luc = int(time.time())
        yield chunk_vai_tro(model_id, hoan_thanh_id, tao_luc)
        loi_cuoi: LoiChatGPTWeb | None = None
        for i, tk in enumerate(ds):
            try:
                if tk.client is None:
                    tk.client = self._tao_client(tk.token)
                da_ra_du_lieu = False
                async for delta in tk.client.generate_content_stream(tin_nhan, ten_model, slug_da_giai=slug_da_giai):
                    da_ra_du_lieu = True
                    yield chunk_delta(model_id, hoan_thanh_id, tao_luc, delta)
            except LoiChanBot as e:
                loi_cuoi = e
                break
            except LoiXacThuc as e:
                self._danh_dau_loi(tk, "khoa_hong", i)
                loi_cuoi = e
                if da_ra_du_lieu:
                    break  # đã ra dữ liệu thì không trộn hai tài khoản vào một luồng
                continue
            except LoiChatGPTWeb as e:
                self._danh_dau_loi(tk, "het_han_muc" if isinstance(e, LoiHanMuc) else "may_chu_loi", i)
                loi_cuoi = e
                if da_ra_du_lieu:
                    break
                continue
            except Exception as e:
                log.warning("chatgpt-web: lỗi không ngờ khi stream ở tài khoản #%d: %s",
                            i, type(e).__name__)
                loi_cuoi = LoiMayChu(f"lỗi không ngờ: {type(e).__name__}")
                break
            tk.khoe = True
            tk.loai_loi = None
            tk.lan_dung_cuoi = _gio_utc()
            self._luu_ban_ghi_tai_khoan()
            yield chunk_ket_thuc(model_id, hoan_thanh_id, tao_luc)
            yield dong_done()
            return
        ma = loi_cuoi.ma if loi_cuoi else 502
        yield chunk_loi(f"{loai_theo_ma(ma)}: không còn tài khoản chatgpt-web dùng được "
                        f"(mã {ma}) — xem nhật ký máy chủ.")
        yield dong_done()

    # -- models / lam_moi_model / suc_khoe / dung ----------------------------

    async def lam_moi_model(self) -> None:
        """Lấy lại model từ nguồn thật GET /backend-api/models cho từng tài khoản."""
        with self._khoa:
            ds = list(self._tai_khoan)
        if not ds:
            return
        co_thanh_cong = False
        co_xac_thuc = False
        for i, tk in enumerate(ds):
            try:
                if tk.client is None:
                    tk.client = self._tao_client(tk.token)
                kq = await tk.client.lay_model()
                if kq:
                    tk.model_that = kq
                    co_thanh_cong = True
            except LoiXacThuc:
                co_xac_thuc = True
                self._danh_dau_loi(tk, "khoa_hong", i)
            except Exception as e:
                log.warning("chatgpt-web: không lấy được model cho %s: %s",
                            tk.ten_che(), type(e).__name__)
        if co_thanh_cong:
            self._luu_ban_ghi_tai_khoan()
        else:
            raise LoiLamMoiModel("xac_thuc" if co_xac_thuc else "loi_nguon")

    async def models(self):
        """HỢP model theo tài khoản: mỗi model có id ổn định «chatgpt-web/<tên>»,
        nhãn hiển thị «nhan» tách riêng, «goi» và «available_cho»."""
        with self._khoa:
            ds = list(self._tai_khoan)
        hop: dict[str, list[str]] = {}
        nhan_that: dict[str, str] = {}
        co_that: dict[str, list[str]] = {}

        for tk in ds:
            khoa = self._khoa_tu_token(tk.token)
            if tk.model_that:
                for m in tk.model_that:
                    if not isinstance(m, dict) or "slug" not in m:
                        continue
                    slug = m["slug"]
                    ten = ten_tu_slug(slug)
                    hop.setdefault(ten, [])
                    if khoa not in hop[ten]:
                        hop[ten].append(khoa)
                    if m.get("nhan") and ten not in nhan_that:
                        nhan_that[ten] = m["nhan"]
                    co_that.setdefault(ten, []).append(tk.goi)
            else:
                for ten in tk.model_duoc():
                    hop.setdefault(ten, [])
                    if khoa not in hop[ten]:
                        hop[ten].append(khoa)

        thu_tu_chuan = _model_theo_goi(None)  # thứ tự chuẩn của bảng
        cac_ten = []
        for ten in thu_tu_chuan:
            if ten in hop and ten not in cac_ten:
                cac_ten.append(ten)
        for ten in hop:
            if ten not in cac_ten:
                cac_ten.append(ten)

        GOI_BAC = {"free": 1, "plus": 2, "pro": 3}
        ra = []
        for ten in cac_ten:
            nhan = nhan_that.get(ten) or _nhan_model(ten) or ten
            if ten in co_that:
                ds_goi = [g for g in co_that[ten] if g in GOI_BAC]
                if ds_goi:
                    goi_nho_nhat = min(ds_goi, key=lambda g: GOI_BAC[g])
                else:
                    goi_nho_nhat = "khong_ro"
            else:
                goi_nho_nhat = _goi_toi_thieu(ten)

            ra.append({
                "id": id_day_du(ten),
                "object": "model",
                "created": 1760000000,
                "owned_by": "chatgpt-web",
                "nhan": nhan,
                "goi": goi_nho_nhat,
                "available_cho": hop[ten],
            })
        return ra

    async def suc_khoe(self):
        with self._khoa:
            ds = list(self._tai_khoan)
        muc = []
        for i, tk in enumerate(ds, start=1):
            bat_dau = time.monotonic()
            try:
                await self._init_tai_khoan(tk)
            except LoiXacThuc as e:
                self._danh_dau_loi(tk, "khoa_hong", i - 1)
                muc.append({"khoa": tk.ten_che(), "ok": False, "thu_tu": i,
                            "do_tre_ms": int((time.monotonic() - bat_dau) * 1000),
                            "so_model": 0, "loi": str(e)})
            except LoiChatGPTWeb as e:
                muc.append({"khoa": tk.ten_che(), "ok": False, "thu_tu": i,
                            "do_tre_ms": int((time.monotonic() - bat_dau) * 1000),
                            "so_model": 0, "loi": str(e)})
            except Exception as e:
                muc.append({"khoa": tk.ten_che(), "ok": False, "thu_tu": i,
                            "do_tre_ms": int((time.monotonic() - bat_dau) * 1000),
                            "so_model": 0, "loi": type(e).__name__})
            else:
                muc.append({"khoa": tk.ten_che(), "ok": True, "thu_tu": i,
                            "do_tre_ms": int((time.monotonic() - bat_dau) * 1000),
                            "so_model": len(tk.model_duoc()), "loi": None,
})
        ok = any(m["ok"] for m in muc)
        return {"ok": ok, "khoa": muc,
                "ghi_chu": None if ds else "chưa cấu hình tài khoản nào"}

    async def dung(self):
        with self._khoa:
            ds = list(self._tai_khoan)
            self._tai_khoan = []
        for tk in ds:
            if tk.client is not None:
                try:
                    await tk.client.close()
                except Exception as e:
                    # Ghi nhật ký thay vì nuốt lặng (test NV45a chốt danh sách
                    # nuốt lỗi: điểm mới chưa kiểm toán sẽ làm đỏ).
                    log.warning("chatgpt-web: lỗi khi đóng client ở bước dung: %s",
                                type(e).__name__)
