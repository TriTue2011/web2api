# NGUỒN: TriTue2011/chatgpt2api@d879b034fa21 — captcha-solver/src/github_codex_onboard.py (chép từ c2a, KHÔNG viết lại; đã thay danh tính thật của nhà bằng ví dụ). Chỗ chỉnh cho web2api đánh dấu «# W2A:».
import asyncio
import hashlib
import html
import imaplib
import email
import email.message
import re
import time
import email.utils
import logging
from threading import Lock
from urllib.parse import parse_qs, urlparse
from datetime import datetime, timezone
from typing import Any, Optional
from pydantic import BaseModel
from .auto_login import tren_accounts  # W2A: nhận trang Google theo tên máy chủ
from .browser_pool import pool

logger = logging.getLogger(__name__)

class CodexOnboardReq(BaseModel):
    auth_url: str
    github_email: str
    github_password: str
    gmail_email: str
    gmail_app_password: str

# Miền gửi mã theo từng nhà cung cấp.
_MIEN_GUI_MA = {
    "github": ("github.com",),
    "openai": ("openai.com",),
    "microsoft": ("microsoft.com", "microsoftonline.com", "live.com", "outlook.com"),
}

_MAY_MICROSOFT = (
    "login.live.com",
    "login.microsoftonline.com",
    "login.microsoft.com",
    "account.live.com",
    "signup.live.com",
    "account.microsoft.com",
)


def _may(url: str) -> str:
    try:
        return (urlparse(url or "").hostname or "").lower()
    except ValueError:
        return ""


def _url_sach(url: str) -> str:
    try:
        p = urlparse(url or "")
        if not p.scheme or not p.hostname:
            return ""
        cong = f":{p.port}" if p.port else ""
        return f"{p.scheme}://{p.hostname}{cong}{p.path}"
    except ValueError:
        return ""


def _loi_sach(e: BaseException) -> str:
    # Ngoại lệ trình duyệt có thể chứa cả mã vừa điền.
    return type(e).__name__


def _thong_tin_chuyen_tiep(than: str) -> tuple[str, str]:
    # Giữ địa chỉ trong liên kết mailto trước khi bỏ thẻ HTML.
    than = re.sub(r"""(?is)<a\b[^<>]*?href\s*=\s*["']?mailto:([^"'?\s<>]+)[^<>]*>.*?</a>""",
                  r" \1 ", than or "")
    # Xuống dòng trong mã nguồn cạnh thẻ chỉ là khoảng trắng của HTML, đừng tính thành dòng trống.
    than = re.sub(r"(?i)(?:\r?\n[ \t]*)?(?:<br\s*/?>|</(?:div|p|tr)\s*>)\s*", "\n", than)
    gui = ""
    for dong in than.splitlines():
        sach = html.unescape(re.sub(
            r"</?[A-Za-z][A-Za-z0-9]*(\s[^<>]*)?/?>", " ", dong)).strip()
        truong = re.match(
            r"(from|từ|de|sent|đã gửi|envoyé|date|ngày|to|đến|tới|à|cc|subject|chủ đề|objet)\s*:\s*(.*)",
            sach, re.I,
        )
        if not truong:
            # Không ghép người gửi và người nhận của hai khối khác nhau.
            gui = ""
            continue
        ten, gia_tri = truong.groups()
        ten = ten.lower()
        if ten in ("from", "từ", "de"):
            gui = gia_tri
        elif ten in ("subject", "chủ đề", "objet"):
            gui = ""
        elif ten in ("to", "đến", "tới", "à"):
            return gui, gia_tri
    return "", ""


def _nguoi_gui_hop_le(msg, nha_cung_cap: str | None = None, *,
                      gui_goc: str = "") -> bool:
    # Chỉ miền của địa chỉ người gửi thật, không khớp tên hiển thị.
    dia_chi = email.utils.parseaddr(str(msg.get("From", "")))[1].lower()
    mien = dia_chi.rpartition("@")[2]
    if gui_goc:
        # Địa chỉ Outlook chuyển tiếp có thể khác bí danh nhận mã.
        if mien not in ("outlook.com", "hotmail.com", "live.com", "msn.com"):
            if not _nguoi_gui_hop_le(msg, nha_cung_cap):
                return False
        # Trường From gốc chỉ để lọc nhà cung cấp, không xác thực người gửi.
        mien = email.utils.parseaddr(gui_goc)[1].lower().rpartition("@")[2]
    # Chỉ đúng miền cho phép hoặc miền con của nó: miền kiểu
    # github.com.evil.example không được nhận.
    cac_mien = (_MIEN_GUI_MA[nha_cung_cap] if nha_cung_cap is not None
                else (h for nhom in _MIEN_GUI_MA.values() for h in nhom))
    return any(mien == h or mien.endswith("." + h) for h in cac_mien)


def _nguoi_nhan_khop(msg, nhan_goc: str, dich: str) -> bool:
    dich = (dich or "").strip().lower()
    if not dich:
        return True

    def dia_chi(cac_truong):
        ket_qua = set()
        for gia_tri in cac_truong:
            gia_tri = str(gia_tri).replace(";", ",")
            ket_qua.update(a.lower() for _, a in email.utils.getaddresses([gia_tri]) if "@" in a)
            # Thư chuyển tiếp có thể ghi a@x <mailto:a@x>.
            if not ket_qua:
                ket_qua.update(a.lower() for a in re.findall(
                    r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}", gia_tri))
        return ket_qua

    # Địa chỉ giao thư chung không được ghi đè người nhận mã gốc.
    if nhan_goc:
        return dich in dia_chi([nhan_goc])
    for nhom in (("To", "Cc"),
                 ("X-Original-To", "Envelope-To", "Delivered-To", "X-Forwarded-To")):
        nguoi_nhan = dia_chi(gia_tri for truong in nhom for gia_tri in msg.get_all(truong, []))
        if nguoi_nhan:
            return dich in nguoi_nhan
    return False


def _message_body(msg: email.message.Message) -> str:
    content = ""
    try:
        if msg.is_multipart():
            for part in msg.walk():
                if part.get_content_type() in ("text/plain", "text/html"):
                    raw = part.get_payload(decode=True)
                    if raw:
                        try:
                            content += raw.decode(errors="ignore") + "\n"
                        except Exception:
                            pass
        else:
            raw = msg.get_payload(decode=True)
            if raw:
                content = raw.decode(errors="ignore")
    except Exception:
        content = str(msg)
    return content


def _extract_code(content: str) -> Optional[str]:
    """Prefer standalone 6–8 digit codes (Microsoft often 6 or 7 digits)."""
    # Avoid matching years / long numbers embedded in URLs (#hex etc.)
    for pat in (
        r"(?:code|mã|ma|security code|verification code|one-time)[^\d]{0,40}(\d{6,8})\b",
        r"(?<!#)\b(\d{6,8})\b",
        r"(?<!#)\b(\d{6})\b",
    ):
        m = re.search(pat, content, re.IGNORECASE)
        if m:
            return m.group(1)
    return None


_thu_da_dung: set[tuple[str, str]] = set()
_khoa_thu_da_dung = Lock()


async def _fetch_imap_code(
    gmail_email: str,
    gmail_app_password: str,
    since_timestamp: float,
    target_email: str,
    max_wait: int = 120,
    *,
    nha_cung_cap: str | None = None,
) -> Optional[str]:
    """Poll shared Gmail IMAP for a verification code destined to target_email.

    Used for OpenAI passwordless, GitHub device verify, and Microsoft one-time codes.
    Account rows may omit per-line IMAP — caller passes the shared IMAP credentials.
    """
    deadline = time.monotonic() + max_wait
    target_l = (target_email or "").strip().lower()

    def con_lai():
        con = deadline - time.monotonic()
        if con <= 0:
            raise TimeoutError
        return min(30.0, con)

    def dat_han(mail):
        con = con_lai()
        if getattr(mail, "sock", None) is not None:
            mail.sock.settimeout(con)

    while time.monotonic() < deadline:
        try:
            def do_imap():
                mail = imaplib.IMAP4_SSL("imap.gmail.com", timeout=con_lai())
                try:
                    return _doc_imap(mail)
                finally:
                    try:
                        dat_han(mail)
                        mail.logout()
                    except Exception:
                        mail.shutdown()

            def _doc_imap(mail):
                dat_han(mail)
                mail.login(gmail_email, gmail_app_password)
                dat_han(mail)
                mail.select("inbox")
                # Cùng khoảng lệch cho thư chưa đọc và thư đã mở.
                moc = since_timestamp - 60
                for tieu_chi in ("(UNSEEN)", "ALL"):
                    dat_han(mail)
                    status, messages = mail.search(None, tieu_chi)
                    ids = messages[0].split() if messages and messages[0] else []
                    code = _quet_thu(mail, ids, moc)
                    if code:
                        return code
                return None

            def _quet_thu(mail, ids, moc):
                code_match = None
                for msg_id in sorted(ids, key=lambda x: int(x), reverse=True)[:25]:
                    dat_han(mail)
                    status, data = mail.fetch(msg_id, "(BODY.PEEK[])")
                    if not data or not data[0] or not isinstance(data[0], tuple):
                        continue
                    msg = email.message_from_bytes(data[0][1])

                    date_header = msg.get("Date")
                    if date_header:
                        try:
                            msg_date = email.utils.parsedate_to_datetime(date_header)
                            if msg_date.tzinfo is None:
                                msg_date = msg_date.replace(tzinfo=timezone.utc)
                            if msg_date.timestamp() < moc:
                                continue
                        except Exception:
                            pass

                    content = _message_body(msg)
                    gui_goc, nhan_goc = _thong_tin_chuyen_tiep(content)
                    if not _nguoi_gui_hop_le(msg, nha_cung_cap, gui_goc=gui_goc):
                        continue
                    if not _nguoi_nhan_khop(msg, nhan_goc, target_l):
                        continue

                    code = _extract_code(content)
                    if code:
                        ma_thu = (msg.get("Message-ID") or "").strip()
                        if not ma_thu:
                            ma_thu = hashlib.sha256(data[0][1]).hexdigest()
                        khoa = (gmail_email.strip().lower(), ma_thu)
                        with _khoa_thu_da_dung:
                            if khoa in _thu_da_dung:
                                continue
                        code_match = (code, khoa)
                        # Không ghi mã xác minh hay địa chỉ vào nhật ký.
                        logger.info("Đã tìm thấy mã xác minh trong thư khớp điều kiện")
                        try:
                            dat_han(mail)
                            mail.store(msg_id, "+FLAGS", "\\Seen")
                        except Exception:
                            pass
                        break

                return code_match

            tim_duoc = await asyncio.wait_for(
                asyncio.to_thread(do_imap), timeout=deadline - time.monotonic(),
            )
            if tim_duoc:
                code, khoa = tim_duoc
                # Chỉ đánh dấu đã dùng khi mã thật sự được giao: quá hạn giữa chừng thì lần sau vẫn lấy được.
                with _khoa_thu_da_dung:
                    if khoa not in _thu_da_dung:
                        _thu_da_dung.add(khoa)
                        return code
        except Exception as e:
            logger.warning("IMAP Error: %s", _loi_sach(e))
        con = deadline - time.monotonic()
        if con > 0:
            await asyncio.sleep(min(4, con))
    return None


async def _microsoft_click_onetime_code(page) -> bool:
    """On Microsoft password screen, switch to one-time code login if available."""
    selectors = [
        'a#idA_PWD_SwitchToOTC',
        '#idA_PWD_SwitchToOTC',
        'a[id*="SwitchToOTC"]',
        'a:has-text("Đăng nhập bằng mã dùng một lần")',
        'span:has-text("Đăng nhập bằng mã dùng một lần")',
        'button:has-text("Đăng nhập bằng mã dùng một lần")',
        'div[role="button"]:has-text("Đăng nhập bằng mã dùng một lần")',
        'a:has-text("Sign in with a one-time code")',
        'a:has-text("Use a one-time code")',
        'a:has-text("Send a code")',
        'a:has-text("Use your verification code")',
        'a:has-text("verification code")',
        'a:has-text("mã dùng một lần")',
        'a:has-text("one-time code")',
        'a:has-text("one time code")',
    ]
    for sel in selectors:
        try:
            loc = page.locator(sel)
            n = await loc.count()
            if n <= 0:
                continue
            el = loc.first
            try:
                await el.scroll_into_view_if_needed(timeout=3000)
            except Exception:
                pass
            # force=True: Microsoft sometimes overlays the pill button
            try:
                await el.click(timeout=5000, force=True)
            except Exception:
                try:
                    await el.evaluate("e => e.click()")
                except Exception:
                    continue
            logger.info("Microsoft: clicked one-time code option (%s)", sel)
            await asyncio.sleep(2.5)
            return True
        except Exception:
            continue
    # JS sweep: any clickable containing OTC text
    try:
        clicked = await page.evaluate(
            """() => {
              const re = /mã dùng một lần|one-time code|one time code|verification code|send a code/i;
              const nodes = Array.from(document.querySelectorAll('a,button,span,div[role="button"]'));
              for (const n of nodes) {
                const t = (n.innerText || n.textContent || '').trim();
                if (t && re.test(t) && t.length < 80) {
                  n.click();
                  return t;
                }
              }
              return null;
            }"""
        )
        if clicked:
            logger.info("Microsoft: đã bấm nút lấy mã dùng một lần")
            await asyncio.sleep(2.5)
            return True
    except Exception as exc:
        logger.warning("Microsoft: JS OTC click failed: %s", _loi_sach(exc))
    # Fallback: get_by_role
    try:
        for role in ("link", "button"):
            loc = page.get_by_role(role, name=re.compile(
                r"mã dùng một lần|one-time code|one time code|verification code|send a code",
                re.I,
            ))
            if await loc.count() > 0:
                await loc.first.click(force=True)
                await asyncio.sleep(2.5)
                return True
    except Exception:
        pass
    return False


def _is_ms_url(url: str) -> bool:
    # Đối chiếu đúng tên máy chủ HTTPS của Microsoft, không khớp
    # chuỗi con trong đường dẫn hay tên máy giả.
    try:
        p = urlparse(url or "")
    except ValueError:
        return False
    return p.scheme == "https" and (p.hostname or "").lower() in _MAY_MICROSOFT


def _page_looks_ms_password(content: str, url: str) -> bool:
    # Chữ trên trang chỉ có nghĩa khi máy chủ đúng là Microsoft:
    # trang OpenAI cũng có chữ nhập mật khẩu.
    if not _is_ms_url(url):
        return False
    c = content or ""
    return any(
        s in c
        for s in (
            "Nhập mật khẩu của bạn",
            "Nhập mật khẩu",
            "Enter your password",
            "Enter password",
            "idA_PWD_SwitchToOTC",
            "Đăng nhập bằng mã dùng một lần",
            "Sign in with a one-time code",
        )
    )


def _page_looks_deactivated(content: str, url: str) -> bool:
    """OpenAI 'Lỗi xác thực' — tài khoản đã bị xóa/vô hiệu hóa (account_deactivated).

    Đây là lỗi VĨNH VIỄN: OAuth callback sẽ KHÔNG BAO GIỜ tới, nên phải thoát
    ngay (đóng tab + sang account kế) thay vì treo hết thời gian chờ OAuth.
    Bắt theo đúng error_code OpenAI render trên trang."""
    c = content or ""
    cl = c.lower()
    return (
        "account_deactivated" in cl
        or "đã bị xóa hoặc vô hiệu hóa" in c
        or "has been deleted or deactivated" in cl
    )


async def _handle_microsoft_otc_flow(page, req: "CodexOnboardReq") -> dict[str, Any] | str | None:
    """None khi đã gửi mã, chuỗi khi chờ hoặc không cần mã, dict khi lỗi."""
    if not _is_ms_url(page.url or ""):
        return "chua_san_sang"
    if not (req.gmail_email and req.gmail_app_password):
        return {
            "state": "failed",
            "error": "Microsoft OTC cần IMAP Gmail dùng chung (điền ở form hàng loạt)",
        }

    # Email step (if still shown)
    if await page.locator('input[type="email"], input[name="loginfmt"]').count() > 0:
        try:
            await page.fill('input[type="email"], input[name="loginfmt"]', req.github_email)
            await page.click(
                'input[type="submit"], button:has-text("Next"), button:has-text("Tiếp"), '
                'input[value="Next"], input[value="Tiếp theo"]'
            )
            await asyncio.sleep(2.5)
        except Exception as exc:
            logger.warning("Microsoft email step: %s", _loi_sach(exc))

    if not _is_ms_url(page.url or ""):
        return "chua_san_sang"
    if not await _microsoft_click_onetime_code(page):
        # Nút lấy mã có thể hiện sau ô mật khẩu. Không dùng mật khẩu GitHub.
        if await page.locator('input[type="password"]:visible, input[name="passwd"]:visible').count() > 0:
            return "cho_nut_otc"
        # Đã có phiên, trang chỉ còn nút đồng ý: không cần mã dùng một
        # lần, để vòng chính bấm consent/Continue phía dưới.
        try:
            co_dong_y = await page.locator(
                'button:has-text("Authorize"), button[name="authorize"], '
                'button:has-text("Accept"), button:has-text("Chấp nhận"), '
                'button:has-text("Continue"), button:has-text("Tiếp tục"), '
                'button:has-text("Allow"), button:has-text("Đồng ý"), button[value="accept"], '
                'input[type="submit"][value="Accept"], input[type="submit"][value="Continue"]'
            ).count() > 0
        except Exception:
            co_dong_y = False
        if co_dong_y:
            return "khong_can_otc"
        return "chua_san_sang"  # biểu mẫu chưa dựng xong, thử lại sau

    # Sau khi bấm OTC có thể còn bước xác nhận gửi mã.
    if not _is_ms_url(page.url or ""):
        return "chua_san_sang"
    request_time = time.time() - 5
    for send_sel in (
        'button:has-text("Send code")',
        'button:has-text("Gửi mã")',
        'input[type="submit"][value="Next"]',
        'button:has-text("Next")',
        'button:has-text("Tiếp")',
        'button:has-text("Continue")',
        'button:has-text("Tiếp tục")',
    ):
        try:
            # Only click send if password field is gone (we left password form)
            if await page.locator('input[type="password"]').count() > 0:
                break
            loc = page.locator(send_sel)
            if await loc.count() > 0 and await loc.first.is_visible():
                # Avoid clicking "Tiếp tục" on empty code form — only if no otc input yet
                if await page.locator('input[name="otc"], input#iOttText, input[autocomplete="one-time-code"]').count() > 0:
                    break
                await loc.first.click()
                await asyncio.sleep(2.0)
                break
        except Exception:
            pass

    logger.info("Microsoft: đang chờ mã dùng một lần qua IMAP")
    code = await _fetch_imap_code(
        req.gmail_email, req.gmail_app_password, request_time, req.github_email, max_wait=150,
        nha_cung_cap="microsoft",
    )
    if not code:
        return {
            "state": "failed",
            "error": (
                "Không lấy được mã Microsoft (one-time) từ IMAP Gmail. "
                "Kiểm tra forward Outlook→Gmail + App Password."
            ),
        }
    if not _is_ms_url(page.url or ""):
        return "chua_san_sang"
    logger.info("Microsoft: đã lấy được mã dùng một lần từ IMAP")
    if not await _microsoft_fill_otp(page, code):
        try:
            await page.locator('input:visible').first.press_sequentially(code, delay=80)
            await page.keyboard.press("Enter")
            await asyncio.sleep(2.5)
        except Exception as exc:
            return {"state": "failed", "error": f"Đã có mã nhưng không điền form OTC: {type(exc).__name__}"}

    # Stay signed in?
    for stay in (
        'input[type="submit"][value="Yes"]',
        'button:has-text("Yes")',
        'button:has-text("Có")',
        '#idSIButton9',
    ):
        try:
            if await page.locator(stay).count() > 0 and await page.locator(stay).first.is_visible():
                await page.locator(stay).first.click()
                await asyncio.sleep(2.0)
                break
        except Exception:
            pass
    return None  # success path continues main loop


async def _microsoft_fill_otp(page, code: str) -> bool:
    """Fill Microsoft one-time code field and submit."""
    code_selectors = [
        'input[name="otc"]',
        'input#otc',
        'input[name="iOttText"]',
        'input#iOttText',
        'input[autocomplete="one-time-code"]',
        'input[inputmode="numeric"]',
        'input[type="tel"]',
        'input[aria-label*="code" i]',
        'input[aria-label*="mã" i]',
        'input[placeholder*="code" i]',
        'input[placeholder*="mã" i]',
    ]
    for sel in code_selectors:
        try:
            loc = page.locator(sel)
            if await loc.count() > 0 and await loc.first.is_visible():
                await loc.first.fill("")
                await loc.first.press_sequentially(code, delay=80)
                await asyncio.sleep(0.5)
                # Submit
                for btn in (
                    'input[type="submit"]',
                    'button[type="submit"]',
                    'button:has-text("Verify")',
                    'button:has-text("Xác minh")',
                    'button:has-text("Next")',
                    'button:has-text("Tiếp")',
                    'button:has-text("Continue")',
                    'button:has-text("Sign in")',
                    'button:has-text("Đăng nhập")',
                ):
                    if await page.locator(btn).count() > 0:
                        await page.locator(btn).first.click()
                        break
                else:
                    await page.keyboard.press("Enter")
                await asyncio.sleep(2.5)
                return True
        except Exception:
            continue
    return False

async def run_codex_onboard(req: CodexOnboardReq) -> dict[str, Any]:
    # Hồ sơ duy nhất theo toàn bộ email đã chuẩn hoá: hai tài khoản
    # khác miền trùng phần trước @ không dùng chung phiên trình duyệt.
    email_chuan = (req.github_email or "").strip().lower()
    # `BrowserPool` chỉ nhận tên hồ sơ tới 64 ký tự.
    phan_truoc = re.sub(r"[^a-z0-9._-]+", "-", email_chuan.split("@")[0])[:40] or "tk"
    profile = f"codex-{phan_truoc}-{hashlib.sha256(email_chuan.encode()).hexdigest()[:16]}"
    # Listen at request level - captures URL BEFORE browser tries to connect
    # This works even when localhost returns ERR_CONNECTION_REFUSED
    captured_callback_url: list[str] = []

    def dich_quay_ve(p):
        cong = p.port
        if cong is None:
            cong = {"https": 443, "http": 80}.get(p.scheme)
        return p.scheme, p.hostname, cong, p.path or "/", p.params

    # Đích quay về và state của chính lượt này, lấy từ auth_url.
    try:
        auth = urlparse(req.auth_url or "")
        dich_quay_ve(auth)  # Đọc cả cổng để phát hiện URL lỗi trước khi mở trang.
        _q = parse_qs(auth.query, keep_blank_values=True)
        _state, = _q.get("state", [])
        _dich, = _q.get("redirect_uri", ["http://localhost:1455/auth/callback"])
        _dich_p = urlparse(_dich)
        if not _state.strip() or not _dich_p.hostname or _dich_p.scheme not in ("http", "https"):
            raise ValueError
        dich = dich_quay_ve(_dich_p)
    except ValueError:
        return {"state": "failed", "error": "URL OAuth không hợp lệ"}

    def _maybe_capture(url: str, source: str = "request") -> None:
        # Chỉ nhận callback khớp chính xác máy, cổng, đường dẫn đã
        # thỏa thuận và state của lượt này; URL trung gian của nhà
        # cung cấp khác có code/state cũng không được nhận.
        try:
            p = urlparse(url or "")
            if dich_quay_ve(p) != dich:
                return
        except ValueError:
            return
        tham_so = parse_qs(p.query, keep_blank_values=True)
        if tham_so.get("state") != [_state]:
            return
        ma = tham_so.get("code", [])
        if len(ma) != 1 or not ma[0]:
            return
        if url not in captured_callback_url:
            # Không ghi truy vấn chứa mã cấp quyền vào nhật ký.
            logger.info("Đã nhận callback OAuth qua %s tại %s://%s%s",
                        source, p.scheme, p.hostname, p.path)
            captured_callback_url.append(url)

    def on_request(request):
        _maybe_capture(request.url, "request")

    def on_response(response):
        try:
            _maybe_capture(response.url, "response")
            # Follow redirects
            if response.status in (301, 302, 303, 307, 308):
                loc = response.headers.get("location") or ""
                _maybe_capture(loc, "redirect")
        except Exception:
            pass

    is_ms_account = any(
        d in req.github_email.lower()
        for d in ("outlook.com", "hotmail.com", "live.com", "msn.com")
    )
    openai_email_submitted = False
    github_login_done = False
    ms_otc_done = False
    han_cho_nut_otc = None
    openai_otp_done = False
    ma_openai_cho_gui = None

    if pool.dang_dang_nhap(profile):
        return {"state": "failed", "error": "Hồ sơ đang bận"}
    pool.dau_dang_nhap(profile)
    try:
        ctx = await pool.get(profile=profile, headless=False, force_recreate=True)
        pages = ctx.pages
        page = pages[0] if pages else await ctx.new_page()
        page.on("request", on_request)
        page.on("response", on_response)
        await page.goto(req.auth_url, wait_until="domcontentloaded", timeout=60000)
        await asyncio.sleep(2.0)

        # State machine: poll until OAuth callback or timeout.
        # Critical: Outlook often lands on Microsoft password after OpenAI email
        # step — must NOT treat that as OpenAI "check your email" and hang on IMAP.
        loop_deadline = time.time() + 240
        while time.time() < loop_deadline and not captured_callback_url:
            try:
                url = page.url or ""
                content = await page.content()
            except Exception:
                await asyncio.sleep(1.0)
                continue

            # ── Tài khoản bị xóa/vô hiệu hóa (OpenAI 'Lỗi xác thực') ──
            # Lỗi vĩnh viễn → không đợi OAuth callback nữa. Thoát ngay để caller
            # đóng tab (finally: close_profile) và chuyển sang tài khoản kế.
            if _page_looks_deactivated(content, url):
                logger.warning({
                    "event": "codex_onboard_account_deactivated",
                    "url": _url_sach(url),
                })
                return {
                    "state": "failed",
                    "error": "account_deactivated",
                    "error_code": "account_deactivated",
                    "email": req.github_email,
                }

            # ── Microsoft password / OTC (highest priority for Outlook) ──
            if not _is_ms_url(url):
                han_cho_nut_otc = None
            elif not ms_otc_done:
                logger.info("State=microsoft_password host=%s", _may(url))
                fail = await _handle_microsoft_otc_flow(page, req)
                if isinstance(fail, dict):
                    return fail
                if fail == "cho_nut_otc":
                    if han_cho_nut_otc is None:
                        han_cho_nut_otc = time.monotonic() + 6
                    elif time.monotonic() >= han_cho_nut_otc:
                        return {
                            "state": "failed",
                            "error": "Microsoft chỉ cho nhập mật khẩu, không có lựa chọn mã dùng một lần",
                        }
                    await asyncio.sleep(1.5)
                    continue
                han_cho_nut_otc = None
                if fail == "chua_san_sang":
                    # Chưa sẵn sàng thì không đánh dấu đã xong, vòng sau thử lại.
                    await asyncio.sleep(1.5)
                    continue
                if fail is None:
                    ms_otc_done = True
                    await asyncio.sleep(1.5)
                    continue
                # khong_can_otc: bấm Continue nhưng vẫn xét màn mật khẩu tiếp theo.

            # ── OpenAI auth screen ──
            if "auth.openai.com" in url or "chatgpt.com" in url:
                try:
                    # PRIORITY: "Tiếp tục với Google" on welcome-back /log-in
                    # (same bug as codex_google_onboard: don't treat as tile-only chooser).
                    if (
                        "Tiếp tục với Google" in content
                        or "Continue with Google" in content
                    ) and not is_ms_account:
                        gbtn = page.locator(
                            'button:has-text("Tiếp tục với Google"), '
                            'button:has-text("Continue with Google"), '
                            'button[data-provider="google"]'
                        ).first
                        clicked_g = False
                        if await gbtn.count() > 0:
                            logger.info("OpenAI: priority click Tiếp tục với Google url=%s", _url_sach(url))
                            try:
                                await gbtn.click(force=True, timeout=5000)
                            except Exception:
                                await gbtn.evaluate("e => e.click()")
                            clicked_g = True
                        else:
                            try:
                                clicked_g = bool(await page.evaluate(
                                    """() => {
                                      const re = /tiếp\\s*tục\\s*với\\s*google|continue\\s*with\\s*google/i;
                                      for (const n of document.querySelectorAll('button,a,[role="button"]')) {
                                        const t = (n.innerText||'').trim();
                                        if (re.test(t)) { n.click(); return true; }
                                      }
                                      return false;
                                    }"""
                                ))
                            except Exception:
                                clicked_g = False
                        if clicked_g:
                            await page.wait_for_load_state("domcontentloaded")
                            await asyncio.sleep(3.0)
                            continue

                    # Welcome-back / choose-an-account TILES only (no Google btn path)
                    # Gmail + Outlook: target email in list → click tile; else "another account"
                    if (
                        "choose-an-account" in url
                        or "Chọn một tài khoản" in content
                        or (
                            ("Chào mừng trở lại" in content or "Welcome back" in content)
                            and "Tiếp tục với Google" not in content
                            and "Continue with Google" not in content
                        )
                    ):
                        target = (req.github_email or "").strip()
                        try:
                            pick = await page.evaluate(
                                """(email) => {
                                  const want = (email || '').toLowerCase().replace(/\\s+/g, '');
                                  const norm = (s) => (s || '').toLowerCase().replace(/\\s+/g, '');
                                  const nodes = Array.from(
                                    document.querySelectorAll(
                                      'button, a, [role="button"], [role="link"], div[data-identifier], li, div[data-email]'
                                    )
                                  );
                                  if (want) {
                                    for (const n of nodes) {
                                      const id = norm(
                                        n.getAttribute('data-identifier') ||
                                        n.getAttribute('data-email') || ''
                                      );
                                      if (id === want) {
                                        n.click();
                                        return { action: 'tile', via: 'data-id' };
                                      }
                                    }
                                    for (const n of nodes) {
                                      const t = norm(n.innerText || n.textContent || '');
                                      if (t && t.length < 200 && t.includes(want)) {
                                        n.click();
                                        return { action: 'tile', via: 'text' };
                                      }
                                    }
                                  }
                                  const reOther = /đăng nhập vào tài khoản khác|log in to another account|use another account|sử dụng một tài khoản khác/i;
                                  for (const n of nodes) {
                                    const t = (n.innerText || n.textContent || '')
                                      .trim().replace(/\\s+/g, ' ');
                                    if (reOther.test(t) && t.length < 80) {
                                      n.click();
                                      return { action: 'other', text: t };
                                    }
                                  }
                                  return { action: 'none' };
                                }""",
                                target,
                            )
                            if pick and pick.get("action") == "tile":
                                logger.info(
                                    "OpenAI: đã chọn tài khoản (qua %s)",
                                    pick.get("via"),
                                )
                                await asyncio.sleep(3.0)
                                continue
                            if pick and pick.get("action") == "other":
                                logger.info("OpenAI: không có tài khoản cần chọn, chuyển sang tài khoản khác")
                                await asyncio.sleep(2.5)
                                continue
                        except Exception as e:
                            logger.warning("OpenAI chooser pick-or-other: %s", _loi_sach(e))

                    if is_ms_account:
                        # Email on OpenAI — then expect Microsoft redirect
                        if (
                            not openai_email_submitted
                            and await page.locator(
                                'input[type="email"], input[name="email"]'
                            ).count()
                            > 0
                        ):
                            logger.info("OpenAI: gửi địa chỉ Outlook rồi chờ Microsoft")
                            await page.fill(
                                'input[type="email"], input[name="email"]',
                                req.github_email,
                            )
                            await page.click(
                                'button[type="submit"], button:has-text("Tiếp tục"), '
                                'button:has-text("Continue")'
                            )
                            openai_email_submitted = True
                            await asyncio.sleep(4.0)
                            continue

                        # Real OpenAI email OTP only (NOT Microsoft password page)
                        if (
                            not openai_otp_done
                            and (
                                "Kiểm tra hộp thư" in content
                                or "Check your email" in content
                                or "Check your inbox" in content
                            )
                            and await page.locator(
                                'input[inputmode="numeric"]'
                            ).count()
                            > 0
                            and await page.locator('input[type="password"]').count()
                            == 0
                        ):
                            # Giữ mã trong lượt này nếu ô nhập bị dựng lại trước khi gửi.
                            o_ma = page.locator('input[inputmode="numeric"]').first
                            if ma_openai_cho_gui:
                                await o_ma.fill("")
                            else:
                                logger.info("OpenAI: waiting for email code via IMAP…")
                                ma_openai_cho_gui = await _fetch_imap_code(
                                    req.gmail_email,
                                    req.gmail_app_password,
                                    time.time() - 30,
                                    req.github_email,
                                    nha_cung_cap="openai",
                                )
                            if not ma_openai_cho_gui:
                                return {
                                    "state": "failed",
                                    "error": "Could not fetch OpenAI code from Gmail IMAP",
                                }
                            await o_ma.press_sequentially(ma_openai_cho_gui, delay=100)
                            await page.click(
                                'button[type="submit"], button:has-text("Tiếp tục"), '
                                'button:has-text("Continue")'
                            )
                            ma_openai_cho_gui = None
                            openai_otp_done = True
                            await asyncio.sleep(3.0)
                            continue
                    else:
                        # Gmail: log-in-or-create → "Tiếp tục với Google"
                        if (
                            "log-in-or-create" in url
                            or "Đăng nhập hoặc đăng ký" in content
                            or "Tiếp tục với Google" in content
                            or "Continue with Google" in content
                        ):
                            gbtn = page.locator(
                                'button:has-text("Tiếp tục với Google"), '
                                'button:has-text("Continue with Google"), '
                                'button[data-provider="google"], '
                                'button:has-text("Google")'
                            ).first
                            if await gbtn.count() > 0:
                                logger.info("OpenAI: clicking Tiếp tục với Google")
                                try:
                                    await gbtn.click(force=True)
                                except Exception:
                                    await gbtn.evaluate("e => e.click()")
                                await page.wait_for_load_state("domcontentloaded")
                                await asyncio.sleep(3.0)
                                continue
                            # JS fallback
                            try:
                                await page.evaluate(
                                    """() => {
                                      const re = /tiếp tục với google|continue with google/i;
                                      for (const n of document.querySelectorAll('button,a')) {
                                        if (re.test((n.innerText||'').trim())) { n.click(); return true; }
                                      }
                                      return false;
                                    }"""
                                )
                                await asyncio.sleep(3.0)
                            except Exception:
                                pass
                except Exception as e:
                    logger.warning("OpenAI auth step: %s", _loi_sach(e))

            # ── Google accountchooser (after Tiếp tục với Google) ──
            # Same rule as OpenAI chooser: tile if present, else another account
            if tren_accounts(url) and (
                "accountchooser" in url
                or "Chọn tài khoản" in content
                or "Choose an account" in content
                or "Sử dụng một tài khoản khác" in content
            ):
                target = (req.github_email or "").strip()
                try:
                    pick = await page.evaluate(
                        """(email) => {
                          const want = (email || '').toLowerCase().replace(/\\s+/g, '');
                          const norm = (s) => (s || '').toLowerCase().replace(/\\s+/g, '');
                          const nodes = Array.from(
                            document.querySelectorAll(
                              'button, a, [role="button"], [role="link"], div[data-identifier], li, div[data-email]'
                            )
                          );
                          if (want) {
                            for (const n of nodes) {
                              const id = norm(
                                n.getAttribute('data-identifier') ||
                                n.getAttribute('data-email') || ''
                              );
                              if (id === want) {
                                n.click();
                                return { action: 'tile', via: 'data-id' };
                              }
                            }
                            for (const n of nodes) {
                              const t = norm(n.innerText || n.textContent || '');
                              if (t && t.length < 200 && t.includes(want)) {
                                n.click();
                                return { action: 'tile', via: 'text' };
                              }
                            }
                          }
                          const reOther = /sử dụng một tài khoản khác|use another account|đăng nhập vào tài khoản khác|log in to another account/i;
                          for (const n of nodes) {
                            const t = (n.innerText || n.textContent || '')
                              .trim().replace(/\\s+/g, ' ');
                            if (reOther.test(t) && t.length < 80) {
                              n.click();
                              return { action: 'other', text: t };
                            }
                          }
                          for (const n of document.querySelectorAll('div, li, span')) {
                            const t = (n.innerText || '').trim().replace(/\\s+/g, ' ');
                            if (reOther.test(t) && t.length < 60 && n.children.length < 4) {
                              n.click();
                              return { action: 'other', text: t, via: 'broad' };
                            }
                          }
                          return { action: 'none' };
                        }""",
                        target,
                    )
                    if pick and pick.get("action") == "tile":
                        logger.info("Google: đã chọn tài khoản (qua %s)", pick.get("via"))
                    elif pick and pick.get("action") == "other":
                        logger.info("Google: chuyển sang tài khoản khác")
                    else:
                        logger.info("Google: không thấy tài khoản hoặc nút chọn tài khoản khác")
                except Exception as e:
                    logger.warning("Google chooser pick-or-other: %s", _loi_sach(e))
                await asyncio.sleep(2.5)

            # ── GitHub login ──
            # Chỉ điền mật khẩu khi máy chủ đúng là github.com.
            if (not github_login_done) and _may(url) == "github.com" \
                    and urlparse(url).scheme == "https" and urlparse(url).path.startswith("/login"):
                try:
                    await page.fill('input[name="login"]', req.github_email)
                    # Kiểm tra chính tài liệu chứa ô nhập, không tìm lại ô sau chuyển hướng.
                    o_mat_khau = await page.wait_for_selector('input[name="password"]', timeout=5000)
                    if not await o_mat_khau.evaluate(
                        """e => e.isConnected && location.protocol === 'https:'
                            && location.hostname === 'github.com'"""
                    ):
                        continue
                    await o_mat_khau.fill(req.github_password)
                    await page.click('input[name="commit"]')
                    await page.wait_for_load_state("domcontentloaded")
                    await asyncio.sleep(2.0)
                    content = await page.content()
                    if (
                        "Device Verification" in content
                        or await page.locator("#otp").count() > 0
                    ):
                        code = await _fetch_imap_code(
                            req.gmail_email,
                            req.gmail_app_password,
                            time.time() - 30,
                            req.github_email,
                            nha_cung_cap="github",
                        )
                        if not code:
                            return {
                                "state": "failed",
                                "error": "Could not fetch GitHub code from Gmail IMAP",
                            }
                        await page.locator("#otp").first.press_sequentially(
                            code, delay=100
                        )
                        if await page.locator('button:has-text("Verify")').count() > 0:
                            await page.click('button:has-text("Verify")')
                        await asyncio.sleep(2.0)
                    github_login_done = True
                except Exception as e:
                    logger.warning("GitHub login step: %s", type(e).__name__)
                    if page.url != url:
                        continue

            # ── Consent / "Continue as email" (post-login, before OAuth callback) ──
            # Path A (existing OpenAI session tile on choose-an-account):
            #   click tile → /sign-in-with-chatgpt/codex/consent (email pill + Hủy + Tiếp tục)
            #   → click Tiếp tục → redirect localhost:1455/auth/callback?code=...
            # Path B (Google/new login) ends on the same consent URL — same Tiếp tục + capture.
            try:
                title = await page.title()
                if (
                    "Authorize" in title
                    or await page.locator(
                        'button:has-text("Authorize"), button[name="authorize"]'
                    ).count()
                    > 0
                ):
                    auth_btn = page.locator(
                        'button:has-text("Authorize"), button[name="authorize"]'
                    ).first
                    if await auth_btn.count() > 0:
                        logger.info("Clicking GitHub/OpenAI Authorize…")
                        await auth_btn.click()
                        await asyncio.sleep(2.0)

                is_codex_consent = (
                    "/codex/consent" in url
                    or "sign-in-with-chatgpt" in url
                    or (
                        ("Codex" in content or "ChatGPT" in content or "openai.com" in url)
                        and (
                            "Hủy" in content
                            or "Cancel" in content
                            or (
                                req.github_email
                                and req.github_email.split("@")[0].lower()
                                in content.lower()
                            )
                        )
                    )
                )
                has_continue = (
                    await page.locator(
                        'button:has-text("Tiếp tục"), button:has-text("Continue"), '
                        'button[type="submit"]'
                    ).count()
                    > 0
                )
                no_login_fields = (
                    await page.locator('input[type="password"]').count() == 0
                    and await page.locator('input[type="email"]').count() == 0
                )
                # Do not treat log-in-or-create ("Tiếp tục với Google") as consent
                is_google_entry = (
                    "log-in-or-create" in url
                    or "Tiếp tục với Google" in content
                    or "Continue with Google" in content
                )
                looks_continue_account = (
                    is_codex_consent
                    and has_continue
                    and no_login_fields
                    and not is_google_entry
                    and "choose-an-account" not in url
                )
                if looks_continue_account:
                    cont = page.locator(
                        'button:has-text("Tiếp tục"), button:has-text("Continue")'
                    ).last
                    if await cont.count() > 0:
                        logger.info(
                            "State=codex_consent url=%s — clicking Tiếp tục",
                            _url_sach(url),
                        )
                        try:
                            await cont.click(force=True)
                        except Exception:
                            await cont.evaluate("e => e.click()")
                        await asyncio.sleep(3.0)
                        # After continue, OAuth redirects to localhost:1455?code=
                        for _ in range(20):
                            if captured_callback_url:
                                break
                            await asyncio.sleep(0.5)
                        continue

                consent_btn = page.locator(
                    'button[value="accept"], button:has-text("Authorize"), '
                    'button:has-text("Allow"), button:has-text("Chấp nhận"), '
                    'button:has-text("Đồng ý"), button:has-text("Tiếp tục"), '
                    'button:has-text("Continue")'
                ).first
                if (
                    ("Codex" in content or "ChatGPT" in content)
                    and await consent_btn.count() > 0
                    and await page.locator('input[type="password"]').count() == 0
                    and not is_google_entry
                    and "choose-an-account" not in url
                ):
                    primary = page.locator(
                        'button:has-text("Tiếp tục"), button:has-text("Continue")'
                    )
                    if await primary.count() > 0:
                        logger.info("Clicking consent Tiếp tục/Continue…")
                        await primary.last.click(force=True)
                    else:
                        await consent_btn.click(force=True)
                    await asyncio.sleep(3.0)
                    for _ in range(20):
                        if captured_callback_url:
                            break
                        await asyncio.sleep(0.5)
            except Exception as exc:
                logger.warning("Consent/continue step: %s", _loi_sach(exc))

            # Also check page URL / frames for code= if interceptor missed
            try:
                _maybe_capture(page.url or "", "page.url")
            except Exception:
                pass

            await asyncio.sleep(1.0)

        if not captured_callback_url:
            # Cơ hội cuối vẫn phải khớp đích và state của lượt này.
            try:
                _maybe_capture(page.url or "", "page.url")
            except Exception:
                pass
        if not captured_callback_url:
            # Safe URL access for error message (may have thrown above)
            stuck_url = ""
            try:
                stuck_url = _url_sach(page.url) or "(unable to read)"
            except Exception:
                stuck_url = "(page unavailable)"
            return {
                "state": "failed",
                "error": f"Timeout waiting for OAuth redirect. Stuck at: {stuck_url}",
            }

        final_url = captured_callback_url[0]
        _fp = urlparse(final_url)
        logger.info("Codex onboard success tại %s://%s%s",
                    _fp.scheme, _fp.hostname, _fp.path)
        return {"state": "success", "redirect_url": final_url}

    except Exception as e:
        logger.error('Codex onboard error: %s', _loi_sach(e))
        return {'state': 'failed', 'error': _loi_sach(e)}
    finally:
        # Robust close: ensure next account's browser can launch even if this one crashed.
        try:
            pool.xong_dang_nhap(profile)
            await pool.close_profile(profile, bo_qua_khi_dang_nhap=True)
        except Exception as close_err:
            logger.warning({'event': 'codex_onboard_close_profile_error', 'error': _loi_sach(close_err)})
