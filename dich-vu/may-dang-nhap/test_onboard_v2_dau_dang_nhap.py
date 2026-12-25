"""Luồng ChatGPT qua Google (onboard v2) không được tự chặn mình bằng dấu «đang đăng nhập» (Codex 2, 24/12).

`pool.page()` trả 429 «Account Busy» cho hồ sơ đang mang dấu; luồng từng đánh dấu TRƯỚC khi gọi nó nên luôn hỏng
trước cả khi mở trang.
"""
from __future__ import annotations

import asyncio
import contextlib

import _gia_goi  # noqa: F401

from src import chatgpt_login as cg


class _PoolGia:
    def __init__(self):
        self.dau: set[str] = set()
        self.da_mo = False

    def dau_dang_nhap(self, p):
        self.dau.add(p)

    def xong_dang_nhap(self, p):
        self.dau.discard(p)

    def dang_dang_nhap(self, p):
        return p in self.dau

    @contextlib.asynccontextmanager
    async def page(self, profile="default", headless=True):
        if profile in self.dau:
            raise RuntimeError("429: Account Busy")
        self.da_mo = True
        raise RuntimeError("dung-sau-khi-mo")  # đủ để biết đã qua bước mở trang
        yield  # pragma: no cover

    async def close_profile(self, *_a, **_k):
        return None


def test_onboard_v2_mo_duoc_trang_va_go_dau_khi_xong(monkeypatch):
    gia = _PoolGia()
    monkeypatch.setattr(cg, "pool", gia)
    s = cg.ChatGPTOnboardSession(profile="ho-so-thu")
    asyncio.run(cg._run_onboard_v2(s, "mat-khau-gia"))
    assert gia.da_mo, s.error
    assert "Account Busy" not in (s.error or "")
    assert not gia.dau, "phải gỡ dấu khi luồng kết thúc"
