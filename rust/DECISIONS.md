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


## ADR-005: Đợt 2 và checkpoint kế tiếp
Status: accepted (2026-11-28, theo giao việc đợt 2)
Phần thuần `loi_openai` đi qua PyO3, giữ máy chủ FastAPI, lớp ngoại lệ và hợp đồng module.
Cờ `WEB2API_RUST_LOI_OPENAI` mặc định off, chỉ new/shadow bật thử; nạp lỗi lùi Python.
Bàn giao sau gate và tự soát OCR; được commit trên nhánh hiện tại, không push.
Điều này thay ràng buộc «không commit» ADR-004 cho riêng đợt 2. Đợt 5 giữ một worker
điều phối NguonGit/SoModule và đường rollback proxy ngoài như lộ trình đã bổ sung.

## ADR-006: Đợt 3 chuẩn hoá chat và SSE theo byte
Status: accepted (2026-11-29, theo giao việc đợt 3)
Tách phần thuần khỏi tuyen, giữ re-export helper cũ và chữ ký route/module.
Rust/PyO3 quyết định finish_reason; JSON CPython là primitive để giữ tuyệt đối
byte, key order, bigint, float và Unicode/lỗi. Không đổi codec sang serde_json.
Gate ghi cả bytes và trạng thái set qua snapshot list; adapter native cập nhật
set gốc, shadow cập nhật bản sao. Cờ WEB2API_RUST_CHUAN_HOA_CHAT mặc định off.
Gate/build/kiểm thử đều hạn 4 job; dev-dependency auto-initialize chỉ cho test,
không bật trên extension phân phối. Phiên này không ghi .git; runner commit sau
bàn giao theo chỉ thị hộp cát. Không front-door, không chuyển đơn vị đợt 4.
## ADR-007: AI-1 là thư viện SSE dùng chung theo cờ, không đổi bộ nạp Git
Status: accepted (2026-11-29, theo phạm vi giao module AI)
Đếm được5 module có JSON SSE cùng khuôn; chọn một crate PyO3 abi3-py39 thay vì5
binary đi kèm module. Tệp app mới chỉ baseline thuần và adapter, không sửa lõi hiện
hữu để tránh xung đột nhánh đợt3–7. Giữ manifest/cung_cap/phương thức/mã lỗi,
worker Python sở hữu NguonGit/SoModule/catalog/tu_xa. Module thiếu bridge import
thì giữ biểu thức Python cũ; thiếu/lỗi extension thì lùi Python. Cờ
WEB2API_RUST_MODULE_AI_SSE mặc định off; new có fallback khi native lỗi (khác ADR003
của helper lõi). Chỉ exact JSON tree không-float được mã hóa Rust; dạng CPython đặc
biệt dùng oracle, giữ bytes/errors. Phải công bố overhead, không tự bật sản xuất.
Lệnh build/test dùng1.91 và4 jobs; không commit/push vì runner tự commit nhánh này.
Bảng kế hoạch/kiến trúc ở docs/RUST-MODULE-AI.md; bằng chứng AI-1 trong báo cáo riêng.

## ADR-008: Đợt 4 tách snapshot chọn model/combo và khả năng
Status: proposed-sandbox (2026-12-05, chờ build/gate trên máy có cargo)
Tách phần thuần khỏi `tuyen._module_cho_model`, `_module_theo_model`, `_can_phuong_thuc` sang `app/chon_model.py` (`chon_module_cho_model`, `chon_theo_model`, `kiem_kha_nang`). `tuyen` chụp snapshot thuần `SoModule` (`catalog`, `tu_xa`, `dang_chay`), giữ nguyên I/O đọc `kho`/`combo.lay`, ghi `request.state`, dựng `BoDieuPhoiCombo` và hợp đồng `LoiOpenAI`/mã lỗi mở. Adapter `app/rust_chon_model.py` dùng cờ `WEB2API_RUST_CHON_MODEL` mặc định `off`, chống `.so` cũ theo `_so_cu`; trong hộp cát không có `cargo` nên chưa dựng `.so` hoặc chạy `diff`/`gate`.
