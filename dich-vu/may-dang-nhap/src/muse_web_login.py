# NGUỒN: web2api (mã nội bộ, không thuộc nguồn c2a)
"""Đăng nhập muse.ai bằng email, mật khẩu và mã xác minh (tài khoản Meta), chạy trong trình duyệt thật.

Trang tự mã hoá mật khẩu rồi mới gửi, nên phải gõ vào chính trang, không gọi thẳng API đăng nhập của muse.ai.

Biết đang ở bước nào bằng hai thứ không phụ thuộc ngôn ngữ của trang:
  - phản hồi JSON của ``/api/auth/native/*``: ``registration_state`` khi được, ``type`` khi hỏng;
  - thuộc tính ``autocomplete`` của ô đang hiện: ``username``, ``current-password``, ``one-time-code``.

Dừng chờ người khi trang đòi kiểm tra tài khoản, hoặc khi bước tiếp theo là TẠO tài khoản mới: email chưa có tài
khoản Meta thì không tự lập tài khoản thay chủ. Đăng nhập xong được xác nhận bằng ``/api/session``, không bằng tên cookie.
"""

from __future__ import annotations

import asyncio
import logging
import re
import time
from dataclasses import dataclass, field
from typing import Any, Optional

import pyotp

from .auto_login import LoginSession
from .browser_pool import ma_loi_ban, pool

logger = logging.getLogger(__name__)

_NHA = "https://muse.ai/"
_API_DANG_NHAP = "/api/auth/native/"
_CHO_MA_GIAY = 300.0
_CHO_BUOC_GIAY = 25.0
_TOI_DA_BUOC = 8

_O_LIEN_HE = 'input[autocomplete~="username"]'
_O_MAT_KHAU = 'input[autocomplete="current-password"]'
_O_MA = 'input[autocomplete="one-time-code"]'


@dataclass
class MuseWebLoginSession(LoginSession):
    cookies: dict = field(default_factory=dict)
    novnc_url: str = ""

    def to_dict(self) -> dict:
        base = super().to_dict()
        base["cookie_names"] = sorted(self.cookies)
        base["has_session"] = bool(self.cookies)
        base["novnc_url"] = self.novnc_url
        return base


_sessions: dict[str, MuseWebLoginSession] = {}
_tasks: dict[str, asyncio.Task] = {}
_khoa: dict[str, asyncio.Lock] = {}


def get_session(profile: str) -> Optional[MuseWebLoginSession]:
    return _sessions.get(profile)


def submit_2fa_code(profile: str, code: str) -> bool:
    session = _sessions.get(profile)
    if not session or session.state != "need_code":
        return False
    session.pending_code = code.strip()
    session.message = "Đã nhận mã, đang gửi..."
    return True


def _thanh_dict(cookies: list[dict]) -> dict[str, str]:
    return {str(c["name"]): str(c["value"]) for c in cookies if c.get("name") and c.get("value")}


async def doc_cookie_phien(profile: str) -> dict[str, str]:
    """Cookie muse.ai của hồ sơ, đọc từ đĩa nên trình duyệt không cần đang mở."""
    return _thanh_dict(await pool.read_cookies(profile, _NHA))


class _TheoDoi:
    """Giữ phản hồi mới nhất của API đăng nhập trên trang."""

    def __init__(self, page):
        self.moi = asyncio.Event()
        self.san_sang = asyncio.Event()
        self.ok = True
        self.du_lieu: dict[str, Any] = {}
        page.on("response", self._nhan)

    async def _nhan(self, resp) -> None:
        # «aymh-cards» chỉ hỏi các tài khoản từng dùng để vẽ thẻ gợi ý, hỏng cũng không ảnh hưởng đăng nhập.
        duong = resp.url.removeprefix(_NHA.rstrip("/")).split("?")[0]
        if not duong.startswith(_API_DANG_NHAP) or duong.endswith("/aymh-cards"):
            return
        # Phần tương tác của trang đã chạy thì trang mới gọi API này.
        self.san_sang.set()
        try:
            d = await resp.json()
        except Exception:
            d = {}
        d = d if isinstance(d, dict) else {}
        if resp.ok and "registration_state" not in d and "redirect_to" not in d:
            return
        self.ok, self.du_lieu = resp.ok, d
        self.moi.set()


async def _hien(page, chon: str) -> bool:
    loc = page.locator(chon).first
    return await loc.count() > 0 and await loc.is_visible()


async def _da_vao(page) -> bool:
    """Máy chủ muse.ai nhận phiên này hay chưa."""
    try:
        return bool(await page.evaluate("async () => (await fetch('/api/session')).ok"))
    except Exception:
        return False  # trang đang chuyển hướng


async def _gui_o(page, theo_doi: _TheoDoi, chon: str, gia_tri: str) -> None:
    o = page.locator(chon).first
    theo_doi.moi.clear()
    for _ in range(5):
        await o.fill(gia_tri, timeout=10_000)
        # Ô mã 6 số có thể tự gửi ngay khi đủ số; khi đó ô bị khoá hoặc biến mất, không bấm thêm.
        await asyncio.sleep(1.0)
        # Trang dựng lại ô thì chữ vừa gõ mất; gửi đi là gửi ô trống.
        if theo_doi.moi.is_set() or not await _hien(page, chon) or await o.input_value() == gia_tri:
            break
    if not theo_doi.moi.is_set() and await _hien(page, chon) and await o.is_enabled():
        await o.press("Enter", timeout=5_000)


async def _doi_sang_mat_khau(page) -> bool:
    """Bước nhập mã có nút «dùng mật khẩu» nằm ngay sau form. Chỉ tính là được khi ô mật khẩu hiện ra."""
    nut = page.locator(f"xpath=(//input[@autocomplete='one-time-code']/ancestor::form)[1]/following::button[@type='button'][1]")
    if await nut.count() == 0:
        return False
    await nut.first.click(timeout=5_000)
    for _ in range(10):
        if await _hien(page, _O_MAT_KHAU):
            return True
        await asyncio.sleep(0.5)
    return False


async def _chon_totp(page, theo_doi: _TheoDoi) -> bool:
    """Tài khoản có nhiều cách xác minh thì chọn ứng dụng tạo mã, theo nhãn máy chủ gửi kèm loại TOTP."""
    if await _hien(page, _O_MA):
        return True
    cach = theo_doi.du_lieu.get("two_factor_methods")
    nhan = next((m.get("label") for m in cach if isinstance(m, dict) and m.get("method_type") == "TOTP"), None) \
        if isinstance(cach, list) else None
    if not nhan:
        return False
    await page.get_by_text(str(nhan), exact=True).first.click(timeout=5_000)
    await page.locator("form button[type=submit]").first.click(timeout=5_000)
    for _ in range(10):
        if await _hien(page, _O_MA):
            return True
        await asyncio.sleep(0.5)
    return False


async def _cho_ma_nguoi_nhap(session: MuseWebLoginSession, page, theo_doi: _TheoDoi, loi_nhan: str) -> Optional[str]:
    """Mã người nhập ở giao diện, ``""`` khi hết hạn, ``None`` khi người đã tự nhập thẳng trên màn hình trình duyệt."""
    session.pending_code = None
    theo_doi.moi.clear()
    session.state, session.message = "need_code", loi_nhan
    han = time.time() + _CHO_MA_GIAY
    while time.time() < han and not session.pending_code:
        await asyncio.sleep(1.0)
        if not session.pending_code and (theo_doi.moi.is_set() or await _da_vao(page)):
            session.state = "running"
            return None
    ma, session.pending_code = session.pending_code or "", None
    session.state = "running"
    return ma


def _ket(session: MuseWebLoginSession, state: str, loi: str) -> None:
    session.state = state
    session.message = loi
    if state == "failed":
        session.error = loi
        session.completed_at = time.time()


async def _cho_buoc(page, theo_doi: _TheoDoi) -> bool:
    """Chờ trang trả lời bước vừa gửi. Trả True nếu đã vào được tài khoản."""
    han = time.time() + _CHO_BUOC_GIAY
    while time.time() < han:
        if theo_doi.moi.is_set():
            break
        if await _da_vao(page):
            return True
        await asyncio.sleep(1.0)
    return await _da_vao(page)


async def _dang_nhap(session: MuseWebLoginSession, page, password: str) -> bool:
    """Đi từng bước cho tới khi vào được tài khoản. Trả False khi đã ghi trạng thái dừng vào ``session``."""
    theo_doi = _TheoDoi(page)
    await page.goto(_NHA, wait_until="domcontentloaded", timeout=45_000)
    if await _da_vao(page):
        return True
    try:
        await page.locator(_O_LIEN_HE).first.wait_for(state="visible", timeout=20_000)
    except Exception:
        _ket(session, "need_manual", "muse.ai không hiện ô nhập email. Mở màn hình trình duyệt để xem trang đang đòi gì.")
        return False
    try:
        await asyncio.wait_for(theo_doi.san_sang.wait(), 15.0)
    except asyncio.TimeoutError:
        logger.info("muse_web_login: trang không báo sẵn sàng, cứ thử điền")
    session.message = "Nhập email..."
    await _gui_o(page, theo_doi, _O_LIEN_HE, session.email)

    for _ in range(_TOI_DA_BUOC):
        if await _cho_buoc(page, theo_doi):
            return True
        if not theo_doi.moi.is_set():
            _ket(session, "need_manual", "muse.ai không trả lời bước vừa gửi. Mở màn hình trình duyệt để xem trang.")
            return False
        await asyncio.sleep(0.8)  # để trang vẽ xong bước mới
        d = theo_doi.du_lieu
        if not theo_doi.ok:
            loai = re.sub(r"[^A-Za-z0-9_-]", "", str(d.get("type") or ""))[:48] or "khong_ro"
            if "checkpoint_url" in d:
                _ket(session, "need_manual", "Meta đòi kiểm tra tài khoản này. Mở màn hình trình duyệt để làm bước đó rồi thử lại.")
            else:
                _ket(session, "failed", f"muse.ai từ chối đăng nhập ({loai})")
            return False

        buoc = str(d.get("registration_state") or "")
        if buoc in ("otp_sent", "password_required"):
            co_mat_khau = password and (
                await _hien(page, _O_MAT_KHAU)
                or (d.get("password_login_available") is not False and await _doi_sang_mat_khau(page)))
            if co_mat_khau:
                session.message = "Nhập mật khẩu..."
                await _gui_o(page, theo_doi, _O_MAT_KHAU, password)
                continue
            ma = await _cho_ma_nguoi_nhap(session, page, theo_doi, "muse.ai đã gửi mã xác nhận về email hoặc điện thoại — nhập mã rồi bấm gửi.")
        elif buoc == "two_factor_required":
            hat_giong = (session.totp_secret or "").replace(" ", "")
            if hat_giong and await _chon_totp(page, theo_doi):
                session.message = "Nhập mã xác minh 2 bước..."
                ma = pyotp.TOTP(hat_giong).now()
            elif await _hien(page, _O_MA):
                ma = await _cho_ma_nguoi_nhap(session, page, theo_doi, "Tài khoản Meta bật xác minh 2 bước — nhập mã rồi bấm gửi.")
            else:
                _ket(session, "need_manual", "Tài khoản Meta đòi chọn cách xác minh 2 bước. Mở màn hình trình duyệt để chọn.")
                return False
        else:
            _ket(session, "need_manual", "Email này chưa có tài khoản Muse, hoặc trang đòi thêm thông tin "
                                         "để tạo tài khoản. Mở màn hình trình duyệt để tự làm bước này.")
            return False
        if ma is None:
            continue  # trang đã trả lời bước người vừa làm: đọc tiếp như thường
        if not ma:
            _ket(session, "failed", "Hết hạn chờ nhập mã xác nhận")
            return False
        await _gui_o(page, theo_doi, _O_MA, ma)
    _ket(session, "failed", "muse.ai lặp lại các bước đăng nhập mà chưa cho vào")
    return False


async def start_muse_web_login(profile: str, email: str, password: str = "", totp_secret: str = "",
                               novnc_url: str = "") -> MuseWebLoginSession:
    """Chạy nền một lượt đăng nhập muse.ai."""
    cu = _tasks.pop(profile, None)
    if cu and not cu.done():
        cu.cancel()
    session = MuseWebLoginSession(profile=profile, email=email, state="starting", message="Khởi tạo Chrome",
                                  totp_secret=totp_secret, novnc_url=novnc_url)
    _sessions[profile] = session
    _tasks[profile] = asyncio.create_task(_chay(session, password))
    return session


def khoa_ho_so(profile: str) -> asyncio.Lock:
    """muse.ai và meta.ai dùng chung hồ sơ của một tài khoản Meta: mỗi lúc chỉ một nơi được mở trình duyệt."""
    return _khoa.setdefault(profile, asyncio.Lock())


async def _chay(session: MuseWebLoginSession, password: str) -> None:
    async with khoa_ho_so(session.profile):
        await _chay_mot_minh(session, password)


async def _chay_mot_minh(session: MuseWebLoginSession, password: str) -> None:
    pool.dau_dang_nhap(session.profile)
    try:
        session.state = "running"
        ctx = await pool.get(profile=session.profile, headless=False, force_recreate=True)
        page = ctx.pages[0] if ctx.pages else await ctx.new_page()
        if await _dang_nhap(session, page, password):
            session.cookies = _thanh_dict(await ctx.cookies(_NHA))
            session.state, session.message = "success", "Đăng nhập Muse thành công"
            session.completed_at = time.time()
    except asyncio.CancelledError:
        _ket(session, "failed", "Bị huỷ (có yêu cầu đăng nhập mới)")
        raise
    except Exception as exc:
        # Lỗi của Playwright chép lại cả giá trị vừa gõ, nên chỉ giữ tên loại lỗi.
        logger.error("muse_web_login hỏng, hồ sơ=%s, lỗi=%s", session.profile, type(exc).__name__)
        _ket(session, "failed", f"Trình duyệt gặp lỗi khi đăng nhập ({type(exc).__name__})")
        session.error_code = ma_loi_ban(exc)
    finally:
        pool.xong_dang_nhap(session.profile)
    # «need_manual» thì giữ cửa sổ lại cho người xử lý.
    if session.state in ("success", "failed", "need_human"):
        try:
            await pool.close_profile(session.profile, bo_qua_khi_dang_nhap=True)
        except Exception:
            logger.debug("muse_web_login: bỏ qua bước đóng hồ sơ", exc_info=True)
