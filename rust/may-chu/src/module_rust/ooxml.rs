//! Đọc tệp Office (.xlsx) và XML do người khác gửi tới. Mọi trần đặt trên lượng dữ liệu đọc ra thật, không tin kích thước tệp tự khai.

use std::io::{Cursor, Read};

use roxmltree::{Document, Node, ParsingOptions};
use zip::ZipArchive;

pub(super) const TRAN_TEP: usize = 10 << 20;
const TRAN_PHAN: u64 = 20 << 20;
const TRAN_NUT: u32 = 1_000_000;
const TRAN_MUC: usize = 5000;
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
        if tho.len() > TRAN_TEP {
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

/// «AB12» thành 27. Cột cuối của Excel là XFD.
fn chi_so_cot(ma: &str) -> Option<usize> {
    let chu = ma.bytes().take_while(u8::is_ascii_uppercase);
    let n = chu.take(4).fold(0_usize, |n, b| n * 26 + usize::from(b - b'A') + 1);
    n.checked_sub(1).filter(|n| *n < 16_384)
}

#[cfg(test)]
fn cot(ma: &str) -> Option<usize> {
    chi_so_cot(ma).filter(|n| *n < TRAN_COT)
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
    let mut goi = Goi::mo(tho)?;
    let khong_phai = "Tệp này không phải bảng tính .xlsx.";
    let so = goi.doc("xl/workbook.xml")?.ok_or(khong_phai)?;
    let noi = goi.doc("xl/_rels/workbook.xml.rels")?.ok_or(khong_phai)?;
    let chung: Vec<String> = match goi.doc("xl/sharedStrings.xml")? {
        Some(x) => con(doc_xml(&x)?.root_element(), "si").map(chu_o).collect(),
        None => Vec::new(),
    };
    let (so, noi) = (doc_xml(&so)?, doc_xml(&noi)?);
    let duong = |id: &str| {
        let r = con(noi.root_element(), "Relationship").find(|r| r.attribute("Id") == Some(id))?;
        let t = r.attribute("Target")?;
        Some(t.strip_prefix('/').map_or_else(|| format!("xl/{t}"), str::to_string))
    };
    let mut ra = Vec::new();
    let mut tong = 0;
    for (i, s) in so.descendants().filter(|n| n.is_element() && n.tag_name().name() == "sheet").enumerate() {
        if i >= TRAN_SHEET {
            return Err(format!("Bảng tính có hơn {TRAN_SHEET} sheet."));
        }
        let id = s.attributes().find(|a| a.name() == "id" && a.namespace().is_some()).map(|a| a.value());
        let Some(x) = id.and_then(duong).map(|d| goi.doc(&d)).transpose()?.flatten() else { continue };
        let d = doc_xml(&x)?;
        let mut hang = Vec::new();
        for r in con(d.root_element(), "sheetData").flat_map(|s| con(s, "row")) {
            let dong = match r.attribute("r") {
                Some(s) => s.parse::<usize>().map_err(|_| "Số dòng bảng tính không hợp lệ.")?,
                None => hang.len() + 1,
            };
            if dong <= hang.len() {
                return Err("Số dòng bảng tính không hợp lệ.".into());
            }
            let mut o: Vec<O> = Vec::new();
            let mut tiep = 0;
            for c in con(r, "c") {
                // Ô không ghi vị trí thì nằm ngay sau ô trước.
                let Some(i) = c.attribute("r").map_or(Some(tiep), chi_so_cot) else { continue };
                tiep = i + 1;
                let v = con(c, "v").next().and_then(|v| v.text()).map(str::trim).unwrap_or("");
                if i >= TRAN_COT {
                    if !v.is_empty() || con(c, "f").next().is_some() || !chu_o(c).is_empty() {
                        return Err(format!("Bảng tính có dữ liệu ngoài {TRAN_COT} cột đầu."));
                    }
                    continue;
                }
                let gt = match c.attribute("t") {
                    Some("inlineStr") => O::Chu(chu_o(c)),
                    Some("s") => v.parse::<usize>().ok().and_then(|i| chung.get(i)).cloned().map_or(O::Trong, O::Chu),
                    Some("str" | "b" | "d") => O::Chu(v.to_string()),
                    // Giữ mã lỗi của công thức ngay trong ô, phần còn lại của sổ vẫn đọc được.
                    Some("e") if con(c, "f").next().is_some() => O::Chu(v.to_string()),
                    Some("e") => O::Trong,
                    _ if v.is_empty() => O::Trong,
                    _ => O::So(v.to_string()),
                };
                if o.len() <= i {
                    o.resize(i + 1, O::Trong);
                }
                o[i] = gt;
            }
            let them = dong - hang.len();
            if them > TRAN_DONG - tong {
                // Hàng trống ngoài trần (chỉ mang định dạng, chiều cao) thì bỏ qua.
                if o.iter().all(|x| *x == O::Trong) {
                    continue;
                }
                return Err(format!("Bảng tính có hơn {TRAN_DONG} dòng."));
            }
            tong += them;
            hang.resize_with(dong - 1, Vec::new);
            hang.push(o);
        }
        ra.push(Sheet { ten: s.attribute("name").unwrap_or("").to_string(), hang });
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
    fn khong_cat_bot_sheet() {
        let tao = |n: usize| {
            let mut so = String::from(r#"<workbook xmlns:r="urn:r"><sheets>"#);
            let mut noi = String::from("<Relationships>");
            for i in 1..=n {
                so.push_str(&format!(r#"<sheet name="S{i}" r:id="s{i}"/>"#));
                noi.push_str(&format!(r#"<Relationship Id="s{i}" Target="worksheets/s.xml"/>"#));
            }
            so.push_str("</sheets></workbook>");
            noi.push_str("</Relationships>");
            dong_goi(&[
                ("xl/workbook.xml", so.as_bytes()),
                ("xl/_rels/workbook.xml.rels", noi.as_bytes()),
                ("xl/worksheets/s.xml", b"<worksheet><sheetData/></worksheet>"),
            ])
        };
        assert_eq!(doc_xlsx(&tao(TRAN_SHEET)).expect("vừa trần").len(), TRAN_SHEET);
        assert!(doc_xlsx(&tao(TRAN_SHEET + 1)).err().is_some_and(|e| e.contains("sheet")));
    }

    #[test]
    fn khong_bo_du_lieu_ngoai_tran_cot() {
        let ds = doc_xlsx(&xlsx(r#"<row><c r="IV1"><v>7</v></c><c r="IW1"/></row>"#)).expect("cột cuối");
        assert_eq!(ds[1].hang[0][TRAN_COT - 1], O::So("7".into()));
        for o in [
            r#"<c r="IW1"><v>9</v></c>"#,
            r#"<c r="XFD1" t="inlineStr"><is><t>Thử</t></is></c>"#,
            r#"<c r="IV1"/><c><v>9</v></c>"#,
            r#"<c r="IW1"/><c><v>9</v></c>"#,
        ] {
            assert!(doc_xlsx(&xlsx(&format!("<row>{o}</row>"))).err().is_some_and(|e| e.contains("cột")));
        }
    }

    #[test]
    fn giu_dong_trong_o_dau_va_giua_bang() {
        let ds = doc_xlsx(&xlsx(
            r#"<row r="10"><c r="A10"><v>1</v></c></row><row r="12"><c r="A12"><v>3</v></c></row>"#,
        )).expect("đọc được");
        let hang = &ds[1].hang;
        assert_eq!(hang.len(), 12);
        assert!(hang[..9].iter().all(Vec::is_empty));
        assert_eq!(hang[9], [O::So("1".into())]);
        assert!(hang[10].is_empty());
        assert_eq!(hang[11], [O::So("3".into())]);
    }

    #[test]
    fn tinh_ca_dong_chen_vao_tran_dong() {
        let vua = format!(r#"<row r="{TRAN_DONG}"/>"#);
        assert_eq!(doc_xlsx(&xlsx(&vua)).expect("vừa trần")[1].hang.len(), TRAN_DONG);
        let co = r#"<row><c><v>1</v></c></row>"#;
        assert!(doc_xlsx(&xlsx(&format!("{vua}{co}"))).err().is_some_and(|e| e.contains("dòng")));
        let xa = r#"<row r="1048576"><c r="A1048576"><v>1</v></c></row>"#;
        assert!(doc_xlsx(&xlsx(xa)).err().is_some_and(|e| e.contains("dòng")));
        let ds = doc_xlsx(&xlsx(r#"<row r="1048576" ht="30"/>"#)).expect("hàng trống ở xa");
        assert!(ds[1].hang.is_empty());
    }

    #[test]
    fn giu_ma_cong_thuc_loi() {
        for ma in ["#DIV/0!", "#N/A"] {
            let hang = format!(r#"<row r="3"><c r="B3" t="e"><f>1/0</f><v>{ma}</v></c></row>"#);
            let ds = doc_xlsx(&xlsx(&hang)).expect("vẫn đọc được");
            assert_eq!(ds[1].hang[2], [O::Trong, O::Chu(ma.into())]);
        }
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
