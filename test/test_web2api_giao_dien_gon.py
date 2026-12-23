"""Kiểm tĩnh & Node cho đợt làm gọn giao diện web2api (w2a-giao-dien-gon-1219).

Không cần Chrome: kiểm khung.css, khung.js, support.js, cấu trúc các trang web/*.dc.html,
cú pháp JS (`node --check`), và cân bằng thẻ `<x-dc>`/`<sc-if>`/`<sc-for>`.
"""

from __future__ import annotations

import json
import re
import shutil
import subprocess
import tempfile
from pathlib import Path

import pytest

GOC = Path(__file__).resolve().parent.parent
WEB = GOC / "web"
TRANG_DC = sorted(WEB.glob("*.dc.html"))
NODE = shutil.which("node")


def _trich_script(html: str) -> list[str]:
    return [m.group(1) for m in re.finditer(r"<script\b(?![^>]*\bsrc=)[^>]*>(.*?)</script>", html, re.S | re.I)]


def _kiem_can_bang_the(ma: str, tag: str) -> None:
    sau = 0
    for m in re.finditer(rf"<(/?){tag}\b[^>]*>", ma):
        sau += -1 if m.group(1) else 1
        assert sau >= 0, f"thẻ đóng </{tag}> thừa ở vị trí {m.start()}"
    assert sau == 0, f"thiếu thẻ đóng </{tag}> (còn {sau})"


def test_khung_css_chua_quy_tac_giao_dien_gon():
    css = (WEB / "khung.css").read_text(encoding="utf-8")
    assert ":root,.goc{" in css
    assert "max-width:880px" in css
    for lop in (".muc-gap", ".muc-gap-nut", ".giup", ".giup-nd", ".loi-tai", ".nhan-chua-co", ".tin"):
        assert lop in css, f"khung.css thiếu {lop}"
    assert "@media (pointer:coarse)" in css


@pytest.mark.skipif(not NODE, reason="cần Node")
def test_khung_js_ham_phan_loai_va_gop_loi():
    ma_khung = (WEB / "khung.js").read_text(encoding="utf-8")
    script = """
const assert = require('node:assert/strict');
const vm = require('node:vm');
const ctx = {
  window: {},
  localStorage: { removeItem() {}, length: 0, key() { return null; } },
  sessionStorage: { removeItem() {} },
  location: { href: 'http://localhost/', origin: 'http://localhost', pathname: '/' },
  URL, URLSearchParams, console, setTimeout, clearTimeout,
};
ctx.window = ctx;
vm.runInNewContext(process.argv[1], ctx);
const K = ctx.window.Khung;
assert.equal(typeof K.laChuaCo, 'function');
assert.equal(typeof K.tomTatLoi, 'function');
assert.equal(typeof K.gomLoi, 'function');
assert.equal(K.CHUA_CO_CHU, 'Chưa có trên bản này');
assert.equal(K.laChuaCo({ ma: 501, code: 'not_yet_ported' }), true);
assert.equal(K.laChuaCo({ ma: 501, code: 'other' }), false);
assert.equal(K.laChuaCo({ ma: 500, code: 'not_yet_ported' }), false);
assert.deepEqual(
  JSON.parse(JSON.stringify(K.tomTatLoi({ ma: 501, code: 'not_yet_ported', message: 'raw' }))),
  { chuaCo: true, tin: 'Chưa có trên bản này' }
);
assert.deepEqual(
  JSON.parse(JSON.stringify(K.tomTatLoi({ ma: 500, message: 'lỗi tạm' }))),
  { chuaCo: false, tin: 'lỗi tạm' }
);
assert.deepEqual(
  Array.from(K.gomLoi(['mất kết nối', '  mất kết nối  ', '', null, 'lỗi khác', 'mất kết nối'])),
  ['mất kết nối', 'lỗi khác']
);
"""
    subprocess.run(["node", "-e", script, ma_khung], check=True)


@pytest.mark.skipif(not NODE, reason="cần Node")
def test_support_js_giu_details_khong_dieu_khien_khi_va_dom():
    ma_sup = (WEB / "support.js").read_text(encoding="utf-8")
    m = re.search(r"function vaNut\(l, f, ctx\) \{.*?\n  \}", ma_sup, re.S)
    assert m, "không tìm thấy vaNut trong web/support.js"
    script = """
const assert = require('node:assert/strict');
const vm = require('node:vm');
const taoEl = (tag, attrs, dcOn) => {
  const m = new Map(Object.entries(attrs || {}));
  return {
    nodeName: tag.toUpperCase(),
    localName: tag.toLowerCase(),
    nodeType: 1,
    _dcOn: dcOn || {},
    get attributes() { return Array.from(m.entries()).map(([name, value]) => ({ name, value })); },
    getAttribute: (k) => (m.has(k) ? m.get(k) : null),
    setAttribute: (k, v) => m.set(k, String(v)),
    hasAttribute: (k) => m.has(k),
    removeAttribute: (k) => m.delete(k),
  };
};
const ctx = {
  ganSuKien() {}, vaCon() {}, dieuKhien() {},
  customElements: { get: () => undefined },
};
vm.runInNewContext(process.argv[1], ctx);
const l1 = taoEl('details', { open: '' }, {});
const f1 = taoEl('details', {}, {});
ctx.vaNut(l1, f1, { ham: [] });
assert.equal(l1.hasAttribute('open'), true, 'details không điều khiển phải giữ open');

const l2 = taoEl('details', { open: '' }, { toggle: () => {} });
const f2 = taoEl('details', {}, {});
ctx.vaNut(l2, f2, { ham: [] });
assert.equal(l2.hasAttribute('open'), false, 'details có onToggle phải theo khuôn mẫu');
"""
    subprocess.run(["node", "-e", script, m.group(0)], check=True)


def test_bao_mat_chuyen_the_hanh_dong_sang_dong_gap_va_dung_long_tab():
    html = (WEB / "He-thong-Bao-mat.dc.html").read_text(encoding="utf-8")
    giao_dien = html.split('<script type="text/x-dc"')[0]
    assert "neo cũ #khoa-module-" not in giao_dien
    assert "giao thức VNC" not in giao_dien
    assert 'data-mo-muc="khoa-dich-vu-ngoai"' in html
    assert 'data-mo-muc="mat-khau-xem-trinh-duyet"' in html
    assert 'id="vung-tab-con"' in html

    i_bm = html.index('<sc-if value="{{tabBaoMat}}">')
    i_dvn = html.index('id="khoa-dich-vu-ngoai"')
    i_vnc = html.index('id="mat-khau-xem-trinh-duyet"')
    assert i_bm < i_dvn < i_vnc, "cả #khoa-dich-vu-ngoai và #mat-khau-xem-trinh-duyet phải nằm trong tabBaoMat"

    # Vùng nội dung tabBaoMat phải đóng </sc-if> trước thẻ đóng </div> của #vung-tab-con.
    i_vung = html.index('<div id="vung-tab-con"')
    i_sau_tab_bm = html.index('</main>')
    vung = html[i_vung:i_sau_tab_bm]
    _kiem_can_bang_the(vung, "sc-if")
    _kiem_can_bang_the(vung, "div")


def test_tich_hop_dang_nhap_thiet_lap_tro_giup_da_lam_gon():
    tich_hop = (WEB / "He-thong-Tich-hop.dc.html").read_text(encoding="utf-8")
    assert "báo cáo NV39" not in tich_hop
    assert "#0B5A53" not in tich_hop.split("<x-dc>")[0]
    assert 'class="bn"' in tich_hop
    assert "K.taiTinhNang(" in tich_hop

    dang_nhap = (WEB / "Dang-nhap.dc.html").read_text(encoding="utf-8")
    assert 'class="goc hop-giua"' in dang_nhap
    assert "TOTP" not in dang_nhap.split("<script")[0]

    thiet_lap = (WEB / "Thiet-lap.dc.html").read_text(encoding="utf-8")
    assert 'class="goc hop-giua"' in thiet_lap
    assert 'class="giup"' in thiet_lap

    tro_giup = (WEB / "He-thong-Tro-giup.dc.html").read_text(encoding="utf-8")
    assert "chưa nằm trong main" not in tro_giup


@pytest.mark.skipif(not NODE, reason="cần Node")
@pytest.mark.parametrize("duong", sorted(WEB.glob("*.html")), ids=lambda p: p.name)
def test_cu_phap_js_va_the_can_bang_moi_trang(duong: Path):
    html = duong.read_text(encoding="utf-8")
    assert "document.cookie" not in html
    assert not re.search(r"\.innerHTML\s*=\s*(?!['\"]['\"])", html)
    assert not re.search(r"\s(onclick|onchange|oninput|onsubmit)\s*=", html)
    if duong.name.endswith(".dc.html"):
        _kiem_can_bang_the(html, "sc-if")
        _kiem_can_bang_the(html, "sc-for")
    for idx, ma in enumerate(_trich_script(html)):
        with tempfile.NamedTemporaryFile("w", suffix=".js", delete=False, encoding="utf-8") as tmp:
            tmp.write(ma)
            tmp_path = Path(tmp.name)
        try:
            subprocess.run(["node", "--check", str(tmp_path)], check=True, capture_output=True, text=True)
        finally:
            tmp_path.unlink(missing_ok=True)
