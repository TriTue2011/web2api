"""Có khoá TOTP thì máy tự bấm «Thử cách khác», chọn Authenticator rồi điền mã. Trình duyệt thật, trang Google giả."""
from __future__ import annotations

import asyncio
import logging
import os
from unittest.mock import Mock
from urllib.parse import urlparse

import pytest

import _gia_goi  # noqa: F401

pw = pytest.importorskip("playwright.async_api")
pyotp = pytest.importorskip("pyotp")
CHROMIUM = "/usr/bin/chromium"
if isinstance(pw, Mock) or isinstance(pyotp, Mock) or not os.path.exists(CHROMIUM):
    pytest.skip("cần playwright thật và Chromium ở /usr/bin/chromium (có trong ảnh máy đăng nhập)", allow_module_level=True)

from src import auto_login  # noqa: E402

KHOA_GIA = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ"
GOC = "https://accounts.google.com/v3/signin/challenge/"
# Trang Google nào cũng có danh sách ngôn ngữ dạng <li> ở chân trang.
CHAN = "<ul><li>Afrikaans</li><li>Dansk</li><li>English (United States)</li></ul>"
TU_CHOI_AUTH = '<li><div role="link" data-challengetype="9" onclick="location=\'totp\'">Nhận mã xác minh từ ứng dụng <b>Google Authenticator</b></div></li>'


def _trang(buoc: str, co_auth: bool) -> str:
    # Đo 26/12/2026: tài khoản mà Google không cho qua mật khẩu, máy bấm «Thử cách khác» thì lạc sang khoá truy cập rồi bị từ chối.
    if buoc.startswith("ket"):
        return "<p>Nhập mật khẩu</p><button onclick=\"location='sai'\">Thử cách khác</button>" + CHAN
    if buoc == "sai-mk":
        return "<input type='password' aria-invalid='true' aria-describedby='l'><p id='l'>Mật khẩu đã đổi 9 ngày trước</p><button onclick=\"location='sai'\">Thử cách khác</button>" + CHAN
    if buoc == "bang-la":
        return "<ul><li><div role='link' onclick=\"location='sai'\">Sử dụng khoá truy cập của bạn</div></li><li><div role='link' onclick=\"location='sai'\">Thử cách khác</div></li></ul>" + CHAN
    return {
        "pwd": "<p>Đang gửi mật khẩu</p><button onclick=\"location='sai'\">Thử cách khác</button><script>setTimeout(() => location = 'dp', 2500)</script>",
        "dp": "<h2>Kiểm tra thiết bị của bạn</h2><p>Google đã gửi thông báo đến Máy Giả. Nhấn vào <b>Có</b> trên thông báo để xác minh.</p>"
              "<button onclick=\"location='selection'\"><span>Thử cách khác</span></button>",
        "selection": "<h2>Chọn cách bạn muốn đăng nhập:</h2><ul><li><div role=\"link\" onclick=\"location='dp'\">Nhấn vào <b>Có</b> trên điện thoại hoặc máy tính bảng</div></li>"
                     + (TU_CHOI_AUTH if co_auth else "") + "</ul>",
        "totp": "<form action='/xong'><input name='totpPin' type='tel'><button>Tiếp theo</button></form><button onclick=\"location='selection'\">Thử cách khác</button>",
    }.get(buoc, "<p>lạc trang</p>") + CHAN


async def _chay(bat_dau: str, *, co_auth: bool = True, khoa: str | None = KHOA_GIA, han: float = 150, doi: dict[str, str] = {}):
    da_qua, ma = [], []

    async def tra(route):
        u = urlparse(route.request.url)
        if u.path == "/xong":
            ma.append(u.query.removeprefix("totpPin="))
            await route.request.frame.page.context.add_cookies([
                {"name": n, "value": "gia", "domain": ".google.com", "path": "/", "secure": True} for n in ("SID", "__Secure-1PSID")])
            return await route.fulfill(body="<script>location='https://myaccount.google.com/'</script>", content_type="text/html; charset=utf-8")
        if u.hostname == "myaccount.google.com":
            return await route.fulfill(body="<p>xong</p>", content_type="text/html; charset=utf-8")
        buoc = doi.get(b0 := u.path.rsplit("/", 1)[-1], b0)
        if route.request.is_navigation_request():
            da_qua.append(buoc)
        return await route.fulfill(body=_trang(buoc, co_auth), content_type="text/html; charset=utf-8")

    async with pw.async_playwright() as p:
        b = await p.chromium.launch(executable_path=CHROMIUM, args=["--no-sandbox"])
        try:
            ctx = await b.new_context()
            page = await ctx.new_page()
            await page.route("**/*", tra)
            await page.goto(GOC + bat_dau)
            phien = auto_login.LoginSession(profile="gia", email="nguoi.gia@example.com", totp_secret=khoa)
            ok = await auto_login._vong_2fa(phien, page, ctx, han_giay=han)
            return ok, phien, da_qua, ma
        finally:
            await b.close()


def test_hoi_bam_co_thi_tu_chuyen_sang_authenticator(caplog):
    with caplog.at_level(logging.INFO):
        ok, _phien, da_qua, ma = asyncio.run(_chay("pwd"))
    assert da_qua == ["pwd", "dp", "selection", "totp"]
    assert ok is True
    assert len(ma) == 1 and pyotp.TOTP(KHOA_GIA).verify(ma[0], valid_window=2)
    assert ma[0] not in caplog.text, "mã không được vào log"


def test_vao_thang_o_nhap_ma_thi_khong_bam_di_cho_khac():
    ok, _phien, da_qua, _ma = asyncio.run(_chay("totp"))
    assert (ok, da_qua) == (True, ["totp"])


def test_tai_khoan_khong_co_authenticator_thi_van_cho_bam_co():
    ok, phien, da_qua, ma = asyncio.run(_chay("dp", co_auth=False, han=16))
    assert ok is False and not ma
    assert da_qua == ["dp", "selection", "dp"], "thử một vòng rồi ở lại trang bấm «Có», không quay vòng"
    assert "điện thoại" in (phien.message or "")


def test_ket_o_buoc_mat_khau_thi_dong_ngay_khong_bam_lung_tung(monkeypatch):
    monkeypatch.setattr(auto_login, "_QUA_MAT_KHAU_S", 5.0, raising=False)
    ok, phien, da_qua, _ = asyncio.run(_chay("pwd", han=40, doi={"pwd": "ket"}))
    assert (ok, phien.state, da_qua) == (False, "failed", ["ket"])
    assert "mật khẩu" in phien.error


def test_google_bao_sai_mat_khau_thi_dong_ngay():
    ok, phien, da_qua, _ = asyncio.run(_chay("pwd", han=40, doi={"pwd": "sai-mk"}))
    assert (ok, phien.state, da_qua) == (False, "failed", ["sai-mk"])
    assert phien.error_code == "sai_mat_khau" and phien.error == "Google báo mật khẩu không đúng: «Mật khẩu đã đổi 9 ngày trước»"


def test_bang_chon_khong_co_cach_may_lam_duoc_thi_dung():
    ok, phien, da_qua, _ = asyncio.run(_chay("selection", han=60, doi={"selection": "bang-la"}))
    assert (ok, phien.state, da_qua) == (False, "need_human", ["bang-la"])
