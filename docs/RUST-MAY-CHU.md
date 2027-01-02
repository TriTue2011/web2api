# Kiến trúc máy chủ Rust thuần (`may-chu`) cho `web2api`

Tài liệu thiết kế kiến trúc đích cho lõi máy chủ Rust thuần (`may-chu`) thay thế hoàn toàn máy chủ FastAPI/Python, tổng hợp từ khảo sát thực tế mã nguồn trong `app/`, `modules/`, `dich-vu/`, `web/` và 6 crate Rust hiện có trong `rust/` tại thời điểm 18/12/2026.

> [!IMPORTANT]
> **Quyết định chủ máy ngày 18/12/2026 (thay thế ADR-001 và ADR-002):**
> 1. **Đích cuối của container lõi `web2api` là MỘT tệp chạy Rust độc lập (`may-chu`), KHÔNG còn tiến trình Python.** ADR-001 (giữ Python làm máy chủ chính) và ADR-002 (nạp nóng mọi module Python qua worker Python) chỉ còn giá trị chuyển tiếp trong các pha trung gian (Pha 1–4) và sẽ được thay thế hoàn toàn khi cắt sang lõi Rust thuần (Pha 5).
> 2. **Tái sử dụng 6 crate `rust/*-rs` như thư viện Rust thuần:** mọi crate trong `rust/*-rs` phải giữ `rlib` trong `crate-type`, tách logic Rust thuần ra `pub mod thuan` (không phụ thuộc `pyo3`), và bọc toàn bộ phần binding CPython/PyO3 sau cờ biên dịch `#[cfg(feature = "python")]` (`feature = "python"` mặc định tắt khi nhúng vào `may-chu`, chỉ bật khi dựng extension `.so` cho Python trong giai đoạn chuyển tiếp).
> 3. **Ba dịch vụ phụ không chuyển sang Rust giữ nguyên container riêng** và lõi Rust gọi qua HTTP nội bộ: `dich-vu/may-dang-nhap` (dùng `patchright`), `dich-vu/youtube-phat` (dùng `yt-dlp`/`deno`), và `dich-vu/nhin-nha` (dùng `onnxruntime`/`opencv`).
> 4. **Ghi chú bắt buộc về `modules/youtube`:** `modules/youtube` hiện nhúng `yt-dlp`/`yt-dlp-ejs`/`deno` trực tiếp trong tiến trình Python của lõi (`modules/youtube/manifest.json`). Khi cắt hoàn toàn tiến trình Python khỏi container lõi, chức năng giải luồng của `modules/youtube` **bắt buộc phải tách/trả lại sang sidecar `dich-vu/youtube-phat`** (hoặc giữ client HTTP mỏng kiểu `youtube-phat` nói với container `dich-vu/youtube-phat` qua `127.0.0.1` / mạng nội bộ Docker).

---

## (a) Bảng đủ mọi route hiện có, crate Rust phục vụ và phần còn thiếu

### 1. Số đo thực tế các route trong `app/`

Đo trực tiếp trên nhánh hiện tại bằng hai lệnh từ gốc kho:

```bash
grep -rnE '^\s*@[a-zA-Z_][a-zA-Z0-9_]*\.(get|post|put|delete|patch|options|head|api_route|websocket)\(' app/ | wc -l
# Kết quả đo: 199 decorator route

grep -rnE '\.(add_api_route|add_route|mount|websocket_route)\(' app/
# Kết quả đo: 1 mount tại app/main.py:478: app.mount("/", StaticFiles(directory=WEB), name="web")
```

Tổng cộng có **199 decorator route** (STT `1`–`199`) và **1 điểm gắn tệp tĩnh `StaticFiles` tại `/`** (mục `200`), cộng thành **200 đầu vào định tuyến** trong toàn bộ ứng dụng `app/`.

Quy ước cột **Xác thực** trong bảng dưới đây:
- **Mở**: không yêu cầu Bearer/cookie (hoặc mở có điều kiện như `/api/thiet-lap` chỉ chạy khi chưa có admin và kiểm cổng IP quản trị).
- **V1_AUTH**: `xac_thuc_v1` — nhận Bearer khoá quản trị, Bearer khoá khách (`w2a_...`, kiểm phạm vi và trần đồng thời `WEB2API_KHACH_DONG_THOI` / `WEB2API_V1_DONG_THOI_TOAN_CUC`), hoặc phiên web vai `admin`; một số tuyến kiểm thêm phạm vi cụ thể hoặc `step-up`.
- **QT**: `can_quan_tri` — chỉ nhận `quan_tri` (Bearer `admin_key` / `WEB2API_ADMIN_KEY` hoặc cookie phiên web vai `admin` + `X-CSRF-Token`), kèm cổng IP `WEB2API_QT_IP_CHO_PHEP`. Middleware `MiddlewareChanKhoaKhachQuanTri` chặn khoá khách trên `/api/*` quản trị với `403`. Các route nhạy cảm gọi thêm `kiem_tra_step_up` (bắt buộc xác nhận lại nếu dùng cookie phiên web).
- **PW**: `can_phien_web` — chỉ nhận cookie phiên web (`w2a_phien` / `__Host-w2a_phien`) + `X-CSRF-Token` (từ chối Bearer `401`).
- **Riêng**: cơ chế xác thực riêng của tuyến (vé ký HMAC, bí mật webhook, khoá phạm vi cứng `["mcp"]` hoặc `tich_hop@<module>`, mã phiên `noVNC` một lần).

### 2. Bảng liệt kê đủ 199 route + 1 mount `/`

#### Nhóm 1 — Lõi hệ thống & trang gốc (`app/main.py`) — STT 1..4 + mục 200

| STT | Phương thức | Đường đầy đủ (prefix + path) | Nguồn (tệp:dòng) | Xác thực | Crate Rust phục vụ | Trạng thái port | Còn thiếu gì |
|---:|---|---|---|---|---|---|---|
| 1 | `GET` | `/health` | `app/main.py:386` | Mở (loopback qua kiểm Host) | `may-chu` | Khung `may-chu` | Handler Axum trả `{"ok": true, "phien_ban"}`, đọc `VERSION`, kiểm `Host` |
| 2 | `GET` | `/api/he-thong` | `app/main.py:391` | QT | `may-chu` | Chưa port | Port `app/he_thong.py` (đọc cgroup/RAM/CPU/`WEB2API_MAY_*`, uptime, dung lượng `/data`) |
| 3 | `POST` | `/api/he-thong/do-tai-nguyen` | `app/main.py:403` | QT (`no-store`) | `may-chu` | Chưa port | Port `app/do_tai_nguyen.py` (`/proc`, `dich_vu_phu`, chặn trùng & rate-limit 1s/người dùng) |
| 4 | `GET` | `/` | `app/main.py:469` | Mở | `may-chu` | Chưa port | Trả `web/index.html` kèm CSP động SHA-256 + `Cache-Control: no-cache` + ETag |
| 200 | `MOUNT` | `/` (`StaticFiles`) | `app/main.py:478` | Mở (`*.dc.html` chặn khoá khách → 403) | `may-chu` (`tower-http::ServeDir`) | Chưa port | Phục vụ 17 tệp `web/`, fallback cuối router, CSP động & header bảo mật |

#### Nhóm 2 — Cổng `/v1` chuẩn OpenAI (`app/tuyen.py`: `v1`, `v1_khong_co`) — STT 5..19

| STT | Phương thức | Đường đầy đủ (prefix + path) | Nguồn (tệp:dòng) | Xác thực | Crate Rust phục vụ | Trạng thái port | Còn thiếu gì |
|---:|---|---|---|---|---|---|---|
| 5 | `GET` | `/v1/models` | `app/tuyen.py:228` | V1_AUTH | `chon-model-rs`, `may-chu` | Đã port một phần (đợt 4) | Catalog sống, `model.json`, `model_bo_sung`, `combo.json`, lọc theo phạm vi khoá khách |
| 6 | `GET` | `/v1/models/{model:path}` | `app/tuyen.py:234` | V1_AUTH | `chon-model-rs`, `loi-openai-rs`, `may-chu` | Đã port một phần (đợt 2, 4) | Redirect 307 khi trailing `/`, tra cứu catalog/combo sống, header `X-Web2api-Module` |
| 7 | `POST` | `/v1/chat/completions` | `app/tuyen.py:581` | V1_AUTH (`chat`, `chat@<mod>`) | `kieu-chat-rs`, `loi-openai-rs`, `chuan-hoa-chat-rs`, `chon-model-rs`, `chuyen-tiep-thuan-rs`, `module-ai-rs`, `may-chu` | Đã port phần thuần (đợt 1–4, 6b1) | Máy trạng thái `ChuyenTiepOpenAI`/`BoDieuPhoiCombo`, `duong_dung`, SSE keep-alive/đệm `WEB2API_SSE_DEM_TOI_DA_KB`, proxy tới module/sidecar |
| 8 | `POST` | `/v1/images/generations` | `app/tuyen.py:612` | V1_AUTH (`anh`) | `chon-model-rs`, `chuyen-tiep-thuan-rs`, `loi-openai-rs`, `may-chu` | Đã port phần thuần (đợt 2, 4, 6b1) | Kiểm `n` ảnh, điều phối combo cho `anh`, đọc phản hồi có trần `WEB2API_PHAN_HOI_TOI_DA_MB` |
| 9 | `POST` | `/v1/images/edits` | `app/tuyen.py:623` | V1_AUTH (`anh_sua`) | `chon-model-rs`, `chuyen-tiep-thuan-rs`, `loi-openai-rs`, `may-chu` | Đã port phần thuần (đợt 2, 4, 6b1) | Đọc `multipart/form-data` có trần `WEB2API_TEP_TOI_DA_MB`, chuẩn hoá `image`/`image[]`/`mask`/`prompt` |
| 10 | `POST` | `/v1/responses` | `app/tuyen.py:903` | V1_AUTH (`anh` / `anh_sua`) | `chon-model-rs`, `loi-openai-rs`, `may-chu` | Đã port phần thuần (đợt 2, 4) | Tách `tool image_generation` + `input_images`, ánh xạ sang `anh`/`anh_sua`, SSE responses |
| 11 | `POST` | `/v1/audio/speech` | `app/tuyen.py:967` | V1_AUTH (`noi`) | `chon-model-rs`, `chuyen-tiep-thuan-rs`, `loi-openai-rs`, `may-chu` | Đã port phần thuần (đợt 2, 4, 6b1) | Stream nhị phân `LuongNhiPhan` giữ nguyên `content-type`, `aclose` khi khách ngắt |
| 12 | `POST` | `/v1/audio/transcriptions` | `app/tuyen.py:977` | V1_AUTH (`nghe`) | `chon-model-rs`, `chuyen-tiep-thuan-rs`, `loi-openai-rs`, `may-chu` | Đã port phần thuần (đợt 2, 4, 6b1) | Đọc multipart bắt buộc đúng 1 tệp `file`, chuyển tiếp tới module/GPU node |
| 13 | `POST` | `/v1/videos` | `app/tuyen.py:991` | V1_AUTH (`video` / `video_tao`) | `chon-model-rs`, `loi-openai-rs`, `may-chu` | Đã port (`tao_video.rs`) | Module chạy kiểu cũ trả mã riêng `<tien_to>:<ma>` chưa chuyển; model Rust nhận việc rồi làm nền |
| 14 | `GET` | `/v1/videos/{ma}` | `app/tuyen.py:1011` | V1_AUTH (`video` / `video_trang_thai`) | `loi-openai-rs`, `may-chu` | Đã port (`tao_video.rs`) | Chỉ khoá đã tạo mới xem được; khoá khác nhận 404 |
| 15 | `GET` | `/v1/videos/{ma}/content` | `app/tuyen.py:1021` | V1_AUTH (`video` / `video_noi_dung`) | `loi-openai-rs`, `may-chu` | Đã port (`tao_video.rs`) | Trả MP4 đã lưu; giữ 2 ngày, tối đa 20 video |
| 16 | `POST` | `/v1/embeddings` | `app/tuyen.py:1030` | V1_AUTH (`nhung`) | `chon-model-rs`, `loi-openai-rs`, `may-chu` | Đã port phần thuần (đợt 2, 4) | Kiểm `chuan_loi`, kiểm trường `input` (`str`/`list`), gọi khả năng `nhung` |
| 17 | `POST` | `/v1/rerank` | `app/tuyen.py:1047` | V1_AUTH (`xep_hang`) | `chon-model-rs`, `loi-openai-rs`, `may-chu` | Đã port phần thuần (đợt 2, 4) | Kiểm `query`, `documents`, `top_n`, gọi khả năng `xep_hang` |
| 18 | `*` (`HTTPMethod`) | `/v1` (`v1_khong_co`) | `app/tuyen.py:1086` | V1_AUTH | `loi-openai-rs`, `may-chu` | Đã port phần thuần (đợt 2) | Phản hồi `404 unknown_endpoint` cho `/v1` gốc |
| 19 | `*` (`HTTPMethod`) | `/v1/{duong:path}` (`v1_khong_co`) | `app/tuyen.py:1087` | V1_AUTH | `loi-openai-rs`, `may-chu` | Đã port phần thuần (đợt 2) | Suy `405 Allow` từ router `v1` (bỏ qua route `{model:path}`), `404 unknown_endpoint` |

#### Nhóm 3 — Quản trị Module, Model, Tính năng, Nguồn Git & Tệp module (`app/tuyen.py`, `app/lam_moi_model.py`, `app/model_bo_sung.py`, `app/duong_module.py`) — STT 20..59

| STT | Phương thức | Đường đầy đủ (prefix + path) | Nguồn (tệp:dòng) | Xác thực | Crate Rust phục vụ | Trạng thái port | Còn thiếu gì |
|---:|---|---|---|---|---|---|---|
| 20 | `GET` | `/api/modules` | `app/tuyen.py:1121` | QT | `may-chu` | Chưa port | Liệt kê catalog, `tu_xa`, lỗi nạp, trạng thái liên kết, che bí mật |
| 21 | `GET` | `/api/modules/catalog` | `app/tuyen.py:1151` | QT | `may-chu` | Chưa port | Trả cây catalog + trạng thái cấu hình và `cung_cap` |
| 22 | `GET` | `/api/modules/thong-bao` | `app/tuyen.py:1165` | QT | `may-chu` | Chưa port | Thông báo module mới / bản mới từ `NguonGit` và `cho_duyet_quyen.json` |
| 23 | `GET` | `/api/modules/do-thi-phu-thuoc` | `app/tuyen.py:1184` | QT | `may-chu` | Chưa port | Đồ thị `can_module` + đếm tham chiếu giữa các module đã cài |
| 24 | `GET` | `/api/modules/{id_}/ke-hoach-cai` | `app/tuyen.py:1194` | QT | `may-chu` | Chưa port | Lập kế hoạch cài đặt theo phụ thuộc `can_module` |
| 25 | `POST` | `/api/modules/cai-theo-ke-hoach` | `app/tuyen.py:1204` | QT | `may-chu` | Chưa port | Cài chuỗi module theo kế hoạch (tầng git / sidecar) |
| 26 | `POST` | `/api/modules/nap-lai` | `app/tuyen.py:1233` | QT | `may-chu` | Chưa port | Nạp lại cấu hình/snapshot catalog không rơi stream đang chạy |
| 27 | `POST` | `/api/modules/tu-xa` | `app/tuyen.py:1238` | QT | `may-chu` | Chưa port | Đăng ký `tu_xa.json`, kiểm `kiem_url_lan` (SSRF) + `kiem_header_them` + lưu `bi_mat/` |
| 28 | `GET` | `/api/modules/tu-xa/preset` | `app/tuyen.py:1246` | QT | `may-chu` | Chưa port | Trả danh sách mẫu cấu hình nút GPU / dịch vụ từ xa |
| 29 | `POST` | `/api/modules/tu-xa/kiem-tra` | `app/tuyen.py:1259` | QT | `may-chu` | Chưa port | Thăm dò `/models` / `/health` của URL từ xa có ghim IP chống DNS rebinding |
| 30 | `POST` | `/api/modules/do-nut-gpu` | `app/tuyen.py:1274` | QT | `may-chu` | Chưa port | Đo độ trễ & telemetry nút GPU qua `kiem_url_lan` + ghim IP |
| 31 | `POST` | `/api/modules/{id_}/bat-tat` | `app/tuyen.py:1294` | QT | `may-chu` | Chưa port | Bật/tắt bản ghi `tu_xa` hoặc module trong sổ |
| 32 | `POST` | `/api/modules/{id_}/cai` | `app/tuyen.py:1308` | QT | `may-chu` | Chưa port | Ghép `ghep_cau_hinh` (`giu`/`them`), gọi `cai()` kiểm thật, lưu `modules.json` + `bi_mat/` |
| 33 | `POST` | `/api/modules/{id_}/tin-chung-chi` | `app/tuyen.py:1323` | QT | `may-chu` | Chưa port | Tin vân tay TLS LAN (`kiem_ip_lan`, pin SHA-256 chứng chỉ tự ký) |
| 34 | `DELETE` | `/api/modules/{id_}` | `app/tuyen.py:1347` | QT | `may-chu` | Chưa port | Gỡ cài đặt module, kiểm tra `can_module` (`409`), xoá cấu hình/bí mật |
| 35 | `DELETE` | `/api/modules/{id_}/khoa` | `app/tuyen.py:1364` | QT | `may-chu` | Chưa port | Xoá khoá / ngắt liên kết cấu hình của module |
| 36 | `GET` | `/api/modules/{id_}/suc-khoe` | `app/tuyen.py:1391` | QT | `may-chu` | Chưa port | Gọi `suc_khoe()` không tốn token, trả danh sách khoá đã che + hạn mức |
| 37 | `GET` | `/api/modules/{id_}/jwt-trang-thai` | `app/tuyen.py:1401` | QT | `may-chu` | Chưa port | Đọc claim `exp` từ khoá JWT lưu trong `bi_mat/` (port `lam_moi_jwt.py`) |
| 38 | `POST` | `/api/modules/{id_}/thu-chat` | `app/tuyen.py:1518` | QT | `may-chu` | Chưa port | Gửi một lượt thử chat có trần `WEB2API_THU_CHAT_TRAN_GIAY` & giãn cách |
| 39 | `GET` | `/api/modules/{id_}/cau-hinh` | `app/tuyen.py:1583` | QT | `may-chu` | Chưa port | Trả cấu hình công khai (bí mật dạng che `…abcd`) và lược đồ trường |
| 40 | `GET` | `/api/modules/{id_}/model` | `app/tuyen.py:1644` | QT | `may-chu` | Chưa port | Đọc cấu hình bật/tắt & mặc định model từ `model.json` |
| 41 | `PUT` | `/api/modules/{id_}/model` | `app/tuyen.py:1652` | QT | `may-chu` | Chưa port | Lưu `model.json` nguyên tử, kiểm hợp lệ |
| 42 | `POST` | `/api/modules/{id_}/lam-moi-model` | `app/lam_moi_model.py:401` | QT | `may-chu` | Chưa port | Kích hoạt làm mới danh sách model và ghi `model_so.json` |
| 43 | `GET` | `/api/modules/{id_}/model-so` | `app/lam_moi_model.py:435` | QT | `may-chu` | Chưa port | Đọc danh sách model trong `model_so.json` + chu kỳ làm mới |
| 44 | `GET` | `/api/modules/{id_}/model-bo-sung` | `app/model_bo_sung.py:153` | QT | `may-chu` | Chưa port | Đọc danh sách model bổ sung do chủ máy khai |
| 45 | `PUT` | `/api/modules/{id_}/model-bo-sung` | `app/model_bo_sung.py:161` | QT | `may-chu` | Chưa port | Kiểm JSON có trần kích thước & lưu danh sách model bổ sung |
| 46 | `GET` | `/api/tinh-nang` | `app/tuyen.py:1714` | QT | `may-chu` | Chưa port | Tổng hợp `kha_nang_da_cai`, `kha_nang_lien_ket`, `co_combo`, tab/nhóm giao diện |
| 47 | `GET` | `/api/nguon-git` | `app/tuyen.py:1724` | QT | `may-chu` | Chưa port | Trạng thái nguồn git từ `nguon_git.json` + danh sách cập nhật |
| 48 | `PUT` | `/api/nguon-git` | `app/tuyen.py:1729` | QT | `may-chu` | Chưa port | Cập nhật cấu hình nguồn git & token (lưu `bi_mat/_nguon_git.json`) |
| 49 | `POST` | `/api/nguon-git/cai/{id_}` | `app/tuyen.py:1737` | QT | `may-chu` | Chưa port | Tải commit/blob từ GitHub, kiểm SHA + `quyen_module.diff_quyen`, chờ duyệt quyền |
| 50 | `GET` | `/api/nguon-git/nguon` | `app/tuyen.py:1789` | QT | `may-chu` | Chưa port | Liệt kê danh sách nguồn git bổ sung |
| 51 | `POST` | `/api/nguon-git/nguon` | `app/tuyen.py:1794` | QT | `may-chu` | Chưa port | Thêm nguồn git mới |
| 52 | `PUT` | `/api/nguon-git/nguon/{id_}` | `app/tuyen.py:1804` | QT | `may-chu` | Chưa port | Sửa nguồn git theo `id_` |
| 53 | `DELETE` | `/api/nguon-git/nguon/{id_}` | `app/tuyen.py:1814` | QT | `may-chu` | Chưa port | Xoá nguồn git theo `id_` |
| 54 | `GET` | `/m/{id_}/api/stream/{ve}` | `app/duong_module.py:224` | Riêng (chỉ LAN + vé ký HMAC `url_ky`) | `may-chu` | Chưa port | Kiểm IP nguồn LAN (`WEB2API_TRUST_PROXY`), kiểm HMAC vé ký, stream audio/Range tới loa |
| 55 | `HEAD` | `/m/{id_}/api/stream/{ve}` | `app/duong_module.py:225` | Riêng (chỉ LAN + vé ký HMAC `url_ky`) | `may-chu` | Chưa port | Kiểm vé ký như GET, trả header Content-Type/Range cho loa |
| 56 | `GET`, `POST` | `/m/{id_}/api/{duong:path}` | `app/duong_module.py:296` | Riêng (chỉ LAN + khoá khách `tich_hop@<id>`) | `may-chu` | Chưa port | Kiểm phạm vi đã lưu chỉ chứa `tich_hop@<mod>`, đọc thân ≤ 400.000 B, chuyển tiếp `tich_hop()` |
| 57 | `GET` | `/m/{id_}/{duong:path}` | `app/tuyen.py:1839` | Mở (tab web của module đã cài) | `may-chu` | Đã port | Phục vụ tệp trong `<module>/web/` chống thoát thư mục, gắn `HEADER_TRANG_MODULE` CSP chặt |

*(Lưu ý: đặt route `/m/{id_}/api/...` STT 54–56 **TRƯỚC** `/m/{id_}/{duong:path}` STT 57 trong router Axum để giữ đúng thứ tự ưu tiên của `app/main.py:451-452`.)*

#### Nhóm 4 — Địa chỉ, Nhật ký, Khoá khách, Phiên module, Sao lưu & Combo (`app/tuyen.py`) — STT 58..78

| STT | Phương thức | Đường đầy đủ (prefix + path) | Nguồn (tệp:dòng) | Xác thực | Crate Rust phục vụ | Trạng thái port | Còn thiếu gì |
|---:|---|---|---|---|---|---|---|
| 58 | `GET` | `/api/dia-chi` | `app/tuyen.py:1857` | QT | `may-chu` | Chưa port | Port `app/dia_chi.py` đọc `dia_chi.json` / `WEB2API_PUBLIC_URL` / suy đoán từ proxy tin cậy |
| 59 | `PUT` | `/api/dia-chi` | `app/tuyen.py:1862` | QT | `may-chu` | Chưa port | Kiểm URL công khai và ghi nguyên tử `dia_chi.json` |
| 60 | `GET` | `/api/ket-noi` | `app/tuyen.py:1880` | QT | `may-chu` | Chưa port | Trả thông tin kết nối client (URL gốc, mô tả cổng `/v1`) |
| 61 | `GET` | `/api/nhat-ky` | `app/tuyen.py:1886` | QT | `may-chu` | Chưa port | Port `app/nhat_ky.py`: đọc & lọc JSONL trong `<DATA>/nhat_ky/` |
| 62 | `GET` | `/api/nhat-ky/kenh` | `app/tuyen.py:1898` | QT | `may-chu` | Chưa port | Liệt kê các kênh nhật ký hiện có |
| 63 | `GET` | `/api/nhat-ky/chuoi` | `app/tuyen.py:1904` | QT | `may-chu` | Chưa port | Kiểm tra tính toàn vẹn chuỗi băm HMAC của nhật ký |
| 64 | `DELETE` | `/api/nhat-ky` | `app/tuyen.py:1915` | QT | `may-chu` | Chưa port | Xoá nhật ký cũ tôn trọng `WEB2API_NHAT_KY_XOA_TOI_THIEU_NGAY` |
| 65 | `GET` | `/api/khoa-khach` | `app/tuyen.py:1952` | QT | `may-chu` | Chưa port | Đọc `khoa_khach.json`, áp `ap_chinh_sach_chu` và trả bản sạch kèm `van_tay` |
| 66 | `POST` | `/api/khoa-khach` | `app/tuyen.py:1957` | QT + step-up (`no-store`) | `may-chu` | Chưa port | Sinh `w2a_...`, lưu SHA-256 hex, kiểm `pham_vi`, trả khoá thô đúng 1 lần |
| 67 | `POST` | `/api/khoa-khach/{id_}/xoay` | `app/tuyen.py:1973` | QT + step-up (`no-store`) | `may-chu` | Chưa port | Xoay khoá khách (`bam_cu` + `cu_het_han` tối đa 30 ngày) |
| 68 | `PATCH` | `/api/khoa-khach/{id_}` | `app/tuyen.py:1995` | QT | `may-chu` | Chưa port | Sửa `bat`, `nhan`, `pham_vi`, `het_han` |
| 69 | `PATCH` | `/api/khoa-khach` | `app/tuyen.py:2013` | QT | `may-chu` | Chưa port | Cập nhật hàng loạt trạng thái khoá khách |
| 70 | `DELETE` | `/api/khoa-khach/{id_}` | `app/tuyen.py:2034` | QT + step-up | `may-chu` | Chưa port | Thu hồi khoá khách ngay lập tức |
| 71 | `GET` | `/api/phien` | `app/tuyen.py:2044` | QT | `may-chu` | Chưa port | Port `app/phien.py`: đọc trạng thái phiên trong `bi_mat/phien/` |
| 72 | `DELETE` | `/api/phien/{module}/{tai_khoan}` | `app/tuyen.py:2051` | QT | `may-chu` | Chưa port | Xoá phiên tài khoản của một module |
| 73 | `POST` | `/api/phien/{module}/{tai_khoan}/kiem` | `app/tuyen.py:2061` | QT | `may-chu` | Chưa port | Kiểm tra `phien_con_song` / `lam_moi_phien` theo yêu cầu |
| 74 | `GET` | `/api/combo` | `app/tuyen.py:2396` | QT | `may-chu` | Chưa port | Đọc `combo.json` & kiểm hợp lệ từng combo |
| 75 | `GET` | `/api/combo/trang-thai` | `app/tuyen.py:2403` | QT | `may-chu` | Chưa port | Trả trạng thái cầu chì (`dong`/`mo`/`nua_mo`), hạ bậc, dính tài khoản trong RAM |
| 76 | `GET` | `/api/combo/goi-y` | `app/tuyen.py:2409` | QT | `may-chu` | Chưa port | Gợi ý bước combo từ model đang bật |
| 77 | `GET` | `/api/combo/{ten:path}` | `app/tuyen.py:2477` | QT | `may-chu` | Chưa port | Chi tiết 1 combo |
| 78 | `PUT` | `/api/combo/{ten:path}` | `app/tuyen.py:2485` | QT | `may-chu` | Chưa port | Tạo/cập nhật combo, chặn trùng tiền tố module hoặc tên dành riêng |
| 79 | `DELETE` | `/api/combo/{ten:path}` | `app/tuyen.py:2502` | QT | `may-chu` | Chưa port | Xoá combo khỏi `combo.json` |
| 80 | `POST` | `/api/sao-luu` | `app/tuyen.py:5954` | QT + step-up (`no-store`) | `may-chu` | Chưa port | Port `app/sao_luu.py`: đóng gói zip sao lưu mã hoá AES-256-GCM hoặc có mật khẩu |
| 81 | `POST` | `/api/khoi-phuc` | `app/tuyen.py:5980` | QT | `may-chu` | Chưa port | Giải mã & kiểm nghiêm ngặt trước khi ghi đè `/data` (khớp `khoa_khach`, `nguoi_dung`, `danh_tinh`) |

#### Nhóm 5 — Thiết bị, Phê duyệt, Công cụ, Tìm kiếm, Sổ thiết bị, Kênh vào, Gửi ra, Webhook (`app/tuyen.py`, `app/so_thiet_bi.py`, `app/kenh_vao.py`, `app/gui_ra.py`, `app/webhook.py`) — STT 82..111

| STT | Phương thức | Đường đầy đủ (prefix + path) | Nguồn (tệp:dòng) | Xác thực | Crate Rust phục vụ | Trạng thái port | Còn thiếu gì |
|---:|---|---|---|---|---|---|---|
| 82 | `GET` | `/api/thiet-bi` | `app/tuyen.py:2074` | V1_AUTH (`thiet_bi:doc`) | `may-chu` | Chưa port | Port `app/thiet_bi.py`: gom thực thể từ các module `thiet_bi`, áp ghi đè `thiet_bi.json` |
| 83 | `GET` | `/api/thiet-bi/su-kien` | `app/tuyen.py:2112` | V1_AUTH (`thiet_bi:su_kien_doc`) | `may-chu` | Chưa port | Luồng SSE/truy vấn sự kiện thiết bị |
| 84 | `POST` | `/api/thiet-bi/su-kien` | `app/tuyen.py:2160` | V1_AUTH (`thiet_bi:su_kien_doc`) | `may-chu` | Chưa port | Lọc hoặc đăng ký nhận sự kiện thiết bị |
| 85 | `GET` | `/api/thiet-bi/{id_thuc_the}` | `app/tuyen.py:2182` | V1_AUTH (`thiet_bi:doc`) | `may-chu` | Chưa port | Chi tiết & trạng thái 1 thực thể |
| 86 | `PUT` | `/api/thiet-bi/{id_thuc_the}/rui-ro` | `app/tuyen.py:2194` | QT | `may-chu` | Chưa port | Ghi đè mức rủi ro vào `thiet_bi.json` (không hạ mức `nguy_hiem` tĩnh) |
| 87 | `POST` | `/api/thiet-bi/{id_thuc_the}/xac-nhan` | `app/tuyen.py:2218` | QT | `may-chu` | Chưa port | Sinh mã xác nhận một lần cho hành động nguy hiểm |
| 88 | `POST` | `/api/thiet-bi/{id_thuc_the}/hanh-dong` | `app/tuyen.py:2246` | V1_AUTH (+ step-up khi nguy hiểm) | `may-chu` | Chưa port | Kiểm `tinh_nang`, rate-limit `WEB2API_THIET_BI_TRAN_*`, đưa vào `phe_duyet.json` hoặc thực thi |
| 89 | `GET` | `/api/phe-duyet` | `app/tuyen.py:2284` | QT | `may-chu` | Chưa port | Liệt kê hàng chờ `phe_duyet.json` (lọc mục quá hạn) |
| 90 | `POST` | `/api/phe-duyet/{pd_id}/duyet` | `app/tuyen.py:2289` | QT + step-up | `may-chu` | Chưa port | Kiểm lại lược đồ/rủi ro tại thời điểm duyệt (`409` nếu lệch) và thực thi |
| 91 | `POST` | `/api/phe-duyet/{pd_id}/tu-choi` | `app/tuyen.py:2306` | QT | `may-chu` | Chưa port | Từ chối yêu cầu trong `phe_duyet.json` và ghi nhật ký |
| 92 | `GET` | `/api/cong-cu` | `app/tuyen.py:2314` | V1_AUTH (`thiet_bi:doc`/`ghi`) | `may-chu` | Chưa port | Port `app/cong_cu.py` sinh danh sách OpenAI tool schemas theo phạm vi người gọi |
| 93 | `GET` | `/api/tim-kiem/nguon` | `app/tuyen.py:2365` | QT | `may-chu` | Chưa port | Liệt kê nguồn tri thức & `so_do_tim_kiem` |
| 94 | `POST` | `/api/tim-kiem` | `app/tuyen.py:2371` | V1_AUTH (`tim_kiem`) | `may-chu` | Chưa port | Port `app/tri_thuc.py` + `app/quy_trinh.py` (RRF k=60, lọc nhiều mặt, cây, phễu ≤ 8 tầng) |
| 95 | `POST` | `/api/tim-kiem/muc-luc` | `app/tuyen.py:2381` | V1_AUTH (`tim_kiem`) | `may-chu` | Chưa port | Gọi `muc_luc()` của module, giới hạn độ sâu 6 & 2000 nút |
| 96 | `GET` | `/api/so-thiet-bi` | `app/so_thiet_bi.py:601` | QT | `may-chu` | Đã port | Port `app/so_thiet_bi.py`: đọc `so_thiet_bi.json` (KhoHong → 503) |
| 97 | `GET` | `/api/so-thiet-bi/trang-thai` | `app/so_thiet_bi.py:629` | QT | `may-chu` | Đã port | Trạng thái vòng quét & cờ chống bão máy lạ |
| 98 | `POST` | `/api/so-thiet-bi/chot` | `app/so_thiet_bi.py:688` | QT | `may-chu` | Đã port | Chốt danh sách thiết bị đã biết |
| 99 | `POST` | `/api/so-thiet-bi/tiep-tuc` | `app/so_thiet_bi.py:710` | QT | `may-chu` | Đã port | Tiếp tục báo sau khi tạm dừng do bão máy lạ |
| 100 | `PUT` | `/api/so-thiet-bi/bao` | `app/so_thiet_bi.py:724` | QT | `may-chu` | Đã port | Cấu hình đích báo máy lạ qua `gui_ra` |
| 101 | `GET` | `/api/so-thiet-bi/bao` | `app/so_thiet_bi.py:806` | QT | `may-chu` | Đã port | Xem cấu hình đích báo máy lạ |
| 102 | `POST` | `/api/so-thiet-bi/bao/thu` | `app/so_thiet_bi.py:821` | QT | `may-chu` | Đã port | Gửi tin thử tới đích báo máy lạ |
| 103 | `PATCH` | `/api/so-thiet-bi/{mac:path}` | `app/so_thiet_bi.py:875` | QT | `may-chu` | Đã port | Chuẩn hoá MAC, cập nhật tên/trạng thái `quen`/`la`/`bo_qua` |
| 104 | `DELETE` | `/api/so-thiet-bi/{mac:path}` | `app/so_thiet_bi.py:972` | QT | `may-chu` | Đã port | Xoá bản ghi MAC khỏi `so_thiet_bi.json` |
| 105 | `GET` | `/api/kenh-vao/nguoi` | `app/kenh_vao.py:725` | QT | `may-chu` | Chưa port | Đọc `kenh_vao.json` (KhoHong → 503) |
| 106 | `PUT` | `/api/kenh-vao/nguoi` | `app/kenh_vao.py:735` | QT | `may-chu` | Chưa port | Cấp quyền người gửi (`quan_tri`/`nguoi_dung`/`chi_xem`) |
| 107 | `DELETE` | `/api/kenh-vao/nguoi/{module}/{nguoi_id:path}` | `app/kenh_vao.py:780` | QT | `may-chu` | Chưa port | Xoá quyền người gửi |
| 108 | `GET` | `/api/kenh-vao/la` | `app/kenh_vao.py:805` | QT | `may-chu` | Chưa port | Xem sổ người lạ gần đây (tối đa 200) |
| 109 | `GET` | `/api/kenh-vao/lenh` | `app/kenh_vao.py:811` | QT | `may-chu` | Chưa port | Liệt kê bảng lệnh hỗ trợ của `kenh_vao` |
| 110 | `GET` | `/api/kenh-vao/trang-thai` | `app/kenh_vao.py:817` | QT | `may-chu` | Chưa port | Trả bộ đếm `nhan`/`trung`/`vuot_han`/`tu_choi`/`lenh_chay` và trạng thái hỏi vòng |
| 111 | `POST` | `/api/gui/{module}` | `app/gui_ra.py:288` | V1_AUTH (`gui:<module>`) | `may-chu` | Chưa port | Port `app/gui_ra.py`: bắt buộc `kenh_id` khi > 1 đích, hạn dòng/đồng thời, kiểm bool `ok` |
| 112 | `POST` | `/api/webhook/{module}/{ma}` | `app/webhook.py:248` | Riêng (bí mật webhook module) | `may-chu` | Chưa port | Port `app/webhook.py`: luôn trả 404 trống khi sai, chống phát lại 10 phút, hạn dòng & `GioiHanSaiKhoa` |

#### Nhóm 6 — Trình duyệt từ xa & noVNC (`app/novnc.py`) — STT 113..130

| STT | Phương thức | Đường đầy đủ (prefix + path) | Nguồn (tệp:dòng) | Xác thực | Crate Rust phục vụ | Trạng thái port | Còn thiếu gì |
|---:|---|---|---|---|---|---|---|
| 113 | `POST` | `/api/trinh-duyet/{module}/mo` | `app/novnc.py:505` | QT | `may-chu` | Chưa port | Mở hồ sơ qua module, ghim IP đích chống SSRF, cấp vé noVNC 1 lần (60s) |
| 114 | `POST` | `/api/trinh-duyet/{module}/xem` | `app/novnc.py:570` | QT + step-up | `may-chu` | Chưa port | Gọi `trinh_duyet_xem_mo()`, ghim IP, cấp vé xem màn hình dùng chung |
| 115 | `PUT` | `/api/trinh-duyet/mat-khau-vnc` | `app/novnc.py:678` | QT + step-up | `may-chu` | Chưa port | Đặt mật khẩu VNC với rate-limit riêng |
| 116 | `GET` | `/api/trinh-duyet/mat-khau-vnc/trang-thai` | `app/novnc.py:713` | QT | `may-chu` | Chưa port | Trạng thái đã đặt mật khẩu VNC chưa |
| 117 | `POST` | `/api/trinh-duyet/mat-khau-vnc/hien` | `app/novnc.py:790` | QT | `may-chu` | Chưa port | Kiểm tra/hiển thị thông tin mật khẩu VNC từ dịch vụ |
| 118 | `POST` | `/api/trinh-duyet/man-hinh/bat-tat` | `app/novnc.py:824` | QT + step-up | `may-chu` | Chưa port | Bật/tắt websockify màn hình dùng chung |
| 119 | `GET` | `/api/trinh-duyet/man-hinh/trang-thai` | `app/novnc.py:859` | QT | `may-chu` | Chưa port | Trạng thái màn hình noVNC dùng chung |
| 120 | `POST` | `/api/trinh-duyet/{module}/{ho_so}/ve` | `app/novnc.py:879` | QT (+ step-up có điều kiện) | `may-chu` | Chưa port | Cấp vé 60s cho phiên hồ sơ đang mở |
| 121 | `GET` | `/api/trinh-duyet/{module}/man-hinh` | `app/novnc.py:901` | QT | `may-chu` | Chưa port | Kiểm trạng thái hỗ trợ `trinh_duyet_xem_mo` |
| 122 | `POST` | `/api/trinh-duyet/{module}` | `app/novnc.py:925` | QT | `may-chu` | Chưa port | Tạo workspace mới (`trinh_duyet_tao`) |
| 123 | `GET` | `/api/trinh-duyet/{module}` | `app/novnc.py:950` | QT | `may-chu` | Chưa port | Liệt kê hồ sơ trình duyệt từ xa (lọc bỏ trường `dich`) |
| 124 | `POST` | `/api/trinh-duyet/{module}/{ho_so}/dong` | `app/novnc.py:1041` | QT | `may-chu` | Chưa port | Thu hồi vé/WS trước khi gọi `trinh_duyet_dong` |
| 125 | `DELETE` | `/api/trinh-duyet/phien` | `app/novnc.py:1083` | QT | `may-chu` | Chưa port | Thu hồi toàn bộ phiên noVNC & đóng WebSocket |
| 126 | `POST` | `/api/trinh-duyet/{module}/{ho_so}/cookie-sang-module` | `app/novnc.py:1109` | QT | `may-chu` | Chưa port | Rút cookie theo `nhan_cookie.mien` trong manifest đích và gọi đường `cai()` |
| 127 | `GET` | `/novnc/dang-nhap` | `app/novnc.py:1210` | Riêng (vé 60s + Origin + CSP sandbox) | `may-chu` | Chưa port | Trả form HTML bấm nút đổi vé (không tiêu thụ vé khi GET) |
| 128 | `POST` | `/novnc/dang-nhap` | `app/novnc.py:1224` | Riêng (Origin + urlencoded ≤ trần) | `may-chu` | Chưa port | Tiêu thụ vé 1 lần, kiểm trần `WEB2API_NOVNC_PHIEN_TOI_DA`, redirect 303 sang `/novnc/s/{phien}/vnc.html` |
| 129 | `WS` | `/novnc/s/{phien}/websockify` | `app/novnc.py:1279` | Riêng (mã phiên RAM + `MiddlewareKiemTraHost`) | `may-chu` (`tokio-tungstenite`) | Chưa port | Proxy WebSocket hai chiều về IP đã ghim, đóng chủ động khi thu hồi/hết hạn |
| 130 | `GET`, `HEAD`, `POST`, `PUT`, `DELETE`, `PATCH`, `OPTIONS` | `/novnc/s/{phien}/{duong:path}` | `app/novnc.py:1376` | Riêng (mã phiên RAM, chỉ cho `GET`/`HEAD` → còn lại `405`) | `may-chu` (`reqwest`) | Chưa port | Proxy HTTP tĩnh noVNC về IP đã ghim, gắn `MiddlewareBaoVeNoVNC` CSP sandbox |

#### Nhóm 7 — Thiết lập, Đăng nhập, Phiên web `/api/toi`, Người dùng & Bảo mật (`app/tuyen.py`) — STT 131..155

| STT | Phương thức | Đường đầy đủ (prefix + path) | Nguồn (tệp:dòng) | Xác thực | Crate Rust phục vụ | Trạng thái port | Còn thiếu gì |
|---:|---|---|---|---|---|---|---|
| 131 | `GET` | `/api/thiet-lap` | `app/tuyen.py:2571` | Mở | `may-chu` | Chưa port | Trả `{"can_thiet_lap": !co_admin()}` |
| 132 | `POST` | `/api/thiet-lap` | `app/tuyen.py:2578` | Mở có điều kiện (IP QT + `ma_thiet_lap`/`admin_key`, `no-store`) | `may-chu` | Chưa port | Kiểm kho người dùng/phiên trước (`503` nếu hỏng), băm scrypt, tạo admin đầu tiên, cấp phiên cookie |
| 133 | `POST` | `/api/dang-nhap` | `app/tuyen.py:2686` | Mở (rate-limit IP + khoá tài khoản + `no-store`) | `may-chu` | Chưa port | Kiểm scrypt (semaphore 2 + băm giả), kiểm IP QT nếu vai admin, hỗ trợ 2FA vé tạm 5 phút |
| 134 | `POST` | `/api/dang-nhap/2fa` | `app/tuyen.py:2834` | Mở (vé tạm 2FA 5 phút + `no-store`) | `may-chu` | Chưa port | Xác thực TOTP RFC 6238 hoặc mã khôi phục dùng 1 lần, chống replay `moc_buoc_cuoi` |
| 135 | `POST` | `/api/dang-xuat` | `app/tuyen.py:2880` | PW | `may-chu` | Chưa port | Thu hồi phiên trong `phien_web.json` + xoá cookie `__Host-w2a_phien`/`w2a_phien` |
| 136 | `GET` | `/api/toi` | `app/tuyen.py:2904` | PW (`no-store`) | `may-chu` | Chưa port | Trả thông tin người dùng hiện tại + `csrf` + trạng thái `step_up` |
| 137 | `POST` | `/api/toi/mat-khau` | `app/tuyen.py:2922` | PW | `may-chu` | Chưa port | Đổi mật khẩu bản thân (kiểm mật khẩu cũ, băm scrypt, thu hồi phiên khác nếu cần) |
| 138 | `GET` | `/api/toi/khoa` | `app/tuyen.py:2958` | PW | `may-chu` | Chưa port | Liệt kê khoá khách có `chu_id` thuộc người dùng hiện tại |
| 139 | `POST` | `/api/toi/khoa` | `app/tuyen.py:2964` | PW (`no-store`) | `may-chu` | Chưa port | Tự tạo khoá khách trong giới hạn `pham_vi_toi_da` của mình |
| 140 | `DELETE` | `/api/toi/khoa/{id}` | `app/tuyen.py:2994` | PW | `may-chu` | Chưa port | Thu hồi khoá khách thuộc `chu_id` của chính mình (chống IDOR) |
| 141 | `POST` | `/api/toi/xac-nhan-lai` | `app/tuyen.py:3006` | PW (`no-store`) | `may-chu` | Chưa port | Step-up: xác nhận lại mật khẩu (+ 2FA nếu bật), cấp cửa sổ `WEB2API_STEPUP_GIAY` (900s) |
| 142 | `GET` | `/api/toi/2fa` | `app/tuyen.py:3104` | PW (`no-store`) | `may-chu` | Chưa port | Trạng thái 2FA & số mã khôi phục còn lại |
| 143 | `POST` | `/api/toi/2fa/bat-dau` | `app/tuyen.py:3114` | PW (`no-store`) | `may-chu` | Chưa port | Sinh bí mật TOTP 160-bit Base32 & URI `otpauth://` |
| 144 | `POST` | `/api/toi/2fa/xac-nhan` | `app/tuyen.py:3123` | PW (`no-store`) | `may-chu` | Chưa port | Xác nhận mã TOTP đầu tiên, sinh 10 mã khôi phục |
| 145 | `POST` | `/api/toi/2fa/tat` | `app/tuyen.py:3146` | PW (`no-store`) | `may-chu` | Chưa port | Tắt 2FA của bản thân sau khi kiểm mã TOTP/khôi phục |
| 146 | `POST` | `/api/toi/2fa/tao-lai-ma-khoi-phuc` | `app/tuyen.py:3162` | PW (`no-store`) | `may-chu` | Chưa port | Tạo lại 10 mã khôi phục dùng 1 lần |
| 147 | `GET` | `/api/nguoi-dung` | `app/tuyen.py:3180` | QT | `may-chu` | Chưa port | Liệt kê danh sách từ `nguoi_dung.json` kèm cờ `bat_2fa` |
| 148 | `POST` | `/api/nguoi-dung/{id}/tat-2fa` | `app/tuyen.py:3193` | QT (`no-store`) | `may-chu` | Chưa port | Quản trị tắt 2FA cho tài khoản (kể cả khi tệp 2FA hỏng) |
| 149 | `POST` | `/api/nguoi-dung` | `app/tuyen.py:3212` | QT + step-up (`no-store`) | `may-chu` | Chưa port | Tạo người dùng mới (`admin`/`user`), kiểm chính sách mật khẩu |
| 150 | `PATCH` | `/api/nguoi-dung/{id}` | `app/tuyen.py:3243` | QT (+ step-up khi sửa nhạy cảm) | `may-chu` | Chưa port | Sửa `vai`, `bat`, `pham_vi_toi_da`; giữ bất biến ≥ 1 admin bật |
| 151 | `POST` | `/api/nguoi-dung/{id}/dat-lai-mat-khau` | `app/tuyen.py:3277` | QT + step-up (`no-store`) | `may-chu` | Chưa port | Đặt lại mật khẩu và thu hồi phiên hiện có của user |
| 152 | `DELETE` | `/api/nguoi-dung/{id}` | `app/tuyen.py:3294` | QT + step-up | `may-chu` | Chưa port | Xoá người dùng + thu hồi phiên + xoá khoá khách theo chủ |
| 153 | `GET` | `/api/bao-mat/khoa-dang-nhap` | `app/tuyen.py:6011` | QT (`no-store`) | `may-chu` | Chưa port | Xem các IP / tên tài khoản đang bị `gioi_han` / `nguoi_dung` tạm khoá |
| 154 | `POST` | `/api/bao-mat/khoa-dang-nhap/bo-chan` | `app/tuyen.py:6022` | QT (`no-store`) | `may-chu` | Chưa port | Mở khoá IP hoặc tên đăng nhập bị chặn tạm |
| 155 | `GET` | `/api/bao-mat/trang-thai` | `app/tuyen.py:6050` | QT | `may-chu` | Chưa port | Kiểm tra trạng thái mã hoá khi nghỉ, cổng IP QT, `WEB2API_TIN_PROXY` |

#### Nhóm 8 — Danh tính, Kho tài khoản đã lưu, Hộp thư đọc mã & Cổng MCP (`app/tuyen.py`, `app/cong_mcp.py`) — STT 156..199

| STT | Phương thức | Đường đầy đủ (prefix + path) | Nguồn (tệp:dòng) | Xác thực | Crate Rust phục vụ | Trạng thái port | Còn thiếu gì |
|---:|---|---|---|---|---|---|---|
| 156 | `GET` | `/api/danh-tinh` | `app/tuyen.py:3316` | QT | `may-chu` | Chưa port | Port `app/danh_tinh.py`: đọc `bi_mat/danh_tinh.json` |
| 157 | `POST` | `/api/danh-tinh` | `app/tuyen.py:3321` | QT | `may-chu` | Chưa port | Tạo danh tính (`dt-<16hex>`), email duy nhất |
| 158 | `GET` | `/api/danh-tinh/chua-gan` | `app/tuyen.py:3340` | QT | `may-chu` | Chưa port | Liệt kê danh tính chưa gắn hồ sơ |
| 159 | `POST` | `/api/danh-tinh/tao-va-gan` | `app/tuyen.py:3351` | QT | `may-chu` | Chưa port | Tạo danh tính và gắn ngay vào tài khoản/hồ sơ |
| 160 | `POST` | `/api/danh-tinh/go-theo-module` | `app/tuyen.py:3377` | QT | `may-chu` | Chưa port | Gỡ liên kết danh tính theo module |
| 161 | `POST` | `/api/danh-tinh/nhan-ho-so` | `app/tuyen.py:3430` | QT | `may-chu` | Chưa port | Nhận hồ sơ từ module trình duyệt và gắn danh tính |
| 162 | `GET` | `/api/danh-tinh/{id}` | `app/tuyen.py:3494` | QT | `may-chu` | Chưa port | Chi tiết danh tính và các liên kết |
| 163 | `DELETE` | `/api/danh-tinh/{id}` | `app/tuyen.py:3502` | QT | `may-chu` | Chưa port | Chặn xoá (`409`) nếu còn tài khoản/hồ sơ trỏ tới |
| 164 | `POST` | `/api/danh-tinh/{id}/gan` | `app/tuyen.py:3548` | QT | `may-chu` | Chưa port | Gắn danh tính vào hồ sơ/tài khoản |
| 165 | `POST` | `/api/danh-tinh/{id}/go` | `app/tuyen.py:3568` | QT | `may-chu` | Chưa port | Gỡ liên kết danh tính |
| 166 | `GET` | `/api/tai-khoan/da-luu` | `app/tuyen.py:3778` | QT | `may-chu` | Chưa port | Port `app/kho_tai_khoan.py`: đọc `bi_mat/_tai_khoan_da_luu.json` (ẩn/che bí mật) |
| 167 | `GET` | `/api/tai-khoan/da-luu/{id}/chi-tiet` | `app/tuyen.py:3892` | QT | `may-chu` | Chưa port | Port `app/chi_tiet_tai_khoan.py`: chi tiết từng đường dùng của tài khoản |
| 168 | `POST` | `/api/tai-khoan/da-luu/{id}/chi-tiet/lam-moi` | `app/tuyen.py:3909` | QT + step-up | `may-chu` | Chưa port | Làm mới chi tiết/hạn mức từng đường |
| 169 | `GET` | `/api/tai-khoan/tong-quan` | `app/tuyen.py:3960` | QT | `may-chu` | Chưa port | Thống kê tổng quan tài khoản theo nhóm/trạng thái |
| 170 | `GET` | `/api/tai-khoan/nhom-loai` | `app/tuyen.py:3998` | QT | `may-chu` | Chưa port | Danh sách nhóm loại tài khoản từ catalog module |
| 171 | `GET` | `/api/tai-khoan/bang-phan-loai` | `app/tuyen.py:4014` | QT | `may-chu` | Chưa port | Bảng phân loại đường dùng & provider hỗ trợ |
| 172 | `GET` | `/api/tai-khoan/duong-dung` | `app/tuyen.py:4061` | QT | `may-chu` | Chưa port | Port `app/duong_dung.py`: trạng thái đường dùng theo tài khoản |
| 173 | `POST` | `/api/tai-khoan/da-luu/{id}/lien-ket-codex` | `app/tuyen.py:4138` | QT + step-up | `may-chu` | Đã port | Xin mã liên kết: `{auth_url, ma_thiet_bi, het_luc}` |
| 174 | `POST` | `/api/tai-khoan/da-luu/{id}/lien-ket-codex/hoan-tat` | `app/tuyen.py:4163` | QT + step-up | `may-chu` | Đã port | Hỏi tiến độ: `{thanh_cong, dang_cho, ma_loi, huong_dan}`; phiên do máy chủ tự nhận, `url_callback` không dùng |
| 175 | `POST` | `/api/tai-khoan/da-luu/{id}/thu-lai-codex` | `app/tuyen.py:4229` | QT + step-up | `may-chu` | Đã port | Thử lại liên kết Codex |
| 176 | `GET` | `/api/tai-khoan/han-muc` | `app/tuyen.py:4258` | QT | `may-chu` | Chưa port | Tổng hợp hạn mức các tài khoản |
| 177 | `GET` | `/api/tai-khoan/luong-dung` | `app/tuyen.py:4272` | QT | `may-chu` | Chưa port | Port `app/luong_dung_tai_khoan.py` theo dõi lượt gọi/hạn mức |
| 178 | `POST` | `/api/tai-khoan/da-luu` | `app/tuyen.py:4320` | QT + step-up | `may-chu` | Chưa port | Lưu tài khoản mới (`yeu_cau_ma_hoa=True` bắt buộc có khoá chính) |
| 179 | `DELETE` | `/api/tai-khoan/da-luu/{id}` | `app/tuyen.py:4474` | QT + step-up | `may-chu` | Chưa port | Xoá tài khoản đã lưu |
| 180 | `POST` | `/api/tai-khoan/da-luu/{id}/tam-dung` | `app/tuyen.py:4492` | QT + step-up | `may-chu` | Chưa port | Tạm dừng/kích hoạt lại tài khoản |
| 181 | `POST` | `/api/tai-khoan/bi-mat` | `app/tuyen.py:4531` | QT + step-up | `may-chu` | Chưa port | Lấy bí mật/TOTP tạm cho thao tác quản trị có ghi nhật ký |
| 182 | `POST` | `/api/tai-khoan/da-luu/{id}/dang-nhap` | `app/tuyen.py:4653` | QT + step-up | `may-chu` | Chưa port | Đăng nhập 1 tài khoản qua `may-dang-nhap` / module trình duyệt |
| 183 | `POST` | `/api/tai-khoan/da-luu/{id}/ma-2fa` | `app/tuyen.py:4839` | QT + step-up | `may-chu` | Chưa port | Nạp mã 2FA cho lượt đăng nhập đang chờ |
| 184 | `GET` | `/api/tai-khoan/da-luu/{id}/dang-nhap-trang-thai` | `app/tuyen.py:4873` | QT | `may-chu` | Chưa port | Theo dõi trạng thái lượt đăng nhập đang chạy |
| 185 | `GET` | `/api/tai-khoan/tu-dang-nhap-lai` | `app/tuyen.py:4896` | QT | `may-chu` | Chưa port | Đọc công tắc `_tu_dang_nhap_lai` |
| 186 | `PUT` | `/api/tai-khoan/tu-dang-nhap-lai` | `app/tuyen.py:4902` | QT | `may-chu` | Chưa port | Bật/tắt tự đăng nhập lại định kỳ (`app/tu_lam_moi.py`) |
| 187 | `POST` | `/api/tai-khoan/dan-hang-loat` | `app/tuyen.py:4920` | QT | `may-chu` | Chưa port | Port `app/tai_khoan_hang_loat.py`: tách dòng dán hàng loạt không lộ mật khẩu |
| 188 | `POST` | `/api/tai-khoan/dang-nhap-hang-loat/bat-dau` | `app/tuyen.py:4951` | QT | `may-chu` | Chưa port | Chạy tuần tự đăng nhập hàng loạt (`409` nếu đang có lượt chạy) |
| 189 | `GET` | `/api/tai-khoan/dang-nhap-hang-loat/trang-thai` | `app/tuyen.py:5011` | QT | `may-chu` | Chưa port | Tiến độ đăng nhập hàng loạt |
| 190 | `POST` | `/api/tai-khoan/dang-nhap-hang-loat/dung` | `app/tuyen.py:5019` | QT | `may-chu` | Chưa port | Dừng lượt đăng nhập hàng loạt và xoá bí mật tạm |
| 191 | `POST` | `/api/tai-khoan/da-luu/dang-nhap-theo-module` | `app/tuyen.py:5033` | QT + step-up | `may-chu` | Chưa port | Đăng nhập hàng loạt theo module |
| 192 | `POST` | `/api/tai-khoan/dang-nhap-tu-dong/bat-dau` | `app/tuyen.py:5426` | QT | `may-chu` | Chưa port | Bắt đầu lượt đăng nhập tự động |
| 193 | `POST` | `/api/tai-khoan/khoi-phuc` | `app/tuyen.py:5819` | QT + step-up | `may-chu` | Chưa port | Port `app/khoi_phuc_phien.py`: khôi phục phiên tài khoản qua sidecar `may-dang-nhap` |
| 194 | `GET` | `/api/tai-khoan/khoi-phuc/trang-thai` | `app/tuyen.py:5853` | QT | `may-chu` | Chưa port | Trạng thái tiến trình khôi phục phiên |
| 195 | `POST` | `/api/tai-khoan/khoi-phuc/xoa-can-nguoi` | `app/tuyen.py:5864` | QT | `may-chu` | Chưa port | Xoá cờ `can_nguoi` sau khi người vận hành xử lý |
| 196 | `POST` | `/api/tai-khoan/tai-dung` | `app/tuyen.py:5887` | QT | `may-chu` | Chưa port | Tái dùng hồ sơ Google cho provider |
| 197 | `GET` | `/api/ma-xac-minh/hop-thu` | `app/tuyen.py:115` | QT | `may-chu` | Chưa port | Port `app/ma_xac_minh.py`: liệt kê hộp thư đọc mã (`doc-ma-hop-thu`) |
| 198 | `GET`, `DELETE`, `PUT`, `PATCH` | `/mcp` | `app/cong_mcp.py:215` | Riêng (khoá khách `["mcp"]` khi `WEB2API_MCP_BAT=1`) | `may-chu` | Chưa port | Trả `404` khi tắt, `405 Allow: POST` khi bật |
| 199 | `POST` | `/mcp` | `app/cong_mcp.py:222` | Riêng (khoá khách `["mcp"]` + `Origin` + rate-limit) | `may-chu` | Chưa port | Port `app/cong_mcp.py` + `app/cong_mcp_cong_cu.py` (JSON-RPC 2.0, 6 công cụ chỉ-kiểm-tra) |

*(Kiểm đối chiếu tổng: 4 + 15 + 38 + 24 + 31 + 18 + 25 + 44 = **199** decorator route, cộng 1 `StaticFiles` mount tại `/` = **200**.)*

---

### 3. Bảng tóm tắt 6 crate hiện có và crate `may-chu` mới

| Tên thư mục | Tên package (`Cargo.toml`) | Đợt | Chức năng chính | Trạng thái `rlib` & `feature = "python"` |
|---|---|---|---|---|
| `rust/kieu-chat-rs` | `kieu-chat-rs` | Đợt 1 | Chuẩn hoá số nguyên trong thân yêu cầu `tri_thuc` / `quy_trinh` (`so_nguyen_chat`) | `crate-type = ["cdylib", "rlib"]`; PyO3 chưa tách sau `feature = "python"` — **cần tách `pub mod thuan` và bọc PyO3 sau `feature = "python"`** |
| `rust/loi-openai-rs` | `loi-openai-thuan-rs` | Đợt 2 | Phần thuần chuẩn hoá lỗi OpenAI (`than_loi`, `lam_sach_thong_diep`, `nhac_lai`, cắt chuỗi Unicode UCD 15.1) | `crate-type = ["cdylib", "rlib"]`; **đã tách `src/thuan.rs` + `feature = "python"`** (`default = ["python"]`, `may-chu` dùng `default-features = false`) |
| `rust/chuan-hoa-chat-rs` | `chuan-hoa-chat-rs` | Đợt 3 | Chuẩn hoá `finish_reason` cho chat thường và sự kiện SSE (`chuan_hoa_chat_thuong`, `chuan_hoa_sse`, `chuan_hoa_khuc_stream`) | `crate-type = ["cdylib", "rlib"]`; **đã tách `src/thuan.rs` + `feature = "python"` + `feature = "json"` (`serde_json`)** |
| `rust/chon-model-rs` | `chon-model-rs` | Đợt 4 | Chọn module theo tiền tố model, định giải combo và kiểm khả năng từ snapshot (`chon_module_cho_model`, `chon_theo_model`, `kiem_kha_nang`) | `crate-type = ["cdylib", "rlib"]`; **đã tách `src/thuan.rs` + `feature = "python"`** (chờ dựng `.so`/gate trên máy có `cargo`) |
| `rust/chuyen-tiep-thuan-rs` | `chuyen-tiep-thuan-rs` | Đợt 6b1 | 9 hàm thuần nhóm A+B của bộ chuyển tiếp OpenAI (`ds_khoa`, `lam_sach_*`, `phan_loai*`, `cat_duong`, `che_khoa`, `nhan_khoa`, `doc_retry_after_so`) | `crate-type = ["cdylib", "rlib"]`, `#![forbid(unsafe_code)]`; **đã tách `src/thuan.rs` + `feature = "python"`**, cần bổ sung nhóm C/D (máy trạng thái sans-I/O, `BoDemSSE`) |
| `rust/module-ai-rs` | `module-ai-thuan-rs` | Nhánh AI-1 | Mã hoá JSON/framing/chunk SSE dùng chung cho các driver AI (`dong_sse`, `ma_hoa_sse`, `chunk_sse`) | `crate-type = ["cdylib", "rlib"]`; đã dùng `serde_json` nhưng PyO3 chưa tách sau `feature = "python"` — **cần mở API `pub mod thuan` và bọc binding sau `feature = "python"`** |
| `rust/may-chu` | `may-chu` (bin `web2api-may-chu`) | Pha 0–5 | Binary máy chủ HTTP/WebSocket độc lập (`tokio` + `axum 0.8` + `tower-http 0.6` + `reqwest 0.12 rustls-tls`), xác thực, kho `/data`, phục vụ `web/`, gọi sidecar & điều phối module | **Đang dựng khung Pha 0** (`Cargo.toml` đã nối 4 crate thuần với `default-features = false`; đã có `src/{cau_hinh,crypto,loi,thoi_gian}.rs`, chờ nối `main.rs`, router & `kieu-chat-rs`/`module-ai-rs`) |

---

### 4. Bảng biến môi trường `WEB2API_*` cốt lõi cho máy chủ Rust

*(Đọc trực tiếp từ mã nguồn `app/`; mọi giá trị mặc định khớp 100% với hành vi Python hiện tại để chuyển pha không gây sai lệch.)*

| Biến môi trường | Mặc định | Nguồn đọc trong `app/` | Chức năng |
|---|---|---|---|
| `WEB2API_DATA` | `/data` | `app/kho.py:42` | Thư mục lưu cấu hình, kho bí mật, nhật ký, module |
| `WEB2API_KHOA_CHINH` | *(rỗng)* | `app/ham_khoa.py:157` | Khoá chính 32 byte (hex 64 ký tự hoặc base64) cho AES-256-GCM |
| `WEB2API_KHOA_CHINH_TEP` | *(rỗng)* | `app/ham_khoa.py:165` | Đường dẫn tệp khoá chính (bắt buộc ngoài `WEB2API_DATA`, quyền `0600`) |
| `WEB2API_BAT_BUOC_MA_HOA` | `0` (compose đặt `1`) | `app/ham_khoa.py:133` | Bắt buộc có khoá chính hợp lệ lúc khởi động; thiếu/sai → dừng |
| `WEB2API_CHO_DOC_RO` | `0` | `app/ham_khoa.py:142` | Cho đọc tệp bản rõ khi đã có khoá chính (cấm khi `BAT_BUOC_MA_HOA=1`) |
| `WEB2API_ADMIN_KEY` | *(rỗng)* | `app/xac_thuc.py:118` | Khoá quản trị ưu tiên; nếu không đặt thì đọc/sinh `<DATA>/admin_key` |
| `WEB2API_PUBLIC_URL` | *(rỗng)* | `app/dia_chi.py:281` | Địa chỉ công khai chính thức (chống DNS rebinding Host, tính Secure cookie) |
| `WEB2API_TIN_PROXY` | `0` | `app/dia_chi.py:117` | `1` để tin `X-Forwarded-Proto` / `X-Forwarded-Host` |
| `WEB2API_TRUST_PROXY` | *(rỗng)* | `app/gioi_han.py:97` | Danh sách CIDR proxy tin cậy phân cách dấu phẩy để đọc `X-Forwarded-For` |
| `WEB2API_QT_IP_CHO_PHEP` | *(rỗng)* | `app/ip_cho_phep.py:41` | Danh sách CIDR được phép vào đường quản trị (loopback luôn qua) |
| `WEB2API_RL_LOI_XAC_THUC` | `30` | `app/gioi_han.py:106` | Ngưỡng sai xác thực trước khi khoá tạm cặp `(IP, băm)` / IP |
| `WEB2API_RL_CUA_SO_GIAY` | `60` | `app/gioi_han.py:107` | Cửa sổ trượt đếm lỗi xác thực (giây) |
| `WEB2API_RL_KHOA_GIAY` | `60` | `app/gioi_han.py:108` | Thời gian khoá tạm khi vượt ngưỡng sai xác thực (giây) |
| `WEB2API_KHACH_DONG_THOI` | `4` (`0` = tắt) | `app/khoa_khach.py:55,325` | Trần yêu cầu đồng thời mỗi khoá khách trên `/v1` |
| `WEB2API_V1_DONG_THOI_TOAN_CUC` | `32` (`0` = tắt) | `app/khoa_khach.py:57,343` | Trần yêu cầu đồng thời toàn cục cho `/v1` |
| `WEB2API_KHACH_TU_TAT_NGAY` | `0` | `app/khoa_khach.py:664` | Số ngày không dùng trước khi tự vô hiệu hoá khoá khách (`0` = tắt) |
| `WEB2API_PHIEN_WEB_RANH_GIO` | `8` | `app/phien_web.py:69` | Hạn nhàn rỗi phiên web cookie (giờ) |
| `WEB2API_PHIEN_WEB_TOI_DA_NGAY` | `7` | `app/phien_web.py:73` | Hạn tuyệt đối phiên web cookie (ngày) |
| `WEB2API_STEPUP_GIAY` | `900` | `app/phien_web.py:78` | Cửa sổ hiệu lực xác nhận lại (`step-up`) (giây) |
| `WEB2API_DANG_NHAP_SAI_TOI_DA` | `5` | `app/nguoi_dung.py:152` | Số lần đăng nhập sai mật khẩu trước khi khoá tài khoản |
| `WEB2API_DANG_NHAP_KHOA_PHUT` | `15` | `app/nguoi_dung.py:156` | Thời gian khoá tên đăng nhập sau khi sai liên tiếp (phút) |
| `WEB2API_DANG_NHAP_TOAN_CUC_SAI_TOI_DA` | `50` | `app/nguoi_dung.py:160` | Ngưỡng sai mật khẩu toàn cục bảo vệ RAM/CPU |
| `WEB2API_DANG_NHAP_HANG_CHO_TOI_DA` / `WEB2API_SCRYPT_HANG_CHO_TOI_DA` | `16` | `app/nguoi_dung.py:79` | Trần hàng chờ băm scrypt (vượt → `429 Retry-After: 1`) |
| `WEB2API_THAN_TOI_DA_MB` | `25.0` | `app/than_co_tran.py:54` | Trần kích thước thân JSON mặc định (MB) |
| `WEB2API_TEP_TOI_DA_MB` | `25.0` | `app/than_co_tran.py:56` | Trần tổng kích thước `multipart/form-data` (MB) |
| `WEB2API_PHAN_HOI_TOI_DA_MB` | `32` | `app/chuyen_tiep.py:178` | Trần dung lượng thân phản hồi thượng nguồn đọc vào RAM (MB) |
| `WEB2API_PHAN_HOI_TOI_DA_GIAY` | `300` | `app/chuyen_tiep.py:195` | Trần thời gian đọc trọn phản hồi thượng nguồn (giây) |
| `WEB2API_SSE_GIU_GIAY` | `15` | `app/tuyen.py:423` | Chu kỳ chèn `: keep-alive` khi stream SSE im lặng (giây) |
| `WEB2API_SSE_DEM_TOI_DA_KB` | `1024` | `app/tuyen.py:433` | Trần bộ đệm 1 sự kiện SSE trước khi phát nguyên văn (KiB) |
| `WEB2API_COMBO_NGUONG` | `3` | `app/combo.py:86` | Số lỗi liên tiếp mở cầu chì combo |
| `WEB2API_COMBO_NGHI_GIAY` | `60.0` | `app/combo.py:90` | Thời gian mở cầu chì / hạ bậc combo (giây) |
| `WEB2API_COMBO_DINH_GIAY` | `900.0` | `app/combo.py:94` | Thời gian dính bước combo theo hội thoại (giây) |
| `WEB2API_COMBO_TOI_DA_GIAY` | `300.0` | `app/combo.py:98` | Trần thời gian tổng trước byte đầu của combo (giây) |
| `WEB2API_COMBO_THU_LAI_NHANH_GIAY` | `10.0` | `app/combo.py:103` | Ngưỡng hồi phục nhanh cho combo |
| `WEB2API_NOVNC_PHIEN_TOI_DA` | `16` | `app/novnc.py:165` | Số phiên noVNC đồng thời tối đa |
| `WEB2API_MCP_BAT` | `0` | `app/cong_mcp.py:97` | `1` để bật cổng `POST /mcp` |
| `WEB2API_MCP_THAN_TOI_DA_MB` | `0.0625` (64 KiB) | `app/cong_mcp.py:51` | Trần thân JSON-RPC của cổng `/mcp` |
| `WEB2API_WEBHOOK_THAN_TOI_DA_MB` | `1.0` | `app/webhook.py:62` | Trần thân webhook (MB) |
| `WEB2API_WEBHOOK_TIN_PHUT` / `DONG_THOI` / `THOI_GIAN_GIAY` | `60` / `4` / `30` | `app/webhook.py:66-74` | Hạn tốc độ, đồng thời và timeout xử lý webhook |
| `WEB2API_GUI_TEP_TOI_DA_MB` / `TIN_PHUT` / `DONG_THOI` / `NOI_DUNG_TOI_DA_BYTE` / `THOI_GIAN_GIAY` | `25.0` / `20` / `8` / `16384` / `60.0` | `app/gui_ra.py:52-82` | Giới hạn cổng gửi ra `/api/gui/{module}` |
| `WEB2API_NHAT_KY_TOI_DA_MB` / `CHUOI_BAM` / `XOA_TOI_THIEU_NGAY` | `20` / `1` / `1` | `app/nhat_ky.py:65,219,448` | Xoay vòng, chuỗi băm HMAC và hạn xoá nhật ký |
| `WEB2API_GIT_REPO` / `NHANH` / `THU_MUC` / `TOKEN` / `GITHUB_API` / `XAC_NHAN_CAI_GIAY` | `""` (`compose`: `TriTue2011/web2api`) / `main` / `modules` | `app/nguon_git.py:77-366` | Nguồn module từ GitHub |
| `WEB2API_TEST_CHO_PHEP_LOOPBACK` | `0` | `app/tu_xa.py:42` | Chỉ dùng cho test tự động trên `127.0.0.1`; cấm đặt ở production |

---

## (b) Xác thực, khoá, kho tài khoản và mã hoá khi nghỉ (`/data`)

Máy chủ Rust `may-chu` **phải đọc và ghi nguyên vẹn 100% định dạng tệp hiện tại** trong `<WEB2API_DATA>` (mặc định `/data`), **không di trú phá huỷ** để có thể chuyển qua lại hoặc rollback an toàn giữa Python và Rust trên cùng volume dữ liệu.

### 1. Khoá chính 32 byte (`app/ham_khoa.py`)

Thứ tự lấy khoá chính khi khởi động và khi đọc/ghi:
1. Biến môi trường `WEB2API_KHOA_CHINH`: chuỗi trim phải giải mã được đúng **32 byte** theo dạng **hex 64 ký tự** (ưu tiên nếu `len == 64`), hoặc **base64 urlsafe / chuẩn** (bù padding `=` nếu chia dư 4).
2. Biến môi trường `WEB2API_KHOA_CHINH_TEP`: đọc tệp tại đường dẫn sau `canonicalize` với các kiểm tra bắt buộc:
   - Đường dẫn thực **phải nằm ngoài** `WEB2API_DATA` (nếu `is_relative_to(goc_data)` → lỗi khởi động).
   - Phải là tệp thường, **không phải symlink**.
   - Trên POSIX, quyền tệp bắt buộc `0600` (`(mode & 0o077) == 0`).
   - Nội dung nếu đúng 32 byte thô thì dùng trực tiếp; ngược lại giải mã UTF-8 rồi parse hex/base64 như bước 1.
   - Bất kỳ khoá nào giải mã ra 32 byte đều phải có **ít nhất 8 giá trị byte phân biệt** (`set(k).len() >= 8`) để chặn khoá lặp toàn số 0/entropy thấp.
3. Không có cả hai nguồn: trả `None` (chế độ không mã hoá, ghi 1 cảnh báo kênh `he_thong`), **nhưng cấm khởi động** (panic/exit sạch với thông báo rõ ràng) nếu `WEB2API_BAT_BUOC_MA_HOA` là `1`/`true`/`yes`/`on`.

### 2. Định dạng gói `W2A1`, AAD và chống hạ cấp

Mỗi tệp mã hoá trên đĩa tuân theo cấu trúc nhị phân chính xác (`DO_DAI_DAU_TEP + DO_DAI_TAG = 17 + 16 = 33 byte` tối thiểu):

```text
+------------+--------------+---------------+------------------------------------+
| b"W2A1"    | b"\x01"      | nonce         | ciphertext || AES-256-GCM tag      |
| 4 byte     | 1 byte       | 12 byte       | N byte + 16 byte tag               |
+------------+--------------+---------------+------------------------------------+
```

- **Thuật toán**: AES-256-GCM với nonce 12 byte ngẫu nhiên CSPRNG mỗi lần ghi.
- **AAD (Additional Authenticated Data)**: đường dẫn tương đối kiểu POSIX (dấu `/`) của tệp so với thư mục gốc `WEB2API_DATA` (mã hoá UTF-8), ví dụ:
  - `admin_key`
  - `bi_mat/<ten>.json`
  - `bi_mat/mo-dun/<id>/<ten>.json`
  - `bi_mat/phien/<id>/<tk>.json`
  - `bi_mat/2fa/u_<user_id>.json`
- **Chống symlink**: trước khi đọc/ghi dưới `bi_mat/`, kiểm tra toàn bộ chuỗi đường dẫn từ `bi_mat/` tới tệp đích không có thành phần nào là symlink (`lstat`).
- **Chống hạ cấp**:
  - Tệp bắt đầu bằng `b"W2A1"` mà thiếu khoá chính, phiên bản khác `0x01`, độ dài `< 33 byte`, hoặc giải mã/kiểm AAD thất bại → trả lỗi `KhoHong` (tuyệt đối không coi là tệp rỗng và không ghi đè).
  - Tệp **không** bắt đầu bằng `b"W2A1"` khi **đã có khoá chính** → từ chối với `KhoHong` (chống hạ cấp về bản rõ), **trừ khi** `WEB2API_CHO_DOC_RO=1` và `WEB2API_BAT_BUOC_MA_HOA` không bật.
- **Ghi nguyên tử**: tạo tệp tạm trong cùng thư mục với quyền `0600` (`O_CREAT | O_EXCL` hoặc `fchmod(0600)` trước khi ghi), tạo các thư mục cha dưới `/data` với quyền `0700`, `flush` + `fsync`, rồi `rename` nguyên tử.

### 3. `admin_key` (`app/xac_thuc.py`)

- Ưu tiên biến `WEB2API_ADMIN_KEY` (trim, không rỗng).
- Nếu không đặt, đọc `<WEB2API_DATA>/admin_key` (kiểm tra `stat` để cache theo `(dev, ino, size, mtime_ns)`):
  - Nếu tệp bắt đầu bằng `b"W2A1"`: giải mã bằng `W2A1` với AAD = `"admin_key"`.
  - Nếu tệp dạng rõ (triển khai cũ): đọc UTF-8, và nếu đã cấu hình khoá chính thì tự di trú ghi lại thành gói `W2A1` quyền `0600` (lỗi ghi khi di trú chỉ log cảnh báo, không làm sập xác thực).
  - Nếu tệp chưa tồn tại: sinh 32 byte ngẫu nhiên base64url (43 ký tự), mã hoá `W2A1` nếu có khoá chính, tạo nguyên tử với `O_WRONLY | O_CREAT | O_EXCL` mode `0600`, log đường dẫn tệp (không bao giờ in giá trị khoá).

### 4. `khoa_khach.json` (`app/khoa_khach.py`)

- Đường dẫn: `<WEB2API_DATA>/khoa_khach.json` (quyền `0600`, không mã hoá `W2A1` vì không chứa khoá thô mà chỉ chứa băm SHA-256).
- **Schema JSON**:
  ```json
  {
    "khoa": [
      {
        "id": "kk_...",
        "nhan": "...",
        "bat": true,
        "pham_vi": ["*"],
        "tao_luc": "2026-12-18T00:00:00+00:00",
        "dung_cuoi": null,
        "so_luot": 0,
        "bam": "<64 ký tự hex thường SHA-256>",
        "bam_cu": "<tuỳ chọn, 64 ký tự hex thường>",
        "cu_het_han": "<tuỳ chọn, ISO-8601>",
        "het_han": "<tuỳ chọn, ISO-8601>",
        "chu_id": "<tuỳ chọn, id người dùng>"
      }
    ]
  }
  ```
- **Khoá thô & băm**: sinh dạng `w2a_<43 ký tự token_urlsafe(32)>`; lưu `bam` là SHA-256 hex thường 64 ký tự (`[0-9a-f]{64}`); so khớp bằng so sánh thời gian hằng (`subtle::ConstantTimeEq`).
- **Xoay khoá**: khi xoay, `bam` cũ chuyển sang `bam_cu` kèm `cu_het_han` (mặc định 7 ngày, tối đa 30 ngày, `0` = hết hạn ngay). Khi so khớp kiểm cả `bam` lẫn `bam_cu` (nếu `cu_het_han` còn ở tương lai; nếu không thì vẫn chạy so sánh giả với `b"0"*64` để giữ thời gian hằng).
- **Chính sách chủ & tự tắt**:
  - `het_han` đã qua hoặc sai định dạng → khoá coi như `bat = false` (đóng khi lỗi).
  - `WEB2API_KHACH_TU_TAT_NGAY > 0`: nếu `now - (dung_cuoi || tao_luc) > N ngày` → `bat = false`.
  - Nếu có `chu_id`: tra `nguoi_dung.json`; chủ không tồn tại, bị tắt hoặc kho người dùng hỏng → `bat = false` (đóng khi lỗi); ngược lại `pham_vi` hiệu lực = giao giữa `pham_vi` của khoá và `tran_pham_vi(chu)` (`["*"]` với `admin`, `pham_vi_toi_da` với `user`).
- **Thu hẹp phạm vi & khả năng nguy hiểm**:
  - Header `X-Web2api-Scope` hoặc `X-Scope` (phân cách dấu phẩy) chỉ được thu hẹp trong trần `pham_vi` hiệu lực; mở rộng → `403 insufficient_scope`.
  - Phạm vi `*` (và `*@<module>`) **không** bao gồm khả năng nguy hiểm (`la_kha_nang_nguy_hiem`: các mục `KHA_NANG_NGUY_HIEM`, hậu tố `:ghi`, tiền tố `gui:`, `gui_ra:`, `trinh_duyet:`, `trinh_duyet_`, `chay_ma`, `chay_ma:*`, khả năng nằm trong `manifest.nguy_hiem` hoặc vắng trong catalog); những khả năng này phải được cấp đích danh.
- **Kho hỏng → 503 có chọn lọc**: khi `khoa_khach.json` tồn tại nhưng hỏng/sai cấu trúc, chỉ trả `503 guest_key_store_unreadable` (và **không** tính lỗi rate-limit IP) nếu chuỗi Bearer khớp regex `^w2a_[A-Za-z0-9_-]{43}$`; chuỗi dạng khác vẫn đi vào bộ đếm sai xác thực bình thường để tránh dò `admin_key`.
- **Trần đồng thời & đồng bộ đĩa**:
  - `WEB2API_KHACH_DONG_THOI` (mặc định `4` mỗi khoá khách) và `WEB2API_V1_DONG_THOI_TOAN_CUC` (mặc định `32` toàn `/v1`); vượt → `429 rate_limit_exceeded` + `Retry-After: 1`. (Giữ slot bằng RAII guard trong Rust để giải phóng đúng lúc cả khi stream kết thúc, lỗi hoặc client ngắt kết nối.)
  - `so_luot` và `dung_cuoi` cập nhật trong RAM ở đường nóng và flush định kỳ 5 giây + khi shutdown (chỉ ghi nếu tệp trên đĩa chưa bị đổi từ ngoài).

### 5. `nguoi_dung.json` (`app/nguoi_dung.py`)

- Đường dẫn: `<WEB2API_DATA>/nguoi_dung.json` (quyền `0600`).
- **Định dạng băm mật khẩu**: `scrypt$14$8$1$<muối b64 chuẩn>$<băm b64 chuẩn>` (`N = 2^14 = 16384`, `r = 8`, `p = 1`, `dklen = 32`, muối 16 byte). Độ dài mật khẩu hợp lệ: `12..=128` ký tự.
- **Bảo vệ RAM & timing**:
  - Tính `scrypt` trong `tokio::task::spawn_blocking` được bảo vệ bởi **semaphore 2** (chống tràn RAM container; tổng chờ + đang chạy tối đa `WEB2API_DANG_NHAP_HANG_CHO_TOI_DA`, mặc định 16, vượt → `429 Retry-After: 1`).
  - Khi sai tên đăng nhập, tài khoản bị khoá hoặc bị tắt, hoặc mật khẩu dài hơn 128 ký tự → vẫn chạy **1 lượt `scrypt` giả** với muối `b"\x00"*16` để giữ thời gian đáp ứng đồng nhất.
- **Khoá sai liên tiếp**: khoá tạm tên đăng nhập khi sai `WEB2API_DANG_NHAP_SAI_TOI_DA` lần (mặc định `5`) trong cửa sổ `WEB2API_DANG_NHAP_KHOA_PHUT` phút (mặc định `15`), cùng ngưỡng toàn cục `WEB2API_DANG_NHAP_TOAN_CUC_SAI_TOI_DA` (mặc định `50`).
- **Bất biến**: luôn tồn tại ít nhất 1 `admin` đang bật (`bat = true`); tệp hỏng → `503 user_store_unreadable` (đóng khi lỗi, không mở lại `/api/thiet-lap`).

### 6. `phien_web.json` (`app/phien_web.py`)

- Đường dẫn: `<WEB2API_DATA>/phien_web.json` (quyền `0600`), tối đa `5` phiên mỗi `nguoi_dung_id` (vượt trần thu hồi phiên có `dung_cuoi` cũ nhất).
- **Token & CSRF**:
  - Token phiên và token CSRF đều là `secrets.token_urlsafe(32)` — đúng **43 ký tự `[A-Za-z0-9_-]`** (`DANG_TOKEN`). Đầu vào sai định dạng bị loại trước khi băm/so sánh (không bao giờ gây 500).
  - Chỉ lưu `bam = sha256_hex(token)` trong `phien_web.json`. `dung_cuoi` chỉ flush ra đĩa khi đã cũ ≥ `60` giây (`GHI_DUNG_CUOI_GIAY`).
  - Hết hạn 2 lớp: nhàn rỗi `WEB2API_PHIEN_WEB_RANH_GIO` (mặc định `8` giờ) và tuyệt đối `WEB2API_PHIEN_WEB_TOI_DA_NGAY` (mặc định `7` ngày).
- **Cookie & CSRF**:
  - Qua HTTPS (trực tiếp, hoặc `X-Forwarded-Proto: https` khi `WEB2API_TIN_PROXY=1`, hoặc khớp host của `WEB2API_PUBLIC_URL` dùng `https://`): đặt cookie `__Host-w2a_phien` với `HttpOnly; SameSite=Strict; Path=/; Secure` (không `Domain`, không `Max-Age`). Trên HTTP thường: đặt `w2a_phien` với `HttpOnly; SameSite=Strict; Path=/`.
  - Mọi `POST`/`PUT`/`PATCH`/`DELETE` xác thực bằng cookie bắt buộc mang header `X-CSRF-Token` khớp với trường `csrf` của phiên (so sánh thời gian hằng; Bearer token được miễn).
- **Step-up (`WEB2API_STEPUP_GIAY`)**: cửa sổ xác nhận lại mật khẩu/2FA cho thao tác quản trị nguy hiểm qua phiên web, mặc định `900` giây (15 phút); Bearer `admin_key` được miễn.

### 7. Các kho bí mật & tệp cấu hình khác trong `/data`

| Đường dẫn dưới `<WEB2API_DATA>` | Quyền | Mã hoá `W2A1`? | Nguồn quản lý & vai trò |
|---|---|---|---|
| `bi_mat/<ten>.json` | `0600` (`bi_mat/` `0700`) | Có (khi có khoá chính) | `app/kho.py`: bí mật cấu hình module (`<id>.json`), `_nguon_git.json`, `danh_tinh.json` |
| `bi_mat/mo-dun/<id>/<ten>.json` | `0600` | Có (khi có khoá chính) | `app/ham_khoa.py::KhoRieng`: kho bí mật cô lập từng module |
| `bi_mat/phien/<id>/<tk>.json` | `0600` | Có (khi có khoá chính) | `app/ham_khoa.py::KhoRieng` & `app/phien.py`: cookie/token phiên tài khoản module |
| `bi_mat/_tai_khoan_da_luu.json` | `0600` | Bắt buộc (`yeu_cau_ma_hoa=True` khi có bí mật đăng nhập) | `app/kho_tai_khoan.py`: kho tài khoản đã lưu (mật khẩu, cookie, token, TOTP) |
| `bi_mat/_tu_dang_nhap_lai.json` | `0600` | Có | `app/kho_tai_khoan.py`: công tắc bật/tắt tự đăng nhập lại |
| `bi_mat/_tai_khoan_da_luu_trang_thai.json` | `0600` | Có | `app/kho_tai_khoan.py`: trạng thái các đường dùng (`het_han_muc`, `can_dang_nhap_lai`...) |
| `bi_mat/_tai_khoan_da_luu_ket_qua_dang_nhap.json` | `0600` | Có | `app/kho_tai_khoan.py`: kết quả lượt đăng nhập gần nhất |
| `bi_mat/2fa/u_<user_id>.json` | `0600` | Có | `app/xac_thuc_2fa.py`: bí mật TOTP 160-bit Base32, `moc_buoc_cuoi`, 10 băm mã khôi phục |
| `bi_mat/khoa_van_tay` | `0600` | Không (32 byte thô CSPRNG) | `app/khoa_khach.py`: khoá HMAC tính `van_tay` 16 ký tự hex đầu của khoá khách |
| `bi_mat/khoa_url_ky` | `0600` | Không (32 byte thô CSPRNG) | `app/url_ky.py`: khoá HMAC-SHA256 ký URL media/stream `/m/<id>/api/stream/<ve>` |
| `modules.json` | `0644` | Không (bí mật đã che `…abcd`) | `app/kho.py`: cấu hình công khai của các module có mã đã cài |
| `tu_xa.json` | `0644` | Không (chỉ lưu tên header, giá trị ở `bi_mat/`) | `app/kho.py`: danh sách module từ xa / nút GPU |
| `model.json` | `0644` | Không | `app/kho.py`: cấu hình bật/tắt & mặc định model theo module |
| `model_so.json` | `0644` | Không | `app/lam_moi_model.py`: sổ model đã làm mới và thời điểm cập nhật |
| `combo.json` | `0600` | Không | `app/kho.py`: định nghĩa các combo định tuyến dự phòng |
| `dia_chi.json` | `0644` | Không | `app/kho.py`: địa chỉ công khai `{"url": "..."}` |
| `thiet_bi.json` | `0600` | Không | `app/thiet_bi.py`: ghi đè mức độ rủi ro thực thể thiết bị |
| `phe_duyet.json` | `0600` | Không | `app/thiet_bi.py`: hàng chờ phê duyệt hành động nguy hiểm |
| `so_thiet_bi.json` | `0600` | Không | `app/so_thiet_bi.py`: sổ MAC thiết bị mạng LAN & đích báo |
| `kenh_vao.json` | `0600` | Không | `app/kenh_vao.py`: sổ phân quyền người gửi của cổng tin vào |
| `cho_duyet_quyen.json` | `0600` | Không | `app/kho.py` & `app/so_module.py`: bản cập nhật module chờ duyệt quyền (chống rug-pull) |
| `nhat_ky/` | `0700` / tệp `0600` | Không (có chuỗi băm HMAC chống sửa) | `app/nhat_ky.py`: các tệp nhật ký JSON Lines xoay vòng |

### 8. Bảng crate mật mã, thời gian và truyền tải đề nghị duyệt cho các pha tiếp theo

> [!NOTE]
> Các crate dưới đây chưa thêm vào `Cargo.toml` nào; người điều phối sẽ rà soát từng crate (ưu tiên RustCrypto thuần, không OpenSSL/C-linking) trước khi đưa vào `Cargo.lock` ở các pha triển khai.

| Crate | Mục đích sử dụng trong `may-chu` | Khớp với hành vi Python |
|---|---|---|
| `sha2` | SHA-256 cho `khoa_khach`, `phien_web`, CSP `<script>` động, băm nhật ký | `hashlib.sha256` |
| `aes-gcm` | Mã hoá/giải mã gói `W2A1` (AES-256-GCM + AAD tương đối POSIX) | `cryptography...AESGCM` |
| `base64` | Giải mã/mã hoá `WEB2API_KHOA_CHINH`, token `urlsafe`, muối/băm `scrypt`, CSP digest | `base64.b64encode/urlsafe_b64decode` |
| `subtle` | So sánh thời gian hằng (`ConstantTimeEq`) cho Bearer, băm khoá, CSRF, TOTP, HMAC | `hmac.compare_digest` |
| `scrypt` | Băm & xác minh mật khẩu `scrypt$14$8$1$...` trong `nguoi_dung.json` | `hashlib.scrypt(..., n=16384, r=8, p=1, dklen=32)` |
| `chrono` | Phân tích/so sánh thời gian ISO-8601 UTC (`het_han`, `cu_het_han`, `dung_cuoi`, `tao_luc`) | `datetime.fromisoformat(..., tz=timezone.utc)` |
| `hmac` | Tính HMAC-SHA256 (`van_tay`, `url_ky`, xác thực webhook) và HMAC-SHA1 (TOTP RFC 6238) | `hmac.new` |
| `rand` | Sinh nonce 12 byte, token 32 byte, muối 16 byte, ID ngẫu nhiên (CSPRNG `OsRng`) | `secrets.token_*` |
| `zeroize` | Xoá sạch khoá chính, khoá thô, mật khẩu, cookie tạm khỏi RAM sau khi dùng (`BiMatTam`) | `BiMatTam.xoa()` |
| `futures-util` | Điều phối stream đa luồng, `Stream` adapter và ghép sink/stream WebSocket | `asyncio` streams |
| `tokio-tungstenite` | Máy khách/proxy WebSocket cho `/novnc/s/{phien}/websockify` và driver WS (`grok-web`, `muse2api`) | `websockets` |

---

### 9. Lệnh khôi phục quản trị (`src/khoi_phuc_quan_tri.rs`, bản Rust của `app/khoi_phuc_quan_tri.py`)

Mất mật khẩu hoặc thiết bị 2FA của admin thì người vận hành vào máy chủ chạy
`web2api-may-chu khoi-phuc-quan-tri dat-lai-mat-khau [--ten <tên>] [--mat-khau-stdin]` hoặc
`web2api-may-chu khoi-phuc-quan-tri tat-2fa [--ten <tên>]` (tên tệp chạy tuỳ cách đóng gói; trong container:
`docker exec -it -u <người dùng của máy chủ> <container> <tệp chạy> khoi-phuc-quan-tri …`).
Không có đường web tương đương (test `khong_co_duong_web_goi_toi` ghim: chỉ `main.rs` gọi tới mô-đun). Đặt lại mật khẩu
thì bật lại tài khoản, tắt 2FA và thu hồi phiên đăng nhập web của admin đó; `tat-2fa` cũng thu hồi phiên web. Kho phiên
hỏng thì dừng trước khi đổi gì; mật khẩu tự sinh in ra stdout một lần ngay khi đã đổi, không vào nhật ký. Muốn tự đặt mật khẩu
thì thêm `--mat-khau-stdin` và đưa mật khẩu qua đầu vào chuẩn, không gõ vào dòng lệnh. Máy chủ và lệnh này dùng chung khoá
tệp `.khoa-kho-web.lock`; lệnh vẫn chờ 1 giây rồi đọc lại kho, gặp bản máy chủ cũ ghi đè thì báo lỗi để chạy lại.
Mỗi lần dùng ghi một dòng kênh `quan_tri`. Mã thoát 0 xong; 2 lỗi dự kiến (sai cú pháp, không có hoặc nhiều admin mà thiếu
`--ten`, mật khẩu yếu, không đọc được thư mục dữ liệu, bị ghi đè); 1 lỗi bất ngờ (không in được kết quả). Không chạm được:
phiên màn hình trình duyệt từ xa (noVNC) và khoá đăng nhập sai, vì nằm trong bộ nhớ tiến trình máy chủ; lệnh nói rõ điều
này ở kết quả, nghi bị chiếm thì khởi động lại máy chủ. Chạy bằng đúng người dùng của tiến trình máy chủ
(`docker inspect --format '{{.Config.User}}' <container>`): chạy bằng root khi máy chủ chạy bằng uid khác sẽ ghi lại tệp
kho thuộc root, máy chủ không đọc được nữa.

## (c) Hệ module KHÔNG Python

Hiện tại `modules/` có **47 thư mục module** (theo khảo sát thực tế):
- **Nhóm AI (`loai: "ai"`, 24 module):** `anh-ai`, `antigravity`, `chatgpt-web`, `chay-ma`, `claude-web`, `dich`, `doc-ma-hop-thu`, `gemini-api`, `gemini-web`, `grok-api`, `grok-web`, `ho-so-google`, `may-dang-nhap`, `muse`, `muse2api`, `nhaptaikhoan`, `openaicodex`, `register`, `thuthach`, `tro-ly`, `tro-ly-giao-vien`, `tuvanhanh`, `van-phong`, `vnc-xa` *(lưu ý: `van-phong`, `chay-ma`, `may-dang-nhap`, `vnc-xa`, `dich`, `doc-ma-hop-thu`, `ho-so-google`, `nhaptaikhoan`, `register`, `thuthach`, `tro-ly`, `tro-ly-giao-vien`, `tuvanhanh` đều khai `"loai": "ai"` trong `manifest.json`)*
- **Nhóm Nhà / Thiết bị (`loai: "nha"` / `"thiet_bi"`, 10 module):** `adguard`, `cameranha`, `home-assistant`, `khoa-cua`, `maytram`, `mikrotik-routeros`, `mqtt`, `nhin-nha`, `tuya`, `zte-e2633` *(4 `"thiet_bi"` + 6 `"nha"`)*
- **Nhóm Tiện ích (`loai: "tien_ich"`, 13 module):** `chitieu`, `doc-viettat`, `email`, `facebook`, `hoa-don`, `lich-ics`, `nha-tien-ich`, `rclone`, `telegram-bot`, `tien-ich-doi-song`, `youtube`, `zalo-bot`, `zalo-ca-nhan` *(13 mục)*.
*(Tổng: 24 + 10 + 13 = **47 module**.)*

Để loại bỏ tiến trình Python khỏi container lõi `web2api`, có 3 phương án kiến trúc cần đặt lên bàn cân.

### 1. So sánh 3 phương án kiến trúc cho 47 module

*Ghi chú minh bạch: các số liệu dưới đây là **ước lượng kiến trúc** (chưa đo thực tế sau biên dịch/tải).*

| Tiêu chí | Phương án 1: Biên dịch sẵn module Rust vào lõi (`Cargo features` + `trait Module`) | Phương án 2: Plugin WASM/WASI (`wasmtime` + Component Model / `wasi-http`) | Phương án 3: Tiến trình con / dịch vụ độc lập (sidecar HTTP hoặc Unix socket) |
|---|---|---|---|
| **RAM tăng thêm (ước lượng)** | **~1–3 MB** tổng cộng cho các module thuần HTTP/JSON (dùng chung allocator, `reqwest::Client` pool và Tokio runtime của lõi) | **~20–50 MB** cho runtime `wasmtime` + mỗi instance module nạp thêm **~2–8 MB** (bộ nhớ tuyến tính tách biệt, 47 module cùng bật có thể tốn thêm 100–250 MB) | **0 MB trong lõi**; mỗi sidecar ngoài tốn **~15–30 MB** (Rust sidecar) hoặc **~40–100 MB** (Python/Node sidecar chuyên biệt khi còn dùng) |
| **Cập nhật module không dựng lại lõi** | **Không** (phải biên dịch lại binary `may-chu` và phát hành ảnh lõi mới; chỉ bật/tắt cấu hình động qua `/data/modules.json`) | **Có** (tải file `.wasm` + `manifest.json` từ git, kiểm SHA + `quyen_module.py` rồi nạp nóng) | **Có** (cập nhật container/binary sidecar độc lập; đăng ký qua `tu_xa.json` / cấu hình socket) |
| **Bảo mật (cô lập bộ nhớ & kiểm duyệt quyền `quyen_module.py`)** | Không có ranh giới bộ nhớ OS giữa module và lõi (`unsafe` nếu lọt có thể đọc RAM lõi); **tuy nhiên** `rustc` kiểm an toàn bộ nhớ lúc biên dịch, không có nạp mã động từ mạng nên loại bỏ bề mặt tấn công rug-pull qua Git; vẫn giữ phân quyền phạm vi & kiểm `quyen_module` cho cấu hình/manifest | **Tốt nhất về sandbox**: cô lập bộ nhớ tuyến tính từng module, cấp capability mạng/FS tường minh theo `quyen_module.py` (`tai_nguyen.mang_ra`, `duong_module`); nhưng WASI HTTP/WebSocket streaming và TLS fingerprint hiện chưa hoàn chỉnh cho các giao thức đặc thù | **Tốt nhất ở cấp tiến trình/container**: tiến trình/container riêng (`cap_drop: ALL`, `read_only`, không thấy khoá chính `/run/web2api/khoa-chinh`, chỉ nhận cấu hình của riêng mình); lõi áp SSRF/IP pinning và trần byte ở biên HTTP |
| **Công sức chuyển đổi & bảo trì 47 module** | **Rất cao** nếu ôm cả 47 module ngay (nhiều module dùng giao thức lạ hoặc phụ thuộc nặng: `curl_cffi` TLS fingerprint, Noise XX + protobuf `muse2api`, `yt-dlp`/`deno`, IMAP, MQTT, RouterOS nhị phân) — ước tính 10–16 tuần | **Cực kỳ cao**: phải port cả 47 module sang Rust/WASM **VÀ** không dùng được `curl_cffi`/OS sockets thô (`tuya` LAN TCP 6668, `mikrotik-routeros` TLS 8729, IMAP `993`, `mqtt` TCP `1883`) vì WASI không hỗ trợ raw TCP/TLS tùy biến trơn tru — dễ tắc ở biên kỹ thuật | **Thấp–trung bình**: lõi `may-chu` chỉ giữ 1 giao thức sidecar chuẩn (mở rộng `tu_xa.json` cho AI + `thiet_bi`/`kenh_ra`/`duong_module`); các module đặc thù hoặc còn giữ Python/Node tách dần ra sidecar khi cần, không chặn ngày cắt lõi Rust |

### 2. Khuyến nghị dứt khoát: Kiến trúc lai 2 tầng (Tầng lõi Rust theo trait + Tầng sidecar HTTP/Unix socket)

**Chọn phương án lai giữa Phương án 1 (Tầng 1 — lõi Rust) và Phương án 3 (Tầng 3 — sidecar độc lập). KHÔNG chọn WASM/WASI làm tầng chính ngay lúc này.**

#### Vì sao loại WASM/WASI ở giai đoạn hiện tại
1. **Rào cản giao thức mạng đặc thù:** Khoảng 1/3 module nhà/tiện ích không nói HTTP thuần (`tuya` dùng TCP 6668 nhị phân + AES-128-ECB, `mikrotik-routeros` dùng API nhị phân trên TLS 8729, `doc-ma-hop-thu` dùng IMAP SSL `993`, `mqtt` dùng TCP `1883`, `muse`/`muse2api` dùng WebSocket + Noise XX + protobuf, `grok-web`/`chatgpt-web` phụ thuộc `curl_cffi` giả lập TLS fingerprint trình duyệt). Component Model / `wasi-sockets` hiện tại chưa cung cấp tương đương ổn định, tạo rủi ro tắc tiến độ lớn.
2. **Chi phí RAM & độ phức tạp:** Mang `wasmtime` vào container lõi đi ngược mục tiêu lõi nhẹ **15–30 MB RSS** (mục g).

#### Thiết kế kiến trúc lai 2 tầng

```text
                       ┌─────────────────────────────────────────────┐
                       │           Lõi Rust: may-chu                 │
                       │  /v1/* · /api/* · /m/<id>/* · /mcp · web/   │
                       └───────────┬─────────────────────┬───────────┘
                                   │                     │
             Tầng 1: trait Module  │                     │ Tầng 2: Giao thức sidecar HTTP/UDS
             (biên dịch sẵn, bật   │                     │ (mở rộng tu_xa.json + cục bộ UDS 0600;
              theo /data, không    ▼                     ▼  cập nhật nóng không cần build lại lõi)
              gắn tên vào router)
     ┌───────────────────────────────┐     ┌───────────────────────────────────────────┐
     │ Driver chuẩn trong Rust       │     │ Container / tiến trình sidecar riêng      │
     │ - Driver OpenAI-compatible    │     │ - Bắt buộc: may-dang-nhap, youtube-phat,  │
     │   (chuyen-tiep-thuan-rs)      │     │   nhin-nha (+ tách modules/youtube)       │
     │ - Driver Gemini / Grok /      │     │ - Các dịch vụ phụ sẵn có: rclone, camera, │
     │   Codex / Telegram / Zalo Bot │     │   van-phong-office, chay-ma, trinh-duyet, │
     │ - Driver HA / AdGuard / Tuya /│     │   zalo-ca-nhan, gpu-node                  │
     │   MikroTik / MQTT / ICS / ... │     │ - Module web/TLS đặc thù (curl_cffi,      │
     └───────────────────────────────┘     │   Noise XX): gom vào 1 sidecar chuyên     │
                                           │   dụng nếu muốn tách khỏi binary lõi      │
                                           └───────────────────────────────────────────┘
```

**Nguyên tắc bất biến của Tầng 1 (giữ đúng tinh thần không hardcode tên module ở `app/kham_pha.py`):**
- Router `/v1/*`, `/api/*`, `/m/<id>/*` chỉ biết danh sách `Arc<dyn Module>` được đăng ký theo cấu hình trong `/data/modules.json` và `manifest.json` nhúng kèm (hoặc đặt trong `/data/modules/<id>/manifest.json`).
- **Tài khoản / API key / bật-tắt module vẫn 100% động lúc chạy** qua API quản trị và `/data`; chỉ việc *thêm mã driver hoàn toàn mới* mới cần đi qua Tầng 2 (sidecar) hoặc phát hành bản cập nhật ảnh lõi.
- Cargo features cho phép người dùng tự dựng ảnh tối giản (ví dụ chỉ bật driver AI + Home Assistant, tắt các driver không dùng).

#### Lộ trình phân loại 47 module hiện tại vào 2 tầng

| Nhóm phân loại | Số lượng | Các module thuộc nhóm | Cách vận hành khi cắt hoàn toàn Python ở lõi |
|---|---:|---|---|
| **Tầng 1A — Driver REST/JSON/SSE chuẩn (port sang Rust rất nhanh)** | 15 | `gemini-api`, `grok-api`, `openaicodex`, `dich`, `tro-ly`, `tro-ly-giao-vien`, `tuvanhanh`, `home-assistant`, `adguard`, `khoa-cua`, `telegram-bot`, `zalo-bot`, `facebook`, `chitieu`, `nha-tien-ich` | Biên dịch thành các module Rust sau `trait Module`, tái dùng `chuyen-tiep-thuan-rs` + `module-ai-rs` + `reqwest`. |
| **Tầng 1B — Driver thuần logic hoặc giao thức TCP/IMAP/MQTT/zip chuẩn** | 14 | `doc-viettat`, `thuthach`, `hoa-don`, `lich-ics`, `doc-ma-hop-thu`, `email`, `nhaptaikhoan`, `mikrotik-routeros`, `mqtt`, `tuya`, `zte-e2633`, `maytram`, `tien-ich-doi-song`, `register` *(`register` chỉ gọi HTTP tới `may-dang-nhap`/Inbucket + nhận diện HTML)* | Port sang Rust bằng các crate chuẩn (`rustls`/`tokio`, `rumqttc`/`quick-xml`/`zip`/`ical`) hoặc viết trực tiếp parser nhẹ không phụ thuộc thư viện nặng. |
| **Tầng 2A — Client mỏng trỏ tới sidecar đã có trong `dich-vu/`** | 10 | `may-dang-nhap`, `ho-so-google`, `vnc-xa`, `nhin-nha`, `van-phong`, `rclone`, `cameranha`, `chay-ma`, `zalo-ca-nhan`, `antigravity` | Client HTTP trong Rust cực mỏng (~200–400 dòng/module); mọi phần nặng (`patchright`, `ffmpeg`, `OfficeCLI`, `rclone`, `onnxruntime`, `zca-js`, `docker`) chạy ở container sidecar tương ứng trong `dich-vu/`. |
| **Tầng 2B — Cần tách `youtube` & xử lý nhóm web/TLS đặc thù** | 8 | `youtube`, `chatgpt-web`, `claude-web`, `gemini-web`, `grok-web`, `muse`, `muse2api`, `anh-ai` | - **`youtube`**: bắt buộc **tách/trả lại sang `dich-vu/youtube-phat`** (không giữ `yt-dlp`/`deno` trong container lõi).<br>- **`anh-ai`** (10 adapter ảnh + `Pillow`/`kiem_anh`): port sang Rust (`image` crate + `reqwest`) hoặc gọi sidecar ảnh.<br>- **5 module web (`chatgpt-web`, `claude-web`, `gemini-web`, `grok-web`, `muse`/`muse2api`)**: trước mắt có thể chạy qua **1 container sidecar `dich-vu/web-cau-noi`** (nơi giữ `curl_cffi` + Noise XX + protobuf) trong lúc port dần từng giao thức sang Rust (`tokio-tungstenite` + `snow` + `prost` + TLS client tương thích). |

*(Tổng đối chiếu: 15 + 14 + 10 + 8 = **47 module**.)*

---

## (d) Phục vụ giao diện web tĩnh `web/`

Thư mục `web/` gồm **17 tệp (~800 KB)**: `index.html`, `Dang-nhap.dc.html`, `Thiet-lap.dc.html`, `Studio.dc.html`, `Nha.dc.html`, `Doi-song.dc.html`, `Tac-pham.dc.html`, `He-thong.dc.html`, `He-thong-AI.dc.html`, `He-thong-Bao-mat.dc.html`, `He-thong-Module.dc.html`, `He-thong-Phien.dc.html`, `He-thong-Tich-hop.dc.html`, `He-thong-Tro-giup.dc.html`, `khung.css`, `khung.js`, `support.js`.

### 1. Phục vụ tĩnh và thứ tự router

- Dùng `tower_http::services::ServeDir::new(web_dir)` gắn ở **fallback cuối cùng** của router Axum (tương đương `app.mount("/", StaticFiles(directory=WEB))` tại `app/main.py:478`), sau mọi route `/health`, `/v1/*`, `/api/*`, `/m/*`, `/novnc/*`, `/mcp`, và `GET /`.
- `ServeDir` tự chuẩn hoá đường dẫn và chặn path traversal (`..`, symlink thoát thư mục gốc).
- **Thứ tự bắt buộc tại `/m/`**: route `/m/{id_}/api/stream/{ve}` và `/m/{id_}/api/{duong:path}` **phải đăng ký trước** `/m/{id_}/{*duong}` (tệp tĩnh tab web của module), khớp `app/main.py:451-452`; nếu đảo ngược thì route tĩnh sẽ nuốt mất API integration của module.
- **Thứ tự bắt buộc tại `/v1/`**: fallback `v1_khong_co` (`/v1` và `/v1/{*duong}`) **phải nằm ngay sau** các route hợp lệ của `/v1/*` để mọi đường `/v1` lạ trả `404 unknown_endpoint` (hoặc `405 Allow` khi sai phương thức), không để rơi xuống `ServeDir` trả 404/405 kiểu tĩnh.

### 2. Lớp middleware bảo mật khớp `app/tieu_de_bao_mat.py` và `app/main.py`

1. **Middleware ngoài cùng (`MiddlewareTieuDeBaoMat`):**
   - Gắn 3 tiêu đề bảo mật vào **mọi phản hồi HTTP** chỉ khi route chưa tự đặt:
     - `X-Content-Type-Options: nosniff`
     - `X-Frame-Options: DENY`
     - `Referrer-Policy: no-referrer`
   - *(Lưu ý: tuyến `/m/{id_}/{*duong}` tự đặt `X-Frame-Options: SAMEORIGIN` và CSP chặt không `unsafe-eval`, tuyến `/novnc/*` tự đặt CSP sandbox — middleware ngoài cùng không được ghi đè.)*
   - Với tệp tĩnh giao diện (`path == "/"` hoặc kết thúc bằng `.html`, `.js`, `.css` và **không** bắt đầu bằng `/m/`, `/api/`, `/v1/`): gắn `Cache-Control: no-cache` (nếu route chưa tự đặt `Cache-Control`) kết hợp sinh/kiểm `ETag` (hoặc `Last-Modified` do `ServeDir` cung cấp) để trình duyệt luôn kiểm lại phiên bản mới sau nâng cấp.
2. **Tính CSP động theo tệp HTML (`lay_csp_cho_duong_dan`):**
   - Chỉ gắn `Content-Security-Policy` cho đường dẫn HTML gốc (`/` → `index.html`, hoặc `/<ten>.html` khớp `^[A-Za-z0-9_.-]+\.html$` không có `..`, nằm trực tiếp trong `web/`). Không gắn CSP vào JSON API, `.js`, `.css`.
   - Khi đọc tệp HTML (cache theo `(path, mtime)` trong `RwLock<HashMap>`):
     - Trích mọi khối `<script>...</script>` không có thuộc tính `src=` và tính `'sha256-<base64>'` cho từng khối.
     - Trích mọi `<link rel="stylesheet" href="https://...">` (chỉ lấy `scheme == https`, có host, không `userinfo`/`@`) để đưa origin `https://<netloc>` vào `style-src`.
     - Sinh chính sách đầy đủ khớp `app/tieu_de_bao_mat.py:59-71`:
       `default-src 'self'; script-src 'self' 'unsafe-eval' 'sha256-...'; style-src 'self' 'unsafe-inline' https://...; font-src 'self' data: https:; img-src 'self' data: blob:; media-src 'self' blob: data:; connect-src 'self' blob:; object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'`
       *(Giữ `'unsafe-eval'` vì `web/support.js` khởi tạo Component dc-lite bằng `new Function`, và giữ `blob:` ở `connect-src` vì `Studio.dc.html` tải video qua blob.)*
3. **Chặn khoá khách trên `*.dc.html` (`MiddlewareChanKhoaKhachQuanTri`):**
   - Khi request tới `path.endswith(".dc.html")` (hoặc `/api/*` không nằm trong `la_duong_khoa_khach_duoc_goi`) mang `Authorization: Bearer <token>`:
     - Kiểm tra thời gian hằng xem `<token>` có phải `admin_key` không; nếu không phải, tra băm SHA-256 trong `khoa_khach.json`.
     - Nếu là khoá khách → trả ngay **`403 forbidden`** JSON chuẩn OpenAI và ghi nhật ký kênh `quan_tri`.
4. **Kiểm tra `Host` (`MiddlewareKiemTraHost`):** đứng trong vòng bảo vệ cho cả HTTP và WebSocket (`/health` từ loopback được miễn), từ chối `400` khi thiếu/trùng/hỏng `Host` và `421` khi đã cấu hình `WEB2API_PUBLIC_URL`/`dia_chi.json` mà `Host` không khớp (trừ IP literal và `localhost` / `*.localhost`).

---

## (e) Dịch vụ phụ gọi qua HTTP

### 1. Ba dịch vụ phụ bắt buộc giữ container riêng

| Dịch vụ (`dich-vu/`) | Công nghệ lõi (không port sang Rust) | Cổng mặc định & cấu hình đọc từ repo | Giao thức & xác thực với lõi Rust |
|---|---|---|---|
| `dich-vu/may-dang-nhap` | Python + `fastapi` + `uvicorn` + **`patchright` (1.63.0)** + Firefox/Chromium + `x11vnc`/noVNC (`supervisord`) | API nội bộ: **`8010`** (`expose: ["8010"]`, không publish mặc định); noVNC nội bộ: **`6080`**. Token tự sinh vào `/khoa/khoa-dich-vu` hoặc qua env | Module `may-dang-nhap` / `ho-so-google` / `khoi_phuc_phien` gọi HTTP + `Authorization: Bearer <khoá>`; proxy xem màn hình đi qua `/novnc` (cổng `6080`) |
| `dich-vu/youtube-phat` | Python + `fastapi` + **`yt-dlp` (>=2026.8.19) + `yt-dlp-ejs` + `deno` (2.9.7)** | **`YT_HOST=127.0.0.1`**, **`YT_PORT=8713`** (publish `-p 127.0.0.1:8713:8713`), dữ liệu tại `YT_DATA_DIR=/data` (`integration_token` `0600`, `hmac_key` `0600`) | Lõi/module gọi `http://127.0.0.1:8713/api/integration/*` với `Authorization: Bearer <integration_token>` và chuyển tiếp/ký URL stream cho loa (kể cả phần tách từ `modules/youtube`) |
| `dich-vu/nhin-nha` | Python + **`onnxruntime` (1.31.0) + `opencv-python-headless` (5.0.0.93)** + `numpy` + `pillow` (YOLO26 + SCRFD/ArcFace) | **`NHINNHA_HOST=127.0.0.1`** (trong container `0.0.0.0`), **`PORT=8703`** (publish `127.0.0.1:8703:8703`), bắt buộc `NHINNHA_KHOA` (≥ 24 ký tự) | Module `nhin-nha` gọi `GET /suc-khoe` và `POST /quet` kèm `Authorization: Bearer <NHINNHA_KHOA>`; dịch vụ không biết tên người (sổ khuôn mặt giữ ở `/data` của lõi) |

### 2. Tóm tắt các dịch vụ phụ khác trong `dich-vu/` (tổng 12 thư mục)

- **Chạy container riêng bên cạnh khi bật tính năng tương ứng:**
  - `dich-vu/trinh-duyet` (cổng API `8700`, noVNC `6100–6199`, Firefox + Marionette, Bearer `TRINH_DUYET_KHOA`)
  - `dich-vu/van-phong-office` (cổng `8701`, OfficeCLI v1.0.140 sandbox)
  - `dich-vu/rclone` (cổng `8702`, rclone v1.75.2 sandbox)
  - `dich-vu/chay-ma` (cổng `8703`, điều phối Docker run dùng-một-lần `--network none`)
  - `dich-vu/zalo-ca-nhan` (cổng `8703`, Node.js `zca-js` 2.1.2, Bearer `ZALO_KHOA`)
  - `dich-vu/camera` (cổng `8714`, `go2rtc` / RTSP / SDK loa, Bearer `CAM_KHOA`)
- **Chạy ở máy/công cụ ngoài hoặc cầu nối tuỳ chọn:**
  - `dich-vu/gpu-node` (chạy trên máy có NVIDIA GPU cho `nghe`/`thi-giac`/`tach-am`, nối qua `tu_xa.json`)
  - `dich-vu/antigravity-cau-noi` (cổng `8300`, cầu nối CLI Antigravity trên máy chủ)
  - `dich-vu/muse-web` (công cụ dòng lệnh CLI trên máy trạm, không phải daemon HTTP của lõi)

### 3. Hợp đồng gọi dịch vụ phụ từ lõi Rust

Mọi lời gọi HTTP/WebSocket từ `may-chu` (và các module Tầng 2) tới dịch vụ phụ hoặc `tu_xa.json` phải tuân thủ 5 hàng rào bắt buộc tương đương `app/tu_xa.py`, `app/chuyen_tiep.py::TransportGhimIp`, `app/novnc.py::ghim_dich`, `app/tai_url_khong_tin.py`:
1. **Chỉ mạng nội bộ / `127.0.0.1`:** dịch vụ phụ trong cùng máy chỉ nghe `127.0.0.1` (hoặc tên dịch vụ trong mạng Docker nội bộ không publish ra `0.0.0.0`). Đường đăng ký/gọi kiểm IP theo `kiem_ip_lan` hoặc `kiem_url_lan` (chặn IP công cộng/WAN khi là dịch vụ nội bộ, chặn link-local `169.254.0.0/16`, CGNAT `100.64.0.0/10`, multicast, unspecified, và IPv4 nhúng trong `6to4`/`Teredo`).
2. **Xác thực Bearer riêng đọc từ `bi_mat/`:** mỗi dịch vụ có khoá riêng (≥ 24 ký tự) lưu mã hoá `W2A1` trong `/data/bi_mat/`, **không bao giờ dùng `admin_key`** để gọi dịch vụ phụ, và bộ lọc log `che_log` che sạch header `Authorization`/token URL.
3. **Chống DNS rebinding bằng ghim IP:** phân giải DNS ngay trước khi kết nối, kiểm lại toàn bộ IP trả về qua hàm kiểm SSRF, sau đó tạo/chọn `reqwest::ClientBuilder::resolve(hostname, SocketAddr::new(pinned_ip, port))` (giữ nguyên `Host` và SNI TLS theo tên gốc); tuyệt đối không dựa vào kết quả phân giải từ lúc đăng ký.
4. **Cấm tự động chuyển hướng (`redirect::Policy::none()`):** không để HTTP client tự động đi theo `301`/`302`/`307`/`308` tới IP nội bộ khác hoặc hạ từ `https://` xuống `http://` (nếu cần hỗ trợ redirect như `tai_url_khong_tin.py` thì phải tự kiểm lại từng chặng ≤ 3 lần).
5. **Timeout & trần dung lượng thân phản hồi:** luôn đặt connect timeout, request timeout tổng (`WEB2API_PHAN_HOI_TOI_DA_GIAY`, mặc định `300s`), và đọc stream từng chunk cộng dồn để ngắt ngay với `502 upstream_too_large` nếu vượt `WEB2API_PHAN_HOI_TOI_DA_MB` (mặc định `32 MB`).

---

## (f) Kế hoạch chuyển từng bước (shadow → cắt hẳn Python)

Chiến lược chuyển đổi tuân theo mẫu **Strangler Fig**, giữ nguyên 100% dữ liệu `/data` và công tắc rollback ở proxy ngoài tại mọi thời điểm:

| Pha | Phạm vi & việc cần làm | Điều kiện kiểm tra trước khi sang pha kế |
|---|---|---|
| **Pha 0 — Chuẩn hoá thư viện & dựng khung `may-chu`** | - Thêm `feature = "python"` và tách `pub mod thuan` cho 6 crate trong `rust/*-rs` (giữ nguyên gate/diff/build extension cho Python).<br>- Tạo workspace crate `rust/may-chu` (Axum + Tokio + `tower-http`) phục vụ `GET /health` và bộ khung middleware (`MiddlewareTieuDeBaoMat`, `MiddlewareKiemTraHost`). | - `cargo test` toàn bộ workspace với `--no-default-features` và `--features python` đều xanh.<br>- Extension `.so` hiện tại của Python không bị vỡ test hồi quy nào. |
| **Pha 1 — Shadow đọc-chỉ `/v1/models` & `/v1/chat/completions`** | - `may-chu` đọc `/data` (mở khoá chính `W2A1`, `admin_key`, `khoa_khach.json`, `nguoi_dung.json`, `modules.json`, `model.json`, `combo.json`) ở **chế độ chỉ đọc**.<br>- Gửi nhân bản (shadow) hoặc replay cặp request/response trên `/health`, `/v1/models`, `/v1/chat/completions` (phần kiểm xác thực, chọn model, chuẩn hoá chat/SSE). | - Replay 100% khớp status, header, JSON/SSE byte-by-byte và `401`/`403`/`404`/`429` giữa Python và Rust trên bộ test trong kho.<br>- Chưa cắt lưu lượng thật vào `may-chu`. |
| **Pha 2 — Front-door `/v1/*` + proxy ngược `/api/*` về Python** | - Đưa `may-chu` ra làm cửa trước (front-door), nhận trực tiếp `/health`, `/v1/models`, `/v1/chat/completions` (và các `/v1/*` dùng `tu_xa` / driver Rust đã port).<br>- Các route `/api/*`, `/m/*`, `/novnc/*`, `/mcp`, `/` chưa port được proxy ngược về tiến trình Python nghe nội bộ trên `127.0.0.1` hoặc Unix socket quyền `0600` (Python lúc này chạy đúng 1 worker điều phối `NguonGit`/`SoModule`). | - Diễn tập `app record` / `app replay` khớp 100% status/header/body/stream/multipart và quyền trên đường proxy.<br>- Diễn tập rollback công tắc proxy ngoài về thẳng Python trong < 5 giây, không rớt dữ liệu `/data`. |
| **Pha 3 — Port toàn bộ `/api/*`, web auth, kho tài khoản, `nguon_git`, `novnc` WS, `thiet_bi`, `web/`** | - Port lần lượt theo nhóm:<br>  1. `web/` tĩnh + CSP động + `MiddlewareChanKhoaKhachQuanTri` + `dia_chi` + `nhat_ky`.<br>  2. Xác thực web (`/api/thiet-lap`, `/api/dang-nhap*`, `/api/dang-xuat`, `/api/toi/*`, `/api/nguoi-dung*`, `/api/bao-mat/*`, `2fa`, `scrypt`).<br>  3. `khoa_khach`, `combo`, `sao_luu`/`khoi_phuc`, `danh_tinh`, `kho_tai_khoan`, `tai_khoan_hang_loat`.<br>  4. `thiet_bi`, `phe_duyet`, `so_thiet_bi`, `kenh_vao`, `gui_ra`, `webhook`, `tri_thuc`, `cong_cu`, `cong_mcp`.<br>  5. `novnc` (vé, proxy HTTP, WebSocket `tokio-tungstenite`) và `duong_module` (`/m/<id>/api/...`).<br>  6. `nguon_git`, `lam_moi_model`, vòng nền `tu_lam_moi`/`lam_moi_jwt`. | - Bộ test tích hợp HTTP/WebSocket tương đương toàn bộ `test/test_web2api_*.py` chạy qua `may-chu` đạt 100%.<br>- Kiểm tra tải, huỷ stream (`aclose` tương đương), rò rỉ file descriptor/slot đồng thời, và kiểm SSRF/IDOR/CSRF/401/403. |
| **Pha 4 — Chuyển/tách hệ module & tách `modules/youtube`** | - Biên dịch các module Tầng 1A/1B vào `may-chu` sau `trait Module`.<br>- Chuyển các module Tầng 2A thành client HTTP mỏng nối 6 sidecar trong `dich-vu/`.<br>- **Tách `modules/youtube` ra khỏi tiến trình Python** để chạy qua sidecar `dich-vu/youtube-phat` (cùng `yt-dlp`/`deno`).<br>- Đưa 5 module web đặc thù (`chatgpt-web`, `claude-web`, `gemini-web`, `grok-web`, `muse`/`muse2api`) sang sidecar cầu nối tạm hoặc port hoàn chỉnh sang Rust. | - Không còn route hay module nào trong luồng phục vụ cần gọi về worker Python nội bộ.<br>- Chạy thử đủ 3 loại module (`ai`, `nha`/`thiet_bi`, `tien_ich`) với sidecar giả lập và container thật. |
| **Pha 5 — Cutover & xoá tiến trình Python khỏi container lõi** | - Cập nhật `Dockerfile` sang multi-stage build (builder Rust → runtime `distroless` / `debian:bookworm-slim` / `alpine` chỉ chứa 1 binary `may-chu`, `VERSION`, `web/`).<br>- Gỡ `uvicorn`, `fastapi`, toàn bộ runtime Python và `feature = "python"` khỏi container lõi.<br>- Giữ `requirements.txt` / worker Python ngoài lưu trữ lịch sử hoặc loại bỏ khỏi ảnh chạy chính thức. | - Container lõi khởi động chỉ có PID 1 là `may-chu`, kiểm `HEALTHCHECK /health` và đầy đủ smoke test trên volume `/data` thật (đã sao lưu trước khi cutover). |

### Quy trình rollback an toàn giữa các pha

1. **Không đổi định dạng `/data` cùng lượt cutover:** mọi tệp JSON và gói `W2A1` trong `/data` giữ nguyên schema trong suốt Pha 1–5.
2. **Công tắc proxy ngoài (Pha 1–4):** giữ listener Python sẵn sàng trên cổng/socket nội bộ; khi cần lùi, chuyển upstream ở reverse proxy ngoài về thẳng Python (không phụ thuộc biến môi trường từng đơn vị).
3. **Drain stream theo deadline:** khi rút lưu lượng khỏi `may-chu`, ngừng nhận kết nối mới, chờ các stream SSE/WebSocket/audio đang mở thoát hết trong deadline cấu hình rồi mới đóng, **không tự replay request ghi trạng thái** (`POST /v1/...`, `POST /api/gui/...`, `POST /api/thiet-bi/...`).
4. **Diễn tập sự cố trước cutover:** bắt buộc diễn tập cả 3 kịch bản: (a) `may-chu` chết/OOM, (b) sidecar phụ (`may-dang-nhap`, `youtube-phat`, `nhin-nha`) mất kết nối hoặc quá thời gian, (c) rollback nóng về ảnh Python cũ dùng lại nguyên volume `/data`.

---

## (g) Đo RAM mục tiêu

> [!NOTE]
> Các con số cho `may-chu` Rust dưới đây là **mục tiêu ước lượng kiến trúc (chưa đo thực tế)**; chỉ con số Python hiện tại được trích từ ghi chú cấu hình trong kho (`docker-compose.yml:76-77`).

| Chỉ số đo | Python hiện tại (`FastAPI + Uvicorn`) | Mục tiêu lõi Rust (`may-chu`, ước lượng) | Ghi chú |
|---|---:|---:|---|
| **RAM nhàn rỗi (RSS)** | **~100 MB** *(ghi chú thực tế tại `docker-compose.yml:76`; `mem_limit: 1g`)* | **15–30 MB RSS** *(ước lượng)* | Không có trình thông dịch CPython, không tải FastAPI/Starlette/Pydantic/nhiều module Python vào RAM |
| **RAM khi tải 10 kết nối đồng thời (SSE + `/api`)** | Chưa có số đo cố định trong repo *(ước lượng ~140–220 MB tuỳ module)* | **30–60 MB RSS** *(ước lượng)* | Đệm SSE giới hạn `WEB2API_SSE_DEM_TOI_DA_KB` (1 MiB/stream), phản hồi thường giới hạn `WEB2API_PHAN_HOI_TOI_DA_MB` (32 MB), semaphore scrypt giới hạn 2 luồng |
| **Kích thước ảnh container lõi** | Nền `python:3.13-slim` + pip packages | **~25–45 MB** *(ước lượng)* | Multi-stage build với `distroless`/`debian-slim` tối giản hoặc `musl` tĩnh + `web/` (~800 KB) |

### Bộ lệnh đo thật bắt buộc khi có binary `may-chu`

Khi hoàn tất Pha 0 / Pha 5 trên máy có toolchain Rust và Docker, phải đo thực tế đối chứng với Python bằng đúng các lệnh sau (không dùng số ước lượng thay cho số đo):

```bash
# 1. Đo RSS / VmHWM trực tiếp từ kernel Linux trong lúc chạy tải và lúc nhàn rỗi
grep -E '^(VmRSS|VmHWM|RssAnon|RssFile|Threads):' /proc/<pid>/status

# 2. Đo Peak RSS toàn vòng đời tiến trình cho một kịch bản khởi động + benchmark ngắn
/usr/bin/time -v ./target/release/may-chu --check-bench

# 3. Đo RAM container thực tế ở chế độ nhàn rỗi và dưới tải 10 kết nối đồng thời
docker stats --no-stream --format "table {{.Name}}\t{{.MemUsage}}\t{{.MemPerc}}\t{{.PIDs}}" web2api

# 4. Kiểm tra kích thước ảnh container lõi
docker images --format "table {{.Repository}}\t{{.Tag}}\t{{.Size}}" web2api
```

## Antigravity (`agy`) chạy thẳng trong máy chủ Rust

Module `antigravity` (`rust/may-chu/src/agy_cli.rs`) gọi lệnh `agy` trên chính máy chạy máy chủ, không qua cầu nối HTTP. Đăng ký khi tìm thấy tệp thực thi `agy` (`AGY_BIN` hoặc `PATH`) hay khi đặt `AGY_HOMES`.

**Không phải thêm tài khoản riêng.** Đăng nhập một tài khoản Google ở trang Tài khoản xong thì máy chủ nối luôn Antigravity bằng chính
phiên đó: chạy `agy login --no-browser` lấy địa chỉ, dịch vụ `may-dang-nhap` mở trong trình duyệt còn đang mở, đưa địa chỉ trả về lại
cho `agy`. HOME của mỗi tài khoản nằm trong `bi_mat/mo-dun/antigravity/` (quyền 0700, `agy` chạy trong sandbox của nó), danh sách ở
`tai_khoan.json` cùng thư mục. Nối hỏng thì phiên Gemini vẫn dùng được, kèm lý do. Xoá tài khoản thì HOME cũng bị xoá.
Tối đa 3 tài khoản cùng làm việc, còn lại chờ. Đã thử với tài khoản thật 23/12/2026: nối mất 12 giây, không bấm tay; lấy đủ model và
hạn mức. Chưa đo được câu trả lời thật vì tài khoản thử đã hết hạn mức tuần.

| Biến | Mặc định | Ý nghĩa |
|---|---|---|
| `AGY_HOMES` | *(rỗng)* | Khai tay thêm các HOME có sẵn, ngăn bằng `:`. Mỗi mục có thể kèm email để tự đăng nhập lại: `/srv/agy/acc1=ten@gmail.com` |
| `AGY_BIN` | `agy` | Tệp thực thi `agy` |
| `AGY_TOI_DA_DONG_THOI` | `4` | Trần số lượt `agy` chạy cùng lúc (mỗi tài khoản tối đa một lượt) |
| `AGY_HAN_GIO_S` | `300` | Thời gian tối đa `agy` im lặng trong một lượt; quá hạn thì giết cả nhóm tiến trình |
| `AGY_CHO_TAI_KHOAN_S` | `20` | Mọi tài khoản còn hạn mức đều bận thì chờ tối đa bấy nhiêu giây, quá thì `503 accounts_busy` |
| `AGY_PROMPT_TOI_DA_KB` | `120` | Trần hội thoại ghép (KiB); không nâng quá 120 |
| `AGY_GIU_BIEN` | *(rỗng)* | Tên biến môi trường thêm cho phép truyền xuống `agy` (mặc định chỉ `PATH`, `LANG`, `LC_*`, `TZ`, `USER`, proxy) |
| `AGY_TTL_MODELS_S` / `AGY_TTL_USAGE_S` | `3600` / `60` | Thời gian đệm danh sách model của từng tài khoản / hạn mức. Mỗi gói có model riêng: danh sách chung là phần gộp, model nào chỉ giao cho tài khoản có model đó |
| `AGY_MAY_DANG_NHAP_URL`, `AGY_MAY_DANG_NHAP_KHOA` | *(rỗng)* | Chỉ còn là ghi đè. Bình thường lấy chung cấu hình máy đăng nhập khai ở trang Module (đọc lúc khởi động); có đủ địa chỉ và khoá thì mới tự đăng nhập lại. Gọi qua client chung có chặn SSRF |
| `AGY_HAN_DANG_NHAP_S` / `AGY_NGHI_DANG_NHAP_S` | `240` / `600` | Hạn một lần tự đăng nhập / thời gian nghỉ trước khi thử lại cùng tài khoản |

Hành vi:
- **Hạn mức**: đọc bằng `agy -p /usage` (theo cấu trúc dòng «họ model ⇥ cửa sổ ⇥ N% ⇥ mốc ISO»), chọn tài khoản còn nhiều nhất cho họ model của yêu cầu. Mọi tài khoản cạn → `429` kèm `Retry-After` theo mốc reset.
- **Tự đổi tài khoản**: lượt hỏng thì hỏi lại `/usage` của tài khoản đó; thấy vừa cạn thì chạy lại ngay bằng tài khoản kế (chưa gửi byte nào cho khách).
- **Tự đăng nhập lại (không dán mã)**: lượt hỏng mà `agy login --status` báo chưa đăng nhập thì chạy `agy login --no-browser`, lấy URL OAuth, nhờ `may-dang-nhap` (`POST /v1/agy/onboard`, theo dõi `GET /v1/agy/{profile}/onboard-status`) mở URL bằng tài khoản đã lưu và trả URL callback `https://antigravity.google/oauth-callback?code=…&state=…`, đưa nó cho `agy`, kiểm lại bằng `agy login --status`, rồi chạy lại lượt. Mật khẩu và 2FA không đi qua máy chủ Rust (dịch vụ tự tra từ kho); cần người (mã 2FA, thử thách) thì dừng và báo đúng trạng thái.
- **Mã cấp quyền chỉ về một nơi**: dịch vụ đăng nhập từ chối địa chỉ có `redirect_uri` khác trang nhận của Antigravity, vì máy tự bấm đồng ý.
- Chưa có: stream từng khúc (đọc trọn rồi chia khúc).

## Đăng nhập web tự động (Gemini, Antigravity, Grok, Claude, ChatGPT, Muse)

Máy chủ Rust không chứa logic trình duyệt: nó gọi dịch vụ phụ `may-dang-nhap` (Bearer, khoá khai ở trang Module) theo
luồng chung `POST …/onboard` → hỏi `…/{hồ sơ}/onboard-status` → (`…/onboard-2fa-code`) → lấy kết quả. Mã nằm ở
`rust/may-chu/src/api_tai_khoan/may_dang_nhap.rs`; phần khác nhau giữa các trang là bảng `BANG_DUONG` (module sở hữu tài khoản ×
cách đăng nhập → đường, tiền tố hồ sơ, kiểu kết quả). Tên hồ sơ có băm của cả email (trừ Gmail) để hai email khác miền không dùng
chung phiên. Mỗi tài khoản một lượt tại một thời điểm; tài khoản bị xoá giữa lượt thì phiên vừa lấy bị bỏ, không lưu.

| Trang | Cách | Dịch vụ gọi | Lưu ở |
|---|---|---|---|
| Gemini | Google | `/v1/gemini-web/*` → `/cookies` | `bi_mat/gemini-web.json`, khoá `cookies` (thay đúng bản cũ của tài khoản); nối luôn Antigravity |
| ChatGPT | thẳng (mặc định) / Google | `/v1/openai-native/*` hoặc `/v1/chatgpt/*` | `bi_mat/chatgpt-web.json`, khoá `phien_dang_nhap_tu_dong`; token hết hạn thì không báo thành công; nối luôn Codex |
| Claude | Google / email + mã | `/v1/claude-web/*` (`onboard` hoặc `onboard-email`) | `bi_mat/claude-web.json`, khoá `phien_dang_nhap_tu_dong` |
| Grok | thẳng (mặc định) / Google | `/v1/grok-web/*`: đăng nhập ở `accounts.x.ai` rồi duyệt mã thiết bị của Grok CLI | phiên của Grok CLI trong `bi_mat/`, CLI tự gia hạn |
| Muse | thẳng (email Meta; mật khẩu và khoá OTP nếu có, không có mật khẩu thì trang gửi mã về email) | `/v1/muse-web/*` | `bi_mat/muse2api.json`, khoá `phien_dang_nhap_tu_dong` |

- Chạy khi giao diện gửi `module_id = may-dang-nhap` tới `POST /api/tai-khoan/da-luu/{id}/dang-nhap`, `…/ma-2fa`, `GET …/dang-nhap-trang-thai`.
  Module thực thi khác vẫn trả `502 chua_ho_tro`.
- **Dán nhiều tài khoản một lúc** (`POST /api/tai-khoan/dang-nhap-tu-dong/bat-dau`, hoặc `…/dang-nhap-hang-loat/bat-dau`): mỗi dòng
  `email|mật khẩu` hoặc `email|mật khẩu|khoá OTP`. Lưu hết trong một lần ghi rồi đăng nhập lần lượt ở nền; tài khoản hỏng không
  chặn tài khoản sau, đóng trang vẫn chạy. Dòng chỉ có email thì dùng mật khẩu đã lưu. Không nhận cookie dán tay. Mỗi lúc một
  lượt (409 `da_co_luot_chay`); bấm «Dừng» thì tài khoản đang đăng nhập dở vẫn chạy nốt, phần còn lại bỏ qua. Vì có ghi mật khẩu
  nên đòi xác nhận lại như khi lưu một tài khoản. «Đăng nhập tất cả» (`…/da-luu/dang-nhap-theo-module`) dùng chung lượt này.
- Chống dồn dập: tối đa 3 lượt/giờ cho mỗi tài khoản, một lượt đăng nhập Google tại một thời điểm, thử thách/captcha thì dừng `can_nguoi`.
- **Một tài khoản Google, nhiều nơi dùng.** Các nơi đăng nhập bằng cùng tài khoản Google dùng chung một hồ sơ trình duyệt, nên chỉ nhập mật
  khẩu Google một lần. Tài khoản ChatGPT, Claude, Grok, Muse không dùng Google thì đăng nhập thẳng bằng email và mật khẩu riêng.
- **Chrome không đăng nhập vào chính nó** (`--allow-browser-signin=false`). Để bật thì lần mở sau Chrome tự đăng xuất mọi phiên Google trên
  web, vì không có token cho trình duyệt. Đo 23/12/2026: có cờ này thì mở lại hồ sơ vẫn còn phiên, không phải nhập lại mật khẩu.
- **Mã xác nhận gửi về Gmail** thì dịch vụ mở hộp thư bằng chính phiên Google đó để đọc; hộp thư khác dùng module «Đọc mã xác minh từ Gmail».
- **Gặp ô xác minh là người** (Cloudflare, hCaptcha, chọn ảnh): máy không tích, không trả lời thay và không vượt. Trang được giữ nguyên;
  bấm «Theo dõi trực tiếp», trả lời trong màn hình đó rồi bấm «Kiểm tra lại». Phiên đã lưu dùng cho các lần sau. Cần đặt mật khẩu xem trình
  duyệt một lần ở «Bảo mật & người dùng».
- **Đo 23/12/2026 với tài khoản thật:** Gemini, Antigravity và Muse chạy trọn, không bấm tay. claude.ai xác nhận Google xong thì hỏi chọn ảnh,
  cần người. ChatGPT qua Google tới được OpenAI, nhưng tài khoản thử đã bị OpenAI vô hiệu hoá; máy báo đúng lý do (`tai_khoan_bi_khoa`) và thôi
  tự thử lại. grok.com chặn trình duyệt từ máy đã đo, kể cả khi người tự tích, nên Grok đi qua `accounts.x.ai`.
- **Grok cần người bấm Allow một lần cho mỗi tài khoản.** Máy đăng nhập được `accounts.x.ai`, nhưng bước Allow trả lời «Request could not be
  verified» với trình duyệt chạy trên máy chủ (đo 23/12/2026; không tên miền nào bị chặn). Bấm «Liên kết» ở tài khoản, mở địa chỉ hiện ra
  trên điện thoại hoặc máy tính rồi Allow; sau đó Grok CLI tự gia hạn phiên.
  Đo 23/12/2026 với tài khoản Free: phiên sống 6 giờ; gọi 11 giây sau lúc hết hạn vẫn trả 200 sau 8,9 giây và phiên có hạn mới thêm 6 giờ.
  **Trình duyệt trên máy chủ tự Allow được** (đo 23/12/2026, tài khoản gắn Google, 28 giây). Trước đó bốn lần hỏng với «Request could not be
  verified. We could not verify this browser»: dịch vụ khai User-Agent Windows trong khi trình duyệt chạy Linux, và bấm Allow trước khi trang
  kiểm tra xong. Đã bỏ khai sai và chờ trang xong mới bấm; sửa cùng lúc nên chưa biết chỗ nào là chính. Tài khoản dùng mật khẩu riêng của xAI
  còn gặp ô «Xác minh bạn là con người» ở bước mật khẩu: máy dừng cho người tích, hoặc dùng «Liên kết» bằng trình duyệt của người dùng.
- **ChatGPT có thể đòi thêm mã gửi về hộp thư** sau khi đã nhận mã 2FA. Giao diện nói rõ đang chờ mã nào. Tài khoản dùng Gmail thì thêm chính
  Gmail đó làm tài khoản Google, các lần sau máy tự đọc mã.

## Màn hình trình duyệt từ xa (`/novnc/*`)

`src/api_trinh_duyet/novnc.rs` thay phần `/novnc/*` của `app/novnc.py`. Mở bằng tab mới nên các đường này không có khoá quản trị;
thay vào đó: quản trị (đã xác nhận lại) xin vé dùng một lần trong 60 giây → trang có một nút → phiên 8 giờ nằm trong đường dẫn →
noVNC hỏi mật khẩu xem riêng. Trang noVNC chạy trong CSP `sandbox` nên không đọc được phiên web2api. Mở lượt xem mới, đóng hồ sơ,
đăng xuất hay `DELETE /api/trinh-duyet/phien` đều làm màn hình đang mở đứt ngay.

- Tối đa 4 màn hình cho một hồ sơ và `WEB2API_NOVNC_PHIEN_TOI_DA` (mặc định 16) trên cả máy chủ.
- WebSocket chỉ bắt tay rồi chuyển nguyên byte; máy chủ web2api không đọc nội dung màn hình.

**Trình duyệt riêng từng hồ sơ (module `vnc-xa`, `module_rust/vnc_xa.rs`).** Dịch vụ `dich-vu/trinh-duyet` giữ hồ sơ; máy chủ lo vé,
phiên xem và quyền. Cài xong thì trang tài khoản AI có nút «Đăng nhập tay».

- Mỗi lần mở, dịch vụ cấp một địa chỉ có tài khoản riêng. Máy chủ tách tài khoản đó thành `Authorization`, chỉ giữ trong RAM, không ghi
  nhật ký, không trả ra ngoài. Địa chỉ phải nằm trong mạng nhà và không kèm đường dẫn, nếu không thì `502`.
- Mở lại mà màn hình nằm ở cổng khác thì vé và phiên cũ bị thu hồi rồi mới cấp vé mới (bản Python trả `502`).
- Không nêu `loai` thì giữ loại của hồ sơ đang có, hồ sơ mới dùng Firefox (bản Python luôn mở Chromium, cookie không đọc lại được).
- «Lấy cookie sang module» đi qua đúng đường cài của trang Module: nhà cung cấp kiểm cookie, đạt mới lưu và dùng ngay.
  `da_them` là số cookie mới vừa được nhận. Chưa dùng được cho Gemini: dịch vụ chỉ lấy cookie của đúng `gemini.google.com`, còn cookie đăng
  nhập nằm ở `.google.com`. Với Gemini thì dùng đăng nhập tự động hoặc dán cả dòng Cookie.
- «Nhận làm tài khoản» và lượt đóng hồ sơ xem cookie Google của hồ sơ đã đóng để biết đã đăng nhập chưa. Chỉ nâng trạng thái, không hạ.
  Bản Python còn mở hẳn trình duyệt để kiểm khi không đọc được cookie; bản này báo `khong_kiem_duoc`.

## Đường nhận tệp bằng multipart (`/v1/audio/transcriptions`, `/v1/images/edits`)

Máy chủ Rust đọc `multipart/form-data` MỘT lần (`src/yeu_cau_tep.rs`) rồi mới chọn module theo `model`; module không tự
phân tích multipart. Thứ tự cổng: 401 → 405 (`Allow: POST`) → phạm vi toàn cục `nghe` / `anh_sua` (403) → trần thân
`WEB2API_THAN_TOI_DA_MB` (413, mặc định 25) → không phải multipart (415 `unsupported_media_type`) → multipart hỏng /
quá 20 tệp / quá 100 trường / trường chữ quá 1 MB / tên trường rỗng (400 `invalid_multipart`) → chọn module → phạm vi
theo module → module có khả năng (501 `capability_not_supported`) → kiểm tệp (400 `missing_file`, `too_many_files`,
`missing_prompt`, `invalid_value`) → chuyển tiếp. Tệp chỉ nằm trong RAM của một lượt, không ghi đĩa.

- **Nghe**: đúng một tệp `file`. **Sửa ảnh**: ≥ 1 tệp `image` (hoặc `image[]`), ≤ 1 tệp `mask`, `prompt` khác rỗng,
  `n` (nếu có) là số nguyên 1–10 viết dạng chuỗi.
- **Khác bản Python (có chủ ý):** tên trường khách gửi đi NGUYÊN VĂN tới module từ xa (`image[]`,
  `timestamp_granularities[]`). Máy chủ ngoài đời (OpenAI, Speaches…) khai đúng tên có hậu tố `[]`; bản Python bỏ hậu tố
  nên danh sách một phần tử có thể không được nhận. Chỉ khi kiểm (đếm tệp, tìm trường) mới coi `image[]` và `image` là một.
  Tên tệp được làm sạch (bỏ đường dẫn, ký tự điều khiển, dấu nháy; tối đa 120 ký tự).
- Module từ xa dùng chung đường chuyển tiếp với các đường JSON (`tuyen::gui_tu_xa`): cùng kiểm SSRF + ghim IP, cùng che
  khoá, cùng chuẩn hoá lỗi và giữ `Retry-After`. Mọi lượt qua đường này (trừ danh sách model) chiếm một chỗ trong hàng của
  module (`hang_doi_tu_xa.rs`, như `HangDoiDongThoi` bản Python): `gioi_han_dong_thoi` lượt cùng lúc (1–8, thiếu thì 1),
  lượt dư xếp hàng theo thứ tự đến, tối đa 64 chỗ chờ TỔNG trên mọi module và 30 s; quá thì 429 `rate_limit_exceeded` +
  `Retry-After: 30`. Lượt đang chờ trả tạm chỗ đồng thời chung của `/v1` (để một máy chậm không làm nghẽn nguồn khác) nhưng vẫn
  giữ thân yêu cầu, nên trần chờ tổng là thứ chặn bộ nhớ. Luồng SSE giữ chỗ tới khi hết luồng hoặc khách ngắt. Chưa có mạch ngắt như bản Python. Nhà cung cấp dựng sẵn nhận qua `NhaCungCapChat::goi_kha_nang_tep`
  (mặc định 501). Module Python cục bộ chưa có bản Rust vẫn trả 501 `not_yet_ported`.
- Thân đã đọc (sau trần `WEB2API_THAN_TOI_DA_MB`) được tách bằng `multer` trực tiếp, không qua extractor `Multipart` của axum:
  extractor đó áp lại trần mặc định 2 MB của axum nên ảnh sửa trên 2 MB từng bị trả `invalid_multipart`.
- Test: `tests/v1_tep.rs` (7 ca, đích giả ghi lại thân thô) và 5 test đơn vị trong `yeu_cau_tep.rs` (kể cả thân 3 MB).
- Dùng với máy chủ cộng đồng nói chuẩn OpenAI (Speaches cho nghe/đọc, TEI hoặc Infinity cho nhúng/xếp hạng): khai module
  từ xa trỏ tới chúng với `kha_nang` `nghe`/`noi`/`nhung`/`xep_hang` — không cần thêm mã vào lõi. Tên đường chính xác của
  từng dự án phải đối chiếu README/`/docs` của dự án đó trước khi viết tài liệu module (chưa kiểm).

## Stream chat từng khúc (`/v1/chat/completions`, `stream: true`)

Khách nhận từng sự kiện SSE ngay khi nguồn gửi, với nhà cung cấp dựng sẵn đi qua động cơ chuyển tiếp (`gemini-api`,
`grok-api`) và với module từ xa. `gemini-web`, `antigravity` và combo vẫn gom trọn rồi trả một lần.

- Đổi khoá hay trả lỗi có mã HTTP đúng chỉ xảy ra TRƯỚC byte đầu. Sau đó nguồn đứt, im quá `WEB2API_PHAN_HOI_TOI_DA_GIAY`
  giây hoặc vượt `WEB2API_PHAN_HOI_TOI_DA_MB` thì khách nhận sự kiện `{"error":{"code":"stream_interrupted"}}` và luồng
  đóng, không có `[DONE]`. Trần giây tính theo khoảng im lặng, không theo cả lượt.
- Nguồn im quá `WEB2API_SSE_GIU_GIAY` (mặc định 15) thì lõi chen `: keep-alive` giữa hai sự kiện.
- Có `tool_calls` mà nguồn báo `finish_reason: "stop"` thì đổi thành `"tool_calls"`, như bản Python.
- Lượt đang nhận chữ vẫn chiếm chỗ đồng thời; khách ngắt thì chỗ và kết nối tới nguồn được trả lại.

## `/v1/responses` (trò chuyện, gọi công cụ, stream)

`src/v1_responses.rs` dịch yêu cầu Responses sang một lượt `/v1/chat/completions` rồi dịch ngược, nên model nào trò
chuyện được thì dùng được ở đây, kể cả combo. Phạm vi khoá: `chat`.

- Nhận: `input` chuỗi hoặc danh sách (`message`, `function_call`, `function_call_output`, `reasoning` bị bỏ qua),
  `input_text`/`output_text`/`input_image` có `image_url`, `input_file` có `file_data`, `instructions`, `tools` loại `function`, `tool_choice`,
  `text.format`, `reasoning.effort`, `max_output_tokens`, `temperature`, `top_p`, `stream`.
- Trả 400 thay vì lặng lẽ bỏ: `previous_response_id`, `conversation`, `background`, `item_reference` (máy chủ không lưu
  hội thoại), công cụ khác `function`, ảnh hay tệp gửi bằng `file_id`.
- Nguồn đứt giữa chừng → `response.failed`; hết token → `response.incomplete`.
- **Khác bản Python:** bản Python chỉ nhận công cụ `image_generation` (vẽ ảnh); bản Rust chưa nhận công cụ đó (400
  `unsupported_tool`), vẽ ảnh dùng `/v1/images/generations`.
- Đã gọi thử bằng SDK `openai` 3.74.1 (Python) với nguồn giả; chưa thử với Codex CLI.

## Module `openaicodex` (trò chuyện bằng gói ChatGPT)

`src/codex/` là bản Rust của phần chat trong `modules/openaicodex`. Đọc và ghi cùng tệp tài khoản với bản Python
(`bi_mat/mo-dun/openaicodex/tai_khoan.json`), nên tài khoản đã đăng nhập dùng tiếp được. **Không chạy hai bản trên cùng
thư mục dữ liệu**: refresh token chỉ dùng một lần, hai bên cùng làm mới là mất phiên.

- Kho tài khoản hỏng thì không chạy và không ghi đè.
- Lưu tới 100 tài khoản, 3 tài khoản khoẻ làm việc, còn lại dự trữ (`be_tai_khoan.rs`). Hết hạn mức thì chuyển, tới giờ hồi (OpenAI cho biết) thì dùng lại.
  Phiên không làm mới được nữa thì ngừng dùng cho tới khi đăng nhập lại; lý do có trong lỗi 503 và trạng thái module.
- Model lấy từ OpenAI (`/backend-api/codex/models`) mỗi giờ. Đường này lọc theo phiên bản Codex nên máy chủ hỏi GitHub bản
  phát hành mới nhất một lần mỗi ngày.
- Xưng tên thật `originator: web2api`, không giả làm Codex CLI.
- Yêu cầu có `"chia_deu": true` thì mỗi lượt bắt đầu từ một tài khoản khoẻ khác nhau, dùng khi nhiều việc viết mã chạy cùng lúc. Lượt thường
  vẫn dùng một tài khoản tới khi lỗi hoặc hết lượt.
- **Tài khoản ChatGPT không trả phí:** trang trợ giúp của OpenAI (đọc 23/12/2026) ghi Codex có trong mọi gói, kể cả Free và Go, hạn mức ít hơn.
  Chưa gọi thử bằng tài khoản Free thật. Đăng nhập ChatGPT và nối Codex là hai việc riêng, gói nào cũng vậy: đăng nhập xong là
  xong. Muốn nối thì bấm «Liên kết Codex», hoặc tích «Liên kết Codex luôn khi đăng nhập» (`noi_kem`); nối hỏng thì tài khoản vẫn là đã đăng nhập, kèm lý do. OpenAI có thể đòi mã gửi về hộp thư, rồi đòi gắn số điện thoại trước khi cấp quyền; gặp trang đòi số
  thì máy dừng và báo `can_so_dien_thoai`, không điền gì.
- `max_tokens`, `temperature`, `top_p` bị bỏ: Codex không nhận trần đầu ra, và Codex CLI không gửi hai trường còn lại.
- Khác bản Python: nhiều lời gọi công cụ giữ `index` riêng, stream chảy từng khúc, lỗi trong luồng là lỗi (không phải
  chữ «Codex error»), có `usage`, 403 không rõ nguyên nhân chỉ cho tài khoản nghỉ 5 phút thay vì tắt hẳn.
- Đăng nhập: ở tài khoản ChatGPT đã lưu bấm «Liên kết Codex», mở trang OpenAI và nhập mã; máy chủ hỏi 5 giây một lần rồi
  tự nhận phiên, chat được ngay. Đây là luồng `codex login --device-auth` của Codex CLI, không cần trình duyệt trên máy
  chủ. Tài khoản cá nhân phải bật «device code authorization» trong phần Bảo mật của ChatGPT một lần. Duyệt nhầm bằng tài
  khoản khác thì không nhận. Xoá tài khoản đã lưu thì phiên Codex của email đó cũng bị bỏ.
- Liên kết được ngay khi module có trong danh mục, không cần bấm cài hay khởi động lại. Chưa cài và chưa có tài khoản thì
  module không hiện ở danh sách model và không nhận lượt gọi.
- Chưa có: hành động thiết bị, hỏi `/wham/usage`. Bước xin mã đã thử với OpenAI thật; chưa có ai duyệt một tài khoản thật.

## Module `chatgpt-web` (tài khoản ChatGPT, kể cả gói Free)

`src/chatgpt_web/` gọi chatgpt.com bằng khoá phiên từ đăng nhập tự động, khai đúng tên `web2api`. Đo trên tài khoản Free thật 24/12/2026:

| Chức năng | Kết quả |
|---|---|
| Danh sách model, hạn mức còn lại | Chạy |
| Tải tệp lên | Chạy |
| Chuyển giọng nói thành chữ (`/v1/audio/transcriptions`, model `chatgpt-web/transcribe`) | Chạy |
| Trò chuyện, vẽ ảnh, sửa ảnh | Gọi thẳng thì OpenAI đòi ba mã xác minh do trang chatgpt.com tự sinh (`turnstile`, `proofofwork`, `so`) và trả 403 khi thiếu. Đi qua chatgpt2api (xem dưới); trò chuyện chạy (24/12/2026, 16,5 giây lượt đầu); vẽ và sửa ảnh **mới thử với máy chủ giả** |

- **chatgpt2api** (`chatgpt_web/tu_chay.rs`, `dich_vu.rs`): có tệp `/usr/local/bin/chatgpt2api` thì w2a tự chạy dự án basketikun/chatgpt2api làm
  tiến trình con, và trò chuyện, vẽ, sửa ảnh đi qua đó. Dựng tệp, cập nhật hoặc tách ra container riêng: `dich-vu/chatgpt2api/README.md`.
  w2a giữ tài khoản và việc đổi tài khoản; mỗi tài khoản được ghim bằng một `type` và một
  khoá người dùng riêng trong dịch vụ, nên lượt nào cũng ra đúng tài khoản w2a chọn. Mất ghim thì bị từ chối rồi w2a nạp lại, không ra
  nhầm tài khoản. Dịch vụ mở luồng bằng mã 200 trước khi biết có gửi được không, nên w2a đợi chữ đầu tiên rồi mới trả lời khách; hỏng trước
  lúc đó thì đổi tài khoản, hỏng sau đó thì báo lỗi. Lời của dịch vụ chỉ vào nhật ký vì có thể là tiếng Trung.
- **Model theo tài khoản:** gọi đích danh một model thì chỉ thử những tài khoản có model đó; không tài khoản nào có thì trả 404.
- **Không có chatgpt2api:** w2a không tạo và không lấy các mã xác minh. Mỗi lượt vẫn hỏi lại OpenAI, không bị đòi thì gửi luôn. Bị đòi thì trả
  501 `verification_required`, nêu tên các mã, và model trò chuyện không hiện trong `/v1/models`. Chỗ nối là `chatgpt_web/xac_minh.rs`.
- **Đường OpenAI mở cho ứng dụng ngoài** là Codex (`openaicodex`). «Sign in with ChatGPT» cần gói Go trở lên theo trang trợ giúp của OpenAI
  (đọc 24/12/2026).
- Nhiều tài khoản: 3 làm việc, còn lại dự trữ; hết hạn mức hoặc phiên hỏng thì chuyển. Sức khoẻ module có tên gói (`goi`), lúc phiên hết
  hạn (`phien_het_luc`) và hạn mức từng việc.
- Phiên còn dưới 2 ngày thì được đọc lại từ hồ sơ trình duyệt của lần đăng nhập trước, không nhập mật khẩu (xem «Tự đăng nhập lại»).
  Bài thử: `tests/chatgpt_web.rs`, với chatgpt.com giả và dịch vụ gửi tin giả.

## Module `claude-web` (trò chuyện bằng tài khoản claude.ai)

`src/claude_web.rs` thay phần chat của `modules/claude-web`. Phiên lấy từ kết quả đăng nhập tự động; đăng nhập xong là chat
được ngay, không cài module, không khởi động lại, không dán cookie. Xoá tài khoản đã lưu thì phiên bị xoá khỏi đĩa.

- 3 tài khoản khoẻ làm việc, còn lại dự trữ. Phiên hỏng, hết hạn mức (claude.ai cho biết giờ hồi) thì chuyển. Bị
  Cloudflare chặn thì báo `upstream_blocked` và không đổ lỗi cho tài khoản.
- Mỗi lượt là một hội thoại TẠM, không hiện trong lịch sử chat của người dùng.
- claude.ai không có đường liệt kê model cho phiên web, nên chỉ hiện `clw/auto` và các tên claude.ai đã tự báo khi trả lời.
  Tên khác sau `clw/` được gửi nguyên văn; bảng bí danh cố định của bản Python đã bỏ.
- Nhận ảnh dạng `data:image/…;base64,…`. Chưa có gọi công cụ (`tools` trả 501). `max_tokens`, `temperature`, `response_format`
  không có tác dụng, `usage` là `null` vì claude.ai không báo.
- **Chạy qua HTTP/1.1.** Đo 23/12/2026 từ một máy chủ, chưa kèm phiên: HTTP/2 của curl bị Cloudflare chặn, HTTP/1.1 của
  reqwest thì không. Bật `http2` cho reqwest phải đo lại.
- Đây là giao thức web nội bộ, không chính thức: Anthropic đổi là hỏng, và có thể hạn chế tài khoản dùng cách này.
- Chưa kiểm với phiên thật: claude.ai hỏi chọn ảnh khi đăng nhập từ máy đã đo (23/12/2026).

## Module `muse2api` (trò chuyện bằng tài khoản muse.ai)

`src/muse_web/` thay phần chat của `modules/muse2api`. Phiên lấy từ kết quả đăng nhập tự động, hoặc cookie đã khai ở cấu hình
module. Đăng nhập xong là có model `muse2api/muse`, không khởi động lại.

- Đường đi: `GET /api/session` → `POST /api/auth/check` → `POST /api/hatch/token` ở muse.ai, rồi WebSocket mã hoá Noise
  (`Noise_XX_25519_AESGCM_SHA256`) tới máy ảo của tài khoản. Lời nhắn dài được chia mảnh; bản Python không chia nên bị hỏng.
- Muse không báo «đã trả lời xong»: coi là xong khi 10 giây không có chữ mới, nên mỗi lượt chậm thêm chừng đó.
- Mỗi tài khoản Muse chỉ có MỘT cuộc trò chuyện: các lượt xếp hàng, Muse nhớ cả lượt trước, và lời nhắn hiện trong app của bạn.
- 3 tài khoản khoẻ làm việc, còn lại dự trữ. Lỗi trước khi gửi thì chuyển tài khoản; đã gửi rồi mới hỏng thì báo lỗi, không hỏi lại bằng tài khoản khác.
- Meta đòi xác minh (checkpoint) thì dừng và báo cần người. Chưa nhận ảnh, chưa có gọi công cụ.
- Test dùng máy ảo giả, phần mã hoá đối chiếu với thư viện `snow`. Đã chat được với tài khoản thật (23/12/2026,
  18 giây một câu); muse.ai đòi đủ ba tiêu đề `Sec-Fetch-*`, thiếu là 403.
- Giao thức nội bộ, không chính thức; điều khoản của Muse cấm dịch ngược, tài khoản có thể bị hạn chế.

## Tự đăng nhập lại khi phiên hỏng

`src/api_tai_khoan/tu_dang_nhap_lai.rs`, chạy nền từ `main.rs`. Nhà cung cấp báo email có phiên không còn được nhận
(`NhaCungCapChat::phien_hong`); vòng nền tìm tài khoản đã lưu của đúng module đó rồi đăng nhập lại qua `may-dang-nhap` và nạp
phiên mới vào nhà cung cấp đang chạy. Lượt chat gặp phiên hỏng chuyển tài khoản hoặc báo lỗi ngay, không chờ trình duyệt.
Hiện có `gemini-web`, `claude-web`, `chatgpt-web` và `muse2api`.

- Chỉ làm khi công tắc «Tự đăng nhập lại khi phiên hết hạn» bật (mặc định bật). Bỏ qua tài khoản tạm dừng, đang có người bấm
  đăng nhập, hoặc đang bị chốt «cần người» (captcha, xác minh). Cookie dán tay không có tài khoản nên không tự làm được.
- Mỗi tài khoản một lượt, lượt sau cách 1 giờ rồi giãn gấp đôi tới 24 giờ, kể cả khi đăng nhập được mà phiên lại hỏng. Dịch vụ
  đăng nhập tắt thì thử lại sau 5 phút. Trang gửi mã về email (Claude đăng nhập bằng email) thì chờ người nhập mã. Đổi mật
  khẩu của tài khoản thì được thử lại ngay. Trần 3 lượt mỗi giờ của đăng nhập tay vẫn áp dụng.
- **Phiên ChatGPT sắp hết hạn** (`phien_sap_het`, còn dưới 2 ngày): hỏi `GET /v1/chatgpt/{hồ sơ}/refresh-jwt` của `may-dang-nhap` để đọc
  phiên đang mở sẵn trong hồ sơ. Chỉ nhận khoá mới của đúng người dùng cũ (`sub`) và có hạn xa hơn; phiên dán tay thì bỏ qua. Không được
  thì thử lại sau 1 giờ, giãn dần tới 24 giờ, phiên cũ vẫn dùng tới khi hết hạn.
- Cookie Google đổi liên tục khi đang chạy. Mỗi phút bản mới được ghi vào `bi_mat/gemini-web.json` (`phien_doi`), để khởi động
  lại máy chủ không mất phiên.
- `gemini-web` luôn được đăng ký, ẩn cho tới khi cài module, khai cookie hoặc có tài khoản đăng nhập tự động. Khai
  `W2A_GEMINI_COOKIES_FILE` thì tài khoản đăng nhập tự động vẫn được dùng thêm.
- **Tài khoản bị nhà cung cấp cấm thì tự xoá.** Chỉ dựa vào mã có cấu trúc trên trang lỗi của chính nhà cung cấp: `may-dang-nhap`
  đọc payload của `https://auth.openai.com/error` (`errorCode = account_deactivated` hoặc `kind = AccountDeactivated`) và trả
  `error_code: "account_deactivated"` trong trạng thái phiên, ở cả đường email lẫn đường qua Google. w2a thấy mã đó (dù trạng
  thái là `failed` hay `need_human`) thì coi là kết quả cuối `tai_khoan_bi_cam`: xoá tài khoản như khi quản trị bấm xoá (phiên,
  sổ thử lại, chốt «cần người» đi theo), ghi nhật ký quản trị mức `canh_bao` và gửi một câu tới các nơi nhận báo của sổ thiết bị
  (`cau_hinh_bao`, nếu đang bật). Tài khoản bị cấm giữa lúc đang dùng đi đúng đường này: lượt chat đổi tài khoản khác ngay, phiên
  hỏng kích vòng tự đăng nhập lại, trang lỗi trả mã, tài khoản bị xoá. Lỗi khác (hết giờ, sai mật khẩu, captcha, mã lạ) không
  bao giờ làm xoá tài khoản.
  Vì tài khoản đã xoá không còn dòng nào để hiện lỗi, máy chủ giữ một sổ riêng `bi_mat/_tai_khoan_bi_cam.json` (7 ngày, tối đa
  50 mục, chỉ email, `module_id` và mốc giây). `GET /api/tai-khoan/da-luu` trả thêm `bi_cam_gan_day: [{email_che, module_id,
  luc, con_giu}]` (có `email` khi gọi kèm `hien_email=true`), mới nhất trước, mỗi tài khoản một dòng; `con_giu` là hộp thư Gmail
  được giữ lại và chỉ khoá đăng nhập. Trang AI hiện một thông báo đỏ nói rõ tài khoản nào đã xoá, tài khoản nào còn giữ, cho tới khi
  người dùng bấm đóng; trình duyệt chỉ nhớ mốc `luc` đã xem trong `localStorage`
  (`web2api_bi_cam_da_xem`, bị dọn khi đăng xuất), không nhớ email.

## Combo và danh sách chọn model

- **Combo chạy cho mọi đường `/v1` nhận JSON:** trò chuyện, tạo ảnh, đọc thành giọng nói, nhúng, xếp hạng. Mỗi việc có cầu chì, hạn mức và
  bước dính riêng: hết lượt vẽ ảnh không làm bước đó bị bỏ qua khi trò chuyện. Đường nhận tệp (`/v1/audio/transcriptions`, `/v1/images/edits`)
  vẫn trả `501` khi gọi bằng combo.
- **Model lấy từ nhà cung cấp**, không ghi sẵn trong mã. Hai ngoại lệ vì nhà cung cấp không cho hỏi: Grok web (tên chế độ lạ được gửi nguyên
  cho họ) và ảnh NVIDIA (hai tên gợi ý, gõ tên khác vẫn gọi được). Muse không cho chọn model.
- `GET /api/tinh-nang` tính cả khả năng bản Rust làm thêm ngoài manifest (Gemini và Codex vẽ ảnh). Trường `het_luot` của module là `true` khi
  không còn tài khoản nào trả lời được (`NhaCungCapChat::con_tra_loi`); Studio và gợi ý combo xếp nơi đó xuống cuối.
- **Hai tầng chuyển nguồn.** Trong một provider, các tài khoản thay nhau trước (3 làm việc, còn lại dự trữ, `be_tai_khoan.rs`); hết mọi tài
  khoản của provider đó thì combo mới sang bậc kế. Trang Combo ghi mỗi bậc «Đang dùng», «dự phòng», «hết lượt, tạm bỏ qua»… theo
  `GET /api/combo/trang-thai` và số tài khoản đang thay phiên; đã chọn một model thì danh sách thêm chỉ còn model làm được cùng việc.
- **Vì sao một tài khoản nghỉ.** `GET /api/tai-khoan/da-luu` kèm `vai_tro` (`dang_dung`, `du_phong`, `cho`, `du_tru`, `loi`) và `nghi`
  (`[{viec, ly_do, hoi_luc}]`; `viec` rỗng = nghỉ mọi việc, `hoi_luc` `null` = chờ người xử lý). Tài khoản dùng chung cho hai provider có bể
  riêng ở mỗi nơi: phần của nơi thứ hai nằm trong `noi_them` (`{module_id, ten, duoc, chua_noi, vai_tro, nghi}`), và trang Tài khoản vẽ mỗi
  nơi một nút với trạng thái, hạn mức riêng.

## Danh sách model của `gemini-web`

Không có tên model nào ghi sẵn trong mã. Máy chủ hỏi Google (`GetUserStatus`, RPC `otAQ7b`) từng tài khoản có model nào, giống bản
`Gemini-FastAPI` của luuquangvu đang chạy, và dùng nguyên mã, số, bậc dung lượng Google trả về khi gửi yêu cầu.

- Hỏi ngay khi có tài khoản, rồi mỗi 6 giờ; hỏng thì thử lại sau 5 phút, giãn dần tới 1 giờ. Đang chat mà chưa biết model thì hỏi luôn.
- Chưa đăng nhập, hoặc cookie không còn được nhận: `/v1/models` không có dòng `gemini-web` nào. Trang chủ mở được mà không kèm mã
  phiên (`SNlM0e`) là trang dành cho khách, tính là cookie hết hạn.
- Tên không có trong tài khoản: 400 `invalid_model` kèm danh sách đang có, không gửi đi và không đổi ngầm sang model khác. Tên cũ khác
  mỗi số phiên bản (`gemini-2.5-pro`) vẫn khớp model cùng loại. Để trống hoặc `auto`: model đầu tiên của tài khoản.
- Đường truyền mặc định là `moi` khi đã khai `W2A_GEMINI_BOTGUARD_URL`, còn lại là `cu`; đặt `W2A_GEMINI_DUONG_TRUYEN` để ép.
- **Giới hạn, đo 24/12/2026:** Google trả `400` cho đường `cu`, còn đường `moi` đòi mã chống bot mà kho này không kèm phần tạo.
  Vì vậy bản Rust lấy kho này về chưa trò chuyện được bằng `gemini-web`; dùng `gemini-api` (khoá API) cho Gemini.
- **Gỡ dấu ngôi sao trên ảnh Gemini** (`src/anh_ai/xoa_dau.rs`, trường `xoa_dau_anh` của module, mặc định bật; `false`, `0`, `tat`
  là tắt). Ảnh Gemini vẽ được gỡ dấu bằng cách đảo phép trộn alpha với mặt nạ dấu đã biết (48, 96 px và dấu mờ đời 2), chỉ khi dò
  thấy dấu bằng tương quan chuẩn hoá và khớp năng lượng biên; không thấy thì trả nguyên ảnh. Nhận PNG, JPEG, WebP tĩnh; ảnh
  động để nguyên; giữ kênh trong suốt. Thuật toán và mặt nạ lấy từ bản Python của c2a (giấy phép MIT, allenk và GargantuaX).
- **Tạo video** (model `gemini-web/video`, khả năng `video`, chỉ ở đường truyền `moi`): `POST /v1/videos` chọn sẵn công cụ «Tạo
  video» của trang (cờ 4 ở trường 3 của cờ hội thoại, chế độ 11 ở trường 50, khung ở `meta[10][7][1][4]` và mã tính năng ở
  trường 56: 16:9 = 1/16, 9:16 = 2/17; `aspect_ratio`/`size` có rộng < cao thì chọn dọc, còn lại ngang; ảnh mở đầu gửi kèm như
  tệp). Khối video là trường 60 của nội dung giàu (đo trên chạy thật 24/12: có cả khi tài khoản không được tạo video, khi đó
  không có địa chỉ nào). Máy chủ gom mọi địa chỉ http(s) trong khối, tải lần lượt qua bộ kiểm miền Google (cookie chỉ gửi đúng
  miền, kiểm từng lần chuyển hướng), mã 206 nghĩa là còn đang dựng nên chờ 10 giây rồi hỏi lại, và chỉ nhận tệp có byte đầu là
  MP4 (`ftyp`) hoặc WebM; ảnh xem trước bị bỏ. Trần tệp `VIDEO_TOI_DA_MB`. Hết lượt video chỉ cho tài khoản nghỉ việc `video`.
  Chỉ đổi tài khoản khi Gemini chưa nhận việc; Gemini trả lời bằng chữ (ví dụ tài khoản không có gói được tạo video) thì báo
  `video_not_available` kèm nguyên văn câu trả lời.

## Cổng riêng tư: AI ngoài nhà nhận được gì (`src/rieng_tu/`)

Mọi lượt gọi nhà cung cấp dựng sẵn (trò chuyện, combo, ảnh, nghe, đọc, nhúng) và module từ xa có địa chỉ Internet đều
qua một chỗ là `rieng_tu::cong_ra` hoặc `loc_tu_xa`. Module từ xa trong mạng nhà nhận nguyên văn.

| Việc | Mặc định | Cách làm |
|---|---|---|
| Xoá thông tin ẩn trong ảnh | Luôn bật | Gỡ EXIF, XMP, vị trí và phần nối đuôi của JPEG, PNG, WebP; giữ chiều xoay. HEIC, AVIF, TIFF có thông tin ẩn thì từ chối (`400 image_metadata`) |
| Che chữ khi trò chuyện | Bật | Số điện thoại, email, thẻ, căn cước, mật khẩu, khoá, địa chỉ mạng, vị trí và cụm từ chủ nhà khai được thay bằng nhãn `[[LOẠI_n]]`; câu trả lời được điền lại, kể cả khi stream |
| Cấm ảnh, tệp, giọng nói ra ngoài | Tắt | Bật thì trả `403 privacy_blocked`, không gửi gì |

- `GET/PUT /api/rieng-tu`: `che_chu`, `tep_ra_ngoai`, `tu_rieng`. Chỉ quản trị; đổi phải xác nhận lại và được ghi nhật ký.
- `POST /api/rieng-tu/thu {"van_ban"}`: cho xem đúng chữ sẽ rời máy, không gọi AI.
- Cài đặt nằm ở `bi_mat/_rieng_tu.json`. Đọc hỏng thì dừng lượt gọi (`503`), không gửi như thể chưa cấm gì.

**Không che được:** tên người và địa chỉ viết bằng lời mà chủ nhà chưa khai; chữ nằm trong ảnh, PDF, tệp ghi âm; chữ gửi
để đọc thành tiếng, vẽ ảnh hay nhúng. Muốn chắc chắn thì cấm tệp ra ngoài và dùng AI chạy trong nhà.

## Sổ lượng dùng theo tài khoản (`src/luong_dung.rs`)

Bản Rust của `app/luong_dung_tai_khoan.py` (NV197d), cùng khuôn tệp `<data>/luong_dung_tai_khoan.json` nên cột «dùng hôm nay /
7 ngày» và «đang dùng» của danh sách tài khoản đọc chung. Ghi ở một điểm: cổng riêng tư (`rieng_tu::CongRa`) bọc mọi lượt
`chat`, `chat_luong`, `goi_kha_nang`, `goi_kha_nang_tep` trong một ngữ cảnh riêng của lượt (`tokio::task_local`); nhà cung cấp
gọi `luong_dung::bao_phuc_vu(email)` ngay khi chọn tài khoản (đổi tài khoản thì gọi lại, tài khoản cuối được tính). Hiện có ở
`chatgpt-web`, `gemini-web`, `grok-web`, `meta-ai`, `claude-web`, `muse2api`. Sau lượt, cổng đổi (module, email) sang mã tài
khoản đã lưu và ghi: 2xx là một lượt, lỗi theo mã HTTP (429 hạn mức kèm `het_han_muc_den` theo `retry-after` hoặc 1 giờ,
401/403 hết phiên, còn lại khác). Như bản Python ghi mỗi lần thử, tài khoản hỏng giữa lượt rồi đổi sang tài khoản khác cũng được ghi lỗi của nó (hai điểm chung:
`be_tai_khoan::Be::bao_loi` cho mọi nguồn dùng bể chung, `danh_dau_loi` của gemini-web), nên tài khoản vừa hết lượt có ngay
`het_han_muc_den` dù tài khoản sau phục vụ được. Việc đưa sang `tokio::spawn` trong lượt phải bọc `luong_dung::mang_theo`, không thì
tài khoản nó báo bị mất. Luồng tính là thành công lúc nhà cung cấp trả luồng. Không khớp tài khoản đã lưu nào (khai
cookie tay, việc nền) thì không ghi. Giữ 90 ngày mỗi tài khoản, tối đa 500 tài khoản; sổ hỏng thì ghi lại từ đầu; mọi lỗi sổ
chỉ vào nhật ký, không làm hỏng lượt gọi. Chưa có: số token và hạn mức đọc từ tiêu đề nhà cung cấp (bản Python đọc ở bộ chuyển
tiếp OpenAI dùng chung).

## Module chạy thẳng bằng Rust, không phải nguồn AI (`src/module_rust/`)

Khung chung cho module thiết bị và kênh gửi ra. Mỗi module là một dòng trong `BANG` và một tệp; manifest vẫn đọc từ
`modules/<id>/`, cấu hình vẫn ở `modules.json` + `bi_mat/<id>.json` như bản Python.

- **Cài** (`POST /api/modules/{id}/cai`): ghép với cấu hình đã lưu, gọi thật một lần, ĐẠT mới lưu và thay bản đang chạy.
  Hỏng thì trả 400 kèm lý do và không đổi gì. Cài, đổi, gỡ đều có hiệu lực ngay, không khởi động lại.
- Hàm `kiem` được trả về giá trị muốn lưu thay cho giá trị người dùng nhập (Facebook đổi token ngắn hạn sang dài hạn).
- `goi_http` có ba phạm vi: chỉ Internet, chỉ mạng nhà (thiết bị nhận mật khẩu), hoặc cả hai.
- Trường vắng mặt hoặc gửi lại ở dạng che (`…abcd`) thì giữ giá trị cũ. `danh_sach_bi_mat` nhận `{"giu": [chỉ số], "them": [khoá]}`.
- Mọi lời gọi HTTP đi qua `goi_http`: kiểm địa chỉ, ghim IP vừa kiểm, không theo chuyển hướng, có trần đọc. Lỗi trả về là mã
  ngắn, không giữ lỗi gốc của thư viện vì câu lỗi đó in cả URL.
- Module nói `{"ok": false, "loi": …}` khi điều khiển thì API trả 502 kèm câu đó và nhật ký ghi là lỗi (bản Python trả 200 và
  ghi «thành công»).

| Module | Làm được | Khác bản Python | Chưa có |
|---|---|---|---|
| `telegram-bot` | gửi chữ tới đích đã khai, tách tin dài, chủ đề; nhận tin bằng hỏi vòng hoặc webhook (mặc định tắt) | chỉ gửi lại khi chưa nối được (hết giờ thì không, tránh gửi trùng); mốc đã nhận được ghi xuống đĩa trước khi xử lý nên khởi động lại không chạy lại lệnh cũ; bị giới hạn nhịp tới 10 giây thì chờ rồi gửi; đếm độ dài theo UTF-16 | gửi tệp (báo hỏng, không lặng lẽ bỏ tệp) |
| `adguard` | số liệu, top miền bị chặn, top máy, bật/tắt bảo vệ | mất kết nối thì số liệu báo không hợp lệ, không giữ số cũ; cho biết còn bao lâu tự bật lại; tắt/bật xong hỏi lại trạng thái rồi mới báo xong; nhận cả `https://`; chỉ gọi địa chỉ mạng nhà | — |
| `tuya` | đèn, ổ cắm, rèm, quạt, điều hoà, cảm biến; qua đám mây và thẳng trong mạng nhà (giao thức 3.1, 3.3) | giá trị có hệ số được đổi ra số thật (253 → 25,3 °C); lệnh đi trong nhà trước, không nối được mới qua đám mây; ngành tự khai chỉ được tin khi đám mây đã trả lời; giữ đệm vì Tuya tính lượt gọi | giao thức 3.4/3.5; dò thiết bị bằng gói quảng bá |
| `khoa-cua` | trạng thái, ai mở cửa, đặt tên cho mã, mở/đóng (mặc định tắt) | **`lock_motor_state = true` là đang mở** theo tài liệu Tuya, bản Python hiểu ngược; đọc nhật ký hỏng thì báo hỏng; `lenh_mo` nhận `ve` để mở theo đường xin vé; nhật ký dùng chung của lõi (ghi ý định trước khi ra lệnh) | báo tin ngay khi có người mở cửa; chuỗi băm riêng của nhật ký |
| `facebook` | đổi token, lấy Trang, đăng chữ, ảnh, video | tải đủ ảnh rồi mới đưa lên; bài «không rõ kết quả» cũng tính vào khoảng nghỉ 30 giây; mã Trang phải là số | ảnh chỉ kiểm byte đầu tệp, không giải mã thử |
| `zalo-bot` | gửi chữ theo đích, nhận tin qua `/api/webhook/zalo-bot/<bí mật>` | kiểm từng token bằng `getMe` lúc cài; đích trùng bị từ chối; chưa nối được thì gửi lại một lần | gửi tệp; tự đăng ký webhook với Zalo (phải tự gọi `setWebhook`) |
| `home-assistant` | liệt kê, trạng thái, điều khiển theo bảng miền, khu vực | đọc đúng `/api/template` (trả văn bản) nên có khu vực; miền ngoài nhóm được phép không khai hành động; thiết bị mất kết nối thì báo lỗi; đèn chỉ bật/tắt không khai chỉnh sáng; bình nóng lạnh đặt được nhiệt độ; đèn đổi màu, máy lạnh đổi chế độ và mức quạt, quạt đặt tốc độ, rèm đặt vị trí, nút, ô số, ô chọn, ô chữ, giới hạn lấy từ chính thiết bị; đọc lại ngay sau lệnh không dính bản đệm; trạng thái kèm giá trị theo từng việc để so với điều vừa yêu cầu | khớp câu nói với thiết bị đã có hàm (`khop_cau.rs`) nhưng trợ lý chưa gọi |
| `mikrotik-routeros` | máy trong mạng, cổng và tốc độ, CPU/RAM/nhiệt độ, WireGuard, Kid Control; chỉ ra cài đặt làm điện thoại rớt mạng; khi có tài khoản điều khiển: máy lạ chờ duyệt, nhóm máy có tốc độ chung, dùng nhờ tự hết giờ, chặn có hạn hoặc không, giới hạn tốc độ, đặt tên, xoá máy, tự xoá máy lâu không dùng, bật tắt VPN, đưa DNS về máy của nhà; báo khi Internet có lại, khi VPN chết | mọi việc ghi đều chỉ có ở bản Rust (xem `THAM-CHIEU.md`); máy có trạng thái nối/mất nối và lần cuối thấy; nhiệt độ đọc ở `/system/health` (RouterOS 7); bỏ MAC của chính router; tên ưu tiên ghi chú đặt trên router; không giới hạn 500 dòng; báo máy lạ là việc của sổ thiết bị ở lõi | bật tắt Kid Control; tạo VPN mới |
| `zte-e2633` | máy đang nối WiFi (tên, IP, băng tần, sóng); chỉ đọc | cả tiến trình giữ một phiên, bấm Lưu lại dùng tiếp phiên đó; phiên bị người khác giành thì chờ đủ khoảng cách mới đăng nhập lại; bộ phát báo lỗi 5xx không bị coi là hết phiên; đọc nhiều nhất 30 giây một lần | — |
| `cameranha` | chụp ảnh (go2rtc thẳng, hoặc go2rtc/RTSP qua `dich-vu/camera`), cảnh báo Frigate qua webhook, phát tiếng và bộ đàm qua loa | chưa bật `cho_ai_xem` thì không khai hành động chụp, bật lên thì phải xác nhận lại thiết bị; lưu là hỏi thật dịch vụ phụ hoặc danh sách luồng go2rtc; đăng ký bảng camera trước mỗi lượt gọi nên dịch vụ phụ khởi động lại vẫn chạy; mỗi camera chỉ trả cảnh báo của mình; chữ «đ» trong tên thành «d» nên mã thiết bị có thể khác bản Python | — |
| `chitieu` | sổ chi tiêu theo hũ: ghi, sửa, tách, xoá khoản chi, ngân sách, thống kê, đề xuất, tạm ứng công ty | dùng tiếp tệp `du_lieu/chi-tieu/chi_tieu.db` của bản Python; sổ chọn theo mã người gọi (`NguonThucThe::thuc_hien_cho`), lệnh được duyệt hộ thì vào sổ người yêu cầu; mỗi hành động là một giao dịch nên hai khoản cùng lúc không cùng lọt cổng «vượt tổng»; ghi được khoản của ngày đã qua; tệp hỏng thì báo và giữ nguyên | đọc email ngân hàng để tự ghi |
| `email` | gửi thư (kèm tệp) qua SMTP, nhận lệnh qua thư đến bằng IMAP, nhiều hộp thư | chỉ nhận lệnh khi máy chủ thư xác nhận đúng người gửi (DMARC, DKIM, SPF khớp tên miền), vì dòng «Từ» ai cũng ghi giả được; hộp thư không có dấu xác nhận thì bỏ qua mọi thư, trừ khi khai `nhan_khong_xac_thuc`; thư có trước khi cài không bị chạy; lệnh là dòng chữ đầu tiên và trả lời về đúng người gửi; không nêu người nhận thì gửi cho chính hộp thư; chứng chỉ tự ký (`verify_ssl: false`) được ghi nhớ vân tay lúc cài; sai mật khẩu ba lần thì tạm dừng, mất mạng thì tự nối lại | đọc chữ trong tệp đính kèm của thư đến |
| `mqtt` | thiết bị tự khai theo chuẩn khám phá của Home Assistant (Zigbee2MQTT, Tasmota, ESPHome), camera Frigate, chủ đề chưa rõ; bật/tắt, độ sáng, rèm, số, lựa chọn, nút bấm, cảnh (mặc định tắt) | hiểu tên viết tắt, `~` và bản khai gộp cả thiết bị; tính giá trị theo mẫu Jinja của thiết bị nên cảm biến Zigbee2MQTT hiện số thay vì khối JSON; rèm nhận mở/đóng/dừng thay vì `ON`; thiết bị báo mất kết nối thì không nhận lệnh; hai thiết bị trùng tên thì mã mang đuôi theo chủ đề, không đánh số theo thứ tự; mã thiết bị toàn chữ thường nên có thể khác bản Python; mã phiên ngẫu nhiên nên hai máy chủ không đá nhau; nghe bản tự khai trước rồi mới nghe rộng, kẻo máy chủ đông chủ đề bỏ rơi bản khai; máy chủ từ chối chủ đề nào thì nói ra | kết nối mã hoá (`mqtts`); điều hoà |
| `nha-tien-ich` | kịch bản nhiều thiết bị, cảnh báo cho chủ nhà, canh mất điện qua NUT, hỏi có người ở nhà, thiết bị mất kết nối và vì sao | bản Python không nối vào lõi nên không đọc được thiết bị và không gửi được tin; bản này chạy thật; bước cần xác nhận bị từ chối lúc lưu và cả lúc chạy; tin gửi hỏng thì giữ 24 giờ rồi gửi lại; chuyện nặng lên thì báo ngay; chỉ cảm biến hiện diện mới kết luận được là vắng nhà; hỏi về ngôi nhà chỉ dành cho quản trị; `hang_rao_bat: 0` bị từ chối | học tình huống lặp lại; cảm biến ghép (Home Assistant có sẵn) |
| `tien-ich-doi-song` | chỉ đường, tìm địa điểm (tên, địa chỉ, toạ độ, link Google Maps), bản tin gom gửi theo giờ | máy chủ OSRM mẫu mà bản Python dùng chỉ có tuyến ô tô nên đi bộ cũng ra 5,8 phút cho 2,8 km; bản này dùng Valhalla có tuyến riêng cho xe máy, xe đạp, đi bộ và câu chỉ dẫn tiếng Việt; không khớp tên thì tìm gần đúng qua Photon; hai đầu ở hai tỉnh mà câu hỏi không nói thì nhắc hỏi lại thay vì từ chối; dịch vụ tìm đường hỏng vẫn có link bản đồ; nơi đi, nơi đến không vào nhật ký; bản tin do máy chủ tự gửi đúng giờ, gửi bù khi lỡ giờ, gửi hỏng thì giữ lại | vùng khoảng cách của radar, kiểm dấu câu, chia lô văn bản: không nơi nào trong kho gọi tới; tóm tắt bản tin bằng AI |
| `dich` | dịch văn bản (giữ nguyên mã, link, Markdown), từ điển và thuật ngữ riêng | không còn hỏi khoá khách và địa chỉ của chính máy chủ; để trống model thì tự chọn và tự chuyển nhà cung cấp khi hỏng; gửi cả đoạn văn với dấu ⟦số⟧ thay cho mã và link rồi kiểm đủ dấu, bản Python cắt câu thành mảnh; thuật ngữ nằm trong lời dặn, từ nào chưa được dùng thì nêu tên; từ không có trong từ điển thì hỏi AI | tự nhận tiếng nguồn chỉ biết chắc tiếng Việt, tiếng khác để model tự nhận; dịch tệp |
| `hoa-don` | đọc hoá đơn điện tử (XML, chữ từ PDF), tự kiểm phép tính và thuế, đối chiếu với danh mục (dán bảng hoặc tệp Excel) | số trong XML và Excel đọc theo kiểu máy (bản Python đọc `1.234` thành 1234); khác quy cách có chữ số thì không ghép (A4 với A3); đọc mọi sheet; quy đổi giá đã gồm thuế | nhận thẳng tệp PDF; ô chọn tệp trên giao diện |
| `tro-ly` | trả lời tin nhắn riêng từ mọi kênh: hiểu câu không dấu, viết tắt, gõ sai; làm việc bằng thiết bị và công cụ của mọi module; nhớ, tóm tắt, rút hồ sơ, học từ lần sai | bản Python chưa có vòng hỏi AI nên đây là phần viết mới; việc nguy hiểm vào hàng chờ kể cả khi quản trị nhắn; đọc dữ liệu từ ngoài rồi thì việc ghi phải hỏi lại; câu quen làm ngay không qua AI; đo 24/12 với Claude: 1,7–4,7 giây một câu, trên nhà giả 296 thiết bị | trả lời trong nhóm; ảnh, tệp, ghi âm gửi kèm; nhắc hẹn |
| `tuvanhanh` | canh máy chủ và báo chủ nhà: tài khoản AI hỏng vì sao, hết tài khoản dùng được, phiên hết hiệu lực, module lỗi, đĩa còn dưới 15% | chỉ báo, vì lõi Rust đã tự làm mới phiên, đăng nhập lại và chuyển tài khoản; chuyện còn ở hai lượt kiểm (5 phút một lượt) mới báo, báo một lần, hết hẳn thì báo thêm một tin, khởi động lại không báo lại; nơi nhận dùng chung cả nhà, đặt bằng «dat_noi_nhan»; bỏ ba công tắc không làm gì (tự cài module, giải CAPTCHA, tự đăng ký) | hỏi và nhận trả lời `cl <số>` (bản Python cũng chưa có nơi gọi) |
| `van-phong` | đọc Word, Excel, PowerPoint thành Markdown; chép chữ trong ảnh bằng AI; soạn Word, Excel; sửa sâu tệp Office qua `dich-vu/van-phong-office` khi bật | đọc được tệp ngay trong máy chủ, không cần dịch vụ phụ; chép ảnh không hỏi khoá hay địa chỉ, model không nhận được ảnh hoặc lặp mãi một dòng thì sang model khác; tệp Word có kiểu tiêu đề thật và viền bảng; ô Excel là số thì ghi thành số, số đọc được hai cách («1.234») để dạng chữ và báo; tệp đã sửa ở dịch vụ Office lấy về được | đọc PDF; nhiều ảnh trong một lượt; ô chọn tệp trên giao diện |
| `chay-ma` | soi lỗi mã Python, chạy thử qua `dich-vu/chay-ma` khi bật | mặc định không có thiết bị chạy mã; lần chạy nào cũng phải đồng ý và người duyệt đọc được trọn mã; mã chạy lỗi vẫn trả đủ stdout, stderr, phân biệt với «không chạy» | — |
| `nhin-nha` | nhìn vật trong ảnh hoặc camera, nhận người quen, sổ khuôn mặt, qua `dich-vu/nhin-nha` | chỉ quản trị dùng được; nhận người mặc định tắt, tắt rồi vẫn xoá được dữ liệu; đọc được sổ của bản Python; hỏi mô hình bằng GET (bản Python gọi POST nên luôn hỏng); mặt lạ đã bỏ qua không hiện lại; đặt tên mặt lạ thì sự kiện cũ có tên theo | `chay-ma`, `nhin-nha`, `zalo-ca-nhan` cùng mặc định cổng 8703, chạy chung máy phải đổi |
| `doc-ma-hop-thu` | đọc mã xác minh nhà cung cấp gửi về Gmail; lượt đăng nhập ChatGPT, Claude, Muse tự điền mã | không phải tích chọn từng tài khoản: có hộp thư khớp email là dùng, kể cả địa chỉ Gmail có thêm «+nhãn»; chỉ nhận thư tới sau lúc bắt đầu, gửi đúng tài khoản, và được Gmail xác nhận tên miền (bản Python tin dòng «Từ»); hai mã khác nhau thì không đoán | hộp thư ngoài Gmail; mã của Grok (có chữ cái); thư nằm trong mục Rác |
| `doc-viettat` | đổi số, ngày giờ, tiền, đơn vị, viết tắt, công thức hoá học, Markdown thành chữ để máy đọc thành tiếng | đọc giờ, ngày tháng, số điện thoại có dấu cách, diện tích, giá trên mỗi đơn vị; số lớn đọc đủ hàng (bản Python đọc `1.000.000.005` thành «một tỷ năm»); dấu trừ xét theo vị trí; cụm viết tắt dài không bị tách (`KH&CN`); chữ hoa đọc được thành tiếng thì không đánh vần (SIM); `vi_tri` của viết tắt nhiều nghĩa tính trên chính văn bản trả về; `CN`, `CT`, `HP`, `MB`, `TT` là nhiều nghĩa; bỏ `tuy_chon` vì không làm gì | tự chạy trước `/v1/audio/speech` |
| `thuthach` | nhận ra trang đang đòi CAPTCHA, mã OTP, mã hai lớp rồi báo cần người; không giải | cùng kết quả với bản Python trên 26 trang mẫu; không nhầm cách vẽ ô v2 theo lệnh (`render=explicit`) thành v3; nhật ký không ghi trang và địa chỉ đưa vào |
| `tro-ly-giao-vien` | ra đề, chấm bài, gợi ý, giáo án, kho đề và kết quả chấm riêng từng người | câu có đáp án thì tự so, không tốn lượt AI; chủ đề ngân hàng không có, bài tự luận, gợi ý, giáo án mới nhờ AI và chỉ quản trị dùng được; không chấm được thì báo cần thầy cô xem, không đoán điểm; sửa các lệnh bản Python hỏng (ra câu tiếng Anh, suy lớp, mạch kiến thức, chấm đề đã lưu), không chấm «15» là đúng khi đáp án là «5», không ra bài chính tả cho môn Vật lí; đọc được kho đề cũ |
| `zalo-ca-nhan` | gửi, nhận tin bằng tài khoản Zalo cá nhân qua `dich-vu/zalo-ca-nhan`; gửi được một tệp mỗi tin | API không chính thức, Zalo có thể khoá tài khoản; máy chủ khởi động lại thì bỏ qua tin cũ dịch vụ còn giữ (bản Python chạy lại lệnh cũ); nhiều tệp thì báo không hỗ trợ thay vì chỉ gửi tệp đầu | chưa thử với tài khoản thật |
| `youtube` | tìm bài YouTube, Zing; phát ra loa, tạm dừng, chuyển bài, tua, âm lượng cả nhóm, chỉ tiếng hay có hình trên tivi, đổi loa, chỉnh lệch loa, phát playlist lần lượt hoặc trộn; hàng đợi chung của nhà (cùng danh sách với thẻ Home Assistant, cần tích hợp 0.27.19 trở lên); tạo, nhập, thêm, xoá playlist | cần hai nơi: `dich-vu/youtube-phat` (tìm bài, giải luồng, giữ playlist) và module `home-assistant` có tích hợp TriTue YouTube Player (ra lệnh cho loa, tự sang bài kế); loa phải được quản trị xác nhận ở trang Thiết bị; chỉ báo xong khi Home Assistant đã nhận lệnh (bản Python ghi «đang phát» mà không loa nào kêu); ra lệnh cho loa chỉ dành cho quản trị | tua chỉ chạy trên loa có nhận lệnh tua; sửa hàng đợi của phiên (thêm, bỏ bài giữa playlist đang phát) chưa có, dùng hàng đợi chung; đường `/m/youtube/api/…` không có ở bản Rust, Home Assistant nối thẳng dịch vụ; chưa thử với loa thật |
| `lich-ics` | xem sự kiện sắp tới của nhiều lịch ICS, tải lại ngay để kiểm; chỉ đọc | nhận cả `webcal://`; sự kiện cả ngày hôm nay và sự kiện đang diễn ra vẫn hiện; tính mọi kiểu lặp của RFC 5545, bỏ buổi đã huỷ, hiểu tên múi giờ của Outlook nhờ luật giờ trong tệp; một lịch hỏng không làm mất lịch khác, tải hỏng thì dùng bản cũ kèm ghi chú; mỗi chặng chuyển hướng đều kiểm lại địa chỉ; đường dẫn không vào lỗi hay nhật ký; tệp tối đa 10 MB, 20.000 sự kiện | — |
| `rclone` | xem, đọc, tải về, tải lên, chuyển, xoá, cấu hình kho qua `dich-vu/rclone` | chưa bật `ghi_bat` thì không có thiết bị ghi, xoá, cấu hình; cấu hình kho chỉ dành cho quản trị; thư mục tải lên không được chứa hay nằm trong thư mục dữ liệu của máy chủ | — |
| `vnc-xa` | tạo, mở, đóng hồ sơ trình duyệt riêng qua `dich-vu/trinh-duyet`; người dùng tự đăng nhập trên màn hình noVNC; đưa cookie sang module khác | xem mục «Màn hình trình duyệt từ xa» | máy tự điều khiển hồ sơ (việc đăng nhập tự động do `dich-vu/may-dang-nhap` làm) |

`gemini-api` và `grok-api` cài theo cùng đường này: từng khoá được thử bằng `GET /models`, khoá mới bị từ chối thì bỏ, khoá đã
lưu mà đang trục trặc thì giữ. Trước đây hai module này chỉ được nhận lúc khởi động, nên máy mới nhập khoá lần đầu bị trả 501.

**Video Veo của `gemini-api`** (`src/gemini_veo.rs`, móc `video` của bộ chuyển tiếp): Veo không có đường tương thích OpenAI, nên
một lượt `/v1/videos` chạy trọn ba bước ở API gốc — tạo việc (`POST …/v1beta/models/<model>:predictLongRunning`), hỏi thao tác mỗi
10 giây tới khi `done`, tải tệp — rồi trả tệp như mọi nguồn video khác (hạn 15 phút và sổ việc ở `tao_video`). Tạo việc đi qua vòng
xoay khoá chung (khoá hạng miễn phí bị từ chối thì nghỉ riêng việc «video», chat không ảnh hưởng); hỏi và tải dùng đúng khoá đã tạo.
Khoá chỉ đi ở `x-goog-api-key`, chỉ gửi tới máy của `base_url`: tệp ở máy Google thật thì tải qua máy của `base_url` (proxy), chuyển
hướng sang máy khác thì bỏ khoá, mỗi chặng qua bộ kiểm SSRF công khai và ghim IP. Danh sách model gắn nhãn «video»/«anh» từ danh sách
API gốc (`supportedGenerationMethods`, như `_kha_nang` của bản Python). Chưa kiểm với Google thật (cần khoá dự án có thanh toán).

**Phiên dán tay** ở trang Module (`NhaCungCapChat::truong_cookie`): cookie của `claude-web`, `muse2api`, `grok-web`, `gemini-web` và refresh
token của `openaicodex`. Mỗi dòng là một tài khoản. Nơi cung cấp phải nhận thì mới lưu, và dùng được ngay không cần khởi động lại; mục hỏng
bị bỏ kèm lý do, mọi mục đều hỏng thì `400`. Xoá khoá hoặc gỡ module thì cookie dán tay thôi được dùng ngay. Refresh token chỉ đổi được một
lần nên lượt kiểm cũng là lượt thêm tài khoản: xoá khoá chỉ bỏ token đã dán, tài khoản Codex đã thêm vẫn còn.

**Thiết bị dùng chứng chỉ tự ký** (`tls_ghim.rs`): lượt cài đầu tiên do quản trị làm ghi nhớ vân tay SHA-256, từ đó vân tay sai là
hỏng bắt tay trước khi mật khẩu đi ra; đọc nền không bao giờ tự tin chứng chỉ mới. Chứng chỉ đổi thì `cai` trả 400 kèm
`tin_chung_chi` `{ly_do, ma_hien_thi, thong_bao, ve}`; quản trị bấm «Tin chứng chỉ này» là gọi `POST /api/modules/{id}/tin-chung-chi`.
Vé dùng một lần, hết hạn sau 10 phút; vân tay đầy đủ giữ ở máy chủ, không gửi ra trình duyệt.

**Module hỏi AI** qua `CongNha::hoi_ai` (`cong_ai.rs`), đi đúng đường của `/v1/chat/completions` trong cùng tiến trình nên không cần
khoá khách hay địa chỉ của chính máy chủ; trang cài đặt không hỏi các trường đó nữa (`truong_thua`). Để trống model thì thử lần lượt
model đặt mặc định, combo, rồi từng nhà cung cấp, nhiều nhất ba. Lượt gọi mang danh nghĩa quản trị nên hành động dùng nó phải khai
`chi_quan_tri`.

**`anh-ai` (tạo và sửa ảnh, `src/anh_ai/`)** cũng cài theo đường này, phục vụ `/v1/images/generations` và `/v1/images/edits`. Model
gọi dạng `anh_ai/<nơi>/<tên model>`. Viết lại theo tài liệu của từng nơi, đọc ngày 23/12/2026:

| Nơi (`nha_cung_cap`) | Tạo | Sửa | Ghi chú |
|---|---|---|---|
| `gemini` | có | có | `generateContent`; khoá đi ở header, không nằm trong địa chỉ |
| `fal_ai` | có | tuỳ model | tham số theo lược đồ OpenAPI của từng model; hàng đợi |
| `black_forest_labs` | có | tuỳ model | danh sách model và tham số lấy từ `openapi.json` của họ |
| `cloudflare_ai` | có | FLUX.2 | cần thêm ID tài khoản; tự chọn JSON hay multipart theo lược đồ |
| `huggingface` | có | không | qua `router.huggingface.co`, nơi chạy là hf-inference hoặc fal-ai |
| `nvidia_nim_image` | có | không | bản dùng thử của họ không nhận ảnh tải lên |
| `sdwebui` | có | có | máy trong nhà, bắt buộc khai địa chỉ; tên model là checkpoint |
| `custom:<tên>` | có | có, kèm `mask` | máy chủ tương thích OpenAI; không có đường ảnh thì thử qua chat |

- Khoá chỉ gửi tới nơi đã cài. Gọi tên nơi khác bị từ chối trước khi ra mạng; đổi nơi cung cấp phải nhập khoá mới.
- `n` tối đa 4. Vẽ thiếu giữa chừng thì trả ảnh đã có kèm trường `canh_bao`. Ngoài lỗi về khoá, không tự gọi lại vì có thể bị tính tiền hai lần.
- `b64_json` luôn là base64 trần; `response_format: "url"` trả dạng `data:`. Không khai `size` thì vẽ 16:9.
- Không hỗ trợ `stability_ai` (đã đóng API ảnh, mọi đường trả 410) và `flow` (cần bộ giải CAPTCHA). Chưa có hàng đợi tác vụ và nhãn ảnh.
- Mới thử với máy giả; với máy chủ thật chỉ thử bằng khoá giả (mọi nơi đều trả lời đúng là khoá sai).

**Module không chuyển sang Rust:**

- `ho-so-google`: đăng nhập và giữ hồ sơ Google là việc của `dich-vu/may-dang-nhap`, máy chủ gọi thẳng dịch vụ đó.
- `maytram`: bản Python chưa dùng được với máy thật, vì lõi chưa có đường cho máy trạm nối vào và chưa có chương trình chạy trên máy trạm.
- `register`: cần máy chủ thư riêng (Inbucket) để nhận mã; chưa chuyển.
- `nhaptaikhoan`: bản Python chỉ cất tài khoản nhập từ 9router, sub2api, CPA vào kho (`loai: "nhap"`). Không module nào đọc chúng, còn
  `app/duong_dung.py` thì chủ động bỏ qua (`grep -rn '"nhap"' app modules --include=*.py`), nên nhập xong vẫn không dùng được. Thay vào đó dán thẳng refresh token vào module `openaicodex` hoặc cookie vào module web tương ứng (mục dưới).

**Ảnh gửi tới nguồn chỉ nhận chữ** (`agy`, `gemini-web`) bị trả 400 `unsupported_content`. Trước đây ảnh bị bỏ im và model trả lời như
đã xem. Combo gặp lỗi này thì chuyển sang bước kế.

**Dịch vụ phụ** trong `dich-vu/` gọi qua `dich_vu_phu.rs`: khoá Bearer từ 24 ký tự, địa chỉ chỉ ở mạng nhà hoặc cùng máy, lỗi của
dịch vụ (`loi` hoặc `error`) trả nguyên câu cho người dùng, trừ lỗi khoá.

**Module tự hỏi tin mới** (hộp thư) trả một lượt hỏi ở `ModuleRust::hoi_vong` cùng thời gian nghỉ; khung chạy vòng đó, đưa từng tin
qua cổng `kenh_vao::nhan_tin` như webhook (chống trùng, hạn mức, phân vai), và dừng khi module bị gỡ hoặc bị bản mới thay. Trả lời
trong chat riêng mang thêm `nguoi_nhan`, để kênh nhiều người dùng chung một nơi gửi biết trả lời ai.

**Việc nền của module** (giữ kết nối MQTT) đặt ở `ModuleRust::chay_nen`; khung chạy nó sau khi cài và bỏ ngang khi module bị gỡ hoặc
bị thay, nên module không phải tự canh lúc nào dừng.

**Module dùng thiết bị của module khác** (kịch bản nhà) đi qua `cong_nha.rs`: lệnh vẫn qua cổng hành động của lõi nên giữ nguyên
kiểm tham số, mức rủi ro và nhật ký; việc nào cần người xác nhận thì không chạy được bằng đường này. Hành động trả lại dữ liệu của
module khác phải khai `chi_quan_tri`. Trạng thái thiết bị có thêm cờ `mat_ket_noi` do module đặt khi không liên lạc được với thiết
bị, để không phải đoán theo câu chữ. Nơi nhận báo tin dùng chung `cau_hinh_bao.dich` của sổ thiết bị (`PUT /api/so-thiet-bi/bao`,
hoặc hành động `dat_noi_nhan` của `nha-tien-ich`); từng sự kiện có thể tắt hay chọn kênh riêng ở `/api/thong-bao`
(`quan_tri/thong_bao.rs`, mã sự kiện là mã module). Tin gặp trần gửi ra thì chờ tới lượt, tối đa 180 giây, không bỏ.

**Kiểu chữ của tin gửi** (`module_rust/kieu_chu.rs`): module viết một khuôn chung (`# tiêu đề`, `---`, `1.`, `**đậm**`), mỗi kênh đổi
sang kiểu của mình bằng danh sách vị trí UTF-16 kèm chữ thuần: Telegram `entities` (đậm), Zalo Bot `text_styles` và Zalo cá nhân
`styles` (đỏ, đậm, cỡ lớn). Không gửi HTML/Markdown của kênh nên chữ từ ngoài không thành thẻ hay liên kết giả.

**Model chat riêng của module** (`ModuleRust::model_chat()` → `ModelChat`, tìm theo khả năng như `tra_loi_tin()`; lõi ở `v1_model_module.rs`
không nêu tên module nào): trợ lý nhà hiện thành model `tro-ly/nha`. Khác nhà cung cấp trong `nha_cung_cap`: model này KHÔNG vào sổ model
chung, nên chỉ khi người gọi là quản trị (khoá quản trị hoặc phiên web quản trị) thì `/v1/models` mới liệt kê và `/v1/chat/completions`
(cùng `/v1/responses`, `/v1/messages`) mới gọi; khoá khách, kể cả phạm vi `*`, không thấy và gọi thẳng nhận đúng câu như model lạ;
combo và định tuyến tự động không bao giờ chọn nó. Chỉ tin `user` cuối được dùng (trợ lý tự giữ lịch sử theo người gọi, chung với nút
«Hỏi trợ lý» trên web); việc làm đi đúng đường của trợ lý (vai quản trị, công tắc dừng, trần việc, hàng duyệt). Stream: khung vai, câu
trả lời một khúc, `stop`, `[DONE]`; lượt hỏng giữa chừng thì gửi sự kiện lỗi `stream_interrupted` và đóng, không `[DONE]`. Module chưa cài
hoặc đã gỡ thì model không hiện và gọi như model lạ. Đã đo với nhà giả (`tests/module_rust_tro_ly.rs`); chưa thử bằng phiên web quản trị thật và Studio thật.

**Vòng quét máy trong mạng nhà** (`quan_tri/so_thiet_bi/quet.rs`) chạy mỗi 60 giây (`WEB2API_CHU_KY_SO_THIET_BI_GIAY`): gom máy từ các
module có khai địa chỉ MAC, ghi vào sổ và nhắn tin khi có máy lạ. Lần nạp sổ đầu tiên không báo. Vòng này chỉ đọc và nhắn tin, không
chặn máy nào. Nhiều máy lạ cùng lúc (hơn 5 máy và hơn nửa số máy đang có) thì gửi một tin rồi tạm dừng. Hỏi router và gửi tin đều ở ngoài
khoá sổ, nên việc quản trị duyệt trong lúc quét không bị ghi đè như bản Python.

**Trần tham số hành động** là 8 KB. Chuỗi mà module khai `maxLength` lớn hơn (âm thanh cho loa, tệp cấu hình) thì theo mức khai đó.
Yêu cầu của khách phải chờ duyệt vẫn giữ trần 8 KB vì được lưu vào kho.

**Trang riêng của module** ở `/m/<id>/…` lấy từ `modules/<id>/web/`, chỉ khi manifest khai `tab_web`. Không cần khoá như mọi tệp
giao diện, vì dữ liệu nằm sau `/api/*`. CSP không có `unsafe-*`, chỉ trang cùng gốc được nhúng.

**Nút trên trang thiết bị** vẽ theo lược đồ `tham_so` mà module khai. Tham số khai `"lay_tu": "<hành động>"` được trang tự lấy bằng
cách gọi hành động đó ngay trước khi chạy (mã xác nhận một lần), hành động cấp mã không hiện thành nút. Lần đầu quản trị bấm trên
một thiết bị chưa xác nhận, trang hỏi rồi gọi `POST /api/thiet-bi/{id}/xac-nhan`; các lần sau hành động thường chạy ngay, hành động
nguy hiểm vẫn hỏi mỗi lần. Hành động cần bí mật, mảng hay đối tượng mà không có `lay_tu` thì không vẽ nút.

Hành động khai `"chi_quan_tri": true` thì khoá khách nhận 403 ngay, không vào hàng chờ phê duyệt. Hành động nguy hiểm được ghi
vào nhật ký hai lần: ý định kèm tên người gọi trước khi chạm thiết bị, rồi kết quả. Hành động tự khai `"rui_ro": "nguy_hiem"`
(mở, đóng khoá cửa) luôn đòi xác nhận từng lần, kể cả khi quản trị đã hạ mức rủi ro của thực thể.

**Lệnh gõ qua kênh chat** (`may-la`, …) chỉ chạy trong tin nhắn riêng: module phải khai `"la_nhom": false`, thiếu cờ thì coi là
nhóm và chỉ trả câu nhắc. Nhật ký HTTP ghi mẫu tuyến (`/api/webhook/{module}/{ma}`), không ghi đường thật vì bí mật nằm trong đường.

Đã đo với máy chủ giả (`tests/module_rust_ai.rs`, `tests/module_rust.rs`, `tests/module_rust_kenh.rs`, `tests/module_rust_tuya.rs`, `tests/module_rust_mikrotik.rs`,
`tests/module_rust_mikrotik_dieu_khien.rs`,
`tests/module_rust_zte.rs`, `tests/module_rust_nha_tien_ich.rs`, `tests/module_rust_doi_song.rs`); chưa thử với thiết bị, bot và Trang thật.
