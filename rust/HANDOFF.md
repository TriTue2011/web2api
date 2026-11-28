# Bàn giao giai đoạn 1

Đọc `MAP.md`, `DECISIONS.md`, `../docs/RUST-LO-TRINH.md` và skill
`/root/.claude/skills/rust-anything/SKILL.md` trước đơn vị tiếp theo.

Đã gate đơn vị `kieu_chat.so_nguyen_chat`, chưa chuyển route HTTP hay module.
Python là máy chủ chính; cờ `WEB2API_RUST_KIEU_CHAT` mặc định off, không đổi môi trường
của dịch vụ đang chạy. Không có front-door, IPC hoặc replay HTTP toàn ứng dụng.

Nguồn Python trong `app/kieu_chat.py`, logic Rust trong `kieu-chat-rs/src/port.rs`.
Binding giữ PyInt/CPython để không mất bigint hoặc thuộc tính LoiOpenAI; không chạy
refresh ghi đè. Dùng `source rust/env.sh`, `cargo build -j 4`/`cargo test -j 4` với
manifest crate. Trên máy này có Rust/rustfmt/Clippy 1.91.1 cục bộ trong `.tools/`,
đã đối chiếu checksum chính thức; không sửa hệ thống hoặc dịch vụ. Binary/cache
bỏ qua git; cần `rust-anything build rust/kieu-chat-rs` sau khi clone.

Chứng cứ `evidence/`: gate, diff, bench, shadow, record và log test; số cuối ở
`../KET-QUA.md`. Bench không cho thấy lợi ích tốc độ (speedup khoảng 0,986x trên bộ
ca, gồm chi phí cầu nối); không bật new trên sản xuất vì lý do hiệu năng.

Giới hạn gate: check tĩnh `error cases` không thấy raise nằm trong helper Python
private sau khi thêm dispatcher. Không dựa vào check đó: recording có 301 lỗi,
shadow adapter so cả thuộc tính lỗi, test Rust/Python đi qua cả ba nhánh từ chối.

Gợi ý đơn vị kế: tách phần thuần `loi_openai` khỏi FastAPI, trước hết khảo sát bẫy
Unicode/ANSI bằng test phan_chieu. Chờ agy kiểm lại và Claude soát, không tự nhận đơn
vị tiếp theo. Các module Python và đường git không thay đổi. Fallback toàn ứng dụng
vẫn Python; chưa có số đo fallback rate HTTP vì chưa xây front-door.
