# NGUỒN: web2api (mã nội bộ, không thuộc nguồn c2a)
"""Đọc mã xác minh nhà cung cấp gửi về Gmail bằng chính phiên Google đã đăng nhập ở hồ sơ trình duyệt.

Dùng nguồn cấp thư chưa đọc của Gmail (Atom): chỉ đọc, không mở thư, không đổi trạng thái đã đọc, và chỉ trả về mã của thư
do đúng tên miền nhà cung cấp gửi sau mốc đã cho. Tiêu đề và nội dung thư không ra khỏi hàm này, không vào nhật ký.
"""
from __future__ import annotations

import logging
import re
from datetime import datetime
from urllib.parse import urlsplit

from .browser_pool import pool

logger = logging.getLogger(__name__)

NGUON = "https://mail.google.com/mail/feed/atom"
_TRAN = 512 * 1024
_THE = re.compile(r"<(title|summary|issued|email)>([^<]*)</\1>")
# Mã 6–8 chữ số đứng riêng: không nằm trong số dài hơn, địa chỉ hay số tiền.
_MA = re.compile(r"(?<![\w#./-])(\d{6,8}|\d{3}[ -]\d{3})(?![\w/-]|\.\d)")


class ChuaVaoGmail(RuntimeError):
    """Hồ sơ chưa có phiên Google dùng được cho Gmail."""


def _thuoc(dia_chi: str, mien: list[str]) -> bool:
    may = dia_chi.rpartition("@")[2].strip().lower()
    return any(may == m or may.endswith("." + m) for m in mien)


def tim_ma(atom: str, mien: list[str], tu: float) -> str | None:
    """Mã trong thư mới nhất thoả điều kiện."""
    ung: list[tuple[float, str]] = []
    for muc in re.findall(r"<entry>(.*?)</entry>", atom, re.S):
        the: dict[str, str] = {}
        for ten, gia_tri in _THE.findall(muc):
            the.setdefault(ten, gia_tri)
        try:
            luc = datetime.fromisoformat(the.get("issued", "")).timestamp()
        except ValueError:
            continue
        if luc < tu or not _thuoc(the.get("email", ""), mien):
            continue
        ma = _MA.search(the.get("title", "")) or _MA.search(the.get("summary", ""))
        if ma:
            ung.append((luc, re.sub(r"\D", "", ma[1])))
    return max(ung)[1] if ung else None


async def _nap(page) -> str | None:
    tra = await page.context.request.get(NGUON, timeout=20_000)
    kieu = tra.headers.get("content-type", "").split(";")[0]
    if tra.ok and kieu.endswith("xml"):
        return (await tra.body())[:_TRAN].decode("utf-8", "replace")
    logger.info("Gmail chưa cho đọc thư mới: http=%s kiểu=%s máy=%s", tra.status, kieu, urlsplit(tra.url).hostname)
    return None


async def doc_ma(profile: str, mien: list[str], tu: float) -> str | None:
    async with pool.page(profile=profile, headless=False) as page:
        atom = await _nap(page)
        if atom is None:
            # Phiên Google có sẵn nhưng Gmail chỉ cấp phiên riêng của nó khi hộp thư được mở một lần.
            await page.goto("https://mail.google.com/mail/u/0/", wait_until="load", timeout=40_000)
            logger.info("mở hộp thư: %s%s", urlsplit(page.url).hostname, urlsplit(page.url).path)
            atom = await _nap(page)
        if atom is None:
            raise ChuaVaoGmail
        return tim_ma(atom, mien, tu)
