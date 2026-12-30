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
    let tin = match ghi_vao_so(state, &thay) {
        Ok((so, bao)) => soan_tin(state, &so, bao.as_ref()),
        Err(_) => return tracing::warn!("không ghi được sổ thiết bị"),
    };
    let mut kq = Vec::new();
    for t in tin {
        let gui = gui_ra::gui_den_dich(state, &t.module, Some(&t.kenh_id), json!({"van_ban": t.chu}), "so_thiet_bi").await;
        kq.push((t, gui.is_ok()));
    }
    if kq.iter().any(|(t, _)| t.bao || !t.mac.is_empty()) && ghi_ket_qua(state, &kq).is_err() {
        tracing::warn!("không ghi được kết quả báo máy lạ");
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

/// Sổ sau khi ghi, và các máy mới nếu lượt này là «bão» (quá nhiều máy mới cùng lúc: đổi router, có kẻ quét mạng…).
fn ghi_vao_so(state: &AppState, thay: &ThayDuoc) -> Result<(Value, Option<Vec<String>>), LoiApi> {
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
        // Lưu bền cảnh báo bão đang chờ theo từng đích để thử gửi lại dù đang tạm dừng.
        let mut cho = Map::new();
        for d in so["cau_hinh_bao"]["dich"].as_array().into_iter().flatten() {
            if let (Some(m), Some(k)) = (d["module"].as_str(), d["kenh_id"].as_str()) {
                cho.insert(khoa_dich(m, k), json!(moi));
            }
        }
        so["bao_cho"] = cho.into();
        let cau = format!("Phát hiện bão thiết bị ({} máy mới). Tạm dừng báo tự động.", moi.len());
        ghi_nhat_ky(state, "canh_bao", &cau, [("so_may_moi".to_string(), json!(moi.len()))].into());
    }
    ghi_so_raw(state, &so)?;
    Ok((so, la_bao.then_some(moi)))
}

fn soan_tin(state: &AppState, so: &Value, bao: Option<&Vec<String>>) -> Vec<Tin> {
    let cfg = &so["cau_hinh_bao"];
    if so["da_chot"] != true || cfg["bat"] != true {
        return Vec::new();
    }
    let trong = Map::new();
    let tb = so["thiet_bi"].as_object().unwrap_or(&trong);
    let mut ra = Vec::new();
    for d in cfg["dich"].as_array().into_iter().flatten() {
        let (Some(module), Some(kenh_id)) = (d["module"].as_str(), d["kenh_id"].as_str()) else { continue };
        if !kiem_tra_dich_hop_le(state, module, kenh_id) {
            continue;
        }
        let mut them = |chu: String, mac: Vec<String>| ra.push(Tin { module: module.into(), kenh_id: kenh_id.into(), chu, mac, bao: false });
        // Cảnh báo bão chờ theo từng đích; hết tạm dừng thì máy chờ đi theo tin thường.
        let cho_dich: Vec<String> = so["bao_cho"][khoa_dich(module, kenh_id)].as_array().into_iter().flatten()
            .filter_map(|v| v.as_str().map(str::to_string)).collect();
        let ds_bao: Option<Vec<String>> = bao.cloned()
            .or_else(|| (so["tam_dung"] == true && !cho_dich.is_empty()).then_some(cho_dich));
        if so["tam_dung"] == true && ds_bao.is_none() {
            continue;
        }
        if let Some(moi) = &ds_bao {
            let mac = liet_ke(moi.iter().map(|m| che_mac(m)), moi.len(), ", ");
            let chu = "máy mới cùng vào mạng một lúc. Em tạm dừng báo từng máy để khỏi dồn tin; mở lại ở trang Mạng nhà. MAC";
            ra.push(Tin { module: module.into(), kenh_id: kenh_id.into(),
                chu: format!("Cảnh báo: {} {chu}: {mac}.", moi.len()), mac: moi.clone(), bao: true });
            continue;
        }
        let khoa = khoa_dich(module, kenh_id);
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

fn khoa_dich(module: &str, kenh_id: &str) -> String {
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
            if *xong {
                if let Some(cho) = so["bao_cho"].as_object_mut() {
                    cho.remove(&khoa);
                }
                ghi_nhat_ky(state, "thong_tin", &format!("Đã báo cảnh báo bão thiết bị qua {}", t.module),
                    [("dich".to_string(), json!(khoa))].into());
            } else {
                ghi_nhat_ky(state, "canh_bao", &format!("Không gửi được cảnh báo bão thiết bị tới {khoa}, sẽ thử lại"),
                    [("dich".to_string(), json!(khoa))].into());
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
