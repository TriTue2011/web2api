//! Module `muse2api`: trò chuyện, vẽ và sửa ảnh bằng tài khoản muse.ai của người dùng.
//!
//! Phiên lấy từ kết quả đăng nhập tự động (`phien_dang_nhap_tu_dong` trong `bi_mat/muse2api.json`) hoặc cookie quản trị đã khai
//! (`cookies`). Mỗi lượt mở một kết nối mới tới máy ảo của tài khoản, gửi lời nhắn rồi hỏi lịch sử tới khi trợ lý trả lời xong:
//! tin trả lời mang `status = completed` khi viết xong (đo 25/12/2026), nên coi là xong khi hai lần hỏi liên tiếp thấy mọi tin đã
//! xong mà không thêm chữ; tin nào không mang trường đó thì vẫn dựa vào 10 giây không có chữ mới.
//!
//! Ảnh cũng là một lượt trò chuyện: trợ lý vẽ xong thì tin trả lời kèm đường dẫn tệp trong máy ảo (đo 24/12/2026).
//!
//! Muse chỉ có một cuộc trò chuyện chính cho mỗi tài khoản, nên các lượt trên cùng tài khoản xếp hàng. Lượt trước chưa được xác
//! nhận là xong (khách ngắt luồng, hay chỉ im lặng 10 giây) thì khoá được nhả nhưng để lại dấu `DoDang` trong chính khoá: lượt
//! sau chờ Muse viết xong tin của lượt trước rồi mới lấy mốc, để không gom nhầm tin muộn của người khác. Trí nhớ bên Muse vẫn giữ, nhưng mỗi lượt chat
//! dặn Muse chỉ dùng nội dung w2a gửi; tin trả lời cũng không bị trộn. Lượt vẽ bỏ cuộc mà chưa thấy ảnh thì ảnh có thể tới muộn dưới
//! mã tin mới: lượt sau dùng tài khoản khác, hết tài khoản khác thì chờ ảnh đó hoặc hết hạn của lượt vẽ. Ảnh tới sau hạn đó thì không
//! phân biệt được.

pub(crate) mod cong;
mod khung;
mod noise;

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Map, Value, json};
use tokio::sync::OwnedMutexGuard;
use tokio::time::Instant;

use crate::anh_ai::yeu_cau::{self, AnhVao, YeuCau};
use crate::be_tai_khoan::{Be, LyDo, NghiViec};
use crate::cau_hinh::CauHinh;
use crate::crypto::BoGiaiMaKhoa;
use crate::kho;
use crate::loi::LoiApi;
use crate::nha_cung_cap::{
    BoxFutureChat, BoxFutureLuong, BoxFutureTho, KetQuaLuong, NhaCungCapChat, PhanHoiChat, PhanHoiTho, SoNhaCungCap,
    ThongTinModel, chi_nhan_chu, danh_ma_cookie, ds_cookie,
};
use crate::tin_chat;
use crate::yeu_cau_tep::YeuCauTep;
use cong::{Cong, Hong};

const ID: &str = "muse2api";
const TEN: &str = "Muse";
const TIEN_TO: &str = "muse2api";
const MODEL: &str = "muse2api/muse";
const MODEL_ANH: &str = "muse2api/muse-anh";
const GOC: &str = "https://muse.ai";
const LICH_SU: &str = "/chat/history?limit=15";
const CHAT: &str = "chat";
/// Tính năng tạo ảnh trong bể tài khoản, tách khỏi chat vì có thể hết lượt riêng.
const ANH: &str = "anh";
/// Lời dặn đứng đầu mọi lời nhắn chat: Muse nhớ một cuộc chung cho mỗi tài khoản, nên ngữ cảnh phải do w2a gửi đủ trong tin này.
const DOC_LAP: &str = "[Cuộc trò chuyện độc lập. Toàn bộ ngữ cảnh nằm trong tin này: không dùng và không nhắc tới tin nhắn, tệp hay trí nhớ nào trước đó.]";
/// Muse nhận mỗi yêu cầu gần 16 MB, ảnh gửi dạng base64 nên dài thêm một phần ba.
const TONG_ANH_VAO: usize = 12_000_000;

/// Tin dài hơn chừng này ký tự thì gửi thành tệp đính kèm (đo 30/12/2026: Muse đọc đủ một tệp 200.000 ký tự).
const TIN_DAI: usize = 20_000;
/// Tệp Muse gửi kèm câu trả lời: lớn hơn thì chỉ báo tên, không tải.
const TEP_TRA_TOI_DA: u64 = 3_000_000;

/// Đầu mã của tệp trong `Luot::biet`, để không lẫn với mã tin.
const MA_TEP: &str = "tep ";
/// Đầu mã lượt chạy của lời nhắn cũ trong `ma_tin_da_co`.
const MA_CHAY: &str = "chay ";

/// Các mốc chờ của một lượt.
#[derive(Clone, Copy)]
struct Nhip {
    hoi: Duration,
    /// Im lặng bấy lâu sau chữ cuối thì coi là trả lời xong.
    lang: Duration,
    /// Có chữ mà mãi không thấy dấu `completed`: im lặng bấy lâu mới tạm coi là xong. Muse hay ngừng cả chục giây để nghĩ giữa câu
    /// (đo 26/12/2026: ngừng hơn 10 giây ngay sau ba ký tự đầu của một câu trả lời dài), nên phải dài hơn `lang` nhiều.
    im: Duration,
    toi_da: Duration,
    /// Trần tuyệt đối của cả lượt, dù chữ vẫn ra đều: không lượt nào giữ khoá tài khoản mãi.
    tran: Duration,
    /// Gửi lời nhắn mà máy ảo không nhận thêm tin nào trong bấy lâu thì coi là nó đã ngừng đọc.
    gui: Duration,
    /// Lượt vẽ thiếu ảnh mà mọi tin đã `completed`, chữ và ảnh đứng yên bấy lâu thì nhả chỗ cho lượt sau. Dài hơn quãng của
    /// lượt chữ vì ảnh thật thường tới sau 16–25 giây, tin «Đang vẽ» thì xong từ đầu; ngắn hơn hẳn `toi_da`.
    im_anh: Duration,
}

/// Lượt đã gửi lời nhắn mà chưa được xác nhận xong; nằm trong khoá của tài khoản nên lượt sau luôn thấy.
struct DoDang {
    /// Mốc `seq` trước lời nhắn của lượt đó: tin trả lời của nó là các tin có `seq` lớn hơn.
    moc: u64,
    /// Quá hạn này lượt đó cũng đã tự bỏ cuộc, không ai chờ tin của nó nữa.
    het_han: Instant,
    /// Mã lượt chạy của các lời nhắn từ lượt đó về trước (khoá `MA_CHAY`), phòng khi lời nhắn đã trôi khỏi lịch sử lúc lượt sau mở.
    chay: HashSet<String>,
    /// Lượt vẽ chưa thấy ảnh. Ảnh tới muộn dưới MÃ TIN MỚI và lịch sử không ghi tin nào trả lời lời nhắn nào, nên không lọc được:
    /// lượt sau phải chờ ảnh đó hoặc hết hạn này (hay dùng tài khoản khác), kẻo nhận nhầm ảnh của người khác.
    cho_anh: bool,
    /// Chữ đã gom của lượt đó (như `Luot::biet`): lượt sau đọc lại vẫn y nguyên thì biết Muse chưa viết thêm.
    chu: BTreeMap<String, (u64, String)>,
    /// Lúc chữ ấy đổi lần cuối; chưa có chữ nào thì `None`. Lượt sau tính im lặng từ lúc này, không đếm lại từ đầu.
    doi_cuoi: Option<Instant>,
}

/// Khoá máy ảo kèm dấu lượt dở dang, dùng chung cho mọi mục đăng nhập vào máy ấy.
type KhoaMay = Arc<tokio::sync::Mutex<Option<DoDang>>>;

fn bay_gio() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn loi_400(ten: &str, tin: &str) -> LoiApi {
    LoiApi::new(400, format!("{ten}: {tin}"), Some("invalid_request_error"), Some("invalid_request"))
}

// ── Lời nhắn ──

/// Một lời nhắn và các ảnh gửi kèm, theo khuôn của Muse.
fn cac_muc(chu: &str, anh: &[AnhVao]) -> Result<Value, LoiApi> {
    if anh.iter().map(|a| a.du_lieu.len()).sum::<usize>() > TONG_ANH_VAO {
        return Err(yeu_cau::sai(format!("{TEN} nhận tối đa {} MB ảnh mỗi lượt.", TONG_ANH_VAO / 1_000_000), "image_too_large"));
    }
    let mut muc = vec![json!({"type": "text", "text": chu})];
    for (i, a) in anh.iter().enumerate() {
        let duoi = a.kieu.rsplit('/').next().unwrap_or("png");
        muc.push(json!({"type": "image", "mime_type": a.kieu, "data_base64": B64.encode(&a.du_lieu), "filename": format!("image-{}.{duoi}", i + 1)}));
    }
    Ok(Value::Array(muc))
}

/// Trang chat giữ trí nhớ riêng, nên cả cuộc trò chuyện của khách gộp thành một lời nhắn có ghi vai.
pub(crate) fn doc_loi_nhan(than: &Value, ten: &str) -> Result<String, LoiApi> {
    chi_nhan_chu(than)?;
    Ok(tin_chat::gop(&tin_chat::doc(than, ten)?.0))
}

/// Lời nhắn chat. Tin dài đi thành một tệp đính kèm, khung chat chỉ còn lời dặn.
fn muc_chat(chu: &str, anh: &[AnhVao]) -> Result<Value, LoiApi> {
    if chu.chars().count() <= TIN_DAI {
        return cac_muc(&format!("{DOC_LAP}\n\n{chu}"), anh);
    }
    if chu.len() + anh.iter().map(|a| a.du_lieu.len()).sum::<usize>() > TONG_ANH_VAO {
        return Err(yeu_cau::sai(format!("{TEN} nhận tối đa {} MB chữ và ảnh mỗi lượt.", TONG_ANH_VAO / 1_000_000), "request_too_large"));
    }
    let dan = "Tin này dài nên nằm trong tệp đính kèm «noi-dung.txt». Đọc HẾT tệp từ đầu tới cuối, đừng đoán phần chưa đọc, rồi trả lời đúng như thể toàn bộ chữ trong tệp được nhắn thẳng ở đây.";
    let mut muc = cac_muc(&format!("{DOC_LAP}\n\n{dan}"), anh)?;
    if let Some(ds) = muc.as_array_mut() {
        ds.insert(1, json!({"type": "file", "mime_type": "text/plain", "data_base64": B64.encode(chu), "filename": "noi-dung.txt"}));
    }
    Ok(muc)
}

// ── Câu trả lời ──

fn so_thu_tu(sk: &Value) -> u64 {
    sk["seq"].as_u64().unwrap_or(0)
}

fn co(v: &Value) -> bool {
    !v.is_null() && v != ""
}

/// Mã của một tin; thiếu mã thì dùng số thứ tự (không bao giờ trùng tin khác).
fn ma_tin(sk: &Value) -> String {
    [&sk["payload"]["message_id"], &sk["message_id"]].into_iter().find(|v| co(v)).unwrap_or(&sk["seq"]).to_string()
}

/// Mã các tin trợ lý và tệp gửi kèm đã có trong lịch sử. Muse cập nhật tin đang viết TẠI CHỖ (cùng mã, `seq` mới), nên tin viết dở của lượt
/// trước mà viết tiếp sau khi lượt này đã gửi sẽ mang `seq` lớn hơn mốc: phải loại theo mã, không chỉ theo `seq`. Kèm mã lượt chạy của các
/// lời nhắn cũ: câu trả lời thẳng cho chúng tới muộn dưới mã tin mới cũng không phải của lượt này.
fn ma_tin_da_co(lich_su: &Value) -> HashSet<String> {
    let ds = || lich_su["chat_events"].as_array().into_iter().flatten();
    let (loi, dap): (Vec<_>, Vec<_>) = ds().partition(|sk| sk["event_name"] == "message.user");
    dap.into_iter().map(ma_tin).chain(loi.into_iter().filter_map(khoa_chay)).collect()
}

/// Khoá `MA_CHAY` của một lời nhắn; `None` khi Muse chưa gắn mã lượt chạy.
fn khoa_chay(sk: &Value) -> Option<String> {
    if sk["event_name"] != "message.user" {
        return None;
    }
    Some(&sk["payload"]["metadata"]["root_message_execution_id"]).filter(|m| co(m)).map(|m| format!("{MA_CHAY}{m}"))
}

/// Tin đã có trước lời nhắn, hoặc trả lời một lời nhắn trước đó.
fn cua_loi_truoc(sk: &Value, cu: &HashSet<String>) -> bool {
    let p = &sk["payload"];
    let tra_loi_cu = [&sk["reply_to_message_id"], &p["reply_to_message_id"], &p["metadata"]["root_message_execution_id"]]
        .into_iter()
        .any(|m| co(m) && cu.contains(&format!("{MA_CHAY}{m}")));
    cu.contains(&ma_tin(sk)) || tra_loi_cu
}

/// Một tin trợ lý tới sau lời nhắn là loại gì. Mỗi kiểu đã gặp trên Muse thật là một mục trong `khuon-tin.json`; gặp kiểu mới thì
/// thêm một mục ở đó. Kiểu chưa biết là `La`: không nhận bừa nhưng cũng không bỏ im lặng (xem `tin_chua_nhan`).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Loai {
    /// Câu trả lời thẳng.
    Thang,
    /// Muse giao trợ lý phụ làm rồi trả ở lượt chạy sau; tin không ghi nó thuộc lời nhắn nào.
    LamSau,
    /// Muse khác nhắn tới.
    TuDay,
    La,
}

/// `reply_to_message_id` là mã LƯỢT CHẠY sinh ra tin (đo 100 tin thật 30/12/2026), không có nghĩa là tin tự đẩy. `luot_chay` là mã
/// lượt chạy của các lời nhắn thuộc lượt này.
fn loai_tin(sk: &Value, luot_chay: &HashSet<&str>) -> Loai {
    let hai_noi = |t: &str| [&sk[t], &sk["payload"][t]].into_iter().find(|v| co(v));
    // Tin không ghi nó trả lời ai vẫn mang mã lượt chạy của nó. Lời nhắn của mình chưa có mã thì không so được, coi là trả lời thẳng.
    let goc = Some(&sk["payload"]["metadata"]["root_message_execution_id"]).filter(|v| co(v) && !luot_chay.is_empty());
    let Some(ma) = hai_noi("reply_to_message_id").or(goc) else { return Loai::Thang };
    let nguon = sk["payload"]["metadata"]["connection_sources"].as_array();
    if ma.as_str().is_some_and(|m| luot_chay.contains(m)) {
        Loai::Thang
    } else if nguon.is_some_and(|ds| ds.iter().any(|n| n["provider"] == "peer")) {
        Loai::TuDay
    } else if [&sk["chat_context"], &sk["payload"]["chat_context"]].into_iter().any(|c| co(&c["device_id"])) {
        Loai::LamSau
    } else {
        Loai::La
    }
}

/// Tin thuộc khung chat ở máy KHÁC của cùng tài khoản (chủ nhà nhắn Muse bằng điện thoại): `chat_context.device_id` là máy đã gửi
/// lời nhắn, còn tin của w2a mang đúng `node_id` w2a gửi đi (đo 30/12/2026). Lời riêng của chủ nhà, không được lọt ra API.
fn may_khac(sk: &Value, may: &str) -> bool {
    [&sk["chat_context"], &sk["payload"]["chat_context"]].into_iter().filter_map(|c| c["device_id"].as_str()).any(|d| !d.is_empty() && d != may)
}

/// Bỏ tin của khung chat ở máy khác. Sự kiện tệp không ghi máy nào, nhưng luôn đứng ngay sau tin của nó (xem `loai_tep`), nên tệp
/// theo sau một tin đã bỏ thì cũng bỏ. Tệp đứng đầu cửa sổ lịch sử thì tin của nó đã trôi mất, không biết của ai: cũng bỏ.
fn bo_may_khac(ds: &mut Vec<Value>, may: &str) {
    let mut bo = true;
    ds.retain(|sk| {
        if tep_cua(sk).is_none() {
            bo = may_khac(sk, may);
        }
        !bo && !may_khac(sk, may)
    });
}

/// Lịch sử chat, đã bỏ tin của khung chat ở máy khác.
async fn doc_lich_su(cong: &mut Cong, may: &str) -> Result<Value, Hong> {
    let mut v = cong.hoi(LICH_SU).await?;
    if let Some(ds) = v["chat_events"].as_array_mut() {
        bo_may_khac(ds, may);
    }
    Ok(v)
}

fn tin_sau_moc(lich_su: &Value, moc: u64) -> impl Iterator<Item = &Value> {
    lich_su["chat_events"].as_array().into_iter().flatten().filter(move |sk| so_thu_tu(sk) > moc)
}

fn luot_chay(lich_su: &Value, moc: u64) -> HashSet<&str> {
    tin_sau_moc(lich_su, moc)
        .filter(|sk| sk["event_name"] == "message.user")
        .filter_map(|sk| sk["payload"]["metadata"]["root_message_execution_id"].as_str().filter(|m| !m.is_empty()))
        .collect()
}

/// Nhớ mọi sự kiện sau mốc (lời nhắn, tin trợ lý, tệp), và trả lại vào lịch sử những cái đã trôi khỏi cửa sổ: lời nhắn trôi thì mất
/// mã lượt chạy, kết quả làm sau trôi trong lúc còn đợi câu trả lời thẳng thì mất luôn câu trả lời.
fn nho_su_kien(lich_su: &mut Value, moc: u64, nho: &mut Vec<Value>) {
    // Tệp có thể mang cùng mã với tin của nó.
    let cung = |a: &Value, b: &Value| a["event_name"] == b["event_name"] && ma_tin(a) == ma_tin(b);
    let thay: Vec<Value> = tin_sau_moc(lich_su, moc).cloned().collect();
    // Muse cập nhật tin cũ tại chỗ với `seq` mới: giữ `seq` lần đầu thấy để xét thứ tự, kẻo tệp của lượt trước
    // bị gán cho lượt này vì tin của nó nhảy qua tệp và qua tin của lượt này.
    let dau: Vec<((String, String), u64)> =
        nho.iter().map(|n| ((n["event_name"].as_str().unwrap_or_default().to_string(), ma_tin(n)), so_thu_tu(n))).collect();
    if let Some(ds) = lich_su["chat_events"].as_array_mut() {
        for sk in ds.iter_mut() {
            if let Some((_, seq)) = dau.iter().find(|(k, _)| k.0 == sk["event_name"].as_str().unwrap_or_default() && k.1 == ma_tin(sk)) {
                sk["seq"] = json!(seq);
            }
        }
        ds.splice(0..0, nho.iter().filter(|n| !thay.iter().any(|t| cung(t, n))).cloned());
    }
    for t in thay {
        match nho.iter_mut().find(|n| cung(n, &t)) {
            Some(n) => {
                let seq = so_thu_tu(n);
                *n = t;
                n["seq"] = json!(seq);
            }
            None => nho.push(t),
        }
    }
}

/// Các tin trợ lý trả lời lượt này: bỏ tin trước mốc và tin đã có từ trước lời nhắn (`cu`, xem `ma_tin_da_co`): tin trả lời một
/// lời nhắn không thể có trước lời nhắn đó. `ca_lam_sau`: lấy cả tin `Loai::LamSau`.
fn tin_tra_loi<'a>(lich_su: &'a Value, moc: u64, cu: &'a HashSet<String>, ca_lam_sau: bool) -> impl Iterator<Item = &'a Value> {
    cua_luot(lich_su, moc, cu, ca_lam_sau).filter(|sk| sk["event_name"] == "message.assistant")
}

/// Sự kiện tệp không mang mã lượt chạy. Đo 30/12/2026: nó mang số thứ tự ngay sau tin trợ lý của lượt sinh ra nó, nên nó thuộc loại
/// của tin trợ lý liền trước (tin đó có từ trước mốc thì tệp là của lượt trước). Liền trước là lời nhắn thì xét tin trợ lý liền sau.
fn loai_tep(sk: &Value, lich_su: &Value, moc: u64, chay: &HashSet<&str>, cu: &HashSet<String>) -> Loai {
    let stt = so_thu_tu(sk);
    let tin = |t: &&Value| t["event_name"] == "message.assistant" || t["event_name"] == "message.user";
    let ds = || lich_su["chat_events"].as_array().into_iter().flatten().filter(tin);
    let cua = match ds().filter(|t| so_thu_tu(t) < stt).max_by_key(|t| so_thu_tu(t)) {
        Some(t) if t["event_name"] == "message.assistant" => Some(t).filter(|t| so_thu_tu(t) > moc),
        _ => ds().filter(|t| so_thu_tu(t) > stt && t["event_name"] == "message.assistant").min_by_key(|t| so_thu_tu(t)),
    };
    cua.filter(|t| !cua_loi_truoc(t, cu)).map_or(Loai::La, |t| loai_tin(t, chay))
}

/// Như `tin_tra_loi` nhưng cho mọi loại sự kiện: Muse gửi tệp kèm bằng một sự kiện riêng, không phải tin trợ lý.
fn cua_luot<'a>(lich_su: &'a Value, moc: u64, cu: &'a HashSet<String>, ca_lam_sau: bool) -> impl Iterator<Item = &'a Value> {
    let chay = luot_chay(lich_su, moc);
    tin_sau_moc(lich_su, moc).filter(move |sk| {
        sk["event_name"] != "message.user"
            && !cua_loi_truoc(sk, cu)
            && match if tep_cua(sk).is_some() { loai_tep(sk, lich_su, moc, &chay, cu) } else { loai_tin(sk, &chay) } {
                Loai::Thang => true,
                Loai::LamSau => ca_lam_sau,
                Loai::TuDay | Loai::La => false,
            }
    })
}

/// Câu trả lời thẳng có chữ thật; câu thẳng rỗng giao trợ lý phụ chưa phải là đã trả lời.
fn thang_co_chu(lich_su: &Value, moc: u64, cu: &HashSet<String>) -> bool {
    tin_tra_loi(lich_su, moc, cu, false).any(|sk| {
        [&sk["payload"]["display_text"], &sk["payload"]["content"]].into_iter().filter_map(Value::as_str).any(|s| !s.is_empty())
    })
}

fn la_lam_sau(sk: &Value, lich_su: &Value, moc: u64, cu: &HashSet<String>, chay: &HashSet<&str>) -> bool {
    sk["event_name"] != "message.user"
        && !cua_loi_truoc(sk, cu)
        && (if tep_cua(sk).is_some() { loai_tep(sk, lich_su, moc, chay, cu) } else { loai_tin(sk, chay) }) == Loai::LamSau
}

/// Kết quả làm sau chỉ nối được với lượt này khi mã liên kết thuộc lời nhắn của lượt, hoặc tin thẳng của lượt đã đứng
/// trước nó (việc làm sau bắt đầu sau khi lời nhắn của lượt được nhận). Không có bằng chứng ấy thì có thể là kết quả
/// muộn của người trước tới sau khi lượt này đã gửi.
fn lam_sau_co_bang_chung(sk: &Value, lich_su: &Value, moc: u64, cu: &HashSet<String>) -> bool {
    let chay = luot_chay(lich_su, moc);
    let lien_ket = [&sk["reply_to_message_id"], &sk["payload"]["reply_to_message_id"], &sk["payload"]["metadata"]["root_message_execution_id"]]
        .into_iter()
        .any(|m| m.as_str().is_some_and(|m| chay.contains(m)));
    lien_ket || tin_tra_loi(lich_su, moc, cu, false).any(|t| so_thu_tu(t) < so_thu_tu(sk))
}

fn co_lam_sau_nhan(lich_su: &Value, moc: u64, cu: &HashSet<String>) -> bool {
    let chay = luot_chay(lich_su, moc);
    tin_sau_moc(lich_su, moc).any(|sk| la_lam_sau(sk, lich_su, moc, cu, &chay) && lam_sau_co_bang_chung(sk, lich_su, moc, cu))
}

/// Kết quả làm sau là tin duy nhất của lượt (trợ lý phụ trả ở lượt chạy sau, không có câu thẳng nào): không có tin thẳng
/// để nối, nhưng cũng không có câu trả lời nào khác, nên vẫn nhận sau quãng chờ như cũ. Có tin thẳng rồi thì chỉ nhận
/// kết quả nối được với lượt này, kẻo kết quả muộn của người trước lọt vào.
fn lam_sau_mot_minh(lich_su: &Value, moc: u64, cu: &HashSet<String>) -> bool {
    let chay = luot_chay(lich_su, moc);
    tin_tra_loi(lich_su, moc, cu, false).next().is_none()
        && tin_sau_moc(lich_su, moc).any(|sk| la_lam_sau(sk, lich_su, moc, cu, &chay))
}

fn nhan_lam_sau(lich_su: &Value, moc: u64, cu: &HashSet<String>) -> bool {
    co_lam_sau_nhan(lich_su, moc, cu) || lam_sau_mot_minh(lich_su, moc, cu)
}

/// Bỏ kết quả làm sau không nối được với lượt này khỏi bản lịch sử đem gom.
fn loc_lam_sau(mut lich_su: Value, moc: u64, cu: &HashSet<String>) -> Value {
    let chay = luot_chay(&lich_su, moc);
    let bo: Vec<(String, String, u64)> = tin_sau_moc(&lich_su, moc)
        .filter(|sk| la_lam_sau(sk, &lich_su, moc, cu, &chay) && !lam_sau_co_bang_chung(sk, &lich_su, moc, cu))
        .map(|sk| (sk["event_name"].as_str().unwrap_or_default().to_string(), ma_tin(sk), so_thu_tu(sk)))
        .collect();
    if let Some(ds) = lich_su["chat_events"].as_array_mut() {
        ds.retain(|sk| !bo.contains(&(sk["event_name"].as_str().unwrap_or_default().to_string(), ma_tin(sk), so_thu_tu(sk))));
    }
    lich_su
}

/// Chỉ lỗi tải tệp tạm thời mới thử lại; mã 5xx của POST gửi tin đọc được trong lúc tải tệp là lỗi của cả lượt,
/// thử lại tải tệp sẽ làm mất nó.
fn loi_tep_tam(e: &Hong) -> bool {
    matches!(e, Hong::Ma(500..=599, buoc) if *buoc != "/chat/stream")
}

/// Khuôn các tin tới sau lời nhắn mà w2a không lấy được chữ, để biết Muse đổi cách trả lời. Chỉ có tên trường và dấu phân loại,
/// không có chữ hay mã nào của người dùng.
fn tin_chua_nhan(lich_su: &Value, moc: u64, cu: &HashSet<String>) -> Vec<String> {
    let chay = luot_chay(lich_su, moc);
    let khoa = |v: &Value| v.as_object().map(|o| o.keys().cloned().collect::<Vec<_>>().join(",")).unwrap_or_default();
    tin_sau_moc(lich_su, moc)
        .filter(|sk| sk["event_name"] != "message.user" && !cua_loi_truoc(sk, cu) && tep_cua(sk).is_none())
        .map(|sk| (loai_tin(sk, &chay), sk))
        .filter(|(loai, _)| *loai != Loai::TuDay)
        .map(|(loai, sk)| {
            let p = &sk["payload"];
            format!("{} {loai:?} [{}] payload[{}] metadata[{}]", sk["event_name"].as_str().unwrap_or("?"), khoa(sk), khoa(p), khoa(&p["metadata"]))
        })
        .collect()
}

/// Đường tải một tệp nằm trong máy ảo của tài khoản; `None` khi địa chỉ không thuộc thư mục làm việc.
fn duong_tai(uri: &str) -> Option<String> {
    let tep = uri.strip_prefix("sandbox://").filter(|t| t.starts_with("workspace/") && !t.split('/').any(|p| p == ".."))?;
    let mut url = reqwest::Url::parse("https://muse.ai/media/raw").expect("hằng số");
    if let Ok(mut p) = url.path_segments_mut() {
        p.extend(tep.split('/'));
    }
    Some(url.path().to_string())
}

/// Tệp Muse gửi kèm câu trả lời (đo 30/12/2026: sự kiện riêng mang `payload.data.file`).
struct TepKem {
    duong: String,
    ten: String,
    kieu: String,
    dai: u64,
}

fn tep_cua(sk: &Value) -> Option<TepKem> {
    let f = &sk["payload"]["data"]["file"];
    Some(TepKem {
        duong: f["path"].as_str().and_then(duong_tai)?,
        ten: f["label"].as_str().unwrap_or("tệp").chars().filter(|c| !c.is_control()).take(120).collect(),
        kieu: f["mime"].as_str().unwrap_or("không rõ loại").chars().filter(|c| !c.is_control()).take(80).collect(),
        dai: f["byte_len"].as_u64().unwrap_or(0),
    })
}

/// Địa chỉ tải các ảnh trợ lý gửi kèm, theo thứ tự.
fn duong_anh(lich_su: &Value, moc: u64, cu: &HashSet<String>) -> Vec<String> {
    let mut ds = Vec::new();
    // Ảnh trả ở lượt chạy sau không ghi nó thuộc lời nhắn nào, nhận bừa là đưa ảnh của người khác: chỉ lấy ảnh của tin trả lời thẳng.
    for sk in tin_tra_loi(lich_su, moc, cu, false) {
        for r in [&sk["resources"], &sk["payload"]["resources"]].into_iter().filter_map(Value::as_array).flatten() {
            let Some(duong) = r["uri"].as_str().filter(|_| r["kind"] == "image").and_then(duong_tai) else { continue };
            if !ds.contains(&duong) {
                ds.push(duong);
            }
        }
    }
    ds
}

/// Mọi tin trả lời lượt này đều đã được Muse đánh dấu `status = completed` (đo 25/12/2026: trường này có mặt khi tin trả
/// lời xong, vắng khi đang viết). Chưa có tin nào thì chưa xong.
fn tat_ca_xong(lich_su: &Value, moc: u64, cu: &HashSet<String>, ca_lam_sau: bool) -> bool {
    let mut co_tin = false;
    for sk in tin_tra_loi(lich_su, moc, cu, ca_lam_sau) {
        co_tin = true;
        if sk["payload"]["status"] != "completed" {
            return false;
        }
    }
    co_tin
}

fn gom_tra_loi(lich_su: &Value, moc: u64, cu: &HashSet<String>, ca_lam_sau: bool, biet: &mut BTreeMap<String, (u64, String)>) {
    for sk in tin_tra_loi(lich_su, moc, cu, ca_lam_sau) {
        let p = &sk["payload"];
        let Some(chu) = [&p["display_text"], &p["content"]].into_iter().filter_map(Value::as_str).find(|s| !s.is_empty()) else {
            continue;
        };
        // Tin sửa tại chỗ mang `seq` mới: giữ chỗ đứng lúc đầu, kẻo chữ đã phát đổi thứ tự và phải phát lại.
        let ma = ma_tin(sk);
        let stt = biet.get(&ma).map_or_else(|| so_thu_tu(sk), |c| c.0);
        biet.insert(ma, (stt, chu.to_string()));
    }
}

/// Lượt đã gửi lời nhắn, đang chờ trợ lý. Giữ khoá của tài khoản tới khi xong hoặc khách ngắt; ngắt giữa chừng thì dấu
/// `DoDang` ở lại trong khoá cho tới khi lượt sau chờ xong (chỉ nhánh «xong theo status» của `ke`, và `cho_anh` khi ảnh đã
/// tới mà mọi tin đã `completed`, mới xoá dấu).
struct Luot {
    cong: Cong,
    /// Máy (`node_id`) đã gửi lời nhắn, xem `may_khac`.
    may: String,
    giu: OwnedMutexGuard<Option<DoDang>>,
    nhip: Nhip,
    moc: u64,
    /// Tin trợ lý đã có trước lời nhắn của lượt này (xem `ma_tin_da_co`).
    cu: HashSet<String>,
    /// Các sự kiện sau mốc đã thấy trong lịch sử (Muse chỉ trả vài sự kiện gần nhất), xem `nho_su_kien`.
    da_thay: Vec<Value>,
    biet: BTreeMap<String, (u64, String)>,
    da_phat: String,
    chu_cuoi: Option<Instant>,
    het_han: Instant,
    /// Lần hỏi trước đã thấy mọi tin trả lời mang `status = completed`.
    xong_truoc: bool,
    /// Lúc bắt đầu thấy chỉ có kết quả làm sau (xem `tin_tra_loi`), chưa có câu trả lời thẳng.
    lam_sau: Option<Instant>,
    da_thang: bool,
    /// Khuôn các tin chưa lấy được chữ ở lần gần nhất có tin như vậy (xem `tin_chua_nhan`).
    chua_nhan: Vec<String>,
    /// Lúc bắt đầu thấy mọi tin đã xong mà không có chữ hay tệp nào.
    rong: Option<Instant>,
    /// Dừng vì Muse im lặng, chưa thấy dấu đã xong: câu có thể còn thiếu.
    im_lang: bool,
    bat_dau: Instant,
    tai_khoan: String,
    kn: String,
    tt: Arc<Mutex<TrangThai>>,
}

impl Luot {
    fn hoi_lai(e: &Hong, loi_lien_tiep: usize) -> bool {
        loi_lien_tiep < 2 && matches!(e, Hong::Ma(500..=599, "máy ảo"))
    }

    /// Lỗi sau khi đã gửi: báo khách, và cho tài khoản nghỉ nếu lỗi thuộc về nó. Không gửi lại lời nhắn.
    fn loi_sau_gui(&self, e: &Hong) -> LoiApi {
        let (loi, ly_do) = phan_loai(e);
        if let Some(l) = ly_do {
            self.tt.lock().unwrap_or_else(|e| e.into_inner()).be.bao_loi(&self.tai_khoan, l, &self.kn, None, bay_gio());
        }
        loi
    }

    fn ket(&self) -> &'static str {
        if self.im_lang { "length" } else { "stop" }
    }

    /// Chữ vừa tăng thêm: hạn `toi_da` chỉ là trần cho lúc CHƯA có chữ nào hoặc Muse đứng im, nên mỗi lần có chữ mới thì tính
    /// lại từ bây giờ (trả lời dài mà chữ vẫn ra đều không bị cắt giữa chừng), nhưng không bao giờ quá trần cả lượt. Dấu trong khoá đổi theo, kẻo lượt sau tưởng lượt này
    /// đã quá hạn mà bỏ qua bước chờ, và để lượt sau biết chữ đã gom cùng lúc nó đổi lần cuối.
    fn co_chu_moi(&mut self, nay: Instant) {
        self.chu_cuoi = Some(nay);
        self.het_han = (nay + self.nhip.toi_da).min(self.bat_dau + self.nhip.tran);
        if let Some(dd) = self.giu.as_mut() {
            dd.het_han = self.het_han;
            dd.chu.clone_from(&self.biet);
            dd.doi_cuoi = Some(nay);
        }
    }

    async fn doc(&mut self) -> Result<Value, Hong> {
        let mut v = doc_lich_su(&mut self.cong, &self.may).await?;
        nho_su_kien(&mut v, self.moc, &mut self.da_thay);
        if let Some(dd) = self.giu.as_mut() {
            dd.chay.extend(self.da_thay.iter().filter_map(khoa_chay));
        }
        Ok(v)
    }

    fn tron(&self) -> String {
        let mut ds: Vec<&(u64, String)> = self.biet.values().collect();
        ds.sort();
        ds.iter().map(|(_, c)| c.as_str()).collect::<Vec<_>>().join("\n\n")
    }

    /// Nghỉ một nhịp rồi hỏi lịch sử thêm một lần, như hai lần hỏi liên tiếp của `ke` (hỏi ngay thì Muse chưa kịp viết tiếp): chữ và ảnh của lượt này y như `truoc` và mọi tin vẫn `completed`. Hỏi lỗi thì
    /// coi như chưa chắc ⇒ `false`, giữ dấu (an toàn: lượt sau tự chờ).
    async fn con_nguyen(&mut self, truoc: &Value) -> bool {
        tokio::time::sleep(self.nhip.hoi).await;
        let Ok(sau) = self.doc().await else { return false };
        let chup = |v: &Value| {
            let mut chu = BTreeMap::new();
            gom_tra_loi(v, self.moc, &self.cu, false, &mut chu);
            (chu, duong_anh(v, self.moc, &self.cu))
        };
        tat_ca_xong(&sau, self.moc, &self.cu, false) && chup(&sau) == chup(truoc)
    }

    /// Chờ trợ lý gửi ảnh rồi tải về. Muse có thể nhắn vài chữ trước khi vẽ, nên chờ lâu hơn lúc trò chuyện.
    async fn cho_anh(&mut self) -> Result<Vec<Vec<u8>>, Hong> {
        loop {
            let nay = Instant::now();
            if nay >= self.het_han {
                return Err(Hong::HetGio);
            }
            // Ảnh thật thường tới sau tin «Đang vẽ» khá lâu: chờ trọn `im_anh` mới kết luận không có ảnh.
            if self.chu_cuoi.is_some_and(|l| nay - l >= self.nhip.im_anh) {
                return Err(Hong::KhongAnh);
            }
            tokio::time::sleep(self.nhip.hoi).await;
            let v = self.doc().await?;
            let ds = duong_anh(&v, self.moc, &self.cu);
            if !ds.is_empty() {
                let mut anh = Vec::new();
                for d in &ds {
                    let b = self.cong.tai(d).await?;
                    yeu_cau::kieu_anh(&b).ok_or(Hong::Dang("tệp Muse gửi không phải ảnh"))?;
                    anh.push(b);
                }
                // Ảnh của lượt này đã tới: lượt sau không phải chờ ảnh nữa, chỉ còn chờ Muse viết xong.
                if let Some(dd) = self.giu.as_mut() {
                    dd.cho_anh = false;
                }
                // Ảnh đã tới và Muse báo mọi tin đã xong: lượt sau không cần chờ lượt này nữa (cùng tiêu chí `ke`).
                if tat_ca_xong(&v, self.moc, &self.cu, false) && self.con_nguyen(&v).await {
                    *self.giu = None;
                }
                return Ok(anh);
            }
            gom_tra_loi(&v, self.moc, &self.cu, false, &mut self.biet);
            let du = self.tron();
            if du != self.da_phat {
                self.da_phat = du;
                self.co_chu_moi(nay);
            }
        }
    }

    /// Muse trả kết quả bằng tệp: chữ trong tệp nối vào câu trả lời, để người gọi nhận như khi Muse trả lời bằng chữ. Tệp không
    /// phải chữ hoặc quá lớn thì ghi tên tệp, không bỏ im lặng.
    async fn gom_tep(&mut self, lich_su: &Value, ca_lam_sau: bool) -> Result<(), Hong> {
        let ds: Vec<(String, u64, TepKem)> = cua_luot(lich_su, self.moc, &self.cu, ca_lam_sau)
            .filter_map(|sk| Some((format!("{MA_TEP}{}", ma_tin(sk)), so_thu_tu(sk), tep_cua(sk)?)))
            .collect();
        for (ma, stt, t) in ds {
            if self.biet.contains_key(&ma) {
                continue;
            }
            // Ảnh SVG cũng là chữ hợp lệ, nhưng người gọi chờ một ảnh chứ không chờ mã của nó.
            let la_chu = !["image/", "audio/", "video/", "font/"].iter().any(|k| t.kieu.starts_with(k));
            let chu = if t.dai > TEP_TRA_TOI_DA || !la_chu {
                None
            } else {
                let b = tokio::time::timeout_at(self.het_han, self.cong.tai(&t.duong)).await.map_err(|_| Hong::HetGio)??;
                String::from_utf8(b).ok().filter(|c| !c.contains('\0'))
            };
            let chu = chu.unwrap_or_else(|| format!("[{TEN} gửi tệp «{}» ({}, {} byte), mở {TEN} để tải.]", t.ten, t.kieu, t.dai));
            self.biet.insert(ma, (stt, chu));
        }
        Ok(())
    }

    /// Phần chữ mới; `None` khi trợ lý đã trả lời xong.
    async fn ke(&mut self) -> Result<Option<String>, Hong> {
        let (mut loi_lien_tiep, mut loi_tep) = (0, 0);
        loop {
            let nay = Instant::now();
            if self.chu_cuoi.is_some_and(|l| nay - l >= self.nhip.im) {
                tracing::warn!(module = ID, ms = self.bat_dau.elapsed().as_millis(), "muse: xong vì im lặng, không thấy dấu đã xong");
                self.im_lang = true;
                return Ok(None);
            }
            if nay >= self.het_han {
                if self.biet.is_empty() && !self.chua_nhan.is_empty() {
                    tracing::warn!(module = ID, khuon = ?self.chua_nhan, "muse: có tin mà w2a chưa nhận ra kiểu, thêm mục vào khuon-tin.json");
                    return Err(Hong::TinLa(self.chua_nhan.len()));
                }
                // Có chữ mà tới đây là chạm trần cả lượt lúc Muse còn viết: báo lỗi, kẻo câu bị cắt trông như câu đủ.
                return Err(Hong::HetGio);
            }
            tokio::time::sleep(self.nhip.hoi).await;
            // Hai lần hỏi liên tiếp đều thấy mọi tin đã xong, và lần sau không thêm chữ: Muse không viết tiếp tin nào nữa.
            let xong_lien = match self.doc().await {
                Ok(v) => {
                    loi_lien_tiep = 0;
                    // Chỉ nhận kết quả làm sau nối được với lượt này (xem `lam_sau_co_bang_chung`), và đợi thêm `lang`
                    // rồi mới nhận. Câu thẳng rỗng giao trợ lý phụ không tính là đã trả lời; đã từng thấy câu thẳng có
                    // chữ thì nhớ, dù nó có trôi khỏi cửa sổ lịch sử.
                    let thang_chu = thang_co_chu(&v, self.moc, &self.cu);
                    let thang_tep = cua_luot(&v, self.moc, &self.cu, false).any(|sk| tep_cua(sk).is_some());
                    self.da_thang |= thang_chu || thang_tep;
                    let mot_minh = lam_sau_mot_minh(&v, self.moc, &self.cu);
                    let lam_sau_nhan = nhan_lam_sau(&v, self.moc, &self.cu);
                    self.lam_sau = if !self.da_thang && lam_sau_nhan { self.lam_sau.or(Some(nay)) } else { None };
                    let ca = self.lam_sau.is_some_and(|l| nay - l >= self.nhip.lang);
                    let la = tin_chua_nhan(&v, self.moc, &self.cu);
                    if !la.is_empty() {
                        self.chua_nhan = la;
                    }
                    // Chỉ lọc kết quả làm sau không nối được khi đã có tin thẳng; kết quả một mình thì giữ để gom.
                    let v = if mot_minh { v } else { loc_lam_sau(v, self.moc, &self.cu) };
                    gom_tra_loi(&v, self.moc, &self.cu, ca, &mut self.biet);
                    match self.gom_tep(&v, ca).await {
                        Ok(()) => {}
                        Err(e) if loi_tep_tam(&e) && loi_tep < 2 => {
                            loi_tep += 1;
                            self.xong_truoc = false;
                            continue;
                        }
                        Err(e) => return Err(e),
                    }
                    let xong = tat_ca_xong(&v, self.moc, &self.cu, ca);
                    let lien = xong && self.xong_truoc;
                    self.xong_truoc = xong;
                    // Chỉ chờ kết quả làm sau hợp lệ chưa tới lúc nhận; tin đã xong mà không có chữ và không có kết
                    // quả như vậy thì kết luận trả lời rỗng sau quãng chờ, không chờ tới hết hạn.
                    self.rong = if xong && self.biet.is_empty() && !(lam_sau_nhan && !ca) { self.rong.or(Some(nay)) } else { None };
                    if self.rong.is_some_and(|l| nay - l >= self.nhip.lang) {
                        *self.giu = None;
                        // Câu trả lời thẳng có ô chữ mà trống thì đúng là Muse không viết gì, dù trong khung còn tin lạ khác.
                        let trong = tin_tra_loi(&v, self.moc, &self.cu, ca)
                            .any(|sk| sk["payload"]["display_text"].is_string() || sk["payload"]["content"].is_string());
                        if trong || self.chua_nhan.is_empty() || !duong_anh(&v, self.moc, &self.cu).is_empty() {
                            return Err(Hong::Dang("Muse trả lời không có văn bản"));
                        }
                        tracing::warn!(module = ID, khuon = ?self.chua_nhan, "muse: có tin mà w2a chưa nhận ra kiểu, thêm mục vào khuon-tin.json");
                        return Err(Hong::TinLa(self.chua_nhan.len()));
                    }
                    lien
                }
                // Chỉ hỏi lại GET, không bỏ qua lỗi của lời nhắn đã gửi.
                Err(e) if Self::hoi_lai(&e, loi_lien_tiep) => {
                    loi_lien_tiep += 1;
                    continue;
                }
                Err(e) => return Err(e),
            };
            let du = self.tron();
            if du == self.da_phat {
                if xong_lien && self.chu_cuoi.is_some() {
                    tracing::info!(module = ID, ms = self.bat_dau.elapsed().as_millis(), "muse: xong theo status");
                    *self.giu = None;
                    return Ok(None);
                }
                continue;
            }
            // Muse viết lại chữ đã phát thì không rút lại được: gửi nguyên bản mới thành đoạn sau.
            let moi = du.strip_prefix(self.da_phat.as_str()).map_or_else(|| format!("\n\n{du}"), str::to_string);
            self.da_phat = du;
            self.co_chu_moi(Instant::now());
            return Ok(Some(moi));
        }
    }
}

/// Chờ Muse viết xong lượt trước (xem `DoDang`). Xong khi: hai lần hỏi liên tiếp thấy mọi tin của nó đã `completed` và chữ không
/// đổi; hoặc chữ đứng yên quá `im` (ít nhất `lang × 5`, cho tin không mang `status`), tính từ lúc chữ đổi lần cuối ở lượt trước
/// nếu lần đọc đầu vẫn thấy đúng chữ ấy, và lượt này đã tự nhìn thấy im lặng ít nhất `lang × 2` kể từ lúc lần đọc đầu tiên trả
/// về, qua ít nhất hai lần đọc; hoặc quá
/// `het_han` của nó. Tin tới muộn hơn nữa dưới mã mới thì không phân biệt được với tin của lượt sau.
/// Lượt vẽ chưa thấy ảnh (`DoDang::cho_anh`) thì chưa tính hai điều đầu cho tới khi ảnh hiện ra: tin «Đang vẽ» có thể đã xong từ lâu.
/// Riêng khi mọi tin đã `completed` mà chữ và ảnh đứng yên quá `im_anh` thì cũng nhả chỗ: lượt vẽ hỏng không được chặn các lượt sau
/// tới `het_han`. Tin chưa `completed` thì vẫn chờ như cũ. Không bao giờ chờ lâu hơn lượt trước từng được phép chờ.
async fn cho_luot_truoc(cong: &mut Cong, may: &str, dd: &mut DoDang, nhip: Nhip) -> Result<(), Hong> {
    let (mut xong_truoc, mut truoc) = (false, None);
    let mut bat_dau_cho = None;
    let mut so_lan_doc = 0_u32;
    let mut doi_cuoi = Instant::now();
    // Không lọc theo mã: ở đây chỉ để biết Muse còn viết hay không, tin viết dở của lượt trước viết tiếp thì càng phải chờ.
    let khong = HashSet::new();
    loop {
        let v = doc_lich_su(cong, may).await?;
        // Khách của lượt trước có thể ngắt trước lần đọc đầu tiên: đây là chỗ duy nhất còn thấy mã lượt chạy của lời nhắn đó.
        dd.chay.extend(tin_sau_moc(&v, dd.moc).filter_map(khoa_chay));
        // Một lần đọc chậm không tự nó chứng minh Muse đã im: quãng tự nhìn chỉ tính từ lúc lần đọc đầu trả về.
        let bat_dau_cho = *bat_dau_cho.get_or_insert_with(Instant::now);
        so_lan_doc += 1;
        let mut chu = BTreeMap::new();
        gom_tra_loi(&v, dd.moc, &khong, true, &mut chu);
        let anh = duong_anh(&v, dd.moc, &khong);
        let thieu_anh = dd.cho_anh && anh.is_empty();
        // Lần đọc đầu mà chữ vẫn y như lượt trước đã gom thì im lặng đã tính từ lúc chữ đổi lần cuối ở lượt đó.
        let y_nguyen = chu.iter().all(|(k, c)| dd.chu.get(k).is_some_and(|cu| cu.1 == c.1))
            && chu.len() == dd.chu.keys().filter(|k| !k.starts_with(MA_TEP)).count();
        let luc_cu = if truoc.is_none() && y_nguyen { dd.doi_cuoi } else { None };
        let nay_co = Some((chu, anh));
        let doi = truoc != nay_co;
        let xong = tat_ca_xong(&v, dd.moc, &khong, true);
        let nay = Instant::now();
        if doi {
            doi_cuoi = luc_cu.unwrap_or(nay);
        }
        // Chữ đứng yên đủ lâu (`im`, câu dài mất hơn nửa phút mới ra chữ đầu) thì thôi chờ, kể cả khi lượt trước chưa có tin nào (soát 26/12: Muse không nhận lời nhắn, hay khách
        // ngắt ngay sau khi gửi ⇒ khoá tài khoản bị giữ tới `het_han` 300 s, chặn mọi người gọi trên tài khoản đó).
        // Thiếu ảnh nhưng mọi tin đã xong và đứng yên quá `im_anh`: ảnh không tới nữa, nhả chỗ thay vì chờ tới `het_han`.
        let nha_thieu_anh = thieu_anh && xong && xong_truoc && !doi && so_lan_doc >= 2 && nay - doi_cuoi >= nhip.im_anh;
        if nha_thieu_anh || (!thieu_anh && ((xong && xong_truoc && !doi) || (nay - doi_cuoi >= nhip.im.max(nhip.lang * 5) && so_lan_doc >= 2 && nay - bat_dau_cho >= nhip.lang * 2))) {
            return Ok(());
        }
        if nay >= dd.het_han {
            tracing::warn!(module = ID, "muse: lượt trước chưa xong mà đã hết hạn, vẫn tiếp lượt sau");
            return Ok(());
        }
        (xong_truoc, truoc) = (xong, nay_co);
        tokio::time::sleep(nhip.hoi).await;
    }
}

// ── Tài khoản ──

struct TaiKhoan {
    /// Email, hoặc `cookie-<n>` khi là cookie quản trị khai.
    ma: String,
    cookie: String,
    /// Mã thiết bị gửi kèm lời nhắn, giữ nguyên trong một lần chạy.
    may: String,
}

#[derive(Default)]
struct TrangThai {
    ds: Vec<TaiKhoan>,
    be: Be,
}

/// `{tên: giá trị}` → tiêu đề Cookie. Bỏ mục có ký tự làm vỡ tiêu đề.
pub(crate) fn noi_cookie(ds: &Map<String, Value>) -> Option<String> {
    let sach = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_graphic() && b != b';');
    let ra: Vec<String> =
        ds.iter().filter_map(|(k, v)| v.as_str().filter(|v| sach(k) && sach(v)).map(|v| format!("{k}={v}"))).collect();
    (!ra.is_empty()).then(|| ra.join("; "))
}

/// Các phiên đăng nhập tự động, tài khoản đăng nhập trước đứng trước.
fn ds_phien(phien: &Map<String, Value>) -> Vec<(String, String)> {
    let mut ds: Vec<_> = phien
        .iter()
        .filter_map(|(email, p)| {
            let cookie = noi_cookie(p["du_lieu"]["cookies"].as_object()?)?;
            let luc = p["luc_dau"].as_u64().or_else(|| p["luc"].as_u64()).unwrap_or(0);
            Some((luc, email.clone(), cookie))
        })
        .collect();
    ds.sort();
    ds.into_iter().map(|(_, e, c)| (e, c)).collect()
}

pub struct MuseWeb {
    cho_phep_loopback: bool,
    da_cai: bool,
    goc: String,
    nhip: Nhip,
    /// Cookie quản trị dán tay.
    khai_tay: Mutex<Vec<(String, String)>>,
    tt: Arc<Mutex<TrangThai>>,
    khoa_may: Mutex<BTreeMap<String, KhoaMay>>,
}

pub fn dang_ky(cau_hinh: &CauHinh, bo_giai_ma: &dyn BoGiaiMaKhoa, so: &SoNhaCungCap) {
    let bi_mat = match kho::doc_bi_mat_module_json(cau_hinh, ID, bo_giai_ma) {
        Ok(v) => v.unwrap_or(Value::Null),
        Err(e) => {
            tracing::warn!(module = ID, loi = %e, "không đọc được kho phiên, module không chạy");
            return;
        }
    };
    let cong_khai = kho::doc_cau_hinh_cong_khai_module(&cau_hinh.data_dir, ID).unwrap_or(Value::Null);
    let goc = cong_khai["base_url"].as_str().map(|s| s.trim().trim_end_matches('/')).filter(|s| !s.is_empty()).unwrap_or(GOC);
    // Phiên chỉ được gửi tới muse.ai; địa chỉ khác chỉ dành cho kiểm thử trên chính máy này.
    let noi_bo = reqwest::Url::parse(goc).is_ok_and(|u| u.host_str() == Some("127.0.0.1"));
    if goc != GOC && !(noi_bo && cau_hinh.cho_phep_loopback) {
        tracing::warn!(module = ID, "«base_url» chỉ dùng được khi kiểm thử với 127.0.0.1, module không chạy");
        return;
    }
    let nhip = if noi_bo {
        Nhip {
            hoi: Duration::from_millis(20),
            lang: Duration::from_millis(200),
            im: Duration::from_millis(450),
            toi_da: Duration::from_secs(3),
            tran: Duration::from_secs(6),
            gui: Duration::from_secs(1),
            // Cách hạn 3 s đủ xa để bài thử phân biệt được «nhả sớm» với «chờ tới hạn».
            im_anh: Duration::from_millis(2400),
        }
    } else {
        Nhip {
            hoi: Duration::from_secs(2),
            lang: Duration::from_secs(10),
            im: Duration::from_secs(120),
            toi_da: Duration::from_secs(300),
            tran: Duration::from_secs(1800),
            gui: Duration::from_secs(30),
            im_anh: Duration::from_secs(60),
        }
    };
    let mw = MuseWeb {
        cho_phep_loopback: cau_hinh.cho_phep_loopback,
        da_cai: kho::co_cau_hinh_module(&cau_hinh.data_dir, ID),
        goc: goc.to_string(),
        nhip,
        khai_tay: Mutex::new(danh_ma_cookie(&ds_cookie(bi_mat.get("cookies")))),
        tt: Arc::default(),
        khoa_may: Mutex::default(),
    };
    mw.nap_phien(bi_mat["phien_dang_nhap_tu_dong"].as_object().unwrap_or(&Map::new()));
    so.dang_ky(Arc::new(mw));
}

/// Lỗi trả khách, và lý do ghi cho tài khoản nếu lỗi thuộc về tài khoản.
fn phan_loai(e: &Hong) -> (LoiApi, Option<LyDo>) {
    let loi = |ma: u16, tin: String, code: &str| LoiApi::new(ma, format!("{TEN}: {tin}"), Some("api_error"), Some(code));
    match e {
        Hong::Phien => (loi(503, LyDo::CanDangNhapLai.thong_diep().into(), "no_account_available"), Some(LyDo::CanDangNhapLai)),
        Hong::CanXacMinh => (loi(503, LyDo::CanXacMinh.thong_diep().into(), "no_account_available"), Some(LyDo::CanXacMinh)),
        Hong::Ma(429, _) => (loi(429, LyDo::QuaTai.thong_diep().into(), "rate_limit_exceeded"), Some(LyDo::QuaTai)),
        Hong::HetGio => (loi(504, "không trả lời kịp".into(), "timeout"), None),
        Hong::TinLa(n) => (loi(504, format!("đã nhắn lại {n} tin nhưng w2a chưa nhận ra kiểu tin này, khuôn tin nằm trong nhật ký"), "upstream_shape_changed"), None),
        Hong::GuiDo => (loi(504, "nhận lời nhắn quá chậm, chưa rõ đã tới hay chưa nên không tự gửi lại".into(), "timeout"), None),
        Hong::Ma(ma, buoc) => (loi(502, format!("{buoc} trả mã {ma}"), "upstream_error"), None),
        Hong::KetNoi(buoc) => (loi(502, format!("mất kết nối ở bước {buoc}"), "upstream_unreachable"), None),
        Hong::Dang(tin) => (loi(502, (*tin).into(), "upstream_shape_changed"), None),
        Hong::KhongAnh => (loi(502, "trả lời mà không vẽ ảnh nào cho yêu cầu này".into(), "no_image"), None),
    }
}

impl MuseWeb {
    fn khoa_tt(&self) -> MutexGuard<'_, TrangThai> {
        self.tt.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Khoá này luôn lấy TRƯỚC `khoa_tt`.
    fn khoa_khai_tay(&self) -> MutexGuard<'_, Vec<(String, String)>> {
        self.khai_tay.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Thay toàn bộ tài khoản; tài khoản giữ nguyên cookie thì giữ nguyên trạng thái.
    fn dat_tai_khoan(&self, moi: Vec<(String, String)>) {
        let mut tt = self.khoa_tt();
        let bo: Vec<String> =
            tt.ds.iter().filter(|t| !moi.iter().any(|(m, _)| *m == t.ma)).map(|t| t.ma.clone()).collect();
        for ma in bo {
            tt.be.go(&ma);
            tt.ds.retain(|t| t.ma != ma);
        }
        for (ma, cookie) in moi {
            if let Some(t) = tt.ds.iter_mut().find(|t| t.ma == ma) {
                if t.cookie != cookie {
                    t.cookie = cookie;
                    tt.be.xu_ly_xong(&ma);
                }
            } else if tt.be.them_email(&ma).is_ok() {
                tt.ds.push(TaiKhoan { ma, cookie, may: format!("{:016x}", rand::random::<u64>()) });
            } else {
                tracing::warn!(module = ID, "đã đủ tài khoản, phiên này không được dùng");
            }
        }
    }

    fn loi_het_tai_khoan(&self, kn: &str) -> LoiApi {
        let mut tt = self.khoa_tt();
        if tt.be.tat_ca_tam_dung() {
            return LoiApi::new(503, format!("Mọi tài khoản {TEN} đang tạm dừng."), Some("api_error"), Some("accounts_paused"));
        }
        let ds = tt.be.trang_thai(kn, bay_gio());
        let ly_do: Vec<String> =
            ds.iter().filter_map(|s| Some(format!("tài khoản {}: {}", s.thu_tu, s.ly_do?.thong_diep()))).collect();
        let tin = if ds.is_empty() {
            format!("{TEN} chưa có tài khoản nào.")
        } else {
            format!("Không còn tài khoản {TEN} dùng được ({}).", ly_do.join(" ; "))
        };
        LoiApi::new(503, tin, Some("api_error"), Some("no_account_available"))
    }

    /// Mã các tài khoản theo thứ tự thử. Mọi tài khoản đều nghỉ thì vẫn thử tài khoản sắp hồi nhất.
    fn ung_vien(&self, kn: &str) -> Vec<String> {
        let mut tt = self.khoa_tt();
        let now = bay_gio();
        let ma = tt.be.thu_tu_thu(kn, now);
        ma
    }

    fn khoa_may(&self, vm_id: &str) -> KhoaMay {
        let mut bang = self.khoa_may.lock().unwrap_or_else(|e| e.into_inner());
        // Chỉ bỏ khoá khi bảng là nơi duy nhất còn giữ nó và dấu lượt dở đã hết hạn (hoặc không còn dấu), để bảng không
        // phình mãi vì máy ảo cũ không ai quay lại.
        bang.retain(|_, khoa| {
            Arc::get_mut(khoa).is_none_or(|k| k.get_mut().as_ref().is_some_and(|dd| dd.het_han > Instant::now()))
        });
        Arc::clone(bang.entry(vm_id.to_string()).or_default())
    }

    /// `None`: tài khoản vừa tạm dừng hoặc máy ảo bận mà người gọi chưa muốn chờ.
    /// Chỉ xếp lại tài khoản bận, không xếp lại tài khoản đang tạm dừng.
    async fn mo_voi(&self, tk: &str, kn: &str, muc: &Value, cho: bool) -> Result<Option<Luot>, Hong> {
        let doc_phien = || -> Result<Option<(String, String)>, Hong> {
            let tt = self.khoa_tt();
            if tt.be.dang_tam_dung(tk) {
                return Ok(None);
            }
            let t = tt.ds.iter().find(|t| t.ma == tk).ok_or(Hong::Phien)?;
            Ok(Some((t.cookie.clone(), t.may.clone())))
        };
        let Some((cookie, mut may)) = doc_phien()? else { return Ok(None) };
        let mut cong = cong::mo(&self.goc, self.cho_phep_loopback, &cookie).await?;
        let mut giu = loop {
            let khoa = self.khoa_may(&cong.vm_id);
            match Arc::clone(&khoa).try_lock_owned() {
                Ok(giu) => break giu,
                Err(_) if !cho => return Ok(None),
                Err(_) => {}
            }
            // Cổng có thể quá hạn trong lúc chờ; tới lượt mới đọc lại cookie và mở cổng mới.
            let vm_id = cong.vm_id.clone();
            drop(cong);
            let giu = khoa.lock_owned().await;
            let Some((cookie, may_moi)) = doc_phien()? else { return Ok(None) };
            may = may_moi;
            cong = cong::mo(&self.goc, self.cho_phep_loopback, &cookie).await?;
            if cong.vm_id == vm_id {
                break giu;
            }
            // Đăng nhập lại sang máy khác: nhả khoá cũ rồi lấy đúng khoá của máy mới.
            drop(giu);
        };
        if !cho && (*giu).as_ref().is_some_and(|dd| Instant::now() < dd.het_han) {
            return Ok(None);
        }
        // Lượt trước còn dở (khách ngắt, hay im lặng mà Muse chưa báo xong) thì chờ nó viết xong, kẻo tin muộn của nó lọt vào lượt này.
        // Bị huỷ giữa chừng thì dấu vẫn còn trong khoá cho lượt sau.
        if self.khoa_tt().be.dang_tam_dung(tk) {
            return Ok(None);
        }
        if let Some(dd) = giu.as_mut() {
            cho_luot_truoc(&mut cong, &may, dd, self.nhip).await?;
        }
        if self.khoa_tt().be.dang_tam_dung(tk) {
            return Ok(None);
        }
        let truoc = doc_lich_su(&mut cong, &may).await?;
        let moc = truoc["chat_events"].as_array().into_iter().flatten().map(so_thu_tu).max().unwrap_or(0);
        let mut cu = ma_tin_da_co(&truoc);
        cu.extend((*giu).iter().flat_map(|dd| dd.chay.iter().cloned()));
        let het_han = Instant::now() + self.nhip.toi_da;
        if self.khoa_tt().be.dang_tam_dung(tk) {
            return Ok(None);
        }
        // Ghi dấu TRƯỚC khi gửi: huỷ hay lỗi lúc gửi cũng không làm mất dấu. Gửi báo lỗi hay hết giờ gửi
        // thì KHÔNG chắc lời nhắn đã tới Muse chưa, nên dấu ở lại cho lượt sau chờ.
        let chay = cu.iter().filter(|m| m.starts_with(MA_CHAY)).cloned().collect();
        *giu = Some(DoDang { moc, het_han, chay, cho_anh: kn == ANH, chu: BTreeMap::new(), doi_cuoi: None });
        let than = json!({"items": muc, "node_id": may, "capabilities": {}});
        let gui = cong.gui("POST", "/chat/stream", Some(&than), self.nhip.gui);
        let ket_gui = tokio::time::timeout(self.nhip.toi_da, gui).await.unwrap_or(Err(Hong::GuiDo));
        // Hạn chờ tính từ lúc THÔI gửi, dù gửi được hay hỏng: gửi ảnh lớn có thể ngốn gần hết `toi_da`, giữ hạn cũ thì dấu đã hết hiệu lực.
        let het_han = Instant::now() + self.nhip.toi_da;
        if let Some(dd) = giu.as_mut() {
            dd.het_han = het_han;
        }
        if let Err(e) = ket_gui {
            // Đứt kết nối lúc đang gửi cũng không chắc: Muse có thể đã nhận trọn lời nhắn. Gửi lại sang tài khoản khác là hỏi hai lần.
            return Err(if matches!(e, Hong::KetNoi(_)) { Hong::GuiDo } else { e });
        }
        Ok(Some(Luot {
            cong,
            may,
            giu,
            nhip: self.nhip,
            moc,
            cu,
            // Nhớ cả tin trước mốc để giữ `seq` lần đầu thấy của chúng (xem `nho_su_kien`).
            da_thay: truoc["chat_events"].as_array().cloned().unwrap_or_default(),
            biet: BTreeMap::new(),
            da_phat: String::new(),
            chu_cuoi: None,
            het_han,
            xong_truoc: false,
            lam_sau: None,
            da_thang: false,
            chua_nhan: Vec::new(),
            rong: None,
            im_lang: false,
            bat_dau: Instant::now(),
            tai_khoan: tk.to_string(),
            kn: kn.to_string(),
            tt: Arc::clone(&self.tt),
        }))
    }

    /// Gửi lời nhắn, đổi tài khoản tới khi có tài khoản GỬI ĐƯỢC. Sau đó không đổi nữa để khỏi hỏi Muse hai lần. Tài khoản còn dấu
    /// lượt trước chưa xác nhận xong thì để sau cùng: hết tài khoản khác mới chờ nó.
    async fn mo(&self, kn: &str, muc: Value) -> Result<Luot, LoiApi> {
        let mut loi_cuoi = None;
        let mut da_loi_may_chu = false;
        let mut hang: VecDeque<_> = self.ung_vien(kn).into_iter().map(|tk| (tk, false)).collect();
        while let Some((tk, cho)) = hang.pop_front() {
            if self.khoa_tt().be.dang_tam_dung(&tk) {
                continue;
            }
            crate::luong_dung::bao_phuc_vu(&tk);
            let e = match self.mo_voi(&tk, kn, &muc, cho).await {
                Ok(Some(l)) => return Ok(l),
                Ok(None) => {
                    if !cho && !self.khoa_tt().be.dang_tam_dung(&tk) {
                        hang.push_back((tk, true));
                    }
                    continue;
                }
                Err(e) => e,
            };
            tracing::warn!(module = ID, loi = ?e, "chưa gửi được lời nhắn");
            let (loi, ly_do) = phan_loai(&e);
            if e == Hong::GuiDo {
                return Err(loi);
            }
            if let Some(l) = ly_do {
                self.khoa_tt().be.bao_loi(&tk, l, kn, None, bay_gio());
                loi_cuoi = Some(if loi.ma == 503 { self.loi_het_tai_khoan(kn) } else { loi });
                continue;
            }
            loi_cuoi = Some(loi);
            // Lỗi phía Muse hoặc mạng: tài khoản thường chỉ thử thêm đúng một tài khoản nữa, nhưng tài khoản đã để sau
            // (mỗi tài khoản để sau nhiều nhất một lần, theo thứ tự ứng viên ban đầu) thì vẫn phải thử tới.
            if !cho && std::mem::replace(&mut da_loi_may_chu, true) {
                hang.retain(|(_, cho)| *cho);
                if hang.is_empty() {
                    break;
                }
            }
        }
        if self.khoa_tt().be.tat_ca_tam_dung() {
            return Err(self.loi_het_tai_khoan(kn));
        }
        Err(loi_cuoi.unwrap_or_else(|| self.loi_het_tai_khoan(kn)))
    }

    async fn mo_chat(&self, than: &Value) -> Result<Luot, LoiApi> {
        let (tin, anh) = tin_chat::doc(than, TEN)?;
        self.mo(CHAT, muc_chat(&tin_chat::gop(&tin), &anh)?).await
    }

    async fn ve(&self, yc: YeuCau) -> Result<PhanHoiTho, LoiApi> {
        if yc.mat_na.is_some() {
            return Err(yeu_cau::sai(format!("{TEN} chưa nhận «mask». Hãy mô tả chỗ cần sửa trong «prompt»."), "unsupported_parameter"));
        }
        let (muc, so) = (cac_muc(&yeu_cau::loi_ve(&yc), &yc.anh)?, yc.so as usize);
        let mut anh = Vec::new();
        while anh.len() < so {
            let kq = match self.mo(ANH, muc.clone()).await {
                Ok(mut l) => l.cho_anh().await.map_err(|e| l.loi_sau_gui(&e)),
                Err(e) => Err(e),
            };
            match kq {
                Ok(a) => anh.extend(a),
                Err(e) if anh.is_empty() => return Err(e),
                Err(e) => {
                    let thieu = format!("Chỉ vẽ được {}/{so} ảnh: {}", anh.len(), e.thong_diep);
                    return Ok(yeu_cau::tra_anh(&anh, yc.tra_url, Some(thieu)));
                }
            }
        }
        anh.truncate(so);
        Ok(yeu_cau::tra_anh(&anh, yc.tra_url, None))
    }
}

fn khuc(id: &str, luc: u64, delta: &Value, ket: Option<&str>) -> String {
    let k = json!({
        "id": id, "object": "chat.completion.chunk", "created": luc, "model": MODEL,
        "choices": [{"index": 0, "delta": delta, "finish_reason": ket}]
    });
    format!("data: {k}\n\n")
}

impl NhaCungCapChat for MuseWeb {
    fn dat_tam_dung(&self, email: &std::collections::BTreeSet<String>) {
        self.khoa_tt().be.dat_tam_dung_email(email);
    }

    fn id(&self) -> &str {
        ID
    }

    fn ten(&self) -> &str {
        "Muse Web (muse.ai)"
    }

    fn tien_to(&self) -> &str {
        TIEN_TO
    }

    fn tim_web(&self) -> bool {
        true
    }

    fn cung_cap(&self) -> Vec<String> {
        [CHAT, ANH, "anh_sua"].map(str::to_string).to_vec()
    }

    /// Ứng dụng web của Muse không cho chọn model, nên chỉ có một, và chỉ khi có tài khoản.
    fn danh_sach_models(&self) -> Vec<ThongTinModel> {
        if self.khoa_tt().ds.is_empty() {
            return Vec::new();
        }
        vec![
            ThongTinModel { id: MODEL.into(), nhan: Some(TEN.into()), kha_nang: vec![CHAT.into()], muc: vec![] },
            ThongTinModel { id: MODEL_ANH.into(), nhan: Some("Vẽ và sửa ảnh".into()), kha_nang: vec![ANH.into(), "anh_sua".into()], muc: vec![] },
        ]
    }

    fn chat<'a>(&'a self, than: &'a Value, stream: bool) -> BoxFutureChat<'a> {
        Box::pin(async move {
            let mut l = self.mo_chat(than).await?;
            while l.ke().await.map_err(|e| l.loi_sau_gui(&e))?.is_some() {}
            let (id, luc, chu) = (format!("chatcmpl-{:032x}", rand::random::<u128>()), bay_gio(), l.tron());
            if stream {
                let dau = khuc(&id, luc, &json!({"role": "assistant", "content": chu}), None);
                let cuoi = khuc(&id, luc, &json!({}), Some(l.ket()));
                return Ok(PhanHoiChat::Sse(vec![format!("{dau}{cuoi}data: [DONE]\n\n").into_bytes()]));
            }
            let tron = json!({
                "id": id, "object": "chat.completion", "created": luc, "model": MODEL,
                "choices": [{"index": 0, "message": {"role": "assistant", "content": chu}, "finish_reason": l.ket()}],
                // Muse không báo số token.
                "usage": null
            });
            Ok(PhanHoiChat::Json(tron.to_string().into_bytes()))
        })
    }

    fn chat_luong<'a>(&'a self, than: &'a Value) -> BoxFutureLuong<'a> {
        Box::pin(async move {
            let l = self.mo_chat(than).await?;
            let (id, luc) = (format!("chatcmpl-{:032x}", rand::random::<u128>()), bay_gio());
            Ok(KetQuaLuong::Luong(Box::pin(futures_util::stream::unfold(Some((l, id, luc)), |tt| async move {
                let (mut l, id, luc) = tt?;
                let dau = l.da_phat.is_empty();
                Some(match l.ke().await {
                    Ok(Some(chu)) => {
                        let d = if dau { json!({"role": "assistant", "content": chu}) } else { json!({"content": chu}) };
                        (Ok(khuc(&id, luc, &d, None).into()), Some((l, id, luc)))
                    }
                    Ok(None) => (Ok(format!("{}data: [DONE]\n\n", khuc(&id, luc, &json!({}), Some(l.ket()))).into()), None),
                    Err(e) => {
                        tracing::warn!(module = ID, loi = ?e, "stream chat dừng sớm");
                        let loi = l.loi_sau_gui(&e);
                        let v = json!({"error": {"message": loi.thong_diep, "type": loi.loai, "code": loi.code}});
                        (Ok(format!("data: {v}\n\n").into()), None)
                    }
                })
            }))))
        })
    }

    fn goi_kha_nang<'a>(&'a self, _kha_nang: &'a str, than: &'a Value) -> BoxFutureTho<'a> {
        Box::pin(async move { self.ve(yeu_cau::tu_json(than, TIEN_TO, TIEN_TO)?).await })
    }

    fn goi_kha_nang_tep<'a>(&'a self, _kha_nang: &'a str, yc: &'a YeuCauTep) -> BoxFutureTho<'a> {
        Box::pin(async move { self.ve(yeu_cau::tu_tep(yc, TIEN_TO, TIEN_TO)?).await })
    }

    fn nap_phien(&self, phien: &Map<String, Value>) {
        let tay = self.khoa_khai_tay();
        self.dat_tai_khoan(ds_phien(phien).into_iter().chain(tay.iter().cloned()).collect());
    }

    fn truong_cookie(&self) -> Option<&'static str> {
        Some("cookies")
    }

    fn nap_cookie(&self, ds: &[String]) {
        let mut tay = self.khoa_khai_tay();
        let mut moi: Vec<_> =
            self.khoa_tt().ds.iter().filter(|t| !tay.iter().any(|(m, _)| *m == t.ma)).map(|t| (t.ma.clone(), t.cookie.clone())).collect();
        *tay = danh_ma_cookie(ds);
        moi.extend(tay.iter().cloned());
        self.dat_tai_khoan(moi);
    }

    fn kiem_cookie<'a>(&'a self, cookie: &'a str) -> crate::module_rust::BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            match cong::mo(&self.goc, self.cho_phep_loopback, cookie).await {
                Ok(_) => Ok(()),
                Err(Hong::Phien) => Err("Muse không nhận cookie này. Đăng nhập lại muse.ai rồi lấy cookie mới.".into()),
                Err(e) => Err(phan_loai(&e).0.thong_diep),
            }
        })
    }

    fn phien_hong(&self) -> Vec<String> {
        let tay = self.khoa_khai_tay();
        let hong = self.khoa_tt().be.trang_thai("chat", bay_gio());
        hong.into_iter()
            .filter(|s| s.ly_do == Some(LyDo::CanDangNhapLai) && !tay.iter().any(|(m, _)| *m == s.id))
            .map(|s| s.id)
            .collect()
    }

    fn dang_dung(&self) -> bool {
        self.da_cai || !self.khoa_tt().ds.is_empty()
    }

    fn con_tra_loi(&self) -> bool {
        self.khoa_tt().be.dang_dung("chat", bay_gio()).is_some()
    }

    fn vai_tro(&self, email: &str) -> Option<&'static str> {
        self.khoa_tt().be.vai_tro("chat", email, bay_gio())
    }

    fn nghi(&self, email: &str) -> Vec<NghiViec> {
        self.khoa_tt().be.nghi(email, bay_gio())
    }

    fn trang_thai_suc_khoe(&self) -> Option<Value> {
        let ds: Vec<Value> = self
            .khoa_tt()
            .be
            .trang_thai("chat", bay_gio())
            .into_iter()
            .map(|s| {
                json!({
                    "thu_tu": s.thu_tu,
                    "vai_tro": s.vai_tro.ma(),
                    "ly_do": s.ly_do.map(LyDo::thong_diep),
                    "hoi_luc": s.het_luc,
                })
            })
            .collect();
        Some(json!({"tai_khoan": ds}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Mỗi kiểu tin đã gặp là một mục trong `khuon-tin.json`: thêm mục là thêm một tình huống, không phải viết bài thử mới.
    #[test]
    fn moi_kieu_tin_da_gap_duoc_xep_dung_loai() {
        let ds: Value = serde_json::from_str(include_str!("khuon-tin.json")).expect("json");
        let chay = HashSet::from(["chay-loi-nhan"]);
        for m in ds.as_array().expect("danh sách") {
            let loai = if may_khac(&m["tin"], "may-khach") { "MayKhac".into() } else { format!("{:?}", loai_tin(&m["tin"], &chay)) };
            assert_eq!(loai, m["loai"].as_str().expect("loại"), "{}", m["ten"]);
        }
    }

    fn su_kien(seq: u64, ten: &str, chay: &str, may: &str) -> Value {
        let mut p = json!({"message_id": format!("m{seq}"), "status": "completed", "display_text": format!("chữ {seq}"), "chat_context": {"device_id": may}});
        match ten {
            "delta.presentation" => p = json!({"message_id": format!("m{seq}"), "data": {"file": {"path": format!("sandbox://workspace/your_files/{seq}.txt")}}}),
            "message.user" => p["metadata"] = json!({"root_message_execution_id": chay}),
            _ => p["reply_to_message_id"] = json!(chay),
        }
        json!({"seq": seq, "event_name": ten, "payload": p})
    }

    fn tep_nhan(ds: &[Value]) -> Vec<u64> {
        let v = json!({"chat_events": ds});
        cua_luot(&v, 10, &HashSet::new(), false).filter(|sk| tep_cua(sk).is_some()).map(so_thu_tu).collect()
    }

    /// Đo 30/12/2026: tệp đứng ngay sau tin của lượt sinh ra nó, và không mang mã lượt chạy nào.
    #[test]
    fn tep_thuoc_luot_cua_tin_lien_truoc() {
        let (loi, dap) = (su_kien(11, "message.user", "a", "w2a"), su_kien(12, "message.assistant", "a", "w2a"));
        let tep = |n| su_kien(n, "delta.presentation", "", "");
        assert_eq!(tep_nhan(&[loi.clone(), dap.clone(), tep(13)]), [13]);
        assert_eq!(tep_nhan(&[loi.clone(), su_kien(12, "message.assistant", "khac", ""), tep(13), su_kien(14, "message.assistant", "a", "w2a"), tep(15)]), [15], "tệp của Muse khác không lọt vào câu trả lời");
        assert_eq!(tep_nhan(&[loi.clone(), tep(12)]), [0_u64; 0], "chưa có tin nào thì chưa biết tệp của ai");
        assert_eq!(tep_nhan(&[loi.clone(), tep(12), su_kien(13, "message.assistant", "a", "w2a")]), [12]);
        assert_eq!(tep_nhan(&[su_kien(9, "message.assistant", "truoc", "w2a"), tep(11), su_kien(12, "message.user", "a", "w2a"), su_kien(13, "message.assistant", "a", "w2a")]), [0_u64; 0], "tệp của lượt trước tới sau mốc");
        let mut dau = vec![tep(12), dap.clone()];
        bo_may_khac(&mut dau, "w2a");
        assert_eq!(dau, [dap], "tin của tệp đã trôi mất thì không biết tệp của ai");
        let mut ds = vec![loi, su_kien(12, "message.assistant", "dt", "dien-thoai"), tep(13), su_kien(14, "message.assistant", "a", "w2a")];
        bo_may_khac(&mut ds, "w2a");
        assert_eq!(ds.iter().map(so_thu_tu).collect::<Vec<_>>(), [11, 14], "tệp chủ nhà nhận trên điện thoại cũng bỏ");
    }

    #[test]
    fn cau_tra_loi_muon_cua_loi_nhan_truoc_khong_lot_vao_luot_nay() {
        let cu = ma_tin_da_co(&json!({"chat_events": [su_kien(9, "message.user", "truoc", "w2a")]}));
        let v = json!({"chat_events": [
            su_kien(11, "message.user", "a", "w2a"), su_kien(12, "message.assistant", "truoc", "w2a"), su_kien(13, "delta.presentation", "", ""),
            su_kien(14, "message.assistant", "lam-sau", "w2a"),
        ]});
        assert_eq!(cua_luot(&v, 10, &cu, true).map(so_thu_tu).collect::<Vec<_>>(), [14], "cả tệp đi liền sau câu ấy cũng bỏ");
    }

    #[test]
    fn lam_sau_khong_noi_duoc_voi_luot_nay_thi_bo() {
        let khong = HashSet::new();
        let loi = su_kien(11, "message.user", "a", "w2a");
        let muon = su_kien(12, "message.assistant", "lam-sau", "w2a");
        let v = json!({"chat_events": [loi.clone(), muon.clone()]});
        assert!(!co_lam_sau_nhan(&v, 10, &khong), "kết quả làm sau không mã liên kết và chưa có tin thẳng của lượt này");
        assert_eq!(loc_lam_sau(v, 10, &khong)["chat_events"].as_array().unwrap().len(), 1);
        // Câu thẳng rỗng giao việc đứng trước kết quả làm sau: nối được, và câu rỗng không tính là đã trả lời.
        let mut giao = su_kien(12, "message.assistant", "a", "w2a");
        giao["payload"]["display_text"] = json!("");
        let v = json!({"chat_events": [loi.clone(), giao, su_kien(13, "message.assistant", "lam-sau", "w2a")]});
        assert!(!thang_co_chu(&v, 10, &khong));
        assert!(co_lam_sau_nhan(&v, 10, &khong));
        // Kết quả muộn đứng trước câu giao việc của lượt này vẫn bị bỏ, kết quả sau câu giao việc thì giữ.
        let mut giao = su_kien(13, "message.assistant", "a", "w2a");
        giao["payload"]["display_text"] = json!("");
        let v = json!({"chat_events": [loi, giao, su_kien(14, "message.assistant", "lam-sau", "w2a"), muon]});
        let v = loc_lam_sau(v, 10, &khong);
        assert_eq!(v["chat_events"].as_array().unwrap().iter().map(so_thu_tu).collect::<Vec<_>>(), [11, 13, 14]);
    }

    #[test]
    fn lam_sau_mot_minh_van_nhan_duoc() {
        let khong = HashSet::new();
        let loi = su_kien(11, "message.user", "a", "w2a");
        let muon = su_kien(12, "message.assistant", "lam-sau", "w2a");
        // Không có câu thẳng nào: kết quả trợ lý phụ là câu trả lời duy nhất của lượt.
        let v = json!({"chat_events": [loi.clone(), muon.clone()]});
        assert!(nhan_lam_sau(&v, 10, &khong));
        // Đã có câu thẳng đứng sau kết quả ấy thì nó không nối được với lượt này nữa.
        let mut giao = su_kien(13, "message.assistant", "a", "w2a");
        giao["payload"]["display_text"] = json!("");
        let v = json!({"chat_events": [loi, muon, giao]});
        assert!(!nhan_lam_sau(&v, 10, &khong));
    }

    #[test]
    fn tin_cap_nhat_tai_cho_giu_seq_lan_dau_thay() {
        let khong = HashSet::new();
        let mut nho = vec![su_kien(9, "message.assistant", "lam-sau", "w2a")];
        let mut cap_nhat = su_kien(14, "message.assistant", "lam-sau", "w2a");
        cap_nhat["payload"]["message_id"] = json!("m9");
        let mut v = json!({"chat_events": [su_kien(11, "message.user", "a", "w2a"), su_kien(12, "delta.presentation", "", ""), cap_nhat]});
        nho_su_kien(&mut v, 10, &mut nho);
        assert_eq!(nho[0]["seq"], 9);
        assert_eq!(cua_luot(&v, 10, &khong, true).map(so_thu_tu).collect::<Vec<_>>(), [0_u64; 0], "tệp của tin trước mốc không bị gán cho lượt này");
    }

    #[test]
    fn loi_5xx_cua_post_gui_tin_khong_phai_loi_tai_tep() {
        assert!(!loi_tep_tam(&Hong::Ma(503, "/chat/stream")));
        assert!(loi_tep_tam(&Hong::Ma(503, "máy ảo")));
        assert!(!loi_tep_tam(&Hong::Ma(404, "máy ảo")));
    }

    #[test]
    fn loi_nhan_troi_khoi_lich_su_van_nhan_ra_cau_tra_loi() {
        let mut nho = Vec::new();
        nho_su_kien(&mut json!({"chat_events": [su_kien(11, "message.user", "a", "w2a")]}), 10, &mut nho);
        let mut sau = json!({"chat_events": [su_kien(40, "message.assistant", "a", "w2a")]});
        nho_su_kien(&mut sau, 10, &mut nho);
        assert_eq!(tin_tra_loi(&sau, 10, &HashSet::new(), false).map(so_thu_tu).collect::<Vec<_>>(), [40]);
    }

    #[test]
    fn tin_sua_tai_cho_giu_cho_dung_ban_dau() {
        let (khong, mut biet) = (HashSet::new(), BTreeMap::new());
        let mut tin = su_kien(12, "message.assistant", "a", "w2a");
        let loi = su_kien(11, "message.user", "a", "w2a");
        gom_tra_loi(&json!({"chat_events": [loi, tin.clone()]}), 10, &khong, false, &mut biet);
        tin["seq"] = json!(20);
        tin["payload"]["display_text"] = json!("chữ 12 thêm");
        gom_tra_loi(&json!({"chat_events": [su_kien(11, "message.user", "a", "w2a"), tin]}), 10, &khong, false, &mut biet);
        assert_eq!(biet.values().collect::<Vec<_>>(), [&(12, "chữ 12 thêm".to_string())]);
    }
}
