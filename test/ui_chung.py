"""Hạ tầng Chrome THẬT (DevTools Protocol) cho test giao diện — dùng chung cho test_web2api_giao_dien*.py.

Điều khiển Chrome bằng CDP từ Python (gói `websockets`): test xen kẽ đổi trạng thái lõi/máy chủ giả với thao tác
trên trang trong cùng tiến trình. Mỗi test chạy trong một browser context RIÊNG — localStorage (nơi lưu khoá
quản trị) không rò từ test này sang test khác. Chuyển nguyên văn từ test_web2api_cai_module_ui.py (trang cũ đã bỏ).

Đặt WEB2API_THU_MUC_ANH=<thư mục> để lưu ảnh chụp các trạng thái chính.
"""

from __future__ import annotations

import base64
import html
import json
import os
import subprocess
import tempfile
import time
from pathlib import Path

import pytest

CHROME = os.environ.get("WEB2API_CHROME", "/usr/bin/google-chrome")
THU_MUC_ANH = os.environ.get("WEB2API_THU_MUC_ANH", "")
CO_CHROME = Path(CHROME).exists()

# ───────────────────────────── CDP ─────────────────────────────

# Bootstrap vượt chặn LNA (mượn cơ chế NV251 đã đo thật trên Chromium 152):
# điều hướng thẳng about:blank → http://127.0.0.1 bị chặn (ERR_BLOCKED_BY_LOCAL_NETWORK_ACCESS_CHECKS),
# nhưng file:// → http://127.0.0.1 thì ĐƯỢC PHÉP. Chỉ dùng trong test giao diện.
_THU_MUC_BOOT_LNA: Path | None = None


def _di_qua_file_bootstrap(trang: "Trang", url: str) -> None:
    """Mở `url` qua trang đệm file:// + meta-refresh (vượt chặn LNA của Chromium 152)."""
    global _THU_MUC_BOOT_LNA
    if _THU_MUC_BOOT_LNA is None:
        _THU_MUC_BOOT_LNA = Path(tempfile.gettempdir()) / "w2a-lna-boot"
        _THU_MUC_BOOT_LNA.mkdir(parents=True, exist_ok=True)
    boot = _THU_MUC_BOOT_LNA / f"boot-{abs(hash(url)) % 1000000}.html"
    boot.write_text(
        f'<!doctype html><meta http-equiv="refresh" content="0;url={html.escape(url, quote=True)}">',
        encoding="utf-8",
    )
    trang.cdp.goi("Page.navigate", {"url": f"file://{boot}"}, trang.s)


class CDP:
    """Một kết nối WebSocket tới trình duyệt (chế độ flatten: lệnh của từng trang mang sessionId)."""

    def __init__(self, ws_url: str, *, han: float = 10):
        from contextlib import ExitStack

        from websockets.sync.client import connect

        # proxy=None: conftest đặt HTTP_PROXY trỏ cổng chết để chặn Internet; DevTools ở loopback.
        # Mở qua ExitStack: websockets 17 cảnh báo khi connect() không dùng như context manager.
        self._ngan = ExitStack()
        self.ws = self._ngan.enter_context(connect(ws_url, max_size=None, proxy=None, open_timeout=han))
        self.id = 0

    def goi(self, method: str, params: dict | None = None, session: str | None = None, han: float = 30):
        self.id += 1
        i = self.id
        msg = {"id": i, "method": method, "params": params or {}}
        if session:
            msg["sessionId"] = session
        self.ws.send(json.dumps(msg))
        cuoi = time.monotonic() + han
        while True:
            con_lai = cuoi - time.monotonic()
            if con_lai <= 0:
                raise TimeoutError(f"CDP {method}: quá {han}s")
            m = json.loads(self.ws.recv(timeout=con_lai))
            if m.get("id") == i:
                if "error" in m:
                    raise RuntimeError(f"CDP {method}: {m['error']}")
                return m.get("result", {})

    def dong(self):
        self._ngan.close()


class Trang:
    def __init__(self, cdp: CDP, session: str):
        self.cdp = cdp
        self.s = session

    def js(self, expr: str, *, han: float = 30):
        r = self.cdp.goi("Runtime.evaluate", {"expression": expr, "awaitPromise": True, "returnByValue": True}, self.s, han=han)
        if r.get("exceptionDetails"):
            raise AssertionError(f"JS lỗi: {expr[:200]}\n{json.dumps(r['exceptionDetails'], ensure_ascii=False)[:800]}")
        return r["result"].get("value")

    def cho(self, expr: str, han: float = 8, mo_ta: str = ""):
        cuoi = time.monotonic() + han
        while (con_lai := cuoi - time.monotonic()) > 0:
            try:
                v = self.js(expr, han=con_lai)
            except TimeoutError:
                break
            except RuntimeError as e:
                # Chromium có thể mất ngữ cảnh JS giữa hai trang. Các lỗi CDP khác vẫn ném ra.
                if not any(s in str(e) for s in ("navigated or closed", "Execution context was destroyed",
                                                 "Cannot find context with specified id")):
                    raise
                v = None
            if v:
                return v
            time.sleep(min(0.05, max(0, cuoi - time.monotonic())))
        try:
            chu = self.js("location.href + '\\n' + (document.body?.innerText.slice(0, 3000) ?? '')", han=1)
        except (RuntimeError, TimeoutError):
            chu = "(không đọc được trang)"
        raise AssertionError(f"Chờ quá {han}s: {mo_ta or expr}\n--- chữ trên trang ---\n{chu}")

    def cho_san_sang(self, *, khi: str = "true", dc: bool = True, han: float = 20, mo_ta: str = ""):
        """Chờ trang đích và dữ liệu didMount, gồm lượt dựng điều hướng sau /api/tinh-nang."""
        san_sang = (
            "document.querySelector('x-dc[data-dc=\"san-sang\"][data-dc-mount=\"xong\"]') && !document.getElementById('dc-loi')"
            if dc else "document.readyState === 'complete'"
        )
        self.cho(f"({san_sang}) && ({khi})", han=han, mo_ta=mo_ta or "trang đích dựng xong")

    def di(self, url: str, mo_muc: bool = True, *, dc: bool = True, khi: str = "true"):
        """Mở trang và đợi dựng xong. Trang có mục thu gọn (`[data-mo-muc]`, mặc định ĐÓNG theo quy ước giao diện) được
        mở hết để test thao tác như cũ; test kiểm «mặc định đóng» truyền mo_muc=False.

        NV256 (cơ chế từ NV251): mở qua đệm file:// + meta-refresh để vượt chặn Local Network Access
        của Chromium ≥138 (about:blank là «public» nên bị chặn khi điều hướng thẳng tới 127.0.0.1).
        Cookie/phiên vẫn dùng chung ngữ cảnh trình duyệt."""
        self.js("window.__w2a_trang_cu = true")
        _di_qua_file_bootstrap(self, url)
        self.cho_san_sang(dc=dc, khi=f"!window.__w2a_trang_cu && /^https?:$/.test(location.protocol) && ({khi})")
        if mo_muc:
            self.mo_het_muc()

    def mo_het_muc(self):
        """Bấm mở mọi mục thu gọn đang đóng (mục có nút `[data-mo-muc]`); không có mục nào thì không làm gì. Mục dựng
        muộn (sau khi dữ liệu về) cũng được mở: lặp tới khi không còn mục đóng."""
        for _ in range(8):
            try:
                n = self.js("(() => { const ds = [...document.querySelectorAll('[data-mo-muc][aria-expanded=\"false\"]')];"
                            " ds.forEach(b => b.click()); return ds.length; })()")
            except RuntimeError as e:
                # Trang TỰ chuyển đi đúng lúc hỏi (vd 401 → trang đăng nhập): không còn mục nào để mở, giống `cho()`.
                if "navigated or closed" not in str(e):
                    raise
                return
            if not n:
                return
            time.sleep(0.15)

    def go(self, sel: str, chu: str):
        """Gõ như người (Input.insertText là sự kiện tin cậy) vào ô `sel`."""
        self.cho(f"(() => {{ const e = document.querySelector({json.dumps(sel)});"
                 " if (!e || e.matches(':disabled')) return false;"
                 " e.focus(); return document.activeElement === e; })()", mo_ta=f"focus {sel}")
        for i, dong in enumerate(chu.split("\n")):
            if i:
                self.cdp.goi("Input.dispatchKeyEvent", {"type": "keyDown", "key": "Enter", "code": "Enter",
                                                        "windowsVirtualKeyCode": 13, "text": "\r"}, self.s)
                self.cdp.goi("Input.dispatchKeyEvent", {"type": "keyUp", "key": "Enter", "code": "Enter",
                                                        "windowsVirtualKeyCode": 13}, self.s)
            if dong:
                self.cdp.goi("Input.insertText", {"text": dong}, self.s)
        time.sleep(0.05)

    def bam(self, expr_phan_tu: str, mo_ta: str = ""):
        self.cho(f"(() => {{ const e = {expr_phan_tu};"
                 " if (!e?.isConnected || e.matches(':disabled')) return false;"
                 " e.click(); return true; })()", mo_ta=f"bấm {mo_ta or expr_phan_tu}")
        time.sleep(0.05)

    def chu(self, sel: str) -> str:
        # Hộp giữ giá trị giúp phân biệt phần tử có chữ rỗng và phần tử chưa dựng.
        return self.cho(f"(() => {{ const e = document.querySelector({json.dumps(sel)});"
                        " return e ? {chu: e.innerText} : null; })()", mo_ta=f"đọc chữ {sel}")["chu"]

    def khung(self, rong: int, cao: int, dien_thoai: bool = False):
        self.cdp.goi("Emulation.setDeviceMetricsOverride", {"width": rong, "height": cao, "deviceScaleFactor": 1,
                                                            "mobile": dien_thoai}, self.s)

    def chup(self, ten: str):
        if not THU_MUC_ANH:
            return
        Path(THU_MUC_ANH).mkdir(parents=True, exist_ok=True)
        r = self.cdp.goi("Page.captureScreenshot", {"format": "png", "captureBeyondViewport": True}, self.s)
        (Path(THU_MUC_ANH) / f"{ten}.png").write_bytes(base64.b64decode(r["data"]))

    def state_thanh_phan(self) -> list[str]:
        """JSON của MỌI thể hiện DCLogic còn sống trên heap (Runtime.queryObjects) — đọc state thật
        của trang mà không cần trang tự phơi thể hiện ra window."""
        r = self.cdp.goi("Runtime.evaluate", {"expression": "DCLogic.prototype"}, self.s)
        ds = self.cdp.goi("Runtime.queryObjects", {"prototypeObjectId": r["result"]["objectId"]}, self.s)
        kq = self.cdp.goi("Runtime.callFunctionOn", {
            "objectId": ds["objects"]["objectId"], "returnByValue": True,
            "functionDeclaration": "function () { return this.map((o) => JSON.stringify(o)); }"}, self.s)
        return kq["result"]["value"]


def _cho_cdp(proc: subprocess.Popen, tep_cong: Path) -> CDP:
    from websockets.exceptions import WebSocketException

    cuoi = time.monotonic() + 25
    loi_cuoi = None
    while time.monotonic() < cuoi and proc.poll() is None:
        try:
            cong, duong = tep_cong.read_text(encoding="utf-8").splitlines()[:2]
            return CDP(f"ws://127.0.0.1:{int(cong)}{duong}", han=min(2, max(0.05, cuoi - time.monotonic())))
        except (OSError, ValueError, WebSocketException) as e:
            loi_cuoi = e
            time.sleep(0.1)
    raise RuntimeError(f"Chrome không mở cổng DevTools (mã thoát {proc.poll()}, lỗi cuối {loi_cuoi})")


@pytest.fixture(scope="module")
def trinh_duyet():
    from websockets.exceptions import ConnectionClosed

    loi = []
    for _ in range(2):
        with tempfile.TemporaryDirectory(prefix="cdp-ui-") as ho_so, tempfile.TemporaryFile() as stderr:
            proc = subprocess.Popen(
                [CHROME, "--headless=new", "--disable-gpu", "--no-sandbox", "--no-proxy-server", "--remote-debugging-port=0",
                 f"--user-data-dir={ho_so}", "--window-size=1280,800", "--no-first-run",
                 "--host-resolver-rules=MAP fonts.googleapis.com ~NOTFOUND, MAP fonts.gstatic.com ~NOTFOUND", "about:blank"],
                stdout=subprocess.DEVNULL, stderr=stderr)
            try:
                cdp = _cho_cdp(proc, Path(ho_so) / "DevToolsActivePort")
            except RuntimeError as e:
                loi.append(str(e))
            else:
                try:
                    yield cdp
                finally:
                    try:
                        cdp.goi("Browser.close", han=2)
                        proc.wait(timeout=3)
                    except ConnectionClosed:
                        # Chrome có thể đóng WebSocket trước khi trả kết quả Browser.close.
                        try:
                            proc.wait(timeout=3)
                        except subprocess.TimeoutExpired:
                            pass
                    except (TimeoutError, subprocess.TimeoutExpired):
                        pass
                    finally:
                        cdp.dong()
                return
            finally:
                proc.kill()
                proc.wait(timeout=10)
            stderr.seek(max(0, stderr.tell() - 8000))
            loi[-1] += "\n--- stderr Chrome ---\n" + stderr.read().decode("utf-8", errors="replace")
    pytest.fail("\n".join(loi), pytrace=False)


@pytest.fixture
def trang(trinh_duyet):
    cdp = trinh_duyet
    ctx = cdp.goi("Target.createBrowserContext", {"disposeOnDetach": True})["browserContextId"]
    tid = cdp.goi("Target.createTarget", {"url": "about:blank", "browserContextId": ctx})["targetId"]
    s = cdp.goi("Target.attachToTarget", {"targetId": tid, "flatten": True})["sessionId"]
    t = Trang(cdp, s)
    t.khung(1280, 800)
    yield t
    cdp.goi("Target.closeTarget", {"targetId": tid})
    cdp.goi("Target.disposeBrowserContext", {"browserContextId": ctx})


def dang_nhap_quan_tri(
    trang: Trang,
    base_url: str,
    ten: str = "admin_kiem_thu",
    mat_khau: str = "MatKhauAdminBaoMat123456",
) -> tuple[str, str]:
    """Đăng nhập quản trị viên qua giao diện Dang-nhap.dc.html (phiên cookie w2a_phien)."""
    import asyncio
    from app import nguoi_dung

    try:
        asyncio.run(nguoi_dung.tao_nguoi_dung(vai="admin", ten_dang_nhap=ten, mat_khau=mat_khau))
    except Exception:
        # Bỏ qua nếu tài khoản admin đã có trong kho
        pass

    trang.di(f"{base_url}/Dang-nhap.dc.html")
    trang.go("#o-ten", ten)
    trang.go("#o-mat-khau", mat_khau)
    trang.bam("document.getElementById('nut-dang-nhap')", mo_ta="Bấm nút đăng nhập")
    trang.cho_san_sang(
        khi="!/(Dang-nhap|index)/.test(location.pathname)",
        mo_ta="Đăng nhập xong và trang đích dựng xong",
    )
    return ten, mat_khau

