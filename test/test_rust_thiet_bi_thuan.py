"""Hồi quy điều phối cờ của phần thuần thiết bị."""
import logging
import os
from types import SimpleNamespace

import pytest

from app import rust_thiet_bi_thuan as adapter
from app import thiet_bi_thuan
from app.rust_kieu_chat import _cung_gia_tri


CO = "WEB2API_RUST_THIET_BI_THUAN"
_LOGGER = "web2api.rust_thiet_bi_thuan"


def boc_native(module, *, so_voi_python=None):
    """Bọc 5 hàm cầu nối để ghi nhận lượt gọi, ngoại lệ và độ lệch với Python."""
    da_goi = []
    loi = []
    lech = []

    def tao_ham(ten_ham):
        ham_goc = getattr(module, ten_ham)

        def ham(*args):
            da_goi.append(ten_ham)
            try:
                ket_qua = ham_goc(*args)
            except BaseException as exc:
                loi.append((ten_ham, exc))
                raise
            if so_voi_python is not None:
                mong_doi = so_voi_python[ten_ham](*args)
                if not _cung_gia_tri(ket_qua, mong_doi):
                    lech.append((ten_ham, ket_qua, mong_doi))
            return ket_qua

        return ham

    spy = SimpleNamespace(**{ten_ham: tao_ham(ten_ham) for ten_ham in adapter._HAM})
    return spy, da_goi, loi, lech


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
    assert [r.getMessage() for r in caplog.records if r.name == _LOGGER] == ["rust_thiet_bi_thuan_lech"]


def test_dot7_chuoi_ngoai_mien_utf8_lui_python(monkeypatch, caplog):
    def khong_ma_hoa(ly_do):
        ly_do.encode("utf-8")

    monkeypatch.setenv(CO, "new")
    monkeypatch.setattr(adapter, "_nap_rust", lambda: SimpleNamespace(ly_do_qua_dai=khong_ma_hoa))
    assert adapter.goi("ly_do_qua_dai", "\ud800" * 501) is True
    assert not [r for r in caplog.records if r.name == _LOGGER]


@pytest.mark.skipif(
    os.environ.get(CO, "").strip().lower() not in {"new", "shadow"},
    reason="Cần cờ Rust đợt 7",
)
def test_dot7_che_do_bat_nap_extension_that(monkeypatch, caplog):
    che_do = os.environ.get(CO, "").strip().lower()
    module = adapter._nap_rust()
    assert module is not None
    ban_py = {ten: getattr(thiet_bi_thuan, ten) for ten in adapter._HAM}
    spy, da_goi, loi, lech = boc_native(module, so_voi_python=ban_py)
    monkeypatch.setattr(adapter, "_nap_rust", lambda: spy)
    if che_do == "new":
        for ten in adapter._HAM:
            monkeypatch.setattr(
                thiet_bi_thuan,
                ten,
                lambda *_a, t=ten: pytest.fail(f"new rơi về Python: {t}"),
            )

    caplog.clear()
    with caplog.at_level(logging.WARNING, logger=_LOGGER):
        assert adapter.goi("ma_bo_loc", ["😀", "a", "😀"]) == ["a", "😀"]
        assert adapter.goi("ma_su_kien_hop_le", "moi:ma-ui_1.0") is True
        assert adapter.goi("dong_sse", "{}") == "data: {}\n\n"
        assert adapter.goi("rui_ro_hop_le", "doc", ["doc"]) is True
        assert adapter.goi("ly_do_qua_dai", "😀" * 501) is True

    assert set(da_goi) == set(adapter._HAM)
    assert not loi
    assert not lech
    assert [r.getMessage() for r in caplog.records if r.name == _LOGGER] == []


@pytest.mark.parametrize("che_do", ("shadow", "new"))
def test_dot7_bat_loi_va_lech_native_tren_dau_vao_hop_le(monkeypatch, caplog, che_do):
    monkeypatch.setenv(CO, che_do)
    ban_py = {ten: getattr(thiet_bi_thuan, ten) for ten in adapter._HAM}

    # Nhánh khớp trên đầu vào hợp lệ qua adapter.goi.
    spy_khop, da_goi, loi, lech = boc_native(SimpleNamespace(**ban_py), so_voi_python=ban_py)
    monkeypatch.setattr(adapter, "_nap_rust", lambda: spy_khop)
    if che_do == "new":
        for ten in adapter._HAM:
            monkeypatch.setattr(
                thiet_bi_thuan,
                ten,
                lambda *_a, t=ten: pytest.fail(f"new rơi về Python: {t}"),
            )
    caplog.clear()
    with caplog.at_level(logging.WARNING, logger=_LOGGER):
        assert adapter.goi("ma_bo_loc", ["b", "a", "b"]) == ["a", "b"]
        assert adapter.goi("ma_su_kien_hop_le", "moi:ma-ui_1.0") is True
        assert adapter.goi("dong_sse", "{}") == "data: {}\n\n"
        assert adapter.goi("rui_ro_hop_le", "doc", ["doc"]) is True
        assert adapter.goi("ly_do_qua_dai", "a" * 501) is True
    assert set(da_goi) == set(adapter._HAM)
    assert not loi
    assert not lech
    assert [r.getMessage() for r in caplog.records if r.name == _LOGGER] == []

    # Khôi phục Python thật để kiểm chứng cơ chế bắt lỗi native và fallback.
    for ten, ham in ban_py.items():
        monkeypatch.setattr(thiet_bi_thuan, ten, ham)

    def dong_sse_loi(_):
        raise RuntimeError("loi-native")

    loi_ns = SimpleNamespace(**{**ban_py, "dong_sse": dong_sse_loi})
    spy_loi, _, loi_bat, _ = boc_native(loi_ns)
    monkeypatch.setattr(adapter, "_nap_rust", lambda: spy_loi)
    caplog.clear()
    with caplog.at_level(logging.WARNING, logger=_LOGGER):
        assert adapter.goi("dong_sse", "{}") == "data: {}\n\n"
    assert len(loi_bat) == 1 and loi_bat[0][0] == "dong_sse"
    assert "rust_thiet_bi_thuan_loi" in [r.getMessage() for r in caplog.records if r.name == _LOGGER]

    # Nhánh phát hiện lệch kết quả trên đầu vào hợp lệ.
    lech_ns = SimpleNamespace(**{**ban_py, "ma_su_kien_hop_le": lambda _ma: False})
    spy_lech, _, _, lech_bat = boc_native(lech_ns, so_voi_python=ban_py)
    monkeypatch.setattr(adapter, "_nap_rust", lambda: spy_lech)
    caplog.clear()
    with caplog.at_level(logging.WARNING, logger=_LOGGER):
        kq = adapter.goi("ma_su_kien_hop_le", "ok")
    assert lech_bat == [("ma_su_kien_hop_le", False, True)]
    if che_do == "shadow":
        assert kq is True
        assert "rust_thiet_bi_thuan_lech" in [r.getMessage() for r in caplog.records if r.name == _LOGGER]
    else:
        assert kq is False
