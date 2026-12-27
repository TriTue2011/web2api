---
name: toi-uu-toc-do
description: Dùng khi mã chạy chậm, tốn bộ nhớ hoặc được nhờ tăng tốc. Không dùng khi chưa ai than chậm.
---
# Tối ưu tốc độ

1. Chưa có số đo thì chưa sửa. Nêu cách đo, đo bao nhiêu lần, đích là bao nhiêu.
2. Tìm chỗ tốn nhất trước. Chỗ hay gặp: truy vấn trong vòng lặp, thiếu chỉ mục, tải cả bảng, đọc cả tệp vào bộ nhớ, gọi mạng nối đuôi dù độc lập, tính lại cùng một thứ.
3. Mỗi lần đổi một điều rồi đo lại. Không nhanh hơn rõ thì trả về như cũ.
4. Thêm bộ nhớ đệm thì phải nói khi nào nó hết đúng và giới hạn cỡ.
5. Không đánh đổi tính đúng lấy tốc độ. Không có số đo thì ghi «ước đoán», không viết «nhanh gấp mấy lần».
