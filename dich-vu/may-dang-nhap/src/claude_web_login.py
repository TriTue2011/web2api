# NGUỒN: TriTue2011/chatgpt2api@d879b034fa21 — captcha-solver/src/claude_web_login.py (chép từ c2a, KHÔNG viết lại; đã thay danh tính thật của nhà bằng ví dụ). Chỗ chỉnh cho web2api đánh dấu «# W2A:».
"""Claude Web login (claude.ai via Google account).

Mirror of gemini_web_login.py: reuses auto_login.do_google_login_steps for
the Google email/password/2FA dance and click_google_oauth_consent for the
"Continue as <email>" shortcut when the profile already holds a Google
session (from Flow / ChatGPT / Gemini onboard) — that's the "reuse Google
account" path đại ca wants: no second 2FA.

Unlike Gemini Web (no standalone token), claude.ai DOES expose a usable
credential: the `sessionKey` cookie. After login we scrape it so the main
chatgpt2api app can call claude.ai's API with it (see api/claude.py).
"""

from __future__ import annotations

import asyncio
import logging
import re
import time
from dataclasses import dataclass, field
from typing import Optional
from urllib.parse import parse_qs, urlsplit

from .auto_login import (
    LoginSession,
    _already_logged_in,
    click_google_oauth_consent,
    do_google_login_steps,
    tren_accounts,
)
from .browser_pool import ma_loi_ban, pool
from .nut_gui import bam_nut_gui  # W2A: gửi bằng nút của chính ô vừa điền

logger = logging.getLogger(__name__)

_CLAUDE_HOME = "https://claude.ai/"
_CLAUDE_LOGIN = "https://claude.ai/login"
_SESSION_COOKIE = "sessionKey"

# "Continue with Google" button on the claude.ai login screen.
_GOOGLE_BTN_SELECTORS = (
    'button[data-provider="google"]',
    'button:has-text("Continue with Google")',
    'button:has-text("Tiếp tục với Google")',
    'a[href*="accounts.google.com"]',
    'button:has-text("Google")',
    'div[role="button"]:has-text("Google")',
)


@dataclass
class ClaudeWebLoginSession(LoginSession):
    """Captures the claude.ai sessionKey cookie on success."""
    session_key: str = ""
    lien_ket_url: str = field(default="", repr=False)
    lien_ket_callback: str = field(default="", repr=False)
    lien_ket_loi: str = ""

    def to_dict(self) -> dict:
        base = super().to_dict()
        base["session_key"] = self.session_key
        base["session_key_preview"] = (self.session_key[:18] + "...") if self.session_key else ""
        base["has_session_key"] = bool(self.session_key)
        base["lien_ket_callback"] = self.lien_ket_callback
        base["lien_ket_loi"] = self.lien_ket_loi
        return base


_sessions: dict[str, ClaudeWebLoginSession] = {}
_tasks: dict[str, asyncio.Task] = {}


def get_session(profile: str) -> Optional[ClaudeWebLoginSession]:
    return _sessions.get(profile)


async def get_saved_session(profile: str) -> Optional[ClaudeWebLoginSession]:
    """Recover a stored cookie after restart; validity is checked by Claude HTTP."""
    session = get_session(profile)
    if session and session.session_key and not pool.is_loaded(profile):
        return session
    cookies = await pool.read_cookies(profile, _CLAUDE_HOME)
    key = next((str(c["value"]) for c in cookies if c.get("name") == _SESSION_COOKIE and c.get("value")), "")
    if not key:
        return None
    if session is None:
        session = ClaudeWebLoginSession(profile=profile, email="", state="stored",
                                        message="Đã đọc phiên lưu trên đĩa", completed_at=time.time())
        _sessions[profile] = session
    session.session_key = key
    return session


def submit_2fa_code(profile: str, code: str) -> bool:
    session = _sessions.get(profile)
    if not session or session.state != "need_code":
        return False
    session.pending_code = code.strip()
    session.message = "Đã nhận mã, đang submit..."
    return True


#: W2A: giây chờ popup Google chuyển kết quả sang trang chính.
_CHO_POPUP_GIAY = 25
#: W2A: hạn và nhịp chờ người trả lời câu hỏi xác minh, như `grok_web_login`.
CHO_NGUOI_GIAY = 540
NHIP_CHO_NGUOI_GIAY = 3.0


async def _scrape_session_key(ctx) -> str:
    """Read the claude.ai `sessionKey` cookie value from the context."""
    tat_ca = False
    try:
        cookies = await ctx.cookies("https://claude.ai")
    except Exception:
        tat_ca = True
        try:
            cookies = await ctx.cookies()
        except Exception:
            return ""
    for c in cookies:
        if c.get("name") == _SESSION_COOKIE and str(c.get("value") or ""):
            if tat_ca:
                # Lấy mọi cookie thì phải tự lọc đúng miền claude.ai.
                mien = str(c.get("domain") or "").lower().lstrip(".")
                if mien != "claude.ai":
                    continue
            return str(c.get("value"))
    return ""


async def _pick_google_account(page, email: str) -> bool:
    """On Google's account chooser ("Choose an account to continue to Claude")
    inside the OAuth popup, click the tile for `email`. Returns True if a tile
    was clicked. No-op (False) when the chooser/email isn't present — the
    consent vocab in click_google_oauth_consent can't match account tiles
    (they show the email/name, not an affirmative button), so we need this.
    """
    try:
        if not tren_accounts(page.url or ""):
            return False
        clicked = await page.evaluate(
            """(email) => {
                email = (email || '').toLowerCase();
                if (email) {
                    const direct = document.querySelector(`[data-identifier="${email}"]`);
                    if (direct && direct.offsetParent) { direct.click(); return true; }
                }
                const rows = document.querySelectorAll('div[data-identifier], div[data-email], li[data-identifier]');
                for (const r of rows) {
                    if (r.offsetHeight === 0 || !r.offsetParent) continue;
                    const id = (r.getAttribute('data-identifier') || r.getAttribute('data-email') || '').toLowerCase();
                    const t = (r.innerText || '').toLowerCase();
                    if (email) {
                        if (id === email || t.includes(email)) { r.click(); return true; }
                    } else {
                        if (id.includes('@') || t.includes('@')) {
                            r.click(); return true;
                        }
                    }
                }
                return false;
            }""",
            email,
        )
        if clicked:
            logger.info("claude_login: đã chọn tài khoản Google")
            await asyncio.sleep(2.0)
            # Try clicking "Continue" / "Tiếp tục" button that appears after picking an account
            try:
                await page.evaluate("""() => {
                    const all = document.querySelectorAll('button, div[role="button"], span[role="button"]');
                    for (const el of all) {
                        if (!el.offsetParent) continue;
                        const t = (el.innerText || el.getAttribute('aria-label') || '').trim().toLowerCase();
                        if (t === 'continue' || t === 'tiếp tục' || t === 'tiep tuc') {
                            el.click();
                            return;
                        }
                    }
                }""")
            except Exception:
                pass
            await asyncio.sleep(1.0)
        return bool(clicked)
    except Exception:
        return False


async def start_claude_web_login(
    profile: str,
    email: str,
    password: str,
    totp_secret: str = "",
    prefer_method: str = "auth",
    lien_ket_url: str = "",
) -> ClaudeWebLoginSession:
    """Kick off background Claude Web login.

    If the profile already has a Google session (from another onboard), the
    Google login is skipped — claude.ai rides the SSO via OAuth consent.
    """
    old_task = _tasks.pop(profile, None)
    if old_task and not old_task.done():
        old_task.cancel()

    session = ClaudeWebLoginSession(
        profile=profile,
        email=email,
        state="starting",
        message="Khởi tạo Chrome",
        totp_secret=totp_secret,
        prefer_method=prefer_method,
        lien_ket_url=lien_ket_url,
    )
    _sessions[profile] = session

    task = asyncio.create_task(_run(session, password))
    _tasks[profile] = task
    return session


async def _run(session: ClaudeWebLoginSession, password: str) -> None:
    # Đóng browser khi XONG (success HOẶC failed): sessionKey đã được scrape vào
    # session (memory) + cookies persist trên disk, nên không cần giữ cửa sổ
    # headful trên noVNC. Trước đây success để mở → user phải nhấn X tay. Reuse
    # sau tự mở lại headless. CancelledError (login mới chiếm profile) propagate
    # → KHÔNG close (né race).
    # Đánh dấu hồ sơ đang đăng nhập: việc khác (tạo ảnh/video Flow) gọi
    # close_profile sẽ BỎ QUA, không đóng trình duyệt giữa lúc đang mở
    # trang đăng nhập (nếu đóng thì page.goto chết với net::ERR_ABORTED).
    pool.dau_dang_nhap(session.profile)
    try:
        await _run_inner(session, password)
    finally:
        pool.xong_dang_nhap(session.profile)
    if session.state in ("success", "failed", "need_human"):
        try:
            await pool.close_profile(session.profile, bo_qua_khi_dang_nhap=True)
            logger.info("closed browser after %s onboard profile=%s", session.state, session.profile)
        except Exception:
            logger.debug("close_profile after onboard skipped")

async def _dung_cho_nguoi(session: ClaudeWebLoginSession, page, *, dang_noi: bool = False) -> bool:
    """W2A: claude.ai có thể hỏi «chọn ảnh» sau khi Google đã xác nhận. Máy không trả lời thay: giữ nguyên trang đang mở để người
    chọn (tải lại trang là mất câu hỏi), lượt sau thấy phiên có sẵn thì xong ngay."""
    from .solvers.turnstile import is_challenge_showing

    if not await is_challenge_showing(page):
        return False
    session.state = "need_captcha"
    session.message = (
        "Mở màn hình trình duyệt để xác minh; máy sẽ tự nối tiếp."
        if dang_noi else
        "Google đã xác nhận, claude.ai hỏi thêm một câu chọn ảnh — mở màn hình trình duyệt trả lời rồi để yên: máy tự nhận phiên."
    )
    session.completed_at = time.time()
    return True


async def _cho_nguoi_xong(session: ClaudeWebLoginSession, ctx, page, *, dang_noi: bool = False,
                          khoa_cu: str = "") -> None:
    """Chờ người xác minh, không bấm hay tải lại trang."""
    from .solvers.turnstile import is_challenge_showing

    logger.info("claude_login: chờ người xử lý")
    pool.ghi_nhan_xem()
    for _ in range(int(CHO_NGUOI_GIAY / NHIP_CHO_NGUOI_GIAY)):
        await asyncio.sleep(NHIP_CHO_NGUOI_GIAY)
        if dang_noi:
            if not await is_challenge_showing(page):
                session.state = "running"
                session.message = "Đang liên kết Claude Code"
                return
            continue
        key = await _scrape_session_key(ctx)
        if key:
            dung = await _dung_chu(session, page)
            # Khóa mới do người tự đăng nhập cũng phải xác minh chủ như
            # khóa cũ: đã khai email mà chưa biết chủ thì chờ tiếp tới
            # hết giờ, không báo thành công và không giữ khóa chưa rõ
            # của ai. Không khai email (tự gõ trong noVNC) thì không có
            # chủ để đối chiếu, giữ cách cũ với khóa mới.
            if dung is None and session.email.strip():
                continue
            if key == khoa_cu:
                if dung is not True:
                    continue
                session.session_key = key
                await _bao_thanh_cong(session, page, "Đăng nhập Claude Web thành công")
                return
            session.session_key = key
            await _hoan_tat(session, page, "Đăng nhập Claude Web thành công")
            return
    if not dang_noi:
        session.state = "failed"
        session.message = session.error = "Hết giờ chờ xác minh — hãy đăng nhập lại."
        session.completed_at = time.time()


_CHO_NOI_GIAY = 90
# Bấm lúc trang chưa gắn xong mã thì cú bấm mất, trang đứng yên với nút còn nguyên: quá chừng này thì bấm lại.
_BAM_LAI_GIAY = 6
# Câu hỏi tự hết giờ sau khoảng 2 phút không ai trả lời, trang kẹt lại với nút đã khoá: quá chừng này thì mở lại trang để có câu mới.
_MO_LAI_GIAY = 12


async def _dong_y_claude(page, email: str) -> str:
    # Kiểm tra tài khoản và bấm trong cùng một lượt trên đúng trang cấp quyền.
    return await page.evaluate(r"""(email) => {
        if (location.origin !== 'https://claude.ai' ||
            location.pathname !== '/oauth/authorize' ||
            !document.body || document.readyState === 'loading') return '';
        const hien = el => el.getClientRects().length > 0 &&
            getComputedStyle(el).visibility === 'visible';
        const chu = [document.body.innerText,
            ...Array.from(document.querySelectorAll('input[type="email"]'))
                .filter(hien).map(el => el.value)].join('\n');
        const diaChi = chu.match(/[\p{L}\p{N}\p{M}.!#$%&'*+\/=?^_`{|}~-]+@[\p{L}\p{N}-]+(?:\.[\p{L}\p{N}-]+)+/gu) || [];
        if (diaChi.some(diaChi => diaChi.toLowerCase() !== email)) return 'sai_email';
        // Chưa thấy tài khoản thì chưa cấp quyền.
        if (!diaChi.length) return '';
        const nut = Array.from(document.querySelectorAll('button, input[type="submit"]'))
            .filter(el => !el.matches(':disabled') && hien(el) &&
                /^(Authorize|Cho phép|Uỷ quyền|Ủy quyền)$/iu.test(
                    (el.getAttribute('aria-label') || el.innerText || el.value || '').trim().normalize()));
        const nutGui = nut.filter(el => el.type === 'submit');
        const chon = nutGui.length ? nutGui : nut;
        if (chon.length !== 1) return '';
        chon[0].click();
        return 'da_bam';
    }""", email.strip().lower())


async def _noi_claude(session: ClaudeWebLoginSession, page) -> None:
    def bat_quay_ve(request):
        if session.lien_ket_callback or not request.is_navigation_request():
            return
        try:
            url = urlsplit(request.url)
            if (url.scheme != "https"
                    or url.hostname not in ("platform.claude.com", "console.anthropic.com")
                    or url.username is not None or url.password is not None
                    or url.port not in (None, 443)
                    or url.path != "/oauth/code/callback"
                    or request.frame != page.main_frame):
                return
            tham_so = parse_qs(url.query, keep_blank_values=True)
            if (len(tham_so.get("code", [])) == 1 and tham_so["code"][0]
                    and len(tham_so.get("state", [])) == 1 and tham_so["state"][0]
                    and trang_thai in ([], tham_so["state"])):
                session.lien_ket_callback = request.url
        except Exception:
            pass

    async def cho_quay_ve():
        await page.goto(session.lien_ket_url, wait_until="domcontentloaded", timeout=_CHO_NOI_GIAY * 1000)
        bam_luc = hoi_xong = han_nguoi = None
        han = time.monotonic() + _CHO_NOI_GIAY
        while not session.lien_ket_callback:
            if time.monotonic() > han:
                raise asyncio.TimeoutError
            if await _dung_cho_nguoi(session, page, dang_noi=True):
                han_nguoi = han_nguoi or time.monotonic() + CHO_NGUOI_GIAY
                await _cho_nguoi_xong(session, page.context, page, dang_noi=True)
                if session.state == "need_captcha" and not session.lien_ket_callback:
                    session.lien_ket_loi = "Hết giờ chờ xác minh liên kết"
                    return
                # Câu hỏi hiện SAU khi bấm đồng ý, trả lời xong trang đứng lại chờ bấm lần nữa. Giờ người làm không tính vào hạn.
                bam_luc, hoi_xong, han = None, time.monotonic(), time.monotonic() + _CHO_NOI_GIAY
                continue
            if urlsplit(page.url).path == "/oauth/code/callback":
                session.lien_ket_loi = "Địa chỉ quay về không hợp lệ"
                return
            if (bam_luc is None or time.monotonic() - bam_luc > _BAM_LAI_GIAY) and not session.lien_ket_callback:
                ket_qua = await _dong_y_claude(page, session.email)
                if ket_qua == "sai_email":
                    session.lien_ket_loi = "Email trên trang cấp quyền không khớp phiên web"
                    return
                if ket_qua == "da_bam":
                    logger.info("claude_login: bấm đồng ý%s", "" if bam_luc is None else " lần nữa")
                    bam_luc = time.monotonic()
                elif hoi_xong and bam_luc is None and time.monotonic() - hoi_xong > _MO_LAI_GIAY:
                    if time.monotonic() > han_nguoi:
                        session.lien_ket_loi = "Hết giờ chờ xác minh liên kết"
                        return
                    logger.info("claude_login: câu hỏi hết giờ, mở lại trang đồng ý")
                    hoi_xong = None
                    await page.goto(session.lien_ket_url, wait_until="domcontentloaded", timeout=_CHO_NOI_GIAY * 1000)
            await asyncio.sleep(0.25)

    try:
        # Đường dẫn dạng rút gọn (?z-…) không mang state; khi đó chương trình Claude Code tự đối chiếu state trong mã nhận về.
        trang_thai = parse_qs(
            urlsplit(session.lien_ket_url).query, keep_blank_values=True,
        ).get("state", [])
        if len(trang_thai) > 1 or trang_thai == [""]:
            session.lien_ket_loi = "Địa chỉ liên kết không hợp lệ"
            return
        page.on("request", bat_quay_ve)
        try:
            await cho_quay_ve()
        finally:
            page.remove_listener("request", bat_quay_ve)
    except asyncio.TimeoutError:
        if not session.lien_ket_callback:
            session.lien_ket_loi = (
                "Hết giờ chờ xác minh liên kết" if session.state == "need_captcha"
                else "Hết giờ chờ địa chỉ quay về"
            )
    except Exception:
        if not session.lien_ket_callback:
            session.lien_ket_loi = "Không hoàn tất liên kết Claude Code"


_PHIEN_HET_HAN = "(phiên hết hạn)"


async def _chu_phien(page) -> str | None:
    """Email chủ phiên claude.ai đang mở; "" nếu claude.ai không cho biết, None nếu không hỏi được trang, _PHIEN_HET_HAN nếu cookie đã chết."""
    try:
        kq = await page.evaluate("""async () => {
            if (location.origin !== 'https://claude.ai') return null;
            try {
                const r = await fetch('/api/account', { credentials: 'include' });
                if (r.ok) return { email: (await r.json()).email_address || '' };
                return { email: '', het_han: r.status === 401 || (await r.text()).includes('account_session_invalid') };
            } catch (e) { return { email: '' }; }
        }""")
    except Exception:
        return None
    if not isinstance(kq, dict) or not isinstance(kq.get("email"), str):
        return None
    if kq.get("het_han") is True:   # hồ sơ còn cookie chết: phải đăng nhập lại, không phải «thử lại sau»
        return _PHIEN_HET_HAN
    return kq["email"].strip().lower()


async def _dung_chu(session: ClaudeWebLoginSession, page) -> bool | None:
    """None là chưa xác minh được, không phải sai chủ."""
    chu = await _chu_phien(page)
    email = session.email.strip().lower()
    return chu == email if chu and email else None


async def _thu_phien_cu(session: ClaudeWebLoginSession, ctx, page, khoa: str) -> bool | None:
    dung = await _dung_chu(session, page)
    if dung is False:
        await ctx.clear_cookies(name=_SESSION_COOKIE, domain=re.compile(r"(^|\.)claude\.ai$"))
    elif dung is True:
        session.session_key = khoa
        await _bao_thanh_cong(session, page, "Profile đã có Claude session — không cần đăng nhập")
    return dung


def _chua_xac_minh_chu(session: ClaudeWebLoginSession) -> None:
    session.state = "failed"
    session.message = session.error = "Chưa xác minh được chủ phiên Claude — hãy thử lại sau."
    session.completed_at = time.time()


async def _hoan_tat(session: ClaudeWebLoginSession, page, thong_bao: str) -> None:
    # Phiên vừa đăng nhập: giữ cách xử lý cũ khi trang chưa trả email.
    if await _dung_chu(session, page) is False:
        session.session_key = ""
        session.state = "failed"
        session.message = session.error = "Phiên Claude thuộc tài khoản khác — hãy đăng nhập lại."
        session.completed_at = time.time()
        return
    await _bao_thanh_cong(session, page, thong_bao)


async def _bao_thanh_cong(session: ClaudeWebLoginSession, page, thong_bao: str) -> None:
    if session.lien_ket_url:
        session.state = "running"
        session.message = "Đang liên kết Claude Code"
        session.completed_at = None
        await _noi_claude(session, page)
    session.state = "success"
    session.message = thong_bao
    session.completed_at = time.time()


async def _run_inner(session: ClaudeWebLoginSession, password: str) -> None:
    try:
        session.state = "starting"
        session.message = "Đang mở Chrome (headful → noVNC)"
        ctx = await pool.get(profile=session.profile, headless=False, force_recreate=True)

        pages = ctx.pages
        page = pages[0] if pages else await ctx.new_page()
        try:
            await page.bring_to_front()
        except Exception:
            pass

        # ── Already have a claude.ai session on this profile? short-circuit ──
        session.state = "running"
        session.message = "Mở claude.ai..."
        await page.goto(_CLAUDE_HOME, wait_until="domcontentloaded", timeout=30_000)
        await asyncio.sleep(3.0)

        existing = await _scrape_session_key(ctx)
        if existing:
            dung = await _thu_phien_cu(session, ctx, page, existing)
            if dung is True:
                return
            if dung is None:
                if await _dung_cho_nguoi(session, page):
                    await _cho_nguoi_xong(session, ctx, page, khoa_cu=existing)
                else:
                    _chua_xac_minh_chu(session)
                return

        # ── Open the login screen + click "Continue with Google" ──
        session.message = "Mở trang đăng nhập claude.ai..."
        try:
            if "/login" not in (page.url or ""):
                await page.goto(_CLAUDE_LOGIN, wait_until="domcontentloaded", timeout=30_000)
                await asyncio.sleep(2.0)
        except Exception:
            pass

        # W2A: Ranh giới cứng — chỉ kiểm tra thụ động Cloudflare/Turnstile;
        # nếu đang chặn thì dừng ngay ở need_captcha (can_nguoi), không tự bấm.
        try:
            from .solvers.turnstile import is_challenge_showing
            if await is_challenge_showing(page):
                session.state = "need_captcha"
                session.message = (
                    "Cloudflare đang chặn — mở màn hình trình duyệt, xác minh rồi đăng nhập ngay trong đó: máy tự nhận phiên."
                )
                session.completed_at = time.time()
                await _cho_nguoi_xong(session, ctx, page)
                return
        except Exception as exc:
            logger.debug("claude_login: bỏ qua bước kiểm Cloudflare: %s", type(exc).__name__)

        session.message = "Click 'Continue with Google'..."
        # claude.ai opens Google OAuth in a POPUP window — capture any new page
        # the click spawns so we drive the login there, not the opener tab.
        popup_holder: dict = {}
        def _on_popup(p):
            popup_holder.setdefault("page", p)
        ctx.on("page", _on_popup)

        google_clicked = False
        for _gname in (
            "Continue with Google",
            "Tiếp tục với Google",
            "Continue with google",
        ):
            try:
                loc = page.get_by_role("button", name=_gname)
                if await loc.count() > 0 and await loc.first.is_visible():
                    await loc.first.click(timeout=5_000, force=True)
                    google_clicked = True
                    logger.info("claude_login: clicked Google via role %r", _gname)
                    break
            except Exception:
                continue
        for sel in _GOOGLE_BTN_SELECTORS:
            if google_clicked:
                break
            try:
                loc = page.locator(sel).first
                if await loc.count() > 0:
                    await loc.click(timeout=5_000)
                    google_clicked = True
                    logger.info("claude_login: clicked Google via %s", sel)
                    break
            except Exception:
                continue
        if not google_clicked:
            try:
                google_clicked = await page.evaluate("""() => {
                    const all = document.querySelectorAll('button, a, div[role="button"]');
                    for (const el of all) {
                        if (!el.offsetParent) continue;
                        const t = (el.innerText || el.getAttribute('aria-label') || '').toLowerCase();
                        const h = el.getAttribute('href') || '';
                        if (t.includes('google') || h.includes('accounts.google.com')) { el.click(); return true; }
                    }
                    return false;
                }""")
            except Exception:
                google_clicked = False
        if not google_clicked:
            try: ctx.remove_listener("page", _on_popup)
            except Exception: pass
            session.state = "failed"
            # Phân biệt: bị Cloudflare chặn ≠ trang đổi giao diện mất nút.
            _blocked = False
            try:
                from .solvers.turnstile import is_challenge_showing
                _blocked = await is_challenge_showing(page)
            except Exception:
                pass
            session.error = (
                "Cloudflare vẫn chặn (trang xác minh chưa qua) — vào VNC tích ô "
                "'Xác minh bạn là con người' rồi chạy lại."
                if _blocked else
                "Không tìm thấy nút 'Continue with Google' trên claude.ai"
            )
            session.completed_at = time.time()
            return

        # Resolve where Google OAuth landed: popup window (claude.ai default) or
        # same-tab redirect (fallback). `auth_page` is what we drive from here.
        auth_page = page
        for _ in range(30):
            pop = popup_holder.get("page")
            if pop is not None:
                auth_page = pop
                try:
                    await auth_page.wait_for_load_state("domcontentloaded", timeout=10_000)
                except Exception:
                    pass
                logger.info("claude_login: đã nhận cửa sổ OAuth")
                break
            if tren_accounts(page.url or ""):
                auth_page = page
                logger.info("claude_login: OAuth same-tab redirect")
                break
            await asyncio.sleep(0.5)
        try: ctx.remove_listener("page", _on_popup)
        except Exception: pass

        # Settle on accounts.google.com.
        try:
            await auth_page.wait_for_url("**/accounts.google.com/**", timeout=20_000)
            logger.info("claude_login: đã tới trang Google")
        except Exception:
            logger.warning("claude_login: chưa tới trang Google")

        try:
            on_google = tren_accounts(auth_page.url or "")
        except Exception:
            on_google = False

        if on_google:
            session.message = "Chọn tài khoản Google + consent..."
            # Reuse path: account chooser shows our tile — click it first.
            picked = await _pick_google_account(auth_page, session.email)
            if picked:
                await asyncio.sleep(1.5)
            # After picking (or if no tile appeared), Google usually demands a
            # PASSWORD + 2FA re-auth because claude uses prompt=consent — this
            # lands on .../challenge/pwd. do_google_login_steps handles it
            # (it skips the email step when the password field is already shown,
            # and auto-fills the TOTP code for accounts with a totp_secret).
            # Picking WITHOUT entering the password was the bug that left new
            # accounts stuck on the login screen → no OAuth code → no sessionKey.
            # Picking navigates to a password/2FA challenge a few seconds later,
            # so POLL for the login form (URL contains "challenge" or a password/
            # email input appears) before deciding — checking too early sees only
            # the account chooser and wrongly skips the password step.
            need_login = False
            for _ in range(8):
                try:
                    u = auth_page.url or ""
                    if not tren_accounts(u):
                        break  # already left Google (consent auto-granted)
                    if "challenge" in u or await auth_page.locator(
                            'input[type="password"], input[type="email"]').count() > 0:
                        need_login = True
                        break
                except Exception:
                    break
                await asyncio.sleep(1.2)
            if need_login:
                session.message = "Nhập mật khẩu Google..."
                ok = await do_google_login_steps(session, auth_page, ctx, password, session.prefer_method)
                if not ok:
                    if session.state in ("starting", "running"):
                        session.state = "failed"
                        session.error = session.error or "Đăng nhập Google không hoàn tất"
                    session.completed_at = session.completed_at or time.time()
                    return
                await _pick_google_account(auth_page, session.email)
            # Grant OAuth consent. The granular-consent screen ("Chọn nội dung
            # Claude có thể truy cập" + checkbox) may render a beat late and can
            # need several passes, so RETRY until it's clicked or the popup
            # leaves Google (OAuth code posted back). Picking-but-not-consenting
            # was the bug that left new accounts stuck without a sessionKey.
            for _ in range(12):
                try:
                    if auth_page.is_closed() or not tren_accounts(auth_page.url or ""):
                        break
                except Exception:
                    break
                await click_google_oauth_consent(auth_page, timeout=3.0)
                await asyncio.sleep(1.5)

        # W2A: cửa sổ phụ rời Google là về một trang của claude.ai, trang này còn phải chuyển kết quả sang trang chính. Đóng ngay
        # hay tải lại trang chính lúc đó là mất lượt đăng nhập (đo 23/12/2026), nên chờ có phiên rồi mới đóng.
        if auth_page is not page:
            session.message = "Chờ claude.ai nhận session..."
            for _ in range(_CHO_POPUP_GIAY):
                if await _scrape_session_key(ctx):
                    break
                if await _dung_cho_nguoi(session, page):
                    await _cho_nguoi_xong(session, ctx, page)
                    return
                await asyncio.sleep(1.0)
            try:
                if not auth_page.is_closed():
                    await auth_page.close()
                    logger.info("claude_login: closed OAuth popup after consent")
            except Exception:
                pass

        # Wait for the opener tab (claude.ai) to hydrate the session, then scrape.
        session.message = "Chờ claude.ai nhận session..."
        try:
            await page.bring_to_front()
        except Exception:
            pass
        try:
            await page.wait_for_url("**/claude.ai/**", timeout=30_000)
        except Exception:
            logger.warning("claude_login: trang chính chưa quay về claude.ai")
        # The opener may need a reload to pick up the post-OAuth cookie.
        if not await _scrape_session_key(ctx):
            try:
                await page.reload(wait_until="domcontentloaded", timeout=20_000)
            except Exception:
                pass
            await asyncio.sleep(3.0)

        for _ in range(20):
            key = await _scrape_session_key(ctx)
            if key:
                session.session_key = key
                await _hoan_tat(session, page, "Đăng nhập Claude Web thành công")
                return
            await asyncio.sleep(1.5)

        # Soft-fail: Google cookies present but claude.ai sessionKey not seen.
        if await _already_logged_in(ctx):
            session.state = "failed"
            session.error = "Google OK nhưng chưa lấy được sessionKey của claude.ai (thử lại / kiểm tra noVNC)"
        else:
            session.state = "failed"
            session.error = "Không hoàn tất đăng nhập claude.ai"
        session.completed_at = time.time()

    except asyncio.CancelledError:
        session.state = "failed"
        session.error = "Bị huỷ (có yêu cầu login mới)"
        session.completed_at = time.time()
        raise
    except Exception as exc:
        logger.warning("claude_login: không hoàn tất đăng nhập Google")
        session.state = "failed"
        session.error_code = ma_loi_ban(exc) or session.error_code
        session.error = "Không hoàn tất đăng nhập Claude Web"
        session.completed_at = time.time()


# ── Đăng nhập Claude Web bằng Email (NV271 - Ô 2 & Ô 4) ──────────────────────
# W2A: khối này (đến hết tệp) là phần THÊM của web2api — đường email + mã một lần,
# dừng ở thử thách (need_manual); không gọi bộ vượt, không import `.solvers`.

_CHO_O_EMAIL_GIAY = 15.0
_CHO_MA_EMAIL_GIAY = 300.0
_THU_THACH_IFRAME_SRC = "challenges.cloudflare.com"
_HEADER_CF_MITIGATED = "cf-mitigated"


async def _phat_hien_thu_thach_cau_truc(page, resp=None) -> bool:
    """Nhận biết thử thách Cloudflare bằng cấu trúc (header HTTP hoặc thẻ iframe),
    không dùng danh sách từ khoá chữ trên trang, không vượt."""
    if resp is not None:
        try:
            status = getattr(resp, "status", 200)
            if status == 403:
                hdrs = getattr(resp, "headers", {}) or {}
                for k, v in hdrs.items():
                    if k.lower() == _HEADER_CF_MITIGATED and "challenge" in str(v).lower():
                        return True
        except Exception:
            pass
    try:
        if await page.locator(f'iframe[src*="{_THU_THACH_IFRAME_SRC}"]').count() > 0:
            return True
    except Exception:
        pass
    return False


async def start_claude_web_email_login(
    profile: str,
    email: str,
    lien_ket_url: str = "",
) -> ClaudeWebLoginSession:
    """Bắt đầu luồng đăng nhập Claude Web bằng Email + mã xác nhận một lần."""
    old_task = _tasks.pop(profile, None)
    if old_task and not old_task.done():
        old_task.cancel()

    session = ClaudeWebLoginSession(
        profile=profile,
        email=email,
        state="starting",
        message="Khởi tạo Chrome",
        lien_ket_url=lien_ket_url,
    )
    _sessions[profile] = session

    task = asyncio.create_task(_run_email(session))
    _tasks[profile] = task
    return session


async def _run_email(session: ClaudeWebLoginSession) -> None:
    pool.dau_dang_nhap(session.profile)
    try:
        await _run_email_inner(session)
    finally:
        pool.xong_dang_nhap(session.profile)
    # Ở trạng thái need_manual thì GIỮ cửa sổ (người vào noVNC xử lý).
    # Chỉ đóng trình duyệt khi đã xong hẳn (success hoặc failed).
    if session.state in ("success", "failed", "need_human"):
        try:
            await pool.close_profile(session.profile, bo_qua_khi_dang_nhap=True)
            logger.info("closed browser after %s email onboard profile=%s", session.state, session.profile)
        except Exception:
            logger.debug("close_profile after email onboard skipped")


async def _run_email_inner(session: ClaudeWebLoginSession) -> None:
    try:
        session.state = "starting"
        session.message = "Đang mở Chrome (headful → noVNC)"
        ctx = await pool.get(profile=session.profile, headless=False, force_recreate=True)

        pages = ctx.pages
        page = pages[0] if pages else await ctx.new_page()
        try:
            await page.bring_to_front()
        except Exception:
            pass

        # ── 1. Đã có sessionKey trong hồ sơ? Xong luôn ──
        session.state = "running"
        session.message = "Mở claude.ai..."
        resp = None
        try:
            resp = await page.goto(_CLAUDE_HOME, wait_until="domcontentloaded", timeout=30_000)
        except Exception:
            pass
        await asyncio.sleep(2.0)

        existing = await _scrape_session_key(ctx)
        if existing:
            dung = await _thu_phien_cu(session, ctx, page, existing)
            if dung is True:
                return

        # ── 2. Kiểm tra thử thách Cloudflare tại trang chủ ──
        if await _phat_hien_thu_thach_cau_truc(page, resp):
            session.state = "need_manual"
            session.message = "Cloudflare đang chặn — vào noVNC xử lý thử thách/xác minh rồi bấm Kiểm tra lại."
            session.completed_at = time.time()
            return

        if existing and dung is None:
            _chua_xac_minh_chu(session)
            return

        # ── 3. Mở trang đăng nhập ──
        session.message = "Mở trang đăng nhập claude.ai..."
        resp_login = None
        try:
            if "/login" not in (getattr(page, "url", "") or ""):
                resp_login = await page.goto(_CLAUDE_LOGIN, wait_until="domcontentloaded", timeout=30_000)
                await asyncio.sleep(2.0)
        except Exception:
            pass

        if await _phat_hien_thu_thach_cau_truc(page, resp_login):
            session.state = "need_manual"
            session.message = "Cloudflare đang chặn — vào noVNC xử lý thử thách/xác minh rồi bấm Kiểm tra lại."
            session.completed_at = time.time()
            return

        # ── 4. Tìm ô nhập email ──
        o_email = None
        han_tim_email = time.time() + _CHO_O_EMAIL_GIAY
        while time.time() < han_tim_email:
            for sel in ('input[type="email"]', 'input[name="email"]', 'input[autocomplete="email"]'):
                try:
                    loc = page.locator(sel).first
                    if await loc.count() > 0 and await loc.is_visible():
                        o_email = loc
                        break
                except Exception:
                    pass
            if o_email is not None:
                break
            # Nếu trong lúc chờ phát hiện iframe thử thách
            if await _phat_hien_thu_thach_cau_truc(page):
                session.state = "need_manual"
                session.message = "Cloudflare đang chặn — vào noVNC xử lý thử thách/xác minh rồi bấm Kiểm tra lại."
                session.completed_at = time.time()
                return
            await asyncio.sleep(0.5)

        if o_email is None:
            # Không thấy ô email và không rõ đang ở đâu
            session.state = "need_manual"
            session.message = "Không tìm thấy ô nhập email trên claude.ai — vào noVNC xử lý thử thách/xác minh rồi bấm Kiểm tra lại."
            session.completed_at = time.time()
            return

        # ── 5. Điền email và bấm tiếp tục ──
        session.message = "Điền email đăng nhập..."
        await o_email.fill(session.email, timeout=8_000)

        await bam_nut_gui(page, o_email)
        await asyncio.sleep(2.0)

        # Kiểm tra thử thách sau khi điền email
        if await _phat_hien_thu_thach_cau_truc(page):
            session.state = "need_manual"
            session.message = "Cloudflare đang chặn — vào noVNC xử lý thử thách/xác minh rồi bấm Kiểm tra lại."
            session.completed_at = time.time()
            return

        # ── 6. Chờ mã xác nhận một lần gửi về email ──
        # Chỉ xin mã khi trang hiện ô mã hoặc đã rời ô email.
        da_gui = False
        for _ in range(10):
            for sel in ('input[autocomplete="one-time-code"]', 'input[name="code"]',
                        'input[type="tel"]',
                        'input[type="text"]:not([autocomplete="email"]):not([name="email"])'):
                try:
                    loc = page.locator(sel).first
                    if await loc.count() > 0 and await loc.is_visible():
                        da_gui = True
                        break
                except Exception:
                    pass
            if not da_gui:
                try:
                    da_gui = not await o_email.is_visible()
                except Exception:
                    pass
            if da_gui:
                break
            await asyncio.sleep(0.5)
        if not da_gui:
            session.state = "failed"
            session.message = session.error = "Claude chưa gửi được mã (trang vẫn ở ô email) — hãy thử lại sau."
            session.completed_at = time.time()
            return
        session.state = "need_code"
        session.message = "Mã xác nhận đã gửi về email — nhập mã vào ô Mã 2FA rồi bấm gửi."

        han_cho_ma = time.time() + _CHO_MA_EMAIL_GIAY
        while time.time() < han_cho_ma:
            if session.pending_code:
                break
            # W2A: người có thể nhập mã thẳng trên màn hình trình duyệt.
            key = await _scrape_session_key(ctx)
            if key:
                session.session_key = key
                await _hoan_tat(session, page, "Đăng nhập Claude Web thành công")
                return
            await asyncio.sleep(0.5)

        if not session.pending_code:
            session.state = "failed"
            session.error = "Hết hạn chờ nhập mã xác nhận từ email"
            session.completed_at = time.time()
            return

        ma_nhap = session.pending_code
        session.pending_code = ""
        session.state = "running"

        # ── 7. Điền mã xác nhận ──
        session.message = "Đang điền mã xác nhận..."
        o_ma = None
        for sel in (
            'input[autocomplete="one-time-code"]',
            'input[name="code"]',
            'input[type="tel"]',
            'input[type="text"]:not([autocomplete="email"]):not([name="email"])',
        ):
            try:
                loc = page.locator(sel).first
                if await loc.count() > 0 and await loc.is_visible():
                    o_ma = loc
                    break
            except Exception:
                pass

        if o_ma is None:
            if await _phat_hien_thu_thach_cau_truc(page):
                session.state = "need_manual"
                session.message = "Cloudflare đang chặn — vào noVNC xử lý thử thách/xác minh rồi bấm Kiểm tra lại."
                session.completed_at = time.time()
                return
            session.state = "failed"
            session.error = "Không tìm thấy ô nhập mã xác nhận trên trang"
            session.completed_at = time.time()
            return

        await o_ma.fill(ma_nhap, timeout=8_000)

        await bam_nut_gui(page, o_ma)
        await asyncio.sleep(2.0)

        # Kiểm tra nếu trang đòi thêm bước lạ sau khi nhập mã
        if await _phat_hien_thu_thach_cau_truc(page):
            session.state = "need_manual"
            session.message = "Trang yêu cầu thêm bước xác minh — vào noVNC xử lý rồi bấm Kiểm tra lại."
            session.completed_at = time.time()
            return

        # ── 8. Chờ đọc sessionKey ──
        session.message = "Chờ claude.ai xác nhận phiên..."
        for _ in range(20):
            key = await _scrape_session_key(ctx)
            if key:
                session.session_key = key
                await _hoan_tat(session, page, "Đăng nhập Claude Web thành công")
                return
            await asyncio.sleep(1.0)

        # Nếu không có cookie sessionKey sau 20 vòng
        session.state = "failed"
        session.error = "Không lấy được sessionKey sau khi nhập mã (mã không đúng hoặc đã hết hạn)"
        session.completed_at = time.time()

    except asyncio.CancelledError:
        session.state = "failed"
        session.error = "Bị huỷ (có yêu cầu login mới)"
        session.completed_at = time.time()
        raise
    except Exception as exc:
        logger.warning("claude_login: không hoàn tất đăng nhập bằng email")
        session.state = "failed"
        session.error_code = ma_loi_ban(exc) or session.error_code
        session.error = "Không hoàn tất đăng nhập Claude Web"
        session.completed_at = time.time()

