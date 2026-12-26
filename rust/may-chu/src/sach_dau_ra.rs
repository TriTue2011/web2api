//! Làm sạch câu trả lời chat của MỌI nguồn (dựng sẵn và từ xa) trước khi tới khách, cả khi stream. Khuôn: `rieng_tu::che::DienLuong`.
//!
//! Chỉ sửa thứ nhận ra được bằng CẤU TRÚC; không chắc thì giữ nguyên chữ:
//! - Bỏ khối `<think>…</think>` và `<tool_call>…</tool_call>` ở đầu câu, ngoài mã. Không gửi phần suy nghĩ cho khách.
//! - Token đặc biệt (`<|…|>`, `</s>`) chỉ bỏ ở CUỐI câu trả lời, khi dính liền chữ hoặc đứng riêng dòng.
//! - Chỉ xét thẻ người dùng viết trong câu hỏi hiện tại, không xét lịch sử và kết quả công cụ.
//! - Không sửa JSON theo `response_format` hay lời gọi công cụ đã tách.
//!
//! Câu trả lời lặp vòng và thẻ `</think>` mồ côi KHÔNG xử lý ở đây: với khách `/v1` không phân biệt được với chữ thật (bài hát, bảng, câu
//! hỏi về mã). Cổng AI của module trong nhà (`module_rust::cong_ai`) gọi [`lap_vong`] và [`bo_the_mo_coi`] riêng.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use futures_util::StreamExt;
use regex::Regex;
use serde_json::{Map, Value, json};

use crate::nha_cung_cap::{LuongByte, PhanHoiChat};

const MO: &str = "<think>";
const DONG: &str = "</think>";
const MO_GOI: &str = "<tool_call>";
const DONG_GOI: &str = "</tool_call>";
const TOKEN: &str = r"(?:<[|｜][\w.:▁-]{1,64}[|｜]>|</s>)\s*";

/// Các token đặc biệt đứng cuối.
static CUOI: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("(?:{TOKEN})+$")).expect("mẫu cố định"));
/// Phần đuôi còn có thể trở thành token đặc biệt đứng cuối.
static DO_DANG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"(?:{TOKEN})*(?:</?|</s|<[|｜][\w.:▁-]{{0,64}}[|｜]?)?$")).expect("mẫu cố định"));

/// Điều cần biết từ yêu cầu để không sửa nhầm.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct YeuCau {
    noi_ve_the: bool,
    noi_ve_goi: bool,
    noi_ve_token: bool,
}

/// Chỉ tin người dùng cuối, kể cả khi sau đó có kết quả công cụ.
fn chu_nguoi_dung(than: &Value) -> impl Iterator<Item = &str> {
    than["messages"].as_array().into_iter().flatten().rev().find(|m| m["role"] == "user").into_iter().flat_map(|m| {
        let khoi = m["content"].as_array().into_iter().flatten().filter_map(|p| p["text"].as_str());
        m["content"].as_str().into_iter().chain(khoi)
    })
}

impl YeuCau {
    pub(crate) fn doc(than: &Value) -> Self {
        let mut y = Self::default();
        for c in chu_nguoi_dung(than) {
            y.noi_ve_the |= tim_thuong(c, MO).is_some() || tim_thuong(c, DONG).is_some();
            y.noi_ve_goi |= tim_thuong(c, MO_GOI).is_some() || tim_thuong(c, DONG_GOI).is_some();
            y.noi_ve_token |= ["<|", "<｜", "</s>"].iter().any(|t| c.contains(t));
        }
        y
    }
}

/// Vị trí `the` (ASCII) trong `s`, không phân biệt hoa thường.
fn tim_thuong(s: &str, the: &str) -> Option<usize> {
    s.as_bytes().windows(the.len()).position(|w| w.eq_ignore_ascii_case(the.as_bytes()))
}

#[derive(Clone, Copy, PartialEq)]
enum Het {
    /// Model tự dừng.
    Dung,
    /// Nguồn báo dừng khi chưa viết xong.
    GioiHan,
    /// Đứt luồng, không có lý do kết thúc từ nguồn.
    Cat,
}

fn doc_het(ly_do: &Value) -> Het {
    if matches!(ly_do.as_str(), Some("length" | "content_filter")) { Het::GioiHan } else { Het::Dung }
}

/// Dòng mã thụt đầu dòng, tính cả tab sau dấu cách.
fn thut(dong: &str) -> bool {
    dong.starts_with("    ") || dong.trim_start_matches(' ').starts_with('\t')
}

/// Bỏ dấu trích dẫn để xét hàng rào mã bên trong.
fn bo_trich_dan(mut d: &str) -> (usize, &str) {
    let mut muc = 0;
    while !thut(d) {
        let Some(sau) = d.trim_start_matches(' ').strip_prefix('>') else { break };
        muc += 1;
        d = sau.strip_prefix(' ').unwrap_or(sau);
    }
    (muc, d)
}

fn dong_rao(d: &str, ky: char, dai: usize) -> bool {
    let t = d.trim_start_matches(' ');
    let sau = t.trim_start_matches(ky);
    !thut(d) && t.len() - sau.len() >= dai && sau.trim().is_empty()
}

/// Vị trí ngay sau `truoc` có nằm trong mã Markdown không?
fn trong_ma(truoc: &str) -> bool {
    let mut rao = None;
    let mut dong = "";
    for d in truoc.split('\n') {
        let (muc, d) = bo_trich_dan(d);
        dong = d;
        if let Some((ky, dai, bac)) = rao {
            if muc < bac {
                rao = None;
            } else {
                if muc == bac && dong_rao(d, ky, dai) {
                    rao = None;
                }
                continue;
            }
        }
        if thut(d) {
            continue;
        }
        let t = d.trim_start_matches(' ');
        let Some(c @ ('`' | '~')) = t.chars().next() else { continue };
        let n = t.len() - t.trim_start_matches(c).len();
        if n >= 3 {
            rao = Some((c, n, muc));
        }
    }
    if rao.is_some() || thut(dong) {
        return true;
    }
    let mut dai = 0;
    let mut con = dong;
    while let Some(i) = con.find('`') {
        con = &con[i..];
        let n = con.len() - con.trim_start_matches('`').len();
        if dai == 0 {
            dai = n;
        } else if dai == n {
            dai = 0;
        }
        con = &con[n..];
    }
    dai != 0
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Pha {
    #[default]
    Dau,
    /// Đọc một giá trị JSON trước khi tìm thẻ đóng của lời gọi.
    GiaTri { tu: usize },
    /// Tìm thẻ đóng đầu tiên, không xét dấu mã trong khối.
    Khoi { dong: &'static str, tu: usize, rieng_dong: bool },
    SauKhoi,
    Chu,
}

/// Trạng thái một lựa chọn của câu trả lời.
#[derive(Default)]
struct Lua {
    pha: Pha,
    giu: String,
    da_tra: String,
    da_bo_khoi: bool,
    bo_logprobs: bool,
    xong: bool,
}

impl Lua {
    /// Nhận thêm `s`, trả ngay phần chữ đã phân định được.
    fn nhan(&mut self, yc: YeuCau, s: &str, het: Option<Het>) -> String {
        self.giu.push_str(s);
        loop {
            match self.pha {
                Pha::Dau => {
                    let t = self.giu.trim_start();
                    let bo = self.giu.len() - t.len();
                    let the = [(MO, DONG, yc.noi_ve_the), (MO_GOI, DONG_GOI, yc.noi_ve_goi)];
                    let khop = the.into_iter().find(|(mo, _, giu)| {
                        let n = t.len().min(mo.len());
                        !giu && t.as_bytes()[..n].eq_ignore_ascii_case(&mo.as_bytes()[..n])
                    });
                    let Some((mo, dong, _)) = khop else {
                        self.pha = Pha::Chu;
                        continue;
                    };
                    if trong_ma(&self.giu[..bo]) {
                        self.pha = Pha::Chu;
                    } else if t.len() <= mo.len() {
                        if het.is_none() {
                            return String::new();
                        }
                        self.pha = Pha::Chu;
                    } else {
                        let sau = &t[mo.len()..];
                        if mo == MO_GOI {
                            self.pha = Pha::GiaTri { tu: bo + mo.len() };
                        } else if sau.starts_with([',', ';', ':']) {
                            self.pha = Pha::Chu;
                        } else {
                            self.pha = Pha::Khoi { dong, tu: bo + mo.len(), rieng_dong: sau.starts_with(['\n', '\r']) };
                        }
                    }
                }
                Pha::GiaTri { tu } => {
                    let mut doc = serde_json::Deserializer::from_str(&self.giu[tu..]).into_iter::<Value>();
                    let tu = match doc.next() {
                        Some(Ok(_)) => tu + doc.byte_offset(),
                        Some(Err(e)) if e.is_eof() && het.is_none() => return String::new(),
                        None if het.is_none() => return String::new(),
                        // JSON hỏng: tìm thẻ đóng từ ngay sau thẻ mở.
                        _ => tu,
                    };
                    self.pha = Pha::Khoi { dong: DONG_GOI, tu, rieng_dong: false };
                }
                Pha::Khoi { dong, mut tu, rieng_dong } => {
                    let mut tim = None;
                    while let Some(i) = self.giu[tu..].find('<') {
                        tu += i;
                        let du = &self.giu[tu..];
                        let n = du.len().min(dong.len());
                        if du.as_bytes()[..n].eq_ignore_ascii_case(&dong.as_bytes()[..n]) {
                            if du.len() < dong.len() {
                                break;
                            }
                            tim = Some(tu + dong.len());
                            break;
                        }
                        tu += 1;
                    }
                    let Some(sau) = tim else {
                        if het.is_none() {
                            if !self.giu[tu..].contains('<') {
                                tu = self.giu.len();
                            }
                            self.pha = Pha::Khoi { dong, tu, rieng_dong };
                            return String::new();
                        }
                        if dong == DONG && het == Some(Het::GioiHan) {
                            self.giu.clear();
                            self.bo_logprobs = true;
                            return String::new();
                        }
                        self.pha = Pha::Chu;
                        continue;
                    };
                    let con = &self.giu[sau..];
                    if !rieng_dong && dong == DONG {
                        if con.is_empty() && het.is_none() {
                            self.pha = Pha::Khoi { dong, tu, rieng_dong };
                            return String::new();
                        }
                        let truoc = &self.giu[..tu];
                        let giua = &truoc.trim_start()[MO.len()..];
                        // Hai thẻ đứng như hai từ, hoặc thẻ đóng được trích riêng.
                        let tach_tu = giua.starts_with([' ', '\t'])
                            && giua.ends_with(char::is_whitespace)
                            && con.starts_with([' ', '\t']);
                        let trich = [('"', '"'), ('“', '”'), ('*', '*'), ('«', '»')]
                            .into_iter()
                            .any(|(mo, dong)| truoc.ends_with(mo) && con.starts_with(dong));
                        if tach_tu || trich || con.starts_with(['.', ',', ';', ':', '!', '?', '…', ')', ']', '/']) {
                            self.pha = Pha::Chu;
                            continue;
                        }
                    }
                    self.giu.drain(..sau);
                    self.da_bo_khoi = true;
                    self.bo_logprobs = true;
                    self.pha = Pha::SauKhoi;
                }
                Pha::SauKhoi => {
                    let bo = self.giu.len() - self.giu.trim_start_matches(['\n', '\r']).len();
                    self.giu.drain(..bo);
                    if self.giu.is_empty() {
                        return String::new();
                    }
                    self.pha = Pha::Dau;
                }
                Pha::Chu => {
                    let toi = match het {
                        Some(Het::Dung) if !yc.noi_ve_token => self.bo_token_cuoi(),
                        None if !yc.noi_ve_token => {
                            let i = DO_DANG.find(&self.giu).map_or(self.giu.len(), |m| m.start());
                            // Tính cả dấu `<`: dòng có chữ sau hàng rào không thể đóng khối mã.
                            if i < self.giu.len() && trong_ma(&format!("{}{}", self.da_tra, &self.giu[..=i])) {
                                self.giu.len()
                            } else {
                                i
                            }
                        }
                        _ => self.giu.len(),
                    };
                    self.bo_logprobs |= het.is_some() && toi < self.giu.len();
                    let chu = self.giu[..toi].to_string();
                    self.giu.drain(..if het.is_some() { self.giu.len() } else { toi });
                    self.da_tra.push_str(&chu);
                    return chu;
                }
            }
        }
    }

    /// Độ dài phần giữ lại của `giu` khi câu đã hết.
    fn bo_token_cuoi(&self) -> usize {
        let nguyen = self.giu.len();
        let Some(m) = CUOI.find(&self.giu) else { return nguyen };
        let truoc = format!("{}{}", self.da_tra, &self.giu[..m.start()]);
        let gon = truoc.trim_end();
        // Dấu cách hoặc dấu hai chấm đứng trước: câu đang nêu chính token ấy. Khối mã chưa đóng hay <s> chưa đóng: đó là mã.
        let la_chu = (gon.is_empty() && !self.da_bo_khoi)
            || (!gon.is_empty() && truoc.ends_with([' ', '\t']))
            || gon.ends_with(':')
            || trong_ma(&format!("{truoc}<"))
            || truoc.matches("<s>").count() > truoc.matches("</s>").count();
        if la_chu { nguyen } else { m.start() }
    }
}

/// Làm sạch thân `chat.completion` không stream. Không đổi gì thì trả nguyên byte.
pub(crate) fn phan_hoi(raw: Vec<u8>, yc: YeuCau) -> Vec<u8> {
    let Ok(mut v) = serde_json::from_slice::<Value>(&raw) else { return raw };
    let mut da_sua = false;
    for c in v.get_mut("choices").and_then(Value::as_array_mut).into_iter().flatten() {
        let het = doc_het(&c["finish_reason"]);
        let Some(m) = c.get_mut("message").and_then(Value::as_object_mut) else { continue };
        let mut doi = m.remove("reasoning_content").is_some();
        if let Some(goc) = m.get("content").and_then(Value::as_str) {
            let chu = Lua::default().nhan(yc, goc, Some(het));
            if chu != goc {
                m.insert("content".into(), Value::String(chu));
                doi = true;
            }
        }
        if doi {
            if let Some(p) = c.get_mut("logprobs") {
                *p = Value::Null;
            }
            da_sua = true;
        }
    }
    if da_sua { serde_json::to_vec(&v).unwrap_or(raw) } else { raw }
}

/// Làm sạch câu trả lời đang chảy, từng lựa chọn riêng.
struct LocLuong {
    yc: YeuCau,
    lua: BTreeMap<u64, Lua>,
    /// Khúc gần nhất, làm khuôn cho khúc xả phần đang giữ.
    khuon: Value,
    /// Sự kiện SSE chưa gặp dòng trống.
    do_dang: Vec<u8>,
    sau_cr: bool,
    dau_dong: bool,
}

/// Giữ nguyên dấu xuống dòng của từng dòng SSE.
fn dong_sse(mut b: &[u8]) -> impl Iterator<Item = &[u8]> {
    std::iter::from_fn(move || {
        if b.is_empty() {
            return None;
        }
        let n = b.iter().position(|x| matches!(*x, b'\r' | b'\n')).map_or(b.len(), |i| {
            i + 1 + usize::from(b[i] == b'\r' && b.get(i + 1) == Some(&b'\n'))
        });
        let (dong, du) = b.split_at(n);
        b = du;
        Some(dong)
    })
}

impl LocLuong {
    fn moi(yc: YeuCau) -> Self {
        Self { yc, lua: BTreeMap::new(), khuon: json!({"object": "chat.completion.chunk"}), do_dang: Vec::new(), sau_cr: false, dau_dong: true }
    }

    /// Trả nốt phần đang giữ khi luồng hết mà nguồn không báo `finish_reason`.
    fn xa(&mut self, het: Het) -> String {
        let mut ra = String::new();
        for (i, l) in self.lua.iter_mut().filter(|(_, l)| !l.xong) {
            l.xong = true;
            let chu = l.nhan(self.yc, "", Some(het));
            let mut d = Map::new();
            if !chu.is_empty() {
                d.insert("content".into(), Value::String(chu));
            }
            if !d.is_empty() {
                let mut k = self.khuon.clone();
                k["choices"] = json!([{"index": i, "delta": d, "finish_reason": null}]);
                ra.push_str(&format!("data: {k}\n\n"));
            }
        }
        ra
    }

    /// Sửa một lựa chọn tại chỗ; `true` nếu có đổi.
    fn mot_lua(&mut self, c: &mut Value) -> bool {
        let mut doi = c.get_mut("delta").and_then(Value::as_object_mut).is_some_and(|d| d.remove("reasoning_content").is_some());
        let l = self.lua.entry(c["index"].as_u64().unwrap_or(0)).or_default();
        l.bo_logprobs |= doi;
        let het = (!c["finish_reason"].is_null()).then(|| doc_het(&c["finish_reason"]));
        let goc = c["delta"]["content"].as_str().unwrap_or("");
        if !l.xong && (!goc.is_empty() || het.is_some()) {
            let chu = l.nhan(self.yc, goc, het);
            l.xong = het.is_some();
            if chu != goc {
                if !c["delta"].is_object() {
                    c["delta"] = json!({});
                }
                if let Some(d) = c["delta"].as_object_mut() {
                    d.remove("content");
                    if !chu.is_empty() {
                        d.insert("content".into(), Value::String(chu));
                    }
                }
                doi = true;
            }
        }
        // Không gửi token và byte của chữ đang giữ hoặc đã gỡ.
        if (l.bo_logprobs || !l.giu.is_empty()) && !c["logprobs"].is_null() {
            c["logprobs"] = Value::Null;
            doi = true;
        }
        doi
    }

    /// Theo SSE, các dòng `data:` của cùng sự kiện nối bằng một dấu xuống dòng.
    fn su_kien(&mut self, b: &[u8], ra: &mut Vec<u8>) {
        let mut than = Vec::new();
        for dong in dong_sse(b) {
            if let Some(d) = dong.strip_prefix(b"data:") {
                if !than.is_empty() {
                    than.push(b'\n');
                }
                let d = d.strip_suffix(b"\n").unwrap_or(d);
                let d = d.strip_suffix(b"\r").unwrap_or(d);
                than.extend_from_slice(d.strip_prefix(b" ").unwrap_or(d));
            }
        }
        if than.trim_ascii() == b"[DONE]" {
            ra.extend(self.xa(Het::Dung).into_bytes());
        }
        let Ok(mut v) = serde_json::from_slice::<Value>(&than) else {
            ra.extend_from_slice(b);
            return;
        };
        if v.get("error").is_some_and(|e| !e.is_null()) {
            ra.extend(self.xa(Het::Cat).into_bytes());
        }
        let mut doi = false;
        for c in v.get_mut("choices").and_then(Value::as_array_mut).into_iter().flatten().filter(|c| c.is_object()) {
            doi |= self.mot_lua(c);
        }
        if doi {
            let mut da_ghi = false;
            for dong in dong_sse(b) {
                if !dong.starts_with(b"data:") {
                    ra.extend_from_slice(dong);
                } else if !da_ghi {
                    da_ghi = true;
                    ra.extend(format!("data: {v}").into_bytes());
                    ra.extend_from_slice(&dong[dong.trim_ascii_end().len()..]);
                }
            }
        } else {
            ra.extend_from_slice(b);
        }
        if v.get("choices").is_some_and(Value::is_array) {
            if let Some(o) = v.as_object_mut() {
                o.remove("usage");
            }
            self.khuon = v;
        }
    }

    /// Khúc mạng có thể ngắt giữa dòng, giữa ký tự hoặc giữa hai dấu xuống dòng.
    fn khuc(&mut self, b: &[u8]) -> Vec<u8> {
        let mut ra = Vec::with_capacity(b.len());
        for &x in b {
            let noi_cr = self.sau_cr && x == b'\n';
            self.sau_cr = x == b'\r';
            if noi_cr {
                if self.do_dang.is_empty() {
                    ra.push(x);
                } else {
                    self.do_dang.push(x);
                }
                continue;
            }
            self.do_dang.push(x);
            let xuong = matches!(x, b'\r' | b'\n');
            if xuong && self.dau_dong {
                let su_kien = std::mem::take(&mut self.do_dang);
                self.su_kien(&su_kien, &mut ra);
            }
            self.dau_dong = xuong;
        }
        ra
    }

    fn ket(&mut self) -> Vec<u8> {
        let mut ra = Vec::new();
        let du = std::mem::take(&mut self.do_dang);
        if !du.is_empty() {
            self.su_kien(&du, &mut ra);
        }
        let xa = self.xa(Het::Cat);
        if !xa.is_empty() && !ra.is_empty() && !ra.ends_with(b"\n\n") && !ra.ends_with(b"\n\r\n") {
            if !ra.ends_with(b"\n") {
                ra.push(b'\n');
            }
            ra.push(b'\n');
        }
        ra.extend(xa.into_bytes());
        ra
    }
}

pub(crate) fn luong(luong: LuongByte, yc: YeuCau) -> LuongByte {
    Box::pin(futures_util::stream::unfold(Some((luong, LocLuong::moi(yc), None)), |tt| async move {
        let (mut luong, mut l, loi) = tt?;
        if let Some(e) = loi {
            return Some((Err(e), None));
        }
        loop {
            match luong.next().await {
                Some(Ok(b)) => {
                    let ra = l.khuc(&b);
                    if !ra.is_empty() {
                        return Some((Ok(ra.into()), Some((luong, l, None))));
                    }
                }
                Some(Err(e)) => {
                    let ra = l.ket();
                    if ra.is_empty() {
                        return Some((Err(e), None));
                    }
                    return Some((Ok(ra.into()), Some((luong, l, Some(e)))));
                }
                None => {
                    let ra = l.ket();
                    return (!ra.is_empty()).then(|| (Ok(ra.into()), None));
                }
            }
        }
    }))
}

/// Phản hồi đã gom trọn: thân JSON, hoặc SSE nhà cung cấp dựng sẵn trả một lần.
pub(crate) fn gom(ph: PhanHoiChat, yc: YeuCau) -> PhanHoiChat {
    match ph {
        PhanHoiChat::Json(raw) => PhanHoiChat::Json(phan_hoi(raw, yc)),
        PhanHoiChat::Sse(ds) => {
            let mut l = LocLuong::moi(yc);
            let mut ra = vec![l.khuc(&ds.concat()), l.ket()];
            ra.retain(|k| !k.is_empty());
            PhanHoiChat::Sse(ra)
        }
    }
}

/// Khuôn trò chuyện mở sẵn `<think>` trong lời nhắc nên model chỉ viết thẻ đóng: phần sau thẻ mới là câu trả lời. Chỉ khi thẻ đứng riêng
/// dòng, ngoài khối mã, mà lời nhắc không nói tới thẻ.
pub(crate) fn bo_the_mo_coi<'a>(chu: &'a str, tin: &Value) -> &'a str {
    let Some(i) = tim_thuong(chu, DONG) else { return chu };
    let (truoc, sau) = (&chu[..i], &chu[i + DONG.len()..]);
    let rieng_dong = truoc.rsplit('\n').next().is_some_and(|d| d.trim().is_empty()) && sau.starts_with(['\n', '\r']);
    let la_khuon = rieng_dong && tim_thuong(truoc, MO).is_none() && tim_thuong(sau, DONG).is_none() && !trong_ma(truoc);
    let noi_ve_the = YeuCau::doc(&json!({"messages": tin})).noi_ve_the;
    if la_khuon && !noi_ve_the && !sau.trim().is_empty() { sau.trim_start() } else { chu }
}

/// Phần cuối của câu chỉ là một đoạn chép đi chép lại ít nhất 10 lần. Chỉ dùng cho câu mà nguồn báo hết độ dài: model tự dừng được thì
/// chỗ lặp là chủ ý.
pub(crate) fn lap_vong(chu: &str) -> bool {
    [2_400, 12_000].into_iter().filter_map(|n| chu.len().checked_sub(n)).any(|dau| {
        let d = &chu.as_bytes()[dau..];
        // Hàm tiền tố (KMP): độ dài trừ biên dài nhất là chu kỳ ngắn nhất.
        let mut bien = vec![0_usize; d.len()];
        for i in 1..d.len() {
            let mut k = bien[i - 1];
            while k > 0 && d[i] != d[k] {
                k = bien[k - 1];
            }
            bien[i] = k + usize::from(d[i] == d[k]);
        }
        (d.len() - bien[d.len() - 1]) * 10 <= d.len()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hoi(cau: &str) -> Value {
        json!({"messages": [{"role": "system", "content": "Nghĩ trong <think>."}, {"role": "user", "content": cau}]})
    }

    fn mot(cau: &str, tra: &str, het: &str) -> (String, String) {
        let raw = json!({"choices": [{"message": {"role": "assistant", "content": tra}, "finish_reason": het}]}).to_string().into_bytes();
        let v: Value = serde_json::from_slice(&phan_hoi(raw, YeuCau::doc(&hoi(cau)))).expect("json");
        let m = &v["choices"][0]["message"];
        (m["content"].as_str().expect("chữ").to_string(), m["reasoning_content"].as_str().unwrap_or("").to_string())
    }

    fn gop(b: &[u8], truong: &str) -> String {
        let s = String::from_utf8_lossy(b);
        s.lines().filter_map(|d| serde_json::from_str::<Value>(d.strip_prefix("data: ")?).ok()).filter_map(|v| v["choices"][0]["delta"][truong].as_str().map(str::to_string)).collect()
    }

    /// Cắt câu trả lời ở mọi cỡ khúc.
    fn chay(cau: &str, tra: &str, het: &str) -> Vec<(String, String)> {
        let ds: Vec<char> = tra.chars().collect();
        (1..=ds.len().max(1))
            .map(|n| {
                let mut l = LocLuong::moi(YeuCau::doc(&hoi(cau)));
                let mut ra = Vec::new();
                for k in ds.chunks(n) {
                    let v = json!({"id": "x", "choices": [{"index": 0, "delta": {"content": k.iter().collect::<String>()}, "finish_reason": null}]});
                    ra.extend(l.khuc(format!("data: {v}\n\n").as_bytes()));
                }
                let v = json!({"id": "x", "choices": [{"index": 0, "delta": {}, "finish_reason": het}]});
                ra.extend(l.khuc(format!("data: {v}\n\ndata: [DONE]\n\n").as_bytes()));
                assert!(ra.ends_with(b"data: [DONE]\n\n"));
                (gop(&ra, "content"), gop(&ra, "reasoning_content"))
            })
            .collect()
    }

    /// Không stream và stream cắt ở mọi chỗ phải ra đúng một kết quả.
    fn ca(cau: &str, tra: &str, het: &str, mong: (&str, &str)) {
        let mong = (mong.0.to_string(), mong.1.to_string());
        assert_eq!(mot(cau, tra, het), mong, "không stream: {tra:?}");
        for (n, kq) in chay(cau, tra, het).into_iter().enumerate() {
            assert_eq!(kq, mong, "stream, khúc {} ký tự: {tra:?}", n + 1);
        }
    }

    #[test]
    fn tach_khoi_suy_nghi_dau_cau() {
        ca("mấy giờ", "<think>\nNgười dùng hỏi giờ.\n\nĐơn giản.\n</think>\n\nBảy giờ ạ.", "stop", ("Bảy giờ ạ.", ""));
        ca("mấy giờ", "\n<THINK>\na < b\n</Think>\n    thụt đầu dòng", "stop", ("    thụt đầu dòng", ""));
        ca("mấy giờ", "<think>nghĩ</think>Bảy giờ.", "stop", ("Bảy giờ.", ""));
        ca("mấy giờ", "<think>Người dùng nói \"mấy giờ\".\nĐáp gọn.</think>\nBảy giờ.", "stop", ("Bảy giờ.", ""));
        for tra in ["```json\n{\"a\": 1}\n```", "✅ Đã bật đèn", "\"Mưa\" là danh từ", "- một\n- hai", "<b>đậm</b>"] {
            ca("x", &format!("<think>nghĩ</think>{tra}"), "stop", (tra, ""));
        }
        ca("mấy giờ", "<think>\n\n</think>\n\nBảy giờ.", "stop", ("Bảy giờ.", ""));
        ca("mấy giờ", "<think>\nđang nghĩ dở", "length", ("", ""));
        ca("mấy giờ", "<think>đang nghĩ dở", "length", ("", ""));
        ca("mấy giờ", "<think>Hỏi giờ.</think> Bảy giờ.", "stop", (" Bảy giờ.", ""));
        ca("mấy giờ", "<think>Hỏi giờ.</think>**Bảy giờ**", "stop", ("**Bảy giờ**", ""));
        ca("x", "<think>ẩn</think>`ls` là lệnh…", "stop", ("`ls` là lệnh…", ""));
        ca("x", "<think> nội bộ</think>\nĐáp.", "stop", ("Đáp.", ""));
        ca("x", "<think>\n```xml\nnội bộ\n</think>\nĐáp.", "stop", ("Đáp.", ""));
        ca("x", "<think>một dấu ` lẻ</think>\nĐáp.", "stop", ("Đáp.", ""));
        ca("x", "<think>ẩn</think><|im_end|>", "stop", ("", ""));
    }

    #[test]
    fn nhac_mot_the_thi_giu_ca_loai_the() {
        let tra = "<think>\nẩn\n</think>\nThẻ `<think>` mở khối.";
        for cau in ["thẻ `<think>` là gì?", "thẻ `</think>` là gì?", "<THINK>mẫu</THINK>"] {
            ca(cau, tra, "stop", (tra, ""));
        }
        let mau = "<think>nội dung mẫu</think>";
        ca("Thẻ `<think>` dùng thế nào?", mau, "stop", (mau, ""));
        let goi = "<tool_call>{}</tool_call>";
        for cau in [MO_GOI, DONG_GOI] {
            ca(cau, &format!("<think>ẩn</think>{goi}"), "stop", (goi, ""));
        }
        ca(DONG, &format!("<tool_call>{{}}</tool_call>{mau}"), "stop", (mau, ""));
    }

    #[test]
    fn dong_khoi_nghi_o_the_dau_tien() {
        let dap = "```xml\n<think>mẫu</think>\n```\nĐáp.";
        for het in ["stop", "length"] {
            ca("x", &format!("<think>\n```xml\nẩn\n</think>\n{dap}"), het, (dap, ""));
        }
        let mut l = Lua::default();
        let yc = YeuCau::default();
        assert_eq!(l.nhan(yc, "<think>một dấu ` lẻ</thi", None), "");
        assert_eq!(l.nhan(yc, "nk>Đáp.", None), "Đáp.");
        assert_eq!(l.nhan(yc, "", Some(Het::Dung)), "");
    }

    #[test]
    fn doc_mot_gia_tri_truoc_the_dong_goi() {
        for goi in [
            r#"{"mau":"</tool_call>","tham_so":"nội bộ"}"#,
            r#"{"mau":"`"}"#,
            r#"[{"mau":"\"</tool_call>"}]"#,
            r#""</tool_call>""#,
            "không phải JSON",
        ] {
            ca("x", &format!("<tool_call>{goi}</tool_call>\nĐáp."), "stop", ("Đáp.", ""));
        }
        ca("x", "<tool_call>{\"a\":\"dở</tool_call>Đáp.", "stop", ("Đáp.", ""));
    }

    #[test]
    fn chi_bo_khoi_da_dong_ngoai_ma() {
        let dang_do = "<think>\nquên đóng thẻ, câu trả lời nằm luôn đây";
        ca("chào", dang_do, "stop", (dang_do, ""));
        for tra in ["<think>\nchỉ nghĩ\n</think>\n", "<think>chỉ nghĩ</think>", "<tool_call>{\"a\":1}</tool_call>"] {
            ca("chào", tra, "stop", ("", ""));
        }
        for ma in ["```xml\n</think>\n```", "~~~\n</think>\n~~~", "    </think>", "`</think>`"] {
            let tra = format!("<think>\n{ma}\nchưa xong\n</think>\nĐáp.");
            let (_, sau) = tra.split_once(DONG).expect("thẻ đóng đầu tiên");
            ca("x", &tra, "stop", (sau.trim_start_matches('\n'), ""));
        }
        ca("x", "<think>\na\n</think>\n<tool_call>\n{}\n</tool_call>\nĐáp.", "stop", ("Đáp.", ""));
        ca("x", "<tool_call>{}</tool_call>\nĐáp.<|im_end|>", "stop", ("Đáp.", ""));
    }

    #[test]
    fn giai_thich_the_va_ma_giu_nguyen() {
        for tra in [
            "<think> mở khối, `</think>` đóng khối.",
            "<think> mở khối.\n```\n</think>\n```\nĐó là thẻ đóng.",
        ] {
            ca("giải thích thẻ <think>", tra, "stop", (tra, ""));
        }
        for tra in [
            "<think> mở khối, \"</think>\" đóng khối.",
            "<think> mở khối, “</think>” đóng khối.",
            "<think> mở khối, *</think>* đóng khối.",
            "    a<|im_end|>",
            "\ta</s>",
            "    <think>\n    a\n    </think>\n    b",
            "~~~xml\n<tool_call>{}</tool_call>\na<|im_end|>",
        ] {
            ca("model suy luận dùng thẻ gì?", tra, "stop", (tra, ""));
        }
        let tra = "<tool_call>{}</tool_call>";
        ca("chép <tool_call>", tra, "stop", (tra, ""));
        let mut l = LocLuong::moi(YeuCau::default());
        let v = json!({"choices": [{"delta": {"content": "<think> là thẻ mở"}}]});
        let mut ra = l.khuc(format!("data: {v}\n\n").as_bytes());
        assert_eq!(gop(&ra, "content"), "");
        ra.extend(l.khuc(b"data: [DONE]\n\n"));
        assert_eq!(gop(&ra, "content"), "<think> là thẻ mở");
    }

    #[test]
    fn lich_su_va_cong_cu_khong_tat_loc() {
        let yc = YeuCau::doc(&json!({"messages": [
            {"role": "user", "content": "<think> <tool_call> </s>"},
            {"role": "assistant", "content": "x"},
            {"role": "user", "content": [{"type": "text", "text": "chào"}]},
            {"role": "tool", "content": "</think> </tool_call> <|im_end|>"}
        ]}));
        let chu = "<think>\na\n</think>\n<tool_call>{}</tool_call>\nChào.<|im_end|>";
        let raw = json!({"choices": [{"message": {"content": chu}, "finish_reason": "stop"}]}).to_string();
        let v: Value = serde_json::from_slice(&phan_hoi(raw.into_bytes(), yc.clone())).expect("JSON");
        assert_eq!(v["choices"][0]["message"], json!({"content": "Chào."}));
        let v = json!({"choices": [{"delta": {"content": chu}, "finish_reason": "stop"}]});
        let ra = LocLuong::moi(yc).khuc(format!("data: {v}\n\n").as_bytes());
        assert_eq!(gop(&ra, "content"), "Chào.");
        assert_eq!(gop(&ra, "reasoning_content"), "");
    }

    #[test]
    fn chu_that_giu_nguyen() {
        for tra in [
            "Ví dụ:\n```xml\n<think>\nabc\n</think>\n```\nxong",
            "```\n<think>\nabc\n</think>\n```",
            "`<think>` là thẻ suy nghĩ",
            "<think> là thẻ mở, </think> là thẻ đóng. Model viết suy nghĩ ở giữa.",
            "<think>, </think> đi theo cặp",
            "<think> là thẻ mở.\n</think> là thẻ đóng.",
            "<think>…</think>: đoạn suy nghĩ",
            "<thiết bị> đang bật",
            "<",
            "<table><tr><td>1</td></tr></table>",
            "Gạch ngang viết <s>như này</s>",
            "Thẻ đóng gạch ngang là </s>",
            "Token kết thúc là:\n<|im_end|>",
            "Token kết thúc của nó là <|im_end|>",
            "```\n<|im_start|>user\nchào<|im_end|>\n```",
            "a <|> b dùng <|",
            "ở giữa<|im_end|> câu",
            "x < y",
            "| 0 | 0 |\n| 0 | 0 |\n| 0 | 0 |",
            "La la la\nLa la la\nLa la la\n\nLa la la\nLa la la",
            "  thụt đầu\n",
            "",
        ] {
            ca("giải thích giúp", tra, "stop", (tra, ""));
        }
        // Người dùng tự viết thẻ: câu trả lời đang nói về nó.
        ca("chép lại y nguyên: <think>\na\n</think>\nb", "<think>\na\n</think>\nb", "stop", ("<think>\na\n</think>\nb", ""));
        ca("chép lại: chào<|im_end|>", "chào<|im_end|>", "stop", ("chào<|im_end|>", ""));
        // Bị cắt giữa chừng thì phần cuối không phải token kết thúc.
        ca("x", "chào<|im_end|>", "length", ("chào<|im_end|>", ""));
    }

    #[test]
    fn bo_token_dac_biet_o_cuoi() {
        for ma in ["> ```xml\n> x<|im_end|>", "> > ~~~\n> > x</s>"] {
            ca("x", ma, "stop", (ma, ""));
        }
        ca("x", "> ```xml\n> x\n> ```\nĐáp.</s>", "stop", ("> ```xml\n> x\n> ```\nĐáp.", ""));
        ca("chào", "Chào anh.<|im_end|>", "stop", ("Chào anh.", ""));
        ca("chào", "Chào anh.</s>", "stop", ("Chào anh.", ""));
        ca("chào", "Chào anh.<｜end▁of▁sentence｜>", "stop", ("Chào anh.", ""));
        ca("chào", "Chào anh.<|eot_id|><|end_of_text|>\n", "stop", ("Chào anh.", ""));
        ca("chào", "Chào anh.\n<|im_end|>", "stop", ("Chào anh.\n", ""));
        ca("chào", "<think>\nnghĩ\n</think>\nChào anh.<|im_end|>", "stop", ("Chào anh.", ""));
    }

    #[test]
    fn trong_khoi_ma_tra_ngay_ca_dau_mo_the() {
        let yc = YeuCau::default();
        for (mo, dong) in [("```xml\n", "```"), ("~~~\n", "~~~")] {
            let mut l = Lua::default();
            assert_eq!(l.nhan(yc, mo, None), mo);
            for chu in ["a<", "|im_end|>", "\n<", "/s>", "\n```<", "\n"] {
                assert_eq!(l.nhan(yc, chu, None), chu);
            }
            assert_eq!(l.nhan(yc, &dong[..2], None), &dong[..2]);
            assert_eq!(l.nhan(yc, &format!("{}\nĐáp.<", &dong[2..]), None), format!("{}\nĐáp.", &dong[2..]));
            assert_eq!(l.nhan(yc, "|im_end|>", Some(Het::Dung)), "");
        }
    }

    #[test]
    fn bo_logprobs_rieng_lua_chon_bi_go_chu() {
        let yc = YeuCau::default();
        let p = json!({"content": [{"token": "ẩn", "bytes": [1, 2]}]});
        let giu = json!({"content": [{"token": "Đáp."}]});
        for m in [
            json!({"content": "<think>ẩn</think>Đáp."}),
            json!({"content": "<tool_call>{}</tool_call>Đáp."}),
            json!({"content": "Đáp.<|im_end|>"}),
            json!({"content": "Đáp.", "reasoning_content": "ẩn"}),
        ] {
            let raw = json!({"choices": [
                {"index": 0, "message": m, "logprobs": p, "finish_reason": "stop"},
                {"index": 1, "message": {"content": "Đáp."}, "logprobs": giu, "finish_reason": "stop"}
            ]});
            let v: Value = serde_json::from_slice(&phan_hoi(raw.to_string().into_bytes(), yc)).expect("JSON");
            assert_eq!(v["choices"][0]["message"], json!({"content": "Đáp."}));
            assert_eq!(v["choices"][0].get("logprobs"), Some(&Value::Null));
            assert_eq!(v["choices"][1]["logprobs"], giu);

            let mut l = LocLuong::moi(yc);
            let v = json!({"choices": [
                {"index": 0, "delta": m, "logprobs": p, "finish_reason": "stop"},
                {"index": 1, "delta": {"content": "Đáp."}, "logprobs": giu, "finish_reason": "stop"}
            ]});
            let ra = l.khuc(format!("data: {v}\n\n").as_bytes());
            let v: Value = serde_json::from_slice(ra.strip_prefix(b"data: ").expect("dữ liệu")).expect("JSON");
            assert_eq!(v["choices"][0]["delta"], json!({"content": "Đáp."}));
            assert_eq!(v["choices"][0].get("logprobs"), Some(&Value::Null));
            assert_eq!(v["choices"][1]["logprobs"], giu);
        }
        let mut l = LocLuong::moi(yc);
        for chu in ["<thi", "nk>ẩn", "</think>Đáp.", " Tiếp."] {
            let mut c = json!({"index": 0, "delta": {"content": chu}, "logprobs": p});
            l.mot_lua(&mut c);
            assert_eq!(c.get("logprobs"), Some(&Value::Null));
        }
    }

    #[test]
    fn su_kien_khong_doi_giu_nguyen_byte_va_xa_khi_loi() {
        let mut l = LocLuong::moi(YeuCau::default());
        let k = b": keep\r\nevent: x\r\ndata: {\"id\":\"1\",  \"choices\":[{\"delta\":{\"content\":\"ch\\u00e0o\"}}]}\r\n\r\n";
        assert_eq!(l.khuc(k), k);
        // `<` viết dạng \u003c vẫn là đầu của token.
        let giu = l.khuc(b"data: {\"id\":\"1\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\" a\\u003c\"}}]}\n\n");
        assert_eq!(gop(&giu, "content"), " a");
        let ra = String::from_utf8(l.khuc(b"data: {\"error\":{\"message\":\"x\"}}\n\n")).expect("chữ");
        let (truoc, sau) = ra.split_once("\n\n").expect("hai sự kiện");
        assert!(truoc.contains("\"content\":\"<\"") && sau.contains("\"error\""), "chữ đang giữ ra trước lỗi: {ra}");
        assert!(l.xa(Het::Cat).is_empty(), "không trả hai lần");
    }

    #[test]
    fn su_kien_nhieu_dong_cat_o_moi_byte() {
        let s = "event: x\r\ndata: {\"choices\": [\r\ndata: {\"delta\":{\"content\":\"<think>ẩn</think>Chào.<|im_end|>\"},\"finish_reason\":\"stop\"}]}\r\n\r\ndata: [DONE]\r\n\r\n";
        for i in 0..=s.len() {
            let mut l = LocLuong::moi(YeuCau::default());
            let mut ra = l.khuc(&s.as_bytes()[..i]);
            ra.extend(l.khuc(&s.as_bytes()[i..]));
            ra.extend(l.ket());
            assert_eq!(gop(&ra, "content"), "Chào.", "cắt ở {i}");
            assert_eq!(gop(&ra, "reasoning_content"), "");
            assert!(ra.starts_with(b"event: x\r\n"));
            assert!(ra.ends_with(b"data: [DONE]\r\n\r\n"));
        }
    }

    #[test]
    fn su_kien_xuong_dong_bang_cr() {
        let s = "event: x\rdata: {\"choices\": [\rdata: {\"delta\":{\"content\":\"<think>ẩn</think>Đáp.\"},\"finish_reason\":\"stop\"}]}\r\rdata: [DONE]\r\r";
        for i in 0..=s.len() {
            let mut l = LocLuong::moi(YeuCau::default());
            let mut ra = l.khuc(&s.as_bytes()[..i]);
            ra.extend(l.khuc(&s.as_bytes()[i..]));
            assert!(ra.starts_with(b"event: x\r"));
            assert!(ra.ends_with(b"data: [DONE]\r\r"));
            let chu = String::from_utf8(ra).expect("chữ").replace('\r', "\n");
            assert_eq!(gop(chu.as_bytes(), "content"), "Đáp.", "cắt ở {i}");
            assert!(l.ket().is_empty());
        }
    }

    #[tokio::test]
    async fn xa_chu_truoc_loi_nguon() {
        for chu in ["a<", "<thi", "<think> là thẻ mở", "<think>chưa đóng"] {
            let v = json!({"choices": [{"delta": {"content": chu}}]});
            let ds: Vec<Result<axum::body::Bytes, std::io::Error>> = vec![
                Ok(format!("data: {v}\n\n").into()),
                Err(std::io::Error::other("đứt")),
            ];
            let mut l = luong(Box::pin(futures_util::stream::iter(ds)), YeuCau::default());
            let mut ra = Vec::new();
            loop {
                match l.next().await {
                    Some(Ok(b)) => ra.extend_from_slice(&b),
                    Some(Err(_)) => break,
                    None => panic!("mất lỗi nguồn"),
                }
            }
            assert_eq!(gop(&ra, "content"), chu);
            assert!(l.next().await.is_none());
        }
    }

    /// Lời gọi không xả chữ đang giữ, hai lựa chọn chảy xen kẽ không lẫn nhau.
    #[test]
    fn loi_goi_cong_cu_va_nhieu_lua_chon() {
        let mut l = LocLuong::moi(YeuCau::default());
        let khuc = |i: u64, d: Value| format!("data: {}\n\n", json!({"choices": [{"index": i, "delta": d, "finish_reason": null}]}));
        let mut ra = String::new();
        for (i, d) in [(0, json!({"content": "a <"})), (1, json!({"content": "<thi"})), (0, json!({"tool_calls": [{"index": 0}]})), (1, json!({"content": "nk>\nb\n</think>\nc"}))] {
            ra += &String::from_utf8(l.khuc(khuc(i, d).as_bytes())).expect("chữ");
        }
        let ds: Vec<Value> = ra.lines().filter_map(|d| serde_json::from_str(d.strip_prefix("data: ")?).ok()).collect();
        assert_eq!(ds[2]["choices"][0]["delta"], json!({"tool_calls": [{"index": 0}]}));
        assert_eq!(ds[3]["choices"][0]["delta"], json!({"content": "c"}));
        assert_eq!(gop(l.xa(Het::Dung).as_bytes(), "content"), "<");
    }

    #[test]
    fn loi_goi_khong_xa_token_cuoi_dang_do() {
        let mut l = LocLuong::moi(YeuCau::default());
        let khuc = |d: Value| format!("data: {}\n\n", json!({"choices": [{"index": 0, "delta": d}]}));
        let mut ra = l.khuc(khuc(json!({"content": "Đáp.<"})).as_bytes());
        assert_eq!(gop(&ra, "content"), "Đáp.");
        let goi = khuc(json!({"tool_calls": [{"index": 0, "function": {"name": "gia", "arguments": "{}"}}]}));
        let giua = l.khuc(goi.as_bytes());
        assert_eq!(giua, goi.as_bytes());
        ra.extend(giua);
        ra.extend(l.khuc(khuc(json!({"content": "|im_end|>"})).as_bytes()));
        ra.extend(l.khuc(b"data: [DONE]\n\n"));
        assert_eq!(gop(&ra, "content"), "Đáp.");
    }

    #[test]
    fn loi_goi_khong_cat_khoi_nghi() {
        for (dau, sau) in [
            ("", "<think>ẩn</think>\nĐáp."),
            ("<thi", "nk>ẩn</think>\nĐáp."),
            ("<think>ẩn", "</think>\nĐáp."),
            ("<think>ẩn</thi", "nk>\nĐáp."),
        ] {
            let mut l = LocLuong::moi(YeuCau::default());
            let khuc = |d: Value| format!("data: {}\n\n", json!({"choices": [{"index": 0, "delta": d}]}));
            let goi = json!({"tool_calls": [{"index": 0, "function": {"name": "gia", "arguments": "{}"}}]});
            let mut ra = l.khuc(khuc(json!({"content": dau})).as_bytes());
            let giua = khuc(goi);
            let b = l.khuc(giua.as_bytes());
            assert_eq!(b, giua.as_bytes());
            ra.extend(b);
            assert_eq!(gop(&ra, "content"), "");
            ra.extend(l.khuc(khuc(json!({"content": sau})).as_bytes()));
            ra.extend(l.khuc(b"data: [DONE]\n\n"));
            assert_eq!(gop(&ra, "content"), "Đáp.");
        }
    }

    #[test]
    fn khong_sua_json_va_loi_goi_cong_cu() {
        let mut t = hoi("mèo");
        t["response_format"] = json!({"type": "json_object"});
        let yc = YeuCau::doc(&t);
        for giu in [
            "{\"a\": [1, 2,],\n \"b\": \"x,}\\\",]\n\ty\",}",
            "```json\n{\"a\": 1,}\n```",
            "{\"a\": 1",
            "{a: 1}",
            "Dùng {\"a\": 1,} nhé",
            "{\"a\":  1}",
        ] {
            let raw = json!({"choices": [{"message": {"content": giu}, "finish_reason": "stop"}]}).to_string().into_bytes();
            assert_eq!(phan_hoi(raw.clone(), yc), raw);
            let v = json!({"choices": [{"delta": {"content": giu}, "finish_reason": "stop"}]});
            let b = format!("data: {v}\n\n").into_bytes();
            assert_eq!(LocLuong::moi(yc).khuc(&b), b);
        }
        let goi = json!([{"index": 0, "function": {"name": "gia", "arguments": "{\"a\":\"<think>x</think>\"}"}}]);
        let m = json!({"content": "<think>\nẩn\n</think>\n```json\n{\"a\": 1,}\n```", "reasoning_content": "ẩn", "tool_calls": goi});
        let mong = json!({"content": "```json\n{\"a\": 1,}\n```", "tool_calls": goi});
        let raw = json!({"choices": [{"message": m, "finish_reason": "tool_calls"}]}).to_string().into_bytes();
        let v: Value = serde_json::from_slice(&phan_hoi(raw, yc)).expect("JSON");
        assert_eq!(v["choices"][0]["message"], mong);
        let v = json!({"choices": [{"delta": m, "finish_reason": "tool_calls"}]});
        let ra = LocLuong::moi(yc).khuc(format!("data: {v}\n\n").as_bytes());
        let v: Value = serde_json::from_slice(ra.strip_prefix(b"data: ").expect("dữ liệu")).expect("JSON");
        assert_eq!(v["choices"][0]["delta"], mong);
    }

    #[test]
    fn the_mo_coi_chi_bo_khi_dung_khuon() {
        let tin = json!([{"role": "user", "content": "mấy giờ"}]);
        assert_eq!(bo_the_mo_coi("nghĩ đã\n</think>\n\nBảy giờ.", &tin), "Bảy giờ.");
        for giu in ["Bảy giờ.", "Thẻ </think> đóng khối", "```\na\n</think>\nb\n```", "a\n</think>\n"] {
            assert_eq!(bo_the_mo_coi(giu, &tin), giu);
        }
        let dich = json!([{"role": "user", "content": "dịch: a </think> b"}]);
        assert_eq!(bo_the_mo_coi("a\n</think>\nb", &dich), "a\n</think>\nb");
    }

    #[test]
    fn lap_vong_can_doan_dai_chep_y_het() {
        assert!(lap_vong(&format!("Dạ em đây. {}", "Em sẽ kiểm tra lại ạ. ".repeat(200))));
        // Đoạn lặp dài hơn một phần mười cửa sổ nhỏ: cửa sổ lớn mới thấy.
        let doan: String = (0..20).map(|i| format!("Câu số {i} của đoạn này. ")).collect();
        assert!(doan.len() > 240 && lap_vong(&doan.repeat(40)));
        let bai_hat = "Mưa rơi ngoài hiên, em ngồi đợi anh.\nLa la la la la.\n".repeat(8);
        assert!(!lap_vong(&bai_hat));
        let bang: String = (0..400).map(|i| format!("| {i} | 0 | 0 |\n")).collect();
        assert!(!lap_vong(&bang));
    }
}
