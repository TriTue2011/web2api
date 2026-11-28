# Báo cáo kiểm độc lập — web2api → Rust giai đoạn 1 (lõi phiên dịch viên)

Ngày kiểm: 28/11/2026.  
Thư mục làm việc: `/opt/claude-c2a/agy-dieu-phoi/wt/w2a-rust-phien-dich-agy-kiem` (symlink tới `/opt/claude-c2a/agy-dieu-phoi/wt/w2a-rust-phien-dich`), nhánh `w2a-rust-phien-dich`, `HEAD` `529ecdf` (chưa commit).  
Người kiểm: agy (chỉ kiểm và lập báo cáo, không sửa mã nguồn).

---

## 1. Kết luận tổng quan

- **Đánh giá chung**: Bài làm của Codex trung thực về số liệu, đối chiếu khớp với các tệp bằng chứng JSON/log trong kho, giữ đúng ranh giới giai đoạn 1 (cờ `WEB2API_RUST_KIEU_CHAT` mặc định `off`, không sửa `.github/`, Dockerfile, compose, deploy hay `modules/`, không có `unsafe` hay panic ẩn trong mã Rust).
- **Tổng hợp lỗi phát hiện**: **0 Critical**, **0 High**, **5 Medium**, **4 Low**.
- **Giới hạn môi trường kiểm định (hộp cát)**:
  - Trong hộp cát **không có binary `cargo`** (`which cargo` không tìm thấy; `rust/.tools/toolchain/bin` chỉ có `rustc`, `rustdoc`, `rustfmt`, `cargo-clippy`, `cargo-fmt`, `clippy-driver`, `rust-gdb*`, `rust-lldb`).
  - Do đó **không tự chạy lại được** các lệnh biên dịch/kiểm tra Rust: `cargo build`, `cargo test`, `cargo clippy`, `cargo fmt`, `rust-anything build`, `rust-anything gate`.
  - Đã tự chạy trực tiếp trong hộp cát: `pytest` trên `test/test_rust_kieu_chat.py` và `test/test_web2api_nv21_kieu_chat.py` ở cả mặc định và 3 chế độ `off`/`shadow`/`new`, `rust/check_shadow.py`, kiểm 31 ca biên đối chiếu trực tiếp `_so_nguyen_chat_python` vs `_native.so_nguyen_chat`, `ldd` và nạp extension không có `LD_LIBRARY_PATH`, `git --no-pager diff --check`, parse/đối chiếu toàn bộ JSON/log/mtime và `ocr delegate` (workspace mode).

---

## 2. Bảng đối chiếu khẳng định trong `KET-QUA.md` với bằng chứng thật

| # | Khẳng định trong `KET-QUA.md` | Bằng chứng thực tế đã kiểm | Kết luận |
|---|---|---|---|
| 1 | Python vẫn là máy chủ chính, cờ Rust mặc định TẮT; không push/commit, không đổi nhánh, không restart dịch vụ, không sửa `.github/`, Dockerfile, compose, deploy hoặc module | `git status --short`: chỉ có `M app/kieu_chat.py`, `M docs/THAM-CHIEU.md`, `?? app/rust_kieu_chat.py`, `?? docs/RUST-LO-TRINH.md`, `?? rust/`, `?? test/test_rust_kieu_chat.py`; `git branch --show-current` = `w2a-rust-phien-dich`; `HEAD` = `529ecdf`; `app/kieu_chat.py:50` mặc định `"off"`. | **Đúng** (riêng «không restart dịch vụ» **Không kiểm được** từ trạng thái tĩnh của worktree) |
| 2 | `rust/analyze-app.json` & `rust/analyze-whole-app.json`: 70 đơn vị, 35.891 LOC, 29 ready / 19 caution / 22 blocked, 0 parse errors, `test_files=0`, `app` unknown (60 đơn vị), wave/fan-in đều 0; 43.666 dòng vật lý đo riêng | Parse JSON thực tế: `units=70`, tổng `loc=35891`, `ready=29`, `caution=19`, `blocked=22`, `keep=0`, `parse_errors=0`, `test_files=0`, `app` (`used_by=60`, `fit="unknown"`), `waves={0:70}`, `fan_in={0:70}`. Đếm `splitlines()` trên 70 tệp `app/**/*.py` ở `HEAD` = `43666`. `rust/MAP.md` 70 dòng khớp 0 sai lệch với `analyze-app.json`. Hai file JSON khớp nhau `summary`/`units`/`dependencies`. | **Đúng** |
| 3 | Căn cứ `tệp:dòng` trong mục «Đã làm và căn cứ tệp:dòng» | Đa số khớp (`docs/RUST-LO-TRINH.md:1`, `app/kieu_chat.py:20,42,50`, `rust/kieu-chat-rs/src/port.rs:26`, `app/rust_kieu_chat.py:17,51`, `docs/THAM-CHIEU.md:5105`, `rust/PORT_MAP.md:3`, `rust/kieu-chat-rs/rust-anything.json:3`). Có 3 chỗ lệch 1 dòng: `port.rs:8` (`fn loi` ở dòng 7), `test_rust_kieu_chat.py:19` (`def test_kieu_chat_mac_dinh_khong_nap_rust` ở dòng 18), `rust/check_shadow.py:47` (dòng trống, `def main()` ở dòng 48). | **Đúng** (lệch nhẹ 1 dòng ở 3 trích dẫn — xem L2) |
| 4 | Record: 346 ca, 301 ném lỗi; bắt 30 lời gọi từ test, 35 test gốc passed (`rust/evidence/record.log`, `cases.jsonl`, `test-inputs.jsonl`) | `rust/evidence/record.log:12-16` khớp nguyên văn (`35 passed`, `30 call(s)`, `346 cases (301 threw)`). Đếm trực tiếp: `cases.jsonl` = 346 dòng (301 có `"error"`, 45 có `"ok"`), `test-inputs.jsonl` = 30 dòng, `inputs.jsonl` = 116 dòng; không có chuỗi bí mật/dữ liệu khách. | **Đúng** |
| 5 | `cargo build -j 4` thành công trên Rust 1.91.1; `rust-anything build` đặt `_native.abi3.so` đúng package (`cargo-build.log`, `build.log`) | `rust/evidence/cargo-build.log` & `rust/evidence/build.log` khớp nguyên văn; tệp `rust/kieu-chat-rs/python/kieu_chat_rs/_native.abi3.so` tồn tại (569.384 byte) và nạp chạy được trên `.venv/bin/python`. | **Đúng** với log/binary; **Không kiểm được** bước biên dịch lại do hộp cát thiếu `cargo` |
| 6 | `rust-anything diff rust/kieu-chat-rs --json`: 346/346, 0 mismatch/missing, không tolerance/known-diffs (`rust/evidence/diff.json`) | `rust/evidence/diff.json` và `rust/kieu-chat-rs/.rust-anything/diff.json` đều ghi `total: 346, passed: 346, failed: 0, missing: [], mismatches: []`. `mtime` của `port.rs`/`app/kieu_chat.py` đều trước `diff.json` (12:43:30), và `gate.json` sau sửa OCR xác nhận `346/346 recorded cases match`. | **Đúng** (đã tái kiểm trực tiếp 346/346 qua `rust/check_shadow.py`) |
| 7 | `check_shadow.py` sau sửa OCR: Adapter thật 346 ca, 0 lệch; shadow CLI 45 ca thành công, 0 lệch (`rust/evidence/shadow.json`) | `rust/evidence/shadow.json` khớp nguyên văn. Tự chạy lại `PYTHONPATH=. .venv/bin/python rust/check_shadow.py` ra đúng `{"adapter_cases": 346, "adapter_mismatches": 0, "generated_shadow_success_cases": 45, "generated_shadow_mismatches": 0}`. | **Đúng** (đã tái kiểm trực tiếp) |
| 8 | `rust-anything gate rust/kieu-chat-rs --json` sau sửa OCR: `passed=true, 12/12`; ghi nhận giới hạn tĩnh `error cases` báo `"the original fails on purpose nowhere"` | `rust/evidence/gate.json` (`mtime` 12:47:19, sau lượt sửa `12:47:14`) ghi `passed: true` với đủ 12 check đạt và đúng nguyên văn `detail` của `error cases`. | **Đúng** với JSON; **Không kiểm được** lệnh gate lại do thiếu `cargo` |
| 9 | `cargo test -j 4` cuối: 1 Rust test passed, 0 failed; 0 doctests (`rust/evidence/cargo-test.log`) | `rust/evidence/cargo-test.log` (`mtime` 12:48:08) khớp nguyên văn (`1 passed; 0 failed`, `0 passed; 0 failed` doctests). | **Đúng** với log; **Không kiểm được** bước chạy lại do thiếu `cargo` |
| 10 | `rust-anything bench`: Python 12.108,40 ns/call; Rust 12.278,81 ns/call; speedup 0,98612×; không đề nghị bật `new` để tăng tốc | `rust/evidence/bench.json`: `original_ns: 12108.399750873885`, `rust_ns: 12278.808103623101`, `speedup: 0.9861217512879825`. | **Đúng** |
| 11 | `rust-anything map app --crates "$PWD/rust" --write`: 1/71, nguồn unchanged, xoá thư mục rỗng `app/rust/` (`rust/PORT_MAP.md`, `rust/evidence/map.log`) | `rust/PORT_MAP.md:3,9` khớp (`1 of 71 units`, `346/346`, `unchanged`); `app/rust` không còn tồn tại; `map.log` khớp. | **Đúng** (lưu ý `PORT_MAP.md:9` vẫn mang đường dẫn tuyệt đối cục bộ — xem M4) |
| 12 | Pytest 3 lượt `off`/`shadow`/`new`: 161 passed, 7570 deselected, 61 warnings; sau sửa chạy `test/test_rust_kieu_chat.py`: 26 passed (`pytest-native.log`); `test_web2api_nv21_kieu_chat.py` 35 passed | Cả 4 tệp log (`pytest-off/shadow/new/native.log`) khớp từng con số. Agy tự chạy lại `test/test_rust_kieu_chat.py test/test_web2api_nv21_kieu_chat.py` ở mặc định, `off`, `shadow`, `new`: tất cả đều **61 passed, 0 skipped, 2 warnings** (26 + 35 = 61). | **Đúng** (đã tái kiểm trực tiếp 61 test) |
| 13 | Bandit: exit 0, High 0, Medium 15, Low 132, 4 mục cấu hình disabled, 0 file skipped (`rust/evidence/bandit.log`) | `rust/evidence/bandit.log:37-52` khớp nguyên văn từng con số. | **Đúng** |
| 14 | `git --no-pager diff --check`: exit 0; `gitleaks`: chưa chạy | Tự chạy `git --no-pager diff --check` trả về exit 0. | **Đúng** |
| 15 | Tự soát OCR delegation (`rust/OCR-REVIEW.json`): 21/21 reviewable (100%), 0 skipped, 45 tổng tệp, 24 bị loại; `KET-QUA/HOAN-TAT` bị `git info/exclude` bỏ qua | Tự chạy `ocr delegate preview` khớp `total_files=45, reviewable_count=21, excluded_count=24`; `.git/info/exclude` đúng có `KET-QUA*.md` và `HOAN-TAT*.md`. | **Đúng** (tuy nhiên vẫn còn 5 vấn đề Medium chưa được ghi hết trong `OCR-REVIEW.json` — xem Mục 4) |

---

## 3. Kiểm chi tiết theo các yêu cầu kỹ thuật

### 3.1. `app/kieu_chat.py` + `app/rust_kieu_chat.py` (so với `HEAD:app/kieu_chat.py`)
- **Cờ mặc định TẮT**: `app/kieu_chat.py:50` đọc `os.environ.get("WEB2API_RUST_KIEU_CHAT", "off")`; chỉ khi giá trị là `"shadow"` hoặc `"new"` mới vào nhánh `from app.rust_kieu_chat import goi`. Giá trị khác hoặc không đặt → chạy thẳng `_so_nguyen_chat_python(...)`.
- **So với `HEAD:app/kieu_chat.py`**: Toàn bộ phần kiểm trong `_so_nguyen_chat_python` (`app/kieu_chat.py:20-39`) giữ nguyên y hệt `HEAD` từng điều kiện, thứ tự kiểm và thông báo lỗi `LoiOpenAI`; chữ ký công khai `so_nguyen_chat(gia_tri, ten: str, *, toi_thieu: int | None = None, toi_da: int | None = None) -> int` không đổi.
- **Lỗi nạp extension & lùi Python**: `_nap_rust()` (`app/rust_kieu_chat.py:17-34`) dùng `@lru_cache(maxsize=1)` tìm `_native` + `EXTENSION_SUFFIXES`, thiếu file hoặc lỗi `(ImportError, OSError, AttributeError)` thì log cảnh báo cố định và trả `None` để `goi()` lùi về `ban_goc(...)`. Tuy nhiên có 2 khe hở ở nhánh ngoại lệ nạp và vòng lặp `break` (xem **M1**), cùng rủi ro phá bảo toàn ở chế độ `shadow` (xem **M2**).
- **Log dữ liệu khách**: `app/rust_kieu_chat.py:33,62` chỉ ghi 2 chuỗi cố định (`"rust_kieu_chat_khong_san_sang: dùng Python"`, `"rust_kieu_chat_lech: giữ kết quả Python"`), không ghi giá trị đầu vào hay thông báo lỗi. `rust/kieu-chat-rs/shadow/kieu_chat_shadow.py:88-91` đã được vá để `_default_report` chỉ in `"[rust-anything] kieu_chat mismatch"`.
- **Khởi động lõi**: Không có đường nào làm lõi chết lúc khởi động khi cờ tắt, vì `app.rust_kieu_chat` chỉ được import lười bên trong `so_nguyen_chat()` khi `che_do in {"shadow", "new"}` (và nếu không nạp được `.so` cũng trả `None` thay vì ném lỗi ở top-level).

### 3.2. Crate `rust/kieu-chat-rs` (`src/lib.rs`, `src/port.rs`, `Cargo.toml`, `build.rs`)
- **Ngữ nghĩa so với Python**:
  - `bool ≠ int`: `gia_tri.is_instance_of::<PyBool>() || !gia_tri.is_instance_of::<PyInt>()` (`port.rs:33`) khớp `isinstance(gia_tri, bool) or not isinstance(gia_tri, int)`.
  - Thứ tự kiểm cận: `toi_thieu` (`gia_tri.lt(min)?`) trước `toi_da` (`gia_tri.gt(max)?`), khớp Python.
  - `bigint` & lớp con `int` & identity: thao tác trực tiếp trên `Bound<'py, PyAny>` / `PyInt`, trả về `Ok(gia_tri.unbind())`, giữ nguyên đối tượng ban đầu (đã kiểm `10**400`, `10**1000`, `CustomInt`).
  - Lỗi 400 `LoiOpenAI`: `PyString::new(py, mau).call_method1("format", (ten, tran))?` + `kwargs["code"] = "invalid_request"` gọi `app.loi_openai.LoiOpenAI(400, message, code="invalid_request")` và `PyErr::from_value(exc)`. Phép kiểm độc lập 31 ca biên (bool, float `1.0`/`inf`/`-inf`/`nan`, bigint âm/dương, `toi_thieu > toi_da`, Unicode/emoji/surrogate/`{0}`/ANSI, `FormatDiff`, `RaisingStr`, `RaisingLtInt`, `WeirdLtInt`, `CustomCmpBound`, `toi_thieu=True/1.5`, `toi_da="2"`) khớp **100%** ở toàn bộ 28 ca đúng chữ ký; 3 sai khác còn lại chỉ là chuỗi tên hàm trong `TypeError` (`_so_nguyen_chat_python()` vs `so_nguyen_chat()`) khi cố tình gọi sai chữ ký.
- **`unsafe` và panic ẩn**: `#![forbid(unsafe_code)]` đặt ở đầu cả `src/lib.rs:4` và `src/port.rs:3`; không có `unwrap()`, `expect()`, `panic!`, indexing trực tiếp hay phép toán tràn số nguyên trên đường chạy sản xuất.
- **Điểm cần lưu ý**: `Cargo.toml:13` thiếu feature `extension-module` (xem **M3**), và mỗi ca lỗi 400 phải `py.import("app.loi_openai")` (xem **L1**).

### 3.3. Lộ trình `docs/RUST-LO-TRINH.md`
- **Giữ cơ chế module Python «đẩy git → tự nạp»**: Phần 3 (`docs/RUST-LO-TRINH.md:95-100`) giữ đúng `NguonGit`, `SoModule`, `kham_pha.nap_ma`, snapshot catalog có thế hệ và cơ chế bản mới nạp lỗi vẫn giữ bản đang chạy (khớp `app/so_module.py:9-11` và `app/nguon_git.py`). Các ký hiệu viện dẫn trong phần 4 (`LOAI_THEO_MA`, `lam_sach_thong_diep`, `_chuan_hoa_chat_thuong`, `_module_cho_model`, `_module_theo_model`, `chuyen_tiep`, `SoModule`, `nap_ma`) đều đã kiểm tồn tại thật trong `app/`.
- **Thứ tự đơn vị**: Có căn cứ từ số đo `analyze-app.json` (`kieu_chat.py` ready 89/100, 30 LOC, 35 test NV21) và giải trình rõ vì sao không chọn `loi_openai.py` trước (blocked bởi FastAPI, kế thừa ngoại lệ, 2 điểm cắt chuỗi Unicode) cũng như chưa có profile tải nóng.
- **Rủi ro và cách lùi**: Đủ cho phạm vi giai đoạn 1 (cờ `off`, không hot-toggle, lưu ý không dùng shadow sinh thô với dữ liệu khách), nhưng vẫn thiếu vài chi tiết vận hành quan trọng khi bước vào giai đoạn front-door/worker (xem **M5**).

### 3.4. Kết quả chạy kiểm chứng thực tế trong hộp cát
- `.venv/bin/python -m pytest test/test_rust_kieu_chat.py test/test_web2api_nv21_kieu_chat.py -q -p no:cacheprovider --basetemp /tmp/agy-pytest-kieu-chat` (mặc định): **61 passed, 2 warnings in 2.16s**, exit 0.
- Chạy 3 lượt theo `WEB2API_RUST_KIEU_CHAT=off|shadow|new` trên 2 tệp test trên: cả 3 lượt đều **61 passed, 2 warnings** (`1.60s` / `1.65s` / `1.64s`), exit 0.
- `PYTHONPATH=. .venv/bin/python rust/check_shadow.py`: `{"adapter_cases": 346, "adapter_mismatches": 0, "generated_shadow_success_cases": 45, "generated_shadow_mismatches": 0}`, exit 0.
- `git --no-pager diff --check`: exit 0.
- `ldd rust/kieu-chat-rs/python/kieu_chat_rs/_native.abi3.so`: báo `libpython3.13.so.1.0 => not found`, nhưng chạy `env -u LD_LIBRARY_PATH -u LIBRARY_PATH .venv/bin/python` vẫn nạp được `<built-in function so_nguyen_chat>` (nhờ tiến trình Python đã sẵn symbol).
- **Phần không chạy được**: Mọi lệnh dùng `cargo` (`cargo build`, `cargo test`, `cargo clippy`, `cargo fmt`, `rust-anything build`, `rust-anything gate`) do hộp cát không có binary `cargo`.

---

## 4. Danh sách lỗi phát hiện (kèm `tệp:dòng` và kịch bản)

### Critical / High
- **Không có lỗi Critical hoặc High.**

### Medium (5)
1. **[M1] Lỗi nạp extension bắt thiếu ngoại lệ và `break` sớm khỏi vòng hậu tố** — `app/rust_kieu_chat.py:20-34`
   - *Hiện trạng*: `_nap_rust()` lặp qua `EXTENSION_SUFFIXES`, chỉ bắt `(ImportError, OSError, AttributeError)` và dùng `break` ngay khi gặp lỗi đầu tiên.
   - *Kịch bản*: (a) Khi `WEB2API_RUST_KIEU_CHAT=shadow|new`, nếu `spec.loader.exec_module(module)` ném `SystemError` hoặc `RuntimeError` (ví dụ lỗi khởi tạo PyO3/ABI trên phiên bản Python không tương thích), ngoại lệ không bị bắt và làm hỏng luôn request thay vì lùi về Python. (b) Nếu trong thư mục có tệp hậu tố đầu bảng bị hỏng nhưng `_native.abi3.so` phía sau hợp lệ, `break` sẽ dừng sớm và bỏ qua luôn tệp hợp lệ thay vì `continue`.
2. **[M2] Chế độ `shadow` có thể ném lỗi mới thay vì luôn giữ kết quả Python** — `app/rust_kieu_chat.py:37-41, 57-65`
   - *Hiện trạng*: Dòng 60 so `cu == moi` không bọc `try/except`, và `_ket_qua()` chỉ bắt `except Exception`.
   - *Kịch bản*: (a) Đã tái hiện trực tiếp với lớp con `int` có `__eq__` ném lỗi (`RaisingEqInt(5)`): với `off`, `so_nguyen_chat` trả về đối tượng ngay không gọi `__eq__`; với `shadow`, phép `cu == moi` kích hoạt `__eq__` và ném `RuntimeError: boom eq` ra caller (vi phạm nguyên tắc «luôn giữ kết quả cũ»). (b) Nếu hàm Rust tương lai gây `pyo3_runtime.PanicException` (kế thừa `BaseException`, không phải `Exception`), `_ket_qua()` sẽ không bắt được và làm sập request thay vì ghi nhận lệch và trả kết quả Python.
3. **[M3] `Cargo.toml` chưa bật feature `extension-module` cho `cdylib`** — `rust/kieu-chat-rs/Cargo.toml:13`
   - *Hiện trạng*: Khai báo `pyo3 = { version = "0.30", features = ["auto-initialize", "abi3-py39"] }` (còn `auto-initialize` và thiếu `extension-module`), làm `_native.abi3.so` liên kết động cứng với `libpython3.13.so.1.0` (kiểm chứng bằng `ldd`: `libpython3.13.so.1.0 => not found`) và `rust/env.sh:21-25` phải bơm `LIBRARY_PATH`/`LD_LIBRARY_PATH`.
   - *Kịch bản*: Khi chạy trên Python 3.12/3.14 (trái kỳ vọng `abi3-py39`) hoặc bản Python liên kết tĩnh không cung cấp `libpython3.13.so.1.0` ở runtime, `dlopen` thất bại và bị lùi Python; đồng thời cần `cfg` hoặc tách feature giữa `cdylib` và `cargo test` nếu vẫn giữ unit test nhúng Python.
4. **[M4] Đường dẫn tuyệt đối máy phát triển và file phụ trợ chưa tách khỏi vùng có thể commit** — `rust/kieu-chat-rs/rust-anything.json:3`, `rust/PORT_MAP.md:9`, `rust/evidence/gate.json:52`, `rust/evidence/*.log`, `rust/HANDOFF.md:4`, `rust/OCR-REVIEW.json`
   - *Hiện trạng*: Nhiều tệp theo dõi mới trong `rust/` lưu đường dẫn tuyệt đối của worktree gốc (`/opt/claude-c2a/agy-dieu-phoi/wt/w2a-rust-phien-dich/...`) hoặc `/root/.claude/skills/...`, và `rust/.gitignore` chưa bỏ qua `OCR-REVIEW.json` hay đường dẫn cục bộ.
   - *Kịch bản*: Kho `web2api` là kho PUBLIC (như ghi chú trong `.git/info/exclude`); nếu commit thẳng `rust/` sẽ lộ đường dẫn máy chủ/tên thư mục nội bộ, và lệnh `rust-anything` chạy trong worktree khác sẽ trỏ nhầm vào worktree cũ cho tới khi tạo lại metadata.
5. **[M5] Lộ trình đợt 5+ chưa chốt ràng buộc đơn/đa worker, trạng thái in-memory của `NguonGit` và đường rollback front-door** — `docs/RUST-LO-TRINH.md:90-112, 167-170`
   - *Hiện trạng*: Lộ trình giữ `NguonGit` và `SoModule` trong worker Python, nhưng chưa nêu: (a) trạng thái bộ nhớ sống trong `NguonGit` (`self._khoa`, vòng nền 60 req/giờ ẩn danh, kho mã xác nhận 1 lần NV61 `self._ma_xac_nhan` ở `app/nguon_git.py:285,300-358`); (b) đường truyền thẳng của module từ xa `tu_xa` (`app/so_module.py:5-8`); (c) cơ chế lùi ở tầng cổng HTTP khi đã đưa Rust đứng trước `/v1/*`, `/api/*` ở đợt 5+.
   - *Kịch bản*: Nếu dựng cụm >1 Python worker sau IPC Unix socket mà không ghim `NguonGit`/admin về đúng 1 worker điều phối, các worker sẽ đọc/ghi đè tệp trạng thái, nhân đôi lượt gọi GitHub ẩn danh, và mã xác nhận NV61 tạo ở worker A sẽ báo 409 khi request xác nhận rơi vào worker B.

### Low (4)
1. **[L1] `port::loi` gọi `py.import("app.loi_openai")` trên mỗi ca lỗi** — `rust/kieu-chat-rs/src/port.rs:13-20`: Chi phí import + tạo `PyDict` ở mỗi lần lỗi góp phần làm `bench.json` chậm hơn Python ~1,4% (`0.98612×`), đồng thời lệ thuộc `sys.path` có `app` và sẽ lệch nếu test/caller monkeypatch `app.kieu_chat.LoiOpenAI`.
2. **[L2] 3 trích dẫn số dòng trong `KET-QUA.md` lệch 1 dòng** — `KET-QUA.md:20,25,27` ghi `port.rs:8` (thực tế `fn loi` ở dòng 7), `test_rust_kieu_chat.py:19` (`def test_...` ở dòng 18), `check_shadow.py:47` (dòng trống, `def main` ở dòng 48).
3. **[L3] `kieu_chat_shadow.py:83` in `error` ra stderr khi lỗi nạp module; dễ bị `rust-anything shadow` ghi đè lại** — dòng 83 mới chỉ in chuỗi `ImportError` (không chứa dữ liệu khách), còn dòng 88–91 đã được vá và bảo vệ bằng test `test_kieu_chat_shadow_sinh_khong_log_du_lieu`.
4. **[L4] `rust/check_shadow.py:69` kiểm bằng `==` thay vì `is`** — chưa kiểm identity trên 45 ca thành công của recording, tuy nhiên `test/test_rust_kieu_chat.py:68, 95` đã kiểm `is` cho cả kiểu chuẩn và lớp con `int`.

---

## 5. Tự soát OCR (chế độ delegation, workspace mode)

Đã đọc `.agents/skills/open-code-review-delegate/SKILL.md` và chạy đầy đủ quy trình 3 bước trên worktree hiện tại:

```bash
ocr delegate preview --format json --repo /opt/claude-c2a/agy-dieu-phoi/wt/w2a-rust-phien-dich-agy-kiem
ocr delegate rule --format json --repo /opt/claude-c2a/agy-dieu-phoi/wt/w2a-rust-phien-dich-agy-kiem <21 tệp reviewable>
git --no-pager diff --no-ext-diff --no-textconv --no-color HEAD
```

### Tóm tắt độ phủ
- **Mode**: `delegation` (workspace mode)
- **`total_files`** (preview): `45` (`21` reviewable, `24` excluded theo `unsupported_ext` / `default_path`; toàn bộ 24 tệp excluded vẫn đã được đọc đối chiếu trong phần kiểm chứng)
- **`reviewed_files`**: **21/21**
- **`skipped_files`**: **0**
- **`coverage_rate`**: **100%**

### Checklist 21/21 tệp đã soát theo Rule Group
- **Group 1 — Python (`**/*.{py,pyi,ipynb}`)**: `app/kieu_chat.py` (modified, reviewed), `app/rust_kieu_chat.py` (added, reviewed), `rust/check_shadow.py` (added, reviewed), `rust/kieu-chat-rs/python/kieu_chat_rs/__init__.py` (added, reviewed), `rust/kieu-chat-rs/shadow/kieu_chat_shadow.py` (added, reviewed).
- **Group 2 — Default**: `rust/.gitignore` (added, reviewed), `rust/env.sh` (added, reviewed), `rust/kieu-chat-rs/.gitignore` (added, reviewed).
- **Group 3 — JSON (`**/*.{json,json5,jsonc}`)**: `rust/OCR-REVIEW.json`, `rust/analyze-app.json`, `rust/analyze-whole-app.json`, `rust/evidence/bench.json`, `rust/evidence/diff.json`, `rust/evidence/gate.json`, `rust/evidence/shadow.json`, `rust/kieu-chat-rs/recorded-from.json`, `rust/kieu-chat-rs/rust-anything.json` (tất cả added, reviewed).
- **Group 4 — Cargo (`**/Cargo.toml`)**: `rust/kieu-chat-rs/Cargo.toml` (added, reviewed).
- **Group 5 — Rust (`**/*.rs`)**: `rust/kieu-chat-rs/build.rs`, `rust/kieu-chat-rs/src/lib.rs`, `rust/kieu-chat-rs/src/port.rs` (tất cả added, reviewed).

### Phân loại phát hiện qua lượt soát OCR (chỉ báo cáo, không sửa mã theo yêu cầu đề bài)
- **Critical / High**: **0**.
- **Medium**: **M1** (`app/rust_kieu_chat.py:20-34`), **M2** (`app/rust_kieu_chat.py:37-41, 57-65`), **M3** (`rust/kieu-chat-rs/Cargo.toml:13`), **M4** (`rust/kieu-chat-rs/rust-anything.json:3` và đường dẫn cục bộ trong `rust/`).
- **Low**: **L1** (`rust/kieu-chat-rs/src/port.rs:13-20`), **L3** (`rust/kieu-chat-rs/shadow/kieu_chat_shadow.py:83`), **L4** (`rust/check_shadow.py:69`).
- **Tác động hành vi (Material Behavior Impact)**: Với cấu hình mặc định (`WEB2API_RUST_KIEU_CHAT` không đặt hoặc `off`), hành vi của `app.kieu_chat.so_nguyen_chat` và toàn bộ ứng dụng không thay đổi so với `HEAD`. Chỉ khi đặt biến môi trường `WEB2API_RUST_KIEU_CHAT=shadow` hoặc `new` (đã ghi tại `docs/THAM-CHIEU.md:5105`), hàm mới nạp `rust/kieu-chat-rs/python/kieu_chat_rs/_native.abi3.so`.
