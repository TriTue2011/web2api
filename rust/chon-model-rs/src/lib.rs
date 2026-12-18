//! Biên CPython mỏng cho `chon_model.py`.
#![forbid(unsafe_code)]

#[cfg(feature = "python")]
use pyo3::prelude::*;

#[cfg(feature = "python")]
pub mod port;
pub mod thuan;

#[cfg(feature = "python")]
#[pymodule]
#[pyo3(name = "_native")]
fn native_module(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(port::chon_module_cho_model, m)?)?;
    m.add_function(wrap_pyfunction!(port::chon_theo_model, m)?)?;
    m.add_function(wrap_pyfunction!(port::kiem_kha_nang, m)?)?;
    Ok(())
}
