"""Khung hCaptcha nạp sẵn nhưng ẩn thì đi tiếp; đang hiện ra thì dừng chờ người và giữ nguyên trang. Trình duyệt thật, mạng giả."""
from __future__ import annotations

import asyncio
import os
from unittest.mock import Mock

import pytest

import _gia_goi  # noqa: F401

pw = pytest.importorskip("playwright.async_api")
CHROMIUM = "/usr/bin/chromium"
# _gia_goi thay playwright bằng mô-đun giả khi máy không cài: importorskip khi đó không bỏ qua, test chạy trên đồ giả và hỏng oan.
if isinstance(pw, Mock) or not os.path.exists(CHROMIUM):
    pytest.skip("cần playwright thật và Chromium ở /usr/bin/chromium (có trong ảnh máy đăng nhập)", allow_module_level=True)

from src import claude_web_login as cl  # noqa: E402
from src.solvers.turnstile import is_challenge_showing  # noqa: E402

KHUNG = '<iframe src="https://newassets.hcaptcha.com/captcha/x" style="position:absolute;border:0;{}"></iframe>'
HIEN = "left:200px;top:50px;width:400px;height:600px"


async def _voi_trang(kieu, viec):
    async with pw.async_playwright() as p:
        b = await p.chromium.launch(executable_path=CHROMIUM, args=["--no-sandbox"])
        try:
            page = await b.new_page()
            await page.route("**/*", lambda r: r.fulfill(body="<p>khung</p>", content_type="text/html"))
            await page.set_content("<h1>Đăng nhập</h1>" + KHUNG.format(kieu))
            return await viec(page)
        finally:
            await b.close()


@pytest.mark.parametrize("kieu,hien", [
    (HIEN, True),
    (HIEN + ";visibility:hidden", False),
    (HIEN + ";opacity:0", False),
    (HIEN + ";display:none", False),
    ("left:200px;top:-10000px;width:400px;height:600px", False),
    ("left:0;top:0;width:1px;height:1px", False),
])
def test_chi_khung_dang_hien_moi_la_dang_hoi_nguoi(kieu, hien):
    assert asyncio.run(_voi_trang(kieu, is_challenge_showing)) is hien


def test_claude_hoi_chon_anh_thi_cho_nguoi_va_giu_nguyen_trang():
    phien = cl.ClaudeWebLoginSession(profile="p", email="a@example.com", state="running", message="")

    async def viec(page):
        truoc = page.url
        dung = await cl._dung_cho_nguoi(phien, page)
        return dung, page.url == truoc, await page.locator("iframe").count()

    assert asyncio.run(_voi_trang(HIEN, viec)) == (True, True, 1)
    assert phien.state == "need_captcha" and phien.completed_at


def test_claude_khong_hoi_gi_thi_di_tiep():
    phien = cl.ClaudeWebLoginSession(profile="p", email="a@example.com", state="running", message="")
    assert asyncio.run(_voi_trang(HIEN + ";visibility:hidden", lambda t: cl._dung_cho_nguoi(phien, t))) is False
    assert phien.state == "running"


@pytest.mark.parametrize("tra_loi,trang_thai", [(True, "success"), (False, "failed")])
def test_claude_nguoi_tra_loi_xong_thi_nhan_phien_khong_phai_bam_lai(monkeypatch, tra_loi, trang_thai):
    phien = cl.ClaudeWebLoginSession(profile="p", email="a@example.com", state="need_captcha", message="")
    monkeypatch.setattr(cl, "NHIP_CHO_NGUOI_GIAY", 0.01)
    monkeypatch.setattr(cl, "CHO_NGUOI_GIAY", 0.1)

    class Ctx:
        lan = 0

        async def cookies(self, *_):
            self.lan += 1
            return [{"name": cl._SESSION_COOKIE, "value": "phien-gia"}] if tra_loi and self.lan > 2 else []

    class Trang:
        async def evaluate(self, *_):
            return {"email": "a@example.com"}

    asyncio.run(cl._cho_nguoi_xong(phien, Ctx(), Trang()))
    assert (phien.state, phien.session_key) == (trang_thai, "phien-gia" if tra_loi else "")
