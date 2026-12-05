"""Bộ kiểm thử bất biến Đợt 6 (chuyển tiếp thẳng, luồng SSE/nhị phân, combo, timeout, chứng cứ).

Tự chứa helper `TransportGia` + `LuongByteGia`, không phụ thuộc `rust/ghi_chuyen_tiep.py`,
không dùng khoá/tài khoản thật, không sửa mã lõi.
"""

from __future__ import annotations

import asyncio
import hashlib
import json
import logging
import re
from pathlib import Path
from typing import Any, Callable

import httpx
import pytest

from app.chuyen_tiep import (
    NGHI_KHOA_HONG,
    NGHI_MODEL_KHONG_CO,
    ChuyenTiepOpenAI,
    LuongNhiPhan,
    LuongSSE,
    doc_phan_hoi_co_tran,
)
from app.combo import (
    BoDieuPhoiCombo,
    bo_cau_chi,
    bo_dinh_phien,
    bo_han_muc,
)
from app.loi_openai import LoiOpenAI
from app.tuyen import _luong_sse_chuan_hoa

K1 = "thu-nghiem-dot6-0001"
K2 = "thu-nghiem-dot6-0002"
K3 = "thu-nghiem-dot6-0003"

REPO_ROOT = Path(__file__).resolve().parents[1]
EVIDENCE_DIR = REPO_ROOT / "rust" / "evidence" / "dot6"


@pytest.fixture(autouse=True)
def don_trang_thai_va_du_lieu(tmp_path, monkeypatch):
    """Dọn sổ cầu chì, hạ bậc, dính phiên trước/sau mỗi test và trỏ WEB2API_DATA vào tmp_path."""
    monkeypatch.setenv("WEB2API_DATA", str(tmp_path / "data"))
    monkeypatch.setenv("WEB2API_ADMIN_KEY", "khoa-quan-tri-dot6-test-0001")
    bo_cau_chi._states.clear()
    bo_han_muc._nghi.clear()
    bo_dinh_phien._map.clear()
    yield
    bo_cau_chi._states.clear()
    bo_han_muc._nghi.clear()
    bo_dinh_phien._map.clear()


# ───────────── Helper tự chứa: LuongByteGia & TransportGia ─────────────


class LuongByteGia(httpx.AsyncByteStream):
    """Luồng byte giả cho httpx.Response, hỗ trợ phát từng khúc, delay/event, ném lỗi và đếm aclose()."""

    def __init__(self, cac_buoc: list[Any]):
        """Mỗi phần tử trong `cac_buoc` là:
        - `bytes`: phát ngay;
        - `BaseException`: ném ngoại lệ tại điểm đó;
        - `callable`: await nếu là coroutine, rồi phát giá trị trả về (hoặc ném nếu trả/ném lỗi).
        """
        self._cac_buoc = list(cac_buoc)
        self.aclose_count = 0

    async def __aiter__(self):
        for buoc in self._cac_buoc:
            if isinstance(buoc, BaseException):
                raise buoc
            if callable(buoc):
                ket = buoc()
                if asyncio.iscoroutine(ket):
                    ket = await ket
                if isinstance(ket, BaseException):
                    raise ket
                if ket is not None:
                    yield ket
            else:
                yield buoc

    async def aclose(self) -> None:
        self.aclose_count += 1


class TransportGia(httpx.AsyncBaseTransport):
    """Transport httpx giả trong bộ nhớ: ghi lại mọi lượt gọi theo khoá và trả phản hồi kịch bản."""

    def __init__(self, xu_ly: Callable[[httpx.Request, str, int], httpx.Response]):
        self._xu_ly = xu_ly
        self.calls: list[dict[str, Any]] = []
        self.streams: list[LuongByteGia] = []

    async def handle_async_request(self, request: httpx.Request) -> httpx.Response:
        auth = request.headers.get("authorization", "")
        khoa = auth.removeprefix("Bearer ").strip() if auth.startswith("Bearer ") else auth
        idx = len(self.calls)
        body_raw = request.content
        body_json = None
        if body_raw:
            try:
                body_json = json.loads(body_raw)
            except ValueError:
                body_json = None
        self.calls.append({
            "method": request.method,
            "url": str(request.url),
            "khoa": khoa,
            "headers": dict(request.headers),
            "body": body_json,
        })
        resp = self._xu_ly(request, khoa, idx)
        if isinstance(resp.stream, LuongByteGia):
            self.streams.append(resp.stream)
        return resp


def _tao_chuyen_tiep(
    khoa: list[str],
    transport: TransportGia,
    *,
    tien_to: str = "t",
    kha_nang: tuple[str, ...] = ("noi", "anh"),
    gio_gia: float = 1000.0,
) -> ChuyenTiepOpenAI:
    ct = ChuyenTiepOpenAI(
        ten="DichVuGia",
        tien_to=tien_to,
        base_url="http://127.0.0.1/v1",
        khoa=khoa,
        kha_nang=kha_nang,
    )
    ct._dong_ho = lambda: gio_gia
    ct._khach = httpx.AsyncClient(follow_redirects=False, transport=transport)
    return ct


def _json_resp(ma: int, payload: Any, headers: dict[str, str] | None = None) -> httpx.Response:
    hd = {"content-type": "application/json", **(headers or {})}
    return httpx.Response(ma, headers=hd, content=json.dumps(payload, ensure_ascii=False).encode("utf-8"))


def _stream_resp(
    ma: int,
    luong: LuongByteGia,
    headers: dict[str, str] | None = None,
) -> httpx.Response:
    hd = {"content-type": "text/event-stream", **(headers or {})}
    return httpx.Response(ma, headers=hd, stream=luong)


def _phan_tich_sse(cac_khuc: list[bytes]) -> list[dict[str, Any]]:
    van_ban = b"".join(cac_khuc).decode("utf-8", errors="replace")
    ra = []
    for doan in van_ban.split("\n\n"):
        for dong in doan.splitlines():
            if dong.startswith("data: "):
                du_lieu = dong[len("data: "):].strip()
                if du_lieu and du_lieu != "[DONE]":
                    try:
                        ra.append(json.loads(du_lieu))
                    except ValueError:
                        pass
    return ra


async def _doc_het_async_iter(it) -> list[bytes]:
    cac_khuc = []
    async for k in it:
        cac_khuc.append(k)
    return cac_khuc


# ───────────── Bất biến 1: Không đổi nguồn/khoá sau byte đầu ─────────────


@pytest.mark.parametrize("ds_khoa", [[K1, K2], [K1, K2, K3]])
def test_bat_bien_1_chat_stream_khong_doi_khoa_sau_byte_dau(ds_khoa):
    luong_k1 = LuongByteGia([
        b'data: {"id":"c1","choices":[{"delta":{"content":"xin"}}]}\n\n',
        httpx.RemoteProtocolError("dut giua chung"),
    ])

    def xu_ly(req: httpx.Request, khoa: str, idx: int) -> httpx.Response:
        if khoa == K1:
            return _stream_resp(200, luong_k1)
        return _stream_resp(200, LuongByteGia([b'data: {"choices":[{"delta":{"content":"tu-k-sau"}}]}\n\n']))

    async def chay():
        tr = TransportGia(xu_ly)
        ct = _tao_chuyen_tiep(ds_khoa, tr)
        try:
            ma, _, it = await ct.chat({"model": "t/m1", "messages": [{"role": "user", "content": "hi"}]}, stream=True)
            assert ma == 200
            khuc = await _doc_het_async_iter(it)
            su_kien = _phan_tich_sse(khuc)
            assert len(su_kien) == 2
            assert su_kien[0]["choices"][0]["delta"]["content"] == "xin"
            assert su_kien[1]["error"]["type"] == "api_error"
            assert su_kien[1]["error"]["code"] == "stream_interrupted"
            # Không đổi sang khoá 2/3
            assert [c["khoa"] for c in tr.calls] == [K1]
            assert luong_k1.aclose_count == 1
        finally:
            await ct.dung()

    asyncio.run(chay())


@pytest.mark.parametrize("ds_khoa", [[K1, K2], [K1, K2, K3]])
def test_bat_bien_1_noi_nhi_phan_khong_doi_khoa_sau_byte_dau(ds_khoa):
    luong_k1 = LuongByteGia([
        b"\x00\x01\x02\x03",
        httpx.ReadError("dut luong am thanh"),
    ])

    def xu_ly(req: httpx.Request, khoa: str, idx: int) -> httpx.Response:
        if khoa == K1:
            return httpx.Response(200, headers={"content-type": "audio/mpeg"}, stream=luong_k1)
        return httpx.Response(200, headers={"content-type": "audio/mpeg"}, stream=LuongByteGia([b"\xff\xfe"]))

    async def chay():
        tr = TransportGia(xu_ly)
        ct = _tao_chuyen_tiep(ds_khoa, tr)
        try:
            ma, hd, it = await ct.noi({"model": "t/tts-1", "input": "chao"})
            assert ma == 200
            assert hd == {"content-type": "audio/mpeg"}
            assert isinstance(it, LuongNhiPhan)
            dau = await it.__anext__()
            assert dau == b"\x00\x01\x02\x03"
            with pytest.raises(httpx.ReadError):
                await it.__anext__()
            # Không nuốt lỗi, không gọi khoá 2/3, đóng upstream
            assert [c["khoa"] for c in tr.calls] == [K1]
            assert luong_k1.aclose_count == 1
        finally:
            await ct.dung()

    asyncio.run(chay())


@pytest.mark.parametrize("so_nguon", [2, 3])
def test_bat_bien_1_combo_stream_khong_doi_nguon_sau_byte_dau(so_nguon):
    """Combo 2 & 3 nguồn: nguồn 1 phát khúc đầu rồi đứt → stream_interrupted, nguồn 2/3 không bị gọi, aclose được gọi."""
    luong_n1 = LuongByteGia([
        b'data: {"choices":[{"delta":{"content":"n1"}}]}\n\n',
        httpx.RemoteProtocolError("dut combo"),
    ])
    tr_cac_nguon: dict[str, TransportGia] = {}
    mods: dict[str, ChuyenTiepOpenAI] = {}
    ten_cac_nguon = [f"p{i}" for i in range(1, so_nguon + 1)]

    for i, tp in enumerate(ten_cac_nguon):
        def tao_xl(ten_p=tp, dau=(i == 0)):
            def _xl(req, khoa, idx):
                if dau:
                    return _stream_resp(200, luong_n1)
                return _stream_resp(200, LuongByteGia([f'data: {{"ok":"{ten_p}"}}\n\n'.encode()]))
            return _xl

        tr = TransportGia(tao_xl())
        tr_cac_nguon[tp] = tr
        mods[tp] = _tao_chuyen_tiep([K1], tr, tien_to=tp)

    def phan_giai(model: str):
        tp = model.partition("/")[0]
        return f"mod-{tp}", mods[tp]

    combo_cfg = {"ten": "cb_bb1", "buoc": [{"model": f"{tp}/m1", "bat": True} for tp in ten_cac_nguon]}
    runner = BoDieuPhoiCombo("cb_bb1", combo_cfg, None, None, phan_giai=phan_giai)

    async def chay():
        try:
            ma, hd, it = await runner.chat({"messages": [{"role": "user", "content": "x"}]}, stream=True)
            assert ma == 200
            assert hd["x-web2api-route"] == "p1/m1"
            khuc = await _doc_het_async_iter(it)
            su_kien = _phan_tich_sse(khuc)
            assert len(su_kien) == 2
            assert su_kien[0]["choices"][0]["delta"]["content"] == "n1"
            assert su_kien[1]["error"]["code"] == "stream_interrupted"
            assert su_kien[1]["error"]["type"] == "api_error"
            assert len(tr_cac_nguon["p1"].calls) == 1
            for tp in ten_cac_nguon[1:]:
                assert len(tr_cac_nguon[tp].calls) == 0
            assert luong_n1.aclose_count == 1
        finally:
            for m in mods.values():
                await m.dung()

    asyncio.run(chay())


def test_bat_bien_1_combo_stream_phat_dut_truc_tiep_sau_byte_dau():
    """Kiểm trực tiếp lớp BoDieuPhoiCombo._phat khi iterator của nguồn 1 ném ngoại lệ sau byte đầu."""

    class _ItDutSauDau:
        def __init__(self):
            self.aclose_count = 0
            self._n = 0

        def __aiter__(self):
            return self

        async def __anext__(self):
            self._n += 1
            if self._n == 1:
                return b"data: dau\n\n"
            raise RuntimeError("dut ngau nhien")

        async def aclose(self):
            self.aclose_count += 1

    goi_cac_buoc: list[str] = []

    class _ModDut:
        def __init__(self, tp: str, it: Any):
            self.tp = tp
            self.it = it

        async def chat(self, body, stream=False):
            goi_cac_buoc.append(self.tp)
            return 200, {"content-type": "text/event-stream"}, self.it

    it1, it2, it3 = _ItDutSauDau(), _ItDutSauDau(), _ItDutSauDau()
    mods = {"pa": _ModDut("pa", it1), "pb": _ModDut("pb", it2), "pc": _ModDut("pc", it3)}
    combo_cfg = {"ten": "cb_phat", "buoc": [{"model": "pa/m", "bat": True}, {"model": "pb/m", "bat": True}, {"model": "pc/m", "bat": True}]}
    runner = BoDieuPhoiCombo("cb_phat", combo_cfg, None, None, phan_giai=lambda m: ("id-" + m[:2], mods[m[:2]]))

    async def chay():
        ma, hd, it = await runner.chat({"messages": [{"role": "user", "content": "x"}]}, stream=True)
        assert ma == 200 and hd["x-web2api-route"] == "pa/m"
        khuc = await _doc_het_async_iter(it)
        assert khuc[0] == b"data: dau\n\n"
        su_kien = _phan_tich_sse(khuc[1:])
        assert len(su_kien) == 1 and su_kien[0]["error"]["code"] == "stream_interrupted"
        assert goi_cac_buoc == ["pa"]
        assert it1.aclose_count == 1
        assert it2.aclose_count == 0 and it3.aclose_count == 0

    asyncio.run(chay())


# ───────────── Bất biến 2: Mọi khoá/bước cùng lỗi ⇒ trả nguyên văn (đã che khoá), không đánh dấu ai ─────────────


@pytest.mark.parametrize("ds_khoa", [[K1], [K1, K2], [K1, K2, K3]])
@pytest.mark.parametrize("dang_mang", [False, True])
def test_bat_bien_2_chat_moi_khoa_cung_400_khong_danh_dau(ds_khoa, dang_mang):
    def xu_ly(req: httpx.Request, khoa: str, idx: int) -> httpx.Response:
        loi = {"error": {"message": f"Tham so sai o {khoa}", "status": "INVALID_ARGUMENT"}}
        payload = [loi] if dang_mang else loi
        return _json_resp(400, payload)

    async def chay():
        tr = TransportGia(xu_ly)
        ct = _tao_chuyen_tiep(ds_khoa, tr)
        try:
            ma, _, body = await ct.chat({"model": "t/m1", "messages": []}, stream=False)
            assert ma == 400
            j = json.loads(body)
            assert j["error"]["type"] == "invalid_request_error"
            assert j["error"]["code"] == "INVALID_ARGUMENT"
            for k in ds_khoa:
                assert k not in j["error"]["message"]
            assert "Tham so sai o …" in j["error"]["message"]
            assert len(tr.calls) == len(ds_khoa)
            assert ct._nghi == {}
            assert ct._nghi_ma == {}
            assert ct._chat_duoc == set()
        finally:
            await ct.dung()

    asyncio.run(chay())


@pytest.mark.parametrize("ds_khoa", [[K1], [K1, K2], [K1, K2, K3]])
def test_bat_bien_2_chat_moi_khoa_cung_404_khong_danh_dau(ds_khoa):
    def xu_ly(req: httpx.Request, khoa: str, idx: int) -> httpx.Response:
        return _json_resp(404, {"error": {"message": f"Khong tim thay model cho {khoa}", "code": "model_not_found"}})

    async def chay():
        tr = TransportGia(xu_ly)
        ct = _tao_chuyen_tiep(ds_khoa, tr)
        try:
            ma, _, body = await ct.chat({"model": "t/m-la", "messages": []}, stream=False)
            assert ma == 404
            j = json.loads(body)
            assert j["error"]["code"] == "model_not_found"
            for k in ds_khoa:
                assert k not in j["error"]["message"]
            assert "Khong tim thay model cho …" in j["error"]["message"]
            assert len(tr.calls) == len(ds_khoa)
            assert ct._khong_co == {}
            assert ct._nghi == {}
            assert ct._model_duoc == {}
        finally:
            await ct.dung()

    asyncio.run(chay())


def test_bat_bien_2_doi_chung_400_roi_200_va_404_roi_200():
    async def chay():
        # 1) K1=400, K2=200 -> đánh dấu K1 trong _nghi (3600s)
        def xl_400(req, khoa, idx):
            if khoa == K1:
                return _json_resp(400, {"error": {"message": "bad key"}})
            return _json_resp(200, {"choices": [{"message": {"content": "ok-k2"}}]})

        tr1 = TransportGia(xl_400)
        ct1 = _tao_chuyen_tiep([K1, K2], tr1, gio_gia=1000.0)
        try:
            ma, _, _ = await ct1.chat({"model": "t/m1", "messages": []}, stream=False)
            assert ma == 200
            assert ct1._nghi[K1] == 1000.0 + NGHI_KHOA_HONG
            assert ct1._nghi_ma[K1] == 400
            assert K1 not in ct1._chat_duoc and K2 in ct1._chat_duoc
        finally:
            await ct1.dung()

        # 2) K1=404 (m1), K2=200 (m1) -> ghi (K1, m1) vào _khong_co (6h), K1 không vào _nghi và vẫn phục vụ m2
        def xl_404(req, khoa, idx):
            mdl = json.loads(req.content).get("model")
            if khoa == K1 and mdl == "m1":
                return _json_resp(404, {"error": {"message": "no m1"}})
            return _json_resp(200, {"choices": [{"message": {"content": f"ok-{khoa}-{mdl}"}}]})

        tr2 = TransportGia(xl_404)
        ct2 = _tao_chuyen_tiep([K1, K2], tr2, gio_gia=2000.0)
        try:
            ma, _, _ = await ct2.chat({"model": "t/m1", "messages": []}, stream=False)
            assert ma == 200
            assert ct2._khong_co[(K1, "m1")] == 2000.0 + NGHI_MODEL_KHONG_CO
            assert ct2._nghi == {}
            assert ct2._nghi_ma == {}

            # K1 vẫn phục vụ model khác (m2), còn m1 tiếp tục bỏ qua K1
            tr2.calls.clear()
            ct2._vi_tri = 0
            ma1b, _, _ = await ct2.chat({"model": "t/m1", "messages": []}, stream=False)
            assert ma1b == 200
            assert [c["khoa"] for c in tr2.calls] == [K2]

            tr2.calls.clear()
            ct2._vi_tri = 0
            ma2, _, body2 = await ct2.chat({"model": "t/m2", "messages": []}, stream=False)
            assert ma2 == 200
            assert [c["khoa"] for c in tr2.calls] == [K1]
            assert b"ok-thu-nghiem-dot6-0001-m2" in body2
        finally:
            await ct2.dung()

    asyncio.run(chay())


@pytest.mark.parametrize("ds_khoa", [[K1], [K1, K2], [K1, K2, K3]])
def test_bat_bien_2_goi_kha_nang_moi_khoa_cung_400_khong_danh_dau(ds_khoa):
    def xu_ly(req: httpx.Request, khoa: str, idx: int) -> httpx.Response:
        return _json_resp(400, {"error": {"message": f"prompt loi {khoa}", "code": "bad_prompt"}})

    async def chay():
        tr = TransportGia(xu_ly)
        ct = _tao_chuyen_tiep(ds_khoa, tr)
        try:
            khoa_ok, (ma, _, body) = await ct.goi_kha_nang(
                "anh",
                "tạo ảnh",
                "POST",
                f"{ct.base_url}/images/generations",
                json_than={"prompt": "meo"},
                tieu_de=ct._tieu_de_day_du,
            )
            assert khoa_ok is None
            assert ma == 400
            j = json.loads(body)
            for k in ds_khoa:
                assert k not in j["error"]["message"]
            assert len(tr.calls) == len(ds_khoa)
            assert ct._kn == {}
        finally:
            await ct.dung()

    asyncio.run(chay())


def test_bat_bien_2_combo_2_buoc_dau_cung_400_trong_combo_3_buoc():
    tr1 = TransportGia(lambda req, k, i: _json_resp(400, {"error": {"message": f"loi-b1 {K1}", "type": "invalid_request_error", "code": "err_b1"}}))
    tr2 = TransportGia(lambda req, k, i: _json_resp(400, {"error": {"message": f"loi-b2 {K2}", "type": "invalid_request_error", "code": "err_b2"}}))
    tr3 = TransportGia(lambda req, k, i: _json_resp(200, {"choices": [{"message": {"content": "b3"}}]}))
    mods = {
        "pa": _tao_chuyen_tiep([K1], tr1, tien_to="pa"),
        "pb": _tao_chuyen_tiep([K2], tr2, tien_to="pb"),
        "pc": _tao_chuyen_tiep([K3], tr3, tien_to="pc"),
    }
    combo_cfg = {"ten": "cb_400", "buoc": [{"model": "pa/m", "bat": True}, {"model": "pb/m", "bat": True}, {"model": "pc/m", "bat": True}]}
    runner = BoDieuPhoiCombo("cb_400", combo_cfg, None, None, phan_giai=lambda m: (f"id-{m[:2]}", mods[m[:2]]))

    async def chay():
        try:
            ma, hd, body = await runner.chat({"messages": [{"role": "user", "content": "x"}]}, stream=False)
            assert ma == 400
            assert hd["x-web2api-route"] == "pa/m"
            j = json.loads(body)
            assert j["error"]["code"] == "err_b1"
            assert "loi-b1" in j["error"]["message"]
            assert K1 not in j["error"]["message"] and "…" in j["error"]["message"]
            # Không gọi bước 3
            assert len(tr1.calls) == 1
            assert len(tr2.calls) == 1
            assert len(tr3.calls) == 0
            # Không hạ bậc, cầu chì vẫn đóng
            assert bo_han_muc._nghi == {}
            for mid in ("id-pa", "id-pb", "id-pc"):
                assert bo_cau_chi.trang_thai(mid, "chat") == "dong"
                assert bo_cau_chi.get_stats(mid, "chat")["consecutive_failures"] == 0
        finally:
            for m in mods.values():
                await m.dung()

    asyncio.run(chay())


# ───────────── Bất biến 3: Không chặn lựa chọn cuối ─────────────


@pytest.mark.parametrize("ds_khoa", [[K1], [K1, K2], [K1, K2, K3]])
def test_bat_bien_3_chat_404_van_thu_khi_moi_khoa_trong_khong_co_va_tu_xoa_khi_200(ds_khoa):
    def xu_ly(req: httpx.Request, khoa: str, idx: int) -> httpx.Response:
        return _json_resp(200, {"choices": [{"message": {"content": f"hoi-phuc-{khoa}"}}]})

    async def chay():
        tr = TransportGia(xu_ly)
        ct = _tao_chuyen_tiep(ds_khoa, tr, gio_gia=1000.0)
        try:
            for k in ds_khoa:
                ct._khong_co[(k, "m1")] = 1000.0 + NGHI_MODEL_KHONG_CO
            ma, _, body = await ct.chat({"model": "t/m1", "messages": []}, stream=False)
            assert ma == 200
            assert len(tr.calls) == 1
            khoa_goi = tr.calls[0]["khoa"]
            assert (khoa_goi, "m1") not in ct._khong_co
        finally:
            await ct.dung()

    asyncio.run(chay())


def test_bat_bien_3_combo_1_khoe_1_mo_cau_chi_van_thu_mo_khi_khoe_loi():
    tr_a = TransportGia(lambda req, k, i: _json_resp(500, {"error": {"message": "pa hong"}}))
    tr_b = TransportGia(lambda req, k, i: _json_resp(200, {"choices": [{"message": {"content": "pb ok"}}]}))
    mods = {
        "pa": _tao_chuyen_tiep([K1], tr_a, tien_to="pa"),
        "pb": _tao_chuyen_tiep([K2], tr_b, tien_to="pb"),
    }
    combo_cfg = {"ten": "cb_last", "buoc": [{"model": "pa/m", "bat": True}, {"model": "pb/m", "bat": True}]}
    runner = BoDieuPhoiCombo("cb_last", combo_cfg, None, None, phan_giai=lambda m: (f"id-{m[:2]}", mods[m[:2]]))

    async def chay():
        try:
            bo_cau_chi.mo_ngay("id-pb", "chat", 500, "mo truoc")
            assert bo_cau_chi.trang_thai("id-pb", "chat") == "mo"
            ma, hd, body = await runner.chat({"messages": [{"role": "user", "content": "x"}]}, stream=False)
            assert ma == 200
            assert hd["x-web2api-route"] == "pb/m"
            assert len(tr_a.calls) == 1 and len(tr_b.calls) == 1
            assert bo_cau_chi.trang_thai("id-pb", "chat") == "dong"
        finally:
            for m in mods.values():
                await m.dung()

    asyncio.run(chay())


def test_bat_bien_3_combo_moi_buoc_yeu_thu_lai_danh_sach_goc_theo_thu_tu_goc():
    goi_thu_tu: list[str] = []

    def tao_tr(tp: str, ma: int):
        def _xl(req, khoa, idx):
            goi_thu_tu.append(tp)
            return _json_resp(ma, {"choices": [{"message": {"content": tp}}]} if ma == 200 else {"error": {"message": tp}})
        return TransportGia(_xl)

    tr_a = tao_tr("pa", 500)
    tr_b = tao_tr("pb", 200)
    tr_c = tao_tr("pc", 200)
    mods = {
        "pa": _tao_chuyen_tiep([K1], tr_a, tien_to="pa"),
        "pb": _tao_chuyen_tiep([K2], tr_b, tien_to="pb"),
        "pc": _tao_chuyen_tiep([K3], tr_c, tien_to="pc"),
    }
    combo_cfg = {
        "ten": "cb_goc",
        "buoc": [{"model": "pa/m", "bat": True}, {"model": "pb/m", "bat": True}, {"model": "pc/m", "bat": True}],
    }
    runner = BoDieuPhoiCombo("cb_goc", combo_cfg, None, None, phan_giai=lambda m: (f"id-{m[:2]}", mods[m[:2]]))

    async def chay():
        try:
            # Bước 1 & 3 mở cầu chì, bước 2 đang hạ bậc -> không còn bước khoẻ -> thử lại thứ tự gốc pa, pb, pc
            bo_cau_chi.mo_ngay("id-pa", "chat", 500, "mo")
            bo_han_muc.ha("id-pb", "pb/m", "chat", 60.0, 429)
            bo_cau_chi.mo_ngay("id-pc", "chat", 500, "mo")
            ma, hd, _ = await runner.chat({"messages": [{"role": "user", "content": "x"}]}, stream=False)
            assert ma == 200
            assert hd["x-web2api-route"] == "pb/m"
            assert goi_thu_tu == ["pa", "pb"]
        finally:
            for m in mods.values():
                await m.dung()

    asyncio.run(chay())


# ───────────── Bất biến 4: Client huỷ ⇒ aclose upstream ─────────────


def test_bat_bien_4_luong_sse_aclose_truoc_va_sau_byte_dau():
    async def chay():
        log = logging.getLogger("test.dot6.sse")

        # Trước byte đầu (chưa gọi __anext__)
        s1 = LuongByteGia([b"data: 1\n\n", b"data: 2\n\n"])
        r1 = httpx.Response(200, headers={"content-type": "text/event-stream"}, stream=s1)
        l1 = LuongSSE(r1, log, "t")
        await l1.aclose()
        await l1.aclose()  # idempotent
        assert s1.aclose_count == 1

        # Sau byte đầu
        s2 = LuongByteGia([b"data: 1\n\n", b"data: 2\n\n"])
        r2 = httpx.Response(200, headers={"content-type": "text/event-stream"}, stream=s2)
        l2 = LuongSSE(r2, log, "t")
        dau = await l2.__anext__()
        assert dau == b"data: 1\n"
        await l2.aclose()
        assert s2.aclose_count == 1

    asyncio.run(chay())


def test_bat_bien_4_luong_sse_chuan_hoa_cancel_dong_upstream():
    async def chay():
        log = logging.getLogger("test.dot6.sse_chuan_hoa")
        chan = asyncio.Event()
        s = LuongByteGia([
            b'data: {"choices":[{"delta":{"content":"a"}}]}\n\n',
            lambda: chan.wait(),
        ])
        r = httpx.Response(200, headers={"content-type": "text/event-stream"}, stream=s)
        luong_sse = LuongSSE(r, log, "t")
        chuan_hoa = _luong_sse_chuan_hoa(luong_sse, giu_giay=10.0, dem_toi_da=1024 * 1024)

        # Đọc tới khúc đầu rồi huỷ khi đang chờ khúc kế
        su_kien_dau = await anext(chuan_hoa)
        assert b'"a"' in su_kien_dau
        task = asyncio.create_task(anext(chuan_hoa))
        await asyncio.sleep(0.03)
        task.cancel()
        with pytest.raises(asyncio.CancelledError):
            await task
        await chuan_hoa.aclose()
        assert s.aclose_count == 1

        # Huỷ ngay trong task vòng lặp khi đang chờ khúc kế
        chan2 = asyncio.Event()
        s2 = LuongByteGia([
            b'data: {"choices":[{"delta":{"content":"b"}}]}\n\n',
            lambda: chan2.wait(),
        ])
        r2 = httpx.Response(200, headers={"content-type": "text/event-stream"}, stream=s2)
        chuan_hoa2 = _luong_sse_chuan_hoa(LuongSSE(r2, log, "t"), giu_giay=10.0, dem_toi_da=1024 * 1024)
        da_nhan_dau = asyncio.Event()

        async def doc2():
            async for _ in chuan_hoa2:
                da_nhan_dau.set()

        t2 = asyncio.create_task(doc2())
        await da_nhan_dau.wait()
        await asyncio.sleep(0.03)
        t2.cancel()
        with pytest.raises(asyncio.CancelledError):
            await t2
        assert s2.aclose_count == 1

    asyncio.run(chay())


def test_bat_bien_4_luong_nhi_phan_noi_aclose_truoc_va_sau_byte_dau():
    async def chay():
        # Trước byte đầu
        s1 = LuongByteGia([b"\x01\x02", b"\x03\x04"])
        tr1 = TransportGia(lambda req, k, i: httpx.Response(200, headers={"content-type": "audio/mpeg"}, stream=s1))
        ct1 = _tao_chuyen_tiep([K1], tr1)
        try:
            ma, _, it1 = await ct1.noi({"model": "t/tts", "input": "hi"})
            assert ma == 200 and isinstance(it1, LuongNhiPhan)
            await it1.aclose()
            assert s1.aclose_count == 1
        finally:
            await ct1.dung()

        # Sau byte đầu
        s2 = LuongByteGia([b"\x01\x02", b"\x03\x04"])
        tr2 = TransportGia(lambda req, k, i: httpx.Response(200, headers={"content-type": "audio/mpeg"}, stream=s2))
        ct2 = _tao_chuyen_tiep([K1], tr2)
        try:
            ma, _, it2 = await ct2.noi({"model": "t/tts", "input": "hi"})
            assert ma == 200
            assert await it2.__anext__() == b"\x01\x02"
            await it2.aclose()
            assert s2.aclose_count == 1
        finally:
            await ct2.dung()

    asyncio.run(chay())


def test_bat_bien_4_doc_phan_hoi_co_tran_cancel_dong_upstream():
    async def chay():
        chan = asyncio.Event()
        da_vao_khuc_2 = asyncio.Event()

        async def cho_khuc_2():
            da_vao_khuc_2.set()
            await chan.wait()
            return b"khong-bao-gio-toi"

        s = LuongByteGia([b"phan-1", cho_khuc_2])
        r = httpx.Response(200, headers={"content-type": "application/json"}, stream=s)
        task = asyncio.create_task(doc_phan_hoi_co_tran(r, tran_bytes=1024, tran_giay=10.0))
        await da_vao_khuc_2.wait()
        await asyncio.sleep(0.02)
        task.cancel()
        with pytest.raises(asyncio.CancelledError):
            await task
        assert s.aclose_count == 1

    asyncio.run(chay())


def test_bat_bien_4_combo_huy_cho_byte_dau_va_giua_luong():
    class _ItCho:
        def __init__(self, phat_dau: bool):
            self.phat_dau = phat_dau
            self.aclose_count = 0
            self.da_doi = asyncio.Event()
            self._chan = asyncio.Event()
            self._n = 0

        def __aiter__(self):
            return self

        async def __anext__(self):
            self._n += 1
            if self.phat_dau and self._n == 1:
                return b"data: dau\n\n"
            self.da_doi.set()
            await self._chan.wait()
            raise StopAsyncIteration

        async def aclose(self):
            self.aclose_count += 1

    class _ModStream:
        def __init__(self, it):
            self.it = it

        async def chat(self, body, stream=False):
            return 200, {"content-type": "text/event-stream"}, self.it

    async def chay():
        # 1) Huỷ khi đang chờ byte đầu (_thu)
        it_dau = _ItCho(phat_dau=False)
        mod1 = _ModStream(it_dau)
        combo1 = BoDieuPhoiCombo(
            "cb_c1",
            {"ten": "cb_c1", "buoc": [{"model": "pa/m", "bat": True}]},
            None,
            None,
            phan_giai=lambda m: ("id-pa", mod1),
        )
        t1 = asyncio.create_task(combo1.chat({"messages": [{"role": "user", "content": "x"}]}, stream=True))
        await it_dau.da_doi.wait()
        t1.cancel()
        with pytest.raises(asyncio.CancelledError):
            await t1
        assert it_dau.aclose_count == 1

        # 2) Huỷ giữa luồng (_phat)
        it_giua = _ItCho(phat_dau=True)
        mod2 = _ModStream(it_giua)
        combo2 = BoDieuPhoiCombo(
            "cb_c2",
            {"ten": "cb_c2", "buoc": [{"model": "pa/m", "bat": True}]},
            None,
            None,
            phan_giai=lambda m: ("id-pa", mod2),
        )
        ma, _, out_it = await combo2.chat({"messages": [{"role": "user", "content": "x"}]}, stream=True)
        assert ma == 200
        assert await anext(out_it) == b"data: dau\n\n"
        t2 = asyncio.create_task(anext(out_it))
        await it_giua.da_doi.wait()
        t2.cancel()
        with pytest.raises(asyncio.CancelledError):
            await t2
        assert it_giua.aclose_count == 1

    asyncio.run(chay())


# ───────────── Bất biến bổ sung ─────────────


@pytest.mark.parametrize("kieu_loi", ["500", "connect_error"])
def test_bo_sung_5xx_va_loi_mang_chi_thu_toi_da_them_1_khoa(kieu_loi):
    def xu_ly(req: httpx.Request, khoa: str, idx: int) -> httpx.Response:
        if kieu_loi == "connect_error":
            raise httpx.ConnectError("khong noi duoc", request=req)
        return _json_resp(500, {"error": {"message": f"may chu loi {khoa}"}})

    async def chay():
        tr = TransportGia(xu_ly)
        ct = _tao_chuyen_tiep([K1, K2, K3], tr)
        try:
            ma, _, body = await ct.chat({"model": "t/m1", "messages": []}, stream=False)
            assert ma == (502 if kieu_loi == "connect_error" else 500)
            # 3 khoá nhưng chỉ gọi tối đa 2 lần (da_thu_lai)
            assert [c["khoa"] for c in tr.calls] == [K1, K2]
            assert ct._nghi == {}
            assert ct._nghi_ma == {}
        finally:
            await ct.dung()

        tr_kn = TransportGia(xu_ly)
        ct_kn = _tao_chuyen_tiep([K1, K2, K3], tr_kn)
        try:
            khoa_ok, (ma_kn, _, _) = await ct_kn.goi_kha_nang(
                "anh",
                "tạo ảnh",
                "POST",
                f"{ct_kn.base_url}/images/generations",
                json_than={"prompt": "x"},
                tieu_de=ct_kn._tieu_de_day_du,
            )
            assert khoa_ok is None
            assert ma_kn == (502 if kieu_loi == "connect_error" else 500)
            assert [c["khoa"] for c in tr_kn.calls] == [K1, K2]
            assert ct_kn._kn == {}
        finally:
            await ct_kn.dung()

    asyncio.run(chay())


def test_bo_sung_nhi_phan_256_byte_va_header_allowlist():
    du_lieu_goc = bytes(range(256))
    sha_goc = hashlib.sha256(du_lieu_goc).hexdigest()
    headers_thuong_nguon = {
        "Content-Type": "audio/ogg",
        "Set-Cookie": "sid=khong-duoc-lot; HttpOnly",
        "Server": "secret-upstream/9.9",
        "X-Powered-By": "SecretRuntime",
        "X-Extra": "bi-loc",
    }

    async def chay():
        # Stream nhị phân (noi) chia nhiều khúc
        luong = LuongByteGia([du_lieu_goc[:90], du_lieu_goc[90:190], du_lieu_goc[190:]])
        tr = TransportGia(lambda req, k, i: httpx.Response(200, headers=headers_thuong_nguon, stream=luong))
        ct = _tao_chuyen_tiep([K1], tr)
        try:
            ma, hd, it = await ct.noi({"model": "t/tts", "input": "byte"})
            assert ma == 200
            assert hd == {"content-type": "audio/ogg"}
            nhan = b"".join(await _doc_het_async_iter(it))
            assert nhan == du_lieu_goc
            assert hashlib.sha256(nhan).hexdigest() == sha_goc
            assert luong.aclose_count == 1
        finally:
            await ct.dung()

        # Non-stream (doc_phan_hoi_co_tran qua goi_kha_nang)
        luong2 = LuongByteGia([du_lieu_goc[:128], du_lieu_goc[128:]])
        tr2 = TransportGia(lambda req, k, i: httpx.Response(200, headers=headers_thuong_nguon, stream=luong2))
        ct2 = _tao_chuyen_tiep([K1], tr2)
        try:
            khoa_ok, (ma2, hd2, body2) = await ct2.goi_kha_nang(
                "anh",
                "tạo ảnh",
                "POST",
                f"{ct2.base_url}/images/generations",
                json_than={"prompt": "bin"},
                tieu_de=ct2._tieu_de_day_du,
                stream=False,
                kieu_mac_dinh="application/octet-stream",
            )
            assert khoa_ok == K1 and ma2 == 200
            assert hd2 == {"content-type": "audio/ogg"}
            assert body2 == du_lieu_goc
            assert hashlib.sha256(body2).hexdigest() == sha_goc
            assert luong2.aclose_count == 1
        finally:
            await ct2.dung()

    asyncio.run(chay())


def test_bo_sung_timeout_send_doc_phan_hoi_va_combo(monkeypatch):
    async def chay():
        # 1) ReadTimeout lúc send (3 khoá -> thử tối đa 2 lần rồi trả 504 timeout)
        def xl_read_timeout(req, khoa, idx):
            raise httpx.ReadTimeout("het gio send", request=req)

        tr1 = TransportGia(xl_read_timeout)
        ct1 = _tao_chuyen_tiep([K1, K2, K3], tr1)
        try:
            ma, _, body = await ct1.chat({"model": "t/m1", "messages": []}, stream=False)
            assert ma == 504
            assert json.loads(body)["error"]["code"] == "timeout"
            assert len(tr1.calls) == 2
            assert ct1._nghi == {}
        finally:
            await ct1.dung()

        # 2) TimeoutError trong doc_phan_hoi_co_tran (trực tiếp + qua ChuyenTiepOpenAI.chat)
        chan = asyncio.Event()
        s_truc_tiep = LuongByteGia([b"dau", lambda: chan.wait()])
        r_truc_tiep = httpx.Response(200, headers={"content-type": "application/json"}, stream=s_truc_tiep)
        with pytest.raises(TimeoutError):
            await doc_phan_hoi_co_tran(r_truc_tiep, tran_bytes=1024, tran_giay=0.05)
        assert s_truc_tiep.aclose_count == 1

        monkeypatch.setenv("WEB2API_PHAN_HOI_TOI_DA_GIAY", "0.05")
        s_ct = LuongByteGia([b"{", lambda: chan.wait()])
        tr2 = TransportGia(lambda req, k, i: httpx.Response(200, headers={"content-type": "application/json"}, stream=s_ct))
        ct2 = _tao_chuyen_tiep([K1], tr2)
        try:
            ma2, _, body2 = await ct2.chat({"model": "t/m1", "messages": []}, stream=False)
            assert ma2 == 504
            assert json.loads(body2)["error"]["code"] == "upstream_timeout"
            assert s_ct.aclose_count == 1
        finally:
            await ct2.dung()

        # 3) WEB2API_COMBO_TOI_DA_GIAY -> 504 combo_timeout (cả non-stream và stream chờ byte đầu)
        monkeypatch.setenv("WEB2API_COMBO_TOI_DA_GIAY", "0.1")

        class _ModCham:
            def __init__(self):
                self.aclose_count = 0

            async def chat(self, body, stream=False):
                if not stream:
                    await asyncio.sleep(0.5)
                    return 200, {"content-type": "application/json"}, b"{}"
                s_mod = self

                class _ItCham:
                    def __aiter__(self):
                        return self

                    async def __anext__(self):
                        await asyncio.sleep(0.5)
                        return b"data: tre\n\n"

                    async def aclose(self):
                        s_mod.aclose_count += 1

                return 200, {"content-type": "text/event-stream"}, _ItCham()

        mod_cham = _ModCham()
        combo_cfg = {"ten": "cb_to", "buoc": [{"model": "pa/m", "bat": True}, {"model": "pb/m", "bat": True}]}
        runner = BoDieuPhoiCombo("cb_to", combo_cfg, None, None, phan_giai=lambda m: (f"id-{m[:2]}", mod_cham))

        with pytest.raises(LoiOpenAI) as exc1:
            await runner.chat({"messages": [{"role": "user", "content": "x"}]}, stream=False)
        assert exc1.value.ma == 504
        assert exc1.value.than["error"]["code"] == "combo_timeout"

        bo_cau_chi._states.clear()
        with pytest.raises(LoiOpenAI) as exc2:
            await runner.chat({"messages": [{"role": "user", "content": "x"}]}, stream=True)
        assert exc2.value.ma == 504
        assert exc2.value.than["error"]["code"] == "combo_timeout"
        assert mod_cham.aclose_count == 1

    asyncio.run(chay())


# ───────────── Kiểm chứng bộ chứng cứ Đợt 6 ─────────────


def _trich_tong_ca(data: Any) -> int:
    if isinstance(data, list):
        return len(data)
    if isinstance(data, dict):
        for k in ("tong_ca", "tong_so_ca", "total_cases", "total", "so_ca", "tong_luot", "count", "tong"):
            v = data.get(k)
            if isinstance(v, int) and not isinstance(v, bool):
                return v
        for k in ("cases", "ca", "ket_qua", "results"):
            v = data.get(k)
            if isinstance(v, (list, dict)):
                return len(v)
        for k in ("summary", "tong_hop", "thong_ke"):
            if k in data:
                sub = _trich_tong_ca(data[k])
                if sub > 0:
                    return sub
    return 0


def test_evidence_dot6_tong_hop_va_cac_tep_json():
    assert EVIDENCE_DIR.is_dir(), f"Thiếu thư mục chứng cứ {EVIDENCE_DIR}"
    tong_hop_path = EVIDENCE_DIR / "tong_hop.json"
    assert tong_hop_path.is_file(), f"Thiếu tệp {tong_hop_path}"

    json_files = sorted(EVIDENCE_DIR.rglob("*.json"))
    assert json_files and tong_hop_path in json_files

    duong_dan_cam = [
        str(REPO_ROOT),
        str(REPO_ROOT.parent),
        *[str(p) for p in REPO_ROOT.parents[1:3] if str(p) != "/"],
        "/opt/",
        "/home/",
        "/Users/",
        "/root/",
    ]
    mau_root_tran = re.compile(r'(^|["\'\s:=])/root(?=[/"\'\s:,])')

    tong_hop_data = None
    for p in json_files:
        text = p.read_text(encoding="utf-8")
        parsed = json.loads(text)
        if p == tong_hop_path:
            tong_hop_data = parsed
        assert "thu-nghiem-dot6-" not in text, f"Lộ khoá thử nghiệm thô trong {p.name}"
        for cam in duong_dan_cam:
            assert cam not in text, f"Lộ đường dẫn máy thật ({cam}) trong {p.name}"
        assert mau_root_tran.search(text) is None, f"Lộ đường dẫn /root trong {p.name}"

    assert _trich_tong_ca(tong_hop_data) > 0, f"tong_hop.json phải có tổng ca > 0: {tong_hop_data}"
