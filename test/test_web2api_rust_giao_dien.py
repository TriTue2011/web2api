"""Kiểm luồng thiết lập, đăng nhập và trang Hệ thống với máy chủ Rust thật."""

import os
import re
import shutil
import socket
import subprocess
import time
from pathlib import Path

import httpx
import pytest

from ui_chung import CO_CHROME, Trang, trang, trinh_duyet  # noqa: F401

GOC = Path(__file__).resolve().parent.parent


def _tim_tep_chay() -> Path:
    tu_bien = os.environ.get("WEB2API_RUST_BIN", "").strip()
    if tu_bien:
        return Path(tu_bien)
    for ung_vien in (
        GOC / "rust/may-chu/target/debug/web2api-may-chu",
        GOC / "rust/may-chu/target/release/web2api-may-chu",
    ):
        if ung_vien.is_file():
            return ung_vien
    return GOC / "rust/may-chu/target/debug/web2api-may-chu"


TEP_CHAY = _tim_tep_chay()


@pytest.mark.skipif(not shutil.which("node"), reason="chưa chạy được vì không có Node")
@pytest.mark.parametrize(("ma", "code", "dich"), [
    (401, "invalid_api_key", "Dang-nhap.dc.html"),
    (403, "forbidden", "He-thong-Bao-mat.dc.html"),
    (501, "not_yet_ported", "He-thong.dc.html"),
])
def test_index_chon_trang_khi_danh_muc_tinh_nang_chua_san_sang(ma, code, dich):
    html = (GOC / "web/index.html").read_text(encoding="utf-8")
    ma_trang = re.search(r"<script>(.*?)</script>", html, re.S)[1]
    chay = """
const assert = require('node:assert/strict');
const vm = require('node:vm');
const [status, code, dich, script] = process.argv.slice(1);
let trang;
const ctx = {
  fetch: async () => ({ ok: true, json: async () => ({ can_thiet_lap: false }) }),
  Khung: { taiTinhNang: async () => { throw Object.assign(new Error(), { ma: Number(status), code }); } },
  location: { replace: (dich) => { trang = dich; } }
};
vm.runInNewContext(script, ctx).then(() => assert.equal(trang, dich));
"""
    subprocess.run(["node", "-e", chay, str(ma), code, dich, ma_trang], check=True)


@pytest.mark.skipif(not shutil.which("node"), reason="chưa chạy được vì không có Node")
def test_index_chuyen_thiet_lap_va_hien_thu_lai_khi_loi_khac():
    html = (GOC / "web/index.html").read_text(encoding="utf-8")
    ma_trang = re.search(r"<script>(.*?)</script>", html, re.S)[1]
    chay = """
const assert = require('node:assert/strict');
const vm = require('node:vm');
const [script] = process.argv.slice(1);
(async () => {
  let dich = null;
  let goiTinhNang = false;
  await vm.runInNewContext(script, {
    fetch: async () => ({ ok: true, json: async () => ({ can_thiet_lap: true }) }),
    Khung: { taiTinhNang: async () => { goiTinhNang = true; } },
    location: { replace: (x) => { dich = x; } },
  });
  assert.equal(dich, 'Thiet-lap.dc.html');
  assert.equal(goiTinhNang, false);

  for (const [status, code] of [[500, 'server_error'], [501, 'other_code']]) {
    let chuyen = null;
    let role = null;
    const con = [];
    const tt = {
      setAttribute: (k, v) => { if (k === 'role') role = v; },
      textContent: 'ban-dau',
      appendChild: (n) => con.push(n),
    };
    let reloaded = false;
    await vm.runInNewContext(script, {
      fetch: async () => ({ ok: true, json: async () => ({ can_thiet_lap: false }) }),
      Khung: { taiTinhNang: async () => { throw Object.assign(new Error('loi tam'), { ma: status, code }); } },
      location: { replace: (x) => { chuyen = x; }, reload: () => { reloaded = true; } },
      document: {
        getElementById: (id) => (id === 'tt' ? tt : null),
        createElement: (tag) => ({ tag, style: {}, textContent: '', onclick: null }),
      },
    });
    assert.equal(chuyen, null);
    assert.equal(role, 'alert');
    assert.equal(con.length, 2);
    assert.equal(con[0].textContent, 'loi tam');
    assert.equal(con[1].tag, 'button');
    assert.equal(con[1].textContent, 'Thử lại');
    con[1].onclick();
    assert.equal(reloaded, true);
  }
})();
"""
    subprocess.run(["node", "-e", chay, ma_trang], check=True)


@pytest.mark.skipif(not CO_CHROME, reason="chưa chạy được vì không có Chrome")
@pytest.mark.skipif(not TEP_CHAY.is_file(), reason="chưa có bản dựng máy chủ Rust")
def test_chrome_rust_thiet_lap_dang_nhap_he_thong_va_dang_xuat(trang: Trang, tmp_path):
    with socket.socket() as nghe:
        nghe.bind(("127.0.0.1", 0))
        cong = nghe.getsockname()[1]
    goc = f"http://127.0.0.1:{cong}"
    moi_truong = {
        "WEB2API_BIND": "127.0.0.1",
        "WEB2API_PORT": str(cong),
        "WEB2API_DATA": str(tmp_path),
        "WEB2API_WEB_DIR": str(GOC / "web"),
    }
    with subprocess.Popen([str(TEP_CHAY)], env=moi_truong, stdout=subprocess.DEVNULL) as may_chu:
        try:
            with httpx.Client(timeout=0.5, trust_env=False) as http:
                han = time.monotonic() + 5
                while time.monotonic() < han and may_chu.poll() is None:
                    try:
                        if http.get(f"{goc}/health").status_code == 200:
                            break
                    except httpx.TransportError:
                        time.sleep(0.05)
                else:
                    pytest.fail("Máy chủ Rust kiểm thử không mở cổng.")

            trang.di(f"{goc}/", mo_muc=False, khi="location.pathname.endsWith('Thiet-lap.dc.html')")
            ten, mk = "admin-mau", "MatKhauAdminMau-2026"
            trang.go("#o-ten-admin", ten)
            trang.go("#o-mat-khau-tl", mk)
            trang.go("#o-nhap-lai-mk", mk)
            trang.go("#o-ma-tl", (tmp_path / "ma_thiet_lap").read_text(encoding="utf-8").strip())
            trang.bam("document.getElementById('nut-thiet-lap')", mo_ta="Thiết lập quản trị viên trên Rust")
            trang.cho_san_sang(khi="location.pathname.endsWith('He-thong.dc.html')", mo_ta="Hệ thống mở dù danh mục trả 501")
            assert trang.js("fetch('api/tinh-nang').then(r => r.status)") == 501

            trang.cdp.goi("Network.clearBrowserCookies", {}, trang.s)
            trang.di(f"{goc}/Dang-nhap.dc.html")
            trang.go("#o-ten", ten)
            trang.go("#o-mat-khau", mk)
            trang.bam("document.getElementById('nut-dang-nhap')", mo_ta="Đăng nhập trên Rust")
            trang.cho_san_sang(khi="location.pathname.endsWith('He-thong.dc.html')")

            trang.di(f"{goc}/He-thong-Bao-mat.dc.html")
            assert trang.chu("#nhan-ten-nguoi-dung") == ten
            trang.bam("document.getElementById('nut-dang-xuat')", mo_ta="Đăng xuất trên Rust")
            trang.cho("location.pathname.endsWith('Dang-nhap.dc.html')")
            assert trang.js("fetch('api/toi').then(r => r.status)") == 401
        finally:
            if may_chu.poll() is None:
                may_chu.terminate()
                try:
                    may_chu.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    may_chu.kill()
