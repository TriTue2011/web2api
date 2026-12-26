"""Đăng nhập ChatGPT bằng email: đợi OpenAI xác minh xong mới rời trang, hỏng thì dừng ngay. Trình duyệt thật, trang OpenAI giả."""
from __future__ import annotations

import asyncio
import base64
import json
import os
import time
from unittest.mock import Mock
from urllib.parse import urlparse

import pytest

import _gia_goi  # noqa: F401

pw = pytest.importorskip("playwright.async_api")
pyotp = pytest.importorskip("pyotp")
CHROMIUM = "/usr/bin/chromium"
if isinstance(pw, Mock) or isinstance(pyotp, Mock) or not os.path.exists(CHROMIUM):
    pytest.skip("cần playwright thật và Chromium ở /usr/bin/chromium (có trong ảnh máy đăng nhập)", allow_module_level=True)

from src import openai_native_login as oai  # noqa: E402

KHOA_GIA = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ"


def _doan(d: dict) -> str:
    return base64.urlsafe_b64encode(json.dumps(d).encode()).rstrip(b"=").decode()


# Đúng khuôn mã phiên của chatgpt.com, nội dung giả.
MA_PHIEN = ".".join([_doan({"alg": "RS256", "typ": "JWT"}), _doan({"aud": ["https://api.openai.com/v1"], "iss": "https://auth.openai.com", "exp": 4102444800,
                     "sub": "gia", "https://api.openai.com/auth": {"chatgpt_plan_type": "free"}}), "chu-ky-gia" * 4])


def _o(ten: str, kieu: str, js: str) -> str:
    return f"<form onsubmit='event.preventDefault();{js}'><input name={ten} type={kieu}><button type=submit>Tiếp tục</button></form>"


# Gửi mã xong ô mã biến mất, trang vẫn ở /mfa-challenge khoảng 25 giây rồi OpenAI mới cấp phiên và chuyển về chatgpt.com.
MFA = _o("code", "text", "this.remove();setTimeout(() => location = `/xong`, 25000)")


# Đo 27/12/2026: tài khoản bị khoá thì vẫn ở /mfa-challenge, ô mã nhường chỗ cho trang lỗi; error_code chỉ nằm trong ô chữ chỉ đọc.
BI_KHOA = _o("code", "text", "document.body.innerHTML=document.getElementById(`loi`).innerHTML") + """<template id=loi><h1>Lỗi xác thực</h1>
<p>Bạn không có tài khoản vì tài khoản đó đã bị xóa hoặc vô hiệu hóa.</p><button>Thử lại</button><span style='visibility:hidden'>error_code: account_deactivated</span>
<textarea readonly rows=1>request_id: gia\nerror_code: account_deactivated</textarea></template>"""


SANG_CHON_CHO = _o("code", "text", "location=`/workspace`")
CHON_CHO = "<main><h1>Chọn một không gian làm việc</h1>" + "".join(
    f"<button onclick='location=`{den}`'>{ten}</button>" for ten, den in (("Nhóm giả", "/sai"), ("Tài khoản cá nhân", "/xong"))) + "</main>"
SANG_MA_EMAIL = _o("code", "text", "location=`/email-verification`")


async def _nhap_ma_email(phien, ma: str) -> None:
    """Máy chủ đọc hộp thư rồi đưa mã vào khi lượt báo chờ mã email."""
    while phien.state != "need_code":
        await asyncio.sleep(0.2)
    assert phien.ma_qua_email
    phien.pending_code = ma


async def _chay(mat_khau_dung: bool, giu_phien: bool = True, mfa: str = MFA, ma_email: str = ""):
    da_cap, da_qua = [], []

    async def tra(route):
        u = urlparse(route.request.url)
        html = {"content_type": "text/html; charset=utf-8"}
        if route.request.is_navigation_request():
            da_qua.append(u.hostname + u.path)
        if u.hostname == "auth.openai.com":
            if u.path == "/xong":
                da_cap.append(giu_phien)
                return await route.fulfill(status=200, body="<script>location='https://chatgpt.com/'</script>", **html)
            return await route.fulfill(status=200, **html, body={
                "/authorize": "<script>location='/log-in'</script>",
                "/log-in": _o("email", "email", "location=`/log-in/password`"),
                "/log-in/password": _o("password", "password", "location=`/mfa-challenge/1`" if mat_khau_dung else "this.password.ariaInvalid=`true`;this.password.setAttribute(`aria-invalid`,`true`)"),
                "/mfa-challenge/1": mfa,
                "/workspace": CHON_CHO,
                "/email-verification": _o("code", "text", f"if(this.code.value==`{ma_email}`)location=`/xong`"),
            }.get(u.path, "lạ"))
        tra_json = {"/api/auth/providers": {"openai": {}}, "/api/auth/csrf": {"csrfToken": "c"},
                    "/api/auth/signin/openai": {"url": "https://auth.openai.com/authorize"},
                    "/api/auth/session": {"accessToken": MA_PHIEN, "user": {"email": "chu@example.com"}} if any(da_cap) else {},
                    "/backend-api/me": {}}.get(u.path)
        if tra_json is not None:
            return await route.fulfill(status=200, content_type="application/json", body=json.dumps(tra_json))
        return await route.fulfill(status=200, body="<p>ChatGPT</p>", **html)

    phien = oai.OpenAILoginSession(profile="p", email="chu@example.com", totp_secret=KHOA_GIA)
    async with pw.async_playwright() as p:
        b = await p.chromium.launch(executable_path=CHROMIUM, args=["--no-sandbox"])
        try:
            ctx = await b.new_context()
            await ctx.route("**/*", tra)

            class Pool:
                async def get(self, **_):
                    return ctx
            cu, oai.pool = oai.pool, Pool()
            try:
                bat_dau = time.time()
                nhap = asyncio.create_task(_nhap_ma_email(phien, ma_email)) if ma_email else None
                await asyncio.wait_for(oai._run_inner(phien, "mat-khau-gia"), 150)
                if nhap:
                    await nhap
            except RuntimeError as exc:
                return phien, str(exc), time.time() - bat_dau, da_qua
            finally:
                oai.pool = cu
            return phien, "", time.time() - bat_dau, da_qua
        finally:
            await b.close()


def test_doi_openai_xac_minh_xong_moi_roi_trang():
    phien, loi, _, da_qua = asyncio.run(_chay(True))
    assert (phien.state, loi) == ("success", "")
    assert da_qua.count("auth.openai.com/log-in") == 1, "rời trang giữa chừng thì OpenAI đòi đăng nhập lại từ đầu"


def test_mat_khau_sai_thi_dung_ngay():
    phien, loi, mat, da_qua = asyncio.run(_chay(False))
    assert "mật khẩu không đúng" in loi and phien.state != "success" and phien.error_code == "sai_mat_khau"
    assert mat < 60 and "auth.openai.com/mfa-challenge/1" not in da_qua


def test_openai_khong_giu_phien_thi_khong_quay_vong():
    _, loi, _, da_qua = asyncio.run(_chay(True, giu_phien=False))
    assert "không giữ phiên" in loi
    assert da_qua.count("auth.openai.com/log-in") == 2


def test_tai_khoan_bi_khoa_hien_sau_ma_2fa_thi_bao_dung_ly_do_ngay():
    phien, loi, mat, _ = asyncio.run(_chay(True, mfa=BI_KHOA))
    assert (phien.state, phien.error_code, loi) == ("need_human", "account_deactivated", "")
    assert mat < 60, "phải nhận ra ngay, không chờ hết hạn mã"


def test_openai_hoi_ma_2fa_roi_hoi_them_ma_email():
    phien, loi, _, da_qua = asyncio.run(_chay(True, mfa=SANG_MA_EMAIL, ma_email="135790"))
    assert (phien.state, loi) == ("success", "")
    assert da_qua.count("auth.openai.com/log-in") == 1


def test_openai_hoi_khong_gian_lam_viec_thi_vao_tai_khoan_ca_nhan():
    phien, loi, mat, da_qua = asyncio.run(_chay(True, mfa=SANG_CHON_CHO))
    assert (phien.state, loi) == ("success", "")
    assert "auth.openai.com/sai" not in da_qua and mat < 90
