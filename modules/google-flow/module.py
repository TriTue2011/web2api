"""Module Google Flow. Phần chạy nằm ở lõi Rust (`rust/may-chu/src/viettel_ai.rs`); lõi Python chỉ báo rõ điều đó."""


class Module:
    def __init__(self, manifest: dict):
        self.manifest = manifest
        self.tien_to = manifest["tien_to"]

    def nap(self, cau_hinh: dict) -> None:
        raise RuntimeError("Module Google Flow chỉ chạy trên lõi Rust")

    async def cai(self, cau_hinh: dict) -> dict:
        return {"ok": False, "ket_qua_tung_khoa": [], "loi": "Module này chỉ chạy trên lõi Rust."}

    async def models(self) -> list:
        return []

    async def suc_khoe(self) -> dict:
        return {"ok": False, "khoa": []}

    async def dung(self) -> None:
        """Không giữ gì để dừng."""
