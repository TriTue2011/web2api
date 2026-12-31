//! Module `google-flow`: tạo video bằng Google Flow (flow.google.com) với tài khoản Google của người dùng.
//!
//! Flow không có API công khai. Dịch vụ `may-dang-nhap` mở trang Flow bằng hồ sơ Google đã đăng nhập, gõ lời mô tả rồi bấm nút tạo
//! như người dùng, xong trả trọn tệp MP4. Đường này không lấy token reCAPTCHA và không giải thử thách: Google chặn thì lượt dừng và
//! báo, không thử tài khoản khác, vì đổi tài khoản lúc bị chặn chỉ làm thêm tài khoản bị nghi.
//!
//! Hợp đồng `POST /v1/google/flow/video` (Bearer là khoá dịch vụ): gửi `{profile, prompt, khung_hinh, anh, han_giay}`, nhận 200 kèm
//! `video/mp4`, hoặc JSON `{ma_loi, detail}`. Lượt hỏng giữa chừng không gửi lại: Flow có thể đã trừ điểm.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Map, Value, json};

use crate::api_tai_khoan::may_dang_nhap::ho_so_google;
use crate::be_tai_khoan::{Be, LyDo, NghiViec};
use crate::cau_hinh::CauHinh;
use crate::crypto::BoGiaiMaW2a1;
use crate::gemini_web::khoi_phuc::{doc_cau_hinh_may_dang_nhap, doc_json_co_tran, tao_client_dich_vu};
use crate::loi::LoiApi;
use crate::module_dung_san::KetQuaKiem;
use crate::nha_cung_cap::{BoxFutureChat, BoxFutureTho, NhaCungCapChat, PhanHoiTho, ThongTinModel};
use crate::tao_video::{VIDEO, VIDEO_TOI_DA_MB, YeuCauVideo};
use crate::thoi_gian::unix_now_secs;
use crate::tuyen::doc_phan_hoi_co_tran;

pub const ID: &str = "google-flow";
const TEN: &str = "Google Flow";
const DUONG: &str = "/v1/google/flow/video";
/// Hạn dịch vụ tự dừng; `tao_video` cắt cả lượt ở 15 phút nên phải ngắn hơn.
const HAN_LAM: u64 = 12 * 60;
const TRAN_LOI: usize = 64 * 1024;

fn bay_gio() -> u64 {
    u64::try_from(unix_now_secs()).unwrap_or(0)
}

fn loi(ma: u16, tin: impl std::fmt::Display, code: &str) -> LoiApi {
    LoiApi::new(ma, format!("{TEN}: {tin}"), Some("api_error"), Some(code))
}

/// Việc phải làm sau một lượt hỏng.
enum Sau {
    /// Tài khoản này không làm được: ghi lý do rồi thử tài khoản kế.
    DoiTaiKhoan(LyDo),
    /// Trình duyệt của tài khoản đang bận việc khác: thử tài khoản kế, không cho nghỉ.
    DangBan,
    /// Đổi tài khoản cũng vô ích hoặc có hại.
    Dung,
}

/// Phân loại theo mã lỗi có cấu trúc của dịch vụ, không đọc câu chữ.
///
/// Phiên nằm ở máy đăng nhập nên w2a không biết lúc nào nó được đăng nhập lại: chỉ dùng các lý do tự hồi theo thời gian.
fn phan_loai(http: u16, ma_loi: &str) -> (LoiApi, Sau) {
    match ma_loi {
        "can_dang_nhap" => (loi(503, "phiên Google đã hết, cần đăng nhập lại", "no_account_available"), Sau::DoiTaiKhoan(LyDo::PhienHetHan)),
        "het_luot" => (loi(429, "tài khoản hết điểm tạo video", "rate_limit_exceeded"), Sau::DoiTaiKhoan(LyDo::HetHanMuc)),
        "khong_co_flow" => (loi(503, "tài khoản này chưa dùng được Flow", "no_account_available"), Sau::DoiTaiKhoan(LyDo::KhongRo)),
        "ho_so_dang_ban" => (loi(429, "trình duyệt của tài khoản đang bận", "account_busy"), Sau::DangBan),
        "google_chan" => (loi(502, "Google chặn lượt này vì nghi thao tác tự động. Đã dừng, không thử tài khoản khác", "upstream_blocked"), Sau::Dung),
        "tu_choi_noi_dung" => (loi(400, "từ chối lời mô tả hoặc ảnh này. Sửa lại rồi gửi", "content_rejected"), Sau::Dung),
        "trang_doi" => (loi(502, "trang Flow đã đổi, w2a chưa nhận ra nút cần bấm", "upstream_changed"), Sau::Dung),
        "qua_gio" => (loi(504, "chưa làm xong video trong hạn. Không gửi lại vì có thể đã trừ điểm", "timeout"), Sau::Dung),
        "tinh_nang_tat" => (loi(503, "máy đăng nhập chưa bật nhóm «luong_anh»", "feature_disabled"), Sau::Dung),
        _ if http == 401 || http == 403 => (loi(503, "máy đăng nhập không nhận khoá dịch vụ", "service_auth"), Sau::Dung),
        _ if http == 404 => (loi(501, "máy đăng nhập bản này chưa có phần tạo video", "service_outdated"), Sau::Dung),
        _ => (loi(502, format!("không làm được video, mã {http}"), "upstream_error"), Sau::Dung),
    }
}

struct TaiKhoan {
    email: String,
    ho_so: String,
}

struct GoogleFlow {
    cau_hinh: CauHinh,
    ds: Vec<TaiKhoan>,
    be: Mutex<Be>,
}

/// Danh sách email trong ô cấu hình, cách nhau bằng dấu phẩy, chấm phẩy hoặc xuống dòng; bỏ trùng.
fn doc_tai_khoan(v: &Map<String, Value>) -> Result<Vec<TaiKhoan>, String> {
    let mut ds: Vec<TaiKhoan> = Vec::new();
    let tho = v.get("tai_khoan").and_then(Value::as_str).unwrap_or("");
    for e in tho.split([',', ';', '\n']).map(|e| e.trim().to_ascii_lowercase()).filter(|e| !e.is_empty()) {
        let ho_so = ho_so_google(&e).ok_or_else(|| format!("«{e}» không phải địa chỉ email."))?;
        if !ds.iter().any(|t| t.email == e) {
            ds.push(TaiKhoan { email: e, ho_so });
        }
    }
    if ds.is_empty() {
        return Err("Nhập ít nhất một email Google đã đăng nhập ở máy đăng nhập.".into());
    }
    Ok(ds)
}

pub fn tu_dia(cau_hinh: &CauHinh, v: &Map<String, Value>) -> Result<Arc<dyn NhaCungCapChat>, String> {
    let ds = doc_tai_khoan(v)?;
    let mut be = Be::moi();
    for t in &ds {
        be.them(&t.email).map_err(|_| "Quá nhiều tài khoản.".to_string())?;
    }
    Ok(Arc::new(GoogleFlow { cau_hinh: cau_hinh.clone(), ds, be: Mutex::new(be) }))
}

/// Lúc cài chỉ kiểm dạng email. Kiểm thật phải mở trang bằng tài khoản của người dùng nên để tới lúc tạo video.
pub fn kiem(cau_hinh: &CauHinh, moi: &Map<String, Value>) -> KetQuaKiem {
    KetQuaKiem { tung_khoa: Vec::new(), kq: tu_dia(cau_hinh, moi).map(|n| (n, Map::new())) }
}

impl GoogleFlow {
    fn khoa_be(&self) -> MutexGuard<'_, Be> {
        self.be.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn loi_het_tai_khoan(&self) -> LoiApi {
        let ds = self.khoa_be().trang_thai(VIDEO, bay_gio());
        let ly_do: Vec<String> = ds.iter().filter_map(|s| Some(format!("tài khoản {}: {}", s.thu_tu, s.ly_do?.thong_diep()))).collect();
        loi(503, format!("không còn tài khoản dùng được ({})", ly_do.join(" ; ")), "no_account_available")
    }

    async fn mot_luot(&self, ho_so: &str, yc: &YeuCauVideo) -> Result<Vec<u8>, (LoiApi, Sau)> {
        let dung = |e: LoiApi| (e, Sau::Dung);
        // Đọc ở mỗi lượt để dịch vụ đổi khoá thì theo kịp.
        let dv = doc_cau_hinh_may_dang_nhap(&self.cau_hinh, &BoGiaiMaW2a1)
            .ok()
            .flatten()
            .ok_or_else(|| dung(loi(503, "chưa nối máy đăng nhập", "service_not_configured")))?;
        let (client, goc) = tao_client_dich_vu(&dv, self.cau_hinh.cho_phep_loopback)
            .await
            .map_err(|_| dung(loi(502, "không nối được máy đăng nhập", "service_unreachable")))?;
        let than = json!({
            "profile": ho_so,
            "prompt": yc.prompt,
            "khung_hinh": if yc.ti_le.is_some_and(|t| t < 1.0) { "9:16" } else { "16:9" },
            "anh": yc.anh.as_ref().map(|a| B64.encode(&a.du_lieu)),
            "han_giay": HAN_LAM,
        });
        let r = client
            .post(format!("{goc}{DUONG}"))
            .bearer_auth(&dv.khoa_dich_vu)
            .timeout(Duration::from_secs(HAN_LAM + 60))
            .json(&than)
            .send()
            .await
            .map_err(|e| if e.is_timeout() { phan_loai(504, "qua_gio") } else { dung(loi(502, "không nối được máy đăng nhập", "service_unreachable")) })?;
        let http = r.status().as_u16();
        if http != 200 {
            let v = doc_json_co_tran(r, TRAN_LOI).await.unwrap_or(Value::Null);
            let ma_loi = v["ma_loi"].as_str().or_else(|| v["detail"]["ma_loi"].as_str()).unwrap_or("");
            return Err(phan_loai(http, ma_loi));
        }
        let b = doc_phan_hoi_co_tran(r, VIDEO_TOI_DA_MB << 20, VIDEO_TOI_DA_MB as f64, TEN).await.map_err(dung)?;
        // Hộp «ftyp» đứng đầu mọi tệp MP4.
        if b.get(4..8) != Some(&b"ftyp"[..]) {
            return Err(dung(loi(502, "tệp nhận được không phải video MP4", "no_video")));
        }
        Ok(b)
    }

    async fn lam(&self, yc: &YeuCauVideo) -> Result<Vec<u8>, LoiApi> {
        let mut cuoi = None;
        let thu_tu = self.khoa_be().thu_tu_thu(VIDEO, bay_gio());
        for email in thu_tu {
            let Some(tk) = self.ds.iter().find(|t| t.email == email) else { continue };
            crate::luong_dung::bao_phuc_vu(&tk.email);
            let (e, sau) = match self.mot_luot(&tk.ho_so, yc).await {
                Ok(b) => return Ok(b),
                Err(e) => e,
            };
            tracing::warn!(module = ID, ma = e.code.as_deref().unwrap_or(""), "tài khoản không làm được video");
            match sau {
                Sau::Dung => return Err(e),
                Sau::DangBan => {}
                Sau::DoiTaiKhoan(l) => {
                    self.khoa_be().bao_loi(&tk.email, l, VIDEO, None, bay_gio());
                }
            }
            cuoi = Some(e);
        }
        Err(cuoi.unwrap_or_else(|| self.loi_het_tai_khoan()))
    }
}

impl NhaCungCapChat for GoogleFlow {
    fn id(&self) -> &str {
        ID
    }

    fn ten(&self) -> &str {
        TEN
    }

    fn tien_to(&self) -> &str {
        ID
    }

    fn cung_cap(&self) -> Vec<String> {
        vec![VIDEO.to_string()]
    }

    fn danh_sach_models(&self) -> Vec<ThongTinModel> {
        vec![ThongTinModel { id: format!("{ID}/video"), nhan: Some("Tạo video".into()), kha_nang: vec![VIDEO.to_string()], muc: vec![] }]
    }

    fn chat<'a>(&'a self, _than: &'a Value, _stream: bool) -> BoxFutureChat<'a> {
        Box::pin(async { Err(LoiApi::new(400, format!("{TEN} chỉ tạo video, gọi ở /v1/videos."), Some("invalid_request_error"), Some("unsupported_model"))) })
    }

    fn goi_kha_nang<'a>(&'a self, kha_nang: &'a str, than: &'a Value) -> BoxFutureTho<'a> {
        Box::pin(async move {
            // Yêu cầu vẽ ảnh cũng có `prompt`: không chặn thì nó thành một video và trừ điểm.
            if kha_nang != VIDEO {
                return Err(LoiApi::new(501, format!("{TEN} chỉ tạo video."), Some("api_error"), Some("capability_not_supported")));
            }
            let than = self.lam(&YeuCauVideo::tu(than)?).await?;
            Ok(PhanHoiTho { ma: 200, kieu: "video/mp4".into(), than, retry_after: None })
        })
    }

    fn dang_dung(&self) -> bool {
        true
    }

    fn vai_tro(&self, email: &str) -> Option<&'static str> {
        self.khoa_be().vai_tro(VIDEO, email, bay_gio())
    }

    fn nghi(&self, email: &str) -> Vec<NghiViec> {
        self.khoa_be().nghi(email, bay_gio())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn viec_khac_video_thi_tu_choi() {
        let v = json!({"tai_khoan": "tot@gmail.com"});
        let ncc = tu_dia(&CauHinh::tu_tra_cuu(|_| None), v.as_object().expect("đối tượng")).expect("dựng");
        for kn in ["anh", "anh_sua", "noi", ""] {
            let e = ncc.goi_kha_nang(kn, &json!({"prompt": "mèo"})).await.err().expect("phải từ chối");
            assert_eq!((e.ma, e.code.as_deref()), (501, Some("capability_not_supported")), "{kn}");
        }
    }
}
