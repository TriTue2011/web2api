//! Nhà cung cấp Antigravity chạy THẲNG lệnh `agy` (không qua cầu nối HTTP), như lot-map/hàng đợi agy.
//! Dùng `dich-vu/antigravity-cau-noi/agy_gia.py` làm `agy` để không tốn hạn mức tài khoản thật.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use serde_json::{Value, json};
use may_chu::agy_cli::{AgyCli, CauHinhAgy, LOI_DAN};
use may_chu::nha_cung_cap::{NhaCungCapChat, PhanHoiChat};

include!("chung_module/chuong_trinh_gia.rs");

static DEM: AtomicU32 = AtomicU32::new(0);

struct Tam(PathBuf);
impl Tam {
    fn moi(ten: &str) -> Self {
        let p = std::env::temp_dir().join(format!("agy-test-{ten}-{}-{}", std::process::id(), DEM.fetch_add(1, Ordering::SeqCst)));
        fs::create_dir_all(&p).expect("tạo thư mục tạm");
        Tam(p)
    }
    fn home(&self, so: usize) -> String {
        let h = self.0.join(format!("acc{so}"));
        fs::create_dir_all(&h).expect("tạo HOME");
        h.to_string_lossy().into_owned()
    }
}
impl Drop for Tam {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn agy_gia() -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../dich-vu/antigravity-cau-noi/agy_gia.py")
        .canonicalize()
        .expect("agy_gia.py")
        .to_string_lossy()
        .into_owned()
}

fn dieu_khien(home: &str, v: Value) {
    fs::write(Path::new(home).join("_agy_gia.json"), serde_json::to_vec(&v).expect("ser")).expect("ghi điều khiển");
}

fn nhat_ky(home: &str) -> Vec<Value> {
    fs::read_to_string(Path::new(home).join("_agy_gia_nhat_ky.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

/// Các lượt chat thật (có `--model`), bỏ lượt `models`/`/usage`.
fn luot_chat(home: &str) -> Vec<Value> {
    nhat_ky(home).into_iter().filter(|m| m["argv"].as_array().is_some_and(|a| a.iter().any(|x| x == "--model"))).collect()
}

/// Bọc đầu ra JSON của agy giả cũ thành sự kiện, giữ nguyên tham số, mã thoát và nhật ký.
fn agy_gia_luong(goc: &Path) -> String {
    let tep = goc.join("agy_gia_luong.py");
    let ma = r#"#!/usr/bin/env python3
import json
import os
import pathlib
import subprocess
import sys
import time

agy = __AGY_GIA__
args = sys.argv[1:]
home = pathlib.Path(os.environ["HOME"])
if args == ["login", "--status"]:
    if (home / "_treo_status").exists():
        (home / "_dang_status").touch()
        time.sleep(60)
        sys.exit(0)
    if (home / "_loi_status").exists():
        (home / "_dang_status").touch()
        sys.exit(1)
    if (home / "_cho_status").exists():
        (home / "_dang_status").touch()
        while not (home / "_tiep_status").exists():
            time.sleep(0.01)
        sys.exit(0)
if "--model" not in args:
    os.execv(agy, [agy] + args)

assert args[args.index("--output-format") + 1] == "stream-json"
assert args[args.index("--print-timeout") + 1] == "600s"

def nhan(v):
    print(json.dumps(v), flush=True)

def buoc(loai):
    nhan({"event": "step_update", "step_type": loai})

nhan({"event": "init"})
tep = home / "_kich_ban_luong"
kich_ban = tep.read_text() if tep.exists() else ""
if kich_ban:
    (home / "_bat_dau_chat").touch()
    if kich_ban == "dai":
        for _ in range(8):
            buoc("agent_response")
            time.sleep(0.25)
    elif kich_ban == "nhieu_buoc":
        for _ in range(129):
            nhan({"event": "step_update", "step_type": "agent_response", "text": "x" * 65536})
    elif kich_ban == "dong_qua_dai":
        nhan({"event": "step_update", "step_type": "agent_response", "text": "x" * (8 * 1024 * 1024)})
    elif kich_ban == "im":
        time.sleep(10)
    elif kich_ban == "mot_loi":
        buoc("error_message")
        buoc("agent_response")
    elif kich_ban == "da_tra_loi":
        buoc("error_message")
        buoc("agent_response")
        buoc("error_message")
    elif kich_ban == "hai_loi":
        chau = subprocess.Popen(["sleep", "30"])
        (home / "_pid_chau").write_text(str(chau.pid))
        buoc("error_message")
        buoc("error_message")
        time.sleep(30)
    elif kich_ban == "thieu_result":
        buoc("agent_response")
        sys.exit(0)
    elif kich_ban == "ban":
        for _ in range(500):
            if (home / "_tra_loi").exists():
                break
            time.sleep(0.02)
    nhan({"event": "result", "result": {"status": "SUCCESS", "response": "Đủ cả câu trả lời.",
          "usage": {"input_tokens": 11, "output_tokens": 17, "total_tokens": 28}}})
    sys.exit(0)

r = subprocess.run([agy] + args, stdout=subprocess.PIPE)
try:
    j = json.loads(r.stdout)
except ValueError:
    sys.stdout.buffer.write(r.stdout)
else:
    if isinstance(j, dict) and "event" not in j:
        nhan({"event": "result", "result": j})
    else:
        nhan(j)
sys.exit(r.returncode)
"#;
    let ma = ma.replace("__AGY_GIA__", &serde_json::to_string(&agy_gia()).expect("đường agy giả"));
    ghi_chuong_trinh(&tep, ma);
    tep.to_string_lossy().into_owned()
}

fn cau_hinh(homes: Vec<String>) -> CauHinhAgy {
    let bin = homes.first().map(|h| agy_gia_luong(Path::new(h))).unwrap_or_else(agy_gia);
    CauHinhAgy {
        bin,
        homes,
        toi_da_dong_thoi: 4,
        han_gio_s: 20,
        han_them_s: 5,
        cho_tai_khoan_s: 0,
        prompt_toi_da: 120 * 1024,
        giu_bien: vec![],
        ttl_models_s: 600,
        ttl_usage_s: 60,
        emails: vec![],
        may_dang_nhap_url: None,
        may_dang_nhap_khoa: None,
        cho_phep_loopback: true,
        han_dang_nhap_s: 10,
        nhip_dang_nhap_ms: 50,
        nghi_dang_nhap_s: 600,
        kho: None,
    }
}

async fn dung(cfg: CauHinhAgy) -> Arc<AgyCli> {
    let a = AgyCli::khoi_tao(cfg);
    a.lam_moi_models().await.expect("lấy danh mục model");
    a
}

fn chat_body(model: &str) -> Value {
    json!({"model": format!("antigravity/{model}"), "messages": [{"role": "system", "content": "Bạn là trợ lý."}, {"role": "user", "content": "chào"}]})
}

fn json_cua(ph: PhanHoiChat) -> Value {
    match ph {
        PhanHoiChat::Json(b) => serde_json::from_slice(&b).expect("JSON"),
        PhanHoiChat::Sse(_) => panic!("cần JSON"),
    }
}

#[tokio::test]
async fn test_tam_dung_agy_khong_chay_home_va_bo_dung_chat_duoc_ngay() {
    let t = Tam::moi("tam-dung");
    let (ha, hb) = (t.home(0), t.home(1));
    let (ea, eb) = (format!("tk{}@example.com", 0), format!("tk{}@example.com", 1));
    let mut cfg = cau_hinh(vec![ha.clone(), hb.clone()]);
    cfg.emails = vec![ea.clone(), eb.clone()];
    let a = dung(cfg).await;
    let than = chat_body("gemini-3.8-flash-high");
    let dung = |ds: &[&str]| {
        a.dat_tam_dung(&ds.iter().map(|e| e.to_lowercase()).collect());
    };

    dung(&[&ea]);
    let truoc_a = nhat_ky(&ha);
    let truoc_b = luot_chat(&hb).len();
    for _ in 0..2 {
        let v = json_cua(a.chat(&than, false).await.expect("B trả lời"));
        assert_eq!(v["choices"][0]["message"]["content"], "Đây là câu trả lời giả từ agy.");
    }
    // Kể cả lệnh hỏi hạn mức cũng không được dùng HOME của A.
    assert_eq!(nhat_ky(&ha), truoc_a);
    assert_eq!(luot_chat(&hb).len(), truoc_b + 2);

    dung(&[&ea, &eb]);
    let truoc = (nhat_ky(&ha), nhat_ky(&hb));
    let e = a.chat(&than, false).await.expect_err("cả hai đang dừng");
    assert_eq!((e.ma, e.code.as_deref()), (503, Some("accounts_paused")));
    assert_eq!((nhat_ky(&ha), nhat_ky(&hb)), truoc);

    dung(&[]);
    let so_luot = || luot_chat(&ha).len() + luot_chat(&hb).len();
    let moc = so_luot();
    let v = json_cua(a.chat(&than, false).await.expect("chat ngay sau khi bỏ dừng"));
    assert_eq!(v["choices"][0]["message"]["content"], "Đây là câu trả lời giả từ agy.");
    assert_eq!(so_luot(), moc + 1);
    assert!(a.phien_hong().is_empty());
    assert!(a.nghi(&ea).is_empty() && a.nghi(&eb).is_empty());

    // Buộc dùng lại A, không dựa vào thứ tự chọn tài khoản.
    dung(&[&eb]);
    let truoc_a = luot_chat(&ha).len();
    let truoc_b = nhat_ky(&hb);
    json_cua(a.chat(&than, false).await.expect("A vẫn dùng được"));
    assert_eq!(luot_chat(&ha).len(), truoc_a + 1);
    assert_eq!(nhat_ky(&hb), truoc_b);
}

#[tokio::test]
async fn test_chat_thanh_cong_chay_dung_lenh_va_dich_model() {
    let t = Tam::moi("ok");
    let h = t.home(0);
    let a = dung(cau_hinh(vec![h.clone()])).await;
    let ids: Vec<String> = a.danh_sach_models().into_iter().map(|m| m.id).collect();
    assert!(ids.contains(&"gemini-3.8-flash-high".to_string()), "{ids:?}");

    let ph = a.chat(&chat_body("gemini-3.8-flash-high"), false).await.expect("chat");
    let j = json_cua(ph);
    assert_eq!(j["object"], "chat.completion");
    assert_eq!(j["model"], "antigravity/gemini-3.8-flash-high");
    assert_eq!(j["choices"][0]["message"]["content"], "Đây là câu trả lời giả từ agy.");
    assert_eq!(j["usage"]["total_tokens"], 14742);

    let l = luot_chat(&h);
    assert_eq!(l.len(), 1);
    let argv: Vec<&str> = l[0]["argv"].as_array().expect("argv").iter().filter_map(Value::as_str).collect();
    let i = argv.iter().position(|x| *x == "-p").expect("-p");
    assert!(argv[i + 1].starts_with(LOI_DAN), "prompt phải mở đầu bằng lời dặn");
    assert!(argv[i + 1].contains("[user]\nchào"));
    assert!(argv.contains(&"--sandbox"));
    assert!(argv.windows(2).any(|cap| cap == ["--output-format", "stream-json"]), "{argv:?}");
    assert!(argv.windows(2).any(|cap| cap == ["--print-timeout", "600s"]), "{argv:?}");
    let nhat_ky = nhat_ky(&h);
    let usage = nhat_ky.iter().find(|m| m["argv"][1] == "/usage").expect("đã đọc hạn mức");
    let tham_so = usage["argv"].as_array().expect("tham số /usage");
    assert!(tham_so.windows(2).any(|cap| cap[0] == "--output-format" && cap[1] == "json"));
    let m = argv.iter().position(|x| *x == "--model").expect("--model");
    assert_eq!(argv[m + 1], "gemini-3.8-flash-high", "tiền tố antigravity/ phải được bỏ");
}

#[tokio::test]
async fn test_moi_truong_con_chi_nhan_danh_sach_cho_phep_va_chay_trong_thu_muc_tam_rong() {
    let t = Tam::moi("env");
    let h = t.home(0);
    let a = dung(cau_hinh(vec![h.clone()])).await;
    a.chat(&chat_body("gemini-3.8-flash-high"), false).await.expect("chat");
    let l = luot_chat(&h);
    let env: Vec<&str> = l[0]["env"].as_array().expect("env").iter().filter_map(Value::as_str).collect();
    assert!(env.contains(&"HOME") && env.contains(&"PATH"), "{env:?}");
    // Cargo luôn đặt CARGO_PKG_NAME cho tiến trình test: nó KHÔNG được lọt xuống agy (agent có công cụ chạy lệnh).
    assert!(std::env::var("CARGO_PKG_NAME").is_ok());
    assert!(!env.iter().any(|k| k.starts_with("CARGO") || k.starts_with("AGY_")), "lọt biến lạ: {env:?}");
    assert_eq!(l[0]["cwd_rong"], true);
    let cwd = l[0]["cwd"].as_str().expect("cwd");
    assert_ne!(cwd, h, "không chạy trong HOME của tài khoản");
    assert!(!Path::new(cwd).exists(), "thư mục tạm phải được dọn sau lượt");
}

#[tokio::test]
async fn test_model_la_tra_404_va_khong_chay_agy() {
    let t = Tam::moi("la");
    let h = t.home(0);
    let a = dung(cau_hinh(vec![h.clone()])).await;
    for m in ["khong-co-trong-danh-muc", "--version", "-p"] {
        let e = a.chat(&chat_body(m), false).await.expect_err("phải lỗi");
        assert_eq!((e.ma, e.code.as_deref()), (404, Some("model_not_found")), "{m}");
    }
    assert!(luot_chat(&h).is_empty(), "model lạ không bao giờ tới dòng lệnh");
}

#[tokio::test]
async fn test_kiem_dau_vao_messages_nul_va_qua_dai() {
    let t = Tam::moi("vao");
    let h = t.home(0);
    let mut cfg = cau_hinh(vec![h.clone()]);
    cfg.prompt_toi_da = 2048;
    let a = dung(cfg).await;
    let mut thieu = chat_body("gemini-3.8-flash-high");
    thieu["messages"] = json!([]);
    assert_eq!(a.chat(&thieu, false).await.expect_err("e").ma, 400);
    let mut nul = chat_body("gemini-3.8-flash-high");
    nul["messages"] = json!([{"role": "user", "content": "a\u{0}b"}]);
    assert_eq!(a.chat(&nul, false).await.expect_err("e").ma, 400);
    let mut vai = chat_body("gemini-3.8-flash-high");
    vai["messages"] = json!([{"role": "--version", "content": "x"}]);
    assert_eq!(a.chat(&vai, false).await.expect_err("e").ma, 400);
    let mut dai = chat_body("gemini-3.8-flash-high");
    dai["messages"] = json!([{"role": "user", "content": "x".repeat(4000)}]);
    let e = a.chat(&dai, false).await.expect_err("e");
    assert_eq!((e.ma, e.code.as_deref()), (400, Some("context_length_exceeded")));
    // Ảnh không được bỏ im: model sẽ trả lời như đã xem.
    let mut anh = chat_body("gemini-3.8-flash-high");
    anh["messages"] = json!([{"role": "user", "content": [{"type": "text", "text": "tả ảnh"}, {"type": "image_url", "image_url": {"url": "data:image/png;base64,AA"}}]}]);
    let e = a.chat(&anh, false).await.expect_err("e");
    assert_eq!((e.ma, e.code.as_deref()), (400, Some("unsupported_content")));
    assert!(luot_chat(&h).is_empty());
}

#[tokio::test]
async fn test_mot_tai_khoan_can_han_muc_thi_chon_tai_khoan_con_hon() {
    let t = Tam::moi("chon");
    let (h0, h1) = (t.home(0), t.home(1));
    let can = "Gemini Models\tWeekly Limit Remaining\t0%\t2099-01-01T00:00:00Z\nClaude and GPT models\tWeekly Limit Remaining\t100%\t2099-01-01T00:00:00Z";
    dieu_khien(&h0, json!({"usage_table": can}));
    let a = dung(cau_hinh(vec![h0.clone(), h1.clone()])).await;
    a.chat(&chat_body("gemini-3.8-flash-high"), false).await.expect("chat");
    assert!(luot_chat(&h0).is_empty(), "acc0 cạn Gemini nên không được chọn");
    assert_eq!(luot_chat(&h1).len(), 1);
    // Cùng tài khoản đó vẫn dùng được cho họ khác (Claude/GPT còn 100%).
    a.chat(&chat_body("claude-sonnet-4-6"), false).await.expect("chat claude");
    assert_eq!(luot_chat(&h0).len() + luot_chat(&h1).len(), 2);
}

#[tokio::test]
async fn test_moi_tai_khoan_can_tra_429_kem_retry_after_theo_moc_reset() {
    let t = Tam::moi("can");
    let h = t.home(0);
    let moc = (std::time::SystemTime::now() + std::time::Duration::from_secs(600))
        .duration_since(std::time::UNIX_EPOCH)
        .expect("t")
        .as_secs();
    // Mốc ISO cách 10 phút nữa.
    let iso = {
        let (n, s) = (moc / 86400, moc % 86400);
        // ngày dân sự từ số ngày kể từ 1970 (thuật toán Hinnant)
        let z = n as i64 + 719468;
        let era = z.div_euclid(146097);
        let doe = z.rem_euclid(146097);
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
        let y = yoe + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z", if m <= 2 { y + 1 } else { y }, m, d, s / 3600, s % 3600 / 60, s % 60)
    };
    dieu_khien(&h, json!({"usage_table": format!("Gemini Models\tWeekly Limit Remaining\t0%\t{iso}\nClaude and GPT models\tWeekly Limit Remaining\t0%\t{iso}")}));
    let a = dung(cau_hinh(vec![h.clone()])).await;
    let e = a.chat(&chat_body("gemini-3.8-flash-high"), false).await.expect_err("phải 429");
    assert_eq!((e.ma, e.code.as_deref()), (429, Some("rate_limit_exceeded")));
    let ra: u64 = e.tieu_de.iter().find(|(k, _)| k.eq_ignore_ascii_case("retry-after")).expect("Retry-After").1.parse().expect("số");
    assert!((590..=601).contains(&ra), "Retry-After = {ra}");
    assert!(luot_chat(&h).is_empty(), "cạn hạn mức thì không chạy agy");
    assert!(!a.con_tra_loi());
}

#[tokio::test]
async fn test_tai_khoan_dang_ban_thi_503_va_hai_lan_goi_khong_chay_chung_mot_home() {
    let t = Tam::moi("ban");
    let h = t.home(0);
    dieu_khien(&h, json!({"tre": 2}));
    let a = dung(cau_hinh(vec![h.clone()])).await;
    let (a1, a2) = (a.clone(), a.clone());
    let dau = tokio::spawn(async move { a1.chat(&chat_body("gemini-3.8-flash-high"), false).await });
    tokio::time::sleep(std::time::Duration::from_millis(700)).await;
    let e = a2.chat(&chat_body("gemini-3.8-flash-high"), false).await.expect_err("phải 503");
    assert_eq!((e.ma, e.code.as_deref()), (503, Some("accounts_busy")));
    assert!(e.tieu_de.iter().any(|(k, _)| k.eq_ignore_ascii_case("retry-after")));
    dau.await.expect("join").expect("lượt đầu vẫn xong");
    assert_eq!(luot_chat(&h).len(), 1, "lượt bị từ chối không được chạy agy");
}

#[tokio::test]
async fn test_het_gio_tra_504_va_giet_ca_tien_trinh_chau() {
    let t = Tam::moi("treo");
    let h = t.home(0);
    dieu_khien(&h, json!({"treo": true}));
    let mut cfg = cau_hinh(vec![h.clone()]);
    cfg.han_gio_s = 1;
    cfg.han_them_s = 0;
    let a = dung(cfg).await;
    let e = a.chat(&chat_body("gemini-3.8-flash-high"), false).await.expect_err("phải 504");
    assert_eq!((e.ma, e.code.as_deref()), (504, Some("timeout")));
    let chau = luot_chat(&h)[0]["pid_chau"].as_u64().expect("pid cháu");
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let trang_thai = fs::read_to_string(format!("/proc/{chau}/stat")).unwrap_or_default();
    // Đã chết hẳn hoặc chỉ còn xác chờ dọn (Z) — không còn chạy.
    assert!(trang_thai.is_empty() || trang_thai.contains(") Z"), "tiến trình cháu {chau} còn sống: {trang_thai}");
}

#[tokio::test]
async fn test_co_du_lieu_deu_thi_khong_cat_cau_dai_nhung_im_qua_han_thi_cat() {
    use std::time::{Duration, Instant};
    let t = Tam::moi("han-im");
    let h = t.home(0);
    let tep = Path::new(&h).join("_kich_ban_luong");
    let mut cfg = cau_hinh(vec![h.clone()]);
    cfg.han_gio_s = 1;
    cfg.han_them_s = 0;
    let a = dung(cfg).await;
    let than = chat_body("gemini-3.8-flash-high");

    fs::write(&tep, "dai").expect("câu dài");
    let bat_dau = Instant::now();
    let j = json_cua(a.chat(&than, false).await.expect("không cắt khi vẫn có dữ liệu"));
    assert!(bat_dau.elapsed() > Duration::from_secs(1));
    assert_eq!(j["choices"][0]["message"]["content"], "Đủ cả câu trả lời.");
    assert_eq!(j["usage"], json!({"prompt_tokens": 11, "completion_tokens": 17, "total_tokens": 28}));

    fs::write(&tep, "im").expect("im lặng");
    let bat_dau = Instant::now();
    let e = tokio::time::timeout(Duration::from_secs(4), a.chat(&than, false))
        .await.expect("phải dừng trước khi agy trả lời").expect_err("phải 504");
    assert!(bat_dau.elapsed() >= Duration::from_secs(1));
    assert_eq!((e.ma, e.code.as_deref()), (504, Some("timeout")));
}

#[tokio::test]
async fn test_tran_dau_ra_tinh_tung_dong_khong_cong_don_cac_buoc() {
    let t = Tam::moi("tran-dong");
    let h = t.home(0);
    let tep = Path::new(&h).join("_kich_ban_luong");
    let a = dung(cau_hinh(vec![h])).await;
    let than = chat_body("gemini-3.8-flash-high");

    fs::write(&tep, "nhieu_buoc").expect("nhiều bước vượt tổng 8 MiB");
    let j = json_cua(a.chat(&than, false).await.expect("kết quả cuối vẫn đủ"));
    assert_eq!(j["choices"][0]["message"]["content"], "Đủ cả câu trả lời.");
    assert_eq!(j["usage"], json!({"prompt_tokens": 11, "completion_tokens": 17, "total_tokens": 28}));

    fs::write(&tep, "dong_qua_dai").expect("một dòng vượt 8 MiB");
    let e = a.chat(&than, false).await.expect_err("vẫn phải chặn dòng quá dài");
    assert_eq!((e.ma, e.code.as_deref()), (502, Some("upstream_error")));
}

#[tokio::test]
async fn test_thieu_su_kien_result_la_loi() {
    let t = Tam::moi("thieu-result");
    let h = t.home(0);
    fs::write(Path::new(&h).join("_kich_ban_luong"), "thieu_result").expect("kịch bản");
    let a = dung(cau_hinh(vec![h])).await;
    let e = a.chat(&chat_body("gemini-3.8-flash-high"), false).await.expect_err("thiếu result");
    assert_eq!((e.ma, e.code.as_deref()), (502, Some("upstream_error")));
}

#[tokio::test]
async fn test_mot_loi_roi_tra_loi_hoac_da_co_tra_loi_thi_khong_bao_qua_tai() {
    let t = Tam::moi("mot-loi");
    let h = t.home(0);
    let a = dung(cau_hinh(vec![h.clone()])).await;
    for kich_ban in ["mot_loi", "da_tra_loi"] {
        fs::write(Path::new(&h).join("_kich_ban_luong"), kich_ban).expect("kịch bản");
        let j = json_cua(a.chat(&chat_body("gemini-3.8-flash-high"), false).await.expect("phải thành công"));
        assert_eq!(j["choices"][0]["message"]["content"], "Đủ cả câu trả lời.");
        assert_eq!(j["usage"]["total_tokens"], 28);
    }
}

#[tokio::test]
async fn test_hai_loi_truoc_khi_tra_loi_thi_503_ngay_va_giet_ca_nhom() {
    use std::time::Duration;
    let t = Tam::moi("qua-tai");
    let h = t.home(0);
    let tep = Path::new(&h).join("_kich_ban_luong");
    fs::write(&tep, "hai_loi").expect("kịch bản");
    let a = dung(cau_hinh(vec![h.clone()])).await;
    let than = chat_body("gemini-3.8-flash-high");
    let e = tokio::time::timeout(Duration::from_secs(3), a.chat(&than, false))
        .await.expect("không chờ agy thử lại").expect_err("phải 503");
    assert_eq!((e.ma, e.code.as_deref()), (503, Some("upstream_overloaded")));
    assert_eq!(e.thong_diep, "Máy chủ Google đang quá tải model này");
    assert!(e.tieu_de.iter().any(|(k, v)| k.eq_ignore_ascii_case("retry-after") && v == "30"));
    let chau: u32 = fs::read_to_string(Path::new(&h).join("_pid_chau")).expect("pid cháu").parse().expect("số");
    tokio::time::sleep(Duration::from_millis(300)).await;
    let trang_thai = fs::read_to_string(format!("/proc/{chau}/stat")).unwrap_or_default();
    assert!(trang_thai.is_empty() || trang_thai.contains(") Z"), "tiến trình cháu còn sống: {trang_thai}");
    let ds = nhat_ky(&h);
    assert_eq!(ds.iter().filter(|m| m["argv"][1] == "/usage").count(), 1, "không đo lại hạn mức vì quá tải");
    assert!(!ds.iter().any(|m| m["argv"][0] == "login"));
    assert!(a.phien_hong().is_empty() && a.con_tra_loi());
    fs::write(&tep, "mot_loi").expect("hết quá tải");
    json_cua(a.chat(&than, false).await.expect("tài khoản vẫn dùng được"));
}

#[tokio::test]
async fn test_loi_cua_agy_phan_loai_theo_cau_truc() {
    let t = Tam::moi("loi");
    let h = t.home(0);
    let a = dung(cau_hinh(vec![h.clone()])).await;

    dieu_khien(&h, json!({"ma_thoat": 7}));
    let e = a.chat(&chat_body("gemini-3.8-flash-high"), false).await.expect_err("e");
    assert_eq!((e.ma, e.code.as_deref()), (502, Some("upstream_error")));

    dieu_khien(&h, json!({"status": "ERROR"}));
    let e = a.chat(&chat_body("gemini-3.8-flash-high"), false).await.expect_err("e");
    assert_eq!((e.ma, e.code.as_deref()), (502, Some("upstream_error")));

    dieu_khien(&h, json!({"response": "", "denied_actions": [{"tool": "run_command"}]}));
    let e = a.chat(&chat_body("gemini-3.8-flash-high"), false).await.expect_err("e");
    assert_eq!((e.ma, e.code.as_deref()), (502, Some("agent_wanted_tool")));

    dieu_khien(&h, json!({"stdout_tho": "đây không phải JSON"}));
    let e = a.chat(&chat_body("gemini-3.8-flash-high"), false).await.expect_err("e");
    assert_eq!(e.ma, 502);
    assert!(!e.thong_diep.contains(&h), "lỗi không được lộ đường HOME");
}

#[tokio::test]
async fn test_stream_tra_khung_sse_chuan_openai_co_usage_khi_xin() {
    let t = Tam::moi("sse");
    let h = t.home(0);
    let a = dung(cau_hinh(vec![h.clone()])).await;
    let mut body = chat_body("gemini-3.8-flash-high");
    body["stream"] = json!(true);
    body["stream_options"] = json!({"include_usage": true});
    let PhanHoiChat::Sse(khung) = a.chat(&body, true).await.expect("chat") else { panic!("cần SSE") };
    let van_ban: String = khung.iter().map(|k| String::from_utf8_lossy(k).into_owned()).collect();
    assert!(van_ban.contains("\"role\":\"assistant\""));
    assert!(van_ban.contains("Đây là câu trả"), "{van_ban}");
    assert!(van_ban.contains("\"finish_reason\":\"stop\""));
    assert!(van_ban.contains("\"total_tokens\":14742"));
    assert!(van_ban.trim_end().ends_with("data: [DONE]"));
}

#[tokio::test]
async fn test_khong_mo_tep_nao_duoi_gemini_cua_agy() {
    // Thư mục `.gemini` chứa token của agy: nhà cung cấp chỉ chạy lệnh, không bao giờ mở nó.
    let t = Tam::moi("gem");
    let h = t.home(0);
    let g = Path::new(&h).join(".gemini/antigravity-cli");
    fs::create_dir_all(&g).expect("mkdir");
    fs::write(g.join("oauth_creds.json"), b"BI-MAT-KHONG-DUOC-DOC").expect("ghi");
    let a = dung(cau_hinh(vec![h.clone()])).await;
    let ph = a.chat(&chat_body("gemini-3.8-flash-high"), false).await.expect("chat");
    assert!(!format!("{:?}", json_cua(ph)).contains("BI-MAT"));
    let suc_khoe = a.trang_thai_suc_khoe().expect("sức khoẻ").to_string();
    assert!(!suc_khoe.contains(&h) && !suc_khoe.contains("BI-MAT"), "{suc_khoe}");
}

#[tokio::test]
async fn test_tai_khoan_can_giua_chung_thi_tu_doi_sang_tai_khoan_khac() {
    let t = Tam::moi("doi");
    let (h0, h1) = (t.home(0), t.home(1));
    // acc0: lúc đọc đệm còn 100% nhưng lượt chat hỏng; hỏi lại /usage thì đã cạn → phải đổi sang acc1.
    let can = "Gemini Models\tWeekly Limit Remaining\t0%\t2099-01-01T00:00:00Z";
    dieu_khien(&h0, json!({"ma_thoat": 7, "usage_sau_chat": can}));
    let a = dung(cau_hinh(vec![h0.clone(), h1.clone()])).await;
    let j = json_cua(a.chat(&chat_body("gemini-3.8-flash-high"), false).await.expect("phải tự đổi tài khoản"));
    assert_eq!(j["choices"][0]["message"]["content"], "Đây là câu trả lời giả từ agy.");
    assert_eq!(luot_chat(&h0).len(), 1, "acc0 được thử đúng một lần");
    assert_eq!(luot_chat(&h1).len(), 1, "acc1 nhận lượt chạy lại");
    // Lượt sau không còn thử acc0 (đệm đã ghi cạn).
    a.chat(&chat_body("gemini-3.8-flash-high"), false).await.expect("chat");
    assert_eq!(luot_chat(&h0).len(), 1);
    assert_eq!(luot_chat(&h1).len(), 2);
}

#[tokio::test]
async fn test_luot_hong_ma_hang_muc_van_con_thi_khong_doi_va_tra_loi_nguyen_loi() {
    let t = Tam::moi("khongdoi");
    let (h0, h1) = (t.home(0), t.home(1));
    dieu_khien(&h0, json!({"ma_thoat": 7}));
    dieu_khien(&h1, json!({"ma_thoat": 7}));
    let a = dung(cau_hinh(vec![h0.clone(), h1.clone()])).await;
    let e = a.chat(&chat_body("gemini-3.8-flash-high"), false).await.expect_err("phải 502");
    assert_eq!((e.ma, e.code.as_deref()), (502, Some("upstream_error")));
    assert_eq!(luot_chat(&h0).len() + luot_chat(&h1).len(), 1, "hạn mức còn nên không được thử tài khoản khác");
}

// ── tự đăng nhập lại (agy login --no-browser + dịch vụ đăng nhập tự động) ─────────────────────

use axum::extract::{Path as DuongDan, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use std::sync::Mutex;

const KHOA_DV: &str = "khoa-dich-vu-gia";

#[derive(Clone, Default)]
struct DvGia {
    nhan: Arc<Mutex<Vec<(String, Value)>>>,
    trang_thai: Arc<Mutex<Vec<String>>>,
    auth_url: Arc<Mutex<String>>,
    sai_state: bool,
}

fn xac_thuc(h: &HeaderMap) -> bool {
    h.get("authorization").and_then(|v| v.to_str().ok()) == Some(&format!("Bearer {KHOA_DV}"))
}

async fn dv_onboard(State(d): State<DvGia>, h: HeaderMap, Json(b): Json<Value>) -> (StatusCode, Json<Value>) {
    if !xac_thuc(&h) {
        return (StatusCode::UNAUTHORIZED, Json(json!({})));
    }
    *d.auth_url.lock().expect("lock") = b["auth_url"].as_str().unwrap_or("").to_string();
    d.nhan.lock().expect("lock").push(("onboard".into(), b));
    (StatusCode::OK, Json(json!({"state": "starting"})))
}

async fn dv_status(State(d): State<DvGia>, h: HeaderMap, DuongDan(p): DuongDan<String>) -> (StatusCode, Json<Value>) {
    if !xac_thuc(&h) {
        return (StatusCode::UNAUTHORIZED, Json(json!({})));
    }
    d.nhan.lock().expect("lock").push(("status".into(), json!({"profile": p})));
    let tt = {
        let mut v = d.trang_thai.lock().expect("lock");
        if v.len() > 1 { v.remove(0) } else { v.first().cloned().unwrap_or_else(|| "running".into()) }
    };
    if tt == "success" {
        let url = d.auth_url.lock().expect("lock").clone();
        let state = url.split("state=").last().unwrap_or("").split('&').next().unwrap_or("").to_string();
        let state = if d.sai_state { "GIAMAO".to_string() } else { state };
        return (StatusCode::OK, Json(json!({"state": "success", "callback_url": format!("https://antigravity.google/oauth-callback?code=MA-DUNG-MOT-LAN&state={state}")})));
    }
    (StatusCode::OK, Json(json!({"state": tt})))
}

async fn dv_gia(trang_thai: &[&str], sai_state: bool) -> (String, DvGia) {
    let d = DvGia { trang_thai: Arc::new(Mutex::new(trang_thai.iter().map(|s| s.to_string()).collect())), sai_state, ..Default::default() };
    let app = Router::new()
        .route("/v1/agy/onboard", post(dv_onboard))
        .route("/v1/agy/{profile}/onboard-status", get(dv_status))
        .with_state(d.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let url = format!("http://{}", l.local_addr().expect("addr"));
    tokio::spawn(async move { axum::serve(l, app).await.expect("serve") });
    (url, d)
}

fn cau_hinh_dang_nhap(home: &str, dv_url: Option<&str>) -> CauHinhAgy {
    let mut c = cau_hinh(vec![home.to_string()]);
    c.emails = vec!["ten.thu.nghiem@gmail.com".to_string()];
    c.may_dang_nhap_url = dv_url.map(str::to_string);
    c.may_dang_nhap_khoa = dv_url.map(|_| KHOA_DV.to_string());
    c
}

#[tokio::test]
async fn test_mat_phien_thi_tu_dang_nhap_khong_dan_tay_roi_chay_lai_luot() {
    let t = Tam::moi("dn1");
    let h = t.home(0);
    let (dv, d) = dv_gia(&["running", "running", "success"], false).await;
    let a = dung(cau_hinh_dang_nhap(&h, Some(&dv))).await;
    dieu_khien(&h, json!({"da_dang_nhap": false})); // sau khi đã có danh mục model: phiên hết hạn
    let j = json_cua(a.chat(&chat_body("gemini-3.8-flash-high"), false).await.expect("phải tự đăng nhập lại rồi chạy được"));
    assert_eq!(j["choices"][0]["message"]["content"], "Đây là câu trả lời giả từ agy.");

    let nhan = d.nhan.lock().expect("lock").clone();
    let onboard: Vec<&Value> = nhan.iter().filter(|(k, _)| k == "onboard").map(|(_, v)| v).collect();
    assert_eq!(onboard.len(), 1);
    assert!(onboard[0]["auth_url"].as_str().expect("url").starts_with("https://accounts.google.com/o/oauth2/auth"));
    assert_eq!(onboard[0]["email"], "ten.thu.nghiem@gmail.com");
    assert_eq!(onboard[0]["password"], "", "mật khẩu không bao giờ đi qua mã này; dịch vụ tự tra từ kho");
    assert_eq!(onboard[0]["totp_secret"], "");
    assert!(nhan.iter().any(|(k, v)| k == "status" && v["profile"] == "agy-ten-thu-nghiem-gmail-com"));
    assert_eq!(luot_chat(&h).len(), 2, "một lượt hỏng vì mất phiên + một lượt chạy lại sau khi đăng nhập");
    let dang_nhap: Vec<Value> = nhat_ky(&h).into_iter().filter(|m| m["argv"] == json!(["login", "--no-browser"])).collect();
    assert_eq!(dang_nhap.len(), 1);
    assert_eq!(dang_nhap[0]["da_nhan_ma_hop_le"], true);
    assert!(!a.trang_thai_suc_khoe().expect("sk").to_string().contains("MA-DUNG-MOT-LAN"));
}

#[tokio::test]
async fn test_khong_cau_hinh_dich_vu_thi_khong_tu_dang_nhap_va_tra_loi_nguyen_loi() {
    let t = Tam::moi("dn2");
    let h = t.home(0);
    let a = dung(cau_hinh_dang_nhap(&h, None)).await;
    dieu_khien(&h, json!({"da_dang_nhap": false}));
    let e = a.chat(&chat_body("gemini-3.8-flash-high"), false).await.expect_err("phải 502");
    assert_eq!((e.ma, e.code.as_deref()), (502, Some("upstream_error")));
    assert!(nhat_ky(&h).iter().all(|m| m["argv"] != json!(["login", "--no-browser"])));
}

#[tokio::test]
async fn test_dich_vu_doi_nguoi_thi_dung_va_noi_ro_ly_do_khong_doan() {
    let t = Tam::moi("dn3");
    let h = t.home(0);
    let (dv, _d) = dv_gia(&["running", "need_code"], false).await;
    let a = dung(cau_hinh_dang_nhap(&h, Some(&dv))).await;
    dieu_khien(&h, json!({"da_dang_nhap": false}));
    assert_eq!(a.dang_nhap_tu_dong(0).await, Err("can_nguoi:need_code".to_string()));
    // Vừa thử xong thì chưa thử lại ngay (tránh dồn Google bằng các lượt đăng nhập liên tiếp).
    assert_eq!(a.dang_nhap_tu_dong(0).await, Err("vua_thu".to_string()));
}

#[tokio::test]
async fn test_callback_sai_state_thi_agy_tu_choi_va_khong_coi_la_dang_nhap() {
    let t = Tam::moi("dn4");
    let h = t.home(0);
    let (dv, _d) = dv_gia(&["success"], true).await;
    let a = dung(cau_hinh_dang_nhap(&h, Some(&dv))).await;
    dieu_khien(&h, json!({"da_dang_nhap": false}));
    assert_eq!(a.dang_nhap_tu_dong(0).await, Err("agy_tu_choi_ma".to_string()));
    assert!(!Path::new(&h).join("_agy_gia_da_dang_nhap").exists());
}

#[tokio::test]
async fn test_sai_khoa_dich_vu_thi_loi_dich_vu_va_thieu_email_thi_khong_goi() {
    let t = Tam::moi("dn5");
    let h = t.home(0);
    let (dv, d) = dv_gia(&["success"], false).await;
    let mut cfg = cau_hinh_dang_nhap(&h, Some(&dv));
    cfg.may_dang_nhap_khoa = Some("khoa-sai".to_string());
    let a = dung(cfg).await;
    dieu_khien(&h, json!({"da_dang_nhap": false}));
    assert_eq!(a.dang_nhap_tu_dong(0).await, Err("dich_vu_loi".to_string()));

    let t2 = Tam::moi("dn5b");
    let h2 = t2.home(0);
    let mut cfg2 = cau_hinh_dang_nhap(&h2, Some(&dv));
    cfg2.emails = vec![String::new()];
    let a2 = dung(cfg2).await;
    assert_eq!(a2.dang_nhap_tu_dong(0).await, Err("thieu_email".to_string()));
    assert!(d.nhan.lock().expect("lock").is_empty(), "khoá sai bị chặn từ cổng; thiếu email thì không gọi gì");
}

#[tokio::test]
async fn test_dich_vu_dang_nhap_o_dia_chi_metadata_bi_chan_ssrf() {
    let t = Tam::moi("dn_ssrf");
    let h = t.home(0);
    let cfg = cau_hinh_dang_nhap(&h, Some("http://169.254.169.254"));
    let a = dung(cfg).await;
    dieu_khien(&h, json!({"da_dang_nhap": false}));
    assert_eq!(a.dang_nhap_tu_dong(0).await, Err("url_dich_vu_bi_chan".to_string()));
}

// ── tài khoản nối từ trang Tài khoản ──

const CB: &str = "https://antigravity.google/oauth-callback?code=ma-gia&state=ST-GIA-1";

struct Kho(Tam);

impl Kho {
    fn moi(ten: &str) -> Self {
        Kho(Tam::moi(ten))
    }

    fn mo(&self) -> (may_chu::AppState, Arc<dyn NhaCungCapChat>) {
        let dir = self.0.0.to_string_lossy().into_owned();
        let st = may_chu::AppState::moi(may_chu::cau_hinh::CauHinh::tu_tra_cuu(|k| match k {
            "WEB2API_DATA" => Some(dir.clone()),
            "WEB2API_ADMIN_KEY" => Some("khoa-quan-tri-gia-agy-0001".into()),
            _ => None,
        }))
        .expect("trạng thái");
        let mut cfg = cau_hinh(vec![]);
        cfg.bin = agy_gia_luong(&self.0.0);
        may_chu::agy_cli::dang_ky(cfg, &st.cau_hinh, st.bo_giai_ma.as_ref(), &st.nha_cung_cap);
        let a = st.nha_cung_cap.tat_ca().into_iter().find(|n| n.id() == "antigravity").expect("đã đăng ký");
        (st, a)
    }

    /// Các HOME đang có trên đĩa.
    fn home(&self) -> Vec<String> {
        let ds = fs::read_dir(self.0.0.join("bi_mat/mo-dun/antigravity")).map(|d| d.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect::<Vec<_>>());
        ds.unwrap_or_default().into_iter().map(|p| p.to_string_lossy().into_owned()).collect()
    }
}

async fn noi(a: &Arc<dyn NhaCungCapChat>, email: &str) {
    let lk = a.lien_ket().expect("liên kết");
    assert!(lk.mo_dang_nhap(email).await.expect("mở").is_some());
    lk.nhan_dang_nhap(email, CB).await.expect("nối");
}

#[tokio::test]
async fn test_tam_dung_roi_bat_lai_khong_nhan_dia_chi_cua_luot_da_huy() {
    use std::collections::BTreeSet;

    let k = Kho::moi("huy-luot-dang-nhap");
    let (_st, a) = k.mo();
    let lk = a.lien_ket().expect("liên kết");
    let email = "agy-gia@example.invalid";
    assert!(lk.mo_dang_nhap(email).await.expect("mở lượt cấp quyền").is_some());
    assert_eq!(k.home().len(), 1, "đã tạo HOME tạm cho lượt đang chờ");

    a.dat_tam_dung(&BTreeSet::from([email.to_lowercase()]));
    a.dat_tam_dung(&BTreeSet::new());

    // Bật lại tài khoản không được khôi phục lượt cấp quyền đã huỷ.
    assert!(lk.nhan_dang_nhap(email, CB).await.is_err(), "phải từ chối địa chỉ của lượt cũ");
    assert!(k.home().is_empty(), "phải dọn HOME tạm của lượt đã huỷ");
    assert!(lk.dung_duoc(email).is_none() && !a.dang_dung());

    let (_st2, b) = k.mo();
    assert!(b.lien_ket().expect("liên kết").dung_duoc(email).is_none(), "không được lưu phiên mới");
    assert!(!b.dang_dung());
}

/// Đợi lượt lấy danh mục model chạy nền xong, kẻo nó đang giữ tài khoản.
async fn doi_model(a: &Arc<dyn NhaCungCapChat>) {
    for _ in 0..100 {
        if !a.danh_sach_models().is_empty() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("không có danh mục model");
}

#[tokio::test]
async fn test_han_muc_tung_ho_tung_cua_so_va_do_lai_dung_tai_khoan() {
    use std::time::Duration;
    let k = Kho::moi("tung-cua-so");
    let (_st, a) = k.mo();
    let lk = a.lien_ket().expect("liên kết");
    let (ea, eb) = ("tk0@example.invalid", "tk1@example.invalid");
    noi(&a, ea).await;
    let ha = k.home().remove(0);
    noi(&a, eb).await;
    let hb = k.home().into_iter().find(|h| h != &ha).expect("HOME thứ hai");
    doi_model(&a).await;
    for _ in 0..100 {
        let sk = a.trang_thai_suc_khoe().expect("sức khoẻ");
        if lk.han_muc(ea).is_some() && lk.han_muc(eb).is_some()
            && sk["tai_khoan"].as_array().expect("tài khoản").iter().all(|t| t["dang_ban"] == false)
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let bang = "Họ xanh\tNăm giờ\t80%\t2099-01-01T00:00:00Z\nHọ xanh\tTuần\t60%\t2099-01-02T00:00:00Z\nHọ tím\tNăm giờ\t35%\t2099-01-03T00:00:00Z\nHọ tím\tTuần\t0%\t2099-01-04T00:00:00Z";
    dieu_khien(&hb, json!({"usage_table": bang}));
    let truoc_a = nhat_ky(&ha);
    let truoc_b = nhat_ky(&hb).len();
    lk.do_lai(eb).expect("hỗ trợ đo lại").await.expect("đo tài khoản thứ hai");
    assert_eq!(nhat_ky(&ha), truoc_a);
    assert_eq!(nhat_ky(&hb).len(), truoc_b + 1);
    assert_eq!(nhat_ky(&hb).last().expect("lệnh đo")["argv"][1], "/usage");
    let ds = lk.cac_muc(eb);
    assert_eq!(ds.len(), 4, "{ds:?}");
    for (nhan, pct) in [("Họ xanh, Năm giờ", 20), ("Họ xanh, Tuần", 40), ("Họ tím, Năm giờ", 65), ("Họ tím, Tuần", 100)] {
        let muc = ds.iter().find(|m| m["nhan"] == nhan).expect("đủ từng cửa sổ");
        assert_eq!(muc["da_dung_pct"], pct, "{nhan}");
        assert!(muc["reset_luc"].as_u64().is_some(), "{nhan}: trang tài khoản đọc giờ hồi ở trường này");
    }
    assert!(ds.iter().all(|m| m["ten"].as_str().is_some_and(|t| !t.is_empty())), "trang bỏ qua mục không có `ten`: {ds:?}");
    dieu_khien(&hb, json!({"usage_table": bang.replace("80%", "25%")}));
    lk.do_lai(eb).expect("hỗ trợ đo lại").await.expect("bỏ qua đệm");
    let ds = lk.cac_muc(eb);
    assert_eq!(ds.iter().find(|m| m["nhan"] == "Họ xanh, Năm giờ").expect("cửa sổ")["da_dung_pct"], 75);
    assert_eq!(nhat_ky(&ha), truoc_a);
    assert_eq!(nhat_ky(&hb).len(), truoc_b + 2);
    dieu_khien(&hb, json!({"usage_table": "Gemini Models\tWeekly Limit Remaining\t78%\t2099-01-01T00:00:00Z"}));
    lk.do_lai(eb).expect("hỗ trợ đo lại").await.expect("bảng thật");
    assert_eq!(lk.cac_muc(eb)[0]["nhan"], "Gemini Models, 7 ngày");
    dieu_khien(&hb, json!({"usage_table": "Gemini Models\tFive Hour Limit Remaining\t78%\t2099-01-01T00:00:00Z"}));
    lk.do_lai(eb).expect("hỗ trợ đo lại").await.expect("bảng thật");
    assert_eq!(lk.cac_muc(eb)[0]["nhan"], "Gemini Models, 5 giờ");
}

#[tokio::test]
async fn test_do_lai_khi_dang_chat_thi_bao_ban_va_khong_chay_agy() {
    use std::time::Duration;
    let k = Kho::moi("do-lai-ban");
    let (_st, a) = k.mo();
    let email = "tk0@example.invalid";
    noi(&a, email).await;
    let h = k.home().remove(0);
    doi_model(&a).await;
    let home = Path::new(&h);
    fs::write(home.join("_kich_ban_luong"), "ban").expect("giữ lượt chat");
    let b = a.clone();
    let chat = tokio::spawn(async move { b.chat(&chat_body("gemini-3.8-flash-high"), false).await });
    tokio::time::timeout(Duration::from_secs(5), async {
        while !home.join("_bat_dau_chat").exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }).await.expect("agy đang trả lời");
    let truoc = nhat_ky(&h);
    let lk = a.lien_ket().expect("liên kết");
    let loi = lk.do_lai(email).expect("hỗ trợ đo lại").await.expect_err("đang bận");
    assert_eq!(loi, "tài khoản đang trả lời, thử lại sau");
    assert_eq!(nhat_ky(&h), truoc, "không chạy thêm /usage cùng HOME");
    fs::write(home.join("_tra_loi"), "").expect("cho trả lời");
    json_cua(chat.await.expect("join").expect("chat xong"));
    lk.do_lai(email).expect("hỗ trợ đo lại").await.expect("đã trả tài khoản");
    assert_eq!(nhat_ky(&h).len(), truoc.len() + 1);
}

#[tokio::test]
async fn test_noi_tai_khoan_roi_chat_mo_lai_van_con_va_go_thi_sach() {
    use std::os::unix::fs::PermissionsExt as _;
    let k = Kho::moi("noi");
    let (_st, a) = k.mo();
    let lk = a.lien_ket().expect("liên kết");
    assert!(!a.dang_dung() && !lk.bang_ma() && lk.dung_duoc("a@example.com").is_none(), "chưa có tài khoản thì ẩn");

    // Địa chỉ quay về lạ: không nhận và không để lại HOME.
    let sai = "https://antigravity.google.evil.example/oauth-callback?code=x&state=ST-GIA-1";
    let url = lk.mo_dang_nhap("a@example.com").await.expect("mở").expect("địa chỉ");
    assert!(url.starts_with("https://accounts.google.com/"));
    assert!(lk.nhan_dang_nhap("a@example.com", sai).await.is_err());
    assert!(k.home().is_empty() && lk.dung_duoc("a@example.com").is_none(), "{sai}");

    // Callback của lượt cũ (state khác): bị từ chối nhưng lượt đang chờ vẫn còn,
    // nên callback đúng của lượt này sau đó vẫn nối được.
    let url = lk.mo_dang_nhap("a@example.com").await.expect("mở").expect("địa chỉ");
    assert!(url.starts_with("https://accounts.google.com/"));
    assert!(lk.nhan_dang_nhap("a@example.com", "https://antigravity.google/oauth-callback?code=x&state=KHAC").await.is_err());
    assert_eq!(k.home().len(), 1, "callback state khác không được giết lượt đang chờ");
    assert!(lk.dung_duoc("a@example.com").is_none());
    lk.nhan_dang_nhap("a@example.com", CB).await.expect("callback đúng vẫn nối được");
    assert!(lk.nhan_dang_nhap("a@example.com", CB).await.is_err(), "không có lượt nào đang chờ nữa");
    assert!(a.dang_dung() && lk.dung_duoc("a@example.com") == Some(true) && a.vai_tro("a@example.com") == Some("dang_dung"));
    assert!(lk.mo_dang_nhap("a@example.com").await.expect("mở").is_none(), "đang dùng được thì không nối lại");
    let home = k.home();
    assert_eq!(home.len(), 1);
    assert_eq!(fs::metadata(&home[0]).expect("HOME").permissions().mode() & 0o777, 0o700);
    let cd: Value = serde_json::from_slice(&fs::read(Path::new(&home[0]).join(".gemini/antigravity-cli/settings.json")).expect("cài đặt")).expect("JSON");
    assert!(cd["enableTerminalSandbox"] == true && cd["toolPermission"] == "proceed-in-sandbox");
    doi_model(&a).await;
    json_cua(a.chat(&chat_body("gemini-3.8-flash-high"), false).await.expect("chat"));
    let hm = lk.han_muc("a@example.com").expect("hạn mức");
    assert!(hm["da_dung_pct"] == 0 && hm["het"] == false, "{hm}");
    let kho = fs::read_to_string(k.0.0.join("bi_mat/mo-dun/antigravity/tai_khoan.json")).expect("kho");
    assert!(!kho.contains("ma-gia") && !kho.contains("code="));

    let (_st2, b) = k.mo();
    assert_eq!(b.lien_ket().expect("liên kết").dung_duoc("a@example.com"), Some(true), "khởi động lại vẫn còn");
    b.lien_ket().expect("liên kết").go("a@example.com");
    assert!(k.home().is_empty() && !b.dang_dung());
}

#[tokio::test]
async fn test_go_hong_ghi_kho_thi_bao_loi_va_go_lai_moi_sach() {
    let k = Kho::moi("go-lai");
    let (_st, a) = k.mo();
    let lk = a.lien_ket().expect("liên kết");
    let email = "tk-gia-go-lai";
    lk.mo_dang_nhap(email).await.expect("mở").expect("địa chỉ");
    lk.nhan_dang_nhap(email, CB).await.expect("nối");
    let tep = k.0.0.join("bi_mat/mo-dun/antigravity/tai_khoan.json");
    let cu = tep.with_extension("cu");
    fs::rename(&tep, &cu).expect("cất kho");
    fs::create_dir(&tep).expect("chặn ghi kho");
    let loi = lk.go(email).expect_err("ghi kho hỏng phải báo");
    assert!(!loi.contains(email) && !a.dang_dung(), "{loi}");
    fs::remove_dir(&tep).expect("bỏ chặn");
    fs::rename(&cu, &tep).expect("trả kho cũ");
    assert!(fs::read_to_string(&tep).expect("kho").contains(email));
    lk.go(email).expect("gỡ lại");
    assert!(!fs::read_to_string(&tep).expect("kho").contains(email), "gỡ lại phải ghi kho");
    let (_st2, b) = k.mo();
    assert_eq!(b.lien_ket().expect("liên kết").dung_duoc(email), None);
}

#[tokio::test]
async fn test_cap_lai_url_khong_phai_cho_het_han() {
    let k = Kho::moi("cap-lai-url");
    let (_st, a) = k.mo();
    let lk = a.lien_ket().expect("liên kết");
    let email = "tk-gia-cap-lai";
    lk.mo_dang_nhap(email).await.expect("mở").expect("địa chỉ đầu");
    let cu = k.home().remove(0);
    lk.mo_dang_nhap(email).await.expect("mở lại").expect("địa chỉ mới");
    assert!(!Path::new(&cu).exists());
    assert_eq!(k.home().len(), 1);
    lk.nhan_dang_nhap(email, CB).await.expect("nhận lượt mới");
    assert_eq!(lk.dung_duoc(email), Some(true));
}

#[tokio::test]
async fn test_luot_mo_cu_ve_sau_khong_de_luot_moi() {
    let k = Kho::moi("mo-cu-ve-sau");
    let (_st, a) = k.mo();
    let lk = a.lien_ket().expect("liên kết");
    let email = "tk-gia-mo-chong";
    let mut cu = lk.mo_dang_nhap(email);
    let lan_dau = std::future::poll_fn(|cx| std::task::Poll::Ready(std::future::Future::poll(cu.as_mut(), cx))).await;
    assert!(lan_dau.is_pending());
    let home_cu = k.home().remove(0);
    lk.mo_dang_nhap(email).await.expect("mở lại").expect("địa chỉ mới");
    assert!(cu.await.expect("lượt cũ đã huỷ").is_none());
    assert!(!Path::new(&home_cu).exists());
    assert_eq!(k.home().len(), 1);
    lk.nhan_dang_nhap(email, CB).await.expect("lượt mới vẫn nhận được quyền");
    assert_eq!(lk.dung_duoc(email), Some(true));
}

#[tokio::test]
async fn test_tran_tinh_ca_luot_cho_va_luot_dang_xac_minh() {
    use may_chu::be_tai_khoan::TOI_DA_MOI_LOAI;

    let k = Kho::moi("tran-dang-noi");
    let (_st, a) = k.mo();
    let lk = a.lien_ket().expect("liên kết");
    let email = "tk-gia-tran-0";
    lk.mo_dang_nhap(email).await.expect("mở").expect("địa chỉ");
    let home = PathBuf::from(k.home().remove(0));
    fs::write(home.join("_cho_status"), "").expect("giữ lệnh kiểm phiên");
    for i in 1..TOI_DA_MOI_LOAI {
        let e = format!("tk-gia-tran-{i}");
        lk.mo_dang_nhap(&e).await.expect("mở").expect("còn chỗ");
    }
    let them = "tk-gia-vuot-tran";
    assert!(lk.mo_dang_nhap(them).await.expect("kiểm trần").is_none());
    let kiem = async {
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while !home.join("_dang_status").exists() {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        }).await.expect("CLI đang xác minh");
        assert!(lk.mo_dang_nhap(them).await.expect("kiểm trần khi xác minh").is_none());
        assert_eq!(k.home().len(), TOI_DA_MOI_LOAI);
        fs::write(home.join("_tiep_status"), "").expect("cho xác minh thành công");
    };
    let (kq, ()) = tokio::join!(lk.nhan_dang_nhap(email, CB), kiem);
    kq.expect("nhận quyền");
    assert!(lk.mo_dang_nhap(them).await.expect("kiểm trần sau khi nối").is_none());
    lk.go(email);
    lk.mo_dang_nhap(them).await.expect("mở").expect("đã trả chỗ");
}

#[tokio::test]
async fn test_go_khi_cli_dang_xac_minh_thanh_cong_khong_ghi_so() {
    let k = Kho::moi("go-khi-xac-minh");
    let (_st, a) = k.mo();
    let lk = a.lien_ket().expect("liên kết");
    let email = "tk-gia-xac-minh";
    lk.mo_dang_nhap(email).await.expect("mở").expect("địa chỉ");
    let home = PathBuf::from(k.home().remove(0));
    fs::write(home.join("_cho_status"), "").expect("giữ lệnh kiểm phiên");
    let go = async {
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while !home.join("_dang_status").exists() {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        }).await.expect("CLI đang xác minh");
        lk.go(email);
        fs::write(home.join("_tiep_status"), "").expect("cho xác minh thành công");
    };
    let (kq, ()) = tokio::join!(lk.nhan_dang_nhap(email, CB), go);
    assert_eq!(kq.expect_err("lượt đã bị huỷ"), "lượt cấp quyền đã hết hạn");
    assert_eq!(lk.dung_duoc(email), None);
    assert!(k.home().is_empty());
    let (_st2, b) = k.mo();
    assert_eq!(b.lien_ket().expect("liên kết").dung_duoc(email), None);
}

#[tokio::test]
async fn test_mo_lai_kho_khong_xoa_home_dang_noi() {
    let k = Kho::moi("mo-lai-dang-noi");
    let (_st, a) = k.mo();
    let lk = a.lien_ket().expect("liên kết");
    let email = "tk-gia-dang-noi";
    lk.mo_dang_nhap(email).await.expect("mở").expect("địa chỉ");
    let home = k.home().remove(0);
    let (_st2, _b) = k.mo();
    assert!(Path::new(&home).is_dir(), "HOME vẫn thuộc lượt nối đang chờ");
    lk.nhan_dang_nhap(email, CB).await.expect("nhận quyền");
    let (_st3, c) = k.mo();
    assert_eq!(c.lien_ket().expect("liên kết").dung_duoc(email), Some(true));
    assert_eq!(k.home(), [home]);
}

#[tokio::test]
async fn test_ghi_kho_hong_khong_nhan_tai_khoan_moi() {
    let k = Kho::moi("ghi-hong");
    let (_st, a) = k.mo();
    let lk = a.lien_ket().expect("liên kết");
    let email = "tk-gia-moi";
    lk.mo_dang_nhap(email).await.expect("mở").expect("địa chỉ");
    let tep = k.0.0.join("bi_mat/mo-dun/antigravity/tai_khoan.json");
    fs::create_dir_all(&tep).expect("chặn ghi bằng thư mục");
    assert!(lk.nhan_dang_nhap(email, CB).await.is_err());
    assert_eq!(lk.dung_duoc(email), None);
    fs::remove_dir(&tep).expect("bỏ chặn ghi");
    assert!(!a.dang_dung() && k.home().is_empty());
    noi(&a, email).await;
    assert_eq!(lk.dung_duoc(email), Some(true));
}

#[tokio::test]
async fn test_status_loi_thuc_thi_mo_lai_kho_van_con_phien() {
    let k = Kho::moi("status-loi");
    let email = "tk-gia-status-loi";
    {
        let (_st, a) = k.mo();
        noi(&a, email).await;
        doi_model(&a).await;
        let home = k.home().remove(0);
        dieu_khien(&home, json!({"ma_thoat": 7}));
        fs::write(Path::new(&home).join("_loi_status"), "").expect("gây lỗi kiểm phiên");
        let loi = a.chat(&chat_body("gemini-3.8-flash-high"), false).await.expect_err("lượt chat hỏng");
        assert!(Path::new(&home).join("_dang_status").exists(), "đã chạy lệnh kiểm phiên");
        assert_eq!(loi.code.as_deref(), Some("upstream_error"));
        assert!(a.phien_hong().is_empty());
        assert_eq!(a.lien_ket().expect("liên kết").dung_duoc(email), Some(true));
    }
    let (_st, b) = k.mo();
    assert!(b.phien_hong().is_empty());
    assert_eq!(b.lien_ket().expect("liên kết").dung_duoc(email), Some(true));
}

#[tokio::test]
async fn test_status_het_gio_mo_lai_kho_van_con_phien() {
    let k = Kho::moi("status-het-gio");
    let email = "tk-gia-status";
    {
        let (_st, a) = k.mo();
        noi(&a, email).await;
        doi_model(&a).await;
        let home = k.home().remove(0);
        dieu_khien(&home, json!({"ma_thoat": 7}));
        fs::write(Path::new(&home).join("_treo_status"), "").expect("giữ lệnh kiểm phiên");
        let loi = tokio::time::timeout(std::time::Duration::from_secs(35), a.chat(&chat_body("gemini-3.8-flash-high"), false))
            .await.expect("lệnh kiểm phiên phải hết giờ").expect_err("lượt chat hỏng");
        assert!(Path::new(&home).join("_dang_status").exists(), "đã chạy lệnh kiểm phiên");
        assert_eq!(loi.code.as_deref(), Some("upstream_error"));
        assert!(a.phien_hong().is_empty());
        assert_eq!(a.lien_ket().expect("liên kết").dung_duoc(email), Some(true));
    }
    let (_st, b) = k.mo();
    assert!(b.phien_hong().is_empty());
    assert_eq!(b.lien_ket().expect("liên kết").dung_duoc(email), Some(true));
}

#[tokio::test]
async fn test_ghi_kho_hong_khi_noi_lai_giu_nguyen_home_cu() {
    let k = Kho::moi("ghi-hong-noi-lai");
    let (_st, a) = k.mo();
    let lk = a.lien_ket().expect("liên kết");
    let email = "tk-gia-cu";
    noi(&a, email).await;
    doi_model(&a).await;
    let cu = k.home().remove(0);
    dieu_khien(&cu, json!({"da_dang_nhap": false}));
    let _ = fs::remove_file(Path::new(&cu).join("_agy_gia_da_dang_nhap"));
    a.chat(&chat_body("gemini-3.8-flash-high"), false).await.expect_err("mất phiên");
    assert_eq!(lk.dung_duoc(email), Some(false));
    lk.mo_dang_nhap(email).await.expect("mở lại").expect("địa chỉ");
    let tep = k.0.0.join("bi_mat/mo-dun/antigravity/tai_khoan.json");
    fs::remove_file(&tep).expect("bỏ tệp thử");
    fs::create_dir(&tep).expect("chặn ghi bằng thư mục");
    assert!(lk.nhan_dang_nhap(email, CB).await.is_err());
    assert_eq!(lk.dung_duoc(email), Some(false));
    fs::remove_dir(&tep).expect("bỏ chặn ghi");
    assert_eq!(k.home(), [cu]);
    noi(&a, email).await;
    assert_eq!(lk.dung_duoc(email), Some(true));
}

#[tokio::test]
async fn test_go_trong_luc_nhan_quyen_khong_tu_noi_lai() {
    let k = Kho::moi("go-dang-nhan");
    let (_st, a) = k.mo();
    let lk = a.lien_ket().expect("liên kết");
    let email = "tk-gia-go";
    noi(&a, email).await;
    doi_model(&a).await;
    let cu = k.home().remove(0);
    dieu_khien(&cu, json!({"da_dang_nhap": false}));
    let _ = fs::remove_file(Path::new(&cu).join("_agy_gia_da_dang_nhap"));
    a.chat(&chat_body("gemini-3.8-flash-high"), false).await.expect_err("mất phiên");
    assert_eq!(lk.dung_duoc(email), Some(false));
    lk.mo_dang_nhap(email).await.expect("mở lại").expect("địa chỉ");
    let mut nhan = lk.nhan_dang_nhap(email, CB);
    // Chạy tới lúc chờ tiến trình đăng nhập, khi lượt đã rời danh sách đang mở.
    let lan_dau = std::future::poll_fn(|cx| std::task::Poll::Ready(std::future::Future::poll(nhan.as_mut(), cx))).await;
    assert!(lan_dau.is_pending());
    lk.go(email);
    assert!(nhan.await.is_err());
    assert_eq!(lk.dung_duoc(email), None);
    assert!(k.home().is_empty());
    let (_st2, b) = k.mo();
    assert_eq!(b.lien_ket().expect("liên kết").dung_duoc(email), None);
}

/// Vừa khởi động, chưa ai chat: trang Provider phải biết ngay tài khoản đã cạn, và lượt chat tới giữa lúc đang đọc hạn mức
/// thì chờ chứ không bị từ chối vì «đang bận».
#[tokio::test]
async fn test_khoi_dong_xong_biet_ngay_tai_khoan_can() {
    let k = Kho::moi("can-som");
    let (_st, a) = k.mo();
    noi(&a, "a@example.com").await;
    let h = k.home().remove(0);
    dieu_khien(&h, json!({"tre": 1}));
    let (_st2, b) = k.mo();
    json_cua(b.chat(&chat_body("gemini-3.8-flash-high"), false).await.expect("chờ đọc xong rồi trả lời"));

    dieu_khien(&h, json!({"usage_table": "Gemini Models\tWeekly Limit Remaining\t0%\t2099-01-01T00:00:00Z\nClaude and GPT models\tWeekly Limit Remaining\t0%\t2099-01-01T00:00:00Z"}));
    let truoc = luot_chat(&h).len();
    let (_st3, c) = k.mo();
    for _ in 0..100 {
        if !c.con_tra_loi() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(!c.con_tra_loi() && c.vai_tro("a@example.com") == Some("loi") && !c.nghi("a@example.com").is_empty());
    assert_eq!(luot_chat(&h).len(), truoc, "biết mà không tốn lượt chat nào");
}

#[tokio::test]
async fn test_mot_cua_so_can_thi_ca_ho_nghi() {
    let k = Kho::moi("can-mot-cua-so");
    let (_st, a) = k.mo();
    let email = "tk-gia-han-muc";
    noi(&a, email).await;
    let h = k.home().remove(0);
    dieu_khien(&h, json!({"usage_table": "Gemini Models\tWeekly Limit Remaining\t0%\t2099-01-01T00:00:00Z\nGemini Models\tFive Hour Limit Remaining\t80%\t2098-01-01T00:00:00Z"}));
    let (_st2, b) = k.mo();
    for _ in 0..100 {
        if b.lien_ket().expect("liên kết").han_muc(email).is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(!b.con_tra_loi());
    assert!(!b.nghi(email).is_empty());
    assert_eq!(b.vai_tro(email), Some("loi"));
}

#[tokio::test]
async fn test_doc_han_muc_hong_chi_thu_mot_lan_moi_dot() {
    let t = Tam::moi("doc-hong");
    let (ha, hb) = (t.home(0), t.home(1));
    dieu_khien(&ha, json!({"usage_table": "dòng giả không đúng cấu trúc"}));
    let a = dung(cau_hinh(vec![ha.clone(), hb])).await;
    let dem = || nhat_ky(&ha).iter().filter(|m| {
        m["argv"].as_array().is_some_and(|v| v.iter().any(|x| x == "/usage"))
    }).count();
    let truoc = dem();
    json_cua(a.chat(&chat_body("gemini-3.8-flash-high"), false).await.expect("vẫn trả lời"));
    assert_eq!(dem(), truoc + 1);
    json_cua(a.chat(&chat_body("gemini-3.8-flash-high"), false).await.expect("lượt sau"));
    assert_eq!(dem(), truoc + 2, "đợt mới vẫn thử đọc lại");
}

#[tokio::test]
async fn test_phien_chet_thi_sang_tai_khoan_ke_va_bao_can_dang_nhap_lai() {
    let k = Kho::moi("chet");
    let (_st, a) = k.mo();
    noi(&a, "a@example.com").await;
    let ha = k.home().remove(0);
    noi(&a, "b@example.com").await;
    doi_model(&a).await;
    dieu_khien(&ha, json!({"da_dang_nhap": false}));
    let _ = fs::remove_file(Path::new(&ha).join("_agy_gia_da_dang_nhap"));
    json_cua(a.chat(&chat_body("gemini-3.8-flash-high"), false).await.expect("tài khoản kế trả lời"));
    assert_eq!(a.phien_hong(), ["a@example.com"]);
    assert_eq!((a.vai_tro("a@example.com"), a.vai_tro("b@example.com")), (Some("loi"), Some("dang_dung")));
    let nghi = a.nghi("a@example.com");
    assert!(nghi.len() == 1 && nghi[0].viec.is_empty() && nghi[0].hoi_luc.is_none() && a.nghi("b@example.com").is_empty(), "{nghi:?}");

    let (_st2, b) = k.mo();
    assert_eq!(b.phien_hong(), ["a@example.com"], "khởi động lại vẫn nhớ phiên hỏng");
    noi(&b, "a@example.com").await;
    assert!(b.phien_hong().is_empty() && b.vai_tro("a@example.com") == Some("dang_dung"), "nối lại về đúng chỗ cũ");
    assert_eq!(k.home().len(), 2, "HOME cũ đã dọn");
}

#[tokio::test]
async fn test_nhieu_tai_khoan_chi_ba_cai_lam_viec() {
    let k = Kho::moi("ba");
    let (_st, a) = k.mo();
    for i in 0..5 {
        noi(&a, &format!("tk{i}@example.com")).await;
    }
    doi_model(&a).await;
    json_cua(a.chat(&chat_body("gemini-3.8-flash-high"), false).await.expect("chat"));
    let da_hoi = k.home().iter().filter(|h| nhat_ky(h).iter().any(|m| m["argv"].as_array().is_some_and(|v| v.iter().any(|x| x == "/usage")))).count();
    assert_eq!(da_hoi, 3);
    let vai: Vec<_> = (0..5).map(|i| a.vai_tro(&format!("tk{i}@example.com")).unwrap_or("-")).collect();
    assert_eq!(vai, ["dang_dung", "du_phong", "cho", "du_tru", "du_tru"]);
}

/// Đo thật 27/12/2026: gói Pro có thêm Claude và Gemini lớn, gói thường thì không. Trước đây hỏi một tài khoản rồi áp cho tất cả.
#[tokio::test]
async fn test_model_rieng_cua_mot_goi_thi_hien_ra_va_chi_giao_cho_tai_khoan_co_no() {
    let t = Tam::moi("model-theo-goi");
    let (thuong, pro) = (t.home(0), t.home(1));
    let (chung, rieng) = (json!({"id": "gemini-chung", "nhan": "Gemini Chung"}), json!({"id": "claude-rieng", "nhan": "Claude Riêng"}));
    dieu_khien(&thuong, json!({"models": [chung]}));
    dieu_khien(&pro, json!({"models": [chung, rieng]}));
    let a = dung(cau_hinh(vec![thuong.clone(), pro.clone()])).await;
    let ids: Vec<String> = a.danh_sach_models().into_iter().map(|m| m.id).collect();
    assert_eq!(ids, ["gemini-chung", "claude-rieng"]);
    for _ in 0..3 {
        let than = json!({"model": "antigravity/claude-rieng", "messages": [{"role": "user", "content": "chào"}]});
        a.chat(&than, false).await.expect("tài khoản có model phải trả lời");
    }
    assert_eq!((luot_chat(&thuong).len(), luot_chat(&pro).len()), (0, 3));

    // Tài khoản duy nhất có model đó cạn thì nói hết lượt, không đẩy sang tài khoản không có model.
    dieu_khien(&pro, json!({"models": [rieng], "usage_table": "Claude and GPT models\tWeekly Limit Remaining\t0%\t2099-01-01T00:00:00Z"}));
    let b = dung(cau_hinh(vec![thuong.clone(), pro.clone()])).await;
    let than = json!({"model": "antigravity/claude-rieng", "messages": [{"role": "user", "content": "chào"}]});
    let l = b.chat(&than, false).await.err().expect("hết lượt");
    assert_eq!((l.ma, luot_chat(&thuong).len(), luot_chat(&pro).len()), (429, 0, 3));
}
