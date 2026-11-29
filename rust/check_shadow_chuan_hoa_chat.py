"""Đối chiếu adapter và shadow CLI trên corpus thật; không log dữ liệu đầu vào."""
import importlib.util
import json
import logging
import os
from pathlib import Path

from app import chuan_hoa_chat as old, rust_chuan_hoa_chat as bridge
from check_shadow import decode, DemLech

root=Path(__file__).resolve().parent
cases=[json.loads(line) for line in (root/'chuan-hoa-chat-rs/cases.jsonl').read_text().split('\n') if line]
assert bridge._nap_rust() is not None
os.environ['WEB2API_RUST_CHUAN_HOA_CHAT']='shadow'
logger=logging.getLogger('web2api.rust_chuan_hoa_chat'); counter=DemLech();logger.addHandler(counter)

def adapter_chat(noi_dung):
    return bridge.goi('chuan_hoa_chat_thuong',noi_dung)

def adapter_sse(su_kien,chi_so):
    state=set(chi_so)
    body=bridge.goi('chuan_hoa_khuc_stream',su_kien,state)
    return {'body':body,'state':sorted(state)}

adapters={'chuan_hoa_chat_thuong':adapter_chat,'chuan_hoa_sse':adapter_sse}
for case in cases:
    args=list(case['args'])
    while args and args[-1]=={'$undefined':True}:args.pop()
    args=decode(args)
    fn=getattr(old,case['fn'])
    try: result,error=fn(*args),None
    except Exception as exc: result,error=None,exc
    try: value,native_error=adapters[case['fn']](*args),None
    except Exception as exc: value,native_error=None,exc
    if error is not None:
        assert native_error is not None and type(error) is type(native_error)
        # Missing argument errors name the wrapper; direct native matching is proved by diff/gate.
    else:
        assert native_error is None and bridge._cung_gia_tri(result,value)
logger.removeHandler(counter)
assert counter.count==0
os.environ['RUST_ANYTHING_MODE']='shadow'
os.environ.pop('RUST_ANYTHING_UNIT_CHUAN_HOA_CHAT',None)
path=root/'chuan-hoa-chat-rs/shadow/chuan_hoa_chat_shadow.py'
spec=importlib.util.spec_from_file_location('chat_shadow_check',path); shadow=importlib.util.module_from_spec(spec);spec.loader.exec_module(shadow)
assert shadow._native is not None
mismatches=[];shadow.on_mismatch(lambda _:mismatches.append(True))
for case in cases:
    if 'error' not in case:
        getattr(shadow,case['fn'])(*decode(case['args']))
assert not mismatches and shadow.stats['mismatches']==0
print(json.dumps({'adapter_cases':len(cases),'adapter_mismatches':counter.count,
 'generated_success_cases':shadow.stats['calls'],'generated_mismatches':shadow.stats['mismatches']}))
