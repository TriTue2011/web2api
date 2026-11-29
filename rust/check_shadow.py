"""Replay recording qua adapter thật và shadow sinh bởi rust-anything; chỉ in số đếm."""
import importlib.util
import json
import logging
import os
from pathlib import Path

from app import kieu_chat, rust_kieu_chat

ROOT = Path(__file__).resolve().parent


def decode(v):
    if isinstance(v, list):
        return [decode(x) for x in v]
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
            return tuple(decode(x))
        if key == "$set":
            return set(decode(x))
        if key == "$bytes":
            return bytes(x)
        if key == "$dict":
            return {decode(k): decode(v) for k, v in x}
        if key == "$utf16":
            return b"".join(n.to_bytes(2, "little") for n in x).decode("utf-16-le", "surrogatepass")
    return {k: decode(x) for k, x in v.items()}


class DemLech(logging.Handler):
    count = 0

    def emit(self, record):
        self.count += 1


def main():
    assert rust_kieu_chat._nap_rust() is not None, "Chưa có native; chạy build trước"
    cases = [json.loads(s) for s in (ROOT / "kieu-chat-rs/cases.jsonl").read_text().split("\n") if s]
    os.environ["WEB2API_RUST_KIEU_CHAT"] = "shadow"
    dem = DemLech()
    logger = logging.getLogger("web2api.rust_kieu_chat")
    logger.addHandler(dem)
    old = kieu_chat._so_nguyen_chat_python
    for case in cases:
        args = decode(case["args"])
        kw = decode(case.get("kwargs", {}))
        try:
            expected = old(*args, **kw)
        except Exception as e:
            try:
                kieu_chat.so_nguyen_chat(*args, **kw)
            except Exception as actual:
                assert rust_kieu_chat._cung_loi(e, actual)
            else:
                raise AssertionError("Shadow không trả lỗi gốc")
        else:
            assert kieu_chat.so_nguyen_chat(*args, **kw) == expected
    logger.removeHandler(dem)
    assert dem.count == 0, "Adapter shadow có mismatch"
    # Shadow sinh sẵn gọi module nguồn, nên tắt cờ adapter để tránh chạy lồng nhau.
    os.environ["WEB2API_RUST_KIEU_CHAT"] = "off"
    os.environ["RUST_ANYTHING_MODE"] = "shadow"
    os.environ.pop("RUST_ANYTHING_UNIT_KIEU_CHAT", None)
    path = ROOT / "kieu-chat-rs/shadow/kieu_chat_shadow.py"
    spec = importlib.util.spec_from_file_location("kieu_chat_shadow", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    assert module._native is not None
    mismatch = []
    module.on_mismatch(lambda _: mismatch.append(True))
    for case in cases:
        if "error" not in case:
            module.so_nguyen_chat(*decode(case["args"]), **decode(case.get("kwargs", {})))
    assert not mismatch and module.stats["mismatches"] == 0
    print(json.dumps({"adapter_cases": len(cases), "adapter_mismatches": dem.count,
                      "generated_shadow_success_cases": module.stats["calls"],
                      "generated_shadow_mismatches": module.stats["mismatches"]}))


if __name__ == "__main__":
    main()
