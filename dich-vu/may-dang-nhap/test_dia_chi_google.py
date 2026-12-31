"""Nhận trang đăng nhập Google theo TÊN MÁY CHỦ và tự qua trang mời chào sau đăng nhập. Không ra Internet."""
from __future__ import annotations

import asyncio
import os
import sys

sys.path.insert(0, "/app" if os.path.isdir("/app/src") else os.path.dirname(os.path.abspath(__file__)))

import pytest  # noqa: E402

from src import auto_login as al  # noqa: E402

DICH = "https://accounts.google.com/ServiceLogin?continue=https%3A%2F%2Fgemini.google.com%2Fsignin"
MOI = "https://gds.google.com/web/pgc?authuser=0&continue="


class Trang:
    def __init__(self, url):
        self.url, self.di = url, []

    async def goto(self, url, **_):
        self.di.append(url)


class Ctx:
    def __init__(self, url):
        self.pages = [Trang(url)]

    async def cookies(self):
        return [{"name": "SID", "value": "x", "domain": ".google.com", "expires": -1}]


@pytest.mark.parametrize("url,xong", [
    (MOI + "https://accounts.google.com/ServiceLogin", True),
    ("https://gemini.google.com/app", True),
    ("https://accounts.google.com/v3/signin/challenge/pwd?TL=x", False),
    ("https://accounts.google.com/signin/oauth/id?authuser=0", True),
    ("https://accounts.google.com/signin/oauth/legacy/consent?as=x", True),
    ("https://accounts.google.com/signin/oauth/identifier?as=x", False),
])
def test_trang_phu_mang_dia_chi_dang_nhap_van_la_da_vao(url, xong):
    assert asyncio.run(al._already_logged_in(Ctx(url))) is xong


@pytest.mark.parametrize("url,di", [
    (MOI + "https%3A%2F%2Faccounts.google.com%2FServiceLogin%3Fcontinue%3Dhttps%253A%252F%252Fgemini.google.com%252Fsignin", [DICH]),
    (MOI + "https%3A%2F%2Fke-xau.example%2F", []),
    (MOI + "https%3A%2F%2Fgoogle.com.ke-xau.example%2F", []),
    ("https://gemini.google.com/app?continue=https%3A%2F%2Faccounts.google.com%2F", []),
])
def test_chi_di_tiep_toi_dich_cua_google(url, di):
    t = Trang(url)
    asyncio.run(al._qua_trang_moi_chao(t))
    assert t.di == di


@pytest.fixture
def flow(monkeypatch):
    from contextlib import asynccontextmanager
    from types import SimpleNamespace
    from unittest.mock import AsyncMock, MagicMock
    from src.solvers import flow_google as fg

    trang = MagicMock()
    trang.url = "https://labs.google/fx/vi/tools/flow/project/aaaa"
    trang.is_closed.return_value = False
    trang.goto = AsyncMock()
    trang.wait_for_function = AsyncMock()
    trang.wait_for_url = AsyncMock()
    trang.context.cookies = AsyncMock(return_value=[])
    trang.mouse.click = AsyncMock()
    trang.keyboard = AsyncMock()
    trang.content = AsyncMock(return_value="")
    trang.gui = 0
    trang.tai = []
    trang.gio = 1000.0
    trang.thong_bao = ""
    trang.model = "Nano Banana Pro"
    trang.chon = {"ty_le": "16:9", "so_luong": "x1"}
    trang.dat_so_luong_anh = True
    trang.ma_phan_hoi = []
    trang.anh_cu = "https://tep.example/cu"
    trang.anh_a = "https://tep.example/a"
    trang.anh_b = "https://tep.example/b"
    trang.du_lieu = {}
    trang.phan_hoi = []
    trang.khi_cho = []
    trang.tep = []
    trang.loi_khi_cho_tep = False
    trang.loi_kiem_chung = False
    trang.video = False
    trang.lan_doc_anh = 0
    nghe = {"request": [], "response": []}
    trang.on.side_effect = lambda ten, ham: nghe[ten].append(ham)
    trang.remove_listener.side_effect = lambda ten, ham: nghe[ten].remove(ham)

    async def phat(ten, doi_tuong):
        for ham in list(nghe[ten]):
            kq = ham(doi_tuong)
            if asyncio.iscoroutine(kq):
                await kq

    async def tra(req, than, ma=200):
        resp = SimpleNamespace(request=req, url=req.url, status=ma,
                               json=AsyncMock(return_value=than))
        await phat("response", resp)

    async def gui(*args, **kwargs):
        trang.gui += 1
        duong = ("video:batchAsyncGenerateVideoText" if trang.video
                 else "flowMedia:batchGenerateImages")
        req = SimpleNamespace(url=f"{fg.API_HOST}/v1/{duong}", method="POST")
        await phat("request", req)
        if trang.phan_hoi:
            ma = trang.ma_phan_hoi.pop(0) if trang.ma_phan_hoi else 200
            await tra(req, trang.phan_hoi.pop(0), ma)

    async def cho(giay):
        trang.gio += giay
        if trang.gui and trang.khi_cho:
            than = trang.khi_cho.pop(0)
            if than is not None:
                req = SimpleNamespace(url="https://labs.google/fx/api/trpc/media.poll",
                                      method="GET")
                await tra(req, than)

    async def doi(ms):
        await cho(ms / 1000)

    trang.wait_for_timeout = doi
    nut = MagicMock()
    nut.count = AsyncMock(return_value=1)
    nut.click = AsyncMock(side_effect=gui)
    o = MagicMock()
    o.count = AsyncMock(return_value=0)
    o.click = AsyncMock()
    o.get_attribute = AsyncMock(return_value="false")
    o.is_visible = AsyncMock(return_value=True)
    trang.locator.return_value.first = o
    trang.locator.return_value.last = nut

    @asynccontextmanager
    async def chon_tep(**kwargs):
        chon = AsyncMock()

        async def nap(duong):
            assert os.path.isfile(duong)
            trang.tep.append(duong)

        chon.set_files.side_effect = nap
        ket = asyncio.get_running_loop().create_future()
        ket.set_result(chon)
        yield SimpleNamespace(value=ket)

    trang.expect_file_chooser.side_effect = chon_tep

    async def doc(js, *args):
        if "debug_ce_count" in js:
            return {"found": True, "w": 400, "h": 100}
        if "submit.getAttribute" in js:
            return "false"
        if "return m ? m[0]" in js:
            return "16:9"
        if "replace(/arrow_drop_down/ig" in js:
            return trang.model
        if "const nhan = (chip?.innerText" in js:
            return trang.chon.get("so_luong", "")
        if "oNhap:" in js and "nutGui:" in js:
            return {"oNhap": True, "nutGui": False}
        if "const sel = '[role=" in js:
            if trang.thong_bao:
                trang.gio = 1082
            return trang.thong_bao
        if "querySelectorAll('img')" in js:
            trang.lan_doc_anh += 1
            if trang.lan_doc_anh == 1:
                return []
            if trang.lan_doc_anh == 2:
                return [trang.anh_cu]
            return [trang.anh_cu, trang.anh_a, trang.anh_b]
        if "fetch(url)" in js:
            src = args[0]
            trang.tai.append(src)
            gia_tri = trang.du_lieu[src].pop(0)
            if isinstance(gia_tri, Exception):
                raise gia_tri
            if gia_tri:
                return {"du_lieu": gia_tri, "mime": "image/png"}
            return None
        if "fetch(src)" in js:
            trang.tai.append(args[0])
            return "data:video/mp4;base64,YQ=="
        if "if (!chip) return false" in js:
            return True
        if "querySelectorAll('[aria-selected]')" in js:
            return True
        if "const ra = {}" in js:
            if trang.loi_kiem_chung:
                raise RuntimeError("Không đọc được bảng")
            return trang.chon
        if "return {ok: true}" in js:
            await gui()
            return {"ok": True}
        if "getAttribute('aria-selected') : null" in js:
            return "true"
        if "s.includes(ten)" in js and trang.loi_khi_cho_tep:
            raise RuntimeError("Trang đã đóng")
        if "return {x: r.x" in js:
            return {"x": 0, "y": 0, "w": 50, "h": 50}
        if "return [...new Set" in js:
            return []
        if "return btn ? btn.getAttribute" in js:
            return False
        if "getUserProfile" in js:
            return 10
        return False

    trang.evaluate = AsyncMock(side_effect=doc)

    @asynccontextmanager
    async def mo(*args, **kwargs):
        yield trang

    monkeypatch.setattr(fg.pool, "page", mo)
    monkeypatch.setattr(fg, "_prime_flow_session", AsyncMock())
    monkeypatch.setattr(fg, "_get_recaptcha_token", AsyncMock(return_value=("gia", "gia")))
    async def dat_muc(page, nhan, muc):
        if muc == "count":
            if not trang.dat_so_luong_anh:
                return False
            trang.chon["so_luong"] = nhan
        return True

    monkeypatch.setattr(fg, "_set_dropdown", dat_muc)
    monkeypatch.setattr(fg, "time", SimpleNamespace(time=lambda: trang.gio))
    monkeypatch.setattr(asyncio, "sleep", cho)

    async def tao_anh(count=2):
        return await fg.generate_image(project_id="aaaa", prompt="hình giả", count=count)

    async def tao_video(**kwargs):
        trang.video = True
        if trang.model == "Nano Banana Pro":
            trang.model = "Veo 3.1 - Lite"
        return await fg.flow_generate_video(project_id="aaaa", prompt="cảnh giả", **kwargs)

    trang.tao_anh = tao_anh
    trang.tao_video = tao_video
    return trang


def _media_anh(ma, url):
    return {"name": ma, "image": {"generatedImage": {"fifeUrl": url}}}


def test_flow_giu_anh_da_tai_khi_thu_lai(flow):
    flow.phan_hoi = [{"media": [_media_anh("a", flow.anh_a), _media_anh("b", flow.anh_b)]}]
    flow.du_lieu = {
        flow.anh_a: ["data:image/png;base64,YQ==", None],
        flow.anh_b: [RuntimeError("Tải lỗi"), "data:image/png;base64,Yg=="],
    }
    kq = asyncio.run(flow.tao_anh())
    assert [anh["url"] for anh in kq["images"]] == [
        "data:image/png;base64,YQ==", "data:image/png;base64,Yg=="]
    assert flow.tai == [flow.anh_a, flow.anh_b, flow.anh_b]
    assert flow.gui == 1


def test_flow_anh_dau_cham_khong_lam_mat_anh_da_san(flow, monkeypatch):
    cho_that = asyncio.wait_for

    async def cho(viec, giay):
        try:
            return await cho_that(viec, None)
        except asyncio.TimeoutError:
            flow.gio += giay
            raise

    monkeypatch.setattr(asyncio, "wait_for", cho)
    flow.phan_hoi = [{"media": [_media_anh("a", flow.anh_a), _media_anh("b", flow.anh_b)]}]
    flow.du_lieu = {
        flow.anh_a: [asyncio.TimeoutError(), "data:image/png;base64,YQ=="],
        flow.anh_b: ["data:image/png;base64,Yg=="],
    }
    kq = asyncio.run(flow.tao_anh())
    assert [anh["url"] for anh in kq["images"]] == [
        "data:image/png;base64,YQ==", "data:image/png;base64,Yg=="]
    assert flow.tai == [flow.anh_a, flow.anh_b, flow.anh_a]


def test_flow_bo_anh_cu_hien_muon_va_gom_du_media(flow):
    flow.phan_hoi = [{"media": [{"name": "a"}, {"name": "b"}]}]
    flow.khi_cho = [
        {"media": [_media_anh("cu", flow.anh_cu)]},
        {"media": [_media_anh("a", flow.anh_a)]},
        {"media": [_media_anh("b", flow.anh_b)]},
    ]
    flow.du_lieu = {
        flow.anh_cu: ["data:image/png;base64,Yw=="],
        flow.anh_a: ["data:image/png;base64,YQ=="],
        flow.anh_b: ["data:image/png;base64,Yg=="],
    }
    kq = asyncio.run(flow.tao_anh())
    assert [anh["url"] for anh in kq["images"]] == [
        "data:image/png;base64,YQ==", "data:image/png;base64,Yg=="]
    assert flow.tai == [flow.anh_a, flow.anh_b]
    assert flow.gui == 1


@pytest.mark.parametrize("co_media_b", [False, True])
def test_flow_khong_bao_thanh_cong_khi_thieu_anh(flow, co_media_b):
    media = [_media_anh("a", flow.anh_a)]
    if co_media_b:
        media.append(_media_anh("b", flow.anh_b))
    flow.phan_hoi = [{"media": media}]
    flow.du_lieu = {
        flow.anh_a: ["data:image/png;base64,YQ=="],
        flow.anh_b: [None, None, None],
    }
    with pytest.raises(RuntimeError, match="1/2 ảnh hợp lệ"):
        asyncio.run(flow.tao_anh())
    assert flow.gui == 1
    assert flow.tai.count(flow.anh_a) == 1


@pytest.mark.parametrize("dang_chon", ["x1", ""])
def test_flow_khong_gui_anh_khi_khong_xac_minh_duoc_so_luong(flow, dang_chon):
    flow.dat_so_luong_anh = False
    flow.chon["so_luong"] = dang_chon
    with pytest.raises(RuntimeError, match="số lượng 4 ảnh"):
        asyncio.run(flow.tao_anh(count=4))
    assert flow.gui == 0


def test_flow_khong_gui_anh_khi_da_bam_nhung_model_rong(flow):
    flow.model = ""
    with pytest.raises(RuntimeError, match="không đọc được model đang chọn"):
        asyncio.run(flow.tao_anh())
    assert flow.gui == 0


def test_flow_van_gui_anh_khi_khong_doc_duoc_ty_le(flow, caplog):
    doc = flow.evaluate.side_effect

    async def doc_thieu_ty_le(js, *args):
        if "return m ? m[0]" in js:
            return ""
        return await doc(js, *args)

    flow.evaluate.side_effect = doc_thieu_ty_le
    flow.phan_hoi = [{"media": [_media_anh("a", flow.anh_a)]}]
    flow.du_lieu = {flow.anh_a: ["data:image/png;base64,YQ=="]}
    with caplog.at_level("WARNING"):
        kq = asyncio.run(flow.tao_anh(count=1))
    assert "không đọc được tỷ lệ đang chọn" in caplog.text
    assert flow.gui == 1
    assert len(kq["images"]) == 1


def test_flow_nhan_nhan_x1_khi_xin_mot_anh(flow):
    flow.dat_so_luong_anh = False
    flow.chon["so_luong"] = "x1"
    flow.phan_hoi = [{"media": [_media_anh("a", flow.anh_a)]}]
    flow.du_lieu = {flow.anh_a: ["data:image/png;base64,YQ=="]}
    kq = asyncio.run(flow.tao_anh(count=1))
    assert len(kq["images"]) == 1
    assert flow.gui == 1


def test_flow_kiem_lai_so_luong_anh_sau_khi_mo_lai_du_an(flow):
    flow.phan_hoi = [{}]
    flow.ma_phan_hoi = [403]

    async def mo_lai(*args, **kwargs):
        if flow.gui:
            flow.chon["so_luong"] = "x1"

    flow.goto.side_effect = mo_lai
    with pytest.raises(RuntimeError, match="số lượng 4 ảnh"):
        asyncio.run(flow.tao_anh(count=4))
    assert flow.gui == 1


@pytest.mark.parametrize("muc,loi", [
    ("model", "Flow đang để model"),
    ("ty_le", "Flow đang để khung hình"),
])
def test_flow_kiem_lai_model_va_ty_le_anh_sau_khi_mo_lai_du_an(flow, muc, loi):
    flow.phan_hoi = [{}]
    flow.ma_phan_hoi = [403]
    doc = flow.evaluate.side_effect

    async def mo_lai(*args, **kwargs):
        if flow.gui:
            if muc == "model":
                flow.model = "Nano Banana 2"
            else:
                flow.chon["ty_le"] = "9:16"

    async def doc_lai(js, *args):
        if "return m ? m[0]" in js:
            return flow.chon["ty_le"]
        return await doc(js, *args)

    flow.goto.side_effect = mo_lai
    flow.evaluate.side_effect = doc_lai
    with pytest.raises(RuntimeError, match=loi):
        asyncio.run(flow.tao_anh())
    assert flow.goto.await_count == 2
    assert flow.gui == 1


def test_flow_giu_nguyen_loi_han_muc_khi_sap_het_gio(flow):
    flow.thong_bao = "Daily quota limit reached"
    with pytest.raises(RuntimeError, match="hạn mức") as loi:
        asyncio.run(flow.tao_anh(count=1))
    assert "không còn đủ thời gian" not in str(loi.value)
    assert flow.gui == 1


def test_flow_don_tep_khi_trang_dong_luc_cho_tai_len(flow):
    flow.loi_khi_cho_tep = True
    with pytest.raises(RuntimeError, match="Trang đã đóng"):
        asyncio.run(flow.tao_video(image_b64="data:image/png;base64,YQ=="))
    assert len(flow.tep) == 1
    assert not os.path.exists(flow.tep[0])
    assert flow.gui == 0


@pytest.mark.parametrize("loi", ["model", "kiem_chung"])
def test_flow_khong_gui_video_khi_khong_kiem_chung_duoc(flow, loi):
    if loi == "model":
        flow.model = ""
    else:
        flow.loi_kiem_chung = True
    kq = asyncio.run(flow.tao_video())
    assert kq["state"] == "failed"
    assert kq["error_code"] == ("model_unverified" if loi == "model" else "settings_mismatch")
    assert flow.gui == 0


def _chay_js_video(js, moi_truong):
    import json
    import subprocess
    from pathlib import Path
    import playwright

    node = Path(playwright.__file__).parent / "driver" / ("node.exe" if os.name == "nt" else "node")
    ma = moi_truong + "\nPromise.resolve((" + js + ")()).then(kq => console.log(JSON.stringify(kq)));"
    return json.loads(subprocess.check_output([str(node), "-e", ma], text=True))


@pytest.mark.parametrize("chon,chip,nut_xo,ty_le,so_lan_gui", [
    ("", "Video · 8s|crop_16_9|x1", "", "16:9", 1),
    ("", "Video · 8s|crop_9_16|x1", "", "16:9", 0),
    ("", "Video · 8s|crop_square|x1", "", "1:1", 1),
    ("", "Video · 8s|crop_free|x1", "", "16:9", 0),
    ("", "Video · 8s|crop_free|x1", "9 : 16\narrow_drop_down", "9:16", 1),
    ("", "Video · 8s|crop_free|x1", "9:16\narrow_drop_down", "16:9", 0),
    ("9:16", "Video · 8s|crop_16_9|x1", "", "16:9", 0),
    ("crop_16_9\n16:9", "Video · 8s|crop_9_16|x1", "", "16:9", 1),
])
def test_flow_video_doc_ty_le_dang_hien_truoc_khi_gui(flow, chon, chip, nut_xo, ty_le, so_lan_gui):
    import json

    dom = "const [chon, chip, nutXo] = " + json.dumps([chon, chip, nut_xo]) + ";\n" + """
        const nut = (innerText, hien = true) => ({
            innerText, getClientRects: () => hien ? [{}] : [],
        });
        const document = {
            querySelectorAll: sel => {
                if (sel === '[aria-selected=true]')
                    return [nut('x1'), nut(chon), nut('1:1', false)];
                if (sel === 'button[aria-haspopup=menu]')
                    return [nut('Tùy chọn'), nut('crop_1_1', false), nut(chip)];
                return [nut('1:1 arrow_drop_down', false), nut('Veo arrow_drop_down'), nut(nutXo)];
            },
        };
    """
    doc = flow.evaluate.side_effect

    async def doc_dom(js, *args):
        if "const ra = {}" in js:
            return _chay_js_video(js, dom)
        return await doc(js, *args)

    flow.evaluate.side_effect = doc_dom
    flow.phan_hoi = [{"media": [{"name": "a", "video": {"fifeUrl": flow.anh_a}}]}]
    kq = asyncio.run(flow.tao_video(aspect_ratio=ty_le))
    assert flow.gui == so_lan_gui
    if so_lan_gui:
        assert kq["data"][0]["url"] == flow.anh_a
    else:
        assert kq["error_code"] == "settings_mismatch"
        assert "ty_le" in kq["error"]


def test_flow_video_bam_dung_chip_khi_co_nhan_veo_cu_va_chua_co_nut_gui(flow):
    import json
    import subprocess
    from pathlib import Path
    import playwright

    # Chạy mã tìm nút thật trên DOM giả bằng Node đi kèm Playwright.
    node = Path(playwright.__file__).parent / "driver" / ("node.exe" if os.name == "nt" else "node")
    dom = """
        const nut = (innerText, x) => ({
            innerText, textContent: innerText,
            getClientRects: () => [{}],
            getBoundingClientRect: () => ({x, y: 0, width: 40, height: 20}),
        });
        const cu = nut('Veo 3.1 - Quality', 0);
        const chip = nut(video ? 'Video · 8s|crop_16_9|x1' : 'Nano Banana 2|crop_16_9|x1', 100);
        const tab = nut('videocam Video', 200);
        const document = {
            querySelectorAll: sel => sel === 'button[aria-haspopup=menu]'
                ? [chip] : (mo ? [cu, chip, tab] : [cu, chip]),
        };
        chip.parentElement = document;
    """
    doc = flow.evaluate.side_effect
    bam = []
    mo = False
    video = False

    async def doc_dom(js, *args):
        if "if (!chip) return false" in js or "const chip_cai" in js or "const vt = ds.find" in js:
            ma = (f"const mo = {json.dumps(mo)}, video = {json.dumps(video)};\n"
                  + dom + "\nconsole.log(JSON.stringify((" + js + ")()));")
            return json.loads(subprocess.check_output([str(node), "-e", ma], text=True))
        return await doc(js, *args)

    async def bam_chuot(x, y):
        nonlocal mo, video
        if not video:
            bam.append((x, y))
            if (x, y) == (120, 10):
                mo = True
            elif mo and (x, y) == (220, 10):
                video = True

    flow.evaluate.side_effect = doc_dom
    flow.mouse.click.side_effect = bam_chuot
    flow.phan_hoi = [{"media": [{"name": "a", "video": {"fifeUrl": flow.anh_a}}]}]
    kq = asyncio.run(flow.tao_video())
    assert bam == [(120, 10), (220, 10)]
    assert video
    assert flow.gui == 1
    assert kq["data"][0]["url"] == flow.anh_a


def test_flow_video_chi_tai_dung_hai_tac_vu_vua_gui(flow, caplog):
    flow.chon["so_luong"] = "x2"
    flow.phan_hoi = [{"operations": [
        {"operation": {"name": "tac-vu-a"}},
        {"operation": {"name": "tac-vu-b"}},
    ], "remainingCredits": 10}]

    def video(ma, url):
        return {"operation": {"name": ma, "metadata": {"video": {"fifeUrl": url}}}}

    flow.khi_cho = [
        {"operations": [video("tac-vu-cu", flow.anh_cu)]},
        {"operations": [video("tac-vu-a", flow.anh_a)]},
        {"operations": [video("tac-vu-b", flow.anh_b)]},
    ]
    with caplog.at_level("INFO"):
        asyncio.run(flow.tao_video(count=2))
    assert flow.tai == [flow.anh_a, flow.anh_b]
    assert flow.gui == 1
    assert "tep.example" not in caplog.text
    assert "cảnh giả" not in caplog.text


def test_flow_video_nhan_gcs_uri_dung_tac_vu(flow):
    flow.phan_hoi = [{"operations": [{"operation": {"name": "tac-vu-a"}}]}]
    flow.khi_cho = [
        {"operations": [{"operation": {"name": "tac-vu-cu",
            "metadata": {"video": {"gcsUri": flow.anh_cu}}}}]},
        {"operations": [{"operation": {"name": "tac-vu-a",
            "metadata": {"video": {"gcsUri": flow.anh_a}}}}]},
    ]
    kq = asyncio.run(flow.tao_video(count=1))
    assert flow.tai == [flow.anh_a]
    assert kq["data"][0]["url"] == flow.anh_a
    assert flow.gui == 1


def test_flow_video_nhan_ma_media_tu_workflow_khi_tao(flow):
    flow.phan_hoi = [{"workflows": [
        {"name": "luong-a", "metadata": {"primaryMediaId": "a"}},
    ]}]
    flow.khi_cho = [
        {"media": [{"name": "luong-a", "video": {"fifeUrl": flow.anh_cu}}]},
        {"operations": [{"name": "a", "video": {"fifeUrl": flow.anh_cu}}]},
        {"media": [{"name": "a", "video": {"fifeUrl": flow.anh_a}}]},
    ]
    kq = asyncio.run(flow.tao_video())
    assert flow.tai == [flow.anh_a]
    assert kq["data"][0]["url"] == flow.anh_a
    assert flow.gui == 1


def test_flow_video_doi_ma_da_xong_lay_link_tren_cung_trang(flow):
    from src.solvers.flow_rest import _JS_LINK_MEDIA

    flow.phan_hoi = [{"workflows": [
        {"name": "luong-a", "metadata": {"primaryMediaId": "a"}},
    ]}]

    def media(ma, trang_thai):
        return {"name": ma, "mediaMetadata": {"mediaStatus": {
            "mediaGenerationStatus": trang_thai}}, "video": {"generatedVideo": {}}}

    flow.khi_cho = [
        {"media": [media("cu", "MEDIA_GENERATION_STATUS_SUCCESSFUL"),
                   media("a", "MEDIA_GENERATION_STATUS_PROCESSING")]},
        {"media": [media("a", "MEDIA_GENERATION_STATUS_SUCCESSFUL")]},
    ]
    doc = flow.evaluate.side_effect
    doi = []

    async def doc_link(js, *args):
        if js == _JS_LINK_MEDIA:
            doi.append((list(args[0]), len(flow.khi_cho)))
            return {"a": None if len(doi) == 1 else flow.anh_a, "cu": flow.anh_cu}
        return await doc(js, *args)

    flow.evaluate.side_effect = doc_link
    kq = asyncio.run(flow.tao_video())
    assert doi == [(["a"], 0), (["a"], 0)]
    assert flow.tai == [flow.anh_a]
    assert kq["data"][0]["url"] == flow.anh_a
    assert kq["data"][0]["b64_json"] == "data:video/mp4;base64,YQ=="
    assert flow.gui == 1


def test_flow_video_nhan_ma_tac_vu_truc_tiep_khi_tao(flow):
    flow.phan_hoi = [{"operations": [{"name": "tac-vu-a"}]}]
    flow.khi_cho = [
        {"media": [{"name": "tac-vu-a", "video": {"fifeUrl": flow.anh_cu}}]},
        {"operations": [{"operation": {"name": "tac-vu-a",
            "metadata": {"video": {"fifeUrl": flow.anh_a}}}}]},
    ]
    kq = asyncio.run(flow.tao_video())
    assert flow.tai == [flow.anh_a]
    assert kq["data"][0]["metadata"]["operation_name"] == "tac-vu-a"
    assert flow.gui == 1


def test_flow_video_nho_ma_media_khi_tra_dung_tac_vu(flow):
    flow.phan_hoi = [{"operations": [{"name": "tac-vu-a"}]}]
    flow.khi_cho = [
        {"operations": [
            {"operation": {"name": "tac-vu-cu"}, "mediaId": "cu"},
            {"operation": {"name": "tac-vu-a"}, "mediaId": "a"},
        ]},
        {"media": [{"name": "cu", "video": {"fifeUrl": flow.anh_cu}}]},
        {"operations": [{"name": "a", "video": {"fifeUrl": flow.anh_cu}}]},
        {"media": [{"name": "a", "video": {"fifeUrl": flow.anh_a}}]},
    ]
    kq = asyncio.run(flow.tao_video())
    assert flow.tai == [flow.anh_a]
    assert kq["data"][0]["metadata"]["operation_name"] == "tac-vu-a"
    assert flow.gui == 1


def test_flow_video_giu_ma_tung_tac_vu_khi_tra_ve_dao_thu_tu(flow):
    flow.chon["so_luong"] = "x2"
    flow.phan_hoi = [{"operations": [
        {"operation": {"name": "tac-vu-a", "metadata": {"mediaId": "a"}}},
        {"operation": {"name": "tac-vu-b", "metadata": {"mediaId": "b"}}},
    ]}]
    flow.khi_cho = [
        {"media": [{"name": "b", "video": {"fifeUrl": flow.anh_b}}]},
        {"media": [{"name": "a", "video": {"fifeUrl": flow.anh_a}}]},
    ]
    kq = asyncio.run(flow.tao_video(count=2))
    assert [(v["url"], v["metadata"]["operation_name"]) for v in kq["data"]] == [
        (flow.anh_b, "tac-vu-b"), (flow.anh_a, "tac-vu-a")]
    assert flow.gui == 1


def test_flow_video_vua_tai_vua_nhan_video_trong_30_giay_cuoi(flow, monkeypatch):
    flow.chon["so_luong"] = "x2"
    flow.phan_hoi = [{"media": [{"name": "a"}, {"name": "b"}]}]
    flow.khi_cho = [
        {"media": [{"name": "a", "video": {"fifeUrl": flow.anh_a}}]},
        {"media": [{"name": "b", "video": {"fifeUrl": flow.anh_b}}]},
    ]
    cho = asyncio.sleep
    moc = [1270, 1280]
    dang_tai = asyncio.Event()
    doc = flow.evaluate.side_effect

    async def doc_video(js, *args):
        if "fetch(src)" in js and args[0] == flow.anh_a:
            dang_tai.set()
        return await doc(js, *args)

    async def cho_video(giay):
        if flow.gui and moc:
            if len(moc) == 1:
                await asyncio.wait_for(dang_tai.wait(), 1)
            giay = moc.pop(0) - flow.gio
        await cho(giay)

    flow.evaluate.side_effect = doc_video
    monkeypatch.setattr(asyncio, "sleep", cho_video)
    kq = asyncio.run(flow.tao_video(count=2, timeout=300))
    assert flow.tai == [flow.anh_a, flow.anh_b]
    assert [v["url"] for v in kq["data"]] == [flow.anh_a, flow.anh_b]
    assert all(v["metadata"]["count_returned"] == 2 for v in kq["data"])
    assert flow.gio <= 1300
    assert flow.gui == 1


def test_flow_video_het_han_khong_gui_lai(flow):
    flow.phan_hoi = [{"media": [{"name": "dang-tao"}]}]
    with pytest.raises(RuntimeError, match="không gửi lại"):
        asyncio.run(flow.tao_video(timeout=60))
    assert flow.gui == 1
    assert flow.gio <= 1060


def test_flow_video_het_han_that_khi_dang_cho(flow, monkeypatch):
    from src.solvers import flow_google as fg

    flow.phan_hoi = [{"media": [{"name": "dang-tao"}]}]
    tao_han = asyncio.timeout
    han = None

    def dat_han(giay):
        nonlocal han
        han = tao_han(giay)
        return han

    async def cho(giay):
        if flow.gui:
            # Hết hạn bằng đồng hồ của vòng lặp, không tăng giờ giả.
            han.reschedule(asyncio.get_running_loop().time())
            await asyncio.Event().wait()

    monkeypatch.setattr(fg.asyncio, "timeout", dat_han)
    monkeypatch.setattr(fg.asyncio, "sleep", cho)
    with pytest.raises(RuntimeError, match="không gửi lại"):
        asyncio.run(flow.tao_video(timeout=60))
    assert han.expired()
    assert flow.gui == 1


def test_flow_video_het_han_sau_khi_bam_truoc_khi_nhan_xac_nhan(flow, monkeypatch):
    tao_han = asyncio.timeout
    han = None
    doc = flow.evaluate.side_effect

    def dat_han(giay):
        nonlocal han
        han = tao_han(giay)
        return han

    async def doc_cham(js, *args):
        ket = await doc(js, *args)
        if "return {ok: true}" in js:
            han.reschedule(asyncio.get_running_loop().time())
            await asyncio.Event().wait()
        return ket

    monkeypatch.setattr(asyncio, "timeout", dat_han)
    flow.evaluate.side_effect = doc_cham
    with pytest.raises(RuntimeError, match="không gửi lại") as loi:
        asyncio.run(flow.tao_video(timeout=60))
    assert "chưa bấm Tạo" not in str(loi.value)
    assert han.expired()
    assert flow.gui == 1


def test_flow_video_giu_du_lieu_khi_het_han_tra_so_du(flow, monkeypatch):
    flow.phan_hoi = [{"media": [{"name": "a", "video": {"fifeUrl": flow.anh_a}}]}]
    tao_han = asyncio.timeout
    han = None
    doc = flow.evaluate.side_effect

    def dat_han(giay):
        nonlocal han
        han = tao_han(giay)
        return han

    async def doc_cham(js, *args):
        if "getUserProfile" in js:
            han.reschedule(asyncio.get_running_loop().time())
            await asyncio.Event().wait()
        return await doc(js, *args)

    monkeypatch.setattr(asyncio, "timeout", dat_han)
    flow.evaluate.side_effect = doc_cham
    kq = asyncio.run(flow.tao_video(timeout=60))
    assert han.expired()
    assert flow.gui == 1
    assert flow.tai == [flow.anh_a]
    assert kq["data"][0]["b64_json"] == "data:video/mp4;base64,YQ=="
    assert kq["data"][0]["metadata"]["remainingCredits"] is None


@pytest.mark.parametrize("nhan,hop_le", [
    (b"ftypisom", True),
    (b"ftypmp42", True),
    (b"loi-isom", False),
    (b"ftypavif", False),
])
def test_flow_video_kiem_dau_mp4_khi_mime_nhi_phan(flow, nhan, hop_le):
    import base64
    import json

    # Hộp ftyp dài 20 byte, tiếp theo là hộp dữ liệu mdat.
    tep = b"\x00\x00\x00\x14" + nhan + b"\x00\x00\x00\x00isom\x00\x00\x00\x0cmdatabcd"
    ma_hoa = base64.b64encode(tep).decode()
    moi_truong = "const tep = Buffer.from(" + json.dumps(ma_hoa) + ", 'base64');\n" + """
        const fetch = async () => ({
            ok: true,
            blob: async () => new Blob([tep], {type: 'application/octet-stream'}),
        });
        class FileReader {
            async readAsDataURL(blob) {
                const duLieu = Buffer.from(await blob.arrayBuffer()).toString('base64');
                this.result = `data:${blob.type};base64,${duLieu}`;
                this.onloadend();
            }
        }
    """
    doc = flow.evaluate.side_effect

    async def doc_tep(js, *args):
        if "fetch(src)" in js:
            flow.tai.append(args[0])
            return _chay_js_video(js, moi_truong)
        return await doc(js, *args)

    flow.evaluate.side_effect = doc_tep
    flow.phan_hoi = [{"media": [{"name": "a", "video": {"fifeUrl": flow.anh_a}}]}]
    if hop_le:
        kq = asyncio.run(flow.tao_video())
        assert kq["data"][0]["b64_json"] == "data:video/mp4;base64," + ma_hoa
    else:
        with pytest.raises(RuntimeError, match="không tải được dữ liệu video hợp lệ"):
            asyncio.run(flow.tao_video())
    assert flow.tai == [flow.anh_a]
    assert flow.gui == 1


def test_flow_video_giu_video_dau_khi_het_han_tai_video_thu_hai(flow, monkeypatch):
    flow.chon["so_luong"] = "x2"
    flow.phan_hoi = [{"operations": [
        {"operation": {"name": "tac-vu-a", "metadata": {"video": {"fifeUrl": flow.anh_a}}}},
        {"operation": {"name": "tac-vu-b", "metadata": {"video": {"fifeUrl": flow.anh_b}}}},
    ], "remainingCredits": 10}]
    tao_han = asyncio.timeout
    han = None
    doc = flow.evaluate.side_effect

    def dat_han(giay):
        nonlocal han
        han = tao_han(giay)
        return han

    async def doc_cham(js, *args):
        if "fetch(src)" in js and args[0] == flow.anh_b:
            flow.tai.append(args[0])
            han.reschedule(asyncio.get_running_loop().time())
            await asyncio.Event().wait()
        return await doc(js, *args)

    monkeypatch.setattr(asyncio, "timeout", dat_han)
    flow.evaluate.side_effect = doc_cham
    kq = asyncio.run(flow.tao_video(count=2, timeout=60))
    assert han.expired()
    assert flow.gui == 1
    assert flow.tai == [flow.anh_a, flow.anh_b]
    assert len(kq["data"]) == 1
    video = kq["data"][0]
    assert video["url"] == flow.anh_a
    assert video["b64_json"] == "data:video/mp4;base64,YQ=="
    assert video["metadata"]["operation_name"] == "tac-vu-a"
    assert video["metadata"]["count_requested"] == 2
    assert video["metadata"]["count_returned"] == 1
    assert video["metadata"]["remainingCredits"] == 10


def test_flow_video_giu_video_thu_hai_khi_het_han_tai_video_dau(flow, monkeypatch):
    flow.chon["so_luong"] = "x2"
    flow.phan_hoi = [{"operations": [
        {"operation": {"name": "tac-vu-a", "metadata": {"video": {"fifeUrl": flow.anh_a}}}},
        {"operation": {"name": "tac-vu-b", "metadata": {"video": {"fifeUrl": flow.anh_b}}}},
    ], "remainingCredits": 10}]
    tao_han = asyncio.timeout
    han = None
    doc = flow.evaluate.side_effect
    dang_tai_dau = asyncio.Event()
    xong_thu_hai = asyncio.Event()
    da_huy_dau = asyncio.Event()

    def dat_han(giay):
        nonlocal han
        han = tao_han(giay)
        return han

    async def doc_cham(js, *args):
        if "fetch(src)" not in js:
            return await doc(js, *args)
        if args[0] == flow.anh_a:
            flow.tai.append(args[0])
            dang_tai_dau.set()
            try:
                await xong_thu_hai.wait()
                han.reschedule(asyncio.get_running_loop().time())
                await asyncio.Event().wait()
            except asyncio.CancelledError:
                da_huy_dau.set()
                raise
        await dang_tai_dau.wait()
        flow.tai.append(args[0])
        xong_thu_hai.set()
        return "data:video/mp4;base64,Yg=="

    monkeypatch.setattr(asyncio, "timeout", dat_han)
    flow.evaluate.side_effect = doc_cham
    kq = asyncio.run(asyncio.wait_for(flow.tao_video(count=2, timeout=60), 5))
    assert han.expired()
    assert da_huy_dau.is_set()
    assert flow.gui == 1
    assert flow.tai == [flow.anh_a, flow.anh_b]
    assert len(kq["data"]) == 1
    video = kq["data"][0]
    assert video["url"] == flow.anh_b
    assert video["b64_json"] == "data:video/mp4;base64,Yg=="
    assert video["metadata"]["operation_name"] == "tac-vu-b"
    assert video["metadata"]["count_requested"] == 2
    assert video["metadata"]["count_returned"] == 1
    assert video["metadata"]["remainingCredits"] == 10


def test_flow_video_huy_khi_dang_tai_anh_khong_de_lai_tep(flow, monkeypatch, tmp_path):
    import tempfile
    import threading
    import httpx
    from unittest.mock import Mock

    monkeypatch.setattr(tempfile, "tempdir", str(tmp_path))
    cho_tai = threading.Event()
    phan_hoi = Mock(content=b"anh-gia")

    async def thu():
        vong = asyncio.get_running_loop()
        dang_tai = asyncio.Event()

        async def tai(client, url):
            dang_tai.set()
            await asyncio.Event().wait()

        def tai_dong_bo(client, url):
            # Bản cũ vẫn ghi tệp trong luồng nền sau khi lượt tạo bị hủy.
            vong.call_soon_threadsafe(dang_tai.set)
            cho_tai.wait(5)
            return phan_hoi

        monkeypatch.setattr(httpx.AsyncClient, "get", tai)
        monkeypatch.setattr(httpx.Client, "get", tai_dong_bo)
        luot = asyncio.create_task(flow.tao_video(
            image_b64="https://tep.example/khung.png", timeout=60))
        try:
            await asyncio.wait_for(dang_tai.wait(), 5)
            luot.cancel()
            with pytest.raises(asyncio.CancelledError):
                await luot
        finally:
            cho_tai.set()

    asyncio.run(thu())
    assert not list(tmp_path.iterdir())
    assert flow.gui == 0
