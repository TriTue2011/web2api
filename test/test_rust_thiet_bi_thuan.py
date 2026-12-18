"""Hồi quy điều phối cờ của phần thuần thiết bị."""
import os
from types import SimpleNamespace

import pytest

from app import rust_thiet_bi_thuan as adapter


CO = "WEB2API_RUST_THIET_BI_THUAN"


def test_dot7_co_tat_khong_nap_extension(monkeypatch):
    monkeypatch.delenv(CO, raising=False)

    def khong_duoc_nap():
        pytest.fail("Cờ mặc định không nạp extension")

    monkeypatch.setattr(adapter, "_nap_rust", khong_duoc_nap)
    assert adapter.goi("ma_bo_loc", ["moi", "a", "moi"]) == ["a", "moi"]


def test_dot7_thieu_extension_lui_python(monkeypatch):
    monkeypatch.setenv(CO, "new")
    monkeypatch.setattr(adapter, "_nap_rust", lambda: None)
    assert adapter.goi("dong_sse", "{}") == "data: {}\n\n"


def test_dot7_shadow_giu_ban_goc_va_chi_log_ma(monkeypatch, caplog):
    monkeypatch.setenv(CO, "shadow")
    monkeypatch.setattr(adapter, "_nap_rust", lambda: SimpleNamespace(dong_sse=lambda s: s))
    noi_dung = '{"gia_tri":"mã mới"}'
    assert adapter.goi("dong_sse", noi_dung) == f"data: {noi_dung}\n\n"
    assert [r.getMessage() for r in caplog.records] == ["rust_thiet_bi_thuan_lech"]


def test_dot7_chuoi_ngoai_mien_utf8_lui_python(monkeypatch, caplog):
    def khong_ma_hoa(ly_do):
        ly_do.encode("utf-8")

    monkeypatch.setenv(CO, "new")
    monkeypatch.setattr(adapter, "_nap_rust", lambda: SimpleNamespace(ly_do_qua_dai=khong_ma_hoa))
    assert adapter.goi("ly_do_qua_dai", "\ud800" * 501) is True
    assert not caplog.records


@pytest.mark.skipif(os.environ.get(CO) not in {"new", "shadow"}, reason="Cần cờ Rust đợt 7")
def test_dot7_che_do_bat_nap_extension_that():
    module = adapter._nap_rust()
    assert module is not None
    assert module.ma_bo_loc(["😀", "a", "😀"]) == ["a", "😀"]
    assert module.ma_su_kien_hop_le("moi:ma-ui_1.0") is True
    assert module.dong_sse("{}") == "data: {}\n\n"
    assert module.rui_ro_hop_le("doc", ["doc"]) is True
    assert module.ly_do_qua_dai("😀" * 501) is True
