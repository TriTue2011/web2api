//! Chạy Grok CLI chính hãng: tải bản đã ghim, đăng nhập bằng mã, và nói chuyện qua ACP (JSON-RPC từng dòng trên stdin/stdout).

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Lines, Take};
use tokio::process::{Child, ChildStdout, Command};
use tokio::sync::mpsc;

use crate::agy_cli::DonCon;

/// Bản ghim: nâng phiên bản là đổi cả ba dòng. SHA-256 tính từ tệp có MD5 khớp `x-goog-hash` xAI công bố.
const PHIEN_BAN: &str = "1.0.116";
const BAM: &[(&str, &str)] = &[
    ("x86_64", "96b7d436d7405eb8b4da5ad5fd9f97c900b8d63175682aa41db119a5ec1c29c0"),
    ("aarch64", "a6ca2d0d93579b4f035037e791e0c2079929a4c905ce61a6fe037ce82636f07c"),
];
const TRAN_TAI: u64 = 400 * 1024 * 1024;
/// Trần đầu ra của một lượt: CLI chép lại cả lời nhắn (kèm ảnh) trong thông báo hàng đợi.
const TRAN_RA: u64 = 128 * 1024 * 1024;

/// Tắt mọi thứ CLI tự làm ngoài việc trả lời: tự cập nhật, đo từ xa, kéo kho tiện ích, tự đặt tên và tóm tắt phiên (tốn lượt).
const CAU_HINH_CLI: &str = "[cli]\nauto_update = false\n[features]\ntelemetry = false\ntitle_refresh = false\nturn_summary = false\n\
[telemetry]\ntrace_upload = false\n[marketplace]\nofficial_marketplace_auto_installed = true\ndefault_skills_installs_purged = true\n";

const LOI_DAN_MAC_DINH: &str = "You are a helpful assistant. You have no web access in this chat: when asked for live or recent information, say so instead of guessing numbers or sources.";

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Hong {
    /// Hết lượt của gói, chờ chu kỳ mới.
    HetLuot,
    QuaTai,
    /// Phiên không còn được nhận.
    Phien,
    /// Lỗi do yêu cầu của khách: đổi tài khoản cũng vậy.
    YeuCau(String),
    /// xAI đòi bản CLI mới hơn bản đang ghim.
    BanCu,
    HetGio,
    May(String),
}

fn may(tin: &str) -> Hong {
    Hong::May(tin.to_string())
}

/// Phân loại theo mã lỗi ACP và mã có cấu trúc xAI ghi trong `data`.
pub(super) fn phan_loai(e: &Value) -> Hong {
    let d = &e["data"];
    let chu = d.as_str().or_else(|| d["message"].as_str()).unwrap_or("");
    match (e["code"].as_i64(), d["http_status"].as_u64()) {
        // `subscription:free-usage-exhausted` và `…:spending-limit` là mã xAI công bố cho hai kiểu hết hạn mức.
        (Some(-32003), _) if chu.contains(":free-usage-exhausted") || chu.contains(":spending-limit") => Hong::HetLuot,
        (_, Some(426)) => Hong::BanCu,
        // -32003 bọc mọi mã HTTP của xAI: 4xx không phải về tài khoản, tốc độ hay chờ lâu thì lỗi nằm ở chính yêu cầu, 5xx là máy chủ hỏng.
        (Some(-32003), Some(400 | 404..=407 | 409..=428)) => Hong::YeuCau("yêu cầu không hợp lệ".into()),
        (Some(-32003), Some(500..=502 | 504..=599)) => may("máy chủ xAI báo lỗi"),
        (Some(-32003), _) | (_, Some(429)) => Hong::QuaTai,
        (Some(-32000), _) => Hong::Phien,
        (Some(-32602), _) => Hong::YeuCau(chu.chars().take(300).collect()),
        _ => may("Grok CLI báo lỗi"),
    }
}

// ── Bản cài ──

/// Tìm hoặc tải Grok CLI. `chi_dinh` là đường quản trị khai; không khai thì dùng bản ghim trong thư mục dữ liệu.
pub(super) async fn cai(data_dir: &Path, chi_dinh: Option<&Path>) -> Result<PathBuf, String> {
    static KHOA: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    if let Some(p) = chi_dinh {
        return if p.is_file() { Ok(p.to_path_buf()) } else { Err("GROK_CLI_BIN không trỏ tới tệp nào".into()) };
    }
    let kien_truc = std::env::consts::ARCH;
    let bam = BAM.iter().find(|b| b.0 == kien_truc).ok_or("máy này không có bản Grok CLI phù hợp")?.1;
    let thu_muc = data_dir.join("cong-cu");
    let dich = thu_muc.join(format!("grok-cli-{PHIEN_BAN}"));
    let _giu = KHOA.lock().await;
    if dich.is_file() {
        return Ok(dich);
    }
    let loi = |e: std::io::Error| format!("không ghi được Grok CLI ({:?})", e.kind());
    std::fs::create_dir_all(&thu_muc).map_err(loi)?;
    let tam = thu_muc.join(format!("grok-cli-{PHIEN_BAN}.tai"));
    let kq = tai(&format!("https://x.ai/cli/grok-{PHIEN_BAN}-linux-{kien_truc}"), &tam, bam).await;
    let xong = kq.and_then(|()| {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tam, std::fs::Permissions::from_mode(0o500)).map_err(loi)?;
        std::fs::rename(&tam, &dich).map_err(loi)
    });
    if let Err(e) = xong {
        let _ = std::fs::remove_file(&tam);
        return Err(e);
    }
    for cu in std::fs::read_dir(&thu_muc).into_iter().flatten().flatten() {
        if cu.file_name().to_string_lossy().starts_with("grok-cli-") && cu.path() != dich {
            let _ = std::fs::remove_file(cu.path());
        }
    }
    tracing::info!(module = super::ID, phien_ban = PHIEN_BAN, "đã tải Grok CLI chính hãng");
    Ok(dich)
}

async fn tai(url: &str, tam: &Path, bam: &str) -> Result<(), String> {
    let mang = |_| "không tải được Grok CLI từ x.ai; kiểm tra mạng rồi thử lại".to_string();
    let client = reqwest::Client::builder()
        .https_only(true)
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(900))
        .user_agent(concat!("web2api/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(mang)?;
    let mut r = client.get(url).send().await.and_then(reqwest::Response::error_for_status).map_err(mang)?;
    let mut f = tokio::fs::File::create(tam).await.map_err(|e| format!("không ghi được Grok CLI ({:?})", e.kind()))?;
    let (mut h, mut so) = (Sha256::new(), 0_u64);
    while let Some(k) = r.chunk().await.map_err(mang)? {
        so += k.len() as u64;
        if so > TRAN_TAI {
            return Err("tệp Grok CLI lớn bất thường nên đã bỏ".into());
        }
        h.update(&k);
        f.write_all(&k).await.map_err(|e| format!("không ghi được Grok CLI ({:?})", e.kind()))?;
    }
    f.sync_all().await.map_err(|e| format!("không ghi được Grok CLI ({:?})", e.kind()))?;
    let co: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if co == bam { Ok(()) } else { Err("tệp Grok CLI tải về không khớp mã băm đã ghim nên không dùng".into()) }
}

// ── Tiến trình ──

/// Môi trường của tiến trình con là danh sách CHO PHÉP: khoá và bí mật của máy chủ không lọt sang CLI. Mỗi lượt một
/// `GROK_HOME` tạm xoá ngay khi xong, nên lời nhắn không nằm lại trên đĩa; chỉ tệp phiên `auth` ở lại.
fn lenh(bin: &Path, auth: &Path, args: &[&str]) -> Result<(Command, DonCon), Hong> {
    use std::os::unix::fs::DirBuilderExt;
    let goc = std::env::temp_dir().join(format!("w2a_grok_{:016x}", rand::random::<u64>()));
    let tao = |p: &Path| std::fs::DirBuilder::new().mode(0o700).create(p);
    let don = DonCon { pgid: None, thu_muc: goc.clone() };
    let (nha, lam) = (goc.join("nha"), goc.join("lam"));
    let ghi = tao(&goc).and_then(|()| tao(&nha)).and_then(|()| tao(&lam)).and_then(|()| std::fs::write(nha.join("config.toml"), CAU_HINH_CLI));
    ghi.map_err(|_| may("không tạo được thư mục tạm"))?;
    let giu = std::env::vars().filter(|(k, _)| matches!(k.as_str(), "PATH" | "LANG" | "TZ" | "SSL_CERT_FILE" | "SSL_CERT_DIR" | "HTTPS_PROXY" | "NO_PROXY"));
    let mut l = Command::new(bin);
    l.args(args)
        .env_clear()
        .envs(giu)
        .env("HOME", &nha)
        .env("GROK_HOME", &nha)
        .env("GROK_AUTH_PATH", auth)
        .current_dir(&lam)
        .stdout(Stdio::piped())
        .stderr(Stdio::null()) // stderr có thể chứa mã nhóm, email
        .process_group(0)
        .kill_on_drop(true);
    Ok((l, don))
}

/// Điều CLI vừa nói.
pub(super) enum Su {
    Chu(String),
    /// Trả lời của yêu cầu đang chờ.
    Xong(Result<Value, Hong>),
}

/// Một tiến trình `grok agent stdio` không có công cụ nào: không đọc tệp, không chạy lệnh, không ra mạng ngoài xAI.
pub(super) struct Acp {
    ra: Lines<BufReader<Take<ChildStdout>>>,
    vao: mpsc::UnboundedSender<String>,
    so: u64,
    _don: DonCon,
    _con: Child,
}

impl Acp {
    /// Mở tiến trình và một phiên trò chuyện trống; trả kèm thân `session/new`.
    pub(super) async fn mo(bin: &Path, auth: &Path, model: Option<&str>, suy_nghi: &str, he_thong: Option<&str>) -> Result<(Self, Value), Hong> {
        let mut args = vec!["--no-auto-update", "agent", "--no-leader", "--effort", suy_nghi];
        if let Some(m) = model {
            args.extend(["--model", m]);
        }
        args.push("stdio");
        let (mut l, mut don) = lenh(bin, auth, &args)?;
        let mut con = l.stdin(Stdio::piped()).spawn().map_err(|_| may("không chạy được Grok CLI"))?;
        don.pgid = con.id();
        let (Some(ra), Some(mut stdin)) = (con.stdout.take(), con.stdin.take()) else { return Err(may("không nối được Grok CLI")) };
        // Ghi ở việc riêng: lời nhắn kèm ảnh lớn hơn bộ đệm ống, ghi thẳng thì hai bên chờ nhau.
        let (vao, mut hang) = mpsc::unbounded_channel::<String>();
        tokio::spawn(async move {
            while let Some(d) = hang.recv().await {
                if stdin.write_all(d.as_bytes()).await.is_err() || stdin.flush().await.is_err() {
                    break;
                }
            }
        });
        let mut a = Self { ra: BufReader::new(ra.take(TRAN_RA)).lines(), vao, so: 0, _don: don, _con: con };
        a.hoi("initialize", json!({"protocolVersion": 1, "clientCapabilities": {"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false}}))
            .await?;
        let cwd = a._don.thu_muc.join("lam");
        // CLI không nhận danh sách công cụ rỗng: cho phép đúng một công cụ rồi cấm chính nó cùng hai công cụ nó luôn chèn thêm.
        let ho_so = json!({"name": "web2api", "description": "chat", "maxTurns": 1, "agentsMd": false, "discoverSkills": false,
            "inheritSkills": false, "tools": ["todo_write"], "disallowedTools": ["todo_write", "search_tool", "use_tool"]});
        let phien = a
            .hoi("session/new", json!({"cwd": cwd, "mcpServers": [], "_meta": {
                "systemPromptOverride": he_thong.unwrap_or(LOI_DAN_MAC_DINH), "agentProfile": ho_so}}))
            .await?;
        Ok((a, phien))
    }

    pub(super) fn gui(&mut self, duong: &str, tham_so: Value) -> Result<(), Hong> {
        self.so += 1;
        self.dua(&json!({"jsonrpc": "2.0", "id": self.so, "method": duong, "params": tham_so}))
    }

    fn dua(&self, v: &Value) -> Result<(), Hong> {
        self.vao.send(format!("{v}\n")).map_err(|_| may("Grok CLI đã dừng"))
    }

    pub(super) async fn nhan(&mut self) -> Result<Su, Hong> {
        loop {
            let dong = self.ra.next_line().await.map_err(|_| may("không đọc được Grok CLI"))?.ok_or_else(|| may("Grok CLI dừng giữa chừng"))?;
            let Ok(v) = serde_json::from_str::<Value>(&dong) else { continue };
            match (v["method"].as_str(), v.get("id")) {
                (None, Some(id)) if *id == self.so => {
                    let kq = if v["error"].is_null() { Ok(v["result"].clone()) } else { Err(phan_loai(&v["error"])) };
                    return Ok(Su::Xong(kq));
                }
                // CLI xin quyền dùng công cụ: luôn từ chối. Yêu cầu khác (đọc tệp, mở terminal): không có.
                (Some("session/request_permission"), Some(id)) => {
                    self.dua(&json!({"jsonrpc": "2.0", "id": id, "result": {"outcome": {"outcome": "cancelled"}}}))?;
                }
                (Some(_), Some(id)) => {
                    self.dua(&json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "not supported"}}))?;
                }
                (Some("session/update"), None) if v["params"]["update"]["sessionUpdate"] == "agent_message_chunk" => {
                    if let Some(c) = v["params"]["update"]["content"]["text"].as_str().filter(|c| !c.is_empty()) {
                        return Ok(Su::Chu(c.to_string()));
                    }
                }
                _ => {}
            }
        }
    }

    pub(super) async fn hoi(&mut self, duong: &str, tham_so: Value) -> Result<Value, Hong> {
        self.gui(duong, tham_so)?;
        let doc = async {
            loop {
                if let Su::Xong(kq) = self.nhan().await? {
                    return kq;
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(45), doc).await.unwrap_or(Err(Hong::HetGio))
    }
}

// ── Đăng nhập ──

/// Lượt `grok login --device-auth` đang chờ người dùng đồng ý.
pub(super) struct DangNhap {
    pub(super) url: String,
    pub(super) ma: String,
    con: Child,
    _don: DonCon,
}

/// Địa chỉ duyệt CLI in ra: chỉ nhận trang tài khoản của xAI, mã nằm ngay trong địa chỉ.
pub(super) fn doc_dia_chi(dong: &str) -> Option<(String, String)> {
    let u = dong.split_whitespace().find_map(|t| reqwest::Url::parse(t).ok().filter(|u| u.scheme() == "https"))?;
    let ma = u.query_pairs().find(|(k, _)| k == "user_code")?.1.into_owned();
    let hop_le = u.host_str() == Some("accounts.x.ai") && (4..=32).contains(&ma.len()) && ma.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    hop_le.then(|| (u.to_string(), ma))
}

pub(super) async fn dang_nhap(bin: &Path, auth: &Path) -> Result<DangNhap, Hong> {
    let (mut l, mut don) = lenh(bin, auth, &["--no-auto-update", "login", "--device-auth"])?;
    // CLI in lời mời ra stderr; gộp hai ống vào một chỗ đọc.
    let mut con = l.stdin(Stdio::null()).stderr(Stdio::piped()).spawn().map_err(|_| may("không chạy được Grok CLI"))?;
    don.pgid = con.id();
    let (tx, mut rx) = mpsc::unbounded_channel();
    fn doc(ong: impl tokio::io::AsyncRead + Unpin + Send + 'static, tx: mpsc::UnboundedSender<(String, String)>) {
        tokio::spawn(async move {
            let mut d = BufReader::new(ong.take(1024 * 1024)).lines();
            // Đọc tới hết để CLI không nghẽn ống.
            while let Ok(Some(s)) = d.next_line().await {
                if let Some(m) = doc_dia_chi(&s) {
                    let _ = tx.send(m);
                }
            }
        });
    }
    if let Some(o) = con.stdout.take() {
        doc(o, tx.clone());
    }
    if let Some(o) = con.stderr.take() {
        doc(o, tx);
    }
    match tokio::time::timeout(Duration::from_secs(40), rx.recv()).await {
        Ok(Some((url, ma))) => Ok(DangNhap { url, ma, con, _don: don }),
        Ok(None) => Err(may("Grok CLI không cấp được mã")),
        Err(_) => Err(Hong::HetGio),
    }
}

impl DangNhap {
    /// Chờ CLI tự nhận phiên. `false` = bị từ chối, mã hết hạn hoặc quá `han`.
    pub(super) async fn cho(mut self, han: Duration) -> bool {
        matches!(tokio::time::timeout(han, self.con.wait()).await, Ok(Ok(st)) if st.success())
    }
}

/// Email của phiên CLI vừa ghi.
/// Mã người dùng của phiên đang lưu.
pub(super) fn ma_nguoi(auth: &Path) -> Option<String> {
    let v: Value = serde_json::from_slice(&std::fs::read(auth).ok()?).ok()?;
    v.as_object()?.values().find_map(|p| p["user_id"].as_str()).filter(|m| !m.is_empty()).map(str::to_owned)
}

pub(super) fn email_phien(auth: &Path) -> Option<String> {
    let v: Value = serde_json::from_slice(&std::fs::read(auth).ok()?).ok()?;
    v.as_object()?.values().find_map(|p| p["email"].as_str()).filter(|e| e.contains('@')).map(str::to_lowercase)
}
