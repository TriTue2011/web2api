"""OpenAI nói rõ lý do ở trang lỗi thì báo đúng lý do đó, tài khoản đã mất thì thôi thử lại."""
from __future__ import annotations

import asyncio
import base64
import json
from types import SimpleNamespace

import pytest

import _gia_goi  # noqa: F401

from src import openai_native_login as oai


def _dia_chi(tai, goc="https://auth.openai.com/error"):
    return goc + "?payload=" + base64.urlsafe_b64encode(json.dumps(tai).encode()).decode().rstrip("=") + "&session_id=x"


class Trang:
    def __init__(self, url, chu="Lỗi xác thực\nBạn không còn tài khoản vì tài khoản đó đã bị xóa hoặc vô hiệu hóa."):
        self.url, self.chu = url, chu

    async def evaluate(self, *_a):
        return self.chu


@pytest.mark.parametrize("url,ma", [
    (_dia_chi({"errorCode": "account_deactivated", "kind": "AccountDeactivated"}), "account_deactivated"),
    (_dia_chi({"errorCode": 5}), None),
    (_dia_chi(["la"]), None),
    ("https://auth.openai.com/error?payload=%%%", None),
    ("https://auth.openai.com/log-in", None),
    (_dia_chi({"errorCode": "account_deactivated"}, "https://auth.openai.com.evil.example/error"), None),
])
def test_doc_ma_loi_tu_dia_chi(url, ma):
    kq = asyncio.run(oai._loi_openai(Trang(url)))
    assert (kq and kq[0]) == ma


def test_van_doc_duoc_dong_error_code_kieu_cu():
    kq = asyncio.run(oai._loi_openai(Trang("https://auth.openai.com/error", "error_code: rate_limited")))
    assert kq == ("rate_limited", "")


def test_tai_khoan_da_mat_thi_can_nguoi_loi_khac_thi_hong():
    p = SimpleNamespace(state="running", error=None, message="", completed_at=None)
    oai._dat_loi_openai(p, ("account_deactivated", "…"))
    assert (p.state, p.error) == ("need_human", "tai_khoan_bi_khoa") and p.completed_at
    assert p.error_code == "account_deactivated"  # w2a đọc mã này để xoá tài khoản bị cấm
    oai._dat_loi_openai(p, ("rate_limited", "Thử lại sau"))
    assert p.state == "failed" and "rate_limited" in p.error


@pytest.mark.parametrize("ket,con_lai,dong", [
    (("need_human", "tai_khoan_bi_khoa"), ("need_human", "tai_khoan_bi_khoa"), True),
    (("need_captcha", None), ("need_captcha", None), False),  # đang chờ người thì không đóng trình duyệt
    (("failed", "ly do"), ("failed", "ly do"), True),
])
def test_het_luot_khong_ghi_de_ly_do(monkeypatch, ket, con_lai, dong):
    from src import chatgpt_login as cg

    da_dong = []

    async def chay(phien, _mk):
        phien.state, phien.error = ket

    async def dong_hs(p, **_kw):
        da_dong.append(p)

    async def ngu(_s, _that=asyncio.sleep):
        await _that(0)

    monkeypatch.setattr(cg, "_run_onboard_v2", chay)
    monkeypatch.setattr(cg.pool, "close_profile", dong_hs, raising=False)
    monkeypatch.setattr(cg.asyncio, "sleep", ngu)
    p = SimpleNamespace(profile="p", state="running", error=None, completed_at=None)
    asyncio.run(cg._chay_onboard_co_han(p, ""))
    assert (p.state, p.error) == con_lai and bool(da_dong) is dong


def test_phien_dang_nhap_email_tra_ma_bi_cam_cho_w2a():
    p = oai.OpenAILoginSession(profile="p", email="a@example.com")
    oai._dat_loi_openai(p, ("account_deactivated", "…"))
    assert p.to_dict()["error_code"] == "account_deactivated"
    assert oai.OpenAILoginSession(profile="q", email="b@example.com").to_dict()["error_code"] == ""


@pytest.mark.parametrize("url,bi_cam", [
    (_dia_chi({"errorCode": "account_deactivated", "kind": "AccountDeactivated"}), True),
    (_dia_chi({"errorCode": "account_deactivated"}), True),
    (_dia_chi({"kind": "AccountDeactivated"}), True),
    (_dia_chi({"errorCode": "rate_limited"}), False),
    (_dia_chi(["account_deactivated"]), False),
    ("https://auth.openai.com/error?payload=%%%", False),
    ("https://auth.openai.com/log-in", False),
    (_dia_chi({"errorCode": "account_deactivated"}, "https://auth.openai.com.evil.example/error"), False),
    (_dia_chi({"errorCode": "account_deactivated"}, "http://auth.openai.com/error"), False),
    (_dia_chi({"errorCode": "account_deactivated"}, "https://chatgpt.com/error"), False),
    ("", False),
])
def test_dang_nhap_qua_google_nhan_ra_tai_khoan_bi_cam(url, bi_cam):
    from src import chatgpt_login as cg

    assert cg._tai_khoan_bi_vo_hieu(url) is bi_cam


def test_phien_google_tra_ma_bi_cam_cho_w2a():
    from src import chatgpt_login as cg

    p = cg.ChatGPTOnboardSession(profile="p")
    assert p.to_dict()["error_code"] == ""
    p.error_code = "account_deactivated"
    assert p.to_dict()["error_code"] == "account_deactivated"
