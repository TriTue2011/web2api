// Dùng chung cho trang Đời sống: đọc danh sách công cụ một lần, gọi hành
// động theo khả năng đã khai, tiền, ngày giờ Việt Nam và vài thành phần nhỏ.
import { h, bieuTuong, popup, toast } from '../bo-phan.js';
import { lenh } from '../thiet-bi.js';

const K = window.Khung;
const chuSach = (v) => (v === null || v === undefined ? '' : String(v));

let demNap = null;

// Danh sách thiết bị/công cụ chỉ đọc một lần cho cả trang, các tab dùng chung.
export function napDoiSong() {
  if (!demNap) {
    demNap = (async () => {
      const { j } = await K.goi('api/thiet-bi');
      if (j && j.ok === false) {
        throw new Error(j.loi || j.message || 'Chưa đọc được danh sách công cụ.');
      }
      const tatCa = Array.isArray(j?.thuc_the) ? j.thuc_the : [];
      return { tatCa, congCu: tatCa.filter((t) => t && t.loai === 'cong_cu') };
    })().catch((e) => { demNap = null; throw e; });
  }
  return demNap;
}

const tenHanh = (t) => (typeof t === 'string' ? t : t?.hanh_dong);
export const coHanh = (tb, ten) => (tb?.tinh_nang || []).some((t) => tenHanh(t) === ten);
export const tim = (ds, ten) => (ds || []).find((t) => coHanh(t, ten)) || null;
export const timDu = (ds, cacTen) => (ds || [])
  .find((t) => cacTen.every((ten) => coHanh(t, ten))) || null;

// Khai báo của một tham số trong công cụ.
function khaiThamSo(tb, hanhDong, tenTham) {
  const tn = (tb?.tinh_nang || []).find((t) => tenHanh(t) === hanhDong);
  if (!tn || typeof tn !== 'object') return {};
  const goc = tn.tham_so || tn.thamSo || tn.schema || tn.inputSchema || tn.input_schema || {};
  return goc[tenTham] || goc.properties?.[tenTham] || goc.thuoc_tinh?.[tenTham] || {};
}
// Số lớn nhất công cụ khai cho một tham số; không khai thì vô hạn.
export function thamSoTran(tb, hanhDong, tenTham) {
  const so = khaiThamSo(tb, hanhDong, tenTham).maximum;
  return Number.isFinite(so) ? so : Infinity;
}
// Danh sách giá trị cho phép của một tham số, nếu công cụ có khai.
export function thamSoEnum(tb, hanhDong, tenTham) {
  const truong = khaiThamSo(tb, hanhDong, tenTham);
  const ds = truong.enum || truong.gia_tri || truong.luachon || truong.lua_chon || [];
  return Array.isArray(ds) ? ds : [];
}

const loiDaHuy = () => {
  const e = new Error('Đã huỷ.');
  e.code = 'da-huy';
  return e;
};

// Gọi một hành động của công cụ. Rời tab rồi thì không gửi thêm lệnh nào.
// Máy chủ bọc kết quả trong `ket_qua`, có khi hai lớp: trải các trường
// của ket_qua lên cấp ngoài nhưng giữ nguyên `ket_qua` gốc, để nơi đọc
// thẳng và nơi đọc qua ket_qua đều chạy. Chuẩn hoá luôn khoản chi và
// cảnh báo để không lòi null/undefined ra màn. Cảnh báo chỉ lấy của
// máy chủ, không tự suy thêm kẻo trùng với chữ đỏ trên thẻ hũ.
export async function goi(tb, hanhDong, thamSo, conSong) {
  if (!tb) throw new Error('Chưa có trên bản này');
  if (conSong && !conSong()) throw loiDaHuy();
  const j = await lenh(tb.id, hanhDong, thamSo);
  if (conSong && !conSong()) throw loiDaHuy();
  if (!j || typeof j !== 'object' || Array.isArray(j)) return j;
  let ra = { ...j };
  let lop = j;
  for (let i = 0; i < 4; i += 1) {
    const kq = lop.ket_qua;
    if (!kq || typeof kq !== 'object' || Array.isArray(kq)) break;
    if (!Object.keys(kq).length) break;
    ra = { ...ra, ...kq, ket_qua: kq };
    lop = kq;
  }
  if (Array.isArray(ra.giao_dich)) {
    ra.giao_dich = ra.giao_dich
      .filter((g) => g && typeof g === 'object'
        && (g.id ?? g.ma) !== null && (g.id ?? g.ma) !== undefined)
      .map((g) => ({
        ...g,
        id: String(g.id ?? g.ma),
        so_tien: Number(g.so_tien) || 0,
        ghi_chu: chuSach(g.ghi_chu ?? g.mo_ta),
        mo_ta: chuSach(g.mo_ta ?? g.ghi_chu),
        hu: chuSach(g.hu),
        thoi_gian: chuSach(g.thoi_gian),
      }));
  }
  for (const truong of ['thu_nhap_them', 'chi_phi_dac_biet']) {
    if (Array.isArray(ra[truong])) {
      ra[truong] = ra[truong]
        .filter((g) => g && typeof g === 'object'
          && (g.id ?? g.ma) !== null && (g.id ?? g.ma) !== undefined)
        .map((g) => ({
          ...g,
          id: String(g.id ?? g.ma),
          so_tien: Number(g.so_tien) || 0,
          mo_ta: chuSach(g.mo_ta ?? g.ghi_chu),
          ghi_chu: chuSach(g.ghi_chu ?? g.mo_ta),
          thoi_gian: chuSach(g.thoi_gian),
        }));
    }
  }
  if (Array.isArray(ra.hu)) {
    ra.hu = ra.hu.filter((x) => x && typeof x === 'object').map((x) => ({
      ...x,
      id: chuSach(x.id ?? x.ma),
      ten: chuSach(x.ten),
      bu_tu: Array.isArray(x.bu_tu)
        ? x.bu_tu.filter(Boolean).map((b) => ({
          ...b, ten: chuSach(b.ten), so_tien: Number(b.so_tien) || 0,
        })) : [],
    }));
    const cb = ra.canh_bao;
    ra.canh_bao = (Array.isArray(cb) ? cb : cb ? [cb] : [])
      .map(chuSach).filter(Boolean);
  }
  return ra;
}

export const baoLoiNho = (e) => {
  if (e && e.code === 'da-huy') return;
  toast((e && e.message) || 'Không làm được, anh thử lại nhé.');
};

// ── Tiền: luôn là số nguyên đồng ──

const gonMotLe = (x) => {
  const s = (Math.round(x * 10) / 10).toFixed(1).replace('.', ',');
  return s.endsWith(',0') ? s.slice(0, -2) : s;
};

export function tien(n) {
  const v = Math.round(Number(n) || 0);
  const dau = v < 0 ? '-' : '';
  const a = Math.abs(v);
  // Chọn đơn vị theo số đã làm tròn: 999.960 đ là «1 triệu»,
  // không phải «1000 nghìn».
  if (a >= 1000000 || Math.round((a / 1000) * 10) / 10 >= 1000) {
    return `${dau}${gonMotLe(a / 1000000)} triệu`;
  }
  if (a >= 1000) return `${dau}${gonMotLe(a / 1000)} nghìn`;
  return `${dau}${a} đ`;
}

export function tienDu(n) {
  const v = Math.round(Number(n) || 0);
  return `${v.toLocaleString('vi-VN')} đ`;
}

// Hiểu «50k», «1,2tr», «1tr2», «300 nghìn», «50.000», «1,2 triệu»,
// «1.500k» (dấu chấm ngăn hàng nghìn, không phải dấu thập phân).
export function docTien(chu) {
  let s = String(chu ?? '').trim().toLowerCase().replace(/\s+/g, ' ');
  if (!s) return null;
  s = s.replace(/đồng|vnd|đ$/g, '').trim();
  const hau = (phan) => (phan ? Number(phan) / (10 ** phan.length) : 0);
  // Phần số trước đơn vị: nhóm hàng nghìn «1.500» là số nguyên 1500,
  // còn «1,5» hay «1.5» mới là số lẻ. Nhóm hàng nghìn phải đúng
  // ba chữ số sau mỗi dấu chấm, nên «1.500» không lẫn với «1.5».
  const docPhanSo = (phan) => {
    if (/^\d{1,3}(\.\d{3})+$/.test(phan)) {
      return { giaTri: Number(phan.replace(/\./g, '')), coLe: false };
    }
    if (/^\d+(?:[.,]\d+)?$/.test(phan)) {
      return {
        giaTri: Number(phan.replace(',', '.')),
        coLe: phan.includes(',') || phan.includes('.'),
      };
    }
    return null;
  };
  let m = s.match(/^([\d.,]+)\s*(tr|triệu|trieu)(\d*)$/);
  if (m) {
    const phan = docPhanSo(m[1]);
    if (!phan || (m[3] && phan.coLe)) return null;
    const v = Math.round((phan.giaTri + (phan.coLe ? 0 : hau(m[3]))) * 1000000);
    return v > 0 ? v : null;
  }
  m = s.match(/^([\d.,]+)\s*(k|nghìn|nghin|ngàn|ngan)(\d*)$/);
  if (m) {
    const phan = docPhanSo(m[1]);
    if (!phan || (m[3] && phan.coLe)) return null;
    const v = Math.round((phan.giaTri + (phan.coLe ? 0 : hau(m[3]))) * 1000);
    return v > 0 ? v : null;
  }
  if (/^\d{1,3}([. ]\d{3})+$/.test(s)) {
    const v = Number(s.replace(/[. ]/g, ''));
    return v > 0 ? v : null;
  }
  if (/^\d+$/.test(s)) {
    const v = Number(s);
    return v > 0 ? v : null;
  }
  return null;
}

// Ô nhập tiền kèm dòng báo lỗi ngay dưới ô. Số tiền không ghi đi đâu khác.
export function taoOTien({ nhan, goiY, giaTri, dataOTien } = {}) {
  const loi = h('p', { class: 'chu-loi ds-loi-o', role: 'alert' });
  const input = h('input', {
    type: 'text', inputmode: 'decimal', autocomplete: 'off',
    placeholder: goiY || 'Số tiền, ví dụ 50k',
    'aria-label': nhan || 'Số tiền',
    ...(dataOTien ? { 'data-o-tien': '' } : {}),
    value: giaTri ? String(giaTri) : '',
  });
  const kiem = () => {
    if (!input.value.trim()) { loi.textContent = ''; return true; }
    const ok = docTien(input.value) !== null;
    loi.textContent = ok ? ''
      : 'Em chưa hiểu số tiền này. Anh ghi như 50k, 1,2tr hay 50.000 nhé.';
    return ok;
  };
  input.addEventListener('input', kiem);
  input.addEventListener('blur', kiem);
  const boc = h('span', { class: 'ds-o-tien-boc' }, input, loi);
  boc.input = input;
  boc.loi = loi;
  boc.lay = () => {
    const v = docTien(input.value);
    if (v === null) {
      loi.textContent = input.value.trim()
        ? 'Em chưa hiểu số tiền này. Anh ghi như 50k, 1,2tr hay 50.000 nhé.'
        : 'Anh nhập số tiền đã nhé.';
      input.focus();
    }
    return v;
  };
  boc.xoa = () => { input.value = ''; loi.textContent = ''; };
  boc.dat = (v) => { input.value = v ? String(v) : ''; loi.textContent = ''; };
  return boc;
}

// ── Ngày giờ theo múi giờ Việt Nam ──

const hai = (n) => String(n).padStart(2, '0');
export const maTu = (nam, thang, ngay) => `${nam}-${hai(thang)}-${hai(ngay)}`;

export function homNay() {
  const phan = new Intl.DateTimeFormat('en-CA', {
    timeZone: 'Asia/Ho_Chi_Minh', year: 'numeric', month: '2-digit', day: '2-digit',
  }).formatToParts(new Date());
  const lay = (k) => phan.find((p) => p.type === k)?.value;
  return `${lay('year')}-${lay('month')}-${lay('day')}`;
}

const mocMa = (ma) => {
  const [y, m, d] = String(ma || '').split('-').map(Number);
  return Date.UTC(y || 1970, (m || 1) - 1, d || 1, 12);
};
const maTuMoc = (moc) => {
  const d = new Date(moc);
  return maTu(d.getUTCFullYear(), d.getUTCMonth() + 1, d.getUTCDate());
};

export const congNgay = (ma, so) => maTuMoc(mocMa(ma) + so * 86400000);
export const soNgayGiua = (tu, den) => Math.round((mocMa(den) - mocMa(tu)) / 86400000);

export function dauTuan(ma) {
  const thu = new Date(mocMa(ma)).getUTCDay();
  return congNgay(ma, -((thu + 6) % 7));
}

export const thangCua = (ma) => String(ma || '').slice(0, 7);
export function themThang(thang, so) {
  const [y, m] = String(thang).split('-').map(Number);
  const tong = y * 12 + (m - 1) + so;
  return `${Math.floor(tong / 12)}-${hai((tong % 12) + 1)}`;
}
export function ngayTrongThang(thang) {
  const [y, m] = String(thang).split('-').map(Number);
  return new Date(Date.UTC(y, m, 0)).getUTCDate();
}

const THU_DAY = ['Chủ nhật', 'Thứ Hai', 'Thứ Ba', 'Thứ Tư', 'Thứ Năm', 'Thứ Sáu', 'Thứ Bảy'];
const THU_NGAN = ['CN', 'T2', 'T3', 'T4', 'T5', 'T6', 'T7'];
export const thuCua = (ma) => new Date(mocMa(ma)).getUTCDay();
export const thuChu = (ma) => THU_DAY[thuCua(ma)];
export const thuNgan = (ma) => THU_NGAN[thuCua(ma)];

export function ngayChu(ma) {
  const [y, m, d] = String(ma || '').split('-').map(Number);
  if (!y) return '';
  return `${thuChu(ma)}, ${d}/${m}/${y}`;
}
export const ngayNgan = (ma) => {
  const [, m, d] = String(ma || '').split('-').map(Number);
  return d ? `${d}/${m}` : '';
};
export const thangChu = (thang) => {
  const [y, m] = String(thang || '').split('-').map(Number);
  return y ? `Tháng ${m}, ${y}` : '';
};

export function maCuaLuc(luc) {
  const s = String(luc || '');
  if (/^\d{4}-\d{2}-\d{2}$/.test(s)) return s;
  const d = new Date(s);
  if (Number.isNaN(d.getTime())) return s.slice(0, 10);
  const phan = new Intl.DateTimeFormat('en-CA', {
    timeZone: 'Asia/Ho_Chi_Minh', year: 'numeric', month: '2-digit', day: '2-digit',
  }).formatToParts(d);
  const lay = (k) => phan.find((p) => p.type === k)?.value;
  return `${lay('year')}-${lay('month')}-${lay('day')}`;
}
export function gioChu(luc) {
  const s = String(luc || '');
  const d = new Date(s);
  if (!s.includes('T') || Number.isNaN(d.getTime())) return '';
  return new Intl.DateTimeFormat('vi-VN', {
    timeZone: 'Asia/Ho_Chi_Minh', hour: '2-digit', minute: '2-digit', hour12: false,
  }).format(d);
}
export function lucChu(luc) {
  return [ngayNgan(maCuaLuc(luc)), gioChu(luc)].filter(Boolean).join(' ');
}
export function lucDayDu(luc) {
  return [ngayChu(maCuaLuc(luc)), gioChu(luc)].filter(Boolean).join(', ');
}

// ── Thành phần nhỏ dùng chung ──

const MAU = ['var(--nhan)', 'var(--luc)', 'var(--cam)', 'var(--chon)', 'var(--nhan-chu)'];
export function mauTheoMa(ma) {
  let tong = 0;
  for (const c of String(ma ?? '')) tong = (tong * 31 + c.charCodeAt(0)) >>> 0;
  return MAU[tong % MAU.length];
}

export function thanh(phanTram, vuot) {
  const p = Math.max(0, Math.min(100, Number(phanTram) || 0));
  return h('span', { class: `ds-thanh${vuot ? ' ds-thanh-vuot' : ''}`, 'aria-hidden': 'true' },
    h('span', { class: 'ds-thanh-day', style: `width:${p}%` }));
}

export function menuBaCham(ten, muc, theoPopup) {
  const than = h('div', { class: 'ds-menu' },
    muc.filter(Boolean).map((m) => h('button', {
      class: m.nguyHiem ? 'nut nut-nguy' : 'nut', type: 'button',
      onclick: () => { p.dong(); m.lam(); },
    }, m.chu)));
  const p = popup({ ten, than });
  if (theoPopup) theoPopup(p);
  return p;
}

export function nutBaCham(nhan, khiBam) {
  return h('button', {
    class: 'nut nut-icon ds-nut-ba-cham', type: 'button',
    'aria-label': nhan || 'Thêm lựa chọn', onclick: khiBam,
  }, bieuTuong('ba-cham'));
}

export const soChu = (n) => (Number(n) || 0).toLocaleString('vi-VN');
export const phanTramChu = (n) => `${Math.round(Number(n) || 0)}%`;
