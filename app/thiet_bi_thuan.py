"""Phép biến đổi và kiểm tra thuần của các tuyến thiết bị."""
import re

_MAU_LOAI_SU_KIEN = re.compile(r"^[A-Za-z0-9_.:-]{1,64}$")


def ma_bo_loc(ma: list[str]) -> list[str]:
    return sorted(set(ma))


def ma_su_kien_hop_le(ma: str) -> bool:
    return _MAU_LOAI_SU_KIEN.fullmatch(ma) is not None


def dong_sse(json_su_kien: str) -> str:
    return f"data: {json_su_kien}\n\n"


def rui_ro_hop_le(rui_ro: str, tap_hop: list[str]) -> bool:
    return rui_ro in tap_hop


def ly_do_qua_dai(ly_do: str) -> bool:
    return len(ly_do) > 500
