"""Module Grok Web — trò chuyện với Grok qua giao thức WebSocket của grok.com.

Xác thực bằng cookie của người dùng đã đăng nhập: DÁN cookie (trường cấu hình
``tai_khoan``, danh sách — mỗi phần tử là một tài khoản), đăng nhập bằng MẬT
KHẨU qua trình duyệt (đường phụ NV89), hoặc TÁI DÙNG hồ sơ Google đã đăng
nhập (``tai_dung_ho_so``, NV93 — đường chính: «Sign in with Google» trong hồ
sơ). Đăng nhập tự động qua trình duyệt theo hợp đồng NV67/NV88 (NV89): gặp
thử thách truy cập (Cloudflare/CAPTCHA) thì dừng ngay ở ``can_nguoi`` và
hướng dẫn mở noVNC, KHÔNG tự bấm hay cố vượt. Hỗ trợ nhiều tài khoản và tự
chuyển tài khoản khi:

- lỗi phiên (bắt tay 401/403, sự kiện ``error`` có mã thuộc nhóm phiên),
- hết lượt (``stream_error`` có kind thuộc nhóm hạn mức),
- phiên xong nhưng không trả chữ nào.

Cloudflare của grok.com → NHẬN BẰNG CẤU TRÚC (403/503 + ``cf-mitigated:
challenge``) → can_nguoi NGAY, KHÔNG tự tích/giải (NV90-A). KHÔNG đoán tên
cookie phiên: «đã đăng nhập» = phiên dùng được; chỗ chưa chắc ghi «CHƯA KIỂM».

Phân loại lỗi bằng mã trạng thái/cấu trúc sự kiện, không dò chữ trong thông điệp.
Chỉ chuyển tài khoản khi CHƯA có chữ nào được gửi — đã stream dở thì dừng tại
đó để khỏi hỏi Grok hai lần. Tài khoản vừa hết lượt được nghỉ một lúc; nhưng
không bao giờ chặn lựa chọn cuối: hết đường thì vẫn dùng tài khoản ít lỗi nhất.

Cookie không bao giờ vào log hay phản hồi — log chỉ ghi khoá mờ ``tk-…``.
"""

from __future__ import annotations

import asyncio
import hashlib
import inspect
import ipaddress
import json
import logging
import time
from dataclasses import dataclass
from typing import AsyncIterator
from urllib.parse import urlsplit

import httpx

from app import khoa_dang_nhap_serial as khoa_serial
from app import model_bo_sung
from app import tu_lam_moi
from app.chuyen_tiep import ds_khoa
from app.khoi_phuc_phien import (
    KetQuaKhoiPhuc,
    NguonLoi,
    TaiKhoanCanKhoiPhuc,
    ket_qua_dung_tham_do,
    la_captcha_chu,
)
from app.tai_khoan_hang_loat import BiMatTam, BiMatTotp, DongDaTach, KetQuaDangNhap
from app.lam_moi_model import LoiLamMoiModel
from app.tu_xa import kiem_url_lan

from .client import (
    GOC_HTTPS_MAC_DINH,
    WS_DUONG_MAC_DINH,
    GrokWebClient,
    KhachGrokWeb,
    LoiGrokWeb,
    LoiGrokWebRong,
    LoiHanMucGrokWeb,
    LoiMayChuGrokWeb,
    LoiPhienGrokWeb,
    LoiSaiKhuonGrokWeb,
    LoiThuThachCloudflare,
    LoiThuThachTruyCap,
    lay_uid_tu_phien,
)
from .converter import (
    CAC_CHE_DO,
    CheDoKhongCo,
    LoiGiuaLuu,
    gom_json_openai,
    hop_van_ban,
    luong_sse_openai,
    tach_che_do,
)

log = logging.getLogger("web2api.module.grok_web")


@dataclass(frozen=True)
class _LoiTruocSubmit(KetQuaDangNhap):
    nguon_loi: NguonLoi = "dich_vu_phu"

#: Tài khoản vừa hết lượt thì nghỉ chừng này trước khi được thử lại.
NGHI_SAU_HET_LUOT = 120.0


def _gio_utc() -> str:
    """Giờ hiện tại UTC dạng ISO-8601 gọn (cho lan_dung_cuoi)."""
    return time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())


def _tach_cookie(chuoi: str) -> dict[str, str]:
    """Tách chuỗi ``k1=v1; k2=v2`` thành dict; mục hỏng bị bỏ qua."""
    ra: dict[str, str] = {}
    for muc in chuoi.split(";"):
        muc = muc.strip()
        if not muc or "=" not in muc:
            continue
        k, v = muc.split("=", 1)
        k, v = k.strip(), v.strip()
        if k and v and k not in ra:
            ra[k] = v
    return ra


def _kiem_ws_url(ws_url: str) -> str | None:
    """Kiểm địa chỉ WebSocket ghi đè: scheme ws/wss, không userinfo,
    máy là grok.com hoặc loopback (cho test). Trả về lý do lỗi hoặc None."""
    try:
        phan = urlsplit(ws_url)
    except Exception:
        return "địa chỉ không phân tích được"
    if phan.scheme not in ("ws", "wss"):
        return "scheme phải là ws hoặc wss"
    if phan.username or phan.password:
        return "không được kèm thông tin đăng nhập trong địa chỉ"
    may = (phan.hostname or "").lower()
    if not may:
        return "thiếu tên máy"
    if may in ("grok.com", "www.grok.com"):
        return None
    try:
        ip = ipaddress.ip_address(may)
    except ValueError:
        return "chỉ chấp nhận grok.com hoặc địa chỉ loopback"
    if ip.is_loopback:
        return None
    return "chỉ chấp nhận grok.com hoặc địa chỉ loopback"


def _loi_openai(thong_diep: str, loai: str, ma: str) -> bytes:
    return json.dumps(
        {"error": {"message": thong_diep, "type": loai, "code": ma}},
        ensure_ascii=False,
    ).encode("utf-8")


def _hash_cookie(chuoi: str) -> str:
    """Dấu vân tay ổn định của một bộ cookie — khoá để nhớ liên kết danh tính
    qua các lần nạp mà không phải lưu cookie hai nơi."""
    return hashlib.sha256(str(chuoi or "").strip().encode("utf-8")).hexdigest()


_QUY_TAC_TIN_HIEU = [{'loai': 'cookie', 'mien': 'grok.com', 'ten': 'sso', 'tin_hieu': 'da_dang_nhap'}, {'loai': 'url_chua', 'gia_tri': 'accounts.x.ai', 'tin_hieu': 'chua_dang_nhap'}]

class Module:
    """Điểm vào của module theo hợp đồng CHUAN-MODULE."""

    #: NV300: cách đăng nhập module này hỗ trợ theo từng tài khoản.
    CACH_DANG_NHAP_HO_TRO = ("google", "email")

    def __init__(self, manifest: dict | None = None) -> None:
        manifest = manifest or {}
        self.manifest = manifest
        self._tien_to = str(manifest.get("tien_to") or "grok")
        self._tai_khoan: list[dict[str, str]] = []  # cookie từng tài khoản
        self._ws_co_so = ""
        self._goc_https = GOC_HTTPS_MAC_DINH
        self._nghi_den: dict[int, float] = {}  # chỉ số tài khoản → mốc hết nghỉ
        self.kho = None  # lõi gán sau khi tạo (kho riêng của module)
        self._hong: set[str] = set()  # khoá tài khoản tầng (c) đã đánh dấu hỏng
        # Bộ điều khiển trình duyệt cho đăng nhập bằng mật khẩu (NV89):
        # test gán; triển khai thật nối workspace vnc-xa (chưa có trong lượt này).
        self._tao_trinh_duyet = None
        # Trạng thái đăng nhập tự động RIÊNG của module này (thêm 2026-10-30,
        # theo mẫu module chatgpt-web/gemini-web ở fb8aa25, tự viết lại cho
        # grok-web, không import logic của module kia, không qua lõi):
        self._ham_tao_trinh_duyet_rieng = None
        self._khoa_tu_dong = None
        self._captcha_den_het = 0.0
        self._captcha_den_khoa = None
        self._captcha_hoan_giay = 1800.0
        self._lan_t2 = {}
        # Trình duyệt vừa dùng (test kiểm tra thứ tự bước).
        self._trinh_duyet_da_dung = None
        # Chế độ đăng nhập: "truc_tiep" (email+mật khẩu trên form đăng nhập của grok.com) hoặc
        # "google" (SSO Google, lưu phiên). Mặc định "truc_tiep".
        # NV300: chỉ còn làm MẶC ĐỊNH ĐỌC NGƯỢC cho tài khoản chưa có cách
        # riêng; quyết định thật theo từng tài khoản (xem cach_dang_nhap_cua).
        self._che_do_dang_nhap = "truc_tiep"
        # NV300: cách đăng nhập theo từng tài khoản (khoá/email → cách +
        # hồ sơ Google), lưu kho riêng; thể hiện mới nạp lại từ kho.
        self._cach_theo_khoa: dict[str, dict] = {}
        # Làm giàu NV93: khoa -> {email, ho_so, goi, trang_thai, lan_dung_cuoi}
        self._lam_giau: dict[str, dict] = {}

    # ── Nạp / cài đặt ──────────────────────────────────────────────────

    def _nap_tu(self, cau_hinh: dict) -> str | None:
        """Nạp cấu hình vào bộ nhớ; trả về thông điệp lỗi hoặc None nếu ổn.

        """
        ds = ds_khoa(cau_hinh.get("tai_khoan"))
        tai_khoan = []
        for chuoi in ds:
            jar = _tach_cookie(chuoi)
            if not jar.get("sso"):
                return "mỗi tài khoản phải có cookie «sso»"
            tai_khoan.append(jar)
        ws_url = str(cau_hinh.get("ws_url") or "").strip()
        ws_co_so = WS_DUONG_MAC_DINH
        goc_https = GOC_HTTPS_MAC_DINH
        if ws_url:
            loi = _kiem_ws_url(ws_url)
            if loi:
                return f"ws_url không hợp lệ: {loi}"
            phan = urlsplit(ws_url)
            ws_co_so = ws_url
            goc_https = f"{'https' if phan.scheme == 'wss' else 'http'}://{phan.hostname}"
            if phan.port:
                goc_https += f":{phan.port}"
        che_do = str(cau_hinh.get("che_do_dang_nhap") or "truc_tiep").strip().lower()
        if che_do not in ("truc_tiep", "google"):
            return ("che_do_dang_nhap phải là «truc_tiep» (email+mật khẩu trên "
                    f"grok.com) hoặc «google» (SSO Google), nhận {che_do!r}.")
        self._che_do_dang_nhap = che_do
        # NV93: bỏ tài khoản đã bị go_tai_khoan gỡ tường minh; khôi phục bản
        # ghi làm giàu từ kho riêng (khởi động lại không mất).
        self._tai_khoan = []
        go_bo = self._doc_go_bo()
        ban_ghi = self._doc_ban_ghi()
        self._lam_giau = {}
        for jar in tai_khoan:
            khoa = self._khoa_tu_jar(jar)
            if khoa in go_bo:
                continue  # đã bị go_tai_khoan gỡ tường minh — không dựng lại
            self._tai_khoan.append(jar)
            g = ban_ghi.get(khoa)
            if isinstance(g, dict):
                self._lam_giau[khoa] = g
        self._ws_co_so = ws_co_so
        self._goc_https = goc_https
        self._nghi_den = {}
        log.info("grok-web: đã nạp %d tài khoản", len(self._tai_khoan))
        return None

    async def nap(self, cau_hinh: dict) -> None:
        loi = self._nap_tu(cau_hinh or {})
        if loi:
            raise ValueError(loi)

    async def cai(self, cau_hinh: dict) -> dict:
        """Kiểm tra cấu hình cài đặt.

        Chỉ kiểm định dạng cookie (bắt buộc có ``sso``). Khi có ``ws_url`` ghi đè
        (kiểm thử/trỏ proxy) thì thử mở WebSocket rồi đóng ngay để chắc địa chỉ
        nghe được — không tạo phiên, không tốn lượt.
        """
        loi = self._nap_tu(cau_hinh or {})
        if loi:
            return {"ok": False, "loi": loi}
        if not self._tai_khoan:
            return {
                "ok": False,
                "loi": "Chưa có tài khoản nào: nhập cookie của ít nhất một tài khoản grok.com đã đăng nhập.",
            }
        if str((cau_hinh or {}).get("ws_url") or "").strip():
            # URL do người dùng ghi đè (kiểm thử/trỏ proxy): bắt buộc qua
            # app/tu_xa.py như mọi URL cấu hình được — chặn SSRF (loopback,
            # link-local, IPv4 nhúng trong 6to4/Teredo). goc_https cùng máy/cổng
            # với ws_url nên kiểm nó là đủ (kiem_url_lan chỉ nhận http/https).
            try:
                self._goc_https = await kiem_url_lan(self._goc_https)
            except ValueError as e:
                return {"ok": False, "loi": f"ws_url không hợp lệ: {e}"}
            try:
                khach = KhachGrokWeb(self._ws_co_so, self._tai_khoan[0], uid="kiem_tra")
                ws = await khach._mo_ws()
                await ws.close()
            except LoiPhienGrokWeb:
                # Bắt tay tới nơi nhưng máy chủ từ chối — địa chỉ vẫn nghe được.
                pass
            except Exception as e:
                return {
                    "ok": False,
                    "loi": f"Không mở được WebSocket tới {self._ws_co_so}: {e}",
                }
        return {
            "ok": True,
            "ghi_chu": f"Đã nhận {len(self._tai_khoan)} tài khoản Grok.",
            # Lõi chỉ lưu/nạp lại những gì cai() trả trong «cau_hinh_luu»
            # (app/so_module.py::_cai); thiếu là lõi lưu {} và bản phục vụ
            # nạp cấu hình trống → suc_khoe tự nhận «chưa cấu hình» (NV189).
            "cau_hinh_luu": {
                "tai_khoan": ds_khoa((cau_hinh or {}).get("tai_khoan")),
                "ws_url": str((cau_hinh or {}).get("ws_url") or "").strip(),
                "che_do_dang_nhap": str(
                    (cau_hinh or {}).get("che_do_dang_nhap") or "truc_tiep"
                ).strip().lower(),
            },
        }

    # ── Cách đăng nhập theo từng tài khoản (NV300) ──────────────────────

    def _doc_cach(self) -> dict:
        """Đọc bảng cách theo tài khoản từ kho riêng (hỏng → {})."""
        if self.kho is None:
            return {}
        try:
            ds = self.kho.doc("cach_dang_nhap") or {}
        except Exception:
            return {}
        return ds if isinstance(ds, dict) else {}

    def _luu_cach(self, ds: dict) -> None:
        if self.kho is None:
            return
        try:
            self.kho.luu("cach_dang_nhap", ds)
        except Exception as _loi:
            log.warning("%s: %s bỏ qua lỗi kiểu %s", self._tien_to, "_luu_cach", type(_loi).__name__)

    def dat_cach_dang_nhap(self, khoa, cach, ho_so_google=None,
                           email="") -> bool:
        """Đặt cách đăng nhập cho một tài khoản (NV300).

        Ghi theo cả khoá và email (khoá nào có thì ghi khoá đó); hồ sơ
        Google chỉ ghi đè khi truyền tường minh (không xoá lựa chọn cũ
        khi lần gọi chỉ đổi cách). Sai giá trị cách → False.
        """
        cach = str(cach or "").strip().lower()
        if cach not in ("google", "email"):
            return False
        khoa_chia = {str(khoa or "").strip(),
                     str(email or "").strip().lower()} - {""}
        if not khoa_chia:
            return False
        ds = self._doc_cach()
        for khoa_cu in khoa_chia:
            muc = dict(self._cach_theo_khoa.get(khoa_cu) or {})
            muc["cach"] = cach
            if ho_so_google is not None:
                muc["ho_so_google"] = str(ho_so_google or "").strip()
            self._cach_theo_khoa[khoa_cu] = muc
            ds[khoa_cu] = dict(muc)
        self._luu_cach(ds)
        return True

    def cach_dang_nhap_cua(self, khoa="", email="", goi_y=None) -> str:
        """Cách đăng nhập HIỆU LỰC của một tài khoản (NV300).

        Ưu tiên: gợi ý tường minh của lần gọi → đã đặt theo tài khoản →
        cài đặt chung cũ đọc ngược (truc_tiep → email, google → google).
        Không bao giờ đoán từ tên tài khoản.
        """
        if isinstance(goi_y, str) and goi_y.strip().lower() in ("google",
                                                               "email"):
            return goi_y.strip().lower()
        for khoa_cu, muc in self._doc_cach().items():
            if khoa_cu not in self._cach_theo_khoa and isinstance(muc, dict):
                self._cach_theo_khoa[khoa_cu] = muc
        for khoa_cu in (str(khoa or "").strip(),
                        str(email or "").strip().lower()):
            if not khoa_cu:
                continue
            muc = self._cach_theo_khoa.get(khoa_cu)
            if isinstance(muc, dict):
                cach = str(muc.get("cach") or "").strip().lower()
                if cach in ("google", "email"):
                    return cach
        return "google" if self._che_do_dang_nhap == "google" else "email"

    def ho_so_google_cua(self, khoa="", email="") -> str:
        """Id hồ sơ Google đã chọn của một tài khoản (NV300); chưa có → ""."""
        for khoa_cu in (str(khoa or "").strip(),
                        str(email or "").strip().lower()):
            if not khoa_cu:
                continue
            muc = self._cach_theo_khoa.get(khoa_cu)
            if isinstance(muc, dict):
                return str(muc.get("ho_so_google") or "")
        return ""

    # ── Tái dùng hồ sơ Google (NV93 — đường chính) ─────────────────────────

    _URL_TAI_DUNG = "https://grok.com/"
    _BO_CHON_GOOGLE = ('button[aria-label*="Sign in with Google" i], '
                       'button[aria-label*="Google" i]')
    _TIN_HIEU_CAN_NGUOI = {"captcha", "2fa", "xac_minh", "xac_minh_thiet_bi",
                           "cloudflare", "thu_thach_truy_cap"}
    _TIN_HIEU_CAPTCHA = khoa_serial.TIN_HIEU_CAPTCHA | {"cloudflare"}

    def tin_hieu_thu_thach(self) -> set[str]:
        """Tín hiệu thử thách cần dừng can_nguoi trước tầng (b) (trừ 2fa do TOTP quyết định)."""
        return set(self._TIN_HIEU_CAN_NGUOI | self._TIN_HIEU_CAN_NGUOI_BO_SUNG) - {"2fa"}

    def _tao_client(self, jar) -> GrokWebClient:
        """Mối nối để test chích máy chủ giả (probe thử thách Cloudflare)."""
        return GrokWebClient(jar, base_url=self._goc_https or GOC_HTTPS_MAC_DINH)

    @staticmethod
    def _loc_cookie(cookie: dict) -> dict[str, str]:
        """Lọc cookie đọc từ grok.com: BỎ tên bắt đầu «cf_» TRỪ «cf_clearance».

        Giữ ``cf_clearance`` (cần cho phiên sau khi người qua thử thách),
        ``__cf_bm`` (không bắt đầu bằng «cf_» nên được giữ), ``sso`` và mọi
        cookie khác. KHÔNG đoán tên cookie phiên — giữ tất cả còn lại.
        """
        jar: dict[str, str] = {}
        for k, v in (cookie or {}).items():
            k, v = str(k), str(v)
            if not k or not v:
                continue
            if k.startswith("cf_") and k != "cf_clearance":
                continue  # cookie thử thách (vd cf_chl_*) — không lưu
            jar[k] = v
        return jar

    async def _co_thu_thach(self, jar=None) -> bool | None:
        """Probe HTTP có gặp thử thách Cloudflare không (nhận bằng cấu trúc).

        Hết giờ → None; các lỗi khác chỉ để tín hiệu trình duyệt quyết định.
        """
        try:
            await self._tao_client(jar or {}).kiem_tra_thu_thach()
        except LoiThuThachCloudflare:
            return True
        except Exception as e:
            if isinstance(e, (TimeoutError, httpx.TimeoutException)) or isinstance(
                    e.__cause__, httpx.TimeoutException):
                return None
            # Probe chỉ phát hiện sớm: lỗi probe → coi như không thấy thử thách,
            # tín hiệu trình duyệt ở dưới vẫn bắt và trả can_nguoi (an toàn).
            log.warning("grok-web: probe thử thách lỗi: %s", type(e).__name__)
            return False
        return False

    async def tai_dung_ho_so(self, ho_so, trinh_duyet,
                             chu_giu="") -> KetQuaDangNhap:
        """«Sign in with Google» TRONG hồ sơ đã đăng nhập Google (NV93).

        NV309-c: điểm chặn duy nhất của đường Google trong module — lượt chạy
        trong khóa serial toàn cục của lõi (1 lượt tại một thời điểm, giãn
        cách 25 giây) + kiểm giữ captcha toàn cục. Chủ hold: `chu_giu` (email,
        nếu điểm gọi truyền) nếu không thì id hồ sơ; cả hai rỗng → chỉ serial,
        không đặt hold. Bị giữ → trả `cho_captcha_toan_cuc` mà không lái
        trình duyệt.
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
        """«Sign in with Google» TRONG hồ sơ đã đăng nhập Google (NV93).

        Hợp đồng NV92-P3: module tự làm bước Google SSO của nó trong hồ sơ,
        đọc TẤT CẢ cookie grok.com (lọc bỏ cookie thử thách ``cf_*``), thêm tài
        khoản vào kho của CHÍNH mình, trả ``KetQuaDangNhap`` với ``cookie`` là
        chuỗi cookie đã lọc (route tái dùng lưu qua đường cai() có sẵn). Không
        nhập lại email/mật khẩu/2FA — KHÔNG BAO GIỜ ``dien()``.

        Cloudflare → NHẬN BẰNG CẤU TRÚC (403/503 + ``cf-mitigated: challenge``,
        qua probe HTTP sớm, NV90-A) → can_nguoi NGAY, KHÔNG tự tích/giải.
        KHÔNG đoán tên cookie phiên: «đã đăng nhập» = có cookie + không bị
        chặn; kiểm phiên thật đầy đủ là CHƯA KIỂM (endpoint thật chưa xác định).

        HỌC TỪ c2a (chỉ đọc lấy hiểu, tự viết lại): TriTue2011/chatgpt2api,
        ``captcha-solver/src/grok_web_login.py`` — các bước: mở grok.com → bấm
        «Sign in with Google» → SSO trong hồ sơ → về grok.com đã đăng nhập.
        """
        hs_id = ho_so.get("id") if isinstance(ho_so, dict) else str(ho_so or "")
        hs_id = str(hs_id or "").strip() or None
        if trinh_duyet is None:
            return KetQuaDangNhap(False, ma_loi="can_nguoi")
        try:
            await trinh_duyet.mo_trang(self._URL_TAI_DUNG)
            tin_hieu = set(await trinh_duyet.tin_hieu(self.quy_tac_tin_hieu()) or set())
        except Exception:
            return _LoiTruocSubmit(False, ma_loi="loi_module")
        if tin_hieu & self._TIN_HIEU_CAN_NGUOI:
            # CAPTCHA/Cloudflare/2FA/xác minh: dừng, KHÔNG cố vượt.
            # NV309-c: chỉ tín hiệu captcha/thử thách theo IP mới đặt hold
            # toàn cục (2FA/xác minh là theo tài khoản, không giữ chung).
            if tin_hieu & self._TIN_HIEU_CAPTCHA:
                khoa_serial.dat_giu_captcha(chu_giu)
            return KetQuaDangNhap(False, ma_loi="can_nguoi")
        # Probe HTTP sớm: phát hiện thử thách bằng cấu trúc NGAY, không chờ
        # hết vòng (c2a đo 20/09: grok.com không tự qua được).
        thu_thach = await self._co_thu_thach()
        if thu_thach is None:
            return _LoiTruocSubmit(False, ma_loi="loi_mang", nguon_loi="mang")
        if thu_thach:
            # NV309-c: thử thách truy cập → giữ captcha toàn cục.
            khoa_serial.dat_giu_captcha(chu_giu)
            return KetQuaDangNhap(False, ma_loi="can_nguoi")
        da_co_phien = "da_dang_nhap" in tin_hieu
        try:
            if not da_co_phien:
                # Bước «bấm Google»: SSO trong hồ sơ, không nhập lại gì.
                await trinh_duyet.bam(self._BO_CHON_GOOGLE)
                da_vao = False
                for _ in range(20):
                    tin_hieu = set(await trinh_duyet.tin_hieu(self.quy_tac_tin_hieu()) or set())
                    if tin_hieu & self._TIN_HIEU_CAN_NGUOI:
                        # NV309-c: như điểm kiểm đầu (chỉ captcha mới giữ chung).
                        if tin_hieu & self._TIN_HIEU_CAPTCHA:
                            khoa_serial.dat_giu_captcha(chu_giu)
                        return KetQuaDangNhap(False, ma_loi="can_nguoi")
                    if "da_dang_nhap" in tin_hieu:
                        da_vao = True
                        break
                    await asyncio.sleep(1)
                if not da_vao:
                    return KetQuaDangNhap(False, ma_loi="khong_lay_duoc_phien")
            try:
                cookie = await trinh_duyet.doc_cookie("grok.com")
            except Exception:
                if da_co_phien:
                    return _LoiTruocSubmit(False, ma_loi="khong_lay_duoc_phien")
                cookie = {}
        except Exception:
            return KetQuaDangNhap(False, ma_loi="loi_module")
        jar = self._loc_cookie(cookie if isinstance(cookie, dict) else {})
        if not jar:
            return KetQuaDangNhap(False, ma_loi="khong_lay_duoc_phien")
        thu_thach = await self._co_thu_thach(jar)
        if thu_thach is None:
            return _LoiTruocSubmit(False, ma_loi="loi_mang", nguon_loi="mang")
        if thu_thach:
            # NV309-c: thử thách ở cookie cuối → giữ captcha toàn cục.
            khoa_serial.dat_giu_captcha(chu_giu)
            return KetQuaDangNhap(False, ma_loi="can_nguoi")
        chuoi = self._chuoi_tu_jar(jar)
        email = str(ho_so.get("email") or "") if isinstance(ho_so, dict) else ""
        khoa = self._them_tai_khoan_tu_ho_so(jar, hs_id, email)
        # Log chỉ khoá mờ — KHÔNG BAO GIỜ log cookie.
        log.info("grok-web: tái dùng hồ sơ %s → tài khoản %s", hs_id, khoa)
        # NV309-c: chủ hold đăng nhập xong → gỡ hold toàn cục.
        khoa_serial.bo_giu_neu_chu(chu_giu)
        return KetQuaDangNhap(True, cookie=chuoi)

    def _them_tai_khoan_tu_ho_so(self, jar: dict[str, str],
                                 hs_id: str | None, email: str) -> str:
        """Thêm/cập nhật tài khoản từ phiên tái dùng (chống trùng theo khoá)."""
        khoa = self._khoa_tu_jar(jar)
        idx = next((i for i, j in enumerate(self._tai_khoan)
                    if self._khoa_tu_jar(j) == khoa), None)
        if idx is None:
            self._tai_khoan.append(dict(jar))
        else:
            self._tai_khoan[idx] = dict(jar)
        self._lam_giau[khoa] = {
            "email": email,
            "ho_so": hs_id,
            "goi": "khong_ro",  # CHƯA KIỂM: chưa xác định cách suy gói grok
            "trang_thai": "hoat_dong",
            "lan_dung_cuoi": _gio_utc(),
        }
        self._xoa_khoi_go_bo(khoa)
        self._luu_ban_ghi_tai_khoan()
        return khoa

    # ── Liệt kê / gỡ tài khoản (NV93) ──────────────────────────────────────

    def liet_ke_tai_khoan(self) -> list[dict]:
        """Danh sách tài khoản KHÔNG bí mật: khoa/email/ho_so/goi/trạng thái."""
        ds = []
        for jar in self._tai_khoan:
            khoa = self._khoa_tu_jar(jar)
            g = self._lam_giau.get(khoa) or {}
            ds.append({
                "khoa": khoa,
                "email": g.get("email", ""),
                "ho_so": g.get("ho_so"),
                "goi": g.get("goi", "khong_ro"),
                "trang_thai": g.get("trang_thai", "hoat_dong"),
                "lan_dung_cuoi": g.get("lan_dung_cuoi"),
            })
        return ds

    def go_tai_khoan(self, khoa: str) -> bool:
        """Gỡ đúng MỘT tài khoản của module này; ghi sổ gỡ bỏ vào kho riêng để
        khởi động lại không dựng lại. Không động module khác, không động hồ sơ."""
        khoa = str(khoa or "")
        idx = next((i for i, j in enumerate(self._tai_khoan)
                    if self._khoa_tu_jar(j) == khoa), None)
        if idx is None:
            return False
        del self._tai_khoan[idx]
        self._lam_giau.pop(khoa, None)
        tap = self._doc_go_bo()
        tap.add(khoa)
        self._luu_go_bo(tap)
        self._luu_ban_ghi_tai_khoan()
        log.info("grok-web: đã gỡ tài khoản %s", khoa)
        return True

    # ── Kho riêng: bản ghi làm giàu + sổ gỡ bỏ (NV93) ──────────────────────

    def _doc_ban_ghi(self) -> dict:
        """{khoa: bản ghi} từ kho riêng; kho chưa gán/hỏng → {} (không vỡ)."""
        if self.kho is None:
            return {}
        try:
            du_lieu = self.kho.doc("tai_khoan") or {}
        except Exception as e:
            log.warning("grok-web: không đọc được bản ghi tài khoản: %s",
                        type(e).__name__)
            return {}
        ban_ghi = du_lieu.get("ban_ghi") if isinstance(du_lieu, dict) else None
        return ban_ghi if isinstance(ban_ghi, dict) else {}

    def _luu_ban_ghi_tai_khoan(self) -> None:
        """Lưu bản ghi làm giàu (không bí mật thô). Không vỡ."""
        if self.kho is None:
            return
        try:
            ban_ghi = {}
            for jar in self._tai_khoan:
                khoa = self._khoa_tu_jar(jar)
                g = self._lam_giau.get(khoa) or {}
                ban_ghi[khoa] = {
                    "khoa": khoa,
                    "email": g.get("email", ""),
                    "ho_so": g.get("ho_so"),
                    "goi": g.get("goi", "khong_ro"),
                    "trang_thai": g.get("trang_thai", "hoat_dong"),
                    "lan_dung_cuoi": g.get("lan_dung_cuoi"),
                }
            self.kho.luu("tai_khoan", {"ban_ghi": ban_ghi})
        except Exception as e:
            log.warning("grok-web: không lưu được bản ghi tài khoản: %s",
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
            log.warning("grok-web: không lưu được sổ gỡ bỏ: %s",
                        type(e).__name__)

    def _xoa_khoi_go_bo(self, khoa: str) -> None:
        tap = self._doc_go_bo()
        if khoa in tap:
            tap.discard(khoa)
            self._luu_go_bo(tap)

    # ── Đăng nhập + khôi phục theo hợp đồng NV67/NV88 (NV89) ──────────

    # NV300: đường TRỰC TIẾP = form email + mật khẩu của CHÍNH grok.com (màn
    # «Đăng nhập»: bốn nút nhà cung cấp, dòng «hoặc», ô email, nút «Tiếp tục», rồi
    # bước mật khẩu). Trước đây mở x.com/login (tài khoản X) — sai với tài khoản
    # hotmail/outlook. CHƯA KIỂM trên grok.com thật (cần NV293, dừng ở CAPTCHA/
    # Cloudflare, không vượt). Bộ điều khiển chọn phần tử theo tên logic
    # («email», «tiep_tuc», «mat_khau», «dang_nhap») theo CẤU TRÚC — module
    # không bao giờ gọi tên nút nhà cung cấp (Google/X/Apple/Github).
    _URL_DANG_NHAP = "https://grok.com/sign-in"

    # -- khoá tài khoản mờ -------------------------------------------------

    @staticmethod
    def _chuoi_tu_jar(jar: dict[str, str]) -> str:
        """Dạng chuẩn của jar để băm khoá (sắp xếp theo tên cho ổn định)."""
        return "; ".join(f"{k}={v}" for k, v in sorted(jar.items()))

    @staticmethod
    def _khoa_tu_jar(jar: dict[str, str]) -> str:
        """Khoá mờ ổn định của một cookie-jar: «tk-» + 12 hex SHA-256.

        Hợp đồng NV93: khoá mọi module web đều dạng ``tk-<băm>``.
        """
        return "tk-" + hashlib.sha256(
            Module._chuoi_tu_jar(jar).encode("utf-8")).hexdigest()[:12]

    def _tim_jar(self, khoa: str) -> tuple[int, dict[str, str]] | None:
        """(chỉ số, jar) của tài khoản khớp khoá; None nếu không có."""
        khoa = str(khoa or "")
        for i, jar in enumerate(self._tai_khoan):
            if self._khoa_tu_jar(jar) == khoa:
                return i, jar
        return None

    def _them_jar(self, jar: dict[str, str]) -> None:
        """Thêm jar vào danh sách (lũy đẳng)."""
        if jar not in self._tai_khoan:
            self._tai_khoan.append(dict(jar))

    # -- mật khẩu đã lưu ----------------------------------------------------

    def mat_khau_da_luu(self, khoa: str) -> BiMatTam | None:
        """Mật khẩu đã lưu cho một khoá/email (kho riêng mã hoá của module).

        Kho đọc hỏng → None (fail-closed: coi như chưa lưu, lõi báo cần người)."""
        if self.kho is None:
            return None
        try:
            ds = self.kho.doc("mat_khau") or {}
        except Exception:
            return None
        mk = ds.get(str(khoa or "").strip().lower()) if isinstance(ds, dict) else None
        return BiMatTam(mk) if isinstance(mk, str) and mk else None

    def _luu_mat_khau(self, khoa: str, email: str, mat_khau: BiMatTam) -> None:
        """Lưu mật khẩu theo cả khoá-jar và email (dang_nhap_lai chỉ có email).

        Lưu hỏng → chỉ ghi nhật ký: lần dang_nhap_lai sau sẽ fail-closed với
        «khong_co_mat_khau_luu», không bao giờ thành công âm thầm."""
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
            log.warning("grok-web: không lưu được mật khẩu: %s", type(e).__name__)

    def co_tai_khoan(self, khoa: str) -> bool:
        """Module có biết khoá/email này không?"""
        khoa = str(khoa or "").strip().lower()
        if self._tim_jar(khoa) is not None:
            return True
        return self.mat_khau_da_luu(khoa) is not None

    def quy_tac_tin_hieu(self) -> list:
        """Quy tắc tín hiệu bằng CẤU TRÚC (NV94-b): module KHAI, mã tín hiệu MỞ.

        Dịch vụ thực thi: cookie đặc trưng có/không, URL đích — không dò chữ.
        Chỉ NHẬN RA thử thách → can_nguoi (không tự vượt).
        """
        return [dict(q) for q in _QUY_TAC_TIN_HIEU]
    def ho_so_trinh_duyet(self, khoa: str) -> str:
        """ID workspace cho noVNC: đúng khuôn chữ/số/gạch ngang/gạch dưới."""
        bam = hashlib.sha256(str(khoa).encode("utf-8")).hexdigest()[:16]
        return f"grok-web-{bam}"



    # -- đăng nhập theo hợp đồng NV67 --------------------------------------

    # -- đăng nhập theo hợp đồng NV67 --------------------------------------

    #: Trang SSO của Google (chế độ "google"). CHƯA KIỂM với X/Google thật —
    #: luồng thật bấm nút «đăng nhập bằng Google» trên x.com rồi chuyển tới đây.
    _URL_SSO_GOOGLE = "https://accounts.google.com/"

    #: Tín hiệu «cần người» ngoài captcha/2fa/xac_minh mà một bộ điều khiển
    #: thật có thể báo: Cloudflare/thử thách truy cập, selfie, điện thoại,
    #: khóa tài khoản, tap. Gặp bất kỳ tín hiệu nào trong này cũng dừng ngay
    #: ở can_nguoi, không cố vượt/giải, không điền form.
    _TIN_HIEU_CAN_NGUOI_BO_SUNG = {
        "cloudflare", "thu_thach_truy_cap",
        "selfie", "dien_thoai", "khoa_tai_khoan", "tap",
        "need_tap", "need_code", "xac_minh_thiet_bi",
    }

    async def _dang_nhap_bang_trinh_duyet(self, email: str, mat_khau: BiMatTam,
                                          trinh_duyet, totp=None,
                                          ma_loi_rieng: bool = False,
                                          cach_dang_nhap=None, *,
                                          khoa_cu=None
                                          ) -> KetQuaDangNhap:
        """BƯỚC ĐĂNG NHẬP DUY NHẤT NẰM TRONG MODULE: lõi chỉ đưa bộ điều khiển.

        Hai đường theo CÁCH CỦA TỪNG TÀI KHOẢN (NV300): ``email`` — email +
        mật khẩu trên form grok.com/sign-in; ``google`` — SSO Google, tái dùng
        hồ sơ đã đăng nhập. Gặp CAPTCHA / Cloudflare / thử thách truy cập →
        dừng ngay ở ``can_nguoi``, không cố vượt/giải. Gặp 2FA mà có TOTP đã
        lưu thì tự điền mã.
        """
        if trinh_duyet is None:
            return _LoiTruocSubmit(
                False,
                ma_loi=("trinh_duyet_none" if ma_loi_rieng else "can_nguoi"))
        cach = cach_dang_nhap
        if cach not in ("google", "email"):
            cach = "google" if self._che_do_dang_nhap == "google" else "email"
        if cach == "google":
            return await self._dang_nhap_che_do_google(email, mat_khau,
                                                       trinh_duyet)
        return await self._dang_nhap_che_do_truc_tiep(
            email, mat_khau, trinh_duyet, totp=totp,
            ma_loi_rieng=ma_loi_rieng, khoa_cu=khoa_cu)

    def _co_tin_hieu_can_nguoi_khac_2fa(self, tin_hieu) -> bool:
        """Captcha / Cloudflare / thử thách / xác minh / selfie / điện thoại / khóa / tap → cần người."""
        try:
            tap = set(tin_hieu or [])
        except Exception as _loi:
            log.warning("%s: %s bỏ qua lỗi kiểu %s", self._tien_to, "_co_tin_hieu_can_nguoi_khac_2fa", type(_loi).__name__)
            return False
        if la_captcha_chu(tap):
            return True
        if tap & self._TIN_HIEU_CAN_NGUOI_BO_SUNG:
            return True
        return any(str(s).startswith("xac_minh") for s in tap)

    async def _kiem_captcha_som(
            self, trinh_duyet, ma_loi_rieng: bool = False, *,
            co_totp: bool = False
            ) -> KetQuaDangNhap | None:
        """Đọc tín hiệu trang HIỆN TẠI; captcha/Cloudflare/thử thách → dừng NGAY."""
        try:
            tin_hieu = await trinh_duyet.tin_hieu(self.quy_tac_tin_hieu())
        except Exception:
            return _LoiTruocSubmit(False, ma_loi="loi_module")
        if self._co_tin_hieu_can_nguoi_khac_2fa(tin_hieu):
            return KetQuaDangNhap(
                False,
                ma_loi=("thu_thach_truoc_khi_dien" if ma_loi_rieng
                        else "can_nguoi"))
        if "2fa" in tin_hieu and not co_totp:
            return KetQuaDangNhap(False, ma_loi="can_nguoi")
        return None

    async def _dang_nhap_che_do_truc_tiep(self, email: str, mat_khau: BiMatTam,
                                          trinh_duyet, totp=None,
                                          ma_loi_rieng: bool = False, *,
                                          khoa_cu=None
                                          ) -> KetQuaDangNhap:
        """Đăng nhập trực tiếp bằng email/mật khẩu trên form của grok.com.

        Gặp 2FA có TOTP đã lưu thì tự điền mã; không có TOTP hoặc gặp
        CAPTCHA/Cloudflare/thử thách truy cập thì dừng ở can_nguoi.
        """
        try:
            await trinh_duyet.mo_trang(self._URL_DANG_NHAP)
        except TimeoutError:
            return _LoiTruocSubmit(
                False, ma_loi=("het_gio" if ma_loi_rieng else "loi_module"))
        except Exception:
            return _LoiTruocSubmit(False, ma_loi="loi_module")
        kiem_som = await self._kiem_captcha_som(
            trinh_duyet, ma_loi_rieng=ma_loi_rieng, co_totp=(totp is not None))
        if kiem_som is not None:
            return kiem_som
        try:
            tin_hieu = await trinh_duyet.tin_hieu(self.quy_tac_tin_hieu())
        except Exception:
            return _LoiTruocSubmit(False, ma_loi="loi_module")
        if self._co_tin_hieu_can_nguoi_khac_2fa(tin_hieu):
            if ma_loi_rieng:
                return KetQuaDangNhap(
                    False, ma_loi="thu_thach_truoc_khi_dien")
            return KetQuaDangNhap(False, ma_loi="can_nguoi")
        if "2fa" in tin_hieu:
            if totp is None:
                return KetQuaDangNhap(False, ma_loi="can_nguoi")
            loi_2fa = await self._xu_ly_2fa(trinh_duyet, totp)
            if loi_2fa:
                return KetQuaDangNhap(False, ma_loi=loi_2fa)
        else:
            mat_khau_tho = mat_khau.lay()
            try:
                # Hai bước như màn thật: email → «Tiếp tục» → mật khẩu → đăng nhập.
                await trinh_duyet.dien("email", email)
                await trinh_duyet.bam("tiep_tuc")
                await trinh_duyet.dien("mat_khau", mat_khau_tho)
            except TimeoutError:
                return _LoiTruocSubmit(
                    False, ma_loi=("het_gio" if ma_loi_rieng else "loi_module"))
            except Exception:
                return _LoiTruocSubmit(False, ma_loi="loi_module")
            else:
                try:
                    await trinh_duyet.bam("dang_nhap")
                except TimeoutError:
                    return KetQuaDangNhap(
                        False, ma_loi=("het_gio" if ma_loi_rieng else "loi_module"))
                except Exception:
                    return KetQuaDangNhap(False, ma_loi="loi_module")
            finally:
                mat_khau_tho = None  # noqa: F841
            try:
                tin_hieu_sau = await trinh_duyet.tin_hieu(
                    self.quy_tac_tin_hieu())
            except Exception:
                tin_hieu_sau = set()
            if self._co_tin_hieu_can_nguoi_khac_2fa(tin_hieu_sau):
                return KetQuaDangNhap(False, ma_loi="can_nguoi")
            if "2fa" in tin_hieu_sau:
                if totp is None:
                    return KetQuaDangNhap(False, ma_loi="can_nguoi")
                loi_2fa = await self._xu_ly_2fa(trinh_duyet, totp)
                if loi_2fa:
                    return KetQuaDangNhap(False, ma_loi=loi_2fa)
        return await self._doc_va_kiem_phien(
            trinh_duyet, email, mat_khau, khoa_cu=khoa_cu)

    async def _dang_nhap_che_do_google(self, email: str, mat_khau: BiMatTam,
                                       trinh_duyet) -> KetQuaDangNhap:
        """Chế độ "google": dùng `tai_dung_ho_so` (hồ sơ Google đã đăng nhập).

        NV94-P3: KHÔNG tự đăng nhập Google riêng, KHÔNG lưu cookie
        accounts.google.com vào kho module (bí mật giá trị cao mà không bao giờ
        nạp lại). Mật khẩu (nếu có) bị xoá sau khi dùng.
        """
        try:
            tham_so = {}
            try:
                if "chu_giu" in inspect.signature(
                        self.tai_dung_ho_so).parameters:
                    tham_so["chu_giu"] = khoa_serial.dinh_danh_chu(email)
            except (TypeError, ValueError):
                pass
            return await self.tai_dung_ho_so("", trinh_duyet, **tham_so)
        finally:
            if mat_khau is not None:
                mat_khau.xoa()


    def _thay_jar_ben(self, khoa_cu: str, jar: dict) -> None:
        """Thay jar cũ trong bộ nhớ + ghi bền vào cấu hình module (P5)."""
        from app import kho as kho_loi
        chuoi_moi = "; ".join(f"{k}={v}" for k, v in jar.items())
        tim = self._tim_jar(khoa_cu)
        chuoi_cu = None
        if tim is not None:
            idx, jar_cu = tim
            chuoi_cu = "; ".join(f"{k}={v}" for k, v in jar_cu.items())
            self._tai_khoan[idx] = dict(jar)
            khoa_moi = self._khoa_tu_jar(jar)
            if khoa_cu in self._lam_giau and khoa_moi != khoa_cu:
                self._lam_giau[khoa_moi] = dict(self._lam_giau.pop(khoa_cu))
            self._luu_ban_ghi_tai_khoan()
        else:
            self._them_jar(jar)
        try:
            truong = (self.manifest or {}).get("truong_cau_hinh") or []
            ds_mod, _ = kho_loi.doc_modules()
            muc = next((m for m in (ds_mod or []) if isinstance(m, dict) and m.get("id") == self.manifest.get("id")), None)
            if truong and muc is not None:
                da_luu = kho_loi.doc_cau_hinh(self.manifest["id"], truong, muc)
                cu = list(da_luu.get("tai_khoan") or []) if isinstance(da_luu.get("tai_khoan"), list) else []
                giu = [i for i, c in enumerate(cu) if c != chuoi_cu and _tach_cookie(c).get("sso") != (tim[1].get("sso") if tim else None)]
                ghep = kho_loi.ghep_cau_hinh(truong, da_luu, {"tai_khoan": {"giu": giu, "them": [chuoi_moi]}})
                kho_loi.luu_cai_dat(self.manifest["id"], truong, ghep)
        except Exception as e:
            log.warning("grok-web: lưu bền cookie mới lỗi: %s", type(e).__name__)

    async def _doc_va_kiem_phien(self, trinh_duyet, email: str,
                                 mat_khau: BiMatTam, *,
                                 khoa_cu=None) -> KetQuaDangNhap:
        """Đọc cookie grok.com sau bước trình duyệt, kiểm phiên bằng cấu trúc.

        «Đã đăng nhập» được kết luận bằng cấu trúc (phiên dùng được khi gọi
        kiểm phiên), KHÔNG bằng tên cookie đoán mò — chỉ yêu cầu cookie «sso»
        vì đó là điều kiện module đã khai ở _nap_tu."""
        try:
            jar = await trinh_duyet.doc_cookie("grok.com")
        except Exception:
            jar = {}
        if not isinstance(jar, dict) or not jar.get("sso"):
            return KetQuaDangNhap(False, ma_loi="khong_lay_duoc_phien")
        if (loi := await self._loi_kiem_jar(jar)) is not None:
            return loi
        chuoi_cookie = "; ".join(f"{k}={v}" for k, v in jar.items())
        if khoa_cu:
            self._thay_jar_ben(khoa_cu, jar)
        else:
            self._them_jar(jar)
        khoa = self._khoa_tu_jar(jar)
        self._luu_mat_khau(khoa, email, mat_khau)
        return KetQuaDangNhap(True, cookie=chuoi_cookie)

    async def _loi_kiem_jar(self, jar) -> KetQuaDangNhap | None:
        try:
            await lay_uid_tu_phien(jar, self._goc_https)
        except LoiThuThachTruyCap:
            return KetQuaDangNhap(False, ma_loi="can_nguoi")
        except LoiPhienGrokWeb as e:
            ma_loi = {"xac_thuc": "phien_khong_dung_duoc", "mang": "loi_mang",
                      "sai_khuon": "sai_khuon", "truy_cap": "truy_cap_bi_tu_choi"}
            return KetQuaDangNhap(False, ma_loi=ma_loi.get(e.ma_loi, "loi_may_chu"),
                                  ma_trang_thai=e.ma)
        except LoiGrokWeb:
            return KetQuaDangNhap(False, ma_loi="loi_may_chu")
        except Exception:
            return KetQuaDangNhap(False, ma_loi="loi_mang")
        return None

    async def dang_nhap(self, tai_khoan: DongDaTach,
                        trinh_duyet=None) -> KetQuaDangNhap:
        """Hợp đồng NV67: cookie → kiểm; mat_khau → trình duyệt; dang_nhap_lai →
        mật khẩu đã lưu; google → hồ sơ Google đã đăng nhập (NV300).
        BiMatTam luôn bị xoá sau khi dùng (kể cả lỗi).
        NV309-a: `trinh_duyet` — controller lõi cấp trước khi gọi (thắng
        factory/hook đã đăng ký); None → hỏi `_lay_trinh_duyet_module()` như
        cũ (không còn đọc hook `_tao_trinh_duyet` trực tiếp — đó là SAI S1:
        hook mặc định None nên production chưa từng mở trình duyệt)."""
        loai = tai_khoan.loai
        # NV300: lần gọi mang cách tường minh (đường lõi gắn từ bản ghi) thì
        # ghi nhớ theo tài khoản cho lần gọi sau không kèm cách.
        cach_goi = getattr(tai_khoan, "cach_dang_nhap", None)
        if isinstance(cach_goi, str) \
                and cach_goi.strip().lower() in ("google", "email"):
            self.dat_cach_dang_nhap(
                "", cach_goi,
                getattr(tai_khoan, "ho_so_google", None),
                email=tai_khoan.email)
        try:
            if loai == "cookie":
                chuoi = tai_khoan.cookie.lay() if tai_khoan.cookie else ""
                jar = _tach_cookie(chuoi)
                if not jar.get("sso"):
                    return KetQuaDangNhap(False, ma_loi="thieu_cookie")
                if (loi := await self._loi_kiem_jar(jar)) is not None:
                    return loi
                self._them_jar(jar)
                chuoi_cookie = "; ".join(f"{k}={v}" for k, v in jar.items())
                return KetQuaDangNhap(True, cookie=chuoi_cookie)
            if loai == "google":
                # NV300: đăng nhập qua hồ sơ Google đã đăng nhập — không cần
                # mật khẩu, không điền gì (tai_dung_ho_so không bao giờ dien()).
                td = (trinh_duyet if trinh_duyet is not None
                      else await self._lay_trinh_duyet_module())
                self._trinh_duyet_da_dung = td
                ho_so = getattr(tai_khoan, "ho_so_google", "") or ""
                return await self.tai_dung_ho_so(
                    ho_so, td,
                    chu_giu=khoa_serial.dinh_danh_chu(
                        tai_khoan.email, ho_so))
            if loai == "mat_khau":
                if tai_khoan.mat_khau is None:
                    return KetQuaDangNhap(False, ma_loi="thieu_mat_khau")
                td = (trinh_duyet if trinh_duyet is not None
                      else await self._lay_trinh_duyet_module())
                self._trinh_duyet_da_dung = td
                cach = self.cach_dang_nhap_cua(
                    "", tai_khoan.email,
                    goi_y=getattr(tai_khoan, "cach_dang_nhap", None))
                return await self._dang_nhap_bang_trinh_duyet(
                    tai_khoan.email, tai_khoan.mat_khau, td,
                    totp=tai_khoan.totp, cach_dang_nhap=cach)
            if loai == "dang_nhap_lai":
                bm = self.mat_khau_da_luu(tai_khoan.email)
                cach = self.cach_dang_nhap_cua(
                    "", tai_khoan.email,
                    goi_y=getattr(tai_khoan, "cach_dang_nhap", None))
                if cach == "google":
                    td = (trinh_duyet if trinh_duyet is not None
                          else await self._lay_trinh_duyet_module())
                    self._trinh_duyet_da_dung = td
                    ho_so = getattr(tai_khoan, "ho_so_google", "") or ""
                    return await self.tai_dung_ho_so(
                        ho_so, td,
                        chu_giu=khoa_serial.dinh_danh_chu(tai_khoan.email, ho_so))
                if bm is None:
                    return KetQuaDangNhap(False, ma_loi="khong_co_mat_khau_luu")
                td = (trinh_duyet if trinh_duyet is not None
                      else await self._lay_trinh_duyet_module())
                self._trinh_duyet_da_dung = td
                totp_dung = tai_khoan.totp or self.totp_da_luu(tai_khoan.email)
                try:
                    return await self._dang_nhap_bang_trinh_duyet(
                        tai_khoan.email, bm, td, totp=totp_dung,
                        cach_dang_nhap=cach)
                finally:
                    bm.xoa()
                    if totp_dung is not None:
                        try:
                            totp_dung.xoa()
                        except Exception as _loi:
                            log.warning("%s: %s bỏ qua lỗi kiểu %s", self._tien_to, "dang_nhap", type(_loi).__name__)
            return KetQuaDangNhap(False, ma_loi="loai_khong_ho_tro")
        finally:
            tai_khoan.xoa_bi_mat()

    # -- các tầng khôi phục -------------------------------------------------

    def tai_khoan_cua(self, khoa: str) -> dict | None:
        tk = next((tk for tk in self.liet_ke_tai_khoan() if tk["khoa"] == khoa), None)
        return {"email": tk["email"], "ho_so": tk["ho_so"]} if tk else None

    def khoi_phuc_can_mat_khau(self, khoa: str, email: str) -> bool:
        return self.cach_dang_nhap_cua(khoa, email) != "google"

    async def lam_moi_phien(self, khoa: str) -> KetQuaKhoiPhuc:
        """Tầng (a): kiểm phiên còn sống bằng /api/auth/session (lay_uid_tu_phien).

        grok.com không có endpoint làm mới cookie công khai — tầng này chỉ kiểm
        tra; hỏng thì lõi sang tầng (b)/(c)."""
        tim = self._tim_jar(khoa)
        if tim is None:
            return KetQuaKhoiPhuc(False, tang="a", ma_loi="khoa_khong_co")
        _, jar = tim
        try:
            await lay_uid_tu_phien(jar, self._goc_https, kiem_moi=True)
        except LoiThuThachTruyCap:
            return KetQuaKhoiPhuc(False, tang="a", ma_loi="can_nguoi",
                                  can_nguoi=True)
        except LoiPhienGrokWeb as e:
            nguon, nguyen_nhan = {
                "xac_thuc": ("nha_cung_cap", "phien_bi_tu_choi"),
                "mang": ("mang", "loi_mang"),
                "sai_khuon": ("parser", "sai_cau_truc"),
                "truy_cap": ("nha_cung_cap", "truy_cap_bi_tu_choi"),
                "may_chu": ("nha_cung_cap", "loi_may_chu"),
            }[e.ma_loi]
            return KetQuaKhoiPhuc(False, tang="a",
                                  ma_loi="het_han" if e.ma_loi == "xac_thuc" else "",
                                  ma_trang_thai=e.ma,
                                  nguon_loi=nguon, nguyen_nhan=nguyen_nhan)
        except LoiGrokWeb as e:
            return KetQuaKhoiPhuc(False, tang="a", ma_loi="loi_may_chu",
                                  ma_trang_thai=getattr(e, "ma", None))
        except Exception:
            return KetQuaKhoiPhuc(False, tang="a", ma_loi="loi_mang", nguon_loi="mang")
        return KetQuaKhoiPhuc(True, tang="a")

    async def dang_nhap_tu_dong(self, tai_khoan: TaiKhoanCanKhoiPhuc,
                                trinh_duyet, totp=None) -> KetQuaKhoiPhuc:
        """Tầng (b): đăng nhập lại qua trình duyệt, theo cách của tài khoản
        (NV300: google → tái dùng hồ sơ, không cần mật khẩu)."""
        totp_dung = totp or getattr(tai_khoan, "totp", None)
        if totp_dung is None:
            totp_dung = self.totp_da_luu(tai_khoan.khoa) or self.totp_da_luu(tai_khoan.email)
        try:
            cach = self.cach_dang_nhap_cua(tai_khoan.khoa, tai_khoan.email)
            if cach == "google":
                ho_so = getattr(trinh_duyet, "ho_so_id", "")
                kq = await self.tai_dung_ho_so({"id": ho_so, "email": tai_khoan.email}, trinh_duyet,
                                              chu_giu=tai_khoan.email)
                if kq.thanh_cong:
                    khoa_moi = (self._khoa_tu_jar(_tach_cookie(kq.cookie))
                                if getattr(kq, "cookie", None) else None)
                    return KetQuaKhoiPhuc(True, tang="b", khoa_moi=khoa_moi)
                return KetQuaKhoiPhuc(False, tang="b",
                                      ma_loi=kq.ma_loi or "loi_module",
                                      ma_trang_thai=kq.ma_trang_thai,
                                      nguon_loi=getattr(kq, "nguon_loi", "khong_xac_dinh"),
                                      can_nguoi=(kq.ma_loi in ("can_nguoi", "thu_thach_truoc_khi_dien")))
            bm = tai_khoan.mat_khau
            if bm is None:
                return KetQuaKhoiPhuc(False, tang="b", ma_loi="thieu_mat_khau")
            kq = await self._dang_nhap_bang_trinh_duyet(
                tai_khoan.email, bm, trinh_duyet, totp=totp_dung,
                cach_dang_nhap=cach,
                khoa_cu=tai_khoan.khoa if getattr(trinh_duyet, "ho_so_id", "") else None)
            if kq.thanh_cong:
                khoa_moi = (self._khoa_tu_jar(_tach_cookie(kq.cookie))
                            if getattr(kq, "cookie", None) else None)
                return KetQuaKhoiPhuc(True, tang="b", khoa_moi=khoa_moi)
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
                    log.warning("%s: %s bỏ qua lỗi kiểu %s", self._tien_to, "dang_nhap_tu_dong", type(_loi).__name__)

    # -- đăng nhập tự động ĐỘC LẬP trong module này (thêm 2026-10-30) --
    # Kiến trúc, ghi rõ để không bị hiểu nhầm thành logic lõi hay logic
    # của module kia:
    # - web2api (app/) chỉ là phiên dịch/chuyển tiếp: nó gọi
    #   module.khoi_phuc_tu_dong() nếu module có (delegate mỏng đã có từ
    #   fb8aa25), rồi dịch kết quả sang phiên MCP, không tự quyết tầng,
    #   khóa hay hoãn captcha.
    # - Mọi quyết định đăng nhập của module này sống Ở ĐÂY, trong chính
    #   file module này, không import logic của module kia, không dùng
    #   logic khôi phục chung của lõi làm logic chính.
    # - Dịch vụ máy đăng nhập (dich-vu/may-dang-nhap, BrowserPool/solver)
    #   chỉ cung cấp bộ điều khiển trình duyệt qua factory đã đăng ký;
    #   nó không quyết tầng T0-T3 của module này.
    # - Tầng (a) của module này chỉ KIỂM phiên, không bịa endpoint làm mới:
    #   grok-web gọi /api/auth/session qua lay_uid_tu_phien (hoặc dùng
    #   cookie x-userid có sẵn). grok.com không có endpoint làm mới cookie
    #   công khai — đường cứu chính vẫn là T2 trình duyệt.
    # - Học từ TriTue2011/chatgpt2api (chỉ đọc, tự viết lại, không sao chép
    #   mã): thang T0 kiểm phiên → T1 nghỉ-kiểm lại → T2 đăng nhập lại
    #   bằng mật khẩu+TOTP → T3 kiểm lại; khóa serial toàn cục cho lượt
    #   đăng nhập Google; captcha là thử thách theo IP/trình duyệt nên
    #   hoãn; need_captcha/need_code/need_tap không có TOTP → cần người.
    #   CHỖ KHÔNG ÁP ĐƯỢC, nói rõ: chatgpt2api cho Grok (grok_web_login.py)
    #   là «bản phụ thuộc một cú tích tay» — đo 20/09/2026 Cloudflare của
    #   grok.com không tự qua được sau 60s, nên luồng đó mở grok.com →
    #   bấm «Sign in with Google» → đợi người tích tay, rồi mới đọc cookie
    #   từ hồ sơ (trừ nhóm cf_*), và chưa từng đăng nhập được nên KHÔNG
    #   đoán tên cookie phiên. Vì vậy khoi_phuc_tu_dong này KHÔNG hứa
    #   tự qua được Cloudflare grok.com: thử thách truy cập vẫn cố vượt
    #   tối đa 3 lượt theo NV90 có sẵn rồi dừng ở can_nguoi, và chế độ
    #   google của grok-web chỉ tái dùng hồ sơ Google đã đăng nhập, không
    #   tự điền mật khẩu/TOTP Google (tai_dung_ho_so không bao giờ dien()).
    #   TOTP ở đây chỉ áp cho chế độ truc_tiep (form grok.com/sign-in).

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
            log.warning("%s: %s bỏ qua lỗi kiểu %s", self._tien_to, "_lay_trinh_duyet_module", type(_loi).__name__)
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
            log.warning("%s: %s bỏ qua lỗi kiểu %s", self._tien_to, "totp_da_luu", type(_loi).__name__)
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
            log.warning("%s: không lưu được TOTP: %s", self._tien_to, type(e).__name__)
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
                log.warning("%s: %s bỏ qua lỗi kiểu %s", self._tien_to, "_xu_ly_2fa", type(_loi).__name__)
                pass
            return "can_nguoi"
        try:
            await trinh_duyet.dien("ma_xac_minh", ma)
            await trinh_duyet.bam("xac_nhan_2fa")
            return ""
        except Exception:
            return "loi_module"
        finally:
            ma = None  # noqa: F841
            try:
                totp.xoa()
            except Exception as _loi:
                log.warning("%s: %s bỏ qua lỗi kiểu %s", self._tien_to, "_xu_ly_2fa", type(_loi).__name__)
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
          mật khẩu và TOTP đã lưu qua trình duyệt (xem
          _dang_nhap_bang_trinh_duyet, ma_loi_rieng=True). Cách của TỪNG
          tài khoản (NV300): tài khoản google không cần mật khẩu và không
          điền TOTP — nó tái dùng hồ sơ Google đã đăng nhập; hồ sơ chưa
          đăng nhập → can_nguoi / khong_lay_duoc_phien, không bịa thành
          công. Tài khoản chưa có cách riêng đọc ngược cài đặt chung cũ.
        - T3: kiểm lại bằng lam_moi_phien; nếu khoa là id ngoài module mà
          lam_moi không nhận, thì lấy luôn kết quả xác minh phiên của T2
          (module đã kiểm phiên trong lúc đăng nhập qua _doc_va_kiem_phien
          ở chế độ truc_tiep, hoặc qua tai_dung_ho_so ở chế độ google),
          không báo hỏng giả.
        - Tầng (c) vẫn là tai_khoan_ke() riêng, người gọi tự chọn khoá kế;
          khoi_phuc_tu_dong không tự đổi tài khoản âm thầm.
        - Hoãn captcha theo mẫu fb8aa25: sau một lượt captcha, MỌI khoá
          (kể cả khoá vừa gặp) bị hoãn 1800s (captcha_hoan) vì captcha là thử thách theo
          IP/trình duyệt, không phải theo từng tài khoản.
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
                # NV300: cách theo TỪNG tài khoản; lần gọi mang cách tường
                # minh thì ghi nhớ cho lần sau không kèm.
                cach = self.cach_dang_nhap_cua(khoa, email,
                                              goi_y=cach_dang_nhap)
                if cach_dang_nhap is not None or ho_so_google is not None:
                    self.dat_cach_dang_nhap(khoa, cach, ho_so_google,
                                            email=email)
                if mat_khau_dung is None:
                    mat_khau_dung = self.mat_khau_da_luu(khoa) or self.mat_khau_da_luu(email)
                if mat_khau_dung is None and cach != "google":
                    return KetQuaKhoiPhuc(False, tang="T2", ma_loi="thieu_mat_khau")
                if totp_dung is None:
                    totp_dung = self.totp_da_luu(khoa) or self.totp_da_luu(email)
                td = trinh_duyet if trinh_duyet is not None else await self._lay_trinh_duyet_module()
                self._trinh_duyet_da_dung = td
                if td is None:
                    return KetQuaKhoiPhuc(False, tang="T2", ma_loi="trinh_duyet_none",
                                          nguon_loi="dich_vu_phu")
                kq2 = await self._dang_nhap_bang_trinh_duyet(
                    email, mat_khau_dung, td, totp=totp_dung,
                    ma_loi_rieng=True, cach_dang_nhap=cach)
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
                    log.warning("%s: %s bỏ qua lỗi kiểu %s", self._tien_to, "khoi_phuc_tu_dong", type(_loi).__name__)
                    pass
            if totp_dung is not None:
                try:
                    totp_dung.xoa()
                except Exception as _loi:
                    log.warning("%s: %s bỏ qua lỗi kiểu %s", self._tien_to, "khoi_phuc_tu_dong", type(_loi).__name__)
                    pass

    def tai_khoan_ke(self, khoa: str) -> str | None:
        """Tầng (c): khoá kế còn khoẻ (chưa bị đánh dấu hỏng); hết → None."""
        ds = [self._khoa_tu_jar(jar) for jar in self._tai_khoan]
        khoa = str(khoa)
        con_khoe = [k for k in ds if k != khoa and k not in self._hong]
        return con_khoe[0] if con_khoe else None

    def danh_dau_hong(self, khoa: str, ma_loi: str) -> None:
        """Đánh dấu tài khoản hỏng để tầng (c) bỏ qua."""
        self._hong.add(str(khoa))

    def khoa_tai_khoan(self) -> list[str]:
        """NV91-P2: khoá mờ mọi tài khoản (vòng làm mới định kỳ của lõi liệt kê)."""
        return [self._khoa_tu_jar(jar) for jar in self._tai_khoan]

    def danh_dau_khoe(self, khoa: str) -> None:
        """NV91-P2: tài khoản khoẻ lại sau tự khôi phục → bỏ đánh dấu hỏng."""
        self._hong.discard(str(khoa))

    # ── Xoay tài khoản ──────────────────────────────────────────────────

    def _thu_tu_tai_khoan(self) -> list[int]:
        bay_gio = time.monotonic()
        san_sang = [i for i in range(len(self._tai_khoan))
                    if self._nghi_den.get(i, 0.0) <= bay_gio]
        if san_sang:
            return san_sang
        # Không bao giờ chặn lựa chọn cuối: tất cả đang nghỉ thì vẫn thử,
        # tài khoản hết nghỉ sớm nhất trước.
        return sorted(range(len(self._tai_khoan)),
                      key=lambda i: self._nghi_den.get(i, 0.0))

    def _danh_dau_loi(self, idx: int, loi: Exception) -> None:
        if isinstance(loi, LoiHanMucGrokWeb):
            self._nghi_den[idx] = time.monotonic() + NGHI_SAU_HET_LUOT
            log.info("grok-web: tài khoản #%d hết lượt, nghỉ %ds",
                     idx, int(NGHI_SAU_HET_LUOT))
        else:
            log.info("grok-web: tài khoản #%d lỗi %s",
                     idx, type(loi).__name__)
            if (isinstance(loi, LoiPhienGrokWeb)
                    and loi.ma_loi == "xac_thuc"):
                # NV91-P2: lỗi phiên nhận ra bằng CẤU TRÚC (không dò chữ) → tự
                # khôi phục MỘT lần cho đúng tài khoản (single-flight).
                try:
                    khoa = self._khoa_tu_jar(self._tai_khoan[idx])
                except (IndexError, TypeError, AttributeError):
                    khoa = None
                if khoa:
                    tu_lam_moi.bao_loi_phien(self, khoa)

    def _danh_dau_khoe(self, idx: int) -> None:
        self._nghi_den.pop(idx, None)

    async def _khach(self, idx: int) -> KhachGrokWeb:
        jar = self._tai_khoan[idx]
        uid = await lay_uid_tu_phien(jar, self._goc_https)
        return KhachGrokWeb(self._ws_co_so, jar, uid)

    async def _luong_van_ban(
        self, che_do: str, loi_nhan: str
    ) -> AsyncIterator[str]:
        """Yield chữ của lượt chat, tự xoay tài khoản khi lỗi TRƯỚC khi có chữ.

        Mọi lỗi xảy ra trước khi có chữ nào (lỗi phiên, hết lượt, lỗi máy chủ,
        mất kết nối…) đều chuyển sang tài khoản kế. Đã có chữ rồi mà lỗi thì
        dừng (không xoay để khỏi hỏi Grok hai lần). Hết tài khoản mà thử được
        thì ném lỗi cuối cùng.
        """
        loi_cuoi: Exception | None = None
        for idx in self._thu_tu_tai_khoan():
            da_co_chu = False
            try:
                khach = await self._khach(idx)
            except LoiGrokWeb as e:
                self._danh_dau_loi(idx, e)
                loi_cuoi = e
                continue
            try:
                async for manh in khach.chay(che_do, loi_nhan):
                    da_co_chu = True
                    yield manh
                self._danh_dau_khoe(idx)
                return
            except LoiGrokWeb as e:
                self._danh_dau_loi(idx, e)
                loi_cuoi = e
                if da_co_chu:
                    break  # đã stream dở: dừng, không xoay
                continue
        raise loi_cuoi or LoiGrokWeb("không có tài khoản nào dùng được")

    # ── Chat ───────────────────────────────────────────────────────────

    def _loi_chat(self, loi: Exception) -> tuple[int, dict, bytes]:
        tieu_de = {"content-type": "application/json"}
        if isinstance(loi, LoiPhienGrokWeb):
            if loi.ma_loi == "xac_thuc":
                return 401, tieu_de, _loi_openai(
                    "Phiên Grok hết hạn hoặc cookie bị từ chối — đăng nhập lại grok.com rồi cập nhật cookie.",
                    "authentication_error", "loi_phien",
                )
            if loi.ma_loi == "truy_cap":
                return 403, tieu_de, _loi_openai(
                    "grok.com từ chối truy cập.", "upstream_error", "truy_cap_bi_tu_choi")
        if isinstance(loi, LoiHanMucGrokWeb):
            tieu_de["retry-after"] = "60"
            return 429, tieu_de, _loi_openai(
                "Tài khoản Grok đã hết lượt dùng cho chế độ này — thử lại sau hoặc thêm tài khoản khác.",
                "rate_limit_error", "het_luot",
            )
        if isinstance(loi, LoiGrokWebRong):
            return 502, tieu_de, _loi_openai(
                "Grok xong nhưng không trả chữ nào.",
                "upstream_error", "tra_loi_rong",
            )
        if isinstance(loi, LoiMayChuGrokWeb):
            return 502, tieu_de, _loi_openai(
                "Máy chủ Grok kết thúc phiên với trạng thái lỗi.",
                "upstream_error", "loi_may_chu",
            )
        return 502, tieu_de, _loi_openai(
            f"Lỗi khi gọi grok.com ({type(loi).__name__}).",
            "upstream_error", "loi_grok",
        )

    async def chat(self, body: dict, stream: bool):
        """Chuyển tiếp yêu cầu chat OpenAI tới Grok web."""
        if not self._tai_khoan:
            return 404, {"content-type": "application/json"}, _loi_openai(
                # NV272: module đã chạy ở trạng thái chưa có phiên (lõi không
                # còn chặn vì thiếu cookie). Mã rõ can_dang_nhap để đăng nhập
                # tự động có chỗ chạy và tự lấy cookie về.
                "Module grok-web chưa có phiên: đăng nhập tự động để lấy cookie "
                "Grok về rồi gọi lại.",
                "invalid_request_error", "can_dang_nhap",
            )
        model = str(body.get("model") or "")
        biet_them = {b.get("id", "").split("/", 1)[-1].strip().lower() for b in model_bo_sung.doc("grok-web") if isinstance(b, dict) and b.get("id")}
        try:
            che_do = tach_che_do(model, biet_them=biet_them)
        except (ValueError, CheDoKhongCo):
            from app.loi_openai import nhac_lai
            cac_lua_chon = sorted(set(CAC_CHE_DO) | biet_them)
            return 400, {"content-type": "application/json"}, _loi_openai(
                f"Model {nhac_lai(model)} không có; chọn trong: {', '.join(f'{self._tien_to}/{c}' for c in cac_lua_chon)}",
                "invalid_request_error",
                "model_not_found",
            )
        ten_model = f"{self._tien_to}/{che_do}"
        loi_nhan = hop_van_ban(body.get("messages") or [])
        if not loi_nhan.strip():
            return 400, {"content-type": "application/json"}, _loi_openai(
                "Thiếu nội dung tin nhắn.", "invalid_request_error", "missing_messages",
            )

        if stream:
            # Lấy mảnh đầu NGAY để lỗi trước stream ánh xạ đúng mã HTTP;
            # lỗi giữa stream thì kết thúc không [DONE] (ghi log).
            gen = self._luong_van_ban(che_do, loi_nhan)
            try:
                manh_dau = await gen.__anext__()
            except StopAsyncIteration:
                return self._loi_chat(LoiGrokWebRong("luồng rỗng"))
            except LoiGrokWeb as e:
                return self._loi_chat(e)

            async def tiep() -> AsyncIterator[str]:
                yield manh_dau
                try:
                    async for manh in gen:
                        yield manh
                except LoiGrokWeb as e:
                    log.warning("grok-web: lỗi giữa stream (%s) — kết thúc không [DONE]",
                                type(e).__name__)
                    raise LoiGiuaLuu() from e

            return (
                200,
                {"content-type": "text/event-stream"},
                luong_sse_openai(tiep(), ten_model),
            )

        try:
            noi_dung = await gom_json_openai(
                self._luong_van_ban(che_do, loi_nhan), ten_model
            )
        except LoiGrokWeb as e:
            return self._loi_chat(e)
        return (
            200,
            {"content-type": "application/json"},
            json.dumps(noi_dung, ensure_ascii=False).encode("utf-8"),
        )

    # ── Danh sách model ────────────────────────────────────────────────

    async def models(self) -> list[dict]:
        """Các chế độ của web app Grok dưới dạng model ``grok/<chế độ>`` + model_bo_sung.

        NV93: id ổn định + nhãn tách riêng; mỗi model kèm gói/tài khoản dùng
        được (grok chưa phân biệt gói theo tài khoản — CHƯA KIỂM thật).
        """
        ds_khoa = [self._khoa_tu_jar(j) for j in self._tai_khoan]
        cac_model: dict[str, dict] = {}
        for m in CAC_CHE_DO:
            cac_model[m] = {
                "id": f"{self._tien_to}/{m}",
                "object": "model",
                "owned_by": "grok-web",
                "nhan": f"Grok {m}",
                "goi": "khong_ro",
                "available_cho": list(ds_khoa),
            }
        for b in model_bo_sung.doc("grok-web"):
            if not isinstance(b, dict):
                continue
            mid = b.get("id")
            if not mid:
                continue
            ten = mid.split("/", 1)[-1].strip().lower()
            nhan = b.get("nhan") or f"Grok {ten}"
            if ten in cac_model:
                if b.get("nhan"):
                    cac_model[ten]["nhan"] = b["nhan"]
            else:
                cac_model[ten] = {
                    "id": f"{self._tien_to}/{ten}",
                    "object": "model",
                    "owned_by": "grok-web",
                    "nhan": nhan,
                    "goi": "khong_ro",
                    "available_cho": list(ds_khoa),
                }
        return list(cac_model.values())

    # ── Sức khoẻ ──────────────────────────────────────────────────────

    async def lam_moi_model(self) -> None:
        """NV273: làm mới danh sách model (hợp đồng lõi, xem app/lam_moi_model.py).

        NGUỒN — TRUNG THỰC: grok.com KHÔNG có endpoint HTTP liệt kê model
        cho cookie web trong repo này: các «model» của module này thực chất
        là chế độ của web app (fast/auto/expert/heavy), khai tĩnh trong
        converter; endpoint /v1/models của xAI cần API key, không phải cookie
        của module này, nên KHÔNG dùng làm nguồn và KHÔNG bịa endpoint.
        Nguồn là danh sách tĩnh đã khai trong manifest («model_tinh»). Kết luận của chủ máy ngày 2026-10-28: không có endpoint liệt kê thật → giữ danh sách tĩnh kèm kiểm phiên; lam_moi_model này KHÔNG TỰ LẤY ĐƯỢC model mới.
        Bước «lấy lại» là kiểm phiên thật của từng tài khoản qua
        /api/auth/session đã có của module (lay_uid_tu_phien): ít nhất một
        phiên còn dùng được thì giữ danh sách tĩnh; mọi phiên đều hỏng thì
        ném LoiLamMoiModel mang mã lỗi rõ (xac_thuc / mang / sai_khuon) và
        KHÔNG xoá hay thay danh sách đang có. Thử thách truy cập (Cloudflare)
        coi là cần người, không vượt: báo mang mã «mang» kèm lý do thử thách
        và dừng. Chưa có tài khoản nào thì trả về im lặng: models() vẫn trả
        4 chế độ.
        """
        jars = list(self._tai_khoan)
        if not jars:
            return
        hien = [m["id"] for m in await self.models()]
        khai = self.manifest.get("model_tinh")
        if khai is not None:
            if (not isinstance(khai, list) or not khai
                    or not all(isinstance(x, str) and x for x in khai)):
                raise LoiLamMoiModel("sai_khuon")
            if not set(khai) <= set(hien):
                raise LoiLamMoiModel("sai_khuon")
        loi_xac_thuc = None
        loi_sai_khuon = None
        loi_mang = None
        for jar in jars:
            try:
                await lay_uid_tu_phien(jar, self._goc_https)
                return  # ít nhất một phiên còn dùng được → giữ danh sách tĩnh
            except LoiSaiKhuonGrokWeb as e:
                loi_sai_khuon = e
            except LoiPhienGrokWeb as e:
                if e.ma_loi == "xac_thuc":
                    khoa = self._khoa_tu_jar(jar)
                    self.danh_dau_hong(khoa, e.ma_loi)
                    tu_lam_moi.bao_loi_phien(self, khoa)
                    loi_xac_thuc = e
                elif e.ma_loi == "sai_khuon":
                    loi_sai_khuon = e
                else:
                    loi_mang = e
            except LoiThuThachTruyCap as e:
                # Thử thách truy cập: không vượt, báo rõ và dừng.
                loi_mang = e
            except Exception as e:  # noqa: BLE001 — mạng lạ: coi là tạm thời
                loi_mang = e
        if loi_sai_khuon is not None:
            raise LoiLamMoiModel("sai_khuon") from loi_sai_khuon
        if loi_xac_thuc is not None:
            raise LoiLamMoiModel("xac_thuc") from loi_xac_thuc
        raise LoiLamMoiModel("mang") from loi_mang

    async def suc_khoe(self) -> dict:
        """Tình trạng module — không để lộ cookie."""
        if not self._tai_khoan:
            return {
                "ok": False,
                "trang_thai": "chưa cấu hình",
                "chi_tiet": "Thiếu danh sách cookie tài khoản («tai_khoan»)",
            }
        return {
            "ok": True,
            "trang_thai": "sẵn sàng",
            "ghi_chu": f"{len(self._tai_khoan)} tài khoản đã cấu hình",
        }

    # ── Dừng ───────────────────────────────────────────────────────────

    async def dung(self) -> None:
        """Gỡ tham chiếu danh tính mà CHÍNH thể hiện này đã đăng ký (khuôn NV77).
        Thể hiện thay thế (nap sau) đã ghi đè chu_so_huu nên không bị gỡ nhầm."""
        self._nghi_den = {}
