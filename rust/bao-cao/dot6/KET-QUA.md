# Kết quả Đợt 6 — Ghi hành vi bộ chuyển tiếp & vòng đời stream

- **Hợp đồng**: `rust/bao-cao/dot6/HOP-DONG.md` (nơi gọi `app/` + 19 tệp `modules/`, chữ ký hàm, ranh giới thuần vs I/O).
- **Bộ ghi hành vi**: `rust/ghi_chuyen_tiep.py` (`TransportGia` + `LuongByteGia` + đồng hồ giả `1700000000.0`, 100% xác định).
- **Tổng số ca (`rust/evidence/dot6/tong_hop.json`)**: **93 ca** gồm 3 tệp:
  - `chuyen_tiep_chat.json`: **40 ca** (1 khoá: 12, 2 khoá: 14, 3 khoá: 14) — `200_thuong` (3), `200_stream` (3), `400_khoa_sai` (6), `404_model` (5), `429_han_muc` (4), `401_403_khoa_hong` (4), `5xx_va_mang` (5), `dut_giua_luong` (3), `cham_timeout` (4), `khach_huy` (3).
  - `chuyen_tiep_nhi_phan.json`: **24 ca** (1 khoá: 8, 2 khoá: 9, 3 khoá: 7) — `nhi_phan_200` (3), `nhi_phan_dut_giua_luong` (3), `nhi_phan_khach_huy` (3), `kha_nang_cach_ly_va_phan_xu` (15).
  - `combo_da_nguon.json`: **29 ca** (2 nguồn: 14, 3 nguồn: 15) — `200_thuong` (2), `200_stream` (2), `400_phan_xu` (3), `404_413_501` (2), `429_ha_bac` (2), `401_403_mo_ngay` (2), `5xx_cau_chi` (2), `khong_chan_lua_chon_cuoi` (2), `loc_sach_thu_danh_sach_goc` (2), `dut_sau_byte_dau` (2), `qua_tran_timeout` (2), `khach_huy` (4), `combo_boc_chuyen_tiep_nhieu_khoa` (2).
- **Bất biến đã khoá (`test/test_dot6_ghi_luong.py`)**:
  - Không đổi khoá/nguồn sau byte đầu (`chat` SSE, `noi` nhị phân, `BoDieuPhoiCombo` stream).
  - Mọi khoá/bước cùng 400 hoặc 404 ⇒ trả nguyên văn đã che khoá, không đánh dấu ai (đối chứng 400→200, 404→200).
  - Không chặn lựa chọn cuối (`chat` 404 vẫn thử khi mọi khoá trong `_khong_co`; combo thử bước mở cầu chì & lọc sạch).
  - Client huỷ ⇒ `aclose` upstream (`LuongSSE`, `_luong_sse_chuan_hoa`, `LuongNhiPhan`, `doc_phan_hoi_co_tran`, `BoDieuPhoiCombo`).
  - Bổ sung: `5xx`/mạng thử tối đa 1 khoá thêm, nhị phân 256 byte khớp SHA-256, header chỉ giữ `content-type`, timeout 504, kiểm evidence sạch.
- **Kiểm chứng**: `pytest` `test_dot6_ghi_luong.py` **36 passed**; kèm 5 tệp hồi quy liên quan **155 passed**; `bandit -lll` **0 issues**.
- **Đề xuất thứ tự port Rust (đợt 6b)**: (1) tiện ích thuần + phân loại/chuẩn hoá lỗi + `lay_khoa_phien`/`_cat_duong` → (2) tách khung SSE thuần (`_luong_sse_chuan_hoa`) → (3) máy trạng thái sans-I/O `ChuyenTiepOpenAI` (`chat`/`goi_kha_nang`) → (4) máy trạng thái `BoDieuPhoiCombo`.
- **Lỗi/bẫy ghi nhận trong `app/` (KHÔNG tự sửa)**:
  - `L1`: `doc_phan_hoi_co_tran` trong `chat`/`goi_kha_nang` chưa bắt `httpx.HTTPError` khi đọc thân.
  - `L2`: `chat()` khi mọi khoá đang nghỉ do 401/403/400 vẫn trả 429 `rate_limit_exceeded` (khác `_loi_het_khoa` phân biệt 403).
  - `L3`: `LuongNhiPhan.aclose()` thiếu cờ `_da_dong`; `__anext__` không tự bắt `CancelledError` (dựa tầng bọc ngoài).
  - `L4`: `ChuyenTiepOpenAI.chat(stream=True)` + `BoDieuPhoiCombo._thu` coi gói lỗi `stream_interrupted` ở khúc 1 là byte đầu hợp lệ nên không chuyển bước kế.
  - `L5`: `BoDieuPhoiCombo._thu` trộn `time.monotonic()` với `han` lấy từ `loop.time()`.
- **Tự soát OCR**: `ocr delegate preview --format json` (7 tệp: 5 reviewable, 2 excluded) + `ocr delegate rule`. Đã soát **5/5** reviewable + **2/2** excluded (**7/7** tệp). Sửa 1 `medium` (bỏ chuỗi đường dẫn máy cứng trong `test_dot6_ghi_luong.py`) + 2 `low` (annotation `_tao_spec_phan_hoi` và import thừa trong `ghi_chuyen_tiep.py`). Còn lại: **0 critical, 0 high, 0 medium**.

## 6b bước 1 — Port Rust các hàm thuần (nhóm A+B)

- **Đơn vị & cầu nối**: `app/chuyen_tiep_thuan.py`, adapter `app/rust_chuyen_tiep_thuan.py` (cờ `WEB2API_RUST_CHUYEN_TIEP_THUAN` mặc định **off**), gắn vào `app/chuyen_tiep.py`, `app/combo.py`, `app/kham_pha.py`; crate `rust/chuyen-tiep-thuan-rs/` (PyO3 `abi3-py39`, `#![forbid(unsafe_code)]`).
- **Các hàm đã port (9 hàm nhóm A+B)**:
  - `ds_khoa`, `lam_sach_content_type`, `lam_sach_ten_tep`, `phan_loai_loi_mac_dinh`, `phan_loai`, `cat_duong`, `che_khoa`, `nhan_khoa`, `doc_retry_after_so` (phần parse số giây của `doc_retry_after`).
- **Hàm/nhánh loại khỏi port trực tiếp ở bước 1**:
  - Nhánh ngày HTTP của `doc_retry_after` (`email.utils.parsedate_to_datetime`): giữ ở Python vì phụ thuộc bộ phân tích ngày RFC 2822/email của CPython và cách xử lý kiểu không-chuỗi khác nhau giữa `app/chuyen_tiep.py` và `app/combo.py` (Rust chỉ đảm nhận đường số `doc_retry_after_so`, trả `None` để Python chuyển sang `parsedate_to_datetime`).
- **Phần hoãn (chưa port ở bước 1)**:
  - Các hàm thuần còn lại: `iso`, `tieu_de_cho_khach`, `doi_model`, `tra_loi_json`, `lay_khoa_phien`, `loi_va_loai`, và các hàm đọc biến môi trường (`phan_hoi_toi_da_mb`, `phan_hoi_toi_da_bytes`, `phan_hoi_toi_da_giay`, `_so_env`, `sse_giu_giay`, `sse_dem_toi_da_bytes`).
  - Nhóm C (máy trạng thái sans-I/O `ChuyenTiepOpenAI`, `BoDieuPhoiCombo`) và Nhóm D (`BoDemSSE`, `_su_kien_loi`) chuyển sang các bước 2–4 của đợt 6b.
- **Script chuẩn bị cho máy có cargo**: `rust/build-extensions.sh` (đã thêm `chuyen-tiep-thuan-rs`), `rust/tao_inputs_chuyen_tiep_thuan.py` (711 ca đầu vào tổng hợp; `rust-anything 4.1.0` không hỗ trợ `$utf16`/surrogate lẻ nên kiểm surrogate trực tiếp trong pytest/cargo test), `rust/check_shadow_chuyen_tiep_thuan.py`, `rust/kiem_pytest_dot6.py`, `rust/chuyen-tiep-thuan-rs/shadow/chuyen_tiep_thuan_shadow.py`.
- **Bộ record từ Python thật (`rust-anything record` với `--inputs` + `--from-tests`)**: `rust/chuyen-tiep-thuan-rs/cases.jsonl` **3.248 ca** (**360 ngoại lệ**): `ds_khoa` 208, `lam_sach_content_type` 454, `lam_sach_ten_tep` 578, `phan_loai_loi_mac_dinh` 209, `phan_loai` 205, `cat_duong` 345, `che_khoa` 427, `nhan_khoa` 408, `doc_retry_after_so` 414. Không chứa đường dẫn máy thật hay `$utf16` giả.
- **Lệnh chạy kiểm định trên máy có cargo**:
  - `source rust/env.sh && cargo test -j 4 --manifest-path rust/chuyen-tiep-thuan-rs/Cargo.toml`
  - `rust-anything gate rust/chuyen-tiep-thuan-rs --json && bash rust/build-extensions.sh`
  - `rust-anything diff rust/chuyen-tiep-thuan-rs --json && python rust/check_shadow_chuyen_tiep_thuan.py`
  - `python rust/kiem_pytest_dot6.py focused --timeout 120`
- **Kiểm chứng thật trong hộp cát** (mode `off`, chưa dựng `_native.so`):
  - `test/test_rust_chuyen_tiep_thuan.py` + `test/test_dot6_ghi_luong.py`: **54 passed, 1 skipped** (skip `test_new_executes_rust` do chưa có `_native.so`), exit 0; các tệp hồi quy `test_web2api_combo.py` (57 passed), `test_web2api_model.py` (9 passed), `test_web2api_giao_thuc_1.py` (71 passed), `test_web2api_bien_loi.py` (45 passed, 1 skipped), `test_web2api_readme.py` (8 passed), `test_web2api_nv45_a_nuot_loi.py` (1 passed), `test_web2api_chuan_loi.py` (8 passed), `test_web2api_chuyen_tiep_nhi_phan.py` (35 passed), `bandit -r app modules -lll -q` (exit 0). Riêng `test/test_rust_dot2_hoi_quy.py`: **10 passed, 2 failed** (`test_str_subclass_cannot_override_encode` đòi `_native.so` của `loi-openai-rs` từ đợt 2 vốn chưa dựng trong worktree).
- **Chưa chạy được trong hộp cát**: không có `cargo`/`rustc` nên chưa dựng `_native.so`, chưa chạy `cargo test`, `rust-anything diff/gate`, `check_shadow_chuyen_tiep_thuan.py` và `kiem_pytest_dot6.py` mode `shadow`/`new`.
- **Tự soát OCR**: `ocr delegate preview --format json` (28 tệp: 18 reviewable, 10 excluded) + `ocr delegate rule --format json` + `git --no-pager diff`. Đã soát **18/18** reviewable + **10/10** excluded (**28/28** tệp). Sửa 1 `high` (đổi chuỗi test giả có tiền tố khoá nhạy cảm trong `rust/chuyen-tiep-thuan-rs/src/port.rs` sang `khoa-gia-000090ab` tránh vướng gitleaks ngoài `test/`), 1 `medium` (đồng bộ số liệu `KET-QUA.md` với `cases.jsonl` đã record), 1 `low` (bổ sung `test_web2api_chuyen_tiep_nhi_phan.py` vào `FOCUSED` của `rust/kiem_pytest_dot6.py`). Còn lại: **0 critical, 0 high, 0 medium**.
