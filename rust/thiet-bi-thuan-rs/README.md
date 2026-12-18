# thiet-bi-thuan-rs

Các phép thuần từ `app/thiet_bi_thuan.py`, nối với Python qua PyO3. Hợp đồng và
kết quả kiểm chứng nằm ở `rust/bao-cao/dot7/`. Cầu nối được sinh từ rust-anything.

## Hàm

- `ma_bo_loc` (`thiet_bi_thuan.py:7`)
- `ma_su_kien_hop_le` (`thiet_bi_thuan.py:11`)
- `dong_sse` (`thiet_bi_thuan.py:15`)
- `rui_ro_hop_le` (`thiet_bi_thuan.py:19`)
- `ly_do_qua_dai` (`thiet_bi_thuan.py:23`)

## Kiểm chứng từ gốc kho

```sh
source rust/env.sh
rust-anything record rust/thiet-bi-thuan-rs --count 40 --inputs rust/thiet-bi-thuan-rs/inputs.jsonl
rust-anything build rust/thiet-bi-thuan-rs
rust-anything diff rust/thiet-bi-thuan-rs
rust-anything gate rust/thiet-bi-thuan-rs
```

Ứng dụng dùng `app/rust_thiet_bi_thuan.py` cho chế độ shadow. Khi sinh lại bản
shadow của CLI, cần giữ đường dẫn theo vị trí tệp và log chỉ có mã cố định.
