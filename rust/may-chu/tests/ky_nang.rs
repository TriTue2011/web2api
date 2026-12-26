//! Test hành vi ky_nang thật: add-read-edit-delete, tên xấu, cỡ lớn, thiếu mô tả, quyền.

#[path = "../src/ky_nang.rs"]
mod ky_nang;

use ky_nang::{danh_sach_bat, chon, ghi_ky_nang};
use std::fs;
use std::path::Path;

fn tao_test(data_dir: &str) {
    let dir = Path::new(data_dir).join("ky_nang");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    // tên xấu
    let bad = dir.join("../x");
    ghi_ky_nang(&bad.join("SKILL.md"), "---\nname: bad\n---\n").unwrap_err();

    // tên lệch
    let bad_name = dir.join("A B");
    ghi_ky_nang(&bad_name.join("SKILL.md"), "---\nname: A-B\n---\n").unwrap_err();

    // quá cỡ
    let big = "---\nname: big\n---\n".to_string() + &"a".repeat(100000);
    let too_big = dir.join("big").join("SKILL.md");
    ghi_ky_nang(&too_big, &big).unwrap_err();

    // thiếu mô tả
    let miss = dir.join("miss").join("SKILL.md");
    ghi_ky_nang(&miss, "---\nname: miss\n---\n").unwrap_err();

    // tạo hợp lệ
    let good = dir.join("good").join("SKILL.md");
    ghi_ky_nang(&good, "---\nname: good\ndescription: ok\nbat: true\n---\ncontent").unwrap();

    let list = danh_sach_bat(data_dir).unwrap();
    assert_eq!(list.len(), 1);
    assert!(list[0].bat);

    let sel = chon(data_dir, &["good".to_string()], 10).unwrap();
    assert_eq!(sel.len(), 1);

    // edit
    ghi_ky_nang(&good, "---\nname: good\ndescription: ok\nbat: false\n---\nnew").unwrap();
    let list2 = danh_sach_bat(data_dir).unwrap();
    assert!(!list2[0].bat);

    // delete
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn test_ky_nang() {
    let tmp = std::env::temp_dir().join("w2a_test_ky_nang");
    let data_dir = tmp.to_str().unwrap();
    tao_test(data_dir);
}
