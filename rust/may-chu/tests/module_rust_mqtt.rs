//! mqtt bản Rust với máy chủ MQTT giả.

mod chung_module;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chung_module::{Tam, goi, khoa_khach, qt};
use may_chu::AppState;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::broadcast;

const CAI: &str = "/api/modules/mqtt/cai";
const MAT_KHAU: &str = "mat-khau-gia-mqtt";

#[derive(Clone)]
struct May {
    cong: u16,
    giu: Arc<Mutex<Vec<(String, String)>>>,
    lenh: Arc<Mutex<Vec<(String, String)>>>,
    loc: Arc<Mutex<Vec<String>>>,
    /// Từ chối đăng ký mọi chủ đề; không xác nhận lệnh.
    cam: Arc<Mutex<(bool, bool)>>,
    phat: broadcast::Sender<(String, String)>,
    ngat: broadcast::Sender<()>,
    dang_noi: Arc<Mutex<usize>>,
}

fn tin(c: &str, t: &str) -> Vec<u8> {
    let mut than = (c.len() as u16).to_be_bytes().to_vec();
    than.extend(c.as_bytes());
    than.extend(t.as_bytes());
    let mut ra = vec![0x30];
    let mut n = than.len();
    while n >= 128 {
        ra.push((n % 128) as u8 | 0x80);
        n /= 128;
    }
    ra.push(n as u8);
    ra.extend(than);
    ra
}

fn khop(loc: &str, chu_de: &str) -> bool {
    let (l, c): (Vec<_>, Vec<_>) = (loc.split('/').collect(), chu_de.split('/').collect());
    let rong = l.last() == Some(&"#");
    let n = if rong { l.len() - 1 } else { l.len() };
    (if rong { c.len() >= n } else { c.len() == n }) && l[..n].iter().zip(&c).all(|(a, b)| *a == "+" || a == b)
}

async fn phuc_vu(mut s: TcpStream, m: May) -> Option<()> {
    let mut phat = m.phat.subscribe();
    let mut ngat = m.ngat.subscribe();
    loop {
        let dau = tokio::select! {
            _ = ngat.recv() => return None,
            d = s.read_u8() => d.ok()?,
            t = phat.recv() => { let (c, t) = t.ok()?; s.write_all(&tin(&c, &t)).await.ok()?; continue }
        };
        let (mut n, mut dich) = (0_usize, 0);
        loop {
            let b = s.read_u8().await.ok()?;
            n |= usize::from(b & 0x7f) << dich;
            dich += 7;
            if b & 0x80 == 0 {
                break;
            }
        }
        let mut than = vec![0; n];
        s.read_exact(&mut than).await.ok()?;
        let chu = |i: usize| { let d = usize::from(u16::from_be_bytes([than[i], than[i + 1]])); (String::from_utf8(than[i + 2..i + 2 + d].to_vec()).unwrap(), i + 2 + d) };
        match dau >> 4 {
            1 => {
                let (_, i) = chu(10);
                let dung = than[7] & 0xC0 == 0xC0 && { let (u, i) = chu(i); u == "w2a" && chu(i).0 == MAT_KHAU };
                s.write_all(&[0x20, 2, 0, if dung { 0 } else { 5 }]).await.ok()?;
                if !dung {
                    return None;
                }
                *m.dang_noi.lock().unwrap() += 1;
            }
            8 => {
                let (mut i, mut ds) = (2, Vec::new());
                while i < n {
                    let (c, k) = chu(i);
                    ds.push(c);
                    i = k + 1;
                }
                let ma = if m.cam.lock().unwrap().0 { 0x80 } else { 0 };
                let mut ra = vec![0x90, 2 + ds.len() as u8, than[0], than[1]];
                ra.extend(ds.iter().map(|_| ma));
                m.loc.lock().unwrap().extend(ds.clone());
                s.write_all(&ra).await.ok()?;
                let giu = m.giu.lock().unwrap().clone();
                for (c, t) in giu.iter().filter(|(c, _)| ma == 0 && ds.iter().any(|l| khop(l, c))) {
                    s.write_all(&tin(c, t)).await.ok()?;
                }
            }
            3 => {
                let (c, i) = chu(0);
                m.lenh.lock().unwrap().push((c, String::from_utf8(than[i + 2..].to_vec()).unwrap()));
                if !m.cam.lock().unwrap().1 {
                    s.write_all(&[0x40, 2, than[i], than[i + 1]]).await.ok()?;
                }
            }
            12 => s.write_all(&[0xD0, 0]).await.ok()?,
            _ => return None,
        }
    }
}

impl May {
    async fn mo(giu: &[(&str, Value)]) -> Self {
        let nghe = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let chu = |v: &Value| v.as_str().map_or_else(|| v.to_string(), String::from);
        let m = Self {
            cong: nghe.local_addr().unwrap().port(),
            giu: Arc::new(Mutex::new(giu.iter().map(|(c, v)| ((*c).to_string(), chu(v))).collect())),
            lenh: Arc::default(),
            loc: Arc::default(),
            cam: Arc::default(),
            phat: broadcast::channel(16).0,
            ngat: broadcast::channel(1).0,
            dang_noi: Arc::default(),
        };
        let g = m.clone();
        tokio::spawn(async move {
            while let Ok((s, _)) = nghe.accept().await {
                let g = g.clone();
                tokio::spawn(async move {
                    let truoc = g.dang_noi.clone();
                    if phuc_vu(s, g).await.is_none() {
                        let mut n = truoc.lock().unwrap();
                        *n = n.saturating_sub(1);
                    }
                });
            }
        });
        m
    }

    fn cau_hinh(&self, them: Value) -> Value {
        let mut c = json!({"dia_chi": format!("127.0.0.1:{}", self.cong), "nguoi_dung": "w2a", "mat_khau": MAT_KHAU, "cho_phep_dieu_khien": "true"});
        for (k, v) in them.as_object().unwrap() {
            c[k] = v.clone();
        }
        json!({"cau_hinh": c})
    }

    fn da_nhan(&self) -> Vec<(String, String)> {
        std::mem::take(&mut self.lenh.lock().unwrap())
    }
}

fn nha() -> Vec<(&'static str, Value)> {
    let z = |ten: &str| json!({"name": ten});
    let sv = json!([{"topic": "z2m/den/availability", "value_template": "{{ value_json.state }}"}]);
    vec![
        ("homeassistant/light/den/light/config", json!({"name": null, "device": z("Đèn bếp"), "schema": "json", "brightness": true,
            "command_topic": "z2m/den/set", "state_topic": "z2m/den", "availability": sv})),
        ("homeassistant/sensor/nh/temperature/config", json!({"device": z("Cảm biến"), "device_class": "temperature", "unit_of_measurement": "°C",
            "state_topic": "z2m/cb", "value_template": "{{ value_json.temperature | round(1) }}"})),
        ("homeassistant/lock/cua/lock/config", json!({"name": "Khoá", "device": z("Cửa"), "command_topic": "z2m/cua/set", "state_topic": "z2m/cua"})),
        ("homeassistant/switch/o1/config", json!({"name": "Ổ", "cmd_t": "o1/set", "stat_t": "o1"})),
        ("homeassistant/switch/o2/config", json!({"name": "Ổ", "cmd_t": "o2/set", "stat_t": "o2"})),
        ("z2m/den", json!({"state": "ON", "brightness": 120})),
        ("z2m/den/availability", json!({"state": "online"})),
        ("z2m/cb", json!({"temperature": 25.349, "humidity": 60})),
        ("o1", json!("OFF")),
        ("frigate/san/person", json!("2")),
        ("la/x/y/z/t/u/v", json!("7")),
        ("o1/set", json!("ON")),
    ]
}

async fn bang(st: &AppState) -> BTreeMap<String, Value> {
    let (ma, v) = qt(st, "GET", "/api/thiet-bi", Value::Null).await;
    assert_eq!(ma, 200, "{v}");
    let ds = v["thiet_bi"].as_array().or_else(|| v["thuc_the"].as_array()).unwrap_or_else(|| panic!("{v}")).clone();
    ds.into_iter().map(|e| (e["id"].as_str().unwrap().trim_start_matches("mqtt.").to_string(), e)).collect()
}

async fn cho(mut dk: impl AsyncFnMut() -> bool) -> bool {
    for _ in 0..100 {
        if dk().await {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    false
}

async fn suc_khoe(st: &AppState) -> Value {
    qt(st, "GET", "/api/modules/mqtt/suc-khoe", Value::Null).await.1
}

async fn cai(m: &May, tam: &Tam) -> AppState {
    let st = tam.trang_thai();
    let (ma, v) = qt(&st, "POST", CAI, m.cau_hinh(json!({}))).await;
    assert_eq!(ma, 200, "{v}");
    assert!(cho(async || { let s = suc_khoe(&st).await; s["ok"] == json!(true) && s["so_chu_de"] == json!(7) }).await, "{}", suc_khoe(&st).await);
    st
}

#[tokio::test]
async fn hien_thiet_bi_va_so_lieu_da_tinh() {
    let m = May::mo(&nha()).await;
    let tam = Tam::tao(&["mqtt"]);
    let st = cai(&m, &tam).await;
    assert!(!m.loc.lock().unwrap().iter().any(|l| l == "#"), "EMQX từ chối «#»");
    assert_eq!(m.loc.lock().unwrap()[..2], ["homeassistant/+/+/config", "homeassistant/+/+/+/config"], "bản khai phải nghe trước");
    let b = bang(&st).await;
    let nhiet = &b["cam_bien_temperature"];
    assert_eq!((&nhiet["trang_thai"]["gia_tri"], &nhiet["trang_thai"]["don_vi"]), (&json!("25.3"), &json!("°C")), "{nhiet}");
    assert_eq!(b["den_bep_light"]["trang_thai"]["gia_tri"], "on");
    assert_eq!(b["camera_san_person"]["trang_thai"]["gia_tri"], "2");
    assert_eq!(b["la_la_x_y_z_t_u_v"]["trang_thai"]["gia_tri"], "7", "chủ đề sâu bảy tầng");
    assert_eq!(b["cua_khoa"]["tinh_nang"], json!([]));
    assert_eq!(b["cua_khoa"]["trang_thai"]["hop_le"], false);
    // Hai ổ trùng tên: mỗi ổ một mã theo chủ đề, không ổ nào mang mã trần.
    let o: Vec<&String> = b.keys().filter(|k| k.starts_with("o_o_")).collect();
    assert_eq!((o.len(), b.contains_key("o_o")), (2, false), "{:?}", b.keys());
    assert!(!b.keys().any(|k| k.ends_with("set")), "{:?}", b.keys());

    m.phat.send(("z2m/cb".into(), json!({"temperature": 26}).to_string())).unwrap();
    m.phat.send(("homeassistant/lock/cua/lock/config".into(), String::new())).unwrap();
    assert!(cho(async || { let b = bang(&st).await; b["cam_bien_temperature"]["trang_thai"]["gia_tri"] == "26" && !b.contains_key("cua_khoa") }).await, "{:?}", bang(&st).await);
    assert!(!tam.doc("modules.json").contains(MAT_KHAU) && !suc_khoe(&st).await.to_string().contains(MAT_KHAU));
}

#[tokio::test]
async fn ma_tung_trung_giu_duoi_khi_go_va_khoi_dong_lai() {
    let mut ds = nha();
    let khai_b = "homeassistant/switch/o2/config";
    ds.retain(|(c, _)| *c != khai_b);
    let m = May::mo(&ds).await;
    let tam = Tam::tao(&["mqtt"]);
    let st = cai(&m, &tam).await;
    let b = bang(&st).await;
    assert!(b.contains_key("o_o") && b.contains_key("den_bep_light"));

    let tin_b = json!({"name": "Ổ", "cmd_t": "o2/set", "stat_t": "o2"}).to_string();
    m.giu.lock().unwrap().push((khai_b.into(), tin_b.clone()));
    m.phat.send((khai_b.into(), tin_b)).unwrap();
    m.phat.send(("o2".into(), "ON".into())).unwrap();
    assert!(cho(async || {
        let b = bang(&st).await;
        !b.contains_key("o_o") && b.iter().any(|(k, d)| k.starts_with("o_o_") && d["trang_thai"]["gia_tri"] == "on")
    }).await);
    let b = bang(&st).await;
    let ma_b = b.iter().find(|(k, d)| k.starts_with("o_o_") && d["trang_thai"]["gia_tri"] == "on").unwrap().0.clone();

    let khai_a = "homeassistant/switch/o1/config";
    m.giu.lock().unwrap().retain(|(c, _)| c != khai_a);
    m.phat.send((khai_a.into(), String::new())).unwrap();
    assert!(cho(async || {
        let b = bang(&st).await;
        b.keys().filter(|k| k.starts_with("o_o_")).count() == 1 && b.contains_key(&ma_b) && !b.contains_key("o_o")
    }).await);
    assert!(bang(&st).await.contains_key("den_bep_light"));

    drop(st);
    let st = tam.trang_thai();
    may_chu::module_rust::nap_tu_dia(&st);
    assert!(cho(async || suc_khoe(&st).await["ok"] == true).await);
    assert!(cho(async || {
        let b = bang(&st).await;
        b.contains_key(&ma_b) && !b.contains_key("o_o") && b.contains_key("den_bep_light")
    }).await);
}

#[tokio::test]
async fn go_thiet_bi_moi_thi_chu_cu_nhan_lai_dung_ma() {
    let mut ds = nha();
    let khai_b = "homeassistant/switch/o2/config";
    ds.retain(|(c, _)| *c != khai_b);
    let m = May::mo(&ds).await;
    let tam = Tam::tao(&["mqtt"]);
    let st = cai(&m, &tam).await;
    assert!(bang(&st).await.contains_key("o_o"));
    let duong = "/api/thiet-bi/mqtt.o_o";
    assert_eq!(qt(&st, "POST", &format!("{duong}/xac-nhan"), json!({"rui_ro": "ghi"})).await.0, 200);

    let tin = json!({"name": "Ổ", "cmd_t": "o2/set", "stat_t": "o2"});
    m.phat.send((khai_b.into(), tin.to_string())).unwrap();
    assert!(cho(async || {
        let b = bang(&st).await;
        !b.contains_key("o_o") && b.keys().filter(|k| k.starts_with("o_o_")).count() == 2
    }).await);
    m.phat.send((khai_b.into(), String::new())).unwrap();
    assert!(cho(async || bang(&st).await.contains_key("o_o")).await);
    let (ma, v) = qt(&st, "POST", &format!("{duong}/hanh-dong"), json!({"hanh_dong": "bat"})).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(m.da_nhan(), [("o1/set".to_string(), "ON".to_string())]);

    drop(st);
    let st = tam.trang_thai();
    may_chu::module_rust::nap_tu_dia(&st);
    assert!(cho(async || bang(&st).await.contains_key("o_o")).await);
}

#[tokio::test]
async fn go_chu_cu_truoc_khi_them_thiet_bi_cung_ten_khong_chuyen_ma() {
    let mut ds = nha();
    let khai_a = "homeassistant/switch/o1/config";
    let khai_b = "homeassistant/switch/o2/config";
    ds.retain(|(c, _)| *c != khai_b);
    let m = May::mo(&ds).await;
    let tam = Tam::tao(&["mqtt"]);
    let st = cai(&m, &tam).await;
    assert!(bang(&st).await.contains_key("o_o"));
    m.phat.send((khai_a.into(), String::new())).unwrap();
    assert!(cho(async || !bang(&st).await.contains_key("o_o")).await);
    let tin = json!({"name": "Ổ", "cmd_t": "o2/set", "stat_t": "o2"});
    m.phat.send((khai_b.into(), tin.to_string())).unwrap();
    m.phat.send(("o2".into(), "ON".into())).unwrap();
    assert!(cho(async || {
        let b = bang(&st).await;
        !b.contains_key("o_o") && b.iter().any(|(k, d)| k.starts_with("o_o_") && d["trang_thai"]["gia_tri"] == "on")
    }).await);
    let (ma, _) = qt(&st, "POST", "/api/thiet-bi/mqtt.o_o/hanh-dong", json!({"hanh_dong": "bat", "xac_nhan": true})).await;
    assert!(ma >= 400);
    assert!(m.da_nhan().is_empty());
}

#[tokio::test]
async fn tinh_mau_tren_ca_ban_tin_json_dai() {
    let m = May::mo(&nha()).await;
    let tam = Tam::tao(&["mqtt"]);
    let st = cai(&m, &tam).await;
    let tin = json!({"dem": "x".repeat(10_000), "temperature": 31.2});
    m.phat.send(("z2m/cb".into(), tin.to_string())).unwrap();
    assert!(cho(async || {
        let b = bang(&st).await;
        let tt = &b["cam_bien_temperature"]["trang_thai"];
        tt["hop_le"] == true && tt["gia_tri"] == "31.2"
    }).await);
}

#[tokio::test]
async fn chu_de_chua_khai_chi_giu_toi_8192_byte() {
    let m = May::mo(&nha()).await;
    let tam = Tam::tao(&["mqtt"]);
    let st = cai(&m, &tam).await;
    let dai = format!("{}đ{}", "x".repeat(8191), "y".repeat(2000));
    m.phat.send(("thu/dai".into(), dai.clone())).unwrap();
    assert!(cho(async || bang(&st).await.contains_key("thu_thu_dai")).await);
    // Bản khai tới sau đọc giá trị đang giữ, máy chủ không phát lại tin cũ.
    let khai = json!({"name": "Đếm", "state_topic": "thu/dai", "value_template": "{{ value | length }}"});
    m.phat.send(("homeassistant/sensor/dem/config".into(), khai.to_string())).unwrap();
    assert!(cho(async || {
        let b = bang(&st).await;
        b.get("dem_dem").is_some_and(|d| d["trang_thai"]["gia_tri"] == "8191")
    }).await);
    m.phat.send(("thu/dai".into(), dai)).unwrap();
    assert!(cho(async || bang(&st).await["dem_dem"]["trang_thai"]["gia_tri"] == "10192").await);
}

#[tokio::test]
async fn noi_lai_khong_dung_so_lieu_va_kha_dung_phien_cu() {
    let m = May::mo(&nha()).await;
    let tam = Tam::tao(&["mqtt"]);
    let st = cai(&m, &tam).await;
    assert_eq!(bang(&st).await["den_bep_light"]["trang_thai"]["hop_le"], true);
    m.giu.lock().unwrap().retain(|(c, _)| !matches!(c.as_str(), "z2m/den" | "z2m/den/availability" | "z2m/cb"));
    m.loc.lock().unwrap().clear();
    m.ngat.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            if m.loc.lock().unwrap().iter().any(|c| c == "z2m/cb") && suc_khoe(&st).await["ok"] == true {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }).await.unwrap();
    let b = bang(&st).await;
    assert_eq!(b["cam_bien_temperature"]["trang_thai"]["hop_le"], false);
    assert_eq!(b["den_bep_light"]["trang_thai"]["hop_le"], false);
    m.phat.send(("z2m/den".into(), json!({"state": "OFF"}).to_string())).unwrap();
    m.phat.send(("z2m/cb".into(), json!({"temperature": 22}).to_string())).unwrap();
    assert!(cho(async || bang(&st).await["cam_bien_temperature"]["trang_thai"]["gia_tri"] == "22").await);
    assert_eq!(bang(&st).await["den_bep_light"]["trang_thai"]["hop_le"], false);
    m.phat.send(("z2m/den/availability".into(), json!({"state": "online"}).to_string())).unwrap();
    assert!(cho(async || {
        let b = bang(&st).await;
        let tt = &b["den_bep_light"]["trang_thai"];
        tt["hop_le"] == true && tt["gia_tri"] == "off"
    }).await);
}

#[tokio::test]
async fn go_ban_khai_thi_chu_de_cu_khong_con_duoc_mien_tran() {
    let m = May::mo(&nha()).await;
    {
        let mut giu = m.giu.lock().unwrap();
        giu.extend((0..5000).map(|i| (format!("thu/{i}"), "1".into())));
    }
    let tam = Tam::tao(&["mqtt"]);
    let st = tam.trang_thai();
    let (ma, v) = qt(&st, "POST", CAI, m.cau_hinh(json!({}))).await;
    assert_eq!(ma, 200, "{v}");
    assert!(cho(async || suc_khoe(&st).await["so_chu_de"] == 5000).await);
    m.phat.send(("o2".into(), "ON".into())).unwrap();
    assert!(cho(async || suc_khoe(&st).await["so_chu_de"] == 5001).await);
    m.phat.send(("homeassistant/switch/o2/config".into(), String::new())).unwrap();
    assert!(cho(async || suc_khoe(&st).await["so_chu_de"] == 5000).await);
    m.phat.send(("o2".into(), "OFF".into())).unwrap();
    m.phat.send(("z2m/cb".into(), json!({"temperature": 28}).to_string())).unwrap();
    assert!(cho(async || bang(&st).await["cam_bien_temperature"]["trang_thai"]["gia_tri"] == "28").await);
    assert_eq!(suc_khoe(&st).await["so_chu_de"], 5000);

    // Khai lại trong cùng phiên, chỉ máy chủ còn giữ trạng thái.
    m.giu.lock().unwrap().push(("o2".into(), "ON".into()));
    let so_lan = || m.loc.lock().unwrap().iter().filter(|c| c.as_str() == "o2").count();
    let truoc = so_lan();
    assert!(truoc > 0);
    let khai = json!({"name": "Ổ", "cmd_t": "o2/set", "stat_t": "o2"});
    m.phat.send(("homeassistant/switch/o2/config".into(), khai.to_string())).unwrap();
    assert!(cho(async || {
        let b = bang(&st).await;
        so_lan() == truoc + 1 && b.iter().any(|(k, d)| {
            k.starts_with("o_o_") && d["trang_thai"]["hop_le"] == true && d["trang_thai"]["gia_tri"] == "on"
        })
    }).await, "phải đăng ký lại để nhận trạng thái máy chủ đang giữ");
    assert_eq!(suc_khoe(&st).await["so_chu_de"], 5001);
}

#[tokio::test]
async fn khai_lai_cung_phien_khong_de_tin_luu_giu_ghi_de_trang_thai_moi() {
    let mut ds = nha();
    ds.retain(|(c, _)| *c != "homeassistant/switch/o2/config");
    let m = May::mo(&ds).await;
    let tam = Tam::tao(&["mqtt"]);
    let st = cai(&m, &tam).await;
    let khai = "homeassistant/switch/o1/config";
    let so_lan = || m.loc.lock().unwrap().iter().filter(|c| c.as_str() == "o1").count();
    // Phiên thử lúc cài và phiên thật đều đăng ký một lần; mốc đếm lấy theo hiện trạng.
    let truoc = so_lan();
    assert!(truoc >= 1);
    assert_eq!(bang(&st).await["o_o"]["trang_thai"]["gia_tri"], "off");

    // Máy chủ vẫn giữ OFF, ổ chỉ phát ON cho phiên đang nghe.
    m.phat.send(("o1".into(), "ON".into())).unwrap();
    assert!(cho(async || bang(&st).await["o_o"]["trang_thai"]["gia_tri"] == "on").await);
    m.phat.send((khai.into(), String::new())).unwrap();
    assert!(cho(async || !bang(&st).await.contains_key("o_o")).await);

    let tin = json!({"name": "Ổ", "cmd_t": "o1/set", "stat_t": "o1"});
    m.phat.send((khai.into(), tin.to_string())).unwrap();
    // Chờ tin lưu giữ của chủ đề mới để biết máy chủ đã xử lý các đăng ký trước đó.
    m.giu.lock().unwrap().push(("thu/moc".into(), "1".into()));
    let moc = json!({"name": "Mốc", "state_topic": "thu/moc"});
    m.phat.send(("homeassistant/sensor/moc/config".into(), moc.to_string())).unwrap();
    assert!(cho(async || bang(&st).await.get("moc_moc").is_some_and(|d| d["trang_thai"]["gia_tri"] == "1")).await);
    let b = bang(&st).await;
    assert_eq!(b["o_o"]["trang_thai"]["hop_le"], true);
    assert_eq!(b["o_o"]["trang_thai"]["gia_tri"], "on");
    assert_eq!(so_lan(), truoc);

    m.ngat.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            if so_lan() == truoc + 1 && bang(&st).await.get("o_o").is_some_and(|d| d["trang_thai"]["gia_tri"] == "off") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }).await.expect("phiên mới phải đăng ký lại và nhận OFF");
}

#[tokio::test]
async fn dieu_khien_dung_chu_de_va_quyen() {
    let m = May::mo(&nha()).await;
    let tam = Tam::tao(&["mqtt"]);
    let st = cai(&m, &tam).await;
    let den = "/api/thiet-bi/mqtt.den_bep_light";
    let lam = |duong: String, than: Value| { let st = st.clone(); async move { qt(&st, "POST", &duong, than).await } };
    let (ma, v) = lam(format!("{den}/xac-nhan"), json!({"rui_ro": "ghi"})).await;
    assert_eq!(ma, 200, "{v}");
    let (ma, v) = lam(format!("{den}/hanh-dong"), json!({"hanh_dong": "chinh_sang", "tham_so": {"muc_sang": 50}})).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(m.da_nhan(), [("z2m/den/set".to_string(), json!({"state": "ON", "brightness": 128}).to_string())]);
    for (duong, than) in [
        (den, json!({"hanh_dong": "chinh_sang", "tham_so": {"muc_sang": 500}})),
        (den, json!({"hanh_dong": "bat", "tham_so": {"chu_de": "khac"}})),
        ("/api/thiet-bi/mqtt.cua_khoa", json!({"hanh_dong": "bat", "xac_nhan": true})),
        ("/api/thiet-bi/mqtt.la_la_x_y_z_t_u_v", json!({"hanh_dong": "bat", "xac_nhan": true})),
    ] {
        let (ma, v) = lam(format!("{duong}/hanh-dong"), than).await;
        assert!(ma >= 400, "{duong} {v}");
    }
    let k = khoa_khach(&tam);
    let than = json!({"hanh_dong": "bat"});
    assert_eq!(goi(&st, "POST", &format!("{den}/hanh-dong"), Some(&k), than.clone()).await.0, 403);
    assert_eq!(goi(&st, "POST", &format!("{den}/hanh-dong"), None, than.clone()).await.0, 401);
    assert_eq!(goi(&st, "POST", CAI, Some(&k), m.cau_hinh(json!({}))).await.0, 403);
    assert!(m.da_nhan().is_empty());

    // Đèn mất nguồn thì không nhận lệnh.
    m.phat.send(("z2m/den/availability".into(), json!({"state": "offline"}).to_string())).unwrap();
    assert!(cho(async || bang(&st).await["den_bep_light"]["trang_thai"]["hop_le"] == json!(false)).await);
    assert_eq!(lam(format!("{den}/hanh-dong"), than.clone()).await.0, 502);
    assert!(m.da_nhan().is_empty());

    // Tắt điều khiển thì không còn hành động nào.
    assert_eq!(qt(&st, "POST", CAI, m.cau_hinh(json!({"cho_phep_dieu_khien": "false"}))).await.0, 200);
    assert!(cho(async || bang(&st).await.get("den_bep_light").is_some_and(|d| d["tinh_nang"] == json!([]))).await);
    assert!(lam(format!("{den}/hanh-dong"), than).await.0 >= 400);
    assert!(m.da_nhan().is_empty());
}

#[tokio::test]
async fn quat_dung_mau_bat_tat_va_khong_gui_khi_mau_hong() {
    let m = May::mo(&nha()).await;
    let tam = Tam::tao(&["mqtt"]);
    let st = cai(&m, &tam).await;
    let khai = "homeassistant/fan/quat/config";
    let mut d = json!({"name": "Quạt", "command_topic": "quat/set", "payload_on": "CHAY", "payload_off": "NGHI",
        "command_template": "{\"power\":\"{{ value }}\"}"});
    m.phat.send((khai.into(), d.to_string())).unwrap();
    assert!(cho(async || bang(&st).await.contains_key("quat_quat")).await);
    let duong = "/api/thiet-bi/mqtt.quat_quat";
    assert_eq!(qt(&st, "POST", &format!("{duong}/xac-nhan"), json!({"rui_ro": "ghi"})).await.0, 200);
    for (viec, gia_tri) in [("bat", "CHAY"), ("tat", "NGHI")] {
        let (ma, v) = qt(&st, "POST", &format!("{duong}/hanh-dong"), json!({"hanh_dong": viec})).await;
        assert_eq!(ma, 200, "{v}");
        assert_eq!(m.da_nhan(), [("quat/set".to_string(), json!({"power": gia_tri}).to_string())]);
    }
    d["command_template"] = json!("{{ value");
    m.phat.send((khai.into(), d.to_string())).unwrap();
    m.phat.send(("z2m/cb".into(), json!({"temperature": 29}).to_string())).unwrap();
    assert!(cho(async || bang(&st).await["cam_bien_temperature"]["trang_thai"]["gia_tri"] == "29").await);
    assert_eq!(qt(&st, "POST", &format!("{duong}/hanh-dong"), json!({"hanh_dong": "bat"})).await.0, 502);
    assert!(m.da_nhan().is_empty());
}

#[tokio::test]
async fn cai_sai_thi_noi_ro_va_go_thi_ngat() {
    let m = May::mo(&nha()).await;
    let tam = Tam::tao(&["mqtt"]);
    let st = tam.trang_thai();
    let (ma, v) = qt(&st, "POST", CAI, m.cau_hinh(json!({"mat_khau": "sai-zzzz"}))).await;
    assert!(ma == 400 && v.to_string().contains("từ chối tài khoản") && !v.to_string().contains("zzzz"), "{v}");
    for sai in ["", "a b", "http://a", "u:p@127.0.0.1", "169.254.169.254", "127.0.0.1:99999", "127.0.0.1/x"] {
        assert_eq!(qt(&st, "POST", CAI, m.cau_hinh(json!({"dia_chi": sai}))).await.0, 400, "{sai}");
    }
    m.cam.lock().unwrap().0 = true;
    let (ma, v) = qt(&st, "POST", CAI, m.cau_hinh(json!({}))).await;
    assert!(ma == 400 && v.to_string().contains("quyền đọc"), "{v}");
    m.cam.lock().unwrap().0 = false;

    assert_eq!(qt(&st, "POST", CAI, m.cau_hinh(json!({}))).await.0, 200);
    assert!(cho(async || *m.dang_noi.lock().unwrap() == 1).await, "{}", m.dang_noi.lock().unwrap());
    // Cài đè: vẫn chỉ một kết nối.
    assert_eq!(qt(&st, "POST", CAI, m.cau_hinh(json!({}))).await.0, 200);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(*m.dang_noi.lock().unwrap(), 1);
    assert_eq!(qt(&st, "DELETE", "/api/modules/mqtt", Value::Null).await.0, 200);
    assert!(cho(async || *m.dang_noi.lock().unwrap() == 0).await);
}
