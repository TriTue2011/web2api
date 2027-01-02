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
    wg: Vec<Dong>,
    peer: Vec<Dong>,
    danh_dau: Vec<Dong>,
    nat: Vec<Dong>,
    tuyen: Vec<Dong>,
    /// Giao diện WireGuard có máy chủ trả lời.
    vpn_song: Vec<&'static str>,
    so: u32,
    /// Lệnh ghi đã nhận, theo thứ tự.
    ghi: Vec<Vec<String>>,
    /// Từ chối một lần lệnh ghi khớp đường và mã dòng.
    tu_choi: Option<(String, String)>,
    /// Đã ghi nhưng ngắt kết nối trước khi trả lời.
    dut_sau_ghi: Option<(String, String)>,
    /// (tài khoản, lệnh) đã nhận.
    ai: Vec<(String, String)>,
    canh_tra: &'static str,
    /// Bộ canh cũ đổi trạng thái khi thêm bộ canh DNS mới.
    doi_canh: Option<(String, &'static str)>,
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

fn chay_canh_dns(nat: &mut [Dong], canh: &mut Dong, trang_thai: &str) {
    canh.insert("status".into(), trang_thai.into());
    let (lenh, tat) = match trang_thai {
        "up" => ("up-script", "false"),
        "down" => ("down-script", "true"),
        _ => return,
    };
    let script = &canh[lenh];
    let (_, sau) = script.split_once("find comment=\"").expect("tìm luật theo nhãn");
    let (nhan, _) = sau.split_once('"').expect("nhãn luật DNS");
    for h in nat.iter_mut().filter(|h| h.get("comment").is_some_and(|s| s == nhan)) {
        h.insert("disabled".into(), tat.into());
    }
}

fn xu_ly(b: &mut Bang, c: &[String]) -> Result<Vec<Dong>, String> {
    let ts: Dong = c[1..].iter().filter_map(|t| t.strip_prefix('=')?.split_once('=')).map(|(k, v)| {
        // Router nhận yes/no nhưng trả lại true/false.
        (k.into(), match (k, v) { ("disabled", "yes") => "true", ("disabled", "no") => "false", _ => v }.into())
    }).collect();
    let loc: Vec<(&str, &str)> = c[1..].iter().filter_map(|t| t.strip_prefix('?')?.split_once('=')).collect();
    let (duong, viec) = c[0].rsplit_once('/').expect("đường lệnh");
    let id = ts.get(".id").cloned().unwrap_or_default();
    let canh_tra = b.canh_tra;
    let noi: Vec<String> = b.wg.iter().filter(|g| g["disabled"] != "true" && b.vpn_song.contains(&g["name"].as_str())).map(|g| g["name"].clone()).collect();
    let bang = match duong {
        "/ip/dhcp-server/lease" => &mut b.lease,
        "/ip/dhcp-server" => &mut b.may_chu,
        "/ip/firewall/filter" => &mut b.luat,
        "/ip/firewall/address-list" => &mut b.muc,
        "/ip/firewall/connection" => &mut b.ket_noi,
        "/interface/bridge" => &mut b.cau,
        "/tool/netwatch" => &mut b.canh,
        "/queue/simple" => &mut b.hang_doi,
        "/interface/wireguard" => &mut b.wg,
        "/interface/wireguard/peers" => &mut b.peer,
        "/ip/firewall/mangle" => &mut b.danh_dau,
        "/ip/firewall/nat" => &mut b.nat,
        "/ip/route" => &mut b.tuyen,
        "/ip/dhcp-server/network" => return Ok(vec![dong(&[("address", "192.168.1.0/24"), ("gateway", "192.168.1.1"), ("dns-server", "192.168.1.5,1.1.1.1")])]),
        "/user/active" => return Ok(vec![dong(&[("name", "dieu-khien"), ("address", "192.168.1.2")])]),
        "/system/resource" => return Ok(vec![dong(&[("uptime", "1h"), ("cpu-load", "3")])]),
        "/ipv6/address" => return Ok(["::1/128", "fe80::1/64", b.ipv6].iter().map(|a| dong(&[("address", a)])).collect()),
        _ => return Ok(Vec::new()),
    };
    if viec == "print" {
        let mut ds: Vec<Dong> = bang.iter().filter(|d| loc.iter().all(|(k, v)| d.get(*k).is_some_and(|x| x == v))).cloned().collect();
        if duong == "/tool/netwatch" {
            for d in &mut ds {
                d.entry("status".into()).or_insert_with(|| canh_tra.into());
            }
        }
        if duong == "/interface/wireguard/peers" {
            ds.iter_mut().filter(|d| noi.contains(&d["interface"])).for_each(|d| drop(d.insert("last-handshake".into(), "1s".into())));
        }
        return Ok(ds);
    }
    b.ghi.push(c.to_vec());
    if b.tu_choi.as_ref().is_some_and(|(lenh, ma)| lenh == &c[0] && ma == &id) {
        b.tu_choi = None;
        return Err("failure: write refused".into());
    }
    let bang = match duong {
        "/ip/dhcp-server/lease" => &mut b.lease,
        "/ip/dhcp-server" => &mut b.may_chu,
        "/ip/firewall/filter" => &mut b.luat,
        "/ip/firewall/address-list" => &mut b.muc,
        "/ip/firewall/connection" => &mut b.ket_noi,
        "/interface/bridge" => &mut b.cau,
        "/interface/wireguard" => &mut b.wg,
        "/interface/wireguard/peers" => &mut b.peer,
        "/ip/firewall/mangle" => &mut b.danh_dau,
        "/ip/firewall/nat" => &mut b.nat,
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
                "/ip/firewall/nat" => &mut b.nat,
                _ => {
                    if d.get("up-script").is_some_and(|s| s.contains("/ip/firewall/nat/find")) {
                        chay_canh_dns(&mut b.nat, &mut d, canh_tra);
                    }
                    // Bộ canh cũ còn đó thì có thể đổi trạng thái ngay sau khi thêm bộ mới.
                    if let Some((ma, trang_thai)) = b.doi_canh.clone()
                        && let Some(cu) = b.canh.iter_mut().find(|h| h[".id"] == ma)
                    {
                        chay_canh_dns(&mut b.nat, cu, trang_thai);
                    }
                    &mut b.canh
                }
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
                Ok(_) if b.dut_sau_ghi.as_ref().is_some_and(|(lenh, ma)| lenh == &c[0] && c.contains(&format!("=.id={ma}"))) => {
                    b.dut_sau_ghi = None;
                    return;
                }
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

    /// Hai đường VPN ra ngoài và một giao diện chờ máy khác gọi vào. `hk` đang chạy và dẫn cả nhà.
    fn co_vpn(&self) {
        let mut b = self.b();
        for (ten, chu, bang, tat) in [("hk", "Hong Kong", "hk", "false"), ("sg", "Singapore", "bang-sg", "true")] {
            let d = b.them(dong(&[("name", ten), ("disabled", tat)]));
            b.wg.push(d);
            let d = b.them(dong(&[("interface", ten), ("comment", chu), ("endpoint-address", "vpn.example"), ("public-key", ten), ("rx", "10"), ("tx", "10")]));
            b.peer.push(d);
            b.tuyen.push(dong(&[("dst-address", "0.0.0.0/0"), ("gateway", ten), ("routing-table", bang)]));
            let d = b.them(dong(&[("action", "mark-routing"), ("new-routing-mark", bang), ("disabled", tat)]));
            b.danh_dau.push(d);
            let d = b.them(dong(&[("out-interface", ten), ("disabled", tat)]));
            b.nat.push(d);
        }
        let d = b.them(dong(&[("name", "goi-vao"), ("disabled", "false")]));
        b.wg.push(d);
        let d = b.them(dong(&[("interface", "goi-vao"), ("endpoint-address", ""), ("public-key", "x")]));
        b.peer.push(d);
        b.tuyen.push(dong(&[("dst-address", "0.0.0.0/0"), ("gateway", "pppoe-out1"), ("routing-table", "main"), ("active", "true")]));
        b.vpn_song = vec!["hk"];
    }

    /// (giao diện đang bật, đang dẫn máy)
    fn vpn(&self, ten: &str) -> (bool, bool) {
        let b = self.b();
        let i = b.wg.iter().position(|g| g["name"] == ten).expect("có giao diện");
        (b.wg[i]["disabled"] != "true" && b.nat[i]["disabled"] != "true", b.danh_dau[i]["disabled"] != "true")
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
        (DIEN_THOAI, "dat_ten", json!({"ten": "x"})), (DIEN_THOAI, "xoa_khoi_router", json!({})), (DIEN_THOAI, "xep_nhom", json!({"nhom": "Khách"})),
        ("nhom_khach", "dat_toc_do", json!({"tai_xuong": 1, "tai_len": 1})), ("nhom_nho", "dat_gio", json!({"gio": 1})),
        ("don_may_vang", "dat_ngay", json!({"ngay": 1})), ("don_may_cho", "dat_gio", json!({"gio": 1})), ("ep_dns", "bat", json!({}))] {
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

#[tokio::test]
async fn nang_cap_chua_co_so_luat_vpn_thi_giu_duong_dang_chay() {
    let r = Router::tao().await;
    r.co_vpn();
    r.b().vpn_song = vec!["hk", "sg"];
    let tam = tao_kho();
    let st = tam.trang_thai();
    assert_eq!(r.cai(&st, DK()).await.0, 200);
    thuc_the(&st).await;
    r.da_ghi();
    let (_, v) = qt(&st, "POST", &duong("vpn_sg"), than("bat", json!({}))).await;
    assert!(v["ok"] != true && v.to_string().contains("bật đúng luật"), "{v}");
    assert_eq!((r.vpn("hk"), r.vpn("sg")), ((true, true), (false, false)));
    let (wg, dd) = { let b = r.b(); (b.wg[1][".id"].clone(), b.danh_dau[1][".id"].clone()) };
    let ghi = r.da_ghi();
    assert!(ghi.iter().any(|c| c[0] == "/interface/wireguard/set" && c.contains(&format!("=.id={wg}")) && c.contains(&"=disabled=no".to_string())));
    assert!(!ghi.iter().any(|c| c[0] == "/ip/firewall/mangle/set" && c.contains(&format!("=.id={dd}")) && c.contains(&"=disabled=no".to_string())));
    // Quản trị chọn đúng luật một lần thì chuyển được như thường.
    r.b().danh_dau[1].insert("disabled".into(), "false".into());
    lam(&st, "vpn_sg", "bat", json!({})).await;
    assert_eq!((r.vpn("hk").1, r.vpn("sg")), (false, (true, true)));
}

#[tokio::test]
async fn dut_khi_tat_duong_cu_van_khoi_phuc_luat_va_giao_dien() {
    let r = Router::tao().await;
    r.co_vpn();
    let tam = tao_kho();
    let st = tam.trang_thai();
    assert_eq!(r.cai(&st, DK()).await.0, 200);
    thuc_the(&st).await;
    {
        let mut b = r.b();
        let id = b.wg[0][".id"].clone();
        b.dut_sau_ghi = Some(("/interface/wireguard/set".into(), id));
    }
    let (_, v) = qt(&st, "POST", &duong("vpn_sg"), than("bat", json!({}))).await;
    assert_ne!(v["ok"], true);
    assert!(r.b().dut_sau_ghi.is_none());
    assert_eq!(r.vpn("hk"), (true, true));
    assert_eq!(r.vpn("sg"), (false, false));
}

#[tokio::test]
async fn dns_cu_song_lai_khong_the_bao_thay_dns_moi() {
    let r = Router::tao().await;
    let tam = tao_kho();
    let st = tam.trang_thai();
    assert_eq!(r.cai(&st, DK()).await.0, 200);
    r.b().canh_tra = "up";
    lam(&st, "ep_dns", "bat", json!({})).await;
    let (ma, luat) = {
        let mut b = r.b();
        let ma = b.canh.iter().find(|h| h.contains_key("up-script") && h["up-script"].contains("/ip/firewall/nat/find")).expect("bộ canh DNS").get(".id").unwrap().clone();
        let mut cu = b.canh.iter().find(|h| h[".id"] == ma).unwrap().clone();
        chay_canh_dns(&mut b.nat, &mut cu, "down");
        let luat = b.nat.iter().filter(|h| h.get("dst-port").is_some_and(|p| p == "53")).map(|h| h[".id"].clone()).collect::<Vec<_>>();
        assert!(!luat.is_empty());
        *b.canh.iter_mut().find(|h| h[".id"] == ma).unwrap() = cu;
        b.canh_tra = "down";
        b.doi_canh = Some((ma.clone(), "up"));
        (ma, luat)
    };
    assert_ne!(qt(&st, "POST", &duong("ep_dns"), than("bat", json!({}))).await.1["ok"], true);
    let b = r.b();
    assert!(b.canh.iter().any(|h| h[".id"] == ma && h["status"] == "up"));
    let sau: Vec<_> = b.nat.iter().filter(|h| h.get("dst-port").is_some_and(|p| p == "53")).collect();
    assert_eq!(sau.len(), luat.len());
    assert!(sau.iter().all(|h| luat.contains(&h[".id"]) && h["disabled"] == "false"));
}

#[tokio::test]
async fn thu_dns_that_bai_khong_bat_lai_luat_cu_da_tu_tat() {
    let r = Router::tao().await;
    let tam = tao_kho();
    let st = tam.trang_thai();
    assert_eq!(r.cai(&st, DK()).await.0, 200);
    r.b().canh_tra = "up";
    lam(&st, "ep_dns", "bat", json!({})).await;
    let (ma, luat) = {
        let mut b = r.b();
        let ma = b.canh.iter().find(|h| h.get("up-script").is_some_and(|s| s.contains("/ip/firewall/nat/find"))).expect("bộ canh DNS")[".id"].clone();
        let luat = b.nat.iter().filter(|h| h.get("dst-port").is_some_and(|p| p == "53")).map(|h| h[".id"].clone()).collect::<Vec<_>>();
        assert!(!luat.is_empty());
        b.canh_tra = "down";
        b.doi_canh = Some((ma.clone(), "down"));
        (ma, luat)
    };
    assert_ne!(qt(&st, "POST", &duong("ep_dns"), than("bat", json!({}))).await.1["ok"], true);
    let b = r.b();
    assert!(b.canh.iter().any(|h| h[".id"] == ma && h["status"] == "down"));
    let sau: Vec<_> = b.nat.iter().filter(|h| h.get("dst-port").is_some_and(|p| p == "53")).collect();
    assert_eq!(sau.len(), luat.len());
    assert!(sau.iter().all(|h| luat.contains(&h[".id"]) && h["disabled"] == "true"));
}

#[tokio::test]
async fn hoi_dns_thanh_cong_nhung_ghi_luat_moi_hong_thi_giu_nguyen_bo_cu() {
    let r = Router::tao().await;
    let tam = tao_kho();
    let st = tam.trang_thai();
    assert_eq!(r.cai(&st, DK()).await.0, 200);
    lam(&st, "ep_dns", "bat", json!({})).await;
    let (nat, canh) = {
        let mut b = r.b();
        let mut cu = b.canh[0].clone();
        chay_canh_dns(&mut b.nat, &mut cu, "down");
        b.canh[0] = cu;
        assert!(!b.nat.is_empty() && b.nat.iter().all(|h| h["disabled"] == "true"));
        b.tu_choi = Some(("/ip/firewall/nat/add".into(), String::new()));
        (b.nat.clone(), b.canh.clone())
    };
    let (_, v) = qt(&st, "POST", &duong("ep_dns"), than("bat", json!({}))).await;
    assert_ne!(v["ok"], true);
    let mut b = r.b();
    assert!(b.tu_choi.is_none());
    assert_eq!(b.nat, nat);
    assert_eq!(b.canh, canh);
    // Máy DNS sống lại thì bộ canh cũ vẫn tự bật được đủ luật.
    let mut cu = b.canh[0].clone();
    chay_canh_dns(&mut b.nat, &mut cu, "up");
    assert!(b.nat.iter().all(|h| h["disabled"] == "false"));
}

/// Bộ canh cũ và mới nhận ra luật qua cùng một nhãn, nên không được chạy song song.
#[tokio::test]
async fn doi_ep_dns_thi_bo_canh_cu_khong_tat_duoc_luat_moi_va_hoi_thu_khong_tat_luat_cu() {
    let r = Router::tao().await;
    let tam = tao_kho();
    let st = tam.trang_thai();
    assert_eq!(r.cai(&st, DK()).await.0, 200);
    r.b().canh_tra = "up";
    lam(&st, "ep_dns", "bat", json!({})).await;
    let nat = r.b().nat.clone();
    assert!(!nat.is_empty() && nat.iter().all(|h| h["disabled"] == "false"));
    // Hỏi thử không được: luật cũ vẫn bật.
    r.b().canh_tra = "down";
    assert_ne!(qt(&st, "POST", &duong("ep_dns"), than("bat", json!({}))).await.1["ok"], true);
    assert_eq!(r.b().nat, nat);
    // Máy DNS cũ chết đúng lúc đổi: luật mới vẫn phải bật.
    {
        let mut b = r.b();
        b.canh_tra = "up";
        b.doi_canh = Some((b.canh[0][".id"].clone(), "down"));
        b.ghi.clear();
    }
    lam(&st, "ep_dns", "bat", json!({})).await;
    let b = r.b();
    assert_eq!((b.nat.len(), b.canh.len()), (nat.len(), 1));
    assert!(b.nat.iter().all(|h| h["disabled"] == "false" && nat.iter().all(|c| c[".id"] != h[".id"])));
    // Bộ canh mới xoá kết nối DNS đang mở, nên luật cũ phải mất trước lúc đó.
    let vt = |duong: &str| b.ghi.iter().rposition(|c| c[0] == duong).expect("có lệnh");
    assert!(vt("/ip/firewall/nat/remove") < vt("/tool/netwatch/add"));
}

#[tokio::test]
async fn khong_xoa_duoc_luat_dns_cu_thi_giu_bo_canh_cu() {
    let r = Router::tao().await;
    let tam = tao_kho();
    let st = tam.trang_thai();
    assert_eq!(r.cai(&st, DK()).await.0, 200);
    r.b().canh_tra = "up";
    lam(&st, "ep_dns", "bat", json!({})).await;
    let (ma, luat) = {
        let mut b = r.b();
        let ma = b.canh.iter().find(|h| h.get("up-script").is_some_and(|s| s.contains("/ip/firewall/nat/find"))).expect("bộ canh DNS")[".id"].clone();
        let luat = b.nat.iter().find(|h| h.get("action").is_some_and(|s| s == "dst-nat") && h.get("dst-port").is_some_and(|p| p == "53")).expect("luật chuyển DNS")[".id"].clone();
        b.tu_choi = Some(("/ip/firewall/nat/remove".into(), luat.clone()));
        (ma, luat)
    };
    assert_ne!(qt(&st, "POST", &duong("ep_dns"), than("bat", json!({}))).await.1["ok"], true);
    let b = r.b();
    assert!(b.tu_choi.is_none());
    assert!(b.nat.iter().any(|h| h[".id"] == luat));
    assert!(b.canh.iter().any(|h| h[".id"] == ma));
}

#[tokio::test]
async fn nhom_may_theo_toc_do_chung_va_giu_quyen_ra_mang() {
    let r = Router::tao().await;
    let tam = tao_kho();
    let st = tam.trang_thai();
    assert_eq!(r.cai(&st, DK()).await.0, 200);
    let rieng = |m: &str| {
        let b = r.b();
        let l = b.lease.iter().find(|l| l["mac-address"].replace(':', "").eq_ignore_ascii_case(m)).expect("có máy");
        (l.get("address-lists").cloned().unwrap_or_default(), l.get("rate-limit").cloned().unwrap_or_default())
    };
    r.b().lease[1].insert("address-lists".into(), "cua-nha".into());

    lam(&st, TIVI, "xep_nhom", json!({"nhom": "Khách"})).await;
    assert_eq!(rieng(TIVI), ("cua-nha,w2a-quen,w2a-n-khach".into(), "5000k/20000k".into()), "danh sách của nhà còn nguyên");
    lam(&st, DIEN_THOAI, "xep_nhom", json!({"nhom": "Khách"})).await;
    let v = lam(&st, "nhom_khach", "dat_toc_do", json!({"tai_xuong": 8, "tai_len": 0})).await;
    assert!(v.to_string().contains("2 máy"), "{v}");
    assert!(rieng(TIVI).1 == "0/8000k" && rieng(DIEN_THOAI).1 == "0/8000k" && rieng(DNS).1.is_empty(), "máy trong nhóm theo ngay");
    let tt = thuc_the(&st).await;
    assert_eq!(tt[TIVI]["thuoc_tinh"]["ghi_chu"], "Khách · tải xuống 8 Mbit/s, tải lên không giới hạn");
    assert_eq!(tt["nhom_khach"]["trang_thai"]["gia_tri"], "2 máy · tải xuống 8 Mbit/s, tải lên không giới hạn");
    let co = |m: &str, hd: &str| tt[m]["tinh_nang"].as_array().is_some_and(|a| a.iter().any(|h| h["hanh_dong"] == hd));
    assert!(!co(TIVI, "gioi_han_toc_do") && co(DNS, "gioi_han_toc_do"));
    assert_ne!(qt(&st, "POST", &duong(TIVI), than("gioi_han_toc_do", json!({"tai_xuong": 1, "tai_len": 1}))).await.1["ok"], true);
    assert_ne!(qt(&st, "POST", &duong(TIVI), than("xep_nhom", json!({"nhom": "không có"}))).await.1["ok"], true);

    // Chặn rồi đổi nhóm: vẫn bị chặn. Cho phép lại: còn nguyên nhóm.
    lam(&st, TIVI, "chan", json!({"phut": 0})).await;
    lam(&st, TIVI, "xep_nhom", json!({"nhom": "Camera"})).await;
    assert!(!r.b().ra_mang(TIVI) && rieng(TIVI) == ("cua-nha,w2a-chan,w2a-n-camera".into(), String::new()));
    lam(&st, TIVI, "cho_phep", json!({})).await;
    assert!(r.b().ra_mang(TIVI) && rieng(TIVI).0 == "cua-nha,w2a-quen,w2a-n-camera");

    // Duyệt máy lạ thẳng vào nhóm Dùng nhờ: có hạn; đổi sang nhóm khác thì hết hạn.
    lam(&st, "cho_duyet", "bat", json!({})).await;
    r.b().may("AA:00:00:00:00:09", "192.168.1.90", "may-la", true);
    lam(&st, "nhom_nho", "dat_gio", json!({"gio": 3})).await;
    lam(&st, "cho_duyet", "bat", json!({})).await;
    // Xếp nhóm không phải là duyệt.
    let v = lam(&st, LA, "xep_nhom", json!({"nhom": "Khách"})).await;
    assert!(v.to_string().contains("vẫn đang chờ duyệt") && !r.b().ra_mang(LA), "{v}");
    lam(&st, LA, "cho_phep", json!({"nhom": "Dùng nhờ"})).await;
    assert!(r.b().ra_mang(LA) && rieng(LA).0.starts_with("w2a-quen,w2a-n-nho,w2a-han-"), "{:?}", rieng(LA));
    assert_eq!(thuc_the(&st).await[LA]["thuoc_tinh"]["ghi_chu"], "Dùng nhờ, còn 3 giờ · tải xuống 5 Mbit/s, tải lên 2 Mbit/s");
    // Hết giờ lúc đang bị chặn, chủ nhà cho phép lại: tính giờ từ lần cho phép mới.
    r.b().lease.last_mut().expect("máy lạ").insert("address-lists".into(), "w2a-chan,w2a-n-nho,w2a-han-1000".into());
    lam(&st, LA, "cho_phep", json!({})).await;
    assert!(rieng(LA).0.starts_with("w2a-quen,w2a-n-nho,w2a-han-") && !rieng(LA).0.ends_with("w2a-han-1000"), "{:?}", rieng(LA));
    lam(&st, LA, "xep_nhom", json!({"nhom": "Người nhà"})).await;
    assert_eq!(rieng(LA), ("w2a-quen,w2a-n-nha".into(), String::new()));
}

#[tokio::test]
async fn tat_cho_duyet_thi_may_co_dau_cho_van_duoc_ra_mang() {
    let r = Router::tao().await;
    let tam = tao_kho();
    let st = tam.trang_thai();
    assert_eq!(r.cai(&st, DK()).await.0, 200);
    lam(&st, "cho_duyet", "bat", json!({})).await;
    {
        let mut b = r.b();
        let mut h = b.lease[0].clone();
        h.insert("mac-address".into(), "AA:00:00:00:00:09".into());
        h.remove("address-lists");
        h.insert("dynamic".into(), "true".into());
        let h = b.them(h);
        b.lease.push(h);
    }
    assert_eq!(r.cai(&st, DK()).await.0, 200);
    thuc_the(&st).await;
    lam(&st, LA, "xep_nhom", json!({"nhom": "Khách"})).await;
    assert!(!r.b().ra_mang(LA));
    lam(&st, "cho_duyet", "tat", json!({})).await;
    assert!(r.b().ra_mang(LA));
    let tt = thuc_the(&st).await;
    assert!(tt[LA]["thuoc_tinh"].to_string().contains("duoc_phep"), "{}", tt[LA]);
    lam(&st, "cho_duyet", "bat", json!({})).await;
    assert!(!r.b().ra_mang(LA), "không xoá dấu chờ riêng");
}

#[tokio::test]
async fn tat_cho_duyet_do_dang_thi_dau_rieng_van_bi_chan() {
    let r = Router::tao().await;
    let tam = tao_kho();
    let st = tam.trang_thai();
    assert_eq!(r.cai(&st, DK()).await.0, 200);
    lam(&st, "cho_duyet", "bat", json!({})).await;
    {
        let mut b = r.b();
        let cho = b.may_chu[0]["address-lists"].clone();
        let luat = b.luat.iter().find(|h| h.get("src-address-list") == Some(&cho)).expect("luật chờ");
        let ma = luat[".id"].clone();
        b.lease[0].insert("address-lists".into(), cho);
        b.lease[1].remove("address-lists");
        b.tu_choi = Some(("/ip/firewall/filter/remove".into(), ma));
    }
    assert_ne!(qt(&st, "POST", &duong("cho_duyet"), than("tat", json!({}))).await.1["ok"], true);
    {
        let b = r.b();
        assert!(b.tu_choi.is_none());
        assert!(!b.ra_mang(DIEN_THOAI));
        assert!(b.ra_mang(TIVI));
    }
    let tt = thuc_the(&st).await;
    assert!(tt[DIEN_THOAI]["thuoc_tinh"].to_string().contains("cho_duyet"), "{}", tt[DIEN_THOAI]);
    assert!(tt[TIVI]["thuoc_tinh"].to_string().contains("duoc_phep"), "{}", tt[TIVI]);
}

#[tokio::test]
async fn bat_lai_luat_chan_phai_dung_truoc_luat_cho_qua() {
    let r = Router::tao().await;
    let tam = tao_kho();
    let st = tam.trang_thai();
    assert_eq!(r.cai(&st, DK()).await.0, 200);
    lam(&st, TIVI, "chan", json!({"phut": 0})).await;
    lam(&st, TIVI, "cho_phep", json!({})).await;
    {
        let mut b = r.b();
        let chan = b.luat.iter_mut().find(|h| h.get("src-address-list").is_some_and(|s| s == "w2a-chan")).expect("luật chặn");
        chan.insert("disabled".into(), "true".into());
        let qua = b.them(dong(&[("chain", "forward"), ("action", "accept")]));
        b.luat.insert(0, qua);
    }
    lam(&st, TIVI, "chan", json!({"phut": 0})).await;
    let b = r.b();
    let dau = b.luat.iter().find(|h| h.get("dynamic").is_none_or(|s| s != "true")).expect("luật đầu");
    assert_eq!(dau["action"], "reject");
    assert_eq!(dau["src-address-list"], "w2a-chan");
    assert!(dau.get("disabled").is_none_or(|s| s != "true"));
    assert_eq!(b.luat.iter().filter(|h| h.get("src-address-list").is_some_and(|s| s == "w2a-chan")).count(), 1);
}

#[tokio::test]
async fn may_khong_co_dau_rieng_chi_theo_may_chu_cua_minh() {
    let r = Router::tao().await;
    let tam = tao_kho();
    let st = tam.trang_thai();
    assert_eq!(r.cai(&st, DK()).await.0, 200);
    lam(&st, "cho_duyet", "bat", json!({})).await;
    {
        let mut b = r.b();
        let s = b.them(dong(&[("name", "phu"), ("interface", "lan-phu"), ("disabled", "false")]));
        b.may_chu.push(s);
        b.lease[0].remove("address-lists");
        b.lease[1].remove("address-lists");
        b.lease[1].insert("server".into(), "phu".into());
    }
    assert_eq!(r.cai(&st, DK()).await.0, 200);
    let tt = thuc_the(&st).await;
    assert!(tt[DIEN_THOAI]["thuoc_tinh"].to_string().contains("cho_duyet"), "{}", tt[DIEN_THOAI]);
    assert!(tt[TIVI]["thuoc_tinh"].to_string().contains("duoc_phep"), "{}", tt[TIVI]);
}

#[tokio::test]
async fn bat_cho_duyet_lai_bo_sung_may_chu_con_thieu() {
    let r = Router::tao().await;
    let tam = tao_kho();
    let st = tam.trang_thai();
    {
        let mut b = r.b();
        let s = b.them(dong(&[("name", "phu"), ("interface", "lan-phu"), ("disabled", "false")]));
        b.tu_choi = Some(("/ip/dhcp-server/set".into(), s[".id"].clone()));
        b.may_chu.push(s);
    }
    assert_eq!(r.cai(&st, DK()).await.0, 200);
    assert_ne!(qt(&st, "POST", &duong("cho_duyet"), than("bat", json!({}))).await.1["ok"], true);
    {
        let mut b = r.b();
        assert!(b.may_chu[0].contains_key("address-lists"));
        assert!(!b.may_chu[1].contains_key("address-lists"));
        let mut h = b.lease[0].clone();
        h.insert("mac-address".into(), "AA:00:00:00:00:09".into());
        h.insert("server".into(), b.may_chu[0]["name"].clone());
        h.insert("dynamic".into(), "true".into());
        h.remove("address-lists");
        let h = b.them(h);
        b.lease.push(h);
    }
    r.da_ghi();
    lam(&st, "cho_duyet", "bat", json!({})).await;
    let ghi = r.da_ghi();
    let b = r.b();
    assert_eq!(b.may_chu[0]["address-lists"], b.may_chu[1]["address-lists"]);
    assert_eq!(ghi.iter().filter(|c| c[0] == "/ip/dhcp-server/set").count(), 1);
    assert!(!b.ra_mang(LA), "không duyệt nhầm máy ở mạng đã bật");
}

#[tokio::test]
async fn vpn_khong_bat_tay_duoc_thi_khong_dua_may_nao_qua() {
    let r = Router::tao().await;
    r.co_vpn();
    let tam = tao_kho();
    let khach = khoa_khach(&tam);
    let st = tam.trang_thai();
    assert_eq!(r.cai(&st, json!({})).await.0, 200);
    let tt = thuc_the(&st).await;
    assert_eq!((&tt["vpn_hk"]["ten"], &tt["vpn_hk"]["trang_thai"]["gia_tri"], &tt["vpn_sg"]["trang_thai"]["gia_tri"]), (&json!("Hong Kong"), &json!("Đang bật"), &json!("Đang tắt")));
    assert_eq!(tt["internet"]["trang_thai"]["gia_tri"], "Có, qua pppoe-out1");
    assert!(tt["vpn_hk"]["tinh_nang"].as_array().is_some_and(Vec::is_empty) && !tt.contains_key("vpn_goi_vao") && !tt.contains_key("vpn_song_song"));

    assert_eq!(r.cai(&st, DK()).await.0, 200);
    thuc_the(&st).await;
    for m in ["vpn_hk", "vpn_song_song", "vpn_tu_ve"] {
        assert_eq!(goi(&st, "POST", &duong(m), None, than("tat", json!({}))).await.0, 401, "{m}");
        assert_eq!(goi(&st, "POST", &duong(m), Some(&khach), than("tat", json!({}))).await.0, 403, "{m}");
    }
    // `sg` chết: trả lại đúng như cũ.
    let (_, v) = qt(&st, "POST", &duong("vpn_sg"), than("bat", json!({}))).await;
    assert!(v["ok"] != true && v.to_string().contains("chưa đưa máy nào"), "{v}");
    assert_eq!((r.vpn("hk"), r.vpn("sg").1), ((true, true), false));

    // Luật dẫn máy của `sg` đang mở sẵn trong lúc giao diện tắt: bật hỏng cũng không được để máy đi vào đường chết.
    r.b().danh_dau[1].insert("disabled".into(), "false".into());
    r.da_ghi();
    qt(&st, "POST", &duong("vpn_sg"), than("bat", json!({}))).await;
    let ghi = r.da_ghi();
    let vi_tri = |duong: &str, dong: &str, dat: &str| ghi.iter().position(|c| c[0] == duong && c.contains(&format!("=.id={dong}")) && c.contains(&format!("=disabled={dat}"))).expect("có lệnh");
    let (wg, dd) = { let b = r.b(); (b.wg[1][".id"].clone(), b.danh_dau[1][".id"].clone()) };
    assert!(vi_tri("/ip/firewall/mangle/set", &dd, "yes") < vi_tri("/interface/wireguard/set", &wg, "no"), "{ghi:?}");
    assert_eq!((r.vpn("hk"), r.vpn("sg").1), ((true, true), false));

    // `sg` sống: mỗi lúc một đường, và đường mới chỉ dẫn máy sau khi đã bắt tay.
    r.b().vpn_song = vec!["hk", "sg"];
    r.da_ghi();
    lam(&st, "vpn_sg", "bat", json!({})).await;
    assert_eq!((r.vpn("hk").1, r.vpn("sg")), (false, (true, true)));
    let ghi = r.da_ghi();
    let vt = |duong: &str, id: &str| ghi.iter().position(|c| c[0] == duong && c.contains(&format!("=.id={id}")) && c.contains(&"=disabled=no".to_string())).expect("có lệnh");
    let (wg, dd) = { let b = r.b(); (b.wg[1][".id"].clone(), b.danh_dau[1][".id"].clone()) };
    assert!(vt("/interface/wireguard/set", &wg) < vt("/ip/firewall/mangle/set", &dd), "{ghi:?}");

    lam(&st, "vpn_song_song", "bat", json!({})).await;
    lam(&st, "vpn_hk", "bat", json!({})).await;
    assert!(r.vpn("hk") == (true, true) && r.vpn("sg") == (true, true));
    lam(&st, "vpn_hk", "tat", json!({})).await;
    assert!(!r.vpn("hk").1 && r.vpn("sg") == (true, true));
}

#[tokio::test]
async fn loi_ghi_khi_chuyen_vpn_van_khoi_phuc_duong_cu() {
    let r = Router::tao().await;
    r.co_vpn();
    let tam = tao_kho();
    let st = tam.trang_thai();
    assert_eq!(r.cai(&st, DK()).await.0, 200);
    thuc_the(&st).await;
    {
        let mut b = r.b();
        let id = b.wg[1][".id"].clone();
        b.tu_choi = Some(("/interface/wireguard/set".into(), id));
    }
    let (_, v) = qt(&st, "POST", &duong("vpn_sg"), than("bat", json!({}))).await;
    assert_ne!(v["ok"], true);
    assert!(r.b().tu_choi.is_none());
    assert_eq!(r.vpn("hk"), (true, true));
    assert_eq!(r.vpn("sg"), (false, false));
}

#[tokio::test]
async fn mo_lai_vpn_chi_bat_luat_tung_dan_may() {
    let r = Router::tao().await;
    r.co_vpn();
    let id = {
        let mut b = r.b();
        let mut h = b.danh_dau[0].clone();
        h.insert("disabled".into(), "true".into());
        h.insert("out-interface".into(), "hk".into());
        let h = b.them(h);
        let id = h[".id"].clone();
        b.danh_dau.push(h);
        id
    };
    let tam = tao_kho();
    let st = tam.trang_thai();
    assert_eq!(r.cai(&st, DK()).await.0, 200);
    thuc_the(&st).await;
    lam(&st, "vpn_hk", "tat", json!({})).await;
    assert!(!r.vpn("hk").1);
    lam(&st, "vpn_hk", "bat", json!({})).await;
    assert_eq!(r.vpn("hk"), (true, true));
    let b = r.b();
    assert_eq!(b.danh_dau.iter().find(|h| h[".id"] == id).expect("luật dự phòng")["disabled"], "true");
    assert!(!b.ghi.iter().any(|c| c[0] == "/ip/firewall/mangle/set" && c.contains(&format!("=.id={id}"))));
}

#[tokio::test]
async fn mo_vpn_khong_bat_peer_du_phong() {
    let r = Router::tao().await;
    r.co_vpn();
    let id = {
        let mut b = r.b();
        let mut p = b.peer.iter().find(|p| p["interface"] == "hk").expect("peer ra").clone();
        p.insert("disabled".into(), "true".into());
        let p = b.them(p);
        let id = p[".id"].clone();
        b.peer.push(p);
        id
    };
    let tam = tao_kho();
    let st = tam.trang_thai();
    assert_eq!(r.cai(&st, DK()).await.0, 200);
    thuc_the(&st).await;
    lam(&st, "vpn_hk", "tat", json!({})).await;
    lam(&st, "vpn_hk", "bat", json!({})).await;
    assert_eq!(r.vpn("hk"), (true, true));
    let b = r.b();
    assert_eq!(b.peer.iter().find(|p| p[".id"] == id).expect("peer dự phòng")["disabled"], "true");
    assert!(!b.ghi.iter().any(|c| c[0] == "/interface/wireguard/peers/set" && c.contains(&format!("=.id={id}"))));
}

#[tokio::test]
async fn ep_dns_chi_bat_khi_router_goi_duoc_may_dns() {
    let r = Router::tao().await;
    let tam = tao_kho();
    let st = tam.trang_thai();
    assert_eq!(r.cai(&st, DK()).await.0, 200);
    assert_eq!(thuc_the(&st).await["ep_dns"]["trang_thai"]["gia_tri"], "Đang tắt");
    {
        // WiFi khách tách riêng, dùng DNS công cộng: có thể không tới được máy DNS của nhà.
        let mut b = r.b();
        let d = b.them(dong(&[("name", "khach"), ("interface", "wifi-khach"), ("disabled", "false")]));
        b.may_chu.push(d);
        b.may("AA:00:00:00:00:20", "192.168.50.20", "may-khach", true);
        b.lease.last_mut().expect("vừa thêm").insert("server".into(), "khach".into());
    }
    r.b().canh_tra = "down";
    assert_ne!(qt(&st, "POST", &duong("ep_dns"), than("bat", json!({}))).await.1["ok"], true);
    assert!(r.b().nat.is_empty() && r.b().canh.is_empty(), "không để lại gì");
    r.b().canh_tra = "up";
    lam(&st, "ep_dns", "bat", json!({})).await;
    lam(&st, "ep_dns", "bat", json!({})).await;
    {
        let mut b = r.b();
        assert_eq!((b.nat.len(), b.canh.len()), (4, 1), "bật hai lần không nhân đôi luật, không đụng WiFi khách");
        let c = b.nat.iter().find(|n| n["chain"] == "dstnat").expect("có luật");
        assert_eq!((c["to-addresses"].as_str(), c["in-interface"].as_str(), c["dst-address-type"].as_str(), c["src-address"].as_str()), ("192.168.1.5", "lan", "!local", "!192.168.1.5"));
        assert!(b.canh[0]["down-script"].contains("disabled=yes") && b.canh[0]["up-script"].contains("disabled=no"));
        assert!(["down-script", "up-script"].iter().all(|s| b.canh[0][*s].ends_with("/ip/firewall/connection/remove [find dst-port=53]")));
        let vt = |duong: &str| b.ghi.iter().rposition(|c| c[0] == duong).expect("có lệnh");
        assert!(vt("/ip/firewall/nat/add") < vt("/tool/netwatch/add"), "luật thêm ở trạng thái tắt, router tự bật");
        assert!(b.ghi.iter().filter(|c| c[0] == "/ip/firewall/nat/add").all(|c| c.contains(&"=disabled=yes".to_string())));
        b.nat.iter_mut().for_each(|n| drop(n.insert("disabled".into(), "true".into())));
    }
    assert_eq!(r.cai(&st, DK()).await.0, 200);
    assert_eq!(thuc_the(&st).await["ep_dns"]["trang_thai"]["gia_tri"], "Tạm bỏ vì máy DNS không trả lời");
    lam(&st, "ep_dns", "tat", json!({})).await;
    assert!(r.b().nat.is_empty() && r.b().canh.is_empty());
}

#[tokio::test]
async fn bat_lai_ep_dns_hong_van_giu_luat_va_bo_canh_cu() {
    let r = Router::tao().await;
    let tam = tao_kho();
    let st = tam.trang_thai();
    assert_eq!(r.cai(&st, DK()).await.0, 200);
    r.b().canh_tra = "up";
    lam(&st, "ep_dns", "bat", json!({})).await;
    let (nat, canh) = {
        let mut b = r.b();
        b.canh_tra = "down";
        for h in &mut b.nat {
            h.insert("disabled".into(), "true".into());
        }
        (b.nat.clone(), b.canh.clone())
    };
    assert!(!nat.is_empty() && !canh.is_empty());
    assert_ne!(qt(&st, "POST", &duong("ep_dns"), than("bat", json!({}))).await.1["ok"], true);
    let b = r.b();
    assert_eq!(b.nat, nat);
    assert_eq!(b.canh, canh);
}
