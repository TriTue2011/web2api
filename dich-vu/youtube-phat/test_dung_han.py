"""Test «DỪNG LÀ DỪNG HẲN» (5 điều) — NV153 đợt A.

1. Restart dịch vụ -> phiên không sống lại, không tự phát.
2. dong_may_chu giữa luồng -> generator dừng, không thêm request thượng nguồn.
3. /status luôn phản ánh trạng thái thật, không trả trạng thái cũ.
4. Client abort giữa luồng -> không nối lại, không thêm request, không rò task.
5. Hết 5 lần nối lại -> luồng ngắt (ngắn), KHÔNG tự phát bài kế.
"""
from __future__ import annotations

import asyncio
import os
import threading
from concurrent.futures import ThreadPoolExecutor

import httpx
import pytest
from fastapi.testclient import TestClient

import dich_vu
import server
from conftest import tieu_de_xac_thuc
from ho_tro_chung import VIDEO_ID_GIA, dat_giai_lai_stream, duong_dan_luong

TONG = 10 * 1024 * 1024  # 3 khúc 4 MiB


@pytest.fixture(scope="module")
def du_lieu():
    return os.urandom(TONG)


def _ten_thread_nen():
    return sorted(
        t.name
        for t in threading.enumerate()
        if t is not threading.main_thread() and not t.daemon
    )


# ------------------------------------------------- (1) restart: phiên không sống lại

def test_restart_phien_khong_song_lai(ung_dung):
    app, token, thu_muc = ung_dung
    h = tieu_de_xac_thuc(token)
    with TestClient(app) as c:
        tao = c.post("/api/integration/session",
                     json={"source": "youtube", "target": VIDEO_ID_GIA}, headers=h)
        assert tao.json()["session"]["state"] == "playing"
        # restart: app mới trên CÙNG thư mục dữ liệu (phiên chỉ nằm RAM)
        dich_vu._dat_lai_cho_test()
        app2 = server.tao_ung_dung(thu_muc)
        token2 = app2.state.core.integration_token
    assert token2 == token  # cùng tệp token trên đĩa
    with TestClient(app2) as c2:
        st = c2.get("/api/integration/status",
                    headers=tieu_de_xac_thuc(token2)).json()
        assert st["state"] == "idle", "phiên sống lại sau restart!"
        assert st["sessions"] == []
        assert st["session"]["state"] == "idle"


# --------------------------------- (2) dong_may_chu: ngắt luồng đang chạy ngay

def test_dong_may_chu_ngat_luong(ung_dung, monkeypatch, may_chu_gia, du_lieu):
    app, token, _ = ung_dung
    # nguồn chậm: mỗi miếng 64 KiB sleep 10ms -> khúc 4 MiB mất ~0.6 s,
    # shutdown ở 0.5 s rơi vào GIỮA khúc 1 một cách ổn định.
    may = may_chu_gia("binh_thuong", du_lieu, truyen_cham_moi_mieng=0.01)
    dat_giai_lai_stream(monkeypatch, may)
    duong = duong_dan_luong(app.state.core)

    async def _main():
        transport = httpx.ASGITransport(app=app)
        async with httpx.AsyncClient(transport=transport,
                                    base_url="http://test") as client:
            tac_vu = asyncio.create_task(client.get(duong))
            await asyncio.sleep(0.5)
            assert may.dem >= 1
            await server.dong_may_chu(app)
            dem_sau_dung = may.dem
            resp = await asyncio.wait_for(tac_vu, timeout=15)
            await asyncio.sleep(1.0)
            return resp, dem_sau_dung

    resp, dem_sau_dung = asyncio.run(_main())
    assert resp.status_code == 200
    assert 0 < len(resp.content) < TONG, "luồng không bị ngắt sau shutdown"
    assert may.dem == dem_sau_dung, "vẫn mở thêm khúc thượng nguồn sau khi dừng"
    assert len(app.state.luong_dang_chay) == 0


# -------------------------------------------- (3) /status phản ánh trạng thái thật

def test_status_luon_phai_anh_trang_thai_that(ung_dung):
    app, token, _ = ung_dung
    h = tieu_de_xac_thuc(token)
    with TestClient(app) as c:
        assert c.get("/api/integration/status", headers=h).json()["state"] == "idle"
        tao = c.post("/api/integration/session",
                     json={"source": "youtube", "target": VIDEO_ID_GIA}, headers=h)
        assert tao.json()["session"]["state"] == "playing"
        assert c.get("/api/integration/status", headers=h).json()["state"] == "playing"
        sid = tao.json()["session"]["session_id"]
        c.post("/api/integration/stop", json={"session_id": sid}, headers=h)
        # dừng xong /status phải idle ngay — không được trả trạng thái cũ
        assert c.get("/api/integration/status", headers=h).json()["state"] == "idle"


# -------------------------------------- (4) client abort: dừng ngay, không nối lại

def test_client_abort_khong_noi_lai_khong_ro(ung_dung, monkeypatch, may_chu_gia, du_lieu):
    app, token, _ = ung_dung
    may = may_chu_gia("cat_giua_khuc", du_lieu)
    dat_giai_lai_stream(monkeypatch, may)

    async def _mo_luong():
        """Dựng đúng generator mà route /api/stream trao cho StreamingResponse
        (giống hệt adapter trong proxy_stream)."""
        resolved = {"url": may.url, "headers": {"User-Agent": "test"},
                    "content_type": "audio/mp4"}
        up = await asyncio.to_thread(server._mo_khuc_don, resolved,
                                     0, server.KHUC_LUONG - 1)
        hop = {"resolved": resolved}
        vong_lap = asyncio.get_running_loop()
        bo_chay = ThreadPoolExecutor(max_workers=1)

        async def _mo_khuc(tu, den):
            ban = await vong_lap.run_in_executor(
                bo_chay, server._mo_khuc_don, hop["resolved"], tu, den)
            ban.ma_trang_thai = ban.status
            doc_goc = ban.read

            async def _doc(n):
                return await vong_lap.run_in_executor(bo_chay, doc_goc, n)

            ban.read = _doc
            return ban

        async def _giai_lai_link():
            moi = await vong_lap.run_in_executor(bo_chay, dict, hop["resolved"])
            hop["resolved"] = moi
            return moi

        return server._luong_cho_loa(app, up, _mo_khuc, _giai_lai_link,
                                     0, TONG - 1, bo_chay=bo_chay)

    async def _main():
        # làm nóng executor/thread để baseline ổn định
        gen0 = await _mo_luong()
        async for _ in gen0:
            pass
        nen_truoc = _ten_thread_nen()

        gen = await _mo_luong()
        doc = 0
        async for mieng in gen:
            doc += len(mieng)
            if doc >= 200_000:
                break
        assert doc >= 200_000
        dem_luc_abort = may.dem
        await gen.aclose()  # client ngắt giữa chừng
        await asyncio.sleep(1.0)
        # chụp số thread khi loop còn sống (sau asyncio.run executor bị dọn)
        return dem_luc_abort, nen_truoc, _ten_thread_nen()

    dem_luc_abort, nen_truoc, nen_sau = asyncio.run(_main())
    assert may.dem == dem_luc_abort, "abort rồi mà vẫn mở thêm request thượng nguồn"
    assert len(app.state.luong_dang_chay) == 0, "rò generator trong sổ luồng đang chạy"
    assert nen_sau == nen_truoc, f"rò thread nền sau abort: {nen_sau} != {nen_truoc}"


def test_phat_xong_thu_hoi_luong_nen_rieng(ung_dung, monkeypatch):
    from io import BytesIO
    from urllib.error import HTTPError

    app, _, _ = ung_dung
    core = app.state.core
    duong = duong_dan_luong(core)
    luong_mo = []
    luong_doc = []
    luong_giai = []

    class BanGia(BytesIO):
        def read(self, n):
            luong_doc.append(threading.current_thread())
            return super().read(n)

    def _giai(nguon, dich):
        luong_giai.append(threading.current_thread())
        return {"headers": {}}

    def _mo_khuc_don(resolved, tu, den):
        luong_mo.append(threading.current_thread())
        if len(luong_mo) == 2:
            raise HTTPError("https://nguon.invalid", 403, "từ chối", {}, BytesIO())
        ban = BanGia(b"abc")
        ban.status = 206
        ban.headers = {"Content-Range": "bytes 0-2/3"}
        return ban

    monkeypatch.setattr(core, "resolve_stream", _giai)
    monkeypatch.setattr(server, "_mo_khuc_don", _mo_khuc_don)
    monkeypatch.setattr(server.ro_le, "CHO_NOI_LAI", (0,) * 5)

    async def _main():
        transport = httpx.ASGITransport(app=app)
        async with httpx.AsyncClient(transport=transport,
                                    base_url="http://test") as client:
            resp = await client.get(duong)
        assert resp.content == b"abc"
        assert len(luong_mo) == 3
        assert len(luong_giai) == 2
        assert luong_doc
        nen = luong_mo[1]
        assert nen is not luong_mo[0]  # khúc thăm dò dùng bộ chạy chung
        assert nen is luong_mo[2] is luong_giai[1]
        assert all(luong is nen for luong in luong_doc)
        assert not nen.is_alive(), "luồng nền riêng còn sống sau khi phát xong"

    asyncio.run(_main())


def test_luong_416_http_error_giu_tong_va_dong_mot_lan(
    ung_dung, monkeypatch, capsys
):
    from io import BytesIO
    from unittest.mock import Mock
    from urllib.error import HTTPError

    app, _, _ = ung_dung
    core = app.state.core
    duong = duong_dan_luong(core)
    du_lieu = bytes(i % 251 for i in range(1000))
    lan_mo = []
    loi = HTTPError("https://nguon.invalid", 416, "hết tệp",
                    {"Content-Range": "bytes */1000"}, BytesIO())
    dong = Mock(wraps=loi.close)
    monkeypatch.setattr(loi, "close", dong)
    monkeypatch.setattr(core, "resolve_stream", lambda *_: {"headers": {}})
    monkeypatch.setattr(server.ro_le, "CHO_NOI_LAI", (0,) * 5)

    def _mo_khuc_don(resolved, tu, den):
        lan_mo.append((tu, den))
        if tu == 1000:
            raise loi
        ban = BytesIO(du_lieu)
        ban.status = 206
        ban.headers = {"Content-Range": "bytes 0-999/*"}
        return ban

    monkeypatch.setattr(server, "_mo_khuc_don", _mo_khuc_don)
    with TestClient(app) as c:
        resp = c.get(duong, headers={"Range": "bytes=0-1499"})
    assert resp.content == du_lieu
    assert "Content-Length" not in resp.headers, "chưa biết tổng thì không hứa số byte"
    assert lan_mo == [(0, 1499), (0, 1499), (1000, 1499)]
    dong.assert_called_once_with()
    ra = capsys.readouterr().out
    assert ra.count("luong_hoan_tat") == 1
    assert "luong_dut_noi_lai" not in ra
    assert "luong_that_bai" not in ra


def test_luong_206_chua_biet_tong_khong_lay_co_khuc_lam_co_tep(
    ung_dung, monkeypatch, capsys
):
    from io import BytesIO
    from urllib.error import HTTPError

    app, _, _ = ung_dung
    core = app.state.core
    duong = duong_dan_luong(core)
    du_lieu = b"abcdefgh"
    lan_mo = []
    monkeypatch.setattr(core, "resolve_stream", lambda *_: {"headers": {}})
    monkeypatch.setattr(server.ro_le, "CHO_NOI_LAI", (0,) * 5)

    def _mo_khuc_don(resolved, tu, den):
        lan_mo.append(tu)
        if tu == len(du_lieu):
            raise HTTPError("https://nguon.invalid", 416, "hết tệp",
                            {"Content-Range": "bytes */8"}, BytesIO())
        cuoi = min(tu + 2, den, len(du_lieu) - 1)
        doan = du_lieu[tu:cuoi + 1]
        ban = BytesIO(doan)
        ban.status = 206
        ban.headers = {"Content-Range": f"bytes {tu}-{cuoi}/*",
                       "Content-Length": str(len(doan))}
        return ban

    monkeypatch.setattr(server, "_mo_khuc_don", _mo_khuc_don)
    with TestClient(app) as c:
        resp = c.get(duong)
    assert resp.status_code == 200
    assert "Content-Length" not in resp.headers
    assert resp.content == du_lieu
    assert lan_mo == [0, 0, 3, 6, 8]
    ra = capsys.readouterr().out
    assert ra.count("luong_hoan_tat") == 1
    assert "luong_dut_noi_lai" not in ra
    assert "luong_that_bai" not in ra


@pytest.mark.parametrize("ma", [200, 206, 416])
def test_mo_lai_nguon_ngan_hon_tham_do_khong_hoan_tat(
    ung_dung, monkeypatch, capsys, ma
):
    from io import BytesIO
    from urllib.error import HTTPError

    app, _, _ = ung_dung
    core = app.state.core
    duong = duong_dan_luong(core)
    lan_mo = []
    monkeypatch.setattr(core, "resolve_stream", lambda *_: {"headers": {}})
    monkeypatch.setattr(server.ro_le, "CHO_NOI_LAI", (0,) * 5)

    def _mo_khuc_don(resolved, tu, den):
        lan_mo.append(tu)
        if len(lan_mo) == 1:
            ban = BytesIO()
            ban.headers = {"Content-Range": "bytes 0-999/1000"}
            return ban
        if ma == 416 or tu == 600:
            raise HTTPError("https://nguon.invalid", 416, "hết tệp",
                            {"Content-Range": "bytes */600"}, BytesIO())
        ban = BytesIO(b"x" * 600)
        ban.status = ma
        ban.headers = ({"Content-Length": "600"} if ma == 200 else
                       {"Content-Range": "bytes 0-599/600"})
        return ban

    monkeypatch.setattr(server, "_mo_khuc_don", _mo_khuc_don)
    with TestClient(app) as c:
        resp = c.get(duong)
    assert resp.headers["Content-Length"] == "1000"
    assert len(resp.content) < 1000
    assert len(lan_mo) == 6  # một lần thăm dò và năm lần mở lỗi
    ra = capsys.readouterr().out
    assert "luong_that_bai" in ra
    assert "luong_hoan_tat" not in ra


def test_range_vuot_cuoi_tep_cat_tieu_de_theo_tong(ung_dung, monkeypatch):
    from io import BytesIO

    app, _, _ = ung_dung
    core = app.state.core
    duong = duong_dan_luong(core)
    du_lieu = bytes(i % 251 for i in range(1000))
    monkeypatch.setattr(core, "resolve_stream", lambda *_: {"headers": {}})

    def _mo_khuc_don(resolved, tu, den):
        cuoi = min(den, len(du_lieu) - 1)
        ban = BytesIO(du_lieu[tu:cuoi + 1])
        ban.status = 206
        ban.headers = {"Content-Range": f"bytes {tu}-{cuoi}/{len(du_lieu)}"}
        return ban

    monkeypatch.setattr(server, "_mo_khuc_don", _mo_khuc_don)
    with TestClient(app) as c:
        resp = c.get(duong, headers={"Range": "bytes=300-1499"})
    assert resp.status_code == 206
    assert resp.headers["Content-Length"] == "700"
    assert resp.headers["Content-Range"] == "bytes 300-999/1000"
    assert resp.content == du_lieu[300:]


def test_range_ngoai_tep_ma_nguon_bo_qua_range_thi_tra_416(ung_dung, monkeypatch):
    from io import BytesIO

    app, _, _ = ung_dung
    core = app.state.core
    duong = duong_dan_luong(core)
    ban = BytesIO(b"x" * 1000)
    ban.status = 200
    ban.headers = {"Content-Length": "1000"}
    monkeypatch.setattr(core, "resolve_stream", lambda *_: {"headers": {}})
    monkeypatch.setattr(server, "_mo_khuc_don", lambda *_: ban)
    with TestClient(app) as c:
        resp = c.get(duong, headers={"Range": "bytes=1500-"})
    assert resp.status_code == 416
    assert resp.headers["Content-Range"] == "bytes */1000"
    assert ban.closed


def test_range_trong_tep_ma_nguon_bo_qua_range_thi_tra_502(ung_dung, monkeypatch):
    from io import BytesIO

    app, _, _ = ung_dung
    core = app.state.core
    duong = duong_dan_luong(core)
    lan_mo = []
    monkeypatch.setattr(core, "resolve_stream", lambda *_: {"headers": {}})
    monkeypatch.setattr(server.ro_le, "CHO_NOI_LAI", (0,) * 5)

    def _mo_khuc_don(resolved, tu, den):
        ban = BytesIO(b"x" * 1000)
        ban.status = 200
        ban.headers = {"Content-Length": "1000"}
        lan_mo.append((tu, ban))
        return ban

    monkeypatch.setattr(server, "_mo_khuc_don", _mo_khuc_don)
    with TestClient(app) as c:
        resp = c.get(duong, headers={"Range": "bytes=300-"})
    assert resp.status_code == 502
    assert resp.json() == {"error": "stream_unavailable"}
    assert "Content-Range" not in resp.headers
    assert [tu for tu, _ in lan_mo] == [300]
    assert lan_mo[0][1].closed


def test_luong_token_het_han_khi_giai_lai_khong_thu_tiep(
    ung_dung, monkeypatch
):
    from io import BytesIO
    from urllib.error import HTTPError

    app, _, _ = ung_dung
    core = app.state.core
    duong = duong_dan_luong(core)
    kiem_goc = server.verify_stream_token
    cac_lan_kiem = []
    lan_mo = []
    monkeypatch.setattr(core, "resolve_stream", lambda *_: {"headers": {}})
    monkeypatch.setattr(server.ro_le, "CHO_NOI_LAI", (0,) * 5)

    def _kiem(token, khoa):
        cac_lan_kiem.append(1)
        if len(cac_lan_kiem) > 1:
            raise server.InvalidStreamTokenError("hết hạn")
        return kiem_goc(token, khoa)

    def _mo_khuc_don(resolved, tu, den):
        lan_mo.append(tu)
        if len(lan_mo) > 1:
            raise HTTPError("https://nguon.invalid", 403, "từ chối", {}, BytesIO())
        ban = BytesIO()
        ban.headers = {"Content-Range": "bytes 0-999/1000"}
        return ban

    monkeypatch.setattr(server, "verify_stream_token", _kiem)
    monkeypatch.setattr(server, "_mo_khuc_don", _mo_khuc_don)
    with TestClient(app) as c:
        resp = c.get(duong)
    assert resp.content == b""
    assert lan_mo == [0, 0]
    assert len(cac_lan_kiem) == 2


def test_giai_lai_link_khong_chan_vong_lap_su_kien(ung_dung, monkeypatch):
    from io import BytesIO
    from urllib.error import HTTPError

    app, _, _ = ung_dung
    core = app.state.core
    duong = duong_dan_luong(core)
    luong_giai = []
    lan_mo = []

    def _giai(nguon, dich):
        luong_giai.append(threading.get_ident())
        return {"headers": {}}

    def _mo_khuc_don(resolved, tu, den):
        lan_mo.append(tu)
        if len(lan_mo) == 2:
            raise HTTPError("https://nguon.invalid", 403, "từ chối", {}, BytesIO())
        ban = BytesIO(b"abc")
        ban.status = 206
        ban.headers = {"Content-Range": "bytes 0-2/3"}
        return ban

    monkeypatch.setattr(core, "resolve_stream", _giai)
    monkeypatch.setattr(server, "_mo_khuc_don", _mo_khuc_don)
    monkeypatch.setattr(server.ro_le, "CHO_NOI_LAI", (0,) * 5)

    async def _main():
        luong_vong_lap = threading.get_ident()
        transport = httpx.ASGITransport(app=app)
        async with httpx.AsyncClient(transport=transport,
                                    base_url="http://test") as client:
            resp = await client.get(duong)
        assert resp.content == b"abc"
        assert len(luong_giai) == 2
        assert luong_giai[1] != luong_vong_lap

    asyncio.run(_main())


def test_huy_luc_giai_lai_link_khong_chan_yeu_cau_khac(ung_dung, monkeypatch):
    from io import BytesIO
    from urllib.error import HTTPError

    app, token, _ = ung_dung
    core = app.state.core
    duong = duong_dan_luong(core)
    cho_giai = threading.Event()
    da_giai_xong = threading.Event()
    lan_mo = []

    def _mo_khuc_don(resolved, tu, den):
        lan_mo.append(tu)
        if len(lan_mo) > 1:
            raise HTTPError("https://nguon.invalid", 403, "từ chối", {}, BytesIO())
        ban = BytesIO(b"abc")
        ban.status = 206
        ban.headers = {"Content-Range": "bytes 0-2/3"}
        return ban

    monkeypatch.setattr(server, "_mo_khuc_don", _mo_khuc_don)

    async def _main():
        vong_lap = asyncio.get_running_loop()
        dang_giai = asyncio.Event()

        def _giai(nguon, dich):
            if lan_mo:
                vong_lap.call_soon_threadsafe(dang_giai.set)
                cho_giai.wait(timeout=5)
                da_giai_xong.set()
            return {"headers": {}}

        monkeypatch.setattr(core, "resolve_stream", _giai)
        transport = httpx.ASGITransport(app=app)
        async with httpx.AsyncClient(transport=transport,
                                    base_url="http://test") as client:
            phat = asyncio.create_task(client.get(duong))
            try:
                await asyncio.wait_for(dang_giai.wait(), timeout=3)
                phat.cancel()
                with pytest.raises(asyncio.CancelledError):
                    await phat
                resp = await client.get("/api/integration/health",
                                        headers=tieu_de_xac_thuc(token))
                assert resp.status_code == 200
                assert not da_giai_xong.is_set(), "vòng lặp bị chặn tới khi giải xong"
                assert not app.state.luong_dang_chay
                assert lan_mo == [0, 0]
            finally:
                cho_giai.set()

    asyncio.run(_main())


# ------------------------------- (5) hết 5 lần: ngắt luồng, không phát bài kế

def test_het_5_lan_ngat_luong_khong_phat_bai_ke(
    ung_dung, monkeypatch, may_chu_gia, du_lieu, capsys
):
    app, token, _ = ung_dung
    may = may_chu_gia("qua_5_lan", du_lieu)
    dat_giai_lai_stream(monkeypatch, may)
    dem = {"giai": 0}
    giai_goc = dich_vu.resolve_youtube_audio

    def _dem_giai(*args, **kwargs):
        dem["giai"] += 1
        return giai_goc(*args, **kwargs)

    monkeypatch.setattr(dich_vu, "resolve_youtube_audio", _dem_giai)
    duong = duong_dan_luong(app.state.core)

    async def _main():
        transport = httpx.ASGITransport(app=app)
        async with httpx.AsyncClient(transport=transport,
                                    base_url="http://test") as client:
            return await client.get(duong)

    resp = asyncio.run(_main())
    assert resp.status_code == 200
    assert len(resp.content) < TONG, "hết cách cứu mà luồng vẫn đủ — phải NGẮN"
    assert dem["giai"] == 1, f"tự giải thêm luồng {dem['giai'] - 1} lần sau khi hỏng"
    ra = capsys.readouterr().out
    assert "luong_that_bai" in ra



# ---------------- W2A-SUA-VA-41 vòng soát 09:03: abort đóng generator trong

def test_abort_dong_generator_ro_le_truoc_khi_go_so_luong():
    """Đóng generator ngoài phải đợi aclose() của rơ-le trong: bản thượng
    nguồn được đóng ngay, không chờ finalizer của event loop."""
    from types import SimpleNamespace

    class BanGia:
        def __init__(self):
            self.ma_trang_thai = 206
            self.headers = {"Content-Range": f"bytes 0-{TONG - 1}/{TONG}"}
            self.loai_loi_403_410 = False
            self.da_dong = False
            self._vi_tri = 0

        def read(self, n):
            mieng = bytes(min(n, 100_000))
            self._vi_tri += len(mieng)
            return mieng

        def close(self):
            self.da_dong = True

    ban = BanGia()
    app = SimpleNamespace(state=SimpleNamespace(
        luong_dang_chay=set(), dang_dung=False))
    up = SimpleNamespace(close=lambda: None)

    async def _main():
        gen = server._luong_cho_loa(
            app, up, lambda tu, den: ban, lambda: None, 0, TONG - 1)
        mieng_dau = await gen.__anext__()
        assert mieng_dau
        await gen.aclose()  # client abort giữa chừng
        return ban.da_dong, len(app.state.luong_dang_chay)

    da_dong, con_trong_so = asyncio.run(_main())
    assert da_dong, "generator rơ-le trong chưa đóng khi abort"
    assert con_trong_so == 0
