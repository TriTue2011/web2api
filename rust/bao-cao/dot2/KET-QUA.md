# Kết quả đợt 2 — phần thuần loi_openai

**Chưa hoàn tất đợt 2: gate đơn vị đã đạt, nhưng git add/commit bị sandbox chỉ đọc chặn.**
Không tuyên bố toàn bộ test xanh hoặc đã commit.
Python vẫn là máy chủ; cờ mới mặc định tắt. Không đổi dịch vụ/triển khai/module.

## Tiến độ và bằng chứng

- Đã đọc lộ trình, HANDOFF, DECISIONS, MAP, báo cáo và KIEM-AGY đợt 1;
  đọc skill rust-anything + whole-app và OCR delegate theo đường dẫn chủ máy giao.
- `source rust/env.sh; rust-anything analyze app --lang python --json -o rust/bao-cao/dot2/evidence/analyze.json`:
  exit 0, `loi_openai.py` blocked, readiness 74, 64 LOC, 2 rủi ro cắt chuỗi high,
  FastAPI không có Rust equivalent. Đã tách bốn hàm thuần, giữ lớp lỗi/handler Python.
- M1..M5 mục4 KIEM-AGY đợt1 đã xử lý trong phạm vi này; căn cứ và kiểm chứng ở các mục sau.

## Tự soát OCR

Đã đọc skill OCR delegate trước soát; chạy preview và rule theo workspace mode,
không chạy `ocr review`. Lệnh thật:

```bash
ocr delegate preview --format json --repo <workspace>
ocr delegate rule --format json --repo <workspace> <toàn bộ reviewable_files>
git --no-pager diff --no-ext-diff --no-textconv --no-color HEAD -- <tệp tracked>
```

`<workspace>` là đường làm việc tuyệt đối chủ máy giao; bản raw giữ ở `.raw/`
(ignored). Tệp untracked đọc toàn bộ; các JSON parse toàn bộ, đối chiếu counts,
schema/exports/rủi ro và bằng chứng; rules đủ5 nhóm Python/default/JSON/Cargo/Rust.
**44/44 tệp reviewable đã soát (100%), skipped0**; preview tổng107,
63 bị loại (docs/test/log/lock/jsonl/deleted). Không cộng tệp bị loại vào số đã soát OCR.
Checklist từng (path,status): `OCR-REVIEW.md`.

- Đã xử lý cả5 medium agy M1..M5. Tự soát bổ sung bảo vệ bool của equality,
  fixture native optional cho CI default-off, cập nhật metadata line và chuẩn hoá
  đường dẫn; kiểm trọng tâm/gate/diff/shadow sau sửa đã chạy và đạt như báo cáo.
- Critical/high còn lại0. **Medium còn lại1: hiệu năng adapter ở new** cho helper
  nhỏ/chuỗi ngắn chậm hơn off (số đo thật ở phần bench). Cờ mặc định off, chưa cutover;
  cần gộp caller hoặc giảm chi phí bridge và đo lại trước bật sản xuất.
- Trở ngại môi trường/thiếu kiểm chứng toàn kho và commit chỉ đọc ghi riêng bên dưới;
  không coi gate đơn vị là toàn hệ thống đã đạt.

### Record / port / build / diff

- Tách `app/loi_openai_thuan.py` từ Python gốc, bridge bốn export bằng
  `rust-anything bridge app loi_openai_thuan.py --out rust/loi-openai-rs`: exit 0.
- Đầu vào Unicode/ANSI/cận âm/zero/bool/bigint, falsy và lỗi kiểu do
  `rust/tao_inputs_loi_openai.py` sinh. Record đầu exit 2 vì JSON lone surrogate;
  sửa bộ đầu vào dùng codec `$utf16`, không sửa recording để khớp Rust.
- Record lại sau dispatcher: exit 0, 4.411 ca (108 lỗi), bắt 101 lời gọi test;
  pytest nguồn 21 passed, 2 deselected. Diff hiện tại 4.411/4.411, 0 mismatch,
  exit 0 (`evidence/record.log`, `evidence/diff.json`).
- Binding tùy chỉnh giữ object CPython, None/default, truthiness và slicing;
  scaffold i64/serde không giữ đủ hợp đồng. Bản đầu sinh bảng Unicode15.1 từ
  `str.isprintable`; bản cuối thay bảng bằng crate như mục gate. Sanitizer chạy Rust,
  loại surrogate trước khi tạo UTF-8.
- RED: 4 failed (M1/M2), 41 passed, 2 errors (chưa có adapter mới), pytest exit 1.
  GREEN đầu sau sửa: 47 passed, exit 0; đã đi hết mọi code point Unicode.
  `evidence/red.log`, `evidence/green.log`. Chưa dùng lượt này thay kiểm cuối.
- Build từng bản, `CARGO_BUILD_JOBS=4`; lỗi biên dịch đầu do default PyO3
  `Bound<PyAny>` không nhận integer; sửa default thành đối tượng CPython sở hữu.
  Lỗi build scaffold do tên Cargo khác metadata; đã đồng bộ lại và build exit 0.

### Gate / shadow / M3..M5

- Gate đầu chặn Clippy `collapsible_if` và bảng Unicode 864 dòng Rust/59 dòng Python.
  Đã sửa Clippy và thay bảng bằng `unicode-general-category =0.6.0` (UCD15.0)
  cộng đúng ba dải UCD15.1 (627 ký tự); căn cứ và bẫy trong
  `rust/research/loi-openai-unicode.md`. Không nới gate hoặc sửa ca ghi nhận.
- Gate `loi-openai-rs`: exit 0, passed=true, 12/12; 156 dòng Rust/59 Python.
  Gate `kieu-chat-rs` chạy lại sau root tương đối cũng exit 0, 12/12.
- M3: PyO3 0.30 dùng `PYO3_BUILD_EXTENSION_MODULE=1` lúc build extension,
  thay feature `extension-module` đã deprecated. `rust/build-extensions.sh`
  dựng hai crate tuần tự; cargo test/gate vẫn nhúng Python nên không đặt biến toàn cục.
  Artifact cuối cùng được dựng chế độ extension SAU gate; diff hai crate exit 0,
  4.411/4.411 và 346/346; readelf exit 0 cho cả hai, **không NEEDED libpython**.
- Shadow cuối sau build extension: adapter 4.411/4.411, 0 lệch (gồm 108 lỗi);
  drop-in CLI 4.303 ca thành công, 0 lệch. Kieu_chat: adapter346/346,
  drop-in45 ca thành công, 0 lệch. Các tiến trình kiểm exit 0.
- Runner shadow từng lỗi vì `splitlines()` tách U+2028 nằm trong JSON string,
  rồi vì codec `$undefined` phải bỏ đối số mặc định thay vì chuyển thành None.
  Đã sửa runner đọc JSONL theo newline ASCII và bỏ marker ở cuối; không sửa corpus.
- M4: root hai metadata thành `../../app`, CLI resolve theo crate và gate đạt.
  Raw output lưu ignored `rust/.local-evidence/`; bản công khai chuẩn hoá duy nhất
  tiền tố đường máy thành `.`/`<skills>/` bằng `rust/chuan_hoa_bang_chung.py`.
  Di chuyển checklist OCR đợt 1 vào thư mục báo cáo; không commit helper raw cục bộ.
  Đường cũ đã tồn tại trong lịch sử Git đợt 1; không viết lại lịch sử.
- M5: lộ trình đã chốt một worker điều phối NguonGit/SoModule, khóa/ngân sách
  GitHub/mã NV61, luồng tu_xa và rollback bằng proxy ngoài độc lập Rust.
  Đây là ràng buộc thiết kế cho đợt 5, chưa phải triển khai hoặc diễn tập thật.

### Kiểm rộng và hiệu năng (đã nhận kết quả)

- `python rust/kiem_pytest_dot2.py related`: 35 tệp liên quan, đặt CẢ HAI cờ theo mode.
  off: 1.079 passed, 1 skipped, 8 errors, exit1; shadow: 1.079 passed,
  1 skipped, 8 errors, exit1; new: 1.081 passed, 1 skipped, 8 errors, exit1.
  Số new tăng2 vì thêm test truthiness/reporter trong lúc lượt off/shadow đã chạy;
  không so số test giữa ba lượt như cùng snapshot. Kiểm trọng tâm cuối ở cuối báo cáo đã dùng cùng snapshot.
  Cả8 errors cùng file `test_web2api_dang_nhap_giao_dien.py`, setup Chrome không mở
  cổng DevTools (`test/ui_chung.py:212`). Không gọi đó là bộ kiểm xanh.
- Nhóm trọng tâm 6 tệp: 152 passed, 1 skipped, exit0 (`evidence/pytest-focused.log`).
  Kiểm theo lô40 đã dừng theo ngân sách; kết quả chi tiết cuối báo cáo, không đạt toàn bộ.
- `rust-anything bench rust/loi-openai-rs --json`: exit0; lam_sach ~5,099x,
  nhac_lai ~3,713x, loai_theo_ma ~1,464x, than_loi ~3,151x trên corpus CLI.
- Đo thêm qua public dispatcher thật, median3 x20.000 call, chuỗi ngắn giả:
  lam_sach off8.138ns/new8.101ns (~1,005x); nhac_lai6.257/4.760ns (~1,314x);
  loai_theo_ma1.443/4.067ns (**0,355x**); than_loi7.301/8.530ns (**0,856x**).
  Kết quả `evidence/bench-callers.json`; đo trong môi trường có test khác chạy,
  chưa đo tải HTTP/độ nhiễu. CLI bench không đại diện chi phí adapter ứng dụng.
  **Có đường gọi chậm hơn Python: không đề nghị bật new trên sản xuất vì hiệu năng.**
  Đây là chuyển dần có cờ opt-in mặc định off, không cutover.
- Fuzz seed20261128, 3.000 chuỗi ghép ANSI/control/Unicode/cận cắt: 0 lệch,
  exit0 (`evidence/fuzz.json`). Test native toàn1.114.112 code point đã qua.


### Trở ngại commit bắt buộc

Đã thử `git add` các tệp mã/tài liệu/crate trên nhánh `w2a-rust-phien-dich`:
exit128, `fatal: Unable to create .../index.lock: Read-only file system`.
Git metadata của linked worktree nằm ngoài workspace ghi được. Phiên này policy
không cho nâng quyền; không sửa `.git`, không tạo nhánh/commit nơi khác để lách.
HEAD vẫn commit đợt1, chưa có commit đợt2 và không push. Mọi thay đổi còn trong
workspace để người có quyền chạy git add/commit đúng nhánh sau khi duyệt.

Đã kiểm phần thuần trong hai subprocess off/new khi chặn import FastAPI:
exit0 cả hai (`evidence/no-fastapi.json`). Giữ API re-export tại app.loi_openai.

## Căn cứ tệp:dòng của thay đổi

| Phần | Căn cứ | Hành vi |
|---|---|---|
| Tách FastAPI | `app/loi_openai.py:15`, `app/loi_openai.py:21` | Re-export tên cũ; lớp LoiOpenAI/handler giữ Python |
| Bản chuẩn và cờ | `app/loi_openai_thuan.py:34`, `app/loi_openai_thuan.py:75` | Giữ thuật toán Python; cờ mặc định off, dispatcher cùng chữ ký |
| Sanitizer Rust | `rust/loi-openai-rs/src/port.rs:8`, `:56`, `:88` | ANSI, control, code point/token120; CPython str/slice giữ lỗi/cận âm |
| Loại/thân lỗi | `rust/loi-openai-rs/src/port.rs:103`, `:116` | Dùng cùng bảng Python công khai; giữ thứ tự message/type/code và identity code/type |
| Unicode | `rust/loi-openai-rs/src/unicode.rs:4`, `app/rust_loi_openai.py:17` | UCD15.1 chính xác; runtime khác thì lùi Python |
| Nạp/shadow | `app/rust_loi_openai.py:17`, `:41`, `app/rust_kieu_chat.py:18`, `:53` | Tiếp hậu tố sau load lỗi; shadow giữ Python khi native panic/equality lỗi, log cố định |
| Hồi quy M1/M2 | `test/test_rust_kieu_chat.py:115`, `:136`, `:146`, `:156` | Lỗi RuntimeError/SystemError, eq, panic và bool của eq |
| Native và phản chiếu | `test/test_rust_loi_openai.py:39`, `:45`, `:71`, `:94`, `:110`, `:130` | New thật, toàn Unicode, object/None/loại lỗi, shadow/loader/reporter |
| M3 build | `rust/build-extensions.sh:4`, `rust/research/loi-openai-unicode.md:69` | Chế độ extension riêng với test nhúng Python; readelf kiểm binary cuối |
| M4 portable | `rust/kieu-chat-rs/rust-anything.json:3`, `rust/loi-openai-rs/rust-anything.json:3`, `rust/chuan_hoa_bang_chung.py:11` | Root tương đối, raw ignored, output chuẩn hoá tiền tố đường máy |
| M5 thiết kế | `docs/RUST-LO-TRINH.md:95`, `:199` | Một worker điều phối, NV61/GitHub/tu_xa, rollback proxy ngoài |
| Tài liệu cờ | `docs/THAM-CHIEU.md:5284` | Bật thử/lùi, cache và fallback |

Không sửa `.github/`, Dockerfile, deploy/, compose hoặc modules/; không restart
hay thay cờ dịch vụ thật. Không đo/cutover HTTP sản xuất, không lift toàn ứng dụng.


### Kiểm trọng tâm cuối, cùng snapshot

Sau sửa OCR và build extension cuối, chạy tuần tự ba mode với CẢ HAI cờ:

```bash
source rust/env.sh
WEB2API_RUST_KIEU_CHAT=<off|shadow|new> WEB2API_RUST_LOI_OPENAI=<off|shadow|new> \
python -m pytest test/test_rust_kieu_chat.py test/test_rust_loi_openai.py \
  test/test_web2api_nv21_kieu_chat.py test/test_web2api_phan_chieu.py \
  test/test_web2api_chuan_loi.py test/test_web2api_bien_loi.py \
  -q -p no:cacheprovider --basetemp "$PWD/rust/.pytest-tmp-focused-final-<mode>"
```

| Mode | Passed | Skipped | Warnings | Mã thoát |
|---|---:|---:|---:|---:|
| off | 152 | 1 | 2 | 0 |
| shadow | 152 | 1 | 2 | 0 |
| new | 152 | 1 | 2 | 0 |

`evidence/pytest-focused.json` và ba log focused. Một skip thuộc test bien_loi
có sẵn do thiếu package openai (`test/test_web2api_bien_loi.py:508`, không phải native); native có thật và test new/toàn
Unicode đã chạy trong cả ba lượt. `cargo test -j 4` trên từng manifest: mỗi crate
1 passed, 0 failed; doctest0; cả hai exit0 (`cargo-test-loi.log`, `cargo-test-kieu.log`).
Gate sau sửa metadata/adapter: cả hai passed=true,12/12, exit0; build extension,
diff/shadow sau gate đều exit0 như số trên. Không kiểm Python3.12/3.14 thật,
Docker, provider thật hay triển khai HTTP; không suy từ ABI3 thành đã kiểm mọi runtime.


### Phân tích lỗi bộ kiểm toàn kho

Lượt đầu runner all chưa đặt WEB2API_DATA mặc định cho test không có fixture;
ba test MCP đụng đường `/data/bi_mat/.khoi_phuc_phien.lock` chỉ đọc (không ghi được).
Đã sửa runner cho các lần sau luôn đặt data thử bên trong `rust/.tmp/pytest-data-<mode>`.
Không sửa kho hoặc chức năng MCP. Lượt all đang chạy dùng bản runner trước sửa;
không gọi các kết quả của lượt đó là kiểm bản runner mới.


## Kiểm toàn kho theo lô40 (kết quả thật)

`source rust/env.sh; python rust/kiem_pytest_dot2.py all`: **exit1**.
Đã gửi 240/428 tệp vào 6 lô; 3 lô timeout nên không phải 240 tệp đã kiểm hoàn tất.
180 giây/lô; dừng khi tổng thời gian vượt ngân sách900 giây, còn188 tệp chưa chạy.
Cả hai cờ `new` trong lượt này. Log và danh sách từng tệp ở `evidence/pytest-all.json`.

| Lô | Tệp | Kết quả | Mã thoát |
|---|---:|---|---|
| 1 | 40 | Timeout, chưa có summary; không suy số passed từ progress | timeout |
| 2 | 40 | Timeout, chưa có summary | timeout |
| 3 | 40 | Timeout, chưa có summary | timeout |
| 4 | 40 | 738 passed,14 skipped,40 errors (đều Chrome/DevTools) | 1 |
| 5 | 40 | 721 passed,3 failed,7 errors (Chrome/DevTools) | 1 |
| 6 | 40 | 735 passed,2 failed,13 xfailed,10 errors (Chrome/DevTools) | 1 |

Lô5:3 failed là MCP dùng `/data` chỉ đọc. Kiểm lại
`WEB2API_DATA="$PWD/rust/.tmp/mcp-dot2" WEB2API_RUST_KIEU_CHAT=new WEB2API_RUST_LOI_OPENAI=new python -m pytest test/test_web2api_mcp_module_delegate.py -q -p no:cacheprovider --basetemp "$PWD/rust/.pytest-tmp-mcp-dot2"`:
**4 passed,exit0**. Không thay mã MCP.
Lô6: một test hiệu năng chọn1.000 công cụ đo68,7ms vượt50ms và một test Facebook
đòi bỏ hẳn dòng log HTTP Request nhưng nhận dòng đã che token. Đã chạy lại riêng
hai test ở off/new để phân biệt với chuyển Rust; xem kết quả ngay dưới.

Chưa xác định lỗi cụ thể trong ba lô timeout vì không có traceback tổng kết;
không khẳng định chúng đều do Chrome hoặc đều không liên quan thay đổi này.
Không tuyên bố bộ test toàn kho đạt. Các bản ghi thất bại được giữ nguyên.


Kiểm riêng hai ca lô6: off **2 passed,exit0**; new **2 passed,exit0**
(`evidence/pytest-batch6-recheck.json` và hai log). Chưa kết luận nguyên nhân
flaky hoặc nhiễm trạng thái của lượt chung; không sửa Facebook/logic chọn công cụ.

Không tạo HOAN-TAT.md vì commit bắt buộc chưa thực hiện được. Khi Git metadata
được phép ghi, cần git add các thay đổi đã soát (kèm báo cáo/log) và git commit
trên đúng nhánh hiện tại; chưa nhận đơn vị đợt3 hoặc bật dịch vụ.
