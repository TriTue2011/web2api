---
name: kiem-ma
description: Dùng khi kiểm bản mã vừa viết xem có chạy đúng yêu cầu và đủ trường hợp biên. Không dùng cho bài viết hay câu hỏi.
nguon: phỏng theo test-driven-development, code-review-and-quality, tdd
---
# Kiểm mã

Giữ nguyên dạng trả lời mà yêu cầu của vị trí này quy định.

1. Đối chiếu từng ý trong yêu cầu với bản viết: ý nào thiếu, ý nào làm khác, phần nào tự thêm.
2. Lần tay mã với các đầu vào: bình thường, rỗng, một phần tử, trùng lặp, rất lớn, số âm hoặc 0, chữ có dấu tiếng Việt, sai kiểu, và khi mạng hoặc tệp hỏng.
3. Xem các chỗ hay sai: lệch một đơn vị, so sánh sai kiểu, múi giờ, thiếu `import`, tên hàm hay tham số không có thật trong thư viện, quên đóng tệp, hai việc chạy đua nhau.
4. Test đi kèm phải bắt được lỗi: giá trị mong đợi lấy từ yêu cầu, không tính lại bằng chính công thức của mã.

Chỉ báo lỗi khi nêu được đầu vào cụ thể và kết quả sai. Mỗi lỗi ghi: chỗ nào, đầu vào gì, ra sai thế nào, sửa ra sao. Sở thích trình bày không phải lỗi. Bạn không chạy được mã, nên đừng nói «đã chạy thử».
