# NGUỒN: web2api (mã nội bộ, không thuộc nguồn c2a)
"""Đăng nhập meta.ai bằng email, mật khẩu và mã xác minh của tài khoản Meta, trong trình duyệt thật.

meta.ai chuyển sang auth.meta.com để đăng nhập. Biết đang ở bước nào bằng thuộc tính của ô đang hiện, không bằng chữ trên trang.
Gặp bước không nhận ra (tạo tài khoản, kiểm tra tài khoản, xác minh người thật) thì giữ trang lại cho người làm rồi tự nhận phiên.
Đăng nhập xong được xác nhận bằng cookie phiên ``ecto_1_sess`` của meta.ai. Mọi yêu cầu chat và ảnh của trang dùng một khoá riêng nằm trong
trang chủ sau khi đăng nhập, nên lượt đăng nhập nào cũng đọc luôn khoá đó.
"""

from __future__ import annotations

import asyncio
import logging
import re
import time
from typing import Optional

import pyotp

from .browser_pool import ma_loi_ban, pool
from .muse_web_login import MuseWebLoginSession, _hien, _ket, _thanh_dict, khoa_ho_so

logger = logging.getLogger(__name__)

_NHA = "https://www.meta.ai/"
_PHIEN = "ecto_1_sess"
_CHO_NGUOI_GIAY = 540.0
_TOI_DA_BUOC = 10

_O_EMAIL = 'input[autocomplete~="username"], input[type="email"], input[name="email"]'
_O_MAT_KHAU = 'input[type="password"]'
_O_MA = 'input[autocomplete="one-time-code"]'
# Trang gửi mã về email không ghi thuộc tính của ô mã (đo 23/12/2026): sau bước email, ô chữ duy nhất còn lại là ô mã.
_O_CHU = 'input:not([type="hidden"]):not([type="checkbox"]):not([type="radio"]):not([type="submit"]):not([type="button"]):visible'

_sessions: dict[str, MuseWebLoginSession] = {}
_tasks: dict[str, asyncio.Task] = {}
_khoa: dict[str, str] = {}
_KHOA = re.compile(r'accessToken\\*"\s*:\s*\\*"(ecto1:[\w.~+/=:-]{40,4000})')


def get_session(profile: str) -> Optional[MuseWebLoginSession]:
    return _sessions.get(profile)


def submit_2fa_code(profile: str, code: str) -> bool:
    session = _sessions.get(profile)
    if not session or session.state != "need_code":
        return False
    session.pending_code = code.strip()
    session.message = "Đã nhận mã, đang gửi..."
    return True


async def doc_phien(profile: str) -> dict:
    """Cookie và khoá truy cập của lượt đăng nhập gần nhất. Rỗng khi chưa có lượt nào xong."""
    khoa, ck = _khoa.get(profile), _thanh_dict(await pool.read_cookies(profile, _NHA))
    return {"cookies": ck, "access_token": khoa} if khoa and _PHIEN in ck else {}


async def _doc_khoa(page) -> str:
    """Khoá truy cập ghi trong trang chủ của người đã đăng nhập."""
    for _ in range(3):
        await page.goto(_NHA, wait_until="domcontentloaded", timeout=45_000)
        await asyncio.sleep(3.0)
        if m := _KHOA.search(await page.content()):
            return m[1]
    return ""


async def _da_vao(ctx) -> bool:
    return any(c["name"] == _PHIEN and c.get("value") for c in await ctx.cookies(_NHA))


async def _o_dang_hien(page, da_gui_email: bool = False) -> str:
    for ten, chon in (("ma", _O_MA), ("mat_khau", _O_MAT_KHAU), ("email", _O_EMAIL)):
        if await _hien(page, chon):
            return ten
    if da_gui_email and await page.locator(_O_CHU).count() == 1:
        return "ma"
    return ""


async def _cho(ctx, page, khac: str = "", giay: float = 20.0) -> str:
    """Chờ trang sang ô khác với ``khac``. ``"xong"`` = đã vào, ``""`` = trang không hiện ô nào nhận ra."""
    han, thay = time.time() + giay, ""
    while time.time() < han:
        if await _da_vao(ctx):
            return "xong"
        try:
            thay = await _o_dang_hien(page, bool(khac))
        except Exception:
            thay = ""  # trang đang chuyển
        if thay and thay != khac:
            return thay
        await asyncio.sleep(0.7)
    return thay


async def _gui(page, chon: str, gia_tri: str) -> None:
    o = page.locator(chon).first
    await o.fill(gia_tri, timeout=10_000)
    await asyncio.sleep(0.8)
    # Ô mã có thể tự gửi khi đủ số.
    if await _hien(page, chon) and await o.is_enabled():
        await o.press("Enter", timeout=5_000)


async def _cho_ma_nguoi_nhap(session: MuseWebLoginSession, ctx) -> str:
    session.pending_code = None
    session.state, session.message = "need_code", "Meta đã gửi mã xác minh, thường là về email. Nhập mã rồi bấm gửi."
    han = time.time() + _CHO_NGUOI_GIAY
    while time.time() < han and not session.pending_code and not await _da_vao(ctx):
        await asyncio.sleep(1.0)
    ma, session.pending_code = session.pending_code or "", None
    session.state = "running"
    return ma


async def _cho_nguoi_lam(session: MuseWebLoginSession, ctx, vi_sao: str) -> bool:
    _ket(session, "need_manual", vi_sao)
    han = time.time() + _CHO_NGUOI_GIAY
    while time.time() < han:
        if await _da_vao(ctx):
            return True
        await asyncio.sleep(3.0)
    return False


async def _qua_hop_thoai(page) -> bool:
    """Sau khi nhận mã, Meta hiện hộp thoại (đo 25/12/2026: «Lưu thông tin đăng nhập?») và chỉ ghi phiên khi hộp được trả lời.
    Bấm nút có CHỮ CÁI đầu tiên của hộp thoại — nút chính; nút đóng chỉ là biểu tượng (✕, svg). «Lưu» chỉ ghi vào hồ sơ
    trình duyệt riêng của tài khoản này (/data/profiles/<loại>-<email>), không tài khoản nào khác thấy."""
    hop = page.get_by_role("dialog").filter(visible=True)
    if not await hop.count():
        return False
    for nut in await hop.last.get_by_role("button").all():
        if await nut.is_visible() and any(c.isalpha() for c in await nut.inner_text()):
            await nut.click(timeout=5_000)
            return True
    return False


async def _mo_o_email(page) -> bool:
    """auth.meta.com hiện ba cách: Facebook, Instagram, rồi email. Cách email là nút cuối trong ba nút đó."""
    if await _o_dang_hien(page):
        return True
    for ten in ("Dùng email hoặc số di động", "Use email or mobile number", "Use mobile number or email", "Continue with email"):
        nut = page.get_by_text(ten, exact=True)
        if await nut.count():
            await nut.first.click(timeout=5_000)
            return True
    return False


async def _dang_nhap(session: MuseWebLoginSession, ctx, page, password: str) -> bool:
    await page.goto(_NHA, wait_until="domcontentloaded", timeout=45_000)
    await asyncio.sleep(4.0)
    if await _da_vao(ctx):
        return True
    session.message = "Mở trang đăng nhập của Meta..."
    await page.goto(_NHA + "api/oidc/start", wait_until="domcontentloaded", timeout=45_000)
    await asyncio.sleep(3.0)
    if not await _mo_o_email(page):
        return await _cho_nguoi_lam(session, ctx, "Trang đăng nhập của Meta không có lối nhập email. Mở màn hình trình duyệt để làm bước này.")
    truoc, da_qua_hop = "", 0
    for _ in range(_TOI_DA_BUOC):
        buoc = await _cho(ctx, page, truoc)
        logger.info("meta_ai_login: bước=%s ở %s", buoc or "không rõ", (page.url or "").split("?")[0])
        if buoc == "xong":
            return True
        if (not buoc or buoc == truoc) and da_qua_hop < 2 and await _qua_hop_thoai(page):
            da_qua_hop += 1
            logger.info("meta_ai_login: đã trả lời hộp thoại sau bước %s", truoc or "không rõ")
            continue
        if not buoc or buoc == truoc:
            # Trang vẫn hiện đúng ô vừa điền mới là bị từ chối; hết ô thì là bước khác, như chọn một trong nhiều tài khoản Meta.
            vi_sao = {"mat_khau": "Meta không nhận mật khẩu này.", "ma": "Meta không nhận mã vừa nhập."}.get(
                buoc, "Meta đang đòi một bước cần bạn chọn, ví dụ chọn tài khoản.")
            return await _cho_nguoi_lam(session, ctx, vi_sao + " Mở màn hình trình duyệt để xem và làm tiếp; xong là tự nhận.")
        if buoc == "email":
            session.message = "Nhập email..."
            await _gui(page, _O_EMAIL, session.email)
        elif buoc == "mat_khau":
            if not password:
                return await _cho_nguoi_lam(session, ctx, "Tài khoản chưa lưu mật khẩu. Mở màn hình trình duyệt để tự nhập.")
            session.message = "Nhập mật khẩu..."
            await _gui(page, _O_MAT_KHAU, password)
        else:
            hat_giong = (session.totp_secret or "").replace(" ", "")
            ma = pyotp.TOTP(hat_giong).now() if hat_giong else await _cho_ma_nguoi_nhap(session, ctx)
            if not ma:
                return await _da_vao(ctx)
            await _gui(page, _O_MA if await _hien(page, _O_MA) else _O_CHU, ma)
        truoc = buoc
    return False


async def start_meta_ai_login(profile: str, email: str, password: str = "", totp_secret: str = "",
                              novnc_url: str = "") -> MuseWebLoginSession:
    """Chạy nền một lượt đăng nhập meta.ai."""
    cu = _tasks.pop(profile, None)
    if cu and not cu.done():
        cu.cancel()
    session = MuseWebLoginSession(profile=profile, email=email, state="starting", message="Khởi tạo Chrome",
                                  totp_secret=totp_secret, novnc_url=novnc_url)
    _sessions[profile] = session
    _tasks[profile] = asyncio.create_task(_chay(session, password))
    return session


async def _chay(session: MuseWebLoginSession, password: str) -> None:
    async with khoa_ho_so(session.profile):
        await _chay_mot_minh(session, password)


async def _chay_mot_minh(session: MuseWebLoginSession, password: str) -> None:
    pool.dau_dang_nhap(session.profile)
    try:
        session.state = "running"
        ctx = await pool.get(profile=session.profile, headless=False, force_recreate=True)
        page = ctx.pages[0] if ctx.pages else await ctx.new_page()
        if await _dang_nhap(session, ctx, page, password):
            await asyncio.sleep(3.0)  # trang ghi nốt cookie sau khi quay về
            _khoa[session.profile] = khoa = await _doc_khoa(page)
            session.cookies = _thanh_dict(await ctx.cookies(_NHA))
            if khoa:
                session.state, session.message, session.error = "success", "Đăng nhập Meta AI thành công", None
                session.completed_at = time.time()
            else:
                _ket(session, "failed", "Đã vào meta.ai nhưng trang chủ không có khoá truy cập, không gửi được câu hỏi.")
        elif session.state != "failed":
            _ket(session, "failed", "Chưa đăng nhập được Meta AI: " + session.message)
    except asyncio.CancelledError:
        _ket(session, "failed", "Bị huỷ (có yêu cầu đăng nhập mới)")
        raise
    except Exception as exc:
        # Lỗi của Playwright chép lại cả giá trị vừa gõ, nên chỉ giữ tên loại lỗi.
        logger.error("meta_ai_login hỏng, hồ sơ=%s, lỗi=%s", session.profile, type(exc).__name__)
        _ket(session, "failed", f"Trình duyệt gặp lỗi khi đăng nhập ({type(exc).__name__})")
        session.error_code = ma_loi_ban(exc)
    finally:
        pool.xong_dang_nhap(session.profile)
    try:
        await pool.close_profile(session.profile, bo_qua_khi_dang_nhap=True)
    except Exception:
        logger.debug("meta_ai_login: bỏ qua bước đóng hồ sơ", exc_info=True)
