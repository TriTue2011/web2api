"""Tạo mẫu tương thích bằng chính mã Python ghi kho của web2api."""

import asyncio
import base64
import os
from pathlib import Path

from app import khoa_khach, kho, nguoi_dung, phien_web, xac_thuc, xac_thuc_2fa


def test_tao_mau_kho_xac_thuc_rust(tmp_path, monkeypatch):
    goc = Path(__file__).resolve().parent.parent
    xuat = os.environ.get("W2A_TEST_XUAT_MAU_RUST")
    du_lieu = Path(xuat).resolve(strict=True) if xuat else tmp_path
    if xuat:
        assert du_lieu.is_relative_to(goc / ".pytest-tmp-rust-web")
        assert not any(du_lieu.iterdir())
    monkeypatch.setenv("WEB2API_DATA", str(du_lieu))
    monkeypatch.setenv("WEB2API_KHOA_CHINH", bytes(range(32)).hex())
    monkeypatch.delenv("WEB2API_KHOA_CHINH_TEP", raising=False)
    monkeypatch.delenv("WEB2API_ADMIN_KEY", raising=False)

    async def tao_nguoi_dung_mau():
        admin, _, _ = await nguoi_dung.tao_nguoi_dung("admin", "admin-mau", "MatKhauAdminMau-2026")
        an, _, _ = await nguoi_dung.tao_nguoi_dung("user", "an-mau", "MatKhauAnMau-2026")
        binh, _, _ = await nguoi_dung.tao_nguoi_dung("user", "binh-mau", "MatKhauBinhMau-2026")
        return admin, an, binh

    khoa_qt = xac_thuc.khoa_quan_tri()
    admin, an, binh = asyncio.run(tao_nguoi_dung_mau())
    phien, token = phien_web.tao_phien(an["id"])
    khoa_binh, khoa_tho_binh = khoa_khach.tao_khoa("Khoá mẫu của Bình", ["chat"], chu_id=binh["id"])
    khoa_ngay, khoa_tho_ngay = khoa_khach.tao_khoa(
        "Khoá mẫu hạn chỉ ghi ngày", ["chat"], chu_id=binh["id"], het_han="2030-01-01"
    )
    bi_mat, _ = xac_thuc_2fa.bat_dau_dang_ky(admin["id"], admin["ten_dang_nhap"])
    bi_mat_bytes = base64.b32decode(bi_mat + "=" * (-len(bi_mat) % 8))
    ok, cac_ma_khoi_phuc = xac_thuc_2fa.xac_nhan_dang_ky(admin["id"], xac_thuc_2fa.sinh_totp(bi_mat_bytes))
    assert ok and (du_lieu / "admin_key").read_bytes().startswith(b"W2A1")
    assert (du_lieu / "bi_mat" / "2fa" / f"u_{admin['id']}.json").read_bytes().startswith(b"W2A1")
    assert phien_web.xac_thuc_token(token)["nguoi_dung_id"] == an["id"]

    if xuat:
        # Các giá trị chỉ tồn tại trong thư mục kiểm thử tạm có quyền truy cập giới hạn.
        import json

        kho.ghi_nguyen_tu(du_lieu / "mau-test.json", json.dumps({
            "khoa_qt": khoa_qt, "khoa_khach": khoa_tho_binh, "khoa_khach_id": khoa_binh["id"],
            "khoa_khach_ngay": khoa_tho_ngay, "khoa_khach_ngay_id": khoa_ngay["id"],
            "an_id": an["id"], "binh_id": binh["id"], "token_an": token, "csrf_an": phien["csrf"],
            "ma_khoi_phuc": cac_ma_khoi_phuc[0],
        }), quyen=0o600)
