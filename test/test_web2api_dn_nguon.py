"""G7/G8: phân loại ở biên HTTP, giữ đúng miền lỗi trước khi khôi phục."""

import asyncio
import importlib
import json
from functools import partial
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import AsyncMock, Mock

import httpx
import pytest

from app import khoi_phuc_phien as kp, tu_lam_moi as tlm
from app.lam_moi_model import LoiLamMoiModel
from app.tai_khoan_hang_loat import BiMatTam, DongDaTach


GOC = Path(__file__).resolve().parents[1]
COOKIE_GOOGLE = "__Secure-1PSID=psid-gia"
HTML_CONG_KHAI = '<a href="https://accounts.google.com/signin">Sign in</a>'


async def _nap(ten, monkeypatch, tra):
    """Nạp cấu hình thật; chỉ thay điểm nối HTTP, không thay phép kiểm phiên."""
    module = importlib.import_module(f"modules.{ten}.module")
    manifest = json.loads((GOC / "modules" / ten / "manifest.json").read_text())
    mod = module.Module(manifest)
    transport = httpx.MockTransport(tra)
    if ten == "chatgpt-web":
        monkeypatch.setattr(module, "ChatGPTWebClient",
                            partial(module.ChatGPTWebClient, transport=transport))
        mod.nap({"tai_khoan": ["bearer-gia"]})
        khoa = mod._khoa_tu_token("bearer-gia")
    elif ten == "gemini-web":
        monkeypatch.setattr(module, "GeminiWebClient",
                            partial(module.GeminiWebClient, transport=transport))
        mod.nap({"cookies": [COOKIE_GOOGLE]})
        khoa = mod._khoa_tu_chuoi(COOKIE_GOOGLE)
    elif ten in ("claude-web", "grok-web"):
        client = importlib.import_module(f"modules.{ten}.client")
        monkeypatch.setattr(client, "TransportGhimIp", lambda *_, **__: transport)
        if ten == "claude-web":
            mod.nap({"cookies": ["sessionKey=phien-gia"]})
            khoa = mod._khoa_tu_cookie("sessionKey=phien-gia")
            mod._tim_acc(khoa).may_khach._org_id = "org-da-cache"
        else:
            await mod.nap({"tai_khoan": ["sso=grok-gia; x-userid=uid-da-cache"]})
            khoa = mod._khoa_tu_jar(mod._tai_khoan[0])
    else:
        pp = importlib.import_module(f"modules.{ten}.protocol")

        def gui(method, url, *, headers, **_):
            with httpx.Client(transport=transport) as client:
                return client.request(method, url, headers=headers)

        monkeypatch.setattr(pp, "rq", SimpleNamespace(get=partial(gui, "GET"),
                                                     post=partial(gui, "POST")))
        mod.nap({"cookies": ["hatch_sess=phien-gia"]})
        khoa = mod._khoa_tu_cookies("hatch_sess=phien-gia")
    return mod, khoa


@pytest.mark.parametrize("ten,duong,du_lieu", [
    ("chatgpt-web", "/backend-api/me", {"email": "phien@example.invalid"}),
    ("claude-web", "/api/organizations", [{"uuid": "org-gia", "capabilities": ["chat"]}]),
    ("gemini-web", "/", None),
    ("grok-web", "/api/auth/session", {"session": {"userId": "uid-gia"}}),
    ("muse2api", "/api/session", {"vm_id": "vm-gia"}),
])
@pytest.mark.parametrize("ca,http,nguon,ly_do", [
    ("401", 401, "nha_cung_cap", "phien_bi_tu_choi"),
    ("403", 403, "nha_cung_cap", "truy_cap_bi_tu_choi"),
    ("500", 500, "nha_cung_cap", "loi_may_chu"),
    ("parser", 200, "parser", "sai_cau_truc"),
    ("mang", None, "mang", "loi_mang"),
    ("tot", 200, None, None),
])
def test_probe_that_phan_biet_http_goc_va_khong_tu_login(
        monkeypatch, tmp_path, ten, duong, du_lieu, ca, http, nguon, ly_do):
    monkeypatch.setenv("WEB2API_DATA", str(tmp_path / "data"))
    monkeypatch.setenv("WEB2API_TU_LAM_MOI_BAT", "1")
    monkeypatch.setattr(tlm, "_lan_kiem", {})
    da_goi = []

    def tra(req):
        da_goi.append(req.url.path)
        if ten == "muse2api" and req.url.path == "/api/auth/check":
            return httpx.Response(200, json={"access_token": "bearer-gia"})
        assert req.url.path.rstrip("/") == duong.rstrip("/")
        if ca == "mang":
            raise httpx.ConnectError("mang-gia", request=req)
        if ca == "parser":
            # JSON hợp lệ nhưng khác kiểu; HTML công khai có link đăng nhập.
            if ten == "gemini-web":
                return httpx.Response(200, text=HTML_CONG_KHAI)
            return httpx.Response(200, json=[None])
        if ca == "tot" and ten == "gemini-web":
            return httpx.Response(200, text='<html>"SNlM0e":"phien-gia"</html>')
        return httpx.Response(http, json=du_lieu if ca == "tot" else {"detail": "gia"})

    async def chay():
        mod, khoa = await _nap(ten, monkeypatch, tra)
        login = AsyncMock()
        monkeypatch.setattr(mod, "dang_nhap_tu_dong", login)
        if ten == "muse2api":
            # Điểm nối sang việc đọc cookie mới; probe HTTPS vẫn chạy thật.
            doc_cookie_moi = AsyncMock(return_value={"ok": False, "ma": "khong_co_ho_so_gan"})
            monkeypatch.setattr(mod._bo_lam_moi_cookie, "lam_moi", doc_cookie_moi)
        try:
            kq = await mod.lam_moi_phien(khoa)
            assert kq.thanh_cong is (ca == "tot")
            if ca == "401" and ten == "muse2api":
                doc_cookie_moi.assert_awaited_once_with(khoa)
                assert (kq.ma_trang_thai, kq.nguon_loi, kq.nguyen_nhan) == (401, "cau_hinh", "anh_xa_thieu")
            elif ca != "tot":
                assert (kq.ma_trang_thai, kq.nguon_loi, kq.nguyen_nhan) == (http, nguon, ly_do)
            if ca not in ("tot", "401"):
                vong = tlm.VongTuLamMoi(mod, ten)
                assert await vong._kiem_mot_tai_khoan(khoa)
                tt = kp.lay_trang_thai(ten, khoa)
                assert [(buoc["tang"], buoc["ket_qua"], buoc["nguyen_nhan"])
                        for buoc in tt["tang_chi_tiet"][:2]] == [
                            ("a", "that_bai", ly_do), ("b", "bo_qua", ly_do)]
                assert not tt["can_nguoi"]
                login.assert_not_awaited()
                if ten == "muse2api":
                    doc_cookie_moi.assert_not_awaited()
            mot_luot = ["/api/auth/check", duong] if ten == "muse2api" else [duong]
            assert da_goi == mot_luot * (1 if ca in ("tot", "401") else 2)
        finally:
            await mod.dung()

    asyncio.run(chay())


@pytest.mark.parametrize("dich,xac_thuc", [
    ("https://accounts.google.com/ServiceLogin", True),
    ("https://bao-tri.example.invalid/?next=accounts.google.com/signin", False),
])
def test_gemini_redirect_phan_loai_theo_dich_that(monkeypatch, dich, xac_thuc):
    async def chay():
        mod, khoa = await _nap("gemini-web", monkeypatch, lambda req:
                              httpx.Response(302, headers={"Location": dich}))
        try:
            kq = await mod.lam_moi_phien(khoa)
            assert not kq.thanh_cong and kq.ma_trang_thai == 302
            assert kq.nguyen_nhan == ("phien_bi_tu_choi" if xac_thuc else "sai_cau_truc")
        finally:
            await mod.dung()

    asyncio.run(chay())


def test_gemini_model_rong_giu_bang_da_lay_tu_http(monkeypatch):
    html = '<html>"SNlM0e":"phien-gia"<script id="model-list">{"models": %s}</script></html>'
    ds = '["gemini-9-gia"]'

    def tra(req):
        return httpx.Response(200, text=html % ds)

    async def chay():
        nonlocal ds
        mod, _ = await _nap("gemini-web", monkeypatch, tra)
        bao = Mock()
        monkeypatch.setattr(tlm, "bao_loi_phien", bao)
        try:
            await mod.lam_moi_model()
            cu = await mod.models()
            assert "gemini-web/gemini-9-gia" in {m["id"] for m in cu}
            ds = '[]'
            with pytest.raises(LoiLamMoiModel, match="^sai_khuon$"):
                await mod.lam_moi_model()
            assert await mod.models() == cu
            bao.assert_not_called()
        finally:
            await mod.dung()

    asyncio.run(chay())


def test_gemini_model_401_chi_bao_dung_tai_khoan(monkeypatch):
    def tra(req):
        if "__Secure-1PSID=psid-gia" in req.headers["cookie"]:
            return httpx.Response(401)
        return httpx.Response(200, text='<script id="model-list">{"models":["gemini-9-gia"]}</script>')

    async def chay():
        mod, khoa = await _nap("gemini-web", monkeypatch, tra)
        cookie_tot = "__Secure-1PSID=psid-tot"
        mod.nap({"cookies": [COOKIE_GOOGLE, cookie_tot]})
        bao = Mock()
        monkeypatch.setattr(tlm, "bao_loi_phien", bao)
        try:
            await mod.lam_moi_model()
            moi = next(m for m in await mod.models() if m["id"] == "gemini-web/gemini-9-gia")
            assert moi["available_cho"] == [mod._khoa_tu_chuoi(cookie_tot)]
            bao.assert_called_once_with(mod, khoa)
        finally:
            await mod.dung()

    asyncio.run(chay())


def test_gemini_suc_khoe_model_403_bao_loi_nhung_khong_tu_login(monkeypatch):
    dap = iter([httpx.Response(200, text='"SNlM0e":"phien-gia"'), httpx.Response(403)])

    async def chay():
        mod, _ = await _nap("gemini-web", monkeypatch, lambda req: next(dap))
        bao = Mock()
        monkeypatch.setattr(tlm, "bao_loi_phien", bao)
        try:
            kq = await mod.suc_khoe()
            assert not kq["ok"]
            assert kq["khoa"][0]["ma_trang_thai"] == 403
            assert kq["khoa"][0]["nguyen_nhan"] == "truy_cap_bi_tu_choi"
            bao.assert_not_called()
        finally:
            await mod.dung()

    asyncio.run(chay())


@pytest.mark.parametrize("ten,cookie,http", [
    ("chatgpt-web", "bearer-gia", 401),
    ("chatgpt-web", "bearer-gia", 403),
    ("chatgpt-web", "bearer-gia", None),
    ("gemini-web", COOKIE_GOOGLE, 302),
    ("gemini-web", COOKIE_GOOGLE, None),
])
def test_nhap_phien_chi_tra_ma_http_that(monkeypatch, ten, cookie, http):
    def tra(req):
        if http is None:
            raise httpx.ConnectError("mang-gia", request=req)
        return httpx.Response(http, headers={"Location": "https://accounts.google.com/ServiceLogin"})

    async def chay():
        mod, _ = await _nap(ten, monkeypatch, tra)
        try:
            kq = await mod.dang_nhap(DongDaTach(dong=1, email="nguoi@example.invalid",
                                               loai="cookie", cookie=BiMatTam(cookie)))
            assert not kq.thanh_cong and kq.ma_trang_thai == http
        finally:
            await mod.dung()

    asyncio.run(chay())


def test_claude_cai_giu_cookie_bi_403_neu_cookie_khac_tot(monkeypatch):
    def tra(req):
        if req.headers["cookie"] == "sessionKey=phien-gia":
            return httpx.Response(403)
        return httpx.Response(200, json=[{"uuid": "org-gia"}])

    async def chay():
        mod, _ = await _nap("claude-web", monkeypatch, tra)
        cookies = ["sessionKey=phien-gia", "sessionKey=phien-tot"]
        kq = await mod.cai({"cookies": cookies})
        assert kq["ok"] and kq["cau_hinh_luu"]["cookies"] == cookies
        assert not kq["ket_qua_tung_khoa"][0]["ok"]

    asyncio.run(chay())


def test_claude_model_403_khong_bao_hong_phien(monkeypatch):
    async def chay():
        mod, khoa = await _nap("claude-web", monkeypatch, lambda req: httpx.Response(403))
        mod._tim_acc(khoa).may_khach._org_id = ""  # chưa có cache
        bao = Mock()
        monkeypatch.setattr(tlm, "bao_loi_phien", bao)
        try:
            with pytest.raises(LoiLamMoiModel) as loi:
                await mod.lam_moi_model()
            assert loi.value.ma_loi != "xac_thuc"
            bao.assert_not_called()
        finally:
            await mod.dung()

    asyncio.run(chay())


@pytest.mark.parametrize("http", [403, 500, 200, None])
def test_grok_nhap_cookie_va_chat_khong_bia_401(monkeypatch, http):
    def tra(req):
        if http is None:
            raise httpx.ConnectError("mang-gia", request=req)
        return httpx.Response(http, json={})

    async def chay():
        mod, _ = await _nap("grok-web", monkeypatch, tra)
        cookie = "sso=grok-gia"
        bao = Mock()
        monkeypatch.setattr(tlm, "bao_loi_phien", bao)
        await mod.nap({"tai_khoan": [cookie]})
        try:
            kq = await mod.dang_nhap(DongDaTach(dong=1, email="nguoi@example.invalid",
                                               loai="cookie", cookie=BiMatTam(cookie)))
            ma, _, _ = await mod.chat({"messages": [{"role": "user", "content": "Chào"}]}, stream=False)
            assert not kq.thanh_cong and kq.ma_trang_thai == http
            assert ma == (403 if http == 403 else 502)
            bao.assert_not_called()
        finally:
            await mod.dung()

    asyncio.run(chay())


def test_muse_kiem_cookie_moi_giu_http_goc(monkeypatch):
    def tra(req):
        if req.url.path == "/api/auth/check":
            return httpx.Response(200, json={"access_token": "bearer-gia"})
        return httpx.Response(403 if req.headers["cookie"] == "hatch_sess=moi-gia" else 401)

    async def chay():
        mod, khoa = await _nap("muse2api", monkeypatch, tra)
        cookie_moi = "hatch_sess=moi-gia"
        mod.nap({"cookies": ["hatch_sess=phien-gia", cookie_moi]})
        doc_cookie_moi = AsyncMock(return_value={"ok": True, "khoa_moi": mod._khoa_tu_cookies(cookie_moi)})
        monkeypatch.setattr(mod._bo_lam_moi_cookie, "lam_moi", doc_cookie_moi)
        try:
            kq = await mod.lam_moi_phien(khoa)
            doc_cookie_moi.assert_awaited_once_with(khoa)
            assert not kq.thanh_cong
            assert (kq.ma_trang_thai, kq.nguon_loi, kq.nguyen_nhan) == (
                403, "nha_cung_cap", "truy_cap_bi_tu_choi")
        finally:
            await mod.dung()

    asyncio.run(chay())


@pytest.mark.parametrize("http,than,ma_loi", [
    (401, {}, "sai_khoa_dich_vu"),
    (403, {}, "sai_khoa_dich_vu"),
    (403, {"ma_loi": "tinh_nang_tat"}, "tinh_nang_tat"),
    (503, {}, "dich_vu_loi"),
    (None, {}, "het_gio"),
    (200, {"ok": False, "ma_loi": "khong_lay_duoc_phien"}, "khong_lay_duoc_phien"),
])
def test_may_dang_nhap_giu_nguon_va_that_bai(monkeypatch, http, than, ma_loi):
    mdn = importlib.import_module("modules.may-dang-nhap.module")

    async def tra(req):
        assert req.url.path == "/v1/chatgpt/ho-so-gia/refresh-jwt"
        assert req.headers["authorization"] == "Bearer khoa-dich-vu-gia"
        if http is None:
            raise httpx.ReadTimeout("qua-han-gia", request=req)
        return httpx.Response(http, json=than)

    monkeypatch.setattr(mdn, "_kiem_url_dich_vu", AsyncMock(side_effect=lambda url: url))
    monkeypatch.setattr(mdn, "TransportGhimIp", lambda **_: httpx.MockTransport(tra))
    mod = mdn.Module({"tien_to": "mdn-gia"})
    mod.nap({"dich_vu_url": "https://dich-vu.example.invalid", "khoa_dich_vu": "khoa-dich-vu-gia"})
    kq = asyncio.run(mod.lam_moi_jwt("ho-so-gia"))
    assert kq["ok"] is False and kq["nguon_ngoai"] is True
    assert kq["ma_loi"] == ma_loi
    assert kq.get("ma_trang_thai") == (None if http == 200 else http)
