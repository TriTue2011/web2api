# NGUỒN: TriTue2011/chatgpt2api@d879b034fa21 — captcha-solver/src/solvers/turnstile.py (chép từ c2a, KHÔNG viết lại; đã thay danh tính thật của nhà bằng ví dụ). Chỗ chỉnh cho web2api đánh dấu «# W2A:».
"""Cloudflare Turnstile token extractor.

Strategy (in order):
  1. Open URL with the persistent profile so cf_clearance cookies are reused.
  2. Wait for the widget to publish a token to the hidden input. Many sites
     auto-pass once cookies are warm — this is the fast path (~1-3 s).
  3. If no token after a few seconds, locate the Turnstile iframe and click
     the visible checkbox (handles "managed" challenges where one click is
     enough to satisfy the challenge).
  4. If still no token within the soft-timeout, fall back to 2captcha/
     CapSolver (only when CAPTCHA_SOLVER_2CAPTCHA_KEY is set).
"""

from __future__ import annotations

import asyncio
import logging
import time

from ..browser_pool import pool
from ..settings import settings
from . import twocaptcha

logger = logging.getLogger(__name__)


async def _try_click_checkbox(page) -> bool:
    """W2A: Ranh giới cứng — KHÔNG tự bấm ô Turnstile/Cloudflare."""
    # W2A: gỡ bỏ hoàn toàn hành vi tự bấm Turnstile.
    logger.info("turnstile: _try_click_checkbox bị vô hiệu hoá theo ranh giới cứng")
    return False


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


async def pass_challenge(page, timeout: float = 45.0, log_prefix: str = "") -> bool:
    """W2A: Chỉ kiểm tra thụ động xem trang có đang gặp thử thách Cloudflare/Turnstile hay không.

    KHÔNG tự bấm ô, KHÔNG gọi dịch vụ giải CAPTCHA.
    Trả True nếu KHÔNG có thử thách; trả False ngay lập tức nếu có thử thách để caller dừng can_nguoi + noVNC.
    """
    # W2A: bỏ vòng lặp tự bấm _try_click_checkbox; gặp thử thách dừng ngay.
    if await is_challenge_showing(page):
        logger.warning("%sPhát hiện thử thách Cloudflare/Turnstile — dừng can_nguoi, cần mở noVNC", log_prefix)
        return False
    return True


async def _read_token(page) -> str | None:
    return None


async def solve_turnstile(
    url: str,
    sitekey: str | None = None,
    profile: str = "default",
    headless: bool = True,
    timeout: int | None = None,
    allow_paid_fallback: bool = True,
) -> dict:
    """W2A: Ranh giới cứng — KHÔNG giải Turnstile hay gọi 2captcha; trả can_nguoi + hướng dẫn noVNC."""
    # W2A: gỡ bỏ tự giải Turnstile và nhánh 2captcha theo ranh giới cứng bảo mật.
    _ = (url, sitekey, headless, timeout, allow_paid_fallback, twocaptcha.is_enabled())
    logger.info("turnstile: bị vô hiệu hoá theo ranh giới cứng (profile=%s)", profile)
    return {
        "ok": False,
        "can_nguoi": True,
        "state": "need_captcha",
        "error": "khong_giai_captcha",
        "profile": profile,
        "message": "Hệ thống không tự giải Turnstile/CAPTCHA — hãy mở noVNC để thao tác trực tiếp.",
    }
