//! PyO3 abi3 boundary; Python keeps module loading and live stream ownership.
#![forbid(unsafe_code)]
use pyo3::prelude::*;
pub mod port;
#[pymodule]
#[pyo3(name = "_native")]
fn native_module(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(port::dong_sse, m)?)?;
    m.add_function(wrap_pyfunction!(port::ma_hoa_sse, m)?)?;
    m.add_function(wrap_pyfunction!(port::chunk_sse, m)?)?;
    Ok(())
}
