"""Các hàm thuần không I/O của tầng chuyển tiếp, điều phối và phân loại mã phản hồi."""
import re
import urllib.parse

from app import kho as _kho

MAU_CONTENT_TYPE = re.compile(r"^[a-zA-Z0-9!#$&^_.+-]+/[a-zA-Z0-9!#$&^_.+-]+$")


def _che(gia_tri) -> str:
    """Uỷ quyền che khoá sang `app.kho.che`."""
    return _kho.che(gia_tri)


def ds_khoa(gia_tri) -> list[str]:
    """Danh sách khoá từ list hoặc chuỗi (xuống dòng/dấu phẩy/khoảng trắng), bỏ trùng giữ thứ tự."""
    if isinstance(gia_tri, str):
        gia_tri = gia_tri.replace(",", " ").split()
    if not isinstance(gia_tri, list):
        return []
    ra: list[str] = []
    for k in gia_tri:
        k = str(k).strip()
        if k and k not in ra:
            ra.append(k)
    return ra


def lam_sach_content_type(ct: str) -> str:
    """Chỉ nhận dạng type/subtype hợp lệ, không thì application/octet-stream."""
    s = str(ct or "").strip()
    if MAU_CONTENT_TYPE.match(s):
        return s
    return "application/octet-stream"


def lam_sach_ten_tep(ten: str, mac_dinh: str = "tep") -> str:
    """Làm sạch tên tệp do khách khai: không làm đường dẫn, bỏ ký tự điều khiển, bỏ ../."""
    s = str(ten or "")
    try:
        s = urllib.parse.unquote(s)
    except Exception:
        pass
    s = re.sub(r"[\x00-\x1f\x7f]", "", s)
    s = s.replace("\\", "/").split("/")[-1].strip()
    while s.startswith("."):
        s = s.lstrip(".")
    s = s.strip()
    return s or mac_dinh


def phan_loai_loi_mac_dinh(ma: int) -> str:
    """Phân loại lỗi mặc định theo mã trạng thái HTTP chuẩn khi không tự phân loại."""
    if ma == 429:
        return "het_han_muc"
    if ma in (401, 403):
        return "khoa_hong"
    if 500 <= ma < 600:
        return "may_chu_loi"
    return "khong_ro"


def phan_loai(ma: int) -> str:
    """Phân loại mã HTTP của một bước theo mã trạng thái (không dò chữ)."""
    if 200 <= ma < 300:
        return "thanh_cong"
    if ma == 400:
        return "phan_xu"
    if ma in (404, 413, 501):
        return "bo_qua"
    loai = phan_loai_loi_mac_dinh(ma)
    return loai if loai in ("het_han_muc", "khoa_hong", "may_chu_loi") else "yeu_cau_sai"


def cat_duong(duong: list[str], noi_duong: str = " > ", tran: int = 2048) -> str:
    """Nối các chặng «<model>:<mã>:<lý do>» thành tiêu đề; quá `tran` thì giữ các chặng mới nhất."""
    ra = noi_duong.join(duong)
    if len(ra) <= tran:
        return ra
    giu: list[str] = []
    do_dai = 0
    for chang in reversed(duong):
        them = len(chang) + (len(noi_duong) if giu else 0)
        if do_dai + them > tran:
            break
        giu.append(chang)
        do_dai += them
    return noi_duong.join(reversed(giu))


def che_khoa(van_ban: str, chuoi_nhay_cam: list[str]) -> str:
    """Thay tuần tự từng chuỗi nhạy cảm trong `van_ban` bằng dạng che tương ứng."""
    for chuoi in chuoi_nhay_cam:
        van_ban = van_ban.replace(chuoi, _che(chuoi))
    return van_ban


def nhan_khoa(khoa: str) -> str:
    """Nhãn hiển thị đã che của khoá, hoặc «(không khoá)» nếu rỗng."""
    return _che(khoa) if khoa else "(không khoá)"


def doc_retry_after_so(gia_tri: str | None, mac_dinh: float = 60.0, tran: float = 600.0, da_strip: bool | None = None) -> float | None:
    """Đọc Retry-After dạng số giây kẹp trong [1, tran]; trả None nếu không phải số."""
    if da_strip:
        s = gia_tri
    else:
        if not gia_tri:
            return mac_dinh
        s = gia_tri.strip()
    try:
        giay = float(s)
    except ValueError:
        return None
    if giay != giay:
        return mac_dinh
    return min(max(giay, 1.0), tran)
