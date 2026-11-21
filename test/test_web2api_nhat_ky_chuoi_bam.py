"""Kiểm thử chuỗi băm chống sửa/xoá lén nhật ký (NV8, cẩm nang §20).

Mỗi bản ghi mới có `truoc` (băm bản ghi liền trước, hoặc "GOC") và `bam` = SHA-256 của
(truoc + dạng chuẩn hoá của bản ghi không có `bam`). `kiem_tra_chuoi()` quét phát hiện
sửa/xoá/đổi chỗ/chèn lén.
"""

from __future__ import annotations

import json
import os
import threading
from pathlib import Path

import pytest
from fastapi.testclient import TestClient

from app import ham_khoa, nhat_ky
from app.main import app

KHOA_QT = "khoa-quan-tri-test-0123456789abcdef"
QT = {"Authorization": f"Bearer {KHOA_QT}"}


@pytest.fixture
def nhat_ky_sach(tmp_path, monkeypatch):
    monkeypatch.setenv("WEB2API_DATA", str(tmp_path))
    monkeypatch.setenv("WEB2API_ADMIN_KEY", KHOA_QT)
    monkeypatch.setenv("WEB2API_NHAT_KY_CHUOI_BAM", "1")
    nhat_ky._CHUOI.clear()
    nhat_ky._DEM.clear()
    nhat_ky._last_luc = ""
    yield tmp_path
    nhat_ky._CHUOI.clear()
    nhat_ky._DEM.clear()


@pytest.fixture
def client(tmp_path, monkeypatch):
    monkeypatch.setenv("WEB2API_DATA", str(tmp_path))
    monkeypatch.setenv("WEB2API_ADMIN_KEY", KHOA_QT)
    monkeypatch.setenv("WEB2API_NHAT_KY_CHUOI_BAM", "1")
    nhat_ky._CHUOI.clear()
    nhat_ky._DEM.clear()
    with TestClient(app) as c:
        yield c
    nhat_ky._CHUOI.clear()
    nhat_ky._DEM.clear()


def _doc_tat_ca_cu_den_moi() -> list[dict]:
    """Đọc toàn bộ bản ghi từ cũ đến mới (xuyên tệp xoay)."""
    recs = []
    tep = list(reversed(nhat_ky._cac_tep_doc()))
    for p in tep:
        if not p.is_file():
            continue
        for raw in p.read_bytes().split(b"\n"):
            if raw.strip():
                recs.append(json.loads(raw))
    return recs


def _ban_ghi_muc_tieu(recs, noi_dung):
    return [r for r in recs if r.get("kenh") == "he_thong" and r.get("muc") == "thong_tin"
            and r.get("tom_tat") in noi_dung]


def _ghi_tep_truc_tiep(p: Path, recs: list[dict]) -> None:
    p.parent.mkdir(parents=True, exist_ok=True)
    with open(p, "w", encoding="utf-8") as f:
        for r in recs:
            f.write(json.dumps(r, ensure_ascii=False) + "\n")


# ───────────── chuỗi cơ bản ─────────────

def test_chuoi_lien_tuc_qua_nhieu_lan_ghi(nhat_ky_sach, monkeypatch):
    monkeypatch.delenv("WEB2API_KHOA_CHINH", raising=False)
    monkeypatch.delenv("WEB2API_KHOA_CHINH_TEP", raising=False)
    monkeypatch.delenv("WEB2API_BAT_BUOC_MA_HOA", raising=False)
    monkeypatch.setattr(ham_khoa, "_DA_CANH_BAO_KHONG_KHOA", False)
    noi_dung = [f"bản ghi {i}" for i in range(10)]
    for i, tom_tat in enumerate(noi_dung):
        if i == 5:
            ham_khoa.lay_khoa_chinh()  # xen cảnh báo hợp lệ vào cùng kênh
        nhat_ky.ghi("he_thong", "thong_tin", tom_tat)
    recs = _doc_tat_ca_cu_den_moi()
    muc_tieu = _ban_ghi_muc_tieu(recs, noi_dung)
    assert [r["tom_tat"] for r in muc_tieu] == noi_dung
    assert recs[0]["truoc"] == "GOC"
    for truoc_rec, sau_rec in zip(recs, recs[1:]):
        assert sau_rec["truoc"] == truoc_rec["bam"]
    kq = nhat_ky.kiem_tra_chuoi()
    assert kq["ok"] is True
    assert kq["so_ban_ghi"] == len(recs)
    assert kq["so_ban_ghi_cu"] == 0
    assert kq["loi"] == []
    assert kq["neo_dau"] == "GOC"
    assert kq["dau_cuoi"] == recs[-1]["bam"]
    assert nhat_ky.doc("he_thong", muc="canh_bao", q="Chưa cấu hình khoá chính")


def test_chuoi_xuyen_xoay_vong(nhat_ky_sach, monkeypatch):
    monkeypatch.setenv("WEB2API_NHAT_KY_TOI_DA_MB", "0.005")
    for i in range(100):
        nhat_ky.ghi("cuoc_goi", "thong_tin", f"dòng {i} " + "x" * 100, so=i)
    tep = list(nhat_ky.thu_muc_nhat_ky().glob("nhat_ky*.jsonl"))
    assert len(tep) > 1  # đã xoay vòng thật
    kq = nhat_ky.kiem_tra_chuoi()
    assert kq["ok"] is True
    assert kq["loi"] == []
    # nối xuyên tệp: bản ghi đầu tệp mới có truoc = bam bản ghi cuối tệp cũ
    recs = _doc_tat_ca_cu_den_moi()
    assert len(recs) == kq["so_ban_ghi"]
    for truoc_rec, sau_rec in zip(recs, recs[1:]):
        assert sau_rec["truoc"] == truoc_rec["bam"]


def test_du_lieu_gia_cu_lien_tuc_qua_tep_xoay_vong(nhat_ky_sach):
    """Các dòng ngày cũ nhưng nối đúng qua tệp lưu trữ không được báo đứt."""
    recs = []
    truoc = "GOC"
    for i in range(6):
        dong = {"luc": f"2026-11-{2 + i // 3:02d}T00:00:{i:02d}.000000Z",
                "kenh": "he_thong", "muc": "thong_tin", "tom_tat": f"dữ liệu giả {i}",
                "ms": None, "them": {}, "truoc": truoc}
        dong["bam"] = nhat_ky._bam_ban_ghi(truoc, dong)
        truoc = dong["bam"]
        recs.append(dong)

    _ghi_tep_truc_tiep(nhat_ky.thu_muc_nhat_ky() / "nhat_ky.1.jsonl", recs[:4])
    _ghi_tep_truc_tiep(nhat_ky.thu_muc_nhat_ky() / "nhat_ky.jsonl", recs[4:])

    kq = nhat_ky.kiem_tra_chuoi()
    assert kq["ok"] is True
    assert kq["loi"] == []
    assert kq["so_ban_ghi"] == len(recs)


def test_vi_tri_toan_chuoi_khac_dong_trong_tep(nhat_ky_sach, kiem_nen_dong_bo):
    """Bốn lần nối lại GOC: đối chiếu nhầm vi_tri thành dòng sẽ thấy liên kết đúng."""
    recs = []
    truoc = "GOC"
    for i in range(16):
        if i in (5, 6, 7, 8):
            truoc = "GOC"
        dong = {"luc": f"2026-11-03T00:00:{i:02d}.000000Z",
                "kenh": "he_thong", "tom_tat": f"dữ liệu giả {i}", "truoc": truoc}
        dong["bam"] = nhat_ky._bam_ban_ghi(truoc, dong)
        truoc = dong["bam"]
        recs.append(dong)
    _ghi_tep_truc_tiep(nhat_ky.thu_muc_nhat_ky() / "nhat_ky.1.jsonl", recs[:4])
    p = nhat_ky.thu_muc_nhat_ky() / "nhat_ky.jsonl"
    _ghi_tep_truc_tiep(p, recs[4:])

    kq = nhat_ky.kiem_tra_chuoi()
    assert not kq["ok"] and len(kq["loi"]) == 4
    dau = kq["loi"][0]
    assert dau["ly_do"] == "dut_chuoi" and dau["vi_tri"] == 6
    # Dòng 6 TRONG TỆP thực sự nối đúng, nhưng không phải điểm lỗi toàn chuỗi 6.
    trong_tep = recs[4:]
    assert trong_tep[5]["truoc"] == trong_tep[4]["bam"]
    assert dau["dong"] == 2 and dau["luc"] == recs[5]["luc"]
    # Dòng vật lý tính cả dòng trắng; vị trí bản ghi giữ nguyên cho API cũ.
    p.write_bytes(b"\n" + p.read_bytes())
    dau = nhat_ky.kiem_tra_chuoi()["loi"][0]
    assert dau["vi_tri"] == 6 and dau["dong"] == 3
    kiem_nen_dong_bo()
    canh_bao = nhat_ky.doc(q="Chuỗi băm nhật ký hỏng")[0]
    assert "4 điểm mới" in canh_bao["tom_tat"]
    assert "nhat_ky.jsonl, dòng 3" in canh_bao["tom_tat"]
    assert recs[5]["luc"] in canh_bao["tom_tat"]


def test_bam_dung_noi_dung_da_che(nhat_ky_sach):
    # băm đúng cái ghi xuống đĩa (sau khi che bí mật), không băm bản trước khi che
    nhat_ky.ghi("he_thong", "thong_tin", "khoá bí mật <redacted>")
    [rec] = [r for r in _doc_tat_ca_cu_den_moi()
             if r["kenh"] == "he_thong" and r["muc"] == "thong_tin"
             and r["tom_tat"].startswith("khoá bí mật ")]
    khong_bam = {k: v for k, v in rec.items() if k != "bam"}
    chuan = json.dumps(khong_bam, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
    import hashlib
    assert rec["bam"] == hashlib.sha256((rec["truoc"] + chuan).encode("utf-8")).hexdigest()


# ───────────── phát hiện sửa lén ─────────────

def _sua_tep_hien_tai(nhat_ky_sach_dir, ham_sua):
    p = nhat_ky.thu_muc_nhat_ky() / "nhat_ky.jsonl"
    recs = _doc_tat_ca_cu_den_moi()
    recs = ham_sua(recs)
    _ghi_tep_truc_tiep(p, recs)
    # giả lập tiến trình khác sửa từ ngoài: xoá trạng thái bộ nhớ để lần kiểm sau đọc lại
    nhat_ky._CHUOI.clear()
    nhat_ky._DEM.clear()


def test_sua_mot_byte_giua_bao_bam_sai(nhat_ky_sach):
    for i in range(5):
        nhat_ky.ghi("he_thong", "thong_tin", f"bản ghi {i}")

    def sua(recs):
        recs[2]["tom_tat"] = recs[2]["tom_tat"].replace("2", "X")
        return recs
    _sua_tep_hien_tai(nhat_ky_sach, sua)

    kq = nhat_ky.kiem_tra_chuoi()
    assert kq["ok"] is False
    assert any(e["ly_do"] == "bam_sai" and e["vi_tri"] == 3 for e in kq["loi"])


def test_xoa_dong_giua_bao_dut_chuoi(nhat_ky_sach):
    for i in range(5):
        nhat_ky.ghi("he_thong", "thong_tin", f"bản ghi {i}")

    def sua(recs):
        return recs[:2] + recs[3:]
    _sua_tep_hien_tai(nhat_ky_sach, sua)

    kq = nhat_ky.kiem_tra_chuoi()
    assert kq["ok"] is False
    assert any(e["ly_do"] == "dut_chuoi" for e in kq["loi"])


def test_doi_thu_tu_hai_dong_bao_loi(nhat_ky_sach):
    for i in range(5):
        nhat_ky.ghi("he_thong", "thong_tin", f"bản ghi {i}")

    def sua(recs):
        recs[1], recs[2] = recs[2], recs[1]
        return recs
    _sua_tep_hien_tai(nhat_ky_sach, sua)

    kq = nhat_ky.kiem_tra_chuoi()
    assert kq["ok"] is False
    assert kq["loi"]


def test_chen_dong_khong_bam_bao_thieu_bam(nhat_ky_sach):
    for i in range(3):
        nhat_ky.ghi("he_thong", "thong_tin", f"bản ghi {i}")

    def sua(recs):
        chen = {"luc": "2026-01-01T00:00:00.000000Z", "kenh": "he_thong",
                "muc": "thong_tin", "tom_tat": "dòng chèn tay", "ms": None, "them": {}}
        return recs[:2] + [chen] + recs[2:]
    _sua_tep_hien_tai(nhat_ky_sach, sua)

    kq = nhat_ky.kiem_tra_chuoi()
    assert kq["ok"] is False
    assert any(e["ly_do"] == "thieu_bam_giua_chuoi" for e in kq["loi"])


def test_sua_dong_va_tinh_lai_bam_bao_dut_chuoi(nhat_ky_sach):
    import hashlib
    for i in range(4):
        nhat_ky.ghi("he_thong", "thong_tin", f"bản ghi {i}")

    def sua(recs):
        # kẻ tấn công sửa dòng 1 và tính lại bam cho ĐÚNG dòng đó, nhưng các dòng sau vẫn trỏ bam cũ
        recs[1]["tom_tat"] = "đã sửa lén"
        khong_bam = {k: v for k, v in recs[1].items() if k != "bam"}
        chuan = json.dumps(khong_bam, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
        recs[1]["bam"] = hashlib.sha256((recs[1]["truoc"] + chuan).encode("utf-8")).hexdigest()
        return recs
    _sua_tep_hien_tai(nhat_ky_sach, sua)

    kq = nhat_ky.kiem_tra_chuoi()
    assert kq["ok"] is False
    assert any(e["ly_do"] == "dut_chuoi" for e in kq["loi"])


# ───────────── tương thích và biên ─────────────

def test_xoa_cu_xoa_dau_chuoi_van_ok(nhat_ky_sach):
    noi_dung = [f"bản ghi {i}" for i in range(5)]
    for tom_tat in noi_dung:
        nhat_ky.ghi("he_thong", "thong_tin", tom_tat)
    truoc_khi = nhat_ky.kiem_tra_chuoi()
    assert truoc_khi["ok"] is True

    nhat_ky.xoa_cu(36500)  # xoá gần như mọi thứ? không — cần xoá một phần đầu
    # Xoá bằng cách sửa thời gian: ghi đè luc của 3 dòng đầu thành quá khứ rồi xoa_cu(1)
    p = nhat_ky.thu_muc_nhat_ky() / "nhat_ky.jsonl"
    recs = _doc_tat_ca_cu_den_moi()
    for r in _ban_ghi_muc_tieu(recs, noi_dung[:3]):
        r["luc"] = "2020-01-01T00:00:00.000000Z"
        # tính lại bam cho khớp để không báo bam_sai (giả lập bản ghi cũ hợp lệ)
        import hashlib
        khong_bam = {k: v for k, v in r.items() if k != "bam"}
        chuan = json.dumps(khong_bam, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
        r["bam"] = hashlib.sha256((r["truoc"] + chuan).encode("utf-8")).hexdigest()
    _ghi_tep_truc_tiep(p, recs)
    nhat_ky._CHUOI.clear()
    nhat_ky._DEM.clear()

    da_xoa = nhat_ky.xoa_cu(30)
    assert da_xoa == 3
    kq = nhat_ky.kiem_tra_chuoi()
    assert kq["ok"] is True
    con_lai = _ban_ghi_muc_tieu(_doc_tat_ca_cu_den_moi(), noi_dung)
    assert [r["tom_tat"] for r in con_lai] == noi_dung[3:]
    # neo đầu đổi thành truoc của bản ghi đầu còn lại (trỏ vào bản ghi đã xoá) — không phải lỗi
    assert kq["neo_dau"] != "GOC"


def test_ban_ghi_cu_khong_bam_o_dau(nhat_ky_sach):
    p = nhat_ky.thu_muc_nhat_ky() / "nhat_ky.jsonl"
    cu = [
        {"luc": "2026-01-01T00:00:00.000001Z", "kenh": "he_thong", "muc": "thong_tin",
         "tom_tat": "bản ghi thời chưa có chuỗi", "ms": None, "them": {}},
        {"luc": "2026-01-01T00:00:00.000002Z", "kenh": "he_thong", "muc": "thong_tin",
         "tom_tat": "bản ghi cũ thứ hai", "ms": None, "them": {}},
    ]
    _ghi_tep_truc_tiep(p, cu)
    nhat_ky._CHUOI.clear()
    nhat_ky._DEM.clear()
    noi_dung = [f"bản ghi mới {i}" for i in range(3)]
    for tom_tat in noi_dung:
        nhat_ky.ghi("he_thong", "thong_tin", tom_tat)
    kq = nhat_ky.kiem_tra_chuoi()
    assert kq["ok"] is True
    recs = _doc_tat_ca_cu_den_moi()
    assert [r["tom_tat"] for r in _ban_ghi_muc_tieu(recs, noi_dung) if "bam" in r] == noi_dung
    assert kq["so_ban_ghi_cu"] == len(cu)


def test_khoi_dong_lai_ghi_tiep_khong_dut(nhat_ky_sach):
    truoc = [f"trước khởi động {i}" for i in range(3)]
    sau = [f"sau khởi động {i}" for i in range(3)]
    for tom_tat in truoc:
        nhat_ky.ghi("he_thong", "thong_tin", tom_tat)
    # giả lập khởi động lại: mất toàn bộ trạng thái bộ nhớ
    nhat_ky._CHUOI.clear()
    nhat_ky._DEM.clear()
    nhat_ky._last_luc = ""
    for tom_tat in sau:
        nhat_ky.ghi("he_thong", "thong_tin", tom_tat)
    kq = nhat_ky.kiem_tra_chuoi()
    assert kq["ok"] is True
    muc_tieu = _ban_ghi_muc_tieu(_doc_tat_ca_cu_den_moi(), truoc + sau)
    assert [r["tom_tat"] for r in muc_tieu if "bam" in r] == truoc + sau


def test_canh_bao_nen_chi_lap_lai_khi_co_dut_chuoi_moi(nhat_ky_sach, monkeypatch):
    for i in range(7):
        nhat_ky.ghi("he_thong", "thong_tin", f"dòng giả {i}")

    def xoa_mot_dong(recs):
        return recs[:1] + recs[2:]

    _sua_tep_hien_tai(nhat_ky_sach, xoa_mot_dong)
    assert nhat_ky.kiem_tra_chuoi()["ok"] is False

    class ThreadDongBo:
        def __init__(self, target, **kwargs):
            self.target = target

        def start(self):
            self.target()

    monkeypatch.setattr(nhat_ky.threading, "Thread", ThreadDongBo)
    nhat_ky.kiem_tra_chuoi_nen()
    canh_bao_dau = nhat_ky.doc(q="Chuỗi băm nhật ký hỏng")
    assert len(canh_bao_dau) == 1
    assert "dòng 2" in canh_bao_dau[0]["tom_tat"] and "202" in canh_bao_dau[0]["tom_tat"]

    nhat_ky.kiem_tra_chuoi_nen()
    assert len(nhat_ky.doc(q="Chuỗi băm nhật ký hỏng")) == 1

    recs = _doc_tat_ca_cu_den_moi()
    recs[3]["truoc"] = "GOC"
    recs[3]["bam"] = nhat_ky._bam_ban_ghi(
        recs[3]["truoc"], {k: v for k, v in recs[3].items() if k != "bam"})
    truoc = recs[3]["bam"]
    for dong in recs[4:]:
        dong["truoc"] = truoc
        dong["bam"] = nhat_ky._bam_ban_ghi(
            truoc, {k: v for k, v in dong.items() if k != "bam"})
        truoc = dong["bam"]
    _ghi_tep_truc_tiep(nhat_ky.thu_muc_nhat_ky() / "nhat_ky.jsonl", recs)
    nhat_ky._CHUOI.clear()
    nhat_ky._DEM.clear()

    nhat_ky.kiem_tra_chuoi_nen()
    canh_bao_moi = nhat_ky.doc(q="Chuỗi băm nhật ký hỏng")
    assert len(canh_bao_moi) == 2
    assert "1 điểm mới" in canh_bao_moi[0]["tom_tat"]
    assert "dòng 4" in canh_bao_moi[0]["tom_tat"]


@pytest.fixture
def kiem_nen_dong_bo(monkeypatch):
    class ThreadDongBo:
        def __init__(self, target, **kwargs):
            self.target = target

        def start(self):
            self.target()

    monkeypatch.setattr(nhat_ky.threading, "Thread", ThreadDongBo)
    return nhat_ky.kiem_tra_chuoi_nen


def test_canh_bao_cu_sau_xoay_vong_van_phat_hien_sua_moi(nhat_ky_sach, kiem_nen_dong_bo):
    for i in range(5):
        nhat_ky.ghi("he_thong", "thong_tin", f"dòng giả {i}")
    _sua_tep_hien_tai(nhat_ky_sach, lambda recs: recs[:1] + recs[2:])
    kiem_nen_dong_bo()
    p = nhat_ky.thu_muc_nhat_ky() / "nhat_ky.jsonl"
    p.rename(p.with_name("nhat_ky.1.jsonl"))
    nhat_ky._CHUOI.clear()
    nhat_ky._DEM.clear()
    kiem_nen_dong_bo()
    assert len(nhat_ky.doc(q="Chuỗi băm nhật ký hỏng")) == 1
    assert not nhat_ky.kiem_tra_chuoi()["ok"]  # dedup không làm API coi chuỗi là lành

    recs = _doc_tat_ca_cu_den_moi()
    recs[1]["tom_tat"] = "đã sửa thêm sau cảnh báo cũ"
    _ghi_tep_truc_tiep(p.with_name("nhat_ky.1.jsonl"), recs)
    kiem_nen_dong_bo()
    assert len(nhat_ky.doc(q="Chuỗi băm nhật ký hỏng")) == 2
    assert any(e["ly_do"] == "bam_sai" for e in nhat_ky.kiem_tra_chuoi()["loi"])


@pytest.mark.parametrize("thao_tac", ["tao-gia", "ghi-de", "xoa", "json-hong"])
def test_dau_da_bao_gia_hop_le_khong_lam_mat_canh_bao(
        nhat_ky_sach, kiem_nen_dong_bo, caplog, thao_tac):
    for i in range(4):
        nhat_ky.ghi("he_thong", "thong_tin", f"dòng giả {i}")
    _sua_tep_hien_tai(nhat_ky_sach, lambda recs: recs[:1] + recs[2:])

    p = nhat_ky.thu_muc_nhat_ky() / "chuoi_da_bao.json"
    da_bao_gia = nhat_ky.kiem_tra_chuoi(set())["dinh_danh_loi_hien_tai"]
    noi_dung = json.dumps({"dinh_danh": da_bao_gia})
    if thao_tac in ("ghi-de", "xoa"):
        p.write_text('{"dinh_danh": []}', encoding="utf-8")
    if thao_tac == "xoa":
        p.unlink()
    else:
        if thao_tac == "json-hong":
            noi_dung = "{sai_json"
        p.write_text(noi_dung, encoding="utf-8")

    kiem_nen_dong_bo()
    canh_bao = nhat_ky.doc("he_thong", q="Chuỗi băm nhật ký hỏng")
    assert len(canh_bao) == 1 and canh_bao[0]["them"]["dong"] == 2
    assert not nhat_ky.kiem_tra_chuoi()["ok"]
    assert "Chuỗi băm nhật ký hỏng" in caplog.text
    if thao_tac == "xoa":
        assert not p.exists()
    else:
        assert p.read_text(encoding="utf-8") == noi_dung


def test_chuoi_con_hong_bao_lai_sau_khoi_dong(nhat_ky_sach, kiem_nen_dong_bo, monkeypatch):
    for i in range(4):
        nhat_ky.ghi("he_thong", "thong_tin", f"dữ liệu giả riêng {i}")
    _sua_tep_hien_tai(nhat_ky_sach, lambda recs: recs[:1] + recs[2:])
    kiem_nen_dong_bo()
    assert len(nhat_ky.doc("he_thong", q="Chuỗi băm nhật ký hỏng")) == 1
    monkeypatch.setattr(nhat_ky, "_LOI_CHUOI_DA_BAO", (None, set()))
    nhat_ky._CHUOI.clear()
    nhat_ky._DEM.clear()
    kiem_nen_dong_bo()
    assert len(nhat_ky.doc("he_thong", q="Chuỗi băm nhật ký hỏng")) == 2


def test_loi_moi_ngoai_20_diem_hien_thi_van_canh_bao(nhat_ky_sach, kiem_nen_dong_bo):
    for i in range(26):
        nhat_ky.ghi("he_thong", "thong_tin", f"dòng giả {i}")
    recs = _doc_tat_ca_cu_den_moi()
    for r in recs[:25]:
        r["tom_tat"] = "nội dung bị sửa giả"
    p = nhat_ky.thu_muc_nhat_ky() / "nhat_ky.jsonl"
    _ghi_tep_truc_tiep(p, recs)
    kiem_nen_dong_bo()
    assert nhat_ky.doc(q="Chuỗi băm nhật ký hỏng")[0]["them"]["so_loi"] == 25
    assert len(nhat_ky.kiem_tra_chuoi()["loi"]) == 20
    kiem_nen_dong_bo()
    assert len(nhat_ky.doc(q="Chuỗi băm nhật ký hỏng")) == 1
    # Lỗi thứ 26 nằm ngoài trang lỗi đầu tiên: vẫn phải phát hiện và báo mới.
    recs = _doc_tat_ca_cu_den_moi()
    recs[25]["tom_tat"] = "thêm lỗi giả thứ 26"
    _ghi_tep_truc_tiep(p, recs)
    kiem_nen_dong_bo()
    assert len(nhat_ky.doc(q="Chuỗi băm nhật ký hỏng")) == 2
    assert nhat_ky.doc(q="Chuỗi băm nhật ký hỏng")[0]["them"]["so_loi"] == 1


def test_ghi_nhat_ky_hong_van_co_canh_bao_log(nhat_ky_sach, kiem_nen_dong_bo, monkeypatch, caplog):
    for i in range(4):
        nhat_ky.ghi("he_thong", "thong_tin", f"dòng giả {i}")
    _sua_tep_hien_tai(nhat_ky_sach, lambda recs: recs[:1] + recs[2:])

    def loi_ghi(*args):
        raise OSError("lỗi đĩa giả")

    monkeypatch.setattr(nhat_ky, "_ghi_dong", loi_ghi)
    kiem_nen_dong_bo()
    assert "Chuỗi băm nhật ký hỏng" in caplog.text
    assert "dòng 2" in caplog.text


def test_bam_sai_cu_khong_bao_lai_khi_xoay_mat_tien_nhiem(nhat_ky_sach, kiem_nen_dong_bo):
    for i in range(5):
        nhat_ky.ghi("he_thong", "thong_tin", f"dòng giả {i}")
    recs = _doc_tat_ca_cu_den_moi()
    recs[2]["tom_tat"] = "nội dung bị sửa giả"
    p = nhat_ky.thu_muc_nhat_ky() / "nhat_ky.jsonl"
    cu = p.with_name("nhat_ky.1.jsonl")
    _ghi_tep_truc_tiep(cu, recs[:2])
    _ghi_tep_truc_tiep(p, recs[2:])
    kiem_nen_dong_bo()
    assert len(nhat_ky.doc(q="Chuỗi băm nhật ký hỏng")) == 1
    cu.unlink()  # chỉ tệp giả, mô phỏng phần đầu hết hạn lưu giữ
    kiem_nen_dong_bo()
    assert len(nhat_ky.doc(q="Chuỗi băm nhật ký hỏng")) == 1
    assert not nhat_ky.kiem_tra_chuoi()["ok"]


def test_chen_them_dong_giong_het_van_la_loi_moi(nhat_ky_sach, kiem_nen_dong_bo):
    for i in range(4):
        nhat_ky.ghi("he_thong", "thong_tin", f"dòng giả {i}")
    recs = _doc_tat_ca_cu_den_moi()
    chen = {"luc": "2026-11-03T00:00:00.000000Z", "tom_tat": "dòng chèn giả"}
    recs.insert(1, chen)
    p = nhat_ky.thu_muc_nhat_ky() / "nhat_ky.jsonl"
    _ghi_tep_truc_tiep(p, recs)
    kiem_nen_dong_bo()
    assert len(nhat_ky.doc(q="Chuỗi băm nhật ký hỏng")) == 1
    recs = _doc_tat_ca_cu_den_moi()
    recs.insert(1, dict(chen))
    _ghi_tep_truc_tiep(p, recs)
    kiem_nen_dong_bo()
    assert len(nhat_ky.doc(q="Chuỗi băm nhật ký hỏng")) == 2
    assert nhat_ky.doc(q="Chuỗi băm nhật ký hỏng")[0]["them"]["so_loi"] == 1


def test_bam_hong_chua_surrogate_khong_lam_dung_kiem_nen(nhat_ky_sach, kiem_nen_dong_bo):
    for i in range(4):
        nhat_ky.ghi("he_thong", "thong_tin", f"dòng giả {i}")
    recs = _doc_tat_ca_cu_den_moi()
    recs[1]["bam"] = "\ud800"
    p = nhat_ky.thu_muc_nhat_ky() / "nhat_ky.jsonl"
    p.write_text("\n".join(json.dumps(r, ensure_ascii=True) for r in recs) + "\n", encoding="utf-8")
    assert not nhat_ky.kiem_tra_chuoi()["ok"]
    kiem_nen_dong_bo()
    assert len(nhat_ky.doc(q="Chuỗi băm nhật ký hỏng")) == 1
    kiem_nen_dong_bo()
    assert len(nhat_ky.doc(q="Chuỗi băm nhật ký hỏng")) == 1


def test_nhieu_luong_ghi_dong_thoi(nhat_ky_sach):
    loi = []
    noi_dung = [[f"luồng {n} dòng {i}" for i in range(50)] for n in range(4)]

    def ghi_n(ds):
        try:
            for tom_tat in ds:
                nhat_ky.ghi("he_thong", "thong_tin", tom_tat)
        except Exception as e:  # noqa: BLE001
            loi.append(e)

    cac_luong = [threading.Thread(target=ghi_n, args=(ds,)) for ds in noi_dung]
    for t in cac_luong:
        t.start()
    for t in cac_luong:
        t.join()
    assert not loi
    kq = nhat_ky.kiem_tra_chuoi()
    assert kq["ok"] is True
    recs = _doc_tat_ca_cu_den_moi()
    can_co = {tom_tat for ds in noi_dung for tom_tat in ds}
    muc_tieu = _ban_ghi_muc_tieu(recs, can_co)
    assert sorted(r["tom_tat"] for r in muc_tieu) == sorted(can_co)
    # không hai bản ghi nào cùng truoc (mỗi truoc chỉ dùng một lần)
    cac_truoc = [r["truoc"] for r in recs]
    assert len(set(cac_truoc)) == len(cac_truoc)


def test_loi_dia_khi_ghi_roi_ghi_tiep_khong_dut(nhat_ky_sach, monkeypatch):
    import errno
    noi_dung = [f"trước lỗi {i}" for i in range(3)]
    for tom_tat in noi_dung:
        nhat_ky.ghi("he_thong", "thong_tin", tom_tat)

    that_bai = {"lan": 0}
    goc_write = nhat_ky.os.write

    def write_luc_dau_gay_loi(fd, data):
        if that_bai["lan"] == 0:
            that_bai["lan"] += 1
            raise OSError(errno.ENOSPC, "No space left on device")
        return goc_write(fd, data)

    monkeypatch.setattr(nhat_ky.os, "write", write_luc_dau_gay_loi)
    noi_dung_hong = "lần ghi bị lỗi đĩa"
    nhat_ky.ghi("he_thong", "thong_tin", noi_dung_hong)  # không ném
    monkeypatch.setattr(nhat_ky.os, "write", goc_write)
    noi_dung.append("sau lỗi đĩa")
    nhat_ky.ghi("he_thong", "thong_tin", noi_dung[-1])
    kq = nhat_ky.kiem_tra_chuoi()
    assert kq["ok"] is True
    # lần ghi lỗi không để lại bản ghi dở làm đứt chuỗi
    muc_tieu = _ban_ghi_muc_tieu(_doc_tat_ca_cu_den_moi(), noi_dung + [noi_dung_hong])
    assert [r["tom_tat"] for r in muc_tieu if "bam" in r] == noi_dung


def test_tat_chuoi_bang_bien_moi_truong(nhat_ky_sach, monkeypatch):
    monkeypatch.setenv("WEB2API_NHAT_KY_CHUOI_BAM", "0")
    nhat_ky._CHUOI.clear()
    nhat_ky.ghi("he_thong", "thong_tin", "không chuỗi")
    recs = _doc_tat_ca_cu_den_moi()
    assert "bam" not in recs[0]
    assert "truoc" not in recs[0]


# ───────────── API ─────────────

def test_api_chuoi_xac_thuc_va_noi_dung(client):
    assert client.get("/api/nhat-ky/chuoi").status_code == 401
    assert client.get("/api/nhat-ky/chuoi", headers={"Authorization": "Bearer sai"}).status_code == 401

    nhat_ky.ghi("he_thong", "thong_tin", "bản ghi cho api")
    r = client.get("/api/nhat-ky/chuoi", headers=QT)
    assert r.status_code == 200
    du_lieu = r.json()
    assert du_lieu["ok"] is True
    assert du_lieu["so_ban_ghi"] >= 1
    # không lộ nội dung bản ghi
    than = r.text
    assert "bản ghi cho api" not in than


def test_api_chuoi_khoa_khach_bi_403(client):
    from app import khoa_khach
    _, khoa_tho = khoa_khach.tao_khoa("test", ["chat"])
    r = client.get("/api/nhat-ky/chuoi", headers={"Authorization": f"Bearer {khoa_tho}"})
    assert r.status_code == 403


# ───────────── hiệu năng ─────────────

def test_kiem_tra_chuoi_tep_lon_khong_vot_rss(nhat_ky_sach):
    import resource
    p = nhat_ky.thu_muc_nhat_ky() / "nhat_ky.jsonl"
    p.parent.mkdir(parents=True, exist_ok=True)
    # dựng tệp ~20 MB trực tiếp (nhanh hơn ghi từng dòng qua API)
    nhat_ky._CHUOI.clear()
    truoc = "GOC"
    import hashlib
    with open(p, "w", encoding="utf-8") as f:
        for i in range(60000):
            dong = {"luc": f"2026-01-01T00:00:{i // 1000:02d}.{i % 1000:03d}000Z",
                    "kenh": "cuoc_goi", "muc": "thong_tin",
                    "tom_tat": f"dòng {i} " + "y" * 200, "ms": 1.0, "them": {},
                    "truoc": truoc}
            chuan = json.dumps(dong, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
            dong["bam"] = hashlib.sha256((truoc + chuan).encode("utf-8")).hexdigest()
            truoc = dong["bam"]
            f.write(json.dumps(dong, ensure_ascii=False) + "\n")
    assert p.stat().st_size > 15 * 1024 * 1024
    truoc_rss = resource.getrusage(resource.RUSAGE_SELF).ru_maxrss
    kq = nhat_ky.kiem_tra_chuoi()
    sau_rss = resource.getrusage(resource.RUSAGE_SELF).ru_maxrss
    assert kq["ok"] is True
    assert kq["so_ban_ghi"] == 60000
    # RSS tăng dưới 100 MB (quét luồng, không nạp cả tệp)
    assert (sau_rss - truoc_rss) < 100 * 1024
