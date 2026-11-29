# Module AI SSE — PyO3 abi3

Chỉ chuyển JSON/framing/OpenAI chunk của module; không phải provider parser hoặc máy chủ.
Oracle `app/module_ai_thuan.py`; adapter `app/rust_module_ai.py` mặc định off.
Ba export: `dong_sse`, `ma_hoa_sse`, `chunk_sse`. Binding nhận trực tiếp đối tượng
CPython để giữ bigint/thứ tự khóa/bytes/errors, không JSON round trip ở biên.

Cây exact str/int/bool/None/list/dict-khóa-str chạy native. Float/NaN, tuple/lớp con,
khóa khác string, lone surrogate, vòng lặp/quá64 tầng giữ serializer Python.
Phần native không gọi json.dumps trên cây được hỗ trợ; test của cả5 module cấm
json.dumps xác nhận đường này. PyO3 vẫn cần CPython/GIL, chưa là thư viện standalone.

Từ gốc kho (Python3.13, Rust1.91 có rustfmt/Clippy):

```sh
source rust/env.sh
cargo build -j 4 --manifest-path rust/module-ai-rs/Cargo.toml
cargo test -j 4 --manifest-path rust/module-ai-rs/Cargo.toml
rust-anything record rust/module-ai-rs --inputs rust/bao-cao/module-ai/ai-1/inputs.jsonl --from-tests -- python ../rust/bao-cao/module-ai/ai-1/kiem_tra.py record
rust-anything build rust/module-ai-rs
rust-anything diff rust/module-ai-rs --json
rust-anything shadow rust/module-ai-rs
# Áp dụng lại path/reporter an toàn đã chú thích trong shadow trước chạy.
python rust/bao-cao/module-ai/ai-1/kiem_shadow_bench.py
rust-anything gate rust/module-ai-rs --json
bash rust/build-module-ai.sh
rust-anything diff rust/module-ai-rs --json
WEB2API_TEST_RUST_MODULE_AI_REQUIRED=1 python rust/bao-cao/module-ai/ai-1/kiem_tra.py related
```

Không refresh binding tùy chỉnh. `shadow` CLI sinh lại sẽ ghi đè reporter/path:
phải giữ đường tương đối theo __file__ và reporter chỉ in mã cố định; drop-in chỉ
để kiểm cách ly, adapter ứng dụng là bản kiểm cả nhánh lỗi và fallback.
Cần build extension sau gate vì gate dùng Python embedding cho cargo test. Script
cuối bật `PYO3_BUILD_EXTENSION_MODULE=1` chỉ ở lần build, không export toàn env.
Không commit artifact .so/cache/tmp, không bật cờ trên dịch vụ thật trong lượt này.
Báo cáo và giới hạn: `rust/bao-cao/module-ai/KET-QUA.md`.
