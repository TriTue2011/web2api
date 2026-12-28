# Tra cứu — công cụ đọc web, thời tiết, tin tức cho trợ lý (`tra-cuu`)

Sáu thiết bị loại `cong_cu`, chỉ đọc, chờ quản trị xác nhận mới dùng được. Chỉ chạy trên lõi Rust.

| Thiết bị | Hành động | Nguồn |
|---|---|---|
| `tracuu.tim_web` | `tim` (chỉ quản trị, vì tiêu hạn mức AI) | Nhà cung cấp AI tra được web đã đăng nhập ở máy chủ, cùng đường với `/v1/search` |
| `tracuu.doc_trang` | `doc`, đọc tiếp bằng `tu` | Trang công khai bất kỳ |
| `tracuu.thoi_tiet` | `xem`, `canh_bao` | Open-Meteo; trang của Trung tâm Dự báo khí tượng thuỷ văn quốc gia |
| `tracuu.tin_tuc` | `tin_moi`, `doc_tin` | RSS của VnExpress và Tuổi Trẻ |
| `tracuu.hoc_lieu` | `bach_khoa`, `doc_bai`, `nghien_cuu` | Wikipedia; arXiv |
| `tracuu.youtube` | `doc_youtube` | Trang xem và phụ đề YouTube, ưu tiên tiếng Việt thủ công rồi tự động |

## Giữ an toàn

- Kết quả luôn có `nguon_ngoai: true`: trợ lý đọc xong thì việc ghi nào nó nghĩ ra sau đó phải hỏi người dùng.
- Địa chỉ trang đi qua bộ chặn SSRF chung ở **mỗi** chặng chuyển hướng (phân giải lại, ghim IP). Không mở mạng trong nhà, không mở địa chỉ
  kèm mật khẩu, không chạy JavaScript, không gửi cookie.
- Chữ ẩn, chú thích, mã lệnh, thanh điều hướng và ký tự vô hình bị bỏ. Đây là làm sạch, không phải ranh giới an toàn.
- Câu hỏi, địa chỉ trang, tên nơi không vào nhật ký. Câu lỗi là câu cố định.
- Thời tiết: toạ độ người dùng gõ làm tròn một số lẻ trước khi gửi. Nơi mặc định không nêu tên trong kết quả.

## Khi không chắc thì nói không chắc

- «Hoàng Mai, Hà Nội» không có trong danh mục địa danh thì báo không thấy, không lấy Hoàng Mai ở Nghệ An.
- Không lấy được bản tin khí tượng thì báo lỗi, không nói là không có cảnh báo.
- Tìm web mà nguồn không dẫn địa chỉ nào thì ghi rõ là chưa kiểm chứng.

## Chưa có

Trang cần JavaScript, tệp PDF, đường đi của bão, tự báo trước cho nơi ở.
