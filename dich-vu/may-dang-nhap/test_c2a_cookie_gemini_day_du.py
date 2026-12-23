# test_c2a_cookie_gemini_day_du.py — GET /v1/gemini-web/{profile}/cookies phải trả ĐỦ bộ cookie, không chỉ 2 cookie.
# Lý do: Google từ ~19/11/2026 đòi đủ header Cookie; chỉ __Secure-1PSID/__Secure-1PSIDTS thì trang /app chuyển sang
# đăng nhập (SNlM0e=false). Bộ lọc 2 cookie cũ làm đường tự động không bao giờ chạy được.
from __future__ import annotations

from pathlib import Path
from unittest.mock import AsyncMock, patch

import pytest

try:
    import pydantic_settings  # noqa: F401
except ImportError:
    pytest.fail("Môi trường thiếu gói pydantic_settings bắt buộc; không được bỏ qua bài kiểm.")
import _gia_goi  # noqa: F401

KHOA_TEST = "khoa-gia-0123456789abcdef-ghi-ro-la-gia"
HEADER_AUTH = {"Authorization": f"Bearer {KHOA_TEST}"}


def _client(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    monkeypatch.setenv("CAPTCHA_SOLVER_API_KEY", KHOA_TEST)
    monkeypatch.setenv("CAPTCHA_SOLVER_DATA_DIR", str(tmp_path))
    monkeypatch.setenv("ACCOUNTS_DB", str(tmp_path / "accounts.db"))
    from fastapi.testclient import TestClient
    from src import main
    return TestClient(main.app), main


def test_xuat_du_bo_cookie_khong_chi_hai_cai(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    client, main = _client(tmp_path, monkeypatch)
    ho_so = [
        {"name": "__Secure-1PSID", "value": "psid"},
        {"name": "__Secure-1PSIDTS", "value": "psidts"},
        {"name": "__Secure-3PSID", "value": "p3"},
        {"name": "SAPISID", "value": "sapi"},
        {"name": "NID", "value": "nid"},
        {"name": "RONG", "value": ""},
    ]
    with patch.object(main.pool, "read_cookies", AsyncMock(return_value=ho_so)):
        res = client.get("/v1/gemini-web/ho-so-thu/cookies", headers=HEADER_AUTH)
    assert res.status_code == 200, res.text
    cookies = res.json()["cookies"]
    assert cookies == {"__Secure-1PSID": "psid", "__Secure-1PSIDTS": "psidts", "__Secure-3PSID": "p3",
                       "SAPISID": "sapi", "NID": "nid"}, "phải đủ mọi cookie có giá trị, bỏ cookie rỗng"


def test_thieu_1psid_van_la_chua_dang_nhap(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    client, main = _client(tmp_path, monkeypatch)
    with patch.object(main.pool, "read_cookies", AsyncMock(return_value=[{"name": "NID", "value": "nid"}])):
        res = client.get("/v1/gemini-web/ho-so-thu/cookies", headers=HEADER_AUTH)
    assert res.status_code == 404
