# Hợp đồng Đợt 6 — Chuyển tiếp, Điều phối Combo và Luồng SSE

Tài liệu đặc tả hợp đồng chi tiết của lớp chuyển tiếp (`app/chuyen_tiep.py`), điều phối combo (`app/combo.py`), chuẩn phân loại lỗi (`app/kham_pha.py`) và vòng đời luồng SSE/nhị phân ở tầng tuyến (`app/tuyen.py`), phục vụ phân tách ranh giới THUẦN (sans-I/O, port sang Rust ở đợt 6b) và phần I/O bất đồng bộ giữ tại Python.

---

## Phần 1: Tổng quan & bản đồ nơi gọi

### 1.1. Nơi dùng trong `app/`

Kết quả kiểm chứng trực tiếp bằng `grep` và đọc mã nguồn cho thấy `app/chuyen_tiep.py` được nhập trực tiếp hoặc liên kết hợp đồng tại các tệp sau trong `app/`:

| Tệp | Dòng | Ký hiệu nhập / liên kết | Vai trò sử dụng |
| :--- | :--- | :--- | :--- |
| `app/tu_xa.py` | L34, L421 | `ChuyenTiepOpenAI`, `TransportGhimIp`, `doc_phan_hoi_co_tran` | Tạo `_ct` cho module từ xa / nút GPU (`chat`, `noi`, `nghe`, `anh_sua`, `models`, `suc_khoe`, `dung`) và gọi `/health` qua `TransportGhimIp` + `doc_phan_hoi_co_tran`. |
| `app/so_module.py` | L145 | `ChuyenTiepOpenAI` | `kiem_nha_cung_cap_tu_xa`: dựng thể hiện tạm `ChuyenTiepOpenAI(..., kiem_ip=_dia_chi_bi_chan)` để gọi `kiem_khoa` và `models` khi kiểm nhà cung cấp từ xa. |
| `app/nut_gpu.py` | L25 | `TransportGhimIp`, `doc_phan_hoi_co_tran` | Thăm dò/đọc JSON có trần và ghim IP cho nút GPU. |
| `app/tai_url_khong_tin.py` | L27, L230 | `TransportGhimIp`, `lam_sach_content_type`, `LoiDichBiChan` | Tải URL không tin cậy (chống SSRF/DNS rebinding, làm sạch `Content-Type`, bắt `LoiDichBiChan` -> `LoiTaiUrl("ip_bi_chan", ...)`). |
| `app/nguon_git.py` | L46 | `TransportGhimIp`, `iso` | Ghim IP khi tải cây/blob từ nguồn Git và định dạng mốc thời gian ISO UTC. |
| `app/luong_dung_tai_khoan.py` | L3 (liên kết ngược từ `app/chuyen_tiep.py` L608) | `ghi_luot` (nhập lười trong `ChuyenTiepOpenAI._ghi_so_lieu`) | Ghi thụ động số lượt, token vào/ra và header hạn mức theo `tai_khoan_id` (429 / 2xx). |
| `app/kham_pha.py` | L39, L198, L248–256, L325–333 | `LOAI_LOI_CHUAN`, `phan_loai_loi_mac_dinh`, hợp đồng `Module` | Cung cấp chuẩn phân loại lỗi trung lập cho `chuyen_tiep.py` và `combo.py`; quy định chữ ký `Module` (`nap`, `cai`, `chat`, `models`, `suc_khoe`, `dung`, `anh`, `noi`, `nghe`, `anh_sua`, `phan_loai_loi`). |
| `app/combo.py` | L876 (tham chiếu thiết kế) | `BoCauChi`, `BoHanMuc`, `BoDinhPhien`, `BoDieuPhoiCombo` | Điều phối chuỗi bước model (mỗi bước trỏ tới module thường, trong đó nhiều module AI bọc `ChuyenTiepOpenAI`); tái sử dụng cùng hợp đồng stream 200 / sự kiện lỗi SSE `stream_interrupted`. |
| `app/tuyen.py` | L356, L374, L463–568, L581–609 | `BoDieuPhoiCombo`, `_luong_sse_chuan_hoa`, `_dong_luong_module`, `PhanHoiDong`, `_tra_ve`, `v1_chat` | Định tuyến `/v1/chat/completions`, chạy module/combo, bọc luồng SSE chuẩn hoá + keep-alive và đóng iterator an toàn. |

### 1.2. Nơi dùng trong `modules/`

Kiểm chứng bằng `grep` trên toàn bộ `modules/` (gồm 19 tệp thuộc 18 thư mục module):

| Module & Tệp | Dòng | Ký hiệu nhập từ `app.chuyen_tiep` |
| :--- | :--- | :--- |
| `modules/gemini-api/module.py` | L42–51 | `ChuyenTiepOpenAI`, `LoiDichBiChan`, `LuongNhiPhan`, `PhanHoiQuaLon`, `TransportGhimIp`, `doc_phan_hoi_co_tran`, `ds_khoa`, `tra_loi_json` |
| `modules/grok-api/module.py` | L25 | `ChuyenTiepOpenAI`, `ds_khoa` |
| `modules/antigravity/module.py` | L14–19 | `ChuyenTiepOpenAI`, `PhanHoiQuaLon`, `doc_phan_hoi_co_tran`, `tra_loi_json` |
| `modules/khoa-cua/dam_may.py` | L36 | `TransportGhimIp`, `doc_phan_hoi_co_tran`, `PhanHoiQuaLon` |
| `modules/tuya/dam_may.py` | L42–46 | `PhanHoiQuaLon`, `TransportGhimIp`, `doc_phan_hoi_co_tran` |
| `modules/home-assistant/module.py` | L29 | `PhanHoiQuaLon`, `TransportGhimIp`, `doc_phan_hoi_co_tran` |
| `modules/may-dang-nhap/module.py` | L33 | `TransportGhimIp`, `doc_phan_hoi_co_tran`, `PhanHoiQuaLon` |
| `modules/zte-e2633/module.py` | L53 | `PhanHoiQuaLon`, `doc_phan_hoi_co_tran` |
| `modules/nhaptaikhoan/module.py` | L203, L220 | `TransportGhimIp`, `PhanHoiQuaLon`, `doc_phan_hoi_co_tran` |
| `modules/grok-web/module.py` | L46 | `ds_khoa` |
| `modules/grok-web/client.py` | L37 | `TransportGhimIp` |
| `modules/register/module.py` | L81 | `TransportGhimIp` |
| `modules/chay-ma/module.py` | L38 | `TransportGhimIp` |
| `modules/claude-web/client.py` | L20 | `TransportGhimIp` |
| `modules/gemini-web/client.py` | L317 | `TransportGhimIp` |
| `modules/chatgpt-web/client.py` | L318 | `TransportGhimIp` |
| `modules/lich-ics/lich.py` | L819 | `LoiDichBiChan`, `TransportGhimIp` |
| `modules/cameranha/module.py` | L32 | `TransportGhimIp` |
| `modules/van-phong/module.py` | L61 | `TransportGhimIp` |
| `modules/vnc-xa/module.py` | L28–33 | `LoiDichBiChan`, `PhanHoiQuaLon`, `TransportGhimIp`, `doc_phan_hoi_co_tran` |

### 1.3. Luồng `BoDieuPhoiCombo` và vòng đời stream ở `app/tuyen.py`

```text
POST /v1/chat/completions (app/tuyen.py::v1_chat)
  │
  ├─► _than_json(request) -> dict thô (giữ nguyên trường lạ như thought_signature)
  ├─► _module_theo_model(request, than) -> (id_, m)
  │     ├─► model gọi combo (combo/<tên> hoặc tên trần khớp combo)
  │     │     └─► BoDieuPhoiCombo(ten, cb, so, request, phan_giai=_module_cho_model)
  │     └─► model module thường -> thể hiện Module
  │
  ├─► nếu m KHÔNG phải BoDieuPhoiCombo:
  │     └─► chay_chat_theo_tai_khoan(...) (nếu trả None -> đi nhánh goi)
  ├─► nhánh chuẩn: goi(m, "chat", than, stream=stream)
  │     │
  │     ├── [Module dùng ChuyenTiepOpenAI]
  │     │     └─► chat(): xoay khoá, chỉ đổi khoá TRƯỚC byte đầu;
  │     │         200 & stream=True -> (200, hd, LuongSSE(r, ...))
  │     │
  │     └── [BoDieuPhoiCombo]
  │           └─► _chay("chat", ...): _hop_le -> _xep -> lặp bước trong trần `han`
  │                 └─► _thu(..., stream=True): gọi bước (thử lại nhanh 1 lần nếu rớt
  │                     không có mã HTTP và <= thu_lai_nhanh_giay()), nếu 2xx & async-iter
  │                     thì await __anext__() lấy khúc đầu `dau` TRƯỚC khi chốt bước;
  │                     chốt bước -> _phat(dau, it, ...) yield `dau` rồi từng khúc,
  │                     lỗi sau byte đầu -> yield _su_kien_loi(...), finally -> _dong(it).
  │
  ├─► nếu ma == 200:
  │     ├─► stream and hasattr(noi_dung, "__aiter__"):
  │     │     noi_dung = _luong_sse_chuan_hoa(noi_dung, sse_giu_giay(), sse_dem_toi_da_bytes())
  │     └─► isinstance(noi_dung, bytes):
  │           noi_dung = _chuan_hoa_chat_thuong(noi_dung)
  │
  └─► _tra_ve(ma, headers, noi_dung)
        ├─► bytes/str -> bỏ content-length cũ, trả Response
        └─► iterator  -> bỏ {content-length, content-encoding, transfer-encoding},
                         trả PhanHoiDong (bảo đảm gọi aclose() đúng 1 lần trong finally)
```

---

## Phần 2: Hợp đồng vào/ra chi tiết từng hàm & lớp

### 2.1. Hằng số chuẩn

#### Trong `app/chuyen_tiep.py`
- `MAU_CONTENT_TYPE = re.compile(r"^[a-zA-Z0-9!#$&^_.+-]+/[a-zA-Z0-9!#$&^_.+-]+$")` (L116)
- `NGHI_429_MAC_DINH = 60.0` (L309) — giây nghỉ mặc định khi thiếu/hỏng `Retry-After`.
- `NGHI_429_TRAN = 600.0` (L310) — trần giây nghỉ cho 429.
- `NGHI_KHOA_HONG = 3600.0` (L311) — giây nghỉ khi khoá bị coi là hỏng (401/403 hoặc thua phân xử 400).
- `NGHI_KHA_NANG = 86400.0` (`24 * 3600.0`, L312) — giây nghỉ khi khoá bị từ chối khả năng tốn tiền (401/403, 429 lần đầu chưa từng dùng được, thua phân xử 400).
- `NGHI_MODEL_KHONG_CO = 21600.0` (`6 * 3600.0`, L313) — giây ghi sổ `(khoa, model)` không có model khi 404.
- `KHONG_CO_TOI_DA = 1000` (L316) — số mục tối đa trong `_khong_co`.
- `MODEL_DUOC_TOI_DA = 1000` (L317) — số mục tối đa trong `_model_duoc`.
- `MODEL_KHOA_TOI_DA = 256` (L320) — độ dài tối đa của tên `model` trước khi dùng làm khoá dict trong `chat()`.
- `KetQuaChat = tuple[int, dict, bytes | AsyncIterator[bytes]]` (L380).
- Thuộc tính lớp trên `ChuyenTiepOpenAI` (L424–428):
  - `TIMEOUT_KET_NOI = 10.0`
  - `TIMEOUT_DOC = 120.0`
  - `TIMEOUT_DOC_STREAM = 60.0`
  - `TIMEOUT_KIEM = 10.0`
  - `DEM_MODELS_GIAY = 600.0`

#### Trong `app/kham_pha.py`
- `LOAI_LOI_CHUAN = {"khoa_hong", "het_han_muc", "khong_co_o_khoa", "yeu_cau_sai", "may_chu_loi", "chan_vung", "khong_ro"}` (L248–256).

#### Trong `app/combo.py`
- `TRAN_SO_BUOC = 20` (L59)
- `TRAN_KHA_NANG = 20` (L60)
- `TRAN_MO_TA = 500` (L61)
- `TRAN_PHIEN_DINH = 2000` (L62)
- `TRAN_USER_BAM = 256` (L63)
- `TRAN_TIN_BAM = 2000` (L64)
- `TRAN_THAN_LOI = 65536` (L65)
- `TIMEOUT_NUA_MO = 30.0` (L66)
- `TIMEOUT_MODELS = 5.0` (L67)
- `NGHI_429_MAC_DINH = 60.0` (L68)
- `NGHI_429_TRAN = 600.0` (L69)
- `TEN_DANH_RIENG = {"combo", "trang-thai"}` (L71)
- `MAU_MODEL_BUOC = re.compile(r"[A-Za-z0-9][A-Za-z0-9._-]{0,40}/[\x21-\x7e]{1,200}")` (L74)
- `TRAN_DUONG_TIEU_DE = 2048` (L106)
- `NOI_DUONG = " > "` (L121)

#### Trong `app/tuyen.py`
- `_HET_SU_KIEN = re.compile(rb"\r?\n\r?\n")` (L455)
- `_KEEP_ALIVE = b": keep-alive\n\n"` (L456)
- Biến môi trường mặc định: `WEB2API_SSE_GIU_GIAY = 15.0` (L423), `WEB2API_SSE_DEM_TOI_DA_KB = 1024` (L433).

---

### 2.2. Hàm mức module và lớp phụ trợ trong `app/chuyen_tiep.py`

1. **`tieu_de_cho_khach(r: httpx.Response, kieu_mac_dinh: str) -> dict[str, str]`** (L119–128)
   - Đầu vào: phản hồi `httpx.Response`, chuỗi MIME mặc định.
   - Đầu ra: `{"content-type": r.headers.get("content-type", kieu_mac_dinh)}`. Lọc bỏ mọi header khác (như `Set-Cookie`, `Content-Length`, `Content-Encoding`, `Retry-After`, CORS, `Server`, ...).

2. **`lam_sach_ten_tep(ten: str, mac_dinh: str = "tep") -> str`** (L166–179)
   - Đầu vào: `ten` do khách khai, `mac_dinh` (mặc định `"tep"`).
   - Xử lý: `urllib.parse.unquote(str(ten or ""))` (nuốt lỗi nếu unquote lỗi), xoá ký tự điều khiển `[\x00-\x1f\x7f]`, đổi `\` thành `/`, lấy phần sau `/` cuối cùng, `strip()`, bỏ mọi dấu `.` đầu chuỗi (`while s.startswith("."): s = s.lstrip(".")`), `strip()` lại. Trả `s or mac_dinh`.

3. **`lam_sach_content_type(ct: str) -> str`** (L182–187)
   - Đầu vào: `ct`. Trả `s = str(ct or "").strip()` nếu khớp `MAU_CONTENT_TYPE`, ngược lại `"application/octet-stream"`.

4. **`phan_hoi_toi_da_mb() -> float`** (L190–197), **`phan_hoi_toi_da_bytes() -> int`** (L200–204), **`phan_hoi_toi_da_giay() -> float`** (L207–214)
   - Đọc mỗi lượt từ `WEB2API_PHAN_HOI_TOI_DA_MB` (mặc định `32.0`) và `WEB2API_PHAN_HOI_TOI_DA_GIAY` (mặc định `300.0`).
   - Nếu không parse được số thực, `<= 0`, `NaN`, hoặc `inf` → rơi về mặc định (`32.0` MB / `32 * 1024 * 1024` bytes / `300.0` giây). Không thể tắt giới hạn.

5. **`PhanHoiQuaLon(Exception)`** (L217–224)
   - `__init__(self, da_nhan: int, tran_bytes: int)`: gán `self.da_nhan`, `self.tran_bytes`, thông điệp `f"vượt trần {tran_bytes / (1024 * 1024):.0f} MB ({tran_bytes} bytes)"`.

6. **`async doc_phan_hoi_co_tran(r: httpx.Response, tran_bytes: int | None = None, tran_giay: float | None = None) -> bytes`** (L227–258)
   - Mặc định lấy `tran_bytes = phan_hoi_toi_da_bytes()`, `tran_giay = phan_hoi_toi_da_giay()`.
   - Mở `asyncio.timeout(tran_giay)`, lặp `r.aiter_bytes()` cộng dồn vào `bytearray`: nếu `len(dem) + len(khuc) > tran_bytes` → ném `PhanHoiQuaLon(len(dem) + len(khuc), tran_bytes)`.
   - Quá giờ → ném `TimeoutError`. Lỗi mạng → ném nguyên ngoại lệ từ `aiter_bytes()` (thường là `httpx.HTTPError`).
   - Trong `finally`: luôn chạy `await asyncio.shield(r.aclose())` cho mọi đường thoát (kể cả `CancelledError`).

7. **`LuongNhiPhan`** (L131–163)
   - `__init__(self, r: httpx.Response, log: logging.Logger, ten: str)`: giữ `_r`, `_it = r.aiter_bytes()`, `_log`, `_ten`.
   - `__aiter__(self)` → `self`.
   - `async __anext__(self) -> bytes`: đọc `await self._it.__anext__()`; khi `StopAsyncIteration` → `await self.aclose()` rồi `raise`; khi `httpx.HTTPError` → ghi `log.warning`, `await self.aclose()`, rồi `raise` (không nuốt lỗi để tầng gọi cắt kết nối).
   - `async aclose(self) -> None`: `try: await self._it.aclose() finally: await self._r.aclose()`.

8. **`LuongSSE`** (L261–306)
   - `__init__(self, r: httpx.Response, log: logging.Logger, ten: str)`: giữ `_r`, `_it = r.aiter_lines()`, `_log`, `_ten`, `_da_loi = False`, `_da_dong = False`.
   - `__aiter__(self)` → `self`.
   - `async __anext__(self) -> bytes`:
     - Nếu `_da_loi` hoặc `_da_dong` → ném `StopAsyncIteration`.
     - Thành công → `(dong + "\n").encode("utf-8")`.
     - `StopAsyncIteration` → `await self.aclose()`, ném lại.
     - `httpx.HTTPError` → đặt `_da_loi = True`, ghi `log.warning`, `await self.aclose()`, trả về sự kiện SSE lỗi `data: {"error": {"message": f"{self._ten}: luồng đứt giữa chừng ({type(e).__name__})", "type": "api_error", "code": "stream_interrupted"}}\n\n` (UTF-8 `bytes`), sau đó lần kế sẽ dừng vì `_da_loi == True`.
     - `Exception` khác → `await self.aclose()`, ném lại.
   - `async aclose(self) -> None`: kiểm cờ `if not self._da_dong`, đặt `self._da_dong = True`, đóng `_it` và `_r` trong `try/finally`.

9. **`LoiDichBiChan(httpx.ConnectError)`** (L322–324)
   - Ngoại lệ đánh dấu IP đích bị chặn lúc kết nối (DNS rebinding / SSRF). Là lớp con của `httpx.ConnectError`.

10. **`TransportGhimIp(httpx.AsyncBaseTransport)`** (L327–377)
    - `__init__(self, kiem_ip: Callable[[IPv4Address | IPv6Address], str | None], goc: httpx.AsyncBaseTransport | None = None)`.
    - `async handle_async_request(self, request: httpx.Request) -> httpx.Response`:
      - Kiểm `may = request.url.host`, `cong = request.url.port or (443 if scheme == "https" else 80)`.
      - Nếu `may` là IP chữ → `[ipaddress.ip_address(may)]` (`la_ip_chu = True`).
      - Ngược lại (`la_ip_chu = False`): phân giải DNS qua `loop.getaddrinfo(may, cong, type=SOCK_STREAM)`; `OSError` → ném `httpx.ConnectError("không phân giải được tên máy", request=request)`. Lọc trùng giữ thứ tự.
      - Duyệt danh sách IP: chọn IP đầu tiên mà `self._kiem_ip(ip) is None`. Không IP nào qua → ghi log `web2api.chuyen_tiep` (không đưa IP vào thông điệp trả khách) và ném `LoiDichBiChan("đích trỏ vào dải bị chặn lúc kết nối", request=request)`.
      - Nếu `not la_ip_chu`: ghi đè `request.url = request.url.copy_with(host=str(chon))`, và nếu `https` thì gắn `request.extensions = {**request.extensions, "sni_hostname": may}`.
      - Chuyển tiếp cho `self._goc.handle_async_request(request)`.
    - `async aclose(self) -> None`: đóng `self._goc`.

11. **`ds_khoa(gia_tri) -> list[str]`** (L383–394)
    - Nhận `list` hoặc `str` (tách theo `,`, xuống dòng, khoảng trắng); bỏ rỗng, bỏ trùng giữ thứ tự. Kiểu khác trả `[]`.

12. **`doc_retry_after(gia_tri: str | None, bay_gio: float) -> float`** (L397–411)
    - Parse số thực giây; nếu không được thì thử `email.utils.parsedate_to_datetime(gia_tri).timestamp() - bay_gio`.
    - Thiếu/hỏng/`NaN` → `NGHI_429_MAC_DINH` (`60.0`). Kẹp trong `[1.0, NGHI_429_TRAN]` (`[1.0, 600.0]`).

13. **`iso(t: float) -> str`** (L414–415)
    - `datetime.fromtimestamp(t, timezone.utc).isoformat(timespec="seconds")`.

14. **`tra_loi_json(ma: int, du_lieu, headers: dict | None = None) -> KetQuaChat`** (L418–419)
    - Trả `(ma, {"content-type": "application/json", **(headers or {})}, json.dumps(du_lieu, ensure_ascii=False).encode())`.

---

### 2.3. Lớp `ChuyenTiepOpenAI` (`app/chuyen_tiep.py` L422–1087)

#### Trạng thái bộ nhớ của thể hiện (`__init__`, L430–490)
- Tham số cấu hình: `ten`, `tien_to`, `base_url` (`rstrip("/")`), `khoa` (`list(khoa) or [""]`), `doi_id_model`, `phan_loai_loi`, `kha_nang` (`tuple`), `goi_y_tu_choi_kha_nang` (`strip()`), `kiem_ip`, `header_them`, `tai_khoan_id`.
- `_chuoi_nhay_cam`: `[k for k in self.khoa if k] + [v for v in self.header_them.values() if v]`.
- Trạng thái xoay & sức khoẻ trong RAM:
  - `_vi_tri: int = 0` — con trỏ round-robin.
  - `_nghi: dict[str, float] = {}` — `{khoa: epoch_het_nghi}` cho chat.
  - `_nghi_ma: dict[str, int] = {}` — `{khoa: ma_http}` gây nghỉ chat (`429` hoặc `401/403/400`).
  - `_chat_duoc: set[str] = set()` — khoá từng trả 200 cho chat.
  - `_model_duoc: dict[tuple[str, str], None] = {}` — cặp `(khoa, model)` từng trả 200 (trần `MODEL_DUOC_TOI_DA = 1000`, FIFO).
  - `_khong_co: dict[tuple[str, str], float] = {}` — sổ `(khoa, model)` bị 404 (trần `KHONG_CO_TOI_DA = 1000`, dọn hết hạn trước rồi FIFO).
  - `_kn: dict[tuple[str, str], dict] = {}` — `{(khoa, kha_nang): {"dung_duoc": bool, "ma": int|None, "den": float}}`.
  - `_dem: dict[str, dict] = {}` — `{khoa: {"luot": {viec: int}, "so_429": int, "dung_cuoi": float|None, "lan_429_cuoi": float|None}}`.
  - `_dang_dung: str | None = None` — khoá phục vụ 2xx gần nhất.
  - `_dem_models: list[dict] | None = None`, `_dem_luc: float = 0.0`.
  - `_khach: httpx.AsyncClient | None = None`, `_dong_ho: Callable[[], float] = time.time`.

#### Bảng phương thức của `ChuyenTiepOpenAI`

| Phương thức | Chữ ký & kiểu trả về | Hành vi, ngoại lệ & tác dụng phụ |
| :--- | :--- | :--- |
| `_client` | `() -> httpx.AsyncClient` | Tạo lười `AsyncClient(follow_redirects=False, transport=TransportGhimIp(self._kiem_ip) if self._kiem_ip is not None else None)`. |
| `_tieu_de` (`@staticmethod`) | `(khoa: str) -> dict` | `{"Authorization": f"Bearer {khoa}"}` nếu `khoa` khác rỗng, ngược lại `{}`. |
| `_tieu_de_day_du` | `(khoa: str) -> dict` | Ghép `_tieu_de(khoa)` + `self.header_them`. |
| `che_khoa` | `(van_ban: str) -> str` | Thay mọi phần tử trong `_chuoi_nhay_cam` bằng `app.kho.che(chuoi)`. |
| `nhan_khoa` | `(khoa: str) -> str` | `che(khoa)` nếu `khoa` khác rỗng, ngược lại `"(không khoá)"`. |
| `phan_loai_loi` | `(ma: int, loi: dict, boi_canh: dict) -> str` | Gọi hook `_phan_loai_loi(ma, loi, boi_canh)` (ném lỗi → `"khong_ro"`); nếu `None` → `phan_loai_loi_mac_dinh(ma)`; giá trị ngoài `LOAI_LOI_CHUAN` → `"khong_ro"`. |
| `chuan_hoa_loi` | `(ma: int, noi_dung: bytes) -> dict` | Gọi `self.loi_va_loai(ma, noi_dung, {})[0]`. |
| `loi_va_loai` | `(ma: int, noi_dung: bytes, boi_canh: dict) -> tuple[dict, str]` | Parse JSON (bóc `j[0]` nếu là list), lấy `error.message` / `error.status` / `error.code` hoặc decode UTF-8 tối đa 500 ký tự, che khoá, dựng `{"error": {"message", "type": loai_theo_ma(ma), "code"}}`, gọi `phan_loai_loi`. |
| `doi_model` | `(body: dict) -> dict` | Bản sao nông `dict(body)`; nếu `model` bắt đầu bằng `f"{self.tien_to}/"` thì cắt tiền tố. Không lọc trường lạ. |
| `_ghi_model_duoc` | `(khoa: str, model: str) -> None` | Nếu chưa có và `len >= MODEL_DUOC_TOI_DA` (1000) thì pop mục cũ nhất; đặt `_model_duoc[(khoa, model)] = None`. |
| `_ghi_khong_co` | `(khoa: str, model: str, het_han: float) -> None` | Dọn mọi mục có `h <= _dong_ho()`, nếu chưa có và `len >= KHONG_CO_TOI_DA` (1000) thì pop mục cũ nhất; đặt `_khong_co[(khoa, model)] = het_han`. |
| `_ghi_dung` | `(khoa: str, viec: str, ma: int) -> None` | Nếu `200 <= ma < 300`: tăng `_dem[khoa]["luot"][viec]`, cập nhật `dung_cuoi`, đặt `_dang_dung = khoa`. Nếu `ma == 429`: tăng `so_429`, cập nhật `lan_429_cuoi`. |
| `_ghi_so_lieu` | `(ma: int, viec: str, headers=None, noi_dung: bytes \| None = None) -> None` | Nếu có `_tai_khoan_id`, đọc `usage.prompt_tokens`/`completion_tokens` (khi `noi_dung <= 4 MiB`), gọi `luong_dung_tai_khoan.ghi_luot(...)`. Nuốt mọi ngoại lệ. |
| `_han_muc` | `(khoa: str, bay_gio: float) -> list[dict]` | Dựng danh sách trạng thái cho `"chat"` và từng `kn` trong `self.kha_nang` theo đúng hợp đồng `han_muc` (`toi_da` luôn `None`). |
| `_con_nghi` | `(bay_gio: float) -> int` | `max(1, int(min(self._nghi.values()) - bay_gio + 0.999))` nếu `_nghi` khác rỗng, ngược lại `60`. |
| `chat` (async) | `(body: dict, stream: bool) -> KetQuaChat` | Xoay round-robin (`_vi_tri` dịch +1), lọc `_nghi <= bay_gio` (trống → 429 `rate_limit_exceeded` + `retry-after`). Kiểm `len(model) <= 256` (vượt → 400 `invalid_request`). Lọc ưu tiên cặp không nằm trong `_khong_co` (nếu tất cả trong `_khong_co` thì vẫn giữ `ung_vien`). Gửi `POST {base_url}/chat/completions`:<br>- `LoiDichBiChan` → trả ngay 502 `ssrf_blocked`.<br>- `TimeoutException` / `HTTPError` → lưu `loi_cuoi` (504 `timeout` / 502 `upstream_unreachable`), thử thêm tối đa 1 khoá (`da_thu_lai`).<br>- `200`: đánh dấu `_chat_duoc.add(khoa)`, `_ghi_dung(..., 200)`, `_ghi_model_duoc`, xoá `(khoa, model)` khỏi `_khong_co`; phạt `nghi_ngo` (nghỉ `NGHI_KHOA_HONG`, `_nghi_ma=400`), phạt `khong_co` (`NGHI_MODEL_KHONG_CO`); nếu `stream` → `_ghi_so_lieu(200, "chat", r.headers)` và trả `(200, hd, LuongSSE)`; nếu không stream → `doc_phan_hoi_co_tran(r)` (bắt `PhanHoiQuaLon` → 502, `TimeoutError` → 504), `_ghi_so_lieu(200, "chat", r.headers, noi_dung)`, trả `(200, hd, noi_dung)`.<br>- Khác `200`: đọc thân bằng `doc_phan_hoi_co_tran(r)` (bắt `PhanHoiQuaLon` → 502, `TimeoutError` → 504), gọi `loi_va_loai(ma, noi_dung, {"viec": "chat", "model": model, "khoa": khoa})`:<br>  - `chan_vung` → trả ngay `loi_cuoi`.<br>  - `het_han_muc` → nghỉ `doc_retry_after`, `_nghi_ma=429`, `_ghi_dung(..., 429)`, `_ghi_so_lieu(429, ...)`, `continue`.<br>  - `khoa_hong` → nghỉ `NGHI_KHOA_HONG`, `_nghi_ma=ma`, `_chat_duoc.discard(khoa)`, `continue`.<br>  - `khong_co_o_khoa` → `_ghi_khong_co(..., NGHI_MODEL_KHONG_CO)`, `continue`.<br>  - `yeu_cau_sai` → trả ngay `loi_cuoi`.<br>  - `khong_ro`: nếu `ma == 400` và `khoa not in _chat_duoc` → `nghi_ngo.append`, `loi_so_sanh = loi_cuoi`, `continue`; nếu đã trong `_chat_duoc` → `discard`, trả `loi_cuoi`. Tương tự `ma == 404` với `_model_duoc`/`khong_co`. `ma < 500` khác → trả `loi_cuoi`.<br>  - `may_chu_loi` hoặc `ma >= 500` → thử thêm tối đa 1 khoá (`da_thu_lai`).<br>- Hết vòng: nếu `loi_cuoi[0] < 500 and loi_so_sanh is not None` → trả `loi_so_sanh`; nếu `loi_cuoi[0] == 429` → gắn `retry-after: str(_con_nghi(bay_gio))`. |
| `_chuyen_dong` | `(r: httpx.Response) -> LuongSSE` | Trả `LuongSSE(r, self.log, self.ten)`. |
| `noi` (async) | `(body: dict) -> KetQuaChat` | Gọi `goi_kha_nang("noi", "đọc văn bản thành giọng nói", "POST", f"{self.base_url}/audio/speech", json_than=self.doi_model(body), tieu_de=self._tieu_de_day_du, stream=True, kieu_mac_dinh="audio/mpeg")[1]`. |
| `chuyen_multipart` (async) | `(endpoint: str, kha_nang: str, viec: str, yc: YeuCauDaPhan) -> KetQuaChat` | Đổi tiền tố `model` trong `yc.truong`, ép giá trị sang `str`/`list[str]`, làm sạch `ten_tep` (`lam_sach_ten_tep`, mặc định `f"{ten_truong}.bin"`) và `content_type` (`lam_sach_content_type`), gọi `goi_kha_nang`. |
| `nghe` (async) | `(yc: YeuCauDaPhan) -> tuple[int, dict, bytes]` | Gọi `chuyen_multipart("audio/transcriptions", "nghe", "nhận dạng giọng nói", yc)`. |
| `anh_sua` (async) | `(yc: YeuCauDaPhan) -> tuple[int, dict, bytes]` | Gọi `chuyen_multipart("images/edits", "anh_sua", "sửa ảnh", yc)`. |
| `_ghi_kn` | `(khoa: str, kha_nang: str, **gia_tri) -> None` | Cập nhật `_kn.setdefault((khoa, kha_nang), {"dung_duoc": False, "ma": None, "den": 0.0}).update(gia_tri)`. |
| `trang_thai_kha_nang` | `(khoa: str, kha_nang: str, bay_gio: float) -> dict` | Trả `{"trang_thai": "bi_tu_choi", "ma", "thu_lai_luc"}` nếu `den > bay_gio`, ngược lại `{"trang_thai": "dung_duoc" \| "chua_ro"}`. |
| `_loi_het_khoa` | `(kha_nang: str, viec: str, bay_gio: float) -> KetQuaChat` | Nếu mọi khoá đang nghỉ đều có `ma == 429 and dung_duoc` → trả 429 `rate_limit_exceeded` + `retry-after`; ngược lại → trả 403 `no_key_permitted` kèm `_goi_y_tu_choi_kn` và chi tiết khoá che. |
| `goi_kha_nang` (async) | `(kha_nang, viec, phuong_thuc, url, *, json_than=None, data=None, files=None, tieu_de, stream=False, kieu_mac_dinh="application/json") -> tuple[str \| None, KetQuaChat]` | Xoay round-robin qua `(khoa, kha_nang)` có `den <= bay_gio` (rỗng → `(None, _loi_het_khoa(...))`).<br>- `LoiDichBiChan` → 502 `ssrf_blocked`. `TimeoutException`/`HTTPError` → thử thêm tối đa 1 khoá (`da_thu_lai`).<br>- `stream and 200 <= ma < 300`: cập nhật `_ghi_kn(..., dung_duoc=True, ma=None, den=0.0)`, `_ghi_dung`, `_ghi_so_lieu`, phạt `nghi_ngo` (`NGHI_KHA_NANG`), trả `(khoa, (ma, hd, LuongNhiPhan))`.<br>- Non-stream hoặc lỗi: `doc_phan_hoi_co_tran(r)`; nếu `2xx` → cập nhật tương tự và trả `(khoa, (ma, hd, noi_dung))`.<br>- Lỗi: `chan_vung` trả ngay; `khoa_hong`/`khong_co_o_khoa` → nghỉ `NGHI_KHA_NANG` cho riêng `(khoa, kha_nang)` và `continue`; `het_han_muc` → nếu đã `dung_duoc` nghỉ `doc_retry_after`, chưa từng `dung_duoc` nghỉ `NGHI_KHA_NANG`, ghi `_ghi_dung(..., 429)` + `_ghi_so_lieu(429, ...)`, `continue`; `khong_ro` với `ma == 400` và chưa `dung_duoc` → `nghi_ngo.append`, `loi_400 = loi`, `continue` (lưu ý: nếu đã `dung_duoc` thì trả ngay mà KHÔNG xoá `dung_duoc`); `yeu_cau_sai` / `< 500` khác → trả ngay; `5xx` → `da_thu_lai` 1 lần.<br>- Hết vòng: `>= 500` trả `loi_cuoi`; `loi_400 is not None` nối thêm giải thích + `_goi_y_tu_choi_kn` và trả 400; ngược lại trả `_loi_het_khoa(...)`. |
| `kiem_khoa` (async) | `(khoa: str) -> dict` | Gọi `GET {base_url}/models` (timeout `TIMEOUT_KIEM`). Trả `{"khoa": nhan_khoa, "ok": bool, "do_tre_ms": int\|None, "so_model": int, "loi": str\|None}`. Không cập nhật `_dem`/`_dang_dung`/`_nghi`. |
| `lam_het_han_dem_models` | `() -> None` | Đặt `self._dem_luc = 0.0`. |
| `models` (async) | `() -> list[dict]` | Dùng cache nếu `bay_gio - _dem_luc < DEM_MODELS_GIAY` (600s). Chọn khoá đầu tiên không nghỉ (hoặc `self.khoa[0]`), gọi `GET {base_url}/models`, gắn `id = f"{self.tien_to}/{self._doi_id_model(m['id'])}"`, cập nhật `_dem_models` và `_dem_luc`. Lỗi thì trả bản đệm cũ nếu có, ngược lại `[]`. |
| `suc_khoe` (async) | `() -> dict` | `asyncio.gather` gọi `kiem_khoa(k)` cho mọi `khoa`; gắn `dang_nghi_den`, `kha_nang` (nếu có), `thu_tu` (từ 1), `dang_dung`, `dung_cuoi`, `so_429`, `lan_429_cuoi`, `han_muc`. Trả `{"ok": any(ok), "base_url": self.base_url, "khoa": [...]}`. |
| `dung` (async) | `() -> None` | Đóng và giải phóng `self._khach` (`await khach.aclose()`). |

---

### 2.4. Thành phần liên quan trong `app/kham_pha.py`

- **`phan_loai_loi_mac_dinh(ma: int) -> str`** (L325–333):
  - `429` → `"het_han_muc"`
  - `401`, `403` → `"khoa_hong"`
  - `500 <= ma < 600` → `"may_chu_loi"`
  - còn lại → `"khong_ro"`
- **Hợp đồng `Module`** (L13–204):
  - Bắt buộc: `Module(manifest)`, `nap(cau_hinh) -> None`, `async cai(cau_hinh) -> dict`, `async suc_khoe() -> dict`, `async dung() -> None`.
  - Theo `cung_cap`: `async chat(body, stream) -> (ma, headers, bytes | async-iter)`, `async models() -> list[dict]`, `async anh(body)`, `async noi(body)`, `async nghe(yc: YeuCauDaPhan)`, `async anh_sua(yc: YeuCauDaPhan)`.
  - Hook tuỳ chọn: `phan_loai_loi(ma: int, loi: dict, boi_canh: dict) -> str | None`.

---

### 2.5. Thành phần liên quan trong `app/combo.py`

#### Hàm tiện ích & phân loại
- **`_so_env(ten: str, mac_dinh: float, toi_thieu: float) -> float`** (L77–81): đọc env `float`, kẹp `max(toi_thieu, val)`, lỗi parse trả `mac_dinh`. Dùng cho `nguong_cau_chi` (`3`, min `1`), `thoi_gian_nghi_cau_chi` (`60.0`, min `1.0`), `thoi_gian_dinh_phien` (`900.0`, min `0.0`), `toi_da_giay` (`300.0`, min `0.1`), `thu_lai_nhanh_giay` (`10.0`, min `0.0`).
- **`_co_ma_http(e: BaseException) -> bool`** (L109–117): `True` nếu `e.ma` hoặc `e.response.status_code` là `int` trong `[100, 599]`.
- **`_cat_duong(duong: list[str]) -> str`** (L124–137): nối bằng `" > "`, nếu vượt `TRAN_DUONG_TIEU_DE` (`2048`) thì duyệt ngược để giữ các chặng **mới nhất** nằm trong trần `2048`.
- **`doc_retry_after(gia_tri: str | None, bay_gio: float) -> float`** (L140–154): giống `app/chuyen_tiep.py`, kẹp `[1.0, NGHI_429_TRAN]` (`[1.0, 600.0]`), mặc định `NGHI_429_MAC_DINH` (`60.0`).
- **`phan_loai(ma: int) -> str`** (L537–546):
  - `200 <= ma < 300` → `"thanh_cong"`
  - `ma == 400` → `"phan_xu"`
  - `ma in (404, 413, 501)` → `"bo_qua"`
  - Còn lại gọi `phan_loai_loi_mac_dinh(ma)`: nếu thuộc `("het_han_muc", "khoa_hong", "may_chu_loi")` giữ nguyên, ngược lại → `"yeu_cau_sai"`.
- **`_su_kien_loi(thong_diep: str) -> bytes`** (L594–596): trả `f"data: {json.dumps({'error': {'message': thong_diep, 'type': 'api_error', 'code': 'stream_interrupted'}}, ensure_ascii=False)}\n\n".encode("utf-8")`.
- **`_doc_than_loi(noi_dung: Any) -> bytes`** (L558–591): đọc luồng lỗi tối đa `TRAN_THAN_LOI` (`65536`) byte rồi `_dong`, che token bằng `che_chuoi` (chỉ che `error.message` nếu là JSON `{"error": {...}}`, ngược lại che toàn văn).

#### Máy trạng thái toàn cục trong `app/combo.py`
1. **`BoCauChi`** (L159–262, giữ khoá `threading.Lock`, khoá `(module, viec)`):
   - Trạng thái mỗi mục: `trang_thai` (`"dong" | "mo" | "nua_mo"`), `consecutive_failures`, `opened_at`, `probe_in_progress`, `probe_started_at`, `loi_cuoi` (cắt 200 ký tự, đã che), `ma_loi_cuoi`, `so_thanh_cong`, `so_that_bai`, `so_lan_mo`.
   - `_tinh(st, bay_gio)`: `"dong"` → `"dong"`; `"mo"` và `bay_gio - opened_at < thoi_gian_nghi_cau_chi()` → `"mo"`; `probe_in_progress` và `bay_gio - probe_started_at < TIMEOUT_NUA_MO` (`30.0`) → `"dang_tham_do"`; còn lại → `"cho_tham_do"`.
   - `trang_thai(module, viec)` → chỉ đọc, không đổi trạng thái.
   - `chiem(module, viec)` → `"dong"` | `"tham_do"` (đặt `trang_thai="nua_mo"`, `probe_in_progress=True`, `probe_started_at=bay_gio`) | `None`.
   - `tha(module, viec)` → đặt `probe_in_progress=False`.
   - `record_success(module, viec)` → tăng `so_thanh_cong`, đặt lại về `"dong"`, `consecutive_failures=0`, `opened_at=0.0`.
   - `record_failure(module, viec, ma, loi="")` / `mo_ngay(...)`: tăng `consecutive_failures`, `so_that_bai`, đặt `probe_in_progress=False`; chuyển `"mo"` và đặt `opened_at=time.time()` nếu `mo_ngay` hoặc đang `"nua_mo"` hoặc `consecutive_failures >= nguong_cau_chi()`.
   - `get_stats(module, viec)` / `cua_module(module)`: trả bản sao thống kê + `mo_con_lai_giay`.

2. **`BoHanMuc`** (L265–301, khoá `(module, model, viec)` → `(het_han, ma)`):
   - `con_lai_giay` (xoá mục nếu đã hết hạn), `dang_ha`, `ha(module, model, viec, giay, ma)`, `cua_buoc(module, model)`.

3. **`BoDinhPhien`** (L304–376, `OrderedDict` LRU tối đa `TRAN_PHIEN_DINH = 2000`):
   - `lay_khoa_phien(than: dict, x_user: str | None = None) -> str | None`: ưu tiên `than["user"]` (hoặc `x_user`) cắt `TRAN_USER_BAM` (`256`) → `"u:" + sha256`; nếu thiếu, lấy nội dung tin `role == "user"` đầu tiên (nối text parts nếu `content` là list) cắt `TRAN_TIN_BAM` (`2000`) → `"h:" + sha256`; không có → `None`.
   - `get`, `bind` (TTL `thoi_gian_dinh_phien()`, đẩy phần tử cũ nhất khi vượt `2000`), `evict`, `count_for_combo`.

#### Phương thức trọng tâm của `BoDieuPhoiCombo` (L603–896)
- **`_hop_le(self, viec: str) -> tuple[list[dict], list[str]]`** (L617–633): lọc cấu trúc bước có `bat is True`, `phan_giai(b["model"])` thành công và `callable(getattr(m, viec, None))`; bước loại không bao giờ được gọi.
- **`_xep(self, hop_le: list[dict], viec: str, khoa: str | None) -> list[dict]`** (L640–673): chia 3 nhóm giữ thứ tự gốc: `tot` (`dong` hoặc `cho_tham_do`), `ha` (`dang_ha`), `chan` (`mo` hoặc `dang_tham_do`, gán `b["cuoi"] = True`). Nếu không có bước nào hoàn toàn khoẻ (`tt == "dong"` và không hạ bậc) → trả nguyên `hop_le` theo thứ tự gốc. Nếu có `co_khoe`, đưa bước khớp `bo_dinh_phien.get` lên đầu `tot` (nếu không còn trong `tot` thì `evict`), ghép `tot + ha + chan`.
- **`_chay(self, viec, than, goi, stream=False)`** (L701–790): vòng lặp qua `hang` dưới trần `han = loop.time() + toi_da_giay()`:
  - Nếu `not b["cuoi"]`: gọi `bo_cau_chi.chiem(id_, viec)`; nếu `None` thì đánh dấu `cuoi=True` và đẩy xuống cuối `hang`.
  - Nếu `da_thu and loop.time() >= han`: thả lượt thăm dò (nếu có) và ném `LoiOpenAI(504, ..., code="combo_timeout")`.
  - Gọi `_thu`; bắt `_Het` → `record_failure(..., 504)` và ném `504 combo_timeout`. Ghi `duong.append(f"{model}:{ma}:{'ok' if loai == 'thanh_cong' else loai} ({tre_ms:.0f}ms)")`.
  - `thanh_cong` (2xx): `record_success`, `bo_dinh_phien.bind`, nếu có `loi_400` trước đó → hạ bậc bước 400 trong `thoi_gian_nghi_cau_chi()` giây (`ma=400`), ghi nhận module thật, gắn `x-web2api-route`, `x-web2api-combo`, `x-web2api-duong`; nếu `dau is not None` trả `_phat(...)`.
  - Nếu `luot == "tham_do"` và `loai in ("phan_xu", "bo_qua", "het_han_muc", "yeu_cau_sai")` → `bo_cau_chi.tha`.
  - `phan_xu` (400): 400 đầu lưu vào `loi_400`, gặp 400 thứ hai → trả `loi_400` ngay.
  - `yeu_cau_sai`: trả ngay.
  - `het_han_muc`: `bo_han_muc.ha(..., doc_retry_after(...), ma)` + `evict`.
  - `khoa_hong`: `bo_cau_chi.mo_ngay(...)` + `evict`.
  - `may_chu_loi`: `bo_cau_chi.record_failure(...)` + `evict`.
  - Hết vòng: trả `loi_400 or loi_cuoi` (hoặc `503 no_available_routes` nếu đều `None`).
- **`_thu(self, b, viec, than, goi, stream, han)`** (L792–855): tạo bản sao nông `than_buoc` với `than_buoc["model"] = b["model"]`. Thử gọi tối đa 2 lần (`lan in (1, 2)`) dưới `asyncio.timeout_at(han)`: chỉ thử lại ngay lần 2 khi ở lần 1, `(time.monotonic() - moc) <= thu_lai_nhanh_giay()`, `not _co_ma_http(e)`, và chưa chạm `han`. Nếu `stream` và `200 <= ma < 300` và có `__aiter__` → `await it.__anext__()` dưới `timeout_at(han)` để lấy `dau` trước khi trả về.
- **`_phat(self, dau, it, id_, model, viec)`** (L875–888): phát `dau`, tiếp tục `async for khuc in it`, nếu ngoại lệ sau byte đầu → `bo_cau_chi.record_failure(id_, viec, 502, ...)`, yield `_su_kien_loi(...)`, luôn `_dong(it)` trong `finally`.

---

### 2.6. Thành phần liên quan trong `app/tuyen.py`

- **`sse_giu_giay() -> float`** (L419–426): đọc `WEB2API_SSE_GIU_GIAY` (mặc định `15.0`); giá trị sai / `<= 0` / không hữu hạn → `15.0`.
- **`sse_dem_toi_da_bytes() -> int`** (L429–439): đọc `WEB2API_SSE_DEM_TOI_DA_KB` (mặc định `1024`), nhân `1024`; giá trị sai / `<= 0` / không hữu hạn → `1024 * 1024`.
- **`_khuc_ke(it)`** (L459–460): coroutine bọc `await anext(it)` để tạo task chờ có timeout.
- **`async _dong_luong_module(cho: asyncio.Task | None, it) -> None`** (L463–476): huỷ `cho`, `await asyncio.wait({cho})`, rút `cho.exception()` nếu chưa bị huỷ, rồi gọi `await it.aclose()` (nuốt ngoại lệ khi đóng và ghi warning).
- **`async _luong_sse_chuan_hoa(iterator, giu_giay: float, dem_toi_da: int | None = None)`** (L479–533):
  - Duy trì bộ đệm `dem = b""`, tập `co_tool: set[int] = set()`, cờ `canh_bao_tran = False`.
  - Chờ task `cho = create_task(_khuc_ke(it))` với `timeout=giu_giay`: nếu hết timeout mà `dem == b""` thì `yield _KEEP_ALIVE` (`b": keep-alive\n\n"`).
  - Khi nhận khúc: ghi `len_cu = len(dem)`, nối bytes UTF-8 vào `dem`, quét `_HET_SU_KIEN` (`rb"\r?\n\r?\n"`) từ `pos = max(0, len_cu - 3)`.
  - Mỗi sự kiện trọn: cắt `su_kien`, cập nhật `dem`, `yield _chuan_hoa_khuc_stream(su_kien, co_tool)`, đặt `pos = 0`.
  - Sau vòng tách: nếu `dem and not dem.strip(b"\r\n")` → xả ngay `yield dem; dem = b""`.
  - Nếu `len(dem) > dem_toi_da` → ghi log cảnh báo đúng 1 lần (`canh_bao_tran`), xả nguyên văn `yield dem; dem = b""`.
  - Kết thúc luồng mà còn `dem` → `yield dem`.
  - `finally`: `await asyncio.shield(_dong_luong_module(cho, it))`.
- **`PhanHoiDong(StreamingResponse)`** (L536–556): bọc `super().__call__` và bảo đảm gọi `body_iterator.aclose()` đúng một lần trong `finally` (qua cờ `da_dong`).
- **`_tra_ve(ma: int, headers: dict, noi_dung) -> Response`** (L559–568):
  - Tách `content-type` làm `media_type`.
  - Nếu `noi_dung` là `bytes | str`: bỏ `content-length`, trả `Response`.
  - Nếu `noi_dung` là iterator: bỏ `{content-length, content-encoding, transfer-encoding}`, trả `PhanHoiDong`.
- **`v1_chat(request: Request)`** (L581–609): kiểm tra phạm vi, đọc JSON thô, định tuyến qua `_module_theo_model`, gọi `chay_chat_theo_tai_khoan` (nếu không phải `BoDieuPhoiCombo`) hoặc `goi(m, "chat", than, stream=stream)`, chuẩn hoá khi `ma == 200` (`_luong_sse_chuan_hoa` cho stream, `_chuan_hoa_chat_thuong` cho non-stream), trả qua `_tra_ve`.

---

## Phần 3: Ranh giới tách THUẦN (port Rust trước) vs I/O (giữ ở Python)

### 3.1. Nhóm A — Tiện ích & chuẩn hoá thuần
Toàn bộ là hàm xác định, không I/O mạng/đĩa, không đụng event loop:
- `app/chuyen_tiep.py`:
  - `ds_khoa(gia_tri) -> list[str]`
  - `doc_retry_after(gia_tri: str | None, bay_gio: float) -> float`
  - `lam_sach_ten_tep(ten: str, mac_dinh: str = "tep") -> str`
  - `lam_sach_content_type(ct: str) -> str`
  - `tieu_de_cho_khach(headers, kieu_mac_dinh: str) -> dict[str, str]` (nhận mapping header thuần)
  - `ChuyenTiepOpenAI.doi_model(body: dict)` / đổi tiền tố chuỗi `model`
  - `che_khoa(van_ban, chuoi_nhay_cam)` và `nhan_khoa(khoa)` (dùng chung logic `che`)
  - `iso(t: float) -> str`
  - `tra_loi_json(ma: int, du_lieu, headers: dict | None)`
  - Phân tích cấu hình env dạng số thuần (tách hàm nhận chuỗi env): `phan_hoi_toi_da_mb`, `phan_hoi_toi_da_bytes`, `phan_hoi_toi_da_giay`, `combo._so_env`, `tuyen.sse_giu_giay`, `tuyen.sse_dem_toi_da_bytes`
- `app/combo.py`:
  - `_cat_duong(duong: list[str]) -> str`
  - `_co_ma_http(ma_attr, response_status) -> bool` (phần tách tín hiệu cấu trúc thuần)
  - `BoDinhPhien.lay_khoa_phien(than: dict, x_user: str | None) -> str | None`

### 3.2. Nhóm B — Phân loại & chuẩn hoá lỗi cấu trúc
- `app/kham_pha.py::phan_loai_loi_mac_dinh(ma: int) -> str`
- `app/chuyen_tiep.py::ChuyenTiepOpenAI.loi_va_loai(ma, noi_dung, boi_canh, ...)` (parse JSON mảng/dict, cắt 500 ký tự, che nhạy cảm, `loai_theo_ma`, kết hợp kết quả hook từ Python hoặc fallback `phan_loai_loi_mac_dinh` và kiểm tra tập `LOAI_LOI_CHUAN`)
- `app/combo.py::phan_loai(ma: int) -> str`

### 3.3. Nhóm C — Máy trạng thái quyết định đổi khoá/nguồn (sans-I/O)
Thiết kế theo mô hình **Command/Event sans-I/O** (trạng thái lưu trong struct Rust hoặc snapshot tuần tự hoá, mỗi bước nhận sự kiện `KetQuaThu` + `bay_gio: f64` và trả về hành động `HanhDongKe`: gọi khoá nào / bước nào / trả lời cuối):
1. **Vòng xoay `ChuyenTiepOpenAI.chat()`**:
   - Quản lý `_vi_tri`, `_nghi`, `_nghi_ma`, `_chat_duoc`, `_model_duoc` (FIFO trần 1000), `_khong_co` (dọn hết hạn + FIFO trần 1000), `_dem`, `_dang_dung`, danh sách ứng viên sau lọc `_nghi` & `_khong_co`, biến cục bộ vòng thử (`nghi_ngo`, `khong_co`, `da_thu_lai`, `loi_so_sanh`, `loi_cuoi`), và dựng thông tin `_han_muc` / `suc_khoe`.
2. **Vòng xoay `ChuyenTiepOpenAI.goi_kha_nang()`**:
   - Quản lý `_kn[(khoa, kha_nang)]`, lọc ứng viên, phân xử 400 (khác biệt: đã `dung_duoc` gặp 400 không xoá `dung_duoc`), xử lý 429 lần đầu vs đã từng `dung_duoc`, `_loi_het_khoa` (429 vs 403 `no_key_permitted`).
3. **Máy trạng thái `BoDieuPhoiCombo`**:
   - `_xep(hop_le, viec, khoa, bay_gio)`: xếp 3 nhóm `tot`/`ha`/`chan`, quy tắc fallback `not co_khoe -> hop_le`, dính phiên (`BoDinhPhien` LRU 2000 mục) và `evict`.
   - `BoCauChi`: chuyển trạng thái `dong <-> mo <-> nua_mo` (`chiem`, `tha`, `record_success`, `record_failure`, `mo_ngay`, `get_stats`) theo `bay_gio`.
   - `BoHanMuc`: `con_lai_giay`, `dang_ha`, `ha`, `cua_buoc`.
   - Vòng quyết định của `_chay` (phân xử 400, thử lại nhanh 1 lần không mã HTTP, kiểm trần `han`, ghi nhận chặng và tổng hợp `x-web2api-duong`).

### 3.4. Nhóm D — Ghép khung & phân tách sự kiện SSE thuần
- **Tách khung SSE ở `app/tuyen.py::_luong_sse_chuan_hoa`** (phần xử lý byte thuần `BoDemSSE`):
  - Giữ bộ đệm `dem: Vec<u8>`, cờ `co_tool: HashSet<i64>` và `canh_bao_tran: bool`.
  - Nhận `khuc: &[u8]` → nối vào `dem`, tìm `_HET_SU_KIEN` (`\r?\n\r?\n`) bắt đầu từ `max(0, len_cu.saturating_sub(3))`.
  - Xuất danh sách sự kiện trọn đã qua `_chuan_hoa_khuc_stream(su_kien, co_tool)`.
  - Xả ngay khi `dem` chỉ còn `\r`/`\n` (`!dem.is_empty() && dem.iter().all(|&b| b == b'\r' || b == b'\n')`).
  - Xả nguyên văn khi `dem.len() > dem_toi_da` (kèm cờ cảnh báo 1 lần).
  - Hàm kiểm điều kiện `can_keep_alive() -> bool` (`dem.is_empty()` → phát `b": keep-alive\n\n"`), và `ket_thuc() -> Option<Vec<u8>>` xả phần `dem` còn lại.
- **Định dạng sự kiện SSE ở `LuongSSE` và `combo._su_kien_loi`**:
  - Chuyển đổi dòng / sự kiện lỗi chuẩn `data: {"error": {"message", "type": "api_error", "code": "stream_interrupted"}}\n\n`.

### 3.5. Phần giữ ở Python (I/O & vòng đời bất đồng bộ)
- Toàn bộ kết nối HTTP thực thi bằng `httpx.AsyncClient` (`_client()`, `build_request`, `send(..., stream=True)`, `aiter_bytes()`, `aiter_lines()`, `aclose()`).
- `TransportGhimIp` (lời gọi `loop.getaddrinfo` + nối kết nối async + `sni_hostname` trong `httpx` transport).
- `doc_phan_hoi_co_tran` (lặp `async for` trên `r.aiter_bytes()` + `asyncio.timeout` + `asyncio.shield(r.aclose())`).
- Vòng đời async iterator `LuongNhiPhan`, `LuongSSE`, `_dong_luong_module`, `_luong_sse_chuan_hoa` (task `asyncio.create_task(_khuc_ke(it))`, `asyncio.wait(..., timeout=giu_giay)`, `asyncio.shield`), và ASGI `PhanHoiDong.__call__`.
- Hook Python tuỳ biến của từng module (`_doi_id_model`, `_phan_loai_loi`), `luong_dung_tai_khoan.ghi_luot`, `nhat_ky.ghi`, và truy cập `request.state` / `SoModule`.

---

## Phần 4: Thứ tự đề xuất port đợt 6b

Thực hiện theo nguyên tắc nhỏ → lớn, rủi ro thấp → cao, mỗi bước đều có kiểm thử đối chiếu song song (parity / shadow) với bản Python gốc trước khi bật:

1. **Bước 1 — Nhóm A + Nhóm B (thuần, không trạng thái)**:
   - Port các hàm tiện ích chuỗi/header/env (`ds_khoa`, `doc_retry_after`, `lam_sach_ten_tep`, `lam_sach_content_type`, `tieu_de_cho_khach`, `doi_model`, `che_khoa`, `nhan_khoa`, `iso`, `tra_loi_json`, `_cat_duong`, `BoDinhPhien.lay_khoa_phien`) và phân loại lỗi (`phan_loai_loi_mac_dinh`, `combo.phan_loai`, `loi_va_loai`).
   - Lý do làm đầu tiên: đầu vào/đầu ra hoàn toàn đồng bộ, không giữ trạng thái hay con trỏ thời gian ẩn, rất dễ fuzz và đạt 100% parity ngay lập tức.

2. **Bước 2 — Nhóm D (ghép khung & phân tách sự kiện SSE thuần)**:
   - Port máy tách khung `BoDemSSE` (xử lý `dem`, `len_cu - 3`, `_HET_SU_KIEN`, xả dòng trống lẻ, xả vượt `dem_toi_da`, nối thẳng với hàm Rust `chuan_hoa_khuc_stream` đã có từ đợt 4 trong cùng không gian bộ nhớ Rust) và `_su_kien_loi`.
   - Lý do làm thứ hai: tách biệt sạch với mạng, cho phép benchmark xử lý byte/SSE tốc độ cao không qua vòng lặp regex Python, giữ nguyên phần `asyncio.wait` + `shield` ở Python.

3. **Bước 3 — Nhóm C phần 1 (máy trạng thái sans-I/O của `ChuyenTiepOpenAI`)**:
   - Port toàn bộ bảng trạng thái khoá/model/khả năng (`_vi_tri`, `_nghi`, `_nghi_ma`, `_chat_duoc`, `_model_duoc`, `_khong_co`, `_kn`, `_dem`, `_dang_dung`) cùng bộ chuyển trạng thái cho `chat()` và `goi_kha_nang()` (nhận `bay_gio` tường minh, trả về quyết định thử khoá kế hay kết thúc).
   - Python chỉ còn là vòng lặp I/O mỏng thực thi lệnh gửi `httpx`, gọi `doc_phan_hoi_co_tran` và giao lại kết quả cho máy trạng thái Rust.

4. **Bước 4 — Nhóm C phần 2 (máy trạng thái sans-I/O của `BoDieuPhoiCombo`)**:
   - Port `BoCauChi`, `BoHanMuc`, `BoDinhPhien`, `_xep`, và máy quyết định của `_chay` (gồm phân xử 400, thử lại nhanh 1 lần, quản lý chặng `x-web2api-duong`).
   - Lý do làm sau cùng: phụ thuộc nhiều chính sách đồng thời (circuit breaker, cooldown theo bước, session stickiness, phân xử giữa các module khác nhau) nên cần nền tảng Nhóm A/B/C1 ổn định trước khi nối vào lõi combo.

---

## Phần 5: Các bẫy / lỗi tiềm ẩn thật phát hiện trong `app/` (KHÔNG tự sửa)

Các phát hiện dưới đây được đối chiếu trực tiếp từ mã nguồn hiện hành; giữ nguyên để làm cơ sở quyết định ở đợt port 6b (không tự ý sửa đổi hành vi ngoài phạm vi):

1. **L1 — `doc_phan_hoi_co_tran` không bắt `httpx.HTTPError` trong `ChuyenTiepOpenAI.chat()` và `goi_kha_nang()`**:
   - Vị trí: `app/chuyen_tiep.py` L249–258 (`doc_phan_hoi_co_tran`), L719–736 (`chat`), L922–931 (`goi_kha_nang`).
   - Thực tế: `doc_phan_hoi_co_tran` đọc `r.aiter_bytes()`, nên nếu kết nối đứt giữa chừng khi đọc thân phản hồi thì `httpx.HTTPError` (như `ReadError`, `RemoteProtocolError`) thoát ra ngoài. Trong `chat()` (cả nhánh `200` non-stream ở L719–726 và nhánh mã lỗi ở L729–736) cũng như `goi_kha_nang()` (L922–931), khối `try ... except` chỉ bắt `PhanHoiQuaLon` và `TimeoutError`, **không** bắt `httpx.HTTPError` (trái với `kiem_khoa()` ở L998–1012 và `models()` ở L1043–1050 vốn có bắt `httpx.HTTPError`).
   - Hệ quả: đứt mạng khi đọc thân phản hồi (kể cả khi đọc thân lỗi 5xx/429) làm văng `httpx.HTTPError` không được xử lý ra tầng tuyến (biến thành lỗi 500 thay vì 502 `upstream_unreachable` hoặc thử thêm 1 khoá như quy tắc `5xx/lỗi mạng`).

2. **L2 — `ChuyenTiepOpenAI.chat()` trả nhầm 429 `rate_limit_exceeded` khi mọi khoá đang nghỉ do 401/403/400**:
   - Vị trí: `app/chuyen_tiep.py` L646–661 (`_con_nghi` và kiểm tra `if not ung_vien:` trong `chat`), L704–705 và L752–753 (ghi `_nghi` và `_nghi_ma`), đối chiếu với `_loi_het_khoa` (L852–867).
   - Thực tế: `_nghi` dùng chung cho cả 429 (`NGHI_429_MAC_DINH..NGHI_429_TRAN`) lẫn 401/403/400 (`NGHI_KHOA_HONG = 3600.0`). Tuy `_nghi_ma` có lưu mã HTTP gây nghỉ (dùng cho `_han_muc`), nhưng khi `not ung_vien` ở L657–661, `chat()` không kiểm tra `_nghi_ma` mà luôn trả HTTP `429` với thông điệp `"Mọi khoá của ... đang nghỉ vì hết hạn mức"`, mã `"rate_limit_exceeded"` và header `retry-after: str(con)` (lên tới 3600 s). Ngược lại, `goi_kha_nang._loi_het_khoa()` (L858–866) có kiểm `all(tt["ma"] == 429 and tt["dung_duoc"])` để phân biệt 429 và 403 `no_key_permitted`.

3. **L3 — `LuongNhiPhan.aclose()` thiếu cờ `_da_dong` và `__anext__` của `LuongSSE`/`LuongNhiPhan` không bắt `CancelledError`**:
   - Vị trí: `app/chuyen_tiep.py` L148–163 (`LuongNhiPhan`), L280–306 (`LuongSSE`).
   - Thực tế:
     - `LuongNhiPhan` không có cờ `self._da_dong` như `LuongSSE` (L275, L301): khi `__anext__` tự gọi `await self.aclose()` lúc `StopAsyncIteration` hoặc `httpx.HTTPError` (L152, L156), rồi lớp ngoài như `PhanHoiDong._dong()` (`app/tuyen.py` L549) hoặc `combo._dong()` (`app/combo.py` L553) gọi `aclose()` lần nữa, `self._it.aclose()` và `self._r.aclose()` bị gọi lặp lại.
     - `LuongNhiPhan.__anext__` (L148–157) chỉ bắt `StopAsyncIteration` và `httpx.HTTPError` — nếu có `Exception` khác (ví dụ lỗi giải nén) hoặc `asyncio.CancelledError` (`BaseException`), `self.aclose()` không được gọi bên trong `__anext__`.
     - `LuongSSE.__anext__` (L280–298) bắt `Exception` (L296) nhưng không bắt `asyncio.CancelledError` (là `BaseException` từ Python 3.8+): nếu bị huỷ giữa `await self._it.__anext__()` mà caller không tự gọi `aclose()` thì kết nối ngược dòng không tự đóng trong `__anext__` (khi đi qua `_luong_sse_chuan_hoa` hoặc `combo._thu` thì tầng ngoài có gọi `aclose()` trong `finally`/`except CancelledError`).

4. **L4 — Tương tác `ChuyenTiepOpenAI.chat(stream=True)` + `BoDieuPhoiCombo._thu` khi đứt ngay khúc đầu**:
   - Vị trí: `app/chuyen_tiep.py` L289–295 (`LuongSSE.__anext__`), L697–718 (`ChuyenTiepOpenAI.chat`), và `app/combo.py` L742–759 (`_chay`), L834–853 (`_thu`).
   - Thực tế:
     - Khi upstream trả `200` cho `chat(stream=True)`, `ChuyenTiepOpenAI.chat()` ngay lập tức ghi `_chat_duoc`, `_ghi_dung(200)`, `_ghi_model_duoc`, phạt `nghi_ngo`/`khong_co`, ghi sổ liệu và trả `(200, hd, LuongSSE(...))` trước khi đọc dòng SSE đầu tiên.
     - Ở phía combo, `BoDieuPhoiCombo._thu` chờ `dau = await it.__anext__()` (L838) với ý định chỉ chốt bước khi nhận được byte đầu tiên không lỗi. Tuy nhiên, nếu kết nối upstream đứt với `httpx.HTTPError` ngay ở lần đọc dòng đầu tiên đó, `LuongSSE.__anext__` (L289–295) **không ném ngoại lệ** mà nuốt thành một gói bytes SSE lỗi hợp lệ (`data: {"error": ..., "code": "stream_interrupted"}\n\n`).
     - Do `_thu` nhận về được `dau: bytes` bình thường, `BoDieuPhoiCombo._chay` coi bước đó là `"thanh_cong"` (L747–759), gọi `bo_cau_chi.record_success`, `bo_dinh_phien.bind`, thậm chí phạt bước 400 trước đó (L750–755), rồi phát sự kiện `stream_interrupted` cho khách mà **không** chuyển sang bước dự phòng kế tiếp trong combo dù chưa hề nhận được dữ liệu thật nào từ upstream.

5. **L5 — `BoDieuPhoiCombo._thu` trộn `time.monotonic()` với `han` lấy từ `loop.time()`**:
   - Vị trí: `app/combo.py` L710 (`han = loop.time() + toi_da_giay()`), L727 (`loop.time() >= han`), L810 & L837 (`asyncio.timeout_at(han)`), đối chiếu với L817, L824, L847 (`time.monotonic() >= han` / `time.monotonic() < han`).
   - Thực tế: `han` được tính trên đồng hồ của event loop (`loop.time()`), và `asyncio.timeout_at(han)` cũng so sánh theo `loop.time()`. Tuy nhiên, trong nhánh `except TimeoutError:` (L817, L847) và điều kiện thử lại nhanh (L824), `_thu` lại so sánh `han` trực tiếp với `time.monotonic()`. Nếu hai đồng hồ có độ lệch (ví dụ khi vòng lặp dùng đồng hồ khác hoặc khi kiểm thử giả lập một trong hai đồng hồ), `timeout_at(han)` có thể kích hoạt `TimeoutError` nhưng `time.monotonic() >= han` cho kết quả sai, khiến lỗi quá trần tổng combo (`504 combo_timeout`) bị nhận nhầm thành lỗi bước (`502 upstream_error`), hoặc ngược lại.
