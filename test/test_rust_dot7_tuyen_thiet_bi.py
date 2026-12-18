"""Hồi quy hợp đồng HTTP và quyền của bảy tuyến thiết bị đợt 7."""

import asyncio
import json

import pytest
from starlette.requests import Request

from app import thiet_bi
from gia import ghi_thu_muc
from test_web2api_thiet_bi import QT, mau_module_thiet_bi, moi_truong


GOC = "/api/thiet-bi"
THUC_THE = f"{GOC}/tbgia.den"
SU_KIEN = f"{GOC}/su-kien"


def _khoa_khach(client, *pham_vi):
    r = client.post(
        "/api/khoa-khach", headers=QT,
        json={"nhan": "Khoá khách kiểm thử đợt 7", "pham_vi": list(pham_vi)},
    )
    assert r.status_code == 200
    return {"Authorization": f"Bearer {r.json()['khoa']['khoa']}"}


@pytest.fixture
def hai_module(moi_truong):
    client, data, so = moi_truong
    modules = (("thiet-bi-gia", "tbgia"), ("thiet-bi-khac", "tbkhac"))
    for ma, tien_to in modules:
        tep = mau_module_thiet_bi(ma, tien_to, loai="loai_mo_dot7")
        ghi_thu_muc(data / "modules" / ma, tep)
    assert client.post("/api/modules/nap-lai", headers=QT).status_code == 200
    for ma, _ in modules:
        r = client.post(f"/api/modules/{ma}/cai", headers=QT, json={"cau_hinh": {}})
        assert r.status_code == 200
    return client, so


@pytest.mark.parametrize(("phuong_thuc", "duong"), [
    ("GET", GOC),
    ("GET", SU_KIEN),
    ("POST", SU_KIEN),
    ("GET", THUC_THE),
    ("PUT", f"{THUC_THE}/rui-ro"),
    ("POST", f"{THUC_THE}/xac-nhan"),
    ("POST", f"{THUC_THE}/hanh-dong"),
])
def test_dot7_bay_tuyen_thieu_khoa_tra_401(moi_truong, phuong_thuc, duong):
    client, _, _ = moi_truong
    r = client.request(phuong_thuc, duong)
    assert r.status_code == 401


@pytest.mark.parametrize(("phuong_thuc", "duoi"), [
    ("PUT", "rui-ro"),
    ("POST", "xac-nhan"),
])
def test_dot7_khach_khong_nang_quyen_len_quan_tri(hai_module, phuong_thuc, duoi):
    client, _ = hai_module
    hd = _khoa_khach(client, "thiet_bi:doc", "thiet_bi:ghi")
    r = client.request(phuong_thuc, f"{THUC_THE}/{duoi}", headers=hd, json={"rui_ro": "ghi"})
    assert r.status_code == 403
    assert r.json()["error"]["code"] == "forbidden"

    chi_tiet = client.get(THUC_THE, headers=QT)
    assert chi_tiet.status_code == 200
    assert chi_tiet.json()["thuc_the"]["cho_xac_nhan"] is True


def test_dot7_doi_id_khong_vuot_pham_vi_module(hai_module):
    client, so = hai_module
    hd = _khoa_khach(client, "thiet_bi:doc@thiet-bi-gia", "thiet_bi:ghi@thiet-bi-gia")
    assert client.get(f"{GOC}/tbkhac.den", headers=QT).status_code == 200
    assert client.get(THUC_THE, headers=hd).status_code == 200

    r = client.get(GOC, headers=hd)
    assert r.status_code == 200
    danh_muc = r.json()
    assert danh_muc["module"] == ["thiet-bi-gia"]
    assert danh_muc["loai"] == ["den", "khoa", "loai_la_chua_biet"]
    assert all(e["module"] == "thiet-bi-gia" for e in danh_muc["thuc_the"])
    thuc_the_la = next(e for e in danh_muc["thuc_the"] if e["loai"] == "loai_la_chua_biet")
    assert thuc_the_la["thuoc_tinh"]["gia_tri_tho"] == 42
    assert thuc_the_la["tinh_nang"] == ["doc_so_lieu"]
    assert client.get(GOC, headers=hd, params={"module": "thiet-bi-khac"}).status_code == 403

    for phuong_thuc, duoi, tham_so in (
        ("GET", "", {}),
        ("POST", "/hanh-dong", {"json": {"hanh_dong": "bat"}}),
    ):
        r = client.request(phuong_thuc, f"{GOC}/tbkhac.den{duoi}", headers=hd, **tham_so)
        assert r.status_code == 403
        assert r.json()["error"]["code"] == "insufficient_scope"
    assert so.dang_chay["thiet-bi-khac"].da_chay == []

    r = client.post(f"{THUC_THE}/hanh-dong", headers=hd, json={"hanh_dong": "bat"})
    assert r.status_code == 202
    assert r.json()["cho_phe_duyet"] is True


def test_dot7_rui_ro_va_gioi_han_ly_do_unicode(hai_module):
    client, so = hai_module
    for phuong_thuc, duoi, ma in (
        ("PUT", "rui-ro", "invalid_value"),
        ("POST", "xac-nhan", "invalid_request"),
    ):
        r = client.request(
            phuong_thuc, f"{THUC_THE}/{duoi}", headers=QT, json={"rui_ro": "muc_la"},
        )
        assert r.status_code == 400
        assert r.json()["error"]["code"] == ma

    r = client.post(f"{THUC_THE}/xac-nhan", headers=QT)
    assert r.status_code == 200
    assert r.json() == {"ok": True, "id": "tbgia.den"}
    r = client.put(f"{THUC_THE}/rui-ro", headers=QT, json={"rui_ro": "ghi"})
    assert r.status_code == 200
    assert r.json() == {"ok": True, "id": "tbgia.den", "rui_ro": "ghi"}

    ly_do = "đ🟢" * 250
    r = client.post(
        f"{THUC_THE}/hanh-dong", headers=QT, json={"hanh_dong": "bat", "ly_do": ly_do},
    )
    assert r.status_code == 200
    assert r.json()["ok"] is True
    r = client.post(
        f"{THUC_THE}/hanh-dong", headers=QT, json={"hanh_dong": "bat", "ly_do": ly_do + "đ"},
    )
    assert r.status_code == 400
    assert r.json()["error"]["code"] == "invalid_request"
    assert len(so.dang_chay["thiet-bi-gia"].da_chay) == 1


def test_dot7_quyen_su_kien_va_khung_sse(hai_module, monkeypatch):
    client, _ = hai_module
    hd_doc = _khoa_khach(client, "thiet_bi:doc")
    hd_nghe = _khoa_khach(client, "thiet_bi:su_kien_doc")
    hd_gui = _khoa_khach(client, "thiet_bi:su_kien")
    noi_dung = {"id": "tbgia.den", "loai": "mo_rong.v1:moi", "gia_tri": "Đủ\ndòng"}

    assert client.post(SU_KIEN, headers=hd_nghe, json=noi_dung).status_code == 403
    assert client.post(SU_KIEN, headers=hd_gui, json={**noi_dung, "id": "tbgia.thieu"}).status_code == 404
    r = client.post(SU_KIEN, headers=hd_gui, json={**noi_dung, "loai": "sai mã"})
    assert r.status_code == 400
    assert r.json()["error"]["code"] == "invalid_request"

    # Luồng hữu hạn cho TestClient. Vẫn đi qua định dạng khung và nhánh huỷ đăng ký của tuyến.
    hang = asyncio.Queue()
    da_phat, da_huy = [], []

    async def phat(su_kien):
        da_phat.append(su_kien)
        hang.put_nowait(su_kien)

    async def dang_ky(**_):
        return hang

    async def huy(hang_doi):
        da_huy.append(hang_doi)

    async def da_ngat(_):
        return hang.empty()

    monkeypatch.setattr(thiet_bi.BO_PHAT, "phat", phat)
    monkeypatch.setattr(thiet_bi.BO_PHAT, "dang_ky", dang_ky)
    monkeypatch.setattr(thiet_bi.BO_PHAT, "huy", huy)
    monkeypatch.setattr(Request, "is_disconnected", da_ngat)

    assert client.get(SU_KIEN, headers=hd_doc).status_code == 403
    r = client.post(SU_KIEN, headers=hd_gui, json={**noi_dung, "nguon": "quan_tri"})
    assert r.status_code == 200
    assert r.json() == {"ok": True}
    su_kien, = da_phat
    assert su_kien["nguon"].startswith("khach:")
    assert su_kien["thuc_the"] == noi_dung["id"]
    assert su_kien["loai"] == noi_dung["loai"]
    assert su_kien["gia_tri"] == noi_dung["gia_tri"]
    assert su_kien["luc"]

    r = client.get(SU_KIEN, headers=hd_nghe)
    assert r.status_code == 200
    assert r.headers["content-type"].startswith("text/event-stream")
    assert r.content == f"data: {json.dumps(su_kien, ensure_ascii=False)}\n\n".encode()
    assert da_huy == [hang]
