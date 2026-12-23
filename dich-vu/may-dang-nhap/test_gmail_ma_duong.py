# NGUỒN: web2api (mã nội bộ, không thuộc nguồn c2a)
"""Đường nhận cookie mới và đọc mã: hồ sơ lạ không ghi gì; cookie của phiên khác không được đưa vào."""
import asyncio

import _gia_goi  # noqa: F401
from src import browser_pool


class _Ctx:
    def __init__(self, cookies):
        self.co, self.them = cookies, []

    async def cookies(self):
        return self.co

    async def add_cookies(self, ds):
        self.them += ds


def _pool(tmp_path, monkeypatch):
    monkeypatch.setattr(browser_pool.settings, "data_dir", tmp_path, raising=False)
    return browser_pool.BrowserPool()


def _g(ten, gia_tri):
    return {"name": ten, "value": gia_tri, "domain": ".google.com", "path": "/"}


def test_ho_so_la_hoac_ten_sai_thi_khong_giu_gi(tmp_path, monkeypatch):
    p = _pool(tmp_path, monkeypatch)
    for ten in ("ho-so-la", "../ngoai", "a/b"):
        asyncio.run(p.nhan_cookie_moi(ten, {"__Secure-1PSID": "x"}))
    assert not p.__dict__.get("_cookie_moi")


def test_dua_ban_moi_cua_dung_phien(tmp_path, monkeypatch):
    p = _pool(tmp_path, monkeypatch)
    (tmp_path / "profiles" / "ho-so-an").mkdir(parents=True)
    moi = {"__Secure-1PSID": "phien-1", "__Secure-1PSIDTS": "moi", "SIDCC": "moi", "OSID": "cua-gemini"}
    asyncio.run(p.nhan_cookie_moi("ho-so-an", moi))
    ctx = _Ctx([_g("__Secure-1PSID", "phien-1"), _g("SIDCC", "cu"), {**_g("OSID", "cua-mail"), "domain": "mail.google.com"}])
    asyncio.run(p._ap_cookie_moi("ho-so-an", ctx))
    assert {c["name"]: c["value"] for c in ctx.them} == {"SIDCC": "moi", "__Secure-1PSIDTS": "moi"}
    asyncio.run(p._ap_cookie_moi("ho-so-an", ctx))
    assert len(ctx.them) == 2, "chỉ đưa vào một lần"


def test_ho_so_da_dang_nhap_phien_khac_thi_de_nguyen(tmp_path, monkeypatch):
    p = _pool(tmp_path, monkeypatch)
    (tmp_path / "profiles" / "ho-so-an").mkdir(parents=True)
    asyncio.run(p.nhan_cookie_moi("ho-so-an", {"__Secure-1PSID": "phien-cu", "__Secure-1PSIDTS": "cu"}))
    ctx = _Ctx([_g("__Secure-1PSID", "phien-moi"), _g("__Secure-1PSIDTS", "moi")])
    asyncio.run(p._ap_cookie_moi("ho-so-an", ctx))
    assert ctx.them == []
