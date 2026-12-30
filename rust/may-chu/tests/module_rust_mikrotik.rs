#![forbid(unsafe_code)]
//! mikrotik-routeros chạy bằng Rust với một router GIẢ trên 127.0.0.1: TLS thật, chứng chỉ tự ký dựng lúc chạy, giao thức câu–từ
//! viết riêng ở đây chứ không gọi mã của module.

mod chung_module;
#[path = "chung_module/tls_gia.rs"]
mod tls_gia;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chung_module::{Tam, goi, khoa_khach, qt};
use may_chu::kho_web::bam_sha256;
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio_rustls::TlsAcceptor;

const MAT_KHAU: &str = " mat-khau-gia ";
const ID: &str = "mikrotik-routeros";
const CAI: &str = "/api/modules/mikrotik-routeros/cai";
const TIN: &str = "/api/modules/mikrotik-routeros/tin-chung-chi";

#[derive(Clone)]
struct Router {
    cong: u16,
    /// Câu đầu của mỗi lệnh router nhận được sau khi đã bắt tay.
    nhan: Arc<Mutex<Vec<Vec<String>>>>,
    tls: Arc<Mutex<TlsAcceptor>>,
    van_tay: Arc<Mutex<String>>,
    cert_dau: Arc<Vec<u8>>,
    /// Không trả lời lệnh WireGuard rồi đóng kết nối.
    dut: Arc<AtomicBool>,
    /// Thêm hai máy vắng vào bảng cấp địa chỉ.
    may_vang: Arc<AtomicBool>,
}

fn tu(s: &str) -> Vec<u8> {
    let n = s.len();
    let mut b = if n < 0x80 { vec![n as u8] } else { vec![0x80 | (n >> 8) as u8, n as u8] };
    b.extend(s.as_bytes());
    b
}

fn cau(ds: &[&str]) -> Vec<u8> {
    ds.iter().flat_map(|s| tu(s)).chain([0]).collect()
}

async fn nhan_cau(s: &mut (impl AsyncRead + Unpin)) -> Option<Vec<String>> {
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

async fn phuc_vu(mut s: impl AsyncRead + AsyncWrite + Unpin, r: Router) {
    let van_tay = r.van_tay.lock().expect("khoá").clone();
    while let Some(c) = nhan_cau(&mut s).await {
        // Router đổi chứng chỉ thì khởi động lại dịch vụ api-ssl, phiên cũ bị ngắt.
        if *r.van_tay.lock().expect("khoá") != van_tay {
            return;
        }
        r.nhan.lock().expect("khoá").push(c.clone());
        let xong = cau(&["!done"]);
        let tra: Vec<Vec<u8>> = match c[0].as_str() {
            "/login" if c.contains(&format!("=password={MAT_KHAU}")) => vec![xong],
            "/login" => vec![cau(&["!trap", "=message=invalid user name or password (6)"]), xong],
            "/interface/print" => vec![
                cau(&["!re", "=.id=*1", "=name=ether1-WAN", "=running=true", "=disabled=false", "=rx-byte=1000000", "=tx-byte=5"]),
                cau(&["!re", "=name=ether2", "=running=false", "=disabled=true", "=rx-byte=0", "=tx-byte=0"]),
                xong,
            ],
            "/ip/kid-control/device/print" => vec![cau(&["!trap", "=category=0", "=message=no such command prefix"]), xong],
            "/system/resource/print" => vec![
                cau(&["!re", "=uptime=1d2h", "=cpu-load=7", "=free-memory=250", "=total-memory=1000"]), xong,
            ],
            "/system/health/print" => vec![
                cau(&["!re", "=name=voltage", "=value=24.1", "=type=V"]), cau(&["!re", "=name=cpu-temperature", "=value=41.5", "=type=C"]), xong,
            ],
            "/interface/wireguard/peers/print" if r.dut.load(Ordering::SeqCst) => return,
            "/interface/wireguard/peers/print" => vec![cau(&["!empty"]), xong],
            "/ip/dhcp-server/lease/print" if r.may_vang.load(Ordering::SeqCst) => vec![
                cau(&["!re", "=mac-address=02:00:00:00:00:11", "=status=bound", "=last-seen=3h"]),
                cau(&["!re", "=mac-address=02:00:00:00:00:12", "=status=waiting", "=last-seen=never"]),
                xong,
            ],
            "/ip/dhcp-server/lease/print" => vec![
                cau(&["!re", "=mac-address=AA:00:00:00:00:01", "=address=192.168.1.9", "=host-name=may\u{7}-1", "=comment=Máy <b>chị</b>",
                    "=status=bound", "=last-seen=3s", "=private-key=khong-duoc-lot"]),
                cau(&["!re", "=mac-address=AA:00:00:00:00:02", "=address=192.168.1.10", "=host-name=cu", "=status=waiting", "=last-seen=3d"]),
                cau(&["!re", "=mac-address=AA:00:00:00:00:03", "=address=192.168.1.11", "=host-name=rat-cu", "=status=waiting", "=last-seen=5w"]),
                xong,
            ],
            "/interface/bridge/host/print" => vec![
                cau(&["!re", "=mac-address=AA:00:00:00:00:01", "=on-interface=ether3", "=local=false"]),
                cau(&["!re", "=mac-address=AA:00:00:00:00:FF", "=on-interface=bridge", "=local=true"]),
                xong,
            ],
            // Lệnh đọc router này không có (bản cũ, thiếu gói): từ chối rồi vẫn dùng tiếp phiên.
            l if l.ends_with("/print") => vec![cau(&["!trap", "=message=no such command"]), xong],
            _ => vec![cau(&["!fatal", "la"])],
        };
        // Cắt vụn để chắc bên nhận biết gom.
        for k in tra.concat().chunks(37) {
            if s.write_all(k).await.is_err() {
                return;
            }
        }
        let _ = s.flush().await;
    }
}

async fn router_gia(ma_hoa: bool) -> Router {
    let nghe = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("mở cổng");
    let (tls, cert) = tls_gia::nhan_tls();
    let r = Router {
        cong: nghe.local_addr().expect("cổng").port(),
        nhan: Arc::default(),
        tls: Arc::new(Mutex::new(tls)),
        van_tay: Arc::new(Mutex::new(bam_sha256(&cert))),
        dut: Arc::default(),
        may_vang: Arc::default(),
        cert_dau: Arc::new(cert),
    };
    let g = r.clone();
    tokio::spawn(async move {
        while let Ok((s, _)) = nghe.accept().await {
            let (g, tls) = (g.clone(), g.tls.lock().expect("khoá").clone());
            tokio::spawn(async move {
                if !ma_hoa {
                    phuc_vu(s, g).await;
                } else if let Ok(s) = tls.accept(s).await {
                    phuc_vu(s, g).await;
                }
            });
        }
    });
    r
}

impl Router {
    fn doi_chung_chi(&self) -> String {
        let (tls, cert) = tls_gia::nhan_tls();
        *self.tls.lock().expect("khoá") = tls;
        let vt = bam_sha256(&cert);
        self.van_tay.lock().expect("khoá").clone_from(&vt);
        vt
    }

    fn da_nhan(&self) -> Vec<Vec<String>> {
        std::mem::take(&mut self.nhan.lock().expect("khoá"))
    }

    fn cau_hinh(&self, them: Value) -> Value {
        let mut c = json!({"dia_chi": format!("127.0.0.1:{}", self.cong), "tai_khoan": "xem", "mat_khau": MAT_KHAU});
        for (k, v) in them.as_object().expect("đối tượng") {
            c[k] = v.clone();
        }
        c
    }
}

async fn bang(st: &may_chu::AppState) -> std::collections::BTreeMap<String, Value> {
    let (ma, v) = qt(st, "GET", "/api/thiet-bi", Value::Null).await;
    assert_eq!(ma, 200, "{v}");
    let ds = v["thiet_bi"].as_array().or_else(|| v["thuc_the"].as_array()).unwrap_or_else(|| panic!("{v}")).clone();
    ds.into_iter().map(|e| (e["id"].as_str().expect("id").trim_start_matches("mikrotikrouteros.").to_string(), e)).collect()
}

#[tokio::test]
async fn cai_ghi_nho_chung_chi_doc_du_bang_va_chi_gui_lenh_doc() {
    let r = router_gia(true).await;
    let tam = Tam::tao(&[ID]);
    let st = tam.trang_thai();
    let (ma, v) = qt(&st, "POST", CAI, json!({"cau_hinh": r.cau_hinh(json!({"mat_khau": "sai-zzzz"}))})).await;
    assert!(ma == 400 && v["loi"].as_str().is_some_and(|l| l.contains("từ chối đăng nhập") && !l.contains("zzzz")), "{v}");
    for sai in ["8.8.8.8", "router.lan", "169.254.169.254"] {
        assert_eq!(qt(&st, "POST", CAI, json!({"cau_hinh": r.cau_hinh(json!({"dia_chi": sai}))})).await.0, 400, "{sai}");
    }
    let (ma, v) = qt(&st, "POST", CAI, json!({"cau_hinh": r.cau_hinh(json!({}))})).await;
    assert_eq!(ma, 200, "{v}");
    let bi_mat = tam.doc("bi_mat/mikrotik-routeros.json");
    assert!(bi_mat.contains(r.van_tay.lock().expect("khoá").as_str()), "ghi nhớ vân tay ngay lượt đầu");
    assert!(!tam.doc("modules.json").contains("mat-khau-gia"));

    r.da_nhan();
    let b = bang(&st).await;
    let gt = |id: &str| b.get(id).unwrap_or_else(|| panic!("thiếu {id}: {:?}", b.keys()))["trang_thai"]["gia_tri"].clone();
    assert_eq!((gt("cong_ether1_wan_trang_thai"), gt("cong_ether2_trang_thai")), (json!("len"), json!("tat")));
    assert_eq!((gt("router_cpu_phan_tram"), gt("router_ram_phan_tram"), gt("router_nhiet_do_c")), (json!(7), json!(75.0), json!(41.5)));
    assert_eq!((gt("aa0000000001"), gt("aa0000000002"), gt("router_thoi_gian_chay_giay")), (json!("len"), json!("xuong"), json!(93_600)));
    assert_eq!(b["aa0000000001"]["ten"], "Máy <b>chị</b>", "ghi chú trên router thắng tên máy tự khai, chữ giữ nguyên");
    assert_eq!(b["aa0000000001"]["thuoc_tinh"]["ten_may_tu_khai"], "may-1");
    assert_eq!(b["aa0000000001"]["thuoc_tinh"]["cong"], "ether3");
    assert!(!b.contains_key("aa0000000003") && !b.contains_key("aa00000000ff"), "vắng quá 14 ngày; MAC của chính router");
    assert!(!format!("{b:?}").contains("khong-duoc-lot"), "trường router tự gửi thêm bị bỏ");
    assert!(b.values().all(|e| e["tinh_nang"].as_array().is_some_and(Vec::is_empty)));

    let nhan = r.da_nhan();
    assert_eq!(nhan.iter().filter(|c| c[0] == "/login").count(), 1, "một phiên cho cả lượt, xem danh sách và trạng thái không đọc lại");
    qt(&st, "GET", "/api/modules/mikrotik-routeros/suc-khoe", Value::Null).await;
    assert!(!r.da_nhan().iter().any(|c| c[0] == "/login"), "lượt sau dùng lại phiên cũ");
    assert!(nhan.iter().all(|c| c[0] == "/login" || (c[0].ends_with("/print") && c[1].starts_with("=.proplist=") && c.len() == if c[0] == "/ip/route/print" { 3 } else { 2 })));
    let so = tam.doc("du_lieu/mikrotik-routeros/thay_lan_cuoi.json");
    assert!(so.contains("aa:00:00:00:00:01"), "{so}");

    // Khởi động lại: đọc từ đĩa, vẫn nối được bằng vân tay đã ghi nhớ.
    let st2 = tam.trang_thai();
    may_chu::module_rust::nap_tu_dia(&st2);
    assert!(bang(&st2).await.contains_key("router_cpu_phan_tram"));
}

#[tokio::test]
async fn con_han_thue_nhung_vang_khoi_bridge_thi_khong_dang_noi() {
    let r = router_gia(true).await;
    r.may_vang.store(true, Ordering::SeqCst);
    let tam = Tam::tao(&[ID]);
    let st = tam.trang_thai();
    assert_eq!(qt(&st, "POST", CAI, json!({"cau_hinh": r.cau_hinh(json!({}))})).await.0, 200);
    let b = bang(&st).await;
    assert_eq!(b["020000000011"]["trang_thai"]["gia_tri"], "xuong");
    let so: Value = serde_json::from_str(&tam.doc("du_lieu/mikrotik-routeros/thay_lan_cuoi.json")).expect("sổ");
    let thay = so["02:00:00:00:00:11"].as_i64().expect("lần cuối thấy");
    let nay = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).expect("giờ").as_secs() as i64;
    assert!((10_800..10_860).contains(&(nay - thay)));
}

#[tokio::test]
async fn may_khai_truoc_chua_tung_noi_thi_khong_co_lan_cuoi_thay() {
    let r = router_gia(true).await;
    r.may_vang.store(true, Ordering::SeqCst);
    let tam = Tam::tao(&[ID]);
    let st = tam.trang_thai();
    assert_eq!(qt(&st, "POST", CAI, json!({"cau_hinh": r.cau_hinh(json!({}))})).await.0, 200);
    let b = bang(&st).await;
    let may = &b["020000000012"];
    assert_eq!(may["trang_thai"]["gia_tri"], "xuong");
    assert_eq!(may["thuoc_tinh"].get("lan_cuoi_thay"), Some(&Value::Null));
    assert!(!tam.doc("du_lieu/mikrotik-routeros/thay_lan_cuoi.json").contains("02:00:00:00:00:12"));
}

#[tokio::test]
async fn chung_chi_doi_thi_khong_gui_mat_khau_va_chi_quan_tri_tin_lai_duoc() {
    let r = router_gia(true).await;
    let tam = Tam::tao(&[ID]);
    let khach = khoa_khach(&tam);
    let st = tam.trang_thai();
    let ch = json!({"cau_hinh": r.cau_hinh(json!({}))});
    assert_eq!(qt(&st, "POST", CAI, ch.clone()).await.0, 200);
    // Chép chứng chỉ công khai của router mà không có khoá riêng: vân tay khớp nhưng chữ ký bắt tay sai.
    *r.tls.lock().expect("khoá") = tls_gia::nhan_tls_chep(&r.cert_dau);
    r.da_nhan();
    let (ma, v) = qt(&st, "POST", CAI, ch.clone()).await;
    assert!(ma == 400 && v["tin_chung_chi"].is_null() && r.da_nhan().is_empty(), "{v}");

    let moi = r.doi_chung_chi();

    // Đọc nền không tự tin chứng chỉ mới.
    let (_, v) = qt(&st, "GET", "/api/modules/mikrotik-routeros/suc-khoe", Value::Null).await;
    assert!(v.to_string().contains("đã đổi"), "{v}");
    let (ma, v) = qt(&st, "POST", CAI, ch.clone()).await;
    assert_eq!(ma, 400);
    assert!(r.da_nhan().is_empty(), "không byte ứng dụng nào tới router lạ");
    let tin = v["tin_chung_chi"].clone();
    assert_eq!(tin["ma_hien_thi"], format!("{}…{}", &moi[..8], &moi[56..]));
    assert!(!v.to_string().contains(&moi), "vân tay đầy đủ không ra giao diện");

    let than = |ve: &Value| json!({"cau_hinh": r.cau_hinh(json!({})), "ve": ve, "ma_hien_thi": tin["ma_hien_thi"]});
    assert_eq!(goi(&st, "POST", TIN, None, than(&tin["ve"])).await.0, 401);
    assert_eq!(goi(&st, "POST", TIN, Some(&khach), than(&tin["ve"])).await.0, 403);
    assert_eq!(qt(&st, "POST", TIN, than(&json!("ve-bia"))).await.0, 400);
    assert!(r.da_nhan().is_empty());

    // Chứng chỉ đổi tiếp sau khi đã hiện mã: bấm tin vẫn không gửi mật khẩu, và phải xem mã mới.
    r.doi_chung_chi();
    let (ma, v) = qt(&st, "POST", TIN, than(&tin["ve"])).await;
    assert!(ma == 400 && v["tin_chung_chi"]["ma_hien_thi"] != tin["ma_hien_thi"] && r.da_nhan().is_empty(), "{v}");
    let tin2 = v["tin_chung_chi"].clone();
    let than2 = json!({"cau_hinh": {}, "ve": tin2["ve"], "ma_hien_thi": tin2["ma_hien_thi"]});
    let (ma, v) = qt(&st, "POST", TIN, than2.clone()).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(qt(&st, "POST", TIN, than2).await.0, 400, "vé dùng một lần");
    let (_, v) = qt(&st, "GET", "/api/modules/mikrotik-routeros/suc-khoe", Value::Null).await;
    assert!(v.to_string().contains("\"ok\":true"), "{v}");
}

#[tokio::test]
async fn khong_ma_hoa_phai_bat_ro_va_dut_giua_chung_giu_phan_da_doc() {
    let r = router_gia(false).await;
    let tam = Tam::tao(&[ID]);
    let st = tam.trang_thai();
    // Cổng không mã hoá mà cấu hình đòi mã hoá: không có `/login` nào đi ra.
    let (ma, v) = tokio::time::timeout(Duration::from_secs(20), qt(&st, "POST", CAI, json!({"cau_hinh": r.cau_hinh(json!({}))}))).await.expect("không treo");
    assert_eq!(ma, 400, "{v}");
    assert!(!format!("{:?}", r.da_nhan()).contains("mat-khau"));
    assert_eq!(qt(&st, "POST", CAI, json!({"cau_hinh": r.cau_hinh(json!({"cho_phep_khong_ma_hoa": "có lẽ"}))})).await.0, 400);
    let (ma, v) = qt(&st, "POST", CAI, json!({"cau_hinh": r.cau_hinh(json!({"cho_phep_khong_ma_hoa": "true"}))})).await;
    assert_eq!(ma, 200, "{v}");
    r.dut.store(true, Ordering::SeqCst);
    let b = bang(&st).await;
    assert_eq!(b["router_cpu_phan_tram"]["trang_thai"]["gia_tri"], 7);
    let (_, v) = qt(&st, "GET", "/api/modules/mikrotik-routeros/suc-khoe", Value::Null).await;
    let s = v.to_string();
    assert!(s.contains("Mất kết nối với router giữa chừng"), "{s}");
}

#[tokio::test]
async fn dut_sau_lease_va_host_van_nhan_ra_may_moi_dang_noi() {
    let r = router_gia(true).await;
    r.dut.store(true, Ordering::SeqCst);
    let tam = Tam::tao(&[ID]);
    let st = tam.trang_thai();
    assert_eq!(qt(&st, "POST", CAI, json!({"cau_hinh": r.cau_hinh(json!({}))})).await.0, 200);
    let b = bang(&st).await;
    assert!(r.da_nhan().iter().any(|c| c[0] == "/interface/wireguard/peers/print"));
    let tt = &b["aa0000000001"]["trang_thai"];
    assert_eq!(tt["hop_le"], true);
    assert_eq!(tt["gia_tri"], "len");
    assert!(tam.doc("du_lieu/mikrotik-routeros/thay_lan_cuoi.json").contains("aa:00:00:00:00:01"));
}
