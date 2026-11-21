# Báo cáo soát mã độc lập — Tính năng «đăng nhập AI tự động» (`web2api`)

KẾT QUẢ: Bản thay đổi cải thiện rõ rệt ở ba điểm: đưa chốt/ngân sách bền theo danh tính (`gan_danh_tinh`, `giu_luot`) vào lõi, chuẩn hoá mã quan sát theo danh sách trắng (`nguon_loi`/`nguyen_nhan`/`tang_chi_tiet`) chống lộ chuỗi thô của module, và gỡ bước tự điền 2FA lẫn `vuot_thu_thach_toi_da` ở các module `*-web`. Tuy nhiên, **chưa đạt ngưỡng an toàn để gộp** vì còn 3 lỗi mức **CAO** trực tiếp trong phần vừa sửa: (1) cơ chế mới `cho_phep_tiep_tuc=True` + `_co_the_tiep_tuc_sau_can_nguoi` vừa tạo vòng lặp thử lại vô hạn khi tầng `(b)` bị bỏ qua hoặc lỗi hạ tầng, vừa làm kẹt vĩnh viễn cờ `can_nguoi=True` sau khi khôi phục thành công; (2) điều kiện xác nhận phiên sống mới ở `xoa_can_nguoi_route` khoá chết đường gỡ `can_nguoi` thủ công cho cả 4 module `chatgpt-web`, `claude-web`, `gemini-web`, `grok-web`; và (3) `grok-web` bỏ sót kiểm tra tín hiệu `thu_thach_truy_cap`/`cloudflare` trong luồng đăng nhập trực tiếp sau khi gỡ `vuot_thu_thach_toi_da` (đồng thời làm gãy bộ test NV90 cũ và `test_nv197a_do_kho_tai_khoan.py:301`). Bên cạnh đó còn nhiều điểm yếu mức **TRUNG** về bỏ sót bắt ngoại lệ `bam("dang_nhap")`, lộ chi tiết ngoại lệ/`hatch_token` trong `muse2api`, đường `may-dang-nhap` vẫn chuyển `totp_secret` sang dịch vụ ngoài, thiếu đồng bộ kiểm chứng email/lưu bền ở tầng `(b)` của 3 module web, và 3 điểm mù test nghiêm trọng.

---

## Phát hiện

### CAO

- **P1 — `cho_phep_tiep_tuc=True` mở vòng lặp thử lại vô hạn và làm kẹt vĩnh viễn trạng thái `can_nguoi=True` dù đã khôi phục thành công**
  - **Vị trí:** `app/khoi_phuc_phien.py:1276-1284`, `app/khoi_phuc_phien.py:1299-1302`, `app/khoi_phuc_phien.py:1361-1369`, `app/khoi_phuc_phien.py:1705-1718`, `app/khoi_phuc_phien.py:1756-1759`, `app/khoi_phuc_phien.py:1868-1881`, `app/khoi_phuc_phien.py:1913-1926`, `app/khoi_phuc_phien.py:2024-2031`; `app/tu_lam_moi.py:186-189`, `app/tu_lam_moi.py:223-225`, `app/tu_lam_moi.py:388`.
  - **Mô tả:** `_co_the_tiep_tuc_sau_can_nguoi()` cho phép vượt chốt `can_nguoi` bất cứ khi nào `ma_ly_do == "khong_tu_khoi_phuc_duoc"` (`_MA_LY_DO_MAC_DINH`) và `hong_b_lien_tiep < 2`, và `tu_lam_moi.bao_loi_phien()` luôn truyền `cho_phep_tiep_tuc=True`. Đồng thời, nhánh thành công của tầng `(a)` và tầng `(b)` chỉ gọi `_dat_lai_hong_b()` (`hong_b_lien_tiep=0`) mà không xoá `can_nguoi`.
  - **Vì sao là lỗi (kịch bản tái hiện):**
    1. *Vòng lặp vô hạn:* Một tài khoản hết hạn phiên (tầng `a` trả 401), nhưng tầng `(b)` bị bỏ qua (`thieu_mat_khau`, `anh_xa_thieu`, `cau_hinh_thieu`, `khong_ho_tro`, hoặc giành trình duyệt lỗi ở `1868-1881`) hoặc tầng `(b)` đã submit nhưng lỗi mạng/5xx ở bước xác nhận phiên nên `ghi_ket_qua_dang_nhap` (`1361-1364`) không tăng `hong_b_lien_tiep`. Không có khoá dự phòng ở tầng `(c)` nên tầng `(d)` ghi `can_nguoi=True, ma_ly_do="khong_tu_khoi_phuc_duoc"` trong khi `hong_b_lien_tiep` vẫn là `0 < 2` và `ngung_tu_dang_nhap=False`. Cứ mỗi `nghi_giay()` (300 giây, nằm trong RAM nên khởi động lại container là chạy ngay), mỗi lỗi chat gọi `bao_loi_phien` đều qua được `_co_the_tiep_tuc_sau_can_nguoi() == True` và lặp lại vô hạn — gọi nhà cung cấp, spam nhật ký/noVNC, thậm chí submit lại mật khẩu vô hạn nếu lỗi sau submit thuộc nhóm hạ tầng/5xx.
    2. *Kẹt vĩnh viễn `can_nguoi=True`:* Ở lượt 1, tầng `(b)` sai mật khẩu 1 lần (`hong_b_lien_tiep=1`), tầng `(d)` đặt `can_nguoi=True, ma_ly_do="khong_tu_khoi_phuc_duoc"`. Ở lượt 2, `bao_loi_phien` (`cho_phep_tiep_tuc=True`) chạy lại và **thành công** ở tầng `(a)` (`1705-1718`) hoặc tầng `(b)` (`1913-1926`). Engine chỉ gọi `_dat_lai_hong_b` (`1368-1369`) mà giữ nguyên `can_nguoi=True` trên đĩa. Từ đó về sau, dù tài khoản đã sống, `VongTuLamMoi` (`app/tu_lam_moi.py:388`), `POST /api/tai-khoan/khoi-phuc` (`cho_phep_tiep_tuc=False`), `lam_moi_jwt`, MCP và `/da-luu/{id}/dang-nhap` đều chặn vĩnh viễn tài khoản này. (Riêng `chatgpt-web` khi xoay `kq.khoa_moi` ở `1921-1922` cũng không gọi `gan_danh_tinh` cho `khoa_moi`, khiến khi liên kết danh tính sau đó `khoa_moi` thừa hưởng luôn trạng thái `can_nguoi=True` bị kẹt.)
  - **Gợi ý sửa:** Tách hẳn trạng thái «còn lượt trong ngân sách» khỏi `can_nguoi` (chỉ đặt `can_nguoi` khi thực sự hết ngân sách hoặc gặp thử thách cần người, thêm bộ đếm bền cho các lần rơi tầng `d` không qua tầng `b`, và xoá `can_nguoi` khi khôi phục thành công ở đúng đường được phép tiếp tục).

- **P2 — `xoa_can_nguoi_route` khoá chết đường khôi phục thủ công cho cả 4 module `*-web`**
  - **Vị trí:** `app/tuyen.py:5830-5839`; `app/khoi_phuc_phien.py:74`; `modules/chatgpt-web/module.py:974-976, 1170-1200`; `modules/claude-web/module.py:762-805`; `modules/gemini-web/module.py:231-233, 983-1000`; `modules/grok-web/module.py:1059-1099`.
  - **Mô tả:** Khi `tt["tinh_huong"] is None` và module có cả `danh_tinh_id_cua` lẫn `lam_moi_phien`, `POST /api/tai-khoan/khoi-phuc/xoa-can-nguoi` bắt buộc `module.lam_moi_phien(khoa)` trả thành công mới cho xoá `can_nguoi`, nếu không sẽ trả `409 chua_xac_nhan_phien`.
  - **Vì sao là lỗi (kịch bản tái hiện):** Một tài khoản `chatgpt-web`, `claude-web`, `gemini-web` hoặc `grok-web` gặp CAPTCHA/2FA hoặc 2 lần hỏng tầng `(b)` nên vào `can_nguoi=True, tinh_huong=None`. Quản trị làm đúng hướng dẫn (`app/khoi_phuc_phien.py:74`): mở noVNC đăng nhập tay vào Firefox (hoặc sửa lại mật khẩu đúng trong Khu tài khoản), rồi bấm «Đã xử lý xong» gọi `/api/tai-khoan/khoi-phuc/xoa-can-nguoi`. Vì cả 4 module giờ đều đã có `danh_tinh_id_cua`, route gọi `lam_moi_phien(khoa)`. Nhưng khác với `muse2api` (có `_bo_lam_moi_cookie` tự đọc cookie mới từ Firefox), `lam_moi_phien(khoa)` của cả 4 module `*-web` chỉ kiểm tra lại **token/cookie CŨ đã hết hạn** trong bộ nhớ module — không bao giờ đọc phiên mới từ Firefox hay chạy đăng nhập lại. Kết quả là `lam_moi_phien(khoa)` luôn trả 401 và route trả `409 chua_xac_nhan_phien` mãi mãi, làm tài khoản bị khoá chết không có cách gỡ chốt qua API. Ngoài ra, `xoa_can_nguoi_route` không giữ `giu_luot` nên có thể đua với lượt khôi phục đang chạy.
  - **Gợi ý sửa:** Bọc `xoa_can_nguoi_route` trong `giu_luot` và chỉ đòi xác nhận `lam_moi_phien` sau khi có bước kéo/nạp lại phiên mới từ hồ sơ trình duyệt (hoặc cho phép gỡ chốt khi quản trị đã cập nhật mật khẩu/đăng nhập tay với module không tự đọc cookie ở tầng `a`).

- **P3 — `grok-web` bỏ lọt tín hiệu `thu_thach_truy_cap` và `cloudflare` ở luồng đăng nhập trực tiếp sau khi gỡ `vuot_thu_thach_toi_da` (và làm gãy test NV90)**
  - **Vị trí:** `modules/grok-web/module.py:773-776`, `modules/grok-web/module.py:818-858`, `modules/grok-web/module.py:870-919`; `app/khoi_phuc_phien.py:572-583`; `test/test_web2api_nv90_grok_cloudflare.py:177-194, 293-328`.
  - **Mô tả:** Bản vá gỡ lời gọi `vuot_thu_thach_toi_da` khỏi `modules/grok-web/module.py` nhưng không thêm `"thu_thach_truy_cap"` và `"cloudflare"` vào `_TIN_HIEU_CAN_NGUOI_BO_SUNG` (`773-776`) hay `_co_tin_hieu_can_nguoi_khac_2fa` (`818-832`), trong khi `la_captcha_chu` (`app/khoi_phuc_phien.py:581`) chỉ kiểm `"captcha"`.
  - **Vì sao là lỗi (kịch bản tái hiện):** Khi đăng nhập trực tiếp email/mật khẩu cho `grok-web` (qua `dang_nhap`, `khoi_phuc_tu_dong`, hoặc gọi `dang_nhap_tu_dong` trực tiếp không qua tiền kiểm của engine) mà trình duyệt trả tín hiệu `{"thu_thach_truy_cap"}` hoặc `{"cloudflare"}`, cả `_kiem_captcha_som` (`877`) lẫn hai chốt dòng `885` và `917` đều trả `False`. Thay vì dừng `can_nguoi`, module vẫn gọi `dien("email")`, `bam("tiep_tuc")`, `dien("mat_khau")`, `bam("dang_nhap")` thẳng lên trang chặn Cloudflare. Đồng thời, `test/test_web2api_nv90_grok_cloudflare.py:177-194, 293-328` chưa được cập nhật và vẫn khẳng định `vuot_thu_thach` được gọi 3 lần (sẽ thất bại khi chạy).
  - **Gợi ý sửa:** Bổ sung `"thu_thach_truy_cap"` và `"cloudflare"` vào `_TIN_HIEU_CAN_NGUOI_BO_SUNG` ở `modules/grok-web/module.py:773-776` và cập nhật `test_web2api_nv90_grok_cloudflare.py` theo ranh giới dừng ngay ở `can_nguoi`.

### TRUNG

- **P4 — Ngoại lệ từ `trinh_duyet.bam("dang_nhap")` không được bắt trong `chatgpt-web`, `gemini-web`, `grok-web`, gây 500 và bỏ sót kế toán ngân sách**
  - **Vị trí:** `modules/chatgpt-web/module.py:1050-1059`; `modules/gemini-web/module.py:612-621`; `modules/grok-web/module.py:895-907` (đối chiếu `modules/claude-web/module.py:388-391`); `app/tuyen.py:4769-4776`; `app/kho_tai_khoan.py:2263-2280`.
  - **Mô tả:** `await trinh_duyet.bam("dang_nhap")` bị tách ra khối `else:` không có `try/except` bọc riêng ở 3 module trên (khác với `claude-web` đã bọc riêng).
  - **Vì sao là lỗi (kịch bản tái hiện):** Nếu `bam("dang_nhap")` ném `TimeoutError` hoặc `LoiDichVu` (lúc form có thể đã gửi), ngoại lệ văng thẳng ra caller: ở `app/tuyen.py:4770` làm nổ HTTP 500 trước dòng `4776` (`ghi_ket_qua_dang_nhap`); ở `app/kho_tai_khoan.py:2264` bị `except Exception` dòng `2275` bắt mất trước dòng `2271` (`kp.ghi_ket_qua_dang_nhap`) nên lượt submit hỏng không được cộng vào `hong_b_lien_tiep`, cho phép thử lại vượt ngưỡng 2 lần.
  - **Gợi ý sửa:** Bọc `await trinh_duyet.bam("dang_nhap")` trong `try/except Exception` riêng trả `KetQuaDangNhap(False, ma_loi="loi_module")` giống `modules/claude-web/module.py:388-391`.

- **P5 — Tầng `(b)` của `claude-web`, `gemini-web`, `grok-web` không kiểm chứng email chủ phiên, không thay thế khoá cũ bền trên đĩa và không trả `khoa_moi`**
  - **Vị trí:** `modules/claude-web/module.py:414-417, 807-825`; `modules/gemini-web/module.py:644-646, 1002-1025`; `modules/grok-web/module.py:919, 1101-1129`; `app/tu_lam_moi.py:231-234` (đối chiếu `modules/chatgpt-web/module.py:1081-1091, 1218-1220`).
  - **Mô tả:** Chỉ `chatgpt-web` kiểm khớp `me["email"] == email`, gọi `_thay_token_jwt` ghi bền vào kho cấu hình và trả `khoa_moi`. Ba module web còn lại chỉ thêm cookie mới vào danh sách trong RAM và trả `KetQuaKhoiPhuc(True, tang="b")` với `khoa_moi=None`.
  - **Vì sao là lỗi (kịch bản tái hiện):** (1) Nếu hồ sơ trình duyệt đang có sẵn phiên của tài khoản khác (nhất là nhánh SSO Google ở `grok-web:1107-1112` hay `tai_dung_ho_so`), ba module này đọc cookie và gán thành công mà không xác minh email khớp `tai_khoan.email`, dễ lẫn tài khoản; (2) vì không thay khoá cũ và không trả `khoa_moi`, `app/tu_lam_moi.py:232` gọi `_danh_dau_khoe(module, khoa)` cho **khoá cũ đã chết**, còn phiên mới chỉ nằm trong RAM và biến mất sau khi khởi động lại.
  - **Gợi ý sửa:** Áp dụng đúng quy trình của `chatgpt-web` cho `claude-web`, `gemini-web`, `grok-web`: xác minh danh tính phiên mới (khi giao thức có endpoint), thay khoá cũ bền vào kho cấu hình và trả `khoa_moi` trong `KetQuaKhoiPhuc`.

- **P6 — Đường `may-dang-nhap` vẫn chuyển `totp_secret` sang dịch vụ ngoài để tự động điền 2FA (và còn mã chết `vuot_thu_thach_toi_da`/`_xu_ly_2fa`)**
  - **Vị trí:** `modules/may-dang-nhap/module.py:1457, 1544-1546, 1588-1590, 1681-1682, 1721-1723`; `app/tuyen.py:4643-4647, 4769-4776`; mã chết tại `app/khoi_phuc_phien.py:466, 554-564, 569, 586-637` và `_xu_ly_2fa` tại `modules/chatgpt-web/module.py:807`, `modules/claude-web/module.py:927`, `modules/gemini-web/module.py:379`, `modules/grok-web/module.py:1238`.
  - **Mô tả:** Dù 4 module `*-web` đã ngừng gọi `_xu_ly_2fa` và `grok-web` đã ngừng gọi `vuot_thu_thach_toi_da`, route `/api/tai-khoan/da-luu/{id}/dang-nhap` vẫn cho phép chạy executor `may-dang-nhap`, và module này rút khoá TOTP gốc (`BiMatTam.lay(totp)`) gửi sang dịch vụ ngoài (`POST /v1/accounts/saved` với trường `totp_secret`) để tự điền mã 2FA.
  - **Vì sao là lỗi (kịch bản tái hiện):** Khi quản trị lưu tài khoản có `totp_secret` và kích hoạt đăng nhập qua `may-dang-nhap`, khoá TOTP gốc bị đẩy sang dịch vụ ngoài để tự vượt bước 2FA — vi phạm gián tiếp ranh giới cứng «KHÔNG vượt/tự điền 2FA». Ngoài ra, `vuot_thu_thach_toi_da` trong lõi vẫn còn nguyên hợp đồng và docstring khuyến khích `TrinhDuyetThat` tự bấm ô thử thách (`app/khoi_phuc_phien.py:604-608`).
  - **Gợi ý sửa:** Ngừng gửi `totp_secret` trong `modules/may-dang-nhap/module.py`, đồng thời xoá bỏ mã chết `vuot_thu_thach`/`vuot_thu_thach_toi_da` ở lõi và các hàm `_xu_ly_2fa` còn sót trong 4 module web.

- **P7 — Hàm công khai `khoi_phuc_theo_tang_c2a` vượt qua toàn bộ chốt `giu_luot`/`ly_do_dung`/ngân sách 2 lỗi và không xoá `BiMatTam` trong `finally`**
  - **Vị trí:** `app/khoi_phuc_phien.py:2072-2199` (cụ thể `2105-2110, 2140-2179`).
  - **Mô tả:** `khoi_phuc_theo_tang_c2a` không đi qua `giu_luot`, không kiểm `can_nguoi`/`ngung_tu_dang_nhap`, không gọi `ghi_ket_qua_dang_nhap`, chỉ dùng debounce trong RAM `_LAN_KHOI_PHUC_THEO_KHOA`, và không có khối `finally` gọi `tai_khoan.mat_khau.xoa()`.
  - **Vì sao là lỗi (kịch bản tái hiện):** Nếu bất kỳ đường gọi nào dùng `khoi_phuc_theo_tang_c2a`, nó có thể bỏ qua chốt `can_nguoi` và ngân sách 2 lần hỏng (và lặp lại sau mỗi lần khởi động lại); hơn nữa nếu lượt dừng sớm ở debounce (`2109`), T0 (`2142, 2147`), T1 (`2159, 2161`) hoặc bị `CancelledError` lúc `asyncio.sleep(T1_NGHI_GIAY)` (`2154`), `tai_khoan.mat_khau` không bị xoá khỏi bộ nhớ đệm. (Hiện chưa thấy mã sản xuất trong `app/` hay `modules/` gọi hàm này — chỉ có 3 tệp test gọi — nhưng nó vẫn là API công khai của lõi.)
  - **Gợi ý sửa:** Bọc `khoi_phuc_theo_tang_c2a` qua `giu_luot`, `ghi_ket_qua_dang_nhap` và `try...finally` xoá `mat_khau`, hoặc loại bỏ nếu không còn dùng ngoài test.

- **P8 — Rủi ro lộ `hatch_token` / ngoại lệ thô qua `str(e)` trong `muse2api` và bỏ sót xoá `BiMatTam` khi `kiem_khoa` lỗi**
  - **Vị trí:** `modules/muse2api/protocol.py:104, 125, 150, 182-183, 191, 209-210, 310, 317, 326`; `modules/muse2api/module.py:346, 369, 374, 431`; `app/khoi_phuc_phien.py:258, 1581-1603`.
  - **Mô tả:** `muse2api/protocol.py` nhúng `hatch_token` vào URL WebSocket (`?vm_id=...&auth_token=...`) rồi ghép nguyên `{e}` và `payload[:500]` vào `GatewayError`, sau đó `muse2api/module.py` trả thẳng `str(loi)` / `f"{type(e).__name__}: {e}"` ra phản hồi API `cai()` và `suc_khoe()` không qua `che_chuoi`. Ở lõi, `khoi_phuc()` gọi `kiem_khoa(tai_khoan.khoa)` ở dòng `1581` **trước** `try:` (dòng `1582`), và `kiem_khoa` (`258`) đưa `{khoa!r}` vào `ValueError`.
  - **Vì sao là lỗi (kịch bản tái hiện):** (1) Khi `ws.connect(url, ...)` ở `protocol.py:191` ném ngoại lệ `curl_cffi`/libcurl chứa URL đích, `hatch_token` lọt vào `GatewayError` rồi lộ qua API `suc_khoe`/`cai`; tương tự thân lỗi HTTP/WS 500 byte đầu có thể mang thông tin phiên ra phản hồi API. (2) Nếu caller truyền `khoa` sai khuôn (ví dụ vô tình đưa cookie/token thật thay cho khoá mờ) kèm `tai_khoan.mat_khau` vào `khoi_phuc()`, `kiem_khoa` ném `ValueError` chứa `{khoa!r}` và nhảy qua khối `finally:` (`1601-1603`), không gọi `tai_khoan.mat_khau.xoa()`.
  - **Gợi ý sửa:** Trong `muse2api`, chỉ trả mã trạng thái và `type(e).__name__` (không chèn `{e}` hay `payload` vào lỗi/phản hồi); trong `app/khoi_phuc_phien.py`, đưa `kiem_khoa` vào trong `try:` (sau dòng `1582`) và bỏ `{khoa!r}` khỏi thông báo `ValueError` ở dòng `258`.

- **P9 — Đồng bộ đơn tiến trình trong RAM, giữ `threading.Lock` qua nhiều lần đọc/ghi đĩa trên event loop, và tác vụ `shield` mồ côi khi gỡ module**
  - **Vị trí:** `app/khoi_phuc_phien.py:1005-1015, 1166-1191, 1286-1334`; `app/kho.py:34`; `app/tu_lam_moi.py:138-143, 401, 461-485`.
  - **Mô tả:** Toàn bộ khoá luồng và bộ nhớ cooldown (`_LUOT_DANG_CHAY`, `_KHOA_LUOT`, `kho._KHOA`, `tu_lam_moi._dang_chay`/`_lan_kich_cuoi`/`_lan_kiem`, `khoa_dang_nhap_serial`) chỉ tồn tại trong RAM 1 tiến trình; `giu_luot` giữ `threading.Lock` đồng bộ xuyên qua nhiều lần đọc/ghi tệp trên event loop; `go_vong` không huỷ tác vụ đang `asyncio.shield(task)`.
  - **Vì sao là lỗi (kịch bản tái hiện):** (1) Triển khai >1 worker tiến trình sẽ vô hiệu hoá hoàn toàn single-flight và gây ghi đè mất trạng thái (lost update) trên `bi_mat/khoi_phuc_phien.json`; hơn nữa nếu tệp trạng thái hỏng, `_doc_tat_ca()` (`1008-1010`) trả `{}` (fail-open, mất hết chốt `can_nguoi`) và lượt `_cap_nhat()` kế tiếp (`1327-1333`) ghi đè mất luôn tệp cũ. (2) Trong 1 tiến trình, nếu luồng A vào `giu_luot` với `module=None` trên khoá chưa gắn alias, còn luồng B vào bằng `dt_id` trước khi alias được ghi cho khoá đó, phép đối chiếu `1310-1312` không khớp → 2 lượt của cùng tài khoản chạy song song. (3) Khi module bị gỡ hoặc thay thể hiện qua `QuanLyTuLamMoi.dong_hoa` → `go_vong` (`469-485`), `vong.dung()` huỷ vòng lặp nhưng không gọi `huy_cua_module(module_id)`, nên `task` đang bọc `asyncio.shield(task)` ở dòng `401` tiếp tục chạy mồ côi trên thể hiện module cũ.
  - **Gợi ý sửa:** Dùng khoá tệp liên tiến trình (`fcntl.flock`) quanh giao dịch đọc-ghi trạng thái (hoặc ép cứng đơn tiến trình), gom về 1 lần đọc kho trong `giu_luot` không giữ `threading.Lock` lúc I/O nặng, fail-closed khi kho hỏng và gọi huỷ tác vụ của module khi `go_vong`.

- **P10 — Lỗi `NameError` ở `grok-web` nhánh `dang_nhap_lai` Google và test `test_nv197a_do_kho_tai_khoan.py:301` gãy do `cho_phep_tiep_tuc=False` ở route `/khoi-phuc`**
  - **Vị trí:** `modules/grok-web/module.py:1033-1046`; `app/tuyen.py:5797-5799`; `app/khoi_phuc_phien.py:1299, 1583-1594`; `test/test_nv197a_do_kho_tai_khoan.py:271-306`.
  - **Mô tả:** `modules/grok-web/module.py:1045` dùng biến chưa định nghĩa `email` thay cho `tai_khoan.email`. Cùng lúc, `POST /api/tai-khoan/khoi-phuc` (`app/tuyen.py:5797`) gọi `khoi_phuc` với mặc định `cho_phep_tiep_tuc=False`.
  - **Vì sao là lỗi (kịch bản tái hiện):** (1) Gọi `grok-web.dang_nhap` với `loai="dang_nhap_lai"` và tài khoản cách `google` sẽ ném ngay `NameError: name 'email' is not defined` ở dòng `1045`. (2) Khi gọi `POST /api/tai-khoan/khoi-phuc` lần 1 mà tầng `(b)` lỗi `sai_mat_khau`, tầng `(d)` đặt `can_nguoi=True` khi `hong_b_lien_tiep=1`; lần gọi `POST /api/tai-khoan/khoi-phuc` thứ 2 bị `giu_luot(..., cho_phep_tiep_tuc=False)` chặn ngay ở `can_nguoi` nên không bao giờ chạy tầng `(b)` lần 2 để lên `ngung_tu_dang_nhap=True` — làm gãy `test/test_nv197a_do_kho_tai_khoan.py:301`.
  - **Gợi ý sửa:** Sửa `email` thành `tai_khoan.email` ở `modules/grok-web/module.py:1045` và thống nhất quy tắc giữa `can_nguoi` với ngân sách 2 lượt cho cả đường tự động lẫn `/api/tai-khoan/khoi-phuc`.

### THẤP

- **P11 — `danh_tinh.cap_nhat_trang_thai` không chặn gán trùng `ho_so` cho 2 danh tính khác nhau**
  - **Vị trí:** `app/danh_tinh.py:259-266, 269-288` (đối chiếu `app/danh_tinh.py:318-320`).
  - **Mô tả:** Khác với `nhan_ho_so` (`318-320`, từ chối 409 nếu `ho_so` đã thuộc danh tính khác), `cap_nhat_trang_thai` chỉ kiểm tra khuôn hex mà không kiểm tra trùng `ho_so`.
  - **Vì sao là lỗi (kịch bản tái hiện):** Nếu 2 danh tính bị gán cùng một `ho_so`, không xảy ra lẫn tài khoản nhờ `id_cua_tai_khoan` đóng cửa an toàn (`len(cac_dt) != 1` → `None`, dòng `261`), nhưng cả hai tài khoản đều bị rơi vào `anh_xa_thieu` và tê liệt tự khôi phục.
  - **Gợi ý sửa:** Kiểm tra trùng `ho_so_trinh_duyet` với các danh tính khác trong `cap_nhat_trang_thai` (`app/danh_tinh.py:283-287`) và trả `409` tương tự `nhan_ho_so`.

- **P12 — Các bất nhất nhỏ: ghi `_lan_kich_cuoi` trước khi kiểm vòng lặp, `gemini-web` trả `str(e)` ở `suc_khoe`, `vnc-xa.trinh_duyet_dong` thiếu kiểm `MAU_HO_SO`, và log `khoa` chưa thống nhất**
  - **Vị trí:** `app/tu_lam_moi.py:199-204`; `modules/gemini-web/module.py:1600`; `modules/vnc-xa/module.py:467` (so với `142, 528`); `app/tu_lam_moi.py:208, 229, 233, 238, 247, 251`; `app/tuyen.py:5805, 5843`.
  - **Mô tả:** `bao_loi_phien` ghi `_lan_kich_cuoi[key]` trước `asyncio.get_running_loop()`, nên một lời gọi từ thread không có event loop sẽ chặn oan các lời gọi hợp lệ trong 300 giây tiếp theo. `gemini-web.suc_khoe` trả `"loi": str(e)` (hiện `LoiGeminiWeb` chỉ dùng chuỗi tĩnh trong `modules/gemini-web/client.py:61-105`, nhưng dễ rò nếu sau này mở rộng). `vnc-xa.trinh_duyet_dong` ghép `{ho_so}` vào URL mà không kiểm `MAU_HO_SO.fullmatch(ho_so)` như `trinh_duyet_cookie` (`528`). Ngoài ra `tu_lam_moi` và `tuyen` vẫn ghi chuỗi `khoa` mờ vào log/nhật ký dù `khoi_phuc_phien` đã bỏ `khoa` khỏi log.
  - **Gợi ý sửa:** Dời `_lan_kich_cuoi[key] = bay_gio` xuống sau `asyncio.get_running_loop()`, thêm `MAU_HO_SO.fullmatch(ho_so)` trong `trinh_duyet_dong`, và đồng nhất chính sách không trả `str(e)` thô ở `suc_khoe`.

---

## Trả lời 7 câu hỏi kiểm soát

### 1. Lộ bí mật
**KẾT LUẬN: CÓ RỦI RO LỘ/RÒ Ở MỘT SỐ ĐƯỜNG LỖI (MỨC TRUNG); KHÔNG PHÁT HIỆN BÍ MẬT THẬT TRONG MÃ NGUỒN CÔNG KHAI.**
- **Điểm làm tốt:** Lõi `app/khoi_phuc_phien.py` chuẩn hoá mọi `ma_loi`, `nguon_loi`, `nguyen_nhan`, `tang_bo_qua`, `tang_ket_qua` theo danh sách trắng cứng (`app/khoi_phuc_phien.py:81-155, 172-235, 1018-1074`); `BiMatTam`/`BiMatTotp` che `__repr__`/`__str__` (`app/tai_khoan_hang_loat.py:130-133, 165-168`); nhật ký và biên lỗi đều chạy `che_chuoi` (`app/nhat_ky.py:201, 278`; `app/bien_loi.py:59-68, 104`); `app/tuyen.py:4778-4781` và `app/kho_tai_khoan.py:2282` xoá `BiMatTam` trong `finally`.
- **Lỗ hổng thực tế:**
  1. `modules/muse2api/protocol.py:182-183, 191, 209-210` nhúng `hatch_token` vào URL WebSocket rồi chèn nguyên `{e}` vào `GatewayError` (cùng `{e}`/`payload[:500]` ở dòng `104, 125, 150, 310, 317, 326`), và `modules/muse2api/module.py:346, 369, 374, 431` trả thẳng `str(loi)`/`f"{type(e).__name__}: {e}"` ra API `cai()`/`suc_khoe()` không qua bộ che (xem **P8**).
  2. `app/khoi_phuc_phien.py:1581` gọi `kiem_khoa(tai_khoan.khoa)` **trước** `try:` (`1582`), khiến nếu `khoa` sai khuôn thì `finally:` (`1601-1603`) không xoá `tai_khoan.mat_khau`, đồng thời `kiem_khoa` (`258`) chèn `{khoa!r}` vào `ValueError` (xem **P8**).
  3. `app/khoi_phuc_phien.py:2089-2199` (`khoi_phuc_theo_tang_c2a`) hoàn toàn không có `finally` để gọi `tai_khoan.mat_khau.xoa()` khi thoát sớm hoặc bị huỷ (xem **P7**).
  4. `modules/gemini-web/module.py:1600` trả `"loi": str(e)` cho `LoiGeminiWeb` (hiện an toàn do thông điệp tĩnh ở `modules/gemini-web/client.py:61-105`, nhưng là mẫu dễ rò).
  5. Lưu ý trung thực về CPython: bản thân `app/tai_khoan_hang_loat.py:23-24` đã ghi rõ `str` giải mã thoáng qua (như `mat_khau_tho = mat_khau.lay()` ở các module hay `mk = "\x00" * len(mk)` ở `modules/may-dang-nhap/module.py:1548`) không thực sự ghi đè vùng nhớ bất biến của `str`. Riêng route `/api/tai-khoan/da-luu/xem-bi-mat` (`app/tuyen.py:4546-4599`) trả mật khẩu/OTP có chủ đích sau bước `kiem_tra_step_up`, gắn `Cache-Control: no-store` và không ghi giá trị vào nhật ký.
  6. Trong toàn bộ tệp đã soát không bắt gặp khoá/token thật nào (chỉ có chuỗi giả rõ ràng phục vụ test).

### 2. Ranh giới cứng (CAPTCHA, 2FA, né nhận diện bot)
**KẾT LUẬN: LÕI CHÍNH KHÔNG VI PHẠM TRỰC TIẾP, NHƯNG CÓ VI PHẠM GIÁN TIẾP QUA MODULE `may-dang-nhap`, LỖI BỎ LỌT THỬ THÁCH CLOUDFLARE Ở `grok-web`, VÀ MÃ CHẾT/TLS IMPERSONATION CẦN RÕ RÀNG.**
- **Trong phạm vi lõi & 4 module `*-web`:** Bản vá đã loại bỏ lời gọi `_xu_ly_2fa` khỏi luồng chạy của `chatgpt-web`, `claude-web`, `gemini-web`, `grok-web` (2FA trả `can_nguoi`), gỡ gọi `vuot_thu_thach_toi_da` ở `grok-web`, và lõi `app/khoi_phuc_phien.py:1819-1838` chặn trước mọi tín hiệu `thu_thach_truy_cap`/`captcha`/`2fa`/`cloudflare`/`xac_minh`/`xac_minh_thiet_bi`. Không có mã OCR, dịch vụ giải CAPTCHA bên thứ ba hay plugin stealth trình duyệt trong `cay/app` và `cay/modules`.
- **Vi phạm / lỗ hổng:**
  1. **Tự điền 2FA gián tiếp qua module:** `modules/may-dang-nhap/module.py:1457, 1544-1546, 1588-1590, 1681-1682, 1721-1723` (được lõi gọi từ `app/tuyen.py:4643-4776`) vẫn lấy khoá TOTP gốc (`BiMatTam.lay(totp)`) gửi lên `/v1/accounts/saved` (`totp_secret`) cho dịch vụ đăng nhập ngoài tự sinh/điền 2FA (xem **P6**).
  2. **Bỏ lọt thử thách Cloudflare ở `grok-web`:** `modules/grok-web/module.py:773-776, 818-832, 877-919` không dừng ở `thu_thach_truy_cap`/`cloudflare` mà vẫn điền form đăng nhập vào trang chặn (xem **P3**).
  3. **Mã chết trái tinh thần ranh giới:** `app/khoi_phuc_phien.py:466, 554-564, 569, 586-637` vẫn giữ `BoDieuKhienTrinhDuyet.vuot_thu_thach` và `vuot_thu_thach_toi_da`; 4 module web vẫn giữ thân hàm `_xu_ly_2fa` (`chatgpt-web:807`, `claude-web:927`, `gemini-web:379`, `grok-web:1238`).
  4. **Giả lập vân tay TLS ở giao thức API:** `modules/muse2api/protocol.py:102, 123, 147, 191` dùng `curl_cffi` với `impersonate="chrome"` cho các yêu cầu HTTPS/WebSocket (không phải luồng tự đăng nhập trình duyệt, nhưng là kỹ thuật giả lập dấu vết mạng).
  5. **Chưa chắc** về mã nguồn dịch vụ trình duyệt ngoài (`vnc-xa` gọi tới container bên ngoài, không có mã server trong `cay/`).

### 3. Vòng lặp / khoá tài khoản
**KẾT LUẬN: KHÔNG CÓ CHẶN TRÊN CHẮC CHẮN; CÓ THỂ TẠO VÒNG LẶP THỬ LẠI VÔ HẠN VÀ CƠN BÃO KHI KHỞI ĐỘNG LẠI / NHIỀU TIẾN TRÌNH.**
- **Đường mới `cho_phep_tiep_tuc` sau `can_nguoi`:** Không có chặn trên chắc chắn. Như đã chứng minh ở **P1** (`app/khoi_phuc_phien.py:1276-1284, 1299-1302, 1756-1759, 2024-2031`; `app/tu_lam_moi.py:186-189, 223-225`), mọi ca rơi xuống tầng `(d)` (`ma_ly_do="khong_tu_khoi_phuc_duoc"`) mà tầng `(b)` bị bỏ qua hoặc lỗi không tăng `hong_b_lien_tiep` sẽ giữ `hong_b_lien_tiep < 2` mãi mãi → `_co_the_tiep_tuc_sau_can_nguoi` trả `True` vô hạn mỗi `nghi_giay()`.
- **Các đường vượt ngân sách khác:** Ngoại lệ ở `bam("dang_nhap")` trong `chatgpt-web`/`gemini-web`/`grok-web` bỏ qua `ghi_ket_qua_dang_nhap` (**P4**); hàm `khoi_phuc_theo_tang_c2a` bỏ qua hoàn toàn chốt và ngân sách (**P7**).
- **Cơn bão thử lại:**
  - *Nhiều khoá cùng danh tính:* Đã được gom khá tốt ở tầng lõi nhờ `gan_danh_tinh` (`app/khoi_phuc_phien.py:1141-1191`) khi có chứng cứ sở hữu đủ 3 thuộc tính (`module_id`, `email`, `ho_so`), nhưng `tu_lam_moi._lan_kich_cuoi`/`_dang_chay` (`app/tu_lam_moi.py:139-140, 190`) vẫn đánh chỉ mục theo `(module_id, khoa)` thay vì `danh_tinh_id` (khi khoá xoay sang `khoa_moi`, cooldown 300s reset).
  - *Định kỳ:* `VongTuLamMoi._kiem_mot_tai_khoan` (`app/tu_lam_moi.py:388`) chặn ngay bằng `tt.get("can_nguoi") or tt.get("ngung_tu_dang_nhap")` và chỉ cho phép tầng `(b)` khi tầng `(a)` trả đúng `nha_cung_cap` + `phien_bi_tu_choi` (`app/khoi_phuc_phien.py:1731-1736`), nên bản thân vòng định kỳ không gây bão nếu trạng thái bền còn nguyên.
  - *Nhiều tiến trình & khởi động lại:* Toàn bộ cooldown/debounce/hold (`tu_lam_moi._lan_kich_cuoi`, `_lan_kiem`, `_dang_chay`; `khoi_phuc_phien._LUOT_DANG_CHAY`, `_LAN_KHOI_PHUC_THEO_KHOA`; `khoa_dang_nhap_serial._giu_den` 6 giờ và `_lan_xong_cuoi`; `may-dang-nhap` cooldown Google) đều nằm **trong RAM**. Chạy nhiều worker tiến trình hoặc container restart liên tục sẽ xoá sạch các mốc nghỉ này (kể cả hold CAPTCHA 6 giờ của `khoa_dang_nhap_serial.py:24-25`).
- **Bộ đếm bền vs RAM và hệ quả khi mất:**
  - *Lưu bền trên đĩa:* `hong_b_lien_tiep`, `ngung_tu_dang_nhap`, `can_nguoi`, `danh_tinh_id` lưu ở `bi_mat/khoi_phuc_phien.json` (`app/khoi_phuc_phien.py:72, 1111-1113`); trần ngày `lam_moi_jwt` và `lam_moi_cookie` lưu trong kho riêng module (`modules/muse2api/lam_moi_cookie.py:163-170`).
  - *Nếu mất/hỏng tệp bền:* `_doc_tat_ca()` (`app/khoi_phuc_phien.py:1005-1015`) bắt `kho.KhoHong` và **trả `{}` (fail-open)**, làm mất sạch mọi chốt `can_nguoi`/`ngung_tu_dang_nhap` và liên kết alias, rồi lượt `_cap_nhat()` kế tiếp (`1327-1333`) ghi đè mất luôn tệp cũ.

### 4. Lẫn tài khoản
**KẾT LUẬN: ÁNH XẠ `danh_tinh_id_cua` ĐÓNG CỬA KHÁ CHẶT, NHƯNG VẪN CÓ RỦI RO LẪN PHIÊN Ở TẦNG `(b)` CỦA `claude-web`, `gemini-web`, `grok-web` VÀ THIẾU RÀNG BUỘC TRÙNG HỒ SƠ Ở `cap_nhat_trang_thai`.**
- **Ánh xạ khoá → danh tính (`danh_tinh_id_cua`):**
  - Cả 5 module (`chatgpt-web:974-976`, `claude-web:762-776`, `gemini-web:231-233`, `grok-web:1059-1063`, `muse2api:476-480`) đều quy về `danh_tinh.id_cua_tai_khoan(module_id, email, ho_so)` (`app/danh_tinh.py:253-266`).
  - `id_cua_tai_khoan` đòi hỏi `ho_so` hợp lệ hex 16–64, xuất hiện **duy nhất** (`len(cac_dt) != 1` → `None`), khớp đúng `email.strip().casefold()` và `module_id in gan`.
  - `gan_danh_tinh` (`app/khoi_phuc_phien.py:1141-1191`) chỉ nối khoá với `kho_tai_khoan` khi cả 3 thuộc tính (`module_id`, `email`, `ho_so_trinh_duyet`) khớp tuyệt đối (`1161-1164`) và không đổi chủ một liên kết đã xác nhận (`1171`).
  - `_khoi_phuc` (`app/khoi_phuc_phien.py:1747-1755`) buộc `bat_buoc_so_huu` khi có `tao_trinh_duyet` — thiếu danh tính hoặc hồ sơ khớp sẽ dừng ở `anh_xa_thieu` thay vì đoán hồ sơ.
- **Điểm yếu còn lại gây lẫn/dùng chung hồ sơ:**
  1. `claude-web` (`414-417, 807-825`), `gemini-web` (`644-646, 1002-1025`), `grok-web` (`919, 1101-1129`) không kiểm tra email của phiên vừa đọc từ trình duyệt có khớp `tai_khoan.email` không (chỉ `chatgpt-web:1081-1084` kiểm `me["email"]`). Nếu hồ sơ Firefox bị người dùng đăng nhập sang tài khoản khác trong noVNC, tầng `(b)` hoặc `tai_dung_ho_so` sẽ lấy nhầm cookie tài khoản đó (**P5**).
  2. `app/danh_tinh.py:269-288` (`cap_nhat_trang_thai`) không kiểm tra trùng `ho_so` giữa 2 danh tính như `nhan_ho_so` (`318-320`); dù `id_cua_tai_khoan` fail-closed không trỏ nhầm, 2 danh tính vẫn có thể bị gán chung 1 `ho_so` trên đĩa (**P11**).
  3. Đường `lay_trinh_duyet_cho_tai_khoan` (`app/khoi_phuc_phien.py:833-858`) tách hồ sơ theo `ho_so` đã gắn hoặc tạo workspace riêng tạm thời cho mỗi lượt `mat_khau` mới, không chia sẻ hồ sơ mặc định giữa hai tài khoản.

### 5. Đua luồng / khoá (`giu_luot`, `_LUOT_DANG_CHAY`)
**KẾT LUẬN: KHÔNG RÒ KHOÁ TRONG CÙNG 1 TIẾN TRÌNH KỂ CẢ KHI `CancelledError`/NGOẠI LỆ, NHƯNG CÓ LỖI ĐUA LIÊN TIẾN TRÌNH, ĐUA KHI ALIAS CHƯA GẮN, CHẶN EVENT LOOP VÀ TÁC VỤ `shield` MỒ CÔI.**
- **Khả năng rò khoá khi ngoại lệ / `asyncio.CancelledError`:**
  - Trong `app/khoi_phuc_phien.py:1290-1322`, `giu_luot` là context manager đồng bộ; `yield ly_do` nằm trong `try...finally` (`1316-1321`), và nếu `ly_do is None` thì khối `finally` luôn lấy lại `_KHOA_LUOT` và gọi `_LUOT_DANG_CHAY.discard(key)` — chạy đúng với cả `Exception` lẫn `BaseException` (`asyncio.CancelledError`).
  - Trong `phien_dieu_khien_that` (`app/khoi_phuc_phien.py:884-914`) và `TrinhDuyetThat.gianh` (`modules/vnc-xa/module.py:212-226`), `CancelledError` lúc đang `gianh()` được `shield` để hoàn tất rồi gắn `_da_gianh=True` cho `finally` gọi `nha()`. Tuy nhiên nếu `nha()` chính nó bị `CancelledError` thứ hai làm gián đoạn hoặc dịch vụ trình duyệt trả lỗi mạng ở `nha()`, quyền điều khiển phía dịch vụ trình duyệt có thể kẹt tạm cho tới khi timeout phía server (không đọc được mã server → **chưa chắc** về TTL phía dịch vụ).
- **Lỗi đua và chặn thực tế:**
  1. **Nhiều tiến trình:** `_LUOT_DANG_CHAY` và `_KHOA_LUOT` (`app/khoi_phuc_phien.py:1286-1287`) chỉ có hiệu lực trong 1 tiến trình Python; không có khoá liên tiến trình nên 2 worker chạy song song sẽ đua nhau (**P9**).
  2. **Đua khi khoá chưa gắn alias:** Nếu luồng A giữ `(module_id, khoa_chua_gan)` (gọi với `module=None`) trước khi alias ghi xuống đĩa, rồi luồng B vào bằng `(module_id, dt_id)` (hoặc khoá khác của cùng `dt_id`), `_khoa_ben(du_lieu, mid, khoa_chua_gan)` ở dòng `1310` vẫn trả `module_id\x00khoa_chua_gan != module_id\x00dt_id` → hai luồng của cùng danh tính chạy đồng thời (**P9**).
  3. **Nhiều vòng lặp sự kiện / luồng:** `_KHOA_LUOT` là `threading.Lock()` nên an toàn giữa nhiều thread/event loop trong cùng tiến trình, **nhưng** `giu_luot` giữ khoá đồng bộ này xuyên qua `gan_danh_tinh` (ghi đĩa) và 3–4 lần `_doc_tat_ca()` (đọc đĩa), làm chặn event loop asyncio nếu I/O chậm; còn `khoa_dang_nhap_serial._khoa_serial` (`app/khoa_dang_nhap_serial.py:22-32`) là một `asyncio.Lock` singleton toàn cục không gắn theo loop — trên Python < 3.10 gây lỗi khác loop, trên Python 3.13 dùng từ 2 event loop song song trên 2 thread sẽ gây hành vi bất định (`RuntimeError` khi đánh thức waiter của loop khác).
  4. **Chặn vĩnh viễn tài khoản:** Không xảy ra do rò `_LUOT_DANG_CHAY`, nhưng **có xảy ra ở tầng trạng thái** do **P1** (kẹt `can_nguoi=True` dù đã khôi phục thành công) và **P2** (`xoa_can_nguoi_route` trả 409 mãi mãi cho 4 module `*-web`).
  5. **Tác vụ nền mồ côi:** `app/tu_lam_moi.py:401` dùng `await asyncio.shield(task)` nhưng `go_vong` (`479-485`) không huỷ tác vụ của module bị gỡ (**P9**).

### 6. Test mù và 3 ca đột biến không bị bộ test bắt
**KẾT LUẬN: BỘ TEST HIỆN TẠI CÓ NHIỀU ĐIỂM MÙ NGHIÊM TRỌNG DO MOCK MODULE GIẢ THIẾU `danh_tinh_id_cua`, KHÔNG TEST ĐƯỜNG `cho_phep_tiep_tuc`, KHÔNG TEST NHÁNH TỪ CHỐI `xoa-can-nguoi`, VÀ CÓ TEST CŨ ĐANG GÃY LỆCH VỚI MÃ MỚI.**

**Các điểm mù và test lệch đã kiểm chứng:**
- **Test gãy sẵn do lệch mã mới:** `test/test_web2api_nv90_grok_cloudflare.py:177-194, 293-328` vẫn khẳng định `grok-web` gọi `vuot_thu_thach` 3 lần dù bản vá đã gỡ `vuot_thu_thach_toi_da`; `test/test_nv197a_do_kho_tai_khoan.py:289-301` vẫn chờ 2 lượt `POST /api/tai-khoan/khoi-phuc` tăng `ngung_tu_dang_nhap=True` dù route truyền `cho_phep_tiep_tuc=False` và lượt 1 đã đặt `can_nguoi=True`.
- **Mock quá tay che mất lỗi thật:** `test_web2api_nv88_api.py:292-300` và `test_nv197a_do_kho_tai_khoan.py:277-306` dùng module giả không khai `danh_tinh_id_cua`, còn `test_web2api_f5_tinh_huong.py:97` chỉ gọi `xoa-can-nguoi` khi `tinh_huong != None` → hoàn toàn bỏ sót lỗi khoá chết **P2** ở `xoa_can_nguoi_route`. `test_web2api_nv91_tu_lam_moi.py:255-276` chỉ gọi `bao_loi_phien` đúng 1 lần sau `can_nguoi` → bỏ sót hoàn toàn vòng lặp vô hạn và trạng thái kẹt ở **P1**. `test_web2api_dn_chot.py:381-408` (`test_secret_xoa_khi_cancel`) chỉ kiểm `bm.da_xoa()` sau `CancelledError`, không kiểm `_LUOT_DANG_CHAY` có được giải phóng cho lượt sau hay không.

**ĐÚNG 3 CA ĐỘT BIẾN CỤ THỂ MÀ BỘ TEST HIỆN TẠI KHÔNG BẮT ĐƯỢC:**

1. **Đột biến 1 — Bỏ kiểm tra `ma_ly_do` trong `_co_the_tiep_tuc_sau_can_nguoi`:**
   - **Thay đổi:** Đổi dòng `app/khoi_phuc_phien.py:1282` từ:
     `return (ban_ghi.get("ma_ly_do") == _MA_LY_DO_MAC_DINH`
     thành:
     `return (True`
   - **Hành vi bị phá hỏng:** `tu_lam_moi.bao_loi_phien` (`cho_phep_tiep_tuc=True`) sẽ bỏ qua chốt `can_nguoi` ngay cả sau khi gặp CAPTCHA/2FA (`ma_ly_do` là `"man_hinh_can_nguoi"`, `"thu_thach_truy_cap"` hay `"can_nguoi"`) vì CAPTCHA/2FA giữ `hong_b_lien_tiep == 0 < 2`, khiến hệ thống tự đăng nhập lại vô hạn vào màn hình CAPTCHA/2FA.
   - **Vì sao bộ test không bắt:** Grep toàn bộ `cay/test/` có **0** lần nhắc `cho_phep_tiep_tuc`, `_co_the_tiep_tuc_sau_can_nguoi` hay `_MA_LY_DO_MAC_DINH`. `test_web2api_nv91_tu_lam_moi.py:255-275` chỉ gọi `bao_loi_phien` 1 lần khi gặp `can_nguoi`; `test_web2api_nv91_tu_lam_moi.py:206-214` đi qua `VongTuLamMoi` (chặn ở `app/tu_lam_moi.py:388` trước khi gọi `bao_loi_phien`); `test_web2api_dn_chot.py:109-118` đều chạy với `cho_phep_tiep_tuc=False`.

2. **Đột biến 2 — Vô hiệu hoá hoàn toàn chốt xác nhận phiên sống ở `xoa_can_nguoi_route`:**
   - **Thay đổi:** Đổi dòng `app/tuyen.py:5836` từ:
     `if not kq.thanh_cong:`
     thành:
     `if False:`
   - **Hành vi bị phá hỏng:** Route `POST /api/tai-khoan/khoi-phuc/xoa-can-nguoi` không còn từ chối `409 chua_xac_nhan_phien` khi phiên vẫn chết (401), phá vỡ trực tiếp yêu cầu G6.
   - **Vì sao bộ test không bắt:** Grep toàn bộ `cay/test/` có **0** lần nhắc `chua_xac_nhan_phien`. Cả 4 tệp test gọi `/api/tai-khoan/khoi-phuc/xoa-can-nguoi` đều không đi vào nhánh này: `test_web2api_nv88_api.py:297, 308` và `test_nv197a_do_kho_tai_khoan.py:304` dùng module giả không có `danh_tinh_id_cua`; `test_web2api_f5_tinh_huong.py:97` chạy với `tinh_huong` là `"ho_so_dang_mo"`/`"ho_so_khong_con"` (không phải `None`); `test_web2api_nv96_leo_thang.py:101` chỉ kiểm 401/403 trước khi vào thân route.

3. **Đột biến 3 — Tắt kiểm tra khớp chủ sở hữu email khi xoay token ở `chatgpt-web`:**
   - **Thay đổi:** Đổi dòng `modules/chatgpt-web/module.py:1083` từ:
     `if not isinstance(email_moi, str) or email_moi.strip().casefold() != email.casefold():`
     thành:
     `if False:`
   - **Hành vi bị phá hỏng:** Khi khôi phục tự động tầng `(b)` với `khoa_cu` khác `None`, nếu hồ sơ trình duyệt đang đăng nhập nhầm vào một tài khoản ChatGPT khác, module sẽ âm thầm ghi đè JWT của tài khoản sai vào vị trí của `khoa_cu` và gắn mật khẩu của tài khoản cũ sang khoá mới (lẫn tài khoản nghiêm trọng).
   - **Vì sao bộ test không bắt:** Ca duy nhất chạy `chatgpt-web.dang_nhap_tu_dong` với controller có `ho_so_id` thật (làm `khoa_cu` khác `None` ở `modules/chatgpt-web/module.py:1218`) là `test/test_web2api_dn_noi.py:18-100`, nhưng máy chủ giả ở `test/test_web2api_dn_noi.py:58-59` chỉ test nhánh thành công trả `{"email": email}` trùng khớp; không có bất kỳ test nào kiểm tra nhánh `/backend-api/me` trả email lệch.

### 7. Các lỗi nghiêm trọng khác (CAO/TRUNG) ngoài 6 câu trên
**KẾT LUẬN: ĐÃ PHÁT HIỆN THÊM 3 LỖI MỨC CAO/TRUNG (ĐÃ LIỆT KÊ TẠI P2, P4, P10); ĐÃ KIỂM SOÁT SO SÁNH KHOÁ VÀ GHÉP ĐƯỜNG DẪN TỆP.**
- **Khoá chết API gỡ `can_nguoi` (P2 — CAO):** Đã nêu chi tiết ở mục Phát hiện (`app/tuyen.py:5830-5839`).
- **Lệch xử lý lỗi `bam("dang_nhap")` giữa 4 module web (P4 — TRUNG):** `claude-web:388-391` bọc riêng `try/except`, còn `chatgpt-web:1058`, `gemini-web:620`, `grok-web:906` để trần ngoài `try` gây 500 và bỏ sót ngân sách.
- **Lỗi `NameError` ở `grok-web:1045` và lệch hành vi `/api/tai-khoan/khoi-phuc` với ngân sách 2 lần (P10 — TRUNG):** Đã nêu ở mục Phát hiện.
- **Đã soát và xác nhận an toàn / mức thấp:**
  - *So sánh khoá theo thời gian hằng:* Khoá quản trị ở `app/xac_thuc.py:193` và `app/main.py:168` đều dùng `hmac.compare_digest`. Các phép so sánh `==` trong `khoi_phuc_phien` và các module chỉ so khoá mờ công khai (`tk-<sha256[:12]>`) chứ không so bí mật xác thực trực tiếp.
  - *Đường dẫn tệp ghép từ đầu vào:* `app/khoi_phuc_phien.py:991-1000` (`duong_ho_so_trinh_duyet`) kiểm đúng khuôn hex `MAU_HO_SO_TRINH_DUYET` và hậu kiểm `p.is_relative_to(goc)`. Tuy nhiên `modules/vnc-xa/module.py:467` (`trinh_duyet_dong`) ghép `{ho_so}` vào đường dẫn HTTP mà thiếu kiểm `MAU_HO_SO.fullmatch(ho_so)` như `trinh_duyet_cookie` (`528`) — đã ghi ở **P12**.

---

## Chưa kiểm được

Do môi trường hộp cát chỉ đọc, không mạng, không Chrome và không có `.venv` để chạy `pytest`, các hạng mục sau **chưa kiểm được**:
1. **Chạy thực tế bộ `pytest`:** Chưa xác minh bằng lệnh chạy thực xem ngoài `test_web2api_nv90_grok_cloudflare.py` và `test_nv197a_do_kho_tai_khoan.py` còn ca nào khác đỏ vì lệch tương tác runtime hay không.
2. **Dịch vụ trình duyệt thực (`vnc-xa` server / container Firefox & noVNC):** Mã máy chủ dịch vụ trình duyệt không nằm trong cây `cay/`, nên chưa kiểm được: (a) máy chủ có tuân thủ tuyệt đối ranh giới cứng (không stealth, không tự vượt CAPTCHA/Turnstile) hay không; (b) TTL nhả quyền `/dieu-khien/gianh` nếu `nha()` thất bại do lỗi mạng hoặc `CancelledError` thứ hai; (c) bộ chọn DOM/quy tắc tín hiệu `_QUY_TAC_TIN_HIEU` có khớp giao diện thật của `chatgpt.com`, `claude.ai`, `gemini.google.com`, `grok.com`, `muse.ai` hay không.
3. **Giao thức nhà cung cấp thật qua Internet:** Chưa kiểm được hành vi 401/403/Cloudflare thực tế, khả năng trích `accessToken` qua `/api/auth/session` của `chatgpt.com`, cũng như hành vi lỗi `curl_cffi` thực tế khi WebSocket `hatch.metaaivm.com` từ chối kết nối (để xác nhận `curl_cffi` có in nguyên query string `auth_token` vào thông điệp ngoại lệ hay không).
4. **Dịch vụ `may-dang-nhap` phía sau `modules/may-dang-nhap/module.py`:** Không có mã dịch vụ trong `cay/` nên chưa kiểm được cách dịch vụ ngoài lưu trữ/xoá `password` và `totp_secret` sau khi nhận từ `POST /v1/accounts/saved`.
