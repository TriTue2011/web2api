# Báo cáo phiếu W2A-SOAT-CODEX-1-2 — Thợ Rust sửa lỗi critical/high + M1-M7 từ soát Codex

- Phiếu: W2A-SOAT-CODEX-1-2 (phiếu cha W2A-SOAT-CODEX-1), giao cho muse3-tho-rust, kiểm định bởi muse6-kiem-dinh.
- Nhánh: `muse/muse3-tho-rust/w2a-soat-codex-1-ai`, từ `origin/nguon/w2a-rust-module-ai` (b4734a9), rebase lên đợt 3 (0e18195).
- HEAD: xem commit báo cáo cuối cùng trong bảng commit (nhánh đã push đầy đủ, xem `git log`).
- M-new KHÔNG sửa (giới hạn thiết kế, native trả bytes là đúng, cờ mặc định tắt) — theo quyết định đã chốt.

## 3 quyết định trước code đầu tiên

1. Mẫu sửa: theo đúng mẫu đã PASS ở đợt 3 (0e18195) — M7 chuyển `auto-initialize` sang `[dev-dependencies]` (`rust/loi-openai-rs/Cargo.toml:27-28`); so lỗi dùng `_cung_loi` (`app/rust_kieu_chat.py:50-53`); build.rs dùng `cargo:rustc-cdylib-link-arg` + `cargo:rerun-if-changed=build.rs` (`rust/loi-openai-rs/build.rs`); các lỗi Python low sửa tại chỗ theo mẫu có sẵn trong cùng file.
2. Hợp đồng giao diện: giữ nguyên mọi chữ ký hàm/cờ (mặc định tắt), chỉ sửa đúng điểm lỗi; lỗi nạp native vẫn lui về Python; không tính năng mới, không đổi hành vi ngoài lỗi.
3. Điểm nối: nhánh -ai rebase lên 0e18195; code chạm: `rust/module-ai-rs/*`, `app/rust_module_ai.py`, `app/rust_kieu_chat.py`, `app/tuyen.py`, `app/rust_chuan_hoa_chat.py`, `app/rust_loi_openai.py`, `rust/chuan_hoa_bang_chung.py`, `rust/bao-cao/module-ai/ai-1/chuan_hoa.py`, `test/test_rust_module_ai.py`, `test/test_rust_kieu_chat.py`, `test/test_rust_loi_openai.py`, `test/test_rust_chuan_hoa_chat.py`, `test/test_rust_dot2_hoi_quy.py`; đo bằng grep/diff sau checkout.

## Kết quả từng mục (đều đỏ-trước-xanh, đều đã push)

| Mục | Sửa (file:dòng) | Kiểm chứng đỏ-trước-xanh | Commit |
|---|---|---|---|
| Rebase lên đợt 3 | 6 file chỉ xung đột docs/ignore, giải bằng hợp nhất; `KET-QUA.md` lấy bản AI, ADR-006 của AI đổi thành ADR-007 | grep `/opt/` = 0 ở `cases.jsonl` và `test-inputs.jsonl`; grep `/opt/ /home/ /root/` trên cả 6 `.jsonl` = 0 (M1 theo nhánh đã sạch) | 0a756ae (replay, tác giả Codex) |
| M7-AI | `rust/module-ai-rs/Cargo.toml:13`: `pyo3` ở `[dependencies]` bỏ `auto-initialize`, thêm `[dev-dependencies]` với `auto-initialize` | grep `auto-initialize` chỉ còn ở dòng 27; `cargo build -j 4` exit 0 | 7145325 |
| L1 module AI + B4 | `app/rust_module_ai.py:70-74`: nhánh lỗi của `_goi` dùng `_cung_loi` (import từ `app.rust_kieu_chat`, cùng mẫu 2 bridge kia); so thêm `ma`/`than`/`headers` | test mới `test_shadow_error_compare_uses_headers` hỏng trước sửa (không log lệch), đạt sau sửa; 14 passed, 1 skipped ở các test shadow/fallback liên quan | b552357 |
| L2 build.rs | `rust/module-ai-rs/build.rs`: thêm `cargo:rerun-if-changed=build.rs`, đổi sang `cargo:rustc-cdylib-link-arg` | diff với mẫu đợt 3 = 0; `cargo build` exit 0 | 6551ce1 |
| L3 KET-QUA.md | `git rm KET-QUA.md` ở gốc kho; bản đầy đủ giữ tại `rust/bao-cao/module-ai/KET-QUA.md` | trước sửa tồn tại bản gốc 952 bytes; sau sửa không còn, không tham chiếu nào trỏ riêng về bản gốc | e102ce1 |
| L2 đợt 3 lookahead | `rust/chuan_hoa_bang_chung.py:15-19`: lookahead thêm `;!? < > |` và `.` | script `/tmp/kiem_l2_lookahead.py` 2/8 trước sửa, 8/8 sau sửa; `workspace-agy` vẫn không bị đổi | fa600ac |
| L-shadow | `rust/module-ai-rs/shadow/module_ai_thuan_shadow.py:108`: `_check` re-raise thêm `GeneratorExit` | script `/tmp/kiem_l_shadow.py` 3/4 trước sửa (GeneratorExit bị nuốt), 4/4 sau sửa; KeyboardInterrupt/SystemExit vẫn re-raise, ValueError vẫn bị bắt | 21ae5f4 |
| L-chuan-hoa | `rust/bao-cao/module-ai/ai-1/chuan_hoa.py`: thêm `.jsonl` vào tập hậu tố; `shutil.which` trả None hoặc đường cargo-install không chứa `node_modules` thì bỏ qua tiền tố thay vì crash; lọc bỏ tiền tố rỗng | script `/tmp/kiem_l_chuan_hoa.py` chạy bản sao trong sandbox: 0/2 trước sửa (TypeError khi which None, ValueError khi đường cargo), 2/2 sau sửa; `.jsonl` được chuẩn hoá ở cả hai thư mục quét | 5fbef43 |
| B1/L1 đợt 3 | `app/rust_kieu_chat.py:57-67`: `_cung_gia_tri` thêm nhánh set/frozenset (ghép từng phần tử theo kiểu, không phụ thuộc thứ tự) và nhánh float (phân biệt -0.0/0.0 bằng `math.copysign`); sửa tại chỗ trong Python vì đây là hàm so sánh thuần Python dùng trong đường shadow | test mới 16 trường hợp: 7 failed trước sửa, 16/16 đạt sau sửa; pytest 3 file bridge 63 passed, 19 skipped, 5 errors fixture native chưa build (có sẵn lúc đó) | a4828e0 |
| B2/L3 đợt 3 | `app/tuyen.py:390`: xoá dead import `_index_hop_le, _co_tool_calls` (chỉ dùng trong chính `app/chuan_hoa_chat.py`) | grep sau sửa = 0; import `app.tuyen` OK; pytest `test_nv196a_dinh_tuyen_combo.py` 17 passed | 839ef43 |
| B3/L4 đợt 3 | `app/rust_chuan_hoa_chat.py:57` và `app/rust_loi_openai.py:47` (cùng lớp, Kiểm Định đã ghi nhận mẫu giống nhau): shadow bắt `AttributeError` và lui về Python; mode new giữ nguyên báo lỗi | 2 test shadow mới hỏng trước sửa, đạt sau sửa; 2 test new khoá hành vi báo lỗi; pytest 3 file bridge 67 passed | d883080 |
| B5/L-test | `test/test_rust_module_ai.py`: `test_git_module_on_old_core` thêm `muse2api` (nạp mới qua gói dưới hook chặn bridge, khẳng định `_rust_sse is None`, trả lại module cũ trong `sys.modules` sau test) | 5 passed; kiểm chứng âm: không hook thì `_rust_sse` khác None | 06c8f1a, sửa tiếp 0eb849f (xem dưới) |
| B6/L-test | `test/test_rust_module_ai.py`: `test_loader_continues_after_bad_candidate` thêm giai đoạn `exec` (Loader của ứng viên `.bad` ném lỗi, mô phỏng `PyInit` ném) | 6 passed (3 loại lỗi × 2 giai đoạn); ghi `exec_calls` để khẳng định test thật sự chạy qua `exec_module` | 5350215 |
| B7/L-stale | `app/rust_module_ai.py`: thêm `_nguon_moi_nhat` (mtime mới nhất của `Cargo.toml`/`build.rs`/`src/**/*.rs`) và `_so_cu`; loader bỏ qua `.so` cũ hơn nguồn, log mã `rust_module_ai_so_cu`, thử ứng viên tiếp theo rồi lui về Python; không đọc được nguồn thì chấp nhận như cũ | 3 test mới hỏng trước sửa (AttributeError), đạt sau sửa; cả file 29 passed, 36 skipped (native chưa build lúc đó) | dd349fa |
| Sửa bổ sung B5 | `test/test_rust_module_ai.py`: nạp mới muse2api bằng `importlib.import_module` thay vì from-import — khi chạy chung file, gói cha giữ attribute module cũ nên from-import trả về module cũ thay vì nạp mới dưới hook | `test_rust_module_ai.py` với native required: 65 passed mỗi mode off/shadow/new | 0eb849f |
| Cập nhật test hồi quy L2 | `test/test_rust_dot2_hoi_quy.py:62`: kỳ vọng mới `/workspace.json` → `..json` (hệ quả trực tiếp của L2: dấu `.` là ranh giới) | 1 passed | b4eb355 |
| Evidence pytest | `rust/bao-cao/module-ai/ai-1/evidence/`: chạy lại runner trên Python 3.13, chuẩn hoá bằng `chuan_hoa.py` (0 đường tuyệt đối) | 453 passed/mode, xem mục kiểm chứng | 7647c48 |

## Kiểm chứng cuối (máy con, Python 3.13.18, cargo/rustc 1.100.1, rust-anything 4.1.0, ocr 1.14.4)

- `cargo test --manifest-path rust/module-ai-rs/Cargo.toml`: exit 0, 0 test (crate không có unit test Rust; kiểm chứng qua pytest + gate).
- Build extension: `bash rust/build-module-ai.sh` exit 0 (`_native.abi3.so`); `bash rust/build-extensions.sh` exit 0 (3 crate còn lại). Cả 4 `.so` đều ABI3, không phụ thuộc libpython cụ thể.
- Pytest đơn vị `test/test_rust_module_ai.py` với native required (`WEB2API_TEST_RUST_MODULE_AI_REQUIRED=1`): **65 passed** mỗi mode off/shadow/new (57 gốc + 8 test mới của phiếu này).
- Bộ 16 file module AI (`python rust/bao-cao/module-ai/ai-1/kiem_tra.py related`): **453 passed, 0 failed, 0 skipped** mỗi mode off/shadow/new, exit 0 (tác giả ghi 442/mode ở b4734a9).
- Bộ tập trung đợt 3 (`python rust/kiem_pytest_dot3.py focused --timeout 600`): **370 passed, 1 skipped, 2 warnings, 0 failed** mỗi mode off/shadow/new (đợt 3 ghi 350/mode; tăng 20 test mới của phiếu này).
- Gate (`rust-anything gate`, đã source `rust/env.sh` để có `PYO3_PYTHON` đúng):
  - `rust/module-ai-rs`: **12/12 PASS**, behavior 1321/1321.
  - `rust/kieu-chat-rs`: **12/12 PASS**, behavior 346/346.
  - `rust/chuan-hoa-chat-rs`: **12/12 PASS**, behavior 3148/3148.
  - `rust/loi-openai-rs`: **11/12** — chỉ clippy hỏng ở `src/port.rs:67` (lint mới `chunks_exact_to_as_chunks` của clippy 0.1.100 trên code đợt 3 không đổi); behavior 4411/4411, cargo test đạt. Xem mục "Còn mở".
- Grep đường tuyệt đối: 8 file `.jsonl` (cases + test-inputs của 4 crate) grep `/opt/` = 0; các dòng thêm mới trong diff 0e18195..HEAD chứa `/home/`, `/root/`, `/opt/` = 0; log evidence sau chuẩn hoá = 0. (Các tham chiếu `/opt/claude-c2a`, `/home/hatch/...` còn lại trong docs/dich-vu là văn bản có sẵn từ trước, ngoài phạm vi M1.)
- `cargo test` cho `rust/kieu-chat-rs`: 1 passed sau khi build lại đúng interpreter (xem mục môi trường).

## Tự soát OCR (`ocr delegate`, chỉ dùng delegate, không chạy `ocr review`)

- `ocr delegate preview --from 0e18195`: toàn nhánh có nhiều file của tác giả AI (đã được Kiểm Định soát 33/33 ở báo cáo module AI); phạm vi tự soát của phiếu này là diff 0a756ae..HEAD: 11 file app/rust + 5 file test.
- `ocr delegate rule --from 0a756ae` cho 11 file app/rust: 3 nhóm rule (Python, Rust, Cargo.toml) đã đọc và áp cho từng thay đổi.
- Kết quả: **0 critical, 0 high, 0 medium**. Các điểm đã xét và không ghi lỗi: `_cung_gia_tri` dùng `==` exact cho float là có chủ đích (hàm so sánh bằng shadow, tolerance sẽ phá mục đích phân biệt -0.0); vòng lặp ghép set O(n²) là bắt buộc vì `_cung_gia_tri` chặt hơn `==`/hash nên không dùng hash được, và dữ liệu shadow nhỏ; `getattr` không guard ở mode new là fail-fast có chủ đích (đã khoá bằng test); `_nguon_moi_nhat` không bao giờ `max()` rỗng (luôn có Cargo.toml + build.rs); lookahead regex chỉ thêm ký tự literal trong lớp `[...]`; `chuan_hoa.py` lọc bỏ tiền tố rỗng (tránh `replace('', ...)` làm hỏng văn bản); `build.rs` giống hệt mẫu đợt 3 (diff = 0); `Cargo.toml` đúng section `[dev-dependencies]`.
- File test bị OCR loại mặc định (`default_path`) nên tự soát bằng tay: các test dùng monkeypatch/fake, khôi phục `sys.modules` trong `finally`, không dữ liệu thật, không mạng.

## Môi trường kiểm chứng (ghi để tái lập, không phải lỗi code)

- Máy con có Python 3.12.3 (Unicode 15.0.0) trong khi dự án ghim Python 3.13 (Unicode 15.1.0). Loader `app/rust_loi_openai.py:29` từ chối native đúng như thiết kế (kiểm `UNICODE_VERSION`), làm hỏng 2 tham số `test_str_subclass_cannot_override_encode` và làm gate kieu-chat hỏng lúc đầu (Python nhúng không thấy fastapi). Đã dựng Python 3.13.18 standalone (unidata 15.1.0) tại `~/.local/python3.13`, dựng lại `.venv` (gitignored) và build lại 4 extension; mọi bộ test sau đó đều chạy trên Python 3.13.
- `rustfmt`/`clippy` chưa có sẵn: đã cài bằng `rustup component add rustfmt clippy` (rustfmt 1.11.0, clippy 0.1.100).
- Gate kieu-chat hỏng cargo test lần hai sau khi đổi `.venv`: do cache `pyo3-build-config` vẫn trỏ interpreter cũ; đã `cargo clean -p pyo3-build-config pyo3-ffi pyo3 kieu-chat-rs` rồi build lại thì đạt. Bài học: đổi `.venv` thì phải clean cache pyo3.
- Lỗi `test_kieu_chat_shadow_lech_giu_python_khong_log_dau_vao` ở mode off trong lần chạy đầu là nhiễu lần chạy đầu (log sinh khoá admin lần đầu rơi vào caplog); chạy lại thì hết.

## Còn mở / rủi ro (không giấu)

1. **loi-openai-rs gate 11/12** (clippy lint mới `chunks_exact_to_as_chunks` ở `src/port.rs:67`, code đợt 3 đã REVIEW PASS, không đổi trong phiếu này). Sửa đề xuất đúng theo gợi ý clippy: `.chunks_exact(4)` → `.as_chunks::<4>().0.iter()`. Cần GM quyết định vì chạm code đã soát xong; con không tự sửa ngoài phạm vi phiếu.
2. **File shadow do rust-anything sinh** (`rust/module-ai-rs/shadow/module_ai_thuan_shadow.py`): guard re-raise `GeneratorExit` phải áp lại sau mỗi lần sinh lại (chính header file đã ghi vậy).
3. **B7 dùng mtime làm heuristic**, không phải chứng minh: copy file giữ mtime cũ hoặc lệch đồng hồ có thể đánh lừa. Đủ cho mức low; nếu cần chắc chắn thì làm fingerprint hash nhúng lúc build (việc follow-up, không làm trong phiếu này).
4. **Cùng dạng L-stale còn ở 3 loader kia** (`app/rust_kieu_chat.py`, `app/rust_loi_openai.py`, `app/rust_chuan_hoa_chat.py` cũng nhận `.so` đầu tiên nạp được). Phiếu này chỉ sửa `app/rust_module_ai.py` theo đúng mục đã giao; có thể áp cùng mẫu guard mtime cho 3 loader kia nếu GM muốn.
5. Ticket `tien_do` con không tự ghi được (`/srv/nha-muse/bang-viec/W2A-SOAT-CODEX-1-2.json` thuộc muse1-gm, chỉ đọc); GM cập nhật từ các tin hotbox con đã gửi sau mỗi bước (20 tin, xem dưới).

## Tin hotbox đã gửi cho GM (muse1-gm, kèm bản sao outbox)

`msg-20261129-progress-W2A-SOAT-CODEX-1-2` (09:21:15Z, main agent gửi), `msg-20261129-rebase-W2A-SOAT-CODEX-1-2` (09:28:57Z), `msg-20261129-first-commit-W2A-SOAT-CODEX-1-2` (09:31:46Z), `msg-20261129-l1-shadow-W2A-SOAT-CODEX-1-2` (09:35:02Z), `msg-20261129-l2-buildrs-W2A-SOAT-CODEX-1-2` (09:35:29Z), `msg-20261129-l3-ketqua-W2A-SOAT-CODEX-1-2` (09:35:55Z), `msg-20261129-l2-lookahead-W2A-SOAT-CODEX-1-2` (09:39:16Z), `msg-20261129-l-shadow-W2A-SOAT-CODEX-1-2` (09:39:55Z), `msg-20261129-l-chuanhoa-W2A-SOAT-CODEX-1-2` (09:41:18Z), `msg-20261129-b1-cunggiatri-W2A-SOAT-CODEX-1-2` (09:42:46Z), `msg-20261129-b2-deadimport-W2A-SOAT-CODEX-1-2` (09:43:18Z), `msg-20261129-b3-getattr-W2A-SOAT-CODEX-1-2` (09:45:01Z), `msg-20261129-b5-muse2api-W2A-SOAT-CODEX-1-2` (09:46:12Z), `msg-20261129-b6-execmodule-W2A-SOAT-CODEX-1-2` (09:47:01Z), `msg-20261129-b7-stale-W2A-SOAT-CODEX-1-2` (09:48:59Z), `msg-20261129-b5-fixup-W2A-SOAT-CODEX-1-2` (09:52:46Z), `msg-20261129-verify-pytest16-W2A-SOAT-CODEX-1-2` (09:56:35Z), `msg-20261129-verify-gate-W2A-SOAT-CODEX-1-2` (10:01:30Z), `msg-20261129-verify-dot3fix-W2A-SOAT-CODEX-1-2` (10:05:38Z), `msg-20261129-verify-gate2-W2A-SOAT-CODEX-1-2` (10:13:32Z). Tin báo cáo cuối này sẽ gửi ngay sau khi commit báo cáo.
