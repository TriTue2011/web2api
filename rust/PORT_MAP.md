# Port map: app

3 of 75 units have a Rust port; no original changed since it was recorded.

## Ports

| Unit | Crate | In Rust | Kept in the original | Cases | Last diff | Original |
| --- | --- | --- | --- | ---: | ---: | --- |
| `chuan_hoa_chat.py` | `./rust/chuan-hoa-chat-rs` | `chuan_hoa_chat_thuong`, `chuan_hoa_sse` | - | 3148 | 3148/3148 | unchanged |
| `kieu_chat.py` | `./rust/kieu-chat-rs` | `so_nguyen_chat` | - | 346 | 346/346 | unchanged |
| `loi_openai_thuan.py` | `./rust/loi-openai-rs` | `lam_sach_thong_diep`, `nhac_lai`, `loai_theo_ma`, `than_loi` | - | 4411 | 4411/4411 | unchanged |

## Not ported yet

In the order `analyze` suggests.

| Unit | Status | Lines | Exports | Readiness |
| --- | --- | ---: | ---: | ---: |
| `he_thong.py` | ready | 134 | 9 | 85 |
| `che_log.py` | ready | 133 | 3 | 74 |
| `ip_cho_phep.py` | ready | 111 | 1 | 86 |
| `khoi_phuc_quan_tri.py` | ready | 159 | 3 | 80 |
| `quyen_module.py` | ready | 237 | 5 | 64 |
| `rust_chuan_hoa_chat.py` | ready | 67 | 1 | 82 |
| `ma_xac_minh.py` | ready | 211 | 6 | 68 |
| `url_ky.py` | ready | 241 | 4 | 76 |
| `rust_kieu_chat.py` | caution | 76 | 1 | 87 |
| `rust_loi_openai.py` | caution | 64 | 1 | 86 |
| `danh_tinh.py` | ready | 356 | 19 | 61 |
| `lam_moi_jwt.py` | ready | 240 | 6 | 74 |
| `tep_an_toan.py` | ready | 334 | 3 | 52 |
| `cong_cu.py` | ready | 269 | 6 | 56 |
| `luong_dung_tai_khoan.py` | ready | 300 | 10 | 68 |
| `do_tai_nguyen.py` | ready | 315 | 10 | 57 |
| `than_co_tran.py` | blocked | 67 | 0 | 70 |
| `dat_lai_2fa.py` | caution | 29 | 1 | 95 |
| `gioi_han.py` | ready | 341 | 10 | 68 |
| `kiem_bien.py` | ready | 228 | 7 | 77 |
| `modules/` | ready | 5 | 0 | 100 |
| `__init__.py` | ready | 0 | 0 | 100 |
| `gan_ket_qua_dang_nhap.py` | ready | 32 | 1 | 92 |
| `goi_kha_nang.py` | caution | 224 | 1 | 71 |
| `kho.py` | ready | 528 | 41 | 50 |
| `ngu_canh.py` | ready | 58 | 5 | 83 |
| `tieu_de_bao_mat.py` | blocked | 151 | 0 | 62 |
| `tri_thuc.py` | ready | 257 | 3 | 65 |
| `chi_tiet_tai_khoan.py` | ready | 359 | 13 | 53 |
| `tai_url_khong_tin.py` | ready | 244 | 6 | 66 |
| `tu_lam_moi.py` | ready | 423 | 14 | 62 |
| `khoa_dang_nhap_serial.py` | ready | 132 | 8 | 75 |
| `phien_web.py` | blocked | 302 | 0 | 57 |
| `phien.py` | ready | 341 | 14 | 61 |
| `yeu_cau_da_phan.py` | blocked | 64 | 0 | 51 |
| `bien_loi.py` | blocked | 113 | 0 | 41 |
| `chung_chi_tls.py` | ready | 158 | 6 | 63 |
| `cong_mcp_tu_kiem.py` | ready | 426 | 15 | 57 |
| `dia_chi.py` | blocked | 361 | 0 | 62 |
| `loi_openai.py` | blocked | 27 | 0 | 78 |
| `webhook.py` | blocked | 269 | 0 | 45 |
| `duong_dung.py` | caution | 466 | 14 | 44 |
| `duong_module.py` | blocked | 267 | 0 | 55 |
| `cong_mcp.py` | blocked | 301 | 0 | 51 |
| `tu_xa.py` | caution | 408 | 5 | 46 |
| `gui_ra.py` | blocked | 306 | 0 | 45 |
| `ham_khoa.py` | caution | 403 | 15 | 48 |
| `nut_gpu.py` | caution | 434 | 11 | 44 |
| `model_bo_sung.py` | blocked | 139 | 0 | 50 |
| `xac_thuc_2fa.py` | blocked | 380 | 0 | 39 |
| `tai_khoan_hang_loat.py` | caution | 675 | 17 | 42 |
| `lam_moi_model.py` | blocked | 403 | 0 | 22 |
| `nguoi_dung.py` | caution | 687 | 37 | 37 |
| `main.py` | blocked | 378 | 0 | 33 |
| `khoa_khach.py` | caution | 955 | 32 | 31 |
| `quy_trinh.py` | caution | 863 | 14 | 19 |
| `xac_thuc.py` | blocked | 607 | 0 | 34 |
| `kenh_vao.py` | blocked | 645 | 0 | 19 |
| `kham_pha.py` | blocked | 733 | 0 | 19 |
| `sao_luu.py` | caution | 937 | 7 | 0 |
| `chuyen_tiep.py` | caution | 931 | 17 | 15 |
| `combo.py` | caution | 756 | 19 | 13 |
| `so_thiet_bi.py` | blocked | 825 | 0 | 9 |
| `nhat_ky.py` | blocked | 680 | 0 | 5 |
| `so_module.py` | caution | 1010 | 7 | 9 |
| `nguon_git.py` | caution | 1193 | 11 | 0 |
| `cong_mcp_cong_cu.py` | caution | 778 | 15 | 0 |
| `thiet_bi.py` | caution | 1258 | 32 | 4 |
| `novnc.py` | blocked | 1180 | 0 | 0 |
| `kho_tai_khoan.py` | caution | 1912 | 61 | 0 |
| `tuyen.py` | blocked | 4972 | 0 | 0 |
| `khoi_phuc_phien.py` | caution | 2108 | 28 | 0 |

22 of these units have no port on purpose (22 blocked, 0 kept in the original), so 50 units are left to port:

- `than_co_tran.py`: blocked, `fastapi` has no Rust equivalent
- `tieu_de_bao_mat.py`: blocked, `starlette` has no Rust equivalent
- `phien_web.py`: blocked, `fastapi` has no Rust equivalent
- `yeu_cau_da_phan.py`: blocked, `fastapi` has no Rust equivalent; `starlette` has no Rust equivalent
- `bien_loi.py`: blocked, `fastapi` has no Rust equivalent; `starlette` has no Rust equivalent
- `dia_chi.py`: blocked, `fastapi` has no Rust equivalent
- `loi_openai.py`: blocked, `fastapi` has no Rust equivalent
- `webhook.py`: blocked, `fastapi` has no Rust equivalent
- `duong_module.py`: blocked, `fastapi` has no Rust equivalent
- `cong_mcp.py`: blocked, `fastapi` has no Rust equivalent
- `gui_ra.py`: blocked, `fastapi` has no Rust equivalent
- `model_bo_sung.py`: blocked, `fastapi` has no Rust equivalent
- `xac_thuc_2fa.py`: blocked, `fastapi` has no Rust equivalent
- `lam_moi_model.py`: blocked, `fastapi` has no Rust equivalent
- `main.py`: blocked, `fastapi` has no Rust equivalent; `starlette` has no Rust equivalent
- `xac_thuc.py`: blocked, `fastapi` has no Rust equivalent
- `kenh_vao.py`: blocked, `fastapi` has no Rust equivalent
- `kham_pha.py`: blocked, Uses dynamic code (eval, new Function or computed imports)
- `so_thiet_bi.py`: blocked, `fastapi` has no Rust equivalent
- `nhat_ky.py`: blocked, `starlette` has no Rust equivalent
- `novnc.py`: blocked, `fastapi` has no Rust equivalent; `starlette` has no Rust equivalent
- `tuyen.py`: blocked, `fastapi` has no Rust equivalent; `starlette` has no Rust equivalent

Regenerate with `rust-anything map --write`. Commit this file: when the original changes upstream, the next map marks every port whose recording it outdated.
