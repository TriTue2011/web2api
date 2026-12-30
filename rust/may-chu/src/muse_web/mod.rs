//! Module `muse2api`: trò chuyện, vẽ và sửa ảnh bằng tài khoản muse.ai của người dùng.
//!
//! Phiên lấy từ kết quả đăng nhập tự động (`phien_dang_nhap_tu_dong` trong `bi_mat/muse2api.json`) hoặc cookie quản trị đã khai
//! (`cookies`). Mỗi lượt mở một kết nối mới tới máy ảo của tài khoản, gửi lời nhắn rồi hỏi lịch sử tới khi trợ lý trả lời xong:
//! tin trả lời mang `status = completed` khi viết xong (đo 25/12/2026), nên coi là xong khi hai lần hỏi liên tiếp thấy mọi tin đã
//! xong mà không đổi chữ; Muse có lúc không bao giờ đánh dấu xong nên im lặng đủ lâu thì trả phần chữ đã có.
//!
//! Ảnh cũng là một lượt trò chuyện: trợ lý vẽ xong thì tin trả lời kèm đường dẫn tệp trong máy ảo (đo 24/12/2026).
//!
//! Muse chỉ có một cuộc trò chuyện chính cho mỗi tài khoản, nên các lượt trên cùng tài khoản xếp hàng. Lượt trước chưa được xác
//! nhận là xong (khách ngắt luồng hay hết hạn im lặng) thì khoá được nhả nhưng để lại dấu `DoDang` trong chính khoá: lượt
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

/// Các mốc chờ của một lượt.
#[derive(Clone, Copy)]
struct Nhip {
    hoi: Duration,
    /// Im lặng bấy lâu sau chữ cuối thì coi là trả lời xong.
    lang: Duration,
    /// Có chữ mà mãi không thấy dấu `completed`: im lặng bấy lâu thì coi là xong, trả phần chữ đã có. Muse hay ngừng cả chục giây
    /// để nghĩ giữa câu (đo 26/12/2026: ngừng hơn 10 giây ngay sau ba ký tự đầu của một câu trả lời dài), nên phải dài hơn `lang` nhiều.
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

/// Mã các tin trợ lý đã có trong lịch sử. Muse cập nhật tin đang viết TẠI CHỖ (cùng mã, `seq` mới), nên tin viết dở của lượt
/// trước mà viết tiếp sau khi lượt này đã gửi sẽ mang `seq` lớn hơn mốc: phải loại theo mã, không chỉ theo `seq`.
fn ma_tin_da_co(lich_su: &Value) -> HashSet<String> {
    lich_su["chat_events"].as_array().into_iter().flatten().filter(|sk| sk["event_name"] == "message.assistant").map(ma_tin).collect()
}

/// Các tin trợ lý trả lời lượt này: bỏ tin trước mốc, tin đã có từ trước lời nhắn (`cu`, xem `ma_tin_da_co`) và tin Muse tự đẩy
/// (chúng trỏ tới một tin khác). Tin trả lời một lời nhắn không thể có trước lời nhắn đó.
fn tin_tra_loi<'a>(lich_su: &'a Value, moc: u64, cu: &'a HashSet<String>) -> impl Iterator<Item = &'a Value> {
    lich_su["chat_events"].as_array().into_iter().flatten().filter(move |sk| {
        sk["event_name"] == "message.assistant"
            && so_thu_tu(sk) > moc
            && !cu.contains(&ma_tin(sk))
            && !co(&sk["reply_to_message_id"])
            && !co(&sk["payload"]["reply_to_message_id"])
    })
}

/// Địa chỉ tải các ảnh trợ lý gửi kèm, theo thứ tự.
fn duong_anh(lich_su: &Value, moc: u64, cu: &HashSet<String>) -> Vec<String> {
    let mut ds = Vec::new();
    for sk in tin_tra_loi(lich_su, moc, cu) {
        for r in [&sk["resources"], &sk["payload"]["resources"]].into_iter().filter_map(Value::as_array).flatten() {
            let tep = r["uri"].as_str().and_then(|u| u.strip_prefix("sandbox://")).filter(|t| r["kind"] == "image" && t.starts_with("workspace/"));
            let Some(tep) = tep.filter(|t| !t.split('/').any(|p| p == "..")) else { continue };
            let mut url = reqwest::Url::parse("https://muse.ai/media/raw").expect("hằng số");
            if let Ok(mut p) = url.path_segments_mut() {
                p.extend(tep.split('/'));
            }
            let duong = url.path().to_string();
            if !ds.contains(&duong) {
                ds.push(duong);
            }
        }
    }
    ds
}

/// Mọi tin trả lời lượt này đều đã được Muse đánh dấu `status = completed` (đo 25/12/2026: trường này có mặt khi tin trả
/// lời xong, vắng khi đang viết). Chưa có tin nào thì chưa xong.
fn tat_ca_xong(lich_su: &Value, moc: u64, cu: &HashSet<String>) -> bool {
    let mut co_tin = false;
    for sk in tin_tra_loi(lich_su, moc, cu) {
        co_tin = true;
        if sk["payload"]["status"] != "completed" {
            return false;
        }
    }
    co_tin
}

fn gom_tra_loi(lich_su: &Value, moc: u64, cu: &HashSet<String>, biet: &mut BTreeMap<String, (u64, String)>) {
    for sk in tin_tra_loi(lich_su, moc, cu) {
        let p = &sk["payload"];
        let Some(chu) = [&p["display_text"], &p["content"]].into_iter().filter_map(Value::as_str).find(|s| !s.is_empty()) else {
            if p["status"] == "completed" {
                biet.remove(&ma_tin(sk));
            }
            continue;
        };
        biet.insert(ma_tin(sk), (so_thu_tu(sk), chu.to_string()));
    }
}

/// Lượt đã gửi lời nhắn, đang chờ trợ lý. Giữ khoá của tài khoản tới khi xong hoặc khách ngắt; ngắt giữa chừng thì dấu
/// `DoDang` ở lại trong khoá cho tới khi lượt sau chờ xong (chỉ nhánh «xong theo status» của `ke`, và `cho_anh` khi ảnh đã
/// tới mà mọi tin đã `completed`, mới xoá dấu).
struct Luot {
    cong: Cong,
    tai_khoan: String,
    giu: OwnedMutexGuard<Option<DoDang>>,
    nhip: Nhip,
    moc: u64,
    /// Tin trợ lý đã có trước lời nhắn của lượt này (xem `ma_tin_da_co`).
    cu: HashSet<String>,
    biet: BTreeMap<String, (u64, String)>,
    da_phat: String,
    chu_cuoi: Option<Instant>,
    het_han: Instant,
    /// Lần hỏi trước đã thấy mọi tin trả lời mang `status = completed`.
    xong_truoc: bool,
    bat_dau: Instant,
}

impl Luot {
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

    fn tron(&self) -> String {
        let mut ds: Vec<&(u64, String)> = self.biet.values().collect();
        ds.sort();
        ds.iter().map(|(_, c)| c.as_str()).collect::<Vec<_>>().join("\n\n")
    }


    /// Nghỉ một nhịp rồi xác nhận chữ và ảnh vẫn như `truoc`, mọi tin vẫn `completed`.
    /// Lỗi tài khoản chuyển về bể; lỗi đọc khác thì giữ dấu cho lượt sau tự chờ.
    async fn con_nguyen(&mut self, truoc: &Value) -> Result<bool, Hong> {
        tokio::time::sleep(self.nhip.hoi).await;
        let sau = match self.cong.hoi(LICH_SU).await {
            Ok(v) => v,
            Err(e @ (Hong::Phien | Hong::CanXacMinh | Hong::Ma(429, _))) => return Err(e),
            Err(_) => return Ok(false),
        };
        let chup = |v: &Value| {
            let mut chu = BTreeMap::new();
            gom_tra_loi(v, self.moc, &self.cu, &mut chu);
            (chu, duong_anh(v, self.moc, &self.cu))
        };
        Ok(tat_ca_xong(&sau, self.moc, &self.cu) && chup(&sau) == chup(truoc))
    }

    /// Chờ trợ lý gửi ảnh rồi tải về. Muse có thể nhắn vài chữ trước khi vẽ, nên chờ lâu hơn lúc trò chuyện.
    async fn cho_anh(&mut self) -> Result<Vec<Vec<u8>>, Hong> {
        // Mọi tin đã `completed` ở lần hỏi gần nhất chưa: chưa xong thì Muse còn đang vẽ, không bỏ cuộc theo im lặng của chữ.
        let mut xong = false;
        loop {
            let nay = Instant::now();
            // Đã có chữ, mọi tin đã xong mà im lặng đủ lâu không thấy ảnh: bỏ cuộc như cũ, dấu dở dang ở lại cho lượt sau chờ ảnh tới muộn.
            if xong && self.chu_cuoi.is_some_and(|l| nay - l >= self.nhip.lang * 5) {
                return Err(Hong::KhongAnh);
            }
            if nay >= self.het_han {
                return Err(if self.chu_cuoi.is_some() { Hong::KhongAnh } else { Hong::HetGio });
            }
            tokio::time::sleep(self.nhip.hoi).await;
            let v = self.cong.hoi(LICH_SU).await?;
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
                if tat_ca_xong(&v, self.moc, &self.cu) && self.con_nguyen(&v).await? {
                    *self.giu = None;
                }
                return Ok(anh);
            }
            xong = tat_ca_xong(&v, self.moc, &self.cu);
            gom_tra_loi(&v, self.moc, &self.cu, &mut self.biet);
            let du = self.tron();
            if du != self.da_phat {
                self.da_phat = du;
                self.co_chu_moi(Instant::now());
            }
        }
    }

    /// Đệm các phần chữ nối thêm tới khi Muse xác nhận xong, vì tin đang viết có thể bị sửa tại chỗ.
    async fn ke(&mut self) -> Result<(VecDeque<String>, &'static str), Hong> {
        let mut loi_lien_tiep = 0;
        let mut da_doc = String::new();
        let mut dem = VecDeque::new();
        loop {
            let nay = Instant::now();
            if self.chu_cuoi.is_some_and(|l| nay - l >= self.nhip.im) {
                // Muse có lúc không bao giờ đánh dấu `completed`: im lặng đủ lâu thì trả phần chữ đã có kèm lý do `length`
                // để khách biết câu bị cắt, dấu dở dang ở lại cho lượt sau chờ.
                tracing::warn!(module = ID, ms = self.bat_dau.elapsed().as_millis(), "muse: hết hạn im lặng, không thấy dấu đã xong, trả phần chữ đã có");
                if da_doc.is_empty() {
                    return Err(Hong::Dang("Muse trả lời không có văn bản"));
                }
                return Ok((dem, "length"));
            }
            if nay >= self.het_han {
                // Có chữ mà tới đây là chạm trần cả lượt lúc Muse còn viết: báo lỗi, kẻo câu bị cắt trông như câu đủ.
                return Err(Hong::HetGio);
            }
            tokio::time::sleep(self.nhip.hoi).await;
            // Hai lần hỏi liên tiếp đều thấy mọi tin đã xong, và lần sau không thêm chữ: Muse không viết tiếp tin nào nữa.
            let xong_lien = match self.cong.hoi(LICH_SU).await {
                Ok(v) => {
                    loi_lien_tiep = 0;
                    gom_tra_loi(&v, self.moc, &self.cu, &mut self.biet);
                    let xong = tat_ca_xong(&v, self.moc, &self.cu);
                    let lien = xong && self.xong_truoc;
                    self.xong_truoc = xong;
                    lien
                }
                // Chỉ hỏi lại lịch sử, không bỏ qua lỗi của lời nhắn đã gửi.
                Err(Hong::Ma(500..=599, "máy ảo")) if loi_lien_tiep < 2 => {
                    loi_lien_tiep += 1;
                    self.xong_truoc = false;
                    continue;
                }
                Err(e) => return Err(e),
            };
            let du = self.tron();
            if du != da_doc {
                if let Some(moi) = du.strip_prefix(da_doc.as_str()) {
                    dem.push_back(moi.to_string());
                } else {
                    // Muse viết lại tin: bỏ toàn bộ bản nháp chưa phát.
                    dem.clear();
                    dem.push_back(du.clone());
                }
                da_doc = du;
                self.co_chu_moi(Instant::now());
                continue;
            }
            if xong_lien {
                tracing::info!(module = ID, ms = self.bat_dau.elapsed().as_millis(), "muse: xong theo status");
                *self.giu = None;
                if du.is_empty() {
                    return Err(Hong::Dang("Muse trả lời không có văn bản"));
                }
                return Ok((dem, "stop"));
            }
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
async fn cho_luot_truoc(cong: &mut Cong, dd: &DoDang, nhip: Nhip) -> Result<(), Hong> {
    let (mut xong_truoc, mut truoc) = (false, None);
    let mut bat_dau_cho = None;
    let mut so_lan_doc = 0_u32;
    let mut doi_cuoi = Instant::now();
    let mut da_thay_tin = !dd.chu.is_empty();
    // Không lọc theo mã: ở đây chỉ để biết Muse còn viết hay không, tin viết dở của lượt trước viết tiếp thì càng phải chờ.
    let khong = HashSet::new();
    loop {
        let v = cong.hoi(LICH_SU).await?;
        // Một lần đọc chậm không tự nó chứng minh Muse đã im: quãng tự nhìn chỉ tính từ lúc lần đọc đầu trả về.
        let bat_dau_cho = *bat_dau_cho.get_or_insert_with(Instant::now);
        so_lan_doc += 1;
        let mut chu = BTreeMap::new();
        gom_tra_loi(&v, dd.moc, &khong, &mut chu);
        let anh = duong_anh(&v, dd.moc, &khong);
        let thieu_anh = dd.cho_anh && anh.is_empty();
        // Lần đọc đầu mà chữ vẫn y như lượt trước đã gom thì im lặng đã tính từ lúc chữ đổi lần cuối ở lượt đó.
        let luc_cu = if truoc.is_none() && chu == dd.chu { dd.doi_cuoi } else { None };
        let nay_co = Some((chu, anh));
        let doi = truoc != nay_co;
        let xong = tat_ca_xong(&v, dd.moc, &khong);
        let nay = Instant::now();
        if !da_thay_tin && tin_tra_loi(&v, dd.moc, &khong).next().is_some() {
            da_thay_tin = true;
            doi_cuoi = nay;
        }
        if doi {
            doi_cuoi = luc_cu.unwrap_or(nay);
        }
        // Thiếu ảnh nhưng mọi tin đã xong và đứng yên quá `im_anh`: ảnh không tới nữa, nhả chỗ thay vì chờ tới `het_han`.
        let nha_thieu_anh = thieu_anh && xong && xong_truoc && !doi && so_lan_doc >= 2 && nay - doi_cuoi >= nhip.im_anh;
        // Chữ đứng yên đủ lâu cũng cho lượt sau đi tiếp, kẻo tin không bao giờ báo xong chặn mọi người gọi trên tài khoản đó;
        // lượt trước chưa từng có tin nào thì chỉ chờ `lang × 5` (quyết định 25–26/12, rút yêu cầu g084 A2).
        let nguong_im = if da_thay_tin { nhip.im.max(nhip.lang * 5) } else { nhip.lang * 5 };
        if nha_thieu_anh || (!thieu_anh && ((xong && xong_truoc && !doi) || (nay - doi_cuoi >= nguong_im && so_lan_doc >= 2 && nay - bat_dau_cho >= nhip.lang * 2))) {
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
    /// Lượt vẽ hết hạn mà chưa có ảnh: ưu tiên tài khoản khác, không giữ khoá lâu hơn.
    no_anh: Mutex<HashSet<String>>,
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
            // Gần hạn 3 s của nhịp thử để bài cũ «ảnh không bao giờ tới thì chờ tới hạn» giữ nguyên nghĩa.
            im_anh: Duration::from_millis(2800),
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
        no_anh: Mutex::default(),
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
        if let Some(dd) = &*giu {
            cho_luot_truoc(&mut cong, dd, self.nhip).await?;
        }
        if self.khoa_tt().be.dang_tam_dung(tk) {
            return Ok(None);
        }
        let truoc = cong.hoi(LICH_SU).await?;
        let moc = truoc["chat_events"].as_array().into_iter().flatten().map(so_thu_tu).max().unwrap_or(0);
        let cu = ma_tin_da_co(&truoc);
        let het_han = Instant::now() + self.nhip.toi_da;
        if self.khoa_tt().be.dang_tam_dung(tk) {
            return Ok(None);
        }
        // Ghi dấu TRƯỚC khi gửi: huỷ hay lỗi lúc gửi cũng không làm mất dấu. Gửi báo lỗi hay hết giờ gửi
        // thì KHÔNG chắc lời nhắn đã tới Muse chưa, nên dấu ở lại cho lượt sau chờ.
        *giu = Some(DoDang { moc, het_han, cho_anh: kn == ANH, chu: BTreeMap::new(), doi_cuoi: None });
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
            giu,
            nhip: self.nhip,
            moc,
            cu,
            tai_khoan: String::new(),
            biet: BTreeMap::new(),
            da_phat: String::new(),
            chu_cuoi: None,
            het_han,
            xong_truoc: false,
            bat_dau: Instant::now(),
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
            if !cho && self.no_anh.lock().unwrap_or_else(std::sync::PoisonError::into_inner).contains(&tk) {
                hang.push_back((tk, true));
                continue;
            }
            crate::luong_dung::bao_phuc_vu(&tk);
            let e = match self.mo_voi(&tk, kn, &muc, cho).await {
                Ok(Some(mut l)) => {
                    self.no_anh.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&tk);
                    l.tai_khoan = tk;
                    return Ok(l);
                }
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
        self.mo(CHAT, cac_muc(&format!("{DOC_LAP}\n\n{}", tin_chat::gop(&tin)), &anh)?).await
    }

    /// Lời nhắn đã gửi: ghi nhận lỗi ngay nhưng không thử lại trên tài khoản khác.
    fn loi_sau_gui(tt: &Mutex<TrangThai>, l: &Luot, kn: &str, e: Hong) -> LoiApi {
        let (loi, ly_do) = phan_loai(&e);
        if let Some(ly_do) = ly_do {
            let mut tt = tt.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            tt.be.bao_loi(&l.tai_khoan, ly_do, kn, None, bay_gio());
        }
        loi
    }

    async fn ve(&self, yc: YeuCau) -> Result<PhanHoiTho, LoiApi> {
        if yc.mat_na.is_some() {
            return Err(yeu_cau::sai(format!("{TEN} chưa nhận «mask». Hãy mô tả chỗ cần sửa trong «prompt»."), "unsupported_parameter"));
        }
        let (muc, so) = (cac_muc(&yeu_cau::loi_ve(&yc), &yc.anh)?, yc.so as usize);
        let mut anh = Vec::new();
        while anh.len() < so {
            let kq = match self.mo(ANH, muc.clone()).await {
                Ok(mut l) => l.cho_anh().await.map_err(|e| {
                    if e == Hong::KhongAnh {
                        self.no_anh.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(l.tai_khoan.clone());
                    }
                    Self::loi_sau_gui(&self.tt, &l, ANH, e)
                }),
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
            ThongTinModel { id: MODEL.into(), nhan: Some(TEN.into()), kha_nang: vec![CHAT.into()] },
            ThongTinModel { id: MODEL_ANH.into(), nhan: Some("Vẽ và sửa ảnh".into()), kha_nang: vec![ANH.into(), "anh_sua".into()] },
        ]
    }

    fn chat<'a>(&'a self, than: &'a Value, stream: bool) -> BoxFutureChat<'a> {
        Box::pin(async move {
            let mut l = self.mo_chat(than).await?;
            let (_, ket) = l.ke().await.map_err(|e| Self::loi_sau_gui(&self.tt, &l, CHAT, e))?;
            let chu = l.tron();
            let (id, luc) = (format!("chatcmpl-{:032x}", rand::random::<u128>()), bay_gio());
            if stream {
                let dau = khuc(&id, luc, &json!({"role": "assistant", "content": chu}), None);
                let cuoi = khuc(&id, luc, &json!({}), Some(ket));
                return Ok(PhanHoiChat::Sse(vec![format!("{dau}{cuoi}data: [DONE]\n\n").into_bytes()]));
            }
            let tron = json!({
                "id": id, "object": "chat.completion", "created": luc, "model": MODEL,
                "choices": [{"index": 0, "message": {"role": "assistant", "content": chu}, "finish_reason": ket}],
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
            let tt = Arc::clone(&self.tt);
            let ds = futures_util::stream::unfold(Some((Some(l), VecDeque::new(), "stop")), move |trang_thai| {
                let (id, tt) = (id.clone(), Arc::clone(&tt));
                async move {
                    let (luot, mut dem, mut ket) = trang_thai?;
                    let dau = luot.is_some();
                    if let Some(mut l) = luot {
                        (dem, ket) = match l.ke().await {
                            Ok(x) => x,
                            Err(e) => {
                                tracing::warn!(module = ID, loi = ?e, "stream chat dừng sớm");
                                let loi = Self::loi_sau_gui(&tt, &l, CHAT, e);
                                let v = json!({"error": {"message": loi.thong_diep, "type": loi.loai, "code": loi.code}});
                                return Some((format!("data: {v}\n\n"), None));
                            }
                        };
                    }
                    if let Some(chu) = dem.pop_front() {
                        let delta = if dau { json!({"role": "assistant", "content": chu}) } else { json!({"content": chu}) };
                        Some((khuc(&id, luc, &delta, None), Some((None, dem, ket))))
                    } else {
                        let cuoi = khuc(&id, luc, &json!({}), Some(ket));
                        Some((format!("{cuoi}data: [DONE]\n\n"), None))
                    }
                }
            });
            Ok(KetQuaLuong::Luong(Box::pin(futures_util::StreamExt::map(ds, |s: String| Ok(s.into())))))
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
