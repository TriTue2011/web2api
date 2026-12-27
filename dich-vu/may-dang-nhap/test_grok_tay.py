import shutil
import sqlite3
import stat
import subprocess
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest.mock import patch

from src.grok_tay import GrokTay, LoiGrokTay


class KiemGrokTay(unittest.TestCase):
    def setUp(self):
        tam = tempfile.TemporaryDirectory()
        self.addCleanup(tam.cleanup)
        goc = Path(tam.name)
        firefox = goc / "firefox-gia"
        firefox.write_text("#!/bin/sh\nexec sleep 60\n", encoding="utf-8")
        firefox.chmod(0o700)
        self.goc = goc / "ho-so"
        self.goc_tam = goc / "ban-chep"
        self.goc_tam.mkdir()
        self.them_gio = 0
        self.tien_trinh = []

        def mo(lenh, **tuy_chon):
            p = subprocess.Popen(lenh, **tuy_chon)
            self.tien_trinh.append(p)
            return p

        self.dv = GrokTay(
            self.goc, firefox=str(firefox), nhip=0.02, cho_ghi=0.05,
            dong_ho=lambda: time.monotonic() + self.them_gio,
            mo_tien_trinh=mo, goc_tam=self.goc_tam,
        )
        self.addCleanup(self.dv.xoa, "mau")

    def _csdl(self, *, doc_quyen=False):
        duong = self.goc / "mau"
        duong.mkdir(mode=0o700, parents=True, exist_ok=True)
        csdl = sqlite3.connect(duong / "cookies.sqlite")
        self.addCleanup(csdl.close)
        if doc_quyen:
            csdl.execute("PRAGMA locking_mode=EXCLUSIVE")
        csdl.execute("PRAGMA journal_mode=WAL")
        csdl.execute("PRAGMA wal_autocheckpoint=0")
        csdl.execute(
            "CREATE TABLE moz_cookies (id INTEGER PRIMARY KEY, "
            "host TEXT, path TEXT, name TEXT, value TEXT, expiry INTEGER DEFAULT 4102444800, "
            "originAttributes TEXT DEFAULT '')"
        )
        csdl.commit()
        return csdl

    def _ghi(self, csdl, ten, gia_tri, host=".grok.com"):
        with csdl:
            csdl.execute(
                "DELETE FROM moz_cookies WHERE host = ? AND name = ?", (host, ten)
            )
            csdl.execute(
                "INSERT INTO moz_cookies (host, path, name, value) VALUES (?, '/', ?, ?)",
                (host, ten, gia_tri),
            )

    def _doi(self, ho_so, state):
        han = time.monotonic() + 3
        while time.monotonic() < han:
            if self.dv.trang_thai(ho_so)["state"] != "cho_nguoi":
                break
            time.sleep(0.01)
        self.assertEqual(self.dv.trang_thai(ho_so)["state"], state)

    def test_cookie_moi_trong_wal(self):
        csdl = self._csdl()
        (self.goc / "mau").chmod(0o755)
        self.assertEqual(self.dv.mo("mau")["state"], "cho_nguoi")
        self.assertEqual(stat.S_IMODE((self.goc / "mau").stat().st_mode), 0o700)
        self._ghi(csdl, "sso", "gia-moi")
        self._doi("mau", "xong")
        self.assertIsNotNone(self.tien_trinh[0].returncode)
        self.assertEqual(self.dv.phien("mau"), {"sso": "gia-moi"})
        self.assertEqual(list(self.goc_tam.iterdir()), [])

    def test_cookie_moi_khi_csdl_khoa_doc_quyen(self):
        csdl = self._csdl(doc_quyen=True)
        doc_thang = sqlite3.connect(self.goc / "mau" / "cookies.sqlite", timeout=0)
        try:
            with self.assertRaisesRegex(sqlite3.OperationalError, "locked"):
                doc_thang.execute("SELECT name FROM moz_cookies").fetchall()
        finally:
            doc_thang.close()
        self.assertEqual(self.dv.mo("mau")["state"], "cho_nguoi")
        self._ghi(csdl, "sso", "gia-moi")
        self._doi("mau", "xong")
        self.assertIsNotNone(self.tien_trinh[0].returncode)
        self.assertEqual(self.dv.phien("mau"), {"sso": "gia-moi"})
        self.assertEqual(list(self.goc_tam.iterdir()), [])

    def test_trang_cho_phep_khong_tu_dong_khi_phien_doi(self):
        csdl = self._csdl()
        self._ghi(csdl, "sso", "gia-cu")
        trang = "https://accounts.x.ai/oauth2/device?user_code=GIA-0000"
        self.assertEqual(self.dv.mo("mau", trang_cho_phep=trang)["state"], "cho_nguoi")
        self.assertEqual(self.tien_trinh[0].args[-1], trang)
        self._ghi(csdl, "sso", "gia-moi")
        time.sleep(0.3)
        self.assertEqual(self.dv.trang_thai("mau")["state"], "cho_nguoi")
        with self.assertRaisesRegex(LoiGrokTay, "khong_the_nhan"):
            self.dv.nhan_san("mau")
        with self.assertRaisesRegex(LoiGrokTay, "dang_ban"):
            self.dv.mo("mau")
        self.tien_trinh[0].kill()
        self._doi("mau", "da_dong")
        self.dv.mo("mau", trang_cho_phep=trang)
        self.them_gio = 21 * 60
        self.dv._luot["mau"].thuc.set()
        self._doi("mau", "het_gio")

    def test_phien_khi_gop_wal(self):
        csdl = self._csdl()
        self._ghi(csdl, "sso", "gia-cu")
        csdl.execute("PRAGMA wal_checkpoint(TRUNCATE)")
        self._ghi(csdl, "sso", "gia-moi")
        chep = shutil.copyfile
        da_gop = False

        def chep_khi_gop_wal(nguon, dich):
            nonlocal da_gop
            if not da_gop and Path(nguon).name == "cookies.sqlite-wal":
                ban = Path(dich).parent
                self.assertEqual(stat.S_IMODE(ban.stat().st_mode), 0o700)
                self.assertTrue((ban / "cookies.sqlite").is_file())
                self.assertEqual(csdl.execute("PRAGMA wal_checkpoint(TRUNCATE)").fetchone()[0], 0)
                self.assertEqual(Path(nguon).stat().st_size, 0)
                da_gop = True
            return chep(nguon, dich)

        with patch("src.grok_tay.shutil.copyfile", side_effect=chep_khi_gop_wal):
            self.assertEqual(self.dv.phien("mau"), {"sso": "gia-moi"})
        self.assertTrue(da_gop)
        self.assertEqual(list(self.goc_tam.iterdir()), [])

    def test_can_hoso_chua_co_bang(self):
        self.dv.mo("mau")
        with sqlite3.connect(self.goc / "mau" / "cookies.sqlite") as csdl:
            csdl.execute("PRAGMA user_version = 1")
        csdl.close()
        self.assertEqual(self.dv.phien("mau"), {})
        time.sleep(0.10)
        self.assertEqual(self.dv.trang_thai("mau")["state"], "cho_nguoi")
        csdl = self._csdl()
        self._ghi(csdl, "sso", "gia-moi")
        self._doi("mau", "xong")

    def test_sso_het_han_sau_khi_mo(self):
        csdl = self._csdl()
        self._ghi(csdl, "sso", "gia-cu")
        self.dv.mo("mau")
        with csdl:
            csdl.execute("UPDATE moz_cookies SET expiry = 1")
        self.assertEqual(self.dv.phien("mau"), {})
        self.dv.nhan_san("mau")
        time.sleep(0.10)
        self.assertEqual(self.dv.trang_thai("mau")["state"], "cho_nguoi")
        self.assertIsNone(self.tien_trinh[0].poll())

    def test_phien_loc_han_giay_va_mili_giay(self):
        csdl = self._csdl()
        gio = 1_800_000_000.5
        with csdl:
            csdl.executemany(
                "INSERT INTO moz_cookies (host, path, name, value, expiry) "
                "VALUES ('grok.com', '/', ?, 'gia', ?)",
                [
                    ("sso", int(gio * 1000) - 1),
                    ("moi-ms", int(gio * 1000) + 1),
                    ("cu-s", int(gio)),
                    ("moi-s", int(gio) + 1),
                ],
            )
        with patch.object(self.dv, "_dong_ho_lich", return_value=gio):
            self.assertEqual(self.dv.phien("mau"), {"moi-ms": "gia", "moi-s": "gia"})

    def test_sso_duong_con_khong_ket_thuc_luot(self):
        csdl = self._csdl()
        self._ghi(csdl, "sso", "gia-cu")
        with csdl:
            csdl.execute("UPDATE moz_cookies SET path = '/mau'")
        self.assertEqual(self.dv.phien("mau"), {})
        self.dv.mo("mau")
        with self.assertRaisesRegex(LoiGrokTay, "^khong_the_nhan$"):
            self.dv.nhan_san("mau")
        with csdl:
            csdl.execute("UPDATE moz_cookies SET value = 'gia-moi'")
        time.sleep(0.15)
        self.assertEqual(self.dv.trang_thai("mau")["state"], "cho_nguoi")
        self._ghi(csdl, "sso", "gia-goc")
        self._doi("mau", "xong")

    def _bao_hai_lan_doc_moi(self):
        doc = self.dv._doc
        da_doc = threading.Event()
        so_lan = 0

        def doc_va_bao(duong, **tuy_chon):
            nonlocal so_lan
            cookie = doc(duong, **tuy_chon)
            if cookie.get("sso") == "gia-moi":
                so_lan += 1
                if so_lan == 2:
                    da_doc.set()
            return cookie

        thay = patch.object(self.dv, "_doc", side_effect=doc_va_bao)
        thay.start()
        self.addCleanup(thay.stop)
        return da_doc

    def test_sso_moi_sat_han_duoc_cho_ghi(self):
        csdl = self._csdl()
        self.dv._cho_ghi = 5
        da_doc = self._bao_hai_lan_doc_moi()
        self.dv.mo("mau", lam_moi=True)
        self.them_gio += 87
        self._ghi(csdl, "sso", "gia-moi")
        self.assertTrue(da_doc.wait(2))
        self.them_gio += 6
        self._doi("mau", "xong")
        self.assertIsNotNone(self.tien_trinh[0].returncode)

    def test_nhan_san_khong_cat_ngan_cho_ghi(self):
        csdl = self._csdl()
        self._ghi(csdl, "sso", "gia-cu")
        self.dv._cho_ghi = 5
        da_doc = self._bao_hai_lan_doc_moi()
        self.dv.mo("mau")
        self._ghi(csdl, "sso", "gia-moi")
        self.dv.nhan_san("mau")
        self.assertTrue(da_doc.wait(2))
        self.assertEqual(self.dv.trang_thai("mau")["state"], "cho_nguoi")
        self.assertIsNone(self.tien_trinh[0].poll())
        self.them_gio += 6
        self._doi("mau", "xong")

    def test_het_gio(self):
        self.dv.mo("mau")
        self.them_gio += 91
        self.assertEqual(self.dv.trang_thai("mau")["state"], "cho_nguoi")
        self.them_gio += 20 * 60
        self._doi("mau", "het_gio")
        self.assertIsNotNone(self.tien_trinh[0].returncode)

        self.dv.mo("mau", lam_moi=True)
        self.them_gio += 91
        self._doi("mau", "het_gio")
        self.assertIsNotNone(self.tien_trinh[1].returncode)

    def test_dong_tay(self):
        self.dv.mo("mau")
        self.tien_trinh[0].terminate()
        self._doi("mau", "da_dong")
        self.assertIsNotNone(self.tien_trinh[0].returncode)

    def test_dang_nhap_xong_tu_dong_cua_so_van_nhan(self):
        csdl = self._csdl()
        self.dv._nhip = 60
        self.dv.mo("mau")
        self._ghi(csdl, "sso", "gia-moi")
        self.tien_trinh[0].terminate()
        self.tien_trinh[0].wait()
        self.dv._luot["mau"].thuc.set()
        self._doi("mau", "xong")

    def test_bo_cookie_cua_khung_nhung(self):
        csdl = self._csdl()
        self._ghi(csdl, "sso", "gia-chinh")
        with csdl:
            csdl.execute(
                "INSERT INTO moz_cookies (host, path, name, value, originAttributes) "
                "VALUES ('grok.com', '/', 'sso', 'gia-nhung', '^partitionKey=%28https%2Cvi-du.test%29')"
            )
        self.assertEqual(self.dv.phien("mau"), {"sso": "gia-chinh"})

    def test_chi_mot_cua_so(self):
        dau = self.dv.mo("mau")
        self.assertEqual(self.dv.mo("mau"), dau)
        with self.assertRaisesRegex(LoiGrokTay, "^dang_ban$"):
            self.dv.mo("mau-khac")
        self.assertEqual(len(self.tien_trinh), 1)
        self.assertFalse((self.goc / "mau-khac").exists())

    def test_ten_xau(self):
        with self.assertRaisesRegex(LoiGrokTay, "^ten_khong_hop_le$"):
            self.dv.mo("../x")
        self.assertEqual(self.tien_trinh, [])
        self.assertFalse((self.goc.parent / "x").exists())

    def test_phien_loc_cookie(self):
        csdl = self._csdl()
        self._ghi(csdl, "sso", "gia")
        self._ghi(csdl, "cf_clearance", "gia")
        self._ghi(csdl, "__cf_bm", "gia")
        self._ghi(csdl, "khac", "gia", "mau.invalid")
        self.assertEqual(self.dv.phien("mau"), {"sso": "gia"})
        self.assertEqual(list(self.goc_tam.iterdir()), [])

    def test_ma_nguoi_lay_tu_cookie_do_luong(self):
        csdl = self._csdl()
        self._ghi(csdl, "sso", "gia")
        self._ghi(csdl, "mp_gia_mixpanel", "%7B%22%24user_id%22%3A%22u-1%22%7D")
        self.assertEqual(self.dv.phien("mau")["x-userid"], "u-1")
        # Chưa đăng nhập, giá trị lạ hay hỏng thì không đoán.
        for xau in ("%7B%22distinct_id%22%3A%22u-1%22%7D", "%7B%22%24user_id%22%3A%22a%26b%22%7D", "%5B%5D", "hong"):
            csdl.execute("UPDATE moz_cookies SET value = ? WHERE name = 'mp_gia_mixpanel'", (xau,))
            csdl.commit()
            self.assertNotIn("x-userid", self.dv.phien("mau"))
        self._ghi(csdl, "x-userid", "u-2")
        self.assertEqual(self.dv.phien("mau")["x-userid"], "u-2")

    def test_sso_cu_phai_duoc_xac_nhan(self):
        csdl = self._csdl()
        self._ghi(csdl, "sso", "gia-cu")
        self.dv.mo("mau", lam_moi=True)
        # Mở đủ lâu để canh đọc nhiều lần trước khi xác nhận.
        han = time.monotonic() + 0.2
        while time.monotonic() < han:
            self.assertEqual(self.dv.trang_thai("mau")["state"], "cho_nguoi")
            time.sleep(0.01)
        self.dv.nhan_san("mau")
        self._doi("mau", "xong")
        self.assertIsNotNone(self.tien_trinh[0].returncode)

    def test_nhan_san_ngay_sau_khi_canh_doc_co(self):
        csdl = self._csdl()
        self._ghi(csdl, "sso", "gia-cu")
        canh = self.dv._canh
        da_nhan = threading.Event()

        def canh_co_xac_nhan(duong, luot, *args):
            doc_co = luot.nhan.is_set
            so_lan = 0

            def doc_roi_nhan():
                nonlocal so_lan
                gia_tri = doc_co()
                so_lan += 1
                if so_lan == 2 and not gia_tri:
                    self.dv.nhan_san("mau")
                    da_nhan.set()
                return gia_tri

            with patch.object(luot.nhan, "is_set", side_effect=doc_roi_nhan):
                canh(duong, luot, *args)

        with patch.object(self.dv, "_canh", side_effect=canh_co_xac_nhan):
            self.dv.mo("mau")
            self.assertTrue(da_nhan.wait(2))
            self._doi("mau", "xong")
        self.assertIsNotNone(self.tien_trinh[0].returncode)

    def test_mo_lai_khi_luot_cu_da_tat(self):
        ket_thuc = self.dv._ket_thuc
        da_tat = threading.Event()
        cho_thoat = threading.Event()

        def ket_thuc_roi_cho(luot, ket_qua):
            ket_thuc(luot, ket_qua)
            da_tat.set()
            cho_thoat.wait(5)

        with patch.object(self.dv, "_ket_thuc", side_effect=ket_thuc_roi_cho):
            self.dv.mo("mau")
            self.tien_trinh[0].terminate()
            try:
                self.assertTrue(da_tat.wait(3))
                self.assertEqual(self.dv.trang_thai("mau")["state"], "da_dong")
                self.assertEqual(self.dv.mo("mau")["state"], "cho_nguoi")
                self.assertEqual(len(self.tien_trinh), 2)
            finally:
                cho_thoat.set()

    def test_dong_dich_vu_tat_cua_so(self):
        self.dv.mo("mau")
        self.dv.dong()
        self.assertEqual(self.dv.trang_thai("mau")["state"], "da_dong")
        self.assertIsNotNone(self.tien_trinh[0].returncode)
        with self.assertRaisesRegex(LoiGrokTay, "^dang_dong$"):
            self.dv.mo("mau")
        self.assertEqual(len(self.tien_trinh), 1)

    def test_huy_va_xoa(self):
        self.dv.mo("mau")
        self.assertEqual(self.dv.huy("mau")["state"], "da_dong")
        self.assertIsNotNone(self.tien_trinh[0].returncode)
        self.dv.mo("mau")
        self.dv.xoa("mau")
        self.assertIsNotNone(self.tien_trinh[1].returncode)
        self.assertFalse((self.goc / "mau").exists())

    def test_loi_doc_khong_de_lai_ban_chep(self):
        self.dv.mo("mau")
        (self.goc / "mau" / "cookies.sqlite").write_bytes(b"khong-phai-sqlite")
        self._doi("mau", "loi")
        self.assertIsNotNone(self.tien_trinh[0].returncode)
        self.assertEqual(list(self.goc_tam.iterdir()), [])


if __name__ == "__main__":
    unittest.main()
