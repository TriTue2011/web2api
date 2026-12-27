"""Gửi đúng ô vừa điền, chạy trong trình duyệt THẬT với form dựng theo auth.openai.com (đọc 23/12/2026)."""
from __future__ import annotations

import asyncio
import time
import os
import sys

import pytest

if os.path.isdir("/app/src"):
    sys.path.insert(0, "/app")
else:
    pytest.skip("cần trình duyệt trong ảnh may-dang-nhap", allow_module_level=True)

from patchright.async_api import async_playwright  # noqa: E402

from src import openai_native_login as oai  # noqa: E402
from src.nut_gui import bam_nut_gui  # noqa: E402

KHAC = "".join(f'<button type=submit name=intent value={x}>Tiếp tục với {x}</button>' for x in ("google", "apple", "microsoft"))
O = '<input type=email name=email><button type=submit name=intent value=email>Tiếp tục</button>'
# Test đọc trang từ một vùng JS riêng nên trang phải ghi kết quả vào DOM.
GHI = """<script>const gui=[];const ghi=x=>{gui.push(x);document.documentElement.dataset.gui=JSON.stringify(gui)};
document.addEventListener('submit',e=>{e.preventDefault();ghi(e.submitter&&e.submitter.value)})</script>"""
DOC = "() => JSON.parse(document.documentElement.dataset.gui || '[]')"


async def _voi_trang(html, viec):
    async with async_playwright() as p:
        b = await p.chromium.launch(executable_path="/usr/bin/chromium", args=["--no-sandbox"])
        try:
            page = await b.new_page()
            await page.set_content(html)
            return await viec(page)
        finally:
            await b.close()


@pytest.mark.parametrize("html,mong", [
    (f"<form>{KHAC}{O}</form>", ["email"]),  # nút Google cùng form, đứng trước
    (f"<form>{KHAC}</form><form>{O}</form>", ["email"]),
    (f"<form>{O}{KHAC}</form>", ["email"]),
    # Form của ô không có nút: nhấn Enter, không bấm nút của form kế.
    (f"<form id=a><input type=email name=email></form><form>{KHAC}</form>", [None]),
])
def test_chi_bam_nut_cua_chinh_o(html, mong):
    async def viec(page):
        o = page.locator("input[name=email]").first
        await o.fill("chu@example.com")
        await bam_nut_gui(page, o)
        return await page.evaluate(DOC)
    assert asyncio.run(_voi_trang(GHI + html, viec)) == mong


BUOC = """<form id=f></form><script>const gui=[];const f=document.getElementById('f');
const nut='<button type=submit name=intent value=email>Tiếp</button>';
f.innerHTML=`%s`; f.onsubmit=e=>{e.preventDefault();const i=f.querySelector('input');gui.push([e.submitter.value,i.name,i.value]);document.documentElement.dataset.gui=JSON.stringify(gui);
 f.innerHTML=i.name=='email'?`%s`+nut:'xong'}</script>"""


@pytest.mark.parametrize("sau,nhom", [
    ("<input type=password name=password>", "mat_khau"),
    ("<input name=code autocomplete=one-time-code>", "ma"),
    ("<p>Google</p>", None),
])
def test_openai_nhan_ra_buoc_sau_email(sau, nhom):
    async def viec(page):
        assert await oai._dien(page, oai._O_EMAIL, "chu@example.com")
        b = await oai._cho_mot_trong(page, oai._O_MAT_KHAU, oai._O_MA, cho_giay=3.0)
        return b, await page.evaluate(DOC)
    b, gui = asyncio.run(_voi_trang(BUOC % (KHAC + O, sau), viec))
    assert gui == [["email", "email", "chu@example.com"]]
    assert b is {"mat_khau": oai._O_MAT_KHAU, "ma": oai._O_MA, None: None}[nhom]


@pytest.mark.parametrize("o", [
    "<input type=password name=ten-moi autocomplete=current-password>",
    "<input name=password style='display:none'><input type=password name=ten-moi>",  # ô ẩn đứng trước mang đúng tên cũ
])
def test_trang_doi_ten_o_thi_dien_ngay_khong_cho_tung_dau_hieu(o):
    async def viec(page):
        dau = time.monotonic()
        assert await oai._dien(page, oai._O_MAT_KHAU, "mat-khau-gia")
        return time.monotonic() - dau, await page.locator("input:visible").input_value()
    giay, chu = asyncio.run(_voi_trang(f"<form onsubmit='return false'>{o}<button type=submit>Tiếp</button></form>", viec))
    assert chu == "mat-khau-gia" and giay < 5, giay


@pytest.mark.parametrize("loi,mong", [
    ("<button type=button>Gửi lại email</button><a id=mk href='/log-in/password'>Tiếp tục với mật khẩu</a>", True),
    ("<button type=button>Gửi lại email</button>", False),
])
def test_trang_cho_ma_email_chuyen_sang_mat_khau(loi, mong):
    async def viec(page):
        bam = await oai._chon_mat_khau(page)
        return bam, await page.locator("input[type=password]").count()
    html = f"""<form><input name=code autocomplete=one-time-code><button type=submit>Tiếp tục</button></form>{loi}
<script>const m=document.getElementById('mk');if(m)m.onclick=e=>{{e.preventDefault();document.body.innerHTML='<input type=password>'}}</script>"""
    assert asyncio.run(_voi_trang(html, viec)) == (mong, int(mong))


def test_o_ma_email_khong_nhan_ma_totp(monkeypatch):
    """Ô chờ mã trong hộp thư: không điền mã sinh từ khoá TOTP, dừng chờ người nhập."""
    goi = []

    async def cho(session, page, loi_nhan):
        goi.append(loi_nhan)
    monkeypatch.setattr(oai, "_cho_ma_nhap_tay", cho)
    phien = oai.OpenAILoginSession(profile="p", email="chu@example.com", state="running", message="", totp_secret="JBSWY3DPEHPK3PXP")
    trang = type("T", (), {"url": "https://auth.openai.com/email-verification?auth_page=x"})()
    asyncio.run(oai._qua_buoc_2fa(phien, trang))
    assert goi == [oai._LOI_NHAN_MA_EMAIL]


@pytest.mark.parametrize("sau_khi_dien, so_lan, loi", [
    ("dung_yen", 1, "vẫn đòi mã"),      # trang không báo sai: không đốt thêm lượt, nói rõ đang ở trang nào
    ("bao_sai", 3, "từ chối mã 2FA 3 lần"),
    ("sang_trang_khac", 1, None),
])
def test_chi_thu_ma_ke_khi_trang_that_su_bao_sai(monkeypatch, sau_khi_dien, so_lan, loi):
    trang = type("T", (), {"url": "https://auth.openai.com/mfa-challenge"})()
    da_dien = []

    async def dien(page, *a, **k):
        da_dien.append(1)
        if sau_khi_dien == "sang_trang_khac":
            page.url = "https://auth.openai.com/phone-verification"
        return True

    def tra(gia_tri):
        async def ham(*a, **k):
            return gia_tri
        return ham

    monkeypatch.setattr(oai, "_dien", dien)
    monkeypatch.setattr(oai, "_co_o_ma", tra(True))
    monkeypatch.setattr(oai, "_bao_sai", tra(sau_khi_dien == "bao_sai"))
    monkeypatch.setattr(oai, "_tieu_de", tra("Kiểm tra điện thoại"))
    monkeypatch.setattr(oai, "_ma_moi", tra("000000"))
    monkeypatch.setattr(oai.asyncio, "sleep", tra(None))
    phien = oai.OpenAILoginSession(profile="p", email="chu@example.com", state="running", message="", totp_secret="JBSWY3DPEHPK3PXP")
    if loi:
        with pytest.raises(RuntimeError, match=loi):
            asyncio.run(oai._qua_buoc_2fa(phien, trang))
    else:
        asyncio.run(oai._qua_buoc_2fa(phien, trang))
    assert len(da_dien) == so_lan
