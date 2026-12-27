"""ChatGPT: tài khoản có gói nhóm thì lấy phiên của không gian nhóm. Trình duyệt THẬT, trang chatgpt.com dựng giả."""
from __future__ import annotations

import asyncio
import base64
import json
import os
import sys
from urllib.parse import parse_qs, urlsplit

import pytest

if os.path.isdir("/app/src"):
    sys.path.insert(0, "/app")
else:
    pytest.skip("cần trình duyệt trong ảnh may-dang-nhap", allow_module_level=True)

from patchright.async_api import async_playwright  # noqa: E402

from src import chatgpt_login as cg  # noqa: E402


def _phien(khong_gian: str) -> str:
    ma = [base64.urlsafe_b64encode(json.dumps(x).encode()).decode().rstrip("=") for x in (
        {"alg": "gia"}, {"https://api.openai.com/auth": {"chatgpt_account_id": khong_gian}})]
    return ".".join([*ma, "gia"])


CA_NHAN = {"account": {"account_id": "rieng-1", "structure": "personal"}}
NHOM = {"account": {"account_id": "nhom-1", "structure": "workspace"}}
NHOM_HAI = {"account": {"account_id": "nhom-2", "structure": "workspace"}}
NHOM_KHOA = {"account": {"account_id": "nhom-1", "structure": "workspace", "is_deactivated": True}}


@pytest.mark.parametrize(("dang", "tai_khoan", "doi_duoc", "mong", "so_lan_doi"), [
    ("rieng-1", [CA_NHAN, NHOM], True, "nhom-1", 1),
    ("nhom-1", [CA_NHAN, NHOM], True, "nhom-1", 0),
    # Người dùng đang ở nhóm thứ hai thì không bị kéo sang nhóm đầu danh sách.
    ("nhom-2", [CA_NHAN, NHOM, NHOM_HAI], True, "nhom-2", 0),
    ("rieng-1", [CA_NHAN], True, "rieng-1", 0),
    ("rieng-1", [CA_NHAN, NHOM_KHOA], True, "rieng-1", 0),
    # Trang không cho đổi, hoặc không đọc được danh sách: giữ phiên đang có, không làm hỏng lượt đăng nhập.
    ("rieng-1", [CA_NHAN, NHOM], False, "rieng-1", 1),
    ("rieng-1", None, True, "rieng-1", 0),
])
def test_lay_phien_cua_khong_gian_nhom(dang, tai_khoan, doi_duoc, mong, so_lan_doi):
    lan_doi = []

    async def tra(route) -> None:
        u = urlsplit(route.request.url)
        q = parse_qs(u.query)
        if u.path == "/api/auth/session" and "workspace_id" in q:
            lan_doi.append(q["workspace_id"][0])
            await route.fulfill(status=200 if doi_duoc else 403, json={"accessToken": _phien(q["workspace_id"][0])})
        elif u.path == "/api/auth/session":
            await route.fulfill(json={"accessToken": _phien(dang), "user": {"email": "chu@example.com"}})
        elif u.path.startswith("/backend-api/accounts/check/") and tai_khoan is not None:
            assert route.request.headers["authorization"] == "Bearer " + _phien(dang)
            await route.fulfill(json={"accounts": {str(i): a for i, a in enumerate(tai_khoan)}})
        else:
            await route.fulfill(status=200 if u.path == "/" else 500, content_type="text/html", body="<h1>giả</h1>")

    async def chay():
        async with async_playwright() as p:
            b = await p.chromium.launch(executable_path="/usr/bin/chromium", args=["--no-sandbox"])
            try:
                trang = await b.new_page()
                await trang.route("**/*", tra)
                await trang.goto("https://chatgpt.com/")
                return await cg._scrape_chatgpt_token(trang)
            finally:
                await b.close()

    token, email, _ = asyncio.run(chay())
    assert (token, email) == (_phien(mong), "chu@example.com")
    assert lan_doi == ["nhom-1"] * so_lan_doi
