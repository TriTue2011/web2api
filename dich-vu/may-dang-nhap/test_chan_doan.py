# test_chan_doan.py — Q-D (đề nghị xin quyền 04/11): nhật ký chẩn đoán đăng nhập phải KHÔNG chứa bí mật.
# Chỉ có tên miền + đường dẫn (không query/fragment: OAuth mang login_hint/state/code), selector đã che email, vòng đệm có trần.
from __future__ import annotations

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import _gia_goi  # noqa: F401

from src import chan_doan


def setup_function(_):
    chan_doan.xoa()


def test_url_bo_query_fragment_va_ma_dai():
    u = "https://accounts.google.com/o/oauth2/auth?login_hint=nguoi.a%40example.com&state=abc&code=4/0AeanS0Zxxxxxxxxxxxxxxxxx#frag"
    r = chan_doan.lam_sach_url(u)
    assert r == "accounts.google.com/o/oauth2/auth"
    r2 = chan_doan.lam_sach_url("https://chatgpt.com/c/00000000-0000-0000-0000-000000000000")
    assert r2 == "chatgpt.com/c/«dai»"
    assert chan_doan.lam_sach_url("nguoi.a@example.com/signin") == "" or "@" not in chan_doan.lam_sach_url("nguoi.a@example.com/signin")


def test_selector_che_email_va_cat_do_dai():
    s = chan_doan.che_selector('div[data-identifier="chu.nha@example.com"]')
    assert "chu.nha@example.com" not in s and "«email»" in s
    assert len(chan_doan.che_selector("a" * 1000)) <= chan_doan.TRAN_SELECTOR


def test_ghi_va_doc_theo_thu_tu_moi_nhat_cuoi_va_co_tran():
    for i in range(chan_doan.TRAN_VONG + 20):
        chan_doan.ghi("bam", selector=f"#n{i}", ket_qua="khong_thay")
    r = chan_doan.doc(50)
    assert len(r) == 50 and r[-1]["selector"] == f"#n{chan_doan.TRAN_VONG + 19}"
    assert len(chan_doan.doc(10_000)) == chan_doan.TRAN_VONG


def test_ghi_chi_nhan_truong_cho_phep_va_loai_hop_le():
    chan_doan.ghi("bam", selector="#a", ket_qua="bam_duoc", mat_khau="xyz", cookie="sid=1", email="nguoi.b@example.org")
    chan_doan.ghi("khong_hop_le", selector="#b")
    r = chan_doan.doc(10)
    assert len(r) == 1 and set(r[0]) <= {"luc", "loai", "selector", "url", "ket_qua", "ma_loi"}
    assert "xyz" not in str(r) and "nguoi.b@example.org" not in str(r)


def test_gan_trang_ghi_dieu_huong_chi_khung_chinh():
    class Khung:
        def __init__(self, url, cha=None):
            self.url, self.parent_frame = url, cha

    class Trang:
        def __init__(self):
            self.nghe, self.main_frame = {}, Khung("https://x.com/")

        def on(self, ten, fn):
            self.nghe[ten] = fn

    t = Trang()
    chan_doan.gan_trang(t)
    t.nghe["framenavigated"](Khung("https://accounts.google.com/signin?hint=chu.nha@example.com#x", cha=None))
    t.nghe["framenavigated"](Khung("https://iframe.example/ads", cha=object()))  # khung con: bỏ
    r = chan_doan.doc(10)
    assert [b["url"] for b in r] == ["accounts.google.com/signin"] and r[0]["loai"] == "dieu_huong"


def test_url_che_jwt_dau_cham_dau_bang_va_noi_dung_data():
    assert chan_doan.lam_sach_url("https://x.example/cb/eyJhbGciOi.eyJzdWIiOiIx.c2ln") == "x.example/cb/«dai»"
    assert chan_doan.lam_sach_url("https://x.example/a%3Db=c;d/ok") == "x.example/«dai»/ok"
    assert chan_doan.lam_sach_url("data:text/html;base64,PGh0bWw+bWF0LWtoYXU=") == "data:«noi-dung»"
    assert chan_doan.lam_sach_url("blob:https://x.example/uuid") == "blob:«noi-dung»"


class _NguCanh:
    """Context giả: có ``pages``, ``on`` như Playwright; ``dong()`` gọi các hàm nghe «close»."""

    def __init__(self):
        self.pages, self.nghe = [], {}

    def on(self, ten, fn):
        self.nghe.setdefault(ten, []).append(fn)

    def dong(self):
        for fn in self.nghe.get("close", []):
            fn(self)


class _TrangCua:
    def __init__(self, ctx):
        self.context, self.nghe = ctx, {}

    def on(self, ten, fn):
        self.nghe[ten] = fn


def test_doc_theo_ho_so_chi_tra_buoc_cua_ho_so_do_va_khong_lo_ten_ho_so():
    # Lỗi Codex 2 (24/12): cổng MCP từng đọc được bước đăng nhập của hồ sơ khác (kể cả lượt của chủ máy).
    a, b = _NguCanh(), _NguCanh()
    chan_doan.gan_ngu_canh(a, "ho-so-a")
    chan_doan.gan_ngu_canh(b, "ho-so-b")
    chan_doan.ghi("bam", page=_TrangCua(a), selector="#cua-a", ket_qua="bam_duoc")
    chan_doan.ghi("bam", page=_TrangCua(b), selector="#cua-b", ket_qua="khong_thay")
    chan_doan.ghi("bam", selector="#khong-ro", ket_qua="loi")  # không biết trang ⇒ không thuộc hồ sơ nào

    assert [m["selector"] for m in chan_doan.doc(10, "ho-so-a")] == ["#cua-a"]
    assert [m["selector"] for m in chan_doan.doc(10, "ho-so-b")] == ["#cua-b"]
    assert chan_doan.doc(10, "") == []  # hồ sơ rỗng không khớp bước «không rõ hồ sơ»
    tat_ca = chan_doan.doc(10)
    assert len(tat_ca) == 3 and all("ho_so" not in m for m in tat_ca)
    assert "ho-so-a" not in str(tat_ca)


def test_dieu_huong_gan_ho_so_va_go_khi_context_dong():
    ctx = _NguCanh()
    t = _TrangCua(ctx)
    ctx.pages.append(t)
    chan_doan.gan_ngu_canh(ctx, "ho-so-c")

    class Khung:
        url, parent_frame = "https://accounts.google.com/signin", None

    t.nghe["framenavigated"](Khung())
    assert [m["url"] for m in chan_doan.doc(10, "ho-so-c")] == ["accounts.google.com/signin"]
    ctx.dong()
    assert id(ctx) not in chan_doan._ho_so_cua


def test_tuyen_nhan_ho_so_qua_header_khong_qua_query():
    # Access log của uvicorn ghi cả query string, mà tên hồ sơ mang phần trước @ của email.
    import ast

    cay = ast.parse((Path(__file__).resolve().parent / "src" / "main.py").read_text(encoding="utf-8"))
    ham = {n.name: n for n in cay.body if isinstance(n, ast.AsyncFunctionDef)}
    for ten in ("api_man_hinh", "api_chan_doan"):
        nguon = ast.unparse(ham[ten].args)
        assert "alias='X-W2a-Ho-So'" in nguon and "Header(" in nguon, (ten, nguon)


def test_tuyen_tu_choi_profile_trong_query_va_xac_nhan_da_loc():
    from fastapi.testclient import TestClient

    from src import main

    app = main.app
    app.dependency_overrides = {}
    goi = TestClient(app)
    # Bỏ qua lớp khoá dịch vụ/nhóm tính năng: thứ cần kiểm là cách tuyến xử lý hồ sơ.
    for r in app.routes:
        if getattr(r, "path", "") in ("/v1/man-hinh", "/v1/chan-doan"):
            for d in r.dependant.dependencies:
                app.dependency_overrides[d.call] = lambda: None
    try:
        assert goi.get("/v1/man-hinh?profile=ho-so-a").status_code == 400
        chan_doan.gan_ngu_canh(_NguCanh(), "ho-so-a")
        r = goi.get("/v1/chan-doan", headers={"X-W2a-Ho-So": "ho-so-a"})
        assert r.status_code == 200 and r.headers.get("X-W2a-Chan-Doan-Ho-So") == "khop"
        r2 = goi.get("/v1/chan-doan")
        assert r2.status_code == 200 and "X-W2a-Chan-Doan-Ho-So" not in r2.headers
    finally:
        app.dependency_overrides = {}
