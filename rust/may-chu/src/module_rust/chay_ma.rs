//! chay-ma — chạy đoạn mã Python trong container dùng một lần của dịch vụ phụ `dich-vu/chay-ma`. Máy chủ chỉ chuyển lời: không dòng
//! mã nào chạy ở đây, và mọi thứ mã in ra là dữ liệu không tin (`nguon_ngoai`).
//!
//! Đoạn mã cố ý không khai `bi_mat`: người duyệt phải đọc được trọn đoạn mã trước khi cho chạy.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use reqwest::Method;
use serde_json::{Map, Value, json};
use tokio::sync::{Mutex, Semaphore};

use super::dich_vu_phu::{DichVuPhu, cach_goi_noi_bo};
use super::{BoiCanh, BoxFuture, ModuleRust};
use crate::quan_tri::thiet_bi::NguonThucThe;
use crate::thoi_gian::{ghi_iso_utc_secs, unix_now_secs};

/// Trần của dịch vụ phụ.
const TRAN_MA: usize = 40_000;
const TRAN_TEP: usize = 64 * 1024;
/// Mỗi luồng chữ và mỗi tệp trả về cho người gọi.
const TRAN_RA: usize = 20_000;
/// Mã chạy tối đa 60 giây, cộng lúc chờ lượt và mở container.
const HET_GIO: Duration = Duration::from_secs(90);
/// Dài hơn nhịp 300 giây máy chủ hỏi sức khoẻ module.
const HAN_DEM: Duration = Duration::from_secs(600);

struct ChayMa {
    id: String,
    tien_to: String,
    dich_vu: DichVuPhu,
    chay: bool,
    cho: Semaphore,
    dem: Mutex<Option<(Instant, String, Result<(), String>)>>,
}

pub(super) fn dung(bc: &BoiCanh<'_>) -> Result<Arc<dyn ModuleRust>, String> {
    let dv = DichVuPhu::doc(bc, "dich_vu_url", "http://127.0.0.1:8703", "khoa_dich_vu")?;
    Ok(Arc::new(ChayMa {
        id: bc.id.into(),
        tien_to: bc.tien_to.into(),
        dich_vu: dv.ok_or("Chưa nhập khoá dịch vụ chạy mã (khoa_dich_vu), giống CHAYMA_KHOA của dịch vụ.")?,
        chay: bc.dung("chay_bat", false)?,
        cho: Semaphore::new(2),
        dem: Mutex::default(),
    }))
}

/// Cắt theo ký tự và nói rõ là đã cắt; giữ xuống dòng vì đây là chữ chương trình in ra.
fn cat(v: &Value) -> String {
    let s = v.as_str().unwrap_or("");
    match s.char_indices().nth(TRAN_RA) {
        Some((i, _)) => format!("{}\n…[đã cắt]", &s[..i]),
        None => s.to_string(),
    }
}

impl ChayMa {
    async fn goi(&self, duong: &str, than: &Value, het_gio: Duration) -> Result<Value, String> {
        Ok(self.dich_vu.goi_tho(Method::POST, duong, cach_goi_noi_bo(het_gio, 4 * 1024 * 1024), |yc| yc.json(than)).await?.json())
    }

    async fn ghi_dem(&self, kq: Result<(), String>) {
        *self.dem.lock().await = Some((Instant::now(), ghi_iso_utc_secs(unix_now_secs()), kq));
    }

    /// Lượt gọi của người dùng cũng cho biết dịch vụ còn sống hay không.
    async fn goi_ghi(&self, duong: &str, than: &Value, het_gio: Duration) -> Result<Value, String> {
        let kq = self.goi(duong, than, het_gio).await;
        self.ghi_dem(kq.as_ref().map(|_| ()).map_err(String::clone)).await;
        kq
    }

    /// `/suc-khoe` của dịch vụ không đòi khoá nên không chứng minh được gì; soi một dòng mã thì có.
    async fn hoi(&self) -> Result<(), String> {
        let v = self.goi("/kiem-tinh", &json!({"ma": "print(1)"}), Duration::from_secs(10)).await?;
        if v["goi_y"].is_boolean() { Ok(()) } else { Err("Địa chỉ này không phải dịch vụ chạy mã.".into()) }
    }

    async fn lam(&self, viec: &str, ts: Map<String, Value>) -> Result<Value, String> {
        let _giu = self.cho.acquire().await.map_err(|_| "đã dừng")?;
        if viec == "kiem_tinh" {
            let v = self.goi_ghi("/kiem-tinh", &Value::Object(ts), Duration::from_secs(20)).await?;
            return Ok(json!({"ok": true, "nen_chay_thu": v["goi_y"] == true, "ly_do": cat(&v["ly_do"]), "kiem_tinh": cat(&v["kiem_tinh"]), "nguon_ngoai": true}));
        }
        let v = self.goi_ghi("/chay", &Value::Object(ts), HET_GIO).await?;
        if v["da_chay"] != true {
            let ly_do = cat(&v["ly_do_bo_qua"]);
            return Err(if ly_do.is_empty() { "Dịch vụ không chạy đoạn mã này.".into() } else { format!("Chưa chạy: {ly_do}") });
        }
        let tep: Vec<Value> = v["tep_ra"].as_array().into_iter().flatten().take(16)
            .map(|t| {
                let mut m = json!({"ten": super::sach(t["ten"].as_str().unwrap_or(""), 64), "co_byte": t["co_byte"].as_u64().unwrap_or(0)});
                if t["noi_dung"].is_string() {
                    m["noi_dung"] = cat(&t["noi_dung"]).into();
                }
                if t["nhi_phan"] == true {
                    m["nhi_phan"] = true.into();
                }
                m
            })
            .collect();
        // Mã chạy xong mà báo lỗi vẫn là một lượt gọi thành công: người gọi cần nguyên câu lỗi để sửa mã.
        Ok(json!({
            "ok": true, "chay_dat": v["ok"] == true, "ma_thoat": v["ma_thoat"].as_i64(), "het_gio": v["het_gio"] == true,
            "stdout": cat(&v["stdout"]), "stderr": cat(&v["stderr"]), "chan_doan": cat(&v["chan_doan"]), "kiem_tinh": cat(&v["kiem_tinh"]),
            "bi_cat": v["bi_cat"] == true, "tep_ra": tep, "nguon_ngoai": true,
        }))
    }
}

impl ModuleRust for ChayMa {
    fn kiem(&self) -> BoxFuture<'_, Result<Map<String, Value>, String>> {
        Box::pin(async {
            let kq = self.suc_khoe().await;
            match kq["loi"].as_str() {
                Some(e) => Err(e.into()),
                None => Ok(Map::new()),
            }
        })
    }

    fn suc_khoe(&self) -> BoxFuture<'_, Value> {
        Box::pin(async {
            let kq = self.hoi().await;
            self.ghi_dem(kq.clone()).await;
            match kq {
                Ok(()) => json!({"ok": true, "chay_bat": self.chay}),
                Err(e) => json!({"ok": false, "loi": e, "chay_bat": self.chay}),
            }
        })
    }

    fn thiet_bi(self: Arc<Self>) -> Option<Arc<dyn NguonThucThe>> {
        Some(self)
    }
}

impl NguonThucThe for ChayMa {
    fn id(&self) -> &str {
        &self.id
    }

    fn tien_to(&self) -> &str {
        &self.tien_to
    }

    fn thuc_the(&self) -> BoxFuture<'_, Result<Vec<Value>, String>> {
        let ma = json!({"type": "string", "minLength": 1, "maxLength": TRAN_MA, "description": "Đoạn mã Python"});
        let mut ds = vec![json!({"id": format!("{}.kiem", self.tien_to), "ten": "Soi mã Python", "loai": "cong_cu", "rui_ro_mac_dinh": "doc", "tinh_nang": [{
            "hanh_dong": "kiem_tinh", "rui_ro": "doc", "mo_ta": "Soi lỗi cú pháp và tên chưa khai báo, không chạy mã. Kết quả không phải bằng chứng mã an toàn.",
            "tham_so": {"type": "object", "required": ["ma"], "additionalProperties": false, "properties": {"ma": ma}}}]})];
        if self.chay {
            ds.push(json!({"id": format!("{}.chay", self.tien_to), "ten": "Chạy mã Python", "loai": "cong_cu", "rui_ro_mac_dinh": "nguy_hiem", "tinh_nang": [{
                "hanh_dong": "chay_python", "rui_ro": "nguy_hiem",
                "mo_ta": "Chạy mã trong container dùng một lần: không có mạng, không thấy dữ liệu máy chủ. Trả chữ in ra và các tệp tạo được.",
                "tham_so": {"type": "object", "required": ["ma"], "additionalProperties": false, "properties": {
                    "ma": ma,
                    "han_giay": {"type": "integer", "minimum": 1, "maximum": 60, "description": "Chạy tối đa bao nhiêu giây, để trống là 20"},
                    "tep_dau_vao": {"type": "array", "maxItems": 8, "description": "Tệp chữ đặt cạnh đoạn mã", "items": {
                        "type": "object", "required": ["ten", "noi_dung"], "additionalProperties": false, "properties": {
                            "ten": {"type": "string", "minLength": 1, "maxLength": 64}, "noi_dung": {"type": "string", "maxLength": TRAN_TEP}}}}}}}]}));
        }
        Box::pin(async move { Ok(ds) })
    }

    fn trang_thai(&self, ids: Vec<String>) -> BoxFuture<'_, Result<BTreeMap<String, Value>, String>> {
        Box::pin(async move {
            // Xem trạng thái không gửi mã tới dịch vụ.
            let tt = match self.dem.lock().await.as_ref() {
                Some((moc, luc, Ok(()))) if moc.elapsed() < HAN_DEM => {
                    json!({"gia_tri": "san_sang", "don_vi": null, "luc": luc, "hop_le": true})
                }
                Some((moc, luc, Err(e))) if moc.elapsed() < HAN_DEM => {
                    json!({"gia_tri": "mat_ket_noi", "don_vi": null, "luc": luc, "hop_le": false, "loi": e})
                }
                cu => json!({"gia_tri": null, "don_vi": null, "luc": cu.map(|(_, luc, _)| luc), "hop_le": false}),
            };
            let co = |i: &String| i.strip_prefix(&self.tien_to).is_some_and(|m| m == ".kiem" || (m == ".chay" && self.chay));
            Ok(ids.into_iter().filter(co).map(|i| (i, tt.clone())).collect())
        })
    }

    fn thuc_hien(&self, id: String, viec: String, ts: Map<String, Value>) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move {
            let dung = (id == format!("{}.kiem", self.tien_to) && viec == "kiem_tinh")
                || (self.chay && id == format!("{}.chay", self.tien_to) && viec == "chay_python");
            if !dung {
                return Ok(json!({"ok": false, "loi": "Hành động này không được bật."}));
            }
            Ok(self.lam(&viec, ts).await.unwrap_or_else(|e| json!({"ok": false, "loi": e})))
        })
    }
}
