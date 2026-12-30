#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicU64, Ordering};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{Path as AxumPath, State};
use axum::http::{HeaderMap, HeaderValue, Method, Request, StatusCode, header};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::get;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64_STD;
use serde_json::{Value, json};
use tower::ServiceExt;

use may_chu::cau_hinh::CauHinh;
use may_chu::crypto::sha256_hex;
use may_chu::{AppState, tao_router};

const KHOA_QT: &str = "khoa-quan-tri-git-0001";
const KHOA_KHACH: &str = "w2a_khach_git_00000000000000000000000000001";
const SHA_COMMIT_1: &str = "1111111111111111111111111111111111111111";
const SHA_COMMIT_2: &str = "2222222222222222222222222222222222222222";
const SHA_TREE_1: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const SHA_TREE_2: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const SHA_MOD_DIR_1: &str = "cccccccccccccccccccccccccccccccccccccccc";
const SHA_MOD_DIR_2: &str = "dddddddddddddddddddddddddddddddddddddddd";

struct ThuMucTam {
    duong_dan: PathBuf,
}

impl ThuMucTam {
    fn tao(nhan: &str) -> Self {
        static DEM: AtomicU64 = AtomicU64::new(0);
        let id = DEM.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let dir = std::env::temp_dir().join(format!("w2a-git-test-{nhan}-{pid}-{id}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("tạo thư mục tạm");
        Self { duong_dan: dir }
    }

    fn path(&self) -> &Path {
        &self.duong_dan
    }
}

impl Drop for ThuMucTam {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.duong_dan);
    }
}

fn git_sha1(du_lieu: &[u8]) -> String {
    use sha1::{Digest as _, Sha1};

    let mut hasher = Sha1::new();
    let header = format!("blob {}\0", du_lieu.len());
    hasher.update(header.as_bytes());
    hasher.update(du_lieu);
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(40);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(hex, "{b:02x}");
    }
    hex
}

fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffff_u32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xedb8_8320_u32 & mask);
        }
    }
    !crc
}

/// Đóng gói gzip hợp lệ bằng khối stored (`BTYPE=0`) cho dữ liệu kiểm thử.
fn nen_gzip_stored(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 64);
    out.extend_from_slice(&[0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0xff]);
    let chunks: Vec<&[u8]> = if data.is_empty() {
        vec![&[][..]]
    } else {
        data.chunks(65_535).collect()
    };
    for (i, chunk) in chunks.iter().enumerate() {
        let bfinal = u8::from(i + 1 == chunks.len());
        out.push(bfinal); // BTYPE = 00
        let len = u16::try_from(chunk.len()).expect("chunk <= 65535");
        let nlen = !len;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&nlen.to_le_bytes());
        out.extend_from_slice(chunk);
    }
    out.extend_from_slice(&crc32_ieee(data).to_le_bytes());
    let isize_val = (data.len() & 0xffff_ffff) as u32;
    out.extend_from_slice(&isize_val.to_le_bytes());
    out
}

fn tao_tar_gz_module(prefix: &str, mod_id: &str, files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut tar = Vec::new();
    for &(rel, content) in files {
        let full = format!("{prefix}/modules/{mod_id}/{rel}");
        let mut h = [0_u8; 512];
        let nb = full.as_bytes();
        h[..nb.len()].copy_from_slice(nb);
        h[100..108].copy_from_slice(b"0000644\0");
        h[108..116].copy_from_slice(b"0000000\0");
        h[116..124].copy_from_slice(b"0000000\0");
        let sz_str = format!("{:011o}\0", content.len());
        h[124..136].copy_from_slice(sz_str.as_bytes());
        h[136..148].copy_from_slice(b"00000000000\0");
        h[148..156].fill(b' ');
        h[156] = b'0';
        h[257..263].copy_from_slice(b"ustar\0");
        h[263..265].copy_from_slice(b"00");
        let sum: u64 = h.iter().map(|&b| u64::from(b)).sum();
        let chk = format!("{sum:06o}\0 ");
        h[148..156].copy_from_slice(chk.as_bytes());
        tar.extend_from_slice(&h);
        tar.extend_from_slice(content);
        let rem = content.len() % 512;
        if rem != 0 {
            tar.resize(tar.len() + (512 - rem), 0);
        }
    }
    tar.resize(tar.len() + 1024, 0);
    nen_gzip_stored(&tar)
}

fn tao_app(data_dir: &Path, git_api: Option<&str>) -> (AppState, Router) {
    let mut env = HashMap::new();
    env.insert("WEB2API_DATA".to_string(), data_dir.display().to_string());
    env.insert("WEB2API_ADMIN_KEY".to_string(), KHOA_QT.to_string());
    env.insert("WEB2API_TEST_CHO_PHEP_LOOPBACK".to_string(), "1".to_string());
    if let Some(api) = git_api {
        env.insert("WEB2API_GITHUB_API".to_string(), api.to_string());
    }
    let cfg = CauHinh::tu_tra_cuu(|k| env.get(k).cloned());
    let bam_khach = sha256_hex(KHOA_KHACH.as_bytes());
    let khoa_khach = json!({
        "khoa": [{
            "id": "khach-1",
            "nhan": "Khách thử",
            "bat": true,
            "pham_vi": ["chat"],
            "bam": bam_khach
        }]
    });
    fs::write(
        data_dir.join("khoa_khach.json"),
        serde_json::to_vec_pretty(&khoa_khach).expect("json"),
    )
    .expect("ghi khoa_khach.json");
    let state = AppState::moi(cfg).expect("tạo AppState");
    let router = tao_router(state.clone());
    (state, router)
}

async fn gui_req(
    router: &Router,
    method: Method,
    uri: &str,
    bearer: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, HeaderMap, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(tk) = bearer {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {tk}"));
    }
    let req = if let Some(val) = body {
        builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&val).expect("serialize")))
            .expect("build req")
    } else {
        builder.body(Body::empty()).expect("build req")
    };
    let resp = router.clone().oneshot(req).await.expect("oneshot");
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = to_bytes(resp.into_body(), 1024 * 1024)
        .await
        .expect("read body");
    let json: Value = serde_json::from_slice(&bytes).expect("json body");
    (status, headers, json)
}

fn manifest_demo(phien_ban: &str, mang_ra: &[&str]) -> Vec<u8> {
    let val = json!({
        "id": "demo-mod",
        "ten": "Demo Module",
        "mo_ta": "Module kiểm thử git",
        "loai": "tien_ich",
        "giao_thuc": "tu_tao",
        "tien_to": "demo",
        "hang": "B",
        "phien_ban": phien_ban,
        "truong_cau_hinh": [],
        "tai_nguyen": { "mang_ra": mang_ra }
    });
    serde_json::to_vec_pretty(&val).expect("serialize manifest")
}

#[derive(Default)]
struct MockGitHubState {
    commit_sha: String,
    tree_sha: String,
    mod_dir_sha: String,
    verified: bool,
    manifest_bytes: Vec<u8>,
    module_py_bytes: Vec<u8>,
    tar_manifest_bytes: Option<Vec<u8>>,
    tar_module_py_bytes: Option<Vec<u8>>,
    redirect_tarball_to: Option<String>,
}

async fn mock_commit(State(st): State<Arc<Mutex<MockGitHubState>>>) -> Response {
    let g = st.lock().expect("lock");
    Json(json!({
        "sha": g.commit_sha,
        "commit": {
            "author": { "name": "Tester" },
            "message": "test commit",
            "verification": { "verified": g.verified },
            "tree": { "sha": g.tree_sha }
        }
    }))
    .into_response()
}

async fn mock_tree(State(st): State<Arc<Mutex<MockGitHubState>>>) -> Response {
    let g = st.lock().expect("lock");
    let mf_sha = git_sha1(&g.manifest_bytes);
    let py_sha = git_sha1(&g.module_py_bytes);
    Json(json!({
        "truncated": false,
        "tree": [
            { "path": "modules/demo-mod", "type": "tree", "mode": "040000", "sha": g.mod_dir_sha },
            { "path": "modules/demo-mod/manifest.json", "type": "blob", "mode": "100644", "sha": mf_sha, "size": g.manifest_bytes.len() },
            { "path": "modules/demo-mod/module.py", "type": "blob", "mode": "100644", "sha": py_sha, "size": g.module_py_bytes.len() }
        ]
    }))
    .into_response()
}

async fn mock_blob(
    State(st): State<Arc<Mutex<MockGitHubState>>>,
    AxumPath((_owner, _repo, sha)): AxumPath<(String, String, String)>,
) -> Response {
    let g = st.lock().expect("lock");
    let mf_sha = git_sha1(&g.manifest_bytes);
    let py_sha = git_sha1(&g.module_py_bytes);
    let bytes = if sha == mf_sha {
        g.manifest_bytes.clone()
    } else if sha == py_sha {
        g.module_py_bytes.clone()
    } else {
        return (StatusCode::NOT_FOUND, Json(json!({ "message": "not found" }))).into_response();
    };
    Json(json!({
        "encoding": "base64",
        "content": B64_STD.encode(&bytes)
    }))
    .into_response()
}

async fn mock_tarball(State(st): State<Arc<Mutex<MockGitHubState>>>) -> Response {
    let g = st.lock().expect("lock");
    if let Some(ref target) = g.redirect_tarball_to {
        let mut resp = (StatusCode::FOUND, "").into_response();
        resp.headers_mut().insert(
            header::LOCATION,
            HeaderValue::from_str(target).expect("location header"),
        );
        return resp;
    }
    let mf = g.tar_manifest_bytes.as_deref().unwrap_or(&g.manifest_bytes);
    let py = g.tar_module_py_bytes.as_deref().unwrap_or(&g.module_py_bytes);
    let gz = tao_tar_gz_module(
        "owner-repo-deadbeef",
        "demo-mod",
        &[("manifest.json", mf), ("module.py", py)],
    );
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/x-gzip")],
        gz,
    )
        .into_response()
}

async fn khoi_chay_mock_github(st: Arc<Mutex<MockGitHubState>>) -> String {
    let app = Router::new()
        .route("/repos/{owner}/{repo}/commits/{branch}", get(mock_commit))
        .route("/repos/{owner}/{repo}/git/trees/{sha}", get(mock_tree))
        .route("/repos/{owner}/{repo}/git/blobs/{sha}", get(mock_blob))
        .route("/repos/{owner}/{repo}/tarball/{sha}", get(mock_tarball))
        .with_state(st);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock github");
    let addr = listener.local_addr().expect("local addr");
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{addr}")
}

#[tokio::test]
async fn test_xac_thuc_401_403_405_va_no_store_moi_tuyen() {
    let tmp = ThuMucTam::tao("auth");
    let (_, router) = tao_app(tmp.path(), None);

    for (method, uri) in [
        (Method::GET, "/api/nguon-git"),
        (Method::PUT, "/api/nguon-git"),
        (Method::POST, "/api/nguon-git/cai/demo-mod"),
        (Method::GET, "/api/nguon-git/nguon"),
        (Method::POST, "/api/nguon-git/nguon"),
        (Method::PUT, "/api/nguon-git/nguon/phu-1"),
        (Method::DELETE, "/api/nguon-git/nguon/phu-1"),
    ] {
        let (st_401, hd_401, _) = gui_req(&router, method.clone(), uri, None, None).await;
        assert_eq!(st_401, StatusCode::UNAUTHORIZED, "{method} {uri}");
        assert_eq!(
            hd_401.get(header::CACHE_CONTROL).and_then(|v| v.to_str().ok()),
            Some("no-store")
        );

        let (st_403, _, _) = gui_req(&router, method.clone(), uri, Some(KHOA_KHACH), None).await;
        assert_eq!(st_403, StatusCode::FORBIDDEN, "{method} {uri}");
    }

    for (method, uri, allow_mong_doi) in [
        (Method::DELETE, "/api/nguon-git", "GET, PUT"),
        (Method::GET, "/api/nguon-git/cai/demo-mod", "POST"),
        (Method::DELETE, "/api/nguon-git/nguon", "GET, POST"),
        (Method::GET, "/api/nguon-git/nguon/phu-1", "PUT, DELETE"),
    ] {
        let (st, hd, _) = gui_req(&router, method, uri, Some(KHOA_QT), None).await;
        assert_eq!(st, StatusCode::METHOD_NOT_ALLOWED, "{uri}");
        assert_eq!(
            hd.get(header::ALLOW).and_then(|v| v.to_str().ok()),
            Some(allow_mong_doi)
        );
        assert_eq!(
            hd.get(header::CACHE_CONTROL).and_then(|v| v.to_str().ok()),
            Some("no-store")
        );
    }
}

#[tokio::test]
async fn test_get_put_nguon_git_che_xoa_token_va_kiem_400() {
    let tmp = ThuMucTam::tao("cfg");
    let (_, router) = tao_app(tmp.path(), None);

    // Chưa cấu hình -> cau_hinh: null
    let (st, _, j) = gui_req(&router, Method::GET, "/api/nguon-git", Some(KHOA_QT), None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(j["cau_hinh"].is_null());
    assert!(j["trang_thai"].is_object());

    // Lưu cấu hình + token
    let (st, _, j) = gui_req(
        &router,
        Method::PUT,
        "/api/nguon-git",
        Some(KHOA_QT),
        Some(json!({
            "repo": "TriTue2011/web2api",
            "nhanh": "main",
            "thu_muc": "modules",
            "chu_ky_giay": 600,
            "token": "ghp_secret_token_9999"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(j["cau_hinh"]["token"], "…9999");
    assert_eq!(j["cau_hinh"]["token_nguon"], "da_luu");
    assert!(tmp.path().join("bi_mat/_nguon_git.json").exists());

    // Không gửi khoá "token" -> giữ token cũ
    let (st, _, j) = gui_req(
        &router,
        Method::PUT,
        "/api/nguon-git",
        Some(KHOA_QT),
        Some(json!({ "chu_ky_giay": 900 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(j["cau_hinh"]["chu_ky_giay"], 900);
    assert_eq!(j["cau_hinh"]["token"], "…9999");

    // Xoá token bằng chuỗi rỗng ""
    let (st, _, j) = gui_req(
        &router,
        Method::PUT,
        "/api/nguon-git",
        Some(KHOA_QT),
        Some(json!({ "token": "" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(j["cau_hinh"]["token"].is_null());
    assert!(!tmp.path().join("bi_mat/_nguon_git.json").exists());

    // Lưu lại rồi xoá bằng null
    let (st, _, _) = gui_req(
        &router,
        Method::PUT,
        "/api/nguon-git",
        Some(KHOA_QT),
        Some(json!({ "token": "ghp_another_token_1234" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(tmp.path().join("bi_mat/_nguon_git.json").exists());

    let (st, _, j) = gui_req(
        &router,
        Method::PUT,
        "/api/nguon-git",
        Some(KHOA_QT),
        Some(json!({ "token": null })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(j["cau_hinh"]["token"].is_null());
    assert!(!tmp.path().join("bi_mat/_nguon_git.json").exists());

    // Kiểm lỗi 400
    for body_sai in [
        json!({ "repo": "../evil" }),
        json!({ "repo": "a/b/c" }),
        json!({ "nhanh": "../main" }),
        json!({ "thu_muc": "modules/../x" }),
        json!({ "chu_ky_giay": 0 }),
        json!({ "chu_ky_giay": 86_401 }),
        json!({ "chu_ky_giay": true }),
    ] {
        let (st, _, _) =
            gui_req(&router, Method::PUT, "/api/nguon-git", Some(KHOA_QT), Some(body_sai)).await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
    }
}

#[tokio::test]
async fn test_dong_bo_chu_ky_cai_hai_buoc_duyet_quyen_va_sai_bam() {
    let tmp = ThuMucTam::tao("sync-install");
    let mf_v1 = manifest_demo("1.0.0", &[]);
    let py_v1 = b"def tao():\n    return 1\n".to_vec();
    let mock_st = Arc::new(Mutex::new(MockGitHubState {
        commit_sha: SHA_COMMIT_1.to_string(),
        tree_sha: SHA_TREE_1.to_string(),
        mod_dir_sha: SHA_MOD_DIR_1.to_string(),
        verified: false,
        manifest_bytes: mf_v1.clone(),
        module_py_bytes: py_v1.clone(),
        tar_manifest_bytes: None,
        tar_module_py_bytes: None,
        redirect_tarball_to: None,
    }));
    let api_url = khoi_chay_mock_github(Arc::clone(&mock_st)).await;
    let (state, router) = tao_app(tmp.path(), Some(&api_url));

    // Bật tu_dong + yeu_cau_chu_ky khi commit chưa verified -> không tự cài
    let (st, _, _) = gui_req(
        &router,
        Method::PUT,
        "/api/nguon-git",
        Some(KHOA_QT),
        Some(json!({
            "repo": "owner/repo",
            "nhanh": "main",
            "thu_muc": "modules",
            "chu_ky_giay": 300,
            "tu_dong": true,
            "yeu_cau_chu_ky": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    state.nguon_git.dong_bo_tat_ca(&state).await;
    assert!(!tmp.path().join("modules/demo-mod").exists());
    let tb = state.nguon_git.thong_bao(&state);
    let ghi_chu = tb["danh_sach"][0]["ghi_chu"].as_str().unwrap_or("");
    assert!(ghi_chu.contains("chữ ký"), "ghi_chu thực tế: {ghi_chu}");

    // Tắt tu_dong, thử cài tay 2 bước (NV61)
    let (st, _, _) = gui_req(
        &router,
        Method::PUT,
        "/api/nguon-git",
        Some(KHOA_QT),
        Some(json!({ "tu_dong": false })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // Bước 1: 409 can_xac_nhan_cai_moi (JSON trực tiếp, không bọc {"error": ...})
    let (st, _, j) = gui_req(
        &router,
        Method::POST,
        "/api/nguon-git/cai/demo-mod",
        Some(KHOA_QT),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(j["ok"], false);
    assert_eq!(j["ma"], "can_xac_nhan_cai_moi");
    assert!(j.get("error").is_none());
    let ma_xn = j["ma_xac_nhan"].as_str().expect("ma_xac_nhan").to_string();

    // Bước 2: cài thành công
    let (st, _, j) = gui_req(
        &router,
        Method::POST,
        "/api/nguon-git/cai/demo-mod",
        Some(KHOA_QT),
        Some(json!({ "xac_nhan": true, "ma_xac_nhan": ma_xn })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(j["ok"], true);
    assert!(tmp.path().join("modules/demo-mod/manifest.json").exists());
    assert!(tmp.path().join("modules/demo-mod/module.py").exists());
    assert!(tmp.path().join("modules/demo-mod/.nguon.json").exists());

    // Bản cập nhật xin thêm quyền mang_ra -> 409 can_duyet_quyen
    let mf_v2 = manifest_demo("2.0.0", &["api.example.com"]);
    let py_v2 = b"def tao():\n    return 2\n".to_vec();
    {
        let mut g = mock_st.lock().expect("lock");
        g.commit_sha = SHA_COMMIT_2.to_string();
        g.tree_sha = SHA_TREE_2.to_string();
        g.mod_dir_sha = SHA_MOD_DIR_2.to_string();
        g.verified = true;
        g.manifest_bytes = mf_v2;
        g.module_py_bytes = py_v2.clone();
    }
    state.nguon_git.dong_bo_tat_ca(&state).await;

    let (st, _, j) = gui_req(
        &router,
        Method::POST,
        "/api/nguon-git/cai/demo-mod",
        Some(KHOA_QT),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(j["ok"], false);
    assert_eq!(j["ma"], "can_duyet_quyen");
    assert!(j.get("error").is_none());
    let them = j["diff"]["them"].clone();
    assert!(!them.as_array().expect("them array").is_empty());

    // Thiếu xac_nhan_lan_2 -> 409
    let (st, _, _) = gui_req(
        &router,
        Method::POST,
        "/api/nguon-git/cai/demo-mod",
        Some(KHOA_QT),
        Some(json!({
            "chap_nhan_quyen_them": them,
            "sha_commit": SHA_COMMIT_2
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);

    // Đủ xac_nhan_lan_2 -> 200
    let (st, _, j) = gui_req(
        &router,
        Method::POST,
        "/api/nguon-git/cai/demo-mod",
        Some(KHOA_QT),
        Some(json!({
            "chap_nhan_quyen_them": them,
            "sha_commit": SHA_COMMIT_2,
            "xac_nhan_lan_2": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(j["ok"], true);
    assert_eq!(j["duyet_quyen"], true);
    assert!(j["duyet_hang_b"].is_object());
    assert_eq!(
        fs::read(tmp.path().join("modules/demo-mod/module.py")).expect("read module.py"),
        py_v2
    );

    // Kiểm tra SHA-1 lệch trong tarball -> 422
    {
        let mut g = mock_st.lock().expect("lock");
        g.tar_module_py_bytes = Some(b"def tao():\n    return 999\n".to_vec());
    }
    let (st, _, _) = gui_req(
        &router,
        Method::POST,
        "/api/nguon-git/cai/demo-mod",
        Some(KHOA_QT),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn test_tu_dong_cai_khi_commit_verified() {
    let tmp = ThuMucTam::tao("auto-verified");
    let mock_st = Arc::new(Mutex::new(MockGitHubState {
        commit_sha: SHA_COMMIT_1.to_string(),
        tree_sha: SHA_TREE_1.to_string(),
        mod_dir_sha: SHA_MOD_DIR_1.to_string(),
        verified: true,
        manifest_bytes: manifest_demo("1.0.0", &[]),
        module_py_bytes: b"def tao():\n    return 42\n".to_vec(),
        tar_manifest_bytes: None,
        tar_module_py_bytes: None,
        redirect_tarball_to: None,
    }));
    let api_url = khoi_chay_mock_github(Arc::clone(&mock_st)).await;
    let (state, router) = tao_app(tmp.path(), Some(&api_url));

    let (st, _, _) = gui_req(
        &router,
        Method::PUT,
        "/api/nguon-git",
        Some(KHOA_QT),
        Some(json!({
            "repo": "owner/repo",
            "nhanh": "main",
            "thu_muc": "modules",
            "chu_ky_giay": 300,
            "tu_dong": true,
            "yeu_cau_chu_ky": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    state.nguon_git.dong_bo_tat_ca(&state).await;
    assert!(tmp.path().join("modules/demo-mod/manifest.json").exists());
    assert!(tmp.path().join("modules/demo-mod/.nguon.json").exists());
}

#[tokio::test]
async fn test_redirect_tarball_bo_header_authorization() {
    let tmp = ThuMucTam::tao("redirect");
    let mf = manifest_demo("1.0.0", &[]);
    let py = b"def tao():\n    return 7\n".to_vec();
    let gz = tao_tar_gz_module(
        "owner-repo-deadbeef",
        "demo-mod",
        &[("manifest.json", &mf), ("module.py", &py)],
    );

    let captured_auth: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(Some("chua-goi".to_string())));
    let cap_clone = Arc::clone(&captured_auth);
    let gz_clone = gz.clone();
    let target_app = Router::new().route(
        "/tarball.gz",
        get(move |headers: HeaderMap| {
            let cap = Arc::clone(&cap_clone);
            let data = gz_clone.clone();
            async move {
                let auth = headers
                    .get(header::AUTHORIZATION)
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_string);
                *cap.lock().expect("lock") = auth;
                (
                    StatusCode::OK,
                    [(header::CONTENT_TYPE, "application/x-gzip")],
                    data,
                )
                    .into_response()
            }
        }),
    );
    let target_listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind target");
    let target_addr = target_listener.local_addr().expect("target addr");
    tokio::spawn(async move {
        let _ = axum::serve(target_listener, target_app).await;
    });

    let mock_st = Arc::new(Mutex::new(MockGitHubState {
        commit_sha: SHA_COMMIT_1.to_string(),
        tree_sha: SHA_TREE_1.to_string(),
        mod_dir_sha: SHA_MOD_DIR_1.to_string(),
        verified: true,
        manifest_bytes: mf,
        module_py_bytes: py,
        tar_manifest_bytes: None,
        tar_module_py_bytes: None,
        redirect_tarball_to: Some(format!("http://{target_addr}/tarball.gz")),
    }));
    let api_url = khoi_chay_mock_github(Arc::clone(&mock_st)).await;
    let (state, router) = tao_app(tmp.path(), Some(&api_url));

    let (st, _, _) = gui_req(
        &router,
        Method::PUT,
        "/api/nguon-git",
        Some(KHOA_QT),
        Some(json!({
            "repo": "owner/repo",
            "token": "ghp_bi_mat_khong_duoc_chuyen_huong"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    state.nguon_git.dong_bo_tat_ca(&state).await;

    let (st, _, j) = gui_req(
        &router,
        Method::POST,
        "/api/nguon-git/cai/demo-mod",
        Some(KHOA_QT),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    let ma_xn = j["ma_xac_nhan"].as_str().expect("ma_xac_nhan");

    let (st, _, j) = gui_req(
        &router,
        Method::POST,
        "/api/nguon-git/cai/demo-mod",
        Some(KHOA_QT),
        Some(json!({ "xac_nhan": true, "ma_xac_nhan": ma_xn })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(j["ok"], true);
    assert!(
        captured_auth.lock().expect("lock").is_none(),
        "Authorization header phải bị loại bỏ khi redirect sang authority khác"
    );
}

#[tokio::test]
async fn test_xoa_nguon_phu_ghi_danh_sach_hong_thi_nguon_va_token_con_nguyen() {
    use std::os::unix::fs::PermissionsExt as _;
    let tmp = ThuMucTam::tao("xoa-nguon-ghi-hong");
    fs::write(
        tmp.path().join("nguon_git_nguon.json"),
        json!({"nguon": [{"id": "phu", "repo": "mau/phu"}]}).to_string(),
    )
    .expect("ghi nguồn phụ");
    fs::create_dir_all(tmp.path().join("bi_mat")).expect("tạo bi_mat");
    let tep_token = tmp.path().join("bi_mat/_nguon_git_phu.json");
    fs::write(&tep_token, json!({"token": "token-gia"}).to_string()).expect("ghi token giả");
    let (_, router) = tao_app(tmp.path(), None);
    // Thư mục chỉ đọc: ghi danh sách hỏng, token chưa được xoá.
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o555)).expect("chặn ghi");
    // Tài khoản đặc quyền vẫn ghi được vào thư mục chỉ đọc: không dựng được tình huống thì bỏ qua (GitHub chạy tài khoản thường).
    let thu = tmp.path().join("thu-quyen");
    if fs::File::create_new(&thu).is_ok() {
        fs::remove_file(thu).expect("dọn tệp thử");
        fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o755)).expect("mở ghi lại");
        return;
    }
    let (st, _, _) = gui_req(&router, Method::DELETE, "/api/nguon-git/nguon/phu", Some(KHOA_QT), None).await;
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o755)).expect("mở ghi lại");
    assert_eq!(st, StatusCode::INTERNAL_SERVER_ERROR);
    let ds: Value =
        serde_json::from_slice(&fs::read(tmp.path().join("nguon_git_nguon.json")).unwrap()).unwrap();
    assert_eq!(ds["nguon"][0]["id"], "phu", "nguồn còn nguyên khi ghi danh sách hỏng");
    assert!(tep_token.is_file(), "token còn nguyên khi ghi danh sách hỏng");
}

#[tokio::test]
async fn test_xoa_nguon_phu_xoa_token_hong_thi_danh_sach_duoc_phuc_hoi() {
    let tmp = ThuMucTam::tao("xoa-nguon-token-hong");
    fs::write(
        tmp.path().join("nguon_git_nguon.json"),
        json!({"nguon": [{"id": "phu", "repo": "mau/phu"}]}).to_string(),
    )
    .expect("ghi nguồn phụ");
    // Đường token là thư mục: xoá token chắc chắn hỏng sau khi ghi danh sách.
    fs::create_dir_all(tmp.path().join("bi_mat/_nguon_git_phu.json")).expect("chặn xoá token");
    let (_, router) = tao_app(tmp.path(), None);
    let (st, _, _) = gui_req(&router, Method::DELETE, "/api/nguon-git/nguon/phu", Some(KHOA_QT), None).await;
    assert_eq!(st, StatusCode::INTERNAL_SERVER_ERROR);
    let ds: Value =
        serde_json::from_slice(&fs::read(tmp.path().join("nguon_git_nguon.json")).unwrap()).unwrap();
    assert_eq!(ds["nguon"][0]["id"], "phu", "danh sách được phục hồi khi xoá token hỏng");
}

#[tokio::test]
async fn test_xoa_lai_nguon_phu_con_token_sau_khi_khoi_dong_lai() {
    let tmp = ThuMucTam::tao("xoa-nguon-con-token");
    // Máy chủ dừng sau khi ghi danh sách nhưng chưa xoá token và trạng thái.
    fs::write(
        tmp.path().join("nguon_git_nguon.json"),
        json!({"nguon": []}).to_string(),
    )
    .expect("ghi danh sách rỗng");
    fs::create_dir_all(tmp.path().join("bi_mat")).expect("tạo bi_mat");
    let tep_token = tmp.path().join("bi_mat/_nguon_git_phu.json");
    fs::write(&tep_token, json!({"token": "token-gia"}).to_string()).expect("ghi token giả");
    let tep_tt = tmp.path().join("nguon_git_trang_thai_nguon.json");
    fs::write(
        &tep_tt,
        json!({"nguon": {"phu": {"commit": {"sha": SHA_COMMIT_2}}}}).to_string(),
    )
    .expect("ghi trạng thái cũ");
    let (_, router) = tao_app(tmp.path(), None);
    let uri = "/api/nguon-git/nguon/phu";
    let (st, _, res) = gui_req(&router, Method::DELETE, uri, Some(KHOA_QT), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(res, json!({"ok": true, "id": "phu"}));
    assert!(!tep_token.exists(), "đã xoá token còn sót");
    let tt: Value = serde_json::from_slice(&fs::read(&tep_tt).unwrap()).unwrap();
    assert!(tt["nguon"].get("phu").is_none(), "đã dọn trạng thái cũ");
    let (st, _, _) = gui_req(&router, Method::DELETE, uri, Some(KHOA_QT), None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn test_cai_khi_chua_cau_hinh_nguon_git() {
    let tmp = ThuMucTam::tao("chua-co-nguon");
    let (_, router) = tao_app(tmp.path(), None);
    let (st, _, loi) = gui_req(
        &router,
        Method::POST,
        "/api/nguon-git/cai/demo-mod",
        Some(KHOA_QT),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert!(loi.to_string().contains("chưa cấu hình nguồn git"));
}

#[tokio::test]
async fn test_cai_co_than_thieu_content_type() {
    let tmp = ThuMucTam::tao("cai-thieu-content-type");
    let (_, router) = tao_app(tmp.path(), None);
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/nguon-git/cai/demo-mod")
        .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT}"))
        .body(Body::from(
            json!({
                "sha_commit": SHA_COMMIT_1,
                "chap_nhan_quyen_them": [],
                "xac_nhan_lan_2": true
            })
            .to_string(),
        ))
        .expect("tạo yêu cầu");
    let resp = router.oneshot(req).await.expect("gửi yêu cầu");
    assert_eq!(resp.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
}

#[tokio::test]
async fn test_thong_bao_module_chi_co_o_nguon_phu() {
    let tmp = ThuMucTam::tao("module-nguon-phu");
    fs::write(
        tmp.path().join("nguon_git_nguon.json"),
        json!({"nguon": [{"id": "phu", "repo": "mau/phu"}]}).to_string(),
    )
    .expect("ghi nguồn phụ");
    fs::write(
        tmp.path().join("nguon_git_trang_thai_nguon.json"),
        json!({
            "nguon": {
                "phu": {
                    "commit": {"sha": SHA_COMMIT_2},
                    "modules": [{"id": "demo-mod", "tree_sha": SHA_MOD_DIR_2}]
                }
            }
        })
        .to_string(),
    )
    .expect("ghi trạng thái nguồn phụ");
    let (state, _) = tao_app(tmp.path(), None);
    let tb = state.nguon_git.thong_bao(&state);
    assert_eq!(tb["so_moi"], 1);
    assert_eq!(tb["danh_sach"][0]["id"], "demo-mod");
    assert_eq!(tb["danh_sach"][0]["nguon_id"], "phu");
    assert_eq!(tb["danh_sach"][0]["trang_thai"], "moi");
}

#[tokio::test]
async fn test_da_go_van_luu_nguon_phu_khi_ghi_nguon_chinh_hong() {
    let tmp = ThuMucTam::tao("da-go-loi-ghi-chinh");
    fs::write(
        tmp.path().join("nguon_git_nguon.json"),
        json!({"nguon": [{"id": "phu", "repo": "mau/phu"}]}).to_string(),
    )
    .expect("ghi nguồn phụ");
    let tep_phu = tmp.path().join("nguon_git_trang_thai_nguon.json");
    fs::write(
        &tep_phu,
        json!({
            "nguon": {
                "phu": {
                    "modules": [{"id": "demo-mod", "tree_sha": SHA_MOD_DIR_2}]
                }
            }
        })
        .to_string(),
    )
    .expect("ghi trạng thái phụ");
    let (state, _) = tao_app(tmp.path(), None);
    fs::create_dir(tmp.path().join("nguon_git_trang_thai.json"))
        .expect("chặn ghi trạng thái chính");
    assert!(state.nguon_git.da_go(&state.cau_hinh, "demo-mod").is_err());
    let tt: Value = serde_json::from_slice(&fs::read(tep_phu).unwrap()).unwrap();
    assert_eq!(tt["nguon"]["phu"]["da_go"]["demo-mod"], SHA_MOD_DIR_2);
}

#[tokio::test]
async fn test_dong_bo_tat_ca_ton_trong_han_cho_rieng() {
    let tmp = ThuMucTam::tao("han-cho-rieng");
    let dem_chinh = Arc::new(AtomicU64::new(0));
    let dem_phu = Arc::new(AtomicU64::new(0));
    let chinh = dem_chinh.clone();
    let phu = dem_phu.clone();
    let app = Router::new()
        .route(
            "/repos/mau/chinh/commits/main",
            get(move || {
                let dem = chinh.clone();
                async move {
                    dem.fetch_add(1, Ordering::Relaxed);
                    StatusCode::CONFLICT
                }
            }),
        )
        .route(
            "/repos/mau/phu/commits/main",
            get(move || {
                let dem = phu.clone();
                async move {
                    dem.fetch_add(1, Ordering::Relaxed);
                    (StatusCode::TOO_MANY_REQUESTS, [(header::RETRY_AFTER, "3600")])
                }
            }),
        );
    let lang_nghe = tokio::net::TcpListener::bind("localhost:0").await.unwrap();
    let api = format!("http://{}", lang_nghe.local_addr().unwrap());
    let may_chu = tokio::spawn(async move {
        axum::serve(lang_nghe, app).await.unwrap();
    });
    fs::write(
        tmp.path().join("nguon_git.json"),
        json!({"repo": "mau/chinh"}).to_string(),
    )
    .expect("ghi nguồn chính");
    fs::write(
        tmp.path().join("nguon_git_nguon.json"),
        json!({"nguon": [{"id": "phu", "repo": "mau/phu"}]}).to_string(),
    )
    .expect("ghi nguồn phụ");
    let (state, _) = tao_app(tmp.path(), Some(&api));
    state.nguon_git.dong_bo_tat_ca(&state).await;
    state.nguon_git.dong_bo_tat_ca(&state).await;
    may_chu.abort();
    assert_eq!(dem_chinh.load(Ordering::Relaxed), 2);
    assert_eq!(dem_phu.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn test_hai_nguon_trung_id_module() {
    let tmp = ThuMucTam::tao("trung-id-module");
    fs::write(
        tmp.path().join("nguon_git.json"),
        json!({"repo": "mau/chinh"}).to_string(),
    )
    .expect("ghi nguồn chính");
    fs::write(
        tmp.path().join("nguon_git_nguon.json"),
        json!({"nguon": [{"id": "phu", "repo": "mau/phu"}]}).to_string(),
    )
    .expect("ghi nguồn phụ");
    fs::write(
        tmp.path().join("nguon_git_trang_thai.json"),
        json!({
            "commit": {"sha": SHA_COMMIT_1},
            "modules": [{"id": "demo-mod", "tree_sha": SHA_MOD_DIR_1}]
        })
        .to_string(),
    )
    .expect("ghi trạng thái nguồn chính");
    fs::write(
        tmp.path().join("nguon_git_trang_thai_nguon.json"),
        json!({
            "nguon": {
                "phu": {
                    "commit": {"sha": SHA_COMMIT_2},
                    "modules": [{"id": "demo-mod", "tree_sha": SHA_MOD_DIR_2}]
                }
            }
        })
        .to_string(),
    )
    .expect("ghi trạng thái nguồn phụ");
    let (state, _) = tao_app(tmp.path(), None);
    let tb = state.nguon_git.thong_bao(&state);
    let ds = tb["danh_sach"].as_array().expect("danh sách");
    assert_eq!(ds.len(), 2);
    assert!(ds.iter().any(|m| m["id"] == "demo-mod" && m["nguon_id"] == "chinh"));
    assert!(ds.iter().any(|m| m["id"] == "demo-mod" && m["nguon_id"] == "phu"));

    let thu_muc = tmp.path().join("modules/demo-mod");
    fs::create_dir_all(&thu_muc).expect("tạo thư mục module");
    fs::write(thu_muc.join("manifest.json"), manifest_demo("1.0.0", &[]))
        .expect("ghi manifest");
    fs::write(
        thu_muc.join(".nguon.json"),
        json!({"nguon_id": "chinh", "tree_sha": SHA_MOD_DIR_1}).to_string(),
    )
    .expect("ghi nguồn đã cài");
    let tb = state.nguon_git.thong_bao(&state);
    assert_eq!(tb["moi_nhat"], json!(["demo-mod"]));
    assert_eq!(tb["so_moi"], 0);
    assert_eq!(tb["danh_sach"], json!([]));
}

#[tokio::test]
async fn test_cai_module_trung_id_phai_chon_nguon() {
    let tmp = ThuMucTam::tao("cai-trung-nguon");
    fs::write(
        tmp.path().join("nguon_git.json"),
        json!({"repo": "mau/chinh"}).to_string(),
    )
    .expect("ghi nguồn chính");
    fs::write(
        tmp.path().join("nguon_git_nguon.json"),
        json!({"nguon": [{"id": "phu", "repo": "mau/phu"}]}).to_string(),
    )
    .expect("ghi nguồn phụ");
    let tt = json!({
        "commit": {"sha": SHA_COMMIT_1},
        "modules": [{"id": "demo-mod", "tree_sha": SHA_MOD_DIR_1}]
    });
    fs::write(
        tmp.path().join("nguon_git_trang_thai.json"),
        tt.to_string(),
    )
    .expect("ghi trạng thái chính");
    fs::write(
        tmp.path().join("nguon_git_trang_thai_nguon.json"),
        json!({"nguon": {"phu": tt}}).to_string(),
    )
    .expect("ghi trạng thái phụ");
    let (_, router) = tao_app(tmp.path(), None);
    let (st, _, loi) = gui_req(
        &router,
        Method::POST,
        "/api/nguon-git/cai/demo-mod",
        Some(KHOA_QT),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert!(loi.to_string().contains("gửi thêm nguon_id"));
    assert!(!tmp.path().join("modules/demo-mod").exists());
}

#[tokio::test]
async fn test_cai_lai_module_tu_nguon_da_go_tra_409() {
    let tmp = ThuMucTam::tao("cai-nguon-da-go");
    let thu_muc = tmp.path().join("modules/demo-mod");
    fs::create_dir_all(&thu_muc).expect("tạo thư mục module");
    fs::write(thu_muc.join("manifest.json"), manifest_demo("1.0.0", &[]))
        .expect("ghi manifest");
    let cu = json!({"nguon_id": "phu", "tree_sha": SHA_MOD_DIR_1}).to_string();
    fs::write(thu_muc.join(".nguon.json"), &cu).expect("ghi nguồn đã cài");
    let (_, router) = tao_app(tmp.path(), None);
    let (st, _, loi) = gui_req(
        &router,
        Method::POST,
        "/api/nguon-git/cai/demo-mod",
        Some(KHOA_QT),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert!(loi.to_string().contains("đã cài từ nguồn"));
    assert_eq!(fs::read_to_string(thu_muc.join(".nguon.json")).unwrap(), cu);
}

#[tokio::test]
async fn test_nguon_da_go_trung_id_voi_nguon_chinh() {
    let tmp = ThuMucTam::tao("nguon-da-go-trung-id");
    fs::write(
        tmp.path().join("nguon_git.json"),
        json!({"repo": "mau/chinh"}).to_string(),
    )
    .expect("ghi nguồn chính");
    fs::write(
        tmp.path().join("nguon_git_trang_thai.json"),
        json!({
            "commit": {"sha": SHA_COMMIT_1},
            "modules": [{"id": "demo-mod", "tree_sha": SHA_MOD_DIR_1}]
        })
        .to_string(),
    )
    .expect("ghi trạng thái nguồn chính");
    let thu_muc = tmp.path().join("modules/demo-mod");
    fs::create_dir_all(&thu_muc).expect("tạo thư mục module");
    fs::write(thu_muc.join("manifest.json"), manifest_demo("1.0.0", &[]))
        .expect("ghi manifest");
    fs::write(
        thu_muc.join(".nguon.json"),
        json!({
            "nguon_id": "phu",
            "tree_sha": SHA_MOD_DIR_2,
            "sha_commit": SHA_COMMIT_2
        })
        .to_string(),
    )
    .expect("ghi nguồn đã cài");
    let (state, _) = tao_app(tmp.path(), None);
    let tb = state.nguon_git.thong_bao(&state);
    assert_eq!(tb["so_moi"], 0);
    let ds = tb["danh_sach"].as_array().expect("danh sách");
    assert_eq!(ds.len(), 1);
    assert_eq!(ds[0]["nguon_id"], "phu");
    assert_eq!(ds[0]["trang_thai"], "nguon_da_go");
}

#[tokio::test]
async fn test_crud_nhieu_nguon_va_chan_chinh() {
    let tmp = ThuMucTam::tao("multi-source");
    let (state, router) = tao_app(tmp.path(), None);

    // Chặn id "chinh"
    let (st, _, _) = gui_req(
        &router,
        Method::POST,
        "/api/nguon-git/nguon",
        Some(KHOA_QT),
        Some(json!({ "id": "chinh", "repo": "owner/repo" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    let (st, _, _) = gui_req(
        &router,
        Method::PUT,
        "/api/nguon-git/nguon/chinh",
        Some(KHOA_QT),
        Some(json!({ "repo": "owner/repo" })),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    let (st, _, _) = gui_req(
        &router,
        Method::DELETE,
        "/api/nguon-git/nguon/chinh",
        Some(KHOA_QT),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    // Thêm nguồn phụ
    let (st, _, j) = gui_req(
        &router,
        Method::POST,
        "/api/nguon-git/nguon",
        Some(KHOA_QT),
        Some(json!({
            "id": "phu-1",
            "repo": "owner/extra",
            "token": "ghp_extra_token_5678"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(j["id"], "phu-1");
    assert_eq!(j["token"], "…5678");

    // Trùng id -> 409
    let (st, _, _) = gui_req(
        &router,
        Method::POST,
        "/api/nguon-git/nguon",
        Some(KHOA_QT),
        Some(json!({ "id": "phu-1", "repo": "owner/extra2" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);

    // GET danh sách
    let (st, _, j) = gui_req(
        &router,
        Method::GET,
        "/api/nguon-git/nguon",
        Some(KHOA_QT),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(j["nguon"].as_array().expect("nguon array").len(), 1);

    // PUT giữ token khi vắng khoá "token"
    let (st, _, j) = gui_req(
        &router,
        Method::PUT,
        "/api/nguon-git/nguon/phu-1",
        Some(KHOA_QT),
        Some(json!({ "chu_ky_giay": 1200 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(j["chu_ky_giay"], 1200);
    assert_eq!(j["token"], "…5678");

    // Giả lập module đã cài từ nguồn "phu-1"
    let mod_dir = tmp.path().join("modules/demo-mod");
    fs::create_dir_all(&mod_dir).expect("mkdir");
    fs::write(mod_dir.join("manifest.json"), manifest_demo("1.0.0", &[])).expect("manifest");
    fs::write(
        mod_dir.join(".nguon.json"),
        serde_json::to_vec(&json!({
            "nguon_id": "phu-1",
            "repo": "owner/extra",
            "sha_commit": SHA_COMMIT_1
        }))
        .expect("nguon json"),
    )
    .expect("ghi .nguon.json");

    // DELETE nguồn phụ -> giữ nguyên module đã cài, báo nguon_da_go
    let (st, _, j) = gui_req(
        &router,
        Method::DELETE,
        "/api/nguon-git/nguon/phu-1",
        Some(KHOA_QT),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(j["ok"], true);
    assert!(mod_dir.exists());
    assert!(!tmp.path().join("bi_mat/_nguon_git_phu-1.json").exists());
    let tb = state.nguon_git.thong_bao(&state);
    assert!(
        tb["danh_sach"]
            .as_array()
            .expect("danh_sach")
            .iter()
            .any(|x| x["id"] == "demo-mod" && x["trang_thai"] == "nguon_da_go")
    );
}

#[tokio::test]
async fn test_nguon_phu_hien_trong_danh_sach_va_than_khong_json_bi_415() {
    let tmp = ThuMucTam::tao("phu-danh-sach");
    fs::write(
        tmp.path().join("nguon_git_nguon.json"),
        serde_json::to_vec(&json!({ "nguon": [{ "id": "phu-1", "repo": "owner/extra" }] })).expect("json"),
    )
    .expect("ghi nguồn phụ");
    fs::write(
        tmp.path().join("nguon_git_trang_thai_nguon.json"),
        serde_json::to_vec(&json!({
            "nguon": {
                "phu-1": {
                    "commit": { "sha": SHA_COMMIT_1 },
                    "modules": [{ "id": "demo-mod", "ten": "Demo Module", "tree_sha": SHA_TREE_1, "phien_ban": "1.0.0" }]
                }
            }
        }))
        .expect("json"),
    )
    .expect("ghi trạng thái nguồn phụ");
    let (state, router) = tao_app(tmp.path(), None);
    let tb = state.nguon_git.thong_bao(&state);
    assert!(
        tb["danh_sach"]
            .as_array()
            .expect("danh_sach")
            .iter()
            .any(|x| x["id"] == "demo-mod" && x["trang_thai"] == "moi")
    );

    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/nguon-git/cai/demo-mod")
        .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT}"))
        .header(header::CONTENT_TYPE, "text/plain")
        .body(Body::from("{\"sha_commit\":\"abc\"}"))
        .expect("build req");
    let resp = router.clone().oneshot(req).await.expect("oneshot");
    assert_eq!(resp.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
}

/// Đang chờ hết hạn mức 1 giờ mà quản trị đưa token mới thì vòng nền phải đồng bộ lại ngay.
#[tokio::test]
async fn test_doi_token_thi_vong_nen_dong_bo_ngay() {
    let tmp = ThuMucTam::tao("doi-token");
    let dem: [Arc<AtomicU64>; 2] = std::array::from_fn(|_| Arc::new(AtomicU64::new(0)));
    let mut app = Router::new();
    for (d, repo) in dem.iter().zip(["chinh", "phu"]) {
        let d = d.clone();
        app = app.route(&format!("/repos/mau/{repo}/commits/main"), get(move || {
            let d = d.clone();
            async move {
                d.fetch_add(1, Ordering::Relaxed);
                (StatusCode::TOO_MANY_REQUESTS, [(header::RETRY_AFTER, "3600")])
            }
        }));
    }
    let lang_nghe = tokio::net::TcpListener::bind("localhost:0").await.unwrap();
    let api = format!("http://{}", lang_nghe.local_addr().unwrap());
    let may_chu = tokio::spawn(async move { axum::serve(lang_nghe, app).await.unwrap() });
    fs::write(tmp.path().join("nguon_git.json"), json!({"repo": "mau/chinh"}).to_string()).unwrap();
    fs::write(
        tmp.path().join("nguon_git_nguon.json"),
        json!({"nguon": [{"id": "phu", "repo": "mau/phu"}]}).to_string(),
    ).unwrap();
    let (state, router) = tao_app(tmp.path(), Some(&api));
    let nen = tokio::spawn(may_chu::api_nguon_git::chay_nen(state));
    let doi_toi = async |so: u64| {
        for _ in 0..100 {
            if dem.iter().all(|d| d.load(Ordering::Relaxed) >= so) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        dem.iter().map(|d| d.load(Ordering::Relaxed)).collect::<Vec<_>>()
    };
    assert_eq!(doi_toi(1).await, [1, 1]);
    for duong in ["/api/nguon-git", "/api/nguon-git/nguon/phu"] {
        let than = json!({"repo": if duong.ends_with("phu") { "mau/phu" } else { "mau/chinh" }, "token": "token-gia-moi"});
        let (st, _, j) = gui_req(&router, Method::PUT, duong, Some(KHOA_QT), Some(than)).await;
        assert_eq!(st, StatusCode::OK, "{j}");
    }
    assert_eq!(doi_toi(2).await, [2, 2], "token mới không phải chờ hạn của token cũ");
    nen.abort();
    may_chu.abort();
}

#[tokio::test]
async fn test_cau_hinh_nguon_phu_hong_duoc_giu_sang_hong() {
    let tmp = ThuMucTam::tao("phu-hong");
    fs::write(tmp.path().join("nguon_git_nguon.json"), "{hong").expect("ghi tệp hỏng");
    let (_state, router) = tao_app(tmp.path(), None);
    let (st, _, j) = gui_req(&router, Method::GET, "/api/nguon-git/nguon", Some(KHOA_QT), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(j["nguon"].as_array().expect("nguon array").len(), 0);
    assert!(tmp.path().join("nguon_git_nguon.json.hong").exists());
}

#[tokio::test]
async fn test_danh_sach_nguon_phu_khong_doc_duoc_thi_khong_ghi_de() {
    let tmp = ThuMucTam::tao("phu-khong-doc-duoc");
    let tep = tmp.path().join("nguon_git_nguon.json");
    let (_state, router) = tao_app(tmp.path(), None);
    let them = || json!({ "id": "moi", "repo": "owner/moi" });
    // Đúng JSON nhưng thiếu danh sách: thêm nguồn phải bị từ chối, bản cũ còn nguyên.
    let cu = json!({"nguon": "sai kiểu", "ghi_chu": "giữ"}).to_string();
    fs::write(&tep, &cu).expect("ghi tệp sai cấu trúc");
    let (st, _, _) = gui_req(&router, Method::POST, "/api/nguon-git/nguon", Some(KHOA_QT), Some(them())).await;
    assert_eq!(st, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(fs::read_to_string(&tep).expect("đọc lại"), cu);
    // Lỗi đọc khác «không có tệp».
    fs::remove_file(&tep).expect("gỡ tệp thử");
    fs::create_dir(&tep).expect("chặn đọc");
    let (st, _, _) = gui_req(&router, Method::POST, "/api/nguon-git/nguon", Some(KHOA_QT), Some(them())).await;
    assert_eq!(st, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(tep.is_dir());
}

#[tokio::test]
async fn test_put_nguon_chinh_khong_doc_duoc_cau_hinh_cu_thi_khong_ghi() {
    use std::os::unix::fs::PermissionsExt as _;
    let tmp = ThuMucTam::tao("chinh-khong-doc-duoc");
    let tep = tmp.path().join("nguon_git.json");
    let cu = json!({"repo": "owner/cu"}).to_string();
    fs::write(&tep, &cu).expect("ghi cấu hình cũ");
    fs::set_permissions(&tep, fs::Permissions::from_mode(0o000)).expect("chặn đọc");
    // Tài khoản đặc quyền vẫn đọc được: không dựng được tình huống thì bỏ qua (GitHub chạy tài khoản thường).
    if fs::read(&tep).is_ok() {
        return;
    }
    let (_state, router) = tao_app(tmp.path(), None);
    let (st, _, _) = gui_req(&router, Method::PUT, "/api/nguon-git", Some(KHOA_QT), Some(json!({ "repo": "owner/moi" }))).await;
    fs::set_permissions(&tep, fs::Permissions::from_mode(0o600)).expect("mở đọc lại");
    assert_eq!(st, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(fs::read_to_string(&tep).expect("đọc lại"), cu);
}

#[tokio::test]
async fn test_da_go_danh_dau_ca_nguon_phu_khong_con_trong_cau_hinh_doc_duoc() {
    let tmp = ThuMucTam::tao("da-go-cau-hinh-hong");
    let tep_phu = tmp.path().join("nguon_git_trang_thai_nguon.json");
    fs::write(&tep_phu, json!({"nguon": {"phu": {"modules": [{"id": "demo-mod", "tree_sha": SHA_MOD_DIR_2}]}}}).to_string()).expect("ghi trạng thái phụ");
    let (state, _) = tao_app(tmp.path(), None);
    fs::create_dir(tmp.path().join("nguon_git_nguon.json")).expect("chặn đọc danh sách nguồn");
    state.nguon_git.da_go(&state.cau_hinh, "demo-mod").expect("ghi dấu đã gỡ");
    let tt: Value = serde_json::from_slice(&fs::read(tep_phu).unwrap()).unwrap();
    assert_eq!(tt["nguon"]["phu"]["da_go"]["demo-mod"], SHA_MOD_DIR_2);
}

#[tokio::test]
async fn test_doi_repo_nguon_phu_thi_trang_thai_cu_mat_ca_tren_dia() {
    let tmp = ThuMucTam::tao("doi-repo-phu");
    fs::write(tmp.path().join("nguon_git_nguon.json"), json!({"nguon": [{"id": "phu", "repo": "owner/cu"}]}).to_string()).expect("ghi nguồn phụ");
    let tep_phu = tmp.path().join("nguon_git_trang_thai_nguon.json");
    fs::write(&tep_phu, json!({"nguon": {"phu": {"modules": [{"id": "demo-mod", "tree_sha": SHA_MOD_DIR_2}]}}}).to_string()).expect("ghi trạng thái phụ");
    let (_state, router) = tao_app(tmp.path(), None);
    let (st, _, _) = gui_req(&router, Method::PUT, "/api/nguon-git/nguon/phu", Some(KHOA_QT), Some(json!({ "repo": "owner/moi" }))).await;
    assert_eq!(st, StatusCode::OK);
    let tt: Value = serde_json::from_slice(&fs::read(tep_phu).unwrap()).unwrap();
    assert!(tt["nguon"].get("phu").is_none(), "trạng thái repo cũ còn trên đĩa: {tt}");
}

#[tokio::test]
async fn test_put_luu_token_hong_thi_hoan_tac_cau_hinh() {
    let tmp = ThuMucTam::tao("put-token-hong");
    let (_state, router) = tao_app(tmp.path(), None);
    let (st, _, _) = gui_req(
        &router,
        Method::POST,
        "/api/nguon-git/nguon",
        Some(KHOA_QT),
        Some(json!({ "id": "phu-1", "repo": "owner/cu" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // Đường tệp token là thư mục: ghi token chắc chắn hỏng.
    let tep_token = tmp.path().join("bi_mat/_nguon_git_phu-1.json");
    fs::create_dir_all(&tep_token).expect("tạo thư mục chặn tệp token");
    let (st, _, _) = gui_req(
        &router,
        Method::PUT,
        "/api/nguon-git/nguon/phu-1",
        Some(KHOA_QT),
        Some(json!({ "repo": "owner/moi", "token": "ghp_token_moi_1234" })),
    )
    .await;
    assert_eq!(st, StatusCode::INTERNAL_SERVER_ERROR);

    let (st, _, j) = gui_req(&router, Method::GET, "/api/nguon-git/nguon", Some(KHOA_QT), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(j["nguon"][0]["repo"], "owner/cu", "cấu hình phải được hoàn tác");

    fs::remove_dir(&tep_token).expect("gỡ thư mục chặn");
    let (st, _, j) = gui_req(
        &router,
        Method::PUT,
        "/api/nguon-git/nguon/phu-1",
        Some(KHOA_QT),
        Some(json!({ "repo": "owner/moi", "token": "ghp_token_moi_1234" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(j["repo"], "owner/moi");
}

#[tokio::test]
async fn test_delete_xoa_token_hong_thi_giu_nguon_de_thu_lai() {
    let tmp = ThuMucTam::tao("delete-token-hong");
    let (_state, router) = tao_app(tmp.path(), None);
    let (st, _, _) = gui_req(
        &router,
        Method::POST,
        "/api/nguon-git/nguon",
        Some(KHOA_QT),
        Some(json!({ "id": "phu-1", "repo": "owner/extra", "token": "ghp_extra_token_5678" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // Thay tệp token bằng thư mục: xoá token chắc chắn hỏng.
    let tep_token = tmp.path().join("bi_mat/_nguon_git_phu-1.json");
    fs::remove_file(&tep_token).expect("xoá tệp token");
    fs::create_dir(&tep_token).expect("tạo thư mục chặn tệp token");
    let (st, _, _) = gui_req(
        &router,
        Method::DELETE,
        "/api/nguon-git/nguon/phu-1",
        Some(KHOA_QT),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::INTERNAL_SERVER_ERROR);

    let (st, _, j) = gui_req(&router, Method::GET, "/api/nguon-git/nguon", Some(KHOA_QT), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(j["nguon"].as_array().expect("nguon array").len(), 1, "nguồn phải còn để thử lại");

    fs::remove_dir(&tep_token).expect("gỡ thư mục chặn");
    let (st, _, j) = gui_req(
        &router,
        Method::DELETE,
        "/api/nguon-git/nguon/phu-1",
        Some(KHOA_QT),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(j["ok"], true);
}
