"""G3: chốt/ngân sách bền dùng chung qua engine, JWT, MCP và kho tài khoản."""

import asyncio
import importlib.util
import itertools
import sys
from pathlib import Path
from types import SimpleNamespace

import pytest

from app import cong_mcp_cong_cu as mcp, danh_tinh, kho, kho_tai_khoan as ktk
from app import khoi_phuc_phien as kp
from app.tai_khoan_hang_loat import BiMatTam
from test_web2api_nv207_lam_moi_jwt import (
    _gan_dich_vu_gia, _gan_tai_khoan, _jwt_gia, _khoa_cua,
    mod as jwt_mod,
)
from test_web2api_nv88_api import QT, moi_truong as nv88_api
from test_web2api_f5_trang_thai import _backup_tho

EMAIL = "ban-gia-chot@example.com"
HO_SO = "abcdef0123456789"
MODULE = "nguon-gia-chot"


class ModuleGia:
    manifest = {"id": MODULE}

    def __init__(self, dt_id):
        self.dt_id = dt_id
        self.submit = []
        self.ket_qua = kp.KetQuaKhoiPhuc(False, ma_trang_thai=401)

    def danh_tinh_id_cua(self, khoa):
        return self.dt_id if khoa in ("phien-cu", "phien-moi") else None

    def khoa_tai_khoan(self):
        return ["phien-cu", "phien-moi", "du-phong"]

    async def lam_moi_phien(self, khoa):
        return kp.KetQuaKhoiPhuc(False, ma_trang_thai=401)

    def mat_khau_da_luu(self, khoa):
        return BiMatTam("mat khau gia chot")

    async def dang_nhap_tu_dong(self, tk, td):
        self.submit.append("engine")
        return self.ket_qua

    def tai_khoan_ke(self, khoa):
        return "du-phong"

    async def khoi_phuc_tu_dong(self, khoa, email, nghi_t1_giay=0.0):
        self.submit.append("mcp")
        return self.ket_qua

    async def dang_nhap(self, dong):
        self.submit.append("kho")
        return self.ket_qua


@pytest.fixture
def moi_truong(tmp_path, monkeypatch):
    monkeypatch.setenv("WEB2API_DATA", str(tmp_path / "data"))
    monkeypatch.setenv("WEB2API_DANG_NHAP_GIAN_CACH_GIAY", "0")
    monkeypatch.setattr(kp, "mo_novnc_mac_dinh", lambda *_: None)
    dt, _ = danh_tinh.tao_va_gan(EMAIL, "Tài khoản giả", MODULE)
    danh_tinh.cap_nhat_trang_thai(dt["id"], ho_so=HO_SO)
    tk = ktk.luu_tai_khoan(EMAIL, "mat khau gia chot", module_id=MODULE,
                           ho_so=HO_SO)
    return ModuleGia(dt["id"]), tk


async def engine(mod, khoa="phien-cu", **kw):
    return await kp.khoi_phuc(mod, kp.TaiKhoanCanKhoiPhuc(khoa), **kw)


async def caller(ten, mod, tk):
    if ten == "engine":
        return await engine(mod, "phien-moi")
    if ten == "mcp":
        return await mcp._thu_khoi_phuc_module(
            SimpleNamespace(dang_chay={MODULE: mod}), tk["id"], MODULE)
    return await ktk.thu_dang_nhap_lai(
        module=mod, module_id=MODULE, dinh_danh=EMAIL)


def test_doi_khoa_giu_hai_loi_va_chot_sau_reload(moi_truong, monkeypatch):
    mod, _ = moi_truong
    asyncio.run(engine(mod))
    asyncio.run(engine(mod, "phien-moi"))
    assert mod.submit == ["engine", "engine"]
    assert kp.lay_trang_thai(MODULE, "phien-cu")["hong_b_lien_tiep"] == 2
    assert kp.ly_do_dung(MODULE, "phien-moi") == "ngung_sau_hai_loi"
    # Nạp một thể hiện engine mới, không dùng registry/liên kết trong RAM cũ.
    spec = importlib.util.spec_from_file_location(
        "dn_chot_reload", Path(kp.__file__))
    moi = importlib.util.module_from_spec(spec)
    monkeypatch.setitem(sys.modules, spec.name, moi)
    spec.loader.exec_module(moi)
    assert moi.ly_do_dung(MODULE, "phien-moi") == "ngung_sau_hai_loi"
    kp.dat_can_nguoi(MODULE, "phien-cu")
    assert moi.lay_trang_thai(MODULE, "phien-moi")["can_nguoi"]
    kp.xoa_can_nguoi(MODULE, "phien-moi")
    assert moi.ly_do_dung(MODULE, "phien-cu") is None


@pytest.mark.parametrize("ten", ["engine", "mcp", "kho"])
def test_can_nguoi_chan_xuyen_caller(moi_truong, ten):
    mod, tk = moi_truong
    # Liên kết được xác nhận bằng module trong lần kiểm phiên đầu tiên.
    asyncio.run(engine(mod))
    kp.dat_can_nguoi(MODULE, "phien-cu")
    truoc = list(mod.submit)
    kq = asyncio.run(caller(ten, mod, tk))
    assert mod.submit == truoc, kq
    assert kp.lay_trang_thai(MODULE, "phien-cu")["can_nguoi"]


def test_mcp_executor_khac_chu_ton_trong_chot_can_nguoi(moi_truong):
    mod, tk = moi_truong
    kp.dat_can_nguoi(MODULE, tk["id"])
    executor = "executor-gia-khac-chu"

    kq = asyncio.run(mcp._thu_khoi_phuc_module(
        SimpleNamespace(dang_chay={executor: mod}), tk["id"], executor))

    assert kq["can_nguoi"] is True
    assert mod.submit == []
    assert kp.lay_trang_thai(MODULE, tk["id"])["can_nguoi"] is True


def test_mcp_executor_khac_chu_ton_trong_budget_chu(moi_truong):
    mod, tk = moi_truong
    kp.ghi_ket_qua_dang_nhap(
        MODULE, tk["id"], kp.KetQuaKhoiPhuc(False, ma_trang_thai=401))
    executor = "executor-gia-khac-chu"

    kq = asyncio.run(mcp._thu_khoi_phuc_module(
        SimpleNamespace(dang_chay={executor: mod, MODULE: mod}), tk["id"], executor))

    assert kq["thanh_cong"] is False
    assert mod.submit == ["mcp"]
    assert kp.lay_trang_thai(MODULE, tk["id"])["hong_b_lien_tiep"] == 2
    asyncio.run(engine(mod, "phien-cu"))
    assert mod.submit == ["mcp"]


def test_jwt_doi_khoa_khong_vuot_chot(jwt_mod):
    import time

    _gan_tai_khoan(jwt_mod, _jwt_gia(exp=int(time.time()) + 100))
    khoa_cu = _khoa_cua(jwt_mod)
    # Engine xác nhận quan hệ khóa cũ trước khi phiên được thay bên ngoài.
    async def con_song(khoa):
        return kp.KetQuaKhoiPhuc(True)
    jwt_mod.lam_moi_phien = con_song
    asyncio.run(engine(jwt_mod, khoa_cu))
    kp.dat_can_nguoi("chatgpt-web", khoa_cu)
    _gan_tai_khoan(jwt_mod, _jwt_gia(exp=int(time.time()) + 200))
    dv = _gan_dich_vu_gia(jwt_mod)
    kq = asyncio.run(jwt_mod.lam_moi_jwt(_khoa_cua(jwt_mod)))
    assert kq["ma"] == "can_nguoi", kq
    assert dv.dem_ds == dv.dem_lam_moi == 0
    assert kp.lay_trang_thai("chatgpt-web", khoa_cu)["can_nguoi"]


def test_ngan_sach_hai_submit_cong_don_cac_caller(moi_truong):
    mod, tk = moi_truong
    asyncio.run(engine(mod))
    asyncio.run(caller("kho", mod, tk))
    asyncio.run(caller("mcp", mod, tk))
    asyncio.run(engine(mod, "phien-moi", dinh_ky=True))
    assert mod.submit == ["engine", "kho"]
    assert kp.lay_trang_thai(MODULE, "phien-cu")["hong_b_lien_tiep"] == 2


@pytest.mark.parametrize("thu_tu", list(itertools.permutations(("engine", "mcp", "kho"))))
def test_ngan_sach_khong_phu_thuoc_thu_tu_caller(moi_truong, thu_tu):
    mod, tk = moi_truong
    for ten in thu_tu:
        asyncio.run(caller(ten, mod, tk))
    assert mod.submit == list(thu_tu[:2])


@pytest.mark.parametrize("ma_loi", ["loi_module", ""])
def test_submit_that_bai_chua_ro_khong_duoc_thu_vo_han(moi_truong, ma_loi):
    mod, tk = moi_truong
    mod.ket_qua = kp.KetQuaKhoiPhuc(False, ma_loi=ma_loi)
    for ten in ("mcp", "kho", "engine"):
        asyncio.run(caller(ten, mod, tk))
    assert mod.submit == ["mcp", "kho"]


def test_ngan_sach_cu_duoc_nhap_truoc_caller_khac(moi_truong):
    mod, tk = moi_truong
    ktk._ghi_trang_thai({tk["id"]: {"hong_lien_tiep": 1}})
    asyncio.run(engine(mod))
    asyncio.run(caller("mcp", mod, tk))
    assert mod.submit == ["engine"]
    assert kp.lay_trang_thai(MODULE, "phien-cu")["hong_b_lien_tiep"] == 2
    # Nạp lại liên kết nhiều lần không cộng trùng bộ đếm cũ.
    kp.xoa_can_nguoi(MODULE, "phien-cu")
    asyncio.run(engine(mod))
    assert kp.lay_trang_thai(MODULE, "phien-cu")["hong_b_lien_tiep"] == 1


def test_reload_ban_ghi_khi_dang_submit_khong_mat_budget(moi_truong):
    mod, tk = moi_truong
    asyncio.run(engine(mod))

    async def dang_nhap(dong):
        mod.submit.append("kho")
        du_lieu = ktk._doc()
        du_lieu[tk["id"]]["cap_nhat"] += 1
        ktk._ghi(du_lieu)
        return kp.KetQuaKhoiPhuc(False, ma_trang_thai=401)

    mod.dang_nhap = dang_nhap
    asyncio.run(caller("kho", mod, tk))
    asyncio.run(caller("mcp", mod, tk))
    assert mod.submit == ["engine", "kho"]


@pytest.mark.parametrize("nv88_api", ["khong-tu-lam-moi"], indirect=True)
def test_backup_nhap_that_giu_lien_ket_va_chot(nv88_api):
    mod_id = "provider-gia-nv88"
    mod = nv88_api.app.state.so.dang_chay[mod_id]
    dt, _ = danh_tinh.tao_va_gan(EMAIL, "Giả", mod_id)
    mod.danh_tinh_id_cua = lambda _: dt["id"]
    # Dùng engine thật để tạo alias thay vì tự giả cấu trúc kho mới.
    asyncio.run(engine(mod, "khoa-song"))
    kp.dat_can_nguoi(mod_id, "khoa-song")
    du_lieu = kho.doc_bi_mat("khoi_phuc_phien")
    assert du_lieu[kp._khoa_trang_thai(mod_id, "khoa-song")].get("danh_tinh_id") == dt["id"]
    backup = _backup_tho({"bi_mat/khoi_phuc_phien.json": du_lieu})
    kho.ghi_bi_mat("khoi_phuc_phien", {"phien_ban": 1})
    kiem = nv88_api.post("/api/khoi-phuc", headers=QT, data={"che_do": "kiem"},
                        files={"tep": ("backup.w2a", backup, "application/octet-stream")})
    assert kiem.status_code == 200, kiem.text
    nhap = nv88_api.post("/api/khoi-phuc", headers=QT,
                        data={"che_do": "ap_dung", "sha256": kiem.json()["sha256"]},
                        files={"tep": ("backup.w2a", backup, "application/octet-stream")})
    assert nhap.status_code == 200, nhap.text
    assert kp.ly_do_dung(mod_id, "khoa-song") == "can_nguoi"
    assert kp.ly_do_dung(mod_id, dt["id"]) == "can_nguoi"


@pytest.mark.parametrize("loai", ["vong", "thieu-dich", "sai-kieu"])
def test_normalizer_khong_nhan_alias_sai_va_khong_mat_chot(moi_truong, loai):
    a = kp._khoa_trang_thai(MODULE, "phien-cu")
    b = kp._khoa_trang_thai(MODULE, "phien-moi")
    du_lieu = {"phien_ban": 1, a: {"can_nguoi": True, "danh_tinh_id": "phien-moi"}}
    if loai == "vong":
        du_lieu[b] = {"danh_tinh_id": "phien-cu"}
    elif loai == "sai-kieu":
        du_lieu[a]["danh_tinh_id"] = ["phien-moi"]
    sach = kp.chuan_hoa_kho_trang_thai(du_lieu)
    assert sach[a]["can_nguoi"] is True
    assert "danh_tinh_id" not in sach[a]
    assert kp.chuan_hoa_kho_trang_thai(sach) == sach


@pytest.mark.parametrize("ten", ["engine", "mcp", "kho"])
def test_can_nguoi_tu_caller_dat_chot_chung(moi_truong, ten):
    mod, tk = moi_truong
    mod.ket_qua = kp.KetQuaKhoiPhuc(False, can_nguoi=True)
    asyncio.run(caller(ten, mod, tk))
    truoc = list(mod.submit)
    asyncio.run(engine(mod))
    assert mod.submit == truoc
    assert kp.lay_trang_thai(MODULE, "phien-cu")["can_nguoi"]


@pytest.mark.parametrize("nguon,ma", [("dich_vu_phu", 401), ("mang", None),
                                         ("parser", 200), ("nha_cung_cap", 503)])
def test_ha_tang_khong_dot_ngan_sach(moi_truong, nguon, ma):
    mod, tk = moi_truong
    mod.ket_qua = kp.KetQuaKhoiPhuc(False, ma_trang_thai=ma, nguon_loi=nguon)
    for ten in ("engine", "mcp", "kho"):
        asyncio.run(caller(ten, mod, tk))
    assert kp.lay_trang_thai(MODULE, "phien-moi")["hong_b_lien_tiep"] == 0


@pytest.mark.parametrize("ten", ["engine", "mcp", "kho"])
def test_dong_thoi_cung_identity_chi_mot_luot(moi_truong, ten):
    mod, tk = moi_truong

    async def chay():
        da_vao, giu = asyncio.Event(), asyncio.Event()

        async def dang_nhap(tk, td):
            mod.submit.append("engine")
            da_vao.set()
            await giu.wait()
            return kp.KetQuaKhoiPhuc(True)

        mod.dang_nhap_tu_dong = dang_nhap
        task = asyncio.create_task(engine(mod))
        await da_vao.wait()
        try:
            await caller(ten, mod, tk)
            assert mod.submit == ["engine"]
        finally:
            giu.set()
            await task

    asyncio.run(chay())


def test_jwt_chung_singleflight_voi_engine(jwt_mod):
    import time

    _gan_tai_khoan(jwt_mod, _jwt_gia(exp=int(time.time()) + 100))
    khoa = _khoa_cua(jwt_mod)
    dv = _gan_dich_vu_gia(jwt_mod)

    async def chay():
        da_vao, giu = asyncio.Event(), asyncio.Event()

        async def kiem(khoa):
            da_vao.set()
            await giu.wait()
            return kp.KetQuaKhoiPhuc(True)

        jwt_mod.lam_moi_phien = kiem
        task = asyncio.create_task(engine(jwt_mod, khoa))
        await da_vao.wait()
        try:
            kq = await jwt_mod.lam_moi_jwt(khoa)
            assert kq["ma"] == "dang_chay", kq
            assert dv.dem_ds == 0
        finally:
            giu.set()
            await task

    asyncio.run(chay())


def test_jwt_doc_phien_thanh_cong_khong_xoa_chot_trong_luc_cho(jwt_mod):
    import time

    _gan_tai_khoan(jwt_mod, _jwt_gia(exp=int(time.time()) + 100))
    khoa = _khoa_cua(jwt_mod)
    kp.gan_danh_tinh("chatgpt-web", khoa, module=jwt_mod)
    kp._cap_nhat("chatgpt-web", khoa, hong_b_lien_tiep=1)
    token_moi = _jwt_gia(exp=int(time.time()) + 864000)
    dv = _gan_dich_vu_gia(jwt_mod, token_moi=token_moi)

    async def doc_phien(ho_so):
        kp.dat_can_nguoi("chatgpt-web", khoa)
        return {"ok": True, "access_token": token_moi}

    dv.lam_moi_jwt = doc_phien
    kq = asyncio.run(jwt_mod.lam_moi_jwt(khoa))
    assert kq["ma"] == "da_lam_moi", kq
    assert kq["khoa_moi"] != khoa
    for k in (khoa, kq["khoa_moi"]):
        tt = kp.lay_trang_thai("chatgpt-web", k)
        assert tt["can_nguoi"] is True
        assert tt["hong_b_lien_tiep"] == 1


@pytest.mark.parametrize("sai", ["email", "ho_so", "module_id"])
def test_khong_bind_ban_ghi_sai_so_huu(moi_truong, sai, monkeypatch):
    mod, tk = moi_truong
    ban_ghi = dict(ktk.tim_theo_id(tk["id"]))
    ban_ghi[ktk.TRUONG_HO_SO if sai == "ho_so" else sai] = {
        "email": "khac@example.com", "ho_so": "fedcba9876543210",
        "module_id": "nguon-khac"}[sai]
    monkeypatch.setattr(ktk, "tim_theo_id", lambda _: ban_ghi)
    monkeypatch.setattr(ktk, "tim_theo_email", lambda *_: ban_ghi)
    asyncio.run(engine(mod))
    kp.dat_can_nguoi(MODULE, "phien-cu")
    asyncio.run(caller("mcp", mod, tk))
    # Không được dùng email đơn lẻ hay hồ sơ không khớp để gắn chốt của người khác.
    assert kp.ly_do_dung(MODULE, tk["id"]) is None


@pytest.mark.parametrize("vi_tri", ["engine", "kho", "tao-controller"])
def test_secret_xoa_khi_cancel(moi_truong, monkeypatch, vi_tri):
    mod, tk = moi_truong
    da_cap = []

    def lay(*_):
        bm = BiMatTam("mat khau gia cancel")
        da_cap.append(bm)
        return bm, None

    async def huy(*args, **kw):
        raise asyncio.CancelledError()

    if vi_tri == "engine":
        bm, _ = lay()
        mod.dang_nhap_tu_dong = huy
        viec = kp.khoi_phuc(mod, kp.TaiKhoanCanKhoiPhuc("phien-cu", mat_khau=bm))
    else:
        monkeypatch.setattr(ktk, "lay_bi_mat_dang_nhap", lay)
        mod.dang_nhap = huy
        if vi_tri == "tao-controller":
            monkeypatch.setattr(kp, "lay_trinh_duyet_cho_tai_khoan", huy)
        viec = ktk.thu_dang_nhap_lai(module=mod, module_id=MODULE,
                                    dinh_danh=EMAIL,
                                    dang_chay={} if vi_tri == "tao-controller" else None)
    with pytest.raises(asyncio.CancelledError):
        asyncio.run(viec)
    assert da_cap and all(bm.da_xoa() for bm in da_cap)
