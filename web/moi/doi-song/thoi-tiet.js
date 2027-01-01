// Popup Thời tiết: hàng địa điểm, phần đặt địa điểm cho quản trị và
// phần dự báo. Tên nơi chỉ gửi tới máy chủ của nhà, không ghi vào
// bộ nhớ trình duyệt hay nhật ký.
import { h, bieuTuong, popup, baoLoi, toast } from '../bo-phan.js';
import { goi, gioChu, lucChu } from './chung.js';

const K = window.Khung;

export const bieuThoiTiet = (ma) => {
  const m = Number(ma);
  if (m === 0) return 'anh-sang';
  if ([51, 53, 55, 56, 57, 61, 63, 65, 66, 67, 80, 81, 82].includes(m)) return 'nuoc';
  if ([95, 96, 99].includes(m)) return 'dien';
  return 'khoi';
};
const so = (v) => (v === null || v === undefined || v === '' ? null : Number(v));
const chuLoiTrong = (v, daThay = new Set()) => {
  if (!v) return '';
  if (typeof v === 'string') return v;
  if (typeof v !== 'object' || daThay.has(v)) return '';
  daThay.add(v);
  const cac = Array.isArray(v) ? v
    : [v.message, v.loi, v.error, v.chi_tiet, v.detail, v.du_lieu, v.ket_qua,
      v.cause, v.thong_bao, v.noi_dung, v.chu, v.text, ...Object.values(v)];
  for (const c of cac) {
    const s = chuLoiTrong(c, daThay);
    if (s.includes('Chưa biết xem thời tiết ở đâu')) return s;
  }
  return '';
};
export const laChuaDatNoiXem = (v) => chuLoiTrong(v).includes('Chưa biết xem thời tiết ở đâu');

// Câu lỗi máy chủ trả trong một kết quả không ném lỗi, chịu lồng
// ket_qua/du_lieu như các trường khác.
const chuLoiMayChu = (v, daThay = new Set()) => {
  if (!v || typeof v !== 'object' || daThay.has(v)) return '';
  daThay.add(v);
  for (const truong of ['loi', 'message', 'error', 'chi_tiet', 'detail', 'thong_bao']) {
    if (typeof v[truong] === 'string' && v[truong].trim()) return v[truong];
  }
  for (const lop of [v.ket_qua, v.du_lieu]) {
    const s = chuLoiMayChu(lop, daThay);
    if (s) return s;
  }
  return '';
};

// noi/noi_khac có thể ở cấp ngoài hoặc lồng trong du_lieu/ket_qua:
// goi() đã trải ket_qua lên ngoài nhưng du_lieu thì chưa.
const tenNoiTu = (v) => {
  if (typeof v === 'string') return v.trim();
  if (v && typeof v === 'object') return String(v.ten || v.name || v.noi || '').trim();
  return '';
};
function danhSachNoiTim(j) {
  const daThay = new Set();
  const timLop = (v) => {
    if (!v || typeof v !== 'object' || Array.isArray(v) || daThay.has(v)) return null;
    daThay.add(v);
    if (tenNoiTu(v.noi)
      || (Array.isArray(v.noi_khac) && v.noi_khac.some((x) => tenNoiTu(x)))) return v;
    return timLop(v.du_lieu) || timLop(v.ket_qua);
  };
  const lop = timLop(j);
  if (!lop) return [];
  const khac = Array.isArray(lop.noi_khac) ? lop.noi_khac.slice(0, 3) : [];
  const ds = [];
  for (const ten of [tenNoiTu(lop.noi), ...khac.map(tenNoiTu)]) {
    if (ten && !ds.includes(ten)) ds.push(ten);
  }
  return ds;
}

const duLieuTu = (j) => {
  for (const d of [j?.du_lieu, j?.ket_qua?.du_lieu, j?.ket_qua, j]) {
    if (d && (d.bay_gio || Array.isArray(d.ngay))) return d;
  }
  return null;
};

function veDuBao(d) {
  const bay = d.bay_gio || {};
  const gio = (Array.isArray(d.gio) ? d.gio : []).filter((_, i) => i % 2 === 0).slice(0, 8);
  const ngay = (Array.isArray(d.ngay) ? d.ngay : []).slice(0, 7);
  const thapNhat = ngay.length ? Math.min(...ngay.map((n) => so(n.thap) ?? 0)) : 0;
  const caoNhat = ngay.length ? Math.max(...ngay.map((n) => so(n.cao) ?? 0)) : 0;
  const khoang = Math.max(1, caoNhat - thapNhat);
  const muaNhac = ngay.slice(0, 2).some((n) => (so(n.mua) || 0) >= 60);
  return h('div', { class: 'ds-du-bao' },
    h('p', { class: 'ds-bay-gio' },
      [bay.chu, bay.nhiet != null ? `${Math.round(bay.nhiet)}°` : '',
       bay.cam_giac != null ? `cảm giác ${Math.round(bay.cam_giac)}°` : '',
       bay.am != null ? `ẩm ${Math.round(bay.am)}%` : '',
       bay.gio != null ? `gió ${Math.round(bay.gio)} km/giờ` : '']
        .filter(Boolean).join(' · ')),
    h('div', { class: 'ds-gio-toi' }, gio.map((g) => h('div', {
      class: 'ds-moc-gio', 'data-gio-toi': '',
    },
    h('span', {}, gioChu(g.luc) || lucChu(g.luc)),
    bieuTuong(bieuThoiTiet(g.ma), 22),
    h('strong', {}, g.nhiet != null ? `${Math.round(g.nhiet)}°` : ''),
    h('span', { class: 'chu-phu' }, g.mua != null ? `mưa ${Math.round(g.mua)}%` : '')))),
    h('div', { class: 'ds-ngay-toi' }, ngay.map((n) => {
      const trai = (((so(n.thap) ?? thapNhat) - thapNhat) / khoang) * 100;
      const rong = Math.max(4, (((so(n.cao) ?? caoNhat) - (so(n.thap) ?? thapNhat)) / khoang) * 100);
      return h('div', { class: 'ds-hang-ngay-toi', 'data-ngay-toi': '' },
        h('span', { class: 'ds-ten-ngay-toi' }, lucChu(n.ngay) || n.ngay || ''),
        bieuTuong(bieuThoiTiet(n.ma), 22),
        h('span', { class: 'ds-chu-ngay-toi' }, n.chu || ''),
        h('span', {}, n.thap != null ? `${Math.round(n.thap)}°` : ''),
        h('span', { class: 'ds-thang-nhiet' },
          h('span', { class: 'ds-doan-nhiet', style: `left:${trai}%;width:${rong}%` })),
        h('strong', {}, n.cao != null ? `${Math.round(n.cao)}°` : ''),
        h('span', { class: 'chu-phu' }, n.mua != null ? `mưa ${Math.round(n.mua)}%` : ''));
    })),
    muaNhac ? h('p', { class: 'ds-nhac-mua' }, 'Đêm nay hoặc ngày mai khả năng mưa cao, anh nhớ mang áo mưa nhé.') : null);
}

let demPopup = 0;

export function moThoiTiet({ tb, duLieu, loi, quanTri, khiDoi, conSong } = {}) {
  const song = () => !conSong || conSong();
  const chuaDat = !duLieu && laChuaDatNoiXem(loi);
  const than = h('div', { class: 'ds-thoi-tiet' });
  const vungDuBao = h('div', { class: 'ds-vung-du-bao' });

  // Không phải quản trị mà chưa đặt nơi: chỉ một dòng nhờ quản trị.
  if (!quanTri && chuaDat) {
    than.append(h('p', { class: 'ds-chua-dat-noi' },
      'Chưa đặt địa điểm. Nhờ người quản trị đặt giúp.'));
    return popup({ ten: 'Thời tiết', rong: 760, than });
  }

  let ban = false;
  let luotTim = 0;
  let luotTen = 0;
  let cacNutNoi = [];

  // ── Hàng địa điểm ──
  const tenNoiEl = h('strong', { class: 'ds-ten-noi' }, 'Đang đọc…');
  const nutDoi = h('button', {
    class: 'nut', type: 'button', 'data-bam': 'doi-noi',
    onclick: () => {
      phanDat.hidden = !phanDat.hidden;
      if (!phanDat.hidden) oNoi.focus();
    },
  }, 'Đổi');
  const hangNoi = h('div', { class: 'ds-noi-xem', 'data-noi-xem': '' },
    h('span', { class: 'ds-chu-noi' },
      h('span', { class: 'ds-nhan-noi' }, 'Địa điểm'),
      tenNoiEl),
    nutDoi);

  // ── Phần đặt địa điểm ──
  demPopup += 1;
  const maONoi = `ds-o-noi-${demPopup}`;
  const nhanONoi = h('label', { class: 'ds-nhan-o-noi' },
    'Tỉnh, thành phố hoặc quận huyện');
  nhanONoi.htmlFor = maONoi;
  const oNoi = h('input', {
    class: 'ds-o-noi', 'data-o-noi': '', type: 'text',
    maxlength: 200, enterkeyhint: 'search', autocomplete: 'off',
    'aria-label': 'Tỉnh, thành phố hoặc quận huyện',
  });
  oNoi.id = maONoi;
  oNoi.maxLength = 200;
  oNoi.setAttribute('enterkeyhint', 'search');
  oNoi.autocomplete = 'off';
  // Enter lúc đang gõ tiếng Việt (isComposing) là chọn dấu, không phải Tìm.
  oNoi.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' && e.isComposing) e.preventDefault();
  });
  const nutTim = h('button', {
    class: 'nut nut-chinh', type: 'submit', 'data-bam': 'tim-noi',
  }, 'Tìm');
  const loiDat = h('p', { class: 'ds-loi-noi', role: 'alert' });
  const dsNoi = h('div', { class: 'ds-ds-noi' });
  const formNoi = h('form', { class: 'ds-form-noi' },
  nhanONoi,
  h('div', { class: 'ds-hang-tim' }, oNoi, nutTim),
  loiDat,
  h('p', { class: 'chu-phu ds-ghi-chu-noi' },
    'Tên nơi được gửi tới Open-Meteo để lấy dự báo.'),
  dsNoi);
  formNoi.addEventListener('submit', (e) => { e.preventDefault(); timNoi(); });
  const phanDat = h('div', { class: 'ds-dat-noi', 'data-dat-noi': '' }, formNoi);

  const datKhoa = (khoa) => {
    oNoi.disabled = khoa;
    nutTim.disabled = khoa;
    for (const nut of cacNutNoi) nut.disabled = khoa;
  };
  const hienLoiDat = (chu) => { loiDat.textContent = chu || ''; };

  // Thứ tự trong thân: hàng địa điểm, phần đặt, phần dự báo. Hàng và
  // vùng dự báo chỉ gắn khi trạng thái cần tới, để chưa đặt nơi thì
  // không có hàng nào trong popup.
  const ganHang = (ten) => {
    luotTen += 1;
    tenNoiEl.textContent = ten;
    if (!hangNoi.isConnected || hangNoi.parentNode !== than) {
      than.insertBefore(hangNoi, phanDat);
    }
  };
  const boHang = () => { luotTen += 1; hangNoi.remove(); };
  const datVung = (noiDung) => {
    vungDuBao.replaceChildren(noiDung);
    if (vungDuBao.parentNode !== than) than.append(vungDuBao);
  };

  // Chuyển sang trạng thái chưa đặt nơi sau một lượt đọc lại hỏng.
  const veChuaDat = () => {
    if (quanTri) {
      boHang();
      vungDuBao.remove();
      phanDat.hidden = false;
    } else {
      than.replaceChildren(h('p', { class: 'ds-chua-dat-noi' },
        'Chưa đặt địa điểm. Nhờ người quản trị đặt giúp.'));
    }
  };

  async function thuLai() {
    if (ban) return;
    ban = true;
    try {
      const j = await goi(tb, 'xem', { so_ngay: 7, so_lieu: true }, conSong);
      if (!song()) return;
      if (laChuaDatNoiXem(j)) { veChuaDat(); return; }
      const d = duLieuTu(j);
      if (!d) throw new Error(chuLoiMayChu(j) || 'Chưa đọc được thời tiết.');
      datVung(veDuBao(d));
      if (khiDoi) khiDoi(d);
    } catch (e) {
      if ((e && e.code === 'da-huy') || !song()) return;
      if (laChuaDatNoiXem(e)) { veChuaDat(); return; }
      datVung(baoLoi(e, thuLai));
    } finally {
      ban = false;
    }
  }

  async function timNoi() {
    const chu = oNoi.value.trim();
    if (!chu || ban) return;
    const luot = (luotTim += 1);
    ban = true;
    hienLoiDat('');
    cacNutNoi = [];
    dsNoi.replaceChildren();
    datKhoa(true);
    nutTim.textContent = 'Đang tìm…';
    try {
      const j = await goi(tb, 'xem',
        { noi: chu, so_ngay: 1, so_lieu: true }, conSong);
      if (!song() || luot !== luotTim) return;
      const ds = danhSachNoiTim(j);
      if (!ds.length) {
        hienLoiDat(chuLoiMayChu(j) || 'Không tìm thấy nơi nào khớp.');
        return;
      }
      // Không tự chọn kể cả khi chỉ có một nơi: tên trùng ở tỉnh khác
      // rất nhiều, người dùng bấm đúng nơi của mình.
      cacNutNoi = ds.map((ten) => h('button', {
        class: 'nut ds-nut-noi', type: 'button', 'data-chon-noi': ten,
        onclick: (e) => chonNoi(ten, e.currentTarget),
      }, ten));
      dsNoi.replaceChildren(...cacNutNoi);
    } catch (e) {
      if ((e && e.code === 'da-huy') || !song() || luot !== luotTim) return;
      hienLoiDat((e && e.message) || 'Chưa tìm được nơi nào, anh thử lại nhé.');
    } finally {
      if (luot === luotTim) {
        ban = false;
        datKhoa(false);
        nutTim.textContent = 'Tìm';
      }
    }
  }

  async function chonNoi(ten, nut) {
    if (ban) return;
    ban = true;
    luotTim += 1;
    hienLoiDat('');
    datKhoa(true);
    nut.textContent = 'Đang lưu…';
    try {
      const kq = await K.goi(
        'api/modules/' + encodeURIComponent(tb.module) + '/cai',
        { method: 'POST', json: { cau_hinh: { noi_thoi_tiet: ten } }, chapNhan: [400] });
      if (!song()) return;
      const j = kq && typeof kq === 'object' && 'j' in kq ? kq.j : kq;
      const dat = j && (j.ok === true || j.ket_qua?.ok === true);
      if (!dat) {
        hienLoiDat(chuLoiMayChu(j) || 'Chưa lưu được địa điểm, anh thử lại nhé.');
        return;
      }
      // Lưu đạt rồi mới đọc lại; đọc lại hỏng vẫn coi như đã đặt nơi,
      // phần dự báo hiện lỗi kèm nút thử lại.
      let duLieuMoi = null;
      let loiDoc = null;
      try {
        const j2 = await goi(tb, 'xem', { so_ngay: 7, so_lieu: true }, conSong);
        if (!song()) return;
        if (laChuaDatNoiXem(j2)) throw new Error(chuLoiTrong(j2));
        duLieuMoi = duLieuTu(j2);
        if (!duLieuMoi) {
          throw new Error(chuLoiMayChu(j2) || 'Chưa đọc được thời tiết.');
        }
      } catch (e2) {
        if ((e2 && e2.code === 'da-huy') || !song()) return;
        loiDoc = e2;
      }
      if (!song()) return;
      ganHang(ten);
      phanDat.hidden = true;
      cacNutNoi = [];
      dsNoi.replaceChildren();
      if (duLieuMoi) {
        datVung(veDuBao(duLieuMoi));
        if (khiDoi) khiDoi(duLieuMoi);
      } else {
        datVung(baoLoi(loiDoc, thuLai));
      }
      toast('Đã đặt địa điểm thời tiết.');
    } catch (e) {
      if ((e && e.code === 'da-huy') || !song()) return;
      hienLoiDat((e && e.message) || 'Chưa lưu được địa điểm, anh thử lại nhé.');
    } finally {
      ban = false;
      datKhoa(false);
      nutTim.textContent = 'Tìm';
      nut.textContent = ten;
    }
  }

  // Tên nơi đang đặt chỉ quản trị đọc được, máy chủ chặn người khác.
  async function docTenNoi() {
    const luot = luotTen;
    try {
      const kq = await K.goi(
        'api/modules/' + encodeURIComponent(tb.module) + '/cau-hinh');
      if (!song() || luot !== luotTen) return;
      const j = kq && typeof kq === 'object' && 'j' in kq ? kq.j : kq;
      let ten = '';
      let lop = j;
      for (let i = 0; i < 4 && lop && typeof lop === 'object'; i += 1) {
        if (typeof lop.gia_tri?.noi_thoi_tiet === 'string'
          && lop.gia_tri.noi_thoi_tiet.trim()) {
          ten = lop.gia_tri.noi_thoi_tiet.trim();
          break;
        }
        lop = lop.ket_qua;
      }
      tenNoiEl.textContent = ten || 'Chưa đọc được tên nơi';
    } catch {
      if (song() && luot === luotTen) tenNoiEl.textContent = 'Chưa đọc được tên nơi';
    }
  }

  if (quanTri && chuaDat) {
    // Chưa đặt nơi: phần đặt mở sẵn, không hàng địa điểm, không dự báo.
    phanDat.hidden = false;
    than.append(phanDat);
  } else if (quanTri) {
    phanDat.hidden = true;
    than.append(hangNoi, phanDat, vungDuBao);
    vungDuBao.replaceChildren(duLieu
      ? veDuBao(duLieu)
      : baoLoi(loi || new Error('Chưa đọc được thời tiết.'), thuLai));
    docTenNoi();
  } else {
    than.append(vungDuBao);
    vungDuBao.replaceChildren(duLieu
      ? veDuBao(duLieu)
      : baoLoi(loi || new Error('Chưa đọc được thời tiết.'), thuLai));
  }
  return popup({ ten: 'Thời tiết', rong: 760, than });
}
