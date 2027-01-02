//! Sổ quyền theo tab cho người nhắn qua kênh: bảng tab của lõi, các gói và phép giao quyền.
//!
//! Chỉ chứa hàm thuần, không tên module nào. Tab chỉ quản trị không bao giờ giao được.

use std::collections::BTreeMap;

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

/// Mã tab phụ giao được hay không.
pub fn giao_duoc(ma: &str) -> bool {
    TAB.iter().any(|t| t.ma == ma && !t.chi_quan_tri)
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

/// Tab quyền của một mục module theo trường `quyen_tab` trong manifest: chuỗi, hoặc đối tượng
/// `{"*": "…", "loai:<loại>": "…", "<mã mục>": "…"}`; khớp mã mục trước, rồi loại, rồi `*`.
/// Không khai hoặc mã lạ trả `None`, nghĩa là chỉ quản trị.
pub fn tab_cua_muc(manifest: &Value, muc: &Map<String, Value>) -> Option<String> {
    let khai = manifest.get("quyen_tab")?;
    let ma = match khai {
        Value::String(s) => s.as_str(),
        Value::Object(bang) => {
            let id = muc.get("id").and_then(Value::as_str).unwrap_or("");
            let loai = muc.get("loai").and_then(Value::as_str).unwrap_or("");
            let khoa_loai = format!("loai:{loai}");
            [id, khoa_loai.as_str(), "*"]
                .into_iter()
                .find_map(|k| bang.get(k))?
                .as_str()?
        }
        _ => return None,
    };
    giao_duoc(ma).then(|| ma.to_string())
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
    fn tab_cua_muc_ma_thang_loai_thang_sao() {
        let mf = json!({"quyen_tab": {"*": "nha.theo_phong", "loai:den": "nhac.loa", "den_1": "camera.truc_tiep"}});
        let muc = |id: &str, loai: &str| json!({"id": id, "loai": loai}).as_object().unwrap().clone();
        assert_eq!(tab_cua_muc(&mf, &muc("den_1", "den")).as_deref(), Some("camera.truc_tiep"));
        assert_eq!(tab_cua_muc(&mf, &muc("den_2", "den")).as_deref(), Some("nhac.loa"));
        assert_eq!(tab_cua_muc(&mf, &muc("quat_1", "quat")).as_deref(), Some("nha.theo_phong"));
        assert_eq!(tab_cua_muc(&json!({}), &muc("den_1", "den")), None);
        assert_eq!(tab_cua_muc(&json!({"quyen_tab": "he_thong.bao_mat"}), &muc("den_1", "den")), None);
        assert_eq!(tab_cua_muc(&json!({"quyen_tab": "tab.la"}), &muc("den_1", "den")), None);
        assert_eq!(
            tab_cua_muc(&json!({"quyen_tab": "tro_ly.anh"}), &muc("den_1", "den")).as_deref(),
            Some("tro_ly.anh")
        );
    }
}
