# KẾT QUẢ — w2a-rust-giao-dien-1219 (Sửa vòng 1 theo soát Codex 2)

## 5 lỗi đã sửa

1. **Cao — `rust/may-chu/tests/xac_thuc_web.rs:45,314`**
   Đổi tên hàm dựng router `fn app` thành `fn tao_app` và cập nhật toàn bộ 8 lời gọi (dòng 104, 114, 188, 291, 314, 327, 463, 505) để biến `app` ở dòng 291 không che hàm.
   Đã rà bằng `grep`: không còn lời gọi `app(` nào trong tệp test.

2. **Cao — `rust/may-chu/src/xac_thuc_web/mang.rs:91,174`**
   Đổi `proxy_tin_cay` thành `Option<Vec<Mang>>` để phân biệt chưa đặt `WEB2API_TRUST_PROXY` (`None`) với CIDR hỏng (`Some(vec![])`); khi chỉ bật `WEB2API_TIN_PROXY=1` và chưa đặt `WEB2API_TRUST_PROXY`, chấp nhận `X-Forwarded-Proto: https` đơn trị (từ chối header mơ hồ `http, https` hay non-UTF-8); thêm `nhat_ky_chuoi_bam` đọc `WEB2API_NHAT_KY_CHUOI_BAM`.
   Test mới: `cau_hinh_nang_cap_tin_proxy_nhan_https_tu_proxy_khac_container` trong `rust/may-chu/tests/xac_thuc_web.rs`.

3. **Sai hợp đồng — `rust/may-chu/src/xac_thuc_web/gioi_han.rs:98`**
   Bỏ `PhamVi::DiaChi`, tách bộ đếm cặp `(IP, băm SHA-256 khoá thử)` (`khoa_cap`) và bộ đếm khoá IP (`khoa_den` khi vượt 10 khoá sai riêng biệt) cùng danh sách khoá tin cậy (`tin_cay`) khớp `app/gioi_han.py`; cập nhật `phien_quan_tri`, `thiet_lap`, `dang_nhap`, `dang_nhap_2fa`, `xac_nhan_lai` và `bo_chan`/`danh_sach`.
   Test mới/sửa: `sai_cung_mot_khoa_bearer_chi_khoa_cap_khong_chan_khoa_dung` và `ip_bi_khoa_khong_the_lach_bang_bearer_quan_tri` trong `rust/may-chu/tests/xac_thuc_web.rs`.

4. **Sai hợp đồng — `rust/may-chu/src/xac_thuc_web.rs:473`**
   Thêm `rust/may-chu/src/xac_thuc_web/nhat_ky.rs` ghi JSONL `nhat_ky/nhat_ky.jsonl` (quyền `0700`/`0600`, `luc` microsecond UTC tăng ngặt, chuỗi băm SHA-256 tương thích `app/nhat_ky.py`); khôi phục `kiem_va_ghi_nhan_thiet_bi`, trả `so_that_bai` từ `ten_dung` và ghi cảnh báo kênh `quan_tri` (thiết bị mới, sau N lần thất bại, đăng nhập thất bại không kèm mật khẩu) theo đúng thứ tự Python.
   Test: `canh_bao_dang_nhap_thiet_bi_moi_va_sau_nhieu_lan_sai` trong `rust/may-chu/tests/xac_thuc_web.rs` và tham số hoá `["python", "rust"]` cho `test_01a`–`test_01c` trong `test/test_web2api_nv57_canh_bao.py` (kèm `nhat_ky.kiem_tra_chuoi()["ok"] is True`).

5. **Sai hợp đồng dữ liệu — `rust/may-chu/src/thoi_gian.rs:92` (dùng chung cho `tu_phuc_vu.rs:202`, `xac_thuc.rs:533`, `kho.rs:661`)**
   Cập nhật `parse_iso_utc_secs` chấp nhận ngày đơn `YYYY-MM-DD` (hiểu là `00:00:00` UTC) và giờ phút không giây `YYYY-MM-DDTHH:MM`, giữ chặt kiểm ngày/tháng/giờ hợp lệ.
   Test: `parse_iso_ngay_va_phut_khong_giay` trong `thoi_gian.rs`, thêm khoá mẫu `het_han="2030-01-01"` vào `test/test_web2api_mau_du_lieu_rust.py`, và kiểm dùng/tạo/quá hạn/ngày hỏng trong `kho_python_w2a1_scrypt_phien_hai_buoc_va_chong_leo_thang_idor`.

## Kiểm chứng

- `pytest test/test_web2api_rust_giao_dien.py -q -p no:cacheprovider` → exit `0`: `4 passed, 1 skipped in 0.40s` (ca Chrome bỏ qua vì không có Chrome/binary Rust).
- `pytest test/test_web2api_bien_env_tai_lieu.py -q -p no:cacheprovider` → exit `0`: `3 passed in 0.97s`.
- `py313 -m bandit -r app modules -lll -q` → exit `0` (chỉ có cảnh báo comment `nosec` sẵn có, không phát hiện lỗi mức cao).
- `py313 -m py_compile test/test_web2api_mau_du_lieu_rust.py test/test_web2api_nv57_canh_bao.py` → exit `0`.
- Smoke test Python trực tiếp bằng `py313` (không có `pytest` trong `py313`, `pytest` hệ thống là Python 3.10 thiếu `fastapi`): `MAU_DATE_KEY_OK`, `NV57_PYTHON_SMOKE_OK` (exit `0`).
- **Chưa chạy được trong hộp cát**: `cargo check`/`cargo test`/`clippy` (không có `cargo`) và test đầu cuối Chrome/binary Rust.

## Tự soát OCR

- Lệnh: `ocr delegate preview --format json` → `total_files: 9`, `reviewable_count: 6`, `excluded_count: 3` (tệp test mặc định loại trừ); đã lấy rule qua `ocr delegate rule --format json` và soát đủ **6/6** tệp mã Rust (`thoi_gian.rs`, `xac_thuc_web.rs`, `gioi_han.rs`, `mang.rs`, `tu_phuc_vu.rs`, `nhat_ky.rs`) cùng `git --no-pager diff`.
- Lỗi critical/high đã sửa: **0** (không phát hiện `unsafe`, `unwrap()` trên đường sản xuất, giữ `MutexGuard` qua `.await`, khoá lồng 2 `Mutex`, rò bí mật vào log, hay lỗi ép kiểu số thừa).
- Lỗi medium còn lại:
  1. `rust/may-chu/src/xac_thuc_web/nhat_ky.rs`: ghi tệp JSONL đồng bộ dưới `std::sync::Mutex` trong handler async (cùng khuôn mẫu `kho_web.rs`; nên chuyển sang `spawn_blocking` ở đợt tối ưu sau).
  2. `rust/may-chu/src/xac_thuc_web/nhat_ky.rs`: chưa kiểm `symlink_metadata` riêng cho `nhat_ky.jsonl` (thư mục cha `nhat_ky` đã kiểm qua `duong_an_toan_trong_goc` và đặt quyền `0700`).
  3. `rust/may-chu/src/xac_thuc_web.rs`: `ghi_canh_bao_dang_nhap_that_bai` chưa giới hạn tần suất 1 dòng/phút/IP cho tên đăng nhập không hợp lệ như `app/tuyen.py:2689` (dù chuỗi đã làm sạch và không chứa mật khẩu).

## Bảo mật (ghi chú ngắn)

- Không thêm biến `WEB2API_*` mới, không thêm crate mới, không chứa khoá thật hay đường dẫn tuyệt đối.
- Tên test bảo mật mới/cập nhật: `cau_hinh_nang_cap_tin_proxy_nhan_https_tu_proxy_khac_container`, `sai_cung_mot_khoa_bearer_chi_khoa_cap_khong_chan_khoa_dung`, `ip_bi_khoa_khong_the_lach_bang_bearer_quan_tri`, `canh_bao_dang_nhap_thiet_bi_moi_va_sau_nhieu_lan_sai`, `kho_python_w2a1_scrypt_phien_hai_buoc_va_chong_leo_thang_idor`.
