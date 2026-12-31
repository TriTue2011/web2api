//! `POST /v1/search`: hỏi một câu, nhận câu trả lời đã tra web kèm danh sách nguồn.
//!
//! Vào `{"prompt", "model"?}`, ra `{"answer", "sources": [{"title", "url"}], "model"}`. Không nêu `model` thì w2a lần lượt thử các
//! nhà cung cấp tra được web. Nguồn chỉ lấy từ thứ nhà cung cấp dẫn trong lượt đó; không có thì danh sách rỗng, không tự thêm.

use std::collections::HashSet;
use std::sync::LazyLock;

use axum::extract::{Request, State};
use axum::response::{IntoResponse, Json, Response};
use serde_json::{Value, json};

use crate::AppState;
use crate::hoi_ai::NguoiHoi;
use crate::loi::LoiApi;
use crate::tuyen::{YeuCauJson, doc_yeu_cau_json};

const DUONG: &str = "/v1/search";
const TRAN_HOI: usize = 20_000;
/// Ký tự của một đoạn trích.
const TRAN_TRICH: usize = 400;

pub(crate) struct KetQuaTim {
    pub model: String,
    pub chu: String,
    /// `{"title", "url"}`, đúng dạng trả ở `/v1/search`.
    pub nguon: Vec<Value>,
    /// Theo thứ tự các nguồn đầu được yêu cầu, không phải nguyên văn trang.
    pub trich: Vec<String>,
}

pub async fn v1_search(State(state): State<AppState>, req: Request) -> Response {
    chay(&state, req).await.map_or_else(LoiApi::into_response, |v| Json(v).into_response())
}

fn sai(tin: &str, code: &'static str) -> LoiApi {
    LoiApi::new(400, tin.to_string(), Some("invalid_request_error"), Some(code))
}

async fn chay(state: &AppState, req: Request) -> Result<Value, LoiApi> {
    let YeuCauJson { danh_tinh, giu: _giu, snap, than, .. } = doc_yeu_cau_json(state, req, DUONG, &["chat"]).await?;
    let hoi = than["prompt"].as_str().map(str::trim).filter(|p| !p.is_empty()).ok_or_else(|| sai("Thiếu «prompt».", "missing_prompt"))?;
    if hoi.chars().count() > TRAN_HOI {
        return Err(sai("«prompt» quá dài.", "prompt_too_long"));
    }
    let neu = than["model"].as_str().filter(|m| !matches!(*m, "" | "auto"));
    let kq = tim(&NguoiHoi { state: state.clone(), danh_tinh, snap, duong: DUONG }, neu, hoi, 0).await?;
    Ok(json!({"object": "search.result", "model": kq.model, "answer": kq.chu, "sources": kq.nguon}))
}

/// Hỏi các nhà cung cấp tra được web, hoặc đúng model `neu`. Dùng chung cho `/v1/search` và công cụ tìm web của trợ lý.
pub(crate) async fn tim(nguoi: &NguoiHoi, neu: Option<&str>, hoi: &str, so_trich: usize) -> Result<KetQuaTim, LoiApi> {
    let gui = json!({"web_search_options": {}, "messages": [
        {"role": "system", "content": "Search the web before answering. Answer in the language of the question. Cite every source you used as a Markdown link with its full URL. If the web gives no answer, say so; never invent a source."},
        {"role": "user", "content": hoi}]});
    let nhan = |tin: &Value| {
        let c = tin["content"].as_str().filter(|c| !c.trim().is_empty())?;
        let nguon = nguon(c, &tin["annotations"]);
        let trich = nguon.iter().take(so_trich).map(|n| trich(c, &tin["annotations"], n["url"].as_str().unwrap_or(""))).collect::<Vec<_>>();
        Some((c.trim().to_string(), nguon, trich))
    };
    let (model, (chu, nguon, trich)) = nguoi.chat(neu, "tra web", |n| n.tim_web(), gui, nhan).await?;
    Ok(KetQuaTim { model, chu, nguon, trich })
}

/// Dòng của câu trả lời dẫn tới `url` (theo vị trí trong `annotations`, không có thì chỗ ghi địa chỉ), liên kết Markdown chỉ giữ chữ.
fn trich(chu: &str, chu_thich: &Value, url: &str) -> String {
    static LIEN_KET: LazyLock<Option<regex::Regex>> =
        LazyLock::new(|| regex::Regex::new(r"\[([^\]]*)\]\((?:[^()\s]|\([^()\s]*\))*\)").ok());
    let c = chu_thich.as_array().into_iter().flatten().map(|c| &c["url_citation"]).find(|c| c["url"] == url);
    let dau_trich = c.and_then(|c| c["start_index"].as_u64()).and_then(|i| chu.char_indices().nth(usize::try_from(i).ok()?));
    let Some(vt) = dau_trich.map(|x| x.0).or_else(|| duong_dan(chu).find(|(_, u)| *u == url).map(|(i, _)| i)) else {
        return String::new();
    };
    let dau = chu[..vt].rfind('\n').map_or(0, |i| i + 1);
    let het = chu[vt..].find('\n').map_or(chu.len(), |i| vt + i);
    let dong = &chu[dau..het];
    let Some(mau) = LIEN_KET.as_ref() else { return String::new() };
    // Giữ vị trí dẫn nguồn sau khi bỏ địa chỉ Markdown.
    let mut moc = vt - dau;
    let mut bo = 0;
    for cap in mau.captures_iter(dong) {
        let (Some(link), Some(ten)) = (cap.get(0), cap.get(1)) else { continue };
        if link.start() > vt - dau {
            break;
        }
        if link.end() > vt - dau {
            moc = link.start();
            break;
        }
        bo += link.len() - ten.len();
    }
    let sach = mau.replace_all(dong, "$1");
    let moc = moc.saturating_sub(bo);
    // Để ý ngay trước liên kết vẫn còn trong phần ngắn mà trợ lý nhận.
    let tu = sach[..moc].char_indices().rev().nth(159).map_or(0, |(i, _)| i);
    sach[tu..].trim().chars().take(TRAN_TRICH).collect()
}

/// Bỏ tiền tố khối ở đầu dòng (trích dẫn, mục danh sách lồng nhau) để nhìn phần nội dung của dòng,
/// kèm cấp trích dẫn đã bỏ để dòng đóng hàng rào loại đúng tiền tố của khối chứa.
fn bo_tien_to_khoi(dong: &str) -> (&str, usize) {
    let mut con = dong.trim_start_matches(' ');
    let mut cap_trich = 0;
    loop {
        if let Some(r) = con.strip_prefix('>') {
            cap_trich += 1;
            con = r.trim_start_matches(' ');
            continue;
        }
        let b = con.as_bytes();
        let dau_hieu = if b.len() > 1 && matches!(b[0], b'-' | b'+' | b'*') && b[1] == b' ' {
            Some(1)
        } else {
            let so = b.iter().take_while(|x| x.is_ascii_digit()).count();
            (so > 0 && b.len() > so + 1 && matches!(b[so], b'.' | b')') && b[so + 1] == b' ').then_some(so + 1)
        };
        match dau_hieu {
            Some(n) => con = con[n..].trim_start_matches(' '),
            None => return (con, cap_trich),
        }
    }
}

/// Độ thụt nội dung của mục danh sách mở ở dòng này (vị trí chữ đầu tiên sau dấu mục), không có thì 0.
fn thut_muc_danh_sach(dong: &str) -> usize {
    let mut dau = dong.trim_start_matches(' ');
    while let Some(r) = dau.strip_prefix('>') {
        dau = r.trim_start_matches(' ');
    }
    let b = dau.as_bytes();
    let co_dau_muc = (b.len() > 1 && matches!(b[0], b'-' | b'+' | b'*') && b[1] == b' ')
        || {
            let so = b.iter().take_while(|x| x.is_ascii_digit()).count();
            so > 0 && b.len() > so + 1 && matches!(b[so], b'.' | b')') && b[so + 1] == b' '
        };
    if co_dau_muc {
        dong.len() - bo_tien_to_khoi(dong).0.len()
    } else {
        0
    }
}

/// Dấu huyền tại `i` có bị escape bằng số lẻ gạch chéo ngược ngay trước không.
fn bi_escape(b: &[u8], i: usize) -> bool {
    b[..i].iter().rev().take_while(|x| **x == b'\\').count() % 2 == 1
}

/// Các vùng mã trong câu trả lời (khối mã có hàng rào, mã nội dòng): địa chỉ trong đó là ví dụ, không phải nguồn dẫn.
fn vung_ma(chu: &str) -> Vec<(usize, usize)> {
    let b = chu.as_bytes();
    let mut ra = Vec::new();
    // Khối hàng rào trước: mở ở đầu dòng hoặc ngay sau tiền tố danh sách/trích dẫn; đóng phải đúng loại,
    // đủ dài và không có chữ phía sau. Khi mở lưu ngữ cảnh khối chứa (cấp trích dẫn, độ thụt nội dung
    // mục danh sách) để dòng đóng loại đúng tiền tố đó và xét độ thụt tương đối với khối chứa.
    let mut rao: Option<(u8, usize, usize, usize, usize)> = None;
    let mut thut_muc = 0_usize;
    let mut dau_dong = 0;
    loop {
        let het_dong = chu[dau_dong..].find('\n').map_or(chu.len(), |j| dau_dong + j);
        let dong = &chu[dau_dong..het_dong];
        match rao {
            Some((c0, n0, tu, cap_trich, thut_muc_mo)) => {
                // Loại tiền tố trích dẫn của khối chứa nếu dòng đóng mang theo; không gọi lại
                // bo_tien_to_khoi vô điều kiện kẻo dấu mục trong nội dung mã bị coi là tiền tố.
                let mut con = dong;
                let mut cap_da_bo = 0;
                for _ in 0..cap_trich {
                    match con.trim_start_matches(' ').strip_prefix('>') {
                        Some(r) => {
                            con = r;
                            cap_da_bo += 1;
                        }
                        None => break,
                    }
                }
                let thut = con.len() - con.trim_start_matches(' ').len();
                let con = con.trim_start_matches(' ');
                let n = con.bytes().take_while(|x| *x == c0).count();
                if thut <= thut_muc_mo + 3 && n >= n0 && con[n..].trim().is_empty() {
                    ra.push((tu, het_dong));
                    rao = None;
                } else if cap_da_bo < cap_trich {
                    // Hết trích dẫn mà chưa có hàng rào đóng: vùng mã đóng ngay trước dòng này, rồi
                    // xét lại dòng này như dòng thường kẻo nguồn ở đoạn văn ngoài bị nuốt mất.
                    // (Dòng hàng rào đóng viết ngoài trích dẫn đã được nhánh trên nhận như cũ.)
                    ra.push((tu, dau_dong));
                    rao = None;
                    continue;
                }
            }
            None => {
                let (con, cap_trich) = bo_tien_to_khoi(dong);
                // Dòng thường thụt quá ba khoảng trắng là mã thụt lề, không mở hàng rào; dòng có tiền tố
                // danh sách/trích dẫn, hoặc thụt tiếp diễn trong mục danh sách đang mở, thì độ thụt
                // tính tương đối với khối chứa.
                let thut = dong.len() - dong.trim_start_matches(' ').len();
                let trong_muc = thut_muc > 0 && thut >= thut_muc && thut - thut_muc <= 3;
                if thut > 3 && dong.trim_start_matches(' ') == con && !trong_muc {
                    // không mở hàng rào ở dòng này
                } else {
                    for c in [b'`', b'~'] {
                        let n = con.bytes().take_while(|x| *x == c).count();
                        // Hàng rào ``` mà phần sau còn dấu huyền là mã nội dòng trên cùng một dòng, không phải khối.
                        if n >= 3 && !(c == b'`' && con[n..].contains('`')) {
                            let muc_mo = thut_muc_danh_sach(dong);
                            rao = Some((c, n, dau_dong, cap_trich, if muc_mo > 0 { muc_mo } else if trong_muc { thut_muc } else { 0 }));
                            break;
                        }
                    }
                }
                if rao.is_none() {
                    let muc = thut_muc_danh_sach(dong);
                    if muc > 0 {
                        thut_muc = muc;
                    } else if !dong.trim().is_empty() && thut < thut_muc {
                        thut_muc = 0;
                    }
                }
            }
        }
        if het_dong == chu.len() {
            break;
        }
        dau_dong = het_dong + 1;
    }
    if let Some((_, _, tu, _, _)) = rao {
        ra.push((tu, chu.len()));
    }
    let so_rao = ra.len();
    // Mã nội dòng ngoài khối hàng rào: mở bằng n dấu huyền, đóng bằng đúng n dấu.
    let mut i = 0;
    while i < chu.len() {
        if let Some(het) = ra.iter().filter(|&&(tu, het)| i >= tu && i < het).map(|&(_, het)| het).max() {
            i = het;
            continue;
        }
        if b[i] != b'`' || bi_escape(b, i) {
            i += 1;
            continue;
        }
        let n = b[i..].iter().take_while(|x| **x == b'`').count();
        let (mut j, mut dong) = (i + n, None);
        while j < chu.len() {
            // Không tìm dấu đóng xuyên qua khối hàng rào.
            if ra[..so_rao].iter().any(|&(tu, het)| j >= tu && j < het) {
                break;
            }
            // Mã nội dòng không ghép qua dòng trắng (ranh giới đoạn văn, kể cả dòng chỉ có dấu
            // trích dẫn): dấu huyền lẻ ở hai đoạn không được giấu liên kết nguồn ở giữa.
            if b[j] == b'\n' {
                let mut k = j + 1;
                while k < chu.len() && matches!(b[k], b' ' | b'\t' | b'\r' | b'>') {
                    k += 1;
                }
                if k >= chu.len() || b[k] == b'\n' {
                    break;
                }
            }
            // Markdown không xử lý escape bên trong mã nội dòng: dấu đóng sau gạch chéo ngược
            // (như cuối đường dẫn Windows) vẫn đóng, chỉ dấu mở mới xét escape.
            if b[j] == b'`' {
                let m = b[j..].iter().take_while(|x| **x == b'`').count();
                if m == n {
                    dong = Some(j + m);
                    break;
                }
                j += m;
            } else {
                j += 1;
            }
        }
        match dong {
            Some(het) => {
                ra.push((i, het));
                i = het;
            }
            None => i += n,
        }
    }
    ra
}

/// Vị trí và địa chỉ đầy đủ, dùng chung khi lấy nguồn và tìm đoạn trích.
fn duong_dan(chu: &str) -> impl Iterator<Item = (usize, &str)> {
    let ma = vung_ma(chu);
    let mut da_doc = 0;
    chu.match_indices("http").filter_map(move |(i, _)| {
        if i < da_doc
            || ma.iter().any(|&(tu, het)| i >= tu && i < het)
            || !(chu[i..].starts_with("https://") || chu[i..].starts_with("http://"))
        {
            return None;
        }
        let url = &chu[i..];
        // Dấu ngoặc chỉ thuộc địa chỉ khi nó được mở ngay trong địa chỉ.
        let mut mo = 0_i32;
        let het = url.char_indices().find(|&(j, c)| {
            if c.is_whitespace() || matches!(c, '<' | '>' | '"' | ']' | '[' | '`') {
                return true;
            }
            if c == ',' && (url[j + 1..].starts_with("https://") || url[j + 1..].starts_with("http://")) {
                return true;
            }
            mo += i32::from(c == '(') - i32::from(c == ')');
            mo < 0
        });
        let url = het.map_or(url, |(j, _)| &url[..j]);
        da_doc = i + url.len();
        // Đích liên kết Markdown đã rõ ranh giới ở dấu ngoặc đóng: giữ nguyên, dấu !/? cuối có thể thuộc tên trang.
        // Chỉ địa chỉ viết trần trong văn xuôi mới bỏ dấu câu dính ở cuối.
        let url = if chu[..i].ends_with("](") {
            url
        } else {
            url.trim_end_matches(['.', ',', ';', ':', '!', '?', '*', '_'])
        };
        Some((i, url))
    })
}

/// Nguồn từ `annotations`, rồi các đường dẫn nằm trong câu trả lời; mỗi địa chỉ một lần.
fn nguon(chu: &str, chu_thich: &Value) -> Vec<Value> {
    let mut ra: Vec<Value> = Vec::new();
    let mut da = HashSet::new();
    let mut them = |url: &str, ten: &str| {
        if reqwest::Url::parse(url).is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some_and(|h| h.contains('.'))) && da.insert(url.to_string()) {
            ra.push(json!({"title": ten.trim(), "url": url}));
        }
    };
    for c in chu_thich.as_array().into_iter().flatten() {
        let c = &c["url_citation"];
        them(c["url"].as_str().unwrap_or(""), c["title"].as_str().unwrap_or(""));
    }
    for (i, url) in duong_dan(chu) {
        // Nhãn có thể chứa ngoặc lồng như «Báo [PDF]»: lấy dấu «[» mở nhãn
        // ngoài cùng mà phần nhãn cân ngoặc và không chứa đích liên kết khác.
        let ten = chu[..i].strip_suffix("](").map_or("", |t| {
            t.char_indices()
                .filter(|(_, c)| *c == '[')
                .map(|(j, _)| &t[j + 1..])
                .find(|ten| {
                    !ten.contains("](")
                        && !ten.contains('\n')
                        && ten.chars().try_fold(0_i32, |sau, c| match c {
                            '[' => Some(sau + 1),
                            ']' if sau > 0 => Some(sau - 1),
                            ']' => None,
                            _ => Some(sau),
                        }) == Some(0)
                })
                .unwrap_or_else(|| t.rsplit_once('[').map_or("", |t| t.1))
        });
        them(url, ten);
    }
    ra
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nguon_tu_chu_thich_va_duong_dan_trong_cau_khong_lap() {
        let ct = json!([{"type": "url_citation", "url_citation": {"url": "https://a.vn/1", "title": "Báo A"}}]);
        let chu = "Theo [Báo A](https://a.vn/1) và [Wiki](https://vi.wikipedia.org/wiki/V_(phim)), xem (https://b.vn/x?y=1). Còn https://c.vn/z, [http hỏng](http://).";
        assert_eq!(
            nguon(chu, &ct),
            [
                json!({"title": "Báo A", "url": "https://a.vn/1"}), json!({"title": "Wiki", "url": "https://vi.wikipedia.org/wiki/V_(phim)"}),
                json!({"title": "", "url": "https://b.vn/x?y=1"}), json!({"title": "", "url": "https://c.vn/z"}),
            ]
        );
    }

    #[test]
    fn nhan_lien_ket_co_ngoac_long_giu_du_ten() {
        let chu = "Theo [Báo [PDF]](https://a.example/x), [ghi] rồi [Tin](https://b.example/y).";
        assert_eq!(nguon(chu, &Value::Null), [
            json!({"title": "Báo [PDF]", "url": "https://a.example/x"}),
            json!({"title": "Tin", "url": "https://b.example/y"}),
        ]);
    }

    #[test]
    fn dau_phay_ngan_hai_nguon_khong_can_khoang_trang() {
        let chu = "Xem https://a.example/x,y,http://b.example/z,https://c.example/?u=https://d.example/x.";
        assert_eq!(nguon(chu, &Value::Null), [
            json!({"title": "", "url": "https://a.example/x,y"}),
            json!({"title": "", "url": "http://b.example/z"}),
            json!({"title": "", "url": "https://c.example/?u=https://d.example/x"}),
        ]);
        assert_eq!(trich(chu, &Value::Null, "http://b.example/z"), chu);
    }

    #[test]
    fn trich_dung_dia_chi_va_y_o_cuoi_dong_dai() {
        let chu = "Bài khác https://a.example/x\nTrang chủ https://a.example";
        assert_eq!(trich(chu, &Value::Null, "https://a.example"), "Trang chủ https://a.example");
        let chu = format!("{} [Nguồn trước](https://b.example/x) Ngoại lệ ở cuối [Nguồn sau](https://a.example/x).", "Chữ đầu. ".repeat(100));
        let doan = trich(&chu, &Value::Null, "https://a.example/x");
        assert!(doan.chars().count() <= TRAN_TRICH, "{doan}");
        assert!(doan.chars().take(240).collect::<String>().contains("Ngoại lệ ở cuối Nguồn sau."), "{doan}");
        assert!(!doan.contains("https://"), "{doan}");
    }

    #[test]
    fn lien_ket_markdown_giu_dau_cuoi_thuoc_ten_trang() {
        let chu = "Xem [Jeopardy!](https://en.wikipedia.org/wiki/Jeopardy!) và [Yahoo](https://en.wikipedia.org/wiki/Yahoo!). Trần https://a.example/x! Hết.";
        assert_eq!(nguon(chu, &Value::Null), [
            json!({"title": "Jeopardy!", "url": "https://en.wikipedia.org/wiki/Jeopardy!"}),
            json!({"title": "Yahoo", "url": "https://en.wikipedia.org/wiki/Yahoo!"}),
            json!({"title": "", "url": "https://a.example/x"}),
        ]);
    }

    #[test]
    fn dia_chi_trong_ma_khong_phai_nguon() {
        let chu = "Theo [Tài liệu](https://a.example/tai-lieu), gọi `curl https://api.example.com/v1/models` như sau:\n```bash\ncurl https://api.example.com/v1/chat\n```\nXem thêm https://b.example/bai.";
        assert_eq!(nguon(chu, &Value::Null), [
            json!({"title": "Tài liệu", "url": "https://a.example/tai-lieu"}),
            json!({"title": "", "url": "https://b.example/bai"}),
        ]);
    }

    #[test]
    fn ba_dau_huyen_noi_dong_khong_phai_hang_rao_chua_dong() {
        let chu = "```curl https://api.example.com/v1/models```\nXem https://b.example/bai.";
        assert_eq!(nguon(chu, &Value::Null), [json!({"title": "", "url": "https://b.example/bai"})]);
    }

    #[test]
    fn hang_rao_trong_danh_sach_va_dau_huyen_escape() {
        // Khối bash trong danh sách: hàng rào đóng thụt hai khoảng trắng, nguồn phía dưới vẫn được giữ.
        let chu = "- Chạy lệnh:\n- ```bash\n  curl https://api.example.com/v1/models\n  ```\nTheo [Nguồn](https://a.example/bai).";
        assert_eq!(nguon(chu, &Value::Null), [json!({"title": "Nguồn", "url": "https://a.example/bai"})]);
        // Dấu huyền escape không mở/đóng mã nội dòng, liên kết giữa chúng vẫn là nguồn.
        let chu = "Dấu \\` rồi [Nguồn](https://a.example/bai) rồi \\` nữa.";
        assert_eq!(nguon(chu, &Value::Null), [json!({"title": "Nguồn", "url": "https://a.example/bai"})]);
        // Hàng rào đóng phải đúng loại: ~~~ không đóng khối ```.
        let chu = "```\nhttps://api.example.com/x\n~~~\nhttps://b.example/y\n```\nXem https://c.example/z.";
        assert_eq!(nguon(chu, &Value::Null), [json!({"title": "", "url": "https://c.example/z"})]);
    }

    #[test]
    fn hang_rao_trich_dan_duong_dan_windows_va_thut_danh_sach() {
        // Khối mã trong trích dẫn: dòng đóng mang tiền tố `>` vẫn đóng khối, nguồn phía sau được giữ.
        let chu = "> ~~~bash\n> curl https://api.example.com/v1/models\n> ~~~\nTheo [Nguồn](https://a.example/bai).";
        assert_eq!(nguon(chu, &Value::Null), [json!({"title": "Nguồn", "url": "https://a.example/bai"})]);
        // Mã nội dòng kết thúc bằng gạch chéo ngược: dấu đóng vẫn đóng, liên kết giữa hai đoạn mã là nguồn.
        let chu = "Đường dẫn `C:\\` theo [Tài liệu](https://a.example/tai-lieu) rồi `mã` nữa.";
        assert_eq!(nguon(chu, &Value::Null), [json!({"title": "Tài liệu", "url": "https://a.example/tai-lieu"})]);
        // Hàng rào thụt bốn khoảng trắng trong mục danh sách (thụt tương đối hai) vẫn là khối mã.
        let chu = "- Chạy lệnh:\n    ~~~bash\n    curl https://api.example.com/v1/models\n    ~~~\nTheo [Nguồn](https://a.example/bai).";
        assert_eq!(nguon(chu, &Value::Null), [json!({"title": "Nguồn", "url": "https://a.example/bai"})]);
    }

    #[test]
    fn dau_huyen_khong_ghep_qua_dong_trang_va_hang_rao_trich_dan_dong_khi_het_trich() {
        // Dấu huyền lẻ ở hai đoạn cách nhau dòng trắng không ghép thành mã nội dòng giấu nguồn.
        let chu = "Đoạn một có dấu ` lẻ và [Nguồn](https://a.example/bai).\n\nĐoạn hai có dấu ` lẻ nữa.";
        assert_eq!(nguon(chu, &Value::Null), [json!({"title": "Nguồn", "url": "https://a.example/bai"})]);
        // Khối mã trong trích dẫn không có hàng rào đóng: hết trích dẫn là hết vùng mã,
        // nguồn ở đoạn văn ngoài (ngay dòng sau, hoặc sau dòng trắng) vẫn được giữ.
        let chu = "> ```bash\n> curl https://api.example.com/v1/models\nTheo [Nguồn](https://a.example/bai).";
        assert_eq!(nguon(chu, &Value::Null), [json!({"title": "Nguồn", "url": "https://a.example/bai"})]);
        let chu = "> ```bash\n> curl https://api.example.com/v1/models\n\nTheo [Nguồn](https://a.example/bai).";
        assert_eq!(nguon(chu, &Value::Null), [json!({"title": "Nguồn", "url": "https://a.example/bai"})]);
        // Hàng rào đóng viết ngoài trích dẫn vẫn đóng khối như cũ, không mở khối mới nuốt nguồn.
        let chu = "> ```bash\n> curl https://api.example.com/v1/models\n```\nTheo [Nguồn](https://a.example/bai).";
        assert_eq!(nguon(chu, &Value::Null), [json!({"title": "Nguồn", "url": "https://a.example/bai"})]);
    }

    #[test]
    fn trich_la_dong_dan_toi_nguon() {
        let chu = "Mở đầu.\n- Giá 80 theo [Báo (A)](https://a.vn/V_(x)).\nKết.";
        assert_eq!(trich(chu, &Value::Null, "https://a.vn/V_(x)"), "- Giá 80 theo Báo (A).");
        let ct = json!([{"url_citation": {"url": "https://b.vn", "start_index": 0, "end_index": 7}}]);
        assert_eq!(trich(chu, &ct, "https://b.vn"), "Mở đầu.");
        assert_eq!(trich(chu, &Value::Null, "https://c.vn"), "");
    }
}
