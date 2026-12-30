# test_agy_login.py — đăng nhập TỰ ĐỘNG cho `agy login`: không dán mã bằng tay.
#
# `agy login --no-browser` in một URL OAuth Google rồi chờ «authorization code (hoặc URL callback đầy đủ)».
# Module agy_login mở URL đó trong hồ sơ trình duyệt đã có tài khoản Google, chọn tài khoản/bấm đồng ý (hoặc đăng nhập
# bằng thông tin đã lưu trong kho) và BẮT URL callback https://antigravity.google/oauth-callback?code=…&state=… để trả
# cho người gọi — người gọi đưa nó cho agy. Mọi thứ kiểm bằng trình duyệt GIẢ; chưa chạy với Google thật.
#
# BẢNG ĐO:
#  (1) URL vào: chỉ https://accounts.google.com/o/oauth2/(v2/)auth, không userinfo, phải có state → khác thì từ chối
#  (2) callback có state KHỚP → success + callback_url; state lệch / host lạ / không có code → bị bỏ qua, KHÔNG success
#  (3) tài khoản đã có phiên: chọn tài khoản + đồng ý → success, KHÔNG gọi đăng nhập mật khẩu
#  (4) không chọn được tài khoản (cần mật khẩu) → gọi do_google_login_steps đúng một lần rồi đồng ý → success
#  (5) gặp thử thách xác minh → need_captcha (chờ người), không tự bấm
#  (6) quá hạn mà chưa có callback → failed; lỗi không chứa mã `code`
#  (7) yêu cầu callback bị HUỶ (không để trang antigravity.google tiêu mã dùng-một-lần)
from __future__ import annotations

import asyncio
import re

import pytest

import _gia_goi  # noqa: F401
from src import agy_login

AUTH = (
    "https://accounts.google.com/o/oauth2/auth?access_type=offline&client_id=abc&code_challenge=xyz"
    "&code_challenge_method=S256&prompt=consent&redirect_uri=https%3A%2F%2Fantigravity.google%2Foauth-callback"
    "&response_type=code&scope=https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fflexible-api&state=ST123"
)
CB_DUNG = "https://antigravity.google/oauth-callback?code=4%2F0AbCdE&state=ST123"


def _chay(coro):
    return asyncio.run(coro)


# ── (1) kiểm URL vào ──────────────────────────────────────────────

def test_kiem_auth_url_chi_nhan_oauth_google_va_tra_state():
    assert agy_login.kiem_auth_url(AUTH) == "ST123"
    for xau in [
        AUTH.replace("https://", "http://"),
        AUTH.replace("accounts.google.com", "accounts.google.com.evil.example"),
        AUTH.replace("https://", "https://user:pw@"),
        AUTH.replace("/o/oauth2/auth", "/signin/v2/identifier"),
        AUTH.replace("&state=ST123", ""),
        AUTH.replace("antigravity.google%2F", "antigravity.google.evil.example%2F"),
        AUTH + "&redirect_uri=https%3A%2F%2Fevil.example%2F",
        "javascript:alert(1)",
        "",
    ]:
        assert agy_login.kiem_auth_url(xau) is None, xau


# ── (2) nhận diện callback ────────────────────────────────────────

def test_la_callback_phai_khop_host_duong_dan_code_va_state():
    la = agy_login.la_callback
    assert la(CB_DUNG, "ST123")
    assert not la(CB_DUNG, "KHAC")
    assert not la(CB_DUNG.replace("antigravity.google", "antigravity.google.evil.example"), "ST123")
    assert not la(CB_DUNG.replace("/oauth-callback", "/khac"), "ST123")
    assert not la("https://antigravity.google/oauth-callback?state=ST123", "ST123")
    assert not la(CB_DUNG.replace("https://", "http://"), "ST123")


# ── trình duyệt giả ───────────────────────────────────────────────

class _Req:
    def __init__(self, url):
        self.url = url


class _Route:
    def __init__(self, url):
        self.request = _Req(url)
        self.da_huy = False

    async def abort(self):
        self.da_huy = True


class _Trang:
    """Trang giả: goto → accounts.google.com; `phat_callback` mô phỏng Google chuyển hướng tới callback."""

    def __init__(self, callback_url=CB_DUNG):
        self.url = ""
        self.handler = None
        self.routes = []
        self.callback_url = callback_url

    async def route(self, mau, handler):
        self.handler = handler

    async def goto(self, url, **kw):
        self.url = "https://accounts.google.com/o/oauth2/auth?x=1"

    async def bring_to_front(self):
        pass

    async def phat_callback(self):
        r = _Route(self.callback_url)
        self.routes.append(r)
        await self.handler(r)


class _Ctx:
    def __init__(self, trang):
        self.pages = [trang]


class _Pool:
    def __init__(self, trang):
        self.ctx = _Ctx(trang)
        self.dang = []

    async def get(self, **kw):
        return self.ctx

    def dau_dang_nhap(self, p):
        self.dang.append(("bat", p))

    def xong_dang_nhap(self, p):
        self.dang.append(("xong", p))

    async def close_profile(self, p, **kw):
        pass


@pytest.fixture
def moi(monkeypatch):
    """Dựng môi trường giả; trả (trang, nhat_ky_goi)."""
    trang = _Trang()
    nhat_ky = []
    monkeypatch.setattr(agy_login, "pool", _Pool(trang))
    monkeypatch.setattr(agy_login, "HAN_CHO_S", 3.0)

    async def thu_thach(page):
        return False

    monkeypatch.setattr(agy_login, "_co_thu_thach", thu_thach)
    return trang, nhat_ky


async def _doi(session, task_timeout=10):
    t = agy_login._tasks[session.profile]
    await asyncio.wait_for(t, task_timeout)


# ── (3) SSO: chọn tài khoản + đồng ý ──────────────────────────────

def test_da_co_phien_chon_tai_khoan_va_dong_y_thi_thanh_cong_khong_nhap_mat_khau(monkeypatch, moi):
    trang, nk = moi

    async def chon(page, email):
        nk.append(("chon", email))
        return True

    async def dong_y(page, timeout=8.0):
        nk.append("dong_y")
        await trang.phat_callback()
        return True

    async def mat_khau(*a, **k):
        nk.append("mat_khau")
        return True

    monkeypatch.setattr(agy_login, "_pick_google_account", chon)
    monkeypatch.setattr(agy_login, "click_google_oauth_consent", dong_y)
    monkeypatch.setattr(agy_login, "do_google_login_steps", mat_khau)

    async def chay():
        s = await agy_login.start_agy_login("agy-t1", "a@example.com", "mk", AUTH)
        await _doi(s)
        return s

    s = _chay(chay())
    assert s.state == "success", (s.state, s.error)
    assert s.callback_url == CB_DUNG
    assert ("chon", "a@example.com") in nk and "mat_khau" not in nk
    assert trang.routes[0].da_huy, "yêu cầu callback phải bị huỷ để mã dùng-một-lần không bị trang tiêu mất"
    d = s.to_dict()
    assert d["callback_url"] == CB_DUNG
    assert ("bat", "agy-t1") in agy_login.pool.dang and ("xong", "agy-t1") in agy_login.pool.dang


def test_trang_cap_quyen_cuoi_thi_bam_dong_y_chu_khong_chon_lai_tai_khoan(monkeypatch, moi):
    trang, nk = moi

    class Nut:
        first = property(lambda self: self)

        async def is_visible(self):
            return True

        async def click(self, **kw):
            nk.append("cap_quyen")
            await trang.phat_callback()

    def tim(chon):
        assert chon == "#submit_approve_access button"
        return Nut()

    async def khong_duoc_goi(*a, **kw):
        raise AssertionError("trang cấp quyền không phải trang chọn tài khoản")

    trang.locator = tim
    monkeypatch.setattr(agy_login, "_pick_google_account", khong_duoc_goi)
    monkeypatch.setattr(agy_login, "click_google_oauth_consent", khong_duoc_goi)
    assert _chay(agy_login.noi_ngay("p1", "a@example.com", "mk", AUTH)) == CB_DUNG
    assert nk.count("cap_quyen") == 1


def test_callback_sai_state_khong_tinh_la_thanh_cong(monkeypatch, moi):
    trang, nk = moi
    trang.callback_url = CB_DUNG.replace("ST123", "GIAMAO")

    async def chon(page, email):
        return True

    async def dong_y(page, timeout=8.0):
        await trang.phat_callback()
        return True

    monkeypatch.setattr(agy_login, "_pick_google_account", chon)
    monkeypatch.setattr(agy_login, "click_google_oauth_consent", dong_y)

    async def chay():
        s = await agy_login.start_agy_login("agy-t2", "a@example.com", "mk", AUTH)
        await _doi(s)
        return s

    s = _chay(chay())
    assert s.state == "failed"
    assert not s.callback_url
    assert "GIAMAO" not in (s.error or "") and "code=" not in (s.error or "")


# ── Codex: cấp quyền và bắt địa chỉ quay về ──────────────────────

_CODEX_AUTH = (
    "https://auth.openai.com/oauth/authorize?state=luot-gia"
    "&redirect_uri=http%3A%2F%2Flocalhost%3A1455%2Fauth%2Fcallback"
)
_CODEX_CB = "http://localhost:1455/auth/callback?state=luot-gia&code=ma-gia"


class _TrangCodex:
    def __init__(self):
        self.url = "https://auth.openai.com/sign-in-with-chatgpt/codex/consent"
        self.chu = "dich@example.invalid"
        self.yeu_cau = []
        self.bam = 0
        self.thu_thach = False
        self.dong = 0
        self.giay = 0

    def on(self, ten, ham):
        assert ten == "request"
        self.ham = ham

    def remove_listener(self, ten, ham):
        assert ten == "request" and ham is self.ham
        self.ham = None

    async def goto(self, url, **kw):
        for dia_chi in self.yeu_cau:
            self.ham(_Req(dia_chi))

    async def content(self):
        return self.chu

    def locator(self, chon):
        trang = self

        class Nut:
            first = last = property(lambda self: self)

            async def count(self):
                return int('button:has-text("Tiếp tục")' in chon)

            async def inner_text(self, **kw):
                return trang.chu if chon == "body" else "Tiếp tục"

            async def click(self, **kw):
                trang.bam += 1
                trang.ham(_Req(_CODEX_CB))

        return Nut()


@pytest.fixture
def codex_gia(monkeypatch):
    from types import SimpleNamespace
    from src import codex_google_onboard as c
    from src.solvers import turnstile

    trang = _TrangCodex()
    p = _Pool(trang)

    async def dong(profile, **kw):
        trang.dong += 1

    async def ngu(giay):
        trang.giay += giay

    async def thu_thach(page):
        return page.thu_thach

    p.close_profile = dong
    monkeypatch.setattr(c, "pool", p)
    # Cổng chờ điều khiển được cho tác vụ nền chờ người: giữ coroutine
    # lại thay vì để nó chạy hết 900 nhịp trong cùng vòng lặp giả, để
    # test kiểm trạng thái ngay khi API trả rồi mới cho nó chạy tiếp.
    trang.tac_vu_cho = []

    def tao_tac_vu(coro):
        trang.tac_vu_cho.append(coro)
        return coro

    monkeypatch.setattr(c, "_tao_tac_vu", tao_tac_vu)
    monkeypatch.setattr(c, "asyncio", SimpleNamespace(sleep=ngu))
    monkeypatch.setattr(c, "time", SimpleNamespace(time=lambda: trang.giay))
    monkeypatch.setattr(turnstile, "is_challenge_showing", thu_thach)

    def chay():
        req = c.CodexGoogleOnboardReq(
            profile="ho-so-gia", auth_url=_CODEX_AUTH,
            email="dich@example.invalid", headless=False,
        )
        return _chay(c.run_codex_google_onboard(req))

    return trang, chay, p


@pytest.mark.parametrize("sai", [
    _CODEX_CB.replace("localhost", "localhost.example.invalid"),
    _CODEX_CB.replace("1455", "1456"),
    _CODEX_CB.replace("/auth/callback", "/khac"),
    _CODEX_CB.replace("http://", "https://"),
    _CODEX_CB.replace("luot-gia", "luot-khac"),
    _CODEX_CB.replace("state=luot-gia&", ""),
    _CODEX_CB + "&state=luot-khac",
    _CODEX_CB + "&code=ma-khac",
    "https://example.invalid/?next=localhost&code=ma-gia",
])
def test_codex_bo_qua_callback_sai_va_nhan_dung_luot(codex_gia, sai):
    trang, chay, _ = codex_gia
    trang.yeu_cau = [sai, _CODEX_CB]
    assert chay() == {"state": "success", "redirect_url": _CODEX_CB}


def test_codex_url_ipv6_sai_khong_mo_trinh_duyet(codex_gia, monkeypatch):
    from src import codex_google_onboard as c

    _, _, p = codex_gia

    async def cam_mo(**kw):
        pytest.fail("URL sai không được mở trình duyệt")

    monkeypatch.setattr(p, "get", cam_mo)
    req = c.CodexGoogleOnboardReq(
        profile="ho-so-gia",
        auth_url=_CODEX_AUTH.replace("auth.openai.com", "[sai"),
    )
    assert _chay(c.run_codex_google_onboard(req)) == {
        "state": "failed", "error": "URL OAuth không hợp lệ",
    }


def test_codex_callback_tu_choi_thi_dung_ngay(codex_gia):
    trang, chay, _ = codex_gia
    trang.yeu_cau = [
        _CODEX_CB.replace("code=ma-gia", "error=access_denied&error_description=noi-dung-rieng")
    ]
    kq = chay()
    assert kq["state"] == "failed" and "từ chối" in kq["error"]
    assert "noi-dung-rieng" not in repr(kq)
    assert trang.giay < 5 and not trang.bam


@pytest.mark.parametrize("chu", [
    "khac@example.invalid",
    "phu-dich@example.invalid",
    "Không hiện tài khoản",
    "dich@example.invalid\nkhac@example.invalid",
])
def test_codex_khong_cap_quyen_khi_chua_xac_nhan_dung_tai_khoan(codex_gia, chu):
    trang, chay, _ = codex_gia
    trang.chu = chu
    kq = chay()
    assert kq["state"] == "failed" and "tài khoản" in kq["error"]
    assert not trang.bam


def test_codex_trang_chi_co_huy_khong_phai_man_cap_quyen(codex_gia):
    trang, chay, _ = codex_gia
    trang.url = "https://auth.openai.com/workspace"
    trang.chu = "Chọn không gian làm việc\nHủy\nTiếp tục"
    assert chay() == {"state": "success", "redirect_url": _CODEX_CB}
    assert trang.bam == 1


def test_codex_khong_yeu_cau_email_van_cap_quyen(codex_gia):
    from src import codex_google_onboard as c

    trang, _, _ = codex_gia
    trang.chu = "Codex\nHủy\nTiếp tục"
    req = c.CodexGoogleOnboardReq(profile="ho-so-gia", auth_url=_CODEX_AUTH)
    assert _chay(c.run_codex_google_onboard(req)) == {"state": "success", "redirect_url": _CODEX_CB}
    assert trang.bam == 1


def test_codex_cho_email_hien_tre_mot_vong(codex_gia, monkeypatch):
    trang, chay, _ = codex_gia
    email = trang.chu
    trang.chu = "Codex\nHủy\nTiếp tục"
    so_vong = 0

    async def noi_dung():
        nonlocal so_vong
        so_vong += 1
        if so_vong == 2:
            trang.chu = email
        return trang.chu

    monkeypatch.setattr(trang, "content", noi_dung)
    assert chay() == {"state": "success", "redirect_url": _CODEX_CB}
    assert so_vong == 2 and trang.bam == 1


def test_codex_dung_tai_khoan_thi_cap_quyen_va_khong_ghi_noi_dung_rieng(codex_gia, caplog):
    trang, chay, _ = codex_gia
    trang.url += "?state=tham-so-rieng#phan-rieng"
    trang.chu = "Nội dung riêng\nDICH@example.invalid"
    with caplog.at_level("INFO", logger="src.codex_google_onboard"):
        assert chay() == {"state": "success", "redirect_url": _CODEX_CB}
    assert trang.bam == 1
    assert "auth.openai.com/sign-in-with-chatgpt/codex/consent" in caplog.text
    for rieng in ("Nội dung riêng", "@example.invalid", "tham-so-rieng", "phan-rieng", "ma-gia"):
        assert rieng not in caplog.text


def test_codex_danh_dau_ho_so_trong_suot_luot(codex_gia, monkeypatch):
    trang, chay, p = codex_gia
    dau = []
    goto = trang.goto

    async def mo(*a, **kw):
        dau.extend(p.dang)
        await goto(*a, **kw)

    monkeypatch.setattr(trang, "goto", mo)
    trang.yeu_cau = [_CODEX_CB]
    assert chay()["state"] == "success"
    assert dau == [("bat", "ho-so-gia")]
    assert p.dang == [("bat", "ho-so-gia"), ("xong", "ho-so-gia")]
    assert trang.dong == 1


@pytest.mark.parametrize("ten_loi", ["HoSoDangBan", "TranNguCanh"])
def test_codex_ho_so_ban_giu_ly_do(codex_gia, monkeypatch, ten_loi):
    from src import browser_pool

    trang, chay, p = codex_gia

    # Dựng ngoại lệ thật theo đúng chữ ký từng lớp: HoSoDangBan nhận
    # (profile, cho_toi_da), TranNguCanh nhận số ngữ cảnh đang mở.
    loi = (browser_pool.HoSoDangBan("ho-so-gia", 5.0)
           if ten_loi == "HoSoDangBan" else browser_pool.TranNguCanh(3))

    async def ban(**kw):
        raise loi

    monkeypatch.setattr(p, "get", ban)
    kq = chay()
    assert kq["state"] == "failed" and str(loi) in kq["error"]
    assert "Thử lại sau" in kq["error"] and not trang.bam
    assert not trang.dong, "lấy hồ sơ thất bại thì không được đóng cửa sổ của lượt khác"
    assert p.dang == [], "lấy hồ sơ thất bại thì không để lại dấu đang đăng nhập"


def test_codex_tran_ngu_canh_khong_bao_ho_so_dang_ban(codex_gia, monkeypatch):
    from src import browser_pool

    _, chay, p = codex_gia

    async def day(**kw):
        raise browser_pool.TranNguCanh(3)

    monkeypatch.setattr(p, "get", day)
    kq = chay()
    assert kq["state"] == "failed"
    assert "giới hạn số ngữ cảnh đang mở" in kq["error"]
    assert "đang dùng trình duyệt của hồ sơ này" not in kq["error"]


# ── (4) cần mật khẩu ──────────────────────────────────────────────

def test_khong_chon_duoc_tai_khoan_thi_dang_nhap_mat_khau_dung_mot_lan(monkeypatch, moi):
    trang, nk = moi

    async def chon(page, email):
        return False

    async def dong_y(page, timeout=8.0):
        if "mat_khau" in nk:
            await trang.phat_callback()
            return True
        return False

    async def mat_khau(session, page, ctx, password, prefer):
        nk.append("mat_khau")
        assert password == "mk-that"
        return True

    monkeypatch.setattr(agy_login, "_pick_google_account", chon)
    monkeypatch.setattr(agy_login, "click_google_oauth_consent", dong_y)
    monkeypatch.setattr(agy_login, "do_google_login_steps", mat_khau)

    async def chay():
        s = await agy_login.start_agy_login("agy-t3", "a@example.com", "mk-that", AUTH)
        await _doi(s)
        return s

    s = _chay(chay())
    assert s.state == "success", (s.state, s.error)
    assert nk.count("mat_khau") == 1


def test_dang_nhap_mat_khau_that_bai_thi_dung_o_trang_thai_do_buoc_do_dat(monkeypatch, moi):
    trang, nk = moi

    async def chon(page, email):
        return False

    async def dong_y(page, timeout=8.0):
        return False

    async def mat_khau(session, page, ctx, password, prefer):
        session.state = "need_human"
        session.message = "Google đòi xác minh"
        return False

    monkeypatch.setattr(agy_login, "_pick_google_account", chon)
    monkeypatch.setattr(agy_login, "click_google_oauth_consent", dong_y)
    monkeypatch.setattr(agy_login, "do_google_login_steps", mat_khau)

    async def chay():
        s = await agy_login.start_agy_login("agy-t4", "a@example.com", "mk", AUTH)
        await _doi(s)
        return s

    s = _chay(chay())
    assert s.state == "need_human", "không được ghi đè trạng thái do_google_login_steps đã đặt"


# ── (5) thử thách ─────────────────────────────────────────────────

def test_gap_thu_thach_thi_dung_cho_nguoi_va_khong_bam(monkeypatch, moi):
    trang, nk = moi

    async def thu_thach(page):
        return True

    async def chon(page, email):
        nk.append("chon")
        return True

    monkeypatch.setattr(agy_login, "_co_thu_thach", thu_thach)
    monkeypatch.setattr(agy_login, "_pick_google_account", chon)

    async def chay():
        s = await agy_login.start_agy_login("agy-t5", "a@example.com", "mk", AUTH)
        await _doi(s)
        return s

    s = _chay(chay())
    assert s.state == "need_captcha"
    assert nk == []


def test_codex_gap_thu_thach_giu_cua_so_cho_nguoi(codex_gia):
    trang, chay, p = codex_gia
    trang.thu_thach = True
    kq = chay()
    assert kq["state"] == "need_captcha" and kq["can_nguoi"]
    assert not trang.dong and not trang.bam
    assert trang.ham is not None, "bộ bắt callback phải còn để thu kết quả sau khi người xử lý"
    assert p.dang == [("bat", "ho-so-gia")], "dấu đang đăng nhập phải giữ trong lúc chờ người"
    # Người xử lý xong, callback của đúng lượt tới: tác vụ nền thu kết
    # quả rồi mới gỡ listener, nhả dấu và đóng cửa sổ đúng một lần.
    trang.ham(_Req(_CODEX_CB))
    _chay(trang.tac_vu_cho.pop())
    assert trang.dong == 1 and trang.ham is None
    assert p.dang == [("bat", "ho-so-gia"), ("xong", "ho-so-gia")]


def test_codex_callback_den_khi_dang_kiem_thu_thach(codex_gia, monkeypatch):
    from src.solvers import turnstile

    trang, chay, _ = codex_gia

    async def thu_thach(page):
        page.ham(_Req(_CODEX_CB))
        return True

    monkeypatch.setattr(turnstile, "is_challenge_showing", thu_thach)
    assert chay() == {"state": "success", "redirect_url": _CODEX_CB}
    assert not trang.tac_vu_cho and trang.dong == 1
    assert trang.ham is None


def test_codex_con_mfa_sau_lan_thu_dau_thi_cho_nguoi(codex_gia):
    trang, chay, p = codex_gia
    trang.url = "https://auth.openai.com/mfa-challenge/passkey"
    kq = chay()
    assert kq["state"] == "need_human" and kq["can_nguoi"]
    assert "MFA" in kq["error"] and trang.giay < 10
    assert not trang.dong
    assert trang.ham is not None, "bộ bắt callback phải còn để thu kết quả sau khi người xác minh"
    assert p.dang == [("bat", "ho-so-gia")], "dấu đang đăng nhập phải giữ trong lúc chờ người"
    # Hết hạn chờ mà không có callback: tác vụ nền vẫn dọn listener,
    # nhả dấu và đóng cửa sổ đúng một lần.
    _chay(trang.tac_vu_cho.pop())
    assert trang.dong == 1 and trang.ham is None
    assert p.dang == [("bat", "ho-so-gia"), ("xong", "ho-so-gia")]


@pytest.mark.parametrize("tu_choi", [False, True])
def test_codex_callback_den_khi_doc_man_mfa_sau_nam_giay(codex_gia, monkeypatch, tu_choi):
    trang, chay, _ = codex_gia
    trang.url = "https://auth.openai.com/mfa-challenge/passkey"
    callback = (_CODEX_CB.replace("code=ma-gia", "error=access_denied")
                if tu_choi else _CODEX_CB)
    bat_dau = []

    async def noi_dung():
        if not bat_dau:
            bat_dau.append(trang.giay)
        if trang.giay - bat_dau[0] >= 5:
            trang.ham(_Req(callback))
        return trang.chu

    monkeypatch.setattr(trang, "content", noi_dung)
    kq = chay()
    if tu_choi:
        assert kq == {"state": "failed", "error": "Yêu cầu cấp quyền OAuth bị từ chối"}
    else:
        assert kq == {"state": "success", "redirect_url": _CODEX_CB}
    assert not trang.tac_vu_cho and trang.dong == 1
    assert trang.ham is None


def test_codex_mfa_chuyen_trang_cham_van_cap_quyen(codex_gia, monkeypatch):
    from src import codex_google_onboard as c

    trang, chay, _ = codex_gia
    cap_quyen = trang.url
    trang.url = "https://auth.openai.com/mfa-challenge/passkey"
    tim = trang.locator
    bam_luc = []

    class Nut:
        first = property(lambda self: self)

        async def count(self):
            return 1

        async def is_visible(self, **kw):
            return True

        async def click(self, **kw):
            bam_luc.append(trang.giay)

    def locator(chon):
        return Nut() if "phương pháp khác" in chon else tim(chon)

    async def ngu(giay):
        trang.giay += giay
        if bam_luc and trang.giay - bam_luc[0] >= 4:
            trang.url = cap_quyen

    monkeypatch.setattr(trang, "locator", locator)
    monkeypatch.setattr(c.asyncio, "sleep", ngu)
    assert chay() == {"state": "success", "redirect_url": _CODEX_CB}
    assert len(bam_luc) == 1 and trang.bam == 1


# ── (6) quá hạn / (1b) URL sai ────────────────────────────────────

def test_qua_han_ma_chua_co_callback_thi_failed(monkeypatch, moi):
    trang, nk = moi
    monkeypatch.setattr(agy_login, "HAN_CHO_S", 1.0)

    async def khong(*a, **k):
        return False

    monkeypatch.setattr(agy_login, "_pick_google_account", khong)
    monkeypatch.setattr(agy_login, "click_google_oauth_consent", khong)
    monkeypatch.setattr(agy_login, "do_google_login_steps", khong)

    async def chay():
        s = await agy_login.start_agy_login("agy-t6", "a@example.com", "mk", AUTH)
        await _doi(s)
        return s

    s = _chay(chay())
    assert s.state == "failed" and not s.callback_url


def test_auth_url_sai_bi_tu_choi_truoc_khi_mo_trinh_duyet(monkeypatch, moi):
    async def chay():
        return await agy_login.start_agy_login("agy-t7", "a@example.com", "mk", "https://evil.example/o/oauth2/auth?state=1")

    with pytest.raises(ValueError):
        _chay(chay())
    assert re.search("agy-t7", str(agy_login._sessions.keys())) is None


# ── nối ngay sau khi đăng nhập Gemini, trong cùng trình duyệt ─────

def _gemini_noi(monkeypatch, trang, ket_qua_dang_nhap="success"):
    from src import gemini_web_login as g

    p = _Pool(trang)
    monkeypatch.setattr(agy_login, "pool", p)
    monkeypatch.setattr(g, "pool", p)

    async def dang_nhap(session, password):
        session.state = ket_qua_dang_nhap

    async def khong(*a, **k):
        return False

    async def dong_y(page, timeout):
        assert g.get_session("hs-gia").state == "running"  # chưa được báo xong khi còn đang nối
        await trang.phat_callback()
        return True

    monkeypatch.setattr(g, "_run_inner", dang_nhap)
    monkeypatch.setattr(agy_login, "_pick_google_account", khong)
    monkeypatch.setattr(agy_login, "click_google_oauth_consent", dong_y)

    async def chay():
        s = await g.start_gemini_web_login("hs-gia", "a@example.com", "mk-gia", lien_ket_url=AUTH)
        await asyncio.wait_for(g._tasks["hs-gia"], 10)
        return s

    return _chay(chay())


def test_dang_nhap_gemini_xong_thi_noi_agy_luon(monkeypatch, moi):
    s = _gemini_noi(monkeypatch, moi[0])
    assert (s.state, s.lien_ket_callback, s.lien_ket_loi) == ("success", CB_DUNG, "")
    # Mã dùng một lần không lọt vào trạng thái mà giao diện hỏi.
    assert "code=" not in repr(s.to_dict())


def _chay_gemini(monkeypatch, *, phien_cu=True, dung=True, phan_hoi=True, san_sang=True):
    from src import gemini_web_login as g
    from src.solvers import turnstile

    trang = _Trang()
    p = _Pool(trang)
    goi = []
    da_bam = False

    async def mo(url, **kw):
        trang.url = "https://gemini.google.com/app"

    async def doi_url(*a, **kw):
        pass

    async def danh_gia(ma, *doi_so):
        if doi_so:
            return dung and doi_so == ("dich@example.invalid",)
        return {"ready": san_sang and (phien_cu or da_bam)}

    async def bam(page):
        nonlocal da_bam
        da_bam = True
        return True

    async def chao(page):
        goi.append("chao")
        return phan_hoi

    async def noi(*a):
        goi.append("noi")

    async def khong(*a, **kw):
        return False

    async def ngu(*a, **kw):
        pass

    async def cookies():
        return [{"name": "SID", "value": "gia", "domain": ".google.com", "expires": -1}]

    trang.goto = mo
    trang.wait_for_url = doi_url
    trang.evaluate = danh_gia
    p.ctx.cookies = cookies
    monkeypatch.setattr(g, "pool", p)
    monkeypatch.setattr(g, "_cho_trang_ve", ngu)
    monkeypatch.setattr(g, "_bam_dang_nhap", bam)
    monkeypatch.setattr(g, "_gemini_send_hello", chao)
    monkeypatch.setattr(g, "_noi_cli", noi)
    monkeypatch.setattr(g, "click_google_oauth_consent", khong)
    monkeypatch.setattr(turnstile, "is_challenge_showing", khong)
    monkeypatch.setattr(g.asyncio, "sleep", ngu)

    async def chay():
        s = await g.start_gemini_web_login(
            "gemini-gia", "dich@example.invalid", "mk-gia", lien_ket_url=AUTH,
        )
        await g._tasks[s.profile]
        return s

    return _chay(chay()), goi


@pytest.mark.parametrize("phien_cu", [True, False])
def test_gemini_sai_tai_khoan_khong_gui_loi_chao(monkeypatch, phien_cu):
    s, goi = _chay_gemini(monkeypatch, phien_cu=phien_cu, dung=False)
    assert s.state == "failed" and s.completed_at and "tài khoản" in s.error
    assert goi == []


def _gemini_nhan_tai_khoan(monkeypatch, nhan, hien_sau):
    from src import gemini_web_login as g
    from src.solvers import turnstile

    trang = _Trang()
    giay = 0
    chao_luc = []

    async def danh_gia(ma, *doi_so):
        co_nut = f'button[aria-label*="{nhan}"]' in ma
        if not doi_so:
            return {"ready": co_nut}
        if not co_nut or giay < hien_sau:
            return None
        return doi_so == ("dich@example.invalid",)

    async def ngu(so_giay):
        nonlocal giay
        giay += so_giay

    async def khong(*a, **kw):
        return False

    async def chao(page):
        chao_luc.append(giay)
        return True

    trang.evaluate = danh_gia
    monkeypatch.setattr(g, "pool", _Pool(trang))
    monkeypatch.setattr(g, "_cho_trang_ve", khong)
    monkeypatch.setattr(g, "_bam_dang_nhap", khong)
    monkeypatch.setattr(g, "_gemini_send_hello", chao)
    monkeypatch.setattr(turnstile, "is_challenge_showing", khong)
    monkeypatch.setattr(g.asyncio, "sleep", ngu)

    async def chay():
        s = await g.start_gemini_web_login("gemini-gia", "dich@example.invalid", "mk-gia")
        await g._tasks[s.profile]
        return s

    return _chay(chay()), chao_luc, giay


@pytest.mark.parametrize("nhan", ["Google Account", "Tài khoản Google"])
def test_gemini_chi_co_button_tai_khoan_van_kich_hoat(monkeypatch, nhan):
    s, chao_luc, _ = _gemini_nhan_tai_khoan(monkeypatch, nhan, 0)
    assert s.state == "success"
    assert chao_luc == [0]


def test_gemini_cho_dia_chi_hien_tre_roi_moi_chao(monkeypatch):
    s, chao_luc, _ = _gemini_nhan_tai_khoan(monkeypatch, "Google Account", 2)
    assert s.state == "success"
    assert chao_luc == [2]


def test_gemini_het_muoi_giay_chua_co_dia_chi_thi_khong_chao(monkeypatch):
    s, chao_luc, giay = _gemini_nhan_tai_khoan(monkeypatch, "Google Account", 11)
    assert s.state == "failed" and "tài khoản" in s.error
    assert giay == 10 and not chao_luc


@pytest.mark.parametrize("phien_cu", [True, False])
def test_gemini_khong_co_phan_hoi_thi_khong_bao_kich_hoat(monkeypatch, phien_cu):
    s, goi = _chay_gemini(monkeypatch, phien_cu=phien_cu, phan_hoi=False)
    assert s.state == "failed" and s.completed_at and "kích hoạt" in s.error
    assert goi == ["chao"]


@pytest.mark.parametrize("phien_cu", [True, False])
def test_gemini_dung_tai_khoan_co_phan_hoi_moi_noi_cli(monkeypatch, phien_cu):
    s, goi = _chay_gemini(monkeypatch, phien_cu=phien_cu)
    assert s.state == "success" and s.completed_at
    assert goi == ["chao", "noi"]


def test_chi_co_cookie_google_khong_bao_gemini_thanh_cong(monkeypatch):
    s, goi = _chay_gemini(monkeypatch, phien_cu=False, san_sang=False)
    assert s.state == "failed" and s.completed_at
    assert "Google" in s.error and "Gemini" in s.error
    assert goi == []


def test_khong_noi_duoc_agy_thi_gemini_van_thanh_cong_kem_ly_do(monkeypatch, moi):
    monkeypatch.setattr(agy_login, "HAN_NOI_NGAY_S", 0.5)
    s = _gemini_noi(monkeypatch, _Trang(CB_DUNG.replace("ST123", "KHAC")))
    assert s.state == "success" and not s.lien_ket_callback and "không xong kịp" in s.lien_ket_loi


def test_gemini_chua_dang_nhap_duoc_thi_khong_mo_trang_cap_quyen(monkeypatch, moi):
    s = _gemini_noi(monkeypatch, moi[0], ket_qua_dang_nhap="failed")
    assert s.state == "failed" and not s.lien_ket_callback and not moi[0].routes
