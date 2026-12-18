"""Ca hồi quy các phát hiện agy đợt 2, giữ Python ở shadow."""
import os
from types import SimpleNamespace
import pytest
from app import rust_kieu_chat as kc, rust_loi_openai as loi

class PanicException(BaseException):
    pass

@pytest.mark.parametrize('bridge', [kc, loi])
@pytest.mark.parametrize('where', ['stat', 'init'])
def test_loader_falls_back_on_panic_and_stat(monkeypatch, bridge, where):
    bridge._nap_rust.cache_clear()
    def fail(*a):
        raise PanicException('PRIVATE') if where == 'init' else PermissionError('PRIVATE')
    monkeypatch.setattr(bridge, 'EXTENSION_SUFFIXES', ['.bad'])
    monkeypatch.setattr(bridge.Path, 'is_file', fail if where == 'stat' else lambda _: True)
    monkeypatch.setattr(bridge.importlib.util, 'spec_from_file_location', fail)
    try:
        assert bridge._nap_rust() is None
    finally:
        bridge._nap_rust.cache_clear()

@pytest.mark.parametrize('bridge', [kc, loi])
def test_shadow_keeps_original_error_when_header_equality_bool_raises(monkeypatch, bridge):
    class Bad:
        def __eq__(self, other): return self
        def __bool__(self): raise RuntimeError('bool error')
    def fail(*a, **kw):
        exc = ValueError('original'); exc.headers = Bad(); raise exc
    monkeypatch.setattr(bridge, '_nap_rust', lambda: fail if bridge is kc else SimpleNamespace(fn=fail))
    with pytest.raises(ValueError, match='original'):
        if bridge is kc: bridge.goi('shadow', fail, None, 'x', None, None)
        else: bridge.goi('shadow', 'fn', fail)

@pytest.mark.parametrize('value', [{'error': {'code': 1}}, {'error': {'code': 1.0}}, {'error': {'z': 0, 'code': True}}])
def test_shadow_detects_nested_type_and_order(monkeypatch, caplog, value):
    monkeypatch.setattr(loi, '_nap_rust', lambda: SimpleNamespace(fn=lambda: value))
    original = {'error': {'code': True, **({'z': 0} if 'z' in value['error'] else {})}}
    assert loi.goi('shadow','fn',lambda: original) is original
    assert 'rust_loi_openai_lech' in caplog.text

@pytest.mark.parametrize('forged', [False, True])
def test_str_subclass_cannot_override_encode(forged):
    native = loi._nap_rust()
    if native is None:
        if 'WEB2API_YEU_CAU_RUST' in os.environ:
            pytest.fail('Cần dựng extension để xác minh hồi quy')
        pytest.skip('Dựng rust/loi-openai-rs để kiểm native')
    class Text(str):
        def __str__(self): return self
        def encode(self, *a):
            if forged: return 'HACKED'.encode('utf-32-le')
            raise RuntimeError('encode boom')
    from app.loi_openai_thuan import _lam_sach_thong_diep_python
    text = Text('hello')
    assert native.lam_sach_thong_diep(text) == _lam_sach_thong_diep_python(text) == 'hello'


def test_evidence_normalization_is_scoped_and_has_path_boundaries():
    import importlib.util
    from pathlib import Path
    path=Path(__file__).resolve().parents[1]/'rust/chuan_hoa_bang_chung.py'
    spec=importlib.util.spec_from_file_location('evidence_normalizer',path)
    module=importlib.util.module_from_spec(spec);spec.loader.exec_module(module)
    assert module.normalize('/workspace/x /workspace-agy /workspace /workspace.json', [('/workspace','.')])==('./x /workspace-agy . ..json')
    with pytest.raises(ValueError): module.publish([path.parent/'bao-cao/dot1/KIEM-AGY.md'])
