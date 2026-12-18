# Bản đồ công việc chuyển lõi

Phạm vi lõi: `app/`; nhánh module AI có checkpoint riêng ở cuối bản đồ. Kế hoạch và kiến trúc: `../docs/RUST-LO-TRINH.md`.
Quyết định: `DECISIONS.md` (ADR-001..007), thuật ngữ: `GLOSSARY.md`.
Đợt 3 done (Codex 2026-11-29): chuẩn hoá chat/SSE, gate 12/12;
Đợt 2 nhận phần thuần loi_openai; ba đơn vị đã gate, chưa có route HTTP Rust.

`kieu_chat.py` đã done: gate đạt 12/12, diff 346/346, shadow adapter 346/346;
xem `evidence/gate.json`, `evidence/diff.json`, `evidence/shadow.json`.
Đây là gate đơn vị, không có replay HTTP toàn ứng dụng/front-door.

`loi_openai_thuan.py` đã done đợt2: bốn hàm, gate12/12, diff4.411/4.411,
shadow adapter4.411/4.411; xem `bao-cao/dot2/evidence/`. `PORT_MAP.md` đo2/73
sau tách: thêm phần thuần và hai glue, không phải thêm ba đơn vị nghiệp vụ.

Bảng là snapshot 70 đơn vị TRƯỚC sửa; các adapter `rust_*.py` là glue mới, không tính
như một đơn vị nghiệp vụ đã chuyển. `PORT_MAP.md` là bản đo sau sửa của CLI với
lệnh từ gốc kho: `rust-anything map app --crates rust`, không dùng bản map toàn kho vì sai phạm vi/ID.

| Đơn vị | Analyze | Readiness | LOC | Trạng thái công việc |
|---|---|---:|---:|---|
| `__init__.py` | ready | 100 | 0 | open |
| `bien_loi.py` | blocked | 41 | 113 | open |
| `che_log.py` | ready | 74 | 133 | open |
| `chi_tiet_tai_khoan.py` | ready | 53 | 359 | open |
| `chung_chi_tls.py` | ready | 63 | 158 | open |
| `chuyen_tiep.py` | caution | 15 | 931 | open |
| `combo.py` | caution | 13 | 756 | open |
| `cong_cu.py` | ready | 56 | 269 | open |
| `cong_mcp.py` | blocked | 51 | 301 | open |
| `cong_mcp_cong_cu.py` | caution | 0 | 778 | open |
| `cong_mcp_tu_kiem.py` | ready | 57 | 426 | open |
| `danh_tinh.py` | ready | 61 | 356 | open |
| `dat_lai_2fa.py` | caution | 95 | 29 | open |
| `dia_chi.py` | blocked | 62 | 361 | open |
| `do_tai_nguyen.py` | ready | 57 | 315 | open |
| `duong_dung.py` | caution | 44 | 466 | open |
| `duong_module.py` | blocked | 55 | 267 | open |
| `gan_ket_qua_dang_nhap.py` | ready | 92 | 32 | open |
| `gioi_han.py` | ready | 68 | 341 | open |
| `goi_kha_nang.py` | caution | 71 | 224 | open |
| `gui_ra.py` | blocked | 45 | 306 | open |
| `ham_khoa.py` | caution | 48 | 403 | open |
| `he_thong.py` | ready | 85 | 134 | open |
| `ip_cho_phep.py` | ready | 86 | 111 | open |
| `kenh_vao.py` | blocked | 19 | 645 | open |
| `kham_pha.py` | blocked | 19 | 733 | open |
| `kho.py` | ready | 50 | 528 | open |
| `kho_tai_khoan.py` | caution | 0 | 1912 | open |
| `khoa_dang_nhap_serial.py` | ready | 75 | 132 | open |
| `khoa_khach.py` | caution | 31 | 955 | open |
| `khoi_phuc_phien.py` | caution | 0 | 2108 | open |
| `khoi_phuc_quan_tri.py` | ready | 80 | 159 | open |
| `kiem_bien.py` | ready | 77 | 228 | open |
| `kieu_chat.py` | ready | 89 | 30 | done (Codex 2026-11-28; đã gate) |
| `lam_moi_jwt.py` | ready | 74 | 240 | open |
| `lam_moi_model.py` | blocked | 22 | 403 | open |
| `loi_openai.py` | blocked | 74 | 64 | done phần thuần qua `loi_openai_thuan.py`; FastAPI/lớp lỗi giữ Python |
| `luong_dung_tai_khoan.py` | ready | 68 | 300 | open |
| `ma_xac_minh.py` | ready | 68 | 211 | open |
| `main.py` | blocked | 33 | 378 | open |
| `model_bo_sung.py` | blocked | 50 | 139 | open |
| `modules/` | ready | 100 | 5 | open |
| `ngu_canh.py` | ready | 83 | 58 | open |
| `nguoi_dung.py` | caution | 37 | 687 | open |
| `nguon_git.py` | caution | 0 | 1193 | open |
| `nhat_ky.py` | blocked | 5 | 680 | open |
| `novnc.py` | blocked | 0 | 1180 | open |
| `nut_gpu.py` | caution | 44 | 434 | open |
| `phien.py` | ready | 61 | 341 | open |
| `phien_web.py` | blocked | 57 | 302 | open |
| `quy_trinh.py` | caution | 19 | 863 | open |
| `quyen_module.py` | ready | 64 | 237 | open |
| `sao_luu.py` | caution | 0 | 937 | open |
| `so_module.py` | caution | 9 | 1010 | open |
| `so_thiet_bi.py` | blocked | 9 | 825 | open |
| `tai_khoan_hang_loat.py` | caution | 42 | 675 | open |
| `tai_url_khong_tin.py` | ready | 66 | 244 | open |
| `tep_an_toan.py` | ready | 52 | 334 | open |
| `than_co_tran.py` | blocked | 70 | 67 | open |
| `thiet_bi.py` | caution | 4 | 1258 | Đợt 7 tách kiểm mã sự kiện. Các thao tác với kho, module và hàng đợi ở Python. |
| `tieu_de_bao_mat.py` | blocked | 62 | 151 | open |
| `tri_thuc.py` | ready | 65 | 257 | open |
| `tu_lam_moi.py` | ready | 62 | 423 | open |
| `tu_xa.py` | caution | 46 | 408 | open |
| `tuyen.py` | blocked | 0 | 5027 | Đợt 3 đạt gate chuẩn hoá chat. Đợt 7 tách các phép thuần tuyến thiết bị. HTTP và vòng đời async ở Python. |
| `url_ky.py` | ready | 76 | 241 | open |
| `webhook.py` | blocked | 45 | 269 | open |
| `xac_thuc.py` | blocked | 34 | 607 | open |
| `xac_thuc_2fa.py` | blocked | 39 | 380 | open |
| `yeu_cau_da_phan.py` | blocked | 51 | 64 | open |

`chuan_hoa_chat.py` done đợt 3: gate 12/12, diff 3.148/3.148, shadow adapter
3.148/3.148; cả bytes và trạng thái SSE được kiểm. `PORT_MAP.md` hiện đo **3/75**
đơn vị sau tách thêm phần thuần và adapter; không có recording stale.
Cờ `WEB2API_RUST_CHUAN_HOA_CHAT` mặc định off, không cutover. Bằng chứng và giới hạn
ở `bao-cao/dot3/KET-QUA.md`. M1–M7 đợt 2 đã xử lý; chi phí dispatcher còn là
medium hiệu năng, không gọi bản này nhanh hơn Python qua HTTP.

Checkpoint sau: đợt 4 chọn model/capability từ snapshot (`app/chon_model.py`, `app/rust_chon_model.py`, `rust/chon-model-rs/`) đã tách/record 752 ca và viết Rust/script kiểm; chờ máy có `cargo` chạy `build`, `diff`, `shadow` native và `gate` (`bao-cao/dot4/KET-QUA.md`).

Đợt 7 có đơn vị `thiet_bi_thuan.py` và cầu `thiet-bi-thuan-rs` cho đúng bảy
tuyến thiết bị. Cờ `WEB2API_RUST_THIET_BI_THUAN` tắt mặc định. Bản ghi Python có
345 ca, đã khớp ở Rust thuần. Trạng thái cầu PyO3 còn chờ `diff` và `gate`.
Xem `bao-cao/dot7/KET-QUA.md`.
Primitive/ngoại lệ độc lập CPython, IPC và catalog sống vẫn ngoài phạm vi đợt 3–4.

Câu hỏi mở cho checkpoint sau: primitive/ngoại lệ độc lập CPython; thứ tự tách sanitizer/chuẩn hoá chat; protocol IPC và snapshot catalog. Không triển khai chúng trong lần này.

## Nhánh module AI (29/11/2026)

AI-1 done (29/11/2026): SSE JSON/framing/chunk dùng chung5 module web, gate12/12,
diff1.321/1.321, shadow0 lệch; kế hoạch
`../docs/RUST-MODULE-AI.md`, báo cáo `bao-cao/module-ai/KET-QUA.md`.
Không nhận các đơn vị lõi đợt3–7. Chỉ thêm cầu nối module tối thiểu trong app.

AI-2 Responses/tools của openaicodex open; AI-3..AI-7 open theo bảng, chưa port.
