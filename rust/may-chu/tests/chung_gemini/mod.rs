//! Phần Google trả lời câu hỏi «tài khoản này có model nào» (`otAQ7b`), dùng chung cho các máy giả.

use axum::Router;
use axum::extract::Request;
use axum::middleware::{Next, from_fn};
use axum::response::IntoResponse;
use serde_json::{Value, json};

/// Thân trả lời: trạng thái tài khoản và từng model (mã, loại, tên hiển thị, số).
pub fn than_model(trang_thai: i64, models: &[(&str, &str, &str, Option<u64>)]) -> String {
    let mut than = vec![Value::Null; 22];
    than[14] = json!(trang_thai);
    than[15] = models
        .iter()
        .map(|(ma, loai, ten, so)| {
            let mut m = vec![Value::Null; 18];
            (m[0], m[1], m[11], m[17]) = (json!(ma), json!(loai), json!(ten), json!(so));
            Value::Array(m)
        })
        .collect();
    let khung = json!(["wrb.fr", "otAQ7b", Value::Array(than).to_string(), null, null, null, "generic"]);
    format!(")]}}'\n{khung}\n")
}

/// Thêm vào máy giả câu trả lời danh sách model, và trang chủ có mã phiên nếu máy giả chưa có trang chủ.
#[allow(dead_code)]
pub fn co_model(app: Router) -> Router {
    app.layer(from_fn(|req: Request, next: Next| async move {
        if req.uri().query().is_some_and(|q| q.contains("rpcids=otAQ7b")) {
            return than_model(1000, &[("ma-flash", "3 Flash", "3 Flash", None), ("ma-pro", "3 Pro", "3 Pro", None), ("ma-nhanh", "Fast", "Fast", Some(1))]).into_response();
        }
        let trang_chu = req.method() == "GET" && req.uri().path() == "/app";
        let tra = next.run(req).await;
        if trang_chu && tra.status() == 404 {
            return r#"<script>window.WIZ_global_data={"SNlM0e":"ma-phien-gia"};</script>"#.into_response();
        }
        tra
    }))
}

/// Máy giả chỉ có trang chủ và danh sách model; trả địa chỉ gốc.
#[allow(dead_code)]
pub async fn may_google() -> String {
    let lis = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("mở cổng");
    let goc = format!("http://{}", lis.local_addr().expect("địa chỉ"));
    tokio::spawn(async move { axum::serve(lis, co_model(Router::new())).await });
    goc
}
