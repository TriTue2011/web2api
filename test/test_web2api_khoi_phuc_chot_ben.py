"""Đăng nhập AI tự động (lần 3) — test MỚI cho P1/P2/P3 của báo cáo soát.

P1: lượt thử lại TỰ ĐỘNG (`tu_lam_moi.bao_loi_phien` → `khoi_phuc(...,
    cho_phep_tiep_tuc=True)`) sau tầng (d) «hết cách»:
    - thành công ⇒ `can_nguoi` bị XOÁ (trước đây kẹt mãi);
    - chặn trên CHẮC CHẮN bằng bộ đếm bền tầng (d), kể cả khi tầng (b) bị bỏ
      qua (không đốt ngân sách b) và kể cả sau «khởi động lại» (RAM trắng).
P2: «Đã xử lý xong» (`POST /api/tai-khoan/khoi-phuc/xoa-can-nguoi`) gỡ được
    chốt theo đúng quy trình đã hướng dẫn (đăng nhập tay qua noVNC — phiên cũ
    trong module vẫn chết), không đua với lượt đang chạy; leo thang quyền/IDOR.
P3: grok-web gặp tín hiệu Cloudflare/thử thách truy cập ⇒ KHÔNG gọi
    `dien`/`bam`/`vuot_thu_thach` (ranh giới: không vượt thử thách chống bot).

Đối chứng đột biến (đã chạy tay, ghi trong KET-QUA.md): đưa bản lỗi cũ vào thì
các test tương ứng ĐỎ. Mọi máy chủ/trình duyệt đều GIẢ; chuỗi bí mật là GIẢ.
"""

from __future__ import annotations

import asyncio
import importlib.util
import json
import sys
import types
from pathlib import Path

import pytest

from app import khoa_khach, khoi_phuc_phien as kp, tu_lam_moi
from app.khoi_phuc_phien import KetQuaKhoiPhuc, TrinhDuyetGia
from app.tai_khoan_hang_loat import BiMatTam, DongDaTach
from test_web2api_nv88_api import MODULE_ID, QT, moi_truong as nv88_api  # noqa: F401

GOC = Path(__file__).resolve().parents[1]


# ───────────── P1: thử lại tự động có chặn trên bền ─────────────

class ModuleHetCach:
    """Module giả kiểu *-web: phiên cũ chết (401 ở tầng a); tầng (b) có nhưng
    KHÔNG có mật khẩu đã lưu ⇒ bị BỎ QUA (không đốt ngân sách b); không có
    tầng (c) ⇒ mỗi lượt rơi tầng (d) «hết cách»."""

    manifest = {"id": "mod-gia-p1"}

    def __init__(self):
        self.song = False
        self.so_lan_a = 0
        self.so_lan_b = 0

    async def lam_moi_phien(self, khoa):
        self.so_lan_a += 1
        if self.song:
            return KetQuaKhoiPhuc(True, tang="a")
        return KetQuaKhoiPhuc(False, tang="a", ma_loi="het_han", ma_trang_thai=401,
                              nguon_loi="nha_cung_cap", nguyen_nhan="phien_bi_tu_choi")

    def mat_khau_da_luu(self, khoa):
        return None

    async def dang_nhap_tu_dong(self, tai_khoan, trinh_duyet):
        self.so_lan_b += 1
        return KetQuaKhoiPhuc(False, tang="b", ma_trang_thai=401)


@pytest.fixture
def moi_truong_p1(tmp_path, monkeypatch):
    monkeypatch.setenv("WEB2API_DATA", str(tmp_path / "data"))
    monkeypatch.setenv("WEB2API_TU_LAM_MOI_BAT", "1")
    monkeypatch.setenv("WEB2API_TU_LAM_MOI_NGHI_GIAY", "0")
    monkeypatch.setattr(kp, "mo_novnc_mac_dinh", lambda *_: None)
    monkeypatch.setattr(tu_lam_moi, "_tao_trinh_duyet", None)
    tu_lam_moi._lan_kich_cuoi.clear()
    yield
    tu_lam_moi._lan_kich_cuoi.clear()


def _kich_mot_luot(mod, khoa):
    """Một lần đường chat báo lỗi phiên (đường tự động thật)."""
    async def chay():
        task = tu_lam_moi.bao_loi_phien(mod, khoa)
        if task is not None:
            await task
        return task
    return asyncio.run(chay())


def test_p1_thu_lai_tu_dong_thanh_cong_thi_xoa_can_nguoi(moi_truong_p1):
    mod = ModuleHetCach()
    assert _kich_mot_luot(mod, "khoa-p1") is not None
    tt = kp.lay_trang_thai("mod-gia-p1", "khoa-p1")
    assert tt["can_nguoi"] is True and tt["hong_d_lien_tiep"] == 1
    # Người không làm gì; phiên tự sống lại (ví dụ cookie được làm mới ở nơi khác).
    mod.song = True
    assert _kich_mot_luot(mod, "khoa-p1") is not None
    tt = kp.lay_trang_thai("mod-gia-p1", "khoa-p1")
    assert tt["can_nguoi"] is False, "khôi phục thành công mà vẫn kẹt cần người"
    assert tt["hong_d_lien_tiep"] == 0 and tt["hong_b_lien_tiep"] == 0
    assert kp.ly_do_dung("mod-gia-p1", "khoa-p1") is None


def test_p1_vuot_tran_thi_dung_ke_ca_sau_khoi_dong_lai(moi_truong_p1):
    mod = ModuleHetCach()
    for _ in range(6):
        _kich_mot_luot(mod, "khoa-p1b")
    # Lượt đầu + đúng HONG_D_TOI_DA - 1 lượt tiếp tục; tầng (b) không chạy
    # lần nào (thiếu mật khẩu) nên trần cũ HONG_B_TOI_DA không bao giờ tới.
    assert mod.so_lan_a == kp.HONG_D_TOI_DA
    assert mod.so_lan_b == 0
    tt = kp.lay_trang_thai("mod-gia-p1", "khoa-p1b")
    assert tt["can_nguoi"] is True and tt["hong_d_lien_tiep"] == kp.HONG_D_TOI_DA
    assert tt["hong_b_lien_tiep"] == 0

    # «Khởi động lại»: mọi mốc nghỉ/single-flight trong RAM trắng, nạp lại cả
    # bộ máy khôi phục từ mã nguồn; chỉ còn trạng thái bền trên đĩa.
    tu_lam_moi._lan_kich_cuoi.clear()
    kp._LUOT_DANG_CHAY.clear()
    spec = importlib.util.spec_from_file_location("kp_khoi_dong_lai_p1", Path(kp.__file__))
    moi = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = moi
    try:
        spec.loader.exec_module(moi)
        assert moi._co_the_tiep_tuc_sau_can_nguoi(
            "mod-gia-p1", "khoa-p1b", moi.lay_trang_thai("mod-gia-p1", "khoa-p1b")) is False
    finally:
        sys.modules.pop(spec.name, None)
    for _ in range(3):
        assert _kich_mot_luot(mod, "khoa-p1b") is None
    assert mod.so_lan_a == kp.HONG_D_TOI_DA


def test_p1_can_nguoi_vi_captcha_khong_duoc_tiep_tuc(moi_truong_p1):
    """Chỉ «hết cách» mới được thêm lượt; CAPTCHA/2FA (màn hình cần người)
    thì dừng hẳn, đường tự động không chạm module nữa."""
    mod = ModuleHetCach()

    async def man_hinh(khoa):
        mod.so_lan_a += 1
        return KetQuaKhoiPhuc(False, tang="a", can_nguoi=True)
    mod.lam_moi_phien = man_hinh
    _kich_mot_luot(mod, "khoa-p1c")
    assert mod.so_lan_a == 1
    for _ in range(3):
        assert _kich_mot_luot(mod, "khoa-p1c") is None
    assert mod.so_lan_a == 1


# ───────────── P2: «Đã xử lý xong» gỡ được chốt ─────────────

def _module_kieu_web(client):
    """Module provider đang chạy, cho giống *-web: khai thông tin tài khoản
    và tầng (a) chỉ kiểm phiên CŨ đã lưu — sau khi người đăng nhập tay qua
    noVNC, phiên cũ vẫn chết (phiên mới nằm trong hồ sơ trình duyệt)."""
    mod = client.app.state.so.dang_chay[MODULE_ID]
    mod.liet_ke_tai_khoan = lambda: [{"khoa": "khoa-can-nguoi",
                                      "email": "ban-gia-p2@example.com",
                                      "ho_so": "0123456789abcdef"}]

    async def phien_cu_van_chet(khoa):
        return KetQuaKhoiPhuc(False, tang="a", ma_loi="het_han", ma_trang_thai=401)
    mod.lam_moi_phien = phien_cu_van_chet
    return mod


@pytest.mark.parametrize("nv88_api", ["khong-tu-lam-moi"], indirect=True)
def test_p2_dang_nhap_tay_roi_bam_da_xu_ly_xong_thi_go_duoc(nv88_api):
    _module_kieu_web(nv88_api)
    kp.dat_can_nguoi(MODULE_ID, "khoa-can-nguoi")
    assert kp.ly_do_dung(MODULE_ID, "khoa-can-nguoi") == "can_nguoi"
    r = nv88_api.post("/api/tai-khoan/khoi-phuc/xoa-can-nguoi", headers=QT,
                      json={"module_id": MODULE_ID, "khoa": "khoa-can-nguoi"})
    assert r.status_code == 200, r.text
    assert r.json() == {"ok": True}
    tt = kp.lay_trang_thai(MODULE_ID, "khoa-can-nguoi")
    assert tt["can_nguoi"] is False and tt["hong_b_lien_tiep"] == 0


@pytest.mark.parametrize("nv88_api", ["khong-tu-lam-moi"], indirect=True)
def test_p2_dang_co_luot_khoi_phuc_thi_409_khong_dua(nv88_api):
    _module_kieu_web(nv88_api)
    kp.dat_can_nguoi(MODULE_ID, "khoa-can-nguoi")
    with kp.giu_luot(MODULE_ID, "khoa-song") as ly_do:
        assert ly_do is None  # lượt của tài khoản KHÁC không chặn
        r = nv88_api.post("/api/tai-khoan/khoi-phuc/xoa-can-nguoi", headers=QT,
                          json={"module_id": MODULE_ID, "khoa": "khoa-can-nguoi"})
        assert r.status_code == 200, r.text
    kp.dat_can_nguoi(MODULE_ID, "khoa-can-nguoi")
    # Giữ lượt đúng tài khoản (như lượt khôi phục đang chạy): không gỡ, 409.
    kp._LUOT_DANG_CHAY.add((MODULE_ID, "khoa-can-nguoi"))
    try:
        r = nv88_api.post("/api/tai-khoan/khoi-phuc/xoa-can-nguoi", headers=QT,
                          json={"module_id": MODULE_ID, "khoa": "khoa-can-nguoi"})
    finally:
        kp._LUOT_DANG_CHAY.discard((MODULE_ID, "khoa-can-nguoi"))
    assert r.status_code == 409, r.text
    assert r.json()["error"]["code"] == "dang_chay"
    assert kp.lay_trang_thai(MODULE_ID, "khoa-can-nguoi")["can_nguoi"] is True


@pytest.mark.parametrize("nv88_api", ["khong-tu-lam-moi"], indirect=True)
def test_p2_xoa_can_nguoi_khong_khoa_401_khoa_khach_403(nv88_api):
    _module_kieu_web(nv88_api)
    kp.dat_can_nguoi(MODULE_ID, "khoa-can-nguoi")
    than = {"module_id": MODULE_ID, "khoa": "khoa-can-nguoi"}
    assert nv88_api.post("/api/tai-khoan/khoi-phuc/xoa-can-nguoi", json=than).status_code == 401
    _, khoa = khoa_khach.tao_khoa("Khách giả P2", ["chat"])
    r = nv88_api.post("/api/tai-khoan/khoi-phuc/xoa-can-nguoi", json=than,
                      headers={"Authorization": f"Bearer {khoa}"})
    assert r.status_code == 403, r.text
    assert kp.lay_trang_thai(MODULE_ID, "khoa-can-nguoi")["can_nguoi"] is True


@pytest.mark.parametrize("nv88_api", ["khong-tu-lam-moi"], indirect=True)
def test_p2_xoa_can_nguoi_idor_khoa_hoac_module_khac_404(nv88_api):
    _module_kieu_web(nv88_api)
    kp.dat_can_nguoi(MODULE_ID, "khoa-la-cua-nguoi-khac")
    for than in ({"module_id": MODULE_ID, "khoa": "khoa-la-cua-nguoi-khac"},
                 {"module_id": "module-khong-co", "khoa": "khoa-can-nguoi"}):
        r = nv88_api.post("/api/tai-khoan/khoi-phuc/xoa-can-nguoi", headers=QT, json=than)
        assert r.status_code == 404, r.text
    # Không ghi gì cho khoá không thuộc module.
    assert kp.lay_trang_thai(MODULE_ID, "khoa-la-cua-nguoi-khac")["can_nguoi"] is True


@pytest.mark.parametrize("nv88_api", ["khong-tu-lam-moi"], indirect=True)
def test_p10_route_khoi_phuc_cung_chan_tren_ben(nv88_api):
    """Đường quản trị `/khoi-phuc` dùng CÙNG quy tắc chốt: sau tầng (d) «hết
    cách» được thêm lượt trong ngân sách, rồi dừng ở chặn trên bền."""
    mod = nv88_api.app.state.so.dang_chay[MODULE_ID]
    dem = {"a": 0}
    goc = mod.lam_moi_phien

    async def dem_a(khoa):
        dem["a"] += 1
        return await goc(khoa)
    mod.lam_moi_phien = dem_a
    # «khoa-can-nguoi»: phiên chết (401), không có mật khẩu/khoá kế → tầng (d).
    for _ in range(4):
        r = nv88_api.post("/api/tai-khoan/khoi-phuc", headers=QT,
                          json={"module_id": MODULE_ID, "khoa": "khoa-can-nguoi"})
        assert r.status_code == 200, r.text
        assert r.json()["tang"] == "d", r.json()
    assert dem["a"] == kp.HONG_D_TOI_DA
    assert kp.lay_trang_thai(MODULE_ID, "khoa-can-nguoi")["hong_d_lien_tiep"] == kp.HONG_D_TOI_DA


# ───────────── P3: grok-web gặp Cloudflare → không điền/bấm ─────────────

def _grok():
    ten_goi = "grok_web_p3_chot_test"
    thu_muc = GOC / "modules" / "grok-web"
    for ten in [t for t in list(sys.modules) if t == ten_goi or t.startswith(ten_goi + ".")]:
        del sys.modules[ten]
    goi = types.ModuleType(ten_goi)
    goi.__path__ = [str(thu_muc)]
    sys.modules[ten_goi] = goi
    for ten_tep in ("client", "converter", "module"):
        spec = importlib.util.spec_from_file_location(
            f"{ten_goi}.{ten_tep}", thu_muc / f"{ten_tep}.py")
        m = importlib.util.module_from_spec(spec)
        sys.modules[f"{ten_goi}.{ten_tep}"] = m
        spec.loader.exec_module(m)
    manifest = json.loads((thu_muc / "manifest.json").read_text(encoding="utf-8"))
    return sys.modules[f"{ten_goi}.module"].Module(dict(manifest))


@pytest.mark.parametrize("tin_hieu", ["cloudflare", "thu_thach_truy_cap"])
@pytest.mark.parametrize("duong", ["dang_nhap", "tang_b"])
def test_p3_grok_cloudflare_khong_dien_khong_bam(tmp_path, monkeypatch, tin_hieu, duong):
    monkeypatch.setenv("WEB2API_DATA", str(tmp_path / "data"))
    mod = _grok()
    td = TrinhDuyetGia(trang={"https://grok.com/sign-in": {
        "tin_hieu": [tin_hieu], "vuot_thu_thach_thanh_cong": True, "cookie": {}}})
    mk = BiMatTam("mat-khau-gia-p3")
    if duong == "dang_nhap":
        kq = asyncio.run(mod.dang_nhap(
            DongDaTach(dong=1, email="ban-gia-p3@example.com", loai="mat_khau",
                       mat_khau=mk), trinh_duyet=td))
        assert not kq.thanh_cong and kq.ma_loi == "can_nguoi"
    else:
        kq = asyncio.run(mod.dang_nhap_tu_dong(
            kp.TaiKhoanCanKhoiPhuc("khoa-gia-p3", "ban-gia-p3@example.com", mk), td))
        assert not kq.thanh_cong and kq.can_nguoi
    assert not any(hd[0] in ("dien", "bam", "vuot_thu_thach") for hd in td.hanh_dong), \
        td.hanh_dong
    assert mk.da_xoa()
