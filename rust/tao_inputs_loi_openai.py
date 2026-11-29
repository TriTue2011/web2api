"""Đầu vào giả cho record; chạy từ gốc kho, không đọc dữ liệu dịch vụ."""
import json
from pathlib import Path

out = []
def add(fn, args, **kw):
    out.append({'fn': fn, 'args': args, **({'kwargs': kw} if kw else {})})

texts = [None, '', False, 0, 7, [], {}, ['x'], {'x': 1},
         'Tiếng Việt 🦀 e\u0301', 'a\r\n\tb\0\b\x07',
         '\x1b[31mĐỏ\x1b[0m', '\x1b[mX', '\x1b[;mX', '\x1b[31:1mX',
         '\x1b[12\x1b[31mX', 'a\u00a0b\u200dc\u2028d\ud800e',
         '🦀'*119, '🦀'*120, '🦀'*121, 'A'*5000, 'từ '*200]
# Ranh giới mọi dải isprintable: bao gồm unassigned, surrogate, private use.
for i in range(0x110000):
    if i == 0 or chr(i).isprintable() != chr(i-1).isprintable():
        texts.append('a'+chr(i)+'b')
for text in texts:
    add('lam_sach_thong_diep', [text])
    add('nhac_lai', [text])
for text in texts[:22]:
    for cap in [-1000, -2, -1, 0, 1, 119, 120, 121, 400, True, None, 1.5, '2', {'$int':'1'+'0'*100}]:
        add('lam_sach_thong_diep', [text, cap])
        add('nhac_lai', [text, cap])
for ma in [-1, 0, 399, 400, 401, 403, 404, 409, 413, 422, 429, 499, 500, 503,
           True, 400.0, {'$int':'1'+'0'*100}, None, '400', [], {}]:
    add('loai_theo_ma', [ma])
    for loai, code in [(None, None), ('', 0), ('custom', False), ({'x':1}, {'nest':[7]})]:
        add('than_loi', [ma, 'a\n\x1b[31m🦀', loai, code])
path=Path('rust/loi-openai-rs/inputs.jsonl')
def encode(v):
    if isinstance(v, str) and any(0xD800 <= ord(c) <= 0xDFFF for c in v):
        b = v.encode('utf-16-le', 'surrogatepass')
        return {'$utf16': [int.from_bytes(b[i:i+2], 'little') for i in range(0, len(b), 2)]}
    if isinstance(v, list):
        return [encode(x) for x in v]
    if isinstance(v, dict):
        return {k: encode(x) for k, x in v.items()}
    return v
path.write_text(''.join(json.dumps(encode(x), ensure_ascii=True)+'\n' for x in out))
print(len(out), 'custom inputs')
