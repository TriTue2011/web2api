# test_agy_login.py — đăng nhập TỰ ĐỘNG cho `agy login`: không dán mã bằng tay.
#
# `agy login --no-browser` in một URL OAuth Google rồi chờ «authorization code (hoặc URL callback đầy đủ)».
# Module agy_login mở URL đó trong hồ sơ trình duyệt đã có tài khoản Google, chọn tài khoản/bấm đồng ý (hoặc đăng nhập
# bằng thông tin đã lưu trong kho) và BẮT URL callback https://antigravity.google/oauth-callback?code=…&state=… để trả
# cho người gọi — người gọi đưa nó cho agy. Mọi thứ kiểm bằng trình duyệt GIẢ; chưa chạy với Google thật.
#
# BẢNG ĐO:
#  (1) URL vào: chỉ https://accounts.google.com/o/oauth2/(v2/)auth, không userinfo, phải có state → khác thì từ chối
#  (2) callback có state KHỚP → success + callback_url; state lệch / host lạ / không có code → bị bỏ qua, KHÔNG success
#  (3) tài khoản đã có phiên: chọn tài khoản + đồng ý → success, KHÔNG gọi đăng nhập mật khẩu
#  (4) không chọn được tài khoản (cần mật khẩu) → gọi do_google_login_steps đúng một lần rồi đồng ý → success
#  (5) gặp thử thách xác minh → need_captcha (chờ người), không tự bấm
#  (6) quá hạn mà chưa có callback → failed; lỗi không chứa mã `code`
#  (7) yêu cầu callback bị HUỶ (không để trang antigravity.google tiêu mã dùng-một-lần)
from __future__ import annotations

import asyncio
import importlib.util
import json
import re
import sqlite3
import threading
from pathlib import Path
from unittest.mock import AsyncMock, Mock

import pytest

import _gia_goi  # noqa: F401
from src import agy_login, auto_login
from src.muse_web_login import _da_vao as _da_vao_goc

AUTH = (
    "https://accounts.google.com/o/oauth2/auth?access_type=offline&client_id=abc&code_challenge=xyz"
    "&code_challenge_method=S256&prompt=consent&redirect_uri=https%3A%2F%2Fantigravity.google%2Foauth-callback"
    "&response_type=code&scope=https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fflexible-api&state=ST123"
)
CB_DUNG = "https://antigravity.google/oauth-callback?code=4%2F0AbCdE&state=ST123"


def _chay(coro):
    return asyncio.run(coro)


# ── Kho tài khoản ─────────────────────────────────────────────────

@pytest.fixture
def kho(monkeypatch, tmp_path):
    duong = str(tmp_path / "kho.db")
    monkeypatch.setenv("ACCOUNTS_DB", duong)
    from src import accounts_db
    monkeypatch.setattr(accounts_db, "_DB_PATH", duong)
    return accounts_db


def test_kho_trong_thu_muc_lam_viec(kho, monkeypatch, tmp_path):
    monkeypatch.chdir(tmp_path)
    monkeypatch.setattr(kho, "_DB_PATH", "accounts.db")
    kho.init_db()
    assert (tmp_path / "accounts.db").is_file()
    assert kho.list_accounts() == []


def test_nang_cap_giu_id_khi_da_xoa_ban_ghi(kho):
    with sqlite3.connect(kho._DB_PATH) as c:
        c.execute("DROP TABLE IF EXISTS accounts")
        c.execute("""
            CREATE TABLE accounts (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                email TEXT NOT NULL UNIQUE,
                password TEXT NOT NULL,
                totp_secret TEXT NOT NULL DEFAULT '',
                label TEXT DEFAULT '',
                created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP,
                updated_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
            )
        """)
        c.executemany(
            "INSERT INTO accounts (email, password) VALUES (?, ?)",
            [("gia-1", "gia"), ("gia-2", "gia"), ("gia-3", "gia")],
        )
        c.execute("DELETE FROM accounts WHERE id = 2")
    c.close()
    kho.init_db()
    assert [(a["email"], a["id"]) for a in kho.list_accounts()] == [
        ("gia-1", 1), ("gia-3", 3),
    ]


def test_doi_mat_khau_khong_xoa_totp_va_nhan(kho):
    kho.init_db()
    kho.save_account("gia", "cu-gia", "hat-gia", "nhãn giả")
    a = kho.save_account("gia", "moi-gia")
    assert a["has_totp"]
    assert a["label"] == "nhãn giả"
    doc = kho.get_account("gia")
    assert doc["password"] == "moi-gia"
    assert doc["totp_secret"] == "hat-gia"


def test_truyen_chuoi_rong_van_xoa_totp_va_nhan(kho):
    kho.init_db()
    kho.save_account("gia", "cu-gia", "hat-gia", "nhãn giả")
    a = kho.save_account("gia", "moi-gia", "", "")
    assert not a["has_totp"]
    assert a["label"] == ""


def test_dia_chi_khac_mien_khong_khop_theo_ho_so(kho):
    kho.init_db()
    dia_chi = "nguoi-b" + "@" + "kho.invalid"
    kho.save_account(dia_chi, "gia")
    assert kho.resolve_account("nguoi-b" + "@" + "khac.invalid") is None
    assert kho.resolve_account(dia_chi)["email"] == dia_chi
    assert kho.resolve_account("google-nguoi-b")["email"] == dia_chi


# ── Camera: giãn cách phát và hạn phiên bộ đàm ───────────────────

@pytest.fixture
def camera(monkeypatch):
    thu_muc = Path(__file__).resolve().parents[1] / "camera"
    monkeypatch.syspath_prepend(str(thu_muc))
    dac_ta = importlib.util.spec_from_file_location("may_chu_camera_gia", thu_muc / "server.py")
    may_chu = importlib.util.module_from_spec(dac_ta)
    dac_ta.loader.exec_module(may_chu)
    monkeypatch.setattr(may_chu._kenh, "dat_so", Mock())
    return may_chu


def test_thu_som_khong_doi_moc_phat(camera, monkeypatch):
    xu_ly = object.__new__(camera._XuLy)
    xu_ly._than_bytes = json.dumps({
        "cam_id": "cam-gia", "am_thanh_b64": "AA==",
    }).encode()
    xu_ly._json = Mock()
    camera._SO_CAM["cam-gia"] = {"name": "loa-gia"}
    monkeypatch.setenv("CAM_PHAT_GIAN_CACH_GIAY", "2")
    dong_ho = Mock()
    monkeypatch.setattr(camera, "time", dong_ho)
    phat = Mock(return_value={})
    monkeypatch.setattr(camera._kenh, "phat_gioi_han", phat)
    dong_ho.monotonic.return_value = 10.0
    xu_ly._phat()
    dong_ho.monotonic.return_value = 11.5
    with pytest.raises(camera._kenh.LoiLoa, match=r"0\.5 giây"):
        xu_ly._phat()
    dong_ho.monotonic.return_value = 12.0
    xu_ly._phat()
    assert phat.call_count == 2


def test_mo_bo_dam_khong_bi_thay_so_sau_khi_tra_camera(camera, monkeypatch):
    from concurrent.futures import ThreadPoolExecutor

    dang_dang_ky = threading.Event()
    da_thay_so = threading.Event()
    so = {}
    da_mo = []

    def dat_so(bang):
        so.clear()
        so.update(bang)
        if "loa-moi" in bang:
            da_thay_so.set()

    def dang_ky_moi():
        xu_ly = object.__new__(camera._XuLy)
        xu_ly._than_bytes = json.dumps({
            "danh_sach": [{"id": "cam-moi", "name": "loa-moi"}],
        }).encode()
        xu_ly._json = Mock()
        dang_dang_ky.set()
        xu_ly._dang_ky()

    def dung_kenh(ten):
        da_mo.append(so[ten]["id"])
        return Mock()

    monkeypatch.setattr(camera._chup, "kiem_ban_ghi", lambda ban: None)
    monkeypatch.setattr(camera._kenh, "dat_so", dat_so)
    monkeypatch.setattr(camera._kenh, "BoDam", dung_kenh)
    camera._dang_ky_bang([{"id": "cam-cu", "name": "loa-cu"}])
    kiem_gian_cach = camera._kiem_gian_cach
    with ThreadPoolExecutor(max_workers=1) as nhom:
        def kiem(ten):
            kiem_gian_cach(ten)
            nhom.submit(dang_ky_moi)
            assert dang_dang_ky.wait(2.0)
            da_thay_so.wait(0.5)

        monkeypatch.setattr(camera, "_kiem_gian_cach", kiem)
        xu_ly = object.__new__(camera._XuLy)
        xu_ly._than_bytes = json.dumps({"cam_id": "cam-cu"}).encode()
        xu_ly._json = Mock()
        xu_ly._bo_dam_mo()
        assert xu_ly._json.call_args.args[0] == 200
        assert xu_ly._json.call_args.args[1]["phien"]
    assert da_mo == ["cam-cu"]
    assert da_thay_so.is_set()
    assert set(so) == {"loa-moi"}


def test_phien_im_tu_dong_khong_can_mo_luot_moi(camera, monkeypatch):
    da_dong = threading.Event()
    dong_ngoai_khoa = []

    def dong():
        dong_ngoai_khoa.append(not camera._BO_DAM._khoa.locked())
        da_dong.set()

    monkeypatch.setenv("CAM_BO_DAM_HET_HAN_GIAY", "0.01")
    monkeypatch.setenv("CAM_KHOA", "khoa-gia-cho-thu-nghiem-0123456789")
    kenh = Mock()
    kenh.return_value.dong.side_effect = dong
    monkeypatch.setattr(camera._kenh, "BoDam", kenh)
    camera._SO_CAM["cam-gia"] = {"name": "loa-gia"}

    def phuc_vu():
        xu_ly = object.__new__(camera._XuLy)
        xu_ly._than_bytes = json.dumps({"cam_id": "cam-gia"}).encode()
        xu_ly._json = Mock()
        xu_ly._bo_dam_mo()
        ma = xu_ly._json.call_args.args[1]["phien"]
        assert da_dong.wait(3.0)
        assert dong_ngoai_khoa == [True]
        xu_ly._than_bytes = json.dumps({"phien": ma}).encode()
        with pytest.raises(camera._kenh.LoiLoa):
            xu_ly._bo_dam_dong()
        kenh.return_value.dong.assert_called_once_with()

    may_chu = Mock()
    may_chu.return_value.serve_forever.side_effect = phuc_vu
    monkeypatch.setattr(camera, "ThreadingHTTPServer", may_chu)
    camera.main()
    may_chu.return_value.serve_forever.assert_called_once_with()


def test_gui_am_sau_khi_luong_nen_don_van_bao_het_han_vi_im(camera, monkeypatch):
    dong_ho = Mock()
    dong_ho.monotonic.return_value = 100.0
    monkeypatch.setattr(camera, "time", dong_ho)
    monkeypatch.setenv("CAM_BO_DAM_HET_HAN_GIAY", "60")
    kenh = Mock()
    monkeypatch.setattr(camera._kenh, "BoDam", kenh)
    camera._SO_CAM["cam-gia"] = {"name": "loa-gia"}
    xu_ly = object.__new__(camera._XuLy)
    xu_ly._than_bytes = json.dumps({"cam_id": "cam-gia"}).encode()
    xu_ly._json = Mock()
    xu_ly._bo_dam_mo()
    ma = xu_ly._json.call_args.args[1]["phien"]

    dong_ho.monotonic.return_value = 161.0
    dung = Mock()
    dung.wait.side_effect = [False, True]
    camera._BO_DAM.don_dinh_ky(dung)
    kenh.return_value.dong.assert_called_once_with()

    xu_ly._than_bytes = json.dumps({"phien": ma, "alaw_b64": "AA=="}).encode()
    with pytest.raises(camera._kenh.LoiLoa, match="hết hạn vì im quá lâu — mở phiên mới"):
        xu_ly._bo_dam_them()
    kenh.return_value.them.assert_not_called()
    kenh.return_value.dong.assert_called_once_with()


def test_luong_nen_quen_ma_het_han_khong_can_mo_phien_moi(camera, monkeypatch):
    dong_ho = Mock()
    dong_ho.monotonic.return_value = 100.0
    monkeypatch.setattr(camera, "time", dong_ho)
    monkeypatch.setenv("CAM_BO_DAM_HET_HAN_GIAY", "60")
    kenh = Mock()
    monkeypatch.setattr(camera._kenh, "BoDam", kenh)
    camera._SO_CAM["cam-gia"] = {"name": "loa-gia"}
    xu_ly = object.__new__(camera._XuLy)
    xu_ly._than_bytes = json.dumps({"cam_id": "cam-gia"}).encode()
    xu_ly._json = Mock()
    xu_ly._bo_dam_mo()
    ma = xu_ly._json.call_args.args[1]["phien"]

    for moc in (161.0, 222.0):
        dong_ho.monotonic.return_value = moc
        dung = Mock()
        dung.wait.side_effect = [False, True]
        camera._BO_DAM.don_dinh_ky(dung)

    assert not camera._BO_DAM._het_han_vi_im
    kenh.return_value.dong.assert_called_once_with()
    xu_ly._than_bytes = json.dumps({"phien": ma, "alaw_b64": "AA=="}).encode()
    with pytest.raises(camera._kenh.LoiLoa, match="phiên bộ đàm không còn"):
        xu_ly._bo_dam_them()


def test_so_ma_het_han_khong_vuot_tran_phien(camera, monkeypatch):
    dong_ho = Mock()
    monkeypatch.setattr(camera, "time", dong_ho)
    monkeypatch.setenv("CAM_BO_DAM_HET_HAN_GIAY", "10")
    monkeypatch.setenv("CAM_BO_DAM_TOI_DA_PHIEN", "1")
    monkeypatch.setattr(camera._kenh, "BoDam", Mock())
    camera._SO_CAM["cam-gia"] = {"name": "loa-gia"}
    xu_ly = object.__new__(camera._XuLy)
    xu_ly._than_bytes = json.dumps({"cam_id": "cam-gia"}).encode()
    xu_ly._json = Mock()

    for moc in (100.0, 111.0):
        dong_ho.monotonic.return_value = moc
        xu_ly._bo_dam_mo()
        ma = xu_ly._json.call_args.args[1]["phien"]
        dong_ho.monotonic.return_value = moc + 10.5
        dung = Mock()
        dung.wait.side_effect = [False, True]
        camera._BO_DAM.don_dinh_ky(dung)
        assert set(camera._BO_DAM._het_han_vi_im) == {ma}

    dong_ho.monotonic.return_value = 122.0
    xu_ly._bo_dam_mo()
    xu_ly._than_bytes = json.dumps({"phien": ma, "alaw_b64": "AA=="}).encode()
    with pytest.raises(camera._kenh.LoiLoa, match="hết hạn vì im quá lâu"):
        xu_ly._bo_dam_them()


def test_kiem_gian_cach_khong_cho_khoa_kenh(camera, monkeypatch):
    from concurrent.futures import ThreadPoolExecutor

    dang_phat = threading.Event()
    nha = threading.Event()
    so = {}

    def dat_so(bang):
        so.clear()
        so.update(bang)

    def phat(ten, am, toi_da):
        if ten == "loa-a":
            dang_phat.set()
            assert nha.wait(5.0)
        assert so[ten]["name"] == ten
        return {"ten": ten, "giay": 1.0}

    def yeu_cau(ma):
        xu_ly = object.__new__(camera._XuLy)
        xu_ly._than_bytes = json.dumps({
            "cam_id": ma, "am_thanh_b64": "AA==",
        }).encode()
        xu_ly._json = Mock()
        xu_ly._phat()
        return xu_ly._json.call_args.args

    monkeypatch.setattr(camera._chup, "kiem_ban_ghi", lambda ban: None)
    monkeypatch.setattr(camera._kenh, "dat_so", dat_so)
    monkeypatch.setattr(camera._kenh, "phat_gioi_han", phat)
    camera._dang_ky_bang([
        {"id": "cam-a", "name": "loa-a"},
        {"id": "cam-b", "name": "loa-b"},
    ])
    with ThreadPoolExecutor(max_workers=2) as nhom:
        a = nhom.submit(yeu_cau, "cam-a")
        try:
            assert dang_phat.wait(2.0)
            b = nhom.submit(yeu_cau, "cam-b")
            assert b.result(timeout=2.0) == (200, {"ten": "loa-b", "giay": 1.0, "ok": True})
            assert not a.done()
        finally:
            nha.set()
        assert a.result(timeout=2.0) == (200, {"ten": "loa-a", "giay": 1.0, "ok": True})


def test_phat_khong_dung_nham_camera_khi_dang_ky_lai(camera, monkeypatch):
    from concurrent.futures import ThreadPoolExecutor

    so = {}
    da_phat = []
    dang_phat = threading.Event()
    dang_dang_ky = threading.Event()
    da_thay_so = threading.Event()
    nha = threading.Event()

    def dat_so(bang):
        so.clear()
        so.update(bang)
        if bang["loa-gia"]["id"] == "cam-moi":
            da_thay_so.set()

    def phat(ten, am, toi_da):
        dang_phat.set()
        assert nha.wait(5.0)
        da_phat.append(so[ten]["id"])
        return {"ten": ten, "giay": 1.0}

    def dang_ky_moi():
        xu_ly = object.__new__(camera._XuLy)
        xu_ly._than_bytes = json.dumps({
            "danh_sach": [{"id": "cam-moi", "name": "loa-gia"}],
        }).encode()
        xu_ly._json = Mock()
        dang_dang_ky.set()
        xu_ly._dang_ky()
        assert xu_ly._json.call_args.args[0] == 200

    monkeypatch.setattr(camera._chup, "kiem_ban_ghi", lambda ban: None)
    monkeypatch.setattr(camera._kenh, "dat_so", dat_so)
    monkeypatch.setattr(camera._kenh, "phat_gioi_han", phat)
    camera._dang_ky_bang([{"id": "cam-cu", "name": "loa-gia"}])
    xu_ly = object.__new__(camera._XuLy)
    xu_ly._than_bytes = json.dumps({
        "cam_id": "cam-cu", "am_thanh_b64": "AA==",
    }).encode()
    xu_ly._json = Mock()

    with ThreadPoolExecutor(max_workers=2) as nhom:
        luot_phat = nhom.submit(xu_ly._phat)
        try:
            assert dang_phat.wait(2.0)
            luot_dang_ky = nhom.submit(dang_ky_moi)
            assert dang_dang_ky.wait(2.0)
            da_thay_so.wait(0.5)
        finally:
            nha.set()
        luot_phat.result(timeout=2.0)
        luot_dang_ky.result(timeout=2.0)

    assert da_phat == ["cam-cu"]
    assert da_thay_so.is_set()
    assert so["loa-gia"]["id"] == "cam-moi"


@pytest.mark.parametrize("duong", ["/phat", "/bo_dam/mo"])
def test_doi_id_cung_ten_loa_van_bi_gian_cach(camera, monkeypatch, duong):
    from io import BytesIO

    dong_ho = Mock()
    dong_ho.monotonic.return_value = 100.0
    monkeypatch.setattr(camera, "time", dong_ho)
    monkeypatch.setenv("CAM_PHAT_GIAN_CACH_GIAY", "2")
    monkeypatch.setattr(camera._chup, "kiem_ban_ghi", lambda ban: None)
    bo_dam = Mock()
    monkeypatch.setattr(camera._kenh, "BoDam", bo_dam)

    def gui(duong, than):
        xu_ly = object.__new__(camera._XuLy)
        du_lieu = json.dumps(than).encode()
        xu_ly.path = duong
        xu_ly.server = Mock(khoa="khoa-gia")
        xu_ly.headers = {
            "Authorization": "Bearer khoa-gia",
            "Content-Length": str(len(du_lieu)),
        }
        xu_ly.rfile = BytesIO(du_lieu)
        xu_ly._json = Mock()
        xu_ly.do_POST()
        return xu_ly._json.call_args.args

    def phat(ten, am, toi_da):
        if ten == "loa-gia":
            assert gui("/dang-ky", {"danh_sach": [
                {"id": "cam-moi", "name": "loa-gia"},
            ]})[0] == 200
            dong_ho.monotonic.return_value = 101.0
            ma, than = gui(duong, {"cam_id": "cam-moi", "am_thanh_b64": "AA=="})
            assert ma == 422
            assert "phát quá dày" in than["loi"]
        return {"ten": ten, "giay": 1.0}

    monkeypatch.setattr(camera._kenh, "phat_gioi_han", phat)
    assert gui("/dang-ky", {"danh_sach": [
        {"id": "cam-cu", "name": "loa-gia"},
    ]})[0] == 200
    assert gui("/phat", {"cam_id": "cam-cu", "am_thanh_b64": "AA=="})[0] == 200
    bo_dam.assert_not_called()


def test_giu_gian_cach_khi_loa_tro_ve_ten_goc(camera, monkeypatch):
    dong_ho = Mock()
    dong_ho.monotonic.return_value = 100.0
    monkeypatch.setattr(camera, "time", dong_ho)
    monkeypatch.setenv("CAM_PHAT_GIAN_CACH_GIAY", "2")
    monkeypatch.setattr(camera._chup, "kiem_ban_ghi", lambda ban: None)
    da_phat = []

    def yeu_cau(ma):
        xu_ly = object.__new__(camera._XuLy)
        xu_ly._than_bytes = json.dumps({
            "cam_id": ma, "am_thanh_b64": "AA==",
        }).encode()
        xu_ly._json = Mock()
        xu_ly._phat()
        assert xu_ly._json.call_args.args[0] == 200

    def phat(ten, am, toi_da):
        da_phat.append(ten)
        if len(da_phat) == 1:
            camera._dang_ky_bang([{"id": "cam-moi", "name": "loa-gia"}])
            dong_ho.monotonic.return_value = 103.0
            yeu_cau("cam-moi")
        return {"ten": ten, "giay": 1.0}

    monkeypatch.setattr(camera._kenh, "phat_gioi_han", phat)
    camera._dang_ky_bang([{"id": "cam-cu", "name": "loa-gia"}])
    yeu_cau("cam-cu")
    dong_ho.monotonic.return_value = 104.0
    with pytest.raises(camera._kenh.LoiLoa, match="phát quá dày"):
        yeu_cau("cam-moi")
    assert len(da_phat) == 2
    dong_ho.monotonic.return_value = 105.0
    yeu_cau("cam-moi")
    assert len(da_phat) == 3


def test_dang_ky_khong_cho_luot_phat_camera_da_go(camera, monkeypatch):
    from concurrent.futures import ThreadPoolExecutor
    from io import BytesIO

    dang_phat = threading.Event()
    nha = threading.Event()
    so = {}

    def dat_so(bang):
        so.clear()
        so.update(bang)

    def phat(ten, am, toi_da):
        dang_phat.set()
        assert nha.wait(5.0)
        assert so[ten]["id"] == "cam-a"
        return {"ten": ten, "giay": 1.0}

    def gui(duong, than):
        xu_ly = object.__new__(camera._XuLy)
        du_lieu = json.dumps(than).encode()
        xu_ly.path = duong
        xu_ly.server = Mock(khoa="khoa-gia")
        xu_ly.headers = {
            "Authorization": "Bearer khoa-gia",
            "Content-Length": str(len(du_lieu)),
        }
        xu_ly.rfile = BytesIO(du_lieu)
        xu_ly._json = Mock()
        xu_ly.do_POST()
        return xu_ly._json.call_args.args

    monkeypatch.setattr(camera._chup, "kiem_ban_ghi", lambda ban: None)
    monkeypatch.setattr(camera._kenh, "dat_so", dat_so)
    monkeypatch.setattr(camera._kenh, "phat_gioi_han", phat)
    assert gui("/dang-ky", {"danh_sach": [
        {"id": "cam-a", "name": "loa-a"},
        {"id": "cam-cu", "name": "loa-cu"},
    ]}) == (200, {"ok": True, "so_camera": 2})

    with ThreadPoolExecutor(max_workers=2) as nhom:
        a = nhom.submit(gui, "/phat", {"cam_id": "cam-a", "am_thanh_b64": "AA=="})
        try:
            assert dang_phat.wait(2.0)
            dang_ky = nhom.submit(gui, "/dang-ky", {
                "danh_sach": [{"id": "cam-b", "name": "loa-b"}],
            })
            assert dang_ky.result(timeout=2.0) == (200, {"ok": True, "so_camera": 1})
            assert not a.done()
            assert set(so) == {"loa-a", "loa-b"}
            assert gui("/chup", {"cam_id": "cam-a"})[0] == 400
        finally:
            nha.set()
        assert a.result(timeout=2.0) == (200, {"ten": "loa-a", "giay": 1.0, "ok": True})
    assert set(so) == {"loa-b"}


def test_dang_ky_khong_cho_luot_phat_truoc_khi_tra_so_that(camera, monkeypatch):
    from concurrent.futures import ThreadPoolExecutor
    from io import BytesIO

    duong_kenh = Path(camera.__file__).with_name("kenh.py")
    dac_ta = importlib.util.spec_from_file_location("kenh_camera_thu", duong_kenh)
    kenh = importlib.util.module_from_spec(dac_ta)
    dac_ta.loader.exec_module(kenh)
    monkeypatch.setattr(camera, "_kenh", kenh)
    monkeypatch.setattr(camera._chup, "kiem_ban_ghi", lambda ban: None)
    dang_do = threading.Event()
    nha = threading.Event()
    loa = Mock(tan_so=16000)
    mo = Mock(return_value=loa)

    def doi_am(am, tan_so, *, do_giay=False):
        # Đăng ký lại khi lượt phát chưa tra sổ camera.
        if do_giay:
            dang_do.set()
            assert nha.wait(5.0)
        return bytes(tan_so * 2)

    def gui(duong, than):
        xu_ly = object.__new__(camera._XuLy)
        du_lieu = json.dumps(than).encode()
        xu_ly.path = duong
        xu_ly.server = Mock(khoa="khoa-gia")
        xu_ly.headers = {
            "Authorization": "Bearer khoa-gia",
            "Content-Length": str(len(du_lieu)),
        }
        xu_ly.rfile = BytesIO(du_lieu)
        xu_ly._json = Mock()
        xu_ly.do_POST()
        return xu_ly._json.call_args.args

    monkeypatch.setattr(kenh, "pcm_mono", doi_am)
    monkeypatch.setattr(kenh, "mo_kenh", mo)
    assert gui("/dang-ky", {"danh_sach": [
        {"id": "cam-a", "name": "loa-a", "kind": "rtsp",
         "url": "rtsp://cam-a.invalid/luong", "cho_loa": True},
    ]}) == (200, {"ok": True, "so_camera": 1})

    with ThreadPoolExecutor(max_workers=2) as nhom:
        a = nhom.submit(gui, "/phat", {"cam_id": "cam-a", "am_thanh_b64": "AA=="})
        try:
            assert dang_do.wait(2.0)
            dang_ky = nhom.submit(gui, "/dang-ky", {
                "danh_sach": [{"id": "cam-b", "name": "loa-b"}],
            })
            assert dang_ky.result(timeout=2.0) == (200, {"ok": True, "so_camera": 1})
            assert not a.done()
            assert gui("/chup", {"cam_id": "cam-a"})[0] == 400
        finally:
            nha.set()
        assert a.result(timeout=2.0) == (200, {"ten": "loa-a", "giay": 1.0, "ok": True})

    mo.assert_called_once_with("cam-a.invalid", "", "", "")
    loa.phat_pcm.assert_called_once_with(bytes(32000))
    loa.dong.assert_called_once_with()
    assert set(kenh._SO) == {"loa-b"}


def test_phat_loi_van_cho_dang_ky_lai(camera, monkeypatch):
    monkeypatch.setattr(camera._chup, "kiem_ban_ghi", lambda ban: None)
    monkeypatch.setattr(camera._kenh, "phat_gioi_han",
                        Mock(side_effect=camera._kenh.LoiLoa("lỗi giả")))
    camera._dang_ky_bang([{"id": "cam-cu", "name": "loa-gia"}])
    xu_ly = object.__new__(camera._XuLy)
    xu_ly._than_bytes = json.dumps({
        "cam_id": "cam-cu", "am_thanh_b64": "AA==",
    }).encode()
    xu_ly._json = Mock()
    with pytest.raises(camera._kenh.LoiLoa, match="lỗi giả"):
        xu_ly._phat()
    assert camera._SO_LUOT_PHAT == 0
    xu_ly._than_bytes = json.dumps({
        "danh_sach": [{"id": "cam-moi", "name": "loa-gia"}],
    }).encode()
    xu_ly._dang_ky()
    assert xu_ly._json.call_args.args == (200, {"ok": True, "so_camera": 1})


# ── (1) kiểm URL vào ──────────────────────────────────────────────

def test_kiem_auth_url_chi_nhan_oauth_google_va_tra_state():
    assert agy_login.kiem_auth_url(AUTH) == "ST123"
    for xau in [
        AUTH.replace("https://", "http://"),
        AUTH.replace("accounts.google.com", "accounts.google.com.evil.example"),
        AUTH.replace("https://", "https://user:pw@"),
        AUTH.replace("/o/oauth2/auth", "/signin/v2/identifier"),
        AUTH.replace("&state=ST123", ""),
        AUTH.replace("antigravity.google%2F", "antigravity.google.evil.example%2F"),
        AUTH + "&redirect_uri=https%3A%2F%2Fevil.example%2F",
        "javascript:alert(1)",
        "",
    ]:
        assert agy_login.kiem_auth_url(xau) is None, xau


# ── (2) nhận diện callback ────────────────────────────────────────

def test_la_callback_phai_khop_host_duong_dan_code_va_state():
    la = agy_login.la_callback
    assert la(CB_DUNG, "ST123")
    assert not la(CB_DUNG, "KHAC")
    assert not la(CB_DUNG.replace("antigravity.google", "antigravity.google.evil.example"), "ST123")
    assert not la(CB_DUNG.replace("/oauth-callback", "/khac"), "ST123")
    assert not la("https://antigravity.google/oauth-callback?state=ST123", "ST123")
    assert not la(CB_DUNG.replace("https://", "http://"), "ST123")


# ── trình duyệt giả ───────────────────────────────────────────────

class _Req:
    def __init__(self, url):
        self.url = url


class _Route:
    def __init__(self, url):
        self.request = _Req(url)
        self.da_huy = False

    async def abort(self):
        self.da_huy = True


class _Trang:
    """Trang giả: goto → accounts.google.com; `phat_callback` mô phỏng Google chuyển hướng tới callback."""

    def __init__(self, callback_url=CB_DUNG):
        self.url = ""
        self.handler = None
        self.routes = []
        self.callback_url = callback_url

    async def route(self, mau, handler):
        self.handler = handler

    async def goto(self, url, **kw):
        self.url = "https://accounts.google.com/o/oauth2/auth?x=1"

    async def bring_to_front(self):
        pass

    async def phat_callback(self):
        r = _Route(self.callback_url)
        self.routes.append(r)
        await self.handler(r)


class _Ctx:
    def __init__(self, trang):
        self.pages = [trang]


class _Pool:
    def __init__(self, trang):
        self.ctx = _Ctx(trang)
        self.dang = []

    async def get(self, **kw):
        return self.ctx

    def dau_dang_nhap(self, p):
        self.dang.append(("bat", p))

    def xong_dang_nhap(self, p):
        self.dang.append(("xong", p))

    async def close_profile(self, p, **kw):
        pass


@pytest.fixture
def moi(monkeypatch):
    """Dựng môi trường giả; trả (trang, nhat_ky_goi)."""
    trang = _Trang()
    nhat_ky = []
    monkeypatch.setattr(agy_login, "pool", _Pool(trang))
    monkeypatch.setattr(agy_login, "HAN_CHO_S", 3.0)

    async def thu_thach(page):
        return False

    monkeypatch.setattr(agy_login, "_co_thu_thach", thu_thach)
    return trang, nhat_ky


async def _doi(session, task_timeout=10):
    t = agy_login._tasks[session.profile]
    await asyncio.wait_for(t, task_timeout)


@pytest.fixture
def nhom_trinh_duyet(monkeypatch, tmp_path):
    from unittest.mock import AsyncMock
    from src import browser_pool as b

    nhom = b.BrowserPool()
    monkeypatch.setattr(nhom, "start", AsyncMock())
    monkeypatch.setattr(b.settings, "data_dir", tmp_path)
    monkeypatch.setattr(b, "CHO_CHO_TRONG_GIAY", 0.1)
    return nhom


def test_page_khong_mo_khi_het_cho(monkeypatch, nhom_trinh_duyet):
    from unittest.mock import AsyncMock
    from src import browser_pool as b

    nhom = nhom_trinh_duyet
    for ten in ("hs-a", "hs-b"):
        nhom._contexts[ten] = b._PoolEntry(ctx=_Ctx(_Trang()), page=_Trang(), headless=True, last_used=0)
        nhom._manual_profiles.add(ten)
    mo = AsyncMock(return_value=(_Ctx(_Trang()), _Trang()))
    monkeypatch.setattr(nhom, "_open_context", mo)

    async def chay():
        with pytest.raises(b.TranNguCanh):
            async with nhom.page("hs-gia"):
                pytest.fail("Đã mở khi hết chỗ")

    _chay(chay())
    mo.assert_not_awaited()


def test_page_huy_khi_gan_theo_doi_phai_dong_ngu_canh(monkeypatch, nhom_trinh_duyet):
    from unittest.mock import AsyncMock, Mock
    from src import browser_pool as b

    nhom = nhom_trinh_duyet
    ctx = _Ctx(_Trang())
    ctx.close = AsyncMock()
    monkeypatch.setattr(nhom, "_open_context", AsyncMock(return_value=(ctx, ctx.pages[0])))
    monkeypatch.setattr(b, "_attach_model_tracker", Mock(side_effect=asyncio.CancelledError()))

    async def chay():
        with pytest.raises(asyncio.CancelledError):
            async with nhom.page("hs-gia"):
                pytest.fail("Đã giao trang khi khởi tạo chưa xong")
        ctx.close.assert_awaited_once()
        assert not nhom.is_loaded("hs-gia")
        assert nhom._so_cho_da_dung() == 0

    _chay(chay())


def test_ngữ_canh_tam_giu_cho_den_khi_dong_xong(monkeypatch, tmp_path, nhom_trinh_duyet):
    from unittest.mock import AsyncMock
    from src import browser_pool as b

    nhom = nhom_trinh_duyet
    (tmp_path / "profiles" / "hs-tam").mkdir(parents=True)
    dang_dong = asyncio.Event()
    cho_dong = asyncio.Event()
    ctx = _Ctx(_Trang())
    ctx.cookies = AsyncMock(return_value=[])

    async def dong():
        dang_dong.set()
        await cho_dong.wait()

    ctx.close = dong
    ctx2 = _Ctx(_Trang())
    mo = AsyncMock(side_effect=[(ctx, ctx.pages[0]), (ctx2, ctx2.pages[0])])
    monkeypatch.setattr(nhom, "_open_context", mo)

    async def chay():
        viec = asyncio.create_task(nhom.read_cookies("hs-tam", "https://example.invalid/"))
        try:
            await asyncio.wait_for(dang_dong.wait(), 1)
            # Một chỗ tạm không độc chiếm cả trần hai trình duyệt; mở tay
            # để hồ sơ thứ hai không bị nhả như ngữ cảnh nhàn rỗi.
            assert await nhom.get("hs-khac", manual=True) is ctx2
            with pytest.raises(b.TranNguCanh):
                await nhom.get("hs-thu-ba")
            assert mo.await_count == 2
        finally:
            cho_dong.set()
            await viec

    _chay(chay())


@pytest.mark.parametrize("tam", [False, True])
def test_huy_cho_dong_van_giu_cho_trinh_duyet(monkeypatch, tmp_path, nhom_trinh_duyet, tam):
    from unittest.mock import AsyncMock
    from src import browser_pool as b

    nhom = nhom_trinh_duyet
    (tmp_path / "profiles" / "hs-gia").mkdir(parents=True)
    monkeypatch.setattr(b, "TRAN_NGU_CANH_DONG_THOI", 1)
    da_vao = asyncio.Event()
    cho_dong = asyncio.Event()
    da_dong = asyncio.Event()
    ctx = _Ctx(_Trang())
    ctx.cookies = AsyncMock(return_value=[])

    async def dong():
        da_vao.set()
        await cho_dong.wait()
        da_dong.set()

    ctx.close = dong
    mo = AsyncMock(return_value=(ctx, ctx.pages[0]))
    monkeypatch.setattr(nhom, "_open_context", mo)

    async def chay():
        if tam:
            viec = asyncio.create_task(nhom.read_cookies("hs-gia", "https://example.invalid/"))
        else:
            await nhom.get("hs-gia")
            viec = asyncio.create_task(nhom.close_profile("hs-gia"))
        try:
            await asyncio.wait_for(da_vao.wait(), 1)
            viec.cancel()
            with pytest.raises(asyncio.CancelledError):
                await asyncio.wait_for(viec, 1)
            with pytest.raises(b.TranNguCanh):
                await asyncio.wait_for(nhom.get("hs-khac"), 1)
            assert mo.await_count == 1
        finally:
            cho_dong.set()
        await asyncio.wait_for(da_dong.wait(), 1)
        assert await nhom.get("hs-khac") is ctx

    _chay(chay())


def test_nha_trinh_duyet_cham_khong_giu_khoa_hay_mo_qua_han(monkeypatch, nhom_trinh_duyet):
    from unittest.mock import AsyncMock
    from src import browser_pool as b

    nhom = nhom_trinh_duyet
    monkeypatch.setattr(b, "TRAN_NGU_CANH_DONG_THOI", 1)
    da_vao = asyncio.Event()
    cho_dong = asyncio.Event()
    da_dong = asyncio.Event()
    ctx = _Ctx(_Trang())

    async def dong():
        da_vao.set()
        await cho_dong.wait()
        da_dong.set()

    ctx.close = dong
    mo = AsyncMock(return_value=(ctx, ctx.pages[0]))
    monkeypatch.setattr(nhom, "_open_context", mo)

    async def chay():
        await nhom.get("hs-cu")
        viec = asyncio.create_task(nhom.get("hs-moi"))
        try:
            await asyncio.wait_for(da_vao.wait(), 1)
            assert not nhom._khoa_mo.locked()
            with pytest.raises(b.TranNguCanh):
                await asyncio.wait_for(viec, 1)
            assert mo.await_count == 1
        finally:
            cho_dong.set()
            await asyncio.gather(viec, return_exceptions=True)
        await asyncio.wait_for(da_dong.wait(), 1)
        assert mo.await_count == 1

    _chay(chay())


def test_dang_co_cho_dong_thi_khong_nha_them(monkeypatch, nhom_trinh_duyet):
    from unittest.mock import AsyncMock
    from src import browser_pool as b

    nhom = nhom_trinh_duyet
    monkeypatch.setattr(b, "CHO_CHO_TRONG_GIAY", 1.0)
    da_vao = asyncio.Event()
    cho_dong = asyncio.Event()

    async def dong():
        da_vao.set()
        await cho_dong.wait()

    for ten in ("hs-a", "hs-b"):
        ctx = _Ctx(_Trang())
        ctx.close = dong if ten == "hs-a" else AsyncMock()
        nhom._contexts[ten] = b._PoolEntry(ctx=ctx, page=_Trang(), headless=True, last_used=0)
    monkeypatch.setattr(nhom, "_open_context", AsyncMock(return_value=(_Ctx(_Trang()), _Trang())))

    async def chay():
        cu = asyncio.create_task(nhom.close_profile("hs-a"))
        await asyncio.wait_for(da_vao.wait(), 1)
        moi = asyncio.create_task(nhom.get("hs-c"))
        try:
            await asyncio.sleep(0.05)
            assert nhom.is_loaded("hs-b")
        finally:
            cho_dong.set()
        await asyncio.gather(cu, moi)
        assert nhom.is_loaded("hs-b")

    _chay(chay())


def test_get_tinh_ca_thoi_gian_cho_khoa_mo(monkeypatch, nhom_trinh_duyet):
    from unittest.mock import AsyncMock
    from src import browser_pool as b

    nhom = nhom_trinh_duyet
    for ten in ("hs-a", "hs-b"):
        nhom._contexts[ten] = b._PoolEntry(ctx=_Ctx(_Trang()), page=_Trang(), headless=True, last_used=0)
        nhom._manual_profiles.add(ten)
    mo = AsyncMock(return_value=(_Ctx(_Trang()), _Trang()))
    monkeypatch.setattr(nhom, "_open_context", mo)

    async def chay():
        nhom._khoa_mo = asyncio.Lock()
        await nhom._khoa_mo.acquire()
        bat_dau = asyncio.get_running_loop().time()
        viec = asyncio.create_task(nhom.get("hs-gia"))
        await asyncio.sleep(0.09)
        nhom._khoa_mo.release()
        with pytest.raises(b.TranNguCanh):
            await asyncio.wait_for(viec, 1)
        assert asyncio.get_running_loop().time() - bat_dau < 0.15

    _chay(chay())
    mo.assert_not_awaited()


@pytest.mark.parametrize("loi", [RuntimeError, asyncio.CancelledError])
def test_dong_ngữ_canh_neu_khoi_tao_hong(monkeypatch, nhom_trinh_duyet, loi):
    from types import SimpleNamespace
    from unittest.mock import AsyncMock
    from src import browser_pool as b

    nhom = nhom_trinh_duyet
    ctx = _Ctx(_Trang())
    ctx.close = AsyncMock()
    trinh_duyet = SimpleNamespace(launch_persistent_context=AsyncMock(return_value=ctx))
    monkeypatch.setattr(b.settings, "browser", "firefox")
    monkeypatch.setattr(nhom, "_playwright_goc", SimpleNamespace(firefox=trinh_duyet))
    monkeypatch.setattr(nhom, "_giu_cho_ngu_canh", AsyncMock())
    monkeypatch.setattr(nhom, "_ap_cookie_moi", AsyncMock(side_effect=loi))

    with pytest.raises(loi):
        _chay(nhom.get("hs-gia"))
    ctx.close.assert_awaited_once()
    assert not nhom.is_loaded("hs-gia")


def test_mo_tay_lai_hong_khong_giu_co_ban(monkeypatch, nhom_trinh_duyet):
    from unittest.mock import AsyncMock

    nhom = nhom_trinh_duyet
    ctx = _Ctx(_Trang())
    ctx.close = AsyncMock()
    monkeypatch.setattr(nhom, "_giu_cho_ngu_canh", AsyncMock())
    monkeypatch.setattr(nhom, "_open_context", AsyncMock(side_effect=[
        (ctx, ctx.pages[0]), RuntimeError("Lỗi giả"),
    ]))

    async def chay():
        await nhom.get("hs-gia", manual=True)
        assert nhom.is_manual("hs-gia")
        with pytest.raises(RuntimeError):
            await nhom.get("hs-gia", manual=True, force_recreate=True)
        assert not nhom.is_manual("hs-gia")
        assert not nhom.is_loaded("hs-gia")

    _chay(chay())


def test_hai_luot_cung_ho_so_huy_luot_dang_don_context(monkeypatch):
    async def chay():
        dang_don = asyncio.Event()
        nha = asyncio.Event()
        da_chay = []

        async def don(profile, **kw):
            if not dang_don.is_set():
                dang_don.set()
                await nha.wait()

        async def xu_ly(session, password):
            da_chay.append(session)

        monkeypatch.setattr(auto_login.pool, "close_profile", don)
        monkeypatch.setattr(auto_login, "_run", xu_ly)
        monkeypatch.setattr(auto_login, "_tasks", {})
        monkeypatch.setattr(auto_login, "_sessions", {})
        p = "ho-so-gia"
        mot = asyncio.create_task(auto_login.start_auto_login(p, "gia-1", "gia"))
        await asyncio.wait_for(dang_don.wait(), 2)
        try:
            assert mot.done()
            cu = auto_login._tasks[p]
            hai = await auto_login.start_auto_login(p, "gia-2", "gia")
            await auto_login._tasks[p]
            assert cu.cancelled()
            assert auto_login.get_session(p) is hai
            assert da_chay == [hai]
        finally:
            nha.set()
            await mot

    _chay(chay())


# ── (3) SSO: chọn tài khoản + đồng ý ──────────────────────────────

def test_da_co_phien_chon_tai_khoan_va_dong_y_thi_thanh_cong_khong_nhap_mat_khau(monkeypatch, moi):
    trang, nk = moi

    async def chon(page, email):
        nk.append(("chon", email))
        return True

    async def dong_y(page, timeout=8.0):
        nk.append("dong_y")
        await trang.phat_callback()
        return True

    async def mat_khau(*a, **k):
        nk.append("mat_khau")
        return True

    monkeypatch.setattr(agy_login, "_pick_google_account", chon)
    monkeypatch.setattr(agy_login, "click_google_oauth_consent", dong_y)
    monkeypatch.setattr(agy_login, "do_google_login_steps", mat_khau)

    async def chay():
        s = await agy_login.start_agy_login("agy-t1", "a@example.com", "mk", AUTH)
        await _doi(s)
        return s

    s = _chay(chay())
    assert s.state == "success", (s.state, s.error)
    assert s.callback_url == CB_DUNG
    assert ("chon", "a@example.com") in nk and "mat_khau" not in nk
    assert trang.routes[0].da_huy, "yêu cầu callback phải bị huỷ để mã dùng-một-lần không bị trang tiêu mất"
    d = s.to_dict()
    assert d["callback_url"] == CB_DUNG
    assert ("bat", "agy-t1") in agy_login.pool.dang and ("xong", "agy-t1") in agy_login.pool.dang


def test_agy_mo_duoc_trinh_duyet_that_va_luot_khac_khong_dong_duoc(monkeypatch, moi, nhom_trinh_duyet):
    from unittest.mock import AsyncMock
    from src import browser_pool as b

    trang = moi[0]
    nhom = nhom_trinh_duyet
    ctx = _Ctx(trang)
    ctx.close = AsyncMock()
    monkeypatch.setattr(nhom, "_open_context", AsyncMock(return_value=(ctx, trang)))
    monkeypatch.setattr(agy_login, "pool", nhom)
    bi_tu_choi = []

    async def cap_quyen(page):
        try:
            await asyncio.create_task(nhom.get("agy-that", force_recreate=True))
        except b.HoSoDangBan:
            bi_tu_choi.append(True)
        await trang.phat_callback()
        return True

    monkeypatch.setattr(agy_login, "_bam_cap_quyen", cap_quyen)

    async def chay():
        s = await agy_login.start_agy_login("agy-that", "a@example.invalid", "mk-gia", AUTH)
        await _doi(s)
        return s

    s = _chay(chay())
    assert s.state == "success", (s.state, s.error)
    assert bi_tu_choi == [True]


def test_trang_cap_quyen_cuoi_thi_bam_dong_y_chu_khong_chon_lai_tai_khoan(monkeypatch, moi):
    trang, nk = moi

    class Nut:
        first = property(lambda self: self)

        async def is_visible(self):
            return True

        async def click(self, **kw):
            nk.append("cap_quyen")
            await trang.phat_callback()

    def tim(chon):
        assert chon == "#submit_approve_access button"
        return Nut()

    async def khong_duoc_goi(*a, **kw):
        raise AssertionError("trang cấp quyền không phải trang chọn tài khoản")

    trang.locator = tim
    monkeypatch.setattr(agy_login, "_pick_google_account", khong_duoc_goi)
    monkeypatch.setattr(agy_login, "click_google_oauth_consent", khong_duoc_goi)
    assert _chay(agy_login.noi_ngay("p1", "a@example.com", "mk", AUTH)) == CB_DUNG
    assert nk.count("cap_quyen") == 1


def test_callback_sai_state_khong_tinh_la_thanh_cong(monkeypatch, moi):
    trang, nk = moi
    trang.callback_url = CB_DUNG.replace("ST123", "GIAMAO")

    async def chon(page, email):
        return True

    async def dong_y(page, timeout=8.0):
        await trang.phat_callback()
        return True

    monkeypatch.setattr(agy_login, "_pick_google_account", chon)
    monkeypatch.setattr(agy_login, "click_google_oauth_consent", dong_y)

    async def chay():
        s = await agy_login.start_agy_login("agy-t2", "a@example.com", "mk", AUTH)
        await _doi(s)
        return s

    s = _chay(chay())
    assert s.state == "failed"
    assert not s.callback_url
    assert "GIAMAO" not in (s.error or "") and "code=" not in (s.error or "")


# ── Codex: cấp quyền và bắt địa chỉ quay về ──────────────────────

_CODEX_AUTH = (
    "https://auth.openai.com/oauth/authorize?state=luot-gia"
    "&redirect_uri=http%3A%2F%2Flocalhost%3A1455%2Fauth%2Fcallback"
)
_CODEX_CB = "http://localhost:1455/auth/callback?state=luot-gia&code=ma-gia"


class _TrangCodex:
    def __init__(self):
        self.url = "https://auth.openai.com/sign-in-with-chatgpt/codex/consent"
        self.chu = "dich@example.invalid"
        self.yeu_cau = []
        self.bam = 0
        self.thu_thach = False
        self.dong = 0
        self.giay = 0

    def on(self, ten, ham):
        assert ten == "request"
        self.ham = ham

    def remove_listener(self, ten, ham):
        assert ten == "request" and ham is self.ham
        self.ham = None

    async def goto(self, url, **kw):
        for dia_chi in self.yeu_cau:
            self.ham(_Req(dia_chi))

    async def content(self):
        return self.chu

    def locator(self, chon):
        trang = self

        class Nut:
            first = last = property(lambda self: self)

            async def count(self):
                return int('button:has-text("Tiếp tục")' in chon)

            async def inner_text(self, **kw):
                return trang.chu if chon == "body" else "Tiếp tục"

            async def click(self, **kw):
                trang.bam += 1
                trang.ham(_Req(_CODEX_CB))

        return Nut()


@pytest.fixture
def codex_gia(monkeypatch):
    from types import SimpleNamespace
    from src import codex_google_onboard as c
    from src.solvers import turnstile

    trang = _TrangCodex()
    p = _Pool(trang)

    async def dong(profile, **kw):
        trang.dong += 1

    async def ngu(giay):
        trang.giay += giay

    async def thu_thach(page):
        return page.thu_thach

    p.close_profile = dong
    monkeypatch.setattr(c, "pool", p)
    # Cổng chờ điều khiển được cho tác vụ nền chờ người: giữ coroutine
    # lại thay vì để nó chạy hết 900 nhịp trong cùng vòng lặp giả, để
    # test kiểm trạng thái ngay khi API trả rồi mới cho nó chạy tiếp.
    trang.tac_vu_cho = []

    def tao_tac_vu(coro):
        trang.tac_vu_cho.append(coro)
        return coro

    monkeypatch.setattr(c, "_tao_tac_vu", tao_tac_vu)
    monkeypatch.setattr(c, "asyncio", SimpleNamespace(sleep=ngu))
    monkeypatch.setattr(c, "time", SimpleNamespace(time=lambda: trang.giay))
    monkeypatch.setattr(turnstile, "is_challenge_showing", thu_thach)

    def chay():
        req = c.CodexGoogleOnboardReq(
            profile="ho-so-gia", auth_url=_CODEX_AUTH,
            email="dich@example.invalid", headless=False,
        )
        return _chay(c.run_codex_google_onboard(req))

    return trang, chay, p


@pytest.mark.parametrize("sai", [
    _CODEX_CB.replace("localhost", "localhost.example.invalid"),
    _CODEX_CB.replace("1455", "1456"),
    _CODEX_CB.replace("/auth/callback", "/khac"),
    _CODEX_CB.replace("http://", "https://"),
    _CODEX_CB.replace("luot-gia", "luot-khac"),
    _CODEX_CB.replace("state=luot-gia&", ""),
    _CODEX_CB + "&state=luot-khac",
    _CODEX_CB + "&code=ma-khac",
    "https://example.invalid/?next=localhost&code=ma-gia",
])
def test_codex_bo_qua_callback_sai_va_nhan_dung_luot(codex_gia, sai):
    trang, chay, _ = codex_gia
    trang.yeu_cau = [sai, _CODEX_CB]
    assert chay() == {"state": "success", "redirect_url": _CODEX_CB}


def test_codex_url_ipv6_sai_khong_mo_trinh_duyet(codex_gia, monkeypatch):
    from src import codex_google_onboard as c

    _, _, p = codex_gia

    async def cam_mo(**kw):
        pytest.fail("URL sai không được mở trình duyệt")

    monkeypatch.setattr(p, "get", cam_mo)
    req = c.CodexGoogleOnboardReq(
        profile="ho-so-gia",
        auth_url=_CODEX_AUTH.replace("auth.openai.com", "[sai"),
    )
    assert _chay(c.run_codex_google_onboard(req)) == {
        "state": "failed", "error": "URL OAuth không hợp lệ",
    }


def test_codex_callback_tu_choi_thi_dung_ngay(codex_gia):
    trang, chay, _ = codex_gia
    trang.yeu_cau = [
        _CODEX_CB.replace("code=ma-gia", "error=access_denied&error_description=noi-dung-rieng")
    ]
    kq = chay()
    assert kq["state"] == "failed" and "từ chối" in kq["error"]
    assert "noi-dung-rieng" not in repr(kq)
    assert trang.giay < 5 and not trang.bam


@pytest.mark.parametrize("co_phien_cu", [True, False])
def test_openai_khong_nhan_token_khi_ca_hai_email_rong(monkeypatch, co_phien_cu):
    from unittest.mock import AsyncMock, MagicMock
    from src import chatgpt_login, openai_native_login as o

    trang = MagicMock()
    trang.url = "https://chatgpt.com/"
    trang.goto = AsyncMock()
    trang.bring_to_front = AsyncMock()
    ctx = MagicMock(pages=[trang])
    ctx.clear_cookies = AsyncMock()
    monkeypatch.setattr(o.pool, "get", AsyncMock(return_value=ctx))
    monkeypatch.setattr(o.asyncio, "sleep", AsyncMock())
    monkeypatch.setattr(o, "_phien_da_chet", AsyncMock(return_value=False))
    monkeypatch.setattr(o, "_dua_phien_ve_chatgpt", AsyncMock(return_value=False))
    monkeypatch.setattr(o, "_qua_man_chan", AsyncMock())
    monkeypatch.setattr(o, "_dien", AsyncMock(return_value=True))
    monkeypatch.setattr(o, "_cho_mot_trong", AsyncMock(return_value=o._O_MAT_KHAU))
    monkeypatch.setattr(o, "_cho_roi_openai", AsyncMock())
    monkeypatch.setattr(o, "_co_o_ma", AsyncMock(return_value=False))
    monkeypatch.setattr(o, "_loi_openai", AsyncMock(return_value=None))
    token = ("token-gia", "  ", "xem-truoc-gia")
    doc = AsyncMock(side_effect=[token if co_phien_cu else (None, None, None)] + [token] * 6)
    monkeypatch.setattr(chatgpt_login, "_scrape_chatgpt_token", doc)
    phien = o.OpenAILoginSession(profile="openai-gia", email="", state="starting")
    with pytest.raises(RuntimeError, match="không lấy được access token"):
        _chay(o._run_inner(phien, ""))
    assert not phien.access_token
    assert phien.state != "success"
    assert ctx.clear_cookies.await_count == (2 if co_phien_cu else 0)


@pytest.mark.parametrize("co_phien_cu", [True, False])
def test_openai_khong_nhan_token_cua_tai_khoan_khac_du_email_trang_dung(monkeypatch, co_phien_cu):
    from unittest.mock import MagicMock
    from src import chatgpt_login, openai_native_login as o

    trang = MagicMock()
    trang.url = "https://chatgpt.com/"
    trang.goto = AsyncMock()
    trang.bring_to_front = AsyncMock()
    ctx = MagicMock(pages=[trang])
    ctx.clear_cookies = AsyncMock()
    monkeypatch.setattr(o.pool, "get", AsyncMock(return_value=ctx))
    monkeypatch.setattr(o.asyncio, "sleep", AsyncMock())
    monkeypatch.setattr(o, "_phien_da_chet", AsyncMock(return_value=False))
    monkeypatch.setattr(o, "_dua_phien_ve_chatgpt", AsyncMock(return_value=False))
    monkeypatch.setattr(o, "_qua_man_chan", AsyncMock())
    monkeypatch.setattr(o, "_dien", AsyncMock(return_value=True))
    monkeypatch.setattr(o, "_cho_mot_trong", AsyncMock(return_value=o._O_MAT_KHAU))
    monkeypatch.setattr(o, "_cho_roi_openai", AsyncMock())
    monkeypatch.setattr(o, "_co_o_ma", AsyncMock(return_value=False))
    monkeypatch.setattr(o, "_loi_openai", AsyncMock(return_value=None))
    sai = ("token-khac", "tai-khoan-gia", "xem-truoc-khac")
    dung = ("token-dung", "tai-khoan-gia", "xem-truoc-dung")
    doc = AsyncMock(side_effect=[sai if co_phien_cu else (None, None, None), sai, dung])
    monkeypatch.setattr(chatgpt_login, "_scrape_chatgpt_token", doc)
    monkeypatch.setattr(chatgpt_login, "_email_trong_token", {
        "token-khac": "tai-khoan-khac", "token-dung": "tai-khoan-gia",
    }.get)
    phien = o.OpenAILoginSession(profile="openai-gia", email="tai-khoan-gia", state="starting")
    _chay(o._run_inner(phien, ""))
    assert phien.state == "success"
    assert phien.access_token == "token-dung"
    assert phien.access_token_preview == "xem-truoc-dung"
    assert phien.captured_email == phien.email
    assert ctx.clear_cookies.await_count == (2 if co_phien_cu else 0)


@pytest.mark.parametrize("sai", [
    _CODEX_CB.replace("luot-gia", "luot-khac").replace("code=ma-gia", "error=access_denied"),
    _CODEX_CB.replace("localhost", "gia@localhost"),
    _CODEX_CB + "&state=",
    _CODEX_CB + "&code=",
    _CODEX_CB.replace("ma-gia", "%20"),
])
def test_openai_codex_bo_qua_callback_sai_truoc_callback_dung(sai):
    from types import SimpleNamespace
    from src import openai_native_login as o

    trang = _TrangCodex()
    trang.yeu_cau = [sai, _CODEX_CB]
    phien = SimpleNamespace(lien_ket_url=_CODEX_AUTH)
    assert _chay(o._dong_y_codex(phien, trang, "", cho_giay=0)) == _CODEX_CB


@pytest.mark.parametrize("loi", ["error=", "error=access_denied&error_description=noi-dung-rieng"])
def test_openai_codex_callback_co_loi_khong_nhan_ma(loi):
    from types import SimpleNamespace
    from src import openai_native_login as o

    trang = _TrangCodex()
    trang.yeu_cau = [_CODEX_CB + "&" + loi]
    phien = SimpleNamespace(lien_ket_url=_CODEX_AUTH)
    with pytest.raises(RuntimeError, match="từ chối") as bat:
        _chay(o._dong_y_codex(phien, trang, "", cho_giay=0))
    assert "noi-dung-rieng" not in str(bat.value)
    assert "ma-gia" not in str(bat.value)


def test_openai_het_han_tu_luc_xong_codex_khong_xoa_phien_moi(monkeypatch):
    from unittest.mock import AsyncMock, MagicMock
    from src import openai_native_login as o

    async def chay():
        dang_noi = asyncio.Event()
        cho_noi = asyncio.Event()
        ho_so = "openai-het-han-gia"
        monkeypatch.setattr(o, "_GIU_KET_QUA_GIAY", 0.1)
        monkeypatch.setattr(o, "_sessions", {})
        monkeypatch.setattr(o, "_tasks", {})
        monkeypatch.setattr(o.pool, "dau_dang_nhap", MagicMock())
        monkeypatch.setattr(o.pool, "xong_dang_nhap", MagicMock())
        monkeypatch.setattr(o.pool, "close_profile", AsyncMock())

        async def dang_nhap(session, password):
            session.access_token = "token-gia"
            session.access_token_preview = "xem-truoc-gia"
            session.state = "success"

        async def noi(session, password):
            dang_noi.set()
            await cho_noi.wait()
            session.lien_ket_callback = _CODEX_CB

        monkeypatch.setattr(o, "_run_inner", dang_nhap)
        monkeypatch.setattr(o, "_noi_codex", noi)
        cu = await o.start_openai_login(ho_so, "tai-khoan-gia", "", "hat-giong-gia", _CODEX_AUTH)
        tac_vu = o._tasks[ho_so]
        await asyncio.wait_for(dang_noi.wait(), 1.0)
        await asyncio.sleep(0.15)
        assert o._sessions[ho_so] is cu
        assert cu.access_token and not cu.lien_ket_callback
        cho_noi.set()
        await tac_vu
        assert ho_so not in o._tasks
        assert o._sessions[ho_so] is cu
        assert cu.lien_ket_callback == _CODEX_CB
        await asyncio.sleep(0.15)
        assert ho_so not in o._sessions
        assert not cu.access_token and not cu.access_token_preview
        assert not cu.totp_secret and not cu.lien_ket_url and not cu.lien_ket_callback

        cu = await o.start_openai_login(ho_so, "tai-khoan-gia", "")
        await o._tasks[ho_so]
        monkeypatch.setattr(o, "_GIU_KET_QUA_GIAY", 10.0)
        moi = await o.start_openai_login(ho_so, "tai-khoan-moi-gia", "")
        await o._tasks[ho_so]
        await asyncio.sleep(0.15)
        assert not cu.access_token
        assert o._sessions[ho_so] is moi
        assert moi.access_token == "token-gia"

    _chay(chay())


def test_openai_chi_go_tac_vu_khi_da_dong_xong_ho_so(monkeypatch):
    from unittest.mock import MagicMock
    from src import openai_native_login as o

    async def chay():
        ho_so = "openai-dong-gia"
        dang_dong = asyncio.Event()
        cho_dong = asyncio.Event()
        monkeypatch.setattr(o, "_sessions", {})
        monkeypatch.setattr(o, "_tasks", {})
        monkeypatch.setattr(o.pool, "dau_dang_nhap", MagicMock())
        monkeypatch.setattr(o.pool, "xong_dang_nhap", MagicMock())

        async def dang_nhap(session, password):
            session.state = "success"
            session.access_token = "token-gia"

        async def dong(profile, **kw):
            dang_dong.set()
            await cho_dong.wait()

        monkeypatch.setattr(o, "_run_inner", dang_nhap)
        monkeypatch.setattr(o.pool, "close_profile", dong)
        phien = await o.start_openai_login(ho_so, "tai-khoan-gia", "")
        tac_vu = o._tasks[ho_so]
        await asyncio.wait_for(dang_dong.wait(), 1.0)
        try:
            assert not tac_vu.done()
            assert o._tasks.get(ho_so) is tac_vu
        finally:
            cho_dong.set()
            await tac_vu
        assert ho_so not in o._tasks
        assert o.get_session(ho_so) is phien
        assert phien.access_token == "token-gia"

    _chay(chay())


@pytest.mark.parametrize("chu", [
    "khac@example.invalid",
    "phu-dich@example.invalid",
    "Không hiện tài khoản",
    "dich@example.invalid\nkhac@example.invalid",
])
def test_codex_khong_cap_quyen_khi_chua_xac_nhan_dung_tai_khoan(codex_gia, chu):
    trang, chay, _ = codex_gia
    trang.chu = chu
    kq = chay()
    assert kq["state"] == "failed" and "tài khoản" in kq["error"]
    assert not trang.bam


def test_codex_trang_chi_co_huy_khong_phai_man_cap_quyen(codex_gia):
    trang, chay, _ = codex_gia
    trang.url = "https://auth.openai.com/workspace"
    trang.chu = "Chọn không gian làm việc\nHủy\nTiếp tục"
    assert chay() == {"state": "success", "redirect_url": _CODEX_CB}
    assert trang.bam == 1


def test_codex_khong_yeu_cau_email_van_cap_quyen(codex_gia):
    from src import codex_google_onboard as c

    trang, _, _ = codex_gia
    trang.chu = "Codex\nHủy\nTiếp tục"
    req = c.CodexGoogleOnboardReq(profile="ho-so-gia", auth_url=_CODEX_AUTH)
    assert _chay(c.run_codex_google_onboard(req)) == {"state": "success", "redirect_url": _CODEX_CB}
    assert trang.bam == 1


def test_codex_cho_email_hien_tre_mot_vong(codex_gia, monkeypatch):
    trang, chay, _ = codex_gia
    email = trang.chu
    trang.chu = "Codex\nHủy\nTiếp tục"
    so_vong = 0

    async def noi_dung():
        nonlocal so_vong
        so_vong += 1
        if so_vong == 2:
            trang.chu = email
        return trang.chu

    monkeypatch.setattr(trang, "content", noi_dung)
    assert chay() == {"state": "success", "redirect_url": _CODEX_CB}
    assert so_vong == 2 and trang.bam == 1


def test_codex_dung_tai_khoan_thi_cap_quyen_va_khong_ghi_noi_dung_rieng(codex_gia, caplog):
    trang, chay, _ = codex_gia
    trang.url += "?state=tham-so-rieng#phan-rieng"
    trang.chu = "Nội dung riêng\nDICH@example.invalid"
    with caplog.at_level("INFO", logger="src.codex_google_onboard"):
        assert chay() == {"state": "success", "redirect_url": _CODEX_CB}
    assert trang.bam == 1
    assert "auth.openai.com/sign-in-with-chatgpt/codex/consent" in caplog.text
    for rieng in ("Nội dung riêng", "@example.invalid", "tham-so-rieng", "phan-rieng", "ma-gia"):
        assert rieng not in caplog.text


def test_codex_danh_dau_ho_so_trong_suot_luot(codex_gia, monkeypatch):
    trang, chay, p = codex_gia
    dau = []
    goto = trang.goto

    async def mo(*a, **kw):
        dau.extend(p.dang)
        await goto(*a, **kw)

    monkeypatch.setattr(trang, "goto", mo)
    trang.yeu_cau = [_CODEX_CB]
    assert chay()["state"] == "success"
    assert dau == [("bat", "ho-so-gia")]
    assert p.dang == [("bat", "ho-so-gia"), ("xong", "ho-so-gia")]
    assert trang.dong == 1


@pytest.mark.parametrize("ten_loi", ["HoSoDangBan", "TranNguCanh"])
def test_codex_ho_so_ban_giu_ly_do(codex_gia, monkeypatch, ten_loi):
    from src import browser_pool

    trang, chay, p = codex_gia

    # Dựng ngoại lệ thật theo đúng chữ ký từng lớp: HoSoDangBan nhận
    # (profile, cho_toi_da), TranNguCanh nhận số ngữ cảnh đang mở.
    loi = (browser_pool.HoSoDangBan("ho-so-gia", 5.0)
           if ten_loi == "HoSoDangBan" else browser_pool.TranNguCanh(3))

    async def ban(**kw):
        raise loi

    monkeypatch.setattr(p, "get", ban)
    kq = chay()
    assert kq["state"] == "failed" and str(loi) in kq["error"]
    assert "Thử lại sau" in kq["error"] and not trang.bam
    assert not trang.dong, "lấy hồ sơ thất bại thì không được đóng cửa sổ của lượt khác"
    assert p.dang == [], "lấy hồ sơ thất bại thì không để lại dấu đang đăng nhập"


def test_codex_tran_ngu_canh_khong_bao_ho_so_dang_ban(codex_gia, monkeypatch):
    from src import browser_pool

    _, chay, p = codex_gia

    async def day(**kw):
        raise browser_pool.TranNguCanh(3)

    monkeypatch.setattr(p, "get", day)
    kq = chay()
    assert kq["state"] == "failed"
    assert "giới hạn số ngữ cảnh đang mở" in kq["error"]
    assert "đang dùng trình duyệt của hồ sơ này" not in kq["error"]


# ── (4) cần mật khẩu ──────────────────────────────────────────────

def test_khong_chon_duoc_tai_khoan_thi_dang_nhap_mat_khau_dung_mot_lan(monkeypatch, moi):
    trang, nk = moi

    async def chon(page, email):
        return False

    async def dong_y(page, timeout=8.0):
        if "mat_khau" in nk:
            await trang.phat_callback()
            return True
        return False

    async def mat_khau(session, page, ctx, password, prefer):
        nk.append("mat_khau")
        assert password == "mk-that"
        return True

    monkeypatch.setattr(agy_login, "_pick_google_account", chon)
    monkeypatch.setattr(agy_login, "click_google_oauth_consent", dong_y)
    monkeypatch.setattr(agy_login, "do_google_login_steps", mat_khau)

    async def chay():
        s = await agy_login.start_agy_login("agy-t3", "a@example.com", "mk-that", AUTH)
        await _doi(s)
        return s

    s = _chay(chay())
    assert s.state == "success", (s.state, s.error)
    assert nk.count("mat_khau") == 1


@pytest.mark.parametrize("loai", ["email", "password"])
def test_o_dang_nhap_khong_bi_nham_voi_trang_dong_y(monkeypatch, moi, loai):
    trang, nk = moi

    def tim(chon):
        o = Mock()
        o.first.is_visible = AsyncMock(return_value=False)
        o.count = AsyncMock(return_value=int(
            f'input[type="{loai}"]:visible' in chon and "đăng nhập" not in nk
        ))
        return o

    async def dang_nhap(*a):
        nk.append("đăng nhập")
        return True

    async def dong_y(page, timeout):
        nk.append("đồng ý")
        await trang.phat_callback()
        return True

    trang.locator = tim
    monkeypatch.setattr(agy_login, "_pick_google_account", AsyncMock(return_value=False))
    monkeypatch.setattr(agy_login, "click_google_oauth_consent", dong_y)
    monkeypatch.setattr(agy_login, "do_google_login_steps", dang_nhap)

    async def chay():
        s = await agy_login.start_agy_login("agy-o-nhap", "gia", "gia", AUTH)
        await _doi(s)
        return s

    assert _chay(chay()).state == "success"
    assert nk == ["đăng nhập", "đồng ý"]


def test_dang_nhap_lau_van_con_han_cho_dong_y(monkeypatch, moi):
    trang, nk = moi
    dong_ho = Mock()
    dong_ho.monotonic.return_value = 10.0
    dong_ho.time.return_value = 20.0
    monkeypatch.setattr(agy_login, "time", dong_ho)

    async def dang_nhap(session, *a):
        dong_ho.monotonic.return_value = 200.0
        session.completed_at = dong_ho.time()
        nk.append("đăng nhập")
        return True

    async def dong_y(page, timeout):
        if not nk:
            return False
        assert not agy_login.get_session("agy-lau").completed_at
        await trang.phat_callback()
        return True

    monkeypatch.setattr(agy_login, "_pick_google_account", AsyncMock(return_value=False))
    monkeypatch.setattr(agy_login, "click_google_oauth_consent", dong_y)
    monkeypatch.setattr(agy_login, "do_google_login_steps", dang_nhap)

    async def chay():
        s = await agy_login.start_agy_login("agy-lau", "gia", "gia", AUTH)
        await _doi(s)
        return s

    s = _chay(chay())
    assert s.state == "success"
    assert s.callback_url == CB_DUNG


def test_dang_nhap_mat_khau_that_bai_thi_dung_o_trang_thai_do_buoc_do_dat(monkeypatch, moi):
    trang, nk = moi

    async def chon(page, email):
        return False

    async def dong_y(page, timeout=8.0):
        return False

    async def mat_khau(session, page, ctx, password, prefer):
        session.state = "need_human"
        session.message = "Google đòi xác minh"
        return False

    monkeypatch.setattr(agy_login, "_pick_google_account", chon)
    monkeypatch.setattr(agy_login, "click_google_oauth_consent", dong_y)
    monkeypatch.setattr(agy_login, "do_google_login_steps", mat_khau)

    async def chay():
        s = await agy_login.start_agy_login("agy-t4", "a@example.com", "mk", AUTH)
        await _doi(s)
        return s

    s = _chay(chay())
    assert s.state == "need_human", "không được ghi đè trạng thái do_google_login_steps đã đặt"


# ── (5) thử thách ─────────────────────────────────────────────────

def test_gap_thu_thach_thi_dung_cho_nguoi_va_khong_bam(monkeypatch, moi):
    trang, nk = moi

    async def thu_thach(page):
        return True

    async def chon(page, email):
        nk.append("chon")
        return True

    monkeypatch.setattr(agy_login, "_co_thu_thach", thu_thach)
    monkeypatch.setattr(agy_login, "_pick_google_account", chon)

    async def chay():
        s = await agy_login.start_agy_login("agy-t5", "a@example.com", "mk", AUTH)
        await _doi(s)
        return s

    s = _chay(chay())
    assert s.state == "need_captcha"
    assert nk == []


def test_codex_gap_thu_thach_giu_cua_so_cho_nguoi(codex_gia):
    trang, chay, p = codex_gia
    trang.thu_thach = True
    kq = chay()
    assert kq["state"] == "need_captcha" and kq["can_nguoi"]
    assert not trang.dong and not trang.bam
    assert trang.ham is not None, "bộ bắt callback phải còn để thu kết quả sau khi người xử lý"
    assert p.dang == [("bat", "ho-so-gia")], "dấu đang đăng nhập phải giữ trong lúc chờ người"
    # Người xử lý xong, callback của đúng lượt tới: tác vụ nền thu kết
    # quả rồi mới gỡ listener, nhả dấu và đóng cửa sổ đúng một lần.
    trang.ham(_Req(_CODEX_CB))
    _chay(trang.tac_vu_cho.pop())
    assert trang.dong == 1 and trang.ham is None
    assert p.dang == [("bat", "ho-so-gia"), ("xong", "ho-so-gia")]


def test_codex_callback_den_khi_dang_kiem_thu_thach(codex_gia, monkeypatch):
    from src.solvers import turnstile

    trang, chay, _ = codex_gia

    async def thu_thach(page):
        page.ham(_Req(_CODEX_CB))
        return True

    monkeypatch.setattr(turnstile, "is_challenge_showing", thu_thach)
    assert chay() == {"state": "success", "redirect_url": _CODEX_CB}
    assert not trang.tac_vu_cho and trang.dong == 1
    assert trang.ham is None


def test_codex_con_mfa_sau_lan_thu_dau_thi_cho_nguoi(codex_gia):
    trang, chay, p = codex_gia
    trang.url = "https://auth.openai.com/mfa-challenge/passkey"
    kq = chay()
    assert kq["state"] == "need_human" and kq["can_nguoi"]
    assert "MFA" in kq["error"] and trang.giay < 10
    assert not trang.dong
    assert trang.ham is not None, "bộ bắt callback phải còn để thu kết quả sau khi người xác minh"
    assert p.dang == [("bat", "ho-so-gia")], "dấu đang đăng nhập phải giữ trong lúc chờ người"
    # Hết hạn chờ mà không có callback: tác vụ nền vẫn dọn listener,
    # nhả dấu và đóng cửa sổ đúng một lần.
    _chay(trang.tac_vu_cho.pop())
    assert trang.dong == 1 and trang.ham is None
    assert p.dang == [("bat", "ho-so-gia"), ("xong", "ho-so-gia")]


@pytest.mark.parametrize("tu_choi", [False, True])
def test_codex_callback_den_khi_doc_man_mfa_sau_nam_giay(codex_gia, monkeypatch, tu_choi):
    trang, chay, _ = codex_gia
    trang.url = "https://auth.openai.com/mfa-challenge/passkey"
    callback = (_CODEX_CB.replace("code=ma-gia", "error=access_denied")
                if tu_choi else _CODEX_CB)
    bat_dau = []

    async def noi_dung():
        if not bat_dau:
            bat_dau.append(trang.giay)
        if trang.giay - bat_dau[0] >= 5:
            trang.ham(_Req(callback))
        return trang.chu

    monkeypatch.setattr(trang, "content", noi_dung)
    kq = chay()
    if tu_choi:
        assert kq == {"state": "failed", "error": "Yêu cầu cấp quyền OAuth bị từ chối"}
    else:
        assert kq == {"state": "success", "redirect_url": _CODEX_CB}
    assert not trang.tac_vu_cho and trang.dong == 1
    assert trang.ham is None


def test_codex_mfa_chuyen_trang_cham_van_cap_quyen(codex_gia, monkeypatch):
    from src import codex_google_onboard as c

    trang, chay, _ = codex_gia
    cap_quyen = trang.url
    trang.url = "https://auth.openai.com/mfa-challenge/passkey"
    tim = trang.locator
    bam_luc = []

    class Nut:
        first = property(lambda self: self)

        async def count(self):
            return 1

        async def is_visible(self, **kw):
            return True

        async def click(self, **kw):
            bam_luc.append(trang.giay)

    def locator(chon):
        return Nut() if "phương pháp khác" in chon else tim(chon)

    async def ngu(giay):
        trang.giay += giay
        if bam_luc and trang.giay - bam_luc[0] >= 4:
            trang.url = cap_quyen

    monkeypatch.setattr(trang, "locator", locator)
    monkeypatch.setattr(c.asyncio, "sleep", ngu)
    assert chay() == {"state": "success", "redirect_url": _CODEX_CB}
    assert len(bam_luc) == 1 and trang.bam == 1


def test_claude_het_gio_xac_minh_khong_con_bao_dang_cho(monkeypatch):
    from unittest.mock import AsyncMock
    from src import claude_web_login as c

    monkeypatch.setattr(c, "CHO_NGUOI_GIAY", 0)
    monkeypatch.setattr(c.pool, "ghi_nhan_xem", lambda: None)
    monkeypatch.setattr(c, "_scrape_session_key", AsyncMock(return_value=None))
    s = c.ClaudeWebLoginSession(profile="hs-gia", email="", state="need_captcha")
    _chay(c._cho_nguoi_xong(s, _Ctx(_Trang()), _Trang()))
    assert s.state == "failed"
    assert s.completed_at is not None
    assert "Hết giờ" in s.error and "đăng nhập lại" in s.message


class _O:
    def __init__(self, co, khi_dien=None):
        self.co = co
        self.khi_dien = khi_dien

    first = property(lambda self: self)

    async def count(self):
        return int(self.co)

    async def is_visible(self):
        return self.co

    async def fill(self, *a, **k):
        if self.khi_dien:
            self.khi_dien()


def _claude_email(monkeypatch, co_o_ma, khoa="", o_email_text=False):
    from unittest.mock import AsyncMock
    from src import claude_web_login as c

    trang = _Trang()
    nhan_them = []

    def khi_dien():
        nhan_them.append(c.submit_2fa_code("hs-gia", "222222"))

    def tim(sel):
        if 'name="code"' in sel:
            return _O(co_o_ma, khi_dien)
        if o_email_text:
            # Ô email dạng type="text" autocomplete="email" còn nguyên:
            # chỉ khớp đúng hai bộ chọn của chính nó, không khớp bộ chọn
            # ô mã đã loại trừ email.
            return _O(sel in ('input[autocomplete="email"]', 'input[type="text"]'))
        return _O('type="email"' in sel)

    trang.locator = tim
    ctx = _Ctx(trang)
    ctx.clear_cookies = AsyncMock()
    s = c.ClaudeWebLoginSession(profile="hs-gia", email="a@example.invalid")
    ngu = asyncio.sleep

    async def nhip(_):
        await ngu(0)
        c.submit_2fa_code("hs-gia", "111111")

    monkeypatch.setattr(c, "_sessions", {"hs-gia": s})
    monkeypatch.setattr(c.pool, "get", AsyncMock(return_value=ctx))
    monkeypatch.setattr(c, "bam_nut_gui", AsyncMock())
    monkeypatch.setattr(c, "_scrape_session_key", AsyncMock(return_value=khoa))
    monkeypatch.setattr(c.asyncio, "sleep", nhip)
    if khoa:
        monkeypatch.setattr(c, "_chu_phien", AsyncMock(return_value="khac@example.invalid"))
    _chay(c._run_email_inner(s))
    return s, ctx, nhan_them


def test_claude_email_khong_gui_duoc_ma_thi_bao_loi(monkeypatch):
    s, _, _ = _claude_email(monkeypatch, co_o_ma=False)
    assert s.state == "failed" and "chưa gửi được mã" in s.error


def test_claude_email_o_email_text_con_nguyen_khong_bao_da_gui_ma(monkeypatch):
    # Claude từ chối gửi mã, ô email type="text" autocomplete="email"
    # còn nguyên thì không được nhận nhầm chính ô đó là ô mã.
    s, _, _ = _claude_email(monkeypatch, co_o_ma=False, o_email_text=True)
    assert s.state == "failed" and "chưa gửi được mã" in s.error


def test_claude_email_da_lay_ma_thi_khong_nhan_them(monkeypatch):
    _, _, nhan_them = _claude_email(monkeypatch, co_o_ma=True)
    assert nhan_them == [False]


def test_claude_phien_cua_nguoi_khac_khong_duoc_dung_lai(monkeypatch):
    s, ctx, _ = _claude_email(monkeypatch, co_o_ma=False, khoa="khoa-gia")
    ctx.clear_cookies.assert_awaited_once()
    assert s.state == "failed" and not s.session_key


@pytest.mark.parametrize("qua_email", [False, True])
@pytest.mark.parametrize("ket_qua", [{"email": ""}, None])
def test_claude_chua_xac_minh_chu_thi_giu_cookie_khong_tra_khoa(monkeypatch, qua_email, ket_qua):
    from unittest.mock import AsyncMock
    from src import claude_web_login as c
    from src.solvers import turnstile

    trang = _Trang()
    trang.evaluate = AsyncMock(return_value=ket_qua)
    trang.locator = lambda sel: _O(False)
    nhom = _Pool(trang)
    nhom.ctx.clear_cookies = AsyncMock()
    monkeypatch.setattr(c, "pool", nhom)
    monkeypatch.setattr(c, "_sessions", {})
    monkeypatch.setattr(c, "_tasks", {})
    monkeypatch.setattr(c, "_scrape_session_key", AsyncMock(return_value="khoa-gia"))
    monkeypatch.setattr(turnstile, "is_challenge_showing", AsyncMock(return_value=False))
    monkeypatch.setattr(c.asyncio, "sleep", AsyncMock())

    async def chay():
        if qua_email:
            s = await c.start_claude_web_email_login("hs-gia", "a@example.invalid")
        else:
            s = await c.start_claude_web_login("hs-gia", "a@example.invalid", "mk-gia")
        await asyncio.wait_for(c._tasks[s.profile], 1)
        return s.to_dict()

    d = _chay(chay())
    nhom.ctx.clear_cookies.assert_not_awaited()
    assert d["state"] == "failed" and d["completed_at"] is not None
    assert "Chưa xác minh được" in d["error"]
    assert not d["has_session_key"] and not d["session_key"] and not d["session_key_preview"]


def test_claude_cho_xac_minh_khong_nhan_ngay_khoa_cu(monkeypatch):
    from unittest.mock import AsyncMock
    from src import claude_web_login as c
    from src.solvers import turnstile

    trang = _Trang()
    trang.evaluate = AsyncMock(return_value={"email": ""})
    nhom = _Pool(trang)
    nhom.ctx.clear_cookies = AsyncMock()
    monkeypatch.setattr(nhom, "ghi_nhan_xem", lambda: None, raising=False)
    monkeypatch.setattr(c, "pool", nhom)
    monkeypatch.setattr(c, "_sessions", {})
    monkeypatch.setattr(c, "_tasks", {})
    monkeypatch.setattr(c, "_scrape_session_key", AsyncMock(return_value="khoa-gia"))
    monkeypatch.setattr(c, "CHO_NGUOI_GIAY", c.NHIP_CHO_NGUOI_GIAY)
    monkeypatch.setattr(turnstile, "is_challenge_showing", AsyncMock(return_value=True))
    monkeypatch.setattr(c.asyncio, "sleep", AsyncMock())

    async def chay():
        s = await c.start_claude_web_login("hs-gia", "a@example.invalid", "mk-gia")
        await asyncio.wait_for(c._tasks[s.profile], 1)
        return s

    s = _chay(chay())
    nhom.ctx.clear_cookies.assert_not_awaited()
    assert s.state == "failed" and "Hết giờ" in s.error
    assert not s.session_key


def test_claude_xac_minh_khoa_moi_chua_ro_chu_khong_bao_thanh_cong(monkeypatch):
    # Người tự đăng nhập ra khóa mới nhưng /api/account không trả
    # email: chưa xác minh được chủ thì không thành công, không giữ khóa.
    from unittest.mock import AsyncMock
    from src import claude_web_login as c

    monkeypatch.setattr(c, "CHO_NGUOI_GIAY", c.NHIP_CHO_NGUOI_GIAY)
    monkeypatch.setattr(c.pool, "ghi_nhan_xem", lambda: None)
    monkeypatch.setattr(c, "_scrape_session_key", AsyncMock(return_value="khoa-moi-gia"))
    monkeypatch.setattr(c, "_chu_phien", AsyncMock(return_value=""))
    monkeypatch.setattr(c.asyncio, "sleep", AsyncMock())
    s = c.ClaudeWebLoginSession(profile="hs-gia", email="b@example.invalid", state="need_captcha")
    _chay(c._cho_nguoi_xong(s, _Ctx(_Trang()), _Trang(), khoa_cu="khoa-cu-gia"))
    assert s.state == "failed" and not s.session_key


def test_claude_xac_minh_khong_khai_email_khoa_moi_thi_thanh_cong(monkeypatch):
    # Không khai email (tự gõ trong noVNC): không có chủ để đối chiếu
    # nên khóa mới giữ cách cũ, dù /api/account không trả email.
    from unittest.mock import AsyncMock
    from src import claude_web_login as c

    monkeypatch.setattr(c, "CHO_NGUOI_GIAY", c.NHIP_CHO_NGUOI_GIAY)
    monkeypatch.setattr(c.pool, "ghi_nhan_xem", lambda: None)
    monkeypatch.setattr(c, "_scrape_session_key", AsyncMock(return_value="khoa-moi-gia"))
    monkeypatch.setattr(c, "_chu_phien", AsyncMock(return_value=""))
    monkeypatch.setattr(c.asyncio, "sleep", AsyncMock())
    s = c.ClaudeWebLoginSession(profile="hs-gia", email="", state="need_captcha")
    _chay(c._cho_nguoi_xong(s, _Ctx(_Trang()), _Trang(), khoa_cu="khoa-cu-gia"))
    assert s.state == "success" and s.session_key == "khoa-moi-gia"


def test_claude_xac_minh_xong_sai_chu_thi_khong_bao_thanh_cong():
    from unittest.mock import AsyncMock
    from src import claude_web_login as c

    trang = _Trang()
    trang.evaluate = AsyncMock(return_value={"email": "khac@example.invalid"})
    s = c.ClaudeWebLoginSession(profile="hs-gia", email="a@example.invalid")
    s.session_key = "khoa-gia"
    _chay(c._hoan_tat(s, trang, "Xong"))
    assert s.state == "failed" and not s.session_key


@pytest.mark.parametrize("trang_thai", ["starting", "running", "need_code", "need_tap", "need_captcha"])
def test_onboard_khong_ghi_de_phien_song(monkeypatch, trang_thai):
    from unittest.mock import AsyncMock
    from src import chatgpt_login as c

    cu = c.ChatGPTOnboardSession(profile="hs-gia", state=trang_thai)
    monkeypatch.setattr(c, "_sessions", {"hs-gia": cu})
    dong = AsyncMock()
    monkeypatch.setattr(c.pool, "close_profile", dong)

    moi = _chay(c.start_chatgpt_onboard(profile="hs-gia", password="gia"))
    assert moi.state == "failed"
    assert moi.completed_at is not None
    assert c.get_session("hs-gia") is cu
    assert cu.state == trang_thai
    dong.assert_not_awaited()


@pytest.mark.parametrize("trang_thai", ["need_captcha", "need_code", "need_tap"])
def test_onboard_thu_lai_khi_luot_cho_nguoi_da_ket_thuc(monkeypatch, trang_thai):
    from unittest.mock import AsyncMock
    from src import chatgpt_login as c

    cu = c.ChatGPTOnboardSession(profile="hs-gia", state=trang_thai, completed_at=123)
    monkeypatch.setattr(c, "_sessions", {"hs-gia": cu})
    monkeypatch.setattr(c.pool, "close_profile", AsyncMock())
    chay_nen = AsyncMock()
    monkeypatch.setattr(c, "_chay_onboard_co_han", chay_nen)

    async def chay():
        moi = await c.start_chatgpt_onboard(profile="hs-gia", password="gia")
        assert moi.state == "starting"
        assert c.get_session("hs-gia") is moi
        await asyncio.sleep(0)
        chay_nen.assert_awaited_once_with(moi, "gia")

    _chay(chay())


def test_onboard_giu_cho_truoc_lan_cho_dau_tien(monkeypatch):
    from src import chatgpt_login as c

    da_vao = asyncio.Event()
    cho_xong = asyncio.Event()
    so_lan = 0

    async def do_phien(profile):
        nonlocal so_lan
        so_lan += 1
        if so_lan == 1:
            da_vao.set()
            await cho_xong.wait()
        return False

    monkeypatch.setattr(c, "_sessions", {})
    monkeypatch.setattr(c, "_has_google_session", do_phien)

    async def chay():
        dau = asyncio.create_task(c.start_chatgpt_onboard(profile="hs-gia"))
        try:
            await asyncio.wait_for(da_vao.wait(), 1)
            cu = c.get_session("hs-gia")
            moi = await c.start_chatgpt_onboard(profile="hs-gia")
            assert moi.state == "failed"
            assert c.get_session("hs-gia") is cu
            assert so_lan == 1
        finally:
            cho_xong.set()
            await dau

    _chay(chay())


@pytest.mark.parametrize("do_phien", [True, False])
def test_onboard_huy_khoi_tao_khong_giu_cho(monkeypatch, do_phien):
    from unittest.mock import AsyncMock
    from src import chatgpt_login as c

    da_vao = asyncio.Event()

    async def cho(*args, **kwargs):
        da_vao.set()
        await asyncio.Event().wait()

    monkeypatch.setattr(c, "_sessions", {})
    monkeypatch.setattr(c, "_has_google_session", cho)
    monkeypatch.setattr(c.pool, "close_profile", cho)
    monkeypatch.setattr(c, "_chay_onboard_co_han", AsyncMock())

    async def chay():
        dau = asyncio.create_task(c.start_chatgpt_onboard(
            profile="hs-gia", password="gia", reuse_session=do_phien,
        ))
        await asyncio.wait_for(da_vao.wait(), 1)
        cu = c.get_session("hs-gia")
        dau.cancel()
        with pytest.raises(asyncio.CancelledError):
            await dau
        assert cu.state == "failed" and cu.completed_at is not None
        monkeypatch.setattr(c.pool, "close_profile", AsyncMock())
        moi = await c.start_chatgpt_onboard(profile="hs-gia", password="gia")
        assert moi.state == "starting"
        assert c.get_session("hs-gia") is moi

    _chay(chay())


def test_onboard_loi_khi_cho_nguoi_phai_ket_thuc(monkeypatch):
    from unittest.mock import AsyncMock
    from src import chatgpt_login as c

    async def viec(session, password):
        session.state = "need_code"
        raise RuntimeError("Nội dung riêng giả")

    ngu = asyncio.sleep

    async def nhip(_):
        await ngu(0)

    nhom = _Pool(_Trang())
    nhom.close_profile = AsyncMock()
    monkeypatch.setattr(c, "pool", nhom)
    monkeypatch.setattr(c, "_run_onboard_v2", viec)
    monkeypatch.setattr(c.asyncio, "sleep", nhip)
    s = c.ChatGPTOnboardSession(profile="hs-gia")
    _chay(c._chay_onboard_co_han(s, ""))
    assert s.state == "failed" and s.completed_at is not None
    assert "Nội dung riêng giả" not in s.error
    nhom.close_profile.assert_awaited_once()


def test_onboard_khong_don_phien_khac_du_bang_gia_tri(monkeypatch):
    from copy import copy
    from unittest.mock import AsyncMock, Mock
    from src import chatgpt_login as c

    ngu = asyncio.sleep

    async def nhip(_):
        await ngu(0)

    async def viec(session, password):
        session.state = "success"
        session._da_dau = True
        c._sessions[session.profile] = copy(session)

    nhom = _Pool(_Trang())
    nhom.xong_dang_nhap = Mock()
    nhom.close_profile = AsyncMock()
    monkeypatch.setattr(c, "pool", nhom)
    monkeypatch.setattr(c, "_sessions", {})
    monkeypatch.setattr(c, "_run_onboard_v2", viec)
    monkeypatch.setattr(c.asyncio, "sleep", nhip)
    s = c.ChatGPTOnboardSession(profile="hs-gia")
    _chay(c._chay_onboard_co_han(s, ""))
    assert c._sessions[s.profile] is not s
    nhom.xong_dang_nhap.assert_not_called()
    nhom.close_profile.assert_not_awaited()


def test_onboard_huy_luc_dong_van_nha_giu_cho(monkeypatch):
    from unittest.mock import AsyncMock
    from src import chatgpt_login as c

    ngu = asyncio.sleep
    da_vao = asyncio.Event()
    cho_dong = asyncio.Event()

    async def nhip(_):
        await ngu(0)

    async def viec(session, password):
        session.state = "success"
        session.completed_at = 123

    async def dong(*args, **kwargs):
        da_vao.set()
        await cho_dong.wait()

    nhom = _Pool(_Trang())
    nhom.close_profile = dong
    monkeypatch.setattr(c, "pool", nhom)
    monkeypatch.setattr(c, "_sessions", {})
    monkeypatch.setattr(c, "_run_onboard_v2", viec)
    monkeypatch.setattr(c.asyncio, "sleep", nhip)

    async def chay():
        s = c.ChatGPTOnboardSession(profile="hs-gia", state="starting")
        s._giu_cho = True
        c._sessions[s.profile] = s
        canh = asyncio.create_task(c._chay_onboard_co_han(s, ""))
        try:
            await asyncio.wait_for(da_vao.wait(), 1)
            canh.cancel()
            with pytest.raises(asyncio.CancelledError):
                await asyncio.wait_for(canh, 1)
            nhom.close_profile = AsyncMock()
            monkeypatch.setattr(c, "_chay_onboard_co_han", AsyncMock())
            moi = await c.start_chatgpt_onboard(profile=s.profile, password="gia")
            assert moi.state == "starting"
            assert c.get_session(s.profile) is moi
        finally:
            cho_dong.set()

    _chay(chay())


@pytest.mark.parametrize("trang_thai,can_dong", [
    ("need_human", True),
    ("need_captcha", False),
    ("failed", True),
])
def test_onboard_xong_trong_nhip_ngu_giu_nguyen_ly_do(monkeypatch, trang_thai, can_dong):
    from types import SimpleNamespace
    from unittest.mock import AsyncMock
    from src import chatgpt_login as c

    s = SimpleNamespace(profile="hs-gia", state="running", error=None, completed_at=None)
    ngu = asyncio.sleep

    async def viec(session, password):
        session.state = trang_thai
        session.error = "Lý do giả"
        session.completed_at = 123

    async def nhip(_):
        await ngu(0)

    nhom = _Pool(_Trang())
    nhom.close_profile = AsyncMock()
    monkeypatch.setattr(c, "pool", nhom)
    monkeypatch.setattr(c, "_run_onboard_v2", viec)
    monkeypatch.setattr(c.asyncio, "sleep", nhip)

    _chay(c._chay_onboard_co_han(s, ""))
    assert (s.state, s.error, s.completed_at) == (trang_thai, "Lý do giả", 123)
    assert nhom.close_profile.await_count == int(can_dong)


def test_onboard_huy_bo_canh_phai_dung_tac_vu_truoc_khi_dong(monkeypatch):
    from src import chatgpt_login as c

    da_vao = asyncio.Event()
    thu_tu = []

    async def viec(session, password):
        try:
            da_vao.set()
            await asyncio.Event().wait()
        finally:
            thu_tu.append("dừng")

    async def dong(profile, **kw):
        thu_tu.append("đóng")

    nhom = _Pool(_Trang())
    nhom.close_profile = dong
    monkeypatch.setattr(c, "pool", nhom)
    monkeypatch.setattr(c, "_run_onboard_v2", viec)

    async def chay():
        s = c.ChatGPTOnboardSession(profile="hs-gia", state="running")
        canh = asyncio.create_task(c._chay_onboard_co_han(s, ""))
        await asyncio.wait_for(da_vao.wait(), 1)
        canh.cancel()
        with pytest.raises(asyncio.CancelledError):
            await canh
        assert thu_tu == ["dừng", "đóng"]

    _chay(chay())


def test_onboard_giu_cho_den_khi_don_xong(monkeypatch):
    from src import chatgpt_login as c

    async def viec(session, password):
        session.state = "success"
        session.completed_at = 123

    da_vao_dong = asyncio.Event()
    cho_dong = asyncio.Event()
    so_lan_dong = 0

    async def dong(profile, **kw):
        nonlocal so_lan_dong
        so_lan_dong += 1
        if so_lan_dong == 2:  # lần đầu là đóng hồ sơ cũ lúc khởi động
            da_vao_dong.set()
            await cho_dong.wait()

    nhom = _Pool(_Trang())
    nhom.close_profile = dong
    monkeypatch.setattr(c, "pool", nhom)
    monkeypatch.setattr(c, "_sessions", {})
    monkeypatch.setattr(c, "_run_onboard_v2", viec)
    ngu = asyncio.sleep

    async def nhip(giay):
        await ngu(min(giay, 0.05))  # không chờ nhịp canh 5 giây thật

    monkeypatch.setattr(c.asyncio, "sleep", nhip)

    async def chay():
        cu = await c.start_chatgpt_onboard(profile="hs-gia", password="gia")
        try:
            await asyncio.wait_for(da_vao_dong.wait(), 1)
            moi = await c.start_chatgpt_onboard(profile="hs-gia", password="gia")
            assert moi.state == "failed"
            assert c.get_session("hs-gia") is cu
        finally:
            cho_dong.set()  # hỏng giữa chừng cũng không treo bộ thử
        await asyncio.sleep(0.05)
        tiep = await c.start_chatgpt_onboard(profile="hs-gia", password="gia")
        assert tiep.state == "starting"
        await asyncio.sleep(0.05)

    _chay(chay())


def test_onboard_khong_go_dau_cua_luot_moi_hon(monkeypatch, nhom_trinh_duyet):
    from src import chatgpt_login as c

    nhom = nhom_trinh_duyet
    ngu = asyncio.sleep

    async def nhip(_):
        await ngu(0)

    async def viec(session, password):
        nhom.dau_dang_nhap(session.profile)
        session._da_dau = True
        nhom.dau_dang_nhap(session.profile)  # lượt khác đánh dấu sau
        session.state = "success"

    monkeypatch.setattr(c, "pool", nhom)
    monkeypatch.setattr(c, "_sessions", {})
    monkeypatch.setattr(c, "_run_onboard_v2", viec)
    monkeypatch.setattr(c.asyncio, "sleep", nhip)
    _chay(c._chay_onboard_co_han(c.ChatGPTOnboardSession(profile="hs-gia"), ""))
    assert nhom.dang_dang_nhap("hs-gia")


def test_onboard_xong_nha_ngay_ho_so_cho_luot_page_tiep(monkeypatch, nhom_trinh_duyet):
    from unittest.mock import AsyncMock
    from src import browser_pool as b
    from src import chatgpt_login as c

    nhom = nhom_trinh_duyet
    trang = _Trang()
    ctx = _Ctx(trang)
    ctx.close = AsyncMock()
    da_xong = asyncio.Event()
    da_don = asyncio.Event()
    dong = nhom.close_profile

    async def viec(session, password):
        async with nhom.page(session.profile, headless=False):
            nhom.dau_dang_nhap(session.profile)
            session._da_dau = True
            session.state = "success"
        asyncio.current_task().add_done_callback(lambda _: da_xong.set())

    async def dong_xong(profile, **kw):
        ket_qua = await dong(profile, **kw)
        if kw.get("bo_qua_khi_dang_nhap"):
            da_don.set()
        return ket_qua

    monkeypatch.setattr(c, "pool", nhom)
    monkeypatch.setattr(c, "_sessions", {})
    monkeypatch.setattr(c, "_run_onboard_v2", viec)
    monkeypatch.setattr(nhom, "close_profile", dong_xong)
    monkeypatch.setattr(nhom, "_open_context", AsyncMock(return_value=(ctx, trang)))
    monkeypatch.setattr(b, "_attach_model_tracker", lambda *a: None)

    async def chay():
        s = await c.start_chatgpt_onboard(profile="hs-gia", password="gia")
        await asyncio.wait_for(da_xong.wait(), 1)
        await asyncio.wait_for(da_don.wait(), 1)
        assert s.state == "success"
        assert not nhom.dang_dang_nhap(s.profile)
        async with nhom.page(s.profile) as tiep:
            assert tiep is trang

    _chay(chay())


def test_dang_nhap_lai_qua_google_khong_dong_luot_dang_chay(monkeypatch):
    from unittest.mock import AsyncMock
    from src import chatgpt_login as c
    from src import main

    cu = c.ChatGPTOnboardSession(profile="hs-gia", state="running")
    monkeypatch.setattr(c, "_sessions", {"hs-gia": cu})
    monkeypatch.setattr(main, "resolve_account", lambda p: {"email": "a@example.invalid", "password": "gia"})
    dong = AsyncMock()
    monkeypatch.setattr(main.pool, "close_profile", dong)

    with pytest.raises(main.HTTPException) as loi:
        _chay(main.api_chatgpt_relogin_via_google("hs-gia"))
    assert loi.value.status_code == 409
    dong.assert_not_awaited()


def test_dong_bo_token_hong_phai_bao_ve(monkeypatch):
    from unittest.mock import Mock
    from src import main

    monkeypatch.setattr(main, "lay_cac_nhom_tinh_nang_bat", lambda: {"day_token_ngoai"})
    monkeypatch.setenv("CHATGPT2API_URL", "http://example.invalid")
    monkeypatch.setattr(main, "_chatgpt2api_auth_key", lambda: "")
    monkeypatch.setattr(main.httpx, "AsyncClient", Mock(side_effect=RuntimeError("Lỗi giả")))
    assert _chay(main._update_chatgpt2api_token("token-gia")) is False


@pytest.mark.parametrize("dong_bo", [True, False])
def test_onboard_chi_bao_thanh_cong_sau_dong_bo(monkeypatch, nhom_trinh_duyet, dong_bo):
    from unittest.mock import AsyncMock
    from src import browser_pool as b
    from src import chatgpt_login as c
    from src import main, openai_native_login
    from src.solvers import turnstile

    nhom = nhom_trinh_duyet
    trang = _Trang()
    ctx = _Ctx(trang)
    trang.context = ctx
    trang.url = c._CHATGPT_URL
    trang.goto = AsyncMock()
    trang.evaluate = AsyncMock(return_value=True)
    ctx.close = AsyncMock()
    da_vao = asyncio.Event()
    cho_xong = asyncio.Event()
    ngu = asyncio.sleep

    async def nhip(giay):
        await ngu(giay if giay == 5.0 else 0)

    async def cap_nhat(token):
        da_vao.set()
        await cho_xong.wait()
        return dong_bo

    monkeypatch.setattr(c, "pool", nhom)
    monkeypatch.setattr(c, "_sessions", {})
    monkeypatch.setattr(nhom, "_open_context", AsyncMock(return_value=(ctx, trang)))
    monkeypatch.setattr(b, "_attach_model_tracker", lambda *a: None)
    monkeypatch.setattr(c.asyncio, "sleep", nhip)
    monkeypatch.setattr(turnstile, "is_challenge_showing", AsyncMock(return_value=False))
    monkeypatch.setattr(openai_native_login, "_chon_khong_gian", AsyncMock())
    monkeypatch.setattr(openai_native_login, "_loi_openai", AsyncMock(return_value=None))
    monkeypatch.setattr(c, "_scrape_chatgpt_token", AsyncMock(
        return_value=("gia.eyJhIjoxfQ.gia", "a@example.invalid", "gia"),
    ))
    monkeypatch.setattr(main, "_update_chatgpt2api_token", cap_nhat)

    async def chay():
        s = c.ChatGPTOnboardSession(profile="hs-gia", email="a@example.invalid", reuse_session=True)
        c._sessions[s.profile] = s
        canh = asyncio.create_task(c._chay_onboard_co_han(s, ""))
        try:
            await asyncio.wait_for(da_vao.wait(), 1)
            assert s.to_dict()["state"] == "running"
            assert s.completed_at is None
        finally:
            cho_xong.set()
            await asyncio.wait_for(canh, 1)
        assert s.state == "success" and s.completed_at is not None
        assert ("chưa đồng bộ" in s.message) == (not dong_bo)

    _chay(chay())


def test_onboard_mo_trang_hong_khong_go_dau_luot_khac(monkeypatch):
    from contextlib import asynccontextmanager
    from src import chatgpt_login as c

    class Nhom:
        def __init__(self):
            self.dang = {"hs-gia"}

        @asynccontextmanager
        async def page(self, profile, headless):
            raise RuntimeError("Lỗi giả")
            yield

        def xong_dang_nhap(self, p):
            self.dang.discard(p)

        async def close_profile(self, p, **kw):
            pass

    nhom = Nhom()
    monkeypatch.setattr(c, "pool", nhom)
    s = c.ChatGPTOnboardSession(profile="hs-gia", state="running")
    monkeypatch.setattr(c, "_sessions", {"hs-gia": s})
    _chay(c._chay_onboard_co_han(s, ""))
    assert s.state == "failed"
    assert nhom.dang == {"hs-gia"}


def test_onboard_cho_nguoi_khong_cap_lai_ngan_sach(monkeypatch):
    from types import SimpleNamespace
    from src import chatgpt_login as c

    s = c.ChatGPTOnboardSession(profile="hs-gia", state="running")
    dong_ho = SimpleNamespace(giay=0)
    ngu = asyncio.sleep

    async def viec(session, password):
        await asyncio.Event().wait()

    async def nhip(_):
        await ngu(0)
        dong_ho.giay += 5
        s.state = "need_code" if 400 <= dong_ho.giay < 500 else "running"
        assert dong_ho.giay <= 590, "Đã cấp lại ngân sách sau khi chờ người"

    monkeypatch.setattr(c, "pool", _Pool(_Trang()))
    monkeypatch.setattr(c, "_run_onboard_v2", viec)
    monkeypatch.setattr(c, "time", SimpleNamespace(
        monotonic=lambda: dong_ho.giay, time=lambda: dong_ho.giay,
    ))
    monkeypatch.setattr(c.asyncio, "sleep", nhip)
    _chay(c._chay_onboard_co_han(s, ""))
    assert s.state == "failed"
    assert 580 <= dong_ho.giay <= 585


def test_start_onboard_chay_400_giay_cho_nguoi_con_80_giay(monkeypatch):
    from types import SimpleNamespace
    from src import chatgpt_login as c

    dong_ho = SimpleNamespace(giay=0)
    ngu = asyncio.sleep
    da_dong = asyncio.Event()
    da_dung = []

    async def viec(session, password):
        session.state = "running"
        try:
            await asyncio.Event().wait()
        finally:
            da_dung.append(dong_ho.giay)

    async def nhip(giay):
        await ngu(0)
        dong_ho.giay += giay
        s = c.get_session("hs-gia")
        if dong_ho.giay == 400:
            s.state = "need_code"
        elif dong_ho.giay == 500:
            s.state = "running"
        assert dong_ho.giay <= 585, "Đã cấp lại ngân sách sau khi chờ người"

    async def dong(profile, **kw):
        if kw.get("bo_qua_khi_dang_nhap"):
            da_dong.set()

    nhom = _Pool(_Trang())
    nhom.close_profile = dong
    monkeypatch.setattr(c, "pool", nhom)
    monkeypatch.setattr(c, "_sessions", {})
    monkeypatch.setattr(c, "_run_onboard_v2", viec)
    monkeypatch.setattr(c, "time", SimpleNamespace(
        monotonic=lambda: dong_ho.giay, time=lambda: dong_ho.giay,
    ))
    monkeypatch.setattr(c.asyncio, "sleep", nhip)

    async def chay():
        s = await c.start_chatgpt_onboard(profile="hs-gia", password="gia")
        await asyncio.wait_for(da_dong.wait(), 1)
        assert s.state == "failed"
        assert s.completed_at == 580
        assert da_dung == [580]

    _chay(chay())


def test_onboard_tinh_ca_lan_cho_nam_giua_hai_nhip(monkeypatch):
    from types import SimpleNamespace
    from src import chatgpt_login as c

    dong_ho = SimpleNamespace(giay=0)
    ngu = asyncio.sleep
    s = c.ChatGPTOnboardSession(profile="hs-gia", state="running")

    async def viec(session, password):
        await asyncio.Event().wait()

    async def nhip(_):
        await ngu(0)
        if dong_ho.giay < 30:
            dong_ho.giay += 1
            s.state = "need_code"
            dong_ho.giay += 3
            s.state = "running"
            dong_ho.giay += 1
        else:
            dong_ho.giay += 5
        assert dong_ho.giay <= 505

    monkeypatch.setattr(c, "pool", _Pool(_Trang()))
    monkeypatch.setattr(c, "_run_onboard_v2", viec)
    monkeypatch.setattr(c, "time", SimpleNamespace(
        monotonic=lambda: dong_ho.giay, time=lambda: dong_ho.giay,
    ))
    monkeypatch.setattr(c.asyncio, "sleep", nhip)
    _chay(c._chay_onboard_co_han(s, ""))
    assert s.state == "failed"
    # Sáu lần chờ ba giây: máy hết ngân sách ở giây 498.
    assert dong_ho.giay == 500


def test_thu_thach_lien_tuc_cho_het_han_chung(monkeypatch, moi):
    dong_ho = Mock()
    dong_ho.monotonic.return_value = 100.0
    dong_ho.time.return_value = 200.0
    monkeypatch.setattr(agy_login, "time", dong_ho)
    monkeypatch.setattr(agy_login, "HAN_CHO_S", 180.0)
    monkeypatch.setattr(agy_login, "_co_thu_thach", AsyncMock(return_value=True))

    async def nghi(giay):
        dong_ho.monotonic.return_value += giay

    async def chay():
        s = await agy_login.start_agy_login("agy-thu-thach", "gia", "gia", AUTH)
        await _doi(s)
        return s

    monkeypatch.setattr(agy_login.asyncio, "sleep", nghi)
    s = _chay(chay())
    assert s.state == "need_captcha"
    assert s.completed_at
    assert 280.0 <= dong_ho.monotonic() < 285.0
    assert not s.callback_url


def test_het_han_cho_captcha_bao_dang_nhap_lai(monkeypatch, moi):
    monkeypatch.setattr(agy_login, "HAN_CHO_S", 0.05)
    monkeypatch.setattr(agy_login, "_co_thu_thach", AsyncMock(return_value=True))

    async def chay():
        s = await agy_login.start_agy_login("agy-het-han", "gia", "gia", AUTH)
        await agy_login._tasks[s.profile]
        return s

    s = _chay(chay())
    assert s.state == "need_captcha"
    assert s.completed_at
    assert s.error == "hết hạn chờ, hãy đăng nhập lại"
    assert s.message == s.error
    assert not s.callback_url


def test_callback_sau_xac_minh_tay_cap_nhat_phien(monkeypatch, moi):
    trang, nk = moi

    async def thu_thach(page):
        nk.append("xác minh")
        return True

    monkeypatch.setattr(agy_login, "_co_thu_thach", thu_thach)

    async def chay():
        s = await agy_login.start_agy_login("agy-tay", "gia", "gia", AUTH)
        await asyncio.sleep(0)
        assert s.state == "need_captcha"
        assert not s.completed_at
        assert not agy_login._tasks[s.profile].done()
        await trang.phat_callback()
        await _doi(s)
        return s

    s = _chay(chay())
    assert s.state == "success"
    assert s.callback_url == CB_DUNG
    assert s.completed_at
    assert trang.routes[0].da_huy


# ── (6) quá hạn / (1b) URL sai ────────────────────────────────────

def test_qua_han_ma_chua_co_callback_thi_failed(monkeypatch, moi):
    trang, nk = moi
    monkeypatch.setattr(agy_login, "HAN_CHO_S", 1.0)

    async def khong(*a, **k):
        return False

    monkeypatch.setattr(agy_login, "_pick_google_account", khong)
    monkeypatch.setattr(agy_login, "click_google_oauth_consent", khong)
    monkeypatch.setattr(agy_login, "do_google_login_steps", khong)

    async def chay():
        s = await agy_login.start_agy_login("agy-t6", "a@example.com", "mk", AUTH)
        await _doi(s)
        return s

    s = _chay(chay())
    assert s.state == "failed" and not s.callback_url


def test_muse_phan_hoi_da_toi_van_cho_phien_trong_han_buoc(monkeypatch):
    from unittest.mock import AsyncMock, MagicMock
    from src import muse_web_login as m

    trang = MagicMock()
    trang.goto = AsyncMock()
    trang.locator.return_value.first.wait_for = AsyncMock()
    luot = 0

    async def danh_gia(ma):
        nonlocal luot
        luot += 1
        if luot == 1:
            return False, None
        await asyncio.sleep(2.0)
        return True, {"vm_id": "vm-gia", "status": "ready"}

    async def gui_o(page, theo_doi, chon, gia_tri):
        phan_hoi = MagicMock(url=m._NHA + "api/auth/native/gui", ok=True)
        phan_hoi.json = AsyncMock(return_value={"redirect_to": "/"})
        await trang.on.call_args.args[1](phan_hoi)

    trang.evaluate = danh_gia
    trang.on.side_effect = lambda ten, ham: ham.__self__.san_sang.set()
    monkeypatch.setattr(m, "_gui_o", gui_o)
    session = m.MuseWebLoginSession(profile="muse-gia", email="tai-khoan-gia", state="running")
    assert _chay(m._dang_nhap(session, trang, ""))


def test_muse_phan_hoi_da_toi_phien_san_sang_sau_chuyen_huong(monkeypatch, trang_muse):
    from unittest.mock import MagicMock
    from src import muse_web_login as m

    trang, doc_cookie = trang_muse
    trang.evaluate = AsyncMock(side_effect=[
        (False, None),  # Hồ sơ chưa đăng nhập.
        (False, None),  # Đã có phản hồi nhưng trang chưa chuyển hướng xong.
        (True, {"vm_id": "vm-gia", "status": "ready"}),
    ])

    async def gui_o(page, theo_doi, chon, gia_tri):
        phan_hoi = MagicMock(url=m._NHA + "api/auth/native/gui", ok=True)
        phan_hoi.json = AsyncMock(return_value={"redirect_to": "/"})
        await trang.on.call_args.args[1](phan_hoi)

    monkeypatch.setattr(m, "_gui_o", gui_o)
    monkeypatch.setattr(m, "_CHO_BUOC_GIAY", 2.0)
    phien = m.MuseWebLoginSession(profile="muse-gia", email="tai-khoan-gia", state="running")
    _chay(asyncio.wait_for(m._chay(phien, ""), 3.0))
    assert phien.state == "success"
    assert phien.cookies == {"phien": "gia"}
    doc_cookie.assert_awaited_once_with(m._NHA)


def test_muse_phan_hoi_danh_thuc_lan_do_phien_dang_treo(monkeypatch):
    from unittest.mock import AsyncMock, MagicMock
    from src import muse_web_login as m

    async def chay():
        trang = MagicMock()
        theo_doi = m._TheoDoi(trang)
        dang_do = asyncio.Event()
        da_huy = asyncio.Event()
        luot = []

        async def danh_gia(ma):
            luot.append(ma)
            if len(luot) == 1:
                dang_do.set()
                try:
                    await asyncio.Event().wait()
                finally:
                    da_huy.set()
            return True, {"vm_id": "vm-gia", "status": "ready"}

        trang.evaluate = danh_gia
        monkeypatch.setattr(m, "_CHO_BUOC_GIAY", 2.0)
        cho = asyncio.create_task(m._cho_buoc(trang, theo_doi, "tai-khoan-gia"))
        await asyncio.wait_for(dang_do.wait(), 1.0)
        phan_hoi = MagicMock(url=m._NHA + "api/auth/native/gui", ok=True)
        phan_hoi.json = AsyncMock(return_value={"redirect_to": "/"})
        await trang.on.call_args.args[1](phan_hoi)
        assert await asyncio.wait_for(cho, 1.0)
        assert da_huy.is_set()
        assert len(luot) == 2

    _chay(chay())


@pytest.mark.parametrize("lan_sau_treo", [True, False])
def test_muse_giu_lan_do_dung_truoc_phan_hoi_va_nhan_cookie(monkeypatch, trang_muse, lan_sau_treo):
    from unittest.mock import AsyncMock, MagicMock
    from src import muse_web_login as m

    trang, doc_cookie = trang_muse

    async def chay():
        dang_do = asyncio.Event()
        da_do_lai = asyncio.Event()
        da_huy = asyncio.Event()
        luot = []

        async def danh_gia(ma):
            luot.append(ma)
            if len(luot) == 1:
                return False, None  # Hồ sơ chưa đăng nhập khi mới mở trang.
            if len(luot) == 2:
                dang_do.set()
                await da_do_lai.wait()
                return True, {"vm_id": "vm-gia", "status": "ready"}
            da_do_lai.set()
            if lan_sau_treo:
                try:
                    await asyncio.Event().wait()
                finally:
                    da_huy.set()
            return False, None

        trang.evaluate = danh_gia
        monkeypatch.setattr(m, "_gui_o", AsyncMock())
        monkeypatch.setattr(m, "_CHO_BUOC_GIAY", 2.0)
        phien = m.MuseWebLoginSession(profile="muse-gia", email="tai-khoan-gia", state="running")
        tac_vu = asyncio.create_task(m._chay(phien, ""))
        await asyncio.wait_for(dang_do.wait(), 1.0)
        phan_hoi = MagicMock(url=m._NHA + "api/auth/native/gui", ok=True)
        phan_hoi.json = AsyncMock(return_value={"redirect_to": "/"})
        await trang.on.call_args.args[1](phan_hoi)
        await asyncio.wait_for(tac_vu, 1.0)
        assert len(luot) == 3
        assert phien.state == "success"
        assert phien.cookies == {"phien": "gia"}
        doc_cookie.assert_awaited_once_with(m._NHA)
        assert da_huy.is_set() == lan_sau_treo

    _chay(chay())


def test_muse_phan_hoi_giua_lan_do_cho_chuyen_huong_roi_nhan_cookie(monkeypatch, trang_muse):
    from unittest.mock import AsyncMock, MagicMock
    from src import muse_web_login as m

    trang, doc_cookie = trang_muse

    async def chay():
        dang_do = asyncio.Event()
        da_do_lai = asyncio.Event()
        luot = []

        async def danh_gia(ma):
            luot.append(ma)
            if len(luot) == 1:
                return False, None
            if len(luot) == 2:
                dang_do.set()
                await da_do_lai.wait()
                return False, None
            if len(luot) == 3:
                da_do_lai.set()
                return False, None
            return True, {"vm_id": "vm-gia", "status": "ready"}

        trang.evaluate = danh_gia
        monkeypatch.setattr(m, "_gui_o", AsyncMock())
        monkeypatch.setattr(m, "_CHO_BUOC_GIAY", 2.0)
        phien = m.MuseWebLoginSession(profile="muse-gia", email="tai-khoan-gia", state="running")
        tac_vu = asyncio.create_task(m._chay(phien, ""))
        await asyncio.wait_for(dang_do.wait(), 1.0)
        phan_hoi = MagicMock(url=m._NHA + "api/auth/native/gui", ok=True)
        phan_hoi.json = AsyncMock(return_value={"redirect_to": "/"})
        await trang.on.call_args.args[1](phan_hoi)
        await asyncio.wait_for(tac_vu, 2.0)
        assert phien.state == "success"
        assert phien.cookies == {"phien": "gia"}
        doc_cookie.assert_awaited_once_with(m._NHA)

    _chay(chay())


def test_muse_giu_phien_dung_khi_phan_hoi_cung_toi():
    from unittest.mock import MagicMock
    from src import muse_web_login as m

    async def chay():
        trang = MagicMock()
        theo_doi = m._TheoDoi(trang)
        luot = []

        async def danh_gia(ma):
            luot.append(ma)
            theo_doi.moi.set()
            return len(luot) == 1, {"vm_id": "vm-gia", "status": "ready"}

        trang.evaluate = danh_gia
        assert await m._cho_buoc(trang, theo_doi, "tai-khoan-gia")
        assert len(luot) == 1

    _chay(chay())


@pytest.fixture
def trang_muse(monkeypatch):
    from unittest.mock import AsyncMock, MagicMock
    from src import muse_web_login as m

    trang = MagicMock()
    trang.goto = AsyncMock()
    trang.locator.return_value.first.wait_for = AsyncMock()
    trang.on.side_effect = lambda ten, ham: ham.__self__.san_sang.set()
    p = _Pool(trang)
    p.ctx.cookies = AsyncMock(return_value=[{"name": "phien", "value": "gia"}])
    monkeypatch.setattr(m, "pool", p)
    monkeypatch.setattr(m, "_da_vao", _da_vao_goc)
    return trang, p.ctx.cookies


@pytest.mark.parametrize("truong_hop", ["khac", "dung", "treo"])
def test_muse_phan_hoi_chi_nhan_cookie_dung_tai_khoan_trong_han(monkeypatch, trang_muse, truong_hop):
    from unittest.mock import AsyncMock, MagicMock
    from src import muse_web_login as m

    trang, doc_cookie = trang_muse
    luot = []
    da_huy = asyncio.Event()

    async def danh_gia(ma):
        luot.append(ma)
        if len(luot) == 1:
            return False, None
        if truong_hop == "treo":
            try:
                await asyncio.Event().wait()
            except asyncio.CancelledError:
                da_huy.set()
                raise
        if truong_hop != "dung":
            return False, None  # Chưa có phiên sống.
        return True, {"vm_id": "vm-gia", "status": "ready"}

    async def gui_o(page, theo_doi, chon, gia_tri):
        phan_hoi = MagicMock(url=m._NHA + "api/auth/native/gui", ok=True)
        phan_hoi.json = AsyncMock(return_value={"redirect_to": "/"})
        await trang.on.call_args.args[1](phan_hoi)

    trang.evaluate = danh_gia
    monkeypatch.setattr(m, "_gui_o", gui_o)
    monkeypatch.setattr(m, "_CHO_BUOC_GIAY", 0.2)
    phien = m.MuseWebLoginSession(profile="muse-gia", email="tai-khoan-gia", state="running")
    _chay(asyncio.wait_for(m._chay(phien, ""), 2.0))
    if truong_hop == "dung":
        assert phien.state == "success"
        assert phien.cookies == {"phien": "gia"}
        doc_cookie.assert_awaited_once_with(m._NHA)
    else:
        assert phien.state == "need_manual"
        assert not phien.cookies
        doc_cookie.assert_not_awaited()
    if truong_hop == "treo":
        assert da_huy.is_set()


@pytest.mark.parametrize("dau_cu,xoa", [
    ("a@example.com", True),   # A rồi B: xoá cookie muse.ai của A trước khi mở trang.
    ("b@example.com", False),  # Dấu trùng: không xoá, nhận phiên đang sống.
    (None, False),             # Chưa có dấu: nhận phiên đang sống và ghi dấu.
])
def test_muse_dau_tai_khoan_trong_ho_so(monkeypatch, trang_muse, tmp_path, dau_cu, xoa):
    import hashlib
    from unittest.mock import AsyncMock
    from src import muse_web_login as m

    trang, doc_cookie = trang_muse
    thu_muc = tmp_path / "muse-gia"
    thu_muc.mkdir()
    tep = thu_muc / ".muse-tai-khoan.sha256"
    if dau_cu:
        tep.write_text(hashlib.sha256(dau_cu.encode()).hexdigest())
    # Không thay _tep_dau: pool giả trả thư mục hồ sơ thật như BrowserPool._profile_dir,
    # để bài đỏ nếu dấu lại ghi theo tên hồ sơ thay vì thư mục hồ sơ.
    m.pool._profile_dir = lambda profile: tmp_path / profile
    thu_tu = []

    async def mo_trang(*a, **k):
        thu_tu.append("mo")

    async def xoa_cookie(**k):
        thu_tu.append(k["domain"])

    async def danh_gia(ma):
        thu_tu.append("do")
        return True, {"vm_id": "vm-gia", "status": "ready"}

    trang.goto = AsyncMock(side_effect=mo_trang)
    trang.context.cookies = AsyncMock(return_value=[
        {"name": "phien", "domain": ".muse.ai", "path": "/"},
        {"name": "meta", "domain": ".meta.ai", "path": "/"},
    ])
    trang.context.clear_cookies = AsyncMock(side_effect=xoa_cookie)
    trang.evaluate = danh_gia
    phien = m.MuseWebLoginSession(profile="muse-gia", email="B@Example.com", state="running")
    _chay(asyncio.wait_for(m._chay(phien, ""), 2.0))
    assert phien.state == "success"
    # Cookie meta.ai còn nguyên: chỉ miền muse.ai bị xoá, và xoá trước khi mở trang/dò phiên.
    assert thu_tu == ([".muse.ai", "mo", "do"] if xoa else ["mo", "do"])
    noi_dung = tep.read_text()
    assert noi_dung == hashlib.sha256(b"b@example.com").hexdigest()
    assert "b@example.com" not in noi_dung.lower()


@pytest.mark.parametrize("het_han", [False, True])
def test_muse_phan_hoi_khi_dang_do_chi_dung_han_con_lai(monkeypatch, trang_muse, het_han):
    from types import SimpleNamespace
    from unittest.mock import AsyncMock, MagicMock
    from src import muse_web_login as m

    trang, _ = trang_muse

    async def chay():
        theo_doi = m._TheoDoi(trang)
        dang_do = asyncio.Event()
        da_huy = []
        luot = []
        bay_gio = 0.0

        async def danh_gia(ma):
            lan = len(luot) + 1
            luot.append(lan)
            dang_do.set()
            try:
                await asyncio.Event().wait()
            except asyncio.CancelledError:
                da_huy.append(lan)
                raise

        trang.evaluate = danh_gia
        monkeypatch.setattr(m, "time", SimpleNamespace(monotonic=lambda: bay_gio))
        monkeypatch.setattr(m, "_CHO_BUOC_GIAY", 5.0)
        cho = asyncio.create_task(m._cho_buoc(trang, theo_doi, "tai-khoan-gia"))
        await asyncio.wait_for(dang_do.wait(), 1.0)
        # Phản hồi tới khi đã hết hạn hoặc chỉ còn 0,2 giây.
        bay_gio = 5.0 if het_han else 4.8
        phan_hoi = MagicMock(url=m._NHA + "api/auth/native/gui", ok=True)
        phan_hoi.json = AsyncMock(return_value={"redirect_to": "/"})
        await trang.on.call_args.args[1](phan_hoi)
        assert not await asyncio.wait_for(cho, 1.0)
        assert luot == ([1] if het_han else [1, 2])
        assert da_huy == luot

    _chay(chay())


@pytest.fixture
def trinh_duyet_muse(monkeypatch):
    import sys
    from contextlib import asynccontextmanager
    from pathlib import Path
    from unittest.mock import Mock
    from src.settings import settings
    from src import muse_web_login as m

    monkeypatch.setattr(m, "_da_vao", _da_vao_goc)
    # Chỉ nhóm tích hợp mới cần gói và trình duyệt thật.
    goi = "playwright" if settings.browser == "firefox" else "patchright"
    for ten in (goi, goi + ".async_api"):
        if isinstance(sys.modules.get(ten), Mock):
            monkeypatch.delitem(sys.modules, ten)
    api = pytest.importorskip(goi + ".async_api", reason="Thiếu gói trình duyệt thật để kiểm Muse")

    @asynccontextmanager
    async def mo():
        async with api.async_playwright() as trinh_duyet:
            may = getattr(trinh_duyet, settings.browser)
            if not Path(may.executable_path).is_file():
                pytest.skip("Thiếu trình duyệt thật để kiểm Muse")
            yield trinh_duyet

    return mo


async def _kiem_trang_muse_that(trang):
    from src import muse_web_login as m

    assert m._da_vao is _da_vao_goc
    assert await trang.evaluate("() => document.createElement('div').tagName") == "DIV"


@pytest.mark.parametrize("truong_hop", ["khac", "dung", "treo"])
def test_muse_kiem_phien_trong_han_khi_da_co_phan_hoi(monkeypatch, truong_hop, trinh_duyet_muse):
    from src.settings import settings
    from src import muse_web_login as m

    async_playwright = trinh_duyet_muse

    async def chay():
        async with async_playwright() as trinh_duyet:
            chrome = await getattr(trinh_duyet, settings.browser).launch(headless=True)
            try:
                ctx = await chrome.new_context()
                trang = await ctx.new_page()
                await _kiem_trang_muse_that(trang)
                luot = []
                nha = "https://muse.example.invalid/"
                nha_phien = nha + "api/session"
                nha_cho = asyncio.Event()
                monkeypatch.setattr(m, "_NHA", nha)
                monkeypatch.setattr(m, "_CHO_BUOC_GIAY", 0.5)

                async def tra_loi(route):
                    if route.request.url == nha:
                        await route.fulfill(content_type="text/html", body=(
                            '<input autocomplete="username">'
                            '<script>fetch("/api/auth/native/khoi-tao")</script>'
                        ))
                    elif route.request.url == nha_phien:
                        luot.append(asyncio.get_running_loop().time())
                        if len(luot) == 1:
                            await route.fulfill(status=401, json={})
                            return
                        if truong_hop == "treo":
                            await nha_cho.wait()
                            return
                        await asyncio.sleep(0.1)
                        if truong_hop != "dung":
                            await route.fulfill(status=401, json={})
                            return
                        await route.fulfill(json={"vm_id": "vm-gia", "status": "ready"})
                    elif route.request.url == nha + "api/auth/native/gui":
                        await route.fulfill(json={"redirect_to": "/"})
                    else:
                        await route.fulfill(json={})

                await trang.route("**/*", tra_loi)
                await ctx.add_cookies([{"name": "phien", "value": "gia", "url": nha}])
                p = _Pool(trang)
                p.ctx = ctx
                monkeypatch.setattr(m, "pool", p)

                async def gui_o(page, theo_doi, chon, gia_tri):
                    await page.evaluate("async () => (await fetch('/api/auth/native/gui')).json()")
                    await theo_doi.moi.wait()

                monkeypatch.setattr(m, "_gui_o", gui_o)
                phien = m.MuseWebLoginSession(profile="muse-gia", email="tai-khoan-gia", state="running")
                try:
                    await asyncio.wait_for(m._chay(phien, ""), 3.0)
                    if truong_hop == "dung":
                        assert phien.state == "success"
                        assert phien.cookies == {"phien": "gia"}
                    else:
                        assert phien.state == "need_manual"
                        assert not phien.cookies
                    if truong_hop == "treo":
                        # Sau bước chờ còn 0,8 giây để trang vẽ bước mới.
                        assert asyncio.get_running_loop().time() - luot[1] < 1.6
                finally:
                    nha_cho.set()
            finally:
                await chrome.close()

    _chay(chay())


@pytest.mark.parametrize("du_lieu", [[], "chuoi", 123])
def test_muse_khong_nhan_cookie_khi_phien_khong_phai_doi_tuong(monkeypatch, du_lieu, trinh_duyet_muse):
    from src.settings import settings
    from src import muse_web_login as m

    async_playwright = trinh_duyet_muse

    async def chay():
        async with async_playwright() as trinh_duyet:
            chrome = await getattr(trinh_duyet, settings.browser).launch(headless=True)
            try:
                ctx = await chrome.new_context()
                trang = await ctx.new_page()
                await _kiem_trang_muse_that(trang)
                nha = "https://muse.example.invalid/"
                monkeypatch.setattr(m, "_NHA", nha)

                async def tra_loi(route):
                    if route.request.url == nha:
                        await route.fulfill(content_type="text/html", body=(
                            '<input autocomplete="username">'
                            '<script>fetch("/api/auth/native/khoi-tao")</script>'
                        ))
                    elif route.request.url == nha + "api/session":
                        await route.fulfill(json=du_lieu)
                    else:
                        await route.fulfill(json={})

                async def gui_o(page, theo_doi, chon, gia_tri):
                    theo_doi.ok = False
                    theo_doi.du_lieu = {"type": "tu_choi_gia"}
                    theo_doi.moi.set()

                await trang.route("**/*", tra_loi)
                await ctx.add_cookies([{"name": "phien", "value": "gia", "url": nha}])
                p = _Pool(trang)
                p.ctx = ctx
                monkeypatch.setattr(m, "pool", p)
                monkeypatch.setattr(m, "_gui_o", gui_o)
                phien = m.MuseWebLoginSession(profile="muse-gia", email="tai-khoan-gia", state="running")
                await asyncio.wait_for(m._chay(phien, ""), 5.0)
                assert phien.state == "failed"
                assert "tu_choi_gia" in phien.error
                assert not phien.cookies
            finally:
                await chrome.close()

    _chay(chay())


def test_muse_het_han_thi_huy_fetch_trong_trang(monkeypatch, trinh_duyet_muse):
    from src.settings import settings
    from src import muse_web_login as m

    async_playwright = trinh_duyet_muse

    async def chay():
        async with async_playwright() as trinh_duyet:
            chrome = await getattr(trinh_duyet, settings.browser).launch(headless=True)
            try:
                trang = await chrome.new_page()
                await _kiem_trang_muse_that(trang)
                await trang.evaluate("""() => {
                    window.daHuy = false;
                    window.fetch = (url, tuyChon) => new Promise((resolve, reject) => {
                        tuyChon?.signal?.addEventListener('abort', () => {
                            window.daHuy = true;
                            reject(new Error('Hết hạn'));
                        });
                    });
                }""")
                theo_doi = m._TheoDoi(trang)
                theo_doi.moi.set()
                monkeypatch.setattr(m, "_CHO_BUOC_GIAY", 0.2)
                assert not await asyncio.wait_for(
                    m._cho_buoc(trang, theo_doi, "tai-khoan-gia"), 1.0)
                await trang.wait_for_function("() => window.daHuy", timeout=1000)
            finally:
                await chrome.close()

    _chay(chay())


def test_browser_run_cho_hong_khong_chay_script_va_khong_lo_bo_chon(monkeypatch):
    import traceback
    from contextlib import asynccontextmanager
    from unittest.mock import AsyncMock
    from src.solvers import browser_run as b

    trang = AsyncMock()
    trang.wait_for_selector.side_effect = TimeoutError("bo-chon-rieng")

    @asynccontextmanager
    async def mo(**kw):
        yield trang

    monkeypatch.setattr(b.pool, "page", mo)
    with pytest.raises(RuntimeError, match="Chờ phần tử quá hạn") as bat:
        _chay(b.browser_run("https://trang.example.invalid/", script="() => 1", wait_for="bo-chon-rieng"))
    trang.evaluate.assert_not_awaited()
    trang.content.assert_not_awaited()
    assert "bo-chon-rieng" not in "".join(traceback.format_exception_only(type(bat.value), bat.value))
    assert bat.value.__cause__ is None and bat.value.__suppress_context__


def test_khoa_dich_vu_hai_luot_cong_bo_cung_nhan_mot_khoa(tmp_path, monkeypatch):
    from concurrent.futures import ThreadPoolExecutor
    from threading import Barrier
    from src import settings as s

    monkeypatch.delenv("CAPTCHA_SOLVER_API_KEY", raising=False)
    monkeypatch.setattr(s.settings, "api_key", "")
    tep = tmp_path / "khoa-dich-vu"
    cung_ghi = Barrier(2)
    link_goc, replace_goc = s.os.link, s.os.replace

    def cho_cong_bo(ghi):
        def cong_bo(nguon, dich):
            if dich == tep:
                cung_ghi.wait(timeout=5)
            return ghi(nguon, dich)
        return cong_bo

    monkeypatch.setattr(s.os, "link", cho_cong_bo(link_goc))
    monkeypatch.setattr(s.os, "replace", cho_cong_bo(replace_goc))
    with ThreadPoolExecutor(max_workers=2) as nhom:
        luot = [nhom.submit(s.lay_khoa_dich_vu, key_dir=tmp_path) for _ in range(2)]
        ket_qua = [viec.result() for viec in luot]
    assert ket_qua[0] == ket_qua[1] == tep.read_text(encoding="utf-8").strip()
    assert list(tmp_path.iterdir()) == [tep]


def test_khoa_dich_vu_doc_cau_hinh_trong_dotenv(tmp_path, monkeypatch):
    from src import settings as s

    monkeypatch.chdir(tmp_path)
    monkeypatch.delenv("CAPTCHA_SOLVER_API_KEY", raising=False)
    khoa_gia = "khoa-gia-chi-dung-cho-bai-kiem-012345"
    (tmp_path / ".env").write_text("CAPTCHA_SOLVER_API_KEY=" + khoa_gia, encoding="utf-8")
    monkeypatch.setattr(s, "settings", s.Settings())
    assert s.lay_khoa_dich_vu(key_dir=tmp_path) == khoa_gia
    assert not (tmp_path / "khoa-dich-vu").exists()
    monkeypatch.setattr(s.settings, "api_key", "qua-ngan")
    with pytest.raises(RuntimeError, match="tối thiểu 24 ký tự"):
        s.lay_khoa_dich_vu(key_dir=tmp_path)


def test_auth_url_sai_bi_tu_choi_truoc_khi_mo_trinh_duyet(monkeypatch, moi):
    async def chay():
        return await agy_login.start_agy_login("agy-t7", "a@example.com", "mk", "https://evil.example/o/oauth2/auth?state=1")

    with pytest.raises(ValueError):
        _chay(chay())
    assert re.search("agy-t7", str(agy_login._sessions.keys())) is None


@pytest.mark.parametrize("dang", ["tuong-doi", "tuyet-doi", "lien-ket"])
def test_khong_xoa_thu_muc_ngoai_ho_so(monkeypatch, tmp_path, dang):
    from src import chatgpt_login as c
    from src.settings import settings

    monkeypatch.setattr(settings, "data_dir", tmp_path)
    goc = tmp_path / "profiles"
    goc.mkdir()
    ngoai = tmp_path / "ngoai"
    ngoai.mkdir()
    tep = ngoai / "giu-lai"
    tep.write_text("dữ liệu giả")
    if dang == "tuong-doi":
        ten = "../ngoai"
    elif dang == "tuyet-doi":
        ten = str(ngoai)
    else:
        ten = "hs-gia"
        (goc / ten).symlink_to(ngoai, target_is_directory=True)
    _chay(c._nuke_profile(ten, max_wait=0.01))
    assert tep.read_text() == "dữ liệu giả"
    if dang == "lien-ket":
        assert (goc / ten).is_symlink()


# ── Đăng nhập Google và xác minh hai bước ────────────────────────

def test_cookie_sid_o_google_com_vn_khong_tinh_la_phien_google():
    ctx = Mock()
    ctx.cookies = AsyncMock(return_value=[
        {"name": "SID", "domain": ".google.com.vn", "value": "gia", "expires": -1},
    ])
    assert _chay(auto_login._co_phien_google(ctx)) is False
    assert _chay(auto_login._already_logged_in(ctx)) is False


@pytest.fixture
def google_gia(monkeypatch):
    s = auto_login.LoginSession(profile="ho-so-gia", email="tai-khoan-gia")
    trang = Mock()
    trang.url = "https://accounts.google.com/signin/challenge/totp"
    trang.wait_for_load_state = AsyncMock()
    trang.evaluate = AsyncMock(return_value=False)
    trang.context.clear_cookies = AsyncMock()
    o = Mock()
    o.first = o
    o.count = AsyncMock(return_value=0)
    o.is_visible = AsyncMock(return_value=False)
    o.inner_text = AsyncMock(return_value="Nội dung giả")
    o.click = AsyncMock()
    o.fill = AsyncMock()
    o.press = AsyncMock()
    o.press_sequentially = AsyncMock()
    trang.locator.return_value = o
    dong_ho = Mock()
    dong_ho.time.return_value = 100.0

    async def nghi(giay):
        dong_ho.time.return_value += giay

    monkeypatch.setattr(auto_login, "time", dong_ho)
    monkeypatch.setattr(auto_login, "asyncio", Mock(sleep=nghi))
    monkeypatch.setattr(auto_login, "_already_logged_in", AsyncMock(return_value=False))
    monkeypatch.setattr(auto_login, "_bam_cach_khac", AsyncMock(return_value=False))
    monkeypatch.setattr(auto_login, "_safe_click", AsyncMock(return_value=False))
    return s, trang, o, dong_ho


def test_continue_khong_che_o_nhap_ma(google_gia):
    s, trang, o, _ = google_gia
    trang.url += "?continue=https%3A%2F%2Fmyaccount.google.com%2F"
    o.is_visible.return_value = True

    def tim(chon):
        ket = Mock()
        ket.first = ket
        ket.count = AsyncMock(return_value=int(chon in auto_login._2FA_CODE_SELECTORS))
        ket.is_visible = o.is_visible
        return ket

    trang.locator.side_effect = tim
    assert _chay(auto_login._detect_state(trang)) == ("need_code", None)


def test_xoa_cookie_dang_nhap_chi_tren_mien_google(monkeypatch, google_gia):
    s, trang, o, _ = google_gia
    o.is_visible.return_value = True
    monkeypatch.setattr(auto_login, "_vong_2fa", AsyncMock(return_value=True))
    assert _chay(auto_login.do_google_login_steps(s, trang, trang.context, "gia"))
    loc = trang.context.clear_cookies.await_args.kwargs
    assert loc["name"].fullmatch("SID")
    assert loc["domain"].fullmatch(".google.com")
    assert loc["domain"].fullmatch("accounts.google.com")
    assert not loc["domain"].fullmatch("dich-vu.invalid")
    assert not loc["domain"].fullmatch("google.com.invalid")
    assert not loc["domain"].fullmatch("khacgoogle.com")


@pytest.mark.parametrize("thu_lai", [False, True])
def test_chon_dung_tai_khoan_hien_thi(monkeypatch, google_gia, thu_lai):
    s, trang, o, _ = google_gia
    da_bam = []

    luot = []

    async def xem(ma, email=None):
        if email is None:
            return False
        luot.append(email)
        if thu_lai and len(luot) == 1:
            return False
        da_bam.append("đúng")
        return True

    trang.evaluate.side_effect = xem

    def tim(chon):
        if chon == 'input[type="password"]':
            mat_khau = Mock()
            mat_khau.first = mat_khau
            mat_khau.is_visible = AsyncMock(return_value=bool(da_bam))
            mat_khau.fill = AsyncMock()
            mat_khau.press_sequentially = AsyncMock()
            return mat_khau
        return o

    trang.locator.side_effect = tim
    monkeypatch.setattr(auto_login, "_VAO_O_MAT_KHAU_S", 10.0)
    monkeypatch.setattr(auto_login, "_vong_2fa", AsyncMock(return_value=True))
    assert _chay(auto_login.do_google_login_steps(s, trang, trang.context, "gia"))
    assert da_bam == ["đúng"]
    assert luot == [s.email] * (2 if thu_lai else 1)


def test_ket_qua_khong_phai_true_khong_lam_cham_bao_captcha(monkeypatch, google_gia):
    s, trang, o, dong_ho = google_gia
    trang.url = "https://accounts.google.com/signin/challenge/recaptcha"
    trang.evaluate = AsyncMock()
    luc_bao = []

    async def nghi(giay):
        if s.state == "need_captcha":
            luc_bao.append(dong_ho.time())
        dong_ho.time.return_value += giay

    monkeypatch.setattr(auto_login.asyncio, "sleep", nghi)
    monkeypatch.setattr(auto_login, "_VAO_O_MAT_KHAU_S", 3.0)
    assert not _chay(auto_login.do_google_login_steps(s, trang, trang.context, "gia"))
    assert luc_bao[0] == 100.0
    trang.evaluate.assert_awaited_once()


@pytest.mark.parametrize("theo_chu", [False, True])
def test_chon_tai_khoan_khi_trang_doi_thu_tu(monkeypatch, google_gia, theo_chu):
    from src.browser_pool import _goi_that, _tim_chromium

    if not _goi_that("playwright.async_api"):
        pytest.skip("Cần Playwright thật để kiểm DOM Chromium")
    from playwright.async_api import async_playwright

    s, trang, o, _ = google_gia
    monkeypatch.setattr(auto_login, "_VAO_O_MAT_KHAU_S", 10.0)
    monkeypatch.setattr(auto_login, "_vong_2fa", AsyncMock(return_value=True))

    async def chay():
        async with async_playwright() as pw:
            duong = _tim_chromium() or pw.chromium.executable_path
            if not Path(duong).is_file():
                pytest.skip("Cần Chromium thật để kiểm DOM")
            trinh_duyet = await pw.chromium.launch(executable_path=duong)
            try:
                page = await trinh_duyet.new_page()
                await page.set_content("""
                    <div id="an" role="link" data-identifier="tai-khoan-gia" hidden>tai-khoan-gia</div>
                    <div id="sai" role="link" data-identifier="khac-gia">tai-khoan-gia</div>
                    <div id="khac" role="link">khac-tai-khoan-gia</div>
                    <div id="dung" role="link">TAI-KHOAN-GIA</div>
                    <script>
                        window.da_bam = [];
                        document.addEventListener('click', e => window.da_bam.push(e.target.id));
                        const dung = document.getElementById('dung');
                        const doc = dung.getAttribute.bind(dung);
                        const chu = Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'innerText').get;
                        function doi() {
                            document.body.prepend(dung);
                        }
                        dung.getAttribute = ten => {
                            const gia_tri = doc(ten);
                            if (ten === 'data-identifier' && gia_tri) doi();
                            return gia_tri;
                        };
                        Object.defineProperty(dung, 'innerText', {
                            get() {
                                const gia_tri = chu.call(dung);
                                doi();
                                return gia_tri;
                            }
                        });
                    </script>
                """)
                if not theo_chu:
                    await page.locator("#dung").evaluate(
                        "(o, ten) => o.setAttribute('data-identifier', ten)", s.email)

                trang.evaluate = page.evaluate

                def tim(chon):
                    if "data-identifier" in chon:
                        return page.locator(chon)
                    if chon == 'input[type="password"]':
                        nhap = Mock()
                        nhap.first = nhap
                        nhap.is_visible = AsyncMock(return_value=True)
                        nhap.fill = AsyncMock()
                        nhap.press_sequentially = AsyncMock()
                        return nhap
                    return o

                trang.locator.side_effect = tim
                assert await auto_login.do_google_login_steps(s, trang, trang.context, "gia")
                assert await page.evaluate("() => window.da_bam") == ["dung"]
                assert await page.evaluate("() => document.body.firstElementChild.id") == "dung"
            finally:
                await trinh_duyet.close()

    _chay(chay())


def test_giai_captcha_xong_quay_ve_o_email(monkeypatch, google_gia):
    s, trang, o, _ = google_gia
    trang.url = "https://accounts.google.com/signin/challenge/recaptcha"
    da_nhap = []
    nghi_cu = auto_login.asyncio.sleep

    async def nghi(giay):
        await nghi_cu(giay)
        if s.state == "need_captcha":
            trang.url = "https://accounts.google.com/signin/identifier"

    async def nhap(chu, **kw):
        assert s.state == "running"
        da_nhap.append(chu)

    def tim(chon):
        if chon == 'input[type="email"]':
            email = Mock()
            email.first = email
            email.is_visible = AsyncMock(return_value=trang.url.endswith("/identifier"))
            email.fill = AsyncMock()
            email.press_sequentially = nhap
            email.input_value = AsyncMock(return_value=s.email)
            return email
        if chon == 'input[type="password"]':
            mat_khau = Mock()
            mat_khau.first = mat_khau
            mat_khau.is_visible = AsyncMock(return_value=bool(da_nhap))
            mat_khau.fill = AsyncMock()
            mat_khau.press_sequentially = AsyncMock()
            return mat_khau
        return o

    trang.locator.side_effect = tim
    monkeypatch.setattr(auto_login.asyncio, "sleep", nghi)
    monkeypatch.setattr(auto_login, "_VAO_O_MAT_KHAU_S", 12.0)
    monkeypatch.setattr(auto_login, "_vong_2fa", AsyncMock(return_value=True))
    assert _chay(auto_login.do_google_login_steps(s, trang, trang.context, "gia"))
    assert da_nhap == [s.email]


@pytest.fixture
def cho_ma(monkeypatch, google_gia):
    monkeypatch.setattr(auto_login, "_detect_state", AsyncMock(return_value=("need_code", None)))
    monkeypatch.setattr(auto_login, "_pick_authenticator_method", AsyncMock(return_value=False))
    monkeypatch.setattr(auto_login, "_pick_tap_method", AsyncMock(return_value=False))
    return google_gia


@pytest.mark.parametrize("co_o", [False, True])
def test_khong_dien_hoac_gui_duoc_ma_thi_khong_bao_da_gui(cho_ma, co_o):
    s, trang, o, _ = cho_ma
    s.pending_code = "000000"
    o.press.side_effect = RuntimeError("lỗi giả")

    def tim(chon):
        if chon in auto_login._2FA_CODE_SELECTORS:
            ma = Mock()
            ma.first = ma
            ma.count = AsyncMock(return_value=int(co_o))
            ma.click = o.click
            ma.fill = o.fill
            ma.press = o.press
            return ma
        return o

    trang.locator.side_effect = tim
    assert not _chay(auto_login._vong_2fa(s, trang, trang.context))
    assert s.state == "failed"
    assert s.error == ("Không gửi được mã 2FA" if co_o else "Không điền được mã 2FA")
    assert "Đã gửi mã" not in s.message
    assert s.completed_at


def test_enter_khong_chuyen_buoc_khong_bao_da_gui(cho_ma):
    s, trang, o, _ = cho_ma
    s.pending_code = "000000"
    ma = Mock()
    ma.first = ma
    ma.count = AsyncMock(return_value=1)
    ma.click = o.click
    ma.fill = o.fill
    ma.press = o.press
    trang.locator.side_effect = lambda chon: (
        ma if chon in auto_login._2FA_CODE_SELECTORS else o
    )

    assert not _chay(auto_login._vong_2fa(s, trang, trang.context))
    o.press.assert_awaited_once_with("Enter", timeout=2000)
    assert s.state == "failed"
    assert s.error == "Khong nhan duoc ma 2FA trong 3 phut"
    assert "Đã gửi mã" not in s.message


def test_enter_khong_chuyen_buoc_bao_loi_gui_thay_vi_ma_sai(monkeypatch, cho_ma):
    s, trang, o, _ = cho_ma
    s.pending_code = "000000"
    ma = Mock()
    ma.first = ma
    ma.count = AsyncMock(return_value=1)
    ma.click = o.click
    ma.fill = o.fill
    ma.press = o.press
    trang.locator.side_effect = lambda chon: (
        ma if chon in auto_login._2FA_CODE_SELECTORS else o
    )
    thong_bao = []
    nghi_cu = auto_login.asyncio.sleep

    async def nghi(giay):
        if o.press.await_count and s.state == "need_code":
            thong_bao.append(s.message)
        await nghi_cu(giay)

    monkeypatch.setattr(auto_login.asyncio, "sleep", nghi)
    assert not _chay(auto_login._vong_2fa(s, trang, trang.context))
    o.press.assert_awaited_once_with("Enter", timeout=2000)
    assert thong_bao
    assert all(cau == "Không gửi được mã 2FA" for cau in thong_bao)
    assert s.error == "Khong nhan duoc ma 2FA trong 3 phut"


def test_enter_cho_phan_hoi_cham_khong_gui_lai_ma(monkeypatch, cho_ma):
    s, trang, o, dong_ho = cho_ma
    s.pending_code = "000000"
    ma = Mock()
    ma.first = ma
    ma.count = AsyncMock(return_value=1)
    ma.click = o.click
    ma.fill = o.fill
    ma.press = o.press
    trang.locator.side_effect = lambda chon: (
        ma if chon in auto_login._2FA_CODE_SELECTORS else o
    )
    luc_nhan = []

    async def nhan(*a, **kw):
        luc_nhan.append(dong_ho.time())

    async def da_xong(ctx):
        return bool(luc_nhan) and dong_ho.time() >= luc_nhan[0] + 2.0

    o.press.side_effect = nhan
    monkeypatch.setattr(auto_login, "_already_logged_in", da_xong)
    assert _chay(auto_login._vong_2fa(s, trang, trang.context))
    o.press.assert_awaited_once_with("Enter", timeout=2000)
    assert dong_ho.time() >= luc_nhan[0] + 2.0
    assert s.state != "failed"


def test_gui_ma_khi_con_hon_mot_giay_truoc_han_chung(monkeypatch, cho_ma):
    s, trang, o, dong_ho = cho_ma
    ma = Mock()
    ma.first = ma
    ma.count = AsyncMock(return_value=1)
    ma.click = o.click
    ma.fill = o.fill
    ma.press = o.press
    trang.locator.side_effect = lambda chon: (
        ma if chon in auto_login._2FA_CODE_SELECTORS else o
    )
    nghi_cu = auto_login.asyncio.sleep
    han = dong_ho.time() + 10.0
    luc_gui = []

    async def nghi(giay):
        if s.state == "need_code" and not s.pending_code:
            dong_ho.time.return_value = han - 1.2
            s.pending_code = "000000"
        else:
            await nghi_cu(giay)

    async def nhan(*a, **kw):
        luc_gui.append(dong_ho.time())

    async def da_xong(ctx):
        return bool(luc_gui)

    o.press.side_effect = nhan
    monkeypatch.setattr(auto_login.asyncio, "sleep", nghi)
    monkeypatch.setattr(auto_login.random, "uniform", lambda a, b: b)
    monkeypatch.setattr(auto_login, "_already_logged_in", da_xong)
    assert _chay(auto_login._vong_2fa(s, trang, trang.context, han_giay=10.0))
    o.fill.assert_any_await("000000")
    o.press.assert_awaited_once()
    assert luc_gui[0] < han


def test_thu_cach_khac_hien_muon_khong_bao_het_ba_phut(monkeypatch, cho_ma):
    s, trang, o, dong_ho = cho_ma
    da_doi = []

    async def xem(ma):
        return "const btns" in ma

    async def doi(page):
        if dong_ho.time() >= 103.0:
            da_doi.append(True)
            return True
        return False

    trang.evaluate.side_effect = xem
    monkeypatch.setattr(auto_login, "_bam_cach_khac", doi)
    monkeypatch.setattr(auto_login, "_already_logged_in",
                        AsyncMock(side_effect=lambda ctx: bool(da_doi)))
    assert _chay(auto_login._vong_2fa(s, trang, trang.context))
    assert da_doi
    assert dong_ho.time() < 280.0
    assert s.state != "failed"


def test_cho_ma_khong_vuot_han_chung(cho_ma):
    s, trang, o, dong_ho = cho_ma
    assert not _chay(auto_login._vong_2fa(s, trang, trang.context, han_giay=60.0))
    assert dong_ho.time() <= 160.0
    assert s.state == "failed"
    assert "Hết 1 phút mà chưa hoàn tất 2FA" in s.error
    assert "3 phut" not in s.error


def test_nhan_ma_dung_han_ba_phut_thi_khong_dien(monkeypatch, cho_ma):
    s, trang, o, dong_ho = cho_ma
    nghi_cu = auto_login.asyncio.sleep
    bat_dau = []

    async def nghi(giay):
        if s.state == "need_code" and not bat_dau:
            bat_dau.append(dong_ho.time())
        await nghi_cu(giay)
        if bat_dau and dong_ho.time() >= bat_dau[0] + 180:
            s.pending_code = "000000"

    monkeypatch.setattr(auto_login.asyncio, "sleep", nghi)
    assert not _chay(auto_login._vong_2fa(s, trang, trang.context))
    assert dong_ho.time() == bat_dau[0] + 180
    assert s.state == "failed"
    assert s.error == "Khong nhan duoc ma 2FA trong 3 phut"
    o.fill.assert_not_awaited()
    o.press.assert_not_awaited()


def test_nhan_ma_dung_han_chung_thi_khong_dien(monkeypatch, cho_ma):
    s, trang, o, dong_ho = cho_ma
    nghi_cu = auto_login.asyncio.sleep

    async def nghi(giay):
        await nghi_cu(giay)
        if dong_ho.time() >= 160.0:
            s.pending_code = "000000"

    monkeypatch.setattr(auto_login.asyncio, "sleep", nghi)
    assert not _chay(auto_login._vong_2fa(s, trang, trang.context, han_giay=60.0))
    assert dong_ho.time() == 160.0
    assert s.state == "failed"
    assert "Hết 1 phút mà chưa hoàn tất 2FA" in s.error
    o.fill.assert_not_awaited()
    o.press.assert_not_awaited()


def test_khong_ghi_noi_dung_trang_xac_minh_vao_nhat_ky(cho_ma, caplog):
    s, trang, o, _ = cho_ma
    rieng = "noi-dung-rieng-gia"
    trang.url += "?du_lieu=" + rieng

    async def xem(ma):
        if ma == "() => document.body.innerText":
            return rieng
        return False

    trang.evaluate.side_effect = xem
    with caplog.at_level("INFO", logger=auto_login.__name__):
        assert not _chay(auto_login._vong_2fa(s, trang, trang.context, han_giay=10.0))
    assert "không thấy Thử cách khác" in caplog.text
    assert rieng not in caplog.text


# ── nối ngay sau khi đăng nhập Gemini, trong cùng trình duyệt ─────

def _gemini_noi(monkeypatch, trang, ket_qua_dang_nhap="success"):
    from src import gemini_web_login as g

    p = _Pool(trang)
    monkeypatch.setattr(agy_login, "pool", p)
    monkeypatch.setattr(g, "pool", p)

    async def dang_nhap(session, password):
        session.state = ket_qua_dang_nhap

    async def khong(*a, **k):
        return False

    async def dong_y(page, timeout):
        assert g.get_session("hs-gia").state == "running"  # chưa được báo xong khi còn đang nối
        await trang.phat_callback()
        return True

    monkeypatch.setattr(g, "_run_inner", dang_nhap)
    monkeypatch.setattr(agy_login, "_pick_google_account", khong)
    monkeypatch.setattr(agy_login, "click_google_oauth_consent", dong_y)

    async def chay():
        s = await g.start_gemini_web_login("hs-gia", "a@example.com", "mk-gia", lien_ket_url=AUTH)
        await asyncio.wait_for(g._tasks["hs-gia"], 10)
        return s

    return _chay(chay())


def test_dang_nhap_gemini_xong_thi_noi_agy_luon(monkeypatch, moi):
    s = _gemini_noi(monkeypatch, moi[0])
    assert (s.state, s.lien_ket_callback, s.lien_ket_loi) == ("success", CB_DUNG, "")
    # Mã dùng một lần không lọt vào trạng thái mà giao diện hỏi.
    assert "code=" not in repr(s.to_dict())


def _chay_gemini(monkeypatch, *, phien_cu=True, dung=True, phan_hoi=True, san_sang=True):
    from src import gemini_web_login as g
    from src.solvers import turnstile

    trang = _Trang()
    p = _Pool(trang)
    goi = []
    da_bam = False

    async def mo(url, **kw):
        trang.url = "https://gemini.google.com/app"

    async def doi_url(*a, **kw):
        pass

    async def danh_gia(ma, *doi_so):
        if doi_so:
            return dung and doi_so == ("dich@example.invalid",)
        return {"ready": san_sang and (phien_cu or da_bam)}

    async def bam(page):
        nonlocal da_bam
        da_bam = True
        return True

    async def chao(page):
        goi.append("chao")
        return phan_hoi

    async def noi(*a):
        goi.append("noi")

    async def khong(*a, **kw):
        return False

    async def ngu(*a, **kw):
        pass

    async def cookies():
        return [{"name": "SID", "value": "gia", "domain": ".google.com", "expires": -1}]

    trang.goto = mo
    trang.wait_for_url = doi_url
    trang.evaluate = danh_gia
    p.ctx.cookies = cookies
    monkeypatch.setattr(g, "pool", p)
    monkeypatch.setattr(g, "_cho_trang_ve", ngu)
    monkeypatch.setattr(g, "_bam_dang_nhap", bam)
    monkeypatch.setattr(g, "_gemini_send_hello", chao)
    monkeypatch.setattr(g, "_noi_cli", noi)
    monkeypatch.setattr(g, "click_google_oauth_consent", khong)
    monkeypatch.setattr(turnstile, "is_challenge_showing", khong)
    monkeypatch.setattr(g.asyncio, "sleep", ngu)

    async def chay():
        s = await g.start_gemini_web_login(
            "gemini-gia", "dich@example.invalid", "mk-gia", lien_ket_url=AUTH,
        )
        await g._tasks[s.profile]
        return s

    return _chay(chay()), goi


@pytest.mark.parametrize("phien_cu", [True, False])
def test_gemini_sai_tai_khoan_khong_gui_loi_chao(monkeypatch, phien_cu):
    s, goi = _chay_gemini(monkeypatch, phien_cu=phien_cu, dung=False)
    assert s.state == "failed" and s.completed_at and "tài khoản" in s.error
    assert goi == []


def _gemini_nhan_tai_khoan(monkeypatch, nhan, hien_sau):
    from src import gemini_web_login as g
    from src.solvers import turnstile

    trang = _Trang()
    giay = 0
    chao_luc = []

    async def danh_gia(ma, *doi_so):
        co_nut = f'button[aria-label*="{nhan}"]' in ma
        if not doi_so:
            return {"ready": co_nut}
        if not co_nut or giay < hien_sau:
            return None
        return doi_so == ("dich@example.invalid",)

    async def ngu(so_giay):
        nonlocal giay
        giay += so_giay

    async def khong(*a, **kw):
        return False

    async def chao(page):
        chao_luc.append(giay)
        return True

    trang.evaluate = danh_gia
    monkeypatch.setattr(g, "pool", _Pool(trang))
    monkeypatch.setattr(g, "_cho_trang_ve", khong)
    monkeypatch.setattr(g, "_bam_dang_nhap", khong)
    monkeypatch.setattr(g, "_gemini_send_hello", chao)
    monkeypatch.setattr(turnstile, "is_challenge_showing", khong)
    monkeypatch.setattr(g.asyncio, "sleep", ngu)

    async def chay():
        s = await g.start_gemini_web_login("gemini-gia", "dich@example.invalid", "mk-gia")
        await g._tasks[s.profile]
        return s

    return _chay(chay()), chao_luc, giay


@pytest.mark.parametrize("nhan", ["Google Account", "Tài khoản Google"])
def test_gemini_chi_co_button_tai_khoan_van_kich_hoat(monkeypatch, nhan):
    s, chao_luc, _ = _gemini_nhan_tai_khoan(monkeypatch, nhan, 0)
    assert s.state == "success"
    assert chao_luc == [0]


def test_gemini_cho_dia_chi_hien_tre_roi_moi_chao(monkeypatch):
    s, chao_luc, _ = _gemini_nhan_tai_khoan(monkeypatch, "Google Account", 2)
    assert s.state == "success"
    assert chao_luc == [2]


def test_gemini_het_muoi_giay_chua_co_dia_chi_thi_khong_chao(monkeypatch):
    s, chao_luc, giay = _gemini_nhan_tai_khoan(monkeypatch, "Google Account", 11)
    assert s.state == "failed" and "tài khoản" in s.error
    assert giay == 10 and not chao_luc


@pytest.mark.parametrize("phien_cu", [True, False])
def test_gemini_khong_co_phan_hoi_thi_khong_bao_kich_hoat(monkeypatch, phien_cu):
    s, goi = _chay_gemini(monkeypatch, phien_cu=phien_cu, phan_hoi=False)
    assert s.state == "failed" and s.completed_at and "kích hoạt" in s.error
    assert goi == ["chao"]


@pytest.mark.parametrize("phien_cu", [True, False])
def test_gemini_dung_tai_khoan_co_phan_hoi_moi_noi_cli(monkeypatch, phien_cu):
    s, goi = _chay_gemini(monkeypatch, phien_cu=phien_cu)
    assert s.state == "success" and s.completed_at
    assert goi == ["chao", "noi"]


def test_chi_co_cookie_google_khong_bao_gemini_thanh_cong(monkeypatch):
    s, goi = _chay_gemini(monkeypatch, phien_cu=False, san_sang=False)
    assert s.state == "failed" and s.completed_at
    assert "Google" in s.error and "Gemini" in s.error
    assert goi == []


def test_khong_noi_duoc_agy_thi_gemini_van_thanh_cong_kem_ly_do(monkeypatch, moi):
    monkeypatch.setattr(agy_login, "HAN_NOI_NGAY_S", 0.5)
    s = _gemini_noi(monkeypatch, _Trang(CB_DUNG.replace("ST123", "KHAC")))
    assert s.state == "success" and not s.lien_ket_callback and "không xong kịp" in s.lien_ket_loi


def test_gemini_chua_dang_nhap_duoc_thi_khong_mo_trang_cap_quyen(monkeypatch, moi):
    s = _gemini_noi(monkeypatch, moi[0], ket_qua_dang_nhap="failed")
    assert s.state == "failed" and not s.lien_ket_callback and not moi[0].routes
