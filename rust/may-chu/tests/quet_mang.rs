#![forbid(unsafe_code)]
//! Vòng quét máy trong mạng với router giả và kênh nhắn tin giả.

mod chung_module;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use chung_module::{Tam, qt};
use may_chu::AppState;
use may_chu::quan_tri::gui_ra::{BoxFuture, KenhDich, KenhRaProvider};
use may_chu::quan_tri::so_thiet_bi::quet::mot_chu_ky;
use may_chu::quan_tri::thiet_bi::NguonThucThe;
use serde_json::{Value, json};

/// Router giả: danh sách máy, `None` là đang hỏng. `duyet` là máy quản trị duyệt đúng lúc router đang trả lời.
struct Router {
    may: Mutex<Option<Vec<Value>>>,
    duyet: Mutex<Option<(AppState, String)>>,
}

impl NguonThucThe for Router {
    fn id(&self) -> &str {
        "router-gia"
    }

    fn tien_to(&self) -> &str {
        "router_gia"
    }

    fn thuc_the(&self) -> BoxFuture<'_, Result<Vec<Value>, String>> {
        Box::pin(async move {
            let viec = self.duyet.lock().expect("khoá").take();
            if let Some((st, mac)) = viec {
                assert_eq!(qt(&st, "PATCH", &format!("/api/so-thiet-bi/{mac}"), json!({"trang_thai": "quen", "ten": "Máy bé"})).await.0, 200);
            }
            self.may.lock().expect("khoá").clone().ok_or_else(|| "router không trả lời".into())
        })
    }

    fn trang_thai(&self, _: Vec<String>) -> BoxFuture<'_, Result<BTreeMap<String, Value>, String>> {
        Box::pin(async { Ok(BTreeMap::new()) })
    }

    fn thuc_hien(&self, _: String, viec: String, _: serde_json::Map<String, Value>) -> BoxFuture<'_, Result<Value, String>> {
        panic!("vòng quét chỉ được đọc, không được ra lệnh «{viec}»");
    }
}

#[derive(Default)]
struct Kenh {
    tin: Mutex<Vec<String>>,
    hong: Mutex<bool>,
}

impl KenhRaProvider for Kenh {
    fn id(&self) -> &str {
        "kenh-gia"
    }

    fn kenh_ra(&self) -> Result<Vec<KenhDich>, String> {
        Ok(vec![KenhDich { kenh_id: "nha".into(), ten: Some("Nhà".into()) }])
    }

    fn gui_tin(&self, _: KenhDich, noi_dung: Value) -> BoxFuture<'_, Result<Value, String>> {
        self.tin.lock().expect("khoá").push(noi_dung["van_ban"].as_str().unwrap_or("").into());
        let ok = !*self.hong.lock().expect("khoá");
        Box::pin(async move { Ok(json!({"ok": ok})) })
    }
}

impl Kenh {
    fn rut(&self) -> Vec<String> {
        std::mem::take(&mut *self.tin.lock().expect("khoá"))
    }
}

fn may(mac: &str, ten: &str) -> Value {
    json!({"id": format!("router_gia.{mac}"), "thuoc_tinh": {"mac": mac, "ip": "192.0.2.9", "ten_may_tu_khai": ten}})
}

fn dung(tam: &Tam) -> (AppState, Arc<Router>, Arc<Kenh>) {
    let st = tam.trang_thai();
    let r = Arc::new(Router { may: Mutex::new(Some(Vec::new())), duyet: Mutex::default() });
    let k = Arc::new(Kenh::default());
    st.quan_tri.thiet_bi.dang_ky_nguon(r.clone());
    st.quan_tri.gui_ra.dang_ky(k.clone());
    (st, r, k)
}

async fn chot_va_bat_bao(st: &AppState, kieu: &str) {
    assert_eq!(qt(st, "POST", "/api/so-thiet-bi/chot", json!({})).await.0, 200);
    let cfg = json!({"bat": true, "bao_mac_ngau_nhien": kieu, "dich": [{"module": "kenh-gia", "kenh_id": "nha"}]});
    assert_eq!(qt(st, "PUT", "/api/so-thiet-bi/bao", cfg).await.0, 200);
}

async fn so(st: &AppState) -> Value {
    let ds = qt(st, "GET", "/api/so-thiet-bi", json!({})).await.1;
    ds.as_array().expect("danh sách").iter().map(|m| (m["mac"].as_str().unwrap_or("").to_string(), m.clone())).collect::<serde_json::Map<_, _>>().into()
}

fn dat(r: &Router, ds: Vec<Value>) {
    *r.may.lock().expect("khoá") = Some(ds);
}

const TIVI: &str = "08:00:00:00:00:01";
const DIEN_THOAI: &str = "0a:00:00:00:00:02";
const DIEN_THOAI_MOI: &str = "0e:00:00:00:00:03";
const LA: &str = "08:00:00:00:00:04";

#[tokio::test]
async fn nap_so_lan_dau_im_lang_roi_bao_moi_may_la_dung_mot_lan() {
    let tam = Tam::tao(&[]);
    let (st, r, k) = dung(&tam);
    // Lần đầu có cả chục máy: chỉ nạp sổ, không nhắn, không tạm dừng.
    let nhieu: Vec<Value> = (0x10..0x20).map(|i| may(&format!("08:00:00:00:00:{i:02x}"), "x")).collect();
    dat(&r, [nhieu.clone(), vec![may(TIVI, "Tivi"), may(DIEN_THOAI, "iPhone-be"), may("ff:ff:ff:ff:ff:ff", "sai")]].concat());
    mot_chu_ky(&st).await;
    let s = so(&st).await;
    assert_eq!((s.as_object().map(|m| m.len()), &s[TIVI]["trang_thai"], &s[DIEN_THOAI]["ngau_nhien"]), (Some(18), &json!("la"), &json!(true)));
    chot_va_bat_bao(&st, "gop").await;
    mot_chu_ky(&st).await;
    assert!(k.rut().is_empty());

    dat(&r, vec![may(TIVI, "Tivi"), may(LA, "bi-an\u{202e}\n"), may(DIEN_THOAI_MOI, "iPhone-be")]);
    mot_chu_ky(&st).await;
    let tin = k.rut();
    assert_eq!(tin.len(), 2, "{tin:?}");
    assert!(tin[0].contains(LA) && tin[0].contains("bi-an (tự khai) ·") && !tin[0].contains("đổi MAC"), "{tin:?}");
    assert!(tin[1].contains("MAC ngẫu nhiên") && tin[1].contains("trùng tên với máy quen «iPhone-be»"), "{tin:?}");
    assert_eq!(so(&st).await[DIEN_THOAI_MOI]["trang_thai"], "la", "trùng tên không làm máy thành quen");
    mot_chu_ky(&st).await;
    assert!(k.rut().is_empty(), "không nhắn lại");
    let nk = tam.doc("nhat_ky.jsonl") + &std::fs::read_dir(tam.duong("")).into_iter().flatten().flatten()
        .filter(|e| e.file_name().to_string_lossy().contains("nhat_ky")).filter_map(|e| std::fs::read_to_string(e.path()).ok()).collect::<String>();
    assert!(!nk.contains(LA) && !nk.contains("bi-an") && !nk.contains("192.0.2.9"), "nhật ký phải che MAC, không tên, không IP");
}

#[tokio::test]
async fn viec_quan_tri_duyet_trong_luc_quet_khong_bi_ghi_de() {
    let tam = Tam::tao(&[]);
    let (st, r, k) = dung(&tam);
    dat(&r, vec![may(TIVI, "Tivi")]);
    mot_chu_ky(&st).await;
    chot_va_bat_bao(&st, "co").await;
    dat(&r, vec![may(TIVI, "Tivi"), may(LA, "")]);
    mot_chu_ky(&st).await;
    assert_eq!(k.rut().len(), 1);
    *r.duyet.lock().expect("khoá") = Some((st.clone(), LA.into()));
    mot_chu_ky(&st).await;
    let m = &so(&st).await[LA];
    assert_eq!((&m["trang_thai"], &m["ten"]), (&json!("quen"), &json!("Máy bé")));
}

#[tokio::test]
async fn bao_may_moi_dong_loat_chi_nhan_mot_tin_roi_tam_dung() {
    let tam = Tam::tao(&[]);
    let (st, r, k) = dung(&tam);
    dat(&r, vec![may(TIVI, "Tivi")]);
    mot_chu_ky(&st).await;
    chot_va_bat_bao(&st, "co").await;
    dat(&r, (0x30..0x44).map(|i| may(&format!("08:00:00:00:00:{i:02x}"), "")).collect());
    mot_chu_ky(&st).await;
    let tin = k.rut();
    assert!(tin.len() == 1 && tin[0].contains("20 máy mới") && tin[0].contains("và 10 máy khác"), "{tin:?}");
    assert!(!tin[0].contains("08:00:00:00:00:30"), "tin cảnh báo che MAC");
    mot_chu_ky(&st).await;
    assert!(k.rut().is_empty());
    assert_eq!(qt(&st, "POST", "/api/so-thiet-bi/tiep-tuc", json!({})).await.0, 200);
    mot_chu_ky(&st).await;
    assert_eq!(k.rut().len(), 1, "cho báo tiếp thì gộp các máy đang chờ vào một tin");
}

#[tokio::test]
async fn router_hong_hay_kenh_hong_deu_khong_sinh_tin_rac() {
    let tam = Tam::tao(&[]);
    let (st, r, k) = dung(&tam);
    dat(&r, vec![may(TIVI, "Tivi")]);
    mot_chu_ky(&st).await;
    chot_va_bat_bao(&st, "khong").await;
    *r.may.lock().expect("khoá") = None;
    mot_chu_ky(&st).await;
    let tt = qt(&st, "GET", "/api/so-thiet-bi/trang-thai", json!({})).await.1;
    assert_eq!(tt["trang_thai_nguon"]["router_gia"]["trang_thai"], "loi");
    // Máy cũ quay lại không phải máy mới; máy MAC ngẫu nhiên thì quản trị đã chọn không báo.
    dat(&r, vec![may(TIVI, "Tivi"), may(DIEN_THOAI, "")]);
    mot_chu_ky(&st).await;
    assert!(k.rut().is_empty());

    *k.hong.lock().expect("khoá") = true;
    dat(&r, vec![may(LA, "")]);
    for _ in 0..8 {
        mot_chu_ky(&st).await;
    }
    assert_eq!(k.rut().len(), 5, "kênh hỏng thì thử năm lần rồi thôi");
    let tt = qt(&st, "GET", "/api/so-thiet-bi/trang-thai", json!({})).await.1;
    assert_eq!(tt["bao_loi"], true);

    // Sổ hỏng thì giữ nguyên để cứu, không ghi đè.
    std::fs::write(tam.duong("so_thiet_bi.json"), "{hỏng").expect("ghi");
    mot_chu_ky(&st).await;
    assert_eq!(tam.doc("so_thiet_bi.json"), "{hỏng");
}
