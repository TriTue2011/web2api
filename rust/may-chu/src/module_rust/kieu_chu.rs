//! Đổi tập Markdown nhỏ dùng chung của máy chủ sang kiểu chữ riêng của từng kênh nhắn tin.
//!
//! ```text
//! # 📝 SỔ GHI NHỚ        tiêu đề
//! ---                    đường kẻ
//! 1. nội dung            số thứ tự
//! **chữ đậm**
//! ```
//!
//! Cả Telegram (`entities`), Zalo Bot (`text_styles`) và Zalo cá nhân (`styles`) đều nhận chữ THUẦN kèm danh sách đoạn kiểu. Dùng
//! lối đó chứ không gửi HTML hay Markdown của kênh: chữ từ ngoài không bao giờ được kênh đọc như thẻ, nên không chèn được liên kết
//! giả và không cần bộ escape cho từng kênh. Vị trí của cả ba đều tính bằng đơn vị UTF-16.

use serde_json::{Value, json};

use super::tach_tin;

const DUONG_KE: &str = "━━━━━━━━━━━━━━━";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kieu {
    TieuDe,
    So,
    Dam,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Doan {
    dau: usize,
    dai: usize,
    kieu: Kieu,
}

/// Chữ thuần, kèm các đoạn có kiểu (không đoạn nào chồng nhau).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ChuKieu {
    pub chu: String,
    doan: Vec<Doan>,
    /// Độ dài của `chu` theo UTF-16.
    dai: usize,
}

fn u16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

impl ChuKieu {
    fn them(&mut self, s: &str, kieu: Option<Kieu>) {
        let dai = u16_len(s);
        if let Some(kieu) = kieu.filter(|_| dai > 0) {
            self.doan.push(Doan { dau: self.dai, dai, kieu });
        }
        self.chu.push_str(s);
        self.dai += dai;
    }

    /// Chữ trong một dòng. Cặp `**` phải ôm sát chữ và đóng ngay trong dòng; dấu lẻ để nguyên và không kéo theo phần sau. `ca_dong`
    /// là kiểu của cả dòng (tiêu đề): dấu đậm bên trong chỉ bị bỏ đi.
    fn them_dong(&mut self, mut con: &str, ca_dong: Option<Kieu>) {
        while let Some(mo) = con.find("**") {
            let sau = &con[mo + 2..];
            let trong = sau.find("**").map(|d| &sau[..d]).filter(|t| !t.is_empty() && t.trim() == *t);
            let Some(trong) = trong else {
                self.them(&con[..mo + 2], ca_dong);
                con = sau;
                continue;
            };
            self.them(&con[..mo], ca_dong);
            self.them(trong, ca_dong.or(Some(Kieu::Dam)));
            con = &sau[trong.len() + 2..];
        }
        self.them(con, ca_dong);
    }

    /// `entities` của Telegram: không có màu hay cỡ chữ nên mọi kiểu đều là đậm.
    pub fn telegram(&self) -> Value {
        self.doan.iter().map(|d| json!({"type": "bold", "offset": d.dau, "length": d.dai})).collect()
    }

    /// `text_styles` của Zalo Bot.
    pub fn zalo_bot(&self) -> Value {
        self.doan.iter().map(|d| json!({"start": d.dau, "len": d.dai, "st": ma_zalo(d.kieu)})).collect()
    }

    /// `styles` của Zalo cá nhân: cùng bộ mã, nhưng nối bằng dấu phẩy.
    pub fn zalo_ca_nhan(&self) -> Value {
        self.doan.iter().map(|d| json!({"start": d.dau, "len": d.dai, "st": ma_zalo(d.kieu).join(",")})).collect()
    }

    pub fn co_kieu(&self) -> bool {
        !self.doan.is_empty()
    }
}

/// Đỏ, đậm, cỡ lớn. `f_18` là cỡ lớn nhất cả hai kênh Zalo cùng có.
fn ma_zalo(k: Kieu) -> &'static [&'static str] {
    match k {
        Kieu::TieuDe => &["c_db342e", "b", "f_18"],
        Kieu::So => &["c_db342e", "b"],
        Kieu::Dam => &["b"],
    }
}

/// Đọc từng dòng riêng: một dấu lẻ ở dòng này không làm lệch dòng khác.
pub fn doc(van_ban: &str) -> ChuKieu {
    let mut ra = ChuKieu::default();
    for (i, dong) in van_ban.split('\n').enumerate() {
        if i > 0 {
            ra.them("\n", None);
        }
        let dong = dong.trim_end();
        let gon = dong.trim_start();
        if gon.len() >= 3 && gon.bytes().all(|b| b == b'-') {
            ra.them(DUONG_KE, None);
            continue;
        }
        let sau_thang = gon.trim_start_matches('#');
        let cap = gon.len() - sau_thang.len();
        if let (1..=6, Some(tieu_de)) = (cap, sau_thang.strip_prefix(' ')) {
            ra.them_dong(tieu_de.trim_start(), Some(if cap == 1 { Kieu::TieuDe } else { Kieu::Dam }));
            continue;
        }
        let so = gon.bytes().take_while(u8::is_ascii_digit).count();
        if (1..=3).contains(&so) && gon[so..].starts_with(". ") {
            ra.them(&dong[..dong.len() - gon.len()], None);
            ra.them(&gon[..=so], Some(Kieu::So));
            ra.them_dong(&gon[so + 1..], None);
            continue;
        }
        ra.them_dong(dong, None);
    }
    ra
}

/// Đổi kiểu rồi tách tin dài như [`tach_tin`]. Đoạn kiểu nằm vắt qua chỗ cắt được chia cho cả hai phần.
pub fn tach(van_ban: &str, gioi_han: usize, so_phan: usize) -> Vec<ChuKieu> {
    let ca = doc(van_ban);
    let mut tu = 0;
    let mut ra = Vec::new();
    for phan in tach_tin(&ca.chu, gioi_han, so_phan) {
        // Phần cuối bị cắt mang thêm «…» không có trong bản gốc.
        let goc = if ca.chu[tu..].contains(&phan) { phan.as_str() } else { phan.trim_end_matches('…') };
        // Không dò lại được vị trí thì phần này đi không có kiểu chữ, còn hơn mất chữ.
        let Some(vi) = ca.chu[tu..].find(goc).map(|i| tu + i) else {
            ra.push(ChuKieu { dai: u16_len(&phan), doan: Vec::new(), chu: phan });
            continue;
        };
        tu = vi + goc.len();
        // Kênh tự cắt khoảng trắng đầu tin, làm lệch mọi vị trí phía sau: cắt trước ở đây.
        let dau = u16_len(&ca.chu[..vi + goc.len() - goc.trim_start().len()]);
        let het = dau + u16_len(goc.trim());
        let doan = ca.doan.iter().filter_map(|d| {
            let (a, b) = (d.dau.max(dau), (d.dau + d.dai).min(het));
            (a < b).then(|| Doan { dau: a - dau, dai: b - a, kieu: d.kieu })
        });
        let chu = phan.trim().to_string();
        ra.push(ChuKieu { dai: u16_len(&chu), doan: doan.collect(), chu });
    }
    ra
}
