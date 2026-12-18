# Hợp đồng đợt 7 — Tuyến thiết bị

Đợt 7 gồm đúng bảy cặp phương thức và đường dẫn trong nhóm `/api/thiet-bi` của `app/tuyen.py`. «Các route quản trị còn lại», kho, xác thực, bộ quản lý module: để đợt «Cuối».

## Nơi gọi và chữ ký

| Tuyến dưới `/api/thiet-bi` | Hàm trong `app/tuyen.py` | Đầu ra và quyền |
| --- | --- | --- |
| GET gốc | `lay_thiet_bi(request, q, loai, khu, module, rui_ro)` | Danh mục, lỗi module, các mục lọc đã sắp xếp. Quyền đọc hoặc ghi, lọc thực thể theo phạm vi khách trước khi dựng mục lọc. |
| GET `/su-kien` | `sse_su_kien_thiet_bi(request)` | SSE, giữ quyền đọc sự kiện và quyền gửi cũ tương thích. Kiểm lại khoá và huỷ đăng ký theo vòng đời luồng. |
| POST `/su-kien` | `bao_su_kien_thiet_bi(request)` | Kiểm cú pháp sự kiện, yêu cầu thực thể đang tồn tại, lõi đóng dấu nguồn/thời điểm. Quyền gửi sự kiện. |
| GET `/{id_thuc_the}` | `lay_chi_tiet_thiet_bi(id_thuc_the, request)` | Thực thể và trạng thái, 404 khi thiếu. Kiểm quyền đọc/ghi theo module sở hữu thực thể. |
| PUT `/{id_thuc_the}/rui-ro` | `dat_rui_ro_thiet_bi(id_thuc_the, request)` | Xác nhận đã lưu mức rủi ro. Chỉ quản trị. |
| POST `/{id_thuc_the}/xac-nhan` | `xac_nhan_thuc_the_thiet_bi(id_thuc_the, request)` | Xác nhận thực thể có sẵn, cho phép bỏ qua mức rủi ro. Chỉ quản trị. |
| POST `/{id_thuc_the}/hanh-dong` | `thuc_hien_hanh_dong_thiet_bi(id_thuc_the, request)` | Kết quả thực hiện hoặc 202 vào hàng chờ. Kiểm quyền ghi, phạm vi module và xác thực lại khi quản trị thao tác nguy hiểm. |

`app/main.py` đăng ký router áp dụng `V1_AUTH`. `app/thiet_bi.py` đọc danh mục và gọi `thuc_the`, `trang_thai`, `thuc_hien`, `su_kien` theo chuẩn `docs/CHUAN-MODULE.md`. Mã loại thiết bị, tính năng và thuộc tính của module giữ nguyên. Mức rủi ro là tập giá trị hữu hạn của giao thức.

## Ranh giới và thứ tự chuyển

1. Tách bộ sắp xếp/khử trùng mục lọc `ma_bo_loc(list[str]) -> list[str]` sau khi Python kiểm quyền. Python giữ phép lấy trường và lọc giá trị rỗng, đồng thời xử lý trường ngoài hợp đồng chuỗi.
2. Tách kiểm mã sự kiện `ma_su_kien_hop_le(str) -> bool` tại ranh giới kiểm cú pháp và dựng khung `dong_sse(str) -> str` từ JSON đã tuần tự hoá. Python giữ kiểu dữ liệu JSON, kích thước/độ sâu, đóng dấu, danh mục, hàng đợi và vòng đời phiên SSE.
3. Tách kiểm thành viên mức rủi ro `rui_ro_hop_le(str, list[str]) -> bool` và giới hạn lý do `ly_do_qua_dai(str) -> bool`. Python giữ ép kiểu, tập rủi ro gốc, thứ tự kiểm và đối tượng lỗi HTTP. Tuyến chi tiết giữ phép ghép thực thể và trạng thái trực tiếp vì dữ liệu trả về thuộc module.
4. Ghi hành vi của từng hàm từ Python trước khi viết Rust. Dựng và đối chiếu toàn bộ ca ghi, tạo shadow và chạy gate. Cờ mặc định tắt, nạp thất bại thì dùng Python.

## Các bẫy cần giữ khi đối chiếu

- Đếm ký tự Unicode của lý do, đếm byte UTF-8 của JSON sự kiện, giữ nguyên định dạng JSON và hai ký tự xuống dòng của khung SSE.
- `GET /su-kien` phải được khai trước đường nhận ID. Phạm vi nghe không cấp quyền gửi. Tuyến gửi theo hợp đồng hiện hành dùng quyền gửi toàn cục và chỉ nhận thực thể có sẵn trong danh mục.
- Giữ hai phép kiểm quyền theo module ở tuyến chi tiết và hành động. Không chuyển xác thực, phân quyền, step-up, thao tác I/O hay hàng chờ vào extension.
- `PUT /rui-ro` và `POST /xac-nhan` có quy tắc thân rỗng và thông báo lỗi riêng. Các hàm Rust chỉ nhận chuỗi thật; Python xử lý giá trị khác kiểu, kể cả trường khu vực ngoài chuẩn do module cũ trả về.
- Kiểm các mã lạ, module rỗng, nạp/gỡ nóng, 401, từ chối khoá khách gọi hai thao tác quản trị, đổi ID sang module ngoài phạm vi, và luồng SSE.
