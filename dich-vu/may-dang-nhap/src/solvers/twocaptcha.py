# NGUỒN: TriTue2011/chatgpt2api@d879b034fa21 — captcha-solver/src/solvers/twocaptcha.py (chép từ c2a, KHÔNG viết lại; đã thay danh tính thật của nhà bằng ví dụ). Chỗ chỉnh cho web2api đánh dấu «# W2A:».
"""2captcha / CapSolver fallback for Cloudflare Turnstile.

Used when the headless Patchright path fails (Cloudflare flagged us, cookies
expired, etc.). Activated only if env CAPTCHA_SOLVER_2CAPTCHA_KEY is set.
The 2captcha API is the de-facto standard so both 2captcha.com and most
clones (capsolver, anti-captcha) speak it with minor URL differences.
"""

from __future__ import annotations

import asyncio
import logging
import os
import time

import httpx

logger = logging.getLogger(__name__)


def _get_key() -> str | None:
    key = os.environ.get("CAPTCHA_SOLVER_2CAPTCHA_KEY") or ""
    return key.strip() or None


def is_enabled() -> bool:
    # W2A: Ranh giới cứng — vô hiệu hoá hoàn toàn dịch vụ giải CAPTCHA bên thứ ba.
    return False


async def solve_turnstile_2captcha(
    url: str,
    sitekey: str,
    action: str | None = None,
    cdata: str | None = None,
    timeout: int = 180,
) -> dict:
    """W2A: Ranh giới cứng — không gửi CAPTCHA sang bên thứ ba."""
    # W2A: gỡ bỏ hoàn toàn gọi 2captcha.
    raise RuntimeError("Hệ thống không sử dụng dịch vụ giải CAPTCHA — cần người thao tác trên noVNC.")
