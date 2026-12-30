# NGUỒN: TriTue2011/chatgpt2api@d879b034fa21 — captcha-solver/src/workspaces.py (chép từ c2a, KHÔNG viết lại; đã thay danh tính thật của nhà bằng ví dụ). Chỗ chỉnh cho web2api đánh dấu «# W2A:».
"""User-controlled persistent browser workspaces, independent of automation jobs."""
from __future__ import annotations

import asyncio
import base64
import ipaddress
import json
import secrets
import socket
from urllib.parse import unquote, urlsplit

from fastapi import APIRouter, Depends, HTTPException
from pydantic import BaseModel, Field

from .browser_pool import HoSoDangBan, _PROFILE_SLUG, proxy_moi_truong
from .settings import settings


class NewWorkspace(BaseModel):
    name: str = Field(min_length=1, max_length=100)


class OpenWorkspace(BaseModel):
    url: str = Field(default="", max_length=2048)


# W2A: Chống SSRF và file:// cho mọi URL mở trình duyệt (/v1/session/manual-login, /v1/workspaces/*/open).
def _ip_bi_chan(ip: ipaddress.IPv4Address | ipaddress.IPv6Address) -> str | None:
    if isinstance(ip, ipaddress.IPv6Address) and ip.ipv4_mapped:
        ip = ip.ipv4_mapped
    if ip.is_loopback:
        return "loopback"
    if ip.is_link_local:
        return "link-local / metadata"
    if ip.is_private:
        return "mạng nội bộ"
    if ip.is_unspecified or ip.is_multicast or ip.is_reserved:
        return "địa chỉ không định tuyến"
    if not ip.is_global:
        return "địa chỉ không công khai"
    if isinstance(ip, ipaddress.IPv6Address):
        nhung = [ip.sixtofour] if ip.sixtofour else []
        if ip.teredo:
            nhung += list(ip.teredo)
        for v4 in nhung:
            ly_do = _ip_bi_chan(v4)
            if ly_do:
                return f"IPv4 nhúng: {ly_do}"
    return None


def _phan_giai_cong_khai(url: str):
    """Kiểm URL công khai và trả ``(url, parsed, host, ds_ip)`` đã phân giải.

    Mọi địa chỉ DNS trả về đều phải công khai; chỉ một địa chỉ nội bộ trong
    danh sách cũng chặn cả URL, để lớp kết nối không chọn phải địa chỉ đó.
    """
    s = str(url or "").strip()
    if not s or any(ord(c) < 32 or ord(c) == 127 for c in s):
        raise ValueError("URL không hợp lệ.")
    parsed = urlsplit(s)
    try:
        cong = parsed.port
    except ValueError:
        raise ValueError("URL không hợp lệ.") from None
    if parsed.scheme not in ("http", "https") or not parsed.hostname or parsed.username or parsed.password:
        raise ValueError("URL cần là http(s) công khai, không chứa tài khoản/mật khẩu.")
    host = parsed.hostname.strip().rstrip(".").lower()
    if host in ("localhost", "ip6-localhost", "ip6-loopback") or host.endswith(
        (".localhost", ".local", ".internal", ".home.arpa")
    ):
        raise ValueError("URL không được trỏ vào máy cục bộ hoặc tên miền nội bộ.")
    try:
        ds_ip = [ipaddress.ip_address(host)]
    except ValueError:
        if "." not in host:
            raise ValueError("Tên máy nội bộ không được phép mở qua trình duyệt.") from None
        try:
            infos = socket.getaddrinfo(host, cong or (443 if parsed.scheme == "https" else 80), type=socket.SOCK_STREAM)
        except OSError:
            raise ValueError("Không phân giải được tên miền đích.") from None
        ds_ip = []
        for x in infos:
            ip = ipaddress.ip_address(x[4][0])
            if ip not in ds_ip:
                ds_ip.append(ip)
        if not ds_ip:
            raise ValueError("Không phân giải được địa chỉ IP đích.")
    for ip in ds_ip:
        ly_do = _ip_bi_chan(ip)
        if ly_do:
            raise ValueError(f"URL bị chặn do trỏ vào địa chỉ không công khai ({ly_do}).")
    return s, parsed, host, ds_ip


def kiem_url_cong_khai(url: str) -> str:
    """W2A: Kiểm URL trước khi cho trình duyệt điều hướng — chặn file://, loopback, LAN, metadata."""
    return _phan_giai_cong_khai(url)[0]


async def kiem_url_cong_khai_async(url: str) -> str:
    """Như ``kiem_url_cong_khai`` nhưng phân giải DNS ở luồng khác, không chặn event loop (A8)."""
    return await asyncio.to_thread(kiem_url_cong_khai, url)


async def ghim_cac_dich_cong_khai(url: str) -> list[tuple[str, str, str | None]]:
    """Phân giải + kiểm công khai rồi GHIM đích kết nối vào IP đã kiểm (B1).

    Trả danh sách ``(url_da_ghim_ip, host_header, sni_hostname)``, một mục
    cho MỌI địa chỉ công khai DNS trả về: người gọi thử lần lượt từng IP khi
    IP trước không kết nối được, như khi thư viện tự phân giải, thay vì hỏng
    ngay ở IP đầu. Người gọi kết nối thẳng tới IP trong URL đã ghim, kèm
    ``Host`` và SNI của tên gốc, nên DNS không còn cơ hội đổi đáp án giữa lúc
    kiểm và lúc kết nối (rebinding). Phân giải chạy ở luồng khác, không chặn
    event loop (A8).
    """
    _s, parsed, host, ds_ip = await asyncio.to_thread(_phan_giai_cong_khai, url)
    cong = f":{parsed.port}" if parsed.port else ""
    duong = parsed.path or "/"
    truy_van = f"?{parsed.query}" if parsed.query else ""
    try:
        ipaddress.ip_address(host)
        host_ascii = f"[{host}]" if ":" in host else host
        sni = None
    except ValueError:
        try:
            host_ascii = host.encode("idna").decode("ascii")
        except UnicodeError:
            raise ValueError("URL không hợp lệ.") from None
        sni = host_ascii if parsed.scheme == "https" else None
    return [(f"{parsed.scheme}://{f'[{ip}]' if ip.version == 6 else ip}{cong}{duong}{truy_van}",
             host_ascii + cong, sni) for ip in ds_ip]


class _ProxyChanDich:
    """Proxy cục bộ chặn đích nội bộ ở LỚP KẾT NỐI của workspace (B2).

    Context workspace được mở với proxy này (``BrowserPool.get`` nhận
    ``proxy_chan_dich``) cho HTTP(S), từng chặng chuyển hướng, tài nguyên
    con và WebSocket. WebRTC được hạn chế riêng khi mở trình duyệt.
    Mỗi đích được phân giải và kiểm công khai rồi kết nối tới IP đã
    ghim, kể cả qua proxy môi trường: DNS không đổi được đáp án, và
    trình duyệt tự điều hướng/chuyển hướng như thường thay vì bị route
    handler tải hộ rồi ``fulfill``. Đích không kiểm được thì từ chối
    kết nối (fail-closed), không thả qua.

    ``_ket_noi`` là điểm nối duy nhất tới đích thật; test thay nó bằng
    lớp kết nối giả để đánh dấu đích cấm mà không cần IP thật.
    """

    def __init__(self):
        self._server = None
        self._loop = None
        self.url = ""

    async def khoi_dong(self) -> str:
        loop = asyncio.get_running_loop()
        if self._server is not None and self._loop is not loop:
            # Server gắn với event loop cũ đã đóng thì không ai phục vụ
            # kết nối nữa; mở lại trên loop hiện tại thay vì trả URL chết.
            self._server.close()
            self._server = None
        if self._server is None:
            self._server = await asyncio.start_server(
                self._xu_ly, "127.0.0.1", 0, limit=262_144)
            self._loop = loop
            cong = self._server.sockets[0].getsockname()[1]
            self.url = f"http://127.0.0.1:{cong}"
        return self.url

    @staticmethod
    async def _ham_socks5(doc, ghi, proxy, ip, cong):
        """Gửi địa chỉ nhị phân để SOCKS5 không phân giải lại tên miền."""
        co_tai_khoan = proxy.username is not None
        ghi.write(b"\x05\x01\x02" if co_tai_khoan else b"\x05\x01\x00")
        await ghi.drain()
        if await doc.readexactly(2) != (b"\x05\x02" if co_tai_khoan else b"\x05\x00"):
            raise OSError("Proxy SOCKS5 từ chối phương thức xác thực.")
        if co_tai_khoan:
            ten = unquote(proxy.username).encode()
            mk = unquote(proxy.password or "").encode()
            ghi.write(b"\x01" + bytes([len(ten)]) + ten + bytes([len(mk)]) + mk)
            await ghi.drain()
            if await doc.readexactly(2) != b"\x01\x00":
                raise OSError("Proxy SOCKS5 từ chối xác thực.")
        loai = b"\x01" if ip.version == 4 else b"\x04"
        ghi.write(b"\x05\x01\x00" + loai + ip.packed + cong.to_bytes(2, "big"))
        await ghi.drain()
        dau = await doc.readexactly(4)
        if dau[:3] != b"\x05\x00\x00":
            raise OSError("Proxy SOCKS5 từ chối kết nối.")
        if dau[3] == 3:
            dai = (await doc.readexactly(1))[0]
        elif dau[3] in (1, 4):
            dai = 4 if dau[3] == 1 else 16
        else:
            raise OSError("Phản hồi SOCKS5 không hợp lệ.")
        await doc.readexactly(dai + 2)

    async def _qua_proxy(self, proxy, ip, cong):
        """Mọi đích qua proxy đều hầm tới IP đã ghim, kể cả HTTP thường.

        HTTP thường mà chuyển tiếp URL tuyệt đối chứa IP thì proxy đúng
        chuẩn dựng lại ``Host`` từ URL, máy chủ nhiều tên miền trên một IP
        trả trang mặc định. Hầm CONNECT tới IP đã ghim rồi gửi yêu cầu
        dạng đường dẫn gốc kèm ``Host`` tên miền gốc mới đúng trang.
        """
        cong_mac_dinh = {"http": 80, "https": 443, "socks5": 1080}
        if proxy.scheme not in cong_mac_dinh or not proxy.hostname:
            raise OSError("Proxy trình duyệt không hợp lệ.")
        doc, ghi = await asyncio.open_connection(
            proxy.hostname, proxy.port or cong_mac_dinh[proxy.scheme],
            ssl=proxy.scheme == "https")
        try:
            if proxy.scheme == "socks5":
                await self._ham_socks5(doc, ghi, proxy, ip, cong)
                return doc, ghi, "", ""
            dich = f"[{ip}]:{cong}" if ip.version == 6 else f"{ip}:{cong}"
            xac_thuc = ""
            if proxy.username is not None:
                tk = unquote(proxy.username) + ":" + unquote(proxy.password or "")
                ma = base64.b64encode(tk.encode()).decode()
                xac_thuc = f"Proxy-Authorization: Basic {ma}"
            dau = f"CONNECT {dich} HTTP/1.1\r\nHost: {dich}\r\n"
            if xac_thuc:
                dau += xac_thuc + "\r\n"
            ghi.write((dau + "\r\n").encode("ascii"))
            await ghi.drain()
            tra = await doc.readuntil(b"\r\n\r\n")
            if tra.split(b"\r\n", 1)[0].split()[1:2] != [b"200"]:
                # Không tự gửi tên miền chưa kiểm cho proxy thay đường hầm.
                raise OSError(
                    "Proxy trình duyệt từ chối CONNECT tới đích đã kiểm "
                    f"ở cổng {cong}.")
            return doc, ghi, "", ""
        except BaseException:
            ghi.close()
            raise

    async def _ket_noi(self, url: str):
        """Kiểm đích công khai rồi kết nối tới IP đã ghim, thử mọi IP."""
        _s, parsed, _host, ds_ip = await asyncio.to_thread(
            _phan_giai_cong_khai, url)
        cong = parsed.port or (443 if parsed.scheme == "https" else 80)
        proxy_url = proxy_moi_truong()
        proxy = urlsplit(proxy_url) if proxy_url else None
        loi: OSError | None = None
        for ip in ds_ip:
            try:
                if proxy:
                    noi = self._qua_proxy(proxy, ip, cong)
                    return await asyncio.wait_for(noi, timeout=15)
                doc, ghi = await asyncio.wait_for(
                    asyncio.open_connection(str(ip), cong), timeout=15)
                return doc, ghi, "", ""
            except OSError as exc:
                loi = exc
        raise loi or OSError("Không kết nối được tới đích đã kiểm.")

    @staticmethod
    async def _tu_choi(ghi, ma: int = 403, noi_dung: str = "") -> None:
        than = noi_dung.encode("utf-8")
        ly_do = {400: "Bad Request", 403: "Forbidden",
                 502: "Bad Gateway"}.get(ma, "Forbidden")
        ghi.write((f"HTTP/1.1 {ma} {ly_do}\r\nContent-Length: {len(than)}\r\n"
                   "Content-Type: text/plain; charset=utf-8\r\n"
                   "Connection: close\r\n\r\n").encode("latin-1") + than)
        await ghi.drain()

    @staticmethod
    async def _bom(doc, ghi) -> None:
        try:
            while True:
                du_lieu = await doc.read(65_536)
                if not du_lieu:
                    break
                ghi.write(du_lieu)
                await ghi.drain()
        except (ConnectionError, asyncio.CancelledError):
            pass
        finally:
            try:
                ghi.write_eof()
            except (ConnectionError, OSError, RuntimeError):
                pass

    @staticmethod
    async def _bom_du(doc, ghi, dai: int) -> None:
        while dai:
            du_lieu = await doc.readexactly(min(dai, 65_536))
            ghi.write(du_lieu)
            await ghi.drain()
            dai -= len(du_lieu)

    async def _bom_tung_khoi(self, doc, ghi) -> None:
        """Dừng ở khối cuối và tiêu đề cuối, không đọc sang yêu cầu sau."""
        while True:
            dong = await doc.readuntil(b"\r\n")
            so = dong[:-2].split(b";", 1)[0]
            if not so or any(c not in b"0123456789abcdefABCDEF" for c in so):
                raise ValueError("Kích thước khối HTTP không hợp lệ.")
            dai = int(so, 16)
            ghi.write(dong)
            if not dai:
                while True:
                    dong = await doc.readuntil(b"\r\n")
                    if dong == b"\r\n":
                        ghi.write(dong)
                        await ghi.drain()
                        return
                    if b":" not in dong or dong[:1].isspace():
                        raise ValueError("Tiêu đề cuối HTTP không hợp lệ.")
                    if not dong.lower().startswith(b"proxy-"):
                        ghi.write(dong)
                        await ghi.drain()
            await self._bom_du(doc, ghi, dai)
            if await doc.readexactly(2) != b"\r\n":
                raise ValueError("Khối HTTP không hợp lệ.")
            ghi.write(b"\r\n")
            await ghi.drain()

    async def _bom_phan_hoi(self, doc, ghi, phuong_thuc, nang_cap) -> bool:
        """Chỉ ép đóng ở phản hồi cuối; trả True khi đã nâng cấp giao thức."""
        while True:
            dau = await doc.readuntil(b"\r\n\r\n")
            dong = dau.split(b"\r\n")
            ma = int(dong[0].split()[1])
            if ma == 101:
                if not nang_cap:
                    return False
                ghi.write(dau)
                await ghi.drain()
                return True
            if not 100 <= ma < 200:
                break
            ghi.write(dau)
            await ghi.drain()
        giu = [dong[0]]
        tieu_de = {}
        for d in dong[1:]:
            if not d or b":" not in d:
                continue
            ten, gia = d.split(b":", 1)
            ten = ten.strip().lower()
            if ten not in (b"connection", b"proxy-connection",
                           b"keep-alive", b"proxy-authenticate"):
                giu.append(d)
                tieu_de[ten] = gia.strip()
        giu.append(b"Connection: close")
        ghi.write(b"\r\n".join(giu) + b"\r\n\r\n")
        await ghi.drain()
        if phuong_thuc.upper() == "HEAD" or ma in (204, 304):
            return False
        # Máy chủ có thể giữ kết nối sau khi trả đủ thân phản hồi.
        if b"transfer-encoding" in tieu_de:
            if tieu_de[b"transfer-encoding"].lower().split(b",")[-1].strip() == b"chunked":
                await self._bom_tung_khoi(doc, ghi)
            else:
                await self._bom(doc, ghi)
        elif b"content-length" in tieu_de:
            dai = tieu_de[b"content-length"]
            if not dai.isdigit():
                raise ValueError("Độ dài phản hồi HTTP không hợp lệ.")
            await self._bom_du(doc, ghi, int(dai))
        else:
            await self._bom(doc, ghi)
        return False

    async def _noi_hai_chieu(self, doc_a, ghi_a, doc_b, ghi_b) -> None:
        """Chỉ bơm tự do sau CONNECT hoặc nâng cấp giao thức thành công."""
        viec = [asyncio.create_task(self._bom(doc_a, ghi_b)),
                asyncio.create_task(self._bom(doc_b, ghi_a))]
        try:
            await asyncio.wait(viec, return_when=asyncio.FIRST_COMPLETED)
        finally:
            for v in viec:
                v.cancel()
            await asyncio.gather(*viec, return_exceptions=True)

    async def _xu_ly(self, doc, ghi) -> None:
        try:
            await self._phuc_vu(doc, ghi)
        except Exception:  # noqa: BLE001 - kết nối hỏng thì đóng, không thả qua
            pass
        finally:
            try:
                ghi.close()
            except Exception:  # noqa: BLE001
                pass

    async def _phuc_vu(self, doc, ghi) -> None:
        dau = await asyncio.wait_for(doc.readuntil(b"\r\n\r\n"), timeout=30)
        dong = dau.split(b"\r\n")
        phan = dong[0].decode("latin-1").split(" ")
        if len(phan) != 3:
            await self._tu_choi(ghi, 400)
            return
        phuong_thuc, dich, phien_ban = phan
        tieu_de = {}
        for d in dong[1:]:
            if b":" in d:
                ten, gia = d.split(b":", 1)
                ten = ten.decode("latin-1").strip().lower()
                if ten in ("content-length", "transfer-encoding") and ten in tieu_de:
                    await self._tu_choi(ghi, 400)
                    return
                tieu_de[ten] = gia.decode("latin-1").strip()
        if phuong_thuc.upper() == "CONNECT":
            # https/wss: đích là authority host:cổng; kiểm như URL https
            # rồi hầm nguyên byte TLS tới IP đã ghim.
            try:
                doc_dich, ghi_dich, _, _ = await self._ket_noi(f"https://{dich}/")
            except Exception:  # noqa: BLE001 - không kiểm/kết nối được thì chặn
                await self._tu_choi(ghi)
                return
            ghi.write(b"HTTP/1.1 200 Connection Established\r\n\r\n")
            await ghi.drain()
            try:
                await self._noi_hai_chieu(doc, ghi, doc_dich, ghi_dich)
            finally:
                ghi_dich.close()
            return
        # HTTP thường: trình duyệt gửi URL tuyệt đối qua proxy. Kiểm đích
        # của CHÍNH yêu cầu này; yêu cầu sau trên cùng kết nối không được
        # lọt kiểm nên đóng kết nối sau mỗi phản hồi (trừ nâng cấp
        # WebSocket, vốn gắn với đúng đích đã kiểm này).
        # WebSocket thường qua proxy cũng là URL tuyệt đối, có thể ghi
        # ``ws://``: kiểm/kết nối như http cùng đích, đường giữ nguyên.
        if dich.lower().startswith("ws://"):
            dich = "http://" + dich[5:]
        if not dich.lower().startswith("http://"):
            await self._tu_choi(ghi, 400)
            return
        tung_khoi = "transfer-encoding" in tieu_de
        dai = tieu_de.get("content-length", "0")
        if (not dai.isascii() or not dai.isdigit()
                or (tung_khoi and ("content-length" in tieu_de
                    or tieu_de["transfer-encoding"].lower() != "chunked"))):
            await self._tu_choi(ghi, 400)
            return
        try:
            doc_dich, ghi_dich, tien_to, xac_thuc = await self._ket_noi(dich)
        except OSError as exc:
            # Proxy từ chối CONNECT (kể cả cổng 80) thì báo rõ lý do,
            # không lặng lẽ gửi tên miền chưa kiểm cho proxy.
            if str(exc).startswith("Proxy trình duyệt từ chối CONNECT"):
                await self._tu_choi(ghi, 502, str(exc))
            else:
                await self._tu_choi(ghi)
            return
        except Exception:  # noqa: BLE001
            await self._tu_choi(ghi)
            return
        try:
            parsed = urlsplit(dich)
            duong = parsed.path or "/"
            if parsed.query:
                duong += f"?{parsed.query}"
            nang_cap = "upgrade" in tieu_de and "upgrade" in {
                x.strip() for x in tieu_de.get("connection", "").lower().split(",")}
            gui = [f"{phuong_thuc} {tien_to}{duong} {phien_ban}"]
            if xac_thuc:
                gui.append(xac_thuc)
            for d in dong[1:]:
                if not d or b":" not in d:
                    continue
                ten = d.split(b":", 1)[0].decode("latin-1").strip().lower()
                # Tiêu đề proxy-* là của chặng trình duyệt→proxy, không
                # được chuyển tiếp tới máy chủ đích.
                if ten.startswith("proxy-") or (ten == "connection" and not nang_cap):
                    continue
                gui.append(d.decode("latin-1"))
            if not nang_cap:
                gui.append("Connection: close")
            ghi_dich.write(("\r\n".join(gui) + "\r\n\r\n").encode("latin-1"))
            await ghi_dich.drain()
            # Đọc phản hồi song song để chuyển được 100 Continue và lỗi sớm.
            # Chiều gửi chỉ chuyển đúng thân của yêu cầu đã kiểm đích.
            gui_than = asyncio.create_task(
                self._bom_tung_khoi(doc, ghi_dich) if tung_khoi
                else self._bom_du(doc, ghi_dich, int(dai)))
            nhan = asyncio.create_task(
                self._bom_phan_hoi(doc_dich, ghi, phuong_thuc, nang_cap))
            da_nang_cap = False
            gui_xong = False
            try:
                while True:
                    if gui_than.done() and not gui_xong:
                        gui_xong = True
                        await gui_than
                    if nhan.done():
                        da_nang_cap = await nhan
                        break
                    # Theo dõi cả phía trình duyệt: đích im mà trình duyệt
                    # đã đóng thì huỷ chiều nhận ở finally và đóng kết nối
                    # ra ngay, không giữ socket mãi. Trình duyệt còn chờ
                    # thì chờ tiếp, phản hồi chậm không bị cắt.
                    if ghi.is_closing() or doc.at_eof():
                        break
                    cho = [v for v in (gui_than, nhan) if not v.done()]
                    await asyncio.wait(
                        cho, timeout=0.5,
                        return_when=asyncio.FIRST_COMPLETED)
                if da_nang_cap:
                    await gui_than
            finally:
                gui_than.cancel()
                nhan.cancel()
                await asyncio.gather(gui_than, nhan, return_exceptions=True)
            if da_nang_cap:
                await self._noi_hai_chieu(doc, ghi, doc_dich, ghi_dich)
        finally:
            ghi_dich.close()


async def click_checkbox(page):
    """W2A: Ranh giới cứng — không tự bấm ô reCAPTCHA; yêu cầu người thao tác trực tiếp trên noVNC."""
    _ = page
    return {
        "status": "needs_user",
        "can_nguoi": True,
        "message": "Hệ thống không tự bấm ô xác minh CAPTCHA — hãy thao tác trực tiếp trên noVNC.",
    }


# W2A: Hỗ trợ gắn thêm dependency kiểm tra nhóm tính năng (mặc định thuộc nhóm dang_nhap).
# GHICHU B3 (đã xác nhận ở nơi gọi, main.py): ``authenticate`` là
# ``require_api_key`` — một khoá dịch vụ dùng chung, trả ``None``, không có
# danh tính người dùng; ``check_feature`` là ``can_tinh_nang`` chỉ bật/tắt
# nhóm ``dang_nhap``. Không có chủ sở hữu để gắn/lọc workspace theo người;
# muốn cách ly theo người phải đổi hợp đồng xác thực ngoài phạm vi phiếu.
def create_router(pool, authenticate, check_feature=None):
    deps = [Depends(authenticate)]
    if check_feature is not None:
        deps.append(Depends(check_feature("dang_nhap")))
    router = APIRouter(prefix="/v1/workspaces", dependencies=deps)
    # Mọi hồ sơ dùng chung chính sách và một cổng lắng nghe.
    proxy = _ProxyChanDich()
    khoa_proxy = asyncio.Lock()

    def directory(profile):
        root = (settings.data_dir / "profiles").resolve()
        if not _PROFILE_SLUG.fullmatch(profile):
            raise HTTPException(400, "Tên hồ sơ không hợp lệ.")
        path = root / profile
        if path.is_symlink() or not path.is_dir():
            raise HTTPException(404, "Không tìm thấy workspace.")
        return path

    @router.get("")
    async def list_workspaces():
        root = settings.data_dir / "profiles"
        rows = []
        if root.exists():
            for child in sorted(root.iterdir()):
                if not _PROFILE_SLUG.fullmatch(child.name) or child.is_symlink() or not child.is_dir():
                    continue
                name = child.name
                try:
                    data = json.loads((child / ".workspace.json").read_text())
                    name = str(data.get("name") or name)[:100]
                except (OSError, ValueError, AttributeError):
                    pass
                rows.append({"profile": child.name, "name": name, "open": pool.is_loaded(child.name),
                             "manual": pool.is_manual(child.name)})
        return {"workspaces": rows}

    @router.post("")
    async def create(body: NewWorkspace):
        name = body.name.strip()
        if not name:
            raise HTTPException(400, "Nhập tên workspace.")
        # Labels never determine the cookie directory: even identical names
        # create separate accounts, with no localpart/email slug collisions.
        profile = "workspace-" + secrets.token_hex(12)
        path = pool._profile_dir(profile)
        (path / ".workspace.json").write_text(json.dumps({"name": name}, ensure_ascii=False))
        return {"profile": profile, "name": name}

    @router.post("/{profile}/open")
    async def open_workspace(profile: str, body: OpenWorkspace):
        directory(profile)
        url = body.url.strip()
        if url:
            try:
                url = await kiem_url_cong_khai_async(url)
            except ValueError as exc:
                raise HTTPException(400, str(exc)) from None
        # Kiểm URL ban đầu chưa đủ: máy chủ công khai có thể chuyển hướng
        # vào LAN. Chính sách nằm ở lớp kết nối: context mở qua proxy chặn
        # đích nội bộ, mọi chặng chuyển hướng đều bị kiểm và ghim IP ở đó,
        # trình duyệt tự điều hướng như thường.
        async with khoa_proxy:
            proxy_url = await proxy.khoi_dong()
        try:
            context = await pool.get(profile, headless=False, manual=True,
                                     cho_toi_da=5, proxy_chan_dich=proxy_url)
        except HoSoDangBan:
            raise HTTPException(409, "Hồ sơ đang có tác vụ; hãy chờ tác vụ xong rồi mở workspace.") from None
        pages = [page for page in context.pages if not page.is_closed()]
        page = pages[-1] if pages else await context.new_page()
        await page.bring_to_front()
        if url or page.url == "about:blank":
            try:
                await page.goto(url or "https://myaccount.google.com/", wait_until="domcontentloaded", timeout=30_000)
            except Exception:
                # Preserve the window/session on navigation failure so the user
                # can correct the address or continue a partially loaded login.
                return {"profile": profile, "open": True, "warning": "Trang chưa tải xong. Mở noVNC để kiểm tra."}
        return {"profile": profile, "open": True}

    @router.post("/{profile}/close")
    async def close_workspace(profile: str):
        directory(profile)
        try:
            closed = await pool.close_profile(profile, user_requested=True, cho_toi_da=5)
        except HoSoDangBan:
            raise HTTPException(409, "Hồ sơ đang có tác vụ; chưa đóng được.") from None
        return {"profile": profile, "closed": closed, "session_preserved": True}

    @router.post("/{profile}/checkbox")
    async def checkbox(profile: str):
        directory(profile)
        context = pool.get_cached(profile)
        if context is None:
            raise HTTPException(409, "Mở workspace trước khi bấm ô xác minh.")
        # This is also available while an onboarding job waits for a human.
        pages = [page for page in context.pages if not page.is_closed()]
        for page in reversed(pages):
            result = await click_checkbox(page)
            if result["status"] != "not_found":
                return result
        return {"status": "not_found", "message": "Không thấy ô reCAPTCHA; hãy kiểm tra cửa sổ noVNC."}

    return router
