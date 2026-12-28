import asyncio
import os
from types import SimpleNamespace
from urllib.parse import urlsplit

import pytest
from playwright.async_api import async_playwright

from src import claude_web_login as claude


# Ảnh chỉ kèm Chromium của hệ điều hành; máy khác thì để Playwright tự tìm.
_CHROMIUM = "/usr/bin/chromium" if os.path.exists("/usr/bin/chromium") else None
_EMAIL = "phien@example.invalid"
_LIEN_KET = "https://claude.ai/oauth/authorize?state=trang-thai-gia"
_DUONG_QUAY_VE = "/oauth/code/callback"


@pytest.mark.parametrize(
    "co_noi,email_trang,may_chu,da_gui,nhan",
    [
        (True, _EMAIL, "platform.claude.com", True, True),
        (True, _EMAIL, "console.anthropic.com", True, True),
        (True, "khac@example.invalid", "platform.claude.com", False, False),
        (True, "o'" + _EMAIL, "platform.claude.com", False, False),
        (True, _EMAIL, "platform.claude.com.example.invalid", True, False),
        (False, _EMAIL, "platform.claude.com", False, False),
    ],
)
def test_noi_claude_trong_ho_so(monkeypatch, co_noi, email_trang, may_chu, da_gui, nhan):
    async def chay():
        dia_chi_quay_ve = f"https://{may_chu}{_DUONG_QUAY_VE}"
        callback = f"{dia_chi_quay_ve}?code=ma-gia&state=trang-thai-gia"
        da_mo = []
        da_bam = []
        da_dong = []

        async def chan_mang(route):
            url = route.request.url
            if url == "https://claude.ai/":
                await route.fulfill(content_type="text/html", body="<p>Đã đăng nhập</p>")
            elif url == _LIEN_KET:
                da_mo.append("sessionKey=phien-gia" in (await route.request.all_headers()).get("cookie", ""))
                await route.fulfill(content_type="text/html", body=f"""
                    <p>{email_trang}</p>
                    <form action="{dia_chi_quay_ve}">
                        <input type="hidden" name="code" value="ma-gia">
                        <input type="hidden" name="state" value="trang-thai-gia">
                        <button type="submit">Authorize</button>
                    </form>
                """)
            elif urlsplit(url).path == _DUONG_QUAY_VE:
                da_bam.append(url)
                await route.fulfill(content_type="text/html", body="<p>Đã quay về</p>")
            else:
                await route.abort()

        async with async_playwright() as trinh_duyet:
            chrome = await trinh_duyet.chromium.launch(executable_path=_CHROMIUM, args=["--no-sandbox"])
            try:
                ctx = await chrome.new_context(service_workers="block")
                await ctx.route("**/*", chan_mang)
                await ctx.add_cookies([{
                    "name": "sessionKey", "value": "phien-gia", "url": "https://claude.ai/",
                }])

                async def lay_ho_so(**_):
                    return ctx

                async def dong_ho_so(profile, **_):
                    da_dong.append(profile)
                    await ctx.close()

                monkeypatch.setattr(claude, "pool", SimpleNamespace(
                    get=lay_ho_so,
                    dau_dang_nhap=lambda _: None,
                    xong_dang_nhap=lambda _: None,
                    close_profile=dong_ho_so,
                ))
                monkeypatch.setattr(claude, "_CHO_NOI_GIAY", 5)
                session = claude.ClaudeWebLoginSession(
                    profile="ho-so-gia",
                    email=_EMAIL,
                    lien_ket_url=_LIEN_KET if co_noi else "",
                )
                await claude._run_email(session)

                ket_qua = session.to_dict()
                assert ket_qua["state"] == "success"
                assert ket_qua["session_key"] == "phien-gia"
                assert session.message == "Profile đã có Claude session — không cần đăng nhập"
                assert da_dong == ["ho-so-gia"]
                assert da_mo == ([True] if co_noi else [])
                assert da_bam == ([callback] if da_gui else [])
                assert ket_qua["lien_ket_callback"] == (callback if nhan else "")
                assert bool(ket_qua["lien_ket_loi"]) == (co_noi and not nhan)
                if email_trang != _EMAIL:
                    assert ket_qua["lien_ket_loi"] == "Email trên trang cấp quyền không khớp phiên web"
            finally:
                await chrome.close()

    asyncio.run(chay())


def test_chua_hien_email_thi_khong_bam():
    async def chay():
        async def chan_mang(route):
            if route.request.url == _LIEN_KET:
                await route.fulfill(content_type="text/html", body="""
                    <form onsubmit="event.preventDefault(); document.body.dataset.bam = '1'">
                        <button type="submit">Authorize</button>
                    </form>
                """)
            else:
                await route.abort()

        async with async_playwright() as trinh_duyet:
            chrome = await trinh_duyet.chromium.launch(executable_path=_CHROMIUM, args=["--no-sandbox"])
            try:
                ctx = await chrome.new_context(service_workers="block")
                await ctx.route("**/*", chan_mang)
                page = await ctx.new_page()
                await page.goto(_LIEN_KET)
                assert await claude._dong_y_claude(page, _EMAIL) == ""
                assert await page.locator("body").get_attribute("data-bam") is None
            finally:
                await chrome.close()

    asyncio.run(chay())


@pytest.mark.parametrize("trang_thai", ["luot-khac", "trang-thai-gia&state=luot-khac"])
def test_khong_nhan_quay_ve_sai_luot(monkeypatch, trang_thai):
    async def chay():
        callback = (
            f"https://platform.claude.com{_DUONG_QUAY_VE}"
            f"?code=ma-gia&state={trang_thai}"
        )

        async def chan_mang(route):
            if route.request.url == _LIEN_KET:
                await route.fulfill(content_type="text/html", body=f"<script>location.href = '{callback}'</script>")
            elif route.request.url == callback:
                await route.fulfill(content_type="text/html", body="<p>Đã quay về</p>")
            else:
                await route.abort()

        async with async_playwright() as trinh_duyet:
            chrome = await trinh_duyet.chromium.launch(executable_path=_CHROMIUM, args=["--no-sandbox"])
            try:
                ctx = await chrome.new_context(service_workers="block")
                await ctx.route("**/*", chan_mang)
                page = await ctx.new_page()
                monkeypatch.setattr(claude, "_CHO_NOI_GIAY", 5)
                session = claude.ClaudeWebLoginSession(
                    profile="ho-so-gia",
                    email=_EMAIL,
                    lien_ket_url=_LIEN_KET,
                )
                await claude._noi_claude(session, page)
                assert page.url == callback
                assert session.lien_ket_callback == ""
                assert session.lien_ket_loi == "Địa chỉ quay về không hợp lệ"
            finally:
                await chrome.close()

    asyncio.run(chay())


def test_cau_hoi_hien_sau_khi_bam_thi_nguoi_tra_loi_xong_may_bam_lai(monkeypatch):
    """Đo thật 27/12/2026: trang hỏi chọn hình SAU khi bấm đồng ý, trả lời xong thì đứng lại ở nút đồng ý. Giờ người làm không tính vào hạn."""
    async def chay():
        callback = f"https://platform.claude.com{_DUONG_QUAY_VE}?code=ma-gia&state=trang-thai-gia"
        hoi = {"con": 0, "da_hoi": False}

        async def chan_mang(route):
            if route.request.url == _LIEN_KET:
                await route.fulfill(content_type="text/html; charset=utf-8", body=f"""<p>{_EMAIL}</p>
                    <button type="button" onclick="window.lan = (window.lan || 0) + 1; if (window.lan > 1) location.href = '{callback}'">Uỷ quyền</button>""")
            elif route.request.url == callback:
                await route.fulfill(content_type="text/html", body="<p>Đã quay về</p>")
            else:
                await route.abort()

        async def dang_hoi(page):
            if not hoi["da_hoi"] and await page.evaluate("window.lan === 1"):
                hoi.update(da_hoi=True, con=12)
            hoi["con"] -= 1
            return hoi["con"] > 0

        async with async_playwright() as trinh_duyet:
            chrome = await trinh_duyet.chromium.launch(executable_path=_CHROMIUM, args=["--no-sandbox"])
            try:
                ctx = await chrome.new_context(service_workers="block")
                await ctx.route("**/*", chan_mang)
                page = await ctx.new_page()
                monkeypatch.setattr("src.solvers.turnstile.is_challenge_showing", dang_hoi)
                monkeypatch.setattr(claude, "_CHO_NOI_GIAY", 2)
                monkeypatch.setattr(claude, "NHIP_CHO_NGUOI_GIAY", 0.3)
                session = claude.ClaudeWebLoginSession(profile="ho-so-gia", email=_EMAIL, lien_ket_url=_LIEN_KET)
                await claude._noi_claude(session, page)
                assert (session.lien_ket_callback, session.lien_ket_loi) == (callback, "")
            finally:
                await chrome.close()

    asyncio.run(chay())
