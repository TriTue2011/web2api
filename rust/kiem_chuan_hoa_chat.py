"""Tái lập fuzz, đo caller và kiểm linkage, chỉ dùng dữ liệu giả."""
import json
import os
from pathlib import Path
import random
import statistics
import subprocess
import sys
import time
from app import chuan_hoa_chat as old, rust_chuan_hoa_chat as bridge, tuyen

OUT=Path(__file__).resolve().parent/'bao-cao/dot3/.raw'
OUT.mkdir(parents=True,exist_ok=True)
native=bridge._nap_rust()
assert native is not None
rng=random.Random(20261129)
count=0
for _ in range(3000):
    choices=[]
    for i in range(rng.randrange(5)):
        choice={'index':rng.choice([0,1,2,-1,10**80,True,1.0,[],{},'0']),
                'finish_reason':rng.choice(['stop','length','content_filter',None,[],{},'tool_calls'])}
        choice[rng.choice(['message','delta'])]={'tool_calls':rng.choice([[],[1],None,False]),'content':'Tiếng Việt 🦀 e\u0301'}
        choices.append(choice)
    raw=json.dumps({'choices':choices,'n':10**100,'float':-0.0},ensure_ascii=False).encode()
    assert old.chuan_hoa_chat_thuong(raw)==native.chuan_hoa_chat_thuong(raw)
    state={rng.randrange(3)}; a=set(state); b=set(state)
    event=rng.choice([b' \tdata: ',b'data:',b'event: x\r\ndata: '])+raw+rng.choice([b'\r\n\r\n',b' \t\r\n\n',b'\n\n'])
    assert old._chuan_hoa_khuc_stream(event,a)==native.chuan_hoa_khuc_stream(event,b) and a==b
    count+=2
(OUT/'fuzz.json').write_text(json.dumps({'seed':20261129,'cases':count,'mismatches':0})+'\n')

samples={'chat':b'{"choices":[{"message":{"tool_calls":[1]},"finish_reason":"stop"}]}',
         'sse':b'data: {"choices":[{"index":0,"delta":{"tool_calls":[1]},"finish_reason":"stop"}]}\n\n',
         'passthrough':b'not json'}
rows=[]
for name,raw in samples.items():
    data={}
    for mode in ('off','new'):
        os.environ['WEB2API_RUST_CHUAN_HOA_CHAT']=mode
        fn=(lambda:tuyen._chuan_hoa_khuc_stream(raw,set())) if name=='sse' else (lambda:tuyen._chuan_hoa_chat_thuong(raw))
        fn(); times=[]
        for _ in range(3):
            start=time.perf_counter_ns()
            for i in range(10000): fn()
            times.append((time.perf_counter_ns()-start)/10000)
        data[mode]=statistics.median(times)
    rows.append({'sample':name,'off_ns':data['off'],'new_ns':data['new'],'speedup':data['off']/data['new']})
(OUT/'bench-callers.json').write_text(json.dumps(rows,indent=2)+'\n')

entries=[]
for p in sorted(Path('rust').glob('*-rs/python/*/_native*.so')):
    result=subprocess.run(['readelf','-d',str(p)],capture_output=True,text=True)
    assert result.returncode==0 and not any('NEEDED' in s and 'libpython' in s for s in result.stdout.splitlines())
    symbols=subprocess.run(['nm','-u',str(p)],capture_output=True,text=True)
    assert symbols.returncode==0 and 'Py_InitializeEx' not in symbols.stdout
    entries.append({'path':str(p),'exit':result.returncode,'needed':[s.strip() for s in result.stdout.splitlines() if 'NEEDED' in s], 'auto_initialize_symbol':False})
env={k:v for k,v in os.environ.items() if k not in ('LD_LIBRARY_PATH','LIBRARY_PATH')}
child=subprocess.run([sys.executable,'-c',"from app.rust_chuan_hoa_chat import _nap_rust; n=_nap_rust(); assert n is not None; assert n.chuan_hoa_chat_thuong(b'{}') == b'{}'; print('native load without libpython path: OK')"],env=env,capture_output=True,text=True)
assert child.returncode==0
(OUT/'linkage.json').write_text(json.dumps({'extensions':entries,'subprocess_exit':child.returncode,'stdout':child.stdout},indent=2)+'\n')
print(json.dumps({'fuzz_cases':count,'mismatches':0,'bench_callers':rows,'extensions_checked':len(entries),'native_subprocess_exit':child.returncode}))
