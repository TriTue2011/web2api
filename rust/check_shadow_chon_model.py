"""Đối chiếu adapter và shadow CLI cho `chon_model` trên corpus ghi nhận; không log dữ liệu đầu vào."""
import importlib.util
import json
import logging
import os
from pathlib import Path
import sys

root = Path(__file__).resolve().parent
if str(root.parent) not in sys.path:
    sys.path.insert(0, str(root.parent))

from app import chon_model as old, rust_chon_model as bridge
from check_shadow import DemLech, decode

cases = [json.loads(line) for line in (root / "chon-model-rs/cases.jsonl").read_text(encoding="utf-8").split("\n") if line]
assert bridge._nap_rust() is not None
os.environ["WEB2API_RUST_CHON_MODEL"] = "shadow"
logger = logging.getLogger("web2api.rust_chon_model")
counter = DemLech()
logger.addHandler(counter)

for case in cases:
    args = list(case["args"])
    while args and args[-1] == {"$undefined": True}:
        args.pop()
    args = decode(args)
    fn = getattr(old, case["fn"])
    try:
        result, error = fn(*args), None
    except Exception as exc:
        result, error = None, exc
    try:
        value, native_error = bridge.goi(case["fn"], *args), None
    except Exception as exc:
        value, native_error = None, exc
    if error is not None:
        assert native_error is not None and type(error) is type(native_error)
    else:
        assert native_error is None and bridge._cung_gia_tri(result, value)

logger.removeHandler(counter)
assert counter.count == 0

os.environ["WEB2API_RUST_CHON_MODEL"] = "off"
os.environ["RUST_ANYTHING_MODE"] = "shadow"
os.environ.pop("RUST_ANYTHING_UNIT_CHON_MODEL", None)
path = root / "chon-model-rs/shadow/chon_model_shadow.py"
spec = importlib.util.spec_from_file_location("chon_model_shadow_check", path)
shadow = importlib.util.module_from_spec(spec)
spec.loader.exec_module(shadow)
assert shadow._native is not None

mismatches = []
shadow.on_mismatch(lambda _: mismatches.append(True))
for case in cases:
    if "error" not in case:
        args = list(case["args"])
        while args and args[-1] == {"$undefined": True}:
            args.pop()
        getattr(shadow, case["fn"])(*decode(args))

assert not mismatches and shadow.stats["mismatches"] == 0
print(json.dumps({
    "adapter_cases": len(cases),
    "adapter_mismatches": counter.count,
    "generated_success_cases": shadow.stats["calls"],
    "generated_mismatches": shadow.stats["mismatches"],
}))
