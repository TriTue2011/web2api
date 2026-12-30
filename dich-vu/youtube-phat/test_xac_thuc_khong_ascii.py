"""Test NV153 đợt D2 — Authorization không ASCII phải 401, không 500.

`xac_thuc.kiem_bearer` cũ dùng `hmac.compare_digest(str, str)`: header chứa
ký tự ngoài ASCII (vd `Bearer tök`) làm `compare_digest` ném TypeError →
server trả 500 thay vì 401. Trên dây, header là byte latin-1 (ASGI giải mã
latin-1) nên test gửi header dạng bytes thô `b"Bearer t\\xf6k"`.

Cùng lớp (đo bằng grep "compare_digest" dich-vu/ modules/):
- dich-vu/youtube-phat/streaming.py:148 — hai vế bị regex `[A-Za-z0-9_-]+`
  và b64 ép ASCII → không ném được.
- dich-vu/youtube-phat/streaming.py:283 — chữ ký do khách đưa có thể không
  ASCII, NHƯNG `verify_stream_token` đã bắt TypeError → InvalidStreamToken
  → 403. Test dưới khoá cả hai đường này.
"""
from __future__ import annotations

import pytest
from fastapi.testclient import TestClient

import streaming
from conftest import tieu_de_xac_thuc
from streaming import StreamUnavailableError
from xac_thuc import LoiXacThuc, kiem_bearer

# Header như trên dây thật: «ö» là byte 0xF6 latin-1.
HEADER_KHONG_ASCII = [(b"authorization", b"Bearer t\xf6k")]


def test_kiem_bearer_khong_ascii_la_loi_xac_thuc_khong_phai_typeerror():
    with pytest.raises(LoiXacThuc):
        kiem_bearer("Bearer tök", "tok-dung")


def test_kiem_bearer_dung_token_ascii_van_qua():
    kiem_bearer("Bearer tok-dung", "tok-dung")  # không ném = qua


def test_kiem_bearer_sai_token_ascii_van_401():
    with pytest.raises(LoiXacThuc):
        kiem_bearer("Bearer tok-sai", "tok-dung")


def test_kiem_bearer_thieu_header_van_401():
    with pytest.raises(LoiXacThuc):
        kiem_bearer(None, "tok-dung")


@pytest.mark.parametrize("duong", [
    "/api/integration/health",
    "/api/integration/status",
    "/api/integration/playlists",
])
def test_server_header_khong_ascii_tra_401_khong_500(ung_dung, duong):
    app, _token, _thu_muc = ung_dung
    with TestClient(app, raise_server_exceptions=False) as c:
        r = c.get(duong, headers=HEADER_KHONG_ASCII)
    assert r.status_code == 401
    assert r.json() == {"error": "invalid_auth"}


def test_server_header_dung_token_van_200(ung_dung):
    app, token, _thu_muc = ung_dung
    with TestClient(app, raise_server_exceptions=False) as c:
        r = c.get("/api/integration/health", headers=tieu_de_xac_thuc(token))
    assert r.status_code == 200


def test_stream_token_chu_ky_khong_ascii_tra_403_khong_500(ung_dung):
    # Token luồng có phần chữ ký không ASCII: verify_stream_token phải dịch
    # thành 403 invalid_stream_token (đường này dùng khoá phía path, không
    # phải Bearer — kiểm để khoá lớp lỗi ở cả hai chỗ so token của dịch vụ).
    app, _token, _thu_muc = ung_dung
    with TestClient(app, raise_server_exceptions=False) as c:
        r = c.get("/api/stream/YWJj.tök")
    assert r.status_code in (400, 403)
    assert r.status_code != 500


# --- W2A-SUA-VA-43 -------------------------------------------------------
# Tên phương thức xác thực HTTP không phân biệt hoa/thường, khoá thì có.


@pytest.mark.parametrize("tien_to", ["bearer", "BEARER", "BeArEr"])
def test_kiem_bearer_tien_to_khong_phan_biet_hoa_thuong(tien_to):
    kiem_bearer(f"{tien_to} tok-dung", "tok-dung")  # không ném = qua


def test_kiem_bearer_khoa_van_phan_biet_hoa_thuong():
    with pytest.raises(LoiXacThuc):
        kiem_bearer("bearer TOK-DUNG", "tok-dung")


def _extractor_ban(error):
    def _extractor(url, timeout):
        raise error

    return _extractor


@pytest.mark.parametrize(
    "goi",
    [
        lambda extractor: streaming.resolve_youtube_audio(
            "AAAAAAAAAAA", extractor=extractor
        ),
        lambda extractor: streaming.resolve_youtube_video(
            "AAAAAAAAAAA:720", extractor=extractor
        ),
        lambda extractor: streaming.resolve_facebook_audio(
            "12345", extractor=extractor
        ),
        lambda extractor: streaming.resolve_facebook_video(
            "12345:720", extractor=extractor
        ),
    ],
)
def test_extract_busy_khong_bi_doi_thanh_loi_nha_cung_cap(goi):
    # Hết chỗ trích xuất tại máy phải giữ mã extract_busy ở cả ba đường gọi
    # bộ trích xuất, không bị except Exception nuốt thành stream_provider_failed.
    with pytest.raises(StreamUnavailableError, match="extract_busy"):
        goi(_extractor_ban(StreamUnavailableError("extract_busy")))


def _info_facebook_chi_co_ban_gop():
    return {
        "duration": 60,
        "formats": [
            {
                "format_id": "sd",
                "ext": "mp4",
                "url": "https://video.xx.fbcdn.net/sd.mp4",
            },
            {
                "format_id": "hd",
                "ext": "mp4",
                "url": "https://video.xx.fbcdn.net/hd.mp4",
            },
        ],
    }


def test_facebook_chi_co_ban_gop_van_phat_duoc():
    # Video chỉ có hd/sd gộp: bộ chọn hiện tại lấy sd cho tiếng và hd cho
    # hình. Extractor tuỳ biến giữ đúng hợp đồng cũ extractor(url, timeout)
    # hai tham số — truyền thêm tham số lạ sẽ ném TypeError ở đây.
    def _extractor(url, timeout):
        return _info_facebook_chi_co_ban_gop()

    tieng = streaming.resolve_facebook_audio("12345", extractor=_extractor)
    assert tieng["url"].endswith("/sd.mp4")
    assert tieng["content_type"] == "video/mp4"

    hinh = streaming.resolve_facebook_video("12345:720", extractor=_extractor)
    assert hinh["url"].endswith("/hd.mp4")
    assert hinh["content_type"] == "video/mp4"


def test_extractor_mac_dinh_facebook_dung_cau_hinh_rieng(monkeypatch):
    # Cấu hình định dạng riêng của Facebook (cho phép bản gộp, không bắt buộc
    # luồng chỉ tiếng như YouTube) nằm ở bộ trích xuất mặc định, và cả hai
    # đường Facebook đều dùng bộ trích xuất đó khi bên gọi không truyền.
    da_nhan = {}

    def _extract_with_yt_dlp(url, timeout, *, dinh_dang):
        da_nhan["dinh_dang"] = dinh_dang
        return _info_facebook_chi_co_ban_gop()

    monkeypatch.setattr(streaming, "extract_with_yt_dlp", _extract_with_yt_dlp)
    streaming.extract_facebook_with_yt_dlp("https://www.facebook.com/watch/?v=12345", 20)
    assert da_nhan["dinh_dang"] == streaming.FACEBOOK_FORMAT
    assert da_nhan["dinh_dang"] != streaming.YOUTUBE_AUDIO_FORMAT
    assert (
        streaming.resolve_facebook_audio.__kwdefaults__["extractor"]
        is streaming.extract_facebook_with_yt_dlp
    )
    assert (
        streaming.resolve_facebook_video.__kwdefaults__["extractor"]
        is streaming.extract_facebook_with_yt_dlp
    )


def test_youtube_truc_tiep_hls_khai_dung_kieu_noi_dung():
    # protocol m3u8_native + ext m4a: URL là bản kê HLS, không phải tệp MP4.
    def _extractor(url, timeout):
        return {
            "url": "https://rr1.googlevideo.com/live.m3u8",
            "ext": "m4a",
            "protocol": "m3u8_native",
            "duration": 0,
        }

    luong = streaming.resolve_youtube_audio("AAAAAAAAAAA", extractor=_extractor)
    assert luong["content_type"] == "application/vnd.apple.mpegurl"


def test_youtube_video_chi_hinh_loai_ban_kem_tieng():
    # AVC 360p kèm tiếng không được thắng VP9 720p chỉ hình ở đường chỉ-hình.
    def _extractor(url, timeout):
        return {
            "duration": 60,
            "formats": [
                {
                    "url": "https://rr1.googlevideo.com/avc360.mp4",
                    "protocol": "https",
                    "ext": "mp4",
                    "vcodec": "avc1.64001f",
                    "acodec": "mp4a.40.2",
                    "height": 360,
                    "tbr": 800,
                },
                {
                    "url": "https://rr1.googlevideo.com/vp9720.webm",
                    "protocol": "https",
                    "ext": "webm",
                    "vcodec": "vp9",
                    "acodec": "none",
                    "height": 720,
                    "tbr": 1500,
                },
            ],
        }

    luong = streaming.resolve_youtube_video("AAAAAAAAAAA:720", extractor=_extractor)
    assert luong["url"].endswith("/vp9720.webm")
    assert luong["height"] == 720
