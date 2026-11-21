"""Quét manifest trong kho qua đúng bộ chuẩn hoá khi nạp module."""

import json
import logging
from pathlib import Path

import pytest

from app import che_log, kho
from app.kham_pha import kiem_manifest

KHOA_QT_GIA = "quan-tri-gia-kiem-manifest"


@pytest.fixture(autouse=True)
def kho_manifest_gia(tmp_path, monkeypatch):
    monkeypatch.setenv("WEB2API_DATA", str(tmp_path / "data"))
    monkeypatch.setenv("WEB2API_ADMIN_KEY", KHOA_QT_GIA)


def test_manifest_khong_co_truong_sai_dang_doi_tuong(caplog):
    manifests = sorted(Path("modules").glob("*/manifest.json"))
    assert manifests

    loi = []
    for path in manifests:
        manifest = json.loads(path.read_text(encoding="utf-8"))
        caplog.clear()
        with caplog.at_level(logging.WARNING, logger="web2api.kham_pha"):
            kiem_manifest(manifest)

        loi.extend(
            f"{path.as_posix()}: {record.getMessage()}"
            for record in caplog.records
            if "không phải đối tượng" in record.getMessage()
        )

    assert not loi, "Manifest sai dạng:\n" + "\n".join(loi)


def test_manifest_sai_khong_doc_hoac_tao_kho_du_lieu_ngoai_fixture(monkeypatch, caplog):
    cac_goc_da_tra = []
    thu_muc_du_lieu = kho.thu_muc_du_lieu

    def theo_doi_tra_kho():
        goc = thu_muc_du_lieu()
        cac_goc_da_tra.append(goc)
        return goc

    monkeypatch.setattr(kho, "thu_muc_du_lieu", theo_doi_tra_kho)
    nha_may_cu = logging.getLogRecordFactory()
    try:
        che_log.cai_dat()
        manifest = {"id": KHOA_QT_GIA, "nhom_con": "sai dạng", "giao_dien": None}
        with caplog.at_level(logging.WARNING, logger="web2api.kham_pha"):
            kiem_manifest(manifest)
    finally:
        logging.setLogRecordFactory(nha_may_cu)

    assert "nhom_con không phải đối tượng" in caplog.text
    assert "giao_dien không phải đối tượng" in caplog.text
    assert not cac_goc_da_tra, "bộ lọc log đã tra kho trên đĩa"
    assert KHOA_QT_GIA not in caplog.text
