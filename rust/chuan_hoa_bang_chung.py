"""Xuất bản bằng chứng được chỉ định; không quét kho hay sửa báo cáo lịch sử.

Chỉ đổi tiền tố đường dẫn trong output .json/.log mới, không đổi JSONL hành vi.
Giữ bản raw ignored; tên thư mục chỉ trùng tiền tố (vd workspace-agy) không bị đổi.
"""
import argparse
import hashlib
from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parent.parent


def normalize(text, replacements):
    for prefix, label in sorted(replacements, key=lambda pair: -len(pair[0])):
        text = re.sub(re.escape(prefix) + r'(?=$|[/\s\"\x27`:,)}\];!?<>|.])',
                      lambda _: label, text)
    return text


def publish(paths):
    replacements = [(str(ROOT), '.'), (str(ROOT.parent), '<worktrees>'),
                    (str(Path(sys.executable).resolve().parent.parent), '<python-runtime>'),
                    (str(Path.home() / '.claude/skills'), '<skills>'),
                    (str(Path.home() / '.claude'), '<claude-config>'),
                    (str(Path.home() / '.codex'), '<codex-config>')]
    for path in paths:
        path = path.resolve()
        relative = path.relative_to(ROOT / 'rust')
        if (path.suffix not in {'.json', '.log'} or path.name == 'rust-anything.json'
                or relative.parts[:2] in [('bao-cao', 'dot1'), ('bao-cao', 'dot2')]):
            raise ValueError('Chỉ xuất output mới .json/.log; không sửa lịch sử/corpus/metadata')
        text = path.read_text()
        new = normalize(text, replacements)
        if text != new:
            digest = hashlib.sha256(text.encode()).hexdigest()[:12]
            backup = ROOT / 'rust/.local-evidence' / (str(relative) + '.' + digest)
            backup.parent.mkdir(parents=True, exist_ok=True)
            backup.write_text(text)
        path.write_text(new)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('paths', type=Path, nargs='+')
    publish(parser.parse_args().paths)
