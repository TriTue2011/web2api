"""G9: gọi route FastAPI thật; giả trình duyệt, không mở Chrome hay socket."""

import asyncio
import base64
import importlib
import json
from contextlib import asynccontextmanager
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import AsyncMock, Mock

import httpx
import pytest

from app.tai_khoan_hang_loat import BiMatTam, DongDaTach


HO_SO = "nguoi-gia"
DUONG = f"/v1/chatgpt/{HO_SO}/refresh-jwt"
KHOA = "khoa-dich-vu-gia-0123456789"
AUTH = {"Authorization": f"Bearer {KHOA}"}
EMAIL = "nguoi@example.invalid"


@pytest.fixture
def dich_vu(monkeypatch, tmp_path):
    goc = Path(__file__).resolve().parents[1] / "dich-vu" / "may-dang-nhap"
    monkeypatch.syspath_prepend(str(goc))
    for ten, gia_tri in {
        "CAPTCHA_SOLVER_DATA_DIR": tmp_path,
        "CAPTCHA_SOLVER_KEY_DIR": tmp_path / "khoa",
        "ACCOUNTS_DB": tmp_path / "db-gia",
        "CAPTCHA_SOLVER_API_KEY": KHOA,
        "CAPTCHA_SOLVER_TINH_NANG_BAT": "dang_nhap",
    }.items():
        monkeypatch.setenv(ten, str(gia_tri))
    importlib.import_module("_gia_goi")
    dv = importlib.import_module("src.main")
    monkeypatch.setattr(dv.settings, "data_dir", tmp_path)
    for ten in (HO_SO, f"openai-{HO_SO}", f"google-{HO_SO}", "openai-vang"):
        (tmp_path / "profiles" / ten).mkdir(parents=True)

    # Biên bên ngoài của route: trình duyệt, kho mật khẩu và đẩy token.
    doc_mat_khau = Mock(side_effect=AssertionError("refresh không được đọc mật khẩu"))
    submit = AsyncMock(side_effect=AssertionError("refresh không được submit"))
    for ten in ("resolve_account", "get_account"):
        monkeypatch.setattr(dv, ten, doc_mat_khau)
    for ten in ("start_openai_login", "start_chatgpt_onboard", "_update_chatgpt2api_token"):
        monkeypatch.setattr(dv, ten, submit)

    payload = base64.urlsafe_b64encode(json.dumps({"scp": ["gia"]}).encode()).decode().rstrip("=")
    token = f"eyJhbGciOiJIUzI1NiJ9.{payload}.chu-ky-gia"
    page = SimpleNamespace(url="https://chatgpt.com/", evaluate=AsyncMock(),
                           context=SimpleNamespace(cookies=AsyncMock(return_value=[])))

    async def evaluate(script):
        if "fetch('/api/auth/session'" in script:
            return {"status": 200, "json": {"accessToken": token, "user": {"email": EMAIL}}}
        return None

    page.evaluate.side_effect = evaluate
    da_mo = []
    da_nha = []

    @asynccontextmanager
    async def mo(*, profile, headless):
        da_mo.append(profile)
        try:
            yield page
        finally:
            da_nha.append(profile)

    dong = AsyncMock()
    monkeypatch.setattr(dv, "pool", SimpleNamespace(page=mo, close_profile=dong))
    yield SimpleNamespace(app=dv.app, page=page, token=token, doc=evaluate,
                          mo=da_mo, nha=da_nha, dong=dong)
    doc_mat_khau.assert_not_called()
    submit.assert_not_called()


def test_refresh_quyen_ngan_sach_va_dung_profile(dich_vu, monkeypatch):
    async def chay():
        async with httpx.AsyncClient(transport=httpx.ASGITransport(app=dich_vu.app),
                                     base_url="http://dich-vu-gia") as client:
            assert (await client.get(DUONG)).status_code == 401
            assert (await client.get(DUONG, headers={"Authorization": "Bearer sai"})).status_code == 401
            with monkeypatch.context() as mp:
                mp.setenv("CAPTCHA_SOLVER_TINH_NANG_BAT", "luong_anh")
                assert (await client.get(DUONG, headers=AUTH)).status_code == 403
            assert (await client.get(DUONG, headers=AUTH, params={"ngan_sach": 46})).status_code == 422
            # Tồn tại openai-vang nhưng không được thử hồ sơ gần giống.
            assert (await client.get("/v1/chatgpt/vang/refresh-jwt", headers=AUTH)).status_code == 404
            assert dich_vu.mo == []
            r = await client.get(DUONG, headers=AUTH)
            assert r.status_code == 200 and r.json()["ok"] is True
            assert r.json()["profile"] == HO_SO and r.json()["access_token"] == dich_vu.token
            assert r.json()["captured_email"] == EMAIL
            assert dich_vu.mo == dich_vu.nha == [HO_SO]

    asyncio.run(chay())


@pytest.mark.parametrize("token", [None, "cookie-phien-khong-phai-jwt"])
def test_refresh_khong_co_token_tra_that_bai_chi_ho_so_yeu_cau(dich_vu, monkeypatch, token):
    login = importlib.import_module("src.chatgpt_login")
    monkeypatch.setattr(login, "asyncio", SimpleNamespace(sleep=AsyncMock()))

    async def doc(script):
        if "fetch('/api/auth/session'" in script:
            return {"status": 200, "json": {"accessToken": token}}
        return None

    dich_vu.page.evaluate.side_effect = doc

    async def chay():
        async with httpx.AsyncClient(transport=httpx.ASGITransport(app=dich_vu.app),
                                     base_url="http://dich-vu-gia") as client:
            r = await client.get(DUONG, headers=AUTH)
            assert r.status_code == 200
            assert r.json() == {"ok": False, "ma_loi": "khong_lay_duoc_phien"}
            assert dich_vu.mo == dich_vu.nha == [HO_SO]

    asyncio.run(chay())


@pytest.mark.parametrize("ca", ["cookie", "token", 401, 403, 409, 503, "timeout", "het_gio", "parser"])
def test_moi_loi_goi_refresh_dung_ngan_sach_khong_onboard_khi_dich_vu_loi(monkeypatch, ca):
    mdn = importlib.import_module("modules.may-dang-nhap.module")
    da_goi = []
    payload = base64.urlsafe_b64encode(json.dumps({"email": EMAIL, "exp": 4_000_000_000}).encode())
    token = f"eyJhbGciOiJIUzI1NiJ9.{payload.decode().rstrip('=')}.chu-ky-gia"

    async def tra(req):
        da_goi.append(req.url.path)
        if req.url.path == "/v1/accounts/saved":
            return httpx.Response(200, json={"ok": True})
        if not req.url.path.endswith("/refresh-jwt"):
            return httpx.Response(503)  # nếu lỡ gọi onboard, đừng poll
        if ca in ("cookie", "token"):
            return httpx.Response(200, json={"ok": True, "access_token": token})
        if ca == "timeout":
            raise httpx.ReadTimeout("timeout-gia", request=req)
        if ca == "het_gio":
            return httpx.Response(200, json={"ok": False, "ma_loi": "het_gio"})
        if ca == "parser":
            return httpx.Response(200, json={"ok": True, "access_token": "jwt.khong-base64.gia"})
        return httpx.Response(ca)

    async def chay():
        refresh = []

        async def gui(req):
            if req.url.path.endswith("/refresh-jwt"):
                refresh.append((req.url.params.get("ngan_sach"), req.extensions["timeout"]["read"]))
            return await tra(req)

        monkeypatch.setattr(mdn, "_kiem_url_dich_vu", AsyncMock(side_effect=lambda url: url))
        monkeypatch.setattr(mdn, "TransportGhimIp", lambda **_: httpx.MockTransport(gui))
        mod = mdn.Module({"tien_to": "mdn-gia"})
        mod.nap({"dich_vu_url": "https://dich-vu.example.invalid", "khoa_dich_vu": KHOA})
        if ca == "cookie":
            assert (await mod.lay_cookie("chatgpt", HO_SO))["ok"]
            assert da_goi == [DUONG]
        else:
            dong = DongDaTach(dong=1, email=EMAIL, loai="mat_khau", mat_khau=BiMatTam("mat-khau-gia"))
            dong.module_cua_tai_khoan = "chatgpt-web"
            dong.dang_nhap_bang = "truc_tiep"
            kq = await mod.dang_nhap(dong)
            assert kq.thanh_cong is (ca == "token") and not kq.can_nguoi
            if ca == "token":
                assert kq.jwt_moi["access_token"] == token
            assert da_goi == ["/v1/accounts/saved", "/v1/chatgpt/openai-nguoi/refresh-jwt"]
        assert refresh == [("45", 50)]

    asyncio.run(chay())


@pytest.mark.parametrize("ca", ["sau-30", "deadline", "cancel", "disconnect", "dong-treo"])
def test_refresh_han_nha_singleflight_va_khong_submit_muon(dich_vu, monkeypatch, ca):
    mdn = importlib.import_module("modules.may-dang-nhap.module")

    async def chay():
        loop = asyncio.get_running_loop()
        dong_ho = loop.time
        lech = 0
        monkeypatch.setattr(loop, "time", lambda: dong_ho() + lech)
        dang_doc, doc_tiep, ngat, dang_dong = (asyncio.Event() for _ in range(4))

        async def doc_cham(script):
            dang_doc.set()
            await doc_tiep.wait()
            return await dich_vu.doc(script)

        dich_vu.page.evaluate.side_effect = doc_cham

        async def app_ngat(scope, receive, send):
            da_nhan = False

            async def doc_asgi():
                nonlocal da_nhan
                if not da_nhan:
                    da_nhan = True
                    return await receive()
                # ASGITransport không tự phát disconnect trước khi có response.
                await ngat.wait()
                return {"type": "http.disconnect"}

            await dich_vu.app(scope, doc_asgi, send)

        async def gui(req):
            assert req.url.params["ngan_sach"] == "45"
            assert set(req.extensions["timeout"].values()) == {50}
            return await transport.handle_async_request(req)

        transport = httpx.ASGITransport(app=app_ngat if ca == "disconnect" else dich_vu.app)
        monkeypatch.setattr(mdn, "_kiem_url_dich_vu", AsyncMock(side_effect=lambda url: url))
        monkeypatch.setattr(mdn, "TransportGhimIp", lambda **_: httpx.MockTransport(gui))
        mod = mdn.Module({"tien_to": "mdn-gia"})
        mod.nap({"dich_vu_url": "https://dich-vu.example.invalid", "khoa_dich_vu": KHOA})

        async def dong_treo(*_, **__):
            dang_dong.set()
            await asyncio.Future()

        if ca == "dong-treo":
            dich_vu.dong.side_effect = dong_treo

        luot = asyncio.create_task(mod.lam_moi_jwt(HO_SO))
        try:
            await asyncio.wait_for(dang_doc.wait(), 1)
            async with httpx.AsyncClient(transport=httpx.ASGITransport(app=dich_vu.app),
                                         base_url="http://dich-vu-gia") as client:
                assert (await client.get(DUONG, headers=AUTH)).status_code == 409
                assert dich_vu.mo == [HO_SO]
                if ca == "cancel":
                    luot.cancel()
                    with pytest.raises(asyncio.CancelledError):
                        await luot
                elif ca == "disconnect":
                    ngat.set()
                    await asyncio.wait_for(asyncio.shield(luot), 0.5)
                    assert not luot.result()["ok"]
                elif ca == "deadline":
                    lech = 46
                    assert (await asyncio.wait_for(luot, 1))["ma_loi"] == "het_gio"
                elif ca == "dong-treo":
                    lech = 44
                    doc_tiep.set()
                    await asyncio.wait_for(dang_dong.wait(), 1)
                    lech = 49
                    assert (await asyncio.wait_for(luot, 0.5))["ok"] is True
                    dich_vu.dong.side_effect = None
                else:
                    lech = 31
                    doc_tiep.set()
                    kq = await asyncio.wait_for(luot, 1)
                    assert kq["ok"] and kq["access_token"] == dich_vu.token

                assert dich_vu.nha == [HO_SO]
                doc_tiep.set()  # cho phép đọc lần sau; lượt cũ đã nhả và không sống lại
                r = await client.get(DUONG, headers=AUTH)
                assert r.status_code == 200 and r.json()["ok"]
                assert dich_vu.mo == dich_vu.nha == [HO_SO, HO_SO]
        finally:
            if not luot.done():
                luot.cancel()
                await asyncio.gather(luot, return_exceptions=True)

    asyncio.run(chay())
