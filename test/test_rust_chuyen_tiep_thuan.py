"""Kiểm thử đơn vị, cầu nối Rust và đối chiếu biên cho `chuyen_tiep_thuan` (đợt 6)."""
import email.utils
import importlib.util
import json
import logging
import math
import os
from pathlib import Path
import re
from types import SimpleNamespace

import pytest

from app import (
    chuyen_tiep,
    chuyen_tiep_thuan as legacy,
    combo,
    kham_pha,
    kho,
    rust_chuyen_tiep_thuan as bridge,
)

_EXPORTS_9 = (
    "ds_khoa",
    "lam_sach_content_type",
    "lam_sach_ten_tep",
    "doc_retry_after_so",
    "phan_loai_loi_mac_dinh",
    "phan_loai",
    "cat_duong",
    "che_khoa",
    "nhan_khoa",
)

_KHOA_11 = "muoi-mot-11"
_KHOA_12 = "muoi-hai-012"
_KHOA_DAI = "thu-nghiem-dot6-0001"
_KHOA_PHU = "thu-nghiem-dot6-0002"

_UNICODE_WS = (
    "\x0b",
    "\x0c",
    "\x1c",
    "\x1d",
    "\x1e",
    "\x1f",
    "\u0085",
    "\u00a0",
    "\u2003",
    "\u2028",
    "\u2029",
    "\u3000",
)

_HTTP_DATE = "Wed, 21 Oct 2015 07:28:00 GMT"
_HTTP_DATE_TS = email.utils.parsedate_to_datetime(_HTTP_DATE).timestamp()


class SubStr(str):
    pass


class SubInt(int):
    pass


def _tao_ct(khoa=None, header_them=None) -> chuyen_tiep.ChuyenTiepOpenAI:
    return chuyen_tiep.ChuyenTiepOpenAI(
        ten="Thu",
        tien_to="thu",
        base_url="http://127.0.0.1:9999/v1",
        khoa=khoa if khoa is not None else [_KHOA_DAI, _KHOA_11],
        header_them=header_them,
    )


def _goi_tat_ca_goc(ct: chuyen_tiep.ChuyenTiepOpenAI) -> None:
    assert chuyen_tiep.ds_khoa(f"{_KHOA_DAI}, {_KHOA_PHU}\n{_KHOA_DAI}") == [_KHOA_DAI, _KHOA_PHU]
    assert chuyen_tiep.lam_sach_content_type("application/json") == "application/json"
    assert chuyen_tiep.lam_sach_ten_tep("../tep-thu.txt") == "tep-thu.txt"
    assert chuyen_tiep.doc_retry_after("15", 1000.0) == 15.0
    assert ct.che_khoa(f"loi {_KHOA_DAI} va {_KHOA_11}") == "loi …0001 va …"
    assert ct.nhan_khoa(_KHOA_DAI) == "…0001"
    assert combo._cat_duong(["m1:200:ok", "m2:429:het_han_muc"]) == "m1:200:ok > m2:429:het_han_muc"
    assert combo.doc_retry_after("25", 1000.0) == 25.0
    assert combo.phan_loai(429) == "het_han_muc"
    assert kham_pha.phan_loai_loi_mac_dinh(503) == "may_chu_loi"


@pytest.mark.parametrize("mode", ["off", "", "invalid", None])
def test_default_off_never_loads(monkeypatch, mode):
    if mode is None:
        monkeypatch.delenv("WEB2API_RUST_CHUYEN_TIEP_THUAN", raising=False)
    else:
        monkeypatch.setenv("WEB2API_RUST_CHUYEN_TIEP_THUAN", mode)
    monkeypatch.setattr(bridge, "_nap_rust", lambda: pytest.fail("off tải native"))
    ct = _tao_ct()
    _goi_tat_ca_goc(ct)


@pytest.mark.parametrize("mode", ["new", "shadow"])
def test_missing_native_falls_back(monkeypatch, mode):
    monkeypatch.setenv("WEB2API_RUST_CHUYEN_TIEP_THUAN", mode)
    monkeypatch.setattr(bridge, "_nap_rust", lambda: None)
    ct = _tao_ct()
    _goi_tat_ca_goc(ct)
    assert chuyen_tiep.doc_retry_after(_HTTP_DATE, _HTTP_DATE_TS - 45.0) == 45.0
    assert combo.doc_retry_after(123, 1000.0) == 123.0
    assert ct.nhan_khoa("") == "(không khoá)"
    with pytest.raises(TypeError):
        combo.phan_loai(None)
    with pytest.raises(TypeError):
        combo._cat_duong(None)
    with pytest.raises(TypeError):
        kham_pha.phan_loai_loi_mac_dinh(None)
    with pytest.raises(AttributeError):
        chuyen_tiep.doc_retry_after(123, 1000.0)


def test_native_missing_function_falls_back_shadow(monkeypatch):
    monkeypatch.setenv("WEB2API_RUST_CHUYEN_TIEP_THUAN", "shadow")
    monkeypatch.setattr(bridge, "_nap_rust", lambda: SimpleNamespace())
    ct = _tao_ct()
    _goi_tat_ca_goc(ct)


def test_native_missing_function_raises_new(monkeypatch):
    monkeypatch.setenv("WEB2API_RUST_CHUYEN_TIEP_THUAN", "new")
    monkeypatch.setattr(bridge, "_nap_rust", lambda: SimpleNamespace())
    ct = _tao_ct()
    for fn, args in (
        (chuyen_tiep.ds_khoa, (_KHOA_DAI,)),
        (chuyen_tiep.lam_sach_content_type, ("application/json",)),
        (chuyen_tiep.lam_sach_ten_tep, ("tep.txt",)),
        (chuyen_tiep.doc_retry_after, ("10", 0.0)),
        (ct.che_khoa, (_KHOA_DAI,)),
        (ct.nhan_khoa, (_KHOA_DAI,)),
        (combo._cat_duong, (["m1:200:ok"],)),
        (combo.doc_retry_after, ("10", 0.0)),
        (combo.phan_loai, (200,)),
        (kham_pha.phan_loai_loi_mac_dinh, (200,)),
    ):
        with pytest.raises(AttributeError):
            fn(*args)


def test_new_does_not_retry_on_native_error(monkeypatch):
    monkeypatch.setenv("WEB2API_RUST_CHUYEN_TIEP_THUAN", "new")

    def boom(*_a):
        raise RuntimeError("boom")

    monkeypatch.setattr(
        bridge,
        "_nap_rust",
        lambda: SimpleNamespace(**{n: boom for n in _EXPORTS_9}),
    )
    for name in _EXPORTS_9:
        monkeypatch.setattr(legacy, name, lambda *_a, **_kw: pytest.fail("new không được gọi lại legacy"))

    ct = _tao_ct()
    for fn, args in (
        (chuyen_tiep.ds_khoa, (_KHOA_DAI,)),
        (chuyen_tiep.lam_sach_content_type, ("application/json",)),
        (chuyen_tiep.lam_sach_ten_tep, ("tep.txt",)),
        (ct.che_khoa, (_KHOA_DAI,)),
        (ct.nhan_khoa, (_KHOA_DAI,)),
        (combo._cat_duong, (["m1:200:ok"],)),
        (combo.phan_loai, (200,)),
        (kham_pha.phan_loai_loi_mac_dinh, (200,)),
        (bridge.goi, ("doc_retry_after_so", "10", 60.0, 600.0)),
    ):
        with pytest.raises(RuntimeError, match="boom"):
            fn(*args)


@pytest.mark.parametrize("cu", [True, False])
def test_loader_skips_stale_so(monkeypatch, cu):
    bridge._nap_rust.cache_clear()
    monkeypatch.setattr(bridge, "EXTENSION_SUFFIXES", [".so"])
    monkeypatch.setattr(bridge.Path, "is_file", lambda _: True)
    monkeypatch.setattr(bridge, "_so_cu", lambda path, crate, now=None: cu)
    fake = SimpleNamespace(**{n: (lambda *a: None) for n in _EXPORTS_9})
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
    monkeypatch.setenv("WEB2API_RUST_CHUYEN_TIEP_THUAN", "shadow")

    def interrupt(*_a):
        raise KeyboardInterrupt()

    monkeypatch.setattr(bridge, "_nap_rust", lambda: SimpleNamespace(phan_loai=interrupt))
    with pytest.raises(KeyboardInterrupt):
        bridge.goi("phan_loai", 200)


def test_shadow_detects_mismatch_and_logs_no_input(monkeypatch, caplog):
    monkeypatch.setenv("WEB2API_RUST_CHUYEN_TIEP_THUAN", "shadow")

    def _raise_runtime(*_a):
        raise RuntimeError("PRIVATE")

    def _raise_value(*_a):
        raise ValueError("PRIVATE")

    fake_native = SimpleNamespace(
        ds_khoa=lambda *_a: ["KHAC"],
        lam_sach_content_type=lambda *_a: "PRIVATE/x",
        doc_retry_after_so=lambda val, mac_dinh=60.0, tran=600.0: (
            float("nan")
            if val == "nan"
            else (10 if val == "10" else (-0.0 if val is None else 60.0))
        ),
        phan_loai=lambda *_a: "PRIVATE",
        che_khoa=_raise_runtime,
        phan_loai_loi_mac_dinh=_raise_value,
    )
    monkeypatch.setattr(bridge, "_nap_rust", lambda: fake_native)

    with caplog.at_level(logging.ERROR, logger=bridge.log.name):
        # Lệch giá trị
        assert bridge.goi("ds_khoa", "PRIVATE") == ["PRIVATE"]
        assert bridge.goi("lam_sach_content_type", "text/plain") == "text/plain"

        # Lệch kiểu int vs float (10 vs 10.0)
        res_float = bridge.goi("doc_retry_after_so", "10", 60.0, 600.0)
        assert res_float == 10.0 and type(res_float) is float

        # Lệch dấu 0.0 vs -0.0
        res_zero = bridge.goi("doc_retry_after_so", None, 0.0, 600.0)
        assert res_zero == 0.0 and math.copysign(1.0, res_zero) > 0

        # Python thành công, native ném lỗi
        assert bridge.goi("che_khoa", "PRIVATE", ["PRIVATE"]) == "…"

        # Python ném TypeError, native trả giá trị
        with pytest.raises(TypeError):
            bridge.goi("phan_loai", None)

        # Python ném TypeError, native ném ValueError khác loại
        with pytest.raises(TypeError):
            bridge.goi("phan_loai_loi_mac_dinh", None)

        assert len([r for r in caplog.records if r.name == 'web2api.rust_chuyen_tiep_thuan']) == 7
        assert "rust_chuyen_tiep_thuan_lech" in caplog.text
        assert "PRIVATE" not in caplog.text

        # NaN vs NaN ở doc_retry_after_so không báo lệch giả
        res_nan = bridge.goi("doc_retry_after_so", "nan", float("nan"), 600.0)
        assert math.isnan(res_nan)
        assert len([r for r in caplog.records if r.name == 'web2api.rust_chuyen_tiep_thuan']) == 7

        # Lệch kiểu True vs 1 khi đầu vào chứa "PRIVATE"
        monkeypatch.setattr(legacy, "che_khoa", lambda *_a: True)
        monkeypatch.setattr(bridge, "_nap_rust", lambda: SimpleNamespace(che_khoa=lambda *_a: 1))
        assert bridge.goi("che_khoa", "PRIVATE", ["PRIVATE"]) is True
        assert len([r for r in caplog.records if r.name == 'web2api.rust_chuyen_tiep_thuan']) == 8
        assert "rust_chuyen_tiep_thuan_lech" in caplog.text
        assert "PRIVATE" not in caplog.text


def test_shadow_generated_reporter_logs_no_input(monkeypatch, capsys):
    path = Path(__file__).resolve().parents[1] / "rust/chuyen-tiep-thuan-rs/shadow/chuyen_tiep_thuan_shadow.py"
    if not path.is_file():
        pytest.skip("Chưa sinh chuyen_tiep_thuan_shadow.py")
    monkeypatch.setenv("WEB2API_RUST_CHUYEN_TIEP_THUAN", "off")
    monkeypatch.setenv("RUST_ANYTHING_MODE", "old")
    spec = importlib.util.spec_from_file_location("chuyen_tiep_thuan_shadow_check", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    capsys.readouterr()
    module._default_report(
        {"fn": "PRIVATE", "args": ["PRIVATE"], "expected": "PRIVATE", "actual": "PRIVATE"}
    )
    err = capsys.readouterr().err
    assert err == "[rust-anything] chuyen_tiep_thuan mismatch\n"
    assert "PRIVATE" not in err


def test_parity_thuan_voi_ham_goc(monkeypatch):
    monkeypatch.delenv("WEB2API_RUST_CHUYEN_TIEP_THUAN", raising=False)

    # 1. ds_khoa: Unicode whitespace, SubStr, kiểu lạ, trùng giữ thứ tự
    ds_cases = [
        None,
        0,
        True,
        1.5,
        b"thu-nghiem-1,thu-nghiem-2",
        "",
        [],
        SubStr(f"  {_KHOA_DAI}, {_KHOA_PHU}\t{_KHOA_DAI} "),
        [_KHOA_DAI, None, 123, True, b"x", SubStr(f" {_KHOA_PHU} "), "", "   ", _KHOA_DAI],
        "\ud800, \udfff, \ud800",
    ] + [
        f"{ws}{_KHOA_DAI}{ws},{ws}{_KHOA_PHU}{ws}{_KHOA_DAI}{ws}"
        for ws in _UNICODE_WS
    ] + [
        [f"{ws}{_KHOA_DAI}{ws}", f"{ws}", f"{ws}{_KHOA_PHU}{ws}"]
        for ws in _UNICODE_WS
    ]
    for val in ds_cases:
        assert legacy.ds_khoa(val) == chuyen_tiep.ds_khoa(val)
    assert chuyen_tiep.ds_khoa(f"\u00a0{_KHOA_DAI}\u3000{_KHOA_PHU}\u2028{_KHOA_DAI}") == [
        _KHOA_DAI,
        _KHOA_PHU,
    ]
    assert chuyen_tiep.ds_khoa(b"a,b") == []

    # 2. lam_sach_content_type: MAU_CONTENT_TYPE, Unicode whitespace, \n cuối/giữa, ký tự đặc biệt, kiểu lạ
    ct_cases = [
        ("application/json", "application/json"),
        ("application/json\n", "application/json"),
        ("application/\njson", "application/octet-stream"),
        ("text/plain; charset=utf-8", "application/octet-stream"),
        ("x-a!#$&^_.+-/y!#$&^_.+-", "x-a!#$&^_.+-/y!#$&^_.+-"),
        ("application/vnd.api+json", "application/vnd.api+json"),
        ("a/b?", "application/octet-stream"),
        ("a/b c", "application/octet-stream"),
        ("/json", "application/octet-stream"),
        ("text/", "application/octet-stream"),
        ("a/b/c", "application/octet-stream"),
        ("text/\ud800", "application/octet-stream"),
        (SubStr("audio/mpeg"), "audio/mpeg"),
        (None, "application/octet-stream"),
        (123, "application/octet-stream"),
        (False, "application/octet-stream"),
        (1.5, "application/octet-stream"),
        (b"text/plain", "application/octet-stream"),
        (["text/plain"], "application/octet-stream"),
    ] + [
        (f"{ws}image/png{ws}", "image/png")
        for ws in _UNICODE_WS
    ]
    for raw, expected in ct_cases:
        res = chuyen_tiep.lam_sach_content_type(raw)
        assert res == expected
        assert legacy.lam_sach_content_type(raw) == res

    # 3. lam_sach_ten_tep: unquote, Unicode whitespace, surrogate, SubStr, kiểu lạ
    tep_cases = [
        ("%2e%2e%2f", "tep"),
        ("%2e%2e%2ftep.txt", "tep.txt"),
        ("%2e%2e%5cthu-muc%5ctep.bin", "tep.bin"),
        ("a%00b.txt", "ab.txt"),
        ("%ff", "\ufffd"),
        ("%c0%af", "\ufffd\ufffd"),
        ("%ed%a0%80", "\ufffd\ufffd\ufffd"),
        ("%%41", "%A"),
        ("%4", "%4"),
        ("tep%c3é%a9.txt", "tep\ufffdé\ufffd.txt"),
        ("..hidden.bin", "hidden.bin"),
        (".../.. ", "tep"),
        ("a\x00\x1f\x7fb.txt", "ab.txt"),
        ("tep\ud800.txt", "tep\ud800.txt"),
        ("\udfff", "\udfff"),
        (SubStr("../thu/tep.dat"), "tep.dat"),
        (None, "tep"),
        (0, "tep"),
        (False, "tep"),
        (True, "True"),
        (123, "123"),
        (1.5, "1.5"),
        (b"a/b", "b'"),
        ([1, 2], "[1, 2]"),
    ] + [
        (f"{ws}..{ws}tep.txt{ws}", "tep.txt")
        for ws in _UNICODE_WS
    ] + [
        (f"a{ws}b.txt", "ab.txt" if ord(ws) < 0x20 else f"a{ws}b.txt")
        for ws in _UNICODE_WS
    ] + [
        (f"{ws}", "tep")
        for ws in _UNICODE_WS
    ]
    for raw, expected in tep_cases:
        res = chuyen_tiep.lam_sach_ten_tep(raw)
        assert res == expected
        assert legacy.lam_sach_ten_tep(raw) == res
    assert chuyen_tiep.lam_sach_ten_tep("", "mac_dinh.bin") == "mac_dinh.bin"
    assert legacy.lam_sach_ten_tep("", "mac_dinh.bin") == "mac_dinh.bin"
    assert chuyen_tiep.lam_sach_ten_tep("...", mac_dinh="tep_kw.bin") == "tep_kw.bin"
    assert legacy.lam_sach_ten_tep("...", mac_dinh="tep_kw.bin") == "tep_kw.bin"

    # 4. doc_retry_after_so vs chuyen_tiep.doc_retry_after & combo.doc_retry_after
    retry_so_cases = [
        (None, 60.0),
        ("", 60.0),
        ("0", 1.0),
        ("-0.0", 1.0),
        ("-5", 1.0),
        ("0.5", 1.0),
        ("15", 15.0),
        ("10_0", 100.0),
        ("9999", 600.0),
        ("nan", 60.0),
        ("NaN", 60.0),
        ("-nan", 60.0),
        ("inf", 600.0),
        ("+inf", 600.0),
        ("-inf", 1.0),
        ("1e400", 600.0),
        (f"{10**400}", 600.0),
        (SubStr(" 42.5 "), 42.5),
    ] + [
        (f"{ws}12.5{ws}", 12.5)
        for ws in _UNICODE_WS
    ] + [
        (f"{ws}", 60.0)
        for ws in _UNICODE_WS
    ]
    for raw, expected in retry_so_cases:
        assert chuyen_tiep.doc_retry_after(raw, 1000.0) == expected
        assert combo.doc_retry_after(raw, 1000.0) == expected
        so_val = legacy.doc_retry_after_so(raw, 60.0, 600.0)
        if raw and not str(raw).strip():
            assert so_val is None
        else:
            assert so_val == expected

    # Nhánh ngày HTTP RFC 2822
    for offset, expected in ((45.0, 45.0), (0.2, 1.0), (900.0, 600.0), (-100.0, 1.0)):
        assert legacy.doc_retry_after_so(_HTTP_DATE) is None
        assert chuyen_tiep.doc_retry_after(_HTTP_DATE, _HTTP_DATE_TS - offset) == expected
        assert combo.doc_retry_after(_HTTP_DATE, _HTTP_DATE_TS - offset) == expected

    assert chuyen_tiep.doc_retry_after("khong-hop-le", 1000.0) == 60.0
    assert combo.doc_retry_after("khong-hop-le", 1000.0) == 60.0

    # Khác biệt kiểu không phải chuỗi giữa chuyen_tiep.doc_retry_after và combo.doc_retry_after
    for non_str, expected_combo in (
        (123, 123.0),
        (1.5, 1.5),
        (True, 60.0),
        (10**400, 600.0),
        (float("inf"), 600.0),
        (float("nan"), 60.0),
    ):
        with pytest.raises(AttributeError):
            chuyen_tiep.doc_retry_after(non_str, 1000.0)
        assert combo.doc_retry_after(non_str, 1000.0) == expected_combo
    assert chuyen_tiep.doc_retry_after(0, 1000.0) == 60.0
    assert combo.doc_retry_after(0, 1000.0) == 60.0

    # 5. che_khoa & nhan_khoa: độ dài 11 vs 12, thay tuần tự nhiều chuỗi nhạy cảm, surrogate/SubStr
    ct_che = _tao_ct(
        khoa=[_KHOA_11, _KHOA_12, _KHOA_DAI],
        header_them={"x-thu": _KHOA_PHU, "x-dai": "thu-nghiem-dot6-0001-mo-rong"},
    )
    assert ct_che.nhan_khoa("") == legacy.nhan_khoa("") == "(không khoá)"
    assert ct_che.nhan_khoa(_KHOA_11) == legacy.nhan_khoa(_KHOA_11) == "…"
    assert ct_che.nhan_khoa(_KHOA_12) == legacy.nhan_khoa(_KHOA_12) == "…-012"
    assert ct_che.nhan_khoa(SubStr(_KHOA_DAI)) == legacy.nhan_khoa(SubStr(_KHOA_DAI)) == "…0001"
    assert ct_che.nhan_khoa("\ud800" * 12) == legacy.nhan_khoa("\ud800" * 12) == "…" + "\ud800" * 4

    van_ban = (
        f"k11={_KHOA_11} k12={_KHOA_12} dai={_KHOA_DAI} "
        f"mo={_KHOA_DAI}-mo-rong phu={_KHOA_PHU} sur=\ud800\udfff"
    )
    assert ct_che.che_khoa(van_ban) == legacy.che_khoa(van_ban, ct_che._chuoi_nhay_cam)
    assert _KHOA_11 not in ct_che.che_khoa(van_ban)
    assert _KHOA_12 not in ct_che.che_khoa(van_ban)
    assert _KHOA_DAI not in ct_che.che_khoa(van_ban)
    assert _KHOA_PHU not in ct_che.che_khoa(van_ban)
    ct_sub = _tao_ct(khoa=[SubStr(_KHOA_11), SubStr(_KHOA_12)])
    assert ct_sub.che_khoa(SubStr(van_ban)) == legacy.che_khoa(SubStr(van_ban), [SubStr(_KHOA_11), SubStr(_KHOA_12)])
    # Đối chiếu trực tiếp với tập chuỗi nhạy cảm trùng nhau
    chuoi_trung = [SubStr("thu-nghiem-1234"), SubStr("…1234-tiep")]
    vb_tuan_tu = "dau thu-nghiem-1234-tiep cuoi"
    assert legacy.che_khoa(vb_tuan_tu, chuoi_trung) == "dau … cuoi"

    # 6. phan_loai_loi_mac_dinh & combo.phan_loai: int/SubInt/bool/float/NaN/inf/bigint/lỗi kiểu
    for ma in (
        200,
        201,
        299,
        400,
        401,
        403,
        404,
        413,
        422,
        429,
        500,
        501,
        502,
        599,
        600,
        SubInt(200),
        SubInt(400),
        SubInt(429),
        SubInt(501),
        True,
        False,
        10**400,
    ):
        assert kham_pha.phan_loai_loi_mac_dinh(ma) == legacy.phan_loai_loi_mac_dinh(ma)
        assert combo.phan_loai(ma) == legacy.phan_loai(ma)

    for ma in (200.0, 400.0, 401.0, 404.0, 429.0, 500.0, float("nan"), float("inf"), float("-inf")):
        assert kham_pha.phan_loai_loi_mac_dinh(ma) == legacy.phan_loai_loi_mac_dinh(ma)
        assert combo.phan_loai(ma) == legacy.phan_loai(ma)

    for bad in (None, "429", b"429", [429]):
        with pytest.raises(TypeError):
            kham_pha.phan_loai_loi_mac_dinh(bad)
        with pytest.raises(TypeError):
            legacy.phan_loai_loi_mac_dinh(bad)
        with pytest.raises(TypeError):
            combo.phan_loai(bad)
        with pytest.raises(TypeError):
            legacy.phan_loai(bad)

    # 7. _cat_duong giữ các chặng mới nhất trong trần 2048
    assert combo._cat_duong([]) == legacy.cat_duong([]) == ""
    duong_vua = ["a" * 1022, "b" * 1023]  # 1022 + 3 + 1023 = 2048
    assert len(combo._cat_duong(duong_vua)) == 2048
    assert combo._cat_duong(duong_vua) == legacy.cat_duong(duong_vua)

    duong_vuot = ["cu-1:500:loi", "cu-2:429:cham", "m" * 1020, "n" * 1025]
    kq_duong = combo._cat_duong(duong_vuot)
    assert kq_duong == legacy.cat_duong(duong_vuot)
    assert len(kq_duong) <= 2048
    assert kq_duong == f"{'m' * 1020} > {'n' * 1025}"

    # Chặng giữa quá dài làm vòng lặp dừng (không nhảy cóc lấy "tiny" phía trước)
    duong_chan = ["tiny", "x" * 2045, "moi"]
    assert combo._cat_duong(duong_chan) == legacy.cat_duong(duong_chan) == "moi"
    assert combo._cat_duong(["x" * 2049]) == legacy.cat_duong(["x" * 2049]) == ""
    assert combo._cat_duong([SubStr("\ud800"), SubStr("\udfff")]) == legacy.cat_duong(["\ud800", "\udfff"]) == "\ud800 > \udfff"


def test_che_khop_kho_che():
    cases = [
        "",
        "a",
        "a" * 11,
        "abcdefghijkl",
        "abcdefghijklm",
        "🔑" * 11,
        "🔑" * 12,
        "khoa-" + "🔑" * 6,
        "khoa-" + "🔑" * 7,
        "\ud800",
        "\ud800" * 12,
        "abc\ud800defghijkl",
        None,
        0,
        123,
        123456789012,
        False,
        True,
    ]
    for val in cases:
        assert legacy._che(val) == kho.che(val)


def test_che_theo_chinh_sach_kho(monkeypatch, caplog):
    """Lỗi 5: _che/che_khoa/nhan_khoa dùng chung app.kho.che ở cả off, shadow và new."""
    class MaskStr(str):
        def __str__(self):
            return self

        def __getitem__(self, key):
            return "MASK"

    k_mask = MaskStr("abcdefghijkl")
    with caplog.at_level(logging.ERROR, logger="web2api.rust_chuyen_tiep_thuan"):
        for mode in ("off", "shadow", "new"):
            monkeypatch.setenv("WEB2API_RUST_CHUYEN_TIEP_THUAN", mode)
            assert bridge.goi("nhan_khoa", k_mask) == "…MASK"
            assert bridge.goi("che_khoa", "k=abcdefghijkl", [k_mask]) == "k=…MASK"

        monkeypatch.setattr(kho, "che", lambda v: f"TUY_CHINH:{str(v)[-2:]}" if v else "RONG")
        ct = _tao_ct(khoa=[_KHOA_DAI])
        for mode in ("off", "shadow", "new"):
            monkeypatch.setenv("WEB2API_RUST_CHUYEN_TIEP_THUAN", mode)
            assert legacy._che(_KHOA_DAI) == "TUY_CHINH:01"
            assert ct.che_khoa(f"loi {_KHOA_DAI}") == "loi TUY_CHINH:01"
            assert ct.nhan_khoa(_KHOA_DAI) == "TUY_CHINH:01"
            assert legacy.che_khoa(f"loi {_KHOA_DAI}", [_KHOA_DAI]) == "loi TUY_CHINH:01"
            assert legacy.nhan_khoa(_KHOA_DAI) == "TUY_CHINH:01"
    assert not [r for r in caplog.records if "rust_chuyen_tiep_thuan_lech" in r.getMessage()]


def test_doc_retry_after_chi_strip_mot_lan(monkeypatch):
    """Lỗi 2: nhánh ngày HTTP chỉ gọi strip() một lần (off và shadow)."""
    class OneShotStr(str):
        def __new__(cls, val, tra_self=False):
            obj = super().__new__(cls, val)
            obj._calls = 0
            obj._tra_self = tra_self
            return obj

        def strip(self, *args, **kwargs):
            self._calls += 1
            if self._calls > 1:
                raise RuntimeError("không được gọi strip lần hai")
            return self if self._tra_self else str(self).strip(*args, **kwargs)

    for mode in ("off", "shadow"):
        monkeypatch.setenv("WEB2API_RUST_CHUYEN_TIEP_THUAN", mode)
        for tra_self in (False, True):
            assert chuyen_tiep.doc_retry_after(OneShotStr(_HTTP_DATE, tra_self), _HTTP_DATE_TS - 30.0) == 30.0
            assert combo.doc_retry_after(OneShotStr(_HTTP_DATE, tra_self), _HTTP_DATE_TS - 30.0) == 30.0
            assert chuyen_tiep.doc_retry_after(OneShotStr("12", tra_self), 1000.0) == 12.0
        assert legacy.doc_retry_after_so(OneShotStr("15"), 60.0, 600.0, True) == 15.0
        assert legacy.doc_retry_after_so(OneShotStr(_HTTP_DATE), 60.0, 600.0, True) is None


def test_ds_khoa_va_content_type_lop_con_python(monkeypatch):
    """Lỗi 3 & 4: ds_khoa dùng giao thức lặp; lam_sach_content_type giữ ngữ nghĩa re.match với str con."""
    class SubList(list):
        def __iter__(self):
            return iter(["a"])

    class CtKeep(str):
        def __str__(self):
            return self

        def strip(self):
            return "text/plain\n"

    class CtBad2(str):
        def __str__(self):
            return self

        def strip(self):
            return "text/plain\n\n"

    class CtNonStr(str):
        def __str__(self):
            return self

        def strip(self):
            return 123

    class EqFailStr(str):
        def __str__(self):
            return self

        def strip(self):
            return self

        def __eq__(self, other):
            raise RuntimeError("không được gọi __eq__ khi cùng đối tượng")

    monkeypatch.setenv("WEB2API_RUST_CHUYEN_TIEP_THUAN", "off")
    assert chuyen_tiep.ds_khoa(SubList()) == ["a"]
    k_id = EqFailStr("khoa-dong-nhat")
    kq_id = chuyen_tiep.ds_khoa([k_id, k_id])
    assert len(kq_id) == 1 and kq_id[0] is k_id
    with pytest.raises(RuntimeError):
        chuyen_tiep.ds_khoa([EqFailStr("x"), EqFailStr("x")])
    assert chuyen_tiep.lam_sach_content_type(CtKeep("x")) == "text/plain\n"
    assert chuyen_tiep.lam_sach_content_type(CtBad2("x")) == "application/octet-stream"
    with pytest.raises(TypeError):
        chuyen_tiep.lam_sach_content_type(CtNonStr("x"))


def test_corpus_sach_va_surrogate_truc_tiep():
    """Lỗi 1: corpus không chứa $utf16 giả, replay khớp 100% legacy và kiểm surrogate lẻ trực tiếp."""
    root = Path(__file__).resolve().parents[1]
    crate = root / "rust/chuyen-tiep-thuan-rs"
    assert "$utf16" not in (crate / "inputs.jsonl").read_text(encoding="utf-8")
    cases_text = (crate / "cases.jsonl").read_text(encoding="utf-8")
    assert "$utf16" not in cases_text

    def _decode(v):
        if isinstance(v, list):
            return [_decode(x) for x in v]
        if not isinstance(v, dict):
            return v
        if len(v) == 1:
            k, x = next(iter(v.items()))
            if k == "$int":
                return int(x)
            if k == "$float":
                return float(x)
            if k == "$num":
                return {"NaN": float("nan"), "Infinity": float("inf"), "-Infinity": -float("inf"), "-0": -0.0}[x]
            if k == "$undefined":
                return None
            if k == "$tuple":
                return tuple(_decode(x))
            if k == "$set":
                return set(_decode(x))
            if k == "$bytes":
                return bytes(x)
            if k == "$dict":
                return {_decode(dk): _decode(dv) for dk, dv in x}
        return {dk: _decode(dv) for dk, dv in v.items()}

    for line in cases_text.split("\n"):
        if not line:
            continue
        case = json.loads(line)
        args = list(case["args"])
        while args and args[-1] == {"$undefined": True}:
            args.pop()
        fn = getattr(legacy, case["fn"])
        try:
            res = fn(*_decode(args))
        except Exception as exc:
            assert "error" in case and f"{type(exc).__name__}: {exc}" == case["error"]
        else:
            assert "ok" in case and bridge._cung_ket_qua(res, _decode(case["ok"]))

    # Kiểm trực tiếp surrogate lẻ cho cả 9 hàm (không thể ghi qua JSON/UTF-8 của rust-anything 4.1.0)
    assert legacy.ds_khoa("\ud800") == ["\ud800"]
    assert legacy.ds_khoa("\ud800, \udfff, \ud800") == ["\ud800", "\udfff"]
    assert legacy.lam_sach_content_type("\ud800/plain") == "application/octet-stream"
    assert legacy.lam_sach_ten_tep("thu_muc/\ud800.txt") == "\ud800.txt"
    with pytest.raises(TypeError):
        legacy.phan_loai_loi_mac_dinh("\ud800")
    with pytest.raises(TypeError):
        legacy.phan_loai("\ud800")
    assert legacy.cat_duong(["\ud800", "\udfff"], " > ", 5) == "\ud800 > \udfff"
    assert legacy.che_khoa("x \ud800 y", ["\ud800"]) == "x … y"
    assert legacy.nhan_khoa("a" * 8 + "\ud800bcd") == "…\ud800bcd"
    assert legacy.doc_retry_after_so("\ud800") is None


def test_kiem_pytest_dot6_dung_khoa_allowlist():
    """Lỗi 6: WEB2API_ADMIN_KEY trong rust/kiem_pytest_dot6.py thuộc allowlist .gitleaks.toml."""
    root = Path(__file__).resolve().parents[1]
    script = (root / "rust/kiem_pytest_dot6.py").read_text(encoding="utf-8")
    m = re.search(r'WEB2API_ADMIN_KEY="([^"]+)"', script)
    assert m is not None
    gitleaks = (root / ".gitleaks.toml").read_text(encoding="utf-8")
    assert m.group(1) in gitleaks


def test_new_executes_rust(monkeypatch):
    mode = os.environ.get("WEB2API_RUST_CHUYEN_TIEP_THUAN", "off").strip().lower()
    native = bridge._nap_rust()
    if mode in ("new", "shadow"):
        assert native is not None, "Mode new/shadow yêu cầu đã dựng _native.so"
    elif native is None:
        pytest.skip("Chưa dựng _native.so trong hộp cát không có cargo")

    monkeypatch.setenv("WEB2API_RUST_CHUYEN_TIEP_THUAN", "new")
    for name in _EXPORTS_9:
        monkeypatch.setattr(legacy, name, lambda *_a, **_kw: pytest.fail("new phải chạy Rust"))

    ct = _tao_ct()
    assert chuyen_tiep.ds_khoa(f"{_KHOA_DAI}, {_KHOA_PHU}") == [_KHOA_DAI, _KHOA_PHU]
    assert chuyen_tiep.lam_sach_content_type("application/json") == "application/json"
    assert chuyen_tiep.lam_sach_ten_tep("../tep.bin") == "tep.bin"
    assert chuyen_tiep.doc_retry_after("15", 1000.0) == 15.0
    assert chuyen_tiep.doc_retry_after(_HTTP_DATE, _HTTP_DATE_TS - 20.0) == 20.0
    assert bridge.goi("doc_retry_after_so", "30", 60.0, 600.0) == 30.0
    assert ct.che_khoa(f"loi {_KHOA_DAI}") == "loi …0001"
    assert ct.nhan_khoa(_KHOA_DAI) == "…0001"
    assert combo._cat_duong(["m1:200:ok", "m2:429:cham"]) == "m1:200:ok > m2:429:cham"
    assert combo.doc_retry_after("25", 1000.0) == 25.0
    assert combo.doc_retry_after(123, 1000.0) == 123.0
    assert combo.phan_loai(429) == "het_han_muc"
    assert kham_pha.phan_loai_loi_mac_dinh(503) == "may_chu_loi"

    # Ca native bổ sung cho Lỗi 2, 3, 4 và surrogate
    class SubList(list):
        def __iter__(self):
            return iter(["a"])

    class CtKeep(str):
        def __str__(self):
            return self

        def strip(self):
            return "text/plain\n"

    class OneShotStr(str):
        def strip(self):
            raise RuntimeError("không được gọi strip")

    class EqFailStr(str):
        def __str__(self):
            return self

        def strip(self):
            return self

        def __eq__(self, other):
            raise RuntimeError("không được gọi __eq__ khi cùng đối tượng")

    class MaskStr(str):
        def __str__(self):
            return self

        def __getitem__(self, key):
            return "MASK"

    assert chuyen_tiep.ds_khoa(SubList()) == ["a"]
    k_id = EqFailStr("khoa-dong-nhat")
    kq_id = chuyen_tiep.ds_khoa([k_id, k_id])
    assert len(kq_id) == 1 and kq_id[0] is k_id
    with pytest.raises(RuntimeError):
        chuyen_tiep.ds_khoa([EqFailStr("x"), EqFailStr("x")])
    assert chuyen_tiep.ds_khoa("\ud800") == ["\ud800"]
    assert chuyen_tiep.lam_sach_content_type(CtKeep("x")) == "text/plain\n"
    assert bridge.goi("doc_retry_after_so", OneShotStr("15"), 60.0, 600.0, True) == 15.0

    k_mask = MaskStr("abcdefghijkl")
    assert bridge.goi("nhan_khoa", k_mask) == "…MASK"
    assert bridge.goi("che_khoa", "k=abcdefghijkl", [k_mask]) == "k=…MASK"
    with monkeypatch.context() as mp:
        mp.setattr(kho, "che", lambda v: f"TUY_CHINH:{str(v)[-2:]}" if v else "RONG")
        assert ct.che_khoa(f"loi {_KHOA_DAI}") == "loi TUY_CHINH:01"
        assert ct.nhan_khoa(_KHOA_DAI) == "TUY_CHINH:01"
