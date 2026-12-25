"""Luồng đăng nhập meta.ai chạy trong trình duyệt THẬT, các trang của auth.meta.com dựng giả."""
from __future__ import annotations

import asyncio
import os
import sys
from urllib.parse import unquote

import pytest

if os.path.isdir("/app/src"):
    sys.path.insert(0, "/app")
else:
    pytest.skip("cần trình duyệt trong ảnh may-dang-nhap", allow_module_level=True)

from patchright.async_api import async_playwright  # noqa: E402

from src import meta_ai_login as mt  # noqa: E402

XONG = "https://www.meta.ai/xong"


def _o(loai: str, den: str) -> str:
    return f"<form onsubmit=\"event.preventDefault();location.href='{den}?v='+this.x.value\"><input name=x {loai}><button>Tiếp</button></form>"


TRANG = {
    "/": "<button onclick=\"location.href='/email'\">Tiếp tục bằng Facebook</button><button onclick=\"location.href='/email'\">Dùng email hoặc số di động</button>",
    "/email": _o('type=email autocomplete="username"', "/mk"),
    "/mk": _o("type=password", "/ma"),
    "/ma": _o('autocomplete="one-time-code"', XONG),
}


async def _chay(trang: dict, **kw):
    di: list[str] = []

    async def tra(route):
        u = route.request.url
        if "auth.meta.com" in u:
            di.append(u.split("auth.meta.com", 1)[1])
            return await route.fulfill(status=200, content_type="text/html; charset=utf-8", body=trang[di[-1].split("?")[0]])
        if u.startswith(XONG):
            di.append("xong?" + u.split("?", 1)[1])
            return await route.fulfill(status=200, headers={"set-cookie": "ecto_1_sess=phien-gia; Path=/; Secure"}, body="ok")
        if u.endswith("/api/oidc/start"):
            return await route.fulfill(status=200, content_type="text/html", body="<script>location.href='https://auth.meta.com/'</script>")
        await route.fulfill(status=200, content_type="text/html", body="chưa đăng nhập")

    s = mt.MuseWebLoginSession(profile="meta-gia", email="chu@example.com", state="running", message="", **kw)
    async with async_playwright() as p:
        b = await p.chromium.launch(executable_path="/usr/bin/chromium", args=["--no-sandbox"])
        try:
            ctx = await b.new_context()
            await ctx.route("**/*", tra)
            return await mt._dang_nhap(s, ctx, await ctx.new_page(), "mat-khau-gia"), s, di
        finally:
            await b.close()


def test_di_het_cac_buoc_roi_nhan_phien():
    ok, _, di = asyncio.run(_chay(TRANG, totp_secret="JBSWY3DPEHPK3PXP"))
    assert ok and unquote(di[2]) == "/mk?v=chu@example.com"
    assert di[3] == "/ma?v=mat-khau-gia" and di[4].removeprefix("xong?v=").isdigit()


def test_gui_ma_ve_email_thay_vi_hoi_mat_khau(monkeypatch):
    async def ma(session, ctx):
        return "445566"

    monkeypatch.setattr(mt, "_cho_ma_nguoi_nhap", ma)
    ok, _, di = asyncio.run(_chay({**TRANG, "/mk": _o("type=text aria-label=Mã", XONG)}))
    assert ok and di[-1] == "xong?v=445566"


def test_buoc_la_thi_giu_trang_cho_nguoi(monkeypatch):
    monkeypatch.setattr(mt, "_CHO_NGUOI_GIAY", 1.0)
    goc = mt._cho
    monkeypatch.setattr(mt, "_cho", lambda ctx, page, khac="": goc(ctx, page, khac, 3.0))
    ok, s, _ = asyncio.run(_chay({**TRANG, "/mk": "<h1>Tạo tài khoản mới</h1>"}))
    assert not ok and s.state == "need_manual" and "màn hình trình duyệt" in s.message


def test_doc_khoa_trong_trang_chu():
    khoa = "ecto1:" + "Ab9_-" * 20
    trang = '<script>self.push([1,"{\\"viewerId\\":\\"1\\",\\"accessToken\\":\\"' + khoa + '\\",\\"x\\":1}"])</script>'
    assert mt._KHOA.search(trang)[1] == khoa
    assert not mt._KHOA.search('"accessToken":null') and not mt._KHOA.search('\\"accessToken\\":\\"\\"')


def test_hop_thoai_sau_ma_thi_bam_nut_chinh(monkeypatch):
    """Đo thật 25/12/2026: nhận mã xong Meta hiện «Lưu thông tin đăng nhập?» trên chính trang mã, chỉ ghi phiên khi hộp được
    trả lời. Nút đóng chỉ có biểu tượng; nút chính có chữ."""
    async def ma(session, ctx):
        return "445566"

    monkeypatch.setattr(mt, "_cho_ma_nguoi_nhap", ma)
    monkeypatch.setattr(mt, "_CHO_NGUOI_GIAY", 1.0)
    goc = mt._cho
    monkeypatch.setattr(mt, "_cho", lambda ctx, page, khac="": goc(ctx, page, khac, 3.0))
    hop = ("<div role=dialog hidden id=h><button aria-label=Đóng onclick=\"h.hidden=true\">✕</button>"
           f"<button onclick=\"location.href='{XONG}?v=luu'\">Lưu</button><button>Lúc khác</button></div>")
    trang_ma = ("<form onsubmit=\"event.preventDefault();h.hidden=false\"><input name=x type=text aria-label=Mã>"
                "<button>Tiếp</button></form>" + hop)
    ok, _, di = asyncio.run(_chay({**TRANG, "/mk": trang_ma}))
    assert ok and di[-1] == "xong?v=luu"
