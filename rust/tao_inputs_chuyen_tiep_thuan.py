"""Đầu vào giả cho record `chuyen_tiep_thuan.py`; chỉ dùng dữ liệu tổng hợp, không đọc dữ liệu dịch vụ."""
import json
import math
from pathlib import Path

out = []


def add(fn, args):
    out.append({"fn": fn, "args": args})


def encode(v):
    if isinstance(v, bool) or v is None:
        return v
    if isinstance(v, int):
        if v < -9007199254740991 or v > 9007199254740991:
            return {"$int": str(v)}
        return v
    if isinstance(v, float):
        if math.isnan(v):
            return {"$num": "NaN"}
        if math.isinf(v):
            return {"$num": "Infinity" if v > 0 else "-Infinity"}
        if v == 0.0 and math.copysign(1.0, v) < 0:
            return {"$num": "-0"}
        return v
    if isinstance(v, str):
        if any(0xD800 <= ord(c) <= 0xDFFF for c in v):
            b = v.encode("utf-16-le", "surrogatepass")
            return {"$utf16": [int.from_bytes(b[i : i + 2], "little") for i in range(0, len(b), 2)]}
        return v
    if isinstance(v, bytes):
        return {"$bytes": list(v)}
    if isinstance(v, tuple):
        return {"$tuple": [encode(x) for x in v]}
    if isinstance(v, set):
        return {"$set": [encode(x) for x in sorted(v, key=repr)]}
    if isinstance(v, list):
        return [encode(x) for x in v]
    if isinstance(v, dict):
        if all(isinstance(k, str) for k in v) and not (len(v) == 1 and next(iter(v)).startswith("$")):
            return {k: encode(x) for k, x in v.items()}
        return {"$dict": [[encode(k), encode(x)] for k, x in v.items()]}
    return v


UNICODE_WS = [
    "\t",
    "\n",
    "\r",
    "\x0b",
    "\x0c",
    "\x1c",
    "\x1d",
    "\x1e",
    "\x1f",
    "\x85",
    "\xa0",
    "\u1680",
    "\u2000",
    "\u2028",
    "\u2029",
    "\u3000",
]

K1 = "khoa-gia-mot-00001234"
K2 = "khoa-gia-hai-00005678"
K3 = "khoa-gia-ba-00009012"
K_ALLOW = "sk-khoa-tu-xa-RIENG-7777"

# 1. ds_khoa
ds_khoa_cases = [
    "",
    "   ",
    ",,,",
    " , , \n , ",
    "\u200b",
    f"\u200b{K1}\u200b",
    f"{K1}\u200b{K2}",
    K1,
    f" {K1} ",
    f"{K1},{K2}",
    f"{K1}, {K2}, {K3}",
    f"{K1}\n{K2}\r\n{K3}",
    f"{K1}\t{K2},{K3}\n{K1}",
    f"{K2}, {K1}, {K3}, {K1}, {K2}, {K_ALLOW}",
    f"khoá-việt-01, khoá-việt-02, {K_ALLOW}",
    f"🦀,🔑,{K1},🦀",
    "\ud800",
    "\udfff",
    f"a\ud800b,c\udfffd,a\ud800b",
    [],
    [""],
    ["   ", "\t\n", "\xa0\u3000"],
    [K1],
    [K2, K1, K2, K3, K1],
    [f"  {K1}  ", K1, f"\t{K1}\n", f"\xa0{K2}\u3000"],
    ["a,b", "a,b", "c\nd"],
    [None, "", "   ", K1, 123, True, False, 0, 1.5, K2],
    [float("nan"), float("inf"), float("-inf"), -0.0, 10**400, -10**400],
    [b"khoa-gia-bytes", ("t", 1), ["long", "nhau"], {"khoa": 1}],
    ["\ud800", "\udfff", " \ud800 ", "\ud800"],
    ["\u200b", f"\u200b{K1}", K1, "tiếng-việt-🦀"],
    None,
    0,
    123,
    True,
    False,
    3.14,
    float("nan"),
    float("inf"),
    float("-inf"),
    -0.0,
    10**400,
    -10**400,
    b"khoa-gia-mot-00001234",
    (K1, K2),
    (),
    {K1},
    set(),
    {"ds": [K1, K2]},
    {},
]
for ws in UNICODE_WS:
    ds_khoa_cases.append(f"{ws}{K1}{ws}{K2}{ws},{ws}{K1}{ws}")
    ds_khoa_cases.append([f"{ws}{K1}{ws}", ws, f"{ws}{K2}"])
for x in ds_khoa_cases:
    add("ds_khoa", [x])

# 2. lam_sach_content_type
ct_cases = [
    "",
    "   ",
    "application/json",
    "text/plain",
    "Application/JSON",
    "TEXT/PLAIN",
    "Image/PNG",
    "X-Custom/Vnd.Api+Json",
    "a!#$&^_.+-/b!#$&^_.+-",
    "application",
    "json",
    "/",
    "/json",
    "text/",
    "a/b/c",
    "text/plain/extra",
    "text/plain; charset=utf-8",
    "application/json;charset=UTF-8",
    "multipart/form-data; boundary=xyz",
    "text/plain\n",
    "text/plain\r\n",
    "text/plain\n\x00",
    "text/plain\na",
    "text/plain\x00",
    "text / plain",
    "\u200btext/plain",
    "text/plain\u200b",
    "văn_bản/thuần",
    "text/tiếng-việt",
    "🦀/png",
    "image/🦀",
    "\ud800",
    "text/\ud800",
    "text/plain\udfff",
    "\ud800/\udfff",
    None,
    0,
    123,
    True,
    False,
    3.14,
    float("nan"),
    float("inf"),
    float("-inf"),
    -0.0,
    10**400,
    b"text/plain",
    ("text/plain",),
    ["text/plain"],
    {"ct": "text/plain"},
    [],
    {},
]
for ch in "!#$&^_.+-":
    ct_cases.append(f"t{ch}a/s{ch}b")
for bad in ["(", ")", "<", ">", "@", ",", ";", ":", "\\", '"', "[", "]", "?", "=", "*", "%", "~", "`", "{", "}", "|"]:
    ct_cases.append(f"text{bad}a/plain")
for ws in UNICODE_WS:
    ct_cases.append(f"{ws}application/json{ws}")
for x in ct_cases:
    add("lam_sach_content_type", [x])

# 3. lam_sach_ten_tep
ten_tep_cases = [
    ("",),
    (None,),
    (0,),
    (False,),
    (True,),
    (123,),
    (3.14,),
    (float("nan"),),
    (float("inf"),),
    (float("-inf"),),
    (-0.0,),
    (10**400,),
    (b"tep.txt",),
    (["a"],),
    (("a",),),
    ({"a": 1},),
    (".",),
    ("..",),
    ("...",),
    ("....hidden",),
    (".hidden",),
    ("..hidden.txt",),
    (" . .hidden ",),
    ("...   ",),
    ("a/b/c.txt",),
    ("a\\b\\c.txt",),
    ("../..",),
    ("../../thu_muc/tep.txt",),
    ("..\\..\\thu_muc\\tep.txt",),
    ("a/b/",),
    ("a\\b\\",),
    ("/",),
    ("\\",),
    ("%2e%2e%2f..%2fthu_muc%2ftep.txt",),
    ("%5c%5c",),
    ("%2e%2e%5cthu_muc%5ctep.txt",),
    ("%00",),
    ("tep%00.txt",),
    ("%FF",),
    ("%C0%AF",),
    ("%E2%82%AC",),
    ("%",),
    ("%2",),
    ("%ZZ",),
    ("tep%20ten.txt",),
    ("tep%2f..%2f.hidden",),
    ("%2e%2e%2f",),
    ("\x00",),
    ("\x7f",),
    ("a\x00b\x1fc\x7fd.txt",),
    ("".join(chr(c) for c in range(0x20)) + "\x7f",),
    ("\u200b",),
    (".\u200bhidden",),
    ("tệp văn bản.pdf",),
    ("thư_mục/tài_liệu_tiếng_việt.docx",),
    ("🦀.png",),
    ("thư_mục/ảnh_🦀.jpg",),
    ("\ud800",),
    ("\udfff",),
    ("tep_\ud800.txt",),
    ("thu_muc/\udfff",),
    ("%ED%A0%80",),
    ("", "mac_dinh.bin"),
    ("", ""),
    ("", None),
    (None, "mac_dinh.bin"),
    ("..", "mac_dinh.bin"),
    ("..", ""),
    ("..", None),
    ("a/b/tep.txt", "mac_dinh.bin"),
    ("\x00\x01", False),
    ("   ", 0),
    ("\ud800", "\udfff"),
]
for ws in UNICODE_WS[:8]:
    ten_tep_cases.append((f"{ws}..tep.txt{ws}",))
    ten_tep_cases.append((f".{ws}.hidden",))
for c in [0x01, 0x07, 0x08, 0x0B, 0x0C, 0x1B, 0x1F]:
    ten_tep_cases.append((f"tep{chr(c)}.txt",))
for args in ten_tep_cases:
    add("lam_sach_ten_tep", list(args))

# 4 & 5. phan_loai_loi_mac_dinh và phan_loai
status_codes = [
    200,
    200.0,
    200.5,
    201,
    299,
    299.9,
    300,
    300.0,
    301,
    302,
    399,
    399.9,
    400,
    400.0,
    401,
    401.0,
    402,
    403,
    403.0,
    404,
    404.0,
    405,
    408,
    410,
    413,
    413.0,
    422,
    428,
    429,
    429.0,
    429.5,
    430,
    499,
    499.9,
    500,
    500.0,
    500.5,
    501,
    501.0,
    502,
    503,
    504,
    511,
    599,
    599.0,
    599.9,
    600,
    600.0,
    601,
    100,
    199,
    199.9,
    -1,
    -429,
    -500,
    0,
    True,
    False,
    10**400,
    -10**400,
    2**31 - 1,
    2**63 - 1,
    -(2**63),
    float("nan"),
    float("inf"),
    float("-inf"),
    -0.0,
    # Các ca ném TypeError
    None,
    "429",
    "500",
    "200",
    "",
    "\ud800",
    [],
    [500],
    {},
    {"ma": 500},
    (500,),
    {500},
    b"500",
]
for ma in status_codes:
    add("phan_loai_loi_mac_dinh", [ma])
    add("phan_loai", [ma])

# 6. cat_duong
cat_duong_cases = [
    ([],),
    ([], " > ", 0),
    ([], " > ", -1),
    ([], "", 0),
    (["a"],),
    (["a"], " > ", 1),
    (["abc"], " > ", 3),
    (["abcd"], " > ", 3),
    (["a", "abcdef"], " > ", 4),
    (["abcdef", "a"], " > ", 4),
    (["a", "b"], " > ", 5),
    (["a", "b"], " > ", 4),
    (["a", "b", "c"], " > ", 9),
    (["a", "b", "c"], " > ", 8),
    (["m1:429:a", "m2:500:b", "m3:200:c"], " > ", 20),
    (["m1:429:a", "m2:500:b", "m3:200:c"], " > ", 17),
    (["m1:429:a", "m2:500:b", "m3:200:c"], " > ", 16),
    (["m1:429:a", "m2:500:b", "m3:200:c"], " > ", 8),
    (["m1:429:a", "m2:500:b", "m3:200:c"], " > ", 7),
    (["", ""], " > ", 3),
    (["", ""], " > ", 2),
    (["", "a"], " > ", 0),
    (["a", "b"], " > ", 0),
    (["a", "b"], " > ", -1),
    (["a", "b"], " > ", -100),
    (["a", "b", "c"], "", 2),
    (["a", "b", "c"], "", 3),
    (["a", "b", "c"], "/", 3),
    (["a", "b", "c"], "\n", 3),
    (["a", "b", "c"], "\u3000", 3),
    (["a", "b", "c"], "🦀", 3),
    (["a", "b", "c"], "\ud800", 3),
    (["🦀", "🦀", "🦀"], " > ", 4),
    (["🦀", "🦀", "🦀"], " > ", 3),
    (["tiếng", "việt", "🦀"], " > ", 11),
    (["tiếng", "việt", "🦀"], " > ", 10),
    (["a\ud800", "b\udfff", "c"], " > ", 6),
    (["a\ud800", "b\udfff", "c"], " > ", 5),
    (("a", "b", "c"), " > ", 5),
    (("a", "b", "c"), " > ", 9),
    ((), " > ", 0),
    (["x" * 1022, "y" * 1023],),  # len = 1022 + 3 + 1023 = 2048
    (["x" * 1022, "y" * 1024],),  # len = 2049 > 2048
    (["x" * 2048],),
    (["x" * 2049],),
    (["a", "b"], " | ", True),
    (["a", "b"], " | ", False),
    (["a", "b"], " | ", 10**400),
    (["a", "b"], " | ", -10**400),
    (["a", "b"], " | ", float("inf")),
    (["a", "b"], " | ", float("-inf")),
    (["a", "b"], " | ", float("nan")),
    (["a", "b"], " | ", -0.0),
    ({"only_one"}, " > ", 100),
    ({"only_one": 1}, " > ", 2),
    # Các ca ném TypeError / AttributeError
    (["a", 123], " > ", 100),
    ([123], " > ", 100),
    (["a", None], " > ", 100),
    ([True], " > ", 100),
    (["a", b"b"], " > ", 100),
    (["a", "b"], None, 100),
    (["a", "b"], 123, 100),
    (["a", "b"], b" > ", 100),
    (["a", "b"], " > ", None),
    (["a", "b"], " > ", "10"),
    (["a", "b"], " > ", []),
    (None, " > ", 100),
    (123, " > ", 100),
    ({"abcdef"}, " > ", 2),
]
for args in cat_duong_cases:
    add("cat_duong", list(args))

# 7. che_khoa
che_khoa_cases = [
    ("", []),
    ("", [K1]),
    ("khong co khoa", []),
    ("khong co khoa", [K1, K2]),
    (f"loi voi {K1}", [K1]),
    (f"{K1} va {K1}", [K1]),
    (f"loi {K_ALLOW} cu", [K_ALLOW]),
    ("ab", [""]),
    ("", [""]),
    ("12345678901", ["12345678901"]),  # len 11 -> …
    ("123456789012", ["123456789012"]),  # len 12 -> …9012
    ("khoa-gia-a🦀", ["khoa-gia-a🦀"]),  # len 11 -> …
    ("khoa-gia-ab🦀", ["khoa-gia-ab🦀"]),  # len 12 -> …ab🦀
    ("x khoa-gia-0\ud800ab y", ["khoa-gia-0\ud800ab"]),
    ("x khoa-gia-0🦀\udfff y", ["khoa-gia-0🦀\udfff"]),
    ("x khoa-gia-🦀🦀🦀🦀 y", ["khoa-gia-🦀🦀🦀🦀"]),
    # Thứ tự thay tuần tự
    (f"dung {K1} va khoa-gia-mot", ["khoa-gia-mot", K1]),
    (f"dung {K1} va khoa-gia-mot", [K1, "khoa-gia-mot"]),
    (f"ab {K1} cd", [K1, "1234"]),
    (f"ab {K1} cd", ["1234", K1]),
    (f"ab {K1} cd", [K1, "…"]),
    (f"ab {K1} cd", ["…", K1]),
    # chuoi_nhay_cam là tuple, set, str
    (f"{K1} {K2}", (K1, K2)),
    (f"{K1} {K2}", ()),
    (f"{K1} end", {K1}),
    (f"{K1} end", set()),
    ("abc def", "ad"),
    # Chuỗi ngắn / rỗng trong chuoi_nhay_cam
    ("abcdef", ["abc", "def"]),
    ("abcdef", ["", "abc"]),
    ("tiếng việt 🦀 \ud800", ["tiếng", "🦀", "\ud800"]),
    ("dong1\ud800\ndong2\udfff", ["\ud800", "\udfff"]),
    # van_ban không phải str nhưng chuoi_nhay_cam rỗng (không lặp)
    (None, []),
    (123, []),
    (False, []),
    (float("nan"), []),
    ([], []),
    # Các ca ném TypeError / AttributeError
    (None, [K1]),
    (None, [""]),
    (123, [K1]),
    (True, [K1]),
    (["a"], ["a"]),
    ({"a": 1}, ["a"]),
    ("text", None),
    ("text", 123),
    ("text", True),
    ("text", float("nan")),
    ("text", [None]),
    ("text", [123]),
    ("text", [True]),
    ("text", [False]),
    ("text", [b"abc"]),
    ("text", [[]]),
    ("text", [{}]),
    ("text", (None,)),
    (b"abc", [b"a"]),
    (b"abc", ["a"]),
]
for ws in UNICODE_WS:
    che_khoa_cases.append((f"{ws}{K1}{ws}{K2}{ws}", [K1, K2]))
for args in che_khoa_cases:
    add("che_khoa", list(args))

# 8. nhan_khoa
nhan_khoa_cases = [
    "",
    None,
    0,
    False,
    0.0,
    -0.0,
    [],
    (),
    {},
    set(),
    b"",
    "a",
    "ab",
    "12345",
    "1234567890",
    "12345678901",  # len 11 -> …
    "123456789012",  # len 12 -> …9012
    "1234567890123",  # len 13 -> …0123
    K1,
    K2,
    K_ALLOW,
    " ",
    "            ",
    "\u200b",
    "\u200b" * 12,
    "aaaaaaaaaa🦀",  # len 11
    "aaaaaaaaaaa🦀",  # len 12
    "khoa-gia-🦀🦀🦀🦀",
    "khoá-việt-ábcd",
    "e\u0301" * 6,
    "\ud800",
    "\udfff",
    "aaaaaaaaaa\ud800",  # len 11
    "aaaaaaaaaaa\ud800",  # len 12
    "khoa-gia-\ud800\udfffab",
    "khoa-gia-\ud800\udfff\ud800\udfff",
    True,
    1,
    123,
    12345678901,
    123456789012,
    10**400,
    -10**400,
    float("nan"),
    float("inf"),
    float("-inf"),
    1.234567890123,
    b"abc",
    b"khoa-gia-mot-00001234",
    [K1],
    ["a"],
    (K1,),
    (1,),
    {"k": "v"},
    {K1},
]
for ws in UNICODE_WS:
    nhan_khoa_cases.append(ws)
    nhan_khoa_cases.append(ws * 12)
for k in nhan_khoa_cases:
    add("nhan_khoa", [k])

retry_cases = [
    [None],
    [""],
    ["0"],
    ["-0.0"],
    ["-5"],
    ["0.5"],
    ["1"],
    ["15"],
    ["15.25"],
    ["10_0"],
    ["600"],
    ["600.5"],
    ["9999"],
    ["nan"],
    ["NaN"],
    ["-nan"],
    ["inf"],
    ["+inf"],
    ["-inf"],
    ["1e400"],
    ["-1e400"],
    [f"{10**400}"],
    [" 42.5 "],
    ["Wed, 21 Oct 2015 07:28:00 GMT"],
    ["khong-hop-le"],
    ["\ud800"],
    ["12\ud800"],
    [0],
    [False],
    [[], 60.0, 600.0],
    [123],
    [True],
    [1.5],
    [["a"]],
    [{"a": 1}],
    ["15", 30.0, 120.0],
    ["500", 30.0, 120.0],
    ["nan", float("nan"), 600.0],
    ["0.2", 10.0, 50.0],
    ["10", 60.0, None],
]
for ws in UNICODE_WS:
    retry_cases.append([f"{ws}12.5{ws}"])
    retry_cases.append([ws])
for args in retry_cases:
    add("doc_retry_after_so", args)

path = Path(__file__).resolve().parent / "chuyen-tiep-thuan-rs/inputs.jsonl"
path.parent.mkdir(parents=True, exist_ok=True)
path.write_text("".join(json.dumps(encode(x), ensure_ascii=True) + "\n" for x in out), encoding="utf-8")
print(len(out), "custom inputs")
