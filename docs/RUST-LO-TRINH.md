# Chuyển dần lõi phiên dịch viên sang Rust — giai đoạn 1

Ngày đo: 28/11/2026. Phạm vi là `app/`; `modules/` tiếp tục Python và nạp nóng từ git.
Python vẫn là máy chủ chính trong giai đoạn này. Chưa đưa Rust đứng trước HTTP, chưa thay
xác thực, kho bí mật, hợp đồng module hoặc cấu hình triển khai.

## 1. Số đo thật và giới hạn công cụ

Đã chạy `rust-anything` 4.1.0:

```bash
source rust/env.sh
rust-anything analyze app --lang python --json -o rust/analyze-app.json
rust-anything analyze app --lang python --whole-app --json -o rust/analyze-whole-app.json
```

Hai tệp JSON là ảnh chụp TRƯỚC sửa mã, không phải số đo sau chuyển.

| Chỉ số `analyze` | Kết quả |
|---|---:|
| Package | 1 |
| Tệp nguồn Python / đơn vị | 70 / 70 |
| Dòng mã (`loc`, không phải dòng vật lý) | 35.891 |
| Ready / caution / blocked / keep | 29 / 19 / 22 / 0 |
| Lỗi phân tích cú pháp | 0 |
| Tệp test trong phạm vi quét `app/` | 0 |
| Dòng vật lý `app/**/*.py`, đo riêng bằng `splitlines()` | 43.666 |

`test/` nằm ngoài `app/`, nên số test 0 KHÔNG có nghĩa kho thiếu test. Khi gốc quét là
`app/`, công cụ coi import tuyệt đối `app.*` là phụ thuộc ngoài tên `app` (unknown, 60
đơn vị dùng), báo mọi wave bằng 0 và fan-in bằng 0. Không dùng thứ tự wave này như đồ thị
phụ thuộc thật. Thứ tự dưới đây kết hợp báo cáo với lời gọi và test trong kho.

`start_here` của công cụ theo thứ tự: `he_thong.py`, `che_log.py`, `ip_cho_phep.py`,
`khoi_phuc_quan_tri.py`, `quyen_module.py`, `ma_xac_minh.py`, `url_ky.py`, `lam_moi_jwt.py`,
`danh_tinh.py`, `tep_an_toan.py`. Nhiều mục là quản trị/bảo mật, không sát lõi phiên dịch;
không chọn chỉ theo điểm. Chưa chạy profile tải sản xuất và chưa khẳng định điểm nóng.

Phụ thuộc: FastAPI/Starlette có fit **none** trong bảng công cụ (giữ ở Python giai đoạn
này); `app` **unknown** là import nội bộ chứ không phải thiếu crate PyPI; `cryptography`
**partial** (ring/RustCrypto cần đối chiếu định dạng thật trước khi chọn); `httpx` →
`reqwest` và `websockets` → `tokio-tungstenite` được công cụ đánh giá **good**, chưa chứng
minh tương đương stream/timeout. Không tự viết lại mật mã hoặc thay framework lúc này.
Bảng đầy đủ từng đơn vị/rủi ro nằm trong hai JSON, trạng thái kế hoạch ở `rust/MAP.md`.

## 2. Đơn vị đầu tiên và ranh giới cầu nối

Chọn `kieu_chat.py::so_nguyen_chat`: ready, readiness 89/100, 30 dòng mã, một export và
một export bridgeable. Đây là chuẩn hoá trường số nguyên từ thân yêu cầu cho `tri_thuc`
và `quy_trinh`, không phải bộ định tuyến HTTP hoặc toàn bộ OpenAI. Có sẵn 35 test NV21
(đơn vị và HTTP); recorder bắt được 30 lời gọi từ chúng. Giữ nguyên thứ tự kiểm: loại
bool/không-int → cận dưới → cận trên; lỗi `LoiOpenAI` 400, `invalid_request` giữ nguyên.

Không chọn `loi_openai.py` đầu tiên: blocked dù readiness 74, do FastAPI, kế thừa ngoại lệ
và hai điểm cắt chuỗi Unicode. `so_module.py` (readiness 9, caution), `kham_pha.py`
(readiness 19, blocked, nạp mã động) và `tuyen.py` (readiness 0, blocked) cần đường biên
rõ hơn trước khi chuyển.

Crate: `rust/kieu-chat-rs`. Mọi nhánh kiểm tra nằm trong `src/port.rs`. Binding PyO3 giữ
trực tiếp `PyInt`, so sánh và định dạng primitive CPython, dựng `LoiOpenAI` có đủ thuộc
tính; không ép số về `i64`/`f64`, giữ cả `10**400`, lớp con int và identity kết quả. Đây
là đơn vị Rust có cầu nối CPython, CHƯA phải thư viện độc lập khỏi Python.

Đã phải thay binding sinh tự động: rust-anything 4.1 mặc định sinh `i64` và gọi ngoại lệ
bằng một chuỗi; `LoiOpenAI` cần mã HTTP và thông điệp. Giữ `lib.rs` mỏng, không dùng
`refresh` ghi đè binding này. `Cargo.toml` đặt MSRV 1.91; chỉ dùng PyO3, khoá phụ thuộc
trong `Cargo.lock`. Công cụ mặc định ghi MSRV 1.97 nhưng mã này được kiểm bằng 1.91.1.

`inputs.jsonl` dùng codec `$int` và `$float` của công cụ để giữ bigint và 1.0 khác int.
Không sửa recording để che mismatch. `cases.jsonl`, `test-inputs.jsonl`,
`recorded-from.json` là chứng cứ hành vi Python; kết quả cuối ở `rust/evidence/`.

## 3. Kiến trúc chuyển dần

Hiện tại:

```text
HTTP → FastAPI Python → so_nguyen_chat (cờ off → Python; new → PyO3 Rust)
                    → SoModule → module Python (git / từ xa)
```

Bước tiếp theo, sau checkpoint riêng:

```text
Khách / quản trị → Rust HTTP (/v1/*, /api/*)
                   ├─ đường chưa chuyển → proxy Python FastAPI
                   └─ logic đã gate → Rust → cầu nối Python → SoModule → module
```

Đề xuất Rust HTTP dùng Tokio + Axum, cầu nối worker Python qua Unix socket nội bộ, quyền
0600, không công bố cổng mới. Đây là quyết định kiến trúc dự kiến, chưa thêm dependency
hoặc tiến trình trong giai đoạn 1. Lượt front-door đầu chỉ proxy, phải `app record`/
`app replay` khớp 100% trước khi nhận trách nhiệm xử lý route.

Ràng buộc đợt 5: **một worker Python điều phối** sở hữu `NguonGit` và `SoModule`.
`NguonGit` giữ khóa `self._khoa`, ngân sách vòng nền GitHub 60 request/giờ ẩn danh và
mã xác nhận một lần NV61 `self._ma_xac_nhan` trong bộ nhớ. Mọi thao tác git/admin,
tạo và dùng mã xác nhận phải về cùng worker này; không nhân bản nó sau bộ cân tải.
Chỉ mở nhiều worker khi đã có thiết kế lưu trạng thái dùng chung, khóa liên tiến trình
và test đồng thời/mã xác nhận/giới hạn GitHub; chưa có điều kiện này ở đợt 2.
Module `tu_xa` vẫn đi đường truyền thẳng/stream hiện tại của `SoModule`, gồm header,
nhị phân, timeout và đóng luồng; IPC không được ép nó thành module git cục bộ.

Worker Python tiếp tục sở hữu `NguonGit`, `SoModule`, `kham_pha.nap_ma`, đối tượng module,
cấu hình và vòng đời `nap/cai/dung`. Sự kiện git cập nhật vẫn qua đường kiểm quyền/hash
và nạp nóng hiện có; không compile module Python thành Rust, không đăng ký cứng tên
module. Worker công bố snapshot catalog có thế hệ; Rust chọn theo tiền tố/capability
của snapshot, kiểm lại thế hệ trước khi gọi. Khi đổi bản: yêu cầu mới dùng thế hệ mới,
luồng đang chạy giữ đối tượng cũ tới khi đóng; bản mới nạp lỗi vẫn giữ bản đang chạy.

Thông điệp cầu nối mang request-id, thế hệ catalog, phương thức khả năng, đối số đúng
hợp đồng và ngữ cảnh danh tính/phạm vi do lõi xác thực tạo. Giữ model đầy đủ theo hợp
đồng module, không tự bỏ tiền tố hoặc sửa dữ liệu riêng của nhà cung cấp. Kết quả có
status/header/body hoặc frame bytes, không mã hoá nhị phân thành dòng văn bản. Thiết kế
phải có giới hạn frame/bộ đệm, deadline, backpressure, huỷ khi khách rời và `aclose`
đúng một lần. Rust không tin header nhận từ ngoài là ngữ cảnh nội bộ.

Trong các wave đầu, xác thực/phân quyền/CSRF/SSRF ở Python vẫn kiểm cả đường proxy;
không cache quyết định quyền qua lần nạp module. Trước khi Rust tự trả route, phải có
test 401/403/IDOR tương đương; các kiểm header, giới hạn thân và cookie hiện tại giữ
nguyên. Không để đường Rust bỏ qua quyền khi fallback hoặc khi worker lỗi.

## 4. Thứ tự chuyển đề xuất

| Đợt | Đơn vị | Lý do và điều kiện trước khi nhận |
|---|---|---|
| 1 | `kieu_chat.so_nguyen_chat` | Nhỏ, ít phụ thuộc, đã có test, giá trị thực từ request; bàn giao lần này |
| 2 | Phần thuần `loi_openai` | Đợt 2 gate12/12, diff4.411/4.411: tách `loi_openai_thuan`, bridge bốn hàm; xem `rust/bao-cao/dot2/KET-QUA.md` cho gate và số cuối |
| 3 | `_chuan_hoa_chat_thuong` và phần thuần chuẩn hoá SSE của `tuyen` | Sát đường `/v1/chat/completions`; Đợt 3 gate 12/12, diff 3.148/3.148; `app/chuan_hoa_chat.py` + PyO3, cờ `WEB2API_RUST_CHUAN_HOA_CHAT` mặc định off; xem `rust/bao-cao/dot3/KET-QUA.md` |
| 4 | Chọn model/capability từ snapshot (`_module_cho_model`, `_module_theo_model`) | Tách `app/chon_model.py` + `app/rust_chon_model.py` + `rust/chon-model-rs` (cờ `WEB2API_RUST_CHON_MODEL` mặc định off); record 752 ca từ Python thật. Đã chuẩn bị script build/shadow/pytest; chờ build `.so` + `diff`/`gate` trên máy có `cargo` (xem `rust/bao-cao/dot4/KET-QUA.md`) |
| 5 | Front-door HTTP proxy + cầu nối worker Python | Replay toàn bộ status/header/body/stream/multipart và quyền trước; chưa đổi máy chủ chính trong đợt này |
| 6 | Bộ chuyển tiếp OpenAI, vòng đời stream | Đợt 6a đã khoá 93 ca hành vi (`rust/bao-cao/dot6/HOP-DONG.md`); đợt 6b bước 1 tách `app/chuyen_tiep_thuan.py` + `app/rust_chuyen_tiep_thuan.py` + `rust/chuyen-tiep-thuan-rs` (9 hàm thuần nhóm A+B, cờ `WEB2API_RUST_CHUYEN_TIEP_THUAN` mặc định `off`), đã chuẩn bị script input/shadow/pytest, chờ máy có `cargo` dựng `.so` và chạy `diff`/`gate` (nhóm C, D làm bước sau; xem `rust/bao-cao/dot6/KET-QUA.md`) |
| 7 | Đúng bảy cặp phương thức và đường dẫn dưới `/api/thiet-bi` | Phần thuần của mục lọc, sự kiện, kiểm mức rủi ro và độ dài lý do. Đã ghi 345 ca Python. Chờ gate cầu PyO3. Xem `rust/bao-cao/dot7/KET-QUA.md`. |
| Cuối | Các route quản trị còn lại, kho, xác thực và bộ quản lý module | Nhiều trạng thái, mật mã và nạp động. Python module worker vẫn giữ khi module còn Python. |

Mỗi đơn vị lặp analyze → bridge → record từ Python/test/đầu vào thật → port → build →
diff 100% → shadow → gate. Chỉ sau gate mới đánh dấu done, dừng để trưởng nhóm duyệt
trước đơn vị tiếp theo. Chưa lift toàn ứng dụng hoặc tắt fallback Python.

### Các lát lõi và cách bật thử sau gate

| Đợt | Cờ | Phần thuần |
| --- | --- | --- |
| 1 | `WEB2API_RUST_KIEU_CHAT` | Kiểm số nguyên của yêu cầu chat. |
| 2 | `WEB2API_RUST_LOI_OPENAI` | Làm sạch và cấu trúc hoá lỗi OpenAI. |
| 3 | `WEB2API_RUST_CHUAN_HOA_CHAT` | Chuẩn hoá phản hồi chat thường và sự kiện SSE. |
| 4 | `WEB2API_RUST_CHON_MODEL` | Chọn module/combo và kiểm khả năng từ snapshot. |
| 6b | `WEB2API_RUST_CHUYEN_TIEP_THUAN` | Tiện ích chuyển tiếp, chuẩn hoá mã lỗi và thời gian thử lại. |
| 7 | `WEB2API_RUST_THIET_BI_THUAN` | Mục lọc, mã và khung sự kiện, mức rủi ro, giới hạn lý do. Gate cầu PyO3 chưa đạt tại lần kiểm này. |

Mỗi cờ mặc định `off`. Trên ảnh builder, nạp `source rust/env.sh`, kiểm gate của
đơn vị và dựng extension phân phối bằng `rust/build-extensions.sh`. Với đợt 7,
chạy bộ kiểm trong báo cáo ở `off`, `shadow` rồi `new`. Đặt cờ của đơn vị đã
kiểm thành `shadow` khi khởi động tiến trình Python kiểm thử. Theo dõi mã lệch
trước khi chuyển sang `new`. Đưa cờ về `off` để dùng Python. Sau khi thay
extension, dùng tiến trình mới để bộ nạp đọc lại. FastAPI tiếp tục là máy chủ.

### Checkpoint đợt 3 (2026-11-29)

Chỉ thuật toán sửa `finish_reason` của thân chat và sự kiện SSE hoàn chỉnh chạy
Rust. `tuyen` giữ nguyên bộ đệm byte/ranh giới, keep-alive, trần bộ nhớ, huỷ và
`aclose`; không dựng front-door. Native dùng codec JSON CPython để giữ byte,
key order, bigint, float, UTF-16/32, surrogate và lỗi; chưa độc lập CPython.
Hai export gate gồm `chuan_hoa_chat_thuong` và `chuan_hoa_sse` (snapshot cả bytes
và trạng thái). Adapter chạy export native `chuan_hoa_khuc_stream` trên set sống;
shadow chạy Rust trên bản sao set rồi so cả trạng thái. Cờ mới đọc mỗi lời gọi:
`off`/không đặt/giá trị lạ dùng Python; `shadow` trả Python, `new` dùng native.
Thiếu/lỗi nạp extension lùi Python; lỗi thuật toán sau khi nạp trong `new` giữ
nguyên, không retry để che khác biệt. Chi phí dispatcher có thể chậm hơn Python;
chưa có đo tải HTTP, giữ mặc định off và chưa cutover dịch vụ thật.

### Checkpoint đợt 4 (2026-12-05 — hộp cát không có cargo)

Tách phần thuần chọn model/combo và kiểm khả năng ra `app/chon_model.py` (`chon_module_cho_model`,
`chon_theo_model`, `kiem_kha_nang`) nhận snapshot thuần của `SoModule` (`catalog`, `tu_xa`,
`dang_chay`) và danh sách phương thức callable; `tuyen.py` giữ toàn bộ I/O (`kho`, `combo.lay`),
ghi `request.state` và dựng `BoDieuPhoiCombo`. Adapter `app/rust_chon_model.py` dùng cờ
`WEB2API_RUST_CHON_MODEL` mặc định `off` (chỉ nhận `shadow`/`new`, chống `.so` cũ bằng `_so_cu`,
lỗi nạp extension lùi Python). Đã `rust-anything record` 752 ca từ Python thật và chuẩn bị đủ
`rust/chon-model-rs/`, `rust/check_shadow_chon_model.py`, `rust/kiem_pytest_dot4.py`,
`rust/build-extensions.sh`. Trong hộp cát không có `cargo`/`rustc` nên chưa dựng `.so` và chưa
chạy `cargo test` / `diff` / `shadow` native / `gate`; xem `rust/bao-cao/dot4/KET-QUA.md`.

## 5. Cách kiểm, bật thử và lùi

Từ gốc kho, cần Python `.venv`, Rust 1.91 có rustfmt và Clippy:

```bash
source rust/env.sh
cargo build -j 4 --manifest-path rust/kieu-chat-rs/Cargo.toml
rust-anything build rust/kieu-chat-rs
cargo test -j 4 --manifest-path rust/kieu-chat-rs/Cargo.toml
rust-anything diff rust/kieu-chat-rs --json
rust-anything shadow rust/kieu-chat-rs
rust-anything gate rust/kieu-chat-rs --json
rust-anything gate rust/loi-openai-rs --json
rust-anything gate rust/chuan-hoa-chat-rs --json
rust/build-extensions.sh
rust-anything diff rust/kieu-chat-rs --json
rust-anything diff rust/loi-openai-rs --json
rust-anything diff rust/chuan-hoa-chat-rs --json
python rust/check_shadow_chuan_hoa_chat.py
python rust/kiem_pytest_dot3.py focused
```

`env.sh` giữ cache/target/tmp trong `rust/`, giới hạn 4 jobs, tìm thư viện Python từ
đường thực của `.venv/bin/python`. Trên máy này đã bổ sung toolchain **cục bộ** 1.91.1
với rustfmt/Clippy từ gói chính thức, đối chiếu SHA256; không cài/thay tool hệ thống.
Thư mục `.tools` được bỏ qua git. Máy khác dùng toolchain đầy đủ cùng MSRV; không cần
đường `.tools`. Các đường tuyệt đối trong metadata CLI sinh cho workspace này:
từ đợt2 metadata dùng root tương đối theo crate; adapter/shadow dùng đường theo kho.
Output công khai chuẩn hoá tiền tố đường máy, raw giữ ignored trong rust/.local-evidence/.

`WEB2API_RUST_KIEU_CHAT` mặc định `off`, chỉ nhận `shadow`/`new`. Đọc mỗi lời gọi:

- `off`/không đặt/giá trị lạ: Python hoàn toàn, không import extension.
- `shadow`: gọi cả hai, trả đúng giá trị/ngoại lệ Python; so cả kiểu, args, mã, thân lỗi,
  headers. Lệch chỉ log mã cố định `rust_kieu_chat_lech`, không log đối số/lỗi thô.
- `new`: gọi Rust. Kết quả nạp extension được cache một lần mỗi tiến trình. Nếu chưa có/không nạp được extension thì cảnh báo cố định và lùi Python.
  Native đã nạp mà trả lỗi thì lỗi đó đi lên; không che sai khác bằng retry Python.

Reporter mặc định của shadow sinh sẵn đã sửa chỉ in mã cố định, có test hồi quy.
Lệnh `rust-anything shadow` sinh lại sẽ ghi đè bản sửa này: phải sửa lại reporter và
chạy test `shadow_sinh` trước khi dùng; không chạy bản sinh thô với dữ liệu khách.
Shadow sinh sẵn chỉ dùng trong kiểm chứng cách ly, được gắn reporter đếm cố định.
Adapter thử nghiệm kiểm cả nhánh lỗi, vốn shadow sinh sẵn không chạy Rust khi Python ném.

Lùi: đưa cờ về `off` trong môi trường tiến trình ở lần vận hành được phép tiếp theo;
không cần xoá/migrate dữ liệu, đổi module hay dựng lại lõi Python. Cờ là biến môi trường,
không phải API hot-toggle; sửa shell của người vận hành không đổi môi trường tiến trình
đang chạy. Trong lần giao này không bật cờ cho dịch vụ thật, không khởi động lại gì.

## 6. Rủi ro và giới hạn bàn giao

- Đơn vị nhỏ có chi phí cầu nối; xem số bench thật trong `KET-QUA.md`, không suy từ số
  dòng rằng nhanh hơn. Không tự bật cờ vì mục tiêu lần này là chuyển dần và chứng minh tương đương.
- PyO3/CPython giữ GIL và đối tượng Python; phase sau muốn standalone phải tách primitive
  int/ngoại lệ khỏi Python mà vẫn record/diff lại, không coi crate này là lõi thuần Rust hoàn chỉnh.
- Snapshot module, IPC, Rust front-door và replay HTTP toàn ứng dụng mới là thiết kế;
  chưa chạy hoặc chứng minh trên sản xuất. Module git/nạp nóng vẫn do mã Python cũ đảm nhiệm.
- Không đem bí mật/thông báo lỗi của khách vào artifact record hoặc log shadow. Bộ ca ở
  đây là dữ liệu giả/test trong kho, không gọi nhà cung cấp thật.
- Gate của đơn vị không thay cho kiểm toàn hệ thống. Kết quả đã chạy, mã thoát, lỗi môi
  trường và phần chưa kiểm được ghi riêng ở `KET-QUA.md` và `rust/HANDOFF.md`.


## Điều kiện rollback khi làm front-door (đợt 5 trở đi)

Đây là thiết kế, chưa triển khai. Giữ listener Python và cấu hình proxy upstream cũ
sẵn dùng trong suốt thử nghiệm Rust. Công tắc ở proxy ngoài phải chuyển toàn bộ HTTP
về Python độc lập với tiến trình Rust; cờ từng đơn vị không thay thế rollback cổng.
Khi lùi, ngừng đưa request mới vào Rust, cho luồng đã mở thoát trong deadline rồi đóng,
không tự replay request có tác dụng ghi. Không đổi định dạng dữ liệu dùng chung trong
cùng cutover. Trước nhận lưu lượng phải diễn tập Rust chết, worker chết và rollback
status/header/body/stream/quyền. Lần giao hiện tại không sửa proxy hay restart dịch vụ.


Đợt2 bổ sung `WEB2API_RUST_LOI_OPENAI` (off/shadow/new như trên), fallback khi runtime
Unicode database khác15.1. Gate hai crate chạy nhúng Python; sau gate chạy
`rust/build-extensions.sh`, rồi diff/shadow/pytest trên artifact extension cuối.
Không export PYO3_BUILD_EXTENSION_MODULE toàn env.sh. Xem `rust/HANDOFF.md` và
`rust/bao-cao/dot2/KET-QUA.md` cho số kiểm thực tế và giới hạn bộ test.
