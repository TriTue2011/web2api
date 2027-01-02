// Vỏ web mới: điều hướng, quyền xem, giữ chỗ và nạp từng trang.
import {
  h, bieuTuong, hoi, toast, baoLoi, trong, chonXo, popup, cho, mo404,
} from './bo-phan.js';
import { lenh } from './thiet-bi.js';

const K = window.Khung;
const GOC = document.getElementById('ung-dung');

const NAP = {
  'tong-quan': () => import('./tong-quan/trang.js'),
  'tro-ly': () => import('./tro-ly/trang.js'),
  nha: () => import('./nha/trang.js'),
  camera: () => import('./camera/trang.js'),
  nhac: () => import('./nhac/trang.js'),
  'doi-song': () => import('./doi-song/trang.js'),
  ai: () => import('./ai/trang.js'),
  mang: () => import('./mang/trang.js'),
  kenh: () => import('./kenh/trang.js'),
  'he-thong': () => import('./he-thong/trang.js'),
};

const MA_MANG = new Set(['adguard', 'mikrotik-routeros', 'zte-e2633']);

function coMang({ tinhNang }) {
  return tinhNang === null || (
    Array.isArray(tinhNang.modules)
    && tinhNang.modules.some((m) => m && MA_MANG.has(m.id))
  );
}

function laQuanTri({ toi, tinhNang }) {
  return toi?.vai === 'admin'
    && tinhNang?.ma !== 403
    && tinhNang?.status !== 403
    && tinhNang?.error?.code !== 'permission_error';
}

const TRANG = [
  {
    nhom: 'HẰNG NGÀY',
    muc: [
      { ma: 'tong-quan', ten: 'Tổng quan', icon: 'tong-quan' },
      { ma: 'tro-ly', ten: 'Trợ lý', icon: 'tro-ly' },
      { ma: 'nha', ten: 'Nhà', icon: 'nha' },
      { ma: 'camera', ten: 'Camera', icon: 'camera' },
      { ma: 'nhac', ten: 'Nhạc và loa', icon: 'nhac' },
      { ma: 'doi-song', ten: 'Đời sống', icon: 'doi-song' },
    ],
  },
  {
    nhom: 'VẬN HÀNH',
    can: laQuanTri,
    muc: [
      { ma: 'ai', ten: 'AI', icon: 'ai' },
      { ma: 'mang', ten: 'Mạng', icon: 'mang', can: coMang },
      { ma: 'kenh', ten: 'Kênh', icon: 'kenh' },
      { ma: 'he-thong', ten: 'Hệ thống', icon: 'he-thong' },
    ],
  },
];

const NHANH = ['tong-quan', 'tro-ly', 'nha', 'camera'];
const mocCot = window.matchMedia('(max-width: 819px)');

let toi = null;
let tinhNang = null;
let loiQuyenTinhNang = false;
let lanTaiTinhNang = null;
let nhomDuocXem = [];
let trangDuocXem = [];
let phienVe = 0;
let phienKhoiDong = 0;
let donTab = null;
let chanRoiTab = null;
let dangHoiRoiTab = false;
let tinHieuTab = null;
let trangHienTai = null;
let nutPhuVung = null;
let chonTabVung = null;
let noiDungTab = null;
let tieuDeTrang = null;
let hangTab = null;
let cotTrai = null;
let thanhDuoi = null;
let moDongCot = null;
let dongCot = null;
let huyLangNghe = null;
let huyGiuCho = null;
let huyHangTruot = null;
let huyTheoDoiDieuHuong = null;
let dangHoiDangXuat = false;
let dangDangXuat = false;

const moDunTrang = new Map();
const dangXetTrang = new Map();
const trangDaXet = new Map();

function nguCanhCan() {
  return { toi, tinhNang };
}

// Nhắc hẹn tới giờ trên web: hỏi đều khi trang đang hiện, hiện chung một popup.
let henHoiNhac = null;
let dangHoiNhac = false;
let thoiHoiNhac = false;
let hopNhac = null;
let thanNhac = null;

function hienNhac(ds) {
  if (!hopNhac?.dangHien?.()) {
    thanNhac = h('div', {});
    const p = popup({
      ten: 'Nhắc việc',
      than: thanNhac,
      chan: h('div', {}, h('button', { type: 'button', class: 'nut', onclick: () => p.dong() }, 'Đã biết')),
    });
    hopNhac = p;
  }
  for (const n of ds) {
    const dong = h('div', {});
    dong.textContent = String(n?.chu ?? '');
    thanNhac.append(dong);
  }
}

async function hoiNhac() {
  if (dangHoiNhac || thoiHoiNhac || document.visibilityState !== 'visible' || !laQuanTri(nguCanhCan())) return;
  dangHoiNhac = true;
  try {
    const luu = localStorage.getItem('w2a_nhac_cuoi');
    const sau = luu === null ? null : Number(luu);
    const coSau = sau !== null && Number.isFinite(sau);
    const kq = await lenh('tro_ly.tri_nho', 'nhac_moi', coSau ? { sau } : {});
    const ds = Array.isArray(kq?.nhac) ? kq.nhac : [];
    // Đủ 50 hàng thì mới lưu tới hàng cuối đã nhận, lượt sau hỏi tiếp phần còn lại.
    const moc = ds.length ? Number(ds[ds.length - 1]?.id) : Number(kq?.cuoi);
    if (Number.isFinite(moc)) {
      localStorage.setItem('w2a_nhac_cuoi', String(Math.max(moc, coSau ? sau : 0)));
    }
    if (ds.length) hienNhac(ds);
  } catch (e) {
    if (e?.ma === 403 || e?.ma === 404) thoiHoiNhac = true;
  } finally {
    dangHoiNhac = false;
  }
}

function batDauHoiNhac() {
  if (henHoiNhac !== null) return;
  void hoiNhac();
  henHoiNhac = setInterval(() => { void hoiNhac(); }, 30_000);
  document.addEventListener('visibilitychange', () => {
    if (document.visibilityState === 'visible') void hoiNhac();
  });
}

function taiTinhNang() {
  if (!lanTaiTinhNang) {
    lanTaiTinhNang = Promise.resolve()
      .then(() => K.taiTinhNang())
      .then((j) => j ?? null)
      .catch((e) => {
        loiQuyenTinhNang = e?.ma === 403 || e?.code === 'permission_error';
        return null;
      });
  }
  return lanTaiTinhNang;
}

// Vai trò luôn được kiểm tra, kể cả khi mất kết nối.
async function duDieuKien(can, batBuoc = false) {
  if (typeof can !== 'function') return true;
  if (tinhNang === null && !batBuoc) return true;
  try {
    return (await can(nguCanhCan())) !== false;
  } catch (e) {
    if (batBuoc || mo404(e) || e?.ma === 403) return false;
    return tinhNang === null;
  }
}

async function locDieuHuong() {
  const ketQua = await Promise.all(TRANG.map(async (nhom) => {
    if (nhom.can && loiQuyenTinhNang) return null;
    if (!(await duDieuKien(nhom.can, true))) return null;

    const muc = await Promise.all(nhom.muc.map(async (t) => (
      await duDieuKien(t.can) ? t : null
    )));

    const con = muc.filter(Boolean);
    return con.length ? { ...nhom, muc: con } : null;
  }));

  nhomDuocXem = ketQua.filter(Boolean);
  trangDuocXem = nhomDuocXem.flatMap((g) => g.muc);
}

function timTrang(ma) {
  return trangDuocXem.find((t) => t.ma === ma);
}

function trangCoMuc(t) {
  if (!t) return false;
  const kq = trangDaXet.get(t.ma);
  return !kq || kq.chuaLam || kq.loi || kq.tab.length > 0;
}

function trangDau() {
  return trangDuocXem.find(trangCoMuc);
}

function napMoDunTrang(t) {
  if (!moDunTrang.has(t.ma)) {
    const nap = NAP[t.ma];

    const lan = Promise.resolve()
      .then(() => nap ? nap() : { default: { chuaLam: true } })
      .then((m) => m.default || m)
      .catch((e) => {
        moDunTrang.delete(t.ma);

        if (mo404(e) || (
          e instanceof TypeError
          && /dynamically imported module|module script|importing a module|load failed/i.test(e.message)
        )) {
          return { chuaLam: true };
        }

        throw e;
      });

    moDunTrang.set(t.ma, lan);
  }

  return moDunTrang.get(t.ma);
}

// Chỉ nạp mô tả khi cần hiện mục điều hướng.
// Mã của từng tab chỉ nạp khi mở tab.
function xetTrang(t, lamMoi = false) {
  if (dangXetTrang.has(t.ma)) return dangXetTrang.get(t.ma);

  if (!lamMoi && trangDaXet.has(t.ma)) {
    return Promise.resolve(trangDaXet.get(t.ma));
  }

  const lan = (async () => {
    let kq;

    try {
      const trang = await napMoDunTrang(t);

      if (trang.chuaLam) {
        kq = { trang, chuaLam: true, tab: [] };
      } else {
        const ds = Array.isArray(trang.tab) ? trang.tab : [];

        const ketQua = await Promise.all(ds.map(async (x) => {
          if (!x || !x.ma || typeof x.nap !== 'function') return null;
          return await duDieuKien(x.can) ? x : null;
        }));

        kq = { trang, chuaLam: false, tab: ketQua.filter(Boolean) };
      }
    } catch (e) {
      kq = { loi: e, chuaLam: false, tab: [] };
    }

    trangDaXet.set(t.ma, kq);
    dongBoDieuHuong();
    return kq;
  })().finally(() => dangXetTrang.delete(t.ma));

  dangXetTrang.set(t.ma, lan);
  return lan;
}

function di(duong) {
  if (dangDangXuat) return;

  const ma = String(duong || '');
  const moi = ma.startsWith('#') ? ma : `#/${ma.replace(/^\/+/, '')}`;

  if (location.hash !== moi) location.hash = moi;
}

function thayDuong(duong) {
  if (location.hash !== duong) {
    history.replaceState(history.state, '', duong);
  }
}

function phanTichHash() {
  const phan = location.hash.replace(/^#\/?/, '').split('/').filter(Boolean)
    .map((s) => {
      try {
        return decodeURIComponent(s);
      } catch {
        return s;
      }
    });

  if (phan[0] === 'nhac-va-loa') phan[0] = 'nhac';

  return {
    trang: phan[0] || 'tong-quan',
    tab: phan[1] || null,
    du: phan.slice(2),
  };
}

function datNutPhu(node) {
  if (!nutPhuVung) return;

  const ds = (Array.isArray(node) ? node : [node]).filter(Boolean);

  for (const n of ds) {
    if (!(n instanceof Element) || n.hasAttribute('aria-label')) continue;
    const chu = (n.textContent || '').trim() || n.getAttribute('title');
    if (chu) n.setAttribute('aria-label', chu);
  }

  nutPhuVung.replaceChildren(...ds);
}

// Giữ chỗ theo trang, tab và ngăn.
// Không lưu nội dung biểu mẫu hoặc nội dung trò chuyện.
let khoaHienTai = null;
let khoaTab = null;
let luotKhoiPhuc = 0;
let dungKhoiPhuc = null;
let dangKhoiPhuc = false;
let daTuCuon = false;
let tamNgungLuu = false;
let daDatBoLoc = false;

function docKho(khoa, macDinh) {
  if (dangDangXuat) return macDinh;

  try {
    const chu = sessionStorage.getItem(khoa);
    return chu === null ? macDinh : JSON.parse(chu) ?? macDinh;
  } catch {
    return macDinh;
  }
}

function ghiKho(khoa, giaTri) {
  if (dangDangXuat) return;

  try {
    sessionStorage.setItem(khoa, JSON.stringify(giaTri));
  } catch {
    // Trình duyệt có thể không cho lưu.
  }
}

function docSoCuon() {
  const so = docKho('web2api_cuon', {});
  return so && typeof so === 'object' && !Array.isArray(so) ? so : {};
}

function dangChoNoiDung(vung) {
  return !!vung && (
    vung.getAttribute('aria-busy') === 'true'
    || vung.hasAttribute('data-cho-noi-dung')
  );
}

// Khi chưa trở lại được vị trí cũ, không ghi vị trí tạm lên vị trí đã lưu.
function luuCuon(khoa) {
  const k = khoa || khoaHienTai;
  const vung = noiDungTab;

  if (!k || !vung || tamNgungLuu || dangDangXuat) return;
  if (k !== khoaHienTai) return;
  if (dangChoNoiDung(vung)) return;
  if (dangKhoiPhuc && !daTuCuon) return;

  const so = docSoCuon();
  so[k] = Math.max(0, Math.round(vung.scrollTop));
  ghiKho('web2api_cuon', so);
}

function luuLoc(khoa, loc) {
  if (khoa && !dangDangXuat) ghiKho(`web2api_loc_${khoa}`, loc || {});
}

function docLoc(khoa) {
  return khoa ? docKho(`web2api_loc_${khoa}`, null) : null;
}

function khoaOLoc(khoa) {
  const ai = toi?.id ?? toi?.email;

  if (ai === undefined || ai === null || String(ai) === '') return null;

  return `web2api_o_loc_${encodeURIComponent(String(ai))}_${khoa}`;
}

const O_LOC = [
  'input[type="search"]',
  'input[data-o-tim]',
  'input[data-loc]',
  'select[data-loc]',
  'select[data-bo-loc]',
  '.thanh-loc select',
  '.hang-loc select',
  '.cam-hang-loc select',
  '.hang-tren-nha select[data-chon-phong]',
  '.thanh-thu-vien select',
].join(',');

function cacOLoc(vung) {
  return [...vung.querySelectorAll(O_LOC)].filter((o) => {
    if (o.closest('dialog,[data-khong-nho],[hidden]')) return false;
    if (o.matches('[data-chon-tab],[data-chon-ngan]')) return false;

    if (o instanceof HTMLInputElement) {
      return ['search', 'text', 'date', 'month', 'number', 'checkbox'].includes(o.type)
        && !o.matches('[autocomplete="username"],[autocomplete="one-time-code"]');
    }

    return o instanceof HTMLSelectElement;
  });
}

function nhanOLoc(o) {
  return o.dataset.loc || o.dataset.boLoc || o.dataset.oTim
    || o.id || o.name || o.getAttribute('aria-label') || o.type;
}

function tenOLoc(o, ds) {
  const ten = nhanOLoc(o);
  const cungTen = ds.filter((x) => nhanOLoc(x) === ten);
  return `${ten}:${cungTen.indexOf(o)}`;
}

function luuOLoc(khoa = khoaHienTai) {
  if (!khoa || !noiDungTab || tamNgungLuu || dangDangXuat) return;
  if (khoa !== khoaHienTai || dangChoNoiDung(noiDungTab)) return;
  if (dangKhoiPhuc && !daDatBoLoc && !daTuCuon) return;

  const khoaLuu = khoaOLoc(khoa);
  if (!khoaLuu) return;

  const ds = cacOLoc(noiDungTab);
  if (!ds.length) return;

  const loc = Object.create(null);

  for (const o of ds) {
    loc[tenOLoc(o, ds)] = o.type === 'checkbox' ? o.checked : o.value;
  }

  ghiKho(khoaLuu, loc);
}

function datKhoaCuon(khoa) {
  if (!khoa || khoa === khoaHienTai || dangDangXuat) return;

  // Lưu ngăn cũ trước khi trang con thay các ô của ngăn mới.
  luuCuon();
  luuOLoc();
  dungKhoiPhuc?.();

  khoaHienTai = khoa;
  dangKhoiPhuc = true;
  daTuCuon = false;
  daDatBoLoc = false;
}

function khoiPhucCuon(khoa) {
  const vung = noiDungTab;
  if (!vung || dangDangXuat) return;

  if (khoa && khoa !== khoaHienTai) datKhoaCuon(khoa);

  const k = khoaHienTai;
  if (!k) return;

  dungKhoiPhuc?.();

  const luot = ++luotKhoiPhuc;
  const dich = Math.max(0, Number(docSoCuon()[k]) || 0);
  const khoaLuu = khoaOLoc(k);
  const giaTriLoc = khoaLuu ? docKho(khoaLuu, {}) : {};
  const loc = giaTriLoc && typeof giaTriLoc === 'object' && !Array.isArray(giaTriLoc)
    ? giaTriLoc : {};
  const daDat = new Set();
  const batDau = performance.now();
  const huy = new AbortController();
  const signal = huy.signal;

  let khung = 0;
  let hen = 0;
  let daDung = false;
  let lanOnDinh = 0;
  let caoCu = -1;
  let diemCham = null;
  let dangKeoThanhCuon = false;

  dangKhoiPhuc = true;
  daTuCuon = false;
  daDatBoLoc = Object.keys(loc).length === 0;

  const conDung = () => !daDung && !dangDangXuat
    && luot === luotKhoiPhuc
    && vung === noiDungTab
    && khoaHienTai === k;

  // Dọn bộ theo dõi không đồng nghĩa với đã khôi phục thành công.
  // Chỉ khi đến đúng chỗ hoặc người dùng tự cuộn mới được ghi vị trí mới.
  function xong(daDen = false) {
    if (daDung) return;

    daDung = true;
    cancelAnimationFrame(khung);
    clearTimeout(hen);
    theoDoi.disconnect();
    theoDoiCo.disconnect();
    huy.abort();

    if (luot === luotKhoiPhuc) {
      if (daDen || daTuCuon) dangKhoiPhuc = false;
      dungKhoiPhuc = null;
    }
  }

  function tuCuon() {
    if (!conDung() || dangChoNoiDung(vung)) return;
    if (vung.scrollHeight <= vung.clientHeight + 1) return;

    daTuCuon = true;
    xong(true);
  }

  function khiLan(e) {
    if (e.ctrlKey || e.defaultPrevented || !e.deltaY) return;
    tuCuon();
  }

  function batDauCham(e) {
    diemCham = e.touches.length === 1
      ? { x: e.touches[0].clientX, y: e.touches[0].clientY }
      : null;
  }

  function khiCham(e) {
    if (!diemCham || e.touches.length !== 1 || e.defaultPrevented) return;

    const dx = Math.abs(e.touches[0].clientX - diemCham.x);
    const dy = Math.abs(e.touches[0].clientY - diemCham.y);

    if (dy > 5 && dy > dx) tuCuon();
  }

  function phim(e) {
    if (e.defaultPrevented || e.isComposing) return;
    if (e.altKey || e.ctrlKey || e.metaKey) return;

    if (e.target instanceof Element
      && e.target.closest('input,select,textarea,button,a,[contenteditable="true"]')) {
      return;
    }

    if (['ArrowUp', 'ArrowDown', 'PageUp', 'PageDown', 'Home', 'End', ' '].includes(e.key)) {
      tuCuon();
    }
  }

  function batDauKeo(e) {
    if (e.pointerType !== 'mouse' || e.target !== vung) return;

    const r = vung.getBoundingClientRect();
    const rongThanh = vung.offsetWidth - vung.clientWidth;

    dangKeoThanhCuon = rongThanh > 0 && e.clientX >= r.right - rongThanh;
  }

  function khiKeo() {
    if (dangKeoThanhCuon) tuCuon();
  }

  function hetKeo() {
    dangKeoThanhCuon = false;
  }

  function datLoc() {
    const ds = cacOLoc(vung);
    let doi = false;

    for (const o of ds) {
      const ten = tenOLoc(o, ds);

      if (daDat.has(ten) || !Object.hasOwn(loc, ten)) continue;
      if (o.disabled || !o.isConnected) continue;

      const gt = loc[ten];

      if (o instanceof HTMLSelectElement
        && ![...o.options].some((x) => x.value === String(gt))) {
        continue;
      }

      daDat.add(ten);

      if (o.type === 'checkbox') {
        if (o.checked === !!gt) continue;
        o.checked = !!gt;
      } else {
        if (o.value === String(gt)) continue;
        o.value = String(gt);
      }

      doi = true;
      tamNgungLuu = true;

      try {
        const suKien = o instanceof HTMLSelectElement || o.type === 'checkbox'
          ? 'change' : 'input';

        o.dispatchEvent(new Event(suKien, { bubbles: true }));
      } finally {
        tamNgungLuu = false;
      }

      if (!conDung()) break;
    }

    daDatBoLoc = Object.keys(loc).every((ten) => daDat.has(ten));

    return doi;
  }

  function henDat() {
    if (!conDung() || khung) return;
    khung = requestAnimationFrame(dat);
  }

  function dat() {
    khung = 0;
    clearTimeout(hen);
    hen = 0;

    if (!conDung()) return;

    // Nội dung đang nạp hoặc đang chờ thử lại.
    // Không đặt về đầu và không chạy bộ hẹn giờ liên tục.
    if (dangChoNoiDung(vung)) {
      lanOnDinh = 0;
      caoCu = -1;
      return;
    }

    const doiLoc = datLoc();

    if (!conDung() || dangChoNoiDung(vung)) return;

    const cao = vung.scrollHeight;
    const toiDa = Math.max(0, cao - vung.clientHeight);
    const viTri = Math.min(dich, toiDa);

    if (Math.abs(vung.scrollTop - viTri) > 0.5) {
      vung.scrollTop = viTri;
    }

    if (!doiLoc && cao === caoCu) lanOnDinh++;
    else lanOnDinh = 0;

    caoCu = cao;

    const daDen = Math.abs(vung.scrollTop - dich) <= 1;
    const daVeXong = vung.hasAttribute('data-noi-dung-san-sang');

    // Danh sách đã nạp đủ nhưng ngắn hơn trước, chẳng hạn sau khi xoá.
    // Khi đó vị trí cuối danh sách là vị trí gần nhất có thể trở lại.
    const daDenCuoi = daVeXong
      && toiDa < dich
      && Math.abs(vung.scrollTop - toiDa) <= 1;

    if ((daDen || daDenCuoi)
      && (daDatBoLoc || daVeXong)
      && lanOnDinh >= 2) {
      daDatBoLoc = true;
      xong(true);
      return;
    }

    // Hết thời gian thử đều đặn thì chỉ chờ nội dung thay đổi.
    // Tuyệt đối không coi hết thời gian là đã khôi phục được vị trí.
    if (performance.now() - batDau < 6000 || lanOnDinh < 2) {
      hen = setTimeout(henDat, 90);
    }
  }

  const theoDoi = new MutationObserver(() => {
    if (!conDung()) return;
    lanOnDinh = 0;
    henDat();
  });

  const theoDoiCo = new ResizeObserver(() => {
    if (!conDung()) return;
    henDat();
  });

  theoDoi.observe(vung, {
    childList: true,
    subtree: true,
    attributes: true,
    attributeFilter: [
      'aria-busy',
      'data-cho-noi-dung',
      'data-noi-dung-san-sang',
      'hidden',
      'disabled',
      'src',
    ],
  });

  theoDoiCo.observe(vung);

  vung.addEventListener('load', henDat, { capture: true, signal });
  vung.addEventListener('loadedmetadata', henDat, { capture: true, signal });
  vung.addEventListener('wheel', khiLan, { passive: true, signal });
  vung.addEventListener('touchstart', batDauCham, { passive: true, signal });
  vung.addEventListener('touchmove', khiCham, { passive: true, signal });
  vung.addEventListener('touchend', () => { diemCham = null; }, { signal });
  vung.addEventListener('touchcancel', () => { diemCham = null; }, { signal });
  vung.addEventListener('pointerdown', batDauKeo, { passive: true, signal });
  vung.addEventListener('scroll', khiKeo, { passive: true, signal });
  window.addEventListener('pointerup', hetKeo, { passive: true, signal });
  window.addEventListener('pointercancel', hetKeo, { passive: true, signal });
  vung.addEventListener('keydown', phim, { signal });

  dungKhoiPhuc = xong;
  henDat();
}

function ganGiuCho(vung, phien) {
  const huy = new AbortController();
  const signal = huy.signal;

  let henLuu = 0;
  let khungNgan = 0;
  let nganCu = null;

  const conDung = () => !dangDangXuat
    && phien === phienVe
    && vung === noiDungTab;

  function luu() {
    if (!conDung() || tamNgungLuu) return;
    if (dangChoNoiDung(vung)) return;

    const khoa = khoaHienTai;

    clearTimeout(henLuu);

    henLuu = setTimeout(() => {
      if (conDung() && khoa === khoaHienTai) luuCuon(khoa);
    }, 100);
  }

  function khiLoc(e) {
    if (!conDung() || tamNgungLuu) return;
    if (!(e.target instanceof Element) || !e.target.matches(O_LOC)) return;
    if (e.target.matches('[data-chon-tab],[data-chon-ngan]')) return;
    if (e.target.closest('dialog,[data-khong-nho],[hidden]')) return;
    if (dangChoNoiDung(vung)) return;

    // Người dùng đã chủ động đổi bộ lọc.
    // Không để lần khôi phục cũ kéo danh sách trở lại.
    dungKhoiPhuc?.(true);
    dangKhoiPhuc = false;
    daDatBoLoc = true;
    luuOLoc();
  }

  function doiNgan(ma) {
    if (!conDung() || !khoaTab || !ma || ma === nganCu) return;

    nganCu = ma;

    const khoa = `${khoaTab}/${encodeURIComponent(ma)}`;

    datKhoaCuon(khoa);
    cancelAnimationFrame(khungNgan);

    khungNgan = requestAnimationFrame(() => {
      if (conDung() && khoaHienTai === khoa) khoiPhucCuon(khoa);
    });
  }

  function docNgan() {
    if (!conDung()) return;

    const khung = vung.querySelector('.khung-hai[data-ngan-hien-tai]');

    if (khung) doiNgan(khung.dataset.nganHienTai);
  }

  const theoDoi = new MutationObserver(docNgan);

  theoDoi.observe(vung, {
    childList: true,
    subtree: true,
    attributes: true,
    attributeFilter: ['data-ngan-hien-tai'],
  });

  vung.addEventListener('scroll', luu, { passive: true, signal });
  vung.addEventListener('input', khiLoc, { signal });
  vung.addEventListener('change', khiLoc, { signal });

  vung.addEventListener('w2a-doi-ngan', (e) => {
    doiNgan(e.detail?.ma);
  }, { signal });

  return () => {
    clearTimeout(henLuu);
    cancelAnimationFrame(khungNgan);
    theoDoi.disconnect();
    huy.abort();
  };
}

// Chỉ cuộn chính hàng ngang. Không làm trang cuộn theo.
function duaVaoTamMat(hang, muc) {
  if (!hang || !muc || !hang.contains(muc)) return;

  const khung = hang.getBoundingClientRect();
  const o = muc.getBoundingClientRect();

  if (!khung.width || !o.width) return;

  const le = Math.min(12, khung.width / 8);

  if (o.left < khung.left + le) hang.scrollLeft += o.left - khung.left - le;
  else if (o.right > khung.right - le) hang.scrollLeft += o.right - khung.right + le;
}

function ganHangTruot(goc) {
  const mauHang = [
    '.hang-tab',
    '.hang-ngan',
    '.thanh-loc',
    '.hang-loc',
    '.cam-hang-loc',
    '.bd-khoang',
    '[data-hang-truot]',
  ].join(',');

  const mauChon = [
    '[aria-selected="true"]',
    '[aria-pressed="true"]',
    '[aria-current="page"]',
    '.chon',
  ].join(',');

  const ds = new Map();
  let khung = 0;

  function capNhat(hang, keo = false) {
    const rong = hang.scrollWidth - hang.clientWidth;

    hang.classList.toggle('mo-trai', hang.scrollLeft > 2);
    hang.classList.toggle('mo-phai', rong - hang.scrollLeft > 2);

    if (keo) {
      const muc = hang.querySelector(mauChon);
      if (muc) duaVaoTamMat(hang, muc);
    }
  }

  const co = new ResizeObserver((dsDoi) => {
    for (const x of dsDoi) capNhat(x.target, true);
  });

  function quet() {
    khung = 0;

    for (const [hang, huy] of ds) {
      if (goc.contains(hang)) continue;

      huy.abort();
      co.unobserve(hang);
      ds.delete(hang);
    }

    for (const hang of goc.querySelectorAll(mauHang)) {
      if (ds.has(hang)) continue;

      const huy = new AbortController();
      ds.set(hang, huy);

      const signal = huy.signal;

      hang.addEventListener('scroll', () => capNhat(hang), {
        passive: true,
        signal,
      });

      hang.addEventListener('focusin', (e) => {
        duaVaoTamMat(hang, e.target);
      }, { signal });

      co.observe(hang);
      capNhat(hang, true);
    }
  }

  function henQuet() {
    if (!khung) khung = requestAnimationFrame(quet);
  }

  const theoDoi = new MutationObserver((dsDoi) => {
    let themBot = false;

    for (const x of dsDoi) {
      const hang = x.target instanceof Element ? x.target.closest(mauHang) : null;

      if (hang && ds.has(hang)) capNhat(hang, true);
      if (x.type === 'childList') themBot = true;
    }

    if (themBot) henQuet();
  });

  theoDoi.observe(goc, {
    subtree: true,
    childList: true,
    attributes: true,
    attributeFilter: ['aria-selected', 'aria-current', 'aria-pressed'],
  });

  quet();

  return () => {
    cancelAnimationFrame(khung);
    theoDoi.disconnect();
    co.disconnect();

    for (const huy of ds.values()) huy.abort();

    ds.clear();
  };
}

let dangDungDieuKhien = false;
let anDungDieuKhien = false;

function coDungDieuKhien() {
  if (anDungDieuKhien || !tinhNang) return false;

  return tinhNang.dung_dieu_khien === true
    || Number(tinhNang.kha_nang_lien_ket?.dung_dieu_khien) > 0;
}

async function dungDieuKhien() {
  if (dangDungDieuKhien || !coDungDieuKhien() || dangDangXuat) return;

  dangDungDieuKhien = true;

  const nut = cotTrai?.querySelector('[data-bam="dung-dieu-khien"]');

  function chuaCo() {
    anDungDieuKhien = true;
    nut?.remove();
    toast('Chưa có trên bản này');
  }

  try {
    // Giữ nút hoạt động khi đang hỏi để có thể trả tiêu điểm lúc huỷ.
    const dongY = await hoi({
      ten: 'Dừng điều khiển',
      chu: 'Dừng mọi điều khiển nhà ngay bây giờ?',
      nut: 'Dừng điều khiển',
      nguyHiem: true,
    });

    if (!dongY || dangDangXuat) return;

    if (nut) nut.disabled = true;

    const { ma, j } = await K.goi('api/dung-dieu-khien', {
      method: 'POST',
      json: {},
    });

    if (ma === 404 || ma === 501) {
      chuaCo();
      return;
    }

    if (j?.ok === false) {
      throw new Error(j.loi || j.message || 'Không dừng được điều khiển.');
    }

    toast('Đã dừng điều khiển.');
  } catch (e) {
    if (mo404(e)) chuaCo();
    else toast(e?.message || 'Không dừng được điều khiển.');
  } finally {
    dangDungDieuKhien = false;
    if (nut?.isConnected) nut.disabled = false;
  }
}

// Chỉ xoá dấu vết của phiên web.
// Giữ kho Thư viện, bộ màu, mức tiếng và lựa chọn thu gọn cột.
function khoaCuaPhien(k) {
  return k.startsWith('web2api_') || k.startsWith('w2a_');
}

function donBoNhoPhien() {
  try {
    const ds = [];

    for (let i = 0; i < sessionStorage.length; i++) {
      const k = sessionStorage.key(i);
      if (k && khoaCuaPhien(k)) ds.push(k);
    }

    for (const k of ds) sessionStorage.removeItem(k);
  } catch {
    // Trình duyệt có thể chặn bộ nhớ phiên.
  }
}

async function dangXuat() {
  if (dangHoiDangXuat || dangDangXuat) return;

  dangHoiDangXuat = true;
  let mau;

  try {
    const dongY = await hoi({
      ten: 'Đăng xuất',
      chu: 'Đăng xuất khỏi máy này? Thư viện vẫn được giữ trên máy này. Bộ lọc và vị trí đang xem sẽ được xoá.',
      nut: 'Đăng xuất',
    });

    if (!dongY) return;

    mau = window.MauNen?.lay();
    dangDangXuat = true;

    // Chặn việc ghi trước khi Khung chuyển trang.
    dungKhoiPhuc?.();
    huyGiuCho?.();
    huyGiuCho = null;

    donBoNhoPhien();

    const kq = await K.dangXuat();

    if (kq === false) {
      dangDangXuat = false;

      if (noiDungTab?.isConnected) {
        huyGiuCho = ganGiuCho(noiDungTab, phienVe);
        if (dangKhoiPhuc) khoiPhucCuon(khoaHienTai);
      }

      return;
    }

    donBoNhoPhien();

    if (mau !== undefined) window.MauNen?.dat(mau);
  } catch (e) {
    if (dangDangXuat) {
      dangDangXuat = false;

      if (noiDungTab?.isConnected && !huyGiuCho) {
        huyGiuCho = ganGiuCho(noiDungTab, phienVe);
        if (dangKhoiPhuc) khoiPhucCuon(khoaHienTai);
      }
    }

    if (mau !== undefined) {
      try {
        window.MauNen?.dat(mau);
      } catch {
        // Màu hiện tại vẫn dùng được.
      }
    }

    toast(e?.message || 'Không đăng xuất được.');
  } finally {
    dangHoiDangXuat = false;
  }
}

function chonMau() {
  const mauNen = window.MauNen;
  if (!mauNen) return;

  const luoi = h('div', {
    class: 'luoi-mau',
    role: 'radiogroup',
    'aria-label': 'Màu nền',
  });

  function veMau() {
    luoi.replaceChildren(...mauNen.ds.map(([ma, ten]) => h('button', {
      class: 'o-mau',
      type: 'button',
      role: 'radio',
      'data-chon-mau': ma,
      'aria-checked': String(mauNen.lay() === ma),
      onclick: () => {
        mauNen.dat(ma);
        veMau();

        [...luoi.querySelectorAll('[data-chon-mau]')]
          .find((n) => n.dataset.chonMau === ma)?.focus({ preventScroll: true });
      },
    },
    h('span', {
      class: 'thu-mau',
      'aria-hidden': 'true',
      ...(ma === 'theo-may' ? {} : { 'data-mau': ma }),
    }, h('span', { class: 'thu-chu' }, 'Aa'), h('span', { class: 'thu-nhan' })),
    h('span', {}, ten))));
  }

  veMau();

  popup({
    ten: 'Màu nền',
    phu: 'Chữ tự đổi theo cho dễ đọc. Mỗi máy nhớ một màu riêng.',
    than: luoi,
    rong: 640,
  });
}

function veCot(signal) {
  const cot = h('aside', { id: 'cot', 'aria-label': 'Điều hướng' });

  let gon = false;
  let nutMoCuoi = null;

  try {
    gon = localStorage.getItem('web2api_cot') === 'gon';
  } catch {
    // Vẫn dùng được khi không lưu được lựa chọn.
  }

  cot.classList.toggle('gon', gon);

  dongCot = (traTieuDiem = true) => {
    if (!cot.classList.contains('mo')) return;

    cot.classList.remove('mo');

    document.querySelector('[data-bam="mo-cot"]')
      ?.setAttribute('aria-expanded', 'false');

    if (traTieuDiem && nutMoCuoi?.isConnected) {
      nutMoCuoi.focus({ preventScroll: true });
    }
  };

  moDongCot = (nut) => {
    if (cot.classList.contains('mo')) {
      dongCot();
      return;
    }

    nutMoCuoi = nut || document.activeElement;

    cot.classList.add('mo');

    document.querySelector('[data-bam="mo-cot"]')
      ?.setAttribute('aria-expanded', 'true');

    napMoTaDieuHuong(trangDuocXem);

    const muc = cot.querySelector('[aria-current="page"]:not([hidden])')
      || cot.querySelector('.muc-cot:not([hidden])');

    muc?.focus({ preventScroll: true });
    muc?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
  };

  const nutThu = h('button', {
    class: 'nut nut-icon nut-thu-gon',
    type: 'button',
    'data-bam': 'thu-gon',
    onclick: () => {
      const moi = !cot.classList.contains('gon');

      cot.classList.toggle('gon', moi);
      dongBoNutThu();

      try {
        localStorage.setItem('web2api_cot', moi ? 'gon' : 'mo');
      } catch {
        // Không cần lưu mới thu được cột.
      }
    },
  }, bieuTuong('thu-gon'));

  function dongBoNutThu() {
    const dangGon = cot.classList.contains('gon');
    const nhan = dangGon ? 'Mở rộng cột' : 'Thu gọn cột';

    nutThu.setAttribute('aria-label', nhan);
    nutThu.title = nhan;
    nutThu.setAttribute('aria-expanded', String(!dangGon));
  }

  dongBoNutThu();
  cot.append(nutThu);

  for (const nhom of nhomDuocXem) {
    const boc = h('div', { class: 'nhom-dieu-huong' },
      h('div', { class: 'nhom-cot' }, nhom.nhom));

    for (const t of nhom.muc) {
      boc.append(h('button', {
        class: 'muc-cot',
        type: 'button',
        'data-trang': t.ma,
        'aria-label': t.ten,
        title: t.ten,
        hidden: true,
        onclick: () => {
          dongCot(false);
          di(t.ma);
        },
      }, bieuTuong(t.icon), h('span', { class: 'nhan-muc' }, t.ten)));
    }

    boc.hidden = true;
    cot.append(boc);
  }

  const duoi = h('div', { class: 'cot-duoi' });

  function nutViecCot(ma, ten, icon, bam) {
    return h('button', {
      class: 'viec-cot',
      type: 'button',
      title: ten,
      'aria-label': ten,
      'data-bam': ma,
      onclick: bam,
    }, bieuTuong(icon), h('span', { class: 'nhan-muc' }, ten));
  }

  if (window.MauNen) {
    duoi.append(nutViecCot('mau-nen', 'Màu nền', 'mau', () => {
      dongCot();
      chonMau();
    }));
  }

  duoi.append(nutViecCot('dang-xuat', 'Đăng xuất', 'dang-xuat', () => {
    dongCot();
    void dangXuat();
  }));

  if (coDungDieuKhien()) {
    duoi.append(h('button', {
      class: 'nut nut-nguy',
      type: 'button',
      'data-bam': 'dung-dieu-khien',
      'aria-label': 'Dừng điều khiển',
      title: 'Dừng điều khiển',
      onclick: () => { void dungDieuKhien(); },
    }, bieuTuong('dung', 18), h('span', { class: 'chu-nut' }, 'Dừng điều khiển')));
  }

  cot.append(duoi);

  document.addEventListener('keydown', (e) => {
    if (!cot.classList.contains('mo') || document.querySelector('dialog[open]')) return;
    if (e.defaultPrevented || e.isComposing) return;

    if (e.key === 'Escape') {
      e.preventDefault();
      dongCot();
      return;
    }

    if (e.key !== 'Tab') return;

    const ds = [...cot.querySelectorAll('button:not([disabled])')]
      .filter((n) => n.getClientRects().length > 0 && !n.closest('[hidden]'));

    if (!ds.length) return;

    const i = ds.indexOf(document.activeElement);

    if (e.shiftKey && i <= 0) {
      e.preventDefault();
      ds.at(-1).focus();
    } else if (!e.shiftKey && (i < 0 || i === ds.length - 1)) {
      e.preventDefault();
      ds[0].focus();
    }
  }, { signal });

  document.addEventListener('pointerdown', (e) => {
    if (!cot.classList.contains('mo') || cot.contains(e.target)) return;
    if (e.target.closest('[data-bam="mo-cot"],[data-trang="them"],dialog')) return;

    dongCot(false);
  }, { signal });

  return cot;
}

function veThanhDuoi() {
  const thanh = h('nav', {
    class: 'thanh-duoi',
    'aria-label': 'Điều hướng nhanh',
  });

  const muc = NHANH.map(timTrang).filter(Boolean);
  muc.push({ ma: 'them', ten: 'Thêm', icon: 'them' });

  for (const t of muc) {
    thanh.append(h('button', {
      type: 'button',
      'data-trang': t.ma,
      'aria-label': t.ten,
      hidden: t.ma !== 'them',
      onclick: (e) => {
        if (t.ma === 'them') moDongCot(e.currentTarget);
        else {
          dongCot(false);
          di(t.ma);
        }
      },
    }, bieuTuong(t.icon), h('span', {}, t.ten)));
  }

  return thanh;
}

function danhDauTrang(ma) {
  trangHienTai = ma;

  for (const vung of [cotTrai, thanhDuoi]) {
    if (!vung) continue;

    for (const el of vung.querySelectorAll('[data-trang]')) {
      const laThem = el.dataset.trang === 'them';
      const dangChon = el.dataset.trang === ma
        || (laThem && ma && !NHANH.includes(ma));

      if (dangChon) el.setAttribute('aria-current', 'page');
      else el.removeAttribute('aria-current');
    }
  }
}

function dongBoDieuHuong() {
  if (!cotTrai || !thanhDuoi) return;

  for (const vung of [cotTrai, thanhDuoi]) {
    for (const nut of vung.querySelectorAll('[data-trang]')) {
      const ma = nut.dataset.trang;
      if (ma === 'them') continue;

      const t = timTrang(ma);

      nut.hidden = !t || !trangDaXet.has(ma) || !trangCoMuc(t);
    }
  }

  for (const nhom of cotTrai.querySelectorAll('.nhom-dieu-huong')) {
    nhom.hidden = !nhom.querySelector('[data-trang]:not([hidden])');
  }

  danhDauTrang(trangHienTai);
}

function napMoTaDieuHuong(ds) {
  for (const t of ds) {
    if (t && !trangDaXet.has(t.ma)) {
      void xetTrang(t).catch(() => {});
    }
  }
}

function theoDoiDieuHuong() {
  const theoDoi = new IntersectionObserver((ds) => {
    for (const x of ds) {
      if (!x.isIntersecting) continue;

      if (x.target === cotTrai) napMoTaDieuHuong(trangDuocXem);

      if (x.target === thanhDuoi) {
        napMoTaDieuHuong(NHANH.map(timTrang).filter(Boolean));
      }
    }
  });

  theoDoi.observe(cotTrai);
  theoDoi.observe(thanhDuoi);

  if (mocCot.matches) napMoTaDieuHuong(NHANH.map(timTrang).filter(Boolean));
  else napMoTaDieuHuong(trangDuocXem);

  return () => theoDoi.disconnect();
}

function veTrangChuaLam(vung, t) {
  vung.replaceChildren(trong('Trang này đang làm.'));
}

// Safari 17 chưa tự co ô xổ theo chữ đang chọn.
function datRongChonTab() {
  const sel = chonTabVung?.querySelector('select[data-chon-tab]');

  if (!sel || window.CSS?.supports?.('field-sizing', 'content')) return;

  const doRong = () => {
    if (!sel.isConnected) return;

    const chu = sel.options[sel.selectedIndex]?.textContent || '';
    const kieu = getComputedStyle(sel);
    const ve = document.createElement('canvas').getContext('2d');

    if (!ve) return;

    ve.font = `${kieu.fontWeight} ${kieu.fontSize} ${kieu.fontFamily}`;

    const rong = Math.ceil(ve.measureText(chu).width) + 26;

    sel.style.width = `${Math.max(44, rong)}px`;
  };

  if (!sel.dataset.daDoRong) {
    sel.dataset.daDoRong = '1';
    sel.addEventListener('change', doRong);
  }

  requestAnimationFrame(doRong);
}

function veHangTab(t, cacTab, tabMo) {
  hangTab.replaceChildren();
  hangTab.setAttribute('aria-label', t.ten);

  for (const x of cacTab) {
    const dangChon = x === tabMo;

    const nut = h('button', {
      class: 'tab',
      type: 'button',
      role: 'tab',
      'data-tab': x.ma,
      'aria-selected': String(dangChon),
      'aria-controls': 'noi-dung-tab',
      tabindex: dangChon ? '0' : '-1',
      onclick: () => di(`${t.ma}/${x.ma}`),
      onkeydown: (e) => {
        if (e.altKey || e.ctrlKey || e.metaKey || e.isComposing || e.defaultPrevented) return;
        if (!['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(e.key)) return;

        e.preventDefault();

        const ds = [...hangTab.querySelectorAll('[role="tab"]')];
        let i = ds.indexOf(e.currentTarget);

        if (e.key === 'Home') i = 0;
        else if (e.key === 'End') i = ds.length - 1;
        else i = (i + (e.key === 'ArrowLeft' ? -1 : 1) + ds.length) % ds.length;

        ds[i]?.focus({ preventScroll: true });
        duaVaoTamMat(hangTab, ds[i]);
        ds[i]?.click();
      },
    }, x.ten);

    hangTab.append(nut);
  }

  chonTabVung.replaceChildren(chonXo({
    muc: cacTab.map((x) => ({ ma: x.ma, ten: x.tenDt || x.ten })),
    gt: tabMo.ma,
    thuocTinh: { 'data-chon-tab': '' },
    nhan: 'Chọn mục',
    doi: (ma) => di(`${t.ma}/${ma}`),
  }));

  datRongChonTab();

  requestAnimationFrame(() => {
    duaVaoTamMat(hangTab, hangTab.querySelector('[aria-selected="true"]'));
  });
}

function goiDon(don) {
  if (typeof don !== 'function') return;

  try {
    const ketQua = don();

    if (ketQua && typeof ketQua.catch === 'function') {
      ketQua.catch(() => {});
    }
  } catch {
    // Một trang dọn lỗi không được chặn trang tiếp theo.
  }
}

function roiTab() {
  // Phải lưu trước khi dọn bộ theo dõi và trước khi gỡ nội dung.
  luuCuon();
  luuOLoc();

  dungKhoiPhuc?.();
  huyGiuCho?.();
  huyGiuCho = null;
  luotKhoiPhuc++;

  if (tinHieuTab) tinHieuTab.huy = true;
  tinHieuTab = null;
  chanRoiTab = null;
  goiDon(donTab);
  donTab = null;

  // Đóng cả hộp xác nhận của tab cũ, từ trên xuống dưới.
  // Không đóng hộp đăng nhập của Khung.
  const dsHop = [...document.querySelectorAll(
    'dialog.popup[open],dialog.bang-phai[open]',
  )].reverse();

  for (const hop of dsHop) {
    try {
      if (hop.open) hop.close();
    } catch {
      // Hộp có thể vừa được trang con đóng.
    }
  }

  khoaHienTai = null;
  khoaTab = null;
  dangKhoiPhuc = false;
  daTuCuon = false;
  daDatBoLoc = false;
  tamNgungLuu = false;
}

// Mỗi lượt vẽ có vùng riêng. Kết quả muộn chỉ chạm vùng đã gỡ.
function thayVungNoiDung() {
  const moi = h('div', {
    id: 'noi-dung-tab',
    role: 'tabpanel',
    tabindex: '-1',
    'aria-labelledby': 'tieu-de-trang',
  });

  noiDungTab.replaceWith(moi);
  noiDungTab = moi;

  return moi;
}

function thuVeLai() {
  if (dangDangXuat) return;

  const luot = phienVe + 1;

  void ve(true).catch(() => {
    if (noiDungTab && luot === phienVe) {
      noiDungTab.replaceChildren(baoLoi(
        new Error('Không mở được mục này.'),
        thuVeLai,
      ));
    }
  });
}

async function ve(lamMoi = false) {
  if (dangDangXuat) return;

  // Hỏi hàm chặn trước khi đổi tab; trả false thì giữ tab và trả địa chỉ cũ,
  // hàm lỗi thì cho rời.
  const diaChiCu = khoaHienTai || khoaTab;
  // Đang hỏi có rời không mà địa chỉ đã về chỗ cũ (bấm Quay lại): vẫn ở tab này, đừng dựng lại.
  if (dangHoiRoiTab && location.hash === diaChiCu) return;
  if (chanRoiTab && diaChiCu
    && location.hash !== diaChiCu && location.hash !== khoaTab) {
    const duongMoi = phanTichHash();
    const phanCu = (khoaTab || '').split('/');
    const cungTab = duongMoi.trang === phanCu[1]
      && (!duongMoi.tab || duongMoi.tab === phanCu[2]);
    if (!cungTab) {
      if (dangHoiRoiTab) { thayDuong(diaChiCu); return; }
      dangHoiRoiTab = true;
      let duocRoi = true;
      try { duocRoi = (await chanRoiTab()) !== false; } catch { duocRoi = true; }
      dangHoiRoiTab = false;
      // Trong lúc hỏi, địa chỉ đã về chỗ cũ: không còn rời tab nữa.
      if (location.hash === diaChiCu) return;
      if (!duocRoi) {
        thayDuong(diaChiCu);
        const oChon = chonTabVung?.querySelector('select[data-chon-tab]');
        if (oChon && phanCu[2]) oChon.value = phanCu[2];
        return;
      }
      if (dangDangXuat) return;
    }
  }

  const giuTieuDiemTab = hangTab?.contains(document.activeElement);
  const giuTieuDiemXo = chonTabVung?.contains(document.activeElement);
  const phien = ++phienVe;

  roiTab();
  datNutPhu(null);
  chonTabVung.replaceChildren();
  hangTab.replaceChildren();

  const vung = thayVungNoiDung();

  const conDung = () => !dangDangXuat
    && phien === phienVe
    && vung === noiDungTab;

  const duong = phanTichHash();

  let t = timTrang(duong.trang);
  let tabYeuCau = duong.tab;
  let du = duong.du;

  if (!t) {
    t = trangDau();
    tabYeuCau = null;
    du = [];
  }

  let kq = null;
  const daThu = new Set();

  while (t && !daThu.has(t.ma)) {
    daThu.add(t.ma);

    tieuDeTrang.textContent = t.ten;
    vung.replaceChildren(cho());

    kq = await xetTrang(t, lamMoi);

    if (!conDung()) return;

    if (kq.chuaLam || kq.loi || kq.tab.length) break;

    t = trangDuocXem.find((x) => !daThu.has(x.ma) && trangCoMuc(x));
    tabYeuCau = null;
    du = [];
  }

  if (!conDung()) return;

  if (!t || !kq) {
    danhDauTrang(null);
    tieuDeTrang.textContent = 'Trang chính';
    vung.replaceChildren(trong('Chưa có mục nào để mở.'));
    return;
  }

  danhDauTrang(t.ma);

  tieuDeTrang.textContent = kq.trang?.ten || t.ten;
  document.title = `${tieuDeTrang.textContent} · Nhà thông minh`;

  khoaTab = `#/${t.ma}`;
  khoaHienTai = khoaTab;

  vung.dataset.trang = t.ma;

  if (t.ma !== duong.trang) thayDuong(khoaTab);

  if (kq.loi) {
    vung.replaceChildren(baoLoi(
      new Error(`Không nạp được trang ${t.ten}.`),
      thuVeLai,
    ));
    return;
  }

  if (kq.chuaLam) {
    thayDuong(khoaTab);
    veTrangChuaLam(vung, t);
    khoiPhucCuon(khoaTab);
    return;
  }

  const cacTab = kq.tab;
  const tabMo = cacTab.find((x) => x.ma === tabYeuCau) || cacTab[0];

  if (!tabMo) return;

  khoaTab = `#/${t.ma}/${tabMo.ma}`;
  khoaHienTai = khoaTab;
  dangKhoiPhuc = true;
  daDatBoLoc = false;

  vung.dataset.tab = tabMo.ma;

  if (tabYeuCau && tabMo.ma !== tabYeuCau) {
    du = [];
    thayDuong(khoaTab);
  } else if (t.ma !== duong.trang) {
    thayDuong(khoaTab);
  }

  veHangTab(t, cacTab, tabMo);

  if (giuTieuDiemTab) {
    hangTab.querySelector('[aria-selected="true"]')?.focus({ preventScroll: true });
  } else if (giuTieuDiemXo) {
    chonTabVung.querySelector('select[data-chon-tab]')?.focus({ preventScroll: true });
  }

  let moDunTab;

  try {
    moDunTab = await tabMo.nap();
  } catch {
    if (!conDung()) return;

    // Không ghi vị trí của khối lỗi lên vị trí danh sách cũ.
    vung.setAttribute('data-cho-noi-dung', '');

    vung.replaceChildren(baoLoi(
      new Error('Không nạp được mục này.'),
      thuVeLai,
    ));
    return;
  }

  if (!conDung()) return;

  const veTab = moDunTab.ve || moDunTab.default?.ve;

  if (typeof veTab !== 'function') {
    dangKhoiPhuc = false;
    veTrangChuaLam(vung, t);
    return;
  }

  const tinHieuHuy = { huy: false };
  tinHieuTab = tinHieuHuy;

  const dangMo = () => conDung() && !tinHieuHuy.huy;

  const dungKhiConMo = (ham) => (...thamSo) => {
    if (dangMo()) return ham(...thamSo);
  };

  const nguCanh = {
    toi,
    tinhNang,
    du,
    tinHieuHuy,
    di: dungKhiConMo(di),
    datNutPhu: dungKhiConMo(datNutPhu),
    // Tab đăng ký hàm hỏi trước khi rời; trả false là ở lại.
    datChanRoi: dungKhiConMo((ham) => { chanRoiTab = ham; }),
    luuCuon: dungKhiConMo(luuCuon),
    khoiPhucCuon: dungKhiConMo(khoiPhucCuon),
    datKhoaCuon: dungKhiConMo(datKhoaCuon),
    luuLoc: dungKhiConMo(luuLoc),
    docLoc: dungKhiConMo(docLoc),

    // Trang nạp chậm báo lúc bắt đầu và lúc đã vẽ xong.
    // Mọi việc đọc, ghi và khôi phục vị trí vẫn do vỏ trang thực hiện.
    choNoiDung: dungKhiConMo(() => {
      vung.removeAttribute('data-noi-dung-san-sang');
      vung.setAttribute('data-cho-noi-dung', '');
      vung.setAttribute('aria-busy', 'true');

      dungKhoiPhuc?.();

      dangKhoiPhuc = true;
      daTuCuon = false;
      daDatBoLoc = false;
    }),

    loiNoiDung: dungKhiConMo(() => {
      vung.removeAttribute('aria-busy');
      vung.removeAttribute('data-noi-dung-san-sang');
      vung.setAttribute('data-cho-noi-dung', '');

      dungKhoiPhuc?.();

      dangKhoiPhuc = true;
      daTuCuon = false;
    }),

    noiDungSanSang: dungKhiConMo((khoa) => {
      if (khoa && khoa !== khoaHienTai) return;

      vung.removeAttribute('aria-busy');
      vung.removeAttribute('data-cho-noi-dung');
      vung.setAttribute('data-noi-dung-san-sang', '');

      khoiPhucCuon(khoaHienTai);
    }),

    veLai: () => {
      if (!dangMo()) return Promise.resolve();

      return ve(true).catch(() => {
        if (dangMo()) {
          vung.replaceChildren(baoLoi(
            new Error('Không vẽ lại được mục này.'),
            thuVeLai,
          ));
        }
      });
    },
  };

  huyGiuCho = ganGiuCho(vung, phien);
  vung.replaceChildren();

  try {
    const don = await veTab(vung, nguCanh);

    if (!dangMo()) {
      goiDon(don);
      return;
    }

    donTab = typeof don === 'function' ? don : null;

    if (t.ma === 'tro-ly' && tabMo.ma === 'tro-chuyen') {
      dangKhoiPhuc = false;
      daDatBoLoc = true;
    } else if (!dangChoNoiDung(vung) && !dungKhoiPhuc) {
      khoiPhucCuon(khoaHienTai);
    }
  } catch (e) {
    if (!dangMo()) return;

    dungKhoiPhuc?.();

    if (mo404(e)) {
      const con = kq.tab.filter((x) => x !== tabMo);

      trangDaXet.set(t.ma, { ...kq, tab: con });
      dongBoDieuHuong();

      const tiep = con.length ? `#/${t.ma}/${con[0].ma}` : null;
      const trangTiep = trangDau();

      if (tiep || trangTiep) {
        thayDuong(tiep || `#/${trangTiep.ma}`);
        await ve();
      } else {
        vung.replaceChildren(trong('Chưa có mục nào để mở.'));
      }

      return;
    }

    vung.removeAttribute('aria-busy');
    vung.setAttribute('data-cho-noi-dung', '');
    vung.replaceChildren(baoLoi(e, thuVeLai));
  }
}

function veVo() {
  huyLangNghe?.abort();
  huyHangTruot?.();
  huyTheoDoiDieuHuong?.();

  huyLangNghe = new AbortController();

  const signal = huyLangNghe.signal;

  cotTrai = veCot(signal);
  thanhDuoi = veThanhDuoi();
  nutPhuVung = h('div', { class: 'vung-nut-phu' });
  chonTabVung = h('div', { class: 'vung-chon-tab' });
  tieuDeTrang = h('h1', { id: 'tieu-de-trang' });
  hangTab = h('div', { class: 'hang-tab', id: 'hang-tab', role: 'tablist' });
  noiDungTab = h('div', { id: 'noi-dung-tab' });

  const chinh = h('main', { id: 'noi-dung' },
    h('div', { class: 'dau-trang' },
      h('button', {
        class: 'nut nut-icon nut-mo-cot',
        type: 'button',
        'data-bam': 'mo-cot',
        'aria-label': 'Mở cột điều hướng',
        'aria-controls': 'cot',
        'aria-expanded': 'false',
        onclick: (e) => moDongCot(e.currentTarget),
      }, bieuTuong('ba-gach')),
      tieuDeTrang,
      chonTabVung,
      hangTab,
      nutPhuVung),
    noiDungTab);

  GOC.replaceChildren(cotTrai, chinh, thanhDuoi);

  huyHangTruot = ganHangTruot(chinh);
  huyTheoDoiDieuHuong = theoDoiDieuHuong();

  dongBoDieuHuong();

  mocCot.addEventListener('change', () => {
    dongCot(false);

    if (!mocCot.matches) napMoTaDieuHuong(trangDuocXem);

    danhDauTrang(trangHienTai);
    datRongChonTab();
  }, { signal });

  window.addEventListener('resize', datRongChonTab, { passive: true, signal });

  window.addEventListener('hashchange', () => {
    if (dangDangXuat) return;

    dongCot(false);

    const luot = phienVe + 1;

    void ve().catch(() => {
      if (luot !== phienVe || dangDangXuat) return;

      noiDungTab?.replaceChildren(baoLoi(
        new Error('Không mở được trang này.'),
        thuVeLai,
      ));
    });
  }, { signal });

  function khiAnTrang() {
    if (dangDangXuat) {
      donBoNhoPhien();
      return;
    }

    luuCuon();
    luuOLoc();
  }

  window.addEventListener('pagehide', khiAnTrang, { signal });

  document.addEventListener('visibilitychange', () => {
    if (document.visibilityState === 'hidden') khiAnTrang();
  }, { signal });

  window.addEventListener('pageshow', (e) => {
    if (e.persisted && dangDangXuat) {
      donBoNhoPhien();
      K.chuyenDangNhap();
    }
  }, { signal });
}

async function khoiDong() {
  const phien = ++phienKhoiDong;

  document.getElementById('cho-tai')?.remove(); // chữ chờ trong HTML, xem index.html
  GOC.replaceChildren(h('main', { class: 'khoi-dong' }, cho('Đang mở trang…')));

  try {
    const nguoi = await K.napToi();

    if (phien !== phienKhoiDong) return;

    if (!nguoi) {
      K.chuyenDangNhap();
      return;
    }

    toi = nguoi;
    K.toi = nguoi;
    tinhNang = await taiTinhNang();

    if (phien !== phienKhoiDong) return;

    await locDieuHuong();

    if (phien !== phienKhoiDong) return;

    veVo();
    batDauHoiNhac();

    if (!location.hash) thayDuong('#/tong-quan');

    await ve();
  } catch (e) {
    if (phien !== phienKhoiDong) return;

    GOC.replaceChildren(h('main', { class: 'khoi-dong' },
      baoLoi(
        new Error(e?.message || 'Không tải được thông tin người dùng.'),
        () => { void khoiDong(); },
      )));
  }
}

void khoiDong().catch(() => {
  GOC.replaceChildren(baoLoi(
    new Error('Không mở được trang.'),
    () => { void khoiDong(); },
  ));
});
