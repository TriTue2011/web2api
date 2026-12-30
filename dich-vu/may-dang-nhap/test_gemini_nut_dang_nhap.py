"""Bước bấm «Đăng nhập» của Gemini trong trình duyệt THẬT, trang giả, không ra Internet.

Trang thật (đo 23/12/2026) vẽ nút sau 7,7 giây; bản cũ chỉ chờ 3 giây rồi báo hỏng.
"""
from __future__ import annotations

import asyncio
import os
import sys
import time

import pytest

if os.path.isdir("/app/src"):
    sys.path.insert(0, "/app")
else:
    pytest.skip("cần trình duyệt trong ảnh may-dang-nhap", allow_module_level=True)

from patchright.async_api import async_playwright  # noqa: E402

from src import gemini_web_login as gm  # noqa: E402

# Nút hiện sau 5 giây; 1 giây sau nữa mới gắn hành động.
TRANG = """<!doctype html><title>g</title><body><div contenteditable=true style="width:400px;height:40px"></div><script>
setTimeout(()=>{const b=document.createElement('button');b.textContent='Sign in';document.body.append(b);
setTimeout(()=>{b.onclick=()=>{document.title='da-bam'}},1000)},5000)</script>"""


async def _chay():
    async with async_playwright() as p:
        b = await p.chromium.launch(executable_path=os.environ.get("CHROME_THU") or "/usr/bin/chromium", args=["--no-sandbox"])
        try:
            page = await b.new_page()
            await page.set_content(TRANG)
            som, t = await gm._bam_dang_nhap(page), time.time()
            await gm._cho_trang_ve(page)
            cho = time.time() - t
            dau = await gm._bam_dang_nhap(page)
            await asyncio.sleep(1.5)
            await gm._bam_dang_nhap(page)
            return som, cho, dau, await page.title()
        finally:
            await b.close()


def test_cho_nut_hien_roi_moi_bam():
    som, cho, dau, ten = asyncio.run(_chay())
    assert som is False, "nút chưa vẽ thì không có gì để bấm"
    assert 3.5 < cho < 12 and dau is True
    assert ten == "da-bam", "bấm lại khi trang đã gắn hành động"
