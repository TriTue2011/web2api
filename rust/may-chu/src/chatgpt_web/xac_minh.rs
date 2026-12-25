//! Điểm nối cho bước xác minh trước khi gửi tin.
//!
//! Trước mỗi lượt, chatgpt.com cho biết lượt đó cần xác minh gì. Không cần thì gửi luôn. Cần thì giao cho [`XacMinh`]; w2a không tự
//! tạo mã xác minh nên bản mặc định [`ChuaCo`] báo lỗi rõ ràng để khách hoặc combo chuyển sang đường khác (Codex).

use serde_json::Value;

use crate::loi::LoiApi;
use crate::module_rust::BoxFuture;

/// Các bước xác minh mà máy chủ đòi cho một lượt; tên lấy nguyên từ phản hồi của máy chủ.
#[derive(Debug, PartialEq, Eq)]
pub struct Doi(pub Vec<String>);

impl Doi {
    /// Đọc theo cấu trúc: mục nào có `required: true` là một bước. Máy chủ thêm bước mới thì vẫn nhận ra.
    pub fn doc(yeu_cau: &Value) -> Self {
        let muc = yeu_cau.as_object().into_iter().flatten();
        Self(muc.filter(|(_, v)| v["required"] == true).map(|(k, _)| k.clone()).collect())
    }
}

/// Đáp ứng yêu cầu xác minh: trả các tiêu đề cần gửi kèm lượt đó.
pub trait XacMinh: Send + Sync {
    /// Có làm được không; `false` thì không quảng bá model trò chuyện khi máy chủ còn đòi xác minh.
    fn san_sang(&self) -> bool;
    fn dap_ung<'a>(&'a self, doi: &'a Doi) -> BoxFuture<'a, Result<Vec<(String, String)>, LoiApi>>;
}

pub struct ChuaCo;

impl XacMinh for ChuaCo {
    fn san_sang(&self) -> bool {
        false
    }

    fn dap_ung<'a>(&'a self, doi: &'a Doi) -> BoxFuture<'a, Result<Vec<(String, String)>, LoiApi>> {
        Box::pin(async move {
            Err(LoiApi::new(
                501,
                format!(
                    "ChatGPT Web: OpenAI đòi mã xác minh do trang chatgpt.com tự sinh ({}), w2a không tạo mã này. Hãy đặt tệp chạy chatgpt2api cạnh w2a (xem dich-vu/chatgpt2api) hoặc liên kết Codex cho tài khoản đó.",
                    doi.0.join(", ")
                ),
                Some("api_error"),
                Some("verification_required"),
            ))
        })
    }
}
