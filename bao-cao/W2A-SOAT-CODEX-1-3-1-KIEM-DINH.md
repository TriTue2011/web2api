# Báo cáo Kiểm Định — W2A-SOAT-CODEX-1-3, vòng 1

**Kết quả: REVIEW PASS.** 0 critical/high/medium; 2 low còn lại liệt kê ở cuối, GM quyết.

- Nhánh nộp: `muse/muse2-tho-may/W2A-SOAT-CODEX-1-3`, commit `e8f673b07` (gốc `e8c3db075`).
- Diff nộp: chỉ `test/test_rust_chuan_hoa_chat.py`, +7 dòng (test hồi quy L3 đợt 3).
- Người soát: muse6-kiem-dinh, 2026-12-05. Tin giao: msg-20261205-gm-giao-soat-3-bao-cong.
- Công cụ: Python 3.12.3, pytest 9.2.0 (cài mới trên máy soát), ocr v1.14.4 (`ocr delegate`, không dùng `ocr review`).

## 1. Kiểm chứng 6/7 lỗi "đã có trong gốc e8c3db075"

Cả 6 commit sửa đều là tổ tiên của gốc `e8c3db075` (kiểm bằng `git merge-base --is-ancestor`, đều YES), mã sửa còn hiện diện trong gốc và test hồi quy của từng commit đều đạt trong lượt chạy ở mục 3:

| Lỗi | Commit sửa | Dấu vết trong gốc |
|---|---|---|
| L1 đợt 3 `_cung_gia_tri` | a4828e049 | `app/rust_kieu_chat.py:106` |
| L4 đợt 3 getattr guard shadow | d88308052 | `app/rust_chuan_hoa_chat.py:32,61`, `app/rust_loi_openai.py:35,51` |
| L1 module AI `_cung_loi` | b552357e1 | `app/rust_module_ai.py:86` |
| L-test muse2api | 06c8f1ae1 + 0eb849f46 | `test/test_rust_module_ai.py` (7 chỗ nhắc muse2api) |
| L-test exec_module | 5350215e7 | `test/test_rust_module_ai.py:210,251` |
| L-stale guard mtime `_so_cu` | dd349fa8b + 7b0e10dde + e8c3db075 | `app/rust_module_ai.py:27-41` |

Bản sửa L3 đợt 3 (xóa dead import ở `app/tuyen.py`) cũng đã có trong gốc qua commit 839ef43c7; nhánh nộp chỉ thêm test hồi quy còn thiếu. Khẳng định "6/7 đã có trong gốc" của Thợ Máy là đúng.

Đỏ-trước-xanh kiểm mẫu L1 đợt 3: lùi `app/rust_kieu_chat.py` về bản trước a4828e049 thì `pytest -k cung_gia_tri` hỏng 7/16; khôi phục bản hiện tại thì đạt 16/16. Năm lỗi còn lại: đã kiểm hiện diện mã + test hồi quy đạt ở đầu nhánh, chưa đột biến lùi từng bản sửa (xem mục Chưa kiểm).

## 2. Test hồi quy mới L3 đợt 3 — đột biến tự kiểm

`test_tuyen_khong_import_thua_ham_noi_bo_chuan_hoa_chat` (`test/test_rust_chuan_hoa_chat.py`):

- Đầu nhánh e8f673b07: 1 passed.
- Thêm lại dòng `from app.chuan_hoa_chat import _index_hop_le, _co_tool_calls` vào `app/tuyen.py` (đúng dòng đã xóa ở 839ef43c7): 1 failed.
- Gỡ dòng import (khôi phục): 1 passed.

Đỏ-trước-xanh đạt; test bảo vệ thật chống dead import quay lại.

## 3. Tự chạy lại kiểm chứng (pytest 5 tệp rust, cờ TẮT và BẬT)

Lệnh (worktree tại e8f673b07; lượt BẬT thêm 4 cờ `WEB2API_RUST_*=new`):

```
python3 -m pytest test/test_rust_chuan_hoa_chat.py test/test_rust_dot2_hoi_quy.py \
  test/test_rust_kieu_chat.py test/test_rust_loi_openai.py test/test_rust_module_ai.py -q
```

- Cờ TẮT: **123 passed, 55 skipped, 2 failed, 5 errors** (mã thoát 1).
- Cờ BẬT (4 cờ new): **123 passed, 55 skipped, 2 failed, 5 errors** (mã thoát 1).
- Nền gốc e8c3db075, cùng lệnh cờ TẮT: **122 passed, 55 skipped, 2 failed, 5 errors**.

Cả 2 failed (`test_str_subclass_cannot_override_encode[False/True]`) và 5 errors đều do native `.so` chưa build trên máy soát (fixture `native` khẳng định `_nap_rust()` khác None), có sẵn ở nền gốc với đúng số lượng — không phải hồi quy của nhánh nộp. Nhánh nộp thêm đúng 1 test đạt (122 → 123).

## 4. OCR delegate, an ninh, phạm vi

- `ocr delegate preview --format json --from e8c3db075 --to e8f673b07`: tổng 1 tệp, 0 tệp soát được (tệp test bị loại theo `default_path`), +7/-0 dòng. Đã đọc diff trực tiếp thay thế.
- Phạm vi đúng phiếu: chỉ chạm `test/`, không sửa code người khác, không thêm tính năng.
- An ninh: diff không chứa bí mật/token/đường dẫn tuyệt đối/dữ liệu người dùng.
- Cấu hình local kho `~/workspace/du-an` hiện không đặt `core.hooksPath` (máy ảo thay mới); lượt soát không đặt, không dùng `--no-verify`.

## 5. Low còn lại (GM quyết)

- **L1 — L-stale kiểm version/hash thật chưa làm.** Guard mtime `_so_cu` đã có + test, nhưng kiểm version/hash thật của `.so` cần phía Rust nhúng thông tin vào `.so`, ngoài phạm vi `app/`+`test/`. GM đã ghi nhận như -6 L1 và dặn không fail vì điểm này; ghi low để theo dõi.
- **L2 — Số liệu pytest trong báo cáo thợ lệch với tái chạy.** Thợ ghi "130 passed, 55 skipped, 5 errors"; máy soát tái chạy được 123 passed, 55 skipped, 2 failed + 5 errors (cả hai lượt cờ), nền gốc 122 passed cùng 2 failed/5 errors. Tổng không-skip bằng 130 nên nhiều khả năng máy thợ đã build một phần `.so` hoặc đếm khác; kết luận không hồi quy vẫn đứng vững theo đối chiếu nền. Chỉ sai số liệu báo cáo, không sai code.

## 6. Chưa kiểm

- Test cần native `.so` đã build (2 failed + 5 errors ở trên): máy soát chưa build extension Rust; phiếu này là Python nên không chặn kết luận.
- Đột biến lùi từng bản sửa cho 5/6 lỗi cũ (L4, L1 module AI, L-test muse2api, L-test exec_module, L-stale): đã kiểm tổ tiên commit, hiện diện mã và test hồi quy đạt; chỉ L1 đợt 3 và L3 đợt 3 được kiểm đỏ-trước-xanh trực tiếp trong lượt này.
- Kiểm sống/gọi thật: không thuộc phạm vi phiếu.

## Kết luận

**REVIEW PASS** — 0 critical/high/medium, test mới đỏ-trước-xanh đã kiểm, kiểm chứng tự chạy không hồi quy so với nền gốc. Hai low ở mục 5 để GM quyết.
