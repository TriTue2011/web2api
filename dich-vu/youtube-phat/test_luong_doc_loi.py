"""Test NV153 đợt D1 — lỗ hổng test ở đường rơ-le `ro_le.luong_chiu_loi`.

Đo của điều phối: gây đột biến thay khối ``except Exception`` (lỗi giữa khúc)
trong `ro_le.py` bằng ``return`` (bỏ cuộc im lặng khi `read()` ném lỗi giữa
khúc) → cả 66 test cũ vẫn XANH, vì test cũ chỉ có kiểu «phản hồi ngắn hơn đã
xin», không có kiểu `read()` NÉM `OSError`/`TimeoutError`/`ConnectionResetError`.

Tệp này thêm đúng kiểu đó: nguồn giả làm `read()` NÉM LỖI sau N byte, khẳng
định luồng ra ĐỦ byte + đúng nội dung, nối lại từ ĐÚNG offset, log
`luong_dut_noi_lai`; quá 5 lần → ngắt + log `luong_that_bai`; bên nhận đóng
giữa chừng → KHÔNG nối lại. Mọi test ở đây phải ĐỎ trên đột biến «bỏ cuộc im
lặng» của điều phối.
"""
from __future__ import annotations

import asyncio

import pytest

import ro_le
import streaming

TONG = 1000
DU_LIEU = bytes(i % 251 for i in range(TONG))


class BanDocLoi:
    """Bản thượng nguồn giả: đọc được tới mốc thì `read()` NÉM lỗi đã hẹn.

    `ke` là một trong:
    - None                     → đọc sạch tới hết đoạn.
    - ("sau", moc, exc)        → trả byte tới `moc` rồi lần đọc kế ném `exc`.
    - ("ngay", exc)            → lần đọc đầu tiên ném `exc` ngay.
    """

    def __init__(self, doan: bytes, tu: int, tong: int, ke=None):
        self._doan = doan
        self._vi_tri = 0
        self._ke = ke
        self.headers = {
            "Content-Range": f"bytes {tu}-{tu + len(doan) - 1}/{tong}",
        }
        self.ma_trang_thai = 206
        self.loai_loi_403_410 = False
        self.da_dong = False

    def read(self, n: int) -> bytes:
        ke = self._ke
        if ke is not None and ke[0] == "ngay":
            self._ke = None
            raise ke[1]
        if ke is not None and ke[0] == "sau":
            if self._vi_tri >= ke[1]:
                self._ke = None
                raise ke[2]
            n = min(n, ke[1] - self._vi_tri)
        mieng = self._doan[self._vi_tri:self._vi_tri + n]
        self._vi_tri += len(mieng)
        return mieng

    def close(self) -> None:
        self.da_dong = True


class BoDem:
    """gom các lần mở khúc / giải lại link / ngủ / log để khẳng định."""

    def __init__(self, du_lieu: bytes, cac_ke: list):
        self.du_lieu = du_lieu
        self.cac_ke = list(cac_ke)
        self.lan_mo: list[tuple[int, int]] = []
        self.so_giai_lai = 0
        self.cac_lan_ngu: list[float] = []
        self.nhat_ky: list[tuple[str, dict]] = []

    def mo_khuc(self, tu: int, den: int):
        self.lan_mo.append((tu, den))
        i = len(self.lan_mo) - 1
        ke = self.cac_ke[i] if i < len(self.cac_ke) else None
        return BanDocLoi(self.du_lieu[tu:den + 1], tu, len(self.du_lieu), ke)

    async def giai_lai_link(self) -> None:
        self.so_giai_lai += 1

    async def ngu(self, giay: float) -> None:
        self.cac_lan_ngu.append(giay)

    def ghi_log(self, su_kien: str, **truong) -> None:
        self.nhat_ky.append((su_kien, truong))

    def su_kien(self, ten: str) -> list[dict]:
        return [t for (s, t) in self.nhat_ky if s == ten]


def _doc_tong(headers) -> int | None:
    cr = str(headers.get("Content-Range") or "")
    if "/" not in cr:
        return None
    tong = cr.rsplit("/", 1)[-1].strip()
    return int(tong) if tong.isdigit() else None


def _chay(bo: BoDem):
    """Chạy rơ-le tới hết, trả bytes đã nhận."""
    async def _thu() -> bytes:
        ra = b""
        async for mieng in ro_le.luong_chiu_loi(
            bo.mo_khuc, 0, None,
            giai_lai_link=bo.giai_lai_link, doc_tong=_doc_tong,
            ghi_log=bo.ghi_log, ngu=bo.ngu,
        ):
            ra += mieng
        return ra

    return asyncio.run(_thu())


def test_dia_chi_goc_cong_ngoai_pham_vi_bi_tu_choi():
    # Cổng 81233: urlsplit vẫn cho hostname, chỉ đọc .port mới báo lỗi;
    # không kiểm thì build_signed_stream_url ký cả địa chỉ sai này.
    with pytest.raises(ValueError, match="invalid_public_base_url"):
        streaming.normalize_public_base_url("http://127.0.0.1:81233")
    with pytest.raises(ValueError, match="invalid_public_base_url"):
        streaming.build_signed_stream_url(
            "http://127.0.0.1:81233", "baihat123", "khoa-gia", source="zing"
        )
    assert streaming.normalize_public_base_url("http://127.0.0.1:8080/") == "http://127.0.0.1:8080"


def test_read_nem_connection_reset_giua_khuc_noi_lai_dung_offset():
    bo = BoDem(DU_LIEU, [("sau", 300, ConnectionResetError("đứt giữa khúc"))])
    ra = _chay(bo)
    assert ra == DU_LIEU
    # Nối lại từ ĐÚNG byte đã gửi (300), không từ đầu, không lệch.
    assert [tu for (tu, _den) in bo.lan_mo] == [0, 300]
    dut = bo.su_kien("luong_dut_noi_lai")
    assert len(dut) == 1
    assert dut[0]["loai_loi"] == "ConnectionResetError"
    assert dut[0]["da_gui"] == 300
    assert bo.su_kien("luong_that_bai") == []
    assert bo.cac_lan_ngu == [ro_le.CHO_NOI_LAI[0]]


def test_read_nem_timeout_giua_khuc_noi_lai_dung_offset():
    bo = BoDem(DU_LIEU, [("sau", 512, TimeoutError("đọc quá giờ"))])
    ra = _chay(bo)
    assert ra == DU_LIEU
    assert [tu for (tu, _den) in bo.lan_mo] == [0, 512]
    dut = bo.su_kien("luong_dut_noi_lai")
    assert len(dut) == 1
    assert dut[0]["loai_loi"] == "TimeoutError"
    assert dut[0]["da_gui"] == 512


def test_khuc_noi_lai_nem_ngay_mieng_dau_thi_noi_tiep():
    bo = BoDem(DU_LIEU, [
        ("sau", 100, ConnectionResetError("đứt lần 1")),
        ("ngay", TimeoutError("khúc nối lại ném ngay miếng đầu")),
        None,
    ])
    ra = _chay(bo)
    assert ra == DU_LIEU
    # Lần mở 2 ném ngay ở offset 100 → lần mở 3 vẫn từ 100, không nhảy, không lùi.
    assert [tu for (tu, _den) in bo.lan_mo] == [0, 100, 100]
    dut = bo.su_kien("luong_dut_noi_lai")
    assert [d["loai_loi"] for d in dut] == ["ConnectionResetError", "TimeoutError"]
    assert [d["da_gui"] for d in dut] == [100, 100]
    assert bo.su_kien("luong_that_bai") == []


def test_qua_5_lan_doc_loi_thi_ngat_va_log_that_bai():
    bo = BoDem(DU_LIEU, [("sau", 10, ConnectionResetError("đứt mãi"))] * 8)

    async def _thu():
        ra = b""
        async for mieng in ro_le.luong_chiu_loi(
            bo.mo_khuc, 0, None,
            giai_lai_link=bo.giai_lai_link, doc_tong=_doc_tong,
            ghi_log=bo.ghi_log, ngu=bo.ngu,
        ):
            ra += mieng
        return ra

    with pytest.raises(ro_le.LoiNguonKhongCuuDuoc):
        asyncio.run(_thu())
    # 5 lần mở (1 đầu + 4 nối lại), lần thất bại thứ 5 thì ngắt.
    assert len(bo.lan_mo) == 5
    assert [tu for (tu, _den) in bo.lan_mo] == [0, 10, 20, 30, 40]
    assert len(bo.su_kien("luong_dut_noi_lai")) == 4
    that_bai = bo.su_kien("luong_that_bai")
    assert len(that_bai) == 1
    assert that_bai[0]["lan_thu"] == 5
    assert that_bai[0]["loai_loi"] == "ConnectionResetError"
    # Ngủ backoff đúng 4 lần đầu; lần 5 raise ngay, không ngủ.
    assert bo.cac_lan_ngu == list(ro_le.CHO_NOI_LAI[:4])


def test_ben_nhan_dong_giua_chung_khong_noi_lai():
    bo = BoDem(DU_LIEU, [None])

    async def _thu():
        gen = ro_le.luong_chiu_loi(
            bo.mo_khuc, 0, None,
            giai_lai_link=bo.giai_lai_link, doc_tong=_doc_tong,
            ghi_log=bo.ghi_log, ngu=bo.ngu,
        )
        mieng_dau = await gen.__anext__()
        assert mieng_dau  # đã nhận được dữ liệu thật
        await gen.aclose()  # bên nhận (loa) đóng giữa chừng

    asyncio.run(_thu())
    # Không mở lại khúc nào, không giải lại link, không log đứt/nối lại.
    assert len(bo.lan_mo) == 1
    assert bo.so_giai_lai == 0
    assert bo.su_kien("luong_dut_noi_lai") == []
    assert bo.su_kien("luong_that_bai") == []
    assert bo.cac_lan_ngu == []


# --------------------------------- W2A-SUA-VA-41 vòng soát 09:03: test mới

class BanGia:
    """Bản thượng nguồn giả tùy chỉnh mã/headers/đoạn byte trả về."""

    def __init__(self, doan: bytes, ma: int, headers: dict):
        self._doan = doan
        self._vi_tri = 0
        self.ma_trang_thai = ma
        self.headers = headers
        self.loai_loi_403_410 = False
        self.da_dong = False

    def read(self, n: int) -> bytes:
        mieng = self._doan[self._vi_tri:self._vi_tri + n]
        self._vi_tri += len(mieng)
        return mieng

    def close(self) -> None:
        self.da_dong = True


def _chay_gia(mo_khuc, cuoi, giai_lai_link=None):
    """Chạy rơ-le với mo_khuc giả; trả (bytes, nhật ký sự kiện)."""
    nhat_ky = []

    async def _giai_mac_dinh() -> None:
        return None

    async def _ngu(_giay: float) -> None:
        return None

    async def _thu() -> bytes:
        ra = b""
        async for mieng in ro_le.luong_chiu_loi(
            mo_khuc, 0, cuoi,
            giai_lai_link=giai_lai_link or _giai_mac_dinh,
            doc_tong=_doc_tong,
            ghi_log=lambda s, **t: nhat_ky.append((s, t)),
            ngu=_ngu,
        ):
            ra += mieng
        return ra

    return asyncio.run(_thu()), nhat_ky


def test_200_toan_tep_eof_la_het_tep_khong_mo_khuc_ke():
    lan_mo = []

    def mo_khuc(tu, den):
        lan_mo.append(tu)
        return BanGia(DU_LIEU, 200, {"Content-Length": str(TONG)})

    ra, nhat_ky = _chay_gia(mo_khuc, None)
    assert ra == DU_LIEU
    assert lan_mo == [0]  # không mở lại ở offset cuối tệp
    assert [s for (s, _t) in nhat_ky] == ["luong_hoan_tat"]


def test_206_cong_bo_ngan_hon_xin_khong_tinh_dut():
    # Thượng nguồn giới hạn mỗi phản hồi 300 byte dù rơ-le xin 4 MiB.
    lan_mo = []

    def mo_khuc(tu, den):
        lan_mo.append(tu)
        cuoi = min(tu + 299, TONG - 1)
        return BanGia(DU_LIEU[tu:cuoi + 1], 206,
                      {"Content-Range": f"bytes {tu}-{cuoi}/{TONG}"})

    ra, nhat_ky = _chay_gia(mo_khuc, None)
    assert ra == DU_LIEU
    assert lan_mo == [0, 300, 600, 900]
    assert [s for (s, _t) in nhat_ky] == ["luong_hoan_tat"]


def test_206_khuc_sau_rong_chua_du_cong_bo_thi_noi_lai():
    lan_mo = []

    def mo_khuc(tu, den):
        lan_mo.append(tu)
        if len(lan_mo) == 2:
            # Công bố 300-999 nhưng đọc rỗng ngay: thiếu, không phải EOF.
            return BanGia(b"", 206,
                          {"Content-Range": f"bytes 300-{TONG - 1}/{TONG}"})
        cuoi = min(tu + 299, TONG - 1) if tu == 0 else TONG - 1
        return BanGia(DU_LIEU[tu:cuoi + 1], 206,
                      {"Content-Range": f"bytes {tu}-{cuoi}/{TONG}"})

    ra, nhat_ky = _chay_gia(mo_khuc, None)
    assert ra == DU_LIEU
    assert lan_mo == [0, 300, 300]
    assert [s for (s, _t) in nhat_ky].count("luong_dut_noi_lai") == 1


def test_416_ngoai_le_con_thieu_dich_thi_noi_lai():
    lan_mo = []

    def mo_khuc(tu, den):
        lan_mo.append(tu)
        if len(lan_mo) == 2:
            raise ro_le.LoiMoKhuc("416 giả", ma_trang_thai=416)
        cuoi = 299 if tu == 0 else TONG - 1
        return BanGia(DU_LIEU[tu:cuoi + 1], 206,
                      {"Content-Range": f"bytes {tu}-{cuoi}/{TONG}"})

    ra, nhat_ky = _chay_gia(mo_khuc, TONG - 1)
    assert ra == DU_LIEU
    assert lan_mo == [0, 300, 300]
    assert [s for (s, _t) in nhat_ky].count("luong_dut_noi_lai") == 1


def test_416_ngoai_le_chua_biet_dich_thi_ket_thuc_sach():
    lan_mo = []

    def mo_khuc(tu, den):
        lan_mo.append(tu)
        if tu == 0:
            return BanGia(DU_LIEU, 206, {"Content-Range": "bytes 0-999/*"})
        raise ro_le.LoiMoKhuc("416 giả", ma_trang_thai=416)

    ra, nhat_ky = _chay_gia(mo_khuc, None)
    assert ra == DU_LIEU
    assert lan_mo == [0, TONG]
    assert [s for s, _ in nhat_ky] == ["luong_hoan_tat"]


@pytest.mark.parametrize("ngoai_le", [False, True])
def test_416_chua_biet_tong_khoang_xin_vuot_cuoi_tep_thi_hoan_tat(ngoai_le):
    bo = BoDem(DU_LIEU, [])
    ban_416 = BanGia(b"", 416, {})

    def mo_khuc(tu, den):
        bo.lan_mo.append((tu, den))
        if tu == 0:
            return BanGia(DU_LIEU, 206, {"Content-Range": "bytes 0-999/*"})
        if ngoai_le:
            raise ro_le.LoiMoKhuc("416 giả", ma_trang_thai=416)
        return ban_416

    async def _thu():
        return b"".join([mieng async for mieng in ro_le.luong_chiu_loi(
            mo_khuc, 0, 1499, giai_lai_link=bo.giai_lai_link,
            doc_tong=_doc_tong, ghi_log=bo.ghi_log, ngu=bo.ngu)])

    assert asyncio.run(_thu()) == DU_LIEU
    assert bo.lan_mo == [(0, 1499), (1000, 1499)]
    assert bo.cac_lan_ngu == []
    assert [s for s, _ in bo.nhat_ky] == ["luong_hoan_tat"]
    assert bo.nhat_ky[0][1]["byte"] == TONG
    assert bo.nhat_ky[0][1]["so_lan_noi_lai"] == 0
    if not ngoai_le:
        assert ban_416.da_dong


@pytest.mark.parametrize("ngoai_le", [False, True])
def test_416_cong_bo_tong_nho_hon_khoang_xin_thi_hoan_tat(ngoai_le):
    lan_mo = []
    headers = {"Content-Range": "bytes */1000"}
    ban_416 = BanGia(b"", 416, headers)

    def mo_khuc(tu, den):
        lan_mo.append((tu, den))
        if tu == 0:
            return BanGia(DU_LIEU, 206, {"Content-Range": "bytes 0-999/*"})
        if ngoai_le:
            raise ro_le.LoiMoKhuc("416 giả", ma_trang_thai=416, headers=headers)
        return ban_416

    ra, nhat_ky = _chay_gia(mo_khuc, 1499)
    assert ra == DU_LIEU
    assert lan_mo == [(0, 1499), (1000, 1499)]
    assert [s for s, _ in nhat_ky] == ["luong_hoan_tat"]
    assert nhat_ky[0][1]["byte"] == TONG
    assert nhat_ky[0][1]["so_lan_noi_lai"] == 0
    if not ngoai_le:
        assert ban_416.da_dong


@pytest.mark.parametrize("ngoai_le", [False, True])
def test_416_tong_nho_hon_offset_da_gui_khong_hoan_tat(ngoai_le):
    bo = BoDem(DU_LIEU, [])
    headers = {"Content-Range": "bytes */600"}

    def mo_khuc(tu, den):
        bo.lan_mo.append((tu, den))
        if tu == 0:
            return BanGia(DU_LIEU, 206, {"Content-Range": "bytes 0-999/*"})
        if ngoai_le:
            raise ro_le.LoiMoKhuc("416 giả", ma_trang_thai=416, headers=headers)
        return BanGia(b"", 416, headers)

    bo.mo_khuc = mo_khuc
    with pytest.raises(ro_le.LoiNguonKhongCuuDuoc):
        _chay(bo)
    assert [tu for tu, _ in bo.lan_mo] == [0] + [TONG] * 5
    assert len(bo.su_kien("luong_dut_noi_lai")) == 4
    assert len(bo.su_kien("luong_that_bai")) == 1
    assert bo.su_kien("luong_that_bai")[0]["da_gui"] == TONG
    assert bo.su_kien("luong_hoan_tat") == []


def test_416_phan_hoi_tong_biet_con_thieu_thi_noi_lai_va_dong_ban():
    lan_mo = []
    ban_416 = BanGia(b"", 416, {})

    def mo_khuc(tu, den):
        lan_mo.append(tu)
        if len(lan_mo) == 2:
            return ban_416
        cuoi = 299 if tu == 0 else TONG - 1
        return BanGia(DU_LIEU[tu:cuoi + 1], 206,
                      {"Content-Range": f"bytes {tu}-{cuoi}/{TONG}"})

    ra, nhat_ky = _chay_gia(mo_khuc, None)
    assert ra == DU_LIEU
    assert lan_mo == [0, 300, 300]
    assert ban_416.da_dong
    assert [s for (s, _t) in nhat_ky].count("luong_dut_noi_lai") == 1


@pytest.mark.parametrize("ngoai_le", [False, True])
def test_416_tong_doi_khong_ghi_de_tong_cu(ngoai_le):
    lan_mo = []

    def mo_khuc(tu, den):
        lan_mo.append((tu, den))
        if tu == 0:
            return BanGia(DU_LIEU[:300], 206, {"Content-Range": "bytes 0-299/1000"})
        if len(lan_mo) == 2:
            headers = {"Content-Range": "bytes */300"}
            if ngoai_le:
                raise ro_le.LoiMoKhuc("416 giả", ma_trang_thai=416, headers=headers)
            return BanGia(b"", 416, headers)
        return BanGia(DU_LIEU[300:], 206, {"Content-Range": "bytes 300-999/1000"})

    ra, nhat_ky = _chay_gia(mo_khuc, None)
    assert ra == DU_LIEU
    assert lan_mo[1:] == [(300, 999), (300, 999)]
    assert [s for s, _ in nhat_ky] == ["luong_dut_noi_lai", "luong_hoan_tat"]


def test_giai_lai_link_loi_tam_thoi_thu_lai_chinh_buoc_giai():
    su_kien = []

    def mo_khuc(tu, den):
        su_kien.append("mo")
        if len([s for s in su_kien if s == "mo"]) == 1:
            raise ro_le.LoiMoKhuc("403 giả", ma_trang_thai=403)
        return BanGia(DU_LIEU, 206,
                      {"Content-Range": f"bytes 0-{TONG - 1}/{TONG}"})

    async def giai_lai_link() -> None:
        su_kien.append("giai")
        if len([s for s in su_kien if s == "giai"]) == 1:
            # Callback thật gói lỗi tạm thời thành loại này.
            raise ro_le.LoiNguonKhongCuuDuoc("giải link đứt tạm thời")

    ra, _nhat_ky = _chay_gia(mo_khuc, None, giai_lai_link=giai_lai_link)
    assert ra == DU_LIEU
    # Không mở lại URL cũ khi giải link chưa thành công.
    assert su_kien == ["mo", "giai", "giai", "mo"]


def test_dung_trong_luc_mo_khuc_nhan_403_khong_giai_lai():
    bo = BoDem(DU_LIEU, [])
    da_dung = False

    async def mo_khuc(tu, den):
        nonlocal da_dung
        bo.lan_mo.append((tu, den))
        await asyncio.sleep(0)
        da_dung = True
        raise ro_le.LoiMoKhuc("403 giả", ma_trang_thai=403)

    async def _thu():
        return [mieng async for mieng in ro_le.luong_chiu_loi(
            mo_khuc, 0, None, giai_lai_link=bo.giai_lai_link,
            doc_tong=_doc_tong, ghi_log=bo.ghi_log,
            kiem_dung=lambda: da_dung, ngu=bo.ngu)]

    assert asyncio.run(_thu()) == []
    assert len(bo.lan_mo) == 1
    assert bo.so_giai_lai == 0
    assert bo.cac_lan_ngu == []
    assert bo.nhat_ky == []


def test_dung_trong_luc_doc_206_rong_khong_ngu_hay_mo_lai():
    bo = BoDem(DU_LIEU, [])
    da_dung = False

    class BanDocRong(BanGia):
        async def read(self, n):
            nonlocal da_dung
            await asyncio.sleep(0)
            da_dung = True
            return b""

    def mo_khuc(tu, den):
        bo.lan_mo.append((tu, den))
        if tu == 0:
            return BanGia(DU_LIEU[:300], 206, {"Content-Range": "bytes 0-299/*"})
        return BanDocRong(b"", 206, {"Content-Range": "bytes 300-999/*"})

    async def _thu():
        return [mieng async for mieng in ro_le.luong_chiu_loi(
            mo_khuc, 0, None, giai_lai_link=bo.giai_lai_link,
            doc_tong=_doc_tong, ghi_log=bo.ghi_log,
            kiem_dung=lambda: da_dung, ngu=bo.ngu)]

    assert asyncio.run(_thu()) == [DU_LIEU[:300]]
    assert da_dung
    assert [tu for tu, _ in bo.lan_mo] == [0, 300]
    assert bo.cac_lan_ngu == []
    assert bo.su_kien("luong_hoan_tat") == []


def test_giai_lai_link_token_het_han_thi_ngat_ngay():
    su_kien = []

    def mo_khuc(tu, den):
        su_kien.append("mo")
        raise ro_le.LoiMoKhuc("403 giả", ma_trang_thai=403)

    def giai_lai_link():
        su_kien.append("giai")
        raise ro_le.LoiTokenHetHan("token giả hết hạn")

    with pytest.raises(ro_le.LoiTokenHetHan):
        _chay_gia(mo_khuc, None, giai_lai_link=giai_lai_link)
    assert su_kien == ["mo", "giai"]


def test_giai_lai_link_timeout_dung_chung_ngan_sach():
    bo = BoDem(DU_LIEU, [])

    def mo_khuc(tu, den):
        bo.lan_mo.append((tu, den))
        raise ro_le.LoiMoKhuc("403 giả", ma_trang_thai=403)

    def giai_lai_link():
        bo.so_giai_lai += 1
        raise TimeoutError("quá giờ")

    async def _thu():
        async for _ in ro_le.luong_chiu_loi(
            mo_khuc, 0, None, giai_lai_link=giai_lai_link,
            doc_tong=_doc_tong, ghi_log=bo.ghi_log, ngu=bo.ngu,
        ):
            pytest.fail("Không được phát tiếp khi chưa giải được link")

    with pytest.raises(ro_le.LoiNguonKhongCuuDuoc):
        asyncio.run(_thu())
    assert len(bo.lan_mo) == 1
    assert bo.so_giai_lai == 4
    assert bo.cac_lan_ngu == list(ro_le.CHO_NOI_LAI[:4])
    assert len(bo.su_kien("luong_that_bai")) == 1
    assert bo.su_kien("luong_hoan_tat") == []


def test_playlist_cat_phat_hien_tu_entries_tho_truoc_khi_loc(monkeypatch):
    import json
    from types import SimpleNamespace

    import search

    payloads = [
        # 3 entries thô, một mục id sai sẽ bị lọc: vẫn là playlist bị cắt.
        {"title": "PL", "entries": [
            {"id": "AAAAAAAAAAA", "title": "a"},
            {"id": "x", "title": "hỏng"},
            {"id": "BBBBBBBBBBB", "title": "b"},
        ]},
        {"title": "PL", "entries": [
            {"id": "AAAAAAAAAAA", "title": "a"},
            {"id": "BBBBBBBBBBB", "title": "b"},
        ]},
    ]

    def _run_gia(*_args, **_kwargs):
        return SimpleNamespace(returncode=0,
                               stdout=json.dumps(payloads.pop(0)))

    monkeypatch.setattr(search.subprocess, "run", _run_gia)
    link = "https://www.youtube.com/playlist?list=PL0123456789"
    with pytest.raises(search.SearchUnavailableError,
                       match="playlist_too_large"):
        search.fetch_youtube_playlist(link, limit=2)
    ten, cac_bai = search.fetch_youtube_playlist(link, limit=2)
    assert ten == "PL"
    assert [bai["id"] for bai in cac_bai] == ["AAAAAAAAAAA", "BBBBBBBBBBB"]


def test_nhap_playlist_qua_500_muc_bao_ro_ma_loi(ung_dung, monkeypatch):
    import json
    from types import SimpleNamespace

    from fastapi.testclient import TestClient

    import search
    from conftest import tieu_de_xac_thuc

    app, token, _ = ung_dung
    cac_muc = [{"id": f"gia{i:08d}"} for i in range(501)]
    cac_muc[0] = {"id": "x"}
    cac_moc = []

    def _run_gia(lenh, **_kwargs):
        moc = int(lenh[lenh.index("--playlist-end") + 1])
        cac_moc.append(moc)
        return SimpleNamespace(
            returncode=0,
            stdout=json.dumps({"title": "PL", "entries": cac_muc[:moc]}))

    monkeypatch.setattr(search.subprocess, "run", _run_gia)
    h = tieu_de_xac_thuc(token)
    duong = "/api/integration/playlists"
    with TestClient(app) as c:
        truoc = c.get(duong, headers=h).json()["playlists"]
        resp = c.post(duong, headers=h, json={
            "action": "import",
            "text": "https://www.youtube.com/playlist?list=PL0123456789",
        })
        assert cac_moc == [501]
        assert resp.status_code == 400
        assert resp.json() == {"success": False, "error": "playlist_too_large"}
        assert c.get(duong, headers=h).json()["playlists"] == truoc


# --------------------------------- W2A-SUA-VA-41 vòng soát 11:38: test mới

def test_200_ngan_hon_tong_da_biet_khong_hoan_tat_giu_khoang_cuoi():
    # Khúc 206 đầu công bố tổng TONG nhưng đứt trước khi gửi byte nào;
    # mở lại ở offset 0 nguồn trả 200 chỉ 600 byte. Client chỉ xin tới
    # 799 nên đích là 799 (không đòi đủ TONG), nhưng 600 < 799 vẫn là
    # đọc thiếu: phải nối lại từ 600, không ghi hoàn tất ở 600.
    lan_mo = []

    def mo_khuc(tu, den):
        lan_mo.append((tu, den))
        if len(lan_mo) == 1:
            return BanDocLoi(DU_LIEU, 0, TONG,
                             ke=("ngay", ConnectionResetError("đứt ngay")))
        if len(lan_mo) == 2:
            return BanGia(DU_LIEU[:600], 200, {"Content-Length": "600"})
        return BanGia(DU_LIEU[600:800], 206,
                      {"Content-Range": f"bytes 600-799/{TONG}"})

    ra, nhat_ky = _chay_gia(mo_khuc, 799)
    assert ra == DU_LIEU[:800]
    assert lan_mo == [(0, 799), (0, 799), (600, 799)]
    su_kien = [s for (s, _t) in nhat_ky]
    assert su_kien.count("luong_dut_noi_lai") == 2
    assert su_kien[-1] == "luong_hoan_tat"
    assert "luong_that_bai" not in su_kien


def test_206_rong_dung_offset_tong_chua_biet_ket_thuc_sach():
    # Chưa biết tổng ("/*"), đã gửi hết dữ liệu, nguồn báo hết bằng
    # khúc 206 phạm vi rỗng đúng offset: kết thúc sạch, không tính
    # đọc thiếu. Rỗng ngay từ đầu (chưa gửi byte nào) vẫn bất thường.
    lan_mo = []

    def mo_khuc(tu, den):
        lan_mo.append(tu)
        if len(lan_mo) == 1:
            return BanGia(DU_LIEU, 206,
                          {"Content-Range": f"bytes 0-{TONG - 1}/*"})
        return BanGia(b"", 206,
                      {"Content-Range": f"bytes {TONG}-{TONG - 1}/*"})

    ra, nhat_ky = _chay_gia(mo_khuc, None)
    assert ra == DU_LIEU
    assert lan_mo == [0, TONG]
    assert [s for (s, _t) in nhat_ky] == ["luong_hoan_tat"]

    lan_mo_dau = []

    def mo_khuc_rong_dau(tu, den):
        lan_mo_dau.append(tu)
        if len(lan_mo_dau) == 1:
            return BanGia(b"", 206, {"Content-Range": "bytes 0--1/*"})
        return BanGia(DU_LIEU, 206,
                      {"Content-Range": f"bytes 0-{TONG - 1}/{TONG}"})

    ra, nhat_ky = _chay_gia(mo_khuc_rong_dau, None)
    assert ra == DU_LIEU
    assert lan_mo_dau == [0, 0]
    assert [s for (s, _t) in nhat_ky].count("luong_dut_noi_lai") == 1


def test_206_rong_hai_lan_roi_co_du_lieu_thi_khong_cat_som():
    lan_mo = []

    def mo_khuc(tu, den):
        lan_mo.append(tu)
        if tu == 0:
            return BanGia(DU_LIEU[:700], 206, {"Content-Range": "bytes 0-699/*"})
        if len(lan_mo) <= 3:
            return BanGia(b"", 206, {"Content-Range": "bytes 700-999/*"})
        return BanGia(DU_LIEU[tu:], 206, {"Content-Range": "bytes 700-999/1000"})

    ra, nhat_ky = _chay_gia(mo_khuc, None)
    assert ra == DU_LIEU
    assert lan_mo == [0, 700, 700, 700]
    # Lần rỗng đầu chỉ là hỏi lại cho chắc, lần sau mới tính là đứt.
    assert [s for s, _ in nhat_ky] == ["luong_dut_noi_lai", "luong_hoan_tat"]


def test_bon_loi_roi_206_rong_mai_thi_het_luot():
    bo = BoDem(DU_LIEU, [])

    def mo_khuc(tu, den):
        bo.lan_mo.append((tu, den))
        if len(bo.lan_mo) <= 4:
            raise TimeoutError("quá giờ")
        if tu == 0:
            return BanGia(DU_LIEU, 206, {"Content-Range": "bytes 0-999/*"})
        return BanGia(b"", 206, {"Content-Range": "bytes 1000-1299/*"})

    bo.mo_khuc = mo_khuc
    with pytest.raises(ro_le.LoiNguonKhongCuuDuoc):
        _chay(bo)
    assert [tu for tu, _ in bo.lan_mo] == [0] * 5 + [TONG] * 2
    assert bo.cac_lan_ngu == [*ro_le.CHO_NOI_LAI[:4], ro_le.CHO_NOI_LAI[0]]
    assert len(bo.su_kien("luong_that_bai")) == 1
    assert bo.su_kien("luong_that_bai")[0]["lan_thu"] == 5
    assert bo.su_kien("luong_hoan_tat") == []


def test_bon_loi_roi_416_khop_offset_thi_hoan_tat():
    lan_mo = []

    def mo_khuc(tu, den):
        lan_mo.append(tu)
        if len(lan_mo) <= 4:
            raise TimeoutError("quá giờ")
        if tu == 0:
            return BanGia(DU_LIEU, 206, {"Content-Range": "bytes 0-999/*"})
        return BanGia(b"", 416, {"Content-Range": "bytes */1000"})

    ra, nhat_ky = _chay_gia(mo_khuc, None)
    assert ra == DU_LIEU
    assert lan_mo == [0] * 5 + [TONG]
    assert [s for s, _ in nhat_ky] == ["luong_dut_noi_lai"] * 4 + ["luong_hoan_tat"]
    assert nhat_ky[-1][1]["so_lan_noi_lai"] == 4


def test_bon_loi_roi_206_rong_roi_416_thi_hoan_tat():
    lan_mo = []

    def mo_khuc(tu, den):
        lan_mo.append(tu)
        if len(lan_mo) <= 4:
            raise TimeoutError("quá giờ")
        if tu == 0:
            return BanGia(DU_LIEU, 206, {"Content-Range": "bytes 0-999/*"})
        if len(lan_mo) == 6:
            return BanGia(b"", 206, {"Content-Range": "bytes 1000-1299/*"})
        return BanGia(b"", 416, {"Content-Range": "bytes */1000"})

    ra, nhat_ky = _chay_gia(mo_khuc, None)
    assert ra == DU_LIEU
    assert lan_mo == [0] * 5 + [TONG] * 2
    assert [s for s, _ in nhat_ky] == ["luong_dut_noi_lai"] * 4 + ["luong_hoan_tat"]


def test_206_rong_mot_lan_roi_co_du_lieu_thi_khong_cat_som():
    lan_mo = []

    def mo_khuc(tu, den):
        lan_mo.append(tu)
        if tu == 0:
            return BanGia(DU_LIEU[:300], 206, {"Content-Range": "bytes 0-299/*"})
        if len(lan_mo) == 2:
            return BanGia(b"", 206, {"Content-Range": f"bytes 300-{TONG - 1}/*"})
        return BanGia(DU_LIEU[tu:], 206, {"Content-Range": f"bytes {tu}-{TONG - 1}/{TONG}"})

    ra, _ = _chay_gia(mo_khuc, None)
    assert ra == DU_LIEU
    assert lan_mo == [0, 300, 300]
