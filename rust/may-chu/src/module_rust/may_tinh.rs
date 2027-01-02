//! Máy tính thuần cho trợ lý: biểu thức, trả nợ góp đều, tích luỹ lãi kép.
//! Không mạng, không tệp, không đồng hồ; kết quả chỉ gồm số và khoá.

use serde_json::{Map, Value, json};

const TIEN_TOI_DA: f64 = 1e15;
const LAI_TOI_DA: f64 = 1000.0;
const THANG_TOI_DA: i64 = 600;
const SAU_TOI_DA: usize = 50;

pub(super) fn lam(viec: &str, ts: &Map<String, Value>) -> Option<Result<Value, String>> {
    match viec {
        "tinh" => Some(tinh_viec(ts)),
        "tra_no" => Some(tra_no(ts)),
        "tich_luy" => Some(tich_luy(ts)),
        _ => None,
    }
}

fn khoa_la(ts: &Map<String, Value>, cho_phep: &[&str]) -> Result<(), String> {
    if ts.keys().any(|k| !cho_phep.contains(&k.as_str())) {
        return Err("Tham số không hợp lệ.".into());
    }
    Ok(())
}

fn so_tho(ts: &Map<String, Value>, khoa: &str) -> Result<Option<f64>, String> {
    match ts.get(khoa) {
        None => Ok(None),
        Some(v) => v
            .as_f64()
            .filter(|x| x.is_finite())
            .map(Some)
            .ok_or_else(|| format!("Tham số {khoa} phải là số.")),
    }
}

/// Tiền nguyên đồng; số lẻ được làm tròn tới đồng gần nhất.
fn tien(ts: &Map<String, Value>, khoa: &str, bat_buoc: bool, duong: bool) -> Result<i128, String> {
    let Some(v) = so_tho(ts, khoa)? else {
        return if bat_buoc { Err(format!("Thiếu tham số {khoa}.")) } else { Ok(0) };
    };
    if !(0.0..=TIEN_TOI_DA).contains(&v) || (duong && v <= 0.0) {
        return Err(format!("Tham số {khoa} ngoài khoảng cho phép."));
    }
    let tron = v.round() as i128;
    if duong && tron <= 0 {
        return Err(format!("Tham số {khoa} ngoài khoảng cho phép."));
    }
    Ok(tron)
}

fn lai(ts: &Map<String, Value>) -> Result<f64, String> {
    let v = so_tho(ts, "lai_phan_tram_nam")?.ok_or("Thiếu tham số lai_phan_tram_nam.")?;
    if !(0.0..=LAI_TOI_DA).contains(&v) {
        return Err("Tham số lai_phan_tram_nam ngoài khoảng cho phép.".into());
    }
    Ok(v)
}

fn so_thang(ts: &Map<String, Value>) -> Result<Option<i64>, String> {
    match so_tho(ts, "so_thang")? {
        None => Ok(None),
        Some(v) if v.fract() == 0.0 && (1.0..=THANG_TOI_DA as f64).contains(&v) => Ok(Some(v as i64)),
        Some(_) => Err("Tham số so_thang phải là số nguyên từ 1 tới 600.".into()),
    }
}

fn so_json(x: i128) -> Result<Value, String> {
    i64::try_from(x).map(Value::from).map_err(|_| "Kết quả quá lớn.".to_string())
}

/// Lãi một tháng, làm tròn tới đồng.
fn lai_thang(du: i128, lai_nam: f64) -> i128 {
    (du as f64 * lai_nam / 1200.0).round() as i128
}

fn tinh_viec(ts: &Map<String, Value>) -> Result<Value, String> {
    khoa_la(ts, &["bieu_thuc"])?;
    let s = ts
        .get("bieu_thuc")
        .ok_or("Thiếu tham số bieu_thuc.")?
        .as_str()
        .ok_or("Tham số bieu_thuc phải là chuỗi.")?;
    if s.is_empty() || s.chars().count() > 300 {
        return Err("Biểu thức phải dài từ 1 tới 300 ký tự.".into());
    }
    let x = tinh(s)?;
    let ket_qua = if x.fract() == 0.0 && x.abs() <= 9e15 { json!(x as i64) } else { json!(x) };
    Ok(json!({"ok": true, "ket_qua": ket_qua}))
}

fn tra_no(ts: &Map<String, Value>) -> Result<Value, String> {
    khoa_la(ts, &["so_no", "lai_phan_tram_nam", "tra_moi_thang", "so_thang"])?;
    let so_no = tien(ts, "so_no", true, true)?;
    let lai_nam = lai(ts)?;
    let co_tra = ts.contains_key("tra_moi_thang");
    let co_thang = ts.contains_key("so_thang");
    if co_tra == co_thang {
        return Err("Cần đúng một trong tra_moi_thang và so_thang.".into());
    }
    if co_tra {
        let tra = tien(ts, "tra_moi_thang", true, true)?;
        if tra <= lai_thang(so_no, lai_nam) {
            return Err("Trả không đủ tiền lãi, nợ không bao giờ hết.".into());
        }
        let (mut du, mut tong_lai) = (so_no, 0i128);
        for thang in 1..=THANG_TOI_DA {
            let l = lai_thang(du, lai_nam);
            du += l;
            tong_lai += l;
            let tra_thang = tra.min(du);
            du -= tra_thang;
            if du == 0 {
                return Ok(json!({"ok": true, "so_thang": thang, "tong_lai": so_json(tong_lai)?,
                    "tong_tra": so_json(so_no + tong_lai)?, "thang_cuoi_tra": so_json(tra_thang)?}));
            }
        }
        Err("Quá 600 tháng mà chưa hết nợ.".into())
    } else {
        let thang = so_thang(ts)?.ok_or("Thiếu tham số so_thang.")?;
        let tra = if lai_nam == 0.0 {
            (so_no + thang as i128 - 1) / thang as i128
        } else {
            // Khoản trả đều theo công thức niên kim, làm tròn lên đồng.
            let r = lai_nam / 1200.0;
            let mau = -(-(thang as f64) * r.ln_1p()).exp_m1();
            ((so_no as f64 * r / mau) - 1e-9).ceil() as i128
        };
        let (mut du, mut tong_lai, mut thang_cuoi) = (so_no, 0i128, 0i128);
        for t in 1..=thang {
            let l = lai_thang(du, lai_nam);
            du += l;
            tong_lai += l;
            let tra_thang = if t == thang { du } else { tra.min(du) };
            du -= tra_thang;
            if tra_thang > 0 {
                thang_cuoi = tra_thang;
            }
        }
        Ok(json!({"ok": true, "so_thang": thang, "tra_moi_thang": so_json(tra)?,
            "tong_lai": so_json(tong_lai)?, "tong_tra": so_json(so_no + tong_lai)?,
            "thang_cuoi_tra": so_json(thang_cuoi)?}))
    }
}

fn tich_luy(ts: &Map<String, Value>) -> Result<Value, String> {
    khoa_la(ts, &["von_dau", "gop_moi_thang", "lai_phan_tram_nam", "so_thang", "muc_tieu"])?;
    let von = tien(ts, "von_dau", false, false)?;
    let gop = tien(ts, "gop_moi_thang", false, false)?;
    let lai_nam = lai(ts)?;
    let co_thang = ts.contains_key("so_thang");
    let co_muc = ts.contains_key("muc_tieu");
    if co_thang == co_muc {
        return Err("Cần đúng một trong so_thang và muc_tieu.".into());
    }
    let muc = if co_muc { Some(tien(ts, "muc_tieu", true, true)?) } else { None };
    let gioi_han = if co_thang { so_thang(ts)?.ok_or("Thiếu tham số so_thang.")? } else { THANG_TOI_DA };
    if let Some(m) = muc {
        if von >= m {
            return Ok(json!({"ok": true, "so_thang": 0, "so_du": so_json(von)?,
                "tong_gop": so_json(von)?, "tong_lai": 0}));
        }
    }
    let (mut du, mut tong_lai) = (von, 0i128);
    for thang in 1..=gioi_han {
        let l = lai_thang(du, lai_nam);
        du += l + gop;
        tong_lai += l;
        let du_muc = muc.is_some_and(|m| du >= m);
        if du_muc || thang == gioi_han && muc.is_none() {
            return Ok(json!({"ok": true, "so_thang": thang, "so_du": so_json(du)?,
                "tong_gop": so_json(von + gop * thang as i128)?, "tong_lai": so_json(tong_lai)?}));
        }
        if du > i64::MAX as i128 {
            return Err("Kết quả quá lớn.".into());
        }
    }
    Err("Quá 600 tháng mà chưa đủ mục tiêu.".into())
}

fn kiem(x: f64) -> Result<f64, String> {
    if x.is_finite() { Ok(x) } else { Err("Kết quả không hữu hạn.".into()) }
}

struct PhanTich {
    ky_tu: Vec<char>,
    vi: usize,
}

impl PhanTich {
    fn bo_trang(&mut self) {
        while self.ky_tu.get(self.vi).is_some_and(|c| c.is_whitespace()) {
            self.vi += 1;
        }
    }

    fn xem(&mut self) -> Option<char> {
        self.bo_trang();
        self.ky_tu.get(self.vi).copied()
    }

    fn an(&mut self, c: char) -> bool {
        if self.xem() == Some(c) {
            self.vi += 1;
            true
        } else {
            false
        }
    }

    fn bieu_thuc(&mut self, ngoac: usize) -> Result<f64, String> {
        let mut x = self.hang(ngoac)?;
        loop {
            match self.xem() {
                Some('+') => {
                    self.vi += 1;
                    x = kiem(x + self.hang(ngoac)?)?;
                }
                Some('-') => {
                    self.vi += 1;
                    x = kiem(x - self.hang(ngoac)?)?;
                }
                _ => return Ok(x),
            }
        }
    }

    fn hang(&mut self, ngoac: usize) -> Result<f64, String> {
        let mut x = self.am(ngoac, 0)?;
        loop {
            match self.xem() {
                Some('*' | '×') => {
                    self.vi += 1;
                    x = kiem(x * self.am(ngoac, 0)?)?;
                }
                Some('/' | '÷' | ':') => {
                    self.vi += 1;
                    let y = self.am(ngoac, 0)?;
                    if y == 0.0 {
                        return Err("Không chia được cho 0.".into());
                    }
                    x = kiem(x / y)?;
                }
                _ => return Ok(x),
            }
        }
    }

    /// Dấu âm đứng trước; `^` chặt hơn nên -2^2 là -(2^2).
    fn am(&mut self, ngoac: usize, sau: usize) -> Result<f64, String> {
        if self.an('-') {
            if sau >= SAU_TOI_DA {
                return Err("Biểu thức lồng quá sâu.".into());
            }
            kiem(-self.am(ngoac, sau + 1)?)
        } else {
            self.luy_thua(ngoac)
        }
    }

    /// `^` kết hợp phải: 2^3^2 là 2^(3^2).
    fn luy_thua(&mut self, ngoac: usize) -> Result<f64, String> {
        let co_so = self.phan_tram(ngoac)?;
        if self.an('^') {
            kiem(co_so.powf(self.am(ngoac, 0)?))
        } else {
            Ok(co_so)
        }
    }

    fn phan_tram(&mut self, ngoac: usize) -> Result<f64, String> {
        let mut x = self.nguyen_tu(ngoac)?;
        while self.an('%') {
            x /= 100.0;
        }
        Ok(x)
    }

    fn nguyen_tu(&mut self, ngoac: usize) -> Result<f64, String> {
        match self.xem() {
            Some('(') => {
                if ngoac >= SAU_TOI_DA {
                    return Err("Biểu thức lồng quá sâu.".into());
                }
                self.vi += 1;
                let x = self.bieu_thuc(ngoac + 1)?;
                if !self.an(')') {
                    return Err("Biểu thức không hợp lệ.".into());
                }
                Ok(x)
            }
            Some(c) if c.is_ascii_digit() || c == '.' => self.so(),
            _ => Err("Biểu thức không hợp lệ.".into()),
        }
    }

    fn so(&mut self) -> Result<f64, String> {
        let dau = self.vi;
        let mut co_chu_so = false;
        while self.ky_tu.get(self.vi).is_some_and(|c| c.is_ascii_digit()) {
            co_chu_so = true;
            self.vi += 1;
        }
        if self.ky_tu.get(self.vi) == Some(&'.') {
            self.vi += 1;
            while self.ky_tu.get(self.vi).is_some_and(|c| c.is_ascii_digit()) {
                co_chu_so = true;
                self.vi += 1;
            }
        }
        if !co_chu_so {
            return Err("Biểu thức không hợp lệ.".into());
        }
        let chu: String = self.ky_tu[dau..self.vi].iter().collect();
        kiem(chu.parse::<f64>().map_err(|_| "Biểu thức không hợp lệ.".to_string())?)
    }
}

fn tinh(s: &str) -> Result<f64, String> {
    if s.trim().is_empty() {
        return Err("Biểu thức không hợp lệ.".into());
    }
    if s.chars().count() > 300 {
        return Err("Biểu thức phải dài từ 1 tới 300 ký tự.".into());
    }
    let mut p = PhanTich { ky_tu: s.chars().collect(), vi: 0 };
    let x = p.bieu_thuc(0)?;
    if p.xem().is_some() {
        return Err("Biểu thức không hợp lệ.".into());
    }
    // Làm tròn 10 chữ số thập phân; số rất lớn giữ nguyên để không thành vô hạn.
    let tron = format!("{x:.10}").parse::<f64>().unwrap_or(x);
    if tron.is_finite() {
        Ok(if tron == 0.0 { 0.0 } else { tron })
    } else {
        Ok(x)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn goi(viec: &str, ts: Value) -> Result<Value, String> {
        lam(viec, ts.as_object().expect("đối tượng")).expect("có việc này")
    }

    #[test]
    fn tra_no_dung_so_da_tinh() {
        let v = goi("tra_no", json!({"so_no": 20000000, "lai_phan_tram_nam": 30, "tra_moi_thang": 2000000})).expect("đạt");
        assert_eq!(v, json!({"ok": true, "so_thang": 12, "tong_lai": 3306672, "tong_tra": 23306672, "thang_cuoi_tra": 1306672}));
        let v = goi("tra_no", json!({"so_no": 20000000, "lai_phan_tram_nam": 0, "tra_moi_thang": 3000000})).expect("đạt");
        assert_eq!(v, json!({"ok": true, "so_thang": 7, "tong_lai": 0, "tong_tra": 20000000, "thang_cuoi_tra": 2000000}));
        let v = goi("tra_no", json!({"so_no": 1000000000, "lai_phan_tram_nam": 10, "tra_moi_thang": 15000000})).expect("đạt");
        assert_eq!((v["so_thang"].as_i64(), v["tong_lai"].as_i64(), v["thang_cuoi_tra"].as_i64()), (Some(98), Some(465760589), Some(10760589)));
        let v = goi("tra_no", json!({"so_no": 20000000, "lai_phan_tram_nam": 30, "so_thang": 12})).expect("đạt");
        assert_eq!(v, json!({"ok": true, "so_thang": 12, "tra_moi_thang": 1949743, "tong_lai": 3396910,
            "tong_tra": 23396910, "thang_cuoi_tra": 1949737}));
        let v = goi("tra_no", json!({"so_no": 500000000, "lai_phan_tram_nam": 9, "so_thang": 240})).expect("đạt");
        assert_eq!((v["tra_moi_thang"].as_i64(), v["so_thang"].as_i64()), (Some(4498630), Some(240)));
        let loi = goi("tra_no", json!({"so_no": 20000000, "lai_phan_tram_nam": 30, "tra_moi_thang": 500000})).expect_err("không hết nợ");
        assert!(loi.contains("không bao giờ hết"), "{loi}");
    }

    #[test]
    fn tich_luy_dung_so_da_tinh() {
        let v = goi("tich_luy", json!({"von_dau": 100000000, "lai_phan_tram_nam": 6, "so_thang": 12})).expect("đạt");
        assert_eq!(v["so_du"].as_i64(), Some(106167783));
        let v = goi("tich_luy", json!({"gop_moi_thang": 5000000, "lai_phan_tram_nam": 6, "so_thang": 24})).expect("đạt");
        assert_eq!(v["so_du"].as_i64(), Some(127159779));
        let v = goi("tich_luy", json!({"gop_moi_thang": 5000000, "lai_phan_tram_nam": 6, "muc_tieu": 200000000})).expect("đạt");
        assert_eq!((v["so_thang"].as_i64(), v["so_du"].as_i64()), (Some(37), Some(202663930)));
    }

    #[test]
    fn tinh_dung_va_bao_loi() {
        for (s, dung) in [("(1500000+250000)*3", 5250000.0), ("15% * 200", 30.0), ("-2^2", -4.0),
            ("2^3^2", 512.0), ("0.1+0.2", 0.3), ("100:4", 25.0)] {
            assert_eq!(tinh(s).expect("đạt"), dung, "{s}");
        }
        let v = goi("tinh", json!({"bieu_thuc": "(1500000+250000)*3"})).expect("đạt");
        assert_eq!(v, json!({"ok": true, "ket_qua": 5250000}));
        for s in ["1/0", "2+", "(1", "1,5+1", "abc", "", "9^9^9"] {
            assert!(tinh(s).is_err(), "{s}");
        }
        assert!(tinh(&"(".repeat(200)).is_err());
        assert!(tinh(&format!("{}1", "-".repeat(200))).is_err());
    }

    #[test]
    fn bien_va_tham_so_hong() {
        for (viec, ts) in [
            ("tra_no", json!({"so_no": -1, "lai_phan_tram_nam": 30, "tra_moi_thang": 2000000})),
            ("tra_no", json!({"so_no": 20000000, "lai_phan_tram_nam": 30})),
            ("tra_no", json!({"so_no": 20000000, "lai_phan_tram_nam": 30, "tra_moi_thang": 2000000, "so_thang": 12})),
            ("tra_no", json!({"so_no": "20000000", "lai_phan_tram_nam": 30, "tra_moi_thang": 2000000})),
            ("tra_no", json!({"so_no": 20000000, "lai_phan_tram_nam": 1001, "tra_moi_thang": 2000000})),
            ("tich_luy", json!({"lai_phan_tram_nam": 6})),
            ("tich_luy", json!({"lai_phan_tram_nam": 6, "so_thang": 12, "muc_tieu": 1000})),
            ("tich_luy", json!({"von_dau": -5, "lai_phan_tram_nam": 6, "so_thang": 12})),
            ("tinh", json!({"bieu_thuc": "1+1", "thua": 1})),
            ("tinh", json!({})),
        ] {
            assert!(goi(viec, ts).is_err(), "{viec}");
        }
        assert!(lam("khong_co", &Map::new()).is_none());
    }
}
