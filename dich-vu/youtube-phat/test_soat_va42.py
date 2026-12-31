"""Bài thử soát g022/VA-42: mỗi bài đỏ khi bỏ bản sửa tương ứng.

Tự dựng ứng dụng và lõi giả (không dựa helper của tệp thử khác) để
kiểm đúng đường HTTP/hàm mà bản sửa chạm vào.
"""

import asyncio
import json
import select
import signal
import socket
import subprocess
import sys
import threading
import time
from http.client import IncompleteRead
from pathlib import Path
from types import SimpleNamespace
from urllib.error import HTTPError

import httpx
import pytest
from fastapi import FastAPI

sys.path.insert(0, str(Path(__file__).resolve().parent))

import server  # noqa: E402
from session import PlaybackSession  # noqa: E402

TOKEN = "token-gia-0001"
AUTH = {"Authorization": f"Bearer {TOKEN}"}


class LoiMoKhucGia(Exception):
    def __init__(self, tin="", ma_trang_thai=None):
        super().__init__(tin)
        self.ma_trang_thai = ma_trang_thai


class LoiNguonGia(Exception):
    pass


class CoreGia:
    integration_token = TOKEN

    def __init__(self):
        self.goi_stop = []
        self.goi_ke = []
        self.goi_truoc = []
        self.quen = []
        self.giai = [{"url": "https://nguon.test/bai.mp4", "headers": {},
                      "content_type": "audio/mp4", "duration": 180}]
        self.phien = PlaybackSession()
        # Cùng tên thuộc tính với PlayerCore thật để route đi đúng dây.
        self.playback_session = self.phien
        self.ket_qua_tim = {
            "a": [{"id": "x", "title": "X"}, {"id": "y", "title": "Y"}],
            "b": [{"id": "x", "title": "X"}, {"id": "z", "title": "Z"}],
            "c": [{"id": "p", "title": "P"}, {"id": "q", "title": "Q"}],
        }

    def search(self, source, query, limit):
        return self.ket_qua_tim[query]

    def record_session(self, source, target, output_entity_ids=None,
                       media_content_type="", volume_level=None,
                       session_id=None, controller="", auto_advance=True,
                       playlist_id=None):
        # Chữ ký khớp PlayerCore thật: không search_id, không **kw nuốt
        # tham số lạ — route truyền thừa là TypeError ngay như thật.
        return self.phien.start(
            source, target, fallback_item={"id": target, "title": target},
            output_entity_ids=output_entity_ids,
            media_content_type=media_content_type,
            volume_level=volume_level, session_id=session_id,
            controller=controller, auto_advance=auto_advance)

    def get_sessions(self):
        return {"state": "idle", "item": None}, []

    def load_history(self):
        return []

    def stop(self, expected_revision=None, session_id=None):
        self.goi_stop.append((expected_revision, session_id))
        return {"stopped": True, "session": {"state": "idle"}}

    def bai_ke(self, session_id=None):
        self.goi_ke.append(session_id)
        return {"session_id": session_id, "item": {"id": "bai-ke"}}

    def bai_truoc(self, session_id=None):
        self.goi_truoc.append(session_id)
        return {"session_id": session_id, "item": {"id": "bai-truoc"}}

    def resolve_stream(self, source, target):
        return self.giai[min(len(self.quen), len(self.giai) - 1)]

    def forget_stream(self, source, target):
        self.quen.append((source, target))


def ung_dung(core=None):
    app = FastAPI()
    app.state.core = core or CoreGia()
    app.state.cau_hinh = SimpleNamespace(url_lan="")
    app.state.luong_dang_chay = set()
    app.state.dang_dung = False
    server._dang_ky_routes(app)
    server._dang_ky_stream(app)
    return app


def chay(coro):
    return asyncio.run(coro)


async def goi_chunked(app, duong, payload):
    async def than():
        yield json.dumps(payload).encode()

    async with httpx.AsyncClient(
            transport=httpx.ASGITransport(app=app),
            base_url="http://test") as khach:
        # Thân dạng generator không có Content-Length (chunked).
        return await khach.post(duong, content=than(), headers={
            **AUTH, "Content-Type": "application/json"})


async def goi(app, phuong_thuc, duong, **kw):
    async with httpx.AsyncClient(
            transport=httpx.ASGITransport(app=app),
            base_url="http://test", follow_redirects=False) as khach:
        return await khach.request(phuong_thuc, duong, **kw)


# ── A2/B1: thân chunked không Content-Length ─────────────────────────

def test_stop_chunked_chi_dung_phien_neu_trong_than():
    core = CoreGia()
    r = chay(goi_chunked(ung_dung(core), "/api/integration/stop",
                         {"session_id": "phong-ngu"}))
    assert r.status_code == 200, r.text
    assert core.goi_stop == [(None, "phong-ngu")]


def test_next_chunked_chi_chuyen_phien_neu_trong_than():
    core = CoreGia()
    r = chay(goi_chunked(ung_dung(core), "/api/integration/next",
                         {"session_id": "phong-ngu"}))
    assert r.status_code == 200, r.text
    assert core.goi_ke == ["phong-ngu"]


@pytest.mark.parametrize("duong", [
    "/api/integration/stop", "/api/integration/next", "/api/integration/prev"])
def test_than_toan_khoang_trang_tra_400_khong_doi_phien(duong):
    core = CoreGia()
    r = chay(goi(ung_dung(core), "POST", duong, content=b"   ",
                 headers={**AUTH, "Content-Type": "application/json"}))
    assert r.status_code == 400, r.text
    assert core.goi_stop == [] and core.goi_ke == [] and core.goi_truoc == []


# ── A3: ID tự sinh không trùng ID khách đã đặt ───────────────────────

def test_id_tu_sinh_khong_trung_s2_khach_da_dat():
    phien = PlaybackSession()
    phien.start("youtube", "x", fallback_item={"id": "x", "title": "X"},
                output_entity_ids=["media_player.phong_khach"],
                session_id="s2")
    moi = phien.start("youtube", "y",
                      fallback_item={"id": "y", "title": "Y"},
                      output_entity_ids=["media_player.phong_ngu"])
    assert moi["session_id"] != "s2"
    assert phien.snapshot("s2")["item"]["id"] == "x"


# ── A4: hàng đợi theo lượt tìm ───────────────────────────────────────

def _chon_x_roi_bai_ke(cac_luot_tim):
    phien = PlaybackSession()
    ma_dau = None
    for luot in cac_luot_tim:
        ma = phien.remember_search(
            "youtube", [{"id": i, "title": i.upper()} for i in luot])
        ma_dau = ma_dau or ma
    ss = phien.start("youtube", "x", fallback_item={"id": "x", "title": "X"},
                     output_entity_ids=["media_player.phong_khach"],
                     search_id=ma_dau)
    return phien.advance(1, ss["session_id"])["item"]["id"]


def test_hai_luot_tim_co_ma_rieng_qua_http():
    core = CoreGia()
    app = ung_dung(core)

    async def _main():
        ma = {}
        for q in ("a", "b", "c"):
            r = await goi(app, "GET", f"/api/integration/search?q={q}",
                          headers=AUTH)
            assert r.status_code == 200, r.text
            ma[q] = r.json()["search_id"]
        assert len({ma["a"], ma["b"], ma["c"]}) == 3
        hang = {}
        for q, loa in (("a", "media_player.phong_khach"),
                       ("b", "media_player.phong_ngu")):
            r = await goi(app, "POST", "/api/integration/session", headers=AUTH,
                          json={"source": "youtube", "target": "x",
                                "output_entity_ids": [loa],
                                "search_id": ma[q]})
            assert r.status_code == 200, r.text
            hang[q] = [i["id"] for i in r.json()["session"]["queue"]["items"]]
        return hang

    # Lượt [P, Q] chen giữa không làm A/B lấy nhầm hàng đợi của nhau.
    assert chay(_main()) == {"a": ["x", "y"], "b": ["x", "z"]}


def test_hai_luot_cung_id_khac_tieu_de_qua_http():
    core = CoreGia()
    core.ket_qua_tim["b"] = [{"id": "x", "title": "X"},
                            {"id": "y", "title": "Y mới"}]
    core.bai_ke = lambda sid: core.phien.advance(1, sid)
    app = ung_dung(core)

    async def _main():
        ma = {}
        for q in ("a", "b"):
            r = await goi(app, "GET", f"/api/integration/search?q={q}",
                          headers=AUTH)
            assert r.status_code == 200, r.text
            ma[q] = r.json()["search_id"]
        assert ma["a"] != ma["b"]
        for q, tieu_de in (("a", "Y"), ("b", "Y mới")):
            r = await goi(app, "POST", "/api/integration/session", headers=AUTH,
                          json={"source": "youtube", "target": "x",
                                "search_id": ma[q]})
            assert r.status_code == 200, r.text
            r = await goi(app, "POST", "/api/integration/next", headers=AUTH,
                          json={"session_id": r.json()["session"]["session_id"]})
            assert r.status_code == 200, r.text
            assert r.json()["item"]["title"] == tieu_de

    chay(_main())


def test_search_tra_dung_ma_core_da_luu_mot_lan_qua_http():
    core = CoreGia()
    tim_goc = core.search
    cac_ma = []

    def tim(source, query, limit):
        items = tim_goc(source, query, limit)
        cac_ma.append(core.phien.remember_search(source, items))
        return items

    core.search = tim
    app = ung_dung(core)

    async def _main():
        for _ in range(8):
            r = await goi(app, "GET", "/api/integration/search?q=a", headers=AUTH)
            assert r.status_code == 200, r.text
            assert r.json()["search_id"] == cac_ma[-1]
        assert len(set(cac_ma)) == 8
        # Tám lượt vẫn vừa bộ nhớ nếu mỗi lượt chỉ lưu một lần.
        r = await goi(app, "POST", "/api/integration/session", headers=AUTH,
                      json={"source": "youtube", "target": "x",
                            "search_id": cac_ma[0]})
        assert r.status_code == 200, r.text
        assert [bai["id"] for bai in r.json()["session"]["queue"]["items"]] == ["x", "y"]

    chay(_main())


async def _tim_va_mo_cung_loa(app, luot, co_ma=True):
    r = await goi(app, "GET", f"/api/integration/search?q={luot}", headers=AUTH)
    assert r.status_code == 200, r.text
    than = {"source": "youtube", "target": "x",
            "output_entity_ids": ["media_player.phong_khach"]}
    if co_ma:
        than["search_id"] = r.json()["search_id"]
    r = await goi(app, "POST", "/api/integration/session", headers=AUTH, json=than)
    assert r.status_code == 200, r.text
    return r.json()["session"]


def test_cung_loa_doi_luot_tim_qua_http():
    core = CoreGia()
    core.bai_ke = lambda sid: core.phien.advance(1, sid)
    app = ung_dung(core)

    async def _main():
        a = await _tim_va_mo_cung_loa(app, "a")
        b = await _tim_va_mo_cung_loa(app, "b")
        assert a["session_id"] == b["session_id"]
        r = await goi(app, "POST", "/api/integration/next", headers=AUTH,
                      json={"session_id": b["session_id"]})
        assert r.status_code == 200, r.text
        assert r.json()["item"]["id"] == "z"

    chay(_main())


def test_hai_luot_xen_ke_khong_gan_hang_doi_sau_khi_tao_phien():
    core = CoreGia()
    core.bai_ke = lambda sid: core.phien.advance(1, sid)
    app = ung_dung(core)
    ghi_goc = core.record_session
    da_tao = [threading.Event(), threading.Event()]
    cho_tra = [threading.Event(), threading.Event()]

    def ghi_cham(*args, **kwargs):
        ss = ghi_goc(*args, **kwargs)
        i = ss["revision"] - 1
        da_tao[i].set()
        assert cho_tra[i].wait(5)
        return ss

    core.record_session = ghi_cham

    async def _main():
        a = asyncio.create_task(_tim_va_mo_cung_loa(app, "a"))
        try:
            assert await asyncio.to_thread(da_tao[0].wait, 2)
            b = asyncio.create_task(_tim_va_mo_cung_loa(app, "b"))
            assert await asyncio.to_thread(da_tao[1].wait, 2)
            # Cả hai đã tạo phiên; cho lượt đầu trả về trước lượt sau.
            cho_tra[0].set()
            dau = await a
        finally:
            for su_kien in cho_tra:
                su_kien.set()
        sau = await b
        assert dau["session_id"] == sau["session_id"]
        assert dau["revision"] < sau["revision"]
        assert [bai["id"] for bai in dau["queue"]["items"]] == ["x", "y"]
        r = await goi(app, "POST", "/api/integration/next", headers=AUTH,
                      json={"session_id": sau["session_id"]})
        assert r.status_code == 200, r.text
        assert r.json()["item"]["id"] == "z"

    chay(_main())


def test_khach_cu_khong_gui_ma_giu_hang_doi_phien_qua_http():
    core = CoreGia()
    core.bai_ke = lambda sid: core.phien.advance(1, sid)
    app = ung_dung(core)

    async def _main():
        dau = await _tim_va_mo_cung_loa(app, "a", co_ma=False)
        assert [bai["id"] for bai in dau["queue"]["items"]] == ["x", "y"]
        # Tìm [P, Q] nhưng vẫn ghi lại X trên cùng loa.
        ss = await _tim_va_mo_cung_loa(app, "c", co_ma=False)
        assert ss["session_id"] == dau["session_id"]
        r = await goi(app, "POST", "/api/integration/next", headers=AUTH,
                      json={"session_id": ss["session_id"]})
        assert r.status_code == 200, r.text
        assert r.json()["item"]["id"] == "y"

    chay(_main())


def test_khach_cu_phien_moi_chi_dung_luot_tim_gan_nhat():
    app = ung_dung(CoreGia())

    async def _main():
        async def mo(phong):
            r = await goi(app, "POST", "/api/integration/session", headers=AUTH,
                          json={"source": "youtube", "target": "x",
                                "output_entity_ids": [f"media_player.{phong}"]})
            assert r.status_code == 200, r.text
            return [bai["id"] for bai in r.json()["session"]["queue"]["items"]]

        await goi(app, "GET", "/api/integration/search?q=b", headers=AUTH)
        assert await mo("phong_ngu") == ["x", "z"]
        # Lượt gần nhất [P, Q] không có X: không lục lượt cũ của người khác.
        await goi(app, "GET", "/api/integration/search?q=c", headers=AUTH)
        assert await mo("phong_khach") == ["x"]

    chay(_main())


def test_hai_luot_tim_qua_core_that_search_session_next(tmp_path):
    # Giả core.search; record_session, playback_session và bai_ke là thật.
    # Hai lượt [X, Y] và [X, Z] chọn cùng X thì bài kế phải theo đúng lượt.
    import dich_vu

    core = dich_vu.tao_core(str(tmp_path))
    x, y, z = "xxxxxxxxxx1", "yyyyyyyyyy1", "zzzzzzzzzz1"
    ket_qua = {
        "a": [{"id": x, "title": "X"}, {"id": y, "title": "Y"}],
        "b": [{"id": x, "title": "X"}, {"id": z, "title": "Z"}],
    }
    core.search = lambda source, query, limit: ket_qua[query]
    app = ung_dung(core)
    auth = {"Authorization": f"Bearer {core.integration_token}"}

    async def _main():
        ma = {}
        for q in ("a", "b"):
            r = await goi(app, "GET", f"/api/integration/search?q={q}",
                          headers=auth)
            assert r.status_code == 200, r.text
            assert r.json()["total"] == 2
            ma[q] = r.json()["search_id"]
        assert ma["a"] != ma["b"]
        bai_ke = {}
        for q, loa in (("a", "media_player.phong_khach"),
                       ("b", "media_player.phong_ngu")):
            r = await goi(app, "POST", "/api/integration/session",
                          headers=auth,
                          json={"source": "youtube", "target": x,
                                "output_entity_ids": [loa],
                                "search_id": ma[q]})
            assert r.status_code == 200, r.text
            sid = r.json()["session"]["session_id"]
            r = await goi(app, "POST", "/api/integration/next",
                          headers=auth, json={"session_id": sid})
            assert r.status_code == 200, r.text
            bai_ke[q] = r.json()["item"]["id"]
        # POST session không kèm search_id cũng không được TypeError.
        r = await goi(app, "POST", "/api/integration/session",
                      headers=auth,
                      json={"source": "youtube", "target": x,
                            "output_entity_ids": ["media_player.phong_khach"]})
        assert r.status_code == 200, r.text
        return bai_ke

    assert chay(_main()) == {"a": y, "b": z}


def test_luot_moi_khong_chua_bai_thi_giu_hang_doi_cu():
    # Tìm [X, Y] rồi [P, Q], chọn X theo mã lượt đầu thì bài kế vẫn là Y.
    assert _chon_x_roi_bai_ke([["x", "y"], ["p", "q"]]) == "y"


def test_cung_loa_chon_luot_tim_moi_thi_doi_hang_doi():
    phien = PlaybackSession()
    loa = ["media_player.phong_khach"]
    ma_a = phien.remember_search("youtube", [{"id": "x"}, {"id": "y"}])
    ma_b = phien.remember_search("youtube", [{"id": "x"}, {"id": "z"}])
    a = phien.start("youtube", "x", fallback_item={"id": "x"},
                    output_entity_ids=loa, search_id=ma_a)
    b = phien.start("youtube", "x", fallback_item={"id": "x"},
                    output_entity_ids=loa, search_id=ma_b)
    assert a["session_id"] == b["session_id"]
    assert phien.advance(1, b["session_id"])["item"]["id"] == "z"


@pytest.mark.parametrize("ma_sai", ["khong-ton-tai", "khong-co-x"])
def test_ma_luot_tim_khong_khop_khong_lay_hang_doi_cu(ma_sai):
    phien = PlaybackSession()
    loa = ["media_player.phong_khach"]
    ma = phien.remember_search("youtube", [{"id": "x"}, {"id": "y"}])
    phien.remember_search("youtube", [{"id": "p"}, {"id": "q"}],
                          search_id="khong-co-x")
    phien.start("youtube", "x", fallback_item={"id": "x"},
                output_entity_ids=loa, search_id=ma)
    ss = phien.start("youtube", "x", fallback_item={"id": "x"},
                     output_entity_ids=loa, search_id=ma_sai)
    assert [bai["id"] for bai in ss["queue"]["items"]] == ["x"]
    with pytest.raises(ValueError, match="het_hang_doi"):
        phien.advance(1, ss["session_id"])


# ── Hạ tầng giả cho đường luồng ──────────────────────────────────────

class ThuongNguonGia:
    def __init__(self, tong=1_000_000, du_lieu=b"", dau=0, den=None):
        self.status = 206
        self.headers = {
            "Content-Type": "audio/mp4",
            "Content-Range": f"bytes {dau}-{den if den is not None else tong - 1}/{tong}",
        }
        self._du_lieu = du_lieu
        self._vi_tri = 0

    def read(self, n=-1):
        if n is None or n < 0:
            n = len(self._du_lieu) - self._vi_tri
        mieng = self._du_lieu[self._vi_tri:self._vi_tri + n]
        self._vi_tri += len(mieng)
        return mieng

    def close(self):
        pass

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        return False


def ro_le_gia(than):
    async def luong(mo_khuc, dau, cuoi, **kw):
        yield than(dau, cuoi)

    return SimpleNamespace(luong_chiu_loi=luong, LoiMoKhuc=LoiMoKhucGia,
                           LoiNguonKhongCuuDuoc=LoiNguonGia)


@pytest.fixture
def luong_gia(monkeypatch):
    core = CoreGia()
    monkeypatch.setattr(server, "verify_stream_token",
                        lambda token, khoa: ("youtube", "bai-1"))
    monkeypatch.setattr(server, "ro_le",
                        ro_le_gia(lambda dau, cuoi: b"x" * (cuoi - dau + 1)))
    return core


# ── A6/B5: Range vượt cuối tệp ───────────────────────────────────────

def test_range_vuot_cuoi_tep_duoc_kep_ca_hai_header(luong_gia, monkeypatch):
    monkeypatch.setattr(server, "_mo_khuc_don",
                        lambda resolved, tu, den: ThuongNguonGia(dau=tu, den=den))
    r = chay(goi(ung_dung(luong_gia), "GET", "/api/stream/token-gia",
                 headers={"Range": "bytes=0-4194303"}))
    assert r.status_code == 206, r.text
    assert r.headers["content-range"] == "bytes 0-999999/1000000"
    assert r.headers["content-length"] == "1000000"
    assert len(r.content) == 1_000_000


def test_range_dau_ngoai_tep_tra_416(luong_gia, monkeypatch):
    monkeypatch.setattr(server, "_mo_khuc_don",
                        lambda resolved, tu, den: ThuongNguonGia(dau=tu, den=999_999))
    r = chay(goi(ung_dung(luong_gia), "GET", "/api/stream/token-gia",
                 headers={"Range": "bytes=1000000-"}))
    assert r.status_code == 416
    assert r.headers["content-range"] == "bytes */1000000"


# ── A7/B8 + A8: HLS giữ ?t=, HEAD .m3u8 như GET ──────────────────────

def _gia_muc_luc(monkeypatch):
    def xac_minh(token, khoa):
        if token != "token-gia":
            raise server.InvalidStreamTokenError("invalid_stream_token")
        return "youtube", "bai-1"

    monkeypatch.setattr(server, "verify_stream_token", xac_minh)
    monkeypatch.setattr(server, "urlopen",
                        lambda req, timeout=None: ThuongNguonGia(du_lieu=b"muc-luc"))
    monkeypatch.setattr(
        server, "doc_muc_luc_mp4",
        lambda buf: (100, [(100, 10, 60.0), (110, 10, 60.0), (120, 10, 60.0)]))
    monkeypatch.setattr(
        server, "danh_sach_hls",
        lambda khoi, khuc, url: f"{khoi}:{khuc[0][0]}:{len(khuc)}")


def test_chuyen_hls_giu_vi_tri_tua(luong_gia):
    r = chay(goi(ung_dung(luong_gia), "GET", "/api/stream/token-gia?t=90",
                 headers={"User-Agent": "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0)"}))
    assert r.status_code == 302
    assert r.headers["location"].endswith("/api/stream/token-gia.m3u8?t=90")


def test_danh_sach_hls_bat_dau_dung_khuc_tua(luong_gia, monkeypatch):
    _gia_muc_luc(monkeypatch)
    r = chay(goi(ung_dung(luong_gia), "GET", "/api/stream/token-gia.m3u8?t=90"))
    assert r.status_code == 200, r.text
    # Giây 90 nằm ở khúc thứ hai (offset 110), còn hai khúc.
    assert r.text == "100:110:2"


def test_head_m3u8_cung_ma_voi_get(luong_gia, monkeypatch):
    _gia_muc_luc(monkeypatch)
    app = ung_dung(luong_gia)
    get_r = chay(goi(app, "GET", "/api/stream/token-gia.m3u8"))
    head_r = chay(goi(app, "HEAD", "/api/stream/token-gia.m3u8"))
    assert get_r.status_code == 200
    assert head_r.status_code == get_r.status_code
    assert head_r.headers["content-type"].startswith("application/vnd.apple.mpegurl")
    assert head_r.headers["content-length"] == str(len(get_r.content))
    assert head_r.content == b""


# ── B2: ?t= của MP4 cắt mảnh tự chứa ─────────────────────────────────

def test_tua_mp4_than_bat_dau_bang_doan_khoi_tao(luong_gia, monkeypatch):
    du_lieu = b"I" * 100 + b"A" * 10 + b"B" * 890

    async def offset(resolved, giay):
        return 110, 100

    monkeypatch.setattr(server, "_offset_va_khoi_theo_giay", offset)
    monkeypatch.setattr(
        server, "_mo_khuc_don",
        lambda resolved, tu, den: ThuongNguonGia(
            tong=len(du_lieu), du_lieu=du_lieu[tu:(den + 1 if den is not None else None)],
            dau=tu, den=den))
    monkeypatch.setattr(server, "ro_le",
                        ro_le_gia(lambda dau, cuoi: du_lieu[dau:cuoi + 1]))
    r = chay(goi(ung_dung(luong_gia), "GET", "/api/stream/token-gia?t=90"))
    assert r.status_code == 200, r.text
    assert r.content.startswith(b"I" * 100)
    assert r.headers["accept-ranges"] == "none"
    assert r.headers["content-length"] == str(len(r.content)) == "990"


def test_tua_doc_thieu_doan_khoi_tao_tra_502_dong_ca_hai_nguon(luong_gia, monkeypatch):
    _gia_muc_luc(monkeypatch)
    da_dong = []

    class DoanKhoiThieu(ThuongNguonGia):
        def read(self, n=-1):
            raise IncompleteRead(b"I" * 20, 80)

    def mo_khuc(resolved, tu, den):
        ban = DoanKhoiThieu() if tu == 0 else ThuongNguonGia(dau=tu)
        ban.close = lambda: da_dong.append(tu)
        return ban

    monkeypatch.setattr(server, "_mo_khuc_don", mo_khuc)
    r = chay(goi(ung_dung(luong_gia), "GET", "/api/stream/token-gia?t=90"))
    assert r.status_code == 502
    assert r.json() == {"error": "stream_unavailable"}
    assert sorted(da_dong) == [0, 110]


def test_head_va_get_cung_url_tua_cung_metadata(luong_gia, monkeypatch):
    du_lieu = b"I" * 100 + b"A" * 10 + b"B" * 890

    async def offset(resolved, giay):
        return 110, 100

    monkeypatch.setattr(server, "_offset_va_khoi_theo_giay", offset)
    monkeypatch.setattr(
        server, "_mo_khuc_don",
        lambda resolved, tu, den: ThuongNguonGia(
            tong=len(du_lieu), du_lieu=du_lieu[tu:(den + 1 if den is not None else None)],
            dau=tu, den=den))
    monkeypatch.setattr(
        server, "urlopen",
        lambda req, timeout=None: ThuongNguonGia(tong=len(du_lieu), dau=0, den=0))
    monkeypatch.setattr(server, "ro_le",
                        ro_le_gia(lambda dau, cuoi: du_lieu[dau:cuoi + 1]))
    app = ung_dung(luong_gia)
    get_r = chay(goi(app, "GET", "/api/stream/token-gia?t=90"))
    head_r = chay(goi(app, "HEAD", "/api/stream/token-gia?t=90"))
    assert head_r.status_code == get_r.status_code == 200
    assert head_r.headers["content-length"] == get_r.headers["content-length"] == "990"
    assert head_r.headers["accept-ranges"] == get_r.headers["accept-ranges"] == "none"
    assert head_r.content == b""


def test_head_va_get_tua_khong_sidx_cung_khoang_byte(luong_gia, monkeypatch):
    def mo(req, timeout=None):
        return ThuongNguonGia(tong=1000, du_lieu=b"khong-co-sidx")

    monkeypatch.setattr(server, "urlopen", mo)
    app = ung_dung(luong_gia)
    duong = "/api/stream/token-gia?t=90"
    head_r = chay(goi(app, "HEAD", duong))
    get_r = chay(goi(app, "GET", duong))
    assert head_r.status_code == get_r.status_code == 206
    assert head_r.headers["content-range"] == get_r.headers["content-range"] == "bytes 500-999/1000"
    assert head_r.headers["content-length"] == get_r.headers["content-length"] == "500"
    assert head_r.headers["accept-ranges"] == get_r.headers["accept-ranges"] == "bytes"
    assert head_r.content == b""
    assert len(get_r.content) == 500


def test_tua_doc_muc_luc_het_han_van_phat_theo_thoi_luong(monkeypatch):
    core = CoreGia()
    du_lieu = b"A" * 500 + b"B" * 500
    cac_khoang = []

    class MucLucCham(ThuongNguonGia):
        def read(self, n=-1):
            raise TimeoutError

    def mo(req, timeout=None):
        khoang = req.get_header("Range")
        cac_khoang.append(khoang)
        if khoang == f"bytes=0-{server._DAU_MUC_LUC - 1}":
            return MucLucCham()
        if khoang == "bytes=0-0":
            return ThuongNguonGia(tong=1000, du_lieu=du_lieu[:1], den=0)
        assert khoang.startswith("bytes=500-")
        return ThuongNguonGia(tong=1000, du_lieu=du_lieu[500:], dau=500)

    monkeypatch.setattr(server, "verify_stream_token",
                        lambda token, khoa: ("youtube", "bai-1"))
    monkeypatch.setattr(server, "urlopen", mo)
    r = chay(goi(ung_dung(core), "GET", "/api/stream/token-gia?t=90"))
    assert r.status_code == 206, r.text
    assert r.headers["content-range"] == "bytes 500-999/1000"
    assert r.headers["content-length"] == "500"
    assert r.content == du_lieu[500:]
    assert cac_khoang[:2] == [f"bytes=0-{server._DAU_MUC_LUC - 1}", "bytes=0-0"]
    assert core.quen == []


def test_get_range_thang_vi_tri_tua_head_bo_qua_range(luong_gia, monkeypatch):
    monkeypatch.setattr(server, "urlopen",
                        lambda req, timeout=None: ThuongNguonGia(tong=1000))
    app = ung_dung(luong_gia)
    r = chay(goi(app, "GET", "/api/stream/token-gia?t=90", headers={"Range": "bytes=20-39"}))
    assert r.status_code == 206
    assert r.headers["content-range"] == "bytes 20-39/1000"
    assert len(r.content) == 20
    r = chay(goi(app, "HEAD", "/api/stream/token-gia", headers={"Range": "bytes=20-39"}))
    assert r.headers["content-length"] == "1000"
    assert r.content == b""


def test_403_lay_doan_khoi_tao_khong_chan_status(luong_gia, monkeypatch):
    du_lieu = b"I" * 100 + b"A" * 10 + b"B" * 890
    dem_khoi = {"n": 0}

    async def offset(resolved, giay):
        return 110, 100

    def mo_khuc(resolved, tu, den):
        if tu == 0:
            dem_khoi["n"] += 1
            if dem_khoi["n"] == 1:
                raise _loi_403("https://nguon.test/bai.mp4")
        return ThuongNguonGia(
            tong=len(du_lieu), du_lieu=du_lieu[tu:(den + 1 if den is not None else None)],
            dau=tu, den=den)

    giai_goc = luong_gia.resolve_stream
    bat_dau_giai = threading.Event()
    cho_giai_xong = threading.Event()
    da_giai_xong = threading.Event()

    def giai_cham(source, target):
        if luong_gia.quen:
            bat_dau_giai.set()
            cho_giai_xong.wait(timeout=1)
            da_giai_xong.set()
        return giai_goc(source, target)

    luong_gia.resolve_stream = giai_cham
    monkeypatch.setattr(server, "_offset_va_khoi_theo_giay", offset)
    monkeypatch.setattr(server, "_mo_khuc_don", mo_khuc)
    monkeypatch.setattr(server, "ro_le",
                        ro_le_gia(lambda dau, cuoi: du_lieu[dau:cuoi + 1]))
    app = ung_dung(luong_gia)

    async def _main():
        viec_luong = asyncio.create_task(
            goi(app, "GET", "/api/stream/token-gia?t=90"))
        bat_dau = time.monotonic()
        try:
            assert await asyncio.to_thread(bat_dau_giai.wait, 2)
            r = await goi(app, "GET", "/api/integration/status", headers=AUTH)
            cham = time.monotonic() - bat_dau
            assert not da_giai_xong.is_set(), "/status phải xong khi còn giải lại link"
        finally:
            cho_giai_xong.set()
        luong = await viec_luong
        return r, cham, luong

    r, cham, luong = chay(_main())
    assert r.status_code == 200, r.text
    assert cham < 0.3, f"/status bị chặn {cham:.2f}s khi giải lại link"
    assert luong.status_code == 200, luong.text
    assert luong.content.startswith(b"I" * 100)


# ── B6: HEAD gặp 403 thì làm mới link ────────────────────────────────

def _urlopen_theo_url(bang):
    def mo(req, timeout=None):
        ket_qua = bang[req.full_url]
        if isinstance(ket_qua, Exception):
            raise ket_qua
        return ket_qua

    return mo


def _loi_403(url):
    return HTTPError(url, 403, "Forbidden", {}, None)


def test_head_403_lam_moi_link_roi_tra_co_that(luong_gia, monkeypatch):
    luong_gia.giai = [
        {"url": "https://nguon.test/cu.mp4", "headers": {},
         "content_type": "audio/mp4"},
        {"url": "https://nguon.test/moi.mp4", "headers": {},
         "content_type": "audio/mp4"},
    ]
    monkeypatch.setattr(server, "urlopen", _urlopen_theo_url({
        "https://nguon.test/cu.mp4": _loi_403("https://nguon.test/cu.mp4"),
        "https://nguon.test/moi.mp4": ThuongNguonGia(tong=123, dau=0, den=0),
    }))
    r = chay(goi(ung_dung(luong_gia), "HEAD", "/api/stream/token-gia"))
    assert r.status_code == 200
    assert r.headers["content-length"] == "123"
    assert luong_gia.quen == [("youtube", "bai-1")]


@pytest.mark.parametrize("phuong_thuc", ["HEAD", "GET"])
@pytest.mark.parametrize("loi_khi", ["muc_luc", "do_co", "mo_khuc"])
def test_tua_403_lam_moi_va_tinh_lai_vi_tri(
        luong_gia, monkeypatch, phuong_thuc, loi_khi):
    cu = "https://nguon.test/cu.mp4"
    moi = "https://nguon.test/moi.mp4"
    luong_gia.giai = [
        {"url": cu, "headers": {}, "duration": 100},
        {"url": moi, "headers": {}, "duration": 200},
    ]

    def mo(req, timeout=None):
        khoang = req.get_header("Range")
        if req.full_url == cu:
            if khoang == f"bytes=0-{server._DAU_MUC_LUC - 1}":
                buoc = "muc_luc"
            elif khoang == "bytes=0-0":
                buoc = "do_co"
            else:
                buoc = "mo_khuc"
            if buoc == loi_khi:
                raise _loi_403(cu)
        return ThuongNguonGia(tong=1000, du_lieu=b"khong-co-sidx")

    monkeypatch.setattr(server, "urlopen", mo)
    r = chay(goi(ung_dung(luong_gia), phuong_thuc, "/api/stream/token-gia?t=50"))
    assert luong_gia.quen == [("youtube", "bai-1")]
    assert r.status_code == 206
    # Nguồn mới dài 200 giây nên giây 50 ở byte 250, không phải 500.
    assert r.headers["content-range"] == "bytes 250-999/1000"
    assert r.headers["content-length"] == "750"
    assert len(r.content) == (0 if phuong_thuc == "HEAD" else 750)


@pytest.mark.parametrize("phuong_thuc", ["HEAD", "GET"])
def test_tua_lam_moi_van_403_tra_502(luong_gia, monkeypatch, phuong_thuc):
    def mo(req, timeout=None):
        raise _loi_403(req.full_url)

    monkeypatch.setattr(server, "urlopen", mo)
    r = chay(goi(ung_dung(luong_gia), phuong_thuc, "/api/stream/token-gia?t=90"))
    assert r.status_code == 502
    assert luong_gia.quen == [("youtube", "bai-1")]


def test_head_lam_moi_van_hong_tra_502(luong_gia, monkeypatch):
    luong_gia.giai = [
        {"url": "https://nguon.test/cu.mp4", "headers": {},
         "content_type": "audio/mp4"},
        {"url": "https://nguon.test/moi.mp4", "headers": {},
         "content_type": "audio/mp4"},
    ]
    monkeypatch.setattr(server, "urlopen", _urlopen_theo_url({
        "https://nguon.test/cu.mp4": _loi_403("https://nguon.test/cu.mp4"),
        "https://nguon.test/moi.mp4": _loi_403("https://nguon.test/moi.mp4"),
    }))
    r = chay(goi(ung_dung(luong_gia), "HEAD", "/api/stream/token-gia"))
    assert r.status_code == 502


# ── A1/B3 + A5/B7: Uvicorn ───────────────────────────────────────────

def test_uvicorn_tat_access_log_va_co_han_dung(monkeypatch):
    app = ung_dung()
    app.state.cau_hinh = SimpleNamespace(may_chu="may-chu-gia", cong=8765)
    da_chay = {}

    class MayChuGia:
        def __init__(self, config):
            da_chay["config"] = config

        def run(self):
            da_chay["chay"] = True

    monkeypatch.setattr(server, "tao_ung_dung", lambda: app)
    monkeypatch.setattr(server, "_MayChu", MayChuGia)
    server.main()
    config = da_chay["config"]
    assert da_chay["chay"] is True
    assert config.access_log is False
    assert config.timeout_graceful_shutdown == 3


def test_handle_exit_dat_co_dung_va_phat_event(monkeypatch):
    app = ung_dung()
    su_kien = asyncio.Event()
    app.state.luong_dang_chay = {su_kien}
    da_goi_goc = []
    monkeypatch.setattr(
        server.uvicorn.Server, "handle_exit",
        lambda self, sig, frame: da_goi_goc.append(sig))
    may_chu = server._MayChu(server.uvicorn.Config(app))
    may_chu.handle_exit(signal.SIGTERM, None)
    assert app.state.dang_dung is True
    assert su_kien.is_set()
    assert da_goi_goc == [signal.SIGTERM]


@pytest.mark.parametrize("cho_tieu_de", [False, True])
@pytest.mark.skipif(sys.platform == "win32", reason="Kiểm SIGTERM và truyền ổ cắm trên Unix")
def test_sigterm_thoat_khi_dang_doc_muc_luc(cho_tieu_de):
    # Nguồn giữ kết nối đến sau khi máy chủ thoát, không tự hết hạn trước.
    ma_con = """
import signal
import socket
import sys
from http.client import HTTPResponse
from test_soat_va42 import CoreGia, ung_dung
import server

core = CoreGia()
core.giai[0]["url"] = "http://localhost:" + sys.argv[2] + "/bai.mp4"
app = ung_dung(core)
app.router.lifespan_context = server._vong_doi
server.verify_stream_token = lambda token, khoa: ("youtube", "bai-1")
doc_goc = HTTPResponse.read

def doc(self, n=None):
    if n == server._DAU_MUC_LUC:
        print("doc_muc_luc", flush=True)
    return doc_goc(self, n)

HTTPResponse.read = doc
# Uvicorn có thể phát lại tín hiệu sau shutdown; vẫn phải chờ đóng executor.
signal.signal(signal.SIGTERM, lambda sig, frame: None)
kenh = socket.socket(fileno=int(sys.argv[1]))
may = server._MayChu(server.uvicorn.Config(
    app, access_log=False, timeout_graceful_shutdown=3, log_level="error"))
may.run(sockets=[kenh])
"""
    with socket.socket() as nguon, socket.socket() as may:
        nguon.bind(("localhost", 0))
        nguon.listen()
        nguon.settimeout(10)
        may.bind(("localhost", 0))
        may.listen()
        with subprocess.Popen(
                [sys.executable, "-c", ma_con, str(may.fileno()),
                 str(nguon.getsockname()[1])],
                cwd=Path(__file__).resolve().parent,
                pass_fds=(may.fileno(),), stdout=subprocess.PIPE,
                env={**__import__("os").environ, "NO_PROXY": "localhost",
                     "no_proxy": "localhost"}) as con:
            try:
                with socket.create_connection(may.getsockname(), timeout=10) as loa:
                    loa.sendall(
                        b"GET /api/stream/token-gia?t=90 HTTP/1.1\r\n"
                        b"Host: localhost\r\nConnection: close\r\n\r\n")
                    ket_noi, _ = nguon.accept()
                    with ket_noi:
                        ket_noi.settimeout(5)
                        dau = b""
                        while b"\r\n\r\n" not in dau:
                            mieng = ket_noi.recv(4096)
                            assert mieng
                            dau += mieng
                        khoang = f"Range: bytes=0-{server._DAU_MUC_LUC - 1}"
                        assert khoang.encode().lower() in dau.lower()
                        if not cho_tieu_de:
                            ket_noi.sendall(
                                b"HTTP/1.1 206 Partial Content\r\n"
                                b"Content-Length: 262144\r\n"
                                b"Connection: close\r\n\r\nx")
                            assert select.select([con.stdout], [], [], 5)[0]
                            assert con.stdout.readline().strip() == b"doc_muc_luc"
                        bat_dau = time.monotonic()
                        con.send_signal(signal.SIGTERM)
                        assert con.wait(timeout=3) == 0
                        assert time.monotonic() - bat_dau < 3
                        assert ket_noi.recv(1) == b""
            finally:
                if con.poll() is None:
                    con.kill()
                    con.wait()
