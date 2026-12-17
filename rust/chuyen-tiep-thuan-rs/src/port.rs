//! Các hàm thuần tầng chuyển tiếp, điều phối và phân loại mã phản hồi, giữ nguyên hợp đồng CPython.
#![forbid(unsafe_code)]
use pyo3::exceptions::{PyException, PyImportError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyFloat, PyInt, PyList, PySet, PyString};

fn def_f64(v: f64) -> Py<PyAny> {
    Python::attach(|py| PyFloat::new(py, v).into_any().unbind())
}

fn def_i32(n: i32) -> Py<PyAny> {
    Python::attach(|py| PyInt::new(py, n).into_any().unbind())
}

fn def_str(s: &str) -> Py<PyAny> {
    Python::attach(|py| PyString::new(py, s).into_any().unbind())
}

fn as_py_str<'py>(py: Python<'py>, v: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    Ok(if v.is_truthy()? { v.str()?.into_any() } else { PyString::new(py, "").into_any() })
}

fn is_valid_ct(s: &str) -> bool {
    let ok = |p: &str| {
        !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$&^_.+-".contains(&b))
    };
    s.strip_suffix('\n').unwrap_or(s).split_once('/').is_some_and(|(a, b)| ok(a) && ok(b))
}

fn sanitize_filename_rust(s: &str) -> String {
    let norm: String = s
        .chars()
        .filter_map(|c| match c {
            '\\' => Some('/'),
            _ if c > '\x1f' && c != '\x7f' => Some(c),
            _ => None,
        })
        .collect();
    let tail = norm.rsplit_once('/').map_or(norm.as_str(), |(_, t)| t);
    tail.trim().trim_start_matches('.').trim().to_owned()
}

fn phan_loai_mac_dinh_str<'py>(py: Python<'py>, ma: &Bound<'py, PyAny>) -> PyResult<&'static str> {
    if ma.eq(429_i32)? {
        return Ok("het_han_muc");
    }
    if ma.eq(401_i32)? || ma.eq(403_i32)? {
        return Ok("khoa_hong");
    }
    if PyInt::new(py, 500_i32).as_any().le(ma)? && ma.lt(600_i32)? {
        return Ok("may_chu_loi");
    }
    Ok("khong_ro")
}

fn che_py<'py>(py: Python<'py>, v: &Bound<'py, PyAny>) -> PyResult<Py<PyAny>> {
    match py.import("app.kho") {
        Ok(m) => Ok(m.getattr("che")?.call1((v,))?.unbind()),
        Err(e) if e.is_instance_of::<PyImportError>(py) => {
            let s = as_py_str(py, v)?;
            if s.len()? < 12_usize {
                return Ok(PyString::new(py, "…").into_any().unbind());
            }
            let sl = py.import("builtins")?.getattr("slice")?.call1((-4_i32, py.None()))?;
            Ok(PyString::new(py, "…").as_any().add(s.get_item(sl)?)?.unbind())
        }
        Err(e) => Err(e),
    }
}

/// Danh sách khoá từ list hoặc chuỗi (xuống dòng/dấu phẩy/khoảng trắng), bỏ trùng giữ thứ tự.
#[pyfunction]
pub fn ds_khoa<'py>(py: Python<'py>, gia_tri: Bound<'py, PyAny>) -> PyResult<Py<PyAny>> {
    let cur = if gia_tri.is_instance_of::<PyString>() {
        gia_tri.call_method1("replace", (",", " "))?.call_method0("split")?
    } else {
        gia_tri
    };
    if !cur.is_instance_of::<PyList>() {
        return Ok(PyList::empty(py).into_any().unbind());
    }
    let (ra, seen, mut use_set) = (PyList::empty(py), PySet::empty(py)?, true);
    for item in cur.try_iter()? {
        let k = item?.str()?.call_method0("strip")?;
        if !k.is_truthy()? {
            continue;
        }
        if use_set && k.is_exact_instance_of::<PyString>() {
            if !seen.contains(&k)? {
                seen.add(&k)?;
                ra.append(&k)?;
            }
        } else {
            use_set = false;
            if !ra.as_any().contains(&k)? {
                ra.append(&k)?;
            }
        }
    }
    Ok(ra.into_any().unbind())
}

/// Chỉ nhận dạng type/subtype hợp lệ, không thì `application/octet-stream`.
#[pyfunction]
pub fn lam_sach_content_type<'py>(py: Python<'py>, ct: Bound<'py, PyAny>) -> PyResult<Py<PyAny>> {
    if ct.is_truthy()? {
        let s = ct.str()?.call_method0("strip")?;
        let ok = if s.is_instance_of::<PyString>() {
            s.extract::<String>().is_ok_and(|rs| is_valid_ct(&rs))
        } else {
            let pat = r"^[a-zA-Z0-9!#$&^_.+-]+/[a-zA-Z0-9!#$&^_.+-]+$";
            py.import("re")?.call_method1("match", (pat, &s))?.is_truthy()?
        };
        if ok {
            return Ok(s.unbind());
        }
    }
    Ok(PyString::new(py, "application/octet-stream").into_any().unbind())
}

/// Làm sạch tên tệp do khách khai: không làm đường dẫn, bỏ ký tự điều khiển, bỏ `../`.
#[pyfunction]
#[pyo3(signature = (ten, mac_dinh=def_str("tep")))]
pub fn lam_sach_ten_tep<'py>(
    py: Python<'py>,
    ten: Bound<'py, PyAny>,
    mac_dinh: Py<PyAny>,
) -> PyResult<Py<PyAny>> {
    let raw = as_py_str(py, &ten)?;
    let s = if raw.extract::<String>().is_ok_and(|rs| !rs.contains('%')) {
        raw
    } else {
        match py.import("urllib.parse")?.getattr("unquote")?.call1((&raw,)) {
            Ok(u) => u,
            Err(e) if e.is_instance_of::<PyException>(py) => raw,
            Err(e) => return Err(e),
        }
    };
    if let Ok(rs) = s.extract::<String>() {
        let out = sanitize_filename_rust(&rs);
        return Ok(if out.is_empty() {
            mac_dinh
        } else {
            PyString::new(py, &out).into_any().unbind()
        });
    }
    let c = py.import("re")?.call_method1("sub", (r"[\x00-\x1f\x7f]", "", &s))?;
    let parts = c.call_method1("replace", ("\\", "/"))?.call_method1("split", ("/",))?;
    let last = parts.get_item(parts.len()?.saturating_sub(1_usize))?;
    let out = last.call_method0("strip")?.call_method1("lstrip", (".",))?.call_method0("strip")?;
    Ok(if out.is_truthy()? { out.unbind() } else { mac_dinh })
}

/// Phân loại lỗi mặc định theo mã trạng thái HTTP chuẩn khi không tự phân loại.
#[pyfunction]
pub fn phan_loai_loi_mac_dinh<'py>(
    py: Python<'py>,
    ma: Bound<'py, PyAny>,
) -> PyResult<&'static str> {
    phan_loai_mac_dinh_str(py, &ma)
}

/// Phân loại mã HTTP của một bước theo mã trạng thái (không dò chữ).
#[pyfunction]
pub fn phan_loai<'py>(py: Python<'py>, ma: Bound<'py, PyAny>) -> PyResult<&'static str> {
    if PyInt::new(py, 200_i32).as_any().le(&ma)? && ma.lt(300_i32)? {
        return Ok("thanh_cong");
    }
    if ma.eq(400_i32)? {
        return Ok("phan_xu");
    }
    if ma.eq(404_i32)? || ma.eq(413_i32)? || ma.eq(501_i32)? {
        return Ok("bo_qua");
    }
    let loai = phan_loai_mac_dinh_str(py, &ma)?;
    Ok(if loai == "khong_ro" { "yeu_cau_sai" } else { loai })
}

/// Nối các chặng thành tiêu đề; quá `tran` thì giữ các chặng mới nhất.
#[pyfunction]
#[pyo3(signature = (duong, noi_duong=def_str(" > "), tran=def_i32(2048)))]
pub fn cat_duong<'py>(
    py: Python<'py>,
    duong: Bound<'py, PyAny>,
    noi_duong: Py<PyAny>,
    tran: Py<PyAny>,
) -> PyResult<Py<PyAny>> {
    let (noi, tran) = (noi_duong.into_bound(py), tran.into_bound(py));
    let ra = noi.call_method1("join", (&duong,))?;
    if PyInt::new(py, ra.len()?).as_any().le(&tran)? {
        return Ok(ra.unbind());
    }
    let rev = py.import("builtins")?.getattr("reversed")?.call1((&duong,))?;
    let (mut giu, mut do_dai): (Vec<Bound<'py, PyAny>>, usize) = (Vec::new(), 0_usize);
    for item in rev.try_iter()? {
        let chang = item?;
        let sep = if giu.is_empty() { 0_usize } else { noi.len()? };
        let them = chang.len()?.saturating_add(sep);
        let next = match do_dai.checked_add(them) {
            Some(t) => PyInt::new(py, t).into_any(),
            None => PyInt::new(py, do_dai).as_any().add(PyInt::new(py, them))?,
        };
        if next.gt(&tran)? {
            break;
        }
        giu.push(chang);
        do_dai = do_dai.saturating_add(them);
    }
    giu.reverse();
    Ok(noi.call_method1("join", (PyList::new(py, giu)?,))?.unbind())
}

/// Thay tuần tự từng chuỗi nhạy cảm trong `van_ban` bằng dạng che tương ứng.
#[pyfunction]
pub fn che_khoa<'py>(
    py: Python<'py>,
    van_ban: Bound<'py, PyAny>,
    chuoi_nhay_cam: Bound<'py, PyAny>,
) -> PyResult<Py<PyAny>> {
    let mut vb = van_ban;
    for item in chuoi_nhay_cam.try_iter()? {
        let chuoi = item?;
        vb = vb.getattr("replace")?.call1((&chuoi, che_py(py, &chuoi)?))?;
    }
    Ok(vb.unbind())
}

/// Nhãn hiển thị đã che của khoá, hoặc `(không khoá)` nếu rỗng.
#[pyfunction]
pub fn nhan_khoa<'py>(py: Python<'py>, khoa: Bound<'py, PyAny>) -> PyResult<Py<PyAny>> {
    if !khoa.is_truthy()? {
        return Ok(PyString::new(py, "(không khoá)").into_any().unbind());
    }
    che_py(py, &khoa)
}

/// Đọc Retry-After dạng số giây kẹp trong `[1, tran]`; trả `None` nếu không phải số.
#[pyfunction]
#[pyo3(signature = (gia_tri, mac_dinh=def_f64(60.0), tran=def_f64(600.0), da_strip=None))]
pub fn doc_retry_after_so<'py>(
    py: Python<'py>,
    gia_tri: Bound<'py, PyAny>,
    mac_dinh: Py<PyAny>,
    tran: Py<PyAny>,
    da_strip: Option<Bound<'py, PyAny>>,
) -> PyResult<Py<PyAny>> {
    let s = if da_strip.as_ref().map(|v| v.is_truthy()).transpose()?.unwrap_or(false) {
        gia_tri
    } else if !gia_tri.is_truthy()? {
        return Ok(mac_dinh);
    } else {
        gia_tri.call_method0("strip")?
    };
    let builtins = py.import("builtins")?;
    let giay = match builtins.getattr("float")?.call1((&s,)) {
        Ok(v) => v,
        Err(e) if e.is_instance_of::<PyValueError>(py) => return Ok(py.None()),
        Err(e) => return Err(e),
    };
    if giay.extract::<f64>().is_ok_and(f64::is_nan) {
        return Ok(mac_dinh);
    }
    let lower = builtins.getattr("max")?.call1((giay, PyFloat::new(py, 1.0)))?;
    Ok(builtins.getattr("min")?.call1((lower, tran))?.unbind())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pyo3::types::{PyDict, PyModule};
    use std::ffi::CString;

    #[test]
    fn kiem_tra_va_hanh_vi_python() -> PyResult<()> {
        assert!(is_valid_ct("text/plain") && is_valid_ct("text/plain\n"));
        assert!(!is_valid_ct("") && !is_valid_ct("a/b/c") && !is_valid_ct("text/plain\n\n"));
        assert!(!is_valid_ct("text/plain\r\n") && !is_valid_ct("tëxt/plain"));
        assert_eq!(sanitize_filename_rust("../../a/tep.txt"), "tep.txt");
        assert_eq!(sanitize_filename_rust("..\\..\\s.txt"), "s.txt");
        assert_eq!(sanitize_filename_rust("...h"), "h");
        assert_eq!(sanitize_filename_rust("a/\x00\x1f\x7fb.txt"), "b.txt");
        Python::attach(|py| {
            let sys = py.import("sys")?;
            let goc = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
            sys.getattr("path")?.call_method1("insert", (0_i32, goc))?;
            let m = PyModule::new(py, "kiem_chuyen_tiep_thuan")?;
            let l = PyDict::new(py);
            l.set_item("ds_khoa", wrap_pyfunction!(ds_khoa, &m)?)?;
            l.set_item("lam_sach_content_type", wrap_pyfunction!(lam_sach_content_type, &m)?)?;
            l.set_item("lam_sach_ten_tep", wrap_pyfunction!(lam_sach_ten_tep, &m)?)?;
            l.set_item("phan_loai_loi_mac_dinh", wrap_pyfunction!(phan_loai_loi_mac_dinh, &m)?)?;
            l.set_item("phan_loai", wrap_pyfunction!(phan_loai, &m)?)?;
            l.set_item("cat_duong", wrap_pyfunction!(cat_duong, &m)?)?;
            l.set_item("che_khoa", wrap_pyfunction!(che_khoa, &m)?)?;
            l.set_item("nhan_khoa", wrap_pyfunction!(nhan_khoa, &m)?)?;
            l.set_item("doc_retry_after_so", wrap_pyfunction!(doc_retry_after_so, &m)?)?;
            let code = CString::new(r##"
import sys, types
SubL = type("SubL", (list,), {"__iter__": lambda s: iter(["a"])})
EqFail = type("EqFail", (str,), {"__str__": lambda s: s, "strip": lambda s: s, "__eq__": lambda s, o: (_ for _ in ()).throw(RuntimeError("no_eq"))})
Ct = type("Ct", (str,), {"__str__": lambda s: s, "strip": lambda s: 123 if s == "i" else str(s).replace("|", "\n")})
Mask = type("Mask", (str,), {"__str__": lambda s: s, "__getitem__": lambda s, k: "MASK"})
OneShot = type("OneShot", (str,), {"strip": lambda s: (_ for _ in ()).throw(RuntimeError("no_strip"))})
def must(exc, fn):
    try: fn()
    except exc: pass
    else: raise AssertionError(exc)
k0 = EqFail("k")
assert ds_khoa("a, b\nc  a\t\n , d") == ["a", "b", "c", "d"] and ds_khoa(SubL()) == ["a"] and ds_khoa([k0, k0]) == [k0]
assert ds_khoa(("a",)) == [] and ds_khoa(None) == [] and ds_khoa("\ud800, \ud800") == ["\ud800"]
must(RuntimeError, lambda: ds_khoa([EqFail("x"), EqFail("x")]))
assert lam_sach_content_type("  text/plain \n") == "text/plain" and lam_sach_content_type(None) == "application/octet-stream"
assert lam_sach_content_type(Ct("text/plain|")) == "text/plain\n" and lam_sach_content_type(Ct("text/plain||")) == "application/octet-stream"
must(TypeError, lambda: lam_sach_content_type(Ct("i")))
assert lam_sach_ten_tep("%2e%2e%2fa%20b.png") == "a b.png" and lam_sach_ten_tep("", None) is None
assert lam_sach_ten_tep("...") == "tep" and lam_sach_ten_tep("d/..\ud800.txt") == "\ud800.txt" and lam_sach_ten_tep("d/\ud800/...") == "tep"
assert (phan_loai_loi_mac_dinh(429), phan_loai_loi_mac_dinh(401), phan_loai_loi_mac_dinh(500), phan_loai_loi_mac_dinh(600)) == ("het_han_muc", "khoa_hong", "may_chu_loi", "khong_ro")
assert (phan_loai(200), phan_loai(400), phan_loai(404), phan_loai(413), phan_loai(501), phan_loai(418)) == ("thanh_cong", "phan_xu", "bo_qua", "bo_qua", "bo_qua", "yeu_cau_sai")
must(TypeError, lambda: phan_loai("200")); must(TypeError, lambda: phan_loai_loi_mac_dinh("500"))
assert cat_duong(["a", "b", "c"], " | ", 5) == "b | c" and cat_duong(["\ud800", "\ud801"], " > ", 4) == "\ud801"
assert che_khoa("k=khoa-gia-000090ab,s=abc", ["khoa-gia-000090ab", "abc"]) == "k=…90ab,s=…" and che_khoa(None, []) is None
assert nhan_khoa("") == "(không khoá)" and nhan_khoa("123456789012") == "…9012" and nhan_khoa(Mask("abcdefghijkl")) == "…MASK"
assert che_khoa("k=abcdefghijkl", [Mask("abcdefghijkl")]) == "k=…MASK"
must(AttributeError, lambda: che_khoa(None, ["x"]))
try:
    import app.kho as _kho
    _g = _kho.che
    try:
        _kho.che = lambda v: f"T:{str(v)[-2:]}" if v else "R"
        assert nhan_khoa("khoa-gia-000090ab") == "T:ab" and che_khoa("x khoa-gia-000090ab", ["khoa-gia-000090ab"]) == "x T:ab"
    finally: _kho.che = _g
except ImportError:
    sys.modules["app.kho"] = types.SimpleNamespace(che=lambda v: f"T:{str(v)[-2:]}" if v else "R")
    try: assert nhan_khoa("khoa-gia-000090ab") == "T:ab" and che_khoa("x khoa-gia-000090ab", ["khoa-gia-000090ab"]) == "x T:ab"
    finally: sys.modules.pop("app.kho", None)
assert (doc_retry_after_so(None), doc_retry_after_so("0"), doc_retry_after_so("15"), doc_retry_after_so("9999")) == (60.0, 1.0, 15.0, 600.0)
assert (doc_retry_after_so("nan"), doc_retry_after_so("inf"), doc_retry_after_so("-inf")) == (60.0, 600.0, 1.0)
assert doc_retry_after_so("  ") is None and doc_retry_after_so("Wed, 21 Oct 2015 07:28:00 GMT") is None
assert doc_retry_after_so(OneShot("15"), da_strip=True) == 15.0
must(AttributeError, lambda: doc_retry_after_so(123))
"##).map_err(|e| PyValueError::new_err(e.to_string()))?;
            py.run(&code, Some(&l), Some(&l))
        })
    }
}
