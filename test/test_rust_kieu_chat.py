"""Cờ mặc định tắt, cầu nối và shadow không phản chiếu dữ liệu khách."""
import logging

import pytest

from app import kieu_chat, rust_kieu_chat
from app.loi_openai import LoiOpenAI


@pytest.fixture
def native():
    ham = rust_kieu_chat._nap_rust()
    if ham is None:
        pytest.skip("Dựng rust/kieu-chat-rs để kiểm native")
    return ham


def test_kieu_chat_mac_dinh_khong_nap_rust(monkeypatch):
    monkeypatch.delenv("WEB2API_RUST_KIEU_CHAT", raising=False)
    monkeypatch.setattr(rust_kieu_chat, "_nap_rust", lambda: pytest.fail("Cờ tắt không được nạp Rust"))
    assert kieu_chat.so_nguyen_chat(7, "n") == 7


@pytest.mark.parametrize("mode", ["", "off", "1", "NEW", "gia_tri_la"])
def test_kieu_chat_co_la_tat(monkeypatch, mode):
    monkeypatch.setenv("WEB2API_RUST_KIEU_CHAT", mode)
    monkeypatch.setattr(rust_kieu_chat, "_nap_rust", lambda: pytest.fail("Cờ lạ phải tắt"))
    assert kieu_chat.so_nguyen_chat(7, "n") == 7


@pytest.mark.parametrize("mode", ["shadow", "new"])
def test_kieu_chat_thieu_native_lui_python(monkeypatch, mode):
    monkeypatch.setenv("WEB2API_RUST_KIEU_CHAT", mode)
    monkeypatch.setattr(rust_kieu_chat, "_nap_rust", lambda: None)
    assert kieu_chat.so_nguyen_chat(10**400, "n") == 10**400
    with pytest.raises(LoiOpenAI) as exc:
        kieu_chat.so_nguyen_chat(True, "n")
    assert exc.value.ma == 400 and exc.value.code == "invalid_request"


def test_kieu_chat_new_thuc_su_goi_rust(monkeypatch, native):
    monkeypatch.setenv("WEB2API_RUST_KIEU_CHAT", "new")
    monkeypatch.setattr(kieu_chat, "_so_nguyen_chat_python", lambda *a, **kw: pytest.fail("new phải gọi Rust"))
    assert kieu_chat.so_nguyen_chat(2**100, "số", toi_da=2**101) == 2**100
    with pytest.raises(LoiOpenAI) as e:
        kieu_chat.so_nguyen_chat(False, "số")
    assert e.value.than == {"error": {"message": "«số» phải là số nguyên", "type": "invalid_request_error", "code": "invalid_request"}}


@pytest.mark.parametrize("value,opts", [
    (10**400, {}), (True, {}), (1.0, {}), (None, {}),
    (float("inf"), {}), (float("nan"), {}),
    (0, {"toi_thieu": 1}), (3, {"toi_da": 2}),
    (2, {"toi_thieu": 2, "toi_da": 2}),
    (2, {"toi_thieu": 3, "toi_da": 1}),
    (2, {"toi_thieu": float("nan")}),
    (2, {"toi_da": "3"}),
    ({"$int": "7"}, {}),
])
def test_kieu_chat_native_giu_day_du_hanh_vi(native, value, opts):
    try:
        expected = kieu_chat._so_nguyen_chat_python(value, "trường 🦀\ud800", **opts)
    except Exception as old:
        with pytest.raises(type(old)) as actual:
            native(value, "trường 🦀\ud800", **opts)
        assert rust_kieu_chat._cung_loi(old, actual.value)
    else:
        assert native(value, "trường 🦀\ud800", **opts) is expected


def test_kieu_chat_shadow_khop_ca_loi(monkeypatch, native, caplog):
    monkeypatch.setenv("WEB2API_RUST_KIEU_CHAT", "shadow")
    with caplog.at_level(logging.ERROR, logger="web2api.rust_kieu_chat"):
        assert kieu_chat.so_nguyen_chat(7, "n") == 7
        with pytest.raises(LoiOpenAI):
            kieu_chat.so_nguyen_chat(False, "n")
    assert not [r for r in caplog.records if r.name == 'web2api.rust_kieu_chat']


def test_kieu_chat_shadow_lech_giu_python_khong_log_dau_vao(monkeypatch, caplog):
    monkeypatch.setenv("WEB2API_RUST_KIEU_CHAT", "shadow")
    monkeypatch.setattr(rust_kieu_chat, "_nap_rust", lambda: lambda *a, **kw: 99)
    assert kieu_chat.so_nguyen_chat(7, "NOI_DUNG_KHONG_LOG") == 7
    with pytest.raises(LoiOpenAI):
        kieu_chat.so_nguyen_chat(False, "NOI_DUNG_KHONG_LOG")
    ghi = [r.getMessage() for r in caplog.records if r.name == 'web2api.rust_kieu_chat']
    assert ghi == ["rust_kieu_chat_lech: giữ kết quả Python"] * 2
    assert "NOI_DUNG_KHONG_LOG" not in caplog.text


def test_kieu_chat_int_subclass_giu_doi_tuong(native):
    class So(int):
        pass
    n = So(12)
    assert native(n, "n", toi_thieu=12, toi_da=12) is n


def test_kieu_chat_shadow_sinh_khong_log_du_lieu(monkeypatch, capsys):
    import importlib.util
    from pathlib import Path
    monkeypatch.setenv("WEB2API_RUST_KIEU_CHAT", "off")
    monkeypatch.setenv("RUST_ANYTHING_MODE", "old")
    path = Path(__file__).resolve().parents[1] / "rust/kieu-chat-rs/shadow/kieu_chat_shadow.py"
    spec = importlib.util.spec_from_file_location("shadow_kiem_reporter", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    capsys.readouterr()
    module._default_report({"fn": "NOI_DUNG_KHONG_LOG", "args": ["NOI_DUNG_KHONG_LOG"],
                            "expected": "NOI_DUNG_KHONG_LOG", "actual": "NOI_DUNG_KHONG_LOG"})
    output = capsys.readouterr().err
    assert output == "[rust-anything] kieu_chat mismatch\n"


@pytest.mark.parametrize('error', [RuntimeError, SystemError])
def test_load_error_tries_next_suffix(monkeypatch, error):
    from types import SimpleNamespace
    rust_kieu_chat._nap_rust.cache_clear()
    monkeypatch.setattr(rust_kieu_chat, 'EXTENSION_SUFFIXES', ['.bad.so', '.good.so'])
    monkeypatch.setattr(rust_kieu_chat.Path, 'is_file', lambda _: True)
    good = SimpleNamespace(so_nguyen_chat=lambda *a, **kw: 7)
    calls = []
    def spec(name, path):
        calls.append(path)
        if str(path).endswith('.bad.so'):
            raise error('không được log nội dung')
        return SimpleNamespace(loader=SimpleNamespace(exec_module=lambda _: None))
    monkeypatch.setattr(rust_kieu_chat.importlib.util, 'spec_from_file_location', spec)
    monkeypatch.setattr(rust_kieu_chat.importlib.util, 'module_from_spec', lambda _: good)
    try:
        assert rust_kieu_chat._nap_rust() is good.so_nguyen_chat
        assert len(calls) == 2
    finally:
        rust_kieu_chat._nap_rust.cache_clear()


def test_shadow_eq_error_keeps_python(monkeypatch):
    class So(int):
        def __eq__(self, other):
            raise RuntimeError('eq')
    n = So(5)
    monkeypatch.setenv('WEB2API_RUST_KIEU_CHAT', 'shadow')
    monkeypatch.setattr(rust_kieu_chat, '_nap_rust', lambda: lambda *a, **kw: So(5))
    assert kieu_chat.so_nguyen_chat(n, 'n') is n


def test_shadow_native_panic_keeps_python(monkeypatch):
    class PanicException(BaseException):
        pass
    def panic(*a, **kw):
        raise PanicException('panic')
    monkeypatch.setenv('WEB2API_RUST_KIEU_CHAT', 'shadow')
    monkeypatch.setattr(rust_kieu_chat, '_nap_rust', lambda: panic)
    assert kieu_chat.so_nguyen_chat(7, 'n') == 7


def test_shadow_eq_truthiness_error_keeps_python(monkeypatch):
    class KhongBool:
        def __bool__(self):
            raise RuntimeError('bool')
    class So(int):
        def __eq__(self, other):
            return KhongBool()
    n = So(5)
    monkeypatch.setenv('WEB2API_RUST_KIEU_CHAT', 'shadow')
    monkeypatch.setattr(rust_kieu_chat, '_nap_rust', lambda: lambda *a, **kw: So(5))
    assert kieu_chat.so_nguyen_chat(n, 'n') is n


@pytest.mark.parametrize("a,b,expected", [
    # L1 dot 3: set/frozenset phai so theo kieu phan tu, khong theo == tho.
    ({1}, {True}, False),
    (frozenset({1}), frozenset({True}), False),
    ({1, 2}, {True, 2}, False),
    ({"s": {1}}, {"s": {True}}, False),
    ({1, 2}, {2, 1}, True),
    (frozenset({1, 2}), frozenset({2, 1}), True),
    ({1}, {1}, True),
    # L1 dot 3: -0.0 khac 0.0.
    (-0.0, 0.0, False),
    (0.0, 0.0, True),
    (-0.0, -0.0, True),
    ((-0.0,), (0.0,), False),
    ({"x": -0.0}, {"x": 0.0}, False),
    # Hoi quy: cac truong hop dung truoc day van dung.
    ([1, 2], [1, 2], True),
    ({"a": 1}, {"a": 1}, True),
    (True, 1, False),
    ([1], (1,), False),
])
def test_cung_gia_tri_phan_biet_kieu_phan_tu_va_dau_0(a, b, expected):
    assert rust_kieu_chat._cung_gia_tri(a, b) is expected


def test_so_cu_tuong_lai(tmp_path):
    # B7 (ham dung chung cho ca 4 loader): mtime trong tuong lai thi khong dang tin.
    import os
    import time
    tuong_lai = tmp_path / '_native.so'
    tuong_lai.write_bytes(b'x')
    os.utime(tuong_lai, (time.time() + 3600, time.time() + 3600))
    assert rust_kieu_chat._so_cu(tuong_lai, 'kieu-chat-rs') is True
    cu = tmp_path / '_native_cu.so'
    cu.write_bytes(b'x')
    os.utime(cu, (1000.0, 1000.0))
    assert rust_kieu_chat._so_cu(cu, 'kieu-chat-rs') is True
    moi = tmp_path / '_native_moi.so'
    moi.write_bytes(b'x')
    assert rust_kieu_chat._so_cu(moi, 'kieu-chat-rs') is False


def test_so_cu_nguon_tuong_lai(monkeypatch, tmp_path):
    # B7: nguon co mtime trong tuong lai thi khong the chung minh .so moi.
    import time
    monkeypatch.setattr(rust_kieu_chat, '_nguon_moi_nhat', lambda crate: time.time() + 3600)
    moi = tmp_path / '_native.so'
    moi.write_bytes(b'x')
    assert rust_kieu_chat._so_cu(moi, 'kieu-chat-rs') is True


def test_so_cu_thieu_nguon_so_tuong_lai(monkeypatch, tmp_path):
    # M1 (sua1): thieu nguon (khong doc duoc Cargo.toml/src) thi guard B7 phai
    # kiem rieng mtime .so — .so o tuong lai van phai bi coi la cu.
    import os
    monkeypatch.setattr(rust_kieu_chat, '_nguon_moi_nhat', lambda crate: None)
    now = 1_700_000_000.0
    tuong_lai = tmp_path / '_native.so'
    tuong_lai.write_bytes(b'x')
    os.utime(tuong_lai, (now + 3600, now + 3600))
    assert rust_kieu_chat._so_cu(tuong_lai, 'kieu-chat-rs', now=now) is True


def test_so_cu_thieu_build_rs_so_tuong_lai(monkeypatch, tmp_path):
    # M1 (sua1): thieu build.rs cung lam _nguon_moi_nhat tra None (OSError khi
    # stat) — cung duong di nhu thieu nguon, .so o tuong lai van phai la cu.
    import os
    monkeypatch.setattr(rust_kieu_chat, '_nguon_moi_nhat', lambda crate: None)
    now = 1_700_000_001.0
    tuong_lai = tmp_path / '_native.so'
    tuong_lai.write_bytes(b'x')
    os.utime(tuong_lai, (now + 3600, now + 3600))
    assert rust_kieu_chat._so_cu(tuong_lai, 'kieu-chat-rs', now=now) is True


def test_so_cu_thieu_nguon_so_binh_thuong(monkeypatch, tmp_path):
    # M1 (sua1): giu chinh sach cu khi thieu nguon VA .so binh thuong — tin .so.
    import os
    monkeypatch.setattr(rust_kieu_chat, '_nguon_moi_nhat', lambda crate: None)
    now = 1_700_000_000.0
    tep = tmp_path / '_native.so'
    tep.write_bytes(b'x')
    os.utime(tep, (now, now))
    assert rust_kieu_chat._so_cu(tep, 'kieu-chat-rs', now=now) is False


@pytest.mark.parametrize('chenh, ky_vong', [(5.0, False), (6.0, True)])
def test_so_cu_thieu_nguon_bien_5_giay(monkeypatch, tmp_path, chenh, ky_vong):
    # M1 (sua1): bien dung sai 5 giay khi thieu nguon — dung 5 giay thi tin .so,
    # vuot 5 giay thi .so khong dang tin.
    import os
    monkeypatch.setattr(rust_kieu_chat, '_nguon_moi_nhat', lambda crate: None)
    now = 1_700_000_000.0
    tep = tmp_path / '_native.so'
    tep.write_bytes(b'x')
    os.utime(tep, (now + chenh, now + chenh))
    assert rust_kieu_chat._so_cu(tep, 'kieu-chat-rs', now=now) is ky_vong


def test_so_cu_thieu_so_nguon_tuong_lai(monkeypatch, tmp_path):
    # M1 (sua1): giu guard nguon tuong lai khi stat .so that bai.
    now = 1_700_000_000.0
    monkeypatch.setattr(rust_kieu_chat, '_nguon_moi_nhat', lambda crate: now + 3600)
    assert rust_kieu_chat._so_cu(tmp_path / 'khong-co.so', 'kieu-chat-rs', now=now) is True


def test_so_cu_thieu_so_nguon_binh_thuong(monkeypatch, tmp_path):
    # M1 (sua1): stat .so that bai, nguon binh thuong thi khong ket luan .so cu.
    now = 1_700_000_000.0
    monkeypatch.setattr(rust_kieu_chat, '_nguon_moi_nhat', lambda crate: now - 100)
    assert rust_kieu_chat._so_cu(tmp_path / 'khong-co.so', 'kieu-chat-rs', now=now) is False


@pytest.mark.parametrize('cu', [True, False])
def test_loader_skips_stale_so(monkeypatch, cu):
    # L-stale: .so cu hon nguon Rust thi loader bo qua, lui ve Python.
    from types import SimpleNamespace
    rust_kieu_chat._nap_rust.cache_clear()
    monkeypatch.setattr(rust_kieu_chat, 'EXTENSION_SUFFIXES', ['.so'])
    monkeypatch.setattr(rust_kieu_chat.Path, 'is_file', lambda _: True)
    monkeypatch.setattr(rust_kieu_chat, '_so_cu', lambda path, crate, now=None: cu)
    good = SimpleNamespace(so_nguyen_chat=lambda *a, **kw: 7)
    monkeypatch.setattr(rust_kieu_chat.importlib.util, 'spec_from_file_location',
                        lambda name, path: SimpleNamespace(loader=SimpleNamespace(exec_module=lambda _: None)))
    monkeypatch.setattr(rust_kieu_chat.importlib.util, 'module_from_spec', lambda _: good)
    try:
        assert rust_kieu_chat._nap_rust() is (None if cu else good.so_nguyen_chat)
    finally:
        rust_kieu_chat._nap_rust.cache_clear()
