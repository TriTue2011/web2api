"""Kiểm thử bảo mật toàn diện theo BAO-CAO-BAO-MAT.md (dn2):
- CAO-1: Ranh giới cứng CAPTCHA/Turnstile/Né bot ở dich-vu/may-dang-nhap
- CAO-3: Từ chối lưu mật khẩu/TOTP/cookie dạng rõ khi thiếu WEB2API_KHOA_CHINH; mã hoá W2A1; bytearray ghi đè
- CAO-4: Chống SSRF & file:// trong dich-vu/may-dang-nhap
- TRUNG-1: TransportGhimIp mặc định trên 4 client *-web
- TRUNG-2: CheBiMat che mật khẩu ngắn, Base32 TOTP 16 ký tự, OTP 6 số, email
- TRUNG-3: tuvanhanh & muse2api đi qua cổng chung khoi_phuc_phien.giu_luot / tôn trọng can_nguoi
- TRUNG-4: Leo thang quyền (401/403/404), step-up (/api/tai-khoan/khoi-phuc, /api/sao-luu/sao-luu) & IDOR email
- TRUNG-5 & TRUNG-6: Khoá giao dịch fail-closed + loại trừ lẫn nhau (bắt M6) và bắt rò mật khẩu vào log (bắt M3a, M3b)
"""

from __future__ import annotations

import asyncio
import fcntl
import importlib
import importlib.util
import logging
import os
import secrets
import sys
import threading
import time
import types
from pathlib import Path
from unittest.mock import AsyncMock, MagicMock, patch

import httpx
import pytest
from fastapi.testclient import TestClient

from app import che_log, ham_khoa, kho, kho_tai_khoan, khoi_phuc_phien as kp, main, phien
from app.chuyen_tiep import TransportGhimIp
from app.tai_khoan_hang_loat import BiMatTam, BiMatTotp

GOC = Path(__file__).resolve().parents[1]


def _nap_module_tu_tep(ten: str, duong: Path):
    spec = importlib.util.spec_from_file_location(ten, duong)
    assert spec and spec.loader
    mod = importlib.util.module_from_spec(spec)
    sys.modules[ten] = mod
    spec.loader.exec_module(mod)
    return mod


def _nap_tep_trong_goi(ten_goi: str, thu_muc: Path, ten_con: str):
    if ten_goi not in sys.modules:
        pkg = types.ModuleType(ten_goi)
        pkg.__path__ = [str(thu_muc)]
        pkg.__package__ = ten_goi
        sys.modules[ten_goi] = pkg
    return importlib.import_module(f"{ten_goi}.{ten_con}")


# ───────────── CAO-3: Bắt buộc mã hoá mật khẩu / TOTP / cookie / phiên ─────────────

def test_cao3_thieu_khoa_chinh_tu_choi_luu_mat_khau_totp_cookie_va_phien(tmp_path, monkeypatch):
    """Thiếu WEB2API_KHOA_CHINH ⇒ TỪ CHỐI lưu mật khẩu, TOTP, cookie và phiên dạng rõ trên đĩa."""
    monkeypatch.setenv("WEB2API_DATA", str(tmp_path))
    monkeypatch.delenv("WEB2API_KHOA_CHINH", raising=False)
    monkeypatch.delenv("WEB2API_KHOA_CHINH_TEP", raising=False)
    monkeypatch.delenv("WEB2API_BAT_BUOC_MA_HOA", raising=False)

    # 1. Kho tài khoản: lưu mật khẩu + TOTP ⇒ từ chối thieu_khoa_chinh, không tạo tệp bản rõ
    with pytest.raises(kho_tai_khoan.LoiKhoTaiKhoan) as exc_info:
        kho_tai_khoan.luu_tai_khoan(
            "nguoi.a@example.com",
            mat_khau="MatKhauBiMat99!",
            totp_secret="JBSWY3DPEHPK3PXP",
        )
    assert exc_info.value.ma == "thieu_khoa_chinh"
    tep_tk = tmp_path / "bi_mat" / "_tai_khoan_da_luu.json"
    assert not tep_tk.exists()

    # 2. Kho tài khoản kiểu cookie ⇒ cũng từ chối
    with pytest.raises(kho_tai_khoan.LoiKhoTaiKhoan) as exc_cookie:
        kho_tai_khoan.luu_tai_khoan(
            "nguoi.b@example.com",
            None,
            bi_mat="sessionKey=sk-cookie-gia-12345",
            kieu_bi_mat="cookie",
        )
    assert exc_cookie.value.ma == "thieu_khoa_chinh"

    # 3. Kho phiên (cookie/token) ⇒ ThieuKhoaChinh
    with pytest.raises(ham_khoa.ThieuKhoaChinh):
        phien.luu("mod-gia", "user1", {"cookie": "sid=abc123"})

    # 4. KhoRieng lưu TOTP hoặc dữ liệu chứa cookie/mật khẩu ⇒ ThieuKhoaChinh
    kr = kho.kho_rieng("mod-gia")
    with pytest.raises(ham_khoa.ThieuKhoaChinh):
        kr.luu("totp", {"tk1": "JBSWY3DPEHPK3PXP"})
    with pytest.raises(ham_khoa.ThieuKhoaChinh):
        kr.luu("phien_tam", {"cookie": "raw-cookie-val"})

    # 5. API HTTP POST /api/tai-khoan/da-luu trả 503 thieu_khoa_chinh
    monkeypatch.setenv("WEB2API_ADMIN_KEY", "khoa-qt-test-cao3-00001")
    with TestClient(main.app) as client:
        r = client.post(
            "/api/tai-khoan/da-luu",
            json={"email": "nguoi.c@example.com", "mat_khau": "MkTest123!"},
            headers={"Authorization": "Bearer khoa-qt-test-cao3-00001"},
        )
        assert r.status_code == 503
        assert r.json()["error"]["code"] == "thieu_khoa_chinh"


def test_cao3_co_khoa_chinh_ma_hoa_w2a1_va_bimat_totp_bytearray(tmp_path, monkeypatch):
    """Có WEB2API_KHOA_CHINH ⇒ mã hoá AES-256-GCM (W2A1); BiMatTotp dùng bytearray ghi đè được."""
    monkeypatch.setenv("WEB2API_DATA", str(tmp_path))
    monkeypatch.setenv("WEB2API_KHOA_CHINH", secrets.token_bytes(32).hex())

    mk = "MatKhauCanMaHoa99!"
    totp = "JBSWY3DPEHPK3PXP"
    kho_tai_khoan.luu_tai_khoan("nguoi.a@example.com", mat_khau=mk, totp_secret=totp)

    raw = (tmp_path / "bi_mat" / "_tai_khoan_da_luu.json").read_bytes()
    assert raw.startswith(b"W2A1\x01")
    assert mk.encode() not in raw
    assert totp.encode() not in raw

    bm_totp = BiMatTotp(totp)
    code = bm_totp.lay(moc_thoi_gian=1700000000)
    assert len(code) == 6 and code.isdigit()
    ban_sao = bm_totp.lay_secret_tam()
    assert isinstance(ban_sao._buf, bytearray)
    assert ban_sao.lay_va_xoa() == totp
    assert ban_sao.da_xoa()
    bm_totp.xoa()
    assert bm_totp.da_xoa()


# ───────────── CAO-1 & CAO-4: Ranh giới CAPTCHA/Né bot & SSRF ở may-dang-nhap ─────────────

def test_cao1_va_cao4_may_dang_nhap_khong_giai_captcha_khong_ne_bot_va_chan_ssrf(monkeypatch):
    """Kiểm dịch vụ may-dang-nhap đã gỡ sạch solver/né bot, xoá các route giải CAPTCHA và chặn SSRF/file://."""
    dv_dir = GOC / "dich-vu" / "may-dang-nhap"
    if str(dv_dir) not in sys.path:
        sys.path.insert(0, str(dv_dir))
    import _gia_goi  # noqa: F401
    from src import browser_pool, main as dv_main, settings as dv_settings, workspaces
    from src.solvers import turnstile

    # CAO-1: Các tệp giải CAPTCHA/dịch vụ giải bên thứ ba đã bị xoá hẳn
    assert not (dv_dir / "src" / "solvers" / "recaptcha.py").exists()
    assert not (dv_dir / "src" / "solvers" / ("two" + "captcha.py")).exists()
    assert not (dv_dir / ("requirements-" + "captcha.in")).exists()
    assert not (dv_dir / ("requirements-" + "chromium.in")).exists()

    # CAO-1: Không còn thuộc tính/hàm né phát hiện bot trong browser_pool
    assert not hasattr(browser_pool, "_CLOAK_AVAILABLE")
    assert not hasattr(browser_pool, "_cloak_launch")
    assert not hasattr(browser_pool, "_select_" + "stealth" + "_script")

    # CAO-1: turnstile chỉ còn nhận diện thụ động is_challenge_showing
    assert callable(getattr(turnstile, "is_challenge_showing", None))
    for sym in ("solve_turnstile", "_try_click_checkbox", "pass_challenge"):
        assert not hasattr(turnstile, sym)

    # CAO-1: Không còn đường API giải CAPTCHA và nhóm tính năng giải CAPTCHA
    duong_solve = "/v1/" + "solve"
    for r in dv_main.app.routes:
        assert not getattr(r, "path", "").startswith(duong_solve)
    assert ("giai_" + "captcha") not in dv_settings.NHOM_TINH_NANG_HOP_LE

    kq_cb = asyncio.run(workspaces.click_checkbox(MagicMock()))
    assert kq_cb["status"] == "needs_user" and kq_cb["can_nguoi"] is True

    # CAO-4: Chặn file://, loopback, metadata, mạng nội bộ, IPv4-mapped IPv6
    cac_url_cam = [
        "file:///etc/passwd",
        "http://127.0.0.1:3031/api/he-thong",
        "http://localhost:8010/health",
        "http://169.254.169.254/latest/meta-data/",
        "http://192.168.1.1/",
        "http://10.0.0.5/",
        "http://[::ffff:127.0.0.1]/",
        "javascript:alert(1)",
        "http://user:pass@example.com/",
    ]
    for u in cac_url_cam:
        with pytest.raises(ValueError):
            workspaces.kiem_url_cong_khai(u)


# ───────────── TRUNG-1: TransportGhimIp mặc định trên 4 client *-web ─────────────

def test_trung1_bon_client_web_mac_dinh_gan_transport_ghim_ip():
    """Cả 4 client *-web mặc định phải gắn TransportGhimIp để chống DNS rebinding."""
    chatgpt_client_mod = _nap_tep_trong_goi("w2a_t1_cg", GOC / "modules" / "chatgpt-web", "client")
    gemini_client_mod = _nap_tep_trong_goi("w2a_t1_gm", GOC / "modules" / "gemini-web", "client")
    claude_client_mod = _nap_tep_trong_goi("w2a_t1_cl", GOC / "modules" / "claude-web", "client")
    grok_client_mod = _nap_tep_trong_goi("w2a_t1_gk", GOC / "modules" / "grok-web", "client")

    c_cg = chatgpt_client_mod.ChatGPTWebClient("tok-gia")
    c_gm = gemini_client_mod.GeminiWebClient("psid-gia")
    c_cl = claude_client_mod.ClaudeWebClient("sk-ant-gia")
    c_gk = grok_client_mod.GrokWebClient("sso=gia")
    try:
        assert isinstance(c_cg._client._transport, TransportGhimIp)
        assert isinstance(c_gm._client._transport, TransportGhimIp)
        assert isinstance(c_cl._client._transport, TransportGhimIp)
        assert isinstance(c_gk._client._transport, TransportGhimIp)
    finally:
        asyncio.run(c_cg._client.aclose())
        asyncio.run(c_gm._client.aclose())
        asyncio.run(c_cl.dong())
        asyncio.run(c_gk.dong())


# ───────────── TRUNG-2: CheBiMat che mật khẩu ngắn, TOTP Base32, OTP 6 số, email ─────────────

def test_trung2_che_log_mat_khau_ngan_totp_otp6_va_email():
    """Bộ lọc log CheBiMat phải che mật khẩu ngắn, Base32 TOTP 16 ký tự, OTP 6 số và email."""
    f = che_log.CheBiMat()
    mau = [
        ("password=short1", "short1"),
        ("mat_khau: ab12cd", "ab12cd"),
        ("totp_secret=JBSWY3DPEHPK3PXP", "JBSWY3DPEHPK3PXP"),
        ("secret JBSWY3DPEHPK3PXP bi lo", "JBSWY3DPEHPK3PXP"),
        ("ma_xac_minh=482913 da gui", "482913"),
        ("otp code: 918273", "918273"),
        ("dang nhap nguoi.bi.mat@example.com that bai", "nguoi.bi.mat@example.com"),
    ]
    for msg, bi_mat in mau:
        rec = logging.LogRecord("web2api.test_trung2", logging.WARNING, __file__, 1, msg, (), None)
        f.filter(rec)
        assert bi_mat not in rec.getMessage(), f"Không che được {bi_mat!r} trong {rec.getMessage()!r}"


# ───────────── TRUNG-3: tuvanhanh & muse2api đi qua cổng chung giu_luot ─────────────

def test_trung3_tuvanhanh_va_muse2api_ton_trong_giu_luot_va_can_nguoi(tmp_path, monkeypatch):
    """Nhánh phụ tuvanhanh và muse2api phải tôn trọng can_nguoi và single-flight giu_luot của lõi."""
    monkeypatch.setenv("WEB2API_DATA", str(tmp_path))

    # 1. tuvanhanh: đặt can_nguoi → KHÔNG gọi tai_dung_ho_so
    tvh_mod = _nap_tep_trong_goi("w2a_t3_tvh", GOC / "modules" / "tuvanhanh", "module")
    tvh = tvh_mod.Module({"id": "tuvanhanh", "tien_to": "tuvanhanh"})
    goi_dem = 0

    class ProviderGia:
        def liet_ke_tai_khoan(self):
            return [{"khoa": "tk-01", "ho_so": "a" * 16}]

        async def tai_dung_ho_so(self, ho_so, td):
            nonlocal goi_dem
            goi_dem += 1
            return {"ok": True}

    kp.dat_can_nguoi("prov-gia", "tk-01")
    kq = asyncio.run(tvh._dang_nhap_lai_mot_nha(ProviderGia(), "prov-gia"))
    assert kq.get("bo_qua") is True
    assert goi_dem == 0

    # 2. muse2api: giữ giu_luot bên ngoài → BoLamMoiCookie trả dang_chay, không gọi dịch vụ
    lmc_mod = _nap_tep_trong_goi("w2a_t3_muse", GOC / "modules" / "muse2api", "lam_moi_cookie")

    class MuseGia:
        _cookie_tran_thu_ngay = 5

        def _tim_acc(self, k):
            return object()

        def _ho_so_gan_voi_khoa(self, k):
            return "hs-muse-1"

        def _doc_trang_thai_cookie(self):
            return {}

        def _luu_trang_thai_cookie(self, tt):
            pass

    client_gia = MagicMock()
    client_gia.trinh_duyet_ds = AsyncMock(return_value=[])
    bo = lmc_mod.BoLamMoiCookie(MuseGia(), tao_client_dich_vu=lambda: client_gia)
    with kp.giu_luot("muse2api", "mk-01"):
        res_dang_chay = asyncio.run(bo.lam_moi("mk-01"))
    assert res_dang_chay["ma"] == "dang_chay"
    assert client_gia.trinh_duyet_ds.call_count == 0

    kp.dat_can_nguoi("muse2api", "mk-02")
    res_cn = asyncio.run(bo.lam_moi("mk-02"))
    assert res_cn.get("can_nguoi") is True
    assert client_gia.trinh_duyet_ds.call_count == 0


# ───────────── TRUNG-4: Leo thang quyền (401/403/404), step-up & IDOR email ─────────────

def test_trung4_leo_thang_quyen_step_up_va_idor_email_khoi_phuc_sao_luu(tmp_path, monkeypatch):
    """Kiểm 401/403/404, yêu cầu step-up với phiên web chưa xác nhận lại và chống IDOR email."""
    monkeypatch.setenv("WEB2API_DATA", str(tmp_path))
    monkeypatch.setenv("WEB2API_ADMIN_KEY", "khoa-qt-test-trung4-0001")
    h_qt = {"Authorization": "Bearer khoa-qt-test-trung4-0001"}

    class ModKhoiPhucGia:
        manifest = {"id": "mod-t4", "tien_to": "t4"}

        def co_tai_khoan(self, khoa):
            return khoa == "tk-t4-1"

        def liet_ke_tai_khoan(self):
            return [{"khoa": "tk-t4-1", "email": "chu.so.huu@example.com"}]

        async def lam_moi_phien(self, khoa):
            return kp.KetQuaKhoiPhuc(thanh_cong=True, tang=kp.TANG_A)

        async def dung(self):
            pass

    with TestClient(main.app) as client:
        mod_t4 = ModKhoiPhucGia()
        main.app.state.so.dang_chay["mod-t4"] = mod_t4
        monkeypatch.setattr(main.app.state.so, "the_hien_cho_dang_nhap",
                            lambda mid: mod_t4 if mid == "mod-t4" else None)
        monkeypatch.setattr("app.tuyen._kiem_module_da_cai_tai_khoan", lambda req, mid: None)

        # Tạo khoá khách vai thấp
        r_kh = client.post("/api/khoa-khach", json={"nhan": "khach-t4", "pham_vi": ["chat"]}, headers=h_qt)
        assert r_kh.status_code == 200
        khoa_khach = r_kh.json()["khoa"]["khoa"]
        h_kh = {"Authorization": f"Bearer {khoa_khach}"}

        # 1. Không khoá → 401
        assert client.post("/api/tai-khoan/khoi-phuc", json={"module_id": "mod-t4", "khoa": "tk-t4-1"}).status_code == 401
        assert client.post("/api/sao-luu", json={"mat_khau": "SaoLuuTest123!"}).status_code == 401

        # 2. Khoá khách → 403
        assert client.post("/api/tai-khoan/khoi-phuc", json={"module_id": "mod-t4", "khoa": "tk-t4-1"}, headers=h_kh).status_code == 403
        assert client.post("/api/sao-luu", json={"mat_khau": "SaoLuuTest123!"}, headers=h_kh).status_code == 403

        # 3. Phiên web quản trị CHƯA step-up → 403 step_up_required
        from app import nguoi_dung as nd_mod, phien_web
        nd, *_ = asyncio.run(nd_mod.tao_nguoi_dung(vai="admin", ten_dang_nhap="qt_t4", mat_khau="MatKhauQtTest99!"))
        ban_ghi_p, token_p = phien_web.tao_phien(nd["id"])
        h_web = {
            "Cookie": f"w2a_phien={token_p}",
            "X-CSRF-Token": ban_ghi_p["csrf"],
        }
        r_su1 = client.post("/api/tai-khoan/khoi-phuc", json={"module_id": "mod-t4", "khoa": "tk-t4-1"}, headers=h_web)
        r_su2 = client.post("/api/sao-luu", json={"mat_khau": "SaoLuuTest123!"}, headers=h_web)
        assert r_su1.status_code == 403 and r_su1.json()["error"]["code"] == "step_up_required"
        assert r_su2.status_code == 403 and r_su2.json()["error"]["code"] == "step_up_required"

        # 4. IDOR: khoá lạ → 404
        r_idor = client.post("/api/tai-khoan/khoi-phuc", json={"module_id": "mod-t4", "khoa": "tk-khong-co"}, headers=h_qt)
        assert r_idor.status_code == 404

        # 5. IDOR email: truyền email tài khoản khác vào body → 400 invalid_value
        r_em = client.post(
            "/api/tai-khoan/khoi-phuc",
            json={"module_id": "mod-t4", "khoa": "tk-t4-1", "email": "nan.nhan@example.com"},
            headers=h_qt,
        )
        assert r_em.status_code == 400 and r_em.json()["error"]["code"] == "invalid_value"

        # 6. Đúng khoá + đúng email (hoặc bỏ trống email) → 200
        r_ok = client.post("/api/tai-khoan/khoi-phuc", json={"module_id": "mod-t4", "khoa": "tk-t4-1"}, headers=h_qt)
        assert r_ok.status_code == 200 and r_ok.json()["thanh_cong"] is True


# ───────────── TRUNG-5 & TRUNG-6: Bắt đột biến M3a, M3b, M6 ─────────────

def test_m3a_khong_ro_mat_khau_vao_log_khi_lay_bi_mat_kho(tmp_path, monkeypatch, caplog):
    """Đột biến M3a: kho_tai_khoan.lay_bi_mat_dang_nhap KHÔNG được ghi mật khẩu thô vào log."""
    monkeypatch.setenv("WEB2API_DATA", str(tmp_path))
    mk_canary = "PW_CANARY_M3A_99x!"
    totp_canary = "JBSWY3DPEHPK3PXP"

    # Chạy với nhà máy log trần để bắt bất kỳ lời gọi log nào cố tình in mật khẩu thô
    cu_factory = logging.getLogRecordFactory()
    logging.setLogRecordFactory(logging.LogRecord)
    try:
        caplog.set_level(logging.DEBUG)
        kq = kho_tai_khoan.luu_tai_khoan("m3a@example.com", mat_khau=mk_canary, totp_secret=totp_canary)
        bm_mk, bm_totp = kho_tai_khoan.lay_bi_mat_dang_nhap(kq["id"])
        assert bm_mk.lay_va_xoa() == mk_canary
        assert bm_totp is not None
        bm_totp.xoa()
    finally:
        logging.setLogRecordFactory(cu_factory)

    assert mk_canary not in caplog.text
    assert totp_canary not in caplog.text


def test_m3b_khong_ro_mat_khau_vao_log_trong_chatgpt_dang_nhap_trinh_duyet(tmp_path, monkeypatch, caplog):
    """Đột biến M3b: chatgpt-web._dang_nhap_bang_trinh_duyet KHÔNG được ghi mật khẩu thô vào log."""
    monkeypatch.setenv("WEB2API_DATA", str(tmp_path))
    cg_mod = _nap_tep_trong_goi("w2a_m3b_cg", GOC / "modules" / "chatgpt-web", "module")

    mod = cg_mod.Module({"id": "chatgpt-web", "tien_to": "cgw"})
    mk_canary = "PW_CANARY_M3B_77z!"

    class TrinhDuyetGia:
        def __init__(self):
            self.da_dien_mk = False

        async def mo_trang(self, url):
            return None

        async def tin_hieu(self, quy_tac):
            return {"da_dang_nhap"} if self.da_dien_mk else set()

        async def dien(self, ten, gia_tri):
            if ten == "mat_khau":
                self.da_dien_mk = True

        async def bam(self, ten):
            return None

        async def lay_cookie(self, *args, **kwargs):
            return {"access_token": "tok-gia-m3b-0123456789"}

        async def cookie(self, *args, **kwargs):
            return {"access_token": "tok-gia-m3b-0123456789"}

    td = TrinhDuyetGia()
    cu_factory = logging.getLogRecordFactory()
    logging.setLogRecordFactory(logging.LogRecord)
    try:
        caplog.set_level(logging.DEBUG)
        asyncio.run(mod._dang_nhap_bang_trinh_duyet("m3b@example.com", BiMatTam(mk_canary), td))
    finally:
        logging.setLogRecordFactory(cu_factory)

    assert td.da_dien_mk, "Test phải thực sự chạy qua bước đọc và điền mật khẩu (dòng 1064-1067)"
    assert mk_canary not in caplog.text


def test_m6_khoa_giao_dich_loai_tru_lan_nhau_va_fail_closed(tmp_path, monkeypatch):
    """Đột biến M6: _khoa_giao_dich phải loại trừ lẫn nhau thật giữa các luồng và fail-closed khi flock lỗi."""
    monkeypatch.setenv("WEB2API_DATA", str(tmp_path))

    # 1. Loại trừ lẫn nhau thật giữa 2 luồng
    dang_trong = 0
    trung_nhau = False
    vao_1 = threading.Event()
    cho_ra_1 = threading.Event()

    def luong_1():
        nonlocal dang_trong, trung_nhau
        with kp._khoa_giao_dich():
            dang_trong += 1
            if dang_trong > 1:
                trung_nhau = True
            vao_1.set()
            cho_ra_1.wait(timeout=2.0)
            dang_trong -= 1

    def luong_2():
        nonlocal dang_trong, trung_nhau
        vao_1.wait(timeout=2.0)
        with kp._khoa_giao_dich():
            dang_trong += 1
            if dang_trong > 1:
                trung_nhau = True
            dang_trong -= 1

    t1 = threading.Thread(target=luong_1)
    t2 = threading.Thread(target=luong_2)
    t1.start()
    t2.start()
    assert vao_1.wait(timeout=2.0)
    time.sleep(0.05)
    assert t2.is_alive(), "Luồng 2 không bị chặn khi luồng 1 đang giữ _khoa_giao_dich (khoá vô hiệu!)"
    cho_ra_1.set()
    t1.join(timeout=2.0)
    t2.join(timeout=2.0)
    assert not trung_nhau

    # Kiểm quyền tệp khoá 0600
    tep_lock = tmp_path / "bi_mat" / f".{kp._TEN_KHO_TRANG_THAI}.lock"
    assert tep_lock.is_file()
    assert (tep_lock.stat().st_mode & 0o777) == 0o600

    # 2. Fail-closed khi flock ném OSError (không yield không khoá)
    da_vao_than = False
    with patch("fcntl.flock", side_effect=OSError("flock bị từ chối")):
        with pytest.raises(OSError):
            with kp._khoa_giao_dich():
                da_vao_than = True
    assert not da_vao_than


def test_conftest_luoi_chan_mang_chan_transport_ghim_ip_ra_ngoai_loopback(monkeypatch):
    """Lưới chặn mạng test/conftest.py phải chặn kết nối trực tiếp ra ngoài loopback
    qua TransportGhimIp (ngay cả khi DNS trả IP công khai trên máy có mạng)."""
    import socket
    from app.tu_xa import _dia_chi_bi_chan

    def _dns_cong_khai(host, port, *a, **kw):
        return [(socket.AF_INET, socket.SOCK_STREAM, 6, "", ("198.51.100.23", port or 443))]

    monkeypatch.setattr(socket, "getaddrinfo", _dns_cong_khai)

    async def _goi():
        async with httpx.AsyncClient(transport=TransportGhimIp(_dia_chi_bi_chan)) as c:
            return await c.get("https://dich-cong-khai.example.test/")

    with pytest.raises(httpx.ConnectError, match="lưới chặn mạng test"):
        asyncio.run(_goi())
