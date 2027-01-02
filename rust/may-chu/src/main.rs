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
    // Lệnh con khôi phục quản trị: chạy một lần rồi thoát, không mở cổng. Nhật ký vận hành ra stderr để stdout chỉ
    // còn kết quả cho người vận hành.
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Lệnh con đọc tệp gửi kèm: máy chủ tự gọi để dừng được khi tệp làm bộ đọc treo.
    if args.first().map(String::as_str) == Some(may_chu::tuyen::LENH_DOC_TEP) {
        return Ok(may_chu::tuyen::doc_tep_con()?);
    }
    if args.first().map(String::as_str) == Some(may_chu::khoi_phuc_quan_tri::LENH) {
        tracing_subscriber::fmt().with_env_filter(EnvFilter::new("warn")).with_ansi(false)
            .with_writer(may_chu::che_log::DauRa(std::io::stderr)).init();
        let state = AppState::moi(CauHinh::tu_moi_truong())?;
        let ma = may_chu::khoi_phuc_quan_tri::chay(&state, &args[1..], &mut std::io::stdout(), &mut std::io::stderr()).await;
        std::process::exit(ma);
    }

    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    // Không tô màu: mã màu chen giữa tên trường và giá trị làm lớp che không nhận ra bí mật.
    tracing_subscriber::fmt().with_env_filter(filter).with_ansi(false).with_writer(may_chu::che_log::DauRa(std::io::stdout)).init();

    let cau_hinh = CauHinh::tu_moi_truong();
    let dia_chi = cau_hinh.dia_chi_nghe();
    let data_dir = cau_hinh.data_dir.clone();

    // Tráo lượt khôi phục đời 2 đang chờ trước khi mở kho. Lùi hết được
    // thì máy chủ lên với dữ liệu cũ; lùi chưa hết thì dừng, không mở kho.
    may_chu::quan_tri::sao_luu::khoi_phuc_v2::ap_dung_khoi_phuc_cho(&data_dir)?;
    if let Ok(loi) = std::fs::read_to_string(data_dir.join("khoi-phuc-loi.json")) {
        tracing::error!(loi = %loi.trim(), "Khôi phục đời 2 thất bại, đã lùi về dữ liệu cũ");
    }
    let state = AppState::moi(cau_hinh)?;
    state.kiem_tra_khoi_dong()?;

    let listener = TcpListener::bind(&dia_chi).await?;
    tracing::info!(
        phien_ban = phien_ban(),
        dia_chi = %dia_chi,
        data_dir = %data_dir.display(),
        "Khởi động web2api-may-chu"
    );

    let git_task = tokio::spawn(may_chu::api_nguon_git::chay_nen(state.clone()));
    let kenh_task = tokio::spawn(may_chu::quan_tri::kenh_vao::chay_nen(state.clone()));
    let phien_task = tokio::spawn(may_chu::api_tai_khoan::tu_dang_nhap_lai::chay_nen(state.clone()));
    let quet_task = tokio::spawn(may_chu::quan_tri::so_thiet_bi::quet::chay_nen(state.clone()));
    let app = tao_router(state);
    let serve_kq = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(cho_tin_hieu_dung())
    .await;
    git_task.abort();
    kenh_task.abort();
    phien_task.abort();
    quet_task.abort();
    serve_kq?;

    Ok(())
}
