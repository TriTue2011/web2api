"""Điền ô hỏng thì câu lỗi không được mang chữ đang điền: câu lỗi đi vào nhật ký và trang quản trị."""
from __future__ import annotations

import asyncio
import os
import sys

import pytest

if os.path.isdir("/app/src"):
    sys.path.insert(0, "/app")
else:
    pytest.skip("cần trình duyệt trong ảnh may-dang-nhap", allow_module_level=True)

from patchright.async_api import TimeoutError as HetGio, async_playwright  # noqa: E402

import src.browser_pool  # noqa: E402,F401 - nạp là đã bọc

CHU = "chu-dien-gia-0001"


def test_loi_dien_khong_mang_chu_dang_dien():
    async def chay():
        async with async_playwright() as p:
            b = await p.chromium.launch(executable_path="/usr/bin/chromium", args=["--no-sandbox"])
            try:
                t = await b.new_page()
                await t.set_content("<input id=khoa readonly><input id=mo>")
                o = await t.query_selector("#khoa")
                loi = []
                for goi in (t.locator("#khoa").fill, o.fill, lambda c, **k: t.fill("#khoa", c, **k), lambda c, **k: t.main_frame.fill("#khoa", c, **k)):
                    with pytest.raises(HetGio) as e:
                        await goi(CHU, timeout=600)
                    loi.append(e)
                await t.locator("#mo").fill(CHU)
                return loi, await t.input_value("#mo")
            finally:
                await b.close()

    loi, da_dien = asyncio.run(chay())
    for e in loi:
        assert "Timeout" in str(e.value) and CHU not in str(e.getrepr(chain=True, showlocals=False))
    assert da_dien == CHU, "bọc lại mà không điền được nữa"
