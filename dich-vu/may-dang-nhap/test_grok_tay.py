import os
import sys

try:
    import _gia_goi  # noqa: F401  (mô-đun giả, phải nạp trước khi import src)
except ImportError:
    _APP = "/app"
    if os.path.isdir(os.path.join(_APP, "src")) and _APP not in sys.path:
        sys.path.insert(0, _APP)

import asyncio
import shutil
import sqlite3
import stat
import subprocess
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest.mock import AsyncMock, MagicMock, patch

from src.grok_tay import GrokTay, LoiGrokTay


class KiemPhienGrokWeb(unittest.TestCase):
    def _dang_nhap(self, cac_trang, email="", loi_doc=None, danh_tinh=(), ham=None):
        from src import grok_web_login as gwl

        page = MagicMock()
        page.goto = AsyncMock()
        page.bring_to_front = AsyncMock()
        ctx = MagicMock()
        ctx.pages = [page]
        trang = iter(cac_trang)
        page.evaluate = AsyncMock(side_effect=lambda _: next(trang, cac_trang[-1]))
        # Phản hồi danh tính độc lập với chuỗi DOM và email yêu cầu.
        phien = iter(danh_tinh)

        async def doc_tai_khoan(url, **tuy_chon):
            tra_loi = MagicMock(ok=True)
            dia_chi = next(phien, danh_tinh[-1] if danh_tinh else "")
            tra_loi.json = AsyncMock(return_value={"user": {"email": dia_chi}})
            tra_loi.dispose = AsyncMock()
            return tra_loi

        page.request.get = AsyncMock(side_effect=doc_tai_khoan)
        doc = AsyncMock(return_value=[{"name": "sso", "value": "gia"}], side_effect=loi_doc)
        dien = AsyncMock(return_value=True)
        session = gwl.GrokWebLoginSession(profile="grok-gia", email=email, method="email")
        with patch.object(gwl.pool, "get", AsyncMock(return_value=ctx)), \
                patch.object(gwl.pool, "read_cookies", doc), \
                patch.object(gwl, "_dien_email_mat_khau", dien), \
                patch.object(asyncio, "sleep", AsyncMock()):
            asyncio.run((ham or gwl._chay_trong)(session, "mat-khau-gia"))
        return session, page, doc, dien

    def test_phien_san_khong_yeu_cau_email(self):
        session, page, doc, dien = self._dang_nhap([{"oSoan": True}])
        self.assertEqual(session.state, "success")
        self.assertEqual(session.cookies, {"sso": "gia"})
        self.assertEqual(page.goto.await_count, 1)
        doc.assert_awaited_once()
        dien.assert_not_awaited()

    def test_phien_khac_tai_khoan_khong_di_tim_o_email(self):
        session, page, doc, dien = self._dang_nhap(
            [{"oSoan": True}], "moi@vi-du.invalid", danh_tinh=["cu@vi-du.invalid"])
        self.assertEqual(session.state, "failed")
        self.assertIn("một tài khoản khác", session.error)
        self.assertNotIn("@", session.error)
        self.assertIsNotNone(session.completed_at)
        self.assertFalse(session.cookies)
        self.assertEqual(page.goto.await_count, 1)
        doc.assert_awaited_once()
        dien.assert_not_awaited()

    def test_phien_khac_tai_khoan_giu_cua_so_de_dang_xuat(self):
        from src import grok_web_login as gwl

        with patch.object(gwl.pool, "close_profile", AsyncMock()) as dong, \
                patch.object(gwl.pool, "ghi_nhan_xem", MagicMock()) as xem:
            session, *_ = self._dang_nhap(
                [{"oSoan": True}], "moi@vi-du.invalid", danh_tinh=["cu@vi-du.invalid"], ham=gwl._chay)
        self.assertEqual(session.state, "failed")
        dong.assert_not_awaited()
        xem.assert_called_once_with()

    def test_khong_nhan_nhan_nut_thay_danh_tinh_cua_cookie(self):
        # Trang giả trả dict thật; nhãn nút chứa email yêu cầu nhưng
        # máy chủ giả trả danh tính khác theo cookie thì phải từ chối.
        session, page, doc, dien = self._dang_nhap(
            [{"oSoan": True, "nhanNut": "tai-khoan@vi-du.invalid"}], "tai-khoan@vi-du.invalid",
            danh_tinh=["khac@vi-du.invalid"])
        self.assertEqual(session.state, "failed")
        self.assertIn("một tài khoản khác", session.error)
        self.assertFalse(session.cookies)
        doc.assert_awaited_once()
        dien.assert_not_awaited()
        goi = page.request.get.await_args
        self.assertEqual(goi.kwargs["headers"]["Cookie"], "sso=gia")
        self.assertEqual(goi.kwargs["max_redirects"], 0)

    def test_phien_san_chua_ro_danh_tinh_khong_bao_khac_tai_khoan(self):
        session, _, doc, dien = self._dang_nhap(
            [{"oSoan": True}], "mau@vi-du.invalid")
        self.assertEqual(session.state, "failed")
        self.assertIn("Không xác minh được", session.error)
        self.assertNotIn("tài khoản khác", session.error)
        self.assertIsNotNone(session.completed_at)
        self.assertFalse(session.cookies)
        doc.assert_awaited_once()
        dien.assert_not_awaited()

    def test_phien_moi_thieu_danh_tinh_khong_nhan_cookie(self):
        session, _, doc, dien = self._dang_nhap(
            [{"oEmail": True}, {"oSoan": True}], "mau@vi-du.invalid")
        dien.assert_awaited_once()
        doc.assert_awaited_once()
        self.assertEqual(session.state, "failed")
        self.assertIn("Không xác minh được", session.error)
        self.assertFalse(session.cookies)

    def test_phien_moi_khac_tai_khoan_sau_khi_nguoi_xac_minh(self):
        session, _, _, dien = self._dang_nhap(
            [{"oEmail": True}] * 21 + [{"oSoan": True}],
            "moi@vi-du.invalid", danh_tinh=["cu@vi-du.invalid"])
        dien.assert_awaited_once()
        self.assertEqual(session.state, "failed")
        self.assertIn("một tài khoản khác", session.error)
        self.assertIsNotNone(session.completed_at)
        self.assertFalse(session.cookies)

    def test_qua_xac_minh_cho_nhan_tai_khoan_hien_muon(self):
        session, page, doc, dien = self._dang_nhap(
            [{"chan": True}, {"oSoan": True}],
            "mau@vi-du.invalid", danh_tinh=["", "mau@vi-du.invalid"])
        self.assertEqual(session.state, "success")
        self.assertEqual(session.cookies, {"sso": "gia"})
        self.assertEqual(page.goto.await_count, 1)
        doc.assert_awaited_once()
        dien.assert_not_awaited()

    def test_qua_xac_minh_phien_dung_khong_mo_man_dang_nhap(self):
        session, page, doc, dien = self._dang_nhap(
            [{"chan": True}, {"oSoan": True}],
            "mau@vi-du.invalid", danh_tinh=["mau@vi-du.invalid"])
        self.assertEqual(session.state, "success")
        self.assertEqual(session.cookies, {"sso": "gia"})
        self.assertEqual(page.goto.await_count, 1)
        doc.assert_awaited_once()
        dien.assert_not_awaited()
        self.assertEqual(page.request.get.await_args.kwargs["headers"]["Cookie"], "sso=gia")

    def test_phien_moi_dung_tai_khoan_sau_khi_gui_email(self):
        session, page, doc, dien = self._dang_nhap(
            [{"oEmail": True, "nutGoogle": True}, {"oSoan": True}],
            "mau@vi-du.invalid", danh_tinh=["mau@vi-du.invalid"])
        self.assertEqual(session.state, "success")
        self.assertEqual(session.cookies, {"sso": "gia"})
        dien.assert_awaited_once()
        doc.assert_awaited_once()
        self.assertEqual(page.request.get.await_args.kwargs["headers"]["Cookie"], "sso=gia")

    def test_phien_moi_dung_tai_khoan_sau_khi_nguoi_xac_minh(self):
        session, page, doc, dien = self._dang_nhap(
            [{"oEmail": True}] * 21 + [{"oSoan": True}],
            "mau@vi-du.invalid", danh_tinh=["mau@vi-du.invalid"])
        self.assertEqual(session.state, "success")
        self.assertEqual(session.cookies, {"sso": "gia"})
        dien.assert_awaited_once()
        doc.assert_awaited_once()
        self.assertEqual(page.request.get.await_args.kwargs["headers"]["Cookie"], "sso=gia")

    def test_het_gio_khong_hua_tu_lam_tiep(self):
        session, _, doc, dien = self._dang_nhap([{"chan": True}])
        self.assertEqual(session.state, "need_manual")
        self.assertIn("hết thời gian chờ", session.error)
        self.assertEqual(session.message, session.error)
        self.assertIsNotNone(session.completed_at)
        self.assertFalse(session.cookies)
        doc.assert_not_awaited()
        dien.assert_not_awaited()

    def test_form_email_bao_dung_buoc_hong(self):
        from src import grok_web_login as gwl

        for buoc, ly_do in (
            ("gui_email", "Không điền hoặc gửi được email"),
            ("cho_mat_khau", "Đã điền email nhưng Grok chưa chuyển sang bước mật khẩu"),
            ("gui_mat_khau", "Không điền hoặc gửi được mật khẩu"),
        ):
            with self.subTest(buoc=buoc):
                page = MagicMock()
                page.goto = AsyncMock()
                page.bring_to_front = AsyncMock()
                page.evaluate = AsyncMock(return_value={"oEmail": True, "nutGoogle": True})
                ctx = MagicMock()
                ctx.pages = [page]
                o_email, o_mk = MagicMock(), MagicMock()
                o_email.count = AsyncMock(return_value=1)
                o_email.is_visible = AsyncMock(return_value=True)
                o_email.fill = AsyncMock()
                o_mk.count = AsyncMock(return_value=int(buoc == "gui_mat_khau"))
                o_mk.is_visible = AsyncMock(return_value=True)
                o_mk.fill = AsyncMock()

                def tim_o(chon):
                    o = o_mk if 'type="password"' in chon else o_email
                    return MagicMock(first=o)

                async def gui(trang, o):
                    if (o is o_email and buoc == "gui_email") or o is o_mk:
                        raise RuntimeError("noi-dung-rieng-gia")

                page.locator.side_effect = tim_o
                bam = AsyncMock(side_effect=gui)
                session = gwl.GrokWebLoginSession(
                    profile="grok-gia", email="mau@vi-du.invalid", method="email")
                with patch.object(gwl.pool, "get", AsyncMock(return_value=ctx)), \
                        patch.object(gwl, "bam_nut_gui", bam), \
                        patch.object(gwl, "_bam_nut_google", AsyncMock()) as google, \
                        patch.object(asyncio, "sleep", AsyncMock()):
                    asyncio.run(gwl._chay_trong(session, "mat-khau-gia"))
                self.assertEqual(session.state, "failed")
                self.assertIn(ly_do, session.error)
                self.assertNotIn("noi-dung-rieng-gia", session.error)
                self.assertIsNotNone(session.completed_at)
                o_email.fill.assert_awaited_once()
                self.assertEqual(bam.await_count, 2 if buoc == "gui_mat_khau" else 1)
                google.assert_not_awaited()

    def test_form_cho_o_email_hien_muon_roi_gui_ca_hai_buoc(self):
        from src import grok_web_login as gwl

        page = MagicMock()
        page.goto = AsyncMock()
        page.bring_to_front = AsyncMock()
        page.evaluate = AsyncMock(side_effect=[{}, {}, {"oSoan": True}])
        ctx = MagicMock()
        ctx.pages = [page]
        o_email, o_mk = MagicMock(), MagicMock()
        o_email.count = AsyncMock(return_value=0)
        o_email.is_visible = AsyncMock(return_value=False)
        o_email.wait_for = AsyncMock()
        o_email.fill = AsyncMock()
        o_mk.count = AsyncMock(return_value=0)
        o_mk.is_visible = AsyncMock(return_value=True)
        o_mk.fill = AsyncMock()

        def tim_o(chon):
            return MagicMock(first=o_mk if 'type="password"' in chon else o_email)

        async def gui(trang, o):
            if o is o_email:
                o_mk.count.return_value = 1
            return True

        page.locator.side_effect = tim_o
        session = gwl.GrokWebLoginSession(
            profile="grok-gia", email="mau@vi-du.invalid", method="email")
        with patch.object(gwl.pool, "get", AsyncMock(return_value=ctx)), \
                patch.object(gwl, "bam_nut_gui", AsyncMock(side_effect=gui)) as bam, \
                patch.object(gwl, "doc_cookie_phien", AsyncMock(return_value={"sso": "gia"})), \
                patch.object(gwl, "_email_phien", AsyncMock(return_value="mau@vi-du.invalid".lower())), \
                patch.object(asyncio, "sleep", AsyncMock()):
            asyncio.run(gwl._chay_trong(session, "mat-khau-gia"))
        self.assertEqual(session.state, "success")
        o_email.wait_for.assert_awaited_once_with(state="visible", timeout=8_000)
        o_email.fill.assert_awaited_once_with("mau@vi-du.invalid", timeout=8_000)
        o_mk.fill.assert_awaited_once_with("mat-khau-gia", timeout=8_000)
        self.assertEqual([lan.args[1] for lan in bam.await_args_list], [o_email, o_mk])

    def test_thay_nut_google_nhung_khong_bam_duoc(self):
        from src import grok_web_login as gwl

        page = MagicMock()
        page.goto = AsyncMock()
        page.bring_to_front = AsyncMock()
        page.evaluate = AsyncMock(return_value={"nutGoogle": True, "oEmail": True})
        ctx = MagicMock()
        ctx.pages = [page]
        session = gwl.GrokWebLoginSession(
            profile="grok-gia", email="mau@vi-du.invalid", method="google")
        with patch.object(gwl.pool, "get", AsyncMock(return_value=ctx)), \
                patch.object(gwl, "_bam_nut_google", AsyncMock(return_value=False)) as google, \
                patch.object(gwl, "_dien_email_mat_khau", AsyncMock()) as dien, \
                patch.object(asyncio, "sleep", AsyncMock()):
            asyncio.run(gwl._chay_trong(session, "mat-khau-gia"))
        self.assertEqual(session.state, "failed")
        self.assertIn("Không bấm được nút đăng nhập bằng Google", session.error)
        self.assertIsNotNone(session.completed_at)
        google.assert_awaited_once()
        dien.assert_not_awaited()

    def test_loi_doc_cookie_khong_bien_thanh_cho_xac_minh(self):
        session, _, doc, dien = self._dang_nhap(
            [{"oSoan": True}], loi_doc=OSError("noi-dung-rieng-gia"))
        self.assertEqual(doc.await_count, 3)
        self.assertEqual(session.state, "failed")
        self.assertEqual(session.error, "Không đọc được cookie của hồ sơ trình duyệt")
        self.assertIsNotNone(session.completed_at)
        dien.assert_not_awaited()

    def test_api_phien_bao_503_khi_khong_doc_duoc_cookie(self):
        from fastapi import HTTPException
        from src import grok_web_login as gwl
        from src.main import api_grok_web_session

        with patch.object(gwl.pool, "read_cookies", AsyncMock(side_effect=OSError("noi-dung-rieng-gia"))), \
                patch.object(asyncio, "sleep", AsyncMock()):
            with self.assertRaises(HTTPException) as bat:
                asyncio.run(api_grok_web_session("grok-gia"))
        self.assertEqual(bat.exception.status_code, 503)
        self.assertNotIn("noi-dung-rieng-gia", bat.exception.detail)

    def test_doc_cookie_loi_tam_thoi_thi_thu_lai(self):
        session, _, doc, dien = self._dang_nhap(
            [{"oSoan": True}],
            loi_doc=[OSError("loi-gia"), [{"name": "sso", "value": "gia"}]])
        self.assertEqual(doc.await_count, 2)
        self.assertEqual(session.state, "success")
        self.assertEqual(session.cookies, {"sso": "gia"})
        dien.assert_not_awaited()

    def test_sau_khi_gui_loi_doc_cookie_thi_cho_nhip_ke_tiep(self):
        session, page, doc, dien = self._dang_nhap(
            [{"oEmail": True}, {"oSoan": True}], "mau@vi-du.invalid",
            loi_doc=[OSError("loi-gia")] * 3 + [[{"name": "sso", "value": "gia"}]],
            danh_tinh=["mau@vi-du.invalid"])
        dien.assert_awaited_once()
        self.assertEqual(page.evaluate.await_count, 3)
        self.assertEqual(doc.await_count, 4)
        self.assertEqual(session.state, "success")
        self.assertEqual(session.cookies, {"sso": "gia"})

    def test_sau_khi_gui_het_han_van_loi_doc_cookie(self):
        session, page, doc, dien = self._dang_nhap(
            [{"oEmail": True}, {"oSoan": True}], "mau@vi-du.invalid",
            loi_doc=OSError("noi-dung-rieng-gia"))
        dien.assert_awaited_once()
        self.assertEqual(page.evaluate.await_count, 21)
        self.assertEqual(doc.await_count, 60)
        self.assertEqual(session.state, "failed")
        self.assertEqual(session.error, "Không đọc được cookie của hồ sơ trình duyệt")
        self.assertIsNotNone(session.completed_at)
        self.assertFalse(session.cookies)

    def test_loi_doc_cookie_roi_gap_xac_minh_thi_cho_nguoi(self):
        # Đã gửi thông tin, có ô soạn tin nhưng đọc cookie lỗi, rồi Grok
        # hiện màn Cloudflare: phải chờ người xác minh chứ không báo lỗi
        # đọc cookie và đóng cửa sổ.
        session, page, doc, dien = self._dang_nhap(
            [{"oEmail": True}, {"oSoan": True}] + [{"chan": True}] * 19
            + [{"oSoan": True}],
            "mau@vi-du.invalid",
            loi_doc=[OSError("loi-gia")] * 3 + [[{"name": "sso", "value": "gia"}]],
            danh_tinh=["mau@vi-du.invalid"])
        dien.assert_awaited_once()
        self.assertEqual(doc.await_count, 4)
        self.assertEqual(session.state, "success")
        self.assertEqual(session.cookies, {"sso": "gia"})

    def test_huy_truoc_khi_chay_van_don_tac_vu_va_bi_mat(self):
        from src import grok_web_login as gwl

        async def chay():
            session = await gwl.start_grok_web_login(
                profile="grok-gia", totp_secret="bi-mat-gia")
            session.pending_code = "ma-gia"
            task = gwl._tasks[session.profile]
            task.cancel()
            with self.assertRaises(asyncio.CancelledError):
                await task
            await asyncio.sleep(0)
            self.assertNotIn(session.profile, gwl._tasks)
            self.assertFalse(session.totp_secret)
            self.assertFalse(session.pending_code)

        with patch.dict(gwl._sessions, {}, clear=True), \
                patch.dict(gwl._tasks, {}, clear=True), \
                patch.object(gwl, "_chay_trong", AsyncMock()) as chay_trong:
            asyncio.run(chay())
        chay_trong.assert_not_awaited()

    def test_hen_het_han_chi_xoa_ket_qua_dung_luot(self):
        from src import grok_web_login as gwl

        async def chay_trong(session, mk):
            session.cookies = {"sso": "gia"}
            session.state = "success"
            session.completed_at = time.time()

        async def chay():
            vong = asyncio.get_running_loop()
            hen = []
            tay_hen = []

            def dat_hen(giay, ham, *tham_so):
                hen.append((giay, ham, tham_so))
                tay_hen.append(MagicMock(spec=asyncio.TimerHandle))
                return tay_hen[-1]

            with patch.object(vong, "call_later", side_effect=dat_hen):
                cu = await gwl.start_grok_web_login(profile="grok-gia")
                await gwl._tasks[cu.profile]
                await asyncio.sleep(0)
                self.assertIs(gwl.get_session(cu.profile), cu)
                self.assertEqual(cu.cookies, {"sso": "gia"})
                moi = await gwl.start_grok_web_login(profile=cu.profile)
                await gwl._tasks[moi.profile]
                await asyncio.sleep(0)
            self.assertEqual(len(hen), 2)
            tay_hen[0].cancel.assert_called_once_with()
            tay_hen[1].cancel.assert_not_called()
            for luot, (giay, ham, tham_so) in zip((cu, moi), hen):
                self.assertEqual(giay, 3600)
                ham(*tham_so)
                self.assertFalse(luot.cookies)
                if luot is cu:
                    self.assertIs(gwl.get_session(cu.profile), moi)
                    self.assertEqual(moi.cookies, {"sso": "gia"})
                    tay_hen[1].cancel.assert_not_called()
            self.assertIsNone(gwl.get_session(moi.profile))

        with patch.dict(gwl._sessions, {}, clear=True), \
                patch.dict(gwl._tasks, {}, clear=True), \
                patch.object(gwl, "_chay_trong", chay_trong), \
                patch.object(gwl.pool, "close_profile", AsyncMock()):
            asyncio.run(chay())

    def test_xong_luot_xoa_ma_cho_khong_xoa_phien_moi(self):
        from src import grok_web_login as gwl

        async def chay_trong(session, mk):
            session.pending_code = "ma-gia"
            session.cookies = {"sso": "gia"}
            session.state = "success"
            session.completed_at = time.time()

        async def chay():
            cu = await gwl.start_grok_web_login(profile="grok-gia", totp_secret="bi-mat-gia")
            await gwl._tasks[cu.profile]
            await asyncio.sleep(0)
            self.assertNotIn(cu.profile, gwl._tasks)
            self.assertFalse(cu.pending_code)
            self.assertFalse(cu.totp_secret)
            self.assertEqual(cu.cookies, {"sso": "gia"})
            moi = await gwl.start_grok_web_login(profile=cu.profile)
            gwl._xoa_phien(cu.profile, cu)
            self.assertIs(gwl.get_session(cu.profile), moi)
            self.assertFalse(cu.cookies)
            await gwl._tasks[moi.profile]

        with patch.dict(gwl._sessions, {}, clear=True), \
                patch.dict(gwl._tasks, {}, clear=True), \
                patch.object(gwl, "_chay_trong", chay_trong), \
                patch.object(gwl.pool, "close_profile", AsyncMock()):
            asyncio.run(chay())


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
