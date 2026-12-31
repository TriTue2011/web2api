"""Nhận trang đăng nhập Google theo TÊN MÁY CHỦ và tự qua trang mời chào sau đăng nhập. Không ra Internet."""
from __future__ import annotations

import asyncio
import os
import sys

sys.path.insert(0, "/app" if os.path.isdir("/app/src") else os.path.dirname(os.path.abspath(__file__)))

import pytest  # noqa: E402

from src import auto_login as al  # noqa: E402

DICH = "https://accounts.google.com/ServiceLogin?continue=https%3A%2F%2Fgemini.google.com%2Fsignin"
MOI = "https://gds.google.com/web/pgc?authuser=0&continue="


class Trang:
    def __init__(self, url):
        self.url, self.di = url, []

    async def goto(self, url, **_):
        self.di.append(url)


class Ctx:
    def __init__(self, url):
        self.pages = [Trang(url)]

    async def cookies(self):
        return [{"name": "SID", "value": "x", "domain": ".google.com", "expires": -1}]


@pytest.mark.parametrize("url,xong", [
    (MOI + "https://accounts.google.com/ServiceLogin", True),
    ("https://gemini.google.com/app", True),
    ("https://accounts.google.com/v3/signin/challenge/pwd?TL=x", False),
    ("https://accounts.google.com/signin/oauth/id?authuser=0", True),
    ("https://accounts.google.com/signin/oauth/legacy/consent?as=x", True),
    ("https://accounts.google.com/signin/oauth/identifier?as=x", False),
])
def test_trang_phu_mang_dia_chi_dang_nhap_van_la_da_vao(url, xong):
    assert asyncio.run(al._already_logged_in(Ctx(url))) is xong


@pytest.mark.parametrize("url,di", [
    (MOI + "https%3A%2F%2Faccounts.google.com%2FServiceLogin%3Fcontinue%3Dhttps%253A%252F%252Fgemini.google.com%252Fsignin", [DICH]),
    (MOI + "https%3A%2F%2Fke-xau.example%2F", []),
    (MOI + "https%3A%2F%2Fgoogle.com.ke-xau.example%2F", []),
    ("https://gemini.google.com/app?continue=https%3A%2F%2Faccounts.google.com%2F", []),
])
def test_chi_di_tiep_toi_dich_cua_google(url, di):
    t = Trang(url)
    asyncio.run(al._qua_trang_moi_chao(t))
    assert t.di == di
