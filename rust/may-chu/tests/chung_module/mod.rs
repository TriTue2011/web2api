//! Phần dùng chung của các bộ test module Rust: kho tạm và cách gọi API.
#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use axum::body::{Body, to_bytes};
use axum::http::Request;
use may_chu::cau_hinh::CauHinh;
use may_chu::kho_web::bam_sha256;
use may_chu::{AppState, tao_router};
use serde_json::{Value, json};
use tower::ServiceExt;

pub const KHOA_QT: &str = "khoa-quan-tri-gia-module-0001";
pub struct Tam(PathBuf);

impl Tam {
    /// Kho tạm chứa manifest THẬT của các module nêu tên, thêm một trường chỉ để trỏ vào máy giả.
    pub fn tao(ds: &[&str]) -> Self {
        static DEM: AtomicU64 = AtomicU64::new(0);
        let so = DEM.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("w2a-module-rust-{}-{so}", std::process::id()));
        fs::create_dir_all(p.join("bi_mat")).expect("tạo thư mục");
        let t = Self(p);
        let goc = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../modules");
        for id in ds {
            let tho = fs::read_to_string(goc.join(id).join("manifest.json")).expect("manifest");
            let mut mf: Value = serde_json::from_str(&tho).expect("JSON");
            let them = json!({"khoa": "goc_thu", "nhan": "Gốc thử", "kieu": "chuoi", "bat_buoc": false, "mac_dinh": null, "mo_ta": "test"});
            mf["truong_cau_hinh"].as_array_mut().expect("mảng").push(them);
            t.ghi(&format!("modules/{id}/manifest.json"), &mf);
            fs::write(t.0.join(format!("modules/{id}/module.py")), "").expect("ghi");
        }
        t
    }

    pub fn ghi(&self, ten: &str, v: &Value) {
        let p = self.0.join(ten);
        fs::create_dir_all(p.parent().expect("cha")).expect("tạo thư mục");
        fs::write(&p, v.to_string()).expect("ghi");
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).expect("quyền");
    }

    pub fn duong(&self, ten: &str) -> PathBuf {
        self.0.join(ten)
    }

    pub fn doc(&self, ten: &str) -> String {
        fs::read_to_string(self.0.join(ten)).unwrap_or_default()
    }

    pub fn trang_thai(&self) -> AppState {
        let dir = self.0.to_string_lossy().into_owned();
        let ch = CauHinh::tu_tra_cuu(|k| match k {
            "WEB2API_DATA" => Some(dir.clone()),
            "WEB2API_ADMIN_KEY" => Some(KHOA_QT.into()),
            "WEB2API_TEST_CHO_PHEP_LOOPBACK" => Some("1".into()),
            _ => None,
        });
        AppState::moi(ch).expect("trạng thái")
    }
}

impl Drop for Tam {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub async fn goi(st: &AppState, pt: &str, duong: &str, khoa: Option<&str>, than: Value) -> (u16, Value) {
    let mut b = Request::builder().method(pt).uri(duong).header("host", "127.0.0.1").header("content-type", "application/json");
    if let Some(k) = khoa {
        b = b.header("authorization", format!("Bearer {k}"));
    }
    let r = tao_router(st.clone()).oneshot(b.body(Body::from(than.to_string())).expect("yêu cầu")).await.expect("gọi");
    let ma = r.status().as_u16();
    let tho = to_bytes(r.into_body(), 4 << 20).await.expect("thân");
    (ma, serde_json::from_slice(&tho).unwrap_or(Value::Null))
}

pub async fn qt(st: &AppState, pt: &str, duong: &str, than: Value) -> (u16, Value) {
    goi(st, pt, duong, Some(KHOA_QT), than).await
}

/// Tạo sẵn một khoá khách được dùng mọi thứ dành cho khách; trả về khoá.
pub fn khoa_khach(tam: &Tam) -> String {
    let khoa = format!("w2a_{}", "k".repeat(43));
    tam.ghi("khoa_khach.json", &json!({"khoa": [{"id": "kh_1", "nhan": "khách", "bat": true, "pham_vi": ["*"],
        "bam": bam_sha256(khoa.as_bytes()), "so_luot": 0}]}));
    khoa
}

/// Ô tách AI giả tự dựng từ `hen` nó vừa trả, để các bài nhắc hẹn đang có vẫn chạy nguyên.
pub fn o_tach(o: &Value, cau: &str) -> Value {
    let chu_lap = ["hằng ngày", "mỗi ngày", "mỗi sáng", "hằng tuần", "hằng tháng", "hằng năm"]
        .into_iter()
        .find(|c| cau.to_lowercase().contains(c))
        .map(str::to_string)
        .unwrap_or_else(|| cau.split_whitespace().next().unwrap_or("nhắc").to_string());
    let (mut gio, mut phut, mut buoi, mut ngay) = (Value::Null, Value::Null, Value::Null, Value::Null);
    if let Some(luc) = o["luc"].as_str() {
        let (ngay_chu, gio_chu) = luc.split_once([' ', 'T']).unwrap_or((luc, ""));
        let d: Vec<i64> = ngay_chu.split('-').filter_map(|x| x.parse().ok()).collect();
        let g: Vec<i64> = gio_chu.split(':').filter_map(|x| x.parse().ok()).collect();
        if d.len() == 3 && g.len() >= 2 {
            gio = json!(g[0]);
            phut = json!(g[1]);
            if (1..=11).contains(&g[0]) {
                buoi = json!("sáng");
            }
            ngay = json!({"kieu": "ngày", "ngay": d[2], "thang": d[1], "nam": d[0], "am": false});
        }
    }
    let lap = match &o["lap"] {
        Value::String(s) if s.trim() == "ngay" => json!({"chu": chu_lap, "kieu": "ngày", "thu": []}),
        Value::Array(a) => {
            let thu: Vec<Value> = a.iter().filter_map(|t| match t.as_str()?.trim().to_uppercase().as_str() {
                "CN" => Some(json!("cn")),
                s => s.strip_prefix('T')?.parse::<i64>().ok().map(|n| json!(n)),
            }).collect();
            json!({"chu": chu_lap, "kieu": "tuần", "thu": thu})
        }
        Value::Object(m) if m["ngay_thang"].is_number() => {
            if ngay.is_null() {
                ngay = json!({"kieu": "ngày", "ngay": m["ngay_thang"], "am": false});
            }
            json!({"chu": chu_lap, "kieu": "tháng", "thu": []})
        }
        _ => Value::Null,
    };
    let noidung = if o["noi_dung"].is_string() {
        o["noi_dung"].clone()
    } else if o.get("viec").is_some_and(|v| !v.is_null()) {
        json!("Việc hẹn")
    } else {
        Value::Null
    };
    json!({"gio": gio, "phut": phut, "kem": false, "buoi": buoi, "sauphut": o["sau_phut"].clone(), "ngay": ngay, "lap": lap, "noidung": noidung})
}
