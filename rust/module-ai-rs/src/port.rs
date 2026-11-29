//! SSE framing and JSON encoding; unsupported Python objects retain the exact oracle.
#![forbid(unsafe_code)]
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyBytes, PyDict, PyInt, PyList, PyString};

// Bounded recursion; cycles, floats, subclasses and surrogates use CPython's JSON contract.
fn json(v: &Bound<'_, PyAny>, depth: usize) -> Option<String> {
    if depth > 64 {
        return None;
    }
    if v.is_none() {
        return Some("null".into());
    }
    if v.is_exact_instance_of::<PyBool>() {
        return v.extract::<bool>().ok().map(|b| b.to_string());
    }
    if v.is_exact_instance_of::<PyInt>() {
        return v.str().ok()?.extract().ok();
    }
    if v.is_exact_instance_of::<PyString>() {
        return serde_json::to_string(&v.extract::<String>().ok()?).ok();
    }
    if v.is_exact_instance_of::<PyList>() {
        let items = v
            .cast::<PyList>()
            .ok()?
            .iter()
            .map(|x| json(&x, depth + 1))
            .collect::<Option<Vec<_>>>()?;
        return Some(format!("[{}]", items.join(", ")));
    }
    if v.is_exact_instance_of::<PyDict>() {
        let items = v
            .cast::<PyDict>()
            .ok()?
            .iter()
            .map(|(k, v)| {
                if !k.is_exact_instance_of::<PyString>() {
                    return None;
                }
                Some(format!(
                    "{}: {}",
                    json(&k, depth + 1)?,
                    json(&v, depth + 1)?
                ))
            })
            .collect::<Option<Vec<_>>>()?;
        return Some(format!("{{{}}}", items.join(", ")));
    }
    None
}
fn frame<'py>(py: Python<'py>, text: &str) -> Bound<'py, PyBytes> {
    PyBytes::new(py, format!("data: {text}\n\n").as_bytes())
}
#[pyfunction]
pub fn dong_sse<'py>(py: Python<'py>, du_lieu: Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    if du_lieu.is_exact_instance_of::<PyString>()
        && let Ok(s) = du_lieu.extract::<String>()
    {
        return Ok(frame(py, &s).into_any());
    }
    py.import("app.module_ai_thuan")?
        .getattr("dong_sse")?
        .call1((du_lieu,))
}
#[pyfunction]
pub fn ma_hoa_sse<'py>(
    py: Python<'py>,
    doi_tuong: Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    if let Some(s) = json(&doi_tuong, 0) {
        return Ok(frame(py, &s).into_any());
    }
    py.import("app.module_ai_thuan")?
        .getattr("ma_hoa_sse")?
        .call1((doi_tuong,))
}
#[pyfunction]
#[pyo3(signature = (model, ma_hoi, luc, delta, ket_thuc=None))]
pub fn chunk_sse<'py>(
    py: Python<'py>,
    model: Bound<'py, PyAny>,
    ma_hoi: Bound<'py, PyAny>,
    luc: Bound<'py, PyAny>,
    delta: Bound<'py, PyAny>,
    ket_thuc: Option<Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let choice = PyDict::new(py);
    choice.set_item("index", 0)?;
    choice.set_item("delta", delta)?;
    choice.set_item("finish_reason", ket_thuc)?;
    let obj = PyDict::new(py);
    obj.set_item("id", ma_hoi)?;
    obj.set_item("object", "chat.completion.chunk")?;
    obj.set_item("created", luc)?;
    obj.set_item("model", model)?;
    obj.set_item("choices", PyList::new(py, [choice])?)?;
    ma_hoa_sse(py, obj.into_any())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unicode_order_and_cycle() -> PyResult<()> {
        Python::attach(|py| {
            let obj = PyDict::new(py);
            obj.set_item("z", "Xin chào 👋\n\0")?;
            obj.set_item("a", true)?;
            assert_eq!(
                json(obj.as_any(), 0).as_deref(),
                Some("{\"z\": \"Xin chào 👋\\n\\u0000\", \"a\": true}")
            );
            obj.set_item("cycle", &obj)?;
            assert!(json(obj.as_any(), 0).is_none());
            assert_eq!(frame(py, "[DONE]").as_bytes(), b"data: [DONE]\n\n");
            Ok(())
        })
    }
}
