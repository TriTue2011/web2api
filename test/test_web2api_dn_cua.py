"""Chốt tài khoản lưu và các biên khôi phục T0–T3 với HTTP/trình duyệt giả."""

import asyncio
import importlib
from functools import partial
from types import SimpleNamespace
from unittest.mock import AsyncMock, Mock

import httpx
import pytest

from app import danh_tinh, kho, khoa_khach, kho_tai_khoan as ktk, khoi_phuc_phien as kp
from app.tai_khoan_hang_loat import BiMatTam, KetQuaDangNhap
from test_web2api_dn_nguon import HTML_CONG_KHAI, _nap
from test_web2api_nv88_api import MODULE_ID, QT, moi_truong as api


MODULES = ("chatgpt-web", "claude-web", "gemini-web", "grok-web", "muse2api")
EMAIL = "tai-khoan-gia-cua@example.com"
HO_SO = "abcdef0123456789"
MAT_KHAU = "mat-khau-gia-cua"
URL = "/api/tai-khoan/da-luu/{}/dang-nhap"


@pytest.fixture
def du_lieu(tmp_path, monkeypatch):
    monkeypatch.setenv("WEB2API_DATA", str(tmp_path / "data"))


@pytest.mark.parametrize("api", ["khong-tu-lam-moi"], indirect=True)
@pytest.mark.parametrize("can_nguoi", [False, True])
def test_api_ghi_va_chan_theo_tai_khoan_chu(api, monkeypatch, can_nguoi):
    dt, _ = danh_tinh.tao_va_gan(EMAIL, "Giả", MODULE_ID)
    danh_tinh.cap_nhat_trang_thai(dt["id"], ho_so=HO_SO)
    tk = ktk.luu_tai_khoan(EMAIL, MAT_KHAU, module_id=MODULE_ID, ho_so=HO_SO)
    # Module thực thi khác module sở hữu; gate phải theo chủ của tài khoản.
    thuc_thi = "thuc-thi-gia-cua"
    so = api.app.state.so
    mod = so.dang_chay[MODULE_ID]
    monkeypatch.setitem(so.catalog, thuc_thi, SimpleNamespace(tien_to=thuc_thi))
    monkeypatch.setitem(so.dang_chay, thuc_thi, mod)
    if can_nguoi:
        kq = kp.KetQuaKhoiPhuc(False, ma_loi="can_nguoi", can_nguoi=True)
        so_luot, ly_do = 1, "can_nguoi"
    else:
        kq = KetQuaDangNhap(False, ma_loi="sai_mat_khau", ma_trang_thai=401)
        so_luot, ly_do = 2, "ngung_sau_hai_loi"
    ham = AsyncMock(return_value=kq)
    monkeypatch.setattr(mod, "dang_nhap", ham)
    url = URL.format(tk["id"])
    for _ in range(so_luot):
        r = api.post(url, headers=QT, json={"module_id": thuc_thi})
        assert r.status_code == 200, r.text
        assert r.json() == {"thanh_cong": False, "can_nguoi": can_nguoi,
                            "cho_2fa": False, "huong_dan": "", "ma_loi": kq.ma_loi}
    assert ktk.lay_ket_qua_dang_nhap(tk["id"])["ket_qua"] == (
        "can_nguoi" if can_nguoi else "that_bai")
    da_ghi = ktk.lay_ket_qua_dang_nhap(tk["id"])
    # Đổi executor và yêu cầu kiểm lại vẫn không được mở chốt.
    r = api.post(url, headers=QT, json={"module_id": MODULE_ID, "kiem_tra_lai": True})
    assert r.status_code == 200, r.text
    assert r.json()["ma_loi"] == ly_do
    assert r.json()["can_nguoi"] is can_nguoi
    assert ham.await_count == so_luot
    assert kp.ly_do_dung(MODULE_ID, dt["id"]) == ly_do
    assert ktk.lay_ket_qua_dang_nhap(tk["id"]) == da_ghi


@pytest.mark.parametrize("api", ["khong-tu-lam-moi"], indirect=True)
def test_api_khong_doc_bi_mat_khi_tai_khoan_dang_co_luot(api, monkeypatch):
    dt, _ = danh_tinh.tao_va_gan(EMAIL, "Giả", MODULE_ID)
    danh_tinh.cap_nhat_trang_thai(dt["id"], ho_so=HO_SO)
    tk = ktk.luu_tai_khoan(EMAIL, MAT_KHAU, module_id=MODULE_ID, ho_so=HO_SO)
    mod = api.app.state.so.dang_chay[MODULE_ID]
    ham = AsyncMock(return_value=KetQuaDangNhap(True))
    monkeypatch.setattr(mod, "dang_nhap", ham)
    lay = Mock(wraps=ktk.lay_bi_mat_dang_nhap)
    monkeypatch.setattr(ktk, "lay_bi_mat_dang_nhap", lay)
    with kp.giu_luot(MODULE_ID, dt["id"]) as ly_do:
        assert ly_do is None
        r = api.post(URL.format(tk["id"]), headers=QT, json={"module_id": MODULE_ID})
    assert r.status_code == 200, r.text
    assert r.json()["ma_loi"] == "dang_chay"
    lay.assert_not_called()
    ham.assert_not_awaited()
    assert ktk.lay_ket_qua_dang_nhap(tk["id"]) is None


@pytest.mark.parametrize("api", ["khong-tu-lam-moi"], indirect=True)
def test_api_khong_khoa_khach_hoac_id_la_khong_duoc_goi_module(api, monkeypatch):
    tk = ktk.luu_tai_khoan(EMAIL, MAT_KHAU, module_id=MODULE_ID)
    mod = api.app.state.so.dang_chay[MODULE_ID]
    ham = AsyncMock()
    monkeypatch.setattr(mod, "dang_nhap", ham)
    _, khoa = khoa_khach.tao_khoa("Khách giả cửa đăng nhập", ["chat"])
    than = {"module_id": MODULE_ID}
    assert api.post(URL.format(tk["id"]), json=than).status_code == 401
    assert api.post(URL.format(tk["id"]), json=than, headers={
        "Authorization": f"Bearer {khoa}"}).status_code == 403
    assert api.post(URL.format("id-khong-ton-tai"), headers=QT, json=than).status_code == 404
    ham.assert_not_awaited()


def _phan_hoi_probe(req, ten, ca):
    if ten == "muse2api" and req.url.path == "/api/auth/check":
        return httpx.Response(200, json={"access_token": "bearer-gia"})
    if ca == "mang":
        raise httpx.ConnectError("mang-gia", request=req)
    if ca == "parser":
        if ten == "gemini-web":
            return httpx.Response(200, text=HTML_CONG_KHAI)
        return httpx.Response(200, json=[None])
    if ca == "can_nguoi":
        return httpx.Response(403, headers={"cf-mitigated": "challenge"})
    return httpx.Response(int(ca), json={})


@pytest.mark.parametrize("ten", MODULES)
@pytest.mark.parametrize("ca", ["403", "mang", "parser"])
@pytest.mark.parametrize("tang", ["T0", "T1"])
def test_tham_do_loi_chung_dung_truoc_t2(monkeypatch, du_lieu, ten, ca, tang):
    so_luot = 0

    def tra(req):
        nonlocal so_luot
        if req.url.path != "/api/auth/check":
            so_luot += 1
        lan = "401" if tang == "T1" and so_luot == 1 else ca
        return _phan_hoi_probe(req, ten, lan)

    async def chay():
        mod, khoa = await _nap(ten, monkeypatch, tra)
        if ten == "muse2api":
            mod._them_tai_khoan_nv93("phien-gia", HO_SO, EMAIL)
            monkeypatch.setattr(mod._bo_lam_moi_cookie, "lam_moi", AsyncMock(
                return_value={"ok": False, "ma": "cookie_moi_cung_hong"}))
        td = _trinh_duyet_gia()
        mk = BiMatTam(MAT_KHAU)
        try:
            kq = await mod.khoi_phuc_tu_dong(khoa, EMAIL, mat_khau=mk,
                                            nghi_t1_giay=0.001, trinh_duyet=td)
            assert not kq.thanh_cong and not kq.can_nguoi and kq.tang == tang, kq
            assert kq.nguon_loi == ("nha_cung_cap" if ca == "403" else ca)
            if ca == "403":
                assert kq.ma_trang_thai == 403
            assert so_luot == (1 if tang == "T0" else 2)
            td.mo_trang.assert_not_awaited()
            td.bam.assert_not_awaited()
            assert mk.da_xoa()
        finally:
            await mod.dung()

    asyncio.run(chay())


def _trinh_duyet_gia():
    td = AsyncMock(spec=kp.BoDieuKhienTrinhDuyet)
    td.tin_hieu.return_value = {"da_dang_nhap"}
    td.doc_cookie.return_value = {"sso": "grok-moi-gia", "x-userid": "uid-gia",
                                  "hatch_sess": "muse-moi-gia"}
    return td


@pytest.mark.parametrize("ten", ["grok-web", "muse2api"])
@pytest.mark.parametrize("tang", ["T0", "T1", "T3"])
def test_tham_do_can_nguoi_dung_ngay(monkeypatch, du_lieu, ten, tang):
    so_luot = 0

    def tra(req):
        nonlocal so_luot
        if req.url.path != "/api/auth/check":
            so_luot += 1
        if ten == "muse2api" or (tang != "T0" and so_luot == 1):
            return _phan_hoi_probe(req, ten, "401")
        return _phan_hoi_probe(req, ten, "can_nguoi")

    async def chay():
        mod, khoa = await _nap(ten, monkeypatch, tra)
        if ten == "muse2api":
            mod._them_tai_khoan_nv93("phien-gia", HO_SO, EMAIL)
            dung = {"ok": False, "can_nguoi": True, "ma": "ho_so_dang_mo"}
            cu = {"ok": False, "ma": "cookie_moi_cung_hong"}
            monkeypatch.setattr(mod._bo_lam_moi_cookie, "lam_moi", AsyncMock(
                side_effect=[cu, dung] if tang != "T0" else [dung]))
        td = _trinh_duyet_gia()
        try:
            kq = await mod.khoi_phuc_tu_dong(
                khoa, EMAIL, mat_khau=BiMatTam(MAT_KHAU), trinh_duyet=td,
                nghi_t1_giay=0.001 if tang != "T3" else 0)
            assert not kq.thanh_cong and kq.can_nguoi and kq.tang == tang, kq
            assert so_luot == (1 if tang == "T0" else 2)
            assert td.mo_trang.await_count == (1 if tang == "T3" else 0)
            if tang != "T3":
                td.bam.assert_not_awaited()
        finally:
            await mod.dung()

    asyncio.run(chay())


def test_muse_danh_tinh_theo_cookie_va_ban_ghi_so_huu(monkeypatch, du_lieu):
    async def chay():
        def khong_goi(req):
            pytest.fail(f"Không cần HTTP để tìm danh tính: {req.url.path}")

        mod, khoa = await _nap("muse2api", monkeypatch, khong_goi)
        mod.kho = kho.kho_rieng("muse2api")
        dt, _ = danh_tinh.tao_va_gan(EMAIL, "Giả", "muse2api")
        danh_tinh.cap_nhat_trang_thai(dt["id"], ho_so=HO_SO)
        try:
            assert kp.danh_tinh_cua(mod, khoa) is None
            mod._them_tai_khoan_nv93("phien-gia", HO_SO, "khac@example.com")
            assert kp.danh_tinh_cua(mod, khoa) is None
            mod._them_tai_khoan_nv93("phien-gia", HO_SO, EMAIL)
            assert (kp.danh_tinh_cua(mod, khoa) or {}).get("id") == dt["id"]
            assert (kp.danh_tinh_cua(mod, mod._khoa_tu_hatch_sess("phien-gia")) or {}).get("id") == dt["id"]
            assert kp.danh_tinh_cua(mod, HO_SO) is None
            assert kp.danh_tinh_cua(mod, EMAIL) is None
        finally:
            await mod.dung()

    asyncio.run(chay())


@pytest.mark.parametrize("ten,tang,cach,buoc", [
    *((ten, tang, "email", buoc) for ten in MODULES[:-1] for tang in ("b", "T2")
      for buoc in ("mo_trang", "tin_hieu", "dien")),
    *((ten, "T2", "google", buoc) for ten in MODULES
      for buoc in ("mo_trang", "doc_cookie")),
    ("grok-web", "T2", "google", "probe_http"),
])
def test_timeout_truoc_submit_khong_dot_budget(monkeypatch, du_lieu, ten, tang, cach, buoc):
    def tra(req):
        if buoc == "probe_http" and req.url.path == "/":
            raise httpx.ReadTimeout("het-gio-gia", request=req)
        return _phan_hoi_probe(req, ten, "401")

    async def chay():
        mod, khoa = await _nap(ten, monkeypatch, tra)
        if ten == "grok-web" and cach == "google":
            module = importlib.import_module("modules.grok-web.module")
            monkeypatch.setattr(module, "GrokWebClient", partial(
                module.GrokWebClient, transport=httpx.MockTransport(tra)))
        if ten == "muse2api":
            mod._them_tai_khoan_nv93("phien-gia", HO_SO, EMAIL)
            monkeypatch.setattr(mod._bo_lam_moi_cookie, "lam_moi", AsyncMock(
                return_value={"ok": False, "ma": "cookie_moi_cung_hong"}))
        else:
            # ID kho cũ không phải khóa phiên, nhưng vẫn vào đăng nhập T2.
            khoa = "id-kho-gia"
        td = _trinh_duyet_gia()
        if buoc == "probe_http":
            td.tin_hieu.return_value = set()
        else:
            getattr(td, buoc).side_effect = TimeoutError
        mk = BiMatTam(MAT_KHAU)
        try:
            if tang == "b":
                kq = await mod.dang_nhap_tu_dong(kp.TaiKhoanCanKhoiPhuc(khoa, EMAIL, mk), td)
            else:
                kq = await mod.khoi_phuc_tu_dong(khoa, EMAIL, mat_khau=mk,
                                                trinh_duyet=td, cach_dang_nhap=(
                                                    cach if cach == "google" else None))
            assert not kq.thanh_cong and not kq.can_nguoi and kq.tang == tang, kq
            td.bam.assert_not_awaited()
            assert mk.da_xoa()
            assert kp.ghi_ket_qua_dang_nhap(ten, khoa, kq) == 0, kq
            assert kq.nguon_loi in ("mang", "dich_vu_phu")
        finally:
            await mod.dung()

    asyncio.run(chay())
