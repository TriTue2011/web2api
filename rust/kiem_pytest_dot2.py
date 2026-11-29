"""Chạy tuần tự pytest, ghi đúng mã thoát; log trong kho, không chạy cargo."""
import json
import os
from pathlib import Path
import subprocess
import sys
import time

root = Path(__file__).resolve().parent.parent
out = root / 'rust/bao-cao/dot2/evidence'
results = []
files = sorted((root / 'test').glob('test*.py'))
if sys.argv[1] == 'related':
    selected = [p for p in files if any(x in p.read_text() for x in ('loi_openai', 'phan_chieu', 'kieu_chat'))]
    jobs = [(m, selected) for m in ('off', 'shadow', 'new')]
else:
    jobs = [(f'batch-{i//40+1:02d}', files[i:i+40]) for i in range(0, len(files), 40)]
start = time.monotonic()
for mode, batch in jobs:
    env = dict(os.environ, WEB2API_DATA=str(root / ('rust/.tmp/pytest-data-'+mode)), WEB2API_RUST_LOI_OPENAI=mode if mode in ('off', 'shadow', 'new') else 'new', WEB2API_RUST_KIEU_CHAT=mode if mode in ('off','shadow','new') else 'new')
    cmd = [sys.executable, '-m', 'pytest', *[str(p.relative_to(root)) for p in batch], '-q', '-p', 'no:cacheprovider', '--basetemp', str(root / ('rust/.pytest-tmp-dot2-'+mode))]
    with (out / ('pytest-'+mode+'.log')).open('w') as log:
        try:
            run = subprocess.run(cmd, cwd=root, env=env, stdout=log, stderr=subprocess.STDOUT, timeout=180 if sys.argv[1] == 'all' else 240)
            code = run.returncode
        except subprocess.TimeoutExpired:
            code = 'timeout'
    result = {'mode': mode, 'files': [str(p.relative_to(root)) for p in batch], 'exit': code, 'tail': (out/('pytest-'+mode+'.log')).read_text()[-2500:]}
    results.append(result)
    (out/('pytest-'+sys.argv[1]+'.json')).write_text(json.dumps(results, indent=2)+'\n')
    print(mode, len(batch), code, result['tail'].splitlines()[-1:], flush=True)
    if sys.argv[1] == 'all' and time.monotonic()-start > 900:
        print('Stopped after 900s budget; remaining files not run', flush=True)
        break
sys.exit(0 if all(x['exit'] == 0 for x in results) else 1)
