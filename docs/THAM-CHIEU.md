# web2api — tài liệu tham chiếu kỹ thuật

Tài liệu tham chiếu kỹ thuật chi tiết: tổng quan, kiến trúc, thành phần, module có sẵn, triển khai, vận hành, lưu ý bảo mật, tra cứu API / biến môi trường và phát triển. Mọi lệnh và đường dẫn tính từ **gốc kho**.

Kho: **https://github.com/TriTue2011/web2api** (public). Bản quyền thuộc chủ kho (`TriTue2011`), **giữ toàn quyền** (*All rights reserved*, xem [LICENSE](../LICENSE)).

## Mục lục

1. [Tổng quan](#1-tổng-quan)
2. [Kiến trúc](#2-kiến-trúc)
3. [Thành phần](#3-thành-phần)
4. [Module có sẵn](#4-module-có-sẵn)
5. [Triển khai](#5-triển-khai)
6. [Vận hành](#6-vận-hành)
7. [Lưu ý: bảo mật, sự cố, giới hạn](#7-lưu-ý-bảo-mật-sự-cố-giới-hạn)
8. [Tra cứu: API và biến môi trường](#8-tra-cứu-api-và-biến-môi-trường)
9. [Phát triển](#9-phát-triển)

## 1. Tổng quan

web2api là một **cổng AI nói chuẩn OpenAI** chạy trong một container Docker nhỏ trong mạng nhà. Ứng dụng nào
biết gọi OpenAI (thư viện `openai` của Python, Home Assistant, ứng dụng chat…) chỉ cần đổi «địa chỉ gốc» (base
URL) sang web2api và dùng khoá quản trị làm «API key».

**Lõi chỉ là phiên dịch viên.** Lõi không chứa nguồn AI nào và không biết tên nhà cung cấp nào: nó nhận yêu cầu
chuẩn OpenAI, tách **tiền tố** của tên model (`<tiền tố>/<tên>`) để chọn module, rồi chuyển cho module. Mọi thứ
riêng của một nhà cung cấp — địa chỉ máy chủ, cách xác thực, cách đổi tên model, dạng lỗi, gợi ý «hạng miễn phí»,
API gốc khác chuẩn (ví dụ video Veo) — nằm **trong module của nhà cung cấp đó**; module tự có bộ chuyển đổi để nói
chuẩn của lõi. Giao diện cũng vậy: tab và chế độ nào hiện là do **lời khai** của module (`loai`, `cung_cap`,
`muc`), không có tên module nào viết trong giao diện hay lõi. Thêm nguồn AI mới = thả một thư mục module, không
sửa lõi, không dựng lại ảnh, không khởi động lại.

### Trạng thái hiện tại

| Tính năng hoặc module | Trạng thái | Từ phiên bản / ngày |
|---|---|---|
| Lõi: `/health`, thông tin máy `/api/he-thong`, đo tài nguyên theo yêu cầu `POST /api/he-thong/do-tai-nguyen` (NV261 — chỉ khi người dùng bấm, chỉ quản trị, no-store, 1 lần/giây/người dùng), khoá quản trị cho mọi API đổi trạng thái và `/v1` | Có | 0.1.0-khung · 10/10/2026 |
| `/v1/models`, `/v1/chat/completions` chuẩn OpenAI (có stream) | Có | 0.1.0-khung · 10/10/2026 |
| `/v1/images/generations`, `/v1/videos` chuẩn OpenAI (định tuyến theo tiền tố; module không có khả năng đó → `501`) | Có (chỉ đo trên máy chủ Google giả) | 0.1.0-khung · 11/10/2026 |
| Module `gemini-api` (Gemini API, khoá Google AI Studio) | Có — chat đã kiểm với Google thật 10/10/2026; ảnh và video Veo (module 0.2.0, chỉ khoá trả phí) **chưa kiểm với Google thật** | 0.1.0-khung · 10/10/2026 |
| Module `muse` (Muse, Meta AI VM) | Thử nghiệm — giao thức Noise XX WebSocket, kiểm với máy chủ giả; **chưa kiểm với dịch vụ thật** | 0.1.0 · 12/10/2026 |
| Module `claude-web` (Claude Web, claude.ai) | Có — chat stream/không stream, xoay nhiều tài khoản theo mã lỗi, kiểm với máy chủ giả; gắn danh tính chung (NV80, cùng khuôn NV77); tái dùng hồ sơ Google NV93 (đi tắt sessionKey / «Continue with Google», org qua `/api/organizations`); **chưa kiểm với claude.ai thật** | 17/10/2026 |
| Module `muse2api` (Muse Web, muse.ai direct protocol) | Có — chat qua giao thức web trực tiếp (WebSocket + Noise XX), kiểm với máy chủ giả; tái dùng hồ sơ Google NV93 (NV90-C: có thể không có Google SSO do SSO Meta → `khong_ho_tro` rõ); **chưa kiểm với muse.ai thật** | 17/10/2026 |
| Module `antigravity` (Antigravity CLI trên máy chủ) | Có — tự làm mới model (NV108) + báo agy_phien_ban, kiểm với agy giả lập; **chưa kiểm với agy thật** (tránh tốn hạn mức) | 0.1.0-khung · 18/10/2026 |
| Module `vnc-xa` (Workspace trình duyệt qua noVNC, cookie sang module) | Có — bản Rust đã chạy với dịch vụ và Firefox thật (tạo, mở, xem, đóng, đọc cookie); **chưa thử đưa một phiên đã đăng nhập sang module khác** | 0.2.0 · 13/10/2026 |
| Phụ thuộc module (`can_module` + đếm tham chiếu): cài thì đề nghị cài cái thiếu (không tự cài lén), gỡ cái đang được cần → `409`, gỡ provider cuối thì hỏi giữ hay gỡ cái chung | Có — kiểm bằng test NV73 | 17/10/2026 |
| Nguồn module từ git: báo module mới/bản mới, cài, tự cài module mới có điều kiện, bản mới của module đã cài luôn chờ duyệt | Có (chưa thử với GitHub thật) | 0.1.0-khung · 10–11/10/2026 |
| Module `gemini-web` (Gemini bản web, cookie Google) | Thử nghiệm — chat stream/không stream + xoay vòng nhiều tài khoản, kiểm với máy chủ giả; tái dùng hồ sơ Google NV93 + model theo tài khoản (NV91-P3: mã ổn định, `available_cho`, định tuyến theo model); **chưa kiểm với dịch vụ thật**; ảnh/video chưa làm | 0.1.0 · 17/10/2026 |
| Module `chatgpt-web` (ChatGPT bản web, Bearer token) | Thử nghiệm — chat stream/không stream + xoay vòng nhiều token theo mã lỗi, gắn danh_tinh_id của kho danh tính, kiểm với máy chủ giả; tái dùng hồ sơ Google NV93 (gói Free/Plus/Pro suy từ `/backend-api/accounts/check`, model theo gói); **chưa kiểm với dịch vụ thật**; ảnh/video chưa làm. Bản Rust đo với tài khoản Free thật 24/12/2026: model, hạn mức, tải tệp, giọng nói thành chữ chạy; trò chuyện và vẽ bị OpenAI đòi mã xác minh, nên đi qua `chatgpt2api` do w2a tự chạy (`dich-vu/chatgpt2api`, nhiều tài khoản; trò chuyện đã chạy với tài khoản thật, vẽ ảnh **mới thử với chatgpt.com giả**) | 0.1.0 · 17/10/2026 |
| Module `openaicodex` (OpenAI Codex, đăng nhập OAuth PKCE) | Có — đăng nhập OAuth (state dùng một lần có hạn, redirect khớp tuyệt đối, bộ nghe callback chỉ loopback và tự đóng), lưu/làm mới token (khoá chống đua + lùi dần + phân loại lỗi theo cấu trúc), theo dõi hạn mức từ header `x-codex-*`/`/wham/usage`, tài khoản deactivated chờ duyệt; kiểm với máy chủ OAuth/Codex giả; **chưa kiểm với tài khoản thật** | 20/10/2026 |
| Module `grok-web` (Grok Web qua giao thức web grok.com, cookie người dùng) | Thử nghiệm — kiểm với máy chủ WebSocket giả; gắn danh tính chung (NV80, cùng khuôn NV77); tái dùng hồ sơ Google NV93 (Cloudflare → nhận bằng cấu trúc → `can_nguoi`, không tự tích/giải); **chưa kiểm với grok.com thật** (cần cookie tài khoản thật) | 0.1.0 · 17/10/2026 |
| Module `grok-api` (Grok API, khoá API chính thức xAI qua endpoint OpenAI) | Có — chat stream/không stream, xoay nhiều khoá + cho khoá nghỉ theo phân loại lỗi cấu trúc, kiểm với máy chủ giả; **chưa kiểm với api.x.ai thật** (cần khoá xAI thật) | 17/10/2026 |
| Module `viettel-ai` (Viettel AI: gói Trải nghiệm và Model Hub) | Có trên lõi Rust — đọc, nghe, giấy tờ và biển số xe, trò chuyện; kiểm với máy chủ giả, **chưa kiểm với khoá thật** | 23/12/2026 |
| Module `google-flow` (Google Flow, chỉ tạo video) | Phần lõi Rust có, kiểm với máy đăng nhập giả; **chưa chạy được thật** vì máy đăng nhập chưa có đường bấm trang Flow mới | 24/12/2026 |
| Module `meta-ai` (Meta AI, meta.ai) | Có trên lõi Rust — trò chuyện, tìm web, vẽ và sửa ảnh, tạo video; đã thử với tài khoản thật | 24/12/2026 |
| Module `email` (Email, kênh gửi và nhận) | Có — gửi qua SMTP, nhận qua IMAP, nhiều hộp thư; chỉ nhận người gửi đã cho phép; có bản Rust | 22/11/2026 |
| Module `nha-tien-ich` (Nhà tiện ích) | Có — kịch bản, cảnh báo, nhận diện tình huống, giám sát điện, cảm biến ghép; có bản Rust | 23/10/2026 |
| Module `tuvanhanh` (Tự vận hành) | Có — làm mới phiên, theo dõi sức khoẻ nguồn, khôi phục module lỗi, báo và hỏi chủ nhà; có bản Rust | 22/11/2026 |
| Module `ho-so-google` + API hồ sơ Google (`GET`/`POST /api/danh-tinh`, `GET …/{id}/trang-thai`, `POST …/{id}/ma-2fa`, `DELETE …/{id}`) và tái dùng provider (`POST /api/tai-khoan/tai-dung`): một hồ sơ = một tài khoản Google đã đăng nhập sống; provider «Đăng nhập bằng Google» trong hồ sơ; CAPTCHA/xác minh → «cần người» + noVNC | Có — kiểm với dịch vụ trình duyệt giả + trình duyệt giả (NV92); **chưa kiểm với Google/dịch vụ thật** | 17/10/2026 |
| Module `telegram-bot` (Telegram, kênh gửi ra văn bản qua Bot API) | Có — chuẩn `kenh_ra` (`POST /api/gui/telegram-bot`): một bot token, nhiều đích do chủ máy khai (đích → chat, không «bot mặc định»); tin dài tách ở ranh giới dòng (tối đa 5 tin); token chặn rò qua log (logger httpx/httpcore nâng lên WARNING, không `str()` ngoại lệ); `kenh_ra()` không token/chat_id thô; bản Rust nhận được tin bằng hỏi vòng hoặc webhook, mặc định tắt; kiểm với máy chủ Telegram giả; **chưa kiểm với api.telegram.org thật** | 18/10/2026 |
| Module `zte-e2633` (nguồn máy mạng WiFi, chỉ đọc; **VAI TRÒ DỰ PHÒNG** — chỉ bật khi không có Home Assistant đọc ZTE, bộ phát có thể chỉ cho một phiên): đăng nhập bộ phát ZTE E2633, đọc danh sách máy WiFi thành thực thể C1 (`loai: may_mang`, `rui_ro_mac_dinh: doc`, `thuc_hien` luôn từ chối); `cai()` kiểm biên rồi lưu cấu hình ngay (đăng nhập thử chỉ sinh cảnh báo `ma_loi`/`canh_bao`); giữ MỘT phiên, hết phiên đăng nhập lại đúng 1 lần; `suc_khoe()` không đăng nhập lại mỗi lần (tối đa 1 lần mỗi `khoang_cach_dang_nhap_phut`, mặc định 10); bị từ chối → tạm ngừng 30 phút rồi tự hồi phục (trang lạ/token rỗng không tạm ngừng dài — phân loại bằng cấu trúc); đọc hỏng là lỗi, giữ dữ liệu cũ; `dia_chi` qua kiểm SSRF của `app/tu_xa.py` | Có — kiểm với bộ phát giả (đúng thứ tự trường + header `check`, hết phiên đăng nhập lại 1 lần, đọc hỏng giữ dữ liệu cũ, không trả «0 máy»); **chưa kiểm với bộ phát thật** (ánh xạ trường JSON suy từ tóm tắt giao thức) | 19/10/2026 |
| Dịch vụ trình duyệt: các đường điều khiển có khoá (`/ho-so/{id}/dieu-khien/gianh|nha`, `/dieu-huong`, `/dien`, `/bam`, `/cho`, `/tin-hieu`, `/cookie-truc-tiep`, `/chup-trang-thai`) qua máy khách Marionette thư viện chuẩn (`dich-vu/trinh-duyet/marionette.py`); cổng Marionette chỉ loopback trong container; `TrinhDuyetThat` trong module `vnc-xa`; cầu nối lõi `app/khoi_phuc_phien.lay_trinh_duyet_that` | Có — kiểm với máy chủ giả (NV92); **chưa kiểm với Firefox thật** | 17/10/2026 |
| Nguồn module từ git: báo module mới/bản mới, cài, tự cập nhật có điều kiện, lần đầu thêm nguồn thì cập nhật module đang có | Có (chưa thử với GitHub thật) | 0.1.0-khung · 10–11/10/2026 |
| Cài module KHÔNG cần khoá API; khoá thêm/bớt từng cái trên web | Có | 0.1.0-khung · 11/10/2026 |
| Nạp lại module nóng; module từ xa (dịch vụ OpenAI trong mạng nhà); tab riêng của module ở `/m/<id>/` | Có | 0.1.0-khung · 10/10/2026 |
| «Tính năng đang có» `GET /api/tinh-nang`: tab/chế độ hiện theo `loai` + `cung_cap` + `muc` của module | Có | 0.1.0-khung · 11/10/2026 |
| Giao diện mới (lát A): Hệ thống → Module (lưới ô theo loại, bảng chi tiết gọn theo trang Tiện ích của demo: nút Cài / Cập nhật / Gỡ, «Cài vào sẽ tốn» cho module chưa cài, liên kết sang Bảo mật & người dùng cho module cần khoá), Cài xong vào thẳng Studio (trạng thái rỗng khi chưa có khoá), Hệ thống → AI (Tài khoản — nơi thêm/bớt khoá, Provider), Studio (chat stream, ảnh, video, Tạo mới, Lịch sử trò chuyện lưu trong trình duyệt) | Có — đo bằng Chrome thật trên lõi thật với module/Google/GitHub giả | 0.1.0-khung · 11/10/2026 |
| Combo (xếp thứ tự nhiều nguồn AI, lùi khi lỗi) | Đã có backend API (`/api/combo`) và điều phối ở lõi; tab giao diện ở Hệ thống → AI (NV221) | 0.1.0-khung · 13/10/2026 |
| «Địa chỉ truy cập công khai» (`GET`/`PUT /api/dia-chi`, `GET /api/ket-noi`, proxy ngược) | Có | 0.1.0-khung · 12/10/2026 |
| Khoá khách có phạm vi, sổ thao tác quản trị, Bảo mật & người dùng | Có | 0.1.0-khung · 12/10/2026 |
| Sao lưu và khôi phục cấu hình (`POST /api/sao-luu`, `POST /api/khoi-phuc`, mã hoá AES-256-GCM, giữ khoá khách) | Có | 0.2.0 · 13/10/2026 |
| Checklist yêu cầu đầy đủ và tự cài gói Python, bỏ trần dung lượng tải module | Chưa có (giai đoạn sau) | — |
| Tác phẩm, Nhà, Đời sống, giọng nói, MCP, nhật ký trên web | Chưa có (chờ module thật đứng sau) | — |
| Gemini: nhúng (embeddings), video bằng Gemini Omni | Chưa có | — |
| Chữ ký số cho module | Chưa có (chỉ kiểm chữ ký commit của GitHub, tuỳ chọn) | — |
| Kho danh tính + API danh tính (`GET`/`POST /api/danh-tinh`, `GET`/`DELETE /api/danh-tinh/{id}`, `POST …/{id}/gan|go`): một email một lần, gắn nhiều provider, xoá bị chặn khi còn tài khoản trỏ tới, kho mã hoá AES-256-GCM quyền 0600 | Có — kiểm với máy chủ giả (NV67 nhóm 1, việc 1–2); giao diện: mục «Danh tính» ở Hệ thống → AI (NV179) | 17/10/2026 |
| Sao lưu gồm danh tính: `bi_mat/danh_tinh.json` có bộ kiểm riêng (id đúng khuôn `dt-<16hex>`, email đúng khuôn, không trùng id/email; sai → `400` `sao_luu_khong_hop_le` nêu tên tệp, không ghi đè); bản không mật khẩu không chứa bí mật | Có — kiểm với máy chủ giả (NV67 nhóm 5, việc 11) | 17/10/2026 |
| Công cụ khôi phục quản trị dòng lệnh (`python3 -m app.khoi_phuc_quan_tri dat-lai-mat-khau|tat-2fa`): đặt lại mật khẩu/tắt 2FA trên máy chủ, không đường web tương đương, ghi nhật ký `quan_tri` mỗi lần dùng | Có — kiểm với thư mục dữ liệu tạm (NV67 nhóm 5, việc 13) | 17/10/2026 |
| API dán hàng loạt + tiến độ đăng nhập lần lượt (`POST /api/tai-khoan/dan-hang-loat`, `POST /api/tai-khoan/dang-nhap-hang-loat/bat-dau`, `GET …/trang-thai`, `POST …/dung`): tách dòng không lộ mật khẩu, một lượt chạy một lúc (lượt thứ hai → `409`), module chưa hỗ trợ thì dòng `bo_qua` (không phải lỗi), chạy tiếp bằng `bo_qua_email` | Có — kiểm với module giả (NV67 nhóm 3, việc 7); **chưa có giao diện** | 17/10/2026 |
| `zalo-bot` — kênh Zalo Bot hai chiều (chuẩn `kenh_ra` + nhận tin qua webhook của lõi, chuẩn `tin_vao` NV117): gửi ra mỗi đích khai rõ `id → bot → chat_id` (không «bot mặc định»), tin dài tách ở ranh giới dòng tối đa 5 tin, token trong URL → chặn log URL, mã lỗi ngắn không lộ `description` thô; nhận vào phiên dịch payload Zalo (`result.message`) → tin chuẩn, nhiều bot chung một URL webhook nên ánh xạ `chat.id` → đích đã khai, chat lạ bị bỏ (đếm `bo_qua_chat_la`) | Có — kiểm với Zalo giả cục bộ (NV114 chiều gửi, NV117 chiều nhận); **chưa kiểm với Zalo thật** | 19/10/2026 |
| Module `mikrotik-routeros` (kiểm soát mạng LAN từ router MikroTik, mặc định chỉ đọc) | Có (0.4.0) — đọc DHCP lease + bảng host, cổng mạng, tài nguyên router, WireGuard, Kid Control qua RouterOS API (TLS 8729); tự động dọn máy vắng; máy chủ Rust thêm chẩn đoán rớt mạng và điều khiển (duyệt máy lạ, nhóm máy, chặn, giới hạn tốc độ, VPN, đưa DNS về máy của nhà); kiểm với RouterOS giả và RouterOS 7.20.5 chạy ảo; **chưa kiểm với router thật** | 24/12/2026 |
| Module `adguard` (AdGuard Home trong LAN: thống kê DNS chặn quảng cáo + bật/tắt bảo vệ, NV278) | Có (0.1.0) — tổng truy vấn, số bị chặn, tỉ lệ chặn, thời gian xử lý trung bình, số bộ lọc đang bật, top miền bị chặn, top máy khách qua `/control/stats`; hành động `bao_ve` duy nhất là `nguy_hiem` theo cấu trúc, qua phê duyệt của lõi; chỉ IP riêng LAN, ghim IP chống DNS rebinding; không trả nguyên nhật ký truy vấn; kiểm với máy chủ AdGuard giả + test leo thang quyền ở tầng lõi; **chưa kiểm với AdGuard thật** | 02/11/2026 |
| Module `khoa-cua` (khoá cửa Tuya qua Open API — thiết bị nhà, chuẩn C1): trạng thái khoá + nhật ký mở/đóng + học tên người từ mã mở; mở khoá LUÔN `nguy_hiem` theo cấu trúc, quản trị phải qua cửa sổ xác nhận lại (mã dùng một lần, hết hạn 120 giây), mọi lần mở ghi nhật ký bất biến, điều khiển mặc định TẮT | Có — kiểm với khoá giả + MockTransport (NV169); **chưa kiểm với khoá cửa thật** | 20/10/2026 |
| Module `home-assistant` (Home Assistant, thiết bị nhà — chuẩn C1): đọc `GET /api/states`, điều khiển `POST /api/services/<miền>/<dịch vụ>` theo bảng ánh xạ nội bộ, khu vực qua `POST /api/template` theo lô; địa chỉ kiểm bằng `app/tu_xa.py` + ghim IP chống DNS rebinding; rủi ro theo cấu trúc miền (lock/alarm/water_heater/valve/cover-garage → `nguy_hiem`); miền chạy mã tuỳ ý không bao giờ điều khiển được | Có — kiểm với máy chủ HA giả (NV118); **chưa kiểm với Home Assistant thật** | 18/10/2026 |
| Module `doc-ma-hop-thu` (Đọc mã xác minh từ Gmail, chuẩn `ma_xac_minh`) | Có — đọc CHỈ ĐỌC qua IMAP `imap.gmail.com:993` SSL (EXAMINE + `BODY.PEEK[]` một phần 256KB, tối đa 20 thư mới nhất); khớp miền theo ranh giới nhãn (`evilopenai.com` không khớp `openai.com`), regex mã độc lập trong `do_dai`, hỏi vòng ~3s tới `cho_giay` (kẹp 5..180); máy chủ cố định không cấu hình được (chống SSRF, ghi đè chỉ cho test qua biến môi trường + loopback); mật khẩu ứng dụng không vào log/ngoại lệ/phản hồi; cấu hình theo khuôn danh-sách-bí-mật + cặp theo thứ tự như zalo-bot; kiểm với máy chủ IMAP giả; **chưa kiểm với Gmail thật** | 18/10/2026 |
| Module `doc-viettat` (Chuẩn hoá chữ để đọc tiếng Việt chuẩn OpenAI / TTS, chuẩn C2 `thiet_bi`) | Có — chuẩn hoá văn bản tiếng Việt sang dạng đọc cho TTS: số, đơn vị tập đóng SI, viết tắt (1 nghĩa CC0, mơ hồ, lạ), công thức hoá học (118 nguyên tố, điện tích, phản ứng), phân biệt tên người/ngữ cảnh thường, tiêu đề in hoa, URL/email, hậu xử lý Markdown/LaTeX/emoji; trần 20.000 ký tự, chống ReDoS; thuần Python, không mạng | 18/10/2026 |
| Module `van-phong` (Văn phòng: OfficeCLI + OCR + dựng Word/Excel — NV156 gộp NV138 + NV132, id cũ `vanphong` đã gỡ) + dịch vụ `dich-vu/van-phong-office` | Có — công cụ `office_*` (đọc: view/get/query/validate/dump/help rủi ro `doc`; sửa: create/set/add/remove/move/swap/merge/save/import/batch rủi ro `ghi`), mặc định TẮT; dịch vụ HTTP nội bộ gọi OfficeCLI v1.0.140 trong hộp cát (tập lệnh đóng 19 lệnh, `mcp` bị chặn trước khi gọi, hết giờ 60/180 s, đầu ra ≤ 80.000 ký tự, tải lên ≤ 25 MB kiểm magic zip OOXML, tên tệp hệ thống sinh); khoá Bearer chặn khỏi log; địa chỉ dịch vụ kiểm SSRF bằng `app/tu_xa.py`; kiểm với nhị phân giả + kiểm tĩnh Dockerfile; **chưa kiểm với OfficeCLI thật** (chưa dựng ảnh Docker thật). Thêm từ NV132: OCR ảnh bằng model thị giác (prompt theo nguyên tắc + kiểm lặp vòng `ocr_rules` + dọn rào `bo_rao_markdown` của c2a @ d879b03), `pdf_thanh_anh` chỉ nhận ảnh từng trang đã tách (gộp có mốc `<<<TRANG n>>>`), dựng .docx/.xlsx bằng zipfile (ô `inlineStr` + thoát `= + - @` chống chèn công thức), `kiem_tai_lieu` chặn zip bomb/zip-slip/XXE/trần (port `doc_guard.py` @ d879b03, thêm quét `<!ENTITY`); **chưa kiểm với model thật / Word-Excel thật** | 20/10/2026 |
| Module `tuya` (Thiết bị Tuya chuẩn C1, đám mây + LAN, NV157) | Có — port từ c2a: ký HMAC-SHA256 chép nguyên công thức (đo bằng mock kiểm chữ ký thật), danh sách phân trang `last_row_key`, local_key qua Open API; LAN giao thức 6668 tự viết (khung 55AA + AES-128-ECB đo vector NIST + CRC32), chỉ IP riêng khai tường minh, lỗi giải mã báo «local_key đã đổi»; điều khiển mặc định TẮT, ngành khoá/bếp/bình nóng lạnh theo cấu trúc KHÔNG có hành động ghi; kiểm bằng máy chủ Tuya giả + thiết bị LAN giả loopback, đột biến trên bản sao; **chưa kiểm với thiết bị Tuya thật**, dò quảng bá UDP chỉ kiểm tầng phân tích (sandbox chặn UDP) | 20/10/2026 |
| Module `tien-ich-doi-song` (Tiện ích đời sống, chuẩn C2 `thiet_bi`, NV165) | Có — bản tin tóm tắt theo nguồn/mốc giờ (chống trùng, mỗi mốc 1 lần/ngày), chỉ đường và tra địa điểm qua Nominatim/OpenStreetMap + OSRM (không khoá; đường cào Google không chính thức của c2a KHÔNG port), vùng khoảng cách tự học từ dữ liệu thu thập (chưa học đủ thì luôn báo có mặt), kiểm tra/chia lô dấu câu lời thoại; địa chỉ không vào log, tắt được gọi mạng (`bat_tim_duong`); kiểm với dịch vụ GIẢ; **chưa kiểm Nominatim/OSRM thật**; KHÔNG port lớp gửi Zalo/Telegram và `trong_xe` (phụ thuộc camera) | 20/10/2026 |
| Module `tro-ly-giao-vien` (Trợ lý giáo viên, đợt 1 — chuẩn C2 `thiet_bi`) | Có — port thuần từ c2a: ra đề + chấm heuristic (không gọi mô hình), rubric theo môn/lớp, gợi ý bậc thang không đập đáp án, giáo án 6 pha, tiếng Anh theo cấp CEFR, xác định lớp từ năm sinh (chỉ dùng một lần, không lưu hồ sơ), mục lục từ markdown SGK (dữ liệu không tin); kho đề 0600 ghi nguyên tử cách ly theo danh tính (không IDOR), bài làm học sinh không log, trần 100 đề/danh tính; kiểm với dịch vụ giả. **Đợt 2 (20/10/2026):** chấm tự luận bằng model của lõi qua loopback (barem giáo viên tự khai, điểm model là ĐỀ XUẤT cho giáo viên xác nhận; bài làm rào như dữ liệu không tin trong prompt, điểm tổng tự cộng từ barem; kết quả chấm 0600 theo danh tính, không chứa bài làm) — kiểm với model GIẢ trên test | 20/10/2026 |
| Module `tro-ly` (Trợ lý trả lời tin nhắn) | Có trên máy chủ bản Rust — trả lời tin nhắn riêng bằng AI, dùng thiết bị và công cụ của mọi module đang chạy, nhớ và học theo từng người, việc nguy hiểm luôn chờ duyệt; đã thử với AI thật (Claude) và một ngôi nhà giả 296 thiết bị. Lõi Python chỉ có các khối dựng prompt, chọn công cụ (NV136), chưa có vòng hỏi AI | 24/12/2026 |
| Module `youtube` (Máy phát YouTube/Zing chạy thẳng trong web2api, NV277) + khả năng lõi `/m/<id>/api/...` | Có — đường integration `/m/youtube/api/integration/*` (Bearer bằng khoá khách phạm vi module, thiếu → 401, khoá sai phạm vi → 403) + đường luồng mở bằng vé ký `app/url_ky` hạn 3600 giây; rơ-le nối lại tối đa 5 lần từ đúng byte, dừng là dừng hẳn; YouTube/Facebook giải bằng yt-dlp; Zing có tìm kiếm, nhập playlist và giải luồng qua API web có ký; kiểm bằng nguồn giả cục bộ; **chưa kiểm YouTube/Facebook/Zing, loa hay HA thật; chưa đo RSS/kích thước ảnh** | 02/11/2026 |
| Module `lich-ics` (Đọc lịch ICS, chỉ đọc — chuẩn C2 `thiet_bi`) | Có — đọc nhiều lịch qua link ICS bí mật (Google/Outlook/Nextcloud), công cụ `lich_ics.lich` rủi ro `doc` (sự kiện sắp tới + kiểm tra lịch, gắn `nguon_ngoai`); tôn trọng TZID/DST, RRULE có trần 500 mốc, trần tệp 2 MiB/5000 sự kiện; URL bí mật không vào log (bộ lọc mẫu NV116), tải qua kiểm SSRF của lõi kể cả chuyển hướng; kiểm với máy chủ ICS giả; **chưa kiểm với lịch thật** | 20/10/2026 |
| Module `mcp-ngoai` (MCP ngoài — công cụ của máy chủ MCP bên thứ ba, chuẩn C2 `thiet_bi`) | Có trên máy chủ bản Rust — mỗi công cụ của máy chủ MCP ngoài thành một thực thể `cong_cu` rủi ro `ghi` trong sổ thiết bị: thực thể mới chờ xác nhận, băm định nghĩa nguyên bản cộng địa chỉ máy chủ nằm trong `tinh_nang` nên đổi một trong hai là duyệt lại; bỏ qua `readOnlyHint`; địa chỉ qua bộ kiểm SSRF (https, không chuyển hướng, ghim IP); đọc cả JSON lẫn SSE, dừng ở đúng câu trả lời; `tools/call` không tự gửi lại; kết quả gắn `nguon_ngoai`. **Mới kiểm với máy chủ MCP giả**, chưa đo với máy chủ thật | 26/12/2026 |
| Module `tra-cuu` (tìm web, đọc trang, thời tiết, tin tức, chuẩn C2 `thiet_bi`) | Có trên máy chủ bản Rust — các thực thể `cong_cu` chỉ đọc, dùng ngay không đợi xác nhận; kết quả gắn `nguon_ngoai`; trang web qua bộ kiểm SSRF ở mỗi chặng chuyển hướng; thời tiết Open-Meteo không cần khoá; bản tin của cơ quan khí tượng; tin từ RSS. **Mới kiểm với máy giả**, chưa đo trên bản chạy thật | 26/12/2026 |
| Module `chitieu` (Sổ chi tiêu theo hũ JARS, NV160) | Có — ghi/xem chi tiêu theo kỳ, tự bù hũ vượt theo thứ tự, cổng xác nhận khi vượt tổng ngân sách, cảnh báo ngưỡng, tạm ứng công ty; mỗi danh tính đăng nhập một sổ riêng; port từ c2a; **chưa kiểm với dữ liệu thật** | 20/10/2026 |
| Module `rclone` (Cầu nối lưu trữ đám mây qua rclone) + dịch vụ `dich-vu/rclone` | Có — liệt kê/đọc/tải về (`liet_ke`, `doc_chu`, `tai_ve`, rủi ro `doc`, mặc định) và tải lên/xoá/chuyển tệp (`gui_len`, `chuyen_tep` rủi ro `ghi`; `xoa` rủi ro `nguy_hiem`) — hành động GHI mặc định TẮT (bật bằng `ghi_bat`), tắt thì báo `chua_bat_ghi` và không gọi mạng; cấu hình rclone ở dịch vụ (0600, API chỉ trả bản đã che), khoá Bearer dịch vụ ≥ 24 ký tự; dịch vụ HTTP nội bộ gọi rclone v1.75.2 trong hộp cát (tập lệnh đóng 16 op, đường cục bộ `resolve()` dưới thư mục làm việc, không bao giờ qua shell, hết giờ 30/600 s, tải lên/xuống ≤ 25 MB, tên tệp hệ thống sinh); địa chỉ dịch vụ kiểm SSRF; kiểm với nhị phân rclone giả + kiểm tĩnh Dockerfile; **chưa kiểm với dịch vụ đám mây thật** (chưa dựng ảnh Docker thật) | 20/10/2026 |
| Module `hoa-don` (Đối chiếu hoá đơn điện tử với danh mục, NV162) | Có — hai công cụ rủi ro `doc`: `doc_hoa_don` và `doi_chieu_hoa_don`; đọc XML TT78 (tìm thẻ theo tên ở mọi tầng) + văn bản Markdown đã trích từ PDF (điểm nối module `van-phong` NV156), danh mục từ mảng dòng đã đọc hoặc .xlsx base64 đọc bằng zipfile (trần giải nén chống zip bomb, công thức không thực thi); XML chống nổ thực thể (từ chối DOCTYPE/ENTITY, trần kích thước/độ sâu); số tiền là Decimal; port từ c2a `services/hoa_don.py` (d879b03); kiểm với hoá đơn giả đúng khuôn TT78; **chưa kiểm với hoá đơn thật của nhà phát hành** | 20/10/2026 |
| Module `dich` (Dịch văn bản + từ điển thuật ngữ qua model của lõi, chuẩn C2/C4 `thiet_bi`) | Có — dịch qua `/v1/chat/completions` loopback bằng khoá khách phạm vi hẹp (chống SSRF: chỉ loopback), prompt hệ thống cố định chống tiêm lệnh, cắt code/URL/markdown/thuật ngữ khỏi phần gửi model, chia đoạn kiểm tra độ phủ; từ điển tra cả các nghĩa (lemmatize) + thuật ngữ người dùng lưu tệp 0600, nhập/xuất trần 20.000 mục; kiểm với model giả + máy chủ HTTP giả loopback; **chưa kiểm với model thật** | 20/10/2026 |
| Module `nhaptaikhoan` (Nhập tài khoản hàng loạt từ 9router/sub2api/CPA — CHỈ xem trước, chưa nối kho, NV164) | Có — hai thực thể tách rủi ro (NV164-SUA): `nhaptaikhoan.xem_truoc` (`doc`: `xem_truoc_tep`, `xem_truoc_may_chu`) và `nhaptaikhoan.ap_dung` (`nguy_hiem`), mọi hành động vẫn chỉ quản trị: `xem_truoc_tep` (tệp 9router `.json`/`.json.gz`: nhận diện `providerConnections` kể cả lồng `data`, trích token codex/cursor/openai `eyJ`, combo đầy đủ; trần base64 8000 ký tự do trần tham số 8 KB của lõi / bung gzip 10MiB), `xem_truoc_may_chu` (`sub2api`: JWT hoặc `x-api-key`, trang `/api/v1/admin/accounts` phân trang; `cpa`: chỉ liệt kê `/v0/management/auth-files`, không tải token), `ap_dung` luôn từ chối `chua_noi_kho_tai_khoan` (chờ kho lõi NV144/NV72); email/token chỉ hiện dạng che, không log/không vào lỗi; địa chỉ máy chủ qua `app/tu_xa.kiem_url_lan` + ghim IP đã kiểm (chống DNS rebinding); **chưa kiểm với sub2api/CPA thật** | 20/10/2026 |
| Module `facebook` (Facebook — đăng bài Trang qua Graph API, chuẩn C1) | Có — mỗi Trang một thực thể rủi ro `nguy_hiem`, quản trị xác nhận trước khi đăng (SEC-004f); bài chữ/link, ảnh, video; không đăng nhóm (Meta đã gỡ Groups API); kiểm với máy chủ Graph giả; **chưa kiểm với Facebook thật** | 20/10/2026 |
| Module `thuthach` (Nhận diện thử thách chống bot, chuẩn C2 `thiet_bi`) | Có — nhận diện reCAPTCHA v2/v3, Turnstile, chọn hình/quiz, CAPTCHA chữ, mã OTP, mã 2FA, BotGuard bằng cấu trúc rồi báo «cần người» + hướng dẫn noVNC — KHÔNG giải; thuần phân tích, không gọi mạng | 20/10/2026 |
| Module `nhin-nha` (Mắt nhà, chuẩn C2 `thiet_bi`, NV168) + dịch vụ `dich-vu/nhin-nha` | Có — client HTTP Bearer + chống SSRF (chỉ loopback/mạng nhà riêng, cấm metadata/IP công khai) tới dịch vụ ML phụ (YOLO26 + SCRFD/ArcFace, port c2a, model tải ngoài có kiểm sha256); 3 thực thể `nhin_nha.mat`/`so_mat`/`nhan_dien`; sổ khuôn mặt (IRIS, ngưỡng tự chỉnh theo dữ liệu nhà) mã hoá khi nghỉ/không thì 0600; embedding không vào log/phản hồi/suc_khoe; nhận diện mặc định TẮT (bật cần quản trị + ghi nhật ký); NV168-SUA: cổng sinh trắc chung cho mọi hành động sổ (trừ xoá), khoá bất đồng bộ cho vòng đọc-sửa-ghi, sự kiện không lưu vector + xoá người triệt để, mặt lạ có trần 50 cụm/hạn 30 ngày + xoá riêng, dịch vụ ML kiểm lại sha256 lúc nạp + trần điểm ảnh trước giải mã; kiểm với dịch vụ ML giả + kiểm tĩnh Dockerfile; **chưa kiểm với model ONNX thật** | 20/10/2026 |
| Module `maytram` (Máy trạm — điều khiển từ xa qua agent, hạng B, rủi ro cao, NV170): agent trên máy trạm tự kết nối RA, bắt tay HMAC hai chiều (khoá riêng 256 bit mỗi máy, chống phát lại nonce + cửa sổ thời gian), tập lệnh ĐÓNG (không chạy lệnh tuỳ ý — `exec`/`kill` của c2a KHÔNG port), mọi thực thể `rui_ro_mac_dinh: nguy_hiem` qua phê duyệt của lõi, kết quả agent cắt trần + gắn `nguon_ngoai` | Có — kiểm với agent GIẢ trong tiến trình (bắt tay 2 chiều, phát lại, IDOR giữa hai phiên, MAC giả, allowlist hai lớp, thu hồi/xoay khoá); **chưa kiểm với máy trạm thật** (điểm gắn truyền tải trong lõi chưa có) | 20/10/2026 |
| Module `chay-ma` (Chạy mã Python trong container cách ly, NV171) + dịch vụ `dich-vu/chay-ma` | Có — mỗi lượt chạy là một container docker dùng-một-lần cách ly (`--network none`, rootfs chỉ đọc + tmpfs /tmp, `--user 65534:65534`, `--cap-drop ALL`, `no-new-privileges`, `--cpus 1 --memory 512m --pids-limit 64`, `--pull never`, bind-mount duy nhất thư mục tạm của lần chạy); môi trường container là whitelist tối thiểu — bí mật của lõi không lọt vào; soi tĩnh chỉ là GỢI Ý SỚM (dấu hiệu chuỗi, lách được — KHÔNG phải ranh giới an toàn; NV171-SUA C3), ranh giới thật là container; bootstrap rlimit + `timeout` giờ tường trong container; `--log-driver none`; mọi đường thoát đều `docker kill` + `docker rm -f` theo tên (không container mồ côi, C2); thư mục lần chạy chown uid 65534 (C4); đầu ra cắt ở trần, tệp ra không đi theo symlink. Hành động `chay_python` rủi ro `nguy_hiem` (lõi bắt phê duyệt), `kiem_tinh` chỉ soi tĩnh; tắt mặc định, bật cần khoá dịch vụ riêng; kiểm với docker GIẢ + kiểm tĩnh Dockerfile + bootstrap rlimit chạy thật; **chưa kiểm với Docker thật** (chưa dựng ảnh thật, chưa kiểm các kịch bản thoát hộp cát) | 20/10/2026 |
| Module `zalo-ca-nhan` (Zalo cá nhân qua dịch vụ phụ Node) + dịch vụ `dich-vu/zalo-ca-nhan` | Có — kênh hai chiều bằng tài khoản CÁ NHÂN: gửi ra chuẩn `kenh_ra` (văn bản + tệp, qua dịch vụ `POST /gui-tin`), nhận vào qua `hoi_vong` (chu kỳ 5 s, lọc `danh_sach_cho_phep` mặc định rỗng = không nhận ai); dịch vụ Node dùng zca-js 2.1.2 (API **không chính thức** — **có thể bị khoá tài khoản**), nghe loopback, Bearer ≥24 ký tự fail-fast, trang QR một lần + CSP, chứng chỉ Zalo 0600, hạn tốc độ gửi; module mặc định TẮT, khoá không vào log, kiểm với dịch vụ/adapter GIẢ; **chưa kiểm với Zalo thật** | 20/10/2026 |
| Module `zalo-ca-nhan` (Zalo cá nhân qua dịch vụ phụ Node) + dịch vụ `dich-vu/zalo-ca-nhan` | Có — kênh hai chiều bằng tài khoản CÁ NHÂN: gửi ra chuẩn `kenh_ra` (văn bản + tệp, qua dịch vụ `POST /gui-tin`), nhận vào qua `hoi_vong` (chu kỳ 5 s, lọc `danh_sach_cho_phep` mặc định rỗng = không nhận ai); dịch vụ Node dùng zca-js 2.1.2 (API **không chính thức** — **có thể bị khoá tài khoản**), trong container nghe 0.0.0.0 nhưng cổng chỉ publish về 127.0.0.1 của máy chủ, Bearer ≥24 ký tự fail-fast, trang QR một lần + CSP, chứng chỉ Zalo 0600, hạn tốc độ gửi giữ chỗ nguyên tử; module mặc định TẮT, khoá không vào log, kiểm với dịch vụ/adapter GIẢ; **chưa kiểm với Zalo thật** | 20/10/2026 |
| Module `cameranha` (Camera nhà — go2rtc/RTSP, loa/bộ đàm, NV167; sửa bảo mật NV173B) + dịch vụ `dich-vu/camera` | Có — thực thể C1 đọc `cam.<tên>` (chụp, chụp cho AI, cảnh báo chuyển động qua webhook Frigate), `cam.phat_<tên>` ở mức nguy_hiem chỉ khi bật loa (mặc định TẮT, xác nhận từng lần); URL luồng là bí mật, không vào log; địa chỉ camera chỉ mạng riêng + ghim IP; dịch vụ phụ chỉ nhận cam_id của bảng đã đăng ký; phát bị trần thời lượng/giãn cách ở hai lớp; giao thức kênh nói chép từ c2a (NetSDK 37777, HTTP 8086, HCNetSDK); kiểm với go2rtc giả + dịch vụ phụ thật trên loopback; **chưa kiểm với camera thật**, dịch vụ chưa dựng ảnh Docker | 20/10/2026 |
| Module `register` (Đăng ký tài khoản có người trong vòng lặp, NV174) | Có — chuẩn `thiet_bi` hai thực thể: `dang_ky.luot` (nguy hiểm: bắt đầu/đợi mã/ghi nhận người xử lý/xác nhận hoàn tất/huỷ) và `dang_ky.trang_thai` (đọc); mặc định TẮT; mỗi lần MỘT tài khoản, trần lượt/ngày (mặc định 1, cứng 5); tải trang đăng ký qua bộ kiểm URL không tin của lõi (ghim IP chống tái gắn DNS) và NHẬN DIỆN CẤU TRÚC: form sẵn sàng/thử thách chống bot (iframe/script của nhà cung cấp widget + `data-sitekey`)/xác minh điện thoại/mã một lần/trang lạ; gặp thử thách, xác minh điện thoại hay trang lạ → DỪNG «can_nguoi» không đi tiếp, người thật xử lý trên trình duyệt từ xa (noVNC) — module TUYỆT ĐỐI không giải/vượt thử thách, không tự điền biểu mẫu; hộp thư tạm Inbucket tự host (đường API qua bộ kiểm URL LAN của lõi), mật khẩu sinh bằng `secrets`, bí mật lưu kho bí mật của lõi 0600, chỉ hiện MỘT lần, không vào log/trạng thái/sức khoẻ; **chưa kiểm với nhà cung cấp thật và noVNC thật** (test bằng trang và hộp thư GIẢ) | 20/10/2026 |
| Module `mqtt` (Thiết bị nhà qua MQTT, không cần Home Assistant — chuẩn C1, NV151, port từ c2a): khám phá phổ quát bằng `+` nhiều độ sâu (**không bao giờ** đăng ký `#`, giữ nguyên bài học EMQX), đọc bản tự khai báo Home Assistant discovery (Zigbee2MQTT/Tasmota) + nhận dạng Frigate; GHI (publish lệnh) mặc định TẮT tới khi bật ô «Cho phép điều khiển»; loại nguy_hiem (lock/alarm_control_panel/water_heater/valve/siren — phân loại bằng **cấu trúc** component, không bằng chữ trong tên) **không bao giờ** điều khiển được; chủ đề đích chỉ từ bản khai đã nạp; địa chỉ kiểm SSRF bằng `app/tu_xa.py` (cho LAN, chặn loopback/link-local/metadata); mật khẩu kiểu `bi_mat` (kho 0600, bọc `_BiMat` chống lộ qua `repr`); dữ liệu MQTT không tin (payload > 64 KiB bỏ, giá trị cắt 4096 ký tự, tối đa 5000 chủ đề); mất kết nối ≠ 0 thiết bị | Có — kiểm với máy chủ MQTT giả cục bộ (49 test NV151); **chưa kiểm với máy chủ MQTT thật**; cần `paho-mqtt==2.1.0` trong container (khai `yeu_cau_goi`, không trong requirements của lõi) | 19/10/2026 |
| Module `may-dang-nhap` (Client Đăng nhập tự động qua container phụ may-dang-nhap) + dịch vụ `dich-vu/may-dang-nhap` | Có — client HTTP mỏng gọi dịch vụ may-dang-nhap (cổng 8010, Bearer), kiểm SSRF, ghim IP chống DNS rebinding, trần stream 1 MiB, bảng hành động đóng, allowlist cấu trúc, cắt trần 80.000 ký tự, chuẩn `thiet_bi` cho AI; mật khẩu/2FA qua `BiMatTam` và xoá ngay; kiểm với dịch vụ may-dang-nhap thật cục bộ; **chưa kiểm với luồng đăng nhập nhà cung cấp bên ngoài thật** | 19/10/2026 |
| Module `anh-ai` (Tạo/sửa ảnh AI, NV192, port từ c2a): tạo qua `/v1/images/generations`, sửa/inpaint qua `/v1/images/edits` (model `anh_ai/<nhà>/<tên>`), 10 adapter (gemini, fal_ai, stability_ai, black_forest_labs, cloudflare_ai, huggingface, nvidia_nim_image, sdwebui, flow, custom OpenAI-compatible); hàng đợi tác vụ trong module (queued/running/done/failed, huỷ, dọn, phân tách theo chủ) — thực thể công cụ `anh_ai.hang_doi_anh`; xoay khoá 400/401/403/429; `base_url`/`solver_url` qua kiểm SSRF của lõi lúc cài; khoá kiểu `bi_mat` + bộ lọc log chặn mọi dòng Authorization Bearer; ảnh trả về là dữ liệu không tin (hàng rào chống bom giải nén, tên tệp uuid); không port phần gỡ dấu nước (`hoi-nv192-gemini-watermark.md` — khuyến nghị không làm) | Có — kiểm với nhà cung cấp GIẢ (39 test NV192, 8/8 đột biến bị giết, qua lõi thật bằng TestClient); **chưa kiểm với nhà cung cấp thật** | 21/10/2026 |

## 2. Kiến trúc

### Các thành phần và cách liên kết

```mermaid
flowchart LR
  subgraph KHACH["Phía người dùng"]
    APP["Ứng dụng nói chuẩn OpenAI<br/>openai SDK · Home Assistant · curl"]
    WEB["Trình duyệt<br/>Studio · Hệ thống → Module / AI"]
  end
  subgraph LOI["Lõi web2api — phiên dịch viên (container)"]
    V1["/v1 chuẩn OpenAI<br/>định tuyến theo tiền tố model"]
    API["/api: modules · tinh-nang · nguon-git"]
    SO["Sổ module<br/>khám phá · nạp nóng · trạng thái liên kết"]
    NG["Nguồn git<br/>thăm dò · tải · kiểm băm"]
    KHO[("Thư mục dữ liệu /data<br/>admin_key · modules.json · bi_mat/ · modules/")]
  end
  subgraph MOD["Module — đặc thù nhà cung cấp"]
    M1["modules/&lt;id&gt;/<br/>manifest.json + module.py<br/>(bộ chuyển đổi riêng)"]
    TX["Module từ xa<br/>chỉ là một URL OpenAI"]
  end
  NCC["Nhà cung cấp AI<br/>dịch vụ đám mây · máy GPU trong LAN"]
  GH["GitHub<br/>kho chứa module"]

  APP -- "Bearer khoá quản trị" --> V1
  WEB -- "đọc/ghi qua API" --> API
  WEB -- "Studio gọi /v1" --> V1
  V1 --> SO
  API --> SO
  API --> NG
  NG -- "đọc ẩn danh" --> GH
  NG -- "cài vào modules/" --> KHO
  SO <--> KHO
  SO --> M1
  SO --> TX
  M1 -- "API riêng của nhà cung cấp" --> NCC
  TX -- "chuẩn OpenAI" --> NCC
```

- **Lõi** (`app/`) nói chuẩn OpenAI ở `/v1`, giữ sổ module và lưu cấu hình. Lõi cấp cho module một bộ công cụ dùng
  chung (`app/chuyen_tiep.py`: chuyển tiếp nguyên văn, stream từng dòng, xoay khoá, che khoá trong lỗi) — bộ công
  cụ nhận mọi điểm riêng (tên, gợi ý lỗi, lời giải thích khi khoá bị từ chối) làm **tham số do module truyền vào**.
- **Module** quyết mọi chi tiết của nhà cung cấp và tự khai mình là gì: loại (`loai`), khả năng (`cung_cap`), mục
  con (`muc`), trường cấu hình (`truong_cau_hinh`), tài nguyên cần (`tai_nguyen`).
- **Giao diện** (`web/`) chỉ đọc dữ liệu từ API (`/api/tinh-nang`, `/api/modules`, `/v1/models`…) và dựng màn
  hình theo đó.

### Một yêu cầu `/v1` đi qua các phần thế nào

```mermaid
sequenceDiagram
  participant A as Ứng dụng
  participant L as Lõi (/v1)
  participant S as Sổ module
  participant M as Module có tiền tố gemini
  participant P as Nhà cung cấp
  A->>L: POST /v1/chat/completions<br/>model gemini/gemini-2.5-flash, Bearer khoá quản trị
  L->>L: kiểm khoá quản trị
  L->>S: tiền tố gemini thuộc module nào, đã liên kết chưa?
  S-->>L: thể hiện của module gemini-api
  L->>M: chat(thân nguyên văn, stream)
  M->>P: gọi API của nhà cung cấp bằng khoá đã liên kết (xoay vòng)
  P-->>M: trả lời (stream từng khúc)
  M-->>L: (mã, header, nội dung) chuẩn OpenAI
  L-->>A: chuyển từng sự kiện SSE ngay khi đủ (dòng trống kết thúc)
```

Không thuộc module nào → `404 model_not_found`; module đã cài mà chưa liên kết → `404 module_not_configured`;
module không có khả năng được gọi (ví dụ không có `anh`, hay không có `chat` cho `/v1/chat/completions`) →
`501 capability_not_supported` — lõi xét phương thức CÓ THẬT trên module, không xét lời khai `cung_cap`.

Lõi giữ đúng giao thức cho khách ở `/v1/chat/completions` (không đổi gì khác của phản hồi module):

- **`finish_reason` khi có `tool_calls`**: choice có `tool_calls` mà kết thúc bằng `"stop"` → lõi đổi thành
  `"tool_calls"` (SDK OpenAI, LangChain, n8n bỏ qua lời gọi hàm khi thấy `stop`). Quyết bằng cấu trúc JSON, nhớ
  theo `index` của từng choice. `"length"` và `"content_filter"` **giữ nguyên**: lời gọi hàm bị cắt vì hết token có
  tham số JSON đứt, gắn `tool_calls` là báo sai rằng nó hoàn chỉnh. Thân không stream là trọn một lượt nên
  `finish_reason` thiếu/null cũng được đổi; trong stream null nghĩa là chưa xong nên không đụng. Khúc không phải JSON
  đúng dạng (kể cả `index` không phải số nguyên) đi nguyên văn.
- **Giữ kết nối SSE**: stream im lặng quá `WEB2API_SSE_GIU_GIAY` giây (mặc định 15; giá trị không phải số dương thì
  về mặc định) → lõi gửi dòng chú thích `: keep-alive` (không phải `data:`), để proxy (Cloudflare, Nginx) không cắt
  khi model suy luận lâu. Lõi tự đệm theo **ranh giới sự kiện SSE** (dòng trống), không dựa cách module chia khúc:
  chỉ chuẩn hoá và phát sự kiện trọn vẹn, mỗi sự kiện phát ngay khi đủ; keep-alive chỉ chen giữa hai sự kiện; phần
  dở dang lúc hết luồng phát nguyên văn. Bộ đệm có trần `WEB2API_SSE_DEM_TOI_DA_KB` (mặc định 1024 KiB = 1 MiB):
  nếu vượt trần mà chưa gặp ranh giới sự kiện thì phát nguyên văn để chống cạn bộ nhớ và ghi đúng một cảnh báo.
  Khách ngắt (hoặc luồng bị đóng giữa chừng) → lõi huỷ việc đang chờ và đóng
  (`aclose`) luồng của module, để luồng ngược dòng không chạy tiếp giữ kết nối và token.
- **Trần phản hồi ngược dòng đọc vào RAM**: mọi phản hồi từ dịch vụ xa (nhà cung cấp AI, module từ xa do quản trị
  khai URL, dịch vụ trình duyệt) khi đọc trọn vào RAM (chat không stream, gọi khả năng, kiểm khoá, lấy model, API
  quản trị trình duyệt) đều được đọc từng khúc qua luồng có trần dung lượng `WEB2API_PHAN_HOI_TOI_DA_MB` (mặc định 32 MB)
  và trần thời gian tổng `WEB2API_PHAN_HOI_TOI_DA_GIAY` (mặc định 300 giây). Vượt trần dung lượng ngắt ngay và trả
  `502 upstream_too_large` (chống OOM-kill container bị giới hạn RAM); quá giờ đọc ngắt và trả `504 upstream_timeout`. Các luồng
  phát (`LuongSSE`, `LuongNhiPhan`) dùng lớp có phương thức `aclose()` bảo đảm đóng phản hồi ngược dòng ngay cả khi
  chưa kịp nhận byte đầu.

Đường nhận tệp
(`/v1/audio/transcriptions`, `/v1/images/edits`, `/v1/videos` dạng multipart) đi cùng lối, thêm một bước ở lõi trước
khi hỏi sổ: đọc `multipart/form-data` thành `YeuCauDaPhan` (vượt trần → `413`, không phải multipart → `415`), lấy
`model` từ trường chữ để định tuyến.

### Combo: model ảo chạy nhiều bước, lùi theo mã HTTP

Combo là một tên (`ID_HOP_LE`) gắn với danh sách **bước** có thứ tự; mỗi bước chỉ là một model `<tiền tố>/<tên>` của
module đã cài (`bat: false` để tạm tắt). Lưu ở `<WEB2API_DATA>/combo.json` (0600, ghi nguyên tử), quản trị bằng
`/api/combo` (chỉ khoá quản trị). Trạng thái cầu chì, hạ bậc, dính tài khoản nằm trong bộ nhớ — khởi động lại là sạch.

**Gọi.** `model: "combo/<tên>"` hoặc tên trần `"<tên>"` (không «/») trên `POST /v1/chat/completions` (cả stream) và
`POST /v1/images/generations`; đường khác trả `501` (máy chủ Rust nhận thêm nói, nhúng, xếp hạng: `docs/RUST-MAY-CHU.md`). Thứ tự phân giải `model`: tiền tố thuộc một module (kể cả module
mang tiền tố `combo` — module được ưu tiên, combo khi ấy gọi bằng tên trần) → `combo/<tên>` → tên trần trùng tên combo.
Không tạo được combo trùng tiền tố module đang có, tên `combo`/`trang-thai`/`vi-tri`, hay lồng combo trong combo. Khoá khách
cần phạm vi của ĐƯỜNG đang gọi (`chat` cho chat, `anh` cho ảnh). Lượt gọi module thường không đọc `combo.json`.

**Chọn bước.** Mỗi bước được phân giải bằng ĐÚNG hàm của đường `/v1` thường (`_module_cho_model`): bước tắt, model đã
tắt ở Hệ thống → AI, module chưa liên kết hay không có phương thức của việc (`chat`/`anh`) bị loại TRƯỚC và không bao
giờ được gọi; không còn bước hợp lệ → `503 no_available_routes` (JSON chuẩn, kèm mã lý do từng bước). Thứ tự thử trên
các bước hợp lệ: bước dính (nếu còn tốt) → bước tốt → bước đang bị hạ bậc → bước có cầu chì đang chặn — mỗi nhóm giữ
thứ tự gốc, nên hết hạn hạ bậc/nghỉ là bước về CHỖ CŨ. «Không bao giờ chặn lựa chọn cuối»: bước bị cầu chì chặn hay hạ
bậc vẫn được thử khi mọi bước khác hỏng; luật này KHÔNG vượt qua bước không hợp lệ.

**Lùi theo mã của bước** (một bộ phân loại `phan_loai` cho chat và ảnh, theo mã — không dò chữ):

| Bước trả | Combo làm |
|---|---|
| 2xx (stream: đã có khúc đầu) | Chốt bước, đóng cầu chì, ghi dính |
| 400 | **Phân xử**: thử bước hợp lệ kế. Bước so sánh trả 2xx → 400 thuộc (module, model) ấy: bước đó bị hạ bậc `WEB2API_COMBO_NGHI_GIAY` giây trong ĐÚNG nhóm việc đó (nhóm việc khác không bị phạt), trả kết quả 2xx. Bước so sánh cũng 400 → lỗi của yêu cầu: trả 400 của bước đầu NGUYÊN VĂN, không thử thêm, không ai bị hạ. Bước so sánh lỗi khác (5xx, 429…) → lùi bình thường; hết bước → trả 400 đầu |
| 404, 413, 501 | Bước không dùng được cho yêu cầu này: sang bước kế, không tính hỏng |
| 429 | Hạ bậc (module, model, việc) tới hết `Retry-After` (1–600 s, thiếu thì 60 s), sang bước kế |
| 401, 403 | Khoá hỏng (module đã tự xoay hết khoá): cầu chì (module, việc) mở NGAY, sang bước kế |
| 5xx, lỗi khi gọi / trước byte đầu | Tính một lỗi cầu chì (module, việc), sang bước kế |
| 4xx khác (422, 409…) | Lỗi của yêu cầu: trả ngay |

Hết bước: trả lỗi 400 đầu tiên nếu có, không thì lỗi của bước thử cuối; thân lỗi JSON giữ nguyên `type`/`code`, chỉ
`error.message` qua bộ che khoá. Mọi lỗi do chính combo sinh (503, 504, 502 của bước lỗi khi gọi) là JSON chuẩn OpenAI.

**Cầu chì** theo (module, nhóm việc): `dong` → `mo` sau `WEB2API_COMBO_NGUONG` lỗi liên tiếp (401/403 mở ngay) → hết
`WEB2API_COMBO_NGHI_GIAY` thì cho đúng MỘT lượt thăm dò (nửa mở; lượt thăm dò treo quá 30 s thì lượt khác được thăm dò
thay). Hỏi trạng thái để xếp thứ tự không chiếm lượt; lượt được chiếm ngay trước khi gọi và luôn được trả (kể cả khi bước
kết thúc bằng 400/404/413/429 hay khách ngắt).

**Stream.** Chỉ đổi bước TRƯỚC byte đầu. Sau byte đầu mà thượng nguồn hỏng: phát một sự kiện SSE
`{"error": {"code": "stream_interrupted", "type": "api_error"}}` rồi kết thúc (không nuốt), ghi một lỗi cầu chì.
Luồng thượng nguồn luôn được `aclose` trong `finally` (hết luồng, lỗi, khách ngắt, bước bị bỏ).

**Trần thời gian tổng** `WEB2API_COMBO_TOI_DA_GIAY`: tính cho các bước tới lúc có kết quả (stream: tới byte đầu); vượt →
`504 combo_timeout`. Bước đầu luôn được thử; luồng đã chảy không bị trần này cắt.

**Dính tài khoản.** Cùng hội thoại đi lại đúng bước đã trả lời trong `WEB2API_COMBO_DINH_GIAY` giây. Khoá dính là
sha256 của `user` (hoặc tiêu đề `x-user`) cắt 256 ký tự, không có thì của tin `user` đầu tiên cắt 2000 ký tự — độ dài
cố định, không giữ chuỗi thô; tối đa 2000 khoá (bỏ cũ nhất). Bước dính bị chặn/hạ bậc/không còn → bỏ dính.

**Combo code** (máy chủ Rust). Combo có thêm `nhom` thì chạy như một nhóm viết phần mềm, mỗi vị trí gán model riêng:

```mermaid
flowchart LR
  A[Lập kế hoạch] --> B[Viết] --> C[Kiểm] -->|đạt| D[Soát] -->|đạt| E[Trả lời]
  C -->|chưa đạt| B
  D -->|chưa đạt| B
  A -->|câu thường| E2[Viết trả lời thẳng]
```

```json
{"buoc": [{"model": "a/viet"}], "nhom": {"ke_hoach": ["b/nghi"], "kiem": ["c/kiem"], "soat": ["b/nghi"], "so_vong": 2}}
```

`buoc` là người viết (dự phòng, cầu chì, hạn mức như combo thường); danh sách trống là bỏ vị trí ấy; `so_vong` 0–3 là số lần được
sửa. `GET /api/combo/vi-tri` trả tên, lời giới thiệu và mũi tên của từng vị trí để giao diện vẽ. Người lập kế hoạch tự nhận ra câu
thường (chào hỏi, đặt tiêu đề) và cho người viết trả lời thẳng. Người kiểm và người soát là model khác người viết nếu có. Phán quyết
đọc không được thì tính là **chưa soát**, không tính là đạt. Tiêu đề `x-web2api-nhom` cho biết kết quả: `khong_can`, `dat`, `chua_dat`,
`chua_soat`; hai mã sau còn được nói ở cuối câu trả lời, trừ khi khách đặt `response_format`. Mọi vị trí dùng quyền của người gọi và
chung một hạn `WEB2API_COMBO_CODE_GIAY`.

Khách gửi kèm `tools` (Codex CLI, OpenCode, Home Assistant) thì yêu cầu đi thẳng tới người viết như combo thường. Module hỏi AI trong máy
chủ không tự chọn combo code; nêu đích danh thì cũng chỉ dùng người viết. Sửa combo code mà thân `PUT` thiếu `nhom` thì bị từ chối
(`400 group_required`), gửi `"nhom": null` để đổi thành combo thường.

**Tiêu đề phản hồi.** `x-web2api-route: <tiền tố>/<tên>` — model của bước đã thật sự trả lời (dán lại vào `model` là
gọi thẳng đúng bước đó); `x-web2api-combo: <tên>`; `x-web2api-module` mang tiền tố module THẬT. `/api/tinh-nang` có
`co_combo` (true khi có ít nhất một combo hợp lệ). `combo.json` sửa tay sai: mục hỏng bị bỏ và ghi cảnh báo, không
làm hỏng `/v1/models` hay đường gọi.

### Đường dùng theo tài khoản đã lưu trên `/v1/chat/completions` (NV271)

Khi khách gọi model thường (không combo) của một module có `nhom.id`, và kho «Tài khoản đã lưu» có tài khoản cùng nhóm,
lõi chạy lượt chat qua các **đường** của từng tài khoản (`app/duong_dung.py::chay_chat_theo_tai_khoan`): đường ưu tiên
trước (hằng `THU_TU_DUONG_UU_TIEN`: Codex trước, rồi web), hết hạn mức thì sang đường kế **của CHÍNH tài khoản đó**,
hết đường mới sang tài khoản kế. Không có tài khoản/đường phù hợp thì gọi module như trước, từng byte.

Hợp đồng module (chỉ module nào khai đủ mới được mời):

- manifest có `"duong": "<tên đường>"` (cùng bộ tên với `dung_cho` của kho) và `nhom.id` cùng nhóm tài khoản;
- `co_tai_khoan_email(email) -> bool` và `chat(body, stream, *, tai_khoan_email=None)`: khi có `tai_khoan_email`, chỉ dùng
  đúng tài khoản mang email đó (không xoay sang tài khoản khác); không dùng được thì trả mã 5xx;
- đường chỉ được mời khi `models()` của chính module đó có model trần khách gọi (không đổi model âm thầm) và khoá khách
  có phạm vi `chat` trên module đó.

Phân loại lỗi theo **mã HTTP và tiêu đề cấu trúc**, không đọc thân lỗi: `429` (+ `retry-after: <giây>` nếu có) → đường
`het_han_muc` tới mốc hồi; `401`/`403` trơn → `can_dang_nhap_lai`; `403` kèm `x-web2api-loi-loai: chan_bot` → lỗi môi
trường của lượt, không ghi trạng thái; `5xx` → sang đường kế, không ghi; mã khác → trả nguyên văn. Mọi đường hỏng thì trả
nguyên văn phản hồi lỗi cuối. Phản hồi thành công mang `x-web2api-duong-dung: <đường>`. Chỉ đổi đường trước byte đầu của
stream; combo giữ cơ chế riêng.

### Chuẩn tri thức (`tri_thuc`) và quy trình nối tầng

Chuẩn tri thức kết nối linh hoạt nhiều nguồn thông tin qua bốn sơ đồ tìm kiếm:

```mermaid
flowchart LR
  N1["Nguồn A<br/>tim_kiem"] --> GOP["Gộp kết quả<br/>(RRF k=60)"]
  N2["Nguồn B<br/>tim_kiem"] --> GOP
  GOP --> LOC["Lọc nhiều mặt<br/>(đơn/list/khoảng/khác)"]
  LOC --> CAY["Cây phân cấp<br/>(tiền tố/độ sâu/đếm nút)"]
  CAY --> CAT["Cắt danh sách<br/>(top n / độ dài đoạn)"]
```

- **Bốn sơ đồ tìm kiếm của lõi**:
  - **Phễu (`pheu`)**: Phễu mặc định gồm 5 tầng nối tiếp: `truy_hoi` (theo nguồn/công tắc) → `gop` (RRF k=60) → `loc` → `cay` → `cat`. Báo cáo `bao_cao` đo lường chi tiết mọi tầng (`ten, vao, ra, ms`, và `bo_qua` nếu có); dừng ngay khi gặp lỗi và báo đúng tầng; trần 8 tầng và trần thời gian `WEB2API_QUY_TRINH_GIAY`. Khách có thể gửi danh sách tầng tuỳ biến trong `pheu`.
    - **Hợp đồng toán tử phễu**: Phễu chỉ chấp nhận các toán tử dữ liệu thuần của lõi (`gop`, `loc`, `cay`, `cat`, `muc_luc`, `chi_muc`, `gop_ngu_canh`) và các khả năng module thuộc tập chuẩn tri thức đã quy định trong `HOP_DONG_KHA_NANG` (`tim_kiem`, `xep_hang`, `nhung`). Module được gọi phải khai báo khả năng đó trong `cung_cap` của manifest và không bị chuẩn lỗi. Mọi khả năng ngoài hợp đồng (như phương thức vòng đời `nap`, `cai`, `dung`, `suc_khoe` hay khả năng ngoài phễu `anh`, `noi`, `video_tao`) bị từ chối với mã 400 `unknown_capability` và không bao giờ được gọi.
    - **Cổng kiểm soát phạm vi từng tầng**: Mỗi tầng trong phễu phải qua cổng kiểm tra phạm vi tương ứng của chính khả năng đó từ danh tính người gọi (`danh_tinh` truyền tường minh qua tham số hàm, không dùng biến toàn cục). Khách thiếu phạm vi bị từ chối 403 `insufficient_scope`. Thiếu danh tính phạm vi bị từ chối (đóng khi lỗi).
    - **Bảo vệ tham số module**: `tham_so` do khách gửi chỉ truyền dữ liệu tìm kiếm/xếp hạng, không bao giờ ghi đè cấu hình đã nạp của module.
  - **Công tắc (`bat_tat`)**:
    - `bat_tat.nguon = {<id module>: bool}`: Lõi loại bỏ nguồn bị tắt (`false`) khỏi tầng truy hồi (kết hợp với danh sách chọn `nguon: [...]` nếu có); nguồn không tồn tại hoặc bị tắt ghi vào `bao_cao` là bỏ qua, không gây lỗi.
    - `bat_tat.so_do = {<mã sơ đồ>: bool}`: Lõi chuyển nguyên vào `yc` của module (mã mở, ví dụ `toan_van`, `ngu_nghia`); module khai báo trong manifest trường `so_do_tim_kiem: [mã...]` để `GET /api/tim-kiem/nguon` liệt kê vẽ công tắc; sơ đồ lạ module bỏ qua, phản hồi ghi `so_do_bo_qua` theo nguồn (không lỗi).
  - **Lọc nhiều mặt (`loc`)**: Hỗ trợ giá trị đơn (bằng), danh sách (thuộc một trong), khoảng `{tu, den}` cho số và chuỗi ISO ngày giờ, loại trừ `{khac: ...}`, và trường lồng bằng đường chấm (`truong.kenh`). Kiểu dữ liệu không khớp thì mục không qua lọc (không lỗi). Hỗ trợ đếm theo mặt: thân `mat: ["truong.kenh", ...]` → phản hồi `mat: {"truong.kenh": {"<giá trị>": số mục}}` tính trên kết quả trước khi cắt `so_luong`.
  - **Cây phân cấp (`cay`)**: Lọc `{truong, goc, do_sau?}` theo tiền tố đường dẫn phân cấp (phân tách «/») và độ sâu tính từ `goc`. Nếu `cay.dem: true` → phản hồi `cay_nut: [{duong, so_muc}]` các nút con trực tiếp dưới `goc` kèm số mục tính trước khi cắt `so_luong`.
- Các khả năng chuẩn: `nhung` (`POST /v1/embeddings`), `xep_hang` (`POST /v1/rerank`), và `tim_kiem` (`GET /api/tim-kiem/nguon`, `POST /api/tim-kiem`).
- Toán tử dữ liệu thuần: `gop` (RRF k=60), `loc` (lọc nhiều mặt), `cay` (tiền tố, độ sâu, duyệt cây), `cat` (top n), `gop_ngu_canh` (trần tổng ký tự đoạn văn bản).
- An toàn nội dung: kết quả luôn đánh dấu `nguon_ngoai: true`, đầu vào không tin cậy, không tự đưa vào chỉ thị hệ thống; kênh nhật ký `tri_thuc` không ghi nội dung tài liệu.
- **Giao diện**: khối «Tìm kiếm» ở trang `He-thong-Tich-hop.dc.html` (Hệ thống → Tích hợp & công cụ) liệt kê nguồn, ô tìm thử (kết quả hiện dạng chữ thuần như dữ liệu không tin được) và lấy cây mục lục (`POST /api/tim-kiem/muc-luc`, xác nhận hai bước).

### Cài → vào Studio → thêm khoá (không tải lại trang)

```mermaid
sequenceDiagram
  participant U as Người dùng (trình duyệt)
  participant G as Giao diện (khung.js)
  participant L as Lõi (/api)
  participant H as GitHub
  U->>G: mở địa chỉ gốc khi chưa cài gì
  G->>L: GET /api/tinh-nang
  L-->>G: không module nào → chỉ trang Hệ thống → Module
  U->>G: dán khoá quản trị, bấm «Cài» trên ô «Chưa cài» (hoặc trong bảng chi tiết)
  G->>L: POST /api/nguon-git/cai/ID
  L->>H: tải đúng commit đã báo, kiểm băm từng tệp
  L-->>G: đã cài (mã trên đĩa), chưa liên kết
  G->>L: GET /api/tinh-nang (tính lại điều kiện)
  L-->>G: kha_nang_da_cai có chat → Studio và Hệ thống → AI (Tài khoản «API 0», Provider rỗng) mở
  G-->>U: chuyển sang Studio, ô soạn bị khoá, một dòng «Chưa có khoá cho … — Thêm khoá»
  U->>G: bấm «Thêm khoá» → Hệ thống → AI → Tài khoản (biểu mẫu «Thêm API» của đúng module), dán khoá → «Thêm API»
  G->>L: POST /api/modules/ID/cai (thêm khoá dạng giu/them)
  L-->>G: ok + kết quả từng khoá (dạng che)
  G->>L: GET /api/tinh-nang (tính lại điều kiện)
  L-->>G: kha_nang_lien_ket có chat → dòng tài khoản, model ở Provider hiện ngay, Studio hết trạng thái rỗng
```

Module không ứng tab chính nào (ví dụ loại «mạng» chỉ khai `dinh_tuyen`) thì cài xong ở lại Hệ thống → Module, bảng
chi tiết mở ở bước kế tiếp.

### Cấu hình nào thuộc phần nào

| Cấu hình | Thuộc phần | Ở đâu | Ai đặt |
|---|---|---|---|
| Cổng, giới hạn RAM/CPU, volume, nhãn Watchtower | Triển khai | `docker-compose.yml`, `.env` | Người vận hành |
| `WEB2API_DATA`, `WEB2API_ADMIN_KEY`, `WEB2API_MAY_*`, `TZ` (múi giờ của nhà) | Lõi | Biến môi trường | Người vận hành |
| Khoá quản trị | Lõi | `/data/admin_key` (0600) hoặc `WEB2API_ADMIN_KEY` | Lõi tự sinh lần đầu |
| Nguồn git (`repo`, `nhanh`, `thu_muc`, `chu_ky_giay`, `tu_dong`, `yeu_cau_chu_ky`, `token`) | Lõi — nguồn git | `/data/nguon_git.json` (token ở `bi_mat/`), hoặc `WEB2API_GIT_*` khi chưa lưu | Quản trị (Hệ thống → Module → «＋ Thêm module» → Từ git) |
| Mã module | Module | `/data/modules/<id>/` | Cài từ git, hoặc chép tay |
| `loai`, `loai_ten`, `loai_thu_tu`, `cung_cap`, `muc`, `tab_web`, `tai_nguyen`, `yeu_cau_goi`, `truong_cau_hinh` | Module (lời khai) | `modules/<id>/manifest.json` | Người viết module |
| Giá trị thường của module (ví dụ `base_url`) | Module — lõi chỉ lưu hộ | `/data/modules.json` (`cau_hinh_cong_khai`) | Quản trị (form dựng từ `truong_cau_hinh`) |
| Bí mật của module (khoá API của nhà cung cấp) | Module — lõi chỉ lưu hộ | `/data/bi_mat/<id>.json` (0600), không API nào trả lại | Quản trị |
| Module từ xa (`id`, `tien_to`, `base_url`, `api_key`) | Lõi — module từ xa | `/data/tu_xa.json` (+ `bi_mat/`) | Quản trị |
| Bảng điều kiện hiện tab của khung (Module, AI, Tài khoản, Provider, Combo, Studio, chế độ Studio) | Giao diện | `DIEU_KIEN` trong `web/khung.js` | Người phát triển giao diện |
| Khoá quản trị để trang gọi API | Trình duyệt | `localStorage` (`web2api_khoa`) của trình duyệt đó | Người dùng dán trên trang |

## 3. Thành phần

### Lõi (`app/`)

| Tệp | Việc |
|---|---|
| `main.py` | Khởi động FastAPI, `GET /` (trang chọn trang đầu), `/health`, `/api/he-thong`, phục vụ `web/` |
| `tuyen.py` | Các đường `/v1`, `/api/modules`, `/api/tinh-nang`, `/api/nguon-git`, `/m/<id>/` |
| `kham_pha.py` | Khám phá module từ cấu trúc thư mục, kiểm mẫu manifest; **hợp đồng lớp `Module` ghi ở đầu tệp** |
| `so_module.py` | Sổ module: nạp nóng, cài/gỡ cấu hình, định tuyến theo tiền tố, tính «tính năng đang có» |
| `nguon_git.py` | Thăm dò GitHub, báo module mới/bản mới (kèm `loai`, `cung_cap`, dung lượng tải đo từ cây git), cài theo commit |
| `tu_xa.py` | Module từ xa (chỉ URL), chặn SSRF lúc đăng ký |
| `chuyen_tiep.py` | Bộ chuyển tiếp OpenAI dùng chung cho module; mọi điểm riêng của nhà cung cấp là tham số |
| `yeu_cau_da_phan.py` | Đọc `multipart/form-data` cho các đường `/v1` nhận tệp: trần tổng thân, đếm byte thật, dọn tệp tạm, dựng `YeuCauDaPhan` cho module |
| `phien.py` | Kho phiên tài khoản (`bi_mat/phien/` 0600), bộ quét kiểm phiên và làm mới định kỳ |
| `combo.py` | Điều phối định tuyến dự phòng nhiều nguồn/model (combo), cầu chì trạng thái đóng/mở/nửa mở, hạ bước cạn hạn mức, dính tài khoản session affinity, phát lại thân yêu cầu |
| `kho.py`, `xac_thuc.py`, `he_thong.py` | Lưu trữ trên đĩa (bí mật 0600), khoá quản trị, đọc tài nguyên máy |
| `tai_url_khong_tin.py` | Bộ tải URL không tin cậy (`attachment_url`, `image_url`): chặn toàn bộ IP riêng/LAN/loopback/CGNAT, ghim IP, chuyển hướng tối đa 3 chặng, cấm hạ scheme, trần byte và thời gian |
| `tep_an_toan.py` | Bộ kiểm tra tệp tải lên: kiểm tra kích thước header ảnh PNG/JPEG/GIF/WebP trước giải mã; kiểm tra archive ZIP chống zip-slip, symlink, bom nén |
| `url_ky.py` | URL ký cho media: HMAC-SHA256 phủ phương thức + đường dẫn chuẩn hoá + hạn dùng, giải đường dẫn an toàn `duong_tep_an_toan` |
| `tieu_de_bao_mat.py` | Tiêu đề bảo mật toàn cục và phục vụ tĩnh: tệp tĩnh luôn no-cache + ETag để nâng cấp không gây lệch phiên bản giao diện |
| `tai_khoan_hang_loat.py` | Tách dòng tài khoản hàng loạt + bộ chạy đăng nhập lần lượt (NV67 việc 5–6): hai khuôn dòng, hợp đồng đăng nhập chung cho module, giãn cách 30s, dừng khi hỏng 2 liên tiếp, xoá bí mật sau dùng |

```mermaid
flowchart TD
  NG["Người dùng đăng nhập tay<br/>(OTP / Captcha)"] -->|"Lưu phiên (luu)"| KHO[("Kho phiên lõi<br/>bi_mat/phien/ (0600)")]
  KHO -->|"Mở lấy lại (lay)"| MOD["Module dịch vụ"]
  QUET["Bộ quét định kỳ lõi<br/>(quet_mot_vong)"] -->|"phien_con_song / lam_moi_phien"| MOD
  QUET -->|"Phiên chết / Hết hạn"| BAO["Trạng thái can_dang_nhap<br/>GET /api/phien · Cảnh báo"]
  BAO -->|"Thông báo"| NG
```

### Dịch vụ an toàn dùng chung cho module

Ba dịch vụ bảo mật lõi dùng chung (chuẩn hoá theo [CHUAN-BAO-MAT-MODULE.md](CHUAN-BAO-MAT-MODULE.md) mục 3.6–3.8), module không tự chế:

#### 1. Bộ tải URL không tin (`app/tai_url_khong_tin.py`)

Tải an toàn các URL do người dùng, mô hình, hoặc bên ngoài cung cấp (`image_url`, `attachment_url`).
- **Hợp đồng**: `async def tai_url(url: str, *, tran_byte: int, tran_giay: float, cho_phep_host: set | list | Callable = None, tieu_de: dict = None) -> tuple[bytes, str]`
- **Bảo vệ**: Chặn toàn bộ loopback, link-local, private LAN, CGNAT, IPv6 ULA, 6to4/Teredo nhúng IP cấm; phân giải và ghim IP kết nối chống DNS rebinding; chuyển hướng tối đa 3 chặng có kiểm tra lại từng chặng; cấm hạ cấp `https` → `http`; không chuyển tiếp `Authorization`/`Cookie`; trần byte và trần thời gian tổng.
- **Ngoại lệ**: `LoiTaiUrl(ma, ly_do)` (không chứa thân phản hồi đích, không lộ nội dung).
- **Ví dụ**:
  ```python
  from app.tai_url_khong_tin import tai_url, LoiTaiUrl

  try:
      du_lieu, mime = await tai_url(
          "https://example.com/anh.png",
          tran_byte=10 * 1024 * 1024,  # trần 10 MB
          tran_giay=15.0,              # trần 15 giây
      )
  except LoiTaiUrl as e:
      log.warning("Tải URL thất bại: [%s] %s", e.ma, e.ly_do)
  ```

#### 2. Bộ kiểm tra tệp tải lên (`app/tep_an_toan.py`)

Kiểm tra an toàn dữ liệu nhị phân ảnh và tệp nén trước khi đưa vào xử lý sâu hoặc lưu trữ.
- **Hợp đồng ảnh**: `kiem_anh(du_lieu: bytes, *, canh_toi_da: int = 8192, diem_anh_toi_da: int = 40_000_000) -> dict`
  - Đọc header PNG/JPEG/GIF/WebP thuần Python; nhận dạng theo nội dung nhị phân (không tin phần mở rộng tệp); từ chối ngay khi kích thước vượt trần trước khi giải mã (chống bom điểm ảnh / OOM).
  - Trả về: `{"loai": str, "mime": str, "rong": int, "cao": int, "diem_anh": int}`.
- **Hợp đồng zip**: `kiem_zip(du_lieu: bytes, *, so_muc_toi_da: int = 2000, tong_giai_nen_toi_da: int = 200 * 1024 * 1024, ti_le_nen_toi_da: float = 150.0) -> dict`
  - Đọc mục lục bằng `zipfile` trong bộ nhớ, **không giải nén ra đĩa**; chặn zip-slip (`..`, đường dẫn tuyệt đối), symlink, bom nén theo tỉ lệ và tổng giải nén.
  - Trả về: `{"so_muc": int, "tong_giai_nen": int, "kich_thuoc_nen": int}`.
- **Ngoại lệ**: `LoiTep(ma, ly_do)`.
- **Ví dụ**:
  ```python
  from app.tep_an_toan import kiem_anh, kiem_zip, LoiTep

  try:
      thong_tin_anh = kiem_anh(raw_bytes, canh_toi_da=4096)
  except LoiTep as e:
      raise ValueError(f"Tệp không an toàn: [{e.ma}] {e.ly_do}")
  ```

#### 3. URL ký cho media (`app/url_ky.py`)

Cung cấp đường dẫn media có chữ ký HMAC-SHA256 chống đoán URL và IDOR.
- **Hợp đồng**:
  - `ky_url(duong: str, *, het_han_giay: int, phuong_thuc: str = "GET") -> str`: ký HMAC-SHA256 phủ phương thức + đường dẫn chuẩn hoá + hạn dùng Unix timestamp. Khoá HMAC 32 byte riêng tại `<DATA>/bi_mat/khoa_url_ky` (0600), không đưa khoá quản trị vào URL.
  - `kiem_chu_ky(phuong_thuc: str, duong: str, tham_so: dict | str = None) -> bool`: kiểm tra chữ ký hằng thời gian (`hmac.compare_digest`). Trả về `False` khi sai/hết hạn/đường dẫn khác mà không phân biệt lý do.
  - `duong_tep_an_toan(goc: Path | str, ten: str) -> Path`: giải quyết đường dẫn bằng `resolve()` rồi kiểm tra `is_relative_to(goc)`.
- **Ví dụ**:
  ```python
  from app.url_ky import ky_url, kiem_chu_ky, duong_tep_an_toan

  # Ký URL cho media tồn tại trong 1 giờ
  link = ky_url("/media/anh_chup.png", het_han_giay=3600)

  # Xác thực yêu cầu đến
  hop_le = kiem_chu_ky("GET", link)

  # Truy cập tệp trên đĩa an toàn
  duong_that = duong_tep_an_toan(thu_muc_media, "anh_chup.png")
  ```

#### 4. Tách dòng tài khoản hàng loạt + bộ chạy đăng nhập lần lượt (`app/tai_khoan_hang_loat.py`)

Thư viện lõi cho «dán hàng loạt» và «đăng nhập lần lượt» (NV67 nhóm 3, việc 5–6). Lõi KHÔNG chứa tên
nhà cung cấp; việc đăng nhập THẬT do từng module thực hiện qua hợp đồng chung. API/bảng tiến độ là việc 7.

- **Tách dòng** `tach_dong(van_ban) -> (danh_sach, loi, bo_trung)`:
  - Hai khuôn: `email|mật khẩu|TOTP` (TOTP có thể trống) và `email|cookie=…`; dòng chỉ có email
    nghĩa là «đăng nhập lại tài khoản đã lưu».
  - Dòng trống hoặc bắt đầu bằng `#` → bỏ qua; dòng sai khuôn → báo đúng số dòng (tính từ 1),
    các dòng đúng vẫn được nhận; email trùng (không phân biệt hoa/thường) → giữ lần đầu.
  - Email kiểm bằng biểu thức hẹp (chặn luôn ký tự HTML `<>&"'` ngay từ đầu vào → chống XSS khi hiển thị).
- **Hợp đồng đăng nhập chung**: module triển khai `async dang_nhap(tai_khoan: DongDaTach) -> KetQuaDangNhap`
  (`thanh_cong` + `cookie` mới, hoặc `ma_loi` + `ma_trang_thai`). `ma_loi` phải là mã ngắn
  `[a-z0-9_]{1,64}` — module đưa mã lạ/câu dài → lõi thay bằng `phan_loai_loi(ma_trang_thai)`
  (401 → `sai_chung_thuc`, 403 → `bi_cam`, 404 → `khong_tim_thay`, 429 → `han_muc`, 5xx → `loi_may_chu`,
  không mạng → `loi_mang`). Phân loại bằng mã trạng thái, không dò chữ.
- **Bộ chạy** `LuotChay(tai_khoan, ham_dang_nhap, *, dong_ho=None, ngu=None)`:
  - Một luồng; giãn cách `WEB2API_DANG_NHAP_GIAN_CACH_GIAY` giây (mặc định 30, đọc mỗi lượt chạy)
    giữa hai tài khoản; chỉ một lượt chạy một lúc trong toàn tiến trình (lượt thứ hai → `DaCoLuotChay`).
  - Dừng cả hàng khi hỏng 2 tài khoản LIÊN TIẾP; `dung()` dừng sau tài khoản đang chạy và giữ
    kết quả đã xong; tài khoản chưa tới lượt → trạng thái `bo_qua`.
  - Bí mật thô (mật khẩu/TOTP/cookie) nằm trong `BiMatTam` (bytearray) và bị ghi đè bằng 0 ngay
    sau khi tài khoản đó đăng nhập xong (kể cả khi lỗi); kết quả chỉ giữ `ma_loi`/`ma_trang_thai`,
    không giữ cookie (cookie mới do module lưu vào kho mã hoá của nó).
- **Ví dụ**:
  ```python
  from app.tai_khoan_hang_loat import tach_dong, LuotChay

  ds, loi, trung = tach_dong(van_ban_dan)
  luot = LuotChay(ds, module.dang_nhap)  # module triển khai hợp đồng KetQuaDangNhap
  tom_tat = await luot.chay()  # TomTatLuotChay(tong, xong, loi, bo_qua, ket_qua)
  ```

- **API việc 7** (`app/tuyen.py`, router `/api/tai-khoan`, chỉ quản trị; `QuanLyLuotChay`
  giữ lượt đang chạy / vừa xong trong `app.state.quan_ly_luot_chay`):
  - `POST /api/tai-khoan/dan-hang-loat` (`module_id`, `van_ban`) → `{tai_khoan:
    [{dong, email, loai}], loi: [{dong, loi}], bo_trung}` — KHÔNG trả mật khẩu/TOTP/cookie;
    bí mật bị xoá khỏi bộ nhớ ngay sau khi tách.
  - `POST /api/tai-khoan/dang-nhap-hang-loat/bat-dau` (`module_id`, `van_ban`,
    `bo_qua_email` tuỳ chọn) → `{luot_id, module_id, tong}`; lượt chạy trong task nền.
    Đang có lượt chạy → `409` `da_co_luot_chay`. Module chưa triển khai `dang_nhap`
    → mọi dòng `bo_qua` với mã `module_chua_ho_tro_dang_nhap_tu_dong` (không phải lỗi).
  - `GET /api/tai-khoan/dang-nhap-hang-loat/trang-thai` → `{luot_id, trang_thai_luot:
    dang_chay|hoan_thanh, ket_qua: [{dong, email, trang_thai, ma_loi, ma_trang_thai}],
    tom_tat}`; chưa có lượt nào → `404` `luot_khong_co`.
  - `POST /api/tai-khoan/dang-nhap-hang-loat/dung` → dừng sau tài khoản đang chạy,
    giữ kết quả đã xong; không có lượt đang chạy → `404` `luot_khong_chay`.
  - «Chạy tiếp sau lỗi/dừng»: gọi `bat-dau` lại với cùng `van_ban` + `bo_qua_email`
    (email đã xong, lấy từ `trang-thai`) — bí mật không lưu giữa các lượt nên văn bản
    dán phải gửi lại.

- **Đăng nhập tự động + khôi phục nhiều tầng — NV88** (`app/khoi_phuc_phien.py`;
  bước đăng nhập nằm TRONG MODULE, lõi không chứa tên nhà cung cấp):
  - Khả năng module (tuỳ chọn): `dang_nhap(tai_khoan: DongDaTach) -> KetQuaDangNhap`
    (hợp đồng NV67); `lam_moi_phien(khoa)` (tầng a); `dang_nhap_tu_dong(tai_khoan,
    trinh_duyet)` (tầng b); `tai_khoan_ke(khoa)`/`danh_dau_hong(khoa, ma_loi)` (tầng c);
    `mat_khau_da_luu(khoa)`, `co_tai_khoan(khoa)`, `ho_so_trinh_duyet(khoa)`.
  - `POST /api/tai-khoan/dang-nhap-tu-dong/bat-dau` (`module_id`, `tai_khoan` (danh sách `{email, mat_khau, otp?, ma_tu_hop_thu?}`, tối đa 20) hoặc `van_ban` (chuỗi dòng `email|mật khẩu|otp` hoặc có thêm cột 4 hộp thư),
    `bo_qua_email` tuỳ chọn, `kieu`: `"truc_tiep"` (mặc định) hoặc `"danh_tinh"`):
    - Khởi động lượt đăng nhập tự động hàng loạt (`LuotChay`).
    - **Thứ tự kiểm tra đồng bộ**:
      1. Đọc thân JSON: `module_id` bắt buộc (400 nếu thiếu), `kieu` hợp lệ (`"truc_tiep"` hoặc `"danh_tinh"`, mặc định `"truc_tiep"` nếu vắng/null) → chuỗi khác hoặc không phải chuỗi trả `400` `invalid_value`.
      2. Module đã cài và đang chạy (`_module_khoi_phuc`) → `404` nếu không tìm thấy.
      3. Theo kiểu:
         - `truc_tiep`: module có hàm `dang_nhap` gọi được → nếu không có trả `400` `module_chua_ho_tro`.
         - `danh_tinh`: (a) module đích có `tai_dung_ho_so` gọi được VÀ có module khả năng `dang_nhap_danh_tinh` đang chạy → nếu thiếu một trong hai trả `400` `thieu_module_dang_nhap_danh_tinh`; (b) module có trường bí mật khai trong manifest (`_truong_bi_mat_cua_module`) → không có trả `400` `module_chua_ho_tro`; (c) có module khả năng `trinh_duyet` đang chạy → không có trả `503` `chua_co_trinh_duyet`.
      4. Nhận dạng đầu vào tài khoản (NV120):
         - Cung cấp một trong hai trường: `tai_khoan` hoặc `van_ban`. Cả hai hoặc không có cả hai trả `400` `invalid_value`.
         - Khi có `tai_khoan`: danh sách tối đa 20 đối tượng JSON `{email, mat_khau, otp?}`. Mật khẩu 1..256 ký tự không chứa ký tự điều khiển/surrogate; `otp` tuỳ chọn (khoá Base32 hoặc mã 6-8 số); `ma_tu_hop_thu` tuỳ chọn (bool | email theo NV122).
         - Khi có `van_ban`: chuỗi qua kiểm biên `_chuoi_tuy_chon` (từ chối surrogate bằng 400 `invalid_value`), tách dòng văn bản (`tach_dong(van_ban, nang_cap_totp=True)`).
         - Hỗ trợ khoá TOTP Base32 (16-128 ký tự): tạo `BiMatTotp` tính mã 6 số động qua `sinh_totp` tại thời điểm gọi. Mã 6-8 số tạo `BiMatTam` tĩnh. Khoá TOTP không bao giờ lưu ra đĩa (chỉ trong bộ nhớ lượt chạy).
         - `bo_qua_email` (danh sách chuỗi, sai khuôn trả `400` `invalid_value`), kiểm tra còn tài khoản hợp lệ → không có trả `400` `khong_co_tai_khoan`.
      5. `quan_ly.bat_dau` → nếu đang có lượt chạy hàng loạt khác chưa xong trả `409` `da_co_luot_chay` (khi 409 xoá bí mật mọi dòng ngay).
    - **Xử lý kiểu `"danh_tinh"` (NV101, NV120)**: kết nối luồng đăng nhập danh tính nền và tái dùng hồ sơ cho provider theo 4 trạng thái danh tính/hồ sơ (tuyệt đối không xoá danh tính có sẵn):
      - **A1** (đã có danh tính cùng email và đã có hồ sơ trình duyệt `ho_so_trinh_duyet` khác rỗng): DÙNG LẠI hồ sơ đó, không tạo mới, không gọi `tao`. Gọi `dang_nhap` ở bước B (module tự đi tắt nếu hồ sơ còn đăng nhập sống). Thành công gọi `tai_dung_ho_so` ở bước C. Danh tính có sẵn không bao giờ bị dọn dẹp kể cả khi dòng đó thất bại.
      - **A2** (đã có danh tính nhưng chưa có hồ sơ): tạo hồ sơ (`trinh_duyet_tao(ten=email)`), cập nhật trạng thái `ho_so`, gọi đăng nhập bước B rồi tái dùng bước C. Nếu thất bại chỉ đóng hồ sơ vừa tạo, giữ nguyên danh tính.
      - **A3** (chưa có danh tính): `tao` danh tính mới rồi tạo hồ sơ như A2, gọi đăng nhập bước B rồi tái dùng bước C. Nếu thất bại sớm thì dọn cả danh tính và hồ sơ vừa tạo (thử lại cùng email không bị 400 `email_ton_tai`).
      - **A4** (dọn dẹp khi hỏng): chỉ dọn thứ chính lượt này vừa tạo (A3 dọn cả hai; A2 đóng hồ sơ; A1 giữ nguyên).
    - **Mã kết quả mỗi dòng**: `can_nguoi` (bị CAPTCHA/thử thách), `cho_2fa` (cần mã 2FA), `ma_2fa_sai`, `luu_that_bai` (module từ chối lưu chứng chỉ), `ho_so_dang_ban` (hồ sơ trình duyệt đang bị khóa), `loi_module` (lỗi bất ngờ hoặc mã lỗi sai khuôn `[a-z0-9_]{1,64}`). Mã lỗi lạ giữ nguyên (bảng mở).
    - **Lưu ý 2FA & Nhập mã OTP trực tiếp (NV120)**:
      - Khi gặp mã lỗi `cho_2fa` ở kiểu `danh_tinh`, giao diện hiện ô nhập mã 6 số ngay trên dòng kết quả + nút «Gửi mã» gọi `POST /api/danh-tinh/{id}/ma-2fa`.
      - Mã đúng: tự động tiếp tục bằng cách gọi lại `bat-dau` với dòng chỉ có email để hoàn tất lưu tài khoản provider.
      - 2FA ở kiểu trực tiếp: module hiện coi 2FA là `can_nguoi` (mở noVNC xử lý tay).
    - **Cờ cấu trúc `/api/tinh-nang`**: mỗi phần tử `modules[]` có cờ `tai_dung_ho_so: bool` (module đang chạy và có hàm `tai_dung_ho_so` gọi được) và trường `nhom: {"id", "ten"} | null`.
  - **Giao diện «＋ Thêm tài khoản» (NV282, thay NV101/NV120)** (Hệ thống → AI → Tài khoản): MỘT form duy nhất `#form-them`, hiện dần.
    (1) chọn nhà (`data-nhom-them`); (2) chọn cách thêm (`data-cach-them`: đăng nhập / khoá API…) CHỈ khi nhà đó có hơn một cách (suy từ module đã cài; một cách thì bỏ bước);
    (3) chỉ các ô cần thiết: đăng nhập = Email + Mật khẩu (≤ 3 ô, ô thứ ba là khoá OTP, chỉ hiện khi bấm «Có xác minh 2 bước? Thêm khoá OTP»); khoá API = Khoá (+ địa chỉ điền sẵn nằm trong «Tuỳ chọn thêm»; ≤ 2 ô). Một nút chính («Đăng nhập» hoặc «Lưu»).
    «Tuỳ chọn thêm» (đóng sẵn) chứa Nhãn, Bậc gói, «Dán nhiều dòng». Thêm xong tài khoản mới được chọn ngay, chấm xám rồi đổi màu theo kết quả thật lõi ghi (NV283). Gọi đúng API cũ: `POST /api/tai-khoan/da-luu` rồi `POST …/da-luu/{id}/dang-nhap`; khoá API: `POST /api/modules/{id}/cai`.
    Mật khẩu, khoá OTP và danh sách dán không bao giờ nằm trong thuộc tính HTML (ô nhập không gắn `value`), bị xoá khỏi state và ô ngay khi gửi.
  - `POST /api/tai-khoan/khoi-phuc` (`module_id`, `khoa`, `email` tuỳ chọn) →
    `KetQuaKhoiPhuc.sang_dict()` (tầng `a`/`b`/`c`/`d`; không chứa bí mật).
    Kết quả bổ sung `tang_da_chay` (các tầng đã thực gọi), `tang_bo_qua`
    (tầng → lý do bỏ qua) và `tang_ket_qua` (tầng → kết quả). Hướng dẫn, log
    và nhật ký kiểm toán dựng từ tiến trình này: không có mật khẩu lưu thì nói rõ không tự đăng nhập
    lại được và hướng dẫn lưu ở Khu tài khoản hoặc đăng nhập tay. Khi cần người,
    trạng thái khôi phục lưu cùng ba trường để đối chiếu lượt vừa chạy.
    Mỗi lượt còn có `luot_id` và đúng bốn `tang_chi_tiet` theo thứ tự `a`, `b`,
    `c`, `d`; mỗi bản ghi có `trang_thai` (`da_chay`/`bo_qua`), `ket_qua`
    (`thanh_cong`/`that_bai`/`bo_qua`/`can_nguoi`), `ma_loi`, `ma_trang_thai`,
    `nguon_loi`, `nguyen_nhan`, `luc` UTC và `ms`. `nguon_loi` là mã đóng
    (`nha_cung_cap`, `dich_vu_phu`, `cau_hinh`, `mang`, `parser`, `dieu_phoi`,
    `khong_xac_dinh`); `nguyen_nhan` cũng là mã đóng, không phải thông báo của
    module. Mã lạ/sai kiểu từ module bị đổi thành `loi_khong_ro`/
    `khong_xac_dinh`; không phát lại chuỗi lỗi, thân HTTP hay định danh bí mật.
    Cùng bản ghi đã làm sạch được lưu trong trạng thái và ghi từng tầng qua
    `app.nhat_ky.ghi`, nên early success và cần người vẫn có đủ bốn tầng.
    Lõi dựng `ma_loi` từ tín hiệu `can_nguoi`, mã HTTP hoặc kết quả của chính lõi;
    không chuyển tiếp hướng dẫn, mã lỗi tự do hay vé noVNC do module trả.
    Module có thể gửi `tinh_huong` trong `KetQuaKhoiPhuc` hoặc gọi `dat_can_nguoi(module_id, khoa, tinh_huong=...)`: bảng đóng của lõi nhận `ho_so_dang_mo`, `ho_so_khong_con`, `anh_xa_thieu` và `cau_hinh_thieu`. Mã lạ/sai kiểu bị bỏ, thiếu mã dùng hướng dẫn chung; xoá cờ cũng xoá mã.
    Thời gian nghỉ của module vẫn áp dụng: sau khi đóng hoặc tái dùng hồ sơ, nếu module còn trong nhịp nghỉ thì kết quả cũ có thể được trả cho tới khi hết nhịp. «Đã xử lý xong» chỉ xoá cờ/chốt của lõi, không xoá thời gian nghỉ riêng của module; thử lại sau khi hết nhịp nghỉ.
    Khi đọc lẫn nhập sao lưu, lõi dùng chung bộ chuẩn hoá mục cho kho cũ và hiện hành: kiểm kiểu/giới hạn trường, bỏ mục không phải đối tượng, không phát lại chuỗi hướng dẫn lưu nguyên văn. `phien_ban` chỉ nhận số nguyên chính xác; `true` được coi là kho cũ. Kho cũ giữ cờ/bộ đếm hợp lệ và dựng lại hướng dẫn; lần ghi tiếp lưu bản đã chuẩn hoá.
    Cả ba đường khôi phục cần quyền quản trị toàn máy. Module xác nhận tài khoản qua
    `co_tai_khoan(khoa)` hoặc `khoa_tai_khoan()`; không xác nhận được → `404`, sai khuôn → `400`.
    Kết quả NV88 chỉ xuất `khoa_moi` nếu mã đã có trong `khoa_tai_khoan()` của module
    sau khi chạy bước khôi phục. Mã workspace noVNC do `ho_so_trinh_duyet(khoa)` trả
    vẫn chỉ được kiểm khuôn; hợp đồng hiện tại không có nguồn độc lập để xác nhận
    workspace đó thuộc tài khoản. Module chỉ được trả định danh, không đưa bí mật vào trường này.
  - `GET /api/tai-khoan/khoi-phuc/trang-thai` (`module_id`, `khoa`) → trạng thái
    khôi phục (`hong_b_lien_tiep`, `ngung_tu_dang_nhap`, `can_nguoi`…).
  - `POST /api/tai-khoan/khoi-phuc/xoa-can-nguoi` (`module_id`, `khoa`) → người
    bấm tiếp sau khi xử lý tay (xoá chốt dừng).
  - Tầng (b) chốt dừng: 2 lần hỏng liên tiếp → ngừng tự đăng nhập tài khoản đó.
    Gặp CAPTCHA/2FA/xác minh thiết bị ở tầng nào → dừng ngay ở `can_nguoi`
    (mở noVNC đúng workspace), KHÔNG cố vượt.
  - Trạng thái lưu ở `bi_mat/khoi_phuc_phien.json` (0600, mã hoá khi nghỉ nếu cấu hình khoá chính);
    đường hồ sơ trình duyệt ghép từ ID đã kiểm, resolve() dưới thư mục gốc.
  - **Chưa có**: bộ điều khiển trình duyệt thật nối workspace vnc-xa (CDP);
    kiểm với dịch vụ thật/Chrome.
  - **NV89** mở rộng đúng hợp đồng này cho `gemini-web`, `grok-web`,
    `claude-web` (mẫu là `chatgpt-web` ở NV88): mỗi module có các hàm
    `dang_nhap`, `lam_moi_phien` (a), `dang_nhap_tu_dong` (b),
    `tai_khoan_ke`/`danh_dau_hong` (c), `mat_khau_da_luu`, `co_tai_khoan`,
    `ho_so_trinh_duyet`; bước đăng nhập là MỘT HÀM TRONG MODULE (lõi không
    biết tên nhà cung cấp). Kiểm phiên bằng mã trạng thái HTTP, không dò chữ;
    CAPTCHA/2FA/xác minh thiết bị → `can_nguoi` (dừng, không cố vượt); mật khẩu
    lưu kho riêng mã hoá, không log; lỗi lạ → đóng cửa (fail-closed).

- **Kho tài khoản đã lưu + tự đăng nhập lại — NV144** (`app/kho_tai_khoan.py`;
  router `/api/tai-khoan`, chỉ quản trị; lõi dùng chữ trung lập «tài khoản»/«nhà
  cung cấp», không tên nhà cung cấp):
  - Kho ở `bi_mat/_tai_khoan_da_luu.json` (0600, mã hoá khi nghỉ qua
    `app.kho` nếu đã đặt `WEB2API_KHOA_CHINH`): mỗi bản ghi `{id, email, nhan,
    mat_khau, totp_secret, trang_thai, cap_nhat}`; `id` ổn định
    (`tk-` + 16 hex SHA-256 của email chuẩn hoá). Lưu trùng email → cập nhật.
  - Kiểm biên: email theo khuôn hẹp của `tai_khoan_hang_loat`; mật khẩu
    1–256 ký tự; TOTP secret chỉ nhận KHOÁ Base32 (qua `kiem_tra_va_tao_otp`,
    ép kiểu `BiMatTotp` — mã 6–8 số dùng một lần bị từ chối vì lưu lại vô
    nghĩa); ký tự điều khiển/surrogate → `400 invalid_value` (không lộ giá
    trị). Kho hỏng → `500 kho_hong`, đóng cửa, không lưu một phần.
  - `GET /api/tai-khoan/da-luu` → danh sách công khai (email CHE dạng
    `…***@example.com`, nhãn, `co_mat_khau`/`co_totp`, trạng thái; KHÔNG BAO
    GIỜ trả mật khẩu/secret). `?hien_email=true` (chỉ quản trị; giao diện quản
    trị luôn xin) thêm trường `email` đầy đủ, vì bản che chỉ chừa tên miền nên
    không phân biệt được các tài khoản cùng miền (gmail…). Mặc định KHÔNG có
    trường `email`; MCP và mọi đường khác gọi kho không kèm cờ này. Mỗi lần
    dùng ghi một dòng nhật ký (số lượng, không ghi email). Cùng cờ có ở
    `GET /api/tai-khoan/nhom-loai`.
  - `POST /api/tai-khoan/da-luu` (`email` hoặc `id`, `mat_khau`, `totp_secret`?,
    `nhan`?) → `200 {tai_khoan: …}`; hoặc `{"tai_khoan": [{…}, …]}` để lưu
    hàng loạt → `{luu: […], loi: [{dong, ma}]}`. Cập nhật không truyền `totp_secret`
    bảo toàn TOTP cũ; đổi mật khẩu/TOTP làm sạch trạng thái thử lại cũ.
  - `DELETE /api/tai-khoan/da-luu/{id}` → `{"da_xoa": true}`; id lạ → `404` (so id
    bằng `hmac.compare_digest`, chống IDOR; dọn sạch trạng thái thử lại).
  - `POST /api/tai-khoan/da-luu/{id}/tam-dung` (`{"tam_dung": bool}`) → tạm dừng
    hoặc bật lại tài khoản (`trang_thai` ∈ `""`/`"tam_dung"`, lưu bền, ghi nguyên tử);
    BẮT BUỘC step-up với phiên web (`403 step_up_required`), khoá quản trị được
    miễn; id lạ → `404 khong_tim_thay`. Tài khoản tạm dừng bị lõi BỎ QUA: tự đăng
    nhập lại trả `ly_do: tam_dung`, đường `…/dang-nhap` trả `403 tam_dung`, bí mật
    không bị chạm; bật lại mới dùng được.
  - `POST /api/tai-khoan/da-luu/{id}/dang-nhap` (`module_id`) → server tự lấy
    bí mật từ kho, gọi hợp đồng `module.dang_nhap(dong)` với `BiMatTam`/
    `BiMatTotp` (CHỈ GỌI, không sửa module); trình duyệt/giao diện KHÔNG nhận
    lại mật khẩu; bí mật bị `xoa()` khỏi bộ nhớ ngay sau lượt gọi.
  - NV283 — trạng thái đăng nhập thật: sau MỖI lần đăng nhập (một tài khoản,
    `dang-nhap-theo-module`, hàng loạt qua `QuanLyLuotChay`, tự đăng nhập
    lại, MCP `dang_nhap_bat_dau`) lõi ghi kết quả thật vào sổ phụ
    `bi_mat/_tai_khoan_da_luu_ket_qua_dang_nhap.json` qua MỘT hàm duy nhất
    `kho_tai_khoan.ghi_ket_qua_dang_nhap_tu_ket_qua` (chỉ `{ket_qua ∈
    thanh_cong/can_nguoi/that_bai, ma_loi, luc, co_phien, phien_het_han}` —
    không bí mật; lỗi ghi chỉ `log.warning` có kiểu lỗi, không hỏng kết quả
    đăng nhập). Lượt dùng có sẵn thấy 401 → `danh_dau_phien_het_han` (không
    gọi mạng thêm, không kiểm hàng loạt). `GET …/da-luu` mỗi bản ghi thêm
    hợp đồng cứng `"dang_nhap": {"trang_thai": "ok"|"can_xu_ly"|"loi"|"chua",
    "luc": epoch|0, "ma_loi": ""|mã, "co_phien": true|false|null}` (ok = lần
    gần nhất thành công và chưa thấy phiên hết hạn; can_xu_ly = cần người
    HOẶC phiên hết hạn thật; loi = thất bại; chua = chưa có số liệu, KHÔNG
    đoán ok) và `"loai_hien_thi"` KHÔNG BAO GIỜ rỗng, suy theo nguyên tắc:
    `loai_tai_khoan` người dùng đặt → nhãn `loai_tai_khoan_ten` trong manifest
    của module sở hữu → `kieu_bi_mat` (mat_khau → «Mật khẩu», khoá/token/
    cookie → «API»); không bảng từ khoá tên module trong lõi. Phản hồi
    `da-luu` thêm tổng `"can_xu_ly"` (can_xu_ly + loi, trừ tạm dừng).
    Tài khoản tạm dừng vẫn `trang_thai` = `"tam_dung"` như cũ. `bi_cam: true` = nhà cung cấp đã khoá tài khoản mà
    bản ghi được giữ vì còn là hộp thư Gmail: không bật lại (`409 tai_khoan_bi_cam`) và không đăng nhập lại; chỉ xoá được.
  - NV285 — chi tiết một tài khoản: `GET /api/tai-khoan/da-luu/{id}/chi-tiet`
    (quản trị; id lạ → `404`) gộp một lượt: bản công khai + `dang_nhap` +
    `loai_hien_thi` (NV283), `"dung": {"hom_nay", "7_ngay", "thanh_cong",
    "that_bai", "theo_ngay": [{ngay, so_luot}] tối đa 14 ngày,
    "lan_dung_cuoi"}`, `"duong": [{dich, trang_thai, moc_hoi_lai}]`,
    `"han_muc": {"nguon": "module"|"tieu_de"|"khong_biet", "cap_nhat_luc",
    "muc": [{ten, nhan, con_lai, tong, da_dung_pct, reset_luc,
    reset_sau_giay, hang, giu_hang_1_cua_nhom}]}`, `"goi": "plus"|"free"|
    "khong_biet"`; không bí mật (email đầy đủ chỉ khi `?hien_email=true`).
    `?do=1`: tài khoản đã nối mà hạn mức chưa đo hoặc cũ quá 10 phút thì đo một lượt trước khi trả (chờ tối đa
    15 giây, chung giãn cách 60 giây với `lam-moi`; đo hỏng vẫn trả `200` với số đang có). Trang chỉ gửi cho tài khoản đang xem.
    `POST /api/tai-khoan/da-luu/{id}/chi-tiet/lam-moi` (cần step-up): MỘT tài khoản, gọi khả năng
    `lam_moi_han_muc` của module đó MỘT lần, giãn cách tối thiểu 60 giây
    (`LAM_MOI_GIAN_CACH_GIAY`) — quá sớm trả `429` kèm `cho_lai_sau_giay`;
    module không hỗ trợ → `502 chua_ho_tro`; tạm dừng → `403 tam_dung`. Tài khoản có hai cửa mà một cửa đo hỏng thì vẫn `200`,
    kèm `canh_bao` là lý do của cửa đó.
    `GET /api/tai-khoan/tong-quan?nha=&duong=` (chỉ đọc, quản trị) trả
    `{tong, binh_thuong, can_xu_ly, loi, tam_dung, chua_biet,
    het_limit_theo_muc: [{ten, nhan, so_tai_khoan_can,
    so_tai_khoan_co_so_lieu}], giu_hang_1: [{nhom: "nha/duong", muc,
    tai_khoan_id, email}], co_so_lieu_han_muc}`; `binh_thuong` = đăng nhập
    ok VÀ không mục nào cạn; tài khoản ok nhưng cạn chỉ đếm ở
    `het_limit_theo_muc` (không rơi vào ô trạng thái nào); hạng #n theo thứ
    tự xoay vòng thật (thứ tự `liet_ke_tai_khoan` của module, không thì thứ
    tự liệt kê của kho), chỉ tài khoản còn lượt VÀ đăng nhập ok được xếp
    hạng; nhóm không có mục nào có số liệu → `het_limit` rỗng +
    `co_so_lieu_han_muc: false`. Chưa kiểm với nhà cung cấp thật; hình dạng
    `limits_progress` của chatgpt-web chưa được xác nhận (xem hoi-nv285).
  - Công tắc `GET`/`PUT /api/tai-khoan/tu-dang-nhap-lai` (`{"bat": bool}`,
    mặc định BẬT): khi `tu_lam_moi` khôi phục rơi tới `can_nguoi`, server tự
    đăng nhập lại bằng tài khoản đã lưu khớp email phiên (qua sổ danh tính);
    giãn cách `WEB2API_DANG_NHAP_GIAN_CACH_GIAY` (mặc định `300`); dừng khi
    hỏng 2 liên tiếp (trạng thái ở `bi_mat/_tai_khoan_da_luu_trang_thai.json`).
  - Giao diện (`web/He-thong-AI.dc.html`, tab Tài khoản — NV282, theo demo «Khu Tài khoản web2api» đã chốt 02/11/2026; không còn khối «Tài khoản đã lưu (n)» với form thứ hai):
    dải tổng hợp (hàng «Trạng thái» Bình thường / Cần xử lý / Lỗi đăng nhập / Tạm dừng / Chưa biết lấy từ `dang_nhap.trang_thai`; hàng «Hết limit theo mục» CHỈ gồm mục nhóm đang xem có số liệu, không số 0 giả;
    hàng «Đang giữ #1 · <nhà · đường>»), chip nhà (LỌC: đổi số đếm, danh sách và tự chọn tài khoản đầu của nhà), MỘT ô chọn tài khoản (`#o-chon`, role combobox; ô đóng không huy hiệu; danh sách mở có
    ô tìm, chấm trạng thái có chữ thay thế, huy hiệu «#1 <mục>» và «Hết limit N»), rồi bảng chi tiết từ `GET /api/tai-khoan/da-luu/{id}/chi-tiet`. Hạng #1 theo từng (nhà · đường dùng, mục), lấy nguyên `hang` và
    `giu_hang_1_cua_nhom` của máy chủ. Thẻ «Đăng nhập và bí mật»: thông tin kết nối và bí mật LUÔN ẩn («••••• đã lưu»); «Đổi»/«Sửa» mở ô GHI ĐÈ (`POST /api/tai-khoan/da-luu` với `id`; máy chủ lưu cả bộ nên
    sửa địa chỉ hoặc khoá OTP phải nhập lại bí mật chính); trang không gọi `POST /api/tai-khoan/bi-mat` với `bi_mat`, chỉ lấy mã OTP 6 số (`otp`) khi bấm. «Kiểm tra lại hạn mức» = `POST …/chi-tiet/lam-moi` (MỘT tài khoản,
    quá sớm → 429 «Kiểm tra quá sớm»). Tài khoản khoá API/token/cookie không có nút đăng nhập. Chưa có tài khoản nào: trạng thái rỗng, hướng dẫn «+ Thêm tài khoản».
  - Nhật ký quản trị chỉ ghi email CHE, không ghi bí mật; `app/sao_luu*.py`:
    thư mục `bi_mat/` chỉ vào bản sao lưu CÓ mật khẩu (đã mã hoá), không vào
    bản sao lưu thường.

- **Tự động khôi phục/làm mới nối vào đường chạy thật — NV91-P2** (`app/tu_lam_moi.py`;
  lõi không chứa tên nhà cung cấp; module tham gia bằng hợp đồng NV88 + hai phương thức
  tuỳ chọn mới `khoa_tai_khoan()` / `danh_dau_khoe(khoa)`):
  - Khi đường chat của module gặp LỖI PHIÊN nhận ra bằng CẤU TRÚC (mã 401/403 theo nhóm
    phiên module đã khai — module tự phát hiện, không dò chữ), module gọi
    `tu_lam_moi.bao_loi_phien(module, khoa)` cho ĐÚNG tài khoản đó (fire-and-forget),
    rồi vẫn chuyển tài khoản/khoá kế ngay theo quy tắc chuyển tài khoản (chỉ đổi TRƯỚC
    byte đầu stream; không chặn lựa chọn cuối; không bịa hạn mức).
  - Single-flight: nhiều yêu cầu cùng lúc chỉ kích hoạt MỘT lượt `khoi_phuc` cho một
    (module, tài khoản); có thời gian nghỉ `WEB2API_TU_LAM_MOI_NGHI_GIAY` giữa các lượt.
  - Vòng làm mới ĐỊNH KỲ nền (`VongTuLamMoi`, một vòng mỗi module, đồng bộ với sổ module
    mỗi 60s qua `QuanLyTuLamMoi`): gọi `lam_moi_phien` cho tài khoản «lâu chưa kiểm»;
    bỏ qua tài khoản đang `can_nguoi` hoặc đã `ngung_tu_dang_nhap` (tôn trọng chốt dừng);
    giãn cách `WEB2API_TU_LAM_MOI_GIAN_CACH_TAI_KHOAN_GIAY` giữa các tài khoản;
    không vòng lặp bận. Tắt gọn khi module dừng/gỡ (không tác vụ nền mồ côi) và khi tắt máy.
  - Hỏng tới tầng (d) `can_nguoi` → ghi nhật ký quản trị (kênh `quan_tri`, mức `canh_bao`)
    + trạng thái «cần người»; KHÔNG tự thử lại mãi (lượt sau bị chặn bởi chốt dừng/nghỉ).
  - Cấu hình (đọc mỗi lần gọi, đổi không cần khởi động lại):
    `WEB2API_TU_LAM_MOI_BAT` (`1`/`0`, mặc định `1` — tắt thì không tự kích hoạt gì;
    đường API thủ công `/api/tai-khoan/khoi-phuc` vẫn chạy);
    `WEB2API_TU_LAM_MOI_KHOANG_GIAY` (chu kỳ vòng định kỳ, mặc định `1800`, tối thiểu `60`);
    `WEB2API_TU_LAM_MOI_NGHI_GIAY` (nghỉ giữa hai lượt khôi phục của cùng tài khoản,
    mặc định `300`); `WEB2API_TU_LAM_MOI_GIAN_CACH_TAI_KHOAN_GIAY` (giãn cách giữa các
    tài khoản trong một vòng, mặc định `30`).
  - Bốn module web (`chatgpt-web`, `gemini-web`, `grok-web`, `claude-web`) đã nối:
    phát hiện lỗi phiên bằng cấu trúc ở nhánh lỗi của đường chat → `bao_loi_phien`;
    lỗi khác (hết hạn mức, máy chủ) không kích hoạt. Kiểm bằng máy chủ GIẢ + đồng hồ GIẢ
    (`test/test_web2api_nv91_tu_lam_moi.py`, `test/test_web2api_nv91_noi_duong_chay.py`).
  - **Chưa kiểm**: trên dịch vụ thật (cần tài khoản + phiên thật); bộ điều khiển trình duyệt
    thật cho tầng (b) do NV92 điền qua `tu_lam_moi.dang_ky_trinh_duyet` — hiện tầng (b)
    nhận `trinh_duyet=None` và module tự quyết (thường → `can_nguoi`).

### Nút GPU (`dich-vu/gpu-node/`)

Gói dựng **phía máy có card NVIDIA** (máy khác, cùng mạng), dựng bằng một lệnh
`docker compose up -d`; nói đúng «hợp đồng nút GPU» để web2api nối qua giao diện
«＋ Thêm máy GPU» (NV140) — không đổi env của docker compose web2api.

- **Lớp cổng** (`cong/cong.py`, chỉ thư viện chuẩn): xác thực Bearer bằng khoá
  riêng của nút (sinh ngẫu nhiên lần đầu, file `0600`, in ra console đúng một
  lần, không có khoá mặc định); `GET /health` →
  `{ok, phien_ban, gpu:[{ten, vram_tong_mb, vram_dung_mb, nhiet_c, tai_pct}],
  mo_hinh_da_nap, hang_doi:{dang_chay, cho}}` (đọc `nvidia-smi` dạng CSV an
  toàn; không card/lỗi → `gpu: []`); `GET /.well-known/w2a-node` →
  `{id, ten, kha_nang, mo_hinh, gioi_han_dong_thoi}`; hàng đợi + giới hạn đồng
  thời (mặc định 1) — vượt thì chờ có hạn rồi 429 kèm `Retry-After`; danh sách
  IP được phép (mặc định rỗng); chuyển tiếp ngược các đường `/v1/*`.
- **Dịch vụ** (mỗi cái bật/tắt bằng profile compose): `nghe` (faster-whisper
  large-v3, đúng đường OpenAI `POST /v1/audio/transcriptions` với
  `json`/`text`/`verbose_json` có mốc từng từ + `avg_logprob`), `thi-giac`
  (llama-server + Qwen3-VL-2B Q4_K_M + mmproj F16, đường OpenAI
  `POST /v1/chat/completions`), `tach-am` (audio-separator MDX23C,
  đường riêng `POST /v1/audio/tach-am`).
- **An toàn**: chỉ cổng `cong` công bố ra ngoài, và chỉ trên địa chỉ LAN đặt ở
  `GPU_NODE_BIND` (mặc định `127.0.0.1`); ảnh ghim phiên bản; uid không root;
  `--cap-drop ALL`, `no-new-privileges`; không telemetry, không tự cập nhật.
- Cách dựng, lấy khoá, kiểm bằng `curl`: `dich-vu/gpu-node/README.md`.
- **Chưa kiểm**: chưa dựng ảnh thật, chưa chạy với card NVIDIA, chưa đo
  VRAM/tốc độ thật (NV141).

### Cổng MCP chỉ-kiểm-tra (lõi, `app/cong_mcp*.py`)

Đường `POST /mcp` cho một dịch vụ bên ngoài (KHÔNG TIN CẬY) tự thao tác kiểm tra xem đăng nhập tự động có chạy được không,
theo giao thức MCP (Model Context Protocol) qua HTTP «streamable», thân JSON-RPC 2.0, không phiên, không SSE. Hướng dẫn đầy
đủ cho chủ máy (bật, tạo khoá, cho phép tài khoản, trỏ tunnel, rủi ro còn lại): [`docs/MCP.md`](MCP.md).

- **Mặc định TẮT**: không đặt `WEB2API_MCP_BAT=1` thì mọi yêu cầu tới `/mcp` trả `404` thân trống.
- **Xác thực**: BẮT BUỘC `Authorization: Bearer <khoá>` (không bao giờ nhận cookie phiên). Khoá là **khoá khách** (tạo ở
  `POST /api/khoa-khach` với `pham_vi: ["mcp"]`), phạm vi ĐÃ LƯU phải đúng bằng `["mcp"]`. Khoá quản trị, khoá `*`, khoá `["mcp","chat"]`
  đều `403` — kể cả khi khoá `*` thu hẹp phạm vi về `mcp` bằng header `X-Web2api-Scope`. Phạm vi `mcp` không khớp khả năng nào của `/v1`
  hay `/api/*`.
- **Sáu công cụ** (không có công cụ ghi/xoá/sửa ngoài `dang_nhap_bat_dau`; không đọc bí mật, không chạy lệnh, không đọc tệp):
  `tong_quan`, `tai_khoan` (đã che, danh sách trắng trường), `tu_kiem_dang_nhap` (logic điều phối của lõi với module và dịch vụ GIẢ, chạy trong
  tiến trình con có thư mục dữ liệu tạm), `dang_nhap_bat_dau` (chỉ tài khoản trong `WEB2API_MCP_DANG_NHAP_CHO_PHEP`, mặc định rỗng = từ chối),
  `dang_nhap_trang_thai`, `nhat_ky_gan_day` (chỉ vài kênh, chỉ `luc`/`kenh`/`muc`/`tom_tat`). Đầu ra là DỮ LIỆU đã che theo hình chuỗi (khoá, JWT,
  cookie, email, IP), không bao giờ là chỉ dẫn.
- **Giới hạn**: tốc độ theo từng khoá, đồng thời toàn cổng, trần thân; sai khoá nhiều lần bị khoá IP bởi bộ đếm sẵn có; mỗi lượt gọi ghi một dòng kênh
  `mcp` (id khoá, phương thức, tên công cụ, kết quả — không ghi khoá thô, tham số hay nội dung).

### Giao diện (`web/`)

Trang `.dc.html` chạy trên **dc-lite** (`web/support.js`, runtime mã nguồn mở đọc nguyên văn các trang của bản
demo thiết kế). Phần dùng chung nằm ở `web/khung.js` (gọi API, khoá quản trị, bảng điều kiện và **một** hàm đánh
giá điều kiện duy nhất) và `web/khung.css`. Mọi đường dẫn là tương đối, nên web2api nằm sau proxy ở thư mục con
vẫn chạy. Phục vụ tĩnh: tệp tĩnh luôn no-cache + ETag để nâng cấp không gây lệch phiên bản giao diện.

| Trang | Hiện khi | Nội dung |
|---|---|---|
| `index.html` (đường `/`) | luôn | Đọc `/api/tinh-nang` rồi chuyển: có module khai `chat` **đã cài** (kể cả chưa có khoá) → Studio; chưa → Hệ thống → Module |
| `He-thong.dc.html` — Hệ thống → Module | luôn (trang đầu khi chưa cài gì) | Lưới ô bàn cờ theo loại; bảng chi tiết theo artifact «Sơ đồ Module web2api», ô tìm và chip lọc theo trang Tiện ích của demo: khối «Kết nối với web2api» (chỉ khi chưa có liên kết nào), khoá quản trị (thu thành một hàng khi đã có khoá), ô tìm có kính lúp + chip lọc loại + lọc trạng thái, lưới ô, bảng chi tiết, «＋ Thêm module» (từ git / từ xa) |
| `He-thong-AI.dc.html` — Hệ thống → AI | có ≥ 1 module mang mã `ai` **đã cài** | Chép trang AI (`Bo-nao.dc.html`) của demo, nối dữ liệu thật; chọn «Tài khoản» / «Provider» bằng bảng xổ «AI ▾» như demo. **Tài khoản** (NV282): khu theo demo «Khu Tài khoản web2api» — dải tổng hợp, chip nhà lọc, MỘT ô chọn tài khoản, bảng chi tiết (hạn mức từng mục, hạng #1, thống kê yêu cầu 14 ngày), thẻ «Đăng nhập và bí mật» (luôn ẩn, chỉ ghi đè) và nút «+ Thêm tài khoản» mở MỘT form ngắn; chi tiết ở mục «Giao diện» của tài khoản đã lưu; neo `#tk-<id>` mở form với đúng module. **Provider**: mọi nguồn AI **đã cài** (cả khi chưa có khoá) trong bảng xổ «● tên  số khoá»; «Model n | Tài khoản n». Model: `/v1/models` theo tiền tố, chia BA nhóm tách bạch «Trò chuyện», «Tạo ảnh», «Video» (suy từ `kha_nang` mà module khai cho từng model; mã lạ hiện nguyên mã; nhóm chưa có model nào thì không hiện); danh sách model luôn thu gọn (ẩn) khi vào trang (bấm tiêu đề nhóm để mở, đổi provider thì thu gọn lại, không nhớ trạng thái mở giữa các lần vào trang); nút «Làm mới danh sách». Tài khoản: tình trạng từng khoá theo thứ tự «#n», nhãn «Đang dùng» cho khoá phục vụ gần nhất, số lượt dùng, lần dùng cuối, độ trễ ms, số model (dòng tài khoản mở ra không liệt kê danh sách model), trạng thái hạn mức từng việc và thanh hạn mức khi có trần thật. Chưa có khoá: khung rỗng của demo kèm «Mở tab Tài khoản». Không có nút «Đặt #1» vì web2api giữ chiến lược xoay vòng khoá (lỗi → khoá kế, không dùng hàng đợi ưu tiên cố định). Phần demo chưa có backend (TOTP, «Xem» khoá, bật/tắt và «Đặt mặc định» model, «Lưu thay đổi», Combo) không được vẽ |
| `He-thong-Bao-mat.dc.html` — Hệ thống → Bảo mật & người dùng | luôn (mục khoá module chỉ quản trị viên) | Khoá khách (tạo/xem trạng thái/bật-tắt/thu hồi), khoá API của tôi, tài khoản người dùng, 2FA, khoá đăng nhập, sao lưu/khôi phục. NV281: mục «Khoá của module» — nơi duy nhất tạo/dán/xoá khoá module (khối neo `#khoa-module-<id>`, hai nhóm «Cần khoá» / «Đã liên kết», form dùng chung `K.cauHinh`, lưu xong module tự chạy, xoá khoá đưa module về «Cần khoá» mà không gỡ mã); module thuộc AI → Tài khoản cần ĐĂNG NHẬP không hiện ở đây. |
| `Studio.dc.html` — Studio | có ≥ 1 module khai `chat` **đã cài** (không đợi khoá) | Chép bố cục `Main.dc.html` của bản demo (một trang cho máy tính và điện thoại): viên trạng thái góc phải, tiêu đề «Bạn muốn làm gì hôm nay?», ô soạn lớn dính đáy với «Vẽ ảnh» / «Tạo video» (khi có module **đã cài** khai `anh` / `video`), chip model (bảng «Model trả lời» với model thật từ `/v1/models`) và nút gửi tròn; dưới ô soạn «Trò chuyện» · «＋ Tạo mới» · «Lịch sử». Gửi rồi thì các lượt hội thoại hiện bên trên (chat stream, markdown an toàn; ảnh; video kèm thanh tiến độ), có hai nút nhảy lên lượt đầu / xuống lượt mới nhất. «Tạo mới» lưu cuộc đang nói vào Lịch sử rồi về màn đầu; «Lịch sử» mở bảng tìm và chọn một cuộc để nói tiếp — lưu ở localStorage của **trình duyệt này** (khoá `web2api_lich_su_tro_chuyen`, tối đa 50 cuộc và 1 triệu ký tự, chỉ lượt chữ; không có khoá nào hay tin giờ), cuộc đang mở được mở lại khi quay lại trang; trình duyệt chặn lưu trữ thì không có nút này. Chế độ chưa có module **đã liên kết** khoá ô soạn và hiện một dòng «Chưa có khoá cho … — Thêm khoá» tới đúng thẻ ở Hệ thống → AI → Tài khoản — không gọi `/v1`. Phần demo chưa có chức năng thật (đính kèm, loa, micro, Dịch, Vietsub, Lồng tiếng, tab Tác phẩm/Nhà/Đời sống, ô tài khoản) không được vẽ |
| `He-thong-Tro-giup.dc.html` — Hệ thống → Trợ giúp | mọi vai đã đăng nhập | Hướng dẫn sử dụng trên trình duyệt cho người không rành lệnh: 9 mục (thiết lập lần đầu, kết nối ứng dụng khách, khoá khách, thêm module, đổi khoá quản trị, quên mật khẩu, sao lưu, địa chỉ công khai, xử lý sự cố); mọi mục là khối thu gọn ĐÓNG mặc định, ô lọc chữ ở đầu trang; mục quản trị chỉ hiện cho admin; nội dung trong mảng dữ liệu trang, hiện bằng liên kết dữ liệu/textContent, mã mẫu trong `<pre>` có nút «Sao chép» |
| Tab riêng của module (`/m/<id>/…`) | module đã liên kết và khai `tab_web` | Giao diện riêng của module |
| `He-thong-Tich-hop.dc.html` — Hệ thống → Tích hợp & công cụ | luôn (chỉ quản trị viên; trang tự kiểm phiên) | Bốn khối thu gọn đóng mặc định. **Công cụ cho AI**: chỉ xem danh sách `GET /api/cong-cu` (tên, mô tả, mức rủi ro). **Tìm kiếm**: danh sách nguồn `GET /api/tim-kiem/nguon`, ô tìm thử `POST /api/tim-kiem` (kết quả hiện như dữ liệu không tin được — chữ thuần, cắt 500 ký tự/trường), lấy mục lục `POST /api/tim-kiem/muc-luc` (xác nhận hai bước, chống bấm đôi). **Nạp lại module**: `POST /api/modules/nap-lai`. **Webhook & gửi ra**: chỉ xem — bảng cổng gửi ra suy từ `GET /api/modules/catalog` (module nào khai `kenh_ra` trong `cung_cap`); khai báo webhook không có đường đọc nào trả về nên không liệt kê (xem báo cáo NV39); không bao giờ hiện bí mật. **Gửi sự kiện thử**: `POST /api/thiet-bi/su-kien` (thực thể phải tồn tại, `loai` theo mẫu `^[A-Za-z0-9_.:-]{1,64}$`). |

Tab/mục không đạt điều kiện **không có trong DOM**; gõ tay đường dẫn tới đó thì trang chuyển về Hệ thống → Module
kèm một dòng «… chưa mở được: cần …». Thanh trên của trang chính chép từ demo (logo, tab đang có, «Hệ thống» bên phải);
viên trạng thái trong trang suy từ `/api/tinh-nang`: xanh «Mọi dịch vụ ổn» khi mọi module của trang đã liên kết, vàng
«Chờ khoá» (bấm tới chỗ thêm khoá) khi có module chờ khoá, đỏ khi không đọc được. Trên điện thoại (≤ 1023 px, mốc
của demo) các tab chuyển xuống thanh dưới đáy. Thanh Hệ thống theo demo: «Quay lại» (về trang chính đầu tiên đang có;
chưa có trang chính nào thì là logo), rồi «AI ▾» (bảng xổ các tab con đang có: Tài khoản, Provider) và «Module» ở chỗ
ô «Tiện ích» của demo; trên điện thoại «AI» mở tờ nhỏ phía trên thanh dưới. Combo đủ điều kiện (≥ 2 nguồn AI đã liên kết) vẫn không hiện: backend đã có
(`/api/combo`, mục 2 «Combo»), giao diện ở Hệ thống → AI (NV221).

**Ô module** (lưới đều nhau như bàn cờ, chia khu theo `loai` có trong dữ liệu, xếp theo `loai_thu_tu`; khu đầu được
chọn sẵn; thẻ trắng viền mảnh bo góc như dòng Tiện ích của demo, ô đang chọn viền xanh 2px): ô biểu tượng, tên, viên
loại, viên trạng thái — **Chưa cài** · **Đã cài** (module cần khoá, chưa liên kết; hoặc «Đã cài — chờ liên kết» nếu
không có trường bắt buộc mà chưa chạy) · **Đang chạy** · **Có bản mới** · **Lỗi** —, mô tả cắt gọn và dải tài nguyên
(RAM thêm · đĩa · GPU · dung lượng tải; số chưa khai ghi «chưa đo»). Chân ô dùng nút biểu tượng của demo: **tải về** nền
đen = «Cài» (chưa có mã), trong suốt = «Cập nhật» (có bản mới); biểu tượng **xoá** = gỡ, bấm
hai lần (lần đầu nền đỏ nhạt và dải báo «bấm lần nữa»). Các nút là anh em của nút chọn ô, không lồng trong nó: một
cú bấm chỉ làm một việc, và bấm liền hai lần chỉ cài một lần. Công tắc bật/tắt của demo không vẽ (chưa có backend).
**Bảng chi tiết** (cột phải; trên điện thoại là tờ nhỏ giữa màn hình ở 390px) theo bảng của artifact «Sơ đồ Module web2api»
(bố cục trang — khu theo loại, ô bàn cờ, số bước cài — giữ nguyên), gọn và không lặp: tên (chữ có chân) + «Đóng»,
«phiên bản · loại» với MỘT viên trạng thái (**Đã cài** / **Chưa cài** / **Đang chạy** …), mã (id) nhỏ, «Bước cài n · mã X»
khi module nằm trong chuỗi phụ thuộc, mô tả MỘT câu ≤ 110 ký tự (phần còn lại gập sau «Xem đầy đủ»), **«Cần cài trước»**
(bấm được; «Không cần module nào khác.») và **«Được cần bởi»**; module chưa cài còn thấy «Xem kế hoạch cài» khi thiếu nền.
Dung lượng: module **đã cài** có MỘT con số lớn «72 KB đang chiếm trên đĩa» (đo trên đĩa), khung «Đo lúc … / Đo lại»
(chỉ đo khi bấm, gọi `POST /api/he-thong/do-tai-nguyen`) và khối **«Đang dùng»** — Đĩa / RAM / CPU / GPU, mỗi thứ một
dòng kèm nhãn nguồn (đo · ước lượng · chưa đo); module **chưa cài** có «Dung lượng cài thêm» và khối **«Cần có»**
(Đĩa gói trên git · RAM · GPU, thiếu số thì «chưa khai»), «Xin quyền» (đúng danh sách quyền hộp xác nhận cài hiện, trừ
phụ thuộc và khả năng; kèm «Gọi ra ngoài: <máy chủ>» và «Gói Python») và hướng dẫn từ `tai_nguyen.ghi_chu`. Không có khối
«sau khi cài…» ở module đã cài. Sau đó là «Cho AI dùng được» (mã `cung_cap`), mục của module, nút **«Cài»** /
**«Cập nhật»** / **«Gỡ»**.

**Khoá không nhập ở bảng này.** Module đã cài có trường bí mật bắt buộc (`kieu` là `bi_mat` / `danh_sach_bi_mat` và
`bat_buoc`) không có ô nhập và không có nút «Thêm khoá»: chỉ MỘT dòng liên kết «Cần khoá — tạo ở Bảo mật & người dùng»
(đã chạy thì «Khoá — quản lý ở Bảo mật & người dùng») tới `He-thong-Bao-mat.dc.html#khoa-module-<id>`. Module không cần
khoá thì cài là chạy (lõi nạp và liên kết ngay khi cài). Khối «Cấu hình» chỉ còn cho module có trường thường
(`chuoi`): ô chuỗi để trống hay không sửa thì **không gửi** — giá trị đã lưu (ví dụ `base_url` qua proxy) được giữ;
trường bí mật tuỳ chọn không hiện ở đây.

### Module

Mỗi module có **id** (ví dụ `gemini-api`) và **tiền tố model** (ví dụ `gemini`); model gọi dạng
`<tiền tố>/<tên model>`. Ba trạng thái, lõi suy từ đĩa chứ không từ danh sách gõ tay:

- **có trên git** — chưa có mã trên máy; việc làm với nó là **«Cài»**.
- **đã cài** — mã nằm trong `/data/modules/<id>/` (hoặc đi kèm ảnh): có trong `GET /api/modules`, gỡ được. Mọi
  thay đổi bản từ đây là **«Cập nhật»**.
- **đã liên kết** — có cấu hình hợp lệ (khoá…) và đang phục vụ `/v1` (`"da_cau_hinh": true`). Module khai trường
  `bat_buoc` mà chưa có khoá thì không được nạp, không có trong `/v1/models`, và `/v1/chat/completions` trả `404`
  nêu rõ «chưa có khoá». Module không có trường bắt buộc thì cài từ git xong là liên kết luôn.

**«Tính năng đang có»** — `GET /api/tinh-nang` (đòi hỏi khoá quản trị hoặc phiên web quản trị viên): mỗi module đã cài góp mã `loai` và các mã
`cung_cap` của nó; lõi đếm số module theo từng mã, tách **đã cài** (`kha_nang_da_cai`) và **đã liên kết**
(`kha_nang_lien_ket`), kèm thống kê theo loại (`loai`: `ma`, `ten`, `thu_tu`, `so_da_cai`, `so_da_lien_ket`), tab
riêng của module đã liên kết (`tab`, đường tương đối) và mục con module khai (`muc`, kèm `can`). Module từ xa được
tính là `loai: "ai"`, `cung_cap: ["chat"]` — đó chính là hợp đồng của nó (dịch vụ chat chuẩn OpenAI). Kèm
`mui_gio`: múi giờ khai bằng biến `TZ` (tên IANA đã kiểm, hoặc `null`) để Studio báo giờ hiện tại theo giờ nhà.

```bash
curl -s $W/api/tinh-nang
# {"modules": [{"id": "gemini-api", "loai": "ai", "cung_cap": ["chat", "anh", "video"], "da_lien_ket": true, ...}],
#  "loai": [{"ma": "ai", "ten": "AI", "thu_tu": 10, "so_da_cai": 1, "so_da_lien_ket": 1}],
#  "kha_nang_da_cai": {"ai": 1, "chat": 1, "anh": 1, "video": 1}, "kha_nang_lien_ket": {...}, "tab": [], "muc": [],
#  "mui_gio": "Asia/Ho_Chi_Minh"}
```

**Một hàm đánh giá cho cả khung lẫn module.** Mỗi dòng điều kiện có dạng `{can: [mã…], pham_vi: "lien_ket" |
"da_cai", toi_thieu: n}`. Bảng của khung (`DIEU_KIEN` trong `web/khung.js`):

| Tab / mục | Điều kiện hiện |
|---|---|
| Hệ thống → Module | luôn; trang đầu khi chưa cài gì |
| Hệ thống → AI, AI → Tài khoản | `can: ["ai"]`, `da_cai` |
| AI → Provider | `can: ["ai"]`, `da_cai` (chưa khoá thì tab rỗng chỉ chỗ thêm khoá) |
| AI → Combo | `can: ["ai"]`, `toi_thieu: 2` → hiện khi ≥ 2 module AI đã liên kết (đếm theo dữ liệu thật); backend ở `/api/combo`, tab ở Hệ thống → AI (NV221) |
| Studio (trang chính) và chế độ Chat | `can: ["chat"]`, `da_cai` |
| Chế độ Ảnh / Video | `can: ["anh"]` / `["video"]`, `da_cai` |
| Hệ thống → Tích hợp & công cụ | luôn (chỉ quản trị viên; cần thêm dòng `tich_hop` vào `navHeThong` trong `web/khung.js` — xem báo cáo NV39) |

Tab «chính» và chế độ của nó hiện khi module **đã cài**; **gọi được `/v1`** hay chưa là đúng dòng đó xét lại ở phạm
vi đã liên kết (`dungDuoc` trong `khung.js`, cùng hàm `thieu`) — chưa đủ thì trang hiện trạng thái rỗng chỉ chỗ thêm
khoá thay vì ẩn. Mục `muc` của module dùng đúng hàm đó (thêm điều kiện chính module phải đã liên kết). Thêm tính
năng mới của khung = thêm một dòng; thêm module mới = thả thư mục, không sửa khung.

#### Viết một module

Thư mục `modules/<id>/` gồm:

- `manifest.json`:
  - bắt buộc: `id` (chữ thường, số, `-`, `_`; 2–41 ký tự), `ten`, `mo_ta`, `loai`, `giao_thuc` (`openai`),
    `tien_to`, `truong_cau_hinh` (danh sách `{khoa, nhan, kieu, bat_buoc, mac_dinh, mo_ta}`; `kieu` là `chuoi`,
    `bi_mat` hoặc `danh_sach_bi_mat` — trường bí mật tự được lưu riêng và che), `tai_nguyen` (`ram_them_mb`,
    `dia_mb`, `gpu`, `mang_ra`, `ghi_chu` — `ghi_chu` hiện thành «Hướng dẫn» ở bảng chi tiết;
    số chưa đo để `null`);
  - `loai`: mã loại, **tập mở** (chữ thường, số, `_`; ví dụ `ai`, `app`, `nha`, `mang`). Lõi chỉ kiểm dạng mã,
    không giữ danh sách loại hợp lệ: thêm Home Assistant hay MikroTik là một thư mục module với `loai` riêng;
  - tuỳ chọn cho giao diện: `loai_ten` (tên hiển thị của loại, ví dụ `"AI"`; thiếu thì hiện chính mã),
    `loai_thu_tu` (số nguyên, nhỏ đứng trước — khu đầu tiên được chọn sẵn ở trang Module);
  - tuỳ chọn `cung_cap`: danh sách mã khả năng, **tập mở** (ví dụ `["chat", "anh", "video"]`). Giao diện dùng lời
    khai này để quyết tab/chế độ; định tuyến `/v1` vẫn dựa vào phương thức có thật trên lớp `Module`;
  - tuỳ chọn `muc`: tab con/mục của module, mỗi mục `{"id", "nhan", "can": [mã…]}` — mục hiện khi module đã liên
    kết **và** mọi mã trong `can` có ở ít nhất một module đã liên kết (`[]` = luôn hiện khi đã liên kết); trang
    Module nói rõ mục nào chưa mở và «cần thêm» gì. Ví dụ module nhà thông minh: `{"id": "hoc-hoi", "nhan": "Học
    hỏi", "can": []}` và `{"id": "dieu-khien", "nhan": "Điều khiển", "can": ["ai"]}`;
  - tuỳ chọn `phien_ban`, `yeu_cau_goi` (gói Python module cần import), `tab_web`
    (`{"nhan": "...", "trang": "web/<tệp>"}`).
- `module.py`: lớp `Module` với `__init__(manifest)`, `nap(cau_hinh)`, `async cai(cau_hinh)`, `async suc_khoe()`,
  `async dung()` (bắt buộc với mọi module). `async chat(body, stream)` bắt buộc khi `cung_cap` có `chat` (mở
  `/v1/chat/completions`; thiếu → `501`); `async models()` bắt buộc khi `cung_cap` có khả năng định tuyến theo
  `model` (`chat`, `anh`, `anh_sua`, `video`, `noi`, `nghe`, `nhung`, `xep_hang`) — module chỉ làm thiết bị/tri
  thức không phải khai hàm giả. Tuỳ chọn: `async anh(body)`
  (mở `/v1/images/generations`) và bộ ba `async video_tao(body)`, `async video_trang_thai(ma)`,
  `async video_noi_dung(ma)` (mở `/v1/videos`); `async noi(body)` (mở `/v1/audio/speech`, trả âm thanh nhị phân
  hoặc iterator để stream), `async nghe(yc)` (mở `/v1/audio/transcriptions`) và `async anh_sua(yc)` (mở
  `/v1/images/edits`); không có thì lõi trả `501`. Mã khả năng quy ước cho ba phương thức này trong `cung_cap`:
  `noi`, `nghe`, `anh_sua`. Hai đường nhận tệp đi bằng `multipart/form-data`: **lõi** đọc thân (trần
  `WEB2API_TEP_TOI_DA_MB`, dọn tệp tạm) và đưa module một `YeuCauDaPhan` — `.truong` (trường chữ; gửi một lần là
  chuỗi, có `[]` hoặc lặp là danh sách — đúng hình thân JSON), `.tep` (danh sách `TepTai(ten_truong, ten_tep,
  content_type, noi_dung)`, `image[]` thành `image`), `.tep_ten(ten)`; lõi đã kiểm phần bắt buộc của chuẩn
  (`file`; `image` và `prompt`). Tên tệp và kiểu khách khai là đầu vào không tin được. Model nào chỉ dùng cho một khả năng
  thì module gắn `"kha_nang": [mã]` vào mục của nó trong `models()` (Studio lọc model theo đó). Hợp đồng chi tiết ở
  đầu tệp `app/kham_pha.py` (trong đó `suc_khoe()` trả `{ok, base_url?, khoa: [...]}` theo thứ tự đã lưu; mỗi khoá gồm
  `khoa` dạng che, `ok`, `do_tre_ms`, `so_model`, `loi`, `dang_nghi_den` và các trường tuỳ chọn: thứ tự `thu_tu` từ 1,
  `dang_dung` là khoá phục vụ yêu cầu gần nhất, lần dùng cuối `dung_cuoi`, số lần 429 `so_429`, `lan_429_cuoi`, và
  `han_muc`: danh sách `[{"ten", "da_dung", "toi_da", "hoi_luc", "trang_thai", "ma"}]`; `toi_da` chỉ điền khi nhà cung
  cấp báo trần thật, và khi ấy `da_dung` là mức đã dùng cùng kỳ với trần đó — giao diện vẽ thanh «còn lại / trần», không
  có trần thì chỉ hiện chữ «đã dùng N lượt» + trạng thái; trạng thái phân loại bằng mã HTTP: `dung_duoc`, `het_han_muc`,
  `bi_tu_choi`, `chua_ro`);
  module mẫu thật: `modules/gemini-api/`. Module ghi kênh nhật ký riêng bằng `from app import nhat_ky; nhat_ky.ghi(kenh, muc, tom_tat, ms=None, **them)` (kênh là mã mở dạng `[a-z][a-z0-9_]*`, không cần khai trước; hàm không bao giờ ném lỗi, tự che chuỗi dạng khoá). Module cần địa chỉ gọi lại (OAuth/webhook) gọi `app.dia_chi.dia_chi_hien_tai(request)`: trả về URL gốc công khai (ưu tiên giá trị đã đặt, biến `WEB2API_PUBLIC_URL`, hoặc suy ra từ Host). Địa chỉ suy ra là do KHÁCH gửi (Host): module gửi địa chỉ gọi lại cho bên thứ ba (OAuth) thì dùng `app.dia_chi.lay_thong_tin_dia_chi(request)` và từ chối khi `dang_doan` là `true`. **Bộ chuyển đổi của module**: module tự đổi
  yêu cầu/trả lời giữa chuẩn OpenAI của lõi và API của nhà cung cấp; dùng lại `app.chuyen_tiep.ChuyenTiepOpenAI`
  khi nhà cung cấp đã nói chuẩn OpenAI, truyền các điểm riêng làm tham số (`ten`, `tien_to`, `base_url`, `khoa`, `doi_id_model`,
  `phan_loai_loi`, `kha_nang`) — bộ chuyển tiếp tự điền các trường bộ đếm trên từ bộ đếm trong bộ nhớ (kể từ
  lần khởi động hoặc lưu cấu hình gần nhất), `toi_da` luôn `null` vì API kiểu OpenAI không cho hỏi hạn mức còn lại.

  **Làm mới danh sách model tự động (NV102)**: Phương thức tuỳ chọn `async lam_moi_model(self) -> None` — module tự lấy lại danh sách model từ nguồn THẬT của nó (xoá/làm hết hạn đệm rồi gọi lại nguồn, ném ngoại lệ khi nguồn lỗi; lõi không đọc kết quả mà gọi `models()` ngay sau đó). Khi cấu hình/thêm khoá module thành công (`POST /api/modules/{id}/cai`), lõi tự động kích hoạt tác vụ nền làm mới model và phản hồi có thêm `model_dang_lay: true`. Vòng nền `VongLamMoiModel` chạy định kỳ mỗi `WEB2API_CHU_KY_MODEL_GIO` (mặc định 3 giờ, kẹp 1..24 giờ) để tự động cập nhật danh sách model của mọi module có phương thức này.

  **Quy tắc sổ model (`model_so.json`) và model bổ sung (`model_bo_sung/`)**:
  - Tệp sổ `<WEB2API_DATA>/model_so.json` (quyền 0600) lưu lịch sử xuất hiện của model: model có mặt được đánh dấu `con=True, vang=0`; vắng mặt 1 chu kỳ vẫn `con=True, vang=1` (tránh lỗi mạng nhất thời); vắng từ 2 chu kỳ liên tiếp (`SO_CHU_KY_VANG = 2`) mới đánh dấu `con=False`. Khi model xuất hiện trở lại sẽ khôi phục `con=True, vang=0`. Danh sách model từ module trả về rỗng được hiểu là «không có thông tin» (không làm tăng `vang`, không đổi trạng thái). Lựa chọn bật/tắt trong `model.json` của chủ máy được giữ nguyên tuyệt đối (không tự bật lại model đã tắt). Giới hạn tối đa 500 model/module (cắt ngắn kèm cảnh báo). Mã model và nhãn từ nhà cung cấp là dữ liệu không tin cậy (kiểm tra chuẩn hoá độ dài ≤ 128 cho mã, ≤ 80 cho nhãn, loại trừ ký tự điều khiển/ngắt dòng).
  - Bảng model bổ sung do chủ máy khai báo bằng dữ liệu: lưu tại `<WEB2API_DATA>/model_bo_sung/<id>.json` (thư mục 0700, tệp 0600) với khuôn `{"models": [{"id": "...", "nhan": "..."}]}`, tối đa 100 mục, cho phép thêm model mới cho nhà cung cấp không có nguồn danh sách công khai mà không phải sửa mã.

  **Chuẩn phân loại lỗi của lõi (LÕI ĐẶT CHUẨN, MODULE ĐỔI THEO)**: module có thể cài hook tuỳ chọn
  `phan_loai_loi(ma: int, loi: dict, boi_canh: dict) -> str | None`. `loi` là từ điển lỗi đã che khoá
  `{"error": {"message", "type", "code"}}` (module có thể bổ sung gợi ý vào thông điệp); `boi_canh` chứa
  `{"viec", "khoa", "model"?, "kha_nang"?, "su_kien"?}`. Nếu hook trả `None` hoặc module không cài hook, lõi tự
  phân loại mặc định theo mã HTTP (429 → `het_han_muc`, 401/403 → `khoa_hong`, 5xx → `may_chu_loi`, còn lại →
  `khong_ro`). Mã lạ hoặc hook ném ngoại lệ đều được coi là `khong_ro` (không vỡ tiến trình).

  | Loại lỗi chuẩn | Ý nghĩa | Hành vi của lõi |
  |---|---|---|
  | `khoa_hong` | Khoá sai, hết hạn, bị thu hồi (401/403) | Cho khoá nghỉ 1 giờ (3600s), xoay sang khoá kế tiếp. Nếu là khả năng tốn tiền (ảnh/video): nghỉ 24 giờ cho riêng việc đó. |
  | `het_han_muc` | Hết hạn mức / rate limit (429) | Nghỉ theo `Retry-After` (mặc định 60s, trần 10 phút), xoay khoá kế. Khả năng tốn tiền chưa từng thành công: nghỉ 24 giờ. |
  | `khong_co_o_khoa` | Model hoặc tính năng không được cấp cho khoá | Chat: ghi sổ cặp (khoá, model) nghỉ 6 giờ, xoay khoá kế (khoá vẫn phục vụ model khác). Khả năng: nghỉ 24 giờ. |
  | `yeu_cau_sai` | Yêu cầu của khách không hợp lệ | Trả ngay lỗi cho khách, không đổi khoá, không phạt khoá. |
  | `may_chu_loi` | Máy chủ nhà cung cấp lỗi (5xx) hoặc đứt mạng | Thử thêm đúng một khoá dự phòng. |
  | `chan_vung` | Máy chủ bị chặn vùng địa lý | Lỗi hạ tầng máy chủ: trả ngay cho khách, không đổi khoá, không phạt khoá. |
  | `khong_ro` | Chưa rõ do khoá hay do yêu cầu | Lõi dùng thuật toán so sánh giữa các khoá để phân xử (400 và 404). |
- Tuỳ chọn `web/`: giao diện riêng, phục vụ ở `/m/<id>/` khi module đã cài (kể cả lúc chưa liên kết); thanh trên
  có tab của nó khi module đã liên kết.

#### Chuẩn thiết bị và ứng dụng (`thiet_bi`)

Chuẩn `thiet_bi` hợp nhất việc điều khiển thực thể (đèn, công tắc, cảm biến, camera, máy chủ, cổng mạng…) từ nhiều module khác nhau vào một giao thức duy nhất. Lõi không chứa tên phần cứng hay dịch vụ cụ thể nào; quy chuẩn chi tiết cho người viết module được quy định tại [CHUAN-MODULE.md](CHUAN-MODULE.md).

Mỗi thực thể mang định danh `<tien_to>.<tên>`, danh sách tính năng hỗ trợ (`tinh_nang`), và mức rủi ro hiệu lực (`doc`, `ghi`, hoặc `nguy_hiem`). Theo nguyên tắc đóng khi lỗi: nếu module không khai báo hoặc khai báo mức rủi ro không hợp lệ, lõi mặc định coi là `nguy_hiem` (module chủ động khai `doc`/`ghi` để hạ). Các hành động có mức độ nguy hiểm được kiểm soát chặt chẽ: quản trị gọi cần xác nhận (`xac_nhan: true`), trong khi ứng dụng khách (khoá khách có phạm vi `thiet_bi:ghi`) sẽ được đưa vào hàng chờ phê duyệt (`/api/phe-duyet`) để quản trị duyệt trước khi thực thi.

**Cách ly thực thể mới và thay đổi tính năng (SEC-004):** Khi một thực thể mới xuất hiện, thực thể cũ chưa có trong `da_xac_nhan`, hoặc thay đổi danh sách/cấu trúc `tinh_nang` (so sánh qua chuỗi băm SHA-256 `bam_tinh_nang`), lõi tự động nâng mức rủi ro hiệu lực lên `nguy_hiem` cho tới khi quản trị viên xác nhận thực thể qua `POST /api/thiet-bi/{id}/xac-nhan` hoặc đặt lại rủi ro qua `PUT /api/thiet-bi/{id}/rui-ro`. Danh sách thực thể đã xác nhận cùng mã băm được lưu bền vững tại `<WEB2API_DATA>/thiet_bi.json`. Ngoại lệ (bản Rust): mục module khai `dung_ngay: true` thì không phải chờ xác nhận. Hiện có đèn, quạt, loa, tivi, điều hoà và các công cụ chỉ tra cứu hay tính toán. Lõi bỏ qua lời khai này với mục `nguy_hiem`, mục của bên thứ ba và mục `doc` có việc không phải đọc; mức quản trị đã nâng vẫn giữ.

**Kiểm soát tham số và bảo mật thông tin (SEC-004):**
- **Lược đồ tham số:** Lõi kiểm tra nghiêm ngặt `tham_so` của hành động trước khi gọi module (`kiem_tra_tham_so`): kiểm tra kiểu, trường bắt buộc, giá trị `minimum`/`maximum`, `enum`, và từ chối trường lạ nếu lược đồ đặt `additionalProperties: false` (trả `400 invalid_request` nếu sai lệch); hàm `_than_json` toàn cục từ chối mọi số NaN và Infinity.
- **Làm sạch tham số bí mật:** Không dùng danh sách từ khoá đoán; tuân theo nguyên tắc khai báo: tham số được khai `bi_mat: true` trong lược đồ (kể cả thuộc tính lồng nhau hoặc phần tử mảng `items`) sẽ được che dạng `…che` khi ghi nhật ký kiểm toán. Mọi tham số không khai báo trong lược đồ sẽ chỉ được ghi tên trường và độ dài ký tự (`…che(độ dài N)`), không bao giờ ghi giá trị thô ra nhật ký.

**Chống nghẽn hàng chờ và giới hạn tần suất (SEC-004):**
- **Hàng chờ phê duyệt:** Trần số lượng mục đang chờ được giới hạn bởi `WEB2API_PHE_DUYET_TRAN_SO_MUC` (toàn cục, mặc định 100 mục) và `WEB2API_PHE_DUYET_TOI_DA_MOI_KHOA` (theo từng khoá/danh tính đề xuất, mặc định 10 mục; vượt trần trả `429`). Hàng chờ tự động loại trùng theo bộ `(khoá, thực thể, hành động)`: nếu cùng khoá đề xuất hành động trên cùng thực thể đang chờ duyệt: nếu nội dung (tham số, lý do, băm) y hệt thì trả lại mục cũ kèm mã 202; nếu nội dung thay đổi thì huỷ mục cũ và cấp ID mới nhằm chống tấn công TOCTOU / ghi đè tham số sau khi quản trị đã xem; tuyệt đối không trả ID mục duyệt của khoá A cho khoá B. Kích thước tham số có trần 8 KB.
- **Phê duyệt an toàn:** Tại thời điểm quản trị gọi `POST /api/phe-duyet/{id}/duyet`, lõi kiểm tra lại thực thể, tính năng, hành động, lược đồ tham số và băm trạng thái lưu lúc tạo (`bam_trang_thai` gồm thực thể, tính năng, hành động, tham số): nếu thực thể bị gỡ hoặc thay đổi bất kỳ thành phần nào trong băm trạng thái, hành động bị từ chối với mã `409 conflict` và huỷ mục duyệt mà không gọi module.
- **Trần tần suất thao tác:** Giới hạn tối đa `WEB2API_THIET_BI_TRAN_LUOT` hành động trong cửa sổ trượt 5 giây cho mỗi khoá (burst limit, mặc định 8 lệnh/5 giây) và `WEB2API_THIET_BI_TRAN_PHUT` hành động mỗi phút cho mỗi cặp (khoá/danh tính, thực thể) (mặc định 30, vượt trần trả `429`).

**Ngữ cảnh gọi và MỘT cổng gọi khả năng duy nhất (SEC-002):**
Mọi lời gọi khả năng module từ các luồng nghiệp vụ chuẩn của lõi đều đi qua cổng thống nhất: `app.goi_kha_nang.goi(module, kha_nang, *args, ngu_canh=None, **kw)`. Cổng này đảm bảo:
1. Khả năng được gọi phải nằm trong `cung_cap` của module và thuộc tập hợp đồng `HOP_DONG_KHA_NANG` (`app/kham_pha.py`).
2. Kiểm tra phạm vi truy cập theo ngữ cảnh (`ContextVar NGU_CANH` từ `app/ngu_canh.py`). Thiếu ngữ cảnh hoặc thiếu danh tính trong lời gọi nội bộ lập tức bị từ chối với mã `403 missing_context` (đóng khi lỗi).
3. Mọi hành động thiết bị đi qua cổng đều dùng chung bộ kiểm soát rủi ro, giới hạn tần suất và hàng chờ phê duyệt (`thuc_hien_hanh_dong_loi`).
4. Ghi sổ kiểm toán kênh `quan_tri`/`thiet_bi` với danh tính và `nguon` (`"nguoi"`, `"ai"`, `"tu_dong"`, `"kenh"`) do lõi đóng dấu độc quyền (các lời gọi qua API/giao diện HTTP luôn được lõi gán cứng `nguon="nguoi"`, người gọi không thể giả mạo `nguon`). Riêng kênh `goi_kha_nang` ghi nhận cảnh báo khi bị từ chối phạm vi (403) hoặc thao tác ghi/nguy hiểm (`anh_sua`, `video_tao`), không ghi từng lần gọi đọc/chat thông thường để tránh làm tràn nhật ký.
5. **Ngoại lệ kỹ thuật được kiểm soát riêng:** Một số đường gọi đặc thù của lõi gọi trực tiếp module không qua `goi` do yêu cầu kiến trúc (đều có cơ chế xác thực/cô lập riêng): `thiet_bi.py` (~682 khi quản trị duyệt yêu cầu trong hàng chờ, gọi trực tiếp `m.thuc_hien` sau khi đã kiểm tra xác thực QT, rủi ro, băm trạng thái và lược đồ tham số); `tuyen.py` xử lý ảnh trong `/v1/responses` (`m.anh`/`m.anh_sua` sau khi đã xác thực V1_AUTH và kiểm tra phạm vi); `quy_trinh.py` fan-out tìm kiếm đa nguồn song song (`m.tim_kiem(...)` qua `asyncio.gather`) với việc kiểm tra chuẩn lỗi và đóng cờ `nguon_ngoai`; `tri_thuc.py` gọi `m.muc_luc(...)` phục vụ phân tầng tri thức; `novnc.py` gọi `m.trinh_duyet_*` gắn với tiến trình noVNC; và `combo.py` điều phối gọi module con.
6. **Quy tắc đóng khi thiếu ngữ cảnh:** Mọi lời gọi quy trình phễu tri thức (`app/quy_trinh.py`) hay lời gọi khả năng qua cổng `goi` khi chạy thiếu ngữ cảnh thực thi (`NGU_CANH` là None) đều lập tức bị từ chối với mã `403 missing_context` (lõi không tự ý bịa ngữ cảnh nội bộ ngoài HTTP).

**Bus sự kiện SSE** (`GET /api/thiet-bi/su-kien` nghe, `POST /api/thiet-bi/su-kien` gửi) được bảo vệ theo SEC-003: phạm vi đã TÁCH — `thiet_bi:su_kien` là quyền GỬI, `thiet_bi:su_kien_doc` là quyền NGHE (tương thích: khoá có `*` hoặc `thiet_bi:su_kien` vẫn nghe được). Lõi đóng dấu trường `nguon` (danh tính người gửi) vào mọi sự kiện; sự kiện phải nhắm thực thể đang tồn tại trong danh mục lõi; `gia_tri` ≤ 4 KB sau serialize và độ sâu ≤ 4; sự kiện phê duyệt (`phe_duyet*`) chỉ phát tới quản trị. Vòng phát kiểm lại khoá mỗi 15 giây (`WEB2API_SSE_KIEM_LAI_KHOA_GIAY`); trần người nghe theo danh tính 8 (`WEB2API_SSE_NGHE_TOI_DA_MOI_DANH_TINH`) và toàn cục 256 (`WEB2API_SSE_NGHE_TOI_DA_TOAN_CUC`) — vượt trả `429` kèm `Retry-After`.

```mermaid
flowchart LR
  TC["Thực thể<br/>(id, loai, rui_ro)"] --> HD["Hành động<br/>(tinh_nang)"]
  HD -->|rui_ro: doc / ghi| TH["Thực hiện ngay"]
  HD -->|rui_ro: nguy_hiem + khách| HC["Hàng chờ phê duyệt<br/>(/api/phe-duyet)"]
  HC -->|Quản trị duyệt| TH
```
 
##### Công cụ cho AI (`GET /api/cong-cu`)
 
Biến các thực thể và hành động của chuẩn `thiet_bi` thành danh sách công cụ (tools) chuẩn OpenAI function-calling để các mô hình AI hoặc ứng dụng bên ngoài sử dụng:
 
- **Mỗi cặp (loại thực thể × hành động) là MỘT tool** (không tạo tool theo từng thực thể để tránh làm quá tải ngữ cảnh).
- **Phân quyền và bảo mật**:
  - Yêu cầu xác thực `V1_AUTH` và phạm vi `thiet_bi:doc` hoặc `thiet_bi:ghi` (khoá khách thiếu phạm vi trả `403`, không có khoá trả `401`).
  - Khoá chỉ có quyền đọc (`thiet_bi:doc`) chỉ thấy các công cụ có mức rủi ro `doc`. Khoá có quyền ghi (`thiet_bi:ghi`) hoặc quản trị thấy thêm các công cụ `ghi` và `nguy_hiem`.
  - Mô tả công cụ (`description`) chỉ ghép từ các trường có cấu trúc (`loai`, `hanh_dong`, `rui_ro`), không chèn văn bản tự do hay tên thực thể từ nguồn ngoài để ngăn ngừa triệt để tấn công prompt injection.
  - Công cụ có mức rủi ro `nguy_hiem` ghi rõ yêu cầu phê duyệt trong `description`, và lược đồ tham số (`parameters`) **không bao giờ** chứa trường `xac_nhan` (mô hình AI không được phép tự xác nhận).
- **Định dạng phản hồi**:
  ```json
  {
    "object": "list",
    "nguon_ngoai": true,
    "data": [
      {
        "type": "function",
        "function": {
          "name": "den_bat",
          "description": "Thực hiện hành động «bat» cho thực thể loại «den» (mức rủi ro: ghi).",
          "parameters": {
            "type": "object",
            "required": ["thuc_the"],
            "properties": {
              "thuc_the": {"type": "string", "description": "id thực thể, lấy từ GET /api/thiet-bi"},
              "tham_so": {"type": "object"},
              "ly_do": {"type": "string"}
            },
            "additionalProperties": false
          }
        },
        "x_web2api": {
          "loai": "den",
          "hanh_dong": "bat",
          "rui_ro": "ghi"
        }
      }
    ],
    "tong": 1,
    "bi_cat": false
  }
  ```
- **Trần số lượng**: Tối đa 128 công cụ; nếu vượt trần, danh sách sẽ được cắt còn 128 và phản hồi trả về `bi_cat: true`. Hỗ trợ tham số truy vấn `?loai=` để lọc công cụ theo loại thực thể cụ thể.
- **Giao diện**: khối «Công cụ cho AI» ở trang `He-thong-Tich-hop.dc.html` (Hệ thống → Tích hợp & công cụ) liệt kê chỉ xem theo module (tên, mô tả, mức rủi ro).


Module cần gói Python mà ảnh lõi không có thì bị **từ chối nạp** với thông báo nêu tên gói — lõi không tự cài gói
lúc chạy; khi đó làm **module từ xa**. Một module hỏng chỉ báo lỗi của riêng nó; cài đè một bản mới hỏng thì
web2api **hoàn về bản cũ**. Sửa tay tệp trong `/data/modules/` thì nạp lại không cần khởi động:

```bash
curl -s -X POST -H "Authorization: Bearer $K" $W/api/modules/nap-lai    # {"them": [], "doi": [], "go": [], "loi": []}
```

Module đã cài nhưng chưa có cấu hình thì liên kết bằng `POST /api/modules/<id>/cai` với thân
`{"cau_hinh": {...}}` (module không cần cấu hình: `{"cau_hinh": {}}`). Cấu hình đã lưu mà thiếu trường `bat_buoc`
(ví dụ tệp bí mật bị mất) thì lõi không nạp module — coi như chưa liên kết.

### Nguồn module từ git

1. Người viết module đặt module vào kho git của dự án, thư mục `modules/<id>/`, đẩy lên nhánh `main`.
2. web2api thăm dò git (mặc định mỗi 300 giây; mỗi lần bình thường là **1 yêu cầu** có điều kiện, trả 304 khi không
   đổi) và báo **«có module mới»** / **«có bản mới»**: `GET /api/modules/thong-bao` (quản trị) trả danh sách kèm
   `loai`, `cung_cap`, `tai_nguyen`, `yeu_cau_goi` và `dung_luong` (byte, cộng từ cây git); `GET /api/modules` (mở)
   có số `thong_bao_so` để mục «Module» hiện chấm đỏ.
3. Quản trị bấm «Cài» ở ô của module (hoặc `POST /api/nguon-git/cai/<id>`) — **không cần khoá API**. web2api tải
   đúng phiên bản đã báo, kiểm toàn vẹn từng tệp, đặt vào `/data/modules/<id>/` và nạp nóng.

**Lần đầu thêm nguồn git thì soạn sẵn yêu cầu duyệt cho module đang có**: ở lần đồng bộ thành công đầu tiên của
một nguồn, web2api tải về một lần mọi module đã có mã trên máy mà git có bản khác — dù `tu_dong` tắt — nhưng
**không chạy** bản đó: giữ lại chờ quản trị duyệt (xem «Cập nhật module và duyệt quyền») và ghi lý do vào `ghi_chu`.
Module **mới** trên git không tự cài. Giữ mọi chốt: commit chưa ký khi bật `yeu_cau_chu_ky` thì không tải; bản vừa
gỡ không cài lại. Dấu «đã đồng bộ» là commit lưu trong `nguon_git_trang_thai.json`.

Kho `TriTue2011/web2api` đang **public** nên web2api đọc **ẩn danh**. `docker-compose.yml` đặt sẵn kho này; các
biến môi trường chỉ được dùng khi **chưa** lưu cấu hình qua trang hoặc API. Sửa ở Hệ thống → Module → «＋ Thêm
module» → «Từ git», hoặc:

```bash
curl -s -X PUT -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
  -d '{"repo": "TriTue2011/web2api", "nhanh": "main", "thu_muc": "modules", "chu_ky_giay": 300, "tu_dong": false, "yeu_cau_chu_ky": false}' \
  $W/api/nguon-git
curl -s -H "Authorization: Bearer $K" $W/api/nguon-git      # cấu hình + trạng thái đồng bộ
```

| Trường | Mặc định | Ý nghĩa |
|---|---|---|
| `repo` | — | Kho dạng `chủ/kho`. Chỉ đọc qua `https://api.github.com`. |
| `nhanh` | `main` | Nhánh theo dõi. |
| `thu_muc` | `modules` | Thư mục chứa module trong kho. |
| `chu_ky_giay` | `300` | Khoảng thăm dò. 300 giây/lần chỉ tốn 12 yêu cầu/giờ. |
| `token` | không có | Chỉ cho kho riêng tư hoặc nâng hạn mức; lưu 0600, không trả lại; gửi `""` để xoá. |
| `tu_dong` | `false` | Bật thì web2api tự cài module **mới**; bản mới của module đã cài chỉ được tải về giữ chờ duyệt. |
| `yeu_cau_chu_ky` | `false` | Bật thì chỉ **tự** cài khi commit được GitHub xác minh chữ ký. |

Gửi lại `PUT /api/nguon-git` (thân `{}`) để thăm dò **ngay**. Hạn mức GitHub ẩn danh là 60 yêu cầu/giờ/IP;
web2api đọc số còn lại sau mỗi phản hồi, còn dưới 10 thì giãn nhịp tới giờ đặt lại (`han_muc_con`, `reset_luc`).
**Tự cài** (`tu_dong: true`) không chạy khi commit chưa ký (nếu bật `yeu_cau_chu_ky`), và không bao giờ thay mã
module **đã cài**: bản mới (xin thêm quyền hay chỉ đổi mã) được giữ chờ duyệt — các trường hợp này hiện trong
`ghi_chu` để quản trị xem và cài tay (xem «Cập nhật module và duyệt quyền»).

### Nhiều nguồn git

Ngoài nguồn chính (cấu hình một-repo ở `PUT /api/nguon-git`, luôn có id `"chinh"`), web2api cho phép thêm
nhiều nguồn git phụ — ví dụ giữ nguồn của chủ kho và thêm kho riêng của mình cùng lúc. Cấu hình cũ một-repo
vẫn đọc được và tự thành danh sách một phần tử (không bắt cấu hình lại).

- Mỗi nguồn có `id` ngắn (chữ thường, số, `-`, `_`; `"chinh"` dành riêng cho nguồn cấu hình cũ), `repo`,
  `nhanh`, `thu_muc`, `chu_ky_giay`, `tu_dong`, `yeu_cau_chu_ky` — cùng bộ kiểm `kiem_repo`/`_duong_an_toan`/SSRF
  như nguồn chính. `tu_dong` mặc định **tắt** cho nguồn mới.
- Mỗi nguồn thăm dò **riêng**; lỗi hoặc hết hạn mức của nguồn này không chặn nguồn kia. `tu_dong` và
  `yeu_cau_chu_ky` tính theo từng nguồn.
- Module cài từ git ghi `nguon_id` vào `.nguon.json`. Hai nguồn có module trùng id → **không tự đè nhau**:
  cài từ nguồn thứ hai bị từ chối `409`; cập nhật từ đúng nguồn cũ vẫn được.
- Xoá nguồn không gỡ module đã cài: module vẫn chạy, không còn cập nhật từ nguồn ấy; `GET /api/modules`
  hiện `nguon_trang_thai` là «nguồn đã gỡ».
- Token theo nguồn: nguồn `"chinh"` dùng `WEB2API_GITHUB_TOKEN`/`WEB2API_GIT_TOKEN` hoặc bí mật đã lưu;
  nguồn phụ dùng biến `WEB2API_GITHUB_TOKEN_<ID>` / `WEB2API_GIT_TOKEN_<ID>` (ID viết hoa) hoặc bí mật riêng
  `_nguon_git_<id>` (lưu 0600, thu hồi độc lập).

| Đường | Ý nghĩa |
|---|---|
| `GET /api/nguon-git/nguon` | Danh sách nguồn: `{"nguon": [{id, repo, nhanh, thu_muc, chu_ky_giay, tu_dong, yeu_cau_chu_ky, token (che), so_module, commit, loi}]}`. |
| `POST /api/nguon-git/nguon` | Thêm nguồn: thân `{id, repo, nhanh, thu_muc, chu_ky_giay, tu_dong, yeu_cau_chu_ky[, token]}`; trùng id → 409. |
| `PUT /api/nguon-git/nguon/{id}` | Sửa nguồn phụ (trừ id); không có → 404. |
| `DELETE /api/nguon-git/nguon/{id}` | Xoá nguồn phụ (giữ module đã cài); không có → 404. |

Cả bốn đường đều là đường quản trị (không khoá → 401, khoá khách → 403).

### Cập nhật module và duyệt quyền (chống «rug-pull»)

Kho module bị chiếm (hoặc người viết đổi ý) có thể đẩy một commit mới cho module đã được tin, lén thêm quyền
nhạy cảm — đặc biệt `nhan_cookie` (nhận cookie đăng nhập của người dùng theo tên miền), `cung_cap` (khả năng mới),
`yeu_cau_goi` (gói Python cần cài). Cổng chữ ký (`yeu_cau_chu_ky`) chỉ xác thực *ai* ký; đây là tầng khác: xác thực
nội dung *đòi quyền gì*.

Khi cài/cập nhật một module **đã cài**, web2api so sánh QUYỀN giữa manifest đang cài và bản mới
(`app/quyen_module.py:diff_quyen`, hàm thuần): từng mã `cung_cap`, từng tên miền `nhan_cookie`, từng gói
`yeu_cau_goi`, từng mục `tai_nguyen.mang_ra` — và mọi **trường lạ chưa biết đều được coi là quyền** (mặc định
đóng, không danh sách trắng tên). Riêng `tai_nguyen` (trừ `mang_ra`) phân ba loại theo cấu trúc giá trị để
bớt báo động giả: (1) `ghi_chu` là chữ mô tả cho người đọc — không phải quyền, không so sánh; (2) số tài nguyên
không âm (`dia_mb`, `ram_them_mb`…) — chỉ **tăng** so với bản cũ mới là quyền thêm (mục diff nêu
`{"loai": "tai_nguyen", "ten": ..., "tang_tu": <số cũ>, "tang_len": <số mới>}`; giảm/bằng thì qua tự do);
(3) mọi khoá khác chưa biết (kể cả kiểu bất thường: chuỗi thay số, số âm, bool, số quá lớn) — vẫn là quyền.
Chỉ phần **thêm** mới cần duyệt; bớt quyền được qua tự do.

- Bản mới xin thêm quyền → **không kích hoạt**, bản cũ tiếp tục chạy nguyên trạng; `POST /api/nguon-git/cai/<id>`
  trả `409` với `{"ma": "can_duyet_quyen", "diff": {"them": [...], "bot": [...]}, "sha_commit": ...}` và ghi một
  dòng cảnh báo ở kênh nhật ký `he_thong`. Yêu cầu chờ duyệt được lưu (nguyên tử, quyền 0600) gắn với đúng SHA
  commit và băm của diff.
- Quản trị duyệt bằng **chính đường cài**, thân JSON `{"chap_nhan_quyen_them": [<đúng danh sách «them» đã xem>],
  "sha_commit": "<đúng SHA đã xem>"}`. Duyệt phải **khớp chính xác**: SHA đổi (kho đẩy tiếp commit mới sau khi bạn
  xem diff) hoặc diff đổi → duyệt cũ mất hiệu lực, trả 409, không áp dụng gì (chống TOCTOU).
- Đường `tu_dong` (và lần đồng bộ đầu): mọi bản mới của module **đã cài** đều **giữ lại chờ duyệt**, kể cả bản
  chỉ đổi mã, không xin thêm quyền — mã chạy trong tiến trình lõi, nên đổi mã là đổi điều module làm được. Duyệt bằng
  nút «Cập nhật» (cài thường) hoặc thân `{"chap_nhan_quyen_them": [], "sha_commit": "<SHA>"}`; kích hoạt xong thì
  yêu cầu chờ duyệt cũ được dọn. Tự cài chỉ áp cho module **mới**.
- **Cài mới (chưa có bản cũ)**: luôn yêu cầu bước xác nhận tường minh để chủ máy kiểm tra repo, commit và quyền module xin:
  - Lượt 1: `POST /api/nguon-git/cai/<id>` (không thân hoặc `xac_nhan: false`) trả `409` kèm `{"ok": false, "ma": "can_xac_nhan_cai_moi", "id": "...", "repo": "...", "sha_commit": "...", "phien_ban": "...", "quyen": [...], "ma_xac_nhan": "..."}`. Máy chủ chưa cài mã, sinh mã xác nhận ngẫu nhiên (sống ngắn, mặc định 300 giây qua `WEB2API_XAC_NHAN_CAI_GIAY`), chỉ lưu băm SHA-256 trong bộ nhớ.
  - Lượt 2: Quản trị gửi `POST /api/nguon-git/cai/<id>` với thân JSON `{"xac_nhan": true, "ma_xac_nhan": "<mã 1 lần>"}`. Đúng mã (so bằng `hmac.compare_digest`), đúng commit và còn hạn thì module mới được cài đặt, mã bị xoá ngay sau khi dùng. Mã sai, hết hạn hoặc commit bị thay đổi đều trả `409`.

```bash
# Lượt 1: yêu cầu cài mới -> nhận mã xác nhận và quyền xin
curl -s -X POST -H "Authorization: Bearer $K" $W/api/nguon-git/cai/echo
# Lượt 2: xác nhận cài với mã nhận được
curl -s -X POST -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
  -d '{"xac_nhan": true, "ma_xac_nhan": "<ma_xac_nhan>"}' \
  $W/api/nguon-git/cai/echo

# Cập nhật module đã cài (nếu xin thêm quyền):
curl -s -X POST -H "Authorization: Bearer $K" $W/api/nguon-git/cai/echo   # 409 can_duyet_quyen nếu xin thêm quyền
curl -s -X POST -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
  -d '{"chap_nhan_quyen_them": [{"loai": "cung_cap", "ten": "chat"}], "sha_commit": "<sha>"}' \
  $W/api/nguon-git/cai/echo
```

### Phụ thuộc giữa các module (`can_module`)

Một module có thể cần module khác mới chạy đầy đủ — ví dụ các module provider web đều cần Trình duyệt từ xa
(noVNC) để đăng nhập tay và lấy cookie. Người viết module khai trong `manifest.json`:

```json
"can_module": ["vnc-xa"]
```

Luật kiểm manifest: danh sách id không trùng, mỗi id đúng mẫu id module, không được chứa chính id của mình —
sai thì module bị từ chối lúc nạp (lý do ghi ở trường `loi` của `GET /api/modules/catalog`). Trường này là
**quyền**: bản cập nhật thêm id vào `can_module` phải qua cổng duyệt quyền như thêm `cung_cap` (diff hiện
`{"loai": "can_module", "ten": "<id>"}`); bớt đi thì qua tự do.

Lõi **không nhắc tên module cụ thể nào** — `can_module` là dữ liệu khai báo mở, id lạ hiện nguyên mã.
Đếm tham chiếu được suy từ manifest các module đã cài (không có kho đếm riêng nên không bao giờ lệch):

- **Cài** (`POST /api/nguon-git/cai/<id>`): module mới cài mà cái cần chưa có → cài vẫn thành công, phản
  hồi thêm `can_module_thieu: ["<id>"]` để **đề nghị** cài — không tự cài lén, vẫn qua xác nhận của quản trị.
  `GET /api/modules` và `GET /api/modules/catalog` nêu `can_module` của từng module để giao diện hiện.
- **Gỡ cái đang được cần** (`DELETE /api/modules/<id>`): còn module đã cài nào khai cần nó → `409`
  `{"ma": "module_dang_duoc_can", "dang_duoc_can_boi": ["<id>"]}` — chưa gỡ gì cả, phải gỡ các module
  đang cần nó trước.
- **Gỡ provider cuối cùng**: module chung mà nó cần nay không còn ai cần → phản hồi gỡ có
  `hoi_giu_phu_thuoc: ["<id>"]` để giao diện **hỏi** quản trị giữ hay gỡ theo — lõi không tự quyết
  (biết đâu quản trị còn muốn dùng module chung vào việc khác). Chọn gỡ theo thì gọi
  `DELETE /api/modules/<id>` như thường — lúc này không còn ai cần nên được gỡ.

### Module từ xa

Dịch vụ đã nói chuẩn OpenAI (ví dụ máy GPU trong mạng nhà) đăng ký bằng URL; web2api không nạp mã nào, chỉ chuyển
tiếp `/v1`. Trên giao diện: «＋ Thêm module» → «Từ xa». Bằng `curl`:

```bash
curl -s -X POST -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
  -d '{"id": "gpu-lan", "ten": "Model trên máy GPU", "tien_to": "lan", "base_url": "http://192.168.1.220:8000/v1", "api_key": "tuỳ chọn"}' \
  $W/api/modules/tu-xa
```

`base_url` được phép là địa chỉ mạng nhà (192.168.x.x, 10.x.x.x, 172.16–31.x.x) và `http://`. Bị chặn: địa chỉ của
chính container (127.0.0.1, localhost), dải 169.254.0.0/16 (metadata đám mây), địa chỉ không định tuyến.

Module từ xa hỗ trợ đầy đủ các đường chuẩn OpenAI:
- **Trò chuyện**: `POST /v1/chat/completions` (JSON, stream SSE từng dòng).
- **Giọng nói (TTS)**: `POST /v1/audio/speech` (JSON, stream nhị phân từng khúc bằng `aiter_bytes`, bảo toàn từng byte không hỏng `\n`/`\r`, tự giải nén gzip từ dịch vụ xa).
- **Nhận dạng giọng nói (STT)**: `POST /v1/audio/transcriptions` (multipart/form-data, làm sạch tên tệp và MIME type, giữ nguyên trường lạ, đổi model bỏ tiền tố).
- **Sửa ảnh**: `POST /v1/images/edits` (multipart/form-data, hỗ trợ tệp ảnh và mặt nạ).
- Đường gọi luôn là `{base_url}/<endpoint>` như chat (`base_url` đã gồm tiền tố phiên bản, vd `/v1` hay `/openai`).
- Giọng nói, nhận dạng, sửa ảnh xoay khoá theo (khoá, việc) như ảnh/video: khoá bị từ chối một việc không làm chat nghỉ, và ngược lại; trạng thái từng việc hiện trong `han_muc` của sức khoẻ.
- Header của dịch vụ xa: mặc định từ chối, chỉ `content-type` tới khách (Set-Cookie, CORS, Server, WWW-Authenticate… bị bỏ).
- Chống SSRF: không theo chuyển hướng 3xx của dịch vụ xa, ghim IP lúc kết nối (đích bị chặn → 502 `ssrf_blocked`); chuỗi khoá giả/lỗi thượng nguồn được che trước khi trả về khách. Khách ngắt kết nối giữa chừng (kể cả trước byte đầu) thì kết nối tới dịch vụ xa được đóng; luồng của dịch vụ xa đứt giữa chừng thì kết nối tới khách bị cắt (không kết thúc êm), nhật ký cuộc gọi ghi `dut`.

#### Máy GPU từ xa (NV140)

Máy GPU ở máy khác trong mạng nhà được kết nối trực quan qua trình hướng dẫn «Thêm máy GPU».
- **Hợp đồng nút GPU**:
  * `GET /health` → `{ok, phien_ban, gpu:[{ten, vram_tong_mb, vram_dung_mb, nhiet_c, tai_pct}], mo_hinh_da_nap:[...], hang_doi:{dang_chay, cho}}`
  * `GET /.well-known/w2a-node` → `{id, ten, kha_nang:["nghe","noi","chat"...], mo_hinh:[...], gioi_han_dong_thoi}`
  * Dữ liệu từ nút là không tin: đọc có trần 64 KB qua `doc_phan_hoi_co_tran` chống cạn kiệt RAM; lọc ký tự điều khiển, cắt tên card ≤ 80 ký tự, kẹp VRAM/nhiệt độ/tải trong khoảng an toàn, tối đa 8 GPU, 64 mô hình, 16 khả năng.
- **Khai khả năng**: giao giữa khả năng nút khai và khả năng lõi biết (chat, nghe, noi, anh_sua). Khả năng người dùng chưa chọn bật thì không hiện.
- **Telemetry**: `suc_khoe()` chỉ gọi `GET /health` và trả thêm `gpu`, `hang_doi`, `do_tre_ms`, `lan_cuoi_thay`, `mach_ngat`, `bat` khi `la_nut_gpu: true`; module từ xa thông thường giữ nguyên dạng cũ và không gọi `/health`. Làm mới nền định kỳ 60 s, dừng khi gỡ module.
- **Giới hạn đồng thời + hàng đợi**: 1..8 luồng theo `gioi_han_dong_thoi`, hàng đợi ≤ 64 chỗ, chờ tối đa 30 s → 429 `Retry-After`. Huỷ yêu cầu giải phóng slot ngay, không rò rỉ; hỗ trợ giữ slot trong suốt vòng đời stream qua `StreamDongThoi`.
- **Mạch ngắt (Circuit Breaker)**: 3 lỗi mạng hoặc 5xx liên tiếp → chuyển trạng thái ngắt (`ngat`) trong 30 s (lùi dần tối đa 5 phút), yêu cầu trả ngay 503 `circuit_broken`. Sau thời gian ngắt chuyển nửa mở (`nua_mo`), thử thành công thì đóng mạch lại; huỷ lượt thử nửa mở reset cờ thử để lượt sau thử tiếp. Phân biệt lỗi theo CẤU TRÚC: lỗi 4xx của khách hoặc phản hồi 5xx kèm thân lỗi mang `error.type == "invalid_request_error"` (lỗi đầu vào của khách như vượt context length do thượng nguồn báo mã 500) không kích hoạt mạch ngắt; nếu không phân biệt được bằng cấu trúc thì tính là lỗi máy chủ thượng nguồn để bảo vệ an toàn.
- **Bật / Tắt**: `POST /api/modules/{id_}/bat-tat` với `{"bat": bool}` cho phép tạm tắt module từ xa (trả 503 `module_disabled`) hoặc bật lại mà không cần gỡ. Khi tắt (`bat=false`), các model của module tự động ẩn khỏi `GET /v1/models`.




## 4. Module có sẵn

Mỗi module có một tiểu mục dưới đây (mẫu: `MAU-TIEU-MUC-MODULE.md`) và một dòng ở bảng «Trạng thái hiện tại»
(mục 1).

### Module gemini-api — Gemini API (Google AI Studio)

**Mô tả.** Gọi các model Gemini của Google bằng khoá API của Google AI Studio. Module chuyển tiếp
thẳng tới endpoint tương thích OpenAI chính thức của Google
(`https://generativelanguage.googleapis.com/v1beta/openai`), giữ nguyên mọi trường của yêu cầu — kể cả
chữ ký suy nghĩ của Gemini 3 khi gọi công cụ nhiều bước. Module thêm vào: xoay vòng nhiều khoá, cho khoá
nghỉ khi hết hạn mức, đổi địa chỉ gốc để vượt chặn vùng, chuẩn hoá lỗi, danh sách model, kiểm sức khoẻ.
Mã nguồn: `modules/gemini-api/`. Tiền tố model: `gemini`. Mọi đặc thù của Google (địa chỉ, header `x-goog-api-key`
và API gốc Veo cho video, nhận diện chặn vùng, lời giải thích «hạng miễn phí không có ảnh/video») nằm trong module;
lõi chỉ cấp bộ chuyển tiếp dùng chung.

**Cần gì.**
- Một hoặc nhiều khoá API lấy ở https://aistudio.google.com/apikey (đăng nhập tài khoản Google,
  bấm «Create API key»). Khoá có dạng bắt đầu bằng `AIza`.
- Container ra được Internet tới `generativelanguage.googleapis.com`.
- Nguồn git đã cấu hình (mục 3, «Nguồn module từ git») để tải module về.

**Cách cài.** Trên giao diện: mục 6, «Cài nguồn AI đầu tiên». Bằng `curl`:

1. Xem thông báo module mới (vòng thăm dò chạy ngay lúc khởi động, sau đó mỗi 300 giây):

   ```bash
   curl -s -H "Authorization: Bearer $K" $W/api/modules/thong-bao
   ```

   Trong `danh_sach` phải có `"id": "gemini-api"` với `"trang_thai": "moi"`.
2. Cài module — **không cần khoá API** (tải về và nạp, không khởi động lại). Xong bước này module đã cài
   nhưng chưa liên kết (`"da_cau_hinh": false` trong `GET /api/modules`):

   ```bash
   curl -s -X POST -H "Authorization: Bearer $K" $W/api/nguon-git/cai/gemini-api
   ```

3. Nhập khoá và kiểm tra. web2api gọi thử `GET /models` với **từng** khoá (không tốn token), chỉ lưu
   những khoá dùng được, và báo kết quả từng khoá ở dạng che (chỉ 4 ký tự cuối):

   ```bash
   curl -s -X POST -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
     -d '{"cau_hinh": {"api_keys": ["AIza...khoá-1", "AIza...khoá-2"]}}' \
     $W/api/modules/gemini-api/cai
   ```

   Thành công thì trả `{"ok": true, "ket_qua_tung_khoa": [...]}`. Không khoá nào dùng được thì trả mã
   400 với `"ok": false` và lý do — cấu hình **không** được lưu.

4. Thêm hoặc bớt **từng khoá** sau này, không phải dán lại cả danh sách và không ai được xem lại khoá thật.
   Xem khoá đã lưu (chỉ dạng che, theo thứ tự — thứ tự đó là **chỉ số** dùng ở dưới):

   ```bash
   curl -s -H "Authorization: Bearer $K" $W/api/modules/gemini-api/cau-hinh
   # {"gia_tri": {"api_keys": ["…abcd", "…wxyz"], "base_url": "..."}, "da_cau_hinh": true, ...}
   curl -s -X POST -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
     -d '{"cau_hinh": {"api_keys": {"them": ["AIza...khoá-mới"]}}}' \
     $W/api/modules/gemini-api/cai                                  # thêm một khoá, giữ hết khoá cũ
   curl -s -X POST -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
     -d '{"cau_hinh": {"api_keys": {"giu": [1]}}}' \
     $W/api/modules/gemini-api/cai                                  # chỉ giữ khoá chỉ số 1 (bớt khoá 0)
   ```

   Quy tắc của `POST /api/modules/{id}/cai`: trường **vắng mặt** trong `cau_hinh` thì giữ giá trị đã lưu
   (thêm khoá không làm mất `base_url` đã đặt); trường có mặt thì thay — một **danh sách** thường vẫn là
   thay cả danh sách; trường kiểu `danh_sach_bi_mat` còn nhận dạng sửa `{"giu": [chỉ số], "them": [khoá]}`
   (vắng `giu` là giữ hết). Mỗi lần lưu, web2api kiểm lại mọi khoá và chỉ giữ khoá dùng được.

**Cấu hình.**

| Trường | Bắt buộc | Ý nghĩa |
|---|---|---|
| `api_keys` | Có | Danh sách khoá (hoặc một chuỗi, các khoá cách nhau bằng dấu phẩy/xuống dòng). Lưu ở `/data/bi_mat/gemini-api.json` quyền 0600; không API nào trả lại khoá. |
| `base_url` | Không | Mặc định gọi thẳng Google. Bị chặn vùng thì đặt địa chỉ proxy, ví dụ `https://<tên>.workers.dev`; thiếu `/v1beta/openai` thì web2api tự thêm. |
| `proxy_token` | Không | Bí mật xác thực gửi qua header `X-Proxy-Token` tới proxy (Cloudflare Worker). Lưu ở thư mục bí mật quyền 0600, che khi trả qua API. |

Nếu Google chặn vùng (lỗi chứa «User location is not supported»), dựng một Cloudflare Worker từ tệp
`deploy/cloudflare-gemini-proxy.js` trong kho (bắt buộc đặt bí mật `PROXY_TOKEN` trên Worker) rồi cài lại với
`base_url` và `proxy_token`:

```bash
curl -s -X POST -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
  -d '{"cau_hinh": {"api_keys": ["AIza..."], "base_url": "https://<tên>.workers.dev", "proxy_token": "token-bi-mat"}}' \
  $W/api/modules/gemini-api/cai
```

**Ví dụ dùng.**

```bash
curl -s -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
  -d '{"model": "gemini/gemini-2.5-flash", "messages": [{"role": "user", "content": "Chào bạn"}]}' \
  $W/v1/chat/completions
curl -s -H "Authorization: Bearer $K" $W/api/modules/gemini-api/suc-khoe   # sức khoẻ từng khoá
```

**Tạo ảnh và video — chỉ khoá TRẢ PHÍ (module 0.2.0).** Theo **trang giá Google ngày 11/10/2026**
(https://ai.google.dev/gemini-api/docs/pricing, trang ghi cập nhật 09/10/2026), mọi model tạo ảnh và tạo video
đều ghi **«Not available»** ở hạng miễn phí. Khoá miễn phí vẫn chat được nhưng **không** tạo được ảnh/video; cần
khoá thuộc dự án Google Cloud đã bật thanh toán. **Mỗi lần tạo là tốn tiền thật** (giá dưới đây, chưa tính thuế):

| Loại | Model (mã gọi qua web2api: `gemini/<mã>`) | Giá hạng trả phí (bản thường) |
|---|---|---|
| Ảnh | `gemini-3.1-flash-image` (Nano Banana 2) | khoảng 0,067 USD/ảnh 1K; 0,151 USD/ảnh 4K |
| Ảnh | `gemini-3.1-flash-lite-image` (Nano Banana 2 Lite) | khoảng 0,034 USD/ảnh 1K |
| Ảnh | `gemini-3-pro-image` (Nano Banana Pro) | khoảng 0,134 USD/ảnh 1K–2K; 0,24 USD/ảnh 4K |
| Ảnh | `gemini-nano-banana-2.1` | khoảng 0,034 USD/ảnh 1K; 0,113 USD/ảnh 4K |
| Ảnh | `gemini-2.5-flash-image` | 0,039 USD/ảnh — Google ghi **tắt ngày 02/10/2026**, đừng dùng |
| Video | `veo-3.1-generate-preview` | 0,40 USD/giây (720p, 1080p); 0,60 USD/giây (4K) — video 8 giây 720p ≈ 3,2 USD |
| Video | `veo-3.1-fast-generate-preview` | 0,10 USD/giây (720p); 0,12 (1080p); 0,30 (4K) |
| Video | `veo-3.1-lite-generate-preview` | 0,05 USD/giây (720p); 0,08 (1080p); không có 4K |

Imagen không còn trên trang giá; Veo 3.0 đã lỗi thời. Gemini Omni (`gemini-omni-1.1-flash`, trang video của
Google khuyên làm mặc định) dùng API khác (Interactions) nên **chưa** hỗ trợ ở bản này. Tên model đổi theo Google:
web2api không giữ bảng tên model, bạn gọi đúng mã Google đang có (xem `GET /v1/models`; model video được đánh
dấu `"kha_nang": ["video"]` theo trường `supportedGenerationMethods` của Google (có `predictLongRunning`).

**Nhóm «Tạo ảnh»** (`"kha_nang": ["anh"]`, Studio «Vẽ ảnh» chỉ liệt kê các model này, «Trò chuyện» không lẫn chúng):
model có `predict` (Imagen) theo cấu trúc; model ảnh dạng Gemini thì Google ghi `generateContent` **giống hệt** model
chat và không có trường nào nêu kiểu đầu ra, nên module dùng quy ước đặt tên của Google — id có một **đoạn** (tách
theo `-` `_` `.` `/`) đúng bằng `image` (`gemini-3.1-flash-image`, `gemini-3-pro-image-preview`…; `imagery` không
tính), **hoặc** có hai đoạn liền nhau `nano` `banana` — tên thương hiệu Google đặt cho dòng model ảnh Gemini, cần vì
trang tạo ảnh của Google ghi mọi model ảnh mang hậu tố `image` trừ `gemini-nano-banana-2.1` (model Google khuyên cho
dự án mới; cùng quy tắc bắt `nano-banana-pro-preview`). Đây là hai chỗ duy nhất module phân loại theo chữ, và chúng
nằm trong module chứ không ở lõi. Đo trên 46 id model thật (12/10/2026): bắt đúng 8 model ảnh dạng Gemini, không
dương tính giả. Không đọc `displayName`/`description` vì mô tả model chat cũng nhắc «image» (đầu vào đa phương
thức). Giới hạn đã biết: model ảnh mới mang tên khác cả hai quy ước sẽ **không** vào nhóm «Tạo ảnh» (web2api vẫn
chuyển yêu cầu theo tên). Trang tương thích OpenAI của Google (đọc 12/10/2026) ghi `images.generate` dùng chính
`gemini-2.5-flash-image` / `gemini-3-pro-image-preview` (tham số `prompt`, `model`, `n`, `size`, `response_format`;
tỉ lệ khung, an toàn, grounding qua `extra_body`), nên đường `/images/generations` dựa vào tài liệu — **chưa thử**
với khoá trả phí. Imagen không còn được nhắc ở đó nên Imagen qua đường này chưa có trong tài liệu và chưa đo.

Tạo ảnh — đi endpoint tương thích OpenAI của Google (`…/v1beta/openai/images/generations`), thân đi nguyên văn
(chỉ bỏ tiền tố `gemini/`), nên dùng được cả trường riêng của Google như `aspect_ratio`, `generation_config`:

```bash
curl -s -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
  -d '{"model": "gemini/gemini-3.1-flash-image", "prompt": "Con mèo đội nón lá", "response_format": "b64_json", "n": 1, "aspect_ratio": "16:9"}' \
  $W/v1/images/generations | jq -r '.data[0].b64_json' | base64 -d > anh.png
```

Responses API (`POST /v1/responses`) — chuẩn OpenAI Responses API cho công cụ `image_generation` (dùng cho Home Assistant và các ứng dụng gọi Responses để tạo/sửa ảnh):

```bash
curl -s -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
  -d '{"model": "gemini/gemini-3.1-flash-image", "input": "Con mèo đội nón lá", "tools": [{"type": "image_generation", "size": "1024x1024"}]}' \
  $W/v1/responses
```

- **Giới hạn**: Hiện tại đường này chỉ hỗ trợ công cụ `image_generation` (chưa hỗ trợ Responses cho hội thoại thuần chữ hay công cụ khác; thiếu công cụ hoặc khai công cụ khác bị trả `400` `unsupported_tool`).
- **Phạm vi khoá khách** theo chức năng thật, cùng luật với đường chuẩn: có `input_image` là sửa ảnh → cần `anh_sua` (như `/v1/images/edits`); không có là tạo ảnh → cần `anh` (như `/v1/images/generations`). Khoá thiếu phạm vi nhận `403` trước khi lõi tra model.
- **Thân yêu cầu**: `model` (`<tiền tố>/<tên>` hoặc `combo/<tên>`), `input` (chuỗi, hoặc danh sách mục `{role, content}`), `instructions` tuỳ chọn, `tools` (bắt buộc đúng một phần tử `{"type": "image_generation", ...}`), `stream` tuỳ chọn. Tham số của công cụ chuyển sang module đúng tên trường của `/v1/images/*`: `size`, `quality`, `background`, `output_format` (phải là chuỗi, sai kiểu → `400`) và `n` (số nguyên 1–10, cùng một luật với `/v1/images/generations` và `/v1/images/edits`; thiếu/`null` → module dùng mặc định). Model chuyển **đầy đủ** như đường chuẩn (module tự bỏ tiền tố). Trường khác của công cụ (vd `moderation`, `output_compression`, `partial_images`) hiện **không** được chuyển và bị bỏ qua.
- **Ghép prompt**: phần chỉ dẫn trước — `instructions`, rồi nội dung các mục vai `developer`/`system` theo thứ tự gặp (cùng nghĩa «chỉ dẫn» với `instructions`) — rồi phần yêu cầu: mục vai `user` và mục không có vai; các phần nối bằng dòng trống. Mục vai `assistant` (lượt trả lời cũ) bị bỏ vì Images không có hội thoại. Vai ngoài bốn vai của chuẩn → `400`.
- **Ảnh đầu vào**: Khi có `input_image` (dưới dạng data URL base64 `image/png`, `image/jpeg`, `image/webp`), lõi giải mã và chuyển thành `YeuCauDaPhan` gọi phương thức `anh_sua` của module (trần dung lượng tính theo `WEB2API_TEP_TOI_DA_MB`). URL ngoài (`http://`, `https://`) bị từ chối `400` `unsupported_image_url` để chống SSRF.
- **Khuôn phản hồi không stream**:
  ```json
  {
    "id": "resp_<hex>",
    "object": "response",
    "created_at": 1728860000,
    "status": "completed",
    "model": "<model khách gửi>",
    "output": [
      {
        "id": "ig_<hex>",
        "type": "image_generation_call",
        "status": "completed",
        "result": "<base64 thuần>",
        "revised_prompt": "...",
        "output_format": "png"
      }
    ],
    "usage": {"input_tokens": 0, "output_tokens": 0, "total_tokens": 0}
  }
  ```
- **Stream SSE (`stream: true`)**: Phát chuỗi sự kiện SSE với `sequence_number` tăng dần: `response.created` → `response.in_progress` → `response.output_item.added` (trạng thái `in_progress`) → `response.image_generation_call.in_progress` → `response.image_generation_call.generating` → `response.output_item.done` (kèm `result`) → `response.completed`. Không gửi `[DONE]`. Lỗi trước byte đầu luôn trả mã trạng thái HTTP thật thay vì stream 200 rỗng; lỗi giữa chừng (sau khi đã gửi 200) phát một sự kiện `error` khuôn Responses (`type`, `sequence_number`, `code: stream_error`, `message`, `param`) rồi dừng.
- **Thuộc tính ảnh trong mục output** (`size`, `quality`, `background`, `output_format`) chỉ nêu khi biết từ **kết quả**: trường cùng tên ở cấp đầu phản hồi của module, hoặc — riêng `output_format` — chữ ký byte ảnh (PNG/JPEG/WebP). Lõi không lặp tham số khách gửi như thể là kết quả.
- **Lỗi của module** (mã khác 2xx) chuyển nguyên mã, thân và tiêu đề (kể cả `Retry-After`) như `/v1/images/*`; tiêu đề của module ở lượt thành công (vd `x-web2api-route`/`x-web2api-combo` của combo) cũng được giữ.

Tạo video — không đồng bộ, như `/v1/videos` của OpenAI: tạo → hỏi trạng thái tới `completed` → tải. Module đi
API gốc Veo (`:predictLongRunning`) vì trang tương thích OpenAI của Google không ghi cách tải tệp video. Thân là
**JSON**, hoặc `multipart/form-data` chỉ có trường chữ (như SDK `openai` gửi `videos.create`; `seconds` dạng chuỗi
module tự đổi số). Ảnh đầu vào đi trong trường `image` (base64 hoặc data URL) của thân JSON — phần tệp
`input_reference` bị trả `415`:

```bash
ID=$(curl -s -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
  -d '{"model": "gemini/veo-3.1-fast-generate-preview", "prompt": "Flycam bay qua ruộng bậc thang", "seconds": 8, "aspect_ratio": "16:9", "resolution": "720p"}' \
  $W/v1/videos | jq -r .id)                                           # vd "gemini:bW9kZWxz….1a2b3c4d", status "queued"
curl -s -H "Authorization: Bearer $K" $W/v1/videos/$ID             # hỏi mỗi ~10 giây: in_progress → completed | failed
curl -s -H "Authorization: Bearer $K" -o video.mp4 $W/v1/videos/$ID/content   # tải (stream, không nạp cả tệp vào RAM)
```

- **Lõi Rust** (`rust/may-chu/src/tao_video.rs`): hiện `meta-ai/video` làm được. Nhận `prompt`, `aspect_ratio` (`16:9`) hoặc
  `size` (`1280x720`), ảnh mở đầu ở `input_reference`/`image` (data URL trong JSON, hoặc **tệp** trong biểu mẫu). Trạng thái chỉ
  có `in_progress`, `completed`, `failed`. Tệp cất ở `<data>/video`, tự xoá sau **2 ngày**; mỗi người giữ tối đa 20 video, chạy
  cùng lúc tối đa 3 (quá thì `429`), mỗi video tối đa 15 phút và 200 MB. Chỉ khoá đã tạo mới hỏi và tải được, khoá khác nhận
  `404`. Các dòng dưới đây nói về lõi Python với Veo.
- Tham số video: `prompt` (bắt buộc), `seconds` hoặc `duration_seconds` (4, 6, 8), `aspect_ratio` (`16:9`,
  `9:16`) hoặc `size` kiểu OpenAI (`1280x720` → 16:9), `resolution` (`720p`, `1080p`, `4k` — 1080p/4k chỉ với 8
  giây), `image` (ảnh đầu: base64 hoặc data URL), `last_frame`, và các tham số khác của Veo viết kiểu
  `snake_case` (vd `negative_prompt`, `person_generation`, `seed`) — web2api đổi sang `camelCase` của Veo.
- Mã video có dạng `gemini:<mã>`: phần trước dấu `:` là tiền tố module. Video thuộc dự án của **khoá đã tạo nó**:
  bớt khoá đó thì không hỏi/tải được nữa. Google giữ video **2 ngày**.
- Khoá chỉ đi bằng header (không bao giờ vào URL hay nhật ký) và chỉ gửi tới máy của `base_url`: Google
  chuyển hướng tải tệp sang máy khác thì web2api bỏ khoá ở bước đó.

Khoá bị từ chối khi tạo ảnh/video (nhớ riêng cho từng khoá **và** từng việc — khoá bị từ chối tạo ảnh vẫn chat
và vẫn được thử tạo video bình thường):

| Google trả | web2api làm |
|---|---|
| `401` / `403` (không phải chặn vùng) | Khoá bị từ chối việc đó **24 giờ** (hết hạn thì thử lại — khoá được nâng lên trả phí sẽ tự dùng được), thử khoá kế |
| `429` | Khoá **từng** làm được việc đó → hết hạn mức thật, nghỉ theo `Retry-After` (mặc định 60 giây). Khoá **chưa từng** làm được → coi như bị từ chối, nghỉ 24 giờ (Google hay báo «hạn mức = 0» của hạng miễn phí bằng `429` — chưa đo). Cái giá: khoá trả phí **mới** gặp `429` ngay lần đầu cũng nghỉ việc đó 24 giờ; khoá khác vẫn phục vụ, lưu lại cấu hình là xoá. Cả hai trường hợp đều thử khoá kế |
| `400` | Khoá từng làm được việc đó → lỗi của yêu cầu, trả ngay. Chưa rõ → thử khoá kế; khoá sau làm được thì khoá trước bị từ chối 24 giờ; **mọi** khoá đều `400` → trả `400` của Google kèm gợi ý «có thể mọi khoá là hạng miễn phí», không đánh dấu khoá nào (một yêu cầu sai không được khoá cả nhà khỏi ảnh/video) |
| Mọi khoá đang bị từ chối | `403` mã `no_key_permitted`, nêu từng khoá (dạng che), mã Google đã gặp, giờ thử lại, và câu «hạng miễn phí không dùng được — cần khoá trả phí». Chỉ khi mọi khoá đều từng làm được và chỉ đang hết hạn mức (`429`) thì trả `429` kèm `Retry-After` |

`GET /api/modules/gemini-api/suc-khoe` báo thêm cho từng khoá: thứ tự `thu_tu` (#n trong danh sách đã lưu), nhãn
`dang_dung` (`true` ở khoá vừa phục vụ yêu cầu gần nhất), lần dùng cuối `dung_cuoi`, số lần 429 `so_429`, lần 429 cuối
`lan_429_cuoi`, danh sách hạn mức `han_muc` (với `toi_da: null` vì Google không cho truy vấn trần còn lại), và
`"kha_nang": {"anh": {...}, "video": {...}}` với `trang_thai` là `chua_ro` (chưa dùng thật lần nào — web2api **không** thử
bằng lời gọi tốn tiền), `dung_duoc`, hoặc `bi_tu_choi` (kèm `ma` — mã HTTP Google trả — và `thu_lai_luc`). Trạng thái
và bộ đếm này nằm trong bộ nhớ của thể hiện: lưu lại cấu hình module hay khởi động lại thì về ban đầu (`chua_ro`, 0 lượt).

**Chưa đo với Google thật** (chưa có khoá trả phí để thử): dạng lỗi Google trả cho khoá miễn phí (giả định
400/403/429 — đọc mã thật trong `ma` ở sức khoẻ hoặc trong thông báo lỗi), đường tạo/hỏi/tải Veo, tên
model nào còn sống, `base_url` qua proxy Cloudflare cho ảnh/video, máy đích khi Google chuyển hướng tải video.
Qua proxy `deploy/cloudflare-gemini-proxy.js`: Worker chuyển mọi đường `/v1beta/...` và mọi header (kể cả
`x-goog-api-key`) nên về nguyên tắc video đi được, nhưng Worker gọi `fetch(..., redirect: "follow")` — nếu Google
chuyển hướng lúc tải video thì chính Worker đi theo và có thể mang khoá sang máy đích (web2api không chặn được
bước đó; chưa đo, Worker chưa sửa).
Tự đo bằng khoá của bạn: gọi lệnh tạo ảnh ở trên **một lần** với model Lite (rẻ nhất), rồi xem
`GET /api/modules/gemini-api/suc-khoe`.

**Phân loại lỗi và sự cố thường gặp (hook `phan_loai_loi` của module).** Module `gemini-api` cài đặt hook `phan_loai_loi` để gom toàn bộ đặc thù của Google về chuẩn trung lập của lõi:
- Chặn vùng: Google trả `400` hoặc `403` kèm chữ `location` («User location is not supported»). Hook trả về `chan_vung` kèm gợi ý đặt proxy. Lỗi chặn vùng là lỗi hạ tầng máy chủ, lõi trả ngay cho khách, không phạt khoá (mọi khoá đều sẽ bị như nhau).
- Gợi ý hạng miễn phí: khi hết khoá dùng được cho ảnh/video (`het_khoa`) hoặc mọi khoá đều trả 400 (`moi_khoa_400`), hook tự động gắn thêm gợi ý «Hạng miễn phí của Google không dùng được tính năng này...» vào thông điệp lỗi.
- `400` khi chat: Google trả `400` cả cho khoá sai/bị thu hồi. Hook trả `None` (`khong_ro`) để lõi so sánh giữa các khoá: khoá chưa từng chat thành công mà trả `400` → thử khoá kế; khoá kế trả lời được thì khoá trước bị đánh dấu hỏng (`khoa_hong`), nghỉ 1 giờ. **Mọi** khoá đều `400` → trả `400` của Google nguyên văn (đã che khoá), không đánh dấu khoá nào — đó là lỗi của yêu cầu. Khoá đã từng chat được mà gặp `400` → trả ngay, không đổi khoá.
- `404` «model … is no longer available to new users» khi chat: khoá thuộc dự án mới không được dùng model cũ trong khi khoá khác vẫn được. Hook trả `None` (`khong_ro`) để lõi so sánh: khoá chưa từng chat thành công model đó mà trả `404` → thử khoá kế; khoá kế trả lời được thì khoá trước bị bỏ qua riêng cho model đó trong 6 giờ (`khong_co_o_khoa`). **Mọi** khoá đều `404` → trả `404` của Google nguyên văn (đã che khoá), không ghi nhớ gì — model không có thật.
- `403` `no_key_permitted` khi tạo ảnh/video: không khoá nào được Google cho việc đó — thường là khoá hạng miễn phí. Thêm khoá thuộc dự án đã bật thanh toán (bước 4).
- `429` «Mọi khoá… đang nghỉ»: mọi khoá hết hạn mức (`het_han_muc`). Khoá gặp 429 nghỉ theo `Retry-After` của Google (mặc định 60 giây, tối đa 10 phút) rồi tự dùng lại. Thêm khoá để chịu tải tốt hơn.
- `401`/`403` ở một khoá: khoá đó bị đánh dấu hỏng (`khoa_hong`) và nghỉ 1 giờ, web2api tự chuyển sang khoá kế.
- `504`: Google không trả lời trong 120 giây (stream: 60 giây giữa hai khúc) — lỗi máy chủ thượng nguồn (`may_chu_loi`).

**Đã kiểm với dịch vụ thật ngày 10/10/2026** (lõi mới + Google thật, khoá của c2a):

| Việc | Kết quả |
|---|---|
| Nạp lại nóng nhận module | Đạt |
| Cài 6 khoá | 6/6 khoá hợp lệ, 62 model |
| `/v1/models`; gọi không có khoá quản trị | Đạt; trả 401 |
| Chat thường | Đạt, khoảng 1,3 giây |
| Chat stream | Đạt — với câu trả lời ngắn Google gửi cả câu trong **một** khúc; đó không phải lỗi gom bộ đệm |
| Gọi công cụ 2 bước với Gemini 3 (chữ ký suy nghĩ trong `extra_content`) | Đạt — đúng ca từng hỏng ngày 06/10/2026 |
| Sức khoẻ module; danh sách mở không lộ khoá; gỡ module xoá bí mật | Đạt |

Chưa kiểm với dịch vụ thật: `base_url` qua proxy Cloudflare, khoá bị thu hồi sau khi cài, hết hạn mức
(429) thật của Google.

**Giới hạn.**
- Chưa có nhúng (embeddings) và video bằng Gemini Omni. Tạo ảnh/video trên web: Studio (chế độ «Ảnh», «Video»).
- Tạo ảnh/video cần khoá trả phí và chưa đo với Google thật (xem trên).
- Khoá bị thu hồi SAU khi đã chat được: lượt đầu tiên nó trả `400` vẫn rơi lỗi tới khách (chưa phân biệt được
  với yêu cầu sai); từ lượt `400` kế của khoá đó web2api mới so với khoá khác và đánh dấu hỏng. Danh sách model
  (`/v1/models`) lấy bằng một khoá: khoá đầu tiên đang dùng được mà hỏng thì danh sách rỗng hoặc là bản đệm cũ
  cho tới khi chat đánh dấu khoá đó. Bớt khoá hỏng (dạng `{"giu": [...]}` ở bước 4) để dứt hẳn.
- Không bớt được khoá cuối cùng: `api_keys` là trường bắt buộc nên module từ chối cấu hình rỗng — muốn bỏ
  hẳn thì gỡ module.
- Chưa đo RAM/đĩa thật của module (trường `ram_them_mb`, `dia_mb` trong manifest đang để trống).
- Proxy Cloudflare có đặt `PROXY_TOKEN` (header `X-Proxy-Token`) chưa dùng được: `base_url` không mang
  thêm header.

### Module muse — Muse (Meta)

**Mô tả.** Trợ lý Muse qua giao thức WebSocket mã hoá Noise XX (`Noise_XX_25519_AESGCM_SHA256`) bọc khung Protobuf HTTP gửi tới dịch vụ `daemon` trên máy ảo Meta AI VM. Mã nguồn: `modules/muse/`. Tiền tố model: `muse`. Mọi đặc thù của Meta AI VM (bắt tay Noise XX, phân mảnh khung `NoiseTransportFrame`, đóng gói `ServiceRequest`/`ServiceFrame`, chuyển đổi SSE) nằm trong module; lõi chỉ định tuyến.

**Cần gì.**
- Khoá khôi phục thiết bị (`device_key`, 32 bytes) và token uỷ quyền (`delegation_token`) sau khi đăng ký OTP với Meta.
- Mạng ra tới `hatch.metaaivm.com` và `*.metaaivm.com`.
- RAM/đĩa thêm: chưa đo.

**Cách cài.**

1. Xem thông báo: `curl -s -H "Authorization: Bearer $K" $W/api/modules/thong-bao` — có `"id": "muse"`.
2. Tải về: `curl -s -X POST -H "Authorization: Bearer $K" $W/api/nguon-git/cai/muse`
3. Cài đặt cấu hình:

   ```bash
   curl -s -X POST -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
     -d '{"cau_hinh": {"device_key": "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"}}' \
     $W/api/modules/muse/cai
   ```

**Cấu hình.**

| Trường | Bắt buộc | Ý nghĩa |
|---|---|---|
| `device_key` | Có | Khoá khôi phục thiết bị 32 bytes (hex hoặc base64), lưu riêng trong kho bí mật |
| `delegation_token` | Không | Token uỷ quyền đã ký cho phiên kết nối |
| `ws_url` | Không | Địa chỉ máy ảo WebSocket (để trống dùng mặc định hoặc trỏ máy chủ giả) |

**Ví dụ dùng.**

```bash
curl -s -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
  -d '{"model": "muse/meta-llama/Llama-3.3-70B-Instruct", "messages": [{"role": "user", "content": "Xin chào"}]}' \
  $W/v1/chat/completions
```

**Sự cố thường gặp.**
- `400` / `404` «Chưa có khoá thiết bị»: Muse chưa hỗ trợ đăng ký OTP tự động từ Meta — cần nhập `device_key` đã có.
- `502` «Lỗi kết nối tới Muse»: máy ảo không phản hồi hoặc bắt tay Noise XX thất bại.

**Giới hạn.**
- Thử nghiệm — chưa kiểm với dịch vụ thật: chưa có luồng đăng ký thiết bị bằng OTP từ Meta.
- Chưa hỗ trợ tạo ảnh/video độc lập do dịch vụ daemon của máy ảo chỉ hỗ trợ luồng chat.

---

### Module muse2api — Muse Web (muse.ai, direct protocol)

**Mô tả.** Trò chuyện với Muse qua **giao thức trực tiếp** của web app muse.ai
(WebSocket + Noise XX tới máy ảo), xác thực bằng cookie — **miễn phí, không cần
API key, không browser**. Khác với module `muse` (cần `device_key` đăng ký OTP,
chưa dùng được). Mã nguồn: `modules/muse2api/`. Tiền tố model: `muse2api`
(model duy nhất `muse2api/muse`). Luồng: cookie → `POST /api/auth/check` →
`POST /api/hatch/token` → handshake Noise XX → `POST /chat/stream` + poll
`/chat/history`. Mọi đặc thù protocol nằm trong module; lõi chỉ định tuyến.

**Tái dùng hồ sơ Google (NV93).** Ngoài đường dán cookie, module có
`tai_dung_ho_so(ho_so, trinh_duyet)`: thử «Đăng nhập bằng Google» TRONG hồ sơ
Google đã đăng nhập → đọc cookie `hatch_sess` → thêm tài khoản RIÊNG của module
(khoá `tk-<băm>`). NV90-C: muse.ai dùng **SSO Meta** nên có thể KHÔNG có Google
SSO → hết lượt chờ mà không vào được thì trả `khong_ho_tro` rõ ràng (không đoán,
không thử lại); giữ nguyên đường cookie dán + làm mới/đăng nhập lại hiện có.
**Chưa kiểm với muse.ai thật** (chưa rõ nút Google SSO có tồn tại không; phiên
đọc được kiểm thực ở lượt chat đầu, chưa kiểm trong lượt tái dùng).

**Cần gì.**
- Gói Python `curl_cffi`, `noiseprotocol`, `protobuf` phải có trong ảnh (đã nằm trong `requirements.txt`).
- Một hoặc nhiều bộ cookie từ tab muse.ai đã đăng nhập (DevTools F12 →
  Application → Cookies), dạng `k1=v1; k2=v2`.
- Mạng ra tới `muse.ai` và `hatch.metaaivm.com`.
- RAM/đĩa thêm: chưa đo (nhẹ hơn browser automation hàng chục lần).

**Cách cài.**

1. Xem thông báo: `curl -s -H "Authorization: Bearer $K" $W/api/modules/thong-bao` — có `"id": "muse2api"`.
2. Tải về: `curl -s -X POST -H "Authorization: Bearer $K" $W/api/nguon-git/cai/muse2api`
3. Cài đặt cấu hình:

   ```bash
   curl -s -X POST -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
     -d '{"cau_hinh": {"cookies": ["hatch_sess=...; hatch_gw=...; datr=..."]}}' \
     $W/api/modules/muse2api/cai
   ```

   Lúc cài, module kiểm từng bộ cookie bằng HTTPS bootstrap (không tốn tiền).

**Cấu hình.**

| Trường | Bắt buộc | Ý nghĩa |
|---|---|---|
| `cookies` | Có | Danh sách bộ cookie (xoay vòng), lưu riêng trong kho bí mật |

**Ví dụ dùng.**

```bash
curl -s -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
  -d '{"model": "muse2api/muse", "messages": [{"role": "user", "content": "Xin chào"}]}' \
  $W/v1/chat/completions
```

**Sự cố thường gặp.**
- `401` «Cookie không hợp lệ/hết hạn»: đăng nhập lại muse.ai trên trình duyệt rồi export lại cookie. Có nhiều bộ cookie thì module tự chuyển sang bộ kế khi lời nhắn chưa gửi; bộ bị từ chối vẫn được thử lại ở lượt sau và khoẻ lại ngay khi trả lời được.
- `502` «Lỗi máy chủ hoặc kết nối: …»: máy ảo chưa sẵn sàng hoặc WebSocket hỏng — đợi chút rồi thử lại. Thông báo chỉ nêu kiểu lỗi và mã trạng thái; nội dung phản hồi của muse.ai chỉ ghi vào log máy chủ. Kết nối cũ chết TRƯỚC khi gửi lời nhắn thì module tự nối lại một lần; chết SAU khi đã gửi thì trả `502`, không nối lại để khỏi hỏi Muse hai lần.
- `504` «Hết hạn chờ muse.ai»: bắt tay Noise quá 20 giây, cổng im quá 30 giây lúc đọc mốc lịch sử (trước khi gửi), hoặc không có câu trả lời trong 300 giây (`wait_s`) — trợ lý có thể vẫn đang làm, xem lại lịch sử chat sau.

**Giới hạn.**
- Giao thức nội bộ đã reverse-engineer, không chính thức — Meta đổi web app có thể làm module ngừng hoạt động.
- Độ trễ tối thiểu ≈ 12 giây mỗi lượt (2 giây poll + 10 giây im lặng để chắc đã hết), tin cách quãng quá 10 giây có thể bị cắt.
- Lỗi giữa stream kết thúc bằng sự kiện `error` không có `[DONE]`.
- Các request trên cùng một bộ cookie xếp hàng tuần tự, dùng chung main chat.
- Điều khoản của Muse cấm reverse engineering — dùng cá nhân, tự chịu rủi ro.
- Cookie chính là tài khoản của bạn: không commit, không chia sẻ.

**Tự đăng nhập + khôi phục (NV90).** Module triển khai đủ 8 hàm hợp đồng như chatgpt-web (NV88):
`dang_nhap` (cookie → kiểm bằng bootstrap; mật khẩu/`dang_nhap_lai` → `can_nguoi`),
`lam_moi_phien` (tầng a — kiểm lại cookie), `dang_nhap_tu_dong` (tầng b),
`tai_khoan_ke`/`danh_dau_hong` (tầng c), `mat_khau_da_luu`, `co_tai_khoan`,
`ho_so_trinh_duyet`. Lưu ý trung thực: muse.ai đăng nhập qua SSO của Meta, **không có form
mật khẩu để tự điền** — tầng (b) luôn trả `can_nguoi` kèm hướng dẫn mở noVNC để đăng nhập tay;
đường làm mới/đăng nhập lại khả thi duy nhất là kiểm lại cookie (tầng a). Cookie phiên giữ nguyên
cơ chế hiện có. Kiểm với `_kiem_cookie` chích giả trong `test/test_web2api_nv90_muse2api.py`;
**chưa kiểm với dịch vụ thật**.

---

### Module antigravity — Antigravity (Google AGY CLI)

**Mô tả.** Dùng chính ứng dụng chính thức `agy` (Antigravity CLI) ở chế độ không tương tác qua cầu nối nhỏ chạy trên máy chủ (`dich-vu/antigravity-cau-noi/`). Không gọi API Google trực tiếp, không giả danh ứng dụng, không đọc hay in token. Module chuyển tiếp tới cầu nối qua chuẩn OpenAI, tận dụng bể nhiều tài khoản xoay vòng theo hạn mức còn lại. Mã nguồn: `modules/antigravity/`. Tiền tố model: `antigravity`.

**Cần gì.**
- Tiến trình cầu nối `dich-vu/antigravity-cau-noi/` chạy trên máy chủ (chạy ngoài container web2api do dung lượng `agy` khoảng 214 MB). Cách chạy, biến môi trường và rủi ro: `dich-vu/antigravity-cau-noi/README.md`.
- Một hoặc nhiều thư mục HOME đã đăng nhập `agy`, cấu hình `toolPermission: "proceed-in-sandbox"` và `enableTerminalSandbox: true`.
- Mạng ra: chỉ tới cầu nối. web2api chạy trong Docker thì `127.0.0.1` là chính container — cho cầu nối nghe ở IP cổng nối Docker của máy chủ (`AGY_CAU_NOI_HOST`) và điền địa chỉ đó (chưa kiểm trên máy chủ thật).
- RAM/đĩa/GPU thêm: chưa đo.

**Cách cài.**

1. Xem thông báo: `curl -s -H "Authorization: Bearer $K" $W/api/modules/thong-bao` — có `"id": "antigravity"`.
2. Tải về: `curl -s -X POST -H "Authorization: Bearer $K" $W/api/nguon-git/cai/antigravity`
3. Cài cấu hình liên kết:

   ```bash
   curl -s -X POST -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
     -d '{"cau_hinh": {"dia_chi_cau_noi": "http://<IP cổng nối>:8300", "khoa_cau_noi": "khoa-bi-mat"}}' \
     $W/api/modules/antigravity/cai
   ```

**Cấu hình.**

| Trường | Bắt buộc | Ý nghĩa |
|---|---|---|
| `dia_chi_cau_noi` | Có | Địa chỉ URL của cầu nối trên máy chủ (mặc định `http://127.0.0.1:8300` — chỉ đúng khi web2api không chạy trong container). Liên kết thì web2api gọi `/health` và `/v1/models` của cầu nối. |
| `khoa_cau_noi` | Có | Khoá bí mật khớp với `AGY_CAU_NOI_KHOA` của cầu nối. Lưu riêng tại `<thư mục dữ liệu>/bi_mat/antigravity.json` quyền 0600, không bao giờ trả lại. |

**Ví dụ dùng.**

```bash
curl -s -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
  -d '{"model": "antigravity/gemini-3.8-flash-high", "messages": [{"role": "user", "content": "Xin chào"}]}' \
  $W/v1/chat/completions
```

**Sự cố thường gặp.**
- Liên kết báo «Không kết nối được cầu nối» — cầu nối chưa chạy, hoặc web2api trong container đang gọi `127.0.0.1` của chính nó (xem «Cần gì»).
- `502 upstream_error` — `agy` thoát với mã khác 0, trả JSON hỏng hoặc `status` khác `SUCCESS` — xem nhật ký cầu nối (chỉ ghi số thứ tự tài khoản `accN`).
- `502 agent_wanted_tool` — `agy` dừng lượt vì muốn dùng công cụ bị từ chối — kiểm `toolPermission: "proceed-in-sandbox"` trong HOME của tài khoản; hỏi lại theo hướng chỉ cần trả lời bằng chữ.
- `504 timeout` — một lượt `agy` quá `AGY_HAN_GIO_S` (mặc định 300 s); cầu nối đã giết cả nhóm tiến trình.
- `503 accounts_busy` — mọi tài khoản còn hạn mức đều đang chạy một lượt khác (mỗi tài khoản một lượt cùng lúc) — thử lại sau `Retry-After`.
- `429 rate_limit_exceeded` — mọi tài khoản đã cạn hạn mức cho họ model này; `Retry-After` là mốc reset của cửa sổ đang cạn (web2api nghỉ khoá cầu nối tối đa 10 phút rồi thử lại).
- `400 context_length_exceeded` — hội thoại ghép vượt 120 KiB (giới hạn một tham số dòng lệnh của Linux).

**Giới hạn.**
- Chỉ hỗ trợ chat văn bản (chưa hỗ trợ ảnh, âm thanh, video hay gọi công cụ).
- Tiêu tốn hạn mức token cao (tối thiểu ≈12.500 token/lượt) do khung agent của `agy` nạp ngữ cảnh hệ thống.
- Bản Python (cầu nối) chưa đo trên `agy` thật. Máy chủ Rust gọi thẳng `agy`, tự nối theo tài khoản Google đã đăng nhập: xem `docs/RUST-MAY-CHU.md`.

---

### Module vnc-xa — Trình duyệt từ xa (noVNC)

**Mô tả.** Cầu nối HTTP điều khiển dịch vụ trình duyệt riêng để đăng nhập tay (OTP/captcha) và lưu giữ hồ sơ phiên bền vững. Lõi web2api đóng vai trò cấp vé, xác thực phiên ngắn hạn và proxy giao diện noVNC cùng kết nối WebSocket. Mã nguồn: `modules/vnc-xa/`. Tiền tố: `vncxa`.

**Cần gì.**
- Địa chỉ gốc HTTP của dịch vụ trình duyệt riêng (`dich_vu_url`) và khoá xác thực Bearer (`khoa_dich_vu`).
- Mạng ra: dịch vụ trình duyệt chạy ở container độc lập hoặc máy chủ LAN.
- RAM/đĩa: chưa đo (dịch vụ trình duyệt nặng chạy container riêng).

**Cách cài.**

1. Xem thông báo: `curl -s -H "Authorization: Bearer $K" $W/api/modules/thong-bao` — có `"id": "vnc-xa"`.
2. Tải về: `curl -s -X POST -H "Authorization: Bearer $K" $W/api/nguon-git/cai/vnc-xa`
3. Cài và kiểm cấu hình:
   ```bash
   curl -s -X POST -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
     -d '{"cau_hinh": {"dich_vu_url": "http://192.168.1.50:6080", "khoa_dich_vu": "sk-khoa-tu-xa-RIENG-7777"}}' \
     $W/api/modules/vnc-xa/cai
   ```

**Cấu hình.**

| Trường | Bắt buộc | Ý nghĩa |
|---|---|---|
| `dich_vu_url` | Có | Địa chỉ gốc HTTP của dịch vụ trình duyệt riêng (được kiểm tra chống SSRF). |
| `khoa_dich_vu` | Có | Khoá bí mật xác thực với dịch vụ trình duyệt (lưu tại kho bí mật, không trả lại). |

**Giao diện: tab «Trình duyệt» (`/m/vnc-xa/index.html`).** Bám thẻ «Workspace trình duyệt» của c2a: ô «Tên workspace»
+ «Tạo workspace» + «Làm mới»; «Trang cần mở (tùy chọn)» kèm nút chọn nhanh dịch vụ; danh sách workspace (tên, «Đang mở
thủ công» / «Đã đóng · giữ phiên», nút «Mở» → liên kết «Vào trình duyệt» mở tab mới, «Đóng · giữ phiên»); mục «Tái dùng
workspace → thêm vào module»: chọn workspace ĐÃ ĐÓNG + module nhận — trường (lấy từ `truong_cau_hinh` kiểu bí mật của
module, chỉ trường khai `nhan_cookie`; tên miền tự điền theo khai báo) → «Lấy cookie sang module» → kết quả đã che. Dùng được trên điện thoại.

**Đăng nhập trên server rồi đưa cookie sang module (không chép cookie bằng tay).**
1. Tab «Trình duyệt» → tạo workspace (ví dụ «Muse cá nhân») → chọn dịch vụ → «Mở» → bấm «Vào trình duyệt» → đăng nhập
   trong Firefox chạy trên server (noVNC).
2. «Đóng · giữ phiên» (dịch vụ chỉ đọc cookie của workspace ĐÃ ĐÓNG, đang mở → `409`). Chưa kiểm với Firefox thật: nếu
   cookie đăng nhập là cookie phiên (không hạn) thì có thể không nằm trong `cookies.sqlite` — tính năng không thấy nó,
   khi đó dán cookie tay vào cấu hình module.
3. «Tái dùng»: chọn workspace vừa đóng, module nhận (ví dụ `muse2api` — Cookie muse.ai; tên miền tự điền theo khai báo) →
   «Lấy cookie sang module». Module đích tự kiểm cookie bằng `cai()` rồi lõi mới lưu.

**Ví dụ dùng.**

```bash
# Tạo workspace (tên hiển thị; ID thư mục do dịch vụ sinh ngẫu nhiên)
curl -s -X POST -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
  -d '{"ten": "Muse cá nhân"}' $W/api/trinh-duyet/vnc-xa
# Mở Firefox của workspace với trang bắt đầu, nhận URL vé noVNC
curl -s -X POST -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
  -d '{"loai": "firefox", "ho_so": "<id>", "url": "https://muse.ai/"}' $W/api/trinh-duyet/vnc-xa/mo
# Sau khi đăng nhập và đóng: lấy cookie sang trường «cookies» của muse2api (muse2api khai nhan_cookie: muse.ai)
curl -s -X POST -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
  -d '{"module_dich": "muse2api", "truong": "cookies"}' \
  $W/api/trinh-duyet/vnc-xa/<id>/cookie-sang-module
```

**Sự cố thường gặp.**
- `401` khi bấm «Mở trình duyệt» — vé sai, đã dùng hoặc quá 60 giây — xin vé mới qua `POST /api/trinh-duyet/{module}/{ho_so}/ve`.
- `429` khi bấm «Mở trình duyệt» — đã đủ 4 phiên cho hồ sơ (hoặc chạm `WEB2API_NOVNC_PHIEN_TOI_DA`) — đóng hồ sơ hoặc `DELETE /api/trinh-duyet/phien` rồi bấm lại trong hạn vé.
- `502` khi mở hồ sơ — địa chỉ dịch vụ bị chặn SSRF hoặc không kết nối được tới dịch vụ trình duyệt.
- `401` khi tải trang noVNC — phiên trong đường dẫn sai, đã thu hồi hoặc quá 8 giờ.
- `502` khi tải trang noVNC — đích không kết nối được hoặc từ chối Basic auth của lõi (bí mật hồ sơ lệch: mở lại hồ sơ).
- `501` khi lấy cookie — workspace là Chromium (cookie mã hoá, cố ý không hỗ trợ); tạo workspace mới (mặc định Firefox).
- `404` khi lấy cookie — workspace chưa từng mở/chưa có cookie của tên miền đó: đăng nhập rồi «Đóng · giữ phiên» trước;
  cookie phiên (không hạn) có thể không được ghi ra đĩa — khi đó dán cookie tay.
- `409` khi lấy cookie — workspace đang mở: «Đóng · giữ phiên» rồi thử lại.
- «Chưa thêm cookie mới» (`200`, `da_them: 0`) — cookie đã có y hệt, hoặc module đích không nhận cookie mới nhưng vẫn còn
  khoá cũ dùng được (`ok: true`). Module đích có thể tự bỏ khoá bị từ chối khỏi danh sách đã lưu trong cùng lượt kiểm
  (muse2api làm vậy); giao diện chỉ cảnh báo điều này khi `ket_qua_tung_khoa` thật sự có khoá `ok: false`.
- Liên kết «Vào trình duyệt» tự ẩn sau ~55 giây (vé 60 giây, dùng một lần) và thay bằng nút «Mở lại» xin vé mới. «Mở»
  workspace đang mở kèm URL: trang báo ngay «URL chỉ áp dụng khi mở mới» và không gửi URL. Dịch vụ không có mở tự
  động nên mọi workspace đang mở hiện «Đang mở thủ công» (`thu_cong` luôn bằng `dang_mo`).
- `400` khi lấy cookie, kèm `ket_qua_tung_khoa` — module đích kiểm cookie thất bại (phiên hết hạn): đăng nhập lại.

**Bảo mật của đường noVNC.**
- Liên kết vé (`/novnc/dang-nhap?ve=…`) chỉ mở trang có nút; vé đổi bằng `POST` khi bấm, nên bot xem trước liên kết
  của Zalo/Telegram (chỉ GET) không giành được vé. Vé dùng một lần trong 60 giây.
- Không cookie: phiên (256 bit) nằm trong đường dẫn `/novnc/s/<phien>/…`; hồ sơ suy ra từ phiên, khách không chọn được.
  Đường dẫn có phiên không vào log (bộ lọc che `/novnc/s/…` trong log uvicorn, kể cả dòng «WebSocket …»).
- Nội dung noVNC đến từ dịch vụ trình duyệt (không hoàn toàn tin): mọi phản hồi dưới `/novnc/s/` mang
  `Content-Security-Policy: sandbox allow-scripts allow-forms allow-pointer-lock` (không `allow-same-origin` → trang
  chạy ở origin mờ, không đọc được khoá quản trị trong localStorage của web2api, không gọi `/api` bằng quyền quản trị),
  `Access-Control-Allow-Origin: *`, `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`,
  `Cache-Control: no-store`, `X-Frame-Options: DENY`. Đã kiểm noVNC 1.6.0 (bản Debian của dịch vụ) chạy được trong đó.
- Header hai chiều theo danh sách cho phép; chỉ GET/HEAD; `dich` (có thể mang `http://w2a:<bí-mật>@máy:cổng`) được
  ghim lúc mở: phân giải một lần, mọi địa chỉ qua kiểm SSRF, kết nối thẳng tới IP đã kiểm; bí mật thành Basic auth,
  chỉ trong RAM. Mở lại cùng hồ sơ mà đích đổi sang máy khác → `502` (bản Rust thu hồi vé, phiên cũ rồi
  cấp vé mới).
- `POST …/dong` thu hồi vé, phiên, WebSocket TRƯỚC rồi mới gọi dịch vụ; dịch vụ lỗi vẫn trả `502` kèm `"da_thu_hoi": true`.
  Không gửi thân thì mặc định `giu_phien: true` (giữ hồ sơ đã đăng nhập).
- Gỡ, tắt, cài lại hay nạp lại module đã mở hồ sơ: mỗi yêu cầu proxy và vòng kiểm định kỳ của WebSocket thấy module
  không còn là đối tượng đang chạy → thu hồi cả hồ sơ (`401`, socket đóng mã `1008` trong tối đa 30 giây). Bản Rust cắt
  ngay lúc gỡ hoặc cài lại.
- Đích trả chuyển hướng (3xx trừ `304`) → `502`; proxy không theo và không chuyển `Location`. Kiểm SSRF áp cả cho IPv4
  nhúng trong địa chỉ 6to4 (`2002::/16`) và Teredo.
- **Log của reverse proxy phía trước**: phiên nằm trong đường dẫn, nên access log của Caddy/nginx/Traefik/Cloudflare
  sẽ ghi `/novnc/s/<phiên>/…` và `/novnc/dang-nhap?ve=…`. Lõi chỉ che được log của chính nó — hãy tắt hoặc che access
  log cho tiền tố `/novnc` ở proxy phía trước.
- Phiên KHÔNG gắn với IP hay User-Agent: ai có đường dẫn phiên đều dùng được tới khi hết 8 giờ hoặc bị thu hồi.
- Thu hồi chỉ theo cả hồ sơ (`POST /api/trinh-duyet/{module}/{ho_so}/dong`) hoặc tất cả
  (`DELETE /api/trinh-duyet/phien`); chưa thu hồi được từng phiên riêng.

**Bảo mật của đường cookie sang module.**
- Chỉ quản trị (`401` không khoá, `403` khoá khách). Cookie chỉ đi dịch vụ trình duyệt → lõi → module đích, trong RAM
  của một lời gọi: không vào phản hồi, giao diện, log hay nhật ký (kênh `trinh_duyet` chỉ ghi module, hồ sơ, module
  đích, trường, tên miền, kết quả). Lõi KHÔNG chuyển tiếp chuỗi tự do nào do `cai()` của module đích trả (`loi`
  tổng và từng khoá): phản hồi chỉ có `ok`, `khoa` đúng dạng che `…abcd` (sai dạng → `…`), `da_them` và câu lỗi của
  LÕI — chuỗi của module có thể chứa cookie (mới hay cũ, ở dạng mã hoá bất kỳ) nên không lọc theo nội dung được.
- Trường đích phải là trường mà CHÍNH module đích khai `"nhan_cookie": {"mien": "…"}` trong `truong_cau_hinh` (chỉ trên
  trường bí mật: `bi_mat` thay, `danh_sach_bi_mat` thêm vào cuối + khử trùng) — trường bí mật khác (khoá API của module
  khác) bị từ chối `400`, giá trị cũ không đổi. Tên miền lấy từ bản khai (thân gửi `mien` khác → `400`). Lõi không biết
  tên module/trường nào. Lưu qua đúng đường cài có sẵn (kho 0600).
- Dịch vụ chỉ đọc cookie của hồ sơ FIREFOX từ BẢN SAO `cookies.sqlite` (+ `-wal`) trong thư mục tạm 0700, mở không
  theo symlink (chặn đọc chéo hồ sơ), chỉ cookie còn hạn của đúng tên miền và tên miền con, xoá bản sao ngay.
- Trang tab module (`/m/<id>/…`) mang CSP `default-src 'self'; script-src 'self'; …; frame-ancestors 'self'`,
  `nosniff`, `X-Frame-Options: SAMEORIGIN`, `Referrer-Policy: no-referrer`; trang chỉ dựng DOM bằng `textContent`.
  Tab riêng của module hiện TRONG Hệ thống: thanh Hệ thống giữ nguyên, trang module nằm trong khung (iframe) của
  `He-thong-Module.dc.html?m=<id>`; mã module chỉ được tra trong danh sách tab máy chủ khai, khung `sandbox` không có
  `allow-top-navigation`, và chỉ trang cùng gốc được nhúng (gốc khác vẫn bị chặn).

**Giới hạn.**
- Chưa kiểm tra với dịch vụ trình duyệt thật (chỉ máy chủ ASGI giả lập; noVNC 1.6.0 thật đã chạy qua proxy với backend giả).
- Chưa kiểm với Firefox thật và muse.ai thật: cookie đăng nhập chỉ đọc được nếu Firefox đã ghi nó ra `cookies.sqlite`
  (cookie phiên không có hạn có thể chỉ nằm trong RAM của Firefox — khi đó «Lấy cookie» trả `404`).
- noVNC phải dựng đường WebSocket tương đối theo trang (noVNC ≥ 1.5 mặc định vậy); bản cũ dựng theo gốc máy sẽ không nối được.
- Trang bắt đầu (`url`) chỉ áp dụng khi trình duyệt mở MỚI; workspace đang mở thì gõ địa chỉ trong noVNC (không có cổng
  điều khiển trình duyệt).

### Module gemini-web — Gemini Web (gemini.google.com, cookie)

**Mô tả.** Trò chuyện với Gemini bản web qua giao thức nội bộ của web app (`batchexecute`), xác thực bằng cookie Google —
miễn phí, không cần API key, không browser. Luồng giao tiếp học từ kho tham khảo `chatgpt2api` (`api/gemini_web.py`,
dùng gói `gemini_webapi`): cookie → GET trang chủ lấy mã phiên `SNlM0e` → POST `/_/BardChatUi/data/batchexecute`
(`f.req` + `at`) → bóc khung `["wrb.fr", …]` lấy văn bản; stream tính delta giữa các khung. Gói `gemini_webapi`
không có trong ảnh web2api nên module tự cài đặt luồng đó bằng `httpx` (`modules/gemini-web/client.py`). Mã nguồn:
`modules/gemini-web/`. Tiền tố model: `gemini-web`.

**Tái dùng hồ sơ Google (NV93).** Ngoài đường dán cookie, module có
`tai_dung_ho_so(ho_so, trinh_duyet)`: mở gemini.google.com TRONG hồ sơ Google
đã đăng nhập → bấm «Đăng nhập» → chọn tài khoản Google trong hồ sơ (SSO, không
nhập lại email/mật khẩu) → đọc `__Secure-1PSID`/`__Secure-1PSIDTS` → kiểm phiên
+ khám phá model theo tài khoản → thêm tài khoản RIÊNG của module (khoá
`tk-<băm>`, kho riêng, không động module khác/hồ sơ). CAPTCHA/Cloudflare/2FA →
`can_nguoi` ngay, không cố vượt. Model theo tài khoản (NV91-P3): mã ổn định,
nhãn hiển thị tách riêng; `/v1/models` hợp các tài khoản, mỗi model kèm
`available_cho` (gói/tài khoản dùng được); định tuyến chỉ chọn tài khoản có
model đó, thiếu → lỗi rõ 400/404, không âm thầm chạy model khác. Học bước đăng
nhập từ kho công khai TriTue2011/chatgpt2api (`captcha-solver/src/gemini_web_login.py`,
chỉ đọc lấy hiểu, tự viết lại). **Chưa kiểm với gemini.google.com thật.**

**Mô hình theo thực tế tài khoản (NV102).** Danh sách model lấy từ khối nhúng `<script id="model-list">` trong HTML trang chủ `gemini.google.com` của tài khoản đã đăng nhập qua `lay_model_kha_dung()`. Tên model được chuẩn hoá qua `chuan_hoa_ma_model`, lọc mã >128 ký tự hoặc chứa ký tự điều khiển, cắt tối đa `TOI_DA_MODEL`. Bảng tĩnh `gemini-3-flash`, `gemini-3-pro` chỉ là dự phòng khi không bóc được từ HTML. Hỗ trợ bổ sung hoặc ghi đè nhãn qua `model-bo-sung`. Người dùng chỉ đích danh model lạ trả lỗi 400 rõ ràng, không âm thầm chạy model khác. **CHƯA KIỂM với dịch vụ thật** (kiểm bằng máy chủ giả).

**Cần gì.**
- Một hoặc nhiều chuỗi cookie ĐẦY ĐỦ của một request đã đăng nhập tới gemini.google.com, dạng `k1=v1; k2=v2; ...`.
  Cách lấy: cửa sổ ẩn danh → đăng nhập gemini.google.com → DevTools (F12) → Network → tải lại trang → chọn một request tới gemini.google.com → Request Headers → chép NGUYÊN giá trị header `Cookie`, gồm mọi cookie của request đó. Không chép riêng `__Secure-1PSID`/`__Secure-1PSIDTS`
  từ Application → Cookies: Google đòi đủ bộ nên thiếu cookie là trang trả về thiếu mã phiên `SNlM0e`. Chép xong đóng
  ngay cửa sổ ẩn danh, vì để mở thì Google xoay `__Secure-1PSIDTS` làm chuỗi vừa chép hết hiệu lực. Hết hạn thì lấy lại.
  (Theo hướng dẫn của luuquangvu/Gemini-FastAPI.)
- Mạng ra tới `gemini.google.com` (khớp `tai_nguyen.mang_ra` trong manifest).
- RAM/đĩa: chưa đo.

**Gỡ dấu ngôi sao trên ảnh (bản Rust).** Trường `xoa_dau_anh` (mặc định `true`; `false`/`0`/`tat` là tắt): ảnh Gemini vẽ được
gỡ dấu ngôi sao ở góc trước khi trả về, chỉ khi dò thấy dấu; ảnh không có dấu giữ nguyên. Chi tiết ở `docs/RUST-MAY-CHU.md`.

**Tạo video (bản Rust).** Model `gemini-web/video` cho `POST /v1/videos` dùng công cụ «Tạo video» của trang Gemini (khung 16:9
hoặc 9:16). Tài khoản không có gói Google AI được tạo video thì lượt hỏng với mã `video_not_available` kèm câu Gemini trả lời.
Chi tiết ở `docs/RUST-MAY-CHU.md`.

**Gắn danh tính chung (NV77).** Mỗi tài khoản có thể gắn một danh tính trong sổ danh tính của lõi bằng khoá phụ
`danh_tinh` gửi kèm khi cài — danh sách cùng thứ tự với `cookies`, mỗi phần tử là id danh tính (`dt-…`) hoặc
`null` (không gắn). Tài khoản chưa gắn chạy y như trước. Gắn rồi thì tên hiển thị theo danh tính (nhãn, không thì
email che dạng `b***@gmail.com`) và module đăng ký tham chiếu với lõi: xoá danh tính còn tài khoản trỏ tới bị
chặn `409 con_tai_khoan`. Liên kết được nhớ trong kho riêng của module theo hash cookie nên bền qua khởi động mà
không cần gửi lại; gửi `danh_tinh` kèm `null` để gỡ gắn. Module khai `can_module: ["vnc-xa"]` (dùng chung trình
duyệt từ xa khi cần đăng nhập tay qua noVNC).

**Đăng nhập tự động + khôi phục nhiều tầng (NV89, cùng hợp đồng NV88 của chatgpt-web).** Module có đủ các hàm:
`dang_nhap` (cookie → kiểm bằng `init()` lấy `SNlM0e`; mật khẩu → đăng nhập qua trình duyệt rồi đọc cookie
`__Secure-1PSID` từ `google.com`; `dang_nhap_lai` dùng mật khẩu đã lưu), `lam_moi_phien` (tầng a — Google không có
endpoint làm mới công khai nên chỉ kiểm phiên), `dang_nhap_tu_dong` (tầng b — 2 lần hỏng liên tiếp thì ngừng, tránh
bị khoá), `tai_khoan_ke`/`danh_dau_hong` (tầng c), `mat_khau_da_luu`, `co_tai_khoan`, `ho_so_trinh_duyet`. Chế độ
«chỉ cookie» thì tầng (b) bị bỏ qua. CAPTCHA/2FA/xác minh thiết bị → `can_nguoi`, dừng ngay, không cố vượt. Kiểm với
máy chủ giả trong `test/test_web2api_nv89_gemini_web.py`; **chưa kiểm với dịch vụ thật/Chrome** — luồng đăng nhập
Google thật có thể có thêm bước (chọn tài khoản, thử thách xác minh) mà khung hiện tại chưa mô phỏng.

**Cách cài.**

1. Xem thông báo: `curl -s -H "Authorization: Bearer $K" $W/api/modules/thong-bao` — có `"id": "gemini-web"`.
2. Tải về: `curl -s -X POST -H "Authorization: Bearer $K" $W/api/nguon-git/cai/gemini-web`
3. Cài và kiểm cấu hình:
   ```bash
   curl -s -X POST -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
     -d '{"cau_hinh": {"cookies": ["__Secure-1PSID=<dán cookie>; __Secure-1PSIDTS=<dán cookie>"]}}' \
     $W/api/modules/gemini-web/cai
   ```

**Gọi công cụ và đầu ra có cấu trúc (NV134).**
- **Gọi công cụ (tool_calls):** Khi yêu cầu có `tools` (`tool_choice` ≠ "none"), module tiêm giao thức văn bản nghiêm ngặt mô tả danh sách công cụ và JSON Schema. Model chỉ được phép gọi các công cụ đã khai báo trong yêu cầu (tên lạ bị bỏ hoàn toàn nhằm chống prompt injection), tham số được kiểm tra theo JSON Schema (sai kiểu hoặc thiếu thẻ đóng bị loại bỏ, không đoán). Giới hạn tối đa 16 lời gọi/lượt và độ dài tham số ≤ 65536 ký tự. ID lời gọi ngẫu nhiên mới mỗi lượt dạng `call_<24 hex>`.
- **Stream tool_calls:** Bộ lọc `LocToolCallStream` chặn không phát nửa lời gọi hoặc cú pháp giao thức thô ra stream văn bản; gom đủ toàn bộ lời gọi rồi phát qua chunk `tool_calls` và `finish_reason: "tool_calls"`.
- **Đầu ra có cấu trúc (Structured Outputs):** Hỗ trợ `response_format` kiểu `json_object` và `json_schema`. Do giao diện web không có constrained decoding, module áp dụng nguyên tắc «cố gắng hết sức»: chèn chỉ dẫn JSON nghiêm ngặt, kiểm tra lại bằng JSON Schema (hỗ trợ type, properties, required, items, enum, min/max...; từ khoá `pattern` chưa hỗ trợ, bị từ chối có chủ đích để ngăn ngừa hoàn toàn nguy cơ ReDoS). Nếu sai, tự động thử lại tối đa 1 lần kèm thông báo lỗi; nếu vẫn sai trả 502 với mã `structured_output_failed`.
- **Giới hạn:** Phiên hội thoại (nối nhiều lượt vào cùng một cuộc trò chuyện web): làm sau.
- **Tham số bỏ qua:** `temperature`, `top_p`, `max_tokens`, `parallel_tool_calls`, `safety` được chấp nhận và không báo lỗi, được ghi nhận là không có tác dụng trên giao diện web. Giới hạn prompt tối đa 120,000 ký tự (vượt quá trả 413 rõ ràng).

---

### Module chatgpt-web — ChatGPT Web (chatgpt.com, Bearer token)

**Mô tả.** Trò chuyện với ChatGPT bản web qua API web nội bộ của chatgpt.com
(`POST /backend-api/f/conversation`, SSE), xác thực bằng Bearer access token do
người dùng dán — **miễn phí, không cần API key, không browser, không tự đăng
nhập**. Luồng giao tiếp học từ kho tham khảo `chatgpt2api`
(`services/openai_backend_api.py`, tự cài đặt bằng `httpx`): kiểm token bằng
`GET /backend-api/me` → POST hội thoại với payload `{action: "next", messages,
model, parent_message_id, …}` → bóc SSE lấy `message.content.parts` của
assistant; stream tính delta giữa các sự kiện. Mã nguồn: `modules/chatgpt-web/`.
Tiền tố model: `chatgpt-web` (`chatgpt-web/4o`, `chatgpt-web/4o-mini`,
`chatgpt-web/4.1`, `chatgpt-web/4.1-mini`, `chatgpt-web/o3`, `chatgpt-web/o4-mini`).

**Tái dùng hồ sơ Google (NV93).** Ngoài đường dán token, module có
`tai_dung_ho_so(ho_so, trinh_duyet)`: mở trang đăng nhập TRONG hồ sơ Google đã
đăng nhập → bấm «Continue with Google» (không nhập lại gì) → lấy access_token
từ `/api/auth/session` → kiểm qua `/backend-api/me` → suy gói Free/Plus/Pro từ
`/backend-api/accounts/check` → thêm tài khoản RIÊNG của module (khoá
`tk-<băm>`). Model theo gói; CAPTCHA/Cloudflare/2FA → `can_nguoi` ngay. Học
bước đăng nhập từ kho công khai TriTue2011/chatgpt2api
(`captcha-solver/src/chatgpt_login.py`, chỉ đọc lấy hiểu, tự viết lại).
**Chưa kiểm với chatgpt.com thật.**

**Mô hình theo thực tế tài khoản (NV102).** Danh sách model lấy từ nguồn thật qua điểm cuối `GET /backend-api/models` cho từng tài khoản qua `lay_model()`. Mỗi model có id ổn định `chatgpt-web/<slug>`, nhãn hiển thị tách riêng (từ title hoặc chuẩn hoá slug). Bảng tĩnh chỉ dùng làm dự phòng khi chưa lấy được hoặc lấy thất bại. Khám phá được lưu bền vững vào kho riêng để khôi phục khi nạp lại. Gọi model không có trả lỗi 400 rõ ràng, không fallback âm thầm. Định tuyến chuẩn xác theo tài khoản có model. **CHƯA KIỂM với chatgpt.com thật** (kiểm bằng máy chủ giả).

**KHÁC các module web trước:** mỗi cấu hình có thể gắn `danh_tinh_id` (id `dt-…`
trong kho danh tính lõi) — một Gmail nhập một lần ở lõi, module chỉ giữ token
của mình trỏ về danh tính đó. Lúc cài, module kiểm danh tính tồn tại (không có
→ lỗi rõ ràng) và tự ghi mình vào sổ `gan` của danh tính (lũy đẳng) để lõi chặn
xoá danh tính còn tài khoản trỏ tới; hiển thị theo danh tính với email đã che.
Tài khoản cũ chưa gắn danh tính vẫn chạy y như trước.

**Cần gì.**
- Một hoặc nhiều Bearer access token của tab chatgpt.com đã đăng nhập (DevTools
  F12 → Application → Local Storage/cookie phiên). Token hết hạn thì dán lại
  (module chưa tự làm mới token).
- (Tuỳ chọn) một danh tính trong kho danh tính lõi (`/api/danh-tinh`).
- Mạng ra tới `chatgpt.com` (khớp `tai_nguyen.mang_ra` trong manifest).
- RAM/đĩa thêm: chưa đo.

**Cách cài.**

1. Xem thông báo: `curl -s -H "Authorization: Bearer $K" $W/api/modules/thong-bao` — có `"id": "chatgpt-web"`.
2. Tải về: `curl -s -X POST -H "Authorization: Bearer $K" $W/api/nguon-git/cai/chatgpt-web`
3. Cài đặt cấu hình:

   ```bash
   curl -s -X POST -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
     -d '{"cau_hinh": {"tai_khoan": ["<dán token>"], "danh_tinh_id": "dt-<id nếu có>"}}' \
     $W/api/modules/chatgpt-web/cai
   ```

   Token lưu riêng trong kho bí mật (quyền 0600), chỉ hiện dạng che `…abcd`,
   không bao giờ hiện lại hay vào log. Lúc cài, module kiểm từng token bằng
   `GET /backend-api/me` (rẻ, không tốn lượt chat); token bị 401/403 bị đánh dấu
   hỏng, token lỗi tạm (5xx/mạng) vẫn được thử lại ở lượt sau.

**Cấu hình.**

| Trường | Bắt buộc | Ý nghĩa |
|---|---|---|
| `tai_khoan` | Có | Danh sách Bearer token — mỗi phần tử là một tài khoản (tự xoay vòng khi lỗi); lưu riêng trong kho bí mật, chỉ hiện dạng che |
| `danh_tinh_id` | Không | ID danh tính (`dt-…`) trong kho danh tính lõi; gắn để hiển thị theo danh tính (email che) và để lõi chặn xoá danh tính còn tài khoản trỏ tới |
| `co_so_url` | Không | Địa chỉ gốc thay cho `https://chatgpt.com` — CHỈ dùng cho kiểm thử với máy chủ giả; bị kiểm chống SSRF |

**Ví dụ dùng.**

```bash
curl -s -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
  -d '{"model": "chatgpt-web/4o", "messages": [{"role": "user", "content": "Xin chào"}]}' \
  $W/v1/chat/completions
```

Model: `chatgpt-web/4o` (mặc định), `chatgpt-web/4o-mini`, `chatgpt-web/4.1`,
`chatgpt-web/4.1-mini`, `chatgpt-web/o3`, `chatgpt-web/o4-mini`. Tên `auto`
(hoặc bỏ trống) dùng model mặc định; tên lạ bị chỉ đích danh → `400` (không âm
thầm chạy model khác).

**Sự cố thường gặp.**
- `401` «Mọi tài khoản chatgpt-web đều bị từ chối» — token hết hạn hoặc không
  hợp lệ: dán lại token mới. Có nhiều token thì module tự chuyển sang token kế
  khi tài khoản hiện tại bị 401/403/429/5xx; tài khoản từng lỗi vẫn được thử lại
  ở lượt sau (không bao giờ chặn lựa chọn cuối) và khoẻ lại ngay khi trả lời được.
- `429` «bị giới hạn lượt» — đợi một lúc rồi thử lại.
- `502`/`504` — phía chatgpt.com lỗi hoặc chậm: thử lại sau. Thông báo chỉ nêu
  mã và kiểu lỗi; nội dung đáp án thô của OpenAI và token không bao giờ lộ.

---

### Claude qua chính chương trình Claude Code (máy chủ Rust)

Chỉ bật khi đặt `CLAUDE_CLI_BIN` (đường tới chương trình `claude`) và `CLAUDE_CLI_HOMES` (một hay nhiều thư mục `CLAUDE_CONFIG_DIR`, ngăn bằng dấu hai chấm,
mỗi thư mục là một tài khoản mà chủ của nó đã tự chạy `claude auth login`). Tiền tố model: `clc/…`. Máy chủ chỉ chạy chương trình gốc cho từng
câu hỏi, không đọc và không giữ phiên đăng nhập; chương trình chạy không công cụ, không đọc cấu hình của máy, trong thư mục tạm riêng xoá sau lượt.
Chỉ nhận chữ: yêu cầu có công cụ hoặc ảnh trả lỗi 400. Tài khoản hết lượt thì tự chuyển sang tài khoản kế trước khi có chữ đầu tiên.

### Module grok-web — Grok Web (grok.com, giao thức web)

**Mô tả.** Trò chuyện với Grok qua **giao thức WebSocket của web app grok.com** — **miễn phí, không cần
API key**, xác thực bằng cookie của người dùng đã đăng nhập. Mã nguồn: `modules/grok-web/`. Tiền tố model:
`grok` (bốn chế độ của web app: `grok/fast`, `grok/auto`, `grok/expert`, `grok/heavy`; `fast` là chế độ miễn
phí). Luồng một lượt chat: mở WebSocket `wss://grok.com/ws/mgw/?uid=<uid>` (cookie, `Origin:
https://grok.com`) → `session.create` (phiên tạm, không lưu lịch sử) → đợi `session.created` +
`conversation.attached` → `conversation.item.create` → `response.create` → đọc `response.chunk` /
`response.output_text.delta` tới `response.done`. Mọi đặc thù protocol nằm trong module; lõi chỉ định tuyến.

**Tái dùng hồ sơ Google (NV93).** Ngoài đường dán cookie, module có
`tai_dung_ho_so(ho_so, trinh_duyet)`: «Sign in with Google» TRONG hồ sơ Google
đã đăng nhập → đọc TẤT CẢ cookie grok.com trừ `cf_*` (giữ `cf_clearance`,
`__cf_bm`) → thêm tài khoản RIÊNG của module (khoá `tk-<băm>`). Cloudflare của
grok.com → NHẬN BẰNG CẤU TRÚC (403/503 + `cf-mitigated: challenge`) → `can_nguoi`
NGAY (NV90-A), KHÔNG tự tích/giải, không dịch vụ giải hộ, không che dấu vết.
KHÔNG đoán tên cookie phiên: «đã đăng nhập» = phiên dùng được. Học bước đăng
nhập từ kho công khai TriTue2011/chatgpt2api
(`captcha-solver/src/grok_web_login.py`, chỉ đọc lấy hiểu, tự viết lại).
**Chưa kiểm với grok.com thật.**

**Hai cửa của một tài khoản Grok (máy chủ Rust).** Grok CLI (`grok-cli/…`) và Grok Web (`grok/…`, có vẽ ảnh) dùng hai phiên riêng; đăng nhập
cửa này không mở cửa kia. Phiên của cửa Web nhận bằng một trong hai cách, cả hai chỉ quản trị gọi được và đòi xác nhận lại:

- `POST /api/tai-khoan/da-luu/{id}/phien-web/mo` mở trình duyệt riêng của tài khoản ở máy đăng nhập để người dùng tự đăng nhập một lần, trả ngay;
  có phiên rồi mà cửa CLI chưa nối thì mở tiếp trang cho phép của xAI cho người dùng bấm đồng ý, nên một lần ngồi là xong cả hai cửa. `?con_thieu=1`
  bỏ qua cửa Web đã có phiên. «Đăng nhập tự động» mà xAI từ chối trình duyệt tự động thì trang Tài khoản tự gọi đường này.
  `GET` cùng đường trả `{giai_doan, huong_dan}` với `giai_doan` là `khong_co_luot`, `dang_chay`, `thanh_cong` hoặc `loi`. Lần sau phiên hỏng, máy chủ
  tự mở lại đúng hồ sơ đó để lấy phiên mới, tối đa 6 giờ một lần mỗi tài khoản; không được thì báo người dùng và chờ đăng nhập lại.
- `PUT /api/tai-khoan/da-luu/{id}/phien-web` với `{"cookie": "k1=v1; k2=v2"}` nhận phiên tự dán, `DELETE` cùng đường gỡ phiên.

Phiên chỉ được lưu sau khi grok.com nhận nó. Phiên trùng người dùng với một tài khoản khác đã lưu bị từ chối (409), không gắn nhầm.

**Mô hình và model bổ sung (NV102).** grok.com không có điểm cuối lấy danh sách model qua web. Trên máy chủ Rust, tên chế độ lạ (`grok/<tên>`) được gửi nguyên cho grok.com, nên chế độ mới của họ dùng được ngay. Bốn chế độ mặc định: `grok/fast`, `grok/auto`, `grok/expert`, `grok/heavy`. Quản trị viên khai thêm model mới hoặc ghi đè nhãn hiển thị qua API `PUT /api/modules/grok-web/model-bo-sung` (lưu bền vững). Chat chỉ cho phép các chế độ tĩnh hoặc model bổ sung đã khai; gọi chế độ lạ trả lỗi 400 `invalid_request_error` (mã `model_not_found`), không tự rơi về `fast`. **CHƯA KIỂM với grok.com thật** (kiểm bằng máy chủ giả).

**Cần gì.**
- Gói Python `websockets`, `httpx` phải có trong ảnh (đã nằm trong `requirements.txt`).
- Một hoặc nhiều chuỗi cookie từ tab grok.com đã đăng nhập (DevTools F12 → Application → Cookies),
  dạng `k1=v1; k2=v2`; bắt buộc có cookie `sso`, nên kèm `x-userid` (thiếu thì module hỏi
  `https://grok.com/api/auth/session` để lấy uid).
- Mạng ra tới `grok.com`.

**Gắn danh tính chung (NV80, cùng khuôn NV77 của gemini-web).** Mỗi tài khoản có thể gắn một danh tính trong sổ
danh tính của lõi bằng khoá phụ `danh_tinh` gửi kèm khi cài — danh sách cùng thứ tự với `tai_khoan`, mỗi phần tử
là id danh tính (`dt-…`) hoặc `null` (không gắn). Tài khoản chưa gắn chạy y như trước. Gắn rồi thì tên hiển thị theo
danh tính (nhãn, không thì email che dạng `b***@gmail.com`) và module đăng ký tham chiếu với lõi: xoá danh tính còn
tài khoản trỏ tới bị chặn `409 con_tai_khoan`. Liên kết được nhớ trong kho riêng của module theo hash cookie nên
bền qua khởi động mà không cần gửi lại; gửi `danh_tinh` kèm `null` để gỡ gắn. Module khai
`can_module: ["vnc-xa"]` (dùng chung trình duyệt từ xa khi cần đăng nhập tay qua noVNC).

**Đăng nhập tự động + khôi phục nhiều tầng (NV89, cùng hợp đồng NV88 của chatgpt-web).** Module có đủ các hàm:
`dang_nhap` (cookie → kiểm bằng `lay_uid_tu_phien`; mật khẩu → đăng nhập qua X tại `x.com/login` (SSO) rồi đọc cookie
`sso`/`x-userid` từ `grok.com`; `dang_nhap_lai` dùng mật khẩu đã lưu), `lam_moi_phien` (tầng a),
`dang_nhap_tu_dong` (tầng b — 2 lần hỏng liên tiếp thì ngừng), `tai_khoan_ke`/`danh_dau_hong` (tầng c),
`mat_khau_da_luu`, `co_tai_khoan`, `ho_so_trinh_duyet`. CAPTCHA/2FA/xác minh thiết bị → `can_nguoi`, dừng ngay,
không cố vượt. Kiểm với máy chủ giả trong `test/test_web2api_nv89_grok_web.py`; **chưa kiểm với dịch vụ
thật/Chrome** — luồng SSO X thật chưa kiểm.

**Thử thách Cloudflare → «cần người» (NV90).** grok.com đặt Cloudflare Turnstile trước trang đăng nhập;
đo trên kho tham khảo (captcha-solver của chatgpt2api, 20/09/2026) cho thấy không cách tự động nào qua được —
nửa «tích ô» chỉ người làm được. Module **không** viết bộ tự tích/tự giải, không click vào iframe thử thách,
không gọi dịch vụ giải hộ, không che dấu vết tự động. Nhận ra thử thách bằng **cấu trúc, không dò chữ**:
phản hồi HTTP `403`/`503` kèm tiêu đề `cf-mitigated: challenge`, hoặc tín hiệu trình duyệt
`thu_thach_truy_cap` (mã mở trong hợp đồng `app/khoi_phuc_phien.py` — lõi không biết tên nhà cung cấp nào).
Gặp thử thách ở `dang_nhap`/`dang_nhap_tu_dong`/`lam_moi_phien` → báo `can_nguoi` **ngay** (không thử lại cho
hết giờ); lõi mở noVNC đúng workspace ở tầng (d). Người tích ô xong bấm «Đã xử lý»
(`POST /api/tai-khoan/khoi-phuc/xoa-can-nguoi`) thì lượt kế chạy tiếp nửa tự làm được (điền email/mật khẩu
hoặc dùng hồ sơ có sẵn, đọc cookie phiên) — «đã đăng nhập» được kết luận bằng cấu trúc (phiên dùng được khi
gọi kiểm phiên), không bằng tên cookie đoán mò. Thử thách **không** làm tăng bộ đếm «hỏng liên tiếp» tới mức
ngừng tự đăng nhập (người xử lý được thì không phải lỗi tài khoản). Chế độ dán cookie cho phép dán cả cookie
`cf_*` (vd `cf_clearance`) lấy từ trình duyệt thường — lưu ý: `cf_clearance` thường gắn với IP + trình duyệt
đã lấy nó, cookie lấy ở máy khác có thể không dùng được trên máy chủ; khi đó `403` thử thách vẫn hiện thành
«cần người», không thành «cookie sai». Kiểm bằng máy chủ + trình duyệt giả trong
`test/test_web2api_nv90_grok_cloudflare.py`; **chưa thử trên grok.com thật**.

**Đăng nhập tự động cố vượt thử thách (patch bổ sung NV90, theo lệnh chủ máy).** Logic
«nhận ra thử thách bằng cấu trúc + cố vượt tối đa 3 lượt + bó tay thì `can_nguoi`»
nằm ở LÕI dùng chung (`app/khoi_phuc_phien.py`: `vuot_thu_thach_toi_da`,
`la_captcha_chu`, hằng `SO_LUOT_VUOT_THU_THACH_TOI_DA` — mã mở, lõi không biết
tên nhà cung cấp) để NV91 tầng (b) «đăng nhập lại tự động» dùng luôn và mọi
module web dùng được. Tầng (b) của `khoi_phuc`: trước khi gọi module, nếu trình
duyệt báo tín hiệu `thu_thach_truy_cap` thì gọi helper lõi thay vì bỏ cuộc ngay;
không qua được → `can_nguoi` mà không gọi module. Sau mỗi lượt vượt đều đọc lại
tín hiệu để chắc chắn, không bao giờ coi việc gọi hàm là đã vượt; lỗi lạ khi cố
vượt → đóng cửa (`can_nguoi`).

grok-web chỉ giữ phần riêng: hai chế độ đăng nhập (cấu hình `che_do_dang_nhap`,
mặc định `truc_tiep`): `truc_tiep` — email + mật khẩu trực tiếp trên `x.com`
(như OpenAI); `google` — đăng nhập qua Google SSO, **phiên Google được lưu vào
kho riêng của module** để lần sau chỉ cần bấm «tiếp tục với Google», không nhập
lại. Trước mỗi lượt cố vượt đều kiểm captcha chữ / 2FA / xác minh bằng cấu trúc
(`la_captcha_chu`): gặp thì trả `can_nguoi` NGAY, KHÔNG cố vượt/giải — captcha
chữ «phát hiện được, không giải được» (cấm thêm gói mới nên không có OCR; cấm
dịch vụ giải hộ).

**Điểm cắm cho NV92:** helper lõi chỉ dùng hợp đồng `BoDieuKhienTrinhDuyet`
(`tin_hieu`/`vuot_thu_thach`). Khi NV92 thay `TrinhDuyetGia` bằng
`TrinhDuyetThat` (dịch vụ trình duyệt thật qua CDP), helper vẫn chạy không đổi —
chỉ cần `TrinhDuyetThat` hiện thực `vuot_thu_thach()` thật (thử bấm ô Turnstile
trên trang hiện tại, không che dấu vết, không gọi dịch vụ giải hộ).

**TRUNG THỰC: đo trên kho tham khảo (captcha-solver của chatgpt2api, 20/09/2026)
cho thấy 3 cách click ô Turnstile đều không ăn trên grok.com thật — bước vượt
này mới chỉ kiểm bằng trình duyệt giả, CHƯA KIỂM trên grok.com thật, chạy thật
có thể cần chỉnh.** Kiểm trong `test/test_web2api_nv90_grok_cloudflare.py`
(vượt thành công giả lập → đăng nhập tiếp; thất bại 3 lượt → `can_nguoi`; google
lần 2 không nhập lại; captcha chữ → `can_nguoi` ngay không vượt; bí mật không
vào log) và `test/test_web2api_nv90_bo_sung.py` (helper lõi, tầng (b), captcha).

### Module claude-web — Claude Web (claude.ai)

**Mô tả.** Trò chuyện với Claude qua API web nội bộ của claude.ai, xác thực bằng
cookie/sessionKey do người dùng dán — **miễn phí, không cần API key, không
browser, không tự đăng nhập**. Mã nguồn: `modules/claude-web/`. Tiền tố model:
`clw` (vd `clw/sonnet`, `clw/opus`, `clw/haiku`, `clw/auto`). Luồng mỗi lượt:
`GET /api/organizations` → chọn tổ chức có khả năng «chat» → tạo hội thoại mới
→ `POST …/chat_conversations/{id}/completion` đọc SSE. Mọi đặc thù giao thức nằm
trong module; lõi chỉ định tuyến.

**Tái dùng hồ sơ Google (NV93).** Ngoài đường dán cookie, module có
`tai_dung_ho_so(ho_so, trinh_duyet)`: mở claude.ai (đi tắt nếu hồ sơ đã có cookie
`sessionKey` còn hiệu lực) → `/login` → «Continue with Google» (popup, chọn tài
khoản Google trong hồ sơ, không nhập lại gì) → đọc `sessionKey` → kiểm phiên +
đọc org qua `GET /api/organizations` (org có capability «chat») → thêm tài khoản
RIÊNG của module (khoá `tk-<băm>`, kho riêng). CAPTCHA/2FA/xác minh → `can_nguoi`
ngay. Suy gói Free/Pro: `khong_ro` (**CHƯA KIỂM** — chưa có cấu trúc suy gói từ
claude.ai thật). Học bước đăng nhập từ kho công khai TriTue2011/chatgpt2api
(`captcha-solver/src/claude_web_login.py`, chỉ đọc lấy hiểu, tự viết lại).
**Chưa kiểm với claude.ai thật.**

**Mô hình và model bổ sung (NV102).** claude.ai bản web không có điểm cuối danh sách model công khai; bảng tĩnh gồm các bí danh thân thiện (`clw/sonnet`, `clw/opus`, `clw/haiku`…). Quản trị viên khai thêm model mới hoặc ghi đè nhãn hiển thị qua API `PUT /api/modules/claude-web/model-bo-sung` (lưu bền vững). Khi chat tới model bổ sung, module tự động chuyển tiếp mã model xuống claude.ai. **CHƯA KIỂM với claude.ai thật** (kiểm bằng máy chủ giả).

**Cần gì.**
- Một hoặc nhiều bộ cookie từ tab claude.ai đã đăng nhập (DevTools F12 →
  Application → Cookies), dạng `k1=v1; k2=v2`, hoặc chỉ giá trị `sessionKey`.
- Mạng ra tới `claude.ai`.
- RAM/đĩa thêm: chưa đo.

**Cách cài.**

1. Xem thông báo: `curl -s -H "Authorization: Bearer $K" $W/api/modules/thong-bao` — có `"id": "grok-web"`.
2. Tải về: `curl -s -X POST -H "Authorization: Bearer $K" $W/api/nguon-git/cai/grok-web`
1. Xem thông báo: `curl -s -H "Authorization: Bearer $K" $W/api/modules/thong-bao` — có `"id": "claude-web"`.
2. Tải về: `curl -s -X POST -H "Authorization: Bearer $K" $W/api/nguon-git/cai/claude-web`
3. Cài đặt cấu hình:

   ```bash
   curl -s -X POST -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
     -d '{"cau_hinh": {"tai_khoan": ["sso=...; x-userid=..."]}}' \
     $W/api/modules/grok-web/cai
   ```

   Cookie được lưu riêng trong kho bí mật (quyền 0600), chỉ hiện dạng che `…abcd`, không bao giờ hiện
   lại hay vào log. Trường `tai_khoan` khai `nhan_cookie` cho `grok.com` nên cũng nhận cookie trích từ
   trình duyệt của module `vnc-xa` (thêm vào cuối danh sách, khử trùng).
     -d '{"cau_hinh": {"cookies": ["sessionKey=..."]}}' \
     $W/api/modules/claude-web/cai
   ```

   Lúc cài, module kiểm từng bộ cookie bằng một lượt `GET /api/organizations`
   (không tốn tiền). Cookie bị từ chối (401/403) bị loại; cookie lỗi tạm
   (5xx/mạng) được giữ lại để thử sau.

**Cấu hình.**

| Trường | Bắt buộc | Ý nghĩa |
|---|---|---|
| `cookies` | Có | Một hoặc nhiều bộ cookie Google, dạng `k1=v1; k2=v2`. Trường bí mật: lưu tại kho bí mật (0600), chỉ hiện dạng che `…abcd`, không vào log hay phản hồi. Nhiều bộ thì xoay vòng khi lỗi. |
| `co_so_url` | Không | Địa chỉ gốc thay cho `https://gemini.google.com` — CHỈ dùng cho kiểm thử với máy chủ giả; bị kiểm chống SSRF. |

Manifest khai `"nhan_cookie": {"mien": "gemini.google.com"}` trên trường `cookies` nên dùng được đường «Lấy cookie
sang module» của module `vnc-xa` (đăng nhập tay trên server rồi đưa cookie sang, không chép bằng tay).

Lúc **Cài đặt**, module kiểm từng bộ cookie bằng `init()` (GET trang chủ lấy mã phiên `SNlM0e`) — rẻ, không tốn lượt
chat. Bộ nào bị 401/403 thì đánh dấu hỏng (`khoa_hong`), bộ lỗi tạm thời vẫn được thử lại ở lượt sau.
| `tai_khoan` | Có | Danh sách chuỗi cookie — mỗi phần tử là một tài khoản (tự xoay vòng khi lỗi); lưu riêng trong kho bí mật |
| `ws_url` | Không | Ghi đè địa chỉ WebSocket (mặc định `wss://grok.com/ws/mgw/`); chỉ dùng cho kiểm thử hoặc qua proxy |
| `cookies` | Có | Danh sách bộ cookie (xoay vòng), lưu riêng trong kho bí mật. Cookie hết hạn thì đăng nhập lại claude.ai và dán lại. |
| `base_url` | Không | Mặc định `https://claude.ai`; chỉ đổi khi trỏ máy chủ giả để kiểm thử. |

**Ví dụ dùng.**

```bash
curl -s -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
  -d '{"model": "gemini-web/3.5-flash", "messages": [{"role": "user", "content": "Xin chào"}]}' \
  $W/v1/chat/completions
```

Model: `gemini-web/3.5-flash` (mặc định), `gemini-web/3.1-pro`, `gemini-web/3.5-flash-lite`. Tên `auto` (hoặc bỏ trống)
dùng model mặc định; bí danh `flash`/`pro`/`flash-lite` cũng dùng được; tên lạ bị chỉ đích danh → `400`
(không âm thầm chạy model khác).

**Sự cố thường gặp.**
- `401` «Mọi tài khoản gemini-web đều bị từ chối» — cookie hết hạn hoặc không hợp lệ: đăng nhập lại
  gemini.google.com trên trình duyệt rồi export lại cookie. Có nhiều bộ cookie thì module tự chuyển sang bộ kế khi
  tài khoản hiện tại bị 401/403/429/5xx; tài khoản từng lỗi vẫn được thử lại ở lượt sau (không bao giờ chặn lựa
  chọn cuối) và khoẻ lại ngay khi trả lời được.
- `429` «bị giới hạn lượt» — đợi một lúc rồi thử lại.
- `502`/`504` — phía Google lỗi hoặc chậm: thử lại sau. Thông báo chỉ nêu mã và kiểu lỗi; nội dung đáp án thô của
  Google và cookie **không bao giờ** xuất hiện trong phản hồi hay nhật ký.
- `400` «model … không có» — chọn trong danh sách `GET /v1/models`.

**Giới hạn.**
- **Chưa kiểm với dịch vụ thật** — chỉ kiểm với máy chủ giả trong `test/test_web2api_gemini-web.py` (38 test).
  Giao thức web của Google không chính thức và có thể đổi bất cứ lúc nào; Google đổi web có thể làm module ngừng
  hoạt động — dùng cá nhân, tự chịu rủi ro.
- Ảnh/video chưa làm ở giai đoạn này: phần ảnh trong `messages` bị bỏ qua, chỉ gửi văn bản.
- Không tự xoay `__Secure-1PSIDTS` bền vững qua restart (kho tham khảo xoay ~600s và ghi cache ra đĩa): cookie mới
  do Google đặt qua `Set-Cookie` chỉ sống trong RAM của phiên client hiện tại; cookie trong kho cấu hình không tự
  làm mới — hết hạn thì export lại bằng tay.
  -d '{"model": "grok/fast", "messages": [{"role": "user", "content": "Xin chào"}]}' \
  -d '{"model": "clw/sonnet", "messages": [{"role": "user", "content": "Xin chào"}]}' \
  $W/v1/chat/completions
```

**Sự cố thường gặp.**
- `401` «Phiên Grok hết hạn hoặc cookie bị từ chối»: đăng nhập lại grok.com trên trình duyệt rồi cập nhật
  cookie. Có nhiều tài khoản thì module tự chuyển sang tài khoản kế khi lỗi xảy ra trước khi có chữ nào;
  tài khoản bị từ chối vẫn được thử lại ở lượt sau.
- `429` «hết lượt»: tài khoản đã hết lượt cho chế độ này — module cho tài khoản đó nghỉ một lúc rồi chuyển
  sang tài khoản kế (kèm `Retry-After`).
- `502`: grok.com lỗi giữa chừng hoặc kết thúc phiên với trạng thái lỗi.
- Lỗi giữa stream kết thúc không có `[DONE]`: đã có chữ thì module không xoay tài khoản để khỏi hỏi Grok
  hai lần.

**Giới hạn.**
- Giao thức nội bộ đã reverse-engineer, không chính thức — grok.com đổi web app có thể làm module ngừng
  hoạt động.
- Chưa kiểm với grok.com thật (cần cookie tài khoản thật); mới kiểm với máy chủ giả lập WebSocket.
- Ảnh/video chưa hỗ trợ (phần media trong tin nhắn bị bỏ qua ở giai đoạn này).
- Chế độ trong tên model (`grok/fast`…) được giữ nguyên theo lựa chọn của người gọi — hết lượt thì module
  chuyển tài khoản, không tự hạ chế độ.
- Điều khoản của Grok cấm reverse engineering — dùng cá nhân, tự chịu rủi ro.
- `401` «Cookie claude.ai không hợp lệ hoặc hết hạn»: đăng nhập lại claude.ai trên trình duyệt rồi dán lại cookie ở Hệ thống → AI.
- `429` «hết hạn mức»: mọi tài khoản đều bị claude.ai giới hạn — đợi hạn mức hồi rồi thử lại.
- `502` «Dịch vụ claude.ai lỗi»: lỗi tạm thời phía claude.ai — thử lại sau.
- Lỗi giữa stream kết thúc bằng sự kiện `error`, không có `[DONE]`.

**Giới hạn.**
- Giao thức nội bộ đã reverse-engineer, không chính thức — Anthropic đổi web app có thể làm module ngừng hoạt động.
- Chưa kiểm với claude.ai thật (chỉ máy chủ giả lập).
- Chưa hỗ trợ ảnh/video (yêu cầu có ảnh → `400`).
- Không đọc Gmail. Đăng nhập lại tự động khi cookie hết hạn: có (NV89, qua trình duyệt + mật khẩu đã lưu) — chưa kiểm với claude.ai thật.
- Cookie chính là tài khoản của bạn: không commit, không chia sẻ.

**Gắn danh tính chung (NV80, cùng khuôn NV77 của gemini-web).** Mỗi tài khoản có thể gắn một danh tính trong sổ
danh tính của lõi bằng khoá phụ `danh_tinh` gửi kèm khi cài — danh sách cùng thứ tự với `cookies`, mỗi phần tử
là id danh tính (`dt-…`) hoặc `null` (không gắn). Tài khoản chưa gắn chạy y như trước. Gắn rồi thì tên hiển thị theo
danh tính (nhãn, không thì email che dạng `b***@gmail.com`) và module đăng ký tham chiếu với lõi: xoá danh tính còn
tài khoản trỏ tới bị chặn `409 con_tai_khoan`. Liên kết được nhớ trong kho riêng của module theo hash cookie nên
bền qua khởi động mà không cần gửi lại; gửi `danh_tinh` kèm `null` để gỡ gắn. Module khai
`can_module: ["vnc-xa"]` (dùng chung trình duyệt từ xa khi cần đăng nhập tay qua noVNC).

---

**Đăng nhập tự động + khôi phục nhiều tầng (NV89, cùng hợp đồng NV88 của chatgpt-web).** Module có đủ các hàm:
`dang_nhap` (cookie → kiểm bằng `lay_org_id()`; mật khẩu → mở `claude.ai/login` qua trình duyệt rồi đọc cookie
`sessionKey`; `dang_nhap_lai` dùng mật khẩu đã lưu), `lam_moi_phien` (tầng a), `dang_nhap_tu_dong` (tầng b — 2 lần
hỏng liên tiếp thì ngừng), `tai_khoan_ke`/`danh_dau_hong` (tầng c), `mat_khau_da_luu`, `co_tai_khoan`,
`ho_so_trinh_duyet`. CAPTCHA/2FA/xác minh thiết bị → `can_nguoi`, dừng ngay, không cố vượt. Kiểm với máy chủ giả
trong `test/test_web2api_nv89_claude_web.py`; **chưa kiểm với dịch vụ thật/Chrome** — claude.ai không có ô mật khẩu
Anthropic (chỉ mã email hoặc «Continue with Google» SSO) nên chi tiết SSO thật chưa kiểm.

### Module grok-api — Grok API (xAI)

**Mô tả.** Gọi các model Grok bằng **khoá API chính thức của xAI** qua endpoint tương thích OpenAI
(`https://api.x.ai/v1`): trò chuyện (kể cả stream). Khác module `grok-web`: đường này là API chính thức —
**không qua Cloudflare, không cần đăng nhập web hay cookie**. Module chuyển tiếp thẳng tới xAI qua bộ
chuyển tiếp dùng chung của lõi (`app/chuyen_tiep.py`); giá trị thêm vào: xoay vòng nhiều khoá, cho khoá nghỉ
khi hết hạn mức/bị từ chối, đổi địa chỉ gốc, chuẩn hoá lỗi, danh sách model, kiểm sức khoẻ. Mã nguồn:
`modules/grok-api/`. Tiền tố model: `grok-api` (vd `grok-api/grok-4`). Hạng: `A`.

**Cần gì.**
- Một hoặc nhiều khoá API lấy ở https://console.x.ai (đăng nhập tài khoản xAI, tạo API key trong mục API Keys).
- Container ra được Internet tới `api.x.ai`.
- RAM/đĩa thêm: chưa đo.

**Cách cài.**

1. Xem thông báo: `curl -s -H "Authorization: Bearer $K" $W/api/modules/thong-bao` — có `"id": "grok-api"`.
2. Tải về: `curl -s -X POST -H "Authorization: Bearer $K" $W/api/nguon-git/cai/grok-api`
3. Cài đặt cấu hình:

   ```bash
   curl -s -X POST -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
     -d '{"cau_hinh": {"api_keys": ["xai-..."]}}' \
     $W/api/modules/grok-api/cai
   ```

   Lúc cài, module kiểm từng khoá bằng `GET /models` thật (rẻ, không tốn token); khoá bị từ chối
   (401/403) bị loại, chỉ giữ khoá gọi được. Khoá lưu riêng trong kho bí mật (quyền 0600), chỉ hiện dạng
   che `…abcd`, không bao giờ hiện lại hay vào log.

**Cấu hình.**

| Trường | Bắt buộc | Ý nghĩa |
|---|---|---|
| `api_keys` | Có | Danh sách khoá API xAI (hoặc một chuỗi, các khoá cách nhau bằng dấu phẩy/xuống dòng). Lưu ở kho bí mật (0600); không API nào trả lại khoá. |
| `base_url` | Không | Địa chỉ gốc thay cho `https://api.x.ai/v1` — chỉ đổi khi đi qua proxy trong mạng nhà; bị kiểm chống SSRF (`app/tu_xa.py`). |

**Ví dụ dùng.**

```bash
curl -s -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
  -d '{"model": "grok-api/<tên model>", "messages": [{"role": "user", "content": "Xin chào"}]}' \
  $W/v1/chat/completions
```

(tên model lấy từ `GET $W/v1/models` — danh sách do xAI trả, module không viết cứng).

**Sự cố thường gặp.**
- `401` «Incorrect API key» — khoá sai hoặc bị thu hồi: tạo khoá mới ở console.x.ai rồi cài lại.
- `429` — hết hạn mức: module tự cho khoá nghỉ rồi xoay sang khoá kế; hết khoá thì đợi theo `Retry-After`.
- `404` model không có — tên model sai hoặc khoá đó không có quyền: lấy tên đúng từ `/v1/models`.

**Giới hạn.**
- Chỉ khả năng chat; chưa có ảnh/video (xAI chưa mở qua endpoint này).
- **Chưa kiểm với api.x.ai thật** (cần khoá xAI thật) — mới kiểm với máy chủ giả
  (`test/test_web2api_nv90_grok_api.py`).

### Module viettel-ai — Viettel AI

**Mô tả.** Đọc tiếng Việt ra tiếng, nghe ra chữ, đọc biển số và giấy tờ xe, trò chuyện bằng Viettel AI. Có hai nguồn,
nhập một hoặc cả hai: token gói Trải nghiệm (có lượt miễn phí) và khoá API Model Hub. Đọc và nghe dùng gói Trải nghiệm
trước; hết lượt hoặc lỗi thì sang Model Hub. **Chỉ chạy trên lõi Rust** (`rust/may-chu/src/viettel_ai.rs`); lõi Python
cài được nhưng báo rõ là không chạy. Tiền tố model: `viettel-ai`. Hạng: `A`.

**Cần gì.** Tài khoản ở https://viettelai.vn; container ra được Internet tới `viettelai.vn`.

**Cách cài.** `POST $W/api/modules/viettel-ai/cai` với `{"cau_hinh": {"token_trai_nghiem": ["…"], "api_keys": ["…"]}}`.
Mỗi token được kiểm bằng một câu đọc rất ngắn, tốn 8 ký tự hạn mức.

**Cấu hình.**

| Trường | Bắt buộc | Ý nghĩa |
|---|---|---|
| `token_trai_nghiem` | Cần ít nhất một trong hai | Token gói Trải nghiệm: đọc, nghe, biển số xe |
| `api_keys` | Cần ít nhất một trong hai | Khoá Model Hub: trò chuyện, đọc giấy tờ xe, dự phòng cho đọc và nghe |

**Ví dụ dùng.**

```bash
curl -s -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
  -d '{"model": "viettel-ai/<tên model>", "input": "Xin chào cả nhà"}' $W/v1/audio/speech -o chao.mp3
```

**Giới hạn.**
- Gói Trải nghiệm đọc tối đa 500 ký tự mỗi lượt. Bài dài được chia theo câu, gọi nhiều lượt rồi nối thành một tệp; một
  đoạn hỏng thì cả bài chuyển sang Model Hub, không trả bài thiếu đoạn.
- Nghe qua Model Hub mà người gọi không nêu ngôn ngữ thì w2a khai tiếng Việt.
- **Chưa kiểm với khoá thật** — mới kiểm với máy chủ giả (`rust/may-chu/tests/viettel_ai.rs`).

### Module google-flow — Google Flow

**Mô tả.** Tạo video bằng Google Flow (flow.google.com) với tài khoản Google của bạn. Mỗi video trừ điểm Flow của tài
khoản. **Chỉ chạy trên lõi Rust** (`rust/may-chu/src/google_flow.rs`). Model: `google-flow/video`. Hạng: `A`.

**Cần gì.** Máy đăng nhập (`dich-vu/may-dang-nhap`) đã nối, đã bật nhóm `luong_anh`, và tài khoản Google đã đăng nhập ở đó.

**Cách cài.** `POST $W/api/modules/google-flow/cai` với `{"cau_hinh": {"tai_khoan": "ten@gmail.com, ten2@gmail.com"}}`. Lúc cài
chỉ kiểm dạng email, không mở trang Flow.

**Cấu hình.**

| Trường | Bắt buộc | Ý nghĩa |
|---|---|---|
| `tai_khoan` | Có | Email Google, nhiều email thì cách nhau bằng dấu phẩy |

**Ví dụ dùng.**

```bash
curl -s -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
  -d '{"model": "google-flow/video", "prompt": "Mèo đi dạo trên bãi biển", "aspect_ratio": "9:16"}' $W/v1/videos
```

Hỏi trạng thái và tải tệp như mọi model video khác. Kèm `image` để làm video từ ảnh.

**Giới hạn.**
- **Chưa chạy được thật.** Lõi Rust gọi `POST /v1/google/flow/video` của máy đăng nhập; đường đó chưa viết, nên hiện báo
  «máy đăng nhập bản này chưa có phần tạo video». Đường `/v1/google/flow/generate-video` cũ viết cho giao diện labs.google
  mà Google đã bỏ, nên không dùng lại.
- Khung hình chỉ có 16:9 và 9:16.
- Tài khoản hết điểm nghỉ 1 giờ, hết phiên thì nghỉ ngắn rồi được thử lại; cả hai đều chuyển sang tài khoản kế. Đăng nhập lại
  ở máy đăng nhập là dùng tiếp được, không phải cài lại module. Google chặn, lời mô tả bị từ chối hoặc quá 12 phút thì dừng hẳn, không gửi lại và không thử tài khoản khác, vì có thể đã trừ điểm.
- Flow không có API chính thức: Google đổi trang thì module có thể ngừng chạy, và Google có thể hạn chế tài khoản dùng tự động.

### Module meta-ai — Meta AI (meta.ai)

**Mô tả.** Trò chuyện, tìm web, vẽ và sửa ảnh, tạo video bằng tài khoản Meta của bạn, qua đúng giao thức của trang meta.ai
(WebSocket). **Chỉ chạy trên lõi Rust** (`rust/may-chu/src/meta_ai.rs`); lõi Python cài được nhưng báo rõ là không
chạy. Tiền tố model: `meta-ai`. Hạng: `A`.

**Cần gì.** Một tài khoản Meta vào được meta.ai (Muse dùng chung tài khoản này); dịch vụ `may-dang-nhap` để đăng nhập;
container ra được Internet tới `meta.ai` và `fbcdn.net`.

**Cách cài.** `POST $W/api/modules/meta-ai/cai` với `{"cau_hinh": {}}`, rồi vào **Hệ thống → AI** thêm tài khoản và bấm
«Đăng nhập». Đã lưu tài khoản cho Muse thì chỉ cần nhập email.

**Cấu hình.** Không có trường nào.

**Ví dụ dùng.**

```bash
curl -s -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
  -d '{"model": "meta-ai/<tên model>", "messages": [{"role": "user", "content": "Xin chào"}]}' $W/v1/chat/completions
```

Tạo video: model `meta-ai/video` ở `/v1/videos`, cách gọi ở mục «Tạo video» phía trên.

**Giới hạn.**
- Không phải API chính thức: Meta đổi trang thì module có thể ngừng chạy.
- Video luôn dài 10 giây dù xin khác; khung hình theo tỉ lệ gần nhất trong 16:9, 9:16, 1:1.
- Meta đòi mã gửi về email lúc đăng nhập thì cần người nhập, trừ khi đã khai hộp thư cho `doc-ma-hop-thu`.

### Kho danh tính và API danh tính (lõi)

**Mô tả.** Sổ danh bạ tập trung của lõi (NV67): mỗi email chỉ nhập **một lần** thành một «danh tính»;
các module provider (gemini-web, grok-web…) gắn tài khoản của mình vào danh tính đó thay vì mỗi module
giữ một bản email riêng. Lõi **không chứa tên nhà cung cấp nào**: bản ghi chỉ có `id`, `email`, `nhan`
và danh sách id module đã gắn (`gan`).

- Kho: `app/danh_tinh.py`; lưu ở `<WEB2API_DATA>/bi_mat/danh_tinh.json` qua `kho.doc_bi_mat`/`ghi_bi_mat` —
  mã hoá AES-256-GCM khi nghỉ (khi đã cấu hình `WEB2API_KHOA_CHINH`), tệp quyền 0600, thư mục cha 0700.
- Email chuẩn hoá `strip` + `casefold` (hoa/thường coi như một); trùng → `400` `email_ton_tai`.
- `id` ổn định sinh từ email đã chuẩn hoá (`dt-` + 16 ký tự hex của SHA-256): xoá rồi tạo lại vẫn id cũ.
- Gắn (`POST /api/danh-tinh/{id}/gan`) đòi module **đã cài** (chưa cài → `404` `module_chua_cai`),
  lũy đẳng (gắn lại không trùng); gỡ (`…/go`) khi chưa gắn → `404` `khong_gan`.
- Xoá danh tính còn tài khoản provider trỏ tới → `409` `con_tai_khoan` kèm danh sách module (tránh mồ côi).
- Mọi đường chỉ quản trị; id lạ → `404` đồng nhất (không lộ tồn tại).
- Mọi thao tác đổi trạng thái ghi vào sổ thao tác quản trị (`quan_tri`).

**Danh tính dùng chung cho module đăng nhập bằng Gmail/email — NV91-P1.**
Mô hình (chốt 17/10 theo c2a + NV92): «danh tính dùng chung» = HỒ SƠ GOOGLE — một hồ sơ
trình duyệt = một Gmail đã đăng nhập sống; mỗi provider gắn tài khoản ĐỘC LẬP của nó vào hồ sơ
đó («tái dùng» ở tab Provider). Không có hai kho danh tính song song.

- Module khai trong `manifest.json`: `"dang_nhap_bang": "gmail"` (hoặc `"email"`).
  Lõi đọc qua `danh_tinh.khai_dang_nhap_bang_email(manifest)` mà không cần biết tên nhà cung cấp.
  Bốn module web hiện có (`chatgpt-web`, `gemini-web`, `grok-web`, `claude-web`) đều khai `"gmail"`.
- Lõi cung cấp (mã: `app/danh_tinh.py`, đều sau xác thực quản trị):
  - `GET /api/danh-tinh/chua-gan?module_id=…` → danh tính CHƯA gắn vào module này
    (giao diện hiện «Gmail có sẵn» để tái dùng thay vì nhập lại email);
  - `POST /api/danh-tinh/tao-va-gan` (`email`, `nhan` tuỳ chọn, `module_id`) →
    tạo-nếu-chưa-có + gắn trong MỘT vùng găng (hai yêu cầu đồng thời không tạo trùng);
    `201` khi tạo mới, `200` + `da_co_san: true` khi gắn vào danh tính đã có;
  - `POST /api/danh-tinh/go-theo-module` (`module_id`) → gỡ module khỏi MỌI danh tính
    (dọn «gắn» mồ côi; lõi tự gọi khi gỡ module).
- Quy tắc an toàn: `module_id` sai khuôn → `400`; module chưa cài → `404` `module_chua_cai`
  (IDOR: không đoán được); không khoá → `401`; khoá khách → `403`.
- **Quyết định 1.2 (NV91): mật khẩu vẫn do TỪNG MODULE giữ trong kho riêng của nó**
  (như `mat_khau_da_luu` hiện nay); danh tính chung chỉ giữ email + nhãn. Lý do: tránh biến lõi
  thành «môi giới bí mật» xuyên ranh giới module — mỗi module giữ bí mật của chính nó trong kho
  mã hoá 0600 của mình, luồng tầng (b) đã xoá `BiMatTam` ngay sau dùng; «dùng chung mật khẩu» chỉ
  cần khi có luồng đăng nhập lại xuyên module thật sự, hiện chưa có (tái dùng hồ sơ Google ở tầng
  a2 không cần mật khẩu). Gỡ/hỏng ở module này không ảnh hưởng module kia — đã kiểm:
  cùng email gắn hai module, gỡ gắn một bên, bên kia còn nguyên; bản ghi công khai không bao giờ
  chứa cookie/mật khẩu.

Ví dụ:

```bash
DT=$(curl -s -H "Authorization: Bearer $KHOA" -H 'Content-Type: application/json' \
  -d '{"email": "ban@gmail.com", "nhan": "Gmail cá nhân"}' $W/api/danh-tinh | python3 -c 'import sys,json; print(json.load(sys.stdin)["danh_tinh"]["id"])')
curl -s -H "Authorization: Bearer $KHOA" -H 'Content-Type: application/json' \
  -d '{"module_id": "gemini-web"}' $W/api/danh-tinh/$DT/gan
curl -s -H "Authorization: Bearer $KHOA" $W/api/danh-tinh | python3 -m json.tool
```

**Giới hạn.**
- Chưa có giao diện (việc của agy sau); cookie/phiên/mật khẩu của từng tài khoản vẫn nằm trong kho
  riêng của module sở hữu theo quyết định 1.2 NV91 (xem trên).
- Email chỉ kiểm khuôn (có `@`), không xác minh sở hữu — việc đó của luồng đăng nhập (nhóm 3).

### Công cụ khôi phục quản trị dòng lệnh (lõi)

**Mô tả.** Tầng khôi phục cuối cùng khi mất mật khẩu quản trị hoặc mất 2FA (NV67 nhóm 5, việc 13):
công cụ dòng lệnh chạy **trực tiếp trên máy chủ** — ai chạm được vào máy mới đặt lại được. Cố ý
**không có đường web tương đương** (đó sẽ là cửa hậu).

- Mã: `app/khoi_phuc_quan_tri.py`; yêu cầu quyền đọc thư mục dữ liệu (`WEB2API_DATA`) — không đọc
  được → `500` `khong_doc_du_lieu`, không chạm gì.
- `python3 -m app.khoi_phuc_quan_tri dat-lai-mat-khau [--ten <ten>] [--mat-khau <mk>]`: đặt lại mật khẩu
  admin — đồng thời bật lại tài khoản, tắt 2FA (xoá mọi trường `totp_*`), xoá khoá đăng nhập sai theo tên.
  Không truyền `--mat-khau` → sinh ngẫu nhiên, in ra stdout **một lần** (không bao giờ vào log/nhật ký).
- `python3 -m app.khoi_phuc_quan_tri tat-2fa [--ten <ten>]`: chỉ tắt 2FA, không đổi mật khẩu.
- Nhiều admin mà không chỉ `--ten` → `400` `nhieu_admin`; không có admin → `404`.
- Mỗi lần dùng ghi một dòng nhật ký kênh `quan_tri` (mật khẩu mới không xuất hiện ở bất kỳ tệp log nào).

**Giới hạn.**
- Mất 2FA theo thiết kế chỉ khôi phục bằng công cụ này (không có đường web) — xem thêm
  `docs/TRIEN-KHAI.md` mục vận hành.
- Mật khẩu sinh ngẫu nhiên hiện trên stdout của phiên SSH; người vận hành tự bảo quản.

### Module ho-so-google — Hồ sơ Google (đăng nhập tự động)

**Mô tả.** Thủ tục đăng nhập Google trong hồ sơ trình duyệt bền: MỘT hồ sơ = MỘT tài khoản
Google đã đăng nhập sống. Đăng nhập Google một lần ở đây; các module provider tái dùng hồ sơ
này bằng «Đăng nhập bằng Google» (`tai_dung_ho_so`) mà không nhập lại mật khẩu/2FA. Gặp
CAPTCHA/2FA không có mã/xác minh thiết bị → dừng, trạng thái «cần người» + noVNC; KHÔNG tự
giải thử thách, KHÔNG che dấu tự động (`navigator.webdriver` giữ nguyên). Mã nguồn:
`modules/ho-so-google/`. Hạng: `A` (mã của dự án). Tiền tố model: không có (module tiện ích,
không trò chuyện).

**Cần gì.**
- Một module có khả năng `trinh_duyet` đang chạy (hiện tại: `vnc-xa`) trỏ tới dịch vụ trình
  duyệt `dich-vu/trinh-duyet` đã bật các đường điều khiển.
- Tài khoản Google thật để đăng nhập (email + mật khẩu + mã 2FA tuỳ chọn, dạng `BiMatTam`,
  xoá ngay sau khi dùng; không vào log/phản hồi/nhật ký).
- Mạng ra tới `accounts.google.com`, `myaccount.google.com` (qua trình duyệt của dịch vụ).
- RAM/đĩa: chưa đo (trình duyệt chạy ở dịch vụ riêng).

**Cách cài.**

1. Xem thông báo: `curl -s -H "Authorization: Bearer $K" $W/api/modules/thong-bao` — có `"id": "ho-so-google"`.
2. Tải về: `curl -s -X POST -H "Authorization: Bearer $K" $W/api/nguon-git/cai/ho-so-google`
3. Không có trường cấu hình bắt buộc (không cần `POST /api/modules/ho-so-google/cai`).

**Cấu hình.** Không có trường cấu hình.

**Ví dụ dùng.**

```bash
# Tạo hồ sơ + tự đăng nhập (chạy nền, lần lượt, dừng được)
curl -s -X POST -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
  -d '{"email": "ban@gmail.com", "mat_khau": "<mat-khau>"}' \
  $W/api/danh-tinh
# Xem bản ghi danh tính
curl -s -H "Authorization: Bearer $K" $W/api/danh-tinh/dt-0123456789abcdef
# Gửi mã 2FA cho tài khoản đang chờ (đường tài khoản đã lưu)
curl -s -X POST -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
  -d '{"ma": "123456"}' $W/api/tai-khoan/da-luu/tk-0123456789ab/ma-2fa
# Provider tái dùng hồ sơ (đăng nhập bằng Google trong hồ sơ đó)
curl -s -X POST -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
  -d '{"module_id": "chatgpt-web", "ho_so": "ab0123456789abcdef"}' \
  $W/api/tai-khoan/tai-dung
```

**API hồ sơ Google (đều cần khoá quản trị).**
- `GET /api/danh-tinh` — liệt kê hồ sơ (trạng thái đăng nhập, hồ sơ trình duyệt, module đã gắn).
- `POST /api/danh-tinh` — tạo hồ sơ + tự đăng nhập nền (`email` bắt buộc, `mat_khau`/`ma_2fa`/`nhan`
  tuỳ chọn); không mật khẩu → chỉ kiểm «đi tắt», chưa đăng nhập thì «cần người».
- `GET /api/danh-tinh/{id}` — bản ghi danh tính của hồ sơ.
- `DELETE /api/danh-tinh/{id}` — xoá hồ sơ (đóng workspace trình duyệt, xoá danh tính; kèm cảnh
  báo: mọi tài khoản provider dùng chung hồ sơ coi như đã đăng xuất).
- (NV219 đã gỡ khỏi phần AI: `POST /api/danh-tinh/dang-nhap`, `GET /api/danh-tinh/{id}/trang-thai`,
  `POST /api/danh-tinh/{id}/kiem-lai`, `POST /api/danh-tinh/{id}/ma-2fa` — gửi mã 2FA cho tài khoản
  đã lưu dùng `POST /api/tai-khoan/da-luu/{id}/ma-2fa`.)
- `POST /api/tai-khoan/tai-dung` — một provider tái dùng hồ sơ (`{"module_id", "ho_so"}`) → tài
  khoản mới (khoá dạng che `…abcd`) hoặc `can_nguoi`; hai provider cùng một hồ sơ → tài khoản
  độc lập (lưu riêng từng module).

**Dịch vụ trình duyệt — các đường điều khiển mới (NV92, đều cần `Authorization: Bearer <khoa_dich_vu>`).**
Dịch vụ (`dich-vu/trinh-duyet/server.py`) giữ nguyên `/suc-khoe`, `/ho-so`, `/ho-so/mo`,
`/ho-so/{id}/cookie`, `/ho-so/{id}/dong`; thêm (máy khách Marionette trong `marionette.py`,
thư viện chuẩn, cổng Marionette chỉ loopback trong container dịch vụ):
- `POST /ho-so/{id}/dieu-khien/gianh` — giành quyền điều khiển (đang bận/người dùng noVNC → `409`).
- `POST /ho-so/{id}/dieu-khien/nha` — nhả quyền (luỹ đẳng).
- `POST /ho-so/{id}/dieu-huong` `{"url"}` — điều hướng (URL qua kiểm SSRF của `app/tu_xa.py`).
- `POST /ho-so/{id}/dien` `{"bo_chon", "van_ban"}` — điền (giá trị không vào log).
- `POST /ho-so/{id}/bam` `{"bo_chon"}` — bấm.
- `POST /ho-so/{id}/cho` `{"bo_chon", "giay"}` — chờ phần tử → `{"thay": bool}`.
- `POST /ho-so/{id}/tin-hieu` `{"quy_tac": [...]}` — đọc tín hiệu CAPTCHA/2FA/xác minh/đã đăng
  nhập bằng cấu trúc DOM/HTTP (mã mở, không dò chuỗi bí mật).
- `POST /ho-so/{id}/cookie-truc-tiep` `{"mien"}` — đọc cookie theo miền (máy gọi, không qua lõi).
- `POST /ho-so/{id}/chup-trang-thai` — chụp trạng thái chẩn đoán (không lưu ảnh chứa bí mật).
Lỗi Marionette → `502` chỉ mang mã; lỗi lạ ở chỗ quyết định → đóng cửa (nhả quyền).

---

### Module zalo-bot — Zalo Bot (kênh hai chiều)

**Mô tả.** Kênh Zalo Bot hai chiều: GỬI RA văn bản thuần (chuẩn `kenh_ra`) qua
`POST /bot<TOKEN>/sendMessage` tới `https://bot-api.zaloplatforms.com`; dùng cho
sổ thiết bị (báo máy lạ) và mọi chỗ gửi thông báo của lõi — và NHẬN TIN VÀO qua
webhook của lõi (chuẩn `tin_vao`, CHUAN-MODULE mục 12.3b; Zalo Bot không có
getUpdates dùng được khi webhook đang bật): module chỉ phiên dịch payload Zalo
(thân bọc trong khoá `result`) → tin chuẩn; nhiều bot CHUNG một URL webhook nên
bắt buộc ánh xạ `chat.id` → đích đã khai, chat lạ bị bỏ (đếm `bo_qua_chat_la`).
Bài học đo thật (chiều gửi): nhà chạy bốn bot Zalo; không nêu bot thì tin đi ra
bot đầu danh sách mà API vẫn báo `ok: true`, cùng `chat_id` gọi bằng token bot
khác trả `410` — nên mỗi đích BẮT BUỘC khai rõ `id → bot → chat_id`, không có
«bot mặc định», token chọn THEO ĐÍCH ở đúng lời gọi mạng. Mã nguồn:
`modules/zalo-bot/`. Hạng: `A` (mã của dự án). Tiền tố model: không có (module
tiện ích, không trò chuyện).

**Cần gì.**
- Token của (các) bot Zalo (dạng `danh_sach_bi_mat`; mỗi dòng một token), lấy từ
  BotFather của Zalo; bot phải đã có người nhận (chưa ai nhắn cho bot → Zalo trả
  lỗi → thất bại, kèm mã ngắn).
- Mạng ra tới `bot-api.zaloplatforms.com` (khớp `tai_nguyen.mang_ra` trong manifest).
- Chiều NHẬN (webhook, NV117): bí mật webhook (`bi_mat_webhook`, `kieu bi_mat`,
  phần `<ma>` của `POST /api/webhook/zalo-bot/<ma>` — tự đặt chuỗi dài ngẫu
  nhiên); đặt webhook của từng bot trên bot.zapps.me trỏ tới URL lõi hiển thị ở
  trang Module; «Danh sách đích» đồng thời là danh sách chat được phép gửi tin
  vào (tin từ `chat_id` không khớp đích nào bị bỏ); cấp vai cho từng `from.id` ở
  `/api/kenh-vao/nguoi` (người chưa cấp quyền là người lạ: không lệnh, không trả
  lời). Xem từng bước ở `modules/zalo-bot/README.md`.

### Module zalo-ca-nhan — Zalo cá nhân (kênh hai chiều qua dịch vụ phụ Node)

**Mô tả.** Kênh hai chiều bằng tài khoản Zalo CÁ NHÂN: GỬI RA (chuẩn `kenh_ra`:
văn bản + tệp, qua dịch vụ `POST /gui-tin`) và NHẬN TIN VÀO qua `hoi_vong`
(chu kỳ 5 s, module đầu tiên dùng cơ chế hỏi vòng của lõi): module hỏi dịch vụ
`/tin-moi?tu=<seq>`, chỉ nhận người trong `danh_sach_cho_phep` (**mặc định rỗng
= không nhận ai**; người lạ bị bỏ lặng lẽ, đếm `bo_qua_nguoi_la`). Dịch vụ
`dich-vu/zalo-ca-nhan` (Node + zca-js 2.1.2, API **không chính thức** của Zalo —
**tài khoản có thể bị khoá bất cứ lúc nào**): trong container nghe 0.0.0.0
nhưng cổng chỉ publish về 127.0.0.1 của máy chủ, Bearer ≥24 ký tự
fail-fast, đăng nhập bằng trang QR một lần (CSP, token xem 1 lần), chứng chỉ
Zalo lưu 0600, hạn tốc độ gửi (≥2 s/lần, ≤20/phút), đệm vòng 200 tin. Module
mặc định TẮT, khoá không vào log, tin nhận là dữ liệu không tin (kiểm khuôn,
cắt 4000, bỏ ký tự điều khiển). Mã nguồn: `modules/zalo-ca-nhan/`,
`dich-vu/zalo-ca-nhan/`.

### Module telegram-bot — Telegram (kênh gửi ra)

**Mô tả.** Kênh gửi ra văn bản qua Bot API công khai của Telegram (`POST
https://api.telegram.org/bot<TOKEN>/sendMessage`), theo chuẩn `kenh_ra`
(docs/CHUAN-MODULE.md mục 8): sổ thiết bị (NV107) và mọi chỗ khác gửi qua
`POST /api/gui/telegram-bot`. Bản Python chỉ gửi ra; bản Rust nhận tin nếu quản trị
bật `nhan_tin` (mặc định tắt). Mã nguồn: `modules/telegram-bot/`. Tiền tố model: `telegram`
(module tiện ích, không trò chuyện). Hạng: `A` (mã của dự án).

**Cần gì.**
- Token bot lấy từ @BotFather (trường `bot_token`, lưu riêng dạng bí mật).
- Mạng ra tới `api.telegram.org` (địa chỉ gọi cố định trong mã — không cho cấu hình
  URL tuỳ ý, chống SSRF).

### Module facebook — Facebook (đăng bài Trang)

**Mô tả.** Đăng bài lên Trang (Page) Facebook qua Graph API chính thức của Meta
(`https://graph.facebook.com/v23.0`), theo chuẩn thiết bị C1 của lõi: mỗi Trang
đã kết nối là một thực thể `facebook.trang_<page_id>` với hành động
`dang_bai` / `dang_anh` / `dang_video` và `rui_ro_mac_dinh: "nguy_hiem"` — lõi
bắt quản trị xác nhận (SEC-004f) trước khi bất cứ bài nào ra công chúng (lý do
chọn C1 thay vì `kenh_ra`: kênh gửi ra không có cổng xác nhận cho hành động ghi
công khai). Ảnh: module tải an toàn qua `app.tai_url_khong_tin` + kiểm bằng
`app.tep_an_toan.kiem_anh` rồi upload bytes lên `/{page}/photos`; video:
Graph nhận `file_url` (Facebook tự kéo, URL phải là host công khai). Đăng vào
**nhóm không hỗ trợ**: Meta đã gỡ Groups API từ 04/2024. Mã nguồn:
`modules/facebook/`. Hạng: `A` (mã của dự án). Tiền tố thực thể: `facebook`.

**Cần gì.**
- App Meta tự tạo (developers.facebook.com, loại Business): `app_id` +
  `app_secret`.
- User token ngắn hạn từ Graph API Explorer (quyền `pages_manage_posts` +
  `pages_show_list`); module đổi lấy token dài hạn ~60 ngày, nạp danh sách
  Trang qua `me/accounts` (phân trang), rồi tự xoá token ngắn hạn khỏi cấu
  hình đã lưu. Page access token lưu dạng bí mật (`bi_mat`), không API nào
  trả lại.
- Mạng ra tới `graph.facebook.com` (địa chỉ gọi cố định trong mã — không cho
  cấu hình URL tuỳ ý, chống SSRF).

**Cách cài.**

1. Xem thông báo: `curl -s -H "Authorization: Bearer $K" $W/api/modules/thong-bao` — có `"id": "facebook"`.
2. Tải về: `curl -s -X POST -H "Authorization: Bearer $K" $W/api/nguon-git/cai/facebook`
3. Cài cấu hình: `POST /api/modules/facebook/cai` với thân
   `{"cau_hinh": {"app_id": "<APP_ID>", "app_secret": "<APP_SECRET>", "user_token": "<USER_TOKEN>"}}`
   — module kiểm bằng đổi token + nạp Trang THẬT (máy chủ Graph giả khi test).

**Cấu hình.**

| Trường | Bắt buộc | Ý nghĩa |
|---|---|---|
| `app_id` | Có | Mã ứng dụng Meta. |
| `app_secret` | Có | App Secret (kèm appsecret_proof vào mọi lời gọi). Lưu bí mật. |
| `user_token` | Không | Token người dùng ngắn hạn từ Graph API Explorer; chỉ dùng một lần khi Cài, đổi xong bị xoá. |
| `user_token_long` | Không | Token dài hạn ~60 ngày — module TỰ LƯU. |
| `pages` | Không | Danh sách Trang kèm Page access token — module TỰ LƯU dạng bí mật. |

**Ví dụ dùng.**

```bash
# Đăng bài chữ lên Trang (thực thể nguy_hiem → quản trị phải xác nhận trước;
# chưa xác nhận thì lõi trả 409 theo cổng SEC-004f)
curl -s -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
  -d '{"hanh_dong": "dang_bai", "tham_so": {"noi_dung": "Chào cả nhà!"}, "xac_nhan": true}' \
  $W/api/thiet-bi/facebook.trang_111/hanh-dong
```

**Sự cố thường gặp.**
- `Token Facebook hết hạn hoặc bị thu hồi — vào Cài đặt ▸ Facebook nối lại` —
  token dài hạn ~60 ngày hết hạn: dán lại user token mới ở trường `user_token`
  rồi bấm Cài (mục «làm tươi»).
- `Đăng quá nhanh — chờ một lát rồi thử lại` — khoảng cách tối thiểu 30 giây
  giữa hai bài trên cùng một Trang (trần tự chọn).

**Giới hạn.**
- Chưa kiểm với Facebook thật (test bằng máy chủ Graph giả cục bộ).
- Không đăng nhóm, không lên lịch đăng, không sửa/xoá bài, không đọc bình luận.

### Module home-assistant — Home Assistant (thiết bị nhà)

**Mô tả.** Đọc trạng thái và điều khiển có kiểm soát các thực thể Home Assistant (HA)
trong mạng nhà qua REST API của HA (`/api/states`, `/api/services`, `/api/template`).
Module đầu tiên cắm vào chuẩn thiết bị C1: mỗi `entity_id` của HA (vd `light.den_tran`)
thành thực thể `home_assistant.light.den_tran` (giữ nguyên dấu chấm HA → đảo ngược
được: bỏ tiền tố `home_assistant.` là ra `entity_id` gốc). Mã nguồn:
`modules/home-assistant/`. Hạng: `A` (mã của dự án). Tiền tố model: không có (module
thiết bị, không trò chuyện).

**Cần gì.**
- Máy chủ Home Assistant trong mạng nhà (vd `http://192.0.2.10:8123`) + Long-Lived
  Access Token (Hồ sơ → Bảo mật → Token truy cập dài hạn).
- Mạng ra tới địa chỉ HA đó (khớp `tai_nguyen.mang_ra` trong manifest).
- Trên máy chủ bản Rust, token nên là của tài khoản quản trị Home Assistant: `/api/template` chỉ trả lời quản trị, thiếu nó thì không
  có tên khu vực và mọi công tắc (`switch`) đều phải duyệt.

**Lộ diện (bản Rust).** Trợ lý chỉ đếm, liệt kê và làm nhanh các mục lộ diện; mọi loại đều theo luật này. Mục lộ diện khi: quản trị đặt
trong w2a (`PUT /api/thiet-bi/{id}/lo-dien`), không đặt thì theo danh sách «Expose» của Home Assistant (đọc qua `/api/websocket`, 10 phút
một lần, token phải của tài khoản quản trị), không đọc được hoặc nguồn khác không khai thì theo loại, giống mặc định của Home Assistant.
Mục không lộ diện vẫn dùng được khi gọi đủ tên, khi hỏi riêng một khu chỉ có nó, hoặc khi loại đó chưa lộ mục nào (pin, điện năng). Đây
là chuyện gọn hay rối, không phải phân quyền. Trang thiết bị và bước xác nhận vẫn thấy đủ mọi mục.

**Mức rủi ro (bản Rust).** Khoá, báo động, van, bình nóng lạnh, cửa cuốn, cổng: nguy hiểm. Công tắc, đèn, loa nằm **chung một máy** với
camera, báo động, khoá, bình nóng lạnh hay van trong Home Assistant (tắt ghi hình, tắt phát hiện chuyển động…): cũng nguy hiểm. Nút, ô
số, ô chọn, ô chữ (`button`, `number`, `select`, `text`) chỉ đọc cho tới khi quản trị ghi miền đó vào `nhom_duoc_dieu_khien`, và khi đó
mặc định là nguy hiểm vì Home Assistant không cho biết chúng điều khiển thứ gì; hạ mức từng cái được. Còn lại là việc thường. Ổ
cắm cấp điện cho camera là một máy riêng nên không nhận ra được; hãy tự đặt mức «nguy hiểm» cho nó (`PUT /api/thiet-bi/{id}/rui-ro`).

**Việc và giá trị (bản Rust).** Việc và giới hạn lấy từ thuộc tính thật của từng thiết bị: màu và nhiệt độ màu của đèn, tốc độ và quay của
quạt, chế độ và mức quạt của máy lạnh, vị trí rèm, danh sách chọn, khoảng của ô số. Ô chữ kiểu mật khẩu không đặt được và giá trị bị ẩn.
Mỗi việc khai `sau_khi_lam` (trạng thái phải thế nào sau khi làm, độ lệch vẫn coi là đúng) và `trang_thai` có thêm `nhiet_do_dat`,
`do_sang`, `nhiet_do_mau`, `toc_do`, `am_luong`, `vi_tri`, `muc_quat` khi thiết bị có, để so với điều vừa yêu cầu. Không khai với màu đèn,
tốc độ quạt, nhấn nút, kích hoạt cảnh: thiết bị tự làm tròn hoặc không báo lại. Lời khai đổi nên nâng cấp lên bản này thì thiết bị Home
Assistant đã xác nhận sẽ chờ quản trị xác nhận lại một lần, trừ đèn, quạt, loa, tivi và điều hoà (dùng ngay).

### Module zte-e2633 — ZTE E2633 (máy mạng WiFi, chỉ đọc)

**VAI TRÒ DỰ PHÒNG.** Theo quyết định đã chốt của chủ máy: chỉ MỘT bên được đăng
nhập bộ phát (tích hợp Home Assistant `mikrotik_snmp` đang giữ đăng nhập liên
tục); web2api đọc danh sách máy qua module `home-assistant`. Chỉ bật module này
khi KHÔNG có Home Assistant đọc ZTE — bộ phát có thể chỉ cho một phiên quản
trị, đừng chạy đồng thời với tích hợp khác đang đọc ZTE.

**Mô tả.** Nguồn máy mạng cho sổ thiết bị của lõi (`app/so_thiet_bi.py`): đăng nhập
trang quản trị của bộ phát WiFi ZTE E2633, đọc danh sách máy WiFi đang nối, trả
thành thực thể chuẩn C1 (`loai: may_mang`, `thuoc_tinh.mac` để lõi nhận diện,
`rui_ro_mac_dinh: doc`, `tinh_nang: []`). Không đổi bất kỳ cấu hình nào của bộ phát;
`thuc_hien` luôn từ chối. Mã nguồn: `modules/zte-e2633/`. Hạng: `A` (mã của dự án).
Tiền tố thực thể: `zte-e2633`. Phiên bản 0.2.0: `cai()` kiểm biên rồi lưu cấu hình
ngay (đăng nhập thử chỉ sinh cảnh báo `ma_loi`/`canh_bao` tiếng Việt); giữ MỘT phiên
giữa các lần đọc, hết phiên đăng nhập lại đúng một lần; `suc_khoe()` không đăng nhập
lại mỗi lần gọi (tối đa 1 lần mỗi `khoang_cach_dang_nhap_phut`, mặc định 10); bị từ
chối → tạm ngừng 30 phút rồi tự hồi phục; đọc hỏng là lỗi và giữ dữ liệu cũ.

**Cần gì.**
- Bộ phát WiFi ZTE E2633 trong mạng nhà, biết tài khoản/mật khẩu trang quản trị.
- Mạng ra tới địa chỉ bộ phát (khớp `tai_nguyen.mang_ra` trong manifest: địa chỉ do
  quản trị cấu hình ở trường `dia_chi`).
- RAM/đĩa: chưa đo.

**Cách cài.**

1. Xem thông báo: `curl -s -H "Authorization: Bearer $K" $W/api/modules/thong-bao` — có `"id": "zalo-bot"`.
2. Tải về: `curl -s -X POST -H "Authorization: Bearer $K" $W/api/nguon-git/cai/zalo-bot`
3. Cài cấu hình: `POST /api/modules/zalo-bot/cai` với thân
   `{"cau_hinh": {"bot_token": ["<TOKEN1>", "<TOKEN2>"], "ten_bot": "bot-nha, bot-cong-ty",
   "danh_sach_dich": "[{\"id\": \"nha\", \"ten\": \"Nhà\", \"chat_id\": \"...\", \"bot\": \"bot-nha\"}]"}}`.

**Bảng cấu hình** (`POST /api/modules/zte-e2633/cai` → `cau_hinh`):

| Trường | Bắt buộc | Mặc định | Ghi chú |
|---|---|---|---|
| `dia_chi` | có | — | `https://<ip-bo-phat>`; qua kiểm SSRF của `app/tu_xa.py` |
| `tai_khoan` | có | — | tài khoản trang quản trị bộ phát |
| `mat_khau` | có | — | lưu riêng ở `bi_mat/` (0600), không vào log/phản hồi |
| `kiem_chung_chi_tls` | không | `"true"` | `"false"` nếu bộ phát dùng chứng chỉ tự ký |
| `van_tay_tls` | không | — | 64 ký tự hex (SHA-256 của chứng chỉ bộ phát) để ghim |
| `khoang_cach_dang_nhap_phut` | không | `"10"` | số phút 1–1440: giãn cách tối thiểu giữa các lần đăng nhập lại |

### Module mikrotik-routeros — Nguồn máy mạng từ router MikroTik

**Mô tả.** Nguồn kiểm soát mạng LAN cho sổ thiết bị (phiên bản 0.4.0): đọc bảng DHCP lease
(`/ip/dhcp-server/lease/print`) và bảng host (`/interface/bridge/host/print`) của
router MikroTik qua RouterOS API (giao thức câu-từ nhị phân, TLS cổng `8729` mặc
định), gộp theo địa chỉ MAC thành thực thể chuẩn thiết bị C1 (`loai="may_mang"`,
`thuoc_tinh.mac` — lõi dùng để nhận diện máy mạng). Tự động dọn máy vắng mặt quá N ngày
(cấu hình `ngay_giu_may_vang`, mặc định 14). Đọc cổng mạng (`/interface/print`: trạng
thái lên/xuống/tắt, tốc độ nhận/gửi Mbit/s có xử lý tràn bộ đếm và router khởi động lại),
tài nguyên router (`/system/resource/print`: CPU %, RAM %, thời gian chạy, nhiệt độ nếu có),
WireGuard peers (`/interface/wireguard/peers/print`: kết nối, bắt tay gần nhất), và
Kid Control (`/ip/kid-control/device/print`: tốc độ từng máy nếu bật). Danh sách lệnh đọc
CỐ ĐỊNH 7 đường ở client. Nhịp nhanh (15s) / chậm (120s), cô lập lỗi từng nguồn,
`suc_khoe().nguon`. Mã nguồn: `modules/mikrotik-routeros/` (chỉ thư viện chuẩn: `socket` + `ssl`,
giao thức tự viết, không thêm gói). Hạng: `A` (mã của dự án). Tiền tố thực thể: `mikrotikrouteros`.

**Cần gì.**
- Router MikroTik trong LAN bật dịch vụ `api-ssl` (cổng `8729` mặc định), hoặc
  `api` (cổng `8728`) nếu bật cờ `cho_phep_khong_ma_hoa` (không khuyến nghị).
- Tài khoản RouterOS — khuyến nghị tạo tài khoản chỉ có quyền đọc (nhóm có `read` và `api`)
  trong `/user`, vì phần đọc chỉ gọi các lệnh `.../print`.
- Muốn điều khiển (chỉ máy chủ Rust): một tài khoản THỨ HAI, nhóm có `read,write,api`.
- Mạng ra tới địa chỉ RouterOS API của router (khớp `tai_nguyen.mang_ra`).
- RAM/đĩa: chưa đo (chỉ socket ngắn hạn mỗi lần đọc).

**Cách cài.**

1. Xem thông báo: `curl -s -H "Authorization: Bearer $K" $W/api/modules/thong-bao` — có `"id": "mikrotik-routeros"`.
2. Tải về: `curl -s -X POST -H "Authorization: Bearer $K" $W/api/nguon-git/cai/mikrotik-routeros`
3. Cài cấu hình: `POST /api/modules/mikrotik-routeros/cai` với thân
   `{"cau_hinh": {"dia_chi": "192.168.88.1", "tai_khoan": "doc", "mat_khau": "<mat-khau>",
   "van_tay_tls": "<sha256-hex>"}}` — lõi kiểm nối + đăng nhập thật trước khi lưu.

1. Xem thông báo: `curl -s -H "Authorization: Bearer $K" $W/api/modules/thong-bao` — có `"id": "telegram-bot"`.
2. Tải về: `curl -s -X POST -H "Authorization: Bearer $K" $W/api/nguon-git/cai/telegram-bot`
3. Cài + kiểm token: `POST /api/modules/telegram-bot/cai` với thân
   `{"cau_hinh": {"bot_token": "<token>", "dich": "[{\"id\": \"nha\", \"ten\": \"Nhà\", \"chat_id\": 123456789}]"}}`
   (module kiểm token bằng `GET /getMe` và thẩm định cấu trúc danh sách đích).

1. Xem thông báo: `curl -s -H "Authorization: Bearer $K" $W/api/modules/thong-bao` — có `"id": "home-assistant"`.
2. Tải về: `curl -s -X POST -H "Authorization: Bearer $K" $W/api/nguon-git/cai/home-assistant`
3. Cấu hình: `POST /api/modules/home-assistant/cai` với thân
   `{"cau_hinh": {"dia_chi": "http://192.0.2.10:8123", "token": "<token-dai-han>"}}`
   — `dia_chi` được kiểm bằng ĐÚNG `app/tu_xa.py` (cho LAN riêng tư; chặn loopback,
   link-local/metadata đám mây, không định tuyến; ghim IP chống DNS rebinding);
   `cai` gọi thử `GET /api/` để kiểm token (sai → 401 rõ, token không lộ trong lỗi/log).

1. Xem thông báo: `curl -s -H "Authorization: Bearer $K" $W/api/modules/thong-bao` — có `"id": "zte-e2633"`.
2. Tải về: `curl -s -X POST -H "Authorization: Bearer $K" $W/api/nguon-git/cai/zte-e2633`
3. Cấu hình: `POST /api/modules/zte-e2633/cai` với thân `{"cau_hinh": {"dia_chi": "https://192.168.1.1", "tai_khoan": "admin", "mat_khau": "<mat-khau>"}}` (lúc cài module kiểm biên rồi lưu cấu hình ngay; đăng nhập thử chỉ sinh cảnh báo `ma_loi`/`canh_bao`, không bỏ lưu).

**Cấu hình.**

| Trường | Bắt buộc | Ý nghĩa |
|---|---|---|
| `bot_token` | Có | Token từng bot Zalo (mỗi dòng một token). Thứ tự trong danh sách xác định bot; đặt tên ở «Tên bot». Lưu riêng, không API nào trả lại. |
| `ten_bot` | Không | Tên các bot, cùng thứ tự với «Token các bot Zalo», ngăn cách bằng dấu phẩy hoặc xuống dòng. Thiếu tên thì tự đặt `bot-1`, `bot-2`… |
| `danh_sach_dich` | Không | Chuỗi JSON `[{"id", "ten", "chat_id", "bot"}]`; mỗi đích BẮT BUỘC nêu bot (tên hoặc số thứ tự 0-based). |
| `dia_chi` | Có | Địa chỉ LAN của router, dạng `host[:cổng]` (mặc định `8729`). Kiểm đúng luật `app/tu_xa.py`: chặn loopback, link-local, địa chỉ không định tuyến; tên miền được ghim IP đã kiểm. |
| `tai_khoan` | Có | Tài khoản RouterOS (nên chỉ quyền `read`). |
| `mat_khau` | Có | Mật khẩu; lưu riêng trong kho bí mật, không trả lại qua API. |
| `kiem_chung_chi_tls` | Không | Mặc định `true`. Router dùng chứng chỉ tự ký thì ghim vân tay ở `van_tay_tls` thay vì tắt. |
| `van_tay_tls` | Không | Vân tay SHA-256 của chứng chỉ api-ssl — kiểm trước khi gửi mật khẩu. |
| `cho_phep_khong_ma_hoa` | Không | Mặc định `false`. `true` cho phép nối trần (cổng `8728`) — mật khẩu đi dạng thô, chỉ dùng trong LAN tin cậy. |
| `chu_ky_nhanh_giay` | Không | Mặc định `15`. Chu kỳ đọc nhanh cho cổng và Kid Control (giây, kẹp 10–3600). |
| `chu_ky_cham_giay` | Không | Mặc định `120`. Chu kỳ đọc chậm cho tài nguyên, WireGuard và bảng máy (giây, kẹp 30–3600). |
| `ngay_giu_may_vang` | Không | Mặc định `14`. Số ngày giữ máy vắng mặt khỏi mạng (kẹp 1–365) trước khi ngừng báo trong sổ thiết bị. |
| `tai_khoan_dieu_khien` | Không | Chỉ máy chủ Rust. Để trống thì module chỉ xem. |
| `mat_khau_dieu_khien` | Không | Mật khẩu của tài khoản điều khiển; lưu riêng trong kho bí mật. |
| `dia_chi_web2api` | Không | `IP:cổng` của web2api nhìn từ router. Router gọi thử mỗi 30 giây; hỏng quá 90 giây thì tự tắt luật chờ duyệt. |
| `bat_kid_control` | Không | Mặc định `true`. «true» đọc tốc độ từng máy qua /ip/kid-control/device/print nếu router hỗ trợ. |
| `bot_token` | Có | Token bot từ @BotFather. Lưu riêng dạng bí mật, không trả lại; trong lúc gọi, logger `httpx`/`httpcore` bị nâng lên WARNING vì token nằm trong URL. |
| `dich` | Không | Danh sách đích dạng JSON: `[{"id", "ten", "chat_id", "chu_de"?}]`. `id` do chủ máy đặt, duy nhất; `chat_id` là id chat Telegram; `chu_de` là id chủ đề (topic) trong nhóm, tuỳ chọn. Đích nào gửi tới chat nào do đích đã khai quyết định — không có «bot mặc định». |
| `nhan_tin` | Không | Cách nhận tin (bản Rust): trống hoặc `tat` là không nhận; `hoi_vong` là máy tự hỏi Telegram; `webhook` là Telegram gọi vào `/api/webhook/telegram-bot/<bi_mat_webhook>`. Một token chỉ một nơi nhận được: đang có webhook hoặc máy khác đang hỏi thì báo lỗi, không tự gỡ của nơi kia |
| `bi_mat_webhook` | Khi `webhook` | Chuỗi khó đoán từ 16 ký tự `[A-Za-z0-9_-]` nằm trong đường webhook; sai là `404` |
| `dia_chi` | Có | URL gốc HA, http/https |
| `token` | Có | Long-Lived Access Token — lưu riêng kho bí mật, không trả lại |
| `kiem_chung_chi_tls` | Không | `true` (mặc định) kiểm chứng chỉ khi dùng https |
| `nhom_duoc_dieu_khien` | Không | Các miền được ĐIỀU KHIỂN (mặc định `light,switch,fan,scene,media_player,input_boolean,climate`); miền ngoài danh sách chỉ đọc; miền chạy mã tuỳ ý (`script`, `automation`, `shell_command`, `rest_command`, `python_script`, `hassio`) không bao giờ điều khiển được |
| `tu_khoa_goi` | Không | Từ khoá gọi (hot words) ở đầu câu chuyển sang LLM, phân cách bằng dấu phẩy |
| `dia_chi` | Có | `https://host[:port]` của trang quản trị bộ phát. Qua đúng bộ kiểm SSRF của lõi (`app/tu_xa.py`): chặn loopback, link-local/metadata đám mây, địa chỉ không định tuyến; cho phép LAN riêng tư. |
| `tai_khoan` | Có | Tên đăng nhập trang quản trị. |
| `mat_khau` | Có | Mật khẩu đăng nhập (kiểu `bi_mat`: lưu riêng quyền 0600, không vào log/URL/phản hồi). |
| `kiem_chung_chi_tls` | Không | `"true"` (mặc định, an toàn) hoặc `"false"`. Bộ phát dùng chứng chỉ tự ký nên muốn nối được phải đặt `"false"` hoặc ghim `van_tay_tls`. |
| `van_tay_tls` | Không | 64 ký tự hex: vân tay SHA-256 của chứng chỉ bộ phát; ghim thì bỏ kiểm chuỗi chứng chỉ nhưng vẫn đối chiếu vân tay trước mỗi lần đăng nhập. |

**Ví dụ dùng.**

```bash
curl -s -X POST -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
  -d '{"kenh_id": "nha", "noi_dung": {"van_ban": "Có máy lạ trong mạng nhà"}}' \
  $W/api/gui/zalo-bot
```

**Bảo mật.** Token nằm trong URL → module chặn log URL (đặt logger `httpx`/`httpcore`
về WARNING trong lúc gọi); không log URL/token/chat_id; `kenh_ra()` chỉ trả
`[{id, ten}]`. Lỗi trả mã ngắn (`chat_sai`, `yeu_cau_sai`, `het_han_muc`…), không
lộ `description` thô của Zalo.

# Liệt kê thiết bị và cảm biến MikroTik (dữ liệu GIẢ: MAC aa:bb:cc:00:00:01, IP 192.0.2.x)
curl -s -H "Authorization: Bearer $K" $W/api/thiet-bi | \
  python3 -c "import json,sys; [print(e['id'], e['ten'], e['loai']) for e in json.load(sys.stdin) if e['id'].startswith('mikrotikrouteros.')]"
```

**Sự cố thường gặp.**
- `LoiChungChi` khi cài — chứng chỉ router khác vân tay đã ghim (router đổi chứng chỉ tự ký): lấy vân tay mới và cấu hình lại `van_tay_tls`.
- Địa chỉ bị chặn (`dia_chi trỏ vào … — bị chặn`) — router ở loopback/link-local hoặc tên miền phân giải ra địa chỉ bị chặn: dùng IP LAN thật.
- Hết giờ đọc — router không phản hồi api-ssl: kiểm dịch vụ đã bật và tường lửa.
- Nguồn lỗi: khi một nguồn (ví dụ resource hoặc wireguard) lỗi, module giữ dữ liệu cũ và đánh dấu `hop_le: false`, không kéo theo lỗi của các nguồn khác. Kiểm tra chi tiết qua `suc_khoe().nguon`.
- Dọn máy vắng mặt: mốc thời gian vắng mặt lưu tại `<WEB2API_DATA>/du_lieu/mikrotik-routeros/thay_lan_cuoi.json` quyền 0600.

**Giới hạn.**
- Bản Python CHỈ ĐỌC: `thuc_hien` luôn từ chối.
- Chưa kiểm với router MikroTik thật.
- Máy tự đặt địa chỉ tĩnh, không xin DHCP, thì không có trong bảng cấp địa chỉ nên không điều khiển được. Máy chờ duyệt vẫn ra được
  bằng IPv6 nếu router cấp IPv6.

**Cài đặt làm điện thoại rớt mạng (chỉ máy chủ Rust, chỉ đọc).** Thực thể `mikrotikrouteros.de_rot_mang` đếm số chỗ; hành động `xem`
trả từng chỗ kèm lệnh sửa. Các chỗ được soi, đều là thứ nằm lại trên router dù phần mềm đặt ra nó đã tắt:

| Mã | Chuyện gì xảy ra |
|---|---|
| `arp_reply_only` | Cổng LAN để ARP «reply-only»: điện thoại ngủ quá hạn thuê hoặc bị xoá khỏi bảng cấp địa chỉ thì có WiFi mà không có mạng |
| `chi_cap_may_da_khai` | DHCP «static-only»: iPhone, Android tự đổi MAC thì không được cấp địa chỉ |
| `tu_choi_dia_chi` | Lease `block-access=yes`: máy không được cấp địa chỉ nên tự ngắt WiFi |
| `chan_theo_ip` | Luật chặn theo danh sách IP mà địa chỉ đó nay thuộc máy khác |
| `bop_toc_do_theo_ip` | Hàng đợi tĩnh theo IP mà địa chỉ đó nay thuộc máy khác |
| `han_thue_ngan` | Hạn thuê dưới 10 phút |
| `mot_may_dns` | DHCP chỉ phát một máy DNS trong nhà: máy đó tắt thì điện thoại có WiFi mà báo không có Internet |

**Điều khiển (chỉ máy chủ Rust, chỉ quản trị).** Có khi đã nhập tài khoản điều khiển. Trên từng máy: `cho_phep`, `chan`
(`phut`; 0 là tới khi cho phép lại), `gioi_han_toc_do` (`tai_xuong`, `tai_len` Mbit/s; 0 là không giới hạn), `dat_ten`,
`xoa_khoi_router`. Trên `mikrotikrouteros.cho_duyet` («Máy lạ phải chờ duyệt»): `bat`, `tat`. Trên `de_rot_mang`: `sua_arp`.

**Nhóm máy (chỉ máy chủ Rust).** `cho_phep` nhận thêm `nhom` (không bắt buộc), `xep_nhom` đổi nhóm. Sáu nhóm: Chủ nhà, Người nhà,
Khách, IoT, Camera, Dùng nhờ. Tốc độ đặt theo nhóm (`mikrotikrouteros.nhom_<mã>`, hành động `dat_toc_do`), máy đã có nhóm thì không đặt
tốc độ riêng. Mặc định Khách ↓20 ↑5, IoT ↓2 ↑0,512, Dùng nhờ ↓5 ↑2 Mbit/s, ba nhóm còn lại không giới hạn. Máy dùng nhờ tự bị ngắt sau
24 giờ tính từ lúc cho phép (`nhom_nho`, `dat_gio`; 0 là không hết hạn): về hàng chờ duyệt, hoặc bị chặn nếu nhà không bật chờ duyệt.
Nhóm và giờ hết hạn ghi trong danh sách riêng của máy trên router (`w2a-n-<mã>`, `w2a-han-<phút Unix>`), không có bản sao ở web2api.

**Tự xoá (chỉ máy chủ Rust, mặc định tắt).** `don_may_vang` (`dat_ngay`, tối đa 300) xoá máy đã rời mạng quá số ngày đó, một mức chung
cho mọi nhóm; `don_may_cho` (`dat_gio`) xoá máy chờ duyệt đã rời mạng. Mỗi phút xoá tối đa 10 máy, chỉ khi vừa đọc được bảng máy; không
xoá máy đang nối, máy bị chặn, hay dòng không phải do web2api duyệt.

**VPN (chỉ máy chủ Rust).** Mỗi giao diện WireGuard có nơi để gọi tới là một `mikrotikrouteros.vpn_<tên>` với `bat`, `tat`; đường chỉ chờ máy
khác gọi vào thì không hiện. Bật thì router phải bắt tay được với máy chủ VPN trong 15 giây rồi mới đưa máy qua, không được thì trả lại
đường cũ. Bật đường này thì đường kia tự tắt, trừ khi bật `vpn_song_song`. Module không tạo VPN mới, chỉ bật tắt giao diện, luật đánh dấu
định tuyến (`mark-routing`) và NAT đã có sẵn trên router. VPN đang dẫn máy mà gửi đi không nhận về thì báo tin; bật `vpn_tu_ve` thì tự tắt nó để
cả nhà về đường mạng chính.

**Đưa DNS về máy của nhà (chỉ máy chủ Rust).** `mikrotikrouteros.ep_dns` hiện khi DHCP phát một máy DNS trong nhà khác router. Bật thì máy nào
tự đặt DNS riêng (cổng 53) cũng được đưa về máy đó; chỉ áp cho cổng LAN của mạng được phát máy DNS này. Router tự gọi thử mỗi 10 giây,
máy DNS không trả lời thì tự bỏ luật, sống lại thì tự bật lại, không cần web2api. DNS mã hoá (DoH, DoT) không đưa về được.

**Tự báo (chỉ máy chủ Rust).** Internet có lại sau khi mất (tin gửi lúc có lại, kèm số phút), VPN chết, router tạm mở cổng chờ duyệt. Mất
Internet được nhận ra khi router không còn đường ra mặc định nào đang dùng; nhà mạng hỏng ở xa mà đường ra vẫn «đang dùng» thì không
nhận ra được.

- Máy chờ duyệt hoặc bị chặn vẫn giữ địa chỉ và WiFi, chỉ không ra Internet; cho phép là có mạng ngay. Duyệt ở Nhà → Mạng → «Chờ duyệt».
- Máy lạ lọt được 0,1–0,2 giây ngay sau khi nhận địa chỉ, trước khi router xếp nó vào danh sách chờ (đo trên RouterOS 7.20.5).
- Bật chờ duyệt thì mọi máy đang có được duyệt sẵn trước, danh sách chờ đặt cho máy chủ DHCP là bước cuối cùng.
- Router tự tắt luật chờ duyệt khi không gọi được web2api (đo: 120 giây sau khi web2api chết); web2api chạy lại thì báo quản trị, không tự đóng cổng lại.
- Từ chối chặn hay xoá cổng ra mạng, máy chủ DNS của mạng DHCP và máy đang chạy web2api.
- Trên router chỉ thêm: danh sách `w2a-cho`, `w2a-quen`, `w2a-chan`, hai luật và một mục Netwatch có ghi chú bắt đầu bằng `w2a:`.
  `tat` gỡ luật chờ duyệt, Netwatch và danh sách chờ; địa chỉ đã giữ riêng cho từng máy thì để nguyên.

### Module adguard — AdGuard Home trong LAN (NV278)

**Mô tả.** Thống kê DNS chặn quảng cáo của cả nhà từ AdGuard Home (phiên bản
0.1.0): tổng truy vấn, số bị chặn, tỉ lệ chặn, thời gian xử lý trung bình
(giây), số bộ lọc đang bật, trạng thái bảo vệ, top miền bị chặn và top máy
khách (tên máy khách lấy từ `/control/clients` khi có, hỏng thì giữ IP) —
tất cả qua các thực thể chuẩn thiết bị (`adguard.tong_truy_van`,
`adguard.so_bi_chan`, `adguard.ti_le_chan`,
`adguard.thoi_gian_xu_ly_trung_binh`, `adguard.so_bo_loc_dang_bat` chỉ đọc,
và `adguard.bao_ve` dạng công tắc). Một hành động duy nhất `bao_ve`
(`bat` bắt buộc, `thoi_gian_giay` tuỳ chọn khi tắt: bỏ trống = thời gian tắt
mặc định đã cấu hình, mặc định 300 giây = 5 phút; `0` = vô thời hạn; trần
86400 giây). Vì `rui_ro_mac_dinh` của `adguard.bao_ve` là `nguy_hiem`,
hành động đi đúng cơ chế quyền/duyệt của lõi (khách thiếu quyền → 403, khách
gọi nguy hiểm → 202 hàng chờ, quản trị thiếu xác nhận → 409 `can_xac_nhan`,
nhật ký kiểm toán của lõi ghi ai làm, lúc nào). Cố tình KHÔNG dùng
`GET /control/querylog`: top list đã có dạng tổng hợp trong
`/control/stats`, nên module không trả nguyên nhật ký truy vấn; cũng không
sửa bộ lọc, không xoá nhật ký. Mã nguồn: `modules/adguard/` (chỉ thư viện
chuẩn: `urllib`, Basic auth, proxy tắt). Hạng: `A` (mã của dự án). Tiền tố
thực thể: `adguard`.

**Cần gì.**
- AdGuard Home trong LAN (cổng `3000` mặc định), tài khoản AdGuard Home.
- `dia_chi` chỉ chấp nhận IP riêng trong LAN (RFC1918/ULA); IP công cộng,
  loopback (trừ test), link-local/metadata đều bị từ chối; tên miền được
  phân giải và ghim IP đã kiểm (chống DNS rebinding, như mikrotik-routeros).
- Mật khẩu lưu trong kho bí mật của lõi, không vào log/phản hồi/ngoại lệ.

**Cách cài.**

1. Xem thông báo: `curl -s -H "Authorization: Bearer $K" $W/api/modules/thong-bao` — có `"id": "adguard"`.
2. Tải về: `curl -s -X POST -H "Authorization: Bearer $K" $W/api/nguon-git/cai/adguard`
3. Cài cấu hình: `POST /api/modules/adguard/cai` với thân
   `{"cau_hinh": {"dia_chi": "192.168.1.2:3000", "tai_khoan": "admin", "mat_khau": "<mat-khau>"}}`
   (lúc cài module nối + đăng nhập thật để kiểm; mật khẩu sai → lỗi rõ
   `sai_dang_nhap`, không lộ mật khẩu).

**Giới hạn.**
- Chưa kiểm với AdGuard Home thật (chỉ kiểm với máy chủ AdGuard giả dựng bằng
  thư viện chuẩn trong test, kể cả test leo thang quyền ở tầng lõi).
- Thống kê theo cửa sổ của máy chủ AdGuard; top list giới hạn theo
  `gioi_han_top` (mặc định 10, kẹp 1–50), chuỗi cắt 64 ký tự.

# Gửi tới đích "nha" (khoá cần phạm vi gui:telegram_bot)
curl -s -X POST -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
  -d '{"kenh_id": "nha", "noi_dung": {"van_ban": "Máy lạ vừa vào mạng nhà"}}' \
  $W/api/gui/telegram-bot
# → {"ok": true, "kenh": "nha"}
```

**Sự cố thường gặp.**
- `503 chua_co_kenh` — module chưa khai đích nào → bổ sung trường `dich`.
- `400 kenh_required` — module có nhiều đích mà không nêu `kenh_id` → nêu rõ đích.
- Gửi thất bại (`ma`: `telegram_loi`, `mang_loi`, `bi_gioi_han`…) — `description`
  thô của Telegram không bao giờ lộ ra kết quả/log/phản hồi; xem nhật ký kênh
  `gui_ra` (chỉ module, `kenh_id` băm, mã kết quả, độ dài).

**Giới hạn.**
- Tin dài quá 4096 ký tự tự tách ở ranh giới dòng (tối đa 5 tin, phần dư cắt kèm
  «…»); không gửi `parse_mode`. Bản Rust đổi `# tiêu đề`, `**đậm**`, `1.` thành chữ
  đậm bằng `entities`; Telegram từ chối thì gửi lại chữ thuần một lần.
- Nhận tin (bản Rust): chỉ chữ, chỉ chat riêng của người đã được cấp vai; tin nhóm, tin
  của bot, tin gửi thay mặt kênh và tin cũ hơn 10 phút bị bỏ (đếm ở trạng thái module).
- Lỗi mạng thử lại tối đa 1 lần; 429 (`retry_after`) báo thất bại, không ngủ dài.
- **Chưa kiểm với api.telegram.org thật** (kiểm với máy chủ Telegram giả cục bộ).

# Liệt kê thực thể
curl -s -H "Authorization: Bearer $K" $W/api/thiet-bi?module=home-assistant
# Bật đèn (ghi) — quản trị hoặc khoá khách phạm vi thiet_bi:ghi
curl -s -X POST -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
  -d '{"hanh_dong": "bat", "tham_so": {}}' \
  $W/api/thiet-bi/home_assistant.light.den_tran/hanh-dong
# Mở khoá (nguy_hiem) — quản trị cần xac_nhan: true; khoá khách → 202 vào hàng chờ phê duyệt
```

**Sự cố thường gặp.**
- `Địa chỉ không hợp lệ: ... loopback` — `dia_chi` trỏ vào chính máy (127.0.0.1/::1);
  chạy trong Docker thì 127.0.0.1 là container — dùng IP LAN của máy HA.
- `Token không đúng hoặc hết hạn` — tạo token mới trong HA (Hồ sơ → Bảo mật).
- Thực thể vắng sau khi thêm thiết bị ở HA — `thuc_the` liệt kê mới mỗi lần gọi,
  nhưng thực thể mới bị coi `nguy_hiem` tới khi quản trị xác nhận (SEC-004f).

**Giới hạn.**
- Chưa kiểm với Home Assistant thật (chỉ máy chủ giả); sự kiện thời gian thực chưa làm.

**Khớp thiết bị nhanh không cần LLM (`khop_thiet_bi`).**
- **Xếp hạng đa tín hiệu thuần Python:** Kết hợp LCS ký tự (có phạt chênh lệch độ dài), Jaccard 3-gram ký tự, BM25 tính trực tiếp trên tập thực thể ứng viên (từ hiếm nhận diện phòng/thiết bị riêng biệt có trọng số cao), và tương hợp hành động (`bat`, `tat`, `chuyen`, `mo`, `dong` — triệt tiêu điểm đối với hành động đối nghịch).
- **Chuẩn hoá:** NFKC → chữ thường → bỏ dấu tiếng Việt (kể cả `đ` → `d`) → bỏ dấu câu. Cho phép câu lệnh không dấu khớp chính xác thực thể có dấu.
- **Cổng căn từ an toàn:** Mỗi từ có nghĩa trong câu phải có từ tương ứng ở thực thể; chặn hoàn toàn việc nhận diện sai khi câu chứa từ vựng không liên quan.
- **Biên mơ hồ an toàn:** Khi hai ứng viên hàng đầu có điểm chênh lệch < 0.08, trả về `mo_ho: true` và không tự tiện chọn thay người dùng.
- **Gợi ý từ khoá (`tu_khoa_goi`):** Hỗ trợ cấu hình hot words để ưu tiên nhận diện câu nói tắt hoặc biệt danh thường dùng.
- **Kiểm tra khả thi trước điều khiển (`kiem_kha_thi`):** Kiểm tra trạng thái thực thể trước khi gửi lệnh; nếu ứng viên điểm cao nhất không khả thi (thiết bị offline/unavailable hoặc miền cấm như `script`), tự động bỏ qua và phục hồi sang ứng viên kế tiếp (tối đa 1 lần).
- **Chẩn đoán khớp (`giai_thich_khop`):** Bóc tách chi tiết điểm số từng thành phần (LCS, 3-gram, BM25, intent affinity, hot words) phục vụ kiểm tra và tinh chỉnh.

**Nối HA Assist vào web2api.**
- Home Assistant Assist có thể kết nối với web2api qua endpoint chuẩn OpenAI `http://<dia-chi-web2api>:8000/v1` (tích hợp OpenAI Conversation hoặc custom component như `hass_local_openai_llm` — *chú ý luôn kiểm tra LICENSE và mã nguồn trước khi dùng*).
- **Phân quyền tối thiểu:** Chỉ cấp khoá API khách mang phạm vi hẹp (`thiet_bi:doc`, `thiet_bi:ghi`) cho HA Assist, tuyệt đối không dùng khoá quản trị.
- **Khớp nhanh vs LLM:** Dùng khớp nhanh (`khop_thiet_bi`) cho các khẩu lệnh bật/tắt thiết bị tức thời (< 100ms, không tốn quota), chỉ chuyển sang LLM khi cần hội thoại phức tạp hoặc suy luận nhiều bước.
- **Nguyên tắc an toàn rủi ro cao:** Mọi thiết bị thuộc nhóm `nguy_hiem` (khoá cửa `lock`, bình nóng lạnh `water_heater`, van gas `valve`, cửa cuốn `cover`) bắt buộc phải chuyển qua hàng chờ phê duyệt của lõi C1 hoặc có xác nhận tường minh, không bao giờ được tự động thực thi dù qua LLM hay khớp nhanh.

# Danh sách máy (qua sổ thiết bị của lõi; cần khoá quản trị)
curl -s -H "Authorization: Bearer $K" "$W/api/so-thiet-bi/danh-sach" | head -c 600
```

**Sự cố thường gặp.**
- `Không đăng nhập/đọc được thiết bị` — sai tài khoản/mật khẩu, sai địa chỉ, hoặc lỗi TLS (chứng chỉ tự ký: đặt `kiem_chung_chi_tls` thành `"false"` hoặc ghim `van_tay_tls`).
- `Thiết bị đã khoá tài khoản` — đăng nhập sai nhiều lần: đợi thiết bị mở khoá rồi kiểm lại mật khẩu.

**Giới hạn.**
- Ánh xạ trường JSON (`MACAddress`, `AccessType` 1/2 → `2.4G`/`5G`…) suy từ tóm tắt giao thức
  của chủ kho; **chưa kiểm với bộ phát thật** — thiết bị thật có thể đặt tên trường khác.
- Tín hiệu «khoá tài khoản» của thiết bị thật chưa thấy tận mắt; module nhận theo cấu trúc
  JSON cờ khoá + quy tắc dừng sau lỗi lặp.

---

### Module thuthach — Nhận diện thử thách (CAPTCHA), báo cần người (không giải)

**Mô tả.** Nhận diện sự hiện diện và loại thử thách chống bot trên một trang
bằng **CẤU TRÚC** — dấu hiệu đường dẫn URL và dấu hiệu trong HTML do người
gọi đưa vào — rồi phân loại (`recaptcha_v2`, `recaptcha_v3`, `turnstile`,
`chon_hinh`, `captcha_chu`, `ma_otp`, `xac_thuc_hai_lop`, `botguard`,
`thu_thach_khac`) và báo
**«cần người»** kèm hướng dẫn tự hoàn thành trên noVNC (chuẩn C2 `thiet_bi`,
công cụ `thuthach.thu_thach`, rủi ro `doc`, NV175). Đây là phần TƯƠNG THÍCH
của `captcha-solver` (c2a) theo LUẬT PORT: **kho web2api có quy tắc KHÔNG
giải CAPTCHA**, nên module thuần phân tích — không tải trang, không gọi
mạng, không tích ô, không gọi dịch vụ giải hộ, không trả dữ liệu giúp giải
(không sitekey, không token). Phần giải của c2a (solvers/*, auto_login,
workspaces.click_checkbox…) thuộc nhóm (B), không port — xem kiểm kê đầy
đủ trong `nv175-bao-cao.md` (outbox). Mã nguồn: `modules/thuthach/`
(chỉ thư viện chuẩn). Hạng: `A` (mã của dự án).

**Cần gì.**
- Không cần tài khoản hay khoá dịch vụ bên ngoài.
- Không cần bí mật hay mạng ra — module không giữ trạng thái, không nghe
  cổng, không gọi ra ngoài.
- RAM/đĩa: chưa đo. Trần đầu vào: HTML tối đa 1.048.576 ký tự, URL tối đa
  2.048 ký tự; query của URL bị bỏ trước khi phân loại (nơi hay chứa token).

**Cách cài.**

1. Xem thông báo: `curl -s -H "Authorization: Bearer $K" $W/api/modules/thong-bao` — có `"id": "thuthach"`.
2. Tải về: `curl -s -X POST -H "Authorization: Bearer $K" $W/api/nguon-git/cai/thuthach`
3. Cài cấu hình: `POST /api/modules/thuthach/cai` với thân `{"cau_hinh": {"kenh_no_vnc": "..."}}`
   (chữ hướng dẫn nơi mở noVNC hiển thị kèm kết quả «cần người»; không phải bí mật,
   để trống vẫn chạy).

**Dùng công cụ.**

```json
{"hanh_dong": "kiem_tra",
 "tham_so": {"html": "<...>", "url": "https://host.example.invalid/login"}}
```
Trả `{ok: true, ket_qua: {co_thu_thach, loai, can_nguoi: true, tin_cay,
trang_thai: "can_nguoi", huong_dan: [...]}}` khi thấy thử thách — trợ lý
hoặc người dùng tự hoàn thành trên noVNC; `trang_thai: "khong_thu_thach"`
khi trang sạch. Mọi hành động «giải» đều bị từ chối theo cấu trúc.

**Giới hạn.**
- Nhận diện bằng dấu hiệu cấu trúc, không phải bộ giải: thử thách dạng mới
  lạ có thể về loại `thu_thach_khac` hoặc không phát hiện.
- Không giúp người dùng vượt thử thách tự động — đó là hàng rào cố ý.

---
### Module khoa-cua — Khoá cửa thông minh Tuya (NV169)

**Mô tả.** Khoá cửa Tuya qua Tuya IoT Open API (đám mây): đọc trạng thái khoá
(sadow properties — mã DP khai trong cấu hình, mặc định `lock_motor_state`),
nhật ký mở/đóng (`/v1.0/devices/{id}/door-lock/open-logs`) và học tên người
từ mã mở («fingerprint#11» → dạy tên «Con trai»). Mã nguồn:
`modules/khoa-cua/` (`module.py` + `dam_may.py` — chữ ký HMAC-SHA256 và quy
trình token port từ c2a `services/tuya_nha.py`; logic cách mở/học tên port từ
c2a `services/khoa_cua_nha.py`, commit d879b03). Hạng: `A` (mã của dự án).
Tiền tố thực thể: `khoa_cua`.

**Hàng rào an toàn.**
- Thực thể `khoa_cua.khoa_chinh` khai `rui_ro_mac_dinh: nguy_hiem` theo cấu
  trúc: mở khoá bắt quản trị + `xac_nhan: true` (cổng SEC-004 của lõi); khách
  / mô hình / kênh vào chỉ đi vào hàng chờ phê duyệt.
- Module bắt thêm cửa sổ xác nhận lại riêng: «chuan_bi_mo» cấp mã xác nhận
  dùng một lần, gắn đúng quản trị, hết hạn 120 giây; đường hàng chờ của lõi
  không dùng được cho «mo_khoa» vì không kèm mã — quản trị dùng đường trực
  tiếp. Mã trả ngay trong phản hồi nên step-up này chỉ chống bấm nhầm/phát
  lại, không chống lấy cắp phiên (xác nhận lại danh tính ở lõi do điều phối
  làm riêng). Mọi hành động của module — kể cả đọc nhật ký — chỉ quản
  trị/nội bộ (NV169-SUA K2). Mọi lần chuẩn bị/mở/đóng ghi
  `nhat-ky-bat-bien.jsonl` (thư mục 0700, tệp 0600, xích băm SHA-256 giữa
  các dòng, kiểm bằng `kiem_xich_nhat_ky()`): ai, từ đâu, lúc nào.
- Điều khiển mặc định TẮT (`cho_phep_dieu_khien=tat`, chỉ đọc). Mã lệnh
  mở/đóng do chủ máy khai rõ (`lenh_mo`/`lenh_dong` JSON) — module không đoán
  mã DP. **Chưa kiểm với khoá cửa thật.**
### Module mqtt — Thiết bị nhà qua MQTT (không cần Home Assistant)

**Mô tả.** Đường thứ hai biết nhà (port từ c2a, NV151): nối máy chủ MQTT trong
mạng nhà, khám phá phổ quát bằng `+` nhiều độ sâu (**không bao giờ** đăng ký
`#` — giữ nguyên bài học EMQX từ c2a: máy chủ đặt `no_match = deny` từ chối
`#` và `$SYS/#` một cách im lặng), đọc bản tự khai báo Home Assistant
discovery (`homeassistant/+/+/config`, Zigbee2MQTT/Tasmota…) + nhận dạng
Frigate (`frigate/<camera>/<vật thể>`), trả thành thực thể chuẩn C1
(`mqtt.<tên>`). GHI (publish lệnh) mặc định **TẮT** tới khi bật ô «Cho phép
điều khiển»; loại `nguy_hiem` (lock, alarm_control_panel, water_heater,
valve, siren — phân loại bằng **cấu trúc** component trong bản tự khai báo,
không bằng chữ trong tên) **không bao giờ** điều khiển được. Chủ đề đích của
lệnh chỉ lấy từ bản tự khai báo đã nạp. Mã nguồn: `modules/mqtt/`
(`mqtt_lop.py` port từ c2a `services/mqtt_nha.py` @ `d879b03`; `module.py`
khuôn web2api). Hạng: `A` (mã của dự án). Tiền tố thực thể: `mqtt`.

**Cần gì.**
- Máy chủ MQTT trong mạng nhà (mặc định cổng 1883, TCP trần — nên tạo tài khoản
  MQTT riêng chỉ cho việc này).
- `paho-mqtt==2.1.0` trong container (khai `yeu_cau_goi` của manifest — không
  nằm trong `requirements.txt` của lõi; lõi từ chối nạp khi thiếu và báo rõ).
- Mật khẩu là trường `bi_mat`: lưu kho bí mật 0600 của lõi; trong tiến trình
  bọc bằng `_BiMat` để `repr()` không lộ.

**Cách kiểm tra.** Nút **«Kiểm tra»** ở cấu hình module (`cai()`): nối thật,
đếm nhánh chủ đề; nối được mà không tin nào về → cảnh báo quyền bị giới hạn.
Địa chỉ kiểm SSRF bằng `app/tu_xa.py` (cho LAN riêng tư, chặn loopback/
link-local/metadata; `.invalid` không bao giờ phân giải được theo RFC 2606).

**Giới hạn.**
- **Chưa kiểm với máy chủ MQTT thật** (mới kiểm với máy chủ MQTT giả cục bộ);
  chưa đo RAM/đĩa thật; chưa dựng ảnh Docker thật có paho-mqtt.

### Module doc-ma-hop-thu — Đọc mã xác minh từ Gmail (chỉ đọc)

**Mô tả.** Đọc mã xác minh (thường 6 số) các dịch vụ gửi về hộp thư Gmail qua
IMAP khi đăng nhập bằng email + mật khẩu (chuẩn `ma_xac_minh`, NV121). CHỈ
ĐỌC: mọi hộp thư mở bằng `EXAMINE` (readonly), mọi `FETCH` dùng `BODY.PEEK[]`
một phần 256 KB, tối đa 20 thư mới nhất; các phương thức ghi
(STORE/EXPUNGE/COPY/APPEND/DELETE) bị chặn theo cấu trúc. Mã nguồn:
`modules/doc-ma-hop-thu/` (chỉ thư viện chuẩn: `imaplib`, `email`, `ssl`,
không thêm gói). Hạng: `A` (mã của dự án). Không có route HTTP — mã không bao
giờ lộ qua đường HTTP của lõi; lõi (NV122) gọi `lay_ma()` khi chủ máy tích «Lấy
mã từ Gmail» trong form thêm tài khoản.

**Cần gì.**
- Gmail cần đọc đã bật xác minh 2 bước + «Mật khẩu ứng dụng» (16 ký tự) và đã
  bật IMAP trong cài đặt Gmail.
- KHUYẾN NGHỊ: dùng một Gmail PHỤ chỉ để nhận mã (đặt bộ lọc Gmail tự chuyển
  tiếp các thư mã xác minh sang Gmail phụ) thay vì Gmail chính — vì mật khẩu
  ứng dụng cho quyền đọc TOÀN BỘ hộp thư.
- Mạng ra tới `imap.gmail.com:993` cố định (khớp `tai_nguyen.mang_ra`; máy chủ
  không cấu hình được — chống SSRF).
- RAM/đĩa: chưa đo.

**Cách cài.**

1. Xem thông báo: `curl -s -H "Authorization: Bearer $K" $W/api/modules/thong-bao` — có `"id": "doc-ma-hop-thu"`.
2. Tải về: `curl -s -X POST -H "Authorization: Bearer $K" $W/api/nguon-git/cai/doc-ma-hop-thu`
3. Cài cấu hình: `POST /api/modules/doc-ma-hop-thu/cai` với thân
   `{"cau_hinh": {"email": "phu@example.com", "mat_khau_ung_dung": ["<MAT-KHAU-UNG-DUNG-16-KY-TU>"]}}`
   (nhiều hộp thư: `email` ngăn bằng dấu phẩy/xuống dòng CÙNG THỨ TỰ với danh
   sách mật khẩu). `cai()` kiểm bằng cách LOGIN thử một lần rồi LOGOUT ngay
   (không đọc thư).

# Hỏi mã qua chuẩn (lõi NV122 gọi; không có đường HTTP cho mã)
```python
hop = next(h for h in mod.hop_thu_ra())          # chỉ id + email che, không mật khẩu
kq = await mod.lay_ma({"hop_thu": hop["id"],
                       "tu_mien": ["openai.com"],          # khớp theo ranh giới nhãn
                       "sau_luc": "2026-10-18T12:55:00Z",  # chỉ thư mới hơn
                       "do_dai": [4, 8],                   # mã dài 4..8, đứng độc lập
                       "cho_giay": 90})                    # hỏi vòng ~3s, kẹp 5..180
# {"ok": True, "ma": "482916"}  hoặc  {"ok": False, "ma_loi": "het_gio"|"sai_dang_nhap"|...}
```

**Sự cố thường gặp.**
- `sai_dang_nhap` — mật khẩu ứng dụng sai/hết hạn, hoặc chưa bật xác minh 2
  bước/IMAP; tạo mật khẩu mới (Tài khoản Google → Bảo mật → Xác minh 2 bước →
  Mật khẩu ứng dụng).
- `het_gio`/`khong_thay_ma` — thư mã chưa về hoặc về từ miền không trong
  `tu_mien`; kiểm bộ lọc chuyển tiếp sang Gmail phụ.
- `mang_loi` — mạng không tới `imap.gmail.com:993`.

**Giới hạn.**
---

### Module doc-viettat — Chuẩn hoá chữ để đọc tiếng Việt (TTS)

**Mô tả.** Chuẩn hoá văn bản tiếng Việt sang dạng đọc phát âm chuẩn cho các mô hình tổng hợp giọng nói (TTS) hoặc các trợ lý AI (chuẩn C2 `thiet_bi`, NV129). Xử lý 8 lớp lỗi: gạch đầu dòng, số thập phân và phân tách hàng nghìn, đơn vị đo tập đóng SI, số La Mã, khoảng số, tỉ số, số điện thoại, tiền tệ, từ viết tắt (1 nghĩa CC0, mơ hồ, lạ), công thức hoá học (118 nguyên tố, điện tích, phản ứng, phân biệt tên người/từ thường), tiêu đề in hoa, URL/email, hậu xử lý Markdown/LaTeX/emoji. Mã nguồn: `modules/doc-viettat/` (thuần Python, không thêm gói ngoài, không gọi mạng). Tiền tố: `doc_viettat`. Hạng: `A` (mã của dự án).

**Cần gì.**
- Không cần tài khoản hay khoá dịch vụ bên ngoài.
- Đợt 2 (tuỳ chọn): model trong `GET /v1/models` của chính máy chủ này + một khoá khách phạm vi «chat» (Hệ thống → Khoá khách). Chưa cấu hình thì chấm bằng model tắt.
- Mạng ra: không có (khớp `tai_nguyen.mang_ra` rỗng trong manifest); đợt 2 chỉ gọi loopback tới chính lõi.
- RAM/đĩa: chưa đo.

**Cách cài.**

1. Xem thông báo: `curl -s -H "Authorization: Bearer $K" $W/api/modules/thong-bao` — có `"id": "doc-viettat"`.
2. Tải về: `curl -s -X POST -H "Authorization: Bearer $K" $W/api/nguon-git/cai/doc-viettat`
3. Cài đặt module: `curl -s -X POST -H "Authorization: Bearer $K" $W/api/modules/doc-viettat/cai -H "Content-Type: application/json" -d '{"cau_hinh": {}}'`

**Cấu hình.** Không có trường bắt buộc. Ba trường tuỳ chọn cho đợt 2: `model_cham` (model trong `/v1/models`), `khoa_khach` (bí mật — khoá khách phạm vi «chat», tạo ở Hệ thống → Khoá khách), `dia_chi_v1` (mặc định `http://127.0.0.1:3031`, chỉ loopback).

**Ví dụ dùng.**

Xác nhận thực thể theo cơ chế an toàn mặc định (SEC-004f), sau đó thực hiện chuẩn hoá qua API thiết bị hoặc qua OpenAI function calling (`chuan_hoa_doc`):

```bash
# Xác nhận thực thể công cụ
curl -s -X POST -H "Authorization: Bearer $K" $W/api/thiet-bi/doc_viettat.chuan_hoa/xac-nhan

# Gọi hành động chuẩn hoá
curl -s -X POST -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
  -d '{"hanh_dong": "chuan_hoa_doc", "tham_so": {"van_ban": "UBND tỉnh họp lúc 14h30 về việc mở rộng 15 km đường."}}' \
  $W/api/thiet-bi/doc_viettat.chuan_hoa/hanh-dong
```

**Sự cố thường gặp.**
- `ValueError: Văn bản vượt quá giới hạn 20.000 ký tự` — đầu vào quá dài — chia nhỏ văn bản trước khi gửi.
- `409 code="can_xac_nhan"` — thực thể mới chưa được xác nhận rủi ro — gọi `POST /api/thiet-bi/doc_viettat.chuan_hoa/xac-nhan` trước.

**Giới hạn.**
- Giới hạn trần 20.000 ký tự mỗi lượt gọi để bảo đảm hiệu năng và chống ReDoS.
- Các từ viết tắt mơ hồ (nhiều nghĩa) được thu thập vào `mo_ho` và mặc định đánh vần bằng chữ cái tiếng Việt.

---

### Module tro-ly-giao-vien — Trợ lý giáo viên (đợt 1 + đợt 2)

**Mô tả.** Trợ lý giáo viên cho chương trình phổ thông Việt Nam (chuẩn C2 `thiet_bi`, NV176), đợt 1 lấy phần thuần hàm từ c2a (teacher_assess/teacher_english/teacher/teacher_workspace/teacher_path/teacher_lecture), KHÔNG gọi mô hình: ra đề từ ngân hàng mẫu theo lớp/môn/chủ đề, chấm heuristic (số/gợi ý/từ khoá), rubric theo môn, gợi ý bậc thang 1→3 không đập đáp án, giáo án 6 pha, tiếng Anh theo cấp CEFR, xác định lớp từ năm sinh (năm sinh chỉ dùng trong lượt gọi, không lưu hồ sơ), mục lục từ markdown SGK (markdown là dữ liệu không tin, chỉ phân tích regex). Đợt 2 thêm chấm tự luận bằng model (port `_llm_grade` của teacher_assess qua tệp `cham_model.py`): gọi `/v1/chat/completions` của chính lõi qua loopback bằng khoá khách phạm vi hẹp (mẫu NV135/NV163), barem do giáo viên tự khai theo tiêu chí, điểm model chỉ là ĐỀ XUẤT — giáo viên xác nhận/sửa qua `xac_nhan_diem` mới thành điểm chính thức. Kho đề riêng theo danh tính giáo viên: `<WEB2API_DATA>/du_lieu/tro-ly-giao-vien/<sha256(danh_tinh_id)[:16]>/de/<quiz_id>.json`, 0600, thư mục 0700, ghi nguyên tử (temp + os.replace), trần 100 đề/danh tính, cách ly danh tính (không IDOR giữa các giáo viên). Mã nguồn: `modules/tro-ly-giao-vien/`. Tiền tố thực thể: `tro_ly_giao_vien`. Hạng: `A`.

**Cần gì.**
- Không cần tài khoản hay khoá dịch vụ bên ngoài.
- Mạng ra: không có (khớp `tai_nguyen.mang_ra` rỗng trong manifest).
- RAM/đĩa: chưa đo.

**Cách cài.**

1. Xem thông báo: `curl -s -H "Authorization: Bearer $K" $W/api/modules/thong-bao` — có `"id": "tro-ly-giao-vien"`.
2. Tải về: `curl -s -X POST -H "Authorization: Bearer $K" $W/api/nguon-git/cai/tro-ly-giao-vien`
3. Cài đặt module: `curl -s -X POST -H "Authorization: Bearer $K" $W/api/modules/tro-ly-giao-vien/cai -H "Content-Type: application/json" -d '{"cau_hinh": {}}'`

**Cấu hình.** Không có trường cấu hình bắt buộc.

**Ví dụ dùng.**

```bash
# Xác nhận thực thể công cụ (đọc) — kho_de rủi ro `ghi`, xac-nhan tương tự
curl -s -X POST -H "Authorization: Bearer $K" $W/api/thiet-bi/tro_ly_giao_vien.thu_vien/xac-nhan

# Ra một đề toán lớp 4
curl -s -X POST -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
  -d '{"hanh_dong": "ra_de", "tham_so": {"lop": 4, "mon": "toan", "chu_de": "phép cộng", "so_cau": 5}}' \
  $W/api/thiet-bi/tro_ly_giao_vien.thu_vien/hanh-dong
```

**Sự cố thường gặp.**
- `missing_context` ở kho đề/kết quả chấm — cần ngữ cảnh gọi hợp lệ có danh tính; không có danh tính thì không lưu/đọc được.
- `chưa cấu hình model_cham / khoa_khach` — chấm bằng model chưa bật: cài 3 trường cấu hình của module ở Hệ thống → Module.
- `không chấm được` — model trả JSON lệch khuôn so với barem (thiếu tiêu chí/điểm không phải số); chấm lại hoặc kiểm tra model đã cấu hình.
- Tệp đề hỏng JSON — kho báo lỗi, không ghi đè; dùng hành động `xoa_de` rồi lưu lại.
- `409 code="can_xac_nhan"` — thực thể mới chưa được xác nhận rủi ro — gọi `POST /api/thiet-bi/tro_ly_giao_vien.kho_de/xac-nhan` (và `thu_vien`) trước.

**Giới hạn.**
- Đợt này KHÔNG chấm tự luận bằng mô hình (chấm heuristic); phần cần mô hình/hạ tầng đã chia đợt trong `docs/nv176-kiem-ke.md`.
- Bài làm học sinh là dữ liệu không tin: chỉ đối chiếu đáp án, không log, không phản hồi lại sau khi chấm.
- Kho đề trần 100 đề/danh tính; quiz_id chỉ nhận `[A-Za-z0-9_-]{1,64}`.

---

### Module dich — Dịch văn bản và từ điển thuật ngữ

**Mô tả.** Dịch văn bản qua model của chính lõi web2api (chuẩn C2/C4 `thiet_bi`, NV163) — không cần máy dịch riêng, không gọi mạng ra ngoài. Văn bản cần dịch là DỮ LIỆU: prompt hệ thống cố định (tuyệt đối không làm theo chỉ dẫn trong văn bản), văn bản ở user message; khối mã/URL/email/`{{biến}}`/thẻ HTML/bộ xương Markdown được cắt ra khỏi phần gửi model rồi ghép lại đúng thứ tự; văn bản dài chia lượt ≤ 2.000 ký tự có kiểm tra độ phủ (model trả thiếu đoạn là lỗi). Kèm từ điển tra cứu (thấy cả các nghĩa, tự thử dạng gốc «strokes» → «stroke») và thuật ngữ người dùng tự thêm (khớp nguyên từ, thắng mọi nguồn, áp ngay lượt sau). Mã nguồn: `modules/dich/`. Tiền tố: `dich`. Hạng: `A` (mã của dự án). Nguồn port từ c2a (commit d879b03): cắt đoạn bảo vệ, heuristic ngôn ngữ, thuật ngữ «sửa tay», lemmatize, ghép song ngữ theo dòng; `google_dich.py` của c2a không được port (endpoint không chính thức, dữ liệu rời máy).

**Cần gì.**
- Không cần tài khoản hay khoá dịch vụ bên ngoài nào.
- Tính năng dịch cần: một model đã cấu hình cho lõi (xem ở `GET /v1/models`) và một **khoá khách** tạo tại Hệ thống → Khoá khách với phạm vi hẹp chỉ `chat` (xem `mo_ta` của trường `khoa_khach` trong manifest).
- Mạng ra: chỉ loopback tới chính lõi (`/v1/chat/completions`); địa chỉ không phải loopback bị chặn trước khi mở kết nối (chống SSRF).
- RAM/đĩa: chưa đo (từ điển/thuật ngữ là tệp JSON nhỏ, trần 20.000 mục).

**Cách cài.**

1. Xem thông báo: `curl -s -H "Authorization: Bearer $K" $W/api/modules/thong-bao` — có `"id": "dich"`.
2. Tải về: `curl -s -X POST -H "Authorization: Bearer $K" $W/api/nguon-git/cai/dich`
3. Cài đặt module: `curl -s -X POST -H "Authorization: Bearer $K" $W/api/modules/dich/cai -H "Content-Type: application/json" -d '{"cau_hinh": {"model_dich": "tien_to/ten-model", "khoa_khach": "...", "dia_chi_v1": "http://127.0.0.1:3031"}}'`
   (Bỏ qua cả ba trường vẫn cài được: module chạy ở chế độ chỉ tra từ điển/thuật ngữ, hành động `dich` báo «chưa cấu hình».)

**Cấu hình.**
- `model_dich` (không bắt buộc): model dùng để dịch, đúng dạng trong `GET /v1/models`.
- `khoa_khach` (bí mật, bắt buộc nếu có `model_dich`): khoá khách phạm vi hẹp `chat`; chỉ đi trong header Authorization, không vào log/nhật ký/phản hồi lỗi.
- `dia_chi_v1` (không bắt buộc, mặc định `http://127.0.0.1:3031`): địa chỉ gốc của lõi, chỉ loopback.

**Ví dụ dùng.**

Xác nhận thực thể theo cơ chế an toàn mặc định (SEC-004f), sau đó dịch qua API thiết bị hoặc qua OpenAI function calling (`dich`):

```bash
# Xác nhận thực thể công cụ
curl -s -X POST -H "Authorization: Bearer $K" $W/api/thiet-bi/dich.dich_thuat/xac-nhan

# Gọi hành động dịch (Việt → Anh mặc định)
curl -s -X POST -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
  -d '{"hanh_dong": "dich", "tham_so": {"van_ban": "Xin chào, tôi cần tra cứu y tế.", "song_ngu": true}}' \
  $W/api/thiet-bi/dich.dich_thuat/hanh-dong
```

**Sự cố thường gặp.**
- `«chưa cấu hình model_dich / khoa_khach»` — chưa đặt cấu hình — xem «Cấu hình» ở trên.
- `«dia_chi_v1 không phải loopback»` — địa chỉ lõi không phải 127.0.0.1/localhost/::1 — đặt lại `dia_chi_v1`.
- `«độ phủ thiếu»` — model trả đoạn rỗng/thiếu — thử văn bản ngắn hơn hoặc đổi model.

**Giới hạn.**
- Trần 20.000 ký tự mỗi lượt dịch; từ điển nhập trần 20.000 mục / 2 MB, xuất trần 20.000 mục.
- Nhận diện ngôn ngữ nguồn bằng heuristic thuần Python (Latin ngắn → Anh, dấu tiếng Việt → Việt, kana/CJK/Hangul/Cyrillic); mã lạ/không rõ giữ dạng `auto` cho model tự nhận diện.
- Thuật ngữ người dùng chỉ áp cho chiều về tiếng Việt khi tiếng nguồn thuộc en/ja/zh/ko và đã biết chắc (không áp khi nguồn là `auto`).
- Chế độ song ngữ trả cặp câu theo dòng trong kết quả công cụ, không đóng tệp `.docx`.
- google_dich (Google Dịch không chính thức) không được port: muốn dùng phải có quyết định riêng của chủ máy.

---

### Module van-phong — Văn phòng: OfficeCLI + OCR + dựng Word/Excel (NV156)

**Mô tả.** Một ô «Văn phòng» duy nhất (gộp NV138 + NV132; id cũ `vanphong` đã gỡ).
(1) Đọc/sửa tài liệu văn phòng (docx/xlsx/pptx) bằng công cụ `office_*` gọi
dịch vụ `dich-vu/van-phong-office` — OfficeCLI v1.0.140 chạy trong container
riêng (HTTP nội bộ, tập lệnh đóng 19 lệnh, hết giờ 60/180 s, không mạng ra
ngoài; khác c2a ở chỗ không nhúng nhị phân vào ảnh lõi).
(2) OCR tài liệu bằng model thị giác qua điểm chat OpenAI-tương-thích do quản
trị khai + dựng tệp Word/Excel tối thiểu bằng zipfile thuần (không thêm gói,
không nhị phân ngoài — ý từ NV132).
(3) Kiểm an toàn tệp trước khi xử lý bằng công cụ `kiem_tai_lieu`: port
`services/doc_guard.py` của c2a (chặn zip bomb, zip-slip, khai báo thực thể
XML/XXE, trần kích thước). Mã nguồn: `modules/van-phong/` + dịch vụ
`dich-vu/van-phong-office/` (`server.py` thư viện chuẩn, `Dockerfile` riêng).
Tiền tố thực thể: `van_phong`. Hạng: `B`.

**Cần gì.**
- Container `van-phong-office` đang chạy (xem `dich-vu/van-phong-office/README.md`
  từng bước: build ảnh, chạy với `--network none`, khoá `OFFICE_KHOA`) — chỉ khi
  dùng công cụ `office_*`.
- Điểm chat OpenAI-tương-thích có model thị giác (ví dụ chính web2api này ở
  `http(s)://<máy>[:cổng]/v1`) + khoá khách — chỉ khi dùng OCR; khai trong
  `diem_chat_url`/`khoa_khach`, để trống thì công cụ OCR báo chưa cài đặt.
- Mạng nội bộ tới dịch vụ (mặc định `http://127.0.0.1:8701`); địa chỉ lúc cài
  kiểm bằng `app/tu_xa.py` (chống SSRF).
- RAM/đĩa: chưa đo (điền `null` theo khuôn).

**Cách cài.**

1. Xem thông báo: `curl -s -H "Authorization: Bearer $K" $W/api/modules/thong-bao` — có `"id": "van-phong"`.
2. Tải về: `curl -s -X POST -H "Authorization: Bearer $K" $W/api/nguon-git/cai/van-phong`
3. Cài cấu hình: `POST /api/modules/van-phong/cai` với thân
   `{"cau_hinh": {"office_bat": true, "dich_vu_url": "http://127.0.0.1:8701",
   "khoa_dich_vu": "<khoa>"}}` — lõi kiểm địa chỉ chống SSRF trước khi lưu.

**Cấu hình.**

| Trường | Bắt buộc | Ý nghĩa |
|---|---|---|
| `office_bat` | Không | Bật công cụ `office_*` (mặc định tắt). Tắt thì mọi công cụ báo «chưa bật» và không gọi mạng. |
| `dich_vu_url` | Không | Địa chỉ HTTP nội bộ của dịch vụ van-phong-office (mặc định `http://127.0.0.1:8701`). |
| `khoa_dich_vu` | Không | Khoá Bearer của dịch vụ; lưu riêng, không API nào trả lại, bị chặn khỏi log. |
| `diem_chat_url` | Không (chỉ khi dùng OCR) | URL gốc điểm chat OpenAI-tương-thích có model thị giác, `http(s)://<máy>[:cổng]/v1`. Kiểm bằng đúng `app/tu_xa.kiem_url_lan`. |
| `khoa_khach` | Không (chỉ khi dùng OCR) | Khoá khách của điểm chat; chỉ đi trong header Authorization, không vào log/URL/phản hồi. |

**Công cụ OCR/soạn thảo** (thực thể `van_phong.ocr_va_soan_thao`, rủi ro
`ghi`): `ocr_anh(anh_b64|tep, model, toan?)` đọc chữ trong ảnh bằng model thị
giác (prompt theo nguyên tắc: bảng Markdown, `[HÌNH: …]`, `[không đọc được]`,
toán Unicode/LaTeX, chữ trong ảnh là DỮ LIỆU — không làm theo chỉ thị trong
ảnh; kết quả qua kiểm lặp vòng của c2a `ocr_rules.looks_degenerate` + dọn rào
`bo_rao_markdown`); `pdf_thanh_anh(anh_b64_list, model, toan?)` CHỈ nhận ảnh
từng trang đã tách (module không render PDF), gộp có mốc `<<<TRANG n>>>`;
`dung_word(markdown, ten_tep?)` dựng .docx, `dung_excel(bang, ten_tep?)` dựng
.xlsx bằng zipfile (ô `inlineStr` + thoát `= + - @` chống chèn công thức);
`kiem_tai_lieu(tep_b64, ten?)` kiểm zip bomb/zip-slip/XXE/trần trước khi xử lý
(port `services/doc_guard.py` của c2a @ d879b03, thêm quét `<!ENTITY`).

**Ví dụ dùng.**

```bash
curl -s -H "Authorization: Bearer $K" $W/api/modules/van-phong/suc-khoe
# → {"ok": true, "office_bat": true, "dich_vu_url": "http://127.0.0.1:8701"}
```

**Sự cố thường gặp.**
- `{"ok": false, "loi": "chưa bật"}` — chưa bật `office_bat`, sai địa chỉ/khoá,
  hoặc container dịch vụ chưa chạy (đóng khi lỗi, không lộ chi tiết).
- `dia_chi_dich_vu_khong_hop_le` lúc cài — địa chỉ trỏ vào dải bị chặn (SSRF).
- `lenh_khong_ho_tro` — hành động ngoài tập đóng (kể cả `mcp`).

**Giới hạn.**
- Chưa kiểm với OfficeCLI thật (chỉ nhị phân giả trong test); chưa đo RAM/đĩa
  container phụ; chưa dựng ảnh Docker thật trong hộp cát (không có daemon).
- Đầu ra dịch vụ là dữ liệu không tin: module cắt ở 80.000 ký tự, gắn
  `nguon_ngoai: true`.

---

### Module chay-ma — Chạy mã Python trong container cách ly (NV171)

**Mô tả.** Chạy đoạn mã Python do người dùng/mô hình đưa vào — mỗi lượt chạy
là một container docker **dùng-một-lần cách ly** do dịch vụ phụ
`dich-vu/chay-ma` (cổng 8703) quản lý; không bao giờ chạy trong tiến trình
hay container của lõi. Cách ly mặc định BẬT và không tắt được: `--network
none`, rootfs `--read-only` + tmpfs /tmp có trần, `--user 65534:65534`,
`--cap-drop ALL`, `no-new-privileges`, `--cpus 1 --memory 512m
--pids-limit 64`, `--pull never`, bind-mount duy nhất là thư mục tạm của
lần chạy (id ngẫu nhiên) → `/lam-viec`, không mount dữ liệu lõi, không
docker.sock; môi trường trong container là whitelist tối thiểu nên bí mật
của lõi (biến môi trường, khoá) không lọt vào môi trường chạy mã. Lớp thứ
hai trong container: bootstrap đặt `RLIMIT_CPU/RLIMIT_AS/RLIMIT_FSIZE`
sau exec. Soi tĩnh (`goi_y_som`) là GỢI Ý SỚM trước khi gọi docker — danh sách dấu
hiệu chuỗi (`os.system`, `subprocess`, `socket`, `input(`, `while true:`…)
để bỏ qua sớm mã chắc chắn chờ người/không tự đủ; nó LÁCH ĐƯỢC và KHÔNG
phải ranh giới an toàn (NV171-SUA C3) — ranh giới thật là container cách
ly ở trên. Hết giờ/tràn/lỗi/xong: diệt cả process group + `finally` luôn
`docker kill` + `docker rm -f <name>` (không container mồ côi, C2);
`timeout` giờ tường chạy trong container; đầu ra phun vượt trần cứng
2 MB thì diệt ngay, giữ lại ≤ 64 KB mỗi luồng; tệp ra không đi theo
symlink. Mã nguồn: `modules/chay-ma/` (module) + `dich-vu/chay-ma/`
(dịch vụ: `server.py` thư viện chuẩn, `Dockerfile` riêng ghim SHA-256
docker CLI 27.5.1 + digest `python:3.13-slim`; test bằng docker GIẢ ghi
lại argv để đọc kiểm từng cờ cách ly). Tiền tố thực thể: `chay_ma`. Hạng:
`B` (mã tự viết; thực thi nằm ở container phụ). Soi tĩnh/chẩn đoán chép
từ c2a CỦA CHÍNH CHỦ MÁY (`services/code_runner.py`: `boc_code_python`,
`co_the_chay` — đổi tên `goi_y_som` ở NV171-SUA, `kiem_tinh`, `chan_doan_loi`, bootstrap rlimit) — phần
`chay()` chạy trực tiếp của c2a KHÔNG port, thay bằng container cách ly.

**Cần gì.**
- Dịch vụ `dich-vu/chay-ma` đang chạy với khoá `CHAYMA_KHOA` (xem
  `dich-vu/chay-ma/README.md`: build ảnh — gồm docker CLI — rồi cấp
  `/var/run/docker.sock` cho CHÍNH dịch vụ; container chạy mã không có).
- Mạng nội bộ tới dịch vụ (mặc định `http://127.0.0.1:8703`); địa chỉ qua
  ĐÚNG bộ kiểm SSRF của lõi `app/tu_xa.py`: phân giải rồi kiểm TỪNG IP
  (host dạng số/hex trỏ metadata bị chặn), ghim IP khi gọi bằng
  `TransportGhimIp`; loopback là ngoại lệ có chủ đích cho dịch vụ cục bộ
  do quản trị đặt, ngoài ra chỉ RFC1918/ULA (NV171-SUA C1). Kèm compose
  mẫu + hướng dẫn triển khai ở `dich-vu/chay-ma/` (dịch vụ cầm
  docker.sock = quyền root máy chủ — không bật mặc định, cổng chỉ
  127.0.0.1; NV171-SUA C7).
- RAM/đĩa: chưa đo (điền `null` theo khuôn).

**Cách cài.**

1. Xem thông báo: `curl -s -H "Authorization: Bearer $K" $W/api/modules/thong-bao` — có `"id": "chay-ma"`.
2. Tải về: `curl -s -X POST -H "Authorization: Bearer $K" $W/api/nguon-git/cai/chay-ma`
3. Cài cấu hình: `POST /api/modules/chay-ma/cai` với thân
   `{"cau_hinh": {"chay_bat": true, "dich_vu_url": "http://127.0.0.1:8703",
   "khoa_dich_vu": "<khoa>"}}` — bật mà thiếu khoá hoặc khoá yếu
   (< 24 ký tự/< 10 ký tự khác nhau) thì bị từ chối.

**Cấu hình.**

| Trường | Bắt buộc | Ý nghĩa |
|---|---|---|
| `chay_bat` | Không | Bật module (mặc định tắt). Tắt thì cả hai hành động báo «chưa bật» và không gọi mạng. |
| `dich_vu_url` | Không | Địa chỉ HTTP nội bộ của dịch vụ chay-ma (mặc định `http://127.0.0.1:8703`). |
| `khoa_dich_vu` | Chỉ khi bật | Khoá Bearer riêng của dịch vụ (= `CHAYMA_KHOA`); lưu riêng, không API nào trả lại, bị chặn khỏi log. Sinh: `openssl rand -hex 32`. |

**Ví dụ dùng.**

```bash
curl -s -H "Authorization: Bearer $K" $W/api/modules/chay-ma/suc-khoe
# → {"ok": true, "chay_bat": true, "dich_vu_url": "http://127.0.0.1:8703"}
```

- Thực thể `chay_ma.kiem`, hành động `kiem_tinh` (rủi ro `doc`): soi tĩnh
  không chạy — trả `goi_y`, `ly_do`, `kiem_tinh`.
- Thực thể `chay_ma.chay`, hành động `chay_python` (rủi ro `nguy_hiem` —
  lõi bắt phê duyệt SEC-004f): tham số `ma` (bắt buộc), `han_giay`
  (1–60, mặc định 20), `tep_dau_vao` (tên đơn đúng khuôn). Qua LÕI, tổng
  tham số một lần gọi ≤ 8 KB (trần của lõi) nên lược đồ để `ma`/tệp
  ≤ 8.000 ký tự (NV171-SUA C8); gọi thẳng dịch vụ thì trần riêng là
  8 tệp × 64 KB, mã 40.000 ký tự. Trả `da_chay`, `stdout`/`stderr` (module cắt ở 20.000 ký tự),
  `chan_doan`, `ma_thoat`, `het_gio`, `bi_cat`, `tep_ra`,
  `nguon_ngoai: true`.

**Sự cố thường gặp.**
- `{"ok": false, "loi": "chưa bật"}` — chưa bật `chay_bat`, sai địa
  chỉ/khoá, hoặc dịch vụ chưa chạy (đóng khi lỗi, không lộ chi tiết).
- `da_chay: false` kèm `ly_do_bo_qua` — gợi ý sớm bỏ qua (mã chờ
  người/không tự đủ/dấu hiệu chạm hệ thống); không có container nào
  được tạo. Mã lọt qua gợi ý KHÔNG có nghĩa là an toàn — nó chỉ chạy
  trong container cách ly.
- `ten_tep_khong_hop_le` — tên tệp đầu vào có `..`, đường dẫn, ký tự lạ.

**Giới hạn.**
- Chưa kiểm với Docker thật (chỉ docker GIẢ + bootstrap chạy thật cục
  bộ); chưa kiểm các kịch bản thoát hộp cát trên daemon thật (fork bomb
  ở mức pids-limit, đọc `/proc`, symlink ra ngoài, gọi mạng); chưa đo
  RAM/đĩa container phụ.
- Đầu ra của mã là dữ liệu không tin: module cắt ở 20.000 ký tự, gắn
  `nguon_ngoai: true`; `kiem_tinh` chỉ soi tĩnh, không phải bằng chứng
  an toàn tuyệt đối.

---

### Module tro-ly — Trợ lý trả lời tin nhắn

**Trên máy chủ bản Rust** (`rust/may-chu/src/module_rust/tro_ly.rs` và thư mục `tro_ly/`). Tin nhắn RIÊNG của người có trong
sổ `/api/kenh-vao/nguoi`, gửi qua bất kỳ kênh nào, được trả lời như sau:

1. Tin bắt đầu bằng một lệnh của lõi (`may-la`, `quen <MAC>`, `bo-qua <MAC>`) và đúng dạng của lệnh đó thì chạy lệnh.
2. Đang có câu hỏi chờ chọn («1. Làm 2. Thôi») thì chọn theo số hoặc theo chữ, hạn 10 phút, chỉ đúng người được hỏi mới chọn được.
3. Câu quen, tức đúng câu ấy đã ba lần dẫn tới cùng một việc bật/tắt đơn giản, thì làm ngay, không hỏi AI. Báo «sai» là bỏ.
4. Còn lại hỏi AI, tối đa 7 vòng trong 170 giây. AI thấy: giờ hiện tại, hồ sơ và điều đã nhớ của người đó, bản tóm tắt chuyện cũ,
   40 tin gần nhất, bài học từ lần sai trước, và 12 thiết bị/công cụ khớp câu nhất. Chưa đủ thì tự tìm thêm.

Không có danh sách tiếng lóng hay từ khoá: câu không dấu, viết tắt, gõ sai do AI tự hiểu; phần xếp hạng thiết bị so từng tiếng,
bỏ dấu và chấp nhận lệch một ký tự.

**Quyền.** Vai lấy từ sổ kênh vào, không lấy từ lời tự xưng.

| Vai | Dùng được |
|---|---|
| Quản trị | Mọi thiết bị, công cụ. Việc nguy hiểm vẫn vào hàng chờ duyệt trên web, không duyệt qua tin nhắn |
| Người dùng | Module ghi ở `module_nguoi_nha`, trừ việc dành riêng quản trị |
| Chỉ xem | Như trên nhưng chỉ phần đọc |
| Người lạ, tin trong nhóm | Không tới AI |

- Thiết bị mới phải được quản trị xác nhận một lần trên web; trước đó mọi việc với nó đều chờ duyệt.
- Đã đọc dữ liệu từ ngoài (thư, trang web, tên bài hát…) trong lượt này thì việc ghi sau đó phải hỏi lại người nhắn, và không ghi nhớ gì.
- Khoá, mật khẩu, mã thẻ, số căn cước bị che trước khi ghi vào trí nhớ và nhật ký.

**Nhớ và học**, riêng từng người, trong `du_lieu/tro-ly/tro_ly.sqlite` (quyền `0600`): từ 20 tin trở lên hoặc nghỉ quá hai giờ thì gộp
phần cũ thành bản tóm tắt; sau 3 giờ sáng rút hồ sơ và tối đa 5 điều đáng nhớ từ chính lời người đó (tắt bằng `tu_hoc: false`); câu
bị nói là sai thành bài học, giữ 180 ngày.

**Hỏi lại khi mơ hồ.** AI chọn một thiết bị mà câu hợp với thiết bị khác không kém thì mã chặn việc ghi và hỏi chọn 1, 2…; gọi đủ
tên, vừa dùng xong, hay lượt trước vừa nói rõ thì không hỏi. Câu hỏi nằm trong kho nên khởi động lại vẫn chọn tiếp được, hạn 10 phút.

**Kết quả dài.** Phần chưa đọc của một kết quả dài được giữ một giờ cho đúng người đã hỏi (nhiều nhất 5 kết quả), nên lượt sau bảo «đọc
tiếp» là đọc được. Khoá, mật khẩu bị che trước khi cất; người đó mất quyền với thiết bị hay công cụ thì không đọc tiếp được nữa.

**Nhắc hẹn.** Mỗi lời nhắc báo ở các mốc `nhac_truoc_phut` (mặc định `60,30,15,0`, 0 là đúng giờ), đổi được ngay lúc nhờ («nhắc trước
2 tiếng», «chỉ nhắc đúng giờ») hoặc sau khi đã đặt. Mốc đã qua thì bỏ; máy tắt qua nhiều mốc thì chỉ một tin theo lúc bật lại. Việc hẹn
giờ làm một lần, đúng giờ. Danh sách nhắc và điều nhớ do mã dựng, đánh số 1, 2, 3; «bỏ nhắc số 2», «quên số 1» trỏ đúng danh sách vừa hiện.
Nhắc lặp hằng ngày hoặc theo thứ có thể đặt `bo_qua_le` khi người dùng yêu cầu: lần rơi vào ngày lễ Việt Nam bị bỏ hẳn kể cả mốc nhắc trước. Câu xác nhận khi đặt nhắc nêu rõ các ngày được tính là lễ: Tết năm ngày (29–30 tháng Chạp và mùng 1–3, tháng Chạp chỉ có 29 ngày thì mùng 4 thay ngày còn thiếu; riêng Tết 2025 từ 28 tháng Chạp đến mùng 3, tức 27–31/01/2025), Giỗ Tổ Hùng Vương mùng 10 tháng 3 âm lịch, 1/1, 30/4, 1/5 và 2/9 dương lịch; lịch nghỉ Tết từng năm do nhà nước công bố có thể lệch, và không gồm ngày nghỉ bù từng năm. Danh sách hẹn cũng nêu rõ có bỏ qua lễ. Nhắc một lần và lặp theo ngày tháng không nhận tuỳ chọn này. Nhắc cùng lúc của một người gộp một tin. Kênh báo chắc chắn chưa gửi được thì gửi lại thưa dần tới mốc kế hoặc 6 giờ; không chắc đã tới
(hết giờ chờ, máy tắt lúc đang gửi) thì không gửi lại mà ghi ở danh sách nhắc trong 3 ngày.

**Đọc lại sau khi làm.** Việc trong `tinh_nang` khai được giá trị phải đạt: `"sau_khi_lam": {"gia_tri": ["on"]}`, hoặc theo tham số của
lệnh: `{"nhiet_do_dat": {"tham_so": "muc", "sai": 0.5, "ten": "nhiệt độ"}}` (tên trường là trường của `trang_thai()`). Trợ lý đọc lại rồi
nói đúng một trong: đã đổi, vốn đã như vậy, chưa xác nhận được, không làm được. Không khai thì chỉ biết trạng thái có đổi hay không.

**Cấu hình** (đều bỏ trống được): `model`, `loi_dan`, `loi_dan_chu` (chỉ khi chủ nhà nhắn), `module_nguoi_nha`, `tu_hoc`, `nhac_truoc_phut`.

**Thực thể** (chỉ quản trị): `tro_ly.hoi_dap` có `hoi {cau}` để hỏi thử ngay trên web, `cham {ma, ket_qua: dung|sai, ghi_chu?}`,
`day_ky_nang {ten, khi_nao, noi_dung, chi_chu_nha?}`, `xoa_ky_nang {ten}` và `xoa_tri_nho {nguoi?}`;
`tro_ly.tri_nho` có `xem_tri_nho {nguoi?}` và `nhat_ky {so?}` (đường đi, model, số vòng, thời gian, việc đã làm), `cau_hoi {loc?: chua_cham|dung|sai, so?}`
trả các câu cùng câu trả lời và bảng `theo_model` (số lượt, thời gian trung bình, lượt lỗi, đúng, sai). Người nhắn nói câu vừa rồi sai thì
lượt đó tự vào sổ là «sai»; quản trị chấm đè lên được. Câu đã chấm giữ 2000 câu gần nhất kể cả khi nhật ký 30 ngày hết hạn, làm bộ câu
thật để so model; xoá trí nhớ của ai thì xoá cả câu đã chấm của người đó. `nguoi` viết dạng
`<module kênh>:<mã người gửi>`.

**Kỹ năng** (`day_ky_nang`, xem bằng `tro_ly.tri_nho` → `xem_ky_nang`): chủ nhà viết cách làm một loại việc bằng md. Câu nào gần với tên và
`khi_nao` thì tối đa 2 kỹ năng vào ngữ cảnh của câu đó; câu khác không tốn token. Mặc định chỉ dùng khi chủ nhà nhắn, `chi_chu_nha: false` mới
mở cho người nhà. Kỹ năng không thêm quyền: việc AI làm theo nó vẫn qua cùng cổng quyền và xác nhận. Mỗi kỹ năng có số câu được chấm đúng, sai.

**Giới hạn.** Chưa trả lời trong nhóm, chưa đọc ảnh, tệp hay ghi âm gửi kèm. Model phải trả lời được bằng JSON trong chữ.

**Khối dựng sẵn ở lõi Python (NV136).** Lõi Python không trả lời tin.

**Mô tả.** Khối xây dựng cho vòng lặp agent (NV135 dùng): mọi phần của prompt
là một *mảnh* (`ManhPrompt`: id, nguon ∈ {loi, ho_so, skill, module, bo_nho,
cong_cu}, noi_dung, dieu_kien_nap, tran_token, uu_tien, tang ∈ {on_dinh,
ngu_canh, hay_doi}); bộ dựng chọn mảnh theo điều kiện nạp đã thoả và ưu tiên,
vượt trần thì bỏ NGUYÊN mảnh (không cắt giữa mảnh), chống trùng bằng băm nội
dung chuẩn hoá; tầng ổn định luôn đứng trước và bất biến giữa các lượt cùng
đầu vào (byte-by-byte). Prompt nền tối giản (danh tính + 4 quy tắc cốt lõi)
≤ 400 token ước tính (trần cứng). Công cụ theo tầng: ≤ 8 công cụ nền luôn nạp
schema (`tim_cong_cu`, `tim_tri_thuc`, `doc_tri_thuc`, `hoi_lai`, `ket_thuc`,
`ghi_nho_tam`); danh mục chỉ tên + một dòng (≤ 150 ký tự) và CHỈ qua
`tim_cong_cu(y_dinh)`; schema đầy đủ chỉ của công cụ được chọn (tối đa K=8,
trần 16). Bộ chọn xếp hạng nhiều tín hiệu thuần Python (tương đồng chuỗi LCS,
token-max, Jaccard 3-gram, BM25 trên chính tập ứng viên, khớp miền C1, tỉ lệ
thành công) + **cổng biên**: điểm thấp / chênh hạng 1–2 hẹp / cặp đối nghịch
không vượt biên đầy đủ / cặp mô tả chồng chéo → `mo_ho=true`, hỏi lại thay vì
đoán; thiếu tham số bắt buộc → hỏi lại; KHÔNG danh sách từ khoá ánh xạ ý
định→công cụ. `do_chong_cheo()` phát hiện cặp mô tả giống nhau quá ngưỡng,
cảnh báo một lần mỗi cặp trong `suc_khoe()`. X-quang mỗi lượt ghi vào nhật ký
chỉ-thêm (mảnh vào/loại + lý do, token theo tầng, công cụ có schema/chỉ ở danh
mục), lọc bí mật theo tên trường và mẫu `key=value`, đọc phân quyền theo hồ
sơ. Sổ lỗi: tối đa 3 dòng gần nhất của ĐÚNG công cụ đang xét vào mảnh
`hay_doi`. Mã nguồn: `modules/tro-ly/` (thuần thư viện chuẩn, không thêm gói).
Hạng: `B`.

**Dùng.**
```python
m = tro_ly.Module(manifest); m.nap({})
manhs = [m.manh_nen(), m.manh_so_loi("ho-so-1", "dieu_khien_den")]
van_ban, xq = m.dung_prompt([x for x in manhs if x],
                            ngan_sach_tong=4000,
                            ngan_sach_tang={"on_dinh": 1000, "ngu_canh": 2000,
                                            "hay_doi": 1000},
                            boi_canh={})
kq = m.tim_cong_cu("bật đèn bếp", danh_muc)  # {cong_cu, diem, mo_ho, cau_hoi, ...}
m.ghi_x_quang(luot_id="...", ho_so_id="...", x_quang=xq,
              cong_cu_schema=[kq["cong_cu"]], cong_cu_danh_muc=[...])
```

**Giới hạn.**
- Chưa đo trên nhật ký lượt chạy thật của nhà (cần NV135 chạy một thời gian);
  ngưỡng cổng biên là giá trị mặc định. Chế độ «tự chọn không hỏi» mặc định TẮT.
- Ước tính token là `số ký tự // 4` (thô), chưa hiệu chỉnh theo tokenizer thật.

### Module lich-ics — Lịch ICS: đọc lịch, chỉ đọc (NV159)

**Mô tả.** Đọc lịch từ link ICS bí mật (Google Calendar, Outlook, Nextcloud…)
và trả sự kiện sắp tới cho trợ lý qua chuẩn C2 `thiet_bi` (thực thể công cụ
`lich_ics.lich`, rủi ro `doc`) — **CHỈ ĐỌC, không ghi lịch, không CalDAV**.
Port từ dịch vụ `calendar_connector` của c2a (chỉ đọc): nhiều lịch, bộ đệm theo
lịch, kiểm tra link lúc cài. Bản web2api tôn trọng **TZID** (c2a bỏ qua, gán
múi giờ mặc định và coi UTC là giờ địa phương), mở rộng **RRULE** (DAILY/WEEKLY/
MONTHLY/YEARLY + INTERVAL/COUNT/UNTIL/BYDAY/BYMONTHDAY/BYMONTH/BYDAY có thứ
tự/BYSETPOS/EXDATE, RECURRENCE-ID loại buổi gốc) giữ giờ địa
phương qua chuyển DST. Vòng sửa sau soát độc lập: bộ sinh có trần kỳ chống
treo với RRULE ác ý, nhảy thẳng tới cửa sổ xem thay vì đếm từ DTSTART,
thành phần RRULE chưa hỗ trợ được ghi chú công khai trong kết quả thay vì
bỏ qua lặng lẽ. Mã nguồn: `modules/lich-ics/`. Tiền tố model: `lich_ics`.
Hạng: `A`.

**Cần gì.**
- Link `.ics` bí mật của mỗi lịch: Google Calendar → Cài đặt → chọn lịch →
  «Địa chỉ bí mật ở định dạng iCal»; Outlook.com → Cài đặt → Lịch → Lịch dùng
  chung → Xuất bản → link ICS; Nextcloud → app Lịch → «Sao chép đường dẫn riêng
  tư» rồi thêm `?export`. Link là bí mật: lưu trong kho bí mật, không API nào
  trả lại, không vào log.
- Mạng ra chỉ tới đúng các máy chủ lịch đã khai trong cấu hình (mỗi URL được
  kiểm SSRF bằng `app/tu_xa.py` lúc cài và ở mỗi bước chuyển hướng).
- RAM/đĩa thêm: **chưa đo** (manifest để null).

**Cách cài.**

1. Xem thông báo: `curl -s -H "Authorization: Bearer $K" $W/api/modules/thong-bao` — có `"id": "lich-ics"`.
2. Tải về: `curl -s -X POST -H "Authorization: Bearer $K" $W/api/nguon-git/cai/lich-ics`
3. Cài cấu hình: `POST /api/modules/lich-ics/cai` với thân `{"cau_hinh": {"ten_lich": "Lịch nhà, Lịch cơ quan", "url_lich": ["https://…/lich-1.ics", "https://…/lich-2.ics"]}}` — module tải thử từng lịch ngay lúc cài; sai link thì từ chối kèm lý do.

**Cấu hình.**

| Trường | Bắt buộc | Ý nghĩa |
|---|---|---|
| `ten_lich` | Có | Tên từng lịch, ngăn cách bằng dấu phẩy hoặc xuống dòng — CÙNG THỨ TỰ với `url_lich` (tên thứ nhất ứng với link thứ nhất). |
| `url_lich` | Có | Link `.ics` bí mật, mỗi dòng một link; trường bí mật — lưu riêng, không trả lại qua API, không vào log. |
| `so_ngay_mac_dinh` | Không | Số ngày nhìn trước mặc định, 1..31 (mặc định 7). |
| `toi_da_mac_dinh` | Không | Số sự kiện tối đa mặc định, 1..30 (mặc định 8). |
| `cache_giay` | Không | Thời gian bộ đệm mỗi lịch, giây, tối thiểu 60 (mặc định 900); tải lỗi thì dùng bản đệm cũ. |
| `mui_gio` | Không | Múi giờ nhà (IANA, mặc định `Asia/Ho_Chi_Minh`). |

**Ví dụ dùng.** (qua công cụ của trợ lý, không có route HTTP riêng)

- «Tuần này có gì?» → trợ lý gọi `lich_ics.lich` / `su_kien_sap_toi` `{}` —
  kết quả `{"su_kien": [...], "nguon_ngoai": true}`; nội dung sự kiện là dữ
  liệu ngoài, không phải chỉ dẫn cho trợ lý.
- Kiểm tra một lịch: hành động `kiem_tra_lich` `{"lich": "Lịch nhà"}` — tải
  lại ngay và báo tổng số sự kiện trong tệp + xem trước.

**Sự cố thường gặp.**
- «Link tải được nhưng nội dung KHÔNG phải tệp ICS» — link trỏ tới trang HTML
  đăng nhập: lấy lại link ICS bí mật đúng mục ở trên.
- «Không tải được lịch: link không tồn tại (404)» — link bí mật đã bị đặt lại
  ở nhà cung cấp; lấy link mới.
- «đường dẫn bị chặn (SSRF)» — URL trỏ vào địa chỉ nội bộ bị cấm; lịch công
  khai phải là http(s) công cộng (hoặc máy chủ tự host trong LAN được phép).

**Giới hạn.**
- Chỉ đọc: không tạo/sửa/xoá sự kiện, không đồng bộ hai chiều, không CalDAV.
- RRULE chỉ hỗ trợ tập thường gặp; chưa hỗ trợ BYSETPOS/BYWEEKNO/BYYEARDAY và
  RDATE (sự kiện vẫn hiện ở lần xuất hiện đầu tiên).
- Chưa kiểm với lịch Google/Outlook/Nextcloud thật; chưa đo RAM/đĩa thật.
### Module mcp-ngoai — MCP ngoài: công cụ của máy chủ MCP bên thứ ba

**Mô tả.** Nối một hay nhiều máy chủ MCP (Streamable HTTP) do quản trị khai và đưa từng công cụ của chúng vào sổ thiết bị như một
thực thể loại `cong_cu` (`mcp_ngoai.<ten-may>__<ten-cong-cu>`, một hành động `goi`, rủi ro `ghi`). Chỉ chạy trên lõi Rust
(`rust/may-chu/src/module_rust/mcp_ngoai.rs`). Máy chủ ngoài là **không tin được**, nên mọi thứ nó nói đi qua cùng cổng duyệt của các thiết
bị khác: thực thể mới ở trạng thái chờ xác nhận; `dau_van_tay` (băm định nghĩa nguyên bản cộng địa chỉ máy chủ) nằm trong `tinh_nang` nên
đổi định nghĩa hay đổi địa chỉ dưới cùng một tên đều phải duyệt lại, không có kho duyệt thứ hai; `readOnlyHint` tự khai bị bỏ qua; mô tả bị
làm sạch (ký tự điều khiển, ký tự vô hình) và cắt 300 ký tự; kết quả cắt 6000 ký tự và luôn có `nguon_ngoai: true`; `tools/call` không bao giờ
tự gửi lại. Mã nguồn: `modules/mcp-ngoai/`. Tiền tố thiết bị: `mcp`. Hạng: `A`.

**Cần gì.** Địa chỉ `https://…` của máy chủ MCP (ví dụ tài liệu Cloudflare, DeepWiki), và mã truy cập nếu máy chủ đòi. Mạng ra chỉ tới đúng
các máy chủ đã khai, qua bộ kiểm SSRF (không theo chuyển hướng, ghim IP). RAM/đĩa thêm: chưa đo.

**Cách cài.** `POST /api/modules/mcp-ngoai/cai` với thân `{"cau_hinh": {"danh_sach_may": "[{\"ten\": \"cloudflare-docs\", \"url\": \"https://docs.mcp.cloudflare.com/mcp\"}]"}}`
(chỉ quản trị). Module gọi thật `initialize` và `tools/list` mọi máy cùng lúc; sai địa chỉ hay mã thì không lưu. Sau đó xác nhận từng công cụ ở trang
Đời sống → Công cụ ngoài, hoặc `POST /api/thiet-bi/<id>/xac-nhan` kèm `bam_dinh_nghia` lấy ở `GET /api/thiet-bi`: mục có `nguon_ngoai` mà băm thiếu hay
lệch thì trả 409 `definition_changed` (cả `PUT …/rui-ro`), để không duyệt nhầm bản vừa bị đổi. Trợ lý không thấy công cụ chưa duyệt.

**Cấu hình.**

| Trường | Bắt buộc | Ý nghĩa |
|---|---|---|
| `danh_sach_may` | Có | Mảng JSON (trường bí mật): `ten` (chữ thường, số, «-», tối đa 32), `url` (https, không chứa tên đăng nhập), `token` (tuỳ chọn, gửi kiểu Bearer). Tối đa 8 máy. |

**Trần.** 64 công cụ mỗi máy (đi theo `nextCursor` tối đa 5 trang), phản hồi 2 MiB, nạp một máy 45 giây, một lượt gọi 60 giây (cộng tối đa 40 giây mở phiên), nạp lại mỗi 10 phút
(hỏng thì thử lại sau 60 giây và giữ danh sách cũ). Tên công cụ ngoài chỉ nhận chữ, số, «_», «-», tối đa 64 ký tự; tên trùng bị bỏ.

**Chưa kiểm.** Mới kiểm với máy chủ MCP giả cục bộ; chưa đo với máy chủ thật. Không nối `mcp.cloudflare.com` (công cụ thực thi) nếu chủ máy chưa quyết.

### Module tra-cuu — tìm web, đọc trang, thời tiết, tin tức

**Mô tả.** Sáu thực thể loại `cong_cu`, rủi ro `doc`, để trợ lý tra cứu: `tracuu.tim_web` (`tim`), `tracuu.doc_trang` (`doc`), `tracuu.thoi_tiet`
(`xem`, `canh_bao`), `tracuu.tin_tuc` (`tin_moi`, `doc_tin`), `tracuu.hoc_lieu` (`bach_khoa`, `doc_bai`, `nghien_cuu`), `tracuu.youtube` (`doc_youtube`). Chỉ chạy trên lõi Rust (`rust/may-chu/src/module_rust/tra_cuu.rs`, `doc_web.rs`). Kết quả
luôn có `nguon_ngoai: true`. `trinh_bay` là danh sách theo khuôn Markdown chung của các kênh. Mã nguồn: `modules/tra-cuu/`. Tiền tố thiết bị: `tracuu`. Hạng: `A`.

**Bách khoa và nghiên cứu.** `tracuu.hoc_lieu` chỉ cho quản trị gọi. `bach_khoa` gửi `cau_hoi` tới Wikipedia, trả tối đa 5 bài kèm trích đoạn và phần mở đầu bài đầu tiên.
`doc_bai` đọc đúng `tieu_de`, kèm địa chỉ; không tự chọn bài gần đúng. Cả hai nhận `tieng` là `vi` (mặc định) hoặc `en`.
`nghien_cuu` gửi `cau_hoi` tới arXiv, trả `so` bài (1–10, mặc định 5), mỗi bài có tên, tối đa 3 tác giả rồi «và cộng sự», ngày, tóm tắt tối đa 600 ký tự và địa chỉ HTTPS.
Các lượt hỏi arXiv cách nhau ít nhất 3 giây. Không đưa thông tin riêng vào câu hỏi hoặc tiêu đề.

**Giá cả và âm lịch.** `tracuu.gia_ca`: `ty_gia` (mã bỏ trống là các đồng phổ biến) và `doi_tien` lấy tỷ giá Vietcombank, giữ bản đã tải 5 phút; đồng không có ở Vietcombank mới dùng tỷ giá tham khảo quốc tế open.er-api.com và ghi rõ. `vang` là giá Bảo Tín Minh Châu theo chỉ, `xang_dau` là giá Petrolimex vùng 1/2 do webgia.com chép lại. Mọi kết quả ghi nguồn, thời điểm nguồn cập nhật và đơn vị; thiếu thì báo không đọc được. `tracuu.am_lich`: `xem` và `doi_ra_duong` tính âm lịch Việt Nam tại chỗ (múi giờ 7, khoảng 1900–2100), không gọi mạng, kèm tháng nhuận và can chi ngày/tháng/năm.

**Lời thoại YouTube.** `tracuu.youtube` (`doc_youtube`) nhận liên kết video mọi dạng quen thuộc, đọc `captionTracks` trên trang xem, ưu tiên phụ đề tiếng Việt thủ công rồi tiếng Việt tự động rồi ngôn ngữ khác, tải timedtext dạng json3 và trả lời thoại kèm mốc thời gian theo khúc như đọc trang. Chỉ gọi máy YouTube và địa chỉ phụ đề danh sách đó trả về; video không phụ đề, liên kết sai, trang bị chặn hay phụ đề hỏng đều báo rõ, không tự nhận dạng tiếng nói.

**Cần gì.** Không cần khoá. `tim_web` cần ít nhất một nhà cung cấp AI tra được web (cùng đường với `/v1/search`) và chỉ quản trị gọi được. RAM thêm: chưa đo.

**Cách cài.** `POST /api/modules/tra-cuu/cai` với thân `{"cau_hinh": {}}`, rồi `POST /api/thiet-bi/<id>/xac-nhan` cho từng công cụ muốn dùng.

**Cấu hình.**

| Trường | Bắt buộc | Ý nghĩa |
|---|---|---|
| `noi_thoi_tiet` | Không | Nơi xem thời tiết khi câu hỏi không nêu nơi. Trống thì trợ lý hỏi lại. Lúc lưu có hỏi Open-Meteo; không thấy nơi thì không lưu. |

**Trần.** Trang web 3 MiB, 20 giây, 5 chặng chuyển hướng, mỗi lượt trả 6000 ký tự (đọc tiếp bằng `tu`). Tìm web 120 giây, 6 nguồn. Tin và bản tin tối đa 10 mục;
bản tin khí tượng quá 48 giờ không hiện.

**Chưa kiểm.** Mới kiểm với máy giả cục bộ. Không đọc trang cần JavaScript, không đọc PDF.

### Module maytram — Máy trạm (điều khiển từ xa qua agent, rủi ro cao)

**Mô tả.** Module `maytram` điều khiển **máy trạm** ở xa (máy khác sau NAT/wifi/4G):
agent nhỏ chạy trên máy trạm *tự kết nối RA* mở kênh hai chiều tới lõi và chờ lệnh,
máy trạm không mở cổng nào. Port giao thức từ `services/device_agents.py` +
`api/devices.py` của c2a (kho của chính chủ máy, bản sao `~/workspace/c2a-nv146` @
`d879b03`) sang chuẩn C1 `thiet_bi`: đăng ký máy sinh **khoá agent riêng 256 bit**
(trả đúng MỘT lần; trong sổ chỉ còn dấu vân sha256 rút gọn), xoay khoá, đổi quyền,
thu hồi từng máy, xoá gỡ-trên-máy-trước. Xác thực **hai chiều** bằng HMAC: lõi
chứng minh biết khoá trước (`xac_thuc_loi`), agent chứng minh sau
(`xac_thuc_agent`); chống phát lại bằng nonce dùng-một-lần và cửa sổ thời gian
(mặc định 120 giây); mọi khung lệnh/kết quả sau đó mang MAC bằng khoá-phiên suy
ra từ HMAC. Tập lệnh là **TẬP ĐÓNG** — đọc/ghi tệp trong allowlist, thông tin hệ
thống bằng lệnh cố định của agent, nguồn, ghi màn hình (từng nhóm quyền mặc định
TẮT, kiểm hai lớp trùng nhau lõi + agent); **không port** `exec`/`kill` của c2a
(lệnh shell tuỳ ý / tắt tiến trình tuỳ ý). Kết quả từ agent là **dữ liệu không
tin**: cắt ở trần (mặc định 20.000 ký tự), bọc `{nguon_ngoai: true, khong_tin:
true}`. Mọi thực thể `rui_ro_mac_dinh: "nguy_hiem"` nên mọi lệnh qua phê duyệt
của lõi (quản trị cần `xac_nhan: true`, khách vào hàng chờ `202`). Mặc định TẮT
(trường cấu hình `bat`). Mã nguồn: `modules/maytram/` (thuần thư viện chuẩn).
Hạng: `A` (mã của dự án). Tiền tố thực thể: `maytram`.

**Cần gì.**
- Một máy trạm chạy agent tương thích giao thức trong `modules/maytram/phien_agent.py`
  (agent GIẢ dùng cho test nằm trong `modules/maytram/agent_gia.py`).
- Khoá agent của chính máy đó: sinh bằng hành động `dang_ky` trên thực thể
  `maytram.dang_ky`, trả đúng một lần.
- Mạng: agent kết nối TỚI địa chỉ agent do lõi công bố (lõi không gọi ra).
- RAM/đĩa: chưa đo.

**Cách cài.**

1. Xem thông báo: `curl -s -H "Authorization: Bearer $K" $W/api/modules/thong-bao` — có `"id": "maytram"`.
2. Tải về: `curl -s -X POST -H "Authorization: Bearer $K" $W/api/nguon-git/cai/maytram`
3. Cài cấu hình: `POST /api/modules/maytram/cai` với thân
   `{"cau_hinh": {"bat": "true"}}` (cửa sổ thời gian/trần đầu ra giữ mặc định).
4. Đăng ký máy: gọi hành động `dang_ky` trên thực thể `maytram.dang_ky`
   `{"ten_may": "may-van-phong-1", "duong_dan": ["/du-lieu"]}` — lưu khoá trả về
   (chỉ hiện lần này), nhập khoá vào agent trên máy trạm.

**Giới hạn.**
- Điểm gắn truyền tải (kênh hai chiều cho agent) trong lõi CHƯA có: module nhận
  bất kỳ đối tượng kênh `gui`/`nhan` nào qua `QuanLyPhien.chay_kenh(kenh)`; hiện
  agent thật chưa có chỗ nối vào — bản này CHƯA dùng được với máy thật. Kiểm
  kết nối bằng agent GIẢ trong tiến trình.
- Chưa kiểm với máy trạm thật.
- Vá NV170-SUA (soát độc lập C1): module tự kiểm vai người gọi (chỉ
  `quan_tri`/`noi_bo`) ở cả hai thực thể, độc lập mức rủi ro lõi gán (M2);
  bắt tay nạp lại sổ trong khoá trước khi lập phiên + phiên giữ dấu vân khoá
  đối chiếu mỗi lệnh — xoay khoá/thu hồi/xoá giữa bắt tay vô hiệu khoá cũ
  (M1); trần đầu ra theo TỔNG ký tự toàn cấu trúc + độ sâu tối đa 6 tầng,
  `thuc_hien` không ném ngoại lệ vì kết quả agent (M3); `thoi_gian` bắt tay
  phải là số hữu hạn, kiểm trước nonce (M4); tên máy không trùng không gian
  tên của thực thể quản lý (M5); `doi_quyen bat=false` ngắt phiên đang sống
  ngay (M6).

---

### Module youtube — Máy phát YouTube/Zing chạy thẳng trong web2api (NV277)

**Mô tả.** Máy phát YouTube/Zing chạy THẲNG trong tiến trình web2api cho
Home Assistant (tích hợp `tritue_youtube_player`), KHÔNG cần container
dịch vụ phụ riêng và không cần c2a. HOÀN TOÀN RIÊNG với module
`youtube-phat` (module cũ, ĐÃ GỠ khỏi kho: nó chỉ là máy khách của dịch vụ phụ
`dich-vu/youtube-phat`, dịch vụ đó vẫn còn cho Home Assistant). Mã nguồn:
`modules/youtube/` (module) + khả năng lõi mới `app/duong_module.py`.

Máy chủ bản Rust khác ở một điểm: không nhúng yt-dlp, mà nhờ `dich-vu/youtube-phat` tìm bài và nhờ
module `home-assistant` phát ra loa. Hai trường `dia_chi` và `khoa_dich_vu` chỉ bản đó đọc; xem
`docs/RUST-MAY-CHU.md`.

**Khả năng lõi mới (module không tự gắn route).** Lõi sở hữu đường
riêng theo tiền tố `/m/<id>/api/...`, đăng ký TRƯỚC route tĩnh tab web
`/m/<id>/<tệp>` (nếu không route tĩnh GET sẽ nuốt mất đường API).
Module khai trong manifest `"duong_module": {"lan_chi": true}` và cài hai phương thức
`tich_hop(duong, phuong_thuc, query, than, goc) -> (mã, headers, nội dung)`
(`goc` = origin bên gọi đã dùng để tới lõi, để dựng URL tuyệt đối cho loa)
và `luong(ve, khoang, phuong_thuc) -> (mã, headers, nội dung)`.
- Đường integration `/m/<id>/api/integration/*` (GET/POST): xác thực bằng
  KHOÁ KHÁCH do chính lõi sinh (NV289; cùng cơ chế khoá phạm vi `mcp`:
  hiện một lần lúc tạo, lưu băm SHA-256, tắt/thu hồi được, khoá IP khi
  dò sai) — module KHÔNG có ô nhập khoá. Tạo ở «Bảo mật & người dùng» >
  «Khoá cho dịch vụ ngoài gọi vào»: người dùng tick module nào được dùng
  khoá, lưu thành phạm vi `tich_hop@<id module>` (khả năng `tich_hop` là
  khả năng nguy hiểm: khoá «*» và trần «*» của người dùng không bao gồm).
  Phạm vi ĐÃ LƯU phải toàn là `tich_hop@…` và chứa id module trong đường
  dẫn. Thiếu Bearer hoặc khoá sai/đã thu hồi → 401; khoá quản trị, khoá
  «*», khoá của module khác, hoặc khoá hợp lệ mà module không nằm trong
  phạm vi → 403; module không chạy/không khai đường → 404; dò khoá sai
  nhiều → 429. Thân POST tối đa 400_000 byte; JSON hỏng → 400.
- Đường luồng MỞ `/m/<id>/api/stream/<vé>` (GET/HEAD, loa không gửi
  được header): xác thực bằng vé ký có hạn, DÙNG LẠI `app/url_ky.py`
   của lõi (HMAC phủ GET + đường dẫn + query chuẩn hoá + hạn, mặc định 3600 giây — KHÔNG
  mang cơ chế HMAC riêng của dịch vụ cũ vào lõi). Vé giả/hết hạn →
  404 TRỐNG, không nêu lý do. HEAD dùng cùng vé GET, chỉ trả header.
  `stream_url` trả cho HA là URL TUYỆT ĐỐI (`<origin>/m/<id>/api/stream/…`,
  origin lấy từ Host mà HA đã dùng để gọi lõi): tích hợp HA bắt buộc có
  scheme + host, và loa tải thẳng URL đó.
- Giới hạn LAN cho cả hai nhóm đường: peer loopback/IP riêng/link-local
  KHÔNG kèm header chuyển tiếp (`X-Forwarded-For`, `CF-Connecting-IP`,
  `Forwarded`, `X-Real-IP`) → LAN thật. Có header chuyển tiếp mà peer không
  phải proxy lõi tin (loopback hoặc CIDR trong `WEB2API_TRUST_PROXY`) → đóng:
  đường hầm cloudflared nối từ IP riêng của gateway Docker nên Internet
  KHÔNG qua được dù `WEB2API_TRUST_PROXY` để trống, và khách tự gõ
  `X-Forwarded-For` = IP riêng cũng không qua. Peer tin cậy thì khách thật
  (duyệt XFF từ phải sang trái) và `CF-Connecting-IP` đều phải là IP riêng.
  Peer không phân tích được thì đóng (trừ chế độ test
  `WEB2API_TEST_CHO_PHEP_LOOPBACK=1`). Hệ quả: người dùng LAN truy cập
  web2api qua tên miền hầm (đi vòng ra Cloudflare) cũng bị chặn — HA dùng
  địa chỉ LAN trực tiếp.

**Đường integration của module youtube** (hợp đồng dịch vụ cũ, gốc
`/api/integration/*` nay nằm dưới `/m/youtube/api/`): `GET health`
(`capabilities` có `play`; `sources`: `youtube`, `zing`, `facebook`;
`playback_sources` có thêm `http`), `GET search`, `GET status`,
`GET history` (mỗi mục có `id` bằng `target`), `POST stop`, `POST session`
(`item.artist` lấy từ `channel` nếu chưa có),
`GET/POST playlists` (action list/create/rename/delete/add/remove/
move/export/import; mã chia sẻ `TTPL1.`), `POST session/outputs`,
`POST stream` (trả `stream_url` ký, `expires_in: 3600` và `media_content_type`
lấy từ nguồn đã giải, mặc định `audio/mpeg`; nguồn `http` trả `audio/mpeg`),
`POST play` (có thể chỉ gửi `target` là link YouTube),
`POST next/prev/seek`. Mọi phản hồi JSON kèm `Cache-Control: no-store`.

- **Lỗi và giới hạn.** `search` nhận `limit` từ 1 đến 30 (mặc định 20), `q` tối đa
  120 ký tự cho từ khoá, 2048 nếu có `://`; sai `q` hoặc `limit` → 400 `invalid_search_query`.
  Facebook chỉ tra bằng link. Mục tiêu sai → 400 `invalid_youtube_target`,
  `invalid_zing_target`, `invalid_facebook_target` hoặc `invalid_http_audio_target`;
  nguồn không hỗ trợ → 400 `unsupported_session_source` hoặc `unsupported_stream_source`.
  Danh sách đầu ra hoặc âm lượng sai → 400 `invalid_output_entity_ids` hoặc `invalid_volume_level`.
- **Tua.** `POST seek` nhận `giay` hoặc `position` (giây hữu hạn, không âm;
  sai → 400 `invalid_seek_position`). Tại hoặc quá thời lượng, vị trí được kẹp
  tới cuối và `seek_url` là `null`. Trước cuối bài, module trả `seek_url` với
  `t` nằm trong query đã ký (sửa/bỏ `t` → 404 trống). Vị trí nằm trong vé RAM;
  link nguồn chỉ được giải khi mở vé. `Range` của khách được ưu tiên; nếu không
  có, byte bắt đầu xấp xỉ `round(t / thời_lượng × tổng_byte)` (chưa dùng `sidx`).
  Module có chữ ký `luong(ve, khoang, phuong_thuc, tua_giay=None)`;
  lõi vẫn gọi ba đối số, dùng nguyên cơ chế ký và định tuyến sẵn có.
- Nếu `POST stream` đang giải nguồn và đồng thời có lệnh dừng, việc cấp vé bị
  hủy và trả 409 `stream_stopped`; không tạo vé mới sau stop.
- **Dừng.** Thân rỗng dừng tất cả. Nếu chỉ gửi `expected_revision`, so với phiên
  hiện tại còn sống; lệch revision trả 200 với `stopped: false`.

**«Dừng là dừng hẳn» (giữ nguyên luật dịch vụ cũ).** Phiên chỉ ở RAM
(không ghi đĩa); `dung()`/stop xoá phiên + vé luồng, đặt cờ dừng;
iterator luồng đang chạy thấy cờ thì dừng ngay, không mở thêm request
lên nguồn, không tự phát lại sau restart. Rơ-le: nguồn đứt giữa chừng
thì nối lại tối đa 5 lần (chờ 0,5/1/2/2/2 giây) từ ĐÚNG byte đã gửi;
403/404/410 thì quên link cũ, giải lại rồi mới tính lần thử; kiểm
`Content-Range` (phải cùng tổng cỡ, bắt đầu đúng offset — sai thì tính
1 lần thất bại, không gửi byte nào). Rơ-le không tự theo chuyển hướng;
đóng phản hồi `3xx` và tính một lần thất bại. Hết lần thì NGẮT (không lấp rác,
không chuyển bài — chuyển bài là việc của HA). Trần: tối đa 2 lần
trích xuất/tìm kiếm cùng lúc (quá 30 giây chờ → 502 `busy`); bộ nhớ
đệm vé luồng tối đa 256 mục.

**Trích xuất.** YouTube: tìm qua yt-dlp `ytsearch`, giải link âm thanh
qua yt-dlp (format chỉ-âm-thanh tốt nhất, rồi format tốt nhất có âm
thanh), nạp lười — thiếu gói → 502 rõ. Zing: tìm qua endpoint gợi ý
công khai (giống dịch vụ cũ: chỉ nhận entry type=1, status=1,
privacy=1, playStatus=2, link `https://...zingmp3.vn/bai-hat/...`),
trần phản hồi 1 MiB. Bộ giải luồng Zing chưa chuyển → 502 `resolve_source_unavailable`.
Facebook giải luồng qua yt-dlp, chỉ nhận luồng từ `fbcdn.net`; chưa thử với
Facebook thật. Mọi URL do khách đưa
(mục tiêu http) qua `app/tu_xa.kiem_url_lan` (bộ kiểm SSRF chung, không
viết bộ kiểm thứ hai). KHÔNG có logic vượt/né/giải chống bot: nguồn
đòi đăng nhập/xác minh → lỗi rõ 502.

**Trỏ Home Assistant sang (khi chủ máy chuyển).** URL gốc mới là gốc
của lõi web2api (ví dụ `http://<máy>:3031`, KHÔNG còn `/yt` và không
còn cổng dịch vụ 8713, nhưng module phục vụ dưới tiền tố `/m/youtube`, nên
URL gốc nhập vào HA là `http://<máy>:3031/m/youtube`); khoá là khoá khách
phạm vi `tich_hop@youtube` tạo ở «Bảo mật & người dùng» (không phải khoá quản
trị, không phải token cũ của dịch vụ phụ).
Dữ liệu bền của module: `<WEB2API_DATA>/du_lieu/youtube/playlists.json` và `history.json`
(dạng `{"playlists": [...]}` / `{"history": [...]}`, thư mục 0700, tệp 0600; phiên và vé luồng
chỉ ở RAM). Danh sách phát hiện là TẬP CON của dịch vụ cũ (tạo/đổi tên/xoá/thêm/bớt/đổi chỗ
mục; chưa nhập từ liên kết hay mã chia sẻ `TTPL1.`), nên KHÔNG chép nguyên `playlists.json` từ
c2a khi chưa kiểm HA hiển thị đúng; KHÔNG chép khoá cũ. c2a vẫn phục vụ HA cho tới khi chủ máy chuyển và kiểm xong.

**Cần gì để chạy thật.** Một khoá khách phạm vi `tich_hop@youtube` (không có
trường cấu hình nào trong module). Gói
yt-dlp/yt-dlp-ejs/deno trong ảnh lõi — xem đề xuất Dockerfile/
requirements trong báo cáo NV277 (chỉ ở nhánh, chủ kho duyệt mới
dựng; chưa đo kích thước ảnh/RSS ở môi trường làm việc vì không có
docker). Hạng: `B`.

**Giới hạn.**
- **Chưa thử với YouTube/Facebook, loa hay Home Assistant thật**; kiểm thử dùng nguồn giả cục bộ.
- Chưa đo RSS khi 2 trích xuất cùng lúc, chưa đo kích thước ảnh tăng
  bao nhiêu MB — chủ kho đo khi dựng ảnh thật rồi quyết có tăng
  `mem_limit` 1g / `pids_limit` 100 không.

### Module tuya — Tuya (thiết bị nhà, đám mây + LAN)

**Mô tả.** Thiết bị Tuya theo chuẩn C1 (`thuc_the` / `trang_thai` / `thuc_hien`), hai đường: **đám mây** qua Tuya Open API (ký HMAC-SHA256, danh sách thiết bị phân trang, thuộc tính shadow, gửi lệnh) và **LAN** qua giao thức cổng 6668 tự viết bằng thư viện chuẩn + `cryptography` (khung `0x000055AA`, AES-128-ECB bằng `local_key`, CRC32) — không thêm thư viện Tuya bên thứ ba. Port từ c2a (`services/tuya_nha.py`, `services/tuya_local.py`, commit d879b03): công thức ký, bảng vùng, bản đồ ngành và các bài học đo thật (lỗi giải mã = local_key đã đổi; thiết bị pin không mở cổng LAN) chép nguyên. Mã nguồn: `modules/tuya/`. Tiền tố: `tuya`. Hạng: `A`.

**Vòng sửa NV157 (sau soát độc lập B).** Ngành quyết ở một cửa: ngành đám mây thắng ngành LAN tự khai; thiết bị từng bị đám mây báo ngành cấm thì cấm suốt phiên kể cả khi đám mây mất kết nối; đám mây có cấu hình nhưng không liệt kê được thì thiết bị LAN đóng điều khiển trong lượt đó; thiết bị trùng mã đám mây + LAN chỉ phát một thực thể. Hành động `dat_*` khai JSON Schema chuẩn (min/max/enum từ đặc tả thiết bị) và `thuc_hien` kiểm lại kiểu + khoảng trước khi gửi. `cong` LAN khai sai (không phải số nguyên 1–65535) thì mục bị bỏ qua và sức khoẻ báo lỗi cấu hình. Thiết bị LAN thiếu `local_key` tự lấy qua đám mây; trạng thái LAN hỏng rơi về đám mây; lệnh điều khiển cmd 7 nhận khung ACK chỉ có mã trả (mã 0 = thành công).

**Cần gì.**
- Đám mây: Access ID + Access Secret của một dự án Tuya IoT (iot.tuya.com → Cloud → Development → dự án → Overview). `vung` phải đúng vùng tài khoản lúc đăng ký app Tuya (america/europe/china/india/west-america/west-europe). Máy chủ chỉ được phép là đúng 6 miền Tuya Open API (kiểm cấu trúc trong `dam_may.kiem_mien_tuya`), gọi qua `TransportGhimIp` của lõi (ghim IP đã kiểm, chống DNS rebinding).
- LAN: mã thiết bị + IP riêng trong mạng nhà khai tường minh trong `thiet_bi_lan` (JSON); `local_key_lan` một dòng một khoá cùng thứ tự (module tự lấy `local_key` qua đám mây khi đã khai Access ID/Secret; hoặc chủ máy cung cấp). IP công cộng/loopback/link-local đều bị từ chối lúc cài và lúc nối.
- RAM/đĩa thêm: chưa đo (khai `null` trong manifest).
### Module openaicodex — OpenAI Codex (đăng nhập OAuth)

**Mô tả.** Đăng nhập OAuth PKCE vào tài khoản Codex của chính người dùng,
lưu token trong kho riêng mã hoá của lõi, tự làm mới token, theo dõi hạn mức,
và chat qua Codex Responses API của chatgpt.com (khác `chatgpt-web` ở chỗ
đây là luồng OAuth chính thức của Codex CLI — client
`app_EMoamEEZ73f0CkXaXp7hrann` — chứ không phải Bearer <redacted> token dán từ
tab web). Mã nguồn: `modules/openaicodex/`. Tiền tố model: `openaicodex`.
Hạng: `A` (trường `hang` là bắt buộc trong `manifest.json`: "A" = chủ máy đã
đọc hết mã + ghim SHA; "B" = mã của người khác, chạy ngoài lõi; hang là lời
khai của tác giả; máy chủ có quyền coi module bên thứ ba là B bất kể lời khai).

**Cần gì.**
- Một tài khoản ChatGPT/Codex của người dùng (đăng nhập bằng trình duyệt qua
  luồng OAuth của module; không cần khoá API).
- Mạng ra tới `auth.openai.com` (đổi mã, làm mới token) và `chatgpt.com`
  (Codex Responses API, `/wham/usage`) — khớp `tai_nguyen.mang_ra` trong manifest.
- RAM/đĩa thêm: chưa đo.

**Cách cài.**

1. Xem thông báo: `curl -s -H "Authorization: Bearer $K" $W/api/modules/thong-bao` — có `"id": "openaicodex"`.
2. Tải về: `curl -s -X POST -H "Authorization: Bearer $K" $W/api/nguon-git/cai/openaicodex`
3. Cài đặt cấu hình (có thể để trống rồi đăng nhập bằng OAuth sau):

   ```bash
   curl -s -X POST -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
     -d '{"cau_hinh": {}}' \
     $W/api/modules/openaicodex/cai
   ```

4. Đăng nhập: dùng đường thiết bị (chỉ quản trị) — bắt đầu luồng:
   `POST /api/thiet-bi/openaicodex.dang-nhap/hanh-dong` với thân
   `{"hanh_dong": "bat_dau_dang_nhap", "tham_so": {}, "xac_nhan": true}` →
   nhận `auth_url`, mở trong trình duyệt; xong thì gọi lại với
   `{"hanh_dong": "dan_callback", "tham_so": {"url_callback": "<URL callback đầy đủ>"}, "xac_nhan": true}`
   (hoặc để trống `url_callback` nếu trình duyệt đã gọi về bộ nghe
   `127.0.0.1:1455` trên cùng máy — bộ nghe tự đóng sau khi xong).

**Cấu hình.**

| Trường | Bắt buộc | Ý nghĩa |
|---|---|---|
| `dich_vu_url` | Có | Địa chỉ HTTP của dịch vụ youtube-phat: IP LAN của máy chạy dịch vụ hoặc tên container Docker (KHÔNG dùng 127.0.0.1 — bị chặn khi cài, NV181). |
| `khoa_dich_vu` | Có | Khoá Bearer của dịch vụ (tệp `integration_token`); lưu riêng 0600, bị chặn khỏi log, mọi nơi chỉ thấy dạng che `…abcd`. |
| `refresh_token` | Không | Danh sách bí mật: mỗi dòng một refresh_token để thêm tài khoản trực tiếp mà không cần luồng OAuth — lấy từ phiên Codex đã đăng nhập trước đó. Lưu riêng trong kho bí mật, chỉ hiện dạng che, không bao giờ hiện lại. |
| `co_so_url` | Không | Địa chỉ gốc thay cho `https://chatgpt.com` — CHỈ dùng cho kiểm thử với máy chủ giả; kiểm chống SSRF bằng `app/tu_xa.py`. |

**Ví dụ dùng.**

```bash
curl -s -H "Authorization: Bearer $K" $W/api/modules/youtube-phat/suc-khoe
# → {"ok": true, "dich_vu_url": "http://192.168.1.10:8713", "trang_thai": "ok", "khoa": "…abcd"}
```

**Đợt C — giao diện web.** Module khai `tab_web` (`{"nhan": "YouTube phát",
"trang": "web/index.html"}`) nên khi đã cài có tab riêng ở `/m/youtube-phat/`
(HTML tĩnh theo khung, một cột, điện thoại là chính); gỡ module thì tab biến
mất. Tab gọi 10 hành động của module qua đường lõi
`POST /api/thiet-bi/<thực thể>/hanh-dong` (chuẩn C1, không sửa
lõi; NV181: hành động đọc qua `youtube_phat.xem` rủi ro `doc`, điều
khiển qua `youtube_phat.dieu_khien` rủi ro `ghi`): `tim` (YouTube/Zing + chép mã), `phat_len_loa` (chọn loa/tivi từ module
home-assistant qua `GET /api/thiet-bi`), `dung_phien` (dừng hẳn), `trang_thai`,
`danh_sach_playlist` (chép id) + `nhap_ma_chia_se` (`TTPL1.`), `lay_khoa` (chép
token HA khi bấm có chủ đích), `bai_ke`/`bai_truoc`/`tua` (đợt D4 — dịch vụ
thêm `POST /api/integration/next`, `/prev`, `/seek` với khoá tuần tự và
`?t=<giây>` ở luồng). Vì thêm `tinh_nang`, lần đầu quản trị xác nhận
thực thể một lần ở Hệ thống → Thiết bị (SEC-004f). Ẩn chờ lõi: «Nghe trên máy
này» (CSP `media-src` chặn luồng khác origin), «Video nhúng» (CSP `frame-src`
chặn youtube.com). Thêm `tab_web`
là thêm quyền (NV15b) — cập nhật module cần duyệt 409 một lần.

**Sự cố thường gặp.**
- `{"ok": false, "loi": "chưa kết nối được: ..."}` — sai địa chỉ/khoá hoặc
  container dịch vụ chưa chạy (không ném, không lộ khoá trong `loi`).
- `dia_chi_dich_vu_khong_hop_le` lúc cài — địa chỉ trỏ vào dải bị chặn (SSRF).

**Giới hạn.**
- **CHƯA kiểm với dịch vụ thật** (dịch vụ do đợt A viết song song; test ở đây
  dùng máy chủ giả); chưa đo RAM/đĩa thêm.
- `thuc_the()` chỉ mô tả (URL gốc để dán vào Home Assistant + khoá che);
  không liệt kê công cụ giả — phát/dừng/chuyển bài do dịch vụ và tích hợp
  Home Assistant đảm nhiệm.
| `access_id` | Không (bắt buộc khi dùng đám mây) | Access ID (Client ID) của dự án Tuya IoT. |
| `access_secret` | Không (bắt buộc khi dùng đám mây) | Bí mật — chỉ dùng làm khoá ký HMAC, lưu kho bí mật 0600, không vào log/phản hồi. |
| `vung` | Không | Mặc định `america`. Sai vùng là mọi lời gọi báo «cross-region». |
| `thiet_bi_lan` | Không | JSON danh sách `[{"id","ip","ten"?,"nganh"?,"cong"?}]`; cổng mặc định 6668. |
| `local_key_lan` | Không | Bí mật, danh sách theo từng dòng, cùng thứ tự với `thiet_bi_lan`; chỉ giữ trong RAM. |
| `cho_phep_dieu_khien` | Không | Mặc định `tat` = chỉ đọc. `bat` mới cho điều khiển ngành an toàn nhỏ. |

**Luật nhà (cấu trúc, không theo tên).** Khoá cửa / ổ khoá / hộp an toàn / bếp / bình nóng lạnh (mã ngành videolock, jtmspro, ms, mk, bxx, dcl, kx, rs) **không bao giờ** có hành động ghi — thực thể `tinh_nang` rỗng, rủi ro `nguy_hiem`, và `thuc_hien()` kiểm lại lần nữa. Ngành lạ cũng `nguy_hiem` không hành động (fail-closed). Trạng thái ưu tiên LAN khi thiết bị có khai LAN và trả lời được; đám mây báo `hop_le=false` khi thiết bị ngoại tuyến.

**Sự cố thường gặp.**
- «sign invalid» — Access Secret sai hoặc đồng hồ hệ thống lệch giờ.
- «cross-region» — `vung` không khớp vùng tài khoản lúc đăng ký.
- «local_key đã đổi» khi đọc LAN — ghép nối lại thiết bị làm Tuya đổi khoá; lấy khoá mới qua đám mây rồi cập nhật cấu hình.
- Dò/thiết bị LAN rỗng — nhà chỉ có thiết bị pin (khoá, gateway Zigbee) không mở cổng 6668: trạng thái bình thường.

**Giới hạn.**
- **Chưa kiểm với thiết bị Tuya thật** — toàn bộ kiểm bằng máy chủ Tuya đám mây giả (MockTransport, kiểm chữ ký như thật) và thiết bị LAN giả trên loopback; dò quảng bá UDP chỉ kiểm ở tầng phân tích gói vì hộp cát chặn UDP. Giao thức LAN mới hỗ trợ bản 3.1/3.3 (chưa có 3.4/3.5 dùng khoá phiên HMAC).
- Chưa đo RAM/đĩa thật; chưa hiệu chuẩn hành động `dat_<code>` với thông số Enum phức tạp của thiết bị thật.

---

### Module chitieu — Sổ chi tiêu cá nhân theo hũ (JARS)

**Mô tả.** Sổ chi tiêu cá nhân: ghi khoản chi vào các «hũ» (JARS), xem ngân sách theo kỳ
lương, tự bù khi một hũ vượt hạn mức, cảnh báo chạm ngưỡng, thu nhập thêm / chi phí đặc biệt,
tạm ứng công ty và giải chi. Port từ c2a (`services/chi_tieu/` + `api/chi_tieu.py` @ d879b03;
nguồn gốc chi-tieu-mcp, Quiz99, MIT). Mã nguồn: `modules/chitieu/`. Tiền tố: `chi_tieu`.
Hạng: `B` (mã chuyển từ kho khác của chủ máy, chưa ghim SHA).

**Cần gì.**
- Không cần khoá hay tài khoản bên ngoài; không gọi mạng (khớp `tai_nguyen.mang_ra: []`).
- Dữ liệu: SQLite `<WEB2API_DATA>/du_lieu/chi-tieu/chi_tieu.db` (0600). RAM/đĩa thêm: chưa đo.

**Cách cài.**

1. Xem thông báo: `curl -s -H "Authorization: Bearer $K" $W/api/modules/thong-bao` — có `"id": "chitieu"`.
2. Tải về: `curl -s -X POST -H "Authorization: Bearer $K" $W/api/nguon-git/cai/chitieu`
3. Không có trường cấu hình bắt buộc — cài xong là dùng được.

**Cấu hình.** Không có trường cấu hình nào (bảng trống). Cấu hình SỔ (lương kỳ, ngày bắt đầu
kỳ, ngưỡng cảnh báo, các hũ) là dữ liệu của từng người dùng, đặt qua công cụ `luu_cau_hinh` /
`them_hu` / `sua_hu`, không nằm trong cấu hình module.

**Ví dụ dùng.** Công cụ qua API thiết bị của lõi (thực thể công cụ của module):
`chi_tieu.doc` (chỉ đọc: `xem_ngan_sach`, `xem_lich_su`, `thong_ke`, `de_xuat`,
`xem_canh_bao`, `xem_cong_ty`, `xem_hu`) và `chi_tieu.ghi` (ghi: `ghi_chi`, `sua_chi`,
`xoa_chi`, `tach_chi`, `thu_nhap_them`, `chi_phi_dac_biet`, `sua_ky`, `xoa_ky`, `them_hu`,
`sua_hu`, `xoa_hu`, `luu_cau_hinh`, `cong_ty_tam_ung`, `cong_ty_chi`, `cong_ty_sua`,
`cong_ty_xoa`, `giai_chi`). Gọi: `POST /api/thiet-bi/chi_tieu.ghi/hanh-dong` với thân
`{"hanh_dong": "ghi_chi", "tham_so": {"hu": "Thiết Yếu", "so_tien": 50000, "ghi_chu": "cơm trưa"}}`
(cần phạm vi `thiet_bi:ghi`; thực thể phải được xác nhận trước theo SEC-004f). Mỗi danh tính
đăng nhập có sổ riêng — công cụ không nhận `so_id`, người này không chạm được sổ người kia.
Khoản làm vượt tổng ngân sách kỳ trả về `can_xac_nhan: true` và chưa ghi; chỉ ghi khi gọi lại
với `xac_nhan_vuot_tong: true`.

**Sự cố thường gặp.**
- `du_lieu_hong` — tệp SQLite bị hỏng; module không ghi đè tệp, khôi phục từ bản sao lưu thủ
  công của thư mục dữ liệu (dữ liệu module chưa nằm trong bản sao lưu của lõi).

**Giới hạn.**
- Chưa kiểm với dữ liệu thật của nhà.
- Chưa port phần đọc thư báo biến động (c2a `email_chi.py`): phụ thuộc module `email`
  (NV125/NV154, chưa gộp vào main) — điểm nối đã ghi trong `modules/chitieu/README.md`.
- Chưa có trang `tab_web` riêng; thao tác qua công cụ C2.

---

### Module rclone — Cầu nối lưu trữ đám mây qua rclone (NV161)

**Mô tả.** Cầu nối liệt kê, đọc, tải về, tải lên, xoá, chuyển tệp trên 150+
backend của trình rclone (Google Drive, S3/R2, OneDrive, WebDAV, SFTP…) bằng
cách gọi dịch vụ `dich-vu/rclone` — rclone v1.75.2 chạy trong container riêng
(HTTP nội bộ, tập lệnh đóng 16 op, đường cục bộ `resolve()` dưới thư mục làm
việc, không bao giờ qua shell, hết giờ 30/600 s; tạo remote luôn `--obscure --`).
Khác c2a ở chỗ không nhúng nhị phân vào ảnh lõi. Mã nguồn:
`modules/rclone/` (module) + `dich-vu/rclone/` (dịch vụ: `server.py` thư viện
chuẩn, `Dockerfile` riêng ghim digest ảnh nền + SHA-256 rclone từng kiến trúc).
Tiền tố thực thể: `rclone`. Hạng: `B` (mã tự viết, nhưng chạy nhị phân rclone
của bên thứ ba ngoài lõi).

**Cần gì.**
- Container `rclone-bridge` đang chạy (xem `dich-vu/rclone/README.md` từng
  bước: build ảnh, chạy với mạng nội bộ + công bố `127.0.0.1:8702`, khoá
  `RCLONE_KHOA`, volume `/data` riêng cho `rclone.conf`).
- Các kho đám mây: cấu hình rclone nằm ở dịch vụ (`rclone.conf` 0600 trên
  volume); module không giữ token truy cập.
- Mạng nội bộ tới dịch vụ (mặc định `http://127.0.0.1:8702`); địa chỉ lúc cài
  kiểm SSRF ở module (loopback/mạng nội bộ được, link-local chặn).
- RAM/đĩa: chưa đo (điền `null` theo khuôn).

**Cách cài.**

1. Xem thông báo: `curl -s -H "Authorization: Bearer $K" $W/api/modules/thong-bao` — có `"id": "rclone"`.
2. Tải về: `curl -s -X POST -H "Authorization: Bearer $K" $W/api/nguon-git/cai/rclone`
3. Cài cấu hình: `POST /api/modules/rclone/cai` với thân
   `{"cau_hinh": {"dich_vu_url": "http://127.0.0.1:8702",
   "khoa_dich_vu": "<khoa>", "ghi_bat": "0"}}` — lõi kiểm địa chỉ chống SSRF
   trước khi lưu.
### Module tien-ich-doi-song — Tiện ích đời sống (bản tin, chỉ đường, vùng radar, dấu câu)

**Mô tả.** Bốn tiện ích đời sống theo chuẩn C2 `thiet_bi` (NV165), port từ mã c2a
(commit `d879b03`): (1) *bản tin tóm tắt* — công cụ `tin_tuc_*` xếp hàng mục tin theo
nguồn (chống trùng theo mã mục), trả bản tổng hợp theo mốc giờ mỗi ngày bắn một lần;
(2) *chỉ đường* — công cụ `chi_duong_*` tra địa điểm và định tuyến qua Nominatim /
OpenStreetMap và OSRM (dịch vụ công khai, không khoá, thay cho đường cào Google
không chính thức của c2a — đường đó KHÔNG port, chờ chủ máy quyết); (3) *vùng khoảng
cách* — công cụ `vung_*` tự học ngưỡng «trong/ngoài» của radar đo khoảng cách từ dữ
liệu lịch sử đã thu thập; chưa học đủ thì luôn trả «có mặt» (không bao giờ báo trống
sai); (4) *dấu câu* — công cụ `dau_cau_*` kiểm tra văn bản thiếu dấu câu và chia lô
cho phục hồi dấu câu lời thoại (lớp gọi mô hình thuộc tầng tro-ly, module chỉ phơi
phần thuần). Mã nguồn: `modules/tien-ich-doi-song/`. Tiền tố: `tienich`. Hạng: `A`
(trường `hang` là bắt buộc trong `manifest.json`: "A" = chủ máy đã đọc hết mã + ghim
SHA; hạng là lời khai của tác giả).

**Cần gì.**
- Không cần khoá nào: Nominatim/OSRM miễn phí không API key. Chính sách dùng hợp lệ:
  User-Agent khai rõ `web2api-tienich/0.1 (tien-ich-doi-song)`; tra tối đa 5 kết quả.
- Mạng ra: `nominatim.openstreetmap.org`, `router.project-osrm.org`, `www.google.com`
  (chỉ khi người dùng dán link ghim Maps rút gọn: giải chuyển hướng, đích cuối phải
  vẫn là máy chủ Google). Khớp `tai_nguyen.mang_ra` trong manifest.
- RAM/đĩa thêm: chưa đo (ghi «chưa đo»).
- Máy tính (`tienich.may_tinh`, mức đọc): `tinh` tính biểu thức số, `tra_no` trả nợ góp đều hằng tháng, `tich_luy` tích luỹ lãi kép; tính thuần trong máy, không mạng và không phụ thuộc `bat_tim_duong`.

**Cách cài.**

1. Xem thông báo: `curl -s -H "Authorization: Bearer $K" $W/api/modules/thong-bao` — có `"id": "tien-ich-doi-song"`.
2. Tải về: `curl -s -X POST -H "Authorization: Bearer $K" $W/api/nguon-git/cai/tien-ich-doi-song`
3. Cài: `curl -s -X POST -H "Authorization: Bearer $K" $W/api/modules/tien-ich-doi-song/cai -H "Content-Type: application/json" -d '{"cau_hinh": {"bat_tim_duong": "1"}}'`
   "khoa_dich_vu": "<khoa>", "ghi_bat": "0", "thu_muc_len": ""}}` — module
   kiểm địa chỉ chống SSRF trước khi lưu (chỉ loopback/mạng nội bộ; địa chỉ
   công khai bị chặn, kiểm ở cả lúc cài và lúc nạp).

**Cấu hình.**

| Trường | Bắt buộc | Ý nghĩa |
|---|---|---|
| `dich_vu_url` | Không | Địa chỉ HTTP nội bộ của dịch vụ dich-vu/rclone (mặc định `http://127.0.0.1:8702`). Chỉ loopback/mạng nội bộ. |
| `khoa_dich_vu` | Có | Khoá Bearer ≥ 24 ký tự của dịch vụ; TỰ ĐẶT khi chạy container; lưu riêng, không API nào trả lại, bị chặn khỏi log. |
| `ghi_bat` | Không | Bật hành động ghi/xoá (`gui_len`, `chuyen_tep`, `xoa`, `xoa_remote`, `them_remote`, `config_ghi`, `drive_exchange`, `luu_khoa_json`); mặc định tắt (`"0"`). |
| `thu_muc_len` | Không | Thư mục trên máy chạy web2api mà `gui_len` được đọc tệp để tải lên; để trống = `gui_len` tắt. |

**Thực thể và hành động.** Mỗi thực thể ĐÚNG một mức rủi ro (lõi tính rủi ro
theo thực thể): thực thể `nguy_hiem` luôn đòi xác nhận từng lần, kể cả sau
khi quản trị đã xác nhận thực thể.

| Thực thể | Hành động | Rủi ro |
|---|---|---|
| `rclone.doc` | `liet_ke`, `doc_chu`, `tai_ve`, `remotes`, `kiem_tra`, `config_xem`, `drive_start` | `doc` |
| `rclone.ghi` | `gui_len`, `chuyen_tep` | `ghi` (cần `ghi_bat`) |
| `rclone.xoa` | `xoa`, `xoa_remote` | `nguy_hiem` (cần `ghi_bat`) |
| `rclone.cau_hinh` | `them_remote`, `config_ghi`, `drive_exchange`, `luu_khoa_json` | `nguy_hiem` (cần `ghi_bat`) |

`gui_len` nhận `duong_dan_tep` (đường dẫn TRONG `thu_muc_len` trên máy chạy
web2api) — nội dung tệp không truyền qua tham số hành động (lõi trần 8 KB).
`config_xem` luôn trả cấu hình **đã che theo cấu trúc** (mặc định che mọi
giá trị); loại remote và tham số remote là bảng ĐÓNG ở dịch vụ (cấm `local`,
`sftp` kèm `ssh`, remote chồng…), áp cho cả `them_remote` lẫn `config_ghi`.
`config_ghi`/`drive_exchange` ghi hỏng thì dịch vụ giữ bản cũ.
`drive_start` + `drive_exchange` là luồng đăng nhập Google Drive bằng mã
cấp quyền (không cần dòng lệnh).

**Ví dụ dùng.**

```bash
curl -s -H "Authorization: Bearer $K" $W/api/modules/rclone/suc-khoe
# → {"ok": true, "ghi_bat": false, "dich_vu_url": "http://127.0.0.1:8702"}
```

**Sự cố thường gặp.**
- `{"ok": false, "loi": "chua_bat_ghi"}` — hành động ghi/xoá khi `ghi_bat` tắt
  (mặc định tắt); bật `ghi_bat` = `"1"`.
- `{"ok": false, "loi": "dich_vu_khong_noi_duoc"}` — container dịch vụ chưa chạy
  hoặc sai khoá/địa chỉ (đóng khi lỗi, không lộ chi tiết).
- `khoa_dich_vu_qua_ngan` lúc cài — khoá < 24 ký tự.
- `dia_chi_dich_vu_khong_hop_le` — địa chỉ trỏ vào dải bị chặn (công khai,
  link-local, 6to4…) hoặc URL đã lưu bị chặn lúc nạp.
- `chua_khai_thu_muc_len` / `duong_dan_ngoai_thu_muc_len` — `gui_len` khi chưa
  khai `thu_muc_len`, hoặc `duong_dan_tep` nằm ngoài thư mục đó.

**Giới hạn.**
- Chưa kiểm với dịch vụ đám mây thật (chỉ nhị phân giả); chưa đo RAM/đĩa
  container phụ; chưa dựng ảnh Docker thật trong hộp cát (không có daemon).
- `tai_ve`/`gui_len` ≤ 25 MB (trần ở cả dịch vụ lẫn module); `doc_chu` ≤ 2 MB
  văn bản. Nội dung tệp không đi qua tham số hành động (lõi trần 8 KB).
- Cấu hình rclone là bề mặt nhạy cảm nhất: volume `/data` không nên sao lưu
  chung hay chia sẻ.
curl -s -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
  -d '{"model": "openaicodex/gpt-5.5", "messages": [{"role": "user", "content": "Xin chào"}]}' \
  $W/v1/chat/completions
```

Model: `openaicodex/gpt-5.5` (mặc định), `openaicodex/gpt-5` (suy từ bản
tham khảo chatgpt2api; tên lạ → `400`, không âm thầm chạy model khác).

**Sự cố thường gặp.**
- `503 chua_co_tai_khoan` — chưa có tài khoản nào dùng được: đăng nhập qua
  hành động thiết bị ở bước 4 hoặc dán `refresh_token` lúc cài.
- Tài khoản ở trạng thái `gioi_han` — đã chạm hạn mức gói; tự hoạt động lại
  khi qua mốc hồi phục nhà cung cấp báo (`x-codex-primary-reset-at`), làm mới
  token không xoá được hạn mức gói.
- Tài khoản `vo_hieu` sau 3 lần 401 liên tiếp hoặc khi refresh token hết
  hiệu lực (`invalid_grant`/`refresh_token_reused`…): đăng nhập lại.
- Tài khoản `deactivated` — OpenAI đã vô hiệu hoá tài khoản: ngừng tự thử
  lại, chờ quản trị chọn hành động `giu_tai_khoan` hoặc `xoa_tai_khoan`.

**Giới hạn.**
- CHƯA kiểm với tài khoản Codex thật (kiểm bằng máy chủ OAuth/Codex giả).
- Không tự khôi phục tài khoản bằng trình duyệt/captcha-solver và không có
  lệnh chat «xóa <email>/giữ <email>» như bản tham khảo — duyệt deactivated
  qua hành động thiết bị.
- Hạn mức chỉ ghi nhận từ dữ liệu nhà cung cấp thật sự trả (header
  `x-codex-*`, `/wham/usage`); không bịa số.

---

### Module hoa-don — Đối chiếu hoá đơn điện tử với bảng danh mục (NV162)

**Mô tả.** Hai công cụ rủi ro `doc` qua một thực thể `hoa_don.cong_cu`
(loại `cong_cu`): `doc_hoa_don` đọc hoá đơn điện tử XML (bản gốc pháp lý —
Nghị định 123/2020, Thông tư 78/2021 — tìm thẻ theo TÊN ở mọi tầng, không theo
đường lồng vì các nhà phát hành đặt `TToan` không thống nhất) hoặc văn bản
Markdown đã trích từ PDF; `doi_chieu_hoa_don` đối chiếu với bảng danh mục,
báo dòng khớp/lệch (số lượng, đơn giá, thành tiền, đơn vị), dòng chỉ có một
bên, và tự kiểm phép tính trên hoá đơn (số lượng × đơn giá − chiết khấu =
thành tiền; tổng dòng = tổng chưa thuế; chưa thuế + thuế = thanh toán).
Danh mục đều lệch hoá đơn đúng tỉ lệ (1 + thuế suất) ở mọi dòng thì báo là
«danh mục ghi giá đã gồm thuế». Port từ c2a `services/hoa_don.py` (commit
`d879b03`), chỉ đổi lớp kết nối/khuôn module: KHÔNG pandas, KHÔNG đọc tệp
theo đường dẫn, KHÔNG lưu trạng thái; mã nguồn: `modules/hoa-don/`. Tiền tố:
`hoa_don`. Hạng: `B`.

**Cần gì.** Không khoá, không tài khoản, không dịch vụ phụ, không mạng ra
ngoài, không trường cấu hình. Người dùng/trợ lý cung cấp lúc gọi công cụ:
nội dung XML gốc của hoá đơn (chắc hơn bản in PDF) hoặc văn bản Markdown đã
trích từ PDF; danh mục dạng mảng dòng đã đọc (dòng đầu là tiêu đề: tên hàng,
số lượng, đơn giá, thành tiền) hoặc tệp `.xlsx` dạng base64. Tài nguyên thêm:
chưa đo.

**Cách cài.**

1. Xem thông báo: `curl -s -H "Authorization: Bearer $K" $W/api/modules/thong-bao` — có `"id": "hoa-don"`.
2. Tải về: `curl -s -X POST -H "Authorization: Bearer $K" $W/api/nguon-git/cai/hoa-don`
3. Không cần cấu hình (`truong_cau_hinh` rỗng); cài xong công cụ hiện ngay.

**Cấu hình.** Không có trường nào.

**Ví dụ dùng.** Người dùng nói với trợ lý: «Đối chiếu hoá đơn này với danh
mục giúp tôi» và đưa hai tệp; trợ lý gọi `doi_chieu_hoa_don` với
`{"xml": "<HDon>…</HDon>", "xlsx_base64": "UEsDB…"}` (hoặc `"danh_muc"` là
mảng dòng) và nhận về báo cáo Markdown mang `nguon_ngoai: true`.

**An toàn đầu vào.** Hoá đơn/bảng là dữ liệu không tin. XML: từ chối
`<!DOCTYPE`/khai báo ENTITY (chống nổ thực thể qua expat), trần 2.000.000
byte, sâu 64 tầng, 200.000 phần tử; mẫu lạ (không `DSHHDVu/HHDVu`) → báo
«không đọc được», không đoán. `.xlsx`: zipfile với trần nén 10 MB / tổng
giải nén 20 MB / một tệp con 5 MB / tỉ lệ nén 100× / 2.000 mục / 5.000 dòng
/ 64 cột; chỉ đọc sheet đầu tiên; công thức không bao giờ thực thi (chỉ
dùng giá trị đã lưu; ô công thức không có giá trị lưu thì bỏ qua). Số
tiền/số lượng là **Decimal** (ba khuôn số Việt/Anh của c2a); MST giữ nguyên
chuỗi. Báo cáo cắt ở 80.000 ký tự; mỗi nhóm «chỉ một bên» liệt kê tối đa
200 tên.

**Sự cố thường gặp.**
- «không tìm thấy dòng tiêu đề…» — danh mục thiếu cột tên hàng hoặc thiếu hai
  trong ba cột số lượng/đơn giá/thành tiền; kiểm tiêu đề trong 30 dòng đầu.
- «không tìm thấy bảng hàng hóa trong văn bản» — Markdown trích từ PDF không
  có bảng đọc được; gửi file XML gốc của hoá đơn.

**Giới hạn.**
- Điểm nối PDF: trích xuất văn bản từ PDF thuộc module `van-phong` (NV156,
  chưa gộp) — module này chỉ nhận văn bản đã trích qua `van_ban_pdf`; báo cáo
  NÓI RÕ nguồn là PDF (bản in), kém chắc hơn XML. Điểm nối danh mục cũng vậy:
  nếu `van-phong` cung cấp phần đọc, chỉ cần đưa mảng dòng qua `danh_muc`.
- Chỉ đọc sheet đầu tiên của .xlsx; ghép tên gần đúng ở ngưỡng tương tự
  0,85 (của c2a).
- Chưa kiểm với hoá đơn XML thật của nhà phát hành (Viettel/VNPT/MISA…).

---

### Module nhaptaikhoan — Nhập tài khoản hàng loạt (xem trước, chưa nối kho, NV164)

**Mô tả.** Đọc danh sách tài khoản từ dịch vụ khác và trả về **bản xem trước
đã che** để quản trị duyệt trước khi nhập: tệp sao lưu 9router (`.json`,
`.json.gz`), máy chủ sub2api (admin API), và CLIProxyAPI/CPA (liệt kê tệp
auth). Mã nguồn: `modules/nhaptaikhoan/`. Tiền tố: `nhaptaikhoan`. Hạng: `A`
(mã của dự án). Port từ chatgpt2api của chủ máy (commit `d879b03`):
`services/ninerouter_backup_import.py` (nhận diện/trích token/combo — không
chép phần ghi vào kho), `services/sub2api_service.py` (bóc phong bì `{code,data}`,
trích trang `items/total/page`, đăng nhập JWT — `curl_cffi` đổi `httpx`),
`services/cpa_service.py` (liệt kê — không chép tải token; kho đăng ký máy chủ
và mọi đường ghi của c2a không chép vì module không giữ trạng thái và kho đích
chưa có).

**Cần gì.**
- Không cần cấu hình; khoá/mật khẩu là tham số từng lần xem trước (không lưu).
- Mạng ra: tới máy chủ sub2api/CPA do **quản trị nhập theo lần** (khoá
  `mang_ra: []` vì địa chỉ không cố định); URL qua đúng
  `app/tu_xa.kiem_url_lan` (chặn loopback/link-local/không định tuyến, LAN
  riêng được phép); lỗi chỉ là mã ngắn, không chép thân phản hồi của máy chủ.

**Nạp sớm / khả năng / hành động.**
- Nạp sớm: `module.py` đầu tệp. Khả năng: `cung_cap: ["tai_lieu", "thiet_bi"]`,
  hai thực thể tách theo rủi ro (NV164-SUA): `nhaptaikhoan.xem_truoc`
  (`rui_ro_mac_dinh: "doc"`) với `xem_truoc_tep` (dang `ninerouter`,
  `noi_dung_base64` — trần **8000 ký tự** do trần tham số 8 KB của lõi; tệp giải
  mã 6 MiB, bung gzip 10 MiB theo từng khúc; JSON qua `json.loads`, không
  YAML/pickle) và `xem_truoc_may_chu` (loai `sub2api`/`cpa`, `may_chu_url`,
  `khoa_api` hoặc `email`+`mat_khau` — nối qua client ghim IP đã kiểm chống DNS
  rebinding, phản hồi đọc có trần 2 MB); `nhaptaikhoan.ap_dung`
  (`rui_ro_mac_dinh: "nguy_hiem"`) với `ap_dung` (nhận `danh_sach` mục
  `{nguon, dinh_danh}` — **chưa nối kho lõi NV144/NV72 nên luôn từ chối
  `chua_noi_kho_tai_khoan`**, không ghi vào đâu).
- Mọi lệnh qua `thuc_hien` có cổng quản trị (chỉ `quan_tri`/`noi_bo`; thiếu
  ngữ cảnh thì đóng) — phòng hở giao diện C1 khi lõi chưa tự lọc (NV153).
- Che bí mật: email → `a***@mien`, khoá/token → `…` + 4 ký tự cuối; URL ký gửi CPA chỉ hiện đuôi 4 ký tự; bộ lọc log httpx chặn dòng `Authorization … Bearer`.

**Giới hạn.**
- Chưa nối kho tài khoản/danh tính (NV144, NV72) — `ap_dung` mới là giao diện.
- YAML không hỗ trợ: không có định dạng xuất chuẩn YAML cho 9router/sub2api/
  CPA; tệp nguồn là JSON/gzip qua API, và việc thêm `pyyaml` vượt phạm vi
  không-thêm-gói.
- Chưa kiểm với máy chủ sub2api/CPA thật và tệp xuất 9router thật; con số
  phân trang/trần là giá trị tự chọn từ c2a + độ an toàn.

---
| `bat_tim_duong` | Không | «1» (mặc định) bật gọi Nominatim/OSRM; «0» tắt toàn bộ gọi mạng ngoài của chỉ đường. Địa chỉ/vị trí là dữ liệu NHẠY CẢM: module không ghi địa chỉ vào log. |

**Ví dụ dùng.** Qua hội thoại có công cụ: «Chỉ đường từ Bờ Hồ đến Mai Hắc Đế bằng xe máy»
→ trợ lý gọi `tienich__chi_duong__tim_duong` và nhận về số km, phút, các bước rẽ tiếng
Việt và link Google Maps. Trạng thái bản tin/vùng lưu tại
`WEB2API_DATA/du_lieu/tien-ich-doi-song/` (tệp 0600).

**Sự cố thường gặp.**
- «Tìm đường đã tắt (bat_tim_duong=0)» — cấu hình tắt mạng ngoài; đặt lại «1» nếu muốn dùng.
- «Không định tuyến được (xe buýt chỉ đưa link)» — OSRM không có tuyến xe buýt; công cụ trả link Google Maps chế độ transit.
- Công cụ `vung` báo mọi thứ «có mặt» — vùng chưa học đủ mẫu; gọi `hoc_tu_du_lieu` với lịch sử đã thu thập.

**Giới hạn.**
- Lớp GỬI bản tin tới kênh Zalo/Telegram của c2a không port: công cụ trả văn bản, tác nhân/tro-ly tự gửi.
- `hoc()` nguyên bản c2a tự đọc Home Assistant không port; điểm nối là `hoc_tu_du_lieu` — module khác phải thu thập lịch sử trước.
- Chưa kiểm với Nominatim/OSRM thật; chưa đo RAM/đĩa.
- KHÔNG port `trong_xe.py` của c2a (nhắc giữ xe/ghi xe trong bãi) — phụ thuộc camera/nhin-nha (⚠ chờ chủ máy quyết như quy ước chung).
### Module cameranha — Camera nhà (go2rtc/RTSP, loa, NV167)

**Mô tả.** Chụp ảnh camera (go2rtc qua HTTP hoặc RTSP qua ffmpeg của dịch vụ
phụ `dich-vu/camera/`), ảnh cho mô hình thị giác theo luồng phụ thu nhỏ, nhận
cảnh báo chuyển động từ Frigate qua cửa webhook chung của lõi (giữ tối đa 20 sự
kiện gần nhất trong RAM, không lưu ảnh), và phát tiếng ra loa camera/bộ đàm hai
chiều khi quản trị bật (`loa_bat=true`, thực thể `cam.phat_<tên>` ở mức rủi ro
**nguy_hiem** — khoá khách vào hàng chờ, quản trị xác nhận từng lần; mặc định
**TẮT**). Giao thức kênh nói (NetSDK cổng 37777, HTTP 8086, HCNetSDK cổng 8000)
và logic chụp/thu nhỏ chép chạy thật từ c2a — xem mục «Tận dụng từ c2a» trong
báo cáo `nv167-bao-cao.md`. Mã nguồn: `modules/cameranha/`, `dich-vu/camera/`.

**Bảo mật.** URL luồng chứa tài khoản/mật khẩu là trường `bi_mat` — không bao
giờ vào log/phản hồi/`suc_khoe`/`modules.json`. Kiểm địa chỉ là lớp RIÊNG của
module/dịch vụ (chặt hơn `app/tu_xa.py`): phân giải tên máy rồi kiểm từng IP —
chỉ mạng riêng mới qua cho URL camera (công khai/loopback/link-local bị chặn),
loopback chỉ dành cho `base` go2rtc/`dich_vu_url` khai tường minh; khi gọi ra,
module ghim IP đã kiểm bằng `TransportGhimIp` của lõi (chống DNS rebinding).
Dịch vụ phụ chỉ nhận bảng camera ĐÃ ĐĂNG KÝ (`POST /dang-ky`, kiểm cấu
trúc/scheme/địa chỉ và ghim IP lúc đăng ký) và `cam_id` cho mọi đường còn
lại — không nhận URL theo từng lời gọi; ffmpeg RTSP chạy với
`-protocol_whitelist rtsp,tcp,udp,rtp`; khoá dịch vụ được kiểm trước khi
đọc thân yêu cầu. `cho_ai_xem=false` chặn MỌI hành động trả ảnh (cổng theo
dữ liệu trả ra). Chụp/phát bị trần kích thước; phát bị trần thời lượng
(mặc định 10 s ở module, 30 s ở dịch vụ phụ) và giãn cách 2 s; phiên bộ đàm
có trần số phiên/thời lượng/hết hạn khi im ở dịch vụ phụ; dịch vụ phụ là
container riêng (user không root, Bearer <redacted>á ≥ 24 ký tự, chỉ nghe loopback
theo mặc định). Chưa kiểm với camera thật; dịch vụ chưa dựng ảnh Docker.

---

### Module register — Đăng ký tài khoản có người trong vòng lặp (NV174)

**Mô tả.** Điều phối các bước đăng ký tài khoản của **chính chủ máy** ở nhà cung
cấp theo mô hình người-trong-vòng-lặp (chuẩn `thiet_bi`, NV174). Module chuẩn bị
hộp thư tạm (Inbucket tự host) + mật khẩu sinh ngẫu nhiên, tải trang đăng ký để
**NHẬN DIỆN BƯỚC theo cấu trúc HTML** (form email+mật khẩu sẵn sàng / iframe,
script của nhà cung cấp widget thử thách hoặc thuộc tính `data-sitekey` →
thử thách / `input type="tel"` hoặc `inputmode="tel"` → xác minh điện thoại /
`autocomplete="one-time-code"` → đợi mã / không khớp → không rõ). Từ vòng sửa
NV174-SUA, nhận diện **đảo mặc định**: form đăng ký mà trang có tải
script/iframe từ **gốc khác** (dù không rõ thuộc nhà cung cấp nào) cũng tính
là thử thách chưa rõ → dừng «can_nguoi», và `doi_ma` phải chờ ghi nhận người
khi trang đầu có mã ngoài), rồi **DỪNG ĐÚNG ĐIỂM CẦN
NGƯỜI**: thử thách chống bot, xác minh điện thoại và trang lạ đều dừng ở trạng
thái «can_nguoi» và không hành động nào đi tiếp được cho tới khi quản trị ghi
nhận người đã tự xử lý. **Bí mật của lượt** (email + mật khẩu sinh) chỉ hiện
MỘT lần ở kết quả `bat_dau` và bị **XOÁ khỏi kho ngay khi lượt kết thúc**
(hoàn tất/huỷ); lượt dở quá 30 phút tự hết hạn và cũng xoá. Trần lượt được
giữ bằng giữ-chỗ nguyên tử — gọi `bat_dau` đồng thời cũng chỉ một lượt qua. Người thật điền biểu mẫu, vượt thử thách và nhập mã
trên trình duyệt từ xa (noVNC của lõi). Module không chứa mã giải/vượt
CAPTCHA, không giả mạo dấu vân tay trình duyệt, không tự điền biểu mẫu, không
tạo tài khoản hàng loạt: mỗi lần **một** tài khoản, trần lượt/ngày (mặc định
1, trần cứng 5), mặc định **TẮT**. Mã nguồn: `modules/register/` (thuần Python
+ `httpx`; khung hộp thư và hàm sinh mật khẩu **port từ chatgpt2api (c2a)**
theo luật port — chi tiết ở đầu `module.py` và báo cáo NV174; các phần vượt
thử thách/hàng loạt của c2a cố ý KHÔNG port). Tiền tố: `dang_ky`. Hạng: `B`.

**Cần gì.**
- Một máy chủ **Inbucket tự host** (mã nguồn mở) nhận thư cho miền của bạn —
  đây là hộp thư của chính bạn, không phải dịch vụ thư tạm của bên thứ ba.
- Truy cập trình duyệt từ xa (noVNC) của lõi để làm phần tay.
- Mạng ra: trang đăng ký công khai bạn khai (đi qua bộ kiểm URL không tin của
  lõi `app/tai_url_khong_tin.py`: chặn IP nội bộ/metadata, ghim IP chống tái
  gắn DNS) và API Inbucket của bạn (qua bộ kiểm URL LAN của lõi `app/tu_xa.py`).
- RAM/đĩa: chưa đo (khớp `tai_nguyen` khai `null`).

**Cách cài.**

1. Xem thông báo: `curl -s -H "Authorization: Bearer $K" $W/api/modules/thong-bao` — có `"id": "register"`.
2. Tải về: `curl -s -X POST -H "Authorization: Bearer $K" $W/api/nguon-git/cai/register`
3. Cài đặt module: `curl -s -X POST -H "Authorization: Bearer $K" $W/api/modules/register/cai -H "Content-Type: application/json" -d '{"cau_hinh": {"bat": "true", "url_dang_ky": "https://nha-cung-cap.example/dang-ky", "hop_thu_api": "http://192.168.1.10:9000", "hop_thu_mien": "hop-thu.example", "gioi_han_moi_ngay": "1"}}'`

**Cấu hình.**
- `bat` (mặc định `false`): gõ `true` mới bật; tắt thì không gọi mạng nào.
- `url_dang_ky`: URL trang đăng ký công khai **của chính bạn** muốn đăng ký —
  chép URL cuối sau chuyển hướng (module không theo chuyển hướng khi tải về
  nhận diện).
- `hop_thu_api`: địa chỉ API Inbucket tự host của bạn.
- `hop_thu_mien`: miền Inbucket nhận thư (cấu hình SMTP_DOMAIN của Inbucket);
  cần bản ghi MX trỏ miền đó vào máy của bạn để thư nhà cung cấp về được.
- `hop_thu_khoa` (bí mật, để trống nếu không dùng): **tự đặt** — chỉ khi bạn
  đặt Inbucket sau một lớp cổng có khoá Bearer do bạn tự dựng.
  Đường gọi hộp thư ghim IP lúc gọi (cùng cơ chế của lõi) chống tái gắn DNS.
- `gioi_han_moi_ngay` (mặc định `1`, trần cứng `5`): số lượt tối đa mỗi ngày.
- `mien_gui_cho_phep` (tuỳ chọn): miền người gửi của nhà cung cấp (phần sau
  @ trong thư của họ) — khi khai, mã xác minh CHỈ được trích từ thư thuộc
  miền đó/tiểu miền của nó và phải có ngữ cảnh mã (không trích số 6 chữ số
  bất kỳ như số đơn hàng).

**Ví dụ dùng.**

```bash
# Xác nhận cả hai thực thể theo cơ chế an toàn mặc định (SEC-004f)
curl -s -X POST -H "Authorization: Bearer $K" $W/api/thiet-bi/dang_ky.luot/xac-nhan
curl -s -X POST -H "Authorization: Bearer $K" $W/api/thiet-bi/dang_ky.trang_thai/xac-nhan

# Bắt đầu một lượt (quản trị, cần xác nhận) — mật khẩu chỉ hiện trong phản hồi này
curl -s -X POST -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
  -d '{"hanh_dong": "bat_dau", "xac_nhan": true}' \
  $W/api/thiet-bi/dang_ky.luot/hanh-dong

# Sau khi người đã nộp biểu mẫu trên noVNC và nhà cung cấp gửi mã: lấy mã
curl -s -X POST -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
  -d '{"hanh_dong": "doi_ma", "tham_so": {"cho_giay": 60}, "xac_nhan": true}' \
  $W/api/thiet-bi/dang_ky.luot/hanh-dong
```

**Sự cố thường gặp.**
- `ma_loi="module_dang_tat"` — cấu hình `bat` chưa phải `true`.
- `ma_loi="khong_tai_duoc_trang"` — URL bị bộ kiểm không tin của lõi chặn
  (IP nội bộ/metadata) hoặc trang không tải được; kiểm lại URL là địa chỉ công
  khai và là URL cuối sau chuyển hướng.
- `buoc="can_nguoi"` kèm `ly_do="thu_thach_chong_bot"` — đúng thiết kế: mở
  noVNC tự xử lý thử thách, rồi gọi `ghi_nhan_nguoi_xu_ly` (có `xac_nhan`).
- `ma_loi="chua_thay_ma"` — chưa có thư mã trong hộp thư sau thời gian chờ;
  gọi lại `doi_ma` hoặc kiểm miền/MX của Inbucket.

**Giới hạn.**
- **Điều khoản nhà cung cấp có thể cấm đăng ký tự động** — module không giả
  mạo trình duyệt và không vượt thử thách, nhưng bạn vẫn nên đọc điều khoản
  của nhà cung cấp và tự cân nhắc trước khi bật.
- Chưa kiểm với nhà cung cấp thật và noVNC thật; toàn bộ test chạy trên
  trang đăng ký GIẢ và hộp thư GIẢ.
- Chỉ port **một** nhà cung cấp hộp thư (Inbucket tự host); các dịch vụ thư
  tạm của bên thứ ba trong c2a cố ý không port.

---

### Module email — Email (kênh gửi/nhận thư)

**Mô tả.** Kênh email hai chiều: GỬI RA qua SMTP (chuẩn `kenh_ra`) và NHẬN TIN
VÀO qua IMAP hỏi vòng (chuẩn `hoi_vong`, mỗi 60 giây một lượt; lõi tự lùi dần
khi lỗi, dừng khi gỡ module). Hỗ trợ nhiều hộp thư trong một module. Thư mới
từ người gửi trong danh sách được phép được chuyển cho lõi qua
`kenh_vao.nhan_tin`; thư từ người lạ bị bỏ (đếm, không lộ nội dung vào log).
Nội dung email là dữ liệu không tin: HTML lọc thành văn bản, đính kèm KHÔNG
ghi đĩa — chỉ trích văn bản có trần (4000 ký tự/tệp, tối đa 5 tệp, tệp > 8 MB
bị bỏ). **⚠️ Nguy cơ giả mạo người gửi**: module kiểm `Authentication-Results`
(SPF/DKIM, fail → bỏ thư) khi máy chủ phía trên có gắn header; nếu máy chủ
không lọc/không gắn SPF/DKIM, kẻ tấn công trên Internet vẫn có thể **giả mạo**
địa chỉ `From:` khớp danh sách cho phép — đừng coi thư nhận qua kênh này là
bằng chứng danh tính khi máy chủ chưa lọc SPF/DKIM trước. Ép TLS: IMAP chỉ
993, SMTP chỉ 465/587 (không `plain`). Mã nguồn: `modules/email/` (chỉ thư viện chuẩn: `smtplib`, `imaplib`,
`email`, `ssl` — không thêm gói). Tiền tố model: `email`. Hạng: `A` (mã của
dự án; port từ kênh email của c2a).

**Cần gì.**
- Tài khoản email + mật khẩu (Gmail bật 2FA: dùng App Password 16 ký tự, lấy
  tại https://myaccount.google.com/apppasswords).
- Mạng ra tới máy chủ IMAP/SMTP do chủ máy khai (khớp `tai_nguyen.mang_ra`
  trong manifest — máy chủ do người dùng khai, kiểm SSRF qua `app/tu_xa.py`
  lúc cài).
- RAM/đĩa thêm: chưa đo.

**Cách cài.**

1. Xem thông báo: `curl -s -H "Authorization: Bearer $K" $W/api/modules/thong-bao` — có `"id": "email"`.
2. Tải về: `curl -s -X POST -H "Authorization: Bearer $K" $W/api/nguon-git/cai/email`
3. `POST /api/modules/email/cai` với thân `{"cau_hinh": {"tai_khoan": "[{...}]", "mat_khau": ["..."]}}`
   (mẫu đầy đủ xem `modules/email/README.md`).

**Cấu hình.**

| Trường | Bắt buộc | Ý nghĩa |
|---|---|---|
| `tai_khoan` | Có | Mảng JSON các hộp thư (id, label, imap_host/port, smtp_host/port, user, security, verify_ssl, allowed_senders, mark_seen, max_body_chars, poll_seconds). Không ghi mật khẩu vào đây. |
| `mat_khau` | Có | Danh sách mật khẩu, mỗi dòng một mật khẩu — CÙNG THỨ TỰ với `tai_khoan`. Trường bí mật: lưu riêng (0600), không API nào trả lại. |
| `nguoi_nhan_cho_phep` | Không | Danh sách người nhận được phép khi gửi; để trống = gửi được cho mọi địa chỉ hợp lệ. |
| `mang_noi_bo` | Không | Ghi `"co"` chỉ khi dùng máy chủ thư nội bộ (bỏ kiểm `app/tu_xa.py`); chủ máy tự chịu rủi ro SSRF. |

**Ví dụ dùng.**

```bash
# Gửi email qua hộp thư đã khai (kenh_id = id hộp thư trong tai_khoan)
curl -s -X POST -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
  -d '{"kenh_id": "chinh", "noi_dung": {"van_ban": "Xin chào", "tieu_de": "Thử", "nguoi_nhan": "ban@example.com"}}' \
  $W/api/gui/email
```

**Sự cố thường gặp.**
- `máy chủ ...: bị chặn: loopback` — máy chủ thư nội bộ: đặt `mang_noi_bo: "co"` (đã hiểu rủi ro).
- `Sai tài khoản hoặc mật khẩu. Cần App Password...` — Gmail/Outlook bật 2FA: tạo App Password, không dùng mật khẩu đăng nhập.
- Không nhận thư của ai — kiểm tra `allowed_senders` (rỗng = chặn hết) và `enabled: true`.
- Hộp thư dừng vì lỗi liên tiếp — xem `suc_khoe`, sửa cấu hình rồi cài lại.

**Giới hạn.**
- Chỉ trích văn bản đính kèm (không đọc PDF/Office như bản c2a).
- Chưa kiểm với IMAP/SMTP thật, Gmail thật, hộp thư thật (chỉ kiểm với máy chủ giả cục bộ).

---

### Module tuvanhanh — Bộ tự vận hành + kênh báo/hỏi một đường (NV147)

**Mô tả.** Lập lịch nền tự động: làm mới phiên/token định kỳ, tự đăng nhập lại khi
phiên hết hạn (qua hợp đồng đăng nhập chung `tai_dung_ho_so` của module, giãn cách
`WEB2API_DANG_NHAP_GIAN_CACH_GIAY`, dừng sau 2 hỏng liên tiếp), theo dõi sức khoẻ
nguồn/model, tự khôi phục module lỗi (lùi dần, tối đa N lần rồi báo một tin), cảnh báo
đĩa > 85% và dọn dữ liệu tạm của chính module. Khi cần quyết định của chủ máy, gửi tin
đánh số qua kênh ra của lõi (`POST /api/gui/<kenh>` — đích nêu đích danh trong cấu hình);
chủ máy trả lời `cl <số>` (lệnh `cl`, chỉ quản trị). Không trả lời trong 6 giờ → hết hạn,
mặc định an toàn (không làm). Port từ c2a của chủ máy
(`services/hoi_giam_sat.py`, `web_session_scheduler.py`, `solver_selfheal.py`).
Mã nguồn: `modules/tuvanhanh/`.

**Cần gì.**
- Một module kênh đã cài và cấu hình (ví dụ `telegram-bot`) + id đích nhận báo/hỏi.

**Cách cài.** Hệ thống → Module → **Tự vận hành** → Cài đặt → nhập `kenh_module`
(ví dụ `telegram-bot`) và `kenh_id` (ví dụ `nha`). Công tắc tự động mặc định BẬT;
ba công tắc rủi ro (tự cài module, giải CAPTCHA, tự đăng ký) mặc định TẮT.

**Giới hạn.**
- Chưa kiểm với kênh thật và provider thật (mới kiểm bằng kênh/provider giả).
- Gắn app cho lịch dùng lazy capture (từ lệnh `cl` đầu tiên) hoặc `dat_app(app)`.

---

### Module may-dang-nhap — Đăng nhập tự động qua container phụ may-dang-nhap

**Mô tả.** Module client HTTP mỏng kết nối tới dịch vụ độc lập `dich-vu/may-dang-nhap` (FastAPI cổng 8010, Bearer) trong mạng Docker riêng để tự động hoá các bước đăng nhập hợp lệ của chính chủ tài khoản (Google, OpenAI, Claude, Gemini, Grok) và quản lý phiên. Cung cấp chuẩn `thiet_bi` (`thuc_the`, `trang_thai`, `thuc_hien`) cho AI và tích hợp quản lý phiên `/api/phien`. Lõi chỉ là cầu nối; toàn bộ logic nặng và trình duyệt (Playwright/Patchright/Chromium/Firefox) nằm ở container phụ. Đầu ra dịch vụ là dữ liệu không tin: kiểm SSRF, ghim IP chống DNS rebinding, trần tải stream 1 MiB, bảng hành động đóng, allowlist cấu trúc trường, cắt ở trần 80.000 ký tự, gắn `nguon_ngoai: true`. Mã nguồn: `modules/may-dang-nhap/`. Tiền tố: `may_dang_nhap`. Hạng: `B`.

**Cần gì.**
- Dịch vụ phụ `dich-vu/may-dang-nhap` đang chạy và khoá Bearer (đọc từ `docker exec web2api-may-dang-nhap cat /khoa/khoa-dich-vu`).
- Mạng ra: `[]` (module chỉ gọi HTTP nội bộ tới dịch vụ phụ, bản thân module không gọi ra ngoài).
- RAM/đĩa/GPU thêm: `chưa đo` (tài nguyên nặng nằm ở container phụ `dich-vu/may-dang-nhap`).

**Cách cài.**

1. Xem thông báo: `curl -s -H "Authorization: Bearer $K" $W/api/modules/thong-bao` — có `"id": "may-dang-nhap"`.
2. Tải về: `curl -s -X POST -H "Authorization: Bearer $K" $W/api/nguon-git/cai/may-dang-nhap`
3. Cài đặt và cấu hình:
```bash
curl -s -X POST -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
  -d '{"cau_hinh": {"dich_vu_url": "http://web2api-may-dang-nhap:8010", "khoa_dich_vu": "<khoá-đọc-từ-container>"}}' \
  $W/api/modules/may-dang-nhap/cai
```

**Cấu hình.**

| Trường | Bắt buộc | Ý nghĩa |
|---|---|---|
| `dich_vu_url` | Không | Địa chỉ HTTP dịch vụ máy đăng nhập (mặc định `http://web2api-may-dang-nhap:8010`). Chỉ nhận loopback hoặc mạng nội bộ Docker (chống SSRF). |
| `khoa_dich_vu` | Có | Khoá Bearer của dịch vụ máy đăng nhập. Lưu riêng trong két bí mật, không trả lại qua API, không ghi vào log. |

**Sự cố thường gặp.**
- `khong_noi_duoc_dich_vu` — container `web2api-may-dang-nhap` chưa chạy hoặc chưa cùng mạng Docker — kiểm tra `docker compose ps` và mạng nối.
- `sai_khoa_dich_vu` — khoá dịch vụ không khớp với khoá trong container phụ — đọc lại `/khoa/khoa-dich-vu` và cập nhật cấu hình.
- `tinh_nang_tat` — tính năng trên máy chủ dịch vụ chưa được kích hoạt qua `CAPTCHA_SOLVER_TINH_NANG_BAT`.
- `tham_so_khong_hop_le` — hồ sơ hoặc email chứa ký tự đặc biệt hoặc sai định dạng — kiểm tra lại chuỗi gửi vào.

**Giới hạn.**
- noVNC mặc định tắt và CHƯA dùng được từ web2api; chỉ truy cập qua SSH tunnel; nhánh cần người chưa hoạt động.
- Chưa nối với giao diện/NV144; hiện chỉ gọi được qua API dịch vụ.
- Kiểm với dịch vụ GIẢ (DummyPool, hàm đăng nhập giả); chưa kiểm với các luồng đăng nhập thực tế của bên thứ ba qua mạng ngoài (do hộp cát không có mạng).

---

## 5. Triển khai


### Cần gì để chạy

- **Docker** có `docker compose` 2.24 trở lên. Không cần Python trên máy chủ.
- **RAM**: lõi rỗng chạy ổn định khoảng **32 MB**, gần như không tốn CPU lúc rảnh (đo thật 0,14% ngày
  10/10/2026). Dùng thực tế khoảng 100 MB với vài module (đo 16/10/2026); `docker-compose.yml` đặt giới hạn **1 GB** cho dư địa khi nhiều module hoặc ảnh/video lớn — giới hạn này KHÔNG bắt buộc (xem «Giới hạn tài nguyên» bên dưới).
- **Đĩa**: ảnh lõi **198 MB** (đo 10/10/2026, trước khi thêm gói `httpx` — khoảng 1,8 MB nữa; ảnh mới chưa đo
  lại), cộng vài MB dữ liệu.
- **Mạng ra Internet** tới nhà cung cấp mà module gọi (ví dụ `generativelanguage.googleapis.com`) và tới
  `api.github.com` nếu nhận module từ git.

### Cài bằng docker compose

Ảnh lõi `ghcr.io/tritue2011/web2api:latest` chỉ chứa lõi (`app/` và `web/`) — module **không** nằm trong ảnh mà
được cài lúc chạy từ thư mục `modules/` của kho git, vào thư mục dữ liệu ngoài ảnh.

```bash
curl -fsSL https://get.docker.com | sudo sh    # Debian/Ubuntu; hoặc theo https://docs.docker.com/engine/install/
docker compose version                         # phải in ra phiên bản v2.x
git clone https://github.com/TriTue2011/web2api.git
cd web2api                                     # mọi lệnh sau chạy ở gốc kho
docker compose up -d                           # kéo ảnh từ GHCR rồi chạy nền
```

Chưa có ảnh trên GHCR, hoặc muốn chạy đúng mã đang có trên máy, thì dựng tại chỗ: `docker compose up -d --build`.
Dữ liệu (khoá quản trị, cấu hình, module đã cài) nằm trong **volume có tên `web2api-data`**: Docker tự cho volume
mới quyền của người dùng trong ảnh (uid 1000), không phải tạo thư mục hay đổi quyền. Mở `http://<IP-máy-chủ>:3031/`
rồi làm tiếp mục 6.

**Giới hạn tài nguyên (không bắt buộc).** Ba dòng `mem_limit`, `cpus`, `pids_limit` trong `docker-compose.yml` chỉ là hàng rào, không phải điều kiện để web2api chạy: bỏ đi (xoá dòng) vẫn chạy bình thường. Chúng chặn một module lỗi (rò bộ nhớ, vòng lặp, sinh tiến trình vô hạn) ăn hết RAM/CPU của máy chủ và kéo các dịch vụ khác trên cùng máy chết theo — vì module cài từ git chạy ngay trong tiến trình lõi nên đây là lớp bảo vệ cuối. Gợi ý: máy chỉ chạy web2api thì bỏ cũng được; máy dùng chung với dịch vụ khác thì nên giữ. `mem_limit` tăng thoải mái (`2g`, `4g`…) nếu dùng nhiều module hoặc ảnh/video lớn; muốn đổi ngay không khởi động lại: `docker update --memory 2g --memory-swap 2g web2api` (và sửa cả tệp compose để lần tạo lại sau không quay về giá trị cũ). `cpus: 0.5` chỉ làm băm mật khẩu và đăng nhập chậm hơn khi nhiều người cùng đăng nhập; `pids_limit: 100` là rào chống sinh tiến trình vô hạn — nên giữ.

`docker-compose.yml` đặt sẵn: tên container `web2api`; cổng `3031 → 8000`; giới hạn 1 GB RAM, 0,5 nhân CPU, 100
tiến trình (ba giới hạn này không bắt buộc, xem ngay dưới); chạy bằng uid 1000; tự khởi động lại trừ khi bạn dừng; kiểm sức khoẻ `/health` mỗi 30 giây; nguồn
module git của dự án (`WEB2API_GIT_REPO=TriTue2011/web2api`, `WEB2API_GIT_NHANH=main`, `WEB2API_GIT_THU_MUC=modules`
— đọc ẩn danh, chỉ báo, không tự cài); nhãn không cho Watchtower tự cập nhật.

### Tuỳ chỉnh bằng `.env`

Tạo `.env` cạnh `docker-compose.yml` (nằm trong `.gitignore`), rồi chạy lại `docker compose up -d`:

```
WEB2API_PORT=3031
WEB2API_MAY_RAM_MB=12288
WEB2API_MAY_CPU=8
```

- `WEB2API_PORT`: cổng trên máy chủ (mặc định 3031).
- `WEB2API_DATA_DIR`: giữ dữ liệu ở thư mục cụ thể thay cho volume, ví dụ `./data` — phải tạo và trao quyền
  **trước**: `mkdir -p data && sudo chown 1000:1000 data`.
- `WEB2API_MAY_RAM_MB`, `WEB2API_MAY_CPU`: số của **máy** (xem «LXC/Proxmox» dưới đây).
- `WEB2API_DO_CHUAN=1`: chế độ chẩn đoán phép đo tài nguyên (NV261) — bật tracemalloc từ lúc khởi động để có
  chuẩn tuyệt đối; web2api chậm đi đáng kể, mặc định tắt.
- `TZ=Asia/Ho_Chi_Minh` (biến chuẩn, tên múi giờ IANA): múi giờ của nhà — Studio báo giờ hiện tại cho model theo
  múi giờ này thay vì múi giờ của trình duyệt đang mở (mục 8).
- Đổi nguồn git: ghi biến cùng tên vào `.env`; tắt hẳn: `WEB2API_GIT_REPO=` (rỗng). Các biến khác: mục 8.

### Không dùng compose

```bash
docker build -t web2api:latest .
docker run -d --name web2api \
  --memory 1g \
  -p 3031:8000 \
  -v web2api-data:/data \
  -e WEB2API_GIT_REPO=TriTue2011/web2api \
  -e WEB2API_MAY_RAM_MB=$(awk '/MemTotal/{print int($2/1024)}' /proc/meminfo) \
  -e WEB2API_MAY_CPU=$(nproc) \
  --label com.centurylinklabs.watchtower.enable=false \
  --restart unless-stopped \
  web2api:latest
```

### Chạy trong LXC/Proxmox: số RAM và CPU của máy

Từ trong container bị giới hạn **không có cách đáng tin nào đọc RAM/CPU của cả máy**: đo 10/10/2026 trên máy chủ
LXC, `/proc/meminfo` do lxcfs cung cấp tính theo giới hạn của chính tiến trình đọc (container `--memory 256m` thấy
«máy» khoảng 0,2 GB; gắn `-v /proc/meminfo:/proc/meminfo:ro` không sửa được). Hãy **khai** `WEB2API_MAY_RAM_MB`,
`WEB2API_MAY_CPU`. RAM container được cấp (giới hạn `--memory`) luôn đúng vì đọc từ cgroup. Các số này dùng cho
dòng «Máy này đủ chạy / có thể thiếu» ở bảng chi tiết module.

### Module nhin-nha — Nhìn nhà (thị giác: YOLO + khuôn mặt, NV168)

**Mô tả.** Phát hiện vật thể (YOLO) và nhận diện khuôn mặt trên ảnh qua
dịch vụ ML phụ trong nhà (`dich-vu/nhin-nha/`); module là client + sổ khuôn
mặt (vector chỉ nằm trong kho riêng, mã hoá khi nghỉ hoặc 0600). Mã nguồn:
`modules/nhin-nha/`. Tiền tố: `nhin_nha`. Hạng: `A`. Ba thực thể:
`nhin_nha.mat` (đọc), `nhin_nha.so_mat` và `nhin_nha.nhan_dien` (nguy_hiem).

**Hàng rào sinh trắc (NV168-SUA).** Nhận diện **mặc định TẮT**
(`nhan_mat_bat=0`); khi tắt, MỌI hành động chạm dữ liệu sinh trắc (dạy,
nhận, đọc sổ, đổi tên, sự kiện) bị chặn ở một cổng chung — chỉ việc xoá
luôn làm được. Vòng đọc-sửa-ghi sổ khoá bất đồng bộ (dạy/xoá chồng nhau
không mất dữ liệu, không hồi sinh). Sự kiện không lưu vector; `xoa_nguoi`
xoá vector của người ở mọi bản sao. Mặt lạ (người thứ ba): trần
`mat_la_toi_da` (mặc định 50 cụm), hạn giữ `mat_la_giu_ngay` (mặc định 30
ngày, tự dọn), xoá riêng bằng `xoa_mat_la`. Đổi bộ model phải dạy lại sổ
(không lưu ảnh cắt). Dịch vụ ML: khoá so trên bytes (401 sạch với đầu
ngoài ASCII), `Content-Length` âm/lạ → 400, trần 25 triệu điểm ảnh đọc từ
tiêu đề ảnh trước giải mã, sha256 model kiểm lại lúc nạp.

### Module anh-ai — Tạo/sửa ảnh AI (port c2a, NV192)

**Mô tả.** Tạo ảnh (`POST /v1/images/generations`) và sửa/inpaint ảnh
(`POST /v1/images/edits`) qua 10 nhà cung cấp (gemini, fal_ai, stability_ai,
black_forest_labs, cloudflare_ai, huggingface, nvidia_nim_image, sdwebui, flow,
custom:<id> OpenAI-compatible). Model gọi dạng `anh_ai/<nhà>/<tên model>`.
Hàng đợi tác vụ tạo/sửa chạy NGAY TRONG module (queued/running/done/failed,
huỷ, dọn, phân tách theo chủ) — thực thể công cụ `anh_ai.hang_doi_anh`
(chuẩn C2). Mã nguồn: `modules/anh-ai/`. Tiền tố: `anh_ai`. Hạng: `B`.

**Cần gì.** Khoá API của nhà cung cấp đã chọn (mỗi khoá có `mo_ta` LẤY Ở ĐÂU
trong `manifest.json`); mạng ra tới API nhà cung cấp (trừ sdwebui chạy local).

**Cách cài.**

1. Xem thông báo: `curl -s -H "Authorization: Bearer $K" $W/api/modules/thong-bao` — có `"id": "anh-ai"`.
2. `POST /api/modules/anh-ai/cai` với thân `{"cau_hinh": {"nha_cung_cap": "gemini", "api_key": "..."}}`.
   Với `custom:<id>`: bắt buộc `base_url` (đi qua kiểm SSRF); với `flow`:
   bắt buộc `solver_url` + `flow_accounts`.

**Bảo mật.** Khoá kiểu `bi_mat` — không vào log/phản hồi/`suc_khoe`/thông báo
lỗi; bộ lọc log chặn mọi dòng `Authorization … Bearer` và mọi khoá đã nạp.
Ảnh trả về là dữ liệu không tin: kiểm hàng rào (chống bom giải nén) trước khi
lưu; tên tệp do module sinh (uuid). Xoay khoá khi nhà cung cấp trả
400/401/403/429. Không port phần gỡ dấu nước (`hoi-nv192-gemini-watermark.md`
— khuyến nghị không làm).

**Ví dụ dùng.**

```bash
curl -s -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
  -d '{"model": "anh_ai/gemini/imagen-3.0-generate-001", "prompt": "con mèo", "n": 1}' \
  $W/v1/images/generations
```

## 6. Vận hành

### Lần đầu mở trang

![Hệ thống → Module lúc lõi vừa chạy, chưa cài gì](anh/trong-may-tinh.png)

*Ảnh 1 — Địa chỉ gốc mở thẳng Hệ thống → Module khi chưa cài gì (máy tính, 1280×800): khối «Kết nối với web2api»
(địa chỉ gốc suy từ trình duyệt, cách lấy khoá quản trị, lệnh mẫu) và ô khoá quản trị. Chưa có Studio, chưa có AI.
Ảnh chụp bằng `scripts/chup-man-hinh.sh` trên lõi tạm không có khoá thật.*

![Cùng trang trên điện thoại](anh/trong-dien-thoai.png)

*Ảnh 2 — Cùng trang trên điện thoại (390×844).*

**Lấy khoá quản trị.** Lần chạy đầu web2api tự sinh khoá ngẫu nhiên, lưu ở `/data/admin_key` (chỉ chủ tệp đọc
được, không in ra nhật ký):

```bash
docker exec web2api cat /data/admin_key
```

Muốn tự đặt khoá thì truyền `WEB2API_ADMIN_KEY`. Dán khoá vào ô «Khoá quản trị» rồi bấm «Lưu» — khoá chỉ lưu trong
trình duyệt đó (`localStorage`). Khoá sai thì trang báo «Khoá sai hoặc thiếu (HTTP 401)» ngay tại đó.

### Cài nguồn AI đầu tiên

![Lưới module nhiều loại, nhiều trạng thái](anh/nhieu-o-may-tinh.png)

*Ảnh 3 — Đã dán khoá, chip «Tất cả»: ô xếp theo loại (khu «AI», «App», «Mạng»), mỗi ô có trạng thái và dải tài
nguyên, chân ô có nút hành động theo trạng thái («Cài» ở gemini-api, «Cập nhật» ở «Ghi chú (mẫu)»). «Ghi chú (mẫu)»
và «Mạng giả» là module mẫu chỉ để minh hoạ nhiều loại; gemini-api là module thật của kho (đang «Chưa cài», trên
git).*

![Lưới module trên điện thoại](anh/nhieu-o-dien-thoai.png)

*Ảnh 4 — Lưới module trên điện thoại (một cột).*

![Bảng chi tiết «Cần gì để chạy» của gemini-api](anh/chi-tiet-may-tinh.png)

*Ảnh 5 — Bấm ô gemini-api: bảng chi tiết ở cột phải với «Cần gì để chạy» (RAM/đĩa «chưa đo», không cần GPU, mạng
ra, dung lượng tải đo từ cây git, gói Python, hướng dẫn từ manifest, dòng «Máy này») và nút «Cài».*

![Bảng chi tiết trên điện thoại nằm dưới lưới](anh/chi-tiet-dien-thoai.png)

*Ảnh 6 — Trên điện thoại bảng chi tiết nằm dưới lưới (như trang Tiện ích của demo ở 390px); chọn ô thì trang cuộn tới.*

1. **Chọn ô** module (khu đầu tiên — thường là «AI» — được chọn sẵn; chip loại và chip trạng thái để lọc, ô tìm
   kiếm không phân biệt dấu). Module trên git chỉ hiện sau khi dán khoá quản trị.
2. Đọc **«Cần gì để chạy»**, bấm **«Cài»** (trong bảng chi tiết, hoặc biểu tượng tải về nền đen ngay trên ô) — không cần khoá API.
   Module khai `chat` thì vài giây sau trang **tự chuyển sang Studio** kèm dải «Đã cài … Thêm khoá ở Hệ thống → AI →
   Tài khoản để dùng.» Studio hiện đủ các chế độ module khai, ở **trạng thái rỗng** «Chưa có khoá cho …» với nút tới
   đúng thẻ của module; ô soạn bị khoá tới khi có khoá, không gọi `/v1`.
3. Bấm **«Thêm khoá»** → Hệ thống → AI → **Tài khoản** với biểu mẫu «Thêm API» của đúng module đã mở sẵn (nhóm
   «API 0», khung «Chưa có tài khoản API nào»). Dán một khoá API; ô «Địa chỉ gốc» để trống trừ khi cần proxy. Bấm
   **«Thêm API»**: web2api thử mọi khoá của nguồn đó (không tốn token), dải báo nói kết quả từng khoá ở dạng che, chỉ
   lưu khoá dùng được.
4. Lưu xong, khung **tính lại ngay, không tải lại trang**: khoá thành một dòng tài khoản («khoá …abcd», nhãn «Dùng
   được»), nhóm thành «API 1»; tab «Provider» (có từ lúc cài, khi ấy rỗng kèm «Mở tab Tài khoản») hiện model thật và
   sức khoẻ từng khoá; về Studio thì hết trạng thái rỗng và chat được. Khối «Kết nối với web2api» ở trang Module ẩn
   sau liên kết đầu tiên. Về sau thêm khoá bằng «＋ Thêm API», thay hay xoá từng khoá trong dòng tài khoản (hoặc ở
   bảng chi tiết của ô); khoá đã lưu chỉ thấy dạng che. Module không ứng tab chính nào (ví dụ loại «mạng») thì cài
   xong ở lại trang Module, bảng chi tiết mở ở mục «Cấu hình».

![Studio ngay sau khi cài, chưa có khoá](anh/sau-cai-may-tinh.png)

*Ảnh 7 — Cài gemini-api xong (chưa khoá): trang tự sang Studio, dòng «Đã cài …» ở trên, dải «Chưa có khoá cho
«Gemini API (Google AI Studio)». Thêm khoá ở Hệ thống → AI → Tài khoản» ngay trên ô soạn kèm nút tới đúng thẻ; ô soạn
bị khoá, chip model ghi «Chưa có model» (bảng chọn model nói rõ vì sao còn trống).*

![Studio chưa có khoá trên điện thoại](anh/sau-cai-dien-thoai.png)

*Ảnh 8 — Cùng trạng thái trên điện thoại.*

![Hệ thống → AI → Tài khoản ngay sau khi cài, chưa có khoá](anh/ai-sau-cai-may-tinh.png)

*Ảnh 9 — Bấm «Thêm khoá» từ Studio: Hệ thống → AI → Tài khoản (chép trang AI của demo) với nhóm «API 0», nút «Đóng»
thay «＋ Thêm API» vì biểu mẫu «Thêm API» của gemini-api đang mở (ô «Khoá API» và «Địa chỉ gốc» dựng từ manifest),
khung «Chưa có tài khoản API nào» và ghi chú khoá lưu ở đâu.*

![Tài khoản ngay sau khi cài trên điện thoại](anh/ai-sau-cai-dien-thoai.png)

*Ảnh 10 — Cùng trạng thái trên điện thoại.*

![Hệ thống → AI → Provider ngay sau khi cài, chưa có khoá](anh/provider-rong-may-tinh.png)

*Ảnh 11 — Provider có ngay từ lúc cài: bảng xổ «● Gemini API (Google AI Studio) 0», «Model 0 | Tài khoản 0» và khung
rỗng của demo kèm nút «Mở tab Tài khoản».*

![Provider rỗng trên điện thoại](anh/provider-rong-dien-thoai.png)

*Ảnh 12 — Cùng trạng thái trên điện thoại.*

![Hệ thống → AI → Provider sau khi liên kết nguồn AI đầu tiên](anh/sau-lien-ket-may-tinh.png)

*Ảnh 13 — Sau khi liên kết nguồn AI đầu tiên (khoá giả, Google giả): Provider › Model với model thật từ `/v1/models`
chia nhóm theo khả năng module khai, nhóm thu gọn sẵn (bấm tiêu đề nhóm để xem model), nút «Làm mới danh sách»; sức khoẻ từng khoá ở «Tài khoản». Không có «Combo»,
bật/tắt hay «Đặt mặc định» model (chưa có backend).*

![Provider trên điện thoại](anh/sau-lien-ket-dien-thoai.png)

*Ảnh 14 — Provider trên điện thoại.*

### Studio

![Studio: một lượt chat stream](anh/studio-may-tinh.png)

*Ảnh 15 — Studio sau một lượt chat: bong bóng câu hỏi bên phải, câu trả lời hiện dần theo stream và hiển thị dạng
markdown (Google giả trả một câu có in đậm, danh sách, mã), ô soạn dính đáy. «Vẽ ảnh», «Tạo video» nằm trong ô soạn, «Trò chuyện» / «Tạo mới» bên dưới — hiện vì module
đã cài khai `chat`, `anh`, `video`; chip model là model thật từ `/v1/models` theo tiền tố của module đó.*

![Studio trên điện thoại](anh/studio-dien-thoai.png)

*Ảnh 16 — Studio trên điện thoại: chip chế độ dưới ô soạn, thanh điều hướng dưới đáy (chỉ các mục đang có).*

- Studio có ngay khi cài module khai `chat`. Chế độ nào chưa có module **đã liên kết** thì hiện dải
  «Chưa có khoá cho … Thêm khoá ở Hệ thống → AI → Tài khoản» kèm nút tới đúng module (nhiều module thì mỗi module
  một nút) và khoá ô soạn, thay vì để `/v1` trả `404 module_not_configured`.
- Màn đầu có vài câu gợi ý theo chế độ (bấm để điền vào ô soạn). Enter gửi, Shift+Enter xuống dòng (điện thoại:
  Enter xuống dòng, bấm nút gửi); Ctrl/⌘+Enter luôn gửi. Hội thoại chỉ sống trong trang — «Tạo mới» xoá.
- **Trò chuyện**: hội thoại nhiều lượt qua `POST /v1/chat/completions`, có stream, nút «Dừng» giữ phần đã nhận.
  Câu trả lời hiển thị dạng markdown an toàn (in đậm, nghiêng, tiêu đề, danh sách, trích dẫn, mã, liên kết
  http/https, bảng cuộn ngang trong bong bóng; HTML thô hiện thành chữ). Mỗi lượt gửi, Studio tự gắn giờ hiện tại
  vào lời gọi (một tin `system` ngay trước tin người dùng cuối, không hiện và không lưu vào hội thoại) — model không
  có đồng hồ nên không được cho biết thì đoán ngày sai. Múi giờ là biến `TZ` của máy chủ (vd `Asia/Ho_Chi_Minh`,
  mục 5), nên mở trang ở đâu giờ cũng là giờ nhà; chưa đặt `TZ` thì dùng múi giờ của trình duyệt. Lõi không tự chèn
  giờ vào lời gọi `/v1` của ứng dụng khác.
- **Vẽ ảnh** (khi có module khai `anh`): `POST /v1/images/generations`, ảnh hiện ngay trong lượt và tải về được.
- **Tạo video** (khi có module khai `video`): `POST /v1/videos` → hỏi `GET /v1/videos/{id}` mỗi 3 giây (thanh tiến
  độ trong lượt) → tải `…/content` thành tệp, xem tại chỗ và tải về.
- Chưa có bảng chọn tỉ lệ/thời lượng: `/v1/models` chưa khai model nào nhận tỉ lệ/thời lượng nào, nên trang chỉ gửi
  `model` + `prompt`.
- Ảnh/video thường tính tiền theo lượt và khoá hạng miễn phí của nhiều nhà cung cấp không dùng được; lỗi
  `403 no_key_permitted` hiện lời giải thích kèm nguyên văn lời nhắn của máy chủ.

### Dùng từ ứng dụng khác

Ba thông tin: **Base URL** `http://<IP-máy-chủ>:3031/v1`; **API key** là khoá quản trị; **Model**
`<tiền tố>/<tên>` (lấy bằng `/v1/models`). Đặt sẵn hai biến cho các lệnh `curl` trong tài liệu này:

```bash
W=http://<IP-máy-chủ>:3031
K=$(docker exec web2api cat /data/admin_key)
curl -s $W/health                                      # {"ok": true, ...}
curl -s -H "Authorization: Bearer $K" $W/v1/models     # danh sách model
curl -s -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
  -d '{"model": "gemini/gemini-2.5-flash", "messages": [{"role": "user", "content": "Kể một câu chuyện ngắn"}]}' \
  $W/v1/chat/completions
curl -sN -H "Authorization: Bearer $K" -H "Content-Type: application/json" \
  -d '{"model": "gemini/gemini-2.5-flash", "stream": true, "messages": [{"role": "user", "content": "Đếm từ 1 đến 5"}]}' \
  $W/v1/chat/completions                               # stream: từng dòng "data: {...}", hết bằng "data: [DONE]"
```

```python
from openai import OpenAI

client = OpenAI(base_url="http://<IP-máy-chủ>:3031/v1", api_key="<khoá quản trị>")
tra_loi = client.chat.completions.create(model="gemini/gemini-2.5-flash",
                                         messages=[{"role": "user", "content": "Xin chào"}])
print(tra_loi.choices[0].message.content)
```

Giọng nói và sửa ảnh dùng đúng các hàm của SDK (`audio.speech.create`, `audio.transcriptions.create`,
`images.edit`, cả `videos.create` — SDK gửi nó bằng multipart). Lõi đã mở các đường này (kiểm bằng SDK openai 3.28
với module giả trong `test/test_web2api_da_phuong_thuc.py`); chúng trả lời thật khi có module khai `noi`/`nghe`/
`anh_sua` — module có sẵn hiện chưa có, gọi là nhận `501`:

```python
with open("ghi-am.wav", "rb") as f:
    van_ban = client.audio.transcriptions.create(model="<tiền tố>/<model nghe>", file=f, language="vi").text
client.audio.speech.create(model="<tiền tố>/<model đọc>", voice="<giọng>", input=van_ban).write_to_file("doc.mp3")
```

Home Assistant: dùng tích hợp **cho nhập base URL** kiểu OpenAI (tích hợp «OpenAI Conversation» gốc không cho đổi
địa chỉ; các tích hợp «OpenAI tương thích» trên HACS thì có). Chưa thử cụ thể trên Home Assistant của nhà.

### Truy cập từ máy khác và từ Internet

Mặc định khi chạy Docker, web2api lắng nghe cổng 3031 trên máy chủ. Để ứng dụng khác (máy tính khác, điện thoại,
Home Assistant) hoặc người dùng bên ngoài Internet gọi được cổng AI, cần xác định phương thức kết nối phù hợp:

```mermaid
flowchart TD
  subgraph LAN["1. Trong nhà (mạng nội bộ LAN)"]
    KH_LAN["Thiết bị trong nhà<br/>(PC · Điện thoại · Home Assistant)"]
    MAY["Máy chủ chạy web2api<br/>(Docker lắng nghe cổng 3031)"]
    KH_LAN -- "http://&lt;IP-máy-chủ&gt;:3031/v1<br/>(Bearer khoá quản trị)" --> MAY
  end

  subgraph INTERNET["2. Ra ngoài Internet (Cloudflare Tunnel)"]
    KH_NGOAI["Khách từ Internet<br/>(Bên ngoài nhà)"]
    CF["Cloudflare Edge (HTTPS)<br/>tự thêm X-Forwarded-*"]
    TUN["cloudflared (Tunnel)<br/>đường hầm ra Cloudflare, không mở port"]
    KH_NGOAI -- "https://&lt;tên-miền&gt;/v1<br/>(HTTPS đã mã hoá)" --> CF
    CF --> TUN
    TUN -- "http://localhost:3031<br/>(hoặc http://&lt;tên-container&gt;:8000 trong mạng Docker)" --> MAY
  end
```

#### a. Chỉ dùng trong nhà (mạng LAN)

Khi chỉ dùng cho các thiết bị trong gia đình hoặc cùng mạng Wi-Fi:
- **Địa chỉ kết nối:** `http://<IP-máy-chủ>:3031` (Base URL cho các ứng dụng OpenAI là `http://<IP-máy-chủ>:3031/v1`).
- Thay `<IP-máy-chủ>` bằng địa chỉ IP nội bộ của máy chủ (ví dụ trong dải `192.168.x.x` hoặc `10.x.x.x`).
- Kết nối trực tiếp qua giao thức HTTP không mã hoá trong mạng riêng, an toàn trước sự dòm ngó từ Internet bên ngoài.

#### b. Ra ngoài bằng Cloudflare Tunnel (`cloudflared`)

Muốn gọi web2api khi ra khỏi nhà hoặc tích hợp dịch vụ bên ngoài, giải pháp an toàn nhất là dùng **Cloudflare Tunnel**:
1. **Cài đặt `cloudflared`:** cài `cloudflared` trên máy chủ hoặc chạy container `cloudflare/cloudflared`.
2. **Tạo đường hầm:** đăng nhập tài khoản Cloudflare và tạo tunnel:
   ```bash
   cloudflared tunnel login
   cloudflared tunnel create <tên-tunnel>
   ```
3. **Trỏ dịch vụ:** trong tệp cấu hình của tunnel (`~/.cloudflared/config.yml`), trỏ tên miền tới web2api:
   ```yaml
   tunnel: <tên-tunnel>
   credentials-file: /root/.cloudflared/<mã-tunnel>.json
   ingress:
     - hostname: <tên-miền>
       service: http://localhost:3031        # cloudflared chạy trên máy chủ: cổng đã mở của Docker
       # service: http://<tên-container>:8000  # cloudflared chạy trong cùng mạng Docker: cổng TRONG container là 8000
     - service: http_status:404
   ```
4. **Gắn tên miền và bật HTTPS:** `cloudflared tunnel route dns <tên-tunnel> <tên-miền>` (tạo bản ghi DNS trỏ vào
   tunnel), rồi `cloudflared tunnel run <tên-tunnel>` (hoặc cài thành dịch vụ: `cloudflared service install`).
   Cloudflare tự cấp chứng chỉ và phục vụ HTTPS ở `https://<tên-miền>`; đoạn từ cloudflared tới web2api là HTTP trong
   máy/mạng Docker, không đi qua Internet.
5. **Cho web2api biết địa chỉ công khai:** cách chắc nhất là **đặt cố định** — biến `WEB2API_PUBLIC_URL=https://<tên-miền>`
   hoặc `PUT /api/dia-chi` (giá trị đặt qua API được ưu tiên hơn biến). Khi chưa đặt, web2api **đoán** từ yêu cầu đang
   tới: cloudflared chuyển nguyên `Host` là tên miền công khai (trừ khi đặt `httpHostHeader` trong cấu hình) và
   Cloudflare gắn `X-Forwarded-Proto: https`; web2api chỉ đọc `X-Forwarded-Proto` / `X-Forwarded-Host` khi đặt
   **`WEB2API_TIN_PROXY=1`** — chỉ bật khi MỌI đường vào web2api đều qua proxy, vì ai gọi thẳng cổng 3031 cũng tự gửi
   được hai header này. Header có nhiều giá trị khác nhau, ký tự lạ hay quá dài bị bỏ. Riêng uvicorn (máy chủ web bên
   trong ảnh) mặc định tự tin `X-Forwarded-Proto` từ kết nối đến từ chính `127.0.0.1` của container, kể cả khi
   `WEB2API_TIN_PROXY` tắt — không ảnh hưởng khách đi qua cổng Docker (đến từ địa chỉ khác).

#### c. Khuyến nghị Cloudflare Access cho trang quản trị (tuỳ chọn)

Trang giao diện web (`/`) và các API quản trị (`/api/*`) nên được bảo vệ thêm bằng lớp xác thực **Cloudflare Zero Trust / Access**:
- Thiết lập quy tắc Access chỉ cho phép email của bạn đăng nhập bằng mã OTP một lần hoặc tài khoản Google/GitHub.
- Có thể tạo chính sách Bypass (bỏ qua Access) riêng cho đường dẫn `/v1/*` để các ứng dụng OpenAI khách bên ngoài vẫn gọi được API trực tiếp thông qua Bearer token, hoặc dùng Service Tokens của Cloudflare Access.

#### d. Vì sao KHÔNG mở thẳng cổng ra Internet

Tuyệt đối **không mở cổng 3031 (Port Forwarding / NAT)** trên router mạng nhà ra Internet:
- **Nguy cơ nghe lén:** web2api chạy HTTP thuần. Mở cổng thẳng khiến mọi dữ liệu, bao gồm cả khoá quản trị và nội dung hội thoại, truyền dạng văn bản rõ (clear text) trên Internet, dễ bị kẻ xấu bắt gói tin và đánh cắp.
- **Nguy cơ bị tấn công trực diện:** mở cổng để lộ địa chỉ IP thật của nhà, thu hút các botnet quét cổng, tấn công dò mật khẩu và tấn công từ chối dịch vụ (DDoS).
- **Lợi ích của Cloudflare Tunnel:** không cần mở cổng router (cloudflared tự gọi RA Cloudflare), giấu địa chỉ IP nhà, khách ngoài chỉ nói HTTPS với Cloudflare; đoạn Cloudflare ↔ cloudflared cũng mã hoá.

#### e. Kiểm bằng `curl` đạt / không đạt

Kiểm tra kết nối trong mạng LAN:
```bash
curl -s http://<IP-máy-chủ>:3031/health
```
- **Đạt:** trả về `{"ok": true, "phien_ban": "..."}`.
- **Không đạt:** `Connection refused` (container chưa chạy hoặc sai cổng) hoặc `No route to host` (sai IP máy chủ, bị tường lửa chặn).

Kiểm tra kết nối qua Cloudflare Tunnel:
```bash
curl -s https://<tên-miền>/health
```
- **Đạt:** trả về `{"ok": true, "phien_ban": "..."}`.
- **Không đạt:** lỗi SSL hoặc mã HTTP `502 Bad Gateway` / `530` từ Cloudflare (tunnel chưa kết nối được tới cổng 3031 của web2api).

Kiểm tra gọi API bằng khoá quản trị:
```bash
curl -s -H "Authorization: Bearer <KHOÁ>" https://<tên-miền>/v1/models
```
- **Đạt:** trả về danh sách model `{"object": "list", "data": [...]}`.
- **Không đạt:** mã HTTP `401` nếu thiếu hoặc sai khoá quản trị.

#### f. Người dùng và bảo mật: khoá quản trị và khoá khách

- **Khoá quản trị** (`WEB2API_ADMIN_KEY` hoặc `/data/admin_key`): có **toàn quyền trên hệ thống** (gọi mọi API `/v1/*`, cài đặt, gỡ bỏ, xem cấu hình module và quản lý khoá khách). Chỉ dành riêng cho chủ máy quản trị; không chia sẻ cho người ngoài.
- **Khoá khách (Client API Key)**: cấp quyền cho ứng dụng khách hoặc người dùng khác trong nhà để gọi các dịch vụ AI chuẩn OpenAI (`/v1/*`), tách biệt hoàn toàn với quyền quản trị:
  - Khách gọi đường quản trị (`/api/*`, trang cấu hình) sẽ nhận mã `403` (không để lộ sự tồn tại của dữ liệu quản trị).
  - Khoá khách có **phạm vi quyền hạn (scope)** cụ thể theo nguyên tắc đặc quyền tối thiểu:
    - **Cú pháp mở rộng theo module:** hỗ trợ cả dạng chung `<kha_nang>` (áp dụng cho mọi module) và dạng giới hạn đích danh `<kha_nang>@<module>` (ví dụ `chat@module-a`). Lõi kiểm tra sự tồn tại của module khi tạo/sửa khoá (`POST /api/khoa-khach`, `POST /api/toi/khoa`, `PATCH /api/khoa-khach`) — module lạ trả `400 module_not_found`. Nếu module bị gỡ sau đó, quyền trên module đó tự động bị đóng (`403 insufficient_scope`).
    - **Khoá `*` KHÔNG còn bao gồm các khả năng nguy hiểm:** Khoá `*` chỉ bao gồm các khả năng đọc và suy luận an toàn (`chat`, `anh`, `anh_sua`, `video`, `noi`, `nghe`, `nhung`, `xep_hang`, `tim_kiem`, `thiet_bi:doc`, `thiet_bi:su_kien_doc`).
    - **Nhóm khả năng NGUY HIỂM cần cấp đích danh:** Mọi khả năng làm thay đổi thế giới ngoài, chạy mã, điều khiển thiết bị/trình duyệt, hoặc gửi dữ liệu ra ngoài (`thiet_bi:ghi`, `thiet_bi`, `thiet_bi:su_kien`, `trinh_duyet`, `trinh_duyet_mo`, `trinh_duyet_dong`, `trinh_duyet_ds`, `trinh_duyet_tao`, `trinh_duyet_cookie`, `gui_ra`, `gui_tin`, `kenh_ra`, `webhook`, các mã kết thúc bằng `:ghi`, bắt đầu bằng `gui:`, hoặc do module tự khai ở trường mở `nguy_hiem` trong manifest) BẮT BUỘC phải được cấp đích danh (ví dụ `thiet_bi:ghi`, `trinh_duyet`, `gui_ra@mod_id`). Gọi qua khoá `*` mà không được cấp đích danh sẽ nhận `403 insufficient_scope`.
    - **Chuyển tiếp an toàn cho khoá `*` hiện có:** Khoá `*` cũ vẫn chạy bình thường với các khả năng an toàn; các khả năng nguy hiểm hết hiệu lực ngay lập tức qua `*` và quản trị viên cần cấp lại quyền đích danh cho khách cần dùng. Kết quả kiểm tra khôi phục sao lưu (`khac_biet`) hiển thị cảnh báo rõ ràng khi khoá có `*`.
    - Gọi vượt quá phạm vi được cấp sẽ nhận lỗi `403 insufficient_scope` theo chuẩn OpenAI.
  - Danh mục `GET /v1/models` tự động lọc, chỉ hiển thị các model thuộc phạm vi mà khoá khách được phép dùng (bao gồm kiểm tra module).
  - Khách chỉ được **thu hẹp phạm vi** cho từng lượt gọi thông qua tiêu đề `X-Web2api-Scope` (hoặc `X-Scope`), không thể mở rộng và không thể sửa đổi phạm vi đã lưu hay tạo khoá khác.
  - **Lưu trữ an toàn:** Khoá thô (tiền tố `w2a_`) chỉ hiển thị **đúng một lần** khi tạo qua giao diện hoặc `POST /api/khoa-khach` (và khi xoay khoá). Tệp cấu hình `<WEB2API_DATA>/khoa_khach.json` (quyền 0600) chỉ lưu bản băm SHA-256; so khớp bằng so sánh thời gian hằng (`hmac.compare_digest`). Khoá không bao giờ được ghi vào nhật ký hay phản hồi sau khi tạo.
  - **Xoay khoá không gián đoạn (cửa sổ hai khoá):** Quản trị xoay khoá qua `POST /api/khoa-khach/{id}/xoay` (thân tuỳ chọn `{"cu_giay": <số nguyên>}`, mặc định 604800 / 7 ngày, tối đa 2592000 / 30 ngày, `0` = khoá cũ hết hạn ngay). Khoá mới được sinh và trả về một lần duy nhất; băm khoá hiện tại được lưu thành `bam_cu` kèm thời điểm hết hạn `cu_het_han` (ISO UTC). Trong cửa sổ hiệu lực, khoá cũ vẫn dùng được bình thường qua đường xác thực và chịu chung chính sách trần/trạng thái của chủ; hết cửa sổ hoặc bị xoay lần kế tiếp thì khoá cũ bị vô hiệu hoá (`401`). Khoá cũ hết hạn được dọn dẹp khỏi đĩa theo cách lười ở lần ghi kế tiếp.
  - **Vân tay khoá cho nhật ký:** Nhằm hỗ trợ đối chiếu dấu vết khi điều tra rò rỉ mà không làm lộ khoá thô hay bản băm SHA-256 có thể đoán ngược, hệ thống gán nhãn `khoa_van_tay` (16 ký tự hex đầu của HMAC-SHA256 băm khoá với khoá bí mật nội bộ 32 byte quyền 0600 tại `<WEB2API_DATA>/bi_mat/khoa_van_tay`). `khoa_van_tay` được ghi vào sổ nhật ký `quan_tri` ở các thao tác tạo/xoay/sửa/thu hồi khoá và các lần từ chối `403` trên đường quản trị. Danh sách khoá `GET /api/khoa-khach` hiển thị `van_tay`, `cu_het_han` và `co_khoa_cu` (tuyệt đối không trả `bam` hay `bam_cu`).
  - Khi khoá bị tắt (`bat: false`) hoặc thu hồi (xoá), mọi yêu cầu tiếp theo lập tức bị từ chối với mã `401`.
  - `khoa_khach.json` tồn tại mà đọc lỗi/hỏng/sai cấu trúc (mỗi bản ghi nạp qua CÙNG bộ kiểm của khôi phục `kiem_tep`: `id`, `bam` 64 hex thường, `bat` bool, `pham_vi`, `chu_id`, kiểu các trường còn lại; riêng trần độ dài nhãn không áp lúc nạp) → **đóng khi lỗi**: Bearer có dạng khoá khách (`w2a_` + 43 ký tự) trả `503 guest_key_store_unreadable` và KHÔNG bị đếm vào giới hạn sai khoá (lỗi hạ tầng, không phải đoán sai — khoá quản trị cùng IP không bị `429` lây); chuỗi dạng khác vẫn `401` và vẫn bị đếm; không bao giờ `500`, các đường tạo/sửa/thu hồi/liệt kê khoá trả `503 guest_key_store_unreadable` và tệp KHÔNG bao giờ bị ghi đè (kể cả nhịp đồng bộ đếm lượt). Khoá quản trị, `/health` và `POST /api/khoi-phuc` vẫn chạy — khôi phục tệp từ bản sao lưu là đường cứu.
  - Nhãn khoá (`nhan`) tối đa 200 ký tự khi tạo/sửa (`400 invalid_value`) — mọi khoá ứng dụng ghi ra đều khôi phục lại được.
  - `GET /api/khoa-khach` và `GET /api/toi/khoa` trả `pham_vi` (phạm vi gốc đã lưu) và `pham_vi_hieu_luc` (đúng thứ xác thực cấp: giao với trần hiện tại của chủ; khoá tắt, hết hạn hoặc chủ tắt/không còn → `[]`).
  - **Kiểm soát đồng thời:** Biến `WEB2API_KHACH_DONG_THOI` đặt trần số yêu cầu đồng thời tối đa cho mỗi khoá khách (mặc định 4; `0` = tắt tường minh). Biến `WEB2API_V1_DONG_THOI_TOAN_CUC` đặt trần đồng thời toàn cục cho `/v1` (mặc định 32; `0` = tắt; đầy ⇒ `429` + `Retry-After: 1`, không xếp hàng vô hạn, dùng acquire không chặn). Khoá quản trị cũng chịu trần toàn cục nhưng không chịu trần theo khoá. Mọi luồng stream nhả ô khi kết thúc hoặc ngắt giữa chừng.
  - **Hạn dùng và tự tắt khoá:** Khoá khách có trường tuỳ chọn `het_han` (ISO UTC); quá hạn ⇒ `401` như khoá bị tắt. Biến `WEB2API_KHACH_TU_TAT_NGAY` (mặc định 0 = tắt; >0 ⇒ khoá khách không dùng quá N ngày bị coi như tắt khi tra cứu, dựa trường `dung_cuoi` hoặc `tao_luc`). Tra cứu thời gian đóng khi lỗi (trường hỏng ⇒ coi như hết hạn).
  - **Sổ thao tác quản trị:** Kênh nhật ký `quan_tri` ghi nhận mọi thao tác tạo, sửa, thu hồi khoá khách và các lần yêu cầu bị từ chối `401`/`403` ở các đường quản trị (tuyệt đối không ghi nội dung khoá).
  - **Giao diện:** tab «Bảo mật & người dùng» (`He-thong-Bao-mat.dc.html`) cho phép xem danh sách khoá khách (nhãn, chip phạm vi, lần dùng cuối, số lượt), bật/tắt, thu hồi và tạo khoá mới. NV281: thêm mục «Khoá của module» — nơi DUY NHẤT tạo/dán/xoá khoá của module (mỗi module một khối neo `#khoa-module-<id>`; lưu qua đúng đường `POST /api/modules/{id}/cai`, xoá qua `DELETE /api/modules/{id}/khoa` — xoá chỉ bỏ cấu hình + tệp bí mật, mã module vẫn nằm trên đĩa nên dán khoá mới là chạy lại, không cần cài lại); `K.noiThemKhoa` trỏ module cần khoá sang neo này (trừ module thuộc AI → Tài khoản cần ĐĂNG NHẬP thì giữ đường về trang Tài khoản); nút «Thêm khoá» trong bảng chi tiết Module đã bỏ, thay bằng liên kết.

#### g. Tài khoản người dùng, phiên web và thiết lập admin ban đầu

Nhằm bảo vệ hệ thống khi triển khai qua tên miền công khai hoặc trong mạng nội bộ nhiều người dùng, web2api hỗ trợ hệ thống tài khoản người dùng và phiên đăng nhập web:

- **Mô hình tài khoản:**
  - Hai vai trò: `admin` (toàn quyền như khoá quản trị, quản lý người dùng, cấu hình module) và `user` (chỉ đăng nhập giao diện web, đổi mật khẩu của mình, tự quản lý tạo/thu hồi tối đa 10 khoá API cá nhân; không gọi được API quản trị `/api/*` và không dùng cookie phiên để gọi `/v1/*`).
  - Lưu trữ: `<WEB2API_DATA>/nguoi_dung.json` (quyền 0600, ghi nguyên tử qua tệp tạm). Tệp tồn tại mà đọc lỗi/hỏng/sai cấu trúc → **đóng khi lỗi**: các đường người dùng trả `503 user_store_unreadable`, đăng nhập trả `401` đồng nhất (một cảnh báo kênh `he_thong`), khoá API có chủ trả `401`, thiết lập lần đầu KHÔNG mở lại và tệp không bao giờ bị ghi đè — khôi phục tệp từ bản sao lưu. Chỉ khi tệp không tồn tại mới coi là chưa có tài khoản.
  - Tên đăng nhập: 3–32 ký tự `[a-z0-9._-]`, so sánh chữ thường không phân biệt hoa thường. Có thể tự sinh ngẫu nhiên dạng `nd-` + 6 ký tự base32.
  - Mật khẩu: băm bằng thuật toán an toàn `hashlib.scrypt` ($N=2^{14}, r=8, p=1$, muối ngẫu nhiên 16 byte), định dạng tự mô tả `scrypt$14$8$1$<muối b64>$<băm b64>`, so khớp bằng `hmac.compare_digest`. Quá trình băm chạy trong luồng riêng (`asyncio.to_thread`) với cờ semaphore giới hạn tối đa 2 phép tính song song để bảo vệ bộ nhớ RAM container (256 MB). Có thể tự sinh mật khẩu ngẫu nhiên 20 ký tự (bảng chữ loại trừ các ký tự dễ nhầm lẫn như `0`, `O`, `1`, `l`, `I`). Mật khẩu bản rõ chỉ trả về duy nhất một lần khi tạo hoặc đặt lại mật khẩu.
  - Bất biến admin cuối cùng: hệ thống bảo vệ nghiêm ngặt tài khoản admin duy nhất đang hoạt động (không thể hạ vai, tắt hoặc xoá tài khoản admin ĐANG BẬT cuối cùng; vi phạm trả mã `409`; xoá một admin đã tắt thì được).
  - Thân `PATCH`/`POST` kiểm kiểu ở biên: `bat` phải là `true`/`false`, `vai` là `"admin"`/`"user"`, `pham_vi_toi_da` là danh sách mã phạm vi (rỗng được = không quyền nào), trường chuỗi phải là chuỗi — sai → `400 invalid_value`. Hạ vai admin → user mà không kèm `pham_vi_toi_da` thì trần về mặc định của user (`["chat"]`).

- **Thiết lập admin lần đầu (chống chiếm quyền):**
  - Khi chưa có tài khoản admin nào trong hệ thống, lúc khởi động web2api tự sinh tệp mã thiết lập `<WEB2API_DATA>/ma_thiet_lap` (quyền 0600, chứa 20 ký tự ngẫu nhiên) và ghi một dòng nhật ký duy nhất chứa đường dẫn tệp (không ghi nội dung mã).
  - Khách truy cập web lần đầu kiểm tra qua `GET /api/thiet-lap` (`{"can_thiet_lap": true}`).
  - Thiết lập admin ban đầu thực hiện qua `POST /api/thiet-lap` với trường `ma_thiet_lap` = mã đọc từ tệp trên máy chủ hoặc khoá quản trị, cùng `ten_dang_nhap` và `mat_khau` BẮT BUỘC (thiếu → `400`, không sinh admin ngẫu nhiên). Chỉ chạy khi chưa có admin (`409` nếu đã có, kiểm lại trong cùng lần khoá ghi nên hai yêu cầu đồng thời chỉ tạo một admin) và qua cùng cổng IP `WEB2API_QT_IP_CHO_PHEP` với đường quản trị. Sau khi thiết lập thành công, tệp `ma_thiet_lap` tự động bị xoá bỏ hoàn toàn.
  - Quên mật khẩu admin: dùng khoá quản trị (Bearer) gọi `POST /api/nguoi-dung/{id}/dat-lai-mat-khau`.

- **Xác thực hai bước (2FA) và bỏ chặn đăng nhập:**
  - 2FA là TUỲ CHỌN, mặc định TẮT; người dùng tự bật ở Hệ thống → Bảo mật & người dùng → tab Bảo mật (TOTP RFC 6238, mã 6 số, 10 mã khôi phục dùng một lần chỉ lưu bản băm, chống phát lại: bước thời gian đã dùng không dùng lại được).
  - Bật 2FA thì `POST /api/dang-nhap` đúng mật khẩu CHƯA cấp phiên mà trả `401 can_ma_2fa` kèm vé tạm; bộ đếm sai CHƯA bị xoá cho tới khi qua bước hai (kẻ biết mật khẩu không xoá được dấu vết dò). Cổng IP quản trị áp cả ở bước hai.
  - Mất điện thoại: dùng mã khôi phục khi đăng nhập; hoặc quản trị bấm «Tắt 2FA» ở tab Người dùng (`POST /api/nguoi-dung/{id}/tat-2fa`); hoặc trên máy chủ `python -m app.dat_lai_2fa <tên_đăng_nhập>`.
  - Xác nhận lại phiên quản trị qua `POST /api/toi/xac-nhan-lai`: chưa bật 2FA thì dùng `mat_khau`; đã bật thì dùng `ma_2fa` (TOTP hoặc mã khôi phục), mật khẩu bị từ chối. `khoa_quan_tri` vẫn là bằng chứng gốc được chấp nhận. Tạo/xoá khoá khách và tạo/xoá người dùng qua các route quản trị đều cần cửa sổ step-up cho phiên web; Bearer quản trị vẫn được miễn. Đường quản trị tắt 2FA hộ giữ ngoại lệ không cần step-up để khôi phục khi kho 2FA hỏng; vẫn cần quản trị và CSRF khi dùng phiên web.
  - Đổi mật khẩu của chính mình qua `POST /api/toi/mat-khau`: chưa bật 2FA cần `mat_khau_cu` và `mat_khau_moi`; đã bật cần `ma_2fa` và `mat_khau_moi`, không cần mật khẩu cũ. Bằng chứng 2FA phải xác minh ngay trong lời gọi, không dùng cửa sổ step-up. Ngân sách dò mã dùng chung với xác nhận lại và hiển thị mật khẩu VNC; kho 2FA hỏng trả `503`, không bỏ qua 2FA.
  - Khoá đăng nhập: đăng nhập sai nhiều lần thì tài khoản (hoặc IP) bị chặn tạm; màn hình đăng nhập cố ý KHÔNG báo «đang bị chặn». Quản trị xem và bỏ chặn ở tab Bảo mật → «Khoá đăng nhập» (`GET`/`POST /api/bao-mat/khoa-dang-nhap[/bo-chan]`). Giao diện chia hai tab con: «Bảo mật» (2FA, khoá đăng nhập, sao lưu, khoá API của tôi, đổi mật khẩu) và «Người dùng» (tài khoản, khoá khách; chỉ admin).

- **Đăng nhập và phiên làm việc web:**
  - `POST /api/dang-nhap`: Đăng nhập bằng `ten_dang_nhap` và `mat_khau`. Tên không thể là tài khoản (sai mẫu, quá dài, sai kiểu) → cùng `401` đồng nhất kèm băm giả và KHÔNG được ghi vào bộ đếm sai (bộ đếm chỉ giữ tên đúng mẫu, ≤ 32 ký tự). Tên sai mẫu để lại MỘT dòng nhật ký `quan_tri` (tên cắt gọn), tối đa một dòng mỗi IP mỗi phút. Đường này không chịu cổng IP quản trị trước khi kiểm mật khẩu (người dùng thường đăng nhập từ ngoài); tài khoản `admin` mật khẩu đúng mà IP ngoài `WEB2API_QT_IP_CHO_PHEP` → `403 ip_not_allowed`, không tạo phiên (sai mật khẩu vẫn `401` đồng nhất). Phiên vai `admin` dùng từ IP ngoài `WEB2API_QT_IP_CHO_PHEP` bị `403 ip_not_allowed` ở MỌI chỗ (`/api/toi/*`, `/api/dang-xuat`, `/v1/*`, đường quản trị), loopback trực tiếp vẫn qua.
  - Phản hồi mang bí mật một lần (`csrf`, `mat_khau`, `mat_khau_moi`, khoá thô) kèm `Cache-Control: no-store`: `POST /api/thiet-lap`, `POST /api/dang-nhap`, `GET /api/toi`, `POST /api/toi/khoa`, `POST /api/khoa-khach`, `POST /api/nguoi-dung`, `POST /api/nguoi-dung/{id}/dat-lai-mat-khau`.
  - Chống tấn công thời gian (timing attack): khi tên đăng nhập không tồn tại, hệ thống tự động băm một chuỗi giả để giữ độ trễ phản hồi tương đương với tài khoản thật.
  - Chống dò quét mật khẩu (khoá hai tầng): kết hợp bộ đếm IP (`gioi_han.py`) và bộ khoá hai tầng an toàn, loại bỏ nguy cơ kẻ lạ khoá admin từ xa:
    - **Tầng 1 (theo cặp IP, tên):** 5 lần sai liên tiếp (`WEB2API_DANG_NHAP_SAI_TOI_DA`) trong 15 phút (`WEB2API_DANG_NHAP_KHOA_PHUT`) → tạm khoá cặp `(IP, tên)` đó trong 15 phút. Kẻ lạ từ IP khác thử sai chỉ tự khoá chính mình; người dùng thật ở IP khác vẫn đăng nhập bình thường.
    - **Tầng 2 (theo tên toàn cục ở ngưỡng cao):** 50 lần sai liên tiếp (`WEB2API_DANG_NHAP_TOAN_CUC_SAI_TOI_DA`, mặc định 50) trong cùng cửa sổ 15 phút → tạm khoá tên tài khoản đối với mọi IP để chống tấn công phân tán (distributed brute-force từ nhiều IP botnet). Người dùng thật không bao giờ chạm tới ngưỡng này.
    - Đóng khi lỗi: kiểm tra khoá cặp và khoá tên TRƯỚC khi kiểm mật khẩu; đăng nhập thành công xoá bộ đếm của cặp và chỉ trừ đi số lần sai do chính cặp đó đóng góp ở tầng 2, không xoá trắng bộ đếm toàn cục. Thử mật khẩu cũ sai ở `POST /api/toi/mat-khau` đếm chung bộ khoá này; mật khẩu bị đổi/đặt lại ở nơi khác trong lúc đang đổi → `409 password_changed_concurrently` (không ghi đè lần đặt lại của admin). Mật khẩu dài hơn 128 ký tự (trần của chính sách đặt mật khẩu) bị coi là sai mà không băm chuỗi dài (vẫn chạy một lượt băm giả).
  - Bảng ngưỡng giới hạn và bảo vệ mặc định của từng đường:
    | Đường / Cơ chế | Ngưỡng sai / Cửa sổ | Thời gian khoá / Hành vi khi vượt | Biến môi trường cấu hình |
    |---|---|---|---|
    | **Bearer API** (`/v1/*`, `/api/*`) | 30 lỗi 401 / 60 giây | Khoá IP 60 giây (trả về `429 Too Many Requests` kèm `Retry-After`) | `WEB2API_RL_LOI_XAC_THUC=30`, `WEB2API_RL_CUA_SO_GIAY=60`, `WEB2API_RL_KHOA_GIAY=60` |
  - **Cách đếm sai khoá (NV47/NV99):** đếm theo cặp (IP, băm SHA-256 của khoá thử), nên kẻ lặp MỘT khoá sai chỉ khoá cặp đó, không khoá được người dùng khoá đúng cùng IP (sau NAT/proxy). Kẻ thử hơn 10 khoá sai KHÁC NHAU trong cửa sổ thì bị khoá cả IP (chống dò khoá). Khoá (băm) đã xác thực ĐÚNG từ IP đó trong vòng 1 giờ vẫn qua khi IP bị khoá lây; khoá chưa từng đúng từ IP đó thì không được kiểm khi IP bị khoá (không tạo «oracle» cho kẻ đoán); khoá đã sai lại (đổi/thu hồi) thì hết tin cậy.
    | **Đăng nhập web** (`POST /api/dang-nhap`) | **Tầng 1:** 5 sai / 15 phút theo `(IP, tên)`<br>**Tầng 2:** 50 sai / 15 phút theo tên toàn cục | **Tầng 1:** Khoá cặp `(IP, tên)` 15 phút (trả `401`)<br>**Tầng 2:** Khoá tên toàn cục 15 phút (trả `401`)<br>Chịu thêm trần IP chung 30 lỗi/60s → khoá IP 60s (`429`) | `WEB2API_DANG_NHAP_SAI_TOI_DA=5`, `WEB2API_DANG_NHAP_TOAN_CUC_SAI_TOI_DA=50`, `WEB2API_DANG_NHAP_KHOA_PHUT=15` |
    | **Thiết lập admin** (`POST /api/thiet-lap`) | Cùng cổng IP `WEB2API_QT_IP_CHO_PHEP` | Chỉ thiết lập được khi chưa có admin (`409` khi đã có); chịu thêm trần IP chung 30 lỗi/60s → `429` | `WEB2API_QT_IP_CHO_PHEP`, `WEB2API_RL_LOI_XAC_THUC=30` |
    | **noVNC đổi vé** (`POST /novnc/dang-nhap`) | 30 lỗi đổi vé 401 / 60 giây | Đổi vé sai trả 401 đếm vào lỗi xác thực IP: vượt 30 lỗi/60s → khoá IP 60s (`429`); trần kho vé 10.000 vé | `WEB2API_RL_LOI_XAC_THUC=30`, trần `TOI_DA_VE=10000` |
  - Phiên đăng nhập: sinh token ngẫu nhiên 256-bit an toàn mật mã học, lưu trong `<WEB2API_DATA>/phien_web.json` (quyền 0600, chỉ lưu bản băm SHA-256). Giới hạn tối đa 5 phiên hoạt động đồng thời cho mỗi người dùng (phiên cũ nhất tự động bị đẩy ra khi tạo phiên thứ 6).
  - Cookie phiên: tên cookie là `__Host-w2a_phien` (khi kết nối qua HTTPS an toàn) hoặc `w2a_phien` (khi kết nối HTTP nội bộ), kèm cờ `HttpOnly`, `SameSite=Strict`, `Path=/`.
  - Hạn phiên: hết hạn do nhàn rỗi sau `WEB2API_PHIEN_WEB_RANH_GIO` (mặc định 8 giờ không hoạt động) và hết hạn tuyệt đối sau `WEB2API_PHIEN_WEB_TOI_DA_NGAY` (mặc định 7 ngày kể từ lúc tạo).
  - Token phiên trong cookie phải đúng dạng (43 ký tự `[A-Za-z0-9_-]`); sai dạng coi như không có phiên (`401`).
  - Thu hồi phiên: đổi mật khẩu hoặc xoá/tắt tài khoản lập tức thu hồi toàn bộ các phiên đang hoạt động của người dùng đó (bật lại không làm sống lại phiên cũ). Đăng xuất `POST /api/dang-xuat` thu hồi phiên hiện tại và xoá cookie với cùng thuộc tính lúc đặt (`__Host-` kèm `Secure`).

- **Bảo vệ chống giả mạo yêu cầu chéo trang (CSRF):**
  - Mọi phiên web được cấp một mã `csrf_token` ngẫu nhiên khi đăng nhập hoặc kiểm tra thông tin.
  - Mọi yêu cầu thay đổi dữ liệu (`POST`, `PUT`, `PATCH`, `DELETE`) xác thực bằng cookie phiên web BẮT BUỘC phải gửi kèm tiêu đề HTTP `X-CSRF-Token` khớp với CSRF token của phiên (thiếu, sai hoặc sai dạng trả về mã `403 csrf_token_invalid`).
  - Các yêu cầu xác thực bằng Bearer token (khoá quản trị hoặc khoá API khách) được miễn trừ kiểm tra CSRF token.

- **Khoá API cá nhân của người dùng:**
  - Khoá khách tạo bởi người dùng được gắn định danh `chu_id` trỏ về tài khoản sở hữu.
  - Người dùng vai `user` chỉ có thể xem danh sách và thu hồi các khoá API do chính mình tạo qua `GET /api/toi/khoa` và `DELETE /api/toi/khoa/{id}`.
  - Khi tài khoản người dùng bị tắt (`bat: false`) hoặc bị xoá, toàn bộ khoá API thuộc sở hữu của người dùng đó lập tức bị vô hiệu hoá khi gọi `/v1/*` (trả về `401`).
  - Phạm vi khoá do người dùng tạo (`POST /api/toi/khoa`): không nêu `pham_vi` = đúng trần `pham_vi_toi_da`; đã nêu thì phải là danh sách KHÔNG rỗng gồm `*` hoặc mã khả năng (`[a-z][a-z0-9_]`, có thể kèm `:<mã>`) nằm trong trần (`400`/`403` nếu không). Danh sách rỗng KHÔNG BAO GIỜ nghĩa là «tất cả».
  - Phạm vi HIỆU LỰC của khoá có chủ ở mỗi lượt `/v1/*` = giao của phạm vi khoá với trần HIỆN TẠI của chủ (admin → `*`): hạ trần hoặc hạ vai thu hẹp ngay mọi khoá đã cấp, nâng lại thì rộng lại.

### Vận hành hằng ngày

```bash
docker compose logs -f web2api      # nhật ký (Ctrl+C để thoát)
docker compose ps                   # trạng thái, cột sức khoẻ (healthy)
docker compose restart              # khởi động lại
docker compose down                 # dừng và xoá container — dữ liệu trong volume VẪN CÒN
docker volume rm web2api-data       # xoá HẲN dữ liệu — không lấy lại được
```

**Cập nhật lõi**: `git pull`, `docker compose pull`, `docker compose up -d` (dựng tại chỗ: `docker compose up -d
--build`). Dữ liệu và module nằm trong volume nên giữ nguyên. Module **không** cập nhật theo ảnh: bản mới được báo
ở ô module («Có bản mới») và cập nhật bằng nút «Cập nhật». Muốn lõi tự cập nhật theo ảnh GHCR bằng Watchtower thì
đổi nhãn `com.centurylinklabs.watchtower.enable` trong `docker-compose.yml` thành `"true"`.

**Sao lưu / khôi phục qua API (`POST /api/sao-luu`, `POST /api/khoi-phuc`):**

Web2api cung cấp API xuất và nhập toàn bộ cấu hình hệ thống trong một tệp duy nhất (.w2a):

1. **Xuất bản sao lưu (`POST /api/sao-luu`)**:
   - Xác thực: chỉ khoá quản trị (`QT`); khách `403`; không khoá `401`.
   - Thân JSON: `{"mat_khau": "<≥ 12 ký tự> | null", "kem_phien": false}` — `kem_phien` chỉ nhận `true`/`false` thật (chuỗi `"false"` → `400`).
   - Định dạng: tar KHÔNG nén chứa `manifest.json` (phiên bản, ngày tạo, danh sách tệp kèm sha256 và kích thước, danh sách module git id + sha_commit) rồi các tệp.
   - Có `mat_khau`: toàn bộ tệp tar được mã hoá bằng AES-256-GCM với khoá dẫn xuất từ mật khẩu bằng scrypt (N=2^15, r=8, p=1; muối 16 byte, nonce 12 byte, tham số scrypt ở đầu tệp, AEAD dùng đầu tệp làm Associated Data).
   - `"day_du": true` (máy chủ Rust, bắt buộc kèm `mat_khau`, thiếu thì `400 can_mat_khau`): gói đời 2 chứa MỌI kho dữ liệu, gồm tài khoản người dùng, quyền, vai, thiết bị và sổ chi tiêu; không chứa phiên web, nhật ký, tệp sinh ra, mã module. Mục nào không vào thì ghi lý do ở `bo_qua` trong `thong_tin.json`. Tổng ≤ 512 MiB. Gói này CHƯA khôi phục được qua `POST /api/khoi-phuc`. Các giới hạn 1 MiB, 2 MiB, 256 tệp bên dưới chỉ áp cho gói thường.
   - Không có `mat_khau`: bản sao lưu KHÔNG chứa thư mục `bi_mat/` lẫn phiên tài khoản (manifest nêu rõ «đã bỏ bí mật vì không có mật khẩu»).
   - Phiên tài khoản (`bi_mat/phien/`): mặc định tắt; chỉ đưa vào khi quản trị đặt rõ `kem_phien=true` và có mật khẩu.
   - Giới hạn (CÙNG trần với khôi phục — ứng dụng không tạo bản mà chính nó sẽ từ chối): mỗi tệp ≤ 1 MiB, tổng ≤ 2 MiB, ≤ 256 tệp; vượt → `400 sao_luu_qua_lon`.
   - Sao lưu/khôi phục kiểm đường chuẩn nằm dưới gốc dữ liệu trước khi đọc, ghi hoặc hoàn tác; symlink hiện hữu ở tệp hay thư mục cha bên dưới gốc bị từ chối (`409 duong_kho_khong_an_toan`). Đây là kiểm theo tên tại thời điểm kiểm: lần mở/ghi/hoàn tác tiếp theo vẫn dùng tên đường, nên không ngăn được tiến trình có quyền ghi filesystem thay tệp/thư mục cha đồng thời (TOCTOU). Gốc dữ liệu cấu hình được tin cậy, kể cả khi chính gốc là symlink. Khi thao tác, phải bảo đảm cây dữ liệu không bị tác nhân khác thay đổi; khoá nội bộ không ràng buộc cây đĩa trước tác nhân đó.
   - **Lưu ý bảo mật quan trọng:** Bản sao lưu có mật khẩu chứa khoá API của các module — **cất như mật khẩu**, không chia sẻ công khai. **Khoá quản trị không nằm trong bản sao lưu** (đặt lại bằng biến môi trường hoặc tệp riêng).

2. **Khôi phục cấu hình (`POST /api/khoi-phuc`)** — tệp tải lên là dữ liệu NGƯỜI KHÁC có thể đã soạn, nên không tệp nào được ghi thẳng:
   - Xác thực: chỉ quản trị viên. Đọc thân multipart/form-data qua `app/yeu_cau_da_phan.py` tuân trần `WEB2API_TEP_TOI_DA_MB`. Một lượt khôi phục tại một thời điểm (lượt thứ hai → `429 khoi_phuc_dang_chay`).
   - Trường: `tep` (đúng 1 tệp .w2a), `mat_khau` (nếu bản sao lưu mã hoá), `che_do` (`"kiem"` mặc định hoặc `"ap_dung"`; giá trị khác → `400`), `sha256` (bắt buộc với `"ap_dung"`: đúng sha256 mà `"kiem"` trả cho CHÍNH tệp đó; thiếu/lệch → `409 chua_kiem_dung_tep`).
   - Định dạng + toàn vẹn (`400 sao_luu_khong_hop_le`): nhận dạng và phiên bản đầu tệp, phiên bản manifest; tham số scrypt phải đúng bộ ứng dụng dùng — lạ thì từ chối TRƯỚC khi băm (header giả không được bắt máy chủ cấp 1 GiB RAM); giải mã AEAD (sai mật khẩu hoặc bị sửa byte → lỗi chung, không để lộ lý do); chỉ tar không nén (gzip/bz2/xz là đường bom nén); trần kiểm theo header ngay khi thấy, trước khi đọc nội dung (chọn theo RAM sau khi đọc JSON — JSON đối kháng nở ~26 lần): mỗi tệp ≤ 1 MiB, tổng ≤ 2 MiB, ≤ 256 tệp; từ chối symlink, hardlink, thiết bị, đường dẫn `../`, tuyệt đối, tên trùng; sha256 và kích thước khớp manifest. KDF, giải mã, đọc tar và ghi đĩa chạy ở luồng phụ.
   - **Mỗi tệp qua bộ kiểm của CHÍNH module sở hữu** (`_BO_KIEM` trong `app/sao_luu.py`; tệp không có bộ kiểm thì không khôi phục được): `nguon_git.json` → `nguon_git.kiem_cau_hinh` (cùng bộ kiểm của `PUT /api/nguon-git` và của lượt đọc tệp); `tu_xa.json` → `so_module.kiem_ban_ghi_tu_xa` (cùng bộ kiểm của đăng ký, base_url qua `kiem_url_lan`); `modules.json` → `kho.kiem_tep_modules` + `kho.kiem_cau_hinh_cong_khai` theo manifest module; `khoa_khach.json` → `khoa_khach.kiem_tep` (`bam` 64 hex, `bat`, `pham_vi` bắt buộc đúng kiểu); `combo.json` → `combo.kiem_hinh_dang`; `dia_chi.json` → `dia_chi.kiem_tra_va_chuan_hoa_url`; `model.json` → `kho.kiem_cai_dat_model`; `bi_mat/*` phải là đối tượng JSON (`bi_mat/danh_tinh.json` có bộ kiểm riêng: id đúng khuôn, email đúng khuôn, không trùng — NV79). Sai → `400` nêu tệp và quy tắc. Thứ được ghi là bản ĐÃ KIỂM (chuẩn hoá), không phải bytes thô.
   - Riêng `bi_mat/khoi_phuc_phien.json` dùng bộ chuẩn hoá của `app/khoi_phuc_phien.py`, giống đường đọc trạng thái: bỏ mục sai kiểu và văn bản tự do, kiểm các trường điều khiển/tiến trình, dựng lại hướng dẫn từ tín hiệu có cấu trúc.
   - Cấu hình trong `modules.json` chỉ được ghép vào kho cấu hình module dùng bộ kiểm đối tượng chung. Nếu ID module trùng đường kho chuyên dụng đã có bộ kiểm sở hữu riêng, khôi phục trả `400 sao_luu_khong_hop_le` trước khi đọc/ghi kho đó; cấu hình module không được thay nội dung kho của lõi.
   - Bản KHÔNG mật khẩu: không chứa `bi_mat/` (kể cả danh tính) — chỉ cấu trúc công khai; bản có mật khẩu chứa `bi_mat/` gồm `danh_tinh.json`.
   - **Đối chiếu với trạng thái đang có** — không nới an toàn, không đổi hướng khoá:
     * `nguon_git.json`: `tu_dong` và `yeu_cau_chu_ky` GIỮ giá trị đang có (chưa cấu hình = tắt) — khôi phục không bật tự cài, không tắt bắt chữ ký. Đổi `repo`/`nhanh`/`thu_muc` so với nguồn đang có (hoặc đặt nguồn mới khi `<DATA>/modules/` đã có module) thì GIỮ NGUYÊN cả tệp (lần đồng bộ đầu của nguồn mới tải bản của nguồn đó cho module đã cài, chờ quản trị duyệt) — đổi nguồn làm tay ở Hệ thống → Module.
     * `khoa_khach.json`: khoá ĐANG có chủ (`chu_id`; khớp theo id HOẶC theo băm — đổi id/hoán đổi băm không lách được) mà bản sao lưu bỏ hoặc đổi chủ → TỪ CHỐI (`409 khoi_phuc_xung_dot`) — khoá sẽ thoát trần của chủ và không còn tắt theo chủ. Gán chủ cho khoá chưa có chủ (thu hẹp) chỉ được đánh dấu `doi_chu`. `nguoi_dung.json` KHÔNG nằm trong bản sao lưu (chứa băm mật khẩu): khoá có chủ mà chủ không tồn tại/đang tắt trên máy đích vẫn khôi phục được nhưng bị đóng (`401`) — `kiem` nêu `canh_bao` «sẽ bị đóng sau khôi phục» ở khoá đó.
     * `tu_xa.json` / `modules.json`: id mà khoá `bi_mat/<id>.json` đang có trên máy và bản sao lưu KHÔNG mang khoá thay thế, nếu `base_url` (module từ xa) hoặc cấu hình công khai (module có mã) khác hiện tại → TỪ CHỐI (`409 khoi_phuc_xung_dot`): khoá cũ sẽ bị gửi tới địa chỉ mới. Gỡ module đó rồi khôi phục, hoặc dùng bản sao lưu có mật khẩu (mang khoá của chính nó). Module từ xa trùng id/tiền tố module có mã, combo trùng tiền tố module → từ chối.
   - Chế độ `"kiem"`: không ghi gì; trả `sha256`, `se_ap_dung`, `se_bo`, `giu_lai`, `tu_choi`, `co_the_ap_dung` và `khac_biet` — nguồn git (hiện tại / bản sao lưu / sẽ ghi), từng module từ xa (`base_url` đã bỏ userinfo, so với hiện tại), từng module (trường công khai đổi), khoá khách (số khoá, phạm vi và `chu_id` từng khoá, `trang_thai` `moi`/`doi_bam`/`doi_chu`/`doi`/`giu_nguyen`, cờ `mo_rong_pham_vi` khi khoá mới có `*` hoặc phạm vi rộng hơn bản đang có, cờ `bat_lai` khi khoá thô đang tắt sẽ được bật lại, `canh_bao` cho khoá mới/đổi có `*`, khoá bật lại và khoá có chủ không dùng được, khoá sẽ mất, `kho_hien_tai_hong` — không trả băm), tệp bí mật. Giao diện Hệ thống → Bảo mật chỉ bật «Áp dụng» sau khi kiểm tra đạt với chính tệp đó và hỏi xác nhận.
   - Chế độ `"ap_dung"` (cùng kế hoạch với `"kiem"`; còn mục bị từ chối → `409`, không ghi):
     * Lưu trạng thái hiện có sang `<DATA>/.truoc-khoi-phuc-<thời điểm>-<ngẫu nhiên>/` (thư mục 0700, giữ tối đa 3 bản, xoá bản cũ nhất); phản hồi nêu `ban_truoc.thu_muc` và `ban_truoc.so_ban_giu`.
     * Ghi nguyên tử từng tệp (tệp tạm cùng thư mục → fsync → `os.replace`; 0600 cho bí mật, khoá khách và combo, 0644 cho tệp công khai). Thư mục `bi_mat/`, `bi_mat/phien/…` chưa có thì tạo với quyền 0700; thư mục gốc dữ liệu không bị đổi quyền.
     * Lỗi giữa chừng, hoặc kiểm chứng sau ghi không đạt (đọc lại TỪNG khoá khách của bản sao lưu đúng như đã ghi — id, bật, phạm vi, chủ — và thấy được qua đường tra của xác thực; phạm vi/bật HIỆU LỰC theo trần chủ không bị so với tệp; từng module từ xa phải đang chạy) → phục hồi mọi tệp đã ghi từ bản `.truoc-khoi-phuc-*` vừa tạo, xoá tệp chưa có trước đó, báo `500 khoi_phuc_da_hoan_tac` (hoàn tác không trọn → `500 khoi_phuc_hoan_tac_loi` kèm tên thư mục bản trước).
     * **Giữ nguyên khoá khách:** bản ghi khoá khách (đã băm) từ bản sao lưu thay kho khoá khách — khoá cũ của ứng dụng khách vẫn dùng được ngay.
     * Khoá quản trị hiện tại KHÔNG bị thay đổi.
     * Nạp lại sổ module (`nap_lai_tu_kho`): module từ xa theo `tu_xa.json` mới phục vụ ngay; module có mã đang chạy mà cấu hình/bí mật đổi được dựng lại từ kho.
     * Nhật ký kênh `quan_tri` ghi nhận mọi lần sao lưu/khôi phục thành công và thất bại (tuyệt đối không ghi mật khẩu hay khoá).
   - **Bản `.truoc-khoi-phuc-*` CHỨA KHOÁ THẬT dạng rõ** (chép cả `bi_mat/`, kể cả phiên tài khoản): chỉ chủ tiến trình đọc được (0700), nhưng nằm trong volume và trong mọi bản sao lưu thủ công toàn bộ `/data`. Không cần nữa thì xoá tay: `docker compose exec web2api sh -c 'rm -r /data/.truoc-khoi-phuc-*'`.

Cách sao lưu thủ công bằng lệnh shell (dành cho người vận hành trực tiếp trên máy chủ):

```bash
docker compose exec -T web2api tar czf - -C /data . > sao-luu-web2api.tgz     # sao lưu toàn bộ /data
docker compose exec -T web2api tar xzf - -C /data < sao-luu-web2api.tgz       # khôi phục, rồi: docker compose restart
```

**Gỡ module**: nút «Gỡ» ở bảng chi tiết, hoặc:

```bash
curl -s -X DELETE -H "Authorization: Bearer $K" $W/api/modules/gemini-api
```

Lệnh dừng module, xoá cấu hình và khoá của nó và xoá `/data/modules/<id>/` (module chưa liên kết cũng gỡ được);
mọi tab chỉ do nó mang lại biến mất. Module còn trên git lại thành «Chưa cài». Khi bật `tu_dong`, web2api nhớ bản
vừa gỡ và không tự cài lại đúng bản đó. Module từ xa gỡ cùng cách; module đi kèm ảnh chỉ gỡ được cấu hình.

## 7. Lưu ý: bảo mật, sự cố, giới hạn

### Bảo mật

- **Khoá quản trị** mở được mọi thứ (gọi model, cài/gỡ module). Đổi khoá: `docker exec web2api rm /data/admin_key`
  — lần gọi kế tiếp web2api tự sinh khoá mới; hoặc đặt `WEB2API_ADMIN_KEY`.
- **Đừng mở cổng web2api ra Internet** khi chưa có HTTPS và proxy ngược đứng trước: khoá đi trong header, không mã
  hoá trên `http://`.
- **Module chạy trong tiến trình lõi**, quyền như lõi: ai đẩy được lên nhánh git được theo dõi thì chạy được mã
  trong web2api. Chỉ theo dõi kho tin cậy; để `tu_dong` tắt (mặc định) hoặc bật kèm `yeu_cau_chu_ky`; token GitHub
  nếu dùng thì **chỉ đọc**.
- **Kho public**: mọi người đọc được mã module và toàn bộ lịch sử commit — không đưa khoá, mật khẩu, địa chỉ nội
  bộ vào module; bí mật nhập lúc liên kết (trường `bi_mat`), lưu ở `/data/bi_mat/` quyền 0600.
- Lõi che khoá đã biết và các mẫu token trước khi ghi nhật ký; các trường bí mật cấu hình chỉ hiện dạng che `…abcd`. Đây không phải bảo đảm mọi nội dung lỗi đều sạch: một số kết quả cài/sức khoẻ/hành động/tích hợp và mã lỗi thượng nguồn còn do module hoặc nguồn cung cấp, bộ che có thể bỏ sót bí mật không nhận diện được. Không đưa bí mật vào văn bản/mã lỗi; chỉ chia sẻ phản hồi và nhật ký sau khi kiểm tra. Các tuyến API quản trị (`/api/he-thong`, `/api/modules`, `/api/modules/catalog`, `/api/tinh-nang`) đòi hỏi khoá quản trị hoặc phiên quản trị viên.
- Giao diện web sử dụng phiên cookie HttpOnly `w2a_phien` và header `X-CSRF-Token` lưu trong bộ nhớ; không còn lưu khoá quản trị trên trình duyệt. Khoá API dán vào form bị xoá khỏi trang ngay khi gửi.

#### Nhật ký chống sửa lén (chuỗi băm)

Mỗi bản ghi nhật ký mới mang `truoc` (băm SHA-256 của bản ghi liền trước, hoặc `"GOC"`) và `bam`
(SHA-256 của `truoc` + bản ghi đã chuẩn hoá sau khi che bí mật). Sửa/xoá/đổi chỗ/chèn một dòng ở giữa
làm đứt chuỗi và bị phát hiện bằng `GET /api/nhat-ky/chuoi` (chỉ quản trị): `ok`, `so_ban_ghi`,
`neo_dau`, `dau_cuoi`, `loi` (`bam_sai` — nội dung bị sửa; `dut_chuoi` — mất liên kết; `thieu_bam_giua_chuoi`
— dòng chèn tay). `so_loi` là tổng lỗi, còn `loi` chỉ giữ tối đa 20 mục.
Mỗi mục lỗi có `tep`, `dong` (dòng vật lý trong tệp, từ 1), `luc` (thời điểm
bản ghi, `null` nếu không hợp lệ), và `vi_tri` (thứ tự dòng không rỗng trên toàn
chuỗi tệp, từ 1). Không dùng `vi_tri` làm số dòng trong một tệp riêng.

Khi kiểm nền, lỗi chưa báo tạo cảnh báo ở log vận hành và kênh `he_thong`, kèm
vị trí/thời điểm lỗi mới đầu tiên. Lõi chỉ nhớ điểm đã báo trong bộ nhớ của tiến trình;
xoay tên tệp không làm lỗi cũ thành mới, còn khởi động lại sẽ báo lại lỗi còn tồn tại.
Tệp dấu cũ `nhat_ky/chuoi_da_bao.json` không còn được dùng.
`GET /api/nhat-ky/chuoi` quét các tệp nhật ký còn giữ độc lập với cache cảnh báo, vẫn trả `ok=false` cho lỗi đã báo. Khi vận hành, gọi đường này bằng quyền quản trị để kiểm trực tiếp; không suy ra chuỗi nguyên vẹn chỉ vì không có cảnh báo mới và không cần xoá cache hay khởi động lại để kiểm.
Chuỗi SHA-256 không khoá không chống được người có quyền viết lại toàn bộ nhật ký và tính lại băm.

Cách neo ngoài: định kỳ gọi `GET /api/nhat-ky/chuoi`, lưu thời điểm, `neo_dau`, `dau_cuoi` và `so_ban_ghi` vào sổ độc lập ngoài quyền sửa của tiến trình web2api. Giữ bản sao nhật ký tương ứng nếu cần đối chứng sau khi xoay vòng. Nếu chưa có bản ghi mới hay xoay vòng, so cả hai đầu và số bản ghi với mốc đã lưu. Nếu có bản ghi mới, kiểm mốc `dau_cuoi` cũ còn trong phần lịch sử được giữ và chuỗi liên kết từ đó tới đầu cuối mới; thay đổi đầu chuỗi phải đối chiếu chính sách xoay vòng và bản sao độc lập. API hiện không tự nhận hoặc đối chiếu neo ngoài.

Giới hạn đã biết: khi không có neo độc lập, xoá trọn ĐẦU hoặc ĐUÔI (kể cả xoá hết) vẫn có thể trả `ok=true`; không cần sửa sổ neo để tạo kết quả đó. Chỉ so `dau_cuoi` cũng không phát hiện cắt đầu nếu đầu cuối còn nguyên. `ok=true` chỉ có nghĩa bộ kiểm không tìm thấy lỗi trong các bản ghi đọc được, không chứng minh nhật ký đầy đủ; dòng JSON hỏng bị bỏ qua. `xoa_cu` / xoay vòng làm mất đầu chuỗi là hợp lệ (bản ghi đầu còn lại thành điểm bắt đầu mới, `neo_dau` đổi). Tắt khẩn cấp bằng `WEB2API_NHAT_KY_CHUOI_BAM=0` (mặc định `1`).

### Xử lý sự cố thường gặp

| Hiện tượng | Nguyên nhân và cách xử lý |
|---|---|
| `401` «Thiếu hoặc sai khoá quản trị» / trang báo «Khoá sai hoặc thiếu» | Thiếu header `Authorization: Bearer <khoá>` hoặc khoá sai; trên trang bấm «Đổi khoá» và dán lại. Lấy lại: `docker exec web2api cat /data/admin_key`. |
| Gõ địa chỉ Studio / Hệ thống → AI mà bị đưa về trang Module kèm «… chưa mở được» | Tab đó chưa đủ điều kiện (ví dụ chưa cài module chat nào). Dòng thông báo nói rõ cần cài/liên kết gì. |
| Studio hiện «Chưa có khoá cho …» và không gửi được | Module đã cài nhưng chưa liên kết. Bấm nút trong khung đó (tới Hệ thống → AI → Tài khoản) để thêm khoá. |
| `404` «không thuộc module nào» | Tên model thiếu tiền tố hoặc tiền tố chưa liên kết. Xem `/v1/models`. |
| `404` «đã cài nhưng chưa có khoá» | Module đã cài, chưa liên kết: thêm khoá ở Hệ thống → AI → Tài khoản (hoặc bảng chi tiết của ô module), hoặc `POST /api/modules/<id>/cai`. |
| Gemini báo «chặn vùng» / «User location is not supported» | Đặt `base_url` qua proxy (mục 4, gemini-api). |
| `429` từ nhà cung cấp | Hết hạn mức; khoá tự nghỉ rồi dùng lại. Thêm khoá nếu hay gặp. |
| `403` `no_key_permitted` khi tạo ảnh/video | Không khoá nào được nhà cung cấp cho việc đó — với Gemini thường là khoá hạng miễn phí. Xem tiểu mục module. |
| `501` `capability_not_supported` | Module của tiền tố đó không có khả năng được gọi — trò chuyện, tạo ảnh/video, sửa ảnh, đọc hay nghe giọng nói (ví dụ module từ xa, module chỉ làm giọng nói). |
| `415` khi gửi tệp | `/v1/audio/transcriptions` và `/v1/images/edits` chỉ nhận `multipart/form-data`. `POST /v1/videos` nhận JSON hoặc multipart **chỉ có trường chữ**; tệp tham chiếu (`input_reference`) chưa hỗ trợ — gửi ảnh đầu vào theo tài liệu của module. |
| `413` `request_too_large` | Thân vượt trần: multipart (mặc định 25 MB; `WEB2API_TEP_TOI_DA_MB`) hoặc JSON (mặc định 25 MB; `WEB2API_THAN_TOI_DA_MB`). Đếm byte thật, không tin `Content-Length`; nhớ container mặc định chỉ có 256 MB RAM. |
| Ô module ở trạng thái «Lỗi» / có khối «Có module không nạp được» | Lý do ghi ngay đó (và ở trường `loi` của `GET /api/modules/catalog`): manifest sai, trùng id/tiền tố, thiếu gói… Sửa xong gọi `POST /api/modules/nap-lai`. |
| Không thấy module trên git | Chưa dán khoá quản trị, hoặc nguồn git lỗi: xem «＋ Thêm module» → «Từ git» (hoặc `GET /api/nguon-git`, `trang_thai.loi`). Gửi `PUT /api/nguon-git` thân `{}` để thăm dò ngay. |
| Trạng thái báo hết hạn mức GitHub | Ẩn danh 60 yêu cầu/giờ/IP; web2api tự chờ tới `reset_luc`. Muốn nâng: thêm `token` chỉ đọc. |
| Gỡ module rồi mà nó tự quay lại | Đang bật `tu_dong` và trên git có bản mới hơn bản vừa gỡ. Tắt `tu_dong` hoặc xoá module khỏi git. |
| Container dừng ngay lần đầu, nhật ký báo không ghi được `/data/...` | `WEB2API_DATA_DIR` trỏ thư mục chưa thuộc uid 1000: `sudo chown 1000:1000 <thư mục>`. |
| `docker compose up -d` không kéo được ảnh | Ảnh chưa phát hành hoặc không ra được GHCR: `docker compose up -d --build`. |
| Cài/cập nhật module báo «hoàn về bản cũ» | Bản mới trên git lỗi khi nạp; bản cũ vẫn chạy. Sửa module trên git rồi cập nhật lại. |
| Dòng «Máy này» sai hoặc không có | Khai `WEB2API_MAY_RAM_MB`, `WEB2API_MAY_CPU`; dòng chỉ hiện khi module có khai `ram_them_mb`/`dia_mb` hoặc có dung lượng tải. |

### Giới hạn và việc chưa làm

- **Combo**: Đã có backend API (`/api/combo`) và điều phối định tuyến dự phòng đa nguồn/model ở lõi; tab giao diện ở Hệ thống → AI (NV221).
- «Cần gì để chạy» mới là **hướng dẫn bằng chữ** từ manifest: chưa có checklist ✔/✖ từng yêu cầu, chưa tự cài gói
  Python; trần dung lượng tải module (50 MB tổng, 5 MB/tệp, 200 tệp) vẫn còn.
- Chưa có màn Tác phẩm, Nhà, Đời sống, giọng nói, MCP, sao lưu, nhật ký — sẽ vào khi có module thật đứng sau.
- Tab riêng của module do lõi phục vụ ở `/m/<id>/`; trường `tab_web.duong` của `GET /api/modules` vẫn là đường
  tuyệt đối (`/m/…`) — giao diện mới dùng đường tương đối từ `GET /api/tinh-nang`.
- Kho phiên tài khoản lưu ở `<WEB2API_DATA>/bi_mat/phien/` quyền tệp 0600, thư mục 0700; **chưa mã hoá khi nghỉ**.

## 8. Tra cứu: API và biến môi trường

Cột «Khoá» cho biết có cần `Authorization: Bearer <khoá quản trị>` không.

| Phương thức và đường | Khoá | Việc |
|---|---|---|
| `GET /` | Không | Trang nhỏ chọn trang đầu (Studio hoặc Hệ thống → Module) theo `/api/tinh-nang` |
| `GET /health` | Không | `{"ok": true, "phien_ban": ...}` |
| `GET /api/he-thong` | Có | RAM, CPU, đĩa, GPU của máy và container |
| `GET /api/tinh-nang` | Có | «Tính năng đang có»: module đã cài (`loai`, `cung_cap`, `da_lien_ket`, `het_luot` (chỉ máy chủ Rust), `tu_xa`, `dang_nhap_tu_dong`, `tai_dung_ho_so`, `nhom`), thống kê theo loại, số module theo mã khả năng (đã cài / đã liên kết), `tab`, `muc` |
| `GET /api/modules` | Có | Module đã cài (`nguon`, `can_cau_hinh`, `da_cau_hinh`, `tab_web`, `can_module`, cấu hình công khai với bí mật đã che), module từ xa, `thong_bao_so`, cờ `cho_duyet_quyen` (true khi có bản mới đang chờ duyệt quyền — chi tiết chỉ ở đường quản trị) |
| `GET /api/modules/catalog` | Có | Mọi module khám phá được (kèm `loai_ten`, `loai_thu_tu`, `cung_cap`, `can_module`, `muc`, `truong_cau_hinh`, `tai_nguyen`) và `loi` của từng thư mục hỏng |
| `GET /api/modules/thong-bao` | Có | Module mới / bản mới trên git, kèm tóm tắt manifest và `dung_luong`; `moi_nhat` = id các module đã cài đúng bản trên git («Đã là bản mới nhất») |
| `POST /api/modules/nap-lai` | Có | Quét lại thư mục module, nạp nóng |
| `POST /api/modules/tu-xa` | Có | Đăng ký module từ xa |
| `POST /api/modules/do-nut-gpu` | Có | Dò nút GPU (đọc health và w2a-node, kiểm SSRF) trước khi đăng ký |
| `POST /api/modules/{id_}/bat-tat` | Có | Bật hoặc tắt module từ xa / máy GPU (thân `{"bat": bool}`) |
| `POST /api/modules/{id}/cai` | Có | Kiểm và lưu cấu hình module (thân `{"cau_hinh": {...}}`; trường vắng mặt giữ giá trị đã lưu; `danh_sach_bi_mat` nhận `{"giu": [...], "them": [...]}`) |
| `POST /api/modules/{id_}/tin-chung-chi` | Có (quản trị) | Tin chứng chỉ TLS đã đổi (NV295); thân `{"cau_hinh": {...}, "ve": "...", "ma_hien_thi": "<8 ký tự đầu…8 ký tự cuối>"}`. Kiểm vé ký gắn module/host/cổng (hạn mặc định 600 giây), kiểm IP LAN, đo lại chứng chỉ và so mặt nạ với mã đã hiển thị; khớp mới ghim vân tay đầy đủ vào cấu hình rồi cài/kiểm lại module. Thân sai, vé sai/hết hạn, không đo được hoặc mã lệch → `400`; trả kết quả cài cấu hình (`200` nếu `ok`, `400` nếu thất bại). Vé dùng lại vẫn phải đo và so khớp lại |
| `GET /api/modules/do-thi-phu-thuoc` | Có | Đồ thị phụ thuộc toàn cục cho giao diện vẽ sơ đồ (`nut`, `canh`, `thu_tu_goi_y`) (NV222) |
| `GET /api/modules/{id_}/ke-hoach-cai` | Có | Kế hoạch cài các phụ thuộc còn thiếu của module — chỉ tính toán, không cài; giao diện hiện kế hoạch rồi mới cho xác nhận (NV222) |
| `POST /api/modules/cai-theo-ke-hoach` | Có | Cài phụ thuộc còn thiếu theo đúng kế hoạch rồi cài chính module (thân `{"id_", "ke_hoach"}`, kế hoạch phải khớp tính lại lúc chạy → `409`; cài hỏng ở đâu dừng ở đó) (NV222) |

| `GET /api/modules/{id}/cau-hinh` | Có | Trường cấu hình của manifest + giá trị đã lưu, bí mật chỉ dạng che theo thứ tự chỉ số |
| `DELETE /api/modules/{id}` | Có | Gỡ module. Còn module đã cài khai `can_module` cần nó → `409` `{"ma": "module_dang_duoc_can", "dang_duoc_can_boi": [...]}`. Gỡ module cuối cùng còn cần một module chung → phản hồi có `hoi_giu_phu_thuoc: [...]` để hỏi giữ hay gỡ theo (xem «Phụ thuộc giữa các module») |
| `GET /api/modules/{id}/suc-khoe` | Có | Sức khoẻ module (không tốn token, không lộ khoá; có `kha_nang` theo khoá nếu module báo) |
| `POST /api/modules/{id}/thu-chat` | Có | Thử chat THẬT một model của module: gửi một câu hỏi ngắn qua ĐÚNG đường `/v1/chat/completions` nội bộ (cùng định tuyến/phân loại lỗi như người dùng thật), trả `{ok, model, do_tre_ms, tra_loi_ngan, ma_loi, thong_diep_ngan, lan_thu}` — không lộ token/khoá/thân lỗi thô của nhà cung cấp. Chỉ quản trị bấm tay (mỗi lần thử tốn lượt tài khoản thật, không tự gọi định kỳ); một lượt đồng thời mỗi module + giãn tối thiểu `WEB2API_THU_CHAT_GIAN_CACH_GIAY` (mặc định 5 giây); trần `WEB2API_THU_CHAT_TRAN_GIAY` (mặc định 60 giây). Thân tuỳ chọn `{"model": "<tiền tố>/<tên>"}` (phải thuộc module, không thì `400`) |
| `GET /api/modules/{id}/model` | Có | Danh mục model của module (id, nhóm, bật/tắt, mặc định, số đếm) |
| `PUT /api/modules/{id}/model` | Có | Bật/tắt và đặt mặc định model của module (thân `{"tat": [...], "mac_dinh": {...}}`) |
| `POST /api/modules/{id}/lam-moi-model` | Có | Làm mới danh sách model của module (chờ gọi nguồn thật). Trả `{"id": str, "ho_tro": bool, "ket_qua": "ok"|"loi"|"het_gio"|"dang_chay", "moi": [...], "khong_con": [...]}` (không hỗ trợ → `{"id": str, "ho_tro": false}`) |
| `GET /api/modules/{id}/model-so` | Có | Xem danh mục model trong sổ `model_so.json`, chu kỳ làm mới và lần chạy cuối: trả `{"id": str, "chu_ky_gio": float, "chay_cuoi": str | null, "models": [{"id": str, "nhan": str | null, "con": bool, "vang": int, "thay_dau": str, "thay_cuoi": str}]}` |
| `GET /api/modules/{id}/model-bo-sung` | Có | Xem danh sách model bổ sung do chủ máy khai báo |
| `PUT /api/modules/{id}/model-bo-sung` | Có | Cập nhật danh sách model bổ sung do chủ máy khai báo (thân `{"models": [{"id": "...", "nhan": "..."}]}`, tối đa 100 mục, thân ≤ 64 KB) |
| `GET /api/nguon-git` | Có | Cấu hình nguồn git (token đã che) và trạng thái đồng bộ |
| `PUT /api/nguon-git` | Có | Đặt cấu hình nguồn git, thăm dò ngay |
| `POST /api/nguon-git/cai/{id}` | Có | Cài mới (chưa có mã: lượt 1 trả 409 `can_xac_nhan_cai_moi` kèm mã; lượt 2 gửi thân `{"xac_nhan": true, "ma_xac_nhan": "..."}` để cài) hoặc cập nhật (đã cài: xin thêm quyền trả 409 `can_duyet_quyen`; duyệt bằng thân `{"chap_nhan_quyen_them": [...], "sha_commit": "..."}`). Phản hồi cài luôn có `can_module_thieu` |
| `GET /api/nguon-git/nguon` | Có | Danh sách nguồn git: `{"nguon": [...]}` (nguồn `"chinh"` = cấu hình cũ một-repo) |
| `POST /api/nguon-git/nguon` | Có | Thêm nguồn git phụ `{id, repo, nhanh, thu_muc, chu_ky_giay, tu_dong, yeu_cau_chu_ky[, token]}`; trùng id → 409 |
| `PUT /api/nguon-git/nguon/{id}` | Có | Sửa nguồn git phụ (trừ id); không có → 404 |
| `DELETE /api/nguon-git/nguon/{id}` | Có | Xoá nguồn git phụ (giữ module đã cài); không có → 404 |
| `GET /api/dia-chi` | Có | Thông tin địa chỉ truy cập công khai (`url`, `nguon`, `dang_doan`, `tin_proxy`, `canh_bao`) |
| `PUT /api/dia-chi` | Có | Đặt địa chỉ công khai (`{"url": "..."}`) hoặc xoá (`{"url": null}`) |
| `GET /api/ket-noi` | Có | Hướng dẫn kết nối soạn sẵn (`base_url`, ví dụ `curl`, SDK Python, ứng dụng) cho trong nhà và qua domain |
| `GET /api/nhat-ky` | Có | Xem nhật ký hệ thống (mới nhất trước; lọc theo `kenh`, `muc`, `q`, phân trang `truoc` = `luc` của dòng cuối trang trước, `gioi_han` ≤ 500). Kênh của lõi: `cuoc_goi` — mỗi lượt `/v1` đúng một dòng (người gọi, đường, model, module, mã HTTP, ms, `usage` nếu có, `request_id` và `ma_yeu_cau` (cùng giá trị: `x-request-id` của khách nếu hợp lệ — ≤ 128 ký tự `[A-Za-z0-9._-]` — không thì lõi sinh `req.<16 hex>`; giá trị khách gửi không hợp lệ không được ghi); `dut: true` khi luồng đứt giữa chừng; KHÔNG nội dung lời nhắn/trả lời hay khoá), phản hồi `/v1` mang tiêu đề `x-request-id` (khớp `request_id` trong dòng) và `X-Web2api-Module` (tiền tố module đã phục vụ); `he_thong` — khởi động, nạp/đổi/gỡ module, cấu hình hỏng |
| `GET /api/nhat-ky/kenh` | Có | Danh sách kênh nhật ký đang có bản ghi (`kenh`, `so_dong`, `lan_cuoi`) |
| `DELETE /api/nhat-ky` | Có | Xoá bản ghi nhật ký cũ hơn N ngày (`truoc_ngay=N`, 0 ≤ N ≤ 36500; thiếu → `400`, không xoá gì) |
| `GET /api/nhat-ky/chuoi` | Có | Kiểm tra chuỗi băm chống sửa lén của nhật ký: `ok`, `so_ban_ghi`, `so_ban_ghi_cu`, `neo_dau` (băm neo đầu chuỗi còn lại), `dau_cuoi` (băm bản ghi cuối — chép ra ngoài làm neo), `so_loi` (tổng lỗi), `loi` (tối đa 20 mục `vi_tri`/`tep`/`dong`/`luc`/`ly_do`: `bam_sai`, `dut_chuoi`, `thieu_bam_giua_chuoi`). `vi_tri` tính toàn chuỗi; `dong` là dòng vật lý trong tệp. Không trả nội dung bản ghi. Xem «Nhật ký chống sửa lén» |
| `GET /api/khoa-khach` | Có | Danh sách khoá khách (không băm, không khoá thô) |
| `POST /api/khoa-khach` | Có | Tạo khoá khách mới (nhãn, phạm vi, hạn dùng `het_han`; không nêu phạm vi = `["chat"]`, `["*"]` phải nêu tường minh, danh sách rỗng hoặc mã sai → `400`; trả về khoá thô một lần duy nhất) |
| `POST /api/khoa-khach/{id}/xoay` | Có | Xoay khoá khách (thân tuỳ chọn `{"cu_giay": <0..2592000>}`, mặc định 604800 / 7 ngày; sinh khoá mới trả về một lần, giữ khoá cũ trong cửa sổ) |
| `PATCH /api/khoa-khach/{id}` | Có | Cập nhật khoá khách (bật/tắt — `bat` phải là `true`/`false`, nhãn, phạm vi — rỗng → `400`) |
| `DELETE /api/khoa-khach/{id}` | Có | Thu hồi khoá khách (xoá ngay, các lượt gọi sau bị `401`) |
| `POST /mcp` | Có (khoá khách phạm vi `mcp`; mặc định tắt) | Cổng MCP chỉ-kiểm-tra: `initialize`, `ping`, `tools/list`, `tools/call` (JSON-RPC 2.0); thông báo → `202` trống; batch → `400`. `GET`/`DELETE`/`PUT`/`PATCH` → `405` (`Allow: POST`). Sai/thiếu khoá → `401`; khoá quản trị hoặc phạm vi khác đúng `["mcp"]` → `403`; vượt hạn tốc độ/đồng thời → `429` + `Retry-After`; thân quá lớn → `413`; không phải `application/json` → `415`; tắt → `404` trống. Xem [`docs/MCP.md`](MCP.md) |
| `GET /api/thiet-lap` | Không | Kiểm tra trạng thái cần thiết lập tài khoản admin ban đầu (`{"can_thiet_lap": bool}`) |
| `POST /api/thiet-lap` | Không | Thiết lập admin ban đầu (`{"ma_thiet_lap": "<mã hoặc khoá quản trị>", "ten_dang_nhap": "...", "mat_khau": "..."}`, cả ba bắt buộc); chỉ khi chưa có admin (`409`), qua cổng `WEB2API_QT_IP_CHO_PHEP`, kho người dùng hỏng → `503` |
| `POST /api/dang-nhap` | Không | Đăng nhập web bằng tên đăng nhập và mật khẩu, trả cookie phiên `w2a_phien` (hoặc `__Host-w2a_phien`) và `csrf_token` |
| `POST /api/webhook/{module}/{ma}` | Không (bí mật webhook trong đường dẫn) | Cửa webhook chung của lõi cho nhà cung cấp ngoài (NV31). Xác thực bằng bí mật webhook của module so `hmac.compare_digest` (+ chữ ký HMAC trên thân nếu module khai `chu_ky: "header:TÊN"` và `thuat_toan: "hmac-sha256"`). MỌI lý do sai (module không có/không bật/không khai webhook, mã sai, bí mật sai, chữ ký sai, thân không phải JSON) → cùng một `404` trống (thời gian tương đương nhờ so với bí mật giả khi module không tồn tại). Khai webhook nhưng chưa cấu hình bí mật → `503` (đóng khi lỗi, không có nhánh «chỉ một bot thì cho qua»). Thân vượt trần → `413` (module không bị gọi); module xử lý quá lâu → `504`; vượt hạn dòng/đồng thời hoặc IP bị khoá → `429` + `Retry-After`. Chống phát lại theo `(module, id_su_kien)` (id do module trích qua `su_kien_id`, mặc định 10 phút/10000 id): trùng → `200` trống, không gọi module. Nội dung tới module đóng dấu `nguon_ngoai: true` (lõi ghi đè, không là chỉ thị). Nhật ký kênh `webhook` chỉ ghi module, mã kết quả, độ dài, id băm — KHÔNG nội dung hay bí mật |
| `POST /api/dang-nhap/2fa` | Vé tạm (đường MỞ có vé) | Bước hai khi tài khoản bật 2FA: thân `{"ve": "...", "ma": "..."}` (mã TOTP 6 số hoặc một mã khôi phục). Vé do `POST /api/dang-nhap` trả kèm lỗi `can_ma_2fa`: sống 5 phút, dùng một lần, gắn IP, không lộ lý do sai. Sai mã đếm vào khoá đăng nhập và giới hạn IP |
| `POST /api/dang-xuat` | Phiên web | Đăng xuất phiên web hiện tại, vô hiệu hoá cookie phiên |
| `GET /api/toi` | Phiên web | Thông tin người dùng hiện tại (`id`, `ten_dang_nhap`, `vai`, `pham_vi_toi_da`) |
| `POST /api/toi/mat-khau` | Phiên web | Tự đổi mật khẩu người dùng hiện tại (thu hồi mọi phiên khác) |
| `GET /api/toi/khoa` | Phiên web | Danh sách khoá API của chính người dùng hiện tại |
| `POST /api/toi/khoa` | Phiên web | Tự tạo khoá API mới cho chính mình (phạm vi: danh sách không rỗng trong `pham_vi_toi_da`, không nêu = bằng trần; tối đa 10 khoá; trả về khoá thô một lần duy nhất) |
| `DELETE /api/toi/khoa/{id}` | Phiên web | Thu hồi khoá API của chính mình (`404` đồng nhất nếu không tìm thấy hoặc không thuộc về mình) |
| `GET /api/toi/2fa` | Phiên web | Trạng thái 2FA của chính mình: `bat`, `so_ma_khoi_phuc_con_lai` |
| `POST /api/toi/2fa/bat-dau` | Phiên web | Bắt đầu bật 2FA (cần `mat_khau`): trả `bi_mat` Base32 và `uri` otpauth, chỉ hiện một lần; CHƯA bật cho tới khi xác nhận; 2FA đang bật → `409`, không ghi đè seed hiện hành |
| `POST /api/toi/2fa/xac-nhan` | Phiên web | Nhập mã đầu tiên (`ma`) để BẬT 2FA; trả 10 mã khôi phục MỘT lần (chỉ lưu bản băm); sai mã chịu cùng giới hạn thử 2FA |
| `POST /api/toi/2fa/tat` | Phiên web | Tắt 2FA của chính mình: cần `mat_khau` và một mã 2FA hoặc mã khôi phục; xác minh mã chịu cùng giới hạn thử 2FA |
| `POST /api/toi/2fa/tao-lai-ma-khoi-phuc` | Phiên web | Tạo lại 10 mã khôi phục (cần `mat_khau` và mã 2FA); mã cũ mất hiệu lực; xác minh mã chịu cùng giới hạn thử 2FA |
| `POST /api/toi/xac-nhan-lai` | Phiên web (admin) | Xác nhận lại quyền quản trị (step-up) cho phiên web để thực hiện thao tác nguy hiểm (cửa sổ `WEB2API_STEPUP_GIAY`, mặc định 15 phút) |
| `GET /api/nguoi-dung` | Có | Danh sách tài khoản người dùng (`id`, `ten_dang_nhap`, `vai`, `bat`, `pham_vi_toi_da`, `tao_luc`) |
| `POST /api/nguoi-dung` | Có | Tạo tài khoản người dùng mới (tuỳ chọn sinh ngẫu nhiên tên/mật khẩu nếu để trống; mật khẩu chỉ trả về một lần duy nhất) |
| `POST /api/nguoi-dung/{id}/tat-2fa` | Có (admin) | Tắt 2FA hộ người dùng mất điện thoại và thu hồi mọi phiên của họ; `GET /api/nguoi-dung` có thêm cờ `bat_2fa` (không lộ bí mật) |
| `GET /api/bao-mat/khoa-dang-nhap` | Có (admin) | Khoá đăng nhập ĐANG hiệu lực: `loai` (`tai_khoan` / `cap_ip_ten` / `ip`), `ten`, `ip`, `con_lai_giay` |
| `POST /api/bao-mat/khoa-dang-nhap/bo-chan` | Có (admin) | Bỏ chặn: `{"loai": "tai_khoan", "ten": "..."}`, `{"loai": "ip", "ip": "..."}` hoặc `{"loai": "tat_ca"}`; xoá cả bộ đếm sai; có nhật ký quản trị; lặp lại vô hại |
| `PATCH /api/nguoi-dung/{id}` | Có | Cập nhật tài khoản người dùng (bật/tắt, vai, phạm vi; bảo vệ admin cuối cùng) |
| `POST /api/nguoi-dung/{id}/dat-lai-mat-khau` | Có | Đặt lại mật khẩu tài khoản người dùng (tuỳ chọn sinh ngẫu nhiên; mật khẩu chỉ trả về một lần duy nhất, thu hồi mọi phiên cũ) |
| `DELETE /api/nguoi-dung/{id}` | Có | Xoá tài khoản người dùng và thu hồi mọi phiên/khoá API của tài khoản đó (bảo vệ admin cuối cùng) |
| `GET /api/danh-tinh` | Có | Danh sách danh tính (`id`, `email`, `nhan`, `ngay_tao`, `gan`) — sổ email nhập một lần của lõi (NV67) |
| `POST /api/danh-tinh` | Có | Tạo danh tính (`email` bắt buộc, chuẩn hoá hoa/thường; `nhan` tuỳ chọn; trùng → `400` `email_ton_tai`) |
| `GET /api/danh-tinh/{id}` | Có | Chi tiết một danh tính (`404` đồng nhất nếu id lạ) |
| `DELETE /api/danh-tinh/{id}` | Có | Xoá danh tính; còn tài khoản provider trỏ tới → `409` `con_tai_khoan` |
| `POST /api/danh-tinh/{id}/gan` | Có | Gắn danh tính vào một module provider đã cài (`module_id`); lũy đẳng |
| `POST /api/danh-tinh/{id}/go` | Có | Gỡ danh tính khỏi một module provider (chưa gắn → `404` `khong_gan`) |
| `POST /api/tai-khoan/dan-hang-loat` | Có | Tách văn bản dán hàng loạt theo provider (`module_id`, `van_ban`) → dòng đúng/sai kèm số dòng; KHÔNG trả mật khẩu/TOTP/cookie (NV67 nhóm 3, việc 7) |
| `POST /api/tai-khoan/dang-nhap-hang-loat/bat-dau` | Có | Khởi động lượt đăng nhập lần lượt (`module_id`, `van_ban`, `bo_qua_email` tuỳ chọn); đang có lượt chạy → `409` `da_co_luot_chay`; module chưa hỗ trợ → dòng `bo_qua` |
| `GET /api/tai-khoan/dang-nhap-hang-loat/trang-thai` | Có | Tiến độ từng dòng (`trang_thai_luot`, `ket_qua`, `tom_tat`); chưa có lượt nào → `404` `luot_khong_co` |
| `POST /api/tai-khoan/dang-nhap-hang-loat/dung` | Có | Dừng lượt đang chạy (giữ kết quả đã xong); không có lượt đang chạy → `404` `luot_khong_chay` |
| `POST /api/tai-khoan/dang-nhap-tu-dong/bat-dau` | Có | Lượt đăng nhập TỰ ĐỘNG hàng loạt (`module_id`, `van_ban` hoặc mảng cấu trúc `tai_khoan` [NV120], `bo_qua_email` tuỳ chọn, `kieu`: `"truc_tiep"` hoặc `"danh_tinh"`): tái dùng `LuotChay` gọi `mod.dang_nhap` hoặc kết nối đăng nhập danh tính + tái dùng hồ sơ; module chưa hỗ trợ → `400`; đang có lượt chạy → `409` (NV88, NV101, NV120). Hỗ trợ OTP dạng khoá Base32 TOTP hoặc mã 6–8 chữ số. Cột thứ tư tuỳ chọn của `van_ban` (`email|mật khẩu|mã2fa|gmail`) hoặc trường `ma_tu_hop_thu` trong từng phần tử của `tai_khoan`: `true` = lấy mã xác minh từ hộp thư trùng email tài khoản, email = hộp thư quản trị chỉ định rõ; kiểm đồng bộ `400 khong_co_hop_thu` / module không khai `xac_minh_email` → `400` trước khi chạy (NV122) |
| `POST /api/tai-khoan/khoi-phuc` | Có | Khôi phục nhiều tầng (a)→(d) cho một tài khoản (`module_id`, `khoa`, `email` tuỳ chọn) → `{thanh_cong, tang, ma_loi, can_nguoi, huong_dan, khoa_moi, url_novnc, tang_da_chay, tang_bo_qua, tang_ket_qua, tinh_huong}`; ghi đúng tầng đã chạy và lý do bỏ qua; khoá lạ/không thuộc module → `404`; sai khuôn → `400` (NV88) |
| `GET /api/tai-khoan/khoi-phuc/trang-thai` | Có | Trạng thái khôi phục của tài khoản (`hong_b_lien_tiep`, `ngung_tu_dang_nhap`, `can_nguoi`…) — không chứa bí mật (NV88) |
| `GET /api/danh-tinh` | Có | Liệt kê hồ sơ Google (trạng thái đăng nhập, hồ sơ trình duyệt, module đã gắn) — sổ danh tính của lõi (NV92) |
| `POST /api/danh-tinh` | Có | Tạo hồ sơ Google + tự đăng nhập nền (`email` bắt buộc; `mat_khau`/`ma_2fa`/`nhan` tuỳ chọn; không mật khẩu → chỉ kiểm «đi tắt»); chạy lần lượt, dừng được (`LuotChay`); đang có lượt chạy → `409` (NV92) |
| `DELETE /api/danh-tinh/{id}` | Có | Xoá hồ sơ Google (đóng workspace trình duyệt, xoá danh tính); kèm `canh_bao`: tài khoản provider dùng chung coi như đã đăng xuất (NV92) |
| `POST /api/tai-khoan/tai-dung` | Có | Một provider tái dùng hồ sơ Google (`{"module_id", "ho_so"}`) → chạy `tai_dung_ho_so` → tài khoản mới (khoá dạng che `…abcd`) hoặc `can_nguoi` + `url_novnc`; module chưa cài → `404`, chưa hỗ trợ → `501`, chưa có trình duyệt → `503` (NV92) |
| `GET /api/tai-khoan/nhom-loai` | Có | Gom tài khoản theo nhóm → loại (`tai_khoan`, `dang_dung` = id đang chọn đầu); không bao giờ trả mật khẩu/TOTP (NV218) |
| `GET /api/tai-khoan/bang-phan-loai` | Có | Bảng phân loại cho giao diện vẽ ô chọn xếp tầng nhóm → loại → đích dùng (`nhom`, `loai_theo_nhom`, `dich_dung_theo_nhom_loai`, tên hiển thị, tuỳ chọn «đăng nhập bằng») — dữ liệu khai báo tĩnh, không chứa tài khoản nào (NV225, NV256) |
| `GET /api/tai-khoan/duong-dung` | Có | Trạng thái TỪNG ĐƯỜNG dùng của mọi tài khoản đã lưu (`dich`, `trang_thai`, `han_muc`, đường đang dùng; đường nối được có `lien_ket` = tên trên nút, `noi_kem` = máy tự nối trong trình duyệt của tài khoản, `bang_ma` = nối được bằng mã người dùng nhập) (NV232) |
| `POST /api/tai-khoan/da-luu/{id}/lien-ket-codex` | Có | Bắt đầu liên kết Codex cho tài khoản đã lưu: trả `auth_url` để người dùng mở (luồng OAuth thiết bị của module); cần step-up phiên web (NV232). Trang quản trị nối tự động bằng `…/dang-nhap` kèm `{"noi_kem": true}` (máy đăng nhập mở trình duyệt của chính tài khoản và bấm đồng ý); đường này là lối nhập mã dự phòng |
| `POST /api/tai-khoan/da-luu/{id}/lien-ket-codex/hoan-tat` | Có | Hoàn tất liên kết Codex (thân `{"url_callback"}`): email module trả về khớp tài khoản → đường codex `san_sang`; cần xác minh điện thoại → `can_xac_minh_dien_thoai` (NV232) |
| `POST /api/tai-khoan/da-luu/{id}/thu-lai-codex` | Có | Mở lại luồng OAuth Codex khi liên kết dang dở (`can_xac_minh_dien_thoai`/`can_dang_nhap_lai`/`chua_lien_ket`); đã `san_sang`/`het_han_muc` → `409` (NV232) |
| `POST /api/danh-tinh/nhan-ho-so` | Có | «Nhận workspace làm tài khoản» (`{"ho_so", "email", "nhan"?}`): gắn hồ sơ trình duyệt ĐÃ ĐÓNG vào danh tính (tạo mới hoặc gắn vào danh tính có sẵn) — hồ sơ đang mở → `409` `ho_so_dang_mo`; đã gắn danh tính khác → `409` `ho_so_da_gan`; email đã gắn hồ sơ khác → `409` `email_da_gan_ho_so_khac`; hồ sơ không có ở dịch vụ trình duyệt → `404` `ho_so_khong_co`; trạng thái `dang_nhap` CHỈ khi kiểm được tín hiệu phiên bằng quy tắc của module đăng nhập danh tính: ưu tiên đọc KHO COOKIE của hồ sơ đã đóng qua API hồ sơ của dịch vụ (không mở trình duyệt), dự phòng mở tạm có kiểm soát; không kiểm được → `chua_dang_nhap`; phản hồi có `kiem_tin_hieu` thuộc {`cookie_ho_so`, `phien_truc_tiep`, `khong_kiem_duoc`}; nhận lại hồ sơ đã kiểm chỉ NÂNG trạng thái, không hạ; bản ghi đánh dấu `ho_so_do_nhan` nên xoá danh tính chỉ gỡ gắn (giữ thư mục/phiên hồ sơ); có nhật ký người thực hiện; lỗi không nêu email (NV155c, sửa NV155c-SUA) |
| `POST /api/tai-khoan/khoi-phuc/xoa-can-nguoi` | Có | Người bấm tiếp sau khi xử lý tay: xoá trạng thái `can_nguoi` và bộ đếm hỏng (NV88) |
| `GET /api/bao-mat/trang-thai` | Có | Trạng thái bảo mật cho trang quản trị: cờ cổng IP quản trị bật/tắt (`cong_ip_quan_tri_trong`), chuỗi băng rôn tĩnh (`bang_ron`) và số mạng cấu hình (`so_mang`); không lộ IP nội bộ |
| `GET /api/phien` | Có | Danh sách phiên tài khoản dạng che (`module`, `tai_khoan`, `luc_luu`, `luc_kiem`, `het_han`, `trang_thai`, `so_lan_loi`), `tong`, `can_dang_nhap_tong` (không lộ dữ liệu phiên). Giao diện: trang «Phiên tài khoản» (`web/He-thong-Phien.dc.html`) — nhóm theo module (khối thu gọn, đóng mặc định), lưới thẻ (tài khoản, trạng thái, hạn, lần kiểm cuối), nút «Kiểm ngay» và «Xoá phiên» (xác nhận hai bước) |
| `DELETE /api/phien/{module}/{tai_khoan}` | Có | Xoá một phiên tài khoản đã lưu |
| `POST /api/phien/{module}/{tai_khoan}/kiem` | Có | Kiểm tra ngay trạng thái một phiên tài khoản qua module |
| `GET /api/thiet-bi` | Có | Danh sách thực thể thiết bị/ứng dụng từ các module, kèm trạng thái và rủi ro hiệu lực (hỗ trợ lọc `q`, `loai`, `khu`, `module`, `rui_ro`) |
| `GET /api/cong-cu` | Có | Danh sách công cụ (tools) chuẩn OpenAI function-calling sinh từ cặp (loại thực thể × hành động), hỗ trợ lọc `loai` |
| `GET /api/thiet-bi/su-kien` | Có | Nhận luồng sự kiện thiết bị theo thời gian thực (SSE) |
| `POST /api/thiet-bi/su-kien` | Có | Phát sự kiện thiết bị mới |
| `GET /api/thiet-bi/{id}` | Có | Chi tiết và trạng thái của một thực thể thiết bị |
| `PUT /api/thiet-bi/{id}/rui-ro` | Có | Quản trị đặt ghi đè mức rủi ro hiệu lực (`doc`, `ghi`, `nguy_hiem`) cho thực thể (đồng thời xác nhận băm tính năng) |
| `PUT /api/thiet-bi/{id}/lo-dien` | Có (quản trị) | Cho trợ lý tính (`{"lo_dien": true}`) hay thôi tính (`false`) một mục là đồ trong nhà; `null` là theo lại nguồn. Chỉ ở bản Rust |
| `POST /api/thiet-bi/{id}/xac-nhan` | Có (quản trị) | Quản trị xác nhận băm tính năng của thực thể mới hoặc vừa đổi tính năng, đưa rủi ro về mức tự nhiên |
| `POST /api/thiet-bi/{id}/hanh-dong` | Có | Thực hiện hành động trên thực thể (rủi ro nguy hiểm yêu cầu xác nhận hoặc đưa vào hàng chờ) |
| `GET /api/so-thiet-bi` | Có | Danh sách thiết bị mạng trong sổ, lọc `trang_thai` (`quen`\|`la`\|`bo_qua`), tìm kiếm `q`, tối đa 500 dòng |
| `GET /api/so-thiet-bi/trang-thai` | Có | Thống kê số lượng máy (`tong`, `la`, `quen`, `bo_qua`, `chua_bao`), trạng thái `da_chot`, `tam_dung`, `dich_hop_le`, `loi_kho`, trạng thái từng nguồn `trang_thai_nguon` |
| `PATCH /api/so-thiet-bi/{mac}` | Có | Cập nhật `ten` (≤60 ký tự) hoặc `trang_thai` (`quen`\|`la`\|`bo_qua`) cho máy theo MAC |
| `DELETE /api/so-thiet-bi/{mac}` | Có | Xoá thiết bị khỏi sổ theo MAC |
| `POST /api/so-thiet-bi/chot` | Có | Chốt sổ lần đầu: đánh dấu mọi máy `la` thành `quen` và đặt `da_chot=true` |
| `POST /api/so-thiet-bi/tiep-tuc` | Có | Tiếp tục báo tự động sau khi bị tạm dừng chống bão |
| `PUT /api/so-thiet-bi/bao` | Có | Cấu hình kênh báo máy lạ: `bat`, `dich: [{module, kenh_id}]`, `bao_mac_ngau_nhien: "gop"|"co"|"khong"` |
| `GET /api/so-thiet-bi/bao` | Có | Xem cấu hình kênh báo máy lạ hiện tại kèm trạng thái hợp lệ của các đích; `co_the_chon` là mọi kênh đang gửi được |
| `POST /api/so-thiet-bi/bao/thu` | Có | Thử nghiệm gửi tin tới các đích báo máy lạ đã cấu hình |
| `GET /api/kenh-vao/nguoi` | Có | Danh sách người trong sổ phân quyền kênh vào |
| `PUT /api/kenh-vao/nguoi` | Có | Thêm hoặc sửa vai trò của một người trong sổ phân quyền (`module`, `nguoi_id`, `vai`, `ten`) |
| `DELETE /api/kenh-vao/nguoi/{module}/{nguoi_id}` | Có | Xoá một người khỏi sổ phân quyền kênh vào |
| `GET /api/quyen/bang` | Có | Mọi ô quyền cấp được: các tab của lõi và một ô `module.<id>` cho mỗi module chưa thuộc tab nào |
| `GET /api/kenh-vao/la` | Có | Danh sách người lạ gần đây nhắn tin tới bot |
| `GET /api/kenh-vao/lenh` | Có | Danh sách các lệnh đã đăng ký trong lõi kèm vai tối thiểu |
| `GET /api/kenh-vao/trang-thai` | Có | Thống kê số liệu kênh vào: `nhan`, `trung`, `vuot_han`, `tu_choi`, `lenh_chay`, `loi_kho` |
| `GET /api/thong-bao` | Có | Sổ thông báo: mỗi sự kiện (mã module phát, hoặc `nguoi_la`, `tai_khoan` của lõi) đang bật/tắt, gửi tới đâu, vì sao không gửi (`khong_gui_vi`), lần cuối ra sao; `nguon` là `rieng` hoặc `dung_chung` (theo `PUT /api/so-thiet-bi/bao`); kèm mọi kênh chọn được và bot của nó |
| `PUT /api/thong-bao/{ma}` | Có | Đặt riêng một sự kiện: `{"bat": bool, "dich": [{"module", "kenh_id"?, "bot"?}]}`. Bật mà không chọn nơi nhận → `400`; đã đặt riêng thì không rơi về nơi nhận chung, kể cả khi tắt |
| `DELETE /api/thong-bao/{ma}` | Có | Bỏ phần đặt riêng, sự kiện lại theo nơi nhận chung |
| `GET /api/phe-duyet` | Có | Danh sách yêu cầu hành động đang chờ phê duyệt |
| `POST /api/phe-duyet/{id}/duyet` | Có | Quản trị phê duyệt và thực thi yêu cầu trong hàng chờ |
| `POST /api/phe-duyet/{id}/tu-choi` | Có | Quản trị từ chối và huỷ bỏ yêu cầu trong hàng chờ |
| `GET /api/tim-kiem/nguon` | Có | Liệt kê các module nguồn tri thức khai khả năng tìm kiếm, trạng thái và danh mục sơ đồ hỗ trợ (`so_do_tim_kiem`) |
| `POST /api/tim-kiem` | Có | Tìm kiếm tri thức kết hợp 5 sơ đồ: công tắc (nguồn/sơ đồ), lọc nhiều mặt (+ đếm mặt), cây phân cấp (+ duyệt nút con), mục lục (nhảy tới đề mục, chỉ mục A–Z) và phễu nối tầng |
| `POST /api/tim-kiem/muc-luc` | Có | Lấy cây mục lục phân cấp của tài liệu (chương → mục → tiểu mục); trần độ sâu 6, trần số nút 2000 |
| `GET /api/combo` | Có | Mọi combo hợp lệ đã lưu (`combos`) và `so_muc_hong` — số mục hỏng trong `combo.json` bị bỏ qua |
| `GET /api/combo/trang-thai` | Có | Từng (combo, bước): module phân giải được (`dung_duoc`, `ly_do`), cầu chì theo nhóm việc (`cau_chi`), hạ bậc (`ha_bac`), số phiên dính |
| `GET /api/combo/vi-tri` | Có | Các vị trí của combo code: tên, làm gì, nên chọn model nào, bỏ trống thì sao, mũi tên (máy chủ Rust) |
| `GET /api/ky-nang` | Có | Kho kỹ năng: tên, mô tả, bật hay tắt, cỡ (máy chủ Rust) |
| `GET`, `PUT`, `DELETE /api/ky-nang/{ten}` | Có | Xem, lưu (`noi_dung` là SKILL.md, `bat`; sửa kỹ năng đã có thì kèm `sha256_cu` là `sha256` của bản vừa đọc, lệch thì 409), xoá một kỹ năng. Nội dung đổi thì tự tắt cho tới khi bật lại (máy chủ Rust) |
| `POST /api/ky-nang/tu-lien-ket` | Có | Tải SKILL.md từ liên kết GitHub công khai (`lien_ket`: tệp hoặc thư mục kỹ năng) để xem trước, tối đa 64 KB; không lưu, không bật. Muốn dùng thì gửi `noi_dung` qua `PUT /api/ky-nang/{ten}` (máy chủ Rust) |
| `GET /api/combo/goi-y` | Có | Gợi ý bước combo mặc định theo thứ tự chủ máy: Codex trước → web sau (cùng nhóm), nhóm theo `nhom.id` trong manifest; trả `goi_y`, `bo_qua`, `nguyen_tac` |
| `GET /api/combo/{ten}` | Có | Một combo theo tên; tên sai mẫu → `400`, không có → `404` |
| `PUT /api/combo/{ten}` | Có | Tạo/ghi đè combo. Thân `{"buoc": [{"model": "<tiền tố>/<tên>", "bat": true}], "kha_nang": ["chat"], "mo_ta": ""}`. Sai kiểu → `400`, không lưu; bước trỏ module/model chưa dùng được vẫn lưu, nêu ở `bo_qua: [{"buoc": n, "ly_do": mã}]` |
| `DELETE /api/combo/{ten}` | Có | Xoá một combo |
| `GET /v1/models` | Có | Model của mọi module đã liên kết, cộng mỗi combo hợp lệ một mục `combo/<tên>` (`owned_by: "combo"`) |
| `GET /v1/models/{model}` | Có | Chi tiết model, kể cả `combo/<tên>` (tôn trọng model tắt, phạm vi khoá khách; `404` `model_not_found` nếu không có) |
| `POST /v1/chat/completions` | Có | Chat chuẩn OpenAI, có stream (chuẩn hoá `finish_reason` khi có `tool_calls`, `: keep-alive` khi im lặng — mục 2); `501` nếu module không có `chat` |
| `POST /v1/embeddings` | Có | Tạo vector nhúng chuẩn OpenAI (thân `{"model": "...", "input": "..."}`); `501` nếu module không có |
| `POST /v1/rerank` | Có | Xếp hạng lại danh sách tài liệu (`model`, `query`, `documents`, `top_n`); `501` nếu module không có |
| `POST /v1/images/generations` | Có | Tạo ảnh chuẩn OpenAI; `n` (nếu có) phải là số nguyên 1–10 như đặc tả OpenAI, sai → `400`; `501` nếu module không có |
| `POST /v1/images/edits` | Có | Sửa ảnh chuẩn OpenAI (`multipart/form-data`: `image` hoặc `image[]`, `mask`, `prompt`…); `n` (nếu có) là chữ số 1–10, sai → `400`; `501` nếu module không có |
| `POST /v1/responses` | Có | Responses API chuẩn OpenAI cho công cụ `image_generation` (tạo/sửa ảnh qua `anh`/`anh_sua`, có stream SSE); khoá khách cần `anh` (tạo) hoặc `anh_sua` (có ảnh đầu vào); `400` nếu công cụ khác, URL ảnh ngoài (chống SSRF) hoặc tham số sai kiểu, `501` nếu module không có |
| `POST /v1/messages` | Có | Chỉ lõi Rust. Khuôn Anthropic Messages (`model`, `max_tokens`, `messages`, `system`, `stream`) cho mọi nhà cung cấp chat; nhận cả đầu `x-api-key`. |
| `POST /v1/search` | Có | Chỉ lõi Rust. Thân `{"prompt", "model"?}`; trả `{"object": "search.result", "model", "answer", "sources": [{"title", "url"}]}`. Bỏ trống `model` thì lần lượt thử Gemini, Meta AI, Claude, Muse đang có tài khoản rảnh. Nguồn chỉ lấy từ thứ nhà cung cấp dẫn trong lượt đó; model không tra được web trả `400`. |
| `POST /v1/ppt/generations` | Có | Chỉ lõi Rust, chạy nền. Thân `{"prompt", "base64_images"?, "client_task_id"?, "model"?}`; AI soạn dàn ý và vẽ tối đa 4 ảnh, w2a dựng tệp `.pptx` chữ sửa được. Khoá cần `chat` (thiếu quyền `anh` thì tệp không có ảnh minh hoạ và có `result.warning`). |
| `POST /v1/psd/generations` | Có | Chỉ lõi Rust, chạy nền. Cùng thân; tách ảnh gửi kèm (hoặc ảnh vẽ từ `prompt`) thành các lớp `.psd`: nền đã xoá vật, từng vật đúng chỗ cũ, ảnh gốc ẩn. Chữ là lớp ảnh, không gõ sửa được. Khoá cần `chat` và `anh_sua`. |
| `GET, POST /v1/editable-file-tasks` | Có | `POST` như hai đường trên, thêm `kind`: `ppt` (mặc định) hoặc `psd`. `GET ?ids=a,b&limit=n` trả `{"items", "missing_ids"}`; mỗi mục có `status` (`running`, `success`, `error`), xong thì có `result.primary_url`, `result.zip_url`. Mỗi khoá chỉ thấy tác vụ của mình; giữ 7 ngày, tối đa 50 tác vụ, 3 tác vụ chạy cùng lúc. |
| `DELETE /v1/editable-file-tasks/{id}` | Có | Xoá tác vụ và tệp của nó; đang chạy trả `409`. |
| `GET /files/{loại}/{mã}/{tên}` | Không | Tải tệp của tác vụ. Không cần khoá để mở được bằng trình duyệt: mã dài 256 bit ngẫu nhiên, chỉ chủ tác vụ nhận được, hết hạn sau 7 ngày. |
| `POST /v1/audio/speech` | Có | Đọc văn bản thành giọng nói (thân JSON chuẩn OpenAI) → âm thanh nhị phân, có thể stream; `501` nếu module không có |
| `POST /v1/audio/transcriptions` | Có | Nhận dạng giọng nói (`multipart/form-data`: `file`, `model`, `language`…); `501` nếu module không có |
| `POST /v1/videos` | Có | Tạo video (không đồng bộ; thân JSON, hoặc multipart chỉ có trường chữ như SDK openai gửi) → `id` dạng `<tiền tố>:<mã>` |
| `GET /v1/videos/{id}` | Có | Trạng thái video: `queued`, `in_progress`, `completed`, `failed` |
| `GET /v1/videos/{id}/content` | Có | Tải tệp video (stream); `409` nếu chưa xong |
| `GET /m/{id}/<tệp>` | Không | Giao diện riêng của module đã cài (kể cả chưa liên kết) |
| `GET /m/{id_}/api/{duong:path}`, `POST /m/{id_}/api/{duong:path}` | Có (Bearer khoá khách phạm vi `tich_hop@<id_>`; chỉ LAN) | Đường riêng của module đang chạy có khai `duong_module` và phương thức `tich_hop`. Phạm vi đã lưu của khoá chỉ được gồm các mục `tich_hop@<module>` và phải chứa module trong đường dẫn; thiếu/sai khoá → `401`, khoá quản trị, phạm vi không hợp lệ hoặc nguồn ngoài LAN → `403`; module không chạy/không hỗ trợ → `404`. Thân rỗng hoặc đối tượng JSON, tối đa 400.000 byte; sai JSON/kiểu hoặc vượt trần → `400`. Gọi `tich_hop(duong, phuong_thuc, query, than, goc)` và chuyển tiếp mã, header, nội dung JSON/bytes/luồng của module; ngoại lệ → `502` `module_error` (NV277, NV289) |
| `POST /api/trinh-duyet/{module}/mo` | Có | Mở/khôi phục hồ sơ trình duyệt từ xa (tuỳ chọn `url` trang bắt đầu) và cấp vé dùng một lần (60s) |
| `PUT /api/trinh-duyet/mat-khau-vnc` | Có (quản trị) | Đặt/đổi mật khẩu xem trình duyệt; thân `{"mat_khau": "<mật khẩu mới>"}` (1–8 ký tự ASCII in được `!` đến `~`, không khoảng trắng, không dấu), sai → `400`. Phiên web cần step-up (`403` `step_up_required`); Bearer quản trị được miễn. Tối đa 10 lượt/60 giây cho mỗi người gọi, không tính lượt bị step-up chặn; vượt → `429`. Thành công → `{"ok": true, "da_nap_lai": bool}`; `false` nghĩa là đã ghi nhưng mật khẩu chỉ có hiệu lực khi bật lại màn hình xem. Không trả lại mật khẩu (NV305) |
| `GET /api/trinh-duyet/mat-khau-vnc/trang-thai` | Có (quản trị) | Không cần step-up; trả `{"da_dat": bool}` cho biết đã từng đặt qua giao diện, không đọc lại mật khẩu. Cả GET và PUT dùng chung quy tắc chọn module bên dưới: không có → `404`, nhiều hơn một → `409`, ứng viên duy nhất thiếu phương thức của route → `501` (NV305) |
| `POST /api/trinh-duyet/mat-khau-vnc/hien` | Phiên web quản trị | Hiển thị mật khẩu đã đặt với `Cache-Control: no-store`. Trong chính lời gọi, gửi `mat_khau` quản trị nếu chưa bật 2FA, hoặc `ma_2fa` (mã xác thực hay mã khôi phục) nếu đã bật. Cửa sổ step-up và khoá Bearer không thay cho bằng chứng này; Bearer bị từ chối kể cả kèm bằng chứng đúng |
| `POST /api/trinh-duyet/man-hinh/bat-tat` | Quản trị (step-up với phiên web) | Bật hoặc tắt màn hình xem bằng `{"bat": true}` hoặc `{"bat": false}`. Bật cần mật khẩu đã đặt. Trạng thái lưu qua khởi động lại, tắt vẫn giữ mật khẩu |
| `GET /api/trinh-duyet/man-hinh/trang-thai` | Quản trị | Trạng thái công tắc `bat`, trạng thái chạy `dang_chay`, `x11vnc`, `websockify`, và cờ đã đặt mật khẩu `da_dat` |
| `GET /api/trinh-duyet/{module}/man-hinh` | Có (quản trị) | Ảnh màn hình trình duyệt đang đăng nhập tự động, chỉ xem: gọi `await module.man_hinh()` và trả bytes `image/jpeg` với `Cache-Control: no-store`, không lưu ảnh ở lõi. Module không chạy hoặc chưa có trình duyệt mở (`None`) → `404`; thiếu phương thức → `501`; ngoại lệ, dữ liệu không phải bytes/bytearray, không có dấu đầu JPEG hoặc lớn hơn 1,5 MiB → `502` |
| `POST /api/trinh-duyet/{module}/{ho_so}/ve` | Có | Cấp thêm vé ngắn hạn cho hồ sơ đang mở |
| `GET /api/trinh-duyet/{module}` | Có | Liệt kê workspace (hồ sơ) của module: `ho_so`, `ten`, `loai`, `trang_thai`, `dang_mo`, `thu_cong`, `luc_mo` |
| `POST /api/trinh-duyet/{module}` | Có | Tạo workspace `{"ten"}` → `{"ho_so", "ten"}` (ID ngẫu nhiên, không mở trình duyệt) |
| `POST /api/trinh-duyet/{module}/{ho_so}/cookie-sang-module` | Có | Lấy cookie của `mien` từ hồ sơ, cài vào trường bí mật `truong` của `module_dich` (phản hồi không chứa cookie) |
| `POST /api/trinh-duyet/{module}/{ho_so}/dong` | Có | Đóng hồ sơ trình duyệt, thu hồi vé/phiên và đóng WebSocket; đóng GIỮ PHIÊN mà hồ sơ có gắn danh tính → tự kiểm lại tín hiệu phiên và cập nhật trạng thái danh tính, phản hồi kèm trường `danh_tinh` (NV179) |
| `DELETE /api/trinh-duyet/phien` | Có | Thu hồi mọi phiên noVNC và đóng các WebSocket đang mở |
| `GET /novnc/dang-nhap` | Không | Trang nhỏ có nút «Mở trình duyệt» (không script); KHÔNG tiêu thụ vé — bot xem trước liên kết chỉ GET |
| `POST /novnc/dang-nhap` | Không (vé trong thân form) | Đổi vé (một lần, 60 giây) lấy phiên 8 giờ, 303 sang `/novnc/s/<phien>/vnc.html`; chỉ nhận `application/x-www-form-urlencoded` (khác → `415`, trước khi đọc thân), thân ≤ 4 KiB (quá → `413`, kể cả chunked); `401` vé sai/hết hạn, `429` chạm trần phiên (vé không bị đốt). Không cookie |
| `GET /api/ma-xac-minh/hop-thu` | Có | Hộp thư đọc được từ các module đang chạy khai khả năng `ma_xac_minh` (`[{id, email_che, module}]`) — giao diện dùng để hiện/ẩn nút tích «Lấy mã từ hộp thư» (không có hộp thư nào thì ẩn). Không có hộp thư nào → danh sách rỗng (NV122) |
| `GET /novnc/s/{phien}/{duong:path}` | Không (phiên trong đường dẫn) | Proxy ngược HTTP (chỉ GET/HEAD, khác → `405`) tới đích đã ghim của hồ sơ suy ra từ phiên; mọi phản hồi mang CSP `sandbox` (origin mờ) |
| `GET /novnc/s/{phien}/websockify` | Không (phiên trong đường dẫn) | Proxy WebSocket hai chiều tới đích; bị đóng khi thu hồi/đóng hồ sơ/phiên hết hạn |
| `* /v1/{duong:path}` | Có | Bắt mọi đường `/v1` chưa có: `404` `unknown_endpoint` đúng khuôn OpenAI; sai phương thức thì `405` kèm `Allow` suy từ router; thừa `/` cuối mà bỏ đi thì khớp một đường có thật (cả phương thức) thì `307` sang đường đó, giữ query |
| `POST /api/gui/{module}` | Có (khoá quản trị/khách + phạm vi `gui:<module>`) | Cổng gửi ra đích danh của lõi: module khai `cung_cap: ["kenh_ra"]`, liệt kê đích qua `kenh_ra()` (`[{id, ten}]`), gửi qua `gui_tin(dich, noi_dung)`. `kenh_id` BẮT BUỘC khi module có > 1 đích (`400` `kenh_required`, không đoán đích đầu); `bot` (tên hoặc mã bot, tuỳ chọn) nêu đích danh bot gửi: không có → `404` `bot_khong_co`, chưa có người nhận → `400` `bot_chua_co_nguoi_nhan`, đích của bot khác → `400` `bot_khong_khop`; module nhiều bot mà không nêu cả hai → `400` `bot_required`; phản hồi kèm `bot` đã gửi; đích lạ → `404`. Trần 20 tin/phút theo (khoá, module) và 8 lượt đồng thời toàn cục (vượt → `429` + `Retry-After`); nội dung ≤ 16 KiB (`413`). Kết quả module phải là dict có `ok` là bool thật (sai → `502`); lỗi thô nhà cung cấp không lộ ra phản hồi. Phản hồi `{"ok": true, "kenh": "<id>"}`; nhật ký kênh `gui_ra` chỉ ghi module, `kenh_id` đã băm, mã kết quả, độ dài — không nội dung, không token |

Năm route mật khẩu VNC và công tắc noVNC (NV305) chọn **chung một tập ứng viên** trong các module đang chạy: module có ít nhất một phương thức callable trong `dat_mat_khau_vnc`, `trang_thai_mat_khau_vnc`, `hien_mat_khau_vnc`, `bat_tat_novnc`, `trang_thai_novnc`, bất kể ID. Không có ứng viên → `404`; nhiều hơn một → `409`, kể cả khi một module chỉ đọc và module kia chỉ ghi, hoặc một module đủ cả năm và module kia chỉ hỗ trợ một phần; không gọi module nào khi mơ hồ. Đúng một ứng viên nhưng thiếu phương thức cần gọi → `501`. Không tự chọn module đầu tiên, không chọn riêng theo route, không nhận lựa chọn controller từ body/query. Module cũ chỉ hỗ trợ đặt/đọc trạng thái vẫn dùng được hai route cũ. Không xác thực → `401`; tài khoản thường hoặc khoá khách → `403`.

Hợp đồng module: `await dat_mat_khau_vnc(mat_khau: str)` nhận chuỗi mật khẩu mới và trả dict `{"ok": true, "da_nap_lai": bool}`; `await trang_thai_mat_khau_vnc()` không nhận tham số và trả dict `{"ok": true, "da_dat": bool}`. `await hien_mat_khau_vnc()` trả `{"ok": true, "mat_khau": str}`; `await bat_tat_novnc(bat: bool)` trả `ok`, `bat`, `dang_chay`, `da_ap_dung`; `await trang_thai_novnc()` trả `ok`, `bat`, `dang_chay`, `x11vnc`, `websockify`, `da_dat` (các cờ là bool). Kết quả lỗi/không phải dict hoặc ngoại lệ → `502` với thông báo cố định; `ma_loi` là `sai_khoa_dich_vu`/`tinh_nang_tat` được ánh xạ sang thông báo cố định tương ứng, không chuyển tiếp lỗi thô từ module. Lõi chỉ chuyển mật khẩu trong RAM, không lưu ở lõi hay ghi log/nhật ký. Chỉ POST hiển thị sau xác thực lại mới trả bí mật; PUT và các GET quản lý chỉ trả cờ, giao diện xoá ô nhập sau khi đặt thành công. Đặt/hiển thị/bật-tắt dùng chung trần 10 lượt/60 giây cho mỗi người gọi; hiển thị không dùng cửa sổ step-up.

Xác minh mã 2FA dùng ngân sách lỗi chung, tách khỏi bộ đếm đăng nhập/IP thông thường, theo tài khoản và cặp (IP, tài khoản) trên các luồng đăng nhập 2FA, xác nhận đăng ký, đổi mật khẩu, xác nhận lại, tắt 2FA, tạo lại mã khôi phục và hiển thị mật khẩu xem. Đổi IP, đổi endpoint hoặc bỏ chặn IP thông thường không mở lại ngân sách. Vượt ngưỡng → `429` với `Retry-After`, chặn trước khi kiểm mã. Mã TOTP và mã khôi phục đã dùng không thể phát lại; kho 2FA sai cấu trúc/không đọc được → `503`, không lùi sang mật khẩu.

| Biến môi trường | Mặc định | Ý nghĩa |
|---|---|---|
| `WEB2API_DATA` | `/data` | Thư mục dữ liệu (khoá, cấu hình, module cài thêm) |
| `WEB2API_WEB_DIR` | `web/` cạnh tệp chạy hoặc `/app/web` | Chỉ dành cho máy chủ Rust. Thư mục tài nguyên công khai, trong đó `/` phục vụ `index.html`. |
| `WEB2API_RUST_LOI_OPENAI` | `off` | Chuỗi đọc mỗi lần tạo hoặc làm sạch lỗi. `off` và giá trị lạ dùng Python, `shadow` so Rust với Python và giữ kết quả hoặc lỗi Python, `new` dùng Rust. Thiếu extension, lỗi nạp hoặc lệch bản Unicode thì lùi về Python. |
| `WEB2API_RUST_MODULE_AI_SSE` | `off` | Chuỗi đọc mỗi lần chuyển dữ liệu sang SSE. `off` và giá trị lạ dùng Python, `shadow` đối chiếu và giữ kết quả hoặc lỗi Python, `new` dùng Rust và lùi về Python khi thiếu native, gọi lỗi hoặc sai kiểu trả về. |
| `WEB2API_RUST_KIEU_CHAT` | `off` | Thử nghiệm đơn vị kiểm số nguyên Rust: `shadow` chạy đôi, trả kết quả Python và log mã cố định nếu lệch; `new` gọi Rust. Thiếu thư viện → cảnh báo cố định và lùi Python. Giá trị khác tắt; đọc mỗi lần gọi. Cách dựng và giới hạn: `docs/RUST-LO-TRINH.md`. |
| `WEB2API_RUST_CHUAN_HOA_CHAT` | `off` | Đợt 3: chuẩn hoá finish_reason của chat thường và SSE bằng Rust/PyO3. Không đặt/giá trị lạ → Python; `shadow` chạy đôi, giữ bytes/lỗi/trạng thái Python và log mã cố định khi lệch; `new` dùng native. Thiếu/lỗi nạp extension → Python; lỗi native sau nạp không retry. Đọc cờ mỗi lời gọi, cache loader trong tiến trình; sau dựng lại extension cần tiến trình kiểm mới. Dựng bằng `source rust/env.sh` rồi `rust/build-extensions.sh` sau gate. Python giữ vòng đời stream, timeout và bộ đệm. Giữ mặc định tắt; chưa cutover. Xem `docs/RUST-LO-TRINH.md` và `rust/bao-cao/dot3/KET-QUA.md`. |
| `WEB2API_RUST_CHON_MODEL` | `off` | Đợt 4: chọn model/combo và kiểm khả năng từ snapshot thuần của `SoModule` bằng Rust/PyO3 (`chon_module_cho_model`, `chon_theo_model`, `kiem_kha_nang`). Không đặt/`off`/giá trị lạ → Python; `shadow` chạy đôi, giữ kết quả/lỗi Python và log mã cố định khi lệch; `new` dùng native. Thiếu/lỗi nạp extension hoặc `.so` cũ (`_so_cu`) → Python; lỗi native sau nạp không retry. Giữ mặc định tắt; chưa cutover. Xem `docs/RUST-LO-TRINH.md` và `rust/bao-cao/dot4/KET-QUA.md`. |
| `WEB2API_RUST_CHUYEN_TIEP_THUAN` | `off` | Đợt 6b bước 1: các hàm thuần nhóm A+B của bộ chuyển tiếp/combo (`ds_khoa`, `lam_sach_content_type`, `lam_sach_ten_tep`, `phan_loai_loi_mac_dinh`, `phan_loai`, `cat_duong`, `che_khoa`, `nhan_khoa`, `doc_retry_after_so`) bằng Rust/PyO3. Không đặt/`off`/giá trị lạ → Python; `shadow` chạy đôi, giữ kết quả/lỗi Python và log mã cố định khi lệch; `new` dùng native. Thiếu/lỗi nạp extension hoặc `.so` cũ (`_so_cu`) → Python; lỗi native sau nạp không retry. Giữ mặc định tắt; chưa cutover. Xem `docs/RUST-LO-TRINH.md` và `rust/bao-cao/dot6/KET-QUA.md`. |
| `WEB2API_RUST_THIET_BI_THUAN` | `off` | Đợt 7 chuyển phần thuần của mục lọc, mã sự kiện, khung SSE, kiểm mức rủi ro và giới hạn lý do. `shadow` so hai bản và trả Python, `new` dùng Rust. Không đặt hoặc giá trị khác dùng Python. Thiếu, lỗi hoặc extension cũ thì dùng Python. Lỗi khi chạy Rust cũng lùi Python vì phép gọi thuần; log chỉ có mã cố định. Python kiểm quyền và điều phối I/O. Xem cách kiểm và dựng ở `rust/bao-cao/dot7/KET-QUA.md`. |
| `WEB2API_KHOA_CHINH` | không | Khoá chính 32 byte (dạng hex 64 ký tự hoặc base64) dùng mã hoá AES-256-GCM bí mật và phiên khi nghỉ trên đĩa |
| `WEB2API_KHOA_CHINH_TEP` | không | Đường dẫn tệp chứa khoá chính 32 byte (quyền 0600, bắt buộc NGOÀI volume dữ liệu; khuyến nghị Docker secret hoặc bind-mount riêng) |
| `WEB2API_BAT_BUOC_MA_HOA` | không | Đặt `1` để bắt buộc mã hoá khi nghỉ: thiếu hoặc sai khoá chính thì lõi dừng ngay lúc khởi động (đóng khi lỗi) |
| `WEB2API_CHO_DOC_RO` | không | Đặt `1` để cho phép đọc tệp bí mật bản rõ khi đã có khoá chính (chỉ dùng cho di trú; bị cấm khi `WEB2API_BAT_BUOC_MA_HOA=1`) |
| `WEB2API_GIU_TRUOC_KHOI_PHUC_NGAY` | không | Số ngày lưu giữ các bản sao lưu `.truoc-khoi-phuc-*` trước khi xoá theo tuổi (mặc định không đặt = không xoá theo tuổi; luôn giữ tối đa 3 bản gần nhất) |
| `WEB2API_ADMIN_KEY` | tự sinh | Khoá quản trị; không đặt thì sinh và lưu `<WEB2API_DATA>/admin_key` |
| `WEB2API_PUBLIC_URL` | không | Địa chỉ URL công khai chính thức (ví dụ `https://<tên-miền>`), ưu tiên sau giá trị đã đặt qua API |
| `WEB2API_TIN_PROXY` | không | Đặt `1` để tin header `X-Forwarded-Proto` / `X-Forwarded-Host` từ proxy ngược (Cloudflare Tunnel, Nginx) khi đoán địa chỉ công khai và kích hoạt cờ `Secure` / tiền tố `__Host-` cho cookie phiên qua HTTPS; chỉ bật khi mọi đường vào đều qua proxy |
| `WEB2API_NOVNC_PHIEN_TOI_DA` | `16` | Trần TOÀN CỤC số phiên noVNC đồng thời (RAM); vượt trần thì phiên MỚI bị từ chối `429`, phiên đang dùng không bị đẩy ra. Riêng mỗi (module, hồ sơ) tối đa 4 phiên |
| `WEB2API_GUI_TIN_PHUT` | `20` | Trần tin/phút của cổng gửi ra (`POST /api/gui/{module}`) tính theo từng (khoá, module); vượt → `429` kèm `Retry-After` |
| `WEB2API_GUI_DONG_THOI` | `8` | Trần số lượt gửi ra đang xử lý đồng thời (toàn cục); vượt → `429` kèm `Retry-After` |
| `WEB2API_GUI_NOI_DUNG_TOI_DA_BYTE` | `16384` | Trần nội dung gửi ra (byte) cho thân JSON; vượt → `413` |
| `WEB2API_GUI_TEP_TOI_DA_MB` | `25` | Trần tổng byte tệp đính kèm gửi ra (MB, theo cơ chế `app/than_co_tran.py`); vượt → `413` |
| `WEB2API_GUI_THOI_GIAN_GIAY` | `60` | Trần thời gian (giây) một lượt gọi `gui_tin` của module; vượt → `504` |
| `WEB2API_CHU_KY_SO_THIET_BI_GIAY` | `60` | Chu kỳ quét thiết bị mạng của vòng nền (giây, kẹp 15..3600; mặc định 60s, hoãn khởi động 20s) |
| `WEB2API_KENH_VAO_NGUOI_PHUT` | `20` | Hạn dòng số lệnh/phút của mỗi người gửi trên một module kênh vào; vượt → bỏ tin |
| `WEB2API_KENH_VAO_MODULE_PHUT` | `200` | Hạn dòng tổng số tin/phút của một module kênh vào, chỉ tính tin của người ĐÃ được cấp quyền (kẻ lạ không làm cạn hạn dòng của chủ máy); vượt → bỏ tin |
| `WEB2API_MCP_BAT` | không | Đặt `1` để bật cổng `POST /mcp`; khác `1` thì `/mcp` trả `404` trống |
| `WEB2API_MCP_ORIGIN_CHO_PHEP` | rỗng | Danh sách `Origin` được phép, cách nhau dấu phẩy; yêu cầu có `Origin` ngoài danh sách → `403` (rỗng = từ chối mọi `Origin`; khách phía máy chủ không gửi `Origin` thì không bị ảnh hưởng) |
| `WEB2API_MCP_TOC_DO_PHUT` | `30` | Trần lượt gọi mỗi khoá trong cửa sổ trượt 60 giây; vượt → `429` + `Retry-After` |
| `WEB2API_MCP_DONG_THOI` | `2` | Trần số yêu cầu công cụ đang chạy cùng lúc toàn cổng; vượt → `429` |
| `WEB2API_MCP_THAN_TOI_DA_MB` | `0.0625` | Trần thân yêu cầu của `/mcp` (MB, 64 KB); vượt → `413` |
| `WEB2API_MCP_NHAT_KY_KENH` | `trinh_duyet,mcp` | Các kênh nhật ký công cụ `nhat_ky_gan_day` được đọc, cách nhau dấu phẩy; `quan_tri` và `cuoc_goi` bị loại cứng dù cấu hình thêm |
| `WEB2API_MCP_DANG_NHAP_CHO_PHEP` | rỗng | Danh sách `id_tai_khoan@id_module_thuc_thi` (cách nhau dấu phẩy) được `dang_nhap_bat_dau` chạy đăng nhập thật; rỗng = từ chối hết; mục sai khuôn bị bỏ; mục `*:module_tai_khoan@module_thuc_thi` duyệt trước mọi tài khoản của `module_tai_khoan` |
| `WEB2API_MCP_QUAN_SAT_MODULE` | rỗng | Id module đăng nhập (chủ máy chọn, khách MCP không nêu được); đặt thì bật công cụ `chan_doan_dang_nhap` (nhật ký các bước đăng nhập đã che). Rỗng = công cụ không hiện, gọi thẳng bị từ chối |
| `WEB2API_MCP_MAN_HINH_HET_HAN` | rỗng | Mốc ISO-8601 hết hạn; còn hạn và không quá 24 giờ kể từ lúc đọc (cùng `WEB2API_MCP_QUAN_SAT_MODULE`) thì bật công cụ `man_hinh_dang_nhap` (ảnh JPEG chỉ-đọc, chỉ trong lúc cổng MCP chạy một lượt đăng nhập, giãn cách 3 giây, mỗi lần xem ghi nhật ký kênh `mcp`). Rỗng / quá hạn / xa hơn 24 giờ = tắt |
| `WEB2API_MCP_DANG_NHAP_THANH_CONG_NGAY` | `3` | Trần số lần đăng nhập THÀNH CÔNG của một tài khoản trong 24 giờ qua cổng; vượt → `het_luot_ngay` |
| `WEB2API_MCP_DANG_NHAP_NGHI_GIAY` | `3600` | Nghỉ tối thiểu (giây) giữa hai lần BẮT ĐẦU đăng nhập thật qua cổng (toàn cổng) |
| `WEB2API_MCP_DANG_NHAP_HONG_TOI_DA` | `2` | Số lần không thành công liên tiếp (thất bại hoặc cần người) của một tài khoản thì cổng từ chối tài khoản đó cho tới khi khởi động lại |
| `WEB2API_MCP_DANG_NHAP_HOI_GIAY` | `5` | Chu kỳ hỏi tiến độ khi module báo lượt đăng nhập nền còn chạy |
| `WEB2API_MCP_NGUONG_TIM` | `12` | Số công cụ đang bật VƯỢT ngưỡng này thì `tools/list` chỉ bày cặp `tim_cong_cu` + `goi_cong_cu` (tìm rồi chạy; vỏ đi chung mọi bước kiểm của gọi thẳng). Số nguyên ≥ 1, giá trị khác về `12` |
| `WEB2API_MCP_DANG_NHAP_TOI_DA_GIAY` | `300` | Trần tổng thời gian một phiên đăng nhập qua cổng; hết giờ → `that_bai`, `ma_loi: het_gio` |
| `WEB2API_KHOA_DANG_NHAP_GIAN_CACH_GIAY` | `25` | Giãn cách tối thiểu giữa hai lượt đăng nhập; giá trị âm hoặc không hữu hạn bị bỏ qua |
| `WEB2API_KHOA_DANG_NHAP_TOI_DA_GIAY` | `1800` | Trần một lượt đăng nhập giữ khóa serial; giá trị âm hoặc không hữu hạn bị bỏ qua |
| `WEB2API_MCP_TU_KIEM_NGHI_GIAY` | `10` | Nghỉ tối thiểu giữa hai lượt `tu_kiem_dang_nhap` |
| `WEB2API_MCP_TU_KIEM_TOI_DA_GIAY` | `60` | Hết giờ thì giết tiến trình con của bộ tự kiểm và trả `het_gio` |
| `WEB2API_KENH_VAO_LA_PHUT` | `60` | Ngân sách riêng số tin/phút từ NGƯỜI LẠ của một module kênh vào (không trả lời, chỉ ghi nhận); hết ngân sách → bỏ ngay. Báo «người lạ nhắn bot» tới kênh chủ máy còn có trần cứng 5 tin/10 phút, phần dư chỉ ghi nhận ở `/api/kenh-vao/la` |
| `WEB2API_KENH_VAO_BAO_NGUOI_LA` | `1` | Bật/tắt gửi tin cảnh báo khi có người lạ nhắn tin tới bot (mặc định bật = `1`, gửi 1 lần tới đích báo của sổ thiết bị) |
| `WEB2API_MAY_RAM_MB` | không | Tổng RAM của máy (MB) do người vận hành khai |
| `WEB2API_MAY_CPU` | không | Số nhân CPU của máy do người vận hành khai |
| `WEB2API_DO_CHUAN` | không | Đặt `1` để bật `tracemalloc` từ lúc khởi động, dùng làm chuẩn chẩn đoán phép đo tài nguyên; mặc định tắt. Đọc lúc khởi động |
| `TZ` | không | Biến chuẩn của hệ điều hành: múi giờ của nhà, tên IANA (vd `Asia/Ho_Chi_Minh`). Studio báo giờ hiện tại cho model theo múi giờ này (trường `mui_gio` của `GET /api/tinh-nang`), không theo trình duyệt; chưa đặt hoặc sai → `null`, Studio dùng múi giờ trình duyệt, nhật ký có một cảnh báo |
| `WEB2API_TEP_TOI_DA_MB` | `25` | Trần tổng thân `multipart/form-data` (MB, mọi tệp + trường) cho các đường `/v1` nhận tệp; vượt là `413` |
| `WEB2API_THAN_TOI_DA_MB` | `25` | Trần thân JSON (MB) cho mọi đường nhận thân JSON: các đường `/v1` (chat, tạo ảnh, đọc giọng nói, video…) và các đường `POST`/`PUT` của `/api/*` (cấu hình module, module từ xa, nguồn git); vượt là `413`. Đọc mỗi lượt (đổi không cần khởi động lại); đếm byte thật, không tin `Content-Length` |
| `WEB2API_KHACH_DONG_THOI` | `4` | Trần số yêu cầu đồng thời tối đa cho mỗi khoá khách (mặc định 4; `0` = tắt tường minh); vượt trần trả `429` kèm tiêu đề `Retry-After` (không làm hỏng trạng thái module) |
| `WEB2API_V1_DONG_THOI_TOAN_CUC` | `32` | Trần số yêu cầu đồng thời tối đa TOÀN CỤC cho `/v1` (mặc định 32; `0` = tắt; áp dụng cho cả quản trị và khách; đầy trả `429` kèm `Retry-After`, acquire không chặn bỏ tải) |
| `WEB2API_KHACH_TU_TAT_NGAY` | `0` | Số ngày không dùng để tự động coi khoá khách như tắt khi tra cứu (dựa vào `dung_cuoi` hoặc `tao_luc`; `0` = tắt tính năng; >0 đặt số ngày; đóng khi lỗi) |
| `WEB2API_RL_LOI_XAC_THUC` | `30` | Chống đoán khoá: số lần sai khoá xác thực (401) tối đa mỗi IP trong một cửa sổ; vượt thì khoá IP tạm thời, mọi yêu cầu từ IP đó (kể cả có khoá đúng) nhận `429` kèm `Retry-After`; `0` = tắt. IP loopback trực tiếp được miễn |
| `WEB2API_RL_CUA_SO_GIAY` | `60` | Cửa sổ trượt (giây) đếm lần sai khoá xác thực |
| `WEB2API_RL_KHOA_GIAY` | `60` | Thời gian khoá IP (giây) khi vượt ngưỡng sai khoá xác thực |
| `WEB2API_DANG_NHAP_SAI_TOI_DA` | `5` | Số lần đăng nhập sai mật khẩu liên tiếp tối đa cho một cặp (IP, tên đăng nhập) trước khi tạm khoá cặp đó |
| `WEB2API_DANG_NHAP_TOAN_CUC_SAI_TOI_DA` | `50` | Ngưỡng sai mật khẩu toàn cục tối đa cho một tên đăng nhập (chống tấn công phân tán nhiều IP) trước khi tạm khoá tài khoản đối với mọi IP |
| `WEB2API_DANG_NHAP_KHOA_PHUT` | `15` | Thời gian tạm khoá tài khoản (phút) khi vượt quá số lần đăng nhập sai mật khẩu liên tiếp |
| `WEB2API_DANG_NHAP_HANG_CHO_TOI_DA` | `16` | Trần số lượt yêu cầu đăng nhập đang chờ và đang băm scrypt đồng thời; vượt trần trả `429` kèm `Retry-After` ngay lập tức để bỏ tải |
| `WEB2API_SCRYPT_HANG_CHO_TOI_DA` | `16` | Bí danh của `WEB2API_DANG_NHAP_HANG_CHO_TOI_DA` cấu hình trần hàng chờ băm mật khẩu scrypt |
| `WEB2API_DANG_NHAP_GIAN_CACH_GIAY` | `30` | Giãn cách (giây) giữa hai lần đăng nhập tự động liên tiếp trong lượt đăng nhập hàng loạt (`app/tai_khoan_hang_loat.py`); số thực, kẹp trong `[0, 3600]`, sai → `30`. Đọc mỗi lượt chạy (đổi không cần khởi động lại) |
| `WEB2API_DANG_NHAP_HONG_LIEN_TIEP_DUNG` | `2` | Số tài khoản hỏng liên tiếp thì dừng cả lượt đăng nhập hàng loạt; giá trị không dương hoặc sai → `2`. Đọc mỗi lần so ngưỡng trong lượt chạy |
| `WEB2API_TU_LAM_MOI_BAT` | `1` | Tự khôi phục/làm mới phiên nhiều tầng nối vào đường chạy (NV91-P2): `1` = bật, `0` = tắt (đường API thủ công `/api/tai-khoan/khoi-phuc` vẫn chạy). Đọc mỗi lần gọi |
| `WEB2API_TU_LAM_MOI_KHOANG_GIAY` | `1800` | Chu kỳ (giây) vòng làm mới phiên định kỳ nền; tối thiểu `60` để không thành vòng lặp bận. Đọc mỗi vòng |
| `WEB2API_TU_LAM_MOI_NGHI_GIAY` | `300` | Thời gian nghỉ (giây) giữa hai lượt tự khôi phục của cùng một tài khoản. Đọc mỗi lần kích hoạt |
| `WEB2API_TU_LAM_MOI_GIAN_CACH_TAI_KHOAN_GIAY` | `30` | Giãn cách (giây) giữa các tài khoản trong một vòng làm mới định kỳ. Đọc mỗi vòng |
| `WEB2API_CHU_KY_MODEL_GIO` | `3` | Chu kỳ tự động làm mới danh sách model của các module (giờ, số thực, kẹp trong khoảng 1..24; sai kiểu, NaN hoặc vô cực dùng mặc định 3 và ghi cảnh báo log). Đọc mỗi chu kỳ |
| `WEB2API_PHIEN_WEB_RANH_GIO` | `8` | Thời gian hết hạn do nhàn rỗi (giờ) của một phiên web kể từ lần hoạt động gần nhất |
| `WEB2API_STEPUP_GIAY` | `900` | Thời gian hiệu lực (giây) của xác nhận lại (step-up) cho thao tác nguy hiểm của quản trị; mặc định 15 phút |
| `WEB2API_WEBHOOK_THAN_TOI_DA_MB` | `1.0` | Trần thân (MB) cho cửa webhook `POST /api/webhook/{module}/{ma}` (lấy `min` với `webhook.tran_byte` của module); vượt là `413`. Đọc mỗi lượt; đếm byte thật, không tin `Content-Length` |
| `WEB2API_WEBHOOK_TIN_PHUT` | `60` | Hạn dòng webhook: số tin tối đa mỗi module mỗi phút; vượt trả `429` kèm `Retry-After` |
| `WEB2API_WEBHOOK_DONG_THOI` | `4` | Số webhook đang xử lý đồng thời tối đa mỗi module; vượt trả `429` kèm `Retry-After`, không chờ |
| `WEB2API_WEBHOOK_THOI_GIAN_GIAY` | `30` | Trần thời gian (giây) một lượt module xử lý webhook; quá trả `504` |
| `WEB2API_PHIEN_WEB_TOI_DA_NGAY` | `7` | Thời gian sống tuyệt đối tối đa (ngày) của một phiên web kể từ lúc tạo |
| `WEB2API_QT_IP_CHO_PHEP` | không | Danh sách CIDR (cách nhau bằng dấu phẩy, vd `192.0.2.0/24`) được phép gọi đường QUẢN TRỊ (`can_quan_tri`) và `POST /api/thiet-lap` (đường tạo admin lần đầu). Trống/không đặt = tắt, không hạn chế. Có giá trị: IP hiệu lực (tính như `WEB2API_TRUST_PROXY`) ngoài danh sách → `403 ip_not_allowed`, ghi cảnh báo kênh `quan_tri` (tối đa một dòng mỗi IP mỗi phút), không đếm vào giới hạn sai khoá. Loopback trực tiếp không kèm `X-Forwarded-For` luôn được phép (healthcheck/khôi phục); peer không phải IP bị từ chối. Đọc mỗi lượt — đổi không cần khởi động lại. Mục CIDR hỏng bị bỏ qua; tất cả đều hỏng → chặn hết trừ loopback. Xem `docs/TRIEN-KHAI.md` mục «Chỉ cho mạng nhà gọi đường quản trị» |
| `WEB2API_TRUST_PROXY` | không | Danh sách CIDR (cách nhau bằng dấu phẩy) của proxy ngược được tin để xác định IP khách cho giới hạn sai khoá. Lõi duyệt `X-Forwarded-For` từ PHẢI sang TRÁI, bỏ qua proxy tin cậy, lấy địa chỉ đầu tiên không tin cậy (proxy nối IP kết nối vào cuối nên phần trái do khách gõ, không tin). Peer loopback kèm `X-Forwarded-For` được coi là proxy — nhưng qua cổng công bố của Docker, nguồn mà container thấy là **địa chỉ cổng (gateway) của mạng Docker**, KHÔNG phải loopback, nên phải khai nó (hoặc dải của mạng compose) vào biến này. Nếu proxy nối vào qua địa chỉ LAN của máy chủ thì nguồn là IP LAN của máy chạy proxy: khai đúng IP đó dạng `/32`, đừng khai cả dải LAN (mọi thiết bị trong nhà sẽ được coi là proxy và giả được `X-Forwarded-For`). **Sau Cloudflare:** khai dải IP của Cloudflare (cloudflare.com/ips) nếu proxy ngược công bố cổng, hoặc địa chỉ cổng mạng Docker nếu dùng tunnel; xem `docs/TRIEN-KHAI.md`. Để trống = chỉ loopback là proxy, mọi khách ngoài bị tính theo IP của peer trực tiếp |
| `WEB2API_PHIEN_CHU_KY_PHUT` | `180` | Chu kỳ quét kiểm phiên tài khoản định kỳ (phút, thêm nhiễu ±10%) |
| `WEB2API_PHIEN_TOI_DA_MOI_VONG` | `2` | Số phiên tối đa được kiểm tra trong mỗi vòng quét nền |
| `WEB2API_PHE_DUYET_PHUT` | `10` | Thời gian hết hạn của yêu cầu trong hàng chờ phê duyệt (phút), quá hạn tự huỷ khi đọc |
| `WEB2API_PHE_DUYET_TRAN_SO_MUC` | `100` | Trần số mục tối đa trong hàng chờ phê duyệt thiết bị (vượt trần trả `429`) |
| `WEB2API_PHE_DUYET_TOI_DA_MOI_KHOA` | `10` | Trần số mục tối đa trong hàng chờ phê duyệt thiết bị cho mỗi khoá/danh tính đề xuất (vượt trần trả `429`) |
| `WEB2API_THIET_BI_TRAN_LUOT` | `8` | Trần tần suất dồn tối đa theo khoá (lệnh / 5 giây, mặc định 8; vượt trần trả `429`) |
| `WEB2API_THIET_BI_TRAN_PHUT` | `30` | Trần tần suất hành động thiết bị (lần/phút) cho mỗi cặp (khoá/danh tính, thực thể) (vượt trần trả `429`) |
| `WEB2API_QUY_TRINH_GIAY` | `60` | Trần thời gian tối đa cho một quy trình nối tầng (giây), vượt trần trả `504` |
| `WEB2API_SSE_GIU_GIAY` | `15` | Số giây im lặng tối đa trước khi stream SSE gửi dòng chú thích `: keep-alive` (chỉ chen giữa hai sự kiện) chống proxy ngắt kết nối; không phải số dương hữu hạn → `15` |
| `WEB2API_MAY_DANG_NHAP_CHO_BAN_GIAY` | `30` | Số giây lượt «dán nhiều tài khoản» (máy chủ Rust) chờ khi máy đăng nhập báo bận rồi mới thử lại chính tài khoản đó (tối đa 3 lần); không phải số dương hữu hạn → `30`. Chỉ nên đổi khi kiểm thử |
| `WEB2API_SSE_DEM_TOI_DA_KB` | `1024` | Trần bộ đệm tối đa của luồng stream SSE chat (KiB, mặc định 1024 = 1 MiB) trước khi phát nguyên văn chống cạn bộ nhớ; giá trị không phải số dương hữu hạn → `1024` |
| `WEB2API_SSE_NGHE_TOI_DA_MOI_DANH_TINH` | `8` | Số nguyên (>0): trần người nghe luồng sự kiện thiết bị SSE (`GET /api/thiet-bi/su-kien`) đồng thời cho một danh tính (quản trị hoặc từng khoá khách); vượt trần trả `429` kèm `Retry-After: 30`. Không phải số nguyên > 0 → `8`. Đọc mỗi lượt gọi |
| `WEB2API_SSE_NGHE_TOI_DA_TOAN_CUC` | `256` | Số nguyên (>0): trần người nghe luồng sự kiện thiết bị SSE (`GET /api/thiet-bi/su-kien`) đồng thời TOÀN CỤC; vượt trần trả `429` kèm `Retry-After: 30`. Không phải số nguyên > 0 → `256`. Đọc mỗi lượt gọi |
| `WEB2API_SSE_KIEM_LAI_KHOA_GIAY` | `15` | Số thực: chu kỳ kiểm tra lại hiệu lực khoá xác thực trong vòng phát SSE thiết bị (giây, kẹp trong `[1.0, 300.0]`); khoá bị thu hồi/tắt giữa chừng thì ngắt luồng; sai/NaN → `15.0`. Đọc mỗi lượt gọi trong vòng phát |
| `WEB2API_PHAN_HOI_TOI_DA_MB` | `32` | Trần dung lượng phản hồi tối đa (MB) từ dịch vụ ngược dòng khi đọc trọn vào RAM; vượt trần ngắt ngay và trả `502 upstream_too_large` chống OOM; chữ/≤0/nan/inf → `32` (không tắt được) |
| `WEB2API_PHAN_HOI_TOI_DA_GIAY` | `300` | Trần thời gian tổng tối đa (giây) cho việc đọc toàn bộ phản hồi từ dịch vụ ngược dòng; vượt quá ngắt và trả `504 upstream_timeout`; chữ/≤0/nan/inf → `300` (không tắt được) |
| `WEB2API_MUC_LUC_TRAN_DO_SAU` | `6` | Trần độ sâu tối đa của cây mục lục tài liệu (chương → mục → tiểu mục) |
| `WEB2API_MUC_LUC_TRAN_SO_NUT` | `2000` | Trần tổng số nút tối đa của cây mục lục tài liệu |
| `WEB2API_NHAT_KY_TOI_DA_MB` | `20` | Trần dung lượng lưu trữ nhật ký hệ thống (MB), xoay vòng khi chạm trần |
| `WEB2API_NHAT_KY_CHUOI_BAM` | `1` | Bật chuỗi băm chống sửa lén cho bản ghi nhật ký mới (`1` bật; `0` tắt để quay lại hành vi cũ khi sự cố; giá trị lạ → bật) |
| `WEB2API_NHAT_KY_XOA_TOI_THIEU_NGAY` | `1.0` | Ngưỡng thời gian tối thiểu (ngày) khi gọi `DELETE /api/nhat-ky?truoc_ngay=N`; nhỏ hơn ngưỡng bị từ chối `400` chống xoá lén dấu vết gần |
| `WEB2API_COMBO_NGUONG` | `3` | Số lỗi máy chủ liên tiếp (5xx, lỗi gọi) để mở cầu chì (module, nhóm việc) của combo; 401/403 mở ngay |
| `WEB2API_COMBO_NGHI_GIAY` | `60` | Giây cầu chì mở trước khi cho MỘT lượt thăm dò (nửa mở); cũng là thời gian hạ bậc bước bị phân xử 400 |
| `WEB2API_COMBO_DINH_GIAY` | `900` | Giây giữ dính tài khoản (cùng hội thoại → cùng bước); `0` tắt dính |
| `WEB2API_COMBO_CODE_GIAY` | `900` | Hạn chung của cả dây chuyền combo code (30–3600 giây); hết hạn thì trả bản đã viết, ghi là chưa soát |
| `WEB2API_COMBO_TOI_DA_GIAY` | `300` | Trần thời gian TỔNG của một lượt gọi combo qua các bước tới byte đầu; vượt → `504 combo_timeout` |
| `WEB2API_COMBO_THU_LAI_NHANH_GIAY` | `10.0` | Khoảng thời gian tối đa (giây) để coi lỗi kết nối là rớt nhanh và thử lại đúng một lần; giá trị âm bị kẹp về `0`. Đọc tại mỗi quyết định thử lại |
| `WEB2API_JWT_LAM_MOI_BAT` | `1` | Bật vòng nền làm mới JWT; nhận `1/true/yes/on` là bật và `0/false/no/off` là tắt, giá trị lạ dùng mặc định. Đọc mỗi vòng |
| `WEB2API_JWT_LAM_MOI_KHOANG_GIAY` | `21600.0` | Chu kỳ vòng nền làm mới JWT (giây), tối thiểu `300`; giá trị sai hoặc NaN dùng `21600.0`. Đọc mỗi vòng |
| `WEB2API_THU_CHAT_TRAN_GIAY` | `60` | Trần thời gian (giây) một lượt thử chat; giá trị không phải số dương hữu hạn dùng `60`. Đọc khi bắt đầu mỗi lượt thử |
| `WEB2API_THU_CHAT_GIAN_CACH_GIAY` | `5` | Giãn tối thiểu (giây) giữa hai lượt thử chat của cùng module; giá trị âm hoặc không hữu hạn dùng `5`. Đọc khi bắt đầu mỗi lượt thử |
| `WEB2API_GIT_REPO` | không | Kho git chứa module (`chủ/kho`), dùng khi chưa đặt qua API |
| `WEB2API_GIT_NHANH` | `main` | Nhánh git |
| `WEB2API_GIT_THU_MUC` | `modules` | Thư mục module trong kho |
| `WEB2API_GIT_TOKEN` | không | Token GitHub (kho riêng tư hoặc nâng hạn mức) |
| `WEB2API_GITHUB_TOKEN` | không | Token GitHub (cần cho kho private: token có quyền Contents: Read; đặt trong docker-compose/Portainer/NAS; ưu tiên hơn token lưu qua API) |
| `WEB2API_GITHUB_API` | `https://api.github.com` | **Chỉ cho kiểm thử** (trỏ GitHub giả); khác mặc định thì nhật ký có cảnh báo |
| `WEB2API_XAC_NHAN_CAI_GIAY` | `300` | Thời hạn sống của mã xác nhận một lần khi cài mới module từ git (giây, kẹp trong `[30, 3600]`, mặc định `300`) |
| `WEB2API_TEST_CHO_PHEP_LOOPBACK` | không | **Chỉ cho kiểm thử**: cho module từ xa trỏ 127.0.0.1 |
| `WEB2API_DEMO_DIR` | không | Chỉ cho test dc-lite: thư mục các trang demo thiết kế (nằm ngoài kho) |
| `WEB2API_CHROME` | `/usr/bin/google-chrome` | Chỉ cho test giao diện và `scripts/chup-man-hinh.sh`: đường tới Chrome |
| `WEB2API_PORT`, `WEB2API_DATA_DIR`, `WEB2API_BIND` | `3031`, volume, `127.0.0.1` | Chỉ đọc bởi `docker-compose.yml` (mục 5; địa chỉ IP máy chủ để container lắng nghe) |

## 9. Phát triển

Môi trường Python 3.13 của kho (một lần), rồi chạy kiểm thử — từ gốc kho:

```bash
uv venv && uv pip install -r requirements.txt -r requirements-dev.txt
# hoặc không có uv:  python3 -m venv .venv && .venv/bin/pip install -r requirements.txt -r requirements-dev.txt
.venv/bin/python -m pytest test -q -p no:cacheprovider
.venv/bin/python -m bandit -r app modules -lll          # quét bảo mật mã lõi và module
```

- Mọi kiểm thử dùng máy chủ **giả** cục bộ (Google, GitHub, dịch vụ OpenAI); `test/conftest.py` chặn mọi đường ra
  Internet.
- `test/test_web2api_tinh_nang.py`: `/api/tinh-nang` theo từng ca (0 module · AI đã cài chưa khoá · đã liên kết ·
  loại/khả năng lạ · module từ xa · gỡ), bảng điều kiện của khung (`web/khung.js` chạy bằng `node` trên dữ liệu
  `/api/tinh-nang` thật: Studio khi đã cài, gọi được khi đã liên kết, trang chính và nơi thêm khoá của từng module),
  kiểm mẫu manifest, tóm tắt module trên git, và **lưới chặn đặc thù nhà
  cung cấp**: chuỗi và định danh trong mã `app/` cùng mọi tệp `web/` không được chứa tên suy từ manifest của các
  module trong kho (tiền tố, id, tên máy trong `mang_ra`; chú thích và docstring không tính; CDN phông chữ được
  trừ).
- `test/test_web2api_giao_dien.py`: giao diện bằng **Chrome thật** trên **lõi thật** với module giả
  (`test/ui_mau.py`) — DOM đúng từng ca điều kiện, gõ tay đường dẫn bị chuyển, Cài → tự sang Studio rỗng (chặn gửi,
  không gọi `/v1`) → thêm khoá ở Hệ thống → AI → Provider hiện không tải lại, nút trên ô chỉ kích hoạt một lần,
  module loại lạ cài xong ở lại trang Module, `base_url` đã đặt không bị ghi đè, thêm/bớt từng khoá, Provider không Combo, Studio stream/dừng/80 khúc,
  ảnh, video, `403 no_key_permitted`, không chèn HTML thô, ô cao bằng nhau, không tràn ngang ở 390 px; câu trả lời
  markdown (phần tử thật, HTML/URL độc thành chữ, stream dở không văng lỗi, bảng rộng cuộn trong bong bóng) và tin
  giờ ngay trước tin người dùng cuối (đo ở thân yêu cầu Google giả nhận: lõi đặt `TZ=Asia/Ho_Chi_Minh` mà trình
  duyệt giả lập New York → giờ Việt Nam; chưa đặt `TZ`, hoặc tên Intl không nhận → giờ của trình duyệt, không lỗi JS).
  `test/test_web2api_markdown.py` kiểm bộ phân tích markdown của `web/khung.js` bằng node (lồng, bảng, dấu chưa đóng,
  chuỗi bệnh lý).
  `test/test_web2api_ui_loi_that.py` đi trọn luồng với module gemini-api thật (Google, GitHub giả).
  Hạ tầng Chrome dùng chung: `test/ui_chung.py`.
- `test/test_web2api_kiem_nghiem.py` chạy lõi bằng tiến trình uvicorn thật, thêm/đổi/gỡ module qua git giả.
- Test giao diện cần `/usr/bin/google-chrome` (đổi bằng `WEB2API_CHROME`) và `node`; thiếu thì bỏ qua. Phần so
  các trang demo thiết kế chỉ chạy khi đặt `WEB2API_DEMO_DIR`.
- Chụp lại ảnh README: `scripts/chup-man-hinh.sh` (lõi tạm + GitHub/Google giả, Chrome qua DevTools, khổ 1280×800
  và 390×844, lưu `docs/anh/`, mỗi ảnh ≤ 250 KB).
- `test/test_web2api_readme.py` kiểm README không lệch mã: ảnh nhúng có thật và có chú thích, mọi module có tiểu
  mục và dòng trạng thái, mọi đường API và biến `WEB2API_*` trong mã có trong README, đường dẫn trong lệnh mẫu tồn
  tại.

### Công cụ cho tác giả module

`python3 -m scripts.kiem_module modules/<id>` (`--json` cho dữ kiện có cấu trúc) — kiểm module **trước khi
chia sẻ**, không chạy mã module:

| Kiểm tra | Nguồn chuẩn | Vi phạm khi |
|---|---|---|
| Manifest | đúng `kiem_manifest` của lõi (`app/kham_pha.py`) | thiếu/sai trường, `hang`/`can_module`/`nguy_hiem`/`mang_ra` sai |
| Gọi mạng | quét tĩnh `ast` tên miền/URL cố định | miền chưa khai trong `tai_nguyen.mang_ra` |
| Gói import | quét tĩnh `ast` | gói ngoài stdlib, ngoài `requirements.txt` của kho mà `yeu_cau_goi` không khai |
| Nguy hiểm | `subprocess`, `os.system`, `exec`/`eval`/`pickle`, `verify=False` | có mà không khai `nguy_hiem` |
| Rò bí mật | chuỗi giống khoá/token, IP nội bộ (cảnh báo) | — |

Mã thoát: `0` = đạt; `1` = lỗi manifest hoặc vi phạm; `2` = không đọc được. Dạng `--json` là «bản rút gọn do
mã trích» để đưa cho AI đọc ở bước sau — mọi chuỗi lấy từ mã đều bị cắt ngắn và làm sạch.

### Cách bổ sung README khi thêm module

1. Chép `MAU-TIEU-MUC-MODULE.md` thành tiểu mục mới trong mục 4 «Module có sẵn», tiêu đề có id module.
2. Thêm một dòng vào bảng «Trạng thái hiện tại» (mục 1), ghi id module.
3. Thêm đường API hay biến `WEB2API_*` mới thì ghi vào mục 8; giao diện đổi thì chụp lại ảnh bằng
   `scripts/chup-man-hinh.sh`.
4. Chạy test README: `.venv/bin/python -m pytest test/test_web2api_readme.py -q -p no:cacheprovider` — đỏ là còn
   thiếu tài liệu.


### Cờ Rust phần thuần lỗi OpenAI (đợt 2)

`WEB2API_RUST_LOI_OPENAI` mặc định `off`. Không đặt hoặc giá trị ngoài `new`/`shadow`
chạy Python, không nạp extension. `shadow` so Rust rồi trả kết quả/ngoại lệ Python,
chỉ log mã cố định. `new` chạy Rust cho `lam_sach_thong_diep`, `nhac_lai`,
`loai_theo_ma`, `than_loi`; lớp `LoiOpenAI` và handler FastAPI vẫn Python.
Thiếu/lỗi nạp extension hoặc Unicode database khác bản đã record sẽ lùi Python;
kết quả nạp cache trong tiến trình. Lỗi gọi native đã nạp ở `new` được trả nguyên.
Dựng bằng `source rust/env.sh; rust/build-extensions.sh` trước khi thử. Đưa cờ về
`off` ở môi trường tiến trình thử để lùi. Không phải API hot-toggle và không thay
môi trường dịch vụ đang chạy. Chứng cứ: `rust/bao-cao/dot2/KET-QUA.md`.

### Rust tùy chọn cho module AI: SSE (AI-1)

`WEB2API_RUST_MODULE_AI_SSE` mặc định `off`; chỉ `shadow` và `new` bật thử.
Áp dụng bước JSON→bytes SSE của chatgpt-web, gemini-web, claude-web, grok-web,
muse2api; không đổi HTTP/provider parser, messages, tools, finish_reason hay [DONE].
Không cần sửa manifest; module Git mới thiếu cầu nối trên lõi cũ vẫn dùng Python.

- off/không đặt/giá trị khác: dùng Python, không import native.
- shadow: đối chiếu Rust nhưng trả bytes/ngoại lệ Python; chỉ log mã cố định
  `rust_module_ai_lech`, không log dữ liệu khách.
- new: dùng Rust; thiếu/lỗi nạp extension hoặc lỗi native/kiểu trả sai → Python,
  log mã cố định. Cache nạp một lần/tiến trình; extension hỏng vẫn thử hậu tố khác.
  Cây JSON có float, tuple, khóa khác string, lớp con hoặc surrogate/quá64 tầng
  giữ serializer CPython để bảo toàn bytes/lỗi. Không coi những nhánh đó đã port.

Dựng local: `source rust/env.sh`, `rust-anything gate rust/module-ai-rs --json`,
sau đó `bash rust/build-module-ai.sh` (4 jobs, ABI3 PyO3). Cần rustfmt/Clippy cùng
Rust1.91; gate dùng nhúng Python, script cuối dùng chế độ extension không libpython
cụ thể. Không commit binary. Xem `docs/RUST-MODULE-AI.md` và
`rust/bao-cao/module-ai/KET-QUA.md` về kiểm chứng/overhead trước khi bật.
Lùi bằng cờ off trong môi trường tiến trình ở lần vận hành được phép; sửa shell
không đổi dịch vụ đang chạy. Lượt này không restart hoặc bật trên dịch vụ thật.
