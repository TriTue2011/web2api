# NGUỒN: web2api (mã nội bộ, không thuộc nguồn c2a)
"""Gửi đúng ô vừa điền trên một form đăng nhập."""

from __future__ import annotations


async def bam_nut_gui(page, o) -> None:
    """Bấm nút gửi đứng NGAY SAU ô ``o`` trong cùng form; không có thì nhấn Enter tại ô.

    Trang đăng nhập thường đặt «Tiếp tục với Google/Apple» lên trước ô email, cũng là nút gửi, có khi cùng một form. Bấm nút
    gửi đầu tiên của trang, hay nhấn Enter (trình duyệt cũng chọn nút gửi đầu tiên của form), đều là bấm nhầm sang chúng.
    """
    try:
        nut = o.locator('xpath=following::button[not(@type) or @type="submit"][1]')
        if await nut.count() > 0 and await nut.is_visible() and await o.evaluate(
                "(o, n) => !o.form || o.form === n.form", await nut.element_handle()):
            await nut.click(timeout=5_000)
        else:
            await o.press("Enter", timeout=5_000)
    except Exception:
        # Ô mã tự gửi khi đủ số thì biến mất trước khi kịp bấm: đã gửi xong, không phải lỗi.
        if await o.count() > 0 and await o.is_visible():
            raise
