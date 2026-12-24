#![forbid(unsafe_code)]
//! Điều khiển router của mikrotik-routeros, với một router GIẢ có trạng thái. Cách cư xử chép theo số đo trên RouterOS 7.20.5:
//! - lease không có danh sách riêng nhận danh sách của máy chủ DHCP, KỂ CẢ lease tĩnh;
//! - thêm mục trùng thì bị từ chối; mục có hạn mang trường `timeout`;
//! - `disabled` chỉ có trong câu trả lời khi luật đang tắt.

mod chung_module;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use chung_module::{Tam, goi, khoa_khach, qt};
use may_chu::AppState;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const ID: &str = "mikrotik-routeros";
const MK_DOC: &str = "mat-khau-doc-gia";
const MK_GHI: &str = "mat-khau-ghi-gia";
const DIEN_THOAI: &str = "aa0000000001";
const TIVI: &str = "aa0000000002";
const LA: &str = "aa0000000009";
const DNS: &str = "aa0000000005";

type Dong = BTreeMap<String, String>;

#[derive(Default)]
struct Bang {
    lease: Vec<Dong>,
    may_chu: Vec<Dong>,
    luat: Vec<Dong>,
    muc: Vec<Dong>,
    cau: Vec<Dong>,
    canh: Vec<Dong>,
    ket_noi: Vec<Dong>,
    hang_doi: Vec<Dong>,
    so: u32,
    /// Lệnh ghi đã nhận, theo thứ tự.
    ghi: Vec<Vec<String>>,
    /// (tài khoản, lệnh) đã nhận.
    ai: Vec<(String, String)>,
    canh_tra: &'static str,
    ipv6: &'static str,
}

fn dong(ds: &[(&str, &str)]) -> Dong {
    ds.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())).collect()
}

impl Bang {
    fn them(&mut self, mut d: Dong) -> Dong {
        self.so += 1;
        d.insert(".id".into(), format!("*{:X}", self.so + 0x10));
        d
    }

    fn may(&mut self, mac: &str, ip: &str, ten: &str, dong_: bool) {
        let d = dong(&[("mac-address", mac), ("address", ip), ("host-name", ten), ("status", "bound"), ("expires-after", "7m30s"),
            ("dynamic", if dong_ { "true" } else { "false" }), ("last-seen", "1s"), ("server", "nha")]);
        let d = self.them(d);
        self.lease.push(d);
    }

    /// Địa chỉ này có ra được Internet không, xét đúng như router: danh sách riêng thắng danh sách chung.
    fn ra_mang(&self, mac: &str) -> bool {
        let l = self.lease.iter().find(|l| l["mac-address"].replace(':', "").eq_ignore_ascii_case(mac)).expect("có máy");
        let rieng = l.get("address-lists").filter(|s| !s.is_empty());
        let chung = self.may_chu[0].get("address-lists");
        let mut ds: Vec<&str> = rieng.or(chung).map(|s| s.split(',').collect()).unwrap_or_default();
        ds.extend(self.muc.iter().filter(|m| m["address"] == l["address"]).map(|m| m["list"].as_str()));
        !self.luat.iter().any(|r| r.get("disabled").is_none_or(|d| d != "true") && r["action"] == "reject" && ds.contains(&r["src-address-list"].as_str()))
    }
}

#[derive(Clone)]
struct Router(Arc<Mutex<Bang>>, u16);

fn tu(s: &str) -> Vec<u8> {
    let n = s.len();
    let mut b = if n < 0x80 { vec![n as u8] } else { vec![0x80 | (n >> 8) as u8, n as u8] };
    b.extend(s.as_bytes());
    b
}

async fn nhan_cau(s: &mut TcpStream) -> Option<Vec<String>> {
    let mut ra = Vec::new();
    loop {
        let mut n = usize::from(s.read_u8().await.ok()?);
        if n >= 0x80 {
            n = (n & 0x3F) << 8 | usize::from(s.read_u8().await.ok()?);
        }
        if n == 0 {
            return Some(ra);
        }
        let mut b = vec![0; n];
        s.read_exact(&mut b).await.ok()?;
        ra.push(String::from_utf8(b).ok()?);
    }
}

fn xu_ly(b: &mut Bang, c: &[String]) -> Result<Vec<Dong>, String> {
    let ts: Dong = c[1..].iter().filter_map(|t| t.strip_prefix('=')?.split_once('=')).map(|(k, v)| (k.into(), v.into())).collect();
    let loc: Vec<(&str, &str)> = c[1..].iter().filter_map(|t| t.strip_prefix('?')?.split_once('=')).collect();
    let (duong, viec) = c[0].rsplit_once('/').expect("đường lệnh");
    let id = ts.get(".id").cloned().unwrap_or_default();
    let canh_tra = b.canh_tra;
    let bang = match duong {
        "/ip/dhcp-server/lease" => &mut b.lease,
        "/ip/dhcp-server" => &mut b.may_chu,
        "/ip/firewall/filter" => &mut b.luat,
        "/ip/firewall/address-list" => &mut b.muc,
        "/ip/firewall/connection" => &mut b.ket_noi,
        "/interface/bridge" => &mut b.cau,
        "/tool/netwatch" => &mut b.canh,
        "/queue/simple" => &mut b.hang_doi,
        "/ip/dhcp-server/network" => return Ok(vec![dong(&[("gateway", "192.168.1.1"), ("dns-server", "192.168.1.5,1.1.1.1")])]),
        "/user/active" => return Ok(vec![dong(&[("name", "dieu-khien"), ("address", "192.168.1.2")])]),
        "/system/resource" => return Ok(vec![dong(&[("uptime", "1h"), ("cpu-load", "3")])]),
        "/ipv6/address" => return Ok(["::1/128", "fe80::1/64", b.ipv6].iter().map(|a| dong(&[("address", a)])).collect()),
        _ => return Ok(Vec::new()),
    };
    if viec == "print" {
        let mut ds: Vec<Dong> = bang.iter().filter(|d| loc.iter().all(|(k, v)| d.get(*k).is_some_and(|x| x == v))).cloned().collect();
        if duong == "/tool/netwatch" {
            ds.iter_mut().for_each(|d| drop(d.insert("status".into(), canh_tra.into())));
        }
        return Ok(ds);
    }
    b.ghi.push(c.to_vec());
    let bang = match duong {
        "/ip/dhcp-server/lease" => &mut b.lease,
        "/ip/dhcp-server" => &mut b.may_chu,
        "/ip/firewall/filter" => &mut b.luat,
        "/ip/firewall/address-list" => &mut b.muc,
        "/ip/firewall/connection" => &mut b.ket_noi,
        "/interface/bridge" => &mut b.cau,
        _ => &mut b.canh,
    };
    match viec {
        "remove" => bang.retain(|d| d[".id"] != id),
        "make-static" => drop(bang.iter_mut().find(|d| d[".id"] == id).ok_or("no such item")?.insert("dynamic".into(), "false".into())),
        "set" => {
            let d = bang.iter_mut().find(|d| d[".id"] == id).ok_or("no such item")?;
            if duong.ends_with("lease") && d["dynamic"] == "true" {
                return Err("can not change dynamic lease".into());
            }
            d.extend(ts.into_iter().filter(|(k, _)| k != ".id"));
        }
        "add" => {
            if duong.ends_with("address-list") && bang.iter().any(|d| d["list"] == ts["list"] && d["address"] == ts["address"]) {
                return Err("failure: already have such entry".into());
            }
            b.so += 1;
            let mut d = ts;
            let truoc = d.remove("place-before");
            d.insert(".id".into(), format!("*{:X}", b.so + 0x10));
            let bang = match duong {
                "/ip/firewall/filter" => &mut b.luat,
                "/ip/firewall/address-list" => &mut b.muc,
                _ => &mut b.canh,
            };
            let vt = truoc.and_then(|t| bang.iter().position(|x| x[".id"] == t)).unwrap_or(bang.len());
            bang.insert(vt, d);
        }
        _ => return Err("no such command".into()),
    }
    Ok(Vec::new())
}

async fn phuc_vu(mut s: TcpStream, r: Router) {
    let mut ten = String::new();
    while let Some(c) = nhan_cau(&mut s).await {
        let mut ra = Vec::new();
        let mut them = |ds: Vec<String>| {
            ds.iter().for_each(|t| ra.extend(tu(t)));
            ra.push(0);
        };
        if c[0] == "/login" {
            let dung = c.contains(&"=name=xem".to_string()) && c.contains(&format!("=password={MK_DOC}"))
                || c.contains(&"=name=dieu-khien".to_string()) && c.contains(&format!("=password={MK_GHI}"));
            if dung {
                ten = c[1].trim_start_matches("=name=").into();
            } else {
                them(vec!["!trap".into(), "=message=invalid user name or password (6)".into()]);
            }
        } else {
            let mut b = r.0.lock().expect("khoá");
            b.ai.push((ten.clone(), c[0].clone()));
            match xu_ly(&mut b, &c) {
                Ok(ds) => ds.into_iter().for_each(|d| them(std::iter::once("!re".to_string()).chain(d.into_iter().map(|(k, v)| format!("={k}={v}"))).collect())),
                Err(e) => them(vec!["!trap".into(), format!("=message={e}")]),
            }
        }
        them(vec!["!done".into()]);
        if s.write_all(&ra).await.is_err() {
            return;
        }
    }
}

impl Router {
    async fn tao() -> Self {
        let nghe = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("mở cổng");
        let mut b = Bang { canh_tra: "up", ..Bang::default() };
        b.may("AA:00:00:00:00:01", "192.168.1.11", "dien-thoai", true);
        b.may("AA:00:00:00:00:02", "192.168.1.12", "tivi", false);
        b.may("AA:00:00:00:00:05", "192.168.1.5", "may-dns", false);
        let d = b.them(dong(&[("name", "nha"), ("interface", "lan"), ("address-pool", "bep"), ("lease-time", "1d"), ("add-arp", "true")]));
        b.may_chu.push(d);
        let d = b.them(dong(&[("name", "lan"), ("arp", "reply-only")]));
        b.cau.push(d);
        for d in [dong(&[("chain", "forward"), ("action", "passthrough"), ("dynamic", "true"), ("comment", "luật động"), ("src-address-list", "")]),
            dong(&[("chain", "forward"), ("action", "accept"), ("comment", "luật của nhà"), ("src-address-list", "")])] {
            let d = b.them(d);
            b.luat.push(d);
        }
        let r = Self(Arc::new(Mutex::new(b)), nghe.local_addr().expect("cổng").port());
        let g = r.clone();
        tokio::spawn(async move {
            while let Ok((s, _)) = nghe.accept().await {
                tokio::spawn(phuc_vu(s, g.clone()));
            }
        });
        r
    }

    fn b(&self) -> MutexGuard<'_, Bang> {
        self.0.lock().expect("khoá")
    }

    fn da_ghi(&self) -> Vec<Vec<String>> {
        std::mem::take(&mut self.b().ghi)
    }

    async fn cai(&self, st: &AppState, them: Value) -> (u16, Value) {
        let mut ch = json!({"dia_chi": format!("127.0.0.1:{}", self.1), "tai_khoan": "xem", "mat_khau": MK_DOC, "cho_phep_khong_ma_hoa": "true"});
        ch.as_object_mut().expect("đối tượng").extend(them.as_object().cloned().unwrap_or_default());
        qt(st, "POST", "/api/modules/mikrotik-routeros/cai", json!({"cau_hinh": ch})).await
    }
}

const DK: fn() -> Value = || json!({"tai_khoan_dieu_khien": "dieu-khien", "mat_khau_dieu_khien": MK_GHI, "dia_chi_web2api": "127.0.0.1:3031"});

fn duong(ma: &str) -> String {
    format!("/api/thiet-bi/mikrotikrouteros.{ma}/hanh-dong")
}

fn than(hd: &str, ts: Value) -> Value {
    json!({"hanh_dong": hd, "tham_so": ts, "xac_nhan": true})
}

async fn lam(st: &AppState, ma: &str, hd: &str, ts: Value) -> Value {
    let (m, v) = qt(st, "POST", &duong(ma), than(hd, ts)).await;
    assert_eq!(m, 200, "{ma} {hd}: {v}");
    v
}

async fn thuc_the(st: &AppState) -> BTreeMap<String, Value> {
    let (_, v) = qt(st, "GET", "/api/thiet-bi", Value::Null).await;
    v["thuc_the"].as_array().expect("mảng").iter().map(|e| (e["id"].as_str().unwrap_or("").trim_start_matches("mikrotikrouteros.").into(), e.clone())).collect()
}

fn tao_kho() -> Tam {
    Tam::tao(&[ID])
}

#[tokio::test]
async fn khong_co_tai_khoan_dieu_khien_thi_chi_doc_nhung_van_chan_doan() {
    let r = Router::tao().await;
    let tam = tao_kho();
    let st = tam.trang_thai();
    {
        let mut b = r.b();
        let d = b.them(dong(&[("list", "chan_cu"), ("address", "192.168.1.12")]));
        b.muc.push(d);
        let d = b.them(dong(&[("chain", "forward"), ("action", "drop"), ("src-address-list", "chan_cu"), ("comment", "chặn cũ")]));
        b.luat.push(d);
        let d = b.them(dong(&[("name", "bóp cũ"), ("target", "192.168.1.11/32"), ("max-limit", "1000000/2000000")]));
        b.hang_doi.push(d);
        b.may_chu[0].insert("address-pool".into(), "static-only".into());
        b.lease[2].insert("block-access".into(), "true".into());
    }
    let (ma, v) = r.cai(&st, json!({})).await;
    assert_eq!(ma, 200, "{v}");
    let tt = thuc_the(&st).await;
    assert!(tt[DIEN_THOAI]["tinh_nang"].as_array().is_some_and(Vec::is_empty) && !tt.contains_key("cho_duyet"), "không có nút điều khiển");
    assert_eq!(tt["de_rot_mang"]["trang_thai"]["gia_tri"], "5 chỗ");
    let v = lam(&st, "de_rot_mang", "xem", json!({})).await;
    let muc = v["muc"].as_array().expect("mảng");
    let ma: Vec<&str> = muc.iter().filter_map(|m| m["ma"].as_str()).collect();
    assert_eq!(ma, ["arp_reply_only", "chi_cap_may_da_khai", "tu_choi_dia_chi", "chan_theo_ip", "bop_toc_do_theo_ip"]);
    assert!(muc[0]["lenh"] == "/interface/bridge/set [find name=\"lan\"] arp=enabled" && muc[3]["chu"].as_str().is_some_and(|c| c.contains("«tivi»")), "{v}");

    for (m, hd) in [("de_rot_mang", "sua_arp"), (DIEN_THOAI, "chan"), ("cho_duyet", "bat")] {
        assert_ne!(qt(&st, "POST", &duong(m), than(hd, json!({"phut": 0}))).await.1["ok"], true, "{m} {hd}");
    }
    assert!(r.b().ghi.is_empty() && r.b().ai.iter().all(|(ai, l)| ai == "xem" && l.ends_with("/print")));
}

#[tokio::test]
async fn bat_cho_duyet_khong_lam_may_nao_dang_co_mat_mang() {
    let r = Router::tao().await;
    let tam = tao_kho();
    let khach = khoa_khach(&tam);
    let st = tam.trang_thai();
    assert_eq!(r.cai(&st, json!({"tai_khoan_dieu_khien": "dieu-khien", "mat_khau_dieu_khien": "sai"})).await.0, 400);
    assert_eq!(r.cai(&st, json!({"tai_khoan_dieu_khien": "dieu-khien"})).await.0, 400);
    let (ma, v) = r.cai(&st, DK()).await;
    assert_eq!(ma, 200, "{v}");
    assert!(!tam.doc("modules.json").contains(MK_GHI));

    for (m, hd, ts) in [("cho_duyet", "bat", json!({})), ("cho_duyet", "tat", json!({})), ("de_rot_mang", "sua_arp", json!({})), (DIEN_THOAI, "cho_phep", json!({})),
        (DIEN_THOAI, "chan", json!({"phut": 5})), (DIEN_THOAI, "gioi_han_toc_do", json!({"tai_xuong": 1, "tai_len": 1})),
        (DIEN_THOAI, "dat_ten", json!({"ten": "x"})), (DIEN_THOAI, "xoa_khoi_router", json!({}))] {
        assert_eq!(goi(&st, "POST", &duong(m), None, than(hd, ts.clone())).await.0, 401, "{m} {hd}");
        assert_eq!(goi(&st, "POST", &duong(m), Some(&khach), than(hd, ts)).await.0, 403, "{m} {hd}");
    }
    assert!(r.da_ghi().is_empty());

    let v = lam(&st, "cho_duyet", "bat", json!({})).await;
    assert!(!v.to_string().contains("IPv6"), "địa chỉ nội bộ không ra được Internet: {v}");
    let ghi = r.da_ghi();
    let vt = |p: &dyn Fn(&Vec<String>) -> bool| ghi.iter().position(p).expect("có lệnh");
    let bat = vt(&|c| c[0] == "/ip/dhcp-server/set");
    assert_eq!(bat, ghi.len() - 1, "đặt danh sách chờ cho cả máy chủ là bước cuối cùng: {ghi:?}");
    assert_eq!(ghi.iter().filter(|c| c.contains(&"=address-lists=w2a-quen".to_string())).count(), 3);
    {
        let b = r.b();
        assert!([DIEN_THOAI, TIVI, DNS].iter().all(|m| b.ra_mang(m)), "máy đang có không mất mạng");
        assert_eq!(b.luat[1]["comment"], "w2a: cho duyet", "đứng trước luật cho qua, sau luật động");
        assert_eq!(b.canh.len(), 1);
        assert!(b.lease.iter().all(|l| l["address"].starts_with("192.168.1.")), "ai cũng giữ địa chỉ");
        assert!(!ghi.concat().iter().any(|t| t.contains("static-only") || t.contains("reply-only") || t.contains("block-access")), "{ghi:?}");
    }
    assert_eq!(thuc_the(&st).await["cho_duyet"]["trang_thai"]["gia_tri"], "Đang bật");

    // Máy lạ vào: có địa chỉ, chưa ra Internet; duyệt xong ra được ngay.
    r.b().may("AA:00:00:00:00:09", "192.168.1.90", "may-la", true);
    assert!(!r.b().ra_mang(LA));
    // Bấm «Bật» lần nữa, hay router từng tự mở: không được duyệt hộ máy lạ đang chờ.
    lam(&st, "cho_duyet", "bat", json!({})).await;
    r.b().luat[1].insert("disabled".into(), "true".into());
    assert!(r.b().ra_mang(LA), "router tạm mở");
    lam(&st, "cho_duyet", "bat", json!({})).await;
    assert!(!r.b().ra_mang(LA) && r.b().ra_mang(TIVI));
    // Đặt tên, giới hạn tốc độ không vô tình duyệt máy lạ.
    lam(&st, LA, "gioi_han_toc_do", json!({"tai_xuong": 5, "tai_len": 0.5})).await;
    lam(&st, LA, "dat_ten", json!({"ten": "Khách\n đỏ"})).await;
    assert!(!r.b().ra_mang(LA));
    let tt = thuc_the(&st).await;
    assert_eq!((&tt[LA]["ten"], &tt[LA]["thuoc_tinh"]["quyen_ra_mang"]), (&json!("Khách đỏ"), &json!("cho_duyet")));
    assert_eq!(tt[LA]["thuoc_tinh"]["ghi_chu"], "chờ duyệt, chưa ra Internet · tải xuống 5 Mbit/s, tải lên 0,5 Mbit/s");
    assert!(tt[TIVI]["thuoc_tinh"]["ghi_chu"].is_null() && tt["cho_duyet"]["nhom"] == "cho_duyet");
    assert_eq!(tt[LA]["thuoc_tinh"]["gioi_han_mbit"], json!({"tai_len": 0.5, "tai_xuong": 5.0}));
    lam(&st, LA, "cho_phep", json!({})).await;
    assert!(r.b().ra_mang(LA));

    lam(&st, "cho_duyet", "tat", json!({})).await;
    let b = r.b();
    assert!(b.may_chu[0]["address-lists"].is_empty() && b.canh.is_empty() && b.luat.len() == 2, "gỡ sạch thứ mình đặt, luật của nhà còn nguyên");
}

#[tokio::test]
async fn chan_theo_may_co_han_va_khong_chan_nham_may_chu() {
    let r = Router::tao().await;
    let tam = tao_kho();
    let st = tam.trang_thai();
    assert_eq!(r.cai(&st, DK()).await.0, 200);
    for ip in ["192.168.1.11", "192.168.1.11", "192.168.1.12"] {
        let mut b = r.b();
        let d = b.them(dong(&[("src-address", ip)]));
        b.ket_noi.push(d);
    }

    // Chặn không hạn: theo MAC, không để lại mục theo IP.
    lam(&st, DIEN_THOAI, "chan", json!({"phut": 0})).await;
    {
        let b = r.b();
        assert!(!b.ra_mang(DIEN_THOAI) && b.ra_mang(TIVI) && b.muc.is_empty());
        assert_eq!(b.ket_noi.len(), 1, "cắt kết nối đang mở của đúng máy đó");
        assert_eq!(b.lease[0]["dynamic"], "false");
    }
    assert_eq!(thuc_the(&st).await[DIEN_THOAI]["thuoc_tinh"]["quyen_ra_mang"], "chan");
    lam(&st, DIEN_THOAI, "cho_phep", json!({})).await;
    assert!(r.b().ra_mang(DIEN_THOAI));

    // Chặn có hạn: router tự gỡ; bấm lại thì thay hạn chứ không báo trùng.
    lam(&st, TIVI, "chan", json!({"phut": 30})).await;
    lam(&st, TIVI, "chan", json!({"phut": 45})).await;
    {
        let b = r.b();
        assert_eq!((b.muc.len(), b.muc[0]["timeout"].as_str(), b.muc[0]["address"].as_str()), (1, "2700s", "192.168.1.12"));
        assert!(!b.ra_mang(TIVI));
    }
    lam(&st, TIVI, "cho_phep", json!({})).await;
    assert!(r.b().ra_mang(TIVI) && r.b().muc.is_empty());

    // Máy chủ DNS của cả nhà và máy đang chạy web2api.
    r.b().may("AA:00:00:00:00:0A", "192.168.1.2", "may-chu", false);
    r.da_ghi();
    for m in [DNS, "aa000000000a"] {
        for (hd, ts) in [("chan", json!({"phut": 0})), ("xoa_khoi_router", json!({}))] {
            let (_, v) = qt(&st, "POST", &duong(m), than(hd, ts)).await;
            assert!(v["ok"] != true && v.to_string().contains("chặn là"), "{m} {hd}: {v}");
        }
    }
    assert!(r.da_ghi().is_empty(), "từ chối trước khi ghi bất cứ gì");
    let (_, v) = qt(&st, "POST", &duong("aa00000000ee"), than("chan", json!({"phut": 0}))).await;
    assert_ne!(v["ok"], true, "{v}");

    r.b().ipv6 = "2001:db8::1/64";
    // Xoá khi cổng đang bật: máy còn giữ địa chỉ cũ thì vẫn bị chặn tới hết hạn thuê, vào lại là máy lạ.
    assert!(lam(&st, "cho_duyet", "bat", json!({})).await.to_string().contains("IPv6"));
    lam(&st, TIVI, "xoa_khoi_router", json!({})).await;
    let b = r.b();
    assert!(!b.lease.iter().any(|l| l["host-name"] == "tivi"));
    assert_eq!((b.muc[0]["list"].as_str(), b.muc[0]["timeout"].as_str()), ("w2a-chan", "450s"));
    drop(b);
    // Vào lại nhận đúng địa chỉ cũ: vẫn là máy chờ duyệt. Tắt chờ duyệt thì địa chỉ đó phải được thả, máy bị chặn thật thì không.
    r.b().may("AA:00:00:00:00:02", "192.168.1.12", "tivi", true);
    lam(&st, DIEN_THOAI, "chan", json!({"phut": 30})).await;
    assert_eq!(thuc_the(&st).await[TIVI]["thuoc_tinh"]["quyen_ra_mang"], "cho_duyet");
    lam(&st, "cho_duyet", "tat", json!({})).await;
    assert!(r.b().ra_mang(TIVI) && !r.b().ra_mang(DIEN_THOAI));
    lam(&st, "de_rot_mang", "sua_arp", json!({})).await;
    assert_eq!(r.b().cau[0]["arp"], "enabled");
}

#[tokio::test]
async fn router_khong_goi_duoc_web2api_thi_chua_bat_va_chua_doi_gi() {
    let r = Router::tao().await;
    let tam = tao_kho();
    let st = tam.trang_thai();
    assert_eq!(r.cai(&st, DK()).await.0, 200);
    r.b().canh_tra = "down";
    let (_, v) = qt(&st, "POST", &duong("cho_duyet"), than("bat", json!({}))).await;
    assert!(v["ok"] != true && v.to_string().contains("không gọi được web2api"), "{v}");
    let b = r.b();
    assert!(b.canh.is_empty() && b.luat.len() == 2 && b.lease.iter().all(|l| !l.contains_key("address-lists")) && !b.may_chu[0].contains_key("address-lists"));
}
