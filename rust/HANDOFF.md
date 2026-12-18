# Bàn giao nhánh module AI — AI-1 (29/11/2026)

Đã gate12/12 và diff1.321/1.321 (5 ca lỗi). Crate `module-ai-rs` có3 export:
`dong_sse`, `ma_hoa_sse`, `chunk_sse`; JSON/framing/chunk dùng chung ChatGPT,
Gemini, Claude, Grok và Muse. Không phải parser SSE/NDJSON/protobuf provider.
Kế hoạch12 module: `../docs/RUST-MODULE-AI.md`, ADR-007 trong DECISIONS.

Chỉ thêm2 tệp app mới tối thiểu: baseline `module_ai_thuan.py` và adapter
`rust_module_ai.py`; không sửa tệp app lõi hiện hữu, dễ gộp với nhánh đợt3–7.
Manifest/bộ nạp Git/SHA blob/NguonGit/SoModule/tu_xa không đổi.5 module thử import
cầu nối; lõi cũ thiếu cầu nối vẫn chạy Python. Cờ `WEB2API_RUST_MODULE_AI_SSE`
mặc định off, chỉ shadow/new; native lỗi/thiếu thì lùi Python, log mã cố định.

`source rust/env.sh`, Rust1.91.1 (có rustfmt/Clippy), cargo build/test -j4, không
build song song. Gate dùng nhúng Python; `bash rust/build-module-ai.sh` dựng
extension cuối không libpython cụ thể; diff-extension1.321/1.321 và readelf đã kiểm.
Native giữ CPython/GIL; float/NaN, tuple/subclass/khóa khác string/surrogate và
quá64 tầng dùng Python oracle. Không refresh binding tùy chỉnh. CLI shadow sinh
lại phải giữ path theo __file__ và reporter cố định; chỉ dùng drop-in trong kiểm
cách ly. Adapter ứng dụng kiểm cả nhánh lỗi.

Kiểm16 tệp module/lõi:442 passed ở từng off/shadow/new, exit0; kiểm cuối57 passed
mỗi mode trên extension cuối, gồm toàn Unicode scalar, loader/panic/fallback,
module Git trên lõi cũ và spy cấm json.dumps xác nhận cả5 module đi Rust thật.
Corpus không có đường máy. Báo cáo chi tiết `bao-cao/module-ai/KET-QUA.md` và evidence.
Có overhead helper nhỏ; xem benchmark caller trước bật new. Không bật/restart dịch
vụ thật, không commit/push; runner chủ máy tự commit đúng nhánh sau lượt này.
AI-2..AI-7 chưa chuyển; bước tiếp openaicodex Responses/tools record riêng, không
nhận phần tuyen/chuyen_tiep của nhánh lõi. Không cutover sản xuất.

---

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

---

# Bàn giao đợt 4 — chọn model/combo và kiểm khả năng (05/12/2026)

Đã tách `app/chon_model.py` (3 export thuần nhận snapshot `SoModule` + danh sách phương thức),
adapter `app/rust_chon_model.py` (cờ `WEB2API_RUST_CHON_MODEL` mặc định `off`, chống `.so` cũ),
gắn vào `app/tuyen.py` và viết crate `rust/chon-model-rs/` (PyO3 0.30, `abi3-py39`, `auto-initialize`
chỉ trong `dev-dependencies`). Đã `rust-anything record` **752 ca** (317 ngoại lệ) từ Python thật
và chuẩn bị `rust/check_shadow_chon_model.py`, `rust/kiem_pytest_dot4.py`, `rust/build-extensions.sh`.
Do hộp cát KHÔNG có `cargo`/`rustc`, bước build `.so`, `cargo test`, `rust-anything diff/gate`
và `check_shadow_chon_model.py` cần chạy trên máy có toolchain Rust 1.91+ (xem `bao-cao/dot4/KET-QUA.md`).

## Bàn giao đợt 7 — Thiết bị

Phạm vi gồm bảy cặp phương thức và đường dẫn trong `bao-cao/dot7/HOP-DONG.md`.
Extension `thiet-bi-thuan-rs` chứa năm phép thuần, bật thử bằng cờ
`WEB2API_RUST_THIET_BI_THUAN` mặc định `off`. FastAPI sở hữu quyền, tra module,
lưu cấu hình, hàng chờ và vòng đời SSE. Các route quản trị còn lại, kho, xác
thực và bộ quản lý module chuyển sang đợt «Cuối».

Đã ghi 345 ca Python, phần Rust thuần khớp đủ 345 ca bằng `rustc`. Ảnh builder
cần dựng cầu PyO3 rồi chạy `diff`, `gate`, pytest theo các chế độ cờ và Bandit
theo `bao-cao/dot7/KET-QUA.md`. Giữ cờ mặc định tắt trong khi chờ các bước này.
