KẾT QUẢ — Sửa theo báo cáo soát của Codex 2 (vòng 1)

## Từng lỗi trong báo cáo soát

- **Cao — `rust/bao-cao/dot7/KET-QUA.md:39` (chưa kiểm được trong hộp cát):** Hộp cát không có `cargo`, `rustc`, `maturin`, `rust-anything`, mạng và chưa có `_native*.so`, nên chưa thể dựng extension, chạy `diff` 345/345 qua PyO3 hay chạy `gate`. Đã rà bằng mắt `rust/thiet-bi-thuan-rs/src/port.rs`, `src/lib.rs`, `Cargo.toml` (0 lỗi) và giữ nguyên số liệu gốc trong `rust/bao-cao/dot7/KET-QUA.md` để ảnh builder dựng và nghiệm thu tiếp.
- **Thiếu kiểm chứng theo brief — `test/test_rust_thiet_bi_thuan.py:49` (đã sửa):** Thay lời gọi trực tiếp `module.*` trong `test_dot7_che_do_bat_nap_extension_that` bằng `adapter.goi(...)` kèm `boc_native` và chặn rơi về Python ở `new`; thêm `test_dot7_bat_loi_va_lech_native_tren_dau_vao_hop_le` (test/test_rust_thiet_bi_thuan.py:113), `test_dot7_tuyen_dinh_tuyen_qua_goi_o_shadow_va_new` và `test_dot7_tuyen_goi_du_nam_ham_native_that` (test/test_rust_dot7_tuyen_thiet_bi.py:263,272) kiểm đủ 5 hàm qua route ở cả `shadow` và `new`, bắt lỗi native và kết quả lệch.

## Tệp đã sửa và thêm

- `test/test_rust_thiet_bi_thuan.py` — thêm `boc_native`, sửa `test_dot7_che_do_bat_nap_extension_that` đi qua `adapter.goi`, thêm `test_dot7_bat_loi_va_lech_native_tren_dau_vao_hop_le`.
- `test/test_rust_dot7_tuyen_thiet_bi.py` — thêm `_goi_cac_tuyen_thiet_bi`, `_kiem_tra_native_qua_tuyen`, `test_dot7_tuyen_dinh_tuyen_qua_goi_o_shadow_va_new`, `test_dot7_tuyen_goi_du_nam_ham_native_that`.
- `KET-QUA.md` — báo cáo sửa lỗi vòng 1.

## Kiểm chứng đã chạy

| Lệnh | Mã thoát và kết quả |
| --- | --- |
| `python3 -m pytest test/test_rust_thiet_bi_thuan.py -q -p no:cacheprovider` | **0** — `6 passed, 1 skipped in 0.20s` (ca skip là `test_dot7_che_do_bat_nap_extension_that` do cờ mặc định tắt). |
| `py313/bin/python -m py_compile test/test_rust_thiet_bi_thuan.py test/test_rust_dot7_tuyen_thiet_bi.py` | **0** — cú pháp hợp lệ trên Python 3.13. |
| `python3 -m py_compile test/test_rust_thiet_bi_thuan.py test/test_rust_dot7_tuyen_thiet_bi.py` | **0** — cú pháp hợp lệ trên Python 3.10. |
| `git --no-pager diff --check` | **0** — đầu ra rỗng. |
| `git --no-pager grep -nE "module\.(ma_bo_loc\|ma_su_kien_hop_le\|dong_sse\|rui_ro_hop_le\|ly_do_qua_dai)" test/` | **1** — 0 kết quả gọi thẳng `module.*` trong `test/`. |

Chưa kiểm được trong hộp cát:
- `test/test_rust_dot7_tuyen_thiet_bi.py` chưa chạy được qua pytest: `/usr/bin/python3` thoát **2** (`ModuleNotFoundError: No module named 'starlette'`), `py313` thoát **1** (`No module named pytest`), `.venv` trỏ ra ngoài hộp cát.
- Dựng extension, `rust-anything diff --json` (345 ca qua PyO3), `rust-anything gate --json`, `cargo test` và chạy pytest HTTP ở `off`/`shadow`/`new` chờ ảnh builder.

## Tự soát OCR

- `ocr delegate preview --format json --repo <gốc kho>` thoát **0**: tổng **2** tệp thay đổi, **0** tệp `reviewable_files`, **2** tệp bị loại theo `default_path` (`test/test_rust_dot7_tuyen_thiet_bi.py`, `test/test_rust_thiet_bi_thuan.py`).
- `ocr delegate rule --format json --repo <gốc kho> test/test_rust_thiet_bi_thuan.py test/test_rust_dot7_tuyen_thiet_bi.py` thoát **0**, trả 1 nhóm rule `**/*.{py,pyi,ipynb}`.
- Đã tự đọc toàn bộ `git --no-pager diff --no-ext-diff --no-textconv --no-color HEAD --` (2/2 tệp, 215 dòng thêm, 8 dòng xoá): **0 critical, 0 high, 0 medium** còn lại.

## Ba câu cho commit

1. Lớp lỗi: test kiểm extension bỏ qua lớp điều phối (`adapter.goi`) và route thật, nên không phát hiện nếu route bỏ qua bản native hoặc nuốt lệch/lỗi trên đầu vào hợp lệ.
2. Cùng lớp: `git --no-pager grep -nE "module\.(ma_bo_loc|ma_su_kien_hop_le|dong_sse|rui_ro_hop_le|ly_do_qua_dai)" test/` cho **0** kết quả (mã thoát 1).
3. Sửa theo nguyên tắc: giữ một lớp bọc kiểm tra chung (`boc_native`) để mọi test đơn vị và test HTTP qua route đều đi qua `rust_thiet_bi_thuan.goi` ở cả `shadow` và `new`, khẳng định đủ 5 hàm được gọi, không fallback ngầm ở `new`, và thất bại khi có lỗi hoặc lệch.
