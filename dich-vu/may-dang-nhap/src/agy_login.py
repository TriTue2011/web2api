# NGUỒN: web2api (mã nội bộ, không thuộc nguồn c2a)
"""Đăng nhập TỰ ĐỘNG cho `agy login` (Antigravity CLI) — không dán mã bằng tay.

`agy login --no-browser` in một URL OAuth của Google rồi chờ «authorization code (hoặc URL callback đầy đủ)».
Module này mở đúng URL đó trong hồ sơ trình duyệt của tài khoản, chọn tài khoản Google đã có phiên (hoặc đăng nhập bằng
thông tin đã lưu trong kho, kể cả 2FA qua `do_google_login_steps`), bấm đồng ý, rồi BẮT URL callback
`https://antigravity.google/oauth-callback?code=…&state=…` ngay khi trình duyệt định tải nó. Người gọi đưa URL callback
cho tiến trình `agy` đang chờ — `agy` giữ PKCE verifier nên mã này vô dụng nếu không có nó.

Ranh giới an toàn:
- chỉ nhận URL vào dạng `https://accounts.google.com/o/oauth2/(v2/)auth?…state=…`, không userinfo;
- chỉ nhận callback có `state` KHỚP state của URL vào; yêu cầu callback bị HUỶ (trang antigravity.google không tiêu
  mất mã dùng-một-lần);
- gặp thử thách xác minh (Cloudflare/captcha) thì dừng `need_captcha`, không tự bấm;
- không ghi mã `code` hay URL callback vào log hay thông báo lỗi.
"""

from __future__ import annotations

import asyncio
import logging
import re
import time
from dataclasses import dataclass
from typing import Optional
from urllib.parse import parse_qs, urlsplit

from .auto_login import (
    LoginSession,
    click_google_oauth_consent,
    do_google_login_steps,
    tren_accounts,
)
from .browser_pool import ma_loi_ban, pool
from .gemini_web_login import _pick_google_account

logger = logging.getLogger(__name__)

#: Hạn chờ callback, tính lại sau khi đăng nhập Google thành công.
HAN_CHO_S = 180.0
#: Vừa đăng nhập xong thì chỉ còn chọn tài khoản và đồng ý.
HAN_NOI_NGAY_S = 60.0

_CALLBACK_REGEX = re.compile(r"^https://antigravity\.google/oauth-callback(\?.*)?$")


@dataclass
class AgyLoginSession(LoginSession):
    """Phiên đăng nhập `agy`: kết quả là URL callback (mã dùng-một-lần), không phải token."""

    callback_url: str = ""

    def to_dict(self) -> dict:
        d = super().to_dict()
        d["callback_url"] = self.callback_url if self.state == "success" else ""
        return d


_sessions: dict[str, AgyLoginSession] = {}
_tasks: dict[str, asyncio.Task] = {}


def get_session(profile: str) -> Optional[AgyLoginSession]:
    return _sessions.get(profile)


def submit_2fa_code(profile: str, code: str) -> bool:
    session = _sessions.get(profile)
    if not session or session.state != "need_code":
        return False
    session.pending_code = code.strip()
    session.message = "Đã nhận mã, đang submit..."
    return True


def kiem_auth_url(url: str) -> Optional[str]:
    """URL OAuth do `agy login` in ra → state của nó; sai hình dạng → None (không mở trình duyệt)."""
    try:
        u = urlsplit((url or "").strip())
    except ValueError:
        return None
    if u.scheme != "https" or u.hostname != "accounts.google.com" or u.port not in (None, 443):
        return None
    if u.username is not None or u.password is not None:
        return None
    if u.path not in ("/o/oauth2/auth", "/o/oauth2/v2/auth"):
        return None
    q = parse_qs(u.query)
    # Máy tự bấm đồng ý, nên mã cấp quyền chỉ được phép gửi về đúng trang nhận của agy.
    if len(q.get("redirect_uri") or []) != 1 or not _CALLBACK_REGEX.match(q["redirect_uri"][0]):
        return None
    return (q.get("state") or [""])[0] or None


def la_callback(url: str, state: str) -> bool:
    """URL có đúng là callback của agy VỚI state của phiên này và mang `code` không."""
    try:
        if not _CALLBACK_REGEX.match(url or ""):
            return False
        q = parse_qs(urlsplit(url).query)
    except ValueError:
        return False
    return bool(state) and (q.get("state") or [""])[0] == state and bool((q.get("code") or [""])[0])


async def _co_thu_thach(page) -> bool:
    try:
        from .solvers.turnstile import is_challenge_showing

        return bool(await is_challenge_showing(page))
    except Exception:
        return False


async def start_agy_login(
    profile: str,
    email: str,
    password: str,
    auth_url: str,
    totp_secret: str = "",
    prefer_method: str = "auth",
) -> AgyLoginSession:
    """Khởi động nền: mở `auth_url` trong hồ sơ `profile` và bắt callback. Ném ValueError nếu URL không hợp lệ."""
    state = kiem_auth_url(auth_url)
    if state is None:
        raise ValueError("auth_url phải là URL OAuth của accounts.google.com kèm state")
    old = _tasks.pop(profile, None)
    if old and not old.done():
        old.cancel()
    session = AgyLoginSession(
        profile=profile,
        email=email,
        state="starting",
        message="Khởi tạo Chrome",
        totp_secret=totp_secret,
        prefer_method=prefer_method,
    )
    _sessions[profile] = session
    _tasks[profile] = asyncio.create_task(_run(session, password, auth_url.strip(), state))
    return session


async def _run(session: AgyLoginSession, password: str, auth_url: str, state: str) -> None:
    # Đánh dấu hồ sơ đang đăng nhập để việc khác không đóng trình duyệt giữa chừng (như gemini_web_login).
    pool.dau_dang_nhap(session.profile)
    try:
        await _run_inner(session, password, auth_url, state)
    finally:
        pool.xong_dang_nhap(session.profile)
    if session.state in ("success", "failed", "need_human"):
        try:
            await pool.close_profile(session.profile, bo_qua_khi_dang_nhap=True)
        except Exception:
            logger.debug("agy_login: close_profile bỏ qua", exc_info=True)


async def _bam_cap_quyen(page) -> bool:
    """Bấm nút đồng ý ở trang cấp quyền cuối. Trang này cũng ghi email như trang chọn tài khoản, nên xét nó trước; nhận theo mã khối
    của Google chứ không theo chữ trên nút (chữ đổi theo ngôn ngữ). `kiem_auth_url` đã buộc mã cấp quyền chỉ về trang nhận của agy."""
    try:
        nut = page.locator("#submit_approve_access button").first
        if not await nut.is_visible():
            return False
        await nut.click(timeout=5_000)
        return True
    except Exception:
        return False


async def _co_o_dang_nhap(page) -> bool:
    """Không nhầm nút Tiếp theo của ô đăng nhập với nút đồng ý."""
    try:
        return await page.locator(
            'input[type="email"]:visible, input#identifierId:visible, '
            'input[name="identifier"]:visible, input[autocomplete="username"]:visible, '
            'input[autocomplete="email"]:visible, input[type="password"]:visible, '
            'input[name="Passwd"]:visible, input[name="password"]:visible, '
            'input[autocomplete="current-password"]:visible'
        ).count() > 0
    except Exception:
        return False


async def noi_ngay(profile: str, email: str, password: str, auth_url: str) -> str:
    """Cấp quyền cho agy trong hồ sơ VỪA đăng nhập Google, trình duyệt còn mở. Trả URL callback; ném RuntimeError kèm lý do."""
    state = kiem_auth_url(auth_url)
    if state is None:
        raise RuntimeError("địa chỉ cấp quyền không hợp lệ")
    phu = AgyLoginSession(profile=profile, email=email)
    try:
        await asyncio.wait_for(_run_inner(phu, password, auth_url, state, mo_lai=False), HAN_NOI_NGAY_S)
    except asyncio.TimeoutError:
        raise RuntimeError("trang cấp quyền của Google không xong kịp") from None
    if phu.state != "success":
        raise RuntimeError(phu.error or phu.message)
    return phu.callback_url


async def _run_inner(session: AgyLoginSession, password: str, auth_url: str, state: str, mo_lai: bool = True) -> None:
    try:
        session.state = "starting"
        session.message = "Đang mở Chrome"
        ctx = await pool.get(profile=session.profile, headless=False, force_recreate=mo_lai)
        page = ctx.pages[0] if ctx.pages else await ctx.new_page()
        try:
            await page.bring_to_front()
        except Exception:
            pass

        bat: list[str] = []

        async def chan(route) -> None:
            url = route.request.url
            if la_callback(url, state):
                bat.append(url)
            try:
                await route.abort()  # không để trang antigravity.google tiêu mất mã dùng-một-lần
            except Exception:
                pass

        await page.route(_CALLBACK_REGEX, chan)
        session.state = "running"
        session.message = "Mở trang đồng ý của Google..."
        await page.goto(auth_url, wait_until="domcontentloaded", timeout=30_000)

        han = time.monotonic() + HAN_CHO_S
        da_nhap_mat_khau = False
        while not bat and time.monotonic() < han:
            if await _co_thu_thach(page):
                session.state = "need_captcha"
                session.message = "Gặp thử thách xác minh bảo mật — hãy mở noVNC để thao tác trực tiếp."
                if not mo_lai:
                    session.error = session.message
                    session.completed_at = time.time()
                    return
                # Người dùng cần thời gian mở noVNC và làm xong: chờ tới hết hạn chung.
                await asyncio.sleep(1.0)
                continue
            if session.state == "need_captcha":
                session.state = "running"
                session.message = "Mở trang đồng ý của Google..."
            thao_tac = False
            if tren_accounts(getattr(page, "url", "") or ""):
                da_bam = await _bam_cap_quyen(page)
                co_o_nhap = not da_bam and await _co_o_dang_nhap(page)
                if da_bam:
                    session.message = "Đã bấm đồng ý..."
                    thao_tac = True
                elif not co_o_nhap and await _pick_google_account(page, session.email):
                    session.message = "Đã chọn tài khoản Google (SSO)..."
                    thao_tac = True
                if not da_bam and not co_o_nhap and await click_google_oauth_consent(page, timeout=4.0):
                    session.message = "Đã bấm đồng ý..."
                    thao_tac = True
                if not thao_tac and not bat and not da_nhap_mat_khau:
                    da_nhap_mat_khau = True
                    session.message = "Google yêu cầu đăng nhập — dùng thông tin đã lưu..."
                    if not await do_google_login_steps(session, page, ctx, password, session.prefer_method):
                        # do_google_login_steps thường đã đặt need_*/failed; nếu không thì không để phiên kẹt ở «running».
                        if session.state in ("starting", "running"):
                            session.state = "failed"
                            session.error = "Đăng nhập Google không hoàn tất"
                        session.completed_at = session.completed_at or time.time()
                        return
                    session.completed_at = None
                    han = time.monotonic() + HAN_CHO_S
            if not bat:
                await asyncio.sleep(1.0)

        if bat:
            session.callback_url = bat[0]
            session.state = "success"
            session.message = "Đã lấy URL callback — đưa cho agy login"
        elif session.state == "need_captcha":
            session.error = "hết hạn chờ, hãy đăng nhập lại"
            session.message = session.error
        else:
            session.state = "failed"
            session.error = f"Hết {int(HAN_CHO_S)} s mà không thấy callback hợp lệ của agy"
        session.completed_at = time.time()

    except asyncio.CancelledError:
        session.state = "failed"
        session.error = "Bị huỷ (có yêu cầu đăng nhập mới)"
        session.completed_at = time.time()
        raise
    except Exception as exc:
        logger.exception("agy_login lỗi profile=%s", session.profile)
        session.state = "failed"
        session.error_code = ma_loi_ban(exc) or session.error_code
        # Thông báo lỗi của trình duyệt có thể chứa URL (kèm mã) — chỉ giữ tên kiểu lỗi.
        session.error = f"Lỗi trình duyệt: {type(exc).__name__}"
        session.completed_at = time.time()
