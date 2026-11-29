"""Lỗi dạng OpenAI {"error": {"message", "type", "code"}} cho mọi API của lõi.

Khách của web2api là thư viện/ứng dụng nói chuẩn OpenAI (SDK openai, ứng dụng nhà thông minh…):
chúng đọc `error.message` để hiện cho người dùng. Trả lỗi kiểu FastAPI ({"detail": …})
thì khách chỉ thấy "Unknown error".
"""

from __future__ import annotations

from typing import Any

from fastapi import Request
from fastapi.responses import JSONResponse

from app.loi_openai_thuan import (
    LOAI_THEO_MA, TRAN_THONG_DIEP, TRAN_TOKEN,
    lam_sach_thong_diep, nhac_lai, loai_theo_ma, than_loi,
)


class LoiOpenAI(Exception):
    def __init__(self, ma: int, thong_diep: str, loai: str | None = None, code=None, headers: dict | None = None):
        super().__init__(thong_diep)
        self.ma = ma
        self.than = than_loi(ma, thong_diep, loai, code)
        self.headers = headers

    @property
    def status_code(self) -> int:
        return self.ma

    @property
    def code(self) -> Any:
        return self.than.get("error", {}).get("code")


async def xu_ly_loi_openai(_: Request, e: LoiOpenAI) -> JSONResponse:
    return JSONResponse(e.than, status_code=e.ma, headers=e.headers)
