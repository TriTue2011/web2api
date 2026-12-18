//! Python bindings for `thiet_bi_thuan.py`: generated from the signatures in `port.rs` by rust-anything.
//! Regenerate with `rust-anything refresh` after changing them.

#![allow(clippy::too_many_arguments)]

use pyo3::prelude::*;

pub mod port;

fn error(message: String) -> PyErr {
    use pyo3::exceptions as e;
    /// `Err("Kind: text")` for a `Kind` the match below does not know: a built-in exception's name or
    /// `package.module.Class`, called with the text. None when it names no `Exception` subclass or the
    /// class cannot be made from the text alone (its constructor takes more arguments).
    fn named_error(kind: &str, text: &str) -> Option<PyErr> {
        Python::attach(|py| {
            // Each dotted part must be a Python identifier, by Python's own rules (`str.isidentifier`).
            let identifier = |part: &str| {
                pyo3::types::PyString::new(py, part)
                    .call_method0("isidentifier")
                    .and_then(|ok| ok.extract::<bool>())
                    .unwrap_or(false)
            };
            if !kind.split('.').all(identifier) {
                return None;
            }
            let (module, name) = kind.rsplit_once('.').unwrap_or(("builtins", kind));
            let class = py.import(module).ok()?.getattr(name).ok()?;
            let class = class.cast_into::<pyo3::types::PyType>().ok()?;
            if !class.is_subclass_of::<pyo3::exceptions::PyException>().ok()? {
                return None;
            }
            let value = class.call1((text,)).ok()?;
            if !value.is_instance(&class).ok()? {
                return None;
            }
            Some(PyErr::from_value(value))
        })
    }
    let (kind, text) = message.split_once(": ").unwrap_or(("", message.as_str()));
    let text = text.to_string();
    match kind {
        "TypeError" => e::PyTypeError::new_err(text),
        "KeyError" => e::PyKeyError::new_err(text),
        "IndexError" => e::PyIndexError::new_err(text),
        "OverflowError" => e::PyOverflowError::new_err(text),
        "ZeroDivisionError" => e::PyZeroDivisionError::new_err(text),
        "AttributeError" => e::PyAttributeError::new_err(text),
        "RuntimeError" => e::PyRuntimeError::new_err(text),
        "NotImplementedError" => e::PyNotImplementedError::new_err(text),
        "LookupError" => e::PyLookupError::new_err(text),
        "ArithmeticError" => e::PyArithmeticError::new_err(text),
        "UnicodeError" => e::PyUnicodeError::new_err(text),
        "ValueError" => e::PyValueError::new_err(text),
        _ => named_error(kind, &text).unwrap_or_else(|| e::PyValueError::new_err(message)),
    }
}

fn ma_bo_loc_inner(ma: Vec<String>) -> Result<Vec<String>, String> {
    let out = port::ma_bo_loc(ma)?;
    Ok(out)
}

/// `ma_bo_loc`.
#[pyfunction]
#[pyo3(name = "ma_bo_loc", signature = (ma))]
fn ma_bo_loc(ma: Vec<String>) -> PyResult<Vec<String>> {
    ma_bo_loc_inner(ma).map_err(error)
}

fn ma_su_kien_hop_le_inner(ma: String) -> Result<bool, String> {
    let out = port::ma_su_kien_hop_le(ma)?;
    Ok(out)
}

/// `ma_su_kien_hop_le`.
#[pyfunction]
#[pyo3(name = "ma_su_kien_hop_le", signature = (ma))]
fn ma_su_kien_hop_le(ma: String) -> PyResult<bool> {
    ma_su_kien_hop_le_inner(ma).map_err(error)
}

fn dong_sse_inner(json_su_kien: String) -> Result<String, String> {
    let out = port::dong_sse(json_su_kien)?;
    Ok(out)
}

/// `dong_sse`.
#[pyfunction]
#[pyo3(name = "dong_sse", signature = (json_su_kien))]
fn dong_sse(json_su_kien: String) -> PyResult<String> {
    dong_sse_inner(json_su_kien).map_err(error)
}

fn rui_ro_hop_le_inner(rui_ro: String, tap_hop: Vec<String>) -> Result<bool, String> {
    let out = port::rui_ro_hop_le(rui_ro, tap_hop)?;
    Ok(out)
}

/// `rui_ro_hop_le`.
#[pyfunction]
#[pyo3(name = "rui_ro_hop_le", signature = (rui_ro, tap_hop))]
fn rui_ro_hop_le(rui_ro: String, tap_hop: Vec<String>) -> PyResult<bool> {
    rui_ro_hop_le_inner(rui_ro, tap_hop).map_err(error)
}

fn ly_do_qua_dai_inner(ly_do: String) -> Result<bool, String> {
    let out = port::ly_do_qua_dai(ly_do)?;
    Ok(out)
}

/// `ly_do_qua_dai`.
#[pyfunction]
#[pyo3(name = "ly_do_qua_dai", signature = (ly_do))]
fn ly_do_qua_dai(ly_do: String) -> PyResult<bool> {
    ly_do_qua_dai_inner(ly_do).map_err(error)
}

#[pymodule]
#[pyo3(name = "_native")]
fn native_module(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(ma_bo_loc, m)?)?;
    m.add_function(wrap_pyfunction!(ma_su_kien_hop_le, m)?)?;
    m.add_function(wrap_pyfunction!(dong_sse, m)?)?;
    m.add_function(wrap_pyfunction!(rui_ro_hop_le, m)?)?;
    m.add_function(wrap_pyfunction!(ly_do_qua_dai, m)?)?;
    Ok(())
}
