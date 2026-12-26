//! Cổng cho module dùng phần còn lại của ngôi nhà: xem thiết bị của module khác, ra lệnh, báo tin cho chủ nhà. Mọi lệnh vẫn đi qua
//! cổng hành động của lõi (kiểm tham số, mức rủi ro, nhật ký); module không có đường tắt nào.
//!
//! Module đọc được thiết bị của module khác nên phải khai `chi_quan_tri` cho hành động nào trả lại dữ liệu đó, kẻo khoá khách chỉ
//! được cấp một module lại nhìn thấy cả nhà.

use std::sync::Arc;
use std::time::Duration;

use axum::http::StatusCode;
use serde_json::{Map, Value, json};

use super::loa::Loa;
use crate::AppState;
use crate::quan_tri::{gui_ra, kenh_vao, so_thiet_bi, thiet_bi};
use crate::xac_thuc::{DanhTinh, LoaiNguoiGoi};

/// Tin gửi cho một người gặp trần gửi ra thì chờ tối đa chừng này rồi mới bỏ.
const CHO_LUOT_GUI: Duration = Duration::from_secs(180);

#[derive(Clone)]
pub struct CongNha(pub(super) AppState);

impl CongNha {
    pub(super) fn moi(state: &AppState) -> Self {
        Self(state.clone())
    }

    /// Mọi thiết bị kèm trạng thái, và mã các module không trả lời. KHÔNG gọi từ `thuc_the()` hay `trang_thai()` của module: lõi
    /// hỏi lại chính module đó thành vòng vô tận.
    pub async fn thiet_bi(&self) -> Result<(Vec<Map<String, Value>>, Vec<String>), String> {
        let (ds, loi) = thiet_bi::lay_danh_sach_thuc_the(&self.0, None, None, None, None, None).await.map_err(|e| e.thong_diep)?;
        Ok((ds, loi.iter().filter_map(|l| l["module"].as_str()).map(str::to_string).collect()))
    }

    /// Kiểm một lệnh có chạy được mà không cần ai xác nhận không; trả tên thiết bị. Chưa chạm thiết bị.
    pub async fn kiem_lenh(&self, id: &str, viec: &str, ts: &Map<String, Value>) -> Result<String, String> {
        let m = thiet_bi::lay_mot_thuc_the(&self.0, id).await.map_err(|e| e.thong_diep)?.ok_or("không có thiết bị này")?;
        let tinh_nang = m.get("tinh_nang").cloned().unwrap_or_else(|| json!([]));
        if !thiet_bi::cac_hanh_dong_ho_tro(&tinh_nang).iter().any(|h| h == viec) {
            return Err(format!("thiết bị không có hành động «{viec}»"));
        }
        thiet_bi::kiem_tra_tham_so(&tinh_nang, viec, ts).map_err(|e| e.thong_diep)?;
        if thiet_bi::hanh_dong_nguy_hiem(&m, viec) {
            return Err("việc này phải có người xác nhận từng lần (thiết bị nguy hiểm, hoặc thiết bị mới chưa được xác nhận)".into());
        }
        if thiet_bi::hanh_dong_chi_quan_tri(&tinh_nang, viec) {
            return Err("việc này quản trị phải tự làm".into());
        }
        Ok(m.get("ten").and_then(Value::as_str).unwrap_or(id).to_string())
    }

    /// Ra lệnh thay cho một quản trị. `nguoi` chỉ để ghi nhật ký: nơi gọi phải chắc chắn người đó là quản trị.
    pub async fn lam(&self, nguoi: &str, id: &str, viec: &str, ts: &Map<String, Value>) -> Result<Value, String> {
        self.kiem_lenh(id, viec, ts).await?;
        let m = thiet_bi::lay_mot_thuc_the(&self.0, id).await.map_err(|e| e.thong_diep)?.ok_or("không có thiết bị này")?;
        let ai = DanhTinh { loai: LoaiNguoiGoi::QuanTri, id: nguoi.to_string(), pham_vi: Vec::new() };
        // Không kèm xác nhận: mức rủi ro vừa bị nâng lên giữa hai bước thì lõi từ chối.
        match thiet_bi::thuc_hien_hanh_dong(&self.0, &ai, &m, id, viec, ts, false, "").await {
            Ok((StatusCode::OK, v)) => Ok(v),
            Ok(_) => Err("việc này đang chờ duyệt".into()),
            Err(e) => Err(e.thong_diep),
        }
    }

    /// Nơi điều khiển loa trong nhà. `None` là chưa cài module nào nối tới loa.
    pub(super) fn loa(&self) -> Option<Arc<dyn Loa>> {
        self.0.module_rust.tat_ca().into_iter().find_map(|(_, m)| m.loa())
    }

    /// Mọi nơi có thể gửi tin tới: (`module/mã nơi nhận`, tên).
    fn noi_co_the_gui(&self) -> Vec<(String, String)> {
        gui_ra::moi_kenh(&self.0).into_iter().map(|(m, k)| (format!("{m}/{}", k.kenh_id), k.ten.unwrap_or(k.kenh_id))).collect()
    }

    /// Câu trả lời của hành động `xem_noi_nhan`.
    pub fn xem_noi_nhan(&self) -> Value {
        let ds: Vec<Value> = self.noi_co_the_gui().into_iter().map(|(ma, ten)| json!({"noi_nhan": ma, "ten": ten})).collect();
        json!({"ok": true, "co_the_chon": ds})
    }

    /// Đặt nơi nhận báo tin (`module/mã nơi nhận`, ngăn bằng dấu phẩy), dùng chung với báo máy lạ và người lạ; các lựa chọn khác
    /// giữ nguyên. Hành động gọi vào đây phải khai `chi_quan_tri` và `nguy_hiem`.
    pub fn dat_noi_nhan(&self, noi: &str) -> Result<Value, String> {
        let co = self.noi_co_the_gui();
        let muon: Vec<&str> = noi.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
        if muon.is_empty() || muon.iter().any(|m| !co.iter().any(|(ma, _)| ma == m)) {
            let ds: Vec<String> = co.iter().map(|(ma, ten)| format!("{ma} ({ten})")).collect();
            return Err(if ds.is_empty() {
                "Chưa có kênh nào để nhận tin: hãy cài một module nhắn tin trước.".into()
            } else {
                format!("Nơi nhận phải là một trong: {}.", ds.join(", "))
            });
        }
        let so = so_thiet_bi::doc_so_thiet_bi(&self.0).map_err(|e| e.thong_diep)?;
        let mut moi = so["cau_hinh_bao"].as_object().cloned().unwrap_or_default();
        let dich = muon.iter().filter_map(|n| n.split_once('/')).map(|(m, k)| json!({"module": m, "kenh_id": k})).collect();
        moi.insert("dich".into(), dich);
        so_thiet_bi::dat_cau_hinh_bao(&self.0, &moi).map_err(|e| e.thong_diep)?;
        Ok(json!({"ok": true, "noi_nhan": muon}))
    }

    /// Vai hiện tại của một người trong sổ kênh vào («la» khi không có trong sổ). `Err`: chưa đọc được sổ — không biết, đừng coi
    /// như mất quyền.
    pub fn vai(&self, module: &str, nguoi: &str) -> Result<String, String> {
        kenh_vao::tra_vai(&self.0, module, nguoi).map_err(|e| e.thong_diep)
    }

    /// Gửi riêng cho một người, về đúng nơi người đó đã nhắn. Nơi gọi phải lấy `noi_gui` và `nguoi` từ tin người đó gửi, không
    /// từ chữ của AI.
    pub async fn gui_nguoi(&self, module: &str, noi_gui: &str, nguoi: &str, van_ban: &str) -> Result<(), String> {
        let han = tokio::time::Instant::now() + CHO_LUOT_GUI;
        loop {
            let e = match gui_ra::gui_den_dich(&self.0, module, Some(noi_gui), json!({"van_ban": van_ban, "nguoi_nhan": nguoi}), "tro-ly").await {
                Ok(_) => return Ok(()),
                Err(e) => e,
            };
            // 429 là trần của chính cổng gửi ra, chặn TRƯỚC khi tin rời máy: gửi lại không thể thành hai tin, còn bỏ là mất tin.
            let cho = e.tieu_de.iter().find(|(k, _)| k == "Retry-After").and_then(|(_, v)| v.parse().ok()).map(Duration::from_secs);
            match cho {
                Some(d) if e.ma == 429 && tokio::time::Instant::now() + d <= han => tokio::time::sleep(d).await,
                _ => return Err(e.thong_diep),
            }
        }
    }

    /// Báo tin cho chủ nhà qua các nơi nhận đã khai ở sổ thiết bị (`cau_hinh_bao.dich`). Tới được một nơi là đạt.
    pub async fn bao(&self, module: &str, van_ban: &str) -> Result<(), String> {
        let so = so_thiet_bi::doc_so_thiet_bi(&self.0).map_err(|e| e.thong_diep)?;
        let dich = so["cau_hinh_bao"]["dich"].as_array().cloned().unwrap_or_default();
        let mut loi = "chưa khai nơi nhận báo tin".to_string();
        let mut toi = false;
        for d in dich {
            let Some(kenh) = d["module"].as_str().filter(|s| !s.is_empty()) else { continue };
            let noi = d["kenh_id"].as_str().filter(|s| !s.is_empty());
            match gui_ra::gui_den_dich(&self.0, kenh, noi, json!({"van_ban": van_ban}), module).await {
                Ok(_) => toi = true,
                Err(e) => loi = format!("{kenh}: {}", e.thong_diep),
            }
        }
        if toi { Ok(()) } else { Err(loi) }
    }
}
