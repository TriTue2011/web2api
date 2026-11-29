"""Sinh dữ liệu giả cố định; JSONL luôn portable, không lấy dữ liệu runtime."""
import json
import random
from pathlib import Path
r = random.Random(20261129)
rows=[]
def add(fn,*args): rows.append({'fn':fn,'args':args})
texts=['', 'Xin chào 👋', 'a\nb\r\n\t\x00', '"\\/\b\f', '\u2028\u2029', 'é e\u0301 中文', '[DONE]', 'data: injected\n\nevent: test', 'x'*8000]
for text in texts:
 add('dong_sse',text)
 for delta in [{'role':'assistant'},{'content':text},{'tool_calls':[{'index':0,'id':'fake-call','type':'function','function':{'name':'fake_tool','arguments':text}}]},{}]:
  for finish in [None,'stop','tool_calls','length']:
   add('chunk_sse','fake/model','fake-id',1795900000,delta,finish)
 add('ma_hoa_sse',{'error':{'message':text,'type':'fake_error','code':400}})
for obj in [None,True,False,0,-1,[],{},[1,'a',None,True],{'b':1,'a':2},{'n':{'$int':'1'+'0'*100}},1.0,{'$float':'NaN'}, {'$float':'Infinity'}, {'$float':'-Infinity'}, {'s':{'$utf16':[55296]}}, {'$undefined':True}]:
 add('ma_hoa_sse',obj)
for _ in range(400):
 text=''.join(r.choice(texts[:7]) for _ in range(r.randrange(6)))
 add('ma_hoa_sse',{'id':'fake','choices':[{'delta':{'content':text},'index':r.randrange(100)}],'created':r.randrange(-10**8,10**8)})
for x in [None,17,False,{},['fake']]: add('dong_sse',x)
p=Path(__file__).with_name('inputs.jsonl');p.write_text(''.join(json.dumps(row,ensure_ascii=True)+'\n' for row in rows))
print(len(rows),'structured inputs')
