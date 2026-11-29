"""Replay bytes/errors qua bridge và shadow CLI; đo caller thật bằng dữ liệu giả."""
import importlib.util
import json
import logging
import os
from pathlib import Path
import statistics
import sys
import time

ROOT = Path(__file__).resolve().parents[4]
sys.path.insert(0, str(ROOT))
sys.path.insert(0, str(ROOT/'rust'))
# Python recorder treats $utf16 as an ordinary dictionary, unlike the JS codec.
def decode(v):
    if isinstance(v,list): return [decode(x) for x in v]
    if not isinstance(v,dict): return v
    if len(v)==1:
        k,x=next(iter(v.items()))
        if k in ('$num','$float'): return float(x) if x != '-0' else -0.0
        if k=='$int': return int(x)
        if k=='$undefined': return None
        if k=='$bytes': return bytes(x)
        if k=='$tuple': return tuple(decode(x))
        if k=='$set': return set(decode(x))
        if k=='$dict': return {decode(k):decode(v) for k,v in x}
    return {k:decode(x) for k,x in v.items()}
from app import module_ai_thuan as old, rust_module_ai as bridge

EVIDENCE = Path(__file__).with_name('evidence')
assert bridge._nap_rust() is not None, 'native required'
cs = [json.loads(s) for s in (ROOT/'rust/module-ai-rs/cases.jsonl').read_text().split('\n') if s]
class Count(logging.Handler):
    count = 0
    def emit(self, record): self.count += 1
counter = Count(); bridge.log.addHandler(counter)
def result(fn, args, kwargs):
    try: return ('ok', type(v:=fn(*args, **kwargs)), v)
    except Exception as e: return ('error', type(e), e.args)
os.environ[bridge.CO]='shadow'
for c in cs:
    args=list(c['args'])
    while args and args[-1] == {'$undefined': True}: args.pop()
    args=decode(args);kw=decode({k:v for k,v in c.get('kwargs',{}).items() if v != {'$undefined':True}})
    actual = result(getattr(old,c['fn']),args,kw)
    if 'ok' in c:
        assert actual == ('ok', bytes, decode(c['ok']))
    else:
        assert actual[0] == 'error'
        assert type(actual[2][0]) is str
        assert f"{actual[1].__name__}: {actual[2][0]}" == c['error']
    assert result(getattr(bridge,c['fn']), args,kw) == actual
assert counter.count == 0
bridge.log.removeHandler(counter)
os.environ[bridge.CO]='off';os.environ['RUST_ANYTHING_MODE']='shadow'
path=ROOT/'rust/module-ai-rs/shadow/module_ai_thuan_shadow.py'
spec=importlib.util.spec_from_file_location('ai_generated_shadow_check',path)
shadow=importlib.util.module_from_spec(spec);spec.loader.exec_module(shadow)
assert shadow._native is not None
mismatches=[];shadow.on_mismatch(lambda _: mismatches.append(True))
for c in cs:
    args=list(c['args'])
    while args and args[-1] == {'$undefined':True}:args.pop()
    args=decode(args);kw=decode({k:v for k,v in c.get('kwargs',{}).items() if v != {'$undefined':True}})
    if 'error' not in c:getattr(shadow,c['fn'])(*args,**kw)
assert not mismatches and shadow.stats['mismatches'] == 0
output={'adapter_cases':len(cs),'adapter_errors':sum('error' in c for c in cs),
        'adapter_mismatches':counter.count,'generated_shadow_success_cases':shadow.stats['calls'],
        'generated_shadow_mismatches':shadow.stats['mismatches']}
(EVIDENCE/'shadow.json').write_text(json.dumps(output,indent=2)+'\n');print(json.dumps(output),flush=True)
# Native-only vs public bridge (not just CLI): include original pre-refactor expression.
from test.test_rust_module_ai import load_converter
conv=load_converter('chatgpt-web')
bench={}
for name,text,n in [('short','Xin chào 👋',10000),('long','Xin chào 👋 '*800,1000)]:
    def legacy():
        return conv.dong_sse(json.dumps(conv._doi_tuong_chunk('fake','fake-id',1,{'content':text}),ensure_ascii=False))
    functions={'legacy':legacy,'off':lambda:conv.chunk_delta('fake','fake-id',1,text),
               'new':lambda:conv.chunk_delta('fake','fake-id',1,text)}
    ns={}
    for mode,fn in functions.items():
        os.environ[bridge.CO]=mode if mode != 'legacy' else 'off'
        times=[]
        for _ in range(5):
            start=time.perf_counter_ns()
            for _ in range(n): fn()
            times.append((time.perf_counter_ns()-start)/n)
        ns[mode]=round(statistics.median(times))
    bench[name]={'median_ns':ns,'rounds':5,'calls_per_round':n,
                 'new_speedup_vs_legacy':round(ns['legacy']/ns['new'],3),
                 'off_speedup_vs_legacy':round(ns['legacy']/ns['off'],3)}
(EVIDENCE/'bench-callers.json').write_text(json.dumps(bench,indent=2)+'\n');print(json.dumps(bench),flush=True)
