//! Dựng tệp .pptx khổ 16:9: bìa, trang chữ, trang chữ kèm ảnh. Chữ nằm trong ô giữ chỗ của bố cục nên sửa được và đổi mẫu được.

use super::Anh;
use crate::module_rust::soan_office::{DAU, GOI, QH, dong_goi, thoat};

const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const P: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const RONG: i64 = 12_192_000;
const CAO: i64 = 6_858_000;

pub(super) struct Trang {
    pub tieu_de: String,
    pub y: Vec<String>,
    pub anh: Option<Anh>,
}

type O = (i64, i64, i64, i64);
const BIA_TEN: O = (838_200, 2_057_400, 8_229_600, 1_600_200);
const BIA_PHU: O = (838_200, 3_810_000, 8_229_600, 914_400);
const TEN: O = (838_200, 457_200, 10_515_600, 990_600);
const CHU: O = (838_200, 1_676_400, 10_515_600, 4_495_800);
const TEN_HEP: O = (838_200, 457_200, 5_715_000, 1_219_200);
const CHU_HEP: O = (838_200, 1_905_000, 5_715_000, 4_267_200);
const O_ANH: O = (7_010_400, 0, RONG - 7_010_400, CAO);
const CA_TRANG: O = (0, 0, RONG, CAO);

fn vi_tri((x, y, r, c): O) -> String {
    format!("<a:xfrm><a:off x=\"{x}\" y=\"{y}\"/><a:ext cx=\"{r}\" cy=\"{c}\"/></a:xfrm>")
}

/// Ô chữ giữ chỗ. `o` = `None` thì lấy vị trí từ bố cục.
fn o_chu(id: u32, ten: &str, cho: &str, o: Option<O>, neo: &str, doan: &str) -> String {
    let cho_ngoi = o.map(|o| vi_tri(o) + "<a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom>").unwrap_or_default();
    let neo = if neo.is_empty() { String::new() } else { format!(" anchor=\"{neo}\"") };
    format!("<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"{ten}\"/><p:cNvSpPr><a:spLocks noGrp=\"1\"/></p:cNvSpPr><p:nvPr><p:ph {cho}/></p:nvPr></p:nvSpPr>\
        <p:spPr>{cho_ngoi}</p:spPr><p:txBody><a:bodyPr{neo}><a:normAutofit/></a:bodyPr><a:lstStyle/>{doan}</p:txBody></p:sp>")
}

fn doan(chu: &str) -> String {
    format!("<a:p><a:r><a:rPr lang=\"vi-VN\"/><a:t>{}</a:t></a:r></a:p>", thoat(chu))
}

/// Mảng màu trang trí nằm trong bố cục.
fn mang(id: u32, o: O, mau: &str) -> String {
    format!("<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"Mảng màu {id}\"/><p:cNvSpPr/><p:nvPr userDrawn=\"1\"/></p:nvSpPr><p:spPr>{}<a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom>\
        <a:solidFill>{mau}</a:solidFill><a:ln><a:noFill/></a:ln></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:endParaRPr lang=\"vi-VN\"/></a:p></p:txBody></p:sp>", vi_tri(o))
}

fn mau(ten: &str) -> String {
    format!("<a:schemeClr val=\"{ten}\"/>")
}

/// Ảnh phủ kín ô `o`, phần thừa bị cắt đều hai bên.
fn hinh(id: u32, a: &Anh, o: O) -> String {
    let (r, c) = (i64::from(a.rong.max(1)), i64::from(a.cao.max(1)));
    let thua = |dai: i64, can: i64| (100_000 - can * 100_000 / dai).max(0) / 2;
    let (ngang, doc) = (thua(r * o.3, c * o.2), thua(c * o.2, r * o.3));
    format!("<p:pic><p:nvPicPr><p:cNvPr id=\"{id}\" name=\"Ảnh {id}\"/><p:cNvPicPr><a:picLocks noChangeAspect=\"1\"/></p:cNvPicPr><p:nvPr/></p:nvPicPr>\
        <p:blipFill><a:blip r:embed=\"rId2\"/><a:srcRect l=\"{ngang}\" t=\"{doc}\" r=\"{ngang}\" b=\"{doc}\"/><a:stretch><a:fillRect/></a:stretch></p:blipFill>\
        <p:spPr>{}<a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr></p:pic>", vi_tri(o))
}

fn trang_xml(the: &str, thuoc: &str, nen: &str, hinh: &str, cuoi: &str) -> String {
    format!("{DAU}<p:{the} xmlns:a=\"{A}\" xmlns:r=\"{QH}\" xmlns:p=\"{P}\"{thuoc}><p:cSld>{nen}<p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>\
        <p:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/><a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"0\" cy=\"0\"/></a:xfrm></p:grpSpPr>{hinh}</p:spTree></p:cSld>{cuoi}</p:{the}>")
}

fn lien_ket(ds: &[(&str, String)]) -> String {
    let muc: String = ds.iter().enumerate().map(|(i, (loai, dich))| format!("<Relationship Id=\"rId{}\" Type=\"{QH}/{loai}\" Target=\"{dich}\"/>", i + 1)).collect();
    format!("{DAU}<Relationships xmlns=\"{GOI}/relationships\">{muc}</Relationships>")
}

const KE_MAU: &str = "<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>";

fn mau_nen() -> String {
    let muc = |bac: usize, le: usize, co: usize| {
        format!("<a:lvl{bac}pPr marL=\"{le}\" indent=\"-285750\" algn=\"l\" rtl=\"0\"><a:lnSpc><a:spcPct val=\"100000\"/></a:lnSpc><a:spcBef><a:spcPts val=\"1200\"/></a:spcBef><a:buClr>{}</a:buClr>\
            <a:buFont typeface=\"Arial\"/><a:buChar char=\"•\"/><a:defRPr sz=\"{co}\" kern=\"1200\"><a:solidFill>{}</a:solidFill><a:latin typeface=\"+mn-lt\"/></a:defRPr></a:lvl{bac}pPr>", mau("accent1"), mau("tx1"))
    };
    let kieu = format!("<p:txStyles><p:titleStyle><a:lvl1pPr algn=\"l\" rtl=\"0\"><a:lnSpc><a:spcPct val=\"90000\"/></a:lnSpc><a:buNone/><a:defRPr sz=\"3400\" b=\"1\" kern=\"1200\"><a:solidFill>{}</a:solidFill>\
        <a:latin typeface=\"+mj-lt\"/></a:defRPr></a:lvl1pPr></p:titleStyle><p:bodyStyle>{}{}</p:bodyStyle><p:otherStyle/></p:txStyles>", mau("tx2"), muc(1, 285_750, 2200), muc(2, 742_950, 1800));
    let bo_cuc: String = (0..3).map(|i| format!("<p:sldLayoutId id=\"{}\" r:id=\"rId{}\"/>", 2_147_483_649_u32 + i, i + 1)).collect();
    let hinh = o_chu(2, "Tiêu đề", "type=\"title\"", Some(TEN), "ctr", &doan("Tiêu đề")) + &o_chu(3, "Nội dung", "type=\"body\" idx=\"1\"", Some(CHU), "t", &doan("Nội dung"));
    trang_xml("sldMaster", "", &format!("<p:bg><p:bgPr><a:solidFill>{}</a:solidFill><a:effectLst/></p:bgPr></p:bg>", mau("bg1")), &hinh, &format!(
        "<p:clrMap bg1=\"lt1\" tx1=\"dk1\" bg2=\"lt2\" tx2=\"dk2\" accent1=\"accent1\" accent2=\"accent2\" accent3=\"accent3\" accent4=\"accent4\" accent5=\"accent5\" accent6=\"accent6\" hlink=\"hlink\" folHlink=\"folHlink\"/>\
        <p:sldLayoutIdLst>{bo_cuc}</p:sldLayoutIdLst>{kieu}"))
}

/// Ba bố cục: bìa, chữ, chữ kèm ảnh bên phải.
fn bo_cuc(i: usize) -> String {
    let trang = |co: usize, dam: &str| format!("<a:lstStyle><a:lvl1pPr marL=\"0\" indent=\"0\"><a:buNone/><a:defRPr sz=\"{co}\"{dam}><a:solidFill>{}</a:solidFill></a:defRPr></a:lvl1pPr></a:lstStyle>", mau("bg1"));
    let ten = |o| o_chu(2, "Tiêu đề", "type=\"title\"", Some(o), if i == 1 { "ctr" } else { "b" }, &doan("Tiêu đề"));
    let chu = |o| o_chu(3, "Nội dung", "type=\"body\" idx=\"1\"", Some(o), "t", &doan("Nội dung"));
    let (loai, ten_bc, nen, hinh) = match i {
        0 => ("title", "Bìa", format!("<p:bg><p:bgPr><a:solidFill>{}</a:solidFill><a:effectLst/></p:bgPr></p:bg>", mau("tx2")),
            mang(4, (838_200, 1_828_800, 1_143_000, 76_200), &mau("accent1"))
                + &o_chu(2, "Tiêu đề", "type=\"ctrTitle\"", Some(BIA_TEN), "t", &doan("Tiêu đề")).replace("<a:lstStyle/>", &trang(4400, " b=\"1\""))
                + &o_chu(3, "Phụ đề", "type=\"subTitle\" idx=\"1\"", Some(BIA_PHU), "t", &doan("Phụ đề")).replace("<a:lstStyle/>", &trang(2000, ""))),
        1 => ("obj", "Nội dung", String::new(), mang(4, (0, 0, 152_400, CAO), &mau("accent1")) + &ten(TEN) + &chu(CHU)),
        _ => ("txAndObj", "Nội dung và ảnh", String::new(), mang(4, (0, 0, 152_400, CAO), &mau("accent1")) + &ten(TEN_HEP) + &chu(CHU_HEP)),
    };
    trang_xml("sldLayout", &format!(" type=\"{loai}\" preserve=\"1\""), &nen, &hinh, KE_MAU).replacen("<p:cSld>", &format!("<p:cSld name=\"{ten_bc}\">"), 1)
}

fn chu_de() -> String {
    let mau: String = [("dk1", "1F2933"), ("lt1", "FFFFFF"), ("dk2", "12304A"), ("lt2", "F2F5F7"), ("accent1", "E07A3F"), ("accent2", "2A7F9E"), ("accent3", "5B8C5A"), ("accent4", "C9A227"), ("accent5", "7A5C99"), ("accent6", "B0413E"), ("hlink", "2A7F9E"), ("folHlink", "7A5C99")]
        .iter().map(|(t, m)| format!("<a:{t}><a:srgbClr val=\"{m}\"/></a:{t}>")).collect();
    let phong = |t: &str| format!("<a:{t}><a:latin typeface=\"Calibri\"/><a:ea typeface=\"\"/><a:cs typeface=\"\"/></a:{t}>");
    let to = "<a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill>".repeat(3);
    let net = "<a:ln w=\"9525\"><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:ln>".repeat(3);
    let hieu_ung = "<a:effectStyle><a:effectLst/></a:effectStyle>".repeat(3);
    format!("{DAU}<a:theme xmlns:a=\"{A}\" name=\"web2api\"><a:themeElements><a:clrScheme name=\"web2api\">{mau}</a:clrScheme><a:fontScheme name=\"web2api\">{}{}</a:fontScheme>\
        <a:fmtScheme name=\"web2api\"><a:fillStyleLst>{to}</a:fillStyleLst><a:lnStyleLst>{net}</a:lnStyleLst><a:effectStyleLst>{hieu_ung}</a:effectStyleLst><a:bgFillStyleLst>{to}</a:bgFillStyleLst></a:fmtScheme></a:themeElements></a:theme>",
        phong("majorFont"), phong("minorFont"))
}

pub(super) fn dung(tieu_de: &str, phu_de: &str, bia: Option<&Anh>, trang: &[Trang]) -> Result<Vec<u8>, String> {
    let mut phan: Vec<(String, &str, Vec<u8>)> = Vec::new();
    let mut them = |ten: String, kieu: &'static str, b: Vec<u8>| phan.push((ten, kieu, b));
    let so = trang.len() + 1;
    let ds: String = (0..so).map(|i| format!("<p:sldId id=\"{}\" r:id=\"rId{}\"/>", 256 + i, i + 3)).collect();
    them("ppt/presentation.xml".into(), "presentationml.presentation.main", format!(
        "{DAU}<p:presentation xmlns:a=\"{A}\" xmlns:r=\"{QH}\" xmlns:p=\"{P}\"><p:sldMasterIdLst><p:sldMasterId id=\"2147483648\" r:id=\"rId1\"/></p:sldMasterIdLst><p:sldIdLst>{ds}</p:sldIdLst>\
        <p:sldSz cx=\"{RONG}\" cy=\"{CAO}\"/><p:notesSz cx=\"{CAO}\" cy=\"{RONG}\"/></p:presentation>").into_bytes());
    let mut lk = vec![("slideMaster", "slideMasters/slideMaster1.xml".to_string()), ("theme", "theme/theme1.xml".to_string())];
    lk.extend((1..=so).map(|i| ("slide", format!("slides/slide{i}.xml"))));
    them("ppt/_rels/presentation.xml.rels".into(), "", lien_ket(&lk).into_bytes());
    them("ppt/theme/theme1.xml".into(), "theme", chu_de().into_bytes());
    them("ppt/slideMasters/slideMaster1.xml".into(), "presentationml.slideMaster", mau_nen().into_bytes());
    let mut lk: Vec<_> = (1..=3).map(|i| ("slideLayout", format!("../slideLayouts/slideLayout{i}.xml"))).collect();
    lk.push(("theme", "../theme/theme1.xml".into()));
    them("ppt/slideMasters/_rels/slideMaster1.xml.rels".into(), "", lien_ket(&lk).into_bytes());
    for i in 0..3 {
        them(format!("ppt/slideLayouts/slideLayout{}.xml", i + 1), "presentationml.slideLayout", bo_cuc(i).into_bytes());
        them(format!("ppt/slideLayouts/_rels/slideLayout{}.xml.rels", i + 1), "", lien_ket(&[("slideMaster", "../slideMasters/slideMaster1.xml".into())]).into_bytes());
    }
    for i in 0..so {
        let (bc, anh, hinh) = if i == 0 {
            // Ảnh bìa phủ kín trang, thêm lớp tối để chữ trắng luôn đọc được.
            let nen = bia.map(|a| hinh(4, a, CA_TRANG) + &mang(5, CA_TRANG, "<a:schemeClr val=\"tx2\"><a:alpha val=\"65000\"/></a:schemeClr>")).unwrap_or_default();
            let phu = if phu_de.is_empty() { String::new() } else { o_chu(3, "Phụ đề", "type=\"subTitle\" idx=\"1\"", None, "", &doan(phu_de)) };
            (1, bia, nen + &o_chu(2, "Tiêu đề", "type=\"ctrTitle\"", None, "", &doan(tieu_de)) + &phu)
        } else {
            let t = &trang[i - 1];
            let y: String = if t.y.is_empty() { "<a:p><a:endParaRPr lang=\"vi-VN\"/></a:p>".into() } else { t.y.iter().map(|y| doan(y)).collect() };
            let chu = o_chu(2, "Tiêu đề", "type=\"title\"", None, "", &doan(&t.tieu_de)) + &o_chu(3, "Nội dung", "type=\"body\" idx=\"1\"", None, "", &y);
            (if t.anh.is_some() { 3 } else { 2 }, t.anh.as_ref(), chu + &t.anh.as_ref().map(|a| hinh(4, a, O_ANH)).unwrap_or_default())
        };
        them(format!("ppt/slides/slide{}.xml", i + 1), "presentationml.slide", trang_xml("sld", "", "", &hinh, KE_MAU).into_bytes());
        let mut lk = vec![("slideLayout", format!("../slideLayouts/slideLayout{bc}.xml"))];
        if let Some(a) = anh {
            lk.push(("image", format!("../media/anh{}.{}", i + 1, a.duoi)));
            them(format!("ppt/media/anh{}.{}", i + 1, a.duoi), "", a.byte.clone());
        }
        them(format!("ppt/slides/_rels/slide{}.xml.rels", i + 1), "", lien_ket(&lk).into_bytes());
    }
    dong_goi(&phan, "ppt/presentation.xml")
}
