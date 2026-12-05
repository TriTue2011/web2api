"""Đầu vào giả cho record `chon_model.py`; chỉ dùng dữ liệu tổng hợp, không đọc dữ liệu dịch vụ."""
import json
from pathlib import Path

out = []


def add(fn, args):
    out.append({"fn": fn, "args": args})


def encode(v):
    if isinstance(v, str) and any(0xD800 <= ord(c) <= 0xDFFF for c in v):
        b = v.encode("utf-16-le", "surrogatepass")
        return {"$utf16": [int.from_bytes(b[i : i + 2], "little") for i in range(0, len(b), 2)]}
    if isinstance(v, list):
        return [encode(x) for x in v]
    if isinstance(v, dict):
        return {k: encode(x) for k, x in v.items()}
    return v


snap_cb = {
    "catalog": [
        {"id": "mod-a", "tien_to": "pa", "ten": "Module A"},
        {"id": "mod-b", "tien_to": "pb", "ten": "Module B"},
    ],
    "tu_xa": [{"id": "tx-c", "tien_to": "pc"}],
    "dang_chay": ["mod-a", "tx-c"],
}

# 1. Model lạ & kiểu sai cho cả chon_module_cho_model và chon_theo_model
weird_models = [
    "m1",
    "a",
    "ab",
    "",
    "la/m1",
    "/m1",
    "pa/",
    "a/b/c",
    "🦀/m1",
    "pa/🦀",
    "'\"/m",
    "\x00/m",
    "\n/m",
    "\t/m",
    "\x1b[31m/m",
    "\ud800/m",
    "pa/m\ud800",
    None,
    123,
    True,
    False,
    [],
    {},
]
for m in weird_models:
    add("chon_module_cho_model", [snap_cb, m])
    add("chon_theo_model", [snap_cb, m])
    add("chon_theo_model", [snap_cb, m, False])

for bad_snap in [None, [], 123, "snapshot"]:
    add("chon_module_cho_model", [bad_snap, "pa/m1"])
    add("chon_theo_model", [bad_snap, "pa/m1"])

# 2. Trùng tiền tố & thứ tự ưu tiên
snap_dup_catalog = {
    "catalog": [
        {"id": "mod-1", "tien_to": "pa", "ten": "Module 1"},
        {"id": "mod-2", "tien_to": "pa", "ten": "Module 2"},
    ],
    "tu_xa": [],
    "dang_chay": ["mod-1", "mod-2"],
}
snap_dup_catalog_first_stopped = {
    "catalog": [
        {"id": "mod-1", "tien_to": "pa", "ten": "Module 1"},
        {"id": "mod-2", "tien_to": "pa", "ten": "Module 2"},
    ],
    "tu_xa": [],
    "dang_chay": ["mod-2"],
}
snap_cat_vs_tx = {
    "catalog": [{"id": "cat-a", "tien_to": "pa", "ten": "Catalog A"}],
    "tu_xa": [{"id": "tx-a", "tien_to": "pa"}],
    "dang_chay": ["cat-a", "tx-a"],
}
snap_cat_vs_tx_cat_stopped = {
    "catalog": [{"id": "cat-a", "tien_to": "pa", "ten": "Catalog A"}],
    "tu_xa": [{"id": "tx-a", "tien_to": "pa"}],
    "dang_chay": ["tx-a"],
}
snap_dup_tx = {
    "catalog": [],
    "tu_xa": [
        {"id": "tx-1", "tien_to": "px"},
        {"id": "tx-2", "tien_to": "px"},
    ],
    "dang_chay": ["tx-1", "tx-2"],
}
snap_combo_prefix_run = {
    "catalog": [{"id": "mod-combo", "tien_to": "combo", "ten": "Combo Mod"}],
    "tu_xa": [],
    "dang_chay": ["mod-combo"],
}
snap_combo_prefix_tx = {
    "catalog": [],
    "tu_xa": [{"id": "tx-combo", "tien_to": "combo"}],
    "dang_chay": ["tx-combo"],
}
snap_combo_prefix_stopped = {
    "catalog": [{"id": "mod-combo", "tien_to": "combo", "ten": "Combo Mod"}],
    "tu_xa": [],
    "dang_chay": [],
}

for s, m in [
    (snap_dup_catalog, "pa/m1"),
    (snap_dup_catalog_first_stopped, "pa/m1"),
    (snap_cat_vs_tx, "pa/m1"),
    (snap_cat_vs_tx_cat_stopped, "pa/m1"),
    (snap_dup_tx, "px/m1"),
]:
    add("chon_module_cho_model", [s, m])
    add("chon_theo_model", [s, m])

for s in [snap_combo_prefix_run, snap_combo_prefix_tx, snap_combo_prefix_stopped]:
    for ctt in [None, True, False]:
        add("chon_theo_model", [s, "combo/ten", ctt])
        add("chon_theo_model", [s, "ten", ctt])

# 3. Combo & biên ID_HOP_LE
combo_ids = [
    "a",
    "0",
    "ab",
    "0a",
    "a_",
    "a-",
    "a" + "b" * 40,  # len 41 (hợp lệ)
    "a" + "b" * 41,  # len 42 (vượt biên)
    "Ab",
    "_a",
    "-a",
    "ab\n",
    "a/b",
    "",
]
for cid in combo_ids:
    for mdl in [f"combo/{cid}", cid]:
        for ctt in [None, True, False]:
            add("chon_theo_model", [snap_cb, mdl, ctt])

# 4. Module vừa gỡ & snapshot rỗng / cấu trúc méo
snap_before_uninstall = {
    "catalog": [
        {"id": "mod-thuong", "tien_to": "pt", "ten": "Thường"},
        {"id": "mod-anh", "tien_to": "pi", "ten": "Ảnh"},
    ],
    "tu_xa": [{"id": "tx-1", "tien_to": "px"}],
    "dang_chay": ["mod-thuong", "mod-anh", "tx-1"],
}
snap_after_rm_tx = {
    "catalog": snap_before_uninstall["catalog"],
    "tu_xa": [],
    "dang_chay": ["mod-thuong", "mod-anh"],
}
snap_after_rm_thuong_all = {
    "catalog": [{"id": "mod-anh", "tien_to": "pi", "ten": "Ảnh"}],
    "tu_xa": [],
    "dang_chay": ["mod-anh"],
}
snap_after_unconf_anh = {
    "catalog": [{"id": "mod-anh", "tien_to": "pi", "ten": "Ảnh"}],
    "tu_xa": [],
    "dang_chay": [],
}
snap_dangling = {
    "catalog": [{"id": "mod-a", "tien_to": "pa"}],  # thiếu ten
    "tu_xa": [{"id": "tx-z", "tien_to": "pz"}],
    "dang_chay": ["ghost-id", 123, "tx-z"],
}
snap_malformed = {
    "catalog": "not-list",
    "tu_xa": [None, {"id": 1, "tien_to": "pa"}],
    "dang_chay": "not-list",
}

for s, m in [
    (snap_before_uninstall, "px/m1"),
    (snap_after_rm_tx, "px/m1"),
    (snap_before_uninstall, "pt/m1"),
    (snap_after_rm_thuong_all, "pt/m1"),
    (snap_before_uninstall, "pi/m1"),
    (snap_after_unconf_anh, "pi/m1"),
    ({}, "pa/m1"),
    ({}, "px/m1"),
    (snap_dangling, "la/m1"),
    (snap_dangling, "pa/m1"),
    (snap_malformed, "pa/m1"),
]:
    add("chon_module_cho_model", [s, m])
    add("chon_theo_model", [s, m])

add("chon_theo_model", [{}, "ab", True])
add("chon_theo_model", [{}, "combo/ab", False])

# 5. Model tắt
for model_tat in [None, [], ["pa/m1"], ["pa/m2", 123, None, "pa/m1"]]:
    for mdl in ["pa/m1", "pa/m2", "pc/m1"]:
        add("chon_module_cho_model", [snap_cb, mdl, model_tat])
        add("chon_theo_model", [snap_cb, mdl, None, model_tat])
    # Module chưa chạy ưu tiên module_not_configured trước khi kiểm model_tat
    add("chon_module_cho_model", [snap_cb, "pb/m1", model_tat + ["pb/m1"] if isinstance(model_tat, list) else ["pb/m1"]])
    add("chon_theo_model", [snap_cb, "pb/m1", None, model_tat + ["pb/m1"] if isinstance(model_tat, list) else ["pb/m1"]])

# 6. Capability (kiem_kha_nang)
cap_cases = [
    (["chat"], "mod-a", "trò chuyện", ["chat"]),
    ([], "mod-a", "trò chuyện", ["chat"]),
    (["anh"], "mod-a", "tạo ảnh", ["anh"]),
    (["chat"], "mod-a", "tạo ảnh", ["anh"]),
    (["video_tao", "video_trang_thai", "video_tai"], "mod-v", "tạo video", ["video_tao", "video_trang_thai", "video_tai"]),
    (["video_tao", "video_trang_thai"], "mod-v", "tạo video", ["video_tao", "video_trang_thai", "video_tai"]),
    (["video_tao"], "mod-v", "tạo video", ["video_tao", "video_trang_thai", "video_tai"]),
    ([], "mod-v", "tạo video", ["video_tao", "video_trang_thai", "video_tai"]),
    (["phan_tich_tai_lieu"], "mod-doc", "phân tích tài liệu", ["phan_tich_tai_lieu"]),
    (["chat"], "mod-doc", "phân tích tài liệu", ["phan_tich_tai_lieu"]),
    (["chat"], "mod-a", "rỗng", []),
    ([], "mod-a", "rỗng", []),
    ([123, None, "chat"], "mod-a", "trò chuyện", ["chat"]),
    ([123, None], "mod-a", "trò chuyện", ["chat"]),
    (["chat", "🦀"], "mod-\ud800", "việc \ud800", ["chat"]),
    (["chat"], "mod-\ud800", "việc \ud800", ["anh\ud800"]),
    # TypeError cases
    (["chat"], "mod-a", "trò chuyện", [123]),
    (["chat"], "mod-a", "trò chuyện", ["chat", None]),
    (["chat"], "mod-a", "trò chuyện", [True]),
    ("chat", "mod-a", "trò chuyện", ["chat"]),
    (None, "mod-a", "trò chuyện", ["chat"]),
    ({}, "mod-a", "trò chuyện", ["chat"]),
    (["chat"], 123, "trò chuyện", ["chat"]),
    (["chat"], "mod-a", None, ["chat"]),
    (["chat"], "mod-a", "trò chuyện", "chat"),
    (["chat"], "mod-a", "trò chuyện", None),
]
for args in cap_cases:
    add("kiem_kha_nang", list(args))

path = Path(__file__).resolve().parent / "chon-model-rs/inputs.jsonl"
path.parent.mkdir(parents=True, exist_ok=True)
path.write_text("".join(json.dumps(encode(x), ensure_ascii=True) + "\n" for x in out), encoding="utf-8")
print(len(out), "custom inputs")
