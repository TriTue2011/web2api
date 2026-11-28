//! Cầu nối PyO3: giữ PyInt tuỳ ý và ngoại lệ có cấu trúc của lõi.
//! rust-anything 4.1 scaffold dùng i64 và chỉ dựng ngoại lệ một đối số;
//! binding mỏng này thay phần sinh đó. Không chạy refresh lên bản tuỳ chỉnh.
#![forbid(unsafe_code)]
use pyo3::prelude::*;
pub mod port;
#[pymodule]
#[pyo3(name = "_native")]
fn native_module(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(port::so_nguyen_chat, m)?)?;
    Ok(())
}
