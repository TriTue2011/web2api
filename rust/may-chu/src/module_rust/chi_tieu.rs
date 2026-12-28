//! chitieu — sổ chi tiêu theo hũ, mỗi người một sổ (bản Rust của `modules/chitieu`). Không dùng mạng.
//!
//! Dùng tiếp tệp `du_lieu/chi-tieu/chi_tieu.db` của bản Python. Sổ được chọn theo mã người gọi do lõi đưa vào, không bao giờ theo
//! tham số, nên không ai (kể cả quản trị) xem hay sửa được sổ của người khác.
//!
//! Khác bản Python, có chủ ý:
//! - mỗi hành động là một giao dịch: hai khoản ghi cùng lúc không thể cùng lọt qua cổng «vượt tổng»;
//! - ghi được khoản chi của ngày đã qua (`ngay`), khoản đó vào đúng kỳ của nó;
//! - lịch sử dài thì trả 300 khoản mới nhất kèm tổng số, và tổng tiền của cả kỳ;
//! - cảnh báo tổng ngân sách theo đúng các ngưỡng đã đặt, bản cũ chỉ báo ở ngưỡng cao nhất.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Datelike, Days, Months, NaiveDate, SecondsFormat, Utc};
use rusqlite::types::ValueRef;
use rusqlite::{Connection, ErrorCode, OptionalExtension, Params, Transaction, TransactionBehavior, params};
use serde_json::{Map, Value, json};

use super::{BoiCanh, BoxFuture, ModuleRust, sach};
use crate::quan_tri::thiet_bi::NguonThucThe;
use crate::quan_tri::tien_ich::{bo_dau, tao_thu_muc_rieng};

const TIEN_TOI_DA: i64 = 1_000_000_000_000;
const LICH_SU_TOI_DA: usize = 300;
const NHA: chrono_tz::Tz = chrono_tz::Asia::Ho_Chi_Minh;

const LUOC_DO: &str = "
CREATE TABLE IF NOT EXISTS so (id INTEGER PRIMARY KEY AUTOINCREMENT, ten TEXT NOT NULL, chu TEXT, luong INTEGER NOT NULL DEFAULT 10000000,
    ngay_bat_dau INTEGER NOT NULL DEFAULT 1, nguong TEXT NOT NULL DEFAULT '[0.65, 0.8, 1.0]', tao_luc TEXT NOT NULL);
CREATE UNIQUE INDEX IF NOT EXISTS so_chu ON so (chu) WHERE chu IS NOT NULL;
CREATE TABLE IF NOT EXISTS hu (id INTEGER PRIMARY KEY AUTOINCREMENT, so_id INTEGER NOT NULL REFERENCES so(id) ON DELETE CASCADE,
    ten TEXT NOT NULL, ty_le REAL NOT NULL DEFAULT 0, thu_tu INTEGER NOT NULL DEFAULT 0, thu_tu_bu INTEGER NOT NULL DEFAULT 0,
    thu_tu_dac_biet INTEGER NOT NULL DEFAULT 0, an INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS chi_tieu (id INTEGER PRIMARY KEY AUTOINCREMENT, so_id INTEGER NOT NULL, hu_id INTEGER NOT NULL,
    so_tien INTEGER NOT NULL, ghi_chu TEXT NOT NULL DEFAULT '', nguon TEXT NOT NULL DEFAULT 'chat', thoi_gian TEXT NOT NULL,
    thang TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS chi_tieu_so_thang ON chi_tieu (so_id, thang);
CREATE TABLE IF NOT EXISTS thu_nhap_them (id INTEGER PRIMARY KEY AUTOINCREMENT, so_id INTEGER NOT NULL, mo_ta TEXT NOT NULL DEFAULT '',
    so_tien INTEGER NOT NULL, thoi_gian TEXT NOT NULL, thang TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS chi_phi_dac_biet (id INTEGER PRIMARY KEY AUTOINCREMENT, so_id INTEGER NOT NULL, mo_ta TEXT NOT NULL,
    so_tien INTEGER NOT NULL, thoi_gian TEXT NOT NULL, thang TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS cong_ty (id INTEGER PRIMARY KEY AUTOINCREMENT, so_id INTEGER NOT NULL,
    loai TEXT NOT NULL CHECK (loai IN ('tam_ung', 'chi')), so_tien INTEGER NOT NULL, mo_ta TEXT NOT NULL, thoi_gian TEXT NOT NULL,
    giai_chi_id INTEGER);
CREATE TABLE IF NOT EXISTS giai_chi (id INTEGER PRIMARY KEY AUTOINCREMENT, so_id INTEGER NOT NULL, thoi_gian TEXT NOT NULL,
    tong_tam_ung INTEGER NOT NULL, tong_chi INTEGER NOT NULL, so_du INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS canh_bao_da_gui (so_id INTEGER NOT NULL, thang TEXT NOT NULL, khoa TEXT NOT NULL, nguong REAL NOT NULL,
    thoi_gian TEXT NOT NULL, PRIMARY KEY (so_id, thang, khoa, nguong));
CREATE TABLE IF NOT EXISTS chia_se (id INTEGER PRIMARY KEY AUTOINCREMENT, chu TEXT NOT NULL, khach TEXT NOT NULL,
    trang_thai TEXT NOT NULL CHECK (trang_thai IN ('cho', 'dang', 'da_roi')), tao_luc TEXT NOT NULL, cap_nhat TEXT NOT NULL,
    ma TEXT);
CREATE UNIQUE INDEX IF NOT EXISTS chia_se_chu_dang ON chia_se (chu) WHERE trang_thai = 'dang';
CREATE UNIQUE INDEX IF NOT EXISTS chia_se_khach_dang ON chia_se (khach) WHERE trang_thai = 'dang';
DROP INDEX IF EXISTS chia_se_chu_cho;
DROP INDEX IF EXISTS chia_se_khach_cho;
CREATE UNIQUE INDEX IF NOT EXISTS chia_se_cap_cho ON chia_se (chu, khach) WHERE trang_thai = 'cho';
CREATE TABLE IF NOT EXISTS xac_nhan_vuot (nguoi TEXT NOT NULL, khoa TEXT NOT NULL, so_id INTEGER NOT NULL,
    tao_luc TEXT NOT NULL, PRIMARY KEY (nguoi, khoa));
";

/// Hũ của sổ mới: tên, tỷ lệ %, thứ tự bị rút bù, thứ tự hứng chi phí đặc biệt. Người dùng sửa, thêm, xoá tự do.
const HU_MAU: [(&str, f64, i64, i64); 6] = [
    ("Thiết Yếu", 55.0, 5, 0),
    ("Gia Đình & Cho Đi", 5.0, 4, 0),
    ("Học Tập", 10.0, 3, 0),
    ("Dự Phòng & Tiết Kiệm", 10.0, 2, 1),
    ("Hưởng Thụ", 10.0, 1, 2),
    ("Tự Do Tài Chính", 10.0, 6, 0),
];

struct ChiTieu {
    id: String,
    tien_to: String,
    tep: PathBuf,
}

pub(super) fn dung(bc: &BoiCanh<'_>) -> Result<Arc<dyn ModuleRust>, String> {
    // Tên thư mục theo bản Python.
    let tep = bc.thu_muc.with_file_name("chi-tieu").join("chi_tieu.db");
    Ok(Arc::new(ChiTieu { id: bc.id.into(), tien_to: bc.tien_to.into(), tep }))
}

enum Loi {
    /// Câu nói cho người dùng.
    Cau(String),
    Kho(rusqlite::Error),
}

impl From<rusqlite::Error> for Loi {
    fn from(e: rusqlite::Error) -> Self {
        Self::Kho(e)
    }
}

impl Loi {
    fn cau(self) -> String {
        match self {
            Self::Cau(c) => c,
            Self::Kho(e) => {
                tracing::error!(loi = %e, "chitieu: lỗi kho dữ liệu");
                match e.sqlite_error_code() {
                    Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt) => {
                        "Tệp sổ chi tiêu bị hỏng. Tệp được giữ nguyên, hãy khôi phục từ bản sao lưu.".into()
                    }
                    Some(ErrorCode::DiskFull) => "Ổ đĩa đã đầy nên chưa ghi được sổ.".into(),
                    _ => "Chưa đọc hoặc ghi được sổ chi tiêu, thử lại sau.".into(),
                }
            }
        }
    }
}

type Kq<T> = Result<T, Loi>;

fn hong<T>(c: impl Into<String>) -> Kq<T> {
    Err(Loi::Cau(c.into()))
}

/// 1234567 → «1.234.567 đ».
fn dong(n: i64) -> String {
    let so = n.unsigned_abs().to_string();
    let mut ra = String::from(if n < 0 { "-" } else { "" });
    for (i, c) in so.chars().enumerate() {
        if i > 0 && (so.len() - i).is_multiple_of(3) {
            ra.push('.');
        }
        ra.push(c);
    }
    ra + " đ"
}

fn tron(x: f64, le: i32) -> f64 {
    let m = 10_f64.powi(le);
    (x * m).round() / m
}

/// Tiền luôn là số nguyên đồng; mô hình hay gửi `50000.0`.
fn tien(v: &Value, ten: &str) -> Kq<i64> {
    let n = v.as_i64().or_else(|| v.as_f64().filter(|f| f.fract() == 0.0 && f.abs() < 1e15).map(|f| f as i64));
    n.filter(|n| (1..=TIEN_TOI_DA).contains(n)).map_or_else(|| hong(format!("{ten} phải là số tiền nguyên, từ 1 đồng tới 1.000 tỷ.")), Ok)
}

fn chu(v: &Value, ten: &str, dai: usize, bat_buoc: bool) -> Kq<String> {
    let s = v.as_str().unwrap_or("").trim();
    if bat_buoc && s.is_empty() {
        return hong(format!("{ten} không được để trống."));
    }
    if s.chars().count() > dai {
        return hong(format!("{ten} quá dài (tối đa {dai} ký tự)."));
    }
    Ok(s.to_string())
}

fn khong_dau(s: &str) -> String {
    bo_dau(&s.to_lowercase()).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Kỳ chứa một ngày, đặt tên theo tháng mà kỳ bắt đầu.
fn nhan_ky(d: NaiveDate, ngay_bd: u32) -> String {
    let d = if d.day() >= ngay_bd { d } else { d.checked_sub_months(Months::new(1)).unwrap_or(d) };
    d.format("%Y-%m").to_string()
}

fn lui_ky(ky: &str, lui: u32) -> Option<String> {
    let d = NaiveDate::parse_from_str(&format!("{ky}-01"), "%Y-%m-%d").ok()?;
    Some(d.checked_sub_months(Months::new(lui))?.format("%Y-%m").to_string())
}

/// Các dòng của một câu truy vấn thành đối tượng JSON theo tên cột.
fn cac_dong(tx: &Transaction<'_>, sql: &str, p: impl Params) -> Kq<Vec<Value>> {
    let mut st = tx.prepare(sql)?;
    let cot: Vec<String> = st.column_names().into_iter().map(String::from).collect();
    let ds = st.query_map(p, |r| {
        let mut m = Map::new();
        for (i, c) in cot.iter().enumerate() {
            let v = match r.get_ref(i)? {
                ValueRef::Integer(n) => json!(n),
                ValueRef::Real(f) => json!(f),
                ValueRef::Text(t) => json!(String::from_utf8_lossy(t)),
                ValueRef::Null | ValueRef::Blob(_) => Value::Null,
            };
            m.insert(c.clone(), v);
        }
        Ok(Value::Object(m))
    })?;
    Ok(ds.collect::<Result<_, _>>()?)
}

struct Hu {
    id: i64,
    ten: String,
    ty_le: f64,
    thu_tu: i64,
    thu_tu_bu: i64,
    thu_tu_dac_biet: i64,
}

/// Tình hình một hũ trong kỳ, xếp cùng thứ tự với danh sách hũ.
#[derive(Default, Clone)]
struct HuKy {
    /// Hạn mức sau khi trừ chi phí đặc biệt, trước khi bù qua lại giữa các hũ.
    han_muc: i64,
    da_chi: i64,
    duoc_bu: i64,
    da_nhuong: i64,
    /// (vị trí hũ nhường, số tiền)
    bu_tu: Vec<(usize, i64)>,
}

impl HuKy {
    fn hieu_luc(&self) -> i64 {
        self.han_muc - self.da_nhuong + self.duoc_bu
    }

    fn phan_tram(&self) -> f64 {
        match self.hieu_luc() {
            0 if self.da_chi > 0 || self.da_nhuong > 0 => 100.0,
            0 => 0.0,
            h => tron(self.da_chi as f64 / h as f64 * 100.0, 1),
        }
    }

    fn cham(&self, ty_le: f64) -> bool {
        self.da_chi > 0 && self.da_chi as f64 >= self.han_muc as f64 * ty_le
    }
}

/// Trừ chi phí đặc biệt vào các hũ hứng, phần thiếu và phần các hũ chi quá thì rút từ hũ còn dư theo thứ tự bù.
/// Trả (tình hình từng hũ, chi phí đặc biệt vượt các hũ hứng, phần trong đó vẫn chưa có chỗ bù).
fn chia_hu(hu: &[Hu], thu_nhap: i64, dac_biet: i64, da_chi: impl Fn(i64) -> i64) -> (Vec<HuKy>, i64, i64) {
    let mut ds: Vec<HuKy> = hu
        .iter()
        .map(|h| HuKy { han_muc: (thu_nhap as f64 * h.ty_le / 100.0).round_ties_even() as i64, da_chi: da_chi(h.id), ..HuKy::default() })
        .collect();
    let xep = |khoa: &dyn Fn(&Hu) -> (i64, i64)| {
        let mut v: Vec<usize> = (0..hu.len()).collect();
        v.sort_by_key(|i| khoa(&hu[*i]));
        v
    };
    let mut thieu = dac_biet;
    for i in xep(&|h| (h.thu_tu_dac_biet, 0)).into_iter().filter(|i| hu[*i].thu_tu_dac_biet > 0) {
        let tru = ds[i].han_muc.min(thieu);
        ds[i].han_muc -= tru;
        thieu -= tru;
    }
    let thu_tu = xep(&|h| (h.thu_tu_bu, h.thu_tu));
    let rut = |ds: &mut Vec<HuKy>, mut can: i64| {
        let mut lay = Vec::new();
        for i in &thu_tu {
            let l = (ds[*i].han_muc - ds[*i].da_chi - ds[*i].da_nhuong).max(0).min(can);
            if l > 0 {
                ds[*i].da_nhuong += l;
                can -= l;
                lay.push((*i, l));
            }
        }
        (lay, can)
    };
    let chua_bu = rut(&mut ds, thieu).1;
    for i in 0..ds.len() {
        let am = ds[i].da_chi - ds[i].han_muc;
        if am > 0 {
            let (lay, con) = rut(&mut ds, am);
            (ds[i].bu_tu, ds[i].duoc_bu) = (lay, am - con);
        }
    }
    (ds, thieu, chua_bu)
}

struct NganSach {
    ky: String,
    hu: Vec<Hu>,
    ds: Vec<HuKy>,
    thu_nhap: i64,
    dac_biet: i64,
    dac_biet_thieu: i64,
    dac_biet_chua_bu: i64,
    tong: i64,
    da_chi: i64,
}

impl NganSach {
    fn con_lai(&self) -> i64 {
        self.tong - self.da_chi
    }

    fn ty_le(&self) -> f64 {
        match self.tong {
            t if t > 0 => self.da_chi as f64 / t as f64,
            0 if self.da_chi == 0 => 0.0,
            _ => 1.0,
        }
    }

    fn bu_tu(&self, x: &HuKy) -> Vec<Value> {
        x.bu_tu.iter().map(|(i, n)| json!({"ten": self.hu[*i].ten, "so_tien": n})).collect()
    }
}

/// Sổ đang mở của đúng một người, trong một giao dịch.
struct So<'a> {
    tx: &'a Transaction<'a>,
    /// Danh tính người thực hiện, tách khỏi khóa sổ hiệu lực `id`.
    nguoi: String,
    id: i64,
    ten: String,
    luong: i64,
    ngay_bd: u32,
    nguong: Vec<f64>,
    bay_gio: DateTime<chrono_tz::Tz>,
}

impl<'a> So<'a> {
    fn mo(tx: &'a Transaction<'a>, nguoi: &str) -> Kq<Self> {
        let bay_gio = Utc::now().with_timezone(&NHA);
        tao_so_neu_chua(tx, nguoi, &bay_gio)?;
        // Người nhận lời mở sổ của chủ; mọi truy vấn nghiệp vụ vẫn theo đúng một so_id này.
        let chu_so: String = tx
            .query_row(
                "SELECT chu FROM chia_se WHERE khach=?1 AND trang_thai='dang'",
                [nguoi],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or_else(|| nguoi.to_string());
        tao_so_neu_chua(tx, &chu_so, &bay_gio)?;
        let so = tx.query_row("SELECT id, ten, luong, ngay_bat_dau, nguong FROM so WHERE chu=?1", [&chu_so], |r| {
            Ok(Self {
                tx,
                nguoi: nguoi.to_string(),
                id: r.get(0)?,
                ten: r.get(1)?,
                luong: r.get(2)?,
                ngay_bd: r.get::<_, i64>(3)?.clamp(1, 28) as u32,
                nguong: serde_json::from_str(&r.get::<_, String>(4)?).unwrap_or_default(),
                bay_gio,
            })
        })?;
        Ok(so)
    }

    fn luc(&self) -> String {
        self.bay_gio.to_rfc3339_opts(SecondsFormat::Secs, false)
    }

    fn hom_nay(&self) -> NaiveDate {
        self.bay_gio.date_naive()
    }

    fn ky_nay(&self) -> String {
        nhan_ky(self.hom_nay(), self.ngay_bd)
    }

    /// Kỳ nêu trong tham số `thang`, bỏ trống là kỳ hiện tại.
    fn ky(&self, ts: &Map<String, Value>) -> Kq<String> {
        match ts.get("thang").and_then(Value::as_str).map_or("", str::trim) {
            "" => Ok(self.ky_nay()),
            k if k.len() == 7 && lui_ky(k, 0).is_some() => Ok(k.into()),
            _ => hong("Kỳ phải có dạng YYYY-MM."),
        }
    }

    /// Lúc và kỳ của khoản chi: `ngay` đã qua, hoặc bây giờ.
    fn luc_chi(&self, ts: &Map<String, Value>) -> Kq<(String, String)> {
        let Some(n) = ts.get("ngay").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty()) else {
            return Ok((self.luc(), self.ky_nay()));
        };
        let nay = self.hom_nay();
        let som_nhat = nay.checked_sub_days(Days::new(366)).unwrap_or(nay);
        match NaiveDate::parse_from_str(n, "%Y-%m-%d") {
            Ok(d) if d == nay => Ok((self.luc(), self.ky_nay())),
            Ok(d) if d < nay && d >= som_nhat => Ok((format!("{d}T12:00:00+07:00"), nhan_ky(d, self.ngay_bd))),
            _ => hong("Ngày phải có dạng YYYY-MM-DD, không ở tương lai và không quá một năm trước."),
        }
    }

    fn ds_hu(&self) -> Kq<Vec<Hu>> {
        let mut st = self.tx.prepare("SELECT id, ten, ty_le, thu_tu, thu_tu_bu, thu_tu_dac_biet FROM hu WHERE so_id=?1 AND an=0 ORDER BY thu_tu, id")?;
        let ds = st.query_map([self.id], |r| {
            Ok(Hu { id: r.get(0)?, ten: r.get(1)?, ty_le: r.get(2)?, thu_tu: r.get(3)?, thu_tu_bu: r.get(4)?, thu_tu_dac_biet: r.get(5)? })
        })?;
        Ok(ds.collect::<Result<_, _>>()?)
    }

    /// Hũ theo mã hoặc theo tên không dấu; tên gõ thiếu thì chỉ nhận khi chỉ khớp một hũ.
    fn tim_hu(&self, v: &Value) -> Kq<Hu> {
        let mut ds = self.ds_hu()?;
        let s = v.as_str().map_or_else(|| v.to_string(), |s| s.trim().to_string());
        if let Some(i) = s.parse::<i64>().ok().and_then(|n| ds.iter().position(|h| h.id == n)) {
            return Ok(ds.swap_remove(i));
        }
        let can = khong_dau(&s);
        let khop = |f: &dyn Fn(&str) -> bool| -> Vec<usize> { (0..ds.len()).filter(|i| f(&khong_dau(&ds[*i].ten))).collect() };
        let mut trung = khop(&|t| t == can);
        if trung.is_empty() && !can.is_empty() {
            trung = khop(&|t| t.contains(&can));
        }
        match trung.as_slice() {
            [i] => Ok(ds.swap_remove(*i)),
            _ => {
                let ten: Vec<&str> = ds.iter().map(|h| h.ten.as_str()).collect();
                hong(format!("Không rõ hũ «{}». Các hũ: {}.", sach(&s, 60), ten.join("; ")))
            }
        }
    }

    fn tong(&self, bang: Bang, ky: &str) -> Kq<i64> {
        let sql = format!("SELECT COALESCE(SUM(so_tien), 0) FROM {} WHERE so_id=?1 AND thang=?2", bang.ten());
        Ok(self.tx.query_row(&sql, params![self.id, ky], |r| r.get(0))?)
    }

    fn chi_theo_hu(&self, ky: &str) -> Kq<BTreeMap<i64, i64>> {
        let mut st = self.tx.prepare("SELECT hu_id, SUM(so_tien) FROM chi_tieu WHERE so_id=?1 AND thang=?2 GROUP BY hu_id")?;
        let ds = st.query_map(params![self.id, ky], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(ds.collect::<Result<_, _>>()?)
    }

    fn thu_nhap(&self, ky: &str) -> Kq<i64> {
        Ok(self.luong + self.tong(Bang::ThuNhapThem, ky)?)
    }

    fn tinh(&self, ky: &str) -> Kq<NganSach> {
        let hu = self.ds_hu()?;
        let (thu_nhap, dac_biet, chi) = (self.thu_nhap(ky)?, self.tong(Bang::ChiPhiDacBiet, ky)?, self.chi_theo_hu(ky)?);
        let (ds, thieu, chua_bu) = chia_hu(&hu, thu_nhap, dac_biet, |id| chi.get(&id).copied().unwrap_or(0));
        Ok(NganSach {
            ky: ky.into(),
            tong: ds.iter().map(|d| d.han_muc).sum::<i64>() - thieu,
            // Khoản chi của hũ đã xoá vẫn là tiền đã tiêu.
            da_chi: chi.values().sum(),
            hu,
            ds,
            thu_nhap,
            dac_biet,
            dac_biet_thieu: thieu,
            dac_biet_chua_bu: chua_bu,
        })
    }

    /// Số ngày còn lại của kỳ hiện tại và ngày bắt đầu kỳ sau.
    fn con_ngay(&self) -> (i64, NaiveDate) {
        let nay = self.hom_nay();
        let dau = nay.with_day(self.ngay_bd).unwrap_or(nay);
        let sau = if nay < dau { dau } else { dau.checked_add_months(Months::new(1)).unwrap_or(dau) };
        ((sau - nay).num_days().max(1), sau)
    }

    /// Các mục nói về phần còn lại của kỳ; kỳ đã qua thì không có.
    fn them_thong_tin_ky(&self, ra: &mut Value, n: &NganSach) {
        ra["tong_con_lai"] = json!(n.con_lai());
        if n.ky == self.ky_nay() {
            let (ngay, sau) = self.con_ngay();
            ra["so_ngay_con_lai"] = json!(ngay);
            ra["ngay_bat_dau_ky_sau"] = json!(sau.to_string());
            ra["trung_binh_moi_ngay_con_lai"] = json!(n.con_lai().max(0) / ngay);
        }
    }

    fn canh_bao(&self, n: &NganSach) -> Vec<String> {
        let mut ra = Vec::new();
        let thap_nhat = self.nguong.iter().copied().fold(f64::INFINITY, f64::min);
        for (h, x) in n.hu.iter().zip(&n.ds).filter(|(_, x)| x.cham(thap_nhat)) {
            let bu = if x.duoc_bu > 0 { format!(" Đã tự bù {} từ hũ khác.", dong(x.duoc_bu)) } else { String::new() };
            ra.push(format!("Hũ «{}» đã chi {} trên hạn mức {}.{bu}", h.ten, dong(x.da_chi), dong(x.han_muc)));
        }
        if n.con_lai() < 0 {
            ra.push(format!("Đã chi vượt tổng ngân sách kỳ {}.", dong(-n.con_lai())));
        } else if n.ty_le() >= thap_nhat {
            let con = if n.ky == self.ky_nay() {
                let (ngay, sau) = self.con_ngay();
                format!(" cho {ngay} ngày tới kỳ {} (khoảng {} mỗi ngày)", sau.format("%d/%m"), dong(n.con_lai() / ngay))
            } else {
                String::new()
            };
            ra.push(format!("Đã dùng {:.0}% tổng ngân sách kỳ, còn {}{con}.", n.ty_le() * 100.0, dong(n.con_lai())));
        }
        if n.dac_biet_thieu > 0 {
            let chua = if n.dac_biet_chua_bu > 0 { format!(", còn {} chưa có chỗ bù", dong(n.dac_biet_chua_bu)) } else { String::new() };
            ra.push(format!(
                "Chi phí đặc biệt {} vượt các hũ dành cho nó {}; phần vượt lấy từ các hũ khác{chua}.",
                dong(n.dac_biet), dong(n.dac_biet_thieu)
            ));
        }
        ra
    }

    fn xem_ngan_sach(&self, ky: &str) -> Kq<Value> {
        let n = self.tinh(ky)?;
        let hu: Vec<Value> = n
            .hu
            .iter()
            .zip(&n.ds)
            .map(|(h, x)| {
                json!({"id": h.id, "ten": h.ten, "ty_le": h.ty_le, "han_muc_truoc_bu": x.han_muc, "han_muc_hieu_luc": x.hieu_luc(), "da_chi": x.da_chi,
                    "con_lai": x.hieu_luc() - x.da_chi, "ty_le_da_dung_phan_tram": x.phan_tram(), "duoc_bu": x.duoc_bu,
                    "da_nhuong": x.da_nhuong, "bu_tu": n.bu_tu(x)})
            })
            .collect();
        let mut ra = json!({"thang": ky, "ten_so": self.ten, "luong": self.luong, "ngay_bat_dau": self.ngay_bd, "thu_nhap_ky": n.thu_nhap, "hu": hu,
            "tong_ngan_sach": n.tong, "tong_da_chi": n.da_chi, "ty_le_tong_da_dung_phan_tram": tron(n.ty_le() * 100.0, 1),
            "thu_nhap_them": self.ds_ky(Bang::ThuNhapThem, ky)?, "chi_phi_dac_biet": self.ds_ky(Bang::ChiPhiDacBiet, ky)?,
            "canh_bao": self.canh_bao(&n)});
        self.them_thong_tin_ky(&mut ra, &n);
        Ok(ra)
    }

    fn ds_ky(&self, bang: Bang, ky: &str) -> Kq<Vec<Value>> {
        let sql = format!("SELECT id, mo_ta, so_tien, thoi_gian FROM {} WHERE so_id=?1 AND thang=?2 ORDER BY id DESC LIMIT 300", bang.ten());
        cac_dong(self.tx, &sql, params![self.id, ky])
    }

    fn xem_lich_su(&self, ky: &str) -> Kq<Value> {
        let ds = cac_dong(
            self.tx,
            "SELECT c.id, c.so_tien, c.ghi_chu, c.thoi_gian, COALESCE(h.ten, '?') AS hu FROM chi_tieu c
             LEFT JOIN hu h ON h.id=c.hu_id AND h.so_id=c.so_id WHERE c.so_id=?1 AND c.thang=?2 ORDER BY c.thoi_gian DESC, c.id DESC LIMIT ?3",
            params![self.id, ky, LICH_SU_TOI_DA as i64],
        )?;
        let (so, tong): (i64, i64) = self.tx.query_row(
            "SELECT COUNT(*), COALESCE(SUM(so_tien), 0) FROM chi_tieu WHERE so_id=?1 AND thang=?2",
            params![self.id, ky],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok(json!({"thang": ky, "so_luong": so, "tong_tien": tong, "con_nua": so > ds.len() as i64, "giao_dich": ds}))
    }

    fn thong_ke(&self, so_ky: u32) -> Kq<Value> {
        let hien = self.ky_nay();
        let mut ds = Vec::new();
        for lui in (0..so_ky).rev() {
            let k = lui_ky(&hien, lui).unwrap_or_default();
            let hu = cac_dong(
                self.tx,
                "SELECT COALESCE(h.ten, '?') AS hu, SUM(c.so_tien) AS tong FROM chi_tieu c LEFT JOIN hu h ON h.id=c.hu_id AND h.so_id=c.so_id
                 WHERE c.so_id=?1 AND c.thang=?2 GROUP BY c.hu_id ORDER BY tong DESC",
                params![self.id, k],
            )?;
            ds.push(json!({"thang": k, "tong_chi": self.tong(Bang::Chi, &k)?, "thu_nhap": self.thu_nhap(&k)?, "theo_hu": hu}));
        }
        let ngay = cac_dong(
            self.tx,
            "SELECT substr(thoi_gian, 1, 10) AS ngay, SUM(so_tien) AS tong FROM chi_tieu WHERE so_id=?1 AND thang=?2 GROUP BY 1 ORDER BY 1",
            params![self.id, hien],
        )?;
        Ok(json!({"ky": ds, "theo_ngay": ngay}))
    }

    /// Đề xuất tỷ lệ hũ theo mức chi thật của ba kỳ trước, mỗi kỳ so với thu nhập của chính kỳ đó.
    fn de_xuat(&self) -> Kq<Value> {
        let ky = self.ky_nay();
        let n = self.tinh(&ky)?;
        let mut thuc: BTreeMap<i64, f64> = BTreeMap::new();
        for lui in 1..=3 {
            let k = lui_ky(&ky, lui).unwrap_or_default();
            let tn = self.thu_nhap(&k)?;
            for (hu, chi) in self.chi_theo_hu(&k)? {
                *thuc.entry(hu).or_default() += chi as f64 / tn as f64 * 100.0 / 3.0;
            }
        }
        thuc.retain(|id, _| n.hu.iter().any(|h| h.id == *id));
        let mut loi = self.canh_bao(&n);
        for h in &n.hu {
            if let Some(t) = thuc.get(&h.id).filter(|t| (**t - h.ty_le).abs() >= 5.0) {
                let huong = if *t < h.ty_le { "giảm" } else { "tăng" };
                loi.push(format!(
                    "Hũ «{}»: ba kỳ gần đây chi trung bình {t:.1}% thu nhập, đang đặt {:.1}%; cân nhắc {huong} khoảng {:.0} điểm %.",
                    h.ten, h.ty_le, (t - h.ty_le).abs()
                ));
            }
        }
        let tong: f64 = thuc.values().sum();
        let phan = |h: &Hu| if tong > 0.0 { tron(thuc.get(&h.id).copied().unwrap_or(0.0) * 100.0 / tong, 1) } else { h.ty_le };
        let de: Vec<Value> = n.hu.iter().map(|h| json!({"ten": h.ten, "dang_dat": h.ty_le, "theo_chi_that": phan(h)})).collect();
        if loi.is_empty() {
            loi.push("Chi tiêu kỳ này trong tầm kiểm soát.".into());
        }
        Ok(json!({"thang": ky, "de_xuat": loi, "co_du_lieu_ba_ky": tong > 0.0, "phan_bo": de}))
    }

    /// Khoản thêm làm vượt tổng ngân sách kỳ thì chưa ghi, trả câu hỏi lại cho người dùng.
    /// Câu hỏi lại gắn với đúng sổ hiệu lực lúc hỏi: sổ đổi (nhận lời/rời chia sẻ) thì hỏi lại,
    /// không để xác nhận của sổ này ghi khoản vào sổ kia.
    fn hoi_vuot(&self, ts: &Map<String, Value>, ky: &str, them: i64) -> Kq<Option<Value>> {
        let mut muc: Vec<(&String, &Value)> = ts.iter().filter(|(k, _)| k.as_str() != "xac_nhan_vuot_tong").collect();
        muc.sort_by(|a, b| a.0.cmp(b.0));
        let khoa = muc.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("&");
        let ghi_cho = |so_id: i64| -> Kq<()> {
            self.tx.execute(
                "INSERT INTO xac_nhan_vuot (nguoi, khoa, so_id, tao_luc) VALUES (?1,?2,?3,?4)
                 ON CONFLICT(nguoi, khoa) DO UPDATE SET so_id=excluded.so_id, tao_luc=excluded.tao_luc",
                params![self.nguoi, khoa, so_id, self.luc()],
            )?;
            Ok(())
        };
        let n = self.tinh(ky)?;
        let vuot = them - n.con_lai();
        if ts.get("xac_nhan_vuot_tong") == Some(&json!(true)) {
            let so_da_hoi: Option<i64> = self.tx.query_row(
                "SELECT so_id FROM xac_nhan_vuot WHERE nguoi=?1 AND khoa=?2",
                params![self.nguoi, khoa],
                |r| r.get(0),
            ).optional()?;
            match so_da_hoi {
                Some(so) if so != self.id => {
                    ghi_cho(self.id)?;
                    let mut ra = json!({"da_ghi": false, "can_xac_nhan": true, "vuot_tong_neu_ghi": vuot.max(0),
                        "canh_bao": "Sổ đang dùng đã đổi kể từ lúc hỏi xác nhận, khoản này chưa được ghi vào sổ nào.",
                        "huong_dan": "CHƯA GHI. Hỏi lại người dùng có chắc ghi khoản này vào sổ đang dùng không. Chỉ gọi lại với xac_nhan_vuot_tong=true khi họ đồng ý rõ ràng ở tin nhắn sau."});
                    self.them_thong_tin_ky(&mut ra, &n);
                    return Ok(Some(ra));
                }
                Some(_) => {
                    self.tx.execute("DELETE FROM xac_nhan_vuot WHERE nguoi=?1 AND khoa=?2", params![self.nguoi, khoa])?;
                    return Ok(None);
                }
                None => return Ok(None),
            }
        }
        if vuot <= 0 {
            return Ok(None);
        }
        ghi_cho(self.id)?;
        let mut ra = json!({"da_ghi": false, "can_xac_nhan": true, "vuot_tong_neu_ghi": vuot,
            "canh_bao": format!("Khoản này làm vượt tổng ngân sách kỳ {} (cả kỳ chỉ còn {}).", dong(vuot), dong(n.con_lai().max(0))),
            "huong_dan": "CHƯA GHI. Đọc canh_bao cho người dùng rồi hỏi có chắc không. Chỉ gọi lại với xac_nhan_vuot_tong=true khi họ đồng ý rõ ràng ở tin nhắn sau."});
        self.them_thong_tin_ky(&mut ra, &n);
        Ok(Some(ra))
    }

    fn chen_chi(&self, hu: i64, n: i64, ghi_chu: &str, luc: &str, ky: &str) -> Kq<i64> {
        self.tx.execute(
            "INSERT INTO chi_tieu (so_id, hu_id, so_tien, ghi_chu, nguon, thoi_gian, thang) VALUES (?1,?2,?3,?4,'cong_cu',?5,?6)",
            params![self.id, hu, n, ghi_chu, luc, ky],
        )?;
        Ok(self.tx.last_insert_rowid())
    }

    fn ghi_chi(&self, ts: &Map<String, Value>) -> Kq<Value> {
        let h = self.tim_hu(&ts["hu"])?;
        let n = tien(&ts["so_tien"], "Số tiền")?;
        let ghi_chu = chu(ts.get("ghi_chu").unwrap_or(&Value::Null), "Ghi chú", 500, false)?;
        let (luc, ky) = self.luc_chi(ts)?;
        if let Some(mut hoi) = self.hoi_vuot(ts, &ky, n)? {
            hoi["hu"] = json!(h.ten);
            hoi["so_tien_de_nghi_ghi"] = json!(n);
            return Ok(hoi);
        }
        let id = self.chen_chi(h.id, n, &ghi_chu, &luc, &ky)?;
        let sau = self.tinh(&ky)?;
        let Some(x) = sau.hu.iter().position(|v| v.id == h.id).map(|i| &sau.ds[i]) else { return hong("Không có hũ này.") };
        let mut ra = json!({"da_ghi": true, "id": id, "hu": h.ten, "so_tien_vua_ghi": n, "thang": ky, "da_chi_ky_nay": x.da_chi,
            "han_muc_ky": x.hieu_luc(), "con_lai": x.hieu_luc() - x.da_chi, "ty_le_da_dung_phan_tram": x.phan_tram(),
            "trang_thai": if x.da_chi >= x.han_muc { "vuot_han_muc" } else if x.cham(0.8) { "canh_bao_80" } else { "binh_thuong" },
            "duoc_bu": x.duoc_bu, "bu_tu": sau.bu_tu(x), "canh_bao": self.canh_bao(&sau)});
        self.them_thong_tin_ky(&mut ra, &sau);
        Ok(ra)
    }

    /// Hũ, số tiền, lúc, kỳ của một khoản chi trong đúng sổ này.
    fn khoan(&self, id: i64) -> Kq<(i64, String, String)> {
        let k = self.tx.query_row("SELECT so_tien, thoi_gian, thang FROM chi_tieu WHERE id=?1 AND so_id=?2", params![id, self.id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        });
        k.optional()?.map_or_else(|| hong("Không có khoản chi này."), Ok)
    }

    fn sua_chi(&self, id: i64, ts: &Map<String, Value>) -> Kq<Value> {
        let (cu, luc_cu, ky_cu) = self.khoan(id)?;
        if !["hu", "so_tien", "ghi_chu", "ngay"].iter().any(|k| ts.contains_key(*k)) {
            return hong("Không có gì để sửa.");
        }
        let hu = ts.get("hu").map(|h| self.tim_hu(h)).transpose()?.map(|h| h.id);
        let n = ts.get("so_tien").map_or(Ok(cu), |v| tien(v, "Số tiền"))?;
        let ghi_chu = ts.get("ghi_chu").map(|g| chu(g, "Ghi chú", 500, false)).transpose()?;
        let (luc, ky) = if ts.contains_key("ngay") { self.luc_chi(ts)? } else { (luc_cu, ky_cu.clone()) };
        // Chuyển sang kỳ khác thì cả khoản là tiền thêm của kỳ đó.
        let them = if ky == ky_cu { n - cu } else { n };
        if them > 0
            && let Some(hoi) = self.hoi_vuot(ts, &ky, them)?
        {
            return Ok(hoi);
        }
        self.tx.execute(
            "UPDATE chi_tieu SET hu_id=COALESCE(?1, hu_id), so_tien=?2, ghi_chu=COALESCE(?3, ghi_chu), thoi_gian=?4, thang=?5 WHERE id=?6 AND so_id=?7",
            params![hu, n, ghi_chu, luc, ky, id, self.id],
        )?;
        Ok(json!({"da_sua": true, "id": id}))
    }

    fn tach_chi(&self, id: i64, ds: &Value) -> Kq<Value> {
        let (goc, luc, ky) = self.khoan(id)?;
        let ds = ds.as_array().filter(|d| (2..=50).contains(&d.len()));
        let Some(ds) = ds else { return hong("Cần từ 2 tới 50 mục để tách, mỗi mục là {hu, so_tien, ghi_chu}.") };
        let (mut muc, mut tong) = (Vec::new(), 0);
        for m in ds {
            let n = tien(&m["so_tien"], "Số tiền")?;
            muc.push((self.tim_hu(&m["hu"])?.id, n, chu(&m["ghi_chu"], "Ghi chú", 500, false)?));
            tong += n;
        }
        if tong != goc {
            return hong(format!("Tổng các mục là {}, phải bằng khoản gốc {}.", dong(tong), dong(goc)));
        }
        self.xoa("chi_tieu", id, "")?;
        let moi: Kq<Vec<i64>> = muc.iter().map(|(h, n, g)| self.chen_chi(*h, *n, g, &luc, &ky)).collect();
        Ok(json!({"da_tach": true, "id_goc": id, "id_moi": moi?}))
    }

    /// `bang` và `them` là chữ cố định trong mã, không bao giờ lấy từ tham số.
    fn xoa(&self, bang: &'static str, id: i64, them: &'static str) -> Kq<Value> {
        match self.tx.execute(&format!("DELETE FROM {bang} WHERE id=?1 AND so_id=?2{them}"), params![id, self.id])? {
            0 => hong("Không có mục này trong sổ, hoặc mục đã chốt."),
            _ => Ok(json!({"da_xoa": true, "id": id})),
        }
    }

    fn ghi_ky(&self, bang: Bang, ts: &Map<String, Value>) -> Kq<Value> {
        let (mo_ta, n, ky) = (chu(&ts["mo_ta"], "Mô tả", 500, true)?, tien(&ts["so_tien"], "Số tiền")?, self.ky_nay());
        self.tx.execute(
            &format!("INSERT INTO {} (so_id, mo_ta, so_tien, thoi_gian, thang) VALUES (?1,?2,?3,?4,?5)", bang.ten()),
            params![self.id, mo_ta, n, self.luc(), ky],
        )?;
        let id = self.tx.last_insert_rowid();
        let sau = self.tinh(&ky)?;
        let hu: Vec<Value> = sau.hu.iter().zip(&sau.ds).map(|(h, x)| json!({"ten": h.ten, "han_muc_ky": x.hieu_luc()})).collect();
        Ok(json!({"da_ghi": true, "id": id, "thang": ky, "tong_con_lai": sau.con_lai(), "han_muc_moi": hu, "canh_bao": self.canh_bao(&sau)}))
    }

    /// Sửa mô tả và số tiền của một dòng thu nhập thêm, chi phí đặc biệt hoặc giao dịch công ty đang mở.
    fn sua_dong(&self, bang: Bang, id: i64, ts: &Map<String, Value>, loai: Option<&str>) -> Kq<Value> {
        let mo_ta = ts.get("mo_ta").map(|m| chu(m, "Mô tả", 500, true)).transpose()?;
        let n = ts.get("so_tien").map(|v| tien(v, "Số tiền")).transpose()?;
        if mo_ta.is_none() && n.is_none() && loai.is_none() {
            return hong("Không có gì để sửa.");
        }
        let sua = if bang == Bang::CongTy {
            self.tx.execute(
                "UPDATE cong_ty SET mo_ta=COALESCE(?1, mo_ta), so_tien=COALESCE(?2, so_tien), loai=COALESCE(?3, loai)
                 WHERE id=?4 AND so_id=?5 AND giai_chi_id IS NULL",
                params![mo_ta, n, loai, id, self.id],
            )?
        } else {
            let sql = format!("UPDATE {} SET mo_ta=COALESCE(?1, mo_ta), so_tien=COALESCE(?2, so_tien) WHERE id=?3 AND so_id=?4", bang.ten());
            self.tx.execute(&sql, params![mo_ta, n, id, self.id])?
        };
        if sua == 0 {
            return hong("Không có mục này trong sổ, hoặc mục đã chốt.");
        }
        Ok(json!({"da_sua": true, "id": id}))
    }

    fn them_hu(&self, ts: &Map<String, Value>) -> Kq<Value> {
        let ten = self.ten_hu(&ts["ten"], None)?;
        if self.ds_hu()?.len() >= 50 {
            return hong("Sổ đã có 50 hũ, hãy xoá bớt.");
        }
        let so = |k: &str, md: i64| ts.get(k).and_then(Value::as_i64).unwrap_or(md);
        self.tx.execute(
            "INSERT INTO hu (so_id, ten, ty_le, thu_tu, thu_tu_bu, thu_tu_dac_biet)
             VALUES (?1, ?2, ?3, (SELECT COALESCE(MAX(thu_tu), 0) + 1 FROM hu WHERE so_id=?1), ?4, ?5)",
            params![self.id, ten, ts.get("ty_le").and_then(Value::as_f64).map_or(0.0, |t| tron(t, 2)), so("thu_tu_bu", 50), so("thu_tu_dac_biet", 0)],
        )?;
        let id = self.tx.last_insert_rowid();
        self.xem_hu(json!({"da_them": true, "id": id}))
    }

    fn ten_hu(&self, v: &Value, tru: Option<i64>) -> Kq<String> {
        let ten = chu(v, "Tên hũ", 60, true)?;
        if self.ds_hu()?.iter().any(|h| Some(h.id) != tru && khong_dau(&h.ten) == khong_dau(&ten)) {
            return hong("Đã có hũ trùng tên.");
        }
        Ok(ten)
    }

    fn sua_hu(&self, id: i64, ts: &Map<String, Value>) -> Kq<Value> {
        let ten = ts.get("ten").map(|t| self.ten_hu(t, Some(id))).transpose()?;
        let so = |k: &str| ts.get(k).and_then(Value::as_i64);
        let sua = self.tx.execute(
            "UPDATE hu SET ten=COALESCE(?1, ten), ty_le=COALESCE(?2, ty_le), thu_tu=COALESCE(?3, thu_tu), thu_tu_bu=COALESCE(?4, thu_tu_bu),
             thu_tu_dac_biet=COALESCE(?5, thu_tu_dac_biet) WHERE id=?6 AND so_id=?7 AND an=0",
            params![ten, ts.get("ty_le").and_then(Value::as_f64).map(|t| tron(t, 2)), so("thu_tu"), so("thu_tu_bu"), so("thu_tu_dac_biet"), id, self.id],
        )?;
        if sua == 0 {
            return hong("Không có hũ này.");
        }
        self.xem_hu(json!({"da_sua": true, "id": id}))
    }

    /// Hũ còn khoản chi thì chỉ ẩn đi để lịch sử vẫn đọc được tên.
    fn xoa_hu(&self, id: i64) -> Kq<Value> {
        let ds = self.ds_hu()?;
        if !ds.iter().any(|h| h.id == id) {
            return hong("Không có hũ này.");
        }
        if ds.len() == 1 {
            return hong("Sổ phải còn ít nhất một hũ.");
        }
        let an = self.tx.execute(
            "UPDATE hu SET an=1, ty_le=0 WHERE id=?1 AND so_id=?2 AND EXISTS (SELECT 1 FROM chi_tieu WHERE so_id=?2 AND hu_id=?1)",
            params![id, self.id],
        )?;
        if an == 0 {
            self.xoa("hu", id, "")?;
        }
        self.xem_hu(json!({"da_xoa": true, "id": id}))
    }

    fn xem_hu(&self, mut ra: Value) -> Kq<Value> {
        let ds = self.ds_hu()?;
        let tong = tron(ds.iter().map(|h| h.ty_le).sum(), 2);
        ra["hu"] = ds
            .iter()
            .map(|h| json!({"id": h.id, "ten": h.ten, "ty_le": h.ty_le, "thu_tu": h.thu_tu, "thu_tu_bu": h.thu_tu_bu, "thu_tu_dac_biet": h.thu_tu_dac_biet}))
            .collect();
        ra["tong_ty_le"] = json!(tong);
        if tong != 100.0 {
            ra["ghi_chu"] = json!(format!("Tổng tỷ lệ các hũ đang là {tong}%, nên chỉnh về 100%."));
        }
        Ok(ra)
    }

    fn luu_cau_hinh(&self, ts: &Map<String, Value>) -> Kq<Value> {
        let ten = ts.get("ten").map(|t| chu(t, "Tên sổ", 80, true)).transpose()?;
        let luong = ts.get("luong").map(|l| tien(l, "Lương")).transpose()?;
        let nguong = match ts.get("nguong").and_then(Value::as_array) {
            None => None,
            Some(ds) => {
                let mut ds: Vec<f64> = ds.iter().filter_map(Value::as_f64).map(|x| tron(x, 3)).collect();
                ds.sort_by(f64::total_cmp);
                ds.dedup();
                if ds.is_empty() || ds.len() > 10 || ds.iter().any(|x| !(*x > 0.0 && *x <= 2.0)) {
                    return hong("Ngưỡng cảnh báo là 1 tới 10 tỷ lệ lớn hơn 0 và không quá 2, ví dụ [0.65, 0.8, 1].");
                }
                Some(json!(ds).to_string())
            }
        };
        self.tx.execute(
            "UPDATE so SET ten=COALESCE(?1, ten), luong=COALESCE(?2, luong), ngay_bat_dau=COALESCE(?3, ngay_bat_dau), nguong=COALESCE(?4, nguong) WHERE id=?5",
            params![ten, luong, ts.get("ngay_bat_dau").and_then(Value::as_i64), nguong, self.id],
        )?;
        Ok(json!({"da_luu": true}))
    }

    fn xem_cong_ty(&self, mut ra: Value) -> Kq<Value> {
        let du: i64 = self.tx.query_row(
            "SELECT COALESCE(SUM(CASE loai WHEN 'tam_ung' THEN so_tien ELSE -so_tien END), 0) FROM cong_ty WHERE so_id=?1 AND giai_chi_id IS NULL",
            [self.id],
            |r| r.get(0),
        )?;
        ra["so_du"] = json!(du);
        ra["dien_giai"] = json!(match du {
            0 => "Số dư tạm ứng bằng 0.".to_string(),
            d if d > 0 => format!("Đang giữ {} tiền công ty chưa chi hết.", dong(d)),
            d => format!("Đã chi hộ công ty {}, công ty còn nợ lại.", dong(-d)),
        });
        ra["giao_dich"] = json!(cac_dong(
            self.tx,
            "SELECT id, loai, so_tien, mo_ta, thoi_gian FROM cong_ty WHERE so_id=?1 AND giai_chi_id IS NULL ORDER BY id DESC LIMIT 300",
            [self.id]
        )?);
        ra["giai_chi"] = json!(cac_dong(
            self.tx,
            "SELECT id, thoi_gian, tong_tam_ung, tong_chi, so_du FROM giai_chi WHERE so_id=?1 ORDER BY id DESC LIMIT 100",
            [self.id]
        )?);
        Ok(ra)
    }

    fn ghi_cong_ty(&self, loai: &str, ts: &Map<String, Value>) -> Kq<Value> {
        self.tx.execute(
            "INSERT INTO cong_ty (so_id, loai, so_tien, mo_ta, thoi_gian) VALUES (?1,?2,?3,?4,?5)",
            params![self.id, loai, tien(&ts["so_tien"], "Số tiền")?, chu(&ts["mo_ta"], "Mô tả", 500, true)?, self.luc()],
        )?;
        self.xem_cong_ty(json!({"da_ghi": true, "id": self.tx.last_insert_rowid()}))
    }

    fn giai_chi(&self) -> Kq<Value> {
        let them = self.tx.execute(
            "INSERT INTO giai_chi (so_id, thoi_gian, tong_tam_ung, tong_chi, so_du)
             SELECT ?1, ?2, SUM(iif(loai='tam_ung', so_tien, 0)), SUM(iif(loai='chi', so_tien, 0)), SUM(iif(loai='tam_ung', so_tien, -so_tien))
             FROM cong_ty WHERE so_id=?1 AND giai_chi_id IS NULL HAVING COUNT(*) > 0",
            params![self.id, self.luc()],
        )?;
        if them == 0 {
            return hong("Chưa có giao dịch nào để giải chi.");
        }
        let id = self.tx.last_insert_rowid();
        self.tx.execute("UPDATE cong_ty SET giai_chi_id=?1 WHERE so_id=?2 AND giai_chi_id IS NULL", params![id, self.id])?;
        self.xem_cong_ty(json!({"da_giai_chi": true, "id": id}))
    }

    fn lam(&self, viec: &str, ts: &Map<String, Value>) -> Kq<Value> {
        let id = ts.get("id").and_then(Value::as_i64).unwrap_or(0);
        let bang = || match ts.get("loai").and_then(Value::as_str) {
            Some("thu_nhap_them") => Bang::ThuNhapThem,
            _ => Bang::ChiPhiDacBiet,
        };
        match viec {
            "xem_ngan_sach" => self.xem_ngan_sach(&self.ky(ts)?),
            "xem_lich_su" => self.xem_lich_su(&self.ky(ts)?),
            "thong_ke" => self.thong_ke(ts.get("so_ky").and_then(Value::as_u64).unwrap_or(6).clamp(1, 12) as u32),
            "de_xuat" => self.de_xuat(),
            "xem_canh_bao" => {
                let ds = self.canh_bao(&self.tinh(&self.ky_nay())?);
                Ok(json!({"co_canh_bao": !ds.is_empty(), "canh_bao": ds}))
            }
            "xem_cong_ty" => self.xem_cong_ty(json!({})),
            "xem_hu" => self.xem_hu(json!({})),
            "ghi_chi" => self.ghi_chi(ts),
            "sua_chi" => self.sua_chi(id, ts),
            "xoa_chi" => self.xoa("chi_tieu", id, ""),
            "tach_chi" => self.tach_chi(id, &ts["danh_sach"]),
            "thu_nhap_them" => self.ghi_ky(Bang::ThuNhapThem, ts),
            "chi_phi_dac_biet" => self.ghi_ky(Bang::ChiPhiDacBiet, ts),
            "sua_ky" => self.sua_dong(bang(), id, ts, None),
            "xoa_ky" => self.xoa(bang().ten(), id, ""),
            "them_hu" => self.them_hu(ts),
            "sua_hu" => self.sua_hu(id, ts),
            "xoa_hu" => self.xoa_hu(id),
            "luu_cau_hinh" => self.luu_cau_hinh(ts),
            "cong_ty_tam_ung" => self.ghi_cong_ty("tam_ung", ts),
            "cong_ty_chi" => self.ghi_cong_ty("chi", ts),
            "cong_ty_sua" => self.sua_dong(Bang::CongTy, id, ts, ts.get("loai").and_then(Value::as_str)),
            "cong_ty_xoa" => self.xoa("cong_ty", id, " AND giai_chi_id IS NULL"),
            "giai_chi" => self.giai_chi(),
            "moi_chia_se" | "nhan_chia_se" | "roi_chia_se" => chia_se(self.tx, &self.nguoi, viec, ts),
            _ => hong("Sổ chi tiêu không có hành động đó."),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Bang {
    Chi,
    ThuNhapThem,
    ChiPhiDacBiet,
    CongTy,
}

impl Bang {
    const fn ten(self) -> &'static str {
        match self {
            Self::Chi => "chi_tieu",
            Self::ThuNhapThem => "thu_nhap_them",
            Self::ChiPhiDacBiet => "chi_phi_dac_biet",
            Self::CongTy => "cong_ty",
        }
    }
}

fn mo_kho(tep: &Path) -> Kq<Connection> {
    let tao = || {
        tao_thu_muc_rieng(tep.parent().unwrap_or(tep))?;
        // Tạo sẵn tệp với quyền riêng; tệp phụ của SQLite theo quyền của tệp này.
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new().append(true).create(true).mode(0o600).open(tep).map(drop)
    };
    if let Err(e) = tao() {
        tracing::error!(loi = %e, "chitieu: không mở được tệp sổ");
        return hong("Không mở được tệp sổ chi tiêu; kiểm tra quyền và chỗ trống của thư mục dữ liệu.");
    }
    let c = Connection::open(tep)?;
    c.busy_timeout(Duration::from_secs(10))?;
    c.execute_batch(LUOC_DO)?;
    // Kho cũ chưa có cột mã lời mời ngẫu nhiên: thêm cột và cấp mã cho lời mời đang chờ.
    let co_ma: bool = c.query_row(
        "SELECT COUNT(*) FROM pragma_table_info('chia_se') WHERE name='ma'",
        [],
        |r| r.get::<_, i64>(0),
    )? > 0;
    if !co_ma {
        c.execute("ALTER TABLE chia_se ADD COLUMN ma TEXT", [])?;
    }
    c.execute("CREATE UNIQUE INDEX IF NOT EXISTS chia_se_ma ON chia_se (ma) WHERE ma IS NOT NULL", [])?;
    let thieu_ma: Vec<i64> = {
        let mut st = c.prepare("SELECT id FROM chia_se WHERE trang_thai='cho' AND ma IS NULL")?;
        let ds = st.query_map([], |r| r.get(0))?;
        ds.collect::<Result<_, _>>()?
    };
    for id in thieu_ma {
        c.execute("UPDATE chia_se SET ma=?1 WHERE id=?2", params![ma_ngau_nhien()?, id])?;
    }
    Ok(c)
}

fn tao_so_neu_chua(tx: &Transaction<'_>, nguoi: &str, bay_gio: &DateTime<chrono_tz::Tz>) -> Kq<()> {
    if tx.query_row("SELECT 1 FROM so WHERE chu=?1", [nguoi], |_| Ok(())).optional()?.is_none() {
        let luc = bay_gio.to_rfc3339_opts(SecondsFormat::Secs, false);
        tx.execute("INSERT INTO so (ten, chu, tao_luc) VALUES ('Sổ chi tiêu', ?1, ?2)", params![nguoi, luc])?;
        let so = tx.last_insert_rowid();
        for (i, (ten, ty_le, bu, db)) in HU_MAU.iter().enumerate() {
            tx.execute(
                "INSERT INTO hu (so_id, ten, ty_le, thu_tu, thu_tu_bu, thu_tu_dac_biet) VALUES (?1,?2,?3,?4,?5,?6)",
                params![so, ten, ty_le, i as i64 + 1, bu, db],
            )?;
        }
    }
    Ok(())
}

/// Người này có quan hệ ở trạng thái nêu ra, ở vai chủ hoặc vai khách, hay không.
fn lien_quan(tx: &Transaction<'_>, nguoi: &str, trang_thai: &str) -> Kq<bool> {
    Ok(tx.query_row(
        "SELECT 1 FROM chia_se WHERE trang_thai=?2 AND (chu=?1 OR khach=?1)",
        params![nguoi, trang_thai],
        |_| Ok(()),
    ).optional()?.is_some())
}

/// Mã lời mời ngẫu nhiên, không lộ thứ tự hay số lời mời của người khác.
fn ma_ngau_nhien() -> Kq<String> {
    use std::io::Read;
    let mut b = [0u8; 16];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut b))
        .map_err(|_| Loi::Cau("Chưa tạo được lời mời, thử lại sau.".into()))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// Ba hành động chia sẻ xét theo danh tính người thực hiện, không theo sổ hiệu lực.
fn chia_se(tx: &Transaction<'_>, nguoi: &str, viec: &str, ts: &Map<String, Value>) -> Kq<Value> {
    let luc = Utc::now().with_timezone(&NHA).to_rfc3339_opts(SecondsFormat::Secs, false);
    match viec {
        "moi_chia_se" => {
            let khach = ts.get("nguoi_duoc_moi").and_then(Value::as_str).map(str::trim).unwrap_or("");
            if khach.is_empty() || khach.chars().count() > 200 {
                return hong("Cần mã danh tính của người được mời.");
            }
            if khach == nguoi {
                return hong("Không tự mời chính mình chia sẻ sổ.");
            }
            // Không xét quan hệ của người được mời lúc mời: lời mời chờ không chặn ai và không
            // cho người ngoài dò trạng thái chia sẻ của người khác; cặp đang chia sẻ chỉ xét lúc nhận.
            tao_so_neu_chua(tx, nguoi, &Utc::now().with_timezone(&NHA))?;
            let da_co: bool = tx.query_row(
                "SELECT 1 FROM chia_se WHERE chu=?1 AND khach=?2 AND trang_thai='cho'",
                params![nguoi, khach],
                |_| Ok(()),
            ).optional()?.is_some();
            if !da_co {
                tx.execute(
                    "INSERT INTO chia_se (chu, khach, trang_thai, tao_luc, cap_nhat, ma) VALUES (?1,?2,'cho',?3,?3,?4)",
                    params![nguoi, khach, luc, ma_ngau_nhien()?],
                )?;
            }
            Ok(json!({"da_moi": true, "nguoi_duoc_moi": khach, "trang_thai": "cho",
                "ghi_chu": "Lời mời đang chờ chưa cấp quyền đọc hay ghi nào; chỉ đúng người được mời nhận lời thì hai người mới chung sổ của người mời."}))
        }
        "nhan_chia_se" => {
            if ts.get("xac_nhan") != Some(&json!(true)) {
                let ds: Vec<Value> = {
                    let mut st = tx.prepare(
                        "SELECT ma, chu FROM chia_se WHERE khach=?1 AND trang_thai='cho' ORDER BY id",
                    )?;
                    let dong = st.query_map([nguoi], |r| {
                        Ok(json!({"ma_loi_moi": r.get::<_, Option<String>>(0)?, "nguoi_moi": r.get::<_, String>(1)?}))
                    })?;
                    dong.collect::<Result<_, _>>()?
                };
                let Some(dau) = ds.first() else {
                    return hong("Không có lời mời chia sẻ nào đang chờ bạn.");
                };
                return Ok(json!({"co_loi_moi": true, "ma_loi_moi": dau["ma_loi_moi"], "nguoi_moi": dau["nguoi_moi"],
                    "loi_moi": ds, "trang_thai": "cho",
                    "ghi_chu": "Nhận lời thì bạn cùng đọc, ghi trên sổ của người mời; sổ riêng của bạn giữ nguyên và trở lại khi rời. Gọi lại với xac_nhan=true và đúng ma_loi_moi của lời mời muốn nhận."}));
            }
            // Chỉ nhận đúng lời mời đã xem, tra theo mã ngẫu nhiên của chính lời mời đó.
            let Some(ma) = ts.get("ma_loi_moi").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) else {
                return hong("Thiếu ma_loi_moi: hãy xem lời mời rồi nhận với đúng mã đó.");
            };
            let moi: Option<(i64, String)> = tx.query_row(
                "SELECT id, chu FROM chia_se WHERE khach=?1 AND trang_thai='cho' AND ma=?2",
                params![nguoi, ma],
                |r| Ok((r.get(0)?, r.get(1)?)),
            ).optional()?;
            let Some((id, chu)) = moi else {
                return hong("Lời mời không còn hợp lệ.");
            };
            // Mỗi người tối đa một cặp đang chia sẻ; lỗi chung không lộ trạng thái của ai.
            if lien_quan(tx, &chu, "dang")? || lien_quan(tx, nguoi, "dang")? {
                return hong("Lời mời không còn hợp lệ.");
            }
            tao_so_neu_chua(tx, nguoi, &Utc::now().with_timezone(&NHA))?;
            let doi = tx.execute(
                "UPDATE chia_se SET trang_thai='dang', cap_nhat=?1 WHERE id=?2 AND khach=?3 AND trang_thai='cho'",
                params![luc, id, nguoi],
            )?;
            if doi == 0 {
                return hong("Lời mời không còn hợp lệ.");
            }
            // Lời mời chờ khác của hai người hết hiệu lực, không nhận lại được sau khi rời cặp này.
            tx.execute(
                "UPDATE chia_se SET trang_thai='da_roi', cap_nhat=?1
                 WHERE trang_thai='cho' AND id<>?2 AND (chu IN (?3, ?4) OR khach IN (?3, ?4))",
                params![luc, id, chu, nguoi],
            )?;
            Ok(json!({"da_nhan": true, "nguoi_moi": chu, "trang_thai": "dang"}))
        }
        "roi_chia_se" => {
            // Rời cặp đang chia sẻ thì mọi lời mời chờ dính tới cả hai phía cũng hết hiệu lực,
            // không để lời mời cũ tự khôi phục quyền sau khi rời.
            let cap: Option<(String, String)> = tx.query_row(
                "SELECT chu, khach FROM chia_se WHERE trang_thai='dang' AND (chu=?1 OR khach=?1)",
                [nguoi],
                |r| Ok((r.get(0)?, r.get(1)?)),
            ).optional()?;
            let (chu, khach) = cap.unwrap_or_else(|| (nguoi.to_string(), nguoi.to_string()));
            let doi = tx.execute(
                "UPDATE chia_se SET trang_thai='da_roi', cap_nhat=?1
                 WHERE trang_thai IN ('cho', 'dang')
                   AND (chu IN (?2, ?3, ?4) OR khach IN (?2, ?3, ?4))",
                params![luc, nguoi, chu, khach],
            )?;
            if doi == 0 {
                return hong("Bạn không đang chia sẻ sổ với ai.");
            }
            Ok(json!({"da_roi": true,
                "ghi_chu": "Quyền chung đã chấm dứt ngay; chủ giữ sổ gốc, người nhận trở về sổ riêng cũ nguyên vẹn."}))
        }
        _ => hong("Sổ chi tiêu không có hành động đó."),
    }
}

/// Một hành động trên sổ của `nguoi`: trọn vẹn hoặc không có gì đổi.
fn chay(tep: &Path, nguoi: &str, viec: &str, ts: &Map<String, Value>) -> Kq<Value> {
    let mut c = mo_kho(tep)?;
    let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut ra = So::mo(&tx, nguoi)?.lam(viec, ts)?;
    tx.commit()?;
    ra["ok"] = json!(true);
    Ok(ra)
}

impl ModuleRust for ChiTieu {
    fn kiem(&self) -> BoxFuture<'_, Result<Map<String, Value>, String>> {
        Box::pin(async move {
            let tep = self.tep.clone();
            let kq = tokio::task::spawn_blocking(move || mo_kho(&tep).map(drop).map_err(Loi::cau));
            kq.await.map_err(|_| "Không mở được sổ chi tiêu.")?.map(|()| Map::new())
        })
    }

    fn suc_khoe(&self) -> BoxFuture<'_, Value> {
        Box::pin(async move { json!({"ok": true}) })
    }

    fn thiet_bi(self: Arc<Self>) -> Option<Arc<dyn NguonThucThe>> {
        Some(self)
    }
}

/// Khai báo hành động. Nội dung tiền bạc khai `bi_mat` để lõi che khi ghi nhật ký và hàng chờ duyệt.
fn khai(tien_to: &str) -> Vec<Value> {
    let hd = |ten: &str, mo_ta: &str, mut thuoc: Value, can: &[&str]| {
        // Nhận lời phải nêu đúng mã lời mời đã xem; xem lời mời thì không bắt buộc.
        if ten == "nhan_chia_se" {
            thuoc["ma_loi_moi"] = json!({"type": "string", "minLength": 1,
                "description": "Mã lời mời đang chờ; bắt buộc khi xac_nhan=true, lấy từ lượt xem lời mời"});
        }
        json!({"hanh_dong": ten, "mo_ta": mo_ta, "tham_so": {"type": "object", "required": can, "additionalProperties": false, "properties": thuoc}})
    };
    let (id, chu, so) = (json!({"type": "integer"}), json!({"type": "string", "bi_mat": true}), json!({"type": "number", "bi_mat": true}));
    let ky = json!({"thang": {"type": "string", "description": "Kỳ YYYY-MM; bỏ trống là kỳ hiện tại"}});
    let hu = json!({"type": "string", "bi_mat": true, "description": "Tên hũ hoặc mã hũ"});
    let ngay = json!({"type": "string", "description": "Ngày chi YYYY-MM-DD nếu không phải hôm nay"});
    let vuot = json!({"type": "boolean", "description": "Chỉ đặt true khi người dùng đã đồng ý chi vượt tổng ngân sách"});
    let thu_tu = json!({"type": "integer", "minimum": 0, "maximum": 999});
    let ty_le = json!({"type": "number", "minimum": 0, "maximum": 100});
    let loai_ky = json!({"type": "string", "enum": ["thu_nhap_them", "chi_phi_dac_biet"]});
    let doc = json!([
        hd("xem_ngan_sach", "Ngân sách của kỳ: từng hũ (hạn mức, đã chi, còn lại), tổng và cảnh báo", ky.clone(), &[]),
        hd("xem_lich_su", "Các khoản chi trong kỳ, mới nhất trước", ky, &[]),
        hd("thong_ke", "Tổng chi theo từng kỳ và theo từng ngày của kỳ hiện tại",
            json!({"so_ky": {"type": "integer", "minimum": 1, "maximum": 12, "description": "Số kỳ, mặc định 6"}}), &[]),
        hd("de_xuat", "Đề xuất chỉnh tỷ lệ hũ theo chi thật ba kỳ gần đây", json!({}), &[]),
        hd("xem_canh_bao", "Các hũ và tổng ngân sách đã chạm ngưỡng", json!({}), &[]),
        hd("xem_cong_ty", "Số dư tạm ứng công ty và lịch sử giải chi", json!({}), &[]),
        hd("xem_hu", "Danh sách hũ và tổng tỷ lệ", json!({}), &[]),
    ]);
    let ghi = json!([
        hd("ghi_chi", "Ghi một khoản chi vào hũ. Nếu trả can_xac_nhan=true thì CHƯA ghi: hỏi người dùng trước khi gọi lại",
            json!({"hu": hu, "so_tien": so, "ghi_chu": chu, "ngay": ngay, "xac_nhan_vuot_tong": vuot}), &["hu", "so_tien"]),
        hd("sua_chi", "Sửa một khoản chi",
            json!({"id": id, "hu": hu, "so_tien": so, "ghi_chu": chu, "ngay": ngay, "xac_nhan_vuot_tong": vuot}), &["id"]),
        hd("xoa_chi", "Xoá một khoản chi", json!({"id": id}), &["id"]),
        hd("tach_chi", "Tách một khoản chi thành nhiều mục, tổng phải bằng khoản gốc",
            json!({"id": id, "danh_sach": {"type": "array", "items": {"type": "object"}, "bi_mat": true, "description": "Mỗi mục {hu, so_tien, ghi_chu}"}}),
            &["id", "danh_sach"]),
        hd("thu_nhap_them", "Ghi thu nhập thêm của kỳ", json!({"mo_ta": chu, "so_tien": so}), &["mo_ta", "so_tien"]),
        hd("chi_phi_dac_biet", "Ghi chi phí đặc biệt của kỳ, trừ vào các hũ dành cho nó", json!({"mo_ta": chu, "so_tien": so}), &["mo_ta", "so_tien"]),
        hd("sua_ky", "Sửa mục thu nhập thêm hoặc chi phí đặc biệt", json!({"loai": loai_ky, "id": id, "mo_ta": chu, "so_tien": so}), &["loai", "id"]),
        hd("xoa_ky", "Xoá mục thu nhập thêm hoặc chi phí đặc biệt", json!({"loai": loai_ky, "id": id}), &["loai", "id"]),
        hd("them_hu", "Thêm hũ", json!({"ten": chu, "ty_le": ty_le, "thu_tu_bu": thu_tu, "thu_tu_dac_biet": thu_tu}), &["ten"]),
        hd("sua_hu", "Sửa tên, tỷ lệ, thứ tự của hũ",
            json!({"id": id, "ten": chu, "ty_le": ty_le, "thu_tu": thu_tu, "thu_tu_bu": thu_tu, "thu_tu_dac_biet": thu_tu}), &["id"]),
        hd("xoa_hu", "Xoá hũ; lịch sử chi vẫn giữ", json!({"id": id}), &["id"]),
        hd("luu_cau_hinh", "Đặt tên sổ, lương, ngày bắt đầu kỳ, ngưỡng cảnh báo",
            json!({"ten": chu, "luong": so, "ngay_bat_dau": {"type": "integer", "minimum": 1, "maximum": 28},
                "nguong": {"type": "array", "items": {"type": "number"}, "description": "Ví dụ [0.65, 0.8, 1]"}}), &[]),
        hd("cong_ty_tam_ung", "Ghi tiền công ty tạm ứng", json!({"so_tien": so, "mo_ta": chu}), &["so_tien", "mo_ta"]),
        hd("cong_ty_chi", "Ghi khoản chi hộ công ty", json!({"so_tien": so, "mo_ta": chu}), &["so_tien", "mo_ta"]),
        hd("cong_ty_sua", "Sửa giao dịch công ty chưa giải chi",
            json!({"id": id, "loai": {"type": "string", "enum": ["tam_ung", "chi"]}, "so_tien": so, "mo_ta": chu}), &["id"]),
        hd("cong_ty_xoa", "Xoá giao dịch công ty chưa giải chi", json!({"id": id}), &["id"]),
        hd("giai_chi", "Chốt mọi giao dịch công ty đang mở thành một kỳ giải chi", json!({}), &[]),
        hd("moi_chia_se", "Mời một người dùng chung sổ của mình; lời mời đang chờ chưa cấp quyền đọc hay ghi nào, chỉ đúng người được mời nhận lời thì hai người mới cùng đọc, ghi trên sổ này",
            json!({"nguoi_duoc_moi": {"type": "string", "bi_mat": true, "description": "Mã danh tính của người được mời"}}), &["nguoi_duoc_moi"]),
        hd("nhan_chia_se", "Xem lời mời chia sẻ đang chờ gửi cho mình (chỉ nêu người mời, không lộ nội dung tài chính); gọi lại với xac_nhan=true để nhận, khi đó cùng đọc, ghi trên sổ của người mời và sổ riêng của mình giữ nguyên",
            json!({"xac_nhan": {"type": "boolean", "description": "Chỉ đặt true khi người dùng đồng ý nhận lời"}}), &[]),
        hd("roi_chia_se", "Rời sổ chung hoặc huỷ lời mời đang chờ: quyền chung chấm dứt ngay, chủ giữ sổ gốc, người nhận trở về sổ riêng cũ nguyên vẹn, không sao chép hay gộp dữ liệu",
            json!({}), &[]),
    ]);
    let muc = |ma: &str, ten: &str, tn: Value| {
        json!({"id": format!("{tien_to}.{ma}"), "ten": ten, "loai": "cong_cu", "thuoc_tinh": {}, "tinh_nang": tn, "rui_ro_mac_dinh": ma})
    };
    vec![muc("doc", "Chi tiêu: xem", doc), muc("ghi", "Chi tiêu: ghi sổ", ghi)]
}

impl NguonThucThe for ChiTieu {
    fn id(&self) -> &str {
        &self.id
    }

    fn tien_to(&self) -> &str {
        &self.tien_to
    }

    fn thuc_the(&self) -> BoxFuture<'_, Result<Vec<Value>, String>> {
        Box::pin(async move { Ok(khai(&self.tien_to)) })
    }

    /// Không nói số tiền: trạng thái ai có quyền đọc thiết bị cũng xem được.
    fn trang_thai(&self, ids: Vec<String>) -> BoxFuture<'_, Result<BTreeMap<String, Value>, String>> {
        Box::pin(async move {
            let luc = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
            Ok(ids.into_iter().map(|i| (i, json!({"gia_tri": "san_sang", "don_vi": null, "luc": luc, "hop_le": true}))).collect())
        })
    }

    /// Không rõ người gọi thì không mở sổ của ai cả.
    fn thuc_hien(&self, _: String, _: String, _: Map<String, Value>) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move { Ok(json!({"ok": false, "loi": "Không rõ ai đang gọi nên không mở được sổ."})) })
    }

    fn thuc_hien_cho(&self, nguoi: String, id: String, viec: String, ts: Map<String, Value>) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move {
            let co = khai(&self.tien_to).iter().any(|t| {
                t["id"] == id.as_str() && t["tinh_nang"].as_array().is_some_and(|ds| ds.iter().any(|h| h["hanh_dong"] == viec.as_str()))
            });
            if !co || nguoi.is_empty() {
                return self.thuc_hien(id, viec, ts).await;
            }
            let tep = self.tep.clone();
            let kq = tokio::task::spawn_blocking(move || chay(&tep, &nguoi, &viec, &ts).map_err(Loi::cau)).await;
            Ok(kq.unwrap_or_else(|_| Err("Sổ chi tiêu gặp lỗi, chưa ghi gì.".into())).unwrap_or_else(|e| json!({"ok": false, "loi": e})))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hu(id: i64, ty_le: f64, bu: i64, db: i64) -> Hu {
        Hu { id, ten: format!("h{id}"), ty_le, thu_tu: id, thu_tu_bu: bu, thu_tu_dac_biet: db }
    }

    #[test]
    fn bu_theo_thu_tu_va_chi_phi_dac_biet() {
        let ds = [hu(1, 60.0, 3, 0), hu(2, 30.0, 1, 0), hu(3, 10.0, 2, 1)];
        // Hũ 1 vượt 50: hũ 2 bị rút trước tới cạn, rồi tới hũ 3.
        let (x, thieu, _) = chia_hu(&ds, 1000, 0, |i| [650, 260, 0][i as usize - 1]);
        assert_eq!((x[0].duoc_bu, x[0].bu_tu.clone(), x[0].hieu_luc(), thieu), (50, vec![(1, 40), (2, 10)], 650, 0));
        // Chi phí đặc biệt 150 vượt hũ hứng 100, phần thiếu 50 rút của hũ 2; tổng tiền không tự sinh ra hay mất đi.
        let (x, thieu, chua) = chia_hu(&ds, 1000, 150, |_| 0);
        assert_eq!((x[2].han_muc, x[1].da_nhuong, thieu, chua), (0, 50, 50, 0));
        assert_eq!(x.iter().map(HuKy::hieu_luc).sum::<i64>(), 850);
        assert_eq!(chia_hu(&ds, 1000, 2000, |_| 0).2, 1000);
    }

    #[test]
    fn ky_theo_ngay_luong() {
        let d = |s: &str| NaiveDate::parse_from_str(s, "%Y-%m-%d").expect("ngày");
        assert_eq!(nhan_ky(d("2026-01-04"), 5), "2025-12");
        assert_eq!(nhan_ky(d("2026-01-05"), 5), "2026-01");
        assert_eq!(nhan_ky(d("2026-03-31"), 28), "2026-03");
        assert_eq!(nhan_ky(d("2026-03-27"), 28), "2026-02");
        assert_eq!(lui_ky("2026-02", 3).as_deref(), Some("2025-11"));
        assert_eq!((dong(1_234_567), dong(-50), dong(100_000)), ("1.234.567 đ".into(), "-50 đ".into(), "100.000 đ".into()));
    }
}
