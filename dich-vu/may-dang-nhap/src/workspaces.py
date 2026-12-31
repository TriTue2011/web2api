# NGUỒN: TriTue2011/chatgpt2api@d879b034fa21 — captcha-solver/src/workspaces.py (chép từ c2a, KHÔNG viết lại; đã thay danh tính thật của nhà bằng ví dụ). Chỗ chỉnh cho web2api đánh dấu «# W2A:».
"""User-controlled persistent browser workspaces, independent of automation jobs."""
from __future__ import annotations

import ipaddress
import json
import secrets
import socket
from urllib.parse import urlsplit

from fastapi import APIRouter, Depends, HTTPException
from pydantic import BaseModel, Field

from .browser_pool import HoSoDangBan, _PROFILE_SLUG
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


def kiem_url_cong_khai(url: str) -> str:
    """W2A: Kiểm URL trước khi cho trình duyệt điều hướng — chặn file://, loopback, LAN, metadata."""
    s = str(url or "").strip()
    if not s or any(ord(c) < 32 or ord(c) == 127 for c in s):
        raise ValueError("URL không hợp lệ.")
    parsed = urlsplit(s)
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
            infos = socket.getaddrinfo(host, parsed.port or (443 if parsed.scheme == "https" else 80), type=socket.SOCK_STREAM)
        except OSError:
            raise ValueError("Không phân giải được tên miền đích.") from None
        ds_ip = list({ipaddress.ip_address(x[4][0]) for x in infos})
        if not ds_ip:
            raise ValueError("Không phân giải được địa chỉ IP đích.")
    for ip in ds_ip:
        ly_do = _ip_bi_chan(ip)
        if ly_do:
            raise ValueError(f"URL bị chặn do trỏ vào địa chỉ không công khai ({ly_do}).")
    return s


async def click_checkbox(page):
    """W2A: Ranh giới cứng — không tự bấm ô reCAPTCHA; yêu cầu người thao tác trực tiếp trên noVNC."""
    _ = page
    return {
        "status": "needs_user",
        "can_nguoi": True,
        "message": "Hệ thống không tự bấm ô xác minh CAPTCHA — hãy thao tác trực tiếp trên noVNC.",
    }


# W2A: Hỗ trợ gắn thêm dependency kiểm tra nhóm tính năng (mặc định thuộc nhóm dang_nhap).
def create_router(pool, authenticate, check_feature=None):
    deps = [Depends(authenticate)]
    if check_feature is not None:
        deps.append(Depends(check_feature("dang_nhap")))
    router = APIRouter(prefix="/v1/workspaces", dependencies=deps)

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
                url = kiem_url_cong_khai(url)
            except ValueError as exc:
                raise HTTPException(400, str(exc)) from None
        try:
            context = await pool.get(profile, headless=False, manual=True, cho_toi_da=5)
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
