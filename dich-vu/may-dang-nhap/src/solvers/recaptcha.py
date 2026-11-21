# NGUỒN: TriTue2011/chatgpt2api@d879b034fa21 — captcha-solver/src/solvers/recaptcha.py (chép từ c2a, KHÔNG viết lại; đã thay danh tính thật của nhà bằng ví dụ). Chỗ chỉnh cho web2api đánh dấu «# W2A:».
"""W2A: Ranh giới cứng — đã gỡ sạch mọi logic tự bấm ô và giải reCAPTCHA v2/v3.

Gặp CAPTCHA/reCAPTCHA, dịch vụ dừng ở trạng thái cần người (`need_captcha` / `can_nguoi`)
và hướng dẫn người dùng thao tác trực tiếp trên noVNC.
"""

from __future__ import annotations

import logging

from ..browser_pool import pool  # noqa: F401 — giữ cạnh import provenance
from ..settings import settings  # noqa: F401

# W2A: Ranh giới cứng — gỡ bỏ hoàn toàn tự bấm ô và giải reCAPTCHA v2/v3.
logger = logging.getLogger(__name__)


async def solve_recaptcha_v3(
    url: str,
    sitekey: str,
    action: str = "submit",
    profile: str = "default",
    headless: bool = True,
    timeout: int | None = None,
) -> dict:
    """W2A: Không tự giải reCAPTCHA v3; dừng can_nguoi + hướng dẫn noVNC."""
    _ = (url, sitekey, action, headless, timeout)
    logger.info("recaptcha v3: bị vô hiệu hoá theo ranh giới cứng (profile=%s)", profile)
    return {
        "ok": False,
        "can_nguoi": True,
        "state": "need_captcha",
        "error": "khong_giai_captcha",
        "profile": profile,
        "message": "Hệ thống không tự giải reCAPTCHA — hãy mở noVNC để thao tác trực tiếp.",
    }


async def tich_o_recaptcha(page, cho_giay: float = 6.0) -> bool:
    """W2A: KHÔNG tự bấm ô reCAPTCHA; luôn trả False để nhường người trên noVNC."""
    _ = (page, cho_giay)
    logger.info("tich_o_recaptcha: bị vô hiệu hoá theo ranh giới cứng — nhường người trên noVNC")
    return False


async def solve_recaptcha_v2_tren_trang(page) -> str:
    """W2A: KHÔNG tự giải reCAPTCHA âm thanh/v2 trên trang."""
    _ = page
    raise RuntimeError("Hệ thống không tự giải reCAPTCHA — cần người thao tác trên noVNC.")


async def solve_recaptcha_v2(
    url: str,
    profile: str = "default",
    headless: bool = True,
    timeout: int | None = None,
) -> dict:
    """W2A: Không tự giải reCAPTCHA v2; dừng can_nguoi + hướng dẫn noVNC."""
    _ = (url, headless, timeout)
    logger.info("recaptcha v2: bị vô hiệu hoá theo ranh giới cứng (profile=%s)", profile)
    return {
        "ok": False,
        "can_nguoi": True,
        "state": "need_captcha",
        "error": "khong_giai_captcha",
        "profile": profile,
        "message": "Hệ thống không tự giải reCAPTCHA — hãy mở noVNC để thao tác trực tiếp.",
    }
