# Bàn giao đợt 2 — phần thuần loi_openai

Đọc `MAP.md`, `DECISIONS.md`, `../docs/RUST-LO-TRINH.md` và skill rust-anything
(SKILL.md + whole-app.md) trước đơn vị tiếp theo. Python vẫn là máy chủ chính;
không có front-door/IPC hoặc thay đổi module git/nạp nóng/triển khai.

Hai đơn vị đã gate: `kieu_chat.so_nguyen_chat` (346/346) và bốn hàm trong
`loi_openai_thuan` (4.411/4.411, 108 ca lỗi). FastAPI/LoiOpenAI vẫn ở
`app/loi_openai.py`, re-export các hàm thuần giữ import cũ. Cờ
`WEB2API_RUST_KIEU_CHAT` và `WEB2API_RUST_LOI_OPENAI` mặc định off.
Missing/load failure → Python; shadow trả kết quả/ngoại lệ Python, log mã cố định.
Native đã nạp trong new ném lỗi → giữ lỗi native; không retry Python che sai khác.

Nguồn Rust ở hai crate `src/port.rs`; binding CPython tùy chỉnh, **không refresh**.
Loại lỗi dùng bảng Python công khai, code/type identity được giữ. Sanitizer Rust
cắt code point, loại lone surrogate; pin unicode-general-category0.6.0 + ba dải15.1.
Runtime UCD khác15.1 thì lùi Python. Chưa phải thư viện độc lập CPython.

`source rust/env.sh`, cargo build/test **-j 4**, không build song song. Gate test
nhúng Python, rồi `rust/build-extensions.sh` dựng cdylib phân phối theo PyO3 0.30
(`PYO3_BUILD_EXTENSION_MODULE=1` chỉ cho build). Sau gate luôn dựng extension lại,
diff/shadow/pytest, readelf kiểm không NEEDED libpython. Binary không commit.
Root metadata `../../app` portable; không cần bridge lại khi di chuyển kho.
Reporter/path của shadow CLI được vá, lệnh shadow sinh lại có thể ghi đè bản vá.

Bằng chứng và số cuối trong `bao-cao/dot2/KET-QUA.md`; raw cục bộ giữ ignored
`.local-evidence/`, output công khai chỉ chuẩn hoá tiền tố đường dẫn bằng
`chuan_hoa_bang_chung.py` (không sửa số/recording). Lịch sử đợt1 vẫn có đường cũ,
không viết lại lịch sử. OCR checklist đợt1 ở `bao-cao/dot1/OCR-REVIEW.json`.

Đã xử lý M1..M5 agy: loader tiếp hậu tố/bắt lỗi khởi tạo, shadow chịu lỗi equality/
panic native, extension không phụ thuộc libpython cụ thể, metadata portable/output
chuẩn hoá, thiết kế một worker điều phối NguonGit và rollback proxy ngoài.
Các điều kiện worker/rollback chỉ là thiết kế cho đợt5, chưa diễn tập triển khai.

Bước git add/commit đợt2 đang bị sandbox chặn: metadata worktree chỉ đọc, chưa commit.
Không xem đợt2 đã bàn giao đầy đủ cho tới khi commit trên nhánh hiện tại được tạo.

Đơn vị tiếp dự kiến đợt3: chuẩn hoá chat/SSE; chờ agy kiểm và Claude soát.
Không tự nhận thêm đơn vị. Không bật cờ cho dịch vụ thật.
