//! Kho kỹ năng w2a: SKILL.md lưu trong data_dir/ky_nang/<ten>/SKILL.md.
//! Header cố định dạng khóa:giá trị, không YAML. Chỉ chữ, không chạy code hay net.

use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use anyhow::Result as AnyResult;

#[derive(Debug)]
pub struct KyNang {
    pub ten: String,
    pub mo_ta: String,
    pub bat: bool,
    pub noi_dung: String,
}

fn doc_header(noi_dung: &str) -> (String, String) {
    let parts: Vec<&str> = noi_dung.splitn(2, "---").collect();
    let header = if parts.len() >= 2 { parts[0].trim() } else { "" };
    let content = if parts.len() >= 2 { parts[1].trim() } else { "" };
    (header.to_string(), content.to_string())
}

fn lay_header(noi_dung: &str) -> Vec<(String, String)> {
    let mut res = vec![];
    for line in noi_dung.lines() {
        if line.trim().is_empty() { continue; }
        if let Some(pos) = line.find(':') {
            let key = line[..pos].trim().to_lowercase();
            let val = line[pos + 1..].trim().to_string();
            res.push((key, val));
        }
    }
    res
}

fn lay_bat(header: &str) -> bool {
    for (k, v) in lay_header(header) {
        if k == "bat" {
            let v = v.to_lowercase();
            return v == "true" || v == "1";
        }
    }
    false
}

fn lay_mota(header: &str) -> String {
    for (k, v) in lay_header(header) {
        if k == "description" {
            return v;
        }
    }
    "".to_string()
}

fn lay_name(header: &str) -> String {
    for (k, v) in lay_header(header) {
        if k == "name" {
            return v;
        }
    }
    "".to_string()
}

pub fn danh_sach_bat(data_dir: &str) -> AnyResult<Vec<KyNang>> {
    let mut skills = vec![];
    let ky_dir = Path::new(data_dir).join("ky_nang");
    if !ky_dir.exists() {
        return Ok(skills);
    }
    for entry in fs::read_dir(ky_dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            let ten = entry.file_name().to_string_lossy().to_string();
            if ten.starts_with('.') { continue; }
            let skill_path = path.join("SKILL.md");
            if skill_path.exists() {
                let noi_dung = fs::read_to_string(&skill_path)?;
                let (header, md) = doc_header(&noi_dung);
                let bat = lay_bat(&header);
                let mo_ta = lay_mota(&header);
                let name = lay_name(&header);
                if name != ten || mo_ta.is_empty() {
                    continue;
                }
                skills.push(KyNang {
                    ten,
                    mo_ta,
                    bat,
                    noi_dung: md,
                });
            }
        }
    }
    Ok(skills)
}

pub fn chon(data_dir: &str, cac_ten: &[String], tran_ky_tu: usize) -> AnyResult<Vec<String>> {
    let all = danh_sach_bat(data_dir)?;
    let mut res = vec![];
    for ten in cac_ten {
        let skill = all.iter().find(|s| s.ten == *ten);
        if let Some(s) = skill {
            if !s.bat {
                continue;
            }
            let cont = s.noi_dung.chars().take(tran_ky_tu).collect();
            res.push(cont);
        }
    }
    Ok(res)
}

pub(crate) fn ghi_ky_nang(path: &Path, noi_dung: &str) -> AnyResult<()> {
    let temp = path.with_extension("tmp");
    fs::write(&temp, noi_dung)?;
    #[cfg(unix)]
    fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o600))?;
    fs::rename(&temp, path)?;
    Ok(())
}
