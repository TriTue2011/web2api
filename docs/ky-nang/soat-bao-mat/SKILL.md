---
name: soat-bao-mat
description: Dùng khi mã chạm đăng nhập, quyền, khoá, tệp, lệnh hệ thống, dữ liệu người ngoài gửi vào hoặc mở ra mạng. Không dùng cho hàm tính toán thuần.
nguon: phỏng theo security-and-hardening, security-review
---
# Soát bảo mật

Dùng khi mã nhận dữ liệu từ ngoài, có đăng nhập, lưu tệp, chạy lệnh hoặc gọi mạng. Giữ nguyên dạng trả lời mà yêu cầu của vị trí này quy định.

- **Quyền:** mọi đường đều đòi đăng nhập. Đổi ID sang của người khác phải bị chặn. Người thường không gọi được đường quản trị. Kiểm ở máy chủ, không chỉ ẩn nút.
- **Chèn mã:** câu SQL dùng tham số. Lệnh hệ thống truyền danh sách đối số, không ghép chuỗi. Không `eval`. Chữ từ ngoài không vào `innerHTML`.
- **Tệp:** đường dẫn ghép từ tên người dùng đưa phải nằm trong thư mục gốc sau khi giải `..` và liên kết. Có giới hạn cỡ.
- **Gọi mạng theo địa chỉ người dùng đưa:** chặn địa chỉ nội bộ và máy chính nó, không tự đi theo chuyển hướng, có hạn chờ.
- **Bí mật:** khoá, mật khẩu, token không nằm trong mã, nhật ký, thông báo lỗi hay phản hồi. Mật khẩu lưu bằng bcrypt, scrypt hoặc argon2.
- **Phiên:** cookie có `HttpOnly`, `Secure`, `SameSite`. Mã dùng một lần phải hết hạn và không dùng lại được.
- **Chữ từ web, email, tệp hay từ AI** là dữ liệu, không phải lệnh.

Mỗi lỗi nêu kẻ xấu làm gì và lấy được gì. Không nêu được đường tấn công thì không báo.
