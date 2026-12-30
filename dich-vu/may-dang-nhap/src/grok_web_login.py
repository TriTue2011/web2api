# NGUỒN: TriTue2011/chatgpt2api@d879b034fa21 — captcha-solver/src/grok_web_login.py (chép từ c2a, KHÔNG viết lại; đã thay danh tính thật của nhà bằng ví dụ). Chỗ chỉnh cho web2api đánh dấu «# W2A:».
"""Đăng nhập Grok Web (grok.com) — bản PHỤ THUỘC MỘT CÚ TÍCH TAY.

Khác hẳn `claude_web_login.py` ở đúng một điểm, và điểm ấy do ĐO chứ không do
chọn: **không tự qua được Cloudflare của grok.com**. Số đo 20/09/2026:

    turnstile: KHÔNG click được ô xác minh (cả 3 cách)
    grok_do  : Cloudflare challenge CHƯA qua sau 60s
    nút thấy được trên trang: "Cloudflare", "Quyền riêng tư"

Tức chưa tới được màn đăng nhập, nên cả hai đường (tài khoản Google và
email/mật khẩu) đều chưa có gì để bấm. Thử lại với hồ sơ đã có sẵn
`cf_clearance` cũng vẫn bị chặn, và cookie `cf_chl_rc_ni` cho thấy Cloudflare
đang hạn chế phát thử thách cho trình duyệt này.

Nên module này KHÔNG giả vờ tự lo được. Nó chia việc làm hai nửa rạch ròi:

  - Nửa CHỈ NGƯỜI LÀM ĐƯỢC: tích ô "Xác minh bạn là con người". Gặp cảnh ấy thì
    trạng thái là ``need_manual`` kèm đường noVNC, chứ không quay vòng thử lại
    cho hết giờ rồi báo "thất bại" — báo thế là đổ lỗi nhầm chỗ và giấu mất
    việc thật sự cần làm.
  - Nửa TỰ LÀM ĐƯỢC: sau khi cửa đã thông, bấm "Sign in with Google" (dùng lại
    hồ sơ Google sẵn có, không phải nhập lại 2FA) hoặc điền thẳng email/mật
    khẩu, rồi đọc cookie phiên ra cho `api/grok.py` dùng.

W2A: người tích xong thì lượt này tự chạy tiếp, không phải gọi lại onboard. Đã đăng nhập hay chưa thì xét cả ô soạn
tin lẫn cookie ``sso``: grok.com cho khách lạ gõ thử, chỉ nhìn ô soạn tin là báo thành công giả.
"""

from __future__ import annotations

import asyncio
import logging
import time
from dataclasses import dataclass, field
from typing import Any, Optional

from .auto_login import (
    LoginSession,
    click_google_oauth_consent,
    do_google_login_steps,
    tren_accounts,
)
from . import chan_doan
from .browser_pool import ma_loi_ban, pool
from .nut_gui import bam_nut_gui  # W2A: gửi bằng nút của chính ô vừa điền

logger = logging.getLogger(__name__)

_GROK_HOME = "https://grok.com/"
_GROK_LOGIN = "https://grok.com/?showLogin=true"

#: W2A: chờ người tích ô xác minh trong màn hình xem, rồi tự làm tiếp. Ngắn hơn hạn đóng cửa sổ của `browser_pool`.
CHO_NGUOI_GIAY = 540
NHIP_CHO_NGUOI_GIAY = 3.0
LOI_NHAN_TICH = (
    "Trang đòi xác minh là người thật. Mở màn hình trình duyệt, tích ô xác minh rồi để yên: máy tự làm tiếp."
)

# Cookie do Cloudflare đặt — không phải bằng chứng đăng nhập.
_CF_PREFIX = "cf_"

# Nút "đăng nhập bằng Google" trên màn đăng nhập của Grok.
_GOOGLE_BTN_SELECTORS = (
    'button[data-provider="google"]',
    'button:has-text("Sign in with Google")',
    'button:has-text("Continue with Google")',
    'button:has-text("Đăng nhập bằng Google")',
    'button:has-text("Tiếp tục với Google")',
    'a[href*="accounts.google.com"]',
    'div[role="button"]:has-text("Google")',
)


@dataclass
class GrokWebLoginSession(LoginSession):
    """Giữ cookie phiên của grok.com khi đăng nhập xong."""

    cookies: dict = field(default_factory=dict)
    novnc_url: str = ""
    #: W2A: NV300 — cách đăng nhập của TÀI KHOẢN: "email" | "google" | "" (không nói:
    #: giữ cách cũ, Google nếu thấy nút). Cách đã nói thì KHÔNG đổi sang cách khác.
    method: str = ""
    #: W2A: trang của accounts.x.ai để cho phép Grok CLI dùng tài khoản. Có thì không mở grok.com.
    lien_ket_url: str = ""

    def to_dict(self) -> dict:
        base = super().to_dict()
        base["cookie_names"] = sorted(self.cookies)
        base["has_session"] = bool(self.cookies)
        base["novnc_url"] = self.novnc_url
        return base


_sessions: dict[str, GrokWebLoginSession] = {}
_tasks: dict[str, asyncio.Task] = {}


def get_session(profile: str) -> Optional[GrokWebLoginSession]:
    return _sessions.get(profile)


def submit_2fa_code(profile: str, code: str) -> bool:
    session = _sessions.get(profile)
    if not session or session.state != "need_code":
        return False
    session.pending_code = code.strip()
    session.message = "Đã nhận mã, đang submit..."
    return True


async def doc_cookie_phien(profile: str) -> dict[str, str]:
    """Cookie grok.com đọc từ hồ sơ trên đĩa, trình duyệt không cần đang mở.

    Giữ ``sso`` và ``cf_clearance`` / ``__cf_bm``. Đo 01/10/2026: websocket
    ``/ws/mgw/`` chỉ chấp nhận khi có clearance của đúng máy này. Vẫn bỏ
    ``cf_chl_*`` — đó là dấu Cloudflare đang hạn chế trình duyệt, không phải phiên.
    """
    try:
        cookies = await pool.read_cookies(profile, _GROK_HOME)
    except Exception:
        logger.debug("grok_login: không đọc được cookie hồ sơ %s", profile, exc_info=True)
        return {}
    giu_cf = {"cf_clearance", "__cf_bm"}
    out: dict[str, str] = {}
    for c in cookies:
        name = str(c.get("name") or "")
        value = c.get("value")
        if not name or not value:
            continue
        if name.startswith(_CF_PREFIX) and name not in giu_cf:
            continue
        out[name] = str(value)
    return out


async def _nhin_trang(page) -> dict[str, Any]:
    """Trang đang ở tình trạng nào — nhìn DOM, không suy từ tên cookie.

    Ba tình trạng phân biệt được và dẫn tới ba việc khác hẳn nhau:
      chan     → Cloudflare đang chặn, cần một cú tích tay;
      dang_nhap→ đã vào được ứng dụng (có ô soạn tin);
      can_login→ cửa đã thông nhưng chưa đăng nhập.
    """
    try:
        return await page.evaluate(
            """() => {
                const chu = (document.body?.innerText || '');
                const chan = /xác minh bảo mật|just a moment|checking your browser|verify you are human/i.test(chu)
                    || /cf-chl|challenges\\.cloudflare\\.com/.test(document.documentElement.innerHTML.slice(0, 4000));
                const oSoan = !!document.querySelector('textarea, [contenteditable="true"]');
                const nutGoogle = [...document.querySelectorAll('button, a, div[role="button"]')]
                    .some((el) => el.offsetParent
                        && /google/i.test(el.innerText || el.getAttribute('aria-label') || ''));
                // NV300: ô email của form đăng nhập (nhận theo CẤU TRÚC: input email đang hiện).
                const oEmail = [...document.querySelectorAll(
                    'input[type="email"], input[name="email"], input[autocomplete="username"]')]
                    .some((el) => el.offsetParent);
                return { chan, oSoan, nutGoogle, oEmail, tieuDe: document.title.slice(0, 80) };
            }"""
        )
    except Exception:
        return {"chan": False, "oSoan": False, "nutGoogle": False, "oEmail": False, "tieuDe": ""}


async def _het_chan(trang: dict) -> bool:
    # Lúc đang chuyển trang thì mọi cờ đều tắt: phải thấy nội dung của Grok mới tính là qua.
    return not trang.get("chan") and any(trang.get(k) for k in ("oSoan", "nutGoogle", "oEmail"))


async def _phien_da_vao(session, trang: dict) -> bool:
    """Đã đăng nhập thật chưa. Grok cho khách lạ gõ thử nên có ô soạn tin chưa đủ: phải có cookie phiên ``sso``."""
    if not trang.get("oSoan") or trang.get("chan"):
        return False
    cookies = await doc_cookie_phien(session.profile)
    if not cookies.get("sso"):
        return False
    session.cookies = cookies
    return True


async def _cho_nguoi(session, page, loi_nhan: str, xong) -> dict | None:
    """Dừng cho NGƯỜI xử lý trong cửa sổ đang mở; ``xong(trang)`` đúng thì trả trang để làm tiếp, hết giờ thì None.

    Không bấm, không giải ô xác minh: chỉ nhìn trang xem người đã làm xong chưa.
    """
    session.state = "need_manual"
    session.message = loi_nhan
    logger.info("grok_login: chờ người xử lý, hồ sơ=%s", session.profile)
    pool.ghi_nhan_xem()
    for _ in range(int(CHO_NGUOI_GIAY / NHIP_CHO_NGUOI_GIAY)):
        await asyncio.sleep(NHIP_CHO_NGUOI_GIAY)
        trang = await _nhin_trang(page)
        if await xong(trang):
            session.state = "running"
            return trang
    return None


async def _bam_nut_google(page) -> bool:
    for sel in _GOOGLE_BTN_SELECTORS:
        try:
            loc = page.locator(sel).first
            if await loc.count() > 0 and await loc.is_visible():
                await loc.click(timeout=5_000)
                logger.info("grok_login: bấm nút Google qua %s", sel)
                chan_doan.ghi("bam", page=page, selector=sel, ket_qua="bam_duoc")
                return True
            chan_doan.ghi("bam", page=page, selector=sel, ket_qua="khong_thay")
        except Exception:
            chan_doan.ghi("bam", page=page, selector=sel, ket_qua="loi")
            continue
    try:
        return bool(await page.evaluate(
            """() => {
                for (const el of document.querySelectorAll('button, a, div[role="button"]')) {
                    if (!el.offsetParent) continue;
                    const t = (el.innerText || el.getAttribute('aria-label') || '').toLowerCase();
                    const h = el.getAttribute('href') || '';
                    if (t.includes('google') || h.includes('accounts.google.com')) { el.click(); return true; }
                }
                return false;
            }"""
        ))
    except Exception:
        return False


async def _dien_email_mat_khau(page, email: str, password: str) -> bool:
    """Đường đăng nhập thẳng: gõ email rồi mật khẩu vào đúng ô đang hiện.

    Grok chia hai bước (email trước, mật khẩu sau) nên phải điền rồi chờ, không
    gõ cả hai một lượt.
    """
    if not email or not password:
        return False
    try:
        o_email = page.locator('input[type="email"], input[name="email"], input[autocomplete="username"]').first
        if await o_email.count() > 0:
            await o_email.fill(email, timeout=8_000)
            await bam_nut_gui(page, o_email)
            await asyncio.sleep(3.0)
        o_mk = page.locator('input[type="password"]').first
        for _ in range(6):
            if await o_mk.count() > 0 and await o_mk.is_visible():
                break
            await asyncio.sleep(1.5)
        if await o_mk.count() == 0:
            return False
        await o_mk.fill(password, timeout=8_000)
        await bam_nut_gui(page, o_mk)
        await asyncio.sleep(4.0)
        return True
    except Exception:
        logger.debug("grok_login: điền email/mật khẩu không xong", exc_info=True)
        return False


async def start_grok_web_login(
    profile: str = "grok-web-default",
    email: str = "",
    password: str = "",
    totp_secret: str = "",
    prefer_method: str = "auth",
    novnc_url: str = "",
    method: str = "",
    lien_ket_url: str = "",
) -> GrokWebLoginSession:
    """Chạy nền một lượt đăng nhập Grok Web."""
    cu = _tasks.pop(profile, None)
    if cu and not cu.done():
        cu.cancel()

    session = GrokWebLoginSession(
        profile=profile,
        email=email,
        state="starting",
        message="Khởi tạo Chrome",
        totp_secret=totp_secret,
        prefer_method=prefer_method,
        novnc_url=novnc_url,
        method=str(method or "").strip().lower(),
        lien_ket_url=lien_ket_url,
    )
    _sessions[profile] = session
    _tasks[profile] = asyncio.create_task(_chay(session, password))
    return session


async def _chay(session: GrokWebLoginSession, password: str) -> None:
    pool.dau_dang_nhap(session.profile)
    try:
        await _chay_trong(session, password)
    finally:
        pool.xong_dang_nhap(session.profile)
    # Ở trạng thái «need_manual» thì CỐ Ý GIỮ cửa sổ: chủ máy sắp vào noVNC tích
    # ô xác minh, đóng đi là đóng đúng thứ họ cần. Chỉ dọn khi đã xong hẳn.
    if session.state in ("success", "failed", "need_human"):
        try:
            await pool.close_profile(session.profile, bo_qua_khi_dang_nhap=True)
        except Exception:
            logger.debug("grok_login: bỏ qua bước đóng hồ sơ", exc_info=True)


async def _chay_trong(session: GrokWebLoginSession, password: str) -> None:
    try:
        session.state = "running"
        session.message = "Đang mở Chrome (có cửa sổ, xem qua noVNC)"
        ctx = await pool.get(profile=session.profile, headless=False, force_recreate=True)
        page = ctx.pages[0] if ctx.pages else await ctx.new_page()
        try:
            await page.bring_to_front()
        except Exception:
            pass

        if session.lien_ket_url:
            from .xai_cap_quyen import cap_quyen
            session.message = "Mở accounts.x.ai..."
            try:
                await cap_quyen(session, page, password)
                session.state = "success"
                session.message = "Đã cho phép Grok dùng tài khoản"
            except RuntimeError as exc:
                if session.state not in ("need_human", "need_captcha", "need_tap"):
                    session.state = "failed"
                    session.error = str(exc)
            session.completed_at = time.time()
            return

        session.message = "Mở grok.com..."
        await page.goto(_GROK_HOME, wait_until="domcontentloaded", timeout=45_000)
        await asyncio.sleep(5.0)
        trang = await _nhin_trang(page)

        # ── Đã đăng nhập sẵn trên hồ sơ này? Xong luôn. ──
        if await _phien_da_vao(session, trang):
            session.state = "success"
            session.message = "Hồ sơ đã có phiên Grok — không cần đăng nhập lại"
            session.completed_at = time.time()
            return

        # ── Cloudflare chặn: CHỈ NGƯỜI TÍCH ĐƯỢC. ──
        if trang.get("chan"):
            trang = await _cho_nguoi(session, page, LOI_NHAN_TICH, _het_chan)
            if trang is None:
                return

        # ── Cửa đã thông: tới phần tự làm được. ──
        session.message = "Mở màn đăng nhập Grok..."
        # NV300: cách của tài khoản. «email» → CHỈ form email (không bấm Google/X/
        # Apple/Github); «google» → CHỈ đường Google; rỗng → cách cũ (Google trước).
        chi_email = session.method == "email"  # W2A: NV300 theo cách của tài khoản
        chi_google = session.method == "google"
        da_co_man_dang_nhap = trang.get("oEmail") if chi_email else trang.get("nutGoogle")
        if not da_co_man_dang_nhap:
            try:
                await page.goto(_GROK_LOGIN, wait_until="domcontentloaded", timeout=30_000)
                await asyncio.sleep(3.0)
            except Exception:
                pass
            trang = await _nhin_trang(page)
            if trang.get("chan"):
                trang = await _cho_nguoi(session, page, LOI_NHAN_TICH, _het_chan)
                if trang is None:
                    return

        da_vao = False

        # Đường 1: dùng lại tài khoản Google sẵn có trên hồ sơ (không phải nhập lại 2FA).
        if trang.get("nutGoogle") and not chi_email:
            session.message = "Bấm “Sign in with Google”..."
            hung: dict = {}
            ctx.on("page", lambda p: hung.setdefault("page", p))
            if await _bam_nut_google(page):
                trang_google = page
                for _ in range(30):
                    if hung.get("page") is not None:
                        trang_google = hung["page"]
                        try:
                            await trang_google.wait_for_load_state("domcontentloaded", timeout=10_000)
                        except Exception:
                            pass
                        break
                    if tren_accounts(page.url or ""):
                        break
                    await asyncio.sleep(0.5)
                if tren_accounts(getattr(trang_google, "url", "") or ""):
                    session.message = "Chọn tài khoản Google + đồng ý quyền..."
                    if await trang_google.locator(
                        'input[type="password"], input[type="email"]'
                    ).count() > 0:
                        if not await do_google_login_steps(
                            session, trang_google, ctx, password, session.prefer_method
                        ):
                            return
                    for _ in range(12):
                        try:
                            if trang_google.is_closed() or not tren_accounts(trang_google.url or ""):
                                break
                        except Exception:
                            break
                        await click_google_oauth_consent(trang_google, timeout=3.0)
                        await asyncio.sleep(1.5)
                da_vao = True

        # Đường 2: đăng nhập thẳng bằng email + mật khẩu.
        if not da_vao and session.email and not chi_google:
            session.message = "Đăng nhập thẳng bằng email..."
            da_vao = await _dien_email_mat_khau(page, session.email, password)

        if not da_vao:
            session.state = "failed"
            session.error = "Không tìm thấy đường đăng nhập nào trên grok.com (cả nút Google lẫn ô email)"
            session.completed_at = time.time()
            return

        # ── Chờ ứng dụng lên rồi đọc cookie phiên ──
        session.message = "Chờ Grok nhận phiên..."
        try:
            await page.bring_to_front()
        except Exception:
            pass
        for _ in range(20):
            trang = await _nhin_trang(page)
            if await _phien_da_vao(session, trang):
                break
            await asyncio.sleep(2.0)
        else:
            # Đã điền mà chưa vào: thường là ô xác minh ngay trên form. Để người làm nốt trong cửa sổ này.
            if await _cho_nguoi(
                session, page,
                "Đã điền sẵn email và mật khẩu nhưng Grok chưa cho vào. Mở màn hình trình duyệt, tích ô xác minh "
                "(hoặc xem trang báo gì) rồi bấm đăng nhập trong đó; vào được là máy tự lưu phiên.",
                lambda t: _phien_da_vao(session, t),
            ) is None:
                return
        session.state = "success"
        session.message = "Đăng nhập Grok Web thành công"
        session.completed_at = time.time()

    except asyncio.CancelledError:
        session.state = "failed"
        session.error = "Bị huỷ (có yêu cầu đăng nhập mới)"
        session.completed_at = time.time()
        raise
    except Exception as exc:
        logger.exception("grok_web_login hỏng, hồ sơ=%s", session.profile)
        session.state = "failed"
        session.error_code = ma_loi_ban(exc) or session.error_code
        session.error = str(exc)
        session.completed_at = time.time()
