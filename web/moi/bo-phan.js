// Thành phần dùng chung của web mới.
const SVG_NS = 'http://www.w3.org/2000/svg';

// Dữ liệu được đưa vào nút văn bản, không được hiểu là mã HTML.
export function h(the, thuocTinh, ...con) {
  const el = document.createElement(the);
  for (const [k, v] of Object.entries(thuocTinh || {})) {
    if (v === null || v === undefined || v === false) continue;
    if (k.startsWith('on') && typeof v === 'function') {
      el.addEventListener(k.slice(2).toLowerCase(), v);
    } else if (k === 'class') {
      el.className = v;
    } else if (k === 'dataset') {
      for (const [dk, dv] of Object.entries(v)) {
        if (dv !== null && dv !== undefined) el.dataset[dk] = String(dv);
      }
    } else if (v === true) {
      el.setAttribute(k, '');
    } else {
      el.setAttribute(k, String(v));
    }
  }
  themCon(el, con);
  return el;
}

function themCon(el, con) {
  const ds = Array.isArray(con) ? con.flat(Infinity) : [con];
  for (const c of ds) {
    if (c === null || c === undefined || c === false) continue;
    el.append(c instanceof Node ? c : document.createTextNode(String(c)));
  }
}

function thayCon(el, con) {
  const manh = document.createDocumentFragment();
  themCon(manh, con);
  el.replaceChildren(manh);
}

function coChu(v) {
  return v !== undefined && v !== null && v !== false && v !== '';
}

function traTieuDiem(el) {
  if (!el?.isConnected || typeof el.focus !== 'function') return false;
  if (el.disabled || el.closest('[inert],[hidden]')) return false;
  if (!el.getClientRects().length) return false;
  try {
    el.focus({ preventScroll: true });
    return document.activeElement === el;
  } catch {
    return false;
  }
}

function loiThaoTac(e, macDinh = 'Không thực hiện được. Vui lòng thử lại.') {
  if (e?.name === 'AbortError') return;
  toast(e?.message || macDinh);
}

function goiThaoTac(ham, ...thamSo) {
  if (typeof ham !== 'function') return;
  try {
    const ketQua = ham(...thamSo);
    if (ketQua && typeof ketQua.catch === 'function') {
      ketQua.catch((e) => loiThaoTac(e));
    }
  } catch (e) {
    loiThaoTac(e);
  }
}

// Biểu tượng nét trong khung 24 × 24.
const DUONG = {
  mau: [
    'M12 3a9 9 0 1 0 0 18c1.2 0 1.9-.9 1.9-1.9 0-1.2-1-1.7-1-2.7 0-1.4 1-2.4 2.5-2.4H17a4 4 0 0 0 4-4C21 6.5 17 3 12 3z',
    'M7.5 11.5h.01', 'M11 7.5h.01', 'M15.5 8.5h.01',
  ],
  'tong-quan': [
    'M4 4h7v7H4z', 'M13 4h7v7h-7z',
    'M4 13h7v7H4z', 'M13 13h7v7h-7z',
  ],
  'tro-ly': [
    'M12 3l1.9 5.1L19 10l-5.1 1.9L12 17l-1.9-5.1L5 10l5.1-1.9z',
    'M19 15l.8 2.2L22 18l-2.2.8L19 21l-.8-2.2L16 18l2.2-.8z',
  ],
  nha: [
    'M3 11l9-8 9 8', 'M5 10v10h14V10', 'M10 20v-6h4v6',
  ],
  camera: [
    'M3 8a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z',
    'M16 10l5-3v10l-5-3',
  ],
  nhac: [
    'M9 18V5l11-2v13',
    'M6 21a3 3 0 1 0 0-6 3 3 0 0 0 0 6z',
    'M17 19a3 3 0 1 0 0-6 3 3 0 0 0 0 6z',
  ],
  'doi-song': [
    'M12 21C7 17 4 13.5 4 9.8A4.8 4.8 0 0 1 12 6a4.8 4.8 0 0 1 8 3.8C20 13.5 17 17 12 21z',
  ],
  ai: [
    'M7 7h10v10H7z', 'M10 10h4v4h-4z',
    'M12 2v3M12 19v3M2 12h3M19 12h3M5 5l2 2M17 17l2 2M5 19l2-2M17 7l2-2',
  ],
  mang: [
    'M2 9a15 15 0 0 1 20 0',
    'M5.5 12.5a10 10 0 0 1 13 0',
    'M9 16a5 5 0 0 1 6 0', 'M12 20h.01',
  ],
  'may-chu': [
    'M4 4h16v6H4z', 'M4 14h16v6H4z', 'M7 7h.01M7 17h.01',
  ],
  kenh: [
    'M12 9a3 3 0 1 1 0 6 3 3 0 0 1 0-6z',
    'M7.8 7.8a6 6 0 0 0 0 8.4',
    'M16.2 7.8a6 6 0 0 1 0 8.4',
    'M5.6 5.6a9 9 0 0 0 0 12.8',
    'M18.4 5.6a9 9 0 0 1 0 12.8',
  ],
  'he-thong': [
    'M12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6z',
    'M12 2v3M12 19v3M2 12h3M19 12h3M4.9 4.9l2.2 2.2M16.9 16.9l2.2 2.2M19.1 4.9l-2.2 2.2M7.1 16.9l-2.2 2.2',
  ],
  'lich-su': [
    'M3 12a9 9 0 1 0 3-6.7', 'M3 4v5h5', 'M12 8v4l3 2',
  ],
  'cai-dat': [
    'M4 8h10M18 8h2M4 16h4M12 16h8',
    'M16 5a3 3 0 1 0 0 6 3 3 0 0 0 0-6z',
    'M10 13a3 3 0 1 0 0 6 3 3 0 0 0 0-6z',
  ],
  gui: ['M21 3L10 14', 'M21 3l-7 18-4-7-7-4z'],
  mic: [
    'M12 3a3 3 0 0 0-3 3v6a3 3 0 0 0 6 0V6a3 3 0 0 0-3-3z',
    'M5 11a7 7 0 0 0 14 0', 'M12 18v3',
  ],
  them: ['M12 5v14M5 12h14'],
  dong: ['M6 6l12 12M18 6L6 18'],
  'tai-ve': ['M12 3v12', 'M7 10l5 5 5-5', 'M4 16v5h16v-5'],
  xoa: [
    'M4 7h16', 'M9 7V4h6v3', 'M6 7l1 13h10l1-13', 'M10 11v6M14 11v6',
  ],
  phat: ['M7 4l13 8-13 8z'],
  dung: ['M7 5h4v14H7z', 'M13 5h4v14h-4z'],
  tieng: [
    'M4 10v4h4l5 4V6l-5 4z',
    'M16 9a4 4 0 0 1 0 6', 'M18.5 6.5a8 8 0 0 1 0 11',
  ],
  'tat-tieng': [
    'M4 10v4h4l5 4V6l-5 4z', 'M16 9l6 6M22 9l-6 6',
  ],
  'phong-to': ['M4 9V4h5M15 4h5v5M4 15v5h5M15 20h5v-5'],
  'thu-nho': ['M4 9h5V4M20 9h-5V4M4 15h5v5M20 15h-5v5'],
  trai: ['M15 5l-7 7 7 7'],
  phai: ['M9 5l7 7-7 7'],
  tim: ['M11 5a6 6 0 1 0 0 12 6 6 0 0 0 0-12z', 'M20 20l-3.8-3.8'],
  anh: ['M4 5h16v14H4z', 'M4 16l5-5 4 4 3-3 4 4', 'M9 9h.01'],
  video: [
    'M3 8a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z',
    'M16 10l5-3v10l-5-3',
  ],
  tep: ['M7 3h7l4 4v14H7z', 'M14 3v4h4'],
  chon: ['M4 4h16v16H4z', 'M8 12.5l3 3 5.5-6.5'],
  'dang-xuat': ['M14 4H5v16h9', 'M10 12h11', 'M17 8l4 4-4 4'],
  'thu-gon': ['M4 5h16v14H4z', 'M9 5v14'],
  'ba-gach': ['M4 6h16M4 12h16M4 18h16'],
  lap: [
    'M17 3l3 3-3 3', 'M20 6H8a4 4 0 0 0-4 4v1',
    'M7 21l-3-3 3-3', 'M4 18h12a4 4 0 0 0 4-4v-1',
  ],
  'ba-cham': ['M12 5h.01', 'M12 12h.01', 'M12 19h.01'],
  den: [
    'M9 18h6M10 21h4',
    'M12 3a6 6 0 0 1 4 10c-.7.6-1 1.2-1 2H9c0-.8-.3-1.4-1-2a6 6 0 0 1 4-10z',
  ],
  rem: ['M4 3h16', 'M6 3v18M10 3v18M14 3v18M18 3v18', 'M4 21h16'],
  quat: [
    'M12 12h.01',
    'M12 12c-1-3 0-7 3-8 2 2 1 6-3 8z',
    'M12 12c3 1 7 0 8 3-2 2-6 1-8-3z',
    'M12 12c1 3 0 7-3 8-2-2-1-6 3-8z',
    'M12 12c-3-1-7 0-8-3 2-2 6-1 8 3z',
  ],
  'dieu-hoa': [
    'M12 3v18M5 7l14 10M19 7L5 17',
    'M12 3l-2 2M12 3l2 2M12 21l-2-2M12 21l2-2',
  ],
  loa: [
    'M4 10v4h4l5 4V6l-5 4z',
    'M16 9a4 4 0 0 1 0 6', 'M18.5 6.5a8 8 0 0 1 0 11',
  ],
  'o-cam': [
    'M7 3v5M17 3v5',
    'M5 8h14v4a7 7 0 0 1-14 0z', 'M12 19v2',
  ],
  'binh-nong': [
    'M7 3h10a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z',
    'M12 8c1.5 2 2 3.2 2 4.4a2 2 0 0 1-4 0c0-1.2.5-2.4 2-4.4z',
  ],
  khoa: ['M6 10h12v11H6z', 'M8 10V7a4 4 0 0 1 8 0v3', 'M12 15h.01'],
  'cam-bien': [
    'M12 12h.01',
    'M8.5 8.5a5 5 0 0 0 0 7M15.5 8.5a5 5 0 0 1 0 7',
    'M6 6a8.5 8.5 0 0 0 0 12M18 6a8.5 8.5 0 0 1 0 12',
  ],
  'nhiet-do': [
    'M10 4a2 2 0 0 1 4 0v9.3a4.5 4.5 0 1 1-4 0z', 'M12 8v8',
  ],
  'do-am': [
    'M12 3c3.5 4.2 6 7.6 6 11a6 6 0 0 1-12 0c0-3.4 2.5-6.8 6-11z',
    'M9 14a3 3 0 0 0 3 3',
  ],
  'co-nguoi': [
    'M12 8a3.5 3.5 0 1 0 0-7 3.5 3.5 0 0 0 0 7z', 'M5 21c.8-3.8 3.4-6 7-6s6.2 2.2 7 6',
  ],
  'anh-sang': [
    'M12 8a4 4 0 1 0 0 8 4 4 0 0 0 0-8z',
    'M12 2v2M12 20v2M2 12h2M20 12h2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M19.1 4.9l-1.4 1.4M6.3 17.7l-1.4 1.4',
  ],
  cua: [
    'M6 21V4a1 1 0 0 1 1-1h10a1 1 0 0 1 1 1v17',
    'M4 21h16', 'M15 12h.01',
  ],
  khoi: [
    'M7 18a4 4 0 0 1-.6-7.9A5.5 5.5 0 0 1 17 8.6 4.5 4.5 0 0 1 17.5 18z',
  ],
  ga: [
    'M7 3c1 3-2 4-2 7a4 4 0 0 0 8 0c0-1.5-.5-2.5-1-4-.8 1-1.5 1.3-2.5 1C14 5.5 13 4 12 3z',
    'M8 13c-1 1-2 2.3-2 4a6 6 0 0 0 12 0',
  ],
  nuoc: [
    'M12 3c3.5 4.2 6 7.6 6 11a6 6 0 0 1-12 0c0-3.4 2.5-6.8 6-11z',
    'M9.5 14a2.5 2.5 0 0 0 2.5 2.5',
  ],
  dien: ['M13 2L4 14h6l-1 8 9-12h-6z'],
  canh: ['M12 3l1.9 5.1L19 10l-5.1 1.9L12 17l-1.9-5.1L5 10l5.1-1.9z'],
};

export function bieuTuong(ten, co = 22) {
  const svg = document.createElementNS(SVG_NS, 'svg');
  svg.setAttribute('width', String(co));
  svg.setAttribute('height', String(co));
  svg.setAttribute('viewBox', '0 0 24 24');
  svg.setAttribute('fill', 'none');
  svg.setAttribute('stroke', 'currentColor');
  svg.setAttribute('stroke-width', '1.8');
  svg.setAttribute('stroke-linecap', 'round');
  svg.setAttribute('stroke-linejoin', 'round');
  svg.setAttribute('aria-hidden', 'true');
  svg.setAttribute('focusable', 'false');

  const ds = Object.hasOwn(DUONG, ten) ? DUONG[ten] : DUONG.tep;
  for (const d of ds) {
    const p = document.createElementNS(SVG_NS, 'path');
    p.setAttribute('d', d);
    svg.append(p);
  }
  return svg;
}

export function oXo({ nhan, muc, gt, doi } = {}) {
  const sel = h('select', { 'aria-label': nhan || 'Chọn' },
    (muc || []).map((m) => h('option', {
      value: m.gt,
      selected: String(m.gt) === String(gt),
    }, m.chu)));

  if (gt !== undefined) sel.value = String(gt);
  sel.addEventListener('change', () => goiThaoTac(doi, sel.value));

  return h('label', { class: 'o-xo' },
    nhan ? h('span', { class: 'nhan-xo' }, nhan) : null,
    sel);
}

export function chonXo({ muc, gt, doi, thuocTinh, nhan } = {}) {
  const ds = muc || [];
  const dangMo = ds.find((m) => String(m.ma) === String(gt)) || ds[0];
  const sel = h('select', {
    'aria-label': nhan || 'Chọn mục',
    ...(thuocTinh || {}),
  }, ds.map((m) => h('option', {
    value: m.ma,
    selected: String(m.ma) === String(gt),
  }, m.chu || m.ten)));

  sel.value = dangMo ? String(dangMo.ma) : '';
  sel.addEventListener('change', () => goiThaoTac(doi, sel.value));

  return h('div', { class: 'chon-xo' },
    dangMo?.icon
      ? h('span', { class: 'chon-xo-icon' }, bieuTuong(dangMo.icon, 20))
      : null,
    sel);
}

// Ô tích thật. Khi đang lưu, không cho gửi thêm lần nữa.
export function oTich({
  nhan, phu, gt = false, doi, tat = false, ten,
} = {}) {
  const o = h('input', {
    type: 'checkbox',
    name: ten || undefined,
    checked: !!gt,
    disabled: !!tat,
    'aria-label': !coChu(nhan) ? (ten || 'Chọn') : undefined,
  });

  const chu = h('span', { class: 'o-tich-chu' },
    h('span', { class: 'o-tich-nhan' }, nhan || ten || ''),
    coChu(phu) ? h('span', { class: 'chu-phu o-tich-phu' }, phu) : null);

  const dong = h('label', { class: 'o-tich' }, o, chu);
  let dangLuu = false;
  let daLuu = !!gt;

  o.addEventListener('change', async () => {
    if (dangLuu || tat) {
      o.checked = daLuu;
      return;
    }
    const moi = o.checked;
    if (typeof doi !== 'function') {
      daLuu = moi;
      return;
    }

    const coTieuDiem = document.activeElement === o;
    dangLuu = true;
    o.disabled = true;
    dong.setAttribute('aria-busy', 'true');

    try {
      const ketQua = await doi(moi);
      if (ketQua === false) throw new Error('Không lưu được lựa chọn.');
      daLuu = moi;
      o.checked = moi;
    } catch (e) {
      o.checked = daLuu;
      if (dong.isConnected) {
        loiThaoTac(e, 'Không lưu được lựa chọn. Đã trả về như cũ.');
      }
    } finally {
      dangLuu = false;
      o.disabled = !!tat;
      dong.removeAttribute('aria-busy');
      if (coTieuDiem && o.isConnected
        && (document.activeElement === document.body || document.activeElement === dong)) {
        traTieuDiem(o);
      }
    }
  });
  return dong;
}

export function nhomTich(nhom = []) {
  const goc = h('div', { class: 'nhom-tich' });

  for (const n of Array.isArray(nhom) ? nhom : []) {
    const ds = Array.isArray(n?.muc) ? n.muc.filter(Boolean) : [];
    if (!ds.length) continue;
    const luoi = h('div', { class: 'luoi-tich' });
    for (const m of ds) {
      luoi.append(m instanceof Node ? m : oTich(m));
    }
    goc.append(h('fieldset', { class: 'nhom-tich-khoi' },
      n.ten ? h('legend', { class: 'nhom-tich-ten' }, n.ten) : null,
      luoi));
  }
  return goc;
}

// Danh mục và nội dung. Giữ lại các mục không đổi.
export function khungHai({
  nhom = [], chon, doi, than, nhan = 'Chọn mục',
} = {}) {
  const trai = h('nav', { class: 'khung-hai-trai', 'aria-label': nhan });
  const sel = h('select', {
    class: 'khung-hai-chon',
    'data-chon-ngan': '',
    'aria-label': nhan,
  });
  const dau = h('div', { class: 'khung-hai-dau' }, sel);
  const phai = h('div', { class: 'khung-hai-than' });
  const goc = h('div', { class: 'khung-hai' }, dau, trai, phai);

  const cacNhom = new Map();
  const cacMuc = new Map();
  let dsMuc = [];
  let maChon = chon == null ? null : String(chon);
  let luotDoi = 0;
  let khungCuon = 0;

  function datDungCho(cha, con, viTri) {
    const cu = cha.children[viTri];
    if (cu !== con) cha.insertBefore(con, cu || null);
  }

  function datChu(el, chu) {
    const moi = chu == null ? '' : String(chu);
    if (el.textContent !== moi) el.textContent = moi;
  }

  function datSo(el, so, canhBao) {
    const co = coChu(so);
    el.hidden = !co;
    el.classList.toggle('canh-bao', !!canhBao);
    datChu(el, co ? so : '');
  }

  function baoDoiNgan(ma, cu) {
    if (!goc.isConnected || ma === cu) return;
    goc.dispatchEvent(new CustomEvent('w2a-doi-ngan', {
      bubbles: true,
      detail: { ma, cu },
    }));
  }

  function duaMucVaoTamMat() {
    cancelAnimationFrame(khungCuon);
    khungCuon = requestAnimationFrame(() => {
      const nut = cacMuc.get(maChon)?.nut;
      if (!nut?.isConnected || !trai.clientHeight) return;
      const a = trai.getBoundingClientRect();
      const b = nut.getBoundingClientRect();
      if (b.top < a.top) trai.scrollTop += b.top - a.top;
      else if (b.bottom > a.bottom) trai.scrollTop += b.bottom - a.bottom;
    });
  }

  function dongBoChon(bao = true, cu = maChon) {
    const coMuc = dsMuc.length > 0;
    if (!cacMuc.has(maChon)) {
      maChon = coMuc ? String(dsMuc[0].ma) : null;
    }

    for (const [ma, muc] of cacMuc) {
      const dangChon = ma === maChon;
      muc.nut.classList.toggle('chon', dangChon);
      if (dangChon) muc.nut.setAttribute('aria-current', 'page');
      else muc.nut.removeAttribute('aria-current');
      muc.luaChon.selected = dangChon;
    }

    if (maChon !== null) {
      sel.value = maChon;
      goc.dataset.nganHienTai = maChon;
    } else {
      delete goc.dataset.nganHienTai;
      sel.selectedIndex = -1;
    }

    trai.hidden = !coMuc;
    dau.hidden = !coMuc;
    goc.classList.toggle('khung-hai-trong', !coMuc);
    if (bao && maChon !== null) baoDoiNgan(maChon, cu);
    if (coMuc) duaMucVaoTamMat();
  }

  function datChon(ma) {
    if (ma === undefined || ma === null) return false;
    const moi = String(ma);
    if (!cacMuc.has(moi)) return false;
    const cu = maChon;
    maChon = moi;
    dongBoChon(true, cu);
    return true;
  }

  function datThan(node) {
    thayCon(phai, node);
    return phai;
  }

  async function chonTuNguoiDung(ma) {
    const moi = String(ma);
    if (!cacMuc.has(moi) || maChon === moi) return;
    const cu = maChon;
    const luot = ++luotDoi;
    datChon(moi);
    if (typeof doi !== 'function') return;

    try {
      const ketQua = await doi(cacMuc.get(moi).maGoc);
      if (luot !== luotDoi || maChon !== moi) return;
      if (ketQua instanceof Node) datThan(ketQua);
    } catch (e) {
      if (luot !== luotDoi || maChon !== moi) return;
      if (cu !== null && cacMuc.has(cu)) datChon(cu);
      if (goc.isConnected) loiThaoTac(e, 'Không mở được mục này.');
    }
  }

  function taoMuc(ma) {
    const ten = h('span', { class: 'khung-hai-ten' });
    const phu = h('span', { class: 'khung-hai-phu chu-phu' });
    const so = h('span', { class: 'khung-hai-so' });
    const nut = h('button', {
      class: 'khung-hai-muc',
      type: 'button',
      'data-ngan': ma,
      onclick: () => { void chonTuNguoiDung(ma); },
    }, h('span', { class: 'khung-hai-chu' }, ten, phu), so);
    const luaChon = h('option', { value: ma });
    return { nut, ten, phu, so, luaChon, maGoc: ma };
  }

  function datNhom(nhomMoi = []) {
    const cu = maChon;
    const nhomCon = new Set();
    const mucCon = new Set();
    const thuTuMoi = [];
    let viTriNhom = 0;

    for (const [i, n] of (Array.isArray(nhomMoi) ? nhomMoi : []).entries()) {
      if (!n || !Array.isArray(n.muc)) continue;
      const ds = n.muc.filter((m) => {
        if (!m || m.ma === null || m.ma === undefined) return false;
        const ma = String(m.ma);
        if (!ma || mucCon.has(ma)) return false;
        mucCon.add(ma);
        return true;
      });
      if (!ds.length) continue;

      const khoa = n.ma != null ? String(n.ma) : `${i}:${n.ten || ''}`;
      nhomCon.add(khoa);
      let khoi = cacNhom.get(khoa);

      if (!khoi) {
        const ten = h('div', { class: 'khung-hai-ten-nhom' });
        const muc = h('div', { class: 'khung-hai-ds' });
        const vung = h('section', { class: 'khung-hai-nhom' }, ten, muc);
        const luaChon = h('optgroup', { label: n.ten || nhan });
        khoi = { ten, muc, vung, luaChon };
        cacNhom.set(khoa, khoi);
      }

      datChu(khoi.ten, n.ten);
      khoi.ten.hidden = !coChu(n.ten);
      khoi.luaChon.label = n.ten || nhan;
      datDungCho(trai, khoi.vung, viTriNhom);
      datDungCho(sel, khoi.luaChon, viTriNhom);
      viTriNhom++;

      for (const [j, m] of ds.entries()) {
        const ma = String(m.ma);
        let dong = cacMuc.get(ma);
        if (!dong) {
          dong = taoMuc(ma);
          cacMuc.set(ma, dong);
        }
        dong.maGoc = m.ma;
        datChu(dong.ten, m.ten || ma);
        datChu(dong.phu, m.phu);
        dong.phu.hidden = !coChu(m.phu);
        datSo(dong.so, m.so, m.canhBao);

        const phanSo = coChu(m.so) ? ` (${m.so})` : '';
        const canhBao = m.canhBao && coChu(m.so) ? ', cần chú ý' : '';
        datChu(dong.luaChon, `${m.ten || ma}${phanSo}${canhBao}`);

        if (m.canhBao && coChu(m.so)) {
          dong.so.setAttribute('aria-label', `${m.so}, cần chú ý`);
        } else {
          dong.so.removeAttribute('aria-label');
        }

        datDungCho(khoi.muc, dong.nut, j);
        datDungCho(khoi.luaChon, dong.luaChon, j);
        thuTuMoi.push(m);
      }
    }

    for (const [ma, dong] of cacMuc) {
      if (mucCon.has(ma)) continue;
      dong.nut.remove();
      dong.luaChon.remove();
      cacMuc.delete(ma);
    }

    for (const [khoa, khoi] of cacNhom) {
      if (nhomCon.has(khoa)) continue;
      khoi.vung.remove();
      khoi.luaChon.remove();
      cacNhom.delete(khoa);
    }

    dsMuc = thuTuMoi;
    dongBoChon(true, cu);
    return goc;
  }

  sel.addEventListener('change', () => {
    void chonTuNguoiDung(sel.value);
  });

  trai.addEventListener('keydown', (e) => {
    if (e.altKey || e.ctrlKey || e.metaKey || e.isComposing || e.defaultPrevented) return;
    if (!['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(e.key)) return;
    const nut = e.target.closest('.khung-hai-muc');
    if (!nut) return;
    const ds = [...trai.querySelectorAll('.khung-hai-muc')];
    if (!ds.length) return;

    e.preventDefault();
    let i = ds.indexOf(nut);
    if (e.key === 'Home') i = 0;
    else if (e.key === 'End') i = ds.length - 1;
    else i = (i + (e.key === 'ArrowDown' ? 1 : -1) + ds.length) % ds.length;

    ds[i].focus({ preventScroll: true });
    const a = trai.getBoundingClientRect();
    const b = ds[i].getBoundingClientRect();
    if (b.top < a.top) trai.scrollTop += b.top - a.top;
    else if (b.bottom > a.bottom) trai.scrollTop += b.bottom - a.bottom;
  });

  goc.datChon = datChon;
  goc.datThan = datThan;
  goc.datNhom = datNhom;
  goc.huy = () => {
    luotDoi++;
    cancelAnimationFrame(khungCuon);
  };

  datNhom(nhom);
  datThan(than);
  return goc;
}

export function hangMuc({ ten, phu, phai, bam, trangThai } = {}) {
  const laNut = typeof bam === 'function';
  const mau = ['tot', 'cho', 'loi', 'tat'].includes(trangThai)
    ? ` trang-thai-${trangThai}` : '';

  const trai = h('span', { class: 'hang-muc-trai' },
    h('span', { class: 'hang-muc-ten' }, ten || ''),
    coChu(phu) ? h('span', { class: 'hang-muc-phu chu-phu' }, phu) : null);

  const benPhai = coChu(phai)
    ? h('span', { class: `hang-muc-phai${mau}` }, phai) : null;

  return h(laNut ? 'button' : 'div', {
    class: 'hang-muc',
    type: laNut ? 'button' : undefined,
    onclick: laNut ? (e) => goiThaoTac(bam, e) : undefined,
  }, trai, benPhai);
}

export function oSo({ nhan, so, donVi, phu, bam, chon = false } = {}) {
  const laNut = typeof bam === 'function';
  const giaTri = coChu(so) ? so : '—';

  return h(laNut ? 'button' : 'div', {
    class: `o-so${chon ? ' chon' : ''}`,
    type: laNut ? 'button' : undefined,
    'aria-pressed': laNut ? String(!!chon) : undefined,
    onclick: laNut ? (e) => goiThaoTac(bam, e) : undefined,
  },
  h('span', { class: 'o-so-gia-tri' },
    h('strong', { class: 'o-so-so' }, giaTri),
    coChu(donVi) ? h('span', { class: 'o-so-don-vi' }, donVi) : null),
  h('span', { class: 'o-so-chu' },
    h('span', { class: 'o-so-nhan' }, nhan || ''),
    coChu(phu) ? h('span', { class: 'o-so-phu chu-phu' }, phu) : null));
}

export function cho(chu = 'Đang tải…') {
  return h('div', {
    class: 'dang-cho chu-phu',
    role: 'status',
    'aria-live': 'polite',
  }, chu || 'Đang tải…');
}

export function mo404(e) {
  const ma = Number(e?.ma ?? e?.status ?? e?.response?.status);
  return ma === 404 || ma === 501;
}

// Ghi nhớ nút mở, kể cả khi trình duyệt không đặt tiêu điểm lúc chạm.
let nutVuaBam = null;
let luotBam = 0;

document.addEventListener('click', (e) => {
  const nut = e.target instanceof Element
    ? e.target.closest('button,a[href],input,select,textarea,[tabindex],[role="button"]')
    : null;
  if (!nut) return;
  const luot = ++luotBam;
  nutVuaBam = nut;
  setTimeout(() => {
    if (luot === luotBam) nutVuaBam = null;
  }, 0);
}, true);

function nutDangMo() {
  return nutVuaBam?.isConnected ? nutVuaBam : document.activeElement;
}

function hopTren() {
  return [...document.querySelectorAll('dialog[open]')].at(-1) || null;
}

const hopDangMo = new WeakMap();
const mocDienThoai = window.matchMedia('(max-width: 767px)');

function hopTrenCung() {
  const hop = hopTren();
  return hop ? hopDangMo.get(hop) || null : null;
}

function ngoaiHop(e, dlg) {
  if (e.target !== dlg) return false;
  const r = dlg.getBoundingClientRect();
  return e.clientX < r.left || e.clientX > r.right
    || e.clientY < r.top || e.clientY > r.bottom;
}

// Lấy lại danh sách mỗi lần bấm Tab vì nội dung có thể vừa thay đổi.
function cacNutTrong(vung) {
  const mau = [
    'button', 'a[href]', 'input', 'select', 'textarea',
    '[tabindex]', '[contenteditable="true"]', 'summary',
    'audio[controls]', 'video[controls]',
  ].join(',');

  return [...vung.querySelectorAll(mau)].filter((n) => {
    if (n.tabIndex < 0 || n.matches(':disabled')) return false;
    if (n.closest('[hidden],[inert],[aria-hidden="true"]')) return false;
    if (!n.getClientRects().length) return false;
    return getComputedStyle(n).visibility !== 'hidden';
  });
}

function giuTab(e, vung) {
  if (e.key !== 'Tab' || e.defaultPrevented || e.isComposing) return;
  if (e.altKey || e.ctrlKey || e.metaKey) return;

  const ds = cacNutTrong(vung);
  if (!ds.length) {
    e.preventDefault();
    traTieuDiem(vung);
    return;
  }

  const i = ds.indexOf(document.activeElement);
  if (e.shiftKey && i <= 0) {
    e.preventDefault();
    ds.at(-1).focus();
  } else if (!e.shiftKey && (i < 0 || i === ds.length - 1)) {
    e.preventDefault();
    ds[0].focus();
  }
}

// Esc phải hoạt động cả khi đang nhập trong ô tìm kiếm.
// Không chỉ dựa vào sự kiện huỷ tự phát của trình duyệt.
// Một lần bấm chỉ đóng hộp trên cùng, không đóng cả hộp bên dưới.
function ganPhimHop(dlg, khiThoat, signal) {
  function khiPhim(e) {
    if (e.defaultPrevented || e.isComposing || e.keyCode === 229) return;
    if (!dlg.open || hopTren() !== dlg) return;
    if (e.altKey || e.ctrlKey || e.metaKey) return;

    if (e.key === 'Escape' || e.key === 'Esc') {
      if (e.shiftKey) return;

      // Để trình duyệt thoát toàn màn hình trước khi đóng hộp.
      if (document.fullscreenElement || document.webkitFullscreenElement) return;

      e.preventDefault();
      e.stopPropagation();
      if (e.repeat) return;
      khiThoat();
      return;
    }

    if (e.key === 'Tab') giuTab(e, dlg);
  }

  // Nghe từ đầu đường đi của phím. Ô tìm không được lấy Esc để
  // xoá từ khoá trước khi bảng có cơ hội xử lý.
  document.addEventListener('keydown', khiPhim, {
    capture: true,
    signal,
  });

  // Vẫn nhận thao tác đóng từ hệ điều hành và trình duyệt.
  dlg.addEventListener('cancel', (e) => {
    e.preventDefault();
    if (dlg.open && hopTren() === dlg) khiThoat();
  }, { signal });
}

// Chỉ đóng khi cả lúc đặt tay và lúc nhấc tay đều ở ngoài hộp.
function ganBamNen(dlg, dong, signal) {
  let batDauNgoai = false;

  dlg.addEventListener('pointerdown', (e) => {
    batDauNgoai = ngoaiHop(e, dlg);
  }, { signal });

  dlg.addEventListener('pointercancel', () => {
    batDauNgoai = false;
  }, { signal });

  dlg.addEventListener('click', (e) => {
    const canDong = batDauNgoai && ngoaiHop(e, dlg)
      && dlg.open && hopTren() === dlg;
    batDauNgoai = false;
    if (canDong) dong();
  }, { signal });
}

// Một hộp chi tiết có thể chứa nhiều bậc.
// Hộp xác nhận là hộp riêng để khoá phần đang chờ xác nhận.
function taoHop(thamSo, { xacNhan = false } = {}) {
  const truoc = nutDangMo();
  const hopCha = hopTren();
  const dlg = h('dialog', {
    class: 'popup',
    'aria-modal': 'true',
    'aria-label': thamSo.ten || 'Hộp thoại',
  });
  const cacBac = [];
  const huySuKien = new AbortController();
  const signal = huySuKien.signal;
  let daDong = false;
  let khungDo = 0;
  let bacHienTai = null;
  let theoDoiNoiDung = null;
  let theoDoiCo = null;
  let dangDatCo = false;

  function dangMo() {
    return !daDong && dlg.open;
  }

  function dong() {
    if (daDong) return;
    if (dlg.open) dlg.close();
    else donHop();
  }

  function datRong(rong) {
    // Chỉ nhận con số thật: Number(true) là 1, từng làm popup hẹp 1px.
    const so = typeof rong === 'number' ? rong : NaN;
    if (Number.isFinite(so) && so >= 200) {
      dlg.style.setProperty('--rong-popup', `${so}px`);
    } else {
      dlg.style.removeProperty('--rong-popup');
    }
  }

  function henDo() {
    if (daDong || khungDo) return;
    khungDo = requestAnimationFrame(doHop);
  }

  function datBien(ten, giaTri) {
    if (dlg.style.getPropertyValue(ten) !== giaTri) {
      dlg.style.setProperty(ten, giaTri);
    }
  }

  // Luôn tạo sẵn hai nút. Khi xoay máy, gắn đúng nút cần dùng.
  // Không để một nút ẩn nhận tiêu điểm trước nút đang hiện.
  function dongBoNutDong(bac) {
    if (!bac) return;
    const laAnh = dlg.classList.contains('popup-xem-anh');
    const laNhac = !!bac.than.querySelector('.trinh-phat audio');
    const dungMuiTen = !xacNhan && mocDienThoai.matches
      && (bac.laCon || laAnh || laNhac);
    const coQuay = bac.laCon || dungMuiTen;
    const coX = !dungMuiTen;
    const dangChon = document.activeElement;
    const doiTieuDiem = (dangChon === bac.nutQuay && !coQuay)
      || (dangChon === bac.nutX && !coX);

    if (coQuay) {
      bac.nutQuay.hidden = false;
      if (bac.nutQuay.parentElement !== bac.dau) {
        bac.dau.prepend(bac.nutQuay);
      }
    } else {
      bac.nutQuay.remove();
    }

    if (coX) {
      bac.nutX.hidden = false;
      if (bac.nutX.parentElement !== bac.dau) {
        bac.dau.append(bac.nutX);
      }
    } else {
      bac.nutX.remove();
    }

    if (doiTieuDiem && dangMo() && hopTren() === dlg) {
      traTieuDiem(coQuay ? bac.nutQuay : bac.nutX);
    }
  }

  function nutDau(bac) {
    return bac.nutQuay.parentElement === bac.dau ? bac.nutQuay : bac.nutX;
  }

  function doHop() {
    khungDo = 0;
    if (!dangMo() || !bacHienTai || dangDatCo) return;

    dangDatCo = true;
    try {
      const vv = window.visualViewport;
      const cao = vv?.height || window.innerHeight;
      const rong = vv?.width || window.innerWidth;
      const leTren = vv?.offsetTop || 0;
      const leTrai = vv?.offsetLeft || 0;

      datBien('--cao-vung-nhin', `${Math.round(cao)}px`);
      datBien('--rong-vung-nhin', `${Math.round(rong)}px`);
      datBien('--tren-vung-nhin', `${Math.round(leTren)}px`);
      datBien('--trai-vung-nhin', `${Math.round(leTrai)}px`);

      const bac = bacHienTai;
      const than = bac.than;
      const laAnh = dlg.classList.contains('popup-xem-anh');
      const hep = rong < 820 || cao <= 480;

      dlg.classList.toggle('popup-thap', cao <= 480);
      dlg.classList.toggle('popup-hep', hep);
      dongBoNutDong(bac);

      if (!laAnh && bac.phu) {
        const hao = bac.dau.getBoundingClientRect().height
          + (bac.chan?.getBoundingClientRect().height || 0);
        const gioiHan = hep ? cao * 0.75 : cao * 0.92;
        const caoPhu = bac.phu.getBoundingClientRect().height;
        const daChuyen = bac.phu.parentElement === than;
        const tong = daChuyen ? hao + caoPhu : hao;
        const canChuyen = tong > gioiHan - 84;

        if (canChuyen && !daChuyen) {
          bac.phu.classList.add('popup-phu-trong-than');
          than.prepend(bac.phu);
        } else if (!canChuyen && daChuyen && tong < gioiHan - 108) {
          bac.phu.classList.remove('popup-phu-trong-than');
          bac.tieuDe.append(bac.phu);
        }
      }

      const conDuoi = than.scrollHeight - than.clientHeight - than.scrollTop;
      than.classList.toggle('popup-con-duoi', !laAnh && conDuoi > 3);
      than.classList.toggle('popup-co-cuon', than.scrollHeight > than.clientHeight + 2);
    } finally {
      dangDatCo = false;
    }
  }

  function dungTheoDoi() {
    theoDoiNoiDung?.disconnect();
    theoDoiCo?.disconnect();
    theoDoiNoiDung = null;
    theoDoiCo = null;
  }

  function theoDoiBac(bac) {
    dungTheoDoi();
    theoDoiNoiDung = new MutationObserver(henDo);
    theoDoiNoiDung.observe(bac.than, {
      subtree: true,
      childList: true,
      characterData: true,
    });

    theoDoiCo = new ResizeObserver(henDo);
    theoDoiCo.observe(dlg);
    theoDoiCo.observe(bac.dau);
    theoDoiCo.observe(bac.than);
    if (bac.chan) theoDoiCo.observe(bac.chan);
    henDo();
  }

  function taoBac({ ten, phu, than, chan, rong } = {}, laCon = false) {
    const nutQuay = h('button', {
      class: 'nut nut-icon nut-quay-lai-popup',
      type: 'button',
      'data-bam': 'quay-lai',
      'aria-label': 'Quay lại',
      title: 'Quay lại',
      onclick: () => {
        if (!ra()) dong();
      },
    }, bieuTuong('trai'));

    const nutX = h('button', {
      class: 'nut nut-icon nut-dong-popup',
      type: 'button',
      'data-bam': 'dong',
      'aria-label': 'Đóng',
      title: 'Đóng',
      onclick: dong,
    }, bieuTuong('dong'));

    const chuPhu = coChu(phu)
      ? h('div', { class: 'chu-phu popup-phu' }, phu) : null;

    const tieuDe = h('div', { class: 'tieu-de' },
      h('h2', {}, ten || ''), chuPhu);

    const dau = h('div', { class: 'popup-dau' }, tieuDe);
    const ruot = h('div', { class: 'popup-than' }, than);
    const chanHop = coChu(chan) && (!Array.isArray(chan) || chan.length)
      ? h('div', { class: 'popup-chan' }, chan) : null;

    const vung = laCon ? h('div', { class: 'popup-ruot' }) : dlg;
    if (laCon) {
      vung.append(dau, ruot);
      if (chanHop) vung.append(chanHop);
    }

    const bac = {
      ten: ten || 'Hộp thoại',
      rong,
      dau,
      than: ruot,
      chan: chanHop,
      phu: chuPhu,
      tieuDe,
      nutQuay,
      nutX,
      vung,
      laCon,
      viTri: 0,
      tieuDiem: null,
      manh: document.createDocumentFragment(),
      lop: 'popup',
      kieu: null,
      daDong: false,
      khiRa: new Set(),
      theoDoiLop: null,
    };

    ruot.addEventListener('scroll', () => {
      if (bac === bacHienTai) henDo();
    }, { passive: true });

    ruot.addEventListener('load', () => {
      if (bac === bacHienTai) henDo();
    }, true);

    return bac;
  }

  function dongBoLopCon(bac) {
    if (!bac.laCon || bac !== bacHienTai) return;
    const lop = [...bac.vung.classList].filter((x) => x !== 'popup-ruot');
    const moi = ['popup', 'popup-co-bac-con', ...lop].join(' ');
    const cu = [...dlg.classList]
      .filter((x) => x !== 'popup-thap' && x !== 'popup-hep')
      .join(' ');

    if (moi !== cu) {
      const thap = dlg.classList.contains('popup-thap');
      const hep = dlg.classList.contains('popup-hep');
      dlg.className = moi;
      if (thap) dlg.classList.add('popup-thap');
      if (hep) dlg.classList.add('popup-hep');
    }
    dongBoNutDong(bac);
    henDo();
  }

  function luuBac(bac) {
    bac.viTri = bac.than.scrollTop;
    const nut = nutDangMo();
    bac.tieuDiem = nut && dlg.contains(nut) ? nut : document.activeElement;
    bac.lop = dlg.className;
    bac.kieu = dlg.getAttribute('style');
    bac.theoDoiLop?.disconnect();
    bac.theoDoiLop = null;
    while (dlg.firstChild) bac.manh.append(dlg.firstChild);
  }

  function hienBac(bac, khoiPhuc = false) {
    bacHienTai = bac;
    dlg.setAttribute('aria-label', bac.ten);

    if (khoiPhuc) {
      dlg.className = bac.lop || 'popup';
      if (bac.kieu === null) dlg.removeAttribute('style');
      else dlg.setAttribute('style', bac.kieu);
      dlg.append(bac.manh);
    } else {
      dlg.className = bac.laCon ? 'popup popup-co-bac-con' : 'popup';
      datRong(bac.rong);
      if (bac.laCon) {
        dlg.append(bac.vung);
      } else {
        dlg.append(bac.dau, bac.than);
        if (bac.chan) dlg.append(bac.chan);
      }
    }

    if (bac.laCon) {
      dongBoLopCon(bac);
      bac.theoDoiLop = new MutationObserver(() => dongBoLopCon(bac));
      bac.theoDoiLop.observe(bac.vung, {
        attributes: true,
        attributeFilter: ['class'],
      });
    }

    dongBoNutDong(bac);
    theoDoiBac(bac);

    if (!dlg.open) return;
    if (khoiPhuc) {
      bac.than.scrollTop = bac.viTri;
      if (!traTieuDiem(bac.tieuDiem)) traTieuDiem(nutDau(bac));
      requestAnimationFrame(() => {
        if (dangMo() && bacHienTai === bac) {
          bac.than.scrollTop = bac.viTri;
          henDo();
        }
      });
    } else {
      bac.than.scrollTop = 0;
      traTieuDiem(nutDau(bac));
    }
  }

  function baoDongBac(bac) {
    if (!bac || bac.daDong) return;
    bac.daDong = true;
    bac.theoDoiLop?.disconnect();
    bac.theoDoiLop = null;
    for (const ham of bac.khiRa) goiThaoTac(ham);
    bac.khiRa.clear();

    if (bac.laCon) {
      bac.vung.dispatchEvent(new Event('close'));
      bac.vung.remove();
    }
  }

  function vao(noiDung = {}) {
    if (!dangMo() || xacNhan || hopTren() !== dlg) return null;
    const cu = bacHienTai;
    dungTheoDoi();
    luuBac(cu);
    cacBac.push(cu);

    const bac = taoBac({
      ...noiDung,
      rong: noiDung.rong ?? cu.rong,
    }, true);

    hienBac(bac);
    return tayCam(bac);
  }

  function ra() {
    if (!dangMo() || !cacBac.length) return false;
    const cu = bacHienTai;
    dungTheoDoi();
    const truocDo = cacBac.pop();
    dlg.replaceChildren();
    hienBac(truocDo, true);
    baoDongBac(cu);
    return true;
  }

  function dongDenBac(bac) {
    if (!dangMo() || bac.daDong) return;
    if (!bac.laCon) {
      dong();
      return;
    }
    if (bac !== bacHienTai && !cacBac.includes(bac)) return;
    while (bacHienTai !== bac && cacBac.length) ra();
    if (bacHienTai === bac) ra();
  }

  function tayCam(bac) {
    return {
      phanTu: bac.vung,
      dong: () => dongDenBac(bac),
      vao: (noiDung) => {
        if (bac.daDong) return null;
        return vao(noiDung);
      },
      ra,
      khiRa: (ham) => {
        if (typeof ham !== 'function') return;
        if (bac.daDong) goiThaoTac(ham);
        else bac.khiRa.add(ham);
      },
      dangHien: () => dangMo() && bacHienTai === bac && hopTren() === dlg,
    };
  }

  function donHop() {
    if (daDong) return;
    daDong = true;
    cancelAnimationFrame(khungDo);
    dungTheoDoi();
    huySuKien.abort();
    hopDangMo.delete(dlg);
    dlg.remove();

    // Trả tiêu điểm trước. Phần xem ảnh có thể chọn mục mới hơn.
    const tren = hopTren();
    if (!tren || tren.contains(truoc)) traTieuDiem(truoc);

    baoDongBac(bacHienTai);
    while (cacBac.length) baoDongBac(cacBac.pop());
  }

  const bacDau = taoBac(thamSo);
  const dieuKhien = { vao, ra, dong, dangMo, xacNhan };
  hopDangMo.set(dlg, dieuKhien);

  ganPhimHop(dlg, () => {
    if (!ra()) dong();
  }, signal);
  ganBamNen(dlg, dong, signal);

  dlg.addEventListener('close', donHop, { once: true });

  if (hopCha) {
    hopCha.addEventListener('close', dong, { once: true, signal });
  }

  mocDienThoai.addEventListener('change', () => {
    dongBoNutDong(bacHienTai);
    henDo();
  }, { signal });

  window.addEventListener('resize', henDo, { passive: true, signal });
  window.visualViewport?.addEventListener('resize', henDo, { passive: true, signal });
  window.visualViewport?.addEventListener('scroll', henDo, { passive: true, signal });

  hienBac(bacDau);
  document.body.append(dlg);

  try {
    dlg.showModal();
    traTieuDiem(nutDau(bacDau));
    henDo();
  } catch {
    donHop();
  }

  return tayCam(bacDau);
}

export function popup({ ten, phu, than, chan, rong } = {}) {
  const thamSo = { ten, phu, than, chan, rong };
  const hop = hopTrenCung();
  if (hop?.dangMo() && !hop.xacNhan) {
    const con = hop.vao(thamSo);
    if (con) return con;
  }
  return taoHop(thamSo);
}

// Bảng bên phải dùng hộp thoại thật để trình duyệt khoá nền.
// Giữ nguyên các lớp và sự kiện đóng mà các trang đang dùng.
export function bangPhai({ ten, than } = {}) {
  const truoc = nutDangMo();
  const cha = hopTren();
  const bang = h('dialog', {
    class: 'bang-phai',
    'aria-modal': 'true',
    'aria-label': ten || 'Bảng chi tiết',
  });

  const huy = new AbortController();
  const signal = huy.signal;
  let daDong = false;

  function dong() {
    if (daDong) return;
    if (bang.open) bang.close();
    don();
  }

  function don() {
    if (daDong) return;
    daDong = true;
    huy.abort();
    bang.remove();

    const tren = hopTren();
    if (!tren || tren.contains(truoc)) traTieuDiem(truoc);
  }

  const quay = h('button', {
    class: 'nut',
    type: 'button',
    'data-bam': 'quay-lai',
    'aria-label': 'Quay lại',
    title: 'Quay lại',
    onclick: dong,
  }, bieuTuong('trai', 18), 'Quay lại');

  bang.append(
    h('div', { class: 'dau-bang' }, quay, h('h2', {}, ten || '')),
    h('div', { class: 'than-bang' }, than),
  );

  ganPhimHop(bang, dong, signal);
  ganBamNen(bang, dong, signal);

  bang.addEventListener('close', don, { once: true });
  if (cha) cha.addEventListener('close', dong, { once: true, signal });

  document.body.append(bang);
  try {
    bang.showModal();
    traTieuDiem(quay);
  } catch {
    don();
  }

  return { dong, phanTu: bang };
}

// Hộp xác nhận khoá hộp bên dưới, không tháo nội dung đang phát.
// Chỉ nút đồng ý trả về đúng. Esc, đóng và bấm nền đều là huỷ.
export function hoi({ ten, chu, nut, nguyHiem } = {}) {
  return new Promise((xong) => {
    let daTra = false;
    let dongY = false;
    let p = null;

    function tra(v) {
      if (daTra || !p?.dangHien()) return;
      dongY = !!v;
      p.dong();
    }

    function khiRa() {
      if (daTra) return;
      daTra = true;
      xong(dongY);
    }

    const huy = h('button', {
      class: 'nut',
      type: 'button',
      'data-bam': 'huy',
      onclick: () => tra(false),
    }, 'Huỷ');

    const xacNhan = h('button', {
      class: nguyHiem ? 'nut nut-nguy-dam' : 'nut nut-chinh',
      type: 'button',
      'data-bam': 'xac-nhan',
      onclick: () => tra(true),
    }, nut || 'Đồng ý');

    try {
      p = taoHop({
        ten: ten || 'Xác nhận',
        than: h('div', { class: 'hoi-noi-dung' }, chu || ''),
        chan: [huy, xacNhan],
        rong: 460,
      }, { xacNhan: true });
      p.khiRa(khiRa);
      if (!daTra) traTieuDiem(huy);
    } catch {
      khiRa();
    }
  });
}

const dinhDangGio = (giay) => {
  if (!Number.isFinite(giay) || giay < 0) giay = 0;
  const p = Math.floor(giay / 60);
  const s = Math.floor(giay % 60);
  return `${p}:${String(s).padStart(2, '0')}`;
};

const KHOA_TIENG = 'web2api_tieng';
const KHOA_TIENG_CUOI = 'web2api_tieng_cuoi';

// Trình phát không tự phát khi vừa mở.
export function trinhPhat({
  src, loai, ten, bia, phongTo, khongPhongTo, lapSan,
} = {}) {
  const laVideo = loai === 'video';
  const media = h(laVideo ? 'video' : 'audio', {
    src,
    preload: 'metadata',
    playsinline: true,
    poster: laVideo && bia ? bia : undefined,
    'aria-label': ten || (laVideo ? 'Video' : 'Nhạc'),
  });

  const huySuKien = new AbortController();
  const signal = huySuKien.signal;
  let daHuy = false;
  let dangMoLon = null;
  let tiengNho = 0.8;
  let tiengCuoi = 0.8;
  let nutLap = null;
  let oTocDo = null;

  media.loop = !!lapSan;

  try {
    const v = parseFloat(localStorage.getItem(KHOA_TIENG));
    const cu = parseFloat(localStorage.getItem(KHOA_TIENG_CUOI));
    if (Number.isFinite(v)) tiengNho = Math.min(1, Math.max(0, v));
    if (Number.isFinite(cu) && cu > 0 && cu <= 1) tiengCuoi = cu;
  } catch {
    // Vẫn nghe được khi máy không cho lưu.
  }

  if (tiengNho > 0) tiengCuoi = tiengNho;

  try {
    media.volume = tiengNho;
    if (tiengNho === 0) media.muted = true;
  } catch {
    // Một số máy chỉ cho chỉnh tiếng bằng phím cứng.
  }

  const nutPhat = h('button', {
    class: 'nut nut-icon',
    type: 'button',
    'data-bam': 'phat',
    'aria-label': 'Phát',
  }, bieuTuong('phat'));

  const thanhTua = h('input', {
    type: 'range',
    min: 0,
    max: 1000,
    value: 0,
    'data-thanh': 'tua',
    'aria-label': 'Tua',
  });

  const chuGio = h('span', { class: 'thoi-gian' }, '0:00 / 0:00');

  const nutTieng = h('button', {
    class: 'nut nut-icon',
    type: 'button',
    'data-bam': 'tieng',
    'aria-label': 'Tắt tiếng',
  }, bieuTuong('tieng'));

  const thanhTieng = h('input', {
    type: 'range',
    min: 0,
    max: 100,
    value: Math.round(tiengNho * 100),
    'data-thanh': 'tieng',
    'aria-label': 'Mức tiếng',
  });

  function luuTieng() {
    try {
      localStorage.setItem(KHOA_TIENG, String(media.volume));
      localStorage.setItem(KHOA_TIENG_CUOI, String(tiengCuoi));
    } catch {
      // Không bắt buộc phải lưu mức tiếng.
    }
  }

  function vePhat() {
    if (daHuy) return;
    const dang = !media.paused && !media.ended;
    nutPhat.replaceChildren(bieuTuong(dang ? 'dung' : 'phat'));
    nutPhat.setAttribute('aria-label', dang ? 'Dừng' : 'Phát');
    nutPhat.title = dang ? 'Dừng' : 'Phát';
  }

  function veGio() {
    if (daHuy) return;
    const hienTai = dinhDangGio(media.currentTime);
    const tong = dinhDangGio(media.duration);
    chuGio.textContent = `${hienTai} / ${tong}`;
    thanhTua.setAttribute('aria-valuetext', `${hienTai} trên ${tong}`);

    if (Number.isFinite(media.duration) && media.duration > 0) {
      thanhTua.disabled = false;
      thanhTua.value = String(Math.round(media.currentTime / media.duration * 1000));
    } else {
      thanhTua.disabled = true;
      thanhTua.value = '0';
    }
  }

  function veTieng() {
    if (daHuy) return;
    if (media.volume > 0) tiengCuoi = media.volume;
    const tat = media.muted || media.volume === 0;
    const nhan = tat ? 'Bật tiếng' : 'Tắt tiếng';
    nutTieng.replaceChildren(bieuTuong(tat ? 'tat-tieng' : 'tieng'));
    nutTieng.setAttribute('aria-label', nhan);
    nutTieng.title = nhan;
    thanhTieng.value = String(Math.round(media.volume * 100));
  }

  function veLap() {
    if (daHuy || !nutLap) return;
    nutLap.setAttribute('aria-pressed', String(media.loop));
    nutLap.classList.toggle('nut-chinh', media.loop);
  }

  function veTocDo() {
    if (!oTocDo || daHuy) return;
    const sel = oTocDo.querySelector('select');
    const gt = String(media.playbackRate);
    if ([...sel.options].some((o) => o.value === gt)) sel.value = gt;
  }

  function dongBo() {
    vePhat();
    veGio();
    veTieng();
    veLap();
    veTocDo();
  }

  function phat() {
    if (daHuy) return;
    try {
      const ketQua = media.play();
      if (ketQua && typeof ketQua.catch === 'function') {
        ketQua.catch((e) => {
          if (daHuy || e?.name === 'AbortError') return;
          if (media.isConnected) toast('Không phát được. Vui lòng thử lại.');
          vePhat();
        });
      }
    } catch {
      if (!daHuy && media.isConnected) toast('Không phát được. Vui lòng thử lại.');
      vePhat();
    }
  }

  nutPhat.addEventListener('click', () => {
    if (media.paused) phat();
    else media.pause();
  }, { signal });

  thanhTua.addEventListener('input', () => {
    if (!Number.isFinite(media.duration) || media.duration <= 0) return;
    try {
      media.currentTime = Number(thanhTua.value) / 1000 * media.duration;
    } catch {
      // Tệp chưa cho tua. Hiện lại vị trí đang phát.
    }
    veGio();
  }, { signal });

  nutTieng.addEventListener('click', () => {
    const tat = media.muted || media.volume === 0;
    if (tat) {
      if (media.volume === 0) {
        try {
          media.volume = tiengCuoi > 0 ? tiengCuoi : 0.8;
        } catch {
          // Máy có thể dùng phím cứng để chỉnh tiếng.
        }
      }
      media.muted = false;
      if (media.volume > 0) luuTieng();
    } else {
      tiengCuoi = media.volume;
      media.muted = true;
      luuTieng();
    }
    veTieng();
  }, { signal });

  thanhTieng.addEventListener('input', () => {
    const moi = Math.min(1, Math.max(0, Number(thanhTieng.value) / 100));
    if (media.volume > 0) tiengCuoi = media.volume;
    try {
      media.volume = moi;
    } catch {
      // Máy có thể không cho thay đổi âm lượng.
    }
    media.muted = moi === 0;
    if (media.volume > 0 && moi > 0) tiengCuoi = media.volume;
    luuTieng();
    veTieng();
  }, { signal });

  for (const su of ['play', 'pause', 'ended']) {
    media.addEventListener(su, () => {
      vePhat();
      veGio();
    }, { signal });
  }

  for (const su of ['timeupdate', 'loadedmetadata', 'durationchange']) {
    media.addEventListener(su, veGio, { signal });
  }
  media.addEventListener('volumechange', veTieng, { signal });
  media.addEventListener('ratechange', veTocDo, { signal });

  if (!laVideo) {
    nutLap = h('button', {
      class: 'nut nut-icon',
      type: 'button',
      'data-bam': 'lap',
      'aria-label': 'Lặp lại',
      'aria-pressed': String(media.loop),
      title: 'Lặp lại',
    }, bieuTuong('lap'));

    nutLap.addEventListener('click', () => {
      media.loop = !media.loop;
      veLap();
    }, { signal });
  }

  // Chép từng trạng thái riêng. Máy không cho đổi âm lượng vẫn phải
  // giữ đúng trạng thái tắt tiếng, lặp và tốc độ.
  function nhanTrangThai(nguon, mucCuoi) {
    media.muted = nguon.muted || nguon.volume === 0;
    media.loop = nguon.loop;

    if (Number.isFinite(mucCuoi) && mucCuoi > 0 && mucCuoi <= 1) {
      tiengCuoi = mucCuoi;
    }
    try {
      media.volume = nguon.volume;
    } catch {
      // Mức tiếng do máy quản lý.
    }
    try {
      media.playbackRate = nguon.playbackRate;
    } catch {
      // Máy chưa hỗ trợ tốc độ này.
    }
    dongBo();
  }

  function moLon() {
    if (daHuy || dangMoLon) return;
    const viTri = media.currentTime;
    const dangPhat = !media.paused && !media.ended;
    media.pause();

    const lon = trinhPhat({
      src,
      loai,
      ten,
      bia,
      phongTo: true,
      lapSan: media.loop,
    });

    lon.nhanTrangThai(media, tiengCuoi);

    const p = popup({
      ten: ten || (laVideo ? 'Video' : 'Nhạc'),
      than: lon,
      rong: 900,
    });

    dangMoLon = { p, lon };

    function datViTri() {
      if (daHuy || dangMoLon?.p !== p || !p.dangHien()) return;
      try {
        lon.media.currentTime = viTri;
      } catch {
        // Tệp chưa cho tua.
      }
      lon.dongBo();
      if (dangPhat) lon.phat();
    }

    if (lon.media.readyState >= 1) datViTri();
    else lon.media.addEventListener('loadedmetadata', datViTri, { once: true });

    function khiDongLon() {
      if (dangMoLon?.p !== p) return;
      dangMoLon = null;
      lon.media.removeEventListener('loadedmetadata', datViTri);

      if (!daHuy) {
        if (lon.media.readyState >= 1) {
          try {
            media.currentTime = lon.media.currentTime;
          } catch {
            // Giữ vị trí gần nhất nếu tệp chưa cho tua.
          }
        }
        nhanTrangThai(lon.media, lon.layTiengCuoi());
      }
      lon.huy();
    }

    p.khiRa(khiDongLon);
  }

  function toanManHinh() {
    if (daHuy || !laVideo) return;

    function duPhong() {
      if (daHuy) return;
      const mo = media.webkitEnterFullscreen || media.webkitEnterFullScreen;
      if (typeof mo !== 'function') {
        toast('Không mở được toàn màn hình.');
        return;
      }
      try {
        const kq = mo.call(media);
        if (kq && typeof kq.catch === 'function') {
          kq.catch(() => {
            if (!daHuy) toast('Không mở được toàn màn hình.');
          });
        }
      } catch {
        if (!daHuy) toast('Không mở được toàn màn hình.');
      }
    }

    const mo = media.requestFullscreen || media.webkitRequestFullscreen;
    if (typeof mo !== 'function') {
      duPhong();
      return;
    }
    try {
      const kq = mo.call(media);
      if (kq && typeof kq.catch === 'function') kq.catch(duPhong);
    } catch {
      duPhong();
    }
  }

  let dieuKhien;
  if (phongTo) {
    oTocDo = oXo({
      nhan: 'Tốc độ',
      muc: [0.5, 0.75, 1, 1.25, 1.5, 2].map((v) => ({
        gt: v,
        chu: `${String(v).replace('.', ',')}×`,
      })),
      gt: 1,
      doi: (v) => {
        try {
          media.playbackRate = Number(v);
        } catch {
          toast('Không đổi được tốc độ phát.');
        }
        veTocDo();
      },
    });
    oTocDo.classList.add('o-toc-do-phat');

    if (laVideo) {
      const coToanMan = !!(
        media.requestFullscreen || media.webkitRequestFullscreen
        || media.webkitEnterFullscreen || media.webkitEnterFullScreen
      );

      const nutToanMan = h('button', {
        class: 'nut',
        type: 'button',
        'data-bam': 'toan-man-hinh',
        onclick: toanManHinh,
      }, 'Toàn màn hình');

      dieuKhien = [
        nutPhat, thanhTua, chuGio, nutTieng, thanhTieng, oTocDo,
        coToanMan ? nutToanMan : null,
      ];
    } else {
      dieuKhien = [
        nutPhat,
        thanhTua,
        chuGio,
        h('div', { class: 'trinh-phat-tieng-lon' },
          nutTieng, thanhTieng, nutLap, oTocDo),
      ];
    }
  } else {
    dieuKhien = [
      nutPhat,
      thanhTua,
      chuGio,
      nutTieng,
      thanhTieng,
      nutLap,
      khongPhongTo ? null : h('button', {
        class: 'nut nut-icon',
        type: 'button',
        'data-bam': 'phong-to',
        'aria-label': 'Phóng to',
        title: 'Phóng to',
        onclick: moLon,
      }, bieuTuong('phong-to')),
    ];
  }

  const khung = h('div', { class: 'trinh-phat' },
    media,
    h('div', { class: 'dieu-khien' }, dieuKhien));

  khung.huy = () => {
    if (daHuy) return;
    daHuy = true;
    huySuKien.abort();

    if (dangMoLon) {
      const { p, lon } = dangMoLon;
      dangMoLon = null;
      lon.huy();
      p.dong();
    }

    try {
      media.pause();
      media.removeAttribute('src');
      media.load();
    } catch {
      // Không còn việc nào cần làm với tệp đã đóng.
    }
  };

  khung.media = media;
  khung.phat = phat;
  khung.dongBo = dongBo;
  khung.nhanTrangThai = nhanTrangThai;
  khung.layTiengCuoi = () => tiengCuoi;
  dongBo();

  return khung;
}

// Tìm đúng nút của ảnh, kể cả khi danh sách chỉ truyền địa chỉ ảnh.
function ghiNhoDanhSachAnh(danhSach, viTri, nutMo) {
  const goc = nutMo instanceof Element ? nutMo : null;
  const mucMo = goc?.closest('[data-chi-so]');
  const vung = goc?.closest(
    '.than-thu-vien,.ls-than,.than-bang,.popup-than,[data-danh-sach-anh],#noi-dung-tab',
  ) || document.querySelector('#noi-dung-tab');

  function nutCua(el) {
    if (!(el instanceof Element)) return null;
    const mau = 'button,a[href],[role="button"],[tabindex]';
    if (el.matches(mau) && !el.matches(':disabled')) return el;
    return el.querySelector('button:not(:disabled),a[href],[role="button"],[tabindex]')
      || el.closest(mau)
      || el;
  }

  function layCacMuc() {
    if (!vung) return [];
    const coChiSo = [...vung.querySelectorAll('[data-chi-so]')].filter((m) => (
      m.matches('img') || m.querySelector('img')
    ));
    if (coChiSo.length) return coChiSo;

    const ds = [...vung.querySelectorAll(
      '.luoi-anh-tv .the-muc,.luoi-lich-su button,.the-anh-ls,[data-muc-anh]',
    )];
    if (ds.length) return ds;

    return [...vung.querySelectorAll('img')].filter((anh) => (
      anh.closest('button,[role="button"],[tabindex]')
    ));
  }

  const mucBanDau = layCacMuc();
  const iMo = mucBanDau.findIndex((m) => m === mucMo || m === goc || m.contains(goc));
  const lech = iMo >= 0 && mucBanDau.length !== danhSach.length ? iMo - viTri : 0;
  const chiSoMo = mucMo ? Number(mucMo.dataset.chiSo) : NaN;
  const lechChiSo = Number.isInteger(chiSoMo) ? chiSoMo - viTri : 0;

  return (i) => {
    const muc = danhSach[i];
    const khaiBao = muc?.phanTu || muc?.nut || muc?.el;
    if (khaiBao instanceof Element && khaiBao.isConnected) return nutCua(khaiBao);
    if (!vung?.isConnected) return null;

    const ds = layCacMuc();
    const theoNguon = ds.find((el) => {
      const anh = el.matches('img') ? el : el.querySelector('img');
      if (!anh || !muc?.src) return false;
      return anh.getAttribute('src') === String(muc.src)
        || anh.currentSrc === String(muc.src);
    });
    if (theoNguon) return nutCua(theoNguon);

    if (ds.length === danhSach.length && ds[i]) return nutCua(ds[i]);

    const theoChiSo = ds.find((el) => (
      el.hasAttribute('data-chi-so')
      && Number(el.dataset.chiSo) === i + lechChiSo
    ));
    return nutCua(theoChiSo || ds[i + lech] || mucBanDau[i + lech]);
  };
}

// Xem ảnh, thu phóng và chuyển ảnh bằng bàn phím hoặc vuốt.
export function xemAnh({ ds, viTri = 0, chan, khiDong } = {}) {
  const danhSach = (Array.isArray(ds) ? ds : [])
    .map((m) => typeof m === 'string' ? { src: m, ten: '' } : m)
    .filter((m) => m && m.src);

  if (!danhSach.length) {
    return popup({
      ten: 'Xem ảnh',
      than: trong('Chưa có ảnh để xem.'),
    });
  }

  let i = Math.min(Math.max(0, Math.trunc(Number(viTri) || 0)), danhSach.length - 1);
  const nutMo = nutDangMo();
  const timNutAnh = ghiNhoDanhSachAnh(danhSach, i, nutMo);
  const nhieuAnh = danhSach.length > 1;
  let tyLe = 1;
  let daDiChuyen = false;
  let chamX = null;
  let chamY = null;
  let daDong = false;
  let khungPhong = 0;

  const anh = h('img', { alt: '', class: 'anh-xem-lon', draggable: 'false' });
  anh.style.margin = 'auto';
  anh.style.flexShrink = '0';

  const dem = nhieuAnh
    ? h('span', { class: 'chu-phu', 'aria-live': 'polite' }) : null;
  const tenAnh = h('div', { class: 'chu-nho ten-anh-xem' });
  const chanVung = h('div', { class: 'xem-anh-chan' });
  const vungAnh = h('div', {
    class: 'xem-anh-vung',
    tabindex: '0',
    'aria-label': 'Vùng xem ảnh',
  }, anh);

  const nutThu = h('button', {
    class: 'nut nut-icon',
    type: 'button',
    'aria-label': 'Thu nhỏ',
    title: 'Thu nhỏ',
  }, bieuTuong('thu-nho'));

  const nutGoc = h('button', {
    class: 'nut',
    type: 'button',
    'aria-label': 'Trở về kích thước ban đầu',
  }, '100%');

  const nutPhong = h('button', {
    class: 'nut nut-icon',
    type: 'button',
    'aria-label': 'Phóng to',
    title: 'Phóng to',
  }, bieuTuong('phong-to'));

  function veChan() {
    if (typeof chan === 'function') {
      try {
        thayCon(chanVung, chan(i));
      } catch (e) {
        loiThaoTac(e);
      }
    } else if (chan) {
      thayCon(chanVung, chan);
    }
  }

  function veTyLe(giuTam = false) {
    cancelAnimationFrame(khungPhong);
    const tamX = (vungAnh.scrollLeft + vungAnh.clientWidth / 2)
      / Math.max(1, vungAnh.scrollWidth);
    const tamY = (vungAnh.scrollTop + vungAnh.clientHeight / 2)
      / Math.max(1, vungAnh.scrollHeight);

    const phanTram = Math.round(tyLe * 100);
    const co = `${tyLe * 100}%`;
    anh.style.width = co;
    anh.style.height = co;
    anh.style.maxWidth = tyLe === 1 ? '100%' : 'none';
    anh.style.maxHeight = tyLe === 1 ? '100%' : 'none';

    nutThu.disabled = tyLe <= 0.25;
    nutPhong.disabled = tyLe >= 4;
    nutGoc.title = `Đang xem ở mức ${phanTram}%. Bấm để về 100%.`;
    nutGoc.setAttribute('aria-label', nutGoc.title);

    if (tyLe <= 1 || !giuTam) {
      vungAnh.scrollTop = 0;
      vungAnh.scrollLeft = 0;
    } else {
      khungPhong = requestAnimationFrame(() => {
        if (daDong || !vungAnh.isConnected) return;
        vungAnh.scrollLeft = tamX * vungAnh.scrollWidth - vungAnh.clientWidth / 2;
        vungAnh.scrollTop = tamY * vungAnh.scrollHeight - vungAnh.clientHeight / 2;
      });
    }
  }

  function ve() {
    const m = danhSach[i];
    if (!m || daDong) return;
    if (anh.getAttribute('src') !== String(m.src)) anh.src = m.src;
    anh.alt = m.ten || 'Ảnh';
    if (dem) dem.textContent = `${i + 1} trên ${danhSach.length}`;
    tenAnh.textContent = m.ten || '';
    tenAnh.hidden = !m.ten;
    veTyLe();
    veChan();
  }

  function di(buoc) {
    if (daDong || !nhieuAnh) return;
    i = (i + buoc + danhSach.length) % danhSach.length;
    tyLe = 1;
    daDiChuyen = true;
    ve();
  }

  nutThu.addEventListener('click', () => {
    tyLe = Math.max(0.25, tyLe / 1.25);
    if (Math.abs(tyLe - 1) < 0.001) tyLe = 1;
    veTyLe(true);
  });

  nutGoc.addEventListener('click', () => {
    tyLe = 1;
    veTyLe();
  });

  nutPhong.addEventListener('click', () => {
    tyLe = Math.min(4, tyLe * 1.25);
    if (Math.abs(tyLe - 1) < 0.001) tyLe = 1;
    veTyLe(true);
  });

  function huyVuot() {
    chamX = null;
    chamY = null;
  }

  vungAnh.addEventListener('touchstart', (e) => {
    if (!nhieuAnh || tyLe !== 1 || e.touches.length !== 1) {
      huyVuot();
      return;
    }
    chamX = e.touches[0].clientX;
    chamY = e.touches[0].clientY;
  }, { passive: true });

  vungAnh.addEventListener('touchmove', (e) => {
    if (e.touches.length !== 1 || tyLe !== 1) huyVuot();
  }, { passive: true });

  vungAnh.addEventListener('touchend', (e) => {
    if (chamX === null || chamY === null) return;
    const dx = (e.changedTouches[0]?.clientX ?? chamX) - chamX;
    const dy = (e.changedTouches[0]?.clientY ?? chamY) - chamY;
    huyVuot();

    if (!nhieuAnh || tyLe !== 1 || e.touches.length) return;
    if (!p.dangHien()) return;
    if (Math.abs(dx) > 40 && Math.abs(dx) > Math.abs(dy)) {
      di(dx < 0 ? 1 : -1);
    }
  }, { passive: true });

  vungAnh.addEventListener('touchcancel', huyVuot, { passive: true });

  const than = h('div', { class: 'xem-anh-than' },
    tenAnh,
    h('div', { class: 'hang hang-dem-anh' },
      dem,
      h('div', { class: 'hang xem-anh-thu-phong' }, nutThu, nutGoc, nutPhong)),
    vungAnh,
    nhieuAnh ? h('div', { class: 'hang hang-truoc-sau' },
      h('button', {
        class: 'nut',
        type: 'button',
        'data-bam': 'truoc',
        onclick: () => di(-1),
      }, bieuTuong('trai', 18), 'Trước'),
      h('button', {
        class: 'nut',
        type: 'button',
        'data-bam': 'sau',
        onclick: () => di(1),
      }, 'Sau', bieuTuong('phai', 18))) : null);

  const p = popup({
    ten: 'Xem ảnh',
    than,
    chan: chan ? chanVung : undefined,
    rong: 1200,
  });

  p.phanTu.classList.add('popup-xem-anh');

  function khiPhim(e) {
    if (daDong || !nhieuAnh || e.defaultPrevented || e.isComposing) return;
    if (e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return;
    if (!p.dangHien() || !than.isConnected) return;
    const hopAnh = than.closest('dialog[open]');
    if (!hopAnh || hopTren() !== hopAnh) return;
    if (e.target instanceof Element
      && e.target.closest('input,textarea,select,[contenteditable="true"]')) return;

    if (tyLe > 1 && e.target === vungAnh) return;
    if (e.key === 'ArrowLeft' || e.key === 'ArrowRight') {
      e.preventDefault();
      di(e.key === 'ArrowLeft' ? -1 : 1);
    }
  }

  function don() {
    if (daDong) return;
    daDong = true;
    cancelAnimationFrame(khungPhong);
    document.removeEventListener('keydown', khiPhim);
    anh.removeAttribute('src');
    huyVuot();

    goiThaoTac(khiDong, i, daDiChuyen);

    if (!daDiChuyen) return;
    const lanBam = luotBam;
    const duong = location.hash;

    // Chờ hộp đóng và danh sách cập nhật xong rồi mới đặt tiêu điểm.
    requestAnimationFrame(() => {
      if (lanBam !== luotBam || location.hash !== duong) return;
      const dich = timNutAnh(i);
      if (!dich?.isConnected) return;
      const tren = hopTren();
      if (tren && !tren.contains(dich)) return;

      if (!dich.matches('button,a[href],input,select,textarea,[tabindex]')) {
        dich.tabIndex = -1;
      }
      dich.scrollIntoView({ block: 'nearest', inline: 'nearest', behavior: 'instant' });
      traTieuDiem(dich);
    });
  }

  document.addEventListener('keydown', khiPhim);
  p.khiRa(don);
  ve();
  return p;
}

export function trong(chu, nut, bieu) {
  return h('div', { class: 'trong' },
    bieu ? bieuTuong(bieu, 40) : null,
    h('div', {}, chu || 'Chưa có gì ở đây.'),
    nut || null);
}

export function baoLoi(e, thuLai) {
  const chu = e?.message || 'Có lỗi xảy ra. Vui lòng thử lại.';
  const nut = typeof thuLai === 'function'
    ? h('button', {
      class: 'nut',
      type: 'button',
      'data-bam': 'thu-lai',
      onclick: async () => {
        if (nut.disabled) return;
        nut.disabled = true;
        try {
          await thuLai();
        } catch (loi) {
          loiThaoTac(loi, 'Không tải lại được.');
        } finally {
          nut.disabled = false;
        }
      },
    }, 'Thử lại')
    : null;

  return h('div', { class: 'loi', role: 'alert' },
    h('span', { class: 'chu-loi' }, chu),
    nut);
}

// Đặt thông báo trong hộp đang mở để không bị nền che.
let henToast = null;
let toastDangHien = null;

export function toast(chu) {
  if (!coChu(chu)) return;
  clearTimeout(henToast);
  toastDangHien?.remove();

  const t = h('div', {
    class: 'toast',
    role: 'status',
    'aria-live': 'polite',
    'aria-atomic': 'true',
  }, String(chu));

  const dlg = hopTren();
  if (dlg) {
    t.classList.add('toast-trong-popup');
    dlg.append(t);
  } else {
    document.body.append(t);
  }

  toastDangHien = t;
  henToast = setTimeout(() => {
    t.remove();
    if (toastDangHien === t) toastDangHien = null;
  }, 3500);
}
