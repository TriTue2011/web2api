//! Cổng hỏi lại khi mơ hồ. AI hay đoán bừa một cái khi câu nói hợp với nhiều thiết bị («bật đèn phòng ngủ» mà phòng có hai đèn), nên mã
//! xét chỗ này, không trông vào lời dặn.
//!
//! «Hợp như nhau» không đo bằng một ngưỡng điểm mà bằng BẰNG CHỨNG: những từ nào của câu trỏ tới mục ấy. Mục khác khớp đủ mọi từ mà
//! mục AI chọn đã khớp thì câu nói không phân biệt được hai mục. Thoát cảnh đó bằng ba dữ kiện: tên được gọi đủ, thiết bị vừa dùng,
//! và điều vừa nói ở lượt trước.

use std::collections::HashSet;

use serde_json::{Map, Value, json};

use super::giao_thuc::{self, Lenh, cac_viec, mot_dong, ten_muc, ten_viec};
use super::xep_hang::{khop, tach_tu_dau};
use crate::so_chu::CHUA_RO;
use super::{CHO_CHON, CongNha, Luot, Nguoi, TroLy, ViecRo, khoa, trung_tinh};
use crate::quan_tri::thiet_bi;
use crate::thoi_gian::unix_now_secs;

/// Số lựa chọn đưa ra nhiều nhất; nhiều hơn thì người dùng gõ rõ tên nhanh hơn đọc.
const LUA_CHON: usize = 5;

type Muc = Map<String, Value>;

/// Các từ của câu (theo số thứ tự) khớp với một mục, và số từ trong TÊN mục mà câu không nhắc tới.
struct BangChung {
    tu: HashSet<usize>,
    /// Như `tu` nhưng kể cả khớp gần: tên đặt thiếu dấu («ir quat») vẫn là được câu «quạt» gọi tới, dù nhà có đồ khác viết đúng «Quạt».
    gan: HashSet<usize>,
    thieu: usize,
}

fn chu(m: &Muc, cac: &[&str]) -> HashSet<String> {
    cac.iter().filter_map(|k| m.get(*k)?.as_str()).flat_map(tach_tu_dau).collect()
}

/// Mỗi lần dùng một từ thì bỏ đúng một lần, không nuốt từ lặp.
fn bo_tu(con: &mut Vec<String>, tu: &str) -> bool {
    let Some(i) = con.iter().position(|t| t == tu) else { return false };
    con.swap_remove(i);
    true
}

/// Chỉ nhận câu gọi đủ tên, đủ nhãn việc và không dư từ ngoài khu.
/// Xét cả việc chưa được phép làm nhanh để không chọn nhầm khi trùng tên.
pub(super) fn khop_nhanh(cau: &str, muc: &[Muc]) -> Option<(usize, usize)> {
    let cau = cau.trim().trim_end_matches(['.', '!']);
    if !cau.chars().all(|c| c.is_alphanumeric() || c == ' ' || c == '\t') {
        return None;
    }
    let tu = super::tach_tu(cau);
    // Câu có dấu gọi đúng tên một mục ẩn («đèn sàn») mà mục lộ diện chỉ trùng khi bỏ dấu («đèn sân») thì để AI lo, không bật nhầm.
    // Câu cũng gọi đúng dấu một mục lộ diện («bật đèn phòng khách» khi có mục ẩn tên «Phòng khách») thì vẫn làm nhanh như cũ.
    let tu_dau = tach_tu_dau(cau);
    let goi_dung_dau = |m: &Muc| {
        let t = m.get("ten").and_then(Value::as_str).map(tach_tu_dau).unwrap_or_default();
        !t.is_empty() && t.iter().all(|x| tu_dau.contains(x))
    };
    let goi_muc = |lo: bool| muc.iter().filter(|m| thiet_bi::lo_dien(m) == lo).any(goi_dung_dau);
    if !cau.is_ascii() && goi_muc(false) && !goi_muc(true) {
        return None;
    }
    let mut chon = None;
    // Mục không lộ diện vừa không được làm nhanh, vừa không làm câu thành mơ hồ; gọi đủ tên nó thì để AI lo.
    for (i, m) in muc.iter().enumerate().filter(|(_, m)| thiet_bi::lo_dien(m)) {
        let Some(ten) = m.get("ten").and_then(Value::as_str) else { continue };
        let ten = super::tach_tu(ten);
        if ten.is_empty() || ten.len() >= tu.len() {
            continue;
        }
        let mut con = tu.clone();
        if !ten.iter().all(|t| bo_tu(&mut con, t)) {
            continue;
        }
        let khu = m.get("khu").and_then(Value::as_str).map(super::tach_tu).unwrap_or_default();
        for (j, v) in m.get("tinh_nang").and_then(Value::as_array).into_iter().flatten().enumerate() {
            let Some(nhan) = v.get("mo_ta").and_then(Value::as_str) else { continue };
            let dong_tu = super::tach_tu(nhan);
            // Nhãn hay nhắc lại loại thiết bị («Bật đèn» · «Đèn bếp»): một chữ «đèn» trong câu đủ cho cả hai.
            if dong_tu.is_empty() || !dong_tu.iter().all(|t| tu.contains(t)) || dong_tu.iter().all(|t| ten.contains(t)) {
                continue;
            }
            let mut du = con.clone();
            for t in &dong_tu {
                bo_tu(&mut du, t);
            }
            let mut khu = khu.clone();
            if !du.iter().all(|t| bo_tu(&mut khu, t)) {
                continue;
            }
            if chon.is_some() {
                return None;
            }
            chon = Some((i, j));
        }
    }
    chon
}

/// «Ti vi» với «tivi» là một: hai từ liền nhau viết dính lại ra đúng một từ bên kia thì tính là từ ấy.
fn gop_dinh(tu: Vec<String>, kia: &HashSet<String>) -> Vec<String> {
    let mut ra: Vec<String> = Vec::new();
    let mut con = tu.into_iter().peekable();
    while let Some(t) = con.next() {
        let dinh = con.peek().map(|sau| format!("{}{sau}", t.trim_end_matches(CHUA_RO))).filter(|d| kia.iter().any(|k| khop(d, k) >= 1.0));
        if dinh.is_some() {
            con.next();
        }
        ra.push(dinh.unwrap_or(t));
    }
    ra
}

/// Như bước xếp hạng: từ có thật trong nhà thì chỉ tính đúng từ đó, không có mới tính từ gần giống (gõ sai).
fn bang_chung(cau: &str, muc: &[&Muc]) -> Vec<BangChung> {
    let (cau, moi) = (tach_tu_dau(cau), muc.iter().flat_map(|m| chu(m, &["ten", "khu", "nhom"])).collect::<HashSet<_>>());
    let tu_cau: HashSet<String> = cau.iter().cloned().collect();
    let chu = |m: &Muc, cac: &[&str]| -> HashSet<String> { cac.iter().filter_map(|k| m.get(*k)?.as_str()).flat_map(|s| gop_dinh(tach_tu_dau(s), &tu_cau)).collect() };
    let q: Vec<String> = gop_dinh(cau, &moi).into_iter().collect::<HashSet<_>>().into_iter().collect();
    let het: Vec<HashSet<String>> = muc.iter().map(|m| chu(m, &["ten", "khu", "nhom"])).collect();
    let cao: Vec<f64> = q.iter().map(|x| het.iter().flatten().map(|t| khop(x, t)).fold(0.0, f64::max)).collect();
    let dung = |i: usize, t: &str| cao[i] > 0.0 && khop(&q[i], t) >= cao[i];
    muc.iter()
        .zip(&het)
        .map(|(m, c)| BangChung {
            tu: (0..q.len()).filter(|i| c.iter().any(|t| dung(*i, t))).collect(),
            gan: (0..q.len()).filter(|i| c.iter().any(|t| khop(&q[*i], t) > 0.0)).collect(),
            thieu: chu(m, &["ten"]).iter().filter(|t| !(0..q.len()).any(|i| dung(i, t))).count(),
        })
        .collect()
}

/// Các mục khác (vị trí trong `muc`) mà câu này trỏ tới cũng đúng như mục `chon`, khi làm việc `viec`.
fn cung_khop(cau: &str, truoc: &str, muc: &[Muc], chon: usize, viec: &str) -> Vec<usize> {
    let loai = |i: usize| muc[i].get("loai").and_then(Value::as_str).unwrap_or("");
    // Công cụ được chọn theo CHỨC NĂNG, người ta không gọi tên nó: chỉ xét thiết bị.
    if loai(chon) == "cong_cu" {
        return Vec::new();
    }
    // Mục đang mất kết nối không phải lựa chọn: đưa ra chỉ để chọn rồi hỏng.
    let con_song = |m: &Muc| m.get("trang_thai").is_none_or(|t| t["mat_ket_noi"] != true);
    let lam_duoc = |m: &Muc| cac_viec(m).iter().any(|v| v == viec) && !thiet_bi::viec_chi_doc(m, viec) && con_song(m);
    let lo = |i: usize| thiet_bi::lo_dien(&muc[i]) || !thiet_bi::lo_dien(&muc[chon]);
    let ung: Vec<usize> = (0..muc.len()).filter(|i| *i == chon || (loai(*i) != "cong_cu" && lo(*i) && lam_duoc(&muc[*i]))).collect();
    let ds: Vec<&Muc> = ung.iter().map(|i| &muc[*i]).collect();
    let bc = bang_chung(cau, &ds);
    let Some(c) = ung.iter().position(|i| *i == chon).filter(|c| !bc[*c].gan.is_empty()) else { return Vec::new() };
    let mut ra: Vec<usize> = (0..ung.len())
        .filter(|i| *i != c && bc[*i].tu.is_superset(&bc[c].tu) && bc[*i].gan.is_superset(&bc[c].gan))
        // Mục được gọi đủ tên thắng mục chỉ được gọi một phần tên.
        .filter(|i| bc[c].thieu > 0 || bc[*i].thieu == 0)
        // Khác loại (quạt với đèn, đèn với kịch bản) thì tên phải vừa câu ít nhất bằng mục đã chọn.
        .filter(|i| loai(ung[*i]) == loai(chon) || bc[*i].thieu <= bc[c].thieu)
        .collect();
    if !ra.is_empty() && !truoc.is_empty() {
        let cu = bang_chung(truoc, &ds);
        // Câu trước chỉ phân định khi câu này nói tới hai mục như nhau; câu này nói rõ hơn về mục kia («phòng ngủ 1») thì theo câu này.
        ra.retain(|i| bc[*i].tu.len() > bc[c].tu.len() || cu[*i].tu.is_superset(&cu[c].tu));
    }
    ra.into_iter().map(|i| ung[i]).collect()
}

/// Câu chỉ gọi một việc («bật») mà AI chọn việc dài hơn cùng mục («bật quay»): trả nhãn của việc khớp câu hơn. So bằng chính nhãn việc
/// mục khai, không có bảng từ nào; câu nhắc đủ nhãn dài thì thôi.
pub(super) fn viec_gon_hon(cau: &str, m: &Muc, viec: &str) -> Option<(String, String)> {
    let tu = super::tach_tu(cau);
    let nhan = |v: &str| super::tach_tu(&ten_viec(m, v));
    let da_chon = nhan(viec);
    if da_chon.iter().all(|t| tu.contains(t)) {
        return None;
    }
    cac_viec(m).into_iter().filter(|v| v != viec).find_map(|v| {
        let n = nhan(&v);
        (!n.is_empty() && n.len() < da_chon.len() && n.iter().all(|t| da_chon.contains(t) && tu.contains(t))).then(|| (ten_viec(m, &v), v))
    })
}

/// Các mục khác còn phải hỏi: rỗng khi không có mục nào cùng khớp, hoặc mọi mục cùng khớp đều đã được chọn trong cùng khối.
/// `TroLy::mo_ho` đi qua đúng hàm này nên bài test dưới đây đỏ khi quyết định hỏi lại bị đổi.
fn khac_can_hoi(cau: &str, truoc: &str, muc: &[Muc], chon: usize, viec: &str, da_chon: impl Fn(&usize) -> bool) -> Vec<usize> {
    let mut khac = cung_khop(cau, truoc, muc, chon, viec);
    // AI chọn cả nhóm mà chừa đúng mục câu gọi tên rõ hơn («tắt đèn phòng khách trừ đèn trần»): mục ấy bị loại ra, không phải còn mơ hồ.
    if khac.iter().any(&da_chon) {
        let tu = |i: usize| chu(&muc[i], &["ten", "khu", "nhom"]);
        let ro_hon = |i: usize| {
            let (kia, nay) = (tu(i), tu(chon));
            tach_tu_dau(cau).iter().any(|x| kia.iter().any(|t| khop(x, t) >= 1.0) && !nay.iter().any(|t| khop(x, t) >= 1.0))
        };
        khac.retain(|i| da_chon(i) || !ro_hon(*i));
    }
    if khac.iter().all(da_chon) { Vec::new() } else { khac }
}

/// Bỏ phần thừa ở việc hẹn như cũ, trừ khi lượt hỏi riêng nói rõ câu có nhắc phần ấy cho việc hẹn (`hen_giu` đúng `true`);
/// `false`, thiếu ô hay sai kiểu đều bỏ như cũ.
fn nen_bo_phan_hen(o: &Muc) -> bool {
    o.get("hen_giu") != Some(&Value::Bool(true))
}

/// Số món người dùng nói rõ khác số món AI đã chọn thì phải hỏi lại; không nói số (hay số 0) thì theo AI.
fn so_luong_lech(so_luong: Option<u64>, so_chon: usize) -> bool {
    so_luong.is_some_and(|n| n > 0 && n as usize != so_chon)
}

/// Việc cùng mục có nhãn bằng nhãn của `viec` bỏ đi phần `thua`: «Tắt quay» bỏ «quay» là «Tắt».
fn bo_phan_thua(m: &Muc, viec: &str, thua: &[String]) -> Option<String> {
    let nhan = |v: &str| super::tach_tu(&ten_viec(m, v));
    let day_du = nhan(viec);
    if thua.is_empty() || !thua.iter().all(|t| day_du.contains(t)) {
        return None;
    }
    let con: Vec<String> = day_du.into_iter().filter(|t| !thua.contains(t)).collect();
    cac_viec(m).into_iter().find(|v| v != viec && !con.is_empty() && nhan(v) == con)
}

impl TroLy {
    /// AI chọn việc dài hơn câu («bật quay» cho «bật»): hỏi riêng xem người này nhờ việc nào. Nhờ việc gọn thì đổi ngay trong khối, việc
    /// hẹn đi kèm cũng bỏ đúng phần thừa ấy («tắt quay» thành «tắt»). Lỗi hay chữ lạ thì để luật cũ bảo AI viết lại.
    pub(super) async fn chon_viec_gon(&self, nha: &CongNha, model: &str, l: &mut Luot, lenh: &mut Lenh, het: tokio::time::Instant) {
        if l.da_bao_viec_gon {
            return;
        }
        let nham = lenh.viec.iter().enumerate().find_map(|(i, v)| {
            let m = l.tim_ma(&v.ma)?;
            let (ten, gon) = viec_gon_hon(&l.cau, m, &v.hanh_dong).filter(|_| !thiet_bi::viec_chi_doc(m, &v.hanh_dong))?;
            let co_ca_hai = lenh.viec.iter().any(|x| x.ma == v.ma && x.hanh_dong == gon);
            (!co_ca_hai).then(|| (i, ten, gon))
        });
        let Some((i, ten, gon)) = nham else { return };
        let (ma, viec) = (lenh.viec[i].ma.clone(), lenh.viec[i].hanh_dong.clone());
        let Some(m) = l.tim_ma(&ma) else { return };
        let dai = ten_viec(m, &viec);
        let sach = |s: &str| super::trung_tinh(s).replace('»', "›");
        // Câu điền sau cùng: chữ trong câu không được thành chỗ trống của khuôn.
        let bo = super::tach_tu(&ten);
        let thua: Vec<String> = super::tach_tu(&dai).into_iter().filter(|t| !bo.contains(t)).collect();
        let chu = format!(
            "{}\nThêm ô \"hen_giu\": true nếu câu có chữ chỉ riêng phần thêm «{}» cho việc hẹn sau (nói khác chữ cũng tính, như «ngừng xoay» cho phần «quay»), false nếu câu không nói tới phần ấy cho việc hẹn.",
            giao_thuc::VIEC_GON.replace("{mon}", &sach(&ten_muc(m))).replace("{gon}", &sach(&ten)).replace("{dai}", &sach(&dai)).replace("{cau}", &sach(&l.cau)),
            thua.join(" ")
        );
        let han = het.min(tokio::time::Instant::now() + std::time::Duration::from_secs(20));
        let Ok(Ok(t)) = tokio::time::timeout_at(han, nha.hoi_ai_xet(&self.id, model, serde_json::json!([{"role": "user", "content": chu}]))).await else { return };
        let o = giao_thuc::khoi_json(&t.chu, &["viec", "hen_giu"]);
        let chon = o.as_ref().and_then(|o| o.get("viec")?.as_str().map(|s| s.trim().to_string()));
        let bo_hen = o.as_ref().is_some_and(nen_bo_phan_hen);
        if chon.as_deref() == Some(sach(&dai).as_str()) {
            l.da_bao_viec_gon = true;
        } else if chon.as_deref() == Some(sach(&ten).as_str()) {
            // Câu có nói tới phần thừa cho việc hẹn («10 phút nữa ngừng xoay») thì việc hẹn giữ nguyên («tat_quay»);
            // việc hẹn khác hẳn loại (ghi sổ) vốn không khớp `bo_phan_thua` nên không đổi.
            let doi: Vec<(usize, String)> = if !bo_hen {
                Vec::new()
            } else {
                lenh.hen.iter().enumerate().filter_map(|(j, h)| {
                    let v = h.get("viec")?;
                    (v["ma"].as_str()?.trim() == ma).then_some(())?;
                    Some((j, bo_phan_thua(m, v["hanh_dong"].as_str()?.trim(), &thua)?))
                }).collect()
            };
            for (j, v) in doi {
                if let Some(x) = lenh.hen[j].get_mut("viec") {
                    x["hanh_dong"] = Value::from(v);
                }
            }
            (lenh.viec[i].hanh_dong, lenh.viec[i].tham_so) = (gon, Map::new());
            l.da_bao_viec_gon = true;
        }
    }

    /// Việc `ro` AI vừa chọn có mục khác hợp câu y như thế không. Trả (nhãn, việc) của từng lựa chọn, mục AI chọn đứng đầu; rỗng là rõ
    /// rồi. `cung`: mọi (mục, việc) của cùng khối — AI làm cả nhóm («tắt hết đèn») thì không phải đoán một trong số đó.
    pub(super) fn mo_ho(&self, ng: &Nguoi, l: &Luot, cau: &str, ro: &ViecRo, cung: &[(String, String)]) -> Vec<(String, ViecRo)> {
        let (id, viec, ts) = ro;
        let ma = |i: usize| l.muc[i].get("id").and_then(Value::as_str).unwrap_or("");
        let Some(chon) = (0..l.muc.len()).find(|i| ma(*i) == id) else { return Vec::new() };
        let truoc = self.kho.vua_noi(&ng.khoa, unix_now_secs() - CHO_CHON.as_secs() as i64).unwrap_or_default();
        let da_chon = |i: &usize| cung.iter().any(|(a, b)| a == ma(*i) && b == viec) || l.da_lam.iter().any(|v| v.0 == ma(*i) && v.1 == *viec);
        let khac = khac_can_hoi(cau, &truoc, &l.muc, chon, viec, da_chon);
        if khac.is_empty() {
            return Vec::new();
        }
        let vua_dung = khoa(&self.gan).get(&ng.khoa).and_then(|g| g.iter().filter(|x| x.0.elapsed() < CHO_CHON).map(|x| x.1.clone()).find(|x| x == id || khac.iter().any(|i| ma(*i) == x)));
        if vua_dung.as_ref() == Some(id) {
            return Vec::new();
        }
        let muc: Vec<usize> = std::iter::once(chon).chain(khac).take(LUA_CHON).collect();
        let nhan = |i: usize| match l.muc[i].get("khu").map(|k| mot_dong(k, 40)).filter(|k| !k.is_empty()) {
            Some(k) => format!("{} ({k})", ten_muc(&l.muc[i])),
            None => ten_muc(&l.muc[i]),
        };
        let ten: Vec<String> = muc.iter().map(|i| nhan(*i)).collect();
        // Hai mục trùng cả tên lẫn khu thì thêm mã, không thì người dùng chọn mà không biết mình chọn gì.
        let rieng = |vt: usize| if ten.iter().filter(|t| **t == ten[vt]).count() > 1 { format!("{} · {}", ten[vt], ma(muc[vt])) } else { ten[vt].clone() };
        muc.iter().enumerate().map(|(vt, i)| (rieng(vt), (ma(*i).to_string(), viec.clone(), ts.clone()))).collect()
    }

    /// AI chọn cả nhóm thì `mo_ho` coi là đã rõ. Đo 02/01: «tắt đèn đó giùm anh» bị AI chọn cả chín đèn rồi tắt hết. Từ hai món cùng một
    /// việc mà câu không gọi rõ món nào thì hỏi riêng AI người đó trỏ vào một món hay cả nhóm; một món thì chỉ giữ một, để `mo_ho` hỏi
    /// lại hoặc nhận món vừa dùng. Mỗi lượt hỏi một lần; lỗi, chữ lạ thì theo ý AI như cũ.
    pub(super) async fn chon_mot_mon(&self, nha: &CongNha, ng: &Nguoi, model: &str, l: &mut Luot, lenh: &mut Lenh, het: tokio::time::Instant) {
        if l.da_xet_mot_mon {
            return;
        }
        let cua_hen = |h: &Muc| h.get("viec").and_then(|v| Some((v["ma"].as_str()?.trim().to_string(), v["hanh_dong"].as_str()?.trim().to_string())));
        let cac: Vec<(String, String)> = lenh.viec.iter().map(|v| (v.ma.clone(), v.hanh_dong.clone())).chain(lenh.hen.iter().filter_map(cua_hen)).collect();
        let nhom = |viec: &str| cac.iter().filter(|x| x.1 == viec).map(|x| x.0.clone()).collect::<HashSet<_>>();
        let khong_ro = |cau: &str, ma: &str, viec: &str| {
            l.tim_ma(ma).filter(|m| !thiet_bi::viec_chi_doc(m, viec)).and_then(|m| m.get("id")?.as_str()).is_some_and(|id| !self.mo_ho(ng, l, cau, &(id.into(), viec.into(), Map::new()), &[]).is_empty())
        };
        let Some((mac_dinh, viec)) = cac.iter().find(|x| nhom(&x.1).len() > 1 && khong_ro(&l.cau, &x.0, &x.1)).cloned() else { return };
        let chu = format!(
            "{}\nThêm ô \"so_luong\": số món người dùng nói rõ trong câu (số nguyên, như «hai đèn» là 2), hoặc null nếu câu không nói số món.\n\nCâu nhắn: «{}»",
            giao_thuc::MOT_MON,
            trung_tinh(&l.cau).replace('»', "›")
        );
        let han = het.min(tokio::time::Instant::now() + std::time::Duration::from_secs(20));
        let Ok(Ok(t)) = tokio::time::timeout_at(han, nha.hoi_ai_xet(&self.id, model, json!([{"role": "user", "content": chu}]))).await else { return l.da_xet_mot_mon = true };
        let o = giao_thuc::khoi_json(&t.chu, &["so", "so_luong"]);
        let mot = o.as_ref().and_then(|o| o.get("so")).and_then(Value::as_str) == Some("mot");
        // Người dùng nói «hai đèn» mà AI chọn cả ba đèn hợp câu: số lệch thì chỉ giữ một món để `mo_ho` hỏi lại kèm danh sách.
        let lech = o.as_ref().and_then(|o| o.get("so_luong")).and_then(Value::as_u64).is_some_and(|n| so_luong_lech(Some(n), nhom(&viec).len()));
        // Chỉ so phần chữ chỉ món đồ: cả câu thì «anh» gần giống «lạnh», đèn tủ lạnh thành món được gọi tên.
        let giu = (mot || lech).then(|| {
            let chi = o.as_ref().and_then(|o| o.get("chu_chi_mon")).and_then(Value::as_str).map(str::trim).filter(|c| !c.is_empty() && l.cau.contains(c)).unwrap_or(&l.cau);
            cac.iter().filter(|x| x.1 == viec).find(|x| !khong_ro(chi, &x.0, &viec)).map_or_else(|| mac_dinh.clone(), |x| x.0.clone())
        });
        l.da_xet_mot_mon = true;
        let Some(giu) = giu else { return };
        // «Tắt đèn đó rồi 10 phút nữa bật lại»: việc khác làm trên đúng nhóm ấy cũng chỉ là một món.
        let ca_nhom = nhom(&viec);
        let bo = |ma: &str, v: &str| ma != giu && (v == viec || nhom(v) == ca_nhom);
        lenh.viec.retain(|v| !bo(&v.ma, &v.hanh_dong));
        lenh.hen.retain(|h| cua_hen(h).is_none_or(|x| !bo(&x.0, &x.1)));
        // Lời AI viết sẵn kể cả nhóm: bỏ, để AI viết lại theo việc đã làm thật.
        lenh.tra_loi = None;
    }

    /// Người dùng vừa chọn `ro` cho câu `cau`. Câu gọi đủ tên mà vẫn phải hỏi (hai mục cùng tên) thì ghi lại như câu quen: chọn giống nhau
    /// đủ số lần thì thôi hỏi. Câu nói trống («bật đèn») không ghi, nghĩa của nó tuỳ lúc.
    pub(super) fn hoc_lua_chon(&self, ng: &Nguoi, cau: &str, nhan: &str, ro: &ViecRo) {
        let ten = [" (", " · "].iter().fold(nhan, |t, dau| t.split(dau).next().unwrap_or(t));
        let (ten, tu) = (super::tach_tu(ten), super::tach_tu(cau));
        if !ten.is_empty()
            && ten.iter().all(|t| tu.contains(t))
            && let Err(e) = self.kho.hoc_loi_tat(&ng.khoa, cau, &ro.0, &ro.1, &ro.2)
        {
            tracing::warn!(loi = %e, "tro-ly: không ghi được câu quen");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn nha() -> Vec<Muc> {
        [
            ("Đèn phòng ngủ 1", "", "light"),
            ("Đèn phòng ngủ 2", "", "light"),
            ("Đèn bếp", "", "light"),
            ("Quạt bếp", "", "fan"),
            ("Đèn trần", "Phòng khách", "light"),
            ("Đèn trần", "Phòng làm việc", "light"),
            ("Tự bật đèn hiên khi trời tối", "", "automation"),
            ("Đèn hiên", "", "light"),
            ("tra den bep", "", "cong_cu"),
        ]
        .iter()
        .map(|(ten, khu, loai)| json!({"ten": ten, "khu": khu, "loai": loai, "rui_ro_mac_dinh": "ghi", "tinh_nang": [{"hanh_dong": "bat"}]}).as_object().cloned().unwrap_or_default())
        .collect()
    }

    #[test]
    fn chi_mo_ho_khi_cau_khong_phan_biet_duoc() {
        let m = nha();
        let k = |cau: &str, chon: usize| cung_khop(cau, "", &m, chon, "bat");
        assert_eq!(k("bat den phong ngu", 1), [0]);
        assert_eq!(k("bật đèn phòng ngủ", 0), [1]);
        assert_eq!(k("bật bếp", 2), [3], "đèn bếp hay quạt bếp");
        assert_eq!(k("bật đèn trần", 4), [5]);
        assert_eq!(k("bật đèn phòng ngủ 1", 1), [0], "AI chọn cái kém khớp hơn thì cũng phải hỏi");
        for (cau, chon) in [
            ("bật đèn phòng ngủ 2", 1),
            ("bat den bep giup anh nhe", 2),
            ("bật đèn trần phòng khách", 4),
            ("bật đèn hiên", 7),
            ("quat bep", 3),
            ("nóng quá", 3),
            ("tra den", 8),
        ] {
            assert!(k(cau, chon).is_empty(), "{cau}: {:?}", k(cau, chon));
        }
        let mut hong = nha();
        hong[0].insert("trang_thai".into(), json!({"gia_tri": "unavailable", "mat_ket_noi": true}));
        assert!(cung_khop("bật đèn phòng ngủ", "", &hong, 1, "bat").is_empty(), "đèn kia đang mất kết nối");
        // Đèn khác thì có, kịch bản tên dài và công cụ thì không.
        let den = k("bật đèn", 2);
        assert!(den.contains(&0) && den.contains(&7) && !den.contains(&6) && !den.contains(&8), "{den:?}");
    }

    /// Đo 02/01: quạt phòng khách tên «ir quat», nhà có quạt khác viết đúng «Quạt»; «bật quạt phòng khách» bị hỏi lẫn đèn và camera.
    #[test]
    fn ten_thieu_dau_khong_bi_hoi_lan_do_cung_phong() {
        let mut m = vec![nha()[4].clone(); 4];
        for (i, (ten, khu, loai)) in [("ir quat Phòng khách", "", "fan"), ("Đèn trần", "Phòng khách", "light"), ("Phong-Khach Motion", "", "switch"), ("Quạt", "Nhà tắm", "fan")].into_iter().enumerate() {
            m[i].insert("ten".into(), json!(ten));
            m[i].insert("khu".into(), json!(khu));
            m[i].insert("loai".into(), json!(loai));
        }
        assert!(cung_khop("bật quạt phòng khách", "", &m, 0, "bat").is_empty());
        assert_eq!(cung_khop("bật quạt", "", &m, 0, "bat"), [3], "không nói phòng thì vẫn phải hỏi");
    }

    /// Đo 02/01: «tắt tivi phòng khách» bị hỏi lẫn loa cùng phòng vì tên máy viết rời «Ti vi».
    #[test]
    fn ten_viet_roi_hay_viet_dinh_la_mot() {
        let mut m = vec![nha()[4].clone(); 3];
        for (i, (ten, khu)) in [("Ti vi phòng khách", ""), ("Phòng khách", "Phòng khách"), ("Cam phong khach Loa", "Phòng khách")].into_iter().enumerate() {
            m[i].insert("ten".into(), json!(ten));
            m[i].insert("khu".into(), json!(khu));
            m[i].insert("loai".into(), json!("media_player"));
        }
        for cau in ["tắt tivi phòng khách", "tắt ti vi phòng khách", "tắt tivi"] {
            assert!(cung_khop(cau, "", &m, 0, "bat").is_empty(), "{cau}");
        }
        assert!(!cung_khop("tắt phòng khách", "", &m, 0, "bat").is_empty());
        m[0].insert("ten".into(), json!("Tivi phòng khách"));
        assert!(cung_khop("tắt ti vi phòng khách", "", &m, 0, "bat").is_empty());
    }

    #[test]
    fn viec_dai_hon_cau_thi_chi_ra_viec_gon() {
        let m = json!({"ten": "ir quat", "rui_ro_mac_dinh": "ghi", "tinh_nang": [
            {"hanh_dong": "bat", "mo_ta": "Bật"}, {"hanh_dong": "tat", "mo_ta": "Tắt"}, {"hanh_dong": "bat_quay", "mo_ta": "Bật quay"}]});
        let m = m.as_object().expect("mục");
        let k = |cau: &str, viec: &str| viec_gon_hon(cau, m, viec).map(|x| x.1);
        assert_eq!(k("bật quạt phòng khách", "bat_quay").as_deref(), Some("bat"));
        assert_eq!(k("bật quay quạt phòng khách", "bat_quay"), None);
        assert_eq!(k("bật quạt phòng khách", "bat"), None);
        assert_eq!(k("cho quạt xoay đi", "bat_quay"), None, "câu không gọi việc nào gọn hơn thì theo AI");
    }

    #[test]
    fn viec_hen_chi_bo_phan_thua_khi_cau_khong_noi_toi_phan_ay() {
        let m = json!({"ten": "ir quat", "rui_ro_mac_dinh": "ghi", "tinh_nang": [
            {"hanh_dong": "bat", "mo_ta": "Bật"}, {"hanh_dong": "bat_quay", "mo_ta": "Bật quay"},
            {"hanh_dong": "tat", "mo_ta": "Tắt"}, {"hanh_dong": "tat_quay", "mo_ta": "Tắt quay"},
            {"hanh_dong": "ghi_so", "mo_ta": "Ghi sổ"}]});
        let m = m.as_object().expect("mục");
        // «bật quạt rồi 10 phút nữa ngừng xoay»: lượt hỏi riêng trả hen_giu=true nên không bỏ «quay» ở việc hẹn.
        assert!(!nen_bo_phan_hen(json!({"viec": "Bật", "hen_giu": true}).as_object().expect("ô")));
        assert!(nen_bo_phan_hen(json!({"viec": "Bật", "hen_giu": false}).as_object().expect("ô")));
        assert!(nen_bo_phan_hen(json!({"viec": "Bật"}).as_object().expect("ô")), "thiếu ô thì bỏ phần thừa như cũ");
        assert!(nen_bo_phan_hen(json!({"viec": "Bật", "hen_giu": "true"}).as_object().expect("ô")), "sai kiểu thì bỏ phần thừa như cũ");
        assert_eq!(bo_phan_thua(m, "tat_quay", &["quay".to_string()]).as_deref(), Some("tat"));
        assert_eq!(bo_phan_thua(m, "ghi_so", &["quay".to_string()]), None, "việc hẹn khác loại không đổi");
    }

    #[test]
    fn tru_mot_den_thi_khong_hoi_lai() {
        let mut m = vec![nha()[4].clone(); 3];
        m[1].insert("ten".into(), json!("Đèn cửa sổ"));
        m[2].insert("ten".into(), json!("Đèn tủ lạnh"));
        for chon in [1, 2] {
            let khac = khac_can_hoi("tắt đèn phòng khách trừ đèn trần", "", &m, chon, "bat", |i| [1, 2].contains(i));
            assert!(khac.is_empty(), "đèn trần được gọi tên để chừa ra: {khac:?}");
        }
        // Chỉ chọn một mục thì vẫn hỏi: câu gọi rõ mục kia.
        assert!(!khac_can_hoi("tắt đèn trần phòng khách", "", &m, 1, "bat", |i| *i == 1).is_empty());
    }

    #[test]
    fn chon_hai_trong_ba_den_van_phai_hoi() {
        let mut m = vec![nha()[4].clone(); 3];
        m[1].insert("ten".into(), json!("Đèn bàn"));
        m[2].insert("ten".into(), json!("Đèn tường"));
        for chon in [0, 1] {
            let khac = khac_can_hoi("bật hai đèn phòng khách", "", &m, chon, "bat", |i| [0, 1].contains(i));
            assert_eq!(khac.len(), 2, "chọn hai trong ba đèn vẫn còn đèn thứ ba chưa phân định");
            assert!(khac_can_hoi("bật hai đèn phòng khách", "", &m, chon, "bat", |i| [0, 1, 2].contains(i)).is_empty());
        }
    }

    #[test]
    fn so_mon_noi_ro_khac_so_mon_ai_chon_thi_hoi_lai() {
        // «bật hai đèn phòng khách» mà AI chọn cả ba đèn: lệch số thì hỏi lại kèm danh sách (giữ một món cho `mo_ho`).
        assert!(so_luong_lech(Some(2), 3));
        assert!(so_luong_lech(Some(3), 2));
        assert!(!so_luong_lech(Some(2), 2));
        assert!(!so_luong_lech(None, 3), "câu không nói số thì theo AI");
        assert!(!so_luong_lech(Some(0), 3));
    }

    #[test]
    fn muc_khong_lo_dien_khong_lam_nhanh_va_khong_lam_cau_mo_ho() {
        let viec = json!([{"hanh_dong": "bat", "mo_ta": "Bật", "rui_ro": "ghi"}]);
        let muc = |ten: &str, lo: bool| {
            json!({"id": format!("h.{ten}.{lo}"), "ten": ten, "loai": "light", "khu": "Phòng học", "tinh_nang": viec, "lo_dien": lo}).as_object().expect("mục").clone()
        };
        let m = vec![muc("Đèn bàn", true), muc("Đèn bàn", false), muc("Đèn phụ", false)];
        assert_eq!(khop_nhanh("bật đèn bàn", &m), Some((0, 0)));
        assert_eq!(khop_nhanh("bật đèn phụ", &m), None, "để AI lo");
        assert!(cung_khop("bật đèn bàn", "", &m, 0, "bat").is_empty());
        assert_eq!(cung_khop("bật đèn", "", &m, 2, "bat"), vec![0, 1], "AI chọn mục không lộ diện thì vẫn phải hỏi");
    }

    #[test]
    fn cau_co_dau_goi_dung_ten_muc_an_thi_khong_bat_muc_trung_bo_dau() {
        let viec = json!([{"hanh_dong": "bat", "mo_ta": "Bật", "rui_ro": "ghi"}]);
        let muc = |ten: &str, lo: bool| {
            json!({"id": format!("h.{ten}.{lo}"), "ten": ten, "loai": "light", "khu": "Phòng học", "tinh_nang": viec, "lo_dien": lo}).as_object().expect("mục").clone()
        };
        let m = vec![muc("Đèn sân", true), muc("Đèn sàn", false)];
        assert_eq!(khop_nhanh("bật đèn sàn", &m), None, "để AI lo, không bật đèn sân");
        assert_eq!(khop_nhanh("bật đèn sân", &m), Some((0, 0)));
        let m = vec![muc("Đèn bàn học", true), muc("Bàn học", false)];
        assert_eq!(khop_nhanh("bật đèn bàn học", &m), Some((0, 0)), "mục ẩn có tên nằm trong tên đèn không làm chậm câu gọi đúng đèn");
    }

    #[test]
    fn nhanh_phai_giai_thich_het_tu_va_chi_co_mot_viec() {
        let mut m = nha();
        for x in &mut m {
            x.insert("tinh_nang".into(), json!([
                {"hanh_dong": "bat", "mo_ta": "Bật"},
                {"hanh_dong": "tat", "mo_ta": "Tắt"},
                {"hanh_dong": "thu", "mo_ta": "Chạy thử"}
            ]));
        }
        assert_eq!(khop_nhanh("bật đèn bếp", &m), Some((2, 0)));
        assert_eq!(khop_nhanh("BAT DEN BEP", &m), Some((2, 0)));
        assert_eq!(khop_nhanh("đèn bếp tắt", &m), Some((2, 1)));
        assert_eq!(khop_nhanh("Tắt đèn bếp.", &m), Some((2, 1)), "nhận giọng nói hay thêm dấu chấm");
        assert_eq!(khop_nhanh("chạy thử đèn bếp", &m), Some((2, 2)));
        assert_eq!(khop_nhanh("bật đèn trần phòng khách", &m), Some((4, 0)));
        for cau in [
            "bật đèn", "bật đèn trần", "bật đèn bếp chưa", "đừng bật đèn bếp",
            "10 phút nữa tắt đèn bếp", "bật đèn bếp nhé", "bật bật đèn bếp",
            "bật đèn bếp bếp", "bật đèn bếpp", "bật đèn bếp 1", "bật đèn\nbếp",
            "bật đèn.bếp", "bat den/bep", "https://ban-do.example/den/bep",
            "bật đèn bếp?", "thử đèn bếp", "bật đèn trần phòng phòng khách",
        ] {
            assert_eq!(khop_nhanh(cau, &m), None, "{cau}");
        }
        let mut that = nha();
        for x in &mut that {
            x.insert("tinh_nang".into(), json!([{"hanh_dong": "bat", "mo_ta": "Bật đèn"}, {"hanh_dong": "tat", "mo_ta": "Tắt đèn"}]));
        }
        assert_eq!(khop_nhanh("bật đèn bếp", &that), Some((2, 0)), "nhãn thật của Home Assistant có sẵn chữ «đèn»");
        assert_eq!(khop_nhanh("tắt đèn hiên", &that), Some((7, 1)), "không lẫn với automation có tên dài hơn");
        for cau in ["bật quạt bếp", "đèn bếp", "bật đèn đèn đèn bếp", "bật tắt đèn bếp"] {
            assert_eq!(khop_nhanh(cau, &that), None, "{cau}");
        }
        let mut trung = m[2].clone();
        trung.insert("tinh_nang".into(), json!([{"hanh_dong": "khac", "mo_ta": "Bật", "rui_ro": "nguy_hiem"}]));
        m.push(trung);
        assert_eq!(khop_nhanh("bật đèn bếp", &m), None, "hai mục cùng khớp");
        m[2].insert("tinh_nang".into(), json!([
            {"hanh_dong": "tat", "mo_ta": "Tắt"},
            {"hanh_dong": "tat_khac", "mo_ta": "Tắt"}
        ]));
        assert_eq!(khop_nhanh("tắt đèn bếp", &m), None, "hai việc cùng khớp");
    }

    #[test]
    fn dieu_vua_noi_o_luot_truoc_phan_biet_duoc() {
        let m = nha();
        assert!(cung_khop("bật đi, đèn phòng ngủ ấy", "đèn phòng ngủ 2 đang thế nào", &m, 1, "bat").is_empty());
        assert_eq!(cung_khop("bật đèn phòng ngủ", "đèn phòng ngủ 2 đang thế nào", &m, 0, "bat"), [1]);
        assert_eq!(cung_khop("bật đèn phòng ngủ 1", "đèn phòng ngủ 2 đang thế nào", &m, 1, "bat"), [0]);
        assert_eq!(cung_khop("bật đèn phòng ngủ", "hôm nay trời đẹp", &m, 1, "bat"), [0]);
    }
}
