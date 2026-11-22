# NGUỒN: TriTue2011/chatgpt2api@d879b034fa21 — captcha-solver/src/solvers/turnstile.py (chép từ c2a, KHÔNG viết lại; đã thay danh tính thật của nhà bằng ví dụ). Chỗ chỉnh cho web2api đánh dấu «# W2A:».
"""W2A: Nhận diện thụ động thử thách Cloudflare/Turnstile trên trang.

Ranh giới cứng: chỉ kiểm tra DOM thụ động để caller dừng ngay ở trạng thái
cần người (`need_captcha`/`can_nguoi`) và hướng dẫn mở noVNC. Không tự bấm ô,
không giải CAPTCHA, không gọi dịch vụ bên thứ ba.
"""

from __future__ import annotations


# W2A: Chỉ giữ lại hàm nhận diện thụ động thử thách Cloudflare/Turnstile; đã gỡ toàn bộ logic tự bấm ô và giải CAPTCHA.
async def is_challenge_showing(page) -> bool:
    """Chỉ đọc thụ động DOM: kiểm tra trang có đang hiển thị thử thách Cloudflare/Turnstile không."""
    try:
        if await page.locator("iframe[src*='challenges.cloudflare.com']").count() > 0:
            return True
    except Exception:
        pass
    try:
        return bool(await page.evaluate(
            """() => {
                if (document.querySelector('#cf-chl-widget, .cf-turnstile, #challenge-form')) return true;
                const t = (document.body && document.body.innerText || '').toLowerCase();
                return t.includes('verify you are human')
                    || t.includes('xác minh bạn là con người')
                    || t.includes('thực hiện xác minh bảo mật')
                    || t.includes('checking your browser');
            }"""
        ))
    except Exception:
        return False
