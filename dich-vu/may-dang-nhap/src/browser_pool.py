# NGUỒN: TriTue2011/chatgpt2api@d879b034fa21 — captcha-solver/src/browser_pool.py (chép từ c2a, KHÔNG viết lại; đã thay danh tính thật của nhà bằng ví dụ). Chỗ chỉnh cho web2api đánh dấu «# W2A:».
"""Patchright browser pool with per-profile persistent contexts.

Each "profile" is a directory under settings.data_dir/profiles/<name>/ that
Patchright treats as user-data-dir. Cookies, localStorage, IndexedDB and
extension state persist across restarts so a one-time manual Google login
(via the headful VNC flow) keeps working for headless automation later.

Robustness:
  • Detects dead contexts (Chrome killed via VNC, crash, OOM) and re-creates.
  • Tracks the headless mode each context was launched with so a
    /v1/session/manual-login call (headless=False) never re-uses a cached
    headless context — would cause noVNC to show an empty desktop because
    the live Chrome window is in another (headless) display.
  • Removes Chrome's SingletonLock / SingletonSocket / SingletonCookie
    leftover files in the user-data-dir before re-launching, otherwise
    the new Chrome refuses to start ("profile is already in use").
  • Subscribes to context.on("close") so user-driven window closes (clicking
    [X] in VNC) immediately drop the cache instead of waiting for the next
    call to detect it dead.
"""

from __future__ import annotations

import asyncio
import functools
import importlib  # W2A: NV206 — importlib/os/shutil/sys phục vụ chọn runtime lái trình duyệt + tìm nhị phân
import logging
import os
import re
import shutil
import sys
import time
from contextlib import asynccontextmanager
from dataclasses import dataclass
from pathlib import Path
from typing import AsyncIterator, Any

import patchright.async_api
from patchright.async_api import BrowserContext, Playwright, async_playwright
# W2A: Ranh giới cứng — chỉ dùng trình duyệt tiêu chuẩn, không dùng công cụ né phát hiện bot.

from . import chan_doan
from .settings import settings

logger = logging.getLogger(__name__)


_DEFAULT_VIEWPORT = {"width": 1366, "height": 768}


def proxy_moi_truong() -> str:
    """Đường ra dùng chung cho trình duyệt và proxy chặn đích."""
    return (os.environ.get("CAPTCHA_SOLVER_BROWSER_PROXY")
            or os.environ.get("BROWSER_PROXY") or "").strip()

# W2A: KHÔNG đặt user_agent. Trước đây máy khai «Windows NT 10.0» trong khi trình duyệt chạy Linux: navigator.platform vẫn là
# «Linux x86_64», nên trang nào đối chiếu cũng thấy khai sai (đo 23/12/2026). Để trình duyệt tự khai đúng nó là gì.

# Google Chrome is amd64-only; on arm64 the image ships Debian chromium instead.
#
# Image KHÔNG còn tải bản Chromium riêng của patchright (tiết kiệm 651 MB), nên
# nhánh dự phòng bắt buộc phải trỏ vào trình duyệt CÓ THẬT trong image:
#   amd64 → Google Chrome (channel="chrome")
#   arm64 → chromium của Debian (executable_path=/usr/bin/chromium)
# Trước đây nhánh arm64 trả channel="chromium", tức bản patchright tải về — bỏ
# bản đó mà giữ nguyên dòng cũ là arm64 chết ngay lúc mở trình duyệt.
import os.path as _os_path
import shutil as _shutil


def _chrome_launch_kwargs() -> dict[str, str]:
    if _shutil.which("google-chrome") or _shutil.which("google-chrome-stable"):
        return {"channel": "chrome"}
    for _duong in ("/usr/bin/chromium", "/usr/bin/chromium-browser"):
        if _os_path.exists(_duong):
            return {"executable_path": _duong}
    # Không có trình duyệt hệ thống (máy dev): để patchright tự tìm bản của nó.
    return {"channel": "chromium"}


_CHROME_LAUNCH_KWARGS = _chrome_launch_kwargs()

# W2A: Ranh giới cứng — không tiêm script giả vân tay hay ẩn cờ tự động hoá.


# ── NV206: chọn runtime lái trình duyệt theo SỐ ĐO, không theo thói quen ──
# W2A: NV206 — Firefox dùng playwright chính gốc (patchright hỏng Firefox); fail-fast cấu hình lúc khởi động
# Đo thật (21/10/2026 trên máy chủ; đo lại trong sandbox bằng playwright chính gốc
# 1.63.0 + Firefox): patchright chỉ vá cho Chromium (CDP) — driver của nó làm hỏng
# mọi thao tác trang trên Firefox (Page.set_content: _sessionForFrame is not a
# function; Page.evaluate: _client undefined; Page.click timeout 30s). playwright
# chính gốc + Firefox: launch/goto/evaluate/click/đọc cookie đều đạt.
# → Firefox LUÔN dùng playwright chính gốc ("playwright-goc"), KHÔNG patchright.

def _goi_that(ten_goi: str) -> bool:
    """True khi gói Python được CÀI THẬT (không phải MagicMock do _gia_goi dựng
    khi chạy test trên máy thiếu gói)."""
    try:
        importlib.import_module(ten_goi)
    except ImportError:
        return False
    mod = sys.modules.get(ten_goi)
    ten_file = getattr(mod, "__file__", "") or ""
    return not (type(mod).__name__ == "MagicMock" or ten_file.startswith("<mock_"))


def _tim_firefox() -> str | None:
    """Đường dẫn nhị phân Firefox của Playwright nếu có
    (PLAYWRIGHT_BROWSERS_PATH hoặc cache playwright). Không nhận firefox hệ
    thống: Playwright chỉ điều khiển được bản Firefox đã vá kèm theo."""
    goc = os.environ.get("PLAYWRIGHT_BROWSERS_PATH", "").strip() or os.path.expanduser(
        "~/.cache/ms-playwright"
    )
    try:
        for muc in sorted(Path(goc).glob("firefox-*")):
            ung_vien = muc / "firefox" / "firefox"
            if ung_vien.is_file() and os.access(ung_vien, os.X_OK):
                return str(ung_vien)
    except Exception:
        pass
    return None


def _tim_chromium() -> str | None:
    # W2A: NV206 — kiểm nhị phân Chromium thật (ảnh firefox không có chromium).
    """Đường dẫn nhị phân Chromium/Chrome nếu có (trình duyệt hệ thống hoặc bản
    patchright đã tải trong PLAYWRIGHT_BROWSERS_PATH)."""
    for _bin in ("google-chrome", "google-chrome-stable", "chromium", "chromium-browser", "chrome"):
        p = shutil.which(_bin)
        if p:
            return p
    for _duong in ("/usr/bin/chromium", "/usr/bin/chromium-browser"):
        if os.path.exists(_duong):
            return _duong
    goc = os.environ.get("PLAYWRIGHT_BROWSERS_PATH", "").strip() or os.path.expanduser(
        "~/.cache/ms-playwright"
    )
    try:
        for muc in sorted(Path(goc).glob("chromium-*")):
            ung_vien = muc / "chrome-linux" / "chrome"
            if ung_vien.is_file() and os.access(ung_vien, os.X_OK):
                return str(ung_vien)
    except Exception:
        pass
    return None


def _chon_runtime(browser: str) -> str:
    """Tên runtime lái trình duyệt cho cấu hình `browser` ("chromium"|"firefox").
    - "firefox" → "playwright-goc" (playwright chính gốc; patchright hỏng Firefox — đo NV206).
    - "chromium" → "patchright"."""
    b = (browser or "").strip().lower()
    if b == "firefox":
        return "playwright-goc"
    return "patchright"


def trinh_duyet_san_sang(browser: str | None = None) -> tuple[bool, str]:
    """(sẵn_sàng, lý_do). Kiểm tra cấu hình trình duyệt có thật sự lái được
    trang không — dùng cho fail-fast trước khi dịch vụ khởi động."""
    b = (browser if browser is not None else settings.browser).strip().lower()
    if b not in ("chromium", "firefox"):
        return False, (
            f"giá trị {b!r} không hợp lệ — chỉ chấp nhận 'chromium' hoặc 'firefox' "
            "(biến môi trường CAPTCHA_SOLVER_BROWSER)"
        )
    if b == "firefox":
        if not _goi_that("playwright"):
            return False, (
                "thiếu gói 'playwright' chính gốc (Microsoft) — patchright không lái "
                "được Firefox (đo NV206: mọi thao tác trang đều lỗi); "
                "dựng lại ảnh với BIEN_THE=firefox để cài playwright"
            )
        if _tim_firefox() is None:
            return False, (
                "không tìm thấy nhị phân Firefox "
                "(PLAYWRIGHT_BROWSERS_PATH hoặc ~/.cache/ms-playwright)"
            )
        return True, "playwright-goc + Firefox"
    if _goi_that("patchright"):
        # patchright có cài nhưng chưa chắc có nhị phân Chromium (biến thể ảnh
        # firefox không tải chromium) — kiểm nhị phân thật, không đoán.
        if _tim_chromium() is None:
            return False, (
                "có gói patchright nhưng không tìm thấy nhị phân Chromium/Chrome "
                "(ảnh dựng với BIEN_THE=firefox chỉ có Firefox — "
                "đặt CAPTCHA_SOLVER_BROWSER=firefox hoặc dựng lại với BIEN_THE=chromium)"
            )
        return True, "patchright-chromium"
    return False, "thiếu gói 'patchright' cho Chromium"


def kiem_tra_trinh_duyet(browser: str | None = None) -> None:
    """Fail-fast lúc khởi động: cấu hình trình duyệt phải là tổ hợp đã biết
    chạy được. Ném RuntimeError tiếng Việt khi không."""
    b = browser if browser is not None else settings.browser
    san_sang, ly_do = trinh_duyet_san_sang(b)
    if not san_sang:
        raise RuntimeError(
            "Dịch vụ may-dang-nhap từ chối khởi động: cấu hình trình duyệt "
            f"CAPTCHA_SOLVER_BROWSER={str(b).strip()!r} không dùng được — {ly_do}."
        )
# Chrome single-instance lock files that linger after a crash and block
# the next launch with "Profile is already in use".
# Tên profile hợp lệ: chỉ chữ/số/gạch. Không dấu chấm, không gạch chéo → không
# có "..", không có đường dẫn tuyệt đối.
_PROFILE_SLUG = re.compile(r"[A-Za-z0-9_-]{1,64}")

_CHROME_LOCK_FILES = ("SingletonLock", "SingletonSocket", "SingletonCookie")
# Firefox profile lock files that persist after crash/kill
_FIREFOX_LOCK_FILES = ("lock", ".parentlock", "parent.lock")


class HoSoDangBan(RuntimeError):
    """Hồ sơ đang được một việc khác dùng, chờ quá hạn cho phép.

    Khác một lỗi thật: trình duyệt và phiên đăng nhập đều lành lặn, chỉ là tới
    lượt chưa. Nơi bắt được ngoại lệ này phải nói đúng như vậy thay vì báo hỏng
    — báo hỏng thì tầng khôi phục phía trên lại đi đăng nhập lại một tài khoản
    không có vấn đề gì.
    """

    def __init__(self, profile: str, cho_toi_da: float):
        super().__init__(
            f"Hồ sơ {profile} đang bận (một việc khác đang dùng trình duyệt) — "
            f"đã chờ {cho_toi_da:.0f}s")
        self.profile = profile
        self.cho_toi_da = cho_toi_da


# W2A: NV300 — VÒNG ĐỜI trình duyệt (chủ máy 03/11/2026: «sao không đóng trình duyệt, không tràn RAM hay leak»).
# Đo thật 16:10: một Chromium mở 5 phút vẫn chạy chờ người, container 625 MiB / 2 GiB, 158 tiến trình. Vòng quét nhàn rỗi
# cũ BỎ QUA hồ sơ «đang đăng nhập»/«mở tay» vô thời hạn nên trình duyệt chờ người không bao giờ đóng.
#: Trần số ngữ cảnh (trình duyệt) mở ĐỒNG THỜI; yêu cầu thứ ba xếp hàng tối đa `CHO_CHO_TRONG_GIAY` rồi báo bận.
TRAN_NGU_CANH_DONG_THOI = 2
CHO_CHO_TRONG_GIAY = 20.0
#: Hồ sơ đang đăng nhập/chờ người mà KHÔNG có hoạt động (dùng pool hoặc có người xem màn hình) quá hạn này thì đóng.
#: Lượt lái trang dài nhất là 420 giây (auto_login) nên 600 giây không cắt ngang lượt đang chạy.
HAN_KHONG_HOAT_DONG_GIAY = 600.0
#: Hồ sơ mở TAY qua noVNC (người đăng nhập, c2a canh tối đa 60 phút) được giữ lâu hơn.
HAN_KHONG_HOAT_DONG_TAY_GIAY = 3600.0


def _loi_dien_khong_kem_chu(thu_vien) -> None:
    """W2A: câu lỗi của `fill` chép nguyên chữ đang điền (đo 27/12/2026, ô bị khoá), mà câu lỗi đi vào nhật ký và trang quản trị.
    Mật khẩu, mã 2FA đều điền bằng nó, nên chặn ngay ở đây cho mọi luồng: chỉ giữ dòng đầu, phần nhật ký thao tác thì bỏ."""
    def boc(goc):
        @functools.wraps(goc)
        async def dien(self, *a, **k):
            try:
                return await goc(self, *a, **k)
            except Exception as exc:
                loi = type(exc)(str(exc).split("\n", 1)[0])
            raise loi
        return dien

    for lop in (thu_vien.Locator, thu_vien.Page, thu_vien.Frame, thu_vien.ElementHandle):
        if hasattr(lop, "fill"):
            lop.fill = boc(lop.fill)


_loi_dien_khong_kem_chu(patchright.async_api)


class TranNguCanh(RuntimeError):
    """Đã đủ `TRAN_NGU_CANH_DONG_THOI` trình duyệt đang mở và không ai nhả được — báo bận, không mở thêm."""

    def __init__(self, dang_mo: int):
        super().__init__(f"Đã mở {dang_mo} trình duyệt (trần {TRAN_NGU_CANH_DONG_THOI}) — thử lại sau.")
        self.dang_mo = dang_mo


#: W2A: mã máy đọc cho «trình duyệt đang bận» (đủ trần hoặc hồ sơ đang dùng việc khác). Đây là tình trạng TẠM của máy
#: đăng nhập, không phải tài khoản hỏng: bên gọi thử lại sau, không ghi «thất bại», không đòi người.
MA_LOI_BAN = "dang_ban"


def ma_loi_ban(exc: BaseException) -> str:
    """Mã có cấu trúc cho lỗi bận, xét theo KIỂU ngoại lệ chứ không theo chữ; lỗi khác trả chuỗi rỗng."""
    return MA_LOI_BAN if isinstance(exc, (HoSoDangBan, TranNguCanh)) else ""


@dataclass
class _PoolEntry:
    ctx: BrowserContext
    page: Any
    headless: bool
    last_used: float = 0.0
    last_view: float = 0.0  # W2A: NV300 — lần cuối có người XEM màn hình (kéo dài hạn chờ người)
    chan_dich: bool = False  # context mở qua proxy chặn đích nội bộ của workspace (B2)


class BrowserPool:
    """Holds one Playwright runtime and lazily creates persistent contexts
    on demand. Contexts are reused for the lifetime of the process and only
    closed on shutdown so noVNC clients can keep seeing the same browser
    window after a login completes."""

    def __init__(self) -> None:
        self._playwright = None
        # W2A: NV206 — _playwright_goc: runtime playwright CHÍNH GỐC dùng riêng cho
        # Firefox (patchright chỉ vá cho Chromium/CDP; driver của nó hỏng mọi thao
        # tác trang trên Firefox — đo thật).
        self._playwright_goc = None
        self._contexts: dict[str, _PoolEntry] = {}
        self._manual_profiles: set[str] = set()
        self._locks: dict[str, asyncio.Lock] = {}
        self._global_lock = asyncio.Lock()
        self._khoa_mo = asyncio.Lock()
        self._cho_dat: set[str] = set()
        self._dang_dong: dict[str, asyncio.Task] = {}
        self._evict_task: asyncio.Task | None = None
        # Hồ sơ đang có một luồng ĐĂNG NHẬP chạy dở.
        #
        # Vì sao cần: các luồng đăng nhập lấy context bằng `get()` rồi thao tác
        # BÊN NGOÀI khoá hồ sơ (khác `page()` — cái đó giữ khoá suốt lượt). Nên
        # `close_profile()` của một việc khác vẫn đóng được trình duyệt ngay giữa
        # lúc đang đăng nhập, và lần `page.goto` đang chạy chết với
        # `net::ERR_ABORTED`. Đo thật 31/07: tạo video Flow trên hồ sơ
        # google-nguoi-a đóng trình duyệt đúng lúc phục hồi phiên Claude đang
        # mở claude.ai ⇒ báo "đăng nhập lại Google cũng không xong" tuy tài khoản
        # không hỏng.
        #
        # TÁI PHÁT 10/08/2026, cùng hồ sơ, vì cờ này chỉ được truyền ở 8 lời gọi
        # trong `main.py` — còn các bước DỌN DẸP cuối mỗi lượt onboard/đăng nhập
        # thì không. Tầng T2 (onboard ChatGPT) kết thúc lúc 05:48:57 và đóng hồ
        # sơ đúng 2 giây sau khi tầng T3 vừa nhận context, giết `page.goto` giữa
        # chừng: "Target page, context or browser has been closed".
        #
        # LUẬT: mọi lời gọi `close_profile` mang nghĩa "xong việc của TÔI, đừng
        # để trình duyệt nằm lại" phải truyền `bo_qua_khi_dang_nhap=True`. Nhả
        # muộn thì chỉ tốn RAM tới lượt quét nhàn rỗi; đóng nhầm thì giết lượt
        # đăng nhập của việc khác.
        self._dang_dang_nhap: set[str] = set()

    def is_manual(self, profile: str) -> bool:
        return profile in self._manual_profiles

    def dau_dang_nhap(self, profile: str) -> None:
        """Đánh dấu hồ sơ đang đăng nhập — việc khác đừng đóng trình duyệt. Mỗi lần đánh dấu là một LƯỢT mới
        (số tăng dần): ảnh chụp theo hồ sơ gắn với lượt + ngữ cảnh, không trả ảnh của lượt đã kết thúc."""
        self._dang_dang_nhap.add(profile)
        try:
            chu = asyncio.current_task()
        except RuntimeError:
            chu = None
        self.__dict__.setdefault("_chu_dau", {}).setdefault(profile, set()).add(chu)
        luot = getattr(self, "_luot_dang_nhap", None)
        if luot is None:
            luot = self._luot_dang_nhap = {}
        luot[profile] = luot.get(profile, 0) + 1

    def xong_dang_nhap(self, profile: str) -> None:
        self._dang_dang_nhap.discard(profile)
        self.__dict__.get("_chu_dau", {}).pop(profile, None)
        cache_ho_so = getattr(self, "_anh_cuoi_theo_ho_so", None)
        if cache_ho_so is not None:
            cache_ho_so.pop(profile, None)

    def dang_dang_nhap(self, profile: str) -> bool:
        return profile in self._dang_dang_nhap

    async def chup_man_hinh(self, profile: str | None = None) -> bytes | None:
        """Ảnh JPEG của trang trình duyệt đang ĐĂNG NHẬP (nếu có), không thì của hồ sơ vừa dùng gần nhất; ``None`` khi chưa có trình
        duyệt nào đang mở.

        Khi truyền ``profile``: CHỈ chụp đúng hồ sơ đó khi nó đang đăng nhập và đang có ngữ cảnh mở, dùng cache riêng theo hồ sơ (không
        dùng chung ``_anh_cuoi`` toàn cục, không rơi về hồ sơ khác).

        Để chủ máy XEM lỗi nằm ở đâu khi đăng nhập tự động (28/10/2026, như c2a mở noVNC) mà KHÔNG phải mở thêm dịch vụ nào ra mạng:
        đi qua API có khoá sẵn của dịch vụ. Chỉ chụp khi có người hỏi, có hạn thời gian, và MỘT lần chụp tại một thời điểm (hỏi dồn thì
        dùng lại ảnh vừa chụp trong 0,8 giây) nên không làm nghẽn trình duyệt đang đăng nhập."""
        if profile is not None:
            ho_so = profile.strip() if isinstance(profile, str) else ""
            if not ho_so:
                return None
            cache_ho_so = getattr(self, "_anh_cuoi_theo_ho_so", None)
            if cache_ho_so is None:
                cache_ho_so = self._anh_cuoi_theo_ho_so = {}
            now = time.monotonic()
            for k in [k for k, v in cache_ho_so.items() if now - v[0] >= 5.0]:
                cache_ho_so.pop(k, None)
            if ho_so not in self._dang_dang_nhap or ho_so not in self._contexts:
                cache_ho_so.pop(ho_so, None)
                return None
            self.ghi_nhan_xem(ho_so)  # W2A: NV300 — chỉ kéo dài ĐÚNG hồ sơ đang được xem
            def _dinh_danh() -> tuple:
                # (lượt đăng nhập, ngữ cảnh) hiện tại của hồ sơ — đổi lượt hoặc thay context ⇒ ảnh cũ không còn đúng.
                entry_hien = self._contexts.get(ho_so)
                return (getattr(self, "_luot_dang_nhap", {}).get(ho_so, 0),
                        id(entry_hien.ctx) if entry_hien is not None else None)
            dinh_danh = _dinh_danh()
            anh_cu_ho_so = cache_ho_so.get(ho_so)
            if anh_cu_ho_so is not None and now - anh_cu_ho_so[0] < 0.8 and anh_cu_ho_so[2] == dinh_danh:
                return anh_cu_ho_so[1]
            khoa = getattr(self, "_khoa_chup", None)
            if khoa is None:
                khoa = self._khoa_chup = asyncio.Lock()
            if khoa.locked():
                return None
            async with khoa:
                if ho_so not in self._dang_dang_nhap or ho_so not in self._contexts:
                    cache_ho_so.pop(ho_so, None)
                    return None
                now_trong = time.monotonic()
                dinh_danh = _dinh_danh()
                anh_cu_ho_so = cache_ho_so.get(ho_so)
                if anh_cu_ho_so is not None and now_trong - anh_cu_ho_so[0] < 0.8 and anh_cu_ho_so[2] == dinh_danh:
                    return anh_cu_ho_so[1]
                ctx = self._contexts[ho_so].ctx
                try:
                    trang = [p for p in ctx.pages if not p.is_closed()]
                    if not trang:
                        return None
                    anh = await asyncio.wait_for(trang[-1].screenshot(type="jpeg", quality=55, timeout=3000), timeout=4)
                except Exception as exc:  # noqa: BLE001 - trình duyệt đóng giữa chừng / trang đang chuyển: coi như chưa có ảnh
                    logger.info("chụp màn hình trình duyệt không được: %s", type(exc).__name__)
                    return None
                # Sau khi chờ chụp: lượt cũ kết thúc / lượt mới cùng hồ sơ bắt đầu / context bị thay ⇒ ảnh này
                # thuộc lượt khác, KHÔNG trả và không đưa vào cache.
                if ho_so not in self._dang_dang_nhap or ho_so not in self._contexts or _dinh_danh() != dinh_danh:
                    cache_ho_so.pop(ho_so, None)
                    return None
                cache_ho_so[ho_so] = (time.monotonic(), anh, dinh_danh)
                return anh

        self.ghi_nhan_xem()  # W2A: NV300 — có người xem → không đóng giữa chừng
        now = time.monotonic()
        anh_cu = getattr(self, "_anh_cuoi", None)
        if anh_cu is not None and now - anh_cu[0] < 0.8:
            return anh_cu[1]
        khoa = getattr(self, "_khoa_chup", None)
        if khoa is None:
            khoa = self._khoa_chup = asyncio.Lock()
        if khoa.locked():
            return anh_cu[1] if anh_cu is not None else None
        async with khoa:
            dang = [p for p in self._dang_dang_nhap if p in self._contexts]
            ten = dang[0] if dang else max(self._contexts, key=lambda p: self._contexts[p].last_used, default=None)
            if ten is None:
                return None
            ctx = self._contexts[ten].ctx
            try:
                trang = [p for p in ctx.pages if not p.is_closed()]
                if not trang:
                    return None
                anh = await asyncio.wait_for(trang[-1].screenshot(type="jpeg", quality=55, timeout=3000), timeout=4)
            except Exception as exc:  # noqa: BLE001 - trình duyệt đóng giữa chừng / trang đang chuyển: coi như chưa có ảnh
                logger.info("chụp màn hình trình duyệt không được: %s", type(exc).__name__)
                return None
            self._anh_cuoi = (time.monotonic(), anh)
            return anh

    async def start(self) -> None:
        browser = settings.browser.lower()
        # W2A: NV206 — điều kiện chung: dịch vụ KHÔNG được khởi động bình thường
        # với một cấu hình trình duyệt mà nó biết là không thao tác được.
        kiem_tra_trinh_duyet(browser)
        if browser == "firefox":
            # W2A: NV206 — Firefox dùng playwright CHÍNH GỐC (đo thật: goto/evaluate/
            # click/đọc cookie đều đạt). patchright chỉ vá cho Chromium (CDP).
            moi_mo = self._playwright_goc is None
            if moi_mo:
                import playwright.async_api
                _loi_dien_khong_kem_chu(playwright.async_api)
                self._playwright_goc = await playwright.async_api.async_playwright().start()
            # Bản Firefox hệ thống không thay được bản Playwright kèm theo:
            # kiểm đúng đường Playwright sẽ mở trước khi tạo vòng quét, thiếu
            # bản kèm theo thì dọn runtime vừa mở rồi báo hỏng ngay.
            duong_firefox = self._playwright_goc.firefox.executable_path
            if not duong_firefox or not Path(duong_firefox).exists():
                if moi_mo:
                    await self._playwright_goc.stop()
                    self._playwright_goc = None
                raise RuntimeError("thiếu bản Firefox của Playwright")
            if self._evict_task is None:
                self._evict_task = asyncio.create_task(self._eviction_loop())
            if moi_mo:
                logger.info("playwright (chinh goc) started (engine=firefox)")
            return
        # W2A: Khởi chạy trình duyệt tiêu chuẩn, không né phát hiện bot.
        if self._playwright is None:
            from patchright.async_api import async_playwright
            self._playwright = await async_playwright().start()
            self._evict_task = asyncio.create_task(self._eviction_loop())
            logger.info("patchright started (engine=%s)", browser)

    async def stop(self) -> None:
        if self._evict_task:
            self._evict_task.cancel()
            self._evict_task = None
        for name, entry in list(self._contexts.items()):
            await self._dong_ctx(name, entry.ctx)
        self._contexts.clear()
        self._manual_profiles.clear()
        if self._playwright is not None:
            await self._playwright.stop()
            self._playwright = None
        # W2A: NV206 — dừng cả runtime playwright gốc của Firefox.
        if self._playwright_goc is not None:
            await self._playwright_goc.stop()
            self._playwright_goc = None

    async def _eviction_loop(self) -> None:
        while True:
            try:
                await asyncio.sleep(60)
                await self._quet_nhan_roi(time.time())
            except asyncio.CancelledError:
                break
            except Exception as e:
                logger.error("eviction loop error: %s", e)

    def ghi_nhan_xem(self, profile: str | None = None) -> None:
        """W2A: NV300 — có người đang XEM màn hình (chủ máy mở khung xem trực tiếp): kéo dài hạn chờ người.
        Có ``profile`` (xem đúng một hồ sơ) thì CHỈ kéo dài hồ sơ đó — không giữ sống hồ sơ khác."""
        bay_gio = time.time()
        if profile is not None:
            entry = self._contexts.get(profile)
            if entry is not None:
                entry.last_view = bay_gio
            return
        for entry in self._contexts.values():
            entry.last_view = bay_gio

    def so_ngu_canh_dang_mo(self) -> int:
        return len(self._contexts)

    def _han_khong_hoat_dong(self, profile: str) -> float:
        return HAN_KHONG_HOAT_DONG_TAY_GIAY if self.is_manual(profile) else HAN_KHONG_HOAT_DONG_GIAY

    async def len_tren(self, profile: str) -> bool:
        """W2A: đưa cửa sổ của hồ sơ lên trước. Các trình duyệt cùng nằm chồng kín trên một màn hình, không gọi thì người mở màn
        hình có thể thấy cửa sổ của tài khoản khác. Chỉ đụng trình duyệt đang mở; tính là có người xem nên gia hạn chờ."""
        entry = self._contexts.get(profile)
        trang = [p for p in entry.ctx.pages if not p.is_closed()] if entry is not None else []
        if not trang:
            return False
        await asyncio.wait_for(trang[-1].bring_to_front(), timeout=5)
        self.ghi_nhan_xem(profile)
        return True

    async def _quet_nhan_roi(self, now: float) -> list:
        """Một lượt quét đóng trình duyệt nhàn rỗi/quá hạn. Trả danh sách hồ sơ đã đóng.

        - Hồ sơ KHÔNG đăng nhập/KHÔNG mở tay: đóng sau 300 giây nhàn rỗi (như c2a).
        - Hồ sơ đang đăng nhập hoặc mở tay: giữ NGUYÊN khi còn hoạt động (dùng pool hoặc có người xem
          màn hình) trong hạn `_han_khong_hoat_dong`; quá hạn thì ĐÓNG và bỏ cờ — W2A: NV300, trước đây
          bỏ qua vô thời hạn nên trình duyệt chờ người nằm mãi (tràn RAM).
        """
        to_evict: dict = {}
        async with self._global_lock:
            for profile, entry in list(self._contexts.items()):
                # ĐANG ĐĂNG NHẬP thì không đụng vào trong hạn: `auto_login` gọi `pool.get()` ĐÚNG MỘT LẦN rồi lái
                # trang tới 420 giây, `last_used` đứng im (đo thật 24/08/2026: bị đóng giữa chừng ở phút thứ 5).
                hoat_dong = max(entry.last_used, entry.last_view)
                co_co = self.dang_dang_nhap(profile) or self.is_manual(profile)
                if co_co:
                    qua_han = now - hoat_dong > self._han_khong_hoat_dong(profile)
                    if not qua_han:
                        continue
                    to_evict[profile] = True
                elif now - entry.last_used > 300:
                    to_evict[profile] = False
        da_dong = []
        for profile, cuong_buc in to_evict.items():
            lock = self._locks.get(profile) or await self._lock_for(profile)
            if lock.locked():
                continue
            async with lock:
                entry = self._contexts.get(profile)
                if entry is None:
                    continue
                co_co = self.dang_dang_nhap(profile) or self.is_manual(profile)
                if co_co and not (cuong_buc and now - max(entry.last_used, entry.last_view)
                                  > self._han_khong_hoat_dong(profile)):
                    continue
                if not co_co and not (now - entry.last_used > 300):
                    continue
                logger.info("auto-evicting %s profile=%s",
                            "het-han-cho-nguoi" if co_co else "idle", profile)
                self._manual_profiles.discard(profile)
                self._dang_dang_nhap.discard(profile)
                await self._evict(profile)
                da_dong.append(profile)
        return da_dong

    def _so_cho_da_dung(self) -> int:
        return len(self._contexts.keys() | self._cho_dat | self._dang_dong.keys())

    async def _giu_cho_ngu_canh(self, profile: str, han: float) -> None:
        """Chỉ giữ khoá lúc xét và đặt chỗ, không giữ trong lúc đóng."""
        while True:
            con_lai = han - time.monotonic()
            if con_lai <= 0:
                raise TranNguCanh(self._so_cho_da_dung())
            try:
                await asyncio.wait_for(self._khoa_mo.acquire(), con_lai)
            except asyncio.TimeoutError:
                raise TranNguCanh(self._so_cho_da_dung()) from None
            try:
                if time.monotonic() >= han:
                    raise TranNguCanh(self._so_cho_da_dung())
                dong = self._dang_dong.get(profile)
                if dong is None:
                    if self._so_cho_da_dung() < TRAN_NGU_CANH_DONG_THOI:
                        self._cho_dat.add(profile)
                        return
                    ung_vien = sorted(
                        (p for p in ([] if self._dang_dong else self._contexts)  # đã có chỗ đang đóng thì chờ nó
                         if not self.dang_dang_nhap(p) and not self.is_manual(p)),
                        key=lambda p: self._contexts[p].last_used)
                    for p in ung_vien:
                        lock = self._locks.get(p)
                        if lock is not None and lock.locked():
                            continue
                        logger.info("nhả trình duyệt nhàn rỗi để nhường chỗ (trần) profile=%s", p)
                        entry = self._contexts.pop(p)
                        dong = self._bat_dau_dong(p, entry.ctx)
                        break
                dang_dong = [dong] if dong is not None else list(self._dang_dong.values())
            finally:
                self._khoa_mo.release()
            con_lai = han - time.monotonic()
            if con_lai <= 0:
                raise TranNguCanh(self._so_cho_da_dung())
            if dang_dong:
                await asyncio.wait(dang_dong, timeout=min(1.0, con_lai),
                                   return_when=asyncio.FIRST_COMPLETED)
            else:
                await asyncio.sleep(min(1.0, con_lai))

    def _profile_dir(self, profile: str) -> Path:
        # Tên profile đến từ request. Ghép thẳng vào đường dẫn thì "../../etc"
        # hay một đường dẫn tuyệt đối sẽ tạo thư mục profile trình duyệt (và ghi
        # dữ liệu vào đó) ở BẤT KỲ đâu trên đĩa. Chỉ nhận slug, rồi kiểm lại sau
        # khi resolve — kiểm chuỗi thôi là chưa đủ khi có symlink giữa đường.
        ten = str(profile or "").strip()
        if not _PROFILE_SLUG.fullmatch(ten):
            raise ValueError(
                f"Tên profile không hợp lệ: {ten!r}. Chỉ chấp nhận chữ, số, '-' và '_' (1-64 ký tự)."
            )
        goc = (settings.data_dir / "profiles").resolve()
        path = (goc / ten).resolve()
        try:
            path.relative_to(goc)
        except ValueError:
            raise ValueError(f"Tên profile thoát ra ngoài thư mục profiles: {ten!r}") from None
        path.mkdir(parents=True, exist_ok=True)
        return path

    def _clear_singleton_locks(self, profile: str) -> None:
        """Remove lock files left by a previous crash (Chrome + Firefox)."""
        root = self._profile_dir(profile)
        for name in _CHROME_LOCK_FILES + _FIREFOX_LOCK_FILES:
            try:
                p = root / name
                if p.exists() or p.is_symlink():
                    p.unlink()
                    logger.info("cleared stale lock profile=%s file=%s", profile, name)
            except Exception as exc:
                logger.debug("could not unlink %s: %s", name, exc)

    def _clear_crash_flag(self, profile: str) -> None:
        """Patch Default/Preferences to set exit_type=Normal so Chrome/Chromium
        does NOT show the 'Restore pages?' dialog on next launch.
        This is the most reliable way — the --disable-session-crashed-bubble flag
        only works on real Chrome, not on Chromium-based builds.
        """
        import json as _json
        prefs_file = self._profile_dir(profile) / "Default" / "Preferences"
        if not prefs_file.exists():
            return
        try:
            data = _json.loads(prefs_file.read_text(encoding="utf-8"))
            profile_data = data.get("profile", {})
            changed = False
            if profile_data.get("exit_type") not in ("Normal", "SessionEnded"):
                profile_data["exit_type"] = "Normal"
                profile_data["exited_cleanly"] = True
                changed = True
            # Tắt trình quản lý mật khẩu + cảnh báo rò rỉ mật khẩu (popup "Thay đổi
            # mật khẩu của bạn" chặn auto-login). password_manager_leak_detection=
            # false → Chrome không kiểm tra/nhắc mật khẩu bị lộ.
            if profile_data.get("password_manager_leak_detection") is not False:
                profile_data["password_manager_leak_detection"] = False
                changed = True
            cred = data.get("credentials_enable_service")
            if cred is not False:
                data["credentials_enable_service"] = False
                changed = True
            pm = data.get("profile_password_manager_enabled")
            if pm is not False:
                data["profile_password_manager_enabled"] = False
                changed = True
            if changed:
                data["profile"] = profile_data
                prefs_file.write_text(_json.dumps(data), encoding="utf-8")
                logger.info("patched prefs (crash+password) profile=%s", profile)
        except Exception as exc:
            logger.debug("could not patch prefs %s: %s", profile, exc)

    async def _lock_for(self, profile: str) -> asyncio.Lock:
        async with self._global_lock:
            lock = self._locks.get(profile)
            if lock is None:
                lock = asyncio.Lock()
                self._locks[profile] = lock
            return lock

    async def _is_alive(self, ctx: BrowserContext) -> bool:
        """Quick liveness probe — cookies() round-trips to the Chrome target,
        so a dead/disconnected context throws immediately."""
        try:
            await asyncio.wait_for(ctx.cookies(), timeout=2.5)
            return True
        except Exception as exc:
            logger.info("context liveness probe failed: %s", exc)
            return False

    def _attach_close_handler(self, profile: str, ctx: BrowserContext) -> None:
        """Drop cache entry the moment Chrome (or the user clicking [X] in
        VNC) closes the context. Saves us a liveness round-trip later."""
        def _on_close():
            entry = self._contexts.get(profile)
            if entry is not None and entry.ctx is ctx:
                self._contexts.pop(profile, None)
                self._manual_profiles.discard(profile)
                logger.info("context closed (auto-drop) profile=%s", profile)
        try:
            ctx.on("close", _on_close)
        except Exception:
            pass

    async def _open_context(self, profile: str, headless: bool,
                            proxy_chan_dich: str | None = None) -> tuple[BrowserContext, Any]:
        user_data_dir = self._profile_dir(profile)
        browser = settings.browser.lower()
        self._clear_singleton_locks(profile)
        if browser != "firefox":
            self._clear_crash_flag(profile)  # Chromium/Chrome-specific
        env = None
        if not headless:
            env = {"DISPLAY": settings.display}

        # Optional residential / mobile proxy (datacenter IPs often blocked by CF)
        # (Cloudflare managed challenge hard-blocks datacenter ranges).
        # Env: CAPTCHA_SOLVER_BROWSER_PROXY=http://user:pass@host:port
        #   or socks5://user:pass@host:port
        proxy_url = proxy_moi_truong()
        proxy_cfg = None
        if proxy_chan_dich:
            # Workspace: HTTP(S) kể cả loopback qua lớp chặn đích.
            # WebRTC phải chặn đường UDP riêng ở từng trình duyệt.
            proxy_cfg = {"server": proxy_chan_dich, "bypass": ""}
        elif proxy_url:
            proxy_cfg = {"server": proxy_url}
            logger.info("browser proxy enabled for profile=%s server=%s", profile, proxy_url.split("@")[-1])
        # MỌI nhánh launch bên dưới ĐỀU phải truyền `proxy_cfg` này. Đo thật
        # 23/10/2026: nhánh Firefox và
        # nhánh Patchright-Chromium từng không truyền — proxy đã cấu hình mà
        # trình duyệt mở ra không hề dùng, nên trong môi trường bắt buộc qua
        # proxy (egress proxy của sandbox, proxy dân cư khi triển khai) mọi
        # `goto` chết SSL_ERROR_UNKNOWN/không tải được trang, trong khi log vẫn
        # in "browser proxy enabled". Lượt onboard ChatGPT gốc chỉ chạy được
        # sau khi Firefox nhận proxy. Test: test_c2a_proxy_trinh_duyet.py.
        
        browser = settings.browser.lower()
        if browser == "firefox":
            # W2A: NV206 — Firefox dùng playwright CHÍNH GỐC; không tiêm script giả lập hay ẩn cờ tự động hoá.
            assert self._playwright_goc is not None
            context = await self._playwright_goc.firefox.launch_persistent_context(
                user_data_dir=str(user_data_dir),
                # Không truyền executable_path: để Playwright tự dùng bản
                # Firefox đã vá kèm theo, bản hệ thống không điều khiển được.
                headless=headless,
                viewport=_DEFAULT_VIEWPORT,
                locale="vi-VN",
                timezone_id="Asia/Ho_Chi_Minh",
                env=env,
                **({"proxy": proxy_cfg} if proxy_cfg else {}),
                # Firefox tự bỏ qua proxy cho localhost: tắt để đích
                # loopback của workspace cũng qua lớp chặn kết nối.
                **({"firefox_user_prefs": {
                    "network.proxy.allow_hijacking_localhost": True,
                    "network.proxy.no_proxies_on": "",
                    "media.peerconnection.enabled": False,
                }} if proxy_chan_dich else {}),
            )
        else:
            # W2A: Trình duyệt Chromium chuẩn, không tiêm script giả lập hay cờ AutomationControlled.
            assert self._playwright is not None
            context = await self._playwright.chromium.launch_persistent_context(
                user_data_dir=str(user_data_dir),
                headless=headless,
                no_viewport=False,
                viewport=_DEFAULT_VIEWPORT,
                locale="vi-VN",
                timezone_id="Asia/Ho_Chi_Minh",
                env=env,
                args=[
                    "--no-first-run",
                    # W2A: chỉ đăng nhập trang web, không đăng nhập vào chính Chrome. Để bật, Chrome xin token cho trình duyệt, bị
                    # Google từ chối, rồi lần mở sau tự đăng xuất mọi phiên Google vì không có token (đo 23/12/2026).
                    "--allow-browser-signin=false",
                    "--password-store=basic",
                    "--disable-session-crashed-bubble",
                    "--disable-infobars",
                    "--no-default-browser-check",
                    "--disable-dev-shm-usage",
                    "--disable-popup-blocking",
                    "--disk-cache-size=1048576",
                    "--media-cache-size=1048576",
                    # Chromium tự bỏ qua proxy cho loopback; ``<-loopback>``
                    # gỡ ngoại lệ đó để đích loopback cũng qua proxy chặn.
                    * (["--proxy-bypass-list=<-loopback>",
                        "--force-webrtc-ip-handling-policy=disable_non_proxied_udp"]
                       if proxy_chan_dich else []),
                ],
                **_CHROME_LAUNCH_KWARGS,
                **({"proxy": proxy_cfg} if proxy_cfg else {}),
            )

        try:
            await self._ap_cookie_moi(profile, context)  # W2A
            self._attach_close_handler(profile, context)
            chan_doan.gan_ngu_canh(context, profile)  # Q-D: ghi điều hướng cho mọi nhà cung cấp tại MỘT chỗ
            pages = context.pages
            page = pages[0] if pages else await context.new_page()
            if browser == "firefox":
                mode = "playwright-firefox (goc)"  # W2A: NV206 — nhãn đúng runtime thật
            else:
                mode = "patchright-chromium (via real Chrome)"
            logger.info("opened context profile=%s headless=%s engine=%s", profile, headless, mode)
            return context, page
        except BaseException:
            # Chưa ghi sổ nên phải tự đóng, kể cả khi tác vụ bị huỷ.
            await asyncio.shield(self._bat_dau_dong(profile, context))
            raise

    async def nhan_cookie_moi(self, profile: str, cookies: dict[str, str]) -> None:
        """W2A: web2api dùng chung phiên Google với hồ sơ này và đã được Google đổi cookie. Mở lại hồ sơ bằng cookie cũ thì
        Google coi là đã đăng xuất, nên bản mới được đưa vào ngay khi hồ sơ đang mở, hoặc lúc mở lần tới."""
        if not (_PROFILE_SLUG.fullmatch(profile) and (settings.data_dir / "profiles" / profile).is_dir()):
            return
        self.__dict__.setdefault("_cookie_moi", {})[profile] = cookies
        if (entry := self._contexts.get(profile)) is not None:
            await self._ap_cookie_moi(profile, entry.ctx)

    async def _ap_cookie_moi(self, profile: str, ctx: BrowserContext) -> None:
        moi = self.__dict__.get("_cookie_moi", {}).pop(profile, None)
        if not moi:
            return
        co = [c for c in await ctx.cookies() if c.get("domain") == ".google.com"]
        # Chỉ làm mới đúng phiên đang có: hồ sơ đã đăng nhập phiên khác thì để nguyên.
        if any(c["name"] == "__Secure-1PSID" and c["value"] != moi.get("__Secure-1PSID") for c in co):
            logger.info("cookie mới thuộc phiên khác, bỏ qua profile=%s", profile)
            return
        doi = [{**c, "value": moi[c["name"]]} for c in co if moi.get(c["name"], c["value"]) != c["value"]]
        thieu = set(moi) - {c["name"] for c in co} if co else set()
        # Cookie phiên bảo mật đã rơi khỏi hồ sơ (Google xoá khi coi là đăng xuất) thì thêm lại.
        doi += [{"name": t, "value": moi[t], "domain": ".google.com", "path": "/", "secure": True, "httpOnly": True,
                 "sameSite": "None", "expires": time.time() + 180 * 86400} for t in thieu if t.startswith("__Secure-") and "PSID" in t]
        if doi:
            await ctx.add_cookies(doi)
            logger.info("đưa %d cookie mới vào profile=%s", len(doi), profile)

    async def _dong_ctx(self, profile: str, ctx: BrowserContext) -> None:
        """Đóng trình duyệt rồi bỏ gói cập nhật Chromium tải về: khoảng 46 MB mỗi hồ sơ, không chứa phiên, cần thì tự tải lại."""
        try:
            await ctx.close()
        except Exception:
            pass
        await asyncio.to_thread(shutil.rmtree, self._profile_dir(profile) / "component_crx_cache", ignore_errors=True)

    def _bat_dau_dong(self, profile: str, ctx: BrowserContext) -> asyncio.Task:
        """Tác vụ đóng giữ chỗ riêng, kể cả khi bên chờ bị huỷ."""
        async def dong():
            try:
                await self._dong_ctx(profile, ctx)
            finally:
                self._dang_dong.pop(profile, None)

        viec = asyncio.create_task(dong())
        self._dang_dong[profile] = viec
        return viec

    async def _evict(self, profile: str) -> None:
        """Drop + close a cached context; đang đóng vẫn chiếm một chỗ."""
        entry = self._contexts.pop(profile, None)
        if entry is None:
            return
        self._manual_profiles.discard(profile)
        await asyncio.shield(self._bat_dau_dong(profile, entry.ctx))

    @asynccontextmanager
    async def _cho_mo(self, profile: str) -> AsyncIterator[None]:
        han = time.monotonic() + CHO_CHO_TRONG_GIAY
        await self._giu_cho_ngu_canh(profile, han)
        try:
            yield
        finally:
            self._cho_dat.discard(profile)

    async def get(
        self,
        profile: str = "default",
        headless: bool = True,
        force_recreate: bool = False,
        cho_toi_da: float | None = None,
        manual: bool = False,
        proxy_chan_dich: str | None = None,
    ) -> BrowserContext:
        """Return a context for the given profile, creating one if needed.

        Contexts are NOT closed after a call so a manual-login session
        (headless=False) keeps the browser window alive for the user.

        If `force_recreate=True`, any cached context is closed and a fresh
        one is launched — useful when the UI offers a "restart browser"
        button or when the headless/headful mode changes.

        `cho_toi_da`: số giây tối đa chờ tới lượt dùng hồ sơ; hết giờ thì ném
        `HoSoDangBan`. Mặc định None = chờ vô hạn, giữ nguyên hành vi cũ cho mọi
        nơi gọi sẵn có.

        VÌ SAO CẦN: mỗi hồ sơ chỉ một việc dùng trình duyệt tại một thời điểm.
        Đo thật 09/08/2026: một lượt khôi phục ChatGPT giữ hồ sơ
        `google-nguoi-a` (bên gọi đã hết hạn chờ 180s và bỏ cuộc,
        nhưng tác vụ phía máy chủ vẫn chạy), rồi người dùng bấm "Chỉ đăng nhập"
        trên đúng hồ sơ đó — lượt đăng nhập nằm im trong `get()` 366 giây, giao
        diện vẫn hiện "Đang đăng nhập…". Không phân biệt được với đang chạy, mà
        noVNC lại chiếu cửa sổ ChatGPT của việc kia nên càng khó hiểu.
        """
        await self.start()
        lock = await self._lock_for(profile)
        if cho_toi_da is None:
            await lock.acquire()
        else:
            try:
                await asyncio.wait_for(lock.acquire(), timeout=cho_toi_da)
            except asyncio.TimeoutError:
                logger.info("get: hồ sơ %s bận quá %.0fs — bỏ lượt", profile, cho_toi_da)
                raise HoSoDangBan(profile, cho_toi_da) from None
        try:
            if (self.is_manual(profile) and not manual) or (manual and self.dang_dang_nhap(profile)):
                raise HoSoDangBan(profile, 0)
            # Lượt đăng nhập được mở lại trình duyệt của chính nó, lượt khác thì không.
            chu = {t for t in self.__dict__.get("_chu_dau", {}).get(profile, ()) if t is None or not t.done()}
            if force_recreate and self.dang_dang_nhap(profile) and chu != {asyncio.current_task()}:
                raise HoSoDangBan(profile, 0)
            entry = self._contexts.get(profile)
            if entry is not None and not force_recreate:
                # Context đã mở mà chưa qua proxy chặn đích thì không dùng
                # cho workspace được: mở lại qua proxy, không thả kết nối
                # tự do chỉ vì context có sẵn.
                thieu_chan = bool(proxy_chan_dich) and not entry.chan_dich
                # Reuse only when the mode matches AND the context is still alive.
                if not thieu_chan and entry.headless == headless and await self._is_alive(entry.ctx):
                    entry.last_used = time.time()
                    if manual:
                        self._manual_profiles.add(profile)
                    return entry.ctx
                logger.info(
                    "evicting stale context profile=%s reason=%s",
                    profile,
                    "thieu_chan_dich" if thieu_chan else
                    "mode_mismatch" if entry.headless != headless else "dead",
                )
                await self._evict(profile)
            elif force_recreate and entry is not None:
                logger.info("force-recreate profile=%s", profile)
                await self._evict(profile)

            # W2A: NV300 — kiểm trần, mở và ghi sổ trong cùng một khoá.
            async with self._cho_mo(profile):
                # Chỉ workspace mới đưa proxy; hồ sơ thường giữ nguyên chữ ký gọi cũ.
                them = {"proxy_chan_dich": proxy_chan_dich} if proxy_chan_dich else {}
                ctx, page = await self._open_context(profile, headless=headless, **them)
                self._contexts[profile] = _PoolEntry(
                    ctx=ctx, page=page, headless=headless,
                    last_used=time.time(), chan_dich=bool(proxy_chan_dich))
            if manual:
                self._manual_profiles.add(profile)
            return ctx
        finally:
            lock.release()

    async def read_cookies(self, profile: str, url: str, cho_toi_da: float = 5) -> list[dict]:
        """Read saved cookies without retaining a new browser or navigating.

        Existing windows (including manual login) stay open. A cold reader owns
        its temporary context under the profile lock and always closes it.
        """
        if not _PROFILE_SLUG.fullmatch(profile):
            raise ValueError("Tên hồ sơ không hợp lệ")
        directory = settings.data_dir / "profiles" / profile
        if directory.is_symlink() or not directory.is_dir():
            return []
        await self.start()
        lock = await self._lock_for(profile)
        try:
            await asyncio.wait_for(lock.acquire(), timeout=cho_toi_da)
        except asyncio.TimeoutError:
            raise HoSoDangBan(profile, cho_toi_da) from None
        try:
            entry = self._contexts.get(profile)
            if entry is not None:
                return await entry.ctx.cookies(url)
            # Ngữ cảnh tạm không ghi sổ nên giữ chỗ đến khi đóng xong.
            async with self._cho_mo(profile):
                ctx, _ = await self._open_context(profile, headless=False)
                try:
                    return await ctx.cookies(url)
                finally:
                    await asyncio.shield(self._bat_dau_dong(profile, ctx))
        finally:
            lock.release()

    async def close_profile(self, profile: str, *, bo_qua_khi_dang_nhap: bool = False,
                            cho_toi_da: float | None = None, user_requested: bool = False) -> bool:
        """Đóng trình duyệt của hồ sơ.

        `bo_qua_khi_dang_nhap=True`: KHÔNG đóng nếu hồ sơ đang có luồng đăng nhập
        chạy dở. Dùng cho các việc chỉ muốn nhả RAM (tạo ảnh/video Flow) — nhả
        muộn 5 phút theo hạn nhàn rỗi thì chỉ tốn RAM, còn đóng sai lúc thì làm
        chết cả lượt đăng nhập của việc khác.

        `cho_toi_da`: giống `get()` — số giây tối đa chờ tới lượt, hết giờ thì ném
        `HoSoDangBan`. Mặc định None = chờ vô hạn, giữ nguyên hành vi cũ.

        VÌ SAO CẦN: hàm này chờ khoá hồ sơ y như `get()`, nên nó cũng treo y như
        `get()` — chỉ khác là nó bị gọi ở chỗ KHÔNG ai đặt hạn. Đo thật 09/08/2026
        (nguoi.a@example.com): `start_auto_login` gọi nó trong lúc một lượt onboard
        ChatGPT đang giữ hồ sơ, handler HTTP `/v1/session/auto-login-saved` nằm im
        và KHÔNG BAO GIỜ trả lời — access log của solver không có nổi một dòng cho
        yêu cầu đó. Bên gọi hết hạn 30 giây rồi báo "Google chặn", trong khi trình
        duyệt còn chưa mở.
        """
        if self.is_manual(profile) and not user_requested:
            return False
        if bo_qua_khi_dang_nhap and self.dang_dang_nhap(profile):
            logger.info("close_profile BỎ QUA profile=%s — đang có luồng đăng nhập", profile)
            return False
        lock = await self._lock_for(profile)
        if cho_toi_da is None:
            await lock.acquire()
        else:
            try:
                await asyncio.wait_for(lock.acquire(), timeout=cho_toi_da)
            except asyncio.TimeoutError:
                logger.info("close_profile: hồ sơ %s bận quá %.0fs — bỏ lượt đóng",
                            profile, cho_toi_da)
                raise HoSoDangBan(profile, cho_toi_da) from None
        try:
            # Recheck after waiting: the user may have opened this workspace.
            if self.is_manual(profile) and not user_requested:
                return False
            if bo_qua_khi_dang_nhap and self.dang_dang_nhap(profile):
                return False
            self._manual_profiles.discard(profile)
            if profile not in self._contexts:
                return False
            await self._evict(profile)
            return True
        finally:
            lock.release()

    def is_loaded(self, profile: str) -> bool:
        return profile in self._contexts

    def get_cached(self, profile: str) -> BrowserContext | None:
        entry = self._contexts.get(profile)
        return entry.ctx if entry else None

    @asynccontextmanager
    async def page(self, profile: str = "default", headless: bool = True) -> AsyncIterator:
        await self.start()
        lock = await self._lock_for(profile)
        # Fast Failover: if the profile is already busy, refuse immediately
        # with HTTP 429 so the upstream chatgpt2api router rotates to the
        # next account (web_proxy.AccountBusyError → next profile in loop).
        # Queuing on a single account just stacks latency.
        #
        # ĐANG ĐĂNG NHẬP cũng là BẬN, dù khoá hồ sơ đang rảnh: `auto_login` gọi
        # `get()` một lần rồi NHẢ KHOÁ, và giữ trình duyệt suốt 420 giây. Chỗ này
        # nhìn thấy khoá rảnh nên vô tư mở chồng lên — khác chế độ headless thì
        # đóng luôn trình duyệt đăng nhập dở dang, cùng chế độ thì hai Chrome
        # chung một user-data-dir.
        #
        # Đo thật 24/08/2026 (google-nguoi-b): lượt đăng nhập headful chạy từ
        # 15:56:40 (đang ở màn thử thách reCAPTCHA, chờ người gõ trên noVNC);
        # 16:00:01 một cú bấm "Tái dùng" trên giao diện — tức
        # get-or-create-project, headless — mở tiếp trên đúng hồ sơ đó; lượt đăng
        # nhập kết thúc `state=failed` lúc 16:03:48.
        #
        # 429 là câu trả lời ĐÚNG chứ không phải lỗi: `_flow_session_trang_thai`
        # đọc 429 thành 'ban' (bận) chứ không phải 'mất phiên', nên không kéo
        # theo một lượt khôi phục oan.
        if lock.locked() or self.dang_dang_nhap(profile) or self.is_manual(profile):
            from fastapi import HTTPException
            ly_do = "đang có luồng đăng nhập" if self.dang_dang_nhap(profile) else "already busy"
            logger.info("fast-failover profile=%s %s → 429", profile, ly_do)
            raise HTTPException(status_code=429, detail="Account Busy")
        await lock.acquire()
        try:
            if self.dang_dang_nhap(profile) or self.is_manual(profile):
                from fastapi import HTTPException
                raise HTTPException(status_code=429, detail="Account Busy")
            entry = self._contexts.get(profile)
            if entry is not None:
                if entry.headless != headless or not await self._is_alive(entry.ctx):
                    await self._evict(profile)
                    entry = None
            if entry is None:
                async with self._cho_mo(profile):
                    ctx, p = await self._open_context(profile, headless=headless)
                    try:
                        _attach_model_tracker(p, profile)
                        entry = _PoolEntry(ctx=ctx, page=p, headless=headless, last_used=time.time())
                        self._contexts[profile] = entry
                    except BaseException:
                        await asyncio.shield(self._bat_dau_dong(profile, ctx))
                        raise
                
            entry.last_used = time.time()
            try:
                yield entry.page
            finally:
                entry.last_used = time.time()
        finally:
            lock.release()


def _attach_model_tracker(page, profile: str) -> None:
    """Subscribe to network responses on `page` and pipe the bodies of
    Gemini Web / ChatGPT Web RPC frames through the passive model
    tracker. New model names ("Nano Banana 3", "Lyria 2", ...) get
    learned the first time the user's account actually uses them, so
    the /v1/models catalogue keeps up with upstream renames without
    code edits.

    Best-effort: any failure inside the handler is swallowed so a
    misbehaving response can't break the chat / image / music flows
    we're sharing the page with.
    """
    try:
        from .solvers.model_tracker import extract_gemini_models, record
    except Exception:
        return

    async def _handler(response):
        try:
            url = response.url
            if "BardChatUi" in url or "/_/BardChatUi" in url or "gemini.google.com" in url:
                provider = "gemini_web"
            else:
                return
            # Only inspect text-like content — image binaries are noise.
            ct = (response.headers.get("content-type") or "").lower()
            if "json" not in ct and "javascript" not in ct and "text" not in ct:
                return
            try:
                body = await response.text()
            except Exception:
                return
            for name in extract_gemini_models(body):
                record(provider, profile, name)
        except Exception:
            pass

    try:
        page.on("response", _handler)
    except Exception as exc:
        logger.debug("model tracker hook failed: %s", exc)


pool = BrowserPool()
