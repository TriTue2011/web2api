"""Boundary xác nhận nguồn mã tài khoản trong NV88."""

from __future__ import annotations

import asyncio

import pytest

from app import kho, khoi_phuc_phien as kp


def chay(coro):
    return asyncio.run(coro)


class ModuleNguonMa:
    manifest = {"id": "mod-f5-gia"}

    def __init__(self, danh_sach, cap_nhat_sau_hook=False):
        self.danh_sach = danh_sach
        self.cap_nhat_sau_hook = cap_nhat_sau_hook
        self.da_danh_dau = []

    async def lam_moi_phien(self, khoa):
        return kp.KetQuaKhoiPhuc(False, ma_trang_thai=401)

    def khoa_tai_khoan(self):
        if isinstance(self.danh_sach, Exception):
            raise self.danh_sach
        return self.danh_sach

    def tai_khoan_ke(self, khoa):
        if self.cap_nhat_sau_hook:
            self.danh_sach = ["khoa-cu-gia", "khoa-muse-moi"]
        return "khoa-muse-moi"

    def danh_dau_hong(self, khoa, ma_loi):
        self.da_danh_dau.append((khoa, ma_loi))


@pytest.mark.parametrize("tang", ["a", "b"])
@pytest.mark.parametrize("da_co_trong_kho", [False, True])
def test_khoa_moi_chi_xuat_khi_da_dang_ky(du_lieu, tang, da_co_trong_kho):
    khoa_moi = "khoa-moi-gia" if da_co_trong_kho else "bi_mat_gia_123"
    module = ModuleNguonMa(["khoa-cu-gia"])

    async def thanh_cong(*_):
        if da_co_trong_kho:
            module.danh_sach.append(khoa_moi)
        return kp.KetQuaKhoiPhuc(True, khoa_moi=khoa_moi)

    if tang == "a":
        module.lam_moi_phien = thanh_cong
    else:
        module.dang_nhap_tu_dong = thanh_cong

    kq = chay(kp.khoi_phuc(module, kp.TaiKhoanCanKhoiPhuc(
        "khoa-cu-gia", mat_khau=kp.BiMatTam("mat-khau-gia-f5"))))

    assert kq.thanh_cong and kq.tang == tang
    assert kq.sang_dict()["khoa_moi"] == (khoa_moi if da_co_trong_kho else None)


def test_tang_c_chap_nhan_ma_muse_moi_sau_hook(du_lieu):
    mod = ModuleNguonMa(["khoa-cu-gia"], cap_nhat_sau_hook=True)

    kq = chay(kp.khoi_phuc(
        mod, kp.TaiKhoanCanKhoiPhuc("khoa-cu-gia"),
        dung_mat_khau_luu=False))

    assert kq.thanh_cong and kq.tang == "c"
    assert kq.khoa_moi == "khoa-muse-moi"
    assert mod.da_danh_dau == [("khoa-cu-gia", "sai_chung_thuc")]


@pytest.fixture
def du_lieu(tmp_path, monkeypatch):
    monkeypatch.setenv("WEB2API_DATA", str(tmp_path / "data"))
    return tmp_path / "data"


@pytest.mark.parametrize("danh_sach", [
    [],
    ["khoa-cu-gia"],
    {"khoa-cu-gia", "khoa-muse-moi"},
    RuntimeError("danh sach gia bi loi"),
    None,
], ids=["thieu-ma", "ma-khong-con", "sai-kieu", "nem-loi", "thieu-hook"])
def test_tang_c_tu_choi_ma_khong_xac_nhan(du_lieu, danh_sach, caplog):
    mod = ModuleNguonMa(danh_sach)
    if danh_sach is None:
        mod.khoa_tai_khoan = None

    with caplog.at_level("INFO", logger=kp.log.name):
        kq = chay(kp.khoi_phuc(
            mod, kp.TaiKhoanCanKhoiPhuc("khoa-cu-gia"),
            dung_mat_khau_luu=False, mo_novnc=lambda *args: None))

    assert not kq.thanh_cong and kq.tang == "d"
    assert kq.khoa_moi is None and mod.da_danh_dau == []
    for x in (kq.sang_dict(), kho.doc_bi_mat("khoi_phuc_phien"), caplog.text):
        assert "khoa-muse-moi" not in str(x)
