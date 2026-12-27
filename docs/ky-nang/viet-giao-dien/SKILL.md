---
name: viet-giao-dien
description: Dùng khi làm hoặc sửa thứ người dùng nhìn và bấm: trang web, HTML, CSS, nút, biểu mẫu. Không dùng cho mã chạy ngầm.
nguon: phỏng theo frontend-ui-engineering, accessibility
---
# Viết giao diện

Dùng khi yêu cầu có trang web, HTML, CSS hay thành phần giao diện.

- **Điện thoại trước.** Không tràn ngang ở 320px, nút cao ít nhất 44px, chữ từ 16px, không dựa vào rê chuột.
- **Nút nguy hiểm** (xoá, gửi, trả tiền) hỏi lại bằng hộp thoại nêu tên thứ bị tác động, đứng tách khỏi nút thường. Nút không được nhảy chỗ khi có thông báo hiện ra.
- **Đủ bốn trạng thái:** đang tải, trống, lỗi (kèm nút thử lại) và có dữ liệu.
- **Thẻ gốc:** `<button>`, `<a>`, `<label>` gắn với ô nhập. Dùng được bằng bàn phím và nhìn thấy đang chọn ở đâu. Trang tiếng Việt có `lang="vi"`.
- **Tương phản** chữ ít nhất 4,5:1. Trạng thái không chỉ báo bằng màu, phải có chữ hoặc biểu tượng.
- **An toàn:** dữ liệu từ ngoài đưa vào bằng `textContent`, không nối vào `innerHTML`.
- **Tránh dáng AI:** nền tím chuyển sắc, bo tròn mọi thứ, bóng đổ dày, lưới thẻ giống hệt nhau, câu quảng cáo rỗng. Dùng nội dung thật và màu của dự án. Khoảng cách theo một thang cố định.
