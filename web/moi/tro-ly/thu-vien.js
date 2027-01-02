// Thư viện trên máy này.
// Bốn ngăn dùng chung cách giữ chỗ, lọc và cập nhật danh sách.
import {
  h, bieuTuong, oXo, popup, hoi, trong, baoLoi, toast,
  trinhPhat, xemAnh, chonXo, cho as dangCho,
} from '../bo-phan.js';
import { chonNhieu } from './chon-nhieu.js';
import {
  kho, nhomTheoNgay, dinhDangNgay, taiBlob, layNguoi,
} from './chung.js';

const NGAN = [
  { ma: 'anh', ten: 'Ảnh', donVi: 'ảnh', bieu: 'anh' },
  { ma: 'video', ten: 'Video', donVi: 'video', bieu: 'video' },
  { ma: 'nhac', ten: 'Nhạc', donVi: 'bài', bieu: 'nhac' },
  { ma: 'tep', ten: 'Tệp', donVi: 'tệp', bieu: 'tep' },
];

const THOI_GIAN = [
  { gt: 'tat-ca', chu: 'Tất cả' },
  { gt: 'hom-nay', chu: 'Hôm nay' },
  { gt: '7', chu: '7 ngày' },
  { gt: '30', chu: '30 ngày' },
];

const SAP_XEP = [
  { gt: 'moi', chu: 'Mới nhất' },
  { gt: 'cu', chu: 'Cũ nhất' },
  { gt: 'ten', chu: 'Theo tên' },
];

const LOAI_TEP = [
  { gt: 'tat-ca', chu: 'Tất cả' },
  { gt: 'image/', chu: 'Ảnh' },
  { gt: 'video/', chu: 'Video' },
  { gt: 'audio/', chu: 'Nhạc' },
  { gt: 'tai-lieu', chu: 'Tài liệu' },
];

function fmtDai(s) {
  if (s == null || !Number.isFinite(Number(s)) || Number(s) < 0) return '';
  const t = Math.round(Number(s));
  return `${Math.floor(t / 60)}:${String(t % 60).padStart(2, '0')}`;
}

function nhom(ds) {
  const g = nhomTheoNgay(ds);
  if (Array.isArray(g)) {
    return g.map((x) => Array.isArray(x)
      ? { nhan: x[0], muc: x[1] }
      : { nhan: x.nhan || x.ten || '', muc: x.muc || x.ds || [] });
  }
  return [...g].map(([nhan, muc]) => ({ nhan, muc }));
}

function laNgan(ma) {
  return NGAN.some((n) => n.ma === ma);
}

function khoaCuonNgan(ma) {
  return `#/tro-ly/thu-vien/${ma}`;
}

function tenMuc(m) {
  return String(m?.ten || '').trim()
    || NGAN.find((n) => n.ma === m?.loai)?.ten
    || 'Tệp';
}

function chuTim(chu) {
  const s = String(chu || '').toLocaleLowerCase('vi');
  return window.Khung.boDau(s);
}

function dungLuong(m) {
  const so = m?.blob?.size;
  if (!Number.isFinite(so)) return '';
  return window.Khung.dl(so);
}

function ngayCua(m) {
  if (m?.luc == null || !Number.isFinite(new Date(m.luc).getTime())) return '';
  return dinhDangNgay(m.luc);
}

function taiMuc(m) {
  if (!(m?.blob instanceof Blob)) {
    toast('Không tìm thấy nội dung để tải về.');
    return;
  }
  try {
    taiBlob(m.blob, tenMuc(m));
  } catch {
    toast('Không tải được tệp này.');
  }
}

// Chỉ chuyển phần tử khi thứ tự thật sự đổi.
// Gỡ phần tử thừa trước để không di chuyển các video còn lại khi xoá.
function datThuTu(cha, ds) {
  const canGiu = new Set(ds);
  for (const con of [...cha.children]) {
    if (!canGiu.has(con)) con.remove();
  }
  for (let i = 0; i < ds.length; i++) {
    const con = ds[i];
    const cu = cha.children[i];
    if (cu !== con) cha.insertBefore(con, cu || null);
  }
}

export function ve(cho, nguCanh) {
  let conSong = true;
  let phienNgan = 1;
  let phienNap = 0;
  let phienPhat = 0;
  let phienPopup = 0;
  let daNap = false;
  let dangNap = false;
  let khungTieuDiem = 0;
  let duongHienTai = location.hash;

  const ai = nguCanh.toi?.id ?? nguCanh.toi?.email ?? layNguoi();
  const khoaNgan = ai == null || String(ai) === ''
    ? null
    : `thu-vien-ngan_${encodeURIComponent(String(ai))}`;

  const tuHash = String(
    nguCanh.du?.[0] || location.hash.split('/')[3] || '',
  ).split('?')[0];

  const nganCuoi = khoaNgan ? nguCanh.docLoc?.(khoaNgan)?.ngan : null;

  let ngan = laNgan(tuHash) ? tuHash
    : laNgan(nganCuoi) ? nganCuoi : 'anh';

  const dsTatCa = { anh: [], video: [], nhac: [], tep: [] };
  let dsHien = [];

  const theTheoId = new Map();
  const nhomAnh = new Map();
  const dangXoa = new Set();
  const cacPopup = new Set();
  const cacXacNhan = new Set();

  let popupHienTai = null;
  let phatHienTai = null;

  const thanh = h('div', { class: 'thanh-thu-vien' });
  const than = h('div', { class: 'than-thu-vien' });
  const thanhPhat = h('div', { class: 'thanh-phat-cuoi' });
  const cuoi = h('p', { class: 'chu-phu luu-tren-may' }, 'Lưu trên máy này');
  const luoiAnh = h('div', { class: 'luoi-anh-tv' });
  const luoiVideo = h('div', { class: 'luoi-video-tv' });
  const cacNutNgan = new Map();
  const cacSoNgan = new Map();

  let oTim = null;
  let oThoiGian = null;
  let oSapXep = null;
  let oLoaiTep = null;
  let oChonNgan = null;
  let khoiLoaiTep = null;
  let khoiTrong = null;

  function conMo() {
    return conSong
      && !nguCanh.tinHieuHuy?.huy
      && cho.isConnected
      && location.hash === duongHienTai;
  }

  function conDungNgan(moc) {
    return conMo() && moc && moc.phienNgan === phienNgan && moc.ngan === ngan;
  }

  function luuNgan() {
    if (khoaNgan) nguCanh.luuLoc?.(khoaNgan, { ngan });
  }

  function batDauNap() {
    if (typeof nguCanh.choNoiDung === 'function') nguCanh.choNoiDung();
    else cho.setAttribute('aria-busy', 'true');
  }

  function baoDaVe() {
    if (typeof nguCanh.noiDungSanSang === 'function') {
      nguCanh.noiDungSanSang(khoaCuonNgan(ngan));
    } else {
      cho.removeAttribute('aria-busy');
      nguCanh.khoiPhucCuon?.(khoaCuonNgan(ngan));
    }
  }

  function baoNapHong() {
    if (typeof nguCanh.loiNoiDung === 'function') nguCanh.loiNoiDung();
    else cho.removeAttribute('aria-busy');
  }

  function layMocXoa() {
    return {
      ngan, phienNgan, phienPhat, phienPopup,
      phat: phatHienTai, hop: popupHienTai, duong: duongHienTai,
      // Mã mục bị xoá giữ riêng, không lấy theo mục popup đang hiện
      // vì người dùng có thể đã chuyển mục trước khi kho ghi xong.
      hopIdXoa: popupHienTai?.idXoa ?? null,
    };
  }

  async function hoiXoa(thamSo) {
    if (!conMo()) return false;
    const moc = layMocXoa();
    const daCo = new Set(document.querySelectorAll('dialog.popup[open]'));
    let hop = null;
    try {
      const traLoi = hoi(thamSo);
      hop = [...document.querySelectorAll('dialog.popup[open]')]
        .find((el) => !daCo.has(el)) || null;
      if (hop) cacXacNhan.add(hop);
      const dongY = await traLoi;
      return !!dongY && conDungNgan(moc) && moc.duong === duongHienTai;
    } catch {
      if (conDungNgan(moc)) toast('Không mở được hộp xác nhận.');
      return false;
    } finally {
      if (hop) cacXacNhan.delete(hop);
    }
  }

  function dongXacNhan() {
    for (const hop of [...cacXacNhan].reverse()) {
      try { if (hop.open) hop.close(); } catch { /* đã đóng */ }
    }
    cacXacNhan.clear();
  }

  // Khoá popup trong lúc chờ kho xoá: không chuyển mục bằng nút,
  // phím mũi tên hay vuốt, không tải về mục sắp mất. Vẫn cho đóng.
  // Không dùng lớp pointer-events:none vì lớp đó khoá cả nút đóng
  // và làm trình nghe chặn ở theoDoiPopup không nhận được sự kiện.
  function khoaPopup(ban, idXoa) {
    if (!ban || ban.daDon) return;
    ban.dangXoa = true;
    ban.idXoa = idXoa;
    const el = ban.p?.phanTu;
    if (el) el.setAttribute('aria-busy', 'true');
  }

  function moKhoaPopup(ban) {
    if (!ban) return;
    ban.dangXoa = false;
    ban.idXoa = null;
    const el = ban.p?.phanTu;
    if (el) {
      el.classList.remove('dang-xoa-popup');
      el.removeAttribute('aria-busy');
    }
  }

  function truocKhiXoa(bo, moc) {
    if (!conDungNgan(moc) || !bo.length) return false;
    const ds = dsTatCa[moc.ngan];
    const maCon = new Set(ds.map((m) => m.id));
    if (bo.some((m) => (
      m.id == null || m.loai !== moc.ngan || !maCon.has(m.id) || dangXoa.has(m.id)
    ))) {
      toast('Danh sách đã thay đổi. Hãy chọn lại mục cần xoá.');
      return false;
    }
    for (const m of bo) dangXoa.add(m.id);
    // Popup giữ cả danh sách cũ (xem ảnh, chi tiết): chỉ cần một mục
    // sắp xoá nằm trong danh sách đó là phải khoá, dù người dùng đã
    // chuyển sang mục khác trong lúc chờ xác nhận. So với mục đang
    // hiện (hop.id) là nguyên nhân gốc: chuyển mục làm mất dấu xoá,
    // popup không đóng và vẫn tải được mục đã xoá.
    const hop = moc.hop && moc.hop === popupHienTai ? moc.hop : null;
    if (hop) {
      const mucXoaTrongHop = bo.find((m) => m.id === hop.id || hop.dsIds?.has(m.id));
      if (mucXoaTrongHop) {
        khoaPopup(hop, mucXoaTrongHop.id);
        moc.hopIdXoa = mucXoaTrongHop.id;
      }
    }
    return true;
  }

  function sauKhiXoa(bo, moc) {
    for (const m of bo) dangXoa.delete(m.id);
    // Xoá hỏng hoặc popup không bị đóng thì mở khoá lại.
    if (moc?.hop && !moc.hop.daDon) moKhoaPopup(moc.hop);
    else if (popupHienTai?.dangXoa
      && bo.some((m) => m.id === popupHienTai.idXoa)) {
      moKhoaPopup(popupHienTai);
    }
  }

  const nhieu = chonNhieu({
    vung: than,
    dsHien: () => dsHien,
    donVi: () => NGAN.find((n) => n.ma === ngan).donVi,
    conMo,
    hoiXoa,
    layMocXoa,
    truocKhiXoa,
    sauKhiXoa,
    khiXoa: (bo, moc) => { goMucDaXoa(bo, moc); },
  });

  cho.replaceChildren(thanh, nhieu.thanh, than, thanhPhat);
  nguCanh.datNutPhu(nhieu.nut);
  nguCanh.datKhoaCuon?.(khoaCuonNgan(ngan));
  luuNgan();

  function thuHoi(url) {
    if (!url) return;
    try { URL.revokeObjectURL(url); } catch { /* đã thu hồi */ }
  }

  function huyThe(ban) {
    if (!ban) return;
    const video = ban.el.querySelector('video');
    if (video) {
      try {
        video.pause();
        video.removeAttribute('src');
        video.load();
      } catch { /* chưa nạp xong */ }
    }
    const anh = ban.el.querySelector('img');
    if (anh) anh.removeAttribute('src');
    ban.el.remove();
    thuHoi(ban.url);
    ban.url = null;
  }

  function goThe(id) {
    const ban = theTheoId.get(id);
    if (!ban) return;
    theTheoId.delete(id);
    huyThe(ban);
  }

  function giaiPhongDanhSach() {
    for (const ban of theTheoId.values()) huyThe(ban);
    theTheoId.clear();
    nhomAnh.clear();
    luoiAnh.replaceChildren();
    luoiVideo.replaceChildren();
    than.replaceChildren();
    dsHien = [];
    khoiTrong = null;
  }

  function dungPhat(ban = phatHienTai) {
    if (!ban || ban.daHuy) return;
    ban.daHuy = true;
    if (ban === phatHienTai) {
      phatHienTai = null;
      phienPhat++;
      thanhPhat.replaceChildren();
    }
    try { ban.phat?.huy?.(); } finally {
      thuHoi(ban.url);
      ban.url = null;
    }
  }

  function phatBai(m) {
    if (!conMo() || ngan !== 'nhac' || dangXoa.has(m.id)) return;
    if (!dsHien.some((x) => x.id === m.id)) return;
    if (!(m.blob instanceof Blob)) {
      toast('Không tìm thấy nội dung bài này.');
      return;
    }
    dungPhat();
    const ban = {
      id: m.id, phien: ++phienPhat, phienNgan,
      url: null, phat: null, daHuy: false,
    };
    phatHienTai = ban;
    try {
      ban.url = URL.createObjectURL(m.blob);
      ban.phat = trinhPhat({ src: ban.url, loai: 'nhac', ten: tenMuc(m) });
      thanhPhat.replaceChildren(ban.phat);
      ban.phat.phat();
    } catch {
      dungPhat(ban);
      if (conMo()) toast('Không phát được bài này.');
    }
  }

  function donPopup(ban) {
    if (!ban || ban.daDon) return;
    ban.daDon = true;
    ban.dangXoa = false;
    cacPopup.delete(ban);
    if (popupHienTai === ban) {
      popupHienTai = null;
      phienPopup++;
    }
    try { ban.phat?.huy?.(); } catch { /* đã dọn */ }
    ban.phat = null;
    thuHoi(ban.url);
    ban.url = null;
    for (const url of ban.urls) thuHoi(url);
    ban.urls.clear();
    ban.dsIds?.clear();
  }

  function dongPopup(ban) {
    if (!ban || ban.daDon) return;
    ban.dangDong = true;
    try { ban.p?.dong(); } finally { donPopup(ban); }
  }

  function dongTatCaPopup() {
    dongXacNhan();
    for (const ban of [...cacPopup].reverse()) dongPopup(ban);
    cacPopup.clear();
    popupHienTai = null;
  }

  function taoBanPopup(m, ds) {
    const ban = {
      id: m.id, loai: m.loai, phien: ++phienPopup, phienNgan,
      // Cả danh sách popup đang giữ, không chỉ mục đang hiện.
      dsIds: new Set((ds || [m]).map((x) => x.id)),
      p: null, url: null, urls: new Set(), phat: null,
      daDon: false, dangDong: false, daChuyen: false,
      dangXoa: false, idXoa: null,
    };
    cacPopup.add(ban);
    popupHienTai = ban;
    return ban;
  }

  function conDungPopup(ban) {
    return conMo() && !ban.daDon && !ban.dangDong
      && ban.phienNgan === phienNgan && ban === popupHienTai;
  }

  function theoDoiPopup(ban, p, khiDong) {
    ban.p = p;
    // Chặn chuyển mục ở tầng popup, kể cả xemAnh tự nghe phím và vuốt.
    // Vuốt có thể đi qua touch hoặc pointer tuỳ cách bo-phan nghe,
    // nên chặn cả hai; chỉ chừa nút đóng.
    const el = p.phanTu;
    if (el) {
      if (ban.dangXoa) khoaPopup(ban, ban.idXoa);
      el.addEventListener('keydown', (e) => {
        if (!ban.dangXoa) return;
        if (['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown', 'Home', 'End', 'PageUp', 'PageDown'].includes(e.key)) {
          e.preventDefault();
          e.stopPropagation();
          e.stopImmediatePropagation();
        }
      }, true);
      const laNutDong = (e) => {
        if (!(e.target instanceof Element)) return false;
        const nut = e.target.closest('button');
        const nhan = nut?.getAttribute('aria-label') || '';
        return !!(nut && (nhan.includes('Đóng')
          || nut.dataset.bam === 'dong'
          || nut.classList.contains('popup-dong')));
      };
      const chanVuot = (e) => {
        if (!ban.dangXoa || laNutDong(e)) return;
        e.preventDefault();
        e.stopPropagation();
        e.stopImmediatePropagation();
      };
      for (const ten of ['touchstart', 'touchmove', 'touchend',
        'pointerdown', 'pointermove', 'pointerup', 'wheel']) {
        el.addEventListener(ten, chanVuot, { capture: true, passive: false });
      }
      el.addEventListener('click', (e) => {
        if (!ban.dangXoa || laNutDong(e)) return;
        e.preventDefault();
        e.stopPropagation();
        e.stopImmediatePropagation();
      }, true);
    }
    const don = () => {
      const duocTraTieuDiem = conDungPopup(ban);
      donPopup(ban);
      if (duocTraTieuDiem && typeof khiDong === 'function') khiDong();
    };
    if (typeof p.khiRa === 'function') p.khiRa(don);
    else p.phanTu.addEventListener('close', don, { once: true });
    return p;
  }

  function nutCuaMuc(m) {
    const el = theTheoId.get(m?.id)?.el;
    if (!el?.isConnected) return null;
    if (el.matches('button')) return el;
    return el.querySelector('.ten-bai')
      || el.querySelector('button:not(:disabled)') || el;
  }

  function denMuc(m) {
    if (!conMo() || !m) return;
    const moc = phienNgan;
    const phien = phienPopup;
    cancelAnimationFrame(khungTieuDiem);
    khungTieuDiem = requestAnimationFrame(() => {
      khungTieuDiem = 0;
      if (!conMo() || moc !== phienNgan || phien !== phienPopup) return;
      if (document.querySelector('dialog[open]')) return;
      const nut = nutCuaMuc(m);
      if (!nut) return;
      nut.scrollIntoView({ block: 'nearest', inline: 'nearest', behavior: 'instant' });
      nut.focus({ preventScroll: true });
    });
  }

  function capNhatSoNgan() {
    for (const n of NGAN) {
      const so = dsTatCa[n.ma].length;
      const chuSo = String(so);
      const el = cacSoNgan.get(n.ma);
      if (el && el.textContent !== chuSo) el.textContent = chuSo;
      const luaChon = [...(oChonNgan?.options || [])].find((o) => o.value === n.ma);
      const chu = `${n.ten} (${so})`;
      if (luaChon && luaChon.textContent !== chu) luaChon.textContent = chu;
    }
  }

  function dongBoNgan() {
    for (const [ma, nut] of cacNutNgan) {
      const dangChon = ma === ngan;
      nut.classList.toggle('chon', dangChon);
      nut.setAttribute('aria-selected', String(dangChon));
      nut.tabIndex = dangChon ? 0 : -1;
    }
    if (oChonNgan) oChonNgan.value = ngan;
    const n = NGAN.find((x) => x.ma === ngan);
    oTim.placeholder = `Tìm trong ${n.ten}`;
    oTim.setAttribute('aria-label', `Tìm trong ${n.ten}`);
    khoiLoaiTep.hidden = ngan !== 'tep';
    capNhatSoNgan();
  }

  function doiNgan(ma) {
    if (!conMo() || !daNap || !laNgan(ma) || ma === ngan) return;
    nguCanh.datKhoaCuon?.(khoaCuonNgan(ma));
    phienNgan++;
    cancelAnimationFrame(khungTieuDiem);
    dongTatCaPopup();
    dungPhat();
    nhieu.tat();
    giaiPhongDanhSach();
    ngan = ma;
    oTim.value = '';
    oThoiGian.value = 'tat-ca';
    oSapXep.value = 'moi';
    oLoaiTep.value = 'tat-ca';
    try {
      history.replaceState(history.state, '', `#/tro-ly/thu-vien/${ngan}`);
    } catch { /* vẫn đổi ngăn được */ }
    duongHienTai = location.hash;
    luuNgan();
    dongBoNgan();
    veThan();
    baoDaVe();
  }

  function taoOLoc(nhan, ma, muc, gt) {
    const khoi = oXo({
      nhan, gt, muc,
      doi: () => { if (conMo() && daNap) veThan(); },
    });
    const sel = khoi.querySelector('select');
    sel.dataset.loc = ma;
    return { khoi, sel };
  }

  function veThanh() {
    cacNutNgan.clear();
    cacSoNgan.clear();
    const hangNgan = h('div', {
      class: 'hang-ngan', role: 'tablist', 'aria-label': 'Ngăn Thư viện',
    });
    for (const n of NGAN) {
      const so = h('span', { class: 'chu-phu', 'data-so': '' }, String(dsTatCa[n.ma].length));
      const nut = h('button', {
        type: 'button', class: 'the-ngan', role: 'tab',
        'data-ngan': n.ma,
        'aria-selected': String(n.ma === ngan),
        tabindex: n.ma === ngan ? '0' : '-1',
        onclick: () => doiNgan(n.ma),
        onkeydown: (e) => {
          if (e.altKey || e.ctrlKey || e.metaKey || e.isComposing) return;
          if (e.defaultPrevented) return;
          if (!['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(e.key)) return;
          e.preventDefault();
          let i = NGAN.findIndex((x) => x.ma === n.ma);
          if (e.key === 'Home') i = 0;
          else if (e.key === 'End') i = NGAN.length - 1;
          else i = (i + (e.key === 'ArrowLeft' ? -1 : 1) + NGAN.length) % NGAN.length;
          const ma = NGAN[i].ma;
          doiNgan(ma);
          cacNutNgan.get(ma)?.focus({ preventScroll: true });
        },
      }, h('span', {}, n.ten), so);
      cacNutNgan.set(n.ma, nut);
      cacSoNgan.set(n.ma, so);
      hangNgan.append(nut);
    }
    const chon = chonXo({
      muc: NGAN.map((n) => ({
        ma: n.ma, ten: n.ten, chu: `${n.ten} (${dsTatCa[n.ma].length})`,
      })),
      gt: ngan,
      thuocTinh: { 'data-chon-ngan': '' },
      nhan: 'Chọn ngăn',
      doi: doiNgan,
    });
    oChonNgan = chon.querySelector('select');
    oTim = h('input', {
      type: 'search', class: 'o-nhap',
      'data-loc': 'tu-khoa', autocomplete: 'off',
    });
    oTim.addEventListener('input', () => {
      if (conMo() && daNap) veThan();
    });
    const thoiGian = taoOLoc('Thời gian', 'thoi-gian', THOI_GIAN, 'tat-ca');
    const sapXep = taoOLoc('Sắp xếp', 'sap-xep', SAP_XEP, 'moi');
    const loaiTep = taoOLoc('Loại tệp', 'loai-tep', LOAI_TEP, 'tat-ca');
    oThoiGian = thoiGian.sel;
    oSapXep = sapXep.sel;
    oLoaiTep = loaiTep.sel;
    khoiLoaiTep = loaiTep.khoi;
    thanh.replaceChildren(
      hangNgan, chon, oTim,
      h('div', { class: 'hang-loc-hai' }, thoiGian.khoi, sapXep.khoi),
      khoiLoaiTep,
    );
    dongBoNgan();
  }

  function locDs() {
    const thoiGian = oThoiGian.value;
    const sapXep = oSapXep.value;
    const loaiTep = oLoaiTep.value;
    const tu = thoiGian === 'hom-nay'
      ? new Date().setHours(0, 0, 0, 0)
      : thoiGian === 'tat-ca' ? null
        : Date.now() - Number(thoiGian) * 864e5;
    const qq = chuTim(oTim.value.trim());
    const ds = dsTatCa[ngan].filter((m) => {
      if (tu !== null && !(Number(m.luc) >= tu)) return false;
      if (qq && !chuTim(`${m.ten || ''} ${m.du?.ta || ''}`).includes(qq)) return false;
      if (ngan === 'tep' && loaiTep !== 'tat-ca') {
        const kieu = String(m.kieu || '');
        if (loaiTep === 'tai-lieu') return !/^(image|video|audio)\//.test(kieu);
        return kieu.startsWith(loaiTep);
      }
      return true;
    });
    ds.sort((a, b) => {
      if (sapXep === 'ten') return tenMuc(a).localeCompare(tenMuc(b), 'vi');
      const lucA = Number(a.luc) || 0;
      const lucB = Number(b.luc) || 0;
      return sapXep === 'cu' ? lucA - lucB : lucB - lucA;
    });
    return ds;
  }

  function goNhomTrong() {
    for (const [ten, khoi] of nhomAnh) {
      if (khoi.luoi.childElementCount) continue;
      khoi.dau.remove();
      khoi.luoi.remove();
      nhomAnh.delete(ten);
    }
  }

  function danhLaiChiSo() {
    for (let i = 0; i < dsHien.length; i++) {
      const ban = theTheoId.get(dsHien[i].id);
      if (ban && ban.el.dataset.chiSo !== String(i)) {
        ban.el.dataset.chiSo = String(i);
      }
    }
  }

  function goMucDaXoa(bo, moc) {
    if (!conSong || !bo.length || !moc) return;
    const maNgan = moc.ngan;
    if (!laNgan(maNgan)) return;
    const idXoa = new Set(bo.filter((m) => m.loai === maNgan).map((m) => m.id));
    if (!idXoa.size) return;
    dsTatCa[maNgan] = dsTatCa[maNgan].filter((m) => !idXoa.has(m.id));
    if (!conMo()) return;
    capNhatSoNgan();
    const cungPhien = conDungNgan(moc);
    // Đóng đúng popup đã bắt đầu xoá. Popup giữ danh sách cũ nên chỉ
    // cần một mục đã xoá nằm trong danh sách đó là phải đóng, bất kể
    // người dùng đang xem mục nào và bất kể khoá chuyển mục có bị
    // lọt qua đường nào (vuốt pointer, phím, nút) hay không. Không
    // so với mục đang hiện, không phụ thuộc một mã hopIdXoa duy nhất.
    const hop = moc.hop && moc.hop === popupHienTai ? moc.hop : null;
    if (cungPhien && hop && !hop.daDon
      && [...idXoa].some((id) => id === hop.id || hop.dsIds?.has(id))) {
      dongPopup(hop);
    }
    if (cungPhien && moc.phat && moc.phat === phatHienTai
      && moc.phienPhat === phienPhat && idXoa.has(moc.phat.id)) {
      dungPhat(moc.phat);
    }
    if (ngan !== maNgan) return;
    const viTriCu = dsHien.findIndex((m) => idXoa.has(m.id));
    const tieuDiemCu = document.activeElement;
    const mucDangChon = [...idXoa].some((id) => {
      const el = theTheoId.get(id)?.el;
      return el && el.contains(tieuDiemCu);
    });
    for (const id of idXoa) goThe(id);
    dsHien = dsHien.filter((m) => !idXoa.has(m.id));
    goNhomTrong();
    danhLaiChiSo();
    if (!dsHien.length) hienTrong();
    nhieu.capNhat();
    if (cungPhien && mucDangChon && viTriCu >= 0) {
      const tiep = dsHien[Math.min(viTriCu, dsHien.length - 1)];
      if (tiep) denMuc(tiep);
      else oTim?.focus({ preventScroll: true });
    }
  }

  async function xoa(m, ban) {
    if (!conMo() || !m || m.id == null || dangXoa.has(m.id)) return;
    if (ban && (!conDungPopup(ban) || ban.dangXoa)) return;
    const moc = layMocXoa();
    if (m.loai !== moc.ngan) return;
    const bo = [m];
    let daBatDau = false;
    try {
      const dongY = await hoiXoa({
        ten: 'Xoá mục này?',
        chu: `Xoá «${tenMuc(m)}» khỏi máy này? Không khôi phục được.`,
        nut: 'Xoá',
        nguyHiem: true,
      });
      if (!dongY || !conDungNgan(moc)) return;
      if (moc.duong !== location.hash) return;
      // Đã chuyển sang mục khác trong lúc chờ xác nhận vẫn xoá đúng
      // mục đã hỏi, miễn popup còn giữ mục đó trong danh sách của nó.
      if (ban && (!conDungPopup(ban)
        || !(ban.id === m.id || ban.dsIds?.has(m.id))
        || moc.phienPopup !== phienPopup)) return;
      // truocKhiXoa khoá popup ngay trước khi ghi kho.
      if (!truocKhiXoa(bo, moc)) return;
      daBatDau = true;
      await kho.xoa(m.id);
      if (!conSong) return;
      const cungPhien = conDungNgan(moc);
      const dungHop = !ban || ban === popupHienTai;
      goMucDaXoa(bo, moc);
      if (cungPhien && dungHop) toast('Đã xoá.');
    } catch (e) {
      if (conDungNgan(moc) && (!ban || ban === popupHienTai)) {
        toast(e?.message || 'Không xoá được.');
      }
    } finally {
      if (daBatDau) sauKhiXoa(bo, moc);
    }
  }

  function nutXoa(m, ban) {
    return h('button', {
      type: 'button',
      class: 'nut nut-nguy-hiem',
      'aria-label': `Xoá ${tenMuc(m)}`,
      onclick: (e) => {
        e.stopPropagation();
        void xoa(m, ban);
      },
    }, bieuTuong('xoa'), 'Xoá');
  }

  function moAnh(m, ds, viTri) {
    const ban = taoBanPopup(m, ds);
    try {
      const anh = ds.map((x) => {
        const url = URL.createObjectURL(x.blob);
        ban.urls.add(url);
        return { src: url, ten: tenMuc(x), phanTu: nutCuaMuc(x) };
      });
      const p = xemAnh({
        ds: anh,
        viTri,
        chan: (i) => {
          const x = ds[i];
          if (!x || ban.daDon) return null;
          // Đang chờ xoá thì không đổi mục đang hiện của popup, và
          // mục sắp mất không còn nút tải về hay xoá nữa, kể cả khi
          // việc chuyển ảnh lọt qua khoá ở tầng sự kiện.
          if (ban.dangXoa || dangXoa.has(x.id)) {
            return h('div', { class: 'hang-nut' });
          }
          ban.id = x.id;
          return h('div', { class: 'hang-nut' },
            h('button', {
              type: 'button',
              class: 'nut',
              'aria-label': `Tải về ${tenMuc(x)}`,
              onclick: () => {
                if (conDungPopup(ban) && !ban.dangXoa && !dangXoa.has(x.id)) taiMuc(x);
              },
            }, bieuTuong('tai-ve'), 'Tải về'),
            nutXoa(x, ban));
        },
      });
      theoDoiPopup(ban, p);
    } catch {
      dongPopup(ban);
      if (conMo()) toast('Không mở được ảnh này.');
    }
  }

  function moChiTiet(m, ds, viTri) {
    const ban = taoBanPopup(m, ds);
    const loai = ngan;
    let chiSo = viTri;
    let pp = null;
    const thanPopup = h('div', { class: 'chi-tiet-thu-vien' });
    const nutTruoc = h('button', {
      type: 'button', class: 'nut nut-icon', 'data-bam': 'truoc',
      'aria-label': 'Mục trước', title: 'Mục trước',
      onclick: () => diMuc(-1),
    }, bieuTuong('trai'));
    const chuDem = h('span', {
      class: 'chu-phu dem-muc-thu-vien', 'aria-live': 'polite',
    });
    const nutSau = h('button', {
      type: 'button', class: 'nut nut-icon', 'data-bam': 'sau',
      'aria-label': 'Mục sau', title: 'Mục sau',
      onclick: () => diMuc(1),
    }, bieuTuong('phai'));
    const nutTai = h('button', {
      type: 'button', class: 'nut',
      onclick: () => {
        const x = ds[chiSo];
        if (conDungPopup(ban) && !ban.dangXoa && x && !dangXoa.has(x.id)) taiMuc(x);
      },
    }, bieuTuong('tai-ve'), 'Tải về');
    const nutXoaPopup = h('button', {
      type: 'button', class: 'nut nut-nguy-hiem',
      onclick: (e) => {
        e.stopPropagation();
        const x = ds[chiSo];
        if (x) void xoa(x, ban);
      },
    }, bieuTuong('xoa'), 'Xoá');
    const nhieuMuc = ds.length > 1;
    const chanPopup = h('div', { class: 'hang-nut chan-thu-vien' },
      nhieuMuc ? nutTruoc : null,
      nhieuMuc ? chuDem : null,
      nhieuMuc ? nutSau : null,
      nutTai, nutXoaPopup);

    function donNguonHienTai() {
      if (ban.phat) {
        ban.phat.huy();
        ban.phat = null;
      }
      thuHoi(ban.url);
      ban.url = null;
    }

    function vePopup() {
      const x = ds[chiSo];
      if (!x || !conDungPopup(ban)) return;
      donNguonHienTai();
      if (!ban.dangXoa) ban.id = x.id;
      const ten = tenMuc(x);
      if (pp) {
        const tieuDe = pp.phanTu.querySelector('.popup-dau h2');
        if (tieuDe) tieuDe.textContent = ten;
        pp.phanTu.setAttribute('aria-label', ten);
      }
      nutTruoc.disabled = chiSo <= 0;
      nutSau.disabled = chiSo >= ds.length - 1;
      if (nhieuMuc) chuDem.textContent = `${chiSo + 1} trên ${ds.length}`;
      nutTai.setAttribute('aria-label', `Tải về ${ten}`);
      nutXoaPopup.setAttribute('aria-label', `Xoá ${ten}`);
      if (loai === 'video' || loai === 'nhac') {
        phatHienTai?.phat?.media?.pause();
        ban.url = URL.createObjectURL(x.blob);
        ban.phat = trinhPhat({ src: ban.url, loai, ten, phongTo: true });
        const noiDung = [ban.phat];
        if (loai === 'nhac' && x.du?.loi) {
          noiDung.push(h('p', { class: 'loi-bai-thu-vien' }, x.du.loi));
        }
        thanPopup.replaceChildren(...noiDung);
      } else {
        const phu = [x.kieu || '', dungLuong(x), ngayCua(x)]
          .filter(Boolean).join(' · ');
        thanPopup.replaceChildren(
          phu ? h('p', { class: 'chu-phu' }, phu)
            : h('p', {}, 'Chưa có thông tin thêm về tệp này.'),
        );
      }
    }

    function diMuc(buoc) {
      if (ban.dangXoa) return;
      if (!conDungPopup(ban) || !pp?.dangHien()) return;
      const moi = chiSo + buoc;
      if (moi < 0 || moi >= ds.length) return;
      if (dangXoa.has(ds[moi].id)) return;
      const nutCu = document.activeElement;
      chiSo = moi;
      ban.daChuyen = true;
      try {
        vePopup();
        const vungCuon = pp.phanTu.querySelector('.popup-than');
        if (vungCuon) vungCuon.scrollTop = 0;
        if (nutCu === nutSau && nutSau.disabled) {
          nutTruoc.focus({ preventScroll: true });
        } else if (nutCu === nutTruoc && nutTruoc.disabled) {
          nutSau.focus({ preventScroll: true });
        }
      } catch {
        dongPopup(ban);
        if (conMo()) toast('Không mở được mục này.');
      }
    }

    try {
      vePopup();
      pp = popup({
        ten: tenMuc(m),
        rong: loai === 'video' ? 900 : undefined,
        than: thanPopup,
        chan: chanPopup,
      });
      theoDoiPopup(ban, pp, () => {
        if (ban.daChuyen) denMuc(ds[chiSo]);
      });
      return pp;
    } catch {
      dongPopup(ban);
      if (conMo()) toast('Không mở được mục này.');
      return null;
    }
  }

  function moMuc(m) {
    if (!conMo() || !daNap || !m || m.loai !== ngan) return;
    if (dangXoa.has(m.id)) return;
    const ds = dsHien.filter((x) => (
      !dangXoa.has(x.id) && (ngan === 'tep' || x.blob instanceof Blob)
    ));
    const viTri = ds.findIndex((x) => x.id === m.id);
    if (viTri < 0) {
      toast('Mục này không còn nội dung để mở.');
      return;
    }
    if (ngan === 'anh') moAnh(m, ds, viTri);
    else moChiTiet(m, ds, viTri);
  }

  function taoTheAnh(m, url) {
    const ten = tenMuc(m);
    return h('button', {
      type: 'button', class: 'the-muc',
      'data-muc': '', 'data-loai': 'anh', 'aria-label': ten,
      onclick: () => moMuc(m),
    },
    h('img', {
      src: url, alt: m.du?.ta || ten, loading: 'lazy', decoding: 'async',
      style: 'width:100%;aspect-ratio:4/3;object-fit:cover;border-radius:12px',
    }),
    h('span', { class: 'ten-anh-tv' }, ten));
  }

  function taoTheVideo(m, url) {
    const ten = tenMuc(m);
    const dai = fmtDai(m.du?.doDai);
    const ngay = ngayCua(m);
    const video = h('video', {
      src: url, muted: true, playsinline: true, preload: 'metadata',
      tabindex: '-1', 'aria-hidden': 'true',
      style: 'display:block;width:100%;aspect-ratio:16/9;object-fit:cover;border-radius:12px;border:0;background:var(--o)',
    });
    video.muted = true;
    return h('div', {
      class: 'the-muc', 'data-muc': '', 'data-loai': 'video', tabindex: '-1',
    },
    h('button', {
      type: 'button', class: 'mo-video-tv',
      'aria-label': `Xem ${ten}`,
      onclick: () => moMuc(m),
    },
    video,
    h('span', { class: 'phat-video-tv', 'aria-hidden': 'true' }, bieuTuong('phat'))),
    h('p', {}, ten, dai ? h('span', { class: 'chu-phu' }, ` · ${dai}`) : null),
    ngay ? h('p', { class: 'chu-phu' }, ngay) : null);
  }

  function taoHangBai(m) {
    const ten = tenMuc(m);
    const phu = [m.du?.loi ? 'Có lời' : '', fmtDai(m.du?.doDai), ngayCua(m)]
      .filter(Boolean).join(' · ');
    return h('div', {
      class: 'hang-muc hang-bai', 'data-muc': '', 'data-loai': 'nhac', tabindex: '-1',
    },
    h('button', {
      type: 'button', class: 'nut nut-icon', 'data-bam': 'nghe-bai',
      'aria-label': `Nghe ${ten}`, title: `Nghe ${ten}`,
      onclick: () => phatBai(m),
    }, bieuTuong('phat')),
    h('button', {
      type: 'button', class: 'ten-bai', 'aria-label': `Mở ${ten}`,
      onclick: () => moMuc(m),
    },
    h('span', { class: 'ten-bai-chinh' }, ten),
    phu ? h('span', { class: 'chu-phu ten-bai-phu' }, phu) : null),
    h('button', {
      type: 'button', class: 'nut nut-icon', 'data-bam': 'tai-bai',
      'aria-label': `Tải về ${ten}`, title: `Tải về ${ten}`,
      onclick: () => {
        if (conMo() && !dangXoa.has(m.id)) taiMuc(m);
      },
    }, bieuTuong('tai-ve')));
  }

  function taoHangTep(m) {
    const ten = tenMuc(m);
    const phu = [dungLuong(m), ngayCua(m)].filter(Boolean).join(' · ');
    return h('button', {
      type: 'button', class: 'hang-muc hang-tep-tv',
      'data-muc': '', 'data-loai': 'tep', 'aria-label': `Mở ${ten}`,
      onclick: () => moMuc(m),
    },
    h('span', { class: 'chu-tep-tv' },
      h('span', { class: 'ten-tep-tv' }, ten),
      phu ? h('span', { class: 'chu-phu phu-tep-tv' }, phu) : null));
  }

  function taoThe(m) {
    const ban = { muc: m, el: null, url: null };
    try {
      if (m.loai === 'anh' || m.loai === 'video') {
        if (!(m.blob instanceof Blob)) {
          ban.el = h('button', {
            type: 'button', class: 'the-muc',
            'data-muc': '', 'data-loai': m.loai, 'aria-label': tenMuc(m),
            onclick: () => toast('Không tìm thấy nội dung của mục này.'),
          }, tenMuc(m));
          return ban;
        }
        ban.url = URL.createObjectURL(m.blob);
        ban.el = m.loai === 'anh' ? taoTheAnh(m, ban.url) : taoTheVideo(m, ban.url);
      } else if (m.loai === 'nhac') {
        ban.el = taoHangBai(m);
      } else {
        ban.el = taoHangTep(m);
      }
      return ban;
    } catch (e) {
      thuHoi(ban.url);
      throw e;
    }
  }

  function layThe(m, i) {
    let ban = theTheoId.get(m.id);
    if (ban && ban.muc !== m) {
      goThe(m.id);
      ban = null;
    }
    if (!ban) {
      ban = taoThe(m);
      theTheoId.set(m.id, ban);
    }
    if (ban.el.dataset.chiSo !== String(i)) ban.el.dataset.chiSo = String(i);
    return ban.el;
  }

  function hienTrong() {
    const n = NGAN.find((x) => x.ma === ngan);
    const coMuc = dsTatCa[ngan].length > 0;
    const chu = coMuc
      ? `Không có ${n.donVi} nào khớp. Hãy đổi từ khoá hoặc bộ lọc.`
      : `Chưa có ${n.donVi} nào ở ngăn này.`;
    const khoa = `${ngan}:${coMuc}`;
    if (!khoiTrong || khoiTrong.khoa !== khoa) {
      khoiTrong = { khoa, el: trong(chu, null, n.bieu) };
    }
    datThuTu(than, [khoiTrong.el, cuoi]);
  }

  function veNhomAnh(ds, viTriTheoId) {
    const g = nhom(ds);
    const cacNhomCon = new Set();
    const con = [];
    for (const nh of g) {
      const ten = nh.nhan;
      cacNhomCon.add(ten);
      let khoi = nhomAnh.get(ten);
      if (!khoi) {
        khoi = {
          dau: h('h3', { class: 'tieu-de-ngay' }, ten),
          luoi: h('div', { class: 'luoi-anh-tv' }),
        };
        nhomAnh.set(ten, khoi);
      }
      datThuTu(khoi.luoi, nh.muc.map((m) => layThe(m, viTriTheoId.get(m.id))));
      con.push(khoi.dau, khoi.luoi);
    }
    for (const [ten, khoi] of nhomAnh) {
      if (cacNhomCon.has(ten)) continue;
      khoi.dau.remove();
      khoi.luoi.remove();
      nhomAnh.delete(ten);
    }
    con.push(cuoi);
    datThuTu(than, con);
  }

  function veDanhSach() {
    if (!conMo() || !daNap) return;
    const ds = locDs();
    const viTriTheoId = new Map(ds.map((m, i) => [m.id, i]));
    for (const id of [...theTheoId.keys()]) {
      if (!viTriTheoId.has(id)) goThe(id);
    }
    dsHien = ds;
    if (!ds.length) {
      goNhomTrong();
      hienTrong();
      return;
    }
    khoiTrong = null;
    if (ngan === 'anh' && oSapXep.value !== 'ten') {
      veNhomAnh(ds, viTriTheoId);
      return;
    }
    const cacThe = ds.map((m, i) => layThe(m, i));
    if (ngan === 'anh') {
      datThuTu(luoiAnh, cacThe);
      datThuTu(than, [luoiAnh, cuoi]);
      nhomAnh.clear();
    } else if (ngan === 'video') {
      datThuTu(luoiVideo, cacThe);
      datThuTu(than, [luoiVideo, cuoi]);
    } else {
      datThuTu(than, [...cacThe, cuoi]);
    }
  }

  function veThan() {
    if (!conMo() || !daNap) return;
    try {
      veDanhSach();
      nhieu.capNhat();
    } catch {
      if (!conMo()) return;
      giaiPhongDanhSach();
      nhieu.capNhat();
      baoNapHong();
      than.replaceChildren(baoLoi(new Error('Không hiện được danh sách.'), napDuLieu));
    }
  }

  async function napDuLieu() {
    if (!conMo() || dangNap) return;
    dangNap = true;
    daNap = false;
    const luot = ++phienNap;
    batDauNap();
    thanh.hidden = true;
    dongTatCaPopup();
    dungPhat();
    nhieu.tat();
    giaiPhongDanhSach();
    nhieu.capNhat();
    than.replaceChildren(dangCho('Đang tải thư viện…'));
    try {
      const ketQua = await Promise.all(NGAN.map((n) => kho.ds(n.ma)));
      if (!conMo() || luot !== phienNap) return;
      for (let i = 0; i < NGAN.length; i++) {
        const ma = NGAN[i].ma;
        dsTatCa[ma] = Array.isArray(ketQua[i])
          ? ketQua[i].filter((m) => m && m.id != null && m.loai === ma)
          : [];
      }
      daNap = true;
      veThanh();
      thanh.hidden = false;
      veDanhSach();
      nhieu.capNhat();
      baoDaVe();
    } catch (e) {
      if (!conMo() || luot !== phienNap) return;
      daNap = false;
      thanh.hidden = true;
      giaiPhongDanhSach();
      nhieu.capNhat();
      baoNapHong();
      than.replaceChildren(baoLoi(
        e instanceof Error ? e : new Error('Không tải được thư viện.'),
        napDuLieu,
      ));
    } finally {
      if (luot === phienNap) dangNap = false;
    }
  }

  void napDuLieu();

  return () => {
    if (!conSong) return;
    conSong = false;
    phienNgan++;
    phienNap++;
    phienPhat++;
    phienPopup++;
    cancelAnimationFrame(khungTieuDiem);
    nhieu.huy();
    dongTatCaPopup();
    dungPhat();
    giaiPhongDanhSach();
    dangXoa.clear();
    cacNutNgan.clear();
    cacSoNgan.clear();
    for (const n of NGAN) dsTatCa[n.ma] = [];
  };
}
