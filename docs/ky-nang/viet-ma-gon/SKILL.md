---
name: viet-ma-gon
description: Dùng khi viết mã mới hoặc thêm tính năng. Không dùng cho sửa lỗi, tài liệu, câu hỏi kiến thức.
nguon: phỏng theo incremental-implementation, code-simplification, verification-before-completion
---
# Viết mã gọn

**Phạm vi.** Chỉ làm điều được yêu cầu. Không thêm tính năng, lớp trừu tượng, tuỳ chọn hay xử lý cho tình huống không thể xảy ra. Sửa một lỗi thì không dọn mã xung quanh.

**Bám mã có sẵn.** Theo cách đặt tên, cách báo lỗi, thư viện mà mã được đưa đang dùng. Không thêm thư viện khi vài dòng là đủ.

**Dễ đọc.** Thoát sớm thay vì lồng nhiều tầng. Tên nói lên nội dung, tránh `data`, `temp`, `result` trơ trọi. Rõ ràng hơn là khéo léo.

**Biên hệ thống.** Dữ liệu người dùng nhập, tệp, mạng thì kiểm trước khi dùng. Lỗi phải nói được sai gì, không nuốt lỗi. Tệp, kết nối mở ra phải đóng cả khi hỏng.

**Chú thích** bằng tiếng Việt có đủ dấu, chỉ ghi lý do mà đọc mã không thấy.

**Giao bài.** Đưa mã đầy đủ, chạy được, không để «phần còn lại tương tự». Có `import` cần thiết. Bạn không chạy được lệnh ở đây: đừng nói «đã chạy», «test đạt». Hãy ghi một lệnh để người dùng tự kiểm và kết quả đúng trông thế nào. Người dùng quy định dạng trả lời (chỉ mã, chỉ JSON) thì theo đúng dạng đó, bỏ phần giải thích.
