# NGUỒN: TriTue2011/chatgpt2api@d879b034fa21 — captcha-solver/src/openai_native_login.py (chép từ c2a, KHÔNG viết lại; đã thay danh tính thật của nhà bằng ví dụ). Chỗ chỉnh cho web2api đánh dấu «# W2A:».
"""Đăng nhập ChatGPT bằng TÀI KHOẢN OPENAI GỐC — email + mật khẩu + TOTP.

Khác `chatgpt_login.py` ở chỗ nào
--------------------------------
`chatgpt_login.py` mở `auth.openai.com` rồi đi tìm nút "Continue with Google",
sau đó điền email/mật khẩu vào form của **Google**. Nó chỉ phục vụ tài khoản
Google.

Nhưng phần lớn tài khoản ChatGPT mua theo lô là tài khoản **OpenAI gốc**: email
và mật khẩu do OpenAI giữ, 2FA cũng của OpenAI. Địa chỉ email có thể là
`@gmail.com` hay `@icloud.com` — điều đó không nói lên gì cả, vì nó chỉ là địa
chỉ liên lạc chứ không phải danh tính đăng nhập. Đo thật 08/08/2026: một tài
khoản `@gmail.com` gõ vào ô "Địa chỉ email" của ChatGPT đi thẳng sang trang mật
khẩu của OpenAI rồi tới trang "Kiểm tra ứng dụng xác thực", không chạm Google
lần nào.

Bốn màn hình, tất cả trên miền của OpenAI:

    1. "Đăng nhập hoặc đăng ký"  → ô Địa chỉ email  → Tiếp tục
    2. "Nhập mật khẩu của bạn"   → ô Mật khẩu       → Tiếp tục
    3. "Kiểm tra ứng dụng xác thực của bạn" → mã 6 số → Tiếp tục
    4. về chatgpt.com            → lấy access token

Luồng này ĐƠN GIẢN HƠN đường Google: không nhảy miền, không có bước OAuth
consent, không phải dò nút giữa nhiều tab. Nên nó là module riêng chứ không phải
một nhánh nhồi thêm vào `chatgpt_login.py` — hàm ở đó đã dài 1778 dòng với một
loạt fallback chỉ đúng cho Google.

Về mã TOTP
----------
Mã 6 số chỉ đổi mỗi 30 giây. Sinh lại mã NGAY sau khi bị từ chối sẽ ra đúng con
số vừa bị từ chối, và ba lần thử cháy hết trong hai giây mà không thử được gì
mới. `_ma_moi()` chờ hết cửa sổ hiện tại rồi mới lấy mã kế tiếp.
"""

from __future__ import annotations

import asyncio
import base64
import json
import logging
import re
import time
from dataclasses import dataclass
from typing import Optional
from urllib.parse import parse_qs, urlsplit

from .auto_login import LoginSession
from .browser_pool import ma_loi_ban, pool
from .nut_gui import bam_nut_gui, cho_o_hien

try:
    import pyotp
    _CO_PYOTP = True
except ImportError:  # pragma: no cover - môi trường thiếu gói
    pyotp = None  # type: ignore
    _CO_PYOTP = False

logger = logging.getLogger(__name__)

_CHATGPT_HOME = "https://chatgpt.com/"
# Đo thật 09/08/2026 trên máy chủ: `https://auth.openai.com/u/login` KHÔNG còn
# là trang nhập email. Nó trả về màn chắn "Phiên của bạn đã kết thúc" — không có
# một thẻ <input> nào, chỉ có link "Đăng nhập" trỏ sang
# `chatgpt.com/auth/login_with`, mà đường đó lại rơi vào thử thách Cloudflare
# (`__cf_chl_rt_tk`) cũng không có ô nhập. Vào thẳng `/log-in` thì ra đúng trang
# "Chào mừng trở lại" với ô `input[name="email"]`.
_AUTH_LOGIN = "https://auth.openai.com/log-in"

# Ô email ở màn hình 1. Auth0 đổi `name`/`id` theo bản dựng nên bắt bằng nhiều
# dấu hiệu, ưu tiên cái cụ thể nhất trước.
_O_EMAIL = (
    'input[name="email"]',
    'input[id="email-input"]',
    'input[type="email"]',
    'input[autocomplete="username"]',
    'input[placeholder*="Địa chỉ email"]',
    'input[placeholder*="Email address"]',
)

_O_MAT_KHAU = (
    'input[name="password"]',
    'input[id="password"]',
    'input[type="password"]',
    'input[autocomplete="current-password"]',
)

# Ô mã 6 số ở màn hình 3. KHÔNG bắt `input[type="text"]` trần — trang này có thể
# còn ô email ẩn, điền mã vào đó thì hỏng mà không rõ vì sao.
_O_MA = (
    'input[autocomplete="one-time-code"]',
    'input[name="code"]',
    'input[id="code"]',
    'input[inputmode="numeric"]',
    'input[name="otp"]',
)

# Link "Đăng nhập" trên màn chắn "Phiên của bạn đã kết thúc" — xem `_qua_man_chan`.
_NUT_MAN_CHAN = (
    'a[href*="login_with"]',
    'a:has-text("Đăng nhập")',
    'a:has-text("Log in")',
)

# Chữ báo mã sai, để phân biệt "mã sai" với "trang chưa kịp chuyển".
_BAO_MA_SAI = ("không chính xác", "incorrect", "invalid", "không hợp lệ",
               "try again", "thử lại")

SO_LAN_THU_MA = 3
_LOI_NHAN_MA_EMAIL = "OpenAI gửi mã về email của tài khoản — nhập mã 6 số rồi bấm gửi"


@dataclass
class OpenAILoginSession(LoginSession):
    """Kết quả cần lấy là access token của chatgpt.com."""
    access_token: str = ""
    captured_email: str = ""
    access_token_preview: str = ""
    # W2A: mã đang chờ là mã gửi về hộp thư (không phải mã ứng dụng xác thực); w2a chỉ mở hộp thư khi cờ này bật.
    ma_qua_email: bool = False
    # W2A: địa chỉ OAuth do w2a sinh để nối tài khoản với Codex, và địa chỉ quay về có mã (hoặc lý do chưa nối được).
    lien_ket_url: str = ""
    lien_ket_callback: str = ""
    lien_ket_loi: str = ""
    # W2A: mã máy đọc được cho lỗi vĩnh viễn (vd. "account_deactivated"); rỗng với lỗi thường.
    error_code: str = ""

    def to_dict(self) -> dict:
        base = super().to_dict()
        base["error_code"] = self.error_code
        base["access_token_preview"] = self.access_token_preview
        base["captured_email"] = self.captured_email
        base["has_token"] = bool(self.access_token)
        base["ma_qua_email"] = self.ma_qua_email
        return base


_sessions: dict[str, OpenAILoginSession] = {}
_tasks: dict[str, asyncio.Task] = {}


def get_session(profile: str) -> Optional[OpenAILoginSession]:
    return _sessions.get(profile)


def submit_2fa_code(profile: str, code: str) -> bool:
    """Đường tay cho tài khoản KHÔNG có hạt giống TOTP."""
    session = _sessions.get(profile)
    if not session or session.state != "need_code":
        return False
    session.pending_code = code.strip()
    session.message = "Đã nhận mã, đang điền..."
    return True


def _ma_hien_tai(seed: str) -> str:
    return pyotp.TOTP(seed.replace(" ", "")).now()


async def _ma_moi(seed: str) -> str:
    """Chờ sang cửa sổ 30 giây kế tiếp rồi trả mã MỚI.

    Gọi `.now()` lại ngay sau khi mã bị từ chối chỉ ra đúng con số vừa bị từ
    chối — ba lần thử cháy hết trong hai giây mà chưa hề thử một mã khác.
    """
    con_lai = 30 - int(time.time()) % 30
    await asyncio.sleep(con_lai + 1)
    return _ma_hien_tai(seed)


async def _dien(page, selectors: tuple[str, ...], gia_tri: str,
                cho_giay: float = 20.0) -> bool:
    """Chờ ô xuất hiện, điền rồi gửi. True nếu điền được."""
    try:
        o = await cho_o_hien(page, selectors, cho_giay)
        await o.click(timeout=3000)
        await o.fill(gia_tri)
    except Exception:
        logger.debug("openai_login: không điền được ô")
        return False
    # W2A: gửi bằng nút của chính ô vừa điền; bấm nút gửi đầu tiên của trang là bấm vào «Tiếp tục với Google».
    await bam_nut_gui(page, o)
    return True


async def _qua_man_chan(page) -> bool:
    """Bấm qua màn chắn "Phiên của bạn đã kết thúc" nếu đang đứng ở đó.

    Đo thật 09/08/2026 trên máy chủ. Chỉ cần đã ghé `chatgpt.com` một lần — mà
    bước dò phiên sẵn có ở đầu luồng thì LUÔN ghé — là trang đăng nhập của
    OpenAI trả về màn chắn này thay vì form. Nó không có lấy một thẻ `<input>`
    nào, nên `_dien` chờ hết 6 selector × 20 giây rồi báo "không tìm thấy ô
    email"; đọc thông báo đó ai cũng tưởng bị Cloudflare chặn, nhưng không phải.

    Đã thử và LOẠI hai cách: đổi sang URL đăng nhập khác (cùng ra màn chắn), và
    xoá cookie trước khi vào (vẫn ra màn chắn). Đường đúng là bấm chính cái link
    "Đăng nhập" mà màn chắn đưa ra — bấm xong trang thành "Chào mừng trở lại"
    với ô email, vẫn ở nguyên URL cũ.
    """
    try:
        if await page.locator(_O_EMAIL[0]).first.count() > 0:
            return False          # đã là form đăng nhập, không có màn chắn nào
    except Exception:
        pass
    for sel in _NUT_MAN_CHAN:
        try:
            nut = page.locator(sel).first
            if await nut.count() > 0 and await nut.is_visible():
                await nut.click(timeout=5000)
                await asyncio.sleep(6.0)
                logger.info("openai_login: qua man chan phien ket thuc")
                return True
        except Exception:
            continue
    return False


async def _co_o_ma(page) -> bool:
    for sel in _O_MA:
        try:
            if await page.locator(sel).first.count() > 0:
                return True
        except Exception:
            continue
    return False


def _duong(page) -> str:
    return urlsplit(page.url or "").path.rstrip("/") or "/"


async def _tieu_de(page) -> str:
    """Tiêu đề trang, bỏ email và chữ số để an toàn khi ghi nhật ký."""
    try:
        chu = await page.locator("h1:visible, h2:visible").first.inner_text(timeout=2_000)
    except Exception:
        return "(không đọc được tiêu đề)"
    return " ".join("…" if "@" in t or any(c.isdigit() for c in t) else t for t in chu.split())[:120]


async def _o_nhap_hong(page) -> bool:
    """Trang đánh dấu ô nhập hỏng: không phụ thuộc ngôn ngữ."""
    try:
        return await page.locator('input[aria-invalid="true"]:visible').count() > 0
    except Exception:
        return False


# Tài khoản có gói nhóm mà vào không gian cá nhân thì chỉ thấy model gói miễn phí. Mục cá nhân dùng để nhận ra danh sách; chỉ chọn
# mục cùng loại thẻ, cùng độ sâu với nó, nên nút «quay lại», «trợ giúp» hay chân trang không bị bấm nhầm khi danh sách chỉ có cá nhân.
# `chi_hop_thoai`: ở chatgpt.com chỉ xét hộp thoại chọn, vì trang chính cũng có nút mang chữ «cá nhân» (Cá nhân hoá).
BAM_KHONG_GIAN = """(chi_hop_thoai) => {
    const goc = chi_hop_thoai ? document.querySelector('[role=dialog]') : document;
    if (!goc) return false;
    const muc = [...goc.querySelectorAll('button,a,div[role=button]')]
        .filter(b => b.offsetParent && !b.disabled && (b.innerText || '').trim());
    const rieng = b => /personal|cá nhân/i.test(b.innerText);
    const ca_nhan = muc.find(rieng);
    if (!ca_nhan && chi_hop_thoai) return false;
    const sau = (b, o) => { let n = 0; for (; b !== o; b = b.parentElement) n++; return n; };
    let nhom = null;
    for (let o = ca_nhan && ca_nhan.parentElement; o && !nhom && o !== document.body; o = o.parentElement)
        nhom = muc.find(b => o.contains(b) && !rieng(b) && b.tagName === ca_nhan.tagName && sau(b, o) === sau(ca_nhan, o)) || null;
    const b = nhom || ca_nhan || muc[0];
    if (!b) return false;
    b.click();
    return true;
}"""


async def _chon_khong_gian(page) -> bool:
    """Trang «Chọn một không gian làm việc» của OpenAI: vào không gian nhóm nếu có, rồi tới cá nhân. True nếu đã bấm."""
    o = urlsplit(page.url or "")
    if o.hostname != "auth.openai.com" or o.path.rstrip("/") != "/workspace":
        return False
    try:
        chon = await page.evaluate(BAM_KHONG_GIAN, False)
    except Exception:
        return False
    if chon:
        logger.info("openai_login: đã chọn không gian làm việc")
        await asyncio.sleep(2.0)
    return bool(chon)


async def _cho_roi_openai(page, *, dung_o_ma: bool = False, cho_giay: float = 40.0) -> None:
    """Đợi auth.openai.com tự chuyển đi sau khi gửi một ô. Dừng sớm khi trang báo lỗi, hoặc (`dung_o_ma`) khi hiện ô mã."""
    han = time.time() + cho_giay
    while time.time() < han and urlsplit(page.url or "").hostname == "auth.openai.com":
        if (dung_o_ma and await _co_o_ma(page)) or await _o_nhap_hong(page) or await _loi_openai(page):
            return
        await _chon_khong_gian(page)
        await asyncio.sleep(1.0)


async def _bao_sai(page) -> bool:
    if await _o_nhap_hong(page):
        return True
    try:
        chu = (await page.inner_text("body")).lower()
    except Exception:
        return False
    return any(h in chu for h in _BAO_MA_SAI)


# W2A: Giữ kết quả một lúc sau khi hoàn tất cả bước nối Codex.
_GIU_KET_QUA_GIAY = 300.0


def _het_han_phien(session: OpenAILoginSession) -> None:
    if _sessions.get(session.profile) is session:
        _sessions.pop(session.profile, None)
    session.access_token = session.access_token_preview = ""
    session.totp_secret = session.lien_ket_url = session.lien_ket_callback = ""
    session.pending_code = None


async def start_openai_login(
    profile: str,
    email: str,
    password: str,
    totp_secret: str = "",
    lien_ket_url: str = "",
) -> OpenAILoginSession:
    """Chạy nền việc đăng nhập một tài khoản OpenAI gốc."""
    cu = _tasks.pop(profile, None)
    if cu and not cu.done():
        cu.cancel()

    session = OpenAILoginSession(
        profile=profile,
        email=email,
        state="starting",
        message="Khởi tạo Chrome",
        totp_secret=totp_secret,
        lien_ket_url=lien_ket_url,
    )
    _sessions[profile] = session
    tac_vu = asyncio.create_task(_run(session, password))
    _tasks[profile] = tac_vu

    def da_xong(viec):
        if _tasks.get(profile) is viec:
            _tasks.pop(profile, None)
            viec.get_loop().call_later(_GIU_KET_QUA_GIAY, _het_han_phien, session)
        else:
            _het_han_phien(session)

    tac_vu.add_done_callback(da_xong)
    return session


async def _run(session: OpenAILoginSession, password: str) -> None:
    # Đánh dấu hồ sơ đang đăng nhập để việc khác (tạo ảnh/video Flow) không đóng
    # trình duyệt giữa chừng — đóng lúc đang mở trang đăng nhập thì `page.goto`
    # chết với net::ERR_ABORTED.
    pool.dau_dang_nhap(session.profile)
    try:
        await _run_inner(session, password)
        if session.state == "success" and session.lien_ket_url:
            await _noi_codex(session, password)
    except asyncio.CancelledError:
        raise
    except Exception as exc:      # noqa: BLE001 - biên ngoài cùng của tác vụ nền
        session.state = "failed"
        session.error_code = ma_loi_ban(exc) or session.error_code
        session.error = str(exc)[:300]
        session.message = "Đăng nhập lỗi"
        session.completed_at = time.time()
        logger.exception("openai_login: that bai profile=%s", session.profile)
    finally:
        pool.xong_dang_nhap(session.profile)
    if session.state in ("success", "failed", "need_human"):
        try:
            await pool.close_profile(session.profile, bo_qua_khi_dang_nhap=True)
        except Exception:
            logger.debug("close_profile sau onboard bo qua", exc_info=True)


async def _phien_da_chet(page, token: str) -> bool:
    """chatgpt.com vẫn đưa ra access token của phiên đã bị thu hồi (đo 23/12/2026: `token_revoked`), nên có token chưa phải là còn
    đăng nhập. Chỉ 401 mới là chết; lỗi khác thì coi như còn, tránh bắt đăng nhập lại vì mạng chập chờn."""
    try:
        return await page.evaluate(
            """async (t) => (await fetch('/backend-api/me', { headers: { Authorization: 'Bearer ' + t } })).status""", token) == 401
    except Exception:      # noqa: BLE001 - trang đang chuyển hoặc mất mạng
        return False


async def _run_inner(session: OpenAILoginSession, password: str) -> None:
    from .chatgpt_login import _email_trong_token, _scrape_chatgpt_token

    def email_dung(token, captured) -> Optional[str]:
        # W2A: Ưu tiên danh tính trong token cuối sau khi đổi không gian.
        email = (token and _email_trong_token(token)) or captured
        if email and email.strip() and email.strip().lower() == session.email.strip().lower():
            return email
        return None

    session.state = "starting"
    session.message = "Đang mở Chrome (headful → noVNC)"
    ctx = await pool.get(profile=session.profile, headless=False, force_recreate=True)
    pages = ctx.pages
    page = pages[0] if pages else await ctx.new_page()
    try:
        await page.bring_to_front()
    except Exception:
        pass

    # ── Hồ sơ đã đăng nhập sẵn? lấy token luôn, khỏi động vào mật khẩu ──
    session.state = "running"
    session.message = "Mở chatgpt.com..."
    await page.goto(_CHATGPT_HOME, wait_until="domcontentloaded", timeout=45_000)
    await asyncio.sleep(3.0)
    token, captured, preview = await _scrape_chatgpt_token(page)
    if token and await _phien_da_chet(page, token):
        logger.info("openai_login: phien cu da bi thu hoi, dang nhap lai")
        token = None
        for mien in ("chatgpt.com", "openai.com"):
            await ctx.clear_cookies(domain=re.compile(rf"(^|\.){re.escape(mien)}$"))
    captured = email_dung(token, captured)
    if token and not captured:
        # Phiên sẵn của tài khoản khác: bỏ cookie rồi đăng nhập đúng người được yêu cầu.
        logger.info("openai_login: phien san khong dung tai khoan, dang nhap lai")
        token = None
        for mien in ("chatgpt.com", "openai.com"):
            await ctx.clear_cookies(domain=re.compile(rf"(^|\.){re.escape(mien)}$"))
    if token:
        session.access_token = token
        session.captured_email = captured
        session.access_token_preview = preview or ""
        session.state = "success"
        session.message = "Hồ sơ đã có phiên ChatGPT — không cần đăng nhập lại"
        session.completed_at = time.time()
        return

    # ── Màn hình 1: email ──
    # Bắt đầu từ địa chỉ đăng nhập mà CHÍNH chatgpt.com cấp (NextAuth → auth.openai.com/api/accounts/
    # authorize): đăng nhập xong OpenAI mới trả phiên về chatgpt.com. Đo 30/09/2026 (chụp màn hình ảo):
    # vào thẳng auth.openai.com/log-in thì email + mật khẩu + TOTP đều qua mà chatgpt.com vẫn "Đăng
    # nhập / Đăng ký miễn phí"; mở authorize SAU đó thì OpenAI lại đòi /log-in — phiên kiểu kia vô dụng.
    # Code cũ quét nhầm cookie phiên mã hoá rồi báo thành công (17 tài khoản hotmail).
    session.message = "Mở trang đăng nhập OpenAI..."
    if not await _dua_phien_ve_chatgpt(page):
        await page.goto(_AUTH_LOGIN, wait_until="domcontentloaded", timeout=45_000)
    await asyncio.sleep(2.5)
    await _qua_man_chan(page)

    session.message = "Điền email..."
    if not await _dien(page, _O_EMAIL, session.email):
        raise RuntimeError(
            "Không tìm thấy ô email trên auth.openai.com — trang có thể đang "
            "chặn (Cloudflare) hoặc đã đổi giao diện. Mở noVNC xem màn hình.")

    # ── Màn hình 2: mật khẩu ──
    session.message = "Chờ bước mật khẩu..."
    # W2A: tài khoản đăng nhập bằng mã gửi về email thì sau email là ô MÃ, không có bước mật khẩu.
    buoc = await _cho_mot_trong(page, _O_MAT_KHAU, _O_MA)
    if buoc is _O_MA and password and await _chon_mat_khau(page):
        buoc = await _cho_mot_trong(page, _O_MAT_KHAU)
    if buoc is _O_MAT_KHAU:
        session.message = "Điền mật khẩu..."
        await _dien(page, _O_MAT_KHAU, password)
        # W2A: đợi trang trả lời xong mật khẩu (sang ô mã, hoặc về chatgpt.com) thay vì đếm giờ cứng: rời trang giữa chừng là
        # huỷ lượt đăng nhập đang gửi.
        await _cho_roi_openai(page, dung_o_ma=True)
        if _duong(page).rstrip("/").endswith("/password") and await _o_nhap_hong(page):
            session.error_code = "sai_mat_khau"
            raise RuntimeError("OpenAI báo mật khẩu không đúng")
    elif buoc is _O_MA:
        await _cho_ma_nhap_tay(session, page, _LOI_NHAN_MA_EMAIL)
    else:
        dang_o = (page.url or "").split("?")[0]
        raise RuntimeError(f"Sau bước email, trang không hỏi mật khẩu cũng không hỏi mã. Đang dừng ở {dang_o}")

    # ── Màn hình 3: mã xác thực (chỉ khi tài khoản bật 2FA) ──
    # W2A: có tài khoản bị hỏi hai mã liền nhau, mã 2FA rồi mã gửi về email (đo 27/12/2026). Mỗi trang chỉ qua một lần.
    da_qua: set[str] = set()
    while await _co_o_ma(page) and _duong(page) not in da_qua:
        da_qua.add(_duong(page))
        await _qua_buoc_2fa(session, page)
        await _cho_roi_openai(page, dung_o_ma=True)

    # ── Màn hình 4: về chatgpt.com, lấy token ──
    session.message = "Đang lấy token..."
    await _cho_roi_openai(page)
    da_bam_lai = False
    for lan in range(6):
        await asyncio.sleep(5.0 if lan else 1.5)
        logger.info("openai_login: lay token o %s", (page.url or "").split("?")[0])
        loi = await _loi_openai(page)
        if loi:
            # Trang lỗi của chính OpenAI (vd account_deactivated — tài khoản bị xoá/vô hiệu hoá). Đo
            # 30/09/2026: 17 tài khoản hotmail đứng ở trang này; code cũ bỏ qua nó, sang chatgpt.com, quét
            # nhầm cookie phiên rồi báo thành công.
            _dat_loi_openai(session, loi)
            return
        token, captured, preview = await _scrape_chatgpt_token(page)
        captured = email_dung(token, captured)
        if token and captured:
            session.access_token = token
            session.captured_email = captured
            session.access_token_preview = preview or ""
            session.state = "success"
            session.message = f"Lấy token thành công ({session.captured_email})"
            session.completed_at = time.time()
            logger.info("openai_login: xong profile=%s", session.profile)
            return
        if "chatgpt.com" not in (page.url or ""):
            try:
                await page.goto(_CHATGPT_HOME, wait_until="domcontentloaded",
                                timeout=45_000)
            except Exception:
                pass
        elif not da_bam_lai and await _dua_phien_ve_chatgpt(page):
            # Vẫn chưa về chatgpt.com (vd phải đi đường dự phòng /log-in): thử luồng của chatgpt.com
            # một lần — auth.openai.com còn phiên hợp lệ thì tự chuyển về.
            da_bam_lai = True
            session.message = "Đưa phiên OpenAI về chatgpt.com..."
            if urlsplit(page.url or "").hostname == "auth.openai.com" and _duong(page).startswith("/log-in"):
                # W2A: OpenAI đòi đăng nhập lại từ đầu nghĩa là không có phiên nào để chờ; dừng và đóng ngay.
                raise RuntimeError("OpenAI không giữ phiên vừa đăng nhập, lại đòi đăng nhập từ đầu")

    raise RuntimeError(
        "Đăng nhập xong nhưng không lấy được access token. Mở noVNC xem trang "
        "đang dừng ở đâu — thường là còn một bước xác minh nữa.")


async def _noi_codex(session: OpenAILoginSession, password: str) -> None:
    """W2A: mở trang cấp quyền Codex bằng chính phiên vừa đăng nhập, đồng ý, rồi giữ địa chỉ quay về cho w2a đổi lấy
    phiên. Không nối được thì phiên ChatGPT vẫn giữ, kèm lý do."""
    session.state = "running"
    session.message = "Đang nối tài khoản với Codex..."
    try:
        ctx = await pool.get(profile=session.profile, headless=False)
        page = await ctx.new_page()
        session.lien_ket_callback = await _dong_y_codex(session, page, password)
    except RuntimeError as exc:
        session.lien_ket_loi = str(exc)[:200]
    except Exception as exc:      # noqa: BLE001 - lời lỗi của trình duyệt có thể chứa địa chỉ kèm mã
        session.lien_ket_loi = f"Trình duyệt lỗi ({type(exc).__name__})"
    logger.info("openai_login: noi codex %s", session.lien_ket_loi or "xong")
    session.state = "success"
    # Chỉ có địa chỉ quay về, chưa có xác nhận đổi mã thành phiên:
    # không báo «Đã nối Codex» khi việc đổi mã chưa được xác nhận.
    session.message = "Đã nhận địa chỉ quay về Codex" if session.lien_ket_callback else session.lien_ket_loi
    session.completed_at = time.time()


# Mã trả về w2a khi OpenAI đòi gắn số điện thoại trước khi cấp quyền Codex: máy không có số để điền.
CAN_SO_DIEN_THOAI = "can_so_dien_thoai"


async def _dong_y_codex(session: OpenAILoginSession, page, password: str, cho_giay: float = 90.0) -> str:
    from .codex_google_onboard import _bam_tiep_tuc, _pick_account_or_other
    from .auto_login import click_google_oauth_consent, tren_accounts
    from .claude_web_login import _pick_google_account
    from .solvers.turnstile import is_challenge_showing

    ve: list[str] = []
    loi_ve: list[bool] = []
    cac_state = parse_qs(urlsplit(session.lien_ket_url or "").query, keep_blank_values=True).get("state") or []
    if len(cac_state) != 1 or not cac_state[0].strip():
        raise RuntimeError("Địa chỉ cấp quyền Codex thiếu state của lượt này")
    state_yeu_cau = cac_state[0]

    def _bat(yc) -> None:
        # Chỉ nhận callback đúng đích, có một mã và state khớp lượt này.
        o = urlsplit(yc.url or "")
        if (o.scheme, o.netloc.lower(), o.path) != ("http", "localhost:1455", "/auth/callback"):
            return
        tham_so = parse_qs(o.query, keep_blank_values=True)
        if tham_so.get("state") != [state_yeu_cau]:
            return
        if "error" in tham_so:
            # Lỗi cố định, không lặp dữ liệu từ địa chỉ quay về.
            loi_ve.append(True)
            return
        ma = tham_so.get("code", [])
        if len(ma) != 1 or not ma[0].strip():
            return
        ve.append(yc.url)

    page.on("request", _bat)
    try:
        await page.goto(session.lien_ket_url, wait_until="domcontentloaded", timeout=45_000)
    except Exception:
        if loi_ve:
            raise RuntimeError("OpenAI từ chối cấp quyền Codex") from None
        if not ve:
            raise
    # Mỗi bước chỉ điền một lần: điền lại mật khẩu hay mã sai là đốt lượt thử của tài khoản.
    da_lam: set[tuple[str, ...]] = set()
    so_bam, duong_ma = 0, ""
    han = time.time() + cho_giay
    while time.time() < han and not ve and not loi_ve:
        await asyncio.sleep(1.0)
        o = urlsplit(page.url or "")
        if tren_accounts(page.url or ""):
            # Tài khoản đăng nhập bằng Google: phiên Google có sẵn trong hồ sơ, chỉ chọn tài khoản và đồng ý.
            await _pick_google_account(page, session.email)
            await click_google_oauth_consent(page, timeout=2.0)
            continue
        if o.hostname != "auth.openai.com":
            continue
        if await is_challenge_showing(page):
            raise RuntimeError("OpenAI đòi xác minh là người thật ở bước cấp quyền Codex")
        loi = await _loi_openai(page)
        if loi:
            raise RuntimeError(f"OpenAI báo lỗi error_code={loi[0]}: {loi[1]}")
        if o.path.rstrip("/").endswith("/add-phone"):
            raise RuntimeError(CAN_SO_DIEN_THOAI)
        if await _chon_khong_gian(page):
            continue
        buoc = await _cho_mot_trong(page, _O_MA, _O_MAT_KHAU, _O_EMAIL, cho_giay=0.5)
        if buoc is not None:
            if buoc in da_lam:
                if buoc is _O_MA and _duong(page) != duong_ma:
                    # Mã 2FA đã được nhận mà còn trang mã khác (tin nhắn, thư): máy không có mã đó.
                    duong_ma = _duong(page)
                    await _cho_ma_nhap_tay(session, page, f"OpenAI đòi thêm một mã nữa: {await _tieu_de(page)}")
                    session.state = "running"
                    han = time.time() + cho_giay
                continue
            da_lam.add(buoc)
            if buoc is _O_EMAIL:
                await _dien(page, _O_EMAIL, session.email)
            elif buoc is _O_MAT_KHAU:
                await _dien(page, _O_MAT_KHAU, password)
            elif password and _O_MAT_KHAU not in da_lam and await _chon_mat_khau(page):
                da_lam.discard(_O_MA)
            else:
                duong_ma = _duong(page)
                await _qua_buoc_2fa(session, page)
                session.state = "running"
                han = time.time() + cho_giay
        elif "choose-an-account" in o.path:
            await _pick_account_or_other(page, session.email, where="openai-chooser")
        elif "consent" in o.path and so_bam < 5:
            nut = page.locator('button:has-text("Tiếp tục"), button:has-text("Continue"), button[type="submit"]')
            if await nut.count():
                so_bam += 1
                await _bam_tiep_tuc(page, nut.last)
        else:
            continue
        await asyncio.sleep(2.0)
    if loi_ve:
        raise RuntimeError("OpenAI từ chối cấp quyền Codex")
    if not ve:
        raise RuntimeError(f"OpenAI chưa cấp quyền Codex; trang dừng ở {urlsplit(page.url or '').path or '/'}")
    return ve[0]


async def _loi_openai(page) -> tuple[str, str] | None:
    """Trang lỗi của auth.openai.com: mã nằm trong ``payload`` của địa chỉ hoặc ở dòng ``error_code: <mã>`` — trả (mã, câu giải thích)."""
    o = urlsplit(page.url or "")
    if o.hostname != "auth.openai.com":
        return None
    ma = _ma_trong_payload(o.query) if o.path == "/error" else ""
    try:
        # Đo 27/12/2026: trang báo khoá tài khoản để dòng error_code trong ô chữ chỉ đọc, innerText không có chữ của ô nhập.
        chu = await page.evaluate("""() => [document.body?.innerText || '', ...[...document.querySelectorAll('textarea[readonly]')].map(o => o.value)].join('\\n')""")
    except Exception:
        return None
    import re
    m = re.search(r"error_code:\s*([A-Za-z0-9_.-]+)", str(chu or ""))
    ma = ma or (m.group(1) if m else "")
    if not ma:
        return None
    giai_thich = next((d.strip() for d in str(chu).splitlines() if len(d.strip()) > 30), "")
    return ma, giai_thich[:160]


def _ma_trong_payload(query: str) -> str:
    try:
        tho = parse_qs(query)["payload"][0]
        ma = json.loads(base64.urlsafe_b64decode(tho + "=" * (-len(tho) % 4))).get("errorCode")
    except Exception:
        return ""
    return ma[:80] if isinstance(ma, str) else ""


def _dat_loi_openai(session, loi: tuple[str, str]) -> None:
    """Tài khoản bị xoá hay vô hiệu hoá thì báo đích danh và thôi thử lại; lỗi khác giữ nguyên lời của OpenAI."""
    if loi[0] == "account_deactivated":
        session.state, session.error = "need_human", "tai_khoan_bi_khoa"
        session.error_code = "account_deactivated"
        session.message = "OpenAI báo tài khoản này đã bị xoá hoặc vô hiệu hoá"
    else:
        session.state, session.error = "failed", f"OpenAI báo lỗi error_code={loi[0]}: {loi[1]}"
    session.completed_at = time.time()


async def _dua_phien_ve_chatgpt(page) -> bool:
    """chatgpt.com chưa đăng nhập: xin chính chatgpt.com (NextAuth) địa chỉ đăng nhập qua OpenAI rồi mở nó —
    auth.openai.com đã có phiên thì tự chuyển về chatgpt.com kèm phiên. True = đã mở được địa chỉ đó."""
    try:
        kq = await page.evaluate(
            """async () => {
                const pv = await (await fetch('/api/auth/providers', {credentials: 'include'})).json();
                const ten = Object.keys(pv || {});
                const id = ten.includes('openai') ? 'openai' : (ten.find(k => k !== 'google' && k !== 'apple'
                           && k !== 'microsoft-entra-id' && k !== 'email') || ten[0] || 'openai');
                const c = await (await fetch('/api/auth/csrf', {credentials: 'include'})).json();
                const r = await fetch('/api/auth/signin/' + id, {
                    method: 'POST', credentials: 'include',
                    headers: {'Content-Type': 'application/x-www-form-urlencoded'},
                    body: new URLSearchParams({csrfToken: c.csrfToken, callbackUrl: 'https://chatgpt.com/',
                                               json: 'true'})});
                let j = {};
                try { j = await r.json(); } catch (e) {}
                return {providers: ten, id: id, status: r.status, url: j.url || ''};
            }""")
    except Exception as exc:
        logger.info("openai_login: xin dia chi dang nhap cua chatgpt.com loi: %s", str(exc)[:200])
        return False
    url = str((kq or {}).get("url") or "")
    logger.info("openai_login: nextauth providers=%s id=%s status=%s url=%s", (kq or {}).get("providers"),
                (kq or {}).get("id"), (kq or {}).get("status"), url.split("?")[0])
    if not url.startswith("https://"):
        return False
    try:
        await page.goto(url, wait_until="domcontentloaded", timeout=45_000)
        await asyncio.sleep(4.0)
    except Exception:
        return False
    logger.info("openai_login: sau nextauth trang dung o %s", (page.url or "").split("?")[0])
    return True


async def _cho_mot_trong(page, *nhom: tuple[str, ...], cho_giay: float = 30.0) -> tuple[str, ...] | None:
    """Nhóm ô nào hiện ra trước."""
    han = time.time() + cho_giay
    while time.time() < han:
        for ds in nhom:
            for sel in ds:
                try:
                    if await page.locator(sel).first.is_visible():
                        return ds
                except Exception:
                    break  # trang đang chuyển
        await asyncio.sleep(0.5)
    return None


def _la_ma_email(page) -> bool:
    return urlsplit(page.url or "").path.rstrip("/").endswith("/email-verification")


async def _chon_mat_khau(page) -> bool:
    """Trang chờ mã email có đường dẫn sang bước mật khẩu (đo trên trang thật 23/12/2026): bấm nó. True = đã bấm."""
    nut = page.locator('a[href*="/log-in/password"]').first
    try:
        if not await nut.is_visible():
            return False
        await nut.click(timeout=5_000)
        return True
    except Exception:
        logger.debug("openai_login: khong bam duoc loi mat khau", exc_info=True)
        return False


async def _cho_ma_nhap_tay(session: OpenAILoginSession, page, loi_nhan: str) -> None:
    """Dừng ở `need_code` cho giao diện hiện ô nhập, tối đa 10 phút."""
    session.ma_qua_email = loi_nhan is _LOI_NHAN_MA_EMAIL
    session.state = "need_code"
    session.message = loi_nhan
    da_thay, vang = False, 0
    for _ in range(600):
        await asyncio.sleep(1.0)
        # W2A: ô mã đã hiện rồi biến mất = người đã nhập thẳng trên màn hình trình duyệt.
        co = await _co_o_ma(page)
        da_thay, vang = da_thay or co, 0 if co else vang + 1
        if da_thay and vang >= 3 and not session.pending_code:
            session.state = "running"
            return
        if session.pending_code:
            ma, session.pending_code = session.pending_code, None
            session.state = "running"
            await _dien(page, _O_MA, ma, cho_giay=5.0)
            await asyncio.sleep(4.0)
            if await _bao_sai(page) and await _co_o_ma(page):
                raise RuntimeError("Mã vừa nhập không được nhận")
            return
    raise RuntimeError("Hết thời gian chờ nhập mã")


async def _qua_buoc_2fa(session: OpenAILoginSession, page) -> None:
    """Điền mã 6 số. Có hạt giống thì tự sinh, không thì chờ người nhập."""
    if _la_ma_email(page):
        # W2A: ô này chờ mã trong hộp thư; điền mã TOTP vào là đốt lượt thử của tài khoản.
        await _cho_ma_nhap_tay(session, page, _LOI_NHAN_MA_EMAIL)
        return
    seed = (session.totp_secret or "").strip()

    if not seed or not _CO_PYOTP:
        await _cho_ma_nhap_tay(session, page, "Tài khoản bật 2FA nhưng chưa có hạt giống TOTP — nhập mã 6 số thủ công")
        return

    duong = _duong(page)
    for lan in range(SO_LAN_THU_MA):
        ma = _ma_hien_tai(seed) if lan == 0 else await _ma_moi(seed)
        session.message = f"Điền mã xác thực (lần {lan + 1})"
        # KHÔNG ghi mã ra log: nó còn sống tới hết cửa sổ 30 giây, và log thường
        # được gửi đi nơi khác.
        logger.info("openai_login: dien ma TOTP lan %d profile=%s",
                    lan + 1, session.profile)
        if not await _dien(page, _O_MA, ma, cho_giay=15.0):
            raise RuntimeError("Không tìm thấy ô nhập mã xác thực")
        # Qua được thì trang tự chuyển đi. Ô mã biến mất mà chưa chuyển là còn đang gửi: đo 26/12/2026, rời trang lúc đó thì
        # OpenAI bỏ lượt xác minh và đòi đăng nhập lại từ đầu. Chỉ thử mã kế khi trang thật sự báo sai.
        # Hỏi ô mã SAU câu báo sai: trang có thể vừa chuyển sang trang lỗi, mà trang lỗi cũng có chữ «Thử lại».
        for _ in range(45):
            await asyncio.sleep(1.0)
            if _duong(page) != duong or await _loi_openai(page):
                return
            if await _bao_sai(page) and await _co_o_ma(page):
                break
        else:
            raise RuntimeError(f"OpenAI vẫn đòi mã sau khi đã điền mã 2FA; trang {duong} ghi: {await _tieu_de(page)}")

    session.error_code = "sai_khoa_2fa"
    raise RuntimeError(f"OpenAI từ chối mã 2FA {SO_LAN_THU_MA} lần liên tiếp: khoá 2FA đã lưu không phải của tài khoản này")
