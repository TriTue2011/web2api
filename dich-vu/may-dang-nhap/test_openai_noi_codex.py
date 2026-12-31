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
from src import github_codex_onboard as codex  # noqa: E402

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


def _yeu_cau_codex():
    return codex.CodexOnboardReq(
        auth_url=URL,
        github_email="tai-khoan@example.invalid",
        github_password="mat-khau-gia",
        gmail_email="hop-thu@example.invalid",
        gmail_app_password="mat-khau-thu-gia",
    )


@pytest.mark.parametrize("url", [
    "https://[may-gia/oauth?state=st-1",
    "https://may.invalid:sai/oauth?state=st-1",
    URL + "&redirect_uri=https://[may-gia/callback",
    URL + "&redirect_uri=https://may.invalid:99999/callback",
    "https://auth.openai.com/oauth/authorize",
    "https://auth.openai.com/oauth/authorize?state=",
    URL + "&state=st-2",
])
def test_codex_url_oauth_loi_tra_failed_truoc_khi_mo_trang(monkeypatch, url):
    from unittest.mock import AsyncMock

    req = _yeu_cau_codex()
    req.auth_url = url
    lay = AsyncMock(side_effect=RuntimeError("Không được mở trình duyệt"))
    monkeypatch.setattr(codex.pool, "get", lay)
    monkeypatch.setattr(codex.pool, "close_profile", AsyncMock())
    ket_qua = asyncio.run(codex.run_codex_onboard(req))
    assert ket_qua["state"] == "failed"
    assert url not in str(ket_qua)
    lay.assert_not_awaited()


def test_codex_khong_lo_ma_khi_mo_va_dong_ho_so_loi(monkeypatch, caplog):
    from unittest.mock import AsyncMock

    req = _yeu_cau_codex()
    monkeypatch.setattr(codex.pool, "get", AsyncMock(side_effect=RuntimeError(f"Lỗi mở {VE}")))
    monkeypatch.setattr(codex.pool, "close_profile", AsyncMock(side_effect=ValueError(f"Lỗi đóng {VE}")))
    ket_qua = asyncio.run(codex.run_codex_onboard(req))
    assert ket_qua["state"] == "failed"
    assert ket_qua["error"]
    for bi_mat in ("ma-gia", "st-1"):
        assert bi_mat not in str(ket_qua)
        assert bi_mat not in caplog.text


def test_codex_khong_dong_ho_so_cua_luot_dang_chay(monkeypatch):
    async def chay():
        da_mo = asyncio.Event()
        cho_xong = asyncio.Event()
        da_dong = []
        da_lay = []

        async def lay(profile, **_):
            da_lay.append(profile)
            if len(da_lay) > 1:
                raise RuntimeError("Mở lại hồ sơ đang dùng")
            da_mo.set()
            await cho_xong.wait()
            raise RuntimeError("Kết thúc lượt giả")

        async def dong(profile, bo_qua_khi_dang_nhap):
            assert bo_qua_khi_dang_nhap
            assert not codex.pool.dang_dang_nhap(profile)
            da_dong.append(profile)

        monkeypatch.setattr(codex.pool, "get", lay)
        monkeypatch.setattr(codex.pool, "close_profile", dong)
        req = _yeu_cau_codex()
        dau = asyncio.create_task(codex.run_codex_onboard(req))
        try:
            await asyncio.wait_for(da_mo.wait(), 2)
            sau = await codex.run_codex_onboard(req)
            assert sau == {"state": "failed", "error": "Hồ sơ đang bận"}
            assert len(da_lay) == 1
            assert codex.pool.dang_dang_nhap(da_lay[0])
            assert not da_dong
        finally:
            cho_xong.set()
            await dau
        assert da_dong == da_lay
        assert not codex.pool.dang_dang_nhap(da_lay[0])

    asyncio.run(chay())


async def _chay_onboard_gia(monkeypatch, req, noi_dung, chuan_bi=None):
    from unittest.mock import AsyncMock

    async with async_playwright() as p:
        b = await p.chromium.launch(executable_path="/usr/bin/chromium", args=["--no-sandbox"])
        try:
            page = await b.new_page()

            async def tra(route):
                await route.fulfill(status=200, content_type="text/html; charset=utf-8",
                                    body="" if route.request.url == VE else noi_dung)

            await page.route("**/*", tra)
            monkeypatch.setattr(codex.pool, "get", AsyncMock(return_value=page.context))
            monkeypatch.setattr(codex.pool, "close_profile", AsyncMock())
            if chuan_bi:
                chuan_bi(page)
            return await asyncio.wait_for(codex.run_codex_onboard(req), 20)
        finally:
            await b.close()


@pytest.mark.parametrize("giao_thuc,cong", [("https", 443), ("http", 80)])
def test_codex_nhan_callback_khi_trinh_duyet_bo_cong_mac_dinh(monkeypatch, giao_thuc, cong):
    req = _yeu_cau_codex()
    dich = f"{giao_thuc}://quay-ve.invalid:{cong}/callback"
    req.auth_url = f"{URL}&redirect_uri={dich}"
    ve = f"{giao_thuc}://quay-ve.invalid/callback?code=ma-gia&state=st-1"
    trang = f"<button {_di(ve)}>Authorize</button>"
    ket_qua = asyncio.run(_chay_onboard_gia(monkeypatch, req, trang))
    assert ket_qua["state"] == "success"
    assert ket_qua["redirect_url"] == ve


def test_codex_nhan_callback_khi_dich_khong_co_duong_dan(monkeypatch):
    req = _yeu_cau_codex()
    dich = "https://quay-ve.invalid"
    req.auth_url = f"{URL}&redirect_uri={dich}"
    ve = f"{dich}/?code=ma-gia&state=st-1"
    sai = f"{dich}/khac?code=ma-khac&state=st-1"
    trang = f'<img src="{sai}"><button {_di(ve)}>Authorize</button>'
    ket_qua = asyncio.run(_chay_onboard_gia(monkeypatch, req, trang))
    assert ket_qua == {"state": "success", "redirect_url": ve}


def test_codex_bo_qua_callback_lap_state(monkeypatch):
    req = _yeu_cau_codex()
    sai = VE + "&state=st-2"
    trang = f'<img src="{sai}"><button {_di(VE)}>Authorize</button>'
    ket_qua = asyncio.run(_chay_onboard_gia(monkeypatch, req, trang))
    assert ket_qua["state"] == "success"
    assert ket_qua["redirect_url"] == VE


def test_codex_khong_dien_mat_khau_github_qua_http(monkeypatch):
    req = _yeu_cau_codex()
    req.auth_url = "http://github.com/login?state=st-1"
    da_dien = []
    trang = (
        '<input name="login"><input name="password" type="password">'
        '<input name="commit" type="button">'
        f'<button {_di(VE)}>Authorize</button>'
    )

    def chuan_bi(page):
        dien = page.fill

        async def ghi_nhan(sel, gia_tri, **kwargs):
            da_dien.append(sel)
            await dien(sel, gia_tri, **kwargs)

        monkeypatch.setattr(page, "fill", ghi_nhan)

    ket_qua = asyncio.run(_chay_onboard_gia(monkeypatch, req, trang, chuan_bi))
    assert ket_qua["state"] == "success"
    assert not da_dien


def test_codex_khong_dien_mat_khau_khi_chuyen_may_trong_luc_cho(monkeypatch):
    req = _yeu_cau_codex()
    req.auth_url = "https://github.com/login?state=st-1"
    da_chuyen = []
    da_dien = []
    trang = (
        '<input name="login" oninput="setTimeout(() => '
        "location.href='https://khac.invalid/login', 300)\">"
        '<script>if (location.hostname === "khac.invalid") {'
        'document.body.innerHTML = \'<input name="password" type="password">'
        '<input name="commit" type="button">\';'
        'document.querySelector("input").oninput = () => console.log("da-dien");'
        '}</script>'
        f'<button {_di(VE)}>Authorize</button>'
    )

    def chuan_bi(page):
        def ghi_nhan(khung):
            if khung.url == "https://khac.invalid/login":
                da_chuyen.append(khung.url)

        page.on("framenavigated", ghi_nhan)
        page.on("console", lambda tin: da_dien.append(tin.text) if tin.text == "da-dien" else None)

    ket_qua = asyncio.run(_chay_onboard_gia(monkeypatch, req, trang, chuan_bi))
    assert ket_qua["state"] == "success"
    assert da_chuyen
    assert not da_dien


def test_codex_microsoft_da_co_phien_bam_authorize(monkeypatch):
    req = _yeu_cau_codex()
    req.auth_url = "https://login.live.com/consent?state=st-1"
    trang = f"<button {_di(VE)}>Authorize</button>"
    ket_qua = asyncio.run(_chay_onboard_gia(monkeypatch, req, trang))
    assert ket_qua["state"] == "success"


@pytest.mark.parametrize("nut", ["Allow", "Đồng ý"])
def test_codex_microsoft_trang_dong_y_chi_co_mot_nut(monkeypatch, nut):
    req = _yeu_cau_codex()
    req.auth_url = "https://login.live.com/consent?state=st-1"
    trang = f"<p>Codex</p><button {_di(VE)}>{nut}</button>"
    ket_qua = asyncio.run(_chay_onboard_gia(monkeypatch, req, trang))
    assert ket_qua["state"] == "success"


def test_codex_microsoft_chi_co_nut_send_a_code(monkeypatch):
    from unittest.mock import AsyncMock

    req = _yeu_cau_codex()
    req.auth_url = "https://login.live.com/signin?state=st-1"
    lay_ma = AsyncMock(return_value="123456")
    monkeypatch.setattr(codex, "_fetch_imap_code", lay_ma)
    trang = (
        '<button onclick="this.remove();document.querySelector(\'div\').hidden=false">'
        'Send a code</button><div hidden><input name="otc">'
        f'<button type="submit" onclick="if (document.querySelector(\'input\').value '
        f'=== \'123456\') location.href=\'{VE}\'">Verify</button></div>'
    )
    ket_qua = asyncio.run(_chay_onboard_gia(monkeypatch, req, trang))
    assert ket_qua["state"] == "success"
    lay_ma.assert_awaited_once()
    assert lay_ma.await_args.kwargs["nha_cung_cap"] == "microsoft"


def test_codex_microsoft_khong_dung_mat_khau_github(monkeypatch):
    req = _yeu_cau_codex()
    req.auth_url = "https://login.live.com/signin?state=st-1"
    da_dien = []
    trang = '<input type="password"><input type="submit">'

    def chuan_bi(page):
        dien = page.fill

        async def ghi_nhan(sel, gia_tri, **kwargs):
            da_dien.append(sel)
            await dien(sel, gia_tri, **kwargs)

        monkeypatch.setattr(page, "fill", ghi_nhan)

        async def hien_dong_y():
            await page.wait_for_selector('input[type="password"]')
            await asyncio.sleep(4)
            await page.set_content(f"<button {_di(VE)}>Authorize</button>")

        asyncio.create_task(hien_dong_y())

    ket_qua = asyncio.run(_chay_onboard_gia(monkeypatch, req, trang, chuan_bi))
    assert ket_qua["state"] == "success"
    assert not da_dien


def test_codex_microsoft_chi_co_mat_khau_thi_bao_loi_som(monkeypatch):
    req = _yeu_cau_codex()
    req.auth_url = "https://login.live.com/signin?state=st-1"
    trang = '<input type="password" name="passwd"><input type="submit">'
    ket_qua = asyncio.run(_chay_onboard_gia(monkeypatch, req, trang))
    assert ket_qua["state"] == "failed"
    assert "không có lựa chọn mã dùng một lần" in ket_qua["error"]


def test_codex_dien_lai_ma_openai_khi_o_nhap_bi_dung_lai(monkeypatch):
    from unittest.mock import AsyncMock

    req = _yeu_cau_codex()
    req.github_email = "hop-thu@outlook.com.invalid"
    lay_ma = AsyncMock(side_effect=["123456", None])
    monkeypatch.setattr(codex, "_fetch_imap_code", lay_ma)
    trang = (
        '<p>Check your email</p><input inputmode="numeric">'
        f'<button type="submit" onclick="if (document.querySelector(\'input\').value '
        f'=== \'123456\') location.href=\'{VE}\'">Continue</button>'
    )
    lan_dien = []

    def chuan_bi(page):
        lop = type(page.locator("input"))
        dien = lop.press_sequentially

        async def dien_ma(o, ma, **kwargs):
            lan_dien.append(ma)
            if len(lan_dien) == 1:
                await o.fill(ma[:2])
                await o.evaluate("e => e.replaceWith(e.cloneNode(true))")
                raise RuntimeError("Ô nhập vừa được dựng lại")
            await dien(o, ma, **kwargs)

        monkeypatch.setattr(lop, "press_sequentially", dien_ma)

    ket_qua = asyncio.run(_chay_onboard_gia(monkeypatch, req, trang, chuan_bi))
    assert ket_qua["state"] == "success"
    assert lan_dien == ["123456", "123456"]
    lay_ma.assert_awaited_once()


def test_codex_openai_cho_dung_thu_khi_da_doc_ma_github(monkeypatch):
    from unittest.mock import MagicMock

    req = _yeu_cau_codex()
    req.github_email = "hop-thu@outlook.com.invalid"
    hop_thu = MagicMock()
    da_gui = []
    so_lan_tim = 0

    def tim(_, dieu_kien):
        nonlocal so_lan_tim
        if dieu_kien == "(UNSEEN)":
            so_lan_tim += 1
            return "OK", [b"1"]
        return "OK", [b"1 2" if so_lan_tim == 1 else b"1 2 3"]

    def doc(so, _):
        mien, ma = {
            b"1": ("thu.invalid", "111111"),
            b"2": ("github.com", "222222"),
            b"3": ("openai.com", "333333"),
        }[so]
        thu = (
            f"From: ma-gia@{mien}\r\n"
            f"To: {req.github_email}\r\n"
            f"Message-ID: <cho-openai-{so.decode()}@example.invalid>\r\n"
            f"\r\nVerification code: {ma}"
        ).encode()
        return "OK", [(b"", thu)]

    hop_thu.search.side_effect = tim
    hop_thu.fetch.side_effect = doc
    monkeypatch.setattr(codex.imaplib, "IMAP4_SSL", lambda *a, **kw: hop_thu)

    def chuan_bi(page):
        lop = type(page.locator("input"))
        dien = lop.press_sequentially

        async def ghi_nhan(o, ma, **kwargs):
            da_gui.append(ma)
            await dien(o, ma, **kwargs)

        monkeypatch.setattr(lop, "press_sequentially", ghi_nhan)

    trang = (
        '<p>Check your email</p><input inputmode="numeric">'
        f'<button type="submit" {_di(VE)}>Continue</button>'
    )
    ket_qua = asyncio.run(_chay_onboard_gia(monkeypatch, req, trang, chuan_bi))
    assert ket_qua["state"] == "success"
    assert da_gui == ["333333"]
    assert so_lan_tim == 2
    hop_thu.store.assert_called_once_with(b"3", "+FLAGS", "\\Seen")


@pytest.mark.parametrize("co_ma_thu", [True, False])
def test_imap_khong_lay_lai_ma_da_dung(monkeypatch, co_ma_thu):
    req = _yeu_cau_codex()
    monkeypatch.setattr(codex, "_thu_da_dung", set())
    da_doc = set()
    thu = {}

    def them(so, ma):
        ma_thu = f"Message-ID: <thu-{so}@example.invalid>\r\n" if co_ma_thu else ""
        thu[so.encode()] = (
            f"From: thong-bao@github.com\r\n"
            f"To: {req.github_email}\r\n"
            f"{ma_thu}\r\nVerification code: {ma}"
        ).encode()

    class HopThu:
        def __init__(self, *args, **kwargs):
            pass

        def login(self, *args):
            pass

        def select(self, *args):
            pass

        def search(self, _, dieu_kien):
            ids = [i for i in thu if dieu_kien == "ALL" or i not in da_doc]
            return "OK", [b" ".join(ids)]

        def fetch(self, so, _):
            return "OK", [(b"", thu[so])]

        def store(self, so, _, co):
            assert co == "\\Seen"
            da_doc.add(so)

        def logout(self):
            pass

    async def cho_thu_moi(_):
        them("2", "654321")

    async def lay():
        return await codex._fetch_imap_code(
            req.gmail_email, req.gmail_app_password, 0, req.github_email, max_wait=2,
        )

    monkeypatch.setattr(codex.imaplib, "IMAP4_SSL", HopThu)
    monkeypatch.setattr(codex.asyncio, "sleep", cho_thu_moi)
    them("1", "123456")
    assert asyncio.run(lay()) == "123456"
    assert da_doc == {b"1"}
    assert asyncio.run(lay()) == "654321"
    assert da_doc == {b"1", b"2"}


def test_imap_qua_han_truoc_khi_giao_ma_thi_lan_sau_van_lay_duoc(monkeypatch):
    import time
    from unittest.mock import MagicMock

    req = _yeu_cau_codex()
    monkeypatch.setattr(codex, "_thu_da_dung", set())
    hop_thu = MagicMock()
    hop_thu.search.return_value = ("OK", [b"1"])
    thu = (
        f"From: ma-gia@openai.com\r\n"
        f"To: {req.github_email}\r\n"
        "Message-ID: <qua-han@example.invalid>\r\n"
        "\r\nVerification code: 123456"
    ).encode()
    hop_thu.fetch.return_value = ("OK", [(b"", thu)])
    cham = [1.0]
    hop_thu.logout.side_effect = lambda: time.sleep(cham.pop() if cham else 0)
    monkeypatch.setattr(codex.imaplib, "IMAP4_SSL", lambda *a, **kw: hop_thu)

    def lay(han):
        return asyncio.run(codex._fetch_imap_code(
            req.gmail_email, req.gmail_app_password, 0, req.github_email, max_wait=han,
        ))

    assert lay(0.5) is None
    assert lay(2) == "123456"


def test_imap_thu_html_chuyen_tiep_giu_dia_chi_trong_mailto(monkeypatch):
    from unittest.mock import MagicMock

    req = _yeu_cau_codex()
    monkeypatch.setattr(codex, "_thu_da_dung", set())
    hop_thu = MagicMock()
    hop_thu.search.return_value = ("OK", [b"1"])
    thu = (
        "From: ma-gia@openai.com\r\n"
        "To: hop-chung@example.invalid\r\n"
        "Content-Type: text/html\r\n"
        f'\r\n<div><b>To:</b> <a href="mailto:{req.github_email}">Nguoi Gia</a></div>'
        "<p>Verification code: 123456</p>"
    ).encode()
    hop_thu.fetch.return_value = ("OK", [(b"", thu)])
    monkeypatch.setattr(codex.imaplib, "IMAP4_SSL", lambda *a, **kw: hop_thu)
    ma = asyncio.run(codex._fetch_imap_code(
        req.gmail_email, req.gmail_app_password, 0, req.github_email, max_wait=2,
    ))
    assert ma == "123456"


def test_thu_html_chuyen_tiep_xuong_dong_canh_the_van_giu_nguoi_gui():
    mien = "outlook.com"
    dich = f"hop-thu-gia@{mien}"
    for xuong in ("\n", "\r\n", "\r\n  "):
        than = (f"<b>From:</b> ma-gia@openai.com<br>{xuong}<b>Sent:</b> Thursday{xuong}<br>"
                f"<b>To:</b> {dich}<br>{xuong}<b>Subject:</b> Verification<br>")
        assert codex._thong_tin_chuyen_tiep(than) == ("ma-gia@openai.com", dich)
    # Hai `<br>` liền là dòng trống thật, hai khối khác nhau.
    than = f"From: ma-gia@openai.com<br>\n<br>\nTo: {dich}<br>"
    assert codex._thong_tin_chuyen_tiep(than) == ("", dich)


@pytest.mark.parametrize("thut", ["  ", "\t"])
def test_imap_thu_html_chuyen_tiep_thut_dau_dong_truoc_the_ngat(monkeypatch, thut):
    from unittest.mock import MagicMock

    req = _yeu_cau_codex()
    mien = "outlook.com"
    dich = f"hop-thu-gia@{mien}"
    monkeypatch.setattr(codex, "_thu_da_dung", set())
    hop_thu = MagicMock()
    hop_thu.search.return_value = ("OK", [b"1 2"])

    def doc(so, _):
        ngan, ma = {
            b"1": ("<br>", "111111"),
            b"2": ("<br><br>", "222222"),
        }[so]
        thu = (
            f"From: {dich}\r\nTo: {req.gmail_email}\r\n"
            "Content-Type: text/html\r\n\r\n"
            "<b>From:</b> ma-gia@openai.com<br>\r\n"
            f"<b>Sent:</b> Thursday\r\n{thut}{ngan}"
            f"<b>To:</b> {dich}<br>\r\n"
            f"<p>Verification code: {ma}</p>"
        ).encode()
        return "OK", [(b"", thu)]

    hop_thu.fetch.side_effect = doc
    monkeypatch.setattr(codex.imaplib, "IMAP4_SSL", lambda *a, **kw: hop_thu)
    ma = asyncio.run(codex._fetch_imap_code(
        req.gmail_email, req.gmail_app_password, 0, dich, max_wait=2, nha_cung_cap="openai",
    ))
    assert ma == "111111"
    hop_thu.store.assert_called_once_with(b"1", "+FLAGS", "\\Seen")


def test_imap_nhan_ma_openai_do_outlook_gui_lai(monkeypatch):
    from unittest.mock import MagicMock

    req = _yeu_cau_codex()
    mien = "outlook.com"
    dich = f"hop-thu-gia@{mien}"
    chung = "hop-chung@example.invalid"
    monkeypatch.setattr(codex, "_thu_da_dung", set())
    hop_thu = MagicMock()
    hop_thu.search.return_value = ("OK", [b"1 2 3 4 5"])

    def doc(so, _):
        gui, gui_goc, nhan_goc, ma = {
            b"1": (dich, "ma-gia@openai.com", dich, "111111"),
            b"2": (dich, "ma-gia@github.com", dich, "222222"),
            b"3": (dich, "openai.com <ma-gia@thu.invalid>", dich, "333333"),
            b"4": (f"hop-thu-khac@{mien}.invalid", "ma-gia@openai.com", dich, "444444"),
            b"5": (dich, "ma-gia@openai.com", "khac@example.invalid", "555555"),
        }[so]
        thu = (
            f"From: {gui}\r\nTo: {chung}\r\n\r\n"
            "----- Forwarded message -----\r\n"
            f"From: {gui_goc}\r\n"
            "Sent: Thursday\r\n"
            f"To: {nhan_goc}\r\n"
            f"Subject: Verification\r\n\r\nVerification code: {ma}"
        ).encode()
        return "OK", [(b"", thu)]

    hop_thu.fetch.side_effect = doc
    monkeypatch.setattr(codex.imaplib, "IMAP4_SSL", lambda *a, **kw: hop_thu)
    ma = asyncio.run(codex._fetch_imap_code(
        chung, req.gmail_app_password, 0, dich, max_wait=2, nha_cung_cap="openai",
    ))
    assert ma == "111111"
    hop_thu.store.assert_called_once_with(b"1", "+FLAGS", "\\Seen")


def test_imap_nhan_ma_openai_gui_den_bi_danh_outlook(monkeypatch):
    from unittest.mock import MagicMock

    req = _yeu_cau_codex()
    mien = "outlook.com"
    dich = f"bi-danh-gia@{mien}"
    chinh = f"hop-thu-gia@{mien}"
    monkeypatch.setattr(codex, "_thu_da_dung", set())
    hop_thu = MagicMock()
    hop_thu.search.return_value = ("OK", [b"1 2 3 4"])

    def doc(so, _):
        ngan, nhan, ma = {
            b"1": ("Sent: Thursday\r\n", dich.upper(), "111111"),
            b"2": ("", f"khac-{dich}", "222222"),
            b"3": ("\r\n", dich, "333333"),
            b"4": ("Subject: Verification\r\n", dich, "444444"),
        }[so]
        thu = (
            f"From: {chinh}\r\nTo: {req.gmail_email}\r\n\r\n"
            "----- Forwarded message -----\r\n"
            "From: ma-gia@openai.com\r\n"
            f"{ngan}To: {nhan}\r\n"
            f"\r\nVerification code: {ma}"
        ).encode()
        return "OK", [(b"", thu)]

    hop_thu.fetch.side_effect = doc
    monkeypatch.setattr(codex.imaplib, "IMAP4_SSL", lambda *a, **kw: hop_thu)
    ma = asyncio.run(codex._fetch_imap_code(
        req.gmail_email, req.gmail_app_password, 0, dich, max_wait=2, nha_cung_cap="openai",
    ))
    assert ma == "111111"
    hop_thu.store.assert_called_once_with(b"1", "+FLAGS", "\\Seen")


def test_imap_nhan_ma_openai_do_outlook_chuyen_tiep_tieng_phap(monkeypatch):
    from unittest.mock import MagicMock

    req = _yeu_cau_codex()
    mien = "outlook.com"
    dich = f"hop-thu-gia@{mien}"
    chung = req.gmail_email
    monkeypatch.setattr(codex, "_thu_da_dung", set())
    hop_thu = MagicMock()
    hop_thu.search.return_value = ("OK", [b"1 2 3"])

    def doc(so, _):
        gui, nhan, ma = {
            b"1": ("openai.com", dich, "111111"),
            b"2": ("openai.com.invalid", dich, "222222"),
            b"3": ("openai.com", f"khac-{dich}", "333333"),
        }[so]
        thu = (
            f"From: {dich}\r\nTo: {chung}\r\n\r\n"
            f"De : ma-gia@{gui}\r\n"
            "Envoyé : jeudi\r\n"
            f"À : {nhan}\r\n"
            f"Objet : Vérification\r\n\r\nVerification code: {ma}"
        ).encode()
        return "OK", [(b"", thu)]

    hop_thu.fetch.side_effect = doc
    monkeypatch.setattr(codex.imaplib, "IMAP4_SSL", lambda *a, **kw: hop_thu)
    ma = asyncio.run(codex._fetch_imap_code(
        chung, req.gmail_app_password, 0, dich, max_wait=2, nha_cung_cap="openai",
    ))
    assert ma == "111111"
    hop_thu.store.assert_called_once_with(b"1", "+FLAGS", "\\Seen")


def test_imap_thu_da_doc_truoc_moc_30_giay_khi_khong_con_thu_chua_doc(monkeypatch):
    from unittest.mock import MagicMock

    req = _yeu_cau_codex()
    monkeypatch.setattr(codex, "_thu_da_dung", set())
    hop_thu = MagicMock()
    hop_thu.search.side_effect = [("OK", [b""]), ("OK", [b"1"])]
    thu = (
        f"From: thong-bao@github.com\r\n"
        f"To: {req.github_email}\r\n"
        "Date: Thu, 01 Jan 1970 00:01:30 +0000\r\n"
        "\r\nVerification code: 123456"
    ).encode()
    hop_thu.fetch.return_value = ("OK", [(b"", thu)])
    monkeypatch.setattr(codex.imaplib, "IMAP4_SSL", lambda *a, **kw: hop_thu)

    async def khong_cho(_):
        pytest.fail("Đã có thư hợp lệ, không cần chờ thư mới")

    monkeypatch.setattr(codex.asyncio, "sleep", khong_cho)
    ma = asyncio.run(codex._fetch_imap_code(
        req.gmail_email, req.gmail_app_password, 120, req.github_email, max_wait=2,
    ))
    assert ma == "123456"


def test_imap_thu_da_doc_van_duoc_lech_60_giay_khi_con_thu_khac(monkeypatch):
    from unittest.mock import MagicMock

    req = _yeu_cau_codex()
    hop_thu = MagicMock()
    hop_thu.search.side_effect = [("OK", [b"2"]), ("OK", [b"1 2"])]

    def doc(so, _):
        mien = "openai.com" if so == b"1" else "thu.invalid"
        thu = (
            f"From: ma-gia@{mien}\r\n"
            f"To: {req.github_email}\r\n"
            f"Message-ID: <lech-gio-{so.decode()}@example.invalid>\r\n"
            "Date: Thu, 01 Jan 1970 00:01:30 +0000\r\n"
            "\r\nVerification code: 456789"
        ).encode()
        return "OK", [(b"", thu)]

    hop_thu.fetch.side_effect = doc
    monkeypatch.setattr(codex.imaplib, "IMAP4_SSL", lambda *a, **kw: hop_thu)
    ma = asyncio.run(codex._fetch_imap_code(
        req.gmail_email, req.gmail_app_password, 120, req.github_email,
        max_wait=2, nha_cung_cap="openai",
    ))
    assert ma == "456789"
    hop_thu.store.assert_called_once_with(b"1", "+FLAGS", "\\Seen")


def test_imap_khong_lay_ma_github_cua_nguoi_khac_gui_ve_hop_chung(monkeypatch):
    from unittest.mock import MagicMock

    req = _yeu_cau_codex()
    chung = "hop-chung@example.invalid"
    khac = "tai-khoan-khac@example.invalid"
    monkeypatch.setattr(codex, "_thu_da_dung", set())
    hop_thu = MagicMock()
    hop_thu.search.side_effect = [("OK", [b"4"]), ("OK", [b"1 2 3 4"])]

    def doc(so, _):
        mien, nhan, chuyen_tiep, ma = {
            b"1": ("github.com", chung, "", "111111"),
            b"2": ("github.com", khac, "", "222222"),
            b"3": ("github.com", chung, f"To: {khac}\r\n", "333333"),
            b"4": ("thu.invalid", chung, "", "444444"),
        }[so]
        thu = (
            f"From: ma-gia@{mien}\r\n"
            f"To: {nhan}\r\n"
            f"Delivered-To: {chung}\r\n"
            f"X-Forwarded-To: {chung}\r\n\r\n"
            f"{chuyen_tiep}Verification code: {ma}"
        ).encode()
        return "OK", [(b"", thu)]

    hop_thu.fetch.side_effect = doc
    monkeypatch.setattr(codex.imaplib, "IMAP4_SSL", lambda *a, **kw: hop_thu)
    ma = asyncio.run(codex._fetch_imap_code(
        chung, req.gmail_app_password, 0, chung, max_wait=2, nha_cung_cap="github",
    ))
    assert ma == "111111"
    hop_thu.store.assert_called_once_with(b"1", "+FLAGS", "\\Seen")


def test_imap_han_ket_noi_doc_va_ngu_khong_vuot_ngan_sach(monkeypatch):
    from unittest.mock import MagicMock

    req = _yeu_cau_codex()
    hop_thu = MagicMock()
    hop_thu.search.return_value = ("OK", [b""])
    mo = MagicMock(return_value=hop_thu)
    monkeypatch.setattr(codex.imaplib, "IMAP4_SSL", mo)
    cho = []

    async def ngu(giay):
        cho.append(giay)
        raise asyncio.CancelledError

    monkeypatch.setattr(codex.asyncio, "sleep", ngu)
    with pytest.raises(asyncio.CancelledError):
        asyncio.run(codex._fetch_imap_code(
            req.gmail_email, req.gmail_app_password, 0, req.github_email, max_wait=2,
        ))
    han_mo = mo.call_args.kwargs["timeout"]
    assert 0 < han_mo <= 2
    cac_han = [lan.args[0] for lan in hop_thu.sock.settimeout.call_args_list]
    assert len(cac_han) >= 5
    assert all(0 < han <= han_mo for han in cac_han)
    assert cac_han == sorted(cac_han, reverse=True)
    assert len(cho) == 1 and 0 < cho[0] <= cac_han[-1]
    hop_thu.logout.assert_called_once()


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
