"""Chuẩn hóa chỉ evidence của AI-1; raw ignored, không sửa corpus hay fingerprint."""
from pathlib import Path
import hashlib
import sys
import shutil
ROOT = Path(__file__).resolve().parents[4]
REPORT = ROOT/'rust/bao-cao/module-ai'
_ra = shutil.which('rust-anything')
node_parts = Path(_ra).resolve().parts if _ra is not None else ()
node_prefix = str(Path(*node_parts[:node_parts.index('node_modules')+1])) if 'node_modules' in node_parts else ''
_ocr = shutil.which('ocr')
system_bin = str(Path(_ocr).parent) if _ocr is not None else ''
for folder in [REPORT, ROOT/'rust/module-ai-rs']:
    for p in folder.rglob('*'):
        if not p.is_file() or '.raw' in p.parts or '__pycache__' in p.parts:
            continue
        if p.suffix not in {'.json','.log','.md','.jsonl'} or p.name == 'rust-anything.json':
            continue
        text=p.read_text()
        replacements=[pair for pair in [(str(ROOT),'.'),(str(Path(sys.executable).resolve().parents[1]),'<python-runtime>'),
                      (str(Path.home()/'.claude'),'<claude-config>'),(str(Path.home()/'.codex'),'<codex-config>'),
                      (node_prefix,'<node-modules>'),(system_bin,'<system-bin>')] if pair[0]]
        clean=text
        for before,after in replacements:clean=clean.replace(before,after)
        if clean != text:
            raw=REPORT/'.raw'/str(p.relative_to(ROOT))
            raw.parent.mkdir(parents=True,exist_ok=True);raw.write_text(text)
            p.write_text(clean)
# Record byte hashes only: detect accidental recording rewrites on later normalization.
paths=['rust/module-ai-rs/cases.jsonl','rust/module-ai-rs/recorded-from.json']
print({name:hashlib.sha256((ROOT/name).read_bytes()).hexdigest() for name in paths})
