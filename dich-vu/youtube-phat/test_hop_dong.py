"""Test hợp đồng 10 route API — NV153 đợt A.

10 route: health, search, status, history, stop, session, playlists GET+POST,
session/outputs, stream, play. Mã lỗi khớp c2a: 401 invalid_auth khi sai Bearer,
400 invalid_request khi thân rỗng/sai, thân playlists > 400_000 B bị chặn.
"""
from __future__ import annotations

import json

import pytest
from fastapi.testclient import TestClient

import dich_vu
import playlists
import streaming
from conftest import tieu_de_xac_thuc
from ho_tro_chung import VIDEO_ID_GIA, dat_giai_lai_stream, duong_dan_luong


@pytest.fixture()
def client(ung_dung):
    app, token, thu_muc = ung_dung
    with TestClient(app) as c:
        yield c, token, thu_muc, app


# ---------------------------------------------------------------- health

def test_health_ok(client):
    c, token, _, _ = client
    r = c.get("/api/integration/health", headers=tieu_de_xac_thuc(token))
    assert r.status_code == 200
    body = r.json()
    assert body["success"] is True
    assert body["status"] == "ok"
    assert body["api_version"] and body["app_version"]
    assert "search" in body["capabilities"] and "youtube_stream" in body["capabilities"]
    assert "youtube" in body["sources"]


def test_health_sai_bearer_401(client):
    c, token, _, _ = client
    assert c.get("/api/integration/health").status_code == 401
    r = c.get("/api/integration/health",
              headers={"Authorization": "Bearer sai-hoan-toan"})
    assert r.status_code == 401
    assert r.json() == {"error": "invalid_auth"}


_CAC_ROUTE_CAN_BEARER = [
    ("GET", "/api/integration/health", None),
    ("GET", "/api/integration/search?q=x", None),
    ("GET", "/api/integration/status", None),
    ("GET", "/api/integration/history", None),
    ("POST", "/api/integration/stop", None),
    ("POST", "/api/integration/session", {"source": "youtube", "target": VIDEO_ID_GIA}),
    ("GET", "/api/integration/playlists", None),
    ("POST", "/api/integration/playlists", {"action": "list"}),
    ("POST", "/api/integration/session/outputs", {"session_id": "x", "output_entity_ids": []}),
    ("POST", "/api/integration/stream", {"source": "youtube", "target": VIDEO_ID_GIA}),
    ("POST", "/api/integration/play", {"target": VIDEO_ID_GIA}),
]


@pytest.mark.parametrize("method,duong,than", _CAC_ROUTE_CAN_BEARER)
def test_tat_ca_route_deu_401_khi_thieu_bearer(client, method, duong, than):
    c, _, _, _ = client
    r = c.request(method, duong, json=than)
    assert r.status_code == 401, duong
    assert r.json()["error"] == "invalid_auth"


# ---------------------------------------------------------------- search

def test_search_ok(client, monkeypatch):
    c, token, _, _ = client
    monkeypatch.setenv("YTDLP_GIA_KICH_BAN", "tim_kiem_ok")
    r = c.get("/api/integration/search", params={"q": "nhac gia", "limit": 2},
              headers=tieu_de_xac_thuc(token))
    assert r.status_code == 200
    body = r.json()
    assert body["success"] is True and body["source"] == "youtube"
    assert body["total"] == 2
    assert body["items"][0]["id"] == VIDEO_ID_GIA
    assert body["items"][0]["title"] == "Bai tim kiem gia 1"


def test_search_tham_so_sai_400(client):
    c, token, _, _ = client
    h = tieu_de_xac_thuc(token)
    assert c.get("/api/integration/search", params={"q": ""}, headers=h).json()["error"] \
        == "invalid_search_query"
    assert c.get("/api/integration/search", params={"q": "x", "limit": 99}, headers=h).json()["error"] \
        == "invalid_search_query"
    r = c.get("/api/integration/search", params={"q": "x", "source": "nguon-la"}, headers=h)
    assert r.status_code == 400 and r.json()["error"] == "invalid_search_source"


def test_search_that_bai_502(client, monkeypatch):
    c, token, _, _ = client
    monkeypatch.setenv("YTDLP_GIA_KICH_BAN", "tim_kiem_loi")
    r = c.get("/api/integration/search", params={"q": "x"}, headers=tieu_de_xac_thuc(token))
    assert r.status_code == 502
    assert r.json()["error"] == "search_unavailable"


# ---------------------------------------------------------------- status / history

def test_status_idle_khi_moi(client):
    c, token, _, _ = client
    r = c.get("/api/integration/status", headers=tieu_de_xac_thuc(token))
    assert r.status_code == 200
    body = r.json()
    assert body["success"] is True
    assert body["state"] == "idle"
    assert body["sessions"] == []
    assert body["history_count"] == 0


def test_history_rong_khi_moi(client):
    c, token, _, _ = client
    r = c.get("/api/integration/history", headers=tieu_de_xac_thuc(token))
    assert r.status_code == 200
    assert r.json() == {"success": True, "items": [], "total": 0}


# ---------------------------------------------------------------- session / stop / outputs

def test_session_post_ok(client):
    c, token, _, _ = client
    r = c.post("/api/integration/session",
               json={"source": "youtube", "target": VIDEO_ID_GIA,
                     "output_entity_ids": ["media_player.loa_gia"]},
               headers=tieu_de_xac_thuc(token))
    assert r.status_code == 200
    body = r.json()
    assert body["success"] is True
    phien = body["session"]
    assert phien["item"]["id"] == VIDEO_ID_GIA
    assert phien["output_entity_ids"] == ["media_player.loa_gia"]
    # /status phản ánh đúng phiên vừa tạo (đọc trạng thái thật, không cache)
    trang_thai = c.get("/api/integration/status", headers=tieu_de_xac_thuc(token)).json()
    assert trang_thai["state"] == phien["state"]


@pytest.mark.parametrize("than,ma_loi", [
    ({}, "invalid_request"),                       # thân rỗng
    ({"source": "youtube"}, "invalid_youtube_target"),  # thiếu target -> target rỗng
    ({"source": "youtube", "target": "khong-phai-id"}, "invalid_youtube_target"),
    ({"source": "nguon-la", "target": "x"}, "unsupported_session_source"),
])
def test_session_post_than_sai_400(client, than, ma_loi):
    c, token, _, _ = client
    r = c.post("/api/integration/session", json=than, headers=tieu_de_xac_thuc(token))
    assert r.status_code == 400
    assert r.json()["error"] == ma_loi


def test_stop_dung_phien(client):
    c, token, _, _ = client
    h = tieu_de_xac_thuc(token)
    tao = c.post("/api/integration/session",
                 json={"source": "youtube", "target": VIDEO_ID_GIA}, headers=h).json()
    sid = tao["session"]["session_id"]
    r = c.post("/api/integration/stop", json={"session_id": sid}, headers=h)
    assert r.status_code == 200
    body = r.json()
    assert body["success"] is True and body["stopped"] is True
    assert body["session"]["state"] == "idle"
    assert c.get("/api/integration/status", headers=h).json()["state"] == "idle"


def test_stop_than_sai_400(client):
    c, token, _, _ = client
    r = c.post("/api/integration/stop", json={}, headers=tieu_de_xac_thuc(token))
    assert r.status_code == 400
    assert r.json()["error"] == "invalid_session_revision"


def test_session_outputs_ok_va_sai(client):
    c, token, _, _ = client
    h = tieu_de_xac_thuc(token)
    tao = c.post("/api/integration/session",
                 json={"source": "youtube", "target": VIDEO_ID_GIA}, headers=h).json()
    sid = tao["session"]["session_id"]
    r = c.post("/api/integration/session/outputs",
               json={"session_id": sid,
                     "output_entity_ids": ["media_player.loa_mot", "media_player.loa_hai"]},
               headers=h)
    assert r.status_code == 200
    body = r.json()
    assert body["success"] is True and body["stopped"] is False
    assert body["session"]["output_entity_ids"] == ["media_player.loa_mot", "media_player.loa_hai"]
    r = c.post("/api/integration/session/outputs",
               json={"session_id": sid, "output_entity_ids": ["den-sai"]}, headers=h)
    assert r.status_code == 400


def test_them_loa_giu_moc_vi_tri(client, monkeypatch):
    c, token, _, app = client
    h = tieu_de_xac_thuc(token)
    loa = ["media_player.loa_mot"]
    tao = c.post("/api/integration/session",
                 json={"source": "youtube", "target": VIDEO_ID_GIA,
                       "output_entity_ids": loa}, headers=h).json()
    sid = tao["session"]["session_id"]
    with monkeypatch.context() as m:
        m.setattr(app.state.core.playback_session, "_timestamp",
                  lambda: "2000-01-01T00:00:00+00:00")
        truoc = app.state.core.tua(sid, 42)
    loa.append("media_player.loa_hai")
    r = c.post("/api/integration/session/outputs",
               json={"session_id": sid, "output_entity_ids": loa}, headers=h)
    assert r.status_code == 200
    sau = r.json()["session"]
    assert sau["output_entity_ids"] == loa
    assert sau["updated_at"] == truoc["updated_at"] == "2000-01-01T00:00:00+00:00"
    assert sau["position"] == truoc["position"] == 42
    assert sau["revision"] > truoc["revision"]


# ---------------------------------------------------------------- playlists

def _bai_gia():
    return {"source": "youtube", "id": VIDEO_ID_GIA,
            "url": f"https://www.youtube.com/watch?v={VIDEO_ID_GIA}",
            "title": "Bai gia", "channel": "Kenh gia", "duration": 185, "thumbnail": ""}


def test_playlists_get_rong(client):
    c, token, _, _ = client
    r = c.get("/api/integration/playlists", headers=tieu_de_xac_thuc(token))
    assert r.status_code == 200
    assert r.json() == {"success": True, "playlists": []}


def test_playlists_tao_them_xoa(client):
    c, token, _, _ = client
    h = tieu_de_xac_thuc(token)
    tao = c.post("/api/integration/playlists",
                 json={"action": "create", "name": "Nhac gia", "items": [_bai_gia()]},
                 headers=h)
    assert tao.status_code == 200
    pl = tao.json()["playlist"]
    assert pl["name"] == "Nhac gia" and len(pl["items"]) == 1
    them = c.post("/api/integration/playlists",
                  json={"action": "add", "id": pl["id"], "items": [_bai_gia()]},
                  headers=h).json()
    assert them["added"] == 0  # trùng bài -> không thêm
    danh_sach = c.get("/api/integration/playlists", headers=h).json()
    assert len(danh_sach["playlists"]) == 1
    xoa = c.post("/api/integration/playlists",
                 json={"action": "delete", "id": pl["id"]}, headers=h)
    assert xoa.status_code == 200
    assert c.get("/api/integration/playlists", headers=h).json()["playlists"] == []


def test_playlists_remove_move_expected_ba_tinh_huong(client):
    # A4/B2, quyết 30/12: có expected thì đối chiếu chặt (hai người cùng
    # xem [A, B, C], người thứ nhất xoá A, người thứ hai gửi index=1 dự
    # kiến xoá B — vị trí đó nay là C nên phải từ chối, không xoá nhầm C);
    # thiếu expected (lệnh cũ chỉ gửi vị trí) thì chạy theo vị trí như
    # trước; expected có mà sai kiểu thì từ chối.
    c, token, _, _ = client
    h = tieu_de_xac_thuc(token)
    ids = ["AAAAAAAAAAA", "BBBBBBBBBBB", "CCCCCCCCCCC"]
    bai = [{**_bai_gia(), "id": ma,
            "url": f"https://www.youtube.com/watch?v={ma}"} for ma in ids]
    tao = c.post("/api/integration/playlists",
                 json={"action": "create", "name": "Ba bai", "items": bai},
                 headers=h)
    assert tao.status_code == 200
    pid = tao.json()["playlist"]["id"]

    def lenh(than):
        return c.post("/api/integration/playlists",
                      json={"id": pid, **than}, headers=h)

    def con_lai():
        danh_sach = c.get("/api/integration/playlists", headers=h).json()
        return [it["id"] for it in danh_sach["playlists"][0]["items"]]

    # Sai kiểu: expected là chuỗi, hoặc id trong expected không phải chuỗi.
    sai_kieu = lenh({"action": "remove", "index": 1, "expected": ids[1]})
    assert sai_kieu.status_code == 400
    assert sai_kieu.json()["error"] == "playlist_changed"
    assert con_lai() == ids

    sai_kieu_move = lenh({"action": "move", "index": 1, "to": 0,
                          "expected": {"source": "youtube", "id": 123}})
    assert sai_kieu_move.status_code == 400
    assert sai_kieu_move.json()["error"] == "playlist_changed"
    assert con_lai() == ids

    # Có expected đúng bài thì chạy; lệch bài (danh sách đã đổi) thì từ chối.
    xoa_a = lenh({"action": "remove", "index": 0,
                  "expected": {"source": "youtube", "id": ids[0]}})
    assert xoa_a.status_code == 200
    assert con_lai() == ids[1:]

    cu = lenh({"action": "remove", "index": 1,
               "expected": {"source": "youtube", "id": ids[1]}})
    assert cu.status_code == 400
    assert cu.json()["error"] == "playlist_changed"
    assert con_lai() == ids[1:]

    chuyen_cu = lenh({"action": "move", "index": 1, "to": 0,
                      "expected": {"source": "youtube", "id": ids[1]}})
    assert chuyen_cu.status_code == 400
    assert chuyen_cu.json()["error"] == "playlist_changed"
    assert con_lai() == ids[1:]

    chuyen = lenh({"action": "move", "index": 0, "to": 1,
                   "expected": {"source": "youtube", "id": ids[1]}})
    assert chuyen.status_code == 200
    assert con_lai() == [ids[2], ids[1]]

    # Thiếu expected (không khoá, hoặc None như lệnh cũ) chạy theo vị trí.
    chuyen_thieu = lenh({"action": "move", "index": 0, "to": 1})
    assert chuyen_thieu.status_code == 200
    assert con_lai() == ids[1:]

    xoa_none = lenh({"action": "remove", "index": 1, "expected": None})
    assert xoa_none.status_code == 200
    assert con_lai() == [ids[1]]

    xoa_thieu = lenh({"action": "remove", "index": 0})
    assert xoa_thieu.status_code == 200
    assert con_lai() == []


def test_playlists_than_qua_400000_bi_chan(client):
    c, token, _, _ = client
    than = {"action": "list", "dem": "x" * 400_001}
    raw = json.dumps(than)
    assert len(raw.encode()) > 400_000
    r = c.post("/api/integration/playlists", content=raw,
               headers={**tieu_de_xac_thuc(token), "Content-Type": "application/json"})
    assert r.status_code == 400
    assert r.json()["error"] == "invalid_request"


def test_playlists_import_ma_chia_se_ttpl1(client):
    c, token, _, _ = client
    ma = playlists.share_code({
        "name": "Nhac chia se",
        "items": [{
            "source": "youtube", "id": VIDEO_ID_GIA,
            "url": f"https://www.youtube.com/watch?v={VIDEO_ID_GIA}",
            "title": "Bai chia se", "channel": "Kenh chia se",
            "duration": 200, "thumbnail": "",
        }],
    })
    assert ma.startswith("TTPL1.")
    r = c.post("/api/integration/playlists",
               json={"action": "import", "text": ma},
               headers=tieu_de_xac_thuc(token))
    assert r.status_code == 200
    pl = r.json()["playlist"]
    assert pl["name"] == "Nhac chia se"
    assert len(pl["items"]) == 1
    assert pl["items"][0]["id"] == VIDEO_ID_GIA


# ---------------------------------------------------------------- stream / play

def test_stream_post_ok(client, monkeypatch, may_chu_gia):
    c, token, _, app = client
    may = may_chu_gia("binh_thuong", b"z" * 1000)
    dat_giai_lai_stream(monkeypatch, may)
    r = c.post("/api/integration/stream",
               json={"source": "youtube", "target": VIDEO_ID_GIA},
               headers=tieu_de_xac_thuc(token))
    assert r.status_code == 200
    body = r.json()
    assert body["success"] is True
    assert "/api/stream/" in body["stream_url"]
    assert body["expires_in"] == 3600
    assert body["media_content_type"] == "audio/mp4"


@pytest.mark.parametrize("thong_tin,ca_si", [
    ({"artist": "Nhóm giả", "channel": "Kênh giả"}, "Nhóm giả"),
    ({"channel": "Kênh giả - Topic", "uploader": "Nguồn giả"}, "Kênh giả"),
    ({"uploader": "Nguồn giả - Topic"}, "Nguồn giả"),
    ({}, None),
])
def test_luong_youtube_thong_tin_bai(thong_tin, ca_si):
    info = {
        "requested_downloads": [{"url": "https://gia.googlevideo.com/am-thanh", "ext": "m4a"}],
        "title": "Bài giả",
        "thumbnail": "https://anh.example/bia.jpg",
        "duration": 185.5,
        **thong_tin,
    }
    luong = streaming.resolve_youtube_audio(VIDEO_ID_GIA, extractor=lambda url, timeout: info)
    assert luong["title"] == info["title"]
    assert luong["thumbnail"] == info["thumbnail"]
    assert luong["duration"] == 185.5
    if ca_si is None:
        assert "artist" not in luong
    else:
        assert luong["artist"] == ca_si


def test_luong_youtube_bo_khoa_thieu():
    info = {"url": "https://gia.googlevideo.com/am-thanh", "ext": "m4a",
            "title": "", "artist": "", "thumbnail": "", "duration": 0}
    luong = streaming.resolve_youtube_audio(VIDEO_ID_GIA, extractor=lambda url, timeout: info)
    for khoa in ("title", "artist", "thumbnail", "duration"):
        assert khoa not in luong


def test_stream_post_tra_thong_tin_bai_youtube(client, monkeypatch):
    c, token, _, _ = client
    info = {"url": "https://gia.googlevideo.com/am-thanh", "ext": "m4a",
            "title": "Bài giả", "channel": "Kênh giả - Topic",
            "thumbnail": "https://anh.example/bia.jpg", "duration": 185.5}
    monkeypatch.setattr(dich_vu, "resolve_youtube_audio",
                        lambda ma: streaming.resolve_youtube_audio(
                            ma, extractor=lambda url, timeout: info))
    r = c.post("/api/integration/stream",
               json={"source": "youtube", "target": VIDEO_ID_GIA},
               headers=tieu_de_xac_thuc(token))
    assert r.status_code == 200
    body = r.json()
    assert body["title"] == "Bài giả"
    assert body["artist"] == "Kênh giả"
    assert body["thumbnail"] == info["thumbnail"]
    assert body["duration"] == 185.5


def test_stream_post_bo_khoa_thieu_youtube(client, monkeypatch):
    c, token, _, _ = client
    info = {"url": "https://gia.googlevideo.com/am-thanh", "ext": "m4a"}
    monkeypatch.setattr(dich_vu, "resolve_youtube_audio",
                        lambda ma: streaming.resolve_youtube_audio(
                            ma, extractor=lambda url, timeout: info))
    r = c.post("/api/integration/stream",
               json={"source": "youtube", "target": VIDEO_ID_GIA},
               headers=tieu_de_xac_thuc(token))
    assert r.status_code == 200
    body = r.json()
    for khoa in ("title", "artist", "thumbnail", "duration"):
        assert khoa not in body


@pytest.mark.parametrize("than,ma_loi", [
    ({}, "invalid_request"),
    ({"source": "nguon-la", "target": "x"}, "unsupported_stream_source"),
    ({"source": "youtube", "target": "khong-phai-id"}, "invalid_youtube_target"),
])
def test_stream_post_sai_400(client, than, ma_loi):
    c, token, _, _ = client
    r = c.post("/api/integration/stream", json=than,
               headers=tieu_de_xac_thuc(token))
    assert r.status_code == 400
    assert r.json()["error"] == ma_loi


def test_play_ok_va_sai(client):
    c, token, _, _ = client
    h = tieu_de_xac_thuc(token)
    r = c.post("/api/integration/play", json={"target": VIDEO_ID_GIA}, headers=h)
    assert r.status_code == 200
    body = r.json()
    assert body["success"] is True
    assert body["item"]["id"] == VIDEO_ID_GIA
    assert isinstance(body["session_revision"], int)
    r = c.post("/api/integration/play", json={"target": "khong-phai-id"}, headers=h)
    assert r.status_code == 400
    assert r.json()["error"] == "invalid_youtube_target"
    r = c.post("/api/integration/play", json={}, headers=h)
    assert r.status_code == 400


# ---------------------------------------------------------------- Range 200/206

def test_range_200_206_va_suffix_200(client, monkeypatch, may_chu_gia):
    c, token, _, app = client
    tong = 300_000
    may = may_chu_gia("binh_thuong", (bytes(range(256)) * (tong // 256 + 1))[:tong])
    dat_giai_lai_stream(monkeypatch, may)
    duong = duong_dan_luong(app.state.core)

    r = c.get(duong)
    assert r.status_code == 200, "không Range phải 200"
    assert len(r.content) == tong

    r = c.get(duong, headers={"Range": "bytes=0-99"})
    assert r.status_code == 206, "có Range phải 206"
    assert r.headers["Content-Range"] == f"bytes 0-99/{tong}"
    assert len(r.content) == 100

    # bytes=-N (xin N byte CUỐI): giữ đúng c2a — 200 từ đầu
    r = c.get(duong, headers={"Range": "bytes=-500"})
    assert r.status_code == 200, "bytes=-N phải 200 từ đầu như c2a"
    assert len(r.content) == tong

    r = c.get(duong, headers={"Range": "bytes=zzz"})
    assert r.status_code == 400
    assert r.json()["error"] == "invalid_range"