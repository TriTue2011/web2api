//! Chọn model/combo và kiểm tra khả năng trên snapshot thuần, giữ nguyên hợp đồng CPython.
#![forbid(unsafe_code)]
use pyo3::exceptions::PyTypeError;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList, PySet, PyString};

enum ModuleChoice<'py> {
    Ok {
        id: Bound<'py, PyAny>,
        tien_to: Option<Bound<'py, PyAny>>,
    },
    Err {
        ma: i32,
        code: &'static str,
        thong_diep: Bound<'py, PyAny>,
    },
}

fn is_valid_id(s: &str) -> bool {
    let b = s.as_bytes();
    (2..=41).contains(&b.len())
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b[1..]
            .iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_' || *c == b'-')
}

fn is_valid_id_py(obj: &Bound<'_, PyAny>) -> bool {
    obj.is_instance_of::<PyString>() && obj.extract::<String>().is_ok_and(|s| is_valid_id(&s))
}

fn muc_list<'py>(
    snapshot: &Bound<'py, PyDict>,
    key: &str,
) -> PyResult<Option<Bound<'py, PyList>>> {
    Ok(snapshot
        .get_item(key)?
        .and_then(|v| v.cast_into::<PyList>().ok()))
}

fn dang_chay<'py>(snapshot: &Bound<'py, PyDict>) -> PyResult<Vec<Bound<'py, PyAny>>> {
    let Some(items) = muc_list(snapshot, "dang_chay")? else {
        return Ok(Vec::new());
    };
    Ok(items
        .iter()
        .filter(|x| x.is_instance_of::<PyString>())
        .collect())
}

fn tim_theo_tien_to<'py>(
    snapshot: &Bound<'py, PyDict>,
    tien_to: &Bound<'py, PyAny>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    for key in ["catalog", "tu_xa"] {
        let Some(items) = muc_list(snapshot, key)? else {
            continue;
        };
        for muc in items.iter() {
            let Ok(dict) = muc.cast::<PyDict>() else {
                continue;
            };
            let Some(tt) = dict.get_item("tien_to")? else {
                continue;
            };
            let Some(id) = dict.get_item("id")? else {
                continue;
            };
            if tt.is_instance_of::<PyString>()
                && tt.eq(tien_to)?
                && id.is_instance_of::<PyString>()
            {
                return Ok(Some(id));
            }
        }
    }
    Ok(None)
}

fn tien_to_cua<'py>(
    snapshot: &Bound<'py, PyDict>,
    id: &Bound<'py, PyAny>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    for key in ["catalog", "tu_xa"] {
        let Some(items) = muc_list(snapshot, key)? else {
            continue;
        };
        for muc in items.iter() {
            let Ok(dict) = muc.cast::<PyDict>() else {
                continue;
            };
            if let Some(muc_id) = dict.get_item("id")?
                && muc_id.eq(id)?
            {
                return Ok(dict
                    .get_item("tien_to")?
                    .filter(|tt| tt.is_instance_of::<PyString>()));
            }
        }
    }
    Ok(None)
}

fn ten_catalog<'py>(
    snapshot: &Bound<'py, PyDict>,
    id: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    if let Some(items) = muc_list(snapshot, "catalog")? {
        for muc in items.iter() {
            let Ok(dict) = muc.cast::<PyDict>() else {
                continue;
            };
            if let Some(muc_id) = dict.get_item("id")?
                && muc_id.eq(id)?
            {
                return Ok(dict
                    .get_item("ten")?
                    .filter(|ten| ten.is_instance_of::<PyString>())
                    .unwrap_or_else(|| id.clone()));
            }
        }
    }
    Ok(id.clone())
}

fn partition_slash<'py>(
    py: Python<'py>,
    model: &Bound<'py, PyAny>,
) -> PyResult<(Bound<'py, PyAny>, bool, Bound<'py, PyAny>)> {
    let tup = py
        .get_type::<PyString>()
        .getattr("partition")?
        .call1((model, "/"))?;
    let tien_to = tup.get_item(0_usize)?;
    let co_gach = tup.get_item(1_usize)?.is_truthy()?;
    let ten = tup.get_item(2_usize)?;
    Ok((tien_to, co_gach, ten))
}

fn chon_module_cho_model_inner<'py>(
    py: Python<'py>,
    snapshot: &Bound<'py, PyDict>,
    model: &Bound<'py, PyAny>,
    model_tat: Option<&Bound<'py, PyAny>>,
) -> PyResult<ModuleChoice<'py>> {
    let (tien_to, co_gach, _) = partition_slash(py, model)?;
    let id_opt = if co_gach {
        tim_theo_tien_to(snapshot, &tien_to)?
    } else {
        None
    };
    let Some(id) = id_opt else {
        let running = dang_chay(snapshot)?;
        let cai = if running.is_empty() {
            PyString::new(py, "(chưa có module nào đã liên kết)").into_any()
        } else {
            let mut items = Vec::with_capacity(running.len());
            for i in &running {
                let item = match tien_to_cua(snapshot, i)? {
                    Some(tt) => PyString::new(py, "{0}/").call_method1("format", (tt,))?,
                    None => PyString::new(py, "None/").into_any(),
                };
                items.push(item);
            }
            let list = PyList::new(py, items)?;
            let sorted = py.import("builtins")?.getattr("sorted")?.call1((list,))?;
            PyString::new(py, ", ").call_method1("join", (sorted,))?
        };
        let thong_diep = PyString::new(
            py,
            concat!(
                "Model {0!r} không thuộc module nào. Model phải có dạng <tiền tố>/<tên>; ",
                "tiền tố đang dùng được: {1}. Xem GET /v1/models.",
            ),
        )
        .call_method1("format", (model, cai))?;
        return Ok(ModuleChoice::Err {
            ma: 404,
            code: "model_not_found",
            thong_diep,
        });
    };
    let running = dang_chay(snapshot)?;
    let mut is_running = false;
    for x in &running {
        if x.eq(&id)? {
            is_running = true;
            break;
        }
    }
    if !is_running {
        let ten = ten_catalog(snapshot, &id)?;
        let thong_diep = PyString::new(
            py,
            concat!(
                "Module {0!r} (tiền tố {1}/) đã cài nhưng chưa có khoá/cấu hình — mở ",
                "Hệ thống → tab Module → ô «{2}» trên trang web2api để ",
                "thêm khoá (hoặc POST /api/modules/{0}/cai)",
            ),
        )
        .call_method1("format", (&id, &tien_to, &ten))?;
        return Ok(ModuleChoice::Err {
            ma: 404,
            code: "module_not_configured",
            thong_diep,
        });
    }
    if let Some(tat) = model_tat
        && let Ok(tat_list) = tat.cast::<PyList>()
    {
        for x in tat_list.iter() {
            if x.is_instance_of::<PyString>() && x.eq(model)? {
                let thong_diep = PyString::new(
                    py,
                    "Model {0!r} đã tắt trong Hệ thống → AI (xem GET /v1/models).",
                )
                .call_method1("format", (model,))?;
                return Ok(ModuleChoice::Err {
                    ma: 404,
                    code: "model_not_found",
                    thong_diep,
                });
            }
        }
    }
    let tien_to_out = tien_to_cua(snapshot, &id)?;
    Ok(ModuleChoice::Ok {
        id,
        tien_to: tien_to_out,
    })
}

fn ket_qua_loi<'py>(
    py: Python<'py>,
    ma: i32,
    code: &str,
    thong_diep: Bound<'py, PyAny>,
) -> PyResult<Py<PyAny>> {
    let res = PyDict::new(py);
    res.set_item("ok", false)?;
    res.set_item("ma", ma)?;
    res.set_item("code", code)?;
    res.set_item("thong_diep", thong_diep)?;
    Ok(res.into_any().unbind())
}

fn ket_qua_theo_loi<'py>(
    py: Python<'py>,
    ghi_model_khach: bool,
    ma: i32,
    code: &str,
    thong_diep: Bound<'py, PyAny>,
) -> PyResult<Py<PyAny>> {
    let res = PyDict::new(py);
    res.set_item("loai", "loi")?;
    res.set_item("ghi_model_khach", ghi_model_khach)?;
    res.set_item("ma", ma)?;
    res.set_item("code", code)?;
    res.set_item("thong_diep", thong_diep)?;
    Ok(res.into_any().unbind())
}

#[pyfunction]
#[pyo3(signature = (snapshot, model, model_tat=None))]
pub fn chon_module_cho_model<'py>(
    py: Python<'py>,
    snapshot: Bound<'py, PyAny>,
    model: Bound<'py, PyAny>,
    model_tat: Option<Bound<'py, PyAny>>,
) -> PyResult<Py<PyAny>> {
    let Ok(snap) = snapshot.cast::<PyDict>() else {
        return Err(PyTypeError::new_err("snapshot phải là dict"));
    };
    if !model.is_instance_of::<PyString>() {
        return Err(PyTypeError::new_err("model phải là chuỗi"));
    }
    match chon_module_cho_model_inner(py, snap, &model, model_tat.as_ref())? {
        ModuleChoice::Ok { id, tien_to } => {
            let res = PyDict::new(py);
            res.set_item("ok", true)?;
            res.set_item("id", id)?;
            res.set_item("tien_to", tien_to)?;
            Ok(res.into_any().unbind())
        }
        ModuleChoice::Err {
            ma,
            code,
            thong_diep,
        } => ket_qua_loi(py, ma, code, thong_diep),
    }
}

#[pyfunction]
#[pyo3(signature = (snapshot, model, combo_ton_tai=None, model_tat=None))]
pub fn chon_theo_model<'py>(
    py: Python<'py>,
    snapshot: Bound<'py, PyAny>,
    model: Bound<'py, PyAny>,
    combo_ton_tai: Option<Bound<'py, PyAny>>,
    model_tat: Option<Bound<'py, PyAny>>,
) -> PyResult<Py<PyAny>> {
    let Ok(snap) = snapshot.cast::<PyDict>() else {
        return Err(PyTypeError::new_err("snapshot phải là dict"));
    };
    let la_chuoi = model.is_instance_of::<PyString>();
    if !la_chuoi || !model.is_truthy()? {
        let thong_diep = PyString::new(
            py,
            "Thiếu trường «model» (dạng <tiền tố>/<tên>; danh sách ở GET /v1/models)",
        )
        .into_any();
        return ket_qua_theo_loi(py, la_chuoi, 400, "missing_model", thong_diep);
    }
    let (tien_to, co_gach, ten) = partition_slash(py, &model)?;
    let la_ung_vien_combo = if !co_gach {
        true
    } else if !tien_to.eq("combo")? {
        false
    } else {
        tim_theo_tien_to(snap, &tien_to)?.is_none()
    };
    if la_ung_vien_combo {
        let ten_cb = if co_gach { ten } else { model.clone() };
        if is_valid_id_py(&ten_cb) {
            match combo_ton_tai.as_ref().filter(|v| !v.is_none()) {
                None => {
                    let res = PyDict::new(py);
                    res.set_item("loai", "can_combo")?;
                    res.set_item("ten", ten_cb)?;
                    res.set_item("bat_buoc", co_gach)?;
                    res.set_item("ghi_model_khach", true)?;
                    return Ok(res.into_any().unbind());
                }
                Some(v) => {
                    if v.is_truthy()? {
                        let id =
                            PyString::new(py, "combo/{0}").call_method1("format", (&ten_cb,))?;
                        let res = PyDict::new(py);
                        res.set_item("loai", "combo")?;
                        res.set_item("id", id)?;
                        res.set_item("ten", ten_cb)?;
                        res.set_item("ghi_model_khach", true)?;
                        return Ok(res.into_any().unbind());
                    }
                    if co_gach {
                        let thong_diep =
                            PyString::new(py, "Không có combo {0!r} (xem GET /v1/models).")
                                .call_method1("format", (&ten_cb,))?;
                        return ket_qua_theo_loi(py, true, 404, "model_not_found", thong_diep);
                    }
                }
            }
        }
    }
    match chon_module_cho_model_inner(py, snap, &model, model_tat.as_ref())? {
        ModuleChoice::Ok { id, tien_to } => {
            let res = PyDict::new(py);
            res.set_item("loai", "module")?;
            res.set_item("id", id)?;
            res.set_item("tien_to", tien_to)?;
            res.set_item("ghi_model_khach", true)?;
            Ok(res.into_any().unbind())
        }
        ModuleChoice::Err {
            ma,
            code,
            thong_diep,
        } => ket_qua_theo_loi(py, true, ma, code, thong_diep),
    }
}

#[pyfunction]
pub fn kiem_kha_nang<'py>(
    py: Python<'py>,
    phuong_thuc_co: Bound<'py, PyAny>,
    id_: Bound<'py, PyAny>,
    viec: Bound<'py, PyAny>,
    can: Bound<'py, PyAny>,
) -> PyResult<Py<PyAny>> {
    let Ok(co_list) = phuong_thuc_co.cast::<PyList>() else {
        return Err(PyTypeError::new_err("phuong_thuc_co phải là list"));
    };
    if !id_.is_instance_of::<PyString>() {
        return Err(PyTypeError::new_err("id_ phải là chuỗi"));
    }
    if !viec.is_instance_of::<PyString>() {
        return Err(PyTypeError::new_err("viec phải là chuỗi"));
    }
    let Ok(can_list) = can.cast::<PyList>() else {
        return Err(PyTypeError::new_err("can phải là list"));
    };
    for t in can_list.iter() {
        if !t.is_instance_of::<PyString>() {
            return Err(PyTypeError::new_err("tên phương thức phải là chuỗi"));
        }
    }
    let co_set = PySet::empty(py)?;
    for x in co_list.iter() {
        if x.is_instance_of::<PyString>() {
            co_set.add(x)?;
        }
    }
    for t in can_list.iter() {
        if !co_set.contains(t)? {
            let joined = PyString::new(py, ", ").call_method1("join", (can_list,))?;
            let thong_diep = PyString::new(
                py,
                "Module {0!r} không hỗ trợ {1} (không có phương thức {2}).",
            )
            .call_method1("format", (&id_, &viec, &joined))?;
            return ket_qua_loi(py, 501, "capability_not_supported", thong_diep);
        }
    }
    let res = PyDict::new(py);
    res.set_item("ok", true)?;
    Ok(res.into_any().unbind())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pyo3::types::PyModule;
    use std::ffi::CString;

    #[test]
    fn kiem_tra_id_hop_le() {
        assert!(is_valid_id("ab"));
        assert!(is_valid_id("a0_b-1"));
        assert!(is_valid_id(&format!("a{}", "0".repeat(40))));
        assert!(!is_valid_id(""));
        assert!(!is_valid_id("a"));
        assert!(!is_valid_id(&format!("a{}", "0".repeat(41))));
        assert!(!is_valid_id("_ab"));
        assert!(!is_valid_id("-ab"));
        assert!(!is_valid_id("Ab"));
        assert!(!is_valid_id("ab\n"));
        assert!(!is_valid_id("a/b"));
    }

    #[test]
    fn hanh_vi_python_day_du() -> PyResult<()> {
        Python::attach(|py| {
            let module = PyModule::new(py, "kiem_chon_model")?;
            module.add_function(wrap_pyfunction!(chon_module_cho_model, &module)?)?;
            module.add_function(wrap_pyfunction!(chon_theo_model, &module)?)?;
            module.add_function(wrap_pyfunction!(kiem_kha_nang, &module)?)?;
            let code = CString::new(
                r##"
snap = {
    'catalog': [
        {'id': 'mod_a', 'tien_to': 'oa', 'ten': 'Mod A'},
        {'id': 'mod_off', 'tien_to': 'off', 'ten': 'Mod Off'},
    ],
    'tu_xa': [
        {'id': 'mod_b', 'tien_to': 'tx'},
    ],
    'dang_chay': ['mod_a', 'mod_b'],
}

r = chon_module(snap, 'oa/gpt-4', ['oa/tat'])
assert r == {'ok': True, 'id': 'mod_a', 'tien_to': 'oa'}
assert list(r.keys()) == ['ok', 'id', 'tien_to']

r_tat = chon_module(snap, 'oa/tat', ['oa/tat'])
assert r_tat['ok'] is False and r_tat['ma'] == 404 and r_tat['code'] == 'model_not_found'
assert list(r_tat.keys()) == ['ok', 'ma', 'code', 'thong_diep']

r_off = chon_module(snap, 'off/m')
assert r_off['code'] == 'module_not_configured' and '«Mod Off»' in r_off['thong_diep']

r_miss = chon_module(snap, 'khong/co')
assert r_miss['code'] == 'model_not_found' and 'oa/, tx/' in r_miss['thong_diep']

r_empty = chon_module({'catalog': [], 'dang_chay': []}, 'x/y')
assert '(chưa có module nào đã liên kết)' in r_empty['thong_diep']

assert chon_theo(snap, None)['ghi_model_khach'] is False
assert chon_theo(snap, '')['ghi_model_khach'] is True

c1 = chon_theo(snap, 'my_combo')
assert c1 == {'loai': 'can_combo', 'ten': 'my_combo', 'bat_buoc': False, 'ghi_model_khach': True}

c2 = chon_theo(snap, 'combo/my_combo', combo_ton_tai=True)
assert c2 == {'loai': 'combo', 'id': 'combo/my_combo', 'ten': 'my_combo', 'ghi_model_khach': True}

c3 = chon_theo(snap, 'combo/my_combo', combo_ton_tai=False)
assert c3['loai'] == 'loi' and c3['ma'] == 404 and c3['code'] == 'model_not_found'

snap_trung = {'catalog': [{'id': 'm_cb', 'tien_to': 'combo', 'ten': 'ComboMod'}], 'dang_chay': ['m_cb']}
assert chon_theo(snap_trung, 'combo/x', combo_ton_tai=None) == {
    'loai': 'module', 'id': 'm_cb', 'tien_to': 'combo', 'ghi_model_khach': True
}

sur = 'oa/' + chr(0xD800)
assert chon_theo(snap, sur)['loai'] == 'module'
assert chon_theo(snap, chr(0xD800))['loai'] == 'loi'

assert kiem(['chat', 'stream'], 'mod_a', 'chat', ['chat']) == {'ok': True}
k_err = kiem(['chat'], 'mod_a', 'nhúng', ['chat', 'embed'])
assert k_err == {
    'ok': False,
    'ma': 501,
    'code': 'capability_not_supported',
    'thong_diep': "Module 'mod_a' không hỗ trợ nhúng (không có phương thức chat, embed).",
}
assert list(k_err.keys()) == ['ok', 'ma', 'code', 'thong_diep']

for call in [
    lambda: chon_module([], 'oa/x'),
    lambda: chon_module(snap, 123),
    lambda: chon_theo([], 'oa/x'),
    lambda: kiem('x', 'a', 'b', []),
    lambda: kiem([], 1, 'b', []),
    lambda: kiem([], 'a', 1, []),
    lambda: kiem([], 'a', 'b', 'x'),
    lambda: kiem([], 'a', 'b', [1]),
]:
    try:
        call()
    except TypeError:
        pass
    else:
        raise AssertionError('cần TypeError')
"##,
            )
            .map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))?;
            let locals = PyDict::new(py);
            locals.set_item("chon_module", module.getattr("chon_module_cho_model")?)?;
            locals.set_item("chon_theo", module.getattr("chon_theo_model")?)?;
            locals.set_item("kiem", module.getattr("kiem_kha_nang")?)?;
            py.run(&code, Some(&locals), Some(&locals))
        })
    }
}
