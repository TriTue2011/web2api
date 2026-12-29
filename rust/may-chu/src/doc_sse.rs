//! Đọc luồng SSE của nhà cung cấp thành các sự kiện JSON trọn vẹn.

use serde_json::Value;

/// Gom các dòng `data:` của một sự kiện tới dòng trống. Chuẩn SSE cho phép một JSON trải trên nhiều dòng; đọc rời từng dòng thì
/// mất nội dung mà không báo gì. Mỗi dòng tự nó đã là JSON trọn vẹn thì nhận ngay, không bắt chờ dòng trống. Sự kiện nhiều dòng chỉ
/// thử đọc MỘT lần ở dòng trống: thử lại sau từng dòng thì nguồn gửi hàng trăm nghìn dòng ngắn sẽ chiếm trọn một nhân CPU.
#[derive(Default)]
pub(crate) struct SuKien(Vec<u8>);

impl SuKien {
    /// Trả `true` khi sự kiện không rỗng hỏng JSON (trừ dấu kết thúc `[DONE]`).
    pub(crate) fn nhan(&mut self, dong: &[u8], ra: &mut Vec<Value>) -> bool {
        if dong.is_empty() {
            let hong = !self.0.is_empty()
                && self.0 != b"[DONE]"
                && match serde_json::from_slice::<Value>(&self.0) {
                    Ok(v) => {
                        ra.push(v);
                        false
                    }
                    Err(_) => true,
                };
            self.0.clear();
            return hong;
        }
        let Some(d) = dong.strip_prefix(b"data:").map(<[u8]>::trim_ascii) else { return false };
        if self.0.is_empty() {
            match serde_json::from_slice(d) {
                Ok(v) => ra.push(v),
                Err(_) => self.0.extend_from_slice(d),
            }
            return false;
        }
        self.0.push(b'\n');
        self.0.extend_from_slice(d);
        false
    }
}

/// Phản hồi SSE đang mở, có trần tổng dung lượng.
pub(crate) struct DocSse {
    resp: reqwest::Response,
    dem: Vec<u8>,
    su_kien: SuKien,
    hong: bool,
    da_nhan: usize,
    tran: usize,
}

impl DocSse {
    pub(crate) fn moi(resp: reqwest::Response, tran: usize) -> Self {
        Self { resp, dem: Vec::new(), su_kien: SuKien::default(), hong: false, da_nhan: 0, tran }
    }

    /// Các sự kiện trọn vẹn kế tiếp; `None` khi nguồn đóng.
    pub(crate) async fn ke(&mut self) -> Result<Option<Vec<Value>>, &'static str> {
        loop {
            if std::mem::take(&mut self.hong) {
                return Err("sự kiện SSE hỏng JSON");
            }
            // Đọc tiếp phần còn lại sau lỗi trước khi chờ nguồn gửi thêm.
            let khuc = if self.dem.contains(&b'\n') {
                Some(Default::default())
            } else {
                self.resp.chunk().await.map_err(|e| {
                    if e.is_timeout() { "im lặng quá lâu giữa chừng" } else { "luồng đứt giữa chừng" }
                })?
            };
            let het = khuc.is_none();
            match khuc {
                Some(k) => {
                    self.da_nhan = self.da_nhan.saturating_add(k.len());
                    if self.da_nhan > self.tran {
                        return Err("phản hồi vượt trần dung lượng");
                    }
                    self.dem.extend_from_slice(&k);
                }
                None => self.dem.push(b'\n'),
            }
            let mut ds = Vec::new();
            // Bỏ phần đã đọc MỘT lần ở cuối: chép lại phần đuôi sau từng dòng thì một khúc toàn dòng ngắn tốn bậc hai.
            let mut dau = 0;
            while let Some(i) = self.dem[dau..].iter().position(|b| *b == b'\n') {
                self.hong = self.su_kien.nhan(self.dem[dau..dau + i].trim_ascii(), &mut ds);
                dau += i + 1;
                if self.hong {
                    break;
                }
            }
            self.dem.drain(..dau);
            if het && !self.hong {
                self.hong = self.su_kien.nhan(b"", &mut ds);
            }
            // Trả các sự kiện trước lỗi rồi báo lỗi ở lượt kế tiếp.
            if !ds.is_empty() {
                return Ok(Some(ds));
            }
            if self.hong {
                continue;
            }
            if het {
                return Ok(None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn mot_su_kien_trai_nhieu_dong_khong_mat_noi_dung() {
        let doc = |s: &str| {
            let (mut sk, mut ra) = (SuKien::default(), Vec::new());
            s.lines().for_each(|d| { sk.nhan(d.trim().as_bytes(), &mut ra); });
            ra
        };
        assert_eq!(doc("event: x\ndata: {\"a\":\ndata: 1}\n\ndata: {\"b\":2}\n\n"), [json!({"a": 1}), json!({"b": 2})]);
        assert_eq!(doc("data: {\"a\":1}\ndata: {\"b\":2}"), [json!({"a": 1}), json!({"b": 2})], "không có dòng trống vẫn nhận ngay");
        assert_eq!(doc("data: [DONE]\n\ndata: {\"b\":2}\n\n"), [json!({"b": 2})], "dòng không phải JSON không dính sang sự kiện sau");
        assert_eq!(doc(": giữ kết nối\ndata: {\"a\":\n\ndata: {\"b\":2}"), [json!({"b": 2})]);
    }

    #[tokio::test]
    async fn tra_su_kien_truoc_loi_trong_cung_khuc() {
        let than = "data: {\"a\":1}\n\ndata: {\"b\":\n\ndata: {\"c\":3}\n\n";
        let resp = reqwest::Response::from(axum::http::Response::new(than));
        let mut doc = DocSse::moi(resp, 1024);
        assert_eq!(doc.ke().await.unwrap(), Some(vec![json!({"a": 1})]));
        assert_eq!(doc.ke().await.unwrap_err(), "sự kiện SSE hỏng JSON");
    }

    #[tokio::test]
    async fn doc_tiep_su_kien_sau_loi_json() {
        let than = "data: {\"a\":\n\ndata: {\"b\":2}\n\ndata: [DONE]\n\n";
        let resp = reqwest::Response::from(axum::http::Response::new(than));
        let mut doc = DocSse::moi(resp, 1024);
        assert_eq!(doc.ke().await.unwrap_err(), "sự kiện SSE hỏng JSON");
        assert_eq!(doc.ke().await.unwrap(), Some(vec![json!({"b": 2})]));
        assert_eq!(doc.ke().await.unwrap(), None);
    }
}
