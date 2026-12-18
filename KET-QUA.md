KẾT QUẢ — Sửa theo báo cáo soát của Codex 2 (vòng 2) — BỊ CHẶN MÔI TRƯỜNG (CẦN ẢNH BUILDER)

## Từng lỗi trong báo cáo soát

- **Cao — `KET-QUA.md:5` (chưa kiểm được — bị chặn hộp cát):** Hộp cát thiếu `cargo`/`rustc`/`maturin`, không có daemon `docker` (`docker.sock`), không có mạng và chưa có `_native*.so`, nên không thể dựng extension, chạy `diff` 345/345 qua PyO3, chạy shadow thật hay chạy `gate`. Không thể khép điểm này trong một vòng `sua` tiếp theo bên trong hộp cát; cần người điều phối/Claude chạy trực tiếp cụm lệnh ảnh builder tại `rust/bao-cao/dot7/KET-QUA.md:52-66`.
- **Lỗi kiểm chứng qua route — `test/test_rust_dot7_tuyen_thiet_bi.py:272` (đã xác nhận sửa ở vòng 1):** Giữ nguyên thay đổi từ `7a48b60`, không chỉnh sửa thêm; test HTTP vẫn chưa chạy được trong hộp cát do tách gói giữa `python3` và `py313` (xem bảng dưới).

## Tệp đã sửa và thêm

- `KET-QUA.md` — báo cáo vòng 2 ghi nhận rào cản môi trường (không sửa mã nguồn hay test).

## Kiểm chứng đã chạy

| Lệnh | Mã thoát và kết quả |
| --- | --- |
| `which cargo rustc maturin docker python3 ocr` | **1** — thiếu `cargo`, `rustc`, `maturin`; chỉ có `docker`, `python3`, `ocr` (`rust/.tools` không tồn tại). |
| `which rust-anything` | **0** — có sẵn công cụ `rust-anything`. |
| `docker info` | **1** — lỗi kết nối `docker.sock` (`no such file or directory`, không có daemon Docker). |
| `find <gốc kho> -maxdepth 3 -name "*.so"` và `find rust app -name "*_native*.so"` | **0**, **0** — đầu ra rỗng (chưa có tệp `_native*.so` nào). |
| `ls -la .venv` và `ls -la .venv/bin/python` | **0**, **2** — `.venv` trỏ sang `w2a-rust-dot7-1217/.venv` bên ngoài worktree nên không truy cập được. |
| `python3 -m pytest test/test_rust_thiet_bi_thuan.py -q -p no:cacheprovider` | **0** — `6 passed, 1 skipped in 0.19s` (1 ca skip do cờ Rust mặc định tắt). |
| `python3 -m pytest test/test_rust_dot7_tuyen_thiet_bi.py -q -p no:cacheprovider` | **2** — `ModuleNotFoundError: No module named 'starlette'`. |
| `py313/bin/python -m pytest --version` | **1** — `No module named pytest` (dù có `starlette`, `fastapi`, `httpx`, `anyio`, `bandit`). |
| `rust-anything diff rust/thiet-bi-thuan-rs --json` | **2** — `ImportError: cannot import name '_native'`. |
| `git --no-pager status --short` | **0** — đầu ra rỗng sau khi chạy `rust-anything diff`. |

## Việc cần người điều phối chạy trên ảnh builder

Chạy cụm lệnh tại `rust/bao-cao/dot7/KET-QUA.md:52-66` trên ảnh builder có đầy đủ Rust/PyO3 và Python test env: `cargo test -j 4 --manifest-path rust/thiet-bi-thuan-rs/Cargo.toml`, `rust-anything build rust/thiet-bi-thuan-rs`, `rust-anything diff rust/thiet-bi-thuan-rs --json` (345 ca qua PyO3), `rust-anything gate rust/thiet-bi-thuan-rs --json` (`"passed": true`), `PYO3_BUILD_EXTENSION_MODULE=1 rust-anything build rust/thiet-bi-thuan-rs`, sau đó chạy lại `pytest` các test thiết bị ở cả `off`, `shadow`, `new`.

## Tự soát OCR

- `ocr delegate preview --format json --repo <gốc kho>` thoát **0**: tổng **1** tệp thay đổi, **0** `reviewable_files`, **1** tệp bị loại theo `unsupported_ext` (`KET-QUA.md`).
- `ocr delegate rule --format json --repo <gốc kho> KET-QUA.md` thoát **0**, trả 1 nhóm rule `default` (`system`).
- Đã kiểm `git --no-pager diff --no-ext-diff --no-textconv --no-color HEAD --` (rỗng, 0 tệp theo dõi bị sửa) và đọc lại toàn bộ `KET-QUA.md` (1/1 tệp mới): **0 critical, 0 high, 0 medium** còn lại; đã sửa: không có lỗi.

## Ba câu cho commit

1. Lớp lỗi: thiếu bằng chứng nghiệm thu runtime trên extension biên dịch thật (dựng PyO3, diff 345/345, shadow thật, gate `passed: true`).
2. Cùng lớp: `find rust app -name "*_native*.so"` cho **0** kết quả trong worktree này; chỉ có crate `thiet-bi-thuan-rs` thuộc phạm vi đợt 7.
3. Nguyên tắc: không vá/bịa số trong hộp cát thiếu toolchain và không sửa mã đã đạt soát; ghi nhận trung thực rào cản môi trường để chạy đúng trên ảnh builder.
