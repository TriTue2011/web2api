# Chuyển module AI sang Rust theo lát thuần

Ngày khảo sát: 29/11/2026. Lát đầu dùng chung, không chuyển toàn ứng dụng hoặc HTTP.
Số dòng dưới đây là Python vật lý đo lại từ `modules/<id>/**/*.py`, không phải LOC
của analyzer. Snapshot `rust/bao-cao/module-ai/ai-1/evidence/analyze.json` đo toàn
modules: 146 tệp, 49 đơn vị, 52.491 LOC; 3 ready /44 caution /2 blocked. Test ở
`test/`, nên analyzer báo test0 không có nghĩa chưa có kiểm thử.

## Kiến trúc và số đo chọn ranh giới

- Năm nơi tự mã hóa JSON SSE giống nhau: ChatGPT/Gemini `converter._doi_tuong_chunk`
  và các `chunk_*`, Claude `converter.chunk_sse`, Grok `converter._khuc_sse`,
  Muse `module._sse`. AI-1 gom JSON/framing/chunk vào một crate PyO3 ABI3 dùng chung,
  thay vì phân phối 5 binary theo module. Một helper được gọi mỗi chunk (không chỉ
  một lần mỗi request). Có benchmark so cả cầu nối; chưa profile tải sản xuất.
- `app/module_ai_thuan.py` là bản Python chuẩn; `app/rust_module_ai.py` là cầu nối mới
  tối thiểu để gộp nhánh sau. Không sửa tệp lõi `app/` hiện hữu hoặc phần SSE lõi
  `tuyen`/`chuyen_tiep` mà nhánh đợt3–7 đang sở hữu. Chỉ bật theo cờ
  `WEB2API_RUST_MODULE_AI_SSE=shadow|new`; mặc định off/giá trị lạ dùng Python.
- Không thêm trường bắt buộc vào manifest. Module mới thử import cầu nối, thiếu thì
  dùng biểu thức Python cũ; module cũ vẫn được worker nạp bình thường. Binary là
  artifact của máy chủ dùng chung, không phải mã Python module đóng băng vào Rust.
- `NguonGit` vẫn tải đúng commit và kiểm SHA blob (`app/nguon_git.py::bam_blob`,
  `_doc_blob`, `_giai_nen_kiem_tra`); `SoModule`/`kham_pha.nap_ma` giữ vòng đời module.
  Một worker Python sở hữu NguonGit/SoModule, snapshot catalog có thế hệ thuộc thiết
  kế lõi; crate này không giữ catalog, instance module, cache kết quả hoặc bí mật.
  `tu_xa` giữ header/binary/timeout/stream và không đi qua encoder mới.

## Bảng module và thứ tự

Độ nóng là tần suất suy từ caller, **không phải thời gian CPU đã đo**.

| Module / dòng | Phụ thuộc chính | Phần thuần có thể chuyển | Giữ Python / rủi ro | Độ nóng và đợt |
|---|---|---|---|---|
| chatgpt-web /3204 | httpx, app; UUID/time | payload messages, trích sự kiện, JSON/SSE, model slug | HTTP, đăng nhập/JWT, tích lũy hội thoại; role/ảnh khác nhà cung cấp | SSE mỗi delta; AI-1 encoder; AI-3 payload/parser |
| claude-web /1921 | httpx, app | prompt, completion/text delta, chunk, model mapping | HTTP/cookie, state hội thoại; completion vs delta khác nhau | mỗi event; AI-1 chunk; AI-3 parser |
| gemini-web /2826 | httpx, app, regex | khung NDJSON có độ dài, trích ứng viên, tools/schema, prompt, SSE | HTTP/cookie và bộ lọc protocol có trạng thái; không gộp NDJSON với SSE | mỗi khung/delta; AI-1 encoder/tools nguyên dạng; AI-4 NDJSON |
| gemini-api /565 | httpx, ipaddress, base64, app | camel/payload Veo, capability/model, ánh xạ lỗi | ChuyenTiepOpenAI, tải video/SSRF/IP pinning, polling | mỗi request; AI-5 lỗi/payload |
| grok-web /2374 | websockets, httpx, app | prompt/role, chế độ, JSON/SSE, chọn event/delta | WebSocket/browser/cookie, cancel/retry; lỗi giữa stream không stop/DONE | mỗi delta; AI-1 encoder; AI-3 events |
| grok-api /137 | app, urllib | base URL và ánh xạ lỗi (sát bảo mật, record riêng) | ChuyenTiepOpenAI, tài khoản/khóa/quyền | mỗi request; AI-5 lỗi |
| openaicodex /2246 | httpx, OAuth/PKCE, app | chat→Responses, event→OpenAI chunk, gộp JSON/usage, header hạn mức | OAuth/token/refresh locks, HTTP và retry; tool delta có chỉ số trạng thái | mỗi event; AI-2 Responses/tools |
| antigravity /244 | httpx, app | lọc model, chuẩn hóa kết quả cài/health | ModuleTuXa/cầu nối dịch vụ, xác thực/đăng nhập | mỗi request/health; AI-6, lợi ích CPU thấp |
| muse2api /2307 | curl_cffi, noise, google.protobuf, app | prompt, event_text/is_genuine_reply, protobuf/envelope và SSE | curl_cffi TLS/WebSocket, Noise, poll/thread/cancel/cookie; không tự viết lại crypto | mỗi event; AI-1 encoder; AI-4 protobuf sau fixture |
| anh-ai /4155 | curl_cffi, Pillow, app | 11 adapter payload/error/response, metadata ảnh/base64 | provider HTTP, xử lý ảnh Pillow, hàng đợi/thread/đĩa, URL/SSRF | mỗi ảnh/request; AI-6 adapter |
| tro-ly /1081 | app, regex, unicodedata, kho | chọn/xếp công cụ, budget/token ước lượng, mảnh prompt | gọi AI qua lõi, kho/lịch sử/lock; không thay tokenizer bằng công thức khác | mỗi request + mỗi công cụ; AI-7 batch tool selection |
| tro-ly-giao-vien /3413 | app, httpx, regex, kho | trích JSON chấm, chuẩn hóa đáp án, mục lục, prompt và budget | gọi AI qua lõi, tệp lớp/đề/điểm, template/IO, random/time | mỗi bài/request; AI-7 sau tro-ly |

Chưa có tokenizer dùng chung chính xác để chuyển: nhiều response đang báo usage0.
Không thay usage bằng số ước lượng mới. Không gom `messages`/`tools` giữa nhà cung cấp
trước khi record từng hợp đồng; Muse/Grok/Claude nối role và multipart khác nhau.

Analyzer xếp grok-api đầu vì nhỏ (readiness77), nhưng chỉ là glue quanh lõi. Các
module lớn caution/readiness0; anh-ai blocked vì dynamic-code. Các fit unknown:
app là import nội bộ, curl_cffi/Noise không có ánh xạ đủ; httpx→reqwest và
websockets→tokio-tungstenite good trên bảng chưa chứng minh TLS/cancel tương đương;
protobuf→prost good nhưng envelope phải record byte trước. AI-1 không thay các phụ
thuộc này, chỉ PyO3 và serde_json với Cargo.lock, Rust1.91.

## Rủi ro, kiểm chứng và lùi

- Bytes phải giống tuyệt đối: thứ tự khóa, `, ` / `: `, Unicode/control/newline,
  tool_calls/finish_reason; Rust không đổi ID/thời gian, [DONE] hay lỗi giữa stream.
- Đường native mã hóa cây exact dict/list/str/int/bool/None; Python giữ float/NaN,
  tuple, lớp con, khóa không-string, surrogate và vòng lặp/quá64 tầng. Nhánh này
  gọi oracle trực tiếp, không tuyên bố đã thay toàn bộ json.dumps hoặc parser provider.
- Adapter new lỗi native/kiểu kết quả sai thì lùi Python; shadow trả bytes/ngoại lệ
  Python, chỉ log mã cố định, không log dữ liệu khách. Extension cache theo tiến trình;
  không có extension vẫn chạy, cờ off không thử import native.
- Record dữ liệu giả và lời gọi test Python, diff100%, shadow, cargo test và gate.
  Test module và core liên quan theo off/shadow/new, không gọi nhà cung cấp thật.
  Kết quả, giới hạn hiệu năng và phần chưa kiểm ghi ở báo cáo, không suy gate đơn vị
  thành toàn ứng dụng đã chuyển. AI-2 trở đi đang open, không nhận là đã port.
- Lùi bằng cờ off ở lần vận hành được phép; không restart dịch vụ trong lượt này.
  Không đổi cấu hình proxy, worker, manifest, dữ liệu hoặc nhị phân module Git.
