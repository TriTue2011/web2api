---
name: thiet-ke-api
description: Dùng khi đặt ra hoặc đổi đường API, khuôn dữ liệu, mã lỗi cho nơi khác gọi. Không dùng khi chỉ gọi API có sẵn.
---
# Thiết kế API

- Viết hợp đồng trước mã: nhận gì, trả gì, hỏng thì trả gì, cái gì không hỗ trợ.
- Đường dẫn là danh từ số nhiều, động từ nằm ở phương thức. Cùng một khái niệm chỉ có một tên.
- Lỗi có một dạng duy nhất: mã máy đọc được, câu người đọc được. 400 sai dữ liệu, 401 chưa đăng nhập, 403 không có quyền, 404 không có, 409 xung đột, 429 quá lượt.
- Danh sách luôn có phân trang và giới hạn cỡ.
- Gọi lại hai lần không làm hỏng: lệnh tạo hay trả tiền cần khoá chống lặp.
- Chỉ thêm trường mới, không đổi nghĩa trường cũ. Bỏ thì báo trước.
- Kiểm dữ liệu ở biên, bên trong tin nhau. Không lộ chi tiết nội bộ trong câu lỗi.
