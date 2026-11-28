# Quyết định chuyển dần

## ADR-001: Python là máy chủ chính giai đoạn 1
Status: accepted (2026-11-28, theo giao việc)
Chỉ chuyển một đơn vị của lõi, cờ mặc định tắt. Front-door Rust là kế hoạch ở
`../docs/RUST-LO-TRINH.md`, chưa dựng/chạy hoặc thay cổng sản xuất.

## ADR-002: Module tiếp tục Python và nạp nóng từ git
Status: accepted (2026-11-28, theo giao việc)
Giữ `NguonGit`, `SoModule`, manifest và mọi chữ ký trong CHUAN-MODULE. Cầu nối tương lai
đi qua worker Python sở hữu các đối tượng sống, không đóng băng danh sách nhà cung cấp.

## ADR-003: Tương đương chính xác và giữ primitive CPython
Status: accepted (2026-11-28)
Đơn vị đầu giữ số nguyên tuỳ ý, bool khác int, identity kết quả, loại và thuộc tính
LoiOpenAI. PyO3 binding scaffold i64/ngoại lệ một tham số không đủ; thay bằng binding
mỏng và dùng PyInt/so sánh/định dạng CPython. Không dùng known-diffs hoặc tolerance.
Chưa độc lập CPython; không chạy refresh đè binding tuỳ chỉnh.

## ADR-004: Checkpoint sau một đơn vị, không cutover sản xuất
Status: accepted (2026-11-28, theo giao việc)
Record Python thật, test cũ + Rust + cờ/shadow, diff tuyệt đối, gate đạt rồi bàn giao
cho agy/Claude. Không push, không commit, không sửa triển khai, không restart dịch vụ.
