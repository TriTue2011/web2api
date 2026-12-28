"""Mức duyệt thiết bị trên trang Nhà — Chrome thật, máy chủ giả."""

from __future__ import annotations

import html
import json
import re
import shutil
import subprocess
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import urlsplit

import pytest

GOC = Path(__file__).resolve().parents[1]
WEB = GOC / "web"
CHROME = next((p for ten in ("google-chrome", "chromium", "chromium-browser", "google-chrome-stable")
               if (p := shutil.which(ten))), None)

pytestmark = pytest.mark.skipif(not CHROME, reason="Chưa có Chrome để thử giao diện")


def _thiet_bi(ma, ten, module="nha-thu"):
    return {
        "id": ma, "ten": ten, "module": module, "khu_vuc": "Khu thử",
        "tinh_nang": [{"hanh_dong": "bat_tat"}],
        "rui_ro_mac_dinh": "nguy_hiem", "rui_ro": "nguy_hiem",
        "cho_xac_nhan": False,
    }


# Chỉ giả phần nạp phiên và danh mục; dùng nguyên cách đọc thiết bị, vẽ và gửi của trang.
_KHOI_TAO = """
window.daNap = false;
window.tenDaChay = false;
Khung.khu.lamMoi = async (comp) => {
  const mucThu = (id, muc) => ({ id, ten: id, da_lien_ket: true, giao_dien: { khu: 'nha', muc, nhan: muc } });
  comp.setState({ nguoiDung: { vai: VAI_THU }, dangTai: false, mucId: MUC_THU,
    tn: { modules: [mucThu('mang-thu', 'mang'), mucThu('nha-thu', 'nha'), mucThu('trong-thu', 'trong')], tab: [] } });
  await Khung.khu.napDuLieu(comp);
  window.daNap = true;
};
"""

_THU = """
(async () => {
  const doi = (ms) => new Promise((xong) => setTimeout(xong, ms));
  const cho = async (doc) => {
    for (let i = 0; i < 200; i++) {
      const x = doc();
      if (x) return x;
      await doi(20);
    }
    throw new Error('Không thấy nội dung cần chờ: ' + doc);
  };
  const muc = () => document.querySelector('#muc-duyet-thiet-bi');
  const hop = () => muc()?.querySelector('[role="alertdialog"]');
  const nut = (goc, chu) => [...goc.querySelectorAll('button')].find(
    (x) => x.textContent.trim() === chu && !x.disabled);
  const bam = async (goc, chu) => {
    (await cho(() => goc() && nut(goc(), chu))).click();
    await doi(20);
  };
  const mo = async () => {
    await bam(muc, 'Mở ra');
    await cho(() => muc().querySelectorAll('input[type="checkbox"]').length === 2);
  };
  const chon = async (i) => {
    muc().querySelectorAll('input[type="checkbox"]')[i].click();
    await cho(() => muc().querySelectorAll('input[type="checkbox"]')[i].checked);
  };
  const nhan = 'Cho bật tắt không cần hỏi';
  const hoi = async () => {
    await bam(muc, nhan);
    await cho(hop);
    return [...hop().querySelectorAll('li')].map((x) => x.textContent.trim());
  };
  const gui = async () => {
    await bam(hop, nhan);
    await cho(() => !hop() && muc().querySelector('ul[role="status"] li'));
    return [...muc().querySelectorAll('ul[role="status"] li')].map((x) => x.textContent.trim());
  };
  const ketThuc = (kq) => {
    const o = document.createElement('pre');
    o.id = 'ket-qua-thu';
    o.textContent = JSON.stringify(kq);
    document.body.appendChild(o);
  };
  try {
    await cho(() => window.daNap);
    await doi(40);
    THAO_TAC_THU
  } catch (e) { ketThuc({ loi: e.message }); }
})();
"""


@pytest.fixture
def nha(tmp_path):
    ds = [_thiet_bi("thu-a", "Mẫu A"), _thiet_bi("thu-b", "Mẫu B")]
    luot = []
    cau_hinh = {"vai": "admin", "muc": "nha", "loi": None, "sau_xac_nhan": "nguy_hiem"}

    class MayChu(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def _tra(self, noi_dung, kieu="application/json", ma=200):
            if kieu == "application/json":
                noi_dung = json.dumps(noi_dung).encode()
            self.send_response(ma)
            self.send_header("Content-Type", kieu + "; charset=utf-8")
            self.send_header("Content-Length", str(len(noi_dung)))
            self.end_headers()
            self.wfile.write(noi_dung)

        def do_GET(self):
            duong = urlsplit(self.path).path
            if duong == "/Nha.dc.html":
                trang = (WEB / "Nha.dc.html").read_text(encoding="utf-8")
                trang = re.sub(r'<link[^>]+href="https://[^"]+"[^>]*>', "", trang)
                khoi_tao = _KHOI_TAO.replace("VAI_THU", json.dumps(cau_hinh["vai"])).replace("MUC_THU", json.dumps(cau_hinh["muc"]))
                trang = trang.replace('</head>', f'<script>{khoi_tao}</script></head>')
                thu = _THU.replace("THAO_TAC_THU", cau_hinh["thao_tac"])
                trang = trang.replace('</body>', f'<script>{thu}</script></body>')
                self._tra(trang.encode(), "text/html")
            elif duong == "/api/thiet-bi":
                self._tra({"thuc_the": ds})
            elif duong == "/api/phe-duyet":
                self._tra({"hang_cho": []})
            elif duong in ("/khung.js", "/support.js", "/khung.css"):
                kieu = "text/css" if duong.endswith(".css") else "text/javascript"
                self._tra((WEB / duong[1:]).read_bytes(), kieu)
            else:
                self._tra({}, ma=404)

        def _ghi(self):
            duong = urlsplit(self.path).path
            than = json.loads(self.rfile.read(int(self.headers.get("Content-Length", 0))) or b"{}")
            luot.append((self.command, duong, than))
            for e in ds:
                goc = "/api/thiet-bi/" + e["id"]
                if duong == goc + "/xac-nhan" and self.command == "POST":
                    e.update(cho_xac_nhan=False, rui_ro=cau_hinh["sau_xac_nhan"])
                    return self._tra({})
                if duong == goc + "/rui-ro" and self.command == "PUT":
                    if e["id"] == cau_hinh["loi"]:
                        return self._tra({"message": "Không lưu được mức duyệt."}, ma=409)
                    e["rui_ro"] = than.get("rui_ro")
                    return self._tra({})
            self._tra({}, ma=404)

        do_POST = _ghi
        do_PUT = _ghi

    def chay(thao_tac):
        cau_hinh["thao_tac"] = thao_tac
        with ThreadingHTTPServer(("localhost", 0), MayChu) as may:
            luong = threading.Thread(target=may.serve_forever, daemon=True)
            luong.start()
            try:
                kq = subprocess.run(
                    [CHROME, "--headless", "--no-sandbox", "--disable-gpu", "--disable-background-networking",
                     f"--user-data-dir={tmp_path / 'chrome'}", "--window-size=390,844",
                     "--virtual-time-budget=6000", "--dump-dom",
                     f"http://localhost:{may.server_port}/Nha.dc.html"],
                    capture_output=True, text=True, encoding="utf-8", timeout=30, check=True,
                )
            finally:
                may.shutdown()
                luong.join()
        tim = re.search(r'<pre id="ket-qua-thu">(.*?)</pre>', kq.stdout, re.S)
        assert tim, "Chrome chưa chạy xong bài thử trang Nhà"
        ket_qua = json.loads(html.unescape(tim.group(1)))
        assert "loi" not in ket_qua, ket_qua
        return ket_qua

    return ds, luot, cau_hinh, chay


def test_khach_khong_thay_muc_duyet(nha):
    _, luot, cau_hinh, chay = nha
    cau_hinh["vai"] = "guest"
    kq = chay("""
    ketThuc({ coMuc: !!muc(), coTieuDe: document.body.innerText.includes('Thiết bị phải duyệt') });
    """)
    assert kq == {"coMuc": False, "coTieuDe": False}
    assert luot == []


def test_chon_hai_thiet_bi_xac_nhan_gui_dung_hai_luot(nha):
    ds, luot, _, chay = nha
    kq = chay("""
    const thuGon = muc().querySelector('[aria-expanded]').getAttribute('aria-expanded');
    await mo();
    await chon(0);
    await chon(1);
    const ten = await hoi();
    const canhBao = hop().innerText.includes('Chỉ chọn khi chắc sau công tắc không phải bếp, bình nóng lạnh, khoá cửa hay máy bơm');
    const dong = await gui();
    await cho(() => [...muc().querySelectorAll('button')].filter((x) => x.textContent.trim() === 'Hỏi lại như cũ').length === 2);
    ketThuc({ thuGon, ten, canhBao, dong });
    """)
    assert kq["thuGon"] == "false"
    assert kq["ten"] == ["Mẫu A", "Mẫu B"]
    assert kq["canhBao"]
    assert kq["dong"] == [
        "Đã cho «Mẫu A» bật tắt không cần hỏi.",
        "Đã cho «Mẫu B» bật tắt không cần hỏi.",
    ]
    assert luot == [
        ("PUT", "/api/thiet-bi/thu-a/rui-ro", {"rui_ro": "ghi"}),
        ("PUT", "/api/thiet-bi/thu-b/rui-ro", {"rui_ro": "ghi"}),
    ]
    assert [e["rui_ro"] for e in ds] == ["ghi", "ghi"]


def test_dong_hop_khong_gui(nha):
    _, luot, _, chay = nha
    kq = chay("""
    await mo();
    await chon(0);
    const ten = await hoi();
    await bam(hop, 'Đóng');
    await cho(() => !hop());
    ketThuc({ ten, daDong: !hop() });
    """)
    assert kq == {"ten": ["Mẫu A"], "daDong": True}
    assert luot == []


def test_mot_thiet_bi_loi_van_doi_thiet_bi_sau(nha):
    ds, luot, cau_hinh, chay = nha
    cau_hinh["loi"] = "thu-a"
    kq = chay("""
    await mo();
    await chon(0);
    await chon(1);
    await hoi();
    const dong = await gui();
    await cho(() => nut(muc(), 'Hỏi lại như cũ'));
    ketThuc({ dong });
    """)
    assert kq["dong"] == [
        "Chưa đổi được «Mẫu A»: Không lưu được mức duyệt.",
        "Đã cho «Mẫu B» bật tắt không cần hỏi.",
    ]
    assert luot == [
        ("PUT", "/api/thiet-bi/thu-a/rui-ro", {"rui_ro": "ghi"}),
        ("PUT", "/api/thiet-bi/thu-b/rui-ro", {"rui_ro": "ghi"}),
    ]
    assert [e["rui_ro"] for e in ds] == ["nguy_hiem", "ghi"]


def test_ten_chua_the_anh_chi_hien_chu(nha):
    ds, _, _, chay = nha
    ten = '<img src="/anh-thu" onerror="window.tenDaChay=true">'
    ds[0]["ten"] = ten
    kq = chay("""
    await mo();
    await chon(0);
    const ten = await hoi();
    await doi(100);
    const coAnh = !!muc().querySelector('img');
    const dong = await gui();
    await cho(() => nut(muc(), 'Hỏi lại như cũ'));
    await doi(100);
    ketThuc({ ten, dong, coAnh: coAnh || !!muc().querySelector('img'), daChay: window.tenDaChay });
    """)
    assert kq["ten"] == [ten]
    assert kq["dong"] == [f"Đã cho «{ten}» bật tắt không cần hỏi."]
    assert not kq["coAnh"]
    assert not kq["daChay"]


def test_xac_nhan_xong_chi_doc_khong_bao_da_cho_bat_tat(nha):
    ds, luot, cau_hinh, chay = nha
    ds[0].update(cho_xac_nhan=True, bam_dinh_nghia="bam-thu")
    cau_hinh["sau_xac_nhan"] = "doc"
    kq = chay("""
    await mo();
    await chon(0);
    await hoi();
    const dong = await gui();
    await cho(() => muc().querySelectorAll('input[type="checkbox"]').length === 1);
    ketThuc({ dong, daHa: !!nut(muc(), 'Hỏi lại như cũ') });
    """)
    assert luot == [("POST", "/api/thiet-bi/thu-a/xac-nhan", {"bam_dinh_nghia": "bam-thu"})]
    assert ds[0]["rui_ro"] == "doc"
    assert kq["dong"] == ["Chưa đổi được «Mẫu A»: thiết bị chỉ cho đọc, không thể bật tắt."]
    assert not kq["daHa"]


@pytest.mark.parametrize(("muc", "ten"), [("nha", ["Mẫu A", "Mẫu B"]), ("mang", ["Mẫu Mạng"]), ("trong", None)])
def test_moi_muc_chi_hien_thiet_bi_cua_minh(nha, muc, ten):
    ds, _, cau_hinh, chay = nha
    ds.append(_thiet_bi("thu-mang", "Mẫu Mạng", "mang-thu"))
    ds.append(_thiet_bi("thu-cong-cu", "Công cụ ngoài khu Nhà", "cong-cu-thu"))
    cau_hinh["muc"] = muc
    kq = chay("""
    await doi(100);
    if (muc()) await bam(muc, 'Mở ra');
    ketThuc({ ten: muc() ? [...muc().querySelectorAll('label')].filter((x) => x.querySelector('input[type="checkbox"]')).map((x) => x.innerText.split(' · ')[0].trim()) : null });
    """)
    assert kq == {"ten": ten}
