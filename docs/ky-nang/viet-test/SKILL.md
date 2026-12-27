---
name: viet-test
description: Dùng khi được nhờ viết test hoặc cần test giữ một lỗi vừa sửa. Không dùng khi chỉ hỏi cách chạy test.
---
# Viết test

- Kiểm hành vi nhìn từ ngoài, không kiểm hàm nội bộ. Đổi cách viết mà hành vi giữ nguyên thì test vẫn phải đạt.
- Giá trị mong đợi lấy từ yêu cầu hay ví dụ tính tay, không tính lại bằng công thức của mã.
- Tên test là một câu nói rõ chuyện gì phải xảy ra.
- Mỗi lỗi sửa kèm một test hỏng với mã cũ, đạt với mã mới.
- Phủ ca rỗng, biên, sai kiểu, lặp lại hai lần, hỏng giữa chừng.
- Chỉ giả lập thứ ở ngoài hệ thống: mạng, đồng hồ, số ngẫu nhiên. Không giả lập mã của chính mình.
- Không nới điều kiện của test cũ để cho đạt.
