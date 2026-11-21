"""Kiểm thử hồi quy toàn bộ phát hiện P1–P12 của BAO-CAO-SOAT, 3 ca đột biến,
lỗi deadlock khoá tệp tái nhập, bảo mật leo thang quyền/IDOR và Ưu tiên #1
(tự điền TOTP từ kho đã lưu, ranh giới cứng CAPTCHA/Cloudflare).

Mọi tài khoản/mật khẩu/TOTP/token đều là chuỗi GIẢ (example.test).
Không Internet, không Chrome.
"""

from __future__ import annotations

import asyncio
import importlib.util
import json
import sys
import types
from pathlib import Path
from unittest.mock import AsyncMock

import httpx
import pytest

from app import (
    danh_tinh,
    kho,
    kho_tai_khoan as ktk,
    khoa_khach,
    khoi_phuc_phien as kp,
    tu_lam_moi,
)
from app.loi_openai import LoiOpenAI
from app.tai_khoan_hang_loat import BiMatTam, BiMatTotp, DongDaTach

GOC = Path(__file__).resolve().parents[1]
EMAIL_GIA = "nguoi-gia-soat@example.test"
EMAIL_KHAC = "nguoi-khac-soat@example.test"
HO_SO_A = "0123456789abcdef"
HO_SO_B = "fedcba9876543210"
MK_GIA = "MatKhauGiaSoat!01"
TOTP_GIA = "JBSWY3DPEHPK3PXP"


def _chay(coro):
    return asyncio.run(coro)


def _tai_module(ten_thu_muc: str, ten_goi: str, cac_tep: tuple[str, ...]):
    thu_muc = GOC / "modules" / ten_thu_muc
    for ten in [t for t in list(sys.modules) if t == ten_goi or t.startswith(ten_goi + ".")]:
        del sys.modules[ten]
    goi = types.ModuleType(ten_goi)
    goi.__path__ = [str(thu_muc)]
    sys.modules[ten_goi] = goi
    for tep in cac_tep:
        spec = importlib.util.spec_from_file_location(f"{ten_goi}.{tep}", thu_muc / f"{tep}.py")
        mod = importlib.util.module_from_spec(spec)
        sys.modules[f"{ten_goi}.{tep}"] = mod
        spec.loader.exec_module(mod)
    manifest = json.loads((thu_muc / "manifest.json").read_text(encoding="utf-8"))
    return sys.modules[f"{ten_goi}.module"], manifest


@pytest.fixture
def du_lieu(tmp_path, monkeypatch):
    monkeypatch.setenv("WEB2API_DATA", str(tmp_path / "data"))
    monkeypatch.setattr(kp, "mo_novnc_mac_dinh", lambda *_: None)
    return tmp_path / "data"


# ── P1 + Đột biến 1 ──────────────────────────────────────────────────────────

@pytest.mark.parametrize("ly_do_chan", ["captcha_tang_a", "captcha_tang_b", "dat_can_nguoi"])
def test_p1_dot_bien_1_captcha_khong_duoc_tiep_tuc_du_cho_phep_tiep_tuc(du_lieu, ly_do_chan):
    """Giết Đột biến 1: khi can_nguoi xuất phát từ CAPTCHA/thử thách/màn hình
    cần người (ma_ly_do != khong_tu_khoi_phuc_duoc), cho_phep_tiep_tuc=True
    PHẢI bị chặn ngay dù hong_b_lien_tiep == 0."""
    class ModGia:
        manifest = {"id": "mod-p1-m1"}

        def __init__(self):
            self.luot_a = 0
            self.luot_b = 0

        async def lam_moi_phien(self, khoa):
            self.luot_a += 1
            if ly_do_chan == "captcha_tang_a":
                return kp.KetQuaKhoiPhuc(False, tang="a", ma_loi="can_nguoi", can_nguoi=True)
            return kp.KetQuaKhoiPhuc(False, tang="a", ma_trang_thai=401)

        async def dang_nhap_tu_dong(self, tk, td):
            self.luot_b += 1
            return kp.KetQuaKhoiPhuc(False, tang="b", ma_loi="can_nguoi", can_nguoi=True)

    mod = ModGia()
    if ly_do_chan == "dat_can_nguoi":
        kp.dat_can_nguoi("mod-p1-m1", "tk-1")
    else:
        kq1 = _chay(kp.khoi_phuc(
            mod, kp.TaiKhoanCanKhoiPhuc("tk-1", EMAIL_GIA, BiMatTam(MK_GIA)),
            cho_phep_tiep_tuc=True))
        assert kq1.can_nguoi is True

    truoc_a, truoc_b = mod.luot_a, mod.luot_b
    kq2 = _chay(kp.khoi_phuc(
        mod, kp.TaiKhoanCanKhoiPhuc("tk-1", EMAIL_GIA, BiMatTam(MK_GIA)),
        cho_phep_tiep_tuc=True))
    assert not kq2.thanh_cong and kq2.can_nguoi is True
    assert (mod.luot_a, mod.luot_b) == (truoc_a, truoc_b)


def test_p1_tang_b_bo_qua_dung_sau_hong_d_toi_da_khong_lap_vo_han(du_lieu):
    """P1: khi tầng (b) bị bỏ qua (thiếu mật khẩu) nên hong_b_lien_tiep == 0,
    bộ đếm bền hong_d_lien_tiep phải chặn sau HONG_D_TOI_DA lượt, không lặp vô hạn."""
    class ModThieuMK:
        manifest = {"id": "mod-p1-loop"}

        def __init__(self):
            self.luot_a = 0

        async def lam_moi_phien(self, khoa):
            self.luot_a += 1
            return kp.KetQuaKhoiPhuc(False, tang="a", ma_trang_thai=401)

        async def dang_nhap_tu_dong(self, tk, td):
            return kp.KetQuaKhoiPhuc(False, tang="b", ma_loi="thieu_mat_khau")

    mod = ModThieuMK()
    for _ in range(kp.HONG_D_TOI_DA + 3):
        kq = _chay(kp.khoi_phuc(
            mod, kp.TaiKhoanCanKhoiPhuc("tk-loop"),
            dung_mat_khau_luu=False, cho_phep_tiep_tuc=True))
        assert not kq.thanh_cong and kq.can_nguoi is True
    assert mod.luot_a == kp.HONG_D_TOI_DA


@pytest.mark.parametrize("tang_ok", ["a", "b"])
def test_p1_thanh_cong_sau_can_nguoi_xoa_sach_can_nguoi_khong_ket(du_lieu, tang_ok):
    """P1: lượt 1 hỏng tầng (b) đặt can_nguoi (hong_b=1); lượt 2 cho_phep_tiep_tuc=True
    thành công ở tầng (a)/(b) phải xoá hẳn can_nguoi, không để tài khoản kẹt vĩnh viễn."""
    class ModHoiPhuc:
        manifest = {"id": "mod-p1-ok"}

        def __init__(self):
            self.lan = 0

        async def lam_moi_phien(self, khoa):
            self.lan += 1
            if self.lan >= 2 and tang_ok == "a":
                return kp.KetQuaKhoiPhuc(True, tang="a")
            return kp.KetQuaKhoiPhuc(False, tang="a", ma_trang_thai=401)

        async def dang_nhap_tu_dong(self, tk, td):
            if self.lan >= 2 and tang_ok == "b":
                return kp.KetQuaKhoiPhuc(True, tang="b")
            return kp.KetQuaKhoiPhuc(False, tang="b", ma_trang_thai=401)

    mod = ModHoiPhuc()
    kq1 = _chay(kp.khoi_phuc(
        mod, kp.TaiKhoanCanKhoiPhuc("tk-ok", EMAIL_GIA, BiMatTam(MK_GIA)),
        cho_phep_tiep_tuc=True))
    assert not kq1.thanh_cong and kq1.can_nguoi is True
    assert kp.lay_trang_thai("mod-p1-ok", "tk-ok")["hong_b_lien_tiep"] == 1

    kq2 = _chay(kp.khoi_phuc(
        mod, kp.TaiKhoanCanKhoiPhuc("tk-ok", EMAIL_GIA, BiMatTam(MK_GIA)),
        cho_phep_tiep_tuc=True))
    assert kq2.thanh_cong is True and kq2.tang == tang_ok
    tt = kp.lay_trang_thai("mod-p1-ok", "tk-ok")
    assert tt["can_nguoi"] is False
    assert tt["hong_b_lien_tiep"] == 0
    assert tt["hong_d_lien_tiep"] == 0
    assert kp.ly_do_dung("mod-p1-ok", "tk-ok") is None


# ── P2 + Bảo mật leo thang quyền / IDOR ──────────────────────────────────────

def test_p2_xoa_can_nguoi_route_mo_duoc_cho_module_web_va_chan_409_dang_chay(tmp_path, monkeypatch):
    """P2: module *-web có lam_moi_phien luôn 401 trên token cũ KHÔNG bị khoá
    chết 409 ở /xoa-can-nguoi; khi đang có lượt chạy → 409 dang_chay; kiểm đủ
    401 không khoá, 403 khoá khách, 404 IDOR khoá lạ."""
    from fastapi.testclient import TestClient
    from app.main import app
    from app.so_module import SoModule
    from types import SimpleNamespace

    khoa_qt = "khoa-qt-soat-p2-0123456789abcdef"
    qt = {"Authorization": f"Bearer {khoa_qt}"}
    monkeypatch.setenv("WEB2API_DATA", str(tmp_path / "data"))
    monkeypatch.setenv("WEB2API_ADMIN_KEY", khoa_qt)

    class ModWebGia:
        manifest = {"id": "web-gia-p2"}

        def co_tai_khoan(self, khoa):
            return khoa == "tk-web-1"

        async def lam_moi_phien(self, khoa):
            return kp.KetQuaKhoiPhuc(False, tang="a", ma_trang_thai=401)

        def tai_khoan_cua(self, khoa):
            return {"email": EMAIL_GIA, "ho_so": HO_SO_A} if khoa == "tk-web-1" else None

    with TestClient(app) as client:
        so = SoModule()
        mod = ModWebGia()
        so.dang_chay["web-gia-p2"] = mod
        so.catalog["web-gia-p2"] = SimpleNamespace(id="web-gia-p2", tien_to="webgiap2")
        client.app.state.so = so

        kp.dat_can_nguoi("web-gia-p2", "tk-web-1")
        url = "/api/tai-khoan/khoi-phuc/xoa-can-nguoi"
        body = {"module_id": "web-gia-p2", "khoa": "tk-web-1"}

        # Leo thang quyền / IDOR: không khoá → 401; khoá khách → 403; khoá không thuộc module → 404
        _, khoa_k = khoa_khach.tao_khoa("Khách giả P2", ["chat"])
        assert client.post(url, json=body).status_code == 401
        assert client.post(url, json=body, headers={"Authorization": f"Bearer {khoa_k}"}).status_code == 403
        assert client.post(url, json={"module_id": "web-gia-p2", "khoa": "tk-khac-idor"}, headers=qt).status_code == 404

        # Đang có lượt khôi phục chạy → 409 dang_chay (không đua)
        with kp.giu_luot("web-gia-p2", "tk-web-1", bo_qua_chot=True, module=mod) as ly_do:
            assert ly_do is None
            r_ban = client.post(url, json=body, headers=qt)
            assert r_ban.status_code == 409
            assert r_ban.json()["error"]["code"] == "dang_chay"

        # Hết lượt chạy → quản trị gỡ được can_nguoi ngay dù lam_moi_phien trả 401
        r_ok = client.post(url, json=body, headers=qt)
        assert r_ok.status_code == 200 and r_ok.json() == {"ok": True}
        assert kp.lay_trang_thai("web-gia-p2", "tk-web-1")["can_nguoi"] is False


# ── P3 ───────────────────────────────────────────────────────────────────────

@pytest.mark.parametrize("tin_hieu_chan", ["cloudflare", "thu_thach_truy_cap"])
def test_p3_grok_truc_tiep_dung_ngay_khi_cloudflare_hoac_thu_thach_truy_cap(du_lieu, tin_hieu_chan):
    mod_m, manifest = _tai_module("grok-web", "grok_soat_p3", ("client", "converter", "module"))
    mod = mod_m.Module(dict(manifest))
    mod.kho = kho.kho_rieng("grok-web")
    td = kp.TrinhDuyetGia(trang={"https://grok.com/sign-in": {"tin_hieu": [tin_hieu_chan], "cookie": {}}})
    tk = DongDaTach(dong=1, email=EMAIL_GIA, loai="mat_khau", mat_khau=BiMatTam(MK_GIA))
    kq = _chay(mod.dang_nhap(tk, trinh_duyet=td))
    assert not kq.thanh_cong and kq.ma_loi == "can_nguoi"
    assert not any(hd[0] in ("dien", "bam") for hd in td.hanh_dong)
    assert tk.mat_khau.da_xoa()


# ── P4 ───────────────────────────────────────────────────────────────────────

@pytest.mark.parametrize("ten_mod,cac_tep", [
    ("chatgpt-web", ("client", "converter", "lam_moi_jwt", "module")),
    ("gemini-web", ("client", "converter", "module")),
    ("grok-web", ("client", "converter", "module")),
])
@pytest.mark.parametrize("loi_cls", [TimeoutError, RuntimeError])
def test_p4_bam_dang_nhap_nem_loi_khong_vang_ra_ngoai(du_lieu, ten_mod, cac_tep, loi_cls):
    mod_m, manifest = _tai_module(ten_mod, f"soat_p4_{ten_mod.replace('-', '_')}", cac_tep)
    mod = mod_m.Module(dict(manifest))
    mod.kho = kho.kho_rieng(ten_mod)

    class TdBamLoi(kp.TrinhDuyetGia):
        async def bam(self, bo_chon: str) -> None:
            await super().bam(bo_chon)
            if bo_chon == "dang_nhap":
                raise loi_cls("bam loi gia")

    td = TdBamLoi(trang={})
    tk = DongDaTach(dong=1, email=EMAIL_GIA, loai="mat_khau", mat_khau=BiMatTam(MK_GIA))
    kq = _chay(mod.dang_nhap(tk, trinh_duyet=td))
    assert not kq.thanh_cong
    assert kq.ma_loi in ("het_gio", "loi_module")
    assert tk.mat_khau.da_xoa()


# ── P5 + Đột biến 3 ──────────────────────────────────────────────────────────

def test_p5_dot_bien_3_chatgpt_tang_b_sai_email_khong_ghi_de_token(du_lieu, monkeypatch):
    """Giết Đột biến 3: tầng (b) chatgpt-web với khoa_cu mà /backend-api/me trả
    email của tài khoản KHÁC → dừng can_nguoi, giữ nguyên token cũ."""
    mod_m, manifest = _tai_module("chatgpt-web", "cgpt_soat_m3", ("client", "converter", "lam_moi_jwt", "module"))
    mod = mod_m.Module(dict(manifest))
    mod.kho = kho.kho_rieng("chatgpt-web")
    token_cu = "gia.e30.tokencu"
    token_nham = "gia.e30.tokennham"
    mod.nap({"tai_khoan": [token_cu]})
    khoa_cu = mod.khoa_tai_khoan()[0]

    async def doi_cookie(_cookies):
        return token_nham

    async def kiem_me(token, *, nem_loi=False):
        return {"email": EMAIL_KHAC}

    monkeypatch.setattr(mod, "_doi_cookie_lay_bearer", doi_cookie)
    monkeypatch.setattr(mod, "_kiem_token", kiem_me)

    td = kp.TrinhDuyetGia(trang={
        mod._URL_DANG_NHAP: {"tin_hieu": [], "cookie": {"session-gia": "ok"}},
    })
    td.ho_so_id = HO_SO_A
    kq = _chay(mod.dang_nhap_tu_dong(
        kp.TaiKhoanCanKhoiPhuc(khoa=khoa_cu, email=EMAIL_GIA, mat_khau=BiMatTam(MK_GIA)), td))
    assert not kq.thanh_cong and kq.can_nguoi is True
    assert mod._tim_token(khoa_cu) == token_cu
    assert mod._tim_token(mod._khoa_tu_token(token_nham)) is None


@pytest.mark.parametrize("ten_mod,cac_tep,cookie_moi,khoa_field", [
    ("claude-web", ("client", "converter", "module"), {"sessionKey": "sk-ant-moi-gia"}, "cookies"),
    ("gemini-web", ("client", "converter", "module"), {"__Secure-1PSID": "psid-moi-gia"}, "cookies"),
    ("grok-web", ("client", "converter", "module"), {"sso": "sso-moi-gia", "x-userid": "uid-gia"}, "tai_khoan"),
])
def test_p5_tang_b_tra_khoa_moi_va_thay_ben(du_lieu, monkeypatch, ten_mod, cac_tep, cookie_moi, khoa_field):
    """P5: tầng (b) của claude-web, gemini-web, grok-web khi có ho_so_id phải
    thay cookie cũ và trả khoa_moi khác rỗng."""
    mod_m, manifest = _tai_module(ten_mod, f"soat_p5_{ten_mod.replace('-', '_')}", cac_tep)
    mod = mod_m.Module(dict(manifest))
    mod.kho = kho.kho_rieng(ten_mod)

    if ten_mod == "claude-web":
        mod.nap({"cookies": ["sessionKey=sk-ant-cu-gia"]})
        monkeypatch.setattr(mod, "_loi_kiem_cookie", AsyncMock(return_value=None))
    elif ten_mod == "gemini-web":
        mod.nap({"cookies": ["__Secure-1PSID=psid-cu-gia"]})
        monkeypatch.setattr(mod, "_kiem_cookie", AsyncMock(return_value=None))
    else:
        _chay(mod.nap({"tai_khoan": ["sso=sso-cu-gia; x-userid=uid-gia"]}))
        monkeypatch.setattr(mod, "_loi_kiem_jar", AsyncMock(return_value=None))

    khoa_cu = mod.khoa_tai_khoan()[0]
    td = kp.TrinhDuyetGia(trang={mod._URL_DANG_NHAP: {"tin_hieu": [], "cookie": cookie_moi}})
    td.ho_so_id = HO_SO_A
    kq = _chay(mod.dang_nhap_tu_dong(
        kp.TaiKhoanCanKhoiPhuc(khoa=khoa_cu, email=EMAIL_GIA, mat_khau=BiMatTam(MK_GIA)), td))
    assert kq.thanh_cong is True and kq.tang == "b", kq
    assert kq.khoa_moi and kq.khoa_moi != khoa_cu
    assert kq.khoa_moi in mod.khoa_tai_khoan()
    assert khoa_cu not in mod.khoa_tai_khoan()


# ── P8 ───────────────────────────────────────────────────────────────────────

def test_p8_khoi_phuc_khoa_sai_khuon_van_xoa_bi_mat_va_khong_lo_khoa(du_lieu):
    """P8: khoa sai khuôn (vd vô tình truyền token có dấu chấm) trong khoi_phuc
    vẫn phải xoá BiMatTam trong finally và ValueError không chứa giá trị khoa."""
    class ModDonGian:
        manifest = {"id": "mod-p8"}

    bm = BiMatTam(MK_GIA)
    khoa_nhay_cam = "bi.mat.khong.duoc.lo.trong.loi"
    with pytest.raises(ValueError) as exc:
        _chay(kp.khoi_phuc(
            ModDonGian(),
            kp.TaiKhoanCanKhoiPhuc(khoa=khoa_nhay_cam, email=EMAIL_GIA, mat_khau=bm)))
    assert khoa_nhay_cam not in str(exc.value)
    assert bm.da_xoa() is True


def test_p8_muse2api_protocol_khong_lo_hatch_token_khi_loi_ket_noi(monkeypatch):
    """P8: khi WebSocket.connect ném lỗi có chứa URL + auth_token, GatewayError
    tuyệt đối không lộ hatch_token."""
    proto_spec = importlib.util.spec_from_file_location(
        "muse_proto_soat_p8", GOC / "modules" / "muse2api" / "protocol.py")
    proto = importlib.util.module_from_spec(proto_spec)
    proto_spec.loader.exec_module(proto)

    hatch_bi_mat = "HATCH_TOKEN_BI_MAT_GIA_987654321"

    class WsLoi:
        def connect(self, url, **kw):
            raise RuntimeError(f"curl connect failed for {url}")

        def close(self):
            pass

    monkeypatch.setattr(proto, "WebSocket", WsLoi)
    with pytest.raises(proto.GatewayError) as exc:
        proto.Gateway("hatch_sess=gia", vm_id="vm-gia", access_token="at-gia",
                      hatch_token=hatch_bi_mat)
    assert hatch_bi_mat not in str(exc.value)
    assert "RuntimeError" in str(exc.value)


# ── P9 (Deadlock tái nhập _khoa_giao_dich) ───────────────────────────────────

def test_p9_khoa_giao_dich_tai_nhap_khong_deadlock(du_lieu):
    """P9: _khoa_giao_dich lồng nhau và _tang_hong_b → _cap_nhat không deadlock."""
    with kp._khoa_giao_dich():
        with kp._khoa_giao_dich():
            n1 = kp._tang_hong_b("mod-p9", "tk-p9")
    n2 = kp._tang_hong_b("mod-p9", "tk-p9")
    assert n1 == 1 and n2 == 2
    assert kp.lay_trang_thai("mod-p9", "tk-p9")["ngung_tu_dang_nhap"] is True


# ── P10, P11, P12 ────────────────────────────────────────────────────────────

def test_p10_grok_dang_nhap_lai_che_do_google_khong_name_error(du_lieu):
    mod_m, manifest = _tai_module("grok-web", "grok_soat_p10", ("client", "converter", "module"))
    mod = mod_m.Module(dict(manifest))
    mod.kho = kho.kho_rieng("grok-web")
    mod.dat_cach_dang_nhap("", "google", HO_SO_A, email=EMAIL_GIA)
    tk = DongDaTach(dong=1, email=EMAIL_GIA, loai="dang_nhap_lai")
    tk.cach_dang_nhap = "google"
    tk.ho_so_google = HO_SO_A
    kq = _chay(mod.dang_nhap(tk, trinh_duyet=None))
    assert not kq.thanh_cong and kq.ma_loi == "can_nguoi"


def test_p11_danh_tinh_cap_nhat_trang_thai_chan_trung_ho_so_409(du_lieu):
    dt1 = danh_tinh.tao(EMAIL_GIA, "Một")
    dt2 = danh_tinh.tao(EMAIL_KHAC, "Hai")
    danh_tinh.cap_nhat_trang_thai(dt1["id"], ho_so=HO_SO_A)
    with pytest.raises(LoiOpenAI) as exc:
        danh_tinh.cap_nhat_trang_thai(dt2["id"], ho_so=HO_SO_A)
    assert exc.value.ma == 409 and exc.value.code == "ho_so_da_gan"


def test_p12_vnc_xa_trinh_duyet_dong_chan_ho_so_khong_hop_le(du_lieu):
    mod_m, manifest = _tai_module("vnc-xa", "vnc_soat_p12", ("module",))
    mod = mod_m.Module(dict(manifest))
    mod._dich_vu_url = "http://127.0.0.1:9"
    mod._khoa = "khoa-gia"
    with pytest.raises(mod_m.LoiDichVu) as exc:
        _chay(mod.trinh_duyet_dong("../etc/passwd", giu_phien=True))
    assert exc.value.ma == 400


def test_p12_bao_loi_phien_ngoai_loop_khong_chiem_cooldown(du_lieu, monkeypatch):
    monkeypatch.setenv("WEB2API_TU_LAM_MOI_NGHI_GIAY", "300")

    class ModP12:
        manifest = {"id": "mod-p12-loop"}

        async def lam_moi_phien(self, khoa):
            return kp.KetQuaKhoiPhuc(True, tang="a")

    mod = ModP12()
    # Gọi ngoài event loop → trả None và KHÔNG ghi _lan_kich_cuoi
    assert tu_lam_moi.bao_loi_phien(mod, "tk-p12") is None
    assert ("mod-p12-loop", "tk-p12") not in tu_lam_moi._lan_kich_cuoi

    async def chay_trong_loop():
        task = tu_lam_moi.bao_loi_phien(mod, "tk-p12")
        assert task is not None
        await task

    _chay(chay_trong_loop())


# ── Ưu tiên #1 (21/11 23:40): Zero-Touch TOTP qua lõi khoi_phuc ──────────────

def test_uu_tien_1_khoi_phuc_tu_dong_dien_totp_tu_kho_tai_khoan_nhung_dung_khi_captcha(du_lieu, monkeypatch):
    """Ưu tiên #1: khoi_phuc nạp mật khẩu + TOTP từ app.kho_tai_khoan, tự điền
    mã TOTP ở tầng (b) khi gặp màn hình 2FA, nhưng vẫn DỪNG NGAY can_nguoi khi
    gặp CAPTCHA/Cloudflare (ranh giới cứng)."""
    mod_m, manifest = _tai_module("chatgpt-web", "cgpt_soat_ut1", ("client", "converter", "lam_moi_jwt", "module"))
    mod = mod_m.Module(dict(manifest))
    mod.kho = kho.kho_rieng("chatgpt-web")
    token_cu = "gia.e30.ut1cu"
    token_moi = "gia.e30.ut1moi"
    mod.nap({"tai_khoan": [token_cu]})
    khoa_cu = mod.khoa_tai_khoan()[0]
    tk_obj = mod._tim__tai_khoan_obj(khoa_cu)
    tk_obj.email = EMAIL_GIA
    tk_obj.ho_so = HO_SO_A
    mod._luu_ban_ghi_tai_khoan()

    ktk.luu_tai_khoan(EMAIL_GIA, MK_GIA, totp_secret=TOTP_GIA,
                      module_id="chatgpt-web", ho_so=HO_SO_A)

    async def doi_cookie(_cookies):
        return token_moi

    async def kiem_me(token, *, nem_loi=False):
        return {"email": EMAIL_GIA} if token == token_moi else None

    async def lam_moi_401(_khoa):
        return kp.KetQuaKhoiPhuc(False, tang="a", ma_trang_thai=401)

    monkeypatch.setattr(mod, "_doi_cookie_lay_bearer", doi_cookie)
    monkeypatch.setattr(mod, "_kiem_token", kiem_me)
    monkeypatch.setattr(mod, "lam_moi_phien", lam_moi_401)

    # Ca 1: gặp 2FA + có TOTP lưu trong kho_tai_khoan → tự điền mã, thành công
    td_2fa = kp.TrinhDuyetGia(trang={
        mod._URL_DANG_NHAP: {"tin_hieu": ["2fa"], "cookie": {"session-gia": "ok"}},
    })
    td_2fa.ho_so_id = HO_SO_A
    _chay(td_2fa.mo_trang(mod._URL_DANG_NHAP))

    kq_ok = _chay(kp.khoi_phuc(
        mod, kp.TaiKhoanCanKhoiPhuc(khoa=khoa_cu, email=EMAIL_GIA),
        tao_trinh_duyet=lambda _m, _hs, _dc: td_2fa))
    assert kq_ok.thanh_cong is True and kq_ok.tang == "b", kq_ok
    assert ("dien", "ma_xac_minh") in td_2fa.hanh_dong
    assert ("bam", "xac_nhan_2fa") in td_2fa.hanh_dong

    # Ca 2: gặp CAPTCHA → dừng can_nguoi NGAY, không điền gì (ranh giới cứng)
    khoa_hien_tai = mod.khoa_tai_khoan()[0]
    td_cap = kp.TrinhDuyetGia(trang={
        mod._URL_DANG_NHAP: {"tin_hieu": ["captcha"], "cookie": {}},
    })
    td_cap.ho_so_id = HO_SO_A
    _chay(td_cap.mo_trang(mod._URL_DANG_NHAP))
    kq_cap = _chay(kp.khoi_phuc(
        mod, kp.TaiKhoanCanKhoiPhuc(khoa=khoa_hien_tai, email=EMAIL_GIA),
        tao_trinh_duyet=lambda _m, _hs, _dc: td_cap))
    assert not kq_cap.thanh_cong and kq_cap.can_nguoi is True
    assert not any(hd[0] in ("dien", "bam") for hd in td_cap.hanh_dong)
