# MCP ngoài — công cụ của máy chủ MCP bên thứ ba (`mcp-ngoai`)

Nối một hay nhiều máy chủ **MCP** (giao thức Streamable HTTP) do quản trị khai, rồi đưa từng công cụ của chúng vào **sổ thiết bị**
như một thiết bị loại `cong_cu`. Trợ lý và API thiết bị dùng chúng qua đúng cổng duyệt của mọi thiết bị khác (cổng `/mcp` của lõi không bày chúng). Chỉ chạy trên lõi Rust.

## Máy chủ ngoài là không tin được

| Mối nguy | Cách chặn |
|---|---|
| Công cụ mới hay công cụ đổi nghĩa lén chạy | Thực thể mới ở trạng thái **chờ xác nhận**; định nghĩa **hoặc địa chỉ máy chủ** đổi thì băm `dau_van_tay` đổi và phải duyệt lại (không có kho duyệt thứ hai) |
| Mô tả chứa lời ra lệnh cho mô hình | Mô tả bị làm sạch (bỏ ký tự điều khiển và ký tự vô hình), cắt 300 ký tự; trợ lý AI không thấy công cụ (kể cả tên) cho tới khi quản trị duyệt đúng định nghĩa ấy |
| Định nghĩa đổi giữa lúc quản trị đọc và lúc bấm duyệt | Lượt duyệt phải gửi `bam_dinh_nghia` của bản đã xem; lệch hoặc thiếu ⇒ 409. Mức rủi ro đã hạ cho bản cũ không áp cho bản mới |
| Máy ngoài vọng lại mã truy cập hay địa chỉ | Thay bằng `***` trong mô tả, kết quả và câu lỗi |
| `readOnlyHint` tự khai để hạ rủi ro | Bỏ qua: mọi công cụ ngoài là rủi ro «ghi» |
| Khách khai máy chủ lạ để ép máy chủ gọi ra ngoài | Chỉ quản trị cài được; địa chỉ qua bộ kiểm SSRF, không theo chuyển hướng, ghim IP |
| Phản hồi khổng lồ, luồng không bao giờ đóng | Trần 2 MiB và giờ chờ tổng; SSE dừng đọc ngay khi gặp đúng câu trả lời |
| Gọi lặp khi mạng chập chờn | `tools/call` **không bao giờ** tự gửi lại |
| Kết quả hay câu báo lỗi bị coi là lệnh | Bỏ ký tự điều khiển, cắt 6000 ký tự, kèm `nguon_ngoai: true`; trợ lý đọc xong thì mọi việc ghi sau đó phải hỏi người dùng, kể cả khi công cụ báo lỗi |

## Cấu hình

Trường `danh_sach_may` (bí mật): mảng JSON, ví dụ
`[{"ten": "cloudflare-docs", "url": "https://docs.mcp.cloudflare.com/mcp"}, {"ten": "deepwiki", "url": "https://mcp.deepwiki.com/mcp"}]`;
máy chủ cần đăng nhập thêm `"token": "…"` (gửi kiểu Bearer). Lúc cài, module gọi thật `initialize` rồi `tools/list` ở từng máy;
sai địa chỉ hay mã thì không lưu. Sau đó danh sách công cụ nạp lại mỗi 10 phút ở nền; `thuc_the()` chỉ đọc bộ nhớ, không gọi mạng.
Một máy hỏng chỉ làm mất công cụ của chính nó (danh sách cũ được giữ tới khi nạp lại được).

## Thiết bị

Mỗi công cụ là `mcp_ngoai.<ten-may>__<ten-cong-cu>` với một hành động `goi` (tham số tự do, trần 8 KB do sổ thiết bị) và rủi ro `ghi`.
Kết quả: `{"ok": true, "noi_dung": "…", "bi_cat": false, "nguon_ngoai": true}`; công cụ báo lỗi thì API trả 502 kèm câu lỗi đã làm sạch.

Duyệt ở trang **Đời sống → Công cụ ngoài** (hiện trọn mô tả và tên tham số), hoặc `POST /api/thiet-bi/<id>/xac-nhan` với
`{"bam_dinh_nghia": "<giá trị ở GET /api/thiet-bi>"}`.

## Chưa kiểm

Mới kiểm với máy chủ MCP GIẢ cục bộ. Chưa đo với `docs.mcp.cloudflare.com` và `mcp.deepwiki.com` thật (đo ở bản chạy thật).
Không nối `mcp.cloudflare.com` (công cụ thực thi mã/API Cloudflare) — cần quyết định riêng của chủ máy.
