//! Vòng quét máy trong mạng nhà: gom máy từ các module có khai địa chỉ MAC (router, bộ phát WiFi…) vào sổ rồi báo máy lạ.
//!
//! Chỉ ĐỌC và nhắn tin, không chặn máy nào: báo nhầm thì phiền một tin, chặn nhầm thì cả nhà mất mạng.
//!
//! Khác bản Python, có chủ ý:
//! - hỏi router và gửi tin đều ở ngoài khoá sổ, chỉ giữ khoá lúc sửa sổ: bản Python đọc sổ, chờ mạng hàng chục giây rồi ghi đè, làm mất
//!   việc quản trị vừa duyệt trong lúc đó;
//! - máy lạ trùng tên tự khai với một máy quen thì tin nhắn nói rõ, vì điện thoại hay đổi MAC ngẫu nhiên. Tên tự khai giả được nên chỉ
//!   là gợi ý cho người đọc, máy vẫn là máy lạ cho tới khi quản trị duyệt.

use std::collections::BTreeMap;
use std::time::Duration;

use serde_json::{Map, Value, json};

use super::{
    TOI_DA_THU_LAI_BAO, che_mac, chuan_hoa_mac, doc_so_raw, doc_so_thiet_bi, ghi_nhat_ky, ghi_so_raw, giu, kiem_tra_dich_hop_le,
    lam_sach_ten,
};
use crate::AppState;
use crate::loi::LoiApi;
use crate::quan_tri::gui_ra;
use crate::thoi_gian::{ghi_iso_utc_secs, parse_iso_utc_secs, unix_now_secs};

const HOAN_DAU: Duration = Duration::from_secs(20);
const HET_GIO_NGUON: Duration = Duration::from_secs(5);
const DAI_TEN_TU_KHAI: usize = 40;
const SO_MAY_MOI_TIN: usize = 10;
/// Trần số đợt cảnh báo bão chờ gửi cho một đích; vượt trần thì gộp các đợt cũ nhất.
const TOI_DA_DOT_BAO_CHO: usize = 5;

fn chu_ky() -> Duration {
    let tho = std::env::var("WEB2API_CHU_KY_SO_THIET_BI_GIAY").unwrap_or_default();
    Duration::from_secs(tho.trim().parse::<u64>().map_or(60, |s| s.clamp(15, 3600)))
}

pub async fn chay_nen(state: AppState) {
    tokio::time::sleep(HOAN_DAU).await;
    loop {
        mot_chu_ky(&state).await;
        tokio::time::sleep(chu_ky()).await;
    }
}

struct May {
    ten_tu_khai: Option<String>,
    nguon: String,
    ip: Option<String>,
    ngau_nhien: bool,
}

struct ThayDuoc {
    may: BTreeMap<String, May>,
    /// Nguồn (tiền tố module) → `ok`, `trong` (không máy nào có MAC) hoặc `loi`.
    nguon: Vec<(String, &'static str)>,
}

struct Tin {
    module: String,
    kenh_id: String,
    chu: String,
    /// Các máy tin này nói tới; rỗng là tin cảnh báo chung, không ghi vào máy nào.
    mac: Vec<String>,
    /// Tin cảnh báo bão: gửi xong mới xoá trạng thái chờ trong sổ.
    bao: bool,
}

/// Một lượt quét. Sổ hỏng thì dừng, không ghi đè.
pub async fn mot_chu_ky(state: &AppState) {
    if doc_so_thiet_bi(state).is_err() {
        tracing::warn!("sổ thiết bị hỏng, bỏ lượt quét này");
        return;
    }
    let thay = thu_gom(state).await;
    let mut so = match ghi_vao_so(state, &thay) {
        Ok(so) => so,
        Err(_) => return tracing::warn!("không ghi được sổ thiết bị"),
    };
    // Đích sống lại thì gửi tiếp các đợt chờ của đích ấy ngay trong lượt này; đích còn lỗi thì chờ lượt sau.
    let mut dich_hong: Vec<String> = Vec::new();
    let mut da_gui: Vec<(String, Vec<String>)> = Vec::new();
    loop {
        let tin: Vec<Tin> = soan_tin(&so, |m, k| kiem_tra_dich_hop_le(state, m, k)).into_iter()
            .filter(|t| {
                let khoa = khoa_dich(&t.module, &t.kenh_id);
                !dich_hong.contains(&khoa) && !(t.bao && da_gui.contains(&(khoa, t.mac.clone())))
            })
            .collect();
        if tin.is_empty() {
            break;
        }
        let mut kq = Vec::new();
        for t in tin {
            let gui = gui_ra::gui_den_dich(state, &t.module, Some(&t.kenh_id), json!({"van_ban": t.chu}), "so_thiet_bi").await;
            kq.push((t, gui.is_ok()));
        }
        let co_bao_xong = kq.iter().any(|(t, xong)| t.bao && *xong);
        for (t, xong) in &kq {
            if t.bao {
                let khoa = khoa_dich(&t.module, &t.kenh_id);
                if *xong {
                    da_gui.push((khoa, t.mac.clone()));
                } else {
                    dich_hong.push(khoa);
                }
            }
        }
        if kq.iter().any(|(t, _)| t.bao || !t.mac.is_empty()) && ghi_ket_qua(state, &kq).is_err() {
            tracing::warn!("không ghi được kết quả báo máy lạ");
            break;
        }
        if !co_bao_xong {
            break;
        }
        match doc_so_raw(state) {
            Ok(moi) => so = moi,
            Err(_) => break,
        }
    }
}

async fn thu_gom(state: &AppState) -> ThayDuoc {
    let mut ra = ThayDuoc { may: BTreeMap::new(), nguon: Vec::new() };
    for n in state.quan_tri.thiet_bi.danh_sach_nguon() {
        let ds = match tokio::time::timeout(HET_GIO_NGUON, n.thuc_the()).await {
            Ok(Ok(ds)) => ds,
            _ => {
                ra.nguon.push((n.tien_to().into(), "loi"));
                continue;
            }
        };
        let mut co = false;
        for tt in ds.iter().map(|m| &m["thuoc_tinh"]) {
            let Some((mac, ngau_nhien)) = tt["mac"].as_str().and_then(chuan_hoa_mac) else { continue };
            co = true;
            let ten = ["ten_may_tu_khai", "hostname"].iter().find_map(|k| tt[*k].as_str()).and_then(lam_sach_ten);
            let ten = ten.map(|t| t.chars().take(DAI_TEN_TU_KHAI).collect::<String>().trim_end().to_string());
            let ip = tt["ip"].as_str().filter(|s| s.parse::<std::net::IpAddr>().is_ok()).map(str::to_string);
            let m = ra.may.entry(mac).or_insert_with(|| May { ten_tu_khai: None, nguon: n.tien_to().into(), ip: None, ngau_nhien });
            m.ten_tu_khai = m.ten_tu_khai.take().or(ten);
            m.ip = m.ip.take().or(ip);
        }
        ra.nguon.push((n.tien_to().into(), if co { "ok" } else { "trong" }));
    }
    ra
}

/// Sổ sau khi ghi, gồm cảnh báo bão đang chờ theo từng đích.
fn ghi_vao_so(state: &AppState, thay: &ThayDuoc) -> Result<Value, LoiApi> {
    let _g = giu(&state.quan_tri.so_thiet_bi.khoa_ghi);
    let mut so = doc_so_raw(state)?;
    let bay_gio = ghi_iso_utc_secs(unix_now_secs());
    let mut nguon = Map::new();
    for (ten, tt) in &thay.nguon {
        nguon.insert(ten.clone(), json!({"trang_thai": tt, "luc": bay_gio}));
    }
    so["trang_thai_nguon"] = nguon.into();
    let mut moi = Vec::new();
    for (mac, m) in &thay.may {
        let cu = &mut so["thiet_bi"][mac];
        if cu.is_object() {
            cu["lan_cuoi"] = json!(bay_gio);
            if m.ip.is_some() {
                cu["ip"] = json!(m.ip);
            }
            if m.ten_tu_khai.is_some() {
                cu["ten_tu_khai"] = json!(m.ten_tu_khai);
            }
            continue;
        }
        *cu = json!({
            "mac": mac, "ten": null, "ten_tu_khai": m.ten_tu_khai, "trang_thai": "la", "lan_dau": bay_gio, "lan_cuoi": bay_gio,
            "nguon": m.nguon, "ip": m.ip, "ngau_nhien": m.ngau_nhien, "da_bao": {}, "lan_loi_bao": {},
        });
        moi.push(mac.clone());
        let them = [("mac", json!(che_mac(mac))), ("nguon", json!(m.nguon)), ("ngau_nhien", json!(m.ngau_nhien))];
        let cau = format!("Phát hiện máy mới trong mạng: {}", che_mac(mac));
        ghi_nhat_ky(state, "thong_tin", &cau, them.map(|(k, v)| (k.to_string(), v)).into());
    }
    // Trước khi quản trị chốt sổ thì mọi máy đều «mới»: đó là lượt nạp sổ, không phải bão.
    let la_bao = so["da_chot"] == true && moi.len() > (thay.may.len() / 2).max(5);
    if la_bao {
        so["tam_dung"] = json!(true);
        // Giữ đợt đầu ở dạng cũ, xếp riêng các đợt sau theo từng đích.
        let cac_khoa: Vec<_> = if dang_bao(&so) {
            dich_hien_hanh(&so["cau_hinh_bao"]).map(|(_, _, khoa)| khoa).collect()
        } else {
            Vec::new()
        };
        for khoa in cac_khoa {
            let muc = &mut so["bao_cho"][&khoa];
            let dot = json!({"mac": moi, "lan_loi": 0});
            if muc.is_null() {
                *muc = dot;
            } else {
                chuan_hoa_bao_cho(muc);
                if let Some(sau) = muc["sau"].as_array_mut() {
                    sau.push(dot);
                } else {
                    muc["sau"] = Value::Array(vec![dot]);
                }
                gop_dot_bao_cho(muc);
            }
        }
        let cau = format!("Phát hiện bão thiết bị ({} máy mới). Tạm dừng báo tự động.", moi.len());
        ghi_nhat_ky(state, "canh_bao", &cau, [("so_may_moi".to_string(), json!(moi.len()))].into());
    }
    ghi_so_raw(state, &so)?;
    Ok(so)
}

/// Vượt trần đợt chờ thì gộp các đợt cũ nhất vào đợt đầu: tin đầu nêu tổng số máy, không mất máy nào.
fn gop_dot_bao_cho(muc: &mut Value) {
    chuan_hoa_bao_cho(muc);
    let Some(mut sau) = muc.get_mut("sau").and_then(Value::as_array_mut).map(std::mem::take) else {
        return;
    };
    while sau.len() + 1 > TOI_DA_DOT_BAO_CHO {
        let dot = sau.remove(0);
        match (muc["mac"].as_array_mut(), dot["mac"].as_array()) {
            (Some(mac), Some(them)) => mac.extend(them.iter().cloned()),
            _ => {
                sau.insert(0, dot);
                break;
            }
        }
    }
    if sau.is_empty() {
        if let Some(o) = muc.as_object_mut() {
            o.remove("sau");
        }
    } else {
        muc["sau"] = Value::Array(sau);
    }
}

/// Sổ cũ lưu thẳng mảng MAC, chưa đếm lần lỗi.
fn chuan_hoa_bao_cho(muc: &mut Value) {
    if muc.is_array() {
        let mac = muc.take();
        *muc = json!({"mac": mac, "lan_loi": 0});
    }
}

/// Cấu hình cũ có thể chứa nhiều mục cùng đích.
pub(super) fn dich_hien_hanh(cfg: &Value) -> impl Iterator<Item = (&str, &str, String)> {
    let mut da_thay = std::collections::HashSet::new();
    cfg["dich"].as_array().into_iter().flatten().filter_map(move |d| {
        let module = d["module"].as_str()?;
        let kenh_id = d["kenh_id"].as_str()?;
        let khoa = khoa_dich(module, kenh_id);
        da_thay.insert(khoa.clone()).then_some((module, kenh_id, khoa))
    })
}

pub(super) fn dang_bao(so: &Value) -> bool {
    so["da_chot"] == true && so["cau_hinh_bao"]["bat"] == true
}

fn soan_tin(so: &Value, dich_hop_le: impl Fn(&str, &str) -> bool) -> Vec<Tin> {
    let cfg = &so["cau_hinh_bao"];
    if !dang_bao(so) {
        return Vec::new();
    }
    let trong = Map::new();
    let tb = so["thiet_bi"].as_object().unwrap_or(&trong);
    let mut ra = Vec::new();
    for (module, kenh_id, khoa) in dich_hien_hanh(cfg) {
        if !dich_hop_le(module, kenh_id) {
            continue;
        }
        if so["tam_dung"] == true {
            let cho = &so["bao_cho"][&khoa];
            // Sổ cũ lưu thẳng mảng MAC, chưa đếm lần lỗi.
            let moi: Vec<String> = cho.as_array().or_else(|| cho["mac"].as_array()).into_iter().flatten()
                .filter_map(|v| v.as_str().map(str::to_string)).collect();
            if moi.is_empty() {
                continue;
            }
            let mac = liet_ke(moi.iter().map(|m| che_mac(m)), moi.len(), ", ");
            let chu = "máy mới cùng vào mạng một lúc. Em tạm dừng báo từng máy để khỏi dồn tin; mở lại ở trang Mạng nhà. MAC";
            ra.push(Tin { module: module.into(), kenh_id: kenh_id.into(),
                chu: format!("Cảnh báo: {} {chu}: {mac}.", moi.len()), mac: moi, bao: true });
            continue;
        }
        let mut them = |chu: String, mac: Vec<String>| ra.push(Tin { module: module.into(), kenh_id: kenh_id.into(), chu, mac, bao: false });
        let can_bao = |t: &&Value| {
            t["trang_thai"] == "la"
                && t["da_bao"][&khoa].is_null()
                && t["lan_loi_bao"][&khoa].as_u64().unwrap_or(0) < TOI_DA_THU_LAI_BAO
        };
        let la: Vec<&Value> = tb.values().filter(can_bao).collect();
        let kieu = cfg["bao_mac_ngau_nhien"].as_str().unwrap_or("gop");
        let (gop, rieng): (Vec<&Value>, Vec<&Value>) = la.into_iter().partition(|t| t["ngau_nhien"] == true && kieu != "co");
        for (ds, dau) in [(rieng, "Máy lạ vào mạng"), (if kieu == "khong" { Vec::new() } else { gop }, "Máy lạ dùng MAC ngẫu nhiên")] {
            if ds.is_empty() {
                continue;
            }
            let dong = liet_ke(ds.iter().map(|t| format!("• {}", mot_may(t, tb))), ds.len(), "\n");
            them(format!("{dau} ({}):\n{dong}", ds.len()), ds.iter().filter_map(|t| t["mac"].as_str().map(str::to_string)).collect());
        }
    }
    ra
}

pub(super) fn khoa_dich(module: &str, kenh_id: &str) -> String {
    format!("{module}|{kenh_id}")
}

fn liet_ke(ds: impl Iterator<Item = String>, tong: usize, noi: &str) -> String {
    let mut ra: Vec<String> = ds.take(SO_MAY_MOI_TIN).collect();
    if tong > SO_MAY_MOI_TIN {
        ra.push(format!("và {} máy khác", tong - SO_MAY_MOI_TIN));
    }
    ra.join(noi)
}

fn mot_may(t: &Value, so: &Map<String, Value>) -> String {
    let ten = t["ten_tu_khai"].as_str().filter(|s| !s.is_empty());
    let luc = t["lan_dau"].as_str().and_then(parse_iso_utc_secs).map(|s| ghi_iso_utc_secs(s + 7 * 3600)).unwrap_or_default();
    let mut ra = format!(
        "{} · MAC {} · IP {} · lúc {} {}",
        ten.map_or_else(|| "không tên".into(), |s| format!("{s} (tự khai)")),
        t["mac"].as_str().unwrap_or("?"),
        t["ip"].as_str().unwrap_or("chưa rõ"),
        luc.get(11..16).unwrap_or("?"),
        luc.get(..10).unwrap_or(""),
    );
    let quen = ten.and_then(|s| so.values().find(|m| m["trang_thai"] == "quen" && m["ten_tu_khai"].as_str() == Some(s)));
    if let Some(q) = quen {
        let goi = q["ten"].as_str().or(ten).unwrap_or("");
        ra.push_str(&format!(" · trùng tên với máy quen «{goi}», có thể là máy đó đổi MAC"));
    }
    ra
}

fn ghi_ket_qua(state: &AppState, kq: &[(Tin, bool)]) -> Result<(), LoiApi> {
    let _g = giu(&state.quan_tri.so_thiet_bi.khoa_ghi);
    let mut so = doc_so_raw(state)?;
    let bay_gio = ghi_iso_utc_secs(unix_now_secs());
    for (t, xong) in kq {
        let khoa = khoa_dich(&t.module, &t.kenh_id);
        if t.bao {
            // Tin bão chỉ tiêu thụ trạng thái chờ của pha bão, không đánh dấu từng máy
            // đã báo: khi báo tiếp, các máy ấy còn phải được gộp vào tin báo thường.
            let Some(cho) = so["bao_cho"].as_object_mut() else { continue };
            // Quản trị có thể đã chốt sổ hoặc báo tiếp trong lúc gửi.
            let Some(muc) = cho.get_mut(&khoa) else { continue };
            chuan_hoa_bao_cho(muc);
            // Kết quả về muộn chỉ áp dụng nếu đợt đã gửi vẫn đứng đầu.
            if muc["mac"] != json!(t.mac) {
                continue;
            }
            if *xong {
                if let Some(mut sau) = muc.get_mut("sau").and_then(Value::as_array_mut).map(std::mem::take)
                    && !sau.is_empty()
                {
                    *muc = sau.remove(0);
                    if !sau.is_empty() {
                        muc["sau"] = Value::Array(sau);
                    }
                    gop_dot_bao_cho(muc);
                } else {
                    cho.remove(&khoa);
                }
                ghi_nhat_ky(state, "thong_tin", &format!("Đã báo cảnh báo bão thiết bị qua {}", t.module),
                    [("dich".to_string(), json!(khoa))].into());
            } else {
                let lan = muc["lan_loi"].as_u64().unwrap_or(0).saturating_add(1);
                muc["lan_loi"] = json!(lan);
                gop_dot_bao_cho(muc);
                if lan == TOI_DA_THU_LAI_BAO {
                    ghi_nhat_ky(state, "canh_bao", &format!("Không gửi được cảnh báo bão thiết bị sau {TOI_DA_THU_LAI_BAO} lần, sẽ tiếp tục thử lại"),
                        BTreeMap::new());
                }
            }
            continue;
        }
        for mac in &t.mac {
            // Quản trị vừa xoá máy khỏi sổ thì thôi.
            let Some(tb) = so["thiet_bi"].get_mut(mac).filter(|v| v.is_object()) else { continue };
            let mut them = BTreeMap::from([("mac".to_string(), json!(che_mac(mac))), ("dich".to_string(), json!(khoa))]);
            if *xong {
                tb["da_bao"][&khoa] = json!(bay_gio);
                ghi_nhat_ky(state, "thong_tin", &format!("Đã báo máy lạ {} qua {}", che_mac(mac), t.module), them);
            } else {
                let lan = tb["lan_loi_bao"][&khoa].as_u64().unwrap_or(0) + 1;
                tb["lan_loi_bao"][&khoa] = json!(lan);
                them.insert("lan".into(), json!(lan));
                ghi_nhat_ky(state, "canh_bao", &format!("Không gửi được tin báo máy lạ {} tới {khoa} (lần {lan})", che_mac(mac)), them);
            }
        }
    }
    ghi_so_raw(state, &so)
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{chot_so, lay_trang_thai, tiep_tuc};
    use crate::cau_hinh::CauHinh;
    use std::fs;
    use std::path::PathBuf;

    struct ThuMucTam(PathBuf);

    impl Drop for ThuMucTam {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn so_thu() -> (ThuMucTam, AppState) {
        let tam = ThuMucTam(std::env::temp_dir().join(format!("w2a-so-thu-{}", crate::kho_web::sinh_token())));
        fs::create_dir_all(&tam.0).unwrap();
        let cfg = CauHinh::tu_tra_cuu(|ten| {
            (ten == "WEB2API_DATA").then(|| tam.0.to_string_lossy().into_owned())
        });
        let state = AppState::moi(cfg).unwrap();
        let mut so = doc_so_raw(&state).unwrap();
        so["da_chot"] = json!(true);
        so["cau_hinh_bao"] = json!({
            "bat": true,
            "dich": [
                {"module": "gui-thu", "kenh_id": "mot"},
                {"module": "gui-thu", "kenh_id": "hai"}
            ]
        });
        ghi_so_raw(&state, &so).unwrap();
        (tam, state)
    }

    fn tao_bao(state: &AppState) -> Vec<Tin> {
        let may = (1..=6).map(|i| {
            let mac = format!("02:00:00:00:00:{i:02x}");
            (mac, May { ten_tu_khai: None, nguon: "nguon-thu".into(), ip: None, ngau_nhien: true })
        }).collect();
        let so = ghi_vao_so(state, &ThayDuoc { may, nguon: Vec::new() }).unwrap();
        assert_eq!(so["tam_dung"], true);
        let tin = soan_tin(&so, |_, _| true);
        assert_eq!(tin.len(), 2);
        assert!(tin.iter().all(|t| t.bao && t.mac.len() == 6));
        tin
    }

    fn luot_sau(state: &AppState) -> Vec<Tin> {
        let so = ghi_vao_so(state, &ThayDuoc { may: BTreeMap::new(), nguon: Vec::new() }).unwrap();
        soan_tin(&so, |_, _| true)
    }

    async fn trang_thai(state: &AppState) -> Value {
        let tra = lay_trang_thai(state);
        let than = axum::body::to_bytes(tra.into_body(), 1024 * 1024).await.unwrap();
        serde_json::from_slice(&than).unwrap()
    }

    #[tokio::test]
    async fn bao_chi_thu_lai_dich_gui_hong() {
        let (_tam, state) = so_thu();
        let kq: Vec<_> = tao_bao(&state).into_iter().map(|t| {
            let xong = t.kenh_id == "mot";
            (t, xong)
        }).collect();
        ghi_ket_qua(&state, &kq).unwrap();
        let mut tin = luot_sau(&state);
        assert_eq!(tin.len(), 1);
        let lai = tin.pop().unwrap();
        assert!(lai.bao);
        assert_eq!(lai.kenh_id, "hai");
        assert_eq!(lai.mac, kq[1].0.mac);
        ghi_ket_qua(&state, &[(lai, true)]).unwrap();
        assert!(luot_sau(&state).is_empty());
        assert_eq!(doc_so_raw(&state).unwrap()["bao_cho"], json!({}));
    }

    #[tokio::test]
    async fn bao_qua_nguong_loi_van_thu_lai_den_khi_gui_duoc() {
        let (_tam, state) = so_thu();
        let mut tin = tao_bao(&state);
        for lan in 1..=TOI_DA_THU_LAI_BAO + 1 {
            assert_eq!(tin.len(), if lan == 1 { 2 } else { 1 });
            let kq: Vec<_> = tin.into_iter().map(|t| {
                let xong = t.kenh_id == "mot";
                (t, xong)
            }).collect();
            ghi_ket_qua(&state, &kq).unwrap();
            let so = doc_so_raw(&state).unwrap();
            assert_eq!(so["bao_cho"]["gui-thu|hai"]["lan_loi"], lan);
            assert_eq!(trang_thai(&state).await["bao_loi"], lan >= TOI_DA_THU_LAI_BAO);
            tin = luot_sau(&state);
        }
        assert_eq!(tin.len(), 1);
        let lai = tin.pop().unwrap();
        assert!(lai.bao);
        assert_eq!(lai.kenh_id, "hai");
        ghi_ket_qua(&state, &[(lai, true)]).unwrap();
        assert!(luot_sau(&state).is_empty());
        assert_eq!(doc_so_raw(&state).unwrap()["bao_cho"], json!({}));
        assert_eq!(trang_thai(&state).await["bao_loi"], false);
    }

    /// `con_loi`: bật lại thì chuyện báo lỗi trước lúc tắt còn hay không.
    async fn kiem_tat_bao_giu_dich(state: &AppState, con_loi: bool) {
        for _ in 0..TOI_DA_THU_LAI_BAO {
            let tin = luot_sau(state);
            assert_eq!(tin.len(), 2);
            let kq: Vec<_> = tin.into_iter().map(|t| (t, false)).collect();
            ghi_ket_qua(state, &kq).unwrap();
        }
        assert_eq!(trang_thai(state).await["bao_loi"], true);
        let mut cfg = doc_so_raw(state).unwrap()["cau_hinh_bao"].clone();
        for bat in [false, true] {
            cfg["bat"] = json!(bat);
            let luu = super::super::dat_cau_hinh_voi_kenh(state, cfg.as_object().unwrap(), |_| {
                Ok(vec!["mot".into(), "hai".into()])
            }).unwrap();
            assert_eq!(luu["dich"], cfg["dich"]);
            assert_eq!(trang_thai(state).await["bao_loi"], bat && con_loi);
            if !(bat && con_loi) {
                assert!(luot_sau(state).is_empty());
            }
        }
    }

    #[tokio::test]
    async fn tat_bao_giu_dich_khong_bao_loi_bao_dang_cho() {
        let (_tam, state) = so_thu();
        tao_bao(&state);
        kiem_tat_bao_giu_dich(&state, false).await;
    }

    #[tokio::test]
    async fn bat_lai_khong_gui_dot_bao_xay_ra_khi_tat() {
        let (_tam, state) = so_thu();
        let mut cfg = doc_so_raw(&state).unwrap()["cau_hinh_bao"].clone();
        let mut dat_bao = |bat: bool| {
            cfg["bat"] = json!(bat);
            let luu = super::super::dat_cau_hinh_voi_kenh(&state, cfg.as_object().unwrap(), |_| {
                Ok(vec!["mot".into(), "hai".into()])
            }).unwrap();
            assert_eq!(luu["dich"], cfg["dich"]);
        };

        dat_bao(false);
        let may = (7..=12).map(|i| {
            let mac = format!("02:00:00:00:00:{i:02x}");
            (mac, May { ten_tu_khai: None, nguon: "nguon-thu".into(), ip: None, ngau_nhien: true })
        }).collect();
        let so = ghi_vao_so(&state, &ThayDuoc { may, nguon: Vec::new() }).unwrap();
        assert_eq!(so["tam_dung"], true);
        assert!(soan_tin(&so, |_, _| true).is_empty());
        assert!(so["bao_cho"].as_object().is_none_or(Map::is_empty));

        dat_bao(true);
        assert!(luot_sau(&state).is_empty());
        assert_eq!(doc_so_raw(&state).unwrap()["tam_dung"], true);
        tao_bao(&state);
    }

    #[tokio::test]
    async fn bao_noi_tiep_giu_mac_va_so_lan_loi_tung_dich() {
        let (_tam, state) = so_thu();
        let mut tin = tao_bao(&state);
        let hai = tin.pop().unwrap();
        let cu = hai.mac.clone();
        ghi_ket_qua(&state, &[(tin.pop().unwrap(), true), (hai, false)]).unwrap();
        let dang_gui = luot_sau(&state).pop().unwrap();

        let may = (7..=12).map(|i| {
            let mac = format!("02:00:00:00:00:{i:02x}");
            (mac, May { ten_tu_khai: None, nguon: "nguon-thu".into(), ip: None, ngau_nhien: true })
        }).collect();
        let so = ghi_vao_so(&state, &ThayDuoc { may, nguon: Vec::new() }).unwrap();
        assert_eq!(so["bao_cho"]["gui-thu|hai"]["lan_loi"], 1);
        let tin = luot_sau(&state);
        assert_eq!(tin.len(), 2);
        let moi: Vec<_> = (7..=12).map(|i| format!("02:00:00:00:00:{i:02x}")).collect();
        assert!(tin.iter().all(|t| t.bao && t.chu.starts_with("Cảnh báo: 6 máy mới")));
        assert_eq!(tin[0].kenh_id, "mot");
        assert_eq!(tin[0].mac, moi);
        assert_eq!(tin[1].kenh_id, "hai");
        assert_eq!(tin[1].mac, cu);

        ghi_ket_qua(&state, &[(dang_gui, true)]).unwrap();
        let lai = luot_sau(&state);
        assert_eq!(lai.len(), 2);
        assert_eq!(lai[0].kenh_id, "mot");
        assert_eq!(lai[1].kenh_id, "hai");
        assert!(lai.iter().all(|t| t.bao && t.mac == moi && t.chu.starts_with("Cảnh báo: 6 máy mới")));
        let so = doc_so_raw(&state).unwrap();
        assert_eq!(so["bao_cho"]["gui-thu|mot"]["lan_loi"], 0);
        assert_eq!(so["bao_cho"]["gui-thu|hai"]["lan_loi"], 0);
        let kq: Vec<_> = lai.into_iter().map(|t| (t, true)).collect();
        ghi_ket_qua(&state, &kq).unwrap();
        assert!(luot_sau(&state).is_empty());
    }

    #[tokio::test]
    async fn bao_cho_co_tran_gop_dot_cu_va_gui_het_khi_song_lai() {
        let (_tam, state) = so_thu();
        tao_bao(&state);
        for dau in [7_u8, 13, 19, 25, 31, 37, 43] {
            let may = (dau..dau + 6).map(|i| {
                let mac = format!("02:00:00:00:00:{i:02x}");
                (mac, May { ten_tu_khai: None, nguon: "nguon-thu".into(), ip: None, ngau_nhien: true })
            }).collect();
            ghi_vao_so(&state, &ThayDuoc { may, nguon: Vec::new() }).unwrap();
        }
        // Trần 5 đợt chờ một đích; các đợt cũ nhất gộp vào đợt đầu, tổng số máy giữ nguyên.
        let so = doc_so_raw(&state).unwrap();
        let cho = &so["bao_cho"]["gui-thu|mot"];
        let sau = cho["sau"].as_array().expect("đợt sau");
        assert!(sau.len() + 1 <= 5, "{cho}");
        let tong: usize = cho["mac"].as_array().unwrap().len()
            + sau.iter().map(|d| d["mac"].as_array().unwrap().len()).sum::<usize>();
        assert_eq!(tong, 48);
        assert_eq!(cho["mac"].as_array().unwrap().len(), 24);
        let tin = luot_sau(&state);
        assert!(tin.iter().all(|t| t.chu.starts_with("Cảnh báo: 24 máy mới")),
            "{:?}", tin.iter().map(|t| &t.chu).collect::<Vec<_>>());
        // Đích sống lại: gửi nối tiếp trong cùng một lượt thì hết phần chờ trong tối đa trần đợt.
        let mut luot = 0;
        loop {
            let tin = luot_sau(&state);
            if tin.is_empty() {
                break;
            }
            luot += 1;
            assert!(luot <= 5);
            let kq: Vec<_> = tin.into_iter().map(|t| (t, true)).collect();
            ghi_ket_qua(&state, &kq).unwrap();
        }
        assert_eq!(doc_so_raw(&state).unwrap()["bao_cho"], json!({}));
    }

    #[tokio::test]
    async fn bao_gui_hong_ve_muon_khong_lam_mat_dot_moi() {
        let (_tam, state) = so_thu();
        let mut tin = tao_bao(&state);
        let dang_gui = tin.pop().unwrap();
        let may = (7..=12).map(|i| {
            let mac = format!("02:00:00:00:00:{i:02x}");
            (mac, May { ten_tu_khai: None, nguon: "nguon-thu".into(), ip: None, ngau_nhien: true })
        }).collect();
        ghi_vao_so(&state, &ThayDuoc { may, nguon: Vec::new() }).unwrap();
        let cu = dang_gui.mac.clone();
        ghi_ket_qua(&state, &[(dang_gui, false)]).unwrap();
        let lai = luot_sau(&state);
        assert_eq!(lai.len(), 2);
        assert_eq!(lai[0].kenh_id, "mot");
        assert_eq!(lai[1].kenh_id, "hai");
        assert!(lai.iter().all(|t| t.bao && t.mac == cu && t.chu.starts_with("Cảnh báo: 6 máy mới")));
        let so = doc_so_raw(&state).unwrap();
        assert_eq!(so["bao_cho"]["gui-thu|mot"]["lan_loi"], 0);
        assert_eq!(so["bao_cho"]["gui-thu|hai"]["lan_loi"], 1);

        let kq: Vec<_> = lai.into_iter().map(|t| (t, true)).collect();
        ghi_ket_qua(&state, &kq).unwrap();
        // Kết quả hỏng của đợt đầu về sau khi đã chuyển sang đợt mới.
        ghi_ket_qua(&state, &[(tin.pop().unwrap(), false)]).unwrap();
        let sau = luot_sau(&state);
        let moi: Vec<_> = (7..=12).map(|i| format!("02:00:00:00:00:{i:02x}")).collect();
        assert_eq!(sau.len(), 2);
        assert_eq!(sau[0].kenh_id, "mot");
        assert_eq!(sau[1].kenh_id, "hai");
        assert!(sau.iter().all(|t| t.bao && t.mac == moi && t.chu.starts_with("Cảnh báo: 6 máy mới")));
        let so = doc_so_raw(&state).unwrap();
        assert_eq!(so["bao_cho"]["gui-thu|mot"]["lan_loi"], 0);
        assert_eq!(so["bao_cho"]["gui-thu|hai"]["lan_loi"], 0);
        let kq: Vec<_> = sau.into_iter().map(|t| (t, true)).collect();
        ghi_ket_qua(&state, &kq).unwrap();
        assert!(luot_sau(&state).is_empty());
    }

    #[tokio::test]
    async fn bao_cho_dang_mang_cu_bat_dau_tu_khong_loi() {
        let (_tam, state) = so_thu();
        let tin = tao_bao(&state);
        let mut so = doc_so_raw(&state).unwrap();
        so["bao_cho"] = json!({"gui-thu|mot": tin[0].mac});
        ghi_so_raw(&state, &so).unwrap();
        assert_eq!(trang_thai(&state).await["bao_loi"], false);
        let mut lai = luot_sau(&state);
        assert_eq!(lai.len(), 1);
        assert_eq!(lai[0].mac, tin[0].mac);
        ghi_ket_qua(&state, &[(lai.pop().unwrap(), false)]).unwrap();
        let so = doc_so_raw(&state).unwrap();
        assert_eq!(so["bao_cho"]["gui-thu|mot"]["lan_loi"], 1);
        assert_eq!(so["bao_cho"]["gui-thu|mot"]["mac"], json!(tin[0].mac));
    }

    #[tokio::test]
    async fn chot_so_xoa_bao_cho_ke_ca_khi_ket_qua_gui_ve_muon() {
        let (_tam, state) = so_thu();
        let mut tin = tao_bao(&state);
        chot_so(&state).unwrap();
        ghi_ket_qua(&state, &[(tin.pop().unwrap(), false)]).unwrap();
        let so = doc_so_raw(&state).unwrap();
        assert_eq!(so["bao_cho"], json!({}));
        assert_eq!(so["tam_dung"], false);
        assert!(luot_sau(&state).is_empty());
        assert_eq!(trang_thai(&state).await["bao_loi"], false);
    }

    #[tokio::test]
    async fn bao_tiep_xoa_bao_cho_va_bao_may_theo_tin_thuong() {
        let (_tam, state) = so_thu();
        let mut tin = tao_bao(&state);
        tiep_tuc(&state).unwrap();
        ghi_ket_qua(&state, &[(tin.pop().unwrap(), false)]).unwrap();
        let so = doc_so_raw(&state).unwrap();
        assert_eq!(so["bao_cho"], json!({}));
        assert_eq!(so["tam_dung"], false);
        let thuong = luot_sau(&state);
        assert_eq!(thuong.len(), 2);
        assert!(thuong.iter().all(|t| !t.bao && t.mac.len() == 6));
    }

    #[tokio::test]
    async fn bat_sai_kieu_tra_400_va_giu_cau_hinh_cu() {
        let (_tam, state) = so_thu();
        let cu = doc_so_raw(&state).unwrap()["cau_hinh_bao"].clone();
        for bat in [json!("true"), json!(1), Value::Null] {
            let than = json!({"bat": bat, "dich": []});
            let req = axum::http::Request::builder()
                .method("PUT")
                .header("content-type", "application/json")
                .body(axum::body::Body::from(than.to_string())).unwrap();
            let loi = super::super::luu_cau_hinh_bao(&state, req).await.unwrap_err();
            assert_eq!(loi.ma, 400);
            assert_eq!(doc_so_raw(&state).unwrap()["cau_hinh_bao"], cu);
        }
    }

    #[tokio::test]
    async fn dich_trung_sau_chuan_hoa_va_chon_kenh_mac_dinh_chi_luu_mot() {
        let (_tam, state) = so_thu();
        let than = json!({
            "bat": true,
            "dich": [
                {"module": " gui-thu ", "kenh_id": " mot "},
                {"module": "gui-thu"},
                {"module": "gui-thu", "kenh_id": "mot"}
            ]
        });
        let da_luu = super::super::dat_cau_hinh_voi_kenh(&state, than.as_object().unwrap(), |mid| {
            assert_eq!(mid, "gui-thu");
            Ok(vec!["mot".to_string()])
        }).unwrap();
        let dich = json!([{"module": "gui-thu", "kenh_id": "mot"}]);
        assert_eq!(da_luu["dich"], dich);
        assert_eq!(doc_so_raw(&state).unwrap()["cau_hinh_bao"]["dich"], dich);
    }

    #[tokio::test]
    async fn cau_hinh_cu_trung_dich_chi_gui_va_dem_loi_mot_lan() {
        let (_tam, state) = so_thu();
        let mut so = doc_so_raw(&state).unwrap();
        let dich = so["cau_hinh_bao"]["dich"][0].clone();
        so["cau_hinh_bao"]["dich"].as_array_mut().unwrap().push(dich);
        ghi_so_raw(&state, &so).unwrap();

        let tin = tao_bao(&state);
        let kq: Vec<_> = tin.into_iter().map(|t| (t, false)).collect();
        ghi_ket_qua(&state, &kq).unwrap();
        assert_eq!(doc_so_raw(&state).unwrap()["bao_cho"]["gui-thu|mot"]["lan_loi"], 1);
        assert_eq!(luot_sau(&state).len(), 2);

        tiep_tuc(&state).unwrap();
        let thuong = luot_sau(&state);
        assert_eq!(thuong.len(), 2);
        let mac = thuong[0].mac[0].clone();
        let kq: Vec<_> = thuong.into_iter().map(|t| (t, false)).collect();
        ghi_ket_qua(&state, &kq).unwrap();
        assert_eq!(doc_so_raw(&state).unwrap()["thiet_bi"][&mac]["lan_loi_bao"]["gui-thu|mot"], 1);
    }

    #[tokio::test]
    async fn may_quen_con_bo_dem_loi_cu_khong_lam_bat_bao_loi() {
        let (_tam, state) = so_thu();
        let mut so = doc_so_raw(&state).unwrap();
        so["thiet_bi"]["02:00:00:00:00:01"] = json!({
            "mac": "02:00:00:00:00:01",
            "trang_thai": "la",
            "lan_loi_bao": {"gui-thu|mot": TOI_DA_THU_LAI_BAO},
            "da_bao": {}
        });
        ghi_so_raw(&state, &so).unwrap();
        assert_eq!(trang_thai(&state).await["bao_loi"], true);
        chot_so(&state).unwrap();
        let tt = trang_thai(&state).await;
        assert_eq!(tt["quen"], 1);
        assert_eq!(tt["bao_loi"], false);
    }

    #[tokio::test]
    async fn bo_kenh_loi_khong_con_bao_loi_may_la() {
        let (_tam, state) = so_thu();
        let mut so = doc_so_raw(&state).unwrap();
        let mac = format!("02:00:00:00:00:{:02x}", 1);
        so["thiet_bi"][&mac] = json!({
            "mac": mac,
            "trang_thai": "la",
            "lan_loi_bao": {"gui-thu|mot": TOI_DA_THU_LAI_BAO},
            "da_bao": {}
        });
        ghi_so_raw(&state, &so).unwrap();
        assert_eq!(trang_thai(&state).await["bao_loi"], true);

        let than = json!({"bat": true, "dich": [{"module": "gui-thu", "kenh_id": "hai"}]});
        super::super::dat_cau_hinh_voi_kenh(&state, than.as_object().unwrap(), |_| {
            Ok(vec!["mot".into(), "hai".into()])
        }).unwrap();
        let tt = trang_thai(&state).await;
        assert_eq!(tt["la"], 1);
        assert_eq!(tt["bao_loi"], false);
    }

    #[tokio::test]
    async fn tat_bao_giu_dich_khong_bao_loi_may_la() {
        let (_tam, state) = so_thu();
        tao_bao(&state);
        tiep_tuc(&state).unwrap();
        kiem_tat_bao_giu_dich(&state, true).await;
    }

    #[tokio::test]
    async fn tam_dung_chi_tinh_loi_canh_bao_bao() {
        let (_tam, state) = so_thu();
        tao_bao(&state);
        tiep_tuc(&state).unwrap();
        for _ in 0..TOI_DA_THU_LAI_BAO {
            let kq: Vec<_> = luot_sau(&state).into_iter().map(|t| (t, false)).collect();
            ghi_ket_qua(&state, &kq).unwrap();
        }
        assert_eq!(trang_thai(&state).await["bao_loi"], true);
        let may = (7..=12).map(|i| {
            let mac = format!("02:00:00:00:00:{i:02x}");
            (mac, May { ten_tu_khai: None, nguon: "nguon-thu".into(), ip: None, ngau_nhien: true })
        }).collect();
        ghi_vao_so(&state, &ThayDuoc { may, nguon: Vec::new() }).unwrap();
        let tt = trang_thai(&state).await;
        assert_eq!(tt["tam_dung"], true);
        assert_eq!(tt["bao_loi"], false);
        tiep_tuc(&state).unwrap();
        assert_eq!(trang_thai(&state).await["bao_loi"], true);
    }

    #[tokio::test]
    async fn dich_da_bao_khong_tinh_bo_dem_loi_cu() {
        let (_tam, state) = so_thu();
        let mut so = doc_so_raw(&state).unwrap();
        let mac = format!("02:00:00:00:00:{:02x}", 1);
        so["thiet_bi"][&mac] = json!({
            "mac": mac,
            "trang_thai": "la",
            "lan_loi_bao": {"gui-thu|mot": TOI_DA_THU_LAI_BAO},
            "da_bao": {"gui-thu|mot": "2026-01-01T00:00:00Z"}
        });
        ghi_so_raw(&state, &so).unwrap();
        assert_eq!(trang_thai(&state).await["bao_loi"], false);
        let tin = luot_sau(&state);
        assert_eq!(tin.len(), 1);
        assert_eq!(tin[0].kenh_id, "hai");
    }
}
