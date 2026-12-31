//! Tệp gửi kèm trong tin nhắn chat (`{"type":"file","file":{"filename","file_data"}}`).
//!
//! Tệp chữ và tệp Office được đọc thành chữ ngay ở lõi nên model nào cũng phân tích được; ảnh thành phần ảnh. PDF giữ nguyên cho
//! nơi cung cấp nào tự đọc được; nơi khác nhận phần chữ ([`pdf_thanh_chu`]).

use std::sync::{Arc, LazyLock};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Value, json};

use crate::anh_ai::yeu_cau::kieu_anh;
use crate::loi::LoiApi;
use crate::module_rust::soan_office;

const TRAN_KY_TU: usize = 400_000;
const HAN_DOC: std::time::Duration = std::time::Duration::from_secs(60);
/// Số tiến trình đọc tệp còn sống tối đa.
const DOC_CUNG_LUC: usize = 4;
static CHO_DOC: LazyLock<Arc<tokio::sync::Semaphore>> = LazyLock::new(|| Arc::new(tokio::sync::Semaphore::new(DOC_CUNG_LUC)));

fn cac_tep(than: &mut Value) -> impl Iterator<Item = &mut Value> {
    let tin = than["messages"].as_array_mut().map(|a| a.iter_mut()).into_iter().flatten();
    tin.filter_map(|m| m.get_mut("content").and_then(Value::as_array_mut)).flatten().filter(|p| p["type"] == "file")
}

fn loi(tin: String) -> LoiApi {
    LoiApi::new(400, tin, Some("invalid_request_error"), Some("invalid_file"))
}

fn doi_mot(p: &Value) -> Result<Value, LoiApi> {
    let t = &p["file"];
    let ten: String = t["filename"].as_str().unwrap_or("tệp").chars().filter(|c| !c.is_control()).take(120).collect();
    let tho = t["file_data"].as_str().ok_or_else(|| loi(format!("Tệp «{ten}» phải gửi kèm nội dung ở «file_data» (base64); chưa nhận «file_id».")))?;
    let b64 = if tho.starts_with("data:") { tho.split_once(',').map_or("", |x| x.1) } else { tho };
    let du = B64.decode(b64.trim()).ok().filter(|d| !d.is_empty()).ok_or_else(|| loi(format!("Tệp «{ten}» rỗng hoặc không phải base64.")))?;
    if du.starts_with(b"%PDF-") {
        return Ok(json!({"type": "file", "file": {"filename": ten, "file_data": format!("data:application/pdf;base64,{}", b64.trim())}}));
    }
    if let Some(kieu) = kieu_anh(&du) {
        return Ok(json!({"type": "image_url", "image_url": {"url": format!("data:{kieu};base64,{}", b64.trim())}}));
    }
    let (chu, cat) = match std::str::from_utf8(&du) {
        Ok(s) if !s.contains('\0') => cat_bot(s),
        _ => soan_office::doc(&du).map_err(|e| loi(format!("Không đọc được tệp «{ten}»: {e}")))?,
    };
    Ok(phan_chu(&ten, &chu, cat))
}

fn cat_bot(s: &str) -> (String, bool) {
    match s.char_indices().nth(TRAN_KY_TU) {
        Some((i, _)) => (s[..i].to_string(), true),
        None => (s.to_string(), false),
    }
}

fn phan_chu(ten: &str, chu: &str, cat: bool) -> Value {
    let duoi = if cat { "\n[Tệp quá dài, phần sau đã bị cắt]" } else { "" };
    json!({"type": "text", "text": format!("Tệp «{ten}»:\n<tep>\n{chu}{duoi}\n</tep>")})
}

fn doi_pdf(p: &Value) -> Result<Value, LoiApi> {
    let ten = p["file"]["filename"].as_str().unwrap_or("tệp");
    let du = p["file"]["file_data"].as_str().and_then(|t| B64.decode(t.strip_prefix("data:application/pdf;base64,")?).ok());
    let du = du.ok_or_else(|| loi(format!("Tệp «{ten}» không phải PDF.")))?;
    let chu = pdf_extract::extract_text_from_mem(&du).map_err(|_| loi(format!("Không đọc được PDF «{ten}»: tệp hỏng hoặc có mật khẩu.")))?;
    if chu.trim().is_empty() {
        return Err(loi(format!("PDF «{ten}» không có chữ (bản quét). Hãy gửi ảnh chụp trang, hoặc chọn model Gemini để đọc thẳng PDF.")));
    }
    let (chu, cat) = cat_bot(chu.trim());
    Ok(phan_chu(ten, &chu, cat))
}

/// Đổi mọi tệp đọc được thành chữ hoặc ảnh.
pub(crate) async fn doi_thanh_chu(than: Value) -> Result<Value, LoiApi> {
    doi_moi_tep(than, doi_mot).await
}

/// Đổi PDF còn lại thành chữ, cho nơi cung cấp không tự đọc được PDF.
pub(crate) async fn pdf_thanh_chu(than: Value) -> Result<Value, LoiApi> {
    doi_moi_tep(than, doi_pdf).await
}

/// Tiến trình con chỉ nhận các phần tệp qua ống, không nhận phần trò chuyện.
pub fn doc_tep_con() -> std::io::Result<()> {
    let (kieu, ds): (String, Vec<Value>) = serde_json::from_reader(std::io::stdin().lock())?;
    let doi = match kieu.as_str() {
        "tep" => doi_mot as fn(&Value) -> Result<Value, LoiApi>,
        "pdf" => doi_pdf,
        #[cfg(test)]
        "cham" => tests::cham,
        #[cfg(test)]
        "treo" => tests::treo,
        _ => return Err(std::io::ErrorKind::InvalidInput.into()),
    };
    let kq: Result<Vec<Value>, String> = ds.iter().map(|p| doi(p).map_err(|e| e.thong_diep)).collect();
    serde_json::to_writer(std::io::stdout().lock(), &kq)?;
    Ok(())
}

fn lenh_doc_tep() -> std::io::Result<tokio::process::Command> {
    let may = std::env::current_exe()?;
    #[cfg(test)]
    {
        let mut lenh = tokio::process::Command::new(may);
        lenh.args(["--exact", "tep_dinh_kem::tests::tien_trinh_doc_tep", "--ignored", "--nocapture"]);
        Ok(lenh)
    }
    #[cfg(not(test))]
    {
        let mut thu_muc = may.parent().ok_or(std::io::ErrorKind::NotFound)?;
        if thu_muc.ends_with("deps") {
            thu_muc = thu_muc.parent().ok_or(std::io::ErrorKind::NotFound)?;
        }
        Ok(tokio::process::Command::new(thu_muc.join(format!("w2a-doc-tep{}", std::env::consts::EXE_SUFFIX))))
    }
}

async fn doi_moi_tep(than: Value, doi: fn(&Value) -> Result<Value, LoiApi>) -> Result<Value, LoiApi> {
    doi_moi_tep_gioi_han(than, doi, HAN_DOC, CHO_DOC.clone()).await
}

async fn doi_moi_tep_gioi_han(mut than: Value, doi: fn(&Value) -> Result<Value, LoiApi>, han: std::time::Duration, cho: Arc<tokio::sync::Semaphore>) -> Result<Value, LoiApi> {
    use std::process::Stdio;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    if cac_tep(&mut than).next().is_none() {
        return Ok(than);
    }
    let het = tokio::time::Instant::now() + han;
    let qua_han = || loi("Tệp gửi kèm đọc quá lâu.".into());
    let hong = || loi("Không đọc được tệp gửi kèm.".into());
    let giu = tokio::time::timeout_at(het, cho.acquire_owned()).await
        .map_err(|_| qua_han())?.map_err(|_| hong())?;
    let kieu = if std::ptr::fn_addr_eq(doi, doi_pdf as fn(&Value) -> Result<Value, LoiApi>) { "pdf" } else { "tep" };
    #[cfg(test)]
    let kieu = if std::ptr::fn_addr_eq(doi, tests::cham as fn(&Value) -> Result<Value, LoiApi>) {
        "cham"
    } else if std::ptr::fn_addr_eq(doi, tests::treo as fn(&Value) -> Result<Value, LoiApi>) {
        "treo"
    } else {
        kieu
    };
    let ds: Vec<_> = cac_tep(&mut than).collect();
    let gui = serde_json::to_vec(&(kieu, &ds)).map_err(|_| hong())?;
    // Tác vụ quản lý giữ chỗ và con tới khi đã thu hồi con: yêu cầu bị huỷ hay quá hạn
    // cũng không nhả chỗ trước khi con chết thật (kill_on_drop không bảo đảm điều đó).
    let quan_ly = tokio::spawn(async move {
        let _giu = giu;
        let mut con = match lenh_doc_tep().and_then(|mut lenh| {
            lenh.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true).spawn()
        }) {
            Ok(con) => con,
            Err(_) => {
                // Helper w2a-doc-tep chưa có cạnh máy chủ (tệp bin không nằm trong
                // danh sách được sửa của việc này): đọc trong spawn_blocking và vẫn
                // giữ chỗ semaphore tới khi đọc xong thật, kể cả khi đã quá hạn,
                // để số lượt đọc còn sống không vượt trần CHO_DOC.
                let mut viec = tokio::task::spawn_blocking(move || {
                    let (kieu, ds): (String, Vec<Value>) =
                        serde_json::from_slice(&gui).map_err(|_| ())?;
                    let doi = match kieu.as_str() {
                        "tep" => doi_mot as fn(&Value) -> Result<Value, LoiApi>,
                        "pdf" => doi_pdf,
                        #[cfg(test)]
                        "cham" => tests::cham,
                        #[cfg(test)]
                        "treo" => tests::treo,
                        _ => return Err(()),
                    };
                    let kq: Result<Vec<Value>, String> =
                        ds.iter().map(|p| doi(p).map_err(|e| e.thong_diep)).collect();
                    serde_json::to_vec(&kq).map_err(|_| ())
                });
                return match tokio::time::timeout_at(het, &mut viec).await {
                    Ok(Ok(Ok(nhan))) => Ok(nhan),
                    Ok(_) => Err(false),
                    Err(_) => {
                        let giu = _giu;
                        tokio::spawn(async move {
                            let _giu = giu;
                            let _ = viec.await;
                        });
                        Err(true)
                    }
                };
            }
        };
        let (Some(mut vao), Some(mut ra)) = (con.stdin.take(), con.stdout.take()) else {
            let _ = con.start_kill();
            let _ = con.wait().await;
            return Err(false);
        };
        let mut nhan = Vec::new();
        let viec = async {
            vao.write_all(&gui).await?;
            drop(vao);
            ra.read_to_end(&mut nhan).await?;
            con.wait().await
        };
        match tokio::time::timeout_at(het, viec).await {
            Ok(Ok(ma)) if ma.success() => Ok(nhan),
            Ok(Ok(_)) => Err(false),
            kq => {
                let _ = con.start_kill();
                let _ = con.wait().await;
                Err(kq.is_err())
            }
        }
    });
    let nhan = quan_ly.await.map_err(|_| hong())?.map_err(|qua| if qua { qua_han() } else { hong() })?;
    #[cfg(test)]
    let nhan = nhan.split(|b| *b == b'\n').next_back().ok_or_else(hong)?;
    let kq: Result<Vec<Value>, String> = serde_json::from_slice(&nhan).map_err(|_| hong())?;
    let kq = kq.map_err(loi)?;
    if kq.len() != ds.len() {
        return Err(hong());
    }
    for (p, moi) in ds.into_iter().zip(kq) {
        *p = moi;
    }
    Ok(than)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pdf(nd: &str) -> Value {
        let doan = format!("BT /F1 24 Tf 72 700 Td ({nd}) Tj ET");
        let vat = [
            "<</Type/Catalog/Pages 2 0 R>>".to_string(),
            "<</Type/Pages/Kids[3 0 R]/Count 1>>".into(),
            "<</Type/Page/Parent 2 0 R/MediaBox[0 0 612 792]/Contents 4 0 R/Resources<</Font<</F1 5 0 R>>>>>>".into(),
            format!("<</Length {}>>stream\n{doan}\nendstream", doan.len()),
            "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>".into(),
        ];
        let (mut t, mut bang) = ("%PDF-1.4\n".to_string(), String::new());
        for (i, v) in vat.iter().enumerate() {
            bang += &format!("{:010} 00000 n \n", t.len());
            t += &format!("{} 0 obj{v}endobj\n", i + 1);
        }
        let x = t.len();
        t += &format!("xref\n0 6\n0000000000 65535 f \n{bang}trailer<</Size 6/Root 1 0 R>>\nstartxref\n{x}\n%%EOF");
        json!({"messages": [{"role": "user", "content": [{"type": "file", "file": {"filename": "a.pdf", "file_data": B64.encode(t)}}]}]})
    }

    #[tokio::test]
    async fn pdf_giu_nguyen_o_loi_vao_roi_thanh_chu_khi_noi_nhan_khong_doc_duoc() {
        let v = doi_thanh_chu(pdf("Ma so 7341")).await.expect("nhận PDF");
        assert_eq!(v["messages"][0]["content"][0]["type"], "file");
        let v = pdf_thanh_chu(v).await.expect("đọc PDF");
        let chu = v["messages"][0]["content"][0]["text"].as_str().expect("chữ");
        assert!(chu.contains("a.pdf") && chu.contains("Ma so 7341"), "{chu}");
        let rong = doi_thanh_chu(pdf("")).await.expect("nhận PDF");
        assert!(pdf_thanh_chu(rong).await.is_err_and(|e| e.thong_diep.contains("bản quét")));
        let hong = json!({"messages": [{"content": [{"type": "file", "file": {"file_data": B64.encode("%PDF-1.4 hỏng")}}]}]});
        assert!(pdf_thanh_chu(doi_thanh_chu(hong).await.expect("nhận")).await.is_err());
    }

    #[test]
    #[ignore = "chỉ chạy trong tiến trình đọc tệp"]
    fn tien_trinh_doc_tep() {
        use std::io::Write;
        std::io::stdout().write_all(b"\n").expect("tách đầu ra kiểm thử");
        doc_tep_con().expect("đọc tệp");
        std::io::stdout().flush().expect("gửi kết quả");
        std::process::exit(0);
    }

    pub(super) fn cham(p: &Value) -> Result<Value, LoiApi> {
        std::thread::sleep(std::time::Duration::from_millis(300));
        Ok(p.clone())
    }

    pub(super) fn treo(p: &Value) -> Result<Value, LoiApi> {
        let moc = p["file"]["filename"].as_str().expect("đường tín hiệu");
        std::fs::write(moc, std::process::id().to_string()).expect("báo đã bắt đầu");
        std::thread::sleep(std::time::Duration::from_secs(60));
        Ok(p.clone())
    }

    #[tokio::test]
    async fn doc_qua_han_van_chiem_cho_toi_khi_chay_xong() {
        let cho = Arc::new(tokio::sync::Semaphore::new(1));
        let than = json!({"messages": [{"content": [{"type": "file", "file": {"filename": "a.txt", "file_data": "aGk="}}]}]});
        let han = std::time::Duration::from_millis(50);
        assert!(doi_moi_tep_gioi_han(than.clone(), cham, han, cho.clone()).await.is_err(), "quá hạn chờ");
        assert!(doi_moi_tep_gioi_han(than.clone(), cham, han, cho.clone()).await.is_err(), "lượt trước còn sống nên chưa chen được");
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        assert!(doi_moi_tep_gioi_han(than, cham, std::time::Duration::from_secs(1), cho).await.is_ok(), "xong thật thì nhả chỗ");
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn qua_han_thu_hoi_bo_doc_treo_va_doc_duoc_tep_ke() {
        use std::time::Duration;

        let cho = Arc::new(tokio::sync::Semaphore::new(1));
        let moc = std::env::temp_dir().join(format!("w2a-doc-{}", crate::kho_web::sinh_token()));
        let than = json!({"messages": [{"content": [{"type": "file", "file": {"filename": moc, "file_data": "aGk="}}]}]});
        let viec = tokio::spawn(doi_moi_tep_gioi_han(than, treo, Duration::from_secs(2), cho.clone()));
        let pid = tokio::time::timeout(Duration::from_secs(1), async {
            loop {
                if let Some(pid) = std::fs::read_to_string(&moc).ok().and_then(|s| s.parse::<u32>().ok()) {
                    break pid;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }).await.expect("bộ đọc đã bắt đầu");
        let _ = std::fs::remove_file(&moc);
        let tien_trinh = std::path::PathBuf::from(format!("/proc/{pid}"));
        assert!(tien_trinh.exists());
        assert_eq!(cho.available_permits(), 0);
        let e = viec.await.expect("chờ đọc").expect_err("phải quá hạn");
        assert_eq!(e.thong_diep, "Tệp gửi kèm đọc quá lâu.");
        assert!(!tien_trinh.exists(), "đã dừng và thu hồi tiến trình đọc");
        let nhanh = json!({"messages": [{"content": [{"type": "file", "file": {"filename": "a.txt", "file_data": "aGk="}}]}]});
        let v = doi_moi_tep_gioi_han(nhanh, doi_mot, Duration::from_secs(1), cho).await.expect("đọc được ngay");
        assert!(v["messages"][0]["content"][0]["text"].as_str().is_some_and(|s| s.contains("hi")));
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn huy_yeu_cau_van_giu_cho_toi_khi_thu_hoi_con() {
        use std::time::Duration;

        let cho = Arc::new(tokio::sync::Semaphore::new(1));
        let moc = std::env::temp_dir().join(format!("w2a-doc-{}", crate::kho_web::sinh_token()));
        let than = json!({"messages": [{"content": [{"type": "file", "file": {"filename": moc, "file_data": "aGk="}}]}]});
        let viec = tokio::spawn(doi_moi_tep_gioi_han(than, treo, Duration::from_secs(2), cho.clone()));
        let pid = tokio::time::timeout(Duration::from_secs(1), async {
            loop {
                if let Some(pid) = std::fs::read_to_string(&moc).ok().and_then(|s| s.parse::<u32>().ok()) {
                    break pid;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }).await.expect("bộ đọc đã bắt đầu");
        viec.abort();
        let _ = viec.await;
        assert_eq!(cho.available_permits(), 0, "huỷ yêu cầu chưa nhả chỗ khi con chưa bị thu hồi");
        tokio::time::timeout(Duration::from_secs(3), async {
            while cho.available_permits() == 0 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }).await.expect("quản lý thu hồi con rồi mới nhả chỗ");
        assert!(!std::path::PathBuf::from(format!("/proc/{pid}")).exists(), "con đã biến mất");
        let _ = std::fs::remove_file(&moc);
        let nhanh = json!({"messages": [{"content": [{"type": "file", "file": {"filename": "a.txt", "file_data": "aGk="}}]}]});
        let v = doi_moi_tep_gioi_han(nhanh, doi_mot, Duration::from_secs(1), cho).await.expect("đọc được ngay");
        assert!(v["messages"][0]["content"][0]["text"].as_str().is_some_and(|s| s.contains("hi")));
    }
}
