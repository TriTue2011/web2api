"""Luồng đăng nhập meta.ai chạy trong trình duyệt THẬT, các trang của auth.meta.com dựng giả."""
from __future__ import annotations

import asyncio
import os
import sys
from urllib.parse import unquote

import pytest

if os.path.isdir("/app/src"):
    sys.path.insert(0, "/app")
else:
    pytest.skip("cần trình duyệt trong ảnh may-dang-nhap", allow_module_level=True)

from patchright.async_api import async_playwright  # noqa: E402

from src import meta_ai_login as mt  # noqa: E402

XONG = "https://www.meta.ai/xong"


def _o(loai: str, den: str) -> str:
    return f"<form onsubmit=\"event.preventDefault();location.href='{den}?v='+this.x.value\"><input name=x {loai}><button>Tiếp</button></form>"


TRANG = {
    "/": "<button onclick=\"location.href='/email'\">Tiếp tục bằng Facebook</button><button onclick=\"location.href='/email'\">Dùng email hoặc số di động</button>",
    "/email": _o('type=email autocomplete="username"', "/mk"),
    "/mk": _o("type=password", "/ma"),
    "/ma": _o('autocomplete="one-time-code"', XONG),
}


async def _chay(trang: dict, **kw):
    di: list[str] = []

    async def tra(route):
        u = route.request.url
        if "auth.meta.com" in u:
            di.append(u.split("auth.meta.com", 1)[1])
            return await route.fulfill(status=200, content_type="text/html; charset=utf-8", body=trang[di[-1].split("?")[0]])
        if u.startswith(XONG):
            di.append("xong?" + u.split("?", 1)[1])
            return await route.fulfill(status=200, headers={"set-cookie": "ecto_1_sess=phien-gia; Path=/; Secure"}, body="ok")
        if u.endswith("/api/oidc/start"):
            return await route.fulfill(status=200, content_type="text/html", body="<script>location.href='https://auth.meta.com/'</script>")
        await route.fulfill(status=200, content_type="text/html", body="chưa đăng nhập")

    s = mt.MuseWebLoginSession(profile="meta-gia", email="chu@example.com", state="running", message="", **kw)
    async with async_playwright() as p:
        b = await p.chromium.launch(executable_path="/usr/bin/chromium", args=["--no-sandbox"])
        try:
            ctx = await b.new_context()
            await ctx.route("**/*", tra)
            return await mt._dang_nhap(s, ctx, await ctx.new_page(), "mat-khau-gia"), s, di
        finally:
            await b.close()


def test_di_het_cac_buoc_roi_nhan_phien():
    ok, _, di = asyncio.run(_chay(TRANG, totp_secret="JBSWY3DPEHPK3PXP"))
    assert ok and unquote(di[2]) == "/mk?v=chu@example.com"
    assert di[3] == "/ma?v=mat-khau-gia" and di[4].removeprefix("xong?v=").isdigit()


def test_gui_ma_ve_email_thay_vi_hoi_mat_khau(monkeypatch):
    async def ma(session, ctx):
        return "445566"

    monkeypatch.setattr(mt, "_cho_ma_nguoi_nhap", ma)
    ok, _, di = asyncio.run(_chay({**TRANG, "/mk": _o("type=text aria-label=Mã", XONG)}))
    assert ok and di[-1] == "xong?v=445566"


@pytest.mark.parametrize("nhan", ["Mã gửi về email", "Mã xác minh"])
def test_o_ma_mot_lan_khong_mac_dinh_la_totp(monkeypatch, nhan):
    async def ma(session, ctx):
        return "445566"

    monkeypatch.setattr(mt, "_cho_ma_nguoi_nhap", ma)
    trang_ma = _o(f'autocomplete="one-time-code" aria-label="{nhan}"', XONG)
    ok, _, di = asyncio.run(_chay(
        {**TRANG, "/ma": trang_ma}, totp_secret="JBSWY3DPEHPK3PXP"))
    assert ok and di[-1] == "xong?v=445566"


def test_buoc_la_thi_giu_trang_cho_nguoi(monkeypatch):
    monkeypatch.setattr(mt, "_CHO_NGUOI_GIAY", 1.0)
    goc = mt._cho
    monkeypatch.setattr(mt, "_cho", lambda ctx, page, khac="": goc(ctx, page, khac, 3.0))
    ok, s, _ = asyncio.run(_chay({**TRANG, "/mk": "<h1>Tạo tài khoản mới</h1>"}))
    assert not ok and s.state == "need_manual" and "màn hình trình duyệt" in s.message


def test_dang_nhap_thu_cong_khong_mo_khi_novnc_da_dung(monkeypatch):
    from unittest.mock import AsyncMock
    from fastapi import HTTPException
    from src import main, workspaces

    monkeypatch.setattr(workspaces, "kiem_url_cong_khai", lambda url: url)
    monkeypatch.setattr(main.novnc_bat_tat, "trang_thai",
                        lambda *a, **kw: {"bat": True, "dang_chay": False})
    mo = AsyncMock()
    monkeypatch.setattr(main.pool, "get", mo)
    req = main.ManualLoginReq(url="https://kiem-thu.invalid/")
    with pytest.raises(HTTPException) as loi:
        asyncio.run(main.api_manual_login(req, None))
    assert loi.value.status_code == 503
    mo.assert_not_awaited()


def test_multi_onboard_khong_ghi_de_luot_dang_chay(monkeypatch):
    from fastapi import HTTPException
    from src import main

    async def chay():
        da_vao = asyncio.Event()
        cho_xong = asyncio.Event()
        viec = []

        async def chay_nen(req):
            viec.append(asyncio.current_task())
            state = main._MULTI_STATES[req.profile]
            state["stage"] = "chatgpt"
            state["results"]["flow"] = {"state": "chua_xac_minh"}
            da_vao.set()
            await cho_xong.wait()
            state["stage"] = "done"
            state["completed_at"] = main.time.time()

        monkeypatch.setattr(main, "_MULTI_STATES", {})
        monkeypatch.setattr(main, "_run_multi", chay_nen)
        monkeypatch.setattr(main, "get_login_session", lambda ten: None)
        req = main.MultiOnboardReq(email="tai-khoan-gia", password="mat-khau-gia")
        await main.api_multi_onboard(req, None)
        await asyncio.wait_for(da_vao.wait(), timeout=1)
        try:
            with pytest.raises(HTTPException) as loi:
                await main.api_multi_onboard(req, None)
            assert loi.value.status_code == 409
            tt = await main.api_multi_onboard_status(req.profile)
            assert tt["stage"] == "chatgpt"
            assert tt["results"] == {"flow": {"state": "chua_xac_minh"}}
            assert len(viec) == 1
        finally:
            cho_xong.set()
            await asyncio.gather(*viec)

        da_vao.clear()
        await main.api_multi_onboard(req, None)
        await asyncio.wait_for(da_vao.wait(), timeout=1)
        await asyncio.gather(*viec)
        assert len(viec) == 2

    asyncio.run(chay())


def test_multi_onboard_khong_giu_ket_qua_het_han(monkeypatch):
    from src import main

    async def chay():
        cu = {"stage": "done", "results": {"chatgpt": {"token": "phien-gia"}},
              "completed_at": main.time.time() - 3601}
        dang_chay = {"stage": "chatgpt", "results": {}, "completed_at": None}
        monkeypatch.setattr(main, "_MULTI_STATES", {"cu": cu, "dang-chay": dang_chay})
        monkeypatch.setattr(main, "get_login_session", lambda ten: None)

        assert (await main.api_multi_onboard_status("chua-co"))["stage"] == "idle"
        assert (await main.api_multi_onboard_status("cu"))["results"] == {}
        assert set(main._MULTI_STATES) == {"dang-chay"}
        assert cu["results"] == {}

    asyncio.run(chay())


@pytest.mark.parametrize("that_bai", [False, True])
def test_multi_onboard_tu_don_dung_luot_khi_khong_con_yeu_cau(monkeypatch, that_bai):
    from types import SimpleNamespace
    from unittest.mock import AsyncMock
    from src import main

    async def chay():
        phien = SimpleNamespace(state="failed" if that_bai else "success",
                                error="loi-gia", message="", tap_number=None)
        monkeypatch.setattr(main, "_MULTI_STATES", {})
        monkeypatch.setattr(main, "resolve_account", lambda *a: {})
        monkeypatch.setattr(main, "start_auto_login", AsyncMock(return_value=phien))
        monkeypatch.setattr(main, "get_login_session", lambda ten: phien)
        monkeypatch.setattr(main, "start_chatgpt_onboard", AsyncMock())
        monkeypatch.setattr(main, "get_chatgpt_session", lambda ten: SimpleNamespace(
            state="success", access_token="phien-gia"))
        ngu = asyncio.sleep
        monkeypatch.setattr(main.asyncio, "sleep", AsyncMock())
        vong = asyncio.get_running_loop()
        hen = []

        def hen_don(giay, ham, *args):
            assert giay == 3600
            hen.append((ham, args))

        monkeypatch.setattr(vong, "call_later", hen_don)
        req = main.MultiOnboardReq(email="tai-khoan-gia", password="", services=["chatgpt"])
        for _ in range(2):
            await main.api_multi_onboard(req, None)
            await ngu(0)
            tt = await main.api_multi_onboard_status(req.profile)
            assert tt["stage"] == ("failed" if that_bai else "done")
        assert len(hen) == 2
        ham, args = hen[0]
        ham(*args)
        moi = main._MULTI_STATES[req.profile]
        assert moi["stage"] == tt["stage"]
        if not that_bai:
            assert moi["results"]["chatgpt"]["token"] == "phien-gia"
        ham, args = hen[1]
        ham(*args)
        assert req.profile not in main._MULTI_STATES
        assert moi["results"] == {}

    asyncio.run(chay())


def test_multi_onboard_dung_email_tu_kho_va_khong_bao_flow_thanh_cong(monkeypatch):
    from types import SimpleNamespace
    from unittest.mock import AsyncMock
    from src import main

    async def chay():
        email = "tai-khoan-gia"
        phien = SimpleNamespace(state="success", message="", error=None, tap_number=None)
        monkeypatch.setattr(main, "_MULTI_STATES", {})
        monkeypatch.setattr(main, "resolve_account", lambda *a: {
            "email": email, "password": "mat-khau-gia"})
        monkeypatch.setattr(main, "start_auto_login", AsyncMock(return_value=phien))
        monkeypatch.setattr(main, "get_login_session", lambda ten: phien)
        for ten in ("chatgpt", "claude_web", "gemini_web"):
            mo = "start_chatgpt_onboard" if ten == "chatgpt" else f"start_{ten}_login"
            monkeypatch.setattr(main, mo, AsyncMock(return_value=phien))
            monkeypatch.setattr(main, f"get_{ten}_session", lambda ten: phien)

        ngu = asyncio.sleep
        monkeypatch.setattr(main.asyncio, "sleep", lambda giay: ngu(0))
        req = main.MultiOnboardReq(
            email="", password="", services=["flow", "chatgpt", "claude", "gemini_web"])
        await main.api_multi_onboard(req, None)
        for _ in range(20):
            await ngu(0)
            tt = await main.api_multi_onboard_status(req.profile)
            if tt["stage"] == "done":
                break
        assert tt["stage"] == "done"
        assert tt["results"]["flow"]["state"] == "chua_xac_minh"
        for ten in ("chatgpt", "claude", "gemini_web"):
            assert tt["results"][ten]["state"] == "success"
            assert tt["results"][ten]["email"] == email

    asyncio.run(chay())


def test_flow_json_chi_tra_truong_cong_khai(monkeypatch):
    from unittest.mock import AsyncMock
    from src import main

    tao = AsyncMock(return_value={
        "images": [{"id": "anh-gia", "url": "https://kiem-thu.invalid/anh",
                    "cookies": ["cookie-gia"], "noi_bo": "du-lieu-rieng"}],
        "elapsed_ms": 42,
        "cookies": ["cookie-gia"],
        "access_token": "khoa-gia",
        "noi_bo": "du-lieu-rieng",
    })
    monkeypatch.setattr(main, "flow_generate_image", tao)
    monkeypatch.setattr(main.pool, "close_profile", AsyncMock())
    req = main.FlowImageReq(project_id="du-an-gia", prompt="hình tròn")
    assert asyncio.run(main.api_flow_generate(req)) == {
        "images": [{"id": "anh-gia", "url": "https://kiem-thu.invalid/anh"}],
        "elapsed_ms": 42,
    }


def test_flow_thanh_cong_mot_phan_khong_ghi_noi_dung_loi(monkeypatch, caplog):
    from unittest.mock import AsyncMock
    from src import main

    tao = AsyncMock(side_effect=[
        {"images": [{"id": "anh-gia"}]},
        TimeoutError("noi-dung-rieng-gia"),
    ])
    monkeypatch.setattr(main, "flow_generate_image", tao)
    monkeypatch.setattr(main.pool, "close_profile", AsyncMock())
    req = main.FlowImageReq(project_id="du-an-gia", prompt="hình tròn", count=2)
    kq = asyncio.run(main.api_flow_generate(req))
    assert kq["partial"] and kq["requested"] == 2
    assert kq["succeeded"] == 1 and kq["failed"] == 1
    assert kq["errors"] == ["TimeoutError"]
    assert "noi-dung-rieng-gia" not in caplog.text
    assert "noi-dung-rieng-gia" not in str(kq)


def test_kiem_tra_du_an_flow_gioi_han_ca_buoc_mo_va_rpc(monkeypatch):
    from contextlib import asynccontextmanager
    from types import SimpleNamespace
    from unittest.mock import AsyncMock
    from fastapi import HTTPException
    from src import main

    async def chay():
        trang = SimpleNamespace(evaluate=AsyncMock(return_value=True))
        cho = asyncio.wait_for
        han = []

        @asynccontextmanager
        async def mo(**kw):
            yield trang

        async def gioi_han(viec, timeout):
            han.append(timeout)
            return await cho(viec, timeout=0.05)

        async def tre(*a):
            await asyncio.Event().wait()

        monkeypatch.setattr(main.pool, "page", mo)
        monkeypatch.setattr(main.pool, "close_profile", AsyncMock())
        monkeypatch.setattr(main.asyncio, "wait_for", gioi_han)
        req = main.FlowProjectCheckReq(project_id="du-an-gia", timeout=15)
        for cham_o_rpc in (False, True):
            monkeypatch.setattr(main, "flow_open_project", AsyncMock() if cham_o_rpc else tre)
            trang.evaluate = tre if cham_o_rpc else AsyncMock(return_value=True)
            with pytest.raises(HTTPException) as loi:
                await cho(main.api_flow_check_project(req), timeout=1)
            assert loi.value.status_code == 504
        assert han == [15, 15]

    asyncio.run(chay())


def test_doc_phien_khi_dang_dang_nhap_lai_thi_rong(monkeypatch):
    async def chay():
        async def doc_cookie(profile, nha):
            return [{"name": "ecto_1_sess", "value": "phien-gia"}]

        monkeypatch.setattr(mt.pool, "read_cookies", doc_cookie)
        mt._khoa["meta-gia"] = "khoa-gia"
        viec = asyncio.create_task(asyncio.sleep(60))
        mt._tasks["meta-gia"] = viec
        try:
            assert await mt.doc_phien("meta-gia") == {}
        finally:
            viec.cancel()
            mt._tasks.pop("meta-gia", None)
            mt._khoa.pop("meta-gia", None)

    asyncio.run(chay())


def test_doc_phien_sau_khi_dang_nhap_lai_loi_o_trang_dau(monkeypatch):
    from contextlib import asynccontextmanager
    from types import SimpleNamespace
    from unittest.mock import AsyncMock

    async def chay():
        ho_so = "meta-gia-loi-trang-dau"
        trang = SimpleNamespace(goto=AsyncMock(side_effect=TimeoutError()))
        ctx = SimpleNamespace(pages=[trang])
        cookie_cu = [{"name": mt._PHIEN, "value": "phien-gia-cu"}]

        @asynccontextmanager
        async def mo_trang(**kw):
            yield trang

        monkeypatch.setattr(mt, "_sessions", {})
        monkeypatch.setattr(mt, "_tasks", {})
        monkeypatch.setattr(mt, "_khoa", {})
        monkeypatch.setattr(mt.pool, "get", AsyncMock(return_value=ctx))
        monkeypatch.setattr(mt.pool, "close_profile", AsyncMock())
        monkeypatch.setattr(mt.pool, "read_cookies", AsyncMock(return_value=cookie_cu))
        monkeypatch.setattr(mt.pool, "page", mo_trang)
        doc_khoa = AsyncMock(return_value="khoa-gia-cu")
        monkeypatch.setattr(mt, "_doc_khoa", doc_khoa)

        s = await mt.start_meta_ai_login(ho_so, "tai-khoan-gia-moi", "mat-khau-gia")
        await mt._tasks[ho_so]
        assert s.state == "failed"
        trang.goto.assert_awaited_once()
        assert await mt.doc_phien(ho_so) == {}
        from fastapi import HTTPException
        from src import main
        with pytest.raises(HTTPException) as loi:
            await main.api_meta_ai_session(ho_so)
        assert loi.value.status_code == 404
        doc_khoa.assert_not_awaited()

    asyncio.run(chay())


@pytest.mark.parametrize("trang_thai, da_thu, hong, ket_qua", [
    ("success", True, False, "da_luu"),
    ("success", True, True, "that_bai"),
    ("success", False, False, "chua_xac_thuc"),
    ("failed", True, False, "cho_xac_nhan"),
])
def test_luu_tai_khoan_ngay_khi_cong_bo_ket_qua(monkeypatch, trang_thai, da_thu, hong, ket_qua):
    from src import auto_login, main

    da_luu = []

    def luu(*a):
        if hong:
            raise OSError()
        da_luu.append(a)

    s = auto_login.LoginSession(profile="meta-gia", email="tai-khoan-gia", state="starting")

    async def mo(**kw):
        return s

    monkeypatch.setattr(main, "save_account", luu)
    monkeypatch.setattr(main, "start_auto_login", mo)
    monkeypatch.setitem(auto_login._sessions, "meta-gia", s)

    async def chay():
        req = main.AutoLoginReq(profile="meta-gia", email="tai-khoan-gia", password="mat-khau-gia")
        assert (await main.api_auto_login(req, None))["luu_tai_khoan"] == "cho_xac_nhan"
        assert not da_luu
        s.da_thu_mat_khau = da_thu
        s.state = trang_thai
        kq = await main.api_auto_login_status("meta-gia")
        assert kq["state"] == trang_thai and kq["luu_tai_khoan"] == ket_qua
        assert ("canh_bao_luu" in kq) == hong
        assert len(da_luu) == (ket_qua == "da_luu")

    asyncio.run(chay())


@pytest.mark.parametrize("mat_khau", ["  mat-khau-gia  ", "   "])
@pytest.mark.parametrize("tu_kho", [False, True])
def test_dang_nhap_giu_nguyen_dau_cach_mat_khau(monkeypatch, mat_khau, tu_kho):
    from unittest.mock import AsyncMock
    from src import auto_login, main

    async def chay():
        s = auto_login.LoginSession(profile="ho-so-gia", email="tai-khoan-gia", state="starting")
        mo = AsyncMock(return_value=s)
        monkeypatch.setattr(main, "start_auto_login", mo)
        monkeypatch.setattr(main, "resolve_account", lambda *a: {
            "email": "tai-khoan-gia", "password": mat_khau if tu_kho else "khac"})
        req = main.AutoLoginReq(profile=s.profile, email=s.email,
                                password="" if tu_kho else mat_khau)
        await main.api_auto_login(req, None)
        assert mo.await_args.kwargs["password"] == mat_khau

    asyncio.run(chay())


@pytest.mark.parametrize("tien_to", ["google-", "chatgpt-", "claude-", "gemini-", "flow-"])
def test_luu_email_co_tien_to_ho_so(monkeypatch, tien_to):
    from unittest.mock import Mock
    from fastapi import HTTPException
    from src import main

    luu = Mock(return_value={"ok": True})
    monkeypatch.setattr(main, "save_account", luu)
    ten = tien_to + "gia"
    email = ten + "@" + "kiem-thu.invalid"
    req = main.SaveAccountReq(email=email, password="mat-khau-gia")
    assert asyncio.run(main.api_accounts_save(req)) == {"ok": True}
    assert luu.call_args.args[0] == email
    with pytest.raises(HTTPException) as loi:
        asyncio.run(main.api_accounts_save(main.SaveAccountReq(
            email=ten, password="mat-khau-gia")))
    assert loi.value.status_code == 400
    luu.assert_called_once()


def test_dang_nhap_phien_chi_co_to_dict_khong_luu_mat_khau(monkeypatch):
    from unittest.mock import AsyncMock, Mock
    from src import main

    class PhienGia:
        def to_dict(self):
            return {"profile": "ho-so-gia", "state": "running"}

    async def chay():
        luu = Mock()
        monkeypatch.setattr(main, "save_account", luu)
        monkeypatch.setattr(main, "resolve_account", lambda *a: {})
        monkeypatch.setattr(main, "start_auto_login", AsyncMock(return_value=PhienGia()))
        req = main.AutoLoginReq(profile="ho-so-gia", email="tai-khoan-gia", password="mat-khau-gia")
        kq = await main.api_auto_login(req, None)
        assert kq["state"] == "running"
        assert kq["luu_tai_khoan"] == "cho_xac_nhan"
        luu.assert_not_called()

    asyncio.run(chay())


def test_theo_doi_onboard_chatgpt_bang_ten_da_gui_va_ten_bam(monkeypatch):
    from src import auto_login, main

    async def chay():
        email = "gia" + "@" + "kiem-thu.invalid"
        ten_cu = "chatgpt-gia"
        ten_bam = main._ho_so_chatgpt(email)
        cac_phien = {}

        async def mo(**kw):
            s = auto_login.LoginSession(profile=kw["profile"], email=kw["email"], state="running")
            cac_phien[s.profile] = s
            return s

        monkeypatch.setattr(main, "start_chatgpt_onboard", mo)
        monkeypatch.setattr(main, "get_chatgpt_session", cac_phien.get)
        monkeypatch.setattr(main, "resolve_account", lambda *a: {})
        monkeypatch.setattr(main, "_TEN_THEO_DOI_CHATGPT", {}, raising=False)

        kq = await main.api_chatgpt_onboard(main.ChatGPTOnboardReq(profile=ten_cu, email=email))
        assert kq["profile"] == ten_bam
        cac_phien[ten_bam].state = "need_code"
        for ten in (ten_cu, ten_bam):
            trang_thai = await main.api_chatgpt_onboard_status(ten)
            assert trang_thai["profile"] == ten_bam
            assert trang_thai["state"] == "need_code"

    asyncio.run(chay())


def test_chatgpt_doi_qua_lai_reuse_session_theo_doi_dung_phien(monkeypatch):
    from src import auto_login, main

    async def chay():
        email = "gia" + "@" + "kiem-thu.invalid"
        ten_cu = "chatgpt-gia"
        ten_bam = main._ho_so_chatgpt(email)
        cac_phien = {}

        async def mo(**kw):
            s = auto_login.LoginSession(
                profile=kw["profile"], email=kw["email"],
                state="need_code" if kw["reuse_session"] else "running")
            cac_phien[s.profile] = s
            return s

        monkeypatch.setattr(main, "start_chatgpt_onboard", mo)
        monkeypatch.setattr(main, "get_chatgpt_session", cac_phien.get)
        monkeypatch.setattr(main, "resolve_account", lambda *a: {})
        monkeypatch.setattr(main, "_TEN_THEO_DOI_CHATGPT", {})

        for dung_lai in (False, True, False, True):
            kq = await main.api_chatgpt_onboard(main.ChatGPTOnboardReq(
                profile=ten_cu, email=email, reuse_session=dung_lai))
            assert kq["profile"] == (ten_cu if dung_lai else ten_bam)
            for ten in (ten_cu, kq["profile"]):
                tt = await main.api_chatgpt_onboard_status(ten)
                assert tt["profile"] == kq["profile"]
                assert tt["state"] == ("need_code" if dung_lai else "running")

        assert (await main.api_chatgpt_onboard_status(ten_bam))["state"] == "running"
        assert (await main.api_chatgpt_onboard_status(ten_cu))["state"] == "need_code"
        cac_phien.pop(ten_cu)
        assert (await main.api_chatgpt_onboard_status(ten_cu))["profile"] == ten_bam

    asyncio.run(chay())


def test_hai_luot_chatgpt_trung_bi_danh_khong_tra_nham_phien(monkeypatch):
    from fastapi import HTTPException
    from src import auto_login, main

    async def chay():
        cac_phien = {}

        async def mo(**kw):
            s = auto_login.LoginSession(profile=kw["profile"], email=kw["email"], state="running")
            cac_phien[s.profile] = s
            return s

        monkeypatch.setattr(main, "start_chatgpt_onboard", mo)
        monkeypatch.setattr(main, "get_chatgpt_session", cac_phien.get)
        monkeypatch.setattr(main, "resolve_account", lambda *a: {})
        monkeypatch.setattr(main, "_TEN_THEO_DOI_CHATGPT", {})
        ten_cu = "chatgpt-gia"
        ten_bam = []
        for mien in ("a.invalid", "b.invalid"):
            email = "gia" + "@" + mien
            kq = await main.api_chatgpt_onboard(main.ChatGPTOnboardReq(profile=ten_cu, email=email))
            assert kq["profile"] == main._ho_so_chatgpt(email)
            ten_bam.append(kq["profile"])
        assert ten_bam[0] != ten_bam[1]
        cac_phien[ten_bam[0]].state = "need_code"
        cac_phien[ten_bam[1]].state = "success"
        with pytest.raises(HTTPException) as loi:
            await main.api_chatgpt_onboard_status(ten_cu)
        assert loi.value.status_code == 409
        for ten, ket_qua in zip(ten_bam, ("need_code", "success")):
            kq = await main.api_chatgpt_onboard_status(ten)
            assert kq["profile"] == ten and kq["state"] == ket_qua

    asyncio.run(chay())


def test_chatgpt_ten_cu_khong_tra_phien_cua_nguoi_dung_chung_ho_so(monkeypatch):
    """B chọn thẳng hồ sơ băm của A: A hỏi bằng tên cũ không được thấy phiên của B."""
    from unittest.mock import AsyncMock
    from fastapi import HTTPException
    from src import auto_login, main

    async def chay():
        cac_phien = {}

        async def mo(**kw):
            s = auto_login.LoginSession(
                profile=kw["profile"], email=kw["email"], state="running")
            cac_phien[s.profile] = s
            return s

        monkeypatch.setattr(main, "start_chatgpt_onboard", AsyncMock(side_effect=mo))
        monkeypatch.setattr(main, "get_chatgpt_session", cac_phien.get)
        monkeypatch.setattr(main, "resolve_account", lambda *a: {})
        monkeypatch.setattr(main, "_TEN_THEO_DOI_CHATGPT", {})
        a, b = "gia" + "@" + "a.invalid", "gia" + "@" + "b.invalid"

        async def mo_bang(ten, email):
            return await main.api_chatgpt_onboard(main.ChatGPTOnboardReq(profile=ten, email=email))

        cua_a = (await mo_bang("chatgpt-gia", a))["profile"]
        assert (await main.api_chatgpt_onboard_status("chatgpt-gia"))["email"] == a
        await mo_bang(cua_a, b)
        with pytest.raises(HTTPException) as loi:
            await main.api_chatgpt_onboard_status("chatgpt-gia")
        assert loi.value.status_code == 409
        # A đăng nhập lại thì tên cũ dùng lại được.
        await mo_bang("chatgpt-gia", a)
        assert (await main.api_chatgpt_onboard_status("chatgpt-gia"))["email"] == a

    asyncio.run(chay())


@pytest.mark.parametrize("cac_luot, luot_trung", [
    ([("a.invalid", False), ("b.invalid", False)], ("a.invalid", True)),
    ([("a.invalid", False)], ("b.invalid", True)),
    ([("a.invalid", True)], ("b.invalid", False)),
])
def test_chatgpt_ten_cu_cua_hai_tai_khoan_thi_bao_trung(monkeypatch, cac_luot, luot_trung):
    from unittest.mock import AsyncMock
    from fastapi import HTTPException
    from src import auto_login, main

    async def chay():
        cac_phien = {}
        ten_cu = "chatgpt-gia"

        async def mo(**kw):
            s = auto_login.LoginSession(
                profile=kw["profile"], email=kw["email"], state="running")
            cac_phien[s.profile] = s
            return s

        khoi_chay = AsyncMock(side_effect=mo)
        monkeypatch.setattr(main, "start_chatgpt_onboard", khoi_chay)
        monkeypatch.setattr(main, "get_chatgpt_session", cac_phien.get)
        monkeypatch.setattr(main, "resolve_account", lambda *a: {})
        monkeypatch.setattr(main, "_TEN_THEO_DOI_CHATGPT", {})

        def yeu_cau(mien, dung_lai):
            return main.ChatGPTOnboardReq(
                profile=ten_cu, email="gia" + "@" + mien, reuse_session=dung_lai)

        da_nhan = {}
        for mien, dung_lai in cac_luot:
            req = yeu_cau(mien, dung_lai)
            kq = await main.api_chatgpt_onboard(req)
            ten = kq["profile"]
            assert ten == (ten_cu if dung_lai else main._ho_so_chatgpt(req.email))
            tt = await main.api_chatgpt_onboard_status(ten)
            assert tt["profile"] == ten and tt["email"] == req.email
            da_nhan[ten] = req.email

        bi_danh = {ten: set(ds) for ten, ds in main._TEN_THEO_DOI_CHATGPT.items()}
        khoi_chay.reset_mock()
        with pytest.raises(HTTPException) as loi:
            await main.api_chatgpt_onboard(yeu_cau(*luot_trung))
        assert loi.value.status_code == 409
        khoi_chay.assert_not_called()
        assert main._TEN_THEO_DOI_CHATGPT == bi_danh
        for ten, email in da_nhan.items():
            cac_phien[ten].state = "need_code"
            tt = await main.api_chatgpt_onboard_status(ten)
            assert tt["profile"] == ten and tt["email"] == email
            assert tt["state"] == "need_code"
        if len(da_nhan) == 1:
            assert (await main.api_chatgpt_onboard_status(ten_cu))["profile"] == next(iter(da_nhan))
        else:
            with pytest.raises(HTTPException) as loi:
                await main.api_chatgpt_onboard_status(ten_cu)
            assert loi.value.status_code == 409

    asyncio.run(chay())


def test_lam_moi_dung_ho_so_onboard_khi_trung_ten(monkeypatch, tmp_path):
    from contextlib import asynccontextmanager
    from types import SimpleNamespace
    from unittest.mock import AsyncMock
    from src import accounts_db, auto_login, chatgpt_login, main
    from src.solvers import turnstile

    async def chay():
        danh_sach = ["gia@example.com", "gia@example.org"]
        da_mo = {}
        da_doc = []
        (tmp_path / "profiles" / "chatgpt-gia").mkdir(parents=True)

        async def mo(**kw):
            da_mo[kw["email"]] = kw["profile"]
            return auto_login.LoginSession(profile=kw["profile"], email=kw["email"])

        @asynccontextmanager
        async def trang(profile, headless):
            da_doc.append(profile)
            yield SimpleNamespace(url="https://chatgpt.com/", profile=profile)

        async def doc(page):
            if len(da_doc) == 2:
                main._refresh_running = False
            for email, profile in da_mo.items():
                if profile == page.profile:
                    return "phien-gia-" + email.split("@")[1], email, ""
            return "", "", ""

        monkeypatch.setattr(main, "settings", SimpleNamespace(data_dir=tmp_path))
        monkeypatch.setattr(main, "start_chatgpt_onboard", mo)
        monkeypatch.setattr(main, "resolve_account", lambda *a: {})
        monkeypatch.setattr(main, "_REFRESH_BACKOFF", {})
        monkeypatch.setattr(main, "_REFRESH_DANG_CHAY", set())
        monkeypatch.setattr(main, "_refresh_running", False)
        monkeypatch.setattr(main, "_auto_refresh_gian_cach_giay", lambda: 0)
        monkeypatch.setattr(accounts_db, "list_accounts", lambda loai: [{"email": e} for e in danh_sach])
        monkeypatch.setattr(main.pool, "page", trang)
        monkeypatch.setattr(main.pool, "close_profile", AsyncMock())
        monkeypatch.setattr(turnstile, "is_challenge_showing", AsyncMock(return_value=False))
        monkeypatch.setattr(chatgpt_login, "_scrape_chatgpt_token", doc)
        day = AsyncMock(return_value=True)
        monkeypatch.setattr(main, "_update_chatgpt2api_token", day)

        for email in danh_sach:
            kq = await main.api_chatgpt_onboard(main.ChatGPTOnboardReq(
                profile="chatgpt-gia", email=email))
            assert kq["profile"] == da_mo[email]
        assert len(set(da_mo.values())) == 2
        await asyncio.wait_for(main._auto_refresh_loop(), timeout=2)
        assert da_doc == list(da_mo.values())
        assert [goi.args[0] for goi in day.await_args_list] == [
            "phien-gia-example.com", "phien-gia-example.org"]
        assert not main._REFRESH_BACKOFF

    asyncio.run(chay())


@pytest.mark.parametrize("khoang", [0, -1])
def test_api_lam_moi_tu_choi_khoang_khong_duong(monkeypatch, khoang):
    from unittest.mock import AsyncMock
    from src import main

    async def chay():
        mo = AsyncMock()
        monkeypatch.setattr(main, "_auto_refresh_loop", mo)
        monkeypatch.setattr(main, "_refresh_running", False)
        monkeypatch.setattr(main, "_refresh_task", None)
        monkeypatch.setitem(main.app.dependency_overrides, main.require_api_key, lambda: None)
        monkeypatch.setattr(main, "lay_cac_nhom_tinh_nang_bat", lambda: {"dang_nhap"})
        async with main.httpx.AsyncClient(
                transport=main.httpx.ASGITransport(app=main.app),
                base_url="https://kiem-thu.invalid") as client:
            kq = await client.post("/v1/chatgpt/auto-refresh/start",
                                   params={"interval_minutes": khoang})
        assert kq.status_code == 422
        assert main._refresh_task is None
        mo.assert_not_called()

    asyncio.run(chay())


def test_liet_ke_ho_so_quet_dia_ngoai_luong_api(monkeypatch, tmp_path):
    import threading
    from pathlib import Path
    from types import SimpleNamespace
    from src import main

    thu_muc = tmp_path / "profiles" / "ho-so-gia"
    thu_muc.mkdir(parents=True)
    (thu_muc / "du-lieu-gia").write_bytes(b"gia")
    luong_api = threading.get_ident()
    luong_quet = []
    liet_ke, duyet = Path.iterdir, Path.rglob

    def danh_sach(duong_dan):
        luong_quet.append(threading.get_ident())
        return liet_ke(duong_dan)

    def de_quy(duong_dan, mau):
        luong_quet.append(threading.get_ident())
        return duyet(duong_dan, mau)

    monkeypatch.setattr(main, "settings", SimpleNamespace(data_dir=tmp_path))
    monkeypatch.setattr(main.pool, "is_loaded", lambda ten: False)
    monkeypatch.setattr(Path, "iterdir", danh_sach)
    monkeypatch.setattr(Path, "rglob", de_quy)
    kq = asyncio.run(main.api_session_list())
    assert kq["count"] == 1
    assert kq["profiles"][0]["size_bytes"] == 3
    assert len(luong_quet) >= 2 and luong_api not in luong_quet


def test_khong_xoa_thu_muc_khi_dong_ho_so_hong(monkeypatch, tmp_path):
    from types import SimpleNamespace
    from unittest.mock import AsyncMock
    from fastapi import HTTPException
    from src import main

    thu_muc = tmp_path / "profiles" / "ho-so-gia"
    thu_muc.mkdir(parents=True)
    tep = thu_muc / "du-lieu-gia"
    tep.write_bytes(b"gia")
    monkeypatch.setattr(main, "settings", SimpleNamespace(data_dir=tmp_path))
    monkeypatch.setattr(main.pool, "close_profile", AsyncMock(side_effect=OSError()))
    with pytest.raises(HTTPException) as loi:
        asyncio.run(main.api_delete_profile(thu_muc.name))
    assert loi.value.status_code == 500
    assert tep.read_bytes() == b"gia"


def test_lam_moi_ho_so_cu_sau_khi_nang_ban(monkeypatch, tmp_path):
    from contextlib import asynccontextmanager
    from types import SimpleNamespace
    from unittest.mock import AsyncMock
    from src import accounts_db, chatgpt_login, main
    from src.solvers import turnstile

    async def chay():
        email = "gia.cu" + "@" + "kiem-thu.invalid"
        ten_cu = "chatgpt-gia-cu"
        ten_moi = main._ho_so_chatgpt(email)
        goc = tmp_path / "profiles"
        (goc / ten_cu).mkdir(parents=True)
        da_mo = []

        @asynccontextmanager
        async def trang(profile, headless):
            da_mo.append(profile)
            yield SimpleNamespace(url="https://chatgpt.com/")

        async def doc(page):
            main._refresh_running = False
            return "phien-gia", email, ""

        monkeypatch.setattr(main, "settings", SimpleNamespace(data_dir=tmp_path))
        monkeypatch.setattr(main, "_REFRESH_BACKOFF", {})
        monkeypatch.setattr(main, "_REFRESH_DANG_CHAY", set())
        monkeypatch.setattr(main, "_refresh_running", False)
        monkeypatch.setattr(accounts_db, "list_accounts", lambda loai: [{"email": email}])
        monkeypatch.setattr(main.pool, "page", trang)
        monkeypatch.setattr(main.pool, "close_profile", AsyncMock())
        monkeypatch.setattr(turnstile, "is_challenge_showing", AsyncMock(return_value=False))
        monkeypatch.setattr(chatgpt_login, "_scrape_chatgpt_token", doc)
        day = AsyncMock(return_value=True)
        monkeypatch.setattr(main, "_update_chatgpt2api_token", day)

        await asyncio.wait_for(main._auto_refresh_loop(), timeout=2)
        assert da_mo == [ten_cu]
        day.assert_awaited_once_with("phien-gia")
        (goc / ten_moi).mkdir()
        await asyncio.wait_for(main._auto_refresh_loop(), timeout=2)
        assert da_mo == [ten_cu, ten_moi]
        assert day.await_count == 2

    asyncio.run(chay())


def test_lam_moi_ho_so_cu_khi_ho_so_moi_cho_ma(monkeypatch, tmp_path):
    from contextlib import asynccontextmanager
    from types import SimpleNamespace
    from unittest.mock import AsyncMock
    from src import accounts_db, auto_login, chatgpt_login, main
    from src.solvers import turnstile

    async def chay():
        email = "gia" + "@" + "kiem-thu.invalid"
        ten_cu = main._ho_so_chatgpt_cu(email)
        ten_moi = main._ho_so_chatgpt(email)
        for ten in (ten_cu, ten_moi):
            (tmp_path / "profiles" / ten).mkdir(parents=True)
        cac_phien = {}
        da_mo = []

        async def mo(**kw):
            s = auto_login.LoginSession(profile=kw["profile"], email=kw["email"], state="need_code")
            cac_phien[s.profile] = s
            return s

        @asynccontextmanager
        async def trang(profile, headless):
            da_mo.append(profile)
            assert main._REFRESH_DANG_CHAY == {ten_cu}
            yield SimpleNamespace(url="https://chatgpt.com/")

        async def doc(page):
            main._refresh_running = False
            return "phien-gia-cu", email, ""

        monkeypatch.setattr(main, "settings", SimpleNamespace(data_dir=tmp_path))
        monkeypatch.setattr(main, "resolve_account", lambda *a: {})
        monkeypatch.setattr(main, "start_chatgpt_onboard", mo)
        monkeypatch.setattr(main, "get_chatgpt_session", cac_phien.get)
        monkeypatch.setattr(main, "get_login_session", lambda ten: None)
        monkeypatch.setattr(main, "_TEN_THEO_DOI_CHATGPT", {})
        monkeypatch.setattr(main, "_REFRESH_BACKOFF", {})
        monkeypatch.setattr(main, "_REFRESH_DANG_CHAY", set())
        monkeypatch.setattr(main, "_refresh_running", False)
        monkeypatch.setattr(main, "_refresh_task", None)
        monkeypatch.setattr(accounts_db, "list_accounts", lambda loai: [{"email": email}])
        monkeypatch.setattr(main.pool, "page", trang)
        monkeypatch.setattr(main.pool, "close_profile", AsyncMock())
        monkeypatch.setattr(turnstile, "is_challenge_showing", AsyncMock(return_value=False))
        monkeypatch.setattr(chatgpt_login, "_scrape_chatgpt_token", doc)
        day = AsyncMock(return_value=True)
        monkeypatch.setattr(main, "_update_chatgpt2api_token", day)

        kq = await main.api_chatgpt_onboard(main.ChatGPTOnboardReq(profile=ten_cu, email=email))
        assert kq["profile"] == ten_moi and kq["state"] == "need_code"
        await main.api_auto_refresh_start(1)
        await asyncio.wait_for(main._refresh_task, timeout=2)
        assert da_mo == [ten_cu]
        day.assert_awaited_once_with("phien-gia-cu")
        assert not main._REFRESH_DANG_CHAY and not main._REFRESH_BACKOFF
        assert (await main.api_chatgpt_onboard_status(ten_moi))["state"] == "need_code"

    asyncio.run(chay())


@pytest.mark.parametrize("phien_moi", ["rong", "sai_email", "day_loi"])
def test_lam_moi_sau_onboard_tao_thu_muc_moi(monkeypatch, tmp_path, phien_moi):
    from contextlib import asynccontextmanager
    from types import SimpleNamespace
    from unittest.mock import AsyncMock
    from src import accounts_db, auto_login, chatgpt_login, main
    from src.solvers import turnstile

    async def chay():
        email = "gia" + "@" + "kiem-thu.invalid"
        ten_cu = main._ho_so_chatgpt_cu(email)
        ten_moi = main._ho_so_chatgpt(email)
        goc = tmp_path / "profiles"
        (goc / ten_cu).mkdir(parents=True)
        da_mo = []

        async def onboard(**kw):
            (goc / kw["profile"]).mkdir()
            return auto_login.LoginSession(
                profile=kw["profile"], email=kw["email"],
                state="success" if phien_moi == "day_loi" else "failed")

        @asynccontextmanager
        async def trang(profile, headless):
            da_mo.append(profile)
            yield SimpleNamespace(url="https://chatgpt.com/", profile=profile)

        async def doc(page):
            main._refresh_running = False
            if page.profile == ten_cu:
                return "phien-gia-cu", email, ""
            if phien_moi == "rong":
                return "", "", ""
            if phien_moi == "sai_email":
                return "phien-gia-khac", "khac" + "@" + "kiem-thu.invalid", ""
            return "phien-gia-moi", email, ""

        monkeypatch.setattr(main, "settings", SimpleNamespace(data_dir=tmp_path))
        monkeypatch.setattr(main, "resolve_account", lambda *a: {})
        monkeypatch.setattr(main, "start_chatgpt_onboard", onboard)
        monkeypatch.setattr(main, "_TEN_THEO_DOI_CHATGPT", {})
        monkeypatch.setattr(main, "_REFRESH_BACKOFF", {})
        monkeypatch.setattr(main, "_REFRESH_DANG_CHAY", set())
        monkeypatch.setattr(main, "_refresh_running", False)
        monkeypatch.setattr(main, "_refresh_task", None)
        monkeypatch.setattr(accounts_db, "list_accounts", lambda loai: [{"email": email}])
        monkeypatch.setattr(main.pool, "page", trang)
        monkeypatch.setattr(main.pool, "close_profile", AsyncMock())
        monkeypatch.setattr(turnstile, "is_challenge_showing", AsyncMock(return_value=False))
        monkeypatch.setattr(chatgpt_login, "_scrape_chatgpt_token", doc)
        day = AsyncMock(return_value=phien_moi != "day_loi")
        monkeypatch.setattr(main, "_update_chatgpt2api_token", day)

        kq = await main.api_chatgpt_onboard(main.ChatGPTOnboardReq(profile=ten_cu, email=email))
        assert kq["profile"] == ten_moi and (goc / ten_moi).is_dir()
        await main.api_auto_refresh_start(1)
        await asyncio.wait_for(main._refresh_task, timeout=2)
        if phien_moi == "day_loi":
            assert da_mo == [ten_moi]
            day.assert_awaited_once_with("phien-gia-moi")
            assert main._REFRESH_BACKOFF[ten_moi][0] == 1
        else:
            assert da_mo == [ten_moi, ten_cu]
            day.assert_awaited_once_with("phien-gia-cu")
            assert not main._REFRESH_BACKOFF
        assert not main._REFRESH_DANG_CHAY

    asyncio.run(chay())


@pytest.mark.parametrize("ma_http", [307, 401, 500])
def test_lam_moi_giu_backoff_khi_dich_khong_nhan_token(monkeypatch, tmp_path, ma_http):
    from contextlib import asynccontextmanager
    from types import SimpleNamespace
    from unittest.mock import AsyncMock
    from src import accounts_db, chatgpt_login, main
    from src.solvers import turnstile

    async def chay():
        email = "gia" + "@" + "kiem-thu.invalid"
        ten = main._ho_so_chatgpt(email)

        @asynccontextmanager
        async def trang(**kw):
            yield SimpleNamespace(url="https://chatgpt.com/")

        async def day(*a, **kw):
            main._refresh_running = False
            return main.httpx.Response(ma_http)

        gui = AsyncMock(side_effect=day)
        monkeypatch.setattr(main, "settings", SimpleNamespace(data_dir=tmp_path))
        monkeypatch.setattr(main, "_REFRESH_BACKOFF", {ten: (1, 0.0)})
        monkeypatch.setattr(main, "_REFRESH_DANG_CHAY", set())
        monkeypatch.setattr(main, "_refresh_running", False)
        monkeypatch.setattr(main, "_refresh_task", None)
        monkeypatch.setattr(main, "get_login_session", lambda ten: None)
        monkeypatch.setattr(main, "get_chatgpt_session", lambda ten: None)
        monkeypatch.setattr(accounts_db, "list_accounts", lambda loai: [{"email": email}])
        monkeypatch.setattr(main.pool, "page", trang)
        monkeypatch.setattr(main.pool, "close_profile", AsyncMock())
        monkeypatch.setattr(turnstile, "is_challenge_showing", AsyncMock(return_value=False))
        monkeypatch.setattr(chatgpt_login, "_scrape_chatgpt_token",
                            AsyncMock(return_value=("phien-gia", email, "")))
        monkeypatch.setattr(main, "lay_cac_nhom_tinh_nang_bat", lambda: {"day_token_ngoai"})
        monkeypatch.setattr(main, "_chatgpt2api_auth_key", lambda: "")
        monkeypatch.setenv("CHATGPT2API_URL", "https://kiem-thu.invalid")
        monkeypatch.setattr(main.httpx.AsyncClient, "post", gui)

        await main.api_auto_refresh_start(1)
        await asyncio.wait_for(main._refresh_task, timeout=2)
        gui.assert_awaited_once()
        assert main._REFRESH_BACKOFF[ten][0] == 2
        assert main._auto_refresh_bo_qua_profile(ten) == "backoff"
        assert not main._REFRESH_DANG_CHAY

    asyncio.run(chay())


@pytest.mark.parametrize("email_phien", ["", None, "khac@example.com"])
def test_lam_moi_khong_day_token_chua_khop_danh_tinh(monkeypatch, email_phien):
    from contextlib import asynccontextmanager
    from types import SimpleNamespace
    from unittest.mock import AsyncMock
    from src import accounts_db, chatgpt_login, main
    from src.solvers import turnstile

    async def chay():
        da_doc = []

        @asynccontextmanager
        async def trang(profile, headless):
            da_doc.append(profile)
            yield SimpleNamespace(url="https://chatgpt.com/")

        async def doc(page):
            main._refresh_running = False
            return "phien-gia", email_phien, ""

        monkeypatch.setattr(main, "_REFRESH_BACKOFF", {})
        monkeypatch.setattr(main, "_REFRESH_DANG_CHAY", set())
        monkeypatch.setattr(main, "_refresh_running", False)
        monkeypatch.setattr(accounts_db, "list_accounts", lambda loai: [{"email": "gia@example.com"}])
        monkeypatch.setattr(main.pool, "page", trang)
        monkeypatch.setattr(main.pool, "close_profile", AsyncMock())
        monkeypatch.setattr(turnstile, "is_challenge_showing", AsyncMock(return_value=False))
        monkeypatch.setattr(chatgpt_login, "_scrape_chatgpt_token", doc)
        day = AsyncMock(return_value=True)
        monkeypatch.setattr(main, "_update_chatgpt2api_token", day)

        await asyncio.wait_for(main._auto_refresh_loop(), timeout=2)
        day.assert_not_awaited()
        assert len(da_doc) == 1
        assert main._REFRESH_BACKOFF[da_doc[0]][0] == 1

    asyncio.run(chay())


def test_doc_phien_khoi_phuc_sau_khi_khoi_dong_lai(monkeypatch):
    from contextlib import asynccontextmanager
    from unittest.mock import AsyncMock

    async def chay():
        ho_so = "meta-gia-khoi-dong-lai"

        @asynccontextmanager
        async def mo_trang(**kw):
            yield object()

        monkeypatch.setattr(mt, "_sessions", {})
        monkeypatch.setattr(mt, "_tasks", {})
        monkeypatch.setattr(mt, "_khoa", {})
        monkeypatch.setattr(mt.pool, "read_cookies", AsyncMock(
            return_value=[{"name": mt._PHIEN, "value": "phien-gia"}]))
        monkeypatch.setattr(mt.pool, "page", mo_trang)
        monkeypatch.setattr(mt.pool, "close_profile", AsyncMock())
        doc_khoa = AsyncMock(return_value="khoa-gia")
        monkeypatch.setattr(mt, "_doc_khoa", doc_khoa)

        phien = {"cookies": {mt._PHIEN: "phien-gia"}, "access_token": "khoa-gia"}
        assert await mt.doc_phien(ho_so) == phien
        assert await mt.doc_phien(ho_so) == phien
        doc_khoa.assert_awaited_once()

    asyncio.run(chay())


def test_doi_tai_khoan_qua_novnc_khong_ghep_khoa_cu(monkeypatch):
    from contextlib import asynccontextmanager
    from unittest.mock import AsyncMock
    from src import main

    async def chay():
        ho_so = "meta-gia-doi-cookie"
        cookie = "phien-gia-a"

        async def doc_cookie(profile, nha):
            return [{"name": mt._PHIEN, "value": cookie}]

        @asynccontextmanager
        async def mo_trang(**kw):
            yield object()

        monkeypatch.setattr(mt, "_sessions", {})
        monkeypatch.setattr(mt, "_tasks", {})
        monkeypatch.setattr(mt, "_khoa", {})
        monkeypatch.setattr(mt, "_cookie_khoa", {})
        monkeypatch.setattr(mt.pool, "read_cookies", doc_cookie)
        monkeypatch.setattr(mt.pool, "page", mo_trang)
        monkeypatch.setattr(mt.pool, "close_profile", AsyncMock())
        doc_khoa = AsyncMock(side_effect=["khoa-gia-a", "khoa-gia-b"])
        monkeypatch.setattr(mt, "_doc_khoa", doc_khoa)

        assert (await main.api_meta_ai_session(ho_so))["access_token"] == "khoa-gia-a"
        cookie = "phien-gia-b"
        assert await main.api_meta_ai_session(ho_so) == {
            "profile": ho_so, "cookies": {mt._PHIEN: cookie}, "access_token": "khoa-gia-b"}
        assert doc_khoa.await_count == 2

    asyncio.run(chay())


def test_cookie_doi_giua_luc_khoi_phuc_khong_cong_bo_khoa(monkeypatch):
    from contextlib import asynccontextmanager
    from unittest.mock import AsyncMock
    from fastapi import HTTPException
    from src import main

    async def chay():
        ho_so = "meta-gia-doi-giua-luot"

        @asynccontextmanager
        async def mo_trang(**kw):
            yield object()

        monkeypatch.setattr(mt, "_sessions", {})
        monkeypatch.setattr(mt, "_tasks", {})
        monkeypatch.setattr(mt, "_khoa", {})
        monkeypatch.setattr(mt, "_cookie_khoa", {})
        monkeypatch.setattr(mt.pool, "read_cookies", AsyncMock(side_effect=[
            [{"name": mt._PHIEN, "value": "phien-gia-a"}],
            [{"name": mt._PHIEN, "value": "phien-gia-b"}],
        ]))
        monkeypatch.setattr(mt.pool, "page", mo_trang)
        monkeypatch.setattr(mt.pool, "close_profile", AsyncMock())
        monkeypatch.setattr(mt, "_doc_khoa", AsyncMock(return_value="khoa-gia-a"))

        with pytest.raises(HTTPException) as loi:
            await main.api_meta_ai_session(ho_so)
        assert loi.value.status_code == 404
        assert ho_so not in mt._khoa

    asyncio.run(chay())


def test_doc_phien_khong_cong_bo_khoa_neu_co_luot_moi_khi_dong(monkeypatch):
    from contextlib import asynccontextmanager
    from unittest.mock import AsyncMock

    async def chay():
        ho_so = "meta-gia-doi-luot"

        @asynccontextmanager
        async def mo_trang(**kw):
            yield object()

        async def dong_ho_so(profile, **kw):
            mt._sessions[profile] = mt.MuseWebLoginSession(
                profile=profile, email="", state="failed", message="")

        monkeypatch.setattr(mt, "_sessions", {})
        monkeypatch.setattr(mt, "_tasks", {})
        monkeypatch.setattr(mt, "_khoa", {})
        monkeypatch.setattr(mt.pool, "read_cookies", AsyncMock(
            return_value=[{"name": mt._PHIEN, "value": "phien-gia-cu"}]))
        monkeypatch.setattr(mt.pool, "page", mo_trang)
        monkeypatch.setattr(mt.pool, "close_profile", dong_ho_so)
        monkeypatch.setattr(mt, "_doc_khoa", AsyncMock(return_value="khoa-gia-cu"))

        assert await mt.doc_phien(ho_so) == {}
        assert ho_so not in mt._khoa

    asyncio.run(chay())


def test_doc_phien_ngay_khi_thanh_cong_chua_dong_xong(monkeypatch):
    async def chay():
        ho_so = "meta-gia-dang-dong"
        s = mt.MuseWebLoginSession(profile=ho_so, email="", state="success", message="")
        s.cookies = {mt._PHIEN: "phien-gia"}
        monkeypatch.setitem(mt._sessions, ho_so, s)
        monkeypatch.setitem(mt._khoa, ho_so, "khoa-gia")
        viec = asyncio.create_task(asyncio.sleep(60))
        monkeypatch.setitem(mt._tasks, ho_so, viec)
        try:
            assert await mt.doc_phien(ho_so) == {
                "cookies": {mt._PHIEN: "phien-gia"}, "access_token": "khoa-gia"}
        finally:
            viec.cancel()
            await asyncio.gather(viec, return_exceptions=True)

    asyncio.run(chay())


def test_phien_cu_dung_lai_theo_dau_danh_tinh(monkeypatch):
    """Trang chủ không hiện email vẫn dùng lại phiên khi dấu trong hồ sơ khớp."""
    async def chay():
        class CtxGia:
            def __init__(self):
                self.da_xoa = False

            async def cookies(self, nha):
                return [
                    {"name": "ecto_1_sess", "value": "phien-gia"},
                    {"name": mt._DAU_DANH_TINH, "value": mt._dau_danh_tinh("chu@example.com", "phien-gia")},
                ]

            async def clear_cookies(self):
                self.da_xoa = True

        class TrangGia:
            url = "https://www.meta.ai/"

            async def goto(self, url, **kw):
                assert url == mt._NHA, "không được mở lại trang đăng nhập"

        ngu = asyncio.sleep
        monkeypatch.setattr(mt.asyncio, "sleep", lambda giay: ngu(0))
        ctx = CtxGia()
        s = mt.MuseWebLoginSession(
            profile="meta-gia", email="chu@example.com", state="running", message="")
        assert await mt._dang_nhap(s, ctx, TrangGia(), "mat-khau-gia")
        assert not ctx.da_xoa

    asyncio.run(chay())


def test_dau_danh_tinh_con_sau_khi_mo_lai_chromium(monkeypatch, tmp_path):
    import time
    from unittest.mock import AsyncMock

    async def chay():
        email = "tai-khoan-gia"
        ho_so = "meta-gia-mo-lai"
        han = int(time.time()) + 3600
        thu_muc = str(tmp_path / ho_so)
        ngu = asyncio.sleep
        monkeypatch.setattr(mt.asyncio, "sleep", lambda giay: ngu(0))
        monkeypatch.setattr(mt, "_dau_da_xac_minh", {})
        dang_nhap_moi = AsyncMock(return_value=False)
        monkeypatch.setattr(mt, "_dang_nhap_moi", dang_nhap_moi)

        async with async_playwright() as p:
            async def mo():
                return await p.chromium.launch_persistent_context(
                    thu_muc, executable_path="/usr/bin/chromium",
                    args=["--no-sandbox"])

            ctx = await mo()
            try:
                await ctx.add_cookies([{
                    "name": mt._PHIEN, "value": "phien-gia",
                    "url": mt._NHA, "expires": han,
                }])
                await mt._ghi_dau_danh_tinh(ctx, email)
                ck = {c["name"]: c for c in await ctx.cookies(mt._NHA)}
                assert ck[mt._DAU_DANH_TINH]["expires"] == ck[mt._PHIEN]["expires"]
            finally:
                await ctx.close()

            ctx = await mo()
            try:
                await ctx.route("**/*", lambda route: route.fulfill(status=200, body=""))
                s = mt.MuseWebLoginSession(profile=ho_so, email=email, state="running", message="")
                assert await mt._dang_nhap(s, ctx, await ctx.new_page(), "mat-khau-gia")
                dang_nhap_moi.assert_not_awaited()
            finally:
                await ctx.close()

    asyncio.run(chay())


def test_dau_danh_tinh_het_hieu_luc_khi_phien_doi_chu():
    """Người khác đăng nhập tay vào hồ sơ: dấu cũ còn đó nhưng cookie phiên đã là của họ."""
    class CtxGia:
        def __init__(self):
            self.ck = {mt._PHIEN: "phien-cua-chu"}

        async def cookies(self, nha):
            return [{"name": k, "value": v} for k, v in self.ck.items()]

        async def add_cookies(self, ds):
            self.ck.update({c["name"]: c["value"] for c in ds})

    async def chay():
        ctx = CtxGia()
        await mt._ghi_dau_danh_tinh(ctx, "tai-khoan-gia")
        assert await mt._danh_tinh_khop(ctx, "tai-khoan-gia")
        assert not await mt._danh_tinh_khop(ctx, "tai-khoan-khac")
        ctx.ck[mt._PHIEN] = "phien-nguoi-khac"
        assert not await mt._danh_tinh_khop(ctx, "tai-khoan-gia")

    asyncio.run(chay())


def test_phien_cu_khac_email_thi_xoa_va_dang_nhap_lai(monkeypatch):
    async def chay():
        class CtxGia:
            def __init__(self):
                self.da_xoa = False

            async def cookies(self, nha=None):
                if self.da_xoa:
                    return []
                email_khac = "khac" + "@" + "example.com"
                return [
                    {"name": "ecto_1_sess", "value": "phien-gia", "domain": "www.meta.ai", "path": "/"},
                    {"name": mt._DAU_DANH_TINH, "value": mt._dau_danh_tinh(email_khac, "phien-gia"),
                     "domain": "www.meta.ai", "path": "/"},
                ]

            async def clear_cookies(self, *, domain):
                assert domain.search("www.meta.ai")
                self.da_xoa = True

        class TrangGia:
            url = "https://www.meta.ai/"

            async def goto(self, *a, **kw):
                pass

        async def khong(*a, **kw):
            return False

        ngu = asyncio.sleep
        monkeypatch.setattr(mt.asyncio, "sleep", lambda giay: ngu(0))
        monkeypatch.setattr(mt, "_mo_o_email", khong)
        monkeypatch.setattr(mt, "_cho_nguoi_lam", khong)
        ctx = CtxGia()
        s = mt.MuseWebLoginSession(
            profile="meta-gia", email="minh" + "@" + "example.com",
            state="running", message="")
        assert not await mt._dang_nhap(s, ctx, TrangGia(), "mat-khau-gia")
        assert ctx.da_xoa

    asyncio.run(chay())


def test_phien_cu_thieu_dau_khong_xoa_cookie_dich_vu_khac(monkeypatch):
    async def chay():
        async def khong(*a, **kw):
            return False

        ngu = asyncio.sleep
        monkeypatch.setattr(mt.asyncio, "sleep", lambda giay: ngu(0))
        monkeypatch.setattr(mt, "_mo_o_email", khong)
        monkeypatch.setattr(mt, "_cho_nguoi_lam", khong)
        async with async_playwright() as p:
            b = await p.chromium.launch(executable_path="/usr/bin/chromium", args=["--no-sandbox"])
            try:
                ctx = await b.new_context()
                await ctx.route("**/*", lambda route: route.fulfill(status=200, body=""))
                await ctx.add_cookies([
                    {"name": mt._PHIEN, "value": "phien-gia", "url": mt._NHA},
                    {"name": "dich_vu_khac", "value": "gia", "url": "https://khac.invalid/"},
                ])
                s = mt.MuseWebLoginSession(profile="meta-gia", email="tai-khoan-gia",
                                          state="running", message="")
                assert not await mt._dang_nhap(s, ctx, await ctx.new_page(), "mat-khau-gia")
                assert not await mt._da_vao(ctx)
                assert any(c["name"] == "dich_vu_khac" for c in await ctx.cookies())
            finally:
                await b.close()

    asyncio.run(chay())


@pytest.mark.parametrize("loi_doc_khoa", ["", "doi_cookie", "het_gio", "doi_cookie_het_gio", "rong", "bi_huy"])
def test_dung_lai_phien_da_xac_minh_khi_chromium_mat_dau(monkeypatch, loi_doc_khoa):
    from unittest.mock import AsyncMock
    from fastapi import HTTPException
    from src import main

    async def chay():
        ho_so = "meta-gia-phuc-hoi"
        email = "tai-khoan-gia"
        ngu = asyncio.sleep
        monkeypatch.setattr(mt.asyncio, "sleep", lambda giay: ngu(0))
        monkeypatch.setattr(mt, "_sessions", {})
        monkeypatch.setattr(mt, "_tasks", {})
        monkeypatch.setattr(mt, "_khoa", {})
        monkeypatch.setattr(mt, "_cookie_khoa", {})
        monkeypatch.setattr(mt, "_dau_da_xac_minh", {})
        monkeypatch.setattr(mt.pool, "close_profile", AsyncMock())
        async with async_playwright() as p:
            b = await p.chromium.launch(executable_path="/usr/bin/chromium", args=["--no-sandbox"])
            try:
                ctx = await b.new_context()
                await ctx.route("**/*", lambda route: route.fulfill(status=200, body=""))
                await ctx.add_cookies([{"name": mt._PHIEN, "value": "phien-gia", "url": mt._NHA}])
                await mt._ghi_dau_danh_tinh(ctx, email)
                monkeypatch.setattr(mt.pool, "get", AsyncMock(return_value=ctx))

                async def doc_cookie(profile, nha):
                    return await ctx.cookies(nha)

                monkeypatch.setattr(mt.pool, "read_cookies", doc_cookie)
                monkeypatch.setattr(mt, "_doc_khoa", AsyncMock(return_value="khoa-gia-cu"))
                await mt.start_meta_ai_login(ho_so, email, "mat-khau-gia")
                await mt._tasks[ho_so]
                assert (await main.api_meta_ai_session(ho_so))["access_token"] == "khoa-gia-cu"
                await ctx.clear_cookies(name=mt._DAU_DANH_TINH)

                async def doc_lai(page):
                    if loi_doc_khoa in ("doi_cookie", "doi_cookie_het_gio"):
                        await ctx.add_cookies([{"name": mt._PHIEN, "value": "phien-khac", "url": mt._NHA}])
                    if loi_doc_khoa in ("het_gio", "doi_cookie_het_gio"):
                        raise TimeoutError()
                    if loi_doc_khoa == "bi_huy":
                        raise asyncio.CancelledError()
                    if loi_doc_khoa == "rong":
                        return ""
                    return "khoa-gia-doc-lai"

                monkeypatch.setattr(mt, "_doc_khoa", doc_lai)
                dang_nhap_moi = AsyncMock(return_value=False)
                monkeypatch.setattr(mt, "_dang_nhap_moi", dang_nhap_moi)
                await mt.start_meta_ai_login(ho_so, email, "mat-khau-gia")
                if loi_doc_khoa == "bi_huy":
                    with pytest.raises(asyncio.CancelledError):
                        await mt._tasks[ho_so]
                else:
                    await mt._tasks[ho_so]
                dang_nhap_moi.assert_not_awaited()
                tt = await main.api_meta_ai_onboard_status(ho_so)
                if loi_doc_khoa in ("doi_cookie", "doi_cookie_het_gio"):
                    assert tt["state"] == "failed"
                    with pytest.raises(HTTPException) as loi:
                        await main.api_meta_ai_session(ho_so)
                    assert loi.value.status_code == 404
                    assert ho_so not in mt._khoa
                    assert ho_so not in mt._cookie_khoa
                else:
                    assert tt["state"] == "success"
                    assert await mt._danh_tinh_khop(ctx, email)
                    kq = await main.api_meta_ai_session(ho_so)
                    assert kq["cookies"][mt._PHIEN] == "phien-gia"
                    assert kq["access_token"] == ("khoa-gia-cu" if loi_doc_khoa else "khoa-gia-doc-lai")
            finally:
                await b.close()

    asyncio.run(chay())


def test_doc_khoa_trong_trang_chu():
    khoa = "ecto1:" + "Ab9_-" * 20
    trang = '<script>self.push([1,"{\\"viewerId\\":\\"1\\",\\"accessToken\\":\\"' + khoa + '\\",\\"x\\":1}"])</script>'
    assert mt._KHOA.search(trang)[1] == khoa
    assert not mt._KHOA.search('"accessToken":null') and not mt._KHOA.search('\\"accessToken\\":\\"\\"')


def test_hop_thoai_sau_ma_thi_bam_nut_chinh(monkeypatch):
    """Đo thật 25/12/2026: nhận mã xong Meta hiện «Lưu thông tin đăng nhập?» trên chính trang mã, chỉ ghi phiên khi hộp được
    trả lời. Nút đóng chỉ có biểu tượng; nút chính có chữ."""
    async def ma(session, ctx):
        return "445566"

    monkeypatch.setattr(mt, "_cho_ma_nguoi_nhap", ma)
    monkeypatch.setattr(mt, "_CHO_NGUOI_GIAY", 1.0)
    goc = mt._cho
    monkeypatch.setattr(mt, "_cho", lambda ctx, page, khac="": goc(ctx, page, khac, 3.0))
    hop = ("<div role=dialog hidden id=h><button aria-label=Đóng onclick=\"h.hidden=true\">✕</button>"
           f"<button onclick=\"location.href='{XONG}?v=luu'\">Lưu</button><button>Lúc khác</button></div>")
    trang_ma = ("<form onsubmit=\"event.preventDefault();h.hidden=false\"><input name=x type=text aria-label=Mã>"
                "<button>Tiếp</button></form>" + hop)
    ok, _, di = asyncio.run(_chay({**TRANG, "/mk": trang_ma}))
    assert ok and di[-1] == "xong?v=luu"
