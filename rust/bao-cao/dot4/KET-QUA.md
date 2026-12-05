# Đợt 4 — Chọn model/combo và kiểm khả năng từ snapshot

Ngày 05/12/2026. Python vẫn là máy chủ chính; cờ `WEB2API_RUST_CHON_MODEL` mặc định **off**.

- **Đơn vị**: `app/chon_model.py` (`chon_module_cho_model`, `chon_theo_model`, `kiem_kha_nang`), adapter `app/rust_chon_model.py` (chống `.so` cũ `_so_cu`, shadow giữ kết quả Python), gắn vào `app/tuyen.py` (`_module_cho_model`, `_module_theo_model`, `_can_phuong_thuc`), crate `rust/chon-model-rs/` (PyO3 0.30, `abi3-py39`, `edition = "2024"`, `auto-initialize` chỉ trong `dev-dependencies`).
- **Bộ record**: `rust/tao_inputs_chon_model.py` (271 ca giả: model lạ, trùng tiền tố, combo, module vừa gỡ, model tắt, capability 501) + `rust-anything record` từ Python 3.13 thật (`81 passed, 1 skipped`, bắt 95 lời gọi) → `rust/chon-model-rs/cases.jsonl` **752 ca** (**317 ngoại lệ** `TypeError`: 228 `chon_module_cho_model`, 325 `chon_theo_model`, 199 `kiem_kha_nang`), không đường máy.
- **Script chuẩn bị cho máy có cargo**: `rust/build-extensions.sh` (đã thêm `chon-model-rs`), `rust/check_shadow_chon_model.py`, `rust/kiem_pytest_dot4.py`, `rust/chon-model-rs/shadow/chon_model_shadow.py`.
- **Lệnh chạy kiểm định trên máy có cargo**:
  - `source rust/env.sh && cargo test -j 4 --manifest-path rust/chon-model-rs/Cargo.toml`
  - `rust-anything gate rust/chon-model-rs --json && bash rust/build-extensions.sh`
  - `rust-anything diff rust/chon-model-rs --json && python rust/check_shadow_chon_model.py`
  - `python rust/kiem_pytest_dot4.py focused --timeout 120`
- **Kiểm chứng thật trong hộp cát** (mode `off`, không có `.so`):
  - `pytest test/test_rust_chon_model.py test/test_web2api_combo.py test/test_web2api_model.py`: **81 passed, 1 skipped** (skip `test_new_executes_rust` do chưa dựng `.so`), exit 0.
  - 9 tệp (`test_rust_chon_model.py` + 8 `test_web2api_*`): **291 passed, 2 skipped, 1 failed** (`test_sdk_openai_videos_create` fail do `py313` dùng `openai 1.99.2` thiếu `.videos`, không liên quan đợt 4).
- **Chưa chạy được trong hộp cát**: không có `cargo`/`rustc` nên chưa dựng `.so`, chưa chạy `cargo test`, `rust-anything build/diff/gate`, `check_shadow_chon_model.py` và `kiem_pytest_dot4.py` mode `shadow`/`new`.
- **Tự soát OCR**: chạy `ocr delegate preview --format json` (27 tổng: 16 reviewable, 11 excluded) và `ocr delegate rule --format json`, đọc diff bằng `git --no-pager diff`. Đã soát **16/16 reviewable** + `test_rust_chon_model.py` + `Cargo.lock`: **0 critical, 0 high, 0 medium**; 2 low (đã sửa mock `_so_cu` trong `test_rust_chon_model.py`; giữ `_combo_theo_model` ở `app/tuyen.py` để tương thích ngược).
