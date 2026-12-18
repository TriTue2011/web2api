# KẾT QUẢ đợt 7

- Bước 0 đã lập `HOP-DONG.md` với bảy cặp phương thức và đường dẫn `/api/thiet-bi`, ranh giới Python/Rust và các bẫy tương thích.
- Analyze — `rust-anything analyze app --json` thoát 0, 81 đơn vị, 0 lỗi phân tích cú pháp. FastAPI/Starlette giữ tại Python. Tách năm phép thuần có chữ ký chuỗi, danh sách chuỗi và bool. `cargo --version` thoát 0, trả `cargo 1.91.1`.
- Bridge — `rust-anything bridge app thiet_bi_thuan.py --out rust/thiet-bi-thuan-rs` thoát 0, sinh cầu PyO3 cho năm hàm. Lần đầu dùng nhầm `--out-dir` (mã 2), đã sửa thành `--out`.
- Record — `rust-anything record rust/thiet-bi-thuan-rs --count 40 --inputs rust/thiet-bi-thuan-rs/inputs.jsonl` thoát 0, ghi **345 ca** từ Python thật, 0 ngoại lệ trong miền chữ ký. Phân bố lần lượt `dong_sse` 69, `ly_do_qua_dai` 72, `ma_bo_loc` 44, `ma_su_kien_hop_le` 80, `rui_ro_hop_le` 80.
- Port — đã viết `rust/thiet-bi-thuan-rs/src/port.rs` và bốn test Rust. Adapter chọn Python, Rust hoặc shadow theo cờ `WEB2API_RUST_THIET_BI_THUAN`. Python dựng lỗi, xác thực và điều phối mọi thao tác I/O.

## Thay đổi và phạm vi

| Tệp | Căn cứ |
| --- | --- |
| `app/tuyen.py:2075`, `:2101`, `:2133`, `:2199`, `:2234`, `:2262` | Bảy tuyến giữ điểm vào và các lớp kiểm quyền. Mục lọc dựng sau lọc phạm vi khách. JSON được tuần tự hoá bằng Python trước khi đóng khung SSE. Các tuyến ghi rủi ro giữ phép kiểm cuối tại lớp lưu kho. |
| `app/thiet_bi.py:1389`, `app/thiet_bi_thuan.py:7` | Giữ quy tắc mã sự kiện ASCII hiện hành, đồng thời chuyển phép kiểm thuần. Mã thiết bị/tính năng và thuộc tính lạ đi theo dữ liệu module. |
| `app/rust_thiet_bi_thuan.py:18`, `:39`, `rust/thiet-bi-thuan-rs/src/port.rs:4` | PyO3 cùng chuỗi phụ thuộc với đợt 6b. Cờ tắt mặc định. Shadow trả Python và log mã cố định khi lệch. Loader lỗi, extension cũ, đầu vào ngoài kiểu cầu nối hoặc lời gọi Rust thất bại đều dùng Python. |
| `test/test_rust_dot7_tuyen_thiet_bi.py:51`, `:61`, `:73`, `:104`, `:137` | 12 ca HTTP được viết. Đường chi tiết giữ phép trả thực thể và trạng thái từ module; test kiểm truy cập đúng/sai phạm vi. |
| `test/test_rust_thiet_bi_thuan.py:13`, `:48` | Năm ca kiểm cờ, fallback, shadow, surrogate và extension thật. Ca nạp thật chạy khi đặt `shadow` hoặc `new`. |
| `docs/RUST-LO-TRINH.md`, `docs/THAM-CHIEU.md`, `rust/HANDOFF.md`, `rust/MAP.md`, `rust/build-extensions.sh` | Chốt đúng phạm vi, cập nhật danh sách cờ và thêm crate vào quy trình dựng extension. |

### Bảo mật

Các tuyến giữ xác thực. Các test leo thang quyền và đổi ID là
`test_dot7_bay_tuyen_thieu_khoa_tra_401`,
`test_dot7_khach_khong_nang_quyen_len_quan_tri` và
`test_dot7_doi_id_khong_vuot_pham_vi_module`.
`test_dot7_quyen_su_kien_va_khung_sse` kiểm quyền nghe/gửi, nguồn do lõi đóng
dấu và byte SSE. Không có phụ thuộc mới ngoài chuỗi PyO3 đã dùng ở đợt 6b.
`test_web2api_thiet_bi.py` trong cụm chạy kiểm cả lõi rỗng, thêm/gỡ module nóng và
mã mở.

## Kiểm chứng đã chạy

Các lệnh Rust dùng môi trường từ `source rust/env.sh`. Các bước Cargo chạy offline.

| Lệnh | Mã thoát và kết quả |
| --- | --- |
| `rust-anything build rust/thiet-bi-thuan-rs` | **2** — thiếu `pyo3` trong chỉ mục offline. |
| `cargo test --offline -j 4 --manifest-path rust/thiet-bi-thuan-rs/Cargo.toml` | **101** — thiếu `pyo3` trong chỉ mục offline. |
| `rust-anything diff rust/thiet-bi-thuan-rs --json` | **2** — `ImportError: cannot import name '_native'`. Chưa có số diff qua PyO3. |
| `rust-anything shadow rust/thiet-bi-thuan-rs` | **0** — đã sinh tệp shadow cho năm export. Đã chỉnh đường dẫn theo vị trí tệp và log mặc định không kèm dữ liệu ca. Chưa chạy shadow native. |
| `rust-anything gate rust/thiet-bi-thuan-rs --json` | **1** — `"passed": false`. Sáu phép kiểm đạt, bốn phép kiểm vướng môi trường. Thiếu `cargo fmt`, `cargo clippy` và `pyo3` cho test/build. |
| `rustc --edition=2024 --test rust/thiet-bi-thuan-rs/src/port.rs -o rust/.tmp/dot7-port-test`, `rust/.tmp/dot7-port-test` | **0**, **0** — `test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out`. |
| `rustc --edition=2024 rust/thiet-bi-thuan-rs/.rust-anything/kiem_port_tam.rs -o rust/.tmp/dot7-port-diff`, `rust/.tmp/dot7-port-diff` | **0**, **0** — `345/345 ca Rust thuần khớp bản ghi Python`. Harness tạm lấy trực tiếp đầu vào và kết quả mong đợi trong `cases.jsonl`, gọi `port.rs` trực tiếp. |
| `env WEB2API_RUST_THIET_BI_THUAN=<off\|shadow\|new> ./.venv/bin/python -m pytest test/test_rust_thiet_bi_thuan.py test/test_rust_dot7_tuyen_thiet_bi.py test/test_web2api_thiet_bi.py test/test_web2api_nv29_bus_su_kien.py test/test_web2api_nv181_hop_dong_thiet_bi.py test/test_web2api_readme.py -q -p no:cacheprovider` | **1 ở cả ba chế độ** — `No module named pytest`. Không có ca HTTP nào được chạy. |
| `./.venv/bin/python -m bandit -r app modules -lll -q` | **1** — `No module named bandit`. |
| `git --no-pager diff --check`, `bash -n rust/build-extensions.sh` | **0**, **0**, đầu ra rỗng. |

Cargo và pytest qua cầu — chưa chạy được các ca, bộ chạy dựng trong ảnh builder.
Chưa chạy cả bộ `test/` theo lô vì cùng lỗi thiếu pytest. Đợt này không đổi
giao diện, test giao diện chưa chạy được vì không có Chrome.

## Cách kiểm tiếp trên ảnh builder

```sh
source rust/env.sh
cargo test -j 4 --manifest-path rust/thiet-bi-thuan-rs/Cargo.toml
rust-anything build rust/thiet-bi-thuan-rs
rust-anything diff rust/thiet-bi-thuan-rs --json
rust-anything gate rust/thiet-bi-thuan-rs --json
PYO3_BUILD_EXTENSION_MODULE=1 rust-anything build rust/thiet-bi-thuan-rs
```

Chạy lại cụm pytest ở cả ba chế độ và Bandit theo bảng. Ở `shadow` và `new`,
`test_dot7_che_do_bat_nap_extension_that` xác minh nạp extension thật. Cách
bật thử sau gate có trong `docs/RUST-LO-TRINH.md`. Chưa đủ điều kiện nghiệm thu
đợt 7 và chưa tạo tín hiệu hoàn tất.

## Ba câu cho commit

1. Lớp cần xử lý là phép kiểm và dựng dữ liệu thuần đang nằm trong tuyến I/O, khó đối chiếu khi thay runtime.
2. `rg -n '^@thiet_bi\.' app/tuyen.py` cho **7** kết quả. `rg -n 'rust_thiet_bi_thuan\.goi' app/tuyen.py app/thiet_bi.py` cho **6** điểm gọi. `rg -n 'rui_ro (not )?in .*RUI_RO_HOP_LE' app/thiet_bi.py app/tuyen.py` cho **3** phép kiểm Python còn lại, gồm hai kiểm tra tại kho và một đường cho kiểu ngoài cầu nối.
3. Tách theo ranh giới dữ liệu thuần và I/O. Tập rủi ro lấy từ chuẩn hiện hành và mã mở tiếp tục lấy từ thực thể.

## Tự soát OCR

Chế độ uỷ quyền workspace. `ocr delegate preview --format json --repo <gốc kho>`
và `ocr delegate rule --format json --repo <gốc kho> <các tệp soát>` đều thoát 0.
Đã soát **15/15** tệp OCR chọn, **0** tệp bỏ qua trong danh sách này. Đã đọc
thêm **13/13** tệp OCR loại theo phần mở rộng hoặc đường dẫn mặc định, gồm tài
liệu, lockfile, đầu vào/bản ghi và hai tệp test. Tổng cộng **28/28** tệp.
Diff đã đọc bằng `git --no-pager diff --no-ext-diff --no-textconv --no-color HEAD --`.

- Đã sửa một lỗi **high** về tính di động. Metadata bridge sinh đường dẫn tuyệt
  đối khiến runner ở checkout khác không thể tìm Python gốc. Đã đổi sang đường
  tương đối, rà lại cấu hình shadow và chạy record lại. Cả 345 ca giống bản ghi
  trước. Đã chạy lại bốn test Rust thuần và phép đối chiếu 345 ca, đều đạt.
- Đã bỏ chú thích thừa sau khi chuyển regex và giới hạn phép đếm Unicode ở 501
  điểm mã. Đã sửa log mặc định của shadow sinh từ CLI để chỉ ghi mã sự kiện
  và tên hàm, không ghi nội dung đối chiếu.
- Còn **0 critical, 0 high** trong thay đổi đã soát. Một **medium** từ hành vi
  cũ được giữ để bảo toàn hợp đồng đợt này. `POST /xac-nhan` có thể trả 500
  khi `rui_ro` là mảng hoặc đối tượng JSON vì phép kiểm tập hợp trên giá trị
  không thể băm. Trường hợp này vẫn đi đường Python tại `app/tuyen.py:2235`.
  Hiệu năng qua cầu chưa được đo vì chưa có extension.
