# Từ vựng

| Từ gốc | Nghĩa | Rust / cầu nối |
|---|---|---|
| Phiên dịch viên | Lõi trung lập nói chuẩn OpenAI và chuẩn module | Kế hoạch lõi Rust chuyển từng đơn vị |
| so_nguyen_chat | Kiểm đúng int, loại bool, cận dưới/trên | `port::so_nguyen_chat` |
| LoiOpenAI | Ngoại lệ có HTTP status và thân error | PyErr chứa đúng instance Python |
| Module | Đối tượng Python do SoModule quản lý | Vẫn Python, chưa chuyển |
| nạp nóng | Git cập nhật, kiểm rồi thay đối tượng lúc chạy | Worker Python dự kiến, chưa triển khai IPC |
| shadow | Chạy đôi và trả kết quả cũ | `app.rust_kieu_chat.goi` |
