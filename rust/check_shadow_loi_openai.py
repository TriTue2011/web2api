"""Replay corpus qua adapter và drop-in CLI; chỉ xuất số đếm."""
import importlib.util
import json
import logging
import os
from pathlib import Path

from app import loi_openai_thuan as unit, rust_loi_openai as bridge
from check_shadow import decode, DemLech

root = Path(__file__).resolve().parent
assert bridge._nap_rust() is not None, 'Cần native thật'
cases = [json.loads(s) for s in (root/'loi-openai-rs/cases.jsonl').read_text().split("\n") if s]
os.environ['WEB2API_RUST_LOI_OPENAI'] = 'shadow'
dem = DemLech()
logger = logging.getLogger('web2api.rust_loi_openai')
logger.addHandler(dem)
def arguments(case):
    args = list(case['args'])
    while args and args[-1] == {'$undefined': True}:
        args.pop()
    return decode(args), decode({k: v for k, v in case.get('kwargs', {}).items()
                                 if v != {'$undefined': True}})

for c in cases:
    args, kwargs = arguments(c)
    old = getattr(unit, c['fn'])
    os.environ['WEB2API_RUST_LOI_OPENAI'] = 'off'
    try:
        expected = old(*args, **kwargs)
    except Exception as error:
        os.environ['WEB2API_RUST_LOI_OPENAI'] = 'shadow'
        try:
            getattr(unit, c['fn'])(*args, **kwargs)
        except Exception as actual:
            assert bridge._cung_loi(error, actual)
        else:
            raise AssertionError('Cần lỗi gốc')
    else:
        os.environ['WEB2API_RUST_LOI_OPENAI'] = 'shadow'
        assert getattr(unit, c['fn'])(*args, **kwargs) == expected
logger.removeHandler(dem)
assert dem.count == 0
os.environ['WEB2API_RUST_LOI_OPENAI'] = 'off'
os.environ['RUST_ANYTHING_MODE'] = 'shadow'
os.environ.pop('RUST_ANYTHING_UNIT_LOI_OPENAI_THUAN', None)
path = root/'loi-openai-rs/shadow/loi_openai_thuan_shadow.py'
spec = importlib.util.spec_from_file_location('loi_openai_shadow_check', path)
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)
assert module._native is not None
mismatches = []
module.on_mismatch(lambda _: mismatches.append(True))
for c in cases:
    args, kwargs = arguments(c)
    if 'error' not in c:
        getattr(module, c['fn'])(*args, **kwargs)
assert not mismatches and module.stats['mismatches'] == 0
print(json.dumps({'adapter_cases':len(cases), 'adapter_mismatches':dem.count,
                  'generated_success_cases':module.stats['calls'], 'generated_mismatches':module.stats['mismatches']}))
