# Kết quả chuyển module AI

Ngày làm: 29/11/2026. AI-1 đã đạt gate12/12, diff1.321/1.321 và kiểm cuối.
Phạm vi hoàn thành là lát SSE của5 module, không phải toàn bộ12 module AI.
Không thay tài khoản, cookie, token hoặc dịch vụ thật; chỉ dữ liệu giả và máy chủ test.

## Tiến độ

- Đọc skill rust-anything và whole-app, OCR delegate; lộ trình module, HANDOFF,
  DECISIONS, chuẩn module, NguonGit/SoModule và báo cáo đợt1–2.
- `rust-anything analyze modules --lang python --json -o .../analyze.json`: exit0,
  146 tệp Python, 49 đơn vị, 3 ready /44 caution /2 blocked, không lỗi cú pháp.
  Start_here ưu tiên grok-api nhưng API này chỉ chuyển tiếp lõi. Chọn phần SSE
  lặp ở 5 module web thay vì sửa lõi đang được chuyển trên nhánh khác.
- Tạo baseline thuần ba hàm `app/module_ai_thuan.py`; đây cùng adapter là phần
  app mới tối thiểu dùng chung cho module, không sửa app lõi hiện hữu.
- Môi trường local `.venv` kế thừa package Python3.13 có sẵn, bổ sung pytest,
  pytest-timeout và noiseprotocol trong worktree (pip exit0). Không cài toàn hệ thống.
- Doctor exit1: CLI đòi cargo1.97 nhưng toolchain được giao1.91.1; sẽ pin MSRV1.91
  như đợt2 và ghi kết quả build/gate thực tế. MCP/agent setup không cần cho CLI.
- Bridge `app module_ai_thuan.py --out rust/module-ai-rs`: exit0,3 exports.
  Record đầu: exit0,1.063 ca (1 lỗi); build/dev và rust-anything build exit0;
  diff1.063/1.063 exit0. Gate đầu12/12, passed=true, exit0;116 dòng Rust/22 Python.
- Toolchainfmt/clippy hệ thống thiếu: tải các component chính thức1.91.1 vào
  thư mục ignored rust/.tools, kiểm SHA256 trước cài cục bộ. Không nâng Rust hệ thống.
- `pytest test/test_rust_module_ai.py` với native required:53 passed,1 warning,
  exit0. Test spy cấm json.dumps đã chứng minh cả5 module dùng encoder Rust thật.
  Chưa coi đây là kiểm cuối; còn record từ suite và kiểm off/shadow/new liên quan.
- Record từ suite lượt đầu: CLI exit0 nhưng pytest exit2/collection1 error vì
  cwd `app` làm `modules` trỏ nhầm `app/modules`, captured0. Đã giữ log thất bại,
  sửa runner chuyển cwd gốc rồi chạy lại: **256 passed,8 deselected,exit0**,
  captured258 calls, corpus thành **1.321 ca,5 lỗi**. Không sửa recording để khớp.
- Replay đầu sau thu gọn dependency bị CLI chặn exit2 do artifact cũ hơn Cargo.toml;
  đây không phải mismatch. Runner shadow đầu exit1 vì tự giải marker `$utf16` như JS,
  trong khi Python recorder giữ nó như dict thường; đã sửa decoder của runner,
  không sửa corpus. Surrogate thật được kiểm qua pytest trực tiếp.
- Shadow sau sửa runner: adapter1.321 ca gồm5 lỗi,0 lệch; drop-in CLI1.316
  ca thành công,0 lệch; exit0. Benchmark caller (5 median,10.000 call ngắn /
  1.000 call dài): ngắn legacy10.262ns/off10.580/new10.338; dài79.887/79.601/55.307.
  Đo cùng test nền, chưa là kết quả artifact extension cuối hoặc tải sản xuất.

## Kiểm chứng cuối và lệnh tái hiện

Từ gốc kho, `source rust/env.sh`; Rust1.91.1, Python3.13.15. Thư mục toolchain
cục bộ ignored `rust/.tools/components/bin` có trong PATH cho fmt/Clippy. Build
đều tuần tự, `CARGO_BUILD_JOBS=4`; lệnh cargo tường minh dùng `-j 4`.

| Lệnh đã chạy | Kết quả thật | Bằng chứng AI-1/evidence |
|---|---|---|
| `rust-anything analyze modules --lang python --json -o .../analyze.json` | exit0,146 tệp/49 unit/không parse error | analyze.json |
| `rust-anything bridge app module_ai_thuan.py --out rust/module-ai-rs` | exit0,3 exports | bridge.log |
| `rust-anything record rust/module-ai-rs --inputs rust/bao-cao/module-ai/ai-1/inputs.jsonl --from-tests -- python ../rust/bao-cao/module-ai/ai-1/kiem_tra.py record` | exit0; suite256 passed/8 deselected;258 lời gọi,1.321 ca tổng/5 lỗi | record-tests-fixed.log |
| `cargo build -j 4 --manifest-path rust/module-ai-rs/Cargo.toml` | exit0 | cargo-build-final.log |
| `rust-anything build rust/module-ai-rs` | exit0 | build.log |
| `rust-anything diff rust/module-ai-rs --json` | exit0,1.321/1.321,0 mismatch/missing | diff.json |
| `rust-anything shadow rust/module-ai-rs` rồi runner shadow/bench | exit0; adapter1.321 ca/5 lỗi/0 lệch; drop-in1.316 success/0 lệch | shadow-generate.log,shadow.json |
| `rust-anything gate rust/module-ai-rs --json` | **exit0,passed=true,12/12** | gate.json |
| `cargo test -j 4 --manifest-path rust/module-ai-rs/Cargo.toml` | exit0,1 passed/0 failed;doctest0 | cargo-test.log |
| `bash rust/build-module-ai.sh` | exit0;build extension mode SAU gate | build-extension.log |
| `readelf -d rust/module-ai-rs/python/module_ai_thuan_rs/_native.abi3.so` | exit0,không NEEDED libpython | readelf.log |
| `rust-anything diff rust/module-ai-rs --json` sau extension | exit0,1.321/1.321 | diff-extension.json |
| `python rust/bao-cao/module-ai/ai-1/kiem_shadow_bench.py` sau extension | exit0,cả hai shadow0 lệch | shadow-bench-extension.log |
| `python rust/bao-cao/module-ai/ai-1/kiem_tra.py related` | exit0,16 tệp;off442 passed/shadow442/new442;1 warning/mode;0 skipped | pytest.json,pytest-{mode}.log |
| Pytest cuối `test/test_rust_module_ai.py` với native required,off/shadow/new | mỗi mode exit0,**57 passed**,1 warning,0 skipped | pytest-unit-final-{mode}.log |
| `git --no-pager diff --check` | exit0 | kiểm workspace trực tiếp |

57 test cuối thêm hồi quy loader RuntimeError/SystemError/native panic và mọi
1.112.064 Unicode scalar (toàn code point trừ surrogate). Có surrogate/tuple/
subclass/cycle/quá64 tầng test riêng; CLI Python recorder không ghi được mọi dạng
đó, nên không nhận corpus là thay cho kiểm trực tiếp. Bản ghi `$utf16` trong input
là dict thường theo codec Python, không tính là surrogate thật. Gate không bị nới,
không known-diffs, không float tolerance, không sửa corpus để làm khớp.

## Hiệu năng thật và giới hạn

CLI bench exit0: dong_sse0,675x (chậm hơn), ma_hoa_sse1,044x, chunk_sse1,025x;
`ai-1/evidence/bench.json`. Không đưa dong_sse native vào caller module;5 module
đi qua ma_hoa_sse/chunk_sse, không qua framing riêng.

Benchmark caller ChatGPT thật sau artifact cuối, median5,10.000 lời gọi ngắn /
1.000 dài (`bench-callers.json`):

| Payload | Python cũ ns | off ns | new ns | new/Python về tốc độ |
|---|---:|---:|---:|---:|
| ngắn | 9.145 | 10.658 | 9.448 | 0,968x |
| dài (8.800 ký tự) | 78.349 | 76.732 | 54.934 | 1,426x |

Số đo có nhiễu máy dùng chung, không phải tải HTTP hay sản xuất; helper/cầu nối
có thể chậm hơn Python cho chunk nhỏ, kể cả cờ off có overhead dispatcher.
**Không đề nghị bật new đại trà vì hiệu năng**; mặc định off, cần profile/batch
hoặc giảm chi phí cầu nối trước cutover. Rust giữ GIL/CPython, chưa standalone.
Chưa chạy toàn bộ repo, Python runtime khác, Docker/triển khai/provider thật.
AI-2..AI-7 chỉ là kế hoạch, chưa port/gate. Không gọi dịch vụ AI thật hoặc đụng bí mật.

## Căn cứ tệp:dòng
- `app/module_ai_thuan.py:9` — Oracle framing/JSON/chunk, giữ bytes và key order.
- `app/rust_module_ai.py:22` — Loader ABI3 nhiều hậu tố,cache;fallback khi nạp lỗi.
- `app/rust_module_ai.py:54` — Cờ off/shadow/new,log cố định,fallback native lỗi.
- `rust/module-ai-rs/src/port.rs:7` — Encoder Rust cây JSON exact;fallback kiểu đặc biệt.
- `rust/module-ai-rs/src/port.rs:80` — Chunk giữ id/model/created/delta/finish_reason.
- `modules/chatgpt-web/converter.py:80` — Hook module không đổi chữ ký/manifest.
- `modules/gemini-web/converter.py:457` — Hook SSE gồm tool calls.
- `modules/claude-web/converter.py:180` — Hook chunk dùng chung.
- `modules/grok-web/converter.py:83` — Hook encoder,không đổi LoiGiuaLuu/DONE.
- `modules/muse2api/module.py:165` — Hook encoder,không đổi Noise/protobuf/curl.
- `test/test_rust_module_ai.py:125` — Chặn json.dumps xác minh5 module thật chạy Rust.
- `test/test_rust_module_ai.py:141` — Module Git trên lõi cũ thiếu bridge.
- `test/test_rust_module_ai.py:184` — Toàn Unicode scalar so bytes trực tiếp.
- `rust/build-module-ai.sh:5` — Build extension cuối không libpython.
- `docs/THAM-CHIEU.md:5296` — Tài liệu cờ/lùi.

## Tự soát OCR

Đã đọc skill OCR delegate được giao; tự soát bằng mô hình host, không dùng provider
OCR và **không chạy `ocr review`**. Lệnh thực tế:

```sh
ocr delegate preview --format json --repo "$PWD"
ocr delegate rule --format json --repo "$PWD" <31 tệp từ preview đầu>
git --no-pager diff --no-ext-diff --no-textconv --no-color HEAD -- <tệp tracked>
# Bổ sung phạm vi sau sửa unignore báo cáo/log:
ocr delegate preview --format json --repo "$PWD"
ocr delegate rule --format json --repo "$PWD" .gitignore rust/.gitignore
```

Các lệnh exit0. Preview workspace cuối76 tệp: **33 reviewable/43 excluded**.
**Đã soát33/33 (100%),skipped0**; rule đủ Python/JSON/default/Cargo/Rust.
Checklist từng `(path,status)` và kết luận:`OCR-REVIEW.md`. Mã untracked đọc toàn
bộ; JSON parse đầy đủ,kiểm schema/count/metadata;corpus/test/docs/log ngoài filter
được đối chiếu thêm nhưng không cộng vào số OCR reviewed. Hai report Markdown
bổ sung sau preview nằm ngoài bộ lọc code,không làm tăng mẫu số33.

- **High H1 đã sửa:** shared `.git/info/exclude` bỏ KET-QUA/HOAN-TAT và *.log,
  khiến runner git add -A sẽ thiếu báo cáo/chứng cứ. Thêm ngoại lệ hẹp trong
  `.gitignore:32` và `rust/.gitignore:19`, không sửa Git metadata. Kiểm lại
  `git --no-pager ls-files --others --exclude-standard -- ...` đã thấy report/log.
- Loader đã gia cố lỗi kiểm file/khởi tạo native SystemError/RuntimeError/panic,
  giữ control exceptions;57 test cuối mỗi mode exit0 kiểm sau sửa. Reporter/path
  shadow đã sửa và có hồi quy cấm lộ payload. Critical/high còn lại0.
- **Medium còn lại1 (M1):** overhead dispatcher/FFI trên chunk nhỏ,bao gồm off
  chậm hơn Python cũ trong số đo cuối. Có số bench thật ở trên,cờ mặc định off;
  không gọi đây là bản tăng tốc toàn diện hoặc khuyến nghị bật sản xuất.

Hành vi có chủ ý: new dùng encoder native và fallback;shadow vẫn trả Python.
Manifest/cung_cap/Git blob hash/tu_xa/HTTP status và vòng đời stream giữ nguyên.
Không thay đổi .github/Dockerfile/deploy/docker-compose hoặc tệp app lõi hiện hữu;
không restart,không git add/commit/push. Runner bên ngoài tự commit nhánh hiện tại.

Kiểm bàn giao sau OCR: cú pháp Python/JSON/JSONL mới PASS; corpus SHA256 không
đổi; không có đường máy tuyệt đối (trừ shebang env tiêu chuẩn),binary/raw/cache
không vào tracked candidates;report/log được runner thu thập;diff --check exit0.
Lượt scan đầu báo nhầm shebang chuẩn của script,đã sửa tiêu chí scan,không đổi mã
vận hành hoặc tuyên bố lệnh thất bại là đạt.
