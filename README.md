# web2api

<p><a href="https://github.com/TriTue2011/web2api/actions/workflows/docker-build.yml"><img src="https://github.com/TriTue2011/web2api/actions/workflows/docker-build.yml/badge.svg" alt="Docker Build"></a> <a href="https://github.com/TriTue2011/web2api/actions/workflows/security.yml"><img src="https://github.com/TriTue2011/web2api/actions/workflows/security.yml/badge.svg" alt="Security Scan"></a></p>

Cổng AI chuẩn OpenAI (`/v1/models`, `/v1/chat/completions`, stream, tạo ảnh, video, âm thanh, nhúng...) chạy trong một container Docker nhỏ gọn. Dự án dành cho cá nhân và gia đình muốn hợp nhất các nguồn AI (Google Gemini, Meta Muse...) vào các ứng dụng chuẩn OpenAI (ví dụ OpenAI SDK, curl; chưa kiểm cụ thể với Home Assistant). Điểm khác biệt cốt lõi: lõi đóng vai trò **«phiên dịch viên»** trung lập, không chứa sẵn mã của nhà cung cấp nào; mọi nguồn AI là các **module** độc lập cài thêm lúc chạy từ git, không cần dựng lại ảnh Docker hay khởi động lại dịch vụ.

[English](README.en.md) | [Tiếng Việt](README.md)

```mermaid
flowchart LR
  subgraph NGUOIDUNG["Người dùng & Ứng dụng"]
    KHACH["Ứng dụng khách<br/>(OpenAI SDK, Home Assistant, curl)"]
    QUANTRI["Quản trị viên<br/>(Trình duyệt web)"]
  end
  subgraph W2A["web2api (Máy chủ 127.0.0.1:3031 / Container :8000)"]
    LOI["Lõi phiên dịch viên<br/>(FastAPI /v1 & /api)"]
    MOD["Module độc lập<br/>(modules/<id>/)"]
  end
  NCC["Dịch vụ AI ngược dòng<br/>(Google AI Studio, Meta...)"]

  KHACH -->|"Bearer khoá khách (w2a_...)"| LOI
  QUANTRI -->|"Phiên web (Cookie HttpOnly + CSRF)"| LOI
  LOI -->|"Định tuyến theo tiền tố model"| MOD
  MOD -->|"API / giao thức riêng"| NCC
```

## Tính năng

- **Cổng chuẩn OpenAI toàn diện**:
  - Trò chuyện: `POST /v1/chat/completions` (hỗ trợ stream SSE, keep-alive, chuẩn hoá `finish_reason` khi gọi công cụ).
  - Danh mục mô hình: `GET /v1/models` và `GET /v1/models/{model}` (tự động gom mô hình từ các module đã liên kết và combo).
  - Lõi Rust có thêm: tìm web `POST /v1/search`; tạo PowerPoint sửa được `POST /v1/ppt/generations`, tách ảnh thành lớp Photoshop `POST /v1/psd/generations`.
  - Hình ảnh: Tạo ảnh `POST /v1/images/generations`, sửa ảnh `POST /v1/images/edits`, Responses API `POST /v1/responses` với công cụ `image_generation` (hỗ trợ stream SSE).
  - Video: Tạo video bất đồng bộ `POST /v1/videos`, kiểm tra trạng thái `GET /v1/videos/{id}`, tải tệp `GET /v1/videos/{id}/content`.
  - Âm thanh: Đọc văn bản thành giọng nói `POST /v1/audio/speech` (stream nhị phân), nhận dạng giọng nói `POST /v1/audio/transcriptions` (lõi cung cấp đường chuẩn; cần module có khả năng tương ứng, hiện chưa có module đi kèm).
  - Nhúng & xếp hạng: Tạo vector nhúng `POST /v1/embeddings`, xếp hạng tài liệu `POST /v1/rerank` (lõi cung cấp đường chuẩn; cần module có khả năng tương ứng, hiện chưa có module đi kèm).
- **Kiến trúc Module nạp nóng**: Cài đặt, cập nhật hoặc gỡ bỏ module từ git ngay lúc chạy qua giao diện mà không cần dựng lại ảnh Docker hay tắt dịch vụ. Lõi hoàn toàn trung lập, không chứa tên nhà cung cấp cụ thể nào.
- **Giao diện quản trị tích hợp**:
  - **Studio**: Trò chuyện trực tiếp với AI, xem trước định dạng markdown, tạo ảnh, lưu lịch sử cục bộ trong trình duyệt.
  - **Hệ thống → Module**: Bàn cờ quản lý module, cài đặt từ git, kiểm tra quyền và tài nguyên yêu cầu.
  - **Hệ thống → AI**: Quản lý tài khoản, thêm/bớt nhiều khoá API cho từng nhà cung cấp, cấu hình model và provider.
  - **Hệ thống → Bảo mật & người dùng**: Quản lý người dùng, cấp phát khoá khách, kiểm tra chuỗi băm nhật ký hệ thống.
  - **Hệ thống → Thiết bị**: Quản lý thực thể thiết bị, kiểm soát quyền và hàng chờ phê duyệt hành động rủi ro (lõi cung cấp đường chuẩn; tab này tự ẩn khi chưa có module cung cấp thiết bị).
  - **Hệ thống → Phiên tài khoản**: Xem phiên đăng nhập của từng module theo nhóm thu gọn, kiểm tra ngay trạng thái và xoá phiên (xác nhận hai bước); chỉ hiển thị siêu dữ liệu, không bao giờ lộ cookie/token.
  - **Hệ thống → Tích hợp & công cụ**: Xem công cụ AI sinh từ thiết bị, tìm thử tri thức (kết quả hiện như dữ liệu không tin được), lấy mục lục tài liệu, nạp lại module, gửi sự kiện thử và xem cấu hình cổng gửi ra/webhook (chỉ xem, không hiện bí mật).
  - **Hệ thống → Trợ giúp**: Hướng dẫn sử dụng ngay trên trình duyệt cho người không rành lệnh (thiết lập lần đầu, kết nối ứng dụng khách, khoá khách, thêm module, sao lưu, xử lý sự cố); mọi mục thu gọn đóng mặc định, có ô lọc chữ; mục quản trị chỉ hiện cho admin.
- **Đa người dùng & Phân quyền**: Hỗ trợ hai vai trò `admin` và `user`. Mật khẩu băm an toàn bằng scrypt ($N=2^{14}$), khoá đăng nhập hai tầng chống brute-force phân tán, bảo vệ bất biến còn ít nhất một admin. Phiên web qua cookie `HttpOnly`, `SameSite=Strict`, tự động bật `Secure` và tiền tố `__Host-` khi chạy qua HTTPS, chống CSRF.
- **Khoá khách có phạm vi & Xoay khoá**: Cấp khoá khách (tiền tố `w2a_`) theo phạm vi cụ thể (`chat`, `anh`, `anh_sua`, `video`, `noi`, `nghe`, `nhung`, `xep_hang`, `tim_kiem`, `thiet_bi`, `trinh_duyet`, `*`; phạm vi là mã mở như `thiet_bi:ghi`). Xoay khoá không gián đoạn với thời gian ân hạn cho khoá cũ (mặc định 7 ngày). Kiểm soát trần yêu cầu đồng thời cho từng khoá và toàn cục.
- **Chuyển khoá & Dự phòng thông minh**: Tự động xoay vòng danh sách khoá API trong module, tạm nghỉ khoá gặp lỗi 429 hoặc lỗi hạn mức. Tính năng Combo (`/api/combo`) ghép chuỗi nhiều nguồn AI với cơ chế cầu chì và tự động hạ bậc khi gặp lỗi. Combo thử lại NGAY một lần khi kết nối rớt thoáng qua ở pha gọi (trần «rớt nhanh» `WEB2API_COMBO_THU_LAI_NHANH_GIAY`, mặc định 10 giây); đường đi từng bước nằm ở tiêu đề `x-web2api-duong`. Token đăng nhập dạng JWT tự làm mới khi còn dưới ngưỡng ngày (vòng nền mỗi 6 giờ, đổi bằng `WEB2API_JWT_LAM_MOI_KHOANG_GIAY`, tắt bằng `WEB2API_JWT_LAM_MOI_BAT=0`); trạng thái từng khoá: `GET /api/modules/{id}/jwt-trang-thai`. ChatGPT Web KHÔNG vượt lớp chống bot của chatgpt.com: 403 ở bước chat được báo rõ là bị chặn (không đánh dấu khoá hỏng, không thử các khoá kế); muốn chat ChatGPT hãy dùng module `openaicodex` hoặc khoá API. Thử chat thật từng nhà cung cấp: `POST /api/modules/{id}/thu-chat` (trần `WEB2API_THU_CHAT_TRAN_GIAY`, mặc định 60 giây).
- **Sao lưu & Khôi phục mã hoá**: Xuất bản sao lưu cấu hình mã hoá AES-256-GCM với mật khẩu (`POST /api/sao-luu`). Khôi phục kiểm chứng toàn vẹn, bảo vệ quyền chủ sở hữu khoá, tự động hoàn tác nếu lỗi ghi (`POST /api/khoi-phuc`).
- **Nhật ký chống sửa lén (Tamper-evident)**: Từng dòng nhật ký được liên kết bằng chuỗi băm SHA-256 (`truoc` và `bam`), tự động phát hiện can thiệp hoặc đứt chuỗi (`GET /api/nhat-ky/chuoi`). Tự động che giấu khoá và bí mật trong mọi thông báo lỗi và nhật ký.
- **Đo tài nguyên theo yêu cầu (NV261)**: Chỉ đo khi có người gọi API — không đo nền, mở trang không tự đo. (Nút «Đo ngay»/«Đo lại» trên trang Hệ thống → Module chưa nối: đang nền lại lên trang Module mới của NV259.) `POST /api/he-thong/do-tai-nguyen` (chỉ quản trị, `Cache-Control: no-store`, tối đa 1 lần/giây/người dùng) trả một ảnh chụp dùng chung: RAM từng module (quét tham chiếu từ biến toàn cục — nhãn «ước lượng»; dịch vụ phụ khai `dich_vu_phu` trong manifest thì đọc cgroup của chính container đó — nhãn «đo», không đọc được thì «chưa đo»), CPU từng module (lấy mẫu ngăn xếp mọi luồng, cửa sổ ≥ 2 giây), GPU, và phần RAM «chưa quy cho module». Mỗi lần cài module thành công cũng ghi lại hiệu RAM của lõi «lúc nạp +N MB (đo)».
- **Trình duyệt từ xa noVNC (`vnc-xa`)**: Mở workspace trình duyệt trên máy chủ qua noVNC (cần dịch vụ trình duyệt riêng `dich-vu/trinh-duyet`, cấu hình `dich_vu_url` và `khoa_dich_vu`) để đăng nhập thủ công các dịch vụ có CAPTCHA/OTP, duy trì phiên và tự động đưa cookie sang module khác mà không lộ ra ngoài. Module khai khả năng `trinh_duyet_xem` (vd `may-dang-nhap`) còn cho xem trực tiếp màn hình đang đăng nhập tự động qua `POST /api/trinh-duyet/{module}/xem` (cần xác nhận lại, vé một lần 60 giây). Với `may-dang-nhap`, quản trị viên đặt mật khẩu xem và bật màn hình trong «Bảo mật & người dùng». Nút «Hiện» yêu cầu nhập lại mật khẩu quản trị nếu chưa bật 2FA, hoặc mã 2FA hay mã khôi phục nếu đã bật. Ảnh màn hình đang đăng nhập dùng `GET /api/trinh-duyet/{module}/man-hinh` (chỉ quản trị, ảnh JPEG chuyển tiếp, không lưu). Xem [bảng API tham chiếu](docs/THAM-CHIEU.md#8-tra-cứu-api-và-biến-môi-trường) cho các đường đặt, hiển thị và bật/tắt.
- **Hồ sơ Google & tái dùng (`/api/danh-tinh`, `/api/tai-khoan/tai-dung`)**: Đăng nhập Google MỘT lần trong một hồ sơ trình duyệt bền (`POST /api/danh-tinh/dang-nhap` tạo + tự đăng nhập; xem `GET /api/danh-tinh` và `GET /api/danh-tinh/{id}/trang-thai`; kiểm lại tín hiệu đăng nhập `POST /api/danh-tinh/{id}/kiem-lai`; gửi mã 2FA `POST /api/danh-tinh/{id}/ma-2fa`; xoá `DELETE /api/danh-tinh/{id}`). Mỗi provider «tái dùng» hồ sơ qua `POST /api/tai-khoan/tai-dung` để tự «Đăng nhập bằng Google» trong hồ sơ đó và thêm tài khoản của chính nó. Gặp CAPTCHA/Cloudflare/xác minh → «cần người» + noVNC, không tự giải. Giao diện quản lý danh tính: mục «Danh tính» ở Hệ thống → AI. Lượng dùng và hạn mức từng tài khoản (chỉ đọc thụ động từ phản hồi nhà cung cấp, thiếu tiêu đề thì ghi «không biết», không bịa số): `GET /api/tai-khoan/luong-dung`, `GET /api/tai-khoan/han-muc` (chỉ quản trị). Đăng nhập chạy nền theo mô-đun hỗ trợ: hỏi tiến độ `GET /api/tai-khoan/da-luu/{id}/dang-nhap-trang-thai`, gửi mã 2FA `POST /api/tai-khoan/da-luu/{id}/ma-2fa` (mã đi qua bộ nhớ tạm rồi bị xoá, không ghi log). Đăng nhập tất cả tài khoản chưa có hồ sơ của một nhóm: `POST /api/tai-khoan/da-luu/dang-nhap-theo-module` (chạy tuần tự, giãn cách, dừng sớm khi gặp N lỗi liên tiếp). Lấy bí mật (mật khẩu/khoá/token) hoặc mã OTP của một tài khoản đã lưu chỉ qua `POST /api/tai-khoan/bi-mat` (không có GET; thân `{"id", "hanh_dong"}`), cần xác nhận lại mật khẩu (step-up), phản hồi `no-store`, nhật ký chỉ ghi ai/bản ghi nào/hành động và không bao giờ ghi giá trị bí mật, khoá TOTP gốc không bao giờ trả.
- **Tìm kiếm tri thức (`/api/tim-kiem`)**: Lõi cung cấp đường chuẩn kết hợp 5 sơ đồ (công tắc nguồn/sơ đồ, lọc nhiều mặt, cây phân cấp, mục lục tài liệu, phễu nối tầng) và đánh dấu dữ liệu nguồn ngoài không tin cậy (cần module có khả năng tương ứng, hiện chưa có module đi kèm).
- **Công cụ AI từ thiết bị (`/api/cong-cu`)**: Lõi cung cấp đường chuẩn tự động chuyển đổi thiết bị và hành động thành công cụ function-calling chuẩn OpenAI; hàng chờ phê duyệt cho các tác vụ nguy hiểm (`/api/phe-duyet`) (cần module có khả năng tương ứng, hiện chưa có module đi kèm).

## Hình ảnh giao diện

![Màn hình Thiết lập ban đầu](docs/anh/thiet-lap-may-tinh.png)
*Màn hình thiết lập tài khoản quản trị viên lần đầu bằng mã thiết lập.*

![Màn hình Đăng nhập](docs/anh/dang-nhap-may-tinh.png)
*Màn hình đăng nhập quản trị viên và người dùng.*

![Lưới quản lý Module](docs/anh/nhieu-o-may-tinh.png)
*Giao diện quản lý module dạng lưới ô với trạng thái nạp nóng.*

![Studio trò chuyện](docs/anh/studio-may-tinh.png)
*Giao diện Studio trò chuyện trực tiếp qua luồng stream chuẩn OpenAI.*

![Bảo mật và người dùng](docs/anh/bao-mat-may-tinh.png)
*Quản lý tài khoản người dùng, cấp phát khoá khách có phạm vi và kiểm tra nhật ký.*

## Bắt đầu nhanh

Tệp `docker-compose.yml` chuẩn của dự án:

```yaml
services:
  web2api:
    image: ghcr.io/tritue2011/web2api:latest
    build: .
    container_name: web2api
    restart: unless-stopped
    ports:
      # Mặc định CHỈ nghe trên máy chủ (127.0.0.1): không công bố cổng ra mạng nhà/Internet.
      # Muốn truy cập từ máy khác trong mạng nhà: đặt WEB2API_BIND=<IP LAN của máy chủ> trong .env.
      - "${WEB2API_BIND:-127.0.0.1}:${WEB2API_PORT:-3031}:8000"
    environment:
      WEB2API_DATA: /data
      WEB2API_GIT_REPO: ${WEB2API_GIT_REPO-TriTue2011/web2api}
      WEB2API_GIT_NHANH: ${WEB2API_GIT_NHANH:-main}
      WEB2API_GIT_THU_MUC: ${WEB2API_GIT_THU_MUC:-modules}
    env_file:
      - path: .env
        required: false
    volumes:
      - ${WEB2API_DATA_DIR:-web2api-data}:/data
    user: "1000:1000"
    cap_drop:
      - ALL
    security_opt:
      - no-new-privileges:true
    # Giới hạn tài nguyên (KHÔNG bắt buộc — bỏ đi vẫn chạy; xem mục «Giới hạn tài nguyên»): chặn một module lỗi
    # ăn hết RAM/CPU của máy chủ và kéo các dịch vụ khác chết theo. Dùng thực tế khoảng 100 MB RAM, gần 0% CPU.
    mem_limit: 1g
    cpus: 0.5
    pids_limit: 100
    labels:
      com.centurylinklabs.watchtower.enable: "false"

volumes:
  web2api-data:
    name: web2api-data
```

### Giới hạn tài nguyên (không bắt buộc)

Ba dòng `mem_limit`, `cpus`, `pids_limit` trong compose chỉ là hàng rào bảo vệ, KHÔNG phải điều kiện để web2api chạy: bỏ đi (xoá dòng) dịch vụ vẫn chạy bình thường. Chúng chặn một module lỗi (rò bộ nhớ, vòng lặp, sinh tiến trình vô hạn) ăn hết RAM/CPU của máy chủ và kéo dịch vụ khác trên cùng máy chết theo (vì module cài từ git chạy ngay trong tiến trình lõi). Dùng thực tế khoảng 100 MB RAM, gần 0% CPU. Máy chủ chỉ chạy riêng web2api thì bỏ cũng được; máy dùng chung với dịch vụ khác thì nên giữ.
- `mem_limit`: tăng thoải mái (`2g`, `4g`…) nếu dùng nhiều module hoặc ảnh/video lớn. Đổi nóng không cần khởi động lại bằng lệnh `docker update --memory 2g --memory-swap 2g web2api` (và sửa cả compose để lần tạo lại sau không quay về giá trị cũ).
- `cpus`: dòng nên bỏ trước nhất (chỉ làm việc băm mật khẩu scrypt và đăng nhập chậm hơn khi nhiều người cùng đăng nhập).
- `pids_limit`: nên giữ để ngăn chặn module sinh tiến trình vô hạn.
*(Chi tiết xem tại [docs/THAM-CHIEU.md mục 5](docs/THAM-CHIEU.md#5-cài-đặt-và-vận-hành-qua-docker)).*

### Bước 0 — tạo khoá mã hoá (làm MỘT lần, trước `docker compose up`)

Compose mẫu bật `WEB2API_BAT_BUOC_MA_HOA=1`: mọi bí mật lưu trên đĩa (khoá API, cookie, danh tính, phiên đăng nhập) được **mã hoá AES-256-GCM** bằng một *khoá chính* 32 byte. Thiếu hoặc sai khoá thì web2api **từ chối khởi động**, không lặng lẽ lưu dạng rõ. Khoá do bạn tự sinh (không ai cấp):

```bash
umask 077
openssl rand -base64 32 > khoa-chinh      # khoá chính, tạo cạnh docker-compose.yml
sudo chown 1000:1000 khoa-chinh           # container chạy uid 1000 phải đọc được; quyền vẫn 0600
```

- Tệp `khoa-chinh` nằm **ngoài** thư mục dữ liệu (`/data`) nên chụp ổ dữ liệu không lấy được khoá; đã ghi trong `.gitignore`, **đừng commit**.
- **Chép một bản dự phòng ra nơi an toàn ngoài máy này** (trình quản lý mật khẩu…): mất khoá thì các bí mật đã mã hoá không giải được nữa.
- Chưa tạo tệp thì `docker compose up` báo lỗi rõ ràng (không tự tạo thư mục rỗng).
- Cài mới: không cần gì thêm. Đang chạy bản cũ với dữ liệu dạng rõ: **không bật thẳng** — di trú trước, xem [docs/TRIEN-KHAI.md mục 8.3](docs/TRIEN-KHAI.md).
- Đổi sang khoá khác về sau: [docs/TRIEN-KHAI.md mục 8.2](docs/TRIEN-KHAI.md). Muốn tắt bắt buộc (không khuyến nghị): xoá hai dòng `WEB2API_BAT_BUOC_MA_HOA` và `WEB2API_KHOA_CHINH_TEP` cùng khối `type: bind` trong compose.

### 3 bước khởi chạy

1. **Khởi động dịch vụ:**
   ```bash
   docker compose up -d
   ```

2. **Lấy mã thiết lập ban đầu:**
   Khi khởi động lần đầu (chưa có tài khoản admin), hệ thống tự sinh mã thiết lập ngẫu nhiên lưu tại tệp `/data/ma_thiet_lap` (quyền 0600). Mã không bao giờ được in ra log. Đọc mã bằng lệnh:
   ```bash
   docker exec web2api cat /data/ma_thiet_lap
   ```
   *(Nếu có đặt sẵn biến `WEB2API_ADMIN_KEY`, giá trị khoá đó cũng có thể dùng làm mã thiết lập ban đầu).*

3. **Thiết lập tài khoản, cài module & kiểm tra gọi API:**
   - Mở trình duyệt truy cập `http://127.0.0.1:3031` (hoặc `http://<IP-máy-chủ>:3031` nếu đã đặt `WEB2API_BIND`).
   - Màn hình **Thiết lập** xuất hiện: dán mã thiết lập vừa lấy ở bước 2, đặt Tên đăng nhập và Mật khẩu cho tài khoản admin đầu tiên, bấm **Thiết lập và đăng nhập**. Tệp `ma_thiet_lap` sẽ tự động bị xoá.
   - Hệ thống tự động tạo phiên đăng nhập.
   - **Cài module và thêm khoá API**: Vào tab **Hệ thống → Module**, tìm module `gemini-api` và bấm **Cài đặt**. Sau đó vào **Hệ thống → AI → Tài khoản** (nhóm `gemini-api`) để thêm khoá Google AI Studio của bạn. (Nếu chưa cài module và thêm khoá thì danh sách model sẽ rỗng và chưa thể gọi chat).
   - Vào **Hệ thống → Bảo mật & người dùng** để tạo khoá khách (Client Key) hoặc vào trang cá nhân để tạo khoá API riêng.
   - Thử nghiệm gọi API bằng lệnh `curl`:
     ```bash
     # Liệt kê danh sách model sẵn sàng:
     curl -s -H "Authorization: Bearer <khoá-khách>" http://127.0.0.1:3031/v1/models
     # Gửi thử một yêu cầu trò chuyện:
     curl -s -X POST http://127.0.0.1:3031/v1/chat/completions \
       -H "Authorization: Bearer <khoá-khách>" \
       -H "Content-Type: application/json" \
       -d '{"model": "gemini/gemini-2.5-flash", "messages": [{"role": "user", "content": "Xin chào web2api!"}]}'
     ```
   > [!IMPORTANT]
   > Mọi tuyến API đều bắt buộc phải có xác thực (Bearer khoá khách/khoá quản trị hoặc cookie phiên đăng nhập). Các ngoại lệ mở không cần xác thực duy nhất là: `GET /` (trang khởi đầu), `GET /health` (kiểm tra sức khoẻ), `GET/POST /api/thiet-lap` (kiểm tra và thiết lập admin ban đầu), `POST /api/dang-nhap` (đăng nhập), giao diện tĩnh của module đã cài `GET /m/<id>/...`, và các đường phục vụ phiên noVNC (`GET/POST /novnc/dang-nhap`, `/novnc/s/...`).

## Module có sẵn

| Module | Khả năng | Giao thức | Trạng thái |
|---|---|---|---|
| `gemini-api` | Chat stream, tạo ảnh, video Veo | OpenAI HTTP | Có sẵn (chat đã kiểm với Google thật; ảnh và video Veo chưa kiểm với Google thật, cần khoá trả phí Google AI Studio) |
| `muse` | Trò chuyện | Noise XX WebSocket | Thử nghiệm, chưa kiểm với dịch vụ thật (cần khoá thiết bị X25519) |
| `muse2api` | Trò chuyện miễn phí bằng cookie | WebSocket + Noise XX | Có sẵn (giao thức web trực tiếp muse.ai, không cần API key; tái dùng hồ sơ Google NV93 — NV90-C: có thể không có Google SSO do SSO Meta; chưa kiểm với dịch vụ thật) |
| `chatgpt-web` | Trò chuyện miễn phí bằng token | HTTPS (API web chatgpt.com) | Thử nghiệm (tái dùng hồ sơ Google NV93: «Continue with Google» trong hồ sơ, gói Free/Plus/Pro suy từ cấu trúc, model theo gói). Bản Rust với tài khoản Free: giọng nói thành chữ chạy thẳng; trò chuyện và vẽ ảnh qua `chatgpt2api` do w2a tự chạy, dùng được nhiều tài khoản (vẽ ảnh mới thử với máy chủ giả) |
| `openaicodex` | Đăng nhập OAuth PKCE, làm mới token, theo dõi hạn mức, chat Codex | HTTPS (OAuth + Codex Responses API) | Có sẵn (đăng nhập OAuth qua hành động thiết bị, token lưu kho riêng mã hoá, tự làm mới + đánh dấu tài khoản hỏng/deactivated; kiểm với máy chủ giả; chưa kiểm với tài khoản thật) |
| `claude-web` | Trò chuyện miễn phí bằng cookie | HTTPS (API web claude.ai) | Có sẵn (cookie/sessionKey do người dùng dán, xoay nhiều tài khoản; đăng nhập lại tự động + khôi phục nhiều tầng NV89; tái dùng hồ sơ Google NV93; chưa kiểm với claude.ai thật) |
| `antigravity` | Trò chuyện đa mô hình qua CLI | HTTP Bridge | Có khung, chưa kiểm với `agy` thật (cần dịch vụ cầu nối ngoài container) |
| `vnc-xa` | Workspace trình duyệt từ xa noVNC | HTTP / WebSocket | Có sẵn (cần dịch vụ trình duyệt riêng `dich-vu/trinh-duyet`, cấu hình `dich_vu_url` và `khoa_dich_vu`; đã chạy với Firefox thật, chưa thử đưa một phiên đã đăng nhập sang module khác; đăng nhập tay, trích xuất cookie sang module khác) |
| `gemini-web` | Trò chuyện miễn phí bằng cookie Google | HTTP (batchexecute nội bộ) | Thử nghiệm, chưa kiểm với dịch vụ thật (giao thức web không chính thức; ảnh/video chưa làm; đăng nhập lại tự động + khôi phục nhiều tầng NV89; tái dùng hồ sơ Google NV93 + model theo tài khoản NV91-P3) |
| `grok-web` | Trò chuyện miễn phí bằng cookie | WebSocket tới grok.com | Thử nghiệm, chưa kiểm với grok.com thật (cần cookie tài khoản thật; đăng nhập lại tự động + khôi phục nhiều tầng NV89; tái dùng hồ sơ Google NV93 — Cloudflare → `can_nguoi`, không tự tích/giải) |
| `grok-api` | Trò chuyện bằng khoá API xAI | OpenAI HTTP | Có sẵn (API chính thức xAI, xoay nhiều khoá, cho khoá nghỉ khi hết hạn mức; chưa kiểm với api.x.ai thật) |
| `viettel-ai` | Đọc, nghe tiếng Việt, đọc giấy tờ và biển số xe, trò chuyện bằng Viettel AI | HTTP | Chỉ chạy trên lõi Rust (gói Trải nghiệm trước, hết lượt thì sang Model Hub; chưa kiểm với khoá thật) |
| `meta-ai` | Trò chuyện, tìm web, vẽ và sửa ảnh, tạo video bằng tài khoản meta.ai | WebSocket (giao thức web của meta.ai) | Chỉ chạy trên lõi Rust (đã kiểm với meta.ai thật: chat, tìm web, vẽ ảnh; dùng chung tài khoản với Muse) |
| `nhaptaikhoan` | Xem trước nhập tài khoản hàng loạt từ 9router (tệp `.json`/`.json.gz`), sub2api và CPA — chỉ xem trước dạng che, chỉ quản trị, chưa nối kho tài khoản (NV164) | HTTP tới máy chủ do quản trị nhập (`sub2api`/`CPA`) + tệp | Có sẵn (kiểm với máy chủ giả + tệp giả; `ap_dung` chưa nối kho nên từ chối rõ ràng; chưa kiểm với dịch vụ thật) |
| `ho-so-google` | Đăng nhập Google một lần trong hồ sơ trình duyệt bền, tái dùng cho mọi provider | Điều khiển trình duyệt (Marionette) | Có sẵn (gặp CAPTCHA/xác minh → «cần người» + noVNC, không tự giải; chưa kiểm với Google thật) |
| `zalo-bot` | Kênh Zalo Bot hai chiều: gửi tin nhắn văn bản ra qua Bot API (mỗi đích khai rõ bot; không «bot mặc định») + nhận tin vào qua webhook của lõi (NV117) | HTTPS (bot-api.zaloplatforms.com) | Có sẵn (kiểm với Zalo giả cục bộ; chưa kiểm với Zalo thật) |
| `tuya` | Thiết bị Tuya chuẩn C1: đám mây (Open API ký HMAC, chỉ đúng 6 miền Tuya) + LAN (giao thức 6668 tự viết, chỉ IP riêng khai tường minh); điều khiển mặc định TẮT, khoá/bếp/bình nóng lạnh không bao giờ điều khiển được | Tuya Open API (HTTPS) + TCP/UDP nội bộ | Có sẵn (kiểm với máy chủ Tuya giả + thiết bị LAN giả; CHƯA kiểm với thiết bị Tuya thật) |
| `mikrotik-routeros` | Kiểm soát mạng LAN từ router MikroTik (mặc định chỉ đọc) | RouterOS API nhị phân qua TLS | Có sẵn (đọc DHCP lease + bảng host, cổng mạng, tài nguyên router, WireGuard, Kid Control; máy chủ Rust thêm chỉ ra cài đặt làm điện thoại rớt mạng, duyệt máy lạ, nhóm máy, chặn, giới hạn tốc độ, VPN, DNS khi có tài khoản điều khiển; chưa kiểm với router thật) |
| `adguard` | Thống kê DNS chặn quảng cáo cả nhà từ AdGuard Home trong LAN + bật/tắt bảo vệ (tắt kèm thời gian tự bật lại, mặc định 5 phút) | REST API AdGuard Home (Basic auth, chỉ LAN) | Có sẵn 0.1.0 (chỉ thư viện chuẩn; hành động `bao_ve` là `nguy_hiem` theo cấu trúc, qua phê duyệt của lõi; không trả nguyên nhật ký truy vấn; chưa kiểm với AdGuard thật) |
| `telegram-bot` | Gửi thông báo ra Telegram, nhận tin nếu quản trị bật (bản Rust) (chuẩn `kenh_ra`, `POST /api/gui/telegram-bot`) | HTTPS (Bot API api.telegram.org) | Có sẵn (nhiều đích do chủ máy khai, tin dài tự tách, token chặn rò qua log; chưa kiểm với api.telegram.org thật) |
| `facebook` | Đăng bài lên Trang Facebook qua Graph API chính thức (chuẩn C1: mỗi Trang một thực thể rủi ro «nguy_hiem», quản trị xác nhận trước khi đăng; bài chữ/link, ảnh, video) | HTTPS (Graph API graph.facebook.com) | Có sẵn (kiểm với máy chủ Graph giả cục bộ; chưa kiểm với Facebook thật; không đăng nhóm — Meta đã gỡ Groups API) |
| `home-assistant` | Đọc trạng thái + điều khiển có kiểm soát thiết bị Home Assistant (chuẩn C1) | HTTPS (REST API của HA) | Có sẵn (kiểm với máy chủ HA giả; chưa kiểm với Home Assistant thật) |
| `zte-e2633` | Nguồn máy mạng WiFi (chỉ đọc) từ bộ phát ZTE E2633 — **VAI TRÒ DỰ PHÒNG**: chỉ bật khi không có Home Assistant đọc ZTE (bộ phát có thể chỉ cho một phiên) | HTTPS (trang quản trị bộ phát) | Có sẵn 0.2.0 (kiểm biên rồi lưu ngay, đăng nhập thử chỉ cảnh báo; một phiên, tạm ngừng 30' khi bị từ chối; chưa kiểm với bộ phát thật) |
| `doc-ma-hop-thu` | Đọc mã xác minh gửi về Gmail qua IMAP — CHỈ ĐỌC (chuẩn `ma_xac_minh`; lõi gọi khi tích «Lấy mã từ Gmail») | IMAP SSL tới imap.gmail.com:993 | Có sẵn (kiểm với máy chủ IMAP giả; chưa kiểm với Gmail thật) |
| `doc-viettat` | Chuẩn hoá chữ để đọc tiếng Việt (TTS: số, đơn vị, viết tắt, hoá học, ký hiệu) | Cục bộ (thuần Python, không mạng) | Có sẵn (chuẩn C2 công cụ `chuan_hoa_doc`, 8 lớp lỗi, chống ReDoS, trần 20.000 ký tự) |
| `van-phong` | Văn phòng: công cụ `office_*` qua container phụ OfficeCLI (mặc định tắt) + OCR bằng model thị giác qua điểm chat do quản trị khai + dựng Word/Excel bằng zipfile + `kiem_tai_lieu` chặn zip bomb/zip-slip/XXE | HTTP nội bộ tới dịch vụ van-phong-office + điểm chat do quản trị khai | Có sẵn (kiểm với nhị phân giả + máy chủ chat giả + kiểm tĩnh Dockerfile; chưa kiểm với OfficeCLI/model thật) |
| `rclone` | Cầu nối lưu trữ đám mây qua rclone: liệt kê/đọc/tải về/tải lên/xoá/chuyển tệp trên 150+ backend (Google Drive, S3/R2, OneDrive, WebDAV…); hành động ghi/xoá mặc định TẮT | HTTP nội bộ tới dịch vụ dich-vu/rclone | Có sẵn (NV161; kiểm với nhị phân rclone giả; **chưa kiểm với dịch vụ đám mây thật**) |
| `thuthach` | Nhận diện thử thách chống bot (reCAPTCHA v2/v3, Turnstile, chọn hình/quiz, CAPTCHA chữ, mã OTP, mã 2FA, BotGuard) bằng cấu trúc rồi báo «cần người» + hướng dẫn noVNC — KHÔNG giải (chuẩn C2 `thiet_bi`) | Không gọi mạng (thuần phân tích chuỗi trong tiến trình lõi) | Có sẵn (33 test; phần giải của captcha-solver không port — quy tắc kho: không giải CAPTCHA) |
| `tro-ly-giao-vien` | Trợ lý giáo viên (đợt 1: ra đề + chấm thuần hàm không gọi mô hình, rubric, gợi ý bậc thang, kho đề 0600 theo danh tính; đợt 2: chấm tự luận bằng model của lõi, điểm là đề xuất cho giáo viên xác nhận) | Cục bộ (thuần Python; đợt 2 chỉ gọi loopback /v1 khi đã cấu hình model + khoá khách) | Có sẵn (chuẩn C2 thực thể thu_vien + kho_de + ket_qua_cham; kho 0600 ghi nguyên tử, IDOR theo danh tính; bài học sinh là dữ liệu không tin, không log, không lưu cùng kết quả) |
| `khoa-cua` | Khoá cửa Tuya: trạng thái khoá + nhật ký mở/đóng + học tên người từ mã mở (thiết bị C1). Mở khoá LUÔN nguy_hiem theo cấu trúc, chỉ quản trị sau cửa sổ xác nhận lại, mọi lần mở ghi nhật ký bất biến, điều khiển mặc định TẮT | HTTPS (Tuya Open API) | Có sẵn (kiểm với khoá giả + MockTransport; chưa kiểm với khoá cửa thật) |
| `chay-ma` | Chạy đoạn mã Python trong container docker dùng-một-lần cách ly (không mạng, rootfs chỉ đọc, user không-root, trần CPU/RAM/thời gian/đầu ra) qua dịch vụ phụ chay-ma — mặc định tắt; `chay_python` rủi ro `nguy_hiem` (lõi bắt phê duyệt), `kiem_tinh` soi tĩnh không chạy | HTTP nội bộ tới dịch vụ chay-ma | Có sẵn (kiểm với docker giả + kiểm tĩnh Dockerfile + bootstrap rlimit chạy thật; chưa kiểm với Docker thật) |
| `tro-ly` | Trợ lý trả lời tin nhắn riêng bằng AI: bật tắt thiết bị, dùng công cụ của các module khác, nhớ và học theo từng người; việc nguy hiểm chờ duyệt trên web | Nội bộ (hỏi AI qua chính máy chủ) | Có sẵn, chỉ chạy trên máy chủ bản Rust |
| `youtube` | Máy phát YouTube/Zing chạy thẳng trong web2api cho Home Assistant (NV277, NV289): đường riêng `/m/youtube/api/integration/*` xác thực bằng khoá khách phạm vi `tich_hop@youtube` và vé luồng ký; tìm/giải YouTube, giải Facebook, nhập playlist và giải luồng Zing; không cần container phụ hay c2a | HTTPS tới youtube.com/googlevideo.com/ytimg.com/facebook.com/fbcdn.net/zingmp3.vn và CDN Zing | Có sẵn (kiểm bằng nguồn giả cục bộ; **chưa kiểm với YouTube/Facebook/Zing, loa hay HA thật**; danh sách phát là tập con dịch vụ cũ) |
| `lich-ics` | Đọc lịch ICS (Google/Outlook/Nextcloud) qua link bí mật — chỉ đọc, trả sự kiện sắp tới cho trợ lý (chuẩn C2 công cụ) | HTTPS tới máy chủ lịch đã khai | Có sẵn (45 test với máy chủ ICS giả; chưa kiểm với lịch thật) |
| `mcp-ngoai` | Nối máy chủ MCP bên thứ ba (Streamable HTTP): mỗi công cụ của nó thành một thiết bị chờ quản trị xác nhận, đổi định nghĩa hay địa chỉ thì duyệt lại, rủi ro «ghi», kết quả gắn `nguon_ngoai` — chỉ chạy trên lõi Rust | HTTPS tới các máy chủ MCP đã khai |
| `chitieu` | Sổ chi tiêu theo hũ (JARS): ghi/xem chi tiêu, tự bù hũ vượt, cảnh báo ngưỡng, tạm ứng công ty — mỗi danh tính một sổ riêng | Cục bộ (thuần Python + SQLite, không mạng) | Có sẵn (chuẩn C2 công cụ; port từ c2a; chưa kiểm với dữ liệu thật) |
| `hoa-don` | Công cụ đối chiếu hoá đơn điện tử XML (bản gốc pháp lý NĐ 123/2020 + TT 78/2021) với bảng danh mục Excel: báo dòng khớp/lệch và tự kiểm phép tính trên hoá đơn (NV162) | Cục bộ (thuần Python, không mạng, không khoá) | Có sẵn (kiểm với hoá đơn giả đúng khuôn TT78 + xlsx giả; chưa kiểm với hoá đơn thật của nhà phát hành) |
| `dich` | Dịch văn bản qua model của lõi + từ điển/thuật ngữ người dùng tự thêm lưu cục bộ + chế độ song ngữ (NV163) | Cục bộ (gọi loopback /v1 của chính lõi) | Có sẵn (kiểm với model giả + máy chủ HTTP giả loopback; chưa kiểm với model thật) |
| `tien-ich-doi-song` | Tiện ích đời sống (chuẩn C2 `thiet_bi`, NV165, port c2a): bản tin tóm tắt theo nguồn/mốc giờ, chỉ đường Nominatim+OSRM, vùng khoảng cách tự học, kiểm tra/chia lô dấu câu lời thoại | HTTPS tới nominatim.openstreetmap.org + router.project-osrm.org (tắt được bằng `bat_tim_duong=0`) | Có sẵn (50 test xanh với dịch vụ GIẢ; chưa kiểm Nominatim/OSRM thật; KHÔNG port lớp gửi Zalo/Telegram và `trong_xe`) |
| `nhin-nha` | Mắt nhà: phát hiện vật thể (YOLO) + nhận diện khuôn mặt trên ảnh qua dịch vụ ML phụ trong nhà — nhận diện mặc định TẮT, sổ mặt mã hoá khi nghỉ | HTTP nội bộ tới dịch vụ nhin-nha-ml (`dich-vu/nhin-nha`) | Có sẵn (kiểm với dịch vụ ML giả + kiểm tĩnh Dockerfile; chưa kiểm với model ONNX thật) |
| `maytram` | Điều khiển máy trạm từ xa qua agent tự kết nối ra: khoá riêng mỗi máy, bắt tay HMAC hai chiều, chống phát lại, tập lệnh ĐÓNG (không chạy lệnh tuỳ ý), rủi ro «nguy_hiem» qua phê duyệt, mặc định TẮT (NV170) | Kênh hai chiều của lõi (điểm gắn truyền tải) | Có sẵn (kiểm với agent GIẢ trong tiến trình; chưa kiểm với máy trạm thật) |
| `zalo-ca-nhan` | Gửi/nhận tin Zalo bằng tài khoản cá nhân qua dịch vụ phụ Node (dich-vu/zalo-ca-nhan, zca-js): kenh_ra + hoi_vong, chỉ nhận người trong danh sách cho phép (mặc định rỗng) | HTTP nội bộ tới dịch vụ | Có sẵn (kiểm với dịch vụ Node GIẢ + adapter giả; mặc định tắt; API không chính thức — có thể bị khoá tài khoản; chưa kiểm với Zalo thật) |
| `register` | Điều phối đăng ký tài khoản có NGƯỜI TRONG VÒNG LẶP: hộp thư tạm + mật khẩu sinh, nhận diện bước rồi DỪNG «cần người» khi gặp thử thách/xác minh — mặc định tắt | HTTPS tới trang đăng ký đã khai + API Inbucket tự host | Có sẵn (kiểm với trang và hộp thư GIẢ; chưa kiểm với nhà cung cấp thật/noVNC thật) |
| `email` | Kênh email hai chiều: gửi ra qua SMTP + nhận tin vào qua IMAP hỏi vòng (nhiều hộp thư; thư từ người lạ bị bỏ) | IMAP/SMTP tới máy chủ do chủ máy khai | Có sẵn (kiểm với máy chủ IMAP/SMTP giả; chưa kiểm với máy chủ thư thật) |
| `tuvanhanh` | Bộ tự vận hành: lập lịch nền làm mới phiên/token, tự đăng nhập lại, theo dõi sức khoẻ nguồn, tự khôi phục, cảnh báo đĩa; kênh báo/hỏi một đường qua kênh ra của lõi (trả lời `cl <số>`) | Nội bộ (qua cổng `gui_ra`/`kenh_vao` của lõi) | Có sẵn (19 test xanh; port từ c2a; chưa kiểm với kênh thật) |
| `mqtt` | Thiết bị nhà qua MQTT, không cần Home Assistant (port từ c2a): khám phá phổ quát bằng `+` nhiều độ sâu (không bao giờ `#`), bản tự khai báo Home Assistant discovery, nhận dạng Frigate; GHI mặc định TẮT, loại nguy hiểm không bao giờ điều khiển được | MQTT (TCP, mặc định 1883) | Có sẵn (kiểm với máy chủ MQTT giả cục bộ; **chưa kiểm với máy chủ MQTT thật**; cần `paho-mqtt==2.1.0` trong container) |
| `may-dang-nhap` | Đăng nhập tự động & quản lý phiên qua container phụ `dich-vu/may-dang-nhap` | HTTP nội bộ | Có sẵn (client mỏng gọi container phụ; chuẩn `thiet_bi` cho AI; kiểm với dịch vụ may-dang-nhap thật cục bộ; chưa kiểm với dịch vụ bên ngoài thật) |
| `anh-ai` | Tạo/sửa ảnh AI qua 10 nhà cung cấp (Gemini/Imagen, fal.ai, Stability, Black Forest Labs/FLUX, Cloudflare, HuggingFace, NVIDIA NIM, SDWebUI, flow, custom) — xếp hàng đợi, chặn ảnh xấu theo cấu trúc | HTTPS tới API của nhà cung cấp đã khai khoá | Có sẵn (kiểm với nhà cung cấp giả HTTP; **chưa kiểm với nhà cung cấp ảnh thật**) |
| `nha-tien-ich` | Nhà tiện ích (port từ c2a): kịch bản nhà, cảnh báo chống dội, nhận diện tình huống, giám sát điện/UPS, cảm biến | Cục bộ (thuần Python; kịch bản/cảnh báo không gọi mạng) | Có sẵn (kiểm với cảm biến/UPS giả; **chưa kiểm với thiết bị nhà thật**) |

- **Cách cài đặt module**: Vào tab **Hệ thống → Module**, duyệt danh sách module tìm thấy từ nguồn git, bấm **Cài đặt**.
- **Cấu hình nguồn git**: Qua biến `WEB2API_GIT_REPO` (mặc định `TriTue2011/web2api`, nhánh `main`, thư mục `modules`). Tính năng tự cài ngầm mặc định TẮT (`tu_dong: false`) — hệ thống chỉ báo khi có bản mới để quản trị viên duyệt quyền trước khi nạp.
- **Dành cho nhà phát triển viết module mới**: Tham khảo chi tiết tại [docs/CHUAN-MODULE.md](docs/CHUAN-MODULE.md) và [docs/CHUAN-BAO-MAT-MODULE.md](docs/CHUAN-BAO-MAT-MODULE.md).

## Kỹ năng và MCP nên thêm

Không cài sẵn, bạn tự chọn: 16 kỹ năng tiếng Việt (viết, kiểm, soát mã; chống dẫn dắt; vườn không nhà trống; ghi nhớ), 11 máy chủ MCP không cần khoá, công cụ bộ nhớ cho AI viết mã. Danh sách và cách thêm: [docs/KY-NANG-VA-MCP.md](docs/KY-NANG-VA-MCP.md).

## Dịch vụ phụ (`dich-vu/`)

Một số module cần tiến trình riêng chạy cạnh web2api (không nằm trong `docker-compose.yml` gốc). Mọi khoá đều do **bạn tự sinh** và phải dán **đúng cùng một giá trị** vào cả dịch vụ lẫn module.

| Dịch vụ | Phục vụ module | Cách chạy | Khoá |
|---|---|---|---|
| `antigravity-cau-noi` | `antigravity` | Tiến trình Python **ngoài container**, trên máy chủ (cổng 8300): `export AGY_CAU_NOI_KHOA="$(openssl rand -hex 24)"; export AGY_HOMES="/srv/agy-homes/acc1"` rồi `python3 dich-vu/antigravity-cau-noi/cau_noi.py`. **Chạy nền** bằng systemd — mẫu unit đầy đủ ở mục «Chạy nền (systemd)» của chính README này: [dich-vu/antigravity-cau-noi/README.md](dich-vu/antigravity-cau-noi/README.md) | `AGY_CAU_NOI_KHOA` tự sinh; dán cùng giá trị vào trường «Khoá cầu nối» của module `antigravity` |
| `trinh-duyet` | `vnc-xa` | Container riêng: `cd dich-vu/trinh-duyet`, đặt `TRINH_DUYET_KHOA` trong `.env`, `docker compose up -d --build`, rồi **bắt buộc** nối lõi vào mạng riêng: `docker network connect web2api-trinh-duyet <tên container web2api>` (dịch vụ không công bố cổng nào ra ngoài). Chi tiết: [dich-vu/trinh-duyet/README.md](dich-vu/trinh-duyet/README.md) | `TRINH_DUYET_KHOA` tự sinh bằng `openssl rand -hex 32`; dán cùng giá trị vào trường `khoa_dich_vu` của module `vnc-xa` |
| `van-phong-office` | `van-phong` | Container riêng (OfficeCLI, cổng nội bộ 8701): `cd dich-vu/van-phong-office && docker build -t van-phong-office:1.0 .` rồi `docker run -d` với `-e OFFICE_KHOA=<khoá>` trên mạng Docker nội bộ (lệnh đầy đủ trong README của dịch vụ). Chi tiết: [dich-vu/van-phong-office/README.md](dich-vu/van-phong-office/README.md) | `OFFICE_KHOA` tự sinh bằng `openssl rand -hex 24`; dán cùng giá trị vào trường `khoa_dich_vu` của module `van-phong` |
| `chatgpt2api` | `chatgpt-web` (bản Rust) | w2a **tự chạy** khi có tệp `/usr/local/bin/chatgpt2api`; dựng tệp đó từ `dich-vu/chatgpt2api`. Cập nhật theo dự án gốc bằng `./cap-nhat.sh`. Chi tiết: [dich-vu/chatgpt2api/README.md](dich-vu/chatgpt2api/README.md) | **Tự sinh** mỗi lần bật, không phải khai |
| `youtube-phat` | `youtube-phat` (+ Home Assistant) | Container riêng (cổng 8713): `cd dich-vu/youtube-phat && docker compose up -d --build`. Chi tiết: [dich-vu/youtube-phat/README.md](dich-vu/youtube-phat/README.md) | Token tích hợp **tự sinh** lần đầu trong `/data/youtube_phat/integration_token` — lấy bằng `docker compose exec youtube-phat cat /data/youtube_phat/integration_token` rồi dán vào module |
| `rclone` | `rclone` | Container riêng (chỉ công bố `127.0.0.1:8702`): `cd dich-vu/rclone && docker build -t rclone-bridge:1.0 .` rồi `docker run -d` với `-e RCLONE_KHOA=<khoá>` trên mạng Docker nội bộ (lệnh đầy đủ trong README của dịch vụ). Chi tiết: [dich-vu/rclone/README.md](dich-vu/rclone/README.md) | `RCLONE_KHOA` tự sinh (chuỗi ngẫu nhiên dài); dán cùng giá trị vào module `rclone` |
| `gpu-node` | Các nút GPU từ xa (nghe/thị giác/tách âm) | Chạy trên **máy có card NVIDIA** (thường là máy khác): `cd dich-vu/gpu-node && cp .env.mau .env` (đặt `GPU_NODE_BIND` là IP LAN của máy GPU), `docker compose up -d`. Chi tiết: [dich-vu/gpu-node/README.md](dich-vu/gpu-node/README.md) | Khoá nút **tự sinh** lần đầu và chỉ in một lần: `docker logs gpu-node-cong 2>&1 \| grep "KHOA NUT GPU"`; dán khoá đó khi «Thêm máy GPU» trong web2api |
| `muse-web` | (công cụ dòng lệnh, không phải module) | Không phải dịch vụ nền: chạy tay từ gốc kho `./.venv/bin/python dich-vu/muse-web/muse_web.py …` để giao việc cho agent Muse. Chi tiết: [dich-vu/muse-web/README.md](dich-vu/muse-web/README.md) | Không có khoá dịch vụ; cookie tài khoản nạp qua stdin hoặc tệp quyền 0600 trong `$MUSE_WEB_DIR` (mặc định `~/.config/muse-web`) |
| `camera` | `cameranha` | Container riêng (chỉ thư viện chuẩn, cổng nội bộ 8714): `docker build -t camera-dv dich-vu/camera && docker run -d --network <mạng-nội-bộ> -e CAM_KHOA=<khoá> camera-dv` (chụp go2rtc/RTSP, phát loa NetSDK). Chi tiết: [dich-vu/camera/README.md](dich-vu/camera/README.md) | `CAM_KHOA` tự sinh (≥ 24 ký tự); dán cùng giá trị vào trường `dich_vu_khoa` của module `cameranha` |
| `chay-ma` | `chay-ma` | Container riêng (chạy mã Python trong container dùng-một-lần cách ly). Chi tiết: [dich-vu/chay-ma/README.md](dich-vu/chay-ma/README.md) | Không có khoá dịch vụ |
| `may-dang-nhap` | `may-dang-nhap` | Container riêng (tự động hoá bước đăng nhập hợp lệ; gặp thử thách dừng cần người + noVNC, không giải CAPTCHA). Chi tiết: [dich-vu/may-dang-nhap/README.md](dich-vu/may-dang-nhap/README.md) | Xem README của dịch vụ |
| `nhin-nha` | `nhin-nha` | Container riêng (YOLO/SCRFD/ArcFace cho module `nhin-nha`). Chi tiết: [dich-vu/nhin-nha/README.md](dich-vu/nhin-nha/README.md) | Không có khoá dịch vụ |
| `zalo-ca-nhan` | `zalo` | Container riêng (Node, kết nối Zalo tài khoản cá nhân qua API không chính thức). Chi tiết: [dich-vu/zalo-ca-nhan/README.md](dich-vu/zalo-ca-nhan/README.md) | Xem README của dịch vụ |
### Module anh-ai — Ảnh AI: tạo/sửa ảnh qua nhiều nhà cung cấp

Port từ c2a (NV192): tạo và sửa ảnh qua 10 nhà cung cấp (Gemini/Imagen, fal.ai, Stability, Black Forest Labs/FLUX, Cloudflare, HuggingFace, NVIDIA NIM, SDWebUI, flow, custom); xếp hàng đợi, chặn ảnh xấu theo cấu trúc. Chi tiết: [modules/anh-ai/README.md](modules/anh-ai/README.md).

### Module nha-tien-ich — Nhà tiện ích: kịch bản, cảnh báo, cảm biến

Port từ c2a (NV195): kịch bản nhà (thử khô mặc định), cảnh báo chống dội, nhận diện tình huống, giám sát điện/UPS và cảm biến; chặn SSRF bằng allowlist cấu trúc.

### Module mqtt — Thiết bị nhà qua MQTT (không cần Home Assistant)

Đường thứ hai biết nhà (port từ c2a, NV151): nối máy chủ MQTT trong mạng nhà, khám phá bằng `+` nhiều độ sâu (không `#`), đọc bản tự khai báo Home Assistant discovery + nhận dạng Frigate. GHI mặc định TẮT; loại nguy hiểm không bao giờ điều khiển được. Chi tiết: [modules/mqtt/README.md](modules/mqtt/README.md). **Chưa kiểm với máy chủ MQTT thật.**

## Cấu hình

Các biến môi trường thường dùng nhất (cấu hình trong `.env` hoặc Docker Compose):

| Biến môi trường | Mặc định | Tác dụng |
|---|---|---|
| `WEB2API_DATA` | `/data` | Đường dẫn thư mục dữ liệu bên trong container (khoá, cấu hình, phiên, module cài lúc chạy) |
| `WEB2API_BIND` | `127.0.0.1` | Địa chỉ IP máy chủ để container lắng nghe (chỉ trong compose; đặt IP LAN để mở mạng nhà) |
| `WEB2API_PORT` | `3031` | Cổng dịch vụ lắng nghe trên máy chủ (chỉ trong compose) |
| `WEB2API_ADMIN_KEY` | Tự sinh | Khoá quản trị dự phòng (Bearer); để trống tự sinh lưu vào `<WEB2API_DATA>/admin_key` |
| `WEB2API_GIT_REPO` | `TriTue2011/web2api` | Kho GitHub chứa module (`chủ/kho`); đặt rỗng để tắt nguồn git |
| `WEB2API_GIT_NHANH` | `main` | Nhánh git theo dõi module |
| `WEB2API_GIT_THU_MUC` | `modules` | Thư mục chứa module trong kho git |
| `WEB2API_GITHUB_TOKEN` | Không | Token GitHub PAT (quyền `Contents: Read`) cho kho riêng tư hoặc tránh hạn mức 60 req/h (`WEB2API_GIT_TOKEN` là bí danh) |
| `WEB2API_TIN_PROXY` | Không | Đặt `1` để tin `X-Forwarded-Proto` từ proxy ngược, bật cookie `Secure` và tiền tố `__Host-` |
| `WEB2API_TRUST_PROXY` | Không | Danh sách CIDR của proxy ngược/Cloudflare để bóc tách IP khách từ `X-Forwarded-For` |
| `WEB2API_PUBLIC_URL` | Không | Địa chỉ URL công khai chính thức (ví dụ `https://ai.example.com`). Khi đặt, Host là tên miền khác (kể cả tên LAN `nas.local`) bị 421; chỉ IP và localhost luôn qua |
| `WEB2API_QT_IP_CHO_PHEP` | Không | Danh sách CIDR (ví dụ `192.0.2.0/24`) giới hạn mạng được gọi API quản trị và thiết lập |
| `WEB2API_KHACH_DONG_THOI` | `4` | Số yêu cầu đồng thời tối đa cho mỗi khoá khách (`0` = không giới hạn) |
| `WEB2API_V1_DONG_THOI_TOAN_CUC` | `32` | Số yêu cầu đồng thời tối đa toàn cục cho cổng `/v1` (`0` = không giới hạn) |
| `WEB2API_THAN_TOI_DA_MB` | `25` | Trần dung lượng thân yêu cầu JSON (MB) cho `/v1` và `/api/*` |
| `WEB2API_TEP_TOI_DA_MB` | `25` | Trần dung lượng yêu cầu multipart/form-data tải tệp (MB) |
| `WEB2API_RL_LOI_XAC_THUC` | `30` | Ngưỡng sai khoá tối đa trong cửa sổ thời gian trước khi tạm khoá IP trong `WEB2API_RL_KHOA_GIAY` (mặc định 60s) |
| `WEB2API_DANG_NHAP_SAI_TOI_DA` | `5` | Số lần đăng nhập sai mật khẩu liên tiếp tối đa của một tài khoản trước khi tạm khoá 15 phút |
| `WEB2API_DANG_NHAP_HONG_LIEN_TIEP_DUNG` | `2` | Số lần đăng nhập hỏng liên tiếp tối đa trước khi dừng cả lô đăng nhập hàng loạt tài khoản đã lưu |
| `TZ` | Không | Múi giờ IANA (ví dụ `Asia/Ho_Chi_Minh`) để hiển thị đúng thời gian trên Studio |
| `WEB2API_DO_CHUAN` | Không | `1` = bật tracemalloc từ lúc khởi động để chẩn đoán phép đo tài nguyên có chuẩn tuyệt đối (chế độ chẩn đoán — web2api chậm đi đáng kể, mặc định tắt) |

- **Máy chủ container/LXC/Proxmox**: Khi container không tự đọc được tài nguyên vật lý của máy chủ, khai báo `WEB2API_MAY_RAM_MB` (MB RAM) và `WEB2API_MAY_CPU` (số nhân CPU).
- **Hạn phiên web**: Thời hạn nhàn rỗi 8 giờ, thời hạn tuyệt đối 7 ngày, tối đa 5 phiên đồng thời cho mỗi tài khoản.
- Bảng tra cứu đầy đủ tất cả các biến hệ thống có tại [docs/THAM-CHIEU.md mục 8](docs/THAM-CHIEU.md#8-tra-cứu-api-và-biến-môi-trường).

## Bảo mật

- **Mặc định an toàn**:
  - Compose chỉ công bố cổng trên `127.0.0.1` của máy chủ (đổi bằng `WEB2API_BIND`), chạy bằng người dùng không đặc quyền `uid 1000:1000`.
  - Tước bỏ toàn bộ đặc quyền Linux (`cap_drop: [ALL]`) và cấm leo quyền (`no-new-privileges:true`).
  - Nguồn git mặc định tắt tự động cài (`tu_dong: false`), chỉ thông báo cập nhật.
  - Khoá khách mới tạo có phạm vi mặc định thu hẹp `["chat"]`, không cấp toàn quyền `*`.
  - Mật khẩu băm an toàn bằng scrypt; khoá đăng nhập hai tầng chống brute-force phân tán kèm băm giả chống tấn công định thời (timing attack).
  - Cookie phiên mang cờ `HttpOnly`, `SameSite=Strict`, tự bật `Secure` và tiền tố `__Host-` khi có HTTPS, chống CSRF.
  - Chống SSRF và bảo vệ đường dẫn: kiểm duyệt chặt chẽ mọi URL từ xa qua `app/tu_xa.py`, ghim IP lúc kết nối và chuẩn hoá đường dẫn tệp. Preset nhà cung cấp AI: `GET /api/modules/tu-xa/preset`; kiểm thuần trước khi đăng ký: `POST /api/modules/tu-xa/kiem-tra` (không ghi, không lộ khoá).
  - Tự động che giấu bí mật/khoá trong lỗi và nhật ký; nhật ký hệ thống ghi chuỗi băm SHA-256 chống sửa lén.
- **Khuyến nghị triển khai ra Internet**:
  - Triển khai sau Cloudflare Tunnel (khuyên dùng — không cần mở cổng router) hoặc reverse proxy theo hướng dẫn chi tiết tại [docs/TRIEN-KHAI.md](docs/TRIEN-KHAI.md).
  - Nên khai báo `WEB2API_TRUST_PROXY` và đặt `WEB2API_TIN_PROXY=1` khi chạy sau reverse proxy (nếu không, chỉ khi đã đặt `WEB2API_PUBLIC_URL` https:// và Host khớp mới tự bật `Secure`).
  - Quản trị máy chủ chỉ dùng khoá SSH (SSH Key), tắt đăng nhập bằng mật khẩu, tắt UPnP trên router.
- **Báo cáo lỗ hổng**: Xem hướng dẫn báo cáo riêng tư tại [SECURITY.md](SECURITY.md).
- **Giới hạn đã biết**:
  - Module cài đặt chạy trong cùng tiến trình Python với lõi (in-process), chia sẻ bộ nhớ và đặc quyền của container.
  - Giao diện chính chưa có CSP toàn cục (đang dùng script nội tuyến) và chưa có HSTS; CSP chặt chỉ áp cho trang module `/m/<id>/` và noVNC.
  - Bản sao lưu có mật khẩu chứa khoá API của các module — cần cất giữ cẩn mật như mật khẩu.

## Portainer và NAS

Cổng dịch vụ mặc định là `3031` (ánh xạ `3031:8000`), dữ liệu gắn ngoài container vào `/data`. Để truy cập từ máy khác trong mạng nhà, đặt `WEB2API_BIND=<IP LAN của máy chủ>` trong `.env`.

### Portainer
1. Vào **Stacks** → **Add stack**, đặt tên stack (ví dụ `web2api`).
2. Dán khối compose ở mục [Bắt đầu nhanh](#bắt-đầu-nhanh) vào trình soạn thảo.
3. Thêm biến môi trường cần thiết ở mục **Environment variables** (như `WEB2API_BIND`).
4. Bấm **Deploy the stack**. Để cập nhật bản mới sau này, bấm **Pull and redeploy**. Lấy mã thiết lập bằng `docker exec web2api cat /data/ma_thiet_lap` trong console container để kích hoạt tài khoản admin lần đầu (mã không bao giờ in ra log).

### NAS (Synology / QNAP / Unraid)
Tạo project/stack mới, dán nội dung compose, rồi gán quyền thư mục dữ liệu cho uid 1000 **trước khi chạy** (`sudo chown -R 1000:1000 <thư-mục-dữ-liệu>` — Synology: `/volume1/docker/web2api`; QNAP: thư mục NAS gắn vào `/data`; Unraid: `/mnt/user/appdata/web2api`), cấu hình user `1000:1000`. Sau khi khởi chạy, mở Terminal container và chạy `cat /data/ma_thiet_lap` để lấy mã thiết lập (mã không in ra log). Unraid: ánh xạ cổng `127.0.0.1:3031:8000` (đặt `3031:8000` là mở ra toàn mạng LAN).

### Chạy trong LXC / Proxmox
Khi chạy web2api trong container LXC hoặc máy ảo Proxmox, cơ chế cgroups có thể khiến container không đọc được số dung lượng RAM và số nhân CPU thực tế của máy chủ vật lý. Khai báo hai biến `WEB2API_MAY_RAM_MB` (ví dụ `8192` cho 8 GB RAM) và `WEB2API_MAY_CPU` (ví dụ `4` cho 4 nhân) trong tệp `.env` để hệ thống hiển thị chính xác tài nguyên trên trang Hệ thống.

## Kho riêng tư (Private Repository)

Có hai loại token cho hai mục đích hoàn toàn khác nhau — không nhầm lẫn. Chi tiết đầy đủ: [docs/TRIEN-KHAI.md](docs/TRIEN-KHAI.md).

**1. Tải ảnh Docker từ ghcr.io khi gói riêng tư:** tạo GitHub Personal Access Token (classic) quyền `read:packages`, rồi `echo $TOKEN | docker login ghcr.io -u <tên-github> --password-stdin` (lưu vào `~/.docker/config.json`, không đặt token vào compose). Portainer: **Registries** → **Add registry** → Custom/GitHub với URL `ghcr.io`.

**2. Nguồn module từ kho GitHub riêng tư:** tạo GitHub Fine-grained PAT quyền **Repository permissions → Contents: Read-only**, khai báo `WEB2API_GITHUB_TOKEN` (hoặc `WEB2API_GIT_TOKEN`) trong compose/`.env` (cũng dùng để tránh hạn mức 60 yêu cầu/giờ/IP).

## Cập nhật, sao lưu, gỡ lỗi

### Cập nhật ảnh Docker
```bash
docker compose pull && docker compose up -d
```

### Sao lưu và khôi phục
- **Sao lưu qua API**: Gửi yêu cầu `POST /api/sao-luu` với thân JSON `{"mat_khau": "...", "kem_phien": false}` (mật khẩu ≥ 12 ký tự để mã hoá toàn bộ bí mật bằng AES-256-GCM; nếu không đặt mật khẩu, bản sao lưu sẽ bỏ qua khoá API trong `bi_mat/`). Bản sao lưu API KHÔNG chứa tài khoản người dùng (`nguoi_dung.json`), `admin_key`, nhật ký hay mã module cài từ git (chỉ lưu ID và commit SHA).
- **Khôi phục qua API**: Gửi yêu cầu multipart tới `POST /api/khoi-phuc` (các trường: `tep`, `mat_khau`, `che_do`, `sha256`). Mặc định `che_do=kiem` chỉ xem trước khác biệt và tính hàm băm `sha256` của tệp sao lưu; phải gọi lần hai với `che_do=ap_dung` kèm `sha256` trả về để thực sự áp dụng.
- **Sao lưu volume Docker trực tiếp**: Để sao lưu toàn bộ dữ liệu (bao gồm cả tài khoản người dùng và khoá quản trị):
  ```bash
  docker run --rm -v web2api-data:/data -v $(pwd):/backup alpine tar czf /backup/web2api-data-backup.tar.gz -C /data .
  ```

### Xử lý sự cố thường gặp

1. **Cổng 3031 bị chiếm:** Đổi cổng lắng nghe của máy chủ bằng biến `WEB2API_PORT=3032` trong tệp `.env`.
2. **Lỗi 429 Too Many Requests (bị khoá cả nhà):** Khi chạy sau Cloudflare/proxy ngược, thiếu biến `WEB2API_TRUST_PROXY` khiến hệ thống coi mọi yêu cầu đến từ một IP duy nhất và khoá IP khi có người gửi sai khoá. Khai báo dải IP của proxy vào `WEB2API_TRUST_PROXY` theo hướng dẫn tại [docs/TRIEN-KHAI.md](docs/TRIEN-KHAI.md).
3. **Lỗi 401 Unauthorized / 403 Forbidden khi gọi API:** Kiểm tra header `Authorization: Bearer <khoá>`. Đảm bảo khoá khách đang ở trạng thái bật và có phạm vi quyền phù hợp với tuyến API đang gọi (ví dụ cần quyền `anh` để tạo ảnh).
4. **Đổi mật khẩu và Quên mật khẩu tài khoản admin:**
   - *Đổi mật khẩu thường*: Người dùng đã đăng nhập tự đổi mật khẩu của mình qua `POST /api/toi/mat-khau`.
   - *Quên mật khẩu admin - Cách 1*: Dùng khoá quản trị Bearer (`WEB2API_ADMIN_KEY` hoặc đọc từ `/data/admin_key`) gọi `POST /api/nguoi-dung/{id}/dat-lai-mat-khau` (tra cứu `id` qua `GET /api/nguoi-dung`). API sẽ trả về `mat_khau_moi` ngẫu nhiên.
   - *Quên mật khẩu admin - Cách 2*: Dừng container, xoá tệp `nguoi_dung.json` trong volume `/data` (sao lưu trước) rồi khởi động lại container.
     > [!WARNING]
     > Xoá `nguoi_dung.json` sẽ làm MẤT MỌI người dùng và VÔ HIỆU HÓA MỌI khoá khách có chủ. Hệ thống nhận diện chưa có admin và sinh mã thiết lập mới `/data/ma_thiet_lap` để thiết lập lại từ đầu.
   - *Xoay khoá quản trị*: Dừng container, xoá tệp `/data/admin_key` rồi khởi động lại; hệ thống sẽ tự sinh khoá quản trị mới.
5. **Module không nạp hoặc báo lỗi:** Xem log container bằng `docker compose logs web2api` hoặc mở tab **Hệ thống → Module** để xem lỗi chi tiết. Nếu module đòi hỏi gói ngoài mà container không có, hãy chuyển sang hình thức module từ xa.
6. **Cookie phiên không lưu hoặc mất cờ Secure:** Khi chạy qua HTTPS sau reverse proxy, nên đặt `WEB2API_TIN_PROXY=1` vào `.env` để web2api nhận diện giao thức HTTPS và cấp cookie có cờ `Secure` (`__Host-w2a_phien`) (nếu không, chỉ khi đã đặt `WEB2API_PUBLIC_URL` https:// và Host khớp mới tự bật `Secure`).
7. **GitHub báo hết hạn mức (Rate limit exceeded):** Tạo GitHub PAT chỉ-đọc và thêm vào biến `WEB2API_GITHUB_TOKEN`.
8. **Lỗi 502 Bad Gateway khi gọi model:** Dịch vụ AI phía sau bị ngắt kết nối hoặc nhà cung cấp chặn vùng (ví dụ Gemini tại Việt Nam báo lỗi không hỗ trợ vị trí, cần đặt `base_url` trỏ qua Cloudflare Worker proxy trong `deploy/`).

## Phát triển & đóng góp

Cần môi trường Python 3.13 (xem `.python-version`):
```bash
uv venv && uv pip install -r requirements.txt -r requirements-dev.txt
python3 -m venv .venv && .venv/bin/pip install -r requirements.txt -r requirements-dev.txt  # hoặc venv chuẩn
```

### Chạy kiểm tra chất lượng
Trước khi mở Pull Request, chạy đủ các lệnh kiểm tra:
```bash
.venv/bin/python -m pytest test -q -p no:cacheprovider    # Kiểm thử tự động (máy chủ giả lập offline)
.venv/bin/python -m bandit -r app modules -lll -q          # Quét bảo mật mã nguồn
docker build -t web2api:latest .                          # Dựng thử ảnh Docker
```
*(Kiểm thử giao diện với Chrome thật và node là tuỳ chọn; tự động bỏ qua nếu môi trường không có Chrome).*

### Bản đồ thư mục

| Thư mục / Tệp | Vai trò |
|---|---|
| `app/` | Lõi FastAPI: `main.py` (khởi động), `tuyen.py` (định tuyến API), `kham_pha.py` (khám phá module), `so_module.py` (quản lý module), `nguoi_dung.py` (tài khoản & scrypt), `khoa_khach.py` (khoá khách), `nhat_ky.py` (nhật ký chuỗi băm), `sao_luu.py` (sao lưu/khôi phục), `chuyen_tiep.py` (chuyển tiếp OpenAI dùng chung) |
| `modules/<id>/` | Các module cài sẵn: `manifest.json`, `module.py` |
| `web/` | Giao diện web tĩnh (DC-Lite): Studio, Module, AI, Bảo mật, Thiết bị, Đăng nhập, Thiết lập |
| `test/` | Bộ kiểm thử tự động pytest với toàn bộ dịch vụ giả lập offline (Google, GitHub, OpenAI) |
| `docs/` | Tài liệu kỹ thuật: `THAM-CHIEU.md`, `TRIEN-KHAI.md`, `CHUAN-MODULE.md`, `CHUAN-BAO-MAT-MODULE.md`, ảnh chụp |
| `deploy/` | Tệp triển khai proxy phụ trợ (Cloudflare Worker) |
| `dich-vu/` | Dịch vụ phụ trợ chạy cạnh web2api: `antigravity-cau-noi` (cầu nối Antigravity CLI), `trinh-duyet` (trình duyệt noVNC), `van-phong-office` (OfficeCLI), `youtube-phat` (máy phát YouTube/Zing), `rclone` (cầu nối rclone), `gpu-node` (máy GPU từ xa), `muse-web` (CLI giao việc cho agent Muse) |
| `scripts/` | Tiện ích hỗ trợ: `chup-man-hinh.sh`, `chan-lan-trinh-duyet.sh` |

### Giấy phép
Bản quyền (c) 2026 `TriTue2011`. **Giữ toàn quyền** (*All rights reserved* / Độc quyền, xem [LICENSE](LICENSE)). Mã nguồn công khai trên GitHub nhằm mục đích minh bạch.

## Đọc tiếp

- [docs/THAM-CHIEU.md](docs/THAM-CHIEU.md): Tài liệu tham chiếu kỹ thuật chi tiết toàn diện. [docs/TRIEN-KHAI.md](docs/TRIEN-KHAI.md): Hướng dẫn triển khai an toàn ra Internet (Cloudflare Tunnel, SSH, cổng mạng).
- [docs/TU-THEM-MODULE.md](docs/TU-THEM-MODULE.md): Tự thêm module từ GitHub của bạn trong 5 bước (cho người không biết lập trình). Viết module mới: [docs/CHUAN-MODULE.md](docs/CHUAN-MODULE.md) (hợp đồng, thông số kỹ thuật) và [docs/CHUAN-BAO-MAT-MODULE.md](docs/CHUAN-BAO-MAT-MODULE.md) (quy chuẩn bảo mật).
- [SECURITY.md](SECURITY.md): Chính sách bảo mật và kênh báo cáo lỗ hổng riêng tư. [CONTRIBUTING.md](CONTRIBUTING.md): Hướng dẫn đóng góp cho dự án.
