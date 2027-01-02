//! tra-cuu — công cụ tra cứu của trợ lý: tìm web, đọc một trang, thời tiết, tin tức và cảnh báo của cơ quan khí tượng.
//!
//! Mọi việc ở đây chỉ đọc. Kết quả là chữ người lạ viết nên luôn mang `nguon_ngoai`: trợ lý đọc xong thì việc ghi nào nó nghĩ ra
//! sau đó phải hỏi người dùng. Câu lỗi là câu cố định, không chép địa chỉ, câu hỏi hay chữ của máy ngoài.

pub(super) mod am_lich;
mod gia_ca;
mod hoc_lieu;
mod thoi_tiet;
mod tin_tuc;
mod youtube;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Map, Value, json};

use super::cong_nha::CongNha;
use super::{BoiCanh, BoxFuture, ModuleRust, doc_web, sach};
use crate::hoi_ai::NguoiHoi;
use crate::kho_web::bam_sha256;
use crate::quan_tri::thiet_bi::NguonThucThe;
use crate::thoi_gian::{ghi_iso_utc_secs, unix_now_secs};
use crate::xac_thuc::{DanhTinh, LoaiNguoiGoi};
use crate::{kho, v1_search};

const HET_GIO_TIM: Duration = Duration::from_secs(120);
const NGUON_TOI_DA: usize = 6;
const TRICH_DAI: usize = 240;
const TRA_LOI_DAI: usize = 3000;
/// Ký tự của trang trong một lượt đọc.
const KHUC: usize = 6000;

struct TraCuu {
    id: String,
    tien_to: String,
    nha: CongNha,
    cho_phep_loopback: bool,
    troi: thoi_tiet::ThoiTiet,
    tin: tin_tuc::TinTuc,
    hoc: hoc_lieu::HocLieu,
    gia: gia_ca::GiaCa,
    yt: youtube::YouTube,
}

pub(super) fn dung(bc: &BoiCanh<'_>) -> Result<Arc<dyn ModuleRust>, String> {
    Ok(Arc::new(TraCuu {
        id: bc.id.into(),
        tien_to: bc.tien_to.into(),
        nha: bc.nha.clone().ok_or("Module này phải chạy trong máy chủ.")?,
        cho_phep_loopback: bc.cho_phep_loopback,
        troi: thoi_tiet::ThoiTiet::moi(bc),
        tin: tin_tuc::TinTuc::moi(bc),
        hoc: hoc_lieu::HocLieu::moi(bc),
        gia: gia_ca::GiaCa::moi(bc),
        yt: youtube::YouTube::moi(bc),
    }))
}

/// Chữ từ ngoài thành một dòng sạch.
fn mot_dong(s: &str, dai: usize) -> String {
    sach(&doc_web::sach_chu(s).replace('\n', " "), dai)
}

/// Danh sách theo khuôn chung của các kênh: tiêu đề, đường kẻ, mục đánh số kèm dòng phụ, gợi ý việc làm tiếp.
fn khuon(tieu_de: &str, muc: &[(String, String)], goi_y: &str) -> String {
    let mut ra = format!("# {tieu_de}\n---");
    for (i, (dong, phu)) in muc.iter().enumerate() {
        ra += &format!("\n{}. {dong}", i + 1);
        if !phu.is_empty() {
            ra += &format!("\n↳ {phu}");
        }
    }
    if !goi_y.is_empty() {
        ra += &format!("\n---\n💡 {goi_y}");
    }
    ra
}

/// Một khúc của trang từ ký tự `tu`, kèm chỗ đọc tiếp khi còn.
fn khuc_trang(t: doc_web::Trang, tu: usize, ban_truoc: &str) -> Result<Value, String> {
    let ban = bam_sha256(t.chu.as_bytes());
    if tu > 0 && !ban_truoc.is_empty() && ban_truoc != ban {
        return Err("Nội dung trang đã thay đổi từ lần đọc trước. Hãy đọc lại từ đầu để không bỏ sót chữ.".into());
    }
    let tong = t.chu.chars().count();
    if tu >= tong {
        return Err(format!("Trang chỉ có {tong} ký tự, không còn phần từ vị trí này."));
    }
    let noi_dung: String = t.chu.chars().skip(tu).take(KHUC).collect();
    let mut v = json!({"ok": true, "tieu_de": t.tieu_de, "dia_chi": t.url, "tong_ky_tu": tong, "noi_dung": noi_dung, "nguon_ngoai": true});
    if tu + KHUC < tong {
        v["tiep_tu"] = json!(tu + KHUC);
        v["ban_trang"] = json!(ban);
    }
    if tu > 0 && ban_truoc.is_empty() {
        v["ghi_chu"] = json!("Không có mã bản trang trước để đối chiếu. Trang có thể đã thay đổi, phần đọc tiếp có thể lặp hoặc thiếu chữ.");
    } else if tong < 200 {
        v["ghi_chu"] = json!("Trang có rất ít chữ: phần chính có thể là ảnh hoặc cần chạy JavaScript mới hiện. Đừng đoán phần không thấy.");
    }
    Ok(v)
}

impl TraCuu {
    async fn tim_web(&self, hoi: &str) -> Result<Value, String> {
        let st = &self.nha.0;
        let _giu = st.bo_dem_dong_thoi.giu_cho(None).map_err(|_| "Máy chủ đang bận quá nhiều lượt AI, thử lại sau ít phút.")?;
        let mut snap = kho::nap_snapshot_va_model(&st.cau_hinh.data_dir);
        st.nha_cung_cap.gop_vao_snapshot(&mut snap);
        let danh_tinh = DanhTinh { loai: LoaiNguoiGoi::QuanTri, id: format!("module:{}", self.id), pham_vi: Vec::new() };
        let nguoi = NguoiHoi { state: st.clone(), danh_tinh, snap, duong: "/v1/search" };
        let kq = tokio::time::timeout(HET_GIO_TIM, Box::pin(v1_search::tim(&nguoi, None, hoi, NGUON_TOI_DA)))
            .await
            .map_err(|_| "Nguồn tra web không trả lời kịp.")?
            .map_err(|e| match e.code.as_deref() {
                Some("no_account_available") => "Chưa có nguồn AI nào tra được web. Hãy thêm tài khoản ở Hệ thống → AI.".to_string(),
                _ => format!("Nguồn tra web đang không trả lời được (HTTP {}).", e.ma),
            })?;
        let nguon: Vec<Value> = kq
            .nguon
            .iter()
            .zip(&kq.trich)
            .take(NGUON_TOI_DA)
            .map(|(n, trich)| json!({"ten": mot_dong(n["title"].as_str().unwrap_or(""), 200), "dia_chi": n["url"], "doan_trich": mot_dong(trich, TRICH_DAI)}))
            .collect();
        let ghi_chu = if nguon.is_empty() {
            "Câu trả lời này KHÔNG dẫn nguồn nào: coi là chưa kiểm chứng và nói rõ như vậy, đừng tự thêm nguồn."
        } else {
            "Đoạn trích lấy từ câu trả lời của nguồn tra web, không phải nguyên văn trang. Cần chắc thì đọc chính trang đó."
        };
        let chu = doc_web::sach_chu(&kq.chu);
        let mut ky_tu = chu.chars();
        let tra_loi: String = ky_tu.by_ref().take(TRA_LOI_DAI).collect();
        let mut ra = json!({"ok": true, "tra_loi": tra_loi, "nguon": nguon, "ghi_chu": ghi_chu, "nguon_ngoai": true});
        if ky_tu.next().is_some() {
            ra["ghi_chu"] = json!(format!("{ghi_chu} Câu trả lời đã bị cắt, có thể thiếu thông tin ở cuối."));
        }
        Ok(ra)
    }

    async fn thuc_hien(&self, muc: &str, viec: &str, ts: &Map<String, Value>) -> Result<Value, String> {
        let chu = |k: &str| ts.get(k).and_then(Value::as_str).unwrap_or("").trim();
        let so = |k: &str, mac_dinh: usize| ts.get(k).and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok()).unwrap_or(mac_dinh);
        let so_lieu = ts.get("so_lieu").and_then(Value::as_bool).unwrap_or(false);
        match (muc, viec) {
            ("tim_web", "tim") => self.tim_web(chu("cau_hoi")).await,
            ("doc_trang", "doc") => khuc_trang(doc_web::doc(chu("dia_chi"), self.cho_phep_loopback).await?, so("tu", 0), chu("ban_trang")),
            ("thoi_tiet", "xem") => self.troi.xem(chu("noi"), so("so_ngay", 3), so_lieu).await,
            ("thoi_tiet", "canh_bao") => self.tin.canh_bao(so("so", 5)).await,
            ("hoc_lieu", "bach_khoa") => self.hoc.bach_khoa(chu("cau_hoi"), ts.get("tieng")).await,
            ("hoc_lieu", "doc_bai") => self.hoc.doc_bai(chu("tieu_de"), ts.get("tieng")).await,
            ("hoc_lieu", "nghien_cuu") => self.hoc.nghien_cuu(chu("cau_hoi"), so("so", 5)).await,
            ("gia_ca", "ty_gia") => self.gia.ty_gia(chu("ma")).await,
            ("gia_ca", "doi_tien") => self.gia.doi_tien(ts.get("so").and_then(Value::as_f64).unwrap_or(-1.0), chu("tu"), chu("sang")).await,
            ("gia_ca", "vang") => self.gia.vang(so_lieu).await,
            ("gia_ca", "xang_dau") => self.gia.xang_dau(so_lieu).await,
            ("am_lich", "xem") => am_lich::xem(chu("ngay")),
            ("am_lich", "doi_ra_duong") => am_lich::doi_ra_duong(
                ts.get("ngay").and_then(Value::as_i64).unwrap_or(0),
                ts.get("thang").and_then(Value::as_i64).unwrap_or(0),
                ts.get("nam").and_then(Value::as_i64).unwrap_or(0),
                ts.get("nhuan").and_then(Value::as_bool).unwrap_or(false)),
            ("youtube", "doc_youtube") => {
                let (trang, thieu) = self.yt.doc(chu("lien_ket")).await?;
                let mut v = khuc_trang(trang, so("tu", 0), chu("ban_trang"))?;
                if thieu {
                    let cu = v["ghi_chu"].as_str().unwrap_or("");
                    v["ghi_chu"] = json!(format!("Phụ đề có sự kiện sai kiểu, lời thoại có thể thiếu. {cu}").trim_end());
                }
                Ok(v)
            }
            ("tin_tuc", "tin_moi") => self.tin.tin_moi(chu("muc"), so("so", 5), so_lieu).await,
            ("tin_tuc", "doc_tin") => {
                let link = self.tin.chon_bai(chu("tieu_de"), chu("ma_bai"))?;
                khuc_trang(doc_web::doc(&link, self.cho_phep_loopback).await?, so("tu", 0), chu("ban_trang"))
            }
            _ => Err("Không có hành động này.".into()),
        }
    }

    fn khai(&self) -> Vec<Value> {
        let hd = |ma: &str, mo_ta: &str, thuoc: Value, can: &[&str]| {
            json!({"hanh_dong": ma, "mo_ta": mo_ta, "chi_quan_tri": true, "tham_so": {"type": "object", "required": can, "additionalProperties": false, "properties": thuoc}})
        };
        // Điều người nhà hỏi, trang họ đọc, nơi họ ở không vào nhật ký.
        let kin = |mo_ta: &str, dai: u32| json!({"type": "string", "minLength": 1, "maxLength": dai, "bi_mat": true, "description": mo_ta});
        let kin_de_trong = |mo_ta: &str, dai: u32| json!({"type": "string", "maxLength": dai, "bi_mat": true, "description": mo_ta});
        let so = |mo_ta: &str, it: u32, nhieu: u32| json!({"type": "integer", "minimum": it, "maximum": nhieu, "description": mo_ta});
        // Số cũng có thể là ngày riêng: khai bi_mat như chuỗi kin.
        let so_kin = |mo_ta: &str, it: u32, nhieu: u32| json!({"type": "integer", "minimum": it, "maximum": nhieu, "bi_mat": true, "description": mo_ta});
        let tu = so("Đọc tiếp từ ký tự «tiep_tu», gửi kèm «ban_trang» của lần đọc trước", 0, doc_web::TRAN_BYTE as u32);
        let ban = kin("Khi đọc tiếp, chép nguyên «ban_trang» của lần đọc trước để kiểm tra trang có đổi không", 64);
        let muc = |ma: &str, ten: &str, tn: Value| {
            json!({"id": format!("{}.{ma}", self.tien_to), "ten": ten, "loai": "cong_cu", "tinh_nang": tn, "rui_ro_mac_dinh": "doc", "dung_ngay": true})
        };
        let mut trang = kin("Địa chỉ trang", 2000);
        trang["format"] = json!("uri");
        // Nguồn tra web tự mở được trang nêu trong câu.
        let mut cau_tim = kin("Điều cần tìm; không đưa thông tin riêng của nhà vào", 1000);
        cau_tim["ra_web"] = json!(true);
        let tim = hd("tim", "Tìm trên web, trả câu trả lời kèm tên, địa chỉ và đoạn trích của từng nguồn",
            json!({"cau_hoi": cau_tim}), &["cau_hoi"]);
        let tieng = json!({"type": "string", "enum": ["vi", "en"], "description": "Tiếng Việt (vi, mặc định) hoặc tiếng Anh (en)"});
        let so_lieu = json!({"type": "boolean", "description": "Chỉ cho giao diện web: trả thêm số liệu từng dòng. Trợ lý không dùng."});
        let hoi = kin("Điều cần tìm; không đưa thông tin riêng của nhà vào", 1000);
        vec![
            muc("tim_web", "Tìm trên web", json!([tim])),
            muc("doc_trang", "Đọc một trang web", json!([
                hd("doc", "Mở một địa chỉ công khai và trả phần chữ chính", json!({"dia_chi": trang, "tu": tu, "ban_trang": ban}), &["dia_chi"]),
            ])),
            muc("thoi_tiet", "Thời tiết", json!([
                hd("xem", "Thời tiết bây giờ và dự báo", json!({
                    "noi": kin("Tên tỉnh, thành phố, quận huyện, có thể kèm tỉnh sau dấu phẩy; bỏ trống là nơi mặc định trong cài đặt", 200),
                    "so_ngay": so("Số ngày dự báo, mặc định 3", 1, 7), "so_lieu": so_lieu.clone()}), &[]),
                hd("canh_bao", "Bản tin cảnh báo mưa bão, lũ, rét của Trung tâm Dự báo khí tượng thuỷ văn quốc gia", json!({"so": so("Số bản tin, mặc định 5", 1, 10)}), &[]),
            ])),
            muc("hoc_lieu", "Bách khoa và nghiên cứu", json!([
                hd("bach_khoa", "Tìm tối đa 5 bài Wikipedia và đọc phần mở đầu của bài đầu tiên",
                    json!({"cau_hoi": hoi, "tieng": tieng}), &["cau_hoi"]),
                hd("doc_bai", "Đọc phần mở đầu của đúng bài Wikipedia theo tiêu đề",
                    json!({"tieu_de": kin("Tiêu đề bài Wikipedia", 400), "tieng": tieng}), &["tieu_de"]),
                hd("nghien_cuu", "Tìm bài báo khoa học trên arXiv, kèm tác giả, ngày và tóm tắt",
                    json!({"cau_hoi": hoi, "so": so("Số bài, mặc định 5", 1, 10)}), &["cau_hoi"]),
            ])),
            muc("gia_ca", "Giá cả hằng ngày", json!([
                hd("ty_gia", "Tỷ giá Vietcombank; bỏ trống mã là các đồng phổ biến, đồng không có ở Vietcombank thì tỷ giá tham khảo quốc tế",
                    json!({"ma": kin_de_trong("Mã tiền 3 chữ, ví dụ USD", 3)}), &[]),
                hd("doi_tien", "Đổi một số tiền giữa hai đồng theo tỷ giá nguồn ghi rõ",
                    json!({"so": {"type": "number", "minimum": 0, "bi_mat": true}, "tu": kin("Mã tiền nguồn, ví dụ USD", 3), "sang": kin("Mã tiền đích, ví dụ VND", 3)}), &["so", "tu", "sang"]),
                hd("vang", "Giá vàng Bảo Tín Minh Châu theo chỉ", json!({"so_lieu": so_lieu.clone()}), &[]),
                hd("xang_dau", "Giá xăng dầu Petrolimex vùng 1 và vùng 2, webgia chép lại", json!({"so_lieu": so_lieu.clone()}), &[]),
            ])),
            muc("am_lich", "Âm lịch", json!([
                hd("xem", "Ngày âm, tháng nhuận, can chi của một ngày dương, kèm rằm và mùng 1 sắp tới; bỏ trống là hôm nay giờ Việt Nam, tính tại chỗ",
                    json!({"ngay": kin_de_trong("Ngày dương YYYY-MM-DD", 10)}), &[]),
                hd("doi_ra_duong", "Đổi một ngày âm ra ngày dương, tính tại chỗ",
                    json!({"ngay": so_kin("Ngày âm", 1, 30), "thang": so_kin("Tháng âm", 1, 12), "nam": so_kin("Năm âm (1899 chỉ phần rơi vào 1900)", 1899, 2100),
                        "nhuan": {"type": "boolean", "bi_mat": true, "description": "Tháng nhuận"}}), &["ngay", "thang", "nam"]),
            ])),
            muc("youtube", "Lời thoại YouTube", json!([
                hd("doc_youtube", "Đọc lời thoại kèm mốc thời gian của một video YouTube từ phụ đề của nó, ưu tiên tiếng Việt",
                    json!({"lien_ket": kin("Liên kết video YouTube", 2000), "tu": tu, "ban_trang": ban}), &["lien_ket"]),
            ])),
            muc("tin_tuc", "Tin tức", json!([
                hd("tin_moi", "Tin mới trên báo, theo mục", json!({
                    "muc": {"type": "string", "enum": tin_tuc::MUC.iter().map(|m| m.0).collect::<Vec<_>>(), "description": "Mặc định moi_nhat"}, "so": so("Số tin, mặc định 5", 1, 10), "so_lieu": so_lieu}), &[]),
                hd("doc_tin", "Đọc bài trong danh sách tin hoặc cảnh báo vừa hiện. Người dùng nhắn «tin 2» thì chép tiêu đề và mã bài thứ hai của chính danh sách ấy",
                    json!({"tieu_de": kin("Tiêu đề bài, chép từ danh sách", 400), "ma_bai": kin("Mã cùng thứ tự trong «ma_bai» của danh sách vừa hiện", 64), "tu": tu, "ban_trang": ban}), &["tieu_de", "ma_bai"]),
            ])),
        ]
    }
}

impl ModuleRust for TraCuu {
    /// Báo tên gõ sai khi nguồn địa danh trả lời được.
    fn kiem(&self) -> BoxFuture<'_, Result<Map<String, Value>, String>> {
        Box::pin(async move { self.troi.kiem().await.map(|()| Map::new()) })
    }

    fn suc_khoe(&self) -> BoxFuture<'_, Value> {
        Box::pin(async { json!({"ok": true}) })
    }

    fn thiet_bi(self: Arc<Self>) -> Option<Arc<dyn NguonThucThe>> {
        Some(self)
    }
}

impl NguonThucThe for TraCuu {
    fn id(&self) -> &str {
        &self.id
    }

    fn tien_to(&self) -> &str {
        &self.tien_to
    }

    fn thuc_the(&self) -> BoxFuture<'_, Result<Vec<Value>, String>> {
        Box::pin(async move { Ok(self.khai()) })
    }

    fn trang_thai(&self, ids: Vec<String>) -> BoxFuture<'_, Result<BTreeMap<String, Value>, String>> {
        let luc = ghi_iso_utc_secs(unix_now_secs());
        Box::pin(async move { Ok(ids.into_iter().map(|id| (id, json!({"gia_tri": "san_sang", "don_vi": null, "luc": luc, "hop_le": true}))).collect()) })
    }

    fn thuc_hien(&self, id: String, viec: String, ts: Map<String, Value>) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move {
            let muc = id.strip_prefix(&self.tien_to).and_then(|m| m.strip_prefix('.')).unwrap_or("");
            Ok(self.thuc_hien(muc, &viec, &ts).await.unwrap_or_else(|e| json!({"ok": false, "loi": e})))
        })
    }
}
