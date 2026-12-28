//! Soạn tệp .docx từ Markdown và .xlsx từ bảng chữ; đọc .docx, .pptx, .xlsx thành Markdown.

use std::collections::{BTreeSet, HashMap};
use std::io::{Cursor, Write};

use roxmltree::Node;
use serde_json::{Value, json};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

use super::ooxml::{Goi, O, con, doc_xlsx, doc_xlsx_tu_dung, doc_xml};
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
            c if c < ' ' && c != '\t' => {}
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
    let tep = z.finish().map(Cursor::into_inner).map_err(|_| "Không đóng gói được tệp.".to_string())?;
    kiem_goi(&tep, chinh)?;
    Ok(tep)
}

/// Chuẩn hoá đường đích của quan hệ trong gói; `None` khi đích trỏ ra ngoài gói.
pub(super) fn duong_dich(goc: &str, dich: &str) -> Option<String> {
    if dich.is_empty() || dich.starts_with("//") || dich.contains([':', '\\', '?', '#']) {
        return None;
    }
    let mut phan: Vec<&str> = Vec::new();
    let dau = if dich.starts_with('/') { "" } else { goc };
    for p in dau.split('/').chain(dich.split('/')) {
        match p {
            "" | "." => {}
            ".." => {
                phan.pop()?;
            }
            p => phan.push(p),
        }
    }
    Some(phan.join("/"))
}

/// Đối chiếu từng tham chiếu khai báo trong phần chính với quan hệ, đích nội bộ và XML đích, theo thứ tự khai báo.
fn kiem_tham_chieu(goi: &mut Goi, chinh: &str, quan_he: &str, the: &str, loai_quan_he: &str, goc_dich: &str) -> Result<Vec<String>, String> {
    let hong = || "Tệp vừa dựng không qua kiểm tra đóng gói.".to_string();
    let x = goi.doc(chinh)?.ok_or_else(hong)?;
    let tl = doc_xml(&x)?;
    let (ns, danh_sach) = match chinh {
        "xl/workbook.xml" => ("http://schemas.openxmlformats.org/spreadsheetml/2006/main", "sheets"),
        "ppt/presentation.xml" => ("http://schemas.openxmlformats.org/presentationml/2006/main", "sldIdLst"),
        _ => return Err(hong()),
    };
    let mut ids = Vec::new();
    for n in tl.root_element().children().filter(|n| n.has_tag_name((ns, danh_sach))).flat_map(|n| n.children()) {
        if n.has_tag_name((ns, the)) {
            if ids.len() >= super::ooxml::TRAN_MUC {
                return Err(hong());
            }
            ids.push(n.attribute((QH, "id")).filter(|id| !id.is_empty()).ok_or_else(hong)?);
        }
    }
    if ids.is_empty() {
        return Err(hong());
    }
    let noi = goi.doc(quan_he)?.ok_or_else(hong)?;
    let noi = doc_xml(&noi)?;
    let ns_qh = "http://schemas.openxmlformats.org/package/2006/relationships";
    if !noi.root_element().has_tag_name((ns_qh, "Relationships")) {
        return Err(hong());
    }
    let mut theo_id = HashMap::new();
    for r in noi.root_element().children().filter(|n| n.has_tag_name((ns_qh, "Relationship"))) {
        let id = r.attribute("Id").filter(|id| !id.is_empty()).ok_or_else(hong)?;
        if theo_id.insert(id, r).is_some() {
            return Err(hong());
        }
    }
    let goc = chinh.rsplit_once('/').map_or("", |(d, _)| d);
    let kieu = format!("{QH}/{}", loai_quan_he.trim_start_matches('/'));
    let mut ra = Vec::with_capacity(ids.len());
    let mut da_doc = BTreeSet::new();
    for id in ids {
        let r = theo_id.get(id).ok_or_else(hong)?;
        if r.attribute("Type") != Some(kieu.as_str()) || !matches!(r.attribute("TargetMode"), None | Some("Internal")) {
            return Err(hong());
        }
        let duong = duong_dich(goc, r.attribute("Target").ok_or_else(hong)?).ok_or_else(hong)?;
        if !da_doc.insert(duong.clone()) {
            return Err(hong());
        }
        let x = goi.doc(&duong)?.ok_or_else(hong)?;
        if !doc_xml(&x)?.root_element().has_tag_name((ns, goc_dich)) {
            return Err(hong());
        }
        ra.push(duong);
    }
    Ok(ra)
}

/// Mở lại gói vừa dựng: đủ phần bắt buộc, XML đọc được, quan hệ trỏ tới phần có thật, đúng loại và đọc lại được nội dung.
fn kiem_goi(tho: &[u8], chinh: &str) -> Result<(), String> {
    let hong = || "Tệp vừa dựng không qua kiểm tra đóng gói.".to_string();
    let kieu_chinh = match chinh {
        "word/document.xml" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml",
        "xl/workbook.xml" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml",
        "ppt/presentation.xml" => "application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml",
        _ => return Err(hong()),
    };
    let mut goi = Goi::mo_tu_dung(tho).map_err(|_| hong())?;
    let ds = goi.danh_sach();
    let co: BTreeSet<&str> = ds.iter().map(String::as_str).collect();
    if !co.contains("[Content_Types].xml") || !co.contains("_rels/.rels") || !co.contains(chinh) {
        return Err(hong());
    }
    let kieu = goi.doc("[Content_Types].xml")?.ok_or_else(hong)?;
    let kieu = doc_xml(&kieu)?;
    let ns_kieu = "http://schemas.openxmlformats.org/package/2006/content-types";
    if !kieu.root_element().has_tag_name((ns_kieu, "Types")) {
        return Err(hong());
    }
    let ten_chinh = format!("/{chinh}");
    let mut khai_bao = kieu.root_element().children().filter(|n| {
        n.has_tag_name((ns_kieu, "Override")) && n.attribute("PartName") == Some(ten_chinh.as_str())
    });
    if khai_bao.next().and_then(|n| n.attribute("ContentType")) != Some(kieu_chinh) || khai_bao.next().is_some() {
        return Err(hong());
    }
    // Mọi XML và quan hệ trong gói phải đọc được; quan hệ nội bộ phải trỏ tới phần tồn tại.
    let mut co_quan_he_chinh = false;
    for ten in &ds {
        if !(ten.ends_with(".xml") || ten.ends_with(".rels")) {
            continue;
        }
        let x = goi.doc(ten)?.ok_or_else(hong)?;
        let tl = doc_xml(&x)?;
        if ten == chinh {
            let goc_mong = match chinh {
                "word/document.xml" => (W, "document"),
                "xl/workbook.xml" => ("http://schemas.openxmlformats.org/spreadsheetml/2006/main", "workbook"),
                _ => ("http://schemas.openxmlformats.org/presentationml/2006/main", "presentation"),
            };
            if !tl.root_element().has_tag_name(goc_mong) {
                return Err(hong());
            }
            if chinh == "word/document.xml" && !tl.root_element().children().any(|n| n.has_tag_name((W, "body"))) {
                return Err(hong());
            }
        }
        if !ten.ends_with(".rels") {
            continue;
        }
        // Đích tương đối tính từ thư mục chứa phần nguồn, ngay trước /_rels/.
        let goc = ten.rsplit_once("/_rels/").map_or("", |(d, _)| d);
        let ns = "http://schemas.openxmlformats.org/package/2006/relationships";
        if !tl.root_element().has_tag_name((ns, "Relationships")) {
            return Err(hong());
        }
        let mut ids = BTreeSet::new();
        for r in tl.root_element().children().filter(Node::is_element) {
            if !r.has_tag_name((ns, "Relationship")) || !ids.insert(r.attribute("Id").filter(|id| !id.is_empty()).ok_or_else(hong)?) {
                return Err(hong());
            }
            let kieu = r.attribute("Type").ok_or_else(hong)?;
            let la_chinh = ten == "_rels/.rels" && kieu.strip_prefix(QH) == Some("/officeDocument");
            match r.attribute("TargetMode") {
                Some("External") if !la_chinh => continue,
                None | Some("Internal") => {}
                _ => return Err(hong()),
            }
            let dich = r.attribute("Target").ok_or_else(hong)?;
            let duong = duong_dich(goc, dich).ok_or_else(hong)?;
            if !co.contains(duong.as_str()) {
                return Err(hong());
            }
            if la_chinh {
                if co_quan_he_chinh || duong != chinh {
                    return Err(hong());
                }
                co_quan_he_chinh = true;
            }
        }
    }
    if !co_quan_he_chinh {
        return Err(hong());
    }
    match chinh {
        "word/document.xml" => {
            doc_docx(&mut goi)?.ok_or_else(hong)?;
        }
        "xl/workbook.xml" => {
            // Mọi sheet khai báo phải có quan hệ worksheet trỏ đúng XML sheet và đọc lại được đủ số.
            let dich = kiem_tham_chieu(&mut goi, "xl/workbook.xml", "xl/_rels/workbook.xml.rels", "sheet", "/worksheet", "worksheet")?;
            if doc_xlsx_tu_dung(tho).map_err(|_| hong())?.len() != dich.len() {
                return Err(hong());
            }
        }
        _ => {
            // Từng sldId phải có quan hệ slide trỏ đúng XML slide; không có slide rời ngoài khai báo.
            let dich = kiem_tham_chieu(&mut goi, "ppt/presentation.xml", "ppt/_rels/presentation.xml.rels", "sldId", "/slide", "sld")?;
            let duy_nhat: BTreeSet<&str> = dich.iter().map(String::as_str).collect();
            if duy_nhat.len() != dich.len() || dich.len() != dem_slide(&ds) {
                return Err(hong());
            }
            doc_pptx(&mut goi).map_err(|_| hong())?.ok_or_else(hong)?;
        }
    }
    Ok(())
}

fn dem_slide(ds: &[String]) -> usize {
    ds.iter().filter(|t| {
        t.strip_prefix("ppt/slides/slide").and_then(|d| d.strip_suffix(".xml")).is_some_and(|so| !so.is_empty() && so.bytes().all(|b| b.is_ascii_digit()))
    }).count()
}

#[cfg(test)]
mod kiem_goi_them {
    use super::*;

    #[test]
    fn pptx_sld_id_tro_sai_loai_quan_he_bi_tu_choi() {
        let p = "http://schemas.openxmlformats.org/presentationml/2006/main";
        let a = "http://schemas.openxmlformats.org/drawingml/2006/main";
        let trinh = format!("{DAU}<p:presentation xmlns:p=\"{p}\" xmlns:r=\"{QH}\"><p:sldIdLst><p:sldId id=\"256\" r:id=\"rId1\"/></p:sldIdLst></p:presentation>");
        let slide = format!("{DAU}<p:sld xmlns:p=\"{p}\" xmlns:a=\"{a}\"><p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>Trang một</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>");
        let quan_he = format!("{DAU}<Relationships xmlns=\"{GOI}/relationships\"><Relationship Id=\"rId1\" Type=\"{QH}/slideLayout\" Target=\"slides/slide1.xml\"/></Relationships>");
        assert!(dong_goi(
            &[
                ("ppt/presentation.xml", "presentationml.presentation.main", trinh),
                ("ppt/slides/slide1.xml", "presentationml.slide", slide),
                ("ppt/_rels/presentation.xml.rels", "", quan_he),
            ],
            "ppt/presentation.xml",
        )
        .is_err());
    }

    #[test]
    fn thong_tin_pptx_khong_dem_slide_roi() {
        let p = "http://schemas.openxmlformats.org/presentationml/2006/main";
        let a = "http://schemas.openxmlformats.org/drawingml/2006/main";
        let slide = format!("{DAU}<p:sld xmlns:p=\"{p}\" xmlns:a=\"{a}\"><p:cSld><p:spTree/></p:cSld></p:sld>");
        let phan: Vec<(&str, String)> = vec![
            ("[Content_Types].xml", format!("{DAU}<Types xmlns=\"{GOI}/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/ppt/presentation.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml\"/><Override PartName=\"/ppt/slides/slide1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slide+xml\"/><Override PartName=\"/ppt/slides/slide2.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slide+xml\"/></Types>")),
            ("_rels/.rels", format!("{DAU}<Relationships xmlns=\"{GOI}/relationships\"><Relationship Id=\"rId1\" Type=\"{QH}/officeDocument\" Target=\"ppt/presentation.xml\"/></Relationships>")),
            ("ppt/presentation.xml", format!("{DAU}<p:presentation xmlns:p=\"{p}\" xmlns:r=\"{QH}\"><p:sldIdLst><p:sldId id=\"256\" r:id=\"rId1\"/></p:sldIdLst></p:presentation>")),
            ("ppt/_rels/presentation.xml.rels", format!("{DAU}<Relationships xmlns=\"{GOI}/relationships\"><Relationship Id=\"rId1\" Type=\"{QH}/slide\" Target=\"slides/slide1.xml\"/></Relationships>")),
            ("ppt/slides/slide1.xml", slide.clone()),
            ("ppt/slides/slide2.xml", slide),
        ];
        let mut z = ZipWriter::new(Cursor::new(Vec::new()));
        for (ten, nd) in &phan {
            z.start_file(*ten, SimpleFileOptions::default()).expect("mục");
            z.write_all(nd.as_bytes()).expect("ghi");
        }
        let tho = z.finish().expect("đóng").into_inner();
        let v = thong_tin_tep(&tho).expect("thông tin");
        assert_eq!(v["loai"], "pptx");
        assert_eq!(v["so_trang_chieu"], 1);
    }

    #[test]
    fn kiem_goi_phan_biet_xml_hong_va_thieu_phan_chinh() {
        let kieu = format!("{DAU}<Types xmlns=\"{GOI}/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/></Types>");
        let noi = format!("{DAU}<Relationships xmlns=\"{GOI}/relationships\"><Relationship Id=\"rId1\" Type=\"{QH}/officeDocument\" Target=\"word/document.xml\"/></Relationships>");
        let dung = format!("{DAU}<w:document xmlns:w=\"{W}\"><w:body><w:p/></w:body></w:document>");
        let hong = format!("{DAU}<w:document xmlns:w=\"{W}\"><w:body></w:document>");
        let tao = |chinh: Option<&str>, quan_he: &str, loai: &str| {
            let mut phan = vec![("[Content_Types].xml", loai.as_bytes()), ("_rels/.rels", quan_he.as_bytes())];
            if let Some(x) = chinh {
                phan.push(("word/document.xml", x.as_bytes()));
            }
            crate::module_rust::ooxml::tests::dong_goi(&phan)
        };
        let chinh = "word/document.xml";
        assert!(kiem_goi(&tao(Some(&dung), &noi, &kieu), chinh).is_ok());
        assert!(kiem_goi(&tao(Some(&hong), &noi, &kieu), chinh).is_err());
        assert!(kiem_goi(&tao(None, &noi, &kieu), chinh).is_err());
        assert!(kiem_goi(&tao(Some(&dung), &noi.replace("word/document.xml", "word/thieu.xml"), &kieu), chinh).is_err());
        assert!(kiem_goi(&tao(Some(&dung), &noi, &kieu.replace("wordprocessingml.document.main", "spreadsheetml.sheet.main")), chinh).is_err());
        assert!(kiem_goi(&tao(Some(&dung), &noi.replace(QH, "urn:sai"), &kieu), chinh).is_err());
    }

    #[test]
    fn xlsx_thieu_sheet_khai_bao_bi_tu_choi() {
        let ns = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
        let so = format!(
            "{DAU}<workbook xmlns=\"{ns}\" xmlns:r=\"{QH}\"><sheets><sheet name=\"Một\" sheetId=\"1\" r:id=\"rId1\"/><sheet name=\"Hai\" sheetId=\"2\" r:id=\"rId2\"/></sheets></workbook>"
        );
        let noi = format!(
            "{DAU}<Relationships xmlns=\"{GOI}/relationships\"><Relationship Id=\"rId1\" Type=\"{QH}/worksheet\" Target=\"worksheets/sheet1.xml\"/></Relationships>"
        );
        let trang = format!("{DAU}<worksheet xmlns=\"{ns}\"><sheetData/></worksheet>");
        assert!(dong_goi(
            &[
                ("xl/workbook.xml", "spreadsheetml.sheet.main", so.as_str()),
                ("xl/_rels/workbook.xml.rels", "", noi.as_str()),
                ("xl/worksheets/sheet1.xml", "spreadsheetml.worksheet", trang.as_str()),
            ],
            "xl/workbook.xml",
        )
        .is_err());
    }

    #[test]
    fn pptx_tham_chieu_slide_thieu_bi_tu_choi() {
        let p = "http://schemas.openxmlformats.org/presentationml/2006/main";
        let trinh = format!(
            "{DAU}<p:presentation xmlns:p=\"{p}\" xmlns:r=\"{QH}\"><p:sldIdLst><p:sldId id=\"256\" r:id=\"rId3\"/><p:sldId id=\"257\" r:id=\"rId4\"/></p:sldIdLst></p:presentation>"
        );
        let noi = format!(
            "{DAU}<Relationships xmlns=\"{GOI}/relationships\"><Relationship Id=\"rId3\" Type=\"{QH}/slide\" Target=\"slides/slide1.xml\"/></Relationships>"
        );
        let slide = format!("{DAU}<p:sld xmlns:p=\"{p}\"><p:cSld/></p:sld>");
        assert!(dong_goi(
            &[
                ("ppt/presentation.xml", "presentationml.presentation.main", trinh.as_str()),
                ("ppt/_rels/presentation.xml.rels", "", noi.as_str()),
                ("ppt/slides/slide1.xml", "presentationml.slide", slide.as_str()),
            ],
            "ppt/presentation.xml",
        )
        .is_err());
    }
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
    d.trim().trim_start_matches('|').trim_end_matches('|').split('|').map(|o| o.trim().to_string()).collect()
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
                _ => format!("<c r=\"{ma}\" t=\"inlineStr\"{kieu}><is><t xml:space=\"preserve\">{}</t></is></c>", thoat(s)),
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

fn hang_md(o: impl Iterator<Item = String>) -> String {
    format!("| {} |\n", o.map(|c| c.replace('|', "\\|").replace('\n', " ")).collect::<Vec<_>>().join(" | "))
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

fn doc_pptx(goi: &mut Goi<'_>) -> Result<Option<String>, String> {
    // Không lặng lẽ cắt ở slide khuyết hay mốc 500: nội dung thiếu phải báo rõ.
    let ds = goi.danh_sach();
    let so: BTreeSet<usize> = ds.iter().filter_map(|t| {
        t.strip_prefix("ppt/slides/slide").and_then(|d| d.strip_suffix(".xml")).and_then(|n| n.parse().ok())
    }).collect();
    if so.iter().any(|n| *n > 500) || so.iter().max().is_some_and(|m| (1..=*m).any(|i| !so.contains(&i))) {
        return Err("Bài trình chiếu có trang khuyết hoặc hơn 500 trang nên không đọc đầy đủ được.".into());
    }
    let mut ra = String::new();
    for i in 1..=500 {
        let Some(x) = goi.doc(&format!("ppt/slides/slide{i}.xml"))? else { break };
        ra += &format!("## Trang {i}\n\n");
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
    let md = match doc_docx(&mut goi)? {
        Some(m) => m,
        None => match doc_pptx(&mut goi)? {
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
        None => Ok((md.to_string(), false)),
    }
}

/// Nội dung đầy đủ; đã bị cắt ngắn thì từ chối thay vì xử lý như thể đầy đủ.
fn doc_day_du(tho: &[u8]) -> Result<String, String> {
    let (md, cat) = doc(tho)?;
    if cat {
        return Err("Tài liệu quá dài, nội dung đọc được đã bị cắt ngắn nên không xử lý tiếp.".into());
    }
    Ok(md)
}

fn tieu_de_dong(d: &str) -> Option<(usize, &str)> {
    let t = d.trim();
    let bac = t.bytes().take_while(|b| *b == b'#').count();
    if !(1..=6).contains(&bac) {
        return None;
    }
    let chu = t[bac..].strip_prefix(' ')?.trim();
    (!chu.is_empty()).then_some((bac, chu))
}

/// Thay chuỗi nguyên văn trên nội dung đã đọc rồi dựng lại DOCX từ nội dung.
pub(super) fn thay_cum_tu(tho: &[u8], tim: &str, thay: &str) -> Result<(usize, Vec<u8>), String> {
    if tim.is_empty() {
        return Err("Chuỗi cần tìm không được rỗng.".into());
    }
    let md = doc_day_du(tho)?;
    let so = md.matches(tim).count();
    let moi = md.replace(tim, thay);
    if moi.chars().count() > TRAN_CHU {
        return Err("Nội dung sau khi thay vượt trần ký tự.".into());
    }
    if moi.trim().is_empty() {
        return Err("Kết quả thay trống, không dựng được tài liệu.".into());
    }
    Ok((so, docx(&moi)?))
}

/// Đếm trên Markdown đã đọc: ký tự Unicode, từ ngăn bằng khoảng trắng, dòng, đoạn ngăn bằng dòng trống, tiêu đề Markdown.
pub(super) fn thong_ke(tho: &[u8]) -> Result<Value, String> {
    let md = doc_day_du(tho)?;
    Ok(json!({
        "ky_tu": md.chars().count(),
        "tu": md.split_whitespace().count(),
        "dong": md.lines().count(),
        "doan": md.split("\n\n").filter(|d| !d.trim().is_empty()).count(),
        "tieu_de": md.lines().filter(|d| tieu_de_dong(d).is_some()).count(),
        "cach_dem": "Đếm trên nội dung Markdown đã đọc: ký tự Unicode; từ ngăn bằng khoảng trắng; đoạn ngăn bằng dòng trống; tiêu đề là dòng bắt đầu bằng # tới ###### kèm khoảng trắng.",
    }))
}

/// Loại thật theo quan hệ chính của gói, không theo đuôi tên tệp.
fn loai_tu_goi(goi: &mut Goi<'_>) -> Result<&'static str, String> {
    if let Some(x) = goi.doc("_rels/.rels")? {
        let tl = doc_xml(&x)?;
        for r in tl.descendants().filter(|n| n.tag_name().name() == "Relationship") {
            if r.attribute("Type").is_some_and(|t| t.ends_with("/officeDocument")) {
                return match r.attribute("Target").and_then(|d| duong_dich("", d)).as_deref() {
                    Some("word/document.xml") => Ok("docx"),
                    Some("xl/workbook.xml") => Ok("xlsx"),
                    Some("ppt/presentation.xml") => Ok("pptx"),
                    _ => Err("Định dạng tệp Office này chưa hỗ trợ.".into()),
                };
            }
        }
    }
    // Không tin tên mục ZIP khi thiếu quan hệ chính của gói.
    Err("Tệp này không đọc được như .docx, .xlsx hay .pptx.".into())
}

pub(super) fn thong_tin_tep(tho: &[u8]) -> Result<Value, String> {
    let mut goi = Goi::mo(tho)?;
    let loai = loai_tu_goi(&mut goi)?;
    let mut ra = json!({"loai": loai, "dung_luong_byte": tho.len()});
    match loai {
        "docx" => {
            let md = doc_docx(&mut goi)?.ok_or("Tệp Word không có nội dung.")?;
            let cat = md.chars().count() > TRAN_CHU;
            ra["bi_cat"] = json!(cat);
            ra["so_tieu_de"] = if cat { Value::Null } else { json!(md.lines().filter(|d| tieu_de_dong(d).is_some()).count()) };
        }
        "xlsx" => {
            let ds = doc_xlsx(tho)?;
            ra["so_bang"] = json!(ds.len());
            ra["ten_bang"] = json!(ds.iter().map(|s| s.ten.clone()).collect::<Vec<_>>());
            ra["tong_dong"] = json!(ds.iter().map(|s| s.hang.len()).sum::<usize>());
        }
        _ => {
            // Chỉ đếm slide được trình chiếu khai báo, không đếm tệp slide rời.
            let trinh = goi.doc("ppt/presentation.xml")?.ok_or("Tệp trình chiếu thiếu phần chính.")?;
            let trinh = doc_xml(&trinh)?;
            ra["so_trang_chieu"] = json!(trinh.descendants().filter(|n| n.is_element() && n.tag_name().name() == "sldId").count());
        }
    }
    Ok(ra)
}

/// Cắt một mục theo tiêu đề Markdown; tiêu đề trùng phải chỉ rõ lần thứ mấy (từ 1).
pub(super) fn cat_theo_tieu_de(tho: &[u8], tieu_de: &str, lan: Option<usize>) -> Result<Vec<u8>, String> {
    let can = tieu_de.trim().trim_start_matches('#').trim();
    if can.is_empty() {
        return Err("Chưa có tiêu đề cần cắt.".into());
    }
    let md = doc_day_du(tho)?;
    let dong: Vec<&str> = md.lines().collect();
    let muc: Vec<(usize, usize)> = dong.iter().enumerate().filter_map(|(i, d)| tieu_de_dong(d).map(|(bac, chu)| (i, bac, chu))).filter(|(_, _, chu)| *chu == can).map(|(i, bac, _)| (i, bac)).collect();
    if muc.is_empty() {
        return Err("Không tìm thấy tiêu đề đó trong tài liệu.".into());
    }
    let chon = match lan {
        Some(n) if n >= 1 => *muc.get(n - 1).ok_or("Không có tiêu đề trùng ở lần đó.")?,
        Some(_) => return Err("Lần xuất hiện phải tính từ 1.".into()),
        None if muc.len() > 1 => return Err("Tiêu đề này xuất hiện nhiều lần; hãy chỉ rõ lần thứ mấy.".into()),
        None => muc[0],
    };
    let het = dong.iter().enumerate().skip(chon.0 + 1).find(|(_, d)| tieu_de_dong(d).is_some_and(|(bac, _)| bac <= chon.1)).map_or(dong.len(), |(i, _)| i);
    docx(&dong[chon.0..het].join("\n"))
}

/// So sánh theo dòng Markdown; phần giữa quá lớn thì đếm theo số lần xuất hiện và báo rõ đã rút gọn.
pub(super) fn so_sanh_tai_lieu(a: &[u8], b: &[u8]) -> Result<Value, String> {
    let (ma, mb) = (doc_day_du(a)?, doc_day_du(b)?);
    let (da, db): (Vec<&str>, Vec<&str>) = (ma.lines().collect(), mb.lines().collect());
    let mut dau = 0;
    while dau < da.len().min(db.len()) && da[dau] == db[dau] {
        dau += 1;
    }
    let mut cuoi = 0;
    while cuoi < (da.len() - dau).min(db.len() - dau) && da[da.len() - 1 - cuoi] == db[db.len() - 1 - cuoi] {
        cuoi += 1;
    }
    let (ga, gb) = (&da[dau..da.len() - cuoi], &db[dau..db.len() - cuoi]);
    let (mut them, mut bot): (Vec<Value>, Vec<Value>) = (Vec::new(), Vec::new());
    let (mut tong_them, mut tong_bot, mut rut_gon) = (0_usize, 0_usize, false);
    if ga.len().saturating_mul(gb.len()) <= 1_000_000 {
        let (n, m) = (ga.len(), gb.len());
        let mut dp = vec![0_u32; (n + 1) * (m + 1)];
        for i in 1..=n {
            for j in 1..=m {
                dp[i * (m + 1) + j] = if ga[i - 1] == gb[j - 1] { dp[(i - 1) * (m + 1) + j - 1] + 1 } else { dp[(i - 1) * (m + 1) + j].max(dp[i * (m + 1) + j - 1]) };
            }
        }
        let (mut i, mut j) = (n, m);
        let (mut t, mut x): (Vec<Value>, Vec<Value>) = (Vec::new(), Vec::new());
        while i > 0 || j > 0 {
            if i > 0 && j > 0 && ga[i - 1] == gb[j - 1] {
                i -= 1;
                j -= 1;
            } else if j > 0 && (i == 0 || dp[i * (m + 1) + j - 1] >= dp[(i - 1) * (m + 1) + j]) {
                t.push(json!({"dong": dau + j, "noi_dung": gb[j - 1]}));
                j -= 1;
            } else {
                x.push(json!({"dong": dau + i, "noi_dung": ga[i - 1]}));
                i -= 1;
            }
        }
        t.reverse();
        x.reverse();
        (tong_them, tong_bot) = (t.len(), x.len());
        rut_gon = t.len() > 500 || x.len() > 500;
        them = t.into_iter().take(500).collect();
        bot = x.into_iter().take(500).collect();
    } else {
        rut_gon = true;
        let mut dem: HashMap<&str, i64> = HashMap::new();
        for d in ga {
            *dem.entry(d).or_default() -= 1;
        }
        for d in gb {
            *dem.entry(d).or_default() += 1;
        }
        let mut con_them = dem.clone();
        for (j, d) in gb.iter().enumerate() {
            if con_them.get(d).copied().unwrap_or(0) > 0 {
                *con_them.get_mut(d).expect("có") -= 1;
                tong_them += 1;
                if them.len() < 500 {
                    them.push(json!({"dong": dau + j + 1, "noi_dung": d}));
                }
            }
        }
        let mut con_bot: HashMap<&str, i64> = dem.into_iter().map(|(d, n)| (d, -n)).collect();
        for (i, d) in ga.iter().enumerate() {
            if con_bot.get(d).copied().unwrap_or(0) > 0 {
                *con_bot.get_mut(d).expect("có") -= 1;
                tong_bot += 1;
                if bot.len() < 500 {
                    bot.push(json!({"dong": dau + i + 1, "noi_dung": d}));
                }
            }
        }
    }
    Ok(json!({"giong": da == db, "so_dong_them": tong_them, "so_dong_bot": tong_bot, "them": them, "bot": bot, "rut_gon": rut_gon}))
}

/// Ghép nội dung đã đọc theo đúng thứ tự, ngăn bằng đoạn trống và vạch ngang, rồi dựng lại một DOCX.
pub(super) fn ghep_tai_lieu(ds: &[Vec<u8>]) -> Result<Vec<u8>, String> {
    if ds.len() < 2 {
        return Err("Cần ít nhất hai tài liệu để ghép.".into());
    }
    let mut phan = Vec::with_capacity(ds.len());
    let mut tong = 0_usize;
    for t in ds {
        let md = doc_day_du(t)?;
        tong += md.chars().count() + 8;
        if tong > TRAN_CHU {
            return Err("Tổng nội dung ghép vượt trần ký tự.".into());
        }
        phan.push(md);
    }
    docx(&phan.join("\n\n---\n\n"))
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
    fn sau_viec_noi_bo_va_kiem_goi() {
        let mot = docx("# Mục một\n\nXin chào Việt Nam. Xin chào bạn.\n\n## Mục con\n\nNội dung con.\n\n# Mục một\n\nPhần trùng.").expect("soạn");
        let hai = docx("# Khác\n\nDòng mới.").expect("soạn");
        let (so, tep) = thay_cum_tu(&mot, "Xin chào", "Chào").expect("thay");
        assert_eq!(so, 2);
        let lai = doc(&tep).expect("đọc").0;
        assert!(lai.contains("Chào Việt Nam") && !lai.contains("Xin chào"));
        assert_eq!(thay_cum_tu(&mot, "không có", "x").expect("thay").0, 0);
        assert!(thay_cum_tu(&mot, "", "x").is_err());
        assert!(thay_cum_tu(&docx(&"a ".repeat(1000)).expect("soạn"), "a", &"b".repeat(1000)).is_err(), "thay làm phình nội dung");
        let tk = thong_ke(&mot).expect("thống kê");
        assert_eq!(tk["tieu_de"], json!(3));
        assert!(tk["ky_tu"].as_u64().expect("số") > tk["tu"].as_u64().expect("số"));
        assert_eq!(thong_tin_tep(&mot).expect("thông tin")["so_tieu_de"], json!(3));
        let (bang, _) = xlsx(&hang_tu_chu("Tên;Số\nA;1")).expect("excel");
        let tt = thong_tin_tep(&bang).expect("thông tin");
        assert_eq!((tt["loai"].clone(), tt["ten_bang"].clone()), (json!("xlsx"), json!(["Sheet1"])));
        let trinh = dong_goi(&[
            ("ppt/presentation.xml", "presentationml.presentation.main", format!("{DAU}<p:presentation xmlns:p=\"p\"/>")),
            ("ppt/slides/slide1.xml", "presentationml.slide", format!("{DAU}<p:sld xmlns:p=\"p\" xmlns:a=\"a\"><a:p><a:r><a:t>Trang</a:t></a:r></a:p></p:sld>")),
            ("ppt/_rels/presentation.xml.rels", "", format!("{DAU}<Relationships xmlns=\"{GOI}/relationships\"><Relationship Id=\"rId1\" Type=\"{QH}/slide\" Target=\"slides/slide1.xml\"/></Relationships>")),
        ], "ppt/presentation.xml").unwrap_or_else(|_| {
            // Fixture cũ thiếu sldIdLst nên bị kiểm nghiêm từ chối đúng; dựng lại một slide có khai báo đầy đủ.
            let p = "http://schemas.openxmlformats.org/presentationml/2006/main";
            let a = "http://schemas.openxmlformats.org/drawingml/2006/main";
            dong_goi(
                &[
                    (
                        "ppt/presentation.xml",
                        "presentationml.presentation.main",
                        format!("{DAU}<p:presentation xmlns:p=\"{p}\" xmlns:r=\"{QH}\"><p:sldIdLst><p:sldId id=\"256\" r:id=\"rId1\"/></p:sldIdLst></p:presentation>"),
                    ),
                    (
                        "ppt/slides/slide1.xml",
                        "presentationml.slide",
                        format!("{DAU}<p:sld xmlns:p=\"{p}\" xmlns:a=\"{a}\"><p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>Trang một</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"),
                    ),
                    (
                        "ppt/_rels/presentation.xml.rels",
                        "",
                        format!("{DAU}<Relationships xmlns=\"{GOI}/relationships\"><Relationship Id=\"rId1\" Type=\"{QH}/slide\" Target=\"slides/slide1.xml\"/></Relationships>"),
                    ),
                ],
                "ppt/presentation.xml",
            )
            .expect("pptx")
        });
        let tt = thong_tin_tep(&trinh).expect("thông tin");
        assert_eq!((tt["loai"].clone(), tt["so_trang_chieu"].clone()), (json!("pptx"), json!(1)));
        let cat = doc(&cat_theo_tieu_de(&mot, "Mục con", None).expect("cắt")).expect("đọc").0;
        assert!(cat.contains("Nội dung con") && !cat.contains("Phần trùng"));
        assert!(cat_theo_tieu_de(&mot, "Mục một", None).is_err(), "trùng phải chỉ rõ lần");
        assert!(doc(&cat_theo_tieu_de(&mot, "Mục một", Some(2)).expect("cắt")).expect("đọc").0.contains("Phần trùng"));
        assert!(cat_theo_tieu_de(&mot, "Không có", None).is_err());
        let lap_a = docx("A\n\nA\n\nB").expect("soạn");
        let lap_b = docx("A\n\nB\n\nB").expect("soạn");
        let ss = so_sanh_tai_lieu(&lap_a, &lap_b).expect("so sánh");
        assert_eq!((ss["giong"].clone(), ss["so_dong_them"].clone(), ss["so_dong_bot"].clone()), (json!(false), json!(1), json!(1)));
        assert_eq!(so_sanh_tai_lieu(&mot, &mot).expect("so sánh")["giong"], json!(true));
        let lon = |lech: usize| docx(&(0..2500).map(|i| format!("Dòng {}", i + lech)).collect::<Vec<_>>().join("\n\n")).expect("soạn");
        assert_eq!(so_sanh_tai_lieu(&lon(0), &lon(1)).expect("so sánh")["rut_gon"], json!(true));
        let ghep = doc(&ghep_tai_lieu(&[mot.clone(), hai]).expect("ghép")).expect("đọc").0;
        assert!(ghep.find("Mục một").expect("một") < ghep.find("Khác").expect("khác"));
        assert!(ghep_tai_lieu(&[mot]).is_err());
        // Gói hỏng, thiếu phần chính, XML lỗi, quan hệ trỏ sai và sai loại đều bị bước kiểm từ chối.
        assert!(kiem_goi(&goi_thu(&[("word/document.xml", b"<w:document")]), "word/document.xml").is_err());
        let tai_lieu = format!("{DAU}<w:document xmlns:w=\"{W}\"><w:body><w:p><w:r><w:t>Chào</w:t></w:r></w:p></w:body></w:document>");
        let noi_sai = format!("{DAU}<Relationships xmlns=\"{GOI}/relationships\"><Relationship Id=\"rId1\" Type=\"{QH}/styles\" Target=\"khong-co.xml\"/></Relationships>");
        assert!(dong_goi(&[("word/document.xml", "wordprocessingml.document.main", tai_lieu.clone()), ("word/_rels/document.xml.rels", "", noi_sai)], "word/document.xml").is_err());
        assert!(dong_goi(&[("word/document.xml", "spreadsheetml.sheet.main", tai_lieu)], "word/document.xml").is_err(), "sai loại nội dung");
    }
}
