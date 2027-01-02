//! Sổ quyền theo tab cho người nhắn qua kênh: bảng tab của lõi, các gói và phép giao quyền.
//!
//! Chỉ chứa hàm thuần, không tên module nào trong mã; tên module có từ trước chỉ nằm trong
//! dữ liệu bảng tra tab kèm bản phát hành nhúng trong mã. Tab chỉ quản trị không bao giờ giao được.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use serde_json::{Map, Value};

/// Mức quyền trên một tab phụ; `Lam` gồm cả `Xem`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Muc {
    Xem,
    Lam,
}

impl Muc {
    /// Tên mức trong JSON (`xem`/`lam`).
    pub fn ten(self) -> &'static str {
        match self {
            Muc::Xem => "xem",
            Muc::Lam => "lam",
        }
    }

    fn tu_ten(s: &str) -> Option<Self> {
        match s {
            "xem" => Some(Muc::Xem),
            "lam" => Some(Muc::Lam),
            _ => None,
        }
    }
}

/// Quyền của một người: khoá là mã tab phụ dạng `tab.muc`.
pub type Quyen = BTreeMap<String, Muc>;

/// Một tab phụ trong bảng của lõi.
pub struct Tab {
    pub ma: &'static str,
    pub ten: &'static str,
    pub chi_quan_tri: bool,
}

/// Bảng tab của lõi. Mọi mục của `ai`, `mang`, `kenh`, `he_thong` chỉ quản trị.
pub const TAB: &[Tab] = &[
    Tab { ma: "tro_ly.tro_chuyen", ten: "Trợ lý › Trò chuyện", chi_quan_tri: false },
    Tab { ma: "tro_ly.anh", ten: "Trợ lý › Ảnh", chi_quan_tri: false },
    Tab { ma: "tro_ly.video", ten: "Trợ lý › Video", chi_quan_tri: false },
    Tab { ma: "tro_ly.nhac", ten: "Trợ lý › Nhạc", chi_quan_tri: false },
    Tab { ma: "tro_ly.tai_lieu", ten: "Trợ lý › Tài liệu", chi_quan_tri: false },
    Tab { ma: "tro_ly.thu_vien", ten: "Trợ lý › Thư viện", chi_quan_tri: false },
    Tab { ma: "nha.theo_phong", ten: "Nhà › Theo phòng", chi_quan_tri: false },
    Tab { ma: "camera.truc_tiep", ten: "Camera › Trực tiếp", chi_quan_tri: false },
    Tab { ma: "camera.su_kien", ten: "Camera › Sự kiện", chi_quan_tri: false },
    Tab { ma: "nhac.nghe", ten: "Nhạc › Nghe", chi_quan_tri: false },
    Tab { ma: "nhac.danh_sach", ten: "Nhạc › Danh sách", chi_quan_tri: false },
    Tab { ma: "nhac.loa", ten: "Nhạc › Loa", chi_quan_tri: false },
    Tab { ma: "doi_song.lich", ten: "Đời sống › Lịch", chi_quan_tri: false },
    Tab { ma: "doi_song.chi_tieu", ten: "Đời sống › Chi tiêu", chi_quan_tri: false },
    Tab { ma: "doi_song.tin_tuc", ten: "Đời sống › Tin tức", chi_quan_tri: false },
    Tab { ma: "doi_song.hoc_tap", ten: "Đời sống › Học tập", chi_quan_tri: false },
    Tab { ma: "ai", ten: "AI", chi_quan_tri: true },
    Tab { ma: "mang", ten: "Mạng", chi_quan_tri: true },
    Tab { ma: "kenh", ten: "Kênh", chi_quan_tri: true },
    Tab { ma: "he_thong", ten: "Hệ thống", chi_quan_tri: true },
];

/// Mã này thuộc tab chính chỉ quản trị hay không.
fn chi_quan_tri(ma: &str) -> bool {
    let dau = ma.split('.').next().unwrap_or("");
    matches!(dau, "ai" | "mang" | "kenh" | "he_thong")
}

/// Mã tab của lõi giao được hay không (không gồm quyền riêng `module.<id>`).
fn giao_duoc_loi(ma: &str) -> bool {
    TAB.iter().any(|t| t.ma == ma && !t.chi_quan_tri)
}

/// Mã tab phụ giao được hay không: tab của lõi, hoặc quyền riêng `module.<id>` với id hợp lệ
/// và đúng một dấu chấm sau `module`. Module đã gỡ thì quyền ấy nằm im, không lỗi.
pub fn giao_duoc(ma: &str) -> bool {
    giao_duoc_loi(ma)
        || ma.strip_prefix("module.").is_some_and(|id| {
            !id.is_empty() && !id.contains('.') && crate::kho_module::id_module_hop_le(id)
        })
}

/// Các gói quyền có sẵn: mã gói, tên hiện, quyền của gói.
pub const GOI: &[(&str, &str, &[(&str, Muc)])] = &[
    (
        "khach",
        "Khách",
        &[
            ("tro_ly.tro_chuyen", Muc::Lam),
            ("tro_ly.anh", Muc::Lam),
            ("tro_ly.nhac", Muc::Lam),
            ("tro_ly.tai_lieu", Muc::Lam),
            ("doi_song.tin_tuc", Muc::Xem),
        ],
    ),
    (
        "nguoi_nha",
        "Người nhà",
        &[
            ("tro_ly.tro_chuyen", Muc::Lam),
            ("tro_ly.anh", Muc::Lam),
            ("tro_ly.video", Muc::Lam),
            ("tro_ly.nhac", Muc::Lam),
            ("tro_ly.tai_lieu", Muc::Lam),
            ("tro_ly.thu_vien", Muc::Lam),
            ("nha.theo_phong", Muc::Lam),
            ("camera.truc_tiep", Muc::Xem),
            ("camera.su_kien", Muc::Xem),
            ("nhac.nghe", Muc::Lam),
            ("nhac.danh_sach", Muc::Lam),
            ("nhac.loa", Muc::Lam),
            ("doi_song.lich", Muc::Lam),
            ("doi_song.chi_tieu", Muc::Lam),
            ("doi_song.tin_tuc", Muc::Lam),
            ("doi_song.hoc_tap", Muc::Lam),
        ],
    ),
];

/// Quyền của một gói có sẵn; `tu_chon` và mã lạ trả `None`.
pub fn goi(ma: &str) -> Option<Quyen> {
    GOI.iter()
        .find(|(m, _, _)| *m == ma)
        .map(|(_, _, ds)| ds.iter().map(|(tab, muc)| (tab.to_string(), *muc)).collect())
}

/// Giao nhiều tầng quyền: tầng `None` là chưa đặt, bỏ qua; lấy phần chung, mức thấp hơn thắng.
/// Mọi tầng `None` thì rỗng, không phải mở hết.
pub fn giao(cac_tang: &[Option<&Quyen>]) -> Quyen {
    let mut ket: Option<Quyen> = None;
    for tang in cac_tang.iter().copied().flatten() {
        ket = Some(match ket {
            None => tang.clone(),
            Some(cu) => cu
                .into_iter()
                .filter_map(|(ma, muc)| tang.get(&ma).map(|m2| (ma, muc.min(*m2))))
                .collect(),
        });
    }
    ket.unwrap_or_default()
}

/// Đọc quyền từ JSON `{"tab.muc": "xem"|"lam"}`; mã lạ, mã chỉ quản trị hay mức lạ đều là lỗi.
pub fn doc(v: &Value) -> Result<Quyen, String> {
    let Some(obj) = v.as_object() else {
        return Err("Trường «quyen» phải là đối tượng {\"tab.muc\": \"xem\"|\"lam\"}.".to_string());
    };
    let mut ra = Quyen::new();
    for (ma, muc) in obj {
        if chi_quan_tri(ma) {
            return Err(format!("Tab «{ma}» chỉ quản trị, không giao được."));
        }
        if !giao_duoc(ma) {
            return Err(format!("Mã tab «{ma}» không có trong bảng quyền."));
        }
        let Some(muc) = muc.as_str().and_then(Muc::tu_ten) else {
            return Err(format!("Mức quyền của tab «{ma}» phải là «xem» hoặc «lam»."));
        };
        ra.insert(ma.clone(), muc);
    }
    Ok(ra)
}

/// Viết quyền ra JSON cùng khuôn với [`doc`].
pub fn viet(q: &Quyen) -> Value {
    Value::Object(q.iter().map(|(ma, muc)| (ma.clone(), Value::String(muc.ten().to_string()))).collect())
}

/// Bảng tra tab cho module có từ trước, dữ liệu kèm bản phát hành, đọc một lần.
/// Đây là danh sách cho phép: module không có trong bảng thì không tự vào tab của lõi.
const QUYEN_TAB_JSON: &str = include_str!("quyen_tab.json");
static BANG_QUYEN_TAB: LazyLock<Map<String, Value>> = LazyLock::new(|| {
    serde_json::from_str(QUYEN_TAB_JSON).expect("bảng quyen_tab nhúng trong mã phải là đối tượng JSON")
});

/// Module này có trong bảng tra tab kèm bản phát hành hay không.
pub fn co_trong_bang(id: &str) -> bool {
    BANG_QUYEN_TAB.contains_key(id)
}

/// Ruột chung: đọc một khai báo `quyen_tab` (chuỗi, hoặc đối tượng
/// `{"*": "…", "loai:<loại>": "…", "cung_may:<…>": "…", "<mã mục>": "…"}`) cho một mục.
/// Thứ tự khớp: mã mục, `cung_may`, `loai`, `*`. Khoá khớp mà giá trị `null`, mã tab lạ,
/// mã chỉ quản trị hay không khớp khoá nào đều trả `None` (chỉ quản trị), không xét tiếp.
/// Khai báo chỉ được trỏ tới tab của lõi, không mượn quyền riêng `module.<id>` của module khác.
fn tab_tu_khai(khai: &Value, muc: &Map<String, Value>) -> Option<String> {
    let ma = match khai {
        Value::String(s) => s.as_str(),
        Value::Object(bang) => {
            let mut khoa: Vec<String> = Vec::new();
            if let Some(id) = muc.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                khoa.push(id.to_string());
            }
            if let Some(cung_may) = muc.get("cung_may").and_then(Value::as_str) {
                khoa.push(format!("cung_may:{cung_may}"));
            }
            if let Some(loai) = muc.get("loai").and_then(Value::as_str) {
                khoa.push(format!("loai:{loai}"));
            }
            khoa.push("*".to_string());
            khoa.iter().find_map(|k| bang.get(k))?.as_str()?
        }
        _ => return None,
    };
    giao_duoc_loi(ma).then(|| ma.to_string())
}

/// Tab quyền của một mục (thiết bị hay công cụ), theo thứ tự: khai báo `quyen_tab` trong
/// manifest của module đã cài; bảng kèm bản phát hành tra theo `muc["module"]`; cuối cùng là
/// quyền riêng `module.<id>`. Đã khai hoặc đã có trong bảng mà ra `None` thì đóng hẳn,
/// không rơi xuống bước sau. Thiếu `module` hoặc id không hợp lệ cũng trả `None`.
pub fn tab_cua(quyen_tab: Option<&Value>, muc: &Map<String, Value>) -> Option<String> {
    if let Some(khai) = quyen_tab {
        return tab_tu_khai(khai, muc);
    }
    let id = muc.get("module").and_then(Value::as_str)?;
    if let Some(khai) = BANG_QUYEN_TAB.get(id) {
        return tab_tu_khai(khai, muc);
    }
    let ma = format!("module.{id}");
    giao_duoc(&ma).then_some(ma)
}

#[cfg(test)]
mod thu {
    use super::*;
    use serde_json::json;

    fn q(ds: &[(&str, Muc)]) -> Quyen {
        ds.iter().map(|(ma, muc)| (ma.to_string(), *muc)).collect()
    }

    #[test]
    fn giao_ba_tang_thu_hep_dan_muc_thap_thang() {
        let a = q(&[("tro_ly.anh", Muc::Lam), ("camera.truc_tiep", Muc::Lam), ("nhac.loa", Muc::Lam)]);
        let b = q(&[("tro_ly.anh", Muc::Xem), ("camera.truc_tiep", Muc::Lam)]);
        let c = q(&[("tro_ly.anh", Muc::Lam), ("camera.truc_tiep", Muc::Xem), ("doi_song.lich", Muc::Lam)]);
        assert_eq!(
            giao(&[Some(&a), None, Some(&b), Some(&c)]),
            q(&[("tro_ly.anh", Muc::Xem), ("camera.truc_tiep", Muc::Xem)])
        );
        assert!(giao(&[None, None]).is_empty());
        assert!(giao(&[]).is_empty());
        let rong = Quyen::new();
        assert!(giao(&[Some(&a), Some(&rong)]).is_empty());
    }

    #[test]
    fn doc_ma_la_chi_quan_tri_va_muc_la_deu_loi() {
        assert!(doc(&json!({"tab.la": "lam"})).is_err());
        assert!(doc(&json!({"he_thong.bao_mat": "lam"})).is_err());
        assert!(doc(&json!({"ai.model": "xem"})).is_err());
        assert!(doc(&json!({"tro_ly.anh": "sua"})).is_err());
        assert!(doc(&json!([])).is_err());
        assert_eq!(doc(&json!({"tro_ly.anh": "xem"})).unwrap(), q(&[("tro_ly.anh", Muc::Xem)]));
    }

    #[test]
    fn goi_khach_va_nguoi_nha_dung_bang() {
        let khach = goi("khach").unwrap();
        assert_eq!(khach.len(), 5);
        assert_eq!(khach["doi_song.tin_tuc"], Muc::Xem);
        let nha = goi("nguoi_nha").unwrap();
        for (ma, muc) in &khach {
            assert!(nha[ma] >= *muc, "{ma}");
        }
        assert_eq!(nha["camera.su_kien"], Muc::Xem);
        assert_eq!(nha["doi_song.tin_tuc"], Muc::Lam);
        assert!(goi("tu_chon").is_none());
    }

    #[test]
    fn tab_cua_ma_thang_loai_thang_sao() {
        let mf = json!({"quyen_tab": {"*": "nha.theo_phong", "loai:den": "nhac.loa", "den_1": "camera.truc_tiep"}});
        let muc = |id: &str, loai: &str| json!({"id": id, "loai": loai}).as_object().unwrap().clone();
        assert_eq!(tab_cua(mf.get("quyen_tab"), &muc("den_1", "den")).as_deref(), Some("camera.truc_tiep"));
        assert_eq!(tab_cua(mf.get("quyen_tab"), &muc("den_2", "den")).as_deref(), Some("nhac.loa"));
        assert_eq!(tab_cua(mf.get("quyen_tab"), &muc("quat_1", "quat")).as_deref(), Some("nha.theo_phong"));
        assert_eq!(tab_cua(None, &muc("den_1", "den")), None);
        assert_eq!(tab_cua(Some(&json!("he_thong.bao_mat")), &muc("den_1", "den")), None);
        assert_eq!(tab_cua(Some(&json!("tab.la")), &muc("den_1", "den")), None);
        assert_eq!(
            tab_cua(Some(&json!("tro_ly.anh")), &muc("den_1", "den")).as_deref(),
            Some("tro_ly.anh")
        );
    }

    #[test]
    fn bang_quyen_tab_moi_ma_deu_giao_duoc_va_khoa_null_dong() {
        assert!(!BANG_QUYEN_TAB.is_empty());
        for (id, khai) in BANG_QUYEN_TAB.iter() {
            assert!(co_trong_bang(id), "{id}");
            match khai {
                Value::String(ma) => assert!(giao_duoc_loi(ma), "{id}: {ma}"),
                Value::Object(bang) => {
                    for (khoa, ma) in bang {
                        if let Some(ma) = ma.as_str() {
                            assert!(giao_duoc_loi(ma), "{id} {khoa}: {ma}");
                        } else {
                            assert!(ma.is_null(), "{id} {khoa}");
                        }
                    }
                }
                _ => panic!("{id}: khai trong bảng phải là chuỗi hoặc đối tượng"),
            }
        }
        // Mục đóng `cung_may:nguoi` nhưng mở `loai:sensor`: tìm động để mã không chứa tên module.
        let (id, khai) = BANG_QUYEN_TAB
            .iter()
            .find(|(_, khai)| {
                khai.as_object().is_some_and(|b| {
                    b.get("cung_may:nguoi").is_some_and(Value::is_null)
                        && b.contains_key("loai:sensor")
                        && !b.contains_key("*")
                })
            })
            .expect("bảng phải có mục đóng cung_may:nguoi nhưng mở loai:sensor");
        let tab_sensor = khai["loai:sensor"].as_str().unwrap();
        let muc = |them: Value| {
            let mut m = json!({"module": id, "id": "cam_1", "loai": "sensor"});
            m.as_object_mut().unwrap().extend(them.as_object().unwrap().clone());
            m.as_object().unwrap().clone()
        };
        assert_eq!(tab_cua(None, &muc(json!({}))).as_deref(), Some(tab_sensor));
        // `cung_may:nguoi` thắng `loai:sensor` và đóng hẳn.
        assert_eq!(tab_cua(None, &muc(json!({"cung_may": "nguoi"}))), None);
        // Loại không có trong đối tượng, không có `*`: đóng, không rơi xuống quyền riêng.
        let la = json!({"module": id, "id": "x", "loai": "loai-la"});
        assert_eq!(tab_cua(None, la.as_object().unwrap()), None);
    }

    #[test]
    fn tab_cua_ma_muc_thang_cung_may_thang_loai() {
        let khai = json!({
            "cam_1": "camera.truc_tiep",
            "cung_may:nguoi": "camera.su_kien",
            "loai:sensor": "nha.theo_phong",
            "*": "tro_ly.anh"
        });
        let muc = |id: &str, cung_may: Option<&str>| {
            let mut m = json!({"module": "may-moi", "id": id, "loai": "sensor"});
            if let Some(cung_may) = cung_may {
                m["cung_may"] = json!(cung_may);
            }
            m.as_object().unwrap().clone()
        };
        assert_eq!(tab_cua(Some(&khai), &muc("cam_1", Some("nguoi"))).as_deref(), Some("camera.truc_tiep"));
        assert_eq!(tab_cua(Some(&khai), &muc("cam_2", Some("nguoi"))).as_deref(), Some("camera.su_kien"));
        assert_eq!(tab_cua(Some(&khai), &muc("cam_2", None)).as_deref(), Some("nha.theo_phong"));
        // Mã mục `null` đóng hẳn, không rơi xuống `cung_may`.
        let dong = json!({"cam_1": null, "cung_may:nguoi": "camera.su_kien"});
        assert_eq!(tab_cua(Some(&dong), &muc("cam_1", Some("nguoi"))), None);
    }

    #[test]
    fn tab_cua_module_ngoai_bang_va_doc_module() {
        assert!(!co_trong_bang("may-moi"));
        let muc = |module: &str| {
            json!({"module": module, "id": "may_1", "loai": "quat"}).as_object().unwrap().clone()
        };
        assert_eq!(tab_cua(None, &muc("may-moi")).as_deref(), Some("module.may-moi"));
        let khai = json!("doi_song.hoc_tap");
        assert_eq!(tab_cua(Some(&khai), &muc("may-moi")).as_deref(), Some("doi_song.hoc_tap"));
        // Đã khai mà đóng/lạ/không khớp thì `None`, không rơi xuống quyền riêng.
        for xau in [
            json!(null),
            json!("he_thong.x"),
            json!("module.may-khac"),
            json!({"loai:den": "nha.theo_phong"}),
        ] {
            assert_eq!(tab_cua(Some(&xau), &muc("may-moi")), None, "{xau}");
        }
        for id in ["/", "..", ""] {
            assert_eq!(tab_cua(None, &muc(id)), None, "{id:?}");
        }
        let thieu = json!({"id": "may_1"});
        assert_eq!(tab_cua(None, thieu.as_object().unwrap()), None);
        assert_eq!(
            doc(&json!({"module.may-moi": "lam"})).unwrap(),
            q(&[("module.may-moi", Muc::Lam)])
        );
        assert!(doc(&json!({"module.a.b": "lam"})).is_err());
        assert!(doc(&json!({"module.": "lam"})).is_err());
        assert!(giao_duoc("module.may-moi"));
        assert!(!giao_duoc("module.a.b"));
    }
}
