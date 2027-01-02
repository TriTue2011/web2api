//! hoa-don — đọc hoá đơn điện tử XML của cơ quan thuế và đối chiếu với bảng danh mục. Chỉ tính toán, không gọi mạng, không lưu gì.
//!
//! Khác bản Python ở chỗ gây ra kết luận sai:
//! - Số trong XML và ô số của Excel do máy ghi, dấu chấm là thập phân: 1.234 kg không thành 1234 kg.
//! - Hai tên khác nhau ở phần có chữ số (A4 với A3, 500ml với 330ml) không bao giờ bị ghép là cùng mặt hàng.
//! - Danh mục ghi giá đã gồm thuế được nhận ra theo thuế suất của từng dòng trên chính hoá đơn, không theo danh sách mức thuế.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use roxmltree::Node;
use serde_json::{Map, Value, json};

use super::ooxml::{self, O, con};
use super::so_tien::So;
use super::{BoiCanh, BoxFuture, ModuleRust, sach};
use crate::quan_tri::thiet_bi::NguonThucThe;
use crate::quan_tri::tien_ich::bo_dau;
use crate::thoi_gian::{ghi_iso_utc_secs, unix_now_secs};

const DONG_TOI_DA: usize = 5000;
const XML_TOI_DA: usize = 5_000_000;
const CHU_TOI_DA: usize = 1_000_000;
const TIM_TIEU_DE: usize = 30;
const LIET_KE: usize = 200;
/// Hai tên giống nhau từ mức này (phần nghìn) thì đem ghép.
const GIONG: usize = 850;
/// Trần tổng số phép so chữ khi ghép tên gần giống.
const TRAN_SO_CHU: usize = 200_000_000;

struct HoaDon {
    id: String,
    tien_to: String,
}

pub(super) fn dung(bc: &BoiCanh<'_>) -> Result<Arc<dyn ModuleRust>, String> {
    Ok(Arc::new(HoaDon { id: bc.id.into(), tien_to: bc.tien_to.into() }))
}

#[derive(Default, Clone, Debug)]
struct Dong {
    ten: String,
    ma: String,
    dvt: String,
    sl: Option<So>,
    dg: Option<So>,
    ck: Option<So>,
    tt: Option<So>,
    thue: String,
    tinh_chat: String,
}

#[derive(Default)]
struct Ben {
    ten: String,
    mst: String,
}

#[derive(Default)]
struct To {
    tu_chu: bool,
    /// Tìm theo tên trong danh mục, không theo bảng.
    neo: bool,
    mau: String,
    ky_hieu: String,
    so: String,
    ngay: String,
    ma_cqt: String,
    tien_te: String,
    ban: Ben,
    mua: Ben,
    dong: Vec<Dong>,
    /// Thuế suất, tiền hàng, tiền thuế.
    muc_thue: Vec<(String, Option<So>, Option<So>)>,
    chua_thue: Option<So>,
    thue: Option<So>,
    chiet_khau: Option<So>,
    thanh_toan: Option<So>,
}

/// Chữ thường không dấu, mọi thứ không phải chữ số thành một khoảng trắng.
fn gap(s: &str) -> String {
    let s: String = s.chars().filter(|c| !('\u{300}'..='\u{36f}').contains(c)).collect();
    let s: String = bo_dau(&s).to_lowercase().chars().map(|c| if c.is_alphanumeric() || c == '%' { c } else { ' ' }).collect();
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn chu_con(n: Option<Node<'_, '_>>, ten: &'static str) -> String {
    n.and_then(|n| con(n, ten).next()).and_then(|e| e.text()).map(|t| sach(t, 500)).unwrap_or_default()
}

fn thue_suat(s: &str) -> Option<So> {
    let s = s.trim().strip_suffix('%')?;
    So::nguoi(s).map(|v| v.nhan(So::trieu(10_000)))
}

fn doc_hoa_don_xml(chu: &str) -> Result<To, String> {
    let d = ooxml::doc_xml(chu.trim_start_matches('\u{feff}').trim_start())?;
    let tim = |ten: &'static str| d.descendants().filter(move |n| n.is_element() && n.tag_name().name() == ten);
    let dsach: Vec<Node<'_, '_>> = tim("DSHHDVu").collect();
    let hang: Vec<Node<'_, '_>> = match dsach.as_slice() {
        [mot] => con(*mot, "HHDVu").collect(),
        [] => Vec::new(),
        n => return Err(format!("Tệp chứa {} hoá đơn. Hãy gửi từng hoá đơn một.", n.len())),
    };
    if hang.is_empty() {
        return Err("Tệp XML này không có danh sách hàng hoá (DSHHDVu), có thể không phải hoá đơn điện tử.".into());
    }
    if hang.len() > DONG_TOI_DA {
        return Err(format!("Hoá đơn có hơn {DONG_TOI_DA} dòng."));
    }
    let so = |n: Option<Node<'_, '_>>, ten| So::may(&chu_con(n, ten));
    let dong = hang.into_iter().map(|h| {
        let h = Some(h);
        Dong {
            ten: chu_con(h, "THHDVu"), ma: chu_con(h, "MHHDVu"), dvt: chu_con(h, "DVTinh"), sl: so(h, "SLuong"), dg: so(h, "DGia"),
            ck: so(h, "STCKhau"), tt: so(h, "ThTien"), thue: chu_con(h, "TSuat"), tinh_chat: chu_con(h, "TChat"),
        }
    });
    let (chung, toan) = (tim("TTChung").next(), tim("TToan").next());
    let ben = |ten| {
        let n = tim(ten).next();
        Ben { ten: chu_con(n, "Ten"), mst: chu_con(n, "MST") }
    };
    let muc = toan.into_iter().flat_map(|t| con(t, "THTTLTSuat")).flat_map(|t| con(t, "LTSuat")).map(Some);
    Ok(To {
        mau: chu_con(chung, "KHMSHDon"),
        ky_hieu: chu_con(chung, "KHHDon"),
        so: chu_con(chung, "SHDon"),
        ngay: chu_con(chung, "NLap"),
        tien_te: chu_con(chung, "DVTTe"),
        ma_cqt: tim("MCCQT").next().and_then(|n| n.text()).map(|t| sach(t, 100)).unwrap_or_default(),
        ban: ben("NBan"),
        mua: ben("NMua"),
        dong: dong.collect(),
        muc_thue: muc.map(|m| (chu_con(m, "TSuat"), so(m, "ThTien"), so(m, "TThue"))).collect(),
        chua_thue: so(toan, "TgTCThue"),
        thue: so(toan, "TgTThue"),
        chiet_khau: so(toan, "TTCKTMai"),
        thanh_toan: so(toan, "TgTTTBSo"),
        ..To::default()
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Cot {
    Ten,
    Ma,
    Dvt,
    Sl,
    Dg,
    Tt,
    Thue,
}

/// Tiêu đề cột thành loại cột. Đây là từ vựng của mẫu bảng kê, không phải cách hiểu câu người dùng nói.
fn loai_cot(tieu_de: &str) -> Option<Cot> {
    let t = gap(tieu_de);
    let co = |ds: &[&str]| ds.iter().any(|d| t.contains(d));
    let la = |ds: &[&str]| ds.contains(&t.as_str());
    if t.is_empty() || la(&["stt", "tt"]) {
        None
    } else if co(&["thanh tien", "thanh toan"]) || t.starts_with("gia tri") {
        Some(Cot::Tt)
    } else if co(&["don gia"]) || la(&["gia", "gia ban", "gia nhap"]) {
        Some(Cot::Dg)
    } else if co(&["so luong"]) || la(&["sl", "kl", "khoi luong"]) {
        Some(Cot::Sl)
    } else if co(&["don vi"]) || la(&["dvt"]) {
        Some(Cot::Dvt)
    } else if co(&["thue suat"]) || la(&["% thue", "vat", "thue %"]) {
        Some(Cot::Thue)
    } else if t == "ma" || t.starts_with("ma ") {
        Some(Cot::Ma)
    } else if t.split(' ').any(|x| x == "ten") || co(&["hang hoa", "mat hang", "dien giai", "san pham", "vat tu", "dich vu"]) {
        Some(Cot::Ten)
    } else {
        None
    }
}

fn dong_tieu_de(h: &[O]) -> Option<HashMap<Cot, usize>> {
    let mut ra = HashMap::new();
    for (i, o) in h.iter().enumerate() {
        if let O::Chu(c) = o
            && let Some(k) = loai_cot(c)
        {
            ra.entry(k).or_insert(i);
        }
    }
    let so = [Cot::Sl, Cot::Dg, Cot::Tt].iter().filter(|k| ra.contains_key(k)).count();
    (ra.contains_key(&Cot::Ten) && so >= 2).then_some(ra)
}

/// Các dòng hàng của bảng đầu tiên có tiêu đề nhận ra được.
fn dong_cua_bang(hang: &[Vec<O>]) -> Vec<Dong> {
    let Some((i, cot)) = hang.iter().enumerate().take(TIM_TIEU_DE).find_map(|(i, h)| Some((i, dong_tieu_de(h)?))) else { return Vec::new() };
    let mot = |h: &Vec<O>| {
        let o = |k: Cot| cot.get(&k).and_then(|i| h.get(*i)).unwrap_or(&O::Trong);
        let chu = |k| match o(k) {
            O::Chu(c) | O::So(c) => sach(c, 500),
            O::Trong => String::new(),
        };
        let so = |k| match o(k) {
            O::So(c) => So::may(c),
            O::Chu(c) => So::nguoi(c),
            O::Trong => None,
        };
        let d = Dong { ten: chu(Cot::Ten), ma: chu(Cot::Ma), dvt: chu(Cot::Dvt), sl: so(Cot::Sl), dg: so(Cot::Dg), tt: so(Cot::Tt), thue: chu(Cot::Thue), ..Dong::default() };
        let g = gap(&d.ten);
        // Dòng cộng không có đơn giá và mang nhãn tổng đầy đủ; «Công tắc», «Tổng đài» là hàng thật.
        let nhan_tong = ["cong", "tong", "tong cong", "cong tien hang", "tong tien", "tong thanh toan", "tong cong tien thanh toan", "tong gia tri", "tong so tien",
            "tong tien thanh toan", "tong cong tien", "tong cong tien hang", "tong tien hang", "cong tien hang chua thue"].contains(&g.as_str());
        let dong_cong = d.dg.is_none() && nhan_tong;
        let co_so = d.sl.is_some() || d.dg.is_some() || d.tt.is_some();
        (d.ten.chars().any(char::is_alphabetic) && co_so && !dong_cong).then_some(d)
    };
    hang[i + 1..].iter().filter_map(mot).collect()
}

/// Bảng dán dạng chữ: Markdown (`| a | b |`), chép từ Excel (ngăn bằng Tab), hoặc CSV ngăn bằng chấm phẩy.
pub(super) fn hang_tu_chu(chu: &str) -> Vec<Vec<O>> {
    let tach = |d: &str| -> Vec<O> {
        let t = d.trim();
        let o: Vec<&str> = if t.len() > 1 && t.starts_with('|') && t.ends_with('|') {
            t[1..t.len() - 1].split('|').collect()
        } else if d.contains('\t') {
            d.split('\t').collect()
        } else {
            d.split(';').collect()
        };
        o.into_iter().map(|c| c.trim().trim_matches(['*', '"'])).map(|c| if c.is_empty() { O::Trong } else { O::Chu(c.to_string()) }).collect()
    };
    chu.lines().map(tach).filter(|h| h.len() > 1).collect()
}

/// Từ gốc kèm phần đã gập của nó và chỉ số của từ gốc, để hai từ giống nhau ở hai chỗ vẫn là hai từ.
fn cac_tu(chu: &str) -> Vec<(String, String, usize)> {
    let sach = chu.replace(['|', '*'], " ").replace("<u>", "").replace("</u>", "");
    sach.split_whitespace().enumerate().flat_map(|(vt, g)| gap(g).split(' ').filter(|c| !c.is_empty()).map(|c| (g.to_string(), c.to_string(), vt)).collect::<Vec<_>>()).collect()
}

fn vi_tri(tu: &[(String, String, usize)], nhan: &str) -> Option<usize> {
    let n: Vec<&str> = nhan.split(' ').collect();
    (0..(tu.len() + 1).saturating_sub(n.len())).find(|i| n.iter().zip(&tu[*i..]).all(|(a, (_, b, _))| a == b)).map(|i| i + n.len())
}

fn so_sau(tu: &[(String, String, usize)], nhan: &str) -> Option<So> {
    let i = vi_tri(tu, nhan)?;
    tu[i..].iter().take(12).find_map(|(g, _, _)| So::nguoi(g.trim_matches([':', ';'])))
}

/// Tìm từng tên hàng của danh mục trong chữ hoá đơn rồi đọc đơn vị và ba số đi sau. Bản in PDF hay dính cột nên không dựa vào bảng.
fn neo_theo_ten(tu: &[(String, String, usize)], ten: &[&str]) -> Vec<Dong> {
    let mut ra = Vec::new();
    let mut vi_tri_tu: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, (_, c, _)) in tu.iter().enumerate() {
        vi_tri_tu.entry(c).or_default().push(i);
    }
    for t in ten {
        let g = gap(t);
        let mau: Vec<&str> = g.split(' ').filter(|m| !m.is_empty()).collect();
        let Some(dau) = mau.first() else { continue };
        let khop = |i: &usize| tu.len() >= i + mau.len() && mau.iter().zip(&tu[*i..]).all(|(a, (_, b, _))| a == b);
        for i in vi_tri_tu.get(dau).into_iter().flatten().filter(|i| khop(i)) {
            let mut d = Dong { ten: (*t).to_string(), ..Dong::default() };
            let mut so = Vec::new();
            // Chỉ bỏ các phần tách ra từ cùng một từ gốc; hai số giống nhau ở hai chỗ là hai số.
            let mut truoc: Option<usize> = None;
            for (goc, _, vt) in tu[i + mau.len()..].iter().take(12) {
                if truoc == Some(*vt) {
                    continue;
                }
                truoc = Some(*vt);
                match So::nguoi(goc) {
                    Some(v) => so.push(v),
                    None if so.is_empty() && d.dvt.is_empty() => d.dvt.clone_from(goc),
                    None if so.is_empty() => {}
                    None => break,
                }
                if so.len() == 3 {
                    break;
                }
            }
            if let [sl, dg, tt] = so[..] {
                (d.sl, d.dg, d.tt) = (Some(sl), Some(dg), Some(tt));
                ra.push(d);
                break;
            }
        }
    }
    ra
}

fn doc_hoa_don_chu(chu: &str, ten: &[&str]) -> Result<To, String> {
    let tu = cac_tu(chu);
    let mut dong = dong_cua_bang(&hang_tu_chu(chu));
    let neo = dong.is_empty();
    if neo {
        dong = neo_theo_ten(&tu, ten);
    }
    if dong.is_empty() {
        return Err("Không tìm thấy bảng hàng hoá (tên hàng, số lượng, đơn giá, thành tiền). Tệp XML gốc của hoá đơn đọc chắc hơn.".into());
    }
    dong.truncate(DONG_TOI_DA);
    let ky = |g: &(String, String, usize)| {
        let s = g.0.trim_matches(|c: char| !c.is_ascii_alphanumeric());
        ((6..=8).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit() || b.is_ascii_uppercase()) && s.bytes().any(|b| b.is_ascii_digit())).then(|| s.to_string())
    };
    Ok(To {
        tu_chu: true,
        neo,
        ky_hieu: vi_tri(&tu, "ky hieu").and_then(|i| tu[i..].iter().take(4).find_map(ky)).unwrap_or_default(),
        dong,
        chua_thue: so_sau(&tu, "cong tien hang"),
        thue: so_sau(&tu, "tien thue gtgt"),
        thanh_toan: so_sau(&tu, "tong cong tien thanh toan"),
        ..To::default()
    })
}

impl To {
    /// Chênh dưới mức này là làm tròn. Hoá đơn ngoại tệ ghi tới hàng phần trăm nên không dùng mức 1 đồng.
    fn lam_tron(&self) -> So {
        if matches!(self.tien_te.as_str(), "" | "VND") { So::nguyen(1) } else { So::trieu(10_000) }
    }

    /// Thuế suất ghi ở chính dòng đó.
    fn suat(&self, d: &Dong) -> Option<So> {
        thue_suat(&d.thue).filter(|s| *s >= So::default())
    }

    /// Tự kiểm các phép tính in trên hoá đơn.
    fn kiem(&self) -> Vec<String> {
        let nho = self.lam_tron();
        let mut loi = Vec::new();
        for d in &self.dong {
            let (Some(sl), Some(dg), Some(tt)) = (d.sl, d.dg, d.tt) else { continue };
            // Hàng khuyến mại ghi thành tiền 0 vẫn có số lượng và đơn giá.
            if d.tinh_chat == "4" || (d.tinh_chat == "2" && tt == So::default()) {
                continue;
            }
            let ck = d.ck.unwrap_or_default();
            let tinh = sl.nhan(dg).tru(ck);
            if tinh.tru(tt).lon() > nho.cong(sl.lon().nhan(dg.nua_so_cuoi())) {
                let bot = if ck == So::default() { String::new() } else { format!(" − {}", ck.dep()) };
                loi.push(format!("«{}»: {} × {}{bot} = {}, hoá đơn ghi {}", d.ten, sl.dep(), dg.dep(), tinh.dep(), tt.dep()));
            }
        }
        let cong = |ds: &mut dyn Iterator<Item = So>| ds.fold(So::default(), So::cong);
        let ck = self.chiet_khau.unwrap_or_default();
        let mut con_tru = None;
        if let Some(chua) = self.chua_thue
            && !self.neo
        {
            let hang = cong(&mut self.dong.iter().filter(|d| !matches!(d.tinh_chat.as_str(), "3" | "4")).filter_map(|d| d.tt));
            let giam = cong(&mut self.dong.iter().filter(|d| d.tinh_chat == "3").filter_map(|d| d.tt).map(So::lon));
            let ck_dong = cong(&mut self.dong.iter().filter(|d| !matches!(d.tinh_chat.as_str(), "3" | "4")).filter_map(|d| d.ck));
            let gan = |t: So| t.tru(chua).lon() <= nho;
            // Thành tiền từng dòng đã trừ chiết khấu riêng của dòng.
            let con = if ck > ck_dong { ck.tru(ck_dong) } else { So::default() };
            if (giam > So::default() && gan(hang.tru(giam))) || gan(hang.tru(con)) {
                con_tru = Some(So::default());
            } else if gan(hang) {
                con_tru = Some(if ck == So::default() { giam } else { con });
            } else {
                loi.push(format!("Các dòng hàng cộng lại {}, hoá đơn ghi tổng chưa thuế {}", hang.dep(), chua.dep()));
            }
        }
        // Có phần mềm làm tròn thuế ở từng dòng rồi mới cộng.
        let nho_thue = nho.nhan(So::nguyen(i64::try_from(self.dong.len()).unwrap_or(1).max(2)).nhan(So::trieu(500_000)));
        for (ten, tien, thue) in &self.muc_thue {
            let (Some(s), Some(tien), Some(thue)) = (thue_suat(ten), tien, thue) else { continue };
            if tien.nhan(s).tru(*thue).lon() > nho_thue {
                loi.push(format!("Thuế {ten} của {} là {}, hoá đơn ghi {}", tien.dep(), tien.nhan(s).dep(), thue.dep()));
            }
        }
        if let (Some(c), Some(t), Some(tt)) = (self.chua_thue, self.thue, self.thanh_toan) {
            let tong = c.cong(t);
            let tru = con_tru.unwrap_or_default();
            let can = tong.tru(tru);
            // Không suy khoản đã trừ từ những dòng chỉ tìm được theo tên.
            if can.tru(tt).lon() > nho && (con_tru.is_some() || tong.tru(ck).tru(tt).lon() > nho) {
                let bot = if tru == So::default() { String::new() } else { format!(" trừ chiết khấu {}", tru.dep()) };
                loi.push(format!("Chưa thuế {} cộng thuế {}{bot} là {}, hoá đơn ghi thanh toán {}", c.dep(), t.dep(), can.dep(), tt.dep()));
            }
        }
        loi
    }

    fn json(&self) -> Value {
        let so = |s: Option<So>| s.map(So::chu);
        let ben = |b: &Ben| json!({"ten": b.ten, "mst": b.mst});
        let dong: Vec<Value> = self.dong.iter().map(|d| {
            json!({"ten": d.ten, "ma": d.ma, "don_vi": d.dvt, "so_luong": so(d.sl), "don_gia": so(d.dg), "chiet_khau": so(d.ck),
                "thanh_tien": so(d.tt), "thue_suat": d.thue, "tinh_chat": d.tinh_chat})
        }).collect();
        json!({"nguon": if self.tu_chu { "ban_in" } else { "xml" }, "mau": self.mau, "ky_hieu": self.ky_hieu, "so": self.so, "ngay": self.ngay,
            "tien_te": self.tien_te, "ma_co_quan_thue": self.ma_cqt, "ben_ban": ben(&self.ban), "ben_mua": ben(&self.mua), "dong": dong,
            "tong": {"chua_thue": so(self.chua_thue), "thue": so(self.thue), "chiet_khau": so(self.chiet_khau), "thanh_toan": so(self.thanh_toan)}})
    }
}

/// Các từ có chữ số trong tên: quy cách, cỡ, đời máy. Khác nhau ở đây là khác mặt hàng.
fn quy_cach(g: &str) -> Vec<&str> {
    let mut v: Vec<&str> = g.split(' ').filter(|t| t.bytes().any(|b| b.is_ascii_digit())).collect();
    v.sort_unstable();
    v
}

/// Độ giống của hai dãy chữ, phần nghìn: hai lần dãy con chung dài nhất chia tổng độ dài.
fn do_giong(a: &[char], b: &[char]) -> usize {
    let mut truoc = vec![0_usize; b.len() + 1];
    let mut nay = truoc.clone();
    for x in a {
        for (j, y) in b.iter().enumerate() {
            nay[j + 1] = if x == y { truoc[j] + 1 } else { nay[j].max(truoc[j + 1]) };
        }
        std::mem::swap(&mut truoc, &mut nay);
    }
    (2000 * truoc[b.len()]).checked_div(a.len() + b.len()).unwrap_or(0)
}

struct Ghep {
    cap: Vec<(usize, usize)>,
    chi_hd: Vec<usize>,
    chi_dm: Vec<usize>,
    /// Hết hạn mức tính nên có thể còn cặp gần giống chưa xét.
    bo_do: bool,
}

/// Ghép dòng hoá đơn với dòng danh mục: theo mã, rồi tên trùng, rồi tên gần giống (cặp giống nhất trước).
fn ghep(hd: &[Dong], dm: &[Dong]) -> Ghep {
    let (ten_a, ten_b): (Vec<String>, Vec<String>) = (hd.iter().map(|d| gap(&d.ten)).collect(), dm.iter().map(|d| gap(&d.ten)).collect());
    let mut ban_a: Vec<Option<usize>> = vec![None; hd.len()];
    let mut con_b = vec![true; dm.len()];
    let khoa = |ma: bool, i: usize, ben_hd: bool| -> String {
        let (d, t) = if ben_hd { (&hd[i], &ten_a[i]) } else { (&dm[i], &ten_b[i]) };
        if ma { gap(&d.ma) } else { t.clone() }
    };
    for ma in [true, false] {
        let mut muc: HashMap<String, Vec<usize>> = HashMap::new();
        for j in (0..dm.len()).filter(|j| con_b[*j]) {
            muc.entry(khoa(ma, j, false)).or_default().push(j);
        }
        muc.remove("");
        for i in 0..hd.len() {
            if ban_a[i].is_some() {
                continue;
            }
            let Some(ds) = muc.get_mut(&khoa(ma, i, true)) else { continue };
            // Cùng một mặt hàng nằm ở nhiều dòng thì lấy dòng có số liệu gần nhất.
            let khac = |j: usize| [(hd[i].sl, dm[j].sl), (hd[i].dg, dm[j].dg), (hd[i].tt, dm[j].tt)].iter().filter(|(a, b)| a != b).count();
            let Some(vt) = (0..ds.len()).min_by_key(|v| khac(ds[*v])) else { continue };
            let j = ds.remove(vt);
            con_b[j] = false;
            ban_a[i] = Some(j);
        }
    }
    let chu = |t: &str| t.chars().take(200).collect::<Vec<char>>();
    let phan_b: Vec<(usize, Vec<char>, Vec<&str>)> = (0..dm.len()).filter(|j| con_b[*j]).map(|j| (j, chu(&ten_b[j]), quy_cach(&ten_b[j]))).collect();
    let (mut diem, mut da_tinh, mut bo_do) = (Vec::new(), 0, false);
    'ngoai: for i in (0..hd.len()).filter(|i| ban_a[*i].is_none()) {
        let (a, qa) = (chu(&ten_a[i]), quy_cach(&ten_a[i]));
        for (j, b, qb) in &phan_b {
            if 2000 * a.len().min(b.len()) < GIONG * (a.len() + b.len()) || qa != *qb {
                continue;
            }
            da_tinh += a.len() * b.len();
            if da_tinh > TRAN_SO_CHU {
                bo_do = true;
                break 'ngoai;
            }
            let g = do_giong(&a, b);
            if g >= GIONG {
                diem.push((std::cmp::Reverse(g), i, *j));
            }
        }
    }
    diem.sort_unstable();
    for (_, i, j) in diem {
        if ban_a[i].is_none() && con_b[j] {
            (ban_a[i], con_b[j]) = (Some(j), false);
        }
    }
    Ghep {
        cap: ban_a.iter().enumerate().filter_map(|(i, j)| Some((i, (*j)?))).collect(),
        chi_hd: (0..hd.len()).filter(|i| ban_a[*i].is_none()).collect(),
        chi_dm: (0..dm.len()).filter(|j| con_b[*j]).collect(),
        bo_do,
    }
}

/// Chữ từ tệp ngoài đặt vào ô bảng Markdown.
fn o_bang(s: &str) -> String {
    sach(s, 200).replace('|', "/")
}

fn doi_chieu(hd: &To, dm: &[Dong]) -> Value {
    let g = ghep(&hd.dong, dm);
    let nho = hd.lam_tron();
    let gan = |a: So, b: So| a.tru(b).lon() <= nho;
    let suat_chung = match (hd.thue, hd.chua_thue) {
        // Suất tính từ tổng, làm tròn về phần nghìn: 84.000 / 1.050.000 thành 8%.
        (Some(t), Some(c)) if c > So::default() => (1..=300).map(|n| So::trieu(n * 1000)).find(|s| c.nhan(*s).tru(t).lon() <= nho.nhan(So::nguyen(2))),
        _ => None,
    };
    let gom = |d: &Dong, gia: So| {
        let s = hd.suat(d).or(if d.thue.is_empty() { suat_chung } else { None })?;
        Some(gia.cong(gia.nhan(s)))
    };
    let co_gia: Vec<(&Dong, So, So)> = g.cap.iter().filter_map(|(i, j)| Some((&hd.dong[*i], hd.dong[*i].dg?, dm[*j].dg?))).collect();
    // Dòng thuế suất 0% giá gồm thuế bằng giá chưa thuế; cần ít nhất một dòng thuế dương chứng minh danh mục gồm thuế.
    let chung_minh = co_gia.iter().any(|(_, a, b)| !gan(*a, *b));
    let gom_thue = chung_minh && co_gia.iter().all(|(d, a, b)| gom(d, *a).is_some_and(|x| gan(x, *b)));

    let mut lech: Vec<[String; 4]> = Vec::new();
    let mut so_hang_lech = 0;
    for (i, j) in &g.cap {
        let (a, b) = (&hd.dong[*i], &dm[*j]);
        let truoc = lech.len();
        let mut them = |truong: &str, x: String, y: String| lech.push([o_bang(&a.ten), truong.into(), x, y]);
        if let (Some(x), Some(y)) = (a.sl, b.sl)
            && x != y
        {
            them("số lượng", x.dep(), y.dep());
        }
        for (truong, x, y, rong) in [("đơn giá", a.dg, b.dg, So::nguyen(1)), ("thành tiền", a.tt, b.tt, a.sl.unwrap_or(So::nguyen(1)).lon().cong(So::nguyen(1)))] {
            let (Some(x), Some(y)) = (x, y) else { continue };
            // Giá gồm thuế làm tròn tới đồng, nhân số lượng lên thì chênh theo.
            let khop = if gom_thue { gom(a, x).is_some_and(|x| x.tru(y).lon() <= nho.nhan(rong)) } else { gan(x, y) };
            if !khop {
                them(truong, x.dep(), y.dep());
            }
        }
        if !a.dvt.is_empty() && !b.dvt.is_empty() && gap(&a.dvt) != gap(&b.dvt) {
            them("đơn vị", o_bang(&a.dvt), o_bang(&b.dvt));
        }
        if gap(&a.ten) != gap(&b.ten) {
            them("tên (ghép gần đúng)", o_bang(&a.ten), o_bang(&b.ten));
        }
        so_hang_lech += usize::from(lech.len() > truoc);
    }
    let sai = hd.kiem();
    // Tìm theo tên danh mục thì hàng chỉ có trên hoá đơn không lộ ra, nên không kết luận toàn bộ hoá đơn khớp.
    let khop = sai.is_empty() && lech.is_empty() && g.chi_hd.is_empty() && g.chi_dm.is_empty() && !g.bo_do && !hd.neo;
    let khop_phan_tim_duoc = hd.neo && sai.is_empty() && lech.is_empty() && g.chi_dm.is_empty() && !g.bo_do;

    let so = [hd.ky_hieu.as_str(), hd.so.as_str()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("-");
    let mut ra = vec![format!("# Đối chiếu hoá đơn {}", if so.is_empty() { "với danh mục".into() } else { format!("{so} với danh mục") })];
    if hd.tu_chu {
        ra.push("⚠️ Đọc từ chữ trích ở bản in, kém chắc hơn tệp XML gốc.".into());
    }
    if hd.neo {
        ra.push("Bảng trong bản in bị lệch cột nên phải tìm theo từng tên hàng của danh mục; hàng chỉ có trên hoá đơn thì không liệt kê được, hãy xem tổng tiền.".into());
    }
    if !hd.ban.ten.is_empty() {
        ra.push(format!("Người bán: {} (MST {}), ngày lập {}.", hd.ban.ten, hd.ban.mst, hd.ngay));
    }
    let hien = |s: Option<So>| s.map_or("—".into(), So::dep);
    let cong_dm = dm.iter().filter_map(|d| d.tt).fold(So::default(), So::cong);
    ra.push(format!("Tiền hàng {}, thuế {}, thanh toán {}; danh mục cộng {}.", hien(hd.chua_thue), hien(hd.thue), hien(hd.thanh_toan), cong_dm.dep()));
    ra.push(format!("Hoá đơn {} dòng, danh mục {} dòng, ghép được {} cặp, {so_hang_lech} mặt hàng có lệch.", hd.dong.len(), dm.len(), g.cap.len()));
    let mut muc = |ten: &str, ds: Vec<String>| {
        if !ds.is_empty() {
            let thua = ds.len().saturating_sub(LIET_KE);
            let mut d = ds.into_iter().take(LIET_KE).map(|x| format!("- {x}")).collect::<Vec<_>>();
            if thua > 0 {
                d.push(format!("- … và {thua} mục nữa"));
            }
            ra.push(format!("## {ten}\n{}", d.join("\n")));
        }
    };
    muc("Phép tính sai trên hoá đơn", sai.clone());
    muc("Chỉ có trên hoá đơn", g.chi_hd.iter().map(|i| hd.dong[*i].ten.clone()).collect());
    muc("Chỉ có trong danh mục", g.chi_dm.iter().map(|j| dm[*j].ten.clone()).collect());
    if gom_thue {
        ra.push("Đơn giá trong danh mục là giá đã gồm thuế, hoá đơn ghi giá chưa thuế; đã quy đổi trước khi so.".into());
    }
    if !lech.is_empty() {
        let mut b = "| Mặt hàng | Trường | Hoá đơn | Danh mục |\n|---|---|---|---|".to_string();
        for d in lech.iter().take(LIET_KE) {
            b += &format!("\n| {} |", d.join(" | "));
        }
        if lech.len() > LIET_KE {
            b += &format!("\n\n… và {} chỗ lệch nữa.", lech.len() - LIET_KE);
        }
        ra.push(b);
    }
    if g.bo_do {
        ra.push("⚠️ Quá nhiều tên na ná nhau nên chưa so hết; các mục «chỉ có một bên» có thể vẫn khớp nhau.".into());
    }
    if khop {
        ra.push("✅ Hoá đơn khớp danh mục, phép tính đúng.".into());
    } else if khop_phan_tim_duoc {
        ra.push("Các dòng tìm được theo tên danh mục thì khớp và phép tính đúng; chưa kết luận được toàn bộ hoá đơn vì hàng chỉ có trên hoá đơn không liệt kê được.".into());
    }
    json!({"ok": true, "khop": khop, "so_cap": g.cap.len(), "so_mat_hang_lech": so_hang_lech, "chi_co_tren_hoa_don": g.chi_hd.len(),
        "chi_co_trong_danh_muc": g.chi_dm.len(), "phep_tinh_sai": sai.len(), "bao_cao": ra.join("\n\n"), "nguon_ngoai": true})
}

/// Các dòng danh mục và tên sheet đã đọc (rỗng khi dán bảng).
fn doc_danh_muc(ts: &Map<String, Value>) -> Result<(Vec<Dong>, String), String> {
    let chu = |k: &str| ts.get(k).and_then(Value::as_str).filter(|s| !s.trim().is_empty());
    let (dong, sheet) = if let Some(b) = chu("xlsx_base64") {
        let gon: String = b.rsplit("base64,").next().unwrap_or(b).split_whitespace().collect();
        let tho = STANDARD.decode(gon).map_err(|_| "Tệp danh mục không phải base64 hợp lệ.")?;
        ooxml::doc_xlsx(&tho)?.iter().map(|s| (dong_cua_bang(&s.hang), s.ten.clone())).find(|d| !d.0.is_empty()).unwrap_or_default()
    } else if let Some(c) = chu("danh_muc") {
        (dong_cua_bang(&hang_tu_chu(c)), String::new())
    } else {
        return Err("Cần bảng danh mục: dán bảng chép từ Excel, hoặc tệp .xlsx.".into());
    };
    match dong.len() {
        0 => Err("Không thấy dòng tiêu đề có tên hàng và ít nhất hai cột trong số lượng, đơn giá, thành tiền.".into()),
        n if n > DONG_TOI_DA => Err(format!("Danh mục có hơn {DONG_TOI_DA} dòng.")),
        _ => Ok((dong, sheet)),
    }
}

fn chay(viec: &str, ts: &Map<String, Value>) -> Result<Value, String> {
    let chu = |k: &str| ts.get(k).and_then(Value::as_str).filter(|s| !s.trim().is_empty());
    let (dm, sheet) = if viec == "doi_chieu_hoa_don" { doc_danh_muc(ts)? } else { Default::default() };
    let hd = match (chu("xml"), chu("van_ban_pdf")) {
        (Some(x), _) => doc_hoa_don_xml(x)?,
        (None, Some(v)) => doc_hoa_don_chu(v, &dm.iter().map(|d| d.ten.as_str()).collect::<Vec<_>>())?,
        _ => return Err("Cần nội dung hoá đơn: tệp XML gốc, hoặc chữ trích từ bản PDF.".into()),
    };
    match viec {
        "doc_hoa_don" => Ok(json!({"ok": true, "hoa_don": hd.json(), "phep_tinh_sai": hd.kiem(), "nguon_ngoai": true,
            "ghi_chu": "Chưa kiểm chữ ký số; tra hoá đơn thật giả ở trang của Tổng cục Thuế."})),
        "doi_chieu_hoa_don" => {
            let mut ra = doi_chieu(&hd, &dm);
            if !sheet.is_empty() {
                ra["sheet"] = json!(sheet);
            }
            Ok(ra)
        }
        _ => Err("Không có hành động này.".into()),
    }
}

impl ModuleRust for HoaDon {
    fn kiem(&self) -> BoxFuture<'_, Result<Map<String, Value>, String>> {
        Box::pin(async { Ok(Map::new()) })
    }

    fn suc_khoe(&self) -> BoxFuture<'_, Value> {
        Box::pin(async { json!({"ok": true}) })
    }

    fn thiet_bi(self: Arc<Self>) -> Option<Arc<dyn NguonThucThe>> {
        Some(self)
    }
}

impl NguonThucThe for HoaDon {
    fn id(&self) -> &str {
        &self.id
    }

    fn tien_to(&self) -> &str {
        &self.tien_to
    }

    fn thuc_the(&self) -> BoxFuture<'_, Result<Vec<Value>, String>> {
        // Hoá đơn có tên, mã số thuế của người mua nên không vào nhật ký.
        let chu = |mo_ta: &str, dai: usize| json!({"type": "string", "maxLength": dai, "bi_mat": true, "description": mo_ta});
        let xml = chu("Nội dung tệp XML gốc của hoá đơn điện tử", XML_TOI_DA);
        let pdf = chu("Chữ trích từ bản in PDF, dùng khi không có XML", CHU_TOI_DA);
        let hd = |ten: &str, mo_ta: &str, thuoc: Value| json!({"hanh_dong": ten, "mo_ta": mo_ta, "tham_so": {"type": "object", "additionalProperties": false, "properties": thuoc}});
        let ds = vec![json!({"id": format!("{}.cong_cu", self.tien_to), "ten": "Đọc và đối chiếu hoá đơn điện tử", "loai": "cong_cu", "rui_ro_mac_dinh": "doc",
            "tinh_nang": [
                hd("doc_hoa_don", "Đọc hoá đơn điện tử: từng dòng hàng, tổng tiền, và tự kiểm phép tính", json!({"xml": xml, "van_ban_pdf": pdf})),
                hd("doi_chieu_hoa_don", "So hoá đơn với bảng danh mục: dòng khớp, dòng lệch, hàng chỉ có một bên", json!({"xml": xml, "van_ban_pdf": pdf,
                    "danh_muc": chu("Bảng danh mục dán từ Excel hoặc dạng Markdown, có dòng tiêu đề", CHU_TOI_DA),
                    "xlsx_base64": chu("Tệp danh mục .xlsx mã base64", ooxml::TRAN_TEP / 3 * 4 + 100)})),
            ]})];
        Box::pin(async move { Ok(ds) })
    }

    fn trang_thai(&self, ids: Vec<String>) -> BoxFuture<'_, Result<BTreeMap<String, Value>, String>> {
        let co = format!("{}.cong_cu", self.tien_to);
        Box::pin(async move {
            Ok(ids.into_iter().filter(|i| *i == co).map(|i| (i, json!({"gia_tri": "san_sang", "don_vi": null, "luc": ghi_iso_utc_secs(unix_now_secs()), "hop_le": true}))).collect())
        })
    }

    fn thuc_hien(&self, _: String, viec: String, ts: Map<String, Value>) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move {
            let kq = tokio::task::spawn_blocking(move || chay(&viec, &ts)).await.map_err(|_| "Không đọc được tệp này.")?;
            Ok(kq.unwrap_or_else(|e| json!({"ok": false, "loi": e})))
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::super::ooxml::tests::xlsx;
    use super::*;

    fn dong_xml(ten: &str, ma: &str, sl: &str, dg: &str, tt: &str, thue: &str) -> String {
        format!("<HHDVu><TChat>1</TChat><THHDVu>{ten}</THHDVu><MHHDVu>{ma}</MHHDVu><DVTinh>Ram</DVTinh><SLuong>{sl}</SLuong><DGia>{dg}</DGia><ThTien>{tt}</ThTien><TSuat>{thue}</TSuat></HHDVu>")
    }

    fn xml(dong: &str, chua: &str, thue: &str, tong: &str) -> String {
        format!("\u{feff}<?xml version=\"1.0\" encoding=\"UTF-8\"?><HDon><DLHDon><TTChung><KHMSHDon>1</KHMSHDon><KHHDon>C26TAA</KHHDon><SHDon>123</SHDon><NLap>2026-10-01</NLap><DVTTe>VND</DVTTe></TTChung>\
            <NDHDon><NBan><Ten>Công ty Ví Dụ</Ten><MST>0100000000</MST></NBan><NMua><Ten>Người Mua</Ten></NMua><DSHHDVu>{dong}</DSHHDVu>\
            <TToan><TgTCThue>{chua}</TgTCThue><TgTThue>{thue}</TgTThue><TgTTTBSo>{tong}</TgTTTBSo></TToan></NDHDon></DLHDon></HDon>")
    }

    fn mau() -> String {
        xml(&(dong_xml("Giấy in A4", "G4", "10", "80000", "800000", "8%") + &dong_xml("Bút bi xanh", "", "5", "50000", "250000", "8%")), "1050000", "84000", "1134000")
    }

    fn goi(viec: &str, ts: Value) -> Result<Value, String> {
        chay(viec, ts.as_object().expect("đối tượng"))
    }

    fn so(xml: &str, dm: &str) -> Value {
        goi("doi_chieu_hoa_don", json!({"xml": xml, "danh_muc": dm})).expect("đối chiếu")
    }

    const DM: &str = "STT\tMã hàng\tTên hàng hoá\tĐVT\tSố lượng\tĐơn giá\tThành tiền\n1\tG4\tGiấy in A4\tram\t10\t80.000\t800.000\n2\t\tBút bi xanh\tRam\t5\t50.000\t250.000\nTổng cộng\t\tTổng cộng\t\t15\t\t1.050.000";

    #[test]
    fn doc_va_doi_chieu_khop() {
        let v = goi("doc_hoa_don", json!({"xml": mau()})).expect("đọc");
        assert_eq!((v["hoa_don"]["ben_ban"]["mst"].as_str(), v["hoa_don"]["tong"]["thanh_toan"].as_str(), v["phep_tinh_sai"].as_array().map(Vec::len)), (Some("0100000000"), Some("1134000"), Some(0)));
        let v = so(&mau(), DM);
        assert!(v["khop"] == true && v["so_cap"] == 2, "{v}");
        let v = so(&mau(), "| Tên hàng | SL | Đơn giá |\n|---|---|---|\n| Bút bi xanh | 6 | 50.000 |\n| Cổng trục 5T | 1 | 9 |\n| Giấy in A3 | 10 | 80.000 |");
        let b = v["bao_cao"].as_str().expect("báo cáo");
        assert!(v["khop"] == false && b.contains("| Bút bi xanh | số lượng | 5 | 6 |"), "{b}");
        assert!(b.contains("trên hoá đơn\n- Giấy in A4") && b.contains("danh mục\n- Cổng trục 5T\n- Giấy in A3"), "A4 không ghép với A3: {b}");
    }

    #[test]
    fn so_cua_may_khong_doc_kieu_viet() {
        let x = xml(&dong_xml("Thép cuộn", "", "1.234", "15000", "18510", "10%"), "18510", "1851", "20361");
        let tep = xlsx(r#"<row><c t="inlineStr"><is><t>Tên hàng</t></is></c><c t="inlineStr"><is><t>Số lượng</t></is></c><c t="inlineStr"><is><t>Đơn giá</t></is></c></row>
            <row><c t="inlineStr"><is><t>THÉP CUỘN</t></is></c><c><v>1.234</v></c><c><v>1.5E4</v></c></row>"#);
        let v = goi("doi_chieu_hoa_don", json!({"xml": x, "xlsx_base64": STANDARD.encode(tep)})).expect("đối chiếu");
        assert!(v["khop"] == true && v["sheet"].is_string(), "{v}");
    }

    #[test]
    fn phep_tinh_va_gia_gom_thue() {
        let x = xml(&(dong_xml("Áo", "", "3", "100000.55", "300001.65", "8%") + &dong_xml("Mũ", "", "2", "50000", "120000", "10%")), "420001.65", "36000", "456001");
        let v = goi("doc_hoa_don", json!({"xml": x})).expect("đọc");
        assert!(v["phep_tinh_sai"].as_array().is_some_and(|d| d.len() == 1 && d[0].as_str().is_some_and(|c| c.contains("«Mũ»: 2 × 50.000 = 100.000, hoá đơn ghi 120.000"))), "{v}");
        // Hai dòng hai thuế suất, danh mục ghi giá đã gồm thuế.
        let x = xml(&(dong_xml("Áo", "", "10", "100000", "1000000", "8%") + &dong_xml("Mũ", "", "2", "50000", "100000", "10%")), "1100000", "90000", "1190000");
        let v = so(&x, "Tên hàng;SL;Đơn giá;Thành tiền\nÁo;10;108.000;1.080.000\nMũ;2;55.000;110.000");
        assert!(v["khop"] == true && v["bao_cao"].as_str().is_some_and(|b| b.contains("đã gồm thuế")), "{v}");
        let v = so(&x, "Tên hàng;SL;Đơn giá\nÁo;10;108.000\nMũ;2;56.000");
        assert_eq!(v["so_mat_hang_lech"], 2, "một dòng không giải thích được bằng thuế thì không quy đổi: {v}");
    }

    #[test]
    fn ban_in_lech_cot_thi_tim_theo_ten() {
        let chu = "Ký hiệu (Serial): 1C26TAA Số: 5\nGiấy in A4 Ram 10 80.000 800.000 Bút bi xanh Hộp 5 50.000 250.000\nCộng tiền hàng: 1.050.000 Tiền thuế GTGT: 84.000 Tổng cộng tiền thanh toán: 1.134.000";
        let v = goi("doi_chieu_hoa_don", json!({"van_ban_pdf": chu, "danh_muc": DM})).expect("đối chiếu");
        let b = v["bao_cao"].as_str().expect("báo cáo");
        assert!(v["so_cap"] == 2 && b.contains("1C26TAA") && b.contains("thanh toán 1.134.000") && b.contains("| Bút bi xanh | đơn vị | Hộp | Ram |"), "{b}");
    }

    #[test]
    fn sua_g068_hoa_don() {
        // A1: tìm theo tên thì không kết luận toàn bộ hoá đơn khớp.
        let chu = "Giấy in A4 Ram 10 80.000 800.000 Bút bi xanh Hộp 5 50.000 250.000\nCộng tiền hàng: 1.050.000 Tiền thuế GTGT: 84.000 Tổng cộng tiền thanh toán: 1.134.000";
        let v = goi("doi_chieu_hoa_don", json!({"van_ban_pdf": chu, "danh_muc": "Tên hàng;SL;Đơn giá;Thành tiền\nGiấy in A4;10;80.000;800.000"})).expect("đối chiếu");
        let b = v["bao_cao"].as_str().expect("báo cáo");
        assert!(v["khop"] == false && b.contains("chưa kết luận được toàn bộ hoá đơn") && !b.contains("✅"), "{v}");
    }

    #[test]
    fn ban_in_giu_hai_so_giong_nhau_o_hai_vi_tri() {
        // A5: hai số 5000 riêng là số lượng/đơn giá/thành tiền đủ ba số.
        let v = goi("doi_chieu_hoa_don", json!({"van_ban_pdf": "Bút bi cái 1 5000 5000", "danh_muc": "Tên hàng;SL;Đơn giá;Thành tiền\nBút bi;1;5.000;5.000"})).expect("đối chiếu");
        assert!(v["so_cap"] == 1 && v["chi_co_trong_danh_muc"] == 0, "{v}");
    }

    #[test]
    fn danh_muc_khong_co_don_gia_chi_bo_nhan_tong_day_du() {
        // A6: «Công tắc điện» là hàng thật, không phải dòng cộng.
        let x = xml(&(dong_xml("Công tắc điện", "", "2", "30000", "60000", "8%") + &dong_xml("Bóng đèn", "", "1", "30000", "30000", "8%")), "90000", "7200", "97200");
        let v = so(&x, "Tên hàng;Số lượng;Thành tiền\nCông tắc điện;2;60000\nBóng đèn;1;30000");
        assert!(v["khop"] == true && v["so_cap"] == 2, "{v}");
        let x = xml(&dong_xml("Tổng công suất kế", "", "1", "30000", "30000", "0%"), "30000", "0", "30000");
        let v = so(&x, "Tên hàng;Số lượng;Thành tiền\nTổng công suất kế;1;30000\nTổng cộng;1;30000");
        assert!(v["khop"] == true && v["so_cap"] == 1, "{v}");
    }

    #[test]
    fn gia_gom_thue_co_dong_thue_suat_khong() {
        // A4: dòng thuế 0% giá giữ nguyên, dòng 8% chứng minh danh mục gồm thuế.
        let x = xml(&(dong_xml("Áo", "", "1", "100000", "100000", "8%") + &dong_xml("Mũ", "", "1", "50000", "50000", "0%")), "150000", "8000", "158000");
        let v = so(&x, "Tên hàng;SL;Đơn giá;Thành tiền\nÁo;1;108.000;108.000\nMũ;1;50.000;50.000");
        assert!(v["khop"] == true, "{v}");
        let v = so(&x, "Tên hàng;SL;Đơn giá;Thành tiền\nÁo;1;108.000;100.000\nMũ;1;50.000;50.000");
        assert!(v["khop"] == false && v["so_mat_hang_lech"] == 1, "{v}");
        assert!(v["bao_cao"].as_str().is_some_and(|b| b.contains("| Áo | thành tiền |")), "{v}");
    }

    #[test]
    fn thanh_toan_khong_tru_chiet_khau_hai_lan() {
        // A2: chiết khấu đã trừ ở dòng thì thanh toán sai đúng khoản chiết khấu phải bị báo.
        let dong_ck = "<HHDVu><TChat>1</TChat><THHDVu>Hàng</THHDVu><DVTinh>cái</DVTinh><SLuong>1</SLuong><DGia>100000</DGia><STCKhau>10000</STCKhau><ThTien>90000</ThTien><TSuat>10%</TSuat></HHDVu>";
        let x = xml(dong_ck, "90000", "9000", "89000").replace("</TToan>", "<TTCKTMai>10000</TTCKTMai></TToan>");
        let v = goi("doc_hoa_don", json!({"xml": x})).expect("đọc");
        assert!(v["phep_tinh_sai"].as_array().is_some_and(|d| d.iter().any(|c| c.as_str().is_some_and(|c| c.contains("thanh toán 89.000")))), "{v}");
        let x = xml(dong_ck, "90000", "9000", "99000").replace("</TToan>", "<TTCKTMai>10000</TTCKTMai></TToan>");
        let v = goi("doc_hoa_don", json!({"xml": x})).expect("đọc");
        assert_eq!(v["phep_tinh_sai"].as_array().map(Vec::len), Some(0), "{v}");
    }

    #[test]
    fn chiet_khau_rieng_mot_dong_va_chiet_khau_tung_hang() {
        let hang = dong_xml("Hàng", "", "1", "100000", "95000", "10%").replace("</HHDVu>", "<STCKhau>5000</STCKhau></HHDVu>");
        let dong = hang + "<HHDVu><TChat>3</TChat><THHDVu>Chiết khấu</THHDVu><ThTien>5000</ThTien></HHDVu>";
        for (tong, sai) in [("99000", 0), ("89000", 1)] {
            let x = xml(&dong, "90000", "9000", tong).replace("</TToan>", "<TTCKTMai>10000</TTCKTMai></TToan>");
            let v = goi("doc_hoa_don", json!({"xml": x})).expect("đọc");
            assert_eq!(v["phep_tinh_sai"].as_array().map(Vec::len), Some(sai), "{v}");
        }
    }

    #[test]
    fn dau_vao_xau_thi_bao_ro() {
        for (ts, can) in [
            (json!({}), "Cần nội dung"), (json!({"xml": "<a/>"}), "DSHHDVu"), (json!({"xml": "<a>"}), "hỏng"), (json!({"van_ban_pdf": "không có bảng"}), "Không tìm thấy bảng"),
            (json!({"xml": "<!DOCTYPE a [<!ENTITY x \"y\">]><a>&x;</a>"}), "DOCTYPE"),
            (json!({"xml": "<a><DSHHDVu/><DSHHDVu/></a>"}), "2 hoá đơn"),
        ] {
            let e = goi("doc_hoa_don", ts).err().unwrap_or_default();
            assert!(e.contains(can), "{e}");
        }
        assert!(goi("doi_chieu_hoa_don", json!({"xml": mau(), "danh_muc": "a\tb\n1\t2"})).is_err());
    }

    #[test]
    fn hai_bang_lon_na_na_nhau_khong_treo() {
        let d = |p: &str| (0..5000).map(|i| Dong { ten: format!("{p} {}", "x".repeat(150 + i % 50)), ..Dong::default() }).collect::<Vec<_>>();
        let dau = Instant::now();
        let g = ghep(&d("a"), &d("b"));
        assert!(dau.elapsed().as_secs() < 5 && g.cap.len() + g.chi_hd.len() == 5000, "{:?}", dau.elapsed());
    }
}
