//! Đọc lại sau khi làm: trạng thái thật có đúng cái vừa yêu cầu không. «Có đổi» chưa đủ: điều hoà nhận lệnh 24 độ mà nhảy sang 26 cũng
//! là đổi. Giá trị mong đợi do module khai ngay ở việc trong `tinh_nang`, trợ lý không đoán theo tên việc:
//!
//! `"sau_khi_lam": {"gia_tri": "on"}`: trường `gia_tri` của trạng thái phải là «on»; mảng là một trong các giá trị.
//! `"sau_khi_lam": {"nhiet_do_dat": {"tham_so": "muc", "sai": 0.5, "ten": "nhiệt độ"}}`: trường đó phải bằng tham số `muc` của lệnh, lệch
//! nhiều nhất `sai`; `ten` là chữ nói với người dùng.

use serde_json::{Map, Value};

use super::giao_thuc::ta_trang_thai;

/// Điều đọc được sau khi gửi lệnh, khi chưa thể nói là đã đổi đúng.
#[derive(Debug, PartialEq)]
pub(super) enum DocLai {
    /// Trước khi làm đã đúng như yêu cầu.
    VonThe,
    /// Module không khai giá trị mong đợi, trạng thái vẫn y như trước: vốn đã thế hoặc thiết bị không làm theo, không biết là cái nào.
    NhuCu(Value),
    /// Chưa đúng giá trị mong đợi; chuỗi nói đang là gì, cần gì.
    ChuaToi(String),
}

impl DocLai {
    /// Dòng báo cho người dùng về việc `nhan`.
    pub fn dong(&self, nhan: &str) -> String {
        match self {
            Self::VonThe => format!("ℹ️ {nhan}: vốn đã như vậy"),
            Self::NhuCu(v) => format!("ℹ️ {nhan}: trạng thái không đổi, vẫn là «{}»", ta_trang_thai(v, 80)),
            Self::ChuaToi(s) => format!("⚠️ {nhan}: đã gửi lệnh nhưng chưa xác nhận được, {s}"),
        }
    }

    /// Câu cho AI: câu trả lời nó viết sẵn cùng lệnh không còn đúng.
    pub fn cho_ai(&self) -> String {
        let chu = match self {
            Self::VonThe => "trước khi làm đã đúng như yêu cầu, không có gì thay đổi".to_string(),
            Self::NhuCu(v) => format!("lệnh đã gửi nhưng đọc lại thì trạng thái vẫn là «{}» như trước khi làm — có thể vốn đã như vậy, hoặc thiết bị chưa làm theo", ta_trang_thai(v, 80)),
            Self::ChuaToi(s) => format!("lệnh đã gửi nhưng CHƯA xác nhận được thiết bị làm theo, {s}"),
        };
        format!("{chu}. Nói đúng điều này với người dùng, đừng nói là đã đổi.")
    }
}

/// Một trường của trạng thái phải mang giá trị gì.
#[derive(Debug, PartialEq)]
pub(super) struct Can {
    truong: String,
    ten: String,
    gia: Gia,
}

#[derive(Debug, PartialEq)]
enum Gia {
    Mot(Vec<Value>),
    So(f64, f64),
}

fn so(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str()?.trim().parse().ok())
}

/// Giá trị mong đợi của lệnh (`viec`, `ts`). Rỗng: module không khai, hoặc khai theo tham số mà lệnh không có tham số đó.
pub(super) fn mong_doi(tinh_nang: &Value, viec: &str, ts: &Map<String, Value>) -> Vec<Can> {
    let ten_viec = |t: &Value| ["hanh_dong", "ten", "name"].iter().find_map(|k| t[*k].as_str()).map(str::trim) == Some(viec);
    let khai = tinh_nang.as_array().into_iter().flatten().find(|t| ten_viec(t)).and_then(|t| t["sau_khi_lam"].as_object());
    khai.into_iter()
        .flatten()
        .filter_map(|(truong, v)| {
            let gia = match v {
                Value::Object(o) => match ts.get(o.get("tham_so")?.as_str()?)? {
                    t if so(t).is_some() => Gia::So(so(t)?, o.get("sai").and_then(Value::as_f64).unwrap_or(0.0)),
                    t => Gia::Mot(vec![t.clone()]),
                },
                Value::Array(a) => Gia::Mot(a.clone()),
                v => Gia::Mot(vec![v.clone()]),
            };
            Some(Can { truong: truong.clone(), ten: v["ten"].as_str().unwrap_or("").to_string(), gia })
        })
        .collect()
}

impl Can {
    fn dung(&self, tt: &Value) -> bool {
        let co = &tt[self.truong.as_str()];
        match &self.gia {
            Gia::Mot(ds) => ds.iter().any(|v| {
                if v == co {
                    return true;
                }
                let (nguyen, thuc) = if v.is_f64() { (co, v) } else { (v, co) };
                let n = nguyen.as_i64().map(i128::from).or_else(|| nguyen.as_u64().map(i128::from));
                n.is_some_and(|n| thuc.is_f64() && thuc.as_f64().is_some_and(|x| x.fract() == 0.0 && x as i128 == n))
            }),
            Gia::So(can, sai) => so(co).is_some_and(|c| (c - can).abs() <= sai + 1e-6),
        }
    }

    fn ta(&self, tt: &Value) -> String {
        let co = match &tt[self.truong.as_str()] {
            Value::Null => "chưa rõ".to_string(),
            v => format!("«{}»", ta_trang_thai(v, 80)),
        };
        let can = match &self.gia {
            Gia::Mot(ds) => ds.iter().map(|v| ta_trang_thai(v, 40)).collect::<Vec<_>>().join("/"),
            Gia::So(n, _) => n.to_string(),
        };
        format!("{} đang là {co}, cần «{can}»", if self.ten.is_empty() { "trạng thái" } else { self.ten.as_str() })
    }
}

/// Mọi trường đều đúng. Thiết bị mất kết nối thì số đọc được là số cũ, không xác nhận được gì.
pub(super) fn dung_het(can: &[Can], tt: &Value) -> bool {
    tt["mat_ket_noi"] != true && tt["hop_le"] != false && can.iter().all(|c| c.dung(tt))
}

/// Còn lệch ở đâu.
pub(super) fn ta_lech(can: &[Can], tt: Option<&Value>) -> String {
    match tt {
        None => "không đọc lại được trạng thái".into(),
        Some(t) if t["mat_ket_noi"] == true || t["hop_le"] == false => "thiết bị đang mất kết nối".into(),
        Some(t) => can.iter().filter(|c| !c.dung(t)).map(|c| c.ta(t)).collect::<Vec<_>>().join("; "),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn so_voi_gia_tri_mong_doi() {
        let tn = json!([
            {"hanh_dong": "bat", "sau_khi_lam": {"gia_tri": ["on", "heating"]}},
            {"hanh_dong": "dat", "sau_khi_lam": {"nhiet_do_dat": {"tham_so": "muc", "sai": 0.5, "ten": "nhiệt độ"}}},
            {"hanh_dong": "nhay"},
        ]);
        let ts = json!({"muc": 24}).as_object().expect("đối tượng").clone();
        let bat = mong_doi(&tn, "bat", &ts);
        assert!(dung_het(&bat, &json!({"gia_tri": "heating"})) && !dung_het(&bat, &json!({"gia_tri": "off"})));
        assert!(!dung_het(&bat, &json!({"gia_tri": "on", "mat_ket_noi": true})), "mất kết nối thì không xác nhận được");
        let dat = mong_doi(&tn, "dat", &ts);
        assert!(dung_het(&dat, &json!({"gia_tri": "cool", "nhiet_do_dat": "24.4"})));
        let lech = json!({"gia_tri": "cool", "nhiet_do_dat": 26});
        assert!(!dung_het(&dat, &lech), "đổi sang số khác không phải là làm đúng");
        assert_eq!(ta_lech(&dat, Some(&lech)), "nhiệt độ đang là «26», cần «24»");
        assert!(!dung_het(&dat, &json!({"gia_tri": "cool"})), "không có số thì không xác nhận");
        assert!(mong_doi(&tn, "nhay", &ts).is_empty() && mong_doi(&tn, "dat", &Map::new()).is_empty());
    }

    #[test]
    fn so_co_dinh_khop_ca_so_nguyen_va_so_thuc() {
        let tn = json!([{"hanh_dong": "dat", "sau_khi_lam": {"nhiet_do_dat": 24, "muc": [1.0, 2.0]}}]);
        let can = mong_doi(&tn, "dat", &Map::new());
        assert!(dung_het(&can, &json!({"nhiet_do_dat": 24.0, "muc": 2})));
        assert!(!dung_het(&can, &json!({"nhiet_do_dat": 24.1, "muc": 2})));
        assert!(!dung_het(&can, &json!({"nhiet_do_dat": "24", "muc": 2})));
        assert!(!dung_het(&can, &json!({"nhiet_do_dat": 24, "muc": 3})));
    }
}
