"""Luồng đăng nhập muse.ai chạy trong trình duyệt THẬT, trang và API của muse.ai là giả, không ra Internet.

Trang giả dựng theo cấu trúc form thật (đọc 23/12/2026): ô ``username webauthn`` → ``current-password`` hoặc
``one-time-code``, nút «dùng mật khẩu» nằm ngay sau form, nút phụ «gửi lại mã» nằm trong tiêu đề trước form.
"""
from __future__ import annotations

import asyncio
import json
import os
import sys

import pytest

if os.path.isdir("/app/src"):
    sys.path.insert(0, "/app")
else:
    pytest.skip("cần trình duyệt trong ảnh may-dang-nhap", allow_module_level=True)

import pyotp  # noqa: E402
from patchright.async_api import async_playwright  # noqa: E402

from src import muse_web_login as mw  # noqa: E402

HAT = "JBSWY3DPEHPK3PXP"
TRANG = """<!doctype html><title>muse</title><section data-testid="native-auth-access-pane"><div id=v></div></section><script>
let d={}; const v=document.getElementById('v');
async function g(duong,than){const r=await fetch('/api/auth/native/'+duong,{method:'POST',body:JSON.stringify(than)});
 d=await r.json(); if(!r.ok) return; if(d.redirect_to){location.href='/';return} ve()}
function ve(){const s=d.registration_state;
 if(!s) form('username webauthn',x=>g('send-otp',{contact_point:x}));
 else if(s=='password_required') form('current-password',x=>g('confirm-password',{password:x}));
 else if(s=='otp_sent') form('one-time-code',x=>g('confirm-otp',{otp_code:x}),true);
 else if(s=='two_factor_required'&&!d.chon&&d.two_factor_methods.length>1){v.innerHTML='<form>'+d.two_factor_methods.map(m=>
   '<label><input type=radio name=c value='+m.method_type+'>'+m.label+'</label>').join('')+'<button type=submit>Tiếp</button></form>';
   v.firstChild.onsubmit=e=>{e.preventDefault();if(new FormData(e.target).get('c')=='TOTP'){d.chon=1;ve()}}}
 else if(s=='two_factor_required') form('one-time-code',x=>g('two-factor',{code:x}));
 else v.textContent='tạo tài khoản'}
function form(ac,gui,doi){v.innerHTML='<h2>x <button type=button>Gửi lại mã</button></h2><form novalidate><input autocomplete="'+ac+
 '"><button type=submit>Tiếp</button></form>'+(doi&&d.password_login_available!==false?'<div><button type=button id=mk>Đổi cách</button></div>':'');
 v.querySelector('form').onsubmit=e=>{e.preventDefault();gui(v.querySelector('input').value)};
 const n=document.getElementById('mk'); if(n) n.onclick=()=>{d={registration_state:'password_required'};ve()}}
// Trang thật vẽ sẵn ô nhập, khoảng 1 giây sau mới dựng lại nó thành ô dùng được rồi gọi «restart» (đo 23/12/2026).
form('username webauthn',()=>{}); setTimeout(()=>{ve();fetch('/api/auth/native/restart',{method:'POST',body:'{}'})},1200)</script>"""


async def _mot_luot(tra_loi, password="mk-gia", totp="", nhap_ma=None, go_tren_trang=None):
    """``tra_loi``: đường → (mã HTTP, thân). Trả (vào được không, phiên, các lời gọi trang đã gửi)."""
    goi, vao = [], {"ok": False}

    async def may(route):
        duong = route.request.url.removeprefix("https://muse.ai").split("?")[0]
        if duong == "/api/session":
            return await route.fulfill(status=200 if vao["ok"] else 401, json={})
        if duong.startswith("/api/auth/native/"):
            ten = duong.rsplit("/", 1)[1]
            if ten == "restart":
                return await route.fulfill(status=201, json={})
            goi.append((ten, json.loads(route.request.post_data)))
            ma, than = tra_loi[ten]
            vao["ok"] = vao["ok"] or "redirect_to" in than
            return await route.fulfill(status=ma, json=than)
        return await route.fulfill(content_type="text/html; charset=utf-8", body=TRANG)

    async with async_playwright() as p:
        b = await p.chromium.launch(executable_path=os.environ.get("CHROME_THU") or "/usr/bin/chromium", args=["--no-sandbox"])
        try:
            page = await b.new_page()
            await page.route("**/*", may)
            s = mw.MuseWebLoginSession(profile="muse-gia", email="chu@example.com", totp_secret=totp, state="running")
            mw._sessions["muse-gia"] = s
            viec = asyncio.create_task(mw._dang_nhap(s, page, password))
            if nhap_ma:
                while s.state != "need_code" and not viec.done():
                    await asyncio.sleep(0.1)
                assert mw.submit_2fa_code("muse-gia", nhap_ma)
            if go_tren_trang:  # người gõ thẳng vào trang qua màn hình theo dõi, không dùng ô mã của giao diện
                while s.state != "need_code" and not viec.done():
                    await asyncio.sleep(0.1)
                await page.fill("input", go_tren_trang)
                await page.click("button[type=submit]")
            return await viec, s, goi
        finally:
            await b.close()


def chay(*a, **k):
    return asyncio.run(_mot_luot(*a, **k))


XONG = (200, {"redirect_to": "/"})
CACH = [{"method_type": "SMS", "label": "Tin nhắn"}, {"method_type": "TOTP", "label": "Ứng dụng tạo mã"}]


def test_mat_khau_roi_ma_2_buoc_tu_dong():
    vao, s, goi = chay({"send-otp": (200, {"registration_state": "otp_sent", "password_login_available": True}),
                        "confirm-password": (200, {"registration_state": "two_factor_required", "two_factor_methods": CACH}),
                        "two-factor": XONG}, totp=HAT)
    assert vao and [t for t, _ in goi] == ["send-otp", "confirm-password", "two-factor"]
    assert goi[0][1] == {"contact_point": "chu@example.com"} and goi[1][1] == {"password": "mk-gia"}
    assert pyotp.TOTP(HAT).verify(goi[2][1]["code"], valid_window=1)


def test_khong_co_mat_khau_thi_cho_nguoi_nhap_ma():
    vao, s, goi = chay({"send-otp": (200, {"registration_state": "otp_sent", "password_login_available": False}),
                        "confirm-otp": XONG}, nhap_ma="123456")
    assert vao and goi[-1] == ("confirm-otp", {"otp_code": "123456"})


def test_nguoi_go_ma_thang_tren_trang_thi_tu_di_tiep():
    vao, s, goi = chay({"send-otp": (200, {"registration_state": "otp_sent", "password_login_available": False}),
                        "confirm-otp": XONG}, go_tren_trang="123456")
    assert vao and [t for t, _ in goi] == ["send-otp", "confirm-otp"], "không chờ mã ở giao diện nữa"


@pytest.mark.parametrize("tra,state", [
    ((400, {"type": "passwordIncorrect"}), "failed"),
    ((403, {"type": "checkpointRequired", "checkpoint_url": "https://muse.ai/x"}), "need_manual"),
    ((200, {"registration_state": "name_completion", "requires_name": True}), "need_manual"),
])
def test_dung_lai_khi_sai_hoac_can_nguoi(tra, state):
    vao, s, goi = chay({"send-otp": (200, {"registration_state": "password_required"}), "confirm-password": tra})
    assert not vao and s.state == state
    assert [t for t, _ in goi] == ["send-otp", "confirm-password"], "không tự thử lại, không tự tạo tài khoản"
    assert "mk-gia" not in json.dumps(s.to_dict())


if __name__ == "__main__":
    sys.exit(pytest.main([__file__, "-q", "-p", "no:cacheprovider"]))
