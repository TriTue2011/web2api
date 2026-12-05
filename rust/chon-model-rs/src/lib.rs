//! Biên CPython mỏng cho `chon_model.py`.
#![forbid(unsafe_code)]
use pyo3::prelude::*;

pub mod port;

#[pymodule]
#[pyo3(name = "_native")]
fn native_module(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(port::chon_module_cho_model, m)?)?;
    m.add_function(wrap_pyfunction!(port::chon_theo_model, m)?)?;
    m.add_function(wrap_pyfunction!(port::kiem_kha_nang, m)?)?;
    Ok(())
}
