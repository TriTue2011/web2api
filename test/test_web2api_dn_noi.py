"""Khôi phục phiên qua lifespan, sổ thật và hai giao thức HTTP giả."""

import asyncio
import importlib
import json
import shutil
from pathlib import Path

import httpx
import pytest

from app import danh_tinh, kho, khoi_phuc_phien as kp, so_module, tu_lam_moi
from app.main import app, lifespan
from app.tai_khoan_hang_loat import BiMatTam


@pytest.mark.parametrize("gan_dung", [True, False])
def test_bao_loi_phien_den_adapter_dung_so_huu(tmp_path, monkeypatch, gan_dung):
    email = "tai-khoan-gia@example.invalid"
    hs = "0123456789abcdef"
    hs_khac = "fedcba9876543210"
    token_cu, token_moi = "gia.e30.cu", "gia.e30.moi"
    mat_khau = "mat-khau-gia-de-kiem-luong"
    monkeypatch.setenv("WEB2API_DATA", str(tmp_path / "data"))
    monkeypatch.setenv("WEB2API_TU_LAM_MOI_NGHI_GIAY", "0")
    monkeypatch.setenv("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1")
    monkeypatch.setattr(so_module, "THU_MUC_ANH", tmp_path / "anh-rong")
    thu_muc = tmp_path / "data" / "modules"
    for mid, ch in (
        ("vnc-xa", {"dich_vu_url": "https://browser.example.invalid",
                    "khoa_dich_vu": "khoa-browser-gia"}),
        ("chatgpt-web", {"tai_khoan": [token_cu]}),
    ):
        shutil.copytree(Path(__file__).resolve().parents[1] / "modules" / mid,
                        thu_muc / mid)
        mf = json.loads((thu_muc / mid / "manifest.json").read_text())
        kho.luu_cai_dat(mid, mf["truong_cau_hinh"], ch)
    dt, _ = danh_tinh.nhan_ho_so(hs, email)
    danh_tinh.gan(dt["id"], "chatgpt-web")
    dt_khac, _ = danh_tinh.nhan_ho_so(hs_khac, "khac@example.invalid")
    danh_tinh.gan(dt_khac["id"], "chatgpt-web")

    cac_goi = []

    def browser(req):
        ten = req.url.path.rsplit("/", 1)[-1]
        assert req.headers["Authorization"] == "Bearer khoa-browser-gia"
        cac_goi.append((req.url.path, json.loads(req.content)))
        if ten == "tin-hieu":
            return httpx.Response(200, json={"tin_hieu": []})
        if ten == "cookie-truc-tiep":
            return httpx.Response(200, json={"cookie": "session-opaque=gia"})
        return httpx.Response(200, json={"ok": True})

    async def provider(_self, req):
        if req.url.path == "/api/auth/session":
            assert req.headers.get("Cookie") == "session-opaque=gia"
            return httpx.Response(200, json={"accessToken": token_moi})
        if req.url.path == "/backend-api/me" and req.headers.get("Authorization") == f"Bearer {token_moi}":
            return httpx.Response(200, json={"email": email})
        return httpx.Response(401, json={})

    async def chay():
        async with lifespan(app):
            ds = app.state.so.dang_chay
            vp = importlib.import_module(type(ds["vnc-xa"]).__module__)
            monkeypatch.setattr(vp, "_VanChuyenGhimIpDongBo", lambda _kiem: httpx.MockTransport(browser))
            mod = ds["chatgpt-web"]
            monkeypatch.setattr(httpx.AsyncHTTPTransport, "handle_async_request", provider)
            monkeypatch.setattr(mod, "_co_so_url", "http://127.0.0.1:9")
            khoa, = mod.khoa_tai_khoan()
            tk = mod._tim__tai_khoan_obj(khoa)
            tk.email = email
            tk.ho_so = hs if gan_dung else hs_khac
            mod._luu_ban_ghi_tai_khoan()
            bm = BiMatTam(mat_khau)
            try:
                mod._luu_mat_khau(khoa, email, bm)
            finally:
                bm.xoa()
            task = tu_lam_moi.bao_loi_phien(mod, khoa)
            assert task is not None
            await task
            chi_tiet = kp.lay_trang_thai("chatgpt-web", khoa)["tang_chi_tiet"]
            if gan_dung:
                assert chi_tiet[1]["ket_qua"] == "thanh_cong"
                assert mod._tim_token(khoa) is None
                khoa_moi, = mod.khoa_tai_khoan()
                assert mod._tim_token(khoa_moi) == token_moi
                assert mod._tim__tai_khoan_obj(khoa_moi).ho_so == hs
            else:
                assert chi_tiet[1]["trang_thai"] == "bo_qua"
                assert chi_tiet[1]["nguyen_nhan"] == "anh_xa_thieu"

    asyncio.run(chay())
    if gan_dung:
        assert cac_goi and all(path.startswith(f"/ho-so/{hs}/") for path, _ in cac_goi)
        dien = [than for path, than in cac_goi if path.endswith("/dien")]
        assert {m["van_ban"] for m in dien} == {email, mat_khau}
    else:
        assert cac_goi == []
