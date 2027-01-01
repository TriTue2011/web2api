// Dùng chung cho trang Nhạc và loa: nạp loa + module nhạc, lệnh có hỏi lại,
// bìa chữ đầu, popup Chọn nơi phát, luật thanh âm lượng.
import { h, bieuTuong, popup, hoi, toast } from '../bo-phan.js';
import { lenh, nguyHiemThietBi } from '../thiet-bi.js';

const K = window.Khung;
export const coHanh = (tb, ten) => (tb?.tinh_nang || []).some((t) => t.hanh_dong === ten);
export const maNgan = (id) => String(id || '').replace(/^home_assistant\./, '');
export const laTivi = (tb) => tb?.thuoc_tinh?.device_class === 'tv';
export const matTin = (tb) => tb?.trang_thai?.gia_tri === 'unavailable'
  || tb?.trang_thai?.mat_ket_noi === true;
export const mucTieng = (tb) => {
  const v = Number(tb?.trang_thai?.am_luong);
  return Number.isFinite(v) ? Math.min(100, Math.max(0, Math.round(v))) : null;
};
export const gio = (giay) => {
  const s = Math.max(0, Math.floor(Number(giay) || 0));
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`;
};
export const thoiLuongChu = (giay) => {
  const s = Math.floor(Number(giay) || 0);
  if (!s) return '';
  const gioN = Math.floor(s / 3600), phut = Math.floor((s % 3600) / 60);
  return gioN ? `${gioN} giờ ${phut} phút` : `${phut} phút`;
};

const MAU_BIA = ['var(--nhan)', 'var(--luc)', 'var(--cam)', 'var(--chon)'];
export function bia(ten, lon) {
  const chu = (K.boDau(String(ten || '?')).trim()[0] || '?').toUpperCase();
  let tong = 0;
  for (const c of String(ten || '')) tong += c.charCodeAt(0);
  return h('span', {
    class: `nl-bia${lon ? ' nl-bia-lon' : ''}`, 'aria-hidden': 'true',
    style: `background:${MAU_BIA[tong % MAU_BIA.length]}`,
  }, chu);
}

// Lệnh có hỏi lại. conSong là tín hiệu tab còn sống: kiểm tra trước MỌI
// lần gửi lệnh, kể cả nhánh thông thường và lần gửi lại sau khi duyệt,
// để tab đã rời không gửi lệnh từ popup xác nhận còn sót.
const loiDaHuy = () => {
  const e = new Error('Đã huỷ.');
  e.code = 'da-huy';
  return e;
};
export async function guiLenh(tb, hanh_dong, tham_so, chuHoi, conSong) {
  const kiemSong = () => { if (conSong && !conSong()) throw loiDaHuy(); };
  const tn = (tb?.tinh_nang || []).find((t) => t.hanh_dong === hanh_dong);
  if (nguyHiemThietBi(tb, tn)) {
    kiemSong();
    const dongY = await hoi({
      ten: 'Xác nhận', chu: chuHoi || 'Việc này cần anh xác nhận.', nut: 'Đồng ý', nguyHiem: true,
    });
    if (!dongY) throw loiDaHuy();
    kiemSong();
    return lenh(tb.id, hanh_dong, tham_so, true);
  }
  try {
    kiemSong();
    return await lenh(tb.id, hanh_dong, tham_so);
  } catch (e) {
    if (e && (e.ma === 409 || e.code === 'can_xac_nhan')) {
      kiemSong();
      const dongY = await hoi({
        ten: 'Xác nhận', chu: chuHoi || e.message || 'Việc này cần anh xác nhận.',
        nut: 'Đồng ý', nguyHiem: true,
      });
      if (!dongY) throw loiDaHuy();
      kiemSong();
      return lenh(tb.id, hanh_dong, tham_so, true);
    }
    throw e;
  }
}
export const baoLoiLenh = (e) => {
  if (e && e.code === 'da-huy') return;
  toast((e && e.message) || 'Không làm được, anh thử lại nhé.');
};

const mucCho = new Map();
const luotTieng = new Map();
export function nhoMucVuaDat(id, muc) {
  const luot = (luotTieng.get(id) || 0) + 1;
  luotTieng.set(id, luot);
  mucCho.set(id, { muc, luc: Date.now(), luot });
  return luot;
}
export function boMucCho(id, luot) {
  if (luotTieng.get(id) === luot) mucCho.delete(id);
}
export function mucHien(tb) {
  const cho = mucCho.get(tb.id);
  const that = mucTieng(tb);
  if (!cho) return that;
  if (that === cho.muc || Date.now() - cho.luc > 15000) { mucCho.delete(tb.id); return that; }
  return cho.muc;
}
async function docLaiMuc(tb, muc, luot) {
  for (let lan = 0; lan < 5; lan++) {
    try {
      const { j } = await K.goi(`api/thiet-bi/${encodeURIComponent(tb.id)}`);
      const moi = j?.thiet_bi || j?.thuc_the || j;
      if (luotTieng.get(tb.id) !== luot) return;
      if (moi?.trang_thai) tb.trang_thai = { ...tb.trang_thai, ...moi.trang_thai };
      if (mucTieng(tb) === muc) { mucCho.delete(tb.id); return; }
    } catch { /* giữ mức chờ */ }
    await new Promise((r) => setTimeout(r, 3000));
    if (luotTieng.get(tb.id) !== luot) return;
  }
}
export async function datTiengLoa(tb, muc, conSong) {
  const luot = nhoMucVuaDat(tb.id, muc);
  try {
    await guiLenh(tb, 'chinh_am_luong', { muc }, undefined, conSong);
  } catch (e) {
    if (luotTieng.get(tb.id) !== luot) return 'da-thay';
    mucCho.delete(tb.id);
    throw e;
  }
  if (luotTieng.get(tb.id) !== luot) return 'da-thay';
  docLaiMuc(tb, muc, luot);
  return 'thanh-cong';
}

export function thanhTieng(tb, khiDoi, layTb, conSong) {
  const hien = () => (layTb ? layTb() || tb : tb);
  const muc = mucHien(tb) ?? 0;
  const so = h('span', { class: 'nl-so-tieng' }, `${muc}`);
  const keo = h('input', {
    type: 'range', min: 0, max: 100, value: muc, class: 'nl-keo-tieng',
    'aria-label': `Âm lượng ${tb.ten || ''}`,
  });
  keo.addEventListener('input', () => {
    keo.dataset.dangKeo = '1';
    so.textContent = keo.value;
  });
  keo.addEventListener('change', async () => {
    delete keo.dataset.dangKeo;
    const tbHien = hien();
    const cu = mucHien(tbHien) ?? 0;
    try {
      await datTiengLoa(tbHien, Number(keo.value), conSong);
      if (khiDoi) khiDoi();
    } catch (e) {
      const that = mucHien(hien()) ?? cu;
      keo.value = String(that); so.textContent = String(that);
      baoLoiLenh(e);
    }
  });
  return h('span', { class: 'nl-thanh-tieng' }, keo, so);
}

export async function napNhac() {
  const { j } = await K.goi('api/thiet-bi');
  const tatCa = Array.isArray(j?.thuc_the) ? j.thuc_the : [];
  const loa = tatCa.filter((t) => t.loai === 'media_player' && (t.tinh_nang || []).length)
    .sort((a, b) => String(a.ten || '').localeCompare(String(b.ten || ''), 'vi'));
  const xem = tatCa.find((t) => t.loai === 'cong_cu'
    && String(t.id).endsWith('.xem') && coHanh(t, 'tim')) || null;
  const dieuKhien = tatCa.find((t) => t.loai === 'cong_cu'
    && String(t.id).endsWith('.dieu_khien') && coHanh(t, 'phat_hang_doi')) || null;
  return { loa, xem, dieuKhien };
}

export function khoiChuaCai() {
  return h('div', { class: 'trong' },
    bieuTuong('nhac', 40),
    h('div', {}, 'Chưa cài phần phát nhạc'),
    h('a', { class: 'nut nut-chinh', href: '#/he-thong/module' }, 'Cài phần phát nhạc'));
}

export function loaDaChonNho() {
  try {
    const v = JSON.parse(localStorage.getItem('web2api_nhac_loa') || '[]');
    return Array.isArray(v) ? v.filter((x) => typeof x === 'string') : [];
  } catch { return []; }
}
export function nhoLoaDaChon(ds) {
  try { localStorage.setItem('web2api_nhac_loa', JSON.stringify(ds)); } catch { /* bỏ qua */ }
}

export function menuBaCham(ten, muc) {
  const than = h('div', { class: 'menu-thiet-bi' },
    muc.filter(Boolean).map((m) => h('button', {
      class: m.nguyHiem ? 'nut nut-nguy' : 'nut', type: 'button',
      onclick: () => { p.dong(); m.lam(); },
    }, m.chu)));
  const p = popup({ ten, than });
  return p;
}

export function popupChonLoa({ loa, daChon, phien, dieuKhien, khiXong, conSong }) {
  const dungDuoc = loa.filter((t) => !matTin(t));
  const mat = loa.filter((t) => matTin(t));
  const maDungDuoc = new Set(dungDuoc.map((t) => maNgan(t.id)));
  const chon = new Set((daChon || []).filter((ma) => maDungDuoc.has(ma)));
  const chuDem = h('span', { class: 'nl-dem-loa' }, '');
  const nutPhat = h('button', {
    class: 'nut nut-chinh', type: 'button', 'data-bam': 'phat-ra',
  }, '');
  const veChan = () => {
    chuDem.textContent = `Đã chọn ${chon.size} loa`;
    nutPhat.textContent = `Phát ra ${chon.size} loa`;
    nutPhat.disabled = chon.size === 0;
  };
  const hang = (tb) => {
    const o = h('input', {
      type: 'checkbox', checked: chon.has(maNgan(tb.id)),
      'aria-label': `Chọn ${tb.ten || ''}`,
    });
    o.addEventListener('change', () => {
      if (o.checked) chon.add(maNgan(tb.id)); else chon.delete(maNgan(tb.id));
      veChan();
    });
    return h('div', { class: 'nl-hang-chon-loa', 'data-chon-loa': maNgan(tb.id) },
      h('label', { class: 'nl-chon-loa-nhan' },
        o,
        h('span', { class: 'nl-ten-chon-loa' }, tb.ten || maNgan(tb.id))),
      coHanh(tb, 'chinh_am_luong') ? thanhTieng(tb, null, null, conSong) : null);
  };
  const cot = (ten, ds) => h('div', { class: 'nl-cot-chon' },
    h('h3', {}, ten),
    ds.length ? ds.map(hang) : h('p', { class: 'chu-phu' }, 'Chưa có.'));
  const than = h('div', { class: 'nl-chon-loa' },
    h('div', { class: 'nl-hai-cot-chon' },
      cot('Loa', dungDuoc.filter((t) => !laTivi(t))),
      cot('Màn hình', dungDuoc.filter((t) => laTivi(t)))),
    mat.length ? h('p', { class: 'chu-phu' }, `${mat.length} thiết bị mất tín hiệu`) : null);
  const p = popup({
    ten: 'Chọn nơi phát', than, rong: 760,
    chan: [chuDem, nutPhat],
  });
  p.phanTu.classList.add('nl-popup-chon-loa');
  // Nút đóng/quay lại do khung chung lo ở mọi khổ màn; trang không tự gỡ.
  veChan();
  let dangGui = false;
  nutPhat.addEventListener('click', async () => {
    if (dangGui) return;
    dangGui = true;
    nutPhat.disabled = true;
    const ds = [...chon];
    try {
      if (phien && dieuKhien && coHanh(dieuKhien, 'doi_loa')) {
        await guiLenh(dieuKhien, 'doi_loa', { phien, thiet_bi: ds }, undefined, conSong);
      }
      nhoLoaDaChon(ds);
      p.dong();
      if (khiXong) khiXong(ds);
    } catch (e) {
      dangGui = false;
      veChan();
      baoLoiLenh(e);
    }
  });
  return p;
}
