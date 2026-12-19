//! Điểm vào nhị phân `web2api-may-chu`.

#![forbid(unsafe_code)]

use tokio::net::TcpListener;
use tracing_subscriber::EnvFilter;

use may_chu::cau_hinh::CauHinh;
use may_chu::{AppState, phien_ban, tao_router};

async fn cho_tin_hieu_dung() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        } else {
            std::future::pending::<()>().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {},
        () = terminate => {},
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    let cau_hinh = CauHinh::tu_moi_truong();
    let dia_chi = cau_hinh.dia_chi_nghe();
    let data_dir = cau_hinh.data_dir.clone();

    let state = AppState::moi(cau_hinh)?;
    state.kiem_tra_khoi_dong()?;

    let listener = TcpListener::bind(&dia_chi).await?;
    tracing::info!(
        phien_ban = phien_ban(),
        dia_chi = %dia_chi,
        data_dir = %data_dir.display(),
        "Khởi động web2api-may-chu"
    );

    let app = tao_router(state);
    axum::serve(listener, app.into_make_service_with_connect_info::<std::net::SocketAddr>())
        .with_graceful_shutdown(cho_tin_hieu_dung())
        .await?;

    Ok(())
}
