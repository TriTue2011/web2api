"""Hợp đồng sanitizer và bridge: Unicode code point, lỗi và dữ liệu tùy ý."""
import pytest

from app import loi_openai, loi_openai_thuan as thuan


@pytest.mark.parametrize('text,cap,expected', [
    (None, None, ''), ('', None, ''), (0, None, ''),
    ('a\r\n\tb\0\b\x07', 400, 'a b'),
    ('\x1b[31mĐỏ🦀\x1b[0m', 400, 'Đỏ🦀'),
    ('\x1b[31:1mX', 400, '[31:1mX'),
    ('a\u00a0b\u200dc\u2028d\ud800e', 400, 'abcde'),
    ('🦀' * 121, 400, '🦀' * 120 + '…'),
    ('e\u0301' * 61, 400, ('e\u0301' * 60) + '…'),
    ('abc def', -2, 'abc d…'), ('abc', -100, '…'),
    ('abc', 0, '…'), ('abc', True, 'a…'),
    ('abc', 10**100, 'abc'),
])
def test_python_characterization(text, cap, expected):
    assert thuan.lam_sach_thong_diep(text, cap) == expected


def test_body_keeps_code_identity_and_falsy_type():
    code = {'nested': [10**100]}
    body = loi_openai.than_loi(429, 'a\nb', '', code)
    assert body == {'error': {'message': 'a b', 'type': 'rate_limit_error', 'code': code}}
    assert body['error']['code'] is code


@pytest.fixture
def native():
    from app import rust_loi_openai
    module = rust_loi_openai._nap_rust()
    if module is None:
        pytest.skip('Dựng rust/loi-openai-rs để kiểm native')
    return module


def test_new_uses_native(monkeypatch, native):
    monkeypatch.setenv('WEB2API_RUST_LOI_OPENAI', 'new')
    monkeypatch.setattr(thuan, '_lam_sach_thong_diep_python', lambda *a, **kw: pytest.fail('new phải dùng Rust'))
    assert loi_openai.lam_sach_thong_diep('a\nb') == 'a b'


def test_all_unicode_matches_python(native):
    # Mọi code point: đặt dấu cách giữa chúng để không bị token cap che sai khác.
    old = thuan._lam_sach_thong_diep_python
    for start in range(0, 0x110000, 2048):
        text = ' '.join(map(chr, range(start, min(start + 2048, 0x110000))))
        assert native.lam_sach_thong_diep(text, 10000) == old(text, 10000), hex(start)


@pytest.mark.parametrize('mode', ['', 'off', '1', 'NEW'])
def test_off_does_not_load(monkeypatch, mode):
    from app import rust_loi_openai
    monkeypatch.setenv('WEB2API_RUST_LOI_OPENAI', mode)
    monkeypatch.setattr(rust_loi_openai, '_nap_rust', lambda: pytest.fail('off không nạp native'))
    assert loi_openai.than_loi(400, 'x')['error']['message'] == 'x'


@pytest.mark.parametrize('mode', ['new', 'shadow'])
def test_missing_extension_falls_back(monkeypatch, mode):
    from app import rust_loi_openai
    monkeypatch.setenv('WEB2API_RUST_LOI_OPENAI', mode)
    monkeypatch.setattr(rust_loi_openai, '_nap_rust', lambda: None)
    assert loi_openai.nhac_lai('a\nb') == 'a b'
    with pytest.raises(TypeError):
        loi_openai.loai_theo_ma(None)


def test_native_missing_function_falls_back_shadow(monkeypatch):
    # Cung lop L4 dot 3 nhu rust_chuan_hoa_chat: native thieu ham thi shadow giu Python.
    from types import SimpleNamespace
    from app import rust_loi_openai
    monkeypatch.setenv('WEB2API_RUST_LOI_OPENAI', 'shadow')
    monkeypatch.setattr(rust_loi_openai, '_nap_rust', lambda: SimpleNamespace())
    assert loi_openai.nhac_lai('a\nb') == 'a b'


def test_native_missing_function_raises_new(monkeypatch):
    from types import SimpleNamespace
    from app import rust_loi_openai
    monkeypatch.setenv('WEB2API_RUST_LOI_OPENAI', 'new')
    monkeypatch.setattr(rust_loi_openai, '_nap_rust', lambda: SimpleNamespace())
    with pytest.raises(AttributeError):
        loi_openai.nhac_lai('a\nb')


def test_native_objects_and_errors(native):
    class Cap:
        def __index__(self):
            return -2
        def __lt__(self, n):
            return True
    code = object()
    kind = ['kind']
    assert native.lam_sach_thong_diep('abc def', Cap()) == 'abc d…'
    body = native.than_loi(object(), 'a\nb', kind, code)['error']
    assert body['code'] is code and body['type'] is kind
    assert list(body) == ['message', 'type', 'code']
    for fn in (native.lam_sach_thong_diep, native.nhac_lai):
        assert fn('', None) == ''
        with pytest.raises(TypeError):
            fn('abc', None)
        with pytest.raises(TypeError):
            fn('abc', 1.5)
    assert native.loai_theo_ma(400.0) == 'invalid_request_error'
    with pytest.raises(TypeError):
        native.loai_theo_ma([])


def test_shadow_mismatch_and_panic_keep_original(monkeypatch, caplog):
    from types import SimpleNamespace
    from app import rust_loi_openai
    class PanicException(BaseException):
        pass
    def panic(*a):
        raise PanicException('KHONG_LOG')
    monkeypatch.setenv('WEB2API_RUST_LOI_OPENAI', 'shadow')
    monkeypatch.setattr(rust_loi_openai, '_nap_rust', lambda: SimpleNamespace(lam_sach_thong_diep=panic, loai_theo_ma=lambda *a: 'wrong'))
    assert loi_openai.lam_sach_thong_diep('KHONG_LOG') == 'KHONG_LOG'
    with pytest.raises(TypeError):
        loi_openai.loai_theo_ma(None)
    assert len([r for r in caplog.records if r.name == 'web2api.rust_loi_openai']) == 2
    assert 'KHONG_LOG' not in caplog.text


def test_loader_continues_and_checks_unicode(monkeypatch):
    from types import SimpleNamespace
    from app import rust_loi_openai as bridge
    bridge._nap_rust.cache_clear()
    monkeypatch.setattr(bridge, 'EXTENSION_SUFFIXES', ['.broken', '.wrong_unicode', '.good'])
    monkeypatch.setattr(bridge.Path, 'is_file', lambda _: True)
    good = SimpleNamespace(UNICODE_VERSION=bridge.unicodedata.unidata_version, **{
        k: lambda *a: None for k in ('lam_sach_thong_diep', 'nhac_lai', 'loai_theo_ma', 'than_loi')})
    def spec(name, path):
        if str(path).endswith('.broken'):
            raise SystemError('KHONG_LOG')
        return SimpleNamespace(loader=SimpleNamespace(exec_module=lambda _: None), path=path)
    monkeypatch.setattr(bridge.importlib.util, 'spec_from_file_location', spec)
    monkeypatch.setattr(bridge.importlib.util, 'module_from_spec', lambda spec: good if str(spec.path).endswith('.good') else SimpleNamespace(UNICODE_VERSION='0.0'))
    try:
        assert bridge._nap_rust() is good
    finally:
        bridge._nap_rust.cache_clear()


def test_shadow_reporter_does_not_log_inputs(monkeypatch, capsys):
    import importlib.util
    from pathlib import Path
    monkeypatch.setenv('RUST_ANYTHING_MODE', 'old')
    path = Path(__file__).resolve().parents[1] / 'rust/loi-openai-rs/shadow/loi_openai_thuan_shadow.py'
    spec = importlib.util.spec_from_file_location('loi_shadow_report_check', path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    module._default_report({'fn':'KHONG_LOG', 'args':['KHONG_LOG']})
    assert capsys.readouterr().err == '[rust-anything] loi_openai mismatch\n'


@pytest.mark.parametrize('cu', [True, False])
def test_loader_skips_stale_so(monkeypatch, cu):
    # L-stale: .so cu hon nguon Rust thi loader bo qua, lui ve Python.
    from types import SimpleNamespace
    from app import rust_loi_openai as bridge
    bridge._nap_rust.cache_clear()
    monkeypatch.setattr(bridge, 'EXTENSION_SUFFIXES', ['.so'])
    monkeypatch.setattr(bridge.Path, 'is_file', lambda _: True)
    monkeypatch.setattr(bridge, '_so_cu', lambda path, crate, now=None: cu)
    good = SimpleNamespace(UNICODE_VERSION=bridge.unicodedata.unidata_version, **{
        k: lambda *a: None for k in ('lam_sach_thong_diep', 'nhac_lai', 'loai_theo_ma', 'than_loi')})
    monkeypatch.setattr(bridge.importlib.util, 'spec_from_file_location',
                        lambda name, path: SimpleNamespace(loader=SimpleNamespace(exec_module=lambda _: None), path=path))
    monkeypatch.setattr(bridge.importlib.util, 'module_from_spec', lambda spec: good)
    try:
        assert bridge._nap_rust() is (None if cu else good)
    finally:
        bridge._nap_rust.cache_clear()
