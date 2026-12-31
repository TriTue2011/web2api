//! Danh sách model của TỪNG tài khoản trong một nhà cung cấp. Gói khác nhau thì model khác nhau, nên hỏi một tài khoản rồi áp cho
//! tất cả sẽ giấu model của gói cao, hoặc giao việc cho tài khoản không có model đó.

use std::collections::{HashMap, HashSet};

use crate::nha_cung_cap::ThongTinModel;

/// Mã tài khoản → (lúc phải hỏi lại, danh sách). Danh sách rỗng = chưa hỏi được lần nào.
#[derive(Debug, Default)]
pub struct ModelTheoTk(HashMap<String, (u64, Vec<ThongTinModel>)>);

impl ModelTheoTk {
    /// Ghi kết quả một lần hỏi. Hỏi hỏng (`ds` rỗng) thì giữ danh sách cũ, chỉ dời giờ hỏi lại.
    pub fn nhan(&mut self, tk: &str, hoi_lai: u64, ds: Vec<ThongTinModel>) {
        let o = self.0.entry(tk.to_string()).or_default();
        o.0 = hoi_lai;
        if !ds.is_empty() {
            o.1 = ds;
        }
    }

    pub fn can_hoi(&self, tk: &str, bay_gio: u64) -> bool {
        self.0.get(tk).is_none_or(|o| o.0 <= bay_gio)
    }

    pub fn da_hoi(&self, tk: &str) -> bool {
        self.0.contains_key(tk)
    }

    /// Phiên hay gói vừa đổi: hỏi lại, trong lúc chờ vẫn dùng danh sách cũ.
    pub fn hoi_lai_ngay(&mut self, tk: &str) {
        if let Some(o) = self.0.get_mut(tk) {
            o.0 = 0;
        }
    }

    /// Chưa có danh sách nào mà khách đang chờ: không đợi hết giờ nghỉ sau lần hỏi hỏng, vì không có gì để dùng tạm.
    pub fn hoi_lai_neu_trong(&mut self) {
        if self.0.values().all(|o| o.1.is_empty()) {
            self.0.values_mut().for_each(|o| o.0 = 0);
        }
    }

    pub fn bo(&mut self, tk: &str) {
        self.0.remove(tk);
    }

    fn biet(&self, tk: &str) -> Option<&Vec<ThongTinModel>> {
        self.0.get(tk).map(|o| &o.1).filter(|d| !d.is_empty())
    }

    /// Gộp danh sách của các tài khoản `dung`, mỗi model một lần, theo thứ tự tài khoản.
    pub fn gop<'a>(&self, dung: impl IntoIterator<Item = &'a str>) -> Vec<ThongTinModel> {
        let mut thay = HashSet::new();
        dung.into_iter().filter_map(|t| self.biet(t)).flatten().filter(|m| thay.insert(m.id.as_str())).cloned().collect()
    }

    /// Tài khoản này gọi được model không, xét giữa các tài khoản `song`. Không ai được biết là có thì không lọc: để nhà cung cấp
    /// trả lời. Chưa hỏi được danh sách của chính nó thì chỉ tin model mà mọi tài khoản khác đều có.
    pub fn co(&self, song: &[String], tk: &str, model: &str) -> bool {
        let co = |t: &str| self.biet(t).map(|d| d.iter().any(|m| m.id == model));
        duoc_giao(song.iter().map(|t| co(t)), co(tk))
    }

    /// Model đầu tiên mà mọi tài khoản đều có, để việc không chọn model không bị dồn vào một tài khoản.
    pub fn chung(&self, song: &[String]) -> Option<String> {
        let ds = self.gop(song.iter().map(String::as_str));
        let chung = ds.iter().find(|m| song.iter().filter_map(|t| self.biet(t)).all(|d| d.iter().any(|x| x.id == m.id)));
        chung.or(ds.first()).map(|m| m.id.clone())
    }
}

/// Phần xét của [`ModelTheoTk::co`]: `song` là mọi tài khoản, `cua` là tài khoản đang xét; `None` = chưa biết danh sách.
pub fn duoc_giao(song: impl Iterator<Item = Option<bool>>, cua: Option<bool>) -> bool {
    let biet: Vec<bool> = song.flatten().collect();
    !biet.contains(&true) || cua.unwrap_or_else(|| !biet.contains(&false))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ds(ten: &[&str]) -> Vec<ThongTinModel> {
        ten.iter().map(|t| ThongTinModel { id: t.to_string(), nhan: None, kha_nang: vec!["chat".into()], muc: vec![] }).collect()
    }

    #[test]
    fn moi_goi_mot_danh_sach() {
        let song: Vec<String> = ["cao", "thuong", "chua"].map(String::from).to_vec();
        let mut m = ModelTheoTk::default();
        assert!(m.co(&song, "chua", "gi-cung-duoc") && m.chung(&song).is_none());
        m.nhan("cao", 100, ds(&["rieng", "chung"]));
        m.nhan("thuong", 100, ds(&["chung"]));
        m.nhan("chua", 60, Vec::new());
        let ten: Vec<_> = m.gop(["thuong", "cao"]).into_iter().map(|x| x.id).collect();
        assert_eq!(ten, ["chung", "rieng"]);
        let ai = |model: &str| song.iter().filter(|t| m.co(&song, t, model)).map(String::as_str).collect::<Vec<_>>();
        assert_eq!(ai("rieng"), ["cao"]);
        assert_eq!(ai("chung"), ["cao", "thuong", "chua"]);
        assert_eq!(ai("khong-ai-khai"), ["cao", "thuong", "chua"], "model ẩn vẫn để nhà cung cấp trả lời");
        assert_eq!(m.chung(&song).as_deref(), Some("chung"));
        // Hỏi hỏng mà chưa có gì để dùng thì hỏi lại ngay; đã có danh sách thì vẫn nghỉ đủ giờ.
        let mut hong = ModelTheoTk::default();
        hong.nhan("a", 100, Vec::new());
        assert!(!hong.can_hoi("a", 50));
        hong.hoi_lai_neu_trong();
        m.hoi_lai_neu_trong();
        assert!(hong.can_hoi("a", 50) && !m.can_hoi("cao", 50));
        assert!(m.can_hoi("moi", 0) && !m.can_hoi("cao", 99) && m.can_hoi("cao", 100));
        // Hỏi lại mà hỏng thì vẫn giữ danh sách cũ.
        m.nhan("cao", 200, Vec::new());
        assert!(m.co(&song, "cao", "rieng") && !m.can_hoi("cao", 150));
    }
}
