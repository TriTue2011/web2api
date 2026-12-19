# KẾT QUẢ — w2a-rust-giao-dien-1219 (sửa vòng 3 theo soát Codex 2)

1. **Lỗi 1 (Cao) — `rust/may-chu/src/xac_thuc_web/mang.rs:196`**: Đã bỏ `.filter(|s| !s.is_empty())` và biến `co_phan` trong `phan_tich_xfp`, nên phần tử rỗng (`http,`, `,http`, `https, , https`, `""`) đều trả `TrangThaiXfp::MoHo` → `400 invalid_forwarded_proto`, không có `Set-Cookie`.
   Test: bổ sung 4 ca `phan_tu_rong_cuoi`, `phan_tu_rong_dau`, `phan_tu_rong_giua`, `header_rong` vào `proxy_tin_cay_xfp_mau_thuan_tu_choi_cap_phien` trong `rust/may-chu/tests/xac_thuc_web.rs`.

2. **Lỗi 2 (Cao) — `rust/may-chu/src/xac_thuc_web/nhat_ky.rs:438` (nguồn gọi `rust/may-chu/src/xac_thuc_web.rs:367`)**: Đổi `ghi_canh_bao_dang_nhap_that_bai` nhận `Option<&str>`: `dang_nhap` chỉ truyền `nd.ten_dang_nhap` từ tài khoản đã tra được trong `kho_web` (`None` → ghi cố định `"…"` ở cả `tom_tat` lẫn `them.ten_dang_nhap`); `dang_nhap_2fa` truyền `Some(nd.ten_dang_nhap.as_str())`.
   Giữ `che_chuoi`/`che_chuoi_voi_khoa` trong `nhat_ky.rs` làm lớp phòng thủ chung cho các sự kiện khác.
   Test: cập nhật `dang_nhap_that_bai_che_bi_mat_trong_nhat_ky` kiểm `khoa_sk`, `KHOA_QT_GIA`, `khoa_ngan` (< 20 ký tự), `khoa_giong_env` (dạng biến môi trường), `khoa_co_cach` đều ra `"…"`, và ca tài khoản thật `admin-mau` vẫn ghi đúng định danh chuẩn.

3. **Lỗi 3 (Sai hợp đồng) — `rust/may-chu/src/xac_thuc_web/nhat_ky.rs:340`**: Tính `cac_tran` trước khi băm; thêm `PHAN_THEM_BAM_BYTES`, `co_du_kien`, `cat_theo_ky_tu` và `gioi_han_co_ban_ghi` gỡ dần khoá lớn nhất trong `them` rồi cắt `tom_tat` bằng tìm kiếm nhị phân theo biên ký tự UTF-8 (kèm `'…'`) trước khi tính `bam`.
   Thêm chốt phòng thủ lớp hai bỏ qua bản ghi nếu `raw.len()` (đã gồm `bam` và `\n`) vẫn vượt `tran_tep`.
   Test: `gioi_han_co_ban_ghi_giu_nguyen_ban_ghi_nho_va_cat_khi_khong_bam` và `ban_ghi_vuot_tran_duoc_cat_truoc_khi_bam_va_giu_tran_byte` (`0.001` MB, tên/chi tiết Unicode dài, kiểm từng tệp `<= 512`, tổng `<= 1048`, chuỗi băm liền mạch).

## Tự soát OCR

- Số tệp soát/tổng: `3/3` tệp reviewable (`rust/may-chu/src/xac_thuc_web.rs`, `rust/may-chu/src/xac_thuc_web/mang.rs`, `rust/may-chu/src/xac_thuc_web/nhat_ky.rs`); `1` tệp test (`rust/may-chu/tests/xac_thuc_web.rs`) bị OCR loại mặc định (`default_path`) nhưng đã tự rà tay.
- `ocr delegate preview --format json` và `ocr delegate rule --format json` đều trả mã `0`.
- Lỗi critical/high đã sửa: `0` phát hiện critical/high mới trên diff.
- Lỗi medium còn lại (không chặn): (1) `gioi_han_co_ban_ghi` kiểm `co_du_kien` lặp lại ngay đầu `loop` và gọi `serde_json::to_vec` trong `max_by_key` (giới hạn `<= 20` khoá trong `them`); (2) khi `tran_tep` quá nhỏ hơn cả phần khung JSON tối thiểu, bản ghi được bỏ qua kèm cảnh báo thay vì phá trần; (3) tài khoản đã tắt có trong kho vẫn ghi `nd.ten_dang_nhap` ở nhật ký quản trị khi sai mật khẩu (phản hồi HTTP vẫn đồng nhất 401).

## Kiểm chứng

- `git --no-pager diff --check` → mã `0` (không lỗi khoảng trắng/CRLF).
- Kiểm đường dẫn tuyệt đối của máy chủ trên 4 tệp Rust đã sửa và `KET-QUA.md` → `0` kết quả.
- `ocr delegate preview --format json` và `ocr delegate rule --format json` → mã `0`.
- `cargo` không có trong hộp cát nên chưa biên dịch/chạy test Rust; đã rà tay kiểu, borrow, `Option`/`Result`, `#![forbid(unsafe_code)]`, `trivial_numeric_casts`, thứ tự khoá `BTreeMap` và allowlist `.gitleaks.toml`.
- Không sửa tệp Python nào; `./.venv/bin/python` không có trong hộp cát nên không chạy pytest.
