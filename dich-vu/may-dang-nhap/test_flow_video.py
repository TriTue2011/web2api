"""Flow tạo video và ảnh: hỏng giữa chừng vẫn giữ mã việc và mã lỗi thật, không dùng token hết hạn. Trình duyệt và Google đều giả."""
from __future__ import annotations

import asyncio
import base64
import contextlib
import json
import re
import time

import pytest

import _gia_goi  # noqa: F401
from src import browser_pool
from src.solvers import flow_google, flow_rest, flow_rpc
from src.solvers.flow_rest import LoiFlowRest


def _token(con: float) -> str:
    doan = lambda d: base64.urlsafe_b64encode(json.dumps(d).encode()).rstrip(b"=").decode()  # noqa: E731
    return ".".join([doan({"alg": "x"}), doan({"exp": time.time() + con}), "gia"])


class Trang:
    """Trang giả: `dap` là lần lượt kết quả từng lượt gọi mã trong trang; số giây thì treo chừng ấy."""
    url = "https://labs.google/fx/tools/flow"

    def __init__(self, *dap):
        self.dap = list(dap)

    async def evaluate(self, *_):
        d = self.dap.pop(0)
        if isinstance(d, (int, float)):
            await asyncio.sleep(d)
        return d


@pytest.fixture(autouse=True)
def _sach(monkeypatch):
    flow_rest._token_cache.clear()

    async def ma(*_, **__):
        return "ma-gia", "khoa-gia"

    monkeypatch.setattr(flow_google, "_get_recaptcha_token", ma)


def _mo(monkeypatch, trang):
    @contextlib.asynccontextmanager
    async def page(**_):
        yield trang

    monkeypatch.setattr(browser_pool.pool, "page", page)


def _gui(monkeypatch, *dap, timeout=5.0):
    flow_rest._token_cache["a"] = ("ya29.gia", time.time() + 999)
    _mo(monkeypatch, Trang(*dap))
    return asyncio.run(flow_rest._goi_video_trong_trang("a", True, "https://gia", lambda _: {}, "VIDEO_GENERATION", timeout=timeout))


@pytest.mark.parametrize("ma", [429, 503])
def test_loi_dang_chu_van_giu_ma_http(monkeypatch, ma):
    with pytest.raises(LoiFlowRest) as e:
        _gui(monkeypatch, {"status": ma}, {"status": ma, "data": "<html>bận</html>"})
    assert e.value.status == ma and "bận" in e.value.message


def test_401_thi_bo_token_dang_nho(monkeypatch):
    with pytest.raises(LoiFlowRest) as e:
        _gui(monkeypatch, {"status": 401}, {"status": 401, "data": {"error": {"message": "hết hạn"}}})
    assert e.value.status == 401 and "a" not in flow_rest._token_cache


def test_gui_treo_thi_dung_dung_han(monkeypatch):
    dau = time.monotonic()
    with pytest.raises(LoiFlowRest) as e:
        _gui(monkeypatch, 5, timeout=0.2)
    assert e.value.status == 504 and time.monotonic() - dau < 2


def test_token_het_han_khong_dung_khong_nho(monkeypatch):
    async def rinh(*_, **__):
        return "ya29.moi"

    monkeypatch.setattr(flow_google, "_capture_bearer", rinh)
    assert asyncio.run(flow_rest._bearer_tu_trang(Trang(_token(-10)), "a")) == "ya29.moi"
    # Còn 10 phút thì dùng được nhưng không nhớ quá hạn thật của nó.
    flow_rest._token_cache.clear()
    con = _token(600)
    assert asyncio.run(flow_rest._bearer_tu_trang(Trang(con), "a")) == con
    assert flow_rest._token_cache["a"][1] < time.time() + 600


def _tao(monkeypatch, luot, gen=("g1", "g2"), cho=5.0):
    """Google đã nhận việc; `luot` là kết quả từng lượt tra (lặp lại lượt cuối), lỗi thì ném, số thì treo."""
    async def nhan(*_, **__):
        return {}

    luot = list(luot)

    async def tra(**_):
        kq = luot.pop(0) if len(luot) > 1 else luot[0]
        if isinstance(kq, Exception):
            raise kq
        if isinstance(kq, (int, float)):
            await asyncio.sleep(kq)
        return {k: dict(v) for k, v in kq.items()}

    monkeypatch.setattr(flow_rest, "_goi_video_trong_trang", nhan)
    monkeypatch.setattr(flow_rest, "doc_gen_ids", lambda _: list(gen))
    monkeypatch.setattr(flow_rest, "trang_thai_video", tra)
    return asyncio.run(flow_rest.tao_video(profile="a", project_id="p", prompt="x", cho_xong=True, cho_toi_da=cho, nhip=0.01))


XONG = lambda g: {"status": "COMPLETED", "url": f"https://gia/{g}"}  # noqa: E731
CHUA_LINK = {"status": "COMPLETED", "url": ""}
CHAY = {"status": "PROCESSING", "url": ""}


def test_chua_co_link_thi_tra_lai(monkeypatch):
    ket = _tao(monkeypatch, [{"g1": CHUA_LINK}, {"g1": XONG("g1")}], gen=("g1",))
    assert [v["id"] for v in ket["data"]] == ["g1"]


def test_mai_khong_co_link_thi_noi_dung_ly_do_kem_ma(monkeypatch):
    with pytest.raises(LoiFlowRest) as e:
        _tao(monkeypatch, [{"g1": CHUA_LINK}], gen=("g1",), cho=0.1)
    assert "chưa lấy được link" in e.value.message and e.value.gen_ids == ["g1"]


def test_tra_loi_tam_thoi_thi_thu_lai(monkeypatch):
    ket = _tao(monkeypatch, [LoiFlowRest(503, "bận"), {"g1": XONG("g1"), "g2": XONG("g2")}])
    assert len(ket["data"]) == 2


def test_tra_hong_han_van_tra_ma_viec(monkeypatch):
    from src.main import _loi_flow_rest

    with pytest.raises(LoiFlowRest) as e:
        _tao(monkeypatch, [LoiFlowRest(403, "cấm")])
    assert e.value.status == 403 and e.value.gen_ids == ["g1", "g2"]
    ra = _loi_flow_rest(e.value)
    assert ra.status_code == 403 and "g1, g2" in ra.detail


def test_het_han_noi_ro_video_con_dang_dung(monkeypatch):
    ket = _tao(monkeypatch, [{"g1": XONG("g1"), "g2": CHAY}], cho=0.1)
    assert [v["id"] for v in ket["data"]] == ["g1"] and ket["dang_xu_ly"] == ["g2"]


def test_mot_luot_tra_treo_khong_vuot_han_cho(monkeypatch):
    dau = time.monotonic()
    with pytest.raises(LoiFlowRest) as e:
        _tao(monkeypatch, [5], cho=0.2)
    assert e.value.status == 504 and time.monotonic() - dau < 2


def test_giu_dung_duong_cua_tai_khoan_google_thu_hai():
    mau = re.search(r"pathname\.match\(new RegExp\('([^']+)'\)\)", flow_rpc.POST_RPC)[1]
    assert re.match(mau, "/u/1/project/x")[0] == "/u/1"


def test_ten_anh_co_dau_ngoac_van_tao_manh_reference():
    phan = flow_rest.tach_prompt_theo_anh(
        "Lan (1) đi dạo cùng Lana",
        [{"name": "Lan (1).jpg", "mediaId": "m1"}],
    )
    assert phan == [
        {"reference": {"media": {"handle": "Lan (1).jpg", "mediaId": "m1"}}},
        {"text": " đi dạo cùng Lana"},
    ]
    # «Lan» không được khớp vào giữa «Lana».
    assert flow_rest.tach_prompt_theo_anh(
        "Lana đi dạo", [{"name": "Lan.jpg", "mediaId": "m2"}]
    ) == [{"text": "Lana đi dạo"}]


@pytest.mark.parametrize("so", [0, 5])
def test_so_anh_ngoai_1_4_thi_tu_choi_truoc_khi_mo_trang(monkeypatch, so):
    _mo(monkeypatch, None)
    with pytest.raises(ValueError, match="1 đến 4"):
        asyncio.run(flow_rest.tao_anh(profile="a", project_id="p", prompt="x", count=so))
