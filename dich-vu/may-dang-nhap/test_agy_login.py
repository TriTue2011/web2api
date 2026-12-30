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


def test_khong_noi_duoc_agy_thi_gemini_van_thanh_cong_kem_ly_do(monkeypatch, moi):
    monkeypatch.setattr(agy_login, "HAN_NOI_NGAY_S", 0.5)
    s = _gemini_noi(monkeypatch, _Trang(CB_DUNG.replace("ST123", "KHAC")))
    assert s.state == "success" and not s.lien_ket_callback and "không xong kịp" in s.lien_ket_loi


def test_gemini_chua_dang_nhap_duoc_thi_khong_mo_trang_cap_quyen(monkeypatch, moi):
    s = _gemini_noi(monkeypatch, moi[0], ket_qua_dang_nhap="failed")
    assert s.state == "failed" and not s.lien_ket_callback and not moi[0].routes
