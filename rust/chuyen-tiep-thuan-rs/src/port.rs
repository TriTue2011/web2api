//! Các hàm thuần tầng chuyển tiếp, điều phối và phân loại mã phản hồi, giữ nguyên hợp đồng CPython.
#![forbid(unsafe_code)]
use pyo3::exceptions::{PyException, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyFloat, PyInt, PyList, PySet, PyString};

fn default_f64(v: f64) -> Py<PyAny> {
    Python::attach(|py| PyFloat::new(py, v).into_any().unbind())
}

fn default_int(n: i32) -> Py<PyAny> {
    Python::attach(|py| PyInt::new(py, n).into_any().unbind())
}

fn default_str(s: &str) -> Py<PyAny> {
    Python::attach(|py| PyString::new(py, s).into_any().unbind())
}

fn is_ct_part(part: &str) -> bool {
    !part.is_empty()
        && part.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'!' | b'#' | b'$' | b'&' | b'^' | b'_' | b'.' | b'+' | b'-'
                )
        })
}

fn is_valid_content_type(s: &str) -> bool {
    let trimmed = s.strip_suffix('\n').unwrap_or(s);
    let Some((kind, subtype)) = trimmed.split_once('/') else {
        return false;
    };
    is_ct_part(kind) && is_ct_part(subtype)
}

fn sanitize_filename_rust(s: &str) -> String {
    let mut normalized = String::with_capacity(s.len());
    for c in s.chars() {
        if c == '\\' {
            normalized.push('/');
        } else if u32::from(c) > 0x1f && u32::from(c) != 0x7f {
            normalized.push(c);
        }
    }
    let after_slash = match normalized.rfind('/') {
        Some(idx) => &normalized[idx + 1..],
        None => &normalized,
    };
    after_slash.trim().trim_start_matches('.').trim().to_owned()
}

fn phan_loai_loi_mac_dinh_str(py: Python<'_>, ma: &Bound<'_, PyAny>) -> PyResult<&'static str> {
    if ma.eq(429_i32)? {
        return Ok("het_han_muc");
    }
    if ma.eq(401_i32)? || ma.eq(403_i32)? {
        return Ok("khoa_hong");
    }
    if PyInt::new(py, 500_i32).le(ma)? && ma.lt(600_i32)? {
        return Ok("may_chu_loi");
    }
    Ok("khong_ro")
}

fn che_py<'py>(py: Python<'py>, gia_tri: &Bound<'py, PyAny>) -> PyResult<Py<PyAny>> {
    Ok(py
        .import("app.kho")?
        .getattr("che")?
        .call1((gia_tri,))?
        .unbind())
}

/// Danh sách khoá từ list hoặc chuỗi (xuống dòng/dấu phẩy/khoảng trắng), bỏ trùng giữ thứ tự.
#[pyfunction]
pub fn ds_khoa(py: Python<'_>, gia_tri: Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let current = if gia_tri.is_instance_of::<PyString>() {
        gia_tri
            .call_method1("replace", (",", " "))?
            .call_method0("split")?
    } else {
        gia_tri
    };
    if !current.is_instance_of::<PyList>() {
        return Ok(PyList::empty(py).into_any().unbind());
    }
    let ra = PyList::empty(py);
    let seen = PySet::empty(py)?;
    let mut use_set = true;
    for item in current.try_iter()? {
        let k = item?;
        let cleaned = k.str()?.call_method0("strip")?;
        if !cleaned.is_truthy()? {
            continue;
        }
        if use_set && cleaned.is_exact_instance_of::<PyString>() {
            if !seen.contains(&cleaned)? {
                seen.add(&cleaned)?;
                ra.append(&cleaned)?;
            }
        } else {
            use_set = false;
            if !ra.contains(&cleaned)? {
                ra.append(&cleaned)?;
            }
        }
    }
    Ok(ra.into_any().unbind())
}

/// Chỉ nhận dạng type/subtype hợp lệ, không thì `application/octet-stream`.
#[pyfunction]
pub fn lam_sach_content_type(py: Python<'_>, ct: Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    if !ct.is_truthy()? {
        return Ok(PyString::new(py, "application/octet-stream")
            .into_any()
            .unbind());
    }
    let s = ct.str()?.call_method0("strip")?;
    let is_valid = if s.is_instance_of::<PyString>() {
        s.extract::<String>()
            .is_ok_and(|rs| is_valid_content_type(&rs))
    } else {
        py.import("re")?
            .call_method1(
                "match",
                (r"^[a-zA-Z0-9!#$&^_.+-]+/[a-zA-Z0-9!#$&^_.+-]+$", &s),
            )?
            .is_truthy()?
    };
    if is_valid {
        return Ok(s.unbind());
    }
    Ok(PyString::new(py, "application/octet-stream")
        .into_any()
        .unbind())
}

/// Làm sạch tên tệp do khách khai: không làm đường dẫn, bỏ ký tự điều khiển, bỏ `../`.
#[pyfunction]
#[pyo3(signature = (ten, mac_dinh=default_str("tep")))]
pub fn lam_sach_ten_tep(
    py: Python<'_>,
    ten: Bound<'_, PyAny>,
    mac_dinh: Py<PyAny>,
) -> PyResult<Py<PyAny>> {
    let s = if ten.is_truthy()? {
        ten.str()?.into_any()
    } else {
        PyString::new(py, "").into_any()
    };
    let s = if s.extract::<String>().is_ok_and(|rs| !rs.contains('%')) {
        s
    } else {
        let unquote = py.import("urllib.parse")?.getattr("unquote")?;
        match unquote.call1((&s,)) {
            Ok(unquoted) => unquoted,
            Err(e) if e.is_instance_of::<PyException>(py) => s,
            Err(e) => return Err(e),
        }
    };
    if let Ok(rs) = s.extract::<String>() {
        let cleaned = sanitize_filename_rust(&rs);
        if !cleaned.is_empty() {
            return Ok(PyString::new(py, &cleaned).into_any().unbind());
        }
        return Ok(mac_dinh);
    }
    let re_mod = py.import("re")?;
    let cleaned = re_mod.call_method1("sub", (r"[\x00-\x1f\x7f]", "", &s))?;
    let slashed = cleaned.call_method1("replace", ("\\", "/"))?;
    let parts = slashed.call_method1("split", ("/",))?;
    let len = parts.len()?;
    let last = parts.get_item(len.saturating_sub(1_usize))?;
    let stripped = last.call_method0("strip")?;
    let lstripped = stripped.call_method1("lstrip", (".",))?;
    let final_s = lstripped.call_method0("strip")?;
    if final_s.is_truthy()? {
        Ok(final_s.unbind())
    } else {
        Ok(mac_dinh)
    }
}

/// Phân loại lỗi mặc định theo mã trạng thái HTTP chuẩn khi không tự phân loại.
#[pyfunction]
pub fn phan_loai_loi_mac_dinh(py: Python<'_>, ma: Bound<'_, PyAny>) -> PyResult<&'static str> {
    phan_loai_loi_mac_dinh_str(py, &ma)
}

/// Phân loại mã HTTP của một bước theo mã trạng thái (không dò chữ).
#[pyfunction]
pub fn phan_loai(py: Python<'_>, ma: Bound<'_, PyAny>) -> PyResult<&'static str> {
    if PyInt::new(py, 200_i32).le(&ma)? && ma.lt(300_i32)? {
        return Ok("thanh_cong");
    }
    if ma.eq(400_i32)? {
        return Ok("phan_xu");
    }
    if ma.eq(404_i32)? || ma.eq(413_i32)? || ma.eq(501_i32)? {
        return Ok("bo_qua");
    }
    let loai = phan_loai_loi_mac_dinh_str(py, &ma)?;
    if matches!(loai, "het_han_muc" | "khoa_hong" | "may_chu_loi") {
        Ok(loai)
    } else {
        Ok("yeu_cau_sai")
    }
}

/// Nối các chặng thành tiêu đề; quá `tran` thì giữ các chặng mới nhất.
#[pyfunction]
#[pyo3(signature = (duong, noi_duong=default_str(" > "), tran=default_int(2048)))]
pub fn cat_duong(
    py: Python<'_>,
    duong: Bound<'_, PyAny>,
    noi_duong: Py<PyAny>,
    tran: Py<PyAny>,
) -> PyResult<Py<PyAny>> {
    let noi_duong = noi_duong.into_bound(py);
    let tran = tran.into_bound(py);
    let ra = noi_duong.call_method1("join", (&duong,))?;
    if PyInt::new(py, ra.len()?).le(&tran)? {
        return Ok(ra.unbind());
    }
    let rev = py
        .import("builtins")?
        .getattr("reversed")?
        .call1((&duong,))?;
    let noi_len = noi_duong.len()?;
    let mut giu: Vec<Bound<'_, PyAny>> = Vec::new();
    let mut do_dai: usize = 0;
    for item in rev.try_iter()? {
        let chang = item?;
        let sep_len = if giu.is_empty() { 0_usize } else { noi_len };
        let them = chang.len()?.saturating_add(sep_len);
        let next_len = match do_dai.checked_add(them) {
            Some(total) => PyInt::new(py, total).into_any(),
            None => PyInt::new(py, do_dai).add(PyInt::new(py, them))?,
        };
        if next_len.gt(&tran)? {
            break;
        }
        giu.push(chang);
        do_dai = do_dai.saturating_add(them);
    }
    giu.reverse();
    let giu_list = PyList::new(py, giu)?;
    Ok(noi_duong.call_method1("join", (giu_list,))?.unbind())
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
        let replace = vb.getattr("replace")?;
        let masked = che_py(py, &chuoi)?;
        vb = replace.call1((chuoi, masked))?;
    }
    Ok(vb.unbind())
}

/// Nhãn hiển thị đã che của khoá, hoặc `«(không khoá)»` nếu rỗng.
#[pyfunction]
pub fn nhan_khoa<'py>(py: Python<'py>, khoa: Bound<'py, PyAny>) -> PyResult<Py<PyAny>> {
    if !khoa.is_truthy()? {
        return Ok(PyString::new(py, "(không khoá)").into_any().unbind());
    }
    che_py(py, &khoa)
}

/// Đọc Retry-After dạng số giây kẹp trong `[1, tran]`; trả `None` nếu không phải số.
#[pyfunction]
#[pyo3(signature = (gia_tri, mac_dinh=default_f64(60.0), tran=default_f64(600.0), da_strip=None))]
pub fn doc_retry_after_so(
    py: Python<'_>,
    gia_tri: Bound<'_, PyAny>,
    mac_dinh: Py<PyAny>,
    tran: Py<PyAny>,
    da_strip: Option<Bound<'_, PyAny>>,
) -> PyResult<Py<PyAny>> {
    let already_stripped = match da_strip {
        Some(v) => v.is_truthy()?,
        None => false,
    };
    let s = if already_stripped {
        gia_tri
    } else if !gia_tri.is_truthy()? {
        return Ok(mac_dinh);
    } else {
        gia_tri.call_method0("strip")?
    };
    let float_fn = py.import("builtins")?.getattr("float")?;
    let giay = match float_fn.call1((&s,)) {
        Ok(val) => val,
        Err(e) if e.is_instance_of::<PyValueError>(py) => return Ok(py.None()),
        Err(e) => return Err(e),
    };
    if giay.ne(&giay)? {
        return Ok(mac_dinh);
    }
    let builtins = py.import("builtins")?;
    let lower = builtins
        .getattr("max")?
        .call1((giay, PyFloat::new(py, 1.0)))?;
    let clamped = builtins.getattr("min")?.call1((lower, tran))?;
    Ok(clamped.unbind())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pyo3::types::{PyDict, PyModule};
    use std::ffi::CString;

    #[test]
    fn kiem_tra_helper_rust() {
        assert!(is_valid_content_type("text/plain"));
        assert!(is_valid_content_type("text/plain\n"));
        assert!(is_valid_content_type("application/vnd.api+json"));
        assert!(is_valid_content_type("A0!#$&^_.+-/z9!#$&^_.+-"));
        assert!(!is_valid_content_type(""));
        assert!(!is_valid_content_type("text"));
        assert!(!is_valid_content_type("/plain"));
        assert!(!is_valid_content_type("text/"));
        assert!(!is_valid_content_type("a/b/c"));
        assert!(!is_valid_content_type("text/plain; charset=utf-8"));
        assert!(!is_valid_content_type("tëxt/plain"));
        assert!(!is_valid_content_type("text/plain\n\n"));
        assert!(!is_valid_content_type("text/plain\r\n"));
        assert!(!is_valid_content_type("\ntext/plain"));

        assert_eq!(sanitize_filename_rust("../../thu_muc/tep.txt"), "tep.txt");
        assert_eq!(sanitize_filename_rust("..\\..\\secret.txt"), "secret.txt");
        assert_eq!(sanitize_filename_rust("...hidden"), "hidden");
        assert_eq!(sanitize_filename_rust(".. .a"), ".a");
        assert_eq!(sanitize_filename_rust("..."), "");
        assert_eq!(sanitize_filename_rust("a/\x00\x1f\x7fb.txt"), "b.txt");
    }

    #[test]
    fn hanh_vi_python_day_du() -> PyResult<()> {
        Python::attach(|py| {
            let sys = py.import("sys")?;
            sys.getattr("path")?.call_method1(
                "insert",
                (0_i32, concat!(env!("CARGO_MANIFEST_DIR"), "/../..")),
            )?;
            let module = PyModule::new(py, "kiem_chuyen_tiep_thuan")?;
            module.add_function(wrap_pyfunction!(ds_khoa, &module)?)?;
            module.add_function(wrap_pyfunction!(lam_sach_content_type, &module)?)?;
            module.add_function(wrap_pyfunction!(lam_sach_ten_tep, &module)?)?;
            module.add_function(wrap_pyfunction!(phan_loai_loi_mac_dinh, &module)?)?;
            module.add_function(wrap_pyfunction!(phan_loai, &module)?)?;
            module.add_function(wrap_pyfunction!(cat_duong, &module)?)?;
            module.add_function(wrap_pyfunction!(che_khoa, &module)?)?;
            module.add_function(wrap_pyfunction!(nhan_khoa, &module)?)?;
            module.add_function(wrap_pyfunction!(doc_retry_after_so, &module)?)?;
            let code = CString::new(
                r##"
class SubStr(str):
    pass

class SubList(list):
    def __iter__(self):
        return iter(["a"])

assert ds_khoa("a, b\nc  a\t\n , d") == ["a", "b", "c", "d"]
assert ds_khoa(SubStr("k1, k2 k1")) == ["k1", "k2"]
assert ds_khoa(SubList()) == ["a"]
assert ds_khoa(["  x ", 1, "1", "", "x", " y "]) == ["x", "1", "y"]
assert ds_khoa(("a", "b")) == []
assert ds_khoa(None) == []
assert ds_khoa("\ud800, \ud801, \ud800") == ["\ud800", "\ud801"]

class EqFailStr(str):
    def __str__(self):
        return self
    def strip(self):
        return self
    def __eq__(self, other):
        raise RuntimeError("không được gọi __eq__ khi cùng đối tượng")

k_id = EqFailStr("khoa-dong-nhat")
kq_id = ds_khoa([k_id, k_id])
assert len(kq_id) == 1 and kq_id[0] is k_id
try:
    ds_khoa([EqFailStr("x"), EqFailStr("x")])
except RuntimeError:
    pass
else:
    raise AssertionError("cần RuntimeError")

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

assert lam_sach_content_type("  text/plain \n") == "text/plain"
assert lam_sach_content_type("application/vnd.api+json") == "application/vnd.api+json"
assert lam_sach_content_type("text/plain; charset=utf-8") == "application/octet-stream"
assert lam_sach_content_type("a/b/c") == "application/octet-stream"
assert lam_sach_content_type("") == "application/octet-stream"
assert lam_sach_content_type(None) == "application/octet-stream"
assert lam_sach_content_type("\ud800/plain") == "application/octet-stream"
assert lam_sach_content_type(CtKeep("x")) == "text/plain\n"
assert lam_sach_content_type(CtBad2("x")) == "application/octet-stream"
try:
    lam_sach_content_type(CtNonStr("x"))
except TypeError:
    pass
else:
    raise AssertionError("cần TypeError")

assert lam_sach_ten_tep("../../thu_muc/tep.txt") == "tep.txt"
assert lam_sach_ten_tep("..\\..\\secret.txt") == "secret.txt"
assert lam_sach_ten_tep("%2e%2e%2fanh%20dep.png") == "anh dep.png"
assert lam_sach_ten_tep("...hidden") == "hidden"
assert lam_sach_ten_tep(".. .a") == ".a"
assert lam_sach_ten_tep("...") == "tep"
assert lam_sach_ten_tep("", "khac") == "khac"
assert lam_sach_ten_tep("", None) is None
assert lam_sach_ten_tep("dir/\x00\x1f\x7fb.txt") == "b.txt"
assert lam_sach_ten_tep("dir/..\ud800.txt") == "\ud800.txt"
assert lam_sach_ten_tep("dir/\ud800/...") == "tep"

assert phan_loai_loi_mac_dinh(429) == "het_han_muc"
assert phan_loai_loi_mac_dinh(401) == "khoa_hong"
assert phan_loai_loi_mac_dinh(403) == "khoa_hong"
assert phan_loai_loi_mac_dinh(500) == "may_chu_loi"
assert phan_loai_loi_mac_dinh(599) == "may_chu_loi"
assert phan_loai_loi_mac_dinh(600) == "khong_ro"
assert phan_loai_loi_mac_dinh(400) == "khong_ro"

assert phan_loai(200) == "thanh_cong"
assert phan_loai(299) == "thanh_cong"
assert phan_loai(300) == "yeu_cau_sai"
assert phan_loai(400) == "phan_xu"
assert phan_loai(404) == "bo_qua"
assert phan_loai(413) == "bo_qua"
assert phan_loai(501) == "bo_qua"
assert phan_loai(429) == "het_han_muc"
assert phan_loai(401) == "khoa_hong"
assert phan_loai(502) == "may_chu_loi"
assert phan_loai(418) == "yeu_cau_sai"

for bad_call in [lambda: phan_loai_loi_mac_dinh("500"), lambda: phan_loai("200")]:
    try:
        bad_call()
    except TypeError:
        pass
    else:
        raise AssertionError("cần TypeError")

assert cat_duong(["a", "b", "c"]) == "a > b > c"
assert cat_duong(["a", "b", "c"], " | ", 5) == "b | c"
assert cat_duong(["a", "b", "c"], noi_duong="/", tran=3) == "b/c"
assert cat_duong(["abcde"], tran=4) == ""
assert cat_duong(["\ud800", "\ud801"], " > ", 4) == "\ud801"

assert che_khoa("key=khoa-gia-000090ab, short=abc", ["khoa-gia-000090ab", "abc"]) == "key=…90ab, short=…"
assert che_khoa(None, []) is None
try:
    che_khoa(None, ["x"])
except AttributeError:
    pass
else:
    raise AssertionError("cần AttributeError")

sur_key = "k" * 8 + "\ud800abc"
assert che_khoa("x=" + sur_key, [sur_key]) == "x=…\ud800abc"

assert nhan_khoa("") == "(không khoá)"
assert nhan_khoa(None) == "(không khoá)"
assert nhan_khoa("ngan") == "…"
assert nhan_khoa("123456789012") == "…9012"
assert nhan_khoa(sur_key) == "…\ud800abc"

class MaskStr(str):
    def __str__(self):
        return self
    def __getitem__(self, key):
        return "MASK"

k_mask = MaskStr("abcdefghijkl")
assert nhan_khoa(k_mask) == "…MASK"
assert che_khoa("k=abcdefghijkl", [k_mask]) == "k=…MASK"

import app.kho as _kho
_goc_che = _kho.che
try:
    _kho.che = lambda v: f"TUY_CHINH:{str(v)[-2:]}" if v else "RONG"
    assert nhan_khoa("khoa-gia-000090ab") == "TUY_CHINH:ab"
    assert che_khoa("loi khoa-gia-000090ab", ["khoa-gia-000090ab"]) == "loi TUY_CHINH:ab"
finally:
    _kho.che = _goc_che

assert doc_retry_after_so(None) == 60.0
assert doc_retry_after_so("") == 60.0
assert doc_retry_after_so("  ") is None
assert doc_retry_after_so("0") == 1.0
assert doc_retry_after_so("15") == 15.0
assert doc_retry_after_so("9999") == 600.0
assert doc_retry_after_so("nan") == 60.0
assert doc_retry_after_so("inf") == 600.0
assert doc_retry_after_so("-inf") == 1.0
assert doc_retry_after_so("Wed, 21 Oct 2015 07:28:00 GMT") is None
class OneShotStr(str):
    def strip(self):
        raise RuntimeError("không được gọi strip")

assert doc_retry_after_so(OneShotStr("15"), da_strip=True) == 15.0

try:
    doc_retry_after_so(123)
except AttributeError:
    pass
else:
    raise AssertionError("cần AttributeError")
"##,
            )
            .map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))?;
            let locals = PyDict::new(py);
            locals.set_item("ds_khoa", module.getattr("ds_khoa")?)?;
            locals.set_item(
                "lam_sach_content_type",
                module.getattr("lam_sach_content_type")?,
            )?;
            locals.set_item("lam_sach_ten_tep", module.getattr("lam_sach_ten_tep")?)?;
            locals.set_item(
                "phan_loai_loi_mac_dinh",
                module.getattr("phan_loai_loi_mac_dinh")?,
            )?;
            locals.set_item("phan_loai", module.getattr("phan_loai")?)?;
            locals.set_item("cat_duong", module.getattr("cat_duong")?)?;
            locals.set_item("che_khoa", module.getattr("che_khoa")?)?;
            locals.set_item("nhan_khoa", module.getattr("nhan_khoa")?)?;
            locals.set_item("doc_retry_after_so", module.getattr("doc_retry_after_so")?)?;
            py.run(&code, Some(&locals), Some(&locals))
        })
    }
}
