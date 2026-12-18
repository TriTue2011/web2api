//! Biên CPython mỏng; không chuyển JSON sang serde để giữ hợp đồng byte chính xác.
#![forbid(unsafe_code)]

#[cfg(feature = "python")]
use pyo3::prelude::*;

#[cfg(feature = "python")]
pub mod port;
#[cfg(feature = "json")]
pub mod thuan;

#[cfg(feature = "python")]
#[pymodule]
#[pyo3(name = "_native")]
fn native_module(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(port::chuan_hoa_chat_thuong, m)?)?;
    m.add_function(wrap_pyfunction!(port::chuan_hoa_sse, m)?)?;
    m.add_function(wrap_pyfunction!(port::chuan_hoa_khuc_stream, m)?)?;
    Ok(())
}
