//! tuvanhanh — canh máy chủ và báo chủ nhà: tài khoản AI nào hỏng vì sao, module nào không khoẻ, đĩa sắp đầy.
//!
//! Lõi Rust đã tự làm mới phiên, đăng nhập lại và chuyển tài khoản, nên module này không điều khiển gì, chỉ báo. Một chuyện phải còn
//! ở hai lượt kiểm liền nhau mới báo, báo một lần, hết hẳn thì báo thêm một tin; sổ nằm trên đĩa nên khởi động lại không báo lại.

use std::collections::{BTreeMap, BTreeSet};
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
    /// Đếm lượt có lỗi đến khi xác nhận, sau đó đếm lượt đã ổn.
    dem: u32,
    da_bao: bool,
}

type So = BTreeMap<String, Chuyen>;

/// Nguồn đã trả kết quả trong lượt này; nguồn vắng mặt chưa biết đã ổn hay chưa.
trait DaKiem {
    fn da_kiem(&self, ma: &str) -> bool;
}

impl DaKiem for BTreeSet<String> {
    fn da_kiem(&self, ma: &str) -> bool {
        if let Some(tk) = ma.strip_prefix("tk:") {
            return tk.split_once(':').is_some_and(|(ncc, _)| self.contains(&format!("tk:{ncc}")));
        }
        if ma.starts_with("phien:") {
            return self.contains("phien");
        }
        self.contains(ma)
    }
}

#[cfg(test)]
impl DaKiem for bool {
    fn da_kiem(&self, _: &str) -> bool {
        *self
    }
}

impl Chuyen {
    fn xac_nhan(&self) -> bool {
        self.da_bao || self.dem >= SO_LUOT
    }
}

/// Ghép kết quả một lượt kiểm vào sổ. Trả các mã cần báo mới và các mã đã hết hẳn.
fn ghep(so: &mut So, thay: &BTreeMap<String, String>, kiem_nguon: impl DaKiem, kiem_dia: bool) -> (Vec<String>, Vec<String>) {
    let da_kiem = |ma: &str| if ma == "dia" { kiem_dia } else { kiem_nguon.da_kiem(ma) };
    for (ma, cau) in thay {
        let c = so.entry(ma.clone()).or_default();
        c.cau.clone_from(cau);
        c.dem = if c.da_bao { 0 } else { c.dem.saturating_add(1).min(SO_LUOT) };
    }
    let mut moi = Vec::new();
    let mut xong = Vec::new();
    so.retain(|ma, c| {
        if thay.contains_key(ma) {
            if !c.da_bao && c.xac_nhan() {
                moi.push(ma.clone());
            }
            return true;
        }
        if !da_kiem(ma) {
            // Lượt không kiểm được ngắt chuỗi xác nhận, không xoá sự cố đã xác nhận.
            c.dem = if !c.da_bao && c.xac_nhan() { SO_LUOT } else { 0 };
            return true;
        }
        if !c.xac_nhan() {
            return false;
        }
        c.dem = c.dem.saturating_add(1);
        if c.da_bao {
            if c.dem >= SO_LUOT {
                xong.push(ma.clone());
            }
            true
        } else {
            // Chưa báo được: giữ mốc xác nhận cho tới khi đủ lượt ổn.
            c.dem < 2 * SO_LUOT
        }
    });
    (moi, xong)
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

struct KhoBao {
    so: KhoTep<So>,
    dang_gui: KhoTep<So>,
}

impl KhoBao {
    fn moi(thu_muc: &std::path::Path) -> Self {
        Self {
            so: KhoTep::moi(thu_muc.join("dang_bao.json")),
            dang_gui: KhoTep::moi(thu_muc.join("dang_gui.json")),
        }
    }
}

impl std::ops::Deref for KhoBao {
    type Target = KhoTep<So>;

    fn deref(&self) -> &Self::Target {
        &self.so
    }
}

struct TuVanHanh {
    id: String,
    tien_to: String,
    kho: KhoBao,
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
        kho: KhoBao::moi(&bc.thu_muc),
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
    /// Chuyện đang có và từng nguồn đã kiểm được.
    async fn nhin(&self) -> (BTreeMap<String, String>, BTreeSet<String>, bool) {
        let st = &self.nha.0;
        let mut ra = BTreeMap::new();
        let mut kiem = BTreeSet::new();
        if self.nguon {
            for n in st.nha_cung_cap.tat_ca().iter().filter(|n| n.dang_dung()) {
                if let Some(v) = n.trang_thai_suc_khoe() {
                    doc_suc_khoe(n.id(), n.ten(), &v, &mut ra);
                    let tai_khoan = v["tai_khoan"].as_array().is_some_and(|ds| ds.iter().any(|t| t["vai_tro"].is_string()));
                    if tai_khoan {
                        kiem.insert(format!("tk:{}", n.id()));
                    }
                    if tai_khoan || v["khoa"].as_array().is_some_and(|ds| !ds.is_empty() && ds.iter().all(|k| k["dang_nghi"].is_boolean())) {
                        kiem.insert(format!("het:{}", n.id()));
                    }
                }
            }
            kiem.insert("phien".into());
            for p in tu_dang_nhap_lai::phien_hong(st) {
                let lam = if p.can_nguoi { "cần bạn đăng nhập lại ở Hệ thống → AI" } else { "máy chủ đang tự đăng nhập lại" };
                ra.insert(format!("phien:{}:{}", p.module, p.email_che), format!("{}: phiên của {} hết hiệu lực, {lam}", p.ten, p.email_che));
            }
            let hoi = st.module_rust.tat_ca().into_iter().filter(|(id, _)| *id != self.id).map(|(id, m)| async move {
                let v = tokio::time::timeout(HOI_MODULE, m.suc_khoe()).await.unwrap_or_else(|_| json!({"ok": false, "loi": "không trả lời"}));
                (format!("module:{id}"), v["ok"].as_bool(), format!("Module {id}: {}", v["loi"].as_str().unwrap_or("đang lỗi")))
            });
            for (ma, ok, cau) in futures_util::future::join_all(hoi).await {
                match ok {
                    Some(false) => { ra.insert(ma, cau); }
                    Some(true) => { kiem.insert(ma); }
                    None => {}
                }
            }
        }
        let kiem_dia = if self.dia {
            let thu_muc = st.cau_hinh.data_dir.clone();
            let v = tokio::task::spawn_blocking(move || crate::api_he_thong::doc_dia(&thu_muc)).await.unwrap_or(Value::Null);
            ghi_dia(&v, &mut ra)
        } else {
            false
        };
        (ra.into_iter().map(|(ma, cau)| (ma, sach(&cau, 300))).collect(), kiem, kiem_dia)
    }

    /// Một lượt kiểm. Gửi không được thì giữ nguyên trong sổ để lượt sau gửi lại.
    async fn mot_luot(&self) -> Result<Value, String> {
        let _giu = self.luot.lock().await;
        let (thay, kiem, kiem_dia) = self.nhin().await;
        Self::bao(&self.kho, thay, kiem, kiem_dia, |tin| async move { self.nha.bao(&self.id, &tin).await }).await
    }

    async fn bao<F: std::future::Future<Output = Result<(), String>>>(
        kho: &KhoBao, thay: BTreeMap<String, String>, kiem_nguon: impl DaKiem, kiem_dia: bool, gui: impl FnOnce(String) -> F,
    ) -> Result<Value, String> {
        // Máy dừng giữa lượt gửi: trả các chuyện đang gửi về trạng thái trước khi gửi.
        let dang = kho.dang_gui.doc()?;
        let con_dang = !dang.is_empty();
        let (so, moi, xong) = kho.sua(|so| {
            so.extend(dang);
            let (moi, xong) = ghep(so, &thay, kiem_nguon, kiem_dia);
            (so.clone(), moi, xong)
        })?;
        if con_dang {
            kho.dang_gui.sua(So::clear)?;
        }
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
        // Ghi phần cần khôi phục trước khi đánh dấu đã báo trong sổ chính.
        kho.dang_gui.sua(|dang| {
            for ma in moi.iter().chain(&xong) {
                if let Some(c) = so.get(ma) {
                    dang.insert(ma.clone(), c.clone());
                }
            }
        })?;
        kho.sua(|s| {
            for ma in &xong {
                s.remove(ma);
            }
            for ma in &moi {
                if let Some(c) = s.get_mut(ma) {
                    (c.da_bao, c.dem) = (true, 0);
                }
            }
        })?;
        match gui(tin.join("\n\n")).await {
            Ok(()) => {
                tracing::info!(so_chuyen = moi.len(), "đã báo chủ nhà");
                ra["da_bao"] = json!(true);
            }
            Err(e) => {
                kho.sua(|s| {
                    for ma in moi.iter().chain(&xong) {
                        if let Some(c) = so.get(ma) {
                            s.insert(ma.clone(), c.clone());
                        }
                    }
                })?;
                ra["chua_gui_duoc"] = json!(format!("{}. Đặt nơi nhận bằng «dat_noi_nhan».", e.trim_end_matches('.')));
            }
        }
        kho.dang_gui.sua(So::clear)?;
        Ok(ra)
    }
}

fn gia_tri_canh(so: &So) -> String {
    match so.values().filter(|c| c.xac_nhan()).count() {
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

    fn kho_tam(ten: &str) -> (std::path::PathBuf, KhoBao) {
        let p = std::env::temp_dir().join(format!("w2a-canh-{ten}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        let kho = KhoBao::moi(&p);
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

    #[tokio::test]
    async fn chua_bao_duoc_va_mat_nguon_van_con_su_co() {
        let (p, kho) = kho_tam("mat-nguon");
        let thay = BTreeMap::from([("tk:x:1".into(), "Tài khoản hỏng".into())]);
        let gui = |_: String| async { Err("Chưa đặt nơi nhận".to_string()) };
        for _ in 0..SO_LUOT {
            TuVanHanh::bao(&kho, thay.clone(), BTreeSet::from(["tk:x".into()]), false, gui).await.unwrap();
        }
        for _ in 0..SO_LUOT {
            let ra = TuVanHanh::bao(&kho, BTreeMap::new(), BTreeSet::from(["tk:y".into()]), false, gui).await.unwrap();
            assert_eq!(ra["da_bao"], false);
            assert_eq!(gia_tri_canh(&kho.doc().unwrap()), "1 chuyện cần để ý");
        }
        for _ in 0..SO_LUOT {
            TuVanHanh::bao(&kho, BTreeMap::new(), BTreeSet::from(["tk:x".into()]), false, gui).await.unwrap();
        }
        assert_eq!(gia_tri_canh(&kho.doc().unwrap()), "Không có chuyện gì");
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

    #[test]
    fn doc_dia_hong_ngat_hai_luot_xac_nhan_da_on() {
        let mut so = So::from([("dia".into(), Chuyen { cau: "đầy".into(), dem: 0, da_bao: true })]);
        let mut thay = BTreeMap::new();
        let on = json!({"tong": 100, "trong": 50});
        for v in [&on, &Value::Null, &on] {
            let kiem_dia = ghi_dia(v, &mut thay);
            assert!(ghep(&mut so, &thay, true, kiem_dia).1.is_empty());
        }
        assert_eq!(ghep(&mut so, &thay, true, true).1, ["dia"]);
    }

    #[tokio::test]
    async fn nguon_khac_on_khong_xoa_canh_bao_module_chua_kiem() {
        let (p, kho) = kho_tam("module-chua-kiem");
        let thay = BTreeMap::from([("module:x".into(), "Module hỏng".into())]);
        let gui = |_: String| async { Ok(()) };
        for _ in 0..SO_LUOT {
            TuVanHanh::bao(&kho, thay.clone(), BTreeSet::new(), false, gui).await.unwrap();
        }
        for _ in 0..SO_LUOT {
            let ra = TuVanHanh::bao(&kho, BTreeMap::new(), BTreeSet::from(["module:y".into()]), true, gui).await.unwrap();
            assert_eq!(ra["da_bao"], false);
            assert_eq!(gia_tri_canh(&kho.doc().unwrap()), "1 chuyện cần để ý");
        }
        for _ in 0..SO_LUOT {
            TuVanHanh::bao(&kho, BTreeMap::new(), BTreeSet::from(["module:x".into()]), true, gui).await.unwrap();
        }
        assert_eq!(gia_tri_canh(&kho.doc().unwrap()), "Không có chuyện gì");
        let _ = std::fs::remove_dir_all(p);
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

    #[tokio::test]
    async fn dung_truoc_khi_gui_khoi_dong_lai_van_bao() {
        let (p, kho) = kho_tam("gui-do");
        let thay = BTreeMap::from([("dia".into(), "Đĩa đầy".into())]);
        TuVanHanh::bao(&kho, thay.clone(), false, true, |_| std::future::ready(Ok(()))).await.unwrap();
        {
            let mut luot = Box::pin(TuVanHanh::bao(&kho, thay.clone(), false, true, |_| std::future::pending()));
            let thuc = std::task::Waker::noop();
            assert!(std::future::Future::poll(luot.as_mut(), &mut std::task::Context::from_waker(&thuc)).is_pending());
            assert!(kho.doc().unwrap()["dia"].da_bao);
        }
        drop(kho);
        let kho = KhoBao::moi(&p);
        let ra = TuVanHanh::bao(&kho, thay.clone(), false, true, |tin| async move {
            assert!(tin.contains("⚠️") && tin.contains("Đĩa đầy") && !tin.contains("Đã ổn"));
            Ok(())
        }).await.unwrap();
        assert_eq!(ra["da_bao"], true);
        let kho = KhoBao::moi(&p);
        let ra = TuVanHanh::bao(&kho, thay, false, true, |_| std::future::ready(Ok(()))).await.unwrap();
        assert_eq!(ra["da_bao"], false);
        let _ = std::fs::remove_dir_all(p);
    }

    #[tokio::test]
    async fn dung_truoc_khi_gui_roi_het_loi_khong_bao_da_on() {
        let (p, kho) = kho_tam("gui-do-het-loi");
        let thay = BTreeMap::from([("dia".into(), "Đĩa đầy".into())]);
        TuVanHanh::bao(&kho, thay.clone(), false, true, |_| std::future::ready(Ok(()))).await.unwrap();
        {
            let mut luot = Box::pin(TuVanHanh::bao(&kho, thay, false, true, |_| std::future::pending()));
            let thuc = std::task::Waker::noop();
            assert!(std::future::Future::poll(luot.as_mut(), &mut std::task::Context::from_waker(&thuc)).is_pending());
        }
        drop(kho);
        let kho = KhoBao::moi(&p);
        // Cảnh báo chưa từng gửi được thì không gửi «Đã ổn» khi đĩa đã trống lại.
        for _ in 0..SO_LUOT {
            let ra = TuVanHanh::bao(&kho, BTreeMap::new(), false, true, |_| std::future::ready(Ok(()))).await.unwrap();
            assert_eq!(ra["da_bao"], false);
        }
        assert_eq!(gia_tri_canh(&kho.doc().unwrap()), "Không có chuyện gì");
        let _ = std::fs::remove_dir_all(p);
    }

    #[tokio::test]
    async fn gui_xong_so_hong_khong_gui_trung() {
        let (p, kho) = kho_tam("gui-xong");
        let tep = p.join("dang_bao.json");
        let giu = p.join("da-ghi.json");
        let thay = BTreeMap::from([("dia".into(), "Đĩa đầy".into())]);
        let mut lan = 0;
        TuVanHanh::bao(&kho, thay.clone(), false, true, |_| std::future::ready(Ok(()))).await.unwrap();
        let ra = TuVanHanh::bao(&kho, thay.clone(), false, true, |_| {
            lan += 1;
            std::fs::rename(&tep, &giu).unwrap();
            std::fs::create_dir(&tep).unwrap();
            std::future::ready(Ok(()))
        }).await.unwrap();
        assert_eq!(ra["da_bao"], true);
        assert!(kho.sua(|so| so.clear()).is_err());
        std::fs::remove_dir(&tep).unwrap();
        std::fs::rename(&giu, &tep).unwrap();
        let ra = TuVanHanh::bao(&kho, thay, false, true, |_| {
            lan += 1;
            std::future::ready(Ok(()))
        }).await.unwrap();
        assert_eq!(ra["da_bao"], false);
        assert_eq!(lan, 1);
        let _ = std::fs::remove_dir_all(p);
    }

    #[tokio::test]
    async fn ghi_khoi_phuc_hong_phai_tra_loi() {
        let (p, kho) = kho_tam("khoi-phuc-hong");
        let tep = p.join("dang_bao.json");
        let thay = BTreeMap::from([("dia".into(), "Đĩa đầy".into())]);
        TuVanHanh::bao(&kho, thay.clone(), false, true, |_| std::future::ready(Ok(()))).await.unwrap();
        let ra = TuVanHanh::bao(&kho, thay, false, true, |_| {
            std::fs::remove_file(&tep).unwrap();
            std::fs::create_dir(&tep).unwrap();
            std::future::ready(Err("Không gửi được".to_string()))
        }).await;
        assert!(ra.is_err());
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
