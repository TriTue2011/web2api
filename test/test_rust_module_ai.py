"""SSE module AI: bytes thật, native thật, fallback và module Git; dữ liệu giả."""
import importlib.util
import json
import logging
import os
import sys
import types
from pathlib import Path

import pytest
from app import module_ai_thuan as old, rust_module_ai as bridge

ROOT = Path(__file__).resolve().parents[1]


@pytest.fixture
def native():
    native = bridge._nap_rust()
    if native is None:
        if os.environ.get('WEB2API_TEST_RUST_MODULE_AI_REQUIRED') == '1':
            pytest.fail('required native not built')
        pytest.skip('build rust/module-ai-rs to test native')
    return native


def outcome(fn, *args):
    try:
        return ('ok', type(value := fn(*args)), value)
    except Exception as e:
        return ('error', type(e), e.args)


@pytest.mark.parametrize('obj', [
    {}, [], None, True, False, 0, -10, 10**100, 1.0, -0.0,
    float('nan'), float('inf'), -float('inf'),
    {'z': 'Xin chào 👋\n\x00\u2028', 'a': [{'content': 'é e\u0301'}]},
    {'tool_calls': [{'function': {'name': 'fake', 'arguments': '{"n":1}'}}]},
    {'s': '\ud800'}, {'x': (1, 2)}, {1: 'number', None: 'none'}, {'x': {1, 2}},
])
def test_recorded_oracle(native, obj):
    assert outcome(native.ma_hoa_sse, obj) == outcome(old.ma_hoa_sse, obj)
    assert outcome(native.chunk_sse, 'fake/model', 'fake-id', 1, obj, None) == outcome(
        old.chunk_sse, 'fake/model', 'fake-id', 1, obj, None)


@pytest.mark.parametrize('value', ['', 'Xin chào\n👋', None, 123, False, [], '\ud800'])
def test_framing(native, value):
    assert outcome(native.dong_sse, value) == outcome(old.dong_sse, value)


def test_cycle_and_depth(native):
    cycle = {}; cycle['self'] = cycle
    assert outcome(native.ma_hoa_sse, cycle) == outcome(old.ma_hoa_sse, cycle)
    nested = []
    for _ in range(100): nested = [nested]
    assert native.ma_hoa_sse(nested) == old.ma_hoa_sse(nested)


def test_subclasses_and_format(native):
    class Number(int):
        def __str__(self): return 'wrong'
    class Text(str):
        def __format__(self, fmt): return 'formatted'
    for obj in [Number(17), {'x': Number(17)}, Text('string')]:
        assert native.ma_hoa_sse(obj) == old.ma_hoa_sse(obj)
    assert native.dong_sse(Text('string')) == old.dong_sse(Text('string'))


@pytest.mark.parametrize('mode', ['', 'off', '1', 'NEW', 'unknown'])
def test_off_never_loads(monkeypatch, mode):
    monkeypatch.setenv(bridge.CO, mode)
    monkeypatch.setattr(bridge, '_nap_rust', lambda: pytest.fail('must stay Python'))
    assert bridge.chunk_sse('fake', 'fake-id', 1, {'content': 'x'}) == old.chunk_sse(
        'fake', 'fake-id', 1, {'content': 'x'})


@pytest.mark.parametrize('mode', ['new', 'shadow'])
def test_missing_native(monkeypatch, mode):
    monkeypatch.setenv(bridge.CO, mode)
    monkeypatch.setattr(bridge, '_nap_rust', lambda: None)
    assert bridge.ma_hoa_sse({'content': 'fake'}) == old.ma_hoa_sse({'content': 'fake'})


@pytest.mark.parametrize('mode', ['new', 'shadow'])
@pytest.mark.parametrize('failure', ['raise', 'wrong', 'panic'])
def test_native_failure_keeps_python(monkeypatch, caplog, mode, failure):
    class Panic(BaseException): pass
    def failing(*args):
        if failure == 'raise': raise RuntimeError('fake-sensitive-data')
        if failure == 'panic': raise Panic('fake-sensitive-data')
        return 'wrong' if mode == 'new' else b'wrong'
    monkeypatch.setenv(bridge.CO, mode)
    monkeypatch.setattr(bridge, '_nap_rust', lambda: types.SimpleNamespace(ma_hoa_sse=failing))
    with caplog.at_level(logging.WARNING, logger=bridge.log.name):
        assert bridge.ma_hoa_sse({'x': 'fake-sensitive-data'}) == old.ma_hoa_sse({'x': 'fake-sensitive-data'})
    assert 'fake-sensitive-data' not in caplog.text
    assert 'rust_module_ai_' in caplog.text


def test_shadow_original_exception(monkeypatch, native, caplog):
    monkeypatch.setenv(bridge.CO, 'shadow')
    assert outcome(bridge.ma_hoa_sse, {'x': {1}}) == outcome(old.ma_hoa_sse, {'x': {1}})
    assert 'rust_module_ai_lech' not in caplog.text


def test_shadow_error_compare_uses_headers(monkeypatch, caplog):
    # L1 module AI: hai loi cung type + cung args nhung khac headers phai log lech.
    class LoiCoThuocTinh(ValueError):
        def __init__(self, message, headers=None):
            super().__init__(message)
            self.headers = headers

    def goc_nem(obj):
        raise LoiCoThuocTinh('khong ma hoa duoc', headers={'x': 'python'})

    def native_nem(obj):
        raise LoiCoThuocTinh('khong ma hoa duoc', headers={'x': 'native'})

    monkeypatch.setenv(bridge.CO, 'shadow')
    monkeypatch.setattr(bridge, '_nap_rust',
                        lambda: types.SimpleNamespace(ma_hoa_sse=native_nem))
    monkeypatch.setattr(old, 'ma_hoa_sse', goc_nem)
    with caplog.at_level(logging.ERROR, logger=bridge.log.name):
        with pytest.raises(LoiCoThuocTinh):
            bridge.ma_hoa_sse({'x': 'fake'})
    assert 'rust_module_ai_lech' in caplog.text


def test_new_native_without_python_json(monkeypatch, native):
    expected = b'data: {"z": "Xin ch\xc3\xa0o", "a": [null, true, 1]}\n\n'
    monkeypatch.setenv(bridge.CO, 'new')
    monkeypatch.setattr(old.json, 'dumps', lambda *a, **kw: pytest.fail('native must encode'))
    assert bridge.ma_hoa_sse({'z': 'Xin chào', 'a': [None, True, 1]}) == expected
    assert bridge.chunk_sse('fake', 'fake-id', 1, {'content':'x'}).startswith(b'data: {"id": ')


def load_converter(module):
    folder = ROOT / 'modules' / module
    name = '_rust_ai_test_' + module.replace('-', '_')
    pkg = types.ModuleType(name); pkg.__path__ = [str(folder)]
    sys.modules[name] = pkg
    spec = importlib.util.spec_from_file_location(name + '.converter', folder / 'converter.py')
    result = importlib.util.module_from_spec(spec); spec.loader.exec_module(result)
    return result


@pytest.mark.parametrize('module', ['chatgpt-web','gemini-web','claude-web','grok-web','muse2api'])
def test_each_module_uses_native(monkeypatch, native, module):
    if module == 'muse2api':
        from modules.muse2api import module as conv
        call = lambda: conv._sse({'content': 'Xin chào'})
    else:
        conv = load_converter(module)
        if module == 'claude-web': call = lambda: conv.chunk_sse('fake','fake-id',1,{'content':'Xin chào'})
        elif module == 'grok-web': call = lambda: conv._khuc_sse({'content':'Xin chào'})
        else: call = lambda: conv.chunk_delta('fake','fake-id',1,'Xin chào')
    monkeypatch.setenv(bridge.CO, 'off'); expected = call()
    monkeypatch.setenv(bridge.CO, 'new')
    monkeypatch.setattr(old.json,'dumps',lambda *a,**k: pytest.fail('must reach Rust'))
    assert call() == expected


@pytest.mark.parametrize('module', ['chatgpt-web','gemini-web','claude-web','grok-web','muse2api'])
def test_git_module_on_old_core(monkeypatch, module):
    import builtins
    original = builtins.__import__
    def no_bridge(name, *a, **k):
        if name == 'app.rust_module_ai': raise ImportError('old core')
        return original(name, *a, **k)
    monkeypatch.setattr(builtins, '__import__', no_bridge)
    if module == 'muse2api':
        # module.py dung import tuong doi nen phai nap moi qua goi, khong dung
        # load_converter. Dung importlib.import_module (from-import se lay
        # attribute cu tren goi cha thay vi nap moi) roi tra lai module cu.
        key = 'modules.muse2api.module'
        parent = sys.modules.get('modules.muse2api')
        old_module = sys.modules.pop(key, None)
        try:
            conv = importlib.import_module(key)
            assert conv._rust_sse is None
            value = conv._sse({'content': 'x'})
        finally:
            sys.modules.pop(key, None)
            if parent is not None:
                if old_module is not None:
                    sys.modules[key] = old_module
                    setattr(parent, 'module', old_module)
                elif hasattr(parent, 'module'):
                    delattr(parent, 'module')
        assert value.startswith(b'data: ') and value.endswith(b'\n\n')
        return
    conv = load_converter(module)
    if module == 'claude-web': value = conv.chunk_sse('fake','fake-id',1,{'content':'x'})
    elif module == 'grok-web': value = conv._khuc_sse({'content':'x'})
    else: value = conv.chunk_delta('fake','fake-id',1,'x')
    assert value.startswith(b'data: ') and value.endswith(b'\n\n')


@pytest.mark.parametrize('error', [SystemError, RuntimeError, type('NativePanic', (BaseException,), {})])
@pytest.mark.parametrize('stage', ['spec', 'exec'])
def test_loader_continues_after_bad_candidate(monkeypatch, error, stage):
    bridge._nap_rust.cache_clear()
    calls=[]
    exec_calls=[]
    monkeypatch.setattr(bridge, 'EXTENSION_SUFFIXES', ['.bad', '.good'])
    monkeypatch.setattr(bridge.Path, 'is_file', lambda _: True)
    class Loader:
        def __init__(self, suffix):
            self.suffix = suffix
        def exec_module(self, module):
            # Ghi lai de khang dinh test that su chay qua exec_module o .bad.
            exec_calls.append(self.suffix)
            if stage == 'exec' and self.suffix == '.bad':
                raise error('fake-sensitive')
    def spec(name, path):
        calls.append(path.suffix)
        if stage == 'spec' and path.suffix == '.bad': raise error('fake-sensitive')
        return types.SimpleNamespace(loader=Loader(path.suffix))
    monkeypatch.setattr(bridge.importlib.util, 'spec_from_file_location', spec)
    fake = types.SimpleNamespace(**{n: lambda *a: b'x' for n in ['ma_hoa_sse','chunk_sse','dong_sse']})
    monkeypatch.setattr(bridge.importlib.util, 'module_from_spec', lambda _: fake)
    try: assert bridge._nap_rust() is fake
    finally: bridge._nap_rust.cache_clear()
    assert calls == ['.bad','.good']
    assert exec_calls == (['.good'] if stage == 'spec' else ['.bad', '.good'])


def test_nguon_moi_nhat_va_so_cu(tmp_path):
    # L-stale: mtime moi nhat cua nguon Rust that, va _so_cu phan biet .so cu/moi.
    nguon_moi = bridge._nguon_moi_nhat()
    assert nguon_moi is not None
    lib = ROOT / 'rust/module-ai-rs/src/lib.rs'
    assert nguon_moi >= lib.stat().st_mtime
    cu = tmp_path / '_native.so'
    cu.write_bytes(b'x')
    os.utime(cu, (1000.0, 1000.0))
    assert bridge._so_cu(cu) is True
    moi = tmp_path / '_native2.so'
    moi.write_bytes(b'x')
    assert bridge._so_cu(moi) is False


@pytest.mark.parametrize('cu', [True, False])
def test_loader_skips_stale_so(monkeypatch, cu):
    # L-stale: .so cu hon nguon Rust thi loader bo qua, lui ve Python.
    bridge._nap_rust.cache_clear()
    monkeypatch.setattr(bridge, 'EXTENSION_SUFFIXES', ['.so'])
    monkeypatch.setattr(bridge.Path, 'is_file', lambda _: True)
    monkeypatch.setattr(bridge, '_so_cu', lambda path: cu)
    class Loader:
        def exec_module(self, module): pass
    monkeypatch.setattr(bridge.importlib.util, 'spec_from_file_location',
                        lambda name, path: types.SimpleNamespace(loader=Loader()))
    fake = types.SimpleNamespace(**{n: lambda *a: b'x' for n in ['ma_hoa_sse', 'chunk_sse', 'dong_sse']})
    monkeypatch.setattr(bridge.importlib.util, 'module_from_spec', lambda _: fake)
    try:
        assert bridge._nap_rust() is (None if cu else fake)
    finally:
        bridge._nap_rust.cache_clear()


def test_generated_reporter_does_not_log_payload(capsys, monkeypatch):
    monkeypatch.setenv('RUST_ANYTHING_MODE', 'old')
    path = ROOT/'rust/module-ai-rs/shadow/module_ai_thuan_shadow.py'
    spec = importlib.util.spec_from_file_location('_ai_generated_reporter', path)
    module = importlib.util.module_from_spec(spec); spec.loader.exec_module(module)
    module._default_report({'fn':'fake','args':['fake-sensitive'],'expected':'fake-sensitive'})
    assert capsys.readouterr().err == 'rust_module_ai_shadow_lech\n'


def test_unicode_scalar_encoding(native):
    # Check every Unicode scalar; surrogates intentionally retain Python's error path.
    for start in range(0, 0x110000, 2048):
        text = ''.join(chr(n) for n in range(start, min(start+2048, 0x110000))
                       if not 0xD800 <= n <= 0xDFFF)
        obj = {'z': text, 'control': '\x00\b\t\n\f\r\x1f'}
        assert native.ma_hoa_sse(obj) == old.ma_hoa_sse(obj), hex(start)


def test_so_cu_tuong_lai_bi_bo_qua(tmp_path):
    # B7: .so co mtime trong tuong lai (dong ho lech / touch -d tuong lai)
    # thi bang chung mtime khong dang tin -> coi nhu cu, bo qua.
    import time
    tuong_lai = tmp_path / '_native.so'
    tuong_lai.write_bytes(b'x')
    os.utime(tuong_lai, (time.time() + 3600, time.time() + 3600))
    assert bridge._so_cu(tuong_lai) is True
    # Trong dung sai 5 giay thi van chap nhan (lech nho / do phan giai).
    gan = tmp_path / '_native2.so'
    gan.write_bytes(b'x')
    os.utime(gan, (time.time() + 2, time.time() + 2))
    assert bridge._so_cu(gan) is False
