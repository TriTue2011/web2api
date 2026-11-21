"""Test bộ máy khôi phục phiên nhiều tầng NV88 (app/khoi_phuc_phien.py).

Tầng (a) làm mới bằng cookie đang có → (b) đăng nhập lại tự động bằng mật khẩu
đã lưu (chốt dừng: 2 lần hỏng liên tiếp thì ngừng tự đăng nhập) → (c) chuyển
tài khoản/khoá kế → (d) can_nguoi + mở noVNC.

Module là giả (không mạng, không Chrome). Lõi không chứa tên nhà cung cấp nào:
mọi đặc thù nằm trong các phương thức tuỳ chọn của module (`lam_moi_phien`,
`dang_nhap_tu_dong`, `tai_khoan_ke`, `danh_dau_hong`, `mat_khau_da_luu`,
`co_tai_khoan`, `ho_so_trinh_duyet`).
"""

from __future__ import annotations

import asyncio
import contextlib
import json

import pytest

from app import khoi_phuc_phien as kp
from app.tai_khoan_hang_loat import BiMatTam

MAT_KHAU_GIA = "mat-khau-gia-nv88-001"
COOKIE_GIA = "phien-gia-nv88-aaaabbbbcccc"


def chay(coro):
    return asyncio.run(coro)


class ModuleGia:
    """Module giả cho test lõi: kịch bản theo tầng, không mạng thật."""

    def __init__(self, manifest=None):
        self.manifest = manifest or {"id": "mod-gia-nv88", "tien_to": "modgianv88"}
        self.kich_ban = {}          # "a"/"b" -> KetQuaKhoiPhuc hoặc Exception
        self.khoa_ke = None         # tầng (c): khoá kế, None = hết
        self.mat_khau_luu = None    # str | None — mật khẩu đã lưu trong kho module
        self.da_goi = []            # [(tang, ...)] để kiểm thứ tự
        self.da_danh_dau = []       # [(khoa, ma_loi)]
        self.mat_khau_da_xoa = None  # BiMatTam module đưa ra (để kiểm engine xoá bản sao)

    async def lam_moi_phien(self, khoa):
        self.da_goi.append(("a", khoa))
        kq = self.kich_ban.get("a")
        if isinstance(kq, Exception):
            raise kq
        return kq if kq is not None else kp.KetQuaKhoiPhuc(False, ma_loi="het_han")

    async def dang_nhap_tu_dong(self, tai_khoan, trinh_duyet):
        self.da_goi.append(("b", tai_khoan.khoa))
        kq = self.kich_ban.get("b")
        if isinstance(kq, Exception):
            raise kq
        return kq if kq is not None else kp.KetQuaKhoiPhuc(False, ma_loi="sai_mat_khau")

    def mat_khau_da_luu(self, khoa):
        if self.mat_khau_luu is None:
            return None
        bm = BiMatTam(self.mat_khau_luu)
        self.mat_khau_da_xoa = bm
        return bm

    def tai_khoan_ke(self, khoa):
        self.da_goi.append(("c", khoa))
        return self.khoa_ke

    def danh_dau_hong(self, khoa, ma_loi):
        self.da_danh_dau.append((khoa, ma_loi))

    def co_tai_khoan(self, khoa):
        return khoa in ("tk-mot", "tk-hai")

    def khoa_tai_khoan(self):
        return ["tk-mot", "tk-hai"]


@pytest.fixture
def du_lieu(tmp_path, monkeypatch):
    monkeypatch.setenv("WEB2API_DATA", str(tmp_path / "data"))
    return tmp_path / "data"


def _tk(khoa="tk-mot", mat_khau=None):
    return kp.TaiKhoanCanKhoiPhuc(
        khoa=khoa, email="ban@example.com",
        mat_khau=BiMatTam(mat_khau) if mat_khau else None)


# ───────────── tầng (a): làm mới bằng cookie đang có ─────────────

def test_tang_a_thanh_cong(du_lieu):
    mod = ModuleGia()
    mod.kich_ban["a"] = kp.KetQuaKhoiPhuc(True)
    kq = chay(kp.khoi_phuc(mod, _tk()))
    assert kq.thanh_cong and kq.tang == "a"
    assert mod.da_goi == [("a", "tk-mot")]  # chỉ gọi tầng a
    assert "d" in kq.tang_bo_qua and "không cần chạy tiếp" in kq.tang_bo_qua["d"]


def test_tang_a_hong_module_nem_loi_van_sang_b(du_lieu):
    """Module ném ngoại lệ ở tầng (a) → coi như hỏng tầng, vẫn sang (b)."""
    mod = ModuleGia()
    mod.kich_ban["a"] = RuntimeError("mang rot")
    mod.kich_ban["b"] = kp.KetQuaKhoiPhuc(True)
    kq = chay(kp.khoi_phuc(mod, _tk(mat_khau=MAT_KHAU_GIA)))
    assert kq.thanh_cong and kq.tang == "b"
    assert [t for t, _ in mod.da_goi] == ["a", "b"]


# ───────────── tầng (b): đăng nhập lại tự động ─────────────

def test_tang_b_thanh_cong_bang_mat_khau_dua_truc_tiep(du_lieu):
    mod = ModuleGia()
    mod.kich_ban["a"] = kp.KetQuaKhoiPhuc(False, ma_loi="het_han", ma_trang_thai=401)
    mod.kich_ban["b"] = kp.KetQuaKhoiPhuc(True)
    bm = BiMatTam(MAT_KHAU_GIA)
    kq = chay(kp.khoi_phuc(mod, kp.TaiKhoanCanKhoiPhuc(khoa="tk-mot", mat_khau=bm)))
    assert kq.thanh_cong and kq.tang == "b"
    assert bm.da_xoa()  # bí mật đưa vào đã bị xoá sau dùng
    assert [t for t, _ in mod.da_goi] == ["a", "b"]
    assert "d" in kq.tang_bo_qua and "không cần chạy tiếp" in kq.tang_bo_qua["d"]


def test_tang_b_dung_mat_khau_luu_trong_kho_module(du_lieu):
    mod = ModuleGia()
    mod.kich_ban["a"] = kp.KetQuaKhoiPhuc(False, ma_loi="het_han")
    mod.kich_ban["b"] = kp.KetQuaKhoiPhuc(True)
    mod.mat_khau_luu = MAT_KHAU_GIA
    kq = chay(kp.khoi_phuc(mod, _tk()))  # không đưa mật khẩu trực tiếp
    assert kq.thanh_cong and kq.tang == "b"
    assert ("b", "tk-mot") in mod.da_goi
    # bản sao mật khẩu module đưa ra đã bị engine xoá khỏi bộ nhớ
    assert mod.mat_khau_da_xoa is not None and mod.mat_khau_da_xoa.da_xoa()
    assert "d" in kq.tang_bo_qua


def test_tang_b_bo_qua_khi_chi_cookie(du_lieu):
    """«Chỉ dùng cookie, không lưu mật khẩu» → tầng (b) bị bỏ qua hoàn toàn."""
    mod = ModuleGia()
    mod.kich_ban["a"] = kp.KetQuaKhoiPhuc(False, ma_loi="het_han")
    mod.mat_khau_luu = MAT_KHAU_GIA
    mod.khoa_ke = "tk-hai"
    kq = chay(kp.khoi_phuc(mod, _tk(), dung_mat_khau_luu=False))
    assert kq.thanh_cong and kq.tang == "c" and kq.khoa_moi == "tk-hai"
    assert "b" not in [t for t, _ in mod.da_goi]


@pytest.mark.parametrize("co_mat_khau", [False, True], ids=["khong-mat-khau", "co-mat-khau"])
def test_tang_b_bao_dung_khi_co_hoac_khong_co_mat_khau(du_lieu, caplog, co_mat_khau):
    mod = ModuleGia()
    mod.kich_ban["a"] = kp.KetQuaKhoiPhuc(False, ma_loi="het_han")
    if co_mat_khau:
        mod.mat_khau_luu = MAT_KHAU_GIA
        mod.kich_ban["b"] = kp.KetQuaKhoiPhuc(True)
    with caplog.at_level("INFO", logger=kp.log.name):
        kq = chay(kp.khoi_phuc(mod, _tk(), mo_novnc=lambda *args: None))
    ban = kq.sang_dict()

    if co_mat_khau:
        assert kq.thanh_cong and kq.tang == "b"
        assert [t for t, _ in mod.da_goi] == ban["tang_da_chay"] == ["a", "b"]
        assert "b" not in ban["tang_bo_qua"]
        assert ban["tang_ket_qua"]["b"] == "thành công"
        assert "d" in ban["tang_bo_qua"]
        assert "xong ở tầng (b)" in caplog.text
        assert mod.mat_khau_da_xoa.da_xoa()
    else:
        assert not kq.thanh_cong and kq.can_nguoi
        assert [t for t, _ in mod.da_goi] == ["a", "c"]
        assert ban["tang_da_chay"] == ["a", "c", "d"]
        assert "b" not in ban["tang_ket_qua"]
        ly_do = ban["tang_bo_qua"]["b"]
        assert "chưa lưu mật khẩu" in ly_do
        assert "bỏ qua tầng (b)" in kq.huong_dan and ly_do in kq.huong_dan
        assert "tầng (a)" in kq.huong_dan and "tầng (c)" in kq.huong_dan
        assert "bỏ qua tầng (b)" in caplog.text and ly_do in caplog.text
        tt = kp.lay_trang_thai("mod-gia-nv88", "tk-mot")
        assert tt["can_nguoi"] and tt["huong_dan"] == kq.huong_dan
        for truong in ("tang_da_chay", "tang_bo_qua", "tang_ket_qua"):
            assert tt[truong] == ban[truong]
    assert MAT_KHAU_GIA not in json.dumps(ban, ensure_ascii=False)
    assert MAT_KHAU_GIA not in caplog.text


def test_tang_b_khong_chay_khi_khong_gianh_duoc_trinh_duyet(du_lieu, monkeypatch, caplog):
    class TrinhDuyetBan:
        async def gianh(self):
            raise RuntimeError(f"hồ sơ đang bận: {MAT_KHAU_GIA}")

    mod = ModuleGia()
    tk = _tk(mat_khau=MAT_KHAU_GIA)
    monkeypatch.setattr(kp, "lay_trinh_duyet_that", lambda *args: TrinhDuyetBan())
    with caplog.at_level("INFO", logger=kp.log.name):
        kq = chay(kp.khoi_phuc(mod, tk, dang_chay={}, mo_novnc=lambda *args: None))

    assert kq.can_nguoi and kq.tang == "d"
    assert [t for t, _ in mod.da_goi] == ["a", "c"]
    assert kq.tang_da_chay == ["a", "c", "d"] and "b" not in kq.tang_ket_qua
    ly_do = kq.tang_bo_qua["b"]
    assert "không giành được trình duyệt" in ly_do
    assert "bỏ qua tầng (b)" in kq.huong_dan and ly_do in kq.huong_dan
    tt = kp.lay_trang_thai("mod-gia-nv88", "tk-mot")
    assert tt["tang_bo_qua"]["b"] == ly_do and ly_do in tt["ly_do"]
    assert "bỏ qua tầng (b)" in caplog.text and ly_do in caplog.text
    assert tt["hong_b_lien_tiep"] == 0
    assert kq.tang_chi_tiet[1]["nguon_loi"] == "dich_vu_phu"
    assert tk.mat_khau.da_xoa()
    for noi_dung in (json.dumps(kq.sang_dict()), json.dumps(tt), caplog.text):
        assert MAT_KHAU_GIA not in noi_dung
        assert "hồ sơ đang bận:" not in noi_dung


@pytest.mark.parametrize("ma_a", [None, 401], ids=["chua-ro-phien", "phien-bi-tu-choi"])
def test_hai_luot_trinh_duyet_ban_khong_tieu_bo_dem_b(du_lieu, monkeypatch, ma_a):
    class TrinhDuyetBan:
        async def gianh(self):
            raise RuntimeError("bận")

    mod = ModuleGia()
    mod.kich_ban["a"] = kp.KetQuaKhoiPhuc(
        False, ma_loi="loi_khong_ro", ma_trang_thai=ma_a)
    mod.khoa_ke = "tk-hai"
    monkeypatch.setattr(kp, "lay_trinh_duyet_that", lambda *args: TrinhDuyetBan())

    for _ in range(2):
        kq = chay(kp.khoi_phuc(
            mod, _tk(mat_khau=MAT_KHAU_GIA), dang_chay={},
            mo_novnc=lambda *args: None))
        assert kq.thanh_cong and kq.tang == "c"
        assert kq.ma_loi == "loi_dich_vu"

    tt = kp.lay_trang_thai("mod-gia-nv88", "tk-mot")
    assert tt["hong_b_lien_tiep"] == 0
    assert tt["ngung_tu_dang_nhap"] is False
    assert mod.da_danh_dau == ([("tk-mot", "sai_chung_thuc")] * 2 if ma_a else [])
    assert [t for t, _ in mod.da_goi] == ["a", "c"] * 2


@pytest.mark.parametrize("ma_b", [None, 401], ids=["loi-chua-ro", "phien-bi-tu-choi"])
def test_tang_b_da_goi_khi_nha_trinh_duyet_loi(du_lieu, monkeypatch, caplog, ma_b):
    class TrinhDuyetLoiNha:
        def __init__(self):
            self.su_kien = []

        async def gianh(self):
            self.su_kien.append("gianh")

        async def nha(self):
            self.su_kien.append("nha")
            raise RuntimeError(f"nha lỗi: {MAT_KHAU_GIA}")

    @contextlib.asynccontextmanager
    async def phien_loi_nha(td):
        await td.gianh()
        try:
            yield td
        finally:
            await td.nha()

    td = TrinhDuyetLoiNha()
    mod = ModuleGia()
    mod.kich_ban["a"] = kp.KetQuaKhoiPhuc(False, ma_loi="het_han")
    mod.kich_ban["b"] = kp.KetQuaKhoiPhuc(False, ma_loi="sai_mat_khau", ma_trang_thai=ma_b)
    mod.mat_khau_luu = MAT_KHAU_GIA
    monkeypatch.setattr(kp, "lay_trinh_duyet_that", lambda *args: td)
    monkeypatch.setattr(kp, "phien_dieu_khien_that", phien_loi_nha)

    with caplog.at_level("INFO", logger=kp.log.name):
        kq = chay(kp.khoi_phuc(mod, _tk(), dang_chay={},
                               mo_novnc=lambda *args: None))

    assert td.su_kien == ["gianh", "nha"]
    assert [t for t, _ in mod.da_goi] == ["a", "b", "c"]
    assert kq.can_nguoi and kq.tang_da_chay == ["a", "b", "c", "d"]
    assert "b" not in kq.tang_bo_qua
    assert kq.tang_ket_qua["b"] == "không thành công"
    assert mod.mat_khau_da_xoa.da_xoa()
    tt = kp.lay_trang_thai("mod-gia-nv88", "tk-mot")
    assert tt["can_nguoi"]
    for noi_dung in (kq.huong_dan, caplog.text, json.dumps(kq.sang_dict()), json.dumps(tt)):
        assert MAT_KHAU_GIA not in noi_dung
        assert "nha lỗi:" not in noi_dung


@pytest.mark.parametrize("ma_b", [None, 401], ids=["ma-hop-dong", "http-401"])
def test_tang_b_mat_khau_luu_dang_nhap_hong_roi_sang_c_d(du_lieu, ma_b):
    mod = ModuleGia()
    mod.kich_ban["a"] = kp.KetQuaKhoiPhuc(False, ma_loi="het_han")
    mod.kich_ban["b"] = kp.KetQuaKhoiPhuc(False, ma_loi="sai_mat_khau", ma_trang_thai=ma_b)
    mod.mat_khau_luu = MAT_KHAU_GIA

    kq = chay(kp.khoi_phuc(mod, _tk(), mo_novnc=lambda *args: None))

    assert kq.can_nguoi and kq.tang == "d"
    assert [t for t, _ in mod.da_goi] == ["a", "b", "c"]
    assert kq.tang_da_chay == ["a", "b", "c", "d"]
    assert kq.tang_ket_qua["b"] == "không thành công"
    assert "b" not in kq.tang_bo_qua
    assert mod.mat_khau_da_xoa.da_xoa()
    tt = kp.lay_trang_thai("mod-gia-nv88", "tk-mot")
    assert tt["hong_b_lien_tiep"] == 1 and not tt["ngung_tu_dang_nhap"]
    assert tt["can_nguoi"]
    da_goi = list(mod.da_goi)
    kq_sau = chay(kp.khoi_phuc(mod, _tk(), mo_novnc=lambda *args: None))
    assert kq_sau.can_nguoi and mod.da_goi == da_goi
    assert kp.lay_trang_thai("mod-gia-nv88", "tk-mot")["hong_b_lien_tiep"] == 1


@pytest.mark.parametrize("ket_qua_b", [
    kp.KetQuaKhoiPhuc(False, ma_loi="loi-la-gia"),
    kp.KetQuaKhoiPhuc(False, nguon_loi="nha_cung_cap"),
    RuntimeError(MAT_KHAU_GIA),
    {},
], ids=["ma-la", "provider-chua-ro", "ngoai-le", "sai-kieu"])
def test_tang_b_loi_chua_ro_khong_hoan_can_nguoi(du_lieu, ket_qua_b, caplog):
    mod = ModuleGia()
    mod.kich_ban["b"] = ket_qua_b
    tk = _tk(mat_khau=MAT_KHAU_GIA)

    kq = chay(kp.khoi_phuc(mod, tk, mo_novnc=lambda *args: None))

    assert not kq.thanh_cong and kq.can_nguoi and kq.tang == "d"
    assert kq.tang_da_chay == ["a", "b", "c", "d"]
    tt = kp.lay_trang_thai("mod-gia-nv88", "tk-mot")
    assert tt["can_nguoi"] and tk.mat_khau.da_xoa()
    assert MAT_KHAU_GIA not in json.dumps(kq.sang_dict()) + json.dumps(tt) + caplog.text


@pytest.mark.parametrize("tang", ["a", "b"])
def test_ma_loi_hop_le_cua_module_khong_vao_telemetry_huong_dan_state_log(
        du_lieu, caplog, tang):
    ma_bi_mat = "bi_mat_gia_123"
    mod = ModuleGia()
    mod.kich_ban["a"] = kp.KetQuaKhoiPhuc(
        False, ma_loi=ma_bi_mat if tang == "a" else "het_han")
    if tang == "b":
        mod.kich_ban["b"] = kp.KetQuaKhoiPhuc(False, ma_loi=ma_bi_mat)
        mod.mat_khau_luu = MAT_KHAU_GIA

    with caplog.at_level("INFO", logger=kp.log.name):
        kq = chay(kp.khoi_phuc(mod, _tk(), mo_novnc=lambda *args: None))

    tt = kp.lay_trang_thai("mod-gia-nv88", "tk-mot")
    noi_dung_cong_khai = (
        kq.huong_dan, json.dumps(kq.tang_ket_qua), json.dumps(kq.tang_bo_qua),
        tt["huong_dan"], tt["ly_do"], json.dumps(tt["tang_ket_qua"]),
        json.dumps(tt["tang_bo_qua"]), caplog.text)
    assert kq.can_nguoi and tt["can_nguoi"]
    assert kq.tang_ket_qua[tang] == "không thành công"
    assert all(ma_bi_mat not in noi_dung for noi_dung in noi_dung_cong_khai)


@pytest.mark.parametrize("loai_loi,ly_do", [
    ("nem-ngoai-le", "không tra cứu được tài khoản kế"),
    ("sai-khuon", "tài khoản kế trả về mã không hợp lệ"),
])
def test_tang_c_bao_dung_loi_tra_cuu_khoa_ke(du_lieu, caplog, loai_loi, ly_do):
    class ModuleKhoaKeLoi(ModuleGia):
        def tai_khoan_ke(self, khoa):
            self.da_goi.append(("c", khoa))
            if loai_loi == "nem-ngoai-le":
                raise RuntimeError("chi tiết lỗi riêng tư")
            return "khoa/khong-hop-le"

    mod = ModuleKhoaKeLoi()
    mod.kich_ban["a"] = kp.KetQuaKhoiPhuc(False, ma_loi="het_han")
    with caplog.at_level("INFO", logger=kp.log.name):
        kq = chay(kp.khoi_phuc(mod, _tk(), dung_mat_khau_luu=False,
                               mo_novnc=lambda *args: None))

    assert kq.can_nguoi and kq.tang_ket_qua["c"] == ly_do
    assert ly_do in kq.huong_dan
    assert "không còn tài khoản kế khả dụng" not in kq.huong_dan
    assert "chi tiết lỗi riêng tư" not in caplog.text


@pytest.mark.parametrize("tinh_huong", ["loi-kho", "da-disable", "khong-ho-tro"])
def test_tang_b_ly_do_bo_qua_an_toan(du_lieu, tinh_huong, caplog):
    class ModuleLoiKho(ModuleGia):
        def mat_khau_da_luu(self, khoa):
            raise RuntimeError(f"loi kho: {MAT_KHAU_GIA}")

    class ModuleKhongHoTro(ModuleGia):
        dang_nhap_tu_dong = None

    mod = ModuleLoiKho() if tinh_huong == "loi-kho" else (
        ModuleKhongHoTro() if tinh_huong == "khong-ho-tro" else ModuleGia())
    mod.kich_ban["a"] = kp.KetQuaKhoiPhuc(False, ma_loi="het_han")
    if tinh_huong == "da-disable":
        mod.mat_khau_luu = MAT_KHAU_GIA
        kp._cap_nhat("mod-gia-nv88", "tk-mot", ngung_tu_dang_nhap=True)
        tk = _tk(mat_khau=MAT_KHAU_GIA)
    else:
        tk = _tk()
        if tinh_huong == "khong-ho-tro":
            mod.mat_khau_luu = MAT_KHAU_GIA

    with caplog.at_level("INFO", logger=kp.log.name):
        kq = chay(kp.khoi_phuc(mod, tk, mo_novnc=lambda *args: None))

    assert kq.can_nguoi and kq.tang_da_chay == ["a", "c", "d"]
    ly_do = kq.tang_bo_qua["b"]
    du_kien = {"loi-kho": "không đọc được mật khẩu",
               "da-disable": "đã đạt ngưỡng dừng",
               "khong-ho-tro": "không hỗ trợ đăng nhập tự động"}[tinh_huong]
    assert du_kien in ly_do
    assert "bỏ qua tầng (b)" in kq.huong_dan and ly_do in kq.huong_dan
    assert MAT_KHAU_GIA not in json.dumps(kq.sang_dict(), ensure_ascii=False)
    assert MAT_KHAU_GIA not in kp.lay_trang_thai("mod-gia-nv88", "tk-mot")["huong_dan"]
    assert "loi kho:" not in kq.huong_dan
    assert "loi kho:" not in caplog.text and MAT_KHAU_GIA not in caplog.text
    if tinh_huong == "da-disable":
        assert tk.mat_khau.da_xoa()
    if tinh_huong == "khong-ho-tro":
        assert mod.mat_khau_da_xoa.da_xoa()


def test_tang_b_hong_hai_lan_lien_tiep_thi_ngung_tu_dang_nhap(du_lieu):
    """Chốt dừng: 2 lần hỏng liên tiếp ở tầng (b) → ngừng tự đăng nhập tài khoản đó."""
    mod = ModuleGia()
    mod.kich_ban["a"] = kp.KetQuaKhoiPhuc(False, ma_loi="het_han")
    mod.kich_ban["b"] = kp.KetQuaKhoiPhuc(False, ma_loi="sai_mat_khau", ma_trang_thai=401)
    mod.khoa_ke = "tk-hai"
    kq1 = chay(kp.khoi_phuc(mod, _tk(mat_khau=MAT_KHAU_GIA)))
    assert kq1.thanh_cong and kq1.tang == "c"  # lần 1 vẫn sang tầng c
    assert kp.lay_trang_thai("mod-gia-nv88", "tk-mot")["hong_b_lien_tiep"] == 1

    kq2 = chay(kp.khoi_phuc(mod, _tk(mat_khau=MAT_KHAU_GIA)))
    assert kq2.thanh_cong and kq2.tang == "c"
    tt = kp.lay_trang_thai("mod-gia-nv88", "tk-mot")
    assert tt["hong_b_lien_tiep"] == 2
    assert tt["ngung_tu_dang_nhap"] is True

    # lần 3: tầng (b) KHÔNG được gọi nữa dù vẫn đưa mật khẩu
    mod.da_goi.clear()
    kq3 = chay(kp.khoi_phuc(mod, _tk(mat_khau=MAT_KHAU_GIA)))
    assert kq3.thanh_cong and kq3.tang == "c"
    assert "b" not in [t for t, _ in mod.da_goi]


def test_tang_b_thanh_cong_dat_lai_bo_dem(du_lieu):
    mod = ModuleGia()
    mod.kich_ban["a"] = kp.KetQuaKhoiPhuc(False, ma_loi="het_han")
    mod.kich_ban["b"] = kp.KetQuaKhoiPhuc(False, ma_loi="sai_mat_khau")
    mod.khoa_ke = "tk-hai"
    chay(kp.khoi_phuc(mod, _tk(mat_khau=MAT_KHAU_GIA)))
    assert kp.lay_trang_thai("mod-gia-nv88", "tk-mot")["hong_b_lien_tiep"] == 1
    mod.kich_ban["b"] = kp.KetQuaKhoiPhuc(True)
    kq = chay(kp.khoi_phuc(mod, _tk(mat_khau=MAT_KHAU_GIA)))
    assert kq.thanh_cong and kq.tang == "b"
    assert kp.lay_trang_thai("mod-gia-nv88", "tk-mot")["hong_b_lien_tiep"] == 0


# ───────────── tầng (c): chuyển tài khoản kế ─────────────

def test_tang_c_chuyen_khoa_ke_va_danh_dau_hong(du_lieu, caplog):
    mod = ModuleGia()
    mod.kich_ban["a"] = kp.KetQuaKhoiPhuc(False, ma_loi="het_han", ma_trang_thai=401)
    mod.khoa_ke = "tk-hai"
    with caplog.at_level("INFO", logger=kp.log.name):
        kq = chay(kp.khoi_phuc(mod, _tk(), dung_mat_khau_luu=False))
    assert kq.thanh_cong and kq.tang == "c" and kq.khoa_moi == "tk-hai"
    assert kq.ma_loi == "sai_chung_thuc"
    assert mod.da_danh_dau == [("tk-mot", "sai_chung_thuc")]
    assert [t for t, _ in mod.da_goi] == kq.tang_da_chay == ["a", "c"]
    assert "b" not in kq.tang_ket_qua
    ly_do = kq.tang_bo_qua["b"]
    assert "không bật dùng mật khẩu đã lưu" in ly_do
    assert "bỏ qua tầng (b)" in kq.huong_dan and ly_do in kq.huong_dan
    assert "d" in kq.tang_bo_qua and "không cần chạy tiếp" in kq.tang_bo_qua["d"]
    assert "bỏ qua tầng (b)" in caplog.text and ly_do in caplog.text


@pytest.mark.parametrize("ma_a", [None, 401], ids=["chua-ro-phien", "phien-bi-tu-choi"])
@pytest.mark.parametrize("ket_qua_b", [
    kp.KetQuaKhoiPhuc(False, ma_trang_thai=401, nguon_loi="dich_vu_phu"),
    kp.KetQuaKhoiPhuc(False, ma_trang_thai=403, nguon_loi="dich_vu_phu"),
    kp.KetQuaKhoiPhuc(False, ma_trang_thai=503, nguon_loi="dich_vu_phu"),
    kp.KetQuaKhoiPhuc(False, ma_loi="loi_mang"),
    kp.KetQuaKhoiPhuc(False, ma_trang_thai=200, nguon_loi="parser",
                      nguyen_nhan="sai_cau_truc"),
    RuntimeError(MAT_KHAU_GIA),
    kp.KetQuaKhoiPhuc(False, ma_trang_thai=401, nguon_loi="nha_cung_cap"),
], ids=["dich-vu-401", "dich-vu-403", "dich-vu-503", "mang", "parser",
        "ngoai-le", "provider-401"])
def test_tang_c_chi_danh_dau_tu_bang_chung_xac_thuc_provider(
        du_lieu, ma_a, ket_qua_b, caplog):
    mod = ModuleGia()
    mod.kich_ban["a"] = kp.KetQuaKhoiPhuc(False, ma_trang_thai=ma_a)
    mod.kich_ban["b"] = ket_qua_b
    mod.khoa_ke = "tk-hai"
    tk = _tk(mat_khau=MAT_KHAU_GIA)

    kq = chay(kp.khoi_phuc(mod, tk))

    assert kq.thanh_cong and kq.tang == "c" and kq.khoa_moi == "tk-hai"
    assert [t for t, _ in mod.da_goi] == ["a", "b", "c"]
    auth_b = isinstance(ket_qua_b, kp.KetQuaKhoiPhuc) and (
        ket_qua_b.nguon_loi == "nha_cung_cap" and ket_qua_b.ma_trang_thai == 401)
    assert mod.da_danh_dau == ([("tk-mot", "sai_chung_thuc")] if ma_a or auth_b else [])
    ban_a, ban_b = kq.tang_chi_tiet[:2]
    if ma_a:
        assert ban_a["nguyen_nhan"] == "phien_bi_tu_choi"
        assert ban_a["nguon_loi"] == "nha_cung_cap"
    if isinstance(ket_qua_b, kp.KetQuaKhoiPhuc) and ket_qua_b.nguon_loi == "dich_vu_phu":
        assert ban_b["nguon_loi"] == "dich_vu_phu"
        assert ban_b["ma_trang_thai"] == ket_qua_b.ma_trang_thai
    tt = kp.lay_trang_thai("mod-gia-nv88", "tk-mot")
    assert tk.mat_khau.da_xoa()
    assert MAT_KHAU_GIA not in json.dumps(kq.sang_dict()) + json.dumps(tt) + caplog.text


def test_tang_c_het_khoa_ke_thi_sang_d(du_lieu):
    mod = ModuleGia()
    mod.kich_ban["a"] = kp.KetQuaKhoiPhuc(False, ma_loi="het_han")
    mod.khoa_ke = None
    da_mo = []
    kq = chay(kp.khoi_phuc(mod, _tk(), dung_mat_khau_luu=False,
                           mo_novnc=lambda m, hs, nd: da_mo.append((m, hs)) or "/novnc/dang-nhap?ve=VE_GIA"))
    assert not kq.thanh_cong and kq.can_nguoi and kq.tang == "d"
    assert da_mo == [("mod-gia-nv88", "mod-gia-nv88-tk-mot")]
    assert "mở noVNC" in kq.huong_dan or "noVNC" in kq.huong_dan


# ───────────── tầng (d) / can_nguoi ─────────────

def test_can_nguoi_tu_tang_a_dung_ngay_khong_sang_b_c(du_lieu):
    """CAPTCHA/2FA ở tầng (a) → dừng ngay ở can_nguoi, không thử (b)/(c)."""
    mod = ModuleGia()
    mod.kich_ban["a"] = kp.KetQuaKhoiPhuc(False, can_nguoi=True,
                                          huong_dan="Gặp màn hình xác minh.")
    mod.khoa_ke = "tk-hai"
    kq = chay(kp.khoi_phuc(mod, _tk(mat_khau=MAT_KHAU_GIA)))
    assert kq.can_nguoi and kq.tang == "d"
    assert [t for t, _ in mod.da_goi] == ["a"]
    tt = kp.lay_trang_thai("mod-gia-nv88", "tk-mot")
    assert tt["can_nguoi"] is True


def test_trang_thai_can_nguoi_luu_0600_va_xoa_duoc(du_lieu, tmp_path):
    mod = ModuleGia()
    mod.kich_ban["a"] = kp.KetQuaKhoiPhuc(False, ma_loi="het_han")
    mod.khoa_ke = None
    chay(kp.khoi_phuc(mod, _tk(), dung_mat_khau_luu=False))
    tep = tmp_path / "data" / "bi_mat" / "khoi_phuc_phien.json"
    assert tep.exists()
    import stat
    assert stat.S_IMODE(tep.stat().st_mode) == 0o600
    assert kp.lay_trang_thai("mod-gia-nv88", "tk-mot")["can_nguoi"] is True
    kp.xoa_can_nguoi("mod-gia-nv88", "tk-mot")
    assert kp.lay_trang_thai("mod-gia-nv88", "tk-mot")["can_nguoi"] is False


# ───────────── vệ sinh bí mật và mã lỗi ─────────────

@pytest.mark.parametrize("ma_loi", ["het_han", "sai_mat_khau"])
@pytest.mark.parametrize("nguon", ["khong_xac_dinh", "dich_vu_phu", "cau_hinh"])
def test_ma_xac_thuc_hop_dong_khong_ghi_de_nguon_dich_vu(ma_loi, nguon):
    kq = kp._chuan_hoa_ket_qua(
        kp.KetQuaKhoiPhuc(False, ma_loi=ma_loi, nguon_loi=nguon), "b")

    assert kq.ma_trang_thai is None  # Mã hợp đồng không phải HTTP đo được.
    if nguon == "khong_xac_dinh":
        assert kq.nguon_loi == "nha_cung_cap" and kq.nguyen_nhan == "phien_bi_tu_choi"
        assert kq.ma_loi == "sai_chung_thuc"
    else:
        assert kq.nguon_loi == nguon and kq.nguyen_nhan != "phien_bi_tu_choi"


def test_ma_loi_la_bi_thay_bang_phan_loai_theo_ma_trang_thai(du_lieu):
    """Module đưa ma_loi dài/lạ → lõi thay bằng phân loại theo mã trạng thái (không dò chữ)."""
    mod = ModuleGia()
    mod.kich_ban["a"] = kp.KetQuaKhoiPhuc(False, ma_loi="Lỗi rất dài có dấu và ký tự lạ !!!",
                                          ma_trang_thai=429)
    mod.khoa_ke = "tk-hai"
    kq = chay(kp.khoi_phuc(mod, _tk(), dung_mat_khau_luu=False))
    assert kq.thanh_cong and kq.tang == "c"
    assert kq.ma_loi == "han_muc"
    assert mod.da_danh_dau == []


def test_ket_qua_sang_dict_khong_lo_bi_mat(du_lieu):
    mod = ModuleGia()
    mod.kich_ban["a"] = kp.KetQuaKhoiPhuc(False, ma_loi="het_han")
    mod.khoa_ke = None
    kq = chay(kp.khoi_phuc(mod, _tk(mat_khau=MAT_KHAU_GIA)))
    ban_json = json.dumps(kq.sang_dict(), ensure_ascii=False)
    assert MAT_KHAU_GIA not in ban_json
    assert COOKIE_GIA not in ban_json


def test_khong_co_phuong_thuc_nao_thi_thang_vao_d(du_lieu):
    """Module không triển khai khả năng nào → thẳng tầng (d) can_nguoi."""

    class ModTrong:
        manifest = {"id": "mod-trong", "tien_to": "modtrong"}

    kq = chay(kp.khoi_phuc(ModTrong(), _tk()))
    assert kq.can_nguoi and kq.tang == "d"


def test_t0t3_can_nguoi_khong_bao_chi_chay_tang_d(du_lieu, monkeypatch, caplog):
    mod = ModuleGia()
    mod.kich_ban["b"] = kp.KetQuaKhoiPhuc(False, ma_loi="can_nguoi", can_nguoi=True)
    monkeypatch.setattr(kp, "_qua_debounce", lambda *args: False)
    monkeypatch.setattr(kp, "_ghi_debounce", lambda *args: None)
    monkeypatch.setattr(kp, "T1_NGHI_GIAY", 0)
    kq = chay(kp.khoi_phuc_theo_tang_c2a(
        mod, _tk(mat_khau=MAT_KHAU_GIA), mo_novnc=lambda *args: None))

    assert kq.can_nguoi and kq.tang == "d"
    assert [t for t, _ in mod.da_goi][0] == "a" and mod.da_goi[-1] == ("b", "tk-mot")
    tt = kp.lay_trang_thai("mod-gia-nv88", "tk-mot")
    assert tt["can_nguoi"] and tt["huong_dan"] == kq.huong_dan
    assert "Mở noVNC xử lý bước xác minh" in kq.huong_dan
    for noi_dung in (kq.huong_dan, tt["ly_do"], caplog.text):
        assert "Đã chạy tầng (d)" not in noi_dung


# ───────────── đường tới hồ sơ trình duyệt (chống SSRF/đường dẫn) ─────────────

def test_duong_ho_so_hop_le_nam_duoi_goc(du_lieu, tmp_path):
    # NV94-d: đường điều khiển trình duyệt thật chỉ nhận mã hex của danh tính.
    p = kp.duong_ho_so_trinh_duyet("a1b2c3d4e5f6a1b2c3d4")
    goc = (tmp_path / "data" / "ho-so-trinh-duyet").resolve()
    assert p.resolve().is_relative_to(goc)


def test_duong_ho_so_chan_di_nguoc_thu_muc(du_lieu):
    import pytest as _pt
    for xau in ("../thoat", "..", "a/b", "", "co dau cach", ";rm", "a" * 65):
        with _pt.raises(ValueError):
            kp.duong_ho_so_trinh_duyet(xau)


# ───────────── trình duyệt giả ─────────────

def test_trinh_duyet_gia_ghi_hanh_dong_va_doc_cookie():
    td = kp.TrinhDuyetGia(
        trang={"https://dang-nhap.gia/": {"tin_hieu": ["thanh_cong"],
                                          "cookie": {"phien": COOKIE_GIA}}})
    chay(td.mo_trang("https://dang-nhap.gia/"))
    chay(td.dien("email", "ban@example.com"))
    chay(td.bam("tiep-tuc"))
    assert chay(td.doc_cookie("dang-nhap.gia")) == {"phien": COOKIE_GIA}
    assert [h[0] for h in td.hanh_dong] == ["mo_trang", "dien", "bam"]
    # giá trị điền vào không nằm trong nhật ký hành động ở dạng thô
    assert "ban@example.com" not in json.dumps([h[0] for h in td.hanh_dong])
