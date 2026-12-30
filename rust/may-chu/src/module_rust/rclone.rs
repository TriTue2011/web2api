//! rclone — kho lưu trữ đám mây (Drive, S3/R2, OneDrive, WebDAV…) qua dịch vụ phụ `dich-vu/rclone` (bản Rust của
//! `modules/rclone`). Khoá của các kho nằm ở dịch vụ phụ, không qua đây.
//!
//! Khác bản Python, có chủ ý:
//! - chưa bật «ghi_bat» thì không khai các thiết bị ghi, xoá, cấu hình, thay vì khai rồi luôn báo lỗi;
//! - mỗi hành động có lược đồ tham số, khoá và mật khẩu không vào nhật ký; việc cấu hình kho chỉ dành cho quản trị;
//! - thư mục tải lên không được chứa hay nằm trong thư mục dữ liệu của máy chủ (nơi có mọi khoá).

use std::collections::BTreeMap;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::Method;
use serde_json::{Map, Value, json};
use tokio::io::AsyncReadExt;
use tokio::sync::{Mutex, Semaphore};

use super::dich_vu_phu::{DichVuPhu, cach_goi_noi_bo};
use super::{BoiCanh, BoxFuture, ModuleRust, sach};
use crate::quan_tri::thiet_bi::NguonThucThe;
use crate::thoi_gian::{ghi_iso_utc_secs, unix_now_secs};

const DICH_VU_MAC_DINH: &str = "http://127.0.0.1:8702";
/// Dịch vụ phụ cũng dừng ở mức này.
const TRAN_TEP: usize = 25 * 1024 * 1024;
/// Lệnh truyền tệp dài nhất của dịch vụ phụ là 600 giây.
const HET_GIO: Duration = Duration::from_secs(650);
/// Mỗi lượt hỏi trạng thái là hai lần chạy rclone ở dịch vụ phụ.
const CHU_KY_TRANG_THAI: Duration = Duration::from_secs(60);

/// Tham số chữ của một hành động: (tên, bắt buộc, bí mật, dài nhất, mô tả).
type ThamSo = (&'static str, bool, bool, usize, &'static str);

struct HanhDong {
    ten: &'static str,
    mo_ta: &'static str,
    chi_quan_tri: bool,
    tham_so: &'static [ThamSo],
}

const fn hd(ten: &'static str, mo_ta: &'static str, tham_so: &'static [ThamSo]) -> HanhDong {
    HanhDong { ten, mo_ta, chi_quan_tri: false, tham_so }
}

const fn hd_qt(ten: &'static str, mo_ta: &'static str, tham_so: &'static [ThamSo]) -> HanhDong {
    HanhDong { ten, mo_ta, chi_quan_tri: true, tham_so }
}

const DUONG_DAN: ThamSo = ("duong_dan", true, false, 1000, "Đường dẫn dạng kho:thư-mục/tệp");
const TEN_KHO: ThamSo = ("ten", true, false, 64, "Tên kho lưu trữ");

/// Bốn thiết bị, mỗi thiết bị đúng một mức rủi ro: (mã, tên, mức, hành động). Tên hành động trùng tên lệnh của dịch vụ phụ.
const THIET_BI: [(&str, &str, &str, &[HanhDong]); 4] = [
    ("doc", "Kho đám mây: xem và tải về", "doc", &[
        hd("remotes", "Liệt kê các kho đã nối", &[]),
        hd("liet_ke", "Liệt kê tệp trong một thư mục", &[DUONG_DAN]),
        hd("doc_chu", "Đọc nội dung một tệp văn bản", &[DUONG_DAN]),
        hd("tai_ve", "Tải một tệp về, tối đa 25 MB", &[DUONG_DAN]),
        hd("kiem_tra", "Thử nối một kho và xem dung lượng", &[TEN_KHO]),
        hd_qt("config_xem", "Xem cấu hình các kho, đã che khoá", &[]),
        hd_qt("drive_start", "Lấy đường dẫn đăng nhập Google Drive", &[
            ("client_id", true, false, 200, "Client ID của ứng dụng Google"),
            ("scope", false, false, 100, "Quyền xin cấp, để trống là toàn bộ Drive"),
        ]),
    ]),
    ("ghi", "Kho đám mây: tải lên và chuyển tệp", "ghi", &[
        hd("gui_len", "Tải một tệp trong thư mục tải lên của máy chủ lên kho", &[
            ("duong_dan_tep", true, false, 1000, "Tên hoặc đường dẫn tệp trong thư mục tải lên"),
            ("thu_muc", true, false, 1000, "Nơi nhận dạng kho:thư-mục"),
            ("ten", false, false, 200, "Tên mới của tệp, để trống là giữ tên cũ"),
        ]),
        hd("chuyen_tep", "Đổi tên hoặc chuyển tệp trong cùng một kho", &[
            ("nguon", true, false, 1000, "Tệp nguồn dạng kho:đường-dẫn"),
            ("dich", true, false, 1000, "Tệp đích dạng kho:đường-dẫn"),
        ]),
    ]),
    ("xoa", "Kho đám mây: xoá", "nguy_hiem", &[
        hd("xoa", "Xoá một tệp trên kho", &[DUONG_DAN]),
        hd_qt("xoa_remote", "Bỏ một kho khỏi cấu hình, tệp trên kho vẫn còn", &[TEN_KHO]),
    ]),
    ("cau_hinh", "Kho đám mây: cấu hình", "nguy_hiem", &[
        hd_qt("them_remote", "Thêm một kho", &[TEN_KHO, ("loai", true, false, 20, "Loại kho: drive, s3, webdav, onedrive…")]),
        hd_qt("config_ghi", "Thay toàn bộ cấu hình rclone", &[("noi_dung", true, true, 200_000, "Nội dung tệp rclone.conf")]),
        hd_qt("drive_exchange", "Hoàn tất đăng nhập Google Drive", &[
            TEN_KHO,
            ("client_id", true, false, 200, "Client ID của ứng dụng Google"),
            ("client_secret", true, true, 200, "Client secret của ứng dụng Google"),
            ("redirect_url", true, true, 4000, "Địa chỉ trình duyệt dừng lại sau khi đồng ý"),
            ("scope", false, false, 100, "Quyền đã xin"),
            ("root_folder_id", false, false, 200, "Chỉ dùng một thư mục: mã thư mục"),
        ]),
        hd_qt("luu_khoa_json", "Lưu khoá tài khoản dịch vụ Google", &[
            TEN_KHO,
            ("noi_dung", true, true, 20_000, "Nội dung tệp khoá JSON"),
        ]),
    ]),
];

struct Rclone {
    id: String,
    tien_to: String,
    dich_vu: DichVuPhu,
    ghi: bool,
    thu_muc_len: Option<PathBuf>,
    /// Mỗi lượt có thể giữ 25 MB trong RAM.
    cho: Semaphore,
    dem: Mutex<Option<(Instant, Result<usize, String>)>>,
}

pub(super) fn dung(bc: &BoiCanh<'_>) -> Result<Arc<dyn ModuleRust>, String> {
    let dich_vu = DichVuPhu::doc(bc, "dich_vu_url", DICH_VU_MAC_DINH, "khoa_dich_vu")?;
    let len = bc.chu("thu_muc_len");
    let thu_muc_len = if len.is_empty() { None } else { Some(doc_thu_muc_len(len, &bc.thu_muc)?) };
    Ok(Arc::new(Rclone {
        id: bc.id.into(),
        tien_to: bc.tien_to.into(),
        dich_vu: dich_vu.ok_or("Chưa nhập khoá dịch vụ rclone (khoa_dich_vu).")?,
        ghi: bc.dung("ghi_bat", false)?,
        thu_muc_len,
        cho: Semaphore::new(4),
        dem: Mutex::default(),
    }))
}

/// `rieng` là `<dữ liệu>/du_lieu/<id>` và có thể chưa tồn tại; thư mục dữ liệu của máy chủ thì luôn có.
fn doc_thu_muc_len(s: &str, rieng: &Path) -> Result<PathBuf, String> {
    let p = Path::new(s);
    let that = p.canonicalize().ok().filter(|t| p.is_absolute() && t.is_dir());
    let that = that.ok_or("Thư mục tải lên (thu_muc_len) phải là đường dẫn đầy đủ của một thư mục có sẵn trên máy chủ.")?;
    let du_lieu = rieng.ancestors().nth(2).and_then(|d| d.canonicalize().ok()).ok_or("Không đọc được thư mục dữ liệu của máy chủ.")?;
    if that.starts_with(&du_lieu) || du_lieu.starts_with(&that) {
        return Err("Thư mục tải lên trùng hoặc chứa thư mục dữ liệu của web2api, nơi có các khoá; chọn thư mục khác.".into());
    }
    Ok(that)
}

/// Kiểm và đọc cùng một tệp đã mở, kể cả khi đường dẫn vừa bị thay.
async fn doc_tep_len(goc: &Path, tep: &Path) -> Result<Vec<u8>, String> {
    let khong_thay = "Không thấy tệp này trong thư mục tải lên.";
    let khong_doc = "Máy chủ không đọc được tệp này.";
    // Kiểm trước khi mở: mở một FIFO sẽ chờ mãi người ghi.
    if !tokio::fs::metadata(tep).await.is_ok_and(|m| m.is_file()) {
        return Err(khong_thay.into());
    }
    let f = tokio::fs::File::open(tep).await.map_err(|_| khong_doc)?;
    let that = tokio::fs::read_link(format!("/proc/self/fd/{}", f.as_raw_fd())).await.map_err(|_| khong_thay)?;
    if !that.starts_with(goc) {
        return Err(khong_thay.into());
    }
    let co = f.metadata().await.ok().filter(std::fs::Metadata::is_file).ok_or(khong_thay)?.len();
    if co > TRAN_TEP as u64 {
        return Err("Tệp lớn hơn 25 MB.".into());
    }
    let mut than = Vec::with_capacity(co as usize);
    f.take(TRAN_TEP as u64 + 1).read_to_end(&mut than).await.map_err(|_| khong_doc)?;
    if than.len() > TRAN_TEP {
        return Err("Tệp lớn hơn 25 MB.".into());
    }
    Ok(than)
}

impl HanhDong {
    fn khai(&self, muc: &str) -> Value {
        let (mut thuoc_tinh, mut bat_buoc) = (Map::new(), Vec::new());
        for (ten, bb, bi_mat, dai, mo_ta) in self.tham_so {
            let mut o = json!({"type": "string", "maxLength": dai, "description": mo_ta});
            if *bb {
                bat_buoc.push(*ten);
                o["minLength"] = json!(1);
            }
            if *bi_mat {
                o["bi_mat"] = json!(true);
            }
            thuoc_tinh.insert((*ten).into(), o);
        }
        // Tham số của kho mang khoá và mỗi loại kho một khác: dịch vụ phụ kiểm theo loại.
        if self.ten == "them_remote" {
            thuoc_tinh.insert("tham_so".into(), json!({"type": "object", "bi_mat": true, "description": "Khoá và tuỳ chọn của kho"}));
        }
        let mut ra = json!({"hanh_dong": self.ten, "mo_ta": self.mo_ta, "rui_ro": muc, "tham_so": {
            "type": "object", "required": bat_buoc, "additionalProperties": false, "properties": thuoc_tinh}});
        if self.chi_quan_tri {
            ra["chi_quan_tri"] = json!(true);
        }
        ra
    }
}

impl Rclone {
    async fn lenh(&self, lenh: &str, tham_so: Value, het_gio: Duration) -> Result<Value, String> {
        self.dich_vu.lenh("/lenh", &json!({"lenh": lenh, "tham_so": tham_so}), cach_goi_noi_bo(het_gio, 8 * 1024 * 1024)).await
    }

    /// Số kho đã nối. Hỏi thật ở dịch vụ phụ, kiểm luôn được khoá và tệp chạy rclone.
    async fn hoi(&self, het_gio: Duration) -> Result<usize, String> {
        self.lenh("trang_thai", json!({}), het_gio).await.map(|v| v["remotes"].as_array().map_or(0, Vec::len))
    }

    async fn so_kho(&self) -> Result<usize, String> {
        let mut dem = self.dem.lock().await;
        if let Some((luc, kq)) = &*dem
            && luc.elapsed() < CHU_KY_TRANG_THAI
        {
            return kq.clone();
        }
        // Lõi chờ mỗi nguồn thiết bị 5 giây.
        let kq = self.hoi(Duration::from_secs(4)).await;
        *dem = Some((Instant::now(), kq.clone()));
        kq
    }

    async fn tai_ve(&self, tham_so: Value) -> Result<Value, String> {
        let v = self.lenh("tai_ve", tham_so, HET_GIO).await?;
        let id = v["id_tep"].as_str().filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric()));
        let id = id.ok_or("Dịch vụ phụ không trả mã tệp.")?;
        let cach = cach_goi_noi_bo(HET_GIO, TRAN_TEP);
        let tep = self.dich_vu.goi_tho(Method::GET, &format!("/tep-xuong/{id}"), cach, |yc| yc).await?.than;
        Ok(json!({"ok": true, "ten": sach(v["ten"].as_str().unwrap_or(""), 255), "co": tep.len(), "du_lieu_b64": STANDARD.encode(tep)}))
    }

    async fn gui_len(&self, tham_so: &Map<String, Value>) -> Result<Value, String> {
        let chu = |k: &str| tham_so.get(k).and_then(Value::as_str).map_or("", str::trim);
        let goc = self.thu_muc_len.as_ref().ok_or("Chưa khai thư mục tải lên (thu_muc_len) trong cấu hình.")?;
        // Sau khi đi hết liên kết, tệp vẫn phải nằm trong thư mục đã khai. Sai thế nào cũng một câu, không nói tệp có tồn tại không.
        let khong_thay = "Không thấy tệp này trong thư mục tải lên.";
        let tep = tokio::fs::canonicalize(goc.join(chu("duong_dan_tep"))).await.map_err(|_| khong_thay)?;
        if !tep.starts_with(goc) {
            return Err(khong_thay.into());
        }
        let than = doc_tep_len(goc, &tep).await?;
        let ten = Some(chu("ten")).filter(|t| !t.is_empty()).or(tep.file_name().and_then(|t| t.to_str())).ok_or("Tên tệp không đọc được.")?;
        let v = self.dich_vu.goi_tho(Method::POST, "/tep-len", cach_goi_noi_bo(HET_GIO, 64 * 1024), |yc| yc.body(than)).await?.json();
        let id = v["id_tep"].as_str().ok_or("Dịch vụ phụ không trả mã tệp.")?;
        self.lenh("gui_len", json!({"id_tep": id, "thu_muc": chu("thu_muc"), "ten": ten}), HET_GIO).await
    }

    fn ma(&self, tb: &str) -> String {
        format!("{}.{tb}", self.tien_to)
    }

    fn thiet_bi_dang_co(&self) -> impl Iterator<Item = &'static (&'static str, &'static str, &'static str, &'static [HanhDong])> {
        let ghi = self.ghi;
        THIET_BI.iter().filter(move |(_, _, muc, _)| ghi || *muc == "doc")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn tu_choi_tep_bi_thay_sau_khi_kiem_duong_dan() {
        use std::fs;
        use std::os::unix::fs::symlink;

        let tam = std::env::temp_dir().join(format!("w2a-rclone-thu-{}", std::process::id()));
        fs::create_dir(&tam).expect("thư mục thử");
        let goc = tam.join("len");
        fs::create_dir(&goc).expect("thư mục tải lên");
        let goc = goc.canonicalize().expect("đường dẫn thật");
        let tep = goc.join("a");
        let ngoai = tam.join("ngoai");
        fs::write(&tep, b"trong").expect("ghi tệp");
        fs::write(&ngoai, b"ngoai").expect("ghi tệp ngoài");
        let da_kiem = tep.canonicalize().expect("kiểm đường dẫn");
        assert!(da_kiem.starts_with(&goc));
        assert_eq!(doc_tep_len(&goc, &da_kiem).await.expect("đọc tệp"), b"trong");
        fs::remove_file(&tep).expect("bỏ tệp");
        symlink(&ngoai, &tep).expect("thay bằng liên kết");
        let loi = doc_tep_len(&goc, &da_kiem).await.expect_err("không đọc tệp ngoài");
        assert_eq!(loi, "Không thấy tệp này trong thư mục tải lên.");
        fs::remove_file(&tep).expect("bỏ liên kết");
        fs::File::create(&tep).expect("tạo tệp").set_len(TRAN_TEP as u64 + 1).expect("tăng kích thước");
        assert_eq!(doc_tep_len(&goc, &da_kiem).await.expect_err("quá trần"), "Tệp lớn hơn 25 MB.");
        fs::remove_dir_all(&tam).expect("dọn thư mục thử");
    }
}

impl ModuleRust for Rclone {
    fn kiem(&self) -> BoxFuture<'_, Result<Map<String, Value>, String>> {
        Box::pin(async move { self.hoi(Duration::from_secs(20)).await.map(|_| Map::new()) })
    }

    fn suc_khoe(&self) -> BoxFuture<'_, Value> {
        Box::pin(async move {
            match self.so_kho().await {
                Ok(n) => json!({"ok": true, "so_kho": n, "ghi_bat": self.ghi}),
                Err(e) => json!({"ok": false, "loi": e, "ghi_bat": self.ghi}),
            }
        })
    }

    fn thiet_bi(self: Arc<Self>) -> Option<Arc<dyn NguonThucThe>> {
        Some(self)
    }
}

impl NguonThucThe for Rclone {
    fn id(&self) -> &str {
        &self.id
    }

    fn tien_to(&self) -> &str {
        &self.tien_to
    }

    fn thuc_the(&self) -> BoxFuture<'_, Result<Vec<Value>, String>> {
        Box::pin(async move {
            Ok(self
                .thiet_bi_dang_co()
                .map(|(ma, ten, muc, ds)| {
                    let tn: Vec<Value> = ds.iter().map(|h| h.khai(muc)).collect();
                    json!({"id": self.ma(ma), "ten": ten, "loai": "luu_tru", "thuoc_tinh": {}, "rui_ro_mac_dinh": muc, "tinh_nang": tn})
                })
                .collect())
        })
    }

    fn trang_thai(&self, ids: Vec<String>) -> BoxFuture<'_, Result<BTreeMap<String, Value>, String>> {
        Box::pin(async move {
            let doc = self.ma("doc");
            if !ids.contains(&doc) {
                return Ok(BTreeMap::new());
            }
            let tt = match self.so_kho().await {
                Ok(n) => json!({"gia_tri": n, "don_vi": "kho đã nối", "luc": ghi_iso_utc_secs(unix_now_secs()), "hop_le": true}),
                Err(e) => json!({"gia_tri": null, "don_vi": null, "luc": null, "hop_le": false, "loi": e}),
            };
            Ok(BTreeMap::from([(doc, tt)]))
        })
    }

    fn thuc_hien(&self, id: String, hanh_dong: String, tham_so: Map<String, Value>) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move {
            let co = self.thiet_bi_dang_co().any(|(ma, _, _, ds)| self.ma(ma) == id && ds.iter().any(|h| h.ten == hanh_dong));
            if !co {
                return Ok(json!({"ok": false, "loi": "Thiết bị này không có hành động đó."}));
            }
            let _giu = self.cho.acquire().await.map_err(|_| "đã dừng")?;
            let kq = match hanh_dong.as_str() {
                "tai_ve" => self.tai_ve(Value::Object(tham_so)).await,
                "gui_len" => self.gui_len(&tham_so).await,
                ten => self.lenh(ten, Value::Object(tham_so), HET_GIO).await,
            };
            if matches!(hanh_dong.as_str(), "them_remote" | "xoa_remote" | "config_ghi" | "drive_exchange") {
                *self.dem.lock().await = None;
            }
            Ok(kq.unwrap_or_else(|e| json!({"ok": false, "loi": e})))
        })
    }
}
