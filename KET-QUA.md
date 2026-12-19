# KẾT QUẢ — w2a-rust-giao-dien-1219 (sửa vòng 2 theo soát Codex 2)

1. **Lỗi 1 (Cao) — `rust/may-chu/src/xac_thuc_web/mang.rs:194`**: Đã thay `la_https` bằng `xac_dinh_https` và `phan_tich_xfp`, trả `400 invalid_forwarded_proto` khi proxy tin cậy gửi `X-Forwarded-Proto` mâu thuẫn/rỗng/lạ (khi chưa có URL công khai HTTPS khớp `Host`).
   Ở `xac_thuc_web.rs`, `thiet_lap`, `dang_nhap`, `dang_nhap_2fa` gọi `xac_dinh_https(state, &req)?;` trước khi tạo phiên hay trả `Set-Cookie`; `kiem_phien` giữ trả `401` khi header mơ hồ.
   Test: `proxy_tin_cay_xfp_mau_thuan_tu_choi_cap_phien` trong `rust/may-chu/tests/xac_thuc_web.rs`.

2. **Lỗi 2 (Cao) — `rust/may-chu/src/xac_thuc_web.rs:370`**: Đã thêm `che_chuoi`/`che_chuoi_voi_khoa` trong `nhat_ky.rs` (che khoá quản trị chính xác và chuỗi token `>= 20` ký tự dạng `[A-Za-z0-9_-]`, trừ tên biến môi trường `WEB2API_...`, khớp `app/bien_loi.py`).
   Cả `ghi_canh_bao_dang_nhap_thanh_cong` và `ghi_canh_bao_dang_nhap_that_bai` che bí mật trước khi gọi `nhac_lai(..., 128)`; `KhoNhatKy::ghi` cũng che cả `tom_tat` và mọi khoá/giá trị trong `them`.
   Test: `che_chuoi_che_khoa_gia_va_giu_ten_bien_moi_truong` (`nhat_ky.rs`) và `dang_nhap_that_bai_che_bi_mat_trong_nhat_ky` (`tests/xac_thuc_web.rs`).

3. **Lỗi 3 (Cao) — `rust/may-chu/src/xac_thuc_web/nhat_ky.rs:136`**: Đã đọc `WEB2API_NHAT_KY_TOI_DA_MB` vào `CauHinhWeb::nhat_ky_toi_da_mb` (mặc định `20.0`), áp dụng `cac_tran` và đếm dòng `so_dong_cua_tep` khớp `app/nhat_ky.py`.
   Khi vượt trần mỗi tệp hoặc số dòng, `xoay_vong` xoay `.1..=.4` và xoá tệp cũ nhất nếu tổng vượt `tran_tong - tran_tep`; tính `truoc`/`bam` trước khi xoay và quét fallback `.1..=.4` khi tệp hiện tại rỗng/chưa có để giữ chuỗi băm xuyên tệp.
   Test: `cac_tran_khop_python` (`nhat_ky.rs`) và `nhat_ky_xoay_vong_theo_tran_mb_va_giu_chuoi_bam` (`tests/xac_thuc_web.rs`).

4. **Lỗi 4 (Sai hợp đồng) — `rust/may-chu/src/thoi_gian.rs:109`**: Đã thêm kiểm tra `!(1..=9999).contains(&y)` trong `parse_iso_utc_secs` để từ chối năm `0000` (khớp Python `datetime`).
   Test: unit test `parse_iso_ngay_va_phut_khong_giay` (`0000-01-01`, `0000-01-01T00:00:00Z`, `0001-01-01`, `9999-12-31`) và ca `POST /api/toi/khoa` trong `tests/xac_thuc_web.rs`.

5. **Theo dõi sau — `rust/may-chu/src/xac_thuc_web/nhat_ky.rs:78`**: Đã kiểm cả tệp đích cuối qua `duong_nhat_ky_an_toan` (`kho::duong_an_toan_trong_goc`), kiểm `symlink_metadata` trên thư mục và tệp (cả khi xoay vòng), và mở tệp đọc/ghi với `O_NOFOLLOW_OS` trên Unix cùng kiểm `metadata().is_file()`.
   Test: `#[cfg(unix)] nhat_ky_tu_choi_lien_ket_tuong_trung` trong `tests/xac_thuc_web.rs`.

## Tự soát OCR

- Số tệp soát/tổng: `4/4` tệp reviewable (`rust/may-chu/src/thoi_gian.rs`, `xac_thuc_web.rs`, `xac_thuc_web/mang.rs`, `xac_thuc_web/nhat_ky.rs`); `1` tệp test (`rust/may-chu/tests/xac_thuc_web.rs`) bị OCR loại mặc định (`default_path`) nhưng đã tự rà tay.
- Lệnh `ocr delegate preview --format json` và `ocr delegate rule --format json` đều trả mã `0`.
- Lỗi critical/high đã sửa: `0` phát hiện critical/high mới trên diff sau khi rà theo quy tắc Rust/bảo mật.
- Lỗi medium còn lại: (1) trên hệ Unix ngoài Linux/macOS/BSD phổ biến, `O_NOFOLLOW_OS` rơi về `None` nên chỉ còn lớp kiểm `symlink_metadata`; (2) `xac_dinh_https` ưu tiên `WEB2API_PUBLIC_URL` HTTPS khớp `Host` trước khi kiểm `X-Forwarded-Proto` (có chủ đích theo thiết kế); (3) `lay_admin_key` lỗi thì nuốt qua `.ok().flatten()` như `app/bien_loi.py` để vẫn ghi được nhật ký và tiếp tục che chuỗi dạng token.

## Kiểm chứng

- `git --no-pager diff --check` → mã `0` (không lỗi khoảng trắng/CRLF).
- Kiểm đường dẫn tuyệt đối trong 5 tệp đã sửa → `0` kết quả.
- `ocr delegate preview --format json` và `ocr delegate rule --format json` → mã `0`.
- `cargo` không có trong hộp cát nên chưa biên dịch/chạy test Rust; đã tự rà tay kiểu, borrow, import, `O_NOFOLLOW_OS`, `#![forbid(unsafe_code)]`, `trivial_numeric_casts` và allowlist `.gitleaks.toml`.
- Không sửa tệp Python nào; môi trường thiếu `./.venv/bin/python` nên không chạy pytest.
