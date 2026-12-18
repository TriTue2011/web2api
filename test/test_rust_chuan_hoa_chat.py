"""Hai đường chuẩn hoá thật: byte, trạng thái, fallback và luồng phân mảnh."""
import asyncio
import json
import os
from types import SimpleNamespace
import pytest
from app import chuan_hoa_chat as old, rust_chuan_hoa_chat as bridge, tuyen

@pytest.fixture
def native():
    module = bridge._nap_rust()
    if module is None:
        if 'WEB2API_YEU_CAU_RUST' in os.environ:
            pytest.fail('Phải dựng extension trước khi xác minh chuyển Rust')
        pytest.skip('Dựng rust/chuan-hoa-chat-rs để kiểm native')
    return module

@pytest.mark.parametrize('mode', ['off', '', 'invalid', None])
def test_default_off_never_loads(monkeypatch, mode):
    if mode is None: monkeypatch.delenv('WEB2API_RUST_CHUAN_HOA_CHAT', raising=False)
    else: monkeypatch.setenv('WEB2API_RUST_CHUAN_HOA_CHAT', mode)
    monkeypatch.setattr(bridge, '_nap_rust', lambda: pytest.fail('off tải native'))
    raw=b'not json'
    assert tuyen._chuan_hoa_chat_thuong(raw) is raw

@pytest.mark.parametrize('mode', ['new','shadow'])
def test_missing_native_falls_back(monkeypatch, mode):
    monkeypatch.setenv('WEB2API_RUST_CHUAN_HOA_CHAT',mode)
    monkeypatch.setattr(bridge,'_nap_rust',lambda:None)
    assert tuyen._chuan_hoa_chat_thuong(b'broken') == b'broken'


def test_native_missing_function_falls_back_shadow(monkeypatch):
    # L4 dot 3: native thieu ham thi shadow phai giu ket qua Python, khong nem AttributeError.
    monkeypatch.setenv('WEB2API_RUST_CHUAN_HOA_CHAT', 'shadow')
    monkeypatch.setattr(bridge, '_nap_rust', lambda: SimpleNamespace())
    assert tuyen._chuan_hoa_chat_thuong(b'broken') == b'broken'


def test_native_missing_function_raises_new(monkeypatch):
    # Mode new giu hop dong Rust-only: native thieu ham thi bao loi thay vi lui am tham.
    monkeypatch.setenv('WEB2API_RUST_CHUAN_HOA_CHAT', 'new')
    monkeypatch.setattr(bridge, '_nap_rust', lambda: SimpleNamespace())
    with pytest.raises(AttributeError):
        tuyen._chuan_hoa_chat_thuong(b'broken')


def test_tuyen_khong_import_thua_ham_noi_bo_chuan_hoa_chat():
    # L3 dot 3: _index_hop_le/_co_tool_calls chi dung trong app/chuan_hoa_chat.py
    # (noi dinh nghia); app/tuyen.py khong duoc import thua (dead import).
    assert not hasattr(tuyen, '_index_hop_le')
    assert not hasattr(tuyen, '_co_tool_calls')


def test_new_executes_rust(monkeypatch,native):
    monkeypatch.setenv('WEB2API_RUST_CHUAN_HOA_CHAT','new')
    monkeypatch.setattr(old,'chuan_hoa_chat_thuong',lambda *_:pytest.fail('new gọi Python'))
    raw=b'{"choices":[{"message":{"tool_calls":[1]}}]}'
    assert json.loads(tuyen._chuan_hoa_chat_thuong(raw))['choices'][0]['finish_reason']=='tool_calls'


def test_shadow_isolates_state_and_logs_no_input(monkeypatch,caplog):
    monkeypatch.setenv('WEB2API_RUST_CHUAN_HOA_CHAT','shadow')
    def broken(body,state):
        state.add(666)
        raise RuntimeError('PRIVATE')
    monkeypatch.setattr(bridge,'_nap_rust',lambda:SimpleNamespace(chuan_hoa_khuc_stream=broken))
    state=set()
    body=b'data: {"choices":[{"delta":{"tool_calls":[1]}}]}\n\n'
    assert tuyen._chuan_hoa_khuc_stream(body,state) is body
    assert state=={0}
    assert 'rust_chuan_hoa_chat_lech' in caplog.text and 'PRIVATE' not in caplog.text


def test_state_is_updated_before_serialization_error(native):
    body=b'data: {"choices":[{"delta":{"tool_calls":[1]},"finish_reason":"stop"}],"x":"\\ud800"}\n\n'
    for fn in (old._chuan_hoa_khuc_stream,native.chuan_hoa_khuc_stream):
        state=set()
        with pytest.raises(UnicodeEncodeError): fn(body,state)
        assert state=={0}

@pytest.mark.parametrize('mode',['off','shadow','new'])
def test_every_fragment_boundary_matches_python(monkeypatch,native,mode):
    monkeypatch.setenv('WEB2API_RUST_CHUAN_HOA_CHAT',mode)
    wire=('data: {"choices":[{"index":2,"delta":{"tool_calls":[{"id":"🦀"}]}}]}\r\n\r\n'
          'data: {"choices":[{"index":2,"finish_reason":"stop"}]}\n\n'
          'data: [DONE]\n\npartial').encode()
    expected=(old._chuan_hoa_khuc_stream(wire[:-7],set())+b'partial')
    class Stream:
        closed=0
        def __init__(self,parts): self.parts=iter(parts)
        def __aiter__(self): return self
        async def __anext__(self):
            try: return next(self.parts)
            except StopIteration: raise StopAsyncIteration
        async def aclose(self): self.closed+=1
    async def run(parts):
        stream=Stream(parts)
        result=b''.join([x async for x in tuyen._luong_sse_chuan_hoa(stream,10)])
        assert stream.closed==1
        return result
    for i in range(1,len(wire)):
        assert asyncio.run(run([wire[:i],wire[i:]]))==expected


def test_record_snapshot_observes_stream_state():
    state=[]
    for body in [b'data: {"choices":[{"index":3,"delta":{"tool_calls":[1]}}]}\n\n',
                 b'data: invalid\n\n',
                 b'data: {"choices":[{"index":3,"finish_reason":"stop"}]}\n\n']:
        result=old.chuan_hoa_sse(body,state)
        state=result['state']
        assert state==[3]
    assert b'"finish_reason": "tool_calls"' in result['body']


@pytest.mark.parametrize('cu', [True, False])
def test_loader_skips_stale_so(monkeypatch, cu):
    # L-stale: .so cu hon nguon Rust thi loader bo qua, lui ve Python.
    from types import SimpleNamespace
    bridge._nap_rust.cache_clear()
    monkeypatch.setattr(bridge, 'EXTENSION_SUFFIXES', ['.so'])
    monkeypatch.setattr(bridge.Path, 'is_file', lambda _: True)
    monkeypatch.setattr(bridge, '_so_cu', lambda path, crate, now=None: cu)
    fake = SimpleNamespace(**{n: lambda *a: b'x' for n in
                              ('chuan_hoa_chat_thuong', 'chuan_hoa_khuc_stream', 'chuan_hoa_sse')})
    monkeypatch.setattr(bridge.importlib.util, 'spec_from_file_location',
                        lambda name, path: SimpleNamespace(loader=SimpleNamespace(exec_module=lambda _: None)))
    monkeypatch.setattr(bridge.importlib.util, 'module_from_spec', lambda _: fake)
    try:
        assert bridge._nap_rust() is (None if cu else fake)
    finally:
        bridge._nap_rust.cache_clear()
