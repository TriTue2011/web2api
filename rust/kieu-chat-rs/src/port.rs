//! Kiểm kiểu và giới hạn số nguyên theo đúng kieu_chat.py.
//! Dùng PyInt trực tiếp: không ép i64/f64, giữ cả lớp con và đối tượng trả về.
#![forbid(unsafe_code)]
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyInt, PyString};

fn loi(
    py: Python<'_>,
    mau: &str,
    ten: &Bound<'_, PyAny>,
    tran: Option<&Bound<'_, PyAny>>,
) -> PyResult<Py<PyAny>> {
    let message = PyString::new(py, mau).call_method1("format", (ten, tran))?;
    let kwargs = PyDict::new(py);
    kwargs.set_item("code", "invalid_request")?;
    let exc = py
        .import("app.loi_openai")?
        .getattr("LoiOpenAI")?
        .call((400, message), Some(&kwargs))?;
    Err(PyErr::from_value(exc))
}

/// Cùng chữ ký và thứ tự kiểm như Python; chỉ giữ các primitive của CPython ở cầu nối.
#[pyfunction]
#[pyo3(signature = (gia_tri, ten, *, toi_thieu=None, toi_da=None))]
pub fn so_nguyen_chat<'py>(
    py: Python<'py>,
    gia_tri: Bound<'py, PyAny>,
    ten: Bound<'py, PyAny>,
    toi_thieu: Option<Bound<'py, PyAny>>,
    toi_da: Option<Bound<'py, PyAny>>,
) -> PyResult<Py<PyAny>> {
    if gia_tri.is_instance_of::<PyBool>() || !gia_tri.is_instance_of::<PyInt>() {
        return loi(py, "«{0}» phải là số nguyên", &ten, None);
    }
    if let Some(ref min) = toi_thieu
        && gia_tri.lt(min)?
    {
        return loi(py, "«{0}» phải ≥ {1}", &ten, Some(min));
    }
    if let Some(ref max) = toi_da
        && gia_tri.gt(max)?
    {
        return loi(py, "«{0}» phải ≤ {1}", &ten, Some(max));
    }
    Ok(gia_tri.unbind())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pyo3::types::PyModule;
    use std::ffi::CString;

    #[test]
    fn giu_so_lon_va_loi_day_du() -> PyResult<()> {
        Python::attach(|py| {
            let sys = py.import("sys")?;
            sys.getattr("path")?
                .call_method1("insert", (0, concat!(env!("CARGO_MANIFEST_DIR"), "/../..")))?;
            let module = PyModule::new(py, "kiem_rust")?;
            module.add_function(wrap_pyfunction!(so_nguyen_chat, &module)?)?;
            let code = CString::new(r#"
from app.loi_openai import LoiOpenAI
n = 10**400
assert check(n, 'số') is n
for value, opts, text in [(True, {}, 'số nguyên'), (1.0, {}, 'số nguyên'), (0, {'toi_thieu': 1}, '≥ 1'), (n, {'toi_da': 10}, '≤ 10')]:
    try:
        check(value, 'trường 🦀', **opts)
    except LoiOpenAI as e:
        assert e.ma == 400 and e.code == 'invalid_request'
        assert text in str(e)
    else:
        raise AssertionError('cần lỗi 400')
assert check(7, 'số', toi_thieu=7, toi_da=7) == 7
"#).map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))?;
            let locals = PyDict::new(py);
            locals.set_item("check", module.getattr("so_nguyen_chat")?)?;
            py.run(&code, Some(&locals), Some(&locals))
        })
    }
}
