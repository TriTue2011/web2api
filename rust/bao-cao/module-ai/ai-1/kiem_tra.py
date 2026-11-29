"""Runner test có cwd gốc, đường tạm tương đối và dữ liệu tách khỏi dịch vụ."""
import json
import os
from pathlib import Path
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[4]
os.chdir(ROOT)
sys.path.insert(0, str(ROOT))
MODULE_TESTS = [
    'test/test_rust_module_ai.py', 'test/test_web2api_chatgpt-web.py',
    'test/test_web2api_claude-web.py', 'test/test_web2api_gemini-web.py',
    'test/test_web2api_grok-web.py', 'test/test_web2api_muse2api.py',
    'test/test_web2api_nv134_gemini_web_tools.py',
]
CORE_TESTS = [
    'test/test_web2api_manifest_hop_dong.py', 'test/test_web2api_kham_pha.py',
    'test/test_web2api_nguon_git_tarball.py', 'test/test_web2api_nv25_nguon_git.py',
    'test/test_web2api_combo.py', 'test/test_web2api_phan_chieu.py',
    'test/test_web2api_chuan_loi.py', 'test/test_web2api_chuyen_tiep_nhi_phan.py',
    'test/test_web2api_hop_dong_async_module.py',
]
EVIDENCE = Path('rust/bao-cao/module-ai/ai-1/evidence')
if sys.argv[1] == 'record':
    import pytest
    os.environ['WEB2API_DATA'] = 'rust/.tmp/ai-record-data'
    os.environ['WEB2API_RUST_MODULE_AI_SSE'] = 'off'
    raise SystemExit(pytest.main(MODULE_TESTS + [
        '-q','-p','no:cacheprovider','--basetemp','rust/.pytest-tmp-ai-record',
        '-k', 'not test_new_native_without_python_json and not test_each_module_uses_native '
        'and not test_cycle_and_depth and not test_subclasses_and_format',
    ]))
results=[]
for mode in ['off','shadow','new']:
    env = os.environ.copy()
    env.update(WEB2API_RUST_MODULE_AI_SSE=mode, WEB2API_TEST_RUST_MODULE_AI_REQUIRED='1',
               WEB2API_DATA='rust/.tmp/ai-data-'+mode)
    cmd=[sys.executable,'-m','pytest',*MODULE_TESTS,*CORE_TESTS,'-q','-p','no:cacheprovider',
         '--basetemp','rust/.pytest-tmp-ai-'+mode]
    start=time.monotonic()
    with (EVIDENCE/('pytest-'+mode+'.log')).open('w') as stream:
        r=subprocess.run(cmd,env=env,stdout=stream,stderr=subprocess.STDOUT)
    result={'mode':mode,'exit_code':r.returncode,'seconds':round(time.monotonic()-start,2),
            'command':['python',*cmd[1:]],'files':len(MODULE_TESTS+CORE_TESTS)}
    results.append(result)
    (EVIDENCE/'pytest.json').write_text(json.dumps(results,indent=2)+'\n')
    print(json.dumps(result),flush=True)
raise SystemExit(int(any(r['exit_code'] for r in results)))
