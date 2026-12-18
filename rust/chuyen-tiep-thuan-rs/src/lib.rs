//! Biên CPython mỏng cho `chuyen_tiep_thuan.py`.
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
    m.add_function(wrap_pyfunction!(port::ds_khoa, m)?)?;
    m.add_function(wrap_pyfunction!(port::lam_sach_content_type, m)?)?;
    m.add_function(wrap_pyfunction!(port::lam_sach_ten_tep, m)?)?;
    m.add_function(wrap_pyfunction!(port::phan_loai_loi_mac_dinh, m)?)?;
    m.add_function(wrap_pyfunction!(port::phan_loai, m)?)?;
    m.add_function(wrap_pyfunction!(port::cat_duong, m)?)?;
    m.add_function(wrap_pyfunction!(port::che_khoa, m)?)?;
    m.add_function(wrap_pyfunction!(port::nhan_khoa, m)?)?;
    m.add_function(wrap_pyfunction!(port::doc_retry_after_so, m)?)?;
    Ok(())
}
