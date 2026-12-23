"""Chrome thật: mục «Riêng tư khi hỏi AI ngoài nhà» ở tab Bảo mật.

Đường `/api/rieng-tu` chỉ có ở lõi Rust (kiểm ở `rust/may-chu/tests/rieng_tu.rs`); ở đây gắn đường giả cùng hợp đồng
để kiểm phần giao diện. Lõi không có đường này thì cả mục phải ẩn.
"""

from __future__ import annotations

import pytest
from fastapi import Request
from fastapi.routing import APIRoute

from app import so_module
from app.main import app
from gia import MayChuThat
from ui_chung import CO_CHROME, dang_nhap_quan_tri, trang, trinh_duyet  # noqa: F401

pytestmark = pytest.mark.skipif(not CO_CHROME, reason="cần Chrome")

NUT = "document.querySelector('[data-mo-muc=\"rieng-tu\"]')"


@pytest.fixture
def loi_that(tmp_path, monkeypatch):
    monkeypatch.setenv("WEB2API_DATA", str(tmp_path / "data"))
    monkeypatch.setenv("WEB2API_ADMIN_KEY", "khoa-quan-tri-gia-rieng-tu-0123456789")
    monkeypatch.setattr(so_module, "THU_MUC_ANH", tmp_path / "anh-rong")
    with MayChuThat(app, lifespan="on") as w:
        yield w


@pytest.fixture
def duong_gia():
    kho = {"che_chu": True, "tep_ra_ngoai": True, "tu_rieng": ["bé Bông"]}

    async def xem():
        return kho

    async def dat(req: Request):
        kho.update(await req.json())
        return kho

    async def thu(req: Request):
        return {"gui_di": "[[SDT_1]] <img src=x onerror=window.hong=1>", "da_che": {"SDT": 1}}

    them = [APIRoute("/api/rieng-tu", xem, methods=["GET"]), APIRoute("/api/rieng-tu", dat, methods=["PUT"]),
            APIRoute("/api/rieng-tu/thu", thu, methods=["POST"])]
    app.router.routes[:0] = them
    yield kho
    for r in them:
        app.router.routes.remove(r)


def _mo(trang, w):
    dang_nhap_quan_tri(trang, w.url)
    trang.di(f"{w.url}/He-thong-Bao-mat.dc.html?tab=bao-mat", mo_muc=False)
    trang.cho("!!document.getElementById('hai-buoc')")


def test_loi_khong_co_duong_nay_thi_an_ca_muc(trang, loi_that):
    _mo(trang, loi_that)
    trang.cho("!!document.getElementById('mat-khau-xem-trinh-duyet')")
    assert not trang.js("!!document.getElementById('rieng-tu')")


def test_doi_luu_va_xem_truoc(trang, loi_that, duong_gia):
    _mo(trang, loi_that)
    trang.cho(f"!!{NUT}")
    assert "Đang che" in trang.js(f"{NUT}.textContent")
    trang.bam(NUT)
    trang.cho("!!document.getElementById('rt-tu')")
    assert trang.js("document.getElementById('rt-tu').value") == "bé Bông"
    assert trang.js("document.getElementById('rt-che').checked") and not trang.js("document.getElementById('rt-tep').checked")

    trang.js("document.getElementById('rt-tep').click()")
    go = "((o, v) => { o.value = v; o.dispatchEvent(new Event('input', {bubbles: true})); })"
    trang.js(f"{go}(document.getElementById('rt-tu'), 'bé Bông\\n\\n Ngõ Cây Đa ')")
    trang.bam("document.getElementById('rt-luu')")
    trang.cho("!!document.getElementById('rt-tin')")
    assert duong_gia == {"che_chu": True, "tep_ra_ngoai": False, "tu_rieng": ["bé Bông", "Ngõ Cây Đa"]}
    assert "Cấm gửi ảnh" in trang.js(f"{NUT}.textContent")

    trang.js(f"{go}(document.getElementById('rt-thu'), 'số 0912345678')")
    trang.cho("!document.getElementById('rt-nut-thu').disabled")
    trang.bam("document.getElementById('rt-nut-thu')")
    trang.cho("!!document.getElementById('rt-kq')")
    assert trang.js("document.getElementById('rt-kq').textContent").startswith("[[SDT_1]] <img")
    assert not trang.js("!!window.hong"), "chữ trả về phải hiện như chữ, không thành thẻ HTML"
