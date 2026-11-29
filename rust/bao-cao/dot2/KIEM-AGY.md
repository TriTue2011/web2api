# Báo cáo kiểm độc lập — web2api → Rust đợt 2 (phần thuần loi_openai + khắc phục M1..M5 đợt 1)

Ngày kiểm: 28/11/2026.
Thư mục làm việc: `<workspace>` (symlink tới worktree nhánh `w2a-rust-phien-dich`), `HEAD` `5a076f8` (commit đợt 1 — **đợt 2 chưa commit**, mọi thay đổi nằm trong working tree).
Người kiểm: agy (chỉ kiểm và lập báo cáo, không sửa mã nguồn).

---

## 1. Kết luận tổng quan

- **Đánh giá chung**:
  - Các số liệu định lượng, kết quả bằng chứng JSON/log và 100% trích dẫn `tệp:dòng` trong `rust/bao-cao/dot2/KET-QUA.md` khớp với bằng chứng thực tế trong kho.
  - **Lưu ý trạng thái Git**: Khác với giả định ban đầu («Codex vừa commit đợt 2»), `HEAD` hiện vẫn là `5a076f8` (đợt 1). Codex đã báo cáo trung thực tại `KET-QUA.md:3,116-123,218` rằng `git add` lỗi `exit 128` (`index.lock: Read-only file system`), chưa commit đợt 2 và chưa tạo `HOAN-TAT.md`.
  - Ranh giới an toàn được giữ tốt: cờ `WEB2API_RUST_LOI_OPENAI` (và `WEB2API_RUST_KIEU_CHAT`) mặc định `"off"`, tắt cờ chạy thẳng Python gốc không import adapter và không nạp `.so`; không sửa `.github/`, `Dockerfile*`, `deploy/`, `docker-compose*` hay `modules/`; không có `unsafe`, `unwrap()`, `expect()` hay `panic!` trong `rust/loi-openai-rs`; không log dữ liệu khách trong adapter lẫn shadow mặc định; đã tách `app/loi_openai_thuan.py` chạy không cần FastAPI.
  - Ngữ nghĩa Rust của 4 hàm (`lam_sach_thong_diep`, `nhac_lai`, `loai_theo_ma`, `than_loi`) khớp Python 100% trên toàn bộ 1.114.112 mã điểm Unicode (`0x0000..=0x10FFFF`, gồm đơn lẻ, `strip`, và ngưỡng token `\S{121,}`), surrogate đơn, ANSI, slicing âm/bigint/`__index__`, truthiness và object identity — ngoại trừ 1 sai khác khi lớp con `str` ghi đè `.encode()` (**M3**).
  - Các lỗi M1..M5 đợt 1 đã được xử lý phần lớn nhưng còn tồn đọng/phát sinh **7 Medium** (M1, M2, M3, M4 đợt 1 vẫn còn khe hở cụ thể; riêng M5 đợt 1 đã đáp ứng đầy đủ về mặt tài liệu thiết kế).
- **Tổng hợp lỗi phát hiện**: **0 Critical**, **0 High**, **7 Medium** (chưa kể **1 Medium hiệu năng ở chế độ `new`** mà Codex đã tự báo cáo tại `KET-QUA.md:37-39,105-111` & `OCR-REVIEW.md:65-70`: `loai_theo_ma` ~0,355× và `than_loi` ~0,856× so với Python), **8 Low**.
- **Giới hạn môi trường kiểm định (hộp cát)**:
  - Trong hộp cát **không có binary `cargo`** (`which cargo` không tìm thấy; `rust/.tools/toolchain/bin` chỉ có `rustc`, `rustdoc`, `rustfmt`, `cargo-clippy`, `cargo-fmt`, `clippy-driver`, `rust-gdb*`, `rust-lldb`).
  - **Không tự chạy lại được**: `cargo build`, `cargo test`, `cargo clippy`, `cargo fmt`, `rust-anything build`, `rust-anything gate`, `rust/build-extensions.sh`.
  - **Đã tự chạy trực tiếp trong hộp cát**: `pytest` 6 tệp trọng tâm ở cả mặc định và 3 chế độ `off`/`shadow`/`new` (cả 4 lượt `152 passed, 1 skipped, 2 warnings`, exit 0), `rust/check_shadow.py` (`346/346`, `45/45`, 0 lệch), `rust/check_shadow_loi_openai.py` (`4411/4411`, `4303/4303`, 0 lệch), `readelf -d` trên cả 2 tệp `_native.abi3.so` (không `NEEDED libpython`), kiểm nạp không `LD_LIBRARY_PATH` và chặn `fastapi` trong `sys.modules`, kiểm đối chiếu toàn 1.114.112 mã điểm Unicode + chuỗi ANSI/surrogate/slicing/custom object + tái hiện trực tiếp các lỗi M3/M4/M5, kiểm `mtime` bằng chứng, `git --no-pager diff --check`, và quy trình `ocr delegate` (`preview` + `rule`, workspace mode).

---

## 2. Bảng đối chiếu khẳng định trong `KET-QUA.md` với bằng chứng thật

| # | Khẳng định trong `KET-QUA.md` | Bằng chứng thực tế đã kiểm | Kết luận |
|---|---|---|---|
| 1 | Trạng thái Git & ranh giới phạm vi: chưa commit đợt 2 do sandbox chỉ đọc (`exit 128`), không tạo `HOAN-TAT.md`; cờ mặc định tắt; không sửa `.github/`, Dockerfile, deploy, compose, `modules/` (`:3-5,116-123,145-146,218`) | `git log -1` = `5a076f8` (đợt 1); `HOAN-TAT.md` chưa tồn tại; `verification-status.json` ghi `git_add_exit: 128, git_commit_performed: false`; `git status --porcelain -- .github/ Dockerfile* deploy/ docker-compose* modules/ dich-vu/ scripts/` rỗng; `app/loi_openai_thuan.py:77` mặc định `"off"`. | **Đúng** (riêng «không đổi dịch vụ thật» **Không kiểm được** tĩnh từ worktree) |
| 2 | `analyze.json` & `analyze-thuan.json`: `loi_openai.py` blocked, readiness 74, 64 LOC, 2 `string-offsets` high, FastAPI không có Rust equivalent; tách 4 hàm thuần (`:11-13`) | Parse `evidence/analyze.json`: `status="blocked"`, `readiness=74`, `loc=64`, `risk="string-offsets"` (`severity="high"`, `count=2`), ghi chú FastAPI. `evidence/analyze-thuan.json`: `loi_openai_thuan.py` `ready`, `readiness=91`, `loc=44`, 4/4 bridgeable. | **Đúng** |
| 3 | Căn cứ `tệp:dòng` trong bảng cuối (`:128-143`, `:100`, `:169`) | Kiểm toàn bộ 33 trích dẫn ở `:132-143` và `:100`, `:169`: 100% trỏ đúng hàm/mục (`port.rs:8` là doc-comment ngay trên `fn sanitize` dòng 9; `build-extensions.sh:4` là `source env.sh` ngay trên vòng dựng `:5-6`). | **Đúng** |
| 4 | Record & diff: 4.411 ca (108 lỗi), bắt 101 lời gọi test, pytest nguồn 21 passed / 2 deselected; diff 4.411/4.411, 0 mismatch (`:45-52`) | `evidence/record.log` khớp nguyên văn (`21 passed, 2 deselected`, `Captured 101 call(s)`, `Recorded 4411 cases (108 threw)`); `cases.jsonl` = 4.411 dòng (4.303 ok, 108 error); `test-inputs.jsonl` = 101 dòng; `inputs.jsonl` = 3.615 dòng; `evidence/diff.json` = `total: 4411, passed: 4411, failed: 0`. | **Đúng** |
| 5 | RED / GREEN: RED 4 failed, 41 passed, 2 errors; GREEN 47 passed (`:57-59`) | `evidence/red.log` (`4 failed, 41 passed, 1 warning, 2 errors`), `evidence/red-truthiness.log` (`1 failed`), `evidence/green.log` (`47 passed, 1 warning`), `evidence/pytest-unit.log` (`56 passed, 1 warning`) khớp nguyên văn. | **Đúng** |
| 6 | Unicode UCD 15.1: `unicode-general-category =0.6.0` + 3 dải UCD 15.1 = 627 ký tự; test toàn 1.114.112 code point (`:66-69,113`) | `rust/loi-openai-rs/Cargo.toml:15` ghim `"=0.6.0"`; `src/unicode.rs:6` có `0x2FFC..=0x2FFF` (4) + `0x31EF` (1) + `0x2EBF0..=0x2EE5D` (622) = 627. Agy tự kiểm lại toàn bộ 1.114.112 mã điểm trên `_native.abi3.so` (solo, strip, `\S{121,}`): 0 lệch. | **Đúng** |
| 7 | Gate `loi-openai-rs` (`12/12`, 156 Rust / 59 Python) và `kieu-chat-rs` (`12/12`) sau sửa metadata/adapter (`:70-71,172`) | `evidence/gate.json` (`passed: true`, 12/12, `156 lines of Rust for 59 lines of Python`) và `evidence/gate-kieu.json` (`passed: true`, 12/12, `75 lines of Rust for 44 lines of Python`), chạy sau lần sửa mã cuối (`15:11:48–15:11:59`). | **Đúng** với JSON; **Không kiểm được** bước chạy lại do thiếu `cargo` |
| 8 | Dựng extension M3 sau gate bằng `PYO3_BUILD_EXTENSION_MODULE=1`; `readelf` 0 `NEEDED libpython`; `diff` hai crate sau build (`:72-76`) | `mtime` hai `.abi3.so` (`15:12:11–12`) nằm sau `gate` và trước `diff.json`, `diff-kieu.json`, `linkage.json`. Tự chạy `readelf -d` khớp `linkage.json`: cả hai chỉ có `libgcc_s.so.1`, `libc.so.6`, `ld-linux-x86-64.so.2`. Tuy nhiên `Cargo.toml:13` vẫn bật `auto-initialize` (xem **M7**). | **Đúng một phần** (binary hiện tại sạch `libpython`, nhưng chưa gọn cho build trên Python liên kết tĩnh — xem M7; không tự build lại được) |
| 9 | Shadow cuối sau build extension: `loi-openai` adapter 4.411/0, CLI 4.303/0; `kieu-chat` adapter 346/0, CLI 45/0 (`:77-82`) | `evidence/shadow.json` và `shadow-kieu.json` khớp nguyên văn. Agy tự chạy lại `rust/check_shadow.py` và `rust/check_shadow_loi_openai.py` ra đúng 0 lệch. | **Đúng** (đã tái kiểm trực tiếp) |
| 10 | Xử lý M1/M2 đợt 1: `continue` qua hậu tố, `try` cho `bool(...)` so sánh và bắt `BaseException` khi gọi native (`:14,34,137-138`) | Đã sửa `break` → `continue` (`app/rust_kieu_chat.py:32`, `app/rust_loi_openai.py:36`), bắt `BaseException` khi gọi native ở shadow và bọc `bool(...)` cho `result == value`. Tuy nhiên vẫn còn 3 khe hở đã tái hiện trực tiếp (**M4**, **M5**, **M6**). | **Đúng một phần** (xem M4, M5, M6) |
| 11 | Xử lý M4 đợt 1: `root: "../../app"`, di chuyển `OCR-REVIEW.json` đợt 1, không commit helper raw cục bộ, không viết lại lịch sử (`:83-87`) | `root` tương đối đúng ở cả 2 `rust-anything.json`; `rust/bao-cao/dot1/OCR-REVIEW.json` khớp SHA256 từng byte với `HEAD:rust/OCR-REVIEW.json`; `.gitignore` loại đúng `.raw/`, `.local-evidence/`, `*.so`. **Nhưng** đường dẫn tuyệt đối máy dev vẫn rò ở `cases.jsonl:4320` & `test-inputs.jsonl:10` (**M1**) và `chuan_hoa_bang_chung.py` đã sửa hỏng `rust/bao-cao/dot1/KIEM-AGY.md` (**M2**), đồng thời thay thêm 3 nhãn chưa nêu ở `:84-85` (**L8**). | **Đúng một phần** (xem M1, M2, L8) |
| 12 | Xử lý M5 đợt 1 trong lộ trình: một worker điều phối `NguonGit`/`SoModule`, khóa/ngân sách GitHub/mã NV61, `tu_xa`, rollback proxy ngoài (`:88-90,142`) | `docs/RUST-LO-TRINH.md:95-102,199-207` chốt đủ cả 3 vế M5 đợt 1 như thiết kế cho đợt 5+. | **Đúng** |
| 13 | Pytest 35 tệp liên quan: `off` 1.079/1/8, `shadow` 1.079/1/8, `new` 1.081/1/8; 8 error cùng file `test_web2api_dang_nhap_giao_dien.py` (`:94-100`) | `evidence/pytest-related.json` và `pytest-{off,shadow,new}.log` khớp từng số; cả 8 error đều là `AssertionError: Chrome không mở cổng DevTools`. | **Đúng** |
| 14 | Pytest trọng tâm 6 tệp 3 chế độ cùng snapshot: 152 passed, 1 skipped, 2 warnings, exit 0; 1 skip do thiếu `openai` (`:101,149-170`) | `evidence/pytest-focused.json`, 3 log và `pytest-skip-reason.log` khớp (`test/test_web2api_bien_loi.py:508`). Agy tự chạy lại ở mặc định, `off`, `shadow`, `new`: tất cả đều **152 passed, 1 skipped, 2 warnings, exit 0**. | **Đúng** (đã tái kiểm trực tiếp) |
| 15 | `cargo test -j 4` từng manifest: mỗi crate 1 passed, 0 failed, 0 doctest (`:170-171`) | `evidence/cargo-test-loi.log` & `cargo-test-kieu.log` khớp nguyên văn. | **Đúng** với log; **Không kiểm được** bước chạy lại do thiếu `cargo` |
| 16 | Bench CLI (`5,099×`..`1,464×`) và bench dispatcher (`1,005×`, `1,314×`, `0,355×`, `0,856×`); không bật `new` vì hiệu năng (`:103-111`) | `evidence/bench.json` và `bench-callers.json` khớp từng con số (làm tròn 3 chữ số). Lưu ý `bench.json` chụp trước bản dựng extension cuối và không có script tái lập cho `bench-callers.json` (**L5**). | **Đúng** |
| 17 | Fuzz seed 20261128 (3.000 chuỗi, 0 lệch) và kiểm không phụ thuộc FastAPI `off`/`new` đều exit 0 (`:112-113,125-126`) | `evidence/fuzz.json` & `no-fastapi.json` khớp. Agy tự chạy lại subprocess chặn `fastapi` trong `sys.modules` ở `off`/`new` đều exit 0 (`fuzz.json` chụp trước lần dựng extension cuối — xem **L5**). | **Đúng** |
| 18 | Kiểm toàn kho lô 40 (240/428 tệp, 3 timeout, lô 4–6, MCP recheck 4 passed, lô 6 recheck `2 passed` ở `off`/`new`) + OCR 44/44 (`:16-41,177-216`) | `pytest-all.json`, `pytest-batch-01..06.log`, `pytest-mcp-recheck.log`, `pytest-batch6-recheck*` khớp từng con số. Tự chạy `ocr delegate preview` khớp `total_files=107, reviewable_count=44, excluded_count=63`, `OCR-REVIEW.md` liệt kê đủ 44/44 (tuy còn 7 Medium chưa bắt — xem Mục 4). | **Đúng** |

---

## 3. Kiểm chi tiết theo các yêu cầu kỹ thuật

### 3.1. Tách `app/loi_openai_thuan.py`, re-export `app/loi_openai.py` và adapter `app/rust_loi_openai.py` / `app/rust_kieu_chat.py`
- **Cờ mặc định TẮT**: `app/loi_openai_thuan.py:77` đọc `os.environ.get("WEB2API_RUST_LOI_OPENAI", "off")`; chỉ `"shadow"` hoặc `"new"` mới import lười `app.rust_loi_openai.goi`. Cờ `WEB2API_RUST_KIEU_CHAT` ở `app/kieu_chat.py:50` vẫn mặc định `"off"`. Giá trị khác hoặc không đặt biến môi trường → chạy thẳng hàm `_..._python(...)` không chạm tới `.so`.
- **So với `HEAD:app/loi_openai.py`**: Hằng `LOAI_THEO_MA`, `TRAN_THONG_DIEP = 400`, `TRAN_TOKEN = 120`, 4 regex (`_ANSI_ESCAPE`, `_DIEU_KHIEN_KHOANG_TRANG`, `_KHOANG_TRANG_LAP`, `_TOKEN_DAI`) và thuật toán trong `_lam_sach_thong_diep_python`, `_nhac_lai_python`, `_loai_theo_ma_python`, `_than_loi_python` giữ nguyên từng điều kiện. `app/loi_openai.py:15-18` re-export đủ 7 ký hiệu công khai và giữ `LoiOpenAI` / `xu_ly_loi_openai` tại Python (`app/loi_openai.py:10` thêm `from typing import Any`). Grep toàn bộ `app/`, `test/`, `modules/` xác nhận không có caller/test nào dùng 4 regex riêng tư hoặc gán lại `app.loi_openai.LOAI_THEO_MA` (**L6**), chỉ mất docstring trên hai wrapper công khai `lam_sach_thong_diep`/`nhac_lai` (**L1**).
- **Không log dữ liệu khách**: `app/rust_loi_openai.py:37,64` và `app/rust_kieu_chat.py:33,67` chỉ log các chuỗi cố định (`'rust_loi_openai_khong_san_sang: dùng Python'`, `'rust_loi_openai_lech: giữ kết quả Python'`, `"rust_kieu_chat_khong_san_sang: dùng Python"`, `"rust_kieu_chat_lech: giữ kết quả Python"`), không ghi đầu vào hay thông báo lỗi. Hai tệp shadow sinh tự động (`loi_openai_thuan_shadow.py:84,89-91`, `kieu_chat_shadow.py:83,88-91`) cũng chỉ in chuỗi cố định mặc định.
- **Lùi an toàn & shadow**: Đã vá được 2 lỗi M1/M2 cốt lõi đợt 1 (`continue` qua hậu tố, `try` cho `bool(result == value)`, bắt `BaseException` khi gọi native), kiểm khớp `unicodedata.unidata_version` ở `app/rust_loi_openai.py:29` và xác minh `callable` 4 hàm, nhưng vẫn còn 3 khe hở ở `_cung_loi` (**M4**), so sánh lồng nhau của `than_loi` (**M5**) và `BaseException`/`OSError` lúc nạp extension (**M6**).

### 3.2. Crate `rust/loi-openai-rs` (`lib.rs`, `port.rs`, `unicode.rs`, `Cargo.toml`, `build.rs`) và ngữ nghĩa Rust vs Python
- **`unsafe` và panic ẩn**: `#![forbid(unsafe_code)]` đặt ở đầu `src/lib.rs:2` và `src/port.rs:2`. Không có `unsafe`, `unwrap()`, `expect()`, `panic!`, cắt lát ngoài biên hay tràn số nguyên; vòng quét ANSI (`port.rs:14-29`) tuyến tính $O(n)$.
- **Đối chiếu ngữ nghĩa Rust vs Python (trên `_native.abi3.so`, CPython 3.13.15 / UCD 15.1.0)**:
  - **1.114.112 mã điểm Unicode (`0x0000..=0x10FFFF`)**: Kiểm thực nghiệm cho cả trường hợp đứng một mình, `strip` hai đầu (`ch + "a" + ch`), và ranh giới `\S{121,}` (`"a"*60 + ch + "b"*60`) cho **0 sai khác** giữa `_lam_sach_thong_diep_python` và `native.lam_sach_thong_diep`.
  - **Surrogate đơn & ANSI**: `port.rs:61-68` mã hoá qua `("utf-32-le", "surrogatepass")` **trước** `sanitize(&points)`, nên chuỗi chứa surrogate xen ANSI (ví dụ `\x1b[\ud800m` → `"[m"`) khớp Python 100%, đồng thời các surrogate đơn đều bị `printable(n)` loại bỏ sạch.
  - **Cắt trần, `loai_theo_ma`, `than_loi`**: Giữ nguyên `builtins.slice(None, tran)` cho cận âm/`0`/`None`/bigint/`__index__`/`bool`/kiểu sai; giữ thứ tự `ma >= 500` trước `LOAI_THEO_MA.get(...)` và đọc trực tiếp dict công khai tại runtime; giữ truthiness của `loai`, `code if code is not None else ma`, thứ tự khóa `["message", "type", "code"]` và object identity (`is`).
  - **Điểm sai khác còn lại**: Lớp con `str` ghi đè `.encode()` (hoặc đối tượng có `__str__()` trả về lớp con như vậy) bị `port.rs:63` gọi nhầm method `.encode()` động (**M3**).
  - **Xây dựng extension M3**: Hai tệp `_native.abi3.so` hiện tại đều không `NEEDED libpython` khi kiểm với `readelf -d`, nhưng `Cargo.toml:13` ở cả hai crate vẫn bật vô điều kiện `"auto-initialize"` (**M7**).

### 3.3. Tài liệu, vệ sinh kho & bằng chứng (`M4`, `M5`, `MAP.md`, `PORT_MAP.md`, `mtime`)
- **M5**: `docs/RUST-LO-TRINH.md:95-102,199-207` đã chốt đầy đủ đơn worker điều phối `NguonGit`/`SoModule`, khóa/ngân sách GitHub/mã NV61, luồng `tu_xa` và cơ chế rollback proxy ngoài độc lập tiến trình Rust. `rust/PORT_MAP.md` (`2 of 73 units`) và `rust/MAP.md` khớp trạng thái làm việc thực tế.
- **M4**: Vẫn còn sót đường dẫn tuyệt đối máy dev trong 2 tệp corpus không ignore (**M1**), và `rust/chuan_hoa_bang_chung.py` sửa hồi tố làm hỏng nội dung `rust/bao-cao/dot1/KIEM-AGY.md` (**M2**).
- **Thứ tự `mtime`**: Đã kiểm xác nhận mọi bước cốt lõi (`gate` → dựng `.abi3.so` chế độ extension → `diff`/`shadow`/`linkage`/`pytest-focused`) chạy đúng thứ tự sau lần sửa mã nguồn cuối; riêng `bench.json` và `fuzz.json` chụp trước lần dựng extension cuối (**L5**).

### 3.4. Kết quả tự chạy kiểm chứng thực tế trong hộp cát
- Pytest trọng tâm 6 tệp (`test/test_rust_kieu_chat.py`, `test/test_rust_loi_openai.py`, `test/test_web2api_nv21_kieu_chat.py`, `test/test_web2api_phan_chieu.py`, `test/test_web2api_chuan_loi.py`, `test/test_web2api_bien_loi.py`) với `env -u LD_LIBRARY_PATH -u LIBRARY_PATH`:
  - Mặc định (không đặt cờ): **152 passed, 1 skipped, 2 warnings in 8.81s**, exit 0.
  - `WEB2API_RUST_KIEU_CHAT=off WEB2API_RUST_LOI_OPENAI=off`: **152 passed, 1 skipped, 2 warnings in 7.89s**, exit 0.
  - `WEB2API_RUST_KIEU_CHAT=shadow WEB2API_RUST_LOI_OPENAI=shadow`: **152 passed, 1 skipped, 2 warnings in 7.70s**, exit 0.
  - `WEB2API_RUST_KIEU_CHAT=new WEB2API_RUST_LOI_OPENAI=new`: **152 passed, 1 skipped, 2 warnings in 7.95s**, exit 0.
- `rust/check_shadow.py`: `{"adapter_cases": 346, "adapter_mismatches": 0, "generated_shadow_success_cases": 45, "generated_shadow_mismatches": 0}`, exit 0.
- `rust/check_shadow_loi_openai.py`: `{"adapter_cases": 4411, "adapter_mismatches": 0, "generated_success_cases": 4303, "generated_mismatches": 0}`, exit 0.
- `readelf -d` trên `rust/kieu-chat-rs/python/kieu_chat_rs/_native.abi3.so` và `rust/loi-openai-rs/python/loi_openai_thuan_rs/_native.abi3.so`: cả hai chỉ có `NEEDED` `libgcc_s.so.1`, `libc.so.6`, `ld-linux-x86-64.so.2` (0 `libpython`).
- Subprocess không `LD_LIBRARY_PATH` và chặn `fastapi`/`fastapi.responses` trong `sys.modules`: `off` và `new` đều trả `{'error': {'message': 'loi', 'type': 'invalid_request_error', 'code': 'bad'}}`, nạp được cả hai module native (`True`), exit 0.
- Kiểm đối chiếu mở rộng trên `_native.abi3.so` (1.114.112 code point, ANSI/surrogate, slicing `tran`, `loai_theo_ma`, `than_loi`, `shadow`): khớp hoàn toàn ngoại trừ 3 lỗi đã tái hiện trực tiếp (**M3**, **M4**, **M5**).
- `git --no-pager diff --check`: exit 0.
- **Phần không chạy được**: Mọi lệnh dùng `cargo` (`cargo build`, `cargo test`, `cargo clippy`, `cargo fmt`, `rust-anything build`, `rust-anything gate`, `rust/build-extensions.sh`) do hộp cát thiếu binary `cargo`.

---

## 4. Danh sách lỗi phát hiện (kèm `tệp:dòng` và kịch bản)

### Critical / High
- **Không có lỗi Critical hoặc High (0).**

### Medium (7 phát hiện mới + 1 Medium hiệu năng Codex đã tự báo)
1. **[M1] Rò đường dẫn tuyệt đối máy dev trong corpus mới không bị `.gitignore` loại** — `rust/loi-openai-rs/cases.jsonl:4320`, `rust/loi-openai-rs/test-inputs.jsonl:10`
   - *Hiện trạng*: Cả hai tệp (không nằm trong `.gitignore`) chứa chuỗi `"Hệ thống cần thiết lập tài khoản admin lần đầu. Mã thiết lập lưu tại: /opt/.../w2a-rust-phien-dich/rust/.…cord/…eu_0/ma_thiet_lap"` (2 lần ở `cases.jsonl:4320`, 1 lần ở `test-inputs.jsonl:10`).
   - *Kịch bản*: `rust-anything record` chạy pytest với `--basetemp` nội bộ và thu chuỗi chứa đường dẫn tuyệt đối của worktree gốc, trong khi `rust/chuan_hoa_bang_chung.py:15` bỏ qua `.jsonl`; nếu commit đợt 2 lên kho `web2api` PUBLIC sẽ làm lộ đường dẫn máy chủ nội bộ.
2. **[M2] `rust/chuan_hoa_bang_chung.py` thay chuỗi không có ranh giới đường dẫn và sửa hồi tố làm biến dạng báo cáo kiểm độc lập đợt 1** — `rust/chuan_hoa_bang_chung.py:12,20-22`, `rust/bao-cao/dot1/KIEM-AGY.md:3-4,38,89-90,110-111,125`, `rust/evidence/doctor.log:30`
   - *Hiện trạng*: Dòng 12 quét toàn bộ tệp `.json`/`.log`/`.md` dưới `rust/` kể cả lịch sử đợt 1 đã commit, và dùng `.replace(str(root), '.')` / `.replace('/root/.claude', '<claude-config>')` không kiểm ranh giới đường dẫn.
   - *Kịch bản*: (a) Worktree kiểm độc lập đợt 1 bị cắt hỏng thành `` `.-agy-kiem` (symlink tới `.`) `` và `ocr delegate ... --repo .-agy-kiem` ở `rust/bao-cao/dot1/KIEM-AGY.md:4,110-111`; (b) chứng cứ M4 của agy ở `:90` bị biến thành `./...` và `<skills>/...`, làm mất nghĩa lỗi gốc, đồng thời `:38,89,125` bị sửa hồi tố sang `rust/bao-cao/dot1/OCR-REVIEW.json`; (c) `/root/.claude.json` bị đổi thành `<claude-config>.json` ở `rust/evidence/doctor.log:30`; (d) ghi đè tại chỗ làm dịch `mtime` của nhiều tệp bằng chứng đợt 2.
3. **[M3] Sai khác ngữ nghĩa Rust vs Python khi lớp con `str` ghi đè `.encode()`** — `rust/loi-openai-rs/src/port.rs:61-64`
   - *Hiện trạng*: `lam_sach()` gọi phương thức động `text.str()?.call_method1("encode", ("utf-32-le", "surrogatepass"))` thay vì `str.encode(...)` không ràng buộc (`PyString::type_object(py)`).
   - *Kịch bản*: Đã tái hiện trực tiếp với `_native.abi3.so` trên `lam_sach_thong_diep` (cùng ảnh hưởng `nhac_lai`, `than_loi`):
     - `class BadEncodeStr(str): def encode(self, *a, **k): raise RuntimeError("encode boom"); def __str__(self): return self` → Python trả `"hello"`, Rust ném `RuntimeError: encode boom`.
     - `class ForgedEncodeStr(str): def encode(self, *a, **k): return "HACKED".encode("utf-32-le"); def __str__(self): return self` → Python trả `"hello"`, Rust trả `"HACKED"`.
4. **[M4] Chế độ `shadow` vẫn có thể ném lỗi so sánh ra ngoài `try` khi `_cung_loi` trả đối tượng không phải `bool`** — `app/rust_loi_openai.py:59-63`, `app/rust_kieu_chat.py:46-50,62-66`
   - *Hiện trạng*: `_cung_loi()` kết thúc bằng `getattr(a, "headers", None) == getattr(b, "headers", None)` không bọc `bool(...)`; khi `if not match:` / `if not khop:` chạy ở ngoài khối `try/except`, `__bool__()` mới được kích hoạt.
   - *Kịch bản*: Đã tái hiện trực tiếp với `WEB2API_RUST_LOI_OPENAI=shadow`: khi `BadStr.__str__` và Rust cùng ném `MyErr("orig_err")` có `headers = BadHeaders()` (trả đối tượng có `__bool__` ném `RuntimeError("bool_boom")`), hàm shadow làm văng `RuntimeError: bool_boom` ra caller thay vì ném `MyErr("orig_err")`.
5. **[M5] So sánh `shadow` của `app/rust_loi_openai.py:60` bỏ sót lệch kiểu lồng nhau và thứ tự khóa trong dict trả về của `than_loi`** — `app/rust_loi_openai.py:60`
   - *Hiện trạng*: Kiểm `type(result) is type(value)` chỉ kiểm `dict` lớp ngoài, còn `result == value` dựa vào `dict.__eq__` vốn coi `True == 1`, `400 == 400.0` là bằng nhau và bỏ qua thứ tự khóa.
   - *Kịch bản*: Đã tái hiện trực tiếp với `WEB2API_RUST_LOI_OPENAI=shadow`: khi mock native trả `{"error": {"message": "x", "type": "invalid_request_error", "code": 1}}` cho lời gọi `than_loi(400, "x", code=True)`, hàm shadow trả `code: True` nhưng **không ghi log lệch nào** (`records == []`).
6. **[M6] `_nap_rust()` không bắt `BaseException` (`PanicException`) lúc `exec_module` và đặt `is_file()` ngoài `try`** — `app/rust_loi_openai.py:21,35`, `app/rust_kieu_chat.py:22,31`
   - *Hiện trạng*: Hai hàm nạp dùng `except Exception:` (bỏ sót `BaseException` như `pyo3_runtime.PanicException` nếu module native panic trong `PyInit__native`) và kiểm `path.is_file()` / `tep.is_file()` trước khối `try:`.
   - *Kịch bản*: Nếu `exec_module` ném `PanicException` (hoặc thư mục thiếu quyền gây `PermissionError` ở `is_file()`), ngoại lệ thoát thẳng ra ngoài thay vì thử hậu tố kế tiếp hoặc lùi Python; do `@lru_cache` không cache ngoại lệ, mọi request sau đó tiếp tục sập.
7. **[M7] `Cargo.toml` cả hai crate vẫn bật vô điều kiện feature `"auto-initialize"`** — `rust/loi-openai-rs/Cargo.toml:13`, `rust/kieu-chat-rs/Cargo.toml:13`, `rust/build-extensions.sh:6`
   - *Hiện trạng*: Dù `rust/build-extensions.sh:6` đặt `PYO3_BUILD_EXTENSION_MODULE=1` và hai `.abi3.so` trên máy hiện tại không `NEEDED libpython`, cả hai `Cargo.toml` vẫn để `"auto-initialize"` trong `[dependencies]` (và `nm -u` còn symbol `Py_InitializeEx`/`Py_IsInitialized`).
   - *Kịch bản*: `pyo3-0.30.1/build.rs:8-26` (`ensure_auto_initialize_ok`) báo lỗi bắt buộc khi `CARGO_FEATURE_AUTO_INITIALIZE` bật và interpreter không có `--enable-shared`, nên `rust/build-extensions.sh` sẽ thất bại khi dựng extension trên Python liên kết tĩnh (như bản phân phối hệ thống Debian/Ubuntu chuẩn).
- *Ghi nhận thêm Medium hiệu năng Codex đã tự báo trong `KET-QUA.md:37-39,105-111` & `OCR-REVIEW.md:65-70`*: Chế độ `new` qua adapter chậm hơn `off` ở `loai_theo_ma` (`0,355×`) và `than_loi` chuỗi ngắn (`0,856×`) do chi phí biên PyO3 + `py.import("app.loi_openai_thuan")` mỗi lần gọi (`app/rust_loi_openai.py:41`, `port.rs:110`); giữ cờ `off`, không cutover.

### Low (8)
1. **[L1] Mất docstring công khai và `import os` lặp trong `_goi`** — `app/loi_openai_thuan.py:76,84,88`: `lam_sach_thong_diep.__doc__` và `nhac_lai.__doc__` là `None` (docstring nằm ở `_..._python`), và `import os` chạy bên trong `_goi` ở mọi lời gọi kể cả khi cờ `off`.
2. **[L2] Lỗi tiềm ẩn trong `rust/kiem_pytest_dot2.py`** — `rust/kiem_pytest_dot2.py:13,20,32-35`: Dòng 35 trả exit `0` nếu dừng sớm theo ngân sách 900s mà các lô đã xong đều đạt; thiếu kiểm tra `len(sys.argv) < 2`; sửa `WEB2API_DATA` ở dòng 20 (`15:25:32`) chưa được kiểm lại qua một lượt `all` mới.
3. **[L3] `build-extensions.sh` và `build.rs` chưa chặt** — `rust/build-extensions.sh:5-7`, `rust/loi-openai-rs/build.rs:1-5`, `rust/kieu-chat-rs/build.rs:1-5`: `build-extensions.sh` chưa tự chạy `readelf -d` hậu kiểm và chạy lại `rust-anything gate` sẽ âm thầm ghi đè `.so` có `libpython`; hai `build.rs` dùng `cargo:rustc-link-arg` (ảnh hưởng cả test binary trên macOS) thay vì `cargo:rustc-cdylib-link-arg` và thiếu `cargo:rerun-if-changed=build.rs`.
4. **[L4] Khoảng trống nhỏ ở test & kiểm `callable`** — `test/test_rust_loi_openai.py:53-58`, `app/rust_kieu_chat.py:30`: `test_off_does_not_load` chưa kiểm trường hợp chưa đặt biến môi trường (`delenv`), và chưa có test hồi quy `__eq__`/`__bool__` cho `loi_openai`; `rust_kieu_chat._nap_rust` chưa kiểm `callable(module.so_nguyen_chat)`.
5. **[L5] Bằng chứng `bench.json` / `fuzz.json` chụp trước bản dựng extension cuối & thiếu script tái lập** — `rust/bao-cao/dot2/evidence/{bench,fuzz,bench-callers,no-fastapi}.json`: `bench.json` (`15:06:44`) và `fuzz.json` (`15:10:54`) chạy trước `build-extensions.sh` (`15:12:12`), tuy sau mã nguồn Rust cuối (`15:04:16`); `bench-callers.json`, `fuzz.json`, `no-fastapi.json` chưa có script runner lưu trong `rust/`.
6. **[L6] Phụ thuộc runtime & rebinding của `loai_theo_ma` / `app.loi_openai`** — `rust/loi-openai-rs/src/port.rs:105-111`, `app/loi_openai.py:15-18`: `loai_theo_ma` Rust đòi `app.loi_openai_thuan` có trên `sys.path`; gán lại `app.loi_openai.LOAI_THEO_MA = {...}` không có tác dụng (sửa tại chỗ trên dict vẫn giữ được); 4 regex riêng tư không còn trên `app.loi_openai` (đã grep không có caller/test nào dùng).
7. **[L7] Script `*_shadow.py` sinh tự động chạy lẻ khi cờ app là `new` sẽ so Rust-vs-Rust** — `rust/loi-openai-rs/shadow/loi_openai_thuan_shadow.py:75,103-118`, `rust/kieu-chat-rs/shadow/kieu_chat_shadow.py:74,103-118`: `_legacy` gọi qua hàm công khai ăn theo biến môi trường (hai script `check_shadow*.py` đã tự ép `off` để tránh); callback `on_mismatch` tùy biến nhận dữ liệu thô, còn hành vi mặc định không in dữ liệu khách.
8. **[L8] Tiểu tiết tài liệu & bằng chứng** — `KET-QUA.md:84-85` nêu thiếu 3 nhãn thay thế của `chuan_hoa_bang_chung.py:21-22` (`<python-runtime>`, `<claude-config>`, `<codex-config>`); `docs/THAM-CHIEU.md:5284` tách mục cờ đợt 2 ra cuối tệp thay vì nằm cùng bảng biến môi trường ở `:5105`; `rust/MAP.md:15` còn câu cũ chỉ nhắc `rust_kieu_chat.py`; `evidence/map.log:1` in `./app/rust/PORT_MAP.md` không tồn tại; vài chỗ thiếu dấu cách (`gate12/12`, `đợt2`, `khác15.1`) ở `docs/RUST-LO-TRINH.md`/`rust/HANDOFF.md`/`rust/MAP.md`.

---

## 5. Tự soát OCR (chế độ delegation, workspace mode)

Đã đọc `.agents/skills/open-code-review-delegate/SKILL.md` và chạy đầy đủ quy trình 3 bước trên worktree hiện tại:

```bash
ocr delegate preview --format json --repo <workspace>
ocr delegate rule --format json --repo <workspace> <44 tệp reviewable>
git --no-pager diff --no-ext-diff --no-textconv --no-color HEAD
```

### Tóm tắt độ phủ
- **Mode**: `delegation` (workspace mode)
- **`total_files`** (preview): `107` (`44` reviewable, `63` excluded theo `unsupported_ext` / `default_path` / `deleted`; toàn bộ 63 tệp excluded vẫn đã được đọc đối chiếu trong phần kiểm chứng)
- **`reviewed_files`**: **44/44**
- **`skipped_files`**: **0**
- **`coverage_rate`**: **100%**

### Checklist 44/44 tệp đã soát theo đủ 5 Rule Groups
- **Group 1 — Python (`**/*.{py,pyi,ipynb}`, 12 tệp)**: `app/loi_openai.py` (modified), `app/rust_kieu_chat.py` (modified), `rust/check_shadow.py` (modified), `rust/kieu-chat-rs/shadow/kieu_chat_shadow.py` (modified), `app/loi_openai_thuan.py` (added), `app/rust_loi_openai.py` (added), `rust/check_shadow_loi_openai.py` (added), `rust/chuan_hoa_bang_chung.py` (added), `rust/kiem_pytest_dot2.py` (added), `rust/loi-openai-rs/python/loi_openai_thuan_rs/__init__.py` (added), `rust/loi-openai-rs/shadow/loi_openai_thuan_shadow.py` (added), `rust/tao_inputs_loi_openai.py` (added) — tất cả `reviewed`.
- **Group 2 — Default (3 tệp)**: `rust/.gitignore` (modified), `rust/build-extensions.sh` (added), `rust/loi-openai-rs/.gitignore` (added) — tất cả `reviewed`.
- **Group 3 — JSON (`**/*.{json,json5,jsonc}`, 24 tệp)**: `rust/evidence/gate.json` (modified), `rust/kieu-chat-rs/rust-anything.json` (modified), `rust/bao-cao/dot1/OCR-REVIEW.json` (added), `rust/bao-cao/dot2/evidence/analyze-thuan.json`, `analyze.json`, `bench-callers.json`, `bench.json`, `diff-first.json`, `diff-kieu.json`, `diff.json`, `fuzz.json`, `gate-kieu.json`, `gate.json`, `linkage.json`, `no-fastapi.json`, `pytest-all.json`, `pytest-batch6-recheck.json`, `pytest-focused.json`, `pytest-related.json`, `shadow-kieu.json`, `shadow.json`, `verification-status.json`, `rust/loi-openai-rs/recorded-from.json`, `rust/loi-openai-rs/rust-anything.json` — tất cả `reviewed`.
- **Group 4 — Cargo (`**/Cargo.toml`, 1 tệp)**: `rust/loi-openai-rs/Cargo.toml` (added, `reviewed`).
- **Group 5 — Rust (`**/*.rs`, 4 tệp)**: `rust/loi-openai-rs/build.rs`, `rust/loi-openai-rs/src/lib.rs`, `rust/loi-openai-rs/src/port.rs`, `rust/loi-openai-rs/src/unicode.rs` — tất cả `reviewed`.

### Phân loại phát hiện qua lượt soát OCR (chỉ báo cáo, không sửa mã theo yêu cầu đề bài)
- **Critical / High**: **0**.
- **Medium**: **M2** (`rust/chuan_hoa_bang_chung.py:12,20-22`), **M3** (`rust/loi-openai-rs/src/port.rs:61-64`), **M4** (`app/rust_loi_openai.py:59-63`, `app/rust_kieu_chat.py:46-50,62-66`), **M5** (`app/rust_loi_openai.py:60`), **M6** (`app/rust_loi_openai.py:21,35`, `app/rust_kieu_chat.py:22,31`), **M7** (`rust/loi-openai-rs/Cargo.toml:13`, `rust/build-extensions.sh:6`), cùng Medium hiệu năng tại `app/rust_loi_openai.py:41` / `rust/loi-openai-rs/src/port.rs:110` (còn **M1** nằm ở tệp `.jsonl` bị OCR loại nhưng đã bắt khi kiểm corpus).
- **Low**: **L1**, **L2**, **L3**, **L5**, **L6**, **L7**.
- **Tác động hành vi (Material Behavior Impact)**: Với cấu hình mặc định (`WEB2API_RUST_LOI_OPENAI` và `WEB2API_RUST_KIEU_CHAT` không đặt hoặc `off`), hành vi của `app.loi_openai` và toàn bộ caller giữ nguyên như `HEAD`, ngoại trừ 4 hằng regex riêng tư (`_ANSI_ESCAPE`, `_DIEU_KHIEN_KHOANG_TRANG`, `_KHOANG_TRANG_LAP`, `_TOKEN_DAI`) chuyển sang `app.loi_openai_thuan` và docstring công khai trên `lam_sach_thong_diep`/`nhac_lai` bị rơi xuống hàm nội bộ `_..._python`. Chỉ khi bật `WEB2API_RUST_LOI_OPENAI=shadow|new` (tài liệu tại `docs/THAM-CHIEU.md:5284`), hàm mới nạp `rust/loi-openai-rs/python/loi_openai_thuan_rs/_native.abi3.so` (và lùi Python nếu thiếu/lỗi nạp hoặc `unicodedata.unidata_version != "15.1.0"`).
