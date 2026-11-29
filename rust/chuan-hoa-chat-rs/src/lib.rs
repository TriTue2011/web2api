//! Biên CPython mỏng; không chuyển JSON sang serde để giữ hợp đồng byte chính xác.
#![forbid(unsafe_code)]
use pyo3::prelude::*;
pub mod port;
#[pymodule]
#[pyo3(name = "_native")]
fn native_module(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(port::chuan_hoa_chat_thuong, m)?)?;
    m.add_function(wrap_pyfunction!(port::chuan_hoa_sse, m)?)?;
    m.add_function(wrap_pyfunction!(port::chuan_hoa_khuc_stream, m)?)?;
    Ok(())
}
