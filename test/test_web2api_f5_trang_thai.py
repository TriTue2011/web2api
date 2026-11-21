"""Hồi quy kho trạng thái khôi phục và đường nhập backup NV88."""

from __future__ import annotations

import hashlib
import io
import json
import tarfile

import pytest

from app import kho, khoi_phuc_phien as kp
from app.sao_luu import KIEU_THO, MAGIC, PHIEN_BAN, TIEN_TO_BAN_TRUOC
from app.tai_khoan_hang_loat import BiMatTam
from test_web2api_nv88_api import QT, TOKEN_GIA, moi_truong as nv88_api

pytestmark = pytest.mark.parametrize("nv88_api", ["khong-tu-lam-moi"], indirect=True)


def _khoa(module_id: str, tai_khoan: str) -> str:
    return kp._khoa_trang_thai(module_id, tai_khoan)


def test_get_trang_thai_chuan_hoa_version_1_va_cap_nhat_xoa_khong_lo(nv88_api):
    module_id = "provider-gia-nv88"
    khoa = "khoa-can-nguoi"
    khoa_cap_nhat = "khoa-cap-nhat"
    khoa_xoa = "khoa-xoa"
    kho.ghi_bi_mat("khoi_phuc_phien", {
        "phien_ban": 1,
        _khoa(module_id, khoa): {
            "hong_b_lien_tiep": 2,
            "ngung_tu_dang_nhap": True,
            "can_nguoi": True,
            "ly_do": TOKEN_GIA,
            "huong_dan": TOKEN_GIA,
            "tang_da_chay": ["a", "b", "d", "tier-la", TOKEN_GIA],
            "tang_bo_qua": {"b": TOKEN_GIA, "x": TOKEN_GIA},
            "tang_ket_qua": {"a": "thành công", "c": TOKEN_GIA},
        },
        _khoa(module_id, "muc-sai-kieu"): [TOKEN_GIA],
        _khoa(module_id, khoa_cap_nhat): 7,
        _khoa(module_id, khoa_xoa): "sai-kieu",
    })

    r = nv88_api.get("/api/tai-khoan/khoi-phuc/trang-thai", headers=QT,
                     params={"module_id": module_id, "khoa": khoa})
    assert r.status_code == 200, r.text
    assert TOKEN_GIA not in r.text
    assert r.json()["can_nguoi"] is True
    assert r.json()["tang_da_chay"] == ["a", "b", "d"]
    assert r.json()["tang_bo_qua"] == {}
    assert r.json()["tang_ket_qua"] == {"a": "thành công"}

    # Mục lỗi kiểu trong kho không được làm hỏng các thao tác ghi/đặt lại.
    assert kp._cap_nhat(module_id, khoa_cap_nhat, hong_b_lien_tiep=1)["hong_b_lien_tiep"] == 1
    kp.xoa_can_nguoi(module_id, khoa_xoa)


def test_bool_version_la_kho_cu_va_dieu_khien_duoc_giu_sau_ghi(nv88_api):
    module_id = "provider-gia-nv88"
    khoa = "khoa-can-nguoi"
    khoa_khac = "khoa-khac"
    kho.ghi_bi_mat("khoi_phuc_phien", {
        "phien_ban": True,
        _khoa(module_id, khoa): {
            "hong_b_lien_tiep": 2,
            "ngung_tu_dang_nhap": True,
            "can_nguoi": True,
            "ly_do": TOKEN_GIA,
            "huong_dan": TOKEN_GIA,
            "tang_da_chay": ["a"],
            "tang_bo_qua": {"b": "module không hỗ trợ đăng nhập tự động"},
            "tang_ket_qua": {"a": "thành công"},
        },
        _khoa(module_id, khoa_khac): "muc-sai-kieu",
    })

    tt = kp.lay_trang_thai(module_id, khoa)
    assert tt["hong_b_lien_tiep"] == 2
    assert tt["ngung_tu_dang_nhap"] is True
    assert tt["can_nguoi"] is True
    assert tt["tang_da_chay"] == []
    assert tt["tang_bo_qua"] == {} and tt["tang_ket_qua"] == {}
    assert TOKEN_GIA not in json.dumps(tt, ensure_ascii=False)

    kp._cap_nhat(module_id, khoa_khac, hong_b_lien_tiep=0)
    du_lieu = kho.doc_bi_mat("khoi_phuc_phien")
    assert type(du_lieu["phien_ban"]) is int and du_lieu["phien_ban"] == 1
    migrated = du_lieu[_khoa(module_id, khoa)]
    assert migrated["hong_b_lien_tiep"] == 2
    assert migrated["ngung_tu_dang_nhap"] is True
    assert migrated["can_nguoi"] is True
    assert migrated["tang_da_chay"] == []
    assert migrated["tang_bo_qua"] == {} and migrated["tang_ket_qua"] == {}
    assert TOKEN_GIA not in json.dumps(migrated, ensure_ascii=False)


def _backup_tho(cac_tep: dict[str, dict]) -> bytes:
    noi_dung = {duong: json.dumps(du_lieu, ensure_ascii=False).encode("utf-8")
                for duong, du_lieu in cac_tep.items()}
    manifest = {"phien_ban": PHIEN_BAN, "tep": [{
        "duong": duong,
        "sha256": hashlib.sha256(data).hexdigest(),
        "kich_thuoc": len(data),
    } for duong, data in noi_dung.items()],
        "modules_git": [], "co_bi_mat": True, "co_phien": False}
    bio = io.BytesIO()
    with tarfile.open(fileobj=bio, mode="w") as tf:
        for ten, data in (
            ("manifest.json", json.dumps(manifest, ensure_ascii=False).encode("utf-8")),
            *noi_dung.items(),
        ):
            info = tarfile.TarInfo(ten)
            info.size = len(data)
            info.type = tarfile.REGTYPE
            info.mode = 0o600
            tf.addfile(info, io.BytesIO(data))
    return MAGIC + bytes((PHIEN_BAN, KIEU_THO)) + bio.getvalue()


def test_nhap_backup_that_chuan_hoa_muc_trang_thai_sai_hinh(nv88_api):
    module_id = "provider-gia-nv88"
    khoa = "khoa-can-nguoi"
    backup = _backup_tho({"bi_mat/khoi_phuc_phien.json": {
        "phien_ban": 1,
        _khoa(module_id, khoa): {
            "hong_b_lien_tiep": True,
            "ngung_tu_dang_nhap": True,
            "can_nguoi": True,
            "ly_do": TOKEN_GIA,
            "huong_dan": TOKEN_GIA,
            "tang_da_chay": ["a", "b", "c", "d", TOKEN_GIA],
            "tang_bo_qua": {"b": TOKEN_GIA},
            "tang_ket_qua": {"a": "thành công", "d": TOKEN_GIA},
        },
        _khoa(module_id, "muc-sai-kieu"): 42,
    }})

    r = nv88_api.post("/api/khoi-phuc", headers=QT, data={"che_do": "kiem"},
                      files={"tep": ("backup.w2a", backup, "application/octet-stream")})
    assert r.status_code == 200, r.text
    assert r.json()["ok"] is True
    assert "bi_mat/khoi_phuc_phien.json" in r.json()["se_ap_dung"]
    r = nv88_api.post(
        "/api/khoi-phuc", headers=QT,
        data={"che_do": "ap_dung", "sha256": r.json()["sha256"]},
        files={"tep": ("backup.w2a", backup, "application/octet-stream")},
    )
    assert r.status_code == 200, r.text

    da_nhap = kho.doc_bi_mat("khoi_phuc_phien")
    assert type(da_nhap["phien_ban"]) is int and da_nhap["phien_ban"] == 1
    tt = da_nhap[_khoa(module_id, khoa)]
    assert tt["hong_b_lien_tiep"] == 0
    assert tt["ngung_tu_dang_nhap"] is True and tt["can_nguoi"] is True
    assert TOKEN_GIA not in json.dumps(da_nhap, ensure_ascii=False)
    assert _khoa(module_id, "muc-sai-kieu") not in da_nhap


@pytest.mark.parametrize("che_do", ["kiem", "ap_dung"])
def test_nhap_backup_tu_choi_cau_hinh_module_trung_kho_danh_tinh(nv88_api, che_do):
    danh_tinh = {"danh_tinh": [{
        "id": "dt-0123456789abcdef", "email": "ban-gia@example.com", "nhan": "Bản ghi giả",
        "ngay_tao": "2026-10-17T00:00:00", "gan": [],
        "ho_so_trinh_duyet": "abcdef0123456789", "trang_thai_dang_nhap": "dang_nhap",
    }]}
    kho.ghi_bi_mat("danh_tinh", danh_tinh)
    goc = kho.thu_muc_du_lieu()
    tep_danh_tinh = goc / "bi_mat" / "danh_tinh.json"
    danh_tinh_truoc = tep_danh_tinh.read_bytes()
    tep_modules = goc / "modules.json"
    modules = {"modules": [{
        "id": "danh_tinh", "cai_luc": "2026-10-17T00:00:00", "cau_hinh_cong_khai": {},
    }]}
    tep_modules.write_text(json.dumps(modules), encoding="utf-8")
    modules_truoc = tep_modules.read_bytes()
    backup = _backup_tho({"modules.json": modules})

    r = nv88_api.post(
        "/api/khoi-phuc", headers=QT,
        data={"che_do": che_do, "sha256": hashlib.sha256(backup).hexdigest()},
        files={"tep": ("backup.w2a", backup, "application/octet-stream")},
    )

    assert kho.doc_bi_mat("danh_tinh") == danh_tinh
    assert tep_danh_tinh.read_bytes() == danh_tinh_truoc
    assert tep_modules.read_bytes() == modules_truoc
    assert not list(goc.glob(f"{TIEN_TO_BAN_TRUOC}*"))
    assert r.status_code == 400, r.text
    assert r.json()["error"]["code"] == "sao_luu_khong_hop_le"
    assert "bi_mat/danh_tinh.json" in r.json()["error"]["message"]


@pytest.mark.parametrize("kem_kho_trang_thai", [True, False], ids=["kem-kho", "khong-kem-kho"])
def test_nhap_backup_tu_choi_cau_hinh_module_trung_kho_khoi_phuc_phien(
        nv88_api, kem_kho_trang_thai, caplog):
    module_id = "provider-gia-nv88"
    khoa = "khoa-can-nguoi"
    assert "khoi_phuc_phien" not in nv88_api.app.state.so.catalog
    cac_tep = {"modules.json": {"modules": [{
        "id": "khoi_phuc_phien", "cai_luc": "2026-10-17T00:00:00",
        "cau_hinh_cong_khai": {
            "phien_ban": 1,
            _khoa(module_id, khoa): {
                "can_nguoi": True, "huong_dan": TOKEN_GIA, "ly_do": TOKEN_GIA,
            },
            _khoa(module_id, "muc-sai-kieu"): 42,
        },
    }]}}
    if kem_kho_trang_thai:
        cac_tep["bi_mat/khoi_phuc_phien.json"] = {"phien_ban": 1}
        kho.ghi_bi_mat("khoi_phuc_phien", {"phien_ban": 1, _khoa(module_id, khoa): {
            "can_nguoi": False,
        }})
    backup = _backup_tho(cac_tep)
    goc = kho.thu_muc_du_lieu()
    tep_kho = goc / "bi_mat" / "khoi_phuc_phien.json"
    kho_truoc = tep_kho.read_bytes() if kem_kho_trang_thai else None
    tep_modules = goc / "modules.json"
    modules_truoc = tep_modules.read_bytes()
    for che_do in ("kiem", "ap_dung"):
        r = nv88_api.post(
            "/api/khoi-phuc", headers=QT,
            data={"che_do": che_do, "sha256": hashlib.sha256(backup).hexdigest()},
            files={"tep": ("backup.w2a", backup, "application/octet-stream")},
        )

        assert r.status_code == 400, r.text
        assert r.json()["error"]["code"] == "sao_luu_khong_hop_le"
        assert "bi_mat/khoi_phuc_phien.json" in r.json()["error"]["message"]
        assert TOKEN_GIA not in r.text
        assert TOKEN_GIA not in caplog.text
        assert TOKEN_GIA not in (goc / "nhat_ky" / "nhat_ky.jsonl").read_text(encoding="utf-8")
        if kem_kho_trang_thai:
            assert tep_kho.read_bytes() == kho_truoc
        else:
            assert not tep_kho.exists()
        assert tep_modules.read_bytes() == modules_truoc
        assert not list(goc.glob(f"{TIEN_TO_BAN_TRUOC}*"))


@pytest.mark.parametrize("phien_ban", [None, 1], ids=["kho-cu", "version-1"])
@pytest.mark.parametrize("so_lan", [2, 10 ** 100], ids=["dat-nguong", "vuot-nguong"])
def test_kho_dat_nguong_co_false_khong_chay_b_va_giu_chot(
        nv88_api, monkeypatch, phien_ban, so_lan):
    module_id = "provider-gia-nv88"
    khoa = "khoa-can-nguoi"
    mod = nv88_api.app.state.so.dang_chay[module_id]
    da_goi = []

    async def dang_nhap(*_):
        da_goi.append("b")
        return kp.KetQuaKhoiPhuc(False, ma_trang_thai=401)

    monkeypatch.setattr(mod, "dang_nhap_tu_dong", dang_nhap, raising=False)
    monkeypatch.setattr(mod, "mat_khau_da_luu", lambda _: BiMatTam("mk giả"))
    monkeypatch.setattr(kp, "mo_novnc_mac_dinh", lambda *_: None)
    du_lieu = {_khoa(module_id, khoa): {
        "hong_b_lien_tiep": so_lan, "ngung_tu_dang_nhap": False,
    }}
    if phien_ban is not None:
        du_lieu["phien_ban"] = phien_ban
    kho.ghi_bi_mat("khoi_phuc_phien", du_lieu)

    for _ in range(2):
        r = nv88_api.post("/api/tai-khoan/khoi-phuc", headers=QT,
                         json={"module_id": module_id, "khoa": khoa})
        assert r.status_code == 200, r.text
        assert da_goi == []
        assert "b" not in r.json()["tang_da_chay"]
        tt = kho.doc_bi_mat("khoi_phuc_phien")[_khoa(module_id, khoa)]
        assert tt["hong_b_lien_tiep"] == kp.HONG_B_TOI_DA
        assert tt["ngung_tu_dang_nhap"] is True

    kp.xoa_can_nguoi(module_id, khoa)
    tt = kho.doc_bi_mat("khoi_phuc_phien")[_khoa(module_id, khoa)]
    assert tt["hong_b_lien_tiep"] == 0
    assert tt["ngung_tu_dang_nhap"] is False


def test_kho_mot_hong_b_tiep_dat_nguong_va_bat_co(nv88_api, monkeypatch):
    module_id = "provider-gia-nv88"
    khoa = "khoa-can-nguoi"
    mod = nv88_api.app.state.so.dang_chay[module_id]
    da_goi = []

    async def dang_nhap(*_):
        da_goi.append("b")
        return kp.KetQuaKhoiPhuc(False, ma_trang_thai=401)

    monkeypatch.setattr(mod, "dang_nhap_tu_dong", dang_nhap, raising=False)
    monkeypatch.setattr(mod, "mat_khau_da_luu", lambda _: BiMatTam("mk giả"))
    monkeypatch.setattr(kp, "mo_novnc_mac_dinh", lambda *_: None)
    kho.ghi_bi_mat("khoi_phuc_phien", {"phien_ban": 1, _khoa(module_id, khoa): {
        "hong_b_lien_tiep": 1, "ngung_tu_dang_nhap": False,
    }})
    r = nv88_api.post("/api/tai-khoan/khoi-phuc", headers=QT,
                     json={"module_id": module_id, "khoa": khoa})
    assert r.status_code == 200, r.text
    assert da_goi == ["b"] and "b" in r.json()["tang_da_chay"]
    tt = kho.doc_bi_mat("khoi_phuc_phien")[_khoa(module_id, khoa)]
    assert tt["hong_b_lien_tiep"] == kp.HONG_B_TOI_DA
    assert tt["ngung_tu_dang_nhap"] is True


@pytest.mark.parametrize("so_lan", [True, -1, 2.5, "2", None, [], {}])
def test_bo_dem_sai_kieu_khong_xoa_co_dung(nv88_api, so_lan):
    module_id = "provider-gia-nv88"
    khoa = "khoa-can-nguoi"
    kho.ghi_bi_mat("khoi_phuc_phien", {"phien_ban": 1, _khoa(module_id, khoa): {
        "hong_b_lien_tiep": so_lan, "ngung_tu_dang_nhap": True,
    }})
    kp._cap_nhat(module_id, khoa, can_nguoi=True)
    tt = kho.doc_bi_mat("khoi_phuc_phien")[_khoa(module_id, khoa)]
    assert type(tt["hong_b_lien_tiep"]) is int and tt["hong_b_lien_tiep"] == 0
    assert tt["ngung_tu_dang_nhap"] is True


def test_normalizer_chot_kieu_va_do_dai_truong_trang_thai(nv88_api):
    module_id = "provider-gia-nv88"
    khoa = "khoa-can-nguoi"
    kho.ghi_bi_mat("khoi_phuc_phien", {
        "phien_ban": 1,
        _khoa(module_id, khoa): {
            "hong_b_lien_tiep": True,
            "ngung_tu_dang_nhap": 1,
            "can_nguoi": "true",
            "tang_da_chay": ["a"] * 100,
            "tang_bo_qua": {"b": "x" * 10000},
            "tang_ket_qua": {"c": []},
        },
    })

    tt = kp.lay_trang_thai(module_id, khoa)
    assert tt["hong_b_lien_tiep"] == 0
    assert tt["ngung_tu_dang_nhap"] is False
    assert tt["can_nguoi"] is False
    assert len(tt["tang_da_chay"]) <= 4
    assert len(tt["tang_bo_qua"]) <= 4
    assert len(tt["tang_ket_qua"]) <= 4
    assert len(json.dumps(tt, ensure_ascii=False)) < 2048


@pytest.mark.parametrize("co_ve", [False, True], ids=["khong-ve", "co-ve"])
def test_engine_get_trang_thai_khong_doc_huong_dan_ly_do_da_luu(
        nv88_api, monkeypatch, co_ve):
    module_id = "provider-gia-nv88"
    khoa = "khoa-can-nguoi"
    mod = nv88_api.app.state.so.dang_chay[module_id]

    async def lam_moi(_khoa):
        return kp.KetQuaKhoiPhuc(False, ma_trang_thai=401)

    mod.lam_moi_phien = lam_moi
    url = "/novnc/dang-nhap?ve=VE_GIA" if co_ve else None
    monkeypatch.setattr(kp, "mo_novnc_mac_dinh", lambda *_: url)

    post = nv88_api.post("/api/tai-khoan/khoi-phuc", headers=QT,
                         json={"module_id": module_id, "khoa": khoa})
    assert post.status_code == 200, post.text
    assert post.json()["can_nguoi"] is True
    assert post.json()["url_novnc"] == url
    assert ("theo đường đã cấp" in post.json()["huong_dan"]) is co_ve
    params = {"module_id": module_id, "khoa": khoa}
    get_truoc = nv88_api.get("/api/tai-khoan/khoi-phuc/trang-thai",
                             headers=QT, params=params)
    assert get_truoc.status_code == 200, get_truoc.text
    assert "theo đường đã cấp" not in get_truoc.json()["huong_dan"]
    trang_thai_truoc = kp.lay_trang_thai(module_id, khoa)

    du_lieu = kho.doc_bi_mat("khoi_phuc_phien")
    muc = du_lieu[_khoa(module_id, khoa)]
    muc["huong_dan"] = TOKEN_GIA
    muc["ly_do"] = TOKEN_GIA
    kho.ghi_bi_mat("khoi_phuc_phien", du_lieu)

    get_sau = nv88_api.get("/api/tai-khoan/khoi-phuc/trang-thai",
                           headers=QT, params=params)
    assert get_sau.status_code == 200, get_sau.text
    trang_thai_sau = kp.lay_trang_thai(module_id, khoa)
    assert get_sau.json()["huong_dan"] == get_truoc.json()["huong_dan"]
    assert get_sau.json()["ly_do"] == get_truoc.json()["ly_do"]
    assert trang_thai_sau == trang_thai_truoc
    assert TOKEN_GIA not in get_sau.text


def test_get_kho_cu_khong_nhac_ve_cu_hoac_tra_raw_guide(nv88_api):
    module_id = "provider-gia-nv88"
    khoa = "khoa-can-nguoi"
    kho.ghi_bi_mat("khoi_phuc_phien", {_khoa(module_id, khoa): {
        "can_nguoi": True, "novnc_da_cap_ve": True,
        "huong_dan_workspace_mac_dinh": True,
        "huong_dan": TOKEN_GIA, "ly_do": TOKEN_GIA,
    }})
    r = nv88_api.get("/api/tai-khoan/khoi-phuc/trang-thai", headers=QT,
                     params={"module_id": module_id, "khoa": khoa})
    assert r.status_code == 200, r.text
    assert "noVNC" in r.json()["huong_dan"]
    assert "theo đường đã cấp" not in r.json()["huong_dan"]
    assert TOKEN_GIA not in r.text
