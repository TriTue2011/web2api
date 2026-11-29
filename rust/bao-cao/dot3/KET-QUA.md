# Đợt 3 — chuẩn hoá chat thường và SSE

Ngày 29/11/2026. Đơn vị đã đạt gate và tự soát OCR. Kiểm toàn kho chưa đạt; giới hạn ghi rõ bên dưới.
Python vẫn là máy chủ. Không đổi hợp đồng module, không front-door/cutover.
Cờ mới `WEB2API_RUST_CHUAN_HOA_CHAT` mặc định **off**.

## Đã làm và căn cứ tệp:dòng

| Phần | Căn cứ | Hành vi |
|---|---|---|
| Bản Python chuẩn | `app/chuan_hoa_chat.py:17`, `:37`, `:74` | Tách nguyên thuật toán từ tuyen; snapshot SSE ghi cả body và state |
| Gắn vào route | `app/tuyen.py:389`, `:394`, `:398` | Giữ chữ ký hai hàm; route/vòng async/buffer/keep-alive/cancel/aclose không đổi |
| Rust | `rust/chuan-hoa-chat-rs/src/port.rs:7`, `:49`, `:87`, `:155` | Codec CPython; quyết định tool_calls/finish_reason, index, whitespace và trạng thái bằng Rust |
| Cờ / loader / shadow | `app/rust_chuan_hoa_chat.py:17`, `:48` | Off không tải native; new native; shadow dùng set sao, giữ bytes/lỗi/state Python, chỉ log mã cố định |
| Kiểm ứng dụng | `test/test_rust_chuan_hoa_chat.py:15`, `:29`, `:36`, `:49`, `:57` | Default off, new thật, fallback, cô lập state, state khi encode lỗi và mọi vị trí cắt byte kể cả UTF-8/CRLF |
| Hồi quy agy | `test/test_rust_dot2_hoi_quy.py:11`, `:24`, `:36`, `:43`, `:56` | Loader panic/stat, bool equality, kiểu/order lồng nhau, str subclass và publisher |
| Build | `rust/build-extensions.sh:5`, ba `Cargo.toml` mục dev-dependencies | Build tuần tự; auto-initialize chỉ dev/test, readelf hậu kiểm extension |
| Hướng dẫn | `docs/RUST-LO-TRINH.md:129`, `:140`, `docs/THAM-CHIEU.md:5106` | Lộ trình/cờ mới, giữ off, cách dựng/kiểm/lùi |
| Bàn giao | `rust/HANDOFF.md:1`, `rust/MAP.md:5`, `rust/DECISIONS.md:34`, `rust/PORT_MAP.md:3` | ADR-006; ba đơn vị trên 75 sau tách, không recording stale |

Đây là Rust/PyO3 còn dùng primitive `json.loads/dumps`, số/set/ngoại lệ CPython,
không phải thư viện Rust độc lập. Giữ nguyên byte khi không sửa, thứ tự khoá,
bigint, 1.0, NaN/Infinity, UTF-16/32/BOM và lỗi surrogate khi encode. JSON hỏng
hoặc quá sâu giữ nguyên như Python. Không có known-diffs hay tolerance.

## Vòng rust-anything và kết quả thật

Đã đọc `rust-anything/SKILL.md` + `whole-app.md`; đơn vị đợt 3 đã được giao rõ.
Không dùng --agent, không enable cờ trên dịch vụ. Mọi lệnh sau chạy từ gốc kho,
sau `source rust/env.sh`; `CARGO_BUILD_JOBS=4`, cargo trực tiếp đều `-j 4`.

1. `rust-anything analyze app --json`: exit 0, đơn vị tách ready, 68 LOC, hai
   export. Đã đọc các risk: byte offsets `chuan_hoa_chat.py:49,51,69`;
   unordered iteration `:76`; kiểu động `:9,14,26`. Dùng byte slices/Rust trim
   ASCII và sorted CPython trên snapshot; không chuyển byte sang UTF-8 string.
2. `rust-anything bridge app chuan_hoa_chat.py --out rust/chuan-hoa-chat-rs
   --name chuan-hoa-chat-rs`: exit 0. Binding CPython tuỳ chỉnh tương tự đợt 1/2;
   metadata root `../../app` portable; không refresh ghi đè binding này.
3. Record cuối: `WEB2API_RUST_CHUAN_HOA_CHAT=off rust-anything record
   rust/chuan-hoa-chat-rs --count 100 --inputs rust/chuan-hoa-chat-rs/inputs.jsonl
   --from-tests -- python -m pytest ../test/test_web2api_giao_thuc_1.py
   ../test/test_web2api_sse_dem.py ../test/test_rust_chuan_hoa_chat.py -q
   -p no:cacheprovider --basetemp <workspace>/rust/.pytest-tmp-dot3-record-final`:
   **exit 0**, pytest **94 passed**, thu **15** lời gọi thật (12 chat + 3 snapshot
   SSE). Corpus **3.148 ca**, **62 ca ngoại lệ**; 856 chat + 2.292 SSE.
4. `cargo build -j 4 --manifest-path rust/chuan-hoa-chat-rs/Cargo.toml` và
   `rust-anything build rust/chuan-hoa-chat-rs`: exit 0. Bản đầu diff 3.133/3.133;
   corpus tăng sau thu test, không chỉnh expected để che lệch.
5. `cargo test -j 4 --manifest-path rust/<crate>/Cargo.toml`: chat **2 passed**,
   lỗi **1 passed**, kiểu chat **1 passed**; doctest 0; cả ba exit 0. Gate cuối
   chạy lại cargo test và đều đạt sau sửa cảnh báo Clippy collapsible_if.
6. `rust-anything gate rust/<crate> --json`: **cả ba exit 0, passed=true, 12/12**.
   Chat **3.148/3.148**, lỗi **4.411/4.411**, kiểu chat **346/346**.
   Gate đầu chat fail riêng Clippy; giữ `evidence/gate-first.json`, đã sửa và
   kiểm lại đúng lệnh Clippy trước gate đạt; không bỏ check hay hạ warning.
7. Sau gate: `rust/build-extensions.sh`: exit 0. `rust-anything diff
   rust/<crate> --json` cả ba exit 0, các số trên khớp 100% trên extension cuối.
8. `rust-anything shadow rust/chuan-hoa-chat-rs`: exit 0, đã vá path portable và
   reporter không in dữ liệu như hai crate trước. `python rust/check_shadow_chuan_hoa_chat.py`:
   exit 0, **3.148 adapter / 0 lệch**, drop-in **3.086 ca thành công / 0 lệch**.
   `python rust/check_shadow.py`: **346 adapter, 45 drop-in, 0 lệch**, exit 0.
   `python rust/check_shadow_loi_openai.py`: **4.411 adapter, 4.303 drop-in, 0 lệch**,
   exit 0. Drop-in CLI không so ca Python ném lỗi; gate so đủ lỗi, adapter vẫn
   chạy cả ca lỗi và giữ kết quả Python.
9. `python rust/kiem_chuan_hoa_chat.py`: exit 0, seed 20261129, **6.000 phép so**
   chat/SSE (3.000 cặp) / **0 lệch** cả bytes và state. `readelf -d` + `nm -u`
   cả ba extension: không NEEDED libpython, không symbol Py_InitializeEx. Native
   nạp được trong subprocess bỏ LD_LIBRARY_PATH/LIBRARY_PATH, exit 0.
10. `rust-anything map app --crates rust`: exit 0, **3/75**, không stale;
    `rust/PORT_MAP.md` là output CLI chỉ thay tiền tố đường dẫn. Lượt đầu dùng
    `--crates ../rust` từ gốc kho exit 2 (sai đường); đã sửa lệnh tài liệu và chạy
    đúng, không suy từ output rỗng.

Bằng chứng `.json/.log` trong `evidence/`, raw đầy đủ ignored tại `.raw/`.
Output công khai chỉ thay tiền tố đường dẫn; số đếm và mã thoát không sửa.

## Sửa các phát hiện agy đợt 2

- **M1**: đổi DUY NHẤT input chứa đường máy thành chuỗi giả `<workspace>`, lấy
  toàn bộ đối số cũ vào `rust/loi-openai-rs/rerecord-inputs.jsonl`, chạy
  `rust-anything record rust/loi-openai-rs --count 0 --inputs
  rust/loi-openai-rs/rerecord-inputs.jsonl`: exit 0, vẫn **4.411 ca / 108 lỗi**.
  `cases.jsonl:4320` được tool ghi lại từ Python thật; không sửa expected tay.
- **M2**: `rust/chuan_hoa_bang_chung.py:15,22` không còn tự quét kho hay ghi lại
  lịch sử. Chỉ nhận output mới .json/.log chỉ định, từ chối JSONL/metadata và
  dot1/dot2, so ranh giới đường dẫn và giữ raw ignored. Kiểm hồi quy `:56` đạt.
  **Đính chính chứng cứ lịch sử**: `.-agy-kiem` trong KIEM-AGY đợt 1 vốn là
  `<worktree-goc>-agy-kiem`, một symlink tới `<worktree-goc>`; đó cũng là repo
  của lệnh OCR tại dòng 110–111. `./...` trong mô tả M4 vốn là đường tuyệt đối
  của worktree gốc, không phải chứng cứ đã portable. `<claude-config>.json`
  trong doctor.log vốn là `<home>/.claude.json`, không phải thư mục config +
  đuôi json. Đã đối chiếu raw local còn lưu của KIEM-AGY. Không sửa hồi tố các
  báo cáo/log đó lần nữa; dùng đính chính này khi đọc, không gọi bản lịch sử là
  nguyên vẹn. Lịch sử Git không bị viết lại.
- **M3**: `rust/loi-openai-rs/src/port.rs:61` gọi unbound `str.encode`, không gọi
  override của str subclass; hai ca ném lỗi/giả mạo encode đều đã sửa.
- **M4**: `app/rust_kieu_chat.py:50,78` ép bool trong phạm vi được bảo vệ;
  hai adapter giữ lỗi gốc khi header equality trả object có __bool__ ném lỗi.
- **M5**: `app/rust_kieu_chat.py:57`, `app/rust_loi_openai.py:62`: so kiểu lồng
  nhau và thứ tự dict, bắt được True/1/1.0 và đảo khoá, giữ kết quả Python.
- **M6**: hai loader đưa stat vào try, bắt BaseException/PanicException nhưng
  tiếp tục truyền KeyboardInterrupt/SystemExit/GeneratorExit; kiểm callable.
- **M7**: auto-initialize chuyển sang dev-dependencies cả ba crate; bản cdylib
  phân phối thực tế không symbol khởi tạo Python và không liên kết libpython.
  Chưa có runtime Python liên kết tĩnh để thử thực tế; không suy từ link Linux
  hiện tại thành kiểm mọi bản phân phối.

TDD hồi quy: chạy 11 ca trước sửa → **11 failed**, giữ `evidence/red.log`.
Sau sửa 11 ca đó + 12 ca chat/SSE → **23 passed**, exit 0 (`green.log`).
Bản focused cuối còn thêm test publisher/snapshot, số cuối ở mục kế tiếp.

## Pytest trọng tâm, cùng snapshot mã chức năng

`python rust/kiem_pytest_dot3.py focused --timeout 120`: **exit 0**.
Runner đặt CẢ BA cờ theo mode; 12 tệp: ba test Rust cũ/hồi quy, test Rust chat,
giao_thuc_1, sse_dem, nv21_kieu_chat, phan_chieu, chuan_loi, bien_loi, combo,
chuyen_tiep_nhi_phan (danh sách chính xác trong JSON và runner).

| Mode | Passed | Skipped | Warnings | Mã thoát |
|---|---:|---:|---:|---:|
| off | 350 | 1 | 2 | 0 |
| shadow | 350 | 1 | 2 | 0 |
| new | 350 | 1 | 2 | 0 |

Skip sẵn có ở fixture SDK OpenAI (thiếu package openai); không phải skip native.
Test native mới bắt buộc load thật. Lượt focused đầu mỗi mode 349 passed,
1 failed, 1 skipped, exit 1: test Rust cũ đếm mọi caplog, nhận thêm cảnh báo
sinh admin key ở data thử mới. Đã cách ly runner bằng admin key GIẢ cố định,
không sửa xác thực hay bỏ test, chạy lại đủ ba mode đạt như trên. Giữ JSON
lượt fail và log cuối; pytest rộng vẫn dùng cùng cấu hình cách ly đó.

## Hiệu năng và giới hạn

`rust-anything bench rust/chuan-hoa-chat-rs --json`: exit 0. Corpus CLI: chat
~1,185×, snapshot SSE ~1,231×. Đo public dispatcher bằng script tái lập, median
3 × 10.000 call ở lần cuối: chat 19.166ns/18.672ns (~1,026×), SSE
18.593ns/21.579ns (**0,862×**), passthrough 7.201ns/9.163ns (**0,786×**), off/new.
Máy đang chạy pytest, số có nhiễu; các lần đo biến động, không đại diện tải HTTP.
**Còn medium hiệu năng, giữ off; không khuyến nghị bật new vì tốc độ.**
Kiểm thêm sát giới hạn đệ quy CPython: **240 phép so, 0 lệch**
(`evidence/recursion-boundary.json`). AST `_luong_sse_chuan_hoa`, `_khuc_ke`,
`_dong_luong_module` và `v1_chat` đối chiếu HEAD: giống hệt, exit 0.

Chưa kiểm Python 3.12/3.14, Python static thực, Windows/macOS, provider thật,
HTTP tải sản xuất hoặc deploy; chưa lift sang ứng dụng Rust độc lập.

## Kiểm toàn kho theo lô 40

`python rust/kiem_pytest_dot3.py all --timeout 60`: **exit 1**. CẢ BA cờ new.
Đã gửi **430/430 tệp** vào 11 lô; **cả 11 lô timeout**, không lô nào có summary.
Đây không phải 430 tệp đã kiểm hoàn tất; không suy số passed từ dấu chấm.
Mỗi timeout runner huỷ nhóm tiến trình thử của chính lô đó, không restart dịch vụ.

| Lô | Tệp gửi chạy | Thời gian (giây) | Kết quả |
|---|---:|---:|---|
| batch-01 | 40 | 60.02 | timeout; chưa có summary |
| batch-02 | 40 | 60.02 | timeout; chưa có summary |
| batch-03 | 40 | 60.02 | timeout; chưa có summary |
| batch-04 | 40 | 60.02 | timeout; chưa có summary |
| batch-05 | 40 | 60.03 | timeout; chưa có summary |
| batch-06 | 40 | 60.02 | timeout; chưa có summary |
| batch-07 | 40 | 60.01 | timeout; chưa có summary |
| batch-08 | 40 | 60.02 | timeout; chưa có summary |
| batch-09 | 40 | 60.02 | timeout; chưa có summary |
| batch-10 | 40 | 60.03 | timeout; chưa có summary |
| batch-11 | 30 | 60.02 | timeout; chưa có summary |

Một số lô đã có F/E trước khi timeout; chưa có traceback tổng kết cho tất cả,
không khẳng định chúng đều do Chrome/môi trường hoặc đều không liên quan thay đổi.
Đã chẩn đoán riêng lô 1 bằng cùng danh sách 40 tệp và `-x`: **1 failed,
210 passed, exit 1**, dừng ở
`test/test_mcp_cong.py::test_sec010_tu_kiem_tu_choi_khi_du_lieu_khong_phai_thu_muc_tam_dung_tien_to`.
Chạy RIÊNG ca đó với cả ba cờ **off** rồi **new**: mỗi lượt **1 failed, exit 1**.
Căn cứ `test/test_mcp_cong.py:1399–1406`: `_chay_tu_kiem_tay` dựng env mới không
có TMPDIR, còn cha dùng TMPDIR trong kho theo ràng buộc ghi tệp. Bộ kiểm an toàn
ở `app/cong_mcp_tu_kiem.py:549` tính thư mục tạm khác và từ chối; assert ở
`test/test_mcp_cong.py:1423` đòi exit 0. Không sửa test MCP hay nới guard trong
đợt chuẩn hoá chat. Ba log chẩn đoán giữ trong evidence/. Chưa kiểm đủ các lỗi
còn lại trong lô timeout; **không tuyên bố bộ test toàn kho đạt**.

## Tự soát OCR

Đã đọc skill Open Code Review delegation; chạy `ocr delegate preview --format
json --repo <workspace>`, `ocr delegate rule --format json --repo <workspace>
<reviewable paths>`, và đọc tracked diff bằng `git --no-pager diff
--no-ext-diff --no-textconv --no-color HEAD -- <paths>`. Tệp mới đọc trực tiếp.
Không chạy `ocr review`, không gửi diff qua provider ngoài.

Lượt nguồn: 26/26 reviewable, 44 tổng tệp. Sau thêm bằng chứng, preview cuối:
89 tổng, **47/47 reviewable**, 42 excluded. Ba log chẩn đoán tạo sau preview
được đọc và ghi rõ là unsupported_ext trong checklist. Marker một dòng
HOAN-TAT.md tạo sau soát cũng là Markdown excluded. Inventory bàn giao vì vậy
**93 tổng tệp, 47 reviewed, 0 skipped, 46 excluded, coverage_rate 100%** trên
reviewable. Chi tiết từng `(path,status)` ở `OCR-REVIEW.json`; 5 nhóm quy tắc
(default/Python/Cargo/Rust/JSON), đã đọc tracked diff bằng git --no-pager và
đọc trọn tệp nguồn mới. JSON bằng chứng được parse, kiểm schema/keys và đối
chiếu số thực; hai JSON kiểm rộng/đệ quy mới được lấy rule bổ sung riêng.

**Critical/high: 0 phát hiện mới, 0 còn mở.** Không có lỗi critical/high mới để
sửa. Đã xử lý M1–M7 agy đợt 2 như mục riêng, gồm đính chính minh bạch chứng cứ
lịch sử thay vì âm thầm sửa hồi tố. **Medium còn lại: 1 — hiệu năng dispatcher**
(`app/rust_chuan_hoa_chat.py:48`), giữ off; chưa có tải HTTP để quyết định bật.
Giới hạn bộ kiểm MCP/TMPDIR và các lô timeout ghi riêng ở trên, chưa giải quyết
trong phạm vi đợt này. Không phân loại lỗi chưa có traceback như đã được sửa.

Tác động hành vi: mặc định giữ thuật toán Python, thêm chi phí dispatcher;
chỉ new đổi nơi thực hiện chuẩn hoá sang native. Shadow so cả body/lỗi/state
trên set sao và giữ kết quả Python. Module/route/async stream không đổi hợp đồng.

## Ranh giới và bàn giao

Không sửa .github/, Dockerfile, deploy/, docker-compose hay modules/. Không
push, không restart dịch vụ, không đổi cờ dịch vụ thật. Không chạy git add/commit:
Git metadata chỉ đọc, runner đã nhận trách nhiệm commit trên nhánh hiện tại.
Không tuyên bố bộ kiểm toàn kho xanh. HOAN-TAT.md ghi phạm vi đơn vị đã gate
và giới hạn kiểm rộng; không chứng nhận toàn ứng dụng đã chuyển xong.
