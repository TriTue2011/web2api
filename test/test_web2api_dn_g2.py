"""Kiểm chứng hợp đồng quan sát khôi phục nhiều tầng G2."""

from __future__ import annotations

import asyncio
import json
from pathlib import Path

import pytest

from app import kho, khoi_phuc_phien as kp, nhat_ky, tu_lam_moi as tlm
from app.tai_khoan_hang_loat import BiMatTam
from modules.muse2api import module as muse_module


def chay(coro):
    return asyncio.run(coro)


class ModuleG2:
    manifest = {"id": "module-g2-gia", "tien_to": "g2gia"}

    def __init__(self, ket_qua_a, *, ket_qua_b=None, khoa_ke=None, mat_khau=None):
        self.ket_qua_a = ket_qua_a
        self.ket_qua_b = ket_qua_b
        self.khoa_ke = khoa_ke
        self.mat_khau = mat_khau
        self.da_goi_b = 0

    async def lam_moi_phien(self, _khoa):
        return self.ket_qua_a

    async def dang_nhap_tu_dong(self, _tai_khoan, _trinh_duyet):
        self.da_goi_b += 1
        return self.ket_qua_b or kp.KetQuaKhoiPhuc(False, ma_loi="loi_khong_ro")

    def tai_khoan_ke(self, _khoa):
        return self.khoa_ke

    def mat_khau_da_luu(self, _khoa):
        return BiMatTam(self.mat_khau) if self.mat_khau else None

    def khoa_tai_khoan(self):
        return ["khoa-g2", "khoa-ke-g2"]


@pytest.fixture
def du_lieu(tmp_path, monkeypatch):
    monkeypatch.setenv("WEB2API_DATA", str(tmp_path / "data"))
    return tmp_path / "data"


def _ban_ghi(kq):
    return kq.sang_dict()["tang_chi_tiet"]


def test_g2_http_goc_khong_mat_nguyen_nhan_khi_module_chua_khai():
    kq = kp._chuan_hoa_ket_qua(kp.KetQuaKhoiPhuc(False, ma_trang_thai=401), "a")
    assert kq.nguyen_nhan == "phien_bi_tu_choi"


def test_g2_early_success_co_bon_ban_ghi_va_state_trung_khop(du_lieu):
    mod = ModuleG2(kp.KetQuaKhoiPhuc(
        True, tang="a", nguon_loi="nha_cung_cap", nguyen_nhan="thanh_cong"))

    kq = chay(kp.khoi_phuc(
        mod, kp.TaiKhoanCanKhoiPhuc("khoa-g2"),
        dung_mat_khau_luu=False))
    ban = kq.sang_dict()
    tt = kp.lay_trang_thai("module-g2-gia", "khoa-g2")

    assert kq.thanh_cong and kq.tang == "a"
    assert len(ban["luot_id"]) == 35 and ban["luot_id"].count(".") == 3
    assert [m["tang"] for m in ban["tang_chi_tiet"]] == ["a", "b", "c", "d"]
    assert ban["tang_chi_tiet"][0]["trang_thai"] == "da_chay"
    assert ban["tang_chi_tiet"][0]["ket_qua"] == "thanh_cong"
    assert all(set(("tang", "trang_thai", "ket_qua", "ma_loi",
                    "ma_trang_thai", "nguon_loi", "nguyen_nhan", "luc", "ms"))
               <= set(m) for m in ban["tang_chi_tiet"])
    assert ban["tang_chi_tiet"] == tt["tang_chi_tiet"]
    assert ban["luot_id"] == tt["luot_id"]

    dong = nhat_ky.doc("quan_tri", gioi_han=20)
    dong_g2 = [d for d in dong
               if d.get("them", {}).get("luot_id") == ban["luot_id"]]
    assert len(dong_g2) == 4
    assert {d["them"]["tang"] for d in dong_g2} == {"a", "b", "c", "d"}
    assert all(d["them"]["luot_id"] == ban["luot_id"] for d in dong_g2)
    assert all("khoa-g2" not in json.dumps(d, ensure_ascii=False) for d in dong_g2)


def test_g2_can_nguoi_giu_nguyen_nhan_typed_va_khong_phat_lai_chuoi_module(
        du_lieu, caplog):
    chuoi_khong_tin = "noi-dung-module-khong-duoc-phat-lai"
    mod = ModuleG2(kp.KetQuaKhoiPhuc(
        False, ma_trang_thai=401, ma_loi=chuoi_khong_tin,
        nguon_loi=chuoi_khong_tin, nguyen_nhan=chuoi_khong_tin))

    with caplog.at_level("INFO", logger="web2api"):
        kq = chay(kp.khoi_phuc(
            mod, kp.TaiKhoanCanKhoiPhuc("khoa-g2"),
            dung_mat_khau_luu=False, mo_novnc=lambda *_: None))

    van_ban = json.dumps(kq.sang_dict(), ensure_ascii=False)
    van_ban += json.dumps(kp.lay_trang_thai("module-g2-gia", "khoa-g2"),
                           ensure_ascii=False)
    van_ban += caplog.text
    assert kq.can_nguoi and kq.tang == "d"
    assert [m["tang"] for m in _ban_ghi(kq)] == ["a", "b", "c", "d"]
    assert _ban_ghi(kq)[0]["ma_loi"] == "sai_chung_thuc"
    assert _ban_ghi(kq)[0]["ma_trang_thai"] == 401
    assert _ban_ghi(kq)[0]["nguon_loi"] == "nha_cung_cap"
    assert _ban_ghi(kq)[0]["nguyen_nhan"] == "phien_bi_tu_choi"
    assert _ban_ghi(kq)[1]["trang_thai"] == "bo_qua"
    assert _ban_ghi(kq)[2]["ket_qua"] == "that_bai"
    assert _ban_ghi(kq)[3]["ket_qua"] == "can_nguoi"
    assert chuoi_khong_tin not in van_ban


def test_g2_can_nguoi_o_tang_b_dung_ngay_va_giu_nguyen_nhan(du_lieu):
    mod = ModuleG2(
        kp.KetQuaKhoiPhuc(
            False, tang="a", ma_trang_thai=401,
            nguon_loi="nha_cung_cap", nguyen_nhan="phien_bi_tu_choi"),
        ket_qua_b=kp.KetQuaKhoiPhuc(
            False, tang="b", can_nguoi=True, nguon_loi="dich_vu_phu",
            nguyen_nhan="thu_thach"),
        mat_khau="mat-khau-gia-g2-001")

    kq = chay(kp.khoi_phuc(
        mod, kp.TaiKhoanCanKhoiPhuc("khoa-g2"),
        mo_novnc=lambda *_: None))
    cac = _ban_ghi(kq)

    assert kq.can_nguoi and mod.da_goi_b == 1
    assert [m["ket_qua"] for m in cac] == [
        "that_bai", "can_nguoi", "bo_qua", "can_nguoi"]
    assert cac[1]["nguon_loi"] == "dich_vu_phu"
    assert cac[1]["nguyen_nhan"] == "thu_thach"
    assert cac[2]["nguyen_nhan"] == "can_nguoi"
    assert cac[3]["nguyen_nhan"] == "can_nguoi"


def test_g2_can_nguoi_o_tang_a_bo_qua_b_va_c(du_lieu):
    mod = ModuleG2(kp.KetQuaKhoiPhuc(
        False, tang="a", can_nguoi=True, nguon_loi="nha_cung_cap",
        nguyen_nhan="thu_thach"),
        ket_qua_b=kp.KetQuaKhoiPhuc(True, tang="b"),
        mat_khau="mat-khau-gia-g2-002")

    kq = chay(kp.khoi_phuc(
        mod, kp.TaiKhoanCanKhoiPhuc("khoa-g2"),
        mo_novnc=lambda *_: None))

    assert kq.can_nguoi and mod.da_goi_b == 0
    assert [m["ket_qua"] for m in _ban_ghi(kq)] == [
        "can_nguoi", "bo_qua", "bo_qua", "can_nguoi"]
    assert _ban_ghi(kq)[0]["nguon_loi"] == "nha_cung_cap"
    assert _ban_ghi(kq)[0]["nguyen_nhan"] == "thu_thach"


def test_g2_controller_mat_ket_noi_duoc_ghi_la_bo_qua(du_lieu, monkeypatch, caplog):
    class TrinhDuyetMatKetNoi:
        async def gianh(self):
            raise RuntimeError("chuoi module khong duoc ghi")

        async def dong(self):
            return None

    mod = ModuleG2(
        kp.KetQuaKhoiPhuc(False, tang="a", ma_trang_thai=401),
        mat_khau="mat-khau-gia-g2-003")
    monkeypatch.setattr(kp, "lay_trinh_duyet_that",
                        lambda *_: TrinhDuyetMatKetNoi())

    with caplog.at_level("INFO", logger="web2api"):
        kq = chay(kp.khoi_phuc(
            mod, kp.TaiKhoanCanKhoiPhuc("khoa-g2"), dang_chay={},
            mo_novnc=lambda *_: None))
    ban = _ban_ghi(kq)

    assert mod.da_goi_b == 0 and kq.can_nguoi
    assert [m["tang"] for m in ban] == ["a", "b", "c", "d"]
    assert ban[1]["trang_thai"] == "bo_qua"
    assert ban[1]["nguon_loi"] == "dich_vu_phu"
    assert ban[1]["nguyen_nhan"] == "khong_the_kiem_tra"
    assert "chuoi module khong duoc ghi" not in json.dumps(ban, ensure_ascii=False)
    assert "chuoi module khong duoc ghi" not in caplog.text
    assert "chuoi module khong duoc ghi" not in kp.lay_trang_thai(
        "module-g2-gia", "khoa-g2")["huong_dan"]


def test_g2_chuyen_tai_khoan_ke_co_bon_ban_ghi(du_lieu):
    mod = ModuleG2(
        kp.KetQuaKhoiPhuc(False, tang="a", ma_trang_thai=401),
        khoa_ke="khoa-ke-g2")

    kq = chay(kp.khoi_phuc(
        mod, kp.TaiKhoanCanKhoiPhuc("khoa-g2"),
        dung_mat_khau_luu=False))

    assert kq.thanh_cong and kq.tang == "c"
    assert [m["ket_qua"] for m in _ban_ghi(kq)] == [
        "that_bai", "bo_qua", "thanh_cong", "bo_qua"]
    assert _ban_ghi(kq)[2]["nguyen_nhan"] == "thanh_cong"


def test_g2_trang_thai_nhap_tu_backup_chi_nhan_ma_typed(du_lieu):
    ma_tai_khoan = "module-g2-gia\x00khoa-g2"
    kho.ghi_bi_mat("khoi_phuc_phien", {
        "phien_ban": 1,
        ma_tai_khoan: {
            "can_nguoi": True,
            "luot_id": "12345678.12345678.12345678.12345678",
            "tang_chi_tiet": [{
                "tang": "a", "trang_thai": "da_chay", "ket_qua": "that_bai",
                "ma_loi": "bi_mat_gia_khong_duoc_tra",
                "ma_trang_thai": 401, "nguon_loi": "chuoi-module-doc-hai",
                "nguyen_nhan": "chuoi-module-doc-hai",
                "luc": "2026-11-21T02:00:00.000Z", "ms": 7,
            }],
        },
    })

    tt = kp.lay_trang_thai("module-g2-gia", "khoa-g2")
    ban = tt["tang_chi_tiet"][0]

    assert tt["luot_id"] == "12345678.12345678.12345678.12345678"
    assert ban["ma_loi"] == "loi_khong_ro"
    assert ban["nguon_loi"] == ban["nguyen_nhan"] == "khong_xac_dinh"
    assert "chuoi-module-doc-hai" not in json.dumps(tt, ensure_ascii=False)
    assert "bi_mat_gia_khong_duoc_tra" not in json.dumps(tt, ensure_ascii=False)


def test_g3_can_nguoi_chan_duong_thu_them_va_giu_nhat_ky(
        du_lieu, monkeypatch):
    email_gia = "nguoi-gia-g2@example.invalid"
    monkeypatch.setattr("app.kho_tai_khoan.email_cua_phien",
                        lambda _module, _khoa: email_gia)
    da_thu = []

    async def thu_them(**kw):
        da_thu.append(kw)
        return {"thu": False, "ly_do": "gian_cach"}

    monkeypatch.setattr("app.kho_tai_khoan.thu_dang_nhap_lai", thu_them)
    mod = ModuleG2(kp.KetQuaKhoiPhuc(False, tang="a", ma_trang_thai=401))

    chay(tlm._chay_khoi_phuc(mod, "module-g2-gia", "khoa-g2", ""))

    dong = nhat_ky.doc("quan_tri", gioi_han=30)
    luot_id = kp.lay_trang_thai("module-g2-gia", "khoa-g2")["luot_id"]
    cac_tang = [d for d in dong if d.get("them", {}).get("luot_id") == luot_id
                and d.get("them", {}).get("tang") in {"a", "b", "c", "d"}]
    assert {d["them"]["tang"] for d in cac_tang} == {"a", "b", "c", "d"}
    assert da_thu == []
    assert email_gia not in json.dumps(dong, ensure_ascii=False)


def test_g2_muse_lam_moi_cookie_giu_ly_do_chuan_khong_doi_thanh_het_han(
        du_lieu, monkeypatch):
    manifest = json.loads((Path(__file__).resolve().parents[1] /
                           "modules/muse2api/manifest.json").read_text(encoding="utf-8"))
    mod = muse_module.Module(manifest)
    mod.nap({"cookies": ["hatch_sess=g2-cookie-gia"]})
    khoa = mod.khoa_tai_khoan()[0]

    monkeypatch.setattr(muse_module.Module, "_kiem_cookie",
                        staticmethod(lambda _cookie: (False, None, True)))

    async def lam_moi_cookie(_khoa):
        return {"ok": False, "ma": "khong_co_ho_so_gan"}

    monkeypatch.setattr(mod._bo_lam_moi_cookie, "lam_moi", lam_moi_cookie)
    kq = chay(mod.lam_moi_phien(khoa))

    assert not kq.thanh_cong and not kq.can_nguoi
    assert kq.nguon_loi == "cau_hinh"
    assert kq.nguyen_nhan == "anh_xa_thieu"

    engine = chay(kp.khoi_phuc(
        mod, kp.TaiKhoanCanKhoiPhuc(khoa), dung_mat_khau_luu=False,
        mo_novnc=lambda *_: None))
    record_a = _ban_ghi(engine)[0]
    assert record_a["ma_loi"] == "loi_khong_ro"
    assert record_a["nguon_loi"] == "cau_hinh"
    assert record_a["nguyen_nhan"] == "anh_xa_thieu"
    assert "het_han" not in json.dumps(engine.sang_dict(), ensure_ascii=False)
