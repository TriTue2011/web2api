//! Soạn tệp .docx từ Markdown và .xlsx từ bảng chữ; đọc .docx, .pptx, .xlsx thành Markdown.

use std::io::{Cursor, Write};

use roxmltree::Node;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

use super::ooxml::{Goi, O, con, doc_xlsx, doc_xml};
use super::so_tien::So;

const TRAN_CHU: usize = 400_000;
const DONG_TOI_DA: usize = 5000;
const COT_TOI_DA: usize = 100;
const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
pub(crate) const QH: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
pub(crate) const GOI: &str = "http://schemas.openxmlformats.org/package/2006";
pub(crate) const DAU: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>";

/// Chữ đặt được trong XML: thoát ký tự đặc biệt, bỏ ký tự điều khiển mà XML 1.0 cấm.
pub(crate) fn thoat(s: &str) -> String {
    let mut ra = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => ra += "&amp;",
            '<' => ra += "&lt;",
            '>' => ra += "&gt;",
            '"' => ra += "&quot;",
            '\u{FFFE}' | '\u{FFFF}' => {}
            c if c < ' ' && !matches!(c, '\t' | '\n' | '\r') => {}
            c => ra.push(c),
        }
    }
    ra
}

/// `phan`: (đường trong gói, loại nội dung, nội dung). Loại rỗng cho liên kết và ảnh.
pub(crate) fn dong_goi<T: AsRef<str>, B: AsRef<[u8]>>(phan: &[(T, &str, B)], chinh: &str) -> Result<Vec<u8>, String> {
    let loai: String = phan.iter().filter(|p| !p.1.is_empty()).map(|(ten, kieu, _)| format!("<Override PartName=\"/{}\" ContentType=\"application/vnd.openxmlformats-officedocument.{kieu}+xml\"/>", ten.as_ref())).collect();
    let kieu = format!("{DAU}<Types xmlns=\"{GOI}/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
        <Default Extension=\"xml\" ContentType=\"application/xml\"/><Default Extension=\"png\" ContentType=\"image/png\"/>\
        <Default Extension=\"jpeg\" ContentType=\"image/jpeg\"/>{loai}</Types>");
    let goc = format!("{DAU}<Relationships xmlns=\"{GOI}/relationships\"><Relationship Id=\"rId1\" Type=\"{QH}/officeDocument\" Target=\"{chinh}\"/></Relationships>");
    let mut z = ZipWriter::new(Cursor::new(Vec::new()));
    let mut ghi = |ten: &str, nd: &[u8]| {
        z.start_file(ten, SimpleFileOptions::default()).map_err(|_| "Không đóng gói được tệp.")?;
        z.write_all(nd).map_err(|_| "Không đóng gói được tệp.")
    };
    ghi("[Content_Types].xml", kieu.as_bytes())?;
    ghi("_rels/.rels", goc.as_bytes())?;
    for (ten, _, nd) in phan {
        ghi(ten.as_ref(), nd.as_ref())?;
    }
    z.finish().map(Cursor::into_inner).map_err(|_| "Không đóng gói được tệp.".into())
}

/// Chữ trong dòng: `**đậm**`, `*nghiêng*`, `` `mã` ``. Dấu không có cặp thì giữ nguyên.
fn doan_chu(s: &str, dam_san: bool) -> String {
    let mot = |chu: &str, dam: bool, nghieng: bool, ma: bool| {
        if chu.is_empty() {
            return String::new();
        }
        let mut kieu = String::new();
        if ma {
            kieu += "<w:rFonts w:ascii=\"Courier New\" w:hAnsi=\"Courier New\" w:cs=\"Courier New\"/>";
        }
        if dam || dam_san {
            kieu += "<w:b/>";
        }
        if nghieng {
            kieu += "<w:i/>";
        }
        format!("<w:r><w:rPr>{kieu}</w:rPr><w:t xml:space=\"preserve\">{}</w:t></w:r>", thoat(chu))
    };
    let (mut ra, mut thuong, mut i) = (String::new(), 0, 0);
    while let Some(c) = s[i..].chars().next() {
        let dau = if s[i..].starts_with("**") { "**" } else if c == '*' || c == '`' { &s[i..=i] } else { "" };
        let trong = i + dau.len();
        let dong = (!dau.is_empty()).then(|| s[trong..].find(dau)).flatten();
        // Sao đứng cạnh khoảng trắng là dấu nhân, không phải chữ nghiêng.
        match dong.map(|d| &s[trong..trong + d]).filter(|t| !t.is_empty() && (dau == "`" || t.trim().len() == t.len())) {
            Some(t) => {
                ra += &mot(&s[thuong..i], false, false, false);
                ra += &mot(t, dau == "**", dau == "*", dau == "`");
                i = trong + t.len() + dau.len();
                thuong = i;
            }
            None => i += dau.len().max(c.len_utf8()),
        }
    }
    ra + &mot(&s[thuong..], false, false, false)
}

fn doan(kieu: &str, them: &str, chu: &str) -> String {
    format!("<w:p><w:pPr><w:pStyle w:val=\"{kieu}\"/>{them}</w:pPr>{chu}</w:p>")
}

fn o_bang(d: &str) -> Vec<String> {
    let d = d.trim();
    let mut chu = d.strip_prefix('|').unwrap_or(d).chars().peekable();
    let (mut hang, mut o) = (Vec::new(), String::new());
    while let Some(c) = chu.next() {
        match c {
            '\\' => {
                let mut n = 1;
                while chu.next_if_eq(&'\\').is_some() {
                    n += 1;
                }
                // Chỉ dãy gạch ngược đứng trước `|` mới là thoát: từng cặp thành một, lẻ một cái thì thoát `|`.
                let truoc_vach = chu.peek() == Some(&'|');
                o.push_str(&"\\".repeat(if truoc_vach { n / 2 } else { n }));
                if truoc_vach && n % 2 == 1 {
                    chu.next();
                    o.push('|');
                }
            }
            '|' => {
                hang.push(o.trim().to_string());
                o.clear();
                if chu.peek().is_none() {
                    return hang;
                }
            }
            _ => o.push(c),
        }
    }
    hang.push(o.trim().to_string());
    hang
}

fn la_vach(o: &[String]) -> bool {
    o.iter().all(|o| o.contains('-') && o.chars().all(|c| matches!(c, '-' | ':' | ' ')))
}

fn bang_word(hang: &[Vec<String>]) -> String {
    let cot = hang.iter().map(Vec::len).max().unwrap_or(1).max(1);
    let rong = 9000 / cot;
    let mut ra = String::from("<w:tbl><w:tblPr><w:tblW w:w=\"5000\" w:type=\"pct\"/><w:tblBorders>");
    for v in ["top", "left", "bottom", "right", "insideH", "insideV"] {
        ra += &format!("<w:{v} w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"auto\"/>");
    }
    ra += &format!("</w:tblBorders></w:tblPr><w:tblGrid>{}</w:tblGrid>", format!("<w:gridCol w:w=\"{rong}\"/>").repeat(cot));
    for (i, h) in hang.iter().enumerate() {
        ra += "<w:tr>";
        for c in 0..cot {
            let chu = doan_chu(h.get(c).map_or("", String::as_str), i == 0);
            ra += &format!("<w:tc><w:tcPr><w:tcW w:w=\"{rong}\" w:type=\"dxa\"/></w:tcPr>{}</w:tc>", doan("Normal", "", &chu));
        }
        ra += "</w:tr>";
    }
    // Word đòi một đoạn văn sau bảng.
    ra + "</w:tbl>" + &doan("Normal", "", "")
}

/// Markdown thường gặp (tiêu đề, gạch đầu dòng, đánh số, bảng, khối mã, đậm, nghiêng) thành tệp Word khổ A4.
pub(super) fn docx(md: &str) -> Result<Vec<u8>, String> {
    let mut than = String::new();
    let mut bang: Vec<Vec<String>> = Vec::new();
    let mut trong_ma = false;
    for d in md.lines() {
        let t = d.trim();
        if !trong_ma && t.len() > 1 && t.starts_with('|') {
            let o = o_bang(t);
            if !la_vach(&o) {
                bang.push(o);
            }
            continue;
        }
        if !bang.is_empty() {
            than += &bang_word(&std::mem::take(&mut bang));
        }
        if t.starts_with("```") {
            trong_ma = !trong_ma;
            continue;
        }
        if trong_ma {
            than += &doan("Ma", "", &format!("<w:r><w:t xml:space=\"preserve\">{}</w:t></w:r>", thoat(d)));
            continue;
        }
        let bac = t.bytes().take_while(|b| *b == b'#').count();
        let lui = (d.len() - d.trim_start().len()) / 2;
        if (1..=6).contains(&bac) && t[bac..].starts_with(' ') {
            than += &doan(&format!("Heading{}", bac.min(3)), "", &doan_chu(t[bac..].trim(), false));
        } else if let Some(m) = ["- ", "* ", "+ "].iter().find_map(|g| t.strip_prefix(g)) {
            let le = 360 * (lui.min(8) + 1);
            than += &doan("Normal", &format!("<w:ind w:left=\"{le}\" w:hanging=\"240\"/>"), &(doan_chu("• ", false) + &doan_chu(m, false)));
        } else if t.is_empty() || (t.len() > 2 && t.bytes().all(|b| b == b'-')) {
            continue;
        } else {
            than += &doan("Normal", "", &doan_chu(t, false));
        }
    }
    if !bang.is_empty() {
        than += &bang_word(&bang);
    }
    if than.is_empty() {
        return Err("Không có nội dung để soạn.".into());
    }
    let kieu_de: String = [(1, 32), (2, 28), (3, 26)]
        .iter()
        .map(|(b, co)| format!("<w:style w:type=\"paragraph\" w:styleId=\"Heading{b}\"><w:name w:val=\"heading {b}\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/>\
            <w:pPr><w:keepNext/><w:spacing w:before=\"240\" w:after=\"120\"/><w:outlineLvl w:val=\"{}\"/></w:pPr><w:rPr><w:b/><w:sz w:val=\"{co}\"/></w:rPr></w:style>", b - 1))
        .collect();
    let kieu = format!("{DAU}<w:styles xmlns:w=\"{W}\"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii=\"Times New Roman\" w:hAnsi=\"Times New Roman\" w:cs=\"Times New Roman\" w:eastAsia=\"Times New Roman\"/>\
        <w:sz w:val=\"26\"/><w:lang w:val=\"vi-VN\"/></w:rPr></w:rPrDefault></w:docDefaults>\
        <w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/><w:pPr><w:spacing w:after=\"80\"/></w:pPr></w:style>\
        <w:style w:type=\"paragraph\" w:styleId=\"Ma\"><w:name w:val=\"Ma\"/><w:basedOn w:val=\"Normal\"/><w:pPr><w:spacing w:after=\"0\"/></w:pPr><w:rPr><w:rFonts w:ascii=\"Courier New\" w:hAnsi=\"Courier New\" w:cs=\"Courier New\"/><w:sz w:val=\"20\"/></w:rPr></w:style>{kieu_de}</w:styles>");
    let tai_lieu = format!("{DAU}<w:document xmlns:w=\"{W}\"><w:body>{than}<w:sectPr><w:pgSz w:w=\"11906\" w:h=\"16838\"/>\
        <w:pgMar w:top=\"1134\" w:right=\"1134\" w:bottom=\"1134\" w:left=\"1701\" w:header=\"709\" w:footer=\"709\" w:gutter=\"0\"/></w:sectPr></w:body></w:document>");
    let noi = format!("{DAU}<Relationships xmlns=\"{GOI}/relationships\"><Relationship Id=\"rId1\" Type=\"{QH}/styles\" Target=\"styles.xml\"/></Relationships>");
    dong_goi(&[
        ("word/document.xml", "wordprocessingml.document.main", tai_lieu),
        ("word/styles.xml", "wordprocessingml.styles", kieu),
        ("word/_rels/document.xml.rels", "", noi),
    ], "word/document.xml")
}

/// Số ghi được vào ô số mà không làm mất gì: không phải mã có số 0 đứng đầu, số tài khoản dài, hay số đọc được hai cách.
fn so_cua_o(s: &str) -> Result<Option<String>, ()> {
    let than = s.strip_prefix('-').unwrap_or(s);
    if than.is_empty() || !than.starts_with(|c: char| c.is_ascii_digit()) || !than.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | ',')) {
        return Ok(None);
    }
    let nguyen = than.split(['.', ',']).next().unwrap_or("");
    let chu_so = than.bytes().filter(u8::is_ascii_digit).count();
    if chu_so > 15 || (nguyen.len() > 1 && nguyen.starts_with('0')) {
        return Ok(None);
    }
    let dau: Vec<(usize, char)> = than.char_indices().filter(|(_, c)| !c.is_ascii_digit()).collect();
    if let [(i, d)] = dau[..] {
        let le = &than[i + 1..];
        if le.len() == 3 && nguyen != "0" {
            return Err(()); // «1.234»: nghìn hay thập phân, không đoán
        }
        if d == '.' && le.ends_with('0') {
            return Ok(None); // «3.10» có thể là số mục
        }
    }
    // So chỉ giữ tới phần triệu; không để phép làm tròn đổi giá trị ô.
    if let Some(&(i, _)) = dau.last()
        && than[i + 1..].trim_end_matches('0').len() > 6
    {
        return Ok(None);
    }
    Ok(So::nguoi(s).map(So::chu))
}

fn ten_cot(mut i: usize) -> String {
    let mut ra = Vec::new();
    loop {
        ra.insert(0, b'A' + (i % 26) as u8);
        if i < 26 {
            return String::from_utf8_lossy(&ra).into_owned();
        }
        i = i / 26 - 1;
    }
}

/// Bảng chữ thành .xlsx, hàng đầu là tiêu đề. Trả thêm số ô để dạng chữ vì con số đọc được hai cách.
/// Ô chữ không bao giờ thành công thức nên `=…` và `-…` giữ nguyên, không cần chèn dấu nháy.
pub(super) fn xlsx(hang: &[Vec<O>]) -> Result<(Vec<u8>, usize), String> {
    let hang: Vec<&Vec<O>> = hang.iter().filter(|h| !h.iter().all(|o| matches!(o, O::Chu(c) if c.contains('-') && c.chars().all(|c| matches!(c, '-' | ':'))))).collect();
    if hang.is_empty() {
        return Err("Không thấy bảng. Dán bảng Markdown, bảng chép từ Excel, hoặc các cột ngăn bằng dấu chấm phẩy.".into());
    }
    if hang.len() > DONG_TOI_DA || hang.iter().any(|h| h.len() > COT_TOI_DA) {
        return Err(format!("Bảng lớn hơn {DONG_TOI_DA} dòng hoặc {COT_TOI_DA} cột."));
    }
    let (mut mo_ho, mut than, mut rong) = (0, String::new(), vec![8_usize; COT_TOI_DA]);
    for (i, h) in hang.iter().enumerate() {
        than += &format!("<row r=\"{}\">", i + 1);
        for (c, o) in h.iter().enumerate() {
            let (O::Chu(s) | O::So(s)) = o else { continue };
            rong[c] = rong[c].max(s.chars().count().min(60) + 2);
            let (ma, kieu) = (format!("{}{}", ten_cot(c), i + 1), if i == 0 { " s=\"1\"" } else { "" });
            let so = so_cua_o(s).unwrap_or_else(|()| {
                mo_ho += 1;
                None
            });
            than += &match so {
                Some(n) if i > 0 => format!("<c r=\"{ma}\"><v>{n}</v></c>"),
                _ => format!("<c r=\"{ma}\" t=\"inlineStr\"{kieu}><is><t xml:space=\"preserve\">{}</t></is></c>", thoat(&s.replace("\r\n", "\n"))),
            };
        }
        than += "</row>";
    }
    let so_cot = hang.iter().map(|h| h.len()).max().unwrap_or(1);
    let cot: String = (0..so_cot).map(|c| format!("<col min=\"{0}\" max=\"{0}\" width=\"{1}\" customWidth=\"1\"/>", c + 1, rong[c])).collect();
    let ns = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    let trang = format!("{DAU}<worksheet xmlns=\"{ns}\"><sheetViews><sheetView workbookViewId=\"0\"><pane ySplit=\"1\" topLeftCell=\"A2\" activePane=\"bottomLeft\" state=\"frozen\"/></sheetView></sheetViews>\
        <cols>{cot}</cols><sheetData>{than}</sheetData></worksheet>");
    let so = format!("{DAU}<workbook xmlns=\"{ns}\" xmlns:r=\"{QH}\"><sheets><sheet name=\"Sheet1\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>");
    let kieu = format!("{DAU}<styleSheet xmlns=\"{ns}\"><fonts count=\"2\"><font><sz val=\"11\"/><name val=\"Calibri\"/></font><font><b/><sz val=\"11\"/><name val=\"Calibri\"/></font></fonts>\
        <fills count=\"2\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill></fills><borders count=\"1\"><border/></borders>\
        <cellStyleXfs count=\"1\"><xf/></cellStyleXfs><cellXfs count=\"2\"><xf xfId=\"0\"/><xf xfId=\"0\" fontId=\"1\" applyFont=\"1\"/></cellXfs><cellStyles count=\"1\"><cellStyle name=\"Normal\" xfId=\"0\" builtinId=\"0\"/></cellStyles></styleSheet>");
    let noi = format!("{DAU}<Relationships xmlns=\"{GOI}/relationships\"><Relationship Id=\"rId1\" Type=\"{QH}/worksheet\" Target=\"worksheets/sheet1.xml\"/>\
        <Relationship Id=\"rId2\" Type=\"{QH}/styles\" Target=\"styles.xml\"/></Relationships>");
    let tep = dong_goi(&[
        ("xl/workbook.xml", "spreadsheetml.sheet.main", so),
        ("xl/worksheets/sheet1.xml", "spreadsheetml.worksheet", trang),
        ("xl/styles.xml", "spreadsheetml.styles", kieu),
        ("xl/_rels/workbook.xml.rels", "", noi),
    ], "xl/workbook.xml")?;
    Ok((tep, mo_ho))
}

/// Chữ của một đoạn: các đoạn định dạng nối lại, ngắt dòng và tab giữ dạng khoảng trắng.
fn chu_doan(p: Node<'_, '_>) -> String {
    let mot = |n: Node<'_, '_>| match n.tag_name().name() {
        "t" => n.text().unwrap_or("").to_string(),
        "tab" | "br" | "cr" => " ".into(),
        _ => String::new(),
    };
    // Khai báo tab nằm trong pPr không phải chữ; delText là chữ đã xoá, tên thẻ khác nên không lọt vào.
    p.descendants().filter(|n| n.is_element() && !n.ancestors().any(|a| a.tag_name().name() == "pPr")).map(mot).collect::<String>().trim().to_string()
}

/// Thoát `|`, nhân đôi các gạch ngược đứng ngay trước nó.
fn thoat_o(c: &str) -> String {
    let (mut ra, mut n) = (String::new(), 0);
    for k in c.chars() {
        if k == '|' {
            ra += &"\\".repeat(n + 1);
        }
        n = if k == '\\' { n + 1 } else { 0 };
        ra.push(k);
    }
    ra
}

fn hang_md(o: impl Iterator<Item = String>) -> String {
    format!("| {} |\n", o.map(|c| thoat_o(&c).replace('\n', " ")).collect::<Vec<_>>().join(" | "))
}

fn bang_md(hang: &[Vec<String>]) -> String {
    let cot = hang.iter().map(Vec::len).max().unwrap_or(0);
    let mut ra = String::new();
    for (i, h) in hang.iter().enumerate() {
        ra += &hang_md((0..cot).map(|c| h.get(c).cloned().unwrap_or_default()));
        if i == 0 {
            ra += &format!("|{}\n", "---|".repeat(cot));
        }
    }
    ra + "\n"
}

fn doc_docx(goi: &mut Goi<'_>) -> Result<Option<String>, String> {
    let Some(x) = goi.doc("word/document.xml")? else { return Ok(None) };
    let tl = doc_xml(&x)?;
    let than = con(tl.root_element(), "body").next().ok_or("Tệp Word không có nội dung.")?;
    let mut ra = String::new();
    // Bảng và ô nội dung (sdt) có thể lồng nhau: chỉ đi vào sdt, còn bảng con thì gộp thành chữ của ô.
    let mut cho: Vec<Node<'_, '_>> = than.children().rev().collect();
    while let Some(n) = cho.pop() {
        match n.tag_name().name() {
            "sdt" | "sdtContent" => cho.extend(n.children().rev()),
            "tbl" => {
                let o = |c: Node<'_, '_>| c.descendants().filter(|p| p.tag_name().name() == "p").map(chu_doan).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
                let hang: Vec<Vec<String>> = con(n, "tr").map(|h| con(h, "tc").map(o).collect()).collect();
                ra += &bang_md(&hang);
            }
            "p" => {
                let chu = chu_doan(n);
                if chu.is_empty() {
                    continue;
                }
                let tc = con(n, "pPr").next();
                let kieu = tc.and_then(|t| con(t, "pStyle").next()).and_then(|s| s.attribute((W, "val"))).unwrap_or("");
                let bac = kieu.strip_prefix("Heading").and_then(|b| b.parse::<usize>().ok()).filter(|b| (1..=6).contains(b));
                ra += &match bac {
                    Some(b) => format!("{} {chu}\n\n", "#".repeat(b)),
                    None if tc.is_some_and(|t| con(t, "numPr").next().is_some()) => format!("- {chu}\n"),
                    None => format!("{chu}\n\n"),
                };
            }
            _ => {}
        }
    }
    Ok(Some(ra))
}

fn doc_pptx(goi: &mut Goi<'_>, cat: &mut bool) -> Result<Option<String>, String> {
    let mut trang = Vec::new();
    let trinh_chieu = goi.doc("ppt/presentation.xml")?;
    if let Some(x) = &trinh_chieu {
        let tl = doc_xml(x)?;
        let noi = goi.doc("ppt/_rels/presentation.xml.rels")?.ok_or("Thiếu quan hệ của bản trình chiếu.")?;
        let qh = doc_xml(&noi)?;
        let dich: std::collections::BTreeMap<_, _> = con(qh.root_element(), "Relationship")
            .filter(|n| n.attribute("TargetMode") != Some("External"))
            .filter_map(|n| Some((n.attribute("Id")?, n.attribute("Target")?)))
            .collect();
        for n in con(tl.root_element(), "sldIdLst").flat_map(|ds| con(ds, "sldId")) {
            let ma = n.attributes().find(|a| a.name() == "id" && a.namespace().is_some()).ok_or("Thiếu mã quan hệ của trang chiếu.")?;
            let ten = dich.get(ma.value()).ok_or("Thiếu quan hệ của trang chiếu.")?;
            let duong = match ten.strip_prefix('/') {
                Some(t) => t.to_string(),
                None => format!("ppt/{ten}"),
            };
            trang.push(duong);
        }
        if trang.len() > 500 {
            trang.truncate(500);
            *cat = true;
        }
    } else {
        // Gói chỉ có phần trang, không có danh sách trình chiếu.
        trang.extend((1..=500).map(|i| format!("ppt/slides/slide{i}.xml")));
    }
    let mut ra = String::new();
    for (i, ten) in trang.iter().enumerate() {
        let Some(x) = goi.doc(ten)? else {
            if trinh_chieu.is_some() {
                return Err("Thiếu trang trong bản trình chiếu.".into());
            }
            break;
        };
        ra += &format!("## Trang {}\n\n", i + 1);
        for p in doc_xml(&x)?.descendants().filter(|n| n.is_element() && n.tag_name().name() == "p") {
            let chu = chu_doan(p);
            if !chu.is_empty() {
                ra += &format!("{chu}\n\n");
            }
        }
    }
    Ok((!ra.is_empty()).then_some(ra))
}

/// Nội dung tệp Office dạng Markdown, và có bị cắt bớt vì quá dài không.
pub(crate) fn doc(tho: &[u8]) -> Result<(String, bool), String> {
    if tho.starts_with(b"%PDF-") {
        return Err("Chưa đọc được PDF. Hãy chụp trang cần đọc rồi dùng «ocr_anh», hoặc lưu lại thành .docx.".into());
    }
    let mut goi = Goi::mo(tho)?;
    let mut cat = false;
    let md = match doc_docx(&mut goi)? {
        Some(m) => m,
        None => match doc_pptx(&mut goi, &mut cat)? {
            Some(m) => m,
            None => {
                let chu = |o: &O| match o {
                    O::Trong => String::new(),
                    O::So(s) | O::Chu(s) => s.clone(),
                };
                let mot = |s: &super::ooxml::Sheet| format!("## {}\n\n{}", s.ten, bang_md(&s.hang.iter().map(|h| h.iter().map(chu).collect()).collect::<Vec<_>>()));
                doc_xlsx(tho).map_err(|_| "Tệp này không đọc được như .docx, .xlsx hay .pptx.")?.iter().filter(|s| !s.hang.is_empty()).map(mot).collect()
            }
        },
    };
    let md = md.trim();
    if md.is_empty() {
        return Err("Tệp không có chữ nào (có thể chỉ có ảnh).".into());
    }
    match md.char_indices().nth(TRAN_CHU) {
        Some((i, _)) => Ok((md[..i].to_string(), true)),
        None => Ok((md.to_string(), cat)),
    }
}

#[cfg(test)]
mod tests {
    use super::super::hoa_don::hang_tu_chu;
    use super::super::ooxml::tests::dong_goi as goi_thu;
    use super::*;

    #[test]
    fn word_viet_ra_doc_lai_dung() {
        let md = "# Báo cáo & <kết quả>\n\nĐoạn **đậm** và *nghiêng*, 2 * 3 * 4, `a<b`.\n- mục một\n  - mục con\n\n| Tên | Số |\n|---|:--:|\n| Giấy \"A4\" | 5 |\n\n```\nlet x = 1;\n```\nHết\u{0}\u{b}.";
        let tep = docx(md).expect("soạn");
        let (lai, cat) = doc(&tep).expect("đọc");
        assert!(!cat);
        assert_eq!(lai, "# Báo cáo & <kết quả>\n\nĐoạn đậm và nghiêng, 2 * 3 * 4, a<b.\n\n• mục một\n\n• mục con\n\n| Tên | Số |\n|---|---|\n| Giấy \"A4\" | 5 |\n\nlet x = 1;\n\nHết.");
        let mut g = Goi::mo(&tep).expect("mở");
        let x = g.doc("word/document.xml").expect("đọc").expect("có");
        assert!(x.contains("<w:b/></w:rPr><w:t xml:space=\"preserve\">đậm") && x.contains("<w:i/></w:rPr><w:t xml:space=\"preserve\">nghiêng") && x.contains("w:tblBorders"));
        // Kiểu chữ được nhắc tới phải có thật trong styles.xml.
        let k = g.doc("word/styles.xml").expect("đọc").expect("có");
        for s in ["Normal", "Heading1", "Heading3", "Ma"] {
            assert!(k.contains(&format!("w:styleId=\"{s}\"")), "{s}");
        }
        assert!(docx(" \n\n").is_err());
    }

    #[test]
    fn word_giu_o_trong_o_hai_dau_hang() {
        let tep = docx("|Mã|Mục|Giá|\n|---|---|---|\n||Giấy|50000|\n|X|Bút||").expect("soạn");
        assert_eq!(doc(&tep).expect("đọc").0, "| Mã | Mục | Giá |\n|---|---|---|\n|  | Giấy | 50000 |\n| X | Bút |  |");
    }

    #[test]
    fn word_doc_roi_soan_lai_giu_dau_vach_trong_o() {
        let x = "<document><body><tbl><tr><tc><p><t>Mục</t></p></tc><tc><p><t>Giá</t></p></tc></tr>\
            <tr><tc><p><t>A|B</t></p></tc><tc><p><t>5</t></p></tc></tr></tbl></body></document>";
        let md = doc(&goi_thu(&[("word/document.xml", x.as_bytes())])).expect("đọc").0;
        assert_eq!(md, "| Mục | Giá |\n|---|---|\n| A\\|B | 5 |");
        let tep = docx(&md).expect("soạn lại");
        assert_eq!(doc(&tep).expect("đọc lại").0, md);
    }

    #[test]
    fn word_gach_nguoc_truoc_dau_vach_khong_nuot_cot() {
        let tep = docx("|Ổ|Số|\n|---|---|\n|C:\\\\|5|").expect("soạn");
        assert_eq!(doc(&tep).expect("đọc").0, "| Ổ | Số |\n|---|---|\n| C:\\ | 5 |");
        let x = "<document><body><tbl><tr><tc><p><t>C:\\|x</t></p></tc><tc><p><t>5</t></p></tc></tr></tbl></body></document>";
        let md = doc(&goi_thu(&[("word/document.xml", x.as_bytes())])).expect("đọc").0;
        assert_eq!(doc(&docx(&md).expect("soạn lại")).expect("đọc lại").0, md);
    }

    #[test]
    fn excel_giu_dung_gia_tri() {
        let b = "| Mã | Giá |\n|---|---|\n| 0123 | 1.200.000 |\n| -5 | 1.234 |\n| =1+1 | 12,5 |\n| 1234567890123456 | 3.10 |";
        let (tep, mo_ho) = xlsx(&hang_tu_chu(b)).expect("soạn");
        assert_eq!(mo_ho, 1);
        let ds = doc_xlsx(&tep).expect("đọc");
        let (c, s) = (|x: &str| O::Chu(x.into()), |x: &str| O::So(x.into()));
        assert_eq!(ds[0].hang, [
            vec![c("Mã"), c("Giá")], vec![c("0123"), s("1200000")], vec![s("-5"), c("1.234")], vec![c("=1+1"), s("12.5")], vec![c("1234567890123456"), c("3.10")],
        ]);
        assert!(xlsx(&[]).is_err());
        assert_eq!((ten_cot(0), ten_cot(25), ten_cot(26), ten_cot(99)), ("A".into(), "Z".into(), "AA".into(), "CV".into()));
    }

    #[test]
    fn excel_khong_lam_tron_mat_phan_le() {
        let c = |s: &str| O::Chu(s.into());
        let hang = [vec![c("A"), c("B"), c("C")], vec![c("0,0000004"), c("-1,2345678"), c("0,0000010")]];
        let (tep, mo_ho) = xlsx(&hang).expect("soạn");
        assert_eq!(mo_ho, 0);
        let ds = doc_xlsx(&tep).expect("đọc");
        assert_eq!(ds[0].hang[1], [c("0,0000004"), c("-1,2345678"), O::So("0.000001".into())]);
    }

    #[test]
    fn excel_giu_xuong_dong_trong_o_chu() {
        let hang = [vec![O::Chu("Mục".into())], vec![O::Chu("Dòng một\nDòng hai\r\nDòng ba".into())]];
        let (tep, _) = xlsx(&hang).expect("soạn");
        let mut g = Goi::mo(&tep).expect("mở");
        let x = g.doc("xl/worksheets/sheet1.xml").expect("đọc").expect("có");
        assert!(x.contains("Dòng một\nDòng hai\nDòng ba"));
    }

    #[test]
    fn doc_trinh_chieu_va_tep_la() {
        let slide = r#"<p:sld xmlns:p="p" xmlns:a="a"><a:p><a:r><a:t>Xin </a:t></a:r><a:r><a:t>chào</a:t></a:r></a:p></p:sld>"#.as_bytes();
        assert_eq!(doc(&goi_thu(&[("ppt/slides/slide1.xml", slide)])).expect("đọc").0, "## Trang 1\n\nXin chào");
        assert!(doc(b"%PDF-1.7").err().is_some_and(|e| e.contains("PDF")));
        assert!(doc(&goi_thu(&[("a.txt", b"x")])).is_err() && doc(b"x").is_err());
        let w = |x: &str| goi_thu(&[("word/document.xml", x.as_bytes())]);
        assert!(doc(&w("<!DOCTYPE a [<!ENTITY b \"c\">]><document><body><p><r><t>&b;</t></r></p></body></document>")).is_err_and(|e| e.contains("DOCTYPE")));
        assert!(doc(&w("<document><body><p/></body></document>")).is_err_and(|e| e.contains("không có chữ")));
    }

    #[test]
    fn doc_trinh_chieu_qua_500_trang_thi_cat_va_bao() {
        let ds = format!(r#"<presentation xmlns:r="{QH}"><sldIdLst>{}</sldIdLst></presentation>"#, r#"<sldId id="256" r:id="r1"/>"#.repeat(501));
        let noi = format!(r#"<Relationships xmlns="{GOI}/relationships"><Relationship Id="r1" Type="{QH}/slide" Target="slides/slide1.xml"/></Relationships>"#);
        let tep = goi_thu(&[
            ("ppt/presentation.xml", ds.as_bytes()),
            ("ppt/_rels/presentation.xml.rels", noi.as_bytes()),
            ("ppt/slides/slide1.xml", b"<sld><p><t>A</t></p></sld>"),
        ]);
        let (md, cat) = doc(&tep).expect("đọc");
        assert!(cat && md.contains("## Trang 500\n") && !md.contains("## Trang 501"));
    }

    #[test]
    fn doc_trinh_chieu_theo_quan_he_khi_so_trang_bi_khuyet() {
        let ds = format!(r#"<presentation xmlns:r="{QH}"><sldIdLst><sldId id="258" r:id="r3"/><sldId id="256" r:id="r1"/></sldIdLst></presentation>"#);
        let noi = format!(r#"<Relationships xmlns="{GOI}/relationships"><Relationship Id="r1" Type="{QH}/slide" Target="slides/slide1.xml"/><Relationship Id="r3" Type="{QH}/slide" Target="/ppt/slides/slide3.xml"/></Relationships>"#);
        let tep = goi_thu(&[
            ("ppt/presentation.xml", ds.as_bytes()),
            ("ppt/_rels/presentation.xml.rels", noi.as_bytes()),
            ("ppt/slides/slide1.xml", b"<sld><p><t>A</t></p></sld>"),
            ("ppt/slides/slide3.xml", b"<sld><p><t>C</t></p></sld>"),
        ]);
        assert_eq!(doc(&tep).expect("đọc"), ("## Trang 1\n\nC\n\n## Trang 2\n\nA".into(), false));
    }
}
