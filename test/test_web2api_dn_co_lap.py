"""Snapshot/restore khóa đăng nhập giữa test, giữ nguyên gate trong một test."""

import asyncio
import time

import pytest

from conftest import _chup_trang_thai_toan_cuc, _khoi_phuc_trang_thai_toan_cuc
from app import khoa_dang_nhap_serial as kg


@pytest.mark.parametrize("dang_giu", [False, True], ids=["mac_dinh", "co_hold"])
def test_snapshot_khoi_phuc_du_bon_bien(monkeypatch, dang_giu):
    khoa_cu = asyncio.Lock() if dang_giu else None
    lan_xong_cu = 12.5 if dang_giu else 0.0
    giu_den_cu = time.time() + 3600 if dang_giu else 0.0
    chu_cu = "chu-gia-ban-dau" if dang_giu else ""
    monkeypatch.setattr(kg, "_khoa_serial", khoa_cu)
    monkeypatch.setattr(kg, "_lan_xong_cuoi", lan_xong_cu)
    monkeypatch.setattr(kg, "_giu_den", giu_den_cu)
    monkeypatch.setattr(kg, "_giu_chu", chu_cu)
    ban_chup = _chup_trang_thai_toan_cuc()

    kg._khoa_serial = asyncio.Lock()
    kg._lan_xong_cuoi = 99.5
    kg.dat_giu_captcha("chu-gia-thay-doi")
    _khoi_phuc_trang_thai_toan_cuc(ban_chup)

    assert kg._khoa_serial is khoa_cu
    assert kg._lan_xong_cuoi == lan_xong_cu
    assert kg._giu_den == giu_den_cu
    assert kg._giu_chu == chu_cu


def test_snapshot_hold_van_chan_cac_luot_trong_cung_test(monkeypatch):
    monkeypatch.setenv("WEB2API_KHOA_DANG_NHAP_GIAN_CACH_GIAY", "0")
    kg.dat_giu_captcha("chu-gia-ban-dau")
    giu_den_cu = kg._giu_den
    ban_chup = _chup_trang_thai_toan_cuc()
    kg.dat_giu_captcha("chu-gia-khac")
    _khoi_phuc_trang_thai_toan_cuc(ban_chup)

    async def kich_ban():
        for _ in range(2):
            with pytest.raises(kg.BiGiuTrangThai):
                async with kg.phien_dang_nhap("chu-gia-khac"):
                    pass
            assert kg.dang_giu()
            assert kg._giu_den == giu_den_cu
            async with kg.phien_dang_nhap("chu-gia-ban-dau"):
                assert kg._giu_chu == "chu-gia-ban-dau"
            assert kg.dang_giu()
            assert kg._giu_den == giu_den_cu

    asyncio.run(kich_ban())
