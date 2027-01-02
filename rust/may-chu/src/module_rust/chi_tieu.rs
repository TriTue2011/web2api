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

/// Bằng mức mặc định của cột `so.luong` trong `LUOC_DO`.
const LUONG_MAC_DINH: i64 = 10_000_000;
const LUOC_DO: &str = "
CREATE TABLE IF NOT EXISTS so (id INTEGER PRIMARY KEY AUTOINCREMENT, ten TEXT NOT NULL, chu TEXT, luong INTEGER NOT NULL DEFAULT 10000000,
    ngay_bat_dau INTEGER NOT NULL DEFAULT 1, nguong TEXT NOT NULL DEFAULT '[0.65, 0.8, 1.0]', tao_luc TEXT NOT NULL);
CREATE UNIQUE INDEX IF NOT EXISTS so_chu ON so (chu) WHERE chu IS NOT NULL;
CREATE TABLE IF NOT EXISTS luong_ky (so_id INTEGER NOT NULL, ngay TEXT NOT NULL, luong INTEGER NOT NULL,
    PRIMARY KEY (so_id, ngay));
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

/// Ngày bắt đầu của một kỳ theo ngày bắt đầu kỳ đang áp dụng.
fn dau_ky(ky: &str, ngay_bd: u32) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(&format!("{ky}-01"), "%Y-%m-%d").ok()?.with_day(ngay_bd)
}

fn lui_ky(ky: &str, lui: u32) -> Option<String> {
    let d = NaiveDate::parse_from_str(&format!("{ky}-01"), "%Y-%m-%d").ok()?;
    Some(d.checked_sub_months(Months::new(lui))?.format("%Y-%m").to_string())
}

#[test]
fn luong_khai_lan_dau_tinh_cho_ca_cac_ky_truoc() {
    let mut kho = Connection::open_in_memory().expect("mở kho");
    kho.execute_batch(LUOC_DO).expect("tạo bảng");
    let tx = kho.transaction().expect("giao dịch");
    let so = So::mo(&tx, "so_gia").ok().expect("mở sổ");
    let truoc = lui_ky(&so.ky_nay(), 2).expect("kỳ trước");
    so.luu_cau_hinh(json!({"luong": 30_000_000}).as_object().expect("tham số")).ok().expect("lưu");
    let so = So::mo(&tx, "so_gia").ok().expect("mở lại sổ");
    assert_eq!(so.xem_ngan_sach(&truoc).ok().expect("kỳ trước")["luong"], 30_000_000);
}

#[test]
fn doi_luong_va_moc_ky_truoc_va_sau_ngay_muoi() {
    use chrono::TimeZone;

    for (ngay, moc) in [(6, "2026-04-01"), (16, "2026-04-10")] {
        let mut kho = Connection::open_in_memory().expect("mở kho");
        kho.execute_batch(LUOC_DO).expect("tạo bảng");
        let tx = kho.transaction().expect("giao dịch");
        let mo = || {
            let mut so = So::mo(&tx, "so_gia").ok().expect("mở sổ");
            so.bay_gio = NHA.with_ymd_and_hms(2026, 4, ngay, 12, 0, 0).single().expect("ngày");
            so
        };
        let luu = |ts: Value| {
            mo().luu_cau_hinh(ts.as_object().expect("tham số")).ok().expect("lưu cấu hình");
        };
        luu(json!({"luong": 10_000_000}));
        luu(json!({"luong": 20_000_000, "ngay_bat_dau": 1}));
        luu(json!({"luong": 15_000_000, "ngay_bat_dau": 10}));
        let so = mo();
        assert_eq!(so.xem_ngan_sach(&so.ky_nay()).ok().expect("kỳ hiện tại")["luong"], 15_000_000);
        let ngay_moi: String = tx.query_row(
            "SELECT ngay FROM luong_ky WHERE so_id=?1 AND luong=15000000 ORDER BY ngay DESC LIMIT 1",
            [so.id],
            |r| r.get(0),
        ).expect("mốc lương");
        assert_eq!(ngay_moi, moc);
        luu(json!({"ngay_bat_dau": 1}));
        assert_eq!(mo().xem_ngan_sach("2026-03").ok().expect("kỳ trước")["luong"], 10_000_000);
        assert_eq!(mo().xem_ngan_sach("2026-04").ok().expect("kỳ này")["luong"], 15_000_000);
        if ngay > 10 {
            luu(json!({"ngay_bat_dau": 10}));
            assert_eq!(mo().xem_ngan_sach("2026-03").ok().expect("kỳ trước")["luong"], 20_000_000);
        }
    }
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
    /// Chi phí đặc biệt và khoản chi của hũ đã ẩn chưa có chỗ bù.
    thieu_chua_bu: i64,
    /// (vị trí hũ nhường, số tiền)
    bu_tu: Vec<(usize, i64)>,
}

/// Ngưỡng đã làm tròn tới phần nghìn; nhân chéo để không lệch đúng mốc.
fn cham_nguong(da_chi: i64, han_muc: i64, ty_le: f64) -> bool {
    i128::from(da_chi) * 1000 >= i128::from(han_muc) * (ty_le * 1000.0).round() as i128
}

impl HuKy {
    fn truoc_bu(&self) -> i64 {
        self.han_muc - self.da_nhuong
    }

    fn hieu_luc(&self) -> i64 {
        self.truoc_bu() + self.duoc_bu
    }

    fn con_lai(&self) -> i64 {
        self.hieu_luc() - self.da_chi - self.thieu_chua_bu
    }

    fn phan_tram(&self) -> f64 {
        match self.hieu_luc() {
            0 if self.da_chi > 0 || self.da_nhuong > 0 => 100.0,
            0 => 0.0,
            h => tron(self.da_chi as f64 / h as f64 * 100.0, 1),
        }
    }

    /// Xét ngưỡng sau khi nhường, trước khi nhận bù.
    fn cham(&self, ty_le: f64) -> bool {
        self.da_chi > 0 && cham_nguong(self.da_chi, self.truoc_bu(), ty_le)
    }
}

/// Trừ chi phí đặc biệt vào các hũ hứng, phần thiếu, khoản chi của hũ đã ẩn và phần các hũ chi quá
/// thì rút từ hũ còn dư theo thứ tự bù.
/// Trả (tình hình từng hũ, chi phí đặc biệt vượt các hũ hứng, phần trong đó vẫn chưa có chỗ bù).
fn chia_hu(hu: &[Hu], thu_nhap: i64, dac_biet: i64, chi_an: i64, da_chi: impl Fn(i64) -> i64) -> (Vec<HuKy>, i64, i64) {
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
    // Khoản chi của hũ đã ẩn đã tiêu thật: rút bù như phần thiếu, để tổng còn lại của các hũ khớp tổng kỳ.
    let thieu_chi_an = rut(&mut ds, chi_an).1;
    // Hết tiền bù thì hũ đầu theo thứ tự bù giữ phần dư âm.
    if let Some(&i) = thu_tu.first() {
        ds[i].thieu_chua_bu = chua_bu + thieu_chi_an;
    }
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
    id: i64,
    ten: String,
    luong: i64,
    ngay_bd: u32,
    nguong: Vec<f64>,
    tao_luc: String,
    bay_gio: DateTime<chrono_tz::Tz>,
}

impl<'a> So<'a> {
    fn mo(tx: &'a Transaction<'a>, nguoi: &str) -> Kq<Self> {
        let bay_gio = Utc::now().with_timezone(&NHA);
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
        let so = tx.query_row("SELECT id, ten, luong, ngay_bat_dau, nguong, tao_luc FROM so WHERE chu=?1", [nguoi], |r| {
            Ok(Self {
                tx,
                id: r.get(0)?,
                ten: r.get(1)?,
                luong: r.get(2)?,
                ngay_bd: r.get::<_, i64>(3)?.clamp(1, 28) as u32,
                nguong: serde_json::from_str(&r.get::<_, String>(4)?).unwrap_or_default(),
                tao_luc: r.get(5)?,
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

    /// Hũ theo mã hoặc theo tên không dấu, bỏ qua dấu nối và dấu câu («thiet_yeu»); tên gõ thiếu thì chỉ nhận khi chỉ khớp một hũ.
    fn tim_hu(&self, v: &Value) -> Kq<Hu> {
        let mut ds = self.ds_hu()?;
        let s = v.as_str().map_or_else(|| v.to_string(), |s| s.trim().to_string());
        if let Some(i) = s.parse::<i64>().ok().and_then(|n| ds.iter().position(|h| h.id == n)) {
            return Ok(ds.swap_remove(i));
        }
        let gon = |s: &str| khong_dau(&s.replace(|c: char| !c.is_alphanumeric(), " "));
        // Tên chỉ có ký hiệu thì bỏ dấu câu là rỗng, mà rỗng khớp nhau hết: giữ nguyên tên.
        let gon = |s: &str| Some(gon(s)).filter(|g| !g.is_empty()).unwrap_or_else(|| khong_dau(s));
        let can = gon(&s);
        let khop = |f: &dyn Fn(&str) -> bool| -> Vec<usize> { (0..ds.len()).filter(|i| f(&gon(&ds[*i].ten))).collect() };
        let mut trung = khop(&|t| t == can);
        if trung.is_empty() && !can.is_empty() {
            trung = khop(&|t| t.contains(&can));
        }
        match trung.as_slice() {
            [i] => Ok(ds.swap_remove(*i)),
            _ => {
                let ten: Vec<&str> = ds.iter().map(|h| h.ten.as_str()).collect();
                hong(format!("Không rõ hũ «{}». Chép đúng một tên trong các hũ này: {}. Không rõ hũ nào thì hỏi người dùng.", sach(&s, 60), ten.join("; ")))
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

    /// Lương hiệu lực của một kỳ theo ngày hiệu lực gốc đã lưu: mức ghi gần nhất mà ngày hiệu lực
    /// không muộn hơn ngày cuối kỳ (ranh giới kỳ theo ngày bắt đầu đang áp dụng); kỳ trước mọi mức
    /// đã ghi thì lấy mức sớm nhất đã biết, chưa ghi mức nào thì lương hiện tại của sổ.
    fn luong_ky(&self, ky: &str) -> Kq<i64> {
        self.luong_ky_bd(ky, self.ngay_bd)
    }

    fn luong_ky_bd(&self, ky: &str, ngay_bd: u32) -> Kq<i64> {
        let het = dau_ky(ky, ngay_bd)
            .and_then(|d| d.checked_add_months(Months::new(1)))
            .and_then(|d| d.checked_sub_days(Days::new(1)))
            .map(|d| d.to_string())
            .unwrap_or_default();
        let tim = |dieu_kien: &str, thu_tu: &str| -> Kq<Option<i64>> {
            let sql = format!("SELECT luong FROM luong_ky WHERE so_id=?1 AND ngay{dieu_kien}?2 ORDER BY ngay {thu_tu} LIMIT 1");
            Ok(self.tx.query_row(&sql, params![self.id, het], |r| r.get(0)).optional()?)
        };
        if let Some(l) = tim("<=", "DESC")? {
            return Ok(l);
        }
        Ok(tim(">", "ASC")?.unwrap_or(self.luong))
    }

    fn thu_nhap(&self, ky: &str) -> Kq<i64> {
        Ok(self.luong_ky(ky)? + self.tong(Bang::ThuNhapThem, ky)?)
    }

    fn tinh(&self, ky: &str) -> Kq<NganSach> {
        let hu = self.ds_hu()?;
        let (thu_nhap, dac_biet, chi) = (self.thu_nhap(ky)?, self.tong(Bang::ChiPhiDacBiet, ky)?, self.chi_theo_hu(ky)?);
        let chi_an: i64 = chi.iter().filter(|(id, _)| !hu.iter().any(|h| h.id == **id)).map(|(_, n)| *n).sum();
        let (ds, thieu, chua_bu) = chia_hu(&hu, thu_nhap, dac_biet, chi_an, |id| chi.get(&id).copied().unwrap_or(0));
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
        let mut nguong = self.nguong.clone();
        nguong.sort_by(f64::total_cmp);
        // Mọi mốc đã chạm trong các ngưỡng đã đặt, không chỉ ngưỡng thấp nhất.
        let moc = |cham: &dyn Fn(f64) -> bool| nguong.iter().copied().filter(|t| cham(*t)).collect::<Vec<_>>();
        let pc = |ds: &[f64]| {
            ds.iter()
                .map(|t| {
                    let p = tron(t * 100.0, 1);
                    if p.fract() == 0.0 { format!("{p:.0}%") } else { format!("{p:.1}%") }
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        for (h, x) in n.hu.iter().zip(&n.ds) {
            let da_cham = moc(&|t| x.cham(t));
            if !da_cham.is_empty() {
                let bu = if x.duoc_bu > 0 { format!(" Đã tự bù {} từ hũ khác.", dong(x.duoc_bu)) } else { String::new() };
                ra.push(format!(
                    "Hũ «{}» đã chi {} trên hạn mức {} (hiệu lực {}), chạm ngưỡng {}.{bu}",
                    h.ten, dong(x.da_chi), dong(x.han_muc), dong(x.hieu_luc()), pc(&da_cham)
                ));
            }
        }
        let da_cham_tong = moc(&|t| if n.tong > 0 { cham_nguong(n.da_chi, n.tong, t) } else { n.ty_le() >= t });
        if n.con_lai() < 0 {
            // Vượt tổng vẫn phải nói các mốc đã chạm: ngưỡng đặt được trên 100%.
            let moc_da_cham = if da_cham_tong.is_empty() { String::new() } else { format!(" (chạm ngưỡng {})", pc(&da_cham_tong)) };
            ra.push(format!("Đã chi vượt tổng ngân sách kỳ {}{moc_da_cham}.", dong(-n.con_lai())));
        } else if !da_cham_tong.is_empty() {
            let con = if n.ky == self.ky_nay() {
                let (ngay, sau) = self.con_ngay();
                format!(" cho {ngay} ngày tới kỳ {} (khoảng {} mỗi ngày)", sau.format("%d/%m"), dong(n.con_lai() / ngay))
            } else {
                String::new()
            };
            ra.push(format!("Đã dùng {:.0}% tổng ngân sách kỳ (chạm ngưỡng {}), còn {}{con}.", n.ty_le() * 100.0, pc(&da_cham_tong), dong(n.con_lai())));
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
                    "con_lai": x.con_lai(), "ty_le_da_dung_phan_tram": x.phan_tram(), "duoc_bu": x.duoc_bu,
                    "da_nhuong": x.da_nhuong, "bu_tu": n.bu_tu(x)})
            })
            .collect();
        let mut ra = json!({"thang": ky, "ten_so": self.ten, "luong": self.luong_ky(ky)?, "ngay_bat_dau": self.ngay_bd, "thu_nhap_ky": n.thu_nhap, "hu": hu,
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
        // Kỳ của ngày tạo sổ; đọc không được thì coi sổ đã có từ trước cả ba kỳ.
        let ky_tao = NaiveDate::parse_from_str(self.tao_luc.get(..10).unwrap_or_default(), "%Y-%m-%d")
            .map(|d| nhan_ky(d, self.ngay_bd))
            .unwrap_or_default();
        let mut thuc: BTreeMap<i64, f64> = BTreeMap::new();
        // Tuổi sổ tính cả kỳ không chi; trung bình chỉ tính kỳ có chi.
        let mut so_ky_co_so = 0_u32;
        let mut so_ky_co_chi = 0_u32;
        for lui in 1..=3 {
            let k = lui_ky(&ky, lui).unwrap_or_default();
            if k < ky_tao {
                break;
            }
            so_ky_co_so += 1;
            let ds = self.chi_theo_hu(&k)?;
            if ds.is_empty() {
                continue;
            }
            let tn = self.thu_nhap(&k)?;
            if tn > 0 {
                so_ky_co_chi += 1;
                for (hu, chi) in ds {
                    *thuc.entry(hu).or_default() += chi as f64 / tn as f64 * 100.0;
                }
            }
        }
        for t in thuc.values_mut() {
            *t /= f64::from(so_ky_co_chi);
        }
        thuc.retain(|id, _| n.hu.iter().any(|h| h.id == *id));
        let mut loi = self.canh_bao(&n);
        for h in &n.hu {
            if let Some(t) = thuc.get(&h.id).filter(|t| (**t - h.ty_le).abs() >= 5.0) {
                let huong = if *t < h.ty_le { "giảm" } else { "tăng" };
                loi.push(format!(
                    "Hũ «{}»: {so_ky_co_chi} kỳ gần đây chi trung bình {t:.1}% thu nhập, đang đặt {:.1}%; cân nhắc {huong} khoảng {:.0} điểm %.",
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
        Ok(json!({"thang": ky, "de_xuat": loi, "co_du_lieu_ba_ky": so_ky_co_so == 3, "phan_bo": de}))
    }

    /// Khoản thêm làm vượt tổng ngân sách kỳ thì chưa ghi, trả câu hỏi lại cho người dùng.
    fn hoi_vuot(&self, ts: &Map<String, Value>, ky: &str, them: i64) -> Kq<Option<Value>> {
        if ts.get("xac_nhan_vuot_tong") == Some(&json!(true)) {
            return Ok(None);
        }
        let n = self.tinh(ky)?;
        let vuot = them - n.con_lai();
        if vuot <= 0 {
            return Ok(None);
        }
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
        let Some(h) = ts.get("hu") else {
            let ten: Vec<String> = self.ds_hu()?.into_iter().map(|h| h.ten).collect();
            return hong(format!("Chưa ghi vì thiếu hũ. Các hũ: {}. Khoản chi hợp rõ một hũ thì ghi vào hũ đó và nói là hũ nào; không rõ thì hỏi người dùng.", ten.join("; ")));
        };
        let h = self.tim_hu(h)?;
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
            "han_muc_ky": x.hieu_luc(), "con_lai": x.con_lai(), "ty_le_da_dung_phan_tram": x.phan_tram(),
            "trang_thai": if x.cham(1.0) { "vuot_han_muc" } else if x.cham(0.8) { "canh_bao_80" } else { "binh_thuong" },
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
        // `ngay` bỏ trống chỉ là không đổi ngày, không phải chuyển khoản về hôm nay; yêu cầu chỉ có
        // `ngay` trống vẫn được nhận như trước, chỉ là ngày cũ được giữ nguyên.
        let doi_ngay = ts.get("ngay").and_then(Value::as_str).is_some_and(|n| !n.trim().is_empty());
        if !["hu", "so_tien", "ghi_chu", "ngay"].iter().any(|k| ts.contains_key(*k)) {
            return hong("Không có gì để sửa.");
        }
        let hu = ts.get("hu").map(|h| self.tim_hu(h)).transpose()?.map(|h| h.id);
        let n = ts.get("so_tien").map_or(Ok(cu), |v| tien(v, "Số tiền"))?;
        let ghi_chu = ts.get("ghi_chu").map(|g| chu(g, "Ghi chú", 500, false)).transpose()?;
        let (luc, ky) = if doi_ngay { self.luc_chi(ts)? } else { (luc_cu, ky_cu.clone()) };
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
        if !["ten", "ty_le", "thu_tu", "thu_tu_bu", "thu_tu_dac_biet"].iter().any(|k| ts.contains_key(*k)) {
            return hong("Không có gì để sửa.");
        }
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
        let bd_moi = ts.get("ngay_bat_dau").and_then(Value::as_i64).map(|n| n.clamp(1, 28) as u32);
        if let Some(bd) = bd_moi
            && bd != self.ngay_bd
        {
            // Nếu kỳ mới bắt đầu sớm hơn, ghi lương theo đầu kỳ cũ rồi mới đổi mốc, cùng giao dịch.
            if let Some(muc) = luong
                && dau_ky(&nhan_ky(self.hom_nay(), bd), bd) < dau_ky(&self.ky_nay(), self.ngay_bd)
            {
                self.luu_cau_hinh(&Map::from_iter([("luong".into(), json!(muc))]))?;
                let mut con_lai = ts.clone();
                con_lai.remove("luong");
                return self.luu_cau_hinh(&con_lai);
            }
            // Nhãn kỳ của mọi khoản đã ghi tính lại từ ngày giao dịch, trong cùng giao dịch này.
            for bang in [Bang::Chi, Bang::ThuNhapThem, Bang::ChiPhiDacBiet] {
                let ds = cac_dong(self.tx, &format!("SELECT id, thoi_gian, thang FROM {} WHERE so_id=?1", bang.ten()), [self.id])?;
                for dong in ds {
                    let ngay = dong["thoi_gian"].as_str().and_then(|t| t.get(..10)).unwrap_or_default();
                    if let Ok(d) = NaiveDate::parse_from_str(ngay, "%Y-%m-%d") {
                        let ky = nhan_ky(d, bd);
                        if dong["thang"].as_str() != Some(ky.as_str()) {
                            let sql = format!("UPDATE {} SET thang=?1 WHERE id=?2 AND so_id=?3", bang.ten());
                            self.tx.execute(&sql, params![ky, dong["id"].as_i64(), self.id])?;
                        }
                    }
                }
            }
            // Lịch sử lương lưu ngày hiệu lực gốc nên đổi ngày bắt đầu kỳ không đụng tới: nhãn kỳ
            // là dữ liệu suy ra, dựng lại lịch sử từ nhãn sẽ làm trôi mốc tăng lương qua lại.
        }
        if let Some(moi) = luong {
            // Mức cũ giữ cho các kỳ trước, mức mới hiệu lực từ ngày đầu kỳ hiện tại (theo ngày bắt
            // đầu kỳ sắp lưu), lưu đúng ngày hiệu lực gốc ấy. Lưu lại đúng mức đang có cũng sửa
            // lịch sử nếu kỳ hiện tại đang mang mức khác, và mọi mức hiệu lực từ ngày đầu kỳ hiện
            // tại trở đi bị xoá để lương không tự quay về mức cũ ở kỳ sau.
            let bd = bd_moi.unwrap_or(self.ngay_bd);
            let ky_hien = nhan_ky(self.hom_nay(), bd);
            let dau = dau_ky(&ky_hien, bd).unwrap_or_else(|| self.hom_nay());
            let het = dau
                .checked_add_months(Months::new(1))
                .and_then(|d| d.checked_sub_days(Days::new(1)))
                .unwrap_or(dau);
            let co_muc_tuong_lai: bool = self.tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM luong_ky WHERE so_id=?1 AND ngay>?2)",
                params![self.id, het.to_string()],
                |r| r.get(0),
            )?;
            let chua_khai: bool =
                self.tx.query_row("SELECT NOT EXISTS(SELECT 1 FROM luong_ky WHERE so_id=?1)", [self.id], |r| r.get(0))?;
            if chua_khai || moi != self.luong || self.luong_ky_bd(&ky_hien, bd)? != moi || co_muc_tuong_lai {
                let dau_truoc = dau.checked_sub_months(Months::new(1)).unwrap_or(dau);
                // Sổ còn mức mặc định là người dùng chưa khai lương lần nào: mức khai đầu tính cho cả các kỳ trước.
                let muc_truoc = if self.luong == LUONG_MAC_DINH { moi } else { self.luong };
                self.tx.execute(
                    "INSERT INTO luong_ky (so_id, ngay, luong) SELECT ?1, ?2, ?3 WHERE NOT EXISTS (SELECT 1 FROM luong_ky WHERE so_id=?1)",
                    params![self.id, dau_truoc.to_string(), muc_truoc],
                )?;
                self.tx.execute("DELETE FROM luong_ky WHERE so_id=?1 AND ngay>=?2", params![self.id, dau.to_string()])?;
                self.tx.execute(
                    "INSERT INTO luong_ky (so_id, ngay, luong) VALUES (?1, ?2, ?3)",
                    params![self.id, dau.to_string(), moi],
                )?;
            }
        }
        self.tx.execute(
            "UPDATE so SET ten=COALESCE(?1, ten), luong=COALESCE(?2, luong), ngay_bat_dau=COALESCE(?3, ngay_bat_dau), nguong=COALESCE(?4, nguong) WHERE id=?5",
            params![ten, luong, bd_moi, nguong, self.id],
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
    let mut c = Connection::open(tep)?;
    c.busy_timeout(Duration::from_secs(10))?;
    c.execute_batch(LUOC_DO)?;
    let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // Sổ cũ lưu lịch sử lương theo nhãn kỳ: chuyển một lần sang ngày hiệu lực gốc, lấy ngày bắt
    // đầu kỳ của sổ lúc chuyển làm ngày hiệu lực của từng mức; từ đó đổi ngày bắt đầu kỳ không
    // còn dựng lại lịch sử nữa.
    let bang_cu: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('luong_ky') WHERE name='thang')",
        [],
        |r| r.get(0),
    )?;
    if bang_cu {
        tx.execute_batch(
            "CREATE TABLE luong_ky_moi (so_id INTEGER NOT NULL, ngay TEXT NOT NULL, luong INTEGER NOT NULL,
                PRIMARY KEY (so_id, ngay));
             INSERT OR IGNORE INTO luong_ky_moi (so_id, ngay, luong)
                SELECT lk.so_id, printf('%s-%02d', lk.thang, COALESCE(s.ngay_bat_dau, 1)), lk.luong
                FROM luong_ky lk LEFT JOIN so s ON s.id = lk.so_id;
             DROP TABLE luong_ky;
             ALTER TABLE luong_ky_moi RENAME TO luong_ky;",
        )?;
    }
    tx.commit()?;
    Ok(c)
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
    let hd = |ten: &str, mo_ta: &str, thuoc: Value, can: &[&str]| {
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
            json!({"hu": hu, "so_tien": so, "ghi_chu": chu, "ngay": ngay, "xac_nhan_vuot_tong": vuot}), &["so_tien"]),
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
        let (x, thieu, _) = chia_hu(&ds, 1000, 0, 0, |i| [650, 260, 0][i as usize - 1]);
        assert_eq!((x[0].duoc_bu, x[0].bu_tu.clone(), x[0].hieu_luc(), thieu), (50, vec![(1, 40), (2, 10)], 650, 0));
        // Chi phí đặc biệt 150 vượt hũ hứng 100, phần thiếu 50 rút của hũ 2; tổng tiền không tự sinh ra hay mất đi.
        let (x, thieu, chua) = chia_hu(&ds, 1000, 150, 0, |_| 0);
        assert_eq!((x[2].han_muc, x[1].da_nhuong, thieu, chua), (0, 50, 50, 0));
        assert_eq!(x.iter().map(HuKy::hieu_luc).sum::<i64>(), 850);
        assert_eq!(chia_hu(&ds, 1000, 2000, 0, |_| 0).2, 1000);
        // Chi 100 của hũ đã ẩn rút từ hũ 2 (bị rút đầu tiên): tổng hiệu lực còn 900, khớp 1000 trừ khoản đã tiêu.
        let (x, _, _) = chia_hu(&ds, 1000, 0, 100, |_| 0);
        assert_eq!((x[1].da_nhuong, x.iter().map(HuKy::hieu_luc).sum::<i64>()), (100, 900));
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
