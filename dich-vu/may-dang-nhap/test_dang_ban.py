"""Máy đăng nhập đang bận (đủ trần trình duyệt, hồ sơ đang dùng việc khác) là tình trạng TẠM của máy, không phải tài
khoản hỏng: phiên phải mang mã có cấu trúc «dang_ban» để w2a thử lại sau thay vì ghi «đăng nhập thất bại».

Đo 24/12/2026: dán nhiều tài khoản một lượt thì lượt thứ ba nhận «Đã mở 2 trình duyệt (trần 2)» và bị ghi
`dang_nhap_that_bai`; thử lại lúc máy rảnh thì thành công ngay.
"""
from __future__ import annotations

import ast
import asyncio
from pathlib import Path

import pytest

import _gia_goi  # noqa: F401

from src import agy_login, auto_login, browser_pool, chatgpt_login, claude_web_login, grok_web_login, muse_web_login  # noqa: F401
from src import gemini_web_login as gm
from src import openai_native_login as oai
from src.browser_pool import HoSoDangBan, TranNguCanh, ma_loi_ban

SRC = Path(__file__).resolve().parent / "src"


def test_ma_loi_ban_xet_theo_kieu_khong_theo_chu():
    assert ma_loi_ban(TranNguCanh(2)) == "dang_ban"
    assert ma_loi_ban(HoSoDangBan("p", 10.0)) == "dang_ban"
    # Cùng lời mà khác kiểu thì không phải bận.
    assert ma_loi_ban(RuntimeError(str(TranNguCanh(2)))) == ""
    assert ma_loi_ban(ValueError("x")) == ""


def test_moi_phien_dang_nhap_tra_error_code():
    lop = [auto_login.LoginSession, *auto_login.LoginSession.__subclasses__()]
    assert len(lop) >= 4, lop
    for c in lop:
        assert c(profile="p", email="a@example.com").to_dict()["error_code"] == "", c
    assert chatgpt_login.ChatGPTOnboardSession(profile="p").to_dict()["error_code"] == ""


@pytest.mark.parametrize("mod,lop,chay", [
    (oai, oai.OpenAILoginSession, "_run"),
    (gm, gm.GeminiWebLoginSession, "_run_inner"),
])
@pytest.mark.parametrize("loi", [TranNguCanh(2), HoSoDangBan("p", 10.0)])
def test_trinh_duyet_ban_thi_phien_mang_ma_dang_ban(monkeypatch, mod, lop, chay, loi):
    async def ban(*_a, **_kw):
        raise loi

    async def khong(*_a, **_kw):
        return None

    monkeypatch.setattr(mod.pool, "get", ban)
    monkeypatch.setattr(mod.pool, "page", ban, raising=False)
    monkeypatch.setattr(mod.pool, "close_profile", khong)
    monkeypatch.setattr(mod.pool, "dau_dang_nhap", lambda *_a: None)
    monkeypatch.setattr(mod.pool, "xong_dang_nhap", lambda *_a: None)
    p = lop(profile="p", email="a@example.com")
    asyncio.run(getattr(mod, chay)(p, "mk-gia"))
    d = p.to_dict()
    assert (d["state"], d["error_code"]) == ("failed", "dang_ban")


def test_do_phien_google_het_cho_khong_xoa_cookie(monkeypatch):
    """Pool đủ trần lúc dò phiên: chưa biết có phiên hay không thì dừng với
    mã bận, không đi nhánh đăng nhập mới xoá cookie người dùng yêu cầu giữ."""
    async def het_cho(*_a, **_kw):
        raise TranNguCanh(2)

    dong = []

    async def ghi_dong(*a, **_kw):
        dong.append(a)

    monkeypatch.setattr(chatgpt_login.pool, "get_cached", lambda _p: None)
    monkeypatch.setattr(chatgpt_login.pool, "read_cookies", het_cho)
    monkeypatch.setattr(chatgpt_login.pool, "close_profile", ghi_dong)
    p = asyncio.run(chatgpt_login.start_chatgpt_onboard(
        profile="p-do-phien", email="a@example.com", password="mk-gia",
        reuse_session=True))
    chatgpt_login._sessions.pop("p-do-phien", None)
    assert (p.state, p.error_code) == ("failed", "dang_ban")
    assert p.reuse_session is True
    assert dong == [], "không được đóng/xoá hồ sơ khi chưa dò được phiên"


def test_cong_bo_thanh_cong_sau_khi_dong_ho_so(monkeypatch):
    """Bên gọi thấy «success» là gọi pool.page() ngay: lúc đóng hồ sơ phiên
    chưa được mang success/completed_at, công bố chỉ sau khi dọn xong."""
    luc_dong = []

    async def chay_gia(session, _password):
        session._thanh_cong = True
        session._dong_bo_xong = True
        session.message = "Dang nhap thanh cong"

    async def dong_gia(profile, **_kw):
        luc_dong.append((profile, p.state, p.completed_at))

    monkeypatch.setattr(chatgpt_login, "_run_onboard_v2", chay_gia)
    monkeypatch.setattr(chatgpt_login.pool, "close_profile", dong_gia)
    p = chatgpt_login.ChatGPTOnboardSession(profile="p-cong-bo", state="running")
    chatgpt_login._sessions[p.profile] = p
    try:
        asyncio.run(chatgpt_login._chay_onboard_co_han(p, "mk-gia"))
    finally:
        chatgpt_login._sessions.pop(p.profile, None)
    assert luc_dong == [("p-cong-bo", "running", None)]
    assert p.state == "success" and p.completed_at is not None
    assert p._giu_cho is False


def test_dong_bo_treo_het_han_van_bao_thanh_cong(monkeypatch):
    """Đã lấy token hợp lệ rồi đồng bộ treo tới hết ngân sách: kết quả là
    thành công kèm cảnh báo đồng bộ, không phải lỗi quá hạn đăng nhập."""
    async def chay_gia(session, _password):
        session._thanh_cong = True
        session.message = "Đăng nhập thành công nhưng chưa đồng bộ được token sang chatgpt2api"
        await asyncio.Event().wait()

    async def dong_gia(*_a, **_kw):
        return None

    ngu_that = asyncio.sleep

    async def ngu_nhanh(giay, *a, **kw):
        return await ngu_that(0.01 if giay >= 5 else giay, *a, **kw)

    monkeypatch.setattr(chatgpt_login, "_run_onboard_v2", chay_gia)
    monkeypatch.setattr(chatgpt_login, "_NGAN_SACH_ONBOARD_S", 0.05)
    monkeypatch.setattr(chatgpt_login.pool, "close_profile", dong_gia)
    monkeypatch.setattr(asyncio, "sleep", ngu_nhanh)
    p = chatgpt_login.ChatGPTOnboardSession(profile="p-dong-bo", state="running")
    chatgpt_login._sessions[p.profile] = p
    try:
        asyncio.run(chatgpt_login._chay_onboard_co_han(p, "mk-gia"))
    finally:
        chatgpt_login._sessions.pop(p.profile, None)
    assert p.state == "success" and p.completed_at is not None
    assert "chưa đồng bộ" in p.message


def test_noi_codex_treo_het_han_van_bao_loi_lien_ket(monkeypatch):
    """Nhờ nối Codex trong cùng lượt mà bước nối treo tới hết ngân sách:
    công bố «success» phải kèm `lien_ket_loi` (không để cả callback lẫn
    lỗi đều rỗng) và không mang `error`/`error_code` cũ theo."""
    async def chay_gia(session, _password):
        session._thanh_cong = True
        session._dong_bo_xong = True
        session.error = "Lỗi cũ"
        session.error_code = "dang_ban"
        await asyncio.Event().wait()

    async def dong_gia(*_a, **_kw):
        return None

    ngu_that = asyncio.sleep

    async def ngu_nhanh(giay, *a, **kw):
        return await ngu_that(0.01 if giay >= 5 else giay, *a, **kw)

    monkeypatch.setattr(chatgpt_login, "_run_onboard_v2", chay_gia)
    monkeypatch.setattr(chatgpt_login, "_NGAN_SACH_ONBOARD_S", 0.05)
    monkeypatch.setattr(chatgpt_login.pool, "close_profile", dong_gia)
    monkeypatch.setattr(asyncio, "sleep", ngu_nhanh)
    p = chatgpt_login.ChatGPTOnboardSession(
        profile="p-noi-codex", state="running",
        lien_ket_url="https://example.com/noi-codex")
    chatgpt_login._sessions[p.profile] = p
    try:
        asyncio.run(chatgpt_login._chay_onboard_co_han(p, "mk-gia"))
    finally:
        chatgpt_login._sessions.pop(p.profile, None)
    assert p.state == "success" and p.completed_at is not None
    assert p.lien_ket_callback == ""
    assert "Codex" in p.lien_ket_loi
    assert p.error is None and p.error_code == ""


def _gan_that_bai(cau: ast.stmt) -> bool:
    """Đặt phiên «failed»: gán thẳng `x.state = "failed"`, hoặc qua hàm phụ `_ket(phiên, "failed", …)`."""
    if isinstance(cau, ast.Expr) and isinstance(cau.value, ast.Call):
        return any(isinstance(a, ast.Constant) and a.value == "failed" for a in cau.value.args)
    return (isinstance(cau, ast.Assign) and isinstance(cau.value, ast.Constant) and cau.value.value == "failed"
            and any(isinstance(t, ast.Attribute) and t.attr == "state" for t in cau.targets))


def _ten_loai(nut: ast.expr | None) -> set[str]:
    if isinstance(nut, ast.Name):
        return {nut.id}
    if isinstance(nut, ast.Tuple):
        return {e.id for e in nut.elts if isinstance(e, ast.Name)}
    return set()


def _gan_ma(cau: ast.stmt) -> bool:
    return isinstance(cau, ast.Assign) and any(isinstance(t, ast.Attribute) and t.attr == "error_code" for t in cau.targets)


def test_moi_khoi_bat_loi_dat_that_bai_deu_gan_ma_loi():
    """Theo CẤU TRÚC mã: luồng đăng nhập nào bắt mọi lỗi rồi đặt phiên «failed» cũng phải gắn `error_code`, kể cả luồng
    thêm sau — nếu không, lỗi bận lọt qua lại thành «đăng nhập thất bại»."""
    thieu, dem = [], 0
    for tep in sorted(SRC.glob("*_login.py")):
        for nut in ast.walk(ast.parse(tep.read_text(encoding="utf-8"))):
            # Bắt mọi lỗi, hoặc bắt riêng chính lỗi bận.
            if not (isinstance(nut, ast.ExceptHandler) and nut.name
                    and _ten_loai(nut.type) & {"Exception", "HoSoDangBan", "TranNguCanh"}):
                continue
            if any(_gan_that_bai(c) for c in nut.body):
                dem += 1
                if not any(_gan_ma(c) for c in nut.body):
                    thieu.append(f"{tep.name}:{nut.lineno}")
    assert dem >= 8 and not thieu, (dem, thieu)


def test_ma_loi_ban_chi_doc_bien_loi_cua_khoi_except_dang_bao_no():
    """`except … as exc` xoá `exc` khi khối kết thúc: gọi `ma_loi_ban(exc)` ngoài khối đó là UnboundLocalError, và lỗi
    thật bị thay bằng câu «cannot access local variable»."""
    sai, dem = [], 0

    def di(nut: ast.AST, ten_loi: frozenset[str], tep: str) -> None:
        nonlocal dem
        if isinstance(nut, ast.ExceptHandler) and nut.name:
            ten_loi = ten_loi | {nut.name}
        if isinstance(nut, (ast.FunctionDef, ast.AsyncFunctionDef, ast.Lambda)):
            ten_loi = frozenset()
        if (isinstance(nut, ast.Call) and isinstance(nut.func, ast.Name) and nut.func.id == "ma_loi_ban"
                and nut.args and isinstance(nut.args[0], ast.Name)):
            dem += 1
            if nut.args[0].id not in ten_loi:
                sai.append(f"{tep}:{nut.lineno}")
        for con in ast.iter_child_nodes(nut):
            di(con, ten_loi, tep)

    for tep in sorted(SRC.glob("*.py")):
        di(ast.parse(tep.read_text(encoding="utf-8")), frozenset(), tep.name)
    assert dem >= 10 and not sai, (dem, sai)


def test_ma_loi_ban_la_hang_cua_browser_pool():
    assert browser_pool.MA_LOI_BAN == "dang_ban"
