"""Kiểm thử đơn vị, cầu nối Rust và tích hợp tuyến cho `chon_model` (đợt 4)."""
import logging
import os
from pathlib import Path
from types import SimpleNamespace

import pytest

from app import chon_model as legacy, combo as combo_mod, kho, rust_chon_model as bridge, tuyen
from app.kham_pha import ModuleKhamPha
from app.loi_openai import LoiOpenAI
from app.so_module import SoModule


def _tao_km(id_: str, tien_to: str, ten: str | None = None, nguon: str = "du_lieu") -> ModuleKhamPha:
    manifest = {
        "id": id_,
        "ten": ten if ten is not None else f"Module {id_}",
        "tien_to": tien_to,
        "cung_cap": ["chat"],
        "truong_cau_hinh": [],
    }
    return ModuleKhamPha(
        id=id_,
        nguon=nguon,
        thu_muc=Path("."),
        manifest=manifest,
        lop=object,
        van_tay="vt",
        ten_ma="tm",
        chuan_loi={},
    )


def _tao_so_co_ban():
    so = SoModule()
    so.catalog["mod-a"] = _tao_km("mod-a", "pa", "Module A")
    inst = SimpleNamespace(chat=lambda *a: None)
    so.dang_chay["mod-a"] = inst
    return so, inst


def _request(so: SoModule) -> SimpleNamespace:
    return SimpleNamespace(
        app=SimpleNamespace(state=SimpleNamespace(so=so)),
        state=SimpleNamespace(),
    )


@pytest.mark.parametrize("mode", ["off", "", "invalid", None])
def test_default_off_never_loads(monkeypatch, mode):
    if mode is None:
        monkeypatch.delenv("WEB2API_RUST_CHON_MODEL", raising=False)
    else:
        monkeypatch.setenv("WEB2API_RUST_CHON_MODEL", mode)
    monkeypatch.setattr(bridge, "_nap_rust", lambda: pytest.fail("off tải native"))
    monkeypatch.setattr(kho, "doc_cai_dat_model_module", lambda _id: {})
    so, inst = _tao_so_co_ban()
    req = _request(so)
    assert tuyen._module_cho_model(so, "pa/m1") == ("mod-a", inst)
    assert tuyen._module_theo_model(req, {"model": "pa/m1"}) == ("mod-a", inst)
    assert tuyen._can_phuong_thuc(inst, "mod-a", "trò chuyện", "chat") is None


@pytest.mark.parametrize("mode", ["new", "shadow"])
def test_missing_native_falls_back(monkeypatch, mode):
    monkeypatch.setenv("WEB2API_RUST_CHON_MODEL", mode)
    monkeypatch.setattr(bridge, "_nap_rust", lambda: None)
    monkeypatch.setattr(kho, "doc_cai_dat_model_module", lambda _id: {})
    so, inst = _tao_so_co_ban()
    req = _request(so)
    assert tuyen._module_cho_model(so, "pa/m1") == ("mod-a", inst)
    assert tuyen._module_theo_model(req, {"model": "pa/m1"}) == ("mod-a", inst)
    assert tuyen._can_phuong_thuc(inst, "mod-a", "trò chuyện", "chat") is None
    with pytest.raises(LoiOpenAI) as exc_nf:
        tuyen._module_cho_model(so, "la/m1")
    assert exc_nf.value.ma == 404 and exc_nf.value.code == "model_not_found"
    with pytest.raises(LoiOpenAI) as exc_cap:
        tuyen._can_phuong_thuc(inst, "mod-a", "tạo ảnh", "anh")
    assert exc_cap.value.ma == 501 and exc_cap.value.code == "capability_not_supported"


def test_native_missing_function_falls_back_shadow(monkeypatch):
    monkeypatch.setenv("WEB2API_RUST_CHON_MODEL", "shadow")
    monkeypatch.setattr(bridge, "_nap_rust", lambda: SimpleNamespace())
    monkeypatch.setattr(kho, "doc_cai_dat_model_module", lambda _id: {})
    so, inst = _tao_so_co_ban()
    req = _request(so)
    assert tuyen._module_cho_model(so, "pa/m1") == ("mod-a", inst)
    assert tuyen._module_theo_model(req, {"model": "pa/m1"}) == ("mod-a", inst)
    assert tuyen._can_phuong_thuc(inst, "mod-a", "trò chuyện", "chat") is None


def test_native_missing_function_raises_new(monkeypatch):
    monkeypatch.setenv("WEB2API_RUST_CHON_MODEL", "new")
    monkeypatch.setattr(bridge, "_nap_rust", lambda: SimpleNamespace())
    so, inst = _tao_so_co_ban()
    req = _request(so)
    with pytest.raises(AttributeError):
        tuyen._module_cho_model(so, "pa/m1")
    with pytest.raises(AttributeError):
        tuyen._module_theo_model(req, {"model": "pa/m1"})
    with pytest.raises(AttributeError):
        tuyen._can_phuong_thuc(inst, "mod-a", "trò chuyện", "chat")


@pytest.mark.parametrize("cu", [True, False])
def test_loader_skips_stale_so(monkeypatch, cu):
    bridge._nap_rust.cache_clear()
    monkeypatch.setattr(bridge, "EXTENSION_SUFFIXES", [".so"])
    monkeypatch.setattr(bridge.Path, "is_file", lambda _: True)
    monkeypatch.setattr(bridge, "_so_cu", lambda path, crate, now=None: cu)
    fake = SimpleNamespace(
        **{
            n: (lambda *a: {"ok": True})
            for n in ("chon_module_cho_model", "chon_theo_model", "kiem_kha_nang")
        }
    )
    monkeypatch.setattr(
        bridge.importlib.util,
        "spec_from_file_location",
        lambda name, path: SimpleNamespace(loader=SimpleNamespace(exec_module=lambda _: None)),
    )
    monkeypatch.setattr(bridge.importlib.util, "module_from_spec", lambda _: fake)
    try:
        assert bridge._nap_rust() is (None if cu else fake)
    finally:
        bridge._nap_rust.cache_clear()


@pytest.mark.parametrize("where", ["stat", "init"])
def test_loader_falls_back_on_panic_and_stat(monkeypatch, where):
    class PanicException(BaseException):
        pass

    bridge._nap_rust.cache_clear()

    def fail(*_a):
        raise PanicException("PRIVATE") if where == "init" else PermissionError("PRIVATE")

    monkeypatch.setattr(bridge, "EXTENSION_SUFFIXES", [".bad"])
    monkeypatch.setattr(bridge, "_so_cu", lambda *_a, **_kw: False)
    monkeypatch.setattr(bridge.Path, "is_file", fail if where == "stat" else lambda _: True)
    monkeypatch.setattr(bridge.importlib.util, "spec_from_file_location", fail)
    try:
        assert bridge._nap_rust() is None
    finally:
        bridge._nap_rust.cache_clear()

    def interrupt(*_a):
        raise KeyboardInterrupt()

    bridge._nap_rust.cache_clear()
    monkeypatch.setattr(bridge.Path, "is_file", interrupt if where == "stat" else lambda _: True)
    monkeypatch.setattr(bridge.importlib.util, "spec_from_file_location", interrupt)
    try:
        with pytest.raises(KeyboardInterrupt):
            bridge._nap_rust()
    finally:
        bridge._nap_rust.cache_clear()


def test_shadow_does_not_swallow_keyboard_interrupt(monkeypatch):
    monkeypatch.setenv("WEB2API_RUST_CHON_MODEL", "shadow")

    def interrupt(*_a):
        raise KeyboardInterrupt()

    monkeypatch.setattr(bridge, "_nap_rust", lambda: SimpleNamespace(kiem_kha_nang=interrupt))
    with pytest.raises(KeyboardInterrupt):
        bridge.goi("kiem_kha_nang", ["chat"], "mod-a", "trò chuyện", ["chat"])


def test_shadow_detects_mismatch_and_logs_no_input(monkeypatch, caplog):
    monkeypatch.setenv("WEB2API_RUST_CHON_MODEL", "shadow")
    snap = {
        "catalog": [{"id": "mod-a", "tien_to": "pa", "ten": "PRIVATE"}],
        "tu_xa": [],
        "dang_chay": ["mod-a"],
    }

    def wrong_order(*_a):
        return {"tien_to": "pa", "id": "mod-a", "ok": True}

    def wrong_value(*_a):
        return {"loai": "loi", "ghi_model_khach": True, "ma": 404, "code": "model_not_found", "thong_diep": "PRIVATE"}

    def broken(*_a):
        raise RuntimeError("PRIVATE")

    fake_native = SimpleNamespace(
        chon_module_cho_model=wrong_order,
        chon_theo_model=wrong_value,
        kiem_kha_nang=broken,
    )
    monkeypatch.setattr(bridge, "_nap_rust", lambda: fake_native)

    with caplog.at_level(logging.ERROR, logger=bridge.log.name):
        res1 = bridge.goi("chon_module_cho_model", snap, "pa/PRIVATE")
        assert res1 == {"ok": True, "id": "mod-a", "tien_to": "pa"}

        res2 = bridge.goi("chon_theo_model", snap, "pa/PRIVATE", None, None)
        assert res2 == {"loai": "module", "id": "mod-a", "tien_to": "pa", "ghi_model_khach": True}

        res3 = bridge.goi("kiem_kha_nang", ["chat"], "PRIVATE", "PRIVATE", ["chat"])
        assert res3 == {"ok": True}

        monkeypatch.setattr(
            bridge,
            "_nap_rust",
            lambda: SimpleNamespace(kiem_kha_nang=lambda *_a: {"ok": True}),
        )
        with pytest.raises(TypeError):
            bridge.goi("kiem_kha_nang", ["chat"], "PRIVATE", "PRIVATE", [123])

    assert len([r for r in caplog.records if r.name == 'web2api.rust_chon_model']) == 4
    assert "rust_chon_model_lech" in caplog.text
    assert "PRIVATE" not in caplog.text


def test_tuyen_tich_hop_day_du(monkeypatch):
    kho_calls = []
    combo_calls = []

    def fake_kho(id_):
        kho_calls.append(id_)
        return {}

    combos = {}

    def fake_combo_lay(ten):
        combo_calls.append(ten)
        return combos.get(ten)

    monkeypatch.setattr(kho, "doc_cai_dat_model_module", fake_kho)
    monkeypatch.setattr(combo_mod, "lay", fake_combo_lay)

    # 1. Model lạ (thiếu /, tiền tố lạ) -> 404 model_not_found, KHÔNG gọi kho hay combo_mod.lay
    so = SoModule()
    so.catalog["mod-a"] = _tao_km("mod-a", "pa", "Module A")
    inst_a = SimpleNamespace(chat=lambda *a: None)
    so.dang_chay["mod-a"] = inst_a
    req = _request(so)

    for bad in ("a", "la/m1"):
        kho_calls.clear()
        combo_calls.clear()
        with pytest.raises(LoiOpenAI) as exc:
            tuyen._module_theo_model(req, {"model": bad})
        assert exc.value.ma == 404 and exc.value.code == "model_not_found"
        assert kho_calls == [] and combo_calls == []

    for bad in ("m1", "la/m1"):
        kho_calls.clear()
        combo_calls.clear()
        with pytest.raises(LoiOpenAI) as exc:
            tuyen._module_cho_model(so, bad)
        assert exc.value.ma == 404 and exc.value.code == "model_not_found"
        assert kho_calls == [] and combo_calls == []

    # 2. Trùng tiền tố (catalog trước tu_xa, hai mục catalog) & tiền tố "combo" đè "combo/cb"
    so2 = SoModule()
    so2.catalog["cat-a"] = _tao_km("cat-a", "pa", "Catalog A")
    so2.tu_xa["tx-a"] = {"id": "tx-a", "tien_to": "pa"}
    inst_cat = SimpleNamespace(chat=lambda *a: None)
    inst_tx = SimpleNamespace(chat=lambda *a: None)
    so2.dang_chay["cat-a"] = inst_cat
    so2.dang_chay["tx-a"] = inst_tx
    assert tuyen._module_cho_model(so2, "pa/m1") == ("cat-a", inst_cat)

    so2.catalog["mod-1"] = _tao_km("mod-1", "pb", "Mod 1")
    so2.catalog["mod-2"] = _tao_km("mod-2", "pb", "Mod 2")
    inst_m1 = SimpleNamespace(chat=lambda *a: None)
    inst_m2 = SimpleNamespace(chat=lambda *a: None)
    so2.dang_chay["mod-1"] = inst_m1
    so2.dang_chay["mod-2"] = inst_m2
    assert tuyen._module_cho_model(so2, "pb/m1") == ("mod-1", inst_m1)

    so2.dang_chay.pop("mod-1")
    with pytest.raises(LoiOpenAI) as exc_stopped:
        tuyen._module_cho_model(so2, "pb/m1")
    assert exc_stopped.value.ma == 404 and exc_stopped.value.code == "module_not_configured"

    combos["cb_uu_tien"] = {"ten": "cb_uu_tien", "buoc": []}
    so2.catalog["mod-combo"] = _tao_km("mod-combo", "combo", "Mod Combo")
    inst_combo_mod = SimpleNamespace(chat=lambda *a: None)
    so2.dang_chay["mod-combo"] = inst_combo_mod
    req2 = _request(so2)
    combo_calls.clear()
    assert tuyen._module_theo_model(req2, {"model": "combo/cb_uu_tien"}) == ("mod-combo", inst_combo_mod)
    assert combo_calls == []
    assert req2.state.module == "mod-combo"

    # 3. Combo combo/<ten> và tên trần <ten>
    so3 = SoModule()
    so3.catalog["mod-a"] = _tao_km("mod-a", "pa", "Module A")
    so3.dang_chay["mod-a"] = inst_a
    combos["cb_demo"] = {"ten": "cb_demo", "buoc": []}

    req3 = _request(so3)
    id_cb, obj_cb = tuyen._module_theo_model(req3, {"model": "combo/cb_demo"})
    assert id_cb == "combo/cb_demo"
    assert isinstance(obj_cb, combo_mod.BoDieuPhoiCombo)
    assert req3.state.module is None and req3.state.tien_to_module is None

    req3_bare = _request(so3)
    id_bare, obj_bare = tuyen._module_theo_model(req3_bare, {"model": "cb_demo"})
    assert id_bare == "combo/cb_demo"
    assert isinstance(obj_bare, combo_mod.BoDieuPhoiCombo)
    assert req3_bare.state.module is None and req3_bare.state.tien_to_module is None

    with pytest.raises(LoiOpenAI) as exc_cb_404:
        tuyen._module_theo_model(_request(so3), {"model": "combo/khong_co"})
    assert exc_cb_404.value.ma == 404 and exc_cb_404.value.code == "model_not_found"

    with pytest.raises(LoiOpenAI) as exc_bare_404:
        tuyen._module_theo_model(_request(so3), {"model": "khong_co"})
    assert exc_bare_404.value.ma == 404 and exc_bare_404.value.code == "model_not_found"

    # 4. Thiếu/rỗng/không-chuỗi model -> 400 missing_model; model_khach chỉ ghi khi isinstance(model, str)
    for bad_body in ({}, {"model": None}, {"model": 123}):
        req_bad = _request(so3)
        with pytest.raises(LoiOpenAI) as exc_miss:
            tuyen._module_theo_model(req_bad, bad_body)
        assert exc_miss.value.ma == 400 and exc_miss.value.code == "missing_model"
        assert not hasattr(req_bad.state, "model_khach")

    req_empty = _request(so3)
    with pytest.raises(LoiOpenAI) as exc_empty:
        tuyen._module_theo_model(req_empty, {"model": ""})
    assert exc_empty.value.ma == 400 and exc_empty.value.code == "missing_model"
    assert req_empty.state.model_khach == ""

    # 5. Module chưa cấu hình, model tắt, kho.KhoHong
    so5 = SoModule()
    so5.catalog["mod-chua-cai"] = _tao_km("mod-chua-cai", "pc", "Tên Hiển Thị Riêng", nguon="anh")
    so5.catalog["mod-a"] = _tao_km("mod-a", "pa", "Module A")
    so5.dang_chay["mod-a"] = inst_a

    with pytest.raises(LoiOpenAI) as exc_unconf:
        tuyen._module_theo_model(_request(so5), {"model": "pc/m1"})
    assert exc_unconf.value.ma == 404 and exc_unconf.value.code == "module_not_configured"
    assert "Tên Hiển Thị Riêng" in exc_unconf.value.than["error"]["message"]

    monkeypatch.setattr(kho, "doc_cai_dat_model_module", lambda _id: {"tat": ["pa/m1"]})
    req5_off = _request(so5)
    with pytest.raises(LoiOpenAI) as exc_off:
        tuyen._module_theo_model(req5_off, {"model": "pa/m1"})
    assert exc_off.value.ma == 404 and exc_off.value.code == "model_not_found"
    assert not hasattr(req5_off.state, "module")

    def raise_kho_hong(_id):
        raise kho.KhoHong("hỏng")

    monkeypatch.setattr(kho, "doc_cai_dat_model_module", raise_kho_hong)
    req5_kh = _request(so5)
    assert tuyen._module_theo_model(req5_kh, {"model": "pa/m1"}) == ("mod-a", inst_a)
    assert req5_kh.state.module == "mod-a"

    # 6. Module vừa gỡ & race id_ bị gỡ khỏi so.dang_chay sau bước chọn
    monkeypatch.setattr(kho, "doc_cai_dat_model_module", lambda _id: {})
    so6 = SoModule()
    so6.catalog["mod-a"] = _tao_km("mod-a", "pa", "Module A", nguon="anh")
    so6.tu_xa["tx-1"] = {"id": "tx-1", "tien_to": "px"}
    so6.dang_chay["mod-a"] = inst_a
    so6.dang_chay["tx-1"] = inst_tx
    assert tuyen._module_cho_model(so6, "px/m1") == ("tx-1", inst_tx)

    del so6.tu_xa["tx-1"]
    del so6.dang_chay["tx-1"]
    with pytest.raises(LoiOpenAI) as exc_rm_tx:
        tuyen._module_cho_model(so6, "px/m1")
    assert exc_rm_tx.value.ma == 404 and exc_rm_tx.value.code == "model_not_found"

    del so6.dang_chay["mod-a"]
    with pytest.raises(LoiOpenAI) as exc_unconf_anh:
        tuyen._module_cho_model(so6, "pa/m1")
    assert exc_unconf_anh.value.ma == 404 and exc_unconf_anh.value.code == "module_not_configured"

    del so6.catalog["mod-a"]
    with pytest.raises(LoiOpenAI) as exc_rm_cat:
        tuyen._module_cho_model(so6, "pa/m1")
    assert exc_rm_cat.value.ma == 404 and exc_rm_cat.value.code == "model_not_found"

    # Race: id_ còn trong snapshot khi chọn, nhưng bị gỡ khỏi so.dang_chay trước _kiem_chay_va_tat
    so_race = SoModule()
    so_race.catalog["mod-a"] = _tao_km("mod-a", "pa", "Module A")
    so_race.tu_xa["tx-1"] = {"id": "tx-1", "tien_to": "px"}
    so_race.dang_chay["mod-a"] = inst_a
    so_race.dang_chay["tx-1"] = inst_tx
    orig_goi = tuyen._goi_chon_model

    def goi_va_go(name, *args):
        res = orig_goi(name, *args)
        if name == "chon_module_cho_model" and res.get("ok"):
            so_race.dang_chay.pop(res["id"], None)
        return res

    monkeypatch.setattr(tuyen, "_goi_chon_model", goi_va_go)
    with pytest.raises(LoiOpenAI) as exc_race_cat:
        tuyen._module_cho_model(so_race, "pa/m1")
    assert exc_race_cat.value.ma == 404 and exc_race_cat.value.code == "module_not_configured"

    with pytest.raises(LoiOpenAI) as exc_race_tx:
        tuyen._module_cho_model(so_race, "px/m1")
    assert exc_race_tx.value.ma == 404 and exc_race_tx.value.code == "model_not_found"
    monkeypatch.setattr(tuyen, "_goi_chon_model", orig_goi)

    # 7. _can_phuong_thuc với khả năng mở
    inst_open = SimpleNamespace(phan_tich_anh=lambda *a: None)
    assert tuyen._can_phuong_thuc(inst_open, "mod-a", "phân tích ảnh", "phan_tich_anh") is None
    with pytest.raises(LoiOpenAI) as exc_501:
        tuyen._can_phuong_thuc(SimpleNamespace(), "mod-a", "phân tích ảnh", "phan_tich_anh")
    assert exc_501.value.ma == 501 and exc_501.value.code == "capability_not_supported"


def test_new_executes_rust(monkeypatch):
    mode = os.environ.get("WEB2API_RUST_CHON_MODEL", "off").strip().lower()
    native = bridge._nap_rust()
    if mode in ("new", "shadow"):
        assert native is not None, "Mode new/shadow yêu cầu đã dựng _native.so"
    elif native is None:
        pytest.skip("Chưa dựng _native.so trong hộp cát không có cargo")

    monkeypatch.setenv("WEB2API_RUST_CHON_MODEL", "new")
    monkeypatch.setattr(legacy, "chon_module_cho_model", lambda *a: pytest.fail("new phải chạy Rust"))
    monkeypatch.setattr(legacy, "chon_theo_model", lambda *a: pytest.fail("new phải chạy Rust"))
    monkeypatch.setattr(legacy, "kiem_kha_nang", lambda *a: pytest.fail("new phải chạy Rust"))
    monkeypatch.setattr(kho, "doc_cai_dat_model_module", lambda _id: {})
    monkeypatch.setattr(combo_mod, "lay", lambda _ten: None)

    so, inst = _tao_so_co_ban()
    req = _request(so)
    assert tuyen._module_cho_model(so, "pa/m1") == ("mod-a", inst)
    assert tuyen._module_theo_model(req, {"model": "pa/m1"}) == ("mod-a", inst)
    assert tuyen._can_phuong_thuc(inst, "mod-a", "trò chuyện", "chat") is None
    with pytest.raises(LoiOpenAI) as exc_501:
        tuyen._can_phuong_thuc(inst, "mod-a", "tạo ảnh", "anh")
    assert exc_501.value.ma == 501 and exc_501.value.code == "capability_not_supported"
