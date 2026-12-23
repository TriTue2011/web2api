# NGUỒN: web2api (mã nội bộ, không thuộc nguồn c2a)
"""Mã chỉ lấy từ thư đúng tên miền, tới sau mốc, và là số đứng riêng."""
from datetime import datetime, timezone

import test_nv231_phien_da_dang_nhap  # noqa: F401  (dựng gói giả trước khi nạp mã nguồn)
from src import gmail_ma

TU = datetime(2026, 12, 23, 9, 0, tzinfo=timezone.utc).timestamp()


def _thu(tieu_de, gui, luc="2026-12-23T09:01:00Z", tom=""):
    return (f"<entry><title>{tieu_de}</title><summary>{tom}</summary><issued>{luc}</issued>"
            f"<author><name>x</name><email>{gui}</email></author></entry>")


def _tim(*thu):
    return gmail_ma.tim_ma('<feed><title>Gmail</title>' + "".join(thu) + "</feed>", ["nha.example.com"], TU)


def test_lay_ma_thu_moi_nhat_cua_dung_nha():
    assert _tim(_thu("123456 is your code", "no-reply@mail.nha.example.com"),
                _thu("Your code", "no-reply@nha.example.com", "2026-12-23T09:02:00Z", "Enter 654 321 to continue")) == "654321"


def test_bo_thu_la_thu_cu_va_so_khong_phai_ma():
    assert _tim(_thu("111111", "x@nha.example.com.ke-gian.example.org"), _thu("222222", "x@gianha.example.com"),
                _thu("333333", "x@nha.example.com", "2026-12-23T08:59:00Z"), _thu("Hoá đơn 1234567890", "x@nha.example.com"),
                _thu("Xem nha.example.com/444444", "x@nha.example.com"), _thu("Không có mã", "x@nha.example.com")) is None
