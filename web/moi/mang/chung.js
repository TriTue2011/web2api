// Đọc danh mục, nhận diện nguồn và gửi lệnh cho trang Mạng.
import { h, cho, trong, baoLoi, mo404, hoi, toast, popup } from '../bo-phan.js';
export const NHOM_MAY = ['Chủ nhà', 'Người nhà', 'Khách', 'IoT', 'Camera', 'Dùng nhờ'];
export const NHOM_ROUTER = { nhom_chu: 'Chủ nhà', nhom_nha: 'Người nhà', nhom_khach: 'Khách', nhom_iot: 'IoT', nhom_camera: 'Camera', nhom_nho: 'Dùng nhờ' };
const MA_CHAN = new Set(['bao_ve', 'tong_truy_van', 'so_bi_chan', 'ti_le_chan', 'thoi_gian_xu_ly_trung_binh', 'so_bo_loc_dang_bat']);
const MA_ROUTER = new Set(['router_cpu_phan_tram', 'router_ram_phan_tram', 'router_thoi_gian_chay_giay', 'router_nhiet_do_c', 'internet', 'de_rot_mang', 'cho_duyet', 'vpn_song_song', 'vpn_tu_ve', 'ep_dns', 'don_may_vang', 'don_may_cho', ...Object.keys(NHOM_ROUTER)]);
const CAC_LOAI_NGUON = [
  { ma: 'router', ten: ['mikrotik', 'router'], tab: ['may', 'duong'] },
  { ma: 'wifi', ten: ['zte_e2633', 'wifi', 'zte'], tab: ['may'] },
  { ma: 'chan', ten: ['adguard', 'adguard_home', 'dns'], tab: ['chan'] },
];
const dinhDangSo = new Intl.NumberFormat('vi-VN', { maximumFractionDigits: 6 });
let lanDau = null;
let cacTab = new Set();
let loiBanDau = null;
let dangNhanDien = null;
let daNhanDien = false;
const duongDaBiet = new Set();
const tabTheoNguon = new Map();
const khiDoiDanhMuc = new Set();
export function duoi(tb) { const id = String(tb?.id || ''); return id.slice(id.lastIndexOf('.') + 1); }
export function hopLe(tb) { const tt = tb?.trang_thai; return !!tt && tt.hop_le === true && !tt.mat_ket_noi; }
export function giaTri(tb) { return hopLe(tb) ? tb.trang_thai.gia_tri ?? null : null; }
export function so(v) { return typeof v === 'number' && Number.isFinite(v) ? dinhDangSo.format(v) : '—'; }
export function tocDo(v) { return typeof v === 'number' && Number.isFinite(v) ? `${so(v)} Mbit/s` : '—'; }
export function thoiLuong(giay) {
  if (!Number.isFinite(giay) || giay < 0) return '—';
  let con = Math.floor(giay);
  if (!con) return '0 giây';
  const ds = [];
  for (const [buoc, ten] of [[86400, 'ngày'], [3600, 'giờ'], [60, 'phút'], [1, 'giây']]) {
    const n = Math.floor(con / buoc);
    if (n > 0) { ds.push(`${so(n)} ${ten}`); con %= buoc; }
    if (ds.length >= 2) break;
  }
  return ds.join(' ');
}
export function ngayGio(luc) {
  if (!luc) return '';
  const d = new Date(luc);
  if (!Number.isFinite(d.getTime())) return '';
  return d.toLocaleString('vi-VN', { day: '2-digit', month: '2-digit', year: 'numeric', hour: '2-digit', minute: '2-digit', hourCycle: 'h23' });
}
export function chuTim(v) { return window.Khung.boDau(String(v ?? '')).toLocaleLowerCase('vi-VN').trim(); }
export function khoaMac(mac) { return String(mac || '').trim().toLowerCase().replace(/[:.\s-]/g, ''); }
export function tinhNang(tb, ma) {
  for (const tn of tb?.tinh_nang || []) {
    if (typeof tn === 'string') { if (tn === ma) return { hanh_dong: ma }; }
    else if (tn && (tn.hanh_dong || tn.ten || tn.name) === ma) return tn;
  }
  return null;
}
export function co(tb, ma) { return !!tinhNang(tb, ma); }
export function laCong(tb) { return tb?.loai === 'cong_mang' && /^cong_.+_(?:trang_thai|nhan_mbit|gui_mbit)$/.test(duoi(tb)); }
export function laPeer(tb) { return tb?.loai === 'cam_bien' && /^wg_.+_(?:ket_noi|bat_tay_giay)$/.test(duoi(tb)); }
export function laVpn(tb) { const ma = duoi(tb); return tb?.loai === 'cam_bien' && /^vpn_.+/.test(ma) && ma !== 'vpn_song_song' && ma !== 'vpn_tu_ve'; }
export function laTocDoMay(tb) { return tb?.loai === 'cam_bien' && /^kc_.+_(?:nhan_mbit|gui_mbit)$/.test(duoi(tb)); }
export function laDuong(tb) {
  if (laCong(tb) || laPeer(tb)) return true;
  if (tb?.loai !== 'cam_bien') return false;
  const ma = duoi(tb); const nhom = tb.nhom;
  if (laVpn(tb)) return nhom === 'vpn' || nhom == null;
  if (!MA_ROUTER.has(ma)) return false;
  return nhom == null || nhom === 'router' || nhom === 'vpn' || nhom === 'cho_duyet';
}
export function laBaoVe(tb) { return tb?.loai === 'cong_tac' && duoi(tb) === 'bao_ve'; }
function loaiNguonTheoMa(nguon) { const ma = String(nguon || '').trim().toLowerCase(); return CAC_LOAI_NGUON.find((loai) => loai.ten.includes(ma)) || null; }
function loaiNguonTheoMuc(tb) {
  if (!tb) return null;
  if (laBaoVe(tb)) return 'chan';
  if (tb.loai === 'may_mang') return tb.thuoc_tinh?.nguon === 'wifi' ? 'wifi' : 'router';
  if (laDuong(tb) || laTocDoMay(tb)) return 'router';
  return null;
}
function tenNguon(tb, tab) {
  if (tab === 'chan') return 'bộ chặn quảng cáo';
  if (tb?.thuoc_tinh?.nguon === 'wifi') return 'bộ phát WiFi';
  return 'router';
}
function ghiNhoNguon(nguon, maTab) {
  if (typeof nguon !== 'string' || !nguon) return;
  duongDaBiet.add(nguon);
  let ds = tabTheoNguon.get(nguon);
  if (!ds) { ds = new Set(); tabTheoNguon.set(nguon, ds); }
  if (maTab) ds.add(maTab);
}
function ghiNhoThucThe(tb) {
  if (!tb?.module) return;
  const loai = loaiNguonTheoMuc(tb);
  if (loai === 'wifi') ghiNhoNguon(tb.module, 'may');
  else if (loai === 'router') { ghiNhoNguon(tb.module, 'may'); ghiNhoNguon(tb.module, 'duong'); }
  else if (loai === 'chan') ghiNhoNguon(tb.module, 'chan');
}
function tabCuaNguonLoi(nguon) {
  const daBiet = tabTheoNguon.get(nguon);
  if (daBiet?.size) return daBiet;
  const loai = loaiNguonTheoMa(nguon);
  return loai ? new Set(loai.tab) : null;
}
async function docNguon(module = '') {
  const duong = module ? `api/thiet-bi?module=${encodeURIComponent(module)}` : 'api/thiet-bi';
  try {
    const { j } = await window.Khung.goi(duong, { method: 'GET' });
    if (!j || !Array.isArray(j.thuc_the)) throw new Error('Không đọc được danh sách thiết bị.');
    return { module, j };
  } catch (e) { return { module, e }; }
}
function ghiLoi(kho, module, loi) {
  if (typeof module !== 'string' || !module) return;
  kho.set(module, { module, loi: String(loi || 'Không đọc được nguồn mạng.') });
}
function loiTrongBan(ban) { return Array.isArray(ban?.j?.loi_module) ? ban.j.loi_module : []; }
function gopDanhMuc(cacBan) {
  const thucThe = new Map(); const loi = new Map(); const docRieng = new Map();
  for (const ban of cacBan) {
    if (!ban.j) continue;
    for (const tb of ban.j.thuc_the) {
      if (!tb || typeof tb.id !== 'string' || !tb.id) continue;
      const cu = thucThe.get(tb.id);
      const dungNguon = !!ban.module && tb.module === ban.module;
      if (!cu || dungNguon || (!hopLe(cu) && hopLe(tb))) thucThe.set(tb.id, tb);
    }
    const loiModule = loiTrongBan(ban);
    for (const e of loiModule) if (e?.module) ghiLoi(loi, e.module, e.loi);
    if (ban.module) {
      const loiRieng = loiModule.find((e) => e?.module === ban.module);
      docRieng.set(ban.module, loiRieng || null);
    }
  }
  for (const [module, e] of docRieng) { if (e) ghiLoi(loi, module, e.loi); else loi.delete(module); }
  for (const ban of cacBan) {
    if (!ban.e || !ban.module) continue;
    if (mo404(ban.e)) { loi.delete(ban.module); continue; }
    ghiLoi(loi, ban.module, ban.e.message);
  }
  return { thuc_the: [...thucThe.values()], loi_module: [...loi.values()] };
}
function phanLoai(j) {
  const ds = Array.isArray(j?.thuc_the) ? j.thuc_the : [];
  const nguonChan = new Set(); const nguonMay = new Set(); const nguonDuong = new Set();
  for (const tb of ds) {
    if (!tb) continue;
    if (laBaoVe(tb)) nguonChan.add(tb.module);
    if (laDuong(tb)) nguonDuong.add(tb.module);
    if (tb.loai === 'may_mang') {
      nguonMay.add(tb.module);
      if (tb.thuoc_tinh?.nguon !== 'wifi') nguonDuong.add(tb.module);
    }
  }
  const may = ds.filter((tb) => tb && (tb.loai === 'may_mang' || (nguonMay.has(tb.module) && laTocDoMay(tb))));
  const duong = ds.filter((tb) => tb && nguonDuong.has(tb.module) && laDuong(tb));
  const chan = ds.filter((tb) => tb && nguonChan.has(tb.module) && MA_CHAN.has(duoi(tb)) && (laBaoVe(tb) || tb.loai === 'cam_bien'));
  return { may, duong, chan, nguon: { may: new Set([...nguonMay, ...nguonDuong]), duong: nguonDuong, chan: nguonChan }, loi: Array.isArray(j?.loi_module) ? j.loi_module : [] };
}
function tabTuDanhMuc(kq) {
  const moi = new Set();
  if (kq.may.some((tb) => tb.loai === 'may_mang')) moi.add('may');
  if (kq.duong.some(laDuong)) moi.add('duong');
  if (kq.chan.some(laBaoVe)) moi.add('chan');
  return moi;
}
function ghiNhoDanhMuc(kq) {
  for (const ma of ['may', 'duong', 'chan']) for (const tb of kq[ma]) ghiNhoThucThe(tb);
  for (const e of kq.loi) {
    if (!e?.module) continue;
    const loai = loaiNguonTheoMa(e.module);
    if (loai) for (const ma of loai.tab) ghiNhoNguon(e.module, ma);
    else ghiNhoNguon(e.module);
  }
}
function capNhatTab(kq) {
  const moi = tabTuDanhMuc(kq);
  for (const e of kq.loi) {
    const cacTabLoi = tabCuaNguonLoi(e.module);
    if (!cacTabLoi) continue;
    for (const ma of cacTabLoi) if (cacTab.has(ma)) moi.add(ma);
  }
  const doi = moi.size !== cacTab.size || [...moi].some((ma) => !cacTab.has(ma));
  cacTab = moi;
  if (doi) for (const ham of khiDoiDanhMuc) { try { ham(); } catch { /* Một nơi đã đóng không cản các nơi khác. */ } }
}
function loiDocChung(cacBan) {
  const loi = cacBan.filter((ban) => ban.e && !mo404(ban.e)).map((ban) => ban.e);
  if (!loi.length) return null;
  const chung = cacBan.find((ban) => !ban.module && ban.e);
  if (chung && !mo404(chung.e)) return chung.e;
  return loi[0];
}
function loiCacNguon(ds) {
  const chu = [...new Set(ds.map((e) => e?.loi).filter(Boolean))].join(' ');
  return new Error(chu || 'Không đọc được nguồn mạng.');
}
function nguonCanDocThem(chung) {
  const ds = chung.j?.thuc_the || []; const loi = loiTrongBan(chung);
  const daNhan = new Set(); const dangLoi = new Set(); const maDaBao = new Set();
  for (const tb of ds) {
    if (!tb) continue;
    if (tb.module) maDaBao.add(tb.module);
    const loai = loaiNguonTheoMuc(tb);
    if (loai && !laTocDoMay(tb)) daNhan.add(loai);
  }
  if (Array.isArray(chung.j?.module)) for (const ma of chung.j.module) if (typeof ma === 'string' && ma) maDaBao.add(ma);
  for (const e of loi) {
    if (!e?.module) continue;
    const loai = loaiNguonTheoMa(e.module);
    if (loai) dangLoi.add(loai.ma);
  }
  const canDoc = new Set();
  for (const loai of CAC_LOAI_NGUON) {
    if (daNhan.has(loai.ma) || dangLoi.has(loai.ma)) continue;
    const daBao = [...maDaBao].filter((ma) => loaiNguonTheoMa(ma)?.ma === loai.ma);
    if (daBao.length) for (const ma of daBao) canDoc.add(ma);
    else for (const ma of loai.ten) canDoc.add(ma);
  }
  return [...canDoc];
}
async function timNguon() {
  const chung = await docNguon(); const cacBan = [chung];
  const canDoc = nguonCanDocThem(chung);
  if (canDoc.length) cacBan.push(...await Promise.all(canDoc.map((ma) => docNguon(ma))));
  const kq = phanLoai(gopDanhMuc(cacBan));
  if (!tabTuDanhMuc(kq).size) {
    if (kq.loi.length) return { kq, loi: loiCacNguon(kq.loi) };
    const loi = loiDocChung(cacBan);
    if (loi && !chung.j) return { kq, loi };
  }
  return { kq, loi: null };
}
async function docDanhMuc() {
  if (!duongDaBiet.size) {
    const ketQua = await timNguon();
    if (ketQua.loi && !ketQua.kq.loi.length) throw ketQua.loi;
    return ketQua.kq;
  }
  const cacBan = await Promise.all([...duongDaBiet].map((ma) => docNguon(ma)));
  if (!cacBan.some((ban) => ban.j)) {
    const loi = loiDocChung(cacBan);
    if (loi) throw loi;
    const e = new Error('Không có nguồn mạng.'); e.ma = 404; throw e;
  }
  return phanLoai(gopDanhMuc(cacBan));
}
export function nhanDien() {
  if (dangNhanDien) return dangNhanDien;
  dangNhanDien = (async () => {
    try {
      const ketQua = await timNguon();
      duongDaBiet.clear(); tabTheoNguon.clear();
      ghiNhoDanhMuc(ketQua.kq);
      loiBanDau = ketQua.loi;
      lanDau = tabTuDanhMuc(ketQua.kq).size ? ketQua.kq : null;
      capNhatTab(ketQua.kq);
      daNhanDien = true;
    } catch (e) {
      lanDau = null; loiBanDau = mo404(e) ? null : e; daNhanDien = true;
    } finally { dangNhanDien = null; }
  })();
  return dangNhanDien;
}
export function daDocDanhMuc() { return daNhanDien; }
export function coTab(ma) { return cacTab.has(ma); }
export function loiNhanDien() { return loiBanDau; }
export function theoDoiDanhMuc(ham) { khiDoiDanhMuc.add(ham); return () => khiDoiDanhMuc.delete(ham); }
export function nut(chu, bam, lop = '') {
  return h('button', {
    type: 'button', class: `nut ${lop}`.trim(),
    onclick: (e) => {
      const el = e.currentTarget;
      if (el.disabled || el.getAttribute('aria-busy') === 'true') return;
      try {
        const kq = bam(el, e);
        if (kq && typeof kq.catch === 'function') kq.catch((loi) => {
          if (el.isConnected && loi?.name !== 'AbortError') toast(loi?.message || 'Không làm được việc này.');
        });
      } catch (loi) {
        if (el.isConnected && loi?.name !== 'AbortError') toast(loi?.message || 'Không làm được việc này.');
      }
    },
  }, chu);
}
export function datChu(el, chu) { const moi = chu == null ? '' : String(chu); if (el.textContent !== moi) el.textContent = moi; }
export function oNhapSo({ nhan, min = 0, max, gt, buoc = 1, ten }) {
  const o = h('input', { class: 'o-nhap', type: 'number', name: ten || undefined, inputmode: buoc === 1 ? 'numeric' : 'decimal', min, max, step: buoc, required: true, value: Number.isFinite(gt) ? gt : undefined });
  const goc = h('label', { class: 'mg-truong' }, h('span', { class: 'nhan-o' }, nhan), o);
  return { goc, o };
}
export function nhapTocDo(gt) {
  const xuong = oNhapSo({ nhan: 'Tải xuống (Mbit/s)', ten: 'tai_xuong', max: 10000, buoc: 'any', gt: gt?.tai_xuong });
  const len = oNhapSo({ nhan: 'Tải lên (Mbit/s)', ten: 'tai_len', max: 10000, buoc: 'any', gt: gt?.tai_len });
  const goc = h('div', { class: 'mg-cum' }, h('div', { class: 'mg-hai-o' }, xuong.goc, len.goc),
    h('p', { class: 'chu-phu' }, 'Nhập từ 0 đến 10.000 Mbit/s. Nhập 0 nếu không giới hạn chiều đó.'));
  function lay() {
    if (!xuong.o.reportValidity() || !len.o.reportValidity()) return null;
    return { tai_xuong: xuong.o.valueAsNumber, tai_len: len.o.valueAsNumber };
  }
  return { goc, lay };
}
export function capNhatDong(cha, kho, ds, tao, capNhat) {
  const con = new Set(ds.map((m) => String(m.ma)));
  for (const [ma, dong] of kho) {
    if (con.has(ma)) continue;
    dong.huy?.(); dong.el.remove(); kho.delete(ma);
  }
  for (const [i, m] of ds.entries()) {
    const ma = String(m.ma); let dong = kho.get(ma);
    if (!dong) {
      const moi = tao(m);
      dong = moi instanceof Node ? { el: moi } : moi;
      kho.set(ma, dong); dong.muc = m;
    } else {
      if (typeof capNhat === 'function') capNhat(dong, m); else dong.capNhat?.(m);
      dong.muc = m;
    }
    const cu = cha.children[i];
    if (cu !== dong.el) cha.insertBefore(dong.el, cu || null);
  }
}
export function danhSach({ ten, nhanTim, luonTim = false, tao, capNhat, tim, loiTrong = 'Chưa có gì ở đây', lop = '' }) {
  let ds = []; let gioiHan = 60; let daHuy = false;
  const kho = new Map();
  const oTim = h('input', { type: 'search', class: 'o-nhap', name: ten, 'data-o-tim': ten, 'aria-label': nhanTim, placeholder: nhanTim, autocomplete: 'off' });
  const dau = h('div', { class: 'mg-tim' }, oTim);
  const cacDong = h('div', { class: 'mg-cac-dong' });
  const rong = h('div', { class: 'mg-trong', role: 'status' });
  const xemThem = nut('Xem thêm', () => {
    const viTri = gioiHan; gioiHan += 60; veLai();
    const dong = cacDong.children[viTri];
    const dich = dong?.matches('button,a,input,select') ? dong : dong?.querySelector('button,a,input,select');
    if (dich) dich.focus({ preventScroll: true });
  });
  xemThem.dataset.bam = 'xem-them';
  const chan = h('div', { class: 'mg-xem-them' }, xemThem);
  const goc = h('div', { class: `mg-danh-sach ${lop}`.trim() }, dau, cacDong, rong, chan);
  function veLai() {
    if (daHuy) return;
    const q = chuTim(oTim.value);
    const loc = q ? ds.filter((m) => tim ? tim(m, q) : chuTim(m.tim ?? m.ten).includes(q)) : ds;
    const hien = loc.slice(0, gioiHan);
    capNhatDong(cacDong, kho, hien, tao, capNhat);
    dau.hidden = !luonTim && ds.length <= 8 && !oTim.value;
    cacDong.hidden = !hien.length;
    chan.hidden = loc.length <= gioiHan;
    rong.hidden = !!hien.length;
    if (!hien.length) {
      const chu = q ? 'Không tìm thấy mục phù hợp.' : loiTrong;
      if (rong.dataset.chu !== chu) { rong.dataset.chu = chu; rong.replaceChildren(trong(chu)); }
    }
  }
  function khiTim() { gioiHan = 60; veLai(); }
  oTim.addEventListener('input', khiTim);
  oTim.addEventListener('change', veLai);
  goc.dat = (moi, datLai = false) => { if (daHuy) return; ds = Array.isArray(moi) ? moi : []; if (datLai) gioiHan = 60; veLai(); };
  goc.veLai = veLai; goc.oTim = oTim;
  goc.huy = () => {
    daHuy = true;
    oTim.removeEventListener('input', khiTim);
    oTim.removeEventListener('change', veLai);
    for (const dong of kho.values()) dong.huy?.();
    kho.clear(); ds = [];
  };
  dau.hidden = !luonTim; chan.hidden = true; rong.hidden = true;
  return goc;
}
function nguyHiem(tb, tn, hanhDong) {
  if (tb.rui_ro === 'nguy_hiem' || tn.rui_ro === 'nguy_hiem') return true;
  if (['chan', 'xoa_khoi_router', 'sua_arp'].includes(hanhDong)) return true;
  if (['bat', 'tat'].includes(hanhDong) && laDuong(tb)) return true;
  if (['don_may_vang', 'don_may_cho'].includes(duoi(tb))) return true;
  return false;
}
function cungDinhNghia(a, b, hanhDong) {
  if (!a || !b) return false;
  const cu = tinhNang(a, hanhDong); const moi = tinhNang(b, hanhDong);
  return !!cu && !!moi && a.id === b.id && a.module === b.module
    && a.bam_dinh_nghia === b.bam_dinh_nghia && a.cho_xac_nhan === b.cho_xac_nhan
    && a.rui_ro === b.rui_ro && cu.rui_ro === moi.rui_ro;
}
export function taoTab(noi, nguCanh, ma, lap, nhip = 0) {
  let daHuy = false; let luotDoc = 0; let dangDoc = false;
  let daCoDuLieu = false; let hen = 0; let henDocLai = 0;
  let ds = []; let theoId = new Map();
  // Lời hẹn của lượt đọc mới nhất. Người chờ một lượt cũ bị thay
  // thế phải chờ tiếp lượt thay thế, không được coi là đã đọc xong.
  let henDocMoiNhat = null;
  const nguonDaBiet = new Set(); const dongKhiRoi = new Set();
  const cacHop = new Set(); const dangGui = new Map(); const cacHoi = new Set();
  const canhBao = h('div', { class: 'mg-canh-bao', role: 'status', hidden: true });
  const loiDoc = h('div', { class: 'mg-loi-doc', hidden: true });
  const loiNguon = h('div', { class: 'mg-loi-nguon', hidden: true });
  const dangTai = h('div', { class: 'mg-dang-tai', hidden: true });
  const than = h('div', { class: 'mg-than' });
  const rong = h('div', { hidden: true }, trong('Chưa có gì ở đây'));
  const goc = h('div', { class: `mg-trang mg-${ma}` }, canhBao, loiNguon, loiDoc, dangTai, than, rong);
  noi.replaceChildren(goc);
  function con() { return !daHuy && !nguCanh?.tinHieuHuy?.huy; }
  function khiDon(ham) { dongKhiRoi.add(ham); return () => dongKhiRoi.delete(ham); }
  function mo(noiDung) {
    if (!con()) return null;
    const p = popup(noiDung);
    cacHop.add(p); p.khiRa(() => cacHop.delete(p));
    return p;
  }
  async function hoiLai(noiDung) {
    if (!con()) return false;
    const cu = new Set(document.querySelectorAll('dialog[open]'));
    const traLoi = hoi(noiDung);
    const moi = [...document.querySelectorAll('dialog[open]')].filter((dlg) => !cu.has(dlg));
    for (const dlg of moi) cacHoi.add(dlg);
    try { return !!(await traLoi) && con(); }
    finally { for (const dlg of moi) cacHoi.delete(dlg); }
  }
  const v = { goc, than, con, mo, gui, doc, khiDon, hoi: hoiLai, lay: (id) => theoId.get(id), danhMuc: () => ds, dangGui: (id) => dangGui.has(id) };
  const capNhat = lap(v);
  function hienCanhBao(muc) {
    const mat = new Set();
    for (const tb of muc) {
      const tt = tb.trang_thai;
      if (tt && (tt.hop_le === false || tt.mat_ket_noi)) mat.add(tenNguon(tb, ma));
    }
    canhBao.hidden = !mat.size;
    datChu(canhBao, mat.size ? `Mất liên lạc với ${[...mat].join(' và ')}.` : '');
  }
  function hienLoiNguon(kq) {
    const loi = kq.loi.filter((m) => {
      if (nguonDaBiet.has(m.module)) return true;
      const tabNguon = tabCuaNguonLoi(m.module);
      if (!tabNguon) return true;
      if (tabNguon.has(ma)) return true;
      return ![...tabNguon].some((ten) => cacTab.has(ten)) && ma === [...cacTab][0];
    });
    loiNguon.hidden = !loi.length;
    if (!loi.length) { loiNguon.replaceChildren(); return; }
    loiNguon.replaceChildren(baoLoi(loiCacNguon(loi), () => doc()));
  }
  function nhan(kq) {
    ghiNhoDanhMuc(kq); capNhatTab(kq);
    if (!con()) return;
    loiBanDau = !cacTab.size && kq.loi.length ? loiCacNguon(kq.loi) : null;
    for (const nguon of kq.nguon[ma]) nguonDaBiet.add(nguon);
    ds = kq[ma]; theoId = new Map(ds.map((tb) => [tb.id, tb]));
    loiDoc.hidden = true; loiDoc.replaceChildren();
    hienLoiNguon(kq); hienCanhBao(ds);
    const coDuLieu = ma === 'may' ? ds.some((tb) => tb.loai === 'may_mang')
      : ma === 'chan' ? ds.some(laBaoVe) : ds.length > 0;
    than.hidden = !coDuLieu;
    rong.hidden = coDuLieu || !loiNguon.hidden;
    capNhat(ds); daCoDuLieu = coDuLieu;
  }
  function dungDoc(luot) {
    if (!con() || luot !== luotDoc) return;
    luotDoc++; dangDoc = false;
    dangTai.hidden = true; dangTai.replaceChildren();
    if (!daCoDuLieu) {
      loiDoc.hidden = false;
      loiDoc.replaceChildren(trong('Đã dừng chờ đọc dữ liệu.', nut('Đọc lại', () => doc())));
    }
  }
  function hienChoDoc(luot) {
    dangTai.hidden = false;
    dangTai.replaceChildren(cho('Đang đọc thiết bị…'), nut('Dừng', () => dungDoc(luot)));
  }
  async function docMotLuot(luot, tuDong) {
    dangDoc = true;
    if (!daCoDuLieu) { loiDoc.hidden = true; rong.hidden = true; }
    if (!tuDong) hienChoDoc(luot);
    try {
      let kq;
      if (lanDau) { kq = lanDau; lanDau = null; }
      else kq = await docDanhMuc();
      if (!con() || luot !== luotDoc) return;
      nhan(kq);
    } catch (e) {
      if (!con() || luot !== luotDoc) return;
      if (mo404(e)) {
        ds = []; theoId.clear(); than.hidden = true; daCoDuLieu = false;
        canhBao.hidden = true; loiDoc.hidden = true; loiNguon.hidden = true;
        rong.hidden = false; capNhat([]); return;
      }
      loiDoc.hidden = false;
      loiDoc.replaceChildren(baoLoi(e, () => doc()));
    } finally {
      if (con() && luot === luotDoc) {
        dangDoc = false; dangTai.hidden = true; dangTai.replaceChildren();
      }
    }
  }
  // Nguyên nhân gốc lỗi 16: lượt đọc cũ bị lượt mới thay thế thì
  // kết thúc mà không cập nhật trạng thái, nhưng nơi chờ nó vẫn
  // tưởng đã đọc xong và mở khoá gửi trên trạng thái cũ. Vì vậy
  // doc() chỉ kết thúc khi lượt đọc còn hiệu lực cuối cùng đã
  // xong (hoặc người dùng tự bấm Dừng, khi đó không có lượt thay
  // thế nào đang chạy). Nhờ đó khoá gửi và nút bị khoá trong gui()
  // được giữ tới khi trạng thái mới thật sự đã vẽ.
  function doc(tuDong = false) {
    if (!con() || (tuDong && (document.hidden || dangDoc))) return Promise.resolve();
    const luot = ++luotDoc;
    const henLuotNay = docMotLuot(luot, tuDong);
    henDocMoiNhat = henLuotNay;
    return (async () => {
      let henDangCho = henLuotNay;
      for (;;) {
        await henDangCho;
        if (!con() || luot === luotDoc) return;
        // Bị thay thế: chờ lượt thay thế mới nhất, kể cả khi
        // lượt thay thế đó lại bị một lượt nữa thay thế.
        if (!henDocMoiNhat || henDocMoiNhat === henDangCho) return;
        henDangCho = henDocMoiNhat;
      }
    })();
  }
  function henLamMoi() {
    if (!con()) return;
    clearTimeout(henDocLai);
    henDocLai = setTimeout(() => { henDocLai = 0; if (con()) void doc(); }, 0);
  }
  function choLenh(n, viec) {
    const batDau = Date.now();
    const chu = h('span', { class: 'chu-phu', role: 'status' }, 'Đang gửi…');
    const dung = nut('Dừng', async () => {
      if (!con() || viec.xong || viec.boQua) return;
      const dongY = await hoiLai({
        ten: 'Dừng chờ?',
        chu: 'Lệnh đã gửi có thể vẫn chạy trên thiết bị. Hãy đọc lại trạng thái trước khi gửi lệnh khác.',
        nut: 'Dừng chờ', nguyHiem: true,
      });
      if (!dongY || viec.xong || viec.boQua) return;
      viec.boQua = true; viec.dung?.(); henLamMoi();
    });
    const khoi = h('div', { class: 'mg-cho-lenh' }, chu, dung);
    const choDat = n.closest('.popup-chan') || n.closest('.mg-viec')
      || n.closest('.o-tich')?.parentElement || n.parentElement;
    choDat?.append(khoi);
    const henGio = setInterval(() => {
      if (!con() || viec.xong || viec.boQua) return;
      const giay = Math.floor((Date.now() - batDau) / 1000);
      datChu(chu, `Đang chờ, đã ${giay} giây.`);
    }, 1000);
    const don = () => { clearInterval(henGio); khoi.remove(); dongKhiRoi.delete(don); };
    khiDon(don);
    return don;
  }
  async function xacNhanDinhNghia(tb, ten, hop) {
    const dongY = await hoiLai({
      ten: 'Xác nhận thiết bị',
      chu: `Định nghĩa của “${ten}” chưa được xác nhận hoặc đã đổi. Xác nhận để dùng định nghĩa hiện tại. Việc này không chạy lệnh vừa chọn.`,
      nut: 'Xác nhận', nguyHiem: true,
    });
    if (!dongY || !con()) return;
    const moi = theoId.get(tb.id);
    if (!moi || moi.module !== tb.module || moi.bam_dinh_nghia !== tb.bam_dinh_nghia
      || moi.cho_xac_nhan !== tb.cho_xac_nhan) {
      toast('Định nghĩa đã đổi. Hãy đọc lại trước khi xác nhận.');
      await doc(); return;
    }
    const json = {};
    if (typeof tb.bam_dinh_nghia === 'string') json.bam_dinh_nghia = tb.bam_dinh_nghia;
    await window.Khung.goi(`api/thiet-bi/${encodeURIComponent(tb.id)}/xac-nhan`, { method: 'POST', json });
    if (!con()) return;
    hop?.dong();
    await doc();
    if (con()) toast('Đã xác nhận thiết bị. Hãy chọn lại việc cần làm.');
  }
  async function gui(n, tb, hanhDong, thamSo = {}, tuyChon = {}) {
    if (!con() || !n || !tb) return null;
    const { ten = tb.ten || tb.id, chu, nhan = n.textContent || 'Đồng ý', hop, hoiThem = false, khiLoi } = tuyChon;
    if (dangGui.has(tb.id)) { toast('Thiết bị này đang nhận một lệnh khác.'); return null; }
    const hienTai = theoId.get(tb.id);
    const tn = tinhNang(hienTai, hanhDong);
    if (!tn || !cungDinhNghia(tb, hienTai, hanhDong)) {
      toast('Thông tin đã đổi. Hãy mở lại mục này.');
      hop?.dong(); await doc(); return null;
    }
    const viec = { boQua: false, xong: false };
    dangGui.set(tb.id, viec);
    const daTat = n.disabled;
    const cu = n.getAttribute('aria-busy');
    n.setAttribute('aria-busy', 'true'); n.disabled = true;
    let donCho = null; let daGui = false; let canDocLai = false;
    try {
      if (hienTai.cho_xac_nhan) { await xacNhanDinhNghia(hienTai, ten, hop); return null; }
      const nguy = nguyHiem(hienTai, tn, hanhDong);
      if (nguy || hoiThem) {
        const dongY = await hoiLai({
          ten: nhan,
          chu: `“${ten}”. ${chu || tn.mo_ta || 'Thay đổi có hiệu lực trên thiết bị.'}`,
          nut: nhan, nguyHiem: true,
        });
        if (!dongY || !con() || !n.isConnected) return null;
      }
      if (!con() || !n.isConnected) return null;
      const { lenh } = await import('../thiet-bi.js');
      if (!con() || viec.boQua || !n.isConnected) return null;
      if (typeof lenh !== 'function') throw new Error('Không nạp được phần điều khiển thiết bị.');
      const moi = theoId.get(tb.id);
      if (!cungDinhNghia(hienTai, moi, hanhDong)) {
        toast('Thông tin đã đổi. Hãy kiểm tra rồi làm lại.');
        hop?.dong(); await doc(); return null;
      }
      const thamSoThat = typeof thamSo === 'function' ? thamSo() : thamSo;
      if (!thamSoThat || typeof thamSoThat !== 'object' || Array.isArray(thamSoThat)) {
        throw new Error('Tham số lệnh không hợp lệ.');
      }
      daGui = true;
      donCho = choLenh(n, viec);
      const dungCho = new Promise((xong) => { viec.dung = () => xong({ daDung: true }); });
      const yeuCau = Promise.resolve()
        .then(() => {
          if (!con() || viec.boQua) return null;
          return lenh(tb.id, hanhDong, thamSoThat, nguy);
        })
        .then((j) => ({ j }), (e) => ({ e }))
        .then((kq) => {
          if (viec.boQua && con() && hanhDong !== 'xem') henLamMoi();
          return kq;
        });
      const kq = await Promise.race([yeuCau, dungCho]);
      if (!con() || viec.boQua || kq.daDung) return null;
      if (kq.e) throw kq.e;
      const traVe = kq.j;
      const j = traVe?.j ?? traVe;
      if (traVe?.ma === 202 || j?.cho_phe_duyet || j?.trang_thai === 'cho_phe_duyet') {
        hop?.dong();
        toast('Đã gửi yêu cầu. Lệnh đang chờ duyệt, chưa chạy.');
        return null;
      }
      if (hanhDong !== 'xem') {
        canDocLai = true; hop?.dong();
        toast(j?.thong_bao || 'Đã gửi lệnh.');
      }
      return j;
    } catch (e) {
      if (!con() || viec.boQua) return null;
      if (e?.code === 'definition_changed') {
        hop?.dong();
        toast('Định nghĩa thiết bị đã đổi. Hãy đọc lại trước khi xác nhận.');
        canDocLai = true;
      } else if (typeof khiLoi === 'function') khiLoi(e);
      else toast(e?.message || 'Không gửi được lệnh.');
      if (daGui && hanhDong !== 'xem') canDocLai = true;
      return null;
    } finally {
      viec.xong = true; donCho?.();
      // doc() nay chờ cả lượt thay thế, nên khoá chỉ mở sau khi
      // trạng thái mới nhất đã cập nhật xong.
      try {
        if (canDocLai && con()) await doc();
      } finally {
        if (dangGui.get(tb.id) === viec) dangGui.delete(tb.id);
        n.disabled = daTat;
        if (cu == null) n.removeAttribute('aria-busy');
        else n.setAttribute('aria-busy', cu);
      }
    }
  }
  function khiHien() { if (!document.hidden && con() && nhip) void doc(true); }
  if (nhip > 0) {
    hen = setInterval(() => { if (!document.hidden && con()) void doc(true); }, nhip);
    document.addEventListener('visibilitychange', khiHien);
  }
  void doc();
  return () => {
    if (daHuy) return;
    daHuy = true; luotDoc++;
    clearInterval(hen); clearTimeout(henDocLai);
    document.removeEventListener('visibilitychange', khiHien);
    for (const viec of dangGui.values()) { viec.boQua = true; viec.dung?.(); }
    dangGui.clear();
    for (const dlg of [...cacHoi].reverse()) if (dlg.open) dlg.close();
    cacHoi.clear();
    for (const p of [...cacHop].reverse()) p.dong();
    cacHop.clear();
    for (const don of [...dongKhiRoi]) { try { don(); } catch { /* Tiếp tục dọn. */ } }
    dongKhiRoi.clear(); nguonDaBiet.clear(); theoId.clear(); ds = [];
  };
}
