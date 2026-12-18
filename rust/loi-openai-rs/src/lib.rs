//! Binding CPython mỏng; không dùng scaffold i64/serde làm mất kiểu/identity.
#![forbid(unsafe_code)]

#[cfg(feature = "python")]
use pyo3::prelude::*;

#[cfg(feature = "python")]
pub mod port;
pub mod thuan;
mod unicode;

#[cfg(feature = "python")]
#[pymodule]
#[pyo3(name = "_native")]
fn native_module(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(port::lam_sach_thong_diep, m)?)?;
    m.add_function(wrap_pyfunction!(port::nhac_lai, m)?)?;
    m.add_function(wrap_pyfunction!(port::loai_theo_ma, m)?)?;
    m.add_function(wrap_pyfunction!(port::than_loi, m)?)?;
    m.add("UNICODE_VERSION", unicode::UNICODE_VERSION)?;
    Ok(())
}
