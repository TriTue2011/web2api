# NGUỒN: web2api (mã nội bộ, không thuộc nguồn c2a)
"""Đăng nhập tài khoản xAI ở accounts.x.ai rồi đồng ý cho Grok CLI của w2a dùng tài khoản đó.

Không mở grok.com: Grok CLI chỉ cần tài khoản ở accounts.x.ai. Trang nào đòi xác minh là người thật thì dừng cho người xử lý.
Mỗi bước chỉ điền một lần, vì điền lại mật khẩu hay mã sai là đốt lượt thử của tài khoản.
"""

from __future__ import annotations

import asyncio
import logging
import re
import time
from urllib.parse import parse_qs, urlsplit

from .auto_login import click_google_oauth_consent, do_google_login_steps, tren_accounts
from .browser_pool import pool
from .claude_web_login import _pick_google_account
from .nut_gui import bam_nut_gui
from .solvers.turnstile import is_challenge_showing

logger = logging.getLogger(__name__)

MAY_XAI = ("accounts.x.ai", "auth.x.ai")
#: Trang đứng yên chừng này sau khi đã làm hết phần của mình thì coi là kẹt.
DUNG_YEN_GIAY = 30.0
CHO_DUYET_GIAY = 6.0
CHO_TRANG_GIAY = 15.0
CHO_NGUOI_GIAY = 540.0

_NHIN = """() => {
    const hien = (e) => !!e && e.offsetParent !== null && !e.disabled && !e.closest('#onetrust-consent-sdk');
    const o = (s) => [...document.querySelectorAll(s)].some(hien);
    const chu = (e) => (e.innerText || e.getAttribute('aria-label') || e.value || '').trim().replace(/\\s+/g, ' ');
    return {
        nut: [...document.querySelectorAll('button, a[role="button"], input[type="submit"]')].filter(hien).map(chu).filter(Boolean).slice(0, 25),
        email: o('input[type="email"], input[name="email"]'), mk: o('input[type="password"]'),
        ma: o('input[autocomplete="one-time-code"], input[name="code"]'),
        ten: o('input[name="givenName"], input[name="familyName"], input[autocomplete="given-name"]'),
        cookie: !!document.querySelector('#onetrust-reject-all-handler')?.offsetParent,
        loi: [...document.querySelectorAll('[role="alert"]')].filter(hien).map(chu).join(' ').slice(0, 160),
        // Vùng kết quả riêng (tiêu đề/cảnh báo/trạng thái), không lấy chữ
        // toàn trang: xác nhận/lỗi cấp quyền nằm ở đây, phần còn lại của
        // trang có thể chứa nội dung riêng không được vào log/lỗi.
        ket_qua: [...document.querySelectorAll('h1, h2, [role="alert"], [role="status"]')]
            .filter(hien).map(chu).filter(Boolean).join(' ').slice(0, 300),
    };
}"""


async def _bam(page, chua: str) -> bool:
    """Bấm nút đang hiện có chữ khớp mẫu ``chua``, bỏ qua bảng cookie."""
    return bool(await page.evaluate(
        """(mau) => {
            const re = new RegExp(mau, 'i');
            for (const e of document.querySelectorAll('button, a[role="button"], input[type="submit"]')) {
                if (e.offsetParent === null || e.disabled || e.closest('#onetrust-consent-sdk')) continue;
                if (re.test((e.innerText || e.getAttribute('aria-label') || e.value || '').trim())) { e.click(); return true; }
            }
            return false;
        }""", chua))


async def _qua_google(session, page, password: str, da_lam: set[str]) -> None:
    if "google" not in da_lam:
        await _pick_google_account(page, session.email)
        await asyncio.sleep(2.0)
        if tren_accounts(page.url or "") and await page.locator(
                'input[type="password"]:visible, input[type="email"]:visible').count() > 0:
            da_lam.add("google")
            if not await do_google_login_steps(session, page, page.context, password, session.prefer_method):
                raise RuntimeError(session.error or "Google chưa cho đăng nhập")
    await click_google_oauth_consent(page, timeout=3.0)


async def _dien_ma(session, page) -> None:
    session.state = "need_code"
    session.message = "xAI đòi mã xác minh gửi về email hoặc ứng dụng xác thực — nhập mã để máy làm tiếp"
    han = time.time() + CHO_NGUOI_GIAY
    while not session.pending_code:
        if time.time() > han:
            raise RuntimeError("Không nhận được mã xác minh của xAI")
        await asyncio.sleep(1.0)
    ma, session.pending_code = session.pending_code, None
    session.state = "running"
    o = page.locator('input[autocomplete="one-time-code"]:visible, input[name="code"]:visible').first
    await o.fill(ma, timeout=8_000)
    await bam_nut_gui(page, o)


async def cap_quyen(session, page, password: str, cho_giay: float = 180.0) -> None:
    """Chạy tới khi xAI báo đã cho phép thiết bị. Không xong thì ném ``RuntimeError`` nói rõ dừng ở đâu."""
    ma_may = (parse_qs(urlsplit(session.lien_ket_url).query).get("user_code") or [""])[0]
    if urlsplit(session.lien_ket_url).hostname != "accounts.x.ai" or not ma_may:
        raise RuntimeError("Địa chỉ cấp quyền không phải của xAI")
    await page.goto(session.lien_ket_url, wait_until="domcontentloaded", timeout=45_000)
    da_lam: set[str] = set()
    truoc, tu_luc = None, time.time()
    han = time.time() + cho_giay
    loi_duyet = ""
    while time.time() < han:
        await asyncio.sleep(1.0)
        url = page.url or ""
        if tren_accounts(url):
            session.message = "Đăng nhập xAI bằng tài khoản Google..."
            await _qua_google(session, page, password, da_lam)
            truoc, tu_luc = None, time.time()
            continue
        if urlsplit(url).hostname not in MAY_XAI:
            continue
        try:
            t = await page.evaluate(_NHIN)
        except Exception:      # noqa: BLE001 - trang đang chuyển
            continue
        duong = urlsplit(url).path
        dau = (duong, t["email"], t["mk"], t["ma"], tuple(t["nut"]))
        if dau != truoc:
            truoc, tu_luc = dau, time.time()
            # Chữ trên nút có thể kèm email: bỏ trước khi ghi.
            logger.info("xai: %s email=%s mk=%s ma=%s nut=%s", duong, t["email"], t["mk"], t["ma"],
                        [n[:30] for n in t["nut"] if "@" not in n])
            if session.state == "need_manual":
                session.state = "running"
                han = time.time() + cho_giay
            continue      # cho trang đứng yên một nhịp rồi mới bấm
        if t["cookie"] and "cookie" not in da_lam:
            da_lam.add("cookie")
            await page.locator("#onetrust-reject-all-handler").click(timeout=5_000)
            continue
        if "cho_phep" in da_lam and not await _con_hoi(t):
            # Bấm xong xAI còn xử lý ở một trang trung gian; đóng trình duyệt lúc đó là hỏng lượt duyệt.
            # Chỉ coi là xong khi trang xác nhận rõ đã cấp quyền: trang lỗi cũng có chữ
            # và không còn nút Allow, nhận bừa là báo thành công giả.
            cho = time.time() - tu_luc
            ket_qua = " ".join(str(t.get("ket_qua") or "").split())
            # Lỗi được ưu tiên hơn xác nhận và không phải chờ đủ nhịp duyệt:
            # vùng kết quả vừa có chữ xác nhận vừa báo lỗi là chưa cấp quyền.
            # Chỉ vùng kết quả được vào thông báo lỗi; log không ghi chữ trang.
            if _la_loi_cap_quyen(ket_qua, t["loi"]):
                loi_duyet = _bo_email(ket_qua)[:160] or t["loi"]
                break
            if cho >= CHO_DUYET_GIAY and _la_xac_nhan_cap_quyen(ket_qua):
                logger.info("xai: đã xác nhận cấp quyền ở %s", duong)
                return
            if cho >= DUNG_YEN_GIAY:
                break
            continue
        da_co_ma = "ma" in da_lam
        if await _mot_buoc(session, page, password, t, duong, ma_may, da_lam):
            tu_luc = time.time()
            if "ma" in da_lam and not da_co_ma:
                # Chờ người nhập mã được tới CHO_NGUOI_GIAY, lâu hơn hạn chung:
                # gửi mã xong phải cấp lại hạn để đọc kết quả, không thì vòng
                # lặp hết hạn ngay dù mã nhập đúng lúc cho phép.
                han = time.time() + cho_giay
            continue
        if time.time() - tu_luc < DUNG_YEN_GIAY or session.state == "need_manual":
            continue
        if await is_challenge_showing(page):
            session.state = "need_manual"
            session.message = "xAI đòi xác minh là người thật. Mở màn hình trình duyệt, xử lý rồi để yên: máy tự làm tiếp."
            pool.ghi_nhan_xem()
            han = time.time() + CHO_NGUOI_GIAY
            continue
        break
    duong = urlsplit(page.url or "").path or "/"
    loi = ""
    try:
        loi = (await page.evaluate(_NHIN))["loi"]
    except Exception:      # noqa: BLE001
        pass
    loi = loi_duyet or loi
    raise RuntimeError(f"xAI chưa cho phép; trang dừng ở {duong}" + (f": {loi}" if loi else ""))


def _bo_email(chu: str) -> str:
    return " ".join("…" if "@" in tu else tu for tu in chu.split())


async def _con_hoi(t: dict) -> bool:
    return any(n.lower().startswith(("allow", "cho phép")) for n in t["nut"])


def _la_loi_cap_quyen(chu: str, loi: str) -> bool:
    """Trang sau khi bấm Allow báo lỗi (kể cả «Request could not be verified»)."""
    thap = f"{chu} {loi}".lower()
    return bool(loi) or any(mau in thap for mau in (
        "could not be verified", "unauthorized", "not authorized", "access denied",
        "authorization failed", "xác minh thất bại", "cấp quyền thất bại", "đã từ chối",
    ))


def _la_xac_nhan_cap_quyen(chu: str) -> bool:
    """Trang xác nhận rõ thiết bị đã được cấp quyền, không phải trang bất kỳ có chữ."""
    thap = chu.lower()
    return any(mau in thap for mau in (
        "device authorized", "authorization successful", "authorization complete",
        "successfully authorized", "đã cấp quyền cho thiết bị", "đã cho phép thiết bị",
        "cấp quyền thành công",
    ))


async def _mot_buoc(session, page, password: str, t: dict, duong: str, ma_may: str, da_lam: set[str]) -> bool:
    """Làm một việc trên trang đang hiện. ``False`` = không còn gì để làm, chờ trang chuyển."""
    if t["ten"]:
        raise RuntimeError("Tài khoản này chưa có ở xAI (trang đòi tạo tài khoản mới)")
    tren_may = duong.startswith("/oauth2/device")
    if not tren_may:
        da_lam.discard("ma_may")  # đăng nhập xong xAI đưa về lại trang mã thiết bị, phải gửi mã thêm lần nữa
    if await _con_hoi(t) and "cho_phep" not in da_lam:
        session.message = "Cho phép Grok CLI dùng tài khoản..."
        da_lam.add("cho_phep")
        # Trang tự chạy bước kiểm tra trong vài giây đầu. Bấm trước lúc đó thì xAI báo «Request could not be verified… Allow scripts».
        try:
            await page.wait_for_load_state("networkidle", timeout=CHO_TRANG_GIAY * 1000)
        except Exception:      # noqa: BLE001 - trang có thể gọi mạng đều đều, không bao giờ lặng hẳn
            pass
        nut = page.locator('button:visible:not(#onetrust-consent-sdk *)').filter(has_text=re.compile(r"^\s*(allow|cho phép)", re.I))
        await nut.first.click(timeout=8_000)
        return True
    if tren_may and "ma_may" not in da_lam:
        o = page.locator('input[autocomplete="one-time-code"]:visible').first
        if await o.count() > 0:
            if (await o.input_value()).replace("-", "") != ma_may.replace("-", ""):
                await o.fill(ma_may, timeout=5_000)
            da_lam.add("ma_may")
            await bam_nut_gui(page, o)
            return True
    if t["mk"] and "mk" not in da_lam:
        if session.method == "google" or not password:
            return False
        session.message = "Điền mật khẩu xAI..."
        da_lam.add("mk")
        o = page.locator('input[type="password"]:visible').first
        await o.fill(password, timeout=8_000)
        await bam_nut_gui(page, o)
        return True
    if t["email"] and "email" not in da_lam and session.method != "google":
        session.message = "Điền email xAI..."
        da_lam.add("email")
        o = page.locator('input[type="email"]:visible, input[name="email"]:visible').first
        await o.fill(session.email, timeout=8_000)
        await bam_nut_gui(page, o)
        return True
    if t["ma"] and not tren_may and "ma" not in da_lam:
        await _dien_ma(session, page)
        da_lam.add("ma")  # chỉ đánh dấu khi bước gửi mã đã hoàn tất
        return True
    if not (t["email"] or t["mk"]) and "cach" not in da_lam:
        # Trang chọn cách đăng nhập: mỗi cách một nút, chữ trên nút có tên của cách đó.
        if await _bam(page, "google" if session.method == "google" else r"\bemail\b"):
            da_lam.add("cach")
            return True
    return False
