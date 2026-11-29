"""Xuất output công khai: chỉ thay tiền tố đường dẫn, giữ nguyên số và kết quả.

Bản gốc trước thay lưu ignored trong rust/.local-evidence. Không sửa corpus jsonl,
fingerprint, mã nguồn hoặc giá trị hành vi. Chạy sau khi hoàn thành lệnh kiểm.
"""
from pathlib import Path
import subprocess
import sys
import hashlib

root = Path(__file__).resolve().parent.parent
files = subprocess.check_output(['git', 'ls-files', '-co', '--exclude-standard', '-z', '--', 'rust'], cwd=root).decode().split('\0')
for name in set(files):
    path = root / name
    if not path.is_file() or path.suffix not in {'.json', '.log', '.md'}:
        continue
    if path.name == 'rust-anything.json':
        continue  # root đã là ../../app, được CLI resolve theo crate.
    text = path.read_text()
    new = text.replace(str(root), '.').replace('/root/.claude/skills/', '<skills>/')
    new = new.replace(str(Path(sys.executable).resolve().parent.parent), '<python-runtime>')
    new = new.replace('/root/.claude', '<claude-config>').replace('/root/.codex', '<codex-config>')
    if new != text:
        digest = hashlib.sha256(text.encode()).hexdigest()[:12]
        backup = root / 'rust/.local-evidence' / (name + '.' + digest)
        backup.parent.mkdir(parents=True, exist_ok=True)
        backup.write_text(text)
        path.write_text(new)
