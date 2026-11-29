# OCR delegation — checklist AI-1

Mode: workspace; preview cuối total76,reviewable33,excluded43.
33/33 reviewed,0 skipped,coverage100%. Không gọi ocr review/không gửi diff ra provider OCR.
Rules: Python,JSON,default,Cargo,Rust. Sau sửa unignore đã lấy rule bổ sung cho2 tệp ignore.
Tracked đọc bằng git --no-pager diff --no-ext-diff --no-textconv --no-color HEAD.
Untracked đọc toàn bộ nguồn; JSON parse đầy đủ,kiểm schema/keys/counts/exports;logs/corpus/docs/test ngoài filter đối chiếu thêm.

| Tệp | Status | Rule | Kết quả |
|---|---|---|---|
| `.gitignore` | modified | `default` | Đã bổ sung unignore báo cáo gốc, giữ .venv/data/cache ignored. |
| `modules/chatgpt-web/converter.py` | modified | `**/*.{py,pyi,ipynb}` | reviewed: chỉ thêm hook tùy chọn;Python fallback giữ biểu thức cũ;không đổi manifest/stream lifecycle. |
| `modules/claude-web/converter.py` | modified | `**/*.{py,pyi,ipynb}` | reviewed: chỉ thêm hook tùy chọn;Python fallback giữ biểu thức cũ;không đổi manifest/stream lifecycle. |
| `modules/gemini-web/converter.py` | modified | `**/*.{py,pyi,ipynb}` | reviewed: chỉ thêm hook tùy chọn;Python fallback giữ biểu thức cũ;không đổi manifest/stream lifecycle. |
| `modules/grok-web/converter.py` | modified | `**/*.{py,pyi,ipynb}` | reviewed: chỉ thêm hook tùy chọn;Python fallback giữ biểu thức cũ;không đổi manifest/stream lifecycle. |
| `modules/muse2api/module.py` | modified | `**/*.{py,pyi,ipynb}` | reviewed: chỉ thêm hook tùy chọn;Python fallback giữ biểu thức cũ;không đổi manifest/stream lifecycle. |
| `rust/.gitignore` | modified | `default` | Đã bổ sung báo cáo AI/log portable, raw vẫn ignored. |
| `app/module_ai_thuan.py` | added | `**/*.{py,pyi,ipynb}` | Đối chiếu byte/key order với biểu thức gốc5 module; không có IO. |
| `app/rust_module_ai.py` | added | `**/*.{py,pyi,ipynb}` | Off không nạp; loader init panic/fallback có hồi quy, shadow log cố định. |
| `rust/bao-cao/module-ai/ai-1/chuan_hoa.py` | added | `**/*.{py,pyi,ipynb}` | reviewed: fake corpus/cwd gốc/test data tách biệt;codec theo Python;không sửa recording. |
| `rust/bao-cao/module-ai/ai-1/evidence/analyze-bridge.json` | added | `**/*.{json,json5,jsonc}` | reviewed: JSON parse đủ,đối chiếu schema/count/metadata portable với lệnh gốc. |
| `rust/bao-cao/module-ai/ai-1/evidence/analyze.json` | added | `**/*.{json,json5,jsonc}` | reviewed: JSON parse đủ,đối chiếu schema/count/metadata portable với lệnh gốc. |
| `rust/bao-cao/module-ai/ai-1/evidence/bench-callers.json` | added | `**/*.{json,json5,jsonc}` | reviewed: JSON parse đủ,đối chiếu schema/count/metadata portable với lệnh gốc. |
| `rust/bao-cao/module-ai/ai-1/evidence/bench.json` | added | `**/*.{json,json5,jsonc}` | reviewed: JSON parse đủ,đối chiếu schema/count/metadata portable với lệnh gốc. |
| `rust/bao-cao/module-ai/ai-1/evidence/diff-extension.json` | added | `**/*.{json,json5,jsonc}` | reviewed: JSON parse đủ,đối chiếu schema/count/metadata portable với lệnh gốc. |
| `rust/bao-cao/module-ai/ai-1/evidence/diff.json` | added | `**/*.{json,json5,jsonc}` | reviewed: JSON parse đủ,đối chiếu schema/count/metadata portable với lệnh gốc. |
| `rust/bao-cao/module-ai/ai-1/evidence/gate-initial.json` | added | `**/*.{json,json5,jsonc}` | reviewed: JSON parse đủ,đối chiếu schema/count/metadata portable với lệnh gốc. |
| `rust/bao-cao/module-ai/ai-1/evidence/gate.json` | added | `**/*.{json,json5,jsonc}` | reviewed: JSON parse đủ,đối chiếu schema/count/metadata portable với lệnh gốc. |
| `rust/bao-cao/module-ai/ai-1/evidence/pytest.json` | added | `**/*.{json,json5,jsonc}` | reviewed: JSON parse đủ,đối chiếu schema/count/metadata portable với lệnh gốc. |
| `rust/bao-cao/module-ai/ai-1/evidence/shadow.json` | added | `**/*.{json,json5,jsonc}` | reviewed: JSON parse đủ,đối chiếu schema/count/metadata portable với lệnh gốc. |
| `rust/bao-cao/module-ai/ai-1/kiem_shadow_bench.py` | added | `**/*.{py,pyi,ipynb}` | reviewed: fake corpus/cwd gốc/test data tách biệt;codec theo Python;không sửa recording. |
| `rust/bao-cao/module-ai/ai-1/kiem_tra.py` | added | `**/*.{py,pyi,ipynb}` | reviewed: fake corpus/cwd gốc/test data tách biệt;codec theo Python;không sửa recording. |
| `rust/bao-cao/module-ai/ai-1/tao_inputs.py` | added | `**/*.{py,pyi,ipynb}` | reviewed: fake corpus/cwd gốc/test data tách biệt;codec theo Python;không sửa recording. |
| `rust/build-module-ai.sh` | added | `default` | reviewed: ABI3/build4 jobs/export và path khớp;không binary/secret. |
| `rust/module-ai-rs/.gitignore` | added | `default` | reviewed: ABI3/build4 jobs/export và path khớp;không binary/secret. |
| `rust/module-ai-rs/Cargo.toml` | added | `**/Cargo.toml` | reviewed: ABI3/build4 jobs/export và path khớp;không binary/secret. |
| `rust/module-ai-rs/build.rs` | added | `**/*.rs` | reviewed: ABI3/build4 jobs/export và path khớp;không binary/secret. |
| `rust/module-ai-rs/python/module_ai_thuan_rs/__init__.py` | added | `**/*.{py,pyi,ipynb}` | reviewed: ABI3/build4 jobs/export và path khớp;không binary/secret. |
| `rust/module-ai-rs/recorded-from.json` | added | `**/*.{json,json5,jsonc}` | reviewed: JSON parse đủ,đối chiếu schema/count/metadata portable với lệnh gốc. |
| `rust/module-ai-rs/rust-anything.json` | added | `**/*.{json,json5,jsonc}` | reviewed: JSON parse đủ,đối chiếu schema/count/metadata portable với lệnh gốc. |
| `rust/module-ai-rs/shadow/module_ai_thuan_shadow.py` | added | `**/*.{py,pyi,ipynb}` | Path portable, reporter không payload;chỉ kiểm cách ly;errors do adapter kiểm. |
| `rust/module-ai-rs/src/lib.rs` | added | `**/*.rs` | reviewed: ABI3/build4 jobs/export và path khớp;không binary/secret. |
| `rust/module-ai-rs/src/port.rs` | added | `**/*.rs` | Exact types và thứ tự dict;64-depth fallback;Unicode/bigint/bytes kiểm trực tiếp;không unsafe. |

## Phát hiện và sửa

H1 (high,đã sửa): shared Git excludes bỏ KET-QUA/HOAN-TAT/log,runner git add -A sẽ thiếu chứng cứ. Thêm ngoại lệ hẹp tại .gitignore và rust/.gitignore;git ls-files --others --exclude-standard đã thấy report/log. Không sửa .git.
Đã gia cố loader chịu SystemError/RuntimeError/native PanicException và lỗi is_file;57 test cuối/mode có hồi quy. Không còn critical/high.
M1 (medium,còn lại): dispatch/FFI có overhead chunk nhỏ. Caller ngắn legacy9145ns/off10658/new9448;framing riêng CLI0,675x. Framing native không được dùng riêng trong module,cờ off;chưa đề nghị cutover.

## Thay đổi hành vi có chủ ý

Cờ off giữ bytes cũ;shadow trả Python;new sử dụng native với fallback khi lỗi.5 module giữ manifest/cung_cap và nạp từ Git. Tu_xa/provider transport không đổi. Python serializer vẫn xử lý dạng không thuộc fast path.
Không kiểm toàn repo/provider thật/runtime Python khác/triển khai.57 test cuối xác minh native thật,không dùng skip để thay kiểm.
