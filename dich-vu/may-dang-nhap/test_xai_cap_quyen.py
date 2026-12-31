"""Đăng nhập accounts.x.ai rồi cho phép Grok CLI, chạy trong trình duyệt THẬT với các trang của xAI và Google dựng giả."""
from __future__ import annotations

import asyncio
import os
import sys

import pytest

if os.path.isdir("/app/src"):
    sys.path.insert(0, "/app")
else:
    pytest.skip("cần trình duyệt trong ảnh may-dang-nhap", allow_module_level=True)

from patchright.async_api import async_playwright  # noqa: E402

from src import grok_web_login as gw, xai_cap_quyen as xai  # noqa: E402

URL = "https://accounts.x.ai/oauth2/device?user_code=ABCD-1234"
COOKIE = ("<div id=onetrust-consent-sdk><button id=onetrust-reject-all-handler onclick=\"this.parentNode.remove()\">Reject All</button>"
          "<button>Accept All Cookies</button></div>")


def _di(den: str) -> str:
    return f"onclick=\"event.preventDefault();location.href='{den}'\""


MA_MAY = COOKIE + "<form><input name=user_code type=hidden><input autocomplete=one-time-code value='ABCD-1234'><button type=submit {}>Continue</button></form>"
CHO_PHEP = f"<h1>Authorize Grok Build</h1><button {_di('/tu-choi')}>Deny</button><button {_di('/oauth2/device/approve')}>Allow</button>"
DANG_DUYET = "<script>setTimeout(()=>location.href='/oauth2/device/done',3500)</script>"  # trang trung gian, chưa có nút nào
CACH = (f"<button {_di('/sai')}>Login with X</button><button {_di('https://accounts.google.com/o/oauth2')}>Login with Google</button>"
        f"<button {_di('/sign-in?email=1')}>Login with email</button>")
# Trang tự kiểm tra bằng một script chậm; bấm sớm hoặc bấm bằng lệnh trong trang (không phải cú bấm thật) thì bị từ chối.
TU_KIEM = ("<script>let xong=0;fetch('/kiem').then(()=>{xong=1})</script><button>Deny</button>"
           "<button onclick=\"location.href=(xong&&event.isTrusted)?'/oauth2/device/approve':'/tu-choi'\">Allow</button>")
XONG = "<h1>Device Authorized</h1><button>Close</button>"
CHUNG = {"/oauth2/device/done": XONG, "/oauth2/device/approve": DANG_DUYET, "/authorize": CHO_PHEP}
TRANG = {
    "da_dang_nhap": {"/oauth2/device": MA_MAY.format(_di("/authorize"))},
    "tu_kiem": {"/oauth2/device": MA_MAY.format(_di("/authorize")), "/authorize": TU_KIEM, "/kiem": "ok"},
    "email": {"/oauth2/device": MA_MAY.format(_di("/sign-in")), "/sign-in": CACH,
              "/sign-in?email=1": f"<form><input type=email name=email><button type=submit {_di('/mk')}>Next</button></form>",
              "/mk": f"<form><input type=password name=password><button type=submit {_di('/authorize')}>Login</button></form>"},
    "google": {"/oauth2/device": MA_MAY.format(_di("/sign-in")), "/sign-in": CACH,
               "google": f"<div data-identifier='chu@example.com' {_di('https://accounts.x.ai/authorize')}>chu@example.com</div>"},
    "google_ve_trang_ma": {"/oauth2/device": MA_MAY.format(_di("/sign-in")), "/sign-in": CACH,
                           "google": f"<div data-identifier='chu@example.com' {_di('https://accounts.x.ai/oauth2/device?sau=1')}>chu@example.com</div>",
                           "/oauth2/device?sau=1": MA_MAY.format(_di("/authorize"))},
    "tai_khoan_moi": {"/oauth2/device": MA_MAY.format(_di("/sign-up")), "/sign-up": "<input name=givenName><button>Complete sign up</button>"},
    "xac_minh": {"/oauth2/device": MA_MAY.format(_di("/mk")),
                 "/mk": f"<form><input type=password name=password><div class=cf-turnstile>ô</div><button type=button>Login</button></form>"},
    "sai_mk": {"/oauth2/device": MA_MAY.format(_di("/mk")),
               "/mk": "<form><input type=password name=password><p role=alert>Wrong password</p><button type=button>Login</button></form>"},
}


async def _chay(ten: str, cach: str = "email"):
    da_mo: list[str] = []

    async def tra(route):
        u = route.request.url
        duong = "google" if "accounts.google.com" in u else u.split("accounts.x.ai", 1)[1]
        duong = duong if duong in TRANG[ten] else duong.split("?")[0]
        if duong == "/kiem":
            await asyncio.sleep(3.0)
        else:
            da_mo.append(duong)
        await route.fulfill(status=200, content_type="text/html; charset=utf-8", body={**CHUNG, **TRANG[ten]}.get(duong, "lạ"))

    phien = gw.GrokWebLoginSession(profile="p", email="chu@example.com", state="running", message="", method=cach, lien_ket_url=URL)
    async with async_playwright() as p:
        b = await p.chromium.launch(executable_path="/usr/bin/chromium", args=["--no-sandbox"])
        try:
            page = await b.new_page()
            await page.route("https://accounts.x.ai/**", tra)
            await page.route("https://accounts.google.com/**", tra)
            try:
                await xai.cap_quyen(phien, page, "mat-khau-gia", cho_giay=40.0)
                loi = ""
            except RuntimeError as exc:
                loi = str(exc)
            return phien, da_mo, loi
        finally:
            await b.close()


@pytest.mark.parametrize("ten,cach", [("da_dang_nhap", "email"), ("tu_kiem", "email"), ("email", "email"), ("google", "google"), ("google_ve_trang_ma", "google")])
def test_tu_dang_nhap_va_cho_phep(ten, cach):
    _, da_mo, loi = asyncio.run(_chay(ten, cach))
    assert loi == "" and da_mo[-1] == "/oauth2/device/done"
    assert not {"/sai", "/tu-choi"} & set(da_mo)


@pytest.mark.parametrize("ten,chu", [("tai_khoan_moi", "chưa có ở xAI"), ("sai_mk", "Wrong password")])
def test_khong_qua_duoc_thi_noi_ro(ten, chu, monkeypatch):
    monkeypatch.setattr(xai, "DUNG_YEN_GIAY", 3.0)
    _, _, loi = asyncio.run(_chay(ten))
    assert chu in loi


def test_o_xac_minh_thi_dung_cho_nguoi(monkeypatch):
    monkeypatch.setattr(xai, "DUNG_YEN_GIAY", 3.0)
    monkeypatch.setattr(xai, "CHO_NGUOI_GIAY", 5.0)
    phien, _, loi = asyncio.run(_chay("xac_minh"))
    assert phien.state == "need_manual" and "/mk" in loi


def test_chi_nhan_dia_chi_cua_xai():
    phien = gw.GrokWebLoginSession(profile="p", email="a@example.com", lien_ket_url="https://example.com/oauth2/device?user_code=A")
    with pytest.raises(RuntimeError, match="không phải của xAI"):
        asyncio.run(xai.cap_quyen(phien, None, "x"))
