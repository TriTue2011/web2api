"""Module tra cứu. Phần chạy nằm ở lõi Rust (`rust/may-chu/src/module_rust/tra_cuu.rs`); lõi Python chỉ báo rõ điều đó."""


class Module:
    def __init__(self, manifest: dict):
        self.manifest = manifest
        self.tien_to = manifest["tien_to"]

    def nap(self, cau_hinh: dict) -> None:
        raise RuntimeError("Module tra cứu chỉ chạy trên lõi Rust")

    async def cai(self, cau_hinh: dict) -> dict:
        return {"ok": False, "loi": "Module này chỉ chạy trên lõi Rust."}

    async def models(self) -> list:
        return []

    async def thuc_the(self, _bo_loc=None) -> list:
        return []

    async def trang_thai(self, _id_thuc_the) -> dict:
        raise RuntimeError("Module tra cứu chỉ chạy trên lõi Rust")

    async def thuc_hien(self, _id_thuc_the, _hanh_dong, _tham_so) -> dict:
        raise RuntimeError("Module tra cứu chỉ chạy trên lõi Rust")

    async def suc_khoe(self) -> dict:
        return {"ok": False, "loi": "Module này chỉ chạy trên lõi Rust."}

    async def dung(self) -> None:
        """Không giữ gì để dừng."""
