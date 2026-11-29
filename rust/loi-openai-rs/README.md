# loi-openai-thuan-rs

Bốn hàm thuần của `app/loi_openai_thuan.py`: sanitizer, nhắc lại, loại lỗi và thân lỗi.
FastAPI, lớp LoiOpenAI, handler HTTP vẫn Python; bảng LOAI_THEO_MA là đối tượng Python
công khai được dùng chung. Binding dùng CPython giữ truthiness/str/slice, code/type
identity, bigint và ngoại lệ. Sanitizer ANSI/control/token chạy trong Rust; chưa độc
lập CPython. Không dùng refresh ghi đè binding tùy chỉnh.

Từ gốc kho:

```sh
source rust/env.sh
cargo test -j 4 --manifest-path rust/loi-openai-rs/Cargo.toml
rust-anything gate rust/loi-openai-rs --json
rust/build-extensions.sh
rust-anything diff rust/loi-openai-rs --json
python rust/check_shadow_loi_openai.py
```

Gate chạy test nhúng Python; sau đó script dựng extension với
`PYO3_BUILD_EXTENSION_MODULE=1` theo PyO3 0.30, không liên kết cứng libpython.
Không export biến này cho cargo test. Binary/cache không commit.
`WEB2API_RUST_LOI_OPENAI` mặc định off, new/shadow chỉ thử trong tiến trình riêng.
Nếu Python có Unicode database khác 15.1 thì adapter lùi Python, không áp bảng sai.
Xem `rust/research/loi-openai-unicode.md` cho crate UCD15.0 và ba dải bổ sung15.1.

Corpus giữ nguyên; inputs có codec `$int`/`$utf16`; record luôn tắt cả hai cờ Rust.
`recorded-from.json` kiểm nguồn stale, root metadata tương đối theo crate. Nếu sửa
Python phải record lại, diff, shadow, gate rồi dựng extension và kiểm artifact cuối.
`rust-anything shadow` ghi đè reporter/path an toàn: sau sinh phải áp bản vá, test
reporter chỉ log mã cố định. Script replay bỏ `$undefined` ở cuối args (đối số vắng).
