"""Đăng nhập ChatGPT xong tự cấp quyền Codex, chạy trong trình duyệt THẬT với các trang của auth.openai.com dựng giả."""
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

from src import openai_native_login as oai  # noqa: E402

VE = "http://localhost:1455/auth/callback?code=ma-gia&state=st-1"
URL = "https://auth.openai.com/oauth/authorize?state=st-1"


def _di(den: str) -> str:
    return f"onclick=\"event.preventDefault();location.href='{den}'\""


DONG_Y = f"<p>Codex</p><button>Hủy</button><button type=submit {_di(VE)}>Tiếp tục</button>"
TRANG = {
    "dong_y": {"/oauth/authorize": "<script>location.href='/sign-in-with-chatgpt/codex/consent'</script>",
               "/sign-in-with-chatgpt/codex/consent": DONG_Y},
    "tu_dong": {"/oauth/authorize": f"<script>location.href='{VE}'</script>"},
    "chon_tk": {"/oauth/authorize": "<script>location.href='/choose-an-account'</script>",
                "/choose-an-account": f"<button>khac@example.com</button><button {_di('/codex/consent')}>chu@example.com</button>",
                "/codex/consent": DONG_Y},
    "mat_khau": {"/oauth/authorize": "<script>location.href='/log-in'</script>",
                 "/log-in": f"<form><input type=email name=email><button type=submit {_di('/log-in/password')}>Tiếp tục</button></form>",
                 "/log-in/password": f"<form><input type=password name=password><button type=submit {_di('/codex/consent')}>Tiếp tục</button></form>",
                 "/codex/consent": DONG_Y},
    "khong_gian": {"/oauth/authorize": "<script>location.href='/workspace'</script>",
                   "/workspace": f"<button>Trợ giúp</button><ul><li><button>Tài khoản cá nhân</button></li><li><button {_di('/codex/consent')}>Nhóm giả</button></li></ul>", "/codex/consent": DONG_Y},
    "chi_ca_nhan": {"/oauth/authorize": "<script>location.href='/workspace'</script>",
                    "/workspace": f"<main><button>Quay lại</button><ul><li><button {_di('/codex/consent')}>Tài khoản cá nhân</button></li></ul><p><a href='/tro-giup'>Trợ giúp</a></p></main>", "/codex/consent": DONG_Y},
    "xac_minh": {"/oauth/authorize": "<div class=cf-turnstile>ô xác minh</div>"},
    "ket": {"/oauth/authorize": "<script>location.href='/add-phone'</script>", "/add-phone": "<input type=tel name=phone inputmode=numeric>"},
    "la": {"/oauth/authorize": "<script>location.href='/trang-la'</script>"},
}


async def _chay(ten: str):
    bam: list[str] = []

    async def tra(route):
        duong = route.request.url.split("auth.openai.com", 1)[1].split("?")[0]
        bam.append(duong)
        await route.fulfill(status=200, content_type="text/html; charset=utf-8", body=TRANG[ten].get(duong, ""))

    phien = oai.OpenAILoginSession(profile="p", email="chu@example.com", state="running", message="", lien_ket_url=URL)
    async with async_playwright() as p:
        b = await p.chromium.launch(executable_path="/usr/bin/chromium", args=["--no-sandbox"])
        try:
            page = await b.new_page()
            await page.route("https://auth.openai.com/**", tra)
            return await oai._dong_y_codex(phien, page, "mat-khau-gia", cho_giay=25.0 if ten != "la" else 4.0), bam
        finally:
            await b.close()


@pytest.mark.parametrize("ten", ["dong_y", "tu_dong", "chon_tk", "mat_khau", "khong_gian", "chi_ca_nhan"])
def test_tu_cap_quyen_va_nhan_dia_chi_quay_ve(ten):
    ve, _ = asyncio.run(_chay(ten))
    assert ve == VE


@pytest.mark.parametrize("ten,chu", [("xac_minh", "người thật"), ("ket", "^can_so_dien_thoai$"), ("la", "/trang-la")])
def test_khong_tu_qua_duoc_thi_noi_ro(ten, chu):
    with pytest.raises(RuntimeError, match=chu):
        asyncio.run(_chay(ten))


def test_noi_hong_van_giu_phien_va_khong_lo_dia_chi(monkeypatch):
    class Pool:
        async def get(self, **_):
            raise ValueError(f"hỏng ở {VE}")
    monkeypatch.setattr(oai, "pool", Pool())
    phien = oai.OpenAILoginSession(profile="p", email="chu@example.com", state="success", message="", lien_ket_url=URL)
    phien.access_token = "t"
    asyncio.run(oai._noi_codex(phien, "mk"))
    assert (phien.state, phien.lien_ket_callback) == ("success", "") and "ma-gia" not in phien.lien_ket_loi and phien.lien_ket_loi
    assert "lien_ket" not in str(phien.to_dict())


@pytest.mark.parametrize("ma,chet", [(401, True), (200, False), (403, False), (500, False)])
def test_phien_bi_thu_hoi_thi_khong_tinh_la_con_dang_nhap(ma, chet):
    async def chay():
        async with async_playwright() as p:
            b = await p.chromium.launch(executable_path="/usr/bin/chromium", args=["--no-sandbox"])
            try:
                page = await b.new_page()
                nhan = []

                async def tra(route):
                    la_me = route.request.url.endswith("/backend-api/me")
                    if la_me:
                        nhan.append(route.request.headers.get("authorization"))
                    await route.fulfill(status=ma if la_me else 200, content_type="text/html", body="{}")

                await page.route("https://chatgpt.com/**", tra)
                await page.goto("https://chatgpt.com/")
                return await oai._phien_da_chet(page, "token-gia"), nhan
            finally:
                await b.close()

    assert asyncio.run(chay()) == (chet, ["Bearer token-gia"])
