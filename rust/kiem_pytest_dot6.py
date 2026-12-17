"""Chạy tuần tự các lô 40 tệp hoặc nhóm trọng tâm đợt 6; không đổi dịch vụ/Git."""
import argparse
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "rust/bao-cao/dot6/.raw"
FLAGS = ("KIEU_CHAT", "LOI_OPENAI", "CHUAN_HOA_CHAT", "CHON_MODEL", "CHUYEN_TIEP_THUAN")
FOCUSED = [
    "test_dot6_ghi_luong.py",
    "test_rust_chuyen_tiep_thuan.py",
    "test_rust_chon_model.py",
    "test_rust_dot2_hoi_quy.py",
    "test_web2api_combo.py",
    "test_web2api_model.py",
    "test_web2api_giao_thuc_1.py",
    "test_web2api_bien_loi.py",
    "test_web2api_da_phuong_thuc.py",
    "test_web2api_chuyen_tiep_nhi_phan.py",
    "test_web2api_readme.py",
]


def _parse_modes(modes_raw):
    mode_list = [m.strip() for m in modes_raw.split(",") if m.strip()]
    if not mode_list or any(m not in ("off", "shadow", "new") for m in mode_list):
        raise ValueError(f"modes không hợp lệ: {modes_raw!r}")
    return mode_list


def run(kind, timeout, modes="off,shadow,new"):
    mode_list = _parse_modes(modes)
    OUT.mkdir(parents=True, exist_ok=True)
    files = sorted((ROOT / "test").glob("test*.py")) if kind == "all" else [ROOT / "test" / n for n in FOCUSED]
    if kind == "all":
        all_mode = mode_list[0] if len(mode_list) == 1 else ("new" if "new" in mode_list else mode_list[-1])
        jobs = [(f"batch-{i // 40 + 1:02}", all_mode, files[i : i + 40]) for i in range(0, len(files), 40)]
    else:
        jobs = [(m, m, files) for m in mode_list]
    results = []
    for label, mode, batch in jobs:
        env = dict(
            os.environ,
            WEB2API_DATA=str(ROOT / "rust/.tmp" / ("dot6-data-" + label)),
            WEB2API_ADMIN_KEY="rust-dot6-synthetic-admin-key-0123456789",
        )
        env.update({"WEB2API_RUST_" + f: mode for f in FLAGS})
        cmd = [
            sys.executable,
            "-m",
            "pytest",
            *[str(p.relative_to(ROOT)) for p in batch],
            "-q",
            "--tb=short",
            "-p",
            "no:cacheprovider",
            "--basetemp",
            str(ROOT / "rust" / (".pytest-tmp-dot6-" + label)),
        ]
        start = time.monotonic()
        log_path = OUT / ("pytest-" + label + ".log")
        with log_path.open("w", encoding="utf-8") as log:
            child = subprocess.Popen(
                cmd,
                cwd=ROOT,
                env=env,
                stdout=log,
                stderr=subprocess.STDOUT,
                start_new_session=True,
            )
            try:
                code = child.wait(timeout=timeout)
            except subprocess.TimeoutExpired:
                os.killpg(child.pid, signal.SIGKILL)
                child.wait()
                code = "timeout"
        result = {
            "label": label,
            "mode": mode,
            "files": [str(p.relative_to(ROOT)) for p in batch],
            "exit": code,
            "seconds": round(time.monotonic() - start, 2),
            "tail": log_path.read_text(errors="replace")[-6000:],
        }
        results.append(result)
        (OUT / ("pytest-" + kind + ".json")).write_text(
            json.dumps({"selected_files": len(files), "results": results}, ensure_ascii=False, indent=2) + "\n",
            encoding="utf-8",
        )
        print(label, len(batch), code, result["tail"].splitlines()[-1:], flush=True)
    return 0 if len(results) == len(jobs) and all(x["exit"] == 0 for x in results) else 1


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("kind", choices=["focused", "all"])
    parser.add_argument("--timeout", type=int, default=120)
    parser.add_argument("--modes", default="off,shadow,new")
    args = parser.parse_args()
    sys.exit(run(args.kind, args.timeout, args.modes))
