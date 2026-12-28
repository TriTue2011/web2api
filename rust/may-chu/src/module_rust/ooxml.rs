//! Đọc tệp Office (.xlsx) và XML do người khác gửi tới. Mọi trần đặt trên lượng dữ liệu đọc ra thật, không tin kích thước tệp tự khai.

use std::io::{Cursor, Read};

use roxmltree::{Document, Node, ParsingOptions};
use zip::ZipArchive;

pub(super) const TRAN_TEP: usize = 10 << 20;
const TRAN_PHAN: u64 = 20 << 20;
const TRAN_NUT: u32 = 1_000_000;
pub(super) const TRAN_MUC: usize = 5000;
const TRAN_DONG: usize = 20_000;
const TRAN_COT: usize = 256;
const TRAN_SHEET: usize = 50;

/// XML không tin được: cấm DTD, có trần số nút. Lỗi không chép lại nội dung.
pub(super) fn doc_xml(chu: &str) -> Result<Document<'_>, String> {
    let chon = ParsingOptions { allow_dtd: false, nodes_limit: TRAN_NUT, ..ParsingOptions::default() };
    Document::parse_with_options(chu, chon).map_err(|e| match e {
        roxmltree::Error::DtdDetected => "Tệp XML có khai báo DOCTYPE nên bị từ chối.".into(),
        roxmltree::Error::NodesLimitReached => "Tệp XML có quá nhiều phần tử.".into(),
        e => format!("Tệp XML hỏng ở dòng {}.", e.pos().row),
    })
}

/// Chữ của một tệp XML: UTF-8, hoặc UTF-16 có dấu đầu tệp.
pub(super) fn chu_xml(tho: &[u8]) -> Result<String, String> {
    let sai = || "Tệp XML không phải UTF-8 hay UTF-16.".to_string();
    let doi = |f: fn([u8; 2]) -> u16| {
        let (cap, le) = tho[2..].as_chunks::<2>();
        if le.is_empty() { String::from_utf16(&cap.iter().map(|c| f(*c)).collect::<Vec<_>>()).map_err(|_| sai()) } else { Err(sai()) }
    };
    match tho {
        [0xFF, 0xFE, ..] => doi(u16::from_le_bytes),
        [0xFE, 0xFF, ..] => doi(u16::from_be_bytes),
        [0xEF, 0xBB, 0xBF, con @ ..] | con => String::from_utf8(con.to_vec()).map_err(|_| sai()),
    }
}

pub(super) fn con<'a, 'b>(n: Node<'a, 'b>, ten: &'static str) -> impl Iterator<Item = Node<'a, 'b>> {
    n.children().filter(move |c| c.is_element() && c.tag_name().name() == ten)
}

pub(super) struct Goi<'a>(ZipArchive<Cursor<&'a [u8]>>);

impl<'a> Goi<'a> {
    pub fn mo(tho: &'a [u8]) -> Result<Self, String> {
        Self::mo_voi_tran(tho, true)
    }

    /// Mở gói vừa tự dựng để kiểm lại: không áp trần tệp đầu vào, vì trình chiếu kèm ảnh có thể lớn hơn.
    pub fn mo_tu_dung(tho: &'a [u8]) -> Result<Self, String> {
        Self::mo_voi_tran(tho, false)
    }

    fn mo_voi_tran(tho: &'a [u8], tran_tep: bool) -> Result<Self, String> {
        if tran_tep && tho.len() > TRAN_TEP {
            return Err("Tệp lớn hơn 10 MB.".into());
        }
        if tho.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]) {
            return Err("Tệp kiểu cũ (.xls, .doc) hoặc có đặt mật khẩu. Hãy lưu lại thành .xlsx, .docx không mật khẩu.".into());
        }
        let z = ZipArchive::new(Cursor::new(tho)).map_err(|_| "Tệp không phải tệp Office (.xlsx, .docx).")?;
        if z.len() > TRAN_MUC {
            return Err("Tệp Office có quá nhiều thành phần.".into());
        }
        Ok(Self(z))
    }

    pub fn doc(&mut self, ten: &str) -> Result<Option<String>, String> {
        let muc = match self.0.by_name(ten) {
            Ok(m) => m,
            Err(zip::result::ZipError::FileNotFound) => return Ok(None),
            Err(_) => return Err("Tệp Office hỏng hoặc có mật khẩu.".into()),
        };
        let mut tho = Vec::new();
        muc.take(TRAN_PHAN + 1).read_to_end(&mut tho).map_err(|_| "Tệp Office hỏng.")?;
        if tho.len() as u64 > TRAN_PHAN {
            return Err("Nội dung tệp Office quá lớn sau khi giải nén.".into());
        }
        chu_xml(&tho).map(Some)
    }

    pub fn co(&mut self, ten: &str) -> bool {
        self.0.by_name(ten).is_ok()
    }

    pub fn danh_sach(&self) -> Vec<String> {
        self.0.file_names().filter_map(|t| t.ok().map(|t| t.into_owned())).collect()
    }
}

/// Một ô bảng tính. Số giữ nguyên dạng máy ghi (dấu chấm là thập phân), khác với chữ người gõ.
#[derive(Clone, Debug, PartialEq, Default)]
pub(super) enum O {
    #[default]
    Trong,
    So(String),
    Chu(String),
}

pub(super) struct Sheet {
    pub ten: String,
    pub hang: Vec<Vec<O>>,
}

/// «AB12» thành 27.
fn cot(ma: &str) -> Option<usize> {
    let chu = ma.bytes().take_while(u8::is_ascii_uppercase);
    let n = chu.take(4).fold(0_usize, |n, b| n * 26 + usize::from(b - b'A') + 1);
    n.checked_sub(1).filter(|n| *n < TRAN_COT)
}

/// Chữ của một ô: gộp các đoạn định dạng, bỏ phần phiên âm.
fn chu_o(n: Node<'_, '_>) -> String {
    n.descendants()
        .filter(|t| t.is_element() && t.tag_name().name() == "t" && t.parent().is_none_or(|p| p.tag_name().name() != "rPh"))
        .filter_map(|t| t.text())
        .collect()
}

/// Các sheet theo thứ tự trong sổ. Công thức không chạy, chỉ lấy kết quả Excel đã lưu.
pub(super) fn doc_xlsx(tho: &[u8]) -> Result<Vec<Sheet>, String> {
    doc_xlsx_voi(tho, false)
}

/// Đọc lại XLSX vừa tự dựng để kiểm gói: không áp trần tệp đầu vào.
pub(super) fn doc_xlsx_tu_dung(tho: &[u8]) -> Result<Vec<Sheet>, String> {
    doc_xlsx_trong_goi(Goi::mo_tu_dung(tho)?, true)
}

fn doc_xlsx_voi(tho: &[u8], day_du: bool) -> Result<Vec<Sheet>, String> {
    doc_xlsx_trong_goi(Goi::mo(tho)?, day_du)
}

fn doc_xlsx_trong_goi(mut goi: Goi<'_>, day_du: bool) -> Result<Vec<Sheet>, String> {
    let khong_phai = "Tệp này không phải bảng tính .xlsx.";
    let so = goi.doc("xl/workbook.xml")?.ok_or(khong_phai)?;
    let noi = goi.doc("xl/_rels/workbook.xml.rels")?.ok_or(khong_phai)?;
    let chung: Vec<String> = match goi.doc("xl/sharedStrings.xml")? {
        Some(x) => con(doc_xml(&x)?.root_element(), "si").map(chu_o).collect(),
        None => Vec::new(),
    };
    let (so, noi) = (doc_xml(&so)?, doc_xml(&noi)?);
    let ns = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    let qh = super::soan_office::QH;
    let sai = "Bảng tính thiếu phần hoặc có quan hệ không hợp lệ.";
    if day_du && (!so.root_element().has_tag_name((ns, "workbook"))
        || !noi.root_element().has_tag_name(("http://schemas.openxmlformats.org/package/2006/relationships", "Relationships"))) {
        return Err(sai.into());
    }
    let mut quan_he = std::collections::HashMap::new();
    for r in con(noi.root_element(), "Relationship") {
        let Some(id) = r.attribute("Id") else {
            if day_du {
                return Err(sai.into());
            }
            continue;
        };
        if let std::collections::hash_map::Entry::Vacant(o) = quan_he.entry(id) {
            o.insert(r);
        } else if day_du {
            return Err(sai.into());
        }
    }
    let duong = |id: &str| {
        let r = quan_he.get(id)?;
        let t = r.attribute("Target")?;
        if day_du {
            if r.attribute("Type")?.strip_prefix(qh) != Some("/worksheet")
                || !matches!(r.attribute("TargetMode"), None | Some("Internal")) {
                return None;
            }
            return super::soan_office::duong_dich("xl", t);
        }
        Some(t.strip_prefix('/').map_or_else(|| format!("xl/{t}"), str::to_string))
    };
    let mut ra = Vec::new();
    let mut tong = 0;
    let mut da_doc = std::collections::HashSet::new();
    for s in so.descendants().filter(|n| n.is_element() && n.tag_name().name() == "sheet") {
        if ra.len() >= TRAN_SHEET {
            if day_du {
                return Err(format!("Bảng tính có hơn {TRAN_SHEET} trang tính."));
            }
            break;
        }
        let id = if day_du {
            if !s.has_tag_name((ns, "sheet")) || !s.parent().is_some_and(|n| n.has_tag_name((ns, "sheets"))) {
                return Err(sai.into());
            }
            s.attribute((qh, "id"))
        } else {
            s.attributes().find(|a| a.name() == "id" && a.namespace().is_some()).map(|a| a.value())
        };
        let Some(ten) = id.and_then(duong) else {
            if day_du {
                return Err(sai.into());
            }
            continue;
        };
        if day_du && !da_doc.insert(ten.clone()) {
            return Err(sai.into());
        }
        let Some(x) = goi.doc(&ten)? else {
            if day_du {
                return Err(sai.into());
            }
            continue;
        };
        let d = doc_xml(&x)?;
        if day_du && (!d.root_element().has_tag_name((ns, "worksheet"))
            || !d.root_element().children().any(|n| n.has_tag_name((ns, "sheetData")))) {
            return Err(sai.into());
        }
        let mut hang = Vec::new();
        for r in con(d.root_element(), "sheetData").flat_map(|s| con(s, "row")) {
            tong += 1;
            if tong > TRAN_DONG {
                return Err(format!("Bảng tính có hơn {TRAN_DONG} dòng."));
            }
            let mut o: Vec<O> = Vec::new();
            for c in con(r, "c") {
                // Ô không ghi vị trí thì nằm ngay sau ô trước.
                let Some(i) = c.attribute("r").map_or(Some(o.len()), cot).filter(|i| *i < TRAN_COT) else {
                    if day_du {
                        return Err(format!("Vị trí ô không hợp lệ hoặc vượt trần {TRAN_COT} cột."));
                    }
                    continue;
                };
                let v = con(c, "v").next().and_then(|v| v.text()).map(str::trim).unwrap_or("");
                let gt = match c.attribute("t") {
                    Some("inlineStr") => O::Chu(chu_o(c)),
                    Some("s") => match v.parse::<usize>().ok().and_then(|i| chung.get(i)) {
                        Some(chu) => O::Chu(chu.clone()),
                        None if day_du => return Err("Bảng tính thiếu chuỗi được tham chiếu.".into()),
                        None => O::Trong,
                    },
                    Some("str" | "b" | "d") => O::Chu(v.to_string()),
                    Some("e") => O::Trong,
                    _ if v.is_empty() => O::Trong,
                    _ => O::So(v.to_string()),
                };
                if o.len() <= i {
                    o.resize(i + 1, O::Trong);
                }
                o[i] = gt;
            }
            hang.push(o);
        }
        ra.push(Sheet { ten: s.attribute("name").unwrap_or("").to_string(), hang });
    }
    if day_du && ra.is_empty() {
        return Err("Bảng tính không có trang tính nào.".into());
    }
    Ok(ra)
}

#[cfg(test)]
pub(super) mod tests {
    use std::io::Write;

    use super::*;

    pub fn dong_goi(phan: &[(&str, &[u8])]) -> Vec<u8> {
        let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (ten, than) in phan {
            z.start_file(*ten, zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)).expect("mục");
            z.write_all(than).expect("ghi");
        }
        z.finish().expect("đóng").into_inner()
    }

    /// Sổ có một sheet trống rồi tới sheet có dữ liệu.
    pub fn xlsx(hang: &str) -> Vec<u8> {
        let ns = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
        let sheet = |h: &str| format!("<worksheet xmlns=\"{ns}\"><sheetData>{h}</sheetData></worksheet>");
        dong_goi(&[
            ("xl/workbook.xml", format!("<workbook xmlns=\"{ns}\" xmlns:r=\"urn:r\"><sheets><sheet name=\"Bìa\" r:id=\"a\"/><sheet name=\"Kê\" r:id=\"b\"/></sheets></workbook>").as_bytes()),
            ("xl/_rels/workbook.xml.rels", br#"<Relationships><Relationship Id="a" Target="worksheets/sheet9.xml"/><Relationship Id="b" Target="/xl/worksheets/sheet1.xml"/></Relationships>"#),
            ("xl/sharedStrings.xml", format!("<sst xmlns=\"{ns}\"><si><t>Tên hàng</t></si><si><r><t>Giấy </t></r><r><t>A4</t></r><rPh><t>x</t></rPh></si></sst>").as_bytes()),
            ("xl/worksheets/sheet9.xml", sheet("").as_bytes()),
            ("xl/worksheets/sheet1.xml", sheet(hang).as_bytes()),
        ])
    }

    #[test]
    fn doc_day_du_khong_bo_qua_sheet_va_cot() {
        let ns = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
        let qh = crate::module_rust::soan_office::QH;
        let goi = |so_sheet: usize, so_phan: usize, cot: &str| {
            let mut so = format!("<workbook xmlns=\"{ns}\" xmlns:r=\"{qh}\"><sheets>");
            let mut noi = String::from("<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">");
            for i in 1..=so_sheet {
                so += &format!("<sheet name=\"Bảng {i}\" sheetId=\"{i}\" r:id=\"rId{i}\"/>");
                noi += &format!("<Relationship Id=\"rId{i}\" Type=\"{qh}/worksheet\" Target=\"worksheets/sheet{i}.xml\"/>");
            }
            so += "</sheets></workbook>";
            noi += "</Relationships>";
            let trang = format!("<worksheet xmlns=\"{ns}\"><sheetData><row><c r=\"{cot}1\"><v>7</v></c></row></sheetData></worksheet>");
            let ten: Vec<_> = (1..=so_phan).map(|i| format!("xl/worksheets/sheet{i}.xml")).collect();
            let mut phan = vec![("xl/workbook.xml", so.as_bytes()), ("xl/_rels/workbook.xml.rels", noi.as_bytes())];
            phan.extend(ten.iter().map(|t| (t.as_str(), trang.as_bytes())));
            dong_goi(&phan)
        };
        let dung = goi(1, 1, "IV");
        let ds = doc_xlsx_voi(&dung, true).expect("đọc đủ");
        assert_eq!(ds[0].hang[0][TRAN_COT - 1], O::So("7".into()));
        let thieu = goi(2, 1, "A");
        assert_eq!(doc_xlsx(&thieu).expect("đọc tương thích").len(), 1);
        assert!(doc_xlsx_voi(&thieu, true).is_err());
        let nhieu = goi(TRAN_SHEET + 1, TRAN_SHEET + 1, "A");
        assert_eq!(doc_xlsx(&nhieu).expect("đọc tương thích").len(), TRAN_SHEET);
        assert!(doc_xlsx_voi(&nhieu, true).is_err());
        let rong = goi(1, 1, "IW");
        assert!(doc_xlsx(&rong).expect("đọc tương thích")[0].hang[0].is_empty());
        assert!(doc_xlsx_voi(&rong, true).is_err());
    }

    #[test]
    fn doc_bang_tinh() {
        let ds = doc_xlsx(&xlsx(
            r#"<row><c r="A1" t="s"><v>0</v></c><c r="C1" t="inlineStr"><is><t>SL</t></is></c></row>
               <row><c t="s"><v>1</v></c><c><f>1+1</f><v>1.234</v></c><c t="e"><v>#REF!</v></c><c><f>NOW()</f></c><c r="ZZZZ2"><v>9</v></c></row>"#,
        ))
        .expect("đọc được");
        assert_eq!(ds.iter().map(|s| (s.ten.as_str(), s.hang.len())).collect::<Vec<_>>(), [("Bìa", 0), ("Kê", 2)]);
        assert_eq!(ds[1].hang[0], [O::Chu("Tên hàng".into()), O::Trong, O::Chu("SL".into())]);
        assert_eq!(ds[1].hang[1], [O::Chu("Giấy A4".into()), O::So("1.234".into()), O::Trong, O::Trong]);
        assert_eq!((cot("A1"), cot("AB12"), cot("1"), cot("XFD1")), (Some(0), Some(27), None, None));
    }

    #[test]
    fn tep_ac_y_bi_tu_choi_nhanh() {
        let bom = dong_goi(&[("xl/workbook.xml", &vec![b' '; TRAN_PHAN as usize + 10])]);
        assert!(bom.len() < 100_000 && doc_xlsx(&bom).err().is_some_and(|e| e.contains("quá lớn")));
        for tho in [b"PK\x03\x04hong".as_slice(), b"", &[0xD0, 0xCF, 0x11, 0xE0, 0]] {
            assert!(doc_xlsx(tho).is_err());
        }
        assert!(doc_xml("<!DOCTYPE a [<!ENTITY b \"c\">]><a>&b;</a>").err().is_some_and(|e| e.contains("DOCTYPE")));
        let u16le: Vec<u8> = [0xFF, 0xFE].into_iter().chain("<!DOCTYPE a><a/>".encode_utf16().flat_map(u16::to_le_bytes)).collect();
        assert!(doc_xml(&chu_xml(&u16le).expect("đọc chữ")).is_err());
        // Lồng rất sâu: báo lỗi hoặc đọc xong, không sập tiến trình.
        let sau = format!("{}{}", "<a>".repeat(200_000), "</a>".repeat(200_000));
        let _ = doc_xml(&sau).map(|d| chu_o(d.root_element()));
    }
}
