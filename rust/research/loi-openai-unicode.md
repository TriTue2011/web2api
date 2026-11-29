# Nghiên cứu ranh giới `loi_openai` — đợt 2

Ngày: 28/11/2026. Chỉ nghiên cứu; số đo dưới đây không thay kết quả gate/native.

## Unicode và Python `isprintable`

Python đang dùng: **CPython 3.13.15**, `unicodedata.unidata_version == "15.1.0"`.
[Tài liệu Python 3.13](https://docs.python.org/3.13/library/stdtypes.html#str.isprintable)
quy định ký tự printable có General_Category thuộc L/M/N/P/S, cộng riêng ASCII
space U+0020. Các nhóm C và Z bị loại, kể cả private-use, unassigned, surrogate,
format, NBSP, line separator và paragraph separator. Vì vậy `!char::is_control()`
không đủ. `is_whitespace()` cũng không thay thế được thứ tự lọc của sanitizer.

[unicode-general-category 0.6.0](https://docs.rs/crate/unicode-general-category/0.6.0)
dùng **Unicode 15.0**, không phải 15.1; crate không có dependency. API gồm
`get_general_category(char)`, enum `GeneralCategory` và hằng `UNICODE_VERSION`.
Đã đọc trực tiếp `src/lib.rs` và `src/tables.rs` từ
[gói phát hành 0.6.0](https://static.crates.io/crates/unicode-general-category/unicode-general-category-0.6.0.crate).
Không dùng bản mới nhất vì dữ liệu Unicode mới hơn sẽ thay kết quả đối với các
code point mà Python 3.13 còn coi là unassigned.

[Unicode 15.1](https://www.unicode.org/versions/Unicode15.1.0/) thêm 627 ký tự:
622 CJK Extension I và 5 ideographic description characters. Chính xác ba dải
trong [DerivedAge 15.1.0](https://www.unicode.org/Public/15.1.0/ucd/DerivedAge.txt):

| Dải | Số ký tự | Xử lý printable |
|---|---:|---|
| U+2FFC..U+2FFF | 4 | Giữ |
| U+31EF | 1 | Giữ |
| U+2EBF0..U+2EE5D | 622 | Giữ |

Quyết định cho port: pin dependency **`unicode-general-category = "=0.6.0"`**,
giữ ba dải trên và U+0020; với code point khác, đổi bằng `char::from_u32` rồi loại
`Control`, `Format`, `LineSeparator`, `ParagraphSeparator`, `PrivateUse`,
`SpaceSeparator`, `Surrogate`, `Unassigned`. Đây là phần bổ sung 15.1 có căn cứ,
không phải cho phép toàn bộ block CJK; U+2EE5E và U+2EE5F vẫn bị loại.
Không cần duy trì bảng 712 dòng sinh riêng: crate cung cấp bảng category đã có,
phần khác biệt phiên bản chỉ có ba dải và được kiểm toàn miền bên dưới.

## Đối chiếu toàn miền trong nghiên cứu

Đã chạy một chương trình bằng `.venv/bin/python`: tải gói 0.6.0 vào bộ nhớ,
đọc bảng `GENERAL_CATEGORY` của crate bằng regex
`\((\d+), (\d+), GeneralCategory::(\w+)\)`, dựng predicate theo các nhóm bị loại
ở trên, cộng U+0020 rồi so với `chr(n).isprintable()` cho mọi
`n in range(0x110000)` (**1.114.112 code point**, gồm surrogate).
Lệnh kết thúc exit **0**; output thật:

```text
Python UCD: 15.1.0 mismatches: 627 ranges: [('0x2ffc', '0x2fff', True), ('0x31ef', '0x31ef', True), ('0x2ebf0', '0x2ee5d', True)]
```

Toàn bộ mismatch của bảng 15.0 đúng bằng ba dải printable mới nêu trên; ngoài
chúng không có sai khác. Cần chạy lại đối chiếu toàn miền qua **extension thật**
sau build để kiểm cả implementation, không suy từ nghiên cứu này rằng native đạt.

## Cắt chuỗi và surrogate

[Rust `char`](https://doc.rust-lang.org/std/primitive.char.html) biểu diễn Unicode
scalar value; không biểu diễn U+D800..U+DFFF. Python `str` có thể chứa lone
surrogate. Binding cần giữ code point đầu vào, chẳng hạn UTF-32 với
`surrogatepass`; không dùng chuyển đổi lossy thành U+FFFD, vì U+FFFD printable sẽ
lọt ra trong khi Python loại surrogate. Sau predicate, kết quả mới chỉ còn scalar.
Cắt token 120 và toàn thông điệp `tran` phải theo **code point**, không theo byte
UTF-8 hoặc grapheme. Emoji ngoài BMP và combining marks phải được record riêng.
Giữ thứ tự ANSI → CR/LF/tab → isprintable → thu gọn space → cắt token → cắt trần;
ANSI hỏng không được vô tình nhận là một escape hợp lệ.

## Căn cứ M3: cách dựng extension PyO3

Đã đọc tài liệu trong dependency cache:
`pyo3-0.30.1/guide/src/building-and-distribution.md:224`,
`pyo3-build-config-0.30.1/src/impl_.rs:1650`.
[Tài liệu PyO3 chính thức](https://pyo3.rs/v0.30.1/building-and-distribution.html#the-pyo3_build_extension_module-environment-variable)
khuyến nghị `PYO3_BUILD_EXTENSION_MODULE=1` chỉ khi dựng extension phân phối;
feature Cargo `extension-module` đã deprecated. Cả hai cách tắt liên kết libpython
trên Unix, còn binary/test nhúng Python cần liên kết này.

[gate.rs v4.1.0](https://github.com/erkamyaman/rust-anything/blob/v4.1.0/src/gate.rs#L202)
chạy cargo test trước harness build; `rust_checks` không truyền feature riêng.
Vì vậy không export biến trên toàn `env.sh`: gate/test nhúng Python sẽ lỗi linker.
Có thể gate bình thường, sau đó build bản extension với biến trên, rồi diff,
shadow, pytest và `readelf -d` để xác minh artifact cuối không NEEDED libpython.
Phải báo rõ nếu gate và build phân phối dùng chế độ liên kết khác nhau.

## Căn cứ M4: metadata và bằng chứng có thể chuyển kho

Gói rust-anything cài ở máy chỉ chứa JS launcher và binary; đã đối chiếu nguồn
[bridge.rs tag v4.1.0](https://github.com/erkamyaman/rust-anything/blob/v4.1.0/src/bridge.rs#L210).
`Manifest::load` nối `crate_dir` với `root` tương đối rồi canonicalize;
`Manifest::save` giữ `root_written` tương đối. Với crate ở `rust/<unit>-rs`, đặt
`"root": "../../app"`; không cần bridge lại chỉ vì chuyển worktree.

Gate/map vẫn có thể in đường canonicalize. Giữ raw ở thư mục local bị gitignore,
công bố bản chuẩn hoá prefix workspace thành đường tương đối và ghi rõ cách làm;
không sửa số đo, kết quả hoặc recording để che mismatch. `.gitignore` không tự
loại các artifact đã tracked: chúng cần được chuẩn hoá hoặc tách khỏi Git riêng.
