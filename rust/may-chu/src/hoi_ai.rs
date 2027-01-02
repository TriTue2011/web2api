//! Hỏi AI thay một người gọi: máy chủ tự chọn nhà cung cấp rồi thử lần lượt. Mỗi lượt vẫn qua đủ phạm vi khoá, model bị tắt và cổng
//! riêng tư như khi người đó tự gọi `/v1`.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Value, json};

use crate::AppState;
use crate::anh_ai::yeu_cau::kieu_anh;
use crate::kho::ThongTinSnapshot;
use crate::loi::LoiApi;
use crate::nha_cung_cap::{NhaCungCapChat, PhanHoiChat, PhanHoiTho};
use crate::rieng_tu::{self, CongRa};
use crate::v1_khac::chon_va_kiem;
use crate::xac_thuc::DanhTinh;
use crate::yeu_cau_tep::{TepTai, YeuCauTep};

pub(crate) struct NguoiHoi {
    pub state: AppState,
    pub danh_tinh: DanhTinh,
    pub snap: ThongTinSnapshot,
    /// Đường `/v1` đang phục vụ, chỉ để ghi trong lời báo lỗi.
    pub duong: &'static str,
}

fn kiem_cai_dat_model(snap: &ThongTinSnapshot) -> Result<(), LoiApi> {
    if snap.loi_model.is_some() {
        return Err(LoiApi::new(500, "Không nạp được cài đặt model. Hãy kiểm tra tệp model.json.", Some("api_error"), Some("internal_error")));
    }
    Ok(())
}

impl NguoiHoi {
    /// Mỗi nhà cung cấp làm được việc `kn` góp một model: model chủ nhà đặt mặc định, không thì model đầu chưa bị tắt. Nơi còn tài khoản
    /// rảnh đứng trước.
    fn ung_vien(&self, kn: &str, loc: fn(&dyn NhaCungCapChat) -> bool) -> Vec<String> {
        // Sửa ảnh dùng chung model với vẽ ảnh.
        let kn_model = if kn == "chat" { "chat" } else { "anh" };
        let mut co: Vec<_> = self.state.nha_cung_cap.tat_ca().into_iter()
            .filter(|n| n.dang_dung() && n.cung_cap().iter().any(|k| k == kn) && loc(&**n)).collect();
        co.sort_by_key(|n| !n.con_tra_loi());
        let snap_rs = self.snap.thanh_snapshot_chon_model();
        co.iter().filter_map(|n| {
            let tien_to = format!("{}/", n.tien_to());
            let phan_giai = |ma: &str| {
                let model = if ma.starts_with(&tien_to) {
                    self.snap.model_chay(ma)
                } else {
                    self.snap.model_chay(&format!("{tien_to}{ma}"))
                };
                self.snap.kiem_model_bat(&snap_rs, n.id(), &model).ok()?;
                Some(model)
            };
            let mac_dinh = self.snap.model_cai_dat.get(n.id())
                .and_then(|c| c.mac_dinh.get(kn_model))
                .and_then(|m| phan_giai(m));
            let mut dau = None;
            for m in n.danh_sach_models() {
                if !m.kha_nang.iter().any(|k| k == kn_model) {
                    continue;
                }
                let Some(model) = phan_giai(&m.id) else {
                    continue;
                };
                if mac_dinh.as_ref() == Some(&model) {
                    return Some(model);
                }
                if dau.is_none() {
                    dau = Some(model);
                }
            }
            dau
        }).collect()
    }

    fn cong(&self, kn: &str, viec: &str, model: &str, loc: fn(&dyn NhaCungCapChat) -> bool) -> Result<CongRa, LoiApi> {
        let (id, _) = chon_va_kiem(&self.danh_tinh, &self.snap, &[kn], viec, self.duong, Some(model))?;
        self.state.nha_cung_cap.tim(&id).filter(|n| loc(&**n)).and_then(|_| rieng_tu::cong_ra(&self.state, &id))
            .ok_or_else(|| LoiApi::new(400, format!("Model «{model}» không {viec} được ở đường này. Hãy bỏ trống «model» để w2a tự chọn."), Some("invalid_request_error"), Some("capability_not_supported")))
    }

    /// Hỏi `than` (không cần `model`) cho tới khi `nhan` đọc được câu trả lời. Có `neu` thì chỉ hỏi đúng model đó.
    pub(crate) async fn chat<T>(
        &self, neu: Option<&str>, viec: &str, loc: fn(&dyn NhaCungCapChat) -> bool, mut than: Value, nhan: impl Fn(&Value) -> Option<T>,
    ) -> Result<(String, T), LoiApi> {
        kiem_cai_dat_model(&self.snap)?;
        let mut loi = LoiApi::new(503, format!("Chưa có nhà cung cấp nào {viec} được. Hãy thêm tài khoản ở Hệ thống → AI."), Some("api_error"), Some("no_account_available"));
        let mut da_goi = false;
        let ds = match neu {
            Some(m) => vec![self.snap.model_chay(m)],
            None => self.ung_vien("chat", loc),
        };
        for model in ds {
            than["model"] = json!(model);
            let cong = match self.cong("chat", viec, &model, loc) {
                Ok(c) => c,
                Err(e) => {
                    if !da_goi {
                        loi = e;
                    }
                    continue;
                }
            };
            da_goi = true;
            loi = match cong.chat(&than, false).await {
                Ok(PhanHoiChat::Json(raw)) => {
                    let v: Value = serde_json::from_slice(&raw).unwrap_or(Value::Null);
                    if let Some(t) = nhan(&v["choices"][0]["message"]) {
                        return Ok((model, t));
                    }
                    LoiApi::new(502, "Nhà cung cấp trả lời không đúng dạng cần.", Some("api_error"), Some("upstream_error"))
                }
                Ok(PhanHoiChat::Sse(_)) => LoiApi::new(502, "Nhà cung cấp trả sai dạng.", Some("api_error"), Some("upstream_shape_changed")),
                Err(e) => e,
            };
        }
        // Đã gọi nguồn nội bộ thật thì giữ lỗi của lượt gọi, không thay bằng lỗi chế độ riêng tư.
        if !da_goi && crate::rieng_tu::chi_trong_nha::chi_trong_nha() {
            return Err(crate::rieng_tu::chi_trong_nha::loi_chi_trong_nha());
        }
        Err(loi)
    }

    /// Vẽ một ảnh; có `anh` thì sửa ảnh đó.
    pub(crate) async fn ve(&self, loi_nhan: &str, anh: Option<&[u8]>) -> Result<Vec<u8>, LoiApi> {
        kiem_cai_dat_model(&self.snap)?;
        let (kn, viec) = if anh.is_some() { ("anh_sua", "sửa ảnh") } else { ("anh", "vẽ ảnh") };
        let mut loi = LoiApi::new(503, format!("Chưa có nhà cung cấp nào {viec} được. Hãy thêm tài khoản ở Hệ thống → AI."), Some("api_error"), Some("no_account_available"));
        let mut da_goi = false;
        for model in self.ung_vien(kn, |_| true) {
            let cong = match self.cong(kn, viec, &model, |_| true) {
                Ok(c) => c,
                Err(e) => {
                    if !da_goi {
                        loi = e;
                    }
                    continue;
                }
            };
            da_goi = true;
            let kq = match anh {
                None => cong.goi_kha_nang(kn, &json!({"model": model, "prompt": loi_nhan, "n": 1, "response_format": "b64_json"})).await,
                Some(a) => {
                    let kieu = kieu_anh(a).unwrap_or("image/png");
                    let truong = [("model", model.as_str()), ("prompt", loi_nhan), ("n", "1"), ("response_format", "b64_json")];
                    cong.goi_kha_nang_tep(kn, YeuCauTep {
                        truong: truong.map(|(k, v)| (k.to_string(), v.to_string())).to_vec(),
                        tep: vec![TepTai { ten_truong: "image".into(), ten_tep: format!("anh.{}", kieu.trim_start_matches("image/")), kieu: kieu.into(), du_lieu: a.to_vec() }],
                    }).await
                }
            };
            match kq {
                Ok(ph) => match anh_dau(&ph) {
                    Some(b) => return Ok(b),
                    None => loi = LoiApi::new(502, "Nhà cung cấp không trả ảnh.", Some("api_error"), Some("upstream_error")),
                },
                Err(e) => loi = e,
            }
        }
        if !da_goi && crate::rieng_tu::chi_trong_nha::chi_trong_nha() {
            return Err(crate::rieng_tu::chi_trong_nha::loi_chi_trong_nha());
        }
        Err(loi)
    }
}

fn anh_dau(ph: &PhanHoiTho) -> Option<Vec<u8>> {
    let v: Value = serde_json::from_slice(&ph.than).ok()?;
    B64.decode(v["data"][0]["b64_json"].as_str()?).ok().filter(|b| kieu_anh(b).is_some())
}

#[tokio::test]
async fn model_hong_tra_loi_cau_hinh_khong_lo_noi_dung() {
    use axum::response::IntoResponse;

    let goc = std::env::temp_dir().join(format!("w2a-hoi-model-{}", rand::random::<u64>()));
    std::fs::create_dir(&goc).expect("thư mục");
    assert!(kiem_cai_dat_model(&crate::kho::nap_snapshot_va_model(&goc)).is_ok());
    std::fs::write(goc.join("model.json"), b"{\"noi_dung_gia\":").expect("ghi JSON hỏng");
    let snap = crate::kho::nap_snapshot_va_model(&goc);
    std::fs::remove_dir_all(&goc).expect("dọn");
    let tra = kiem_cai_dat_model(&snap).expect_err("phải báo lỗi cấu hình").into_response();
    assert_eq!(tra.status(), 500);
    let raw = axum::body::to_bytes(tra.into_body(), 4096).await.expect("thân");
    let v: Value = serde_json::from_slice(&raw).expect("JSON");
    assert!(v["error"]["message"].as_str().is_some_and(|s| s.contains("model.json")));
    assert!(!v.to_string().contains("noi_dung_gia"));
}

/// Đối tượng JSON trong câu trả lời, kể cả khi model bọc nó trong khối mã hay thêm lời dẫn.
pub(crate) fn json_trong_cau(tin: &Value) -> Option<Value> {
    let chu = tin["content"].as_str()?;
    let (dau, cuoi) = (chu.find('{')?, chu.rfind('}')?);
    serde_json::from_str(chu.get(dau..=cuoi)?).ok()
}
