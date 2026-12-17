"""Đối chiếu adapter và shadow CLI cho `chuyen_tiep_thuan` trên corpus ghi nhận; không log dữ liệu đầu vào."""
import importlib.util
import json
import logging
import os
from pathlib import Path
import sys

root = Path(__file__).resolve().parent
if str(root.parent) not in sys.path:
    sys.path.insert(0, str(root.parent))

from app import chuyen_tiep_thuan as old, rust_chuyen_tiep_thuan as bridge
from check_shadow import DemLech


def _decode(v):
    """Giải mã đúng codec Python recorder (không giải $utf16 vì recorder coi đó là dict)."""
    if isinstance(v, list):
        return [_decode(x) for x in v]
    if not isinstance(v, dict):
        return v
    if len(v) == 1:
        key, x = next(iter(v.items()))
        if key == "$int":
            return int(x)
        if key == "$float":
            return float(x)
        if key == "$num":
            return {"NaN": float("nan"), "Infinity": float("inf"), "-Infinity": -float("inf"), "-0": -0.0}[x]
        if key == "$undefined":
            return None
        if key == "$tuple":
            return tuple(_decode(x))
        if key == "$set":
            return set(_decode(x))
        if key == "$bytes":
            return bytes(x)
        if key == "$dict":
            return {_decode(k): _decode(val) for k, val in x}
    return {k: _decode(x) for k, x in v.items()}

cases = [
    json.loads(line)
    for line in (root / "chuyen-tiep-thuan-rs/cases.jsonl").read_text(encoding="utf-8").split("\n")
    if line
]
assert bridge._nap_rust() is not None
os.environ["WEB2API_RUST_CHUYEN_TIEP_THUAN"] = "shadow"
logger = logging.getLogger("web2api.rust_chuyen_tiep_thuan")
counter = DemLech()
logger.addHandler(counter)

for case in cases:
    args = list(case["args"])
    while args and args[-1] == {"$undefined": True}:
        args.pop()
    args = _decode(args)
    fn = getattr(old, case["fn"])
    try:
        result, error = fn(*args), None
    except Exception as exc:
        result, error = None, exc
    if "error" in case:
        assert error is not None and f"{type(error).__name__}: {error}" == case["error"]
    elif "ok" in case:
        assert error is None and bridge._cung_ket_qua(result, _decode(case["ok"]))
    try:
        value, native_error = bridge.goi(case["fn"], *args), None
    except Exception as exc:
        value, native_error = None, exc
    if error is not None:
        assert native_error is not None and type(error) is type(native_error)
    else:
        assert native_error is None and bridge._cung_ket_qua(result, value)

logger.removeHandler(counter)
assert counter.count == 0

os.environ["WEB2API_RUST_CHUYEN_TIEP_THUAN"] = "off"
os.environ["RUST_ANYTHING_MODE"] = "shadow"
os.environ.pop("RUST_ANYTHING_UNIT_CHUYEN_TIEP_THUAN", None)
path = root / "chuyen-tiep-thuan-rs/shadow/chuyen_tiep_thuan_shadow.py"
spec = importlib.util.spec_from_file_location("chuyen_tiep_thuan_shadow_check", path)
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
        getattr(shadow, case["fn"])(*_decode(args))

assert not mismatches and shadow.stats["mismatches"] == 0
print(
    json.dumps(
        {
            "adapter_cases": len(cases),
            "adapter_mismatches": counter.count,
            "generated_success_cases": shadow.stats["calls"],
            "generated_mismatches": shadow.stats["mismatches"],
        }
    )
)
