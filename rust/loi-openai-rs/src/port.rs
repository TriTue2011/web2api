//! Sanitizer chạy Rust; biên CPython giữ truthiness, str(), slicing, map và identity.
#![forbid(unsafe_code)]
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyInt, PyString};

use crate::unicode::printable;

/// Bỏ ANSI trước control; chỉ space còn là whitespace sau isprintable.
fn sanitize(points: &[u32]) -> String {
    let mut clean = String::new();
    let mut i = 0;
    let mut space = true;
    while let Some(&n) = points.get(i) {
        if n == 27 && points.get(i + 1) == Some(&91) {
            let mut j = i + 2;
            while points
                .get(j)
                .is_some_and(|&c| c == 59 || (48..=57).contains(&c))
            {
                j += 1;
            }
            if points
                .get(j)
                .is_some_and(|&c| (65..=90).contains(&c) || (97..=122).contains(&c))
            {
                i = j + 1;
                continue;
            }
        }
        i += 1;
        if matches!(n, 9 | 10 | 13 | 32) {
            if !space {
                clean.push(' ');
                space = true;
            }
        } else if printable(n)
            && let Some(c) = char::from_u32(n)
        {
            clean.push(c);
            space = false;
        }
    }
    let mut result = String::new();
    for (index, token) in clean.trim_end().split(' ').enumerate() {
        if index != 0 {
            result.push(' ');
        }
        result.extend(token.chars().take(120));
        if token.chars().count() > 120 {
            result.push('…');
        }
    }
    result
}

fn lam_sach(py: Python<'_>, text: Bound<'_, PyAny>, tran: Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    if !text.is_truthy()? {
        return Ok(PyString::new(py, "").into_any().unbind());
    }
    // surrogatepass giữ cả lone surrogate để bảng printable loại bỏ đúng, không thay bằng U+FFFD.
    let bytes: Vec<u8> = py
        .get_type::<PyString>()
        .getattr("encode")?
        .call1((text.str()?, "utf-32-le", "surrogatepass"))?
        .extract()?;
    let points: Vec<u32> = bytes
        .chunks_exact(4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect();
    let sach = PyString::new(py, &sanitize(&points));
    if PyInt::new(py, sach.len()?).gt(&tran)? {
        // CPython primitive giữ __index__, bigint, cận âm và TypeError của slice.
        let slice = py
            .import("builtins")?
            .getattr("slice")?
            .call1((py.None(), tran))?;
        let prefix = sach.get_item(slice)?;
        return Ok(prefix.add(PyString::new(py, "…"))?.unbind());
    }
    Ok(sach.into_any().unbind())
}

fn default_limit(n: i32) -> Py<PyAny> {
    Python::attach(|py| PyInt::new(py, n).into_any().unbind())
}

#[pyfunction]
#[pyo3(signature = (thong_diep, tran=default_limit(400)))]
pub fn lam_sach_thong_diep(
    py: Python<'_>,
    thong_diep: Bound<'_, PyAny>,
    tran: Py<PyAny>,
) -> PyResult<Py<PyAny>> {
    lam_sach(py, thong_diep, tran.into_bound(py))
}

#[pyfunction]
#[pyo3(signature = (chuoi, tran=default_limit(120)))]
pub fn nhac_lai(py: Python<'_>, chuoi: Bound<'_, PyAny>, tran: Py<PyAny>) -> PyResult<Py<PyAny>> {
    lam_sach(py, chuoi, tran.into_bound(py))
}

#[pyfunction]
pub fn loai_theo_ma(py: Python<'_>, ma: Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    // Giữ cả sửa bảng công khai tại runtime và thứ tự Python: so >= trước dict.get.
    let fallback = if ma.ge(500)? {
        "api_error"
    } else {
        "invalid_request_error"
    };
    let table = py.import("app.loi_openai_thuan")?.getattr("LOAI_THEO_MA")?;
    Ok(table.call_method1("get", (ma, fallback))?.unbind())
}

#[pyfunction]
#[pyo3(signature = (ma, thong_diep, loai=None, code=None))]
pub fn than_loi(
    py: Python<'_>,
    ma: Bound<'_, PyAny>,
    thong_diep: Bound<'_, PyAny>,
    loai: Option<Bound<'_, PyAny>>,
    code: Option<Bound<'_, PyAny>>,
) -> PyResult<Py<PyAny>> {
    let message = lam_sach(py, thong_diep, PyInt::new(py, 400).into_any())?;
    let kind = match loai {
        Some(v) if v.is_truthy()? => v.unbind(),
        _ => loai_theo_ma(py, ma.clone())?,
    };
    let error = PyDict::new(py);
    error.set_item("message", message)?;
    error.set_item("type", kind)?;
    error.set_item("code", code.unwrap_or(ma))?;
    let body = PyDict::new(py);
    body.set_item("error", error)?;
    Ok(body.into_any().unbind())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn run(s: &str) -> String {
        sanitize(&s.chars().map(u32::from).collect::<Vec<_>>())
    }
    #[test]
    fn ansi_controls_unicode_tokens() {
        assert_eq!(run("\x1b[31mĐỏ\x1b[0m\r\n\t🦀\0"), "Đỏ 🦀");
        assert_eq!(run(&"🦀".repeat(121)), "🦀".repeat(120) + "…");
        assert_eq!(run("a\u{a0}b\u{200d}c"), "abc");
        assert_eq!(run("\x1b[31:1mX"), "[31:1mX");
        assert_eq!(sanitize(&[97, 0xD800, 98]), "ab");
    }
}
