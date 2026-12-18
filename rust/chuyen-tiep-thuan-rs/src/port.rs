//! Các hàm thuần tầng chuyển tiếp, điều phối và phân loại mã phản hồi, giữ nguyên hợp đồng CPython.
#![forbid(unsafe_code)]
use pyo3::exceptions::{PyException, PyImportError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyFloat, PyInt, PyList, PySet, PyString};

type PyObj = Py<PyAny>;
type PyRes = PyResult<Py<PyAny>>;

fn def_f64(v: f64) -> PyObj {
    Python::attach(|py| PyFloat::new(py, v).into_any().unbind())
}

fn def_i32(n: i32) -> PyObj {
    Python::attach(|py| PyInt::new(py, n).into_any().unbind())
}

fn ps(py: Python<'_>, s: &str) -> PyObj {
    PyString::new(py, s).into_any().unbind()
}

fn def_str(s: &str) -> PyObj {
    Python::attach(|py| ps(py, s))
}

fn is_valid_ct(s: &str) -> bool {
    let ok = |p: &str| {
        let b_ok = |b: u8| b.is_ascii_alphanumeric() || b"!#$&^_.+-".contains(&b);
        !p.is_empty() && p.bytes().all(b_ok)
    };
    let s = s.strip_suffix('\n').unwrap_or(s);
    s.split_once('/').is_some_and(|(a, b)| ok(a) && ok(b))
}

fn sanitize_filename_rust(s: &str) -> String {
    let f = |c: char| (c > '\x1f' && c != '\x7f').then_some(if c == '\\' { '/' } else { c });
    let n: String = s.chars().filter_map(f).collect();
    let t = n.rsplit_once('/').map_or(n.as_str(), |(_, t)| t);
    t.trim().trim_start_matches('.').trim().to_owned()
}

fn as_str<'py>(py: Python<'py>, v: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    Ok(if v.is_truthy()? {
        v.str()?.into_any()
    } else {
        PyString::new(py, "").into_any()
    })
}

fn che_py(py: Python<'_>, v: &Bound<'_, PyAny>) -> PyRes {
    match py.import("app.kho") {
        Ok(m) => Ok(m.getattr("che")?.call1((v,))?.unbind()),
        Err(e) if e.is_instance_of::<PyImportError>(py) => {
            let s = as_str(py, v)?;
            if s.len()? < 12_usize {
                return Ok(ps(py, "…"));
            }
            let sl = py
                .import("builtins")?
                .call_method1("slice", (-4_i32, py.None()))?;
            Ok(PyString::new(py, "…")
                .as_any()
                .add(s.get_item(sl)?)?
                .unbind())
        }
        Err(e) => Err(e),
    }
}

/// Danh sách khoá từ list hoặc chuỗi (xuống dòng/dấu phẩy/khoảng trắng), bỏ trùng giữ thứ tự.
#[pyfunction]
pub fn ds_khoa(py: Python<'_>, gia_tri: Bound<'_, PyAny>) -> PyRes {
    let cur = if gia_tri.is_instance_of::<PyString>() {
        gia_tri
            .call_method1("replace", (",", " "))?
            .call_method0("split")?
    } else {
        gia_tri
    };
    if !cur.is_instance_of::<PyList>() {
        return Ok(PyList::empty(py).into_any().unbind());
    }
    let (ra, seen, mut use_set) = (PyList::empty(py), PySet::empty(py)?, true);
    for item in cur.try_iter()? {
        let k = item?.str()?.call_method0("strip")?;
        if k.is_truthy()? {
            use_set &= k.is_exact_instance_of::<PyString>();
            if use_set && !seen.contains(&k)? {
                seen.add(&k)?;
                ra.append(&k)?;
            } else if !use_set && !ra.as_any().contains(&k)? {
                ra.append(&k)?;
            }
        }
    }
    Ok(ra.into_any().unbind())
}

/// Chỉ nhận dạng type/subtype hợp lệ, không thì `application/octet-stream`.
#[pyfunction]
pub fn lam_sach_content_type(py: Python<'_>, ct: Bound<'_, PyAny>) -> PyRes {
    if ct.is_truthy()? {
        let s = ct.str()?.call_method0("strip")?;
        let ok = if s.is_instance_of::<PyString>() {
            s.extract::<String>().is_ok_and(|rs| is_valid_ct(&rs))
        } else {
            let pat = r"^[a-zA-Z0-9!#$&^_.+-]+/[a-zA-Z0-9!#$&^_.+-]+$";
            py.import("re")?
                .call_method1("match", (pat, &s))?
                .is_truthy()?
        };
        if ok {
            return Ok(s.unbind());
        }
    }
    Ok(ps(py, "application/octet-stream"))
}

/// Làm sạch tên tệp do khách khai: không làm đường dẫn, bỏ ký tự điều khiển, bỏ `../`.
#[pyfunction]
#[pyo3(signature = (ten, mac_dinh=def_str("tep")))]
pub fn lam_sach_ten_tep(py: Python<'_>, ten: Bound<'_, PyAny>, mac_dinh: PyObj) -> PyRes {
    let raw = as_str(py, &ten)?;
    let s = if raw.extract::<String>().is_ok_and(|rs| !rs.contains('%')) {
        raw
    } else {
        match py.import("urllib.parse")?.call_method1("unquote", (&raw,)) {
            Ok(u) => u,
            Err(e) if e.is_instance_of::<PyException>(py) => raw,
            Err(e) => return Err(e),
        }
    };
    if let Ok(rs) = s.extract::<String>() {
        let o = sanitize_filename_rust(&rs);
        return Ok(if o.is_empty() { mac_dinh } else { ps(py, &o) });
    }
    let c = py
        .import("re")?
        .call_method1("sub", (r"[\x00-\x1f\x7f]", "", &s))?;
    let parts = c
        .call_method1("replace", ("\\", "/"))?
        .call_method1("split", ("/",))?;
    let last = parts.get_item(parts.len()?.saturating_sub(1_usize))?;
    let o = last
        .call_method0("strip")?
        .call_method1("lstrip", (".",))?
        .call_method0("strip")?;
    Ok(if o.is_truthy()? { o.unbind() } else { mac_dinh })
}

/// Phân loại lỗi mặc định theo mã trạng thái HTTP chuẩn khi không tự phân loại.
#[pyfunction]
pub fn phan_loai_loi_mac_dinh(py: Python<'_>, ma: Bound<'_, PyAny>) -> PyResult<&'static str> {
    Ok(if ma.eq(429_i32)? {
        "het_han_muc"
    } else if ma.eq(401_i32)? || ma.eq(403_i32)? {
        "khoa_hong"
    } else if PyInt::new(py, 500_i32).as_any().le(&ma)? && ma.lt(600_i32)? {
        "may_chu_loi"
    } else {
        "khong_ro"
    })
}

/// Phân loại mã HTTP của một bước theo mã trạng thái (không dò chữ).
#[pyfunction]
pub fn phan_loai(py: Python<'_>, ma: Bound<'_, PyAny>) -> PyResult<&'static str> {
    Ok(
        if PyInt::new(py, 200_i32).as_any().le(&ma)? && ma.lt(300_i32)? {
            "thanh_cong"
        } else if ma.eq(400_i32)? {
            "phan_xu"
        } else if ma.eq(404_i32)? || ma.eq(413_i32)? || ma.eq(501_i32)? {
            "bo_qua"
        } else {
            let l = phan_loai_loi_mac_dinh(py, ma)?;
            if l == "khong_ro" { "yeu_cau_sai" } else { l }
        },
    )
}

/// Nối các chặng thành tiêu đề; quá `tran` thì giữ các chặng mới nhất.
#[pyfunction]
#[pyo3(signature = (duong, noi_duong=def_str(" > "), tran=def_i32(2048)))]
pub fn cat_duong(py: Python<'_>, duong: Bound<'_, PyAny>, noi_duong: PyObj, tran: PyObj) -> PyRes {
    let (noi, tran) = (noi_duong.into_bound(py), tran.into_bound(py));
    let ra = noi.call_method1("join", (&duong,))?;
    if PyInt::new(py, ra.len()?).as_any().le(&tran)? {
        return Ok(ra.unbind());
    }
    let rev = py.import("builtins")?.call_method1("reversed", (&duong,))?;
    let (mut giu, mut do_dai) = (Vec::new(), PyInt::new(py, 0_usize).into_any());
    for item in rev.try_iter()? {
        let chang = item?;
        let sep = if giu.is_empty() { 0_usize } else { noi.len()? };
        let next = do_dai.add(chang.len()?)?.add(sep)?;
        if next.gt(&tran)? {
            break;
        }
        giu.push(chang);
        do_dai = next;
    }
    giu.reverse();
    Ok(noi.call_method1("join", (PyList::new(py, giu)?,))?.unbind())
}

/// Thay tuần tự từng chuỗi nhạy cảm trong `van_ban` bằng dạng che tương ứng.
#[pyfunction]
pub fn che_khoa(
    py: Python<'_>,
    van_ban: Bound<'_, PyAny>,
    chuoi_nhay_cam: Bound<'_, PyAny>,
) -> PyRes {
    let mut vb = van_ban;
    for item in chuoi_nhay_cam.try_iter()? {
        let c = item?;
        vb = vb.getattr("replace")?.call1((&c, che_py(py, &c)?))?;
    }
    Ok(vb.unbind())
}

/// Nhãn hiển thị đã che của khoá, hoặc `(không khoá)` nếu rỗng.
#[pyfunction]
pub fn nhan_khoa(py: Python<'_>, khoa: Bound<'_, PyAny>) -> PyRes {
    if !khoa.is_truthy()? {
        return Ok(ps(py, "(không khoá)"));
    }
    che_py(py, &khoa)
}

/// Đọc Retry-After dạng số giây kẹp trong `[1, tran]`; trả `None` nếu không phải số.
#[pyfunction]
#[pyo3(signature = (gia_tri, mac_dinh=def_f64(60.0), tran=def_f64(600.0), da_strip=None))]
pub fn doc_retry_after_so(
    py: Python<'_>,
    gia_tri: Bound<'_, PyAny>,
    mac_dinh: PyObj,
    tran: PyObj,
    da_strip: Option<Bound<'_, PyAny>>,
) -> PyRes {
    let s = if da_strip.map_or(Ok(false), |v| v.is_truthy())? {
        gia_tri
    } else if !gia_tri.is_truthy()? {
        return Ok(mac_dinh);
    } else {
        gia_tri.call_method0("strip")?
    };
    let bi = py.import("builtins")?;
    let giay = match bi.call_method1("float", (&s,)) {
        Ok(v) => v,
        Err(e) if e.is_instance_of::<PyValueError>(py) => return Ok(py.None()),
        Err(e) => return Err(e),
    };
    if giay.extract::<f64>().is_ok_and(f64::is_nan) {
        return Ok(mac_dinh);
    }
    let lo = bi.call_method1("max", (giay, 1.0_f64))?;
    Ok(bi.call_method1("min", (lo, tran))?.unbind())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pyo3::types::{PyDict, PyModule};

    #[test]
    fn kiem_tra_va_hanh_vi_python() -> PyResult<()> {
        let (v, s) = (is_valid_ct, sanitize_filename_rust);
        assert!(v("text/plain") && v("text/plain\n") && v("application/vnd.api+json"));
        assert!(v("A0!#$&^_.+-/z9!#$&^_.+-") && !v("") && !v("text") && !v("/plain"));
        assert!(!v("text/") && !v("a/b/c") && !v("\ntext/plain") && !v("tëxt/plain"));
        assert!(!v("text/plain; charset=utf-8") && !v("text/plain\n\n") && !v("text/plain\r\n"));
        assert!(s("../../thu_muc/tep.txt") == "tep.txt" && s("..\\..\\secret.txt") == "secret.txt");
        assert_eq!((s("...hidden"), s(".. .a")), ("hidden".into(), ".a".into()));
        assert_eq!(
            (s("..."), s("a/\x00\x1f\x7fb.txt")),
            ("".into(), "b.txt".into())
        );
        Python::attach(|py| {
            let p = py.import("sys")?.getattr("path")?;
            p.call_method1(
                "insert",
                (0_i32, concat!(env!("CARGO_MANIFEST_DIR"), "/../..")),
            )?;
            let (m, l) = (
                PyModule::new(py, "kiem_chuyen_tiep_thuan")?,
                PyDict::new(py),
            );
            macro_rules! reg {
                ($($f:ident),+) => {
                    $(l.set_item(stringify!($f), wrap_pyfunction!($f, &m)?)?;)+
                };
            }
            reg!(
                ds_khoa,
                lam_sach_content_type,
                lam_sach_ten_tep,
                phan_loai_loi_mac_dinh
            );
            reg!(
                phan_loai,
                cat_duong,
                che_khoa,
                nhan_khoa,
                doc_retry_after_so
            );
            let code = cr##"
import sys, types
SubL, SubS, Mask, EqFail, Ct, OneShot = type("SubL", (list,), {"__iter__": lambda s: iter(["a"])}), type("SubS", (str,), {}), type("Mask", (str,), {"__str__": lambda s: s, "__getitem__": lambda s, k: "MASK"}), type("EqFail", (str,), {"__str__": lambda s: s, "strip": lambda s: s, "__eq__": lambda s, o: (_ for _ in ()).throw(RuntimeError("no_eq"))}), type("Ct", (str,), {"__str__": lambda s: s, "strip": lambda s: 123 if s == "i" else str(s).replace("|", "\n")}), type("OneShot", (str,), {"strip": lambda s: (_ for _ in ()).throw(RuntimeError("no_strip"))})
def must(exc, fn):
    try: fn()
    except exc: pass
    else: raise AssertionError(exc)
k0, sur = EqFail("k"), "k" * 8 + "\ud800abc"
for v, w in [("a, b\nc  a\t\n , d", ["a", "b", "c", "d"]), (SubS("k1, k2 k1"), ["k1", "k2"]), (SubL(), ["a"]), ([k0, k0], [k0]), (["  x ", 1, "1", "", "x", " y "], ["x", "1", "y"]), (("a", "b"), []), (None, []), ("\ud800, \ud801, \ud800", ["\ud800", "\ud801"])]: assert ds_khoa(v) == w
for v, w in [("  text/plain \n", "text/plain"), ("application/vnd.api+json", "application/vnd.api+json"), ("text/plain; charset=utf-8", "application/octet-stream"), ("a/b/c", "application/octet-stream"), ("", "application/octet-stream"), (None, "application/octet-stream"), ("\ud800/plain", "application/octet-stream"), (Ct("text/plain|"), "text/plain\n"), (Ct("text/plain||"), "application/octet-stream")]: assert lam_sach_content_type(v) == w
for args, w in [(("../../thu_muc/tep.txt",), "tep.txt"), (("..\\..\\secret.txt",), "secret.txt"), (("%2e%2e%2fanh%20dep.png",), "anh dep.png"), (("...hidden",), "hidden"), ((".. .a",), ".a"), (("...",), "tep"), (("", "khac"), "khac"), (("", None), None), (("dir/\x00\x1f\x7fb.txt",), "b.txt"), (("dir/..\ud800.txt",), "\ud800.txt"), (("dir/\ud800/...",), "tep")]: assert lam_sach_ten_tep(*args) == w
for m, w in [(429, "het_han_muc"), (401, "khoa_hong"), (403, "khoa_hong"), (500, "may_chu_loi"), (599, "may_chu_loi"), (600, "khong_ro"), (400, "khong_ro")]: assert phan_loai_loi_mac_dinh(m) == w
for m, w in [(200, "thanh_cong"), (299, "thanh_cong"), (300, "yeu_cau_sai"), (400, "phan_xu"), (404, "bo_qua"), (413, "bo_qua"), (501, "bo_qua"), (429, "het_han_muc"), (401, "khoa_hong"), (502, "may_chu_loi"), (418, "yeu_cau_sai")]: assert phan_loai(m) == w
for args, kw, w in [((["a", "b", "c"],), {}, "a > b > c"), ((["a", "b", "c"], " | ", 5), {}, "b | c"), ((["a", "b", "c"],), {"noi_duong": "/", "tran": 3}, "b/c"), ((["abcde"],), {"tran": 4}, ""), ((["\ud800", "\ud801"], " > ", 4), {}, "\ud801")]: assert cat_duong(*args, **kw) == w
for args, w in [(("key=khoa-gia-000090ab, short=abc", ["khoa-gia-000090ab", "abc"]), "key=…90ab, short=…"), ((None, []), None), (("x=" + sur, [sur]), "x=…\ud800abc"), (("k=abcdefghijkl", [Mask("abcdefghijkl")]), "k=…MASK")]: assert che_khoa(*args) == w
for v, w in [("", "(không khoá)"), (None, "(không khoá)"), ("ngan", "…"), ("123456789012", "…9012"), (sur, "…\ud800abc"), (Mask("abcdefghijkl"), "…MASK")]: assert nhan_khoa(v) == w
for exc, fn in [(RuntimeError, lambda: ds_khoa([EqFail("x"), EqFail("x")])), (TypeError, lambda: lam_sach_content_type(Ct("i"))), (TypeError, lambda: phan_loai("200")), (TypeError, lambda: phan_loai_loi_mac_dinh("500")), (AttributeError, lambda: che_khoa(None, ["x"])), (AttributeError, lambda: doc_retry_after_so(123))]: must(exc, fn)
for v, w in [(None, 60.0), ("", 60.0), ("  ", None), ("0", 1.0), ("15", 15.0), ("9999", 600.0), ("nan", 60.0), ("inf", 600.0), ("-inf", 1.0), ("Wed, 21 Oct 2015 07:28:00 GMT", None)]: assert doc_retry_after_so(v) == w
assert doc_retry_after_so(OneShot("15"), da_strip=True) == 15.0; _f, _ck = (lambda v: f"T:{str(v)[-2:]}" if v else "R"), (lambda e: nhan_khoa("khoa-gia-000090ab") == e and che_khoa("x khoa-gia-000090ab", ["khoa-gia-000090ab"]) == "x " + e)
try:
    import app.kho as _kho; _g = _kho.che
    try: _kho.che = _f; assert _ck("T:ab")
    finally: _kho.che = _g
except ImportError:
    sys.modules["app.kho"] = types.SimpleNamespace(che=_f)
    try: assert _ck("T:ab")
    finally: sys.modules.pop("app.kho", None)
_mk = sys.modules.pop("app.kho", None); sys.modules["app.kho"] = None
try: assert _ck("…90ab")
finally: sys.modules.pop("app.kho", None); _mk is not None and sys.modules.__setitem__("app.kho", _mk)
"##;
            py.run(code, Some(&l), Some(&l))
        })
    }
}
