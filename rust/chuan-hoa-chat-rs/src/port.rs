//! Thuật toán chuẩn hoá ở Rust; codec JSON CPython giữ bytes, bigint, float và lỗi.
#![forbid(unsafe_code)]
use pyo3::exceptions::{PyRecursionError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyBytes, PyDict, PyInt, PyList, PySet};

fn loads<'py>(py: Python<'py>, body: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyAny>>> {
    match py.import("json")?.call_method1("loads", (body,)) {
        Ok(value) => Ok(Some(value)),
        Err(e)
            if e.is_instance_of::<PyValueError>(py) || e.is_instance_of::<PyRecursionError>(py) =>
        {
            Ok(None)
        }
        Err(e) => Err(e),
    }
}
fn dumps<'py>(py: Python<'py>, value: &Bound<'py, PyAny>) -> PyResult<Vec<u8>> {
    let kw = PyDict::new(py);
    kw.set_item("ensure_ascii", false)?;
    py.import("json")?
        .call_method("dumps", (value,), Some(&kw))?
        .call_method1("encode", ("utf-8",))?
        .extract()
}
fn choices<'py>(value: Option<&Bound<'py, PyAny>>) -> PyResult<Option<Bound<'py, PyList>>> {
    let Some(dict) = value.and_then(|v| v.cast::<PyDict>().ok()) else {
        return Ok(None);
    };
    Ok(dict
        .get_item("choices")?
        .and_then(|v| v.cast_into::<PyList>().ok()))
}
fn has_tools(choice: &Bound<'_, PyDict>) -> PyResult<bool> {
    let message = choice.get_item("message")?;
    let msg = match message {
        Some(m) if m.is_truthy()? => Some(m),
        _ => choice.get_item("delta")?,
    };
    let Some(dict) = msg.as_ref().and_then(|m| m.cast::<PyDict>().ok()) else {
        return Ok(false);
    };
    Ok(dict
        .get_item("tool_calls")?
        .and_then(|v| v.cast_into::<PyList>().ok())
        .is_some_and(|v| !v.is_empty()))
}
#[pyfunction]
pub fn chuan_hoa_chat_thuong(py: Python<'_>, noi_dung: Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let value = loads(py, &noi_dung)?;
    let mut changed = false;
    if let Some(items) = choices(value.as_ref())? {
        for item in items.iter() {
            let Ok(choice) = item.cast::<PyDict>() else {
                continue;
            };
            let reason = choice.get_item("finish_reason")?;
            if has_tools(choice)?
                && match reason {
                    None => true,
                    Some(r) => r.is_none() || r.eq("stop")?,
                }
            {
                choice.set_item("finish_reason", "tool_calls")?;
                changed = true;
            }
        }
    }
    if changed && let Some(v) = value {
        return Ok(PyBytes::new(py, &dumps(py, &v)?).into_any().unbind());
    }
    Ok(noi_dung.unbind())
}
fn whitespace(c: &u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\r' | b'\n' | 11 | 12)
}
fn trim(mut b: &[u8]) -> &[u8] {
    while b.first().is_some_and(whitespace) {
        b = &b[1..];
    }
    while b.last().is_some_and(whitespace) {
        b = &b[..b.len() - 1];
    }
    b
}
#[pyfunction]
pub fn chuan_hoa_khuc_stream(
    py: Python<'_>,
    su_kien: Bound<'_, PyBytes>,
    choices_co_tool: Bound<'_, PySet>,
) -> PyResult<Py<PyAny>> {
    let body = su_kien.as_bytes();
    if !body.windows(5).any(|w| w == b"data:") {
        return Ok(su_kien.into_any().unbind());
    }
    let mut changed = false;
    let mut output = Vec::with_capacity(body.len());
    for (i, line) in body.split(|b| *b == b'\n').enumerate() {
        if i > 0 {
            output.push(b'\n');
        }
        let stripped = trim(line);
        let value = if stripped.starts_with(b"data:") && trim(&stripped[5..]) != b"[DONE]" {
            loads(py, &PyBytes::new(py, &stripped[5..]).into_any())?
        } else {
            None
        };
        let mut line_changed = false;
        if let Some(items) = choices(value.as_ref())? {
            for item in items.iter() {
                let Ok(choice) = item.cast::<PyDict>() else {
                    continue;
                };
                let index = choice
                    .get_item("index")?
                    .unwrap_or_else(|| PyInt::new(py, 0).into_any());
                if !index.is_instance_of::<PyInt>() || index.is_instance_of::<PyBool>() {
                    continue;
                }
                if has_tools(choice)? {
                    choices_co_tool.add(&index)?;
                }
                if choice
                    .get_item("finish_reason")?
                    .is_some_and(|r| r.eq("stop").unwrap_or(false))
                    && choices_co_tool.contains(&index)?
                {
                    choice.set_item("finish_reason", "tool_calls")?;
                    line_changed = true;
                }
            }
        }
        if line_changed {
            changed = true;
            output.extend_from_slice(b"data: ");
            if let Some(v) = value {
                output.extend_from_slice(&dumps(py, &v)?);
            }
            let end = line
                .iter()
                .rposition(|c| !whitespace(c))
                .map_or(0, |p| p + 1);
            output.extend_from_slice(&line[end..]);
        } else {
            output.extend_from_slice(line);
        }
    }
    if changed {
        Ok(PyBytes::new(py, &output).into_any().unbind())
    } else {
        Ok(su_kien.into_any().unbind())
    }
}
#[pyfunction]
pub fn chuan_hoa_sse(
    py: Python<'_>,
    su_kien: Bound<'_, PyBytes>,
    chi_so: Bound<'_, PyAny>,
) -> PyResult<Py<PyAny>> {
    let builtins = py.import("builtins")?;
    let state = builtins
        .getattr("set")?
        .call1((chi_so,))?
        .cast_into::<PySet>()?;
    let body = chuan_hoa_khuc_stream(py, su_kien, state.clone())?;
    let result = PyDict::new(py);
    result.set_item("body", body)?;
    result.set_item("state", builtins.getattr("sorted")?.call1((state,))?)?;
    Ok(result.into_any().unbind())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn trim_matches_python_byte_whitespace() {
        assert_eq!(trim(b"\x0b \tdata: x\r\x0c"), b"data: x");
        assert_eq!(trim(b"\x85x\xa0"), b"\x85x\xa0");
    }
    #[test]
    fn stream_updates_state_then_stop_and_preserves_crlf() -> PyResult<()> {
        Python::attach(|py| {
            let state = PySet::empty(py)?;
            let tool = PyBytes::new(
                py,
                b"data: {\"choices\":[{\"delta\":{\"tool_calls\":[1]}}]}\r\n\r\n",
            );
            chuan_hoa_khuc_stream(py, tool, state.clone())?;
            assert!(state.contains(0)?);
            let stop = PyBytes::new(
                py,
                b"data: {\"choices\":[{\"finish_reason\":\"stop\"}]}\r\n\r\n",
            );
            let result = chuan_hoa_khuc_stream(py, stop, state)?;
            assert_eq!(
                result.bind(py).extract::<Vec<u8>>()?,
                b"data: {\"choices\": [{\"finish_reason\": \"tool_calls\"}]}\r\n\r\n"
            );
            Ok(())
        })
    }
}
