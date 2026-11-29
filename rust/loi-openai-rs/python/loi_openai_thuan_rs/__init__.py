"""Binding tùy chỉnh giữ đối tượng CPython trực tiếp, không codec JSON."""
from ._native import lam_sach_thong_diep, nhac_lai, loai_theo_ma, than_loi

__all__ = ["lam_sach_thong_diep", "nhac_lai", "loai_theo_ma", "than_loi"]
