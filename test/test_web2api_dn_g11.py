import asyncio

from app import lam_moi_model, nhat_ky


def test_g11_model_refresh_ghi_ma_cau_truc_khong_noi_dung_ngoai(tmp_path, monkeypatch):
    monkeypatch.setenv("WEB2API_DATA", str(tmp_path / "data"))
    class ModuleGia:
        manifest = {"tien_to": "g11gia"}

        async def lam_moi_model(self):
            raise lam_moi_model.LoiLamMoiModel("sai_cau_truc")

    vong = lam_moi_model.VongLamMoiModel(lambda: {"g11": ModuleGia()})
    ket_qua = asyncio.run(vong.chay_mot_chu_ky())
    assert ket_qua == {"g11": "loi"}
    dong = nhat_ky.doc("quan_tri", gioi_han=20)
    muc = next(d for d in dong if d.get("them", {}).get("module") == "g11")
    assert muc["them"]["ket_qua"] == "loi"
    assert "sai_cau_truc" not in str(muc)


def test_g11_so_model_la_tong_so_hien_co_khi_khong_co_thay_doi(
        tmp_path, monkeypatch):
    monkeypatch.setenv("WEB2API_DATA", str(tmp_path / "data"))

    class ModuleGia:
        manifest = {"id": "g11-count", "tien_to": "g11gia"}

        async def lam_moi_model(self):
            return None

        async def models(self):
            return [
                {"id": "g11gia/model-a", "object": "model"},
                {"id": "g11gia/model-b", "object": "model"},
            ]

    vong = lam_moi_model.VongLamMoiModel(lambda: {"g11-count": ModuleGia()})
    asyncio.run(vong.chay_mot_chu_ky())
    asyncio.run(vong.chay_mot_chu_ky())
    dong = nhat_ky.doc("quan_tri", gioi_han=20)
    muc = next(d for d in dong if d.get("them", {}).get("module") == "g11-count")
    assert muc["them"]["so_model"] == 2
