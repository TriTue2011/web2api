//! Sổ khuôn mặt của `nhin-nha`: phép so và mọi thay đổi trên sổ, không mạng, không tệp. Cùng khuôn dữ liệu với bản Python
//! (`bi_mat/mo-dun/nhin-nha/so.json`).

use std::collections::BTreeSet;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::quan_tri::tien_ich::bo_dau;

const CHIEU: usize = 512;
/// Vùng mặt kém nét hơn mức này là mảng phẳng, không phải mặt (đo trên 573 lượt camera của c2a).
const NET_TOI_THIEU: f64 = 10.0;
/// Cạnh ngắn dưới mức này (điểm ảnh) thì kết quả kém tin.
const MAT_NHO: i64 = 40;
/// Giống tới mức này là cùng một tấm chụp lại, không giữ cả hai.
const NGUONG_TRUNG: f64 = 92.0;
const BIEN_AN_TOAN: f64 = 6.0;
const SAN_CO_THE: f64 = 30.0;
const TRAN_SU_KIEN: usize = 500;
const TRAN_MAU_MOT_NGUOI: usize = 20;

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Nguoi {
    pub id: String,
    pub ten: String,
    tao_luc: f64,
    lan_cuoi: Option<f64>,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Mau {
    id: String,
    nguoi_id: String,
    vec_b64: String,
    diem_do: Option<f64>,
    tao_luc: f64,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct MatLa {
    id: String,
    vec_b64: String,
    so_lan: u64,
    lan_dau: f64,
    lan_cuoi: f64,
    bo_qua: bool,
}

/// Không giữ véc-tơ khuôn mặt: xoá người là phải xoá được hết.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct SuKien {
    id: String,
    ts: f64,
    camera: String,
    loai: String,
    nguoi_id: Option<String>,
    mat_la_id: Option<String>,
    do_giong: Option<f64>,
    hop: Vec<i64>,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct So {
    pub nguoi: Vec<Nguoi>,
    mat: Vec<Mau>,
    mat_la: Vec<MatLa>,
    su_kien: Vec<SuKien>,
}

pub(super) struct Muc {
    pub co_the: f64,
    pub chac: f64,
    pub mat_la_toi_da: usize,
    pub mat_la_giu_giay: f64,
}

/// Một khuôn mặt dịch vụ tìm được trong ảnh.
#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct Mat {
    hop: Vec<i64>,
    diem_do: Option<f64>,
    vector_b64: String,
    net: f64,
}

type VecTo = Vec<f32>;

/// Véc-tơ đã chuẩn hoá; sai cỡ, có số lạ hay toàn số 0 thì không dùng được.
fn doc_vec(b64: &str) -> Option<VecTo> {
    let tho = STANDARD.decode(b64).ok().filter(|t| t.len() == CHIEU * 4)?;
    let v: VecTo = tho.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    let dai = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    (dai.is_finite() && dai > 1e-6).then(|| v.iter().map(|x| x / dai).collect())
}

/// Thang 0–100.
fn do_giong(a: &[f32], b: &[f32]) -> f64 {
    f64::from(a.iter().zip(b).map(|(x, y)| x * y).sum::<f32>().max(0.0)) * 100.0
}

fn lam_tron(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

fn gon(ten: &str) -> String {
    bo_dau(ten).split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(super) fn doc_ten(ten: &str) -> Result<String, String> {
    let s = ten.split_whitespace().collect::<Vec<_>>().join(" ");
    let s = super::sach(&s, 61);
    if s.is_empty() || s.chars().count() > 60 { Err("Tên phải có từ 1 tới 60 ký tự.".into()) } else { Ok(s) }
}

fn ma_moi() -> String {
    format!("{:012x}", rand::random::<u64>() >> 16)
}

impl Mat {
    fn vec(&self) -> Option<VecTo> {
        doc_vec(&self.vector_b64).filter(|_| self.net >= NET_TOI_THIEU)
    }

    fn nho(&self) -> bool {
        matches!(self.hop[..], [a, b, c, d] if (c - a).min(d - b) < MAT_NHO)
    }
}

struct Khop {
    loai: &'static str,
    nguoi_id: Option<String>,
    do_giong: f64,
}

impl So {
    pub fn so_mat_la(&self) -> usize {
        self.mat_la.iter().filter(|c| !c.bo_qua).count()
    }

    fn mau(&self) -> Vec<(&str, VecTo)> {
        self.mat.iter().filter_map(|m| Some((m.nguoi_id.as_str(), doc_vec(&m.vec_b64)?))).collect()
    }

    /// Ngưỡng dùng thật: tự hạ theo chính sổ này, nhưng luôn trên cặp khác người giống nhau nhất một biên an toàn.
    fn nguong(mau: &[(&str, VecTo)], muc: &Muc) -> (f64, f64) {
        let khac = mau.iter().enumerate().flat_map(|(i, a)| mau[i + 1..].iter().filter(move |b| a.0 != b.0).map(move |b| do_giong(&a.1, &b.1)));
        let co_the = khac.reduce(f64::max).map_or(muc.co_the, |t| muc.co_the.min(SAN_CO_THE).max(t + BIEN_AN_TOAN));
        (co_the, co_the.max(muc.chac))
    }

    fn khop(&self, vec: &[f32], muc: &Muc) -> (Khop, f64) {
        let mau = self.mau();
        let (co_the, chac) = Self::nguong(&mau, muc);
        let tot = mau.iter().map(|(id, v)| (*id, do_giong(vec, v))).max_by(|a, b| a.1.total_cmp(&b.1));
        let k = match tot {
            Some((id, d)) if d >= co_the => Khop { loai: if d >= chac { "quen" } else { "co_the" }, nguoi_id: Some(id.into()), do_giong: d },
            t => Khop { loai: "la", nguoi_id: None, do_giong: t.map_or(0.0, |t| t.1) },
        };
        (k, co_the)
    }

    fn ten(&self, id: &str) -> Option<&str> {
        self.nguoi.iter().find(|n| n.id == id).map(|n| n.ten.as_str())
    }

    /// Tìm theo mã hoặc theo tên (không phân biệt dấu, hoa thường).
    fn tim(&self, ai: &str) -> Result<String, String> {
        let n = self.nguoi.iter().find(|n| n.id == ai).or_else(|| self.nguoi.iter().find(|n| gon(&n.ten) == gon(ai)));
        n.map(|n| n.id.clone()).ok_or_else(|| "Trong sổ không có người này.".into())
    }

    fn lay_hoac_them(&mut self, ten: &str, luc: f64) -> (String, bool) {
        match self.nguoi.iter().find(|n| gon(&n.ten) == gon(ten)) {
            Some(n) => (n.id.clone(), false),
            None => {
                let n = Nguoi { id: ma_moi(), ten: ten.into(), tao_luc: luc, lan_cuoi: None };
                self.nguoi.push(n.clone());
                (n.id, true)
            }
        }
    }

    fn them_mau(&mut self, id: &str, vec_b64: String, diem_do: Option<f64>, luc: f64) {
        self.mat.push(Mau { id: ma_moi(), nguoi_id: id.into(), vec_b64, diem_do, tao_luc: luc });
        if self.mat.iter().filter(|m| m.nguoi_id == id).count() > TRAN_MAU_MOT_NGUOI
            && let Some(i) = self.mat.iter().position(|m| m.nguoi_id == id)
        {
            self.mat.remove(i);
        }
    }

    pub fn day(&mut self, ten: &str, ds: Vec<Mat>, muc: &Muc, luc: f64) -> Result<Value, String> {
        let [m] = <[Mat; 1]>::try_from(ds).map_err(|ds| match ds.len() {
            0 => "Không thấy khuôn mặt nào trong ảnh.".to_string(),
            n => format!("Ảnh có {n} khuôn mặt; dạy mặt cần ảnh chỉ có một người."),
        })?;
        let vec = m.vec().ok_or("Khuôn mặt mờ quá, hãy dùng ảnh rõ hơn.")?;
        let (k, _) = self.khop(&vec, muc);
        let trung_ten = self.nguoi.iter().find(|n| gon(&n.ten) == gon(ten)).map(|n| n.id.clone());
        if k.loai == "quen" && k.nguoi_id != trung_ten {
            let ai = k.nguoi_id.as_deref().and_then(|id| self.ten(id)).unwrap_or("người khác");
            return Err(format!("Khuôn mặt này đang được nhận là «{ai}»; nếu nhận nhầm thì xoá «{ai}» rồi dạy lại."));
        }
        let (id, moi) = self.lay_hoac_them(ten, luc);
        let trung = self.mau().iter().any(|(n, v)| *n == id && do_giong(v, &vec) >= NGUONG_TRUNG);
        if !trung {
            self.them_mau(&id, m.vector_b64, m.diem_do, luc);
        }
        let so_mau = self.mat.iter().filter(|x| x.nguoi_id == id).count();
        Ok(json!({"ok": true, "nguoi_id": id, "ten": self.ten(&id), "nguoi_moi": moi, "anh_trung": trung, "so_mau": so_mau}))
    }

    pub fn nhan(&mut self, ds: Vec<Mat>, camera: &str, muc: &Muc, luc: f64) -> Vec<Value> {
        // Dịch vụ trả trùng một hộp (cùng vị trí, cùng véc-tơ) thì đó là một mặt, không đếm hai lần.
        let mut da = BTreeSet::new();
        ds.into_iter().filter(|m| da.insert((m.hop.clone(), m.vector_b64.clone()))).map(|m| self.nhan_mot(m, camera, muc, luc)).collect()
    }

    fn nhan_mot(&mut self, m: Mat, camera: &str, muc: &Muc, luc: f64) -> Value {
        let nho = m.nho();
        let Some(vec) = m.vec() else {
            return json!({"loai": "mo", "ten": null, "do_giong": 0.0, "nho": nho, "hop": m.hop});
        };
        let (k, co_the) = self.khop(&vec, muc);
        let ten = k.nguoi_id.as_deref().and_then(|id| self.ten(id)).map(str::to_string);
        if let Some(n) = self.nguoi.iter_mut().find(|n| k.loai == "quen" && Some(&n.id) == k.nguoi_id.as_ref()) {
            n.lan_cuoi = Some(luc);
        }
        let mut loai = k.loai;
        let mut mat_la_id = None;
        if loai == "la" {
            let giong = |c: &MatLa| doc_vec(&c.vec_b64).map_or(0.0, |v| do_giong(&v, &vec));
            let cum = self.mat_la.iter().enumerate().map(|(i, c)| (i, giong(c))).filter(|(_, d)| *d >= co_the.min(muc.co_the)).max_by(|a, b| a.1.total_cmp(&b.1));
            let i = cum.map_or_else(
                || {
                    self.mat_la.push(MatLa { id: ma_moi(), vec_b64: m.vector_b64.clone(), lan_dau: luc, ..MatLa::default() });
                    self.mat_la.len() - 1
                },
                |c| c.0,
            );
            let c = &mut self.mat_la[i];
            c.so_lan += 1;
            c.lan_cuoi = luc;
            if c.bo_qua {
                loai = "bo_qua";
            }
            mat_la_id = Some(c.id.clone());
        }
        let do_giong = lam_tron(k.do_giong);
        if loai != "bo_qua" {
            self.su_kien.push(SuKien {
                id: ma_moi(), ts: luc, camera: camera.into(), loai: loai.into(), nguoi_id: k.nguoi_id, mat_la_id: mat_la_id.clone(), do_giong: Some(do_giong), hop: m.hop.clone(),
            });
        }
        json!({"loai": loai, "ten": ten, "do_giong": do_giong, "nho": nho, "hop": m.hop, "mat_la_id": mat_la_id})
    }

    /// Bỏ mặt lạ quá hạn hoặc quá trần (giữ cụm mới thấy) và sự kiện cũ. Mặt lạ là dữ liệu sinh trắc của người thứ ba.
    pub fn don(&mut self, muc: &Muc, luc: f64) {
        self.mat_la.retain(|c| luc - c.lan_cuoi <= muc.mat_la_giu_giay);
        self.mat_la.sort_by(|a, b| a.lan_cuoi.total_cmp(&b.lan_cuoi));
        self.mat_la.drain(..self.mat_la.len().saturating_sub(muc.mat_la_toi_da));
        self.su_kien.drain(..self.su_kien.len().saturating_sub(TRAN_SU_KIEN));
    }

    pub fn doi_ten(&mut self, ai: &str, ten: &str) -> Result<Value, String> {
        let id = self.tim(ai)?;
        if self.nguoi.iter().any(|n| n.id != id && gon(&n.ten) == gon(ten)) {
            return Err("Tên này đã có người khác dùng.".into());
        }
        self.nguoi.iter_mut().filter(|n| n.id == id).for_each(|n| n.ten = ten.into());
        Ok(json!({"ok": true, "nguoi_id": id, "ten": ten}))
    }

    pub fn dat_ten_mat_la(&mut self, ma: &str, ten: &str, luc: f64) -> Result<Value, String> {
        let i = self.mat_la.iter().position(|c| c.id == ma).ok_or("Không có khuôn mặt lạ này (có thể đã quá hạn giữ).")?;
        let cum = self.mat_la.remove(i);
        let (id, _) = self.lay_hoac_them(ten, luc);
        self.them_mau(&id, cum.vec_b64, None, luc);
        for e in self.su_kien.iter_mut().filter(|e| e.mat_la_id.as_deref() == Some(ma)) {
            (e.nguoi_id, e.mat_la_id, e.loai, e.do_giong) = (Some(id.clone()), None, "dat_ten".into(), None);
        }
        Ok(json!({"ok": true, "nguoi_id": id, "ten": self.ten(&id)}))
    }

    pub fn bo_qua(&mut self, ma: &str) -> Result<Value, String> {
        let c = self.mat_la.iter_mut().find(|c| c.id == ma).ok_or("Không có khuôn mặt lạ này (có thể đã quá hạn giữ).")?;
        c.bo_qua = true;
        Ok(json!({"ok": true}))
    }

    pub fn xoa_nguoi(&mut self, ai: &str) -> Result<Value, String> {
        let id = self.tim(ai)?;
        self.nguoi.retain(|n| n.id != id);
        self.mat.retain(|m| m.nguoi_id != id);
        self.su_kien.retain(|e| e.nguoi_id.as_ref() != Some(&id));
        Ok(json!({"ok": true}))
    }

    /// Mã để trống là xoá mọi khuôn mặt lạ.
    pub fn xoa_mat_la(&mut self, ma: &str) -> Result<Value, String> {
        let xoa: BTreeSet<String> = self.mat_la.iter().filter(|c| ma.is_empty() || c.id == ma).map(|c| c.id.clone()).collect();
        if xoa.is_empty() && !ma.is_empty() {
            return Err("Không có khuôn mặt lạ này (có thể đã quá hạn giữ).".into());
        }
        self.mat_la.retain(|c| !xoa.contains(&c.id));
        self.su_kien.iter_mut().filter(|e| e.mat_la_id.as_ref().is_some_and(|m| xoa.contains(m))).for_each(|e| e.mat_la_id = None);
        Ok(json!({"ok": true, "da_xoa": xoa.len()}))
    }

    pub fn xem_nguoi(&self) -> Value {
        let mau = |id: &str| self.mat.iter().filter(|m| m.nguoi_id == id).count();
        self.nguoi.iter().map(|n| json!({"nguoi_id": n.id, "ten": n.ten, "so_mau": mau(&n.id), "lan_cuoi": n.lan_cuoi})).collect()
    }

    pub fn xem_mat_la(&self) -> Value {
        let ds = self.mat_la.iter().rev().filter(|c| !c.bo_qua);
        ds.map(|c| json!({"mat_la_id": c.id, "so_lan": c.so_lan, "lan_dau": c.lan_dau, "lan_cuoi": c.lan_cuoi})).collect()
    }

    pub fn xem_su_kien(&self) -> Value {
        let ten = |e: &SuKien| e.nguoi_id.as_deref().and_then(|id| self.ten(id));
        let ds = self.su_kien.iter().rev().take(50);
        ds.map(|e| json!({"luc": e.ts, "camera": e.camera, "loai": e.loai, "ten": ten(e), "do_giong": e.do_giong, "mat_la_id": e.mat_la_id})).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MUC: Muc = Muc { co_the: 40.0, chac: 55.0, mat_la_toi_da: 2, mat_la_giu_giay: 100.0 };

    /// Véc-tơ đơn vị nghiêng khỏi trục `truc` sao cho độ giống với trục đó đúng bằng `giong`; phần còn lại nằm ở trục `phu`.
    fn mat(truc: usize, giong: f32, phu: usize) -> Mat {
        let mut v = vec![0f32; CHIEU];
        v[truc] = giong / 100.0;
        v[phu] = (1.0 - v[truc] * v[truc]).sqrt();
        // Dịch vụ trả véc-tơ chưa chắc đã chuẩn hoá.
        let tho: Vec<u8> = v.iter().flat_map(|x| (x * 7.0).to_le_bytes()).collect();
        Mat { hop: vec![0, 0, 100, 100], diem_do: Some(0.9), vector_b64: STANDARD.encode(tho), net: 50.0 }
    }

    fn loai(so: &mut So, m: Mat, luc: f64) -> (String, Value) {
        let v = so.nhan(vec![m], "cam", &MUC, luc).remove(0);
        (v["loai"].as_str().unwrap_or("").to_string(), v)
    }

    #[test]
    fn day_roi_nhan_dung_nguoi_theo_nguong() {
        let mut so = So::default();
        so.day("Bà Nội", vec![mat(0, 100.0, 1)], &MUC, 1.0).expect("dạy");
        assert_eq!(loai(&mut so, mat(0, 60.0, 2), 2.0).0, "quen");
        let (l, v) = loai(&mut so, mat(0, 45.0, 3), 2.0);
        assert_eq!((l.as_str(), v["ten"].as_str(), v["do_giong"].as_f64()), ("co_the", Some("Bà Nội"), Some(45.0)));
        let (l, v) = loai(&mut so, mat(0, 39.0, 4), 2.0);
        assert_eq!((l.as_str(), &v["ten"]), ("la", &Value::Null));
        // Có người thứ hai khác hẳn: ngưỡng «có thể» tự hạ xuống sàn 30.
        so.day("Ông", vec![mat(9, 100.0, 1)], &MUC, 1.0).expect("dạy");
        assert_eq!(loai(&mut so, mat(0, 39.0, 5), 2.0).0, "co_the");
        assert_eq!(loai(&mut so, mat(0, 29.0, 6), 2.0).0, "la");
    }

    #[test]
    fn khong_nhan_quen_duoi_bien_an_toan_cua_so() {
        let mut so = So::default();
        so.day("Mẫu 1", vec![mat(0, 100.0, 1)], &MUC, 1.0).expect("dạy");
        so.day("Mẫu 2", vec![mat(0, 52.0, 1)], &MUC, 2.0).expect("dạy");
        assert_eq!(loai(&mut so, mat(0, 56.0, 2), 3.0).0, "la");
        assert!(so.xem_nguoi()[0]["lan_cuoi"].is_null());
        assert_eq!(loai(&mut so, mat(0, 59.0, 2), 4.0).0, "quen");
        assert_eq!(so.xem_nguoi()[0]["lan_cuoi"], 4.0);
    }

    #[test]
    fn bien_an_toan_cua_so_khong_tach_cum_la_da_bo_qua() {
        let mut so = So::default();
        so.day("Mẫu 1", vec![mat(0, 100.0, 1)], &MUC, 1.0).expect("dạy");
        so.day("Mẫu 2", vec![mat(0, 52.0, 1)], &MUC, 1.0).expect("dạy");
        let (_, v) = loai(&mut so, mat(5, 100.0, 6), 2.0);
        so.bo_qua(v["mat_la_id"].as_str().expect("mã")).expect("bỏ qua");
        assert_eq!(loai(&mut so, mat(5, 55.0, 7), 3.0).0, "bo_qua");
    }

    #[test]
    fn day_tu_choi_anh_xau_va_nguoi_da_co_ten_khac() {
        let mut so = So::default();
        let mo = Mat { net: 9.9, ..mat(0, 100.0, 1) };
        let hong = Mat { vector_b64: STANDARD.encode([0xFF; CHIEU * 4]), ..mat(0, 100.0, 1) };
        for (ds, mong) in [(vec![], "Không thấy"), (vec![mat(0, 1.0, 1), mat(1, 1.0, 2)], "2 khuôn mặt"), (vec![mo], "mờ"), (vec![hong], "mờ")] {
            assert!(so.day("A", ds, &MUC, 1.0).expect_err("phải từ chối").contains(mong), "{mong}");
        }
        assert!(so == So::default());
        so.day("Bố", vec![mat(0, 100.0, 1)], &MUC, 1.0).expect("dạy");
        assert!(so.day("Mẹ", vec![mat(0, 70.0, 2)], &MUC, 1.0).expect_err("trùng mặt").contains("«Bố»"));
        // Cùng tên viết không dấu là cùng người; ảnh gần như y hệt thì không giữ thêm.
        assert_eq!(so.day("bo", vec![mat(0, 95.0, 2)], &MUC, 1.0).expect("dạy")["anh_trung"], true);
        assert_eq!(so.day("BỐ", vec![mat(0, 70.0, 2)], &MUC, 1.0).expect("dạy")["so_mau"], 2);
        assert_eq!(so.nguoi.len(), 1);
        for i in 10..40 {
            so.day("Bố", vec![mat(0, 70.0, i)], &MUC, 1.0).expect("dạy");
        }
        assert_eq!(so.mat.len(), TRAN_MAU_MOT_NGUOI);
    }

    #[test]
    fn nguoi_la_duoc_gom_dat_ten_bo_qua_va_het_han() {
        let mut so = So::default();
        let (_, v) = loai(&mut so, mat(0, 100.0, 1), 1.0);
        let ma = v["mat_la_id"].as_str().expect("mã").to_string();
        assert_eq!(loai(&mut so, mat(0, 80.0, 2), 2.0).1["mat_la_id"], ma.as_str());
        assert_eq!(so.xem_mat_la()[0]["so_lan"], 2);
        // Đặt tên: sự kiện cũ cũng đổi sang người đó, và lần sau nhận ra.
        so.dat_ten_mat_la(&ma, "Cô Lan", 3.0).expect("đặt tên");
        assert!(so.xem_su_kien().as_array().expect("mảng").iter().all(|e| e["ten"] == "Cô Lan" && e["mat_la_id"].is_null()));
        assert_eq!(loai(&mut so, mat(0, 80.0, 3), 4.0).0, "quen");
        // Bỏ qua rồi thì không báo lại thành người lạ mới.
        let ma = loai(&mut so, mat(5, 100.0, 6), 5.0).1["mat_la_id"].as_str().expect("mã").to_string();
        so.bo_qua(&ma).expect("bỏ qua");
        let truoc = so.su_kien.len();
        assert_eq!(loai(&mut so, mat(5, 80.0, 7), 6.0).0, "bo_qua");
        assert_eq!((so.mat_la.len(), so.so_mat_la(), so.su_kien.len()), (1, 0, truoc));
        // Trần 2 cụm giữ cụm mới thấy; quá hạn thì mất.
        for (i, truc) in [20, 21, 22].into_iter().enumerate() {
            loai(&mut so, mat(truc, 100.0, 1), 10.0 + i as f64);
        }
        so.don(&MUC, 13.0);
        assert_eq!(so.mat_la.iter().map(|c| c.lan_cuoi).collect::<Vec<_>>(), [11.0, 12.0]);
        so.don(&MUC, 111.5);
        assert_eq!(so.mat_la.len(), 1);
    }

    #[test]
    fn hop_trung_trong_mot_anh_chi_dem_mot_lan() {
        let mut so = So::default();
        let ds = so.nhan(vec![mat(0, 100.0, 1), mat(0, 100.0, 1)], "cam", &MUC, 1.0);
        assert_eq!(ds.len(), 1);
        assert_eq!(so.xem_mat_la()[0]["so_lan"], 1);
        assert_eq!(so.su_kien.len(), 1);
    }

    #[test]
    fn dat_ten_thu_cong_khong_mang_diem_doi_chieu_cu() {
        let mut so = So::default();
        so.day("Mẫu 1", vec![mat(0, 100.0, 1)], &MUC, 1.0).expect("dạy");
        let (_, v) = loai(&mut so, mat(0, 25.0, 2), 2.0);
        assert_eq!(v["do_giong"], 25.0);
        so.dat_ten_mat_la(v["mat_la_id"].as_str().expect("mã"), "Mẫu 2", 3.0).expect("đặt tên");
        let su_kien = so.xem_su_kien();
        assert_eq!(su_kien[0]["loai"], "dat_ten");
        assert_eq!(su_kien[0]["ten"], "Mẫu 2");
        assert!(su_kien[0]["do_giong"].is_null());
        loai(&mut so, mat(0, 25.0, 2), 4.0);
        let su_kien = so.xem_su_kien();
        assert_eq!(su_kien[0]["loai"], "quen");
        assert_eq!(su_kien[0]["do_giong"], 100.0);
    }

    #[test]
    fn xoa_nguoi_la_het_dau_vet() {
        let mut so = So::default();
        so.day("Bố", vec![mat(0, 100.0, 1)], &MUC, 1.0).expect("dạy");
        so.day("Mẹ", vec![mat(3, 100.0, 1)], &MUC, 1.0).expect("dạy");
        loai(&mut so, mat(0, 80.0, 2), 2.0);
        assert!(so.xoa_nguoi("Dì").is_err());
        assert!(so.doi_ten("Bố", "me").is_err());
        let id = so.tim("bo").expect("có");
        so.xoa_nguoi("bo").expect("xoá");
        let tho = serde_json::to_string(&so).expect("JSON");
        assert!(!tho.contains(&id) && !tho.contains("Bố") && tho.contains("Mẹ"), "{}", tho.len());
    }

    #[test]
    fn doc_duoc_so_cua_ban_python() {
        let cu = json!({"nguoi": [{"id": "a1", "ten": "Bố", "tao_luc": 1.5, "lan_cuoi": null}],
            "mat": [{"id": "m1", "nguoi_id": "a1", "vec_b64": mat(0, 100.0, 1).vector_b64, "diem_do": 0.8, "tao_luc": 1.5}],
            "mat_la": [{"id": "c1", "vec_b64": "", "so_lan": 1, "lan_dau": 1.0, "lan_cuoi": 1.0, "da_hoi": 0, "bo_qua": false}],
            "su_kien": [{"id": "s1", "ts": 1.0, "camera": "", "loai": "quen", "nguoi_id": "a1", "mat_la_id": null, "do_giong": 80.0, "hop": [1, 2, 3, 4], "vec_b64": "AAAA"}]});
        let mut so: So = serde_json::from_value(cu).expect("đọc");
        assert_eq!(loai(&mut so, mat(0, 90.0, 2), 2.0).0, "quen");
        assert!(!serde_json::to_string(&so.su_kien).expect("JSON").contains("AAAA"));
    }
}
