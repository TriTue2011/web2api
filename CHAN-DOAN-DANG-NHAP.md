# Chẩn đoán đăng nhập và khôi phục phiên các module AI

Ngày đối chiếu: 20/11/2026. Phạm vi: đọc mã trong kho và bản nhật ký đã che bí mật; không chạy web2api, không gọi mạng, không kiểm container/cấu hình thật. Bản nháp được ghi ngay sau khi truy Q1–Q2, sau đó bổ sung dần trong cùng tệp.

**Phát hiện quan trọng nhất:** brief gán nhầm 87 dòng `khoa_hong` cho Gemini. Tệp bằng chứng thực tế ghi **chatgpt-web: 87 dòng, 29 chỉ số tài khoản, mỗi chỉ số 3 lần; gemini-web: 0 dòng tương ứng**. Gemini chỉ có ba thông báo làm mới model lỗi `loi_nguon`. Không thể dùng bộ log này để kết luận 29 cookie Gemini hết hạn hay cả bộ Gemini bị từ chối.

Quy ước: **đã thấy** = có trong nhật ký; **theo mã** = nhánh của mã hiện tại, chưa chứng minh container đã chạy cùng phiên bản; **chưa xác định** = thiếu dữ liệu vận hành. Không có dấu thời gian trong 125 dòng nên không xác nhận được hỏng đồng thời hay độ dài cửa sổ thực tế. Thông tin container chính vừa khởi động lại khoảng 9 giờ và hai container phụ không có log chỉ do brief cung cấp; không có tệp log/container phụ kèm theo để kiểm độc lập.

Các phép đo đã chạy trên tệp bằng chứng (đơn vị `grep -c` là dòng khớp):

```sh
wc -l chan-doan/nhat-ky-web2api-72h.txt
# 125
grep -cE '^gemini-web: tài khoản #[0-9]+ .* lỗi khoa_hong, chuyển tài khoản$' chan-doan/nhat-ky-web2api-72h.txt
# 0 (mã thoát 1 vì không khớp)
grep -cE '^chatgpt-web: tài khoản #[0-9]+ .* lỗi khoa_hong, chuyển tài khoản$' chan-doan/nhat-ky-web2api-72h.txt
# 87
grep -oE '^chatgpt-web: tài khoản #[0-9]+' chan-doan/nhat-ky-web2api-72h.txt | sort | uniq -c
# 29 dòng, chỉ số #0 đến #28, mỗi dòng đếm 3
grep -oE '^chatgpt-web: tài khoản #[0-9]+' chan-doan/nhat-ky-web2api-72h.txt | sort -u | wc -l
# 29 chỉ số riêng biệt
grep -cE '^khoi-phuc: (chatgpt-web/tk-f9b1d49a71f9|muse2api/ms-d0cd70987b82) can_nguoi' chan-doan/nhat-ky-web2api-72h.txt
# 6
grep -cE '^Làm mới danh sách model module (muse2api|chatgpt-web|gemini-web):' chan-doan/nhat-ky-web2api-72h.txt
# 9
grep -c '^Module youtube: nhom_con không phải đối tượng$' chan-doan/nhat-ky-web2api-72h.txt
# 2 — ghi nhận phụ, không truy sâu
grep '^Làm mới danh sách model module ' chan-doan/nhat-ky-web2api-72h.txt | sort | uniq -c
# 3 chatgpt-web/xac_thuc; 3 gemini-web/loi_nguon; 3 muse2api/xac_thuc
```

`rg` không có trong môi trường; các số trên lấy lại bằng `grep`/`wc`, không dùng kết quả của lệnh `rg` thất bại. Đồng bộ git 404 không thuộc phạm vi chẩn đoán này.

## Q1 — Gemini: tín hiệu thật, đường khôi phục và lỗi danh sách model

### Tín hiệu tạo `khoa_hong`

- `GeminiWebClient._kiem_ma` quy cả HTTP **401 và 403** thành `LoiXacThuc`; 429 thành hạn mức, 5xx và các 4xx khác thành lỗi máy chủ. 403 tự nó không phân biệt được cookie hỏng với chặn truy cập chung. Nguồn: `modules/gemini-web/client.py:328`.
- `init()` GET `/`, sau kiểm HTTP mới tìm regex `"SNlM0e"`; nếu thiếu token và HTML chứa `accounts.google.com` **hoặc** chuỗi `signin` thì kết luận cookie hết hạn. Đây là dò chuỗi toàn trang, có thể bắt nhầm liên kết đăng nhập trên trang khác. Thiếu token mà không khớp hai chuỗi thì `LoiMayChu`. Lỗi mạng/hết giờ không đi trực tiếp vào `LoiXacThuc`. Nguồn: `modules/gemini-web/client.py:338`, `modules/gemini-web/client.py:349`.
- Module đổi `LoiXacThuc` thành `khoa_hong`, ghi dòng cảnh báo và gọi `tu_lam_moi.bao_loi_phien`; không phải chỉ có thiếu token mới tạo được `khoa_hong`. Nguồn: `modules/gemini-web/module.py:1182`, `modules/gemini-web/module.py:1203`, `modules/gemini-web/module.py:1519`.

**29/29 Gemini cùng hỏng: không tìm thấy trong bằng chứng.** Các dòng 9, 11, 14–41, 54, 58–86, 91, 94, 96–122 của `chan-doan/nhat-ky-web2api-72h.txt` đều là ChatGPT. Ngay cả với ChatGPT, chuỗi cảnh báo không mang HTTP gốc hay nguyên nhân đủ để phân biệt hết hạn chung và lỗi truy cập chung.

### Có tầng (a)/(b); chưa có bằng chứng chúng không được gọi

- **Có** `lam_moi_phien`: tìm tài khoản rồi tạo client và chạy `init()`. Đây chủ yếu là **kiểm lại cookie**, không có endpoint làm mới cookie riêng; trả `khoa_khong_co`, `het_han/401`, `loi_may_chu` hoặc `loi_mang`. Nguồn: `modules/gemini-web/module.py:985`.
- **Có** `dang_nhap_tu_dong`: dùng `BiMatTam`, controller truyền vào hoặc factory riêng của module, gọi đường đăng nhập Google. Nguồn: `modules/gemini-web/module.py:1003`.
- **Có chỗ kích hoạt lõi** khi `loai == khoa_hong`; lõi chỉ tạo tác vụ nếu bật tự động, khóa đúng khuôn, có khả năng khôi phục, không có lượt đang chạy và đã hết thời gian nghỉ. Nguồn: `modules/gemini-web/module.py:1208`, `app/tu_lam_moi.py:175`.
- Vòng định kỳ gọi tầng (a), bỏ qua khóa có `can_nguoi`/`ngung_tu_dang_nhap`; kết quả thất bại thường nhưng không `can_nguoi` **không được nâng lên (b)** trong hàm này. Nguồn: `app/tu_lam_moi.py:406`, `app/tu_lam_moi.py:422`.

Vì không có dòng Gemini `khoa_hong` trong log, không có cơ sở nói hook lỗi phiên của Gemini đã bị mất. Tình huống quan sát phù hợp hơn là đường làm mới model không phát sinh `LoiXacThuc` nên không kích hook đó. Cần số liệu cấu trúc mới phân biệt các khả năng ở lần chạy thật.

### Vì sao làm mới model ra `loi_nguon`

- `lam_moi_model()` gọi **trực tiếp `lay_model_kha_dung()`**, không gọi `init()` để kiểm `SNlM0e`. Mỗi tài khoản phải trả được danh sách model không rỗng mới đặt `co_thanh_cong=True`. Nguồn: `modules/gemini-web/module.py:1501`.
- `lay_model_kha_dung()` GET `/`, kiểm HTTP rồi bóc model từ HTML; nó không dùng nhánh nhận diện trang đăng nhập/thiếu `SNlM0e` của `init()`. HTTP 200 nhưng HTML đăng nhập, HTML đổi cấu trúc, trang chặn hoặc trang không có model có thể cho danh sách rỗng. Nguồn: `modules/gemini-web/client.py:359`.
- Khi không tài khoản nào trả model và không có `LoiXacThuc`, module ném **`loi_nguon`**. Ngoại lệ khác chỉ ghi tên lớp; đường trả danh sách rỗng không ghi thêm lý do. Vì vậy ba dòng `loi_nguon` không chứng minh cookie chết, lỗi vùng, lỗi parser hay lỗi cầu. Nguồn: `modules/gemini-web/module.py:1513`, `modules/gemini-web/module.py:1522`, `modules/gemini-web/module.py:1528`.

**Còn thiếu (C):** HTTP gốc, lớp lỗi, loại nội dung, loại trang/đích chuyển hướng đã chuẩn hóa, có/không `SNlM0e`, số model bóc được, phiên bản parser, tuyến gọi trực tiếp/cầu và phiên bản mã triển khai. Chỉ cần cờ/số đếm/mã trung lập; không thu HTML, cookie, token, URL query hay nội dung tài khoản. Chưa đủ dữ liệu để chọn một nguyên nhân chung ngoài hệ thống.

## Q2 — Truy (a)→(d) cho ChatGPT và Muse, nơi mất lý do

### Cửa vào và giới hạn kết luận từ nhật ký

Đã thấy mỗi tài khoản `chatgpt-web/tk-f9b1d49a71f9` và `muse2api/ms-d0cd70987b82` có ba cặp cảnh báo cuối cùng, tại log lần lượt 43–44/88–89/124–125 và 12–13/56–57/92–93. Câu “đã thử … nhưng chưa được” trùng **nhánh cuối engine**, không chứng minh cả ba tầng đều thực thi: tầng thiếu phương thức/mật khẩu bị bỏ qua. Nguồn: `app/khoi_phuc_phien.py:954`, `app/khoi_phuc_phien.py:1064`.

Tác vụ nền tạo `TaiKhoanCanKhoiPhuc(khoa=khoa)` **không điền email hoặc mật khẩu**. Engine chỉ thử đọc mật khẩu ở kho riêng của module; không tự lấy email từ token/danh tính cho `tk_b`. Nguồn: `app/tu_lam_moi.py:227`, `app/khoi_phuc_phien.py:942`, `app/khoi_phuc_phien.py:971`.

### ChatGPT — tài khoản `tk-f9b1d49a71f9`

| Tầng | Theo mã | Có thể kết luận từ log / điều kiện chưa biết |
|---|---|---|
| (a) Kiểm token | Tìm token theo hash, GET `/backend-api/me`; trả thành công hoặc `khoa_khong_co`, `het_han/401`, `loi_may_chu`, `loi_mang`, `loi_module`. `lam_moi_phien` không gọi bộ làm mới JWT riêng. `modules/chatgpt-web/module.py:1129`. | Nhánh cuối (d) phù hợp với (a) không thành công; **không tìm thấy** mã lỗi của riêng lượt này trong log. Không suy `het_han` chỉ từ `khoa_hong` ở tài khoản không được gắn ID mờ trong dòng cảnh báo. |
| (b) Mật khẩu | Chỉ chạy nếu chưa dừng và `mat_khau_da_luu(khoa)` trả `BiMatTam`. Kho riêng đọc bảng `mat_khau`, theo khóa/email. `modules/chatgpt-web/module.py:678`, `app/khoi_phuc_phien.py:940`. | Không có trạng thái kho thật: chưa biết có mật khẩu, đã dừng hay không, đã gọi browser hay chưa. Nếu có mật khẩu thì email truyền xuống vẫn rỗng ở đường tự động hiện tại; module dùng email đó để điền form. `app/khoi_phuc_phien.py:971`, `modules/chatgpt-web/module.py:1027`. |
| (b) Controller và kết quả | Không controller → `trinh_duyet_none`; timeout → `het_gio`; không có cookie `access_token` → `khong_lay_duoc_phien`; kiểm token thất bại → `phien_khong_dung_duoc/401`; tín hiệu cần người → dừng. `modules/chatgpt-web/module.py:999`, `modules/chatgpt-web/module.py:1050`, `modules/chatgpt-web/module.py:1170`. | Chưa biết controller/factory/hồ sơ có sẵn. Câu cuối không cho biết mã nào đã xảy ra. |
| (c) Tài khoản kế | Chọn khóa khác không nằm trong `_hong`; không kiểm trực tiếp `tk.khoe` trong hàm này. `modules/chatgpt-web/module.py:1183`. | Theo mã hiện tại, nhánh cuối (d) nghĩa là không có khóa kế **hợp lệ được engine chấp nhận** trong lượt đó; chưa biết do danh sách, `_hong`, reload/phiên bản mã hay ngoại lệ. 29 chỉ số trong log không đủ chứng minh registry lúc tác vụ chạy còn đủ 29 khóa. |
| (d) Cần người | Ghi `can_nguoi=True`, lý do chung, trả `tang=d`, `ma_loi=can_nguoi`. `app/khoi_phuc_phien.py:850`, `app/khoi_phuc_phien.py:1064`. | Đây là kết quả quan sát chắc chắn; **không chứng minh đã gặp CAPTCHA/2FA**. Có thể chỉ hết đường tự phục hồi. |

**Hai lần hỏng:** engine tăng `hong_b_lien_tiep` chỉ khi thật sự gọi (b), kết quả không thành công và không `can_nguoi`; lần thứ hai đặt `ngung_tu_dang_nhap=True`. Bỏ qua do thiếu mật khẩu không tăng bộ đếm. Không được dùng ba cảnh báo (d) để kết luận đã thử ba lần đăng nhập. Nguồn: `app/khoi_phuc_phien.py:1010`, `app/khoi_phuc_phien.py:1020`, `app/khoi_phuc_phien.py:1030`.

### Muse — tài khoản `ms-d0cd70987b82`

| Tầng | Theo mã | Có thể kết luận từ log / điều kiện chưa biết |
|---|---|---|
| (a) Bootstrap cookie | `fetch_access_token` và `fetch_session_info`; cookie hợp lệ → thành công. AuthError → thử `BoLamMoiCookie.lam_moi`; lỗi khác → `loi_may_chu`/`loi_mang`. `modules/muse2api/module.py:312`, `modules/muse2api/module.py:455`. | Làm mới model trả `xac_thuc` khi mọi kiểm tra đều thất bại và ít nhất một cookie bị từ chối, nhưng không cho mã trả của lượt recovery này. `modules/muse2api/module.py:359`. |
| (a) Lấy cookie mới từ hồ sơ | Phải có hồ sơ gắn chắc với khóa, URL dịch vụ, chưa nghỉ/chạm trần; gọi danh sách hồ sơ và đọc cookie hồ sơ đóng, kiểm cookie mới rồi mới thay. Thiếu hồ sơ → `khong_co_ho_so_gan`; thiếu URL → `chua_cau_hinh_dich_vu`; lỗi dịch vụ → `loi_dich_vu`; hồ sơ mở/mất/không cookie → cần người. `modules/muse2api/lam_moi_cookie.py:249`, `modules/muse2api/lam_moi_cookie.py:275`, `modules/muse2api/lam_moi_cookie.py:297`. | Trạng thái hồ sơ/URL/khóa dịch vụ thật **không tìm thấy** trong dữ liệu được cung cấp. Các mã không `can_nguoi` bị tầng ngoài thu thành `het_han/401`. `modules/muse2api/module.py:505`. |
| (b) Mật khẩu | `mat_khau_da_luu()` luôn `None`; engine nền không truyền mật khẩu nên **bỏ qua (b)**. Nếu gọi trực tiếp phương thức thì nó chỉ trả cần người vì SSO, không tự điền mật khẩu. `modules/muse2api/module.py:402`, `modules/muse2api/module.py:513`, `app/khoi_phuc_phien.py:954`. | Với đường tự động này, “đã thử đăng nhập lại” không đúng nghĩa thực thi (b). Không thể sửa bằng cách ép thử mật khẩu nhiều hơn. |
| (c) Chuyển khóa | Module chọn khóa từ `_accs`, khác khóa hiện tại và không nằm trong `_hong`; engine chỉ dùng khóa trả về đúng khuôn, không có thì xuống (d). `modules/muse2api/module.py:737`, `app/khoi_phuc_phien.py:1038`. | **Không tìm thấy** kết quả chi tiết của (c) cho tài khoản này trong log; chưa biết số cookie/khóa đủ điều kiện lúc đó. |
| (d) Cần người | Cùng nhánh tổng hợp engine với ChatGPT. `app/khoi_phuc_phien.py:1065`. | Đã thấy ba lần. Do lý do là câu tổng hợp, theo mã hiện tại không phải nhánh (a) trả `can_nguoi=True` trực tiếp; nhánh đó có câu khác. `app/khoi_phuc_phien.py:923`. |

### Hai container phụ: đường gọi và trường hợp chưa cấu hình/không kết nối

1. **Dịch vụ trình duyệt** qua module có khả năng `trinh_duyet`: engine dùng `danh_tinh_id_cua(khoa)` → bản ghi danh tính → hồ sơ hex → `lay_trinh_duyet_that()`. Thiếu ánh xạ, khả năng, cấu hình hoặc có ngoại lệ thì trả `None`; không tự đoán hồ sơ. Nguồn: `app/khoi_phuc_phien.py:420`, `app/khoi_phuc_phien.py:449`, `app/khoi_phuc_phien.py:905`.
2. Controller của `vnc-xa` gửi Bearer tới `POST /ho-so/{id}/dieu-khien/gianh`, `/dieu-huong`, `/dien`, `/bam`, `/tin-hieu`, `/cookie-truc-tiep`, rồi nhả quyền. Thiếu URL/khóa → không dựng controller; lỗi HTTP/mạng → `LoiDichVu`; engine đang gom lỗi giành thành `trinh_duyet_ban`, kể cả lý do gốc khác 409. Nguồn: `modules/vnc-xa/module.py:165`, `modules/vnc-xa/module.py:212`, `modules/vnc-xa/module.py:239`, `modules/vnc-xa/module.py:559`, `app/khoi_phuc_phien.py:989`.
3. Muse có client riêng đi tới cùng giao thức trình duyệt: `GET /ho-so`, `GET /ho-so/{id}/cookie?mien=...`, Bearer bắt buộc theo client. Thiếu hồ sơ gắn đã thoát trước khi tạo client; thiếu URL thoát trước HTTP; lỗi danh sách/cookie có thể bị gom thành `loi_dich_vu`. Nguồn: `modules/muse2api/lam_moi_cookie.py:138`, `modules/muse2api/lam_moi_cookie.py:249`, `modules/vnc-xa/module.py:493`, `modules/vnc-xa/module.py:524`.
4. **Máy đăng nhập** có đường riêng cho làm mới JWT ChatGPT: `danh_sach_ho_so()` → `GET /v1/profiles`, `lam_moi_jwt(hồ_sơ)` → `GET /v1/chatgpt/{id}/refresh-jwt`. Client riêng của ChatGPT chỉ được tạo khi `_dich_vu_dang_nhap_url` có cấu hình. Đây không phải lời gọi của `chatgpt-web.lam_moi_phien()`. Nguồn: `modules/chatgpt-web/lam_moi_jwt.py:176`, `modules/may-dang-nhap/module.py:1039`, `modules/may-dang-nhap/module.py:1047`, `modules/chatgpt-web/module.py:1129`.
5. Máy đăng nhập phân biệt timeout `het_gio`, lỗi kết nối `khong_noi_duoc_dich_vu`, URL sai, khóa sai 401/403, 404, 5xx; không thể xác định mã nào đã xảy ra ở máy thật bằng log hiện có. Nguồn: `modules/may-dang-nhap/module.py:810`, `modules/may-dang-nhap/module.py:849`, `modules/may-dang-nhap/module.py:874`.

Không có log container phụ **không chứng minh không có HTTP**: có thể thoát từ điều kiện tiên quyết trước HTTP, hoặc dịch vụ không ghi ở mức đang xem. Không đọc cấu hình sống và không có log hai dịch vụ trong `chan-doan/`, nên chưa xác nhận chúng được cấu hình/đang với tới đúng địa chỉ.

### Điểm mất lý do và đường thử thêm sau (d)

- **Mất ngay ở module Muse:** `kq_lm['ma']` như thiếu cấu hình/hồ sơ/nghỉ/lỗi dịch vụ bị đổi thành `het_han/401`, không giữ nguyên mã. Nguồn: `modules/muse2api/module.py:479`, `modules/muse2api/module.py:505`.
- **Bỏ qua (b) im lặng:** điều kiện thiếu mật khẩu hoặc thiếu phương thức không có bản ghi kết quả `bo_qua` và mã lý do. Nguồn: `app/khoi_phuc_phien.py:942`, `app/khoi_phuc_phien.py:954`.
- **Mất lịch sử ở engine:** `ma_loi_cuoi` được ghi đè; nếu (c) thất bại thì `_vao_can_nguoi` chỉ nhận câu chung, bỏ mã và HTTP trước đó. Trạng thái bền chỉ giữ bộ đếm/cờ/hướng dẫn/lý do, không lịch sử tầng. Nguồn: `app/khoi_phuc_phien.py:917`, `app/khoi_phuc_phien.py:1019`, `app/khoi_phuc_phien.py:1064`, `app/khoi_phuc_phien.py:764`.
- **Log thường chỉ có câu cuối:** lỗi tầng (a)/(b) là INFO, câu `can_nguoi` là WARNING; không có cấu hình log thực tế để kết luận INFO đã bị lọc hay chưa, nhưng đây là điểm giải thích khả dĩ cho bản log chỉ có kết quả cuối. Nguồn: `app/khoi_phuc_phien.py:933`, `app/khoi_phuc_phien.py:1021`, `app/khoi_phuc_phien.py:875`.
- **Sau (d) vẫn có một đường thử khác:** `_chay_khoi_phuc` tra email qua danh tính và gọi `kho_tai_khoan.thu_dang_nhap_lai()`, dùng công tắc/giãn cách/bộ đếm hai lỗi **riêng**. Thiếu email thì bỏ qua. Hệ thống ghi kết quả đăng nhập riêng nhưng dict trả chỉ có `thu/thanh_cong`, và caller bỏ các `ly_do` khi `thu=False`. Nguồn: `app/tu_lam_moi.py:240`, `app/kho_tai_khoan.py:2178`, `app/kho_tai_khoan.py:2244`, `app/kho_tai_khoan.py:2275`, `app/kho_tai_khoan.py:2282`, `app/kho_tai_khoan.py:2285`.
- Đường thử thêm này không kiểm `kq.can_nguoi` do CAPTCHA hay do hết tầng, không đối chiếu chốt `hong_b_lien_tiep` của engine. Cần thống nhất điều phối/ngân sách; không đề xuất nới hai lần thử hoặc tự vượt xác minh. Nguồn: `app/tu_lam_moi.py:240`, `app/khoi_phuc_phien.py:1023`, `app/kho_tai_khoan.py:2198`.

**Bổ sung sau khi rà mối nối:** không tìm thấy triển khai `danh_tinh_id_cua` trong mã module. Cả cầu nối controller của engine lẫn `email_cua_phien` đều phụ thuộc phương thức này. Có **hai loại registry riêng**: registry của lõi `tu_lam_moi.dang_ky_trinh_duyet(module_id, factory)` và factory của từng thể hiện module, ví dụ `module.dang_ky_trinh_duyet(factory)`. Không tìm thấy nơi đăng ký cho cả hai trong mã vận hành đã rà. Vì vậy chỉ hiện diện container/module trình duyệt **không tự cấp được controller** cho luồng nền này; cũng không tự biến `tk.ho_so` trong bản ghi riêng thành danh tính/hồ sơ engine yêu cầu. Đây là thiếu mối nối trong mã kho; chưa xác định có can thiệp/đăng ký ngoài mã kho trên phiên chạy thật hay không. Nguồn: `app/khoi_phuc_phien.py:428`, `app/kho_tai_khoan.py:2292`, `app/tu_lam_moi.py:122`, `app/tu_lam_moi.py:131`, `modules/chatgpt-web/module.py:731`, `modules/gemini-web/module.py:300`. Phép đếm và phạm vi đầy đủ ghi tại Q5.

**Bất nhất đường lấy token ChatGPT:** module đọc cookie tên `access_token` ở cả đường mật khẩu và tái dùng hồ sơ; dịch vụ máy đăng nhập trong chính kho ưu tiên `GET /api/auth/session`, trường JSON `accessToken`, và phân biệt rõ cookie phiên NextAuth không phải Bearer token. Chưa có dữ liệu thật chứng minh tài khoản đang dính nhánh này, nhưng hai hợp đồng thu token khác nhau là điểm phải sửa/kiểm bằng fixture mô phỏng đúng cấu trúc trình duyệt. Nguồn: `modules/chatgpt-web/module.py:483`, `modules/chatgpt-web/module.py:1053`, `dich-vu/may-dang-nhap/src/chatgpt_login.py:301`, `dich-vu/may-dang-nhap/src/chatgpt_login.py:356`.

## Q3 — Token/session theo từng nhà cung cấp

### Kho chung và ý nghĩa “đã mã hóa”

- **Cấu hình bí mật của module:** lõi tách trường bí mật theo manifest, lưu qua `kho.ghi_bi_mat(module_id, ...)`; vị trí logic `bi_mat/<module>.json` dưới thư mục dữ liệu. Đây là nơi giữ danh sách cookie/token/API key đầu vào của các module tương ứng. Nguồn: `app/kho.py:123`, `app/kho.py:262`.
- **Kho riêng:** `self.kho.doc/luu(tên)` đi vào `bi_mat/mo-dun/<module>/<tên>.json`; ghi quyền 0600, cùng cơ chế mã hóa. Bản ghi riêng chứa session ở một số module nên không được xem là công khai chỉ vì có tên `tai_khoan`. Nguồn: `app/ham_khoa.py:370`, `app/ham_khoa.py:392`, `app/ham_khoa.py:406`.
- **Mã hóa có điều kiện, chưa xác nhận trên bản chạy thật:** cơ chế AES-256-GCM dùng khóa chính đã cấu hình; không có khóa và không bật bắt buộc thì mã trả dữ liệu nguyên văn và cảnh báo một lần. Quyền 0600 **không đồng nghĩa** đã mã hóa. Không đọc khóa/cấu hình sống trong lượt này. Nguồn: `app/ham_khoa.py:107`, `app/ham_khoa.py:162`, `app/ham_khoa.py:228`, `app/kho.py:150`.
- **Mật khẩu khi sử dụng:** engine bao trong `BiMatTam` và xóa sau (b); kho riêng vẫn có thể lưu mật khẩu bền theo chính sách hiện có. Cần phân biệt bộ đệm tạm với kho bền, không đề xuất log nội dung hay chuyển mật khẩu sang chuỗi trạng thái. Nguồn: `app/khoi_phuc_phien.py:115`, `app/khoi_phuc_phien.py:1030`, `modules/chatgpt-web/module.py:689`.

### Ma trận tám module

“Có lịch lõi” dưới đây nghĩa là **có đường nối trong mã**, không xác nhận công tắc và tác vụ trên container thật. Vòng thường mặc định 1.800 giây, nghỉ giữa tài khoản 30 giây; kiểm khóa có trạng thái cần người sẽ bị bỏ qua. Vòng JWT riêng mặc định 21.600 giây, giãn khóa 5 giây. Nguồn: `app/tu_lam_moi.py:99`, `app/tu_lam_moi.py:109`, `app/tu_lam_moi.py:412`, `app/lam_moi_jwt.py:63`, `app/lam_moi_jwt.py:88`.

| Module | Đầu vào và đường lấy token/session | Nơi giữ bí mật | Phát hiện hết hạn | Làm mới chủ động | Tầng (a)/(b) của lõi |
|---|---|---|---|---|---|
| `chatgpt-web` | Token Bearer dán qua `tai_khoan`; mật khẩu/hồ sơ Google. Module đọc cookie `access_token`; dịch vụ đọc `/api/auth/session` → `accessToken`; kiểm qua `/backend-api/me`. `modules/chatgpt-web/module.py:1460`, `modules/chatgpt-web/module.py:1050`, `dich-vu/may-dang-nhap/src/chatgpt_login.py:301`. | Cấu hình bí mật `tai_khoan`; kho riêng `tai_khoan` chứa `phien`, email/hồ sơ, `mat_khau`, `totp`, `jwt_lam_moi`; token trong RAM client. Mã hóa theo điều kiện chung. `modules/chatgpt-web/module.py:616`, `modules/chatgpt-web/module.py:678`, `modules/chatgpt-web/module.py:1384`. | HTTP 401/403 từ client → xác thực; JWT riêng đọc `exp`, không phải đợi 401. `modules/chatgpt-web/client.py:330`, `modules/chatgpt-web/lam_moi_jwt.py:279`. | Có lịch lõi kiểm phiên; **có lịch JWT riêng**, ngưỡng ngày do module quyết; thiếu URL dịch vụ không gọi mạng, trả `ma=chua_cau_hinh_dich_vu` nhưng `ok=True`. `modules/chatgpt-web/module.py:1212`, `modules/chatgpt-web/lam_moi_jwt.py:308`. | Có (a), (b), liệt kê khóa; (a) **chỉ kiểm token cũ**, không gọi `lam_moi_jwt`. (b) cần mật khẩu/controller/email; mối nối email/controller nền đang thiếu như Q2. `modules/chatgpt-web/module.py:1129`, `modules/chatgpt-web/module.py:1152`, `modules/chatgpt-web/module.py:1198`. |
| `claude-web` | Cookie/`sessionKey` dán; mật khẩu hoặc tái dùng hồ sơ Google. Đọc cookie `sessionKey`, GET `/api/organizations` → tổ chức `uuid`. `modules/claude-web/module.py:403`, `modules/claude-web/module.py:514`, `modules/claude-web/client.py:92`. | Cookie bền ở cấu hình; kho riêng `mat_khau`, `tai_khoan_nv93` chỉ giữ siêu dữ liệu email/hồ sơ/tổ chức, không chép `sessionKey` trong `ban_ghi`; cookie còn ở RAM `_accs`/client. Mã hóa kho theo điều kiện chung. `modules/claude-web/module.py:247`, `modules/claude-web/module.py:125`, `modules/claude-web/module.py:716`. | (a) đổi lỗi 401/403 thành `het_han/401`, nhưng `lay_org_id()` **trả `_org_id` cache trước HTTP**, nên lần kiểm sau có thể báo khỏe bằng dữ liệu cũ. `modules/claude-web/module.py:758`, `modules/claude-web/client.py:94`. | Có lịch kiểm (a), không tìm thấy lịch xoay session riêng hoặc refresh token trong module; đăng nhập mới thuộc (b)/luồng module. `modules/claude-web/module.py:758`, `modules/claude-web/module.py:1070`. | Có (a)/(b)/liệt kê khóa, điều kiện mật khẩu của engine vẫn áp dụng. `modules/claude-web/module.py:779`, `modules/claude-web/module.py:1070`, `app/khoi_phuc_phien.py:954`. |
| `gemini-web` | Chuỗi cookie `__Secure-1PSID`, tùy chọn `__Secure-1PSIDTS`; mật khẩu/hồ sơ Google. GET `/` → HTML `SNlM0e`; dùng trường `at` khi gọi batchexecute. `modules/gemini-web/client.py:300`, `modules/gemini-web/client.py:338`, `modules/gemini-web/client.py:373`. | Cấu hình `cookies`; kho riêng bản ghi tài khoản, `mat_khau`, `totp`; `SNlM0e`/cookie jar trong RAM. `Set-Cookie` xoay PSIDTS chỉ cập nhật jar RAM, không thấy đường ghi cookie jar về cấu hình trong client. `modules/gemini-web/module.py:1060`, `modules/gemini-web/module.py:247`, `modules/gemini-web/module.py:944`, `modules/gemini-web/client.py:355`. | HTTP 401/403 hoặc thiếu `SNlM0e` kèm dò chuỗi toàn HTML → xác thực; thiếu token không khớp chuỗi → máy chủ. `modules/gemini-web/client.py:328`, `modules/gemini-web/client.py:349`. | Có lịch kiểm (a); không tìm thấy refresh token/OAuth token riêng. (a) tạo client mới từ cookie lưu và chỉ chạy `init`, không phải xoay cookie bền. `modules/gemini-web/module.py:985`, `modules/gemini-web/module.py:1050`. | Có (a)/(b), có hook `bao_loi_phien`. Không phải thiếu triển khai. `modules/gemini-web/module.py:1003`, `modules/gemini-web/module.py:1208`. |
| `grok-web` | Cookie jar cần `sso`; mật khẩu/hồ sơ Google. Lấy UID từ `x-userid`, nếu thiếu mới GET `/api/auth/session` → `session.userId`. `modules/grok-web/module.py:197`, `modules/grok-web/client.py:192`. | Cấu hình cookie, kho riêng `tai_khoan`, `mat_khau`, `totp`, cách đăng nhập; RAM jar/UID. Mã hóa theo điều kiện chung. `modules/grok-web/module.py:587`, `modules/grok-web/module.py:685`, `modules/grok-web/module.py:1188`. | Có nhận diện lỗi phiên lúc chat; (a) kiểm bằng `lay_uid_tu_phien`, nhưng có `x-userid` thì **không kiểm HTTP**. Hơn nữa lỗi mạng từ helper cũng dùng `LoiPhienGrokWeb`, ngoài cùng đổi thành `het_han/401`. `modules/grok-web/client.py:198`, `modules/grok-web/client.py:215`, `modules/grok-web/module.py:1076`. | Có lịch lõi kiểm (a), không tìm thấy lịch xoay cookie/refresh token riêng; kết quả kiểm có khoảng trống kể trên. `modules/grok-web/module.py:1062`, `modules/grok-web/module.py:1390`. | Có (a)/(b). Module (b) có đường Google không cần mật khẩu, nhưng engine hiện chặn trước bằng điều kiện **phải có mật khẩu**, lại truyền email rỗng ở luồng nền. `modules/grok-web/module.py:1086`, `app/khoi_phuc_phien.py:954`, `app/tu_lam_moi.py:228`. |
| `muse2api` | Cookie gồm `hatch_sess`; POST `/api/auth/check` → `access_token`; GET `/api/session` → `vm_id`; POST `/api/hatch/token` → `token` cho kết nối VM. **Không có refresh token** trong luồng giao thức. `modules/muse2api/protocol.py:99`, `modules/muse2api/protocol.py:115`, `modules/muse2api/protocol.py:137`. | Cấu hình `cookies`; kho riêng `tai_khoan_nv93`/hồ sơ và `lam_moi_cookie`; access/hatch token dùng khi tạo Gateway, không lưu bền trong đường bootstrap. Mã hóa kho theo điều kiện chung. `modules/muse2api/module.py:241`, `modules/muse2api/module.py:587`, `modules/muse2api/module.py:1049`, `modules/muse2api/protocol.py:168`. | Bootstrap 401/403 → `AuthError`; lỗi mạng/đáp án khác phân biệt trong protocol nhưng một số mã bị gom ở (a). `modules/muse2api/protocol.py:103`, `modules/muse2api/module.py:479`. | Có lịch kiểm (a); **cookie bị từ chối mới** kích lấy cookie mới từ hồ sơ đã gắn qua dịch vụ, có trần ngày/nghỉ; không thấy lịch riêng dựa hạn cookie. `modules/muse2api/module.py:455`, `modules/muse2api/lam_moi_cookie.py:249`. | Có (a), có phương thức (b) nhưng (b) chỉ cần người và kho mật khẩu luôn `None`, nên engine nền bỏ qua; có T0–T3 riêng không được tự suy là đường engine đã gọi. `modules/muse2api/module.py:402`, `modules/muse2api/module.py:513`, `modules/muse2api/module.py:615`. |
| `openaicodex` | OAuth PKCE authorization code hoặc refresh token dán; POST `https://auth.openai.com/oauth/token` với `grant_type=authorization_code`/`refresh_token`; trường `access_token`, `refresh_token`, `expires_in/expires_at`. `modules/openaicodex/oauth.py:36`, `modules/openaicodex/oauth.py:163`, `modules/openaicodex/oauth.py:387`. | Kho riêng `tai_khoan` giữ access/refresh token, hạn, mã tài khoản bền; cấu hình đầu vào refresh token; cache RAM có khóa theo refresh token. Mã hóa kho theo điều kiện chung. `modules/openaicodex/module.py:153`, `modules/openaicodex/module.py:235`, `modules/openaicodex/oauth.py:302`. | Kiểm `expires_at`/claim `exp`; chat 401 ép refresh rồi thử lại có trần; 403 vô hiệu; refresh lỗi vĩnh viễn khác lỗi tạm. `modules/openaicodex/module.py:810`, `modules/openaicodex/module.py:1041`, `modules/openaicodex/module.py:1060`. | Có lịch lõi gọi (a), module chỉ refresh khi gần hạn; chat cũng có đường refresh riêng, có khóa/cache chống đổi refresh token trùng. `modules/openaicodex/module.py:869`, `modules/openaicodex/oauth.py:338`. | Có (a)/liệt kê khóa; **không tìm thấy (b) mật khẩu** trong module này. OAuth cần người khi mất quyền/refresh token chết; không áp suy luận cookie web vào đây. `modules/openaicodex/module.py:869`, `modules/openaicodex/module.py:891`. |
| `antigravity` | Module chỉ có khóa cầu nối; tài khoản Google đã đăng nhập tương tác trong từng HOME của CLI `agy`. POST cầu `/dang-nhap/kiem-tra` chỉ kiểm phiên, **không dùng mật khẩu/TOTP**, không đọc token Google. `modules/antigravity/module.py:42`, `modules/antigravity/module.py:207`. | Lõi giữ khóa cầu trong cấu hình bí mật; token upstream do `agy` giữ trong HOME, cầu nối chủ đích không mở file token. **Không tìm thấy bằng chứng định dạng/mã hóa token agy**; không đọc HOME thật. `dich-vu/antigravity-cau-noi/cau_noi.py:18`, `modules/antigravity/module.py:119`. | Cầu kiểm `/usage` không dùng cache khi yêu cầu kiểm phiên, phản hồi `da_dang_nhap`/`can_nguoi`; thông tin lỗi cầu gom `cau_noi_loi` ở module. `dich-vu/antigravity-cau-noi/cau_noi.py:392`, `modules/antigravity/module.py:226`. | Không tìm thấy `lam_moi_phien`, `dang_nhap_tu_dong`, `khoa_tai_khoan` hay lịch refresh token của lõi cho module. Không suy lịch CLI nội bộ từ mã cầu. `modules/antigravity/module.py:207`, `app/tu_lam_moi.py:494`. | Không tham gia (a)/(b). Muốn phiên đầu vào phải thao tác tương tác tại đúng tài khoản CLI; `dang_nhap()` ở đây thực chất kiểm phiên sẵn có. `modules/antigravity/module.py:208`. |
| `gemini-api` | API key tĩnh `api_keys` (và tùy chọn `proxy_token`), không có mật khẩu/cookie/OAuth session. Header Bearer cho OpenAI-compatible, `x-goog-api-key` cho API gốc. `modules/gemini-api/module.py:234`, `modules/gemini-api/module.py:287`. | Cấu hình bí mật qua lõi; key RAM trong bộ chuyển tiếp, không có token phiên cần xoay do module này tạo. Mã hóa theo điều kiện chung. `modules/gemini-api/module.py:237`, `app/kho.py:262`. | Kiểm key khi cài qua model/sức khỏe, phân loại lỗi có cấu trúc khi gọi; không có hạn JWT/session để lên lịch refresh. `modules/gemini-api/module.py:98`, `modules/gemini-api/module.py:239`. | Không tìm thấy (a)/(b)/liệt kê khóa cho vòng khôi phục phiên. Làm mới danh sách model không phải làm mới API key. `modules/gemini-api/module.py:234`, `app/tu_lam_moi.py:494`. | Không tham gia (a)/(b); key bị thu hồi/sai quyền/chặn nguồn cần xử lý key/quyền/tuyến tương ứng, không thử đăng nhập web. `modules/gemini-api/module.py:206`. |

Hai vòng được khởi động riêng trong lifespan: lịch kiểm phiên và lịch JWT đều có đường nối, nên không đúng nếu nói toàn hệ thống không có làm mới chủ động. Tuy nhiên “có lịch” khác “đã xoay được phiên”: nhiều (a) chỉ kiểm lại dữ liệu cũ; việc một lần kiểm thất bại thường chưa tự đẩy lên các tầng sau. Nguồn: `app/main.py:86`, `app/main.py:89`, `app/tu_lam_moi.py:422`.

Riêng `openaicodex` có mã trong kho nhưng không xuất hiện trong danh sách module nạp lúc khởi động ở dòng 4 của `chan-doan/nhat-ky-web2api-72h.txt`. Vì vậy không coi cả tám module trong bảng là đã chạy trên container của bộ log này.

## Q4 — Khả năng quan sát từng tầng

**Quản trị viên có xem được một số kết quả cuối và mã riêng của bộ JWT, nhưng không tái dựng đầy đủ nguyên nhân từng tầng của một lượt khôi phục.** Không thể khôi phục lại các lý do đã bị bỏ khỏi kết quả bằng cách chỉ sửa giao diện.

| Kênh | Hiện đọc được gì theo mã | Giới hạn |
|---|---|---|
| POST `/api/tai-khoan/khoi-phuc` | `KetQuaKhoiPhuc.sang_dict`: thành công, tầng cuối, mã cuối, HTTP, cờ cần người, hướng dẫn, khóa mới, vé noVNC. `app/tuyen.py:5756`, `app/khoi_phuc_phien.py:101`. | Không có mảng/bản ghi từng tầng; khi cuối (d), mã cũ/HTTP cũ mất. `app/khoi_phuc_phien.py:1064`. Vé noVNC chỉ trả đúng người gọi, không đề xuất đưa vào nhật ký. |
| GET `/api/tai-khoan/khoi-phuc/trang-thai` | Cờ cần người, bộ đếm (b), chốt ngừng, lý do và hướng dẫn hiện tại. `app/tuyen.py:5779`, `app/khoi_phuc_phien.py:764`. | Không có thời điểm từng tầng, kết quả bỏ qua, nguồn lỗi hay lịch sử lượt. Ba lần (d) có thể ghi đè cùng một câu. |
| GET `/api/modules/{id}/jwt-trang-thai` | Nếu module có khả năng: thời hạn JWT, trạng thái làm mới gần nhất, thời điểm thành công, `ma_loi`, cảnh báo. `app/tuyen.py:1404`, `modules/chatgpt-web/module.py:1416`. | Đây là sổ JWT riêng, không phải lịch sử engine (a)→(d); `chua_cau_hinh_dich_vu` chỉ là trạng thái, không có chuỗi kết quả các tầng. |
| Nhật ký quản trị `/api/nhat-ky` | Dòng cần người có tầng/mã **cuối** trong tóm tắt; cấu trúc hệ thống có `luc`, `kenh`, `muc`, `tom_tat`, `ms`, `them`. `app/tu_lam_moi.py:264`, `app/tuyen.py:1889`, `app/nhat_ky.py:299`. | Call site recovery chưa đưa kết quả từng tầng vào `them`; tăng loglevel không lấy lại được nhánh bỏ qua hoặc `kq_lm['ma']` đã bị bỏ. |
| Log tiến trình | Thành công/thất bại (a)/(b) ở INFO; (d), ngoại lệ và một số lỗi dịch vụ ở WARNING. `app/khoi_phuc_phien.py:933`, `app/khoi_phuc_phien.py:1021`, `app/khoi_phuc_phien.py:875`. | Bản log được cung cấp không có INFO của recovery, HTTP nguồn, thời điểm hay mã lượt. **Không tìm thấy** cấu hình logging thực tế trong bằng chứng để xác định do lọc INFO, thu log thiếu hay phiên bản triển khai. |
| Giao diện AI | Có hiển thị mã/hướng dẫn của đăng nhập, kết quả gần nhất; có gọi API trạng thái JWT theo khả năng. `web/He-thong-AI.dc.html:1393`, `web/He-thong-AI.dc.html:1664`, `web/He-thong-AI.dc.html:1977`. | Không tìm thấy nơi gọi `/api/tai-khoan/khoi-phuc/trang-thai` trong `web/*.js`/`web/*.html` đã tìm; không có giao diện lịch sử từng tầng do lõi cung cấp. Đây là kết luận tĩnh, không phải kiểm giao diện đang chạy. |

### Đề xuất tối thiểu, dùng cơ chế nhật ký sẵn có

1. **Một mã lượt chung**, một sự kiện cấu trúc cho **mỗi tầng được xét**, kể cả `bo_qua`, và một sự kiện kết thúc. Dùng `nhat_ky.ghi(..., **them)` hiện có; `luc` UTC đã được hệ thống sinh, `ms` đã có. Không tạo kho/framework quan sát mới. Hệ thống đang cho tối đa 20 trường thêm, đủ cho đề xuất này. Nguồn: `app/nhat_ky.py:260`, `app/nhat_ky.py:286`.
2. Các trường tối thiểu: `luot_id`, `module`, khóa tài khoản mờ, `tang`, `ket_qua` (`thanh_cong`, `that_bai`, `bo_qua`, `can_nguoi`), `ma_loi` trung lập, `nguon_loi` (nhà cung cấp/dịch vụ phụ/cấu hình/điều phối), HTTP nếu có, `luc`, `ms`. `ma_loi` phải là mã cấu trúc đã chuẩn hóa; không lấy chữ trong thân phản hồi làm quy tắc. Giữ riêng mã nguyên nhân với quyết định `can_nguoi`: chuẩn hóa hiện tại đang ép mọi mã có cờ đó thành `can_nguoi`, nên không đủ để giải thích vì sao. Nguồn: `app/khoi_phuc_phien.py:127`, `app/khoi_phuc_phien.py:140`.
3. Với điều kiện tiên quyết, ghi cờ và mã: `thieu_mat_khau`, `thieu_email`, `khong_co_anh_xa_ho_so`, `chua_cau_hinh_dich_vu`, `ngung_sau_hai_loi`, `dang_nghi`, `khong_ho_tro`. Ghi cả trường hợp không gọi được tầng; không viết “đã thử” cho tầng chưa gọi. Đây là tập giá trị hợp đồng điều phối, **không phải danh sách từ khóa dò lỗi upstream**. Các điểm gắn: `app/khoi_phuc_phien.py:905`, `app/khoi_phuc_phien.py:942`, `app/khoi_phuc_phien.py:1039`.
4. Giữ nguyên mã trả về của adapter Muse/JWT và nguồn HTTP qua các lớp; hiển thị lịch sử từ cùng bản ghi cho API/giao diện, không dựng lại từ câu log. Tái sử dụng quyền quản trị của router và kiểm khóa thuộc module trước khi đọc lịch sử. Nguồn: `app/tuyen.py:89`, `app/tuyen.py:110`, `app/tuyen.py:5165`.
5. **Không ghi** mật khẩu, TOTP, cookie, access/refresh token, đoạn đầu token, Authorization, nội dung trang/thân phản hồi, email thật, đường hồ sơ thật hoặc vé noVNC. Không dùng hash của bí mật làm nội dung chẩn đoán mới; ưu tiên mã tài khoản bền khi module có. Mã lượt ngẫu nhiên và cờ/số đếm đủ nối vết. Bộ làm sạch hiện có là lớp phòng vệ bổ sung; dữ liệu đầu vào sự kiện phải an toàn ngay từ nơi tạo. Nguồn: `app/nhat_ky.py:275`, `app/khoi_phuc_phien.py:815`.

Ví dụ **đề xuất**, không phải sự kiện đã quan sát: một lượt có `(a, that_bai, phien_bi_tu_choi, nha_cung_cap, 401)`, `(b, bo_qua, thieu_mat_khau, cau_hinh)`, `(c, bo_qua, khong_co_tai_khoan_ke, dieu_phoi)`, `(d, can_nguoi, het_duong_khoi_phuc, dieu_phoi)`, cùng một `luot_id` và thời điểm riêng từng bản ghi. Không được tự điền chuỗi này cho hai tài khoản thật đang điều tra.

## Q5 — Gốc lỗi, phân loại và hướng sửa

**A**: sửa được cơ chế bằng mã và test giả. **B**: điều kiện cần chủ kho thao tác; không đồng nghĩa đã chứng minh điều kiện đó đang thiếu. **C**: nguyên nhân sự cố cụ thể chưa chốt được bằng dữ liệu hiện có. Một lỗi A có thể được chứng minh tĩnh nhưng mức đóng góp của nó vào lần hỏng thật vẫn thuộc C. Mọi hướng sửa dưới đây là **đề xuất**, chưa sửa mã/chạy thử.

### Phép đo phạm vi cùng lớp

Các số dưới đây lấy từ lệnh vừa chạy; không phải ước lượng. Đếm **dòng khớp** trong đúng phạm vi nêu ở từng lệnh, không đếm số tài khoản hoặc tự coi mọi dòng khớp là một lỗi độc lập. `test/` không nằm trong phép đếm mã vận hành; test hiện có được đọc riêng để nhận diện chỗ còn thiếu.

```sh
# M1: triển khai hợp đồng định danh trong app/ và modules/ — 0 dòng
grep -RhE --include='*.py' '^[[:space:]]*(async[[:space:]]+)?def[[:space:]]+danh_tinh_id_cua\(' app modules | wc -l

# M2: tên factory có dấu gọi — 9 dòng; mở từng kết quả: 5 định nghĩa + 4 docstring, 0 lời gọi vận hành
grep -RhE --include='*.py' 'dang_ky_trinh_duyet\(' app modules | wc -l
# Đã kiểm thêm toàn bộ tên, kể cả khả năng getattr: kết quả chỉ có chú thích/định nghĩa/docstring
grep -Rn --include='*.py' 'dang_ky_trinh_duyet' app modules

# M3: chuyển email của đối tượng đầu vào thẳng cho đường đăng nhập — 8 dòng trong 4 module
grep -h 'tai_khoan.email, bm' modules/chatgpt-web/module.py modules/claude-web/module.py modules/gemini-web/module.py modules/grok-web/module.py | wc -l

# M4: ghi đè mã lỗi cuối hoặc thay bằng câu tổng hợp — 3 dòng
grep -cE 'ma_loi_cuoi = kq.ma_loi|đã thử làm mới phiên, đăng nhập lại và chuyển tài khoản' app/khoi_phuc_phien.py

# M5: hai chốt 2 lỗi ở hai sổ riêng — 2 dòng
grep -hE 'HONG_B_TOI_DA = 2|hong_lien_tiep.*>= 2' app/khoi_phuc_phien.py app/kho_tai_khoan.py | wc -l

# M6: hai đường lấy Bearer từ tên cookie đoán trước — 2 dòng
grep -c 'cookie.get("access_token")' modules/chatgpt-web/module.py

# M7: hai shortcut dùng metadata/cache thay vì kiểm mạng — 2 dòng
grep -hE 'if self\._org_id:|uid = \(cookies.get\("x-userid"\)' modules/claude-web/client.py modules/grok-web/client.py | wc -l

# M8: điểm gọi tầng (a) của vòng định kỳ — 1 dòng
grep -c 'kq = await kp._goi_an_toan(lam_moi' app/tu_lam_moi.py

# M9: điểm cần soát việc gán lỗi xác thực từ 401/403 hoặc chuỗi HTML — 13 dòng, KHÔNG khẳng định cả 13 đều sai
grep -hE 'if ma in \(401, 403\):|if "accounts.google.com" in r.text|if e.ma in \(401, 403\):|if dap.status_code in \(401, 403\):|if r.status_code in \(401, 403\):' modules/gemini-web/client.py modules/chatgpt-web/client.py modules/claude-web/module.py modules/grok-web/client.py modules/muse2api/protocol.py | wc -l

# M10: đồng nhất lỗi khóa dịch vụ với hồ sơ đăng xuất — 1 dòng
grep -c 'if kq.get("ma_loi") == "sai_khoa_dich_vu"' modules/chatgpt-web/lam_moi_jwt.py

# M11: timeout 30 giây và deadline 300 giây — 3 dòng (1 hằng client, 1 endpoint, 1 vòng nền dịch vụ)
grep -hE 'HET_GIO_GOI = 30\.0|deadline = time.time\(\) \+ 300' modules/may-dang-nhap/module.py dich-vu/may-dang-nhap/src/main.py | wc -l

# M12: hai helper dừng trước HTTP nếu chưa cấu hình URL dịch vụ — 2 dòng
grep -h 'if not url:' modules/chatgpt-web/lam_moi_jwt.py modules/muse2api/lam_moi_cookie.py | wc -l

# M13: 6/8 module có tầng (a); kiểm thêm mẫu tên (a)|(b) cho 11 định nghĩa, thấy 5 tầng (b)
grep -hE 'async def lam_moi_phien\(' modules/chatgpt-web/module.py modules/claude-web/module.py modules/gemini-web/module.py modules/grok-web/module.py modules/muse2api/module.py modules/openaicodex/module.py modules/antigravity/module.py modules/gemini-api/module.py | wc -l
grep -hE 'async def (lam_moi_phien|dang_nhap_tu_dong)\(' modules/chatgpt-web/module.py modules/claude-web/module.py modules/gemini-web/module.py modules/grok-web/module.py modules/muse2api/module.py modules/openaicodex/module.py modules/antigravity/module.py modules/gemini-api/module.py | wc -l
grep -hE 'async def dang_nhap_tu_dong\(' modules/chatgpt-web/module.py modules/claude-web/module.py modules/gemini-web/module.py modules/grok-web/module.py modules/muse2api/module.py modules/openaicodex/module.py modules/antigravity/module.py modules/gemini-api/module.py | wc -l
```

### G1 — A: thiếu mối nối danh tính, email và controller

- **Lớp lỗi:** bên gọi và module không hoàn tất hợp đồng định danh/khả năng. Tác vụ nền chỉ truyền khóa; engine cần `danh_tinh_id_cua` để lấy hồ sơ, đường thử thêm cần cùng phương thức để lấy email. M1 cho **0 triển khai**, M2 cho **0 nơi đăng ký factory vận hành** sau khi phân loại 9 kết quả. M3 cho **8 chỗ** thuộc bốn module chuyển email đầu vào xuống đường đăng nhập; vì thế lỗi không chỉ giới hạn ChatGPT. Nguồn: `app/tu_lam_moi.py:228`, `app/khoi_phuc_phien.py:428`, `app/khoi_phuc_phien.py:971`, `app/kho_tai_khoan.py:2292`.
- **Sửa theo nguyên tắc:** nối khóa tài khoản với danh tính/hồ sơ bằng bản ghi sở hữu chắc chắn, qua hợp đồng chung; module chịu trách nhiệm ánh xạ tài khoản riêng, lõi chỉ lấy metadata/controller. Không đoán từ tên hồ sơ, hậu tố token, email gần giống hoặc bảng tên provider trong lõi. Cho biết rõ khi thiếu metadata, và cấp controller theo khả năng đã khai. Đồng thời không dùng điều kiện “có mật khẩu” để chặn một khả năng SSO mà module xác nhận không cần mật khẩu. Điểm đổi: `app/khoi_phuc_phien.py:905`, `app/khoi_phuc_phien.py:942`, `app/kho_tai_khoan.py:2285`; adapter ở các module tương ứng, ví dụ `modules/chatgpt-web/module.py:655`, `modules/grok-web/module.py:1086`.
- **Test cần thêm:** module thật + registry thật + dịch vụ trình duyệt **giả**, kích từ `bao_loi_phien`, không tiêm controller bằng factory test để che lỗi nối; xác nhận email đúng tới bộ điền và chỉ hồ sơ thuộc tài khoản được dùng. Trường hợp không ánh xạ phải ghi `bo_qua`, không mở hồ sơ khác; SSO hợp lệ không bị chặn vì thiếu mật khẩu. Test không quyền/khóa khách/đổi module hoặc hồ sơ phải 401/403/404. Test hook hiện có chỉ thay `bao_loi_phien` bằng hàm ghi nhận, chưa chứng minh luồng controller chạy đến nơi: `test/test_web2api_nv91_noi_duong_chay.py:43`.
- **Rủi ro/thứ tự:** cao nếu nối nhầm danh tính hoặc kích hàng loạt mật khẩu rỗng/sai email. Chỉ nối sau khi có G2/G3; kiểm trước trên một tài khoản giả, không mở vòng đăng nhập cho cả bộ tài khoản thật.

### G2 — A: kết quả nhiều tầng bị thu thành một câu, thiếu bản ghi bỏ qua

- **Lớp lỗi:** mất thông tin qua lớp điều phối/adapter. M4 có **3 điểm** engine ghi đè/tổng hợp; ngoài ra Muse bỏ `kq_lm['ma']`, và wrapper bỏ `ly_do` của đường đăng nhập lại. Những trường hợp thiếu điều kiện nhìn giống thử xong rồi hỏng. Nguồn: `app/khoi_phuc_phien.py:932`, `app/khoi_phuc_phien.py:1019`, `app/khoi_phuc_phien.py:1064`, `modules/muse2api/module.py:505`, `app/tu_lam_moi.py:250`.
- **Sửa theo nguyên tắc:** giữ nguyên nhân, nguồn lỗi và từng kết quả/skip cho cùng mã lượt như Q4; câu cuối phải mô tả đúng những tầng đã làm. Không bổ sung danh sách từ khóa dịch thông báo. Điểm đổi: `app/khoi_phuc_phien.py:134`, `app/khoi_phuc_phien.py:919`, `app/khoi_phuc_phien.py:1038`, `modules/muse2api/module.py:479`, `modules/chatgpt-web/lam_moi_jwt.py:356`, `app/kho_tai_khoan.py:2282`.
- **Test cần thêm:** bảng trường hợp (a) 401, thiếu mật khẩu (b), controller mất kết nối, (c) không có khóa, cần người ở (a)/(b), và thành công sớm. Kiểm đúng số sự kiện, mã gốc, HTTP nguồn, thời điểm, cùng `luot_id`; API/giao diện đọc cùng dữ liệu. Chích bí mật **giả từ fixture hiện có** vào nội dung ngoại lệ và khẳng định không lọt log/JSON. Test hiện có kiểm cờ và số lượt nhưng không chuỗi kết quả từng tầng: `test/test_web2api_nv91_tu_lam_moi.py:255`.
- **Rủi ro/thứ tự:** ưu tiên đầu tiên để các lần đo sau giải thích được; nguy cơ chính là vô tình ghi bí mật. Chỉ ghi mã/cờ/số, không log thân lỗi hay đối tượng tài khoản.

### G3 — A: nhiều ngân sách thử lại, đường thử sau “cần người” không giữ chốt chung

- **Lớp lỗi:** quyết định dừng không được bảo toàn giữa các đường gọi. M5 thấy **2 chốt hai lỗi ở hai sổ riêng**; `_chay_khoi_phuc` gọi thêm `thu_dang_nhap_lai` khi engine đã trả `can_nguoi`, không phân biệt xác minh bắt buộc với hết phương án. Engine đặt trạng thái trước khi đường thử thêm chạy; nếu đường thêm thành công, wrapper chỉ đánh dấu module khỏe rồi `return`, không giải quyết trạng thái cần người đã ghi. Nguồn: `app/tu_lam_moi.py:240`, `app/tu_lam_moi.py:253`, `app/khoi_phuc_phien.py:874`, `app/khoi_phuc_phien.py:1023`, `app/kho_tai_khoan.py:2198`.
- **Còn chỗ cùng lớp:** lịch JWT gọi endpoint mà **bên trong có thể tự đăng nhập lại**, không chỉ lấy token; dịch vụ còn có vòng nền tự đăng nhập riêng. Đây là các cửa cần tính chung ngân sách và quyền dừng, không được coi tất cả là thao tác đọc vô hại. Nguồn: `dich-vu/may-dang-nhap/src/main.py:2189`, `dich-vu/may-dang-nhap/src/main.py:2396`. Vòng nền dịch vụ có cờ riêng, chưa chứng minh đang bật.
- **Hành vi hiện có lệch ranh giới brief:** trong (b), lõi hiện gọi `vuot_thu_thach_toi_da()` khi còn tín hiệu `thu_thach_truy_cap`; helper mặc định tối đa **3 lượt**, gọi `trinh_duyet.vuot_thu_thach()` rồi đọc tín hiệu lại, thay vì chuyển người ngay. Đây là đường mã đang có, không phải đề xuất mới và cũng chưa chứng minh đã chạy trong sự cố. Cần loại việc tự xử lý thử thách khỏi đường lõi theo phạm vi đã chốt; không xây thêm solver hoặc cơ chế né bot. Nguồn: `app/khoi_phuc_phien.py:314`, `app/khoi_phuc_phien.py:331`, `app/khoi_phuc_phien.py:369`, `app/khoi_phuc_phien.py:983`, `app/khoi_phuc_phien.py:1005`.
- **Sửa theo nguyên tắc:** quyết định cần người là rào dừng xuyên mọi caller; CAPTCHA/2FA/xác minh thiết bị phải chuyển người ngay. Một ngân sách đăng nhập tối đa hai lỗi liên tiếp cho **cùng tài khoản bền**, áp dụng cả đường tương tác dịch vụ khi nó có thể submit mật khẩu; một lượt đang chạy tại một thời điểm. Giữ logic nhà cung cấp ở module, lõi chỉ quản hợp đồng/gate chung. Phân biệt kiểm phiên/token không dùng mật khẩu với submit đăng nhập để lỗi hạ tầng không tiêu sai ngân sách mật khẩu. Lõi không được gọi helper cố xử lý thử thách thay cho quyết định cần người. Điểm đổi: `app/tu_lam_moi.py:240`, `app/khoi_phuc_phien.py:954`, `app/khoi_phuc_phien.py:983`, `app/kho_tai_khoan.py:2195`, `modules/chatgpt-web/lam_moi_jwt.py:375`.
- **Test cần thêm:** kích đồng thời chat, vòng định kỳ, API thủ công, JWT và đường tài khoản lưu bằng giả lập; tối đa hai submit thất bại cộng dồn, khởi động lại không xóa chốt. Cần người ở bất kỳ tầng nào phải không có submit/solver/fallback sau đó. Sau thành công được xác minh phải thống nhất trạng thái; chốt xác minh thật chỉ mở bởi thao tác người hợp lệ. Xóa `BiMatTam` cả khi hủy/ngoại lệ. Test hai lỗi hiện tại chỉ đếm đường engine, chưa bao trùm các sổ khác: `test/test_web2api_nv91_tu_lam_moi.py:233`.
- **Rủi ro/thứ tự:** **cao nhất: khóa tài khoản do thử quá tay** hoặc đăng nhập vào sai hồ sơ. Sửa trước G1/G4/G6, không tăng trần hai lần, không tự vượt CAPTCHA/2FA, không lách chốt bằng thay khóa hash khi token xoay.

### G4 — A: đường lấy Bearer ChatGPT không thống nhất với cấu trúc phiên

- **Lớp lỗi:** nhầm kiểu chứng chỉ và giả định nơi lưu token. M6 có **2 chỗ** đòi cookie `access_token`; dịch vụ cùng kho lấy JSON từ `/api/auth/session`, trường `accessToken`, và nói rõ không dùng NextAuth session cookie làm Bearer. Nguồn: `modules/chatgpt-web/module.py:483`, `modules/chatgpt-web/module.py:1053`, `dich-vu/may-dang-nhap/src/chatgpt_login.py:301`, `dich-vu/may-dang-nhap/src/chatgpt_login.py:356`.
- **Sửa theo nguyên tắc:** module lấy chứng chỉ theo hợp đồng phiên của nhà cung cấp, qua khả năng trình duyệt/dịch vụ có kiểm nguồn và quyền; không quét mọi giá trị trông giống JWT hoặc thêm danh sách tên cookie. Lõi chỉ vận chuyển kết quả, không biết trường riêng `accessToken`. Kiểm token mới qua client trước khi thay/lưu bền và gắn lại metadata. Điểm đổi: `modules/chatgpt-web/module.py:479`, `modules/chatgpt-web/module.py:1049`; nếu cần mở rộng hợp đồng controller thì giữ trung lập ở `app/khoi_phuc_phien.py:168`, `modules/vnc-xa/module.py:256`.
- **Test cần thêm:** browser/service giả chỉ có cookie phiên và JSON `accessToken`, không có cookie `access_token`; cả đường mật khẩu và tái dùng hồ sơ phải lấy đúng Bearer. Cookie opaque, response không token, sai kiểu và token không qua `/me` không được nhận thành công; lưu rồi nạp lại vẫn giữ quan hệ tài khoản/hồ sơ. Không gọi endpoint thật, không dùng token thật.
- **Rủi ro/thứ tự:** có thể hiện ra thành `khong_lay_duoc_phien` dù người dùng đã đăng nhập thành công; sau G3 và đi cùng G1. **Chưa chứng minh** đây là nhánh đã hỏng ở hai ID của log.

### G5 — A: kiểm sức sống dùng metadata cũ nên báo khỏe giả

- **Lớp lỗi:** nhầm sự tồn tại của định danh với bằng chứng phiên được chấp nhận. M7 có **2 shortcut**: Claude trả `_org_id` cache, Grok trả `x-userid` từ jar. Tầng (a) dựa vào chúng có thể thành công không có một kiểm chứng mới tới nhà cung cấp. Nguồn: `modules/claude-web/client.py:94`, `modules/claude-web/module.py:768`, `modules/grok-web/client.py:198`, `modules/grok-web/module.py:1072`.
- **Sửa theo nguyên tắc:** tách lấy định danh và kiểm phiên; khi khôi phục/kiểm hạn phải dùng bằng chứng xác thực mới hoặc bằng chứng có TTL được ghi rõ. Cache UID/org vẫn dùng cho chat bình thường khi phù hợp, nhưng không được đổi thành “phiên khỏe” mới. Giữ endpoint/giải mã riêng trong module. Điểm đổi: `modules/claude-web/module.py:758`, `modules/claude-web/client.py:92`, `modules/grok-web/module.py:1062`, `modules/grok-web/client.py:192`.
- **Test cần thêm:** có sẵn org cache hoặc `x-userid` nhưng máy chủ giả lần kiểm kế trả 401/403 thì không được thành công; kiểm số request và không bỏ qua HTTP. Lỗi mạng phải là chưa kiểm được, không thành khỏe hoặc hết hạn chắc chắn. Nếu dùng TTL, test bằng đồng hồ giả ở đúng biên.
- **Rủi ro/thứ tự:** false healthy làm trì hoãn khôi phục; ép gọi mạng quá dày gây tải/chặn nguồn. Sửa trước khi mở thêm nhánh định kỳ G6, vẫn dùng khoảng nghỉ và không tạo chat tốn lượt để kiểm.

### G6 — A: vòng định kỳ chỉ kiểm rồi bỏ kết quả thất bại thường

- **Lớp lỗi:** không nối kết quả phát hiện sang hành động khôi phục có điều kiện. M8 có **1 điểm gọi (a)**; đọc hết hàm thấy chỉ xử lý thành công hoặc `can_nguoi`. `False` với `het_han`, `loi_mang`, `loi_may_chu` rơi thẳng tới `return True`, không vào (b)/(c), không ghi kết quả riêng. M13 có **6 module** chịu hợp đồng (a), mức ảnh hưởng cụ thể tùy kiểu trả của mỗi module. Nguồn: `app/tu_lam_moi.py:419`, `app/tu_lam_moi.py:435`.
- **Sửa theo nguyên tắc:** mọi kết quả định kỳ phải được ghi và quyết định theo cấu trúc: phiên bị từ chối chắc chắn mới xếp khôi phục qua cùng single-flight/gate G3; lỗi tạm chỉ nghỉ/kiểm lại; tín hiệu cần người dừng. Không biến mọi `False` thành submit mật khẩu. Khi xoay token thay khóa, giữ liên hệ tài khoản bền để các sổ nghỉ/ngừng không lệch. Điểm đổi: `app/tu_lam_moi.py:406`, `app/tu_lam_moi.py:422`, `app/tu_lam_moi.py:175`.
- **Test cần thêm:** một vòng (a) hết hạn → đúng một recovery được phép; mạng lỗi → không submit; cần người/ngừng → không thử lại; đồng thời chat lỗi và vòng nền vẫn một lượt. Sau xử lý tay và kiểm phiên thành công, trạng thái nhất quán, không để `can_nguoi` cũ khóa vòng hoặc tự xóa chốt người chưa mở. Test hiện có mới chứng minh chạy/ngừng/bỏ qua và giãn tài khoản: `test/test_web2api_nv91_tu_lam_moi.py:192`, `test/test_web2api_nv91_tu_lam_moi.py:206`.
- **Rủi ro/thứ tự:** nối thẳng có thể kích cả bộ tài khoản lỗi do mạng chung. Chỉ triển khai sau G2/G3/G5/G7; mặc định không submit khi nguyên nhân còn chưa rõ.

### G7 — A: thiếu phân biệt lỗi tài khoản, truy cập chung, parser và mạng

- **Lớp lỗi:** kết luận vượt quá sức chứng minh của tín hiệu. M9 rà ra **13 điểm ứng viên** trong năm module; phải kiểm theo ngữ cảnh, không sửa máy móc cả 13. Gốc đã thấy: Gemini thiếu token cộng chuỗi toàn HTML bị coi hết hạn; Grok gói lỗi mạng/không UID thành `LoiPhienGrokWeb`, rồi (a) đổi cả thành `het_han/401`. Gemini đường model lại chỉ nhìn HTTP/danh sách rỗng nên khác nghĩa với `init()`. Nguồn: `modules/gemini-web/client.py:349`, `modules/gemini-web/client.py:359`, `modules/grok-web/client.py:215`, `modules/grok-web/client.py:232`, `modules/grok-web/module.py:1076`.
- **Sửa theo nguyên tắc:** giữ HTTP thật và nguồn lỗi, phân biệt `xac_thuc`, `truy_cap_bi_tu_choi`, `mang`, `sai_cau_truc`, `khong_xac_dinh` bằng hợp đồng cấu trúc do module cung cấp. Thiếu bằng chứng thì hoãn, không kết án 29 cookie; so kết quả giữa tài khoản có kiểm soát để nhận ra lỗi chung, không đánh dấu hỏng hàng loạt khi tất cả cùng tín hiệu không phân biệt. Cấm thêm chuỗi `signin`/từ vùng/quốc gia để đoán. Lõi chỉ hiểu mã trung lập, chi tiết nhà cung cấp ở module. Điểm đổi: `modules/gemini-web/client.py:328`, `modules/gemini-web/client.py:349`, `modules/gemini-web/module.py:1501`, `modules/grok-web/client.py:215`, `modules/grok-web/module.py:1076`; soát cùng lớp ở các vị trí M9.
- **Test cần thêm:** HTML 200 không `SNlM0e` nhưng có liên kết đăng nhập trang công khai, trang đổi cấu trúc, trang 403 chung, lỗi mạng cầu, và một tài khoản bị từ chối trong khi tài khoản khác thành công. Fixture HTTP/browser đều giả; chưa đủ tín hiệu phải cho mã chưa xác định, không gán hết hạn hay tự login. Grok lỗi kết nối không được bịa HTTP 401. Gemini model rỗng giữ danh sách cũ và nêu nguyên nhân cấu trúc phù hợp.
- **Rủi ro/thứ tự:** phân loại sai có thể gây nhiều lần đăng nhập không cần thiết và khóa tài khoản. Sửa trước G6, đồng thời bổ sung đo C để không chọn sai nguyên nhân upstream.

### G8 — A: nhầm miền lỗi xác thực dịch vụ phụ với phiên nhà cung cấp

- **Lớp lỗi:** mất nguồn gốc lỗi giữa hai biên xác thực. M10 có **1 nhánh** biến `sai_khoa_dich_vu` hoặc HTTP 401 thành `ho_so_dang_xuat`; đầu vòng sau bỏ vĩnh viễn khóa này. Nhưng `may-dang-nhap._goi` dùng đúng mã đó cho Bearer dịch vụ sai 401 và một số 403; phía dịch vụ kiểm khóa ở dependency trước khi vào endpoint. Nguồn: `modules/chatgpt-web/lam_moi_jwt.py:384`, `modules/chatgpt-web/lam_moi_jwt.py:289`, `modules/may-dang-nhap/module.py:874`, `dich-vu/may-dang-nhap/src/main.py:145`.
- **Sửa theo nguyên tắc:** lỗi khóa/quyền dịch vụ là lỗi cấu hình/kết nối dịch vụ, không được đánh dấu hồ sơ người dùng đăng xuất. Kết luận mất phiên chỉ từ mã trạng thái **ngữ nghĩa của endpoint/provider**, có nguồn rõ ràng. Đối chiếu endpoint thực tế: thất bại đăng nhập trong `refresh-jwt` hiện thường trả JSON HTTP 200 với `ok=False, error=...`, không phải hợp đồng “401 = phiên chết” mà helper giả định. Điểm đổi: `modules/chatgpt-web/lam_moi_jwt.py:356`, `modules/chatgpt-web/lam_moi_jwt.py:384`, `modules/may-dang-nhap/module.py:1047`, `dich-vu/may-dang-nhap/src/main.py:2194`, `dich-vu/may-dang-nhap/src/main.py:2263`.
- **Test cần thêm:** dịch vụ giả trả 401 khóa dịch vụ, 403 thiếu quyền/tính năng tắt, 200 thất bại phiên, 5xx, timeout; mã và gate phải phân biệt. Khóa dịch vụ được chủ kho sửa thì không kẹt ở cờ “hồ sơ đăng xuất vĩnh viễn”; không tự xóa cờ cần người do CAPTCHA thật. Giữ test không khóa → 401, khóa vai thấp → 403 và IDOR hồ sơ không thuộc quyền → 403/404 khi sửa hợp đồng endpoint.
- **Rủi ro/thứ tự:** hiện có thể khiến hồ sơ tốt bị chặn tự làm mới. Ưu tiên cùng G7, trước khi chạy lại lịch JWT; không “sửa” bằng bỏ xác thực hoặc coi mọi 401 là tạm rồi lặp vô hạn.

### G9 — A: ngân sách thời gian client không khớp tác vụ đăng nhập bên dịch vụ

- **Lớp lỗi:** hợp đồng đồng bộ giữa timeout gọi và thời gian tác vụ không nhất quán. M11 có **3 dòng**: client mặc định 30 giây, endpoint đợi đăng nhập tối đa 300 giây, và vòng nền dịch vụ cũng có 300 giây (vòng nền này không đi qua HTTP client nên không tự nó là lỗi timeout của caller). Nguồn: `modules/may-dang-nhap/module.py:42`, `modules/may-dang-nhap/module.py:832`, `dich-vu/may-dang-nhap/src/main.py:2234`, `dich-vu/may-dang-nhap/src/main.py:2403`.
- **Sửa theo nguyên tắc:** cấp deadline hữu hạn theo loại tác vụ, truyền/kiểm cùng ngân sách giữa caller và dịch vụ; theo dõi tác vụ còn chạy trước khi thử lại. Không chỉ tăng toàn bộ timeout hoặc thêm retry. Tác vụ refresh có thể bao gồm login phải được G3 cấp ngân sách, ghi rõ bắt đầu/kết thúc/hủy; dùng cơ chế phiên sẵn có khi cần chờ kết quả. Điểm đổi: `modules/may-dang-nhap/module.py:810`, `modules/may-dang-nhap/module.py:1047`, `dich-vu/may-dang-nhap/src/main.py:2148`.
- **Test cần thêm:** dịch vụ giả hoàn thành sau ngưỡng 30 nhưng trong deadline cho phép, tác vụ quá deadline, ngắt client và kết quả đến muộn. Đồng hồ/chờ giả để test không ngủ vài phút; bảo đảm không submit thêm khi lượt cũ chưa kết thúc, không nhận thành công trước khi xác minh token.
- **Rủi ro/thứ tự:** caller có thể báo lỗi trong khi phía dịch vụ vẫn đăng nhập, dẫn tới lượt trùng hoặc trạng thái muộn đè trạng thái mới. **Chưa thấy bằng chứng timeout này trong log cung cấp.** Làm sau G3/G8, cùng kiểm đường JWT.

### G10 — B có điều kiện: cấu hình, liên kết hồ sơ và thao tác người vẫn bắt buộc

- **Lớp điều kiện:** tự động hóa không tạo ra chứng chỉ/hồ sơ hợp lệ từ chỗ không có. M12 có **2 helper** thoát trước HTTP khi URL chưa cấu hình; Muse còn thoát trước client nếu không gắn hồ sơ, ChatGPT JWT cần `tk.ho_so` có thật trong danh sách dịch vụ. Nguồn: `modules/muse2api/lam_moi_cookie.py:249`, `modules/muse2api/lam_moi_cookie.py:275`, `modules/chatgpt-web/lam_moi_jwt.py:237`, `modules/chatgpt-web/lam_moi_jwt.py:315`.
- **Thao tác theo nguyên tắc:** chủ kho xác nhận từng cờ cấu hình/khả năng/ánh xạ, cấp đúng quyền và liên kết hồ sơ qua luồng sở hữu hợp lệ. Nếu CAPTCHA/2FA/xác minh thiết bị hoặc hồ sơ SSO thật đã mất phiên thì người đăng nhập tay tại đúng noVNC, xác minh phiên rồi chủ động mở chốt. Muse (b) không thể biến thành đăng nhập mật khẩu; Antigravity cần phiên CLI tương tác; API key tĩnh không được cứu bằng đăng nhập web. Điểm kiểm/hiển thị cần rõ: `modules/muse2api/module.py:402`, `modules/antigravity/module.py:207`, `app/tuyen.py:5790`.
- **Test cần thêm:** cấu hình vắng/sai khóa/mất kết nối/hồ sơ không tồn tại/hồ sơ đang mở đều có mã đúng và không vô tình dùng hồ sơ người khác; xác minh bắt buộc phải dừng. Sau thao tác tay, kiểm lại phiên có hiệu lực rồi mở chốt; không chỉ đặt cờ khỏe bằng nút bấm.
- **Rủi ro/thứ tự:** không yêu cầu nhập lại toàn bộ mật khẩu hoặc xóa hồ sơ; không nới quyền/mở cổng dịch vụ để dò. Thực hiện sau các sửa A liên quan, trên điều kiện thiếu đã được xác nhận. **Hiện trạng B của hai tài khoản thật chưa được chứng minh** vì không đọc kho/cấu hình sống.

### G11 — C: chưa xác định được tác nhân làm hỏng bộ tài khoản thật

- **Lớp vấn đề:** dữ liệu quan sát không đủ và tiền đề bị gán sai provider. Phép đo đầu tài liệu xác nhận **87 dòng ChatGPT, 0 dòng Gemini, ba lỗi model của mỗi module**, nhưng không có HTTP nguồn, timestamp, dấu phiên bản mã, token hết hạn lúc nào, trạng thái gate hoặc cấu hình dịch vụ. Nhánh model Gemini còn có thể trả rỗng mà không ghi lý do. Nguồn: `modules/gemini-web/module.py:1513`, `modules/gemini-web/module.py:1528`, `modules/chatgpt-web/module.py:1623`.
- **Chưa thể chốt:** cookie thực sự hết hạn; token Bearer nhập sai loại; trang thay cấu trúc; chặn vùng/truy cập chung; lỗi mạng/cầu; container đang chạy mã khác; thiếu cấu hình hay ánh xạ. Không dùng các khả năng này như nguyên nhân đã xác nhận. Đặc biệt, số 29 là **chỉ số trong vòng duyệt**, chưa có nối bằng chứng đến mã mờ `tk-f9b1d49a71f9`; chỉ một mã recovery hiện trong log không giải thích được mọi tài khoản còn lại.
- **Cần đo sau bởi chủ kho, không thực hiện trong lượt này:** (1) phiên bản module/lõi đã triển khai và timestamp UTC của từng lượt; (2) mã nguồn lỗi/HTTP, lớp nội dung, cờ token đầu trang, số model parser tìm được, loại tuyến trực tiếp/cầu bằng mã; (3) cờ có credential/đọc được hạn JWT nhưng không giá trị token, có email/ánh xạ hồ sơ/controller hay không; (4) `can_nguoi`, chốt hai lỗi, thời điểm nghỉ và kết quả từng tầng; (5) kết quả xác thực dịch vụ/hồ sơ chỉ bằng trạng thái/mã lỗi. Khi nhiều tài khoản cùng lỗi, so tín hiệu chung với một phiên đã được người xác nhận để phân biệt lỗi nguồn và lỗi cá thể, không tự chạy lại cả 29 tài khoản.
- **Nguyên tắc/test/rủi ro:** sau khi có số liệu, dựng fixture cấu trúc giả tái hiện đúng lỗi, thêm test hồi quy ở module/adapter liên quan, không lưu bản sao HTML/token thật. G2 là điều kiện trước khi đo; G3 bảo đảm phép đo không thành chuỗi thử mật khẩu. Không có test giả nào tự chứng minh sự cố upstream thực tế nếu thiếu số liệu đó.

### Thứ tự thực hiện đề xuất và mức kiểm chứng

1. **G2**: giữ lý do và bản ghi từng tầng để mọi hành động sau đo được; sửa nhầm quy kết Gemini ngay trong nhận định vận hành.
2. **G3 + G7/G8**: bảo toàn dừng cần người/ngân sách hai lỗi và phân biệt đúng nguồn lỗi trước khi nối thêm đăng nhập tự động.
3. **G1 + G4**: nối metadata/controller đúng sở hữu, lấy đúng loại token. Đây là điều kiện để “có trình duyệt” thực sự thành đường đăng nhập dùng được.
4. **G5 + G9**, rồi **G6**: kiểm phiên phải thật, deadline phải nhất quán rồi mới nâng thất bại định kỳ lên khôi phục; tránh tạo vòng đăng nhập cho lỗi mạng chung.
5. **G10** theo điều kiện đã xác nhận; **G11** đo một lượt có cấu trúc sau sửa và tạo fixture hồi quy cho nguyên nhân thực tế. Bước xác minh cần người luôn do người thực hiện.

Mẫu tham chiếu cho sửa sau này là các test máy chủ/client giả đang có, nhưng lượt chẩn đoán này **không chạy test hay mã dịch vụ**. Test hook/đếm lượt hiện có không thay cho test xuyên từ trigger đến adapter/browser/provider giả; việc có hàm khôi phục hoặc test đơn vị xanh không chứng minh bản chạy thật đã nối đủ. Nguồn: `test/test_web2api_nv91_noi_duong_chay.py:43`, `test/test_web2api_nv91_tu_lam_moi.py:233`.

Tài liệu đã hoàn thiện Q1–Q5 bằng đọc tĩnh và đếm bằng chứng. Không có kết luận “đã sửa đăng nhập” hoặc “đã xác minh cookie thật hết hạn”; chỉ thay đổi tệp chẩn đoán này.

### Kiểm đầu ra

Ba phép kiểm trong brief đã chạy: `test -s` trả `CO_TEP`; phép đếm dòng chứa dẫn chứng Python trả **88** (đạt yêu cầu ít nhất 40); phép đếm mục Q1–Q5 trả **5**. Kiểm thêm bảng có đủ **8 module** và không còn câu giữ chỗ chưa bổ sung. Không chạy pytest, web2api, Docker hay kết nối mạng trong lượt chẩn đoán.
