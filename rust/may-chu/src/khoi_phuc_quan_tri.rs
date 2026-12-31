//! Khôi phục quyền quản trị bằng dòng lệnh trên máy chủ (bản Rust của `app/khoi_phuc_quan_tri.py`).
//!
//! Tầng khôi phục cuối: mất mật khẩu quản trị hoặc mất thiết bị 2FA thì người vận hành vào máy chủ và chạy
//!   web2api-may-chu khoi-phuc-quan-tri dat-lai-mat-khau [--ten <tên>] [--mat-khau-stdin]
//!   web2api-may-chu khoi-phuc-quan-tri tat-2fa [--ten <tên>]
//! (trong container: `docker exec -it <container> web2api-may-chu khoi-phuc-quan-tri …`).
//! CỐ Ý không có đường web tương đương: đó sẽ là cửa hậu. Ai chạy được lệnh này đã có quyền ghi thư mục dữ liệu.
//!
//! - Đặt lại mật khẩu: bật lại tài khoản, tắt 2FA, thu hồi mọi phiên đăng nhập của admin đó (phiên cũ có thể là của
//!   người đã chiếm tài khoản). Mật khẩu tự đặt chỉ nhận qua đầu vào chuẩn (`--mat-khau-stdin`), không bao giờ qua
//!   đối số tiến trình hay lịch sử shell; không truyền cờ đó thì sinh ngẫu nhiên và in ra MỘT lần ở đầu ra của lệnh.
//!   Mật khẩu không bao giờ vào nhật ký.
//! - Phiên màn hình trình duyệt từ xa và khoá đăng nhập sai nằm trong bộ nhớ của tiến trình máy chủ: lệnh không cắt được,
//!   và nói rõ điều đó ở kết quả; muốn cắt ngay thì khởi động lại máy chủ.
//! - Mỗi lần dùng ghi một dòng nhật ký kênh `quan_tri`.
//!
//! Mã thoát: 0 xong; 2 lỗi dự kiến (sai cú pháp, không có hoặc nhiều admin, mật khẩu yếu, kho không đọc được, máy chủ
//! ghi đè cùng lúc); 1 lỗi bất ngờ (không dựng được trạng thái máy chủ, không in được kết quả).

use std::collections::BTreeMap;
use std::io::{Read, Write};

use serde_json::Value;

use crate::AppState;
use crate::kho_web::{self, NguoiDung};
use crate::loi::LoiApi;

/// Tên lệnh con của tệp chạy máy chủ.
pub const LENH: &str = "khoi-phuc-quan-tri";

const HUONG_DAN: &str = "Dùng: web2api-may-chu khoi-phuc-quan-tri dat-lai-mat-khau [--ten <tên>] [--mat-khau-stdin]\n\
     \x20     web2api-may-chu khoi-phuc-quan-tri tat-2fa [--ten <tên>]";

#[derive(Debug, PartialEq)]
enum Lenh {
    DatLaiMatKhau { ten: Option<String>, mat_khau_stdin: bool },
    Tat2Fa { ten: Option<String> },
}

fn phan_tich(args: &[String]) -> Result<Lenh, String> {
    let (lenh, con) = args.split_first().ok_or_else(|| HUONG_DAN.to_string())?;
    let mut ten = None;
    let mut mat_khau_stdin = false;
    let mut i = 0;
    while i < con.len() {
        match con[i].as_str() {
            "--ten" => {
                let Some(v) = con.get(i + 1) else {
                    return Err(format!("Tham số thứ {} không hợp lệ.\n{HUONG_DAN}", i + 2));
                };
                ten = Some(v.clone());
                i += 2;
            }
            // Mật khẩu không bao giờ đi qua đối số: chỉ cờ báo đọc từ đầu vào chuẩn.
            "--mat-khau-stdin" if lenh == "dat-lai-mat-khau" => {
                mat_khau_stdin = true;
                i += 1;
            }
            // Không in lại đối số: gõ nhầm thứ tự thì đối số đó có thể chính là mật khẩu.
            _ => return Err(format!("Tham số thứ {} không hợp lệ.\n{HUONG_DAN}", i + 2)),
        }
    }
    match lenh.as_str() {
        "dat-lai-mat-khau" => Ok(Lenh::DatLaiMatKhau { ten, mat_khau_stdin }),
        "tat-2fa" => Ok(Lenh::Tat2Fa { ten }),
        _ => Err(format!("Lệnh không có: «{lenh}».\n{HUONG_DAN}")),
    }
}

/// Admin sẽ khôi phục. Có admin đang bật thì chọn trong số đó; không còn admin bật nào (kho sửa tay hoặc hỏng) thì xét cả
/// admin đang tắt, vì lệnh này phải cứu được. Nêu `--ten` thì khớp mọi admin theo tên, không phân biệt hoa thường.
fn tim_admin(ds: &[NguoiDung], ten: Option<&str>) -> Result<NguoiDung, LoiApi> {
    let tat_ca: Vec<&NguoiDung> = ds.iter().filter(|u| u.vai == "admin").collect();
    if let Some(ten) = ten {
        let ten = ten.trim().to_lowercase();
        return tat_ca
            .into_iter()
            .find(|u| u.ten_dang_nhap.to_lowercase() == ten)
            .cloned()
            .ok_or_else(|| LoiApi::new(404, format!("Không có tài khoản admin «{ten}»."), None, Some("admin_khong_co")));
    }
    let dang_bat: Vec<&NguoiDung> = tat_ca.iter().copied().filter(|u| u.bat).collect();
    let chon = if dang_bat.is_empty() { tat_ca } else { dang_bat };
    match chon.as_slice() {
        [] => Err(LoiApi::new(404, "Không có tài khoản admin nào (cả đang bật lẫn đang tắt).", None, Some("khong_co_admin"))),
        [u] => Ok((*u).clone()),
        _ => Err(LoiApi::new(400, "Có nhiều tài khoản admin: chỉ rõ bằng --ten.", None, Some("nhieu_admin"))),
    }
}

/// Tắt 2FA; trả `true` nếu tài khoản đang có 2FA (kể cả bản ghi 2FA đọc không được: vẫn xoá để cứu được).
fn tat_2fa(state: &AppState, id: &str) -> Result<bool, LoiApi> {
    let co = state.kho_web.trang_thai_2fa(id).map_or(true, |(bat, _)| bat);
    state.kho_web.tat_2fa(id)?;
    Ok(co)
}

fn ghi_nhat_ky(state: &AppState, tom_tat: &str, ten: &str, them: &[(&str, Value)]) {
    let mut m = BTreeMap::new();
    m.insert("ten_dang_nhap".to_string(), Value::String(ten.to_string()));
    for (k, v) in them {
        m.insert((*k).to_string(), v.clone());
    }
    state.xac_thuc_web.ghi_nhat_ky(state, "quan_tri", "thong_tin", tom_tat, m);
}

/// Phiên màn hình trình duyệt từ xa, vé 2FA và khoá đăng nhập sai nằm trong bộ nhớ của tiến trình máy chủ: lệnh này (một
/// tiến trình riêng) không chạm được, nên nói thẳng với người vận hành.
const LUU_Y_BO_NHO: &str = "Lưu ý: phiên màn hình trình duyệt từ xa (noVNC) và khoá đăng nhập sai nằm trong bộ nhớ máy chủ, \
lệnh này không cắt được. Nghi bị chiếm tài khoản thì khởi động lại máy chủ để cắt ngay.";

/// Máy chủ đang chạy có thể đọc-sửa-ghi cùng tệp kho đúng lúc lệnh ghi (khoá ghi chỉ có trong một tiến trình): chờ một
/// nhịp rồi kiểm lại để không báo «xong» khi thay đổi đã bị ghi đè.
#[cfg(not(test))]
const CHO_KIEM_LAI: std::time::Duration = std::time::Duration::from_secs(1);
#[cfg(test)]
const CHO_KIEM_LAI: std::time::Duration = std::time::Duration::ZERO;

fn in_ra(ra: &mut impl Write, dong: &str) -> Result<(), LoiApi> {
    writeln!(ra, "{dong}").and_then(|()| ra.flush())
        .map_err(|_| LoiApi::new(500, "Không ghi được kết quả ra màn hình.", None, Some("khong_in_duoc")))
}

fn loi_bi_ghi_de() -> LoiApi {
    LoiApi::new(409, "Máy chủ vừa ghi đè kho cùng lúc với lệnh này: chạy lại lệnh (hoặc dừng máy chủ rồi chạy).", None,
        Some("bi_ghi_de"))
}

async fn lam(state: &AppState, lenh: Lenh, dau_vao: &mut impl Read, ra: &mut impl Write) -> Result<(), LoiApi> {
    std::fs::read_dir(&state.cau_hinh.data_dir).map_err(|_| {
        LoiApi::new(500, "Không đọc được thư mục dữ liệu: kiểm tra quyền của người chạy lệnh.", None, Some("khong_doc_du_lieu"))
    })?;
    let ds = state.kho_web.nguoi_dung()?;
    // Kho phiên hỏng thì dừng TRƯỚC khi đổi gì: đổi mật khẩu xong mới hỏng ở bước thu hồi phiên là mất mật khẩu cũ.
    state.kho_web.kiem_tra_kho_phien()?;
    match lenh {
        Lenh::DatLaiMatKhau { ten, mat_khau_stdin } => {
            let u = tim_admin(&ds, ten.as_deref())?;
            let tu_sinh = !mat_khau_stdin;
            let mat_khau = if mat_khau_stdin {
                let mut s = String::new();
                dau_vao.read_to_string(&mut s).map_err(|_| {
                    LoiApi::new(500, "Không đọc được mật khẩu từ đầu vào chuẩn.", None, Some("khong_doc_mat_khau"))
                })?;
                s.trim_end_matches(['\r', '\n']).to_string()
            } else {
                kho_web::sinh_mat_khau()
            };
            kho_web::kiem_mat_khau_moi(&mat_khau, &u.ten_dang_nhap)?;
            let bam = state.kho_web.bam_mat_khau(mat_khau.clone()).await?;
            state.kho_web.dat_bam_mat_khau(&u.id, bam.clone(), None)?;
            // In ngay khi mật khẩu đã đổi, nhưng đầu ra đóng không được chặn các bước
            // thu hồi phiên và ghi nhật ký: giữ lỗi in lại, hoàn tất rồi mới trả lỗi.
            let mut loi_in = None;
            if tu_sinh
                && let Err(e) = in_ra(ra, &format!("Mật khẩu mới (chỉ hiện một lần): {mat_khau}"))
            {
                loi_in = Some(e);
            }
            if !u.bat {
                state.kho_web.sua_nguoi_dung(&u.id, None, Some(true), None)?;
            }
            let da_tat_2fa = tat_2fa(state, &u.id)?;
            let so_phien = state.kho_web.thu_hoi_phien_nguoi_dung(&u.id, None)?;
            tokio::time::sleep(CHO_KIEM_LAI).await;
            let sau = state.kho_web.tim_id(&u.id)?.ok_or_else(loi_bi_ghi_de)?;
            let phien_song_lai = state.kho_web.thu_hoi_phien_nguoi_dung(&u.id, None)?;
            if sau.bam_mat_khau != bam || !sau.bat || state.kho_web.trang_thai_2fa(&u.id).map_or(true, |(b, _)| b)
                || phien_song_lai > 0
            {
                return Err(loi_bi_ghi_de());
            }
            ghi_nhat_ky(state, "Công cụ khoi-phuc-quan-tri: đặt lại mật khẩu quản trị", &u.ten_dang_nhap, &[
                ("tat_2fa", Value::Bool(da_tat_2fa)),
                ("bat_lai", Value::Bool(!u.bat)),
                ("thu_hoi_phien", Value::from(so_phien)),
            ]);
            if let Some(e) = loi_in {
                return Err(e);
            }
            in_ra(ra, &format!(
                "Đã đặt lại mật khẩu cho «{}».{}{} Đã thu hồi {so_phien} phiên đăng nhập web.",
                u.ten_dang_nhap,
                if u.bat { "" } else { " Đã bật lại tài khoản." },
                if da_tat_2fa { " Đã tắt 2FA." } else { "" },
            ))?;
        }
        Lenh::Tat2Fa { ten } => {
            let u = tim_admin(&ds, ten.as_deref())?;
            let da_tat_2fa = tat_2fa(state, &u.id)?;
            // Như đường web tắt 2FA: mất thiết bị 2FA có thể là bị chiếm, nên phiên đang mở cũng bị thu hồi.
            let so_phien = state.kho_web.thu_hoi_phien_nguoi_dung(&u.id, None)?;
            tokio::time::sleep(CHO_KIEM_LAI).await;
            let phien_song_lai = state.kho_web.thu_hoi_phien_nguoi_dung(&u.id, None)?;
            if state.kho_web.trang_thai_2fa(&u.id).map_or(true, |(b, _)| b) || phien_song_lai > 0 {
                return Err(loi_bi_ghi_de());
            }
            ghi_nhat_ky(state, "Công cụ khoi-phuc-quan-tri: tắt 2FA quản trị", &u.ten_dang_nhap, &[
                ("tat_2fa", Value::Bool(da_tat_2fa)),
                ("thu_hoi_phien", Value::from(so_phien)),
            ]);
            in_ra(ra, &format!(
                "{} «{}». Đã thu hồi {so_phien} phiên đăng nhập web.",
                if da_tat_2fa { "Đã tắt 2FA cho" } else { "Tài khoản chưa bật 2FA:" },
                u.ten_dang_nhap
            ))?;
        }
    }
    in_ra(ra, LUU_Y_BO_NHO)
}

/// Chạy lệnh với các tham số sau tên lệnh; trả mã thoát.
pub async fn chay(state: &AppState, args: &[String], ra: &mut impl Write, loi: &mut impl Write) -> i32 {
    let mut dau_vao = std::io::stdin().lock();
    chay_voi_dau_vao(state, args, &mut dau_vao, ra, loi).await
}

async fn chay_voi_dau_vao(
    state: &AppState,
    args: &[String],
    dau_vao: &mut impl Read,
    ra: &mut impl Write,
    loi: &mut impl Write,
) -> i32 {
    let lenh = match phan_tich(args) {
        Ok(l) => l,
        Err(e) => {
            let _ = writeln!(loi, "{e}");
            return 2;
        }
    };
    match lam(state, lenh, dau_vao, ra).await {
        Ok(()) => 0,
        Err(e) => {
            let _ = writeln!(loi, "Lỗi: {}", e.thong_diep);
            // Không in được kết quả (có thể là mật khẩu vừa đặt) là lỗi bất ngờ: mã 1 để kịch bản gọi lệnh không coi là xong.
            if e.code.as_deref() == Some("khong_in_duoc") { 1 } else { 2 }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct Tam(PathBuf);
    impl Drop for Tam {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn may() -> (Tam, AppState) {
        static DEM: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!("w2a-khoi-phuc-{}-{}", std::process::id(), DEM.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&p).expect("tạo");
        let d = p.to_string_lossy().into_owned();
        let state = AppState::moi(crate::cau_hinh::CauHinh::tu_tra_cuu(|ten| (ten == "WEB2API_DATA").then(|| d.clone()))).expect("state");
        (Tam(p), state)
    }

    async fn them(state: &AppState, ten: &str, vai: &str, bat: bool) -> String {
        let bam = state.kho_web.bam_mat_khau("mat-khau-cu-dai-du-12".into()).await.expect("băm");
        let mut u = NguoiDung::moi(ten.into(), vai.into(), bam, vec![]);
        u.bat = bat;
        let id = u.id.clone();
        state.kho_web.tao_nguoi_dung(u, false).expect("tạo");
        id
    }

    async fn goi(state: &AppState, args: &[&str]) -> (i32, String, String) {
        let args: Vec<String> = args.iter().map(|s| (*s).to_string()).collect();
        let (mut ra, mut loi) = (Vec::new(), Vec::new());
        let ma = chay_voi_dau_vao(state, &args, &mut std::io::Cursor::new(Vec::new()), &mut ra, &mut loi).await;
        (ma, String::from_utf8(ra).expect("utf8"), String::from_utf8(loi).expect("utf8"))
    }

    async fn goi_stdin(state: &AppState, args: &[&str], stdin: &str) -> (i32, String, String) {
        let args: Vec<String> = args.iter().map(|s| (*s).to_string()).collect();
        let (mut ra, mut loi) = (Vec::new(), Vec::new());
        let ma = chay_voi_dau_vao(
            state,
            &args,
            &mut std::io::Cursor::new(stdin.as_bytes().to_vec()),
            &mut ra,
            &mut loi,
        )
        .await;
        (ma, String::from_utf8(ra).expect("utf8"), String::from_utf8(loi).expect("utf8"))
    }

    fn nhat_ky(tam: &Tam) -> String {
        let mut s = String::new();
        for e in std::fs::read_dir(tam.0.join("nhat_ky")).into_iter().flatten().flatten() {
            s += &std::fs::read_to_string(e.path()).unwrap_or_default();
        }
        s
    }

    #[tokio::test]
    async fn dat_lai_mat_khau_bat_lai_tat_2fa_thu_hoi_phien_va_khong_ghi_mat_khau_vao_nhat_ky() {
        let (tam, state) = may();
        let id = them(&state, "quantri", "admin", false).await;
        them(&state, "khach", "user", true).await;
        let (bi_mat, _) = state.kho_web.bat_dau_2fa(&id, "quantri").expect("2fa");
        let ma = kho_web::sinh_totp_hien_tai(&bi_mat, crate::thoi_gian::unix_now_secs()).expect("mã");
        state.kho_web.xac_nhan_2fa(&id, &ma).expect("xác nhận").expect("bật 2fa");
        let nd = state.kho_web.tim_id(&id).expect("đọc").expect("có");
        let (_, token) = state.kho_web.tao_phien(&nd.id).expect("phiên");

        let (ma, ra, loi) = goi(&state, &["dat-lai-mat-khau"]).await;
        assert_eq!(ma, 0, "{loi}");
        let mat_khau = ra.lines().next().and_then(|d| d.strip_prefix("Mật khẩu mới (chỉ hiện một lần): ")).expect("in mật khẩu").to_string();
        let nd = state.kho_web.tim_id(&id).expect("đọc").expect("có");
        assert!(nd.bat, "phải bật lại tài khoản");
        assert!(state.kho_web.kiem_mat_khau(mat_khau.clone(), Some(nd.bam_mat_khau)).await.expect("kiểm"));
        assert!(!state.kho_web.trang_thai_2fa(&id).expect("2fa").0, "phải tắt 2FA");
        assert!(state.kho_web.xac_thuc_phien(&token).expect("phiên").is_none(), "phiên cũ phải bị thu hồi");
        let nk = nhat_ky(&tam);
        assert!(nk.contains("đặt lại mật khẩu quản trị") && nk.contains("quantri"), "{nk}");
        assert!(!nk.contains(&mat_khau), "mật khẩu không được vào nhật ký");
    }

    #[tokio::test]
    async fn mat_khau_tu_dat_khong_in_ra_va_mat_khau_yeu_bi_tu_choi() {
        let (_tam, state) = may();
        let id = them(&state, "quantri", "admin", true).await;
        let (ma, _, loi) = goi(&state, &["dat-lai-mat-khau", "--mat-khau", "ngan"]).await;
        assert_eq!(ma, 2);
        assert!(loi.contains("12"), "{loi}");
        let (ma, ra, _) = goi(&state, &["dat-lai-mat-khau", "--mat-khau", "mot-mat-khau-moi-du-dai"]).await;
        assert_eq!(ma, 0);
        assert!(!ra.contains("mot-mat-khau-moi-du-dai"), "mật khẩu người vận hành tự gõ không in lại");
        let nd = state.kho_web.tim_id(&id).expect("đọc").expect("có");
        assert!(state.kho_web.kiem_mat_khau("mot-mat-khau-moi-du-dai".into(), Some(nd.bam_mat_khau)).await.expect("kiểm"));
    }

    #[tokio::test]
    async fn tu_choi_mat_khau_qua_doi_so_va_khong_in_lai() {
        let (tam, state) = may();
        let id = them(&state, "quantri", "admin", true).await;
        let truoc = state.kho_web.tim_id(&id).expect("đọc").expect("có").bam_mat_khau;
        let (ma, ra, loi) = goi(&state, &["dat-lai-mat-khau", "--mat-khau", "mot-mat-khau-moi-du-dai"]).await;
        assert_eq!(ma, 2);
        assert!(!ra.contains("mot-mat-khau-moi-du-dai"));
        assert!(!loi.contains("mot-mat-khau-moi-du-dai"));
        assert!(!nhat_ky(&tam).contains("mot-mat-khau-moi-du-dai"));
        assert_eq!(state.kho_web.tim_id(&id).expect("đọc").expect("có").bam_mat_khau, truoc);
    }

    #[tokio::test]
    async fn mat_khau_stdin_khong_in_ra_va_mat_khau_yeu_bi_tu_choi() {
        let (_tam, state) = may();
        let id = them(&state, "quantri", "admin", true).await;
        let (ma, _, loi) = goi_stdin(&state, &["dat-lai-mat-khau", "--mat-khau-stdin"], "ngan\n").await;
        assert_eq!(ma, 2);
        assert!(loi.contains("12"), "{loi}");
        let (ma, ra, _) = goi_stdin(
            &state,
            &["dat-lai-mat-khau", "--mat-khau-stdin"],
            "mot-mat-khau-moi-du-dai\n",
        )
        .await;
        assert_eq!(ma, 0);
        assert!(!ra.contains("mot-mat-khau-moi-du-dai"), "mật khẩu người vận hành tự gõ không in lại");
        let nd = state.kho_web.tim_id(&id).expect("đọc").expect("có");
        assert!(state.kho_web.kiem_mat_khau("mot-mat-khau-moi-du-dai".into(), Some(nd.bam_mat_khau)).await.expect("kiểm"));
    }

    #[tokio::test]
    async fn chon_admin_nhieu_admin_can_ten_va_khong_dung_toi_nguoi_thuong() {
        let (_tam, state) = may();
        let (ma, _, loi) = goi(&state, &["tat-2fa"]).await;
        assert_eq!((ma, loi.contains("Không có tài khoản admin")), (2, true), "{loi}");
        them(&state, "a1", "admin", true).await;
        let id2 = them(&state, "a2", "admin", true).await;
        them(&state, "khach", "user", true).await;
        let (ma, _, loi) = goi(&state, &["dat-lai-mat-khau"]).await;
        assert_eq!((ma, loi.contains("--ten")), (2, true), "{loi}");
        let (ma, _, _) = goi(&state, &["dat-lai-mat-khau", "--ten", "khach"]).await;
        assert_eq!(ma, 2, "người thường không phải admin: không được đặt lại qua lệnh này");
        let (ma, ra, _) = goi(&state, &["tat-2fa", "--ten", "A2"]).await;
        assert_eq!(ma, 0);
        assert!(ra.contains("a2"), "{ra}");
        assert!(!state.kho_web.trang_thai_2fa(&id2).expect("2fa").0);
    }

    #[tokio::test]
    async fn kho_phien_hong_thi_dung_truoc_khi_doi_mat_khau() {
        let (tam, state) = may();
        let id = them(&state, "quantri", "admin", true).await;
        let truoc = state.kho_web.tim_id(&id).expect("đọc").expect("có").bam_mat_khau;
        std::fs::write(tam.0.join("phien_web.json"), b"{hong").expect("ghi hỏng");
        let (ma, ra, _) = goi(&state, &["dat-lai-mat-khau"]).await;
        assert_eq!((ma, ra.as_str()), (2, ""), "không in mật khẩu nào");
        assert_eq!(state.kho_web.tim_id(&id).expect("đọc").expect("có").bam_mat_khau, truoc, "mật khẩu cũ giữ nguyên");
    }

    #[tokio::test]
    async fn tat_2fa_thu_hoi_phien_va_bao_gioi_han_bo_nho() {
        let (_tam, state) = may();
        let id = them(&state, "quantri", "admin", true).await;
        let nd = state.kho_web.tim_id(&id).expect("đọc").expect("có");
        let (_, token) = state.kho_web.tao_phien(&nd.id).expect("phiên");
        let (ma, ra, _) = goi(&state, &["tat-2fa"]).await;
        assert_eq!(ma, 0);
        assert!(state.kho_web.xac_thuc_phien(&token).expect("phiên").is_none(), "phiên cũ phải bị thu hồi");
        assert!(ra.contains("noVNC") && ra.contains("khởi động lại máy chủ"), "{ra}");
    }

    #[tokio::test]
    async fn khoi_phuc_khong_lam_song_lai_phien_dang_xuat_o_tien_trinh_khac() {
        use std::io::BufRead;
        use std::process::{Command, Stdio};

        const GOC: &str = "W2A_THU_KHO_PHien_GOC";
        const KHOA: &str = "W2A_THU_KHO_PHien_KHOA";
        if let Some(goc) = std::env::var_os(GOC) {
            let tep = std::fs::OpenOptions::new().read(true).write(true)
                .open(std::env::var_os(KHOA).expect("đường khoá")).expect("mở khoá");
            assert!(matches!(tep.try_lock(), Err(std::fs::TryLockError::WouldBlock)),
                "tiến trình đăng xuất phải giữ khoá trong lúc lọc phiên");
            println!("Đã gặp khoá phiên");
            std::io::stdout().flush().expect("báo tiến trình cha");
            let state = AppState::moi(crate::cau_hinh::CauHinh::tu_tra_cuu(|ten| {
                (ten == "WEB2API_DATA").then(|| goc.to_string_lossy().into_owned())
            })).expect("trạng thái khôi phục");
            let mut loi = Vec::new();
            let ma = chay(&state, &["tat-2fa".into()], &mut Vec::new(), &mut loi).await;
            assert_eq!(ma, 0, "{}", String::from_utf8_lossy(&loi));
            return;
        }

        let (tam, state) = may();
        let admin = them(&state, "quantri", "admin", true).await;
        let khach = them(&state, "khach", "user", true).await;
        let (_, token_admin) = state.kho_web.tao_phien(&admin).expect("phiên quản trị");
        let (phien, token_khach) = state.kho_web.tao_phien(&khach).expect("phiên khách");
        let (gui, nhan) = std::sync::mpsc::channel();
        let goc = tam.0.clone();
        kho_web::THU_KHOA_PHIEN.set(Some(Box::new(move |duong| {
            let mut lenh = Command::new(std::env::current_exe().expect("tệp chạy"))
                .arg("--exact")
                .arg(std::thread::current().name().expect("tên bài thử"))
                .arg("--nocapture")
                .env(GOC, &goc)
                .env(KHOA, duong)
                .stdout(Stdio::piped())
                .spawn().expect("chạy khôi phục");
            let ra = std::io::BufReader::new(lenh.stdout.take().expect("đầu ra"));
            let mut dong = ra.lines();
            assert!(dong.any(|s| s.expect("đọc").contains("Đã gặp khoá phiên")));
            gui.send((lenh, dong)).expect("gửi tiến trình khôi phục");
        })));
        assert!(state.kho_web.thu_hoi_phien(&phien.bam).expect("đăng xuất"));
        let (mut lenh, dong) = nhan.try_recv().expect("tiến trình khôi phục");
        for s in dong {
            s.expect("đọc kết quả");
        }
        assert!(lenh.wait().expect("chờ khôi phục").success());
        assert!(state.kho_web.xac_thuc_phien(&token_khach).expect("phiên khách").is_none());
        assert!(state.kho_web.xac_thuc_phien(&token_admin).expect("phiên quản trị").is_none());
    }

    #[tokio::test]
    async fn dang_xuat_phai_cho_khoi_phuc_ghi_xong_kho_phien() {
        use std::io::BufRead;
        use std::process::{Command, Stdio};
        use std::sync::mpsc::{self, RecvTimeoutError};
        use std::time::Duration;

        const GOC: &str = "W2A_THU_KHOI_PHUC_GOC";
        if let Some(goc) = std::env::var_os(GOC) {
            let state = AppState::moi(crate::cau_hinh::CauHinh::tu_tra_cuu(|ten| {
                (ten == "WEB2API_DATA").then(|| goc.to_string_lossy().into_owned())
            })).expect("trạng thái khôi phục");
            kho_web::THU_KHOA_PHIEN.set(Some(Box::new(|_| {
                println!("Khôi phục đã lọc phiên");
                std::io::stdout().flush().expect("báo đã lọc");
                let mut dong = String::new();
                assert_ne!(std::io::stdin().read_line(&mut dong).expect("chờ ghi"), 0);
            })));
            let (ma, _, loi) = goi(&state, &["tat-2fa"]).await;
            assert_eq!(ma, 0, "{loi}");
            return;
        }

        let (tam, state) = may();
        let admin = them(&state, "quantri", "admin", true).await;
        let khach = them(&state, "khach", "user", true).await;
        let (_, token_admin) = state.kho_web.tao_phien(&admin).expect("phiên quản trị");
        let (phien, token_khach) = state.kho_web.tao_phien(&khach).expect("phiên khách");
        let mut lenh = Command::new(std::env::current_exe().expect("tệp chạy"))
            .arg("--exact")
            .arg(std::thread::current().name().expect("tên bài thử"))
            .arg("--nocapture")
            .env(GOC, &tam.0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn().expect("chạy khôi phục");
        let ra = std::io::BufReader::new(lenh.stdout.take().expect("đầu ra"));
        let mut dong = ra.lines();
        assert!(dong.any(|s| s.expect("đọc").contains("Khôi phục đã lọc phiên")));

        let (bat_dau, cho_bat_dau) = mpsc::channel();
        let (xong, cho_xong) = mpsc::channel();
        let may_chu = state.clone();
        let dang_xuat = std::thread::spawn(move || {
            bat_dau.send(()).expect("báo đăng xuất");
            let kq = may_chu.kho_web.thu_hoi_phien(&phien.bam).expect("đăng xuất");
            xong.send(kq).expect("báo kết quả");
        });
        cho_bat_dau.recv().expect("chờ đăng xuất");
        let truoc_khi_ghi = cho_xong.recv_timeout(Duration::from_millis(300));
        writeln!(lenh.stdin.take().expect("đầu vào"), "ghi").expect("cho khôi phục ghi");
        for s in dong {
            s.expect("đọc kết quả");
        }
        assert!(lenh.wait().expect("chờ khôi phục").success());
        dang_xuat.join().expect("chờ đăng xuất");
        assert_eq!(truoc_khi_ghi, Err(RecvTimeoutError::Timeout), "đăng xuất phải chờ khoá");
        assert!(cho_xong.recv().expect("kết quả đăng xuất"));
        assert!(state.kho_web.xac_thuc_phien(&token_khach).expect("phiên khách").is_none());
        assert!(state.kho_web.xac_thuc_phien(&token_admin).expect("phiên quản trị").is_none());
    }

    struct HongGhi;
    impl Write for HongGhi {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("đường ống đóng"))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn khong_in_duoc_mat_khau_thi_ma_1() {
        let (tam, state) = may();
        let id = them(&state, "quantri", "admin", true).await;
        let nd = state.kho_web.tim_id(&id).expect("đọc").expect("có");
        let (_, token) = state.kho_web.tao_phien(&nd.id).expect("phiên");
        let mut loi = Vec::new();
        let ma = chay(&state, &["dat-lai-mat-khau".to_string()], &mut HongGhi, &mut loi).await;
        assert_eq!(ma, 1, "{}", String::from_utf8_lossy(&loi));
        // Đầu ra đóng không được chặn thu hồi phiên và ghi nhật ký khôi phục.
        assert!(state.kho_web.xac_thuc_phien(&token).expect("phiên").is_none(), "phiên cũ phải bị thu hồi");
        assert!(nhat_ky(&tam).contains("đặt lại mật khẩu quản trị"), "phải ghi nhật ký khôi phục");
    }

    #[test]
    fn tran_hien_thi_cua_admin_trung_tran_xet_quyen() {
        let u = NguoiDung::moi("quantri".into(), "admin".into(), "bam-gia".into(), vec!["chat".into()]);
        assert_eq!(u.pham_vi_toi_da_hien_thi(), u.tran_pham_vi());
        assert_eq!(u.sach()["pham_vi_toi_da"], serde_json::json!(["*"]));
    }

    #[tokio::test]
    async fn kho_phien_hong_bao_loi_kho_chu_khong_bao_phien_khong_hop_le() {
        let (tam, state) = may();
        std::fs::write(tam.0.join("phien_web.json"), b"{hong").expect("ghi hỏng");
        let loi = state
            .kho_web
            .xac_thuc_phien(&kho_web::sinh_token())
            .err()
            .expect("kho hỏng phải báo lỗi kho");
        assert_eq!(loi.code.as_deref(), Some("session_store_unreadable"));
    }

    #[tokio::test]
    async fn api_toi_voi_cookie_da_dang_nhap_bao_503_khi_kho_phien_hong() {
        use axum::body::{Body, to_bytes};
        use axum::extract::ConnectInfo;
        use axum::http::{Request, StatusCode, header};
        use std::net::{Ipv4Addr, SocketAddr};
        use tower::ServiceExt;

        let (tam, state) = may();
        them(&state, "khach", "user", true).await;
        let app = crate::tao_router(state);
        let yeu_cau = |duong: &str| {
            Request::builder()
                .uri(duong)
                .header(header::HOST, "testserver")
                .extension(ConnectInfo(SocketAddr::from((Ipv4Addr::LOCALHOST, 12345))))
        };
        let dang_nhap = yeu_cau("/api/dang-nhap")
            .method("POST")
            .header(header::ORIGIN, "http://testserver")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::json!({
                "ten_dang_nhap": "khach",
                "mat_khau": "mat-khau-cu-dai-du-12",
            }).to_string())).expect("yêu cầu đăng nhập");
        let tra = app.clone().oneshot(dang_nhap).await.expect("đăng nhập");
        assert_eq!(tra.status(), StatusCode::OK);
        let cookie = tra.headers().get_all(header::SET_COOKIE).iter()
            .map(|v| v.to_str().expect("cookie").split(';').next().expect("giá trị cookie"))
            .collect::<Vec<_>>().join("; ");
        assert!(!cookie.is_empty());
        let toi = || yeu_cau("/api/toi")
            .header(header::COOKIE, &cookie)
            .body(Body::empty()).expect("yêu cầu thông tin");
        let tra = app.clone().oneshot(toi()).await.expect("phiên còn tốt");
        assert_eq!(tra.status(), StatusCode::OK);

        std::fs::write(tam.0.join("phien_web.json"), b"{hong").expect("ghi hỏng");
        let tra = app.oneshot(toi()).await.expect("kho phiên hỏng");
        assert_eq!(tra.status(), StatusCode::SERVICE_UNAVAILABLE);
        let raw = to_bytes(tra.into_body(), 65536).await.expect("đọc lỗi");
        let loi: Value = serde_json::from_slice(&raw).expect("lỗi JSON");
        assert_eq!(loi["error"]["code"], "session_store_unreadable");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn ghi_phien_bao_loi_khi_khong_mo_duoc_thu_muc_de_dong_bo() {
        use std::os::unix::fs::PermissionsExt;

        let (tam, state) = may();
        let id = them(&state, "khach", "user", true).await;
        let (phien, _) = state.kho_web.tao_phien(&id).expect("tạo phiên");
        let quyen = std::fs::metadata(&tam.0).expect("thư mục").permissions();
        std::fs::set_permissions(&tam.0, std::fs::Permissions::from_mode(0o300)).expect("đặt quyền");
        let mo = std::fs::File::open(&tam.0);
        let kq = state.kho_web.thu_hoi_phien(&phien.bam);
        std::fs::set_permissions(&tam.0, quyen).expect("trả quyền");
        // Tiến trình có đặc quyền vẫn mở được thư mục.
        if mo.is_ok() {
            return;
        }
        assert_eq!(mo.expect_err("không mở được").kind(), std::io::ErrorKind::PermissionDenied);
        let loi = kq.expect_err("không đồng bộ được phải báo lỗi");
        assert_eq!(loi.code.as_deref(), Some("session_store_unreadable"));
        let raw = std::fs::read(tam.0.join("phien_web.json")).expect("đọc lại");
        let kho: Value = serde_json::from_slice(&raw).expect("kho phiên");
        assert_eq!(kho["phien"], serde_json::json!([]), "đã đổi tên trước khi lỗi đồng bộ");
    }

    #[tokio::test]
    async fn ma_thiet_lap_rong_duoc_tao_lai() {
        let (tam, state) = may();
        std::fs::write(tam.0.join("ma_thiet_lap"), b"").expect("ghi rỗng");
        state.kho_web.khoi_tao_thiet_lap().expect("khởi tạo lại");
        let ma = state.kho_web.doc_ma_thiet_lap().expect("đọc").expect("phải có mã mới");
        assert!(!ma.is_empty());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn tao_ma_thiet_lap_lan_dau_phai_dong_bo_thu_muc() {
        use std::os::unix::fs::PermissionsExt;

        let (tam, state) = may();
        state.kho_web.xoa_ma_thiet_lap().expect("xoá mã cũ");
        let quyen = std::fs::metadata(&tam.0).expect("thư mục").permissions();
        std::fs::set_permissions(&tam.0, std::fs::Permissions::from_mode(0o300)).expect("đặt quyền");
        let mo = std::fs::File::open(&tam.0);
        let kq = state.kho_web.khoi_tao_thiet_lap();
        std::fs::set_permissions(&tam.0, quyen).expect("trả quyền");
        if mo.is_ok() {
            return;
        }
        assert_eq!(mo.expect_err("không mở được").kind(), std::io::ErrorKind::PermissionDenied);
        assert!(kq.is_err(), "không đồng bộ được thư mục phải báo lỗi");
        let ma = state.kho_web.doc_ma_thiet_lap().expect("đọc").expect("đã đổi tên tệp");
        state.kho_web.khoi_tao_thiet_lap().expect("khởi tạo lại");
        assert!(state.kho_web.doc_ma_thiet_lap().expect("đọc lại").as_deref() == Some(ma.as_str()));
    }

    #[tokio::test]
    async fn phien_cua_tai_khoan_tat_hoac_da_xoa_khong_con_hieu_luc() {
        let (_tam, state) = may();
        let id_tat = them(&state, "khach1", "user", true).await;
        let (_, token_tat) = state.kho_web.tao_phien(&id_tat).expect("phiên");
        state.kho_web.sua_nguoi_dung(&id_tat, None, Some(false), None).expect("tắt");
        assert!(state.kho_web.xac_thuc_phien(&token_tat).expect("phiên").is_none());

        let id_xoa = them(&state, "khach2", "user", true).await;
        let (_, token_xoa) = state.kho_web.tao_phien(&id_xoa).expect("phiên");
        state.kho_web.xoa_nguoi_dung(&id_xoa).expect("xoá");
        assert!(state.kho_web.xac_thuc_phien(&token_xoa).expect("phiên").is_none());
    }

    #[test]
    fn bi_mat_2fa_cho_xac_nhan_het_han_sau_muoi_phut() {
        assert!(kho_web::cho_2fa_con_han(1_000.0, 1_600));
        assert!(!kho_web::cho_2fa_con_han(1_000.0, 1_601));
        assert!(!kho_web::cho_2fa_con_han(2_000.0, 1_000));
    }

    #[tokio::test]
    async fn xac_nhan_2fa_het_han_tu_choi_ma_dung_va_xoa_ban_ghi_cho() {
        let (tam, state) = may();
        let id = them(&state, "khach", "user", true).await;
        let (bi_mat, _) = state.kho_web.bat_dau_2fa(&id, "khach").expect("bắt đầu");
        let p = tam.0.join(format!("bi_mat/2fa/u_{id}.json"));
        let doc = || serde_json::from_slice::<Value>(&std::fs::read(&p).expect("đọc 2FA")).expect("kho 2FA");
        let mut dl = doc();
        assert!(dl["cho_xac_nhan"].is_object());
        dl["cho_xac_nhan"]["tao_luc"] = Value::from(crate::thoi_gian::unix_now_secs() - 601);
        std::fs::write(&p, serde_json::to_vec(&dl).expect("mã hoá JSON")).expect("lùi thời điểm");
        let ma = kho_web::sinh_totp_hien_tai(&bi_mat, crate::thoi_gian::unix_now_secs()).expect("mã");
        assert!(state.kho_web.xac_nhan_2fa(&id, &ma).expect("xác nhận").is_none());
        assert_eq!(state.kho_web.trang_thai_2fa(&id).expect("trạng thái"), (false, 0));
        assert!(doc()["cho_xac_nhan"].is_null(), "phải xoá bản ghi chờ trên đĩa");
    }

    #[tokio::test]
    async fn thong_ke_phien_bao_loi_va_giu_so_da_dem() {
        let (tam, state) = may();
        let thu_muc = tam.0.join("bi_mat/phien/mod-gia");
        std::fs::create_dir_all(&thu_muc).expect("tạo thư mục phiên");
        std::fs::write(thu_muc.join("tot.json"), br#"{"trang_thai":"can_dang_nhap"}"#).expect("ghi phiên tốt");
        std::fs::write(thu_muc.join("hong.json"), b"khong-phai-json").expect("ghi phiên hỏng");
        let kq = crate::kho_module::thong_ke_phien(&state.cau_hinh, &crate::crypto::BoGiaiMaKhoaThat);
        assert_eq!((&kq["tong"], &kq["can_dang_nhap"], &kq["loi"]), (&serde_json::json!(1), &serde_json::json!(1), &serde_json::json!("khoa_hong")), "{kq}");

        // Gốc kho phiên không liệt kê được: báo lỗi, không giả lập «không có phiên».
        std::fs::remove_dir_all(tam.0.join("bi_mat/phien")).expect("xoá thư mục phiên");
        std::fs::write(tam.0.join("bi_mat/phien"), b"x").expect("ghi tệp thay thư mục");
        let kq = crate::kho_module::thong_ke_phien(&state.cau_hinh, &crate::crypto::BoGiaiMaKhoaThat);
        assert_eq!(kq["loi"], "khong_doc_duoc", "{kq}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn thong_ke_phien_bao_rieng_loi_duyet_va_loi_tep() {
        use std::os::unix::ffi::OsStrExt;

        let (tam, state) = may();
        let goc = tam.0.join("bi_mat/phien");
        let thu_muc = goc.join("mod-gia");
        std::fs::create_dir_all(&thu_muc).expect("tạo thư mục phiên");
        std::fs::write(thu_muc.join("tot.json"), br#"{"trang_thai":"can_dang_nhap"}"#).expect("phiên tốt");
        std::fs::write(thu_muc.join("hong.json"), b"noi-dung-rieng-gia").expect("phiên hỏng");
        std::fs::create_dir(goc.join(std::ffi::OsStr::from_bytes(b"mod-\xff"))).expect("tên không đọc được");
        let kq = crate::kho_module::thong_ke_phien(&state.cau_hinh, &crate::crypto::BoGiaiMaKhoaThat);
        assert_eq!(kq["tong"], 1);
        assert_eq!(kq["can_dang_nhap"], 1);
        assert_eq!(kq["loi"], "khong_doc_duoc");
        assert_eq!(kq["chi_tiet"], "Lỗi duyệt kho phiên: 1. Tệp phiên không đọc được: 1.");
        assert!(!kq.to_string().contains("noi-dung-rieng-gia"));
    }

    /// Không có đường web tương đương: ngoài điểm vào nhị phân, không mã nào của máy chủ gọi tới mô-đun này.
    #[test]
    fn khong_co_duong_web_goi_toi() {
        fn quet(d: &std::path::Path, thay: &mut Vec<String>) {
            for e in std::fs::read_dir(d).expect("đọc").flatten() {
                let p = e.path();
                if p.is_dir() {
                    quet(&p, thay);
                } else if p.extension().is_some_and(|x| x == "rs")
                    && std::fs::read_to_string(&p).expect("đọc").contains("khoi_phuc_quan_tri")
                {
                    thay.push(p.file_name().expect("tên").to_string_lossy().into_owned());
                }
            }
        }
        let mut thay = Vec::new();
        quet(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut thay);
        thay.sort();
        assert_eq!(thay, ["khoi_phuc_quan_tri.rs", "lib.rs", "main.rs"]);
    }

    #[test]
    fn phan_tich_tham_so() {
        let s = |v: &[&str]| v.iter().map(|x| (*x).to_string()).collect::<Vec<_>>();
        assert_eq!(phan_tich(&s(&["tat-2fa", "--ten", "x"])), Ok(Lenh::Tat2Fa { ten: Some("x".into()) }));
        assert_eq!(
            phan_tich(&s(&["dat-lai-mat-khau", "--mat-khau-stdin"])),
            Ok(Lenh::DatLaiMatKhau { ten: None, mat_khau_stdin: true })
        );
        assert!(phan_tich(&s(&["dat-lai-mat-khau", "--mat-khau", "x"])).is_err(), "mật khẩu không đi qua đối số");
        assert!(phan_tich(&s(&["tat-2fa", "--mat-khau", "x"])).is_err(), "tắt 2FA không nhận mật khẩu");
        assert!(phan_tich(&s(&["dat-lai-mat-khau", "--ten"])).is_err(), "thiếu giá trị");
        assert!(phan_tich(&s(&["xoa-het"])).is_err());
        let e = phan_tich(&s(&["dat-lai-mat-khau", "--ten", "quantri", "MatKhauGoNham-123"])).expect_err("thừa đối số");
        assert!(!e.contains("MatKhauGoNham"), "không in lại đối số có thể là mật khẩu: {e}");
        assert!(phan_tich(&[]).is_err());
    }
}
