"""Bước bấm «Đăng nhập» của Gemini trong trình duyệt THẬT, trang giả, không ra Internet.

Trang thật (đo 23/12/2026) vẽ nút sau 7,7 giây; bản cũ chỉ chờ 3 giây rồi báo hỏng.
"""
from __future__ import annotations

import asyncio
import json
import os
import socket
import sys
import time

import pytest

if os.path.isdir("/app/src"):
    sys.path.insert(0, "/app")
else:
    pytest.skip("cần trình duyệt trong ảnh may-dang-nhap", allow_module_level=True)

from patchright.async_api import async_playwright  # noqa: E402

from src import gemini_web_login as gm  # noqa: E402
from src.solvers import gemini_web as gw  # noqa: E402

# Nút hiện sau 5 giây; 1 giây sau nữa mới gắn hành động.
TRANG = """<!doctype html><title>g</title><body><div contenteditable=true style="width:400px;height:40px"></div><script>
setTimeout(()=>{const b=document.createElement('button');b.textContent='Sign in';document.body.append(b);
setTimeout(()=>{b.onclick=()=>{document.title='da-bam'}},1000)},5000)</script>"""


async def _chay():
    async with async_playwright() as p:
        b = await p.chromium.launch(executable_path=os.environ.get("CHROME_THU") or "/usr/bin/chromium", args=["--no-sandbox"])
        try:
            page = await b.new_page()
            await page.set_content(TRANG)
            som, t = await gm._bam_dang_nhap(page), time.time()
            await gm._cho_trang_ve(page)
            cho = time.time() - t
            dau = await gm._bam_dang_nhap(page)
            await asyncio.sleep(1.5)
            await gm._bam_dang_nhap(page)
            return som, cho, dau, await page.title()
        finally:
            await b.close()


# DOM Gemini giả chạy qua đường chat thật: lượt cũ đã có trên trang, bấm Gửi
# mới sinh lượt mới. Đoạn dở giữ nguyên quá ngưỡng ổn định cũ (3 lần đọc
# cách nhau 0,4 giây) trong khi nút Dừng còn hiện, rồi mới xong hẳn.
_TRANG_CHAT = """<!doctype html><title>g</title><body>
<model-response><message-content>lượt cũ</message-content>
<button aria-label="Copy">c</button></model-response>
<rich-textarea><div contenteditable=true role=textbox style="width:400px;height:40px"></div></rich-textarea>
<button aria-label="Send" onclick="bat_dau()">Send</button>
<script>
function luot_moi(chu, xong) {
  const mr = document.createElement('model-response');
  mr.innerHTML = '<message-content>' + chu + '</message-content>'
    + (xong ? '<button aria-label="Copy">c</button>' : '');
  document.body.append(mr);
  return mr;
}
function nut_dung() {
  const b = document.createElement('button');
  b.setAttribute('aria-label', 'Stop'); b.textContent = 'Stop';
  document.body.append(b); return b;
}
%s
</script>"""

_KICH_BAN = {
    # Chữ đứng yên 2,5 giây mà vẫn đang sinh: không được trả đoạn dở.
    "cham": """function bat_dau() {
      const mr = luot_moi('một nửa câu', false); const dung = nut_dung();
      setTimeout(() => {
        mr.querySelector('message-content').textContent = 'một nửa câu đầy đủ';
        dung.remove();
        const c = document.createElement('button');
        c.setAttribute('aria-label', 'Copy'); mr.append(c);
      }, 2500);
    }""",
    # Đang sinh mãi không xong: hết giờ phải báo lỗi, không trả đoạn dở/lượt cũ.
    "ket": "function bat_dau() { luot_moi('đoạn dở riêng', false); nut_dung(); }",
    # Câu trả lời thật đúng bằng từ khoá placeholder cũ, đã xong (nút Copy).
    "critical": "function bat_dau() { luot_moi('Critical thinking.', true); }",
    # Phần tử trạng thái nằm trong lượt: chữ của nó không vào câu trả lời.
    "trang_thai": """function bat_dau() {
      const mr = luot_moi('câu trả lời sạch', true);
      const s = document.createElement('span');
      s.setAttribute('role', 'status'); s.textContent = 'Đang nghĩ';
      mr.querySelector('message-content').append(s);
    }""",
    # Chỉ lượt cũ sửa chữ, không có lượt mới: không được trả chữ lượt cũ.
    "cu_sua": "function bat_dau() {"
              " document.querySelector('message-content').textContent = 'lượt cũ đã sửa'; }",
}


async def _chat_trang_gia(ten: str, timeout: int, trang: str | None = None):
    from contextlib import asynccontextmanager

    async with async_playwright() as p:
        b = await p.chromium.launch(executable_path=os.environ.get("CHROME_THU") or "/usr/bin/chromium", args=["--no-sandbox"])
        try:
            page = await b.new_page()
            await page.route("https://gemini.google.com/**", lambda route: route.fulfill(
                status=200, content_type="text/html; charset=utf-8",
                body=trang if trang is not None else _TRANG_CHAT % _KICH_BAN[ten]))

            @asynccontextmanager
            async def _trang_pool(profile=None, headless=False):
                yield page

            with pytest.MonkeyPatch.context() as mp:
                mp.setattr(gw.pool, "page", _trang_pool)
                return await gw.chat("p", "hỏi thử", timeout=timeout)
        finally:
            await b.close()


def test_chat_cho_luot_moi_xong_han():
    ket = asyncio.run(_chat_trang_gia("cham", timeout=15))
    assert ket["text"] == "một nửa câu đầy đủ"


def test_chat_het_gio_bao_loi_khong_tra_doan_do():
    # Khớp đúng lỗi chờ phản hồi, không nhận mọi RuntimeError.
    with pytest.raises(RuntimeError, match="didn't finish a response") as loi:
        asyncio.run(_chat_trang_gia("ket", timeout=3))
    assert "đoạn dở riêng" not in str(loi.value)
    assert "lượt cũ" not in str(loi.value)


def test_chat_cau_critical_thinking_la_tra_loi_that():
    ket = asyncio.run(_chat_trang_gia("critical", timeout=10))
    assert ket["text"] == "Critical thinking."


def test_chat_bo_phan_tu_trang_thai_khoi_cau_tra_loi():
    ket = asyncio.run(_chat_trang_gia("trang_thai", timeout=10))
    assert ket["text"] == "câu trả lời sạch"


def test_chat_luot_cu_sua_chu_khong_phai_luot_moi():
    with pytest.raises(RuntimeError, match="didn't finish a response"):
        asyncio.run(_chat_trang_gia("cu_sua", timeout=3))


# Giao diện chỉ vẽ câu trả lời bằng selector dự phòng, không có
# model-response/message-content: vẫn phải đọc được lượt mới.
_TRANG_DU_PHONG = """<!doctype html><title>g</title><body>
<div>__MO__lượt cũ</div><button aria-label="Copy">c</button></div>
<rich-textarea><div contenteditable=true role=textbox style="width:400px;height:40px"></div></rich-textarea>
<button aria-label="Send" onclick="bat_dau()">Send</button>
<script>
function bat_dau() {
  const wrap = document.createElement('div');
  wrap.innerHTML = '__MO__câu dự phòng</div><button aria-label="Copy">c</button>';
  document.body.append(wrap);
}
</script>"""


@pytest.mark.parametrize("mo_the", [
    '<div class="model-response-text">',
    '<div class="markdown">',
    '<div data-test-id="response-content">',
])
def test_chat_selector_du_phong(mo_the):
    ket = asyncio.run(_chat_trang_gia(
        "du_phong", timeout=10, trang=_TRANG_DU_PHONG.replace("__MO__", mo_the)))
    assert ket["text"] == "câu dự phòng"


# Lượt cũ vẽ bằng model-response, lượt mới chỉ có .markdown: phải đọc
# lượt mới đứng sau cùng, không dừng ở selector của lượt cũ.
def test_chat_luot_moi_khuon_markdown_sau_luot_cu_model_response():
    trang = _TRANG_CHAT % """function bat_dau() {
      const wrap = document.createElement('div');
      wrap.innerHTML = '<div class="markdown">câu mới khuôn khác</div>'
        + '<button aria-label="Copy">c</button>';
      document.body.append(wrap);
    }"""
    ket = asyncio.run(_chat_trang_gia("markdown_moi", timeout=10, trang=trang))
    assert ket["text"] == "câu mới khuôn khác"


def test_chat_markdown_trong_luot_khong_lan_chu_nut():
    trang = _TRANG_CHAT % """function bat_dau() {
      const mr = document.createElement('model-response');
      mr.innerHTML = '<span>Nhãn ngoài</span><div class="markdown">câu trả lời</div>'
        + '<button aria-label="Copy">Sao chép</button>';
      document.body.append(mr);
    }"""
    ket = asyncio.run(_chat_trang_gia("markdown", timeout=10, trang=trang))
    assert ket["text"] == "câu trả lời"


@pytest.mark.parametrize("noi_dung", ["", '<span role="status">Đang nghĩ</span>'])
def test_chat_vung_chu_rong_thu_markdown_cung_luot(noi_dung):
    trang = _TRANG_CHAT % """function bat_dau() {
      const mr = luot_moi('__NOI_DUNG__', true);
      const md = document.createElement('div');
      md.className = 'markdown';
      md.textContent = 'Critical thinking.';
      mr.append(md);
    }""".replace("__NOI_DUNG__", noi_dung)
    ket = asyncio.run(_chat_trang_gia("markdown", timeout=5, trang=trang))
    assert ket["text"] == "Critical thinking."


# Địa chỉ giả cho DNS giả: dựng từ từng phần để tệp test không chứa IP
# thật nào; lớp kết nối giả chặn mọi kết nối trước khi ra mạng nên các
# địa chỉ này không bao giờ bị gọi tới. Dải tài liệu không dùng được ở
# đây vì chính sách đích công khai (đúng) coi nó là không công khai.
_IP_CONG_1 = ".".join(["203", "0", "114", "10"])
_IP_CONG_2 = ".".join(["203", "0", "114", "11"])
_IP_CAM = ".".join(["192", "168", "7", "7"])


def _dns_gia(ban_do):
    """DNS giả: chỉ trả địa chỉ theo bảng, không phân giải thật."""
    def phan_giai(host, cong=None, **_kw):
        return [(socket.AF_INET, socket.SOCK_STREAM, 6, "", (ip, cong or 443))
                for ip in ban_do[host]]
    return phan_giai


def test_phan_tich_anh_cookie_khong_sang_mien_khac_va_thu_ip_sau():
    """Qua ``analyze_image`` thật, chỉ giả DNS và lớp kết nối httpx: bộ
    ghim IP chạy thật. IP đầu không kết nối được thì thử IP sau; cookie
    miền một đặt lúc chuyển hướng sang miền hai (chung IP đã ghim) không
    bị gửi theo; proxy môi trường tắt để không phá ghim."""
    import httpx
    from contextlib import asynccontextmanager

    from src import workspaces as ws

    goi, so_client, da_tai_len = [], [], []
    dich_chuyen = {"den": "hai.example"}

    class PhanHoiGia:
        def __init__(self, status_code, headers, content=b""):
            self.status_code, self.headers, self.content = status_code, headers, content

        def raise_for_status(self):
            pass

    class ClientGia:
        def __init__(self, **kw):
            self.ma = len(so_client)
            self.trust_env = kw.get("trust_env")
            so_client.append(self)
            self.cookie = None

        async def __aenter__(self):
            return self

        async def __aexit__(self, *_exc):
            return False

        async def get(self, url, headers=None, extensions=None):
            host = (headers or {}).get("Host")
            goi.append((self.ma, url, host, (extensions or {}).get("sni_hostname"),
                        self.cookie, self.trust_env))
            if _IP_CONG_1 in url:
                raise httpx.ConnectError("không kết nối được")
            if host == "mot.example":
                self.cookie = "phien-gia"
                return PhanHoiGia(302, {"location": f"https://{dich_chuyen['den']}/anh.png"})
            return PhanHoiGia(200, {"content-type": "image/png"}, b"anh-gia")

    class ChoTepGia:
        async def set_files(self, ten):
            with open(ten, "rb") as f:
                da_tai_len.append(f.read())

    class ChoGia:
        def __init__(self):
            async def lay():
                return ChoTepGia()
            self.value = lay()

        async def __aenter__(self):
            return self

        async def __aexit__(self, *_exc):
            return False

    class TrangGia:
        url = "https://gemini.google.com/app"

        def expect_file_chooser(self, timeout=None):
            return ChoGia()

    @asynccontextmanager
    async def trang_pool(profile=None, headless=False):
        yield TrangGia()

    async def san_sang(page, timeout=30):
        pass

    async def bat_tool(page, ten):
        return True

    async def dien(page, prompt):
        pass

    async def bam_gui(page):
        return True

    async def dau_luot(page):
        return {}

    async def cho_xong(page, timeout=120, truoc=None):
        return "mô tả ảnh"

    ngu_that = asyncio.sleep

    async def ngu_nhanh(_giay):
        await ngu_that(0)

    with pytest.MonkeyPatch.context() as mp:
        mp.setattr(httpx, "AsyncClient", ClientGia)
        mp.setattr(ws.socket, "getaddrinfo", _dns_gia({
            "mot.example": [_IP_CONG_1, _IP_CONG_2],
            "hai.example": [_IP_CONG_2],
            "cam.example": [_IP_CAM],
        }))
        mp.setattr(gw.pool, "page", trang_pool)
        mp.setattr(gw, "_wait_for_ready", san_sang)
        mp.setattr(gw, "_activate_tool", bat_tool)
        mp.setattr(gw, "_inject_prompt", dien)
        mp.setattr(gw, "_click_send", bam_gui)
        mp.setattr(gw, "_dau_luot", dau_luot)
        mp.setattr(gw, "_wait_for_response_complete", cho_xong)
        mp.setattr(asyncio, "sleep", ngu_nhanh)
        ket = asyncio.run(gw.analyze_image("p", "https://mot.example/anh.png"))
        assert ket["text"] == "mô tả ảnh"
        assert da_tai_len == [b"anh-gia"], "byte tải về phải là byte tải lên Gemini"
        assert [g[2] for g in goi] == ["mot.example", "mot.example", "hai.example"]
        assert _IP_CONG_1 in goi[0][1] and _IP_CONG_2 in goi[1][1] and _IP_CONG_2 in goi[2][1], \
            "kết nối phải ghim vào IP đã kiểm, không để httpx phân giải lại"
        assert [g[3] for g in goi] == ["mot.example", "mot.example", "hai.example"], \
            "SNI phải là tên miền gốc ở mọi chặng"
        assert goi[-1][4] is None, "cookie của miền một không được sang miền hai"
        assert all(g[5] is False for g in goi), "proxy môi trường phải tắt (trust_env=False)"
        assert len({g[0] for g in goi}) == len(goi), "mỗi chặng một client mới"

        # Chuyển hướng sang đích không công khai: chặn trước khi kết nối.
        dich_chuyen["den"] = "cam.example"
        goi.clear()
        with pytest.raises(ValueError, match="không công khai"):
            asyncio.run(gw.analyze_image("p", "https://mot.example/anh.png"))
        assert [g[2] for g in goi] == ["mot.example", "mot.example"], \
            "không được kết nối tới đích cấm ở chặng chuyển hướng"


def _endpoint_mo_workspace(pool):
    from src import workspaces as ws

    router = ws.create_router(pool, lambda: None)
    for route in router.routes:
        if getattr(route, "path", "") == "/v1/workspaces/{profile}/open":
            return route.endpoint
    raise AssertionError("không thấy endpoint mở workspace")


def _tao_ho_so_gia(mp, tmp_path):
    from src import workspaces as ws

    (tmp_path / "profiles" / "ho-so-gia").mkdir(parents=True)
    mp.setattr(ws.settings, "data_dir", tmp_path)
    return ws


def test_mo_workspace_chan_chuyen_huong_vao_dich_cam(tmp_path):
    """Qua ``open_workspace`` thật: trình duyệt giả điều hướng qua proxy
    chặn đích mà endpoint gắn vào context, tự theo chuyển hướng như
    trình duyệt thật. Chỉ giả DNS và kết nối tới đích; chính sách đích
    công khai ở lớp kết nối chạy thật nên đích cấm không bị kết nối,
    chuỗi toàn công khai vẫn tới đích."""
    from urllib.parse import urljoin, urlsplit

    da_ket_noi, yeu_cau_da_gui = [], []

    class GhiDichGia:
        """Máy chủ đích giả: trả lời theo Host trong yêu cầu nhận được."""

        def __init__(self, doc):
            self.doc = doc
            self.du_lieu = b""
            self.da_tra = False

        def write(self, du_lieu):
            self.du_lieu += du_lieu
            if self.da_tra or b"\r\n\r\n" not in self.du_lieu:
                return
            self.da_tra = True
            yeu_cau_da_gui.append(self.du_lieu)
            host = ""
            for dong in self.du_lieu.split(b"\r\n"):
                if dong.lower().startswith(b"host:"):
                    host = dong.split(b":", 1)[1].strip().decode()
            if host == "mot.example":
                tra = (b"HTTP/1.1 302 Found\r\n"
                       b"Location: http://cam.example/quan-tri\r\n"
                       b"Content-Length: 0\r\nConnection: keep-alive\r\n\r\n")
            elif host == "cong.example":
                tra = (b"HTTP/1.1 302 Found\r\n"
                       b"Location: http://hai.example/dich\r\n"
                       b"Content-Length: 0\r\nConnection: keep-alive\r\n\r\n")
            elif host == "hai.example":
                than = b"dich-cong-khai"
                tra = (b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n"
                       b"Content-Length: " + str(len(than)).encode() +
                       b"\r\nConnection: keep-alive\r\n\r\n" + than)
            else:  # cam.example: tới được đây là chính sách đã thủng
                tra = b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\ncam"
            self.doc.feed_data(tra)
            self.doc.feed_eof()

        async def drain(self):
            pass

        def write_eof(self):
            pass

        def close(self):
            pass

    mo_that = asyncio.open_connection

    async def ket_noi_gia(host, cong, *args, **kw):
        if host == "127.0.0.1":  # trình duyệt giả -> proxy cục bộ thật
            return await mo_that(host, cong, *args, **kw)
        da_ket_noi.append((host, cong))
        doc = asyncio.StreamReader()
        return doc, GhiDichGia(doc)

    class TrangGia:
        """Trình duyệt giả: mọi điều hướng đi qua proxy của workspace."""

        def __init__(self):
            self.url = "about:blank"
            self.proxy_url = ""
            self.ket_qua = []

        def is_closed(self):
            return False

        async def bring_to_front(self):
            pass

        async def goto(self, url, wait_until=None, timeout=None):
            hien_tai = url
            for _ in range(5):
                proxy = urlsplit(self.proxy_url)
                doc, ghi = await asyncio.open_connection(proxy.hostname, proxy.port)
                ghi.write(
                    f"GET {hien_tai} HTTP/1.1\r\n"
                    f"Host: {urlsplit(hien_tai).hostname}\r\n"
                    "Proxy-Connection: keep-alive\r\n"
                    "Connection: keep-alive\r\n\r\n".encode())
                await ghi.drain()
                tho = await asyncio.wait_for(doc.read(), timeout=5)
                ghi.close()
                dau, _, than = tho.partition(b"\r\n\r\n")
                dong = dau.decode("latin-1").split("\r\n")
                ma = int(dong[0].split()[1])
                tieu_de = {}
                for d in dong[1:]:
                    if ":" in d:
                        ten, gia = d.split(":", 1)
                        tieu_de[ten.strip().lower()] = gia.strip()
                self.ket_qua.append((hien_tai, ma, tieu_de.get("connection"), than))
                if ma in (301, 302, 303, 307, 308) and "location" in tieu_de:
                    hien_tai = urljoin(hien_tai, tieu_de["location"])
                    continue
                break
            self.url = hien_tai

    trang = TrangGia()

    class ContextGia:
        pages = [trang]

        async def new_page(self):
            return trang

    class PoolGia:
        async def get(self, profile, headless=False, manual=False,
                      cho_toi_da=None, proxy_chan_dich=None):
            trang.proxy_url = proxy_chan_dich
            return ContextGia()

    with pytest.MonkeyPatch.context() as mp:
        ws = _tao_ho_so_gia(mp, tmp_path)
        mp.delenv("CAPTCHA_SOLVER_BROWSER_PROXY", raising=False)
        mp.delenv("BROWSER_PROXY", raising=False)
        mp.setattr(ws.socket, "getaddrinfo", _dns_gia({
            "mot.example": [_IP_CONG_1],
            "cong.example": [_IP_CONG_1],
            "hai.example": [_IP_CONG_2],
            "cam.example": [_IP_CAM],
        }))
        mp.setattr(asyncio, "open_connection", ket_noi_gia)
        mo = _endpoint_mo_workspace(PoolGia())
        ket = asyncio.run(mo("ho-so-gia", ws.OpenWorkspace(url="http://mot.example/")))
        assert ket == {"profile": "ho-so-gia", "open": True}
        assert [k[1] for k in trang.ket_qua] == [302, 403], \
            "chuyển hướng vào đích cấm phải bị chặn ở lớp kết nối"
        trang.ket_qua.clear()
        ket = asyncio.run(mo("ho-so-gia", ws.OpenWorkspace(url="http://cong.example/")))
        assert ket == {"profile": "ho-so-gia", "open": True}
        assert [k[1] for k in trang.ket_qua] == [302, 200]
        assert trang.ket_qua[-1][3] == b"dich-cong-khai", \
            "chuỗi toàn công khai vẫn điều hướng đúng tới đích"
        assert trang.ket_qua[-1][2] == "close", \
            "proxy ép đóng kết nối để yêu cầu sau không dùng lại đường cũ"
    assert [ip for ip, _cong in da_ket_noi] == [_IP_CONG_1, _IP_CONG_1, _IP_CONG_2], \
        "chỉ kết nối tới IP công khai đã ghim, đích cấm không bị kết nối"
    assert all(b"proxy-connection" not in y.lower() for y in yeu_cau_da_gui), \
        "tiêu đề proxy-* không được chuyển tiếp tới máy chủ đích"
    assert all(b"connection: close" in y.lower() for y in yeu_cau_da_gui)


@pytest.mark.parametrize("trinh_duyet", ["chromium", "firefox"])
def test_workspace_chan_webrtc_rieng_cho_ho_so_mo_tay(tmp_path, monkeypatch, trinh_duyet):
    from types import SimpleNamespace
    from unittest.mock import AsyncMock, Mock

    from src import browser_pool as bp

    ws = _tao_ho_so_gia(monkeypatch, tmp_path)
    monkeypatch.setattr(bp.settings, "browser", trinh_duyet)
    monkeypatch.setenv("BROWSER_PROXY", "http://proxy.example:8080")
    monkeypatch.delenv("CAPTCHA_SOLVER_BROWSER_PROXY", raising=False)
    monkeypatch.setattr(bp.chan_doan, "gan_ngu_canh", Mock())
    trang = SimpleNamespace(url="about:blank", is_closed=lambda: False,
                            bring_to_front=AsyncMock(), goto=AsyncMock())
    mo = AsyncMock(return_value=SimpleNamespace(pages=[trang], on=Mock()))
    bo = bp.BrowserPool()
    bo.start = AsyncMock()
    may = SimpleNamespace(launch_persistent_context=mo)
    bo._playwright = SimpleNamespace(chromium=may)
    bo._playwright_goc = SimpleNamespace(firefox=may)

    async def chay():
        await _endpoint_mo_workspace(bo)("ho-so-gia", ws.OpenWorkspace())
        await bo.get("ho-so-thuong")

    asyncio.run(chay())
    tay, thuong = [lan.kwargs for lan in mo.await_args_list]
    assert tay["proxy"]["server"] != "http://proxy.example:8080"
    assert thuong["proxy"] == {"server": "http://proxy.example:8080"}
    if trinh_duyet == "firefox":
        assert tay["firefox_user_prefs"]["media.peerconnection.enabled"] is False
        assert "media.peerconnection.enabled" not in thuong.get("firefox_user_prefs", {})
    else:
        co = "--force-webrtc-ip-handling-policy=disable_non_proxied_udp"
        assert co in tay["args"] and co not in thuong["args"]


def _chuan_bi_proxy_dich_gia(monkeypatch):
    """Proxy cục bộ thật, đích giả im lặng/không ra mạng, ghi lại kết nối ra."""
    from unittest.mock import AsyncMock, Mock

    from src import workspaces as ws

    monkeypatch.delenv("CAPTCHA_SOLVER_BROWSER_PROXY", raising=False)
    monkeypatch.delenv("BROWSER_PROXY", raising=False)
    monkeypatch.setattr(ws.socket, "getaddrinfo",
                        _dns_gia({"cong.example": [_IP_CONG_1]}))
    mo_that = asyncio.open_connection
    trang_thai = {}

    async def noi_ra(host, cong):
        assert (host, cong) == (_IP_CONG_1, 80)
        doc = asyncio.StreamReader()
        ghi = Mock(drain=AsyncMock())
        da_gui = bytearray()
        ghi.write.side_effect = da_gui.extend
        trang_thai.update(doc=doc, ghi=ghi, da_gui=da_gui)
        return doc, ghi

    monkeypatch.setattr(asyncio, "open_connection", noi_ra)
    return ws, mo_that, trang_thai


# Yêu cầu đã gửi, đích im, trình duyệt đóng: kết nối ra phải đóng ngay,
# không bị giữ mãi tới cạn socket.
def test_workspace_trinh_duyet_dong_thi_dong_ket_noi_ra(monkeypatch):
    from urllib.parse import urlsplit

    ws, mo_that, tt = _chuan_bi_proxy_dich_gia(monkeypatch)

    async def chay():
        proxy = ws._ProxyChanDich()
        dia_chi = urlsplit(await proxy.khoi_dong())
        doc, ghi = await mo_that(dia_chi.hostname, dia_chi.port)
        try:
            ghi.write(b"GET http://cong.example/thu HTTP/1.1\r\n"
                      b"Host: cong.example\r\n\r\n")
            await ghi.drain()
            for _ in range(50):
                if tt.get("da_gui"):
                    break
                await asyncio.sleep(0.02)
            assert tt["da_gui"].startswith(b"GET /thu ")
            ghi.close()
            await ghi.wait_closed()
            for _ in range(100):
                if tt["ghi"].close.called:
                    break
                await asyncio.sleep(0.02)
            assert tt["ghi"].close.called
        finally:
            if tt.get("doc") is not None:
                tt["doc"].feed_eof()
            ghi.close()
            proxy._server.close()
            await proxy._server.wait_closed()

    asyncio.run(chay())


# Phản hồi chậm mà trình duyệt còn chờ thì không được cắt kết nối.
def test_workspace_phan_hoi_cham_trinh_duyet_con_cho_khong_cat(monkeypatch):
    from urllib.parse import urlsplit

    ws, mo_that, tt = _chuan_bi_proxy_dich_gia(monkeypatch)

    async def chay():
        proxy = ws._ProxyChanDich()
        dia_chi = urlsplit(await proxy.khoi_dong())
        doc, ghi = await mo_that(dia_chi.hostname, dia_chi.port)
        try:
            ghi.write(b"GET http://cong.example/thu HTTP/1.1\r\n"
                      b"Host: cong.example\r\n\r\n")
            await ghi.drain()
            for _ in range(50):
                if tt.get("da_gui"):
                    break
                await asyncio.sleep(0.02)
            assert tt["da_gui"].startswith(b"GET /thu ")
            await asyncio.sleep(1.2)
            tt["doc"].feed_data(
                b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
            dau = await asyncio.wait_for(doc.readuntil(b"\r\n\r\n"), 3)
            assert dau.startswith(b"HTTP/1.1 200 OK\r\n")
            assert await asyncio.wait_for(doc.readexactly(2), 3) == b"ok"
        finally:
            if tt.get("doc") is not None:
                tt["doc"].feed_eof()
            ghi.close()
            proxy._server.close()
            await proxy._server.wait_closed()

    asyncio.run(chay())


@pytest.mark.parametrize("dau_than,than", [
    (b"Content-Length: 3\r\n", b"abc"),
    (b"Transfer-Encoding: chunked\r\n", b"3\r\nabc\r\n0\r\n\r\n"),
])
def test_workspace_103_roi_200_chi_gui_mot_yeu_cau(monkeypatch, dau_than, than):
    from urllib.parse import urlsplit
    from unittest.mock import AsyncMock, Mock

    from src import workspaces as ws

    monkeypatch.delenv("CAPTCHA_SOLVER_BROWSER_PROXY", raising=False)
    monkeypatch.delenv("BROWSER_PROXY", raising=False)
    monkeypatch.setattr(ws.socket, "getaddrinfo", _dns_gia({"cong.example": [_IP_CONG_1]}))
    mo_that = asyncio.open_connection
    da_gui = bytearray()
    tam = b"HTTP/1.1 103 Early Hints\r\nLink: </thu>\r\n\r\n"

    async def noi_ra(host, cong):
        assert (host, cong) == (_IP_CONG_1, 80)
        doc = asyncio.StreamReader()
        ghi = Mock(drain=AsyncMock())

        def gui(du_lieu):
            da_gui.extend(du_lieu)
            if than in da_gui.partition(b"\r\n\r\n")[2] and not doc_da_tra:
                doc_da_tra.append(True)
                # Không gửi EOF: máy chủ vẫn giữ kết nối sau phản hồi cuối.
                doc.feed_data(tam + b"HTTP/1.1 200 OK\r\nConnection: keep-alive\r\n"
                              b"Content-Length: 2\r\n\r\nok")

        doc_da_tra = []
        ghi.write.side_effect = gui
        return doc, ghi

    async def chay():
        proxy = ws._ProxyChanDich()
        dia_chi = urlsplit(await proxy.khoi_dong())
        doc, ghi = await mo_that(dia_chi.hostname, dia_chi.port)
        try:
            ghi.write(b"POST http://cong.example/thu HTTP/1.1\r\nHost: cong.example\r\n"
                      + dau_than + b"\r\n" + than
                      + b"GET http://hai.example/ HTTP/1.1\r\nHost: hai.example\r\n"
                        b"Cookie: phien-gia\r\n\r\n")
            await ghi.drain()
            dau = await asyncio.wait_for(doc.readuntil(b"\r\n\r\n"), 3)
            cuoi = await asyncio.wait_for(doc.readuntil(b"\r\n\r\n"), 3)
            assert dau == tam
            assert cuoi.startswith(b"HTTP/1.1 200 OK\r\n")
            assert b"connection: close\r\n" in cuoi.lower()
            assert b"keep-alive" not in cuoi.lower()
            assert await asyncio.wait_for(doc.read(), 3) == b"ok"
        finally:
            ghi.close()
            await ghi.wait_closed()
            proxy._server.close()
            await proxy._server.wait_closed()

    monkeypatch.setattr(asyncio, "open_connection", noi_ra)
    asyncio.run(chay())
    assert da_gui.partition(b"\r\n\r\n")[2] == than
    assert b"hai.example" not in da_gui and b"phien-gia" not in da_gui


@pytest.mark.parametrize("loai", ["http", "socks5"])
def test_mo_workspace_qua_proxy_moi_truong_ghim_ip(tmp_path, monkeypatch, loai):
    from types import SimpleNamespace
    from urllib.parse import urlsplit
    from unittest.mock import AsyncMock, Mock

    ws = _tao_ho_so_gia(monkeypatch, tmp_path)
    monkeypatch.setenv("CAPTCHA_SOLVER_BROWSER_PROXY", f"{loai}://proxy.example:8080")
    monkeypatch.setattr(ws.socket, "getaddrinfo", _dns_gia({
        "cong.example": [_IP_CONG_1], "cam.example": [_IP_CAM],
    }))
    mo_that = asyncio.open_connection
    da_noi, da_gui, ket_qua = [], [], []

    async def noi_ra(host, cong, **kw):
        da_noi.append((host, cong))
        if host != "proxy.example":
            raise OSError("Không có đường ra trực tiếp")
        doc = asyncio.StreamReader()
        if loai == "http":
            doc.feed_data(b"HTTP/1.1 200 Connection Established\r\n\r\n")
        else:
            doc.feed_data(b"\x05\x00\x05\x00\x00\x01" + bytes(6))
        ghi = Mock(drain=AsyncMock())
        ghi.write.side_effect = da_gui.append
        return doc, ghi

    async def di(url, **kw):
        proxy = urlsplit(trang.proxy_url)
        for host in ("cong.example", "cam.example"):
            doc, ghi = await mo_that(proxy.hostname, proxy.port)
            try:
                ghi.write(f"CONNECT {host}:443 HTTP/1.1\r\nHost: {host}:443\r\n\r\n".encode())
                await ghi.drain()
                dau = await asyncio.wait_for(doc.readuntil(b"\r\n\r\n"), timeout=3)
                ket_qua.append(dau.split()[1])
            finally:
                ghi.close()
                await ghi.wait_closed()

    trang = SimpleNamespace(url="about:blank", is_closed=lambda: False,
                            bring_to_front=AsyncMock(), goto=di)

    async def lay(profile, **kw):
        trang.proxy_url = kw["proxy_chan_dich"]
        return SimpleNamespace(pages=[trang])

    monkeypatch.setattr(asyncio, "open_connection", noi_ra)
    mo = _endpoint_mo_workspace(SimpleNamespace(get=lay))
    ket = asyncio.run(mo("ho-so-gia", ws.OpenWorkspace(url="https://cong.example/")))
    assert ket == {"profile": "ho-so-gia", "open": True}
    assert ket_qua == [b"200", b"403"]
    assert da_noi == [("proxy.example", 8080)]
    if loai == "http":
        assert da_gui[0].startswith(f"CONNECT {_IP_CONG_1}:443 HTTP/1.1\r\n".encode())
        assert b"cong.example" not in da_gui[0]
    else:
        assert da_gui[1] == (b"\x05\x01\x00\x01" + socket.inet_aton(_IP_CONG_1)
                             + (443).to_bytes(2, "big"))


@pytest.mark.parametrize("loai", ["http", "https"])
def test_workspace_http_qua_proxy_connect_cong_http(tmp_path, monkeypatch, loai):
    from types import SimpleNamespace
    from urllib.parse import urlsplit
    from unittest.mock import AsyncMock, Mock

    ws = _tao_ho_so_gia(monkeypatch, tmp_path)
    monkeypatch.delenv("CAPTCHA_SOLVER_BROWSER_PROXY", raising=False)
    monkeypatch.setenv("BROWSER_PROXY", f"{loai}://proxy.example:8080")
    monkeypatch.setattr(ws.socket, "getaddrinfo", _dns_gia({"cong.example": [_IP_CONG_1]}))
    mo_that = asyncio.open_connection
    da_noi, da_gui, ket_qua = [], [], []

    async def noi_ra(host, cong, **kw):
        da_noi.append((host, cong, kw.get("ssl")))
        if host != "proxy.example":
            raise OSError("Không có đường ra trực tiếp")
        doc = asyncio.StreamReader()
        ghi = Mock(drain=AsyncMock())

        def gui(du_lieu):
            da_gui.append(du_lieu)
            if du_lieu.startswith(b"CONNECT "):
                doc.feed_data(b"HTTP/1.1 200 Connection Established\r\n\r\n")
            else:
                doc.feed_data(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
                doc.feed_eof()

        ghi.write.side_effect = gui
        return doc, ghi

    async def di(url, **kw):
        proxy = urlsplit(trang.proxy_url)
        doc, ghi = await mo_that(proxy.hostname, proxy.port)
        try:
            ghi.write(f"GET {url} HTTP/1.1\r\nHost: cong.example\r\n"
                      "Proxy-Authorization: Basic gia\r\n\r\n".encode())
            await ghi.drain()
            ket_qua.append(await asyncio.wait_for(doc.read(), 3))
        finally:
            ghi.close()
            await ghi.wait_closed()

    trang = SimpleNamespace(url="about:blank", is_closed=lambda: False,
                            bring_to_front=AsyncMock(), goto=di)

    async def lay(profile, **kw):
        trang.proxy_url = kw["proxy_chan_dich"]
        return SimpleNamespace(pages=[trang])

    monkeypatch.setattr(asyncio, "open_connection", noi_ra)
    mo = _endpoint_mo_workspace(SimpleNamespace(get=lay))
    ket = asyncio.run(mo("ho-so-gia", ws.OpenWorkspace(url="http://cong.example/thu?q=1")))
    assert ket == {"profile": "ho-so-gia", "open": True}
    assert da_noi == [("proxy.example", 8080, loai == "https")]
    # HTTP thường cũng CONNECT tới IP đã ghim (không lộ tên miền cho proxy),
    # rồi gửi đường dẫn gốc kèm Host tên miền để đúng trang nhiều tên miền.
    assert len(da_gui) == 2
    assert da_gui[0].startswith(f"CONNECT {_IP_CONG_1}:80 HTTP/1.1\r\n".encode())
    assert b"cong.example" not in da_gui[0]
    assert da_gui[1].startswith(b"GET /thu?q=1 HTTP/1.1\r\n")
    assert b"\r\nHost: cong.example\r\n" in da_gui[1]
    assert b"proxy-authorization" not in da_gui[1].lower()
    assert ket_qua[0].startswith(b"HTTP/1.1 200 OK\r\n") and ket_qua[0].endswith(b"\r\n\r\nok")


# Proxy từ chối CONNECT cổng 80: báo lỗi rõ 502, không gửi tên miền chưa
# kiểm cho proxy và không chuyển tiếp URL tuyệt đối chứa IP thay thế.
def test_workspace_proxy_tu_choi_connect_cong_http_bao_loi_ro(monkeypatch):
    from urllib.parse import urlsplit
    from unittest.mock import AsyncMock, Mock

    from src import workspaces as ws

    monkeypatch.delenv("CAPTCHA_SOLVER_BROWSER_PROXY", raising=False)
    monkeypatch.setenv("BROWSER_PROXY", "http://proxy.example:8080")
    monkeypatch.setattr(ws.socket, "getaddrinfo",
                        _dns_gia({"cong.example": [_IP_CONG_1]}))
    mo_that = asyncio.open_connection
    da_gui = []

    async def noi_ra(host, cong, **kw):
        assert (host, cong) == ("proxy.example", 8080)
        doc = asyncio.StreamReader()
        ghi = Mock(drain=AsyncMock())

        def gui(du_lieu):
            da_gui.append(du_lieu)
            if du_lieu.startswith(b"CONNECT "):
                doc.feed_data(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")
            else:
                doc.feed_data(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
            doc.feed_eof()

        ghi.write.side_effect = gui
        return doc, ghi

    async def chay():
        proxy = ws._ProxyChanDich()
        dia_chi = urlsplit(await proxy.khoi_dong())
        doc, ghi = await mo_that(dia_chi.hostname, dia_chi.port)
        try:
            ghi.write(b"GET http://cong.example/thu HTTP/1.1\r\n"
                      b"Host: cong.example\r\n\r\n")
            await ghi.drain()
            return await asyncio.wait_for(doc.read(), 3)
        finally:
            ghi.close()
            await ghi.wait_closed()
            proxy._server.close()
            await proxy._server.wait_closed()

    monkeypatch.setattr(asyncio, "open_connection", noi_ra)
    ket = asyncio.run(chay())
    assert ket.startswith(b"HTTP/1.1 502 ")
    assert ("Proxy trình duyệt từ chối CONNECT tới đích đã kiểm "
            "ở cổng 80").encode() in ket
    assert len(da_gui) == 1
    assert da_gui[0].startswith(f"CONNECT {_IP_CONG_1}:80 ".encode())
    assert b"cong.example" not in da_gui[0]


def test_mo_dong_nhieu_workspace_dung_chung_mot_cong(tmp_path, monkeypatch):
    from types import SimpleNamespace
    from unittest.mock import AsyncMock

    ws = _tao_ho_so_gia(monkeypatch, tmp_path)
    (tmp_path / "profiles" / "ho-so-khac").mkdir()
    trang = SimpleNamespace(url="about:blank", is_closed=lambda: False,
                            bring_to_front=AsyncMock(), goto=AsyncMock())
    cac_proxy = []
    may_chu = []
    khoi_dong_that = asyncio.start_server

    async def khoi_dong(*a, **kw):
        may = await khoi_dong_that(*a, **kw)
        may_chu.append(may)
        return may

    async def lay(profile, **kw):
        cac_proxy.append(kw["proxy_chan_dich"])
        return SimpleNamespace(pages=[trang])

    monkeypatch.setattr(asyncio, "start_server", khoi_dong)
    pool = SimpleNamespace(get=lay, close_profile=AsyncMock(return_value=True))
    router = ws.create_router(pool, lambda: None)
    mo = next(r.endpoint for r in router.routes if r.path.endswith("/open"))
    dong = next(r.endpoint for r in router.routes if r.path.endswith("/close"))

    async def chay():
        try:
            await asyncio.gather(mo("ho-so-gia", ws.OpenWorkspace()),
                                 mo("ho-so-khac", ws.OpenWorkspace()))
            await dong("ho-so-gia")
            assert len(may_chu) == 1 and may_chu[0].is_serving()
            await mo("ho-so-gia", ws.OpenWorkspace())
            assert len(may_chu) == 1
            assert len(cac_proxy) == 3 and len(set(cac_proxy)) == 1
        finally:
            for may in may_chu:
                may.close()
                await may.wait_closed()

    asyncio.run(chay())


def test_mo_workspace_dns_cham_khong_chan_event_loop(tmp_path):
    """A8 qua ``open_workspace``: DNS chậm chạy ở luồng khác, event loop
    vẫn chạy việc khác trong lúc chờ phân giải."""
    class TrangGia:
        url = "about:blank"

        def is_closed(self):
            return False

        async def bring_to_front(self):
            pass

        async def goto(self, url, wait_until=None, timeout=None):
            self.url = url

    trang = TrangGia()

    class ContextGia:
        pages = [trang]

        async def new_page(self):
            return trang

    class PoolGia:
        async def get(self, profile, headless=False, manual=False,
                      cho_toi_da=None, proxy_chan_dich=None):
            return ContextGia()

    def dns_cham(host, cong=None, **_kw):
        time.sleep(0.4)
        return [(socket.AF_INET, socket.SOCK_STREAM, 6, "", (_IP_CONG_1, cong or 80))]

    with pytest.MonkeyPatch.context() as mp:
        ws = _tao_ho_so_gia(mp, tmp_path)
        mp.setattr(ws.socket, "getaddrinfo", dns_cham)
        mo = _endpoint_mo_workspace(PoolGia())

        async def chay():
            dem = 0
            xong = False

            async def nhip():
                nonlocal dem
                while not xong:
                    dem += 1
                    await asyncio.sleep(0.02)

            viec_nhip = asyncio.create_task(nhip())
            viec_mo = asyncio.create_task(
                mo("ho-so-gia", ws.OpenWorkspace(url="http://mot.example/")))
            await asyncio.sleep(0.15)
            dem_giua_chung = dem
            ket = await viec_mo
            xong = True
            await viec_nhip
            return dem_giua_chung, ket

        dem_giua_chung, ket = asyncio.run(chay())
    assert ket == {"profile": "ho-so-gia", "open": True}
    assert dem_giua_chung >= 3, "event loop phải chạy tiếp trong lúc chờ DNS"


def test_sinh_anh_chi_dem_anh_dung_duoc():
    """A5: data ảnh rỗng và blob không chuyển được không tính là ảnh."""
    from contextlib import asynccontextmanager

    du_lieu = {"urls": []}

    class TrangGia:
        url = "https://gemini.google.com/app"

        async def evaluate(self, _script):
            raise RuntimeError("không chuyển được blob")

    @asynccontextmanager
    async def trang_pool(profile=None, headless=False):
        yield TrangGia()

    async def san_sang(page, timeout=30):
        pass

    async def bat_tool(page, ten):
        return True

    async def dien(page, prompt):
        pass

    async def bam_gui(page):
        return True

    async def cho_anh(page, timeout=120):
        return list(du_lieu["urls"])

    with pytest.MonkeyPatch.context() as mp:
        mp.setattr(gw.pool, "page", trang_pool)
        mp.setattr(gw, "_wait_for_ready", san_sang)
        mp.setattr(gw, "_activate_tool", bat_tool)
        mp.setattr(gw, "_inject_prompt", dien)
        mp.setattr(gw, "_click_send", bam_gui)
        mp.setattr(gw, "_wait_for_image", cho_anh)
        du_lieu["urls"] = ["data:,", "data:image/png;base64,",
                           "blob:https://gemini.example/anh"]
        with pytest.raises(RuntimeError, match="không chuyển được"):
            asyncio.run(gw.generate_image("p", "vẽ thử"))
        du_lieu["urls"] = ["data:,", "data:image/png;base64,AAAA",
                           "https://cdn.example/anh.jpg"]
        ket = asyncio.run(gw.generate_image("p", "vẽ thử"))
    assert ket["count"] == 2
    assert [a["url"] for a in ket["images"]] == [
        "data:image/png;base64,AAAA", "https://cdn.example/anh.jpg"]


def test_tai_mp4_rong_va_loi_deu_giai_phong_phan_hoi():
    """A6/A7: MP4 rỗng/lỗi HTTP là lỗi, phản hồi luôn được dispose;
    nhật ký/lỗi không kèm nguyên ngoại lệ tải."""
    import base64

    class PhanHoiGia:
        def __init__(self, ok, status, than):
            self.ok, self.status, self.than = ok, status, than
            self.da_dispose = False

        async def body(self):
            return self.than

        async def dispose(self):
            self.da_dispose = True

    def trang_voi(phan_hoi=None, loi=None):
        class YeuCauGia:
            async def get(self, src, timeout=None):
                if loi is not None:
                    raise loi
                return phan_hoi

        class ContextGia:
            request = YeuCauGia()

        class TrangGia:
            context = ContextGia()

        return TrangGia()

    for phan_hoi, mau in [
        (PhanHoiGia(False, 403, b""), "HTTP 403"),
        (PhanHoiGia(True, 200, b""), "thân phản hồi rỗng"),
    ]:
        with pytest.raises(RuntimeError, match=mau):
            asyncio.run(gw._tai_mp4(trang_voi(phan_hoi), "https://cdn.example/nhac.mp4"))
        assert phan_hoi.da_dispose, "phản hồi lỗi vẫn phải dispose"

    phan_hoi = PhanHoiGia(True, 200, b"mp4-gia")
    ket = asyncio.run(gw._tai_mp4(trang_voi(phan_hoi), "https://cdn.example/nhac.mp4"))
    assert ket == "data:video/mp4;base64," + base64.b64encode(b"mp4-gia").decode()
    assert phan_hoi.da_dispose

    with pytest.raises(RuntimeError) as loi:
        asyncio.run(gw._tai_mp4(
            trang_voi(loi=RuntimeError("đường dẫn có chữ ký riêng")),
            "https://cdn.example/nhac.mp4"))
    assert "chữ ký riêng" not in str(loi.value)
    assert "RuntimeError" in str(loi.value)


@pytest.mark.parametrize("buoc", ["get", "body"])
def test_tao_nhac_khong_lo_loi_tai_mp4(buoc, monkeypatch, caplog):
    from contextlib import asynccontextmanager
    from types import SimpleNamespace
    from unittest.mock import AsyncMock

    loi_rieng = RuntimeError("đường dẫn có chữ ký riêng")
    phan_hoi = SimpleNamespace(ok=True, status=200, body=AsyncMock(), dispose=AsyncMock())
    yeu_cau = SimpleNamespace(get=AsyncMock(return_value=phan_hoi))
    if buoc == "get":
        yeu_cau.get.side_effect = loi_rieng
    else:
        phan_hoi.body.side_effect = loi_rieng

    @asynccontextmanager
    async def trang_pool(profile=None, headless=False):
        yield SimpleNamespace(url=gw._GEMINI_HOME, evaluate=AsyncMock(return_value="nhạc giả"),
                              context=SimpleNamespace(request=yeu_cau))

    monkeypatch.setattr(gw.pool, "page", trang_pool)
    monkeypatch.setattr(gw, "_wait_for_ready", AsyncMock())
    monkeypatch.setattr(gw, "_inject_prompt", AsyncMock())
    monkeypatch.setattr(gw, "_click_send", AsyncMock(return_value=True))
    monkeypatch.setattr(gw, "_wait_for_music", AsyncMock(return_value="https://cdn.example/nhac.mp4"))
    with pytest.raises(RuntimeError, match="không tải được mp4") as loi:
        asyncio.run(gw.generate_music("ho-so-gia", "nhạc thử"))
    assert "RuntimeError" in str(loi.value)
    assert "chữ ký riêng" not in str(loi.value)
    assert "chữ ký riêng" not in caplog.text
    if buoc == "body":
        phan_hoi.dispose.assert_awaited_once()
    else:
        phan_hoi.dispose.assert_not_awaited()


def test_model_tracker_ghi_hong_giu_nguyen_ban_cu(tmp_path, monkeypatch):
    """B8 qua ``record`` thật: ghi hỏng thì ném lỗi và tệp cũ nguyên
    vẹn, model đã học không biến mất."""
    from src.solvers import model_tracker as mt

    tep = tmp_path / "model_tracker.json"
    tep.write_text(json.dumps({"gemini::p": ["Cu"]}), encoding="utf-8")
    monkeypatch.setattr(mt, "_TRACKER_FILE", tep)
    mt.record("gemini", "p", "Moi")
    assert mt.list_seen("gemini", "p") == ["Cu", "Moi"]
    assert not (tmp_path / "model_tracker.json.tmp").exists()

    (tmp_path / "model_tracker.json.tmp").mkdir()  # ghi tệp tạm sẽ hỏng
    with pytest.raises(OSError):
        mt.record("gemini", "p", "Hong")
    assert mt.list_seen("gemini", "p") == ["Cu", "Moi"]
    assert json.loads(tep.read_text(encoding="utf-8")) == {"gemini::p": ["Cu", "Moi"]}


def test_cho_nut_hien_roi_moi_bam():
    som, cho, dau, ten = asyncio.run(_chay())
    assert som is False, "nút chưa vẽ thì không có gì để bấm"
    assert 3.5 < cho < 12 and dau is True
    assert ten == "da-bam", "bấm lại khi trang đã gắn hành động"
