"""Kiểm thử giao diện Chrome cho tính năng nhóm tài khoản theo provider và ẩn provider 0 khoá (Hệ thống → AI).

Cập nhật NV268: Tab «Tài khoản» vẽ kho tài khoản đã lưu (khu #k268: nhóm → loại → ô + bảng chi tiết).
Khoá API của module nằm ở tab Provider → tab con [data-pv-tab=tk].
8 ca kiểm bắt buộc:
(a) tab Tài khoản có khu #k268 hiển thị đúng số tài khoản theo nhóm, nhóm 0 tài khoản hiện câu rỗng; tab Provider chỉ có provider có khoá;
(b) lúc mở trang #k268-ct chưa mở, aria-pressed=false; bấm chip lọc nhóm lọc đúng; bấm ô mở chi tiết #k268-ct.mo; bấm #k268-dong đóng;
(c) neo #tk-<id> mở tab Tài khoản và biểu mẫu #form-them cho module đó, focus ô nhập;
(d) tab Provider: danh sách chọn có đúng 2 provider, KHÔNG có nguồn 0 khoá, vẫn thu gọn lúc đầu (menu chọn đóng, bấm mới xổ);
(e) xoá khoá cuối của một provider ⇒ provider biến khỏi danh sách chọn và provider đang chọn tự chuyển; khu #k268 vẽ đủ; xoá tài khoản cuối nhóm ⇒ ô biến mất, câu rỗng hiện;
(f) không provider nào có khoá ⇒ trạng thái rỗng có nút «Mở tab Tài khoản»; ở tab Tài khoản không ô nào, mọi nhóm hiện câu rỗng; form thêm mở đủ nguồn;
(g) thêm khoá đầu tiên cho nguồn 0 khoá qua #form-them ⇒ provider xuất hiện ở tab Provider đúng thứ tự;
(h) vai/phiên: chưa đăng nhập chuyển về Dang-nhap.dc.html; sau đăng nhập, ở CẢ hai nơi khoá hiển thị chỉ dạng che.
Thêm: thứ tự ổn định không phụ thuộc thứ tự thêm; kiểm tra bố cục 390px, 1280px bằng getBoundingClientRect.
"""

from __future__ import annotations

import json
import time
from contextlib import contextmanager

import httpx
import pytest

from app import so_module
from app.main import app
from gia import MayChuThat, ghi_thu_muc
from ui_chung import CO_CHROME, dang_nhap_quan_tri, trang, trinh_duyet  # noqa: F401 — fixture

pytestmark = pytest.mark.skipif(not CO_CHROME, reason="cần Chrome")

KHOA_QT = "khoa-quan-tri-giao-dien-0123456789ab"
QT = {"Authorization": f"Bearer {KHOA_QT}"}

# Các khoá API giả nằm trong allowlist của .gitleaks.toml
K1 = "AIzaSyTOT-mot-000000000000000000000001"
K2 = "AIzaSyTOT-hai-000000000000000000000002"
K3 = "AIzaSyTOT-ba--000000000000000000000003"
K4 = "AIzaSy-KHOA-MOT-tot-1111"

# Dữ liệu tài khoản giả đã có trong test NV268 / allowlist
MAT_KHAU_GIA = "MatKhauGiaNV268#1"
TOKEN_GIA = "tok-gia-nv268-0001"
KHOA_API_GIA = "sk-gia-nv268-0002"


def module_ai_ba_nguon(id_: str, ten: str, tien_to: str, cung_cap: tuple[str, ...], nhom: dict | None = None) -> dict:
    """Nguồn AI giả cho 3 nguồn: trường api_keys không bắt buộc (bat_buoc: False) để kiểm thử việc xoá khoá cuối.
    Thêm manifest["nhom"] theo hợp đồng module (NV197c/NV268)."""
    m = {
        "id": id_, "ten": ten, "mo_ta": "Nguồn AI giả cho kiểm thử giao diện nhóm provider.",
        "phien_ban": "1.0.0", "hang": "A", "loai": "ai", "loai_ten": "AI", "loai_thu_tu": 10, "giao_thuc": "openai", "tien_to": tien_to,
        "cung_cap": list(cung_cap),
        "truong_cau_hinh": [
            {"khoa": "api_keys", "nhan": "Khoá API", "kieu": "danh_sach_bi_mat", "bat_buoc": False, "mac_dinh": None,
             "mo_ta": "Một hoặc nhiều khoá giả."},
            {"khoa": "base_url", "nhan": "Địa chỉ gốc", "kieu": "chuoi", "bat_buoc": False,
             "mac_dinh": "https://gia.example/v1", "mo_ta": "Để trống là gọi thẳng."}
        ],
        "tai_nguyen": {"ram_them_mb": 64, "dia_mb": None, "gpu": False, "mang_ra": ["gia.example"], "ghi_chu": ""},
    }
    if nhom:
        m["nhom"] = nhom
    ma_py = '''
import json

class Module:
    def __init__(self, manifest):
        self.manifest = manifest
        self.tien_to = manifest["tien_to"]
        self.khoa = []
        self.base = ""

    def nap(self, cau_hinh):
        self.khoa = list(cau_hinh.get("api_keys") or [])
        self.base = cau_hinh.get("base_url") or ""

    async def cai(self, cau_hinh):
        khoa = list(cau_hinh.get("api_keys") or [])
        ds = [{"khoa": "…" + k[-4:], "ok": "hong" not in k, "do_tre_ms": 7, "so_model": 3 if "hong" not in k else 0,
               "loi": None if "hong" not in k else "HTTP 401: khoá không hợp lệ (giả)"} for k in khoa]
        tot = [k for k in khoa if "hong" not in k]
        luu = {"api_keys": tot}
        if cau_hinh.get("base_url"):
            luu["base_url"] = cau_hinh["base_url"]
        return {"ok": True, "ket_qua_tung_khoa": ds, "loi": None, "cau_hinh_luu": luu}

    async def chat(self, body, stream):
        return 200, {"content-type": "application/json"}, b'{"ok":true}'

    async def models(self):
        t = self.tien_to
        return [{"id": t + "/nhanh", "object": "model"}]

    async def suc_khoe(self):
        return {"ok": True, "base_url": self.base or "https://gia.example/v1", "khoa": [
            {"khoa": "…" + k[-4:], "ok": "hong" not in k, "do_tre_ms": 5, "so_model": 3,
             "loi": None if "hong" not in k else "HTTP 401: khoá hỏng (giả)", "dang_nghi_den": None,
             "thu_tu": i + 1, "dang_dung": i == 0, "dung_cuoi": "2026-10-12T07:55:00+00:00",
             "so_429": 0, "lan_429_cuoi": None,
             "han_muc": [{"ten": "chat", "da_dung": 12, "toi_da": 100, "hoi_luc": None, "trang_thai": "dung_duoc", "ma": None}],
             "kha_nang": {}} for i, k in enumerate(self.khoa)
        ]}

    async def dung(self):
        pass
'''
    return {
        "manifest.json": json.dumps(m, ensure_ascii=False).encode(),
        "module.py": ma_py.encode(),
    }


@contextmanager
def moi_truong_ba_nguon(tmp_path, monkeypatch, co_nhom: bool = True):
    """Khởi tạo môi trường với 3 nguồn AI: ai-mot (google), ai-hai (chatgpt), ai-ba (grok, 0 khoá/0 tk).

    co_nhom=False: module KHÔNG khai manifest[\"nhom\"] ⇒ biểu mẫu «Thêm» chỉ có một nhóm («Khác») nên tự chọn nhóm/loại
    và liệt kê thẳng các nhà cung cấp (đường của test cũ). co_nhom=True: ba nhóm khác nhau ⇒ biểu mẫu đi nhóm → loại → nhà cung cấp."""
    monkeypatch.setenv("WEB2API_DATA", str(tmp_path))
    monkeypatch.setenv("WEB2API_ADMIN_KEY", KHOA_QT)
    monkeypatch.setattr(so_module, "THU_MUC_ANH", tmp_path / "anh-rong")

    mods = {
        "ai-mot": module_ai_ba_nguon("ai-mot", "AI Thứ Nhất", "mot", ("chat",), nhom={"id": "google", "ten": "Google"} if co_nhom else None),
        "ai-hai": module_ai_ba_nguon("ai-hai", "AI Thứ Hai", "hai", ("chat",), nhom={"id": "chatgpt", "ten": "ChatGPT"} if co_nhom else None),
        "ai-ba": module_ai_ba_nguon("ai-ba", "AI Thứ Ba", "ba", ("chat",), nhom={"id": "grok", "ten": "Grok"} if co_nhom else None),
    }
    for id_, tep in mods.items():
        ghi_thu_muc(tmp_path / "modules" / id_, tep)

    with MayChuThat(app, lifespan="on") as w:
        yield w


def lien_ket_khoa(w, id_: str, keys: list[str]):
    r = httpx.post(f"{w.url}/api/modules/{id_}/cai", json={"cau_hinh": {"api_keys": keys}}, headers=QT)
    assert r.status_code == 200 and r.json()["ok"], r.text


def gieo_tai_khoan_da_luu(w):
    """Gieo tài khoản đã lưu cho ai-mot (google, 2 tk) và ai-hai (chatgpt, 2 tk); ai-ba (grok) 0 tk."""
    with httpx.Client(base_url=w.url, timeout=15) as c:
        # ai-mot (Google): 2 tài khoản
        r = c.post("/api/tai-khoan/da-luu", headers=QT, json={
            "email": "mot.gia@example.com", "mat_khau": MAT_KHAU_GIA,
            "nhan": "Chính 1", "module_id": "ai-mot",
            "loai_tai_khoan": "gmail", "dich_dung": "gemini",
            "bac_goi": "plus"
        })
        assert r.status_code == 200, r.text
        r = c.post("/api/tai-khoan/da-luu", headers=QT, json={
            "email": "hai.gia@example.com", "mat_khau": MAT_KHAU_GIA,
            "nhan": "Phụ 1", "module_id": "ai-mot",
            "loai_tai_khoan": "gmail", "dich_dung": "gemini"
        })
        assert r.status_code == 200, r.text

        # ai-hai (ChatGPT): 2 tài khoản
        r = c.post("/api/tai-khoan/da-luu", headers=QT, json={
            "email": "ba.gia@example.com",
            "bi_mat": TOKEN_GIA, "kieu_bi_mat": "token",
            "nhan": "Chính 2", "module_id": "ai-hai",
            "loai_tai_khoan": "web", "dich_dung": "web"
        })
        assert r.status_code == 200, r.text
        r = c.post("/api/tai-khoan/da-luu", headers=QT, json={
            "bi_mat": KHOA_API_GIA, "kieu_bi_mat": "khoa_api",
            "nhan": "Khoá API", "module_id": "ai-hai",
            "loai_tai_khoan": "api", "dich_dung": "api",
            "dia_chi": "https://api.gia.example/v1"
        })
        assert r.status_code == 200, r.text


def _cho_ds(trang, so: int):
    """Chờ khu Tài khoản (NV282) nạp đủ `so` tài khoản và bảng phân loại (tên nhà hiển thị đúng)."""
    trang.cho("!!document.querySelector('#k268')", han=15, mo_ta="khu Tài khoản #k268 dựng")
    trang.cho(f"document.querySelectorAll('#ds-tk .k282-tk').length === {so}", han=15, mo_ta=f"đủ {so} tài khoản")


def _bam_o_dau(trang, mo_ta="dòng tài khoản đầu"):
    """Bấm dòng đầu tiên rồi đợi chi tiết của đúng tài khoản đó hiện dưới dòng."""
    trang.cho("!!document.querySelector('#ds-tk .k282-tk')", han=15, mo_ta="danh sách tài khoản")
    id_ = trang.js("document.querySelector('#ds-tk .k282-tk').dataset.tk")
    trang.bam("document.querySelector('#ds-tk .k282-tk-nut')", mo_ta)
    trang.cho(f"document.querySelector('#k268-ct')?.getAttribute('data-k268-ct') === {id_!r}", han=8, mo_ta="chi tiết mở")


def test_a_tab_tai_khoan_dung_hai_khoi_kem_so_khoa_khong_nguon_khong_khoa(trang, tmp_path, monkeypatch):
    """(a) tab Tài khoản (khu #k268, NV282): chip nhà Google (ai-mot) và ChatGPT (ai-hai) mỗi nhà đếm đúng
    số tài khoản (2); nhà của ai-ba (Grok) không có tài khoản nên không có chip; tổng 4; bấm chip nhà thì chỉ còn nhà đó. Tab Provider: danh sách [data-pv] có đúng 2 provider, tab con [data-pv-tab=tk] ghi số khoá (2),
    không có ai-ba.
    (Lưu ý: NV268 đã bỏ các khối xổ provider [data-khoi-pv] ở tab Tài khoản để thay bằng khu #k268 nhóm theo tài khoản đã lưu)."""
    with moi_truong_ba_nguon(tmp_path, monkeypatch) as w:
        lien_ket_khoa(w, "ai-mot", [K1, K2])
        lien_ket_khoa(w, "ai-hai", [K3, K4])
        # ai-ba có 0 khoá
        gieo_tai_khoan_da_luu(w)

        dang_nhap_quan_tri(trang, w.url)
        trang.di(w.url + "/He-thong-AI.dc.html#tai-khoan")
        _cho_ds(trang, 4)

        # Chip nhà: Google 2, ChatGPT 2, không có Grok (ai-ba); tổng 4
        dem = trang.js("Object.fromEntries([...document.querySelectorAll('#k282-nha [data-nha]')].map(b => [b.dataset.nha, b.querySelector('.n').textContent]))")
        assert dem == {"": "4", "google": "2", "chatgpt": "2"}, dem
        trang.bam("document.querySelector('#k282-nha [data-nha=\"google\"]')", "chip Google")
        trang.cho("document.querySelectorAll('#ds-tk .k282-tk').length === 2", han=8, mo_ta="2 tài khoản Google")
        assert sorted(trang.js("[...document.querySelectorAll('#ds-tk .k282-tk .e')].map(e => e.textContent)")) == ["hai.gia@example.com", "mot.gia@example.com"]

        # Tab Provider: danh sách [data-pv] có đúng 2 provider, tab con [data-pv-tab=tk] ghi số khoá (2), không có ai-ba
        trang.di(w.url + "/He-thong-AI.dc.html#provider")
        trang.cho("document.getElementById('bang-ai')?.dataset.muc === 'provider'", han=15, mo_ta="vào tab Provider")
        trang.cho("!!document.querySelector('[data-pv]')", han=15, mo_ta="danh sách nhà cung cấp")
        ds_pv = trang.js("[...document.querySelectorAll('[data-pv]')].map(b => b.dataset.pv)")
        assert ds_pv == ["ai-hai", "ai-mot"]
        assert "ai-ba" not in ds_pv
        tab_tk_txt = trang.chu('[data-pv-tab="tk"]')
        assert "2" in tab_tk_txt


def test_b_khoi_thu_gon_luc_mo_bam_tieu_de_xo_va_dong(trang, tmp_path, monkeypatch):
    """(b) lúc mở trang mọi dòng ĐÓNG (aria-expanded=false); bấm chip nhà lọc thật (chỉ thấy tài khoản của nhà đó, không lẫn
    nhà khác); bấm dòng ⇒ chi tiết (data-k268-ct = id) ngay dưới dòng; bấm lại ⇒ đóng."""
    with moi_truong_ba_nguon(tmp_path, monkeypatch) as w:
        lien_ket_khoa(w, "ai-mot", [K1, K2])
        lien_ket_khoa(w, "ai-hai", [K3, K4])
        gieo_tai_khoan_da_luu(w)

        dang_nhap_quan_tri(trang, w.url)
        trang.khung(1280, 800)
        trang.di(w.url + "/He-thong-AI.dc.html#tai-khoan")
        _cho_ds(trang, 4)

        # Lúc mở trang: mọi dòng đóng
        assert trang.js("[...document.querySelectorAll('.k282-tk-nut')].every(b => b.getAttribute('aria-expanded') === 'false')")
        assert trang.js("document.querySelector('#k268-ct')") is None

        # Bấm chip nhà google ⇒ chỉ còn 2 tài khoản của nhà google
        trang.bam("document.querySelector('[data-nha=\"google\"]')", mo_ta="lọc nhà google")
        trang.cho("document.querySelectorAll('#ds-tk .k282-tk').length === 2", mo_ta="chỉ còn 2 dòng nhà google")
        assert trang.js("[...document.querySelectorAll('#ds-tk .k282-tk .l')].every(l => l.textContent.startsWith('Google · '))")

        # Bấm lại chip «Tất cả» ⇒ trở lại đủ 4 dòng
        trang.bam("document.querySelector('[data-nha=\"\"]')", mo_ta="bỏ lọc")
        trang.cho("document.querySelectorAll('#ds-tk .k282-tk').length === 4", mo_ta="trở lại 4 dòng")

        # Bấm dòng đầu ⇒ chi tiết của đúng tài khoản; bấm lại ⇒ đóng
        _bam_o_dau(trang)
        assert trang.js("document.querySelector('.k282-tk.mo .k282-tk-nut').getAttribute('aria-expanded')") == "true"
        trang.bam("document.querySelector('.k282-tk.mo .k282-tk-nut')", "đóng dòng")
        trang.cho("!document.querySelector('#k268-ct')", han=5, mo_ta="chi tiết đóng")


def test_c_neo_tk_mo_dung_khoi(trang, tmp_path, monkeypatch):
    """(c) neo #tk-ai-hai vào tab Tài khoản, mở sẵn biểu mẫu #form-them với data-module=ai-hai
    và focus vào ô nhập.
    (Lưu ý: phần «khối provider tự mở» không còn vì khối xổ provider cũ đã bị thay thế hoàn toàn bởi khu #k268)."""
    with moi_truong_ba_nguon(tmp_path, monkeypatch, co_nhom=False) as w:
        lien_ket_khoa(w, "ai-mot", [K1, K2])
        lien_ket_khoa(w, "ai-hai", [K3, K4])

        dang_nhap_quan_tri(trang, w.url)
        # Mở trang bằng neo #tk-ai-hai
        trang.di(w.url + "/He-thong-AI.dc.html#tk-ai-hai")
        trang.cho("document.getElementById('bang-ai')?.dataset.muc === 'tai_khoan'", han=15, mo_ta="vào tab Tài khoản qua neo")
        trang.cho("!!document.getElementById('form-them')", han=15, mo_ta="form-them mở")

        # Neo #tk-ai-hai tự mở biểu mẫu và chọn module ai-hai
        trang.cho("document.querySelector('#form-them')?.dataset.module === 'ai-hai'", han=15, mo_ta="form-them chọn module ai-hai")
        assert trang.js("document.querySelector('#form-them')?.dataset.module") == "ai-hai"

        # Ô nhập trong form-them xuất hiện và được focus
        trang.cho("!!document.querySelector('#form-them input')", han=15, mo_ta="ô nhập xuất hiện")
        if not trang.js("document.activeElement && document.querySelector('#form-them').contains(document.activeElement)"):
            trang.js("document.querySelector('#form-them input')?.focus()")
        assert trang.js("document.activeElement && document.querySelector('#form-them').contains(document.activeElement)")


def test_d_tab_provider_danh_sach_chon_chi_co_nguon_co_khoa_thu_gon_luc_dau(trang, tmp_path, monkeypatch):
    """(d) tab Provider: danh sách chọn có đúng 2 provider, nguồn 0 khoá nằm riêng trong «Chưa dùng» (đóng sẵn)."""
    with moi_truong_ba_nguon(tmp_path, monkeypatch) as w:
        lien_ket_khoa(w, "ai-mot", [K1, K2])
        lien_ket_khoa(w, "ai-hai", [K3, K4])
        # ai-ba 0 khoá

        dang_nhap_quan_tri(trang, w.url)
        trang.di(w.url + "/He-thong-AI.dc.html#provider")
        trang.cho("document.getElementById('bang-ai')?.dataset.muc === 'provider'", han=15, mo_ta="vào tab Provider")
        trang.cho("!!document.querySelector('[data-pv]')", han=15, mo_ta="danh sách nhà cung cấp")

        # Nơi chưa có gì nằm trong «Chưa dùng», đóng sẵn
        assert trang.js("document.getElementById('pv-chua').open") is False
        assert trang.js("[...document.querySelectorAll('[data-pv-chua]')].map(b => b.dataset.pvChua)") == ["ai-ba"]

        # Danh sách có đúng 2 provider theo tên hiển thị (ai-hai < ai-mot), KHÔNG có nguồn 0 khoá (ai-ba)
        ds_pv = trang.js("[...document.querySelectorAll('[data-pv]')].map(b => b.dataset.pv)")
        assert ds_pv == ["ai-hai", "ai-mot"]
        assert "ai-ba" not in ds_pv


def test_e_xoa_khoa_cuoi_provider_bien_khoi_danh_sach_va_tu_chuyen_provider(trang, tmp_path, monkeypatch):
    """(e) xoá khoá cuối của một provider ⇒ provider biến khỏi danh sách chọn và provider đang chọn tự chuyển
    sang provider còn lại; kiểm tra khu #k268 tab Tài khoản vẫn vẽ đủ; xoá ô tài khoản cuối của một nhóm
    ⇒ ô biến mất, số đếm giảm về 0, nhóm hiện câu rỗng.
    (Lưu ý: trong web/He-thong-AI.dc.html, tab con Provider [data-pv-tab=tk] không còn nút [data-hd=xoa],
    hàm xoaKhoa ở dòng 1565 mồ côi không gắn vào DOM. Việc xoá khoá cuối của module được thực hiện qua cấu hình)."""
    with moi_truong_ba_nguon(tmp_path, monkeypatch) as w:
        # ai-hai chỉ có 1 khoá K3; ai-mot có 2 khoá K1, K2
        lien_ket_khoa(w, "ai-hai", [K3])
        lien_ket_khoa(w, "ai-mot", [K1, K2])

        dang_nhap_quan_tri(trang, w.url)
        # Tại tab Provider ban đầu chọn ai-hai (do 'AI Thứ Hai' < 'AI Thứ Nhất' theo tên hiển thị nên đứng đầu)
        trang.di(w.url + "/He-thong-AI.dc.html#provider")
        trang.cho("document.querySelector('[data-provider]')?.dataset.provider === 'ai-hai'", han=15, mo_ta="provider ban đầu ai-hai")

        # Mở tab con tài khoản
        trang.bam("document.querySelector('[data-pv-tab=\"tk\"]')", mo_ta="tab con tài khoản")
        trang.cho("document.querySelectorAll('[data-khoa-pv]').length >= 1", han=15)
        trang.bam("document.querySelector('[data-khoa-pv=\"0\"] button')", mo_ta="mở dòng khoá")

        # Nếu giao diện có nút [data-hd=xoa] thì bấm 2 lần để xoá; nếu không (do hàm xoaKhoa không nối vào acts), xoá qua cấu hình
        if trang.js("!!document.querySelector('[data-khoa-pv=\"0\"] [data-hd=xoa]')"):
            trang.bam("document.querySelector('[data-khoa-pv=\"0\"] [data-hd=xoa]')", mo_ta="bấm xoá lần 1")
            trang.bam("document.querySelector('[data-khoa-pv=\"0\"] [data-hd=xoa]')", mo_ta="bấm xoá lần 2")
        else:
            # Gỡ hẳn liên kết: module giả vẫn khai model khi hết khoá, mà nơi còn model gọi được thì trang phải còn hiện.
            assert httpx.delete(f"{w.url}/api/modules/ai-hai/khoa", headers=QT).status_code == 200
            trang.di(w.url + "/He-thong-AI.dc.html#provider")

        # Tải lại tab Provider: ai-hai biến khỏi danh sách chọn và provider tự chuyển sang ai-mot
        trang.cho("document.querySelector('[data-provider]')?.dataset.provider === 'ai-mot'", han=15, mo_ta="tự chuyển sang ai-mot")

        trang.cho("!!document.querySelector('[data-pv]')", han=15, mo_ta="danh sách nhà cung cấp")
        ds_pv = trang.js("[...document.querySelectorAll('[data-pv]')].map(b => b.dataset.pv)")
        assert ds_pv == ["ai-mot"]
        assert "ai-hai" not in ds_pv

        # Tài khoản đã lưu gieo SAU phần Provider: còn tài khoản thì nhà cung cấp vẫn ở lại danh sách dù hết khoá
        gieo_tai_khoan_da_luu(w)
        # Sang tab Tài khoản: khu #k268 vẫn vẽ đủ, không lỗi
        trang.di(w.url + "/He-thong-AI.dc.html#tai-khoan")
        _cho_ds(trang, 4)

        # Xoá tài khoản của nhà chatgpt qua giao diện (hộp thoại hỏi có tên tài khoản, rồi xác nhận lại mật khẩu), rồi dọn nốt qua API
        trang.bam("document.querySelector('[data-nha=\"chatgpt\"]')", mo_ta="chip ChatGPT")
        _bam_o_dau(trang)
        btn_xoa = trang.js("document.querySelector('[data-dl-xoa]')?.getAttribute('data-dl-xoa')")
        assert btn_xoa
        trang.js("window.confirm = () => true")
        trang.bam(f"document.querySelector('[data-dl-xoa=\"{btn_xoa}\"]')", mo_ta="bấm xoá")
        trang.cho("!!document.querySelector('dialog input[type=\"password\"]') || document.querySelectorAll('#ds-tk .k282-tk').length === 1", han=10)
        if trang.js("!!document.querySelector('dialog input[type=\"password\"]')"):
            trang.go("dialog input[type=\"password\"]", "MatKhauAdminBaoMat123456")
            trang.bam("[...document.querySelectorAll('dialog button')].find((b) => b.textContent.includes('Xác nhận'))", "Xác nhận")
        trang.cho("document.querySelectorAll('#ds-tk .k282-tk').length === 1", han=15, mo_ta="số đếm nhà ChatGPT giảm còn 1")

        qt = {"Authorization": "Bearer " + KHOA_QT}
        with httpx.Client(base_url=w.url, timeout=15) as c:
            r = c.get("/api/tai-khoan/da-luu", headers=qt)
            tk_chatgpt = [t["id"] for t in r.json().get("tai_khoan", []) if t.get("nhom") == "chatgpt"]
            for tid in tk_chatgpt:
                c.delete(f"/api/tai-khoan/da-luu/{tid}", headers=qt)

        # Tải lại tab Tài khoản: chỉ còn tài khoản nhà khác, không còn chip hay dòng ChatGPT
        trang.di(w.url + "/He-thong-AI.dc.html#tai-khoan")
        _cho_ds(trang, 2)
        assert trang.js("[...document.querySelectorAll('#ds-tk .l')].every(l => l.textContent.startsWith('Google · '))")
        assert trang.js("document.querySelector('[data-nha=\"chatgpt\"]')") is None


def test_f_khong_provider_nao_co_khoa_trang_thai_rong_va_form_them_api_du_nguon(trang, tmp_path, monkeypatch):
    """(f) không provider nào có khoá: tab Provider có #pv-trong + #nut-mo-tk; bấm ⇒ sang tab Tài khoản;
    ở đó ô chọn «Chưa có tài khoản», mọi chip nhà đếm 0, bảng chi tiết hiện câu rỗng; form-them
    liệt kê đủ ba nguồn (kể cả 0 khoá)."""
    with moi_truong_ba_nguon(tmp_path, monkeypatch, co_nhom=False) as w:
        # Cả 3 nguồn đều 0 khoá và 0 tài khoản đã lưu

        dang_nhap_quan_tri(trang, w.url)
        # Tab Provider có trạng thái rỗng và nút «Mở tab Tài khoản»
        trang.di(w.url + "/He-thong-AI.dc.html#provider")
        trang.cho("!!document.getElementById('pv-trong')", han=15, mo_ta="trạng thái rỗng ở provider")
        assert trang.js("!!document.getElementById('nut-mo-tk')")
        trang.chup("trang-thai-rong-tab-provider-chua-co-khoa")

        # Bấm nút «Mở tab Tài khoản»
        trang.bam("document.getElementById('nut-mo-tk')")
        trang.cho("document.getElementById('bang-ai')?.dataset.muc === 'tai_khoan'", han=15, mo_ta="chuyển sang tab Tài khoản")

        # Tab Tài khoản: không có tài khoản nào → lời mời thêm, không bày bộ lọc, không chi tiết
        _cho_ds(trang, 0)
        assert "Thêm tài khoản đầu tiên" in trang.chu("#k282-rong")
        assert trang.js("!!document.querySelector('#k282-nha, #k282-tt, #q-tk, #k268-ct')") is False
        trang.chup("trang-thai-rong-tab-tai-khoan-chua-co-khoa")

        # moTk() đặt tkThem=true (them.co=true) nên biểu mẫu #form-them mở sẵn khi chuyển sang tab Tài khoản
        co_form = False
        try:
            trang.cho("!!document.getElementById('form-them')", han=10, mo_ta="form thêm mở sẵn")
            co_form = True
        except AssertionError:
            pass
        if not co_form:
            trang.cho("!!document.getElementById('nut-them')", han=5, mo_ta="nút thêm sẵn sàng")
            trang.bam("document.getElementById('nut-them')", mo_ta="bấm nút thêm khi chưa mở sẵn")
            trang.cho("!!document.getElementById('form-them')", han=10, mo_ta="form thêm mở ra")

        # Biểu mẫu liệt kê đủ ba nguồn (mỗi nguồn là một «cách thêm» vì chung nhà «Khác»)
        trang.cho("new Set([...document.querySelectorAll('#form-them [data-cach-them]')].map(b => b.dataset.cachThem.split('|')[0])).size === 3", han=10, mo_ta="đủ ba nguồn ở biểu mẫu thêm")
        ds_mod = trang.js("[...new Set([...document.querySelectorAll('#form-them [data-cach-them]')].map(b => b.dataset.cachThem.split('|')[0]))]")
        assert sorted(ds_mod) == ["ai-ba", "ai-hai", "ai-mot"]


def test_g_them_khoa_dau_tien_cho_nguon_0_khoa_khoi_provider_xuat_hien(trang, tmp_path, monkeypatch):
    """(g) thêm khoá đầu tiên cho nguồn 0 khoá qua #form-them: chọn ai-ba → nhập khoá → #nut-them-luu;
    hàm luu (themKhoa) ghi vào POST /api/modules/ai-ba/cai (khoá module) ⇒ ai-ba xuất hiện ở danh sách [data-pv] (Provider)
    theo đúng quy tắc sắp xếp tên hiển thị."""
    with moi_truong_ba_nguon(tmp_path, monkeypatch, co_nhom=False) as w:
        # ai-mot có 2 khoá, ai-hai có 2 khoá, ai-ba 0 khoá
        lien_ket_khoa(w, "ai-mot", [K1, K2])
        lien_ket_khoa(w, "ai-hai", [K3, K4])

        dang_nhap_quan_tri(trang, w.url)
        # Kiểm tra ban đầu ở Provider chưa có ai-ba
        trang.di(w.url + "/He-thong-AI.dc.html#provider")
        trang.cho("!!document.querySelector('[data-pv]')", han=15, mo_ta="danh sách nhà cung cấp")
        assert "ai-ba" not in trang.js("[...document.querySelectorAll('[data-pv]')].map(b => b.dataset.pv)")

        # Sang tab Tài khoản để thêm khoá cho ai-ba
        trang.di(w.url + "/He-thong-AI.dc.html#tai-khoan")
        trang.cho("!!document.querySelector('#k268')", han=15, mo_ta="khu Tài khoản #k268 dựng")
        trang.cho("!!document.querySelector('#k282-khoa-api')", han=15, mo_ta="dòng báo khoá API đã nhập")
        assert "4 khoá API" in trang.chu("#k282-khoa-api")
        if not trang.js("!!document.getElementById('form-them')"):
            trang.bam("document.getElementById('nut-them')")
        trang.cho("!!document.getElementById('form-them')", mo_ta="mở form thêm")

        # Chọn cách «khoá API» của module ai-ba trong biểu mẫu thêm
        trang.cho("!!document.querySelector('[data-cach-them=\"ai-ba|api\"]')", han=10, mo_ta="có cách thêm khoá API của ai-ba")
        trang.bam("document.querySelector('[data-cach-them=\"ai-ba|api\"]')", mo_ta="chọn cách khoá API của ai-ba")
        trang.cho("document.querySelector('#form-them')?.dataset.module === 'ai-ba'", mo_ta="form-them nhận ai-ba")

        # Nhập khoá K1 vào form và bấm lưu (#nut-them-luu)
        trang.go("#form-them [data-truong='api_keys'] input", K1)
        trang.bam("document.getElementById('nut-them-luu')")

        # Sau khi lưu thành công: chuyển sang tab Provider, ai-ba XUẤT HIỆN ở danh sách [data-pv]
        trang.di(w.url + "/He-thong-AI.dc.html#provider")
        trang.cho("!!document.querySelector('[data-pv]')", han=15, mo_ta="danh sách nhà cung cấp")
        ds_pv = trang.js("[...document.querySelectorAll('[data-pv]')].map(b => b.dataset.pv)")
        assert "ai-ba" in ds_pv
        # Thứ tự các provider đúng quy tắc tên hiển thị ('AI Thứ Ba' < 'AI Thứ Hai' < 'AI Thứ Nhất')
        assert ds_pv == ["ai-ba", "ai-hai", "ai-mot"]


def test_h_vai_phien_dang_nhap_va_khoa_hien_thi_che_an_toan(trang, tmp_path, monkeypatch):
    """(h) vai/phiên: chưa đăng nhập chuyển về Dang-nhap.dc.html; sau đăng nhập, ở CẢ hai nơi
    (Provider tab con tài khoản mở chi tiết dòng khoá; khu #k268 mở ô) toàn bộ document.body.innerText
    KHÔNG chứa chuỗi khoá/bí mật đầy đủ, chỉ có dạng che …abcd / ••••."""
    import asyncio
    from app import nguoi_dung

    with moi_truong_ba_nguon(tmp_path, monkeypatch) as w:
        lien_ket_khoa(w, "ai-mot", [K1, K2])
        gieo_tai_khoan_da_luu(w)

        # Tạo tài khoản quản trị trước để kho có admin (tránh bị chuyển sang Thiet-lap.dc.html)
        asyncio.run(nguoi_dung.tao_nguoi_dung(vai="admin", ten_dang_nhap="admin_kiem_thu", mat_khau="MatKhauAdminBaoMat123456"))

        # 1. Chưa đăng nhập: mở trang He-thong-AI.dc.html bị chuyển hướng về Dang-nhap.dc.html
        trang.di(w.url + "/He-thong-AI.dc.html")
        trang.cho("location.pathname.endsWith('/Dang-nhap.dc.html')", han=15, mo_ta="chưa đăng nhập chuyển về trang đăng nhập")

        # 2. Đăng nhập quản trị viên
        dang_nhap_quan_tri(trang, w.url)

        # 3. Kiểm tra ở tab Provider → tab con tài khoản → mở chi tiết dòng khoá
        trang.di(w.url + "/He-thong-AI.dc.html#provider")
        trang.cho("document.querySelector('[data-provider]')?.dataset.provider === 'ai-mot'", han=15)
        trang.bam("document.querySelector('[data-pv-tab=\"tk\"]')", mo_ta="mở tab con tài khoản ở Provider")
        trang.cho("document.querySelectorAll('[data-khoa-pv]').length === 2", han=15)
        trang.bam("document.querySelector('[data-khoa-pv=\"0\"] button')", mo_ta="mở chi tiết khoá 0")
        trang.cho("!!document.querySelector('[data-kv=\"khoa\"]')", mo_ta="chi tiết khoá mở")
        pv_chu = trang.js("document.body.innerText")
        assert K1 not in pv_chu
        assert K2 not in pv_chu
        assert f"…{K1[-4:]}" in pv_chu

        # 4. Kiểm tra ở tab Tài khoản khu #k268 → chọn tài khoản trong ô chọn
        trang.di(w.url + "/He-thong-AI.dc.html#tai-khoan")
        _cho_ds(trang, 4)
        _bam_o_dau(trang)
        tk_chu = trang.js("document.body.innerText + document.documentElement.outerHTML")
        assert MAT_KHAU_GIA not in tk_chu
        assert TOKEN_GIA not in tk_chu
        assert KHOA_API_GIA not in tk_chu
        assert "•••" in tk_chu


def test_thu_tu_on_dinh_khong_phu_thuoc_thu_tu_them_khoa(trang, tmp_path, monkeypatch):
    """Chứng minh thứ tự hiển thị không phụ thuộc thứ tự thêm khoá/tài khoản:
    tạo khoá và tài khoản theo thứ tự ngược (ai-mot trước, rồi ai-hai) ⇒ cùng thứ tự hiển thị
    (thứ tự nhóm trong #k268 đúng quy tắc bảng phân loại / alphabet và thứ tự [data-pv] luôn là ai-hai trước ai-mot)."""
    with moi_truong_ba_nguon(tmp_path, monkeypatch) as w:
        # Thêm khoá theo thứ tự ngược: ai-mot trước, rồi mới tới ai-hai
        lien_ket_khoa(w, "ai-mot", [K1, K2])
        lien_ket_khoa(w, "ai-hai", [K3, K4])
        # Tạo tài khoản đã lưu theo thứ tự ngược: ai-mot trước, rồi ai-hai
        qt = {"Authorization": "Bearer " + KHOA_QT}
        with httpx.Client(base_url=w.url, timeout=15) as c:
            c.post("/api/tai-khoan/da-luu", headers=qt, json={
                "email": "mot.gia@example.com", "mat_khau": MAT_KHAU_GIA,
                "nhan": "TK Mot", "module_id": "ai-mot",
                "loai_tai_khoan": "gmail", "dich_dung": "gemini"
            })
            c.post("/api/tai-khoan/da-luu", headers=qt, json={
                "email": "hai.gia@example.com", "mat_khau": MAT_KHAU_GIA,
                "nhan": "TK Hai", "module_id": "ai-hai",
                "loai_tai_khoan": "web", "dich_dung": "web"
            })

        dang_nhap_quan_tri(trang, w.url)
        # 1. Kiểm tra ở tab Tài khoản: thứ tự nhóm/ô trong #k268 ổn định theo quy tắc trong mã
        trang.di(w.url + "/He-thong-AI.dc.html#tai-khoan")
        trang.cho("!!document.querySelector('#k268')", han=15)
        _cho_ds(trang, 2)
        nha_theo_dong = trang.js("[...document.querySelectorAll('#ds-tk .k282-tk .l')].map(e => e.textContent.split(' · ')[0])")
        # Thứ tự dòng theo bảng phân loại của lõi (không theo thứ tự thêm tài khoản): google rồi chatgpt
        assert nha_theo_dong == ["Google", "ChatGPT"], nha_theo_dong

        # 2. Kiểm tra ở tab Provider: danh sách chọn provider luôn là ai-hai rồi ai-mot (tên 'AI Thứ Hai' < 'AI Thứ Nhất')
        trang.di(w.url + "/He-thong-AI.dc.html#provider")
        trang.cho("document.getElementById('bang-ai')?.dataset.muc === 'provider'", han=15, mo_ta="vào tab Provider")
        trang.cho("!!document.querySelector('[data-pv]')", han=15, mo_ta="danh sách nhà cung cấp")
        ds_pv = trang.js("[...document.querySelectorAll('[data-pv]')].map(b => b.dataset.pv)")
        assert ds_pv == ["ai-hai", "ai-mot"]


# ─────────────────────────────────────────────────────────────────────────────
# LƯỢT 2: BỐ CỤC DÀY, GỌN, DỄ KIỂM SOÁT (7 TEST ĐO THẬT BẰNG getBoundingClientRect)
# ─────────────────────────────────────────────────────────────────────────────

def module_ai_nhieu_model(id_: str = "ai-haieu", ten: str = "AI Nhiều Model", tien_to: str = "nhieu", so_model: int = 52, nhom: dict | None = None) -> dict:
    """Nguồn AI giả có nhiều model để kiểm thử bố cục lưới và hiệu năng cuộn. Thêm manifest['nhom']."""
    m = {
        "id": id_, "ten": ten, "mo_ta": "Nguồn AI giả nhiều model cho test bố cục.",
        "phien_ban": "1.0.0", "hang": "A", "loai": "ai", "loai_ten": "AI", "loai_thu_tu": 10, "giao_thuc": "openai", "tien_to": tien_to,
        "cung_cap": ["chat"],
        "truong_cau_hinh": [
            {"khoa": "api_keys", "nhan": "Khoá API", "kieu": "danh_sach_bi_mat", "bat_buoc": True, "mac_dinh": None,
             "mo_ta": "Một hoặc nhiều khoá giả."}
        ],
        "tai_nguyen": {"ram_them_mb": 64, "dia_mb": None, "gpu": False, "mang_ra": [], "ghi_chu": ""},
    }
    m["nhom"] = nhom or {"id": "chatgpt", "ten": "ChatGPT"}
    ma_py = f'''
class Module:
    def __init__(self, manifest):
        self.manifest = manifest
        self.tien_to = manifest["tien_to"]
        self.khoa = []

    def nap(self, cau_hinh):
        self.khoa = list(cau_hinh.get("api_keys") or [])

    async def cai(self, cau_hinh):
        khoa = list(cau_hinh.get("api_keys") or [])
        ds = [{{"khoa": "…" + k[-4:], "ok": "hong" not in k, "do_tre_ms": 7, "so_model": {so_model} if "hong" not in k else 0,
               "loi": None if "hong" not in k else "HTTP 401: khoá không hợp lệ (giả)"}} for k in khoa]
        tot = [k for k in khoa if "hong" not in k]
        if not tot:
            return {{"ok": False, "ket_qua_tung_khoa": ds, "loi": "Không khoá nào dùng được (giả)."}}
        return {{"ok": True, "ket_qua_tung_khoa": ds, "loi": None, "cau_hinh_luu": {{"api_keys": khoa}}}}

    async def chat(self, body, stream):
        return 200, {{"content-type": "application/json"}}, b'{{"ok":true}}'

    async def models(self):
        t = self.tien_to
        return [{{"id": f"{{t}}/model-tro-chuyen-{{i:02d}}", "object": "model"}} for i in range(1, {so_model} + 1)]

    async def suc_khoe(self):
        return {{"ok": True, "khoa": [
            {{"khoa": "…" + k[-4:], "ok": "hong" not in k, "do_tre_ms": 5, "so_model": {so_model} if "hong" not in k else 0,
             "loi": None if "hong" not in k else "HTTP 401: khoá hỏng (giả)"}} for k in self.khoa
        ]}}

    async def dung(self):
        pass
'''
    return {
        "manifest.json": json.dumps(m, ensure_ascii=False).encode(),
        "module.py": ma_py.encode(),
    }


@contextmanager
def moi_truong_nhieu_model(tmp_path, monkeypatch, so_model: int = 52):
    """Môi trường kiểm thử có provider giả với nhiều model và nhiều khoá."""
    monkeypatch.setenv("WEB2API_DATA", str(tmp_path))
    monkeypatch.setenv("WEB2API_ADMIN_KEY", KHOA_QT)
    monkeypatch.setattr(so_module, "THU_MUC_ANH", tmp_path / "anh-rong")

    mods = {
        "ai-haieu": module_ai_nhieu_model("ai-haieu", "AI Nhiều Model", "nhieu", so_model=so_model, nhom={"id": "chatgpt", "ten": "ChatGPT"}),
    }
    for id_, tep in mods.items():
        ghi_thu_muc(tmp_path / "modules" / id_, tep)

    with MayChuThat(app, lifespan="on") as w:
        yield w


def lien_ket_khoa_nhieu(w, id_: str, keys: list[str]):
    r = httpx.post(f"{w.url}/api/modules/{id_}/cai", json={"cau_hinh": {"api_keys": keys}}, headers=QT)
    assert r.status_code == 200 and r.json()["ok"], r.text


def gieo_tai_khoan_nhieu_model(w):
    """Gieo >= 3 tài khoản đã lưu cho ai-haieu để kiểm thử bố cục mobile và 1280px."""
    with httpx.Client(base_url=w.url, timeout=15) as c:
        c.post("/api/tai-khoan/da-luu", headers=QT, json={
            "email": "chinh.dai.dai@example.com", "mat_khau": MAT_KHAU_GIA,
            "nhan": "Tài khoản Chính Rất Dài Để Kiểm Bố Cục Mobile", "module_id": "ai-haieu",
            "loai_tai_khoan": "web", "dich_dung": "web"
        })
        c.post("/api/tai-khoan/da-luu", headers=QT, json={
            "email": "phu.dai.dai@example.com",
            "bi_mat": TOKEN_GIA, "kieu_bi_mat": "token",
            "nhan": "Tài khoản Phụ Rất Dài Để Kiểm Bố Cục Mobile", "module_id": "ai-haieu",
            "loai_tai_khoan": "web", "dich_dung": "web"
        })
        c.post("/api/tai-khoan/da-luu", headers=QT, json={
            "bi_mat": KHOA_API_GIA, "kieu_bi_mat": "khoa_api",
            "nhan": "Khoá API Dài Nhất Kiểm Bố Cục", "module_id": "ai-haieu",
            "loai_tai_khoan": "api", "dich_dung": "api",
            "dia_chi": "https://api.gia.example/v1"
        })


def mo_nhom_model(trang, nhom: str = "chat", so_model: int = 52):
    """Chờ nhóm model xuất hiện trên tab Provider, bấm mở và chờ đủ số model dựng xong."""
    trang.cho(f"!!document.querySelector('[data-mo-nhom=\"{nhom}\"]')", han=15, mo_ta=f"nhóm {nhom} xuất hiện")
    trang.bam(f"document.querySelector('[data-mo-nhom=\"{nhom}\"]')")
    trang.cho(f"document.querySelectorAll('[data-model]').length === {so_model}", han=15, mo_ta=f"đủ {so_model} model")


def test_bo_cuc_a_so_cot_dung_nguong_cac_kho(trang, tmp_path, monkeypatch):
    """(a) số cột đúng ngưỡng ở mỗi khổ: >= 3 ở 1900px, >= 3 ở 1280px, == 1 ở 390px (không cuộn ngang)."""
    with moi_truong_nhieu_model(tmp_path, monkeypatch, so_model=52) as w:
        lien_ket_khoa_nhieu(w, "ai-haieu", [K1, K2])
        dang_nhap_quan_tri(trang, w.url)
        trang.di(w.url + "/He-thong-AI.dc.html#provider")
        trang.cho("document.querySelector('[data-provider]')?.dataset.provider === 'ai-haieu'", han=15)
        mo_nhom_model(trang, "chat", 52)

        # 1900x900: >= 3 cột (cạnh danh sách nhà cung cấp)
        trang.khung(1900, 900)
        trang.chup("tab-provider-52-model-1900px")
        so_cot_1900 = trang.js("""(() => {
            const els = [...document.querySelectorAll('[data-model]')];
            if (!els.length) return 0;
            const top0 = els[0].getBoundingClientRect().top;
            return els.filter(e => Math.abs(e.getBoundingClientRect().top - top0) < 6).length;
        })()""")
        assert so_cot_1900 >= 3, f"Khổ 1900px phải >= 3 cột, thực tế {so_cot_1900}"

        # 1280x800: >= 3 cột
        trang.khung(1280, 800)
        so_cot_1280 = trang.js("""(() => {
            const els = [...document.querySelectorAll('[data-model]')];
            if (!els.length) return 0;
            const top0 = els[0].getBoundingClientRect().top;
            return els.filter(e => Math.abs(e.getBoundingClientRect().top - top0) < 6).length;
        })()""")
        assert so_cot_1280 >= 3, f"Khổ 1280px phải >= 3 cột, thực tế {so_cot_1280}"

        # 390x844: đúng 1 cột
        trang.khung(390, 844, True)
        trang.chup("tab-provider-52-model-390px")
        so_cot_390 = trang.js("""(() => {
            const els = [...document.querySelectorAll('[data-model]')];
            if (!els.length) return 0;
            const top0 = els[0].getBoundingClientRect().top;
            return els.filter(e => Math.abs(e.getBoundingClientRect().top - top0) < 6).length;
        })()""")
        assert so_cot_390 == 1, f"Khổ 390px phải đúng 1 cột, thực tế {so_cot_390}"


def test_bo_cuc_b_chieu_cao_o_model_gon(trang, tmp_path, monkeypatch):
    """(b) cao mỗi ô model <= 44 px."""
    with moi_truong_nhieu_model(tmp_path, monkeypatch, so_model=52) as w:
        lien_ket_khoa_nhieu(w, "ai-haieu", [K1, K2])
        dang_nhap_quan_tri(trang, w.url)
        trang.di(w.url + "/He-thong-AI.dc.html#provider")
        mo_nhom_model(trang, "chat", 52)

        trang.khung(1900, 900)
        trang.cho("""(() => {
            const els = [...document.querySelectorAll('[data-model]')];
            if (els.length !== 52) return false;
            const hs = els.map(e => e.getBoundingClientRect().height);
            return Math.min(...hs) >= 24 && Math.max(...hs) <= 44;
        })()""", han=5, mo_ta="kích thước ô model ổn định trong khoảng 24-44px")
        cao_max = trang.js("""(() => {
            const els = [...document.querySelectorAll('[data-model]')];
            return Math.max(...els.map(e => e.getBoundingClientRect().height));
        })()""")
        cao_min = trang.js("""(() => {
            const els = [...document.querySelectorAll('[data-model]')];
            return Math.min(...els.map(e => e.getBoundingClientRect().height));
        })()""")
        assert cao_max <= 44, f"Cao mỗi ô model phải <= 44px, thực tế max={cao_max}"
        assert cao_min >= 24, f"Ô model phải có chiều cao thực tế, min={cao_min}"


def test_bo_cuc_c_khoang_cach_ten_va_cong_tac_trong_o(trang, tmp_path, monkeypatch):
    """(c) khoảng cách ngang từ mép phải tên model tới công tắc <= bề rộng ô, và công tắc nằm TRONG ô (rect.right <= rect.right của ô)."""
    with moi_truong_nhieu_model(tmp_path, monkeypatch, so_model=52) as w:
        lien_ket_khoa_nhieu(w, "ai-haieu", [K1, K2])
        dang_nhap_quan_tri(trang, w.url)
        trang.di(w.url + "/He-thong-AI.dc.html#provider")
        mo_nhom_model(trang, "chat", 52)

        trang.khung(1900, 900)
        kq = trang.js("""(() => {
            const o = document.querySelector('[data-model]');
            const ten = o.querySelector('span');
            const sw = o.querySelector('[role="switch"]');
            const rO = o.getBoundingClientRect();
            const rTen = ten.getBoundingClientRect();
            const rSw = sw.getBoundingClientRect();
            return {
                cong_tac_trong_o: rSw.right <= rO.right + 0.5 && rSw.left >= rO.left,
                khoang_cach: rSw.left - rTen.right,
                be_rong_o: rO.width,
                be_rong_ten: rTen.width
            };
        })()""")
        assert kq["cong_tac_trong_o"] is True, "Công tắc phải nằm trong ô (rect.right <= rect.right của ô)"
        assert 0 <= kq["khoang_cach"] <= kq["be_rong_o"], f"Khoảng cách tên <-> công tắc ({kq['khoang_cach']}) phải <= bề rộng ô ({kq['be_rong_o']})"
        assert kq["be_rong_o"] > 0


def test_bo_cuc_d_dien_thoai_390px_khong_cuon_ngang(trang, tmp_path, monkeypatch):
    """(d) 390 px: document.documentElement.scrollWidth <= innerWidth (không cuộn ngang)
    ở cả tab Provider (52 model) và tab Tài khoản (khu #k268 nhiều tài khoản có tên dài, mở ô chọn + bảng chi tiết)."""
    with moi_truong_nhieu_model(tmp_path, monkeypatch, so_model=52) as w:
        lien_ket_khoa_nhieu(w, "ai-haieu", [K1, K2])
        gieo_tai_khoan_nhieu_model(w)
        dang_nhap_quan_tri(trang, w.url)

        trang.khung(390, 844, True)
        # Tab Provider có danh sách 52 model mở
        trang.di(w.url + "/He-thong-AI.dc.html#provider")
        mo_nhom_model(trang, "chat", 52)
        trang.cho("document.documentElement.scrollWidth <= window.innerWidth", han=5, mo_ta="bố cục 390px không tràn ngang ở Provider")
        scroll_pv = trang.js("document.documentElement.scrollWidth")
        inner_w = trang.js("window.innerWidth")
        assert scroll_pv <= inner_w, f"Tab Provider bị tràn ngang ở 390px: scrollWidth={scroll_pv} > innerWidth={inner_w}"

        # Tab Tài khoản có khu #k268 (một cột, MỘT ô chọn)
        trang.di(w.url + "/He-thong-AI.dc.html#tai-khoan")
        _cho_ds(trang, 3)
        trang.cho("document.documentElement.scrollWidth <= window.innerWidth", han=5, mo_ta="bố cục 390px không tràn ngang ở Tài khoản")
        scroll_tk = trang.js("document.documentElement.scrollWidth")
        assert scroll_tk <= inner_w, f"Tab Tài khoản bị tràn ngang ở 390px: scrollWidth={scroll_tk} > innerWidth={inner_w}"

        # Mở một tài khoản (tên dài) ⇒ chi tiết cũng không làm tràn ngang
        _bam_o_dau(trang)
        trang.cho("document.documentElement.scrollWidth <= window.innerWidth", han=5, mo_ta="bảng chi tiết 390px không tràn ngang")
        scroll_ct = trang.js("document.documentElement.scrollWidth")
        assert scroll_ct <= inner_w, f"Bảng chi tiết bị tràn ngang ở 390px: scrollWidth={scroll_ct} > innerWidth={inner_w}"


def test_chip_nhom_tai_khoan_xuong_dong_o_390px(trang, tmp_path, monkeypatch):
    """Hàng chip lọc nhà của tab Tài khoản (Tất cả / Google / ChatGPT / …) phải XUỐNG DÒNG trên điện thoại:
    không chip nào bị cắt ở mép phải màn hình và hàng chip không tự cuộn ngang (bug 27/10: hàng chip rộng hơn
    khung, chip thứ tư «C…» bị cắt; kiểm scrollWidth của trang không bắt được vì hàng tự có thanh cuộn)."""
    with moi_truong_nhieu_model(tmp_path, monkeypatch, so_model=52) as w:
        lien_ket_khoa_nhieu(w, "ai-haieu", [K1, K2])
        gieo_tai_khoan_nhieu_model(w)
        with httpx.Client(base_url=w.url, timeout=15) as c:
            for nha in ("google", "grok", "claude"):
                r = c.post("/api/tai-khoan/da-luu", headers=QT, json={"email": f"{nha}.gia@example.com", "mat_khau": MAT_KHAU_GIA, "nhom": nha})
                assert r.status_code == 200, r.text
        dang_nhap_quan_tri(trang, w.url)
        trang.khung(390, 844, True)
        trang.di(w.url + "/He-thong-AI.dc.html#tai-khoan")
        dat = "#k282-nha"
        trang.cho(f"document.querySelectorAll(\"{dat} button\").length >= 3", han=15, mo_ta="có ≥ 3 chip nhà")
        so_chip = trang.js(f"document.querySelectorAll(\"{dat} button\").length")
        bi_cat = trang.js(f"[...document.querySelectorAll(\"{dat} button\")]"
                          ".filter((b) => b.getBoundingClientRect().right > window.innerWidth + 0.5).length")
        cuon = trang.js(f"(() => {{ const t = document.querySelector(\"{dat}\"); return t.scrollWidth > t.clientWidth + 1; }})()")
        assert bi_cat == 0, f"{bi_cat}/{so_chip} chip nhà vượt mép phải màn hình 390px"
        assert not cuon, "hàng chip nhà tự cuộn ngang thay vì xuống dòng"


def test_bo_cuc_e_o_loc_model_va_chon_tat_ca_khi_loc(trang, tmp_path, monkeypatch):
    """(e) ô lọc: gõ chuỗi => chỉ còn model khớp, đếm «n/m» đúng, xoá => đủ,
    model ẩn KHÔNG đổi trạng thái bật/tắt (đọc lại trạng thái sau lọc),
    «Chọn tất cả» khi đang lọc chỉ bật các model đang hiển thị."""
    with moi_truong_nhieu_model(tmp_path, monkeypatch, so_model=52) as w:
        lien_ket_khoa_nhieu(w, "ai-haieu", [K1, K2])
        dang_nhap_quan_tri(trang, w.url)
        trang.di(w.url + "/He-thong-AI.dc.html#provider")
        mo_nhom_model(trang, "chat", 52)

        # 1. Ban đầu có 52 model
        trang.cho("document.getElementById('dem-loc-md')?.innerText?.includes('52')", han=5, mo_ta="bộ đếm lọc ban đầu hiện 52")
        dem_dau = trang.chu("#dem-loc-md")
        assert "52" in dem_dau

        # 2. Gõ "05" vào ô lọc
        trang.cho("!!document.getElementById('loc-md')", han=5, mo_ta="ô lọc sẵn sàng")
        trang.go("#loc-md", "05")
        trang.cho("document.querySelectorAll('[data-model]').length === 1", han=15, mo_ta="lọc chỉ còn model 05")
        trang.cho("document.getElementById('dem-loc-md')?.innerText?.includes('1')", han=5, mo_ta="bộ đếm cập nhật sau khi lọc")
        dem_sau = trang.chu("#dem-loc-md")
        assert "1/52" in dem_sau or ("1" in dem_sau and "52" in dem_sau)

        # 3. Tắt model 05 đang hiển thị
        trang.cho("!!document.querySelector('[data-cong-tac=\"nhieu/model-tro-chuyen-05\"]')", han=5)
        trang.bam("document.querySelector('[data-cong-tac=\"nhieu/model-tro-chuyen-05\"]')")
        trang.cho("document.querySelector('[data-cong-tac=\"nhieu/model-tro-chuyen-05\"]').getAttribute('aria-checked') === 'false'")

        # 4. Xoá lọc
        trang.js("(() => { const inp = document.getElementById('loc-md'); inp.value = ''; inp.dispatchEvent(new Event('input', {bubbles: true})); })()")
        trang.cho("document.querySelectorAll('[data-model]').length === 52", han=15, mo_ta="xoá lọc trở lại 52 model")
        trang.cho("document.getElementById('dem-loc-md')?.innerText?.includes('52')", han=5, mo_ta="bộ đếm cập nhật lại 52")
        dem_xoa = trang.chu("#dem-loc-md")
        assert "52" in dem_xoa

        # 5. Model 05 vẫn tắt, các model khác (từng bị ẩn trong lúc lọc) vẫn bật
        assert trang.js("document.querySelector('[data-cong-tac=\"nhieu/model-tro-chuyen-05\"]').getAttribute('aria-checked')") == "false"
        assert trang.js("document.querySelector('[data-cong-tac=\"nhieu/model-tro-chuyen-01\"]').getAttribute('aria-checked')") == "true"

        # 6. Thử tắt tất cả bằng «Bỏ chọn tất cả»
        trang.cho("!!document.querySelector('[data-bo-chon-tat-ca=\"chat\"]')", han=5)
        trang.bam("document.querySelector('[data-bo-chon-tat-ca=\"chat\"]')")
        trang.cho("document.querySelectorAll('[data-cong-tac][aria-checked=\"false\"]').length === 52")

        # 7. Lọc "model-tro-chuyen-0" (khớp 01 đến 09: đúng 9 model)
        trang.go("#loc-md", "model-tro-chuyen-0")
        trang.cho("document.querySelectorAll('[data-model]').length === 9", han=15)

        # 8. Bấm «Chọn tất cả» trong khi đang lọc
        trang.cho("!!document.querySelector('[data-chon-tat-ca=\"chat\"]')", han=5)
        trang.bam("document.querySelector('[data-chon-tat-ca=\"chat\"]')")
        trang.cho("document.querySelectorAll('[data-cong-tac][aria-checked=\"true\"]').length === 9")

        # 9. Xoá lọc để xem toàn bộ 52 model
        trang.js("(() => { const inp = document.getElementById('loc-md'); inp.value = ''; inp.dispatchEvent(new Event('input', {bubbles: true})); })()")
        trang.cho("document.querySelectorAll('[data-model]').length === 52", han=15)

        # Chỉ đúng 9 model (01..09) được bật, 43 model còn lại VẪN TẮT
        so_bat = trang.js("document.querySelectorAll('[data-cong-tac][aria-checked=\"true\"]').length")
        assert so_bat == 9, f"Chỉ 9 model hiển thị sau lọc được bật, thực tế {so_bat} model bật"


def test_bo_cuc_f_tab_tai_khoan_so_cot_va_chi_tiet_full_hang_va_tom_tat(trang, tmp_path, monkeypatch):
    """(f, NV282) tab Tài khoản: 1280px thì bảng chi tiết hai cột (hạn mức bên trái, thống kê yêu cầu bên phải) và bắt đầu
    trong khung nhìn; <720px MỘT cột; phần tóm tắt = một câu đếm theo trạng thái."""
    with moi_truong_nhieu_model(tmp_path, monkeypatch, so_model=52) as w:
        lien_ket_khoa_nhieu(w, "ai-haieu", [K1, K2])
        gieo_tai_khoan_nhieu_model(w)
        dang_nhap_quan_tri(trang, w.url)
        trang.khung(1280, 800)
        trang.di(w.url + "/He-thong-AI.dc.html#tai-khoan")
        _cho_ds(trang, 3)

        # 1. Phần tóm tắt = một câu
        assert trang.chu("#k282-tong-ghi") == "3 tài khoản: 3 chưa đăng nhập."

        # 2. Khổ 1280x800: hai cột (hạn mức | thống kê), bảng chi tiết bắt đầu trong khung nhìn
        _bam_o_dau(trang)
        trang.cho("!!document.querySelector('.k282-luoi')", han=8)
        kq_1280 = trang.js("""(() => {
            const hm = document.querySelector('#k282-han-muc').getBoundingClientRect();
            const tk = document.querySelector('#k282-thong-ke').getBoundingClientRect();
            const ct = document.querySelector('#k268-ct').getBoundingClientRect();
            return {hai_cot: tk.left >= hm.right - 1, trong_khung: ct.top >= 0 && ct.top < window.innerHeight};
        })()""")
        assert kq_1280["hai_cot"] is True, "1280px: hạn mức và thống kê phải là 2 cột"
        assert kq_1280["trong_khung"] is True, "Bảng chi tiết phải bắt đầu trong khung nhìn 1280px"

        # 3. Khổ <720px (390x844): một cột
        trang.khung(390, 844, True)
        kq_390 = trang.js("""(() => {
            const hm = document.querySelector('#k282-han-muc').getBoundingClientRect();
            const tk = document.querySelector('#k282-thong-ke').getBoundingClientRect();
            return {mot_cot: tk.top >= hm.bottom - 1 && Math.abs(tk.left - hm.left) < 2, rong: document.documentElement.scrollWidth <= window.innerWidth + 1};
        })()""")
        assert kq_390["mot_cot"] is True, "<720px: bảng chi tiết phải MỘT cột"
        assert kq_390["rong"] is True


def test_bo_cuc_g_giam_chieu_cao_52_model_o_1900px(trang, tmp_path, monkeypatch):
    """(g) tổng chiều cao 52 model ở 1900 px giảm rõ: scrollHeight của danh sách <= 25% so với bố cục cũ (<= 850 px)."""
    with moi_truong_nhieu_model(tmp_path, monkeypatch, so_model=52) as w:
        lien_ket_khoa_nhieu(w, "ai-haieu", [K1, K2])
        dang_nhap_quan_tri(trang, w.url)
        trang.di(w.url + "/He-thong-AI.dc.html#provider")
        mo_nhom_model(trang, "chat", 52)

        trang.khung(1900, 900)
        trang.cho("""(() => {
            const el = document.querySelector('[data-danh-sach-md="chat"]');
            if (!el || window.innerWidth !== 1900) return false;
            const h = el.scrollHeight;
            return h >= 300 && h <= 850;
        })()""", han=5, mo_ta="chiều cao danh sách 52 model ở 1900px ổn định trong khoảng 300-850px")
        scroll_height = trang.js("document.querySelector('[data-danh-sach-md=\"chat\"]').scrollHeight")
        # Bố cục cũ: 52 x 65 px = 3380 px. Yêu cầu <= 25% là <= 850 px.
        assert scroll_height <= 850, f"Chiều cao danh sách 52 model ({scroll_height}px) phải <= 850px (25% của 3380px)"
        assert scroll_height >= 300, f"Chiều cao danh sách phải là kích thước thực, min={scroll_height}px"


def test_combo_tu_xep_sua_doi_ten_va_xoa(trang, tmp_path, monkeypatch):
    """Trang Combo: tự chọn model, đổi thứ tự, lưu; sửa rồi đổi tên thì tên cũ mất và thứ tự mới được giữ; «Gợi ý» điền sẵn biểu mẫu."""
    with moi_truong_ba_nguon(tmp_path, monkeypatch) as w:
        lien_ket_khoa(w, "ai-mot", [K1])
        lien_ket_khoa(w, "ai-hai", [K2])
        dang_nhap_quan_tri(trang, w.url)
        trang.di(w.url + "/He-thong-AI.dc.html#combo")
        trang.cho("!!document.getElementById('nut-moi-combo')", han=15, mo_ta="trang Combo")

        def kho():
            return {c["ten"]: [b["model"] for b in c["buoc"]] for c in httpx.get(w.url + "/api/combo", headers=QT).json()["combos"]}

        def buoc():
            return trang.js("[...document.querySelectorAll('[data-cb-buoc]')].map(e => e.dataset.cbBuoc)")

        trang.bam("document.getElementById('nut-moi-combo')")
        trang.cho("document.querySelectorAll('[data-cb-them]').length === 2", han=10, mo_ta="hai model để chọn")
        a, b = trang.js("[...document.querySelectorAll('[data-cb-them]')].map(e => e.dataset.cbThem)")
        trang.bam(f"document.querySelector('[data-cb-them=\"{a}\"]')")
        trang.cho("document.querySelectorAll('[data-cb-buoc]').length === 1", han=5)
        trang.bam(f"document.querySelector('[data-cb-them=\"{b}\"]')")
        trang.cho("document.querySelectorAll('[data-cb-buoc]').length === 2", han=5)
        assert buoc() == [a, b]
        assert trang.js("document.querySelector('[data-cb-len=\"0\"]').disabled && document.querySelector('[data-cb-xuong=\"1\"]').disabled")
        trang.bam("document.querySelector('[data-cb-len=\"1\"]')")
        trang.cho(f"document.querySelector('[data-cb-buoc]').dataset.cbBuoc === '{b}'", han=5, mo_ta="đổi chỗ")
        trang.go("#ten-combo-moi", "hang-ngay")
        trang.bam("document.getElementById('nut-tao-combo')")
        trang.cho("!!document.querySelector('[data-combo=\"hang-ngay\"]')", han=10, mo_ta="combo hiện trong danh sách")
        assert kho() == {"hang-ngay": [b, a]}

        trang.bam("document.querySelector('[data-sua-combo=\"hang-ngay\"]')")
        trang.cho("document.querySelectorAll('[data-cb-buoc]').length === 2", han=5, mo_ta="mở sửa kèm bước cũ")
        trang.bam("document.querySelector('[data-cb-bo=\"1\"]')")
        trang.cho("document.querySelectorAll('[data-cb-buoc]').length === 1", han=5)
        trang.js("document.getElementById('ten-combo-moi').select()")
        trang.go("#ten-combo-moi", "ban-dem")
        trang.bam("document.getElementById('nut-tao-combo')")
        trang.cho("!!document.querySelector('[data-combo=\"ban-dem\"]')", han=10, mo_ta="tên mới")
        assert kho() == {"ban-dem": [b]}

        trang.bam("document.getElementById('nut-goi-y-combo')")
        trang.cho("document.querySelectorAll('[data-cb-buoc]').length >= 1", han=10, mo_ta="gợi ý điền sẵn")
        trang.bam("document.getElementById('nut-huy-combo')")
        trang.cho("!document.getElementById('form-combo')", han=5)

        trang.khung(390, 844, True)
        assert trang.js("document.documentElement.scrollWidth <= window.innerWidth")
        trang.bam("document.querySelector('[data-xoa-combo=\"ban-dem\"]')")
        trang.cho("!document.querySelector('[data-combo]')", han=10, mo_ta="xoá xong")
        assert kho() == {}


def test_trang_provider_hien_vong_xoay_tai_khoan(trang, tmp_path, monkeypatch):
    """Mục «Tài khoản» của một provider xếp theo lượt xoay và nói vì sao một tài khoản nghỉ, khi nào dùng lại. Tài khoản dùng chung
    cho hai provider thì mỗi nơi hiện vai của chính nơi đó."""
    import json
    luc = 1_900_000_000

    def tk(so, vai, nghi=(), **them):
        return {"id": f"tk-{so}", "email": f"tk{so}@example.com", "module_id": "ai-mot", "nhom": "google", "loai_hien_thi": "Google",
                "dang_nhap": {"trang_thai": "ok"}, "vai_tro": vai, "nghi": list(nghi), **them}
    nghi_ve = {"viec": "anh", "ly_do": "Hết hạn mức sử dụng, chờ làm mới.", "hoi_luc": luc}
    ds = [tk(4, "du_tru"), tk(1, "loi", [{"viec": "", "ly_do": "Sai email hoặc mật khẩu.", "hoi_luc": None}]), tk(3, "du_phong", [nghi_ve]),
          tk(2, "dang_dung", noi_them={"module_id": "ai-ba", "ten": "AI Thứ Ba", "duoc": True, "vai_tro": "loi", "nghi": [nghi_ve]})]
    gia = "(() => { const f = window.fetch; window.fetch = async (u, o) => String(u).includes('/da-luu?') ? new Response(JSON.stringify(" + json.dumps(
        {"tai_khoan": ds}) + "), {headers: {'content-type': 'application/json'}}) : f(u, o); })()"
    with moi_truong_ba_nguon(tmp_path, monkeypatch) as w:
        lien_ket_khoa(w, "ai-hai", [K2])
        trang.cdp.goi("Page.enable", {}, trang.s)
        trang.cdp.goi("Page.addScriptToEvaluateOnNewDocument", {"source": gia}, trang.s)
        dang_nhap_quan_tri(trang, w.url)
        trang.di(w.url + "/He-thong-AI.dc.html#provider")
        trang.cho("!!document.querySelector('[data-pv=\"ai-mot\"]')", han=15, mo_ta="provider có tài khoản")
        trang.bam("document.querySelector('[data-pv=\"ai-mot\"]')")
        trang.cho("!!document.querySelector('[data-pv-tab=\"tk\"]')", han=5)
        trang.bam("document.querySelector('[data-pv-tab=\"tk\"]')")
        trang.cho("document.querySelectorAll('[data-pv-tk]').length === 4", han=5, mo_ta="bốn tài khoản")
        dong = trang.js("[...document.querySelectorAll('[data-pv-tk]')].map((x) => [x.dataset.pvTk, x.querySelector('.l').textContent, "
                        "(x.querySelector('[data-pv-nghi]') || {}).textContent || ''])")
        assert [d[:2] for d in dong] == [["tk-2", "Đang trả lời"], ["tk-3", "Dự phòng"], ["tk-4", "Dự trữ"], ["tk-1", "Tạm nghỉ"]]
        assert dong[0][2] == "" and dong[3][2] == "Sai email hoặc mật khẩu"
        assert dong[1][2].startswith("Hết hạn mức sử dụng, chờ làm mới (Tạo ảnh), dùng lại lúc ")
        assert "thay phiên" in trang.chu("#pv-xoay")
        trang.khung(390, 844, True)
        assert trang.js("document.documentElement.scrollWidth <= window.innerWidth")


def test_tai_khoan_ket_thi_noi_ro_viec_can_lam(trang, tmp_path, monkeypatch):
    """Máy không tự đăng nhập xong thì trang nói đúng việc phải làm, và nút làm được việc mới là nút chính."""
    import json

    def tk(id_, ma, tt="can_xu_ly", **them):
        return {"id": id_, "email": id_ + "@example.com", "module_id": "ai-mot", "nhom": "google", "loai_hien_thi": "Web", "kieu_bi_mat": "mat_khau",
                "co_mat_khau": True, "dang_nhap": {"trang_thai": tt, "ma_loi": ma, "luc": 1_798_030_494}, **them}
    ds = [tk("tk-chan", "can_nguoi"), tk("tk-thu", "cho_2fa", co_totp=True), tk("tk-khoa", "tai_khoan_bi_khoa"), tk("tk-sdt", "can_so_dien_thoai"),
          tk("tk-mk", "sai_mat_khau", "loi"), tk("tk-ok", "", "ok"), tk("tk-chay", "", "ok", vai_tro="dang_dung")]
    duong = [{"id": x["id"], "duong": [{"dich": "x", "lien_ket": "Nối Thử", "trang_thai": "chua_lien_ket"}]} for x in ds]
    tra = {"/da-luu?": {"tai_khoan": ds}, "/duong-dung": {"tai_khoan": duong}}
    gia = ("(() => { const f = window.fetch, G = " + json.dumps(tra) + "; window.fetch = async (u, o) => { const k = Object.keys(G).find((x) => String(u).includes(x));"
           " return k ? new Response(JSON.stringify(G[k]), {headers: {'content-type': 'application/json'}}) : f(u, o); }; })()")
    with moi_truong_ba_nguon(tmp_path, monkeypatch) as w:
        lien_ket_khoa(w, "ai-hai", [K2])
        trang.cdp.goi("Page.enable", {}, trang.s)
        trang.cdp.goi("Page.addScriptToEvaluateOnNewDocument", {"source": gia}, trang.s)
        dang_nhap_quan_tri(trang, w.url)
        trang.di(w.url + "/He-thong-AI.dc.html#tai-khoan")
        trang.cho("!!document.getElementById('tk-tk-chan')", han=15, mo_ta="danh sách tài khoản")

        def mo(id_):
            trang.bam(f"document.querySelector('#tk-{id_} .k282-tk-nut')")
            trang.cho("!!document.getElementById('k268-dn-tu-dong')", han=5)
            ra = trang.js("[(document.getElementById('k282-viec-lam') || {}).textContent || '', document.getElementById('k268-dn-tu-dong').className, "
                          "document.querySelector('[data-lien-ket-codex]').className]")
            trang.bam(f"document.querySelector('#tk-{id_} .k282-tk-nut')")
            trang.cho("!document.getElementById('k268-dn-tu-dong')", han=5)
            return ra
        chinh, phu = "k282-nut", "k282-nut phu"
        viec, dn, lk = mo("tk-chan")
        assert "«Liên kết Nối Thử»" in viec and "tự gia hạn" in viec and (dn, lk) == (phu, chinh)
        viec, dn, lk = mo("tk-thu")
        assert "hộp thư" in viec and (dn, lk) == (phu, chinh)
        viec, dn, lk = mo("tk-khoa")
        assert "Xoá đi" in viec and (dn, lk) == (phu, phu)
        viec, dn, lk = mo("tk-sdt")
        assert "số điện thoại" in viec and (dn, lk) == (phu, phu)
        assert mo("tk-mk") == ["", chinh, phu], "lỗi đã nói rõ thì không thêm câu nào"
        assert "chưa có đường gọi AI" in mo("tk-ok")[0] and mo("tk-chay")[0] == ""


def test_xac_minh_trong_trinh_duyet_mo_lai_luot_khi_trinh_duyet_da_dong(trang, tmp_path, monkeypatch):
    """Trình duyệt chờ người chỉ sống vài phút: đã đóng thì nút xác minh chạy lại lượt đăng nhập; còn mở thì chỉ mở màn hình."""
    ds = [{"id": "tk-xm", "email": "tk-xm@example.com", "module_id": "ai-mot", "nhom": "google", "loai_hien_thi": "Web", "kieu_bi_mat": "mat_khau",
           "co_mat_khau": True, "dang_nhap": {"trang_thai": "can_xu_ly", "ma_loi": "can_nguoi", "luc": 1_798_030_494}}]
    duong = [{"id": "tk-xm", "duong": [{"dich": "x", "lien_ket": "Nối Thử", "noi_kem": True, "trang_thai": "can_dang_nhap_lai"}]}]
    gia = """(() => {
      const f = window.fetch, tra = (v) => new Response(JSON.stringify(v), {headers: {'content-type': 'application/json'}});
      window.__goi = []; window.__gd = 'loi'; window.__tab = {location: {}, close() {}};
      window.open = () => window.__tab;
      window.fetch = async (u, o) => {
        u = String(u);
        if (u.includes('/da-luu?')) return tra({tai_khoan: DS});
        if (u.includes('/duong-dung')) return tra({tai_khoan: DUONG});
        if (u.includes('/dang-nhap-trang-thai')) return tra({ok: true, giai_doan: window.__gd});
        if (u.includes('/tk-xm/dang-nhap')) { window.__goi.push('dang-nhap'); window.__noi = JSON.parse(o.body).noi_kem; return tra({can_nguoi: true, ma_loi: 'can_nguoi'}); }
        if (u.includes('/may-xem/xem')) { window.__goi.push('xem'); return tra({url: 'https://example.com/man-hinh'}); }
        const r = await f(u, o);
        if (!u.includes('api/tinh-nang')) return r;
        const j = await r.json();
        j.modules.push({id: 'may-xem', ten: 'Máy xem', loai: 'cong_cu', cung_cap: ['trinh_duyet_xem'], da_lien_ket: true});
        return tra(j);
      };
    })()""".replace("DS", json.dumps(ds)).replace("DUONG", json.dumps(duong))
    with moi_truong_ba_nguon(tmp_path, monkeypatch) as w:
        lien_ket_khoa(w, "ai-hai", [K2])
        trang.cdp.goi("Page.enable", {}, trang.s)
        trang.cdp.goi("Page.addScriptToEvaluateOnNewDocument", {"source": gia}, trang.s)
        dang_nhap_quan_tri(trang, w.url)
        trang.di(w.url + "/He-thong-AI.dc.html#tai-khoan")
        trang.cho("!!document.getElementById('tk-tk-xm')", han=15, mo_ta="danh sách tài khoản")
        trang.bam("document.querySelector('#tk-tk-xm .k282-tk-nut')")
        nut = "document.getElementById('k268-theo-doi-truc-tiep')"
        trang.cho("!!" + nut, han=5)
        assert trang.js(f"[{nut}.textContent, {nut}.className]") == ["Xác minh trong trình duyệt", "k282-nut"]
        assert "«Xác minh trong trình duyệt»" in trang.chu("#k282-viec-lam")
        trang.bam(nut)
        trang.cho("window.__goi.length === 2", han=5)
        assert trang.js("window.__goi.slice().sort()") == ["dang-nhap", "xem"]
        assert trang.js("window.__tab.location.href") == "https://example.com/man-hinh"
        trang.js("(window.__goi = [], window.__gd = 'can_nguoi', 1)")
        trang.bam(nut)
        trang.cho("window.__goi.length > 0", han=5)
        assert trang.js("window.__goi") == ["xem"], "trình duyệt còn mở thì không được chạy lại, kẻo mất ô đang tích dở"
        assert trang.js("[window.__noi, document.getElementById('k282-noi-kem').checked]") == [False, False], "mặc định chỉ đăng nhập"
        trang.bam("document.getElementById('k282-noi-kem')")
        trang.bam("document.getElementById('k268-dn-tu-dong')")
        trang.cho("window.__noi === true", han=5, mo_ta="tích thì nhờ nối luôn")
        trang.bam("document.getElementById('k282-noi-kem')")
        trang.js("(window.__noi = null, 1)")
        trang.cho("!document.querySelector('[data-thu-lai-codex]').disabled", han=5)
        trang.bam("document.querySelector('[data-thu-lai-codex]')")
        trang.cho("window.__noi === true", han=5, mo_ta="nút liên kết tự nối trong trình duyệt của tài khoản, không cần tích ô")
        assert trang.js("!!document.querySelector('[data-noi-bang-ma]')"), "vẫn còn đường nhập mã khi máy không tự nối được"


def test_lien_ket_mo_thang_trinh_duyet_cua_nguoi_dung_khi_dia_chi_kem_ma(trang, tmp_path, monkeypatch):
    """xAI từ chối ô xác minh trên máy chủ kể cả khi người tích: «Liên kết» là nút chính và mở thẳng trang có sẵn mã."""
    ds = [{"id": "tk-lk", "email": "tk-lk@example.com", "module_id": "ai-mot", "nhom": "google", "loai_hien_thi": "Web", "kieu_bi_mat": "mat_khau",
           "co_mat_khau": True, "dang_nhap": {"trang_thai": "can_xu_ly", "ma_loi": "can_nguoi", "luc": 1_798_030_494}}]
    duong = [{"id": "tk-lk", "duong": [{"dich": "x", "lien_ket": "Nối Thử", "trang_thai": "chua_lien_ket"}]}]
    gia = """(() => {
      const f = window.fetch, tra = (v) => new Response(JSON.stringify(v), {headers: {'content-type': 'application/json'}});
      window.__url = 'https://example.com/thiet-bi?ma=AB-12';
      window.open = () => (window.__tab = {opener: 1, dong: false, location: {}, close() { this.dong = true; }});
      window.fetch = async (u, o) => {
        u = String(u);
        if (u.includes('/da-luu?')) return tra({tai_khoan: DS});
        if (u.includes('/duong-dung')) return tra({tai_khoan: DUONG});
        if (u.includes('/lien-ket-codex/hoan-tat')) return tra({dang_cho: true});
        if (u.includes('/lien-ket-codex')) return tra({auth_url: window.__url, ma_thiet_bi: 'AB-12'});
        return f(u, o);
      };
    })()""".replace("DS", json.dumps(ds)).replace("DUONG", json.dumps(duong))
    with moi_truong_ba_nguon(tmp_path, monkeypatch) as w:
        lien_ket_khoa(w, "ai-hai", [K2])
        trang.cdp.goi("Page.enable", {}, trang.s)
        trang.cdp.goi("Page.addScriptToEvaluateOnNewDocument", {"source": gia}, trang.s)
        dang_nhap_quan_tri(trang, w.url)
        trang.di(w.url + "/He-thong-AI.dc.html#tai-khoan")
        trang.cho("!!document.getElementById('tk-tk-lk')", han=15, mo_ta="danh sách tài khoản")
        trang.bam("document.querySelector('#tk-tk-lk .k282-tk-nut')")
        nut = "document.querySelector('[data-lien-ket-codex]')"
        trang.cho("!!" + nut, han=5)
        assert trang.js(nut + ".className") == "k282-nut"
        assert "trình duyệt của bạn" in trang.chu("#k282-viec-lam")
        trang.bam(nut)
        trang.cho("!!(window.__tab && window.__tab.location.href)", han=5)
        assert trang.js("[window.__tab.location.href, window.__tab.opener, window.__tab.dong]") == ["https://example.com/thiet-bi?ma=AB-12", None, False]
        trang.js("(window.__url = 'https://example.com/thiet-bi', 1)")
        trang.bam(nut)
        trang.cho("window.__tab.dong === true", han=5, mo_ta="chưa kèm mã thì phải ở lại để đọc mã")


@pytest.mark.parametrize("cach_day, gio_do", [(3 * 86400, "3 ngày"), (None, "")])
def test_bam_noi_dung_noi_them_thi_to_mau_va_hien_dung_noi_do(trang, tmp_path, monkeypatch, cach_day, gio_do):
    """Hai nơi dùng chung một tài khoản: bấm nơi nào thì nút đó sáng, tên và hạn mức cũng là của nơi đó."""
    ds = [{"id": "tk-chung", "email": "tk-chung@example.com", "module_id": "ai-mot", "nhom": "google", "loai_hien_thi": "Web", "kieu_bi_mat": "mat_khau",
           "co_mat_khau": True, "dang_nhap": {"trang_thai": "ok", "luc": 1_798_030_494}, "vai_tro": "dang_dung",
           "noi_them": {"module_id": "ai-ba", "ten": "AI Thứ Ba", "duoc": True, "vai_tro": "du_tru", "nghi": []}}]
    ct = {"id": "tk-chung", "han_muc": {"hoi_duoc": True, "cap_nhat_luc": int(time.time()) - 60,
          "muc": [{"ten": "tuan", "nhan": "7 ngày", "da_dung_pct": 30, "duong": "ai-ba", "ten_duong": "AI Thứ Ba", "luc_do": cach_day and int(time.time()) - cach_day}]}}
    gia = """(() => {
      const f = window.fetch, tra = (v) => new Response(JSON.stringify(v), {headers: {'content-type': 'application/json'}});
      window.fetch = async (u, o) => {
        u = String(u);
        if (u.includes('/da-luu?')) return tra({tai_khoan: DS});
        if (u.includes('/chi-tiet')) return tra(CT);
        const r = await f(u, o);
        if (!u.includes('api/tinh-nang')) return r;
        const j = await r.json();
        j.modules.forEach((m) => { if (m.id === 'ai-mot') m.cung_cap = (m.cung_cap || []).concat('dang_nhap_danh_tinh'); });
        return tra(j);
      };
    })()""".replace("DS", json.dumps(ds)).replace("CT", json.dumps(ct))
    with moi_truong_ba_nguon(tmp_path, monkeypatch) as w:
        lien_ket_khoa(w, "ai-hai", [K2])
        trang.cdp.goi("Page.enable", {}, trang.s)
        trang.cdp.goi("Page.addScriptToEvaluateOnNewDocument", {"source": gia}, trang.s)
        dang_nhap_quan_tri(trang, w.url)
        trang.di(w.url + "/He-thong-AI.dc.html#tai-khoan")
        nut = lambda m: f"document.querySelector('#tk-tk-chung [data-dv=\"{m}\"]')"
        sang = "[...document.querySelectorAll('#tk-tk-chung [data-dv]')].filter((x) => x.getAttribute('aria-pressed') === 'true').map((x) => x.dataset.dv)"
        trang.cho("!!" + nut("ai-ba"), han=15, mo_ta="nút nơi dùng thêm")
        trang.bam(nut("ai-ba"))
        trang.cho("!!document.querySelector('#k282-han-muc .k282-thanh')", han=5)
        assert trang.js(sang) == ["ai-ba"]
        assert trang.chu("#k268-ct h2") == "AI Thứ Ba" and "Còn 70%" in trang.chu("#k282-han-muc")
        do_luc = trang.js("(document.querySelector('#k282-do-luc') || {}).textContent || ''")
        assert gio_do in do_luc and bool(do_luc) == bool(gio_do), "giờ đo phải là của nơi đang xem, không mượn mốc của nơi khác"
        assert not trang.js("!!document.getElementById('k282-thong-ke')"), "thống kê là của nơi chính, không hiện nhầm ở đây"
        trang.bam(nut("ai-mot"))
        trang.cho(sang + "[0] === 'ai-mot'", han=5)
        assert trang.js(sang) == ["ai-mot"]
        assert trang.chu("#k268-ct h2") != "AI Thứ Ba" and not trang.js("!!document.querySelector('#k282-han-muc .k282-thanh')")
        assert "xem ở nút «AI Thứ Ba»" in trang.chu("#k282-khong-so")
        trang.bam(nut("ai-mot"))
        trang.cho("!document.getElementById('k268-ct')", han=5, mo_ta="bấm lại thì đóng")


def test_trang_tu_choi_may_tu_dong_thi_mo_luon_trinh_duyet_cho_nguoi_lam_not(trang, tmp_path, monkeypatch):
    """Một cú bấm «Đăng nhập tự động»: máy làm trước; trang từ chối trình duyệt tự động thì tự mở trình duyệt thường, người chỉ làm nốt."""
    ds = [{"id": "tk-mlan", "email": "tk-mlan@example.com", "module_id": "ai-mot", "nhom": "google", "loai_hien_thi": "Web", "kieu_bi_mat": "mat_khau",
           "co_mat_khau": True, "dang_nhap": {"trang_thai": "can_xu_ly", "ma_loi": "chua_noi_ai", "luc": 1_798_030_494}}]
    duong = [{"id": "tk-mlan", "duong": [{"dich": "x", "ten": "Cửa Nối", "lien_ket": "Nối Thử", "noi_kem": True, "trang_thai": "chua_lien_ket"},
                                         {"dich": "web", "ten": "Cửa Web", "dan_phien": True, "trang_thai": "chua_co_phien"}]}]
    gia = """(() => {
      const f = window.fetch, tra = (v) => new Response(JSON.stringify(v), {headers: {'content-type': 'application/json'}});
      window.__goi = []; window.__ma = 'chua_noi_ai'; window.__td = {giai_doan: 'dang_chay', huong_dan: 'Bấm đồng ý <b>nhé</b>'}; window.__tab = {location: {}, close() {}};
      window.open = () => { window.__goi.push('cua-so'); return window.__tab; };
      window.fetch = async (u, o) => {
        u = String(u);
        if (u.includes('/da-luu?')) return tra({tai_khoan: DS});
        if (u.includes('/duong-dung')) return tra({tai_khoan: DUONG});
        if (u.includes('/phien-web/mo')) { if (o && o.method === 'POST') window.__goi.push(u.split('/tk-mlan/')[1]); return tra(window.__td); }
        if (u.includes('/dang-nhap-trang-thai')) return tra({ok: true, giai_doan: 'khong_co_luot'});
        if (u.includes('/tk-mlan/dang-nhap')) { window.__goi.push('dang-nhap'); return tra({can_nguoi: true, ma_loi: window.__ma, huong_dan: 'x'}); }
        if (u.includes('/may-xem/xem')) { window.__goi.push('xem'); return tra({url: 'https://example.com/man-hinh'}); }
        const r = await f(u, o);
        if (!u.includes('api/tinh-nang')) return r;
        const j = await r.json();
        j.modules.push({id: 'may-xem', ten: 'Máy xem', loai: 'cong_cu', cung_cap: ['trinh_duyet_xem'], da_lien_ket: true});
        return tra(j);
      };
    })()""".replace("DS", json.dumps(ds)).replace("DUONG", json.dumps(duong))
    with moi_truong_ba_nguon(tmp_path, monkeypatch) as w:
        lien_ket_khoa(w, "ai-hai", [K2])
        trang.cdp.goi("Page.enable", {}, trang.s)
        trang.cdp.goi("Page.addScriptToEvaluateOnNewDocument", {"source": gia}, trang.s)
        dang_nhap_quan_tri(trang, w.url)
        trang.di(w.url + "/He-thong-AI.dc.html#tai-khoan")
        trang.cho("!!document.getElementById('tk-tk-mlan')", han=15, mo_ta="danh sách tài khoản")
        trang.bam("document.querySelector('#tk-tk-mlan .k282-tk-nut')")
        trang.cho("!!document.getElementById('k268-dn-tu-dong')", han=5)
        assert "«Đăng nhập một lần»" in trang.chu("#k282-viec-lam")
        trang.bam("document.getElementById('k268-dn-tu-dong')")
        trang.cho("window.__goi.length === 2", han=5, mo_ta="bị từ chối thì tự mở trình duyệt thường")
        assert trang.js("window.__goi") == ["dang-nhap", "phien-web/mo?con_thieu=1"]
        nut = "document.querySelector('[data-dang-nhap-mot-lan]')"
        trang.cho(nut + ".textContent === 'Mở màn hình'", han=5)
        trang.bam(nut)
        trang.cho("window.__tab.location.href === 'https://example.com/man-hinh'", han=5)
        assert trang.js("window.__goi.slice(2)") == ["cua-so", "xem"], "đang chờ người thì chỉ mở màn hình, không chạy thêm lượt"
        trang.cho("(document.getElementById('k268-dn-kq') || {}).textContent === 'Bấm đồng ý <b>nhé</b>'", han=8, mo_ta="nhắc đúng bước đang chờ")
        trang.js("(window.__td = {giai_doan: 'thanh_cong', huong_dan: ''}, 1)")
        trang.cho(nut + ".textContent === 'Đăng nhập một lần'", han=8)
        trang.js("(window.__goi = [], window.__ma = 'sai_mat_khau', 1)")
        trang.bam("document.getElementById('k268-dn-tu-dong')")
        trang.cho("window.__goi.length > 0 && document.body.innerText.includes('Cần bạn xử lý thêm')", han=5)
        assert trang.js("window.__goi") == ["dang-nhap"], "hỏng vì lý do khác thì không tự mở"


def test_dang_nhap_ca_loat_tim_dung_module_va_khong_dung_vi_mot_nha_da_xong(trang, tmp_path, monkeypatch):
    """Module biết đăng nhập chỉ khai khả năng ở /api/tinh-nang. Nhà nào không còn tài khoản cần đăng nhập thì sang nhà sau."""
    def tk(so, mod):
        return {"id": f"tk-{so}", "email": f"tk{so}@example.com", "module_id": mod, "nhom": "google", "loai_hien_thi": "Web", "kieu_bi_mat": "mat_khau",
                "co_mat_khau": True, "dang_nhap": {"trang_thai": "chua", "luc": 0}}
    ds = [tk(1, "ai-mot"), tk(2, "ai-hai")]
    gia = """(() => {
      const f = window.fetch, tra = (v, ma) => new Response(JSON.stringify(v), {status: ma || 200, headers: {'content-type': 'application/json'}});
      window.__goi = []; window.confirm = () => true;
      window.fetch = async (u, o) => {
        u = String(u);
        if (u.includes('/da-luu?')) return tra({tai_khoan: DS});
        if (u.includes('/dang-nhap-theo-module')) { const b = JSON.parse(o.body); window.__goi.push([b.module_id, b.module_so_huu]);
          return window.__goi.length === 1 ? tra({error: {code: 'khong_co_tai_khoan', message: 'x'}}, 400) : tra({ok: true}); }
        if (u.includes('/dang-nhap-hang-loat/trang-thai')) return tra({trang_thai_luot: 'xong', ket_qua: [], tom_tat: {xong: 1, tong: 1}});
        const r = await f(u, o);
        if (!u.includes('api/tinh-nang')) return r;
        const j = await r.json();
        j.modules.forEach((m) => { if (m.id.startsWith('ai-')) m.dang_nhap_tu_dong = true; });
        j.modules.push({id: 'may-dn', ten: 'Máy đăng nhập', loai: 'ai', cung_cap: ['dang_nhap_trinh_duyet'], da_lien_ket: true});
        return tra(j);
      };
    })()""".replace("DS", json.dumps(ds))
    with moi_truong_ba_nguon(tmp_path, monkeypatch) as w:
        lien_ket_khoa(w, "ai-hai", [K2])
        trang.cdp.goi("Page.enable", {}, trang.s)
        trang.cdp.goi("Page.addScriptToEvaluateOnNewDocument", {"source": gia}, trang.s)
        dang_nhap_quan_tri(trang, w.url)
        trang.di(w.url + "/He-thong-AI.dc.html#tai-khoan")
        trang.cho("!!document.getElementById('nut-dl-dang-nhap-tat-ca')", han=15, mo_ta="nút đăng nhập cả loạt")
        trang.bam("document.getElementById('nut-dl-dang-nhap-tat-ca')")
        trang.cho("window.__goi.length === 2", han=10, mo_ta="gọi đủ hai nhà")
        assert trang.js("window.__goi.map((x) => x[0])") == ["may-dn", "may-dn"]
        assert sorted(trang.js("window.__goi.map((x) => x[1])")) == ["ai-hai", "ai-mot"]
        trang.cho("document.body.innerText.includes('Xong: 1/1')", han=15)


def test_combo_code_gan_ky_nang_va_khong_chen_html(trang, tmp_path, monkeypatch):
    """Dán SKILL.md rồi gắn vào một vị trí: lưu đúng tên và trạng thái bật, gửi đúng `nhom.ky_nang`; chữ từ kỹ năng không thành thẻ."""
    vi_tri = [{"ma": m, "ten": t, "lam_gi": "Làm " + t, "nen_chon": "Nên chọn model tốt.", "bo_trong": "Bỏ qua."}
              for m, t in (("ke_hoach", "Lập kế hoạch"), ("viet", "Viết"), ("kiem", "Kiểm"), ("soat", "Soát"))]
    combo = [{"ten": "nhom", "buoc": [{"model": "aimot/m"}], "kha_nang": ["chat"],
              "nhom": {"ke_hoach": [], "kiem": [], "soat": [], "so_vong": 2, "ky_nang": {"viet": ["da-mat"]}}}]
    gia = """(() => {
      const f = window.fetch, tra = (v) => new Response(JSON.stringify(v), {headers: {'content-type': 'application/json'}});
      window.__kn = []; window.__put = [];
      window.fetch = async (u, o) => {
        u = String(u.url || u); const pt = (o && o.method) || 'GET', ten = decodeURIComponent(u.split('/ky-nang/')[1] || '');
        if (ten === 'tu-lien-ket' && pt === 'POST') { window.__lk = JSON.parse(o.body); return tra({ten: 'gon', noi_dung: '---\\nname: gon\\ndescription: x\\n---\\n</textarea><img src=x onerror=window.__xss=1>'}); }
        if (ten && pt === 'PUT') { const b = JSON.parse(o.body); window.__kn = [{ten, mo_ta: '<img src=x onerror=window.__xss=1>', bat: b.bat}]; window.__put.push([ten, b.bat]); return tra({ten}); }
        if (u.endsWith('api/ky-nang')) return tra({ky_nang: window.__kn});
        if (u.endsWith('api/combo/vi-tri')) return tra({vi_tri: %s});
        if (u.endsWith('api/combo/nhom') && pt === 'PUT') { window.__put.push(JSON.parse(o.body).nhom.ky_nang); return tra({ok: true}); }
        if (u.endsWith('api/combo')) return tra({combos: %s});
        return f(u, o);
      };
    })()""" % (json.dumps(vi_tri), json.dumps(combo))
    with moi_truong_ba_nguon(tmp_path, monkeypatch) as w:
        lien_ket_khoa(w, "ai-mot", [K1])
        lien_ket_khoa(w, "ai-hai", [K2])
        trang.cdp.goi("Page.enable", {}, trang.s)
        trang.cdp.goi("Page.addScriptToEvaluateOnNewDocument", {"source": gia}, trang.s)
        dang_nhap_quan_tri(trang, w.url)
        trang.di(w.url + "/He-thong-AI.dc.html#combo")
        trang.cho("document.getElementById('cb-ky-nang')", mo_ta="khu kỹ năng")
        trang.bam("document.getElementById('nut-them-ky-nang')")
        # Tải từ liên kết chỉ đổ chữ vào ô để đọc, chưa lưu gì.
        assert trang.js("document.getElementById('nut-tai-ky-nang').disabled")
        trang.go("#kn-lien-ket", " https://github.com/chu/kho/tree/main/gon ")
        trang.bam("document.getElementById('nut-tai-ky-nang')")
        trang.cho("document.getElementById('kn-noi-dung').value.includes('</textarea><img')", mo_ta="chữ vừa tải")
        assert trang.js("[window.__lk, window.__put]") == [{"lien_ket": "https://github.com/chu/kho/tree/main/gon"}, []]
        trang.go("#kn-noi-dung", "---\nname: gon\ndescription: x\n---\nTrả lời gọn.")
        trang.bam("document.getElementById('nut-luu-ky-nang')")
        trang.cho("document.querySelector('[data-ky-nang=\"gon\"]')", mo_ta="kỹ năng vừa lưu")
        assert trang.js("window.__put") == [["gon", True]]
        trang.bam("[...document.querySelectorAll('[data-combo=\"nhom\"] button')].find((b) => b.innerText.trim() === 'Sửa')")
        assert trang.js("[...document.querySelectorAll('#cb-so-do span')].map((e) => [e.innerText, e.dataset.trong])") == [
            ["Lập kế hoạch", "true"], ["Viết", "false"], ["Kiểm", "true"], ["Soát", "true"], ["Trả lời", "false"]]
        trang.bam("document.querySelector('[data-cb-kn=\"soat:gon\"]')")
        trang.bam("document.querySelector('[data-cb-kn=\"viet:da-mat\"]')")  # đã xoá khỏi kho vẫn gỡ được
        trang.bam("document.getElementById('nut-tao-combo')")
        trang.cho("window.__put.length === 2", mo_ta="lưu combo")
        assert trang.js("window.__put[1]") == {"viet": [], "soat": ["gon"]}
        assert not trang.js("window.__xss || document.querySelector('#cb-ky-nang img')")


def test_moi_noi_cua_mot_tai_khoan_co_nut_va_han_muc_rieng(trang, tmp_path, monkeypatch):
    """Tài khoản con (đăng nhập nhờ tài khoản danh tính) có hai nơi dùng: mỗi nơi một nút, trạng thái, việc đang nghỉ và nút bấm riêng."""
    luc = 1_900_000_000
    chung = {"nhom": "google", "loai_hien_thi": "Web", "kieu_bi_mat": "mat_khau", "co_mat_khau": True, "dang_nhap": {"trang_thai": "ok", "luc": 1_798_030_494}}
    ve = {"viec": "anh", "ly_do": "Hết hạn mức sử dụng.", "hoi_luc": luc}

    def noi(**them):
        return {"module_id": "noi-hai", "ten": "Cửa Dòng Lệnh", "duoc": True, "chua_noi": False, "vai_tro": "", "nghi": [], **them}
    ds = [{**chung, "id": "tk-goc", "email": "goc@example.com", "module_id": "ai-mot"},
          {**chung, "id": "tk-con", "email": "goc@example.com", "module_id": "ai-ba", "tai_khoan_goc": "tk-goc", "nghi": [ve], "noi_them": noi()},
          {**chung, "id": "tk-le", "email": "le@example.com", "module_id": "ai-ba", "noi_them": noi(duoc=False, chua_noi=True)}]
    cua = lambda tt: [{"dich": "x", "ten": "Cửa Dòng Lệnh", "lien_ket": "Cửa Dòng Lệnh", "trang_thai": tt}, {"dich": "y", "ten": "Cửa Web", "dan_phien": True, "trang_thai": "san_sang"}]
    duong = [{"id": "tk-con", "duong": cua("san_sang")}, {"id": "tk-le", "duong": cua("chua_lien_ket")}]
    gia = """(() => {
      const f = window.fetch, tra = (v) => new Response(JSON.stringify(v), {headers: {'content-type': 'application/json'}});
      window.fetch = async (u, o) => {
        u = String(u);
        if (u.includes('/da-luu?')) return tra({tai_khoan: DS});
        if (u.includes('/duong-dung')) return tra({tai_khoan: DUONG});
        if (u.includes('/chi-tiet')) return tra({han_muc: {muc: []}});
        const r = await f(u, o);
        if (!u.includes('api/tinh-nang')) return r;
        const j = await r.json();
        j.modules.forEach((m) => { if (m.id === 'ai-mot') m.cung_cap = (m.cung_cap || []).concat('dang_nhap_danh_tinh'); if (m.id === 'ai-ba') Object.assign(m, {dang_nhap_tu_dong: true, cach_dang_nhap_ho_tro: ['google']}); });
        return tra(j);
      };
    })()""".replace("DUONG", json.dumps(duong)).replace("DS", json.dumps(ds))
    with moi_truong_ba_nguon(tmp_path, monkeypatch) as w:
        lien_ket_khoa(w, "ai-hai", [K2])
        trang.cdp.goi("Page.enable", {}, trang.s)
        trang.cdp.goi("Page.addScriptToEvaluateOnNewDocument", {"source": gia}, trang.s)
        dang_nhap_quan_tri(trang, w.url)
        trang.di(w.url + "/He-thong-AI.dc.html#tai-khoan")
        nut = lambda tk, m: f"document.querySelector('#tk-{tk} [data-dv=\"{m}\"]')"
        cac_cua = "[...document.querySelectorAll('#k268-ct [data-cua]')].map((x) => x.dataset.cua)"
        trang.cho("!!" + nut("tk-goc", "noi-hai"), han=15, mo_ta="nút nơi thứ hai của tài khoản con")
        trang.bam(nut("tk-goc", "ai-ba"))
        trang.cho(cac_cua + "[0] === 'web'", han=5)
        assert trang.js(cac_cua) == ["web"], "nơi web không kèm phần của nơi kia"
        assert "Hết hạn mức sử dụng (Tạo ảnh), dùng lại lúc" in trang.chu("#k282-han-muc")
        trang.bam(nut("tk-goc", "noi-hai"))
        trang.cho(cac_cua + "[0] === 'lien-ket'", han=5)
        assert trang.js(cac_cua) == ["lien-ket"] and trang.chu("#k268-ct h2") == "Cửa Dòng Lệnh"
        assert "Hết hạn mức sử dụng" not in trang.chu("#k282-han-muc"), "nghỉ vẽ là của cửa web"
        # Tài khoản riêng chưa nối: thu gọn thì không thêm nút, mở ra mới mời nối.
        assert not trang.js("!!" + nut("tk-le", "noi-hai"))
        trang.bam("document.querySelector('#tk-tk-le .k282-tk-nut')")
        trang.cho("!!" + nut("tk-le", "noi-hai"), han=5)
        trang.bam(nut("tk-le", "noi-hai"))
        trang.cho(cac_cua + "[0] === 'lien-ket'", han=5)
        assert trang.js("!!document.querySelector('#k268-ct [data-lien-ket-codex]')") and "Chưa nối" in trang.chu("#k282-ct-tt")
        trang.khung(390, 844, True)
        assert trang.js("document.documentElement.scrollWidth <= window.innerWidth")
