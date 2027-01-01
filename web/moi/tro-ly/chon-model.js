// Chọn model: nút viên thuốc ở ô soạn, ô «Model» ở các tab tạo nội dung,
// và popup «Mô hình» dùng chung. Gộp các mức suy nghĩ thành một hàng.
import { h, bieuTuong, popup, trong } from '../bo-phan.js';
import { laAiNha, layNguoi } from './chung.js';

const TEN_MUC = { minimal: 'Tối thiểu', low: 'Thấp', medium: 'Vừa', high: 'Cao', xhigh: 'Rất cao' };
export const tenMuc = (m) => TEN_MUC[m] || m || '';
const DUOI = ['low', 'medium', 'high', 'xhigh'];
const NHAN_DUOI = { low: 'Low', medium: 'Medium', high: 'High', xhigh: 'XHigh' };

// ---------- Tên hãng ----------
let demHang = null;
function napTenHang() {
  if (!demHang) {
    demHang = (async () => {
      const bang = new Map();
      try {
        const { j } = await window.Khung.goi('api/modules');
        const ds = Array.isArray(j) ? j : (j && Array.isArray(j.modules) ? j.modules : []);
        for (const m of ds) {
          if (m && m.id != null && m.ten) bang.set(String(m.id), String(m.ten).split('(')[0].trim());
        }
      } catch (e) { /* không có quyền hoặc lỗi: dùng owned_by, không báo lỗi */ }
      return bang;
    })();
  }
  return demHang;
}
function tenHangCua(ownedBy, bang) {
  if (ownedBy === 'combo') return 'Combo';
  if (ownedBy === 'module') return 'Trong nhà';
  return (bang && bang.get(String(ownedBy))) || String(ownedBy || '');
}

// Bỏ dòng thừa: cùng hãng, tên chỉ khác số phiên bản thì giữ bản mới nhất; trùng cả tên thì giữ mã ngắn nhất. AI trong nhà giữ đủ.
// Chỉ lọc danh sách chọn trên web, /v1/models cho phần mềm khác giữ nguyên.
export function boThua(nhom) {
  const phienBan = (g) => ((g.ten.match(/\d+(?:\.\d+)*/) || [''])[0]).split('.').map(Number);
  const moiHon = (a, b) => {
    const x = phienBan(a), y = phienBan(b);
    for (let i = 0; i < Math.max(x.length, y.length); i++) {
      if ((x[i] || 0) !== (y[i] || 0)) return (x[i] || 0) > (y[i] || 0);
    }
    return a.modelDau.id.length < b.modelDau.id.length;
  };
  const giu = new Map();
  for (const g of nhom) {
    if (laAiNha(g.modelDau.id)) { giu.set(g, g); continue; }
    const k = g.ownedBy + '|' + g.ten.toLowerCase().replace(/\d+(?:\.\d+)*/, '').replace(/[\s-]+/g, ' ').trim();
    if (!giu.has(k) || moiHon(g, giu.get(k))) giu.set(k, g);
  }
  const con = new Set(giu.values());
  return nhom.filter((g) => con.has(g));
}

// ---------- Gộp mức suy nghĩ ----------
// Mỗi nhóm: { khoa, ten, hang, ownedBy, loai:'A'|'B'|'don',
//             mucDs:[{muc, id}], modelDau, phuThem }
export function gopModel(ds, bangHang) {
  const nhom = [];
  const theoKhoa = new Map();
  for (const m of ds || []) {
    if (!m || typeof m.id !== 'string') continue;
    const ownedBy = m.owned_by || '';
    const nhanGoc = (m.nhan || '').trim();
    let mucA = null, gocNhan = nhanGoc, gocMa = m.id;
    for (const d of DUOI) {
      const duoiNhan = '(' + NHAN_DUOI[d] + ')';
      if (nhanGoc.endsWith(duoiNhan) && m.id.endsWith('-' + d)) {
        mucA = d;
        gocNhan = nhanGoc.slice(0, -duoiNhan.length).trim();
        gocMa = m.id.slice(0, -(d.length + 1));
        break;
      }
    }
    if (mucA) {
      const khoa = 'A|' + ownedBy + '|' + gocMa + '|' + gocNhan;
      let g = theoKhoa.get(khoa);
      if (!g) {
        g = { khoa, ten: gocNhan || gocMa.split('/').pop(), ownedBy, loai: 'A', mucDs: [], modelDau: m };
        theoKhoa.set(khoa, g); nhom.push(g);
      }
      if (!g.mucDs.some((x) => x.muc === mucA)) g.mucDs.push({ muc: mucA, id: m.id });
      continue;
    }
    const mucB = Array.isArray(m.muc) ? [...new Set(m.muc.filter((x) => typeof x === 'string' && x))] : [];
    nhom.push({
      khoa: 'M|' + m.id,
      ten: nhanGoc || m.id.split('/').pop(),
      ownedBy,
      loai: mucB.length >= 2 ? 'B' : 'don',
      mucDs: mucB.length >= 2 ? mucB.map((x) => ({ muc: x, id: m.id })) : [{ muc: null, id: m.id }],
      modelDau: m,
    });
  }
  for (const g of nhom) {
    g.hang = tenHangCua(g.ownedBy, bangHang);
    // Kiểu A chỉ còn một mức: giữ nguyên tên gốc, không hiện mức.
    if (g.loai === 'A' && g.mucDs.length < 2) {
      g.loai = 'don';
      g.ten = (g.modelDau.nhan || '').trim() || g.modelDau.id.split('/').pop();
      g.mucDs = [{ muc: null, id: g.modelDau.id }];
    }
    if (g.loai === 'A') {
      g.maDau = g.mucDs[0].id;
      g.mucDs.sort((a, b) => DUOI.indexOf(a.muc) - DUOI.indexOf(b.muc));
    }
  }
  // Cùng hãng mà trùng tên hiển thị: thêm phần mã sau «/» ở dòng nhỏ.
  const dem = new Map();
  for (const g of nhom) {
    const k = g.ownedBy + '|' + g.ten;
    dem.set(k, (dem.get(k) || 0) + 1);
  }
  for (const g of nhom) {
    g.phuThem = dem.get(g.ownedBy + '|' + g.ten) > 1
      ? g.mucDs[0].id.split('/').pop() : '';
  }
  return nhom;
}

const coMuc = (g) => !!g && (g.loai === 'A' || g.loai === 'B') && g.mucDs.length > 1;

// ---------- Nhớ lựa chọn ----------
function docNho(khoa) {
  try {
    const j = JSON.parse(localStorage.getItem(khoa) || 'null');
    if (j && typeof j === 'object') {
      return {
        model: typeof j.model === 'string' ? j.model : '',
        muc: typeof j.muc === 'string' ? j.muc : '',
        ganDay: Array.isArray(j.ganDay) ? j.ganDay.filter((x) => typeof x === 'string').slice(0, 4) : [],
      };
    }
  } catch (e) { /* localStorage hỏng: vẫn dùng được */ }
  return { model: '', muc: '', ganDay: [] };
}
function ghiNho(khoa, du) {
  try { localStorage.setItem(khoa, JSON.stringify(du)); } catch (e) { /* bỏ qua */ }
}

// ---------- Thành phần chọn model ----------
// dangVien: nút viên thuốc trong ô soạn. Không thì ô «Model» kiểu o-xo.
// doi({model, muc}) gọi mỗi khi người dùng đổi.
export function taoChonModel({ khoa, coMuc: choMuc = false, dangVien = false, doi } = {}) {
  const khoaNho = () => 'web2api_model_' + (layNguoi() || '') + '_' + khoa;
  let ds = [];            // model gốc
  let nhomDs = [];        // đã gộp
  let bangHang = null;
  let daNap = false;
  let model = '';         // mã gửi đi
  let muc = '';           // mức kiểu B, rỗng là mặc định
  let ganDay = [];
  let popupMo = null;

  const chuTen = h('span', { class: 'cm-ten' }, 'Đang tải');
  const chuMuc = h('span', { class: 'cm-muc' });
  const nut = h('button', {
    type: 'button', 'data-bam': 'chon-model', class: dangVien ? 'cm-vien' : 'cm-o',
    'aria-label': 'Chọn model', disabled: true,
    onclick: () => moPopup(),
  }, chuTen, chuMuc, dangVien ? null : h('span', { class: 'cm-xuong', 'aria-hidden': 'true' }, bieuTuong('phai', 16)));
  const el = dangVien ? nut
    : h('label', { class: 'o-xo cm-boc' }, h('span', { class: 'nhan-xo' }, 'Model'), nut);

  const nhomCua = (id) => nhomDs.find((g) => g.mucDs.some((x) => x.id === id)) || null;
  const nhomHienTai = () => nhomCua(model);
  function mucHienTai() {
    const g = nhomHienTai();
    if (!g || !choMuc || !coMuc(g)) return '';
    if (g.loai === 'A') return (g.mucDs.find((x) => x.id === model) || {}).muc || '';
    return muc && g.mucDs.some((x) => x.muc === muc) ? muc : '';
  }
  function mucGui() {
    const g = nhomHienTai();
    return g && g.loai === 'B' ? mucHienTai() : '';
  }

  function veNut() {
    const g = nhomHienTai();
    nut.disabled = !daNap || !nhomDs.length;
    nut.classList.toggle('cm-mo', !daNap);
    if (!daNap) { chuTen.textContent = 'Đang tải'; chuMuc.textContent = ''; return; }
    if (!g) { chuTen.textContent = 'Chưa có model'; chuMuc.textContent = ''; return; }
    if (dangVien) {
      chuTen.textContent = g.ten;
      const m = mucHienTai();
      chuMuc.textContent = m ? ' ' + tenMuc(m) : '';
    } else {
      chuTen.textContent = g.hang + ' · ' + g.ten;
      chuMuc.textContent = '';
    }
    nut.setAttribute('aria-label', 'Chọn model, đang chọn ' + chuTen.textContent + chuMuc.textContent);
  }

  function luu() { ghiNho(khoaNho(), { model, muc, ganDay: ganDay.slice(0, 4) }); }
  function baoDoi() { veNut(); if (doi) doi({ model, muc: mucGui() }); }

  // Chọn một nhóm: kiểu A lấy mức Vừa, không có thì mức đầu tiên.
  function maMacDinh(g) {
    if (g.loai === 'A' && coMuc(g)) {
      return (g.mucDs.find((x) => x.muc === 'medium') || { id: g.maDau || g.mucDs[0].id }).id;
    }
    return g.mucDs[0].id;
  }
  function chonNhom(g) {
    if (!g) return;
    const cu = nhomHienTai();
    if (g.loai === 'A' && coMuc(g)) {
      model = maMacDinh(g);
      muc = '';
    } else {
      model = g.mucDs[0].id;
      if (!cu || cu.khoa !== g.khoa) muc = '';
    }
    ganDay = [g.khoa, ...ganDay.filter((k) => k !== g.khoa)].slice(0, 4);
    luu(); baoDoi();
  }
  function chonMuc(g, m) {
    if (g.loai === 'A') {
      const x = g.mucDs.find((y) => y.muc === m);
      if (x) model = x.id;
      muc = '';
    } else {
      model = g.mucDs[0].id;
      muc = m || '';
    }
    ganDay = [g.khoa, ...ganDay.filter((k) => k !== g.khoa)].slice(0, 4);
    luu(); baoDoi();
  }

  async function nap(dsMoi) {
    ds = Array.isArray(dsMoi) ? dsMoi : [];
    bangHang = await napTenHang();
    nhomDs = boThua(gopModel(ds, bangHang));
    const nho = docNho(khoaNho());
    ganDay = nho.ganDay;
    if (nho.model && nhomCua(nho.model)) {
      model = nho.model;
      muc = nho.muc || '';
    } else if (ds.length) {
      // Mã đã nhớ không còn: về mặc định như cũ, model đầu danh sách.
      model = ds[0].id;
      muc = '';
    } else { model = ''; muc = ''; }
    daNap = true;
    veNut();
    return { model, muc: mucGui() };
  }

  // ---------- Popup ----------
  function hangModel(g, p, kieuHang = dangVien ? '' : 'hang-tren') {
    const dangChon = nhomHienTai() && nhomHienTai().khoa === g.khoa;
    let tren, duoi;
    if (kieuHang === 'hang-tren') {
      tren = g.hang;
      duoi = g.ten + (g.phuThem ? ' · ' + g.phuThem : '');
    } else {
      tren = g.ten;
      duoi = g.hang + (g.phuThem ? ' · ' + g.phuThem : '');
    }
    return h('button', {
      type: 'button', class: 'cm-hang' + (dangChon ? ' cm-dang-chon' : ''),
      'data-model': dangChon ? model : maMacDinh(g), 'aria-pressed': dangChon ? 'true' : 'false',
      onclick: () => { chonNhom(g); p.dong(); },
    },
    h('span', { class: 'cm-hang-chu' },
      h('span', { class: 'cm-hang-ten' + (kieuHang === 'hang-tren' ? ' cm-dam' : '') }, tren),
      h('span', { class: 'cm-hang-phu' }, duoi)),
    dangChon ? h('span', { class: 'cm-tich', 'aria-hidden': 'true' }, '✓') : null);
  }
  const khoi = (...hang) => h('div', { class: 'cm-khoi' }, hang.filter(Boolean));

  function dsNgan() {
    const ra = [];
    const them = (g) => { if (g && ra.length < 5 && !ra.some((x) => x.khoa === g.khoa)) ra.push(g); };
    them(nhomHienTai());
    for (const g of nhomDs) if (laAiNha(g.modelDau.id)) them(g);
    for (const k of ganDay) them(nhomDs.find((g) => g.khoa === k));
    const hangDaCo = new Set();
    for (const g of nhomDs) {
      if (hangDaCo.has(g.ownedBy)) continue;
      hangDaCo.add(g.ownedBy);
      them(g);
    }
    return ra;
  }

  function thanMuc(p) {
    const g = nhomHienTai();
    const hang = [];
    if (g.loai === 'B') {
      const dang = !mucHienTai();
      hang.push(h('button', {
        type: 'button', class: 'cm-hang' + (dang ? ' cm-dang-chon' : ''),
        'data-muc': '', 'aria-pressed': dang ? 'true' : 'false',
        onclick: () => { chonMuc(g, ''); p.dong(); },
      }, h('span', { class: 'cm-hang-chu' }, h('span', { class: 'cm-hang-ten' }, 'Mặc định')),
      dang ? h('span', { class: 'cm-tich', 'aria-hidden': 'true' }, '✓') : null));
    }
    for (const x of g.mucDs) {
      const dang = mucHienTai() === x.muc;
      hang.push(h('button', {
        type: 'button', class: 'cm-hang' + (dang ? ' cm-dang-chon' : ''),
        'data-muc': x.muc, 'aria-pressed': dang ? 'true' : 'false',
        onclick: () => { chonMuc(g, x.muc); p.dong(); },
      }, h('span', { class: 'cm-hang-chu' }, h('span', { class: 'cm-hang-ten' }, tenMuc(x.muc))),
      dang ? h('span', { class: 'cm-tich', 'aria-hidden': 'true' }, '✓') : null));
    }
    return h('div', { class: 'cm-than' }, khoi(...hang));
  }

  function thanHang(p) {
    const oTim = h('input', {
      type: 'search', class: 'o-nhap cm-tim', placeholder: 'Tìm model…', 'aria-label': 'Tìm model',
    });
    const vung = h('div', {});
    const theoHang = new Map();
    for (const g of nhomDs) {
      if (!theoHang.has(g.ownedBy)) theoHang.set(g.ownedBy, []);
      theoHang.get(g.ownedBy).push(g);
    }
    function ve() {
      const q = window.Khung.boDau(oTim.value.trim());
      if (q) {
        const khop = nhomDs.filter((g) =>
          window.Khung.boDau(g.ten + ' ' + g.hang + ' ' + g.mucDs.map((x) => x.id).join(' ')).includes(q));
        vung.replaceChildren(khop.length
          ? khoi(...khop.map((g) => hangModel(g, p)))
          : trong('Không thấy model nào khớp.'));
        return;
      }
      vung.replaceChildren(khoi(...[...theoHang.entries()].map(([ownedBy, dsHang]) =>
        h('button', {
          type: 'button', class: 'cm-hang', 'data-hang': ownedBy,
          onclick: () => p.vao({
            ten: tenHangCua(ownedBy, bangHang),
            than: h('div', { class: 'cm-than' },
              khoi(...dsHang.map((g) => hangModel(g, p)))),
          }),
        },
        h('span', { class: 'cm-hang-chu' },
          h('span', { class: 'cm-hang-ten' }, tenHangCua(ownedBy, bangHang)),
          h('span', { class: 'cm-hang-phu' }, dsHang.length + ' model')),
        h('span', { class: 'cm-mui', 'aria-hidden': 'true' }, bieuTuong('phai', 18))))));
    }
    oTim.addEventListener('input', ve);
    ve();
    return h('div', { class: 'cm-than' }, oTim, vung);
  }

  function don() {
    if (!popupMo) return;
    const p = popupMo;
    popupMo = null;
    try { p.dong(); } catch (e) { /* đã đóng */ }
  }

  function moPopup() {
    if (!daNap || !nhomDs.length) return;
    don();
    let p;
    const than = h('div', { class: 'cm-than' });
    p = popup({ ten: 'Mô hình', rong: 480, than, khiDong: () => { if (popupMo === p) popupMo = null; } });
    popupMo = p;
    const g = nhomHienTai();
    const itModel = !dangVien && nhomDs.length < 9;
    if (itModel) {
      // Ít model: liệt kê hết, xếp theo hãng, tên hãng đậm ở trên.
      const xep = [...nhomDs].sort((a, b) =>
        a.hang.localeCompare(b.hang, 'vi') || a.ten.localeCompare(b.ten, 'vi'));
      than.append(khoi(...xep.map((x) => hangModel(x, p, 'hang-tren'))));
    } else {
      than.append(khoi(...dsNgan().map((x) => hangModel(x, p))));
    }
    if (choMuc && coMuc(g)) {
      const m = mucHienTai();
      than.append(khoi(h('button', {
        type: 'button', class: 'cm-hang', 'data-bam': 'muc-suy-nghi',
        onclick: () => p.vao({ ten: 'Mức suy nghĩ', than: thanMuc(p) }),
      },
      h('span', { class: 'cm-hang-chu' }, h('span', { class: 'cm-hang-ten' }, 'Mức suy nghĩ')),
      h('span', { class: 'cm-hang-gia' }, m ? tenMuc(m) : 'Mặc định'),
      h('span', { class: 'cm-mui', 'aria-hidden': 'true' }, bieuTuong('phai', 18)))));
    }
    if (!itModel) {
      than.append(khoi(h('button', {
        type: 'button', class: 'cm-hang', 'data-bam': 'model-khac',
        onclick: () => p.vao({ ten: 'Mô hình khác', than: thanHang(p) }),
      },
      h('span', { class: 'cm-hang-chu' }, h('span', { class: 'cm-hang-ten' }, 'Mô hình khác')),
      h('span', { class: 'cm-mui', 'aria-hidden': 'true' }, bieuTuong('phai', 18)))));
    }
  }

  veNut();
  return {
    el,
    nap,
    lay: () => ({ model, muc: mucGui() }),
    dat: (id, m) => {
      if (id && nhomCua(id)) { model = id; muc = m || ''; veNut(); }
    },
    don,
  };
}
