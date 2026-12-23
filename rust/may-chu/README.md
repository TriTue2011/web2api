# `web2api-may-chu` — Lõi máy chủ Rust thuần cho `web2api` (bản dùng được sớm)

`web2api-may-chu` là bản dựng nhị phân Rust thuần (không nhúng tiến trình Python) thuộc crate `may-chu`, hướng tới tiêu thụ ít RAM và độ trễ thấp, phục vụ cổng tương thích OpenAI `/v1/models` và `/v1/chat/completions` cho **Ralo**, **Home Assistant** và các ứng dụng khách chuẩn OpenAI.

> [!NOTE]
> Đây là bản dùng được sớm (MVP) cho luồng `gemini-web` trên lõi Rust thuần; giao diện quản trị đầy đủ và các module khác vẫn đang tiếp tục được chuyển dần theo lộ trình tại [docs/RUST-MAY-CHU.md](../../docs/RUST-MAY-CHU.md).

---

## 1. Dựng và kiểm thử

Chạy từ thư mục gốc của kho mã nguồn (yêu cầu Rust toolchain `>= 1.91`, edition 2024):

```bash
# Kiểm tra và chạy toàn bộ bộ test của crate may-chu
cargo test --manifest-path rust/may-chu/Cargo.toml

# Kiểm tra cảnh báo clippy (mục tiêu 0 cảnh báo)
cargo clippy --manifest-path rust/may-chu/Cargo.toml --all-targets

# Biên dịch bản release
cargo build --release --manifest-path rust/may-chu/Cargo.toml
```

Tệp nhị phân sau khi biên dịch nằm tại `rust/may-chu/target/release/web2api-may-chu`.

Ví dụ chạy nhanh cục bộ:

```bash
WEB2API_ADMIN_KEY="khoa-quan-tri-cua-ban" \
WEB2API_DATA="./data-rust" \
W2A_GEMINI_COOKIES_FILE="./secrets/gemini-cookies.json" \
./rust/may-chu/target/release/web2api-may-chu
```

---

## 2. Biến môi trường cấu hình

| Biến môi trường | Mặc định | Ý nghĩa |
|---|---|---|
| `WEB2API_ADMIN_KEY` | *(rỗng — đọc từ `<WEB2API_DATA>/admin_key`)* | Khoá xác thực Bearer cho cổng `/v1/*` và các tuyến quản trị |
| `WEB2API_BIND` | `127.0.0.1` | Địa chỉ IP lắng nghe (`0.0.0.0` nếu muốn mở ra mạng LAN) |
| `WEB2API_PORT` | `8000` | Cổng TCP lắng nghe của máy chủ HTTP |
| `WEB2API_DATA` | `/data` | Thư mục dữ liệu lưu cấu hình và kho bí mật |
| `WEB2API_WEB_DIR` | `web/` cạnh tệp chạy hoặc `/app/web` | Thư mục tài nguyên công khai của giao diện. Trỏ tới `web/` của kho khi chạy bản dựng cục bộ. |
| `W2A_GEMINI_COOKIES_FILE` | *(rỗng)* | Đường dẫn tới tệp chứa một hoặc nhiều bộ cookie `gemini.google.com` |
| `W2A_GEMINI_DUONG_TRUYEN` | `cu` | Đường truyền `gemini-web`: `cu` (luồng `batchexecute` mặc định) hoặc `moi` (luồng qua BotGuard) |
| `W2A_GEMINI_BOTGUARD_URL` | *(rỗng)* | Địa chỉ dịch vụ phụ BotGuard (chỉ dùng khi bật đường truyền `moi`) |
| `W2A_GEMINI_BOTGUARD_KEY` | *(rỗng)* | Khoá Bearer xác thực khi lõi gọi tới dịch vụ phụ BotGuard |
| `W2A_GEMINI_BASE_URL` | `https://gemini.google.com` | **Chỉ dùng cho kiểm thử** với máy chủ giả; để trống ở môi trường chạy thật |
| `WEB2API_GEMINI_LAM_MOI_GIAY` | `600` | Chu kỳ vòng nền Tầng 0 giữ cookie sống và xoay `__Secure-1PSIDTS` (`0` = tắt vòng nền) |
| `WEB2API_MAY_DANG_NHAP_URL` | *(từ `modules.json` / `bi_mat/may-dang-nhap.json` hoặc `http://web2api-may-dang-nhap:8010`)* | Địa chỉ HTTP dịch vụ `dich-vu/may-dang-nhap` (chấp nhận bí danh `W2A_MAY_DANG_NHAP_URL`) |
| `WEB2API_MAY_DANG_NHAP_KEY` | *(từ `bi_mat/may-dang-nhap.json`)* | Khoá Bearer riêng của dịch vụ máy đăng nhập (chấp nhận bí danh `W2A_MAY_DANG_NHAP_KEY`; không bao giờ dùng `WEB2API_ADMIN_KEY`) |
| `WEB2API_GEMINI_DANG_NHAP_TOI_DA_GIO` | `3` | Giới hạn số lượt đăng nhập lại tự động mỗi giờ cho mỗi tài khoản (`0` = tắt) |
| `WEB2API_GEMINI_DANG_NHAP_CHO_GIAY` | `180` | Thời gian chờ tối đa cho một lượt đăng nhập lại qua dịch vụ máy đăng nhập |
| `WEB2API_GEMINI_DANG_NHAP_POLL_MS` | `1000` | Chu kỳ hỏi tiến độ `/onboard-status` (mili giây, giới hạn `10..=30000`) |

---

## 3. Tạo tệp cookie (`chmod 600`)

Lấy NGUYÊN giá trị header `Cookie` của một request đã đăng nhập tới `gemini.google.com` (cửa sổ ẩn danh → đăng nhập → DevTools `F12` → **Network** → tải lại → chọn một request → **Request Headers** → `Cookie`), gồm mọi cookie của request đó. Chỉ `__Secure-1PSID` và `__Secure-1PSIDTS` (từ Application → Cookies) là không đủ vì Google đòi đủ bộ. Chép xong đóng ngay cửa sổ ẩn danh, vì để mở thì Google xoay `__Secure-1PSIDTS` làm chuỗi hết hiệu lực. (Theo luuquangvu/Gemini-FastAPI.)

Máy chủ hỗ trợ **3 định dạng** cho tệp `W2A_GEMINI_COOKIES_FILE`:

1. **Mảng JSON các chuỗi cookie** (mỗi phần tử một tài khoản để xoay vòng):
   ```json
   [
     "__Secure-1PSID=...; __Secure-1PSIDTS=...",
     "__Secure-1PSID=...; __Secure-1PSIDTS=..."
   ]
   ```
2. **Đối tượng JSON có trường `"cookies"`**:
   ```json
   {
     "cookies": [
       "__Secure-1PSID=...; __Secure-1PSIDTS=..."
     ]
   }
   ```
3. **Văn bản thuần từng dòng** (mỗi dòng một chuỗi `k1=v1; k2=v2`, bỏ qua dòng trống và dòng `# ...`).

Luôn khoá quyền đọc/ghi tệp chỉ dành cho chủ sở hữu trước khi chạy:

```bash
mkdir -p ./secrets && chmod 700 ./secrets
cat <<'EOF' > ./secrets/gemini-cookies.json
[
  "__Secure-1PSID=GIA_TRI_PSID; __Secure-1PSIDTS=GIA_TRI_PSIDTS"
]
EOF
chmod 600 ./secrets/gemini-cookies.json
```

> [!CAUTION]
> **Bảo mật cookie:** Không dán cookie vào biến môi trường dòng lệnh công khai, không đưa vào Git. Lõi Rust **không bao giờ** ghi giá trị cookie hay nội dung đáp án thô của Google vào nhật ký hoặc thông báo lỗi HTTP.

---

## 4. Khôi phục phiên nhiều tầng (Tầng 0 / a / b / c)

- **Tầng 0 (làm mới nền):** vòng nền định kỳ gọi `GET /` (đường truyền `cu`) hoặc `GET /app` (đường truyền `moi`) để xoay `__Secure-1PSIDTS`, rồi ghi bền nguyên tử (ghi tệp tạm + đổi tên) vào `<WEB2API_DATA>/bi_mat/gemini-web/cookies_ben.json` với quyền `0600` (từ chối ghi bản rõ nếu bật `WEB2API_BAT_BUOC_MA_HOA=1` khi chưa có crate `aes-gcm`; lúc đọc vẫn hỗ trợ giải mã W2A1 khi có `BoGiaiMaKhoa`). Khi khởi động, máy chủ ưu tiên bản bền nếu mới hơn tệp cookie gốc (tệp gốc có thể đặt chỉ-đọc `0400`).
- **Tầng a (làm mới ngay):** khi gặp lỗi xác thực (`401`/`403` do cookie), hệ thống làm mới ngay 1 lần rồi thử lại trước khi báo lỗi hoặc đổi tài khoản.
- **Tầng b (đăng nhập lại tự động):** khi làm mới hỏng, máy chủ kích hoạt tác vụ nền gọi dịch vụ `dich-vu/may-dang-nhap` (`/v1/gemini-web/onboard`, `/onboard-status`, `/cookies`) bằng tài khoản lưu trong `<WEB2API_DATA>/bi_mat/_tai_khoan_da_luu.json` (tôn trọng công tắc `_tu_dang_nhap_lai.json`), có chống chạy chồng, giới hạn số lượt mỗi giờ, dừng ở trạng thái `can_nguoi` khi gặp CAPTCHA/2FA, và ghi nhật ký kênh `gemini_web` không lộ bí mật.
- **Tầng c (chuyển tài khoản):** khi cấu hình nhiều tài khoản, hệ thống chuyển sang tài khoản khoẻ kế tiếp **trước byte đầu tiên của stream** và đánh dấu tài khoản hỏng có thời hạn; nếu tất cả tài khoản đều lỗi thì trả nguyên lỗi.

**Xem trạng thái sức khoẻ** (yêu cầu khoá quản trị, không lộ cookie):

- `GET /api/modules/gemini-web/suc-khoe`
- `GET /health?chi_tiet=1`

*(Đường `GET /health` không kèm `chi_tiet` vẫn mở không cần xác thực và chỉ trả `ok` cùng `phien_ban`.)*

---

## 5. Kiểm tra nhanh bằng `curl`

Đặt biến tạm cho phiên shell kiểm thử:

```bash
export W2A_URL="http://127.0.0.1:8000"
export W2A_KEY="khoa-quan-tri-cua-ban"
```

### Kiểm tra sức khoẻ (`/healthz`)

```bash
curl -s "$W2A_URL/healthz"
```

### Liệt kê model (`/v1/models`)

```bash
curl -s \
  -H "Authorization: Bearer $W2A_KEY" \
  "$W2A_URL/v1/models"
```

### Chat không stream (`POST /v1/chat/completions`)

```bash
curl -s \
  -H "Authorization: Bearer $W2A_KEY" \
  -H "Content-Type: application/json" \
  -d '{
    "model": "gemini-web/3.5-flash",
    "messages": [
      {"role": "user", "content": "Xin chào, hãy trả lời ngắn gọn bằng tiếng Việt."}
    ]
  }' \
  "$W2A_URL/v1/chat/completions"
```

### Chat stream SSE (`POST /v1/chat/completions` với `"stream": true`)

```bash
curl -sN \
  -H "Authorization: Bearer $W2A_KEY" \
  -H "Content-Type: application/json" \
  -d '{
    "model": "gemini-web/3.5-flash",
    "stream": true,
    "messages": [
      {"role": "user", "content": "Đếm từ 1 đến 5."}
    ]
  }' \
  "$W2A_URL/v1/chat/completions"
```

---

## 6. Kết nối Ralo và Home Assistant

Khi máy chủ chạy trong mạng nội bộ (cần đặt `WEB2API_BIND=0.0.0.0` hoặc đặt sau reverse proxy LAN):

- **Endpoint gốc (`base_url`):** `http://<may-chu>:<cong>/v1` (ví dụ `http://192.168.1.50:8000/v1`)
- **API Key:** giá trị `WEB2API_ADMIN_KEY` (hoặc khoá khách `w2a_...` có phạm vi `chat`)
- **Model đề xuất:** `gemini-web/3.5-flash` (phản hồi nhanh cho tác vụ trợ lý) hoặc `gemini-web/3.1-pro`

### Cấu hình cho Ralo

Trỏ cấu hình nhà cung cấp tương thích OpenAI của **Ralo** về:

- `base_url`: `http://<may-chu>:8000/v1`
- `api_key`: `<khoa-web2api>`
- `model`: `gemini-web/3.5-flash`

### Cấu hình cho Home Assistant (OpenAI Conversation / Assist)

1. Mở **Settings → Devices & Services → Add Integration** → chọn tích hợp tương thích OpenAI (ví dụ *Extended OpenAI Conversation* hoặc *OpenAI Conversation* có hỗ trợ tuỳ biến Base URL).
2. Điền **Base URL**: `http://<may-chu>:8000/v1`
3. Điền **API Key**: `<khoa-web2api>`
4. Chọn **Model**: `gemini-web/3.5-flash`, sau đó gán tác nhân hội thoại vừa tạo vào **Assist** (**Settings → Voice assistants**).

---

## 7. Giới hạn hiện tại

- Giao diện được phục vụ trực tiếp từ `WEB2API_WEB_DIR`, gồm các tuyến xác thực web `/api/thiet-lap`, `/api/dang-nhap*`, `/api/dang-xuat`, `/api/toi/*` (kể cả tạo/xem/thu hồi khoá khách và 2FA), `/api/nguoi-dung*` và `/api/bao-mat/*`. Các API quản trị ngoài phạm vi này vẫn trả `501 not_yet_ported` sau xác thực; giao diện bỏ qua dữ liệu chưa có khi khởi tạo trang.
- **Chưa kiểm thử mạng thật với Google trong hộp cát:** môi trường dựng/kiểm thử không có kết nối ra ngoài, nên luồng `gemini-web` mới được xác minh bằng máy chủ giả cục bộ; giao thức web của Google không chính thức và có thể thay đổi bất cứ lúc nào.
- **Đường truyền `moi` cần dịch vụ phụ BotGuard:** luồng mặc định `W2A_GEMINI_DUONG_TRUYEN=cu` gọi trực tiếp `batchexecute`; nếu chuyển sang `moi`, cần triển khai thêm dịch vụ phụ BotGuard chạy Chrome/Node riêng và khai báo `W2A_GEMINI_BOTGUARD_URL` cùng `W2A_GEMINI_BOTGUARD_KEY`. Lưu ý: lõi Rust áp kiểm tra chống SSRF cho `W2A_GEMINI_BOTGUARD_URL`, nên nếu chạy dịch vụ phụ trên `127.0.0.1` cùng máy khi thử nghiệm thì cần đặt `WEB2API_TEST_CHO_PHEP_LOOPBACK=1` (khuyến nghị đặt trên mạng nội bộ Docker/LAN ở môi trường thật).
- **Cơ chế stream hiện tại:** khi phát SSE, máy chủ gom đủ và lọc sạch khung đáp án (đặc biệt khi dùng `tools` hoặc cần phát khung OpenAI SSE hợp lệ) rồi trả về cho client thay vì xả nguyên văn cú pháp thô của Google.
