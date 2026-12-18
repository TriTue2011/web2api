//! Lỗi HTTP chuẩn OpenAI `{"error": {"message", "type", "code"}}`.

use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Json, Response};
use loi_openai_thuan_rs::thuan::{MaLoi, than_loi};
use thiserror::Error;

/// Lỗi API dựng theo hợp đồng OpenAI và chuyển thẳng thành phản hồi HTTP có tiêu đề đi kèm.
#[derive(Debug, Error)]
#[error("{thong_diep}")]
pub struct LoiApi {
    pub ma: u16,
    pub thong_diep: String,
    pub loai: Option<String>,
    pub code: Option<String>,
    pub tieu_de: Vec<(String, String)>,
}

impl LoiApi {
    pub fn new(
        ma: u16,
        thong_diep: impl Into<String>,
        loai: Option<&str>,
        code: Option<&str>,
    ) -> Self {
        Self {
            ma,
            thong_diep: thong_diep.into(),
            loai: loai.map(str::to_string),
            code: code.map(str::to_string),
            tieu_de: Vec::new(),
        }
    }

    pub fn voi_tieu_de(mut self, ten: impl Into<String>, gia_tri: impl Into<String>) -> Self {
        self.tieu_de.push((ten.into(), gia_tri.into()));
        self
    }

    pub fn thieu_hoac_sai_khoa() -> Self {
        Self::new(
            401,
            "Thiếu hoặc sai khoá xác thực. Gửi header «Authorization: Bearer <khoá>».",
            Some("invalid_request_error"),
            Some("invalid_api_key"),
        )
        .voi_tieu_de("WWW-Authenticate", "Bearer")
    }

    pub fn khoa_khach_bi_tat() -> Self {
        Self::new(
            401,
            "Khoá khách đã bị tắt hoặc thu hồi.",
            Some("invalid_request_error"),
            Some("invalid_api_key"),
        )
        .voi_tieu_de("WWW-Authenticate", "Bearer")
    }

    pub fn cam_truy_cap() -> Self {
        Self::new(
            403,
            "Không có quyền truy cập.",
            Some("permission_error"),
            Some("forbidden"),
        )
    }

    pub fn thieu_pham_vi(thong_diep: impl Into<String>) -> Self {
        Self::new(
            403,
            thong_diep,
            Some("insufficient_scope"),
            Some("insufficient_scope"),
        )
    }

    pub fn kho_khoa_khach_hong() -> Self {
        Self::new(
            503,
            "Kho khoá khách không đọc được. Khôi phục tệp khoa_khach.json từ bản sao lưu (Hệ thống → Sao lưu) rồi thử lại; các thao tác ghi khoá bị khoá để không ghi đè khoá hiện có.",
            Some("server_error"),
            Some("guest_key_store_unreadable"),
        )
    }

    pub fn qua_tai(thong_diep: impl Into<String>) -> Self {
        Self::new(
            429,
            thong_diep,
            Some("rate_limit_error"),
            Some("rate_limit_exceeded"),
        )
        .voi_tieu_de("Retry-After", "1")
    }
}

impl IntoResponse for LoiApi {
    fn into_response(self) -> Response {
        let tl = than_loi(
            self.ma,
            &self.thong_diep,
            self.loai.as_deref(),
            self.code.as_deref(),
        );
        let code_json = match tl.code {
            MaLoi::Chuoi(s) => serde_json::Value::String(s),
            MaLoi::So(n) => serde_json::Value::Number(n.into()),
        };
        let than = serde_json::json!({
            "error": {
                "message": tl.message,
                "type": tl.kind,
                "code": code_json,
            }
        });
        let status = StatusCode::from_u16(self.ma).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let mut resp = (status, Json(than)).into_response();
        let headers = resp.headers_mut();
        for (ten, gia_tri) in self.tieu_de {
            if let (Ok(name), Ok(val)) = (
                HeaderName::from_bytes(ten.as_bytes()),
                HeaderValue::from_str(&gia_tri),
            ) {
                headers.insert(name, val);
            }
        }
        resp
    }
}
