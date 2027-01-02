"""Phát tiếng dài ra loa camera: ffmpeg hỏng giữa chừng, luồng gửi kẹt, mở luồng thất bại."""
import subprocess
import sys
import threading
import time

import pytest

import kenh


class KenhGia:
    tan_so = 8000

    def __init__(self):
        self.da_dong = False
        self.ghi_sau_dong = False
        self.ket = None

    def phat_pcm(self, b):
        if self.ket is not None:
            self.ket.wait(20)
        self.ghi_sau_dong |= self.da_dong

    def dong(self):
        self.da_dong = True


@pytest.fixture
def camera(monkeypatch):
    k = KenhGia()
    monkeypatch.setattr(kenh, "_lay_cho_phat", lambda ten: (ten, {}))
    monkeypatch.setattr(kenh, "dia_chi", lambda cam: ("may-gia", "", ""))
    monkeypatch.setattr(kenh, "mo_kenh", lambda *a: k)
    monkeypatch.setattr(kenh, "_khoa", {})
    return k


def _bo_doi(monkeypatch, ma_nguon):
    monkeypatch.setattr(kenh, "lenh_doi_luong", lambda *a: [sys.executable, "-c", ma_nguon])


def _khoa_da_nha():
    k = kenh._khoa["may-gia"]
    assert k.acquire(timeout=1), "khoá camera chưa nhả"
    k.release()


def test_bo_doi_thoat_loi_sau_khi_ra_mot_phan_tieng_thi_bao_hong(camera, monkeypatch):
    _bo_doi(monkeypatch, "import sys; sys.stdout.buffer.write(bytes(1280)); sys.stdout.flush(); sys.stdin.read(); sys.exit(1)")
    p = kenh.PhatLuong("cam", 8000)
    with pytest.raises(kenh.LoiLoa, match="giữa chừng"):
        p.xong(5)
    assert camera.da_dong
    _khoa_da_nha()


def test_bo_doi_xong_binh_thuong(camera, monkeypatch):
    _bo_doi(monkeypatch, "import sys; d = sys.stdin.buffer.read(); sys.stdout.buffer.write(d)")
    p = kenh.PhatLuong("cam", 8000)
    p.them(bytes(16000))
    assert p.xong(5) == pytest.approx(1.0)
    _khoa_da_nha()


def test_luong_gui_ket_thi_khong_doi_ffmpeg_va_dung_luong_roi_moi_dong_kenh(camera, monkeypatch):
    camera.ket = threading.Event()
    _bo_doi(monkeypatch, "import sys, time; sys.stdout.buffer.write(bytes(640)); sys.stdout.flush(); time.sleep(60)")
    p = kenh.PhatLuong("cam", 8000)
    threading.Timer(1.0, camera.ket.set).start()
    t = time.monotonic()
    with pytest.raises(kenh.LoiLoa, match="chưa gửi hết"):
        p.xong(0.3)
    assert time.monotonic() - t < 4, "không được ngồi chờ ffmpeg đang kẹt"
    assert not p._luong.is_alive() and not camera.ghi_sau_dong
    _khoa_da_nha()


def test_khong_mo_duoc_luong_thi_dung_ffmpeg_va_nha_khoa(camera, monkeypatch):
    con = []
    that = subprocess.Popen
    monkeypatch.setattr(kenh.subprocess, "Popen", lambda *a, **k: con.append(that(*a, **k)) or con[-1])
    _bo_doi(monkeypatch, "import time; time.sleep(60)")

    class LuongHong:
        def __init__(self, *a, **k):
            pass

        def is_alive(self):
            return False

        def start(self):
            raise RuntimeError("hết luồng")

    monkeypatch.setattr(kenh.threading, "Thread", LuongHong)
    with pytest.raises(RuntimeError):
        kenh.PhatLuong("cam", 8000)
    assert con[0].poll() is not None and camera.da_dong
    _khoa_da_nha()


def test_hik_gui_ket_thi_dung_tro_giup_truoc_khong_gui_lenh_dong(monkeypatch):
    nha = threading.Event()
    viec = []

    class TroGiup:
        loi_dong = ""

        def close(self):
            viec.append("dừng")
            nha.set()

        def dong_kenh(self, cho):
            viec.append("đóng kênh")
            return True

    tg = TroGiup()
    k = object.__new__(kenh.KenhHik)
    k.ip, k.tg, k._loi, k._t_dau, k._da_ghi = "may-gia", tg, None, None, 0.0
    k._ff = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(60)"], stdin=subprocess.PIPE)
    k._luong = threading.Thread(target=nha.wait, args=(20,), daemon=True)
    k._luong.start()
    monkeypatch.setattr(kenh, "TOI_DA_GIAY", 0.2)
    monkeypatch.setitem(kenh._hik, "may-gia", tg)
    with pytest.raises(kenh.LoiLoa):
        k.dong()
    assert viec[0] == "dừng" and "đóng kênh" not in viec
    assert "may-gia" not in kenh._hik and not k._luong.is_alive()


def test_hik_ngung_doc_lam_day_ong_thi_xong_van_nha_khoa(monkeypatch):
    that = subprocess.Popen
    tg = object.__new__(kenh._TroGiupHik)
    tg.p = that([sys.executable, "-c", "import time; time.sleep(60)"],
                stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    tg._du = b""
    tg._khoa_gui = threading.Lock()
    tg.loi_dong = ""
    tg.ma, tg.tan_so = "G711U", 8000
    tg.mo_kenh = lambda: None
    ma_hoa = []

    def mo_tien_trinh(args, **kwargs):
        if args[0] == "ffmpeg":
            ma_hoa.append(that(
                [sys.executable, "-c",
                 "import sys\nwhile True:\n    sys.stdout.buffer.write(bytes(4096)); sys.stdout.buffer.flush()"],
                stdin=subprocess.PIPE, stdout=subprocess.PIPE))
            return ma_hoa[-1]
        return that(args, **kwargs)

    monkeypatch.setattr(kenh.subprocess, "Popen", mo_tien_trinh)
    monkeypatch.setattr(kenh, "_lay_cho_phat", lambda ten: (ten, {}))
    monkeypatch.setattr(kenh, "dia_chi", lambda cam: ("may-gia", "", ""))
    monkeypatch.setattr(kenh, "_khoa", {})
    k = kenh.KenhHik("may-gia", tg)
    monkeypatch.setattr(kenh, "mo_kenh", lambda *a: k)
    monkeypatch.setitem(kenh._hik, "may-gia", tg)
    _bo_doi(monkeypatch,
            "import sys\nwhile True:\n    sys.stdout.buffer.write(bytes(640)); sys.stdout.buffer.flush()")
    p = None
    try:
        het = time.monotonic() + 5
        while not tg._khoa_gui.locked() and time.monotonic() < het:
            time.sleep(0.01)
        assert tg._khoa_gui.locked(), "luồng chuyển chưa ghi vào trợ giúp"
        p = kenh.PhatLuong("cam", 8000)
        het = time.monotonic() + 5
        while not k._khoa_ghi.locked() and time.monotonic() < het:
            time.sleep(0.01)
        assert k._khoa_ghi.locked(), "luồng rút chưa ghi vào bộ mã hoá"
        time.sleep(0.2)
        t = time.monotonic()
        with pytest.raises(kenh.LoiLoa, match="chưa gửi hết"):
            p.xong(0.3)
        assert time.monotonic() - t < 10, "đóng kênh không được treo ở ống đầy"
        assert not p._luong.is_alive() and not k._luong.is_alive()
        assert tg.p.poll() is not None and ma_hoa[0].poll() is not None
        assert "may-gia" not in kenh._hik
        _khoa_da_nha()
    finally:
        if p is not None and p._ff.poll() is None:
            p._ff.kill()
        for tien_trinh in [tg.p, *ma_hoa]:
            if tien_trinh.poll() is None:
                tien_trinh.kill()


@pytest.mark.parametrize("hong_37777", [True, False])
def test_chi_nho_lui_cong_khi_37777_mo_duoc(monkeypatch, hong_37777):
    class Kenh:
        def __init__(self, *a):
            pass

        def __enter__(self):
            return self

    class Hong(Kenh):
        def __enter__(self):
            raise kenh.LoiLoa("mạng chập chờn")

    monkeypatch.setattr(kenh, "_lui_37777", {})
    monkeypatch.setattr(kenh, "KenhNoi8086", Hong)
    monkeypatch.setattr(kenh, "KenhNoi", Hong if hong_37777 else Kenh)
    if hong_37777:
        with pytest.raises(kenh.LoiLoa):
            kenh.mo_kenh("may-gia", "", "")
    else:
        assert isinstance(kenh.mo_kenh("may-gia", "", ""), Kenh)
    assert ("may-gia" in kenh._lui_37777) is not hong_37777
