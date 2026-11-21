import asyncio
import importlib

import httpx
import pytest

from app import khoi_phuc_phien as kp, tu_lam_moi as tlm
from test_web2api_dn_g2 import ModuleG2


@pytest.mark.parametrize("nguon,nguyen_nhan,ma,so_lan", [
    ("nha_cung_cap", "phien_bi_tu_choi", 401, 1),
    ("nha_cung_cap", "truy_cap_bi_tu_choi", 403, 0),
    ("mang", "loi_mang", None, 0),
    ("dich_vu_phu", "dich_vu_tu_choi", 401, 0),
])
def test_kiem_dinh_ky_chi_khoi_phuc_phien_bi_tu_choi(
        tmp_path, monkeypatch, nguon, nguyen_nhan, ma, so_lan):
    monkeypatch.setenv("WEB2API_DATA", str(tmp_path / "data"))
    monkeypatch.setenv("WEB2API_TU_LAM_MOI_NGHI_GIAY", "0")
    monkeypatch.setattr(tlm, "_lan_kiem", {})
    mod = ModuleG2(kp.KetQuaKhoiPhuc(
        False, ma_trang_thai=ma, nguon_loi=nguon, nguyen_nhan=nguyen_nhan),
        ket_qua_b=kp.KetQuaKhoiPhuc(True), mat_khau="mat-khau-gia")
    vong = tlm.VongTuLamMoi(mod, mod.manifest["id"])
    assert asyncio.run(vong._kiem_mot_tai_khoan("khoa-g2"))
    assert mod.da_goi_b == so_lan
    tt = kp.lay_trang_thai(mod.manifest["id"], "khoa-g2")
    assert tt["tang_chi_tiet"][0]["nguyen_nhan"] == nguyen_nhan
    assert not tt["can_nguoi"]


@pytest.mark.parametrize("che_do", ["hoan_tat", "qua_han"])
def test_refresh_jwt_truyen_cung_ngan_sach(monkeypatch, che_do):
    mdn = importlib.import_module("modules.may-dang-nhap.module")

    async def kiem_url(url):
        return url

    async def giao_dich(req):
        assert req.url.path == "/v1/chatgpt/ho-so-gia/refresh-jwt"
        assert int(req.url.params["ngan_sach"]) == 45
        assert req.extensions["timeout"]["read"] == 50
        assert req.headers["Authorization"] == "Bearer khoa-dich-vu-gia"
        if che_do == "qua_han":
            raise httpx.ReadTimeout("gia", request=req)
        return httpx.Response(200, json={"ok": True, "access_token": "bearer-gia"})

    monkeypatch.setattr(mdn, "_kiem_url_dich_vu", kiem_url)
    monkeypatch.setattr(mdn, "TransportGhimIp", lambda **_: httpx.MockTransport(giao_dich))
    mod = mdn.Module({"tien_to": "mdn-gia"})
    mod.nap({"dich_vu_url": "https://may-dang-nhap.example.invalid", "khoa_dich_vu": "khoa-dich-vu-gia"})
    kq = asyncio.run(mod.lam_moi_jwt("ho-so-gia"))
    if che_do == "qua_han":
        assert not kq["ok"] and kq["ma_loi"] == "het_gio"
    else:
        assert kq["ok"] and kq["access_token"] == "bearer-gia"
