#![forbid(unsafe_code)]
//! Lõi trợ lý, phần hai: nhắc hẹn không chờ đích treo, hỏi lại khi mơ hồ, đọc tiếp kết quả dài. AI, kênh và nhà đều giả; đường đi là
//! webhook và cổng thiết bị thật của lõi.

mod chung_module;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chung_module::{o_tach, Tam, goi, qt};
use may_chu::AppState;
use may_chu::loi::LoiApi;
use may_chu::nha_cung_cap::{BoxFutureChat, NhaCungCapChat, PhanHoiChat, ThongTinModel};
use may_chu::quan_tri::gui_ra::{KenhDich, KenhRaProvider};
use may_chu::quan_tri::thiet_bi::{BoxFuture, NguonThucThe};
use may_chu::quan_tri::webhook::{CauHinhWebhook, WebhookProvider};
use serde_json::{Map, Value, json};

const CUA: &str = "bi-mat-webhook-thu-nghiem-0123456789";

type Kich = Box<dyn Fn(&str, usize) -> Value + Send + Sync>;

/// AI giả: nhận mọi chữ của cuộc gọi và số tin, trả một khối JSON.
/// Ô thứ ba: khối vừa trả, để lượt tách nhắc dựng lại ô từ đó.
struct Ai(Mutex<Kich>, Mutex<Vec<String>>, Mutex<Value>);

impl Ai {
    fn dat(&self, kich: impl Fn(&str, usize) -> Value + Send + Sync + 'static) {
        *self.0.lock().expect("khoá") = Box::new(kich);
    }
    fn so(&self) -> usize {
        self.1.lock().expect("khoá").len()
    }
    fn cuoi(&self) -> String {
        self.1.lock().expect("khoá").last().cloned().unwrap_or_default()
    }
}

impl NhaCungCapChat for Ai {
    fn id(&self) -> &str {
        "ai-gia"
    }
    fn ten(&self) -> &str {
        "AI giả"
    }
    fn tien_to(&self) -> &str {
        "gia"
    }
    fn cung_cap(&self) -> Vec<String> {
        vec!["chat".into()]
    }
    fn danh_sach_models(&self) -> Vec<ThongTinModel> {
        vec![ThongTinModel { id: "gia/mot".into(), nhan: None, kha_nang: vec!["chat".into()], muc: vec![] }]
    }
    fn trang_thai_suc_khoe(&self) -> Option<Value> {
        None
    }
    fn chat<'a>(&'a self, than: &'a Value, _: bool) -> BoxFutureChat<'a> {
        let tin: Vec<&str> = than["messages"].as_array().into_iter().flatten().filter_map(|m| m["content"].as_str()).collect();
        let tat_ca = tin.join("\n=====\n");
        // Câu xét đi riêng, không lấy mất câu trả lời của kịch bản và không tính vào số cuộc gọi.
        let ra = if tat_ca.starts_with("Máy trong nhà vừa soạn câu trả lời dưới đây.") {
            assert_eq!(tin.len(), 1);
            assert_eq!(than["messages"][0]["role"], "user");
            "ĐỦ".to_string()
        } else if tat_ca.starts_with("Đối chiếu câu trả lời với dữ liệu vừa lấy.") {
            "ĐÚNG".to_string()
        } else if tat_ca.starts_with("Người trong nhà vừa nhắn câu dưới đây. Máy định làm:") {
            assert_eq!(tin.len(), 1);
            assert_eq!(than["messages"][0]["role"], "user");
            "LÀM".to_string()
        } else if tat_ca.starts_with("Câu dưới đây hỏi hoặc nhờ làm việc với đồ") {
            // Không chọn được đồ: đi đường liệt kê theo chữ, không tính vào số lượt chính.
            "{}".to_string()
        } else if tat_ca.starts_with("Phân tích câu của người trong nhà") {
            // Không phải hẹn tra cứu: lượt phân tích đi riêng, không tính vào số lượt chính.
            "{}".to_string()
        } else if tat_ca.starts_with("Chọn nguồn để trả lời câu của người trong nhà.") {
            // Không chọn được nguồn: đi đường liệt kê theo chữ.
            "{}".to_string()
        } else if tat_ca.starts_with("Tách lời nhờ nhắc thành các ô.") {
            assert_eq!(tin.len(), 1);
            let cau = self.cuoi().rsplit("VỪA NHẮN\n").next().unwrap_or("").lines().next().unwrap_or("").to_string();
            let hen = match self.2.lock().expect("khoá")["hen"].clone() {
                Value::Array(a) => a,
                v => vec![v],
            };
            json!({"hen": hen.iter().map(|o| o_tach(o, &cau)).collect::<Vec<_>>()}).to_string()
        } else {
            let ra = (self.0.lock().expect("khoá"))(&tat_ca, tin.len());
            *self.2.lock().expect("khoá") = ra.clone();
            let ra = ra.to_string();
            self.1.lock().expect("khoá").push(tat_ca);
            ra
        };
        Box::pin(async move { Ok::<_, LoiApi>(PhanHoiChat::Json(json!({"choices": [{"message": {"role": "assistant", "content": ra}, "finish_reason": "stop"}]}).to_string().into_bytes())) })
    }
}

/// (mã, tên, khu, loại) của các mục bật tắt được.
const DEN: [(&str, &str, &str, &str); 6] = [
    ("nha.ngu_1", "Đèn phòng ngủ 1", "Tầng 2", "light"),
    ("nha.ngu_2", "Đèn phòng ngủ 2", "Tầng 2", "light"),
    ("nha.bep", "Đèn bếp", "Tầng 1", "light"),
    ("nha.hien", "Đèn hiên", "Tầng 1", "light"),
    ("nha.quat", "Quạt trần", "Tầng 1", "fan"),
    ("nha.tu_dong", "Tự bật đèn hiên khi trời tối", "", "automation"),
];

/// Báo cáo dài hơn hai khúc.
fn bao_cao() -> String {
    (0..900).map(|i| format!("dòng {i:04} ")).collect()
}

/// Nhà giả: ghi lại mọi việc đã làm; máy bơm treo 20 giây; báo cáo trả chữ dài; điều hoà không xuống dưới 20 độ.
#[derive(Default)]
struct Nha(Mutex<Vec<String>>, Mutex<BTreeMap<String, bool>>, Mutex<i64>);

impl Nha {
    fn da_lam(&self) -> Vec<String> {
        self.0.lock().expect("khoá").clone()
    }
}

impl NguonThucThe for Nha {
    fn id(&self) -> &str {
        "nha-gia"
    }
    fn tien_to(&self) -> &str {
        "nha"
    }
    fn thuc_the(&self) -> BoxFuture<'_, Result<Vec<Value>, String>> {
        let hd = |ma: &str, mo_ta: &str| json!({"hanh_dong": ma, "mo_ta": mo_ta});
        let mut ds: Vec<Value> = DEN.iter().map(|(id, ten, khu, loai)| json!({"id": id, "ten": ten, "khu": khu, "loai": loai, "rui_ro_mac_dinh": "ghi", "tinh_nang": [hd("bat", "Bật"), hd("tat", "Tắt")]})).collect();
        ds.push(json!({"id": "nha.may_bom", "ten": "Máy bơm giếng", "loai": "switch", "rui_ro_mac_dinh": "ghi", "tinh_nang": [hd("bom", "Bơm nước")]}));
        ds.push(json!({"id": "nha.bao_cao", "ten": "Báo cáo tuần", "loai": "cong_cu", "rui_ro_mac_dinh": "doc", "tinh_nang": [hd("doc", "Đọc")]}));
        ds.push(json!({"id": "nha.may_suoi", "ten": "Máy sưởi phòng khách", "loai": "switch", "rui_ro_mac_dinh": "ghi", "tinh_nang": [hd("bat", "Bật"), hd("tat", "Tắt")]}));
        ds.push(json!({"id": "nha.dieu_hoa", "ten": "Điều hoà trung tâm", "loai": "climate", "rui_ro_mac_dinh": "ghi", "tinh_nang": [
            {"hanh_dong": "dat_nhiet_do", "mo_ta": "Đặt nhiệt độ", "tham_so": {"type": "object", "properties": {"muc": {"type": "integer", "minimum": 16, "maximum": 30}}, "required": ["muc"]},
             "sau_khi_lam": {"nhiet_do_dat": {"tham_so": "muc", "sai": 0.5, "ten": "nhiệt độ"}}}
        ]}));
        Box::pin(async move { Ok(ds) })
    }
    fn trang_thai(&self, _: Vec<String>) -> BoxFuture<'_, Result<BTreeMap<String, Value>, String>> {
        let bat = self.1.lock().expect("khoá").clone();
        let mut ds: BTreeMap<String, Value> = DEN.iter().map(|d| (d.0.to_string(), json!({"gia_tri": if bat.get(d.0) == Some(&true) { "on" } else { "off" }, "hop_le": true}))).collect();
        ds.insert("nha.dieu_hoa".into(), json!({"gia_tri": "cool", "nhiet_do_dat": *self.2.lock().expect("khoá"), "hop_le": true}));
        // Máy sưởi: làm xong thì không đọc lại được trạng thái nữa.
        if !self.0.lock().expect("khoá").iter().any(|v| v.starts_with("nha.may_suoi/")) {
            ds.insert("nha.may_suoi".into(), json!({"gia_tri": "off", "hop_le": true}));
        }
        Box::pin(async move { Ok(ds) })
    }
    fn thuc_hien(&self, id: String, viec: String, ts: Map<String, Value>) -> BoxFuture<'_, Result<Value, String>> {
        self.0.lock().expect("khoá").push(format!("{id}/{viec}"));
        self.1.lock().expect("khoá").insert(id, viec == "bat");
        if let Some(muc) = ts.get("muc").and_then(Value::as_i64) {
            *self.2.lock().expect("khoá") = muc.max(20);
        }
        Box::pin(async move {
            if viec == "bom" {
                tokio::time::sleep(Duration::from_secs(20)).await;
            }
            Ok(if viec == "doc" { json!({"ok": true, "chu": bao_cao()}) } else { json!({"ok": true}) })
        })
    }
}

#[derive(Default)]
struct Kenh(Mutex<Vec<(String, String)>>);

impl KenhRaProvider for Kenh {
    fn id(&self) -> &str {
        "kenh-gia"
    }
    fn kenh_ra(&self) -> Result<Vec<KenhDich>, String> {
        Ok(["chu", "me"].iter().map(|k| serde_json::from_value(json!({"kenh_id": k})).expect("kênh")).collect())
    }
    fn gui_tin(&self, k: KenhDich, nd: Value) -> BoxFuture<'_, Result<Value, String>> {
        self.0.lock().expect("khoá").push((k.kenh_id, nd["van_ban"].as_str().unwrap_or("").to_string()));
        Box::pin(async { Ok(json!({"ok": true})) })
    }
}

struct Vao;

impl WebhookProvider for Vao {
    fn id(&self) -> &str {
        "kenh-gia"
    }
    fn cau_hinh(&self) -> CauHinhWebhook {
        CauHinhWebhook { bi_mat: Some("webhook_secret".into()), chu_ky: None, thuat_toan: "hmac-sha256".into(), tran_byte: None }
    }
    fn xu_ly(&self, p: Value) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move { Ok(json!({"ok": true, "tin_vao": [p]})) })
    }
}

struct Canh {
    tam: Tam,
    st: AppState,
    ai: Arc<Ai>,
    nha: Arc<Nha>,
    kenh: Arc<Kenh>,
}

impl Canh {
    /// `chu` là quản trị, `me` là người dùng.
    async fn dung(cau_hinh: Value, kich: impl Fn(&str, usize) -> Value + Send + Sync + 'static) -> Self {
        let tam = Tam::tao(&["tro-ly"]);
        let nguoi: Vec<Value> = [("chu", "quan_tri"), ("me", "nguoi_dung")].iter().map(|(id, vai)| json!({"module": "kenh-gia", "nguoi_id": id, "vai": vai})).collect();
        tam.ghi("kenh_vao.json", &json!({"nguoi": nguoi}));
        tam.ghi("bi_mat/kenh-gia.json", &json!({"webhook_secret": CUA}));
        let st = tam.trang_thai();
        let (ma, v) = qt(&st, "POST", "/api/modules/tro-ly/cai", json!({"cau_hinh": cau_hinh})).await;
        assert_eq!(ma, 200, "{v}");
        let ai = Arc::new(Ai(Mutex::new(Box::new(kich)), Mutex::default(), Mutex::default()));
        st.nha_cung_cap.dang_ky(ai.clone());
        let c = Self { ai, nha: Arc::default(), kenh: Arc::default(), tam, st };
        c.st.quan_tri.thiet_bi.dang_ky_nguon(c.nha.clone());
        c.st.quan_tri.gui_ra.dang_ky(c.kenh.clone());
        c.st.quan_tri.webhook.dang_ky(Arc::new(Vao));
        for id in DEN.iter().map(|d| d.0).chain(["nha.may_bom", "nha.bao_cao", "nha.dieu_hoa", "nha.may_suoi"]) {
            assert_eq!(qt(&c.st, "POST", &format!("/api/thiet-bi/{id}/xac-nhan"), json!({})).await.0, 200, "{id}");
        }
        c
    }

    async fn nhan(&self, nguoi: &str, cau: &str) -> String {
        static DEM: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let so = DEM.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let truoc = self.kenh.0.lock().expect("khoá").len();
        let tin = json!({"id_tin": format!("tin-{so}"), "nguoi_gui": nguoi, "noi_gui": nguoi, "van_ban": cau, "la_nhom": false});
        let (ma, v) = goi(&self.st, "POST", &format!("/api/webhook/kenh-gia/{CUA}"), None, tin).await;
        assert_eq!(ma, 200, "{v}");
        for _ in 0..1000 {
            let tra = self.kenh.0.lock().expect("khoá").get(truoc).cloned();
            if let Some((toi, chu)) = tra {
                assert_eq!(toi, nguoi, "trả lời đúng người hỏi");
                return chu;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("không có câu trả lời cho «{cau}»");
    }

    fn kho(&self) -> rusqlite::Connection {
        rusqlite::Connection::open(self.tam.duong("du_lieu/tro-ly/tro_ly.sqlite")).expect("kho")
    }

    fn dem(&self, bang: &str) -> i64 {
        self.kho().query_row(&format!("SELECT COUNT(*) FROM {bang}"), [], |r| r.get(0)).expect("đếm")
    }

    /// Dời giờ hẹn của các nhắc hợp điều kiện về vừa tới, chỉ còn mốc đúng giờ.
    fn toi_gio(&self, dieu_kien: &str) {
        self.kho().execute(&format!("UPDATE hen SET gio = 0, truoc = '0', luc_toi = CAST(strftime('%s','now') AS INTEGER) - 5 WHERE {dieu_kien}"), []).expect("dời giờ");
    }

    /// Chờ nhà làm đủ `so` việc, tối đa 6 giây.
    async fn cho_lam(&self, so: usize) {
        for _ in 0..600 {
            if self.nha.da_lam().len() >= so {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("quá lâu: {:?}", self.nha.da_lam());
    }
}

/// Mã AI đang thấy của mục tên đúng `ten`.
fn ma(thay: &str, ten: &str) -> String {
    thay.lines()
        .find_map(|d| d.split_once(" | ").filter(|(m, s)| m.starts_with('t') && s.split(" | ").next() == Some(ten)).map(|(m, _)| m.to_string()))
        .unwrap_or_else(|| "t99".into())
}

fn viec(thay: &str, ten: &str, hanh_dong: &str) -> Value {
    json!({"ma": ma(thay, ten), "hanh_dong": hanh_dong})
}

/// AI vòng hai gửi lại y hệt một nhắc «… phút nữa»: vẫn là một nhắc, vì mốc tính từ lúc bắt đầu lượt.
#[tokio::test]
async fn nhac_tuong_doi_gui_lai_o_vong_sau_khong_thanh_hai() {
    let c = Canh::dung(json!({}), |_, n| {
        if n > 2 {
            std::thread::sleep(Duration::from_millis(1100));
        }
        if n > 4 { json!({"tra_loi": "Dạ."}) } else { json!({"hen": {"sau_phut": 10, "noi_dung": "tắt bếp"}, "tim": "bếp"}) }
    })
    .await;
    let r = c.nhan("chu", "10 phut nua nhac tat bep").await;
    assert_eq!((c.dem("hen"), r.matches("⏰ Đã hẹn").count()), (1, 1), "{r}");
}

/// Một đích treo không chặn vòng quét: việc của đích khác tới hạn SAU khi đích kia đã treo vẫn làm đúng giờ; việc thứ hai của chính
/// đích treo thì chờ trong kho, không chạy chồng.
#[tokio::test]
async fn dich_treo_khong_chan_viec_toi_han_sau_do() {
    let c = Canh::dung(json!({"nhip_hen_giay": "1"}), |t, _| {
        if t.contains("KẾT QUẢ (") {
            return json!({"tra_loi": "Dạ."});
        }
        let v = if t.contains("VỪA NHẮN\nhen may bom") { viec(t, "Máy bơm giếng", "bom") } else { viec(t, "Đèn bếp", "bat") };
        json!({"hen": {"sau_phut": 30, "viec": v}})
    })
    .await;
    for cau in ["hen may bom gieng", "hen may bom gieng lan nua", "hen bat den bep"] {
        c.nhan("chu", cau).await;
    }
    assert_eq!(c.dem("hen"), 3);
    c.toi_gio("viec LIKE '%may_bom%'");
    c.cho_lam(1).await;
    c.toi_gio("viec LIKE '%nha.bep%'");
    c.cho_lam(2).await;
    assert_eq!(c.nha.da_lam(), ["nha.may_bom/bom", "nha.bep/bat"], "máy bơm còn treo 20 giây, lần bơm thứ hai phải chờ");
    assert_eq!(c.dem("hen"), 1, "lần bơm thứ hai còn nguyên trong kho");
}

/// Câu hợp với hai đèn mà AI cứ chọn một: chưa làm gì, hỏi người dùng; chọn số nào làm đúng cái đó, không hỏi lại AI. Vừa dùng xong thì
/// câu sau đã rõ, khỏi hỏi; người khác thì vẫn phải hỏi, và số của người này không chọn thay cho người kia.
#[tokio::test]
async fn cau_hop_hai_den_thi_hoi_chu_khong_doan() {
    let c = Canh::dung(json!({"module_nguoi_nha": "nha-gia"}), |t, _| json!({"viec": [viec(t, "Đèn phòng ngủ 2", "bat")], "tra_loi": "Em bật rồi."})).await;
    let r = c.nhan("chu", "bat den phong ngu").await;
    assert_eq!(r, "Có mấy mục cùng hợp câu này nên em chưa làm. «Bật» mục nào ạ?\n1. Đèn phòng ngủ 2 (Tầng 2)\n2. Đèn phòng ngủ 1 (Tầng 2)");
    assert!(c.nha.da_lam().is_empty());
    let so = c.ai.so();
    // Lưu cấu hình dựng lại module: câu đang chờ không được mất.
    let (ma_http, v) = qt(&c.st, "POST", "/api/modules/tro-ly/cai", json!({"cau_hinh": {"module_nguoi_nha": "nha-gia", "loi_dan": "x"}})).await;
    assert_eq!(ma_http, 200, "{v}");
    assert_eq!(c.nhan("chu", "2").await, "✅ Bật · Đèn phòng ngủ 1");
    assert_eq!((c.nha.da_lam(), c.ai.so()), (vec!["nha.ngu_1/bat".to_string()], so), "làm đúng cái đã chọn, không hỏi AI");

    c.ai.dat(|t, _| json!({"viec": [viec(t, "Đèn phòng ngủ 1", "tat")], "tra_loi": "Em tắt rồi."}));
    assert!(c.nhan("chu", "tat den phong ngu di").await.contains("✅ Tắt · Đèn phòng ngủ 1"), "vừa dùng đèn 1 thì không hỏi thừa");
    let r = c.nhan("me", "tat den phong ngu di").await;
    assert!(r.contains("1. Đèn phòng ngủ 1") && c.nha.da_lam().len() == 2, "người khác chưa dùng đèn nào: {r}");
    c.ai.dat(|_, _| json!({"tra_loi": "một gì ạ?"}));
    assert_eq!(c.nhan("chu", "1").await, "một gì ạ?");
    assert_eq!(c.nha.da_lam().len(), 2);
}

/// Gọi đủ tên, làm cả nhóm, hay lượt trước vừa nói rõ thì không hỏi thừa.
#[tokio::test]
async fn cau_da_ro_thi_khong_hoi_thua() {
    let c = Canh::dung(json!({}), |t, _| {
        let bat = |ds: &[&str]| json!({"viec": ds.iter().map(|d| viec(t, d, "bat")).collect::<Vec<_>>(), "tra_loi": "Dạ."});
        if t.contains("VỪA NHẮN\nbat den hien") {
            bat(&["Đèn hiên"])
        } else if t.contains("VỪA NHẮN\nbat het den phong ngu") {
            bat(&["Đèn phòng ngủ 1", "Đèn phòng ngủ 2"])
        } else if t.contains("VỪA NHẮN\nden bep") {
            json!({"tra_loi": "Đang tắt ạ."})
        } else {
            bat(&["Đèn bếp"])
        }
    })
    .await;
    assert!(c.nhan("chu", "bat den hien giup anh").await.contains("✅ Bật · Đèn hiên"));
    let r = c.nhan("chu", "bat het den phong ngu").await;
    assert!(r.contains("✅ Bật · Đèn phòng ngủ 1") && r.contains("✅ Bật · Đèn phòng ngủ 2"), "{r}");
    c.nhan("chu", "den bep sao roi").await;
    let r = c.nhan("chu", "bat den len").await;
    assert!(r.contains("✅ Bật · Đèn bếp"), "lượt trước vừa nói đèn bếp: {r}");
}

/// Đọc lại phải so với giá trị vừa yêu cầu: điều hoà nhảy sang số khác cũng là «có đổi» nhưng không phải là làm đúng.
#[tokio::test]
async fn dat_nhiet_do_phai_dung_so_da_yeu_cau() {
    let c = Canh::dung(json!({}), |t, _| {
        let cuoi = t.rsplit("=====").next().unwrap_or("");
        if cuoi.contains("KẾT QUẢ (") {
            json!({"tra_loi": if cuoi.contains("CHƯA xác nhận") { "Máy chưa nhận mức đó ạ." } else { "Dạ rồi ạ." }})
        } else {
            let muc = if t.contains("VỪA NHẮN\ndieu hoa 18") { 18 } else { 24 };
            json!({"viec": [{"ma": ma(t, "Điều hoà trung tâm"), "hanh_dong": "dat_nhiet_do", "tham_so": {"muc": muc}}], "tra_loi": "Em đã chỉnh."})
        }
    })
    .await;
    let r = c.nhan("chu", "dieu hoa 24 do").await;
    assert!(r.contains("✅ Đặt nhiệt độ · Điều hoà trung tâm"), "{r}");
    let r = c.nhan("chu", "dieu hoa 24 do").await;
    assert!(r.contains("ℹ️ Đặt nhiệt độ · Điều hoà trung tâm: vốn đã như vậy") && !r.contains("Em đã chỉnh"), "{r}");
    let r = c.nhan("chu", "dieu hoa 18 do").await;
    assert!(r.contains("chưa xác nhận được, nhiệt độ đang là «20», cần «18»") && r.contains("Máy chưa nhận") && !r.contains("Em đã chỉnh"), "{r}");
}

/// Hẹn việc cho một câu mơ hồ thì chưa hẹn, AI được báo phải hỏi mục nào.
#[tokio::test]
async fn hen_viec_mo_ho_thi_chua_hen() {
    let c = Canh::dung(json!({}), |t, _| {
        if t.contains("KẾT QUẢ (") {
            json!({"hoi": "Đèn nào ạ?", "lua_chon": ["Đèn phòng ngủ 1", "Đèn phòng ngủ 2"]})
        } else {
            json!({"hen": {"sau_phut": 30, "viec": viec(t, "Đèn phòng ngủ 2", "tat")}, "tra_loi": "Em hẹn rồi."})
        }
    })
    .await;
    let r = c.nhan("chu", "30 phut nua tat den phong ngu").await;
    assert!(r.starts_with("Đèn nào ạ?\n1. Đèn phòng ngủ 1") && c.ai.cuoi().contains("câu này hợp với nhiều mục"), "{r}");
    assert_eq!(c.dem("hen"), 0);
    let r = c.nhan("chu", "2").await;
    assert!(r.contains("⏰ Đã hẹn") && r.contains("Tắt · Đèn phòng ngủ 2"), "{r}");
}

/// AI trả hai khối hẹn cùng giờ, cùng việc mà khác lời: chỉ đặt một lần.
#[tokio::test]
async fn hen_viec_trung_gio_trung_viec_khac_loi_chi_dat_mot_lan() {
    let c = Canh::dung(json!({}), |t, _| {
        json!({"hen": [
            {"sau_phut": 30, "noi_dung": "tắt đèn bếp", "viec": viec(t, "Đèn bếp", "tat")},
            {"sau_phut": 30, "noi_dung": "đèn bếp tắt nhé", "viec": viec(t, "Đèn bếp", "tat")}
        ], "tra_loi": "Em hẹn rồi."})
    })
    .await;
    c.nhan("chu", "30 phut nua tat den bep").await;
    assert_eq!(c.dem("hen"), 1);
}

/// Danh sách vừa hiện chỉ có 1 mục mà người dùng nói «bỏ nhắc số 2»: không xoá mục 1. Danh sách rỗng cũng ghi đè danh sách cũ.
#[tokio::test]
async fn bo_nhac_so_khong_co_trong_danh_sach_thi_khong_xoa_nham() {
    let c = Canh::dung(json!({}), |_, _| json!({"hen": [{"sau_phut": 300, "noi_dung": "uống 2 viên thuốc"}], "tra_loi": "Dạ."})).await;
    c.nhan("chu", "nhac uong 2 vien thuoc").await;
    assert_eq!(c.dem("hen"), 1);
    c.ai.dat(|_, _| json!({"xem_hen": true, "tra_loi": "Dạ."}));
    c.nhan("chu", "xem cac nhac").await;
    let bo = |t: &str, _: usize| if t.contains("KẾT QUẢ (") { json!({"tra_loi": "Mục nào ạ?"}) } else { json!({"huy_hen": ["h1"], "tra_loi": "Dạ."}) };
    c.ai.dat(bo);
    assert_eq!(c.nhan("chu", "bo nhac so 2").await, "Mục nào ạ?");
    assert_eq!(c.dem("hen"), 1, "số 2 không có trong danh sách thì không xoá mục 1");
    assert_eq!(c.nhan("chu", "bo nhac so 1").await, "Dạ.\n🗑 Đã bỏ nhắc: uống 2 viên thuốc");
    assert_eq!(c.dem("hen"), 0);
    // Hiện danh sách rỗng rồi đặt nhắc mới: «số 1» không còn trỏ vào danh sách cũ.
    c.ai.dat(|_, _| json!({"xem_hen": true, "tra_loi": "Dạ."}));
    assert_eq!(c.nhan("chu", "con nhac nao khong").await, "Dạ, chưa có nhắc nào.");
    c.ai.dat(|_, _| json!({"hen": [{"sau_phut": 300, "noi_dung": "tưới cây"}], "tra_loi": "Dạ."}));
    c.nhan("chu", "nhac tuoi cay").await;
    c.ai.dat(bo);
    assert_eq!(c.nhan("chu", "bo nhac so 1").await, "Mục nào ạ?");
    assert!(c.ai.cuoi().contains("không có số 1"), "{}", c.ai.cuoi());
    assert_eq!(c.dem("hen"), 1);
}

/// Nội dung nhắc chính là «số 2»: «bỏ nhắc số 2» vẫn là gọi thứ tự, không xoá mục 1.
#[tokio::test]
async fn noi_dung_chi_co_so_khong_an_so_thu_tu() {
    let c = Canh::dung(json!({}), |_, _| json!({"hen": [{"sau_phut": 300, "noi_dung": "số 2"}], "tra_loi": "Dạ."})).await;
    c.nhan("chu", "nhac so 2").await;
    c.ai.dat(|_, _| json!({"xem_hen": true, "tra_loi": "Dạ."}));
    c.nhan("chu", "xem cac nhac").await;
    c.ai.dat(|t, _| if t.contains("KẾT QUẢ (") { json!({"tra_loi": "Mục nào ạ?"}) } else { json!({"huy_hen": ["h1"], "tra_loi": "Dạ."}) });
    assert_eq!(c.nhan("chu", "bo nhac so 2").await, "Mục nào ạ?");
    assert_eq!(c.dem("hen"), 1);
}

/// Đang chờ chọn mà gõ số ngoài lựa chọn: câu đang chờ còn nguyên, gõ lại số đúng vẫn chọn được.
#[tokio::test]
async fn chon_so_ngoai_lua_chon_thi_giu_cau_dang_cho() {
    let c = Canh::dung(json!({"module_nguoi_nha": "nha-gia"}), |t, _| json!({"viec": [viec(t, "Đèn phòng ngủ 2", "bat")], "tra_loi": "Em bật rồi."})).await;
    let r = c.nhan("chu", "bat den phong ngu").await;
    assert!(r.contains("1. Đèn phòng ngủ 2") && r.contains("2. Đèn phòng ngủ 1"), "{r}");
    let r = c.nhan("chu", "9").await;
    assert!(r.contains("từ 1 tới 2"), "{r}");
    assert!(c.nha.da_lam().is_empty());
    assert_eq!(c.nhan("chu", "2").await, "✅ Bật · Đèn phòng ngủ 1");
    assert_eq!(c.nha.da_lam(), vec!["nha.ngu_1/bat".to_string()]);
}

/// Làm xong mà không đọc lại được trạng thái lần nào: báo chưa xác nhận được, không báo thành công.
#[tokio::test]
async fn khong_doc_lai_duoc_trang_thai_thi_bao_chua_xac_nhan() {
    let c = Canh::dung(json!({}), |t, _| {
        let cuoi = t.rsplit("=====").next().unwrap_or("");
        if cuoi.contains("KẾT QUẢ (") {
            json!({"tra_loi": if cuoi.contains("CHƯA xác nhận") { "Máy chưa xác nhận ạ." } else { "Dạ rồi ạ." }})
        } else {
            json!({"viec": [viec(t, "Máy sưởi phòng khách", "bat")], "tra_loi": "Em bật rồi."})
        }
    })
    .await;
    let r = c.nhan("chu", "bat may suoi").await;
    assert!(r.contains("chưa xác nhận được") && !r.contains("✅"), "{r}");
    assert_eq!(c.nha.da_lam(), vec!["nha.may_suoi/bat".to_string()]);
}

impl Canh {
    /// Các mốc đã lưu của từng nhắc, theo thứ tự đặt.
    fn moc(&self) -> Vec<String> {
        let k = self.kho();
        let mut lenh = k.prepare("SELECT truoc FROM hen ORDER BY id").expect("lệnh");
        lenh.query_map([], |r| r.get(0)).expect("đọc").map(|x| x.expect("dòng")).collect()
    }
}

/// Mốc nhắc trước: theo thiết lập khi không nói, theo lời người nhờ khi có nói, đổi được cho nhắc đã đặt; việc hẹn giờ không nhân
/// theo mốc; mốc sai khuôn thì báo lỗi, không âm thầm dùng mặc định; không ai đổi được nhắc của người khác.
#[tokio::test]
async fn moc_nhac_truoc_theo_thiet_lap_va_loi_nguoi_nho() {
    let nhac = |ts: Value| move |_: &str, _: usize| json!({"hen": ts, "tra_loi": "Dạ."});
    let c = Canh::dung(json!({}), nhac(json!({"sau_phut": 180, "noi_dung": "họp tổ"}))).await;
    let r = c.nhan("chu", "3 tieng nua nhac hop to").await;
    assert!(r.contains("⏰ Đã hẹn (h1)") && r.ends_with("một lần: họp tổ\n↳ Nhắc trước 1 giờ, 30 phút, 15 phút và đúng giờ"), "{r}");
    c.ai.dat(nhac(json!({"sau_phut": 20, "noi_dung": "tắt bếp"})));
    assert!(c.nhan("chu", "20 phut nua nhac tat bep").await.ends_with("↳ Nhắc trước 15 phút và đúng giờ"), "mốc đã qua thì không kể");

    for sai in ["60;30", "-5", "20000", "1,2,3,4,5,6,7"] {
        assert_eq!(qt(&c.st, "POST", "/api/modules/tro-ly/cai", json!({"cau_hinh": {"nhac_truoc_phut": sai}})).await.0, 400, "{sai}");
    }
    assert_eq!(qt(&c.st, "POST", "/api/modules/tro-ly/cai", json!({"cau_hinh": {"nhac_truoc_phut": "0, 5,5"}})).await.0, 200);
    c.ai.dat(nhac(json!({"sau_phut": 180, "noi_dung": "gọi thợ"})));
    assert!(c.nhan("chu", "3 tieng nua nhac goi tho").await.ends_with("↳ Nhắc trước 5 phút và đúng giờ"));
    c.ai.dat(nhac(json!({"sau_phut": 300, "noi_dung": "đón con", "nhac_truoc": [120, 0]})));
    assert!(c.nhan("chu", "5 tieng nua don con, nhac truoc 2 tieng").await.ends_with("↳ Nhắc trước 2 giờ và đúng giờ"));
    c.ai.dat(|t, _| json!({"hen": {"sau_phut": 180, "nhac_truoc": [60], "viec": viec(t, "Đèn bếp", "bat")}, "tra_loi": "Dạ."}));
    let r = c.nhan("chu", "3 tieng nua bat den bep").await;
    assert!(r.contains("tới giờ tự làm: Bật · Đèn bếp") && !r.contains('↳'), "{r}");
    assert_eq!(c.moc(), ["60,30,15,0", "60,30,15,0", "5,0", "120,0", "0"], "đổi thiết lập không đổi nhắc đã đặt");
    c.ai.dat(|t, _| if t.contains("KẾT QUẢ (") { json!({"tra_loi": "Dạ."}) } else { json!({"hen": {"sau_phut": 180, "noi_dung": "x", "nhac_truoc": "sớm"}}) });
    c.nhan("chu", "nhac som").await;
    assert!(c.ai.cuoi().contains("Nhắc chưa đặt: mốc nhắc trước phải là"), "{}", c.ai.cuoi());

    // Đổi mốc của nhắc đã đặt.
    let doi = |t: &str, _: usize| if t.contains("KẾT QUẢ (") { json!({"tra_loi": "Dạ."}) } else { json!({"doi_hen": {"ma": "h1", "nhac_truoc": [10, 0]}, "tra_loi": "Dạ."}) };
    c.ai.dat(doi);
    c.nhan("me", "hop to nhac truoc 10 phut thoi").await;
    assert!(c.ai.cuoi().contains("không có nhắc h1"), "{}", c.ai.cuoi());
    assert_eq!(c.moc()[0], "60,30,15,0", "nhắc của người khác");
    let r = c.nhan("chu", "hop to nhac truoc 10 phut thoi").await;
    assert!(r.contains("⏰ Đã đổi nhắc (h1)") && r.ends_with("họp tổ\n↳ Nhắc trước 10 phút và đúng giờ"), "{r}");
    assert_eq!((c.moc()[0].as_str(), c.dem("hen")), ("10,0", 5));
    // Đã đọc dữ liệu trong lượt thì không đổi nhắc.
    c.ai.dat(|t, _| {
        if t.contains("Không đổi nhắc") {
            json!({"tra_loi": "Dạ."})
        } else if t.contains("KẾT QUẢ (") {
            json!({"doi_hen": {"ma": "h1", "nhac_truoc": [0]}})
        } else {
            json!({"viec": [viec(t, "Báo cáo tuần", "doc")]})
        }
    });
    c.nhan("chu", "doc bao cao tuan").await;
    assert!(c.ai.cuoi().contains("Không đổi nhắc sau khi đã đọc dữ liệu"));
    assert_eq!(c.moc()[0], "10,0");
}

/// «Xoá 1» trỏ đúng danh sách vừa hiện: danh sách do mã dựng, AI đưa nhầm mã hay nhầm danh sách thì không xoá; số giữ nguyên nghĩa kể
/// cả sau khi đã xoá mục khác.
#[tokio::test]
async fn xoa_theo_so_tro_dung_danh_sach_vua_hien() {
    let c = Canh::dung(json!({}), |_, _| json!({"nho": ["thích trà sen", "dị ứng tôm"], "hen": [{"sau_phut": 300, "noi_dung": "tưới cây"}, {"sau_phut": 200, "noi_dung": "uống thuốc"}], "tra_loi": "Dạ."})).await;
    c.nhan("chu", "nho va nhac giup").await;
    assert_eq!((c.dem("nho"), c.dem("hen")), (2, 2));
    // Chưa hiện danh sách nào: số trần không trỏ vào đâu.
    let bo = |khoa: &'static str, ma: &'static str| move |t: &str, _: usize| if t.contains("KẾT QUẢ (") { json!({"tra_loi": "Mục nào ạ?"}) } else { json!({khoa: [ma], "tra_loi": "Dạ."}) };
    c.ai.dat(bo("huy_hen", "1"));
    assert_eq!(c.nhan("chu", "xoa 1").await, "Mục nào ạ?");

    let so = c.ai.so();
    c.ai.dat(|_, _| json!({"xem_hen": true, "tra_loi": "Anh có 9 nhắc."}));
    let r = c.nhan("chu", "xem cac nhac").await;
    assert!(r.starts_with("# ⏰ LỊCH NHẮC VIỆC\n---\n1. uống thuốc\n↳ ") && r.contains("\n2. tưới cây\n↳ ") && r.ends_with("\n---\n💡 Xoá thì nhắn: bỏ nhắc số 1"), "{r}");
    assert!(!r.contains("h1") && !r.contains("9 nhắc") && r.contains("nhắc trước 1 giờ, 30 phút, 15 phút và đúng giờ"), "mã không lộ, lời AI viết trước không gửi: {r}");
    assert_eq!(c.ai.so(), so + 1, "không hỏi AI thêm vòng nào để chép danh sách");

    // AI hiểu «1» thành mã h1 (tưới cây): bị chặn; sửa lại thành số thì xoá đúng «uống thuốc».
    c.ai.dat(|t, _| json!({"huy_hen": [if t.contains("không phải mục người dùng nói") { "1" } else { "h1" }], "tra_loi": "Dạ."}));
    assert_eq!(c.nhan("chu", "xoa 1").await, "Dạ.\n🗑 Đã bỏ nhắc: uống thuốc");

    tokio::time::sleep(Duration::from_millis(1100)).await;
    c.ai.dat(|_, _| json!({"xem_nho": true}));
    assert_eq!(c.nhan("chu", "dang nho gi").await, "# 📝 SỔ GHI NHỚ\n---\n1. dị ứng tôm\n2. thích trà sen\n---\n💡 Xoá thì nhắn: quên số 1");
    // Danh sách mới nhất là điều nhớ: «xoá 2» không được đụng tới nhắc.
    c.ai.dat(bo("huy_hen", "2"));
    assert_eq!(c.nhan("chu", "xoa 2").await, "Mục nào ạ?");
    assert!(c.ai.cuoi().contains("chưa rõ số người dùng nói thuộc danh sách nào"), "{}", c.ai.cuoi());
    // Nói rõ danh sách thì được; số 2 vẫn là «tưới cây» dù số 1 đã xoá.
    assert_eq!(c.nhan("chu", "bo nhac 2").await, "Dạ.\n🗑 Đã bỏ nhắc: tưới cây");
    c.ai.dat(bo("quen", "1"));
    assert_eq!(c.nhan("me", "quen so 1").await, "Mục nào ạ?", "danh sách của người khác không dùng được");
    assert_eq!(c.nhan("chu", "xoa 1").await, "Dạ.\n🗑 Đã quên: dị ứng tôm");
    assert_eq!(c.nhan("chu", "quen so 1").await, "Mục nào ạ?", "mục số 1 đã xoá, không xoá lây mục khác");
    assert_eq!((c.dem("nho"), c.dem("hen")), (1, 0));
    c.ai.dat(|_, _| json!({"xem_hen": true}));
    assert_eq!(c.nhan("chu", "con nhac nao khong").await, "Dạ, chưa có nhắc nào.");
}

/// Kết quả dài đọc dở: lượt sau đọc tiếp được đúng chỗ, chỉ chính người đã hỏi; đọc xong thì hết; việc ghi sau khi đọc tiếp phải hỏi;
/// quá hạn hay mất quyền thì không còn.
#[tokio::test]
async fn doc_tiep_ket_qua_dai_o_luot_sau_chi_dung_nguoi() {
    let doc = |t: &str, _: usize| {
        if t.contains("KẾT QUẢ (") {
            json!({"tra_loi": "Phần đầu đây ạ."})
        } else if t.contains("VỪA NHẮN\ndoc tiep") {
            json!({"doc_tiep": "k1"})
        } else {
            json!({"viec": [viec(t, "Báo cáo tuần", "doc")]})
        }
    };
    let c = Canh::dung(json!({"module_nguoi_nha": "nha-gia"}), doc).await;
    c.nhan("chu", "doc bao cao tuan").await;
    let dau = c.ai.cuoi();
    assert!(dau.contains("dòng 0001") && !dau.contains("dòng 0600"), "khúc đầu chưa tới dòng 600");
    assert_eq!(c.dem("ket_qua"), 1);

    // Người khác, dù cùng quyền với báo cáo, đoán mã cũng không thấy gì.
    c.nhan("me", "doc tiep").await;
    let thay = c.ai.cuoi();
    assert!(thay.contains("không có kết quả này") && !thay.contains("ĐỌC DỞ Ở LƯỢT TRƯỚC") && !thay.contains("dòng 0"), "{thay}");

    c.nhan("chu", "doc tiep").await;
    let thay = c.ai.cuoi();
    assert!(thay.contains("k1: Đọc · Báo cáo tuần, còn ") && thay.contains("dòng 0600") && !thay.contains("dòng 0001"), "{thay}");
    assert_eq!(c.dem("ket_qua"), 1, "đọc tiếp không cất thành một kết quả mới");
    c.nhan("chu", "doc tiep").await;
    assert!(c.ai.cuoi().contains("dòng 0899"));
    assert_eq!(c.dem("ket_qua"), 0, "đọc hết thì bỏ");

    // Đọc tiếp là đọc dữ liệu ngoài: việc ghi AI nghĩ ra sau đó phải hỏi.
    c.nhan("chu", "doc bao cao tuan").await;
    c.ai.dat(|t, _| if t.contains("KẾT QUẢ (") { json!({"viec": [viec(t, "Đèn bếp", "bat")], "tra_loi": "Dạ."}) } else { json!({"doc_tiep": "k1", "tim": "đèn bếp"}) });
    let r = c.nhan("chu", "doc tiep roi bat den bep").await;
    assert!(r.contains("❔ Bật · Đèn bếp") && r.ends_with("1. Làm\n2. Thôi"), "{r}");
    assert!(!c.nha.da_lam().iter().any(|v| v == "nha.bep/bat"));

    // Quá một giờ thì hết.
    c.ai.dat(doc);
    c.kho().execute("UPDATE ket_qua SET luc = luc - 3700", []).expect("lùi giờ");
    c.nhan("chu", "doc tiep").await;
    assert!(c.ai.cuoi().contains("không có kết quả này"));
    assert_eq!(c.dem("ket_qua"), 0);

    // Người nhà đọc dở rồi bị rút quyền với module: không đọc tiếp được.
    c.nhan("me", "doc bao cao tuan").await;
    assert_eq!(c.dem("ket_qua"), 1);
    assert_eq!(qt(&c.st, "POST", "/api/modules/tro-ly/cai", json!({"cau_hinh": {"module_nguoi_nha": "khac"}})).await.0, 200);
    c.nhan("me", "doc tiep").await;
    assert!(c.ai.cuoi().contains("không có kết quả này") && !c.ai.cuoi().contains("dòng 0"));
    assert_eq!(c.dem("ket_qua"), 0, "mất quyền thì bỏ luôn phần đã cất");
}
