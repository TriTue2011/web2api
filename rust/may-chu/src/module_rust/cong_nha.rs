//! Cổng cho module dùng phần còn lại của ngôi nhà: xem thiết bị của module khác, ra lệnh, báo tin cho chủ nhà. Mọi lệnh vẫn đi qua
//! cổng hành động của lõi (kiểm tham số, mức rủi ro, nhật ký); module không có đường tắt nào.
//!
//! Module đọc được thiết bị của module khác nên phải khai `chi_quan_tri` cho hành động nào trả lại dữ liệu đó, kẻo khoá khách chỉ
//! được cấp một module lại nhìn thấy cả nhà.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::http::StatusCode;
use chrono::Datelike;
use serde_json::{Map, Value, json};

use super::loa::Loa;
use crate::AppState;
use crate::quan_tri::gui_ra::LoiGui;
use crate::quan_tri::{gui_ra, kenh_vao, so_thiet_bi, thiet_bi, thong_bao};
use crate::xac_thuc::{DanhTinh, LoaiNguoiGoi};

const CAN_XAC_NHAN: &str = "việc này phải có người xác nhận từng lần (thiết bị nguy hiểm, hoặc thiết bị mới chưa được xác nhận)";

#[derive(Clone)]
pub struct CongNha(pub(super) AppState);

impl CongNha {
    pub fn moi(state: &AppState) -> Self {
        Self(state.clone())
    }

    /// Mọi thiết bị kèm trạng thái, và mã các module không trả lời. KHÔNG gọi từ `thuc_the()` hay `trang_thai()` của module: lõi
    /// hỏi lại chính module đó thành vòng vô tận.
    pub async fn thiet_bi(&self) -> Result<(Vec<Map<String, Value>>, Vec<String>), String> {
        let (ds, loi) = thiet_bi::lay_danh_sach_thuc_the(&self.0, None, None, None, None, None).await.map_err(|e| e.thong_diep)?;
        Ok((ds, loi.iter().filter_map(|l| l["module"].as_str()).map(str::to_string).collect()))
    }

    /// Thiết bị có thật và đã được xác nhận để ra lệnh không, chưa xét nó có hành động nào. Dùng cho lệnh đi đường riêng của
    /// module (gửi bài ra loa), không phải một nút của thiết bị.
    pub(super) async fn kiem_thiet_bi(&self, id: &str) -> Result<(), String> {
        let m = thiet_bi::lay_mot_thuc_the(&self.0, id).await.map_err(|e| e.thong_diep)?.ok_or("không có thiết bị này")?;
        if thiet_bi::hanh_dong_nguy_hiem(&m, "") { Err(CAN_XAC_NHAN.into()) } else { Ok(()) }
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
            return Err(CAN_XAC_NHAN.into());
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

    /// Quyền theo tab hiện tại của một người trong sổ kênh vào; `None` là người cũ chưa có
    /// quyền kiểu mới, `Err` là không đọc được sổ.
    pub fn quyen(&self, module: &str, nguoi: &str) -> Result<Option<crate::quyen::Quyen>, String> {
        kenh_vao::tra_quyen(&self.0, module, nguoi).map_err(|e| e.thong_diep)
    }

    /// Khai báo `quyen_tab` của mọi module đã cài, đọc một lần đầu lượt; cùng danh mục với bảng quyền trên web (`GET /api/quyen/bang`).
    pub fn quyen_tab(&self) -> BTreeMap<String, Option<Value>> {
        crate::kho::nap_snapshot_va_model(&self.0.cau_hinh.data_dir).catalog.into_iter().map(|(id, muc)| (id, muc.quyen_tab)).collect()
    }

    /// Khối vai và xưng hô cho một người: bản ghi khớp đúng cả kênh lẫn mã, không có vai
    /// riêng thì vai chung, kênh rỗng chỉ xét vai chung. Khối rỗng hoặc sổ hỏng là `None`
    /// (sổ hỏng ghi một dòng cảnh báo, không kèm nội dung sổ). Tên khác `vai` ở trên vì
    /// hàm đó đã là vai trong sổ kênh vào.
    pub fn vai_bot(&self, kenh: &str, ma: &str) -> Option<(String, (String, String))> {
        let so = match crate::vai::doc_so(&self.0.cau_hinh.data_dir) {
            Ok(so) => so,
            Err(_) => {
                tracing::warn!("cong-nha: không đọc được sổ vai, coi như chưa đặt vai");
                return None;
            }
        };
        let nam = chrono::Utc::now().with_timezone(&chrono_tz::Asia::Ho_Chi_Minh).year();
        vai_tu_so(&so, kenh, ma, nam)
    }

    /// Vai lúc này của người gọi từ web (`quan_tri` là khoá quản trị, `nguoi_dung:<id>` là tài khoản). Tài khoản đã xoá, bị tắt hay không
    /// còn là quản trị thì vai rỗng: việc họ hẹn từ trước không được chạy bằng quyền cũ.
    pub(super) fn vai_web(&self, nguoi: &str) -> Result<String, String> {
        let con = match nguoi.strip_prefix("nguoi_dung:") {
            Some(id) => self.0.kho_web.tim_id(id).map_err(|e| e.thong_diep)?.is_some_and(|u| u.admin_bat()),
            None => nguoi == "quan_tri",
        };
        Ok(if con { "quan_tri".into() } else { String::new() })
    }

    /// Gửi riêng cho một người, về đúng nơi người đó đã nhắn. Nơi gọi phải lấy `noi_gui` và `nguoi` từ tin người đó gửi, không
    /// từ chữ của AI. Lỗi nói rõ có chắc tin chưa đi để nơi gọi biết gửi lại có sinh tin đôi không.
    pub async fn gui_nguoi(&self, module: &str, noi_gui: &str, nguoi: &str, van_ban: &str) -> Result<(), LoiGui> {
        let tin = json!({"van_ban": van_ban, "nguoi_nhan": nguoi});
        gui_ra::gui_cho_luot(&self.0, module, Some(noi_gui), tin, "tro-ly", gui_ra::CHO_LUOT_NEN).await.map(drop).map_err(LoiGui::from)
    }

    /// Báo tin cho chủ nhà; mã module là mã sự kiện trong sổ thông báo, nơi quản trị bật/tắt và chọn kênh riêng. Tới được một nơi là
    /// đạt. `Err` là chưa tin nào đi: người gọi giữ tin lại để thử sau.
    pub async fn bao(&self, module: &str, van_ban: &str) -> Result<(), String> {
        thong_bao::gui(&self.0, module, van_ban).await
    }

    pub(super) fn dich_lo(&self, module: &str) -> Result<Vec<thong_bao::Noi>, String> {
        thong_bao::dich_lo(&self.0, module)
    }

    pub(super) async fn gui_lo(&self, module: &str, dich: &[thong_bao::Noi], ma_lo: &str, tin: &str) -> Result<(), (String, bool)> {
        thong_bao::gui_lo(&self.0, module, dich, ma_lo, tin).await
    }

    pub(super) async fn da_nhan_lo(&self, module: &str, dich: &[thong_bao::Noi], ma_lo: &str) -> Result<Option<bool>, String> {
        thong_bao::da_nhan_lo(&self.0, module, dich, ma_lo).await
    }
}

/// Dựng khối vai và xưng hô từ sổ đã đọc một lần. Xưng hô tính trên vai đã điền mẫu theo
/// bảng đã gộp, đúng cách `khoi` tính: bỏ tên mẫu sau khi điền để `xung_ho` không điền lại
/// bằng bảng kèm theo (mẫu riêng để trống ô nào thì ô đó phải trống).
fn vai_tu_so(so: &crate::vai::SoVai, kenh: &str, ma: &str, nam: i32) -> Option<(String, (String, String))> {
    let ban_ghi = if kenh.is_empty() {
        None
    } else {
        so.nguoi.iter().find(|b| b.module == kenh && b.nguoi_id == ma)
    };
    let nghe = ban_ghi.and_then(|b| b.nghe.clone()).unwrap_or_default();
    // Vai riêng rỗng (đã bỏ hết ô) coi như không có, theo vai chung.
    let bot = ban_ghi
        .and_then(|b| b.bot.clone())
        .filter(|b| b.co_o())
        .or_else(|| so.chung.bot.clone().filter(|b| b.co_o()));
    let bang = crate::vai::bang_tu_so(so);
    let khoi = crate::vai::khoi(&nghe, bot.as_ref(), &bang, nam);
    if khoi.is_empty() {
        return None;
    }
    let bot_rong = crate::vai::VaiBot::default();
    let mut bot_da_dien = bang.dien_mau(bot.as_ref().unwrap_or(&bot_rong));
    bot_da_dien.mau = None;
    Some((khoi, crate::vai::xung_ho(&nghe, &bot_da_dien, nam)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn so(v: Value) -> crate::vai::SoVai {
        serde_json::from_value(v).expect("sổ vai thử")
    }

    /// Vai riêng thắng vai chung, khác kênh không nhận nhầm, kênh rỗng chỉ vai chung,
    /// chưa đặt gì thì không có khối.
    #[test]
    fn vai_tu_so_rieng_chung_va_khac_kenh() {
        let so = so(json!({
            "chung": {"bot": {"nghe": "Nghề chung thử"}},
            "nguoi": [
                {"module": "kenh-gia", "nguoi_id": "me",
                 "nghe": {"ten_goi": "Tên mẹ thử", "nghe": "Nghề mẹ thử", "nam_sinh": 1957, "gioi": "Nữ"},
                 "bot": {"gioi": "Nữ", "tuoi": 30, "nghe": "Nghề bot mẹ thử"}},
                {"module": "kenh-khac", "nguoi_id": "bo",
                 "nghe": {"ten_goi": "Tên bố thử"}, "bot": {"nghe": "Nghề bot bố thử"}}
            ]
        }));
        let (khoi, xung) = vai_tu_so(&so, "kenh-gia", "me", 2027).expect("vai riêng");
        assert!(khoi.contains("Tên mẹ thử") && khoi.contains("Nghề mẹ thử") && khoi.contains("Nghề bot mẹ thử"), "{khoi}");
        assert!(!khoi.contains("Nghề chung thử") && !khoi.contains("Tên bố thử"), "{khoi}");
        assert_eq!(xung, ("cháu".to_string(), "bà".to_string()));
        // Cùng mã nhưng khác kênh: không nhận vai riêng của kênh kia, nhận vai chung.
        let (khoi, _) = vai_tu_so(&so, "kenh-gia", "bo", 2027).expect("vai chung");
        assert!(khoi.contains("Nghề chung thử") && !khoi.contains("Tên bố thử"), "{khoi}");
        // Kênh rỗng: chỉ vai chung, không xét bản ghi nào.
        let (khoi, _) = vai_tu_so(&so, "", "me", 2027).expect("vai chung khi kênh rỗng");
        assert!(khoi.contains("Nghề chung thử") && !khoi.contains("Tên mẹ thử"), "{khoi}");
        // Chưa đặt vai chung lẫn riêng: không có khối.
        assert!(vai_tu_so(&crate::vai::SoVai::default(), "kenh-gia", "me", 2027).is_none());
    }
}
