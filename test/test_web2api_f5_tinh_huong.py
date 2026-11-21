"""NV F5-2: tín hiệu hành động có cấu trúc qua engine, API và vòng nền."""

from __future__ import annotations

import asyncio
import json
from pathlib import Path

import pytest

from app import kho, khoi_phuc_phien as kp, tu_lam_moi as tlm
from modules.muse2api import module as muse_module
from test_web2api_nv88_api import MODULE_ID, QT, TOKEN_GIA, moi_truong

COOKIE_GIA = "hatch_sess=sess-gia-f5; hatch_gw=gw-gia-f5"
HO_SO_GIA = "a1b2c3d4e5f6a7b8c9d0"


def chay(coro):
    return asyncio.run(coro)


class DichVuTrinhDuyetGia:
    def __init__(self, ho_so_ds):
        self.ho_so_ds = ho_so_ds
        self.so_lan_ds = 0

    async def trinh_duyet_ds(self):
        self.so_lan_ds += 1
        return [dict(muc) for muc in self.ho_so_ds]

    async def trinh_duyet_cookie(self, ho_so, mien):
        raise AssertionError("không được đọc cookie khi hồ sơ mở hoặc mất")


def _muse_gia(monkeypatch, *, ho_so_ds):
    monkeypatch.setattr(
        muse_module.Module, "_kiem_cookie",
        staticmethod(lambda _cookie: (False, "cookie giả hết hạn", True)))
    manifest = json.loads((Path(__file__).resolve().parents[1] /
                           "modules/muse2api/manifest.json").read_text(encoding="utf-8"))
    module = muse_module.Module(manifest)
    module.kho = kho.kho_rieng("muse2api")
    sess = "sess-gia-f5"
    khoa_nv93 = module._khoa_tu_hatch_sess(sess)
    module.kho.luu("tai_khoan_nv93", {"ban_ghi": {khoa_nv93: {
        "khoa": khoa_nv93, "email": "nguoi-gia@example.com",
        "ho_so": HO_SO_GIA, "goi": "khong_ro",
        "trang_thai": "hoat_dong", "lan_dung_cuoi": None,
    }}})
    module.nap({"cookies": [COOKIE_GIA]})
    dich_vu = DichVuTrinhDuyetGia(ho_so_ds)
    module._bo_lam_moi_cookie._tao_client_dich_vu = lambda: dich_vu
    module.manifest = {**module.manifest, "id": MODULE_ID}
    return module, module.khoa_tai_khoan()[0], dich_vu


@pytest.mark.parametrize(("tinh_huong", "ho_so_ds", "cum_huong_dan"), [
    ("ho_so_dang_mo", [{"ho_so": HO_SO_GIA, "dang_mo": True}],
     "đóng hồ sơ (giữ phiên) rồi thử lại"),
    ("ho_so_khong_con", [], "tái dùng hồ sơ hoặc đăng nhập lại"),
])
def test_muse_engine_post_get_va_cache_giu_huong_dan(
        moi_truong, monkeypatch, tinh_huong, ho_so_ds, cum_huong_dan):
    module, khoa, dich_vu = _muse_gia(monkeypatch, ho_so_ds=ho_so_ds)
    monkeypatch.setitem(moi_truong.app.state.so.dang_chay, MODULE_ID, module)
    than = {"module_id": MODULE_ID, "khoa": khoa}

    post = moi_truong.post("/api/tai-khoan/khoi-phuc", headers=QT, json=than)
    get = moi_truong.get("/api/tai-khoan/khoi-phuc/trang-thai", headers=QT,
                         params=than)
    assert post.status_code == get.status_code == 200
    assert post.json()["tinh_huong"] == get.json()["tinh_huong"] == tinh_huong
    assert cum_huong_dan in post.json()["huong_dan"].lower()
    assert cum_huong_dan in get.json()["huong_dan"].lower()
    from app import kho as kho_core
    luu = kho_core.doc_bi_mat("khoi_phuc_phien")
    luu[f"{MODULE_ID}\x00{khoa}"]["huong_dan"] = TOKEN_GIA
    kho_core.ghi_bi_mat("khoi_phuc_phien", luu)
    get_sau_doc_luu = moi_truong.get(
        "/api/tai-khoan/khoi-phuc/trang-thai", headers=QT, params=than)
    assert get_sau_doc_luu.json()["tinh_huong"] == tinh_huong
    assert cum_huong_dan in get_sau_doc_luu.json()["huong_dan"].lower()
    assert TOKEN_GIA not in get_sau_doc_luu.text

    # Lượt sau được trả từ cache/cooldown nội bộ; mã không bị mất khi qua engine.
    so_lan_dich_vu = dich_vu.so_lan_ds
    post_cache = moi_truong.post("/api/tai-khoan/khoi-phuc", headers=QT,
                                 json=than)
    get_cache = moi_truong.get("/api/tai-khoan/khoi-phuc/trang-thai",
                               headers=QT, params=than)
    assert post_cache.status_code == get_cache.status_code == 200
    assert post_cache.json()["tinh_huong"] == get_cache.json()["tinh_huong"] == tinh_huong
    assert cum_huong_dan in post_cache.json()["huong_dan"].lower()
    assert dich_vu.so_lan_ds == so_lan_dich_vu

    xoa = moi_truong.post("/api/tai-khoan/khoi-phuc/xoa-can-nguoi",
                          headers=QT, json=than)
    get_sau_xoa = moi_truong.get("/api/tai-khoan/khoi-phuc/trang-thai",
                                 headers=QT, params=than)
    assert xoa.status_code == get_sau_xoa.status_code == 200
    assert get_sau_xoa.json()["tinh_huong"] is None
    assert cum_huong_dan not in get_sau_xoa.json()["huong_dan"].lower()


@pytest.mark.parametrize("tinh_huong", ["ho_so_dang_mo", "ho_so_khong_con"])
def test_vong_nen_giu_ma_tinh_huong_trong_trang_thai(
        tmp_path, monkeypatch, tinh_huong):
    monkeypatch.setenv("WEB2API_DATA", str(tmp_path / "data"))
    monkeypatch.setattr(tlm, "_lan_kiem", {})
    muc = ([{"ho_so": HO_SO_GIA, "dang_mo": True}]
           if tinh_huong == "ho_so_dang_mo" else [])
    module, khoa, _dich_vu = _muse_gia(monkeypatch, ho_so_ds=muc)
    vong = tlm.VongTuLamMoi(module, MODULE_ID)

    assert chay(vong._kiem_mot_tai_khoan(khoa))
    tt = kp.lay_trang_thai(MODULE_ID, khoa)
    assert tt["tinh_huong"] == tinh_huong
    if tinh_huong == "ho_so_dang_mo":
        assert "đóng hồ sơ (giữ phiên) rồi thử lại" in tt["huong_dan"].lower()
    else:
        assert "tái dùng hồ sơ hoặc đăng nhập lại" in tt["huong_dan"].lower()


@pytest.mark.parametrize("ma_la", [
    TOKEN_GIA, ["ho_so_dang_mo"], {"tinh_huong": "ho_so_khong_con"},
])
def test_ma_tinh_huong_la_va_hinh_khong_phat_lai(
        tmp_path, monkeypatch, caplog, ma_la):
    monkeypatch.setenv("WEB2API_DATA", str(tmp_path / "data"))

    class ModuleGia:
        manifest = {"id": "module-gia-f5", "tien_to": "modulegiaf5"}

        async def lam_moi_phien(self, _khoa):
            return kp.KetQuaKhoiPhuc(
                False, can_nguoi=True, tinh_huong=ma_la,
                huong_dan=TOKEN_GIA)

    kq = chay(kp.khoi_phuc(
        ModuleGia(), kp.TaiKhoanCanKhoiPhuc("khoa-gia"),
        mo_novnc=lambda *_: None))
    tt = kp.lay_trang_thai("module-gia-f5", "khoa-gia")
    assert kq.tinh_huong is None and tt["tinh_huong"] is None
    assert TOKEN_GIA not in json.dumps(kq.sang_dict(), ensure_ascii=False)
    assert TOKEN_GIA not in json.dumps(tt, ensure_ascii=False)
    assert TOKEN_GIA not in caplog.text
    assert kp.KetQuaKhoiPhuc(
        False, None, "", None, False, "", None, None, [], {}, {}).tinh_huong is None


def test_module_khong_gui_ma_nhan_huong_dan_chung(tmp_path, monkeypatch):
    monkeypatch.setenv("WEB2API_DATA", str(tmp_path / "data"))

    class ModuleGia:
        manifest = {"id": "module-gia-chung", "tien_to": "modulegiachung"}

        async def lam_moi_phien(self, _khoa):
            return kp.KetQuaKhoiPhuc(False, can_nguoi=True)

    kq = chay(kp.khoi_phuc(
        ModuleGia(), kp.TaiKhoanCanKhoiPhuc("khoa-gia"),
        mo_novnc=lambda *_: None))
    assert kq.tinh_huong is None
    assert "mở noVNC" in kq.huong_dan


@pytest.mark.parametrize("tang", ["a", "b"])
def test_engine_chuyen_ma_tu_tang_a_hoac_b(tmp_path, monkeypatch, tang):
    monkeypatch.setenv("WEB2API_DATA", str(tmp_path / "data"))

    class ModuleGia:
        manifest = {"id": "module-gia-tang", "tien_to": "modulegiatang"}

        async def lam_moi_phien(self, _khoa):
            if tang == "a":
                return kp.KetQuaKhoiPhuc(
                    False, can_nguoi=True, tinh_huong="ho_so_dang_mo")
            return kp.KetQuaKhoiPhuc(False)

        async def dang_nhap_tu_dong(self, _tai_khoan, _trinh_duyet):
            return kp.KetQuaKhoiPhuc(
                False, can_nguoi=True, tinh_huong="ho_so_dang_mo")

    kq = chay(kp.khoi_phuc(
        ModuleGia(), kp.TaiKhoanCanKhoiPhuc(
            "khoa-gia", mat_khau=kp.BiMatTam("mat-khau-gia-f5")),
        mo_novnc=lambda *_: None))
    assert kq.tinh_huong == "ho_so_dang_mo"
    assert "đóng hồ sơ (giữ phiên) rồi thử lại" in kq.huong_dan.lower()


def test_t2_chuyen_ma_tinh_huong_vao_trang_thai(tmp_path, monkeypatch):
    monkeypatch.setenv("WEB2API_DATA", str(tmp_path / "data"))
    monkeypatch.setattr(kp, "T1_NGHI_GIAY", 0)
    monkeypatch.setattr(kp, "_qua_debounce", lambda *_: False)
    monkeypatch.setattr(kp, "_ghi_debounce", lambda *_: None)

    class ModuleGia:
        manifest = {"id": "module-gia-t2", "tien_to": "modulegiat2"}

        async def dang_nhap_tu_dong(self, _tai_khoan, _trinh_duyet):
            return kp.KetQuaKhoiPhuc(
                False, can_nguoi=True, tinh_huong="ho_so_khong_con")

    kq = chay(kp.khoi_phuc_theo_tang_c2a(
        ModuleGia(), kp.TaiKhoanCanKhoiPhuc("khoa-gia"),
        kiem_phien=lambda: asyncio.sleep(0, result="mat"),
        mo_novnc=lambda *_: None))
    tt = kp.lay_trang_thai("module-gia-t2", "khoa-gia")
    assert kq.tinh_huong == tt["tinh_huong"] == "ho_so_khong_con"
    assert "tái dùng hồ sơ hoặc đăng nhập lại" in tt["huong_dan"].lower()


def test_tinh_huong_duoc_chuan_hoa_khi_nhap_backup():
    khoa_tt = "module-gia\x00khoa-gia"
    kho = kp.chuan_hoa_kho_trang_thai({
        "phien_ban": 1,
        khoa_tt: {"can_nguoi": True, "tinh_huong": "ho_so_dang_mo",
                  "huong_dan": TOKEN_GIA},
    })
    assert kho[khoa_tt]["tinh_huong"] == "ho_so_dang_mo"
    assert "huong_dan" not in kho[khoa_tt]
    assert TOKEN_GIA not in json.dumps(kho, ensure_ascii=False)


@pytest.mark.parametrize("duong", ["engine", "kho"])
def test_t2_tinh_huong_dong_ho_so_uu_tien_huong_dan_xac_minh(
        tmp_path, monkeypatch, duong):
    monkeypatch.setenv("WEB2API_DATA", str(tmp_path / "data"))
    module_id, khoa = "module-gia-t2", "khoa-gia"
    if duong == "engine":
        kq = chay(kp._vao_can_nguoi(
            module_id, khoa, kp.MA_CAN_NGUOI, t2_xac_minh=True,
            tinh_huong="ho_so_dang_mo",
            mo_novnc=lambda *_: pytest.fail("hồ sơ đang mở cần đóng")))
        assert kq.tinh_huong == "ho_so_dang_mo"
        assert "đóng hồ sơ (giữ phiên) rồi thử lại" in kq.huong_dan.lower()
        assert "mở novnc" not in kq.huong_dan.lower()
    else:
        kho.ghi_bi_mat("khoi_phuc_phien", {
            "phien_ban": 1,
            f"{module_id}\x00{khoa}": {
                "can_nguoi": True, "ma_ly_do": kp.MA_CAN_NGUOI,
                "tinh_huong": "ho_so_dang_mo", "t2_xac_minh": True,
                "t2_da_thu": ["T2-dang-nhap-lai", TOKEN_GIA],
                "huong_dan": TOKEN_GIA, "ly_do": TOKEN_GIA,
            },
        })
    tt = kp.lay_trang_thai(module_id, khoa)
    assert tt["tinh_huong"] == "ho_so_dang_mo"
    assert "đóng hồ sơ (giữ phiên) rồi thử lại" in tt["huong_dan"].lower()
    assert "mở novnc" not in tt["huong_dan"].lower()
    assert TOKEN_GIA not in json.dumps(tt, ensure_ascii=False)
    if duong == "kho":
        assert "Đã thử: T2-dang-nhap-lai." in tt["huong_dan"]
