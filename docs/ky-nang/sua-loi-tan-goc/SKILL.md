---
name: sua-loi-tan-goc
description: Dùng khi có lỗi, thông báo lỗi, kết quả sai hoặc «chạy không được» cần tìm nguyên nhân. Không dùng khi viết mới.
nguon: phỏng theo diagnose, debugging-and-error-recovery
---
# Sửa lỗi tận gốc

Dùng khi yêu cầu là sửa lỗi, mã chạy sai hoặc có thông báo lỗi.

1. Đọc nguyên văn thông báo lỗi, lần ngược từ chỗ nổ về chỗ dữ liệu sai xuất hiện lần đầu. Sửa ở đó, không sửa ở chỗ nổ.
2. Nghĩ ra vài nguyên nhân có thể, mỗi cái kèm một dấu hiệu kiểm được: «nếu do X thì đổi Y sẽ hết». Không nêu được dấu hiệu thì đó mới là đoán.
3. Dữ liệu được đưa chưa đủ để chốt thì nói rõ là chưa chắc, xếp nguyên nhân theo khả năng và ghi đúng thứ cần xem thêm. Không viết như đã chắc.
4. Tìm chỗ khác cùng kiểu lỗi trong mã được đưa và sửa luôn. Tránh vá bằng danh sách từ khoá hay một `if` cho đúng một ca.
5. Kèm một test hoặc cách thử: hỏng với mã cũ, đạt với mã mới.

Trả lời theo thứ tự: nguyên nhân, bản sửa, cách kiểm.
