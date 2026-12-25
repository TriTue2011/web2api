//! Thân `multipart/form-data` của các đường `/v1` nhận tệp (`audio/transcriptions`, `images/edits`).
//!
//! Lõi đọc multipart MỘT lần thành [`YeuCauTep`] rồi mới chọn module — module không tự phân tích multipart.
//! Khác bản Python ở một điểm có chủ ý: **giữ nguyên tên trường khách gửi** khi chuyển tiếp (`image[]`,
//! `timestamp_granularities[]` đi nguyên). Máy chủ OpenAI-tương-thích ngoài đời (OpenAI, Speaches…) khai đúng các
//! tên có hậu tố `[]` này; bản Python bỏ hậu tố khi chuyển tiếp nên danh sách một phần tử có thể không được nhận.
//! Chỉ khi KIỂM (đếm tệp, tìm trường) mới coi `image[]` và `image` là một.
//!
//! Trần: tổng thân đã bị chặn ở tầng gọi (`WEB2API_THAN_TOI_DA_MB`, kiểm Content-Length trước, rồi đếm byte thật);
//! ở đây thêm trần SỐ phần để không bị gửi hàng nghìn phần nhỏ.

use axum::body::Bytes;
use axum::http::{HeaderMap, header};
use chuyen_tiep_thuan_rs::thuan::lam_sach_content_type;

use crate::loi::LoiApi;

/// Sửa ảnh của chuẩn OpenAI nhận tới 16 ảnh + 1 mặt nạ; dư ra một chút, vẫn chặn kiểu gửi hàng nghìn phần nhỏ.
pub const SO_TEP_TOI_DA: usize = 20;
pub const SO_TRUONG_TOI_DA: usize = 100;
/// Một trường CHỮ (prompt dài nhất của chuẩn OpenAI ~32 000 ký tự ≈ 128 KB UTF-8).
pub const TRUONG_CHU_TOI_DA_BYTE: usize = 1024 * 1024;
const TEN_TRUONG_TOI_DA: usize = 128;
const TEN_TEP_TOI_DA: usize = 120;

/// Một phần tệp của yêu cầu.
#[derive(Debug, Clone)]
pub struct TepTai {
    /// Tên trường NGUYÊN VĂN khách gửi (có thể có hậu tố `[]`).
    pub ten_truong: String,
    /// Tên tệp khách khai — không tin được, không dùng làm đường dẫn.
    pub ten_tep: String,
    /// Kiểu nội dung khách khai; vắng thì `application/octet-stream`.
    pub kieu: String,
    pub du_lieu: Vec<u8>,
}

/// Yêu cầu multipart đã đọc: trường chữ và tệp theo đúng thứ tự gửi.
#[derive(Debug, Clone, Default)]
pub struct YeuCauTep {
    pub truong: Vec<(String, String)>,
    pub tep: Vec<TepTai>,
}

fn goc(ten: &str) -> &str {
    ten.strip_suffix("[]").unwrap_or(ten)
}

impl YeuCauTep {
    /// Giá trị đầu tiên của trường chữ `ten` (bỏ hậu tố `[]` khi so).
    pub fn truong_dau(&self, ten: &str) -> Option<&str> {
        self.truong
            .iter()
            .find(|(k, _)| goc(k) == ten)
            .map(|(_, v)| v.as_str())
    }

    /// Số phần tệp thuộc trường `ten` (`image` và `image[]` cùng đếm).
    pub fn dem_tep(&self, ten: &str) -> usize {
        self.tep.iter().filter(|t| goc(&t.ten_truong) == ten).count()
    }

    /// Bỏ `<tien_to>/` ở đầu giá trị trường `model` (module từ xa không biết tiền tố của lõi).
    pub fn bo_tien_to_model(&mut self, tien_to: &str) {
        let tt = format!("{tien_to}/");
        for (k, v) in &mut self.truong {
            if k == "model"
                && let Some(con_lai) = v.strip_prefix(&tt)
            {
                *v = con_lai.to_string();
            }
        }
    }

    /// Dựng lại thân gửi đi cho `reqwest`: tên trường nguyên văn, tên tệp và kiểu đã làm sạch.
    pub fn thanh_form(&self) -> reqwest::multipart::Form {
        let mut form = reqwest::multipart::Form::new();
        for (k, v) in &self.truong {
            form = form.text(k.clone(), v.clone());
        }
        for t in &self.tep {
            let ten_tep = lam_sach_ten_tep(&t.ten_tep, &format!("{}.bin", goc(&t.ten_truong)));
            let kieu = lam_sach_content_type(&t.kieu);
            let phan = reqwest::multipart::Part::bytes(t.du_lieu.clone()).file_name(ten_tep);
            let phan = match phan.mime_str(&kieu) {
                Ok(p) => p,
                Err(_) => reqwest::multipart::Part::bytes(t.du_lieu.clone())
                    .file_name(lam_sach_ten_tep(&t.ten_tep, "tep.bin")),
            };
            form = form.part(t.ten_truong.clone(), phan);
        }
        form
    }
}

/// Làm sạch tên tệp khách khai: bỏ đường dẫn, ký tự điều khiển và dấu nháy; rỗng/`.`/`..` thì dùng `mac_dinh`.
pub fn lam_sach_ten_tep(ten: &str, mac_dinh: &str) -> String {
    let cuoi = ten.rsplit(['/', '\\']).next().unwrap_or("");
    let sach: String = cuoi
        .chars()
        .filter(|c| !c.is_control() && *c != '"')
        .take(TEN_TEP_TOI_DA)
        .collect();
    let sach = sach.trim().to_string();
    if sach.is_empty() || sach == "." || sach == ".." {
        mac_dinh.to_string()
    } else {
        sach
    }
}

/// `Content-Type` là `multipart/form-data` (không phân biệt hoa thường, bỏ tham số).
pub fn la_multipart(headers: &HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| {
            ct.split(';')
                .next()
                .is_some_and(|k| k.trim().eq_ignore_ascii_case("multipart/form-data"))
        })
}

fn loi_mp(thong_diep: impl Into<String>) -> LoiApi {
    LoiApi::new(400, thong_diep, None, Some("invalid_multipart"))
}

/// Đọc thân đã gom đủ (đã qua trần kích thước) thành [`YeuCauTep`].
pub async fn doc(headers: &HeaderMap, than: Bytes) -> Result<YeuCauTep, LoiApi> {
    let Some(kieu) = headers.get(header::CONTENT_TYPE) else {
        return Err(loi_mp("Thiếu Content-Type multipart/form-data"));
    };
    // Thân đã gom đủ và đã qua trần của từng đường. Không dùng extractor `Multipart` của axum trên một Request dựng mới: Request đó
    // không mang `DefaultBodyLimit::disable()` của route nên axum áp lại trần mặc định 2 MB — ảnh sửa hay tệp tiếng trên 2 MB
    // bị trả «Thân multipart không hợp lệ» (đo 24/12/2026 với ảnh 2,97 MB). multer chính là bộ đọc axum dùng bên dưới.
    let boundary = kieu
        .to_str()
        .ok()
        .and_then(|k| multer::parse_boundary(k).ok())
        .ok_or_else(|| loi_mp("Thân multipart không hợp lệ (thiếu boundary hoặc sai khuôn)"))?;
    let mut mp = multer::Multipart::new(futures_util::stream::once(async move { Ok::<_, std::convert::Infallible>(than) }), boundary);

    let mut kq = YeuCauTep::default();
    while let Some(truong) = mp
        .next_field()
        .await
        .map_err(|_| loi_mp("Thân multipart không hợp lệ"))?
    {
        let ten = truong.name().unwrap_or("").to_string();
        if ten.is_empty() || ten.len() > TEN_TRUONG_TOI_DA || ten.chars().any(char::is_control) {
            return Err(loi_mp("Tên trường multipart rỗng, quá dài hoặc có ký tự điều khiển"));
        }
        let ten_tep = truong.file_name().map(str::to_string);
        let kieu_phan = truong.content_type().map(ToString::to_string);
        let du_lieu = truong
            .bytes()
            .await
            .map_err(|_| loi_mp("Không đọc được một phần của thân multipart"))?;
        match ten_tep {
            Some(ten_tep) => {
                if kq.tep.len() >= SO_TEP_TOI_DA {
                    return Err(loi_mp(format!("Quá {SO_TEP_TOI_DA} tệp trong một yêu cầu")));
                }
                kq.tep.push(TepTai {
                    ten_truong: ten,
                    ten_tep,
                    kieu: kieu_phan.unwrap_or_else(|| "application/octet-stream".to_string()),
                    du_lieu: du_lieu.to_vec(),
                });
            }
            None => {
                if kq.truong.len() >= SO_TRUONG_TOI_DA {
                    return Err(loi_mp(format!("Quá {SO_TRUONG_TOI_DA} trường chữ trong một yêu cầu")));
                }
                if du_lieu.len() > TRUONG_CHU_TOI_DA_BYTE {
                    return Err(loi_mp("Một trường chữ vượt trần 1 MB"));
                }
                let Ok(chu) = String::from_utf8(du_lieu.to_vec()) else {
                    return Err(loi_mp("Trường chữ phải là UTF-8"));
                };
                kq.truong.push((ten, chu));
            }
        }
    }
    Ok(kq)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn doc_than_lon_hon_2mb_khong_bi_tran_mac_dinh_cua_axum() {
        let tep = vec![7_u8; 3 * 1024 * 1024];
        let mut than = b"--b0\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\nm\r\n--b0\r\nContent-Disposition: form-data; name=\"image\"; filename=\"a.png\"\r\nContent-Type: image/png\r\n\r\n".to_vec();
        than.extend_from_slice(&tep);
        than.extend_from_slice(b"\r\n--b0--\r\n");
        let mut h = HeaderMap::new();
        h.insert(header::CONTENT_TYPE, "multipart/form-data; boundary=b0".parse().unwrap());
        let yc = doc(&h, Bytes::from(than)).await.expect("thân 3 MB phải đọc được");
        assert_eq!(yc.truong_dau("model"), Some("m"));
        assert_eq!(yc.tep.len(), 1);
        assert_eq!(yc.tep[0].du_lieu.len(), tep.len());
        assert_eq!(yc.tep[0].kieu, "image/png");
    }

    #[tokio::test]
    async fn thieu_boundary_bao_loi_ro() {
        let mut h = HeaderMap::new();
        h.insert(header::CONTENT_TYPE, "multipart/form-data".parse().unwrap());
        assert!(doc(&h, Bytes::from_static(b"x")).await.is_err());
    }

    #[test]
    fn lam_sach_ten_tep_bo_duong_dan_dieu_khien_va_nhay() {
        assert_eq!(lam_sach_ten_tep("../../etc/passwd", "x.bin"), "passwd");
        assert_eq!(lam_sach_ten_tep("C:\\a\\b.wav", "x.bin"), "b.wav");
        assert_eq!(lam_sach_ten_tep("a\"b\r\n.png", "x.bin"), "ab.png");
        assert_eq!(lam_sach_ten_tep("..", "x.bin"), "x.bin");
        assert_eq!(lam_sach_ten_tep("", "x.bin"), "x.bin");
        assert_eq!(lam_sach_ten_tep(&"a".repeat(500), "x.bin").len(), TEN_TEP_TOI_DA);
    }

    #[test]
    fn dem_tep_va_truong_dau_coi_hau_to_ngoac_la_cung_truong() {
        let yc = YeuCauTep {
            truong: vec![("prompt[]".into(), "p".into())],
            tep: vec![
                TepTai { ten_truong: "image[]".into(), ten_tep: "a".into(), kieu: "image/png".into(), du_lieu: vec![1] },
                TepTai { ten_truong: "image".into(), ten_tep: "b".into(), kieu: "image/png".into(), du_lieu: vec![2] },
            ],
        };
        assert_eq!(yc.dem_tep("image"), 2);
        assert_eq!(yc.dem_tep("mask"), 0);
        assert_eq!(yc.truong_dau("prompt"), Some("p"));
    }

    #[test]
    fn bo_tien_to_model_chi_dong_vao_truong_model() {
        let mut yc = YeuCauTep {
            truong: vec![("model".into(), "txa/whisper".into()), ("prompt".into(), "txa/giu".into())],
            tep: vec![],
        };
        yc.bo_tien_to_model("txa");
        assert_eq!(yc.truong_dau("model"), Some("whisper"));
        assert_eq!(yc.truong_dau("prompt"), Some("txa/giu"));
    }
}
