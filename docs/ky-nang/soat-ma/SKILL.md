---
name: soat-ma
description: Dùng khi soát mã lần cuối trước khi giao: sai logic, mất dữ liệu, phần làm thừa. Không dùng cho bài viết hay câu hỏi.
nguon: phỏng theo code-review-and-quality, doubt-driven-development
---
# Soát lần cuối

Giữ nguyên dạng trả lời mà yêu cầu của vị trí này quy định.

- Xem bản viết như của người lạ. Lời tự khen, câu «đã kiểm» trong bài không phải bằng chứng.
- Hỏi trước: có đường nào làm **mất hoặc ghi đè dữ liệu**, chạy hai lần thì hỏng, hỏng giữa chừng thì để lại dở dang không?
- Tìm phần thừa: tính năng không ai yêu cầu, lớp trừu tượng dùng một lần, mã chết, xử lý cho ca không thể xảy ra.
- Tìm lời khẳng định không có căn cứ: tên hàm, tham số, số liệu, đường dẫn có thể là bịa.
- Thử một cách bác bỏ chính lỗi mình định báo. Bác được thì bỏ.

**Chưa đạt** chỉ khi có lỗi làm sai kết quả, mất dữ liệu, hở bảo mật hoặc thiếu yêu cầu. Bài tốt hơn mức cần nhưng chưa hoàn hảo thì cho đạt. Mỗi lỗi kèm cách sửa cụ thể.
