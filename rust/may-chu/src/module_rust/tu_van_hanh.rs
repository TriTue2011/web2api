//! tuvanhanh — canh máy chủ và báo chủ nhà: tài khoản AI nào hỏng vì sao, module nào không khoẻ, đĩa sắp đầy.
//!
//! Lõi Rust đã tự làm mới phiên, đăng nhập lại và chuyển tài khoản, nên module này không điều khiển gì, chỉ báo. Một chuyện phải còn
//! ở hai lượt kiểm liền nhau mới báo, báo một lần, hết hẳn thì báo thêm một tin; sổ nằm trên đĩa nên khởi động lại không báo lại.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::cong_nha::CongNha;
use super::kho_tep::KhoTep;
use super::{BoiCanh, BoxFuture, ModuleRust, sach};
use crate::api_tai_khoan::tu_dang_nhap_lai;
use crate::quan_tri::thiet_bi::NguonThucThe;
use crate::thoi_gian::{ghi_iso_utc_secs, unix_now_secs};

const NHIP: Duration = Duration::from_secs(300);
/// Để nhà cung cấp và module kịp chạy sau khi máy chủ khởi động.
const CHO_DAU: Duration = Duration::from_secs(120);
const HOI_MODULE: Duration = Duration::from_secs(20);
const SO_LUOT: u32 = 2;
const DIA_DAY: f64 = 0.85;

#[derive(Serialize, Deserialize, Clone, PartialEq, Default)]
struct Chuyen {
    cau: String,
    /// Số lượt liền nhau còn thấy (khi chưa báo) hoặc không còn thấy (khi đã báo).
    dem: u32,
    da_bao: bool,
}

type So = BTreeMap<String, Chuyen>;

/// Ghép kết quả một lượt kiểm vào sổ. Trả các mã cần báo mới và các mã đã hết hẳn.
fn ghep(so: &mut So, thay: &BTreeMap<String, String>, kiem_nguon: bool, kiem_dia: bool) -> (Vec<String>, Vec<String>) {
    so.retain(|ma, c| c.da_bao || thay.contains_key(ma));
    for (ma, cau) in thay {
        let c = so.entry(ma.clone()).or_default();
        c.cau.clone_from(cau);
        c.dem = if c.da_bao { 0 } else { c.dem.saturating_add(1) };
    }
    // Chỉ đếm hết lỗi khi nguồn tương ứng thật sự được kiểm tra lượt này.
    for (ma, c) in so.iter_mut().filter(|(ma, _)| !thay.contains_key(*ma)) {
        if (ma == "dia" && kiem_dia) || (ma != "dia" && kiem_nguon) {
            c.dem = c.dem.saturating_add(1);
        }
    }
    let loc = |da_bao: bool| so.iter().filter(|(_, c)| c.da_bao == da_bao && c.dem >= SO_LUOT).map(|(ma, _)| ma.clone()).collect();
    (loc(false), loc(true))
}

/// Chuyện của một nhà cung cấp, đọc từ khối sức khoẻ chung: bể tài khoản hoặc danh sách khoá.
fn doc_suc_khoe(ncc: &str, ten: &str, v: &Value, ra: &mut BTreeMap<String, String>) {
    let ds = v["tai_khoan"].as_array().map_or(&[][..], Vec::as_slice);
    let be: Vec<&Value> = ds.iter().filter(|t| t["vai_tro"].is_string()).collect();
    // Có giờ hồi là tạm hết hạn mức, bể tự chuyển rồi tự quay lại; chỉ báo tài khoản phải có người sửa.
    for (i, t) in be.iter().enumerate().filter(|(_, t)| t["vai_tro"] == "loi" && t["hoi_luc"].is_null()) {
        let ai = t["email_che"].as_str().map_or_else(|| format!("thứ {}", t["thu_tu"].as_u64().unwrap_or(i as u64) + 1), str::to_string);
        let ma = t["tai_khoan"].as_str().map_or_else(|| ai.clone(), str::to_string);
        ra.insert(format!("tk:{ncc}:{ma}"), format!("{ten}: tài khoản {ai} không dùng được, {}", t["ly_do"].as_str().unwrap_or("chưa rõ lý do")));
    }
    let khoa = v["khoa"].as_array().map_or(&[][..], Vec::as_slice);
    if !be.is_empty() && !be.iter().any(|t| t["vai_tro"] == "dang_dung") {
        ra.insert(format!("het:{ncc}"), format!("{ten}: không còn tài khoản nào dùng được lúc này"));
    } else if !khoa.is_empty() && khoa.iter().all(|k| k["dang_nghi"] == true) {
        ra.insert(format!("het:{ncc}"), format!("{ten}: mọi khoá API đều đang phải nghỉ"));
    }
}

struct TuVanHanh {
    id: String,
    tien_to: String,
    kho: KhoTep<So>,
    nguon: bool,
    dia: bool,
    luot: tokio::sync::Mutex<()>,
    nha: CongNha,
}

pub(super) fn dung(bc: &BoiCanh<'_>) -> Result<Arc<dyn ModuleRust>, String> {
    let bat = |k: &str| matches!(bc.chu(k), "" | "1");
    Ok(Arc::new(TuVanHanh {
        id: bc.id.into(),
        tien_to: bc.tien_to.into(),
        kho: KhoTep::moi(bc.thu_muc.join("dang_bao.json")),
        nguon: bat("bat_chuyen_nguon"),
        dia: bat("bat_don_dep"),
        luot: tokio::sync::Mutex::new(()),
        nha: bc.nha.clone().ok_or("Module này phải chạy trong máy chủ.")?,
    }))
}

/// Chỉ xác nhận đã kiểm đĩa khi đọc được cả dung lượng và chỗ trống.
fn ghi_dia(v: &Value, ra: &mut BTreeMap<String, String>) -> bool {
    let (Some(tong), Some(trong)) = (v["tong"].as_f64().filter(|t| *t > 0.0), v["trong"].as_f64()) else { return false };
    if 1.0 - trong / tong > DIA_DAY {
        ra.insert("dia".into(), format!("Đĩa chứa dữ liệu chỉ còn trống {:.1} GB ({:.0}%)", trong / 1e9, trong / tong * 100.0));
    }
    true
}

impl TuVanHanh {
    /// Mọi chuyện đang có và việc đã đọc được đĩa.
    async fn nhin(&self) -> (BTreeMap<String, String>, bool) {
        let st = &self.nha.0;
        let mut ra = BTreeMap::new();
        if self.nguon {
            for n in st.nha_cung_cap.tat_ca().iter().filter(|n| n.dang_dung()) {
                if let Some(v) = n.trang_thai_suc_khoe() {
                    doc_suc_khoe(n.id(), n.ten(), &v, &mut ra);
                }
            }
            for p in tu_dang_nhap_lai::phien_hong(st) {
                let lam = if p.can_nguoi { "cần bạn đăng nhập lại ở Hệ thống → AI" } else { "máy chủ đang tự đăng nhập lại" };
                ra.insert(format!("phien:{}:{}", p.module, p.email_che), format!("{}: phiên của {} hết hiệu lực, {lam}", p.ten, p.email_che));
            }
            let hoi = st.module_rust.tat_ca().into_iter().filter(|(id, _)| *id != self.id).map(|(id, m)| async move {
                let v = tokio::time::timeout(HOI_MODULE, m.suc_khoe()).await.unwrap_or_else(|_| json!({"ok": false, "loi": "không trả lời"}));
                (v["ok"] == false).then(|| (format!("module:{id}"), format!("Module {id}: {}", v["loi"].as_str().unwrap_or("đang lỗi"))))
            });
            ra.extend(futures_util::future::join_all(hoi).await.into_iter().flatten());
        }
        let kiem_dia = if self.dia {
            let thu_muc = st.cau_hinh.data_dir.clone();
            let v = tokio::task::spawn_blocking(move || crate::api_he_thong::doc_dia(&thu_muc)).await.unwrap_or(Value::Null);
            ghi_dia(&v, &mut ra)
        } else {
            false
        };
        (ra.into_iter().map(|(ma, cau)| (ma, sach(&cau, 300))).collect(), kiem_dia)
    }

    /// Một lượt kiểm. Gửi không được thì giữ nguyên trong sổ để lượt sau gửi lại.
    async fn mot_luot(&self) -> Result<Value, String> {
        let _giu = self.luot.lock().await;
        let (thay, kiem_dia) = self.nhin().await;
        Self::bao(&self.kho, thay, self.nguon, kiem_dia, |tin| async move { self.nha.bao(&self.id, &tin).await }).await
    }

    async fn bao<F: std::future::Future<Output = Result<(), String>>>(
        kho: &KhoTep<So>, thay: BTreeMap<String, String>, kiem_nguon: bool, kiem_dia: bool, gui: impl FnOnce(String) -> F,
    ) -> Result<Value, String> {
        let (so, moi, xong) = kho.sua(|so| {
            let (moi, xong) = ghep(so, &thay, kiem_nguon, kiem_dia);
            (so.clone(), moi, xong)
        })?;
        let cau = |ds: &[String]| ds.iter().filter_map(|m| so.get(m)).map(|c| format!("• {}", c.cau.trim_end_matches('.'))).collect::<Vec<_>>().join("\n");
        let mut tin = Vec::new();
        if !moi.is_empty() {
            tin.push(format!("⚠️ Máy chủ AI cần để ý:\n{}", cau(&moi)));
        }
        if !xong.is_empty() {
            tin.push(format!("✅ Đã ổn:\n{}", cau(&xong)));
        }
        let mut ra = json!({"ok": true, "dang_co": thay.values().collect::<Vec<_>>(), "da_bao": false});
        if tin.is_empty() {
            return Ok(ra);
        }
        // Ghi dấu đã báo trước khi gửi; gửi hỏng thì khôi phục sổ để lượt sau gửi lại.
        kho.sua(|so| {
            so.retain(|ma, _| !xong.contains(ma));
            for m in &moi {
                if let Some(c) = so.get_mut(m) {
                    (c.da_bao, c.dem) = (true, 0);
                }
            }
        })?;
        match gui(tin.join("\n\n")).await {
            Ok(()) => {
                for c in &moi {
                    tracing::info!(chuyen = %c, "đã báo chủ nhà");
                }
                ra["da_bao"] = json!(true);
            }
            Err(e) => {
                let _ = kho.sua(|s| *s = so.clone());
                ra["chua_gui_duoc"] = json!(format!("{}. Đặt nơi nhận bằng «dat_noi_nhan».", e.trim_end_matches('.')));
            }
        }
        Ok(ra)
    }
}

fn gia_tri_canh(so: &So) -> String {
    match so.values().filter(|c| c.da_bao || c.dem >= SO_LUOT).count() {
        0 => "Không có chuyện gì".to_string(),
        n => format!("{n} chuyện cần để ý"),
    }
}

impl ModuleRust for TuVanHanh {
    fn kiem(&self) -> BoxFuture<'_, Result<Map<String, Value>, String>> {
        Box::pin(async { self.kho.doc().map(|_| Map::new()) })
    }

    fn suc_khoe(&self) -> BoxFuture<'_, Value> {
        Box::pin(async { self.kho.doc().map_or_else(|e| json!({"ok": false, "loi": e}), |_| json!({"ok": true})) })
    }

    fn thiet_bi(self: Arc<Self>) -> Option<Arc<dyn NguonThucThe>> {
        Some(self)
    }

    fn chay_nen(&self) -> Option<BoxFuture<'_, ()>> {
        Some(Box::pin(async {
            tokio::time::sleep(CHO_DAU).await;
            loop {
                match self.mot_luot().await {
                    Ok(v) if v["chua_gui_duoc"].is_string() => tracing::warn!(ly_do = %v["chua_gui_duoc"], "có chuyện cần báo mà chưa gửi được"),
                    Ok(_) => {}
                    Err(e) => tracing::warn!(loi = %e, "không kiểm được máy chủ"),
                }
                tokio::time::sleep(NHIP).await;
            }
        }))
    }
}

impl NguonThucThe for TuVanHanh {
    fn id(&self) -> &str {
        &self.id
    }

    fn tien_to(&self) -> &str {
        &self.tien_to
    }

    fn thuc_the(&self) -> BoxFuture<'_, Result<Vec<Value>, String>> {
        let hd = |ten: &str, mo_ta: &str, thuoc: Value, can: &[&str]| {
            json!({"hanh_dong": ten, "mo_ta": mo_ta, "chi_quan_tri": true, "rui_ro": if ten == "dat_noi_nhan" { "nguy_hiem" } else { "ghi" },
                "tham_so": {"type": "object", "required": can, "additionalProperties": false, "properties": thuoc}})
        };
        let ds = vec![json!({"id": format!("{}.canh", self.tien_to), "ten": "Canh máy chủ", "loai": "cam_bien", "rui_ro_mac_dinh": "ghi", "tinh_nang": [
            hd("kiem_ngay", "Kiểm ngay tài khoản AI, module và đĩa; chuyện còn ở hai lượt liền thì gửi tin", json!({}), &[]),
            hd("xem_noi_nhan", "Các nơi có thể nhận báo tin", json!({}), &[]),
            hd("dat_noi_nhan", "Đặt nơi nhận báo tin của cả nhà", json!({"noi_nhan": {"type": "string", "minLength": 1, "maxLength": 500,
                "description": "Chép từ «xem_noi_nhan»; nhiều nơi thì ngăn bằng dấu phẩy"}}), &["noi_nhan"]),
        ]})];
        Box::pin(async move { Ok(ds) })
    }

    fn trang_thai(&self, ids: Vec<String>) -> BoxFuture<'_, Result<BTreeMap<String, Value>, String>> {
        Box::pin(async move {
            let so = self.kho.doc()?;
            let gia_tri = gia_tri_canh(&so);
            let tt = json!({"gia_tri": gia_tri, "don_vi": null, "luc": ghi_iso_utc_secs(unix_now_secs()), "hop_le": true});
            Ok(ids.into_iter().filter(|i| i.strip_prefix(&self.tien_to) == Some(".canh")).map(|i| (i, tt.clone())).collect())
        })
    }

    fn thuc_hien(&self, _: String, viec: String, ts: Map<String, Value>) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move {
            let kq = match viec.as_str() {
                "kiem_ngay" => self.mot_luot().await,
                "xem_noi_nhan" => Ok(self.nha.xem_noi_nhan()),
                "dat_noi_nhan" => self.nha.dat_noi_nhan(ts.get("noi_nhan").and_then(Value::as_str).unwrap_or("")),
                _ => Err("Không có hành động này.".into()),
            };
            Ok(kq.unwrap_or_else(|e| json!({"ok": false, "loi": e})))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bao_mot_lan_va_bo_qua_chap_chon() {
        let mut so = So::new();
        let co = BTreeMap::from([("dia".to_string(), "đầy".to_string())]);
        let khong = BTreeMap::new();
        let (r, het): (Vec<String>, Vec<String>) = (vec!["dia".into()], vec![]);
        // Thoáng qua một lượt thì thôi.
        assert_eq!(ghep(&mut so, &co, true, true), (vec![], vec![]));
        assert_eq!(ghep(&mut so, &khong, true, true), (vec![], vec![]));
        assert!(so.is_empty());
        ghep(&mut so, &co, true, true);
        assert_eq!(ghep(&mut so, &co, true, true), (r.clone(), het.clone()));
        // Chưa gửi được thì lượt sau vẫn đòi báo.
        assert_eq!(ghep(&mut so, &co, true, true), (r.clone(), het.clone()));
        so.get_mut("dia").expect("có").da_bao = true;
        assert_eq!(ghep(&mut so, &co, true, true), (vec![], vec![]));
        // Hết một lượt rồi lại có: vẫn là chuyện cũ, không báo gì.
        assert_eq!(ghep(&mut so, &khong, true, true), (vec![], vec![]));
        assert_eq!(ghep(&mut so, &co, true, true), (vec![], vec![]));
        assert_eq!(ghep(&mut so, &khong, true, true), (vec![], vec![]));
        assert_eq!(ghep(&mut so, &khong, true, true), (het, r));
    }

    fn kho_tam(ten: &str) -> (std::path::PathBuf, KhoTep<So>) {
        let p = std::env::temp_dir().join(format!("w2a-canh-{ten}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        let kho = KhoTep::moi(p.join("dang_bao.json"));
        (p, kho)
    }

    #[tokio::test]
    async fn cam_bien_van_bao_chuyen_khi_chua_gui_duoc() {
        let (p, kho) = kho_tam("cam-bien");
        let thay = BTreeMap::from([("tk:x:1".into(), "Tài khoản hỏng".into())]);
        let gui = |_: String| async { Err("Chưa đặt nơi nhận".to_string()) };
        TuVanHanh::bao(&kho, thay.clone(), true, false, gui).await.unwrap();
        assert_eq!(gia_tri_canh(&kho.doc().unwrap()), "Không có chuyện gì");
        let ra = TuVanHanh::bao(&kho, thay, true, false, gui).await.unwrap();
        assert!(ra["chua_gui_duoc"].is_string());
        assert_eq!(gia_tri_canh(&kho.doc().unwrap()), "1 chuyện cần để ý");
        let _ = std::fs::remove_dir_all(p);
    }

    #[test]
    fn tat_kiem_dia_hoac_doc_hong_khong_tinh_la_het_loi() {
        let mut so = So::from([("dia".into(), Chuyen { cau: "đầy".into(), dem: 0, da_bao: true })]);
        let mut thay = BTreeMap::new();
        for _ in 0..SO_LUOT {
            assert!(ghep(&mut so, &thay, true, false).1.is_empty());
        }
        for _ in 0..SO_LUOT {
            let kiem_dia = ghi_dia(&Value::Null, &mut thay);
            assert!(ghep(&mut so, &thay, true, kiem_dia).1.is_empty());
        }
        assert_eq!(so["dia"].dem, 0);
        let kiem_dia = ghi_dia(&json!({"tong": 100, "trong": 50}), &mut thay);
        assert!(ghep(&mut so, &thay, true, kiem_dia).1.is_empty());
        assert_eq!(ghep(&mut so, &thay, true, kiem_dia).1, ["dia"]);
    }

    #[tokio::test]
    async fn gui_hong_khoi_phuc_so_de_bao_lai() {
        let (p, kho) = kho_tam("gui-hong");
        let thay = BTreeMap::from([("tk:x:1".into(), "Tài khoản hỏng".into())]);
        kho.sua(|so| {
            so.insert("dia".into(), Chuyen { cau: "đầy".into(), dem: 1, da_bao: true });
            so.insert("tk:x:1".into(), Chuyen { cau: "Tài khoản hỏng".into(), dem: 1, da_bao: false });
        }).unwrap();
        let mut truoc = kho.doc().unwrap();
        ghep(&mut truoc, &thay, true, true);
        let ra = TuVanHanh::bao(&kho, thay.clone(), true, true, |tin| {
            let da_ghi = kho.doc().unwrap();
            assert!(da_ghi["tk:x:1"].da_bao && !da_ghi.contains_key("dia"));
            assert!(tin.contains("⚠️") && tin.contains("✅ Đã ổn"));
            std::future::ready(Err("Không gửi được".to_string()))
        }).await.unwrap();
        assert!(ra["chua_gui_duoc"].is_string());
        assert!(kho.doc().unwrap() == truoc);
        let ra = TuVanHanh::bao(&kho, thay, true, true, |tin| async move {
            assert!(tin.contains("⚠️") && tin.contains("✅ Đã ổn"));
            Ok(())
        }).await.unwrap();
        assert_eq!(ra["da_bao"], true);
        let sau = kho.doc().unwrap();
        assert!(sau["tk:x:1"].da_bao && !sau.contains_key("dia"));
        let _ = std::fs::remove_dir_all(p);
    }

    #[test]
    fn doc_be_tai_khoan() {
        let doc = |v: Value| {
            let mut ra = BTreeMap::new();
            doc_suc_khoe("x", "X", &v, &mut ra);
            ra.into_values().collect::<Vec<_>>()
        };
        let tk = |vai: &str, ly_do: Value, hoi: Value| json!({"vai_tro": vai, "ly_do": ly_do, "hoi_luc": hoi, "email_che": "…***@x.vn", "tai_khoan": vai});
        assert_eq!(doc(json!({"tai_khoan": [tk("dang_dung", Value::Null, Value::Null), tk("loi", json!("sai mật khẩu"), Value::Null)]})),
            ["X: tài khoản …***@x.vn không dùng được, sai mật khẩu"]);
        assert_eq!(doc(json!({"tai_khoan": [tk("loi", json!("hết hạn mức"), json!(99))]})), ["X: không còn tài khoản nào dùng được lúc này"]);
        assert_eq!(doc(json!({"khoa": [{"dang_nghi": true}, {"dang_nghi": false}]})), Vec::<String>::new());
        assert_eq!(doc(json!({"khoa": [{"dang_nghi": true}]})).len(), 1);
        assert!(doc(json!({"tai_khoan": [{"thu_tu": 0, "dang_ban": true}]})).is_empty() && doc(Value::Null).is_empty());
    }
}
