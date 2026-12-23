# Dịch vụ Đăng nhập (may-dang-nhap) cho web2api

Dịch vụ độc lập chạy trong container Docker riêng biệt, cung cấp API tự động hoá các bước đăng nhập hợp lệ của chính chủ tài khoản (Google, OpenAI, Claude, Gemini, Grok, Codex...) được port từ thành phần `captcha-solver` của kho `chatgpt2api`; gặp CAPTCHA/thử thách thì dừng ở trạng thái cần người (`need_captcha` / `can_nguoi`) và hướng dẫn mở noVNC, không giải CAPTCHA.

Lõi `web2api` giao tiếp với dịch vụ này qua giao thức HTTP nội bộ.

---

## 1. Mục đích và Vị trí trong kiến trúc

- **Mục đích**: Tách biệt hoàn toàn các tác vụ nặng và tiềm ẩn rủi ro (chạy Chromium/Patchright/Playwright, điều khiển màn hình ảo Xvfb) ra khỏi container chính của `web2api`.
- **Ranh giới an toàn**: Dịch vụ chạy trong container riêng, không phân quyền root (chạy dưới user `appuser` uid 1000:1000), tệp mã nguồn thuộc sở hữu `root` chỉ-đọc (`/app` 0755), container chạy ở chế độ chỉ đọc (`read_only: true`), không mở cổng công khai ra ngoài Internet.
- **Cổng mạng**:
  - `8010`: Cổng FastAPI HTTP API nội bộ (chỉ phục vụ các container cùng mạng Docker riêng hoặc bind `127.0.0.1`).
  - `6080`: Cổng noVNC giao diện web — noVNC mặc định tắt; khi bật, web2api tới được qua mạng Docker nội bộ bằng proxy `/novnc` của lõi (đường `POST /api/trinh-duyet/{module}/xem`, có step-up, vé một lần 60 giây) rồi người xem nhập mật khẩu VNC một lần ở hộp nhập của noVNC. Không còn phải dùng SSH tunnel để xem từ web2api.

---

## 2. Hướng dẫn triển khai độc lập

### 2.1. Biến thể ảnh và Đối số dựng (Build Arguments)

Ảnh Docker dựng từ `python:3.13-slim` (Python 3.13) hỗ trợ các build-args:
- `BIEN_THE`:
  - `firefox` (mặc định): Chỉ hỗ trợ Firefox (`playwright install --with-deps firefox`), bỏ qua gói Chromium Debian. Cần gói `cryptography` để chạy két khoá mật khẩu.
  - `ca-hai`: Hỗ trợ cả hai trình duyệt: Chromium (gói `chromium` của Debian) và Firefox (`playwright install --with-deps firefox`). Chỉ sử dụng khi người dùng chủ động bật.
  - `chromium`: Chỉ hỗ trợ Chromium (gói `chromium` của Debian), bỏ qua bước cài đặt Firefox.
- `CAI_PHONG_CJK`: `1` (mặc định) hoặc `0` (bật/tắt gói phông `fonts-noto-cjk`).

### 2.2. Khởi chạy bằng Docker Compose (Khuyến nghị)

Trong thư mục `dich-vu/may-dang-nhap/`:

```bash
docker compose up -d --build
```

Tệp `docker-compose.yml` đã được cấu hình chuẩn:
- Mạng nội bộ riêng biệt `web2api-may-dang-nhap`.
- Tách biệt hai volume riêng:
  - `may-dang-nhap-data` gắn vào `/data` (lưu trữ hồ sơ trình duyệt, `accounts.db`).
  - `may-dang-nhap-khoa` gắn vào `/khoa` (lưu trữ `khoa-dich-vu`, `vault.key`, `mat-khau-vnc` với quyền 0700).
- Chế độ chỉ đọc: `read_only: true` kèm các gắn tạm `tmpfs`:
  - `/tmp:size=256m,mode=1777,uid=1000,gid=1000`
  - `/run:size=64m,mode=0755,uid=1000,gid=1000`
  - `/home/appuser:size=256m,mode=0700,uid=1000,gid=1000` (đảm bảo Chromium/Firefox ghi cache cấu hình mà không báo lỗi quyền).
- Đường dẫn trình duyệt cố định ngoài `/root`:
  - `PLAYWRIGHT_BROWSERS_PATH=/opt/ms-playwright` (thuộc root, 0755, người dùng không root đọc trực tiếp nhị phân đã cài sẵn lúc dựng).
- Giới hạn an ninh nghiêm ngặt: `cap_drop: [ALL]`, `no-new-privileges: true`, `pids_limit: 2048`, `mem_limit: 2g`, `shm_size: 1gb`.
- Không công bố cổng trực tiếp ra ngoài (`expose: ["8010"]`). noVNC (6080) không publish ra máy chủ/Internet; websockify nghe 0.0.0.0:6080 chỉ để các container cùng mạng Docker nội bộ tới được (xem supervisord-novnc.conf).

### 2.3. Khởi chạy bằng lệnh Docker trực tiếp

```bash
# 1. Dựng ảnh. Mặc định BIEN_THE=firefox: ảnh chỉ chứa Firefox + playwright CHÍNH GỐC.
#    NV206 đã sửa tận gốc lỗi "firefox không thao tác được trên trang": patchright chỉ vá
#    cho Chromium (CDP) nên driver của nó hỏng mọi thao tác trang trên Firefox (đo
#    21/10/2026: set_content/evaluate/click đều lỗi); playwright chính gốc + Firefox đã đo:
#    goto/evaluate/click/đọc cookie đều đạt.
#    entrypoint tự đặt CAPTCHA_SOLVER_BROWSER theo BIEN_THE đã dựng (firefox/chromium);
#    có thể ghi đè bằng biến môi trường. Cấu hình trình duyệt không dùng được → dịch vụ
#    TỪ CHỐI khởi động với lỗi tiếng Việt rõ ràng (fail-fast NV206).
docker build -t web2api-may-dang-nhap:latest .
# Muốn biến thể chromium (apt chromium):
# docker build -t web2api-may-dang-nhap:latest --build-arg BIEN_THE=chromium .

# 2. Chạy container với quyền hạn tối thiểu và mạng riêng
docker run -d \
  --name web2api-may-dang-nhap \
  -v may-dang-nhap-data:/data \
  -v may-dang-nhap-khoa:/khoa \
  --read-only \
  --tmpfs /tmp:size=256m,mode=1777,uid=1000,gid=1000 \
  --tmpfs /run:size=64m,mode=0755,uid=1000,gid=1000 \
  --tmpfs /home/appuser:size=256m,mode=0700,uid=1000,gid=1000 \
  --cap-drop ALL \
  --security-opt no-new-privileges:true \
  --pids-limit 2048 \
  --memory 2g \
  --shm-size 1g \
  web2api-may-dang-nhap:latest
```

> [!WARNING]
> **Lưu ý sống còn về Volume `/khoa`**: Mất volume `/khoa` = mất khả năng đọc mật khẩu đã lưu; bắt buộc phải sao lưu `/khoa` cẩn thận (giữ riêng quyền 0700).

### 2.4. Kiểm tra trình duyệt chạy thật trong container (NV206)

Test `test_c2a_trinh_duyet_that.py` mở hồ sơ bền qua `src.browser_pool.pool.page(...)`,
phục vụ một trang tĩnh từ máy chủ cục bộ 127.0.0.1 rồi `goto` + `evaluate` + `click` +
đọc cookie — trình duyệt THẬT, không giả; gồm test «cấu hình không dùng được → dịch vụ
từ chối khởi động». Test tự skip có lý do rõ khi môi trường không có trình duyệt.
Ảnh dịch vụ KHÔNG có `pytest` (chỉ gói chạy dịch vụ). Chạy bằng container tạm từ chính ảnh đó
(không đụng container đang chạy; cài `pytest` vào thư mục tạm của container, mất khi thoát):

```bash
cd dich-vu/may-dang-nhap
docker run --rm --entrypoint sh --shm-size 1g --cap-drop ALL --security-opt no-new-privileges \
  --memory 2g --tmpfs /tmp:size=512m,mode=1777,uid=1000,gid=1000 \
  --tmpfs /home/appuser:size=256m,mode=0700,uid=1000,gid=1000 \
  -e CAPTCHA_SOLVER_DATA_DIR=/data -e CAPTCHA_SOLVER_KEY_DIR=/khoa \
  -v "$PWD":/t:ro -w /app web2api-may-dang-nhap:latest -c \
  'pip install -q --target /tmp/pt pytest; PYTHONPATH=/tmp/pt:/app python -m pytest /t/test_c2a_trinh_duyet_that.py -v'
```

Hoặc chạy qua pytest trên máy đã cài trình duyệt:

```bash
python -m pytest test_c2a_trinh_duyet_that.py -v
```

Mẫu kết quả thật (NV206, playwright chính gốc 1.63.0 + Firefox): test trình duyệt thật
`1 passed in 14.44s` — goto 1.2s, evaluate 0.04s («Xin chao»), click 0.47s («DA-NHAN»),
đọc cookie `phien_do` đạt.

---

## 3. Quản lý khoá xác thực, Mật khẩu VNC & Két mật khẩu

### 3.1. Khoá API dịch vụ (`CAPTCHA_SOLVER_API_KEY`) & Kiểm tra lúc khởi động (Fail-fast)

Mọi yêu cầu gọi tới API (ngoại trừ `GET /health`) đều bắt buộc phải có tiêu đề xác thực:
`Authorization: Bearer <khoá_dich_vu>`

- **Kiểm tra lúc khởi động (Fail-fast)**: Trong `lifespan` của FastAPI (trước khi khởi động browser pool), dịch vụ gọi `lay_khoa_dich_vu()` một lần:
  - Nếu khai báo biến `CAPTCHA_SOLVER_API_KEY`: Bắt buộc phải có độ dài tối thiểu 24 ký tự, có ít nhất 10 ký tự khác nhau và không được là giá trị mặc định `"change-me"`. Nếu sai khuôn, dịch vụ dừng ngay lập tức khi khởi động với ngoại lệ `RuntimeError` (thông báo tiếng Việt không chứa giá trị khoá).
  - Nếu không khai báo biến: Dịch vụ tự động sinh khoá ngẫu nhiên an toàn bằng `secrets.token_urlsafe(32)` và ghi sẵn vào `/khoa/khoa-dich-vu` với quyền `0600` theo cơ chế nguyên tử (tệp tạm rồi `os.replace`). Người dùng có thể đọc ngay sau khi container lên:
    ```bash
    docker exec web2api-may-dang-nhap cat /khoa/khoa-dich-vu
    ```
- **So sánh chống timing attack**: So sánh khoá bằng `hmac.compare_digest`.
- **Bảo mật log**: Tuyệt đối không in giá trị khoá API ra stdout/stderr hay nhật ký hệ thống.

### 3.2. Mật khẩu VNC cho màn hình ảo (noVNC)

- **Đặt mật khẩu.** Quản trị viên mở «Bảo mật & người dùng», đặt 1–8 ký tự ASCII in được, không có khoảng trắng. VNC chỉ dùng tối đa 8 ký tự. Lõi nhận `PUT /api/trinh-duyet/mat-khau-vnc` (step-up, giới hạn tần suất) và chuyển tới `PUT /v1/novnc/mat-khau` bằng khoá dịch vụ thuộc nhóm `dang_nhap`. Dịch vụ lưu `/khoa/mat-khau-vnc` và tệp đánh dấu `/khoa/mat-khau-vnc-chu-dat` với quyền `0600`, rồi thử nạp lại x11vnc. Nếu chưa nạp lại được, mật khẩu có hiệu lực khi x11vnc khởi động lại. Entrypoint không sinh mật khẩu và không đọc mật khẩu từ biến môi trường. Chỉ thao tác đặt qua giao diện mới ghi mật khẩu. Tệp cũ được giữ nguyên cho tới khi thao tác này ghi đè.
- **Xem lại mật khẩu.** Nút «Hiện» gọi `POST /api/trinh-duyet/mat-khau-vnc/hien` với phiên web quản trị và bằng chứng trong chính lời gọi. Dùng mật khẩu quản trị khi chưa bật xác thực hai bước, hoặc mã 2FA hay mã khôi phục khi đã bật. Sau khi xác minh, lõi gọi `GET /v1/novnc/mat-khau` bằng khoá dịch vụ thuộc nhóm `dang_nhap`. Dịch vụ trả `400` nếu chưa đặt qua giao diện. Đường trạng thái `GET /v1/novnc/mat-khau/trang-thai` chỉ cho biết đã đặt hay chưa. Giá trị mật khẩu được giữ ngoài nhật ký và chỉ trả qua đường hiển thị tương ứng của lõi và dịch vụ.
- **Bật màn hình xem.** noVNC mặc định tắt. Công tắc trong «Bảo mật & người dùng» gọi `POST /api/trinh-duyet/man-hinh/bat-tat` (quản trị, step-up), qua module tới `PUT /v1/novnc/bat-tat`. Dịch vụ từ chối bật khi chưa đặt mật khẩu. Khi bật, websockify nghe `0.0.0.0:6080` trên mạng Docker nội bộ để web2api chuyển tiếp qua proxy `/novnc`. x11vnc chỉ nghe loopback `127.0.0.1:5900` trong container và yêu cầu người xem nhập mật khẩu đã đặt. Tắt màn hình vẫn giữ mật khẩu.
  Khi cấp vé qua `POST /api/trinh-duyet/{module}/xem`, lõi trả `400` nếu module trả kết quả thành công (`ok`) và `da_dat` là `False`. Nếu module thiếu phương thức trạng thái hoặc hỏi trạng thái bị lỗi, lõi tiếp tục luồng cũ với xác thực, kiểm tra đích chống SSRF và yêu cầu nhập mật khẩu VNC khi kết nối.
- **Trạng thái qua khởi động lại.** Dịch vụ lưu trạng thái công tắc vào `/khoa/novnc-bat` (`0600`). Entrypoint ưu tiên cờ này, dùng `CAPTCHA_SOLVER_BAT_NOVNC` khi chưa có cờ. Dịch vụ khởi động lại chương trình xem nếu cờ lưu là bật. `GET /api/trinh-duyet/man-hinh/trang-thai` ở lõi và `GET /v1/novnc/trang-thai` ở dịch vụ trả các cờ trạng thái, gồm trạng thái đã lưu và hai tiến trình có đang chạy hay không.

### 3.3. Két mật khẩu tài khoản (`vault.key`)

- Cơ sở dữ liệu SQLite tại `/data/accounts.db` lưu trữ thông tin tài khoản được mã hoá AES-256-GCM cho cả trường mật khẩu (`password`) và hạt giống TOTP (`totp_secret`) với tiền tố `v1:`.
- Dữ liệu xác thực bổ sung (AAD) được gắn chặt với `email` và tên trường để chống giả mạo hoặc tráo đổi ciphertext giữa các tài khoản.
- Khoá mã hoá két: Đọc từ biến môi trường `VAULT_MASTER_KEY`. Nếu chưa cấu hình, dịch vụ tự sinh khoá 32 byte mã hoá Base64 lưu tại `/khoa/vault.key` với quyền `0600` theo cơ chế nguyên tử (tệp tạm rồi `os.replace`). Nếu tệp rỗng hoặc sai chuẩn, ném lỗi `RuntimeError` tiếng Việt dừng dịch vụ để bảo vệ dữ liệu.
- Mặc định biến `VAULT_REQUIRE_ENCRYPTION=1` được bật trong Docker Compose để đảm bảo mọi bản ghi mới đều bắt buộc mã hoá.

### 3.4. Tách biệt Volume và Quy trình Sao lưu An toàn

- **Tách volume**: Thư mục `/khoa` (chứa các tệp nhạy cảm `khoa-dich-vu`, `vault.key`, `mat-khau-vnc`) được gắn vào volume riêng `web2api_may_dang_nhap_khoa` với quyền `0700`, hoàn toàn tách biệt khỏi volume dữ liệu `/data` (`web2api_may_dang_nhap_du_lieu`).
- **Sao lưu**: Quản trị viên có thể sao lưu volume dữ liệu `/data` (chứa hồ sơ duyệt web và `accounts.db` đã mã hoá) mà không vô tình kéo theo các tệp khoá giải mã trong `/khoa`. Volume `/khoa` cần được bảo vệ với mức độ an ninh cao nhất của máy chủ.

---

## 4. Công tắc tính năng (`CAPTCHA_SOLVER_TINH_NANG_BAT`)

Để thu hẹp bề mặt tấn công, dịch vụ áp dụng nguyên tắc đóng mặc định: chỉ nhóm `dang_nhap` được kích hoạt theo mặc định. Các nhóm tính năng khác chỉ hoạt động khi được khai báo tường minh qua biến môi trường `CAPTCHA_SOLVER_TINH_NANG_BAT` (phân tách bằng dấu phẩy).

Khi một endpoint thuộc nhóm tính năng chưa bật được gọi, dịch vụ sẽ trả về mã lỗi HTTP `403 Forbidden` với cấu trúc JSON:
```json
{
  "detail": "Tính năng '<tên_nhóm>' đang tắt trên máy chủ.",
  "ma_loi": "tinh_nang_tat"
}
```

Các nhóm tính năng hợp lệ:
- `dang_nhap` (BẬT mặc định): Tự động hoá đăng nhập các nhà cung cấp, quản lý profile và lưu trữ danh sách tài khoản cơ bản.
- `lo_bi_mat` (TẮT mặc định): Các tuyến đường tiết lộ hoặc tiếp nhận bí mật ra/vào API (`GET /v1/accounts/saved/{email}/reveal`, `GET /v1/accounts/saved/{email}/totp`, `PUT /v1/accounts/saved/{email}/totp`). Luồng tự động đăng nhập lại chạy nội bộ nên không cần mở nhóm này.
- `luong_anh` (TẮT mặc định): Luồng tạo ảnh/video Google Flow.
- `facebook` (TẮT mặc định): Tác vụ đăng bài nhóm Facebook.
- `tu_dang_ky` (TẮT mặc định): Luồng tự động đăng ký tài khoản (Codex, multi-onboard).
- `chay_tuy_y` (TẮT mặc định): Chạy mã điều khiển trình duyệt tuỳ ý (`POST /v1/browser/run`).
- `ai_qua_trinh_duyet` (TẮT mặc định): Sử dụng AI trực tiếp qua phiên web trình duyệt (Gemini Web, ChatGPT Web).
- `day_token_ngoai` (TẮT mặc định): Đẩy token làm mới sang dịch vụ ngoài.

---

## 5. Nguồn gốc mã nguồn

Mã nguồn trong thư mục `src/` được chép nguyên văn từ:
- **Kho**: `TriTue2011/chatgpt2api`
- **Commit**: `d879b034fa21`
- **Đường dẫn gốc**: `captcha-solver/src/`

**Mục đích**: Tự động hoá các bước đăng nhập hợp lệ của chính chủ tài khoản và dừng ở trạng thái cần người + noVNC khi gặp thử thách.

---

## 5. Tận dụng từ c2a (Danh sách tệp đã chép từ TriTue2011/chatgpt2api@d879b03)

Mã nguồn được kế thừa nguyên văn từ thành phần `captcha-solver` của kho `TriTue2011/chatgpt2api` tại commit `d879b034fa21` (đã lọc dữ liệu nhà, thay bằng ví dụ). Bảng dưới đây đối chiếu trạng thái băm so với `nguon-c2a/BANG-BAM-GOC.txt`:

| STT | Đường dẫn tệp c2a | Commit gốc | Tình trạng băm | Chi tiết chỉnh sửa `# W2A:` (nếu có) |
|:---:|---|:---:|:---:|---|
| 1 | `captcha-solver/src/__init__.py` | `d879b03` | Giữ nguyên băm | Không sửa đổi |
| 2 | `captcha-solver/src/accounts_db.py` | `d879b03` | Chỉnh `# W2A:` | `chmod 0600` rõ ràng cho `accounts.db` khi tạo/mở kết nối `_conn()` |
| 3 | `captcha-solver/src/auto_login.py` | `d879b03` | Chỉnh `# W2A:` | Bỏ hẳn gọi tự bấm/giải reCAPTCHA; gặp thử thách dừng `need_captcha` để người thao tác trên noVNC |
| 4 | `captcha-solver/src/browser_pool.py` | `d879b03` | Chỉnh `# W2A:` | Firefox dùng playwright chính gốc (NV206); gỡ toàn bộ nhánh trình duyệt né bot và script giả vân tay |
| 5 | `captcha-solver/src/chatgpt_login.py` | `d879b03` | Chỉnh `# W2A:` | Chỉ kiểm tra thụ động thử thách để dừng `can_nguoi` + noVNC |
| 6 | `captcha-solver/src/claude_web_login.py` | `d879b03` | Chỉnh `# W2A:` | Chỉ kiểm tra thụ động thử thách để dừng `can_nguoi` + noVNC |
| 7 | `captcha-solver/src/codex_google_onboard.py` | `d879b03` | Chỉnh `# W2A:` | Chỉ kiểm tra thụ động thử thách để dừng `can_nguoi` + noVNC |
| 8 | `captcha-solver/src/gemini_web_login.py` | `d879b03` | Chỉnh `# W2A:` | Bỏ ký tự BOM `\ufeff` ở đầu tệp tránh SyntaxError trên Python 3.13; chỉ kiểm tra thụ động thử thách |
| 9 | `captcha-solver/src/github_codex_onboard.py` | `d879b03` | Giữ nguyên băm | Không sửa đổi |
| 10 | `captcha-solver/src/grok_web_login.py` | `d879b03` | Chỉnh `# W2A:` | Gửi email, mật khẩu bằng nút của chính ô vừa điền (`nut_gui.py`) |
| 11 | `captcha-solver/src/main.py` | `d879b03` | Chỉnh `# W2A:` | Xác thực Bearer `hmac.compare_digest`; kiểm tra fail-fast; kiểm soát nhóm tính năng `can_tinh_nang`; `GET /health` khai danh tính `may-dang-nhap` và cảnh báo thiếu khoá; dùng `_PROFILE_SLUG` + `resolve()` trong `api_delete_profile`; gỡ các route giải CAPTCHA |
| 12 | `captcha-solver/src/openai_native_login.py` | `d879b03` | Chỉnh `# W2A:` | Gửi bằng nút của chính ô vừa điền (trước đó bấm nhầm «Tiếp tục với Google»); nhận bước mã gửi về email |
| 13 | `captcha-solver/src/settings.py` | `d879b03` | Chỉnh `# W2A:` | Bỏ khoá mặc định `change-me`; tách `key_dir` ra `/khoa`; thêm công tắc `tinh_nang_bat` và `bat_novnc`; gỡ nhóm `giai_captcha` cũ |
| 14 | `captcha-solver/src/solvers/__init__.py` | `d879b03` | Giữ nguyên băm | Không sửa đổi |
| 15 | `captcha-solver/src/solvers/browser_run.py` | `d879b03` | Giữ nguyên băm | Không sửa đổi |
| 16 | `captcha-solver/src/solvers/chatgpt_web.py` | `d879b03` | Chỉnh `# W2A:` | Cập nhật chú thích bỏ tham chiếu trình duyệt né bot |
| 17 | `captcha-solver/src/solvers/facebook_group.py` | `d879b03` | Giữ nguyên băm | Không sửa đổi |
| 18 | `captcha-solver/src/solvers/flow_google.py` | `d879b03` | Chỉnh `# W2A:` | Gỡ `_humanize` và đoạn tẩy cookie/storage reCAPTCHA né phát hiện bot |
| 19 | `captcha-solver/src/solvers/flow_rest.py` | `d879b03` | Giữ nguyên băm | Không sửa đổi |
| 20 | `captcha-solver/src/solvers/flow_rpc.py` | `d879b03` | Giữ nguyên băm | Không sửa đổi |
| 21 | `captcha-solver/src/solvers/gemini_web.py` | `d879b03` | Giữ nguyên băm | Không sửa đổi |
| 22 | `captcha-solver/src/solvers/model_tracker.py` | `d879b03` | Giữ nguyên băm | Không sửa đổi |
| 23 | `captcha-solver/src/solvers/turnstile.py` | `d879b03` | Chỉnh `# W2A:` | Chỉ giữ nhận diện thụ động `is_challenge_showing`; gỡ tự bấm ô và gọi dịch vụ giải bên thứ ba |
| 24 | `captcha-solver/src/vault.py` | `d879b03` | Chỉnh `# W2A:` | Khoá chính lưu tại `key_dir` `/khoa`; fail-fast khi tệp rỗng/hỏng; kiểm tra có sẵn bản ghi `v1:` thì KHÔNG sinh khoá mới và ném `VaultChuaSanSang`; tạo khoá lần đầu bằng `O_EXCL`/`os.link` |
| 25 | `captcha-solver/src/workspaces.py` | `d879b03` | Chỉnh `# W2A:` | Gắn dependency kiểm tra tính năng `can_tinh_nang` bảo vệ các tuyến `/v1/workspaces`; vô hiệu hoá tự bấm ô CAPTCHA; chặn SSRF/`file://` |

---

## 6. Danh sách chỉnh sửa chi tiết so với c2a (Đánh dấu `# W2A:`)

Tất cả các điểm điều chỉnh tối thiểu nhằm thích ứng với kiến trúc `web2api` đều được gắn chú thích `# W2A:`:

1. **`src/settings.py`**:
   - Bỏ giá trị mặc định `"change-me"` cho khoá API để ngăn chặn rủi ro lộ bí mật.
   - Bổ sung thư mục khoá riêng biệt `key_dir` (`/khoa`, nạp từ `CAPTCHA_SOLVER_KEY_DIR`).
   - Bổ sung hàm `lay_khoa_dich_vu()` tự sinh khoá an toàn tại `<key_dir>/khoa-dich-vu` (quyền 0600) theo cơ chế ghi nguyên tử; ném `RuntimeError` tiếng Việt khi tệp rỗng hoặc sai chuẩn, không tự ý ghi đè.
   - Thêm công tắc cấu hình tính năng `tinh_nang_bat` (mặc định chỉ bật `dang_nhap`, `lo_bi_mat` tắt).
   - Thêm công tắc `bat_novnc: bool = False` (mặc định tắt noVNC).
2. **`src/vault.py`**:
   - Bổ sung cơ chế tự sinh khoá mã hoá `vault.key` quyền `0600` trong `key_dir` (thay vì `data_dir`) theo cơ chế ghi nguyên tử (tệp tạm rồi `os.link`/`os.replace` dùng `O_EXCL`).
   - Cơ chế đọc khoá: nếu tệp `vault.key` rỗng hoặc sai chuẩn, ném `RuntimeError` tiếng Việt dừng dịch vụ để bảo vệ dữ liệu đã mã hoá, không ghi đè khoá mới.
   - Nếu `accounts.db` đã có bản ghi tiền tố `v1:` mà không có khoá → KHÔNG sinh khoá mới, ném `VaultChuaSanSang` (bảo vệ mật khẩu cũ không bị ghi đè khoá vô nghĩa).
   - Cơ chế giải mã `giai_ma()` không tự động tạo khoá mới nếu mất khoá (trả về chuỗi rỗng an toàn).
3. **`src/main.py`**:
   - Xác thực `require_api_key` sử dụng `hmac.compare_digest` chống tấn công định thời (timing attacks).
   - Kiểm tra khoá fail-fast trong `lifespan`: dừng khởi động nếu khoá sai định dạng, tự sinh tệp khoá 0600 trong `key_dir` nếu chưa cấu hình.
   - Tắt các endpoint tài liệu (`docs_url=None`, `redoc_url=None`, `openapi_url=None`).
   - Tắt middleware CORS mở rộng toàn bộ (`allow_origins=["*"]`).
   - Endpoint `GET /health` là ngoại lệ mở duy nhất có chú thích lý do rõ ràng; khai danh tính dịch vụ `may-dang-nhap` và báo trạng thái degraded/503 khi két thiếu khoá; chỉ trả URL `novnc` khi bật qua biến `CAPTCHA_SOLVER_BAT_NOVNC=1`.
   - Tuyến đường `DELETE /v1/profiles/{profile}` kiểm tra an toàn bằng `_PROFILE_SLUG` và `resolve()` kiểm tra relative_to để chống path traversal.
   - Tích hợp bộ kiểm soát công tắc tính năng `can_tinh_nang(...)` và `LoiTinhNangTat` trả lỗi 403 chuẩn hoá; xếp các tuyến đường `/reveal` và `/totp` vào nhóm `lo_bi_mat` (tắt mặc định); gỡ hoàn toàn các route giải CAPTCHA.
   - Vô hiệu hoá mặc định việc tự động đẩy token ra ngoài.
4. **`src/accounts_db.py`**:
   - Đảm bảo quyền `0600` rõ ràng cho `accounts.db` khi tạo mới hoặc mở kết nối `_conn()`.
5. **`src/auto_login.py`**:
   - Bỏ hẳn gọi tự bấm/giải reCAPTCHA; gặp reCAPTCHA dừng ở `need_captcha` để người dùng xử lý trực tiếp trên noVNC.
6. **`src/workspaces.py`**:
   - Truyền dependency kiểm tra tính năng `can_tinh_nang` vào `create_router` để bảo vệ các tuyến đường `/v1/workspaces`.
7. **`src/gemini_web_login.py`**:
   - Loại bỏ ký tự Byte Order Mark (BOM `\ufeff`) ở đầu tệp để tương thích hoàn toàn với Python 3.13.
8. **`src/browser_pool.py` + `Dockerfile` + `entrypoint.sh` + `docker-compose.yml`** (NV206):
   - Firefox dùng playwright CHÍNH GỐC (`_playwright_goc`) thay vì patchright — patchright chỉ vá cho Chromium (CDP), driver của nó hỏng mọi thao tác trang trên Firefox (đo thật 21/10/2026).
   - Thêm `_chon_runtime()` / `trinh_duyet_san_sang()` / `kiem_tra_trinh_duyet()`: fail-fast trong `start()` — cấu hình trình duyệt không dùng được (thiếu gói, thiếu nhị phân, giá trị sai) → `RuntimeError` tiếng Việt, dịch vụ từ chối khởi động.
   - Sửa lỗi gốc thứ hai: `BIEN_THE` (build-arg) được ánh xạ sang `CAPTCHA_SOLVER_BROWSER` lúc chạy (`ENV BIEN_THE_ANH` trong ảnh + `entrypoint.sh` tự đặt mặc định + `docker-compose.yml` ghim `CAPTCHA_SOLVER_BROWSER: "firefox"` khớp `BIEN_THE: firefox`) — trước đây ảnh firefox chạy với cấu hình chromium mà không có nhị phân.
   - `Dockerfile`: biến thể firefox cài `requirements-firefox.txt` (playwright chính gốc, ghim hash) + `python -m playwright install --with-deps firefox` thay cho `patchright install firefox`.

---

## 7. Các điểm CHƯA kiểm tra trong môi trường hộp cát

Do các ràng buộc cách ly của môi trường sandbox phát triển:
1. **Chưa dựng ảnh Docker thật**: Môi trường hộp cát không có Docker daemon (`docker build` và `docker compose up` chưa thực hiện trực tiếp).
2. **Trình duyệt thật**: NV206 đã chạy Firefox THẬT bằng playwright chính gốc 1.63.0 trong sandbox qua `test_c2a_trinh_duyet_that.py` (goto/evaluate/click/đọc cookie đều đạt, 14.44s); **CHƯA kiểm trong container** (sandbox không có Docker daemon) — chạy lệnh ở mục 2.4 sau khi dựng ảnh để kiểm.
3. **Chưa thực hiện đăng nhập thật**: Chưa thực hiện các luồng đăng nhập thật với các nhà cung cấp bên ngoài (Google, OpenAI, Claude, Gemini, Grok) do môi trường không có kết nối Internet ra ngoài.

---

## 8. Gói bên thứ ba (đã đọc mã/giấy phép 19/10/2026; chỉ ghim bản + hash, không vào requirements của lõi)

| Gói | Giấy phép | Nhị phân | Mạng lúc cài / lúc chạy |
|---|---|---|---|
| patchright 1.63.0 | Apache-2.0 (bản vá của bên thứ ba trên Playwright của Microsoft) | Có sẵn trình điều khiển Node (~143 MB giải nén); JS đã đóng gói, KHÔNG đọc hết được | Chỉ `patchright install` tải trình duyệt từ `cdn.playwright.dev`/`playwright.download.prss.microsoft.com`; grep không thấy máy chủ thu thập số liệu |
| playwright 1.63.0 | Apache-2.0 | như trên | như trên (NV206: dùng cho biến thể Firefox — patchright hỏng Firefox, xem mục 2.3) |
| pyotp 2.10.0 | MIT | không | không gọi mạng |
| pydantic-settings 2.15.0 | MIT | không | không gọi mạng (đọc `.env` tại thư mục chạy nếu có) |

---

## 9. Tệp c2a CỐ Ý không chép

Các tệp sau từ kho `chatgpt2api` (thư mục `captcha-solver/` và liên quan) cố ý không được chép hoặc đã gỡ khỏi dịch vụ `may-dang-nhap`:

- **Các tệp giải CAPTCHA và dịch vụ giải hộ bên thứ ba** (`src/solvers/recaptcha.py` và mô-đun gọi dịch vụ giải CAPTCHA bên thứ ba trong `src/solvers/`):
  - *Lý do*: Ranh giới cứng của `web2api` không giải CAPTCHA, không gọi dịch vụ giải hộ bên thứ ba và không dùng trình duyệt/script né phát hiện bot; gặp thử thách dừng ở `can_nguoi` + noVNC.

- **Các kịch bản dò Flow một lần**: `capture_body.py`, `capture_real_body.py`, `capture_real_v2.py`, `capture_route.py`, `debug_fetch.py`, `debug_fetch2.py`, `find_api_fields.py`, `log_requests.py`, `probe_api.py`, `probe_api_v2.py`, `test_flow.py`
  - *Lý do*: Kịch bản dò dùng một lần trong quá trình phân tích API ban đầu của tác giả c2a, chứa dữ liệu/thông tin thăm dò tạm thời của nhà, không thuộc thành phần chạy của dịch vụ web.
- **Công cụ dòng lệnh CLI**: `src/cli.py`, `bin/cs-cli`
  - *Lý do*: Giao diện dòng lệnh cục bộ không phục vụ dịch vụ API container của web2api.
- **Kịch bản phân tích & thử nghiệm khác**: `sniff_flow.py`, `test_onboard.py`
  - *Lý do*: Kịch bản thử nghiệm cục bộ một lần, chứa dữ liệu thử nghiệm nhà.
- **README gốc của c2a**:
  - *Lý do*: Tài liệu riêng của c2a, được thay thế bằng tài liệu chuẩn hoá riêng của dịch vụ trong web2api (`README.md` này).
- **Giao diện frontend c2a**: `web/src`
  - *Lý do*: Giao diện web riêng của c2a không thuộc phạm vi dịch vụ backend API; web2api sử dụng hệ thống giao diện tích hợp riêng.

## 10. Token reCAPTCHA Enterprise cho đường Flow — GIỮ CÓ CHỦ ĐÍCH (chủ máy quyết 22/11/2026)

**Là gì.** `src/solvers/flow_google.py::_get_recaptcha_token` (gọi ở bước `flow_generate`) và `src/solvers/flow_rpc.py` (`FLOW_MINT_JS`, `install_captcha_hook`) gọi **`grecaptcha.enterprise.execute` của chính trang Flow** trong phiên trình duyệt đã đăng nhập thật để lấy token chấm điểm vô hình, rồi dùng token đó gọi API Flow bằng REST.

**Không phải.** Không gọi dịch vụ giải hộ bên thứ ba; không tự bấm ô «Tôi không phải người máy»; không giải ảnh hay âm thanh; không giả lập chuột/phím để vượt thử thách. Khi trang hiện thử thách thật (ảnh, ô bấm, yêu cầu xác minh) luồng **dừng** với `can_nguoi` và báo, không thử lại vòng lặp.

**Điều kiện dùng.** Chỉ chạy với tài khoản và phiên của người dùng đã đăng nhập; điểm chấm do Google quyết định, thấp thì Flow từ chối và ta không cố vượt.

**Điểm nhạy cảm cần biết (ghi trung thực).** Bản Flow 22/09/2026 gán `action = extension_hijack_detected` cho token đúc qua hàm công khai (Flow bọc hàm này để phát hiện tiện ích/tự động). Mã hiện **bỏ qua phiên bản đã bị bọc** và, nếu kết quả mang action đó, **đổi lại về action của lệnh gọi** (`flow_rpc.py` khoảng dòng 42, 152, 162). Phần này là cách *vòng qua tín hiệu chống tự động của Flow*, không chỉ là gọi widget một cách thụ động. Chủ máy đã chọn giữ nguyên toàn bộ đường này; nếu chính sách của Google hoặc yêu cầu của dự án thay đổi, đây là chỗ gỡ đầu tiên (xoá `install_captcha_hook`, nhánh sửa action và để tạo ảnh Flow đi qua giao diện thật).
