//! Thuần Rust của `chon_model.py`, chỉ dùng `std`.

use std::collections::HashSet;

/// Một mục module trong catalog hoặc danh sách từ xa.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MucModule {
    pub id: String,
    pub ten: String,
    pub tien_to: String,
}

/// Snapshot sổ module thuần gồm catalog, module từ xa và danh sách id đang chạy.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SnapshotSoModule {
    pub catalog: Vec<MucModule>,
    pub tu_xa: Vec<MucModule>,
    pub dang_chay: Vec<String>,
}

/// Kết quả chọn module cho một chuỗi `model` dạng `<tiền tố>/<tên>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KetQuaChonModule {
    Ok {
        id: String,
        tien_to: Option<String>,
    },
    Loi {
        ma: u16,
        code: &'static str,
        thong_diep: String,
    },
}

/// Kết quả phân giải `model` theo thứ tự: thiếu/rỗng → module tiền tố trùng → combo → module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KetQuaChonModel {
    CanCombo {
        ten: String,
        bat_buoc: bool,
        ghi_model_khach: bool,
    },
    Combo {
        id: String,
        ten: String,
        ghi_model_khach: bool,
    },
    Module {
        id: String,
        tien_to: Option<String>,
        ghi_model_khach: bool,
    },
    Loi {
        ma: u16,
        code: &'static str,
        thong_diep: String,
        ghi_model_khach: bool,
    },
}

/// Kiểm tra mã định danh hợp lệ: 2..=41 byte, đầu `[a-z0-9]`, sau `[a-z0-9_-]`.
pub fn id_hop_le(s: &str) -> bool {
    let b = s.as_bytes();
    (2..=41).contains(&b.len())
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b[1..]
            .iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_' || *c == b'-')
}

fn py_repr(s: &str) -> String {
    if !s.contains('\'') {
        format!("'{s}'")
    } else if !s.contains('"') {
        format!("\"{s}\"")
    } else {
        format!("'{}'", s.replace('\'', "\\'"))
    }
}

fn partition_slash(model: &str) -> (&str, bool, &str) {
    match model.split_once('/') {
        Some((tien_to, ten)) => (tien_to, true, ten),
        None => (model, false, ""),
    }
}

fn tim_theo_tien_to<'a>(snapshot: &'a SnapshotSoModule, tien_to: &str) -> Option<&'a str> {
    snapshot
        .catalog
        .iter()
        .chain(snapshot.tu_xa.iter())
        .find(|muc| muc.tien_to == tien_to)
        .map(|muc| muc.id.as_str())
}

fn tien_to_cua<'a>(snapshot: &'a SnapshotSoModule, id: &str) -> Option<&'a str> {
    snapshot
        .catalog
        .iter()
        .chain(snapshot.tu_xa.iter())
        .find(|muc| muc.id == id)
        .map(|muc| muc.tien_to.as_str())
}

fn ten_catalog<'a>(snapshot: &'a SnapshotSoModule, id: &'a str) -> &'a str {
    snapshot
        .catalog
        .iter()
        .find(|muc| muc.id == id)
        .filter(|muc| !muc.ten.is_empty())
        .map_or(id, |muc| muc.ten.as_str())
}

/// Chọn `(id, tien_to)` từ `snapshot` cho `model` dạng `<tiền tố>/<tên>`.
pub fn chon_module_cho_model(
    snapshot: &SnapshotSoModule,
    model: &str,
    model_tat: &[String],
) -> KetQuaChonModule {
    let (tien_to, co_gach, _) = partition_slash(model);
    let id_opt = if co_gach {
        tim_theo_tien_to(snapshot, tien_to)
    } else {
        None
    };
    let Some(id) = id_opt else {
        let cai = if snapshot.dang_chay.is_empty() {
            "(chưa có module nào đã liên kết)".to_owned()
        } else {
            let mut prefixes: Vec<String> = snapshot
                .dang_chay
                .iter()
                .map(|i| match tien_to_cua(snapshot, i) {
                    Some(tt) => format!("{tt}/"),
                    None => "None/".to_owned(),
                })
                .collect();
            prefixes.sort();
            prefixes.join(", ")
        };
        return KetQuaChonModule::Loi {
            ma: 404,
            code: "model_not_found",
            thong_diep: format!(
                "Model {} không thuộc module nào. Model phải có dạng <tiền tố>/<tên>; tiền tố đang dùng được: {cai}. Xem GET /v1/models.",
                py_repr(model)
            ),
        };
    };
    if !snapshot.dang_chay.iter().any(|x| x == id) {
        let ten = ten_catalog(snapshot, id);
        return KetQuaChonModule::Loi {
            ma: 404,
            code: "module_not_configured",
            thong_diep: format!(
                "Module {} (tiền tố {tien_to}/) đã cài nhưng chưa có khoá/cấu hình — mở Hệ thống → tab Module → ô «{ten}» trên trang web2api để thêm khoá (hoặc POST /api/modules/{id}/cai)",
                py_repr(id)
            ),
        };
    }
    if model_tat.iter().any(|x| x == model) {
        return KetQuaChonModule::Loi {
            ma: 404,
            code: "model_not_found",
            thong_diep: format!(
                "Model {} đã tắt trong Hệ thống → AI (xem GET /v1/models).",
                py_repr(model)
            ),
        };
    }
    KetQuaChonModule::Ok {
        id: id.to_owned(),
        tien_to: tien_to_cua(snapshot, id).map(str::to_owned),
    }
}

/// Phân giải `model` của request theo thứ tự: thiếu/rỗng → module tiền tố trùng → combo → module.
pub fn chon_theo_model(
    snapshot: &SnapshotSoModule,
    model: Option<&str>,
    combo_ton_tai: Option<bool>,
    model_tat: &[String],
) -> KetQuaChonModel {
    let Some(model_str) = model else {
        return KetQuaChonModel::Loi {
            ma: 400,
            code: "missing_model",
            thong_diep: "Thiếu trường «model» (dạng <tiền tố>/<tên>; danh sách ở GET /v1/models)"
                .to_owned(),
            ghi_model_khach: false,
        };
    };
    if model_str.is_empty() {
        return KetQuaChonModel::Loi {
            ma: 400,
            code: "missing_model",
            thong_diep: "Thiếu trường «model» (dạng <tiền tố>/<tên>; danh sách ở GET /v1/models)"
                .to_owned(),
            ghi_model_khach: true,
        };
    }
    let (tien_to, co_gach, ten) = partition_slash(model_str);
    let la_ung_vien_combo =
        !co_gach || (tien_to == "combo" && tim_theo_tien_to(snapshot, tien_to).is_none());
    if la_ung_vien_combo {
        let ten_cb = if co_gach { ten } else { model_str };
        if id_hop_le(ten_cb) {
            match combo_ton_tai {
                None => {
                    return KetQuaChonModel::CanCombo {
                        ten: ten_cb.to_owned(),
                        bat_buoc: co_gach,
                        ghi_model_khach: true,
                    };
                }
                Some(true) => {
                    return KetQuaChonModel::Combo {
                        id: format!("combo/{ten_cb}"),
                        ten: ten_cb.to_owned(),
                        ghi_model_khach: true,
                    };
                }
                Some(false) => {
                    if co_gach {
                        return KetQuaChonModel::Loi {
                            ma: 404,
                            code: "model_not_found",
                            thong_diep: format!(
                                "Không có combo {} (xem GET /v1/models).",
                                py_repr(ten_cb)
                            ),
                            ghi_model_khach: true,
                        };
                    }
                }
            }
        }
    }
    match chon_module_cho_model(snapshot, model_str, model_tat) {
        KetQuaChonModule::Ok { id, tien_to } => KetQuaChonModel::Module {
            id,
            tien_to,
            ghi_model_khach: true,
        },
        KetQuaChonModule::Loi {
            ma,
            code,
            thong_diep,
        } => KetQuaChonModel::Loi {
            ma,
            code,
            thong_diep,
            ghi_model_khach: true,
        },
    }
}

/// Kiểm tra danh sách phương thức khả dụng có đủ mọi phương thức trong `can` không.
pub fn kiem_kha_nang(
    phuong_thuc_co: &[&str],
    id: &str,
    viec: &str,
    can: &[&str],
) -> Result<(), (u16, &'static str, String)> {
    let co_set: HashSet<&str> = phuong_thuc_co.iter().copied().collect();
    if can.iter().all(|t| co_set.contains(t)) {
        Ok(())
    } else {
        let joined = can.join(", ");
        Err((
            501,
            "capability_not_supported",
            format!(
                "Module {} không hỗ trợ {viec} (không có phương thức {joined}).",
                py_repr(id)
            ),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot_mau() -> SnapshotSoModule {
        SnapshotSoModule {
            catalog: vec![
                MucModule {
                    id: "mod-a".to_owned(),
                    ten: "Mod A".to_owned(),
                    tien_to: "ma".to_owned(),
                },
                MucModule {
                    id: "mod-b".to_owned(),
                    ten: "Mod B".to_owned(),
                    tien_to: "mb".to_owned(),
                },
            ],
            tu_xa: vec![MucModule {
                id: "tu-xa-a".to_owned(),
                ten: String::new(),
                tien_to: "tx".to_owned(),
            }],
            dang_chay: vec!["mod-a".to_owned(), "tu-xa-a".to_owned()],
        }
    }

    #[test]
    fn kiem_tra_id_hop_le() {
        assert!(id_hop_le("ab"));
        assert!(id_hop_le("a0_b-1"));
        assert!(id_hop_le(&format!("a{}", "0".repeat(40))));
        assert!(!id_hop_le(""));
        assert!(!id_hop_le("a"));
        assert!(!id_hop_le(&format!("a{}", "0".repeat(41))));
        assert!(!id_hop_le("_ab"));
        assert!(!id_hop_le("-ab"));
        assert!(!id_hop_le("Ab"));
        assert!(!id_hop_le("ab\n"));
        assert!(!id_hop_le("a/b"));
    }

    #[test]
    fn chon_module_va_loi() {
        let snap = snapshot_mau();
        let tat = vec!["ma/tat".to_owned()];

        assert_eq!(
            chon_module_cho_model(&snap, "ma/model-1", &tat),
            KetQuaChonModule::Ok {
                id: "mod-a".to_owned(),
                tien_to: Some("ma".to_owned()),
            }
        );

        assert_eq!(
            chon_module_cho_model(&snap, "tx/model-3", &tat),
            KetQuaChonModule::Ok {
                id: "tu-xa-a".to_owned(),
                tien_to: Some("tx".to_owned()),
            }
        );

        match chon_module_cho_model(&snap, "ma/tat", &tat) {
            KetQuaChonModule::Loi {
                ma,
                code,
                thong_diep,
            } => {
                assert_eq!(ma, 404);
                assert_eq!(code, "model_not_found");
                assert!(thong_diep.contains("'ma/tat'"));
            }
            other => panic!("kỳ vọng lỗi, nhận {other:?}"),
        }

        match chon_module_cho_model(&snap, "mb/m", &[]) {
            KetQuaChonModule::Loi {
                ma,
                code,
                thong_diep,
            } => {
                assert_eq!(ma, 404);
                assert_eq!(code, "module_not_configured");
                assert!(thong_diep.contains("«Mod B»"));
                assert!(thong_diep.contains("'mod-b'"));
            }
            other => panic!("kỳ vọng lỗi, nhận {other:?}"),
        }

        match chon_module_cho_model(&snap, "khong/co", &[]) {
            KetQuaChonModule::Loi {
                code, thong_diep, ..
            } => {
                assert_eq!(code, "model_not_found");
                assert!(thong_diep.contains("ma/, tx/"));
            }
            other => panic!("kỳ vọng lỗi, nhận {other:?}"),
        }

        let rong = SnapshotSoModule::default();
        match chon_module_cho_model(&rong, "x/y", &[]) {
            KetQuaChonModule::Loi { thong_diep, .. } => {
                assert!(thong_diep.contains("(chưa có module nào đã liên kết)"));
            }
            other => panic!("kỳ vọng lỗi, nhận {other:?}"),
        }
    }

    #[test]
    fn chon_theo_model_combo_va_module() {
        let snap = snapshot_mau();

        assert_eq!(
            chon_theo_model(&snap, None, None, &[]),
            KetQuaChonModel::Loi {
                ma: 400,
                code: "missing_model",
                thong_diep:
                    "Thiếu trường «model» (dạng <tiền tố>/<tên>; danh sách ở GET /v1/models)"
                        .to_owned(),
                ghi_model_khach: false,
            }
        );

        match chon_theo_model(&snap, Some(""), None, &[]) {
            KetQuaChonModel::Loi {
                ma,
                code,
                ghi_model_khach,
                ..
            } => {
                assert_eq!(ma, 400);
                assert_eq!(code, "missing_model");
                assert!(ghi_model_khach);
            }
            other => panic!("kỳ vọng lỗi, nhận {other:?}"),
        }

        assert_eq!(
            chon_theo_model(&snap, Some("my_combo"), None, &[]),
            KetQuaChonModel::CanCombo {
                ten: "my_combo".to_owned(),
                bat_buoc: false,
                ghi_model_khach: true,
            }
        );

        assert_eq!(
            chon_theo_model(&snap, Some("combo/my_combo"), Some(true), &[]),
            KetQuaChonModel::Combo {
                id: "combo/my_combo".to_owned(),
                ten: "my_combo".to_owned(),
                ghi_model_khach: true,
            }
        );

        match chon_theo_model(&snap, Some("combo/my_combo"), Some(false), &[]) {
            KetQuaChonModel::Loi {
                ma,
                code,
                thong_diep,
                ghi_model_khach,
            } => {
                assert_eq!(ma, 404);
                assert_eq!(code, "model_not_found");
                assert!(thong_diep.contains("'my_combo'"));
                assert!(ghi_model_khach);
            }
            other => panic!("kỳ vọng lỗi, nhận {other:?}"),
        }

        assert_eq!(
            chon_theo_model(&snap, Some("ma/m1"), Some(false), &[]),
            KetQuaChonModel::Module {
                id: "mod-a".to_owned(),
                tien_to: Some("ma".to_owned()),
                ghi_model_khach: true,
            }
        );

        let snap_trung = SnapshotSoModule {
            catalog: vec![MucModule {
                id: "mod-cb".to_owned(),
                ten: "ComboMod".to_owned(),
                tien_to: "combo".to_owned(),
            }],
            tu_xa: Vec::new(),
            dang_chay: vec!["mod-cb".to_owned()],
        };
        assert_eq!(
            chon_theo_model(&snap_trung, Some("combo/x"), None, &[]),
            KetQuaChonModel::Module {
                id: "mod-cb".to_owned(),
                tien_to: Some("combo".to_owned()),
                ghi_model_khach: true,
            }
        );
    }

    #[test]
    fn test_kiem_kha_nang() {
        assert_eq!(
            kiem_kha_nang(&["chat", "stream"], "mod-a", "chat", &["chat"]),
            Ok(())
        );
        assert_eq!(
            kiem_kha_nang(&["chat"], "mod-a", "nhúng", &["chat", "embed"]),
            Err((
                501,
                "capability_not_supported",
                "Module 'mod-a' không hỗ trợ nhúng (không có phương thức chat, embed).".to_owned(),
            ))
        );
    }
}
