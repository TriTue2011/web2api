# test_c2a_bu_tu_kho.py — trang đăng nhập bằng danh tính KHÁC Google không được bù mật khẩu, TOTP từ kho Google.
#
# Đo thật 25/12/2026: đăng nhập Meta AI gửi mật khẩu và TOTP trống (cố ý, để Meta gửi mã về email), máy đăng nhập tra kho
# theo email, trúng bản ghi Google cùng địa chỉ, rồi gõ mã TOTP Google vào ô mã của Meta: «Mã không chính xác».
from __future__ import annotations

from unittest.mock import AsyncMock, patch

import sys
from unittest.mock import MagicMock

import pytest

sys.modules.setdefault("pyotp", MagicMock())  # môi trường test có thể thiếu gói này; ảnh chạy thật có
import _gia_goi  # noqa: F401  (dữ liệu tạm + mô-đun giả; xem _gia_goi.py)
from src import main

BAN_GHI_GOOGLE = {"email": "nguoi.gia@example.com", "password": "mat-khau-gia", "totp_secret": "JBSWY3DPEHPK3PXP"}


class _Req:
    def __init__(self, **kv):
        self.profile = kv.get("profile", "")
        self.email = kv.get("email", "")
        self.password = kv.get("password", "")
        self.totp_secret = kv.get("totp_secret", "")


def test_bu_tu_kho_khi_duoc_phep():
    with patch.object(main, "resolve_account", return_value=BAN_GHI_GOOGLE):
        assert main.bu_credential(_Req(profile="google-nguoi-g", email="nguoi.gia@example.com")) == (
            "nguoi.gia@example.com", "mat-khau-gia", "JBSWY3DPEHPK3PXP")


def test_khong_bu_khi_danh_tinh_khac():
    with patch.object(main, "resolve_account", return_value=BAN_GHI_GOOGLE) as tra:
        assert main.bu_credential(_Req(profile="muse-nguoi-gia", email="nguoi.gia@example.com"), tu_kho=False) == (
            "nguoi.gia@example.com", "", "")
    tra.assert_not_called()


KHOA_TEST = "khoa-gia-0123456789abcdef-ghi-ro-la-gia"


@pytest.mark.parametrize("duong,mo_dun,ham", [
    ("/v1/meta-ai/onboard", "src.meta_ai_login", "start_meta_ai_login"),
    ("/v1/muse-web/onboard", "src.muse_web_login", "start_muse_web_login"),
])
def test_meta_muse_khong_nhan_bi_mat_google(duong, mo_dun, ham, tmp_path, monkeypatch):
    monkeypatch.setenv("CAPTCHA_SOLVER_API_KEY", KHOA_TEST)
    monkeypatch.setenv("CAPTCHA_SOLVER_DATA_DIR", str(tmp_path))
    monkeypatch.setenv("ACCOUNTS_DB", str(tmp_path / "accounts.db"))
    from fastapi.testclient import TestClient

    phien = AsyncMock()
    phien.return_value.to_dict = lambda: {"state": "starting"}
    with patch.object(main, "resolve_account", return_value=BAN_GHI_GOOGLE), patch(f"{mo_dun}.{ham}", phien):
        r = TestClient(main.app).post(duong, json={"profile": "muse-nguoi-gia", "email": "nguoi.gia@example.com"},
                                      headers={"Authorization": f"Bearer {KHOA_TEST}"})
    assert r.status_code == 200, r.text
    kw = phien.call_args.kwargs
    assert kw["password"] == "" and kw["totp_secret"] == "", "không được mượn mật khẩu/TOTP Google"


@pytest.mark.parametrize("cach,phai_bu", [("google", True), ("email", False), ("", False)])
def test_grok_chi_bu_bi_mat_google_khi_noi_ro_qua_google(cach, phai_bu, tmp_path, monkeypatch):
    # Soát 26/12: «method» rỗng (giá trị mặc định) từng được coi là qua Google ⇒ mật khẩu Google có thể bị gõ vào form email x.ai.
    monkeypatch.setenv("CAPTCHA_SOLVER_API_KEY", KHOA_TEST)
    monkeypatch.setenv("CAPTCHA_SOLVER_DATA_DIR", str(tmp_path))
    monkeypatch.setenv("ACCOUNTS_DB", str(tmp_path / "accounts.db"))
    from fastapi.testclient import TestClient

    phien = AsyncMock()
    phien.return_value.to_dict = lambda: {"state": "starting"}
    with patch.object(main, "resolve_account", return_value=BAN_GHI_GOOGLE), \
            patch("src.grok_web_login.start_grok_web_login", phien), patch.object(main, "save_account") as ghi:
        r = TestClient(main.app).post("/v1/grok-web/onboard", json={
            "profile": "grok-nguoi-gia", "email": "nguoi.gia@example.com", "password": "mat-khau-x-gia", "method": cach},
            headers={"Authorization": f"Bearer {KHOA_TEST}"})
    assert r.status_code == 200, r.text
    assert (phien.call_args.kwargs["totp_secret"] == BAN_GHI_GOOGLE["totp_secret"]) == phai_bu
    assert ghi.called == phai_bu, "mật khẩu không qua Google không được ghi đè bản ghi Google"


@pytest.mark.parametrize("duong,than", [
    ("/v1/accounts/saved", {}),
    ("/v1/grok-web/onboard", {"profile": "grok-nguoi-gia", "method": "google"}),
])
def test_gui_moi_mat_khau_thi_giu_ma_hai_lop_va_nhan(tmp_path, monkeypatch, duong, than):
    from fastapi.testclient import TestClient
    from src import accounts_db
    monkeypatch.setenv("CAPTCHA_SOLVER_API_KEY", KHOA_TEST)
    monkeypatch.setenv("CAPTCHA_SOLVER_DATA_DIR", str(tmp_path))
    monkeypatch.setattr(accounts_db, "_DB_PATH", str(tmp_path / "accounts.db"))
    accounts_db.init_db()
    accounts_db.save_account(BAN_GHI_GOOGLE["email"], "mat-khau-cu", BAN_GHI_GOOGLE["totp_secret"], "nhan-gia", "google")
    phien = AsyncMock()
    phien.return_value.to_dict = lambda: {"state": "starting"}
    with patch("src.grok_web_login.start_grok_web_login", phien):
        r = TestClient(main.app).post(duong, json={**than, "email": BAN_GHI_GOOGLE["email"], "password": "mat-khau-moi"},
                                      headers={"Authorization": f"Bearer {KHOA_TEST}"})
    assert r.status_code == 200, r.text
    con = accounts_db.get_account(BAN_GHI_GOOGLE["email"], "google")
    assert (con["password"], con["totp_secret"], con["label"]) == ("mat-khau-moi", BAN_GHI_GOOGLE["totp_secret"], "nhan-gia")
