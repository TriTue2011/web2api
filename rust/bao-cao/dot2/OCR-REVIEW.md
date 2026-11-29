# Tự soát OCR đợt 2 (delegation)

Workspace mode; chỉ host đọc diff, không chạy ocr review. Toàn bộ kết quả test theo lô và recheck đã được đọc sau khi tiến trình kết thúc.

| Tệp | Trạng thái | Kết quả |
|---|---|---|
| `app/loi_openai.py` | modified | reviewed |
| `app/rust_kieu_chat.py` | modified | reviewed |
| `rust/.gitignore` | modified | reviewed |
| `rust/check_shadow.py` | modified | reviewed |
| `rust/evidence/gate.json` | modified | reviewed |
| `rust/kieu-chat-rs/rust-anything.json` | modified | reviewed |
| `rust/kieu-chat-rs/shadow/kieu_chat_shadow.py` | modified | reviewed |
| `app/loi_openai_thuan.py` | added | reviewed |
| `app/rust_loi_openai.py` | added | reviewed |
| `rust/bao-cao/dot1/OCR-REVIEW.json` | added | reviewed |
| `rust/bao-cao/dot2/evidence/analyze-thuan.json` | added | reviewed |
| `rust/bao-cao/dot2/evidence/analyze.json` | added | reviewed |
| `rust/bao-cao/dot2/evidence/bench-callers.json` | added | reviewed |
| `rust/bao-cao/dot2/evidence/bench.json` | added | reviewed |
| `rust/bao-cao/dot2/evidence/diff-first.json` | added | reviewed |
| `rust/bao-cao/dot2/evidence/diff-kieu.json` | added | reviewed |
| `rust/bao-cao/dot2/evidence/diff.json` | added | reviewed |
| `rust/bao-cao/dot2/evidence/fuzz.json` | added | reviewed |
| `rust/bao-cao/dot2/evidence/gate-kieu.json` | added | reviewed |
| `rust/bao-cao/dot2/evidence/gate.json` | added | reviewed |
| `rust/bao-cao/dot2/evidence/linkage.json` | added | reviewed |
| `rust/bao-cao/dot2/evidence/no-fastapi.json` | added | reviewed |
| `rust/bao-cao/dot2/evidence/pytest-all.json` | added | reviewed |
| `rust/bao-cao/dot2/evidence/pytest-batch6-recheck.json` | added | reviewed |
| `rust/bao-cao/dot2/evidence/pytest-focused.json` | added | reviewed |
| `rust/bao-cao/dot2/evidence/pytest-related.json` | added | reviewed |
| `rust/bao-cao/dot2/evidence/shadow-kieu.json` | added | reviewed |
| `rust/bao-cao/dot2/evidence/shadow.json` | added | reviewed |
| `rust/bao-cao/dot2/evidence/verification-status.json` | added | reviewed |
| `rust/build-extensions.sh` | added | reviewed |
| `rust/check_shadow_loi_openai.py` | added | reviewed |
| `rust/chuan_hoa_bang_chung.py` | added | reviewed |
| `rust/kiem_pytest_dot2.py` | added | reviewed |
| `rust/loi-openai-rs/.gitignore` | added | reviewed |
| `rust/loi-openai-rs/Cargo.toml` | added | reviewed |
| `rust/loi-openai-rs/build.rs` | added | reviewed |
| `rust/loi-openai-rs/python/loi_openai_thuan_rs/__init__.py` | added | reviewed |
| `rust/loi-openai-rs/recorded-from.json` | added | reviewed |
| `rust/loi-openai-rs/rust-anything.json` | added | reviewed |
| `rust/loi-openai-rs/shadow/loi_openai_thuan_shadow.py` | added | reviewed |
| `rust/loi-openai-rs/src/lib.rs` | added | reviewed |
| `rust/loi-openai-rs/src/port.rs` | added | reviewed |
| `rust/loi-openai-rs/src/unicode.rs` | added | reviewed |
| `rust/tao_inputs_loi_openai.py` | added | reviewed |

Đã lấy rules cho toàn bộ tệp bằng ocr delegate rule --format json --repo <workspace>.
Tracked: đọc git --no-pager diff --no-ext-diff --no-textconv --no-color HEAD.
Untracked: đọc toàn tệp. JSON analyze parse toàn bộ units/risks/summary/schema; corpus JSONL
parse theo newline ASCII và replay. Docs/tests/lock/log bị OCR loại vẫn kiểm như bằng chứng.

Các sửa bổ sung trong tự soát:

- Medium: equality trả đối tượng ném lỗi ở __bool__ có thể thoát shadow; đổi bool bên trong try, test RED/green.
- Medium (test): fixture native mới không được bắt CI mặc định off cần binary; dùng skip nếu chưa build, như đợt1. Lượt xác minh ở máy này có native thật.
- Low: metadata export line cập nhật theo AST sau dispatcher; bỏ đường máy trong output và sửa whitespace báo cáo lịch sử.

Critical/high còn lại: 0. **Medium còn lại: 1** (hiệu năng thử nghiệm).

- path: app/rust_loi_openai.py; start_line: 41; category: performance; severity: medium.
  Đường new qua adapter chậm hơn Python cho loai_theo_ma (~2,82x thời gian) và than_loi
  chuỗi ngắn (~1,17x). Đây là chi phí biên CPython/Python, không có sai khác kết quả.
  Giữ cờ mặc định off; chưa đề nghị bật sản xuất. Trước cutover cần gộp caller/larger
  unit hoặc giảm chi phí bridge và đo lại tải thật. Số đo trong evidence/bench-callers.json.
  Không sửa ngoài phạm vi đơn vị được giao để che số bench.
Giới hạn: gate tĩnh không thấy lỗi Python ngầm trong helper; corpus108 ca lỗi và shadow bù.
Chrome/DevTools môi trường không chạy được, full-suite có lỗi/timeout sẽ ghi số thật riêng.
Impact: cờ off giữ Python; new chạy qua PyO3, shadow chạy đôi giữ kết quả Python, load lỗi hoặc UCD khác15.1 lùi Python.
Public import app.loi_openai giữ được; Python vẫn là máy chủ, không sửa hợp đồng module.

Kết quả cuối: total_files=107; reviewable=44; reviewed=44; skipped=0; coverage_rate=100%; excluded=63.
