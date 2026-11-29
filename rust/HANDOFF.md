# Bàn giao đợt 3 — chuẩn hoá chat/SSE

Đọc `MAP.md`, `DECISIONS.md` (ADR-006), `../docs/RUST-LO-TRINH.md`,
skill rust-anything (`SKILL.md` + `whole-app.md`) và báo cáo agy trước đợt tiếp.
Python vẫn là máy chủ; không front-door, IPC hay thay hợp đồng module/nạp nóng.

Ba đơn vị đã gate 12/12: kieu_chat 346/346; loi_openai_thuan 4.411/4.411;
chuan_hoa_chat 3.148/3.148 (62 ngoại lệ). `PORT_MAP.md` đo 3/75, không stale.
Bằng chứng và số pytest/broad/OCR: `bao-cao/dot3/KET-QUA.md`.

`app/chuan_hoa_chat.py` giữ thuật toán Python nguyên bản từ tuyen. Crate
`chuan-hoa-chat-rs/src/port.rs` quyết định finish_reason bằng Rust, dùng primitive
JSON CPython giữ bytes/key order/bigint/float/UTF-16/32/lỗi. Không độc lập CPython.
`chuan_hoa_sse` là snapshot record bytes + state; runtime native cập nhật set sống.
Adapter shadow dùng set sao, so cả trạng thái; Python quyết định kết quả/lỗi.
Tuyen giữ nguyên buffer, ranh giới SSE, trần, keep-alive, cancel và aclose.

Ba cờ WEB2API_RUST_KIEU_CHAT / WEB2API_RUST_LOI_OPENAI /
WEB2API_RUST_CHUAN_HOA_CHAT mặc định off; chỉ new/shadow bật thử. Thiếu/lỗi nạp
extension → Python; lỗi native sau nạp ở new không retry. Loader cache mỗi tiến
trình; extension dựng lại cần tiến trình kiểm mới. Không bật trên dịch vụ thật.
Bench qua dispatcher có đường chậm hơn Python, chưa đo tải HTTP; giữ off.

`source rust/env.sh`; cargo build/test **-j 4**, không build đồng thời. Gate dùng
dev-dependency auto-initialize; sau mọi gate chạy `rust/build-extensions.sh`
rồi diff/shadow/pytest và `python rust/kiem_chuan_hoa_chat.py`. Script build hậu
kiểm không NEEDED libpython; script kiểm thêm không symbol Py_InitializeEx.
Không refresh binding CPython tuỳ chỉnh ở cả ba crate. Loi-openai vẫn dùng bảng
loại lỗi Python công khai; sanitizer pin UCD 15.1 và lùi Python nếu runtime khác.

M1–M7 agy đợt 2: input chứa đường máy đã thay thành input giả portable rồi record
lại Python thật; sanitizer chỉ nhận output mới chỉ định, không quét/sửa lịch sử;
str.encode gọi unbound, shadow bảo vệ bool/equality và so kiểu/order lồng nhau;
loader bắt lỗi stat/PanicException, giữ process control; auto-initialize chỉ dev.
Báo cáo agy đợt 1 từng bị sanitizer cũ biến dạng: không dùng bản đó làm chứng cứ
nguyên vẹn cho đường dẫn cũ; đợt 3 không sửa hồi tố thêm. Chi tiết trong báo cáo.

Raw cục bộ ignored `.raw/` và `.local-evidence/`; publisher nhận danh sách output
mới .json/.log, từ chối corpus/metadata/báo cáo lịch sử. Không sửa expected để
che mismatch. Đợt 4 dự kiến chọn model/capability; chờ agy kiểm và Claude soát.
Không git add/commit vì .git chỉ đọc; runner nhận phần commit trên nhánh hiện tại.
