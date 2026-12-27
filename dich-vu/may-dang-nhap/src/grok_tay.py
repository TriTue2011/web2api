# NGUỒN: web2api (mã nội bộ, không thuộc nguồn c2a)
"""Mở Firefox cho người dùng đăng nhập và chỉ đọc cookie của hồ sơ riêng."""

import json
import os
import re
import shutil
import signal
import sqlite3
import subprocess
import tempfile
import threading
import time
from contextlib import closing
from dataclasses import dataclass, field
from pathlib import Path
from urllib.parse import unquote


class LoiGrokTay(Exception):
    def __init__(self, ma):
        super().__init__(ma)
        self.ma = ma


def _ma_nguoi(cookie):
    """grok.com không còn đặt cookie x-userid; mã người đã đăng nhập nằm trong cookie đo lường của chính trang đó."""
    for ten, gia_tri in cookie.items():
        if ten.startswith("mp_") and ten.endswith("_mixpanel"):
            try:
                ma = json.loads(unquote(gia_tri)).get("$user_id")
            except (ValueError, AttributeError):
                continue
            if isinstance(ma, str) and re.fullmatch(r"[0-9A-Za-z-]{1,64}", ma):
                return ma
    return None


class _DocLai(sqlite3.OperationalError):
    pass


@dataclass
class _Luot:
    tien_trinh: subprocess.Popen
    co_san: bool
    cho_phep: bool = False
    ket_qua: tuple = ("cho_nguoi", None)
    da_tat: bool = False
    dung: threading.Event = field(default_factory=threading.Event)
    nhan: threading.Event = field(default_factory=threading.Event)
    thuc: threading.Event = field(default_factory=threading.Event)
    luong: threading.Thread = field(init=False)


class GrokTay:
    def __init__(
        self, goc, *, firefox=None, display=None, dong_ho=time.monotonic,
        mo_tien_trinh=subprocess.Popen, goc_tam=None, nhip=3, cho_ghi=5,
        cho_tat=5, dong_ho_lich=time.time,
    ):
        self._goc = Path(goc).resolve()
        self._firefox = firefox
        self._display = display
        self._dong_ho = dong_ho
        self._dong_ho_lich = dong_ho_lich
        self._mo_tien_trinh = mo_tien_trinh
        self._goc_tam = goc_tam
        self._nhip = nhip
        self._cho_ghi = cho_ghi
        self._cho_tat = cho_tat
        self._khoa = threading.Lock()
        self._luot = {}
        self._cua_so = None
        self._dang_dong = False

    def _duong(self, ho_so):
        if not isinstance(ho_so, str) or not re.fullmatch(r"[a-z0-9_-]{1,80}", ho_so):
            raise LoiGrokTay("ten_khong_hop_le")
        duong = self._goc / ho_so
        try:
            if duong.resolve() != duong or duong.is_symlink():
                raise LoiGrokTay("ten_khong_hop_le")
        except (OSError, RuntimeError):
            raise LoiGrokTay("loi_ho_so") from None
        return duong

    def _doc(self, duong, *, chi_goc=False):
        nguon = duong / "cookies.sqlite"
        wal = nguon.with_name(nguon.name + "-wal")

        def dau_vet(tep):
            try:
                st = tep.stat()
            except FileNotFoundError:
                return None
            return st.st_dev, st.st_ino, st.st_size, st.st_mtime_ns, st.st_ctime_ns

        for _ in range(3):
            truoc = dau_vet(nguon), dau_vet(wal)
            if truoc[0] is None:
                return {}
            with tempfile.TemporaryDirectory(dir=self._goc_tam) as tam:
                thu_muc = Path(tam)
                ban = thu_muc / nguon.name
                try:
                    shutil.copyfile(nguon, ban)
                    if truoc[1] is not None:
                        shutil.copyfile(wal, thu_muc / wal.name)
                except FileNotFoundError:
                    continue
                # Bỏ bản chép nếu Firefox ghi hoặc gộp WAL trong lúc chép.
                if truoc != (dau_vet(nguon), dau_vet(wal)):
                    continue
                # Chỉ mở bản chép; SQLite tự tạo lại tệp nhớ chung cho WAL.
                with closing(sqlite3.connect(ban)) as csdl:
                    if csdl.execute(
                        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'moz_cookies'"
                    ).fetchone() is None:
                        return {}
                    gio = self._dong_ho_lich()
                    # Mốc này phân biệt hạn theo giây và mili giây của Firefox.
                    loc_duong = "AND path = '/' " if chi_goc else ""
                    hang = csdl.execute(
                        "SELECT name, value FROM moz_cookies "
                        "WHERE host IN ('grok.com', '.grok.com') "
                        "AND originAttributes = '' "  # bỏ cookie của khung nhúng trong trang khác
                        "AND (CASE WHEN expiry >= 100000000000 THEN expiry > ? "
                        "ELSE expiry > ? END) "
                        + loc_duong + "ORDER BY length(path) DESC, host, id",
                        (int(gio * 1000), int(gio)),
                    )
                    cookie = {}
                    for ten, gia_tri in hang:
                        if not ten.startswith(("cf_", "__cf")):
                            cookie[ten] = gia_tri
                    if not cookie.get("x-userid") and (ma := _ma_nguoi(cookie)):
                        cookie["x-userid"] = ma
                    return cookie
        raise _DocLai()

    @staticmethod
    def _trang_thai(luot):
        state, ma = luot.ket_qua
        return {"state": state, "ma": ma}

    def mo(self, ho_so, lam_moi=False, trang_cho_phep=""):
        """``trang_cho_phep``: mở trang đó cho người dùng đồng ý thay vì chờ phiên grok.com. Cửa sổ giữ tới khi bên gọi huỷ,
        người dùng đóng hoặc hết giờ, vì chỉ bên gọi biết nhà cung cấp đã nhận hay chưa."""
        with self._khoa:
            if self._dang_dong:
                raise LoiGrokTay("dang_dong")
            duong = self._duong(ho_so)
            if self._cua_so is not None:
                ten, cu = self._cua_so
                if not cu.da_tat:
                    if ten == ho_so and not trang_cho_phep and not cu.cho_phep:
                        return self._trang_thai(cu)
                    raise LoiGrokTay("dang_ban")

            firefox = self._firefox or os.environ.get("CAPTCHA_SOLVER_FIREFOX")
            if not firefox:
                firefox = shutil.which("/ff/firefox") or "firefox"
            try:
                duong.mkdir(mode=0o700, parents=True, exist_ok=True)
                duong.chmod(0o700)
                sso_cu = self._doc(duong, chi_goc=True).get("sso")
            except (OSError, sqlite3.Error, ValueError):
                raise LoiGrokTay("loi_ho_so") from None

            moi_truong = os.environ.copy()
            if self._display is not None:
                moi_truong["DISPLAY"] = self._display
            try:
                tien_trinh = self._mo_tien_trinh(
                    [firefox, "--no-remote", "--new-instance", "--profile", str(duong),
                     trang_cho_phep or "https://grok.com/"],
                    env=moi_truong, start_new_session=True, stdin=subprocess.DEVNULL,
                    stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                )
            except FileNotFoundError:
                raise LoiGrokTay("thieu_firefox") from None
            except OSError:
                raise LoiGrokTay("loi_mo_firefox") from None

            luot = _Luot(tien_trinh, bool(sso_cu) and not trang_cho_phep, bool(trang_cho_phep))
            bat_dau = self._dong_ho()
            han = bat_dau + (90 if lam_moi else 20 * 60)
            luot.luong = threading.Thread(
                target=self._canh, args=(duong, luot, sso_cu, bat_dau, han), daemon=True,
            )
            self._luot[ho_so] = luot
            self._cua_so = (ho_so, luot)
            try:
                luot.luong.start()
            except RuntimeError:
                self._ket_thuc(luot, ("loi", "loi_luong"))
            return self._trang_thai(luot)

    def _canh(self, duong, luot, sso_cu, bat_dau, han):
        lan_doc = bat_dau + self._nhip
        sso_dang_cho = None
        on_dinh = None
        ket_qua = ("loi", "loi_doc_cookie")
        try:
            while True:
                luot.thuc.clear()
                gio = self._dong_ho()
                if luot.dung.is_set():
                    ket_qua = ("da_dong", None)
                    break
                if luot.tien_trinh.poll() is not None:
                    if luot.cho_phep:
                        ket_qua = ("da_dong", None)
                        break
                    # Người dùng hay tự đóng cửa sổ ngay khi vào được trang: đọc nốt lần cuối.
                    sso = self._doc(duong, chi_goc=True).get("sso")
                    ket_qua = ("xong" if sso and sso != sso_cu else "da_dong", None)
                    break
                if on_dinh is None and gio >= han:
                    ket_qua = ("het_gio", None)
                    break
                if luot.cho_phep:
                    lan_doc = gio + self._nhip
                elif luot.nhan.is_set() or gio >= lan_doc:
                    try:
                        sso = self._doc(duong, chi_goc=True).get("sso")
                    except _DocLai:
                        gio = self._dong_ho()
                        if gio >= han and (on_dinh is None or gio >= on_dinh):
                            ket_qua = ("het_gio", None)
                            break
                        lan_doc = gio + self._nhip
                        if on_dinh is not None and gio < on_dinh:
                            lan_doc = min(lan_doc, on_dinh)
                        moc = min(lan_doc, han) if on_dinh is None else lan_doc
                        luot.thuc.wait(max(0, moc - self._dong_ho()))
                        continue
                    gio = self._dong_ho()
                    if luot.dung.is_set() or luot.tien_trinh.poll() is not None:
                        continue
                    if on_dinh is not None and sso == sso_dang_cho:
                        if gio >= on_dinh:
                            ket_qua = ("xong", None)
                            break
                    elif gio >= han:
                        ket_qua = ("het_gio", None)
                        break
                    elif sso and sso != sso_cu:
                        sso_dang_cho = sso
                        on_dinh = gio + self._cho_ghi
                    else:
                        on_dinh = None
                        sso_dang_cho = None
                        if sso and luot.nhan.is_set():
                            ket_qua = ("xong", None)
                            break
                    lan_doc = gio + self._nhip
                    if on_dinh is not None:
                        lan_doc = min(lan_doc, on_dinh)
                moc = min(lan_doc, han) if on_dinh is None else lan_doc
                luot.thuc.wait(max(0, moc - self._dong_ho()))
        except (OSError, sqlite3.Error, ValueError):
            pass
        finally:
            self._ket_thuc(luot, ket_qua)

    def _tat(self, tien_trinh):
        try:
            os.killpg(tien_trinh.pid, signal.SIGTERM)
        except ProcessLookupError:
            pass
        # Dùng thời gian thật để thu tiến trình, kể cả khi đồng hồ lượt đứng.
        han = time.monotonic() + self._cho_tat
        while True:
            tien_trinh.poll()
            try:
                os.killpg(tien_trinh.pid, 0)
            except ProcessLookupError:
                break
            con = han - time.monotonic()
            if con <= 0:
                try:
                    os.killpg(tien_trinh.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                break
            time.sleep(min(0.05, con))
        tien_trinh.wait(timeout=5)

    def _ket_thuc(self, luot, ket_qua):
        try:
            self._tat(luot.tien_trinh)
        except (OSError, subprocess.TimeoutExpired):
            luot.ket_qua = ("loi", "loi_tat_firefox")
        else:
            luot.da_tat = True
            luot.ket_qua = ket_qua

    def _lay_luot(self, ho_so):
        self._duong(ho_so)
        luot = self._luot.get(ho_so)
        if luot is None:
            raise LoiGrokTay("chua_mo")
        return luot

    def trang_thai(self, ho_so):
        with self._khoa:
            return self._trang_thai(self._lay_luot(ho_so))

    def nhan_san(self, ho_so):
        with self._khoa:
            luot = self._lay_luot(ho_so)
            if not luot.co_san or luot.ket_qua[0] != "cho_nguoi":
                raise LoiGrokTay("khong_the_nhan")
            luot.nhan.set()
            luot.thuc.set()
            return self._trang_thai(luot)

    def phien(self, ho_so):
        with self._khoa:
            duong = self._duong(ho_so)
            try:
                return self._doc(duong, chi_goc=True)
            except (OSError, sqlite3.Error, ValueError):
                raise LoiGrokTay("loi_doc_cookie") from None

    def _huy(self, luot):
        luot.dung.set()
        luot.thuc.set()
        if luot.luong.is_alive():
            luot.luong.join()
        if not luot.da_tat:
            self._ket_thuc(luot, ("da_dong", None))
            if not luot.da_tat:
                raise LoiGrokTay("loi_tat_firefox")

    def huy(self, ho_so):
        with self._khoa:
            luot = self._lay_luot(ho_so)
            self._huy(luot)
            return self._trang_thai(luot)

    def dong(self):
        with self._khoa:
            self._dang_dong = True
            if self._cua_so is not None:
                self._huy(self._cua_so[1])

    def xoa(self, ho_so):
        with self._khoa:
            duong = self._duong(ho_so)
            luot = self._luot.get(ho_so)
            if luot is not None:
                self._huy(luot)
            try:
                shutil.rmtree(duong)
            except FileNotFoundError:
                pass
            except OSError:
                raise LoiGrokTay("loi_xoa_ho_so") from None
            self._luot.pop(ho_so, None)
