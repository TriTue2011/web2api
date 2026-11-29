# kieu-chat-rs

Đơn vị đầu của lõi: `app.kieu_chat.so_nguyen_chat`, bridge PyO3. Giữ nguyên bool/int,
số nguyên lớn, chữ ký keyword-only, ngoại lệ `LoiOpenAI` và đối tượng int trả về.
Logic kiểm nằm ở `src/port.rs`; còn dùng primitive CPython và bộ lỗi Python.

Từ gốc kho: `source rust/env.sh`; chạy `rust-anything build rust/kieu-chat-rs`, rồi
`cargo test -j 4 --manifest-path rust/kieu-chat-rs/Cargo.toml` và
`rust-anything gate rust/kieu-chat-rs --json`.

Scaffold được tạo bằng `rust-anything bridge app kieu_chat.py`; binding sinh tự động
không giữ bigint/ngoại lệ nhiều tham số, nên `lib.rs` và package Python được làm mỏng.
Không chạy `refresh` đè chúng. `cases.jsonl` là recording, `inputs.jsonl` là dữ liệu
biên thêm vào, `test-inputs.jsonl` là các lời gọi bắt từ test hiện có. Không sửa recording
để làm diff khớp. Tái record khi thay nguồn Python, luôn với cờ Rust tắt.

Mặc định không nạp extension: `WEB2API_RUST_KIEU_CHAT=off`. `shadow`/`new` là thử nghiệm;
chi tiết và cách lùi trong `docs/RUST-LO-TRINH.md`. Binary không đưa lên git.

Đợt 2 sửa loader/shadow và metadata portable (`root` tương đối theo crate).
Sau cargo test/gate, dùng `rust/build-extensions.sh` dựng extension cuối không cần
libpython cụ thể; không export `PYO3_BUILD_EXTENSION_MODULE` trong test nhúng Python.
Gate chạy lại sẽ thay binary, nên cần build extension và diff/shadow lại sau gate.
