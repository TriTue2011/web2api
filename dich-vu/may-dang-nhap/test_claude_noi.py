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
# Dạng Claude Code 2.1.358 in thật (đo 27/12): không mang state.
_RUT_GON = "https://claude.ai/oauth/authorize?z-chuoi-rut-gon-gia&login_hint=phien%40example.invalid"
_DUONG_QUAY_VE = "/oauth/code/callback"


@pytest.mark.parametrize("lien_ket", [_LIEN_KET, _RUT_GON])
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
def test_noi_claude_trong_ho_so(monkeypatch, co_noi, email_trang, may_chu, da_gui, nhan, lien_ket):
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
            elif url == "https://claude.ai/api/account":
                await route.fulfill(json={"email_address": _EMAIL})
            elif url == lien_ket:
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
                    lien_ket_url=lien_ket if co_noi else "",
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


@pytest.mark.parametrize("lien_ket,trang_thai", [
    (_LIEN_KET, "luot-khac"), (_LIEN_KET, "trang-thai-gia&state=luot-khac"),
    (_RUT_GON, ""), (_RUT_GON, "mot&state=hai"),
])
def test_khong_nhan_quay_ve_sai_luot(monkeypatch, lien_ket, trang_thai):
    async def chay():
        callback = (
            f"https://platform.claude.com{_DUONG_QUAY_VE}"
            f"?code=ma-gia&state={trang_thai}"
        )

        async def chan_mang(route):
            if route.request.url == lien_ket:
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
                    lien_ket_url=lien_ket,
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


def test_cu_bam_roi_luc_trang_chua_san_sang_thi_bam_lai(monkeypatch):
    # Đo thật 27/12: trang đồng ý hiện nút trước khi gắn xong mã, cú bấm đầu mất và trang đứng yên tới hết giờ.
    async def chay():
        callback = f"https://platform.claude.com{_DUONG_QUAY_VE}?code=ma-gia&state=trang-thai-gia"

        async def chan_mang(route):
            if route.request.url == _LIEN_KET:
                await route.fulfill(content_type="text/html; charset=utf-8", body=f"""<p>{_EMAIL}</p>
                    <button type="button">Authorize</button>
                    <script>setTimeout(() => document.querySelector('button').onclick = () => location.href = '{callback}', 800)</script>""")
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
                monkeypatch.setattr(claude, "_CHO_NOI_GIAY", 6)
                monkeypatch.setattr(claude, "_BAM_LAI_GIAY", 1)
                session = claude.ClaudeWebLoginSession(profile="ho-so-gia", email=_EMAIL, lien_ket_url=_LIEN_KET)
                await claude._noi_claude(session, page)
                assert (session.lien_ket_callback, session.lien_ket_loi) == (callback, "")
            finally:
                await chrome.close()

    asyncio.run(chay())


@pytest.mark.parametrize("con_han", [True, False])
def test_cau_hoi_het_gio_thi_mo_lai_trang_trong_han_cho_nguoi(monkeypatch, con_han):
    # Đo thật 27/12: không ai trả lời thì sau 2 phút câu hỏi tự đóng, nút đồng ý bị khoá, trang không làm gì nữa.
    async def chay():
        callback = f"https://platform.claude.com{_DUONG_QUAY_VE}?code=ma-gia&state=trang-thai-gia"
        lan_mo = []

        async def chan_mang(route):
            if route.request.url == _LIEN_KET:
                lan_mo.append(1)
                bam = "this.disabled = true; window.hoi = true" if len(lan_mo) == 1 else f"location.href = '{callback}'"
                await route.fulfill(content_type="text/html; charset=utf-8", body=f"""<p>{_EMAIL}</p>
                    <button type="button" onclick="{bam}">Authorize</button>""")
            elif route.request.url == callback:
                await route.fulfill(content_type="text/html", body="<p>Đã quay về</p>")
            else:
                await route.abort()

        hoi = {"con": 3}

        async def dang_hoi(page):
            if not await page.evaluate("!!window.hoi"):
                return False
            hoi["con"] -= 1
            return hoi["con"] > 0

        async with async_playwright() as trinh_duyet:
            chrome = await trinh_duyet.chromium.launch(executable_path=_CHROMIUM, args=["--no-sandbox"])
            try:
                ctx = await chrome.new_context(service_workers="block")
                await ctx.route("**/*", chan_mang)
                page = await ctx.new_page()
                monkeypatch.setattr("src.solvers.turnstile.is_challenge_showing", dang_hoi)
                monkeypatch.setattr(claude, "_CHO_NOI_GIAY", 6)
                monkeypatch.setattr(claude, "_MO_LAI_GIAY", 0.5)
                monkeypatch.setattr(claude, "NHIP_CHO_NGUOI_GIAY", 0.1)
                monkeypatch.setattr(claude, "CHO_NGUOI_GIAY", 540 if con_han else 0.3)
                session = claude.ClaudeWebLoginSession(profile="ho-so-gia", email=_EMAIL, lien_ket_url=_LIEN_KET)
                await claude._noi_claude(session, page)
                if con_han:
                    assert (len(lan_mo), session.lien_ket_callback, session.lien_ket_loi) == (2, callback, "")
                else:
                    assert (len(lan_mo), session.lien_ket_callback, session.lien_ket_loi) == (1, "", "Hết giờ chờ xác minh liên kết")
            finally:
                await chrome.close()

    asyncio.run(chay())
