#![forbid(unsafe_code)]
//! Grok CLI: liên kết bằng mã, chat, đổi tài khoản, hạn mức; với một CLI GIẢ nói đúng dạng ACP đo từ bản 1.0.116.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request};
use may_chu::cau_hinh::CauHinh;
use may_chu::{AppState, tao_router};
use serde_json::{Value, json};
use tower::ServiceExt;

include!("chung_module/chuong_trinh_gia.rs");

const KHOA_QT: &str = "khoa-quan-tri-gia-grok-0002";
const KHOA_KHACH: &str = "w2a_0000000000000000000000000000000000000000001";
const KHOA_CHINH: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

/// Cư xử theo tên email: `het` hết lượt, `chet` bị thu hồi (CLI bỏ phiên khỏi tệp), `mang` gia hạn hỏng tạm thời.
/// Duyệt mã: tệp `duyet` cạnh CLI chứa email vừa bấm đồng ý.
const CLI: &str = r#"#!/usr/bin/env python3
import json, os, sys, time
goc = os.path.dirname(os.path.abspath(sys.argv[0])); tep = os.environ["GROK_AUTH_PATH"]
def ghi(**k):
    with open(os.path.join(goc, "so"), "a") as f: f.write(json.dumps(k) + "\n")
if "login" in sys.argv:
    print("Open this URL:\n  https://accounts.x.ai/oauth2/device?user_code=ABCD-1234", file=sys.stderr, flush=True)
    while not os.path.exists(os.path.join(goc, "duyet")): time.sleep(0.05)
    email = open(os.path.join(goc, "duyet")).read()
    json.dump({"https://auth.x.ai::x": {"email": email, "key": "token-gia"}}, open(tep, "w")); sys.exit(0)
email = list(json.load(open(tep)).values())[0]["email"].split("@")[0]
ghi(env=sorted(os.environ), args=sys.argv[1:], cwd=os.getcwd())
def gui(**k): print(json.dumps({"jsonrpc": "2.0", **k}), flush=True)
def hong(i, ma, data): gui(id=i, error={"code": ma, "message": "x", "data": data})
for dong in sys.stdin:
    v = json.loads(dong); i, m, p = v.get("id"), v.get("method"), v.get("params")
    if m is None:
        ghi(tra_loi=v); continue
    if m == "initialize": gui(id=i, result={"protocolVersion": 1})
    elif m == "session/new":
        ghi(phien=p)
        treo = os.path.join(goc, "treo-mo-phien")
        if os.path.exists(treo):
            os.remove(treo); ghi(treo_mo=email); time.sleep(10)
        if email == "chet": os.remove(tep); hong(i, -32000, "revoked"); continue
        if email == "mang": hong(i, -32000, "refresh failed"); continue
        if os.path.exists(os.path.join(goc, "model-rong")):
            ghi(model_rong=time.monotonic())
            cho = os.path.join(goc, "model-rong-cho")
            if os.path.exists(cho):
                os.remove(cho); time.sleep(0.8)
            gui(id=i, result={"sessionId": "s1", "models": {"availableModels": []}})
            continue
        model = "grok-moi" if email == "modelmoi" else "grok-4.7"
        gui(id=i, result={"sessionId": "s1", "models": {"currentModelId": model, "availableModels": [{"modelId": model, "name": "Grok 4.7"}]}})
    elif m == "session/prompt":
        ghi(hoi=p["prompt"], tk=email)
        treo = os.path.join(goc, "treo-truoc-chu")
        if os.path.exists(treo):
            os.remove(treo); time.sleep(10)
        cham = os.path.join(goc, "cham-truoc-chu")
        if os.path.exists(cham):
            os.remove(cham); time.sleep(2)
        if os.path.exists(os.path.join(goc, "loi-truoc-chu")): hong(i, -32003, {"http_status": 400, "message": "invalid request"}); continue
        if email == "giu":
            ghi(dang_giu=True)
            while not os.path.exists(os.path.join(goc, "tha")): time.sleep(0.05)
        if email == "het": hong(i, -32003, {"http_status": 429, "message": "subscription:free-usage-exhausted"}); continue
        gui(id=900, method="session/request_permission", params={})
        sys.stdin.readline()
        # Đọc kịch bản trước khi gửi chữ: gửi rồi mới đọc thì lượt này có thể lấy mất kịch bản bài thử vừa ghi cho lượt sau.
        kich_ban, ds = os.path.join(goc, "giua-cau"), []
        if os.path.exists(kich_ban):
            with open(kich_ban) as f: ds = f.read().splitlines()
        for c in ("chào ", email): gui(method="session/update", params={"update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": c}}})
        if ds:
            with open(kich_ban, "w") as f: f.write("\n".join(ds[1:]))
            if ds[0] == "dut": sys.exit(1)
            if ds[0] == "treo": time.sleep(10)
            if ds[0] == "cham": time.sleep(2)
            if ds[0] == "cham-hon": time.sleep(5.6)
            if ds[0] == "tra-dan":
                for _ in range(6):
                    time.sleep(0.5)
                    gui(method="session/update", params={"update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "."}}})
            if ds[0] == "400": hong(i, -32003, {"http_status": 400, "message": "invalid request"}); continue
            if ds[0] == "429": hong(i, -32003, {"http_status": 429, "message": "subscription:free-usage-exhausted"}); continue
            if ds[0] == "500": hong(i, -32003, {"http_status": 500, "message": "internal server error"}); continue
        gui(method="session/update", params={"update": {"sessionUpdate": "agent_thought_chunk", "content": {"type": "text", "text": "NGHI"}}})
        gui(id=i, result={"stopReason": "end_turn", "_meta": {"inputTokens": 500, "outputTokens": 7, "reasoningTokens": 3}})
    elif m == "_x.ai/billing":
        if os.path.exists(os.path.join(goc, "khong-moc")):
            gui(id=i, result={"config": {}, "subscription_tier": "Free"}); continue
        cfg = {"currentPeriod": {"start": "2026-12-22T03:02:26Z", "end": "2099-12-29T03:02:26Z"}}
        tep_pct = os.path.join(goc, "phan-tram")
        if os.path.exists(tep_pct): cfg["creditUsagePercent"] = float(open(tep_pct).read())
        gui(id=i, result={"config": cfg, "subscription_tier": "Free"})
"#;

struct May {
    goc: PathBuf,
    app: Router,
}

impl Drop for May {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.goc);
    }
}

impl May {
    fn moi() -> Self {
        static DEM: AtomicU64 = AtomicU64::new(0);
        let goc = std::env::temp_dir().join(format!("w2a-grok-cli-{}-{}", std::process::id(), DEM.fetch_add(1, Ordering::Relaxed)));
        for d in ["bin", "data/bi_mat", "data/modules/grok-web"] {
            fs::create_dir_all(goc.join(d)).expect("thư mục");
        }
        ghi_chuong_trinh(&goc.join("bin/grok"), CLI);
        let mf = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../modules/grok-web/manifest.json");
        fs::copy(mf, goc.join("data/modules/grok-web/manifest.json")).expect("manifest");
        let khach = json!({"khoa": [{"id": "k1", "nhan": "Khách", "bat": true, "pham_vi": ["chat"], "so_luot": 0,
            "bam": may_chu::kho_web::bam_sha256(KHOA_KHACH.as_bytes())}]});
        fs::write(goc.join("data/khoa_khach.json"), khach.to_string()).expect("khoá khách");
        let app = Self::mo(&goc);
        Self { goc, app }
    }

    fn mo(goc: &std::path::Path) -> Router {
        Self::mo_voi_han(goc, None)
    }

    fn mo_voi_han(goc: &std::path::Path, han: Option<u64>) -> Router {
        let tra = |ten: &str| match ten {
            "WEB2API_DATA" => Some(goc.join("data").to_string_lossy().into_owned()),
            "GROK_CLI_BIN" => Some(goc.join("bin/grok").to_string_lossy().into_owned()),
            "WEB2API_ADMIN_KEY" => Some(KHOA_QT.into()),
            "WEB2API_KHOA_CHINH" => Some(KHOA_CHINH.into()),
            "WEB2API_TEST_CHO_PHEP_LOOPBACK" => Some("1".into()),
            "WEB2API_MAY_DANG_NHAP_KEY" => Some("khoa-dich-vu-gia-0003".into()),
            "WEB2API_MAY_DANG_NHAP_URL" => fs::read_to_string(goc.join("dich-vu")).ok(),
            _ => None,
        };
        let mut ch = CauHinh::tu_tra_cuu(tra);
        if let Some(giay) = han {
            ch.phan_hoi_toi_da_giay = giay;
        }
        tao_router(AppState::moi(ch).expect("AppState"))
    }

    /// Ghi tệp bí mật như chương trình tự ghi: đã mã hoá bằng khoá chính, bản rõ thì chương trình không nhận.
    fn ghi_bi_mat(&self, rel: &str, v: &Value) {
        let goc = self.goc.join("data");
        let p = goc.join(rel);
        let khoa: [u8; 32] = std::array::from_fn(|i| u8::from_str_radix(&KHOA_CHINH[i * 2..i * 2 + 2], 16).expect("hex"));
        let aad = may_chu::kho::tinh_aad(&p, &goc).expect("aad");
        fs::write(&p, may_chu::crypto::ma_hoa_goi_w2a1(&khoa, v.to_string().as_bytes(), aad.as_bytes()).expect("mã hoá")).expect("ghi");
    }

    async fn goi(&self, pt: Method, duong: &str, khoa: Option<&str>, than: Value) -> (u16, String) {
        let mut b = Request::builder().method(pt).uri(duong).header("Host", "testserver").header("Content-Type", "application/json")
            .extension(axum::extract::ConnectInfo(std::net::SocketAddr::from(([127, 0, 0, 1], 1234))));
        if let Some(k) = khoa {
            b = b.header("Authorization", format!("Bearer {k}"));
        }
        let r = self.app.clone().oneshot(b.body(Body::from(than.to_string())).expect("req")).await.expect("resp");
        let ma = r.status().as_u16();
        (ma, String::from_utf8_lossy(&to_bytes(r.into_body(), 4 << 20).await.expect("thân")).into_owned())
    }

    async fn api(&self, pt: Method, duong: &str, than: Value) -> (u16, Value) {
        let (ma, t) = self.goi(pt, duong, Some(KHOA_QT), than).await;
        (ma, serde_json::from_str(&t).unwrap_or(Value::Null))
    }

    async fn chat(&self) -> (u16, Value) {
        self.api(Method::POST, "/v1/chat/completions", json!({"model": "grok-cli/grok-4.7", "messages": [{"role": "user", "content": "hỏi"}]})).await
    }

    fn so(&self) -> Vec<Value> {
        let t = fs::read_to_string(self.goc.join("bin/so")).unwrap_or_default();
        t.lines().map(|d| serde_json::from_str(d).expect("sổ")).collect()
    }

    async fn luu_tk(&self, email: &str) -> String {
        let (ma, v) = self.api(Method::POST, "/api/tai-khoan/da-luu", json!({"email": email, "mat_khau": "mat-khau-gia", "module_id": "grok-web"})).await;
        assert_eq!(ma, 200, "{v}");
        v["tai_khoan"]["id"].as_str().expect("id").to_string()
    }

    /// Liên kết tài khoản đã lưu, người duyệt đang đăng nhập bằng `duyet`.
    async fn lien_ket(&self, id: &str, duyet: &str) -> Value {
        let duong = format!("/api/tai-khoan/da-luu/{id}/lien-ket-codex");
        let (ma, v) = self.api(Method::POST, &duong, json!({})).await;
        assert_eq!((ma, v["ma_thiet_bi"].as_str(), v["auth_url"].as_str()),
            (200, Some("ABCD-1234"), Some("https://accounts.x.ai/oauth2/device?user_code=ABCD-1234")), "{v}");
        assert_eq!(self.api(Method::POST, &format!("{duong}/hoan-tat"), json!({})).await.1["dang_cho"], true);
        fs::write(self.goc.join("bin/duyet.tam"), duyet).expect("duyệt");
        fs::rename(self.goc.join("bin/duyet.tam"), self.goc.join("bin/duyet")).expect("duyệt");
        for _ in 0..100 {
            let (_, v) = self.api(Method::POST, &format!("{duong}/hoan-tat"), json!({})).await;
            if v["dang_cho"] != true {
                fs::remove_file(self.goc.join("bin/duyet")).expect("dọn");
                return v;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("chờ mãi không xong");
    }

    async fn them(&self, ten: &str) -> String {
        let email = format!("{ten}@example.com");
        let id = self.luu_tk(&email).await;
        let v = self.lien_ket(&id, &email).await;
        assert_eq!(v["thanh_cong"], true, "{v}");
        id
    }

    async fn duong(&self, id: &str) -> Value {
        let (_, v) = self.api(Method::GET, "/api/tai-khoan/duong-dung", Value::Null).await;
        let tk = v["tai_khoan"].as_array().expect("tài khoản").iter().find(|t| t.to_string().contains(id)).expect("có tài khoản").clone();
        tk["duong"].as_array().expect("đường").iter().find(|d| d["dich"] == "cli").cloned().unwrap_or(Value::Null)
    }
}

#[tokio::test]
async fn do_lai_han_muc_qua_api_thay_so_moi() {
    let m = May::moi();
    let id = m.them("do").await;
    // Số mới chỉ xuất hiện sau khi đo lại qua đường API thật.
    fs::write(m.goc.join("bin/phan-tram"), "42.5").expect("phần trăm");
    let (ma, v) = m.api(Method::POST, &format!("/api/tai-khoan/da-luu/{id}/chi-tiet/lam-moi"), json!({})).await;
    assert_eq!(ma, 200, "{v}");
    assert!(v.to_string().contains("42.5"), "{v}");
}

#[tokio::test]
async fn do_lai_khi_dang_chat_khong_mo_tien_trinh_thu_hai() {
    let m = May::moi();
    let id = m.them("giu").await;
    let app = m.app.clone();
    let chat = tokio::spawn(async move {
        let req = Request::builder().method(Method::POST).uri("/v1/chat/completions")
            .header("Host", "testserver").header("Content-Type", "application/json")
            .header("Authorization", format!("Bearer {KHOA_QT}"))
            .extension(axum::extract::ConnectInfo(std::net::SocketAddr::from(([127, 0, 0, 1], 1234))))
            .body(Body::from(json!({"model": "grok-cli/grok-4.7", "messages": [{"role": "user", "content": "hỏi"}]}).to_string()))
            .expect("req");
        app.oneshot(req).await.expect("resp").status().as_u16()
    });
    for _ in 0..100 {
        if m.so().iter().any(|d| d["dang_giu"] == true) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(m.so().iter().any(|d| d["dang_giu"] == true), "lượt chat chưa giữ tài khoản");
    let so_phien = m.so().iter().filter(|d| !d["phien"].is_null()).count();
    let (ma, v) = m.api(Method::POST, &format!("/api/tai-khoan/da-luu/{id}/chi-tiet/lam-moi"), json!({})).await;
    // Đang bận thì báo bận/lỗi đo, không mở thêm phiên cho cùng tài khoản.
    assert!(ma == 502 || v.to_string().contains("đang bận"), "{ma} {v}");
    assert_eq!(m.so().iter().filter(|d| !d["phien"].is_null()).count(), so_phien);
    fs::write(m.goc.join("bin/tha"), "").expect("thả");
    assert_eq!(chat.await.expect("chat"), 200);
}

#[tokio::test]
async fn go_hong_luu_danh_sach_thi_khoi_dong_lai_khong_dung_phien_da_xoa() {
    let mut m = May::moi();
    let id = m.them("go").await;
    let tep = m.goc.join("data/bi_mat/mo-dun/grok-cli/tai_khoan.json");
    let cu = tep.with_extension("cu");
    fs::rename(&tep, &cu).expect("cất danh sách");
    fs::create_dir(&tep).expect("chặn ghi danh sách");
    m.api(Method::DELETE, &format!("/api/tai-khoan/da-luu/{id}"), Value::Null).await;
    fs::remove_dir(&tep).expect("bỏ chặn");
    fs::rename(&cu, &tep).expect("trả danh sách");
    m.app = May::mo(&m.goc);
    let (ma_chat, v) = m.chat().await;
    assert_eq!((ma_chat, v["error"]["code"].as_str()), (503, Some("no_account_available")), "{v}");
    assert!(!m.so().iter().any(|x| x["hoi"].is_array()));
}

#[tokio::test]
async fn go_hong_luu_danh_sach_bao_loi_giu_ban_ghi_va_cho_xoa_lai() {
    let mut m = May::moi();
    let id = m.them("go").await;
    let duong = format!("/api/tai-khoan/da-luu/{id}");
    let tep = m.goc.join("data/bi_mat/mo-dun/grok-cli/tai_khoan.json");
    let cu = tep.with_extension("cu");
    fs::rename(&tep, &cu).expect("cất danh sách");
    fs::create_dir(&tep).expect("chặn ghi danh sách");

    let (ma, v) = m.api(Method::DELETE, &duong, Value::Null).await;
    assert_eq!((ma, v["error"]["code"].as_str()), (500, Some("go_phien_that_bai")), "{v}");
    let tin = v["error"]["message"].as_str().expect("lời báo lỗi").to_lowercase();
    assert!(tin.contains("đã xoá khỏi danh sách"), "{v}");
    assert!(tin.contains("chưa xoá được phiên trên máy"), "{v}");
    assert!(tin.contains("bấm xoá lại") && tin.contains("ổ đĩa"), "{v}");
    assert!(!tin.contains("go@example.com") && !tin.contains("token-gia"), "{v}");
    assert!(!tin.contains(m.goc.to_string_lossy().as_ref()), "{v}");

    // Bản ghi quản trị vẫn còn để người dùng bấm xoá lại.
    let (ma, v) = m.api(Method::GET, "/api/tai-khoan/duong-dung", Value::Null).await;
    assert_eq!(ma, 200, "{v}");
    assert!(v["tai_khoan"].as_array().expect("tài khoản").iter().any(|t| t.to_string().contains(&id)), "{v}");

    // Dù chưa ghi được danh sách, bể trong bộ nhớ không được cấp tài khoản này nữa.
    let (ma, v) = m.chat().await;
    assert_eq!((ma, v["error"]["code"].as_str()), (404, Some("model_not_found")), "{v}");
    assert!(!m.so().iter().any(|x| x["hoi"].is_array()));

    fs::remove_dir(&tep).expect("bỏ chặn");
    fs::rename(&cu, &tep).expect("trả danh sách cũ");
    let (ma, v) = m.api(Method::DELETE, &duong, Value::Null).await;
    assert_eq!(ma, 200, "{v}");

    m.app = May::mo(&m.goc);
    let (ma, v) = m.api(Method::GET, "/api/tai-khoan/duong-dung", Value::Null).await;
    assert_eq!(ma, 200, "{v}");
    assert!(!v["tai_khoan"].as_array().expect("tài khoản").iter().any(|t| t.to_string().contains(&id)), "{v}");
    let (ma, v) = m.chat().await;
    assert_eq!((ma, v["error"]["code"].as_str()), (404, Some("model_not_found")), "{v}");
    assert!(!m.so().iter().any(|x| x["hoi"].is_array()));
}

#[tokio::test]
async fn go_binh_thuong_tra_200_va_khoi_dong_lai_khong_con_tai_khoan() {
    let mut m = May::moi();
    let id = m.them("go").await;
    let (ma, v) = m.api(Method::DELETE, &format!("/api/tai-khoan/da-luu/{id}"), Value::Null).await;
    assert_eq!(ma, 200, "{v}");

    m.app = May::mo(&m.goc);
    let (ma, v) = m.api(Method::GET, "/api/tai-khoan/duong-dung", Value::Null).await;
    assert_eq!(ma, 200, "{v}");
    assert!(!v["tai_khoan"].as_array().expect("tài khoản").iter().any(|t| t.to_string().contains(&id)), "{v}");
    let (ma, v) = m.chat().await;
    assert_eq!((ma, v["error"]["code"].as_str()), (404, Some("model_not_found")), "{v}");
    assert!(!m.so().iter().any(|x| x["hoi"].is_array()));
}

#[tokio::test]
async fn go_hong_ca_hai_viec_thi_lan_luu_sau_khong_ghi_lai_tai_khoan() {
    let mut m = May::moi();
    let id = m.them("go").await;
    let kho = m.goc.join("data/bi_mat/mo-dun/grok-cli");
    let cu = kho.with_extension("cu");
    // Thay thư mục bằng tệp để cả ghi danh sách lẫn xoá phiên đều hỏng.
    fs::rename(&kho, &cu).expect("cất kho");
    fs::write(&kho, "").expect("chặn kho");
    m.api(Method::DELETE, &format!("/api/tai-khoan/da-luu/{id}"), Value::Null).await;
    fs::remove_file(&kho).expect("bỏ chặn");
    fs::rename(&cu, &kho).expect("trả kho");
    let khac = m.them("khac").await;
    assert_eq!(m.api(Method::DELETE, &format!("/api/tai-khoan/da-luu/{khac}"), Value::Null).await.0, 200);
    m.app = May::mo(&m.goc);
    assert_ne!(m.chat().await.0, 200, "lần lưu sau đã ghi lại tài khoản bị gỡ");
}

#[tokio::test]
async fn nhieu_phan_chu_cung_tin_chi_ghi_vai_mot_lan() {
    let m = May::moi();
    m.them("nhieuphan").await;
    let (ma, v) = m.api(Method::POST, "/v1/chat/completions", json!({
        "model": "grok-cli/grok-4.7",
        "messages": [
            {"role": "user", "content": "hỏi"},
            {"role": "assistant", "content": "đã trả lời"},
            {"role": "user", "content": [
                {"type": "text", "text": "phần đầu"},
                {"type": "text", "text": "phần sau"}
            ]}
        ]
    })).await;
    assert_eq!(ma, 200, "{v}");
    let hoi = m.so().into_iter().find(|x| x["hoi"].is_array()).expect("lời nhắn");
    assert_eq!(hoi["hoi"], json!([{
        "type": "text",
        "text": "User: hỏi\n\nAssistant: đã trả lời\n\nUser: phần đầu\nphần sau"
    }]));
}

#[tokio::test]
async fn het_luot_roi_dut_thi_khong_bao_het_ca_be() {
    let m = May::moi();
    m.them("thumot").await;
    m.them("thuhai").await;
    fs::write(m.goc.join("bin/giua-cau"), "429\ndut").expect("kịch bản");
    let (ma, v) = m.chat().await;
    assert_eq!(ma, 503, "{v}");
    assert!(v["error"]["message"].as_str().expect("lỗi").contains("hãy thử lại"), "{v}");
    assert_eq!(m.chat().await.0, 200);
}

#[tokio::test]
async fn model_chi_co_o_tai_khoan_het_luot_khong_bao_thieu_model() {
    let m = May::moi();
    let het = m.them("het").await;
    let khac = m.them("modelmoi").await;
    for _ in 0..100 {
        if m.duong(&het).await["han_muc"]["goi"] == "Free" && m.duong(&khac).await["han_muc"]["goi"] == "Free" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(m.chat().await.0, 429);
    let (ma, v) = m.chat().await;
    assert_eq!((ma, v["error"]["code"].as_str()), (429, Some("rate_limit_exceeded")), "{v}");
}

#[tokio::test]
async fn khong_stream_tai_khoan_du_phong_ban_thi_cho_het_han_chung() {
    let mut m = May::moi();
    m.app = May::mo_voi_han(&m.goc, Some(10));   // dư hơn 4 giây sau lượt chậm: máy GitHub nghẽn, dư 0,8 giây từng trượt ba lần
    m.them("giu").await;
    let giu = m.chat();
    tokio::pin!(giu);
    let thu = async {
        for _ in 0..100 {
            if m.so().iter().any(|x| x["dang_giu"] == true) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(m.so().iter().any(|x| x["dang_giu"] == true));
        m.them("cham").await;
        fs::write(m.goc.join("bin/giua-cau"), "cham-hon").expect("kịch bản");
        let (ma, v) = m.chat().await;
        fs::write(m.goc.join("bin/tha"), "").expect("thả");
        assert_eq!(ma, 200, "{v}");
        assert_eq!(v["choices"][0]["message"]["content"], "chào cham");
    };
    tokio::join!(giu, thu);
}

#[tokio::test]
async fn ca_hai_ban_thi_dung_tai_khoan_ranh_truoc() {
    let mut m = May::moi();
    m.app = May::mo_voi_han(&m.goc, Some(30));   // nửa hạn chung là 15 giây
    let giu_id = m.them("giu").await;
    let cham_id = m.them("cham").await;
    for _ in 0..100 {
        if m.duong(&giu_id).await["han_muc"]["goi"] == "Free" && m.duong(&cham_id).await["han_muc"]["goi"] == "Free" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // Tài khoản đầu giữ lâu tới khi được thả.
    let giu = m.chat();
    tokio::pin!(giu);
    let thu = async {
        for _ in 0..100 {
            if m.so().iter().any(|x| x["dang_giu"] == true) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(m.so().iter().any(|x| x["dang_giu"] == true));
        // Tài khoản sau bận thêm khoảng năm giây rưỡi giữa câu trả lời.
        fs::write(m.goc.join("bin/giua-cau"), "cham-hon").expect("kịch bản");
        let cham = m.chat();
        tokio::pin!(cham);
        let thu2 = async {
            for _ in 0..100 {
                if m.so().iter().any(|x| x["tk"] == "cham") {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            assert!(m.so().iter().any(|x| x["tk"] == "cham"));
            // Cả hai cùng bận, tài khoản sau còn khoảng một giây nữa là rảnh.
            tokio::time::sleep(Duration::from_secs(4)).await;
            let bat_dau = std::time::Instant::now();
            let (ma, v) = m.chat().await;
            let cho = bat_dau.elapsed();
            fs::write(m.goc.join("bin/tha"), "").expect("thả");
            assert_eq!(ma, 200, "{v}");
            assert_eq!(v["choices"][0]["message"]["content"], "chào cham");
            assert!(cho < Duration::from_secs(9), "chờ {cho:?}, tới nửa hạn chung mới xét tài khoản sau");
        };
        let ((ma_cham, v_cham), ()) = tokio::join!(cham, thu2);
        assert_eq!(ma_cham, 200, "{v_cham}");
        assert_eq!(v_cham["choices"][0]["message"]["content"], "chào cham");
    };
    let ((ma_giu, v_giu), ()) = tokio::join!(giu, thu);
    assert_eq!(ma_giu, 200, "{v_giu}");
    assert_eq!(v_giu["choices"][0]["message"]["content"], "chào giu");
}

#[tokio::test]
async fn anh_dau_luot_va_luot_chi_co_anh_van_co_nhan_vai() {
    let m = May::moi();
    m.them("thutu").await;
    let anh = json!({"type": "image_url", "image_url": {"url": "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="}});
    let (ma, v) = m.api(Method::POST, "/v1/chat/completions", json!({
        "model": "grok-cli/grok-4.7",
        "messages": [
            {"role": "user", "content": [anh]},
            {"role": "assistant", "content": "đã xem"},
            {"role": "user", "content": [anh, {"type": "text", "text": "đọc ảnh trước"}, anh]}
        ]
    })).await;
    assert_eq!(ma, 200, "{v}");
    let hoi = m.so().into_iter().find(|d| d["hoi"].is_array()).expect("lời nhắn");
    let khoi = hoi["hoi"].as_array().expect("khối");
    assert_eq!(khoi.len(), 6);
    assert_eq!(khoi[0]["text"].as_str().expect("vai").trim(), "User:");
    assert_eq!(khoi[1]["type"], "image");
    assert_eq!(khoi[2]["text"], "Assistant: đã xem\n\nUser: ");
    assert_eq!(khoi[3]["type"], "image");
    assert_eq!(khoi[4]["text"], "đọc ảnh trước");
    assert_eq!(khoi[5]["type"], "image");
}

#[tokio::test]
async fn het_luot_khong_bao_nham_la_thieu_model() {
    let m = May::moi();
    m.them("het").await;
    assert_eq!(m.chat().await.0, 429);
    let (ma, v) = m.chat().await;
    assert_eq!(ma, 429, "{v}");
    assert_eq!(v["error"]["code"], "rate_limit_exceeded");
}

#[tokio::test]
async fn lien_ket_lai_khong_luu_duoc_danh_sach_thi_giu_phien_cu() {
    let m = May::moi();
    let id = m.them("phien").await;
    let kho = m.goc.join("data/bi_mat/mo-dun/grok-cli");
    let phien = fs::read_dir(&kho).expect("kho").flatten()
        .map(|e| e.path().join("auth.json")).find(|p| p.exists()).expect("phiên chính thức");
    // Phiên cũ khác byte với phiên CLI giả sẽ ghi khi duyệt lại.
    let mut cu: Value = serde_json::from_slice(&fs::read(&phien).expect("đọc phiên")).expect("JSON phiên");
    cu["https://auth.x.ai::x"]["dau"] = json!("cu");
    fs::write(&phien, cu.to_string()).expect("đánh dấu phiên cũ");
    let byte_cu = fs::read(&phien).expect("byte phiên cũ");
    // Mở lượt liên kết lại trước: xin_ma cũng ghi kho nên chỉ chặn sau bước này.
    let duong = format!("/api/tai-khoan/da-luu/{id}/lien-ket-codex");
    assert_eq!(m.api(Method::POST, &duong, json!({})).await.0, 200);
    assert_eq!(m.api(Method::POST, &format!("{duong}/hoan-tat"), json!({})).await.1["dang_cho"], true);
    let tep = kho.join("tai_khoan.json");
    fs::rename(&tep, kho.join("danh-sach-cu")).expect("cất danh sách");
    fs::create_dir(&tep).expect("chặn ghi danh sách");
    fs::write(m.goc.join("bin/duyet"), "phien@example.com").expect("duyệt");
    let mut v = Value::Null;
    for _ in 0..100 {
        v = m.api(Method::POST, &format!("{duong}/hoan-tat"), json!({})).await.1;
        if v["dang_cho"] != true {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!((&v["thanh_cong"], &v["ma_loi"]), (&json!(false), &json!("khong_luu_duoc")), "{v}");
    assert_eq!(fs::read(&phien).expect("phiên sau hoàn tác"), byte_cu, "phiên cũ nguyên vẹn");
    fs::remove_file(m.goc.join("bin/duyet")).expect("dọn duyệt");
    fs::remove_dir(&tep).expect("bỏ chặn");
    fs::rename(kho.join("danh-sach-cu"), &tep).expect("trả danh sách");
    assert_eq!(m.chat().await.0, 200, "tài khoản cũ vẫn chat được");
}

#[ignore = "test dựng sai đích chặn: bản sao nằm trong thư mục cho-*, không cạnh phiên chính thức; đã thay bằng lien_ket_lai_khong_luu_duoc_danh_sach_thi_giu_phien_cu"]
async fn lien_ket_lai_khong_giu_duoc_phien_cu_thi_khong_thay_phien() {
    let m = May::moi();
    let id = m.them("giuphien").await;
    let goc = m.goc.join("data/bi_mat/mo-dun/grok-cli");
    let phien = fs::read_dir(goc).expect("kho").filter_map(Result::ok)
        .map(|d| d.path().join("auth.json")).find(|p| p.is_file()).expect("phiên");
    let cu = fs::read(&phien).expect("đọc phiên");
    fs::create_dir(phien.with_extension("cu")).expect("chặn giữ phiên cũ");
    let email = format!("{}@example.com", "giuphien");
    let v = m.lien_ket(&id, &email).await;
    assert_ne!(v["thanh_cong"], true, "{v}");
    assert_eq!(fs::read(&phien).expect("phiên cũ"), cu);
    assert_eq!(m.chat().await.0, 200);
}

impl May {
    fn moi_kiem_tam_dung() -> (Self, AppState) {
        Self::moi_voi_trang_thai(None)
    }

    fn moi_voi_trang_thai(han: Option<u64>) -> (Self, AppState) {
        let mut m = Self::moi();
        // Ghi tài khoản ngay khi mở CLI, kể cả khi chưa gửi lời nhắn.
        let cli = CLI.replace("ghi(env=sorted(os.environ)", "ghi(tk_mo=email, env=sorted(os.environ)");
        assert_ne!(cli, CLI);
        ghi_chuong_trinh(&m.goc.join("bin/grok"), cli);
        let mut ch = CauHinh::tu_tra_cuu(|ten| match ten {
            "WEB2API_DATA" => Some(m.goc.join("data").to_string_lossy().into_owned()),
            "GROK_CLI_BIN" => Some(m.goc.join("bin/grok").to_string_lossy().into_owned()),
            "WEB2API_ADMIN_KEY" => Some(KHOA_QT.into()),
            "WEB2API_KHOA_CHINH" => Some(KHOA_CHINH.into()),
            "WEB2API_TEST_CHO_PHEP_LOOPBACK" => Some("1".into()),
            _ => None,
        });
        if let Some(giay) = han {
            ch.phan_hoi_toi_da_giay = giay;
        }
        let state = AppState::moi(ch).expect("AppState");
        m.app = tao_router(state.clone());
        (m, state)
    }
}

fn tam_dung_grok(state: &AppState, email: &[&str]) {
    state.nha_cung_cap.dat_tam_dung(std::collections::BTreeMap::from([(
        "grok-cli".to_string(),
        email.iter().map(|e| e.to_lowercase()).collect(),
    )]));
}

#[tokio::test(flavor = "multi_thread")]
async fn tam_dung_grok_khong_mo_cli_va_bo_dung_chat_duoc_ngay() {
    let (m, state) = May::moi_kiem_tam_dung();
    let (ten_a, ten_b) = ("grokdunga", "grokdungb");
    let (a, b) = (format!("{ten_a}@example.com"), format!("{ten_b}@example.com"));
    tokio::time::timeout(Duration::from_secs(2), async {
        m.them(ten_a).await;
        m.them(ten_b).await;
    }).await.expect("liên kết hai tài khoản");

    // Liên kết xong còn lượt hỏi danh sách model chạy nền bằng tài khoản đầu: chờ sổ yên rồi mới lấy mốc.
    let mut yen = m.so().len();
    loop {
        tokio::time::sleep(Duration::from_millis(400)).await;
        let gio = m.so().len();
        if gio == yen {
            break;
        }
        yen = gio;
    }
    tam_dung_grok(&state, &[&a]);
    let truoc = m.so().len();
    for _ in 0..2 {
        let (ma, v) = m.chat().await;
        assert_eq!(ma, 200, "{v}");
        assert_eq!(v["choices"][0]["message"]["content"], format!("chào {ten_b}"));
    }
    let so = m.so();
    let moi = &so[truoc..];
    assert!(moi.iter().any(|x| x["tk_mo"] == ten_b));
    assert_eq!(moi.iter().filter(|x| x["hoi"].is_array()).count(), 2);
    for x in moi {
        if x.get("tk_mo").is_some() {
            assert_eq!(x["tk_mo"], ten_b, "{x}");
        }
        if x.get("tk").is_some() {
            assert_eq!(x["tk"], ten_b, "{x}");
        }
    }

    tam_dung_grok(&state, &[&a, &b]);
    let truoc = m.so();
    let (ma, v) = m.chat().await;
    assert_eq!((ma, &v["error"]["code"]), (503, &json!("accounts_paused")), "{v}");
    assert_eq!(m.so(), truoc, "không được chạy thêm lệnh CLI");

    tam_dung_grok(&state, &[]);
    let (ma, v) = m.chat().await;
    assert_eq!(ma, 200, "{v}");
    assert!(m.so()[truoc.len()..].iter().any(|x| x["hoi"].is_array()));
    let n = state.nha_cung_cap.tat_ca().into_iter().find(|n| n.id() == "grok-cli").expect("Grok CLI");
    assert!(n.phien_hong().is_empty());
    assert!(n.nghi(&a).is_empty() && n.nghi(&b).is_empty());

    tam_dung_grok(&state, &[&b]);
    let truoc = m.so().len();
    let (ma, v) = m.chat().await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(v["choices"][0]["message"]["content"], format!("chào {ten_a}"));
    assert!(m.so()[truoc..].iter().any(|x| x["tk"] == ten_a));
}

#[tokio::test(flavor = "multi_thread")]
async fn model_rong_thi_hoi_lai_co_nghi_tang_dan_va_nhan_model_khi_co() {
    let (m, state) = May::moi_kiem_tam_dung();
    let n = state.nha_cung_cap.tat_ca().into_iter().find(|n| n.id() == "grok-cli").expect("Grok CLI");
    let rong = m.goc.join("bin/model-rong");
    fs::write(&rong, "").expect("kịch bản");
    tokio::time::timeout(Duration::from_secs(3), async {
        m.them("modelrong").await;
        while !m.so().iter().any(|x| x["model_rong"].is_number()) {
            assert!(n.danh_sach_models().is_empty());
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        // Xem liên tục cũng không được bỏ qua quãng nghỉ của lượt nền.
        // Cửa sổ hai giây neo vào mốc CLI mở phiên đầu, không neo vào lúc test đọc thấy log.
        let luc_dau = m.so().iter().filter_map(|x| x["model_rong"].as_f64()).next().expect("mốc đầu");
        let den = tokio::time::Instant::now() + Duration::from_secs(2);
        while tokio::time::Instant::now() < den {
            assert!(n.danh_sach_models().is_empty());
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let so = m.so();
        let mo = so.iter().filter(|x| x["phien"].is_object()).count();
        let luc: Vec<_> = so.iter().filter_map(|x| x["model_rong"].as_f64())
            .filter(|t| *t < luc_dau + 2.0).collect();
        assert_eq!(luc.len(), 3, "số phiên trong hai giây từ phiên đầu: {luc:?}");
        assert!(luc[1] - luc[0] >= 0.29, "hỏi lại ngay: {luc:?}");
        assert!(luc[2] - luc[1] >= 0.59, "không tăng quãng nghỉ: {luc:?}");

        fs::remove_file(&rong).expect("đã có model");
        // Không gọi API để kích lượt mới trong lúc chờ CLI mở lại.
        while m.so().iter().filter(|x| x["phien"].is_object()).count() == mo {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        while !n.danh_sach_models().iter().any(|x| x.id == "grok-cli/grok-4.7") {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(m.so().iter().filter(|x| x["phien"].is_object()).count(), mo + 1);
    }).await.expect("phải tự hỏi lại và nhận model");
}

#[tokio::test(flavor = "multi_thread")]
async fn tam_dung_trong_luc_nghi_hoi_model_thi_khong_mo_lai_phien() {
    let (m, state) = May::moi_kiem_tam_dung();
    let n = state.nha_cung_cap.tat_ca().into_iter().find(|n| n.id() == "grok-cli").expect("Grok CLI");
    let ten = "modelrongdung";
    let email = format!("{ten}@example.com");
    let rong = m.goc.join("bin/model-rong");
    fs::write(&rong, "").expect("kịch bản");
    // CLI giữ phiên đầu lại một lúc để test đặt tạm dừng chắc chắn trước khi lượt nền nghỉ xong.
    fs::write(m.goc.join("bin/model-rong-cho"), "").expect("kịch bản chờ");
    tokio::time::timeout(Duration::from_secs(5), async {
        m.them(ten).await;
        while !m.so().iter().any(|x| x["model_rong"].is_number()) {
            assert!(n.danh_sach_models().is_empty());
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        tam_dung_grok(&state, &[&email]);
        fs::remove_file(&rong).expect("đã có model");
        // Qua cả lúc CLI trả rỗng lẫn quãng nghỉ 300 ms sau đó.
        for _ in 0..40 {
            assert!(n.danh_sach_models().is_empty());
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        assert_eq!(m.so().iter().filter(|x| x["phien"].is_object()).count(), 1);

        tam_dung_grok(&state, &[]);
        while !n.danh_sach_models().iter().any(|x| x.id == "grok-cli/grok-4.7") {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(m.so().iter().filter(|x| x["phien"].is_object()).count(), 2);
    }).await.expect("bỏ dừng phải hỏi được model");
}

#[tokio::test(flavor = "multi_thread")]
async fn lien_ket_tai_khoan_moi_thi_model_cua_no_hien_ngay_ben_danh_sach_cu() {
    let (m, state) = May::moi_kiem_tam_dung();
    m.them("modelcu").await;
    let n = state.nha_cung_cap.tat_ca().into_iter().find(|n| n.id() == "grok-cli").expect("Grok CLI");
    let cho_model = async |cho: &[&str]| {
        let mut ds: Vec<String> = Vec::new();
        for _ in 0..60 {
            ds = n.danh_sach_models().into_iter().map(|m| m.id).collect();
            if ds == cho {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("chờ {cho:?}, thấy {ds:?}");
    };
    cho_model(&["grok-cli/grok-4.7"]).await;
    m.them("modelmoi").await;
    cho_model(&["grok-cli/grok-4.7", "grok-cli/grok-moi"]).await;
    tam_dung_grok(&state, &["modelcu@example.com"]);
    cho_model(&["grok-cli/grok-moi"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn tam_dung_grok_khi_cho_duyet_khong_nhan_phien_moi() {
    let (m, state) = May::moi_kiem_tam_dung();
    let email = format!("{}@example.com", "grokdungchoduyet");
    let id = m.luu_tk(&email).await;
    let n = state.nha_cung_cap.tat_ca().into_iter().find(|n| n.id() == "grok-cli").expect("Grok CLI");
    let lk = n.lien_ket().expect("liên kết");
    let duong = format!("/api/tai-khoan/da-luu/{id}/lien-ket-codex");
    let xong = format!("{duong}/hoan-tat");
    let (ma, v) = m.api(Method::POST, &duong, json!({})).await;
    assert_eq!((ma, &v["ma_thiet_bi"]), (200, &json!("ABCD-1234")), "{v}");
    let (ma, v) = m.api(Method::POST, &xong, json!({})).await;
    assert_eq!((ma, &v["dang_cho"]), (200, &json!(true)), "{v}");

    tam_dung_grok(&state, &[&email]);
    let kho = m.goc.join("data/bi_mat/mo-dun/grok-cli");
    let doc_tep = || match fs::read(kho.join("tai_khoan.json")) {
        Ok(b) => Some(b),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => panic!("không đọc được kho: {e}"),
    };
    let truoc = doc_tep();
    assert_eq!(lk.dung_duoc(&email), None);
    let (ma, ds) = m.api(Method::GET, "/api/tai-khoan/da-luu", Value::Null).await;
    assert_eq!(ma, 200, "{ds}");
    assert_eq!(ds["tai_khoan"].as_array().expect("danh sách").len(), 1);

    // Chỉ duyệt sau khi đã dừng.
    fs::write(m.goc.join("bin/duyet.tam"), &email).expect("duyệt");
    fs::rename(m.goc.join("bin/duyet.tam"), m.goc.join("bin/duyet")).expect("duyệt");
    let v = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let (ma, v) = m.api(Method::POST, &xong, json!({})).await;
            assert_eq!(ma, 200, "{v}");
            if v["dang_cho"] != true {
                break v;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }).await.expect("phải kết thúc lượt đang chờ");
    assert_eq!(v["thanh_cong"], false, "{v}");
    assert_ne!(v["ma_loi"], "email_khong_khop", "{v}");
    assert_eq!(doc_tep(), truoc, "không ghi phiên mới");

    tam_dung_grok(&state, &[]);
    assert_eq!(lk.dung_duoc(&email), None);
    assert_eq!(m.duong(&id).await["trang_thai"], "chua_lien_ket");
    let (ma, sau) = m.api(Method::GET, "/api/tai-khoan/da-luu", Value::Null).await;
    assert_eq!(ma, 200, "{sau}");
    assert_eq!(sau["tai_khoan"], ds["tai_khoan"]);
    assert_eq!(doc_tep(), truoc);
    assert_ne!(m.chat().await.0, 200);
    assert!(!m.so().iter().any(|x| x["hoi"].is_array()));
}

#[tokio::test(flavor = "multi_thread")]
async fn phien_web_chan_truy_cap_trai_phep() {
    let m = May::moi();
    let id = m.luu_tk("thu-quyen@example.invalid").await;
    let duong = format!("/api/tai-khoan/da-luu/{id}/phien-web");
    let la = "/api/tai-khoan/da-luu/tk-0000000000000000/phien-web";
    for pt in [Method::PUT, Method::DELETE] {
        for (khoa, ma) in [(None, 401), (Some(KHOA_KHACH), 403)] {
            assert_eq!(m.goi(pt.clone(), &duong, khoa, json!({})).await.0, ma);
        }
        assert_eq!(m.goi(pt, la, Some(KHOA_QT), json!({})).await.0, 404);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn chi_noi_cli_thi_cua_web_chua_co_phien() {
    let (m, state) = May::moi_kiem_tam_dung();
    let id = m.them("thucliweb").await;
    let n = state.nha_cung_cap.tat_ca().into_iter().find(|n| n.id() == "grok-web").expect("Grok Web");
    let (ma, v) = m.api(Method::GET, "/api/tai-khoan/duong-dung", Value::Null).await;
    assert_eq!(ma, 200);
    let tk = v["tai_khoan"].as_array().expect("tài khoản").iter().find(|t| t["id"] == id).expect("đúng tài khoản");
    let ds = tk["duong"].as_array().expect("đường");
    let web: Vec<_> = ds.iter().filter(|d| d["dich"] == "web").collect();
    assert_eq!(web.len(), 1);
    assert_eq!(web[0], &json!({
        "dich": "web",
        "ten": n.ten(),
        "dan_phien": true,
        "trang_thai": "chua_co_phien",
        "moc_hoi_lai": 0,
        "han_muc": null,
    }));
    assert_eq!(tk["dang_dung_duong"], "cli");
    assert!(ds.iter().any(|d| d["dich"] == "cli" && d["trang_thai"] == "san_sang"));
    let (ma, v) = m.api(Method::GET, "/v1/models", Value::Null).await;
    assert_eq!(ma, 200);
    assert!(!v["data"].as_array().expect("model").iter().any(|m| m["id"] == "grok/imagine"));
}

#[tokio::test(flavor = "multi_thread")]
async fn ten_duong_cli_lay_tu_nha_cung_cap() {
    let (m, state) = May::moi_kiem_tam_dung();
    let id = m.luu_tk("thu-ten-duong@example.invalid").await;
    let n = state.nha_cung_cap.tat_ca().into_iter().find(|n| n.id() == "grok-cli").expect("Grok CLI");
    let d = m.duong(&id).await;
    assert_eq!(d["ten"].as_str(), Some(n.ten()));
}

#[tokio::test(flavor = "multi_thread")]
async fn lien_ket_roi_chat_ngay_khong_cong_cu_khong_lo_moi_truong() {
    let m = May::moi();
    let id = m.luu_tk("An@Example.com").await;
    let d = m.duong(&id).await;
    assert_eq!((d["trang_thai"].as_str(), d["lien_ket"].as_str()), (Some("chua_lien_ket"), Some("Grok CLI")), "{d}");
    assert_ne!(m.chat().await.0, 200, "chưa liên kết thì chưa chạy");
    let lk = format!("/api/tai-khoan/da-luu/{id}/lien-ket-codex");
    for (khoa, ma) in [(None, 401), (Some(KHOA_KHACH), 403)] {
        assert_eq!(m.goi(Method::POST, &lk, khoa, json!({})).await.0, ma);
    }
    assert_eq!(m.goi(Method::POST, &lk.replace(&id, "tk-0000000000000000"), Some(KHOA_QT), json!({})).await.0, 404);

    assert_eq!(m.lien_ket(&id, "an@example.com").await["thanh_cong"], true);
    let (ma, v) = m.chat().await;
    assert_eq!((ma, v["choices"][0]["message"]["content"].as_str(), v["usage"]["total_tokens"].as_u64()), (200, Some("chào an"), Some(507)), "{v}");
    let (_, t) = m.goi(Method::POST, "/v1/chat/completions", Some(KHOA_KHACH),
        json!({"model": "grok-cli/grok-4.7", "stream": true, "messages": [{"role": "user", "content": "hỏi"}]})).await;
    assert!(t.contains("\"content\":\"an\"") && !t.contains("NGHI") && t.ends_with("data: [DONE]\n\n"), "{t}");

    let so = m.so();
    let mo = so.iter().find(|x| x["env"].is_array()).expect("có lượt chạy");
    let env: Vec<&str> = mo["env"].as_array().expect("env").iter().filter_map(Value::as_str).collect();
    let duoc = ["PATH", "LANG", "TZ", "HOME", "GROK_HOME", "GROK_AUTH_PATH", "SSL_CERT_FILE", "SSL_CERT_DIR", "HTTPS_PROXY", "NO_PROXY", "LC_CTYPE", "PWD"];
    assert!(env.iter().all(|e| duoc.contains(e)), "{env:?}");
    let con_tam = || so.iter().filter_map(|x| x["cwd"].as_str()).any(|c| std::path::Path::new(c).exists());
    for _ in 0..50 {
        if !con_tam() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(!con_tam(), "thư mục tạm phải được xoá");
    let phien = so.iter().find(|x| x["phien"].is_object()).expect("phiên")["phien"].clone();
    assert_eq!((&phien["mcpServers"], &phien["_meta"]["agentProfile"]["disallowedTools"][0]), (&json!([]), &json!("todo_write")));

    // Sổ tài khoản không chứa email dạng rõ; phiên CLI chỉ chủ tiến trình đọc được.
    let kho = m.goc.join("data/bi_mat/mo-dun/grok-cli");
    assert!(!String::from_utf8_lossy(&fs::read(kho.join("tai_khoan.json")).expect("kho")).contains("example.com"));
    let phien: Vec<_> = fs::read_dir(&kho).expect("kho").flatten().filter(|e| e.path().is_dir()).collect();
    assert_eq!(phien.len(), 1, "chỗ chờ đăng nhập phải dọn");
    assert_eq!(phien[0].metadata().expect("quyền").permissions().mode() & 0o777, 0o700);

    // Hạn mức: gói và mốc làm mới lấy từ xAI, phần trăm không có thì để trống, số đã dùng do w2a đếm.
    let mut h = Value::Null;
    for _ in 0..50 {
        h = m.duong(&id).await["han_muc"].clone();
        if h["luot"] == 2 { break }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!((&h["goi"], &h["het"], &h["da_dung_pct"], &h["luot"], &h["token"]), (&json!("Free"), &json!(false), &Value::Null, &json!(2), &json!(1014)), "{h}");
    assert!(h["hoi_luc"].as_u64().is_some_and(|x| x > 4_000_000_000), "{h}");

    // Khởi động lại vẫn dùng được; xoá tài khoản thì phiên mất khỏi đĩa.
    let m2 = May { goc: m.goc.clone(), app: May::mo(&m.goc) };
    assert_eq!(m2.chat().await.0, 200);
    assert_eq!(m2.api(Method::DELETE, &format!("/api/tai-khoan/da-luu/{id}"), Value::Null).await.0, 200);
    assert!(fs::read_dir(&kho).expect("kho").flatten().all(|e| !e.path().is_dir()));
    assert_ne!(m2.chat().await.0, 200);
    std::mem::forget(m2);
}

#[tokio::test(flavor = "multi_thread")]
async fn muc_suy_nghi_cong_bo_deu_toi_dung_cli() {
    let m = May::moi();
    let id = m.luu_tk("muc@example.com").await;
    assert_eq!(m.lien_ket(&id, "muc@example.com").await["thanh_cong"], true);
    let (_, v) = m.api(Method::GET, "/v1/models", Value::Null).await;
    let model = v["data"].as_array().expect("model").iter().find(|x| x["id"] == "grok-cli/grok-4.7").expect("model Grok").clone();
    let cac_muc: Vec<&str> = model["muc"].as_array().expect("có mức").iter().filter_map(Value::as_str).collect();
    assert!(cac_muc.len() > 1, "{model}");
    for muc in cac_muc {
        let truoc = m.so().len();
        let (ma, v) = m.api(Method::POST, "/v1/chat/completions",
            json!({"model": "grok-cli/grok-4.7", "reasoning_effort": muc, "messages": [{"role": "user", "content": "hỏi"}]})).await;
        assert_eq!(ma, 200, "{v}");
        assert!(m.so()[truoc..].iter().any(|x| x["args"].as_array().is_some_and(|a| a.iter().any(|t| t == muc))), "CLI phải nhận đúng mức {muc}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn dang_nhap_tu_dong_hong_roi_nguoi_tu_lien_ket_thi_tai_khoan_bao_xanh() {
    let m = May::moi();
    let id = m.luu_tk("cuong@example.com").await;
    m.api(Method::POST, &format!("/api/tai-khoan/da-luu/{id}/dang-nhap"), json!({"module_id": "grok-web"})).await;
    let trang_thai = async || {
        let (_, v) = m.api(Method::GET, "/api/tai-khoan/da-luu", Value::Null).await;
        v["tai_khoan"][0]["dang_nhap"]["trang_thai"].as_str().unwrap_or("").to_owned()
    };
    assert!(["loi", "can_xu_ly"].contains(&trang_thai().await.as_str()), "chưa có dịch vụ đăng nhập thì phải hỏng");
    assert_eq!(m.lien_ket(&id, "cuong@example.com").await["thanh_cong"], true);
    assert_eq!(trang_thai().await, "ok");
}

#[tokio::test(flavor = "multi_thread")]
async fn het_luot_hoac_bi_thu_hoi_thi_doi_tai_khoan() {
    let m = May::moi();
    let (het, chet, mang) = (m.them("het").await, m.them("chet").await, m.them("mang").await);
    let (ma, v) = m.chat().await;
    assert_eq!((ma, v["error"]["code"].as_str()), (429, Some("rate_limit_exceeded")), "{v}");
    assert!(!v.to_string().contains("example.com"), "không lộ email: {v}");
    let d = m.duong(&het).await;
    assert_eq!((&d["trang_thai"], &d["han_muc"]["het"]), (&json!("san_sang"), &json!(true)), "{d}");
    assert_eq!(m.duong(&chet).await["trang_thai"], "can_dang_nhap_lai");
    assert_eq!(m.duong(&mang).await["trang_thai"], "san_sang", "mất mạng lúc gia hạn không phải là mất phiên");

    // Ba tài khoản đầu hỏng thì tài khoản dự trữ thêm vào là chạy ngay, không phải xoá cái nào.
    m.them("tot").await;
    let (ma, v) = m.chat().await;
    assert_eq!((ma, v["choices"][0]["message"]["content"].as_str()), (200, Some("chào tot")), "{v}");
}

#[tokio::test(flavor = "multi_thread")]
async fn khong_stream_dut_giua_cau_thi_thu_lai_tron_cau() {
    let m = May::moi();
    m.them("thumot").await;
    m.them("thuhai").await;
    fs::write(m.goc.join("bin/giua-cau"), "dut").expect("kịch bản");
    let (ma, v) = m.chat().await;
    assert_eq!(ma, 200, "{v}");
    let so = m.so();
    let hoi: Vec<_> = so.iter().filter(|x| x["hoi"].is_array()).collect();
    assert_eq!(hoi.len(), 2);
    assert_ne!(hoi[0]["tk"], hoi[1]["tk"]);
    assert_eq!(hoi[0]["hoi"], hoi[1]["hoi"]);
    let sau = hoi[1]["tk"].as_str().expect("tài khoản sau");
    assert_eq!(v["choices"][0]["message"]["content"], format!("chào {sau}"), "{v}");
    assert_eq!(v["usage"]["total_tokens"], 507);
}

#[tokio::test(flavor = "multi_thread")]
async fn khong_stream_treo_truoc_chu_hoac_giua_cau_van_con_han_doi_tai_khoan() {
    for (tep, kich_ban) in [("treo-truoc-chu", ""), ("giua-cau", "treo")] {
        let mut m = May::moi();
        m.app = May::mo_voi_han(&m.goc, Some(3));
        m.them("thumot").await;
        m.them("thuhai").await;
        fs::write(m.goc.join("bin").join(tep), kich_ban).expect("kịch bản");
        let (ma, v) = tokio::time::timeout(Duration::from_secs(4), m.chat()).await.expect("quá hạn chung");
        assert_eq!(ma, 200, "{tep}: {v}");
        let so = m.so();
        let hoi: Vec<_> = so.iter().filter(|x| x["hoi"].is_array()).collect();
        assert_eq!(hoi.len(), 2);
        assert_ne!(hoi[0]["tk"], hoi[1]["tk"]);
        let sau = hoi[1]["tk"].as_str().expect("tài khoản sau");
        assert_eq!(v["choices"][0]["message"]["content"], format!("chào {sau}"), "{v}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn khong_stream_khong_bo_cau_cham_con_trong_han() {
    let mut m = May::moi();
    m.app = May::mo_voi_han(&m.goc, Some(3));
    m.them("thumot").await;
    m.them("thuhai").await;
    fs::write(m.goc.join("bin/giua-cau"), "cham\ndut").expect("kịch bản");
    let (ma, v) = tokio::time::timeout(Duration::from_secs(4), m.chat()).await.expect("quá hạn chung");
    assert_eq!(ma, 200, "{v}");
    let so = m.so();
    let dau = so.iter().find(|x| x["hoi"].is_array()).expect("lời nhắn đầu")["tk"].as_str().expect("tài khoản đầu");
    assert_eq!(v["choices"][0]["message"]["content"], format!("chào {dau}"), "{v}");
    assert_eq!(v["usage"]["total_tokens"], 507);
}

#[tokio::test(flavor = "multi_thread")]
async fn khong_stream_ca_hai_luot_co_so_dung_thi_moi_luot_chi_tinh_mot_lan() {
    let (m, state) = May::moi_voi_trang_thai(Some(3));
    m.them("thumot").await;
    m.them("thuhai").await;
    let n = state.nha_cung_cap.tat_ca().into_iter().find(|n| n.id() == "grok-cli").expect("Grok CLI");
    let lk = n.lien_ket().expect("liên kết");
    fs::write(m.goc.join("bin/cham-truoc-chu"), "").expect("kịch bản");
    let (ma, v) = m.chat().await;
    assert_eq!(ma, 200, "{v}");
    let hoi: Vec<_> = m.so().into_iter().filter(|x| x["hoi"].is_array()).collect();
    assert_eq!(hoi.len(), 2);
    assert_ne!(hoi[0]["tk"], hoi[1]["tk"]);
    let sau = hoi[1]["tk"].as_str().expect("tài khoản sau");
    assert_eq!(v["choices"][0]["message"]["content"], format!("chào {sau}"));
    assert_eq!(v["usage"]["total_tokens"], 507);
    for x in hoi {
        let email = format!("{}@example.com", x["tk"].as_str().expect("tài khoản"));
        let muc = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                if let Some(muc) = lk.han_muc(&email) && muc["luot"].as_u64().is_some_and(|so| so > 0) {
                    break muc;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }).await.expect("chưa ghi số dùng");
        assert_eq!(muc["luot"], 1);
        assert_eq!(muc["token"], 507);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn khong_stream_treo_mo_phien_van_thu_tai_khoan_ke() {
    let (m, state) = May::moi_voi_trang_thai(Some(3));
    m.them("thumot").await;
    m.them("thuhai").await;
    // Chờ phiên đọc model chạy nền qua bước mở phiên trước khi gây treo.
    let n = state.nha_cung_cap.tat_ca().into_iter().find(|n| n.id() == "grok-cli").expect("Grok CLI");
    tokio::time::timeout(Duration::from_secs(2), async {
        while n.danh_sach_models().is_empty() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }).await.expect("chưa đọc được danh sách model");
    fs::write(m.goc.join("bin/treo-mo-phien"), "").expect("kịch bản");
    let (ma, v) = tokio::time::timeout(Duration::from_secs(4), m.chat()).await.expect("quá hạn chung");
    assert_eq!(ma, 200, "{v}");
    let so = m.so();
    let treo = so.iter().find_map(|x| x["treo_mo"].as_str()).expect("phiên bị treo");
    let hoi: Vec<_> = so.iter().filter(|x| x["hoi"].is_array()).collect();
    assert_eq!(hoi.len(), 1);
    let sau = hoi[0]["tk"].as_str().expect("tài khoản sau");
    assert_ne!(treo, sau);
    assert_eq!(v["choices"][0]["message"]["content"], format!("chào {sau}"), "{v}");
}

#[tokio::test(flavor = "multi_thread")]
async fn het_luot_giua_luong_con_tai_khoan_thi_thu_lai_ngay() {
    let m = May::moi();
    m.them("thumot").await;
    m.them("thuhai").await;
    fs::write(m.goc.join("bin/giua-cau"), "429").expect("kịch bản");
    let than = json!({"model": "grok-cli/grok-4.7", "stream": true, "messages": [{"role": "user", "content": "hỏi"}]});
    let (ma, t) = m.goi(Method::POST, "/v1/chat/completions", Some(KHOA_QT), than).await;
    assert_eq!(ma, 200, "{t}");
    assert!(t.contains("lượt này hỏng, hãy thử lại"), "{t}");
    assert!(!t.contains("Không còn tài khoản"), "{t}");
    assert_eq!(m.so().iter().filter(|x| x["hoi"].is_array()).count(), 1);
    let (ma, v) = m.chat().await;
    assert_eq!(ma, 200, "{v}");
    let hoi: Vec<_> = m.so().into_iter().filter(|x| x["hoi"].is_array()).collect();
    assert_eq!(hoi.len(), 2);
    assert_ne!(hoi[0]["tk"], hoi[1]["tk"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn gom_luong_het_luot_con_tai_khoan_thi_khong_bat_cho() {
    let (m, state) = May::moi_voi_trang_thai(Some(3));
    m.them("thumot").await;
    m.them("thuhai").await;
    let n = state.nha_cung_cap.tat_ca().into_iter().find(|n| n.id() == "grok-cli").expect("Grok CLI");
    fs::write(m.goc.join("bin/giua-cau"), "429").expect("kịch bản");
    let than = json!({"model": "grok-cli/grok-4.7", "stream": true, "messages": [{"role": "user", "content": "hỏi"}]});
    let l = n.chat(&than, true).await.err().expect("phải báo lỗi giữa luồng");
    assert!(!l.tieu_de.iter().any(|(ten, _)| ten.eq_ignore_ascii_case("Retry-After")));
    assert_eq!(m.so().iter().filter(|x| x["hoi"].is_array()).count(), 1);
    let (ma, v) = m.chat().await;
    assert_eq!(ma, 200, "{v}");
    let hoi: Vec<_> = m.so().into_iter().filter(|x| x["hoi"].is_array()).collect();
    assert_eq!(hoi.len(), 2);
    assert_ne!(hoi[0]["tk"], hoi[1]["tk"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn khong_stream_tai_khoan_du_phong_ban_khong_che_loi_phien_truoc() {
    let (m, state) = May::moi_voi_trang_thai(Some(2));
    m.them("thumot").await;
    m.them("thuhai").await;
    let n = state.nha_cung_cap.tat_ca().into_iter().find(|n| n.id() == "grok-cli").expect("Grok CLI");
    let than = json!({"model": "grok-cli/grok-4.7", "stream": true, "messages": [{"role": "user", "content": "hỏi"}]});
    // Giữ luồng chưa đọc để tài khoản này chưa nhả khoá.
    let Ok(luong) = n.chat_luong(&than).await else { panic!("không mở được luồng") };
    fs::write(m.goc.join("bin/giua-cau"), "500").expect("kịch bản");
    let (ma, v) = tokio::time::timeout(Duration::from_secs(3), m.chat()).await.expect("quá hạn chung");
    drop(luong);
    assert_eq!((ma, v["error"]["code"].as_str()), (502, Some("upstream_error")), "{v}");
    let so = m.so();
    let hoi: Vec<_> = so.iter().filter(|x| x["hoi"].is_array()).collect();
    assert_eq!(hoi.len(), 2);
    assert_ne!(hoi[0]["tk"], hoi[1]["tk"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn khong_stream_dang_tra_them_chu_thi_khong_gui_lai() {
    let mut m = May::moi();
    m.app = May::mo_voi_han(&m.goc, Some(4));
    m.them("thumot").await;
    m.them("thuhai").await;
    fs::write(m.goc.join("bin/giua-cau"), "tra-dan").expect("kịch bản");
    let (ma, v) = m.chat().await;
    assert_eq!(ma, 200, "{v}");
    let hoi: Vec<_> = m.so().into_iter().filter(|x| x["hoi"].is_array()).collect();
    assert_eq!(hoi.len(), 1, "đang trả thêm chữ mà vẫn gửi lại câu hỏi");
    let dau = hoi[0]["tk"].as_str().expect("tài khoản đầu");
    assert_eq!(v["choices"][0]["message"]["content"], format!("chào {dau}......"));
    assert_eq!(v["usage"]["total_tokens"], 507);
}

#[tokio::test(flavor = "multi_thread")]
async fn khong_stream_ca_hai_treo_khong_nhan_han_theo_tai_khoan() {
    let mut m = May::moi();
    m.app = May::mo_voi_han(&m.goc, Some(3));
    m.them("thumot").await;
    m.them("thuhai").await;
    fs::write(m.goc.join("bin/giua-cau"), "treo\ntreo").expect("kịch bản");
    let (ma, v) = tokio::time::timeout(Duration::from_secs(4), m.chat()).await.expect("quá hạn chung");
    assert_eq!((ma, v["error"]["code"].as_str()), (504, Some("timeout")), "{v}");
    let so = m.so();
    let hoi: Vec<_> = so.iter().filter(|x| x["hoi"].is_array()).collect();
    assert_eq!(hoi.len(), 2);
    assert_ne!(hoi[0]["tk"], hoi[1]["tk"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn tai_khoan_dau_het_luot_tai_khoan_sau_treo_thi_bao_het_gio() {
    let mut m = May::moi();
    m.app = May::mo_voi_han(&m.goc, Some(3));
    m.them("thumot").await;
    m.them("thuhai").await;
    fs::write(m.goc.join("bin/giua-cau"), "429\ntreo").expect("kịch bản");
    let (ma, v) = tokio::time::timeout(Duration::from_secs(5), m.chat()).await.expect("quá hạn chung");
    assert_eq!((ma, v["error"]["code"].as_str()), (504, Some("timeout")), "{v}");
}

#[tokio::test(flavor = "multi_thread")]
async fn tai_khoan_khac_tra_loi_xong_thi_nha_ngay_tai_khoan_dang_mo_do() {
    let (m, state) = May::moi_voi_trang_thai(Some(4));
    m.them("thumot").await;
    m.them("thuhai").await;
    fs::write(m.goc.join("bin/treo-mo-phien"), "").expect("kịch bản");
    let (ma, v) = m.chat().await;
    assert_eq!(ma, 200, "{v}");
    assert!(m.so().iter().any(|x| x["treo_mo"].is_string()), "tài khoản đầu phải treo lúc mở phiên");
    // Giữ một tài khoản bằng luồng chưa đọc: lượt kế chỉ chạy ngay được khi tài khoản treo đã nhả khoá.
    let n = state.nha_cung_cap.tat_ca().into_iter().find(|n| n.id() == "grok-cli").expect("Grok CLI");
    let than = json!({"model": "grok-cli/grok-4.7", "stream": true, "messages": [{"role": "user", "content": "hỏi"}]});
    let Ok(luong) = n.chat_luong(&than).await else { panic!("không mở được luồng") };
    let (ma, v) = tokio::time::timeout(Duration::from_millis(2500), m.chat()).await.expect("tài khoản treo chưa nhả");
    drop(luong);
    assert_eq!(ma, 200, "{v}");
}

#[tokio::test(flavor = "multi_thread")]
async fn gom_tron_dang_stream_con_chu_thi_khong_cat_giua_chung() {
    let (m, state) = May::moi_voi_trang_thai(Some(2));
    m.them("thumot").await;
    let n = state.nha_cung_cap.tat_ca().into_iter().find(|n| n.id() == "grok-cli").expect("Grok CLI");
    let than = json!({"model": "grok-cli/grok-4.7", "stream": true, "messages": [{"role": "user", "content": "hỏi"}]});
    // Chữ về đều trong 3 giây, dài hơn hạn 2 giây.
    fs::write(m.goc.join("bin/giua-cau"), "tra-dan").expect("kịch bản");
    assert!(n.chat(&than, true).await.is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn stream_het_luot_giua_cau_con_tai_khoan_cung_model_thi_thu_lai_ngay() {
    let (m, state) = May::moi_voi_trang_thai(Some(3));
    m.them("thumot").await;
    m.them("thuhai").await;
    let n = state.nha_cung_cap.tat_ca().into_iter().find(|n| n.id() == "grok-cli").expect("Grok CLI");
    let than = json!({"model": "grok-cli/grok-4.7", "stream": true, "messages": [{"role": "user", "content": "hỏi"}]});
    fs::write(m.goc.join("bin/giua-cau"), "429").expect("kịch bản");
    let Err(e) = n.chat(&than, true).await else { panic!("phải báo lỗi giữa luồng") };
    assert!(!e.tieu_de.iter().any(|(ten, _)| ten.eq_ignore_ascii_case("Retry-After")));
    let (ma, v) = m.chat().await;
    assert_eq!(ma, 200, "{v}");
    let hoi: Vec<_> = m.so().into_iter().filter(|x| x["hoi"].is_array()).collect();
    assert_eq!(hoi.len(), 2);
    assert_ne!(hoi[0]["tk"], hoi[1]["tk"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn khong_stream_loi_giua_cau_cli_con_song_van_doi_tai_khoan() {
    for loi in ["429", "500"] {
        let m = May::moi();
        let mot = m.them("thumot").await;
        let hai = m.them("thuhai").await;
        fs::write(m.goc.join("bin/giua-cau"), loi).expect("kịch bản");
        let (ma, v) = m.chat().await;
        assert_eq!(ma, 200, "lỗi {loi}: {v}");
        let so = m.so();
        let hoi: Vec<_> = so.iter().filter(|x| x["hoi"].is_array()).collect();
        assert_eq!(hoi.len(), 2);
        assert_ne!(hoi[0]["tk"], hoi[1]["tk"]);
        assert_eq!(hoi[0]["hoi"], hoi[1]["hoi"]);
        let sau = hoi[1]["tk"].as_str().expect("tài khoản sau");
        assert_eq!(v["choices"][0]["message"]["content"], format!("chào {sau}"), "{v}");
        if loi == "429" {
            let truoc = if hoi[0]["tk"] == "thumot" { &mot } else { &hai };
            assert_eq!(m.duong(truoc).await["han_muc"]["het"], true);
            let (ma, v) = m.chat().await;
            assert_eq!(ma, 200, "{v}");
            assert_eq!(v["choices"][0]["message"]["content"], format!("chào {sau}"), "{v}");
            let so = m.so();
            let hoi: Vec<_> = so.iter().filter(|x| x["hoi"].is_array()).collect();
            assert_eq!(hoi.len(), 3);
            assert_eq!(hoi[2]["tk"], sau);
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn chat_stream_loi_may_chu_giua_cau_giu_loi_goc() {
    let (m, state) = May::moi_kiem_tam_dung();
    m.them("thumot").await;
    m.them("thuhai").await;
    fs::write(m.goc.join("bin/giua-cau"), "500").expect("kịch bản");
    let n = state.nha_cung_cap.tat_ca().into_iter().find(|n| n.id() == "grok-cli").expect("Grok CLI");
    let than = json!({"model": "grok-cli/grok-4.7", "stream": true, "messages": [{"role": "user", "content": "hỏi"}]});
    let Err(e) = n.chat(&than, true).await else { panic!("phải trả lỗi giữa câu") };
    assert_eq!(e.code.as_deref(), Some("upstream_error"));
    assert_eq!(m.so().iter().filter(|x| x["hoi"].is_array()).count(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn khong_stream_het_luot_roi_dut_giu_loi_tien_trinh() {
    let (m, state) = May::moi_kiem_tam_dung();
    m.them("thumot").await;
    m.them("thuhai").await;
    fs::write(m.goc.join("bin/giua-cau"), "429\ndut").expect("kịch bản");
    let n = state.nha_cung_cap.tat_ca().into_iter().find(|n| n.id() == "grok-cli").expect("Grok CLI");
    let than = json!({"model": "grok-cli/grok-4.7", "messages": [{"role": "user", "content": "hỏi"}]});
    let Err(e) = n.chat(&than, false).await else { panic!("phải trả lỗi tiến trình") };
    assert_eq!(e.code.as_deref(), Some("upstream_error"));
    assert!(!e.tieu_de.iter().any(|(ten, _)| ten.eq_ignore_ascii_case("Retry-After")));
    assert_eq!(m.so().iter().filter(|x| x["hoi"].is_array()).count(), 2);
    fs::write(m.goc.join("bin/giua-cau"), "dut").expect("kịch bản");
    let (ma, v) = m.chat().await;
    assert_eq!((ma, v["error"]["code"].as_str()), (502, Some("upstream_error")), "{v}");
}

#[tokio::test(flavor = "multi_thread")]
async fn khong_stream_ca_hai_dut_giua_cau_thi_tra_loi_cuoi() {
    let m = May::moi();
    m.them("thumot").await;
    m.them("thuhai").await;
    fs::write(m.goc.join("bin/giua-cau"), "dut\ndut").expect("kịch bản");
    let (ma, v) = m.chat().await;
    assert_eq!((ma, v["error"]["code"].as_str()), (502, Some("upstream_error")), "{v}");
    let so = m.so();
    let hoi: Vec<_> = so.iter().filter(|x| x["hoi"].is_array()).collect();
    assert_eq!(hoi.len(), 2);
    assert_ne!(hoi[0]["tk"], hoi[1]["tk"]);
    assert!(v.get("choices").is_none(), "{v}");
}

#[tokio::test(flavor = "multi_thread")]
async fn khong_stream_loi_400_truoc_chu_dau_khong_doi_tai_khoan() {
    let m = May::moi();
    m.them("thumot").await;
    m.them("thuhai").await;
    fs::write(m.goc.join("bin/loi-truoc-chu"), "").expect("kịch bản");
    let (ma, v) = m.chat().await;
    assert_eq!((ma, v["error"]["code"].as_str()), (400, Some("invalid_request")), "{v}");
    assert_eq!(m.so().iter().filter(|x| x["hoi"].is_array()).count(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn khong_stream_loi_400_giua_cau_khong_doi_tai_khoan() {
    let m = May::moi();
    m.them("thumot").await;
    m.them("thuhai").await;
    fs::write(m.goc.join("bin/giua-cau"), "400").expect("kịch bản");
    let (ma, v) = m.chat().await;
    assert_eq!((ma, v["error"]["code"].as_str()), (400, Some("invalid_request")), "{v}");
    assert_eq!(m.so().iter().filter(|x| x["hoi"].is_array()).count(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn duyet_nham_tai_khoan_thi_khong_nhan() {
    let m = May::moi();
    let id = m.luu_tk("an@example.com").await;
    let v = m.lien_ket(&id, "khac@example.com").await;
    assert_eq!((&v["thanh_cong"], &v["ma_loi"]), (&json!(false), &json!("email_khong_khop")), "{v}");
    assert_eq!(m.duong(&id).await["trang_thai"], "chua_lien_ket");
    assert_ne!(m.chat().await.0, 200);
}

#[tokio::test]
async fn go_da_xoa_phien_nhung_chua_luu_duoc_thi_lien_ket_lai_van_dung_duoc() {
    let (m, state) = May::moi_voi_trang_thai(None);
    let id = m.them("golai").await;
    let email = "golai@example.com";
    let kho = m.goc.join("data/bi_mat/mo-dun/grok-cli");
    let tep = kho.join("tai_khoan.json");
    let cu = kho.join("danh-sach-cu");
    fs::rename(&tep, &cu).expect("cất danh sách");
    fs::create_dir(&tep).expect("chặn ghi danh sách");
    let n = state.nha_cung_cap.tat_ca().into_iter().find(|n| n.id() == "grok-cli").expect("Grok CLI");
    let _ = n.lien_ket().expect("liên kết").go(email);
    fs::remove_dir(&tep).expect("bỏ chặn ghi");
    fs::rename(&cu, &tep).expect("trả danh sách");
    assert_eq!(m.lien_ket(&id, email).await["thanh_cong"], true);
    let (ma, v) = m.chat().await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(v["choices"][0]["message"]["content"], "chào golai");
}

#[tokio::test]
async fn go_khi_khong_ghi_duoc_danh_sach_van_loai_khoi_be() {
    let m = May::moi();
    let id = m.them("go").await;
    let kho = m.goc.join("data/bi_mat/mo-dun/grok-cli");
    let tep = kho.join("tai_khoan.json");
    fs::rename(&tep, kho.join("danh-sach-cu")).expect("cất danh sách");
    fs::create_dir(&tep).expect("chặn ghi");
    m.api(Method::DELETE, &format!("/api/tai-khoan/da-luu/{id}"), Value::Null).await;
    let (ma, v) = m.chat().await;
    assert_ne!(ma, 200, "{v}");
    assert!(m.so().iter().all(|x| !x["hoi"].is_array()));
    assert!(fs::read_dir(&kho).expect("kho").flatten().all(|e| e.path() == tep || !e.path().is_dir()));
}

#[tokio::test]
async fn doc_duoc_moc_dau_tien_van_giu_so_da_dung() {
    let mut m = May::moi();
    let tep = m.goc.join("bin/khong-moc");
    fs::write(&tep, "").expect("không có mốc");
    let id = m.them("chuaky").await;
    assert_eq!(m.chat().await.0, 200);
    for _ in 0..100 {
        if m.duong(&id).await["han_muc"]["luot"] == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(m.duong(&id).await["han_muc"]["luot"], 1);
    fs::remove_file(tep).expect("có mốc");
    m.app = May::mo(&m.goc);
    assert_eq!(m.chat().await.0, 200);
    for _ in 0..100 {
        if m.duong(&id).await["han_muc"]["luot"] == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let h = m.duong(&id).await["han_muc"].clone();
    assert_eq!((&h["luot"], &h["token"]), (&json!(2), &json!(1014)), "{h}");
}

#[tokio::test(flavor = "multi_thread")]
async fn yeu_cau_sai_bao_ro_va_khong_do_loi_cho_tai_khoan() {
    let m = May::moi();
    m.them("an").await;
    let hoi = |them: Value| {
        let mut v = json!({"model": "grok-cli/grok-4.7", "messages": [{"role": "user", "content": "hỏi"}]});
        v.as_object_mut().expect("json").extend(them.as_object().expect("json").clone());
        v
    };
    let anh = |url: &str| json!({"messages": [{"role": "user", "content": [{"type": "text", "text": "gì đây"}, {"type": "image_url", "image_url": {"url": url}}]}]});
    for (than, cho) in [
        (json!({"tools": [{"type": "function", "function": {"name": "x"}}]}), 200),
        (json!({"model": "grok-cli/khong-co"}), 400),
        (anh("https://example.com/a.png"), 400),
    ] {
        let (ma, v) = m.api(Method::POST, "/v1/chat/completions", hoi(than)).await;
        assert_eq!(ma, cho, "{v}");
    }
    assert_eq!(m.api(Method::POST, "/v1/chat/completions", hoi(anh("data:image/png;base64,iVBORw0KGgpnaWE="))).await.0, 200);
    let hoi_cuoi = m.so().into_iter().rfind(|x| x["hoi"].is_array()).expect("có lời nhắn");
    assert_eq!(hoi_cuoi["hoi"][1]["mimeType"], "image/png");
}

#[tokio::test]
async fn mot_luot_tro_ly_van_ghi_vai() {
    let m = May::moi();
    m.them("troly").await;
    let than = json!({"model": "grok-cli/grok-4.7", "messages": [{"role": "assistant", "content": "đã trả lời"}]});
    assert_eq!(m.api(Method::POST, "/v1/chat/completions", than).await.0, 200);
    let hoi = m.so().into_iter().find(|x| x["hoi"].is_array()).expect("lời nhắn");
    assert_eq!(hoi["hoi"][0]["text"], "Assistant: đã trả lời");
}

#[tokio::test]
async fn nhan_anh_trong_tin_he_thong_va_nha_phat_trien() {
    let m = May::moi();
    m.them("anhgia").await;
    for vai in ["system", "developer"] {
        let than = json!({"model": "grok-cli/grok-4.7", "messages": [
            {"role": vai, "content": [{"type": "image_url", "image_url": {"url": "data:image/png;base64,iVBORw0KGgpnaWE="}}]},
            {"role": "user", "content": "đọc ảnh"}
        ]});
        let (ma, v) = m.api(Method::POST, "/v1/chat/completions", than).await;
        assert_eq!(ma, 200, "{v}");
        let hoi = m.so().into_iter().rfind(|x| x["hoi"].is_array()).expect("lời nhắn");
        assert_eq!(hoi["hoi"][0]["mimeType"], "image/png");
        assert_eq!(hoi["hoi"][1]["text"], "đọc ảnh");
    }
}

/// Dịch vụ đăng nhập giả: mở địa chỉ được giao rồi bấm đồng ý bằng tài khoản `chu`.
async fn dich_vu_dang_nhap(m: &mut May, chu: &'static str) -> std::sync::Arc<std::sync::Mutex<Vec<Value>>> {
    use axum::{Json, routing::post};
    let nhan = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let (so, goc) = (nhan.clone(), m.goc.clone());
    let r = Router::new().route("/v1/grok-web/onboard", post(move |Json(v): Json<Value>| async move {
        so.lock().expect("sổ").push(v);
        fs::write(goc.join("bin/duyet.tam"), chu).expect("duyệt");
        fs::rename(goc.join("bin/duyet.tam"), goc.join("bin/duyet")).expect("duyệt");
        Json(json!({"state": "success"}))
    }));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("cổng");
    fs::write(m.goc.join("dich-vu"), format!("http://{}", l.local_addr().expect("địa chỉ"))).expect("ghi");
    tokio::spawn(async move { axum::serve(l, r).await });
    let mf = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../modules/may-dang-nhap/manifest.json");
    fs::create_dir_all(m.goc.join("data/modules/may-dang-nhap")).expect("thư mục");
    fs::copy(mf, m.goc.join("data/modules/may-dang-nhap/manifest.json")).expect("manifest");
    m.app = May::mo(&m.goc);
    nhan
}

#[tokio::test(flavor = "multi_thread")]
async fn dang_nhap_tu_dong_thi_chat_duoc_ngay_khong_can_nguoi_duyet() {
    let mut m = May::moi();
    let nhan = dich_vu_dang_nhap(&mut m, "an@example.com").await;
    let id = m.luu_tk("an@example.com").await;
    let dn = |id: &str| format!("/api/tai-khoan/da-luu/{id}/dang-nhap");
    let (ma, v) = m.api(Method::POST, &dn(&id), json!({"module_id": "may-dang-nhap"})).await;
    assert_eq!((ma, &v["thanh_cong"]), (200, &json!(true)), "{v}");
    assert_eq!(m.chat().await.0, 200);
    {
        let gui = nhan.lock().expect("sổ");
        assert_eq!((gui[0]["lien_ket_url"].as_str(), gui[0]["method"].as_str()),
            (Some("https://accounts.x.ai/oauth2/device?user_code=ABCD-1234"), Some("email")));
    }
    // Đang dùng được thì bấm lại không mở trình duyệt lần nữa.
    let _ = fs::remove_file(m.goc.join("bin/duyet"));
    assert_eq!(m.api(Method::POST, &dn(&id), json!({"module_id": "may-dang-nhap"})).await.1["thanh_cong"], true);
    assert_eq!(nhan.lock().expect("sổ").len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn dang_nhap_tu_dong_nham_tai_khoan_thi_khong_nhan() {
    let mut m = May::moi();
    let _nhan = dich_vu_dang_nhap(&mut m, "khac@example.com").await;
    // Email riêng: khoá «đang đăng nhập» dùng chung cả tiến trình, trùng email với bài khác thì hai bài chặn nhau.
    let id = m.luu_tk("binh@example.com").await;
    let (_, v) = m.api(Method::POST, &format!("/api/tai-khoan/da-luu/{id}/dang-nhap"), json!({"module_id": "may-dang-nhap"})).await;
    assert_eq!((&v["thanh_cong"], v["ma_loi"].as_str()), (&json!(false), Some("chua_noi_ai")), "{v}");
    assert_ne!(m.chat().await.0, 200);
}

/// Máy đăng nhập giả cho cửa sổ người dùng tự đồng ý: trạng thái cửa sổ do bài thử đặt, ghi lại mọi lời gọi.
async fn cua_so_gia(m: &mut May) -> std::sync::Arc<std::sync::Mutex<(String, Vec<(String, Value)>)>> {
    let so = std::sync::Arc::new(std::sync::Mutex::new(("cho_nguoi".to_owned(), Vec::new())));
    let r = Router::new()
        .fallback(async |axum::extract::State(s): axum::extract::State<std::sync::Arc<std::sync::Mutex<(String, Vec<(String, Value)>)>>>, uri: axum::http::Uri, than: String| {
            let mut s = s.lock().expect("sổ");
            s.1.push((uri.path().to_owned(), serde_json::from_str(&than).unwrap_or(Value::Null)));
            axum::Json(json!({"state": s.0, "ma": null}))
        })
        .with_state(so.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("cổng");
    fs::write(m.goc.join("dich-vu"), format!("http://{}", l.local_addr().expect("địa chỉ"))).expect("ghi");
    tokio::spawn(async move { axum::serve(l, r).await });
    let mf = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../modules/may-dang-nhap/manifest.json");
    fs::create_dir_all(m.goc.join("data/modules/may-dang-nhap")).expect("thư mục");
    fs::copy(mf, m.goc.join("data/modules/may-dang-nhap/manifest.json")).expect("manifest");
    m.app = May::mo(&m.goc);
    so
}

/// Cửa web đã có phiên: chỉ mở đúng trang cho phép, chờ người bấm, xong thì đường gọi AI chạy và thẻ tài khoản hết báo lỗi.
#[tokio::test(flavor = "multi_thread")]
async fn nguoi_dong_y_trong_cua_so_thi_noi_not_duong_con_thieu() {
    let mut m = May::moi();
    let so = cua_so_gia(&mut m).await;
    let mut ids = Vec::new();
    for ten in ["noinot", "nhamnguoi", "dongsom"] {
        ids.push(m.luu_tk(&format!("{ten}@example.com")).await);
    }
    let phien: serde_json::Map<String, Value> = ["noinot", "nhamnguoi", "dongsom"].iter()
        .map(|t| (format!("{t}@example.com"), json!({"du_lieu": {"cookies": {"sso": format!("sso-gia-{t}")}}}))).collect();
    m.ghi_bi_mat("bi_mat/grok-web.json", &json!({"phien_dang_nhap_tu_dong": phien}));
    m.ghi_bi_mat("bi_mat/_tai_khoan_da_luu_ket_qua_dang_nhap.json", &json!({&ids[0]: {"ket_qua": "can_nguoi", "ma_loi": "chua_noi_ai", "luc": 1}}));
    let mo = |id: &str| format!("/api/tai-khoan/da-luu/{id}/phien-web/mo?con_thieu=1");
    for (khoa, ma) in [(None, 401), (Some(KHOA_KHACH), 403)] {
        assert_eq!(m.goi(Method::POST, &mo(&ids[0]), khoa, json!({})).await.0, ma);
    }
    assert_eq!(m.api(Method::POST, &mo("tk-0000000000000000"), json!({})).await.0, 404);
    assert!(so.lock().expect("sổ").1.is_empty(), "bị từ chối mà vẫn mở cửa sổ");

    let duyet = |email: &str| {
        fs::write(m.goc.join("bin/duyet.tam"), email).expect("duyệt");
        fs::rename(m.goc.join("bin/duyet.tam"), m.goc.join("bin/duyet")).expect("duyệt");
    };
    let hoi = async |id: &str| m.api(Method::GET, &mo(id), Value::Null).await.1;
    let cho = async |id: &str| {
        for _ in 0..250 {
            let v = hoi(id).await;
            if v["giai_doan"] != "dang_chay" {
                return v;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("chờ mãi không xong");
    };
    let cho_mo = async |lan: usize| {
        for _ in 0..100 {
            if so.lock().expect("sổ").1.iter().filter(|(d, _)| d.ends_with("/trang-thai")).count() >= lan {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("không mở cửa sổ");
    };

    assert_eq!(m.api(Method::POST, &mo(&ids[0]), json!({})).await.0, 200);
    cho_mo(1).await;
    let v = hoi(&ids[0]).await;
    assert!(v["giai_doan"] == "dang_chay" && v["huong_dan"].as_str().is_some_and(|c| c.contains("Allow")), "phải chỉ người dùng việc cần làm: {v}");
    duyet("noinot@example.com");
    assert_eq!(cho(&ids[0]).await, json!({"giai_doan": "thanh_cong", "huong_dan": ""}));
    fs::remove_file(m.goc.join("bin/duyet")).expect("dọn");
    {
        let s = so.lock().expect("sổ");
        let mo: Vec<_> = s.1.iter().filter(|(d, _)| d.ends_with("/mo")).map(|(_, t)| t.clone()).collect();
        assert_eq!(mo, [json!({"lien_ket_url": "https://accounts.x.ai/oauth2/device?user_code=ABCD-1234"})]);
        assert!(s.1.last().is_some_and(|(d, _)| d.ends_with("/huy")), "xong phải đóng trình duyệt");
    }
    assert_eq!(m.chat().await.0, 200);
    let ds = m.api(Method::GET, "/api/tai-khoan/da-luu", Value::Null).await.1;
    let tk = ds["tai_khoan"].as_array().expect("danh sách").iter().find(|t| t["id"] == ids[0]).expect("tài khoản").clone();
    assert_eq!(tk["dang_nhap"]["trang_thai"], "ok", "nối xong mà thẻ vẫn báo lỗi: {tk}");

    duyet("khac@example.com");
    assert_eq!(m.api(Method::POST, &mo(&ids[1]), json!({})).await.0, 200);
    let v = cho(&ids[1]).await;
    assert!(v["giai_doan"] == "loi" && v["huong_dan"].as_str().is_some_and(|c| c.contains("tài khoản Grok khác")), "{v}");
    fs::remove_file(m.goc.join("bin/duyet")).expect("dọn");

    so.lock().expect("sổ").0 = "da_dong".into();
    assert_eq!(m.api(Method::POST, &mo(&ids[2]), json!({})).await.0, 200);
    let v = cho(&ids[2]).await;
    assert!(v["giai_doan"] == "loi" && v["huong_dan"].as_str().is_some_and(|c| c.contains("đã đóng")), "{v}");
    assert!(so.lock().expect("sổ").1.last().is_some_and(|(d, _)| d.ends_with("/huy")));

    so.lock().expect("sổ").0 = "cho_nguoi".into();
    let truoc = so.lock().expect("sổ").1.iter().filter(|(d, _)| d.ends_with("/trang-thai")).count();
    assert_eq!(m.api(Method::POST, &mo(&ids[2]), json!({})).await.0, 200);
    cho_mo(truoc + 1).await;
    assert_eq!(m.api(Method::POST, &format!("/api/tai-khoan/da-luu/{}/tam-dung", ids[2]), json!({"tam_dung": true})).await.0, 200);
    let v = cho(&ids[2]).await;
    assert!(v["giai_doan"] == "loi" && so.lock().expect("sổ").1.last().is_some_and(|(d, _)| d.ends_with("/huy")), "{v}");
}
