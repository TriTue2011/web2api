// Xếp phòng: liệt kê thứ chưa xếp (chỉ Điều khiển và Cảm biến), gợi ý theo tên.
import { h, popup, toast, trong } from '../bo-phan.js';
import { datPhongThietBi } from '../thiet-bi.js';
import { laDieuKhien, laCamBien, sapXepTen } from './chung.js';

const K = window.Khung;

export function moXepPhong(ds, phongBanDau, tuyChon = {}) {
  const phongDs = [...(phongBanDau || [])];
  const chuaXep = sapXepTen((ds || []).filter((t) => !t.khu && (laDieuKhien(t) || laCamBien(t))));
  const loiEl = h('div', { class: 'loi loi-popup', role: 'alert', hidden: true });
  const dsHang = h('div', { class: 'ds-xep-phong' });
  const hang = [];

  const goiYPhong = (tb) => {
    const ten = K.boDau(String(tb.ten || '')).toLowerCase();
    return phongDs.find((p) => p && ten.includes(K.boDau(p).toLowerCase())) || '';
  };

  function veLuaChon(sel, gt, chuTrong) {
    sel.replaceChildren(
      h('option', { value: '' }, chuTrong),
      ...phongDs.map((p) => h('option', { value: p }, p)));
    sel.value = gt || '';
  }

  for (const tb of chuaXep) {
    const goiY = goiYPhong(tb);
    const tick = h('input', {
      type: 'checkbox', 'aria-label': `Chọn ${tb.ten || 'thiết bị'}`,
    });
    const sel = h('select', { 'aria-label': `Phòng cho ${tb.ten || 'thiết bị'}` });
    veLuaChon(sel, goiY, 'Chưa xếp phòng');
    sel.addEventListener('change', () => { if (sel.value) tick.checked = true; });
    const el = h('div', { class: 'hang-xep-phong', 'data-thiet-bi': tb.id },
      h('label', { class: 'nhan-xep-phong' },
        tick,
        h('span', { class: 'ten-xep-phong' }, tb.ten || 'Thiết bị',
          goiY ? h('span', { class: 'chu-phu goi-y-phong' }, `Gợi ý: ${goiY}`) : null)),
      sel);
    hang.push({ tb, tick, sel, el });
    dsHang.append(el);
  }

  const oTim = h('input', {
    type: 'search', class: 'o-nhap', placeholder: 'Tìm thiết bị', 'aria-label': 'Tìm thiết bị',
  });
  oTim.addEventListener('input', () => {
    const tim = K.boDau(oTim.value).toLowerCase();
    for (const x of hang) {
      x.el.hidden = !!tim && !K.boDau(String(x.tb.ten || '')).toLowerCase().includes(tim);
    }
  });

  const oPhongChung = h('select', { 'aria-label': 'Chọn phòng cho mục đã tích' });
  veLuaChon(oPhongChung, '', 'Chọn phòng cho mục đã tích');
  oPhongChung.addEventListener('change', () => {
    if (!oPhongChung.value) return;
    for (const x of hang) if (x.tick.checked) x.sel.value = oPhongChung.value;
  });

  const oPhongMoi = h('input', {
    class: 'o-nhap', placeholder: 'Tên phòng mới', 'aria-label': 'Tên phòng mới',
  });
  const nutPhongMoi = h('button', {
    class: 'nut', type: 'button',
    onclick: () => {
      const ten = oPhongMoi.value.trim();
      if (!ten) return;
      if (!phongDs.includes(ten)) phongDs.push(ten);
      for (const x of hang) veLuaChon(x.sel, x.sel.value, 'Chưa xếp phòng');
      veLuaChon(oPhongChung, ten, 'Chọn phòng cho mục đã tích');
      for (const x of hang) if (x.tick.checked) x.sel.value = ten;
      oPhongMoi.value = '';
    },
  }, 'Phòng mới');

  const than = h('div', { class: 'popup-xep-phong-than' },
    loiEl,
    chuaXep.length
      ? h('div', {},
        h('p', { class: 'chu-phu' }, `${chuaXep.length} thiết bị chưa xếp phòng. Tích chọn rồi chọn phòng, gợi ý chỉ để anh duyệt.`),
        oTim,
        h('div', { class: 'hang-phong-chung' }, oPhongChung),
        h('div', { class: 'hang-phong-moi' }, oPhongMoi, nutPhongMoi),
        dsHang)
      : trong('Mọi thiết bị đã được xếp phòng.'));

  const nutLuu = h('button', {
    class: 'nut nut-chinh', type: 'button',
    onclick: async () => {
      const canLuu = hang.filter((x) => x.tick.checked && x.sel.value)
        .map((x) => ({ x, id: x.tb.id, khu: x.sel.value, ten: x.tb.ten || x.tb.id }));
      if (!canLuu.length) {
        loiEl.textContent = 'Anh tích chọn thiết bị và chọn phòng trước nhé.';
        loiEl.hidden = false;
        return;
      }
      const khoa = [nutLuu, oTim, oPhongChung, oPhongMoi, nutPhongMoi,
        ...hang.flatMap((x) => [x.tick, x.sel])];
      khoa.forEach((el) => { el.disabled = true; });
      loiEl.hidden = true;
      const hong = [];
      let chuaCo = false;
      try {
        for (const muc of canLuu) {
          try {
            await datPhongThietBi(muc.id, muc.khu);
            muc.x.tb.khu = muc.khu;
            muc.x.el.remove();
            hang.splice(hang.indexOf(muc.x), 1);
          } catch (err) {
            if (err && [404, 405, 501].includes(err.ma)) chuaCo = true;
            else hong.push(`${muc.ten}: ${(err && err.message) || 'không lưu được'}`);
          }
        }
      } finally {
        khoa.forEach((el) => { el.disabled = false; });
      }
      if (chuaCo) {
        loiEl.textContent = 'Chưa có trên bản này';
        loiEl.hidden = false;
        return;
      }
      if (hong.length) {
        loiEl.textContent = `Không lưu được: ${hong.join('; ')}`;
        loiEl.hidden = false;
        if (tuyChon.xong) tuyChon.xong();
        return;
      }
      toast('Đã xếp phòng.');
      if (tuyChon.xong) tuyChon.xong();
      p.dong();
    },
  }, 'Lưu');
  const p = popup({
    ten: 'Xếp phòng',
    than,
    rong: 720,
    chan: [
      h('button', { class: 'nut', type: 'button', onclick: () => p.dong() }, 'Huỷ'),
      nutLuu,
    ],
  });
  p.phanTu.classList.add('popup-xep-phong');
  // Nút đóng do bo-phan.js tự lo ở mọi khổ màn: ruột đầu có nút X,
  // ruột con có mũi tên quay lại. Không gỡ, không đổi data-bam.
  return p;
}
