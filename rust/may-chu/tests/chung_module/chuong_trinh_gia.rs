/// Ghi một chương trình giả rồi cho chạy được. Tệp đích do tiến trình `install` ghi, không phải tiến trình thử: các bài thử chạy
/// song song đều sinh tiến trình con, con vừa tách ra còn giữ tệp đang mở ghi, và hệ thống từ chối chạy tệp ấy
/// («Text file busy», 30/12: hỏng ngẫu nhiên ở cả chục gói không liên quan).
fn ghi_chuong_trinh(bin: &std::path::Path, ma: impl AsRef<[u8]>) {
    let nguon = bin.with_extension("nguon");
    std::fs::write(&nguon, ma).expect("ghi chương trình giả");
    let kq = std::process::Command::new("install").args(["-m", "755"]).arg(&nguon).arg(bin).status().expect("chạy install");
    assert!(kq.success(), "không chép được chương trình giả");
    std::fs::remove_file(nguon).expect("dọn bản nguồn");
}
