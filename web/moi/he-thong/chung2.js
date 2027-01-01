// Thành phần dùng chung cho Người dùng, Bảo mật, Phiên và Sao lưu.
import { h, popup, hoi, toast, baoLoi, trong, cho, mo404, hangMuc, oTich, nhomTich } from '../bo-phan.js';
export const K = window.Khung;
const lenhDangGui = new Set();
const vungCuaTab = new WeakMap();
export function loi(chu) { return new Error(chu); }
export function kiemDanhSach(ds) { if (!Array.isArray(ds)) throw loi('Máy chủ không trả về danh sách hợp lệ.'); return ds; }
export function maDuong(ma) { if (typeof ma !== 'string' || !ma || ma === '.' || ma === '..') throw loi('Không xác định được mục cần thay đổi.'); return encodeURIComponent(ma); }
export async function goi(duong, method = 'GET', json) {
  const thamSo = { method }; if (json !== undefined) thamSo.json = json;
  const { j } = await K.goi(duong, thamSo);
  if (j?.ok === false) { const e = loi(j.error?.message || 'Máy chủ không thực hiện được yêu cầu.'); e.code = j.error?.code; throw e; }
  return j;
}
export function dangGui(ma) { return Boolean(ma && lenhDangGui.has(ma)); }
export async function voiKhoa(ma, ham) {
  if (!ma) return ham();
  if (lenhDangGui.has(ma)) throw loi('Yêu cầu trước vẫn đang được xử lý. Hãy chờ kết quả.');
  lenhDangGui.add(ma);
  try { return await ham(); } finally { lenhDangGui.delete(ma); }
}
export function ngayGio(giaTri) {
  if (!giaTri) return ''; const d = new Date(giaTri);
  return Number.isFinite(d.getTime()) ? d.toLocaleString('vi-VN', { day: '2-digit', month: '2-digit', year: 'numeric', hour: '2-digit', minute: '2-digit', hour12: false }) : '';
}
export function chuPhu(chu) { return h('p', { class: 'chu-phu ht-chu-phu' }, chu); }
export function cot(...con) { return h('div', { class: 'ht-cot' }, ...con); }
export function hang(...con) { return h('div', { class: 'ht-hang' }, ...con); }
export function truong(nhan, o, phu) { return h('label', { class: 'ht-truong' }, h('span', {}, nhan), o, phu ? h('span', { class: 'chu-phu' }, phu) : null); }
export function matKhau(thuocTinh = {}) { return h('input', { type: 'password', autocomplete: 'off', spellcheck: 'false', autocapitalize: 'none', ...thuocTinh }); }
export function boSungTenDangNhap(form, toi) {
  if (!form.querySelector('input[type="password"]') || form.querySelector('input[autocomplete="username"]')) return;
  const ten = h('input', { type: 'text', name: 'username', autocomplete: 'username', tabindex: '-1', 'aria-hidden': 'true', hidden: true });
  ten.readOnly = true; ten.value = typeof toi?.ten_dang_nhap === 'string' ? toi.ten_dang_nhap : ''; form.prepend(ten);
}
export function xoaNoiDung(goc) {
  if (!goc) return;
  for (const o of goc.querySelectorAll('input,textarea')) if (o.type !== 'checkbox' && o.type !== 'radio') o.value = '';
  for (const o of goc.querySelectorAll('.ht-bi-mat')) o.textContent = '';
}
function timVungCuaNut(el) { const goc = el.closest('.ht-hop, .ht-2'); return goc ? vungCuaTab.get(goc) : null; }
// Mỗi thao tác có thanh chờ riêng. Thanh của thao tác khác trong cùng
// phần không thay thế được thanh này, vì nút Dừng chờ của nó chỉ dừng
// việc chờ thao tác đó. Chỉ chính nút này (đã bị khoá khi đang chạy)
// mới không tạo thanh thứ hai cho cùng một thao tác.
function choNut(el) {
  const vung = timVungCuaNut(el); const tab = vung?.tab;
  if (!tab?.con() || el.closest('.ht-dang-cho')) return () => {};
  let daXong = false, dungHien = null, noiBao = null, boDon = () => {};
  const hen = window.setTimeout(() => {
    if (daXong || !tab.con() || !el.isConnected) return;
    noiBao = h('div', { class: 'ht-trang-thai ht-cho-nut', role: 'status' });
    const dong = el.closest('.hang-muc'), menu = el.closest('.ht-menu'), dau = el.closest('.ht-dau');
    if (dong) dong.after(noiBao);
    else if (menu) el.after(noiBao);
    else if (dau) dau.after(noiBao);
    else if (vung.than instanceof Element && vung.than.isConnected) vung.than.append(noiBao);
    else (el.closest('.ht-hang') || el).after(noiBao);
    dungHien = dangCho(tab, noiBao, 'Đang xử lý', () => {
      if (daXong || !tab.con() || !noiBao?.isConnected) return;
      noiBao.replaceChildren(chuPhu('Đã dừng chờ. Chưa thể gửi lại khi yêu cầu trước chưa kết thúc.'));
    }, { nhanDung: 'Dừng chờ', hoiDung: true });
    if (el.closest('.ht-hop') && noiBao.isConnected) noiBao.scrollIntoView({ block: 'nearest' });
  }, 350);
  function ketThuc() { if (daXong) return; daXong = true; window.clearTimeout(hen); dungHien?.(); noiBao?.remove(); boDon(); }
  boDon = tab.khiDon(ketThuc);
  return ketThuc;
}
export function nut(chu, bam, lop = '', thuocTinh = {}, maLenh = '') {
  const el = h('button', { type: 'button', class: `nut ${lop}`.trim(), ...thuocTinh }, chu);
  let ban = false;
  el.addEventListener('click', async (e) => {
    if (ban || el.disabled) return;
    if (dangGui(maLenh)) { toast('Yêu cầu trước vẫn đang được xử lý.'); return; }
    ban = true;
    const coTieuDiem = document.activeElement === el, vung = timVungCuaNut(el);
    let daKhoa = false, ketThucCho = null;
    try {
      const kq = maLenh ? voiKhoa(maLenh, () => bam(e, el)) : bam(e, el);
      if (kq && typeof kq.then === 'function') {
        daKhoa = true; el.disabled = true; el.setAttribute('aria-busy', 'true');
        if (!el.hasAttribute('data-ht-tu-cho')) ketThucCho = choNut(el);
        await kq;
      }
    } catch (err) {
      if (err?.name !== 'AbortError' && el.isConnected && (!vung || vung.tab.con())) toast(err?.message || 'Không thực hiện được. Vui lòng thử lại.');
    } finally {
      ketThucCho?.(); ban = false;
      if (daKhoa) { el.disabled = false; el.removeAttribute('aria-busy'); }
      if (coTieuDiem && el.isConnected && document.activeElement === document.body && !document.querySelector('dialog[open]')) el.focus({ preventScroll: true });
    }
  });
  return el;
}
export function nutThem(nhan, bam) { return nut('…', bam, 'nut-icon ht-ba-cham', { 'aria-label': nhan, title: nhan }); }
export function dongThongTin(ten, giaTri) {
  if (giaTri === null || giaTri === undefined || giaTri === '') return null;
  return h('div', { class: 'ht-thong-tin' }, h('span', { class: 'chu-phu' }, ten), h('span', {}, String(giaTri)));
}
export function noiChu(...ds) { return ds.filter((v) => v !== null && v !== undefined && v !== false && v !== '').join(' · '); }
export function nhanQuyen(ma, tinhNang) {
  if (ma === '*') return 'Tất cả'; if (ma === 'chat') return 'Trò chuyện';
  if (typeof ma === 'string' && ma.startsWith('tich_hop@')) {
    const id = ma.slice(9), ds = Array.isArray(tinhNang?.modules) ? tinhNang.modules : [];
    return `Dịch vụ ngoài: ${ds.find((x) => x?.id === id)?.ten || id}`;
  }
  if (typeof K.tenMa === 'function') { try { return K.tenMa(ma, tinhNang) || String(ma); } catch { /* giữ mã */ } }
  return String(ma);
}
export function chuQuyen(ds, tinhNang) { return Array.isArray(ds) ? ds.map((ma) => nhanQuyen(ma, tinhNang)).join(', ') : ''; }
export function quyenDaCai(tinhNang) {
  const daCai = tinhNang?.kha_nang_da_cai;
  const ma = daCai && typeof daCai === 'object' ? Object.keys(daCai).filter((v) => v !== 'ai' && v !== '*') : [];
  return [...new Set(['chat', ...ma])];
}
export function moduleDichVu(tinhNang) {
  const ds = Array.isArray(tinhNang?.modules) ? tinhNang.modules : [];
  return ds.filter((m) => m && typeof m.id === 'string' && m.id && !m.tu_xa && m.duong_ngoai);
}
function khongDau(chu) { return K.boDau(String(chu ?? '').toLocaleLowerCase('vi-VN')); }
export function taoTab(choDat, nguCanh) {
  const goc = h('div', { class: 'ht-2 ht-cot' }), rong = trong('Chưa có gì ở đây');
  rong.hidden = true; goc.append(rong); choDat.replaceChildren(goc);
  const donDep = new Set(), cacHop = new Set(), cacPhan = new Set(), choQuyen = new Set();
  let daDon = false;
  const con = () => !daDon && !nguCanh?.tinHieuHuy?.huy;
  function khiDon(ham) { if (!con()) { ham(); return () => {}; } donDep.add(ham); return () => donDep.delete(ham); }
  function capNhatRong() { if (con()) rong.hidden = [...cacPhan].some((el) => !el.hidden); }
  function themPhan(el) { cacPhan.add(el); goc.insertBefore(el, rong); capNhatRong(); return el; }
  function anPhan(el) { el.hidden = true; capNhatRong(); }
  function moHop(thamSo, cha) {
    if (!con()) return null;
    const p = cha ? cha.vao(thamSo) : popup(thamSo); if (!p) return null;
    cacHop.add(p); p.phanTu.classList.add('ht-hop');
    const vungCu = vungCuaTab.get(p.phanTu), vungMoi = { tab, than: thamSo.than };
    vungCuaTab.set(p.phanTu, vungMoi);
    p.khiRa(() => {
      cacHop.delete(p);
      if (vungCuaTab.get(p.phanTu) === vungMoi) { if (vungCu) vungCuaTab.set(p.phanTu, vungCu); else vungCuaTab.delete(p.phanTu); }
      if (thamSo.than instanceof Element) xoaNoiDung(thamSo.than);
    });
    return p;
  }
  async function xacNhan(thamSo) {
    if (!con()) return false;
    const truoc = new Set(document.querySelectorAll('dialog[open]')), ketQua = hoi(thamSo);
    const moi = [...document.querySelectorAll('dialog[open]')].find((el) => !truoc.has(el));
    const boDon = moi ? khiDon(() => { if (moi.open) moi.close(); }) : () => {};
    try { return con() && await ketQua; } finally { boDon(); }
  }
  function khiCoQuyen(ham) { if (!con()) return () => {}; if (tab.tinhNang) { ham(tab.tinhNang); return () => {}; } choQuyen.add(ham); return () => choQuyen.delete(ham); }
  function datQuyen(tinhNang) {
    if (!con()) return; tab.tinhNang = tinhNang;
    for (const ham of [...choQuyen]) { choQuyen.delete(ham); try { ham(tinhNang); } catch { /* hộp vừa đóng */ } }
  }
  function phan(ten, doc, ve, ...viec) {
    const tieuDe = h('h2', {}, ten), thanh = h('div', { class: 'ht-dau' }, tieuDe, ...viec);
    thanh.hidden = !ten && !viec.length;
    const trangThai = h('div', { class: 'ht-trang-thai' }), than = h('div', { class: 'ht-than' });
    const the = themPhan(h('section', { class: 'the ht-phan' }, thanh, trangThai, than));
    let luot = 0, dungCho = null, daVe = false;
    function an() { luot++; dungCho?.(); dungCho = null; the.removeAttribute('aria-busy'); trangThai.replaceChildren(); xoaNoiDung(than); than.replaceChildren(); anPhan(the); }
    async function tai() {
      if (!con()) return; const lan = ++luot; dungCho?.();
      the.hidden = false; capNhatRong(); the.setAttribute('aria-busy', 'true');
      for (const el of viec) if (el instanceof Element && !daVe) el.hidden = true;
      const choHien = dangCho(tab, trangThai, 'Đang tải', () => {
        if (lan !== luot) return; luot++; dungCho = null; the.removeAttribute('aria-busy');
        trangThai.replaceChildren(hang(chuPhu('Đã dừng chờ.'), nut('Tải lại', tai)));
      });
      dungCho = choHien;
      try {
        const duLieu = await doc(); if (!con() || lan !== luot) return;
        const noiDung = ve(duLieu, tai); if (!con() || lan !== luot) return;
        choHien(); trangThai.replaceChildren();
        if (noiDung === null || noiDung === false) { an(); return; }
        if (noiDung instanceof Node && than.firstChild !== noiDung) than.replaceChildren(noiDung);
        daVe = true; for (const el of viec) if (el instanceof Element) el.hidden = false;
      } catch (e) {
        if (!con() || lan !== luot) return; choHien();
        if (mo404(e)) { an(); return; } trangThai.replaceChildren(baoLoi(e, tai));
      } finally { choHien(); if (lan === luot) { the.removeAttribute('aria-busy'); dungCho = null; } }
    }
    tai.goc = the; tai.than = than; tai.dau = thanh; tai.tieuDe = tieuDe; tai.an = an;
    tai.huyLuot = () => { luot++; dungCho?.(); dungCho = null; trangThai.replaceChildren(); the.removeAttribute('aria-busy'); };
    khiDon(tai.huyLuot); void tai(); return tai;
  }
  function don() {
    if (daDon) return; daDon = true;
    for (const p of [...cacHop].reverse()) { try { xoaNoiDung(p.phanTu); p.dong(); } catch { /* vừa đóng */ } }
    cacHop.clear();
    for (const ham of [...donDep].reverse()) { try { ham(); } catch { /* dọn tiếp */ } }
    donDep.clear(); choQuyen.clear(); vungCuaTab.delete(goc); xoaNoiDung(goc); cacPhan.clear(); goc.remove();
  }
  const tab = { goc, con, khiDon, don, moHop, xacNhan, phan, themPhan, anPhan, capNhatRong, khiCoQuyen, datQuyen, toi: nguCanh?.toi || null, tinhNang: null, batHaiLop: null };
  vungCuaTab.set(goc, { tab, than: null });
  return tab;
}
export function dangCho(tab, vung, chu, khiDung, tuyChon = {}) {
  const luc = Date.now(), thongBao = cho(`${chu}…`);
  const tienDo = h('progress', { class: 'ht-tien-do', 'aria-label': chu });
  const dong = h('div', { class: 'ht-dang-cho' }, h('div', { class: 'ht-dang-cho-chu' }, thongBao, tienDo));
  let ketThuc = false, boDon = () => {};
  const hen = window.setInterval(() => {
    if (!tab.con() || ketThuc) { dung(); return; }
    thongBao.textContent = `${chu}… đã ${Math.floor((Date.now() - luc) / 1000)} giây`;
  }, 1000);
  function dung() { if (ketThuc) return; ketThuc = true; window.clearInterval(hen); dong.remove(); boDon(); }
  if (typeof khiDung === 'function') {
    dong.append(nut(tuyChon.nhanDung || 'Dừng', async () => {
      if (ketThuc || !tab.con()) return;
      if (tuyChon.hoiDung) {
        const dongY = await tab.xacNhan({ ten: 'Dừng chờ kết quả?', chu: tuyChon.chuDung || 'Máy chủ có thể vẫn đang xử lý. Dừng chờ không huỷ yêu cầu đã gửi.', nut: 'Dừng chờ', nguyHiem: true });
        if (!dongY || ketThuc || !tab.con()) return;
      }
      dung(); khiDung();
    }, '', { 'data-ht-tu-cho': '' }));
  }
  vung.replaceChildren(dong); boDon = tab.khiDon(dung);
  return dung;
}
export function voiTaiKhoan(tab, khiCo) {
  if (tab.toi?.vai) { khiCo(tab.toi); return; }
  tab.phan('', async () => {
    const toi = await K.napToi(); if (!tab.con()) return null;
    if (!toi) { K.chuyenDangNhap(); return null; } return toi;
  }, (toi) => { if (toi && tab.con()) { tab.toi = toi; khiCo(toi); } return null; });
}
export function taiQuyen(tab, khiCo) {
  return tab.phan('', async () => {
    const tn = await K.taiTinhNang();
    if (!tn || typeof tn !== 'object') throw loi('Không đọc được danh sách tính năng.');
    return tn;
  }, (tn) => { tab.datQuyen(tn); khiCo?.(tn); return null; });
}
export function nutCanQuyen(tab, chu, bam, lop = '', thuocTinh = {}) {
  const el = nut(chu, (e, b) => { if (!tab.tinhNang) { toast('Hãy chờ tải xong danh sách quyền.'); return; } return bam(e, b); }, lop, thuocTinh);
  if (!tab.tinhNang) {
    el.disabled = true; el.setAttribute('aria-busy', 'true'); el.title = 'Đang tải danh sách quyền';
    el.boChoQuyen = tab.khiCoQuyen(() => { el.disabled = false; el.removeAttribute('aria-busy'); el.removeAttribute('title'); });
  }
  return el;
}
export function danhSach({ ma, ten, khoa, tim, ve, rong, nutRong, dau, loc }) {
  const oTim = h('input', { type: 'search', class: 'ht-tim', placeholder: `Tìm ${ten}`, 'aria-label': `Tìm ${ten}`, 'data-o-tim': ma, autocomplete: 'off', hidden: true });
  const thanh = hang(oTim, dau), dsEl = h('div', { class: 'ht-danh-sach' }), khongCo = h('div', { class: 'ht-rong' });
  let ds = [], gioiHan = 60; const dangVe = new Map();
  const them = nut('Xem thêm', () => { gioiHan += 60; capNhat(); });
  const chan = h('div', { class: 'ht-xem-them' }, them), goc = cot(thanh, dsEl, khongCo, chan);
  function dichTrongDong(el) { if (!el) return null; return el.matches('button:not(:disabled),a[href]') ? el : el.querySelector('button:not(:disabled),input:not(:disabled),a[href]'); }
  function capNhat() {
    const tu = khongDau(oTim.value.trim());
    const daLoc = ds.filter((m) => (!loc || loc(m)) && (!tu || khongDau(tim(m)).includes(tu)));
    const hien = daLoc.slice(0, gioiHan);
    oTim.hidden = ds.length <= 8 && !oTim.value; thanh.hidden = oTim.hidden && (!dau || !ds.length);
    chan.hidden = daLoc.length <= gioiHan;
    if (!chan.hidden) them.textContent = `Xem thêm (${daLoc.length - hien.length})`;
    const con = new Set(hien.map((m, i) => String(khoa(m, i))));
    for (const [id, muc] of dangVe) if (!con.has(id)) { muc.el.remove(); dangVe.delete(id); }
    for (let i = 0; i < hien.length; i++) {
      const muc = hien[i], id = String(khoa(muc, i)), dauVet = JSON.stringify(muc);
      let cu = dangVe.get(id);
      if (!cu || cu.dauVet !== dauVet) {
        const el = ve(muc, i);
        if (cu) { const trongTam = cu.el.contains(document.activeElement); cu.el.replaceWith(el); if (trongTam) dichTrongDong(el)?.focus({ preventScroll: true }); }
        cu = { el, dauVet }; dangVe.set(id, cu);
      }
      if (dsEl.children[i] !== cu.el) dsEl.insertBefore(cu.el, dsEl.children[i] || null);
    }
    khongCo.hidden = hien.length > 0;
    if (!hien.length) {
      const dangLoc = Boolean(tu) || ds.length > 0;
      khongCo.replaceChildren(trong(dangLoc ? 'Không tìm thấy mục phù hợp.' : rong,
        tu ? nut('Xoá tìm kiếm', () => { oTim.value = ''; oTim.dispatchEvent(new Event('input', { bubbles: true })); if (!oTim.hidden) oTim.focus({ preventScroll: true }); })
          : !dangLoc ? nutRong?.() : null));
    } else khongCo.replaceChildren();
  }
  function locLai() { gioiHan = 60; capNhat(); }
  oTim.addEventListener('input', locLai); oTim.addEventListener('change', capNhat);
  function dat(moi) { ds = kiemDanhSach(moi); capNhat(); return goc; }
  function bo(id, duPhong = null, chuyenTieuDiem = false) {
    const maDong = String(id), dong = dangVe.get(maDong)?.el, viTri = dong ? [...dsEl.children].indexOf(dong) : -1;
    const keTiep = dichTrongDong(dong?.nextElementSibling), truoc = dichTrongDong(dong?.previousElementSibling);
    const canChuyen = chuyenTieuDiem || Boolean(dong?.contains(document.activeElement));
    ds = ds.filter((m, i) => String(khoa(m, i)) !== maDong); capNhat();
    if (!canChuyen || !goc.isConnected) return;
    const dich = [keTiep, truoc, viTri >= 0 ? dichTrongDong(dsEl.children[viTri]) : null, duPhong, !oTim.hidden ? oTim : null, dichTrongDong(dsEl.firstElementChild), khongCo.querySelector('button:not(:disabled)')]
      .find((el) => el?.isConnected && !el.disabled && !el.closest('[hidden]'));
    if (dich && !document.querySelector('dialog[open]')) dich.focus({ preventScroll: true });
  }
  function lamMoi() { for (const muc of dangVe.values()) muc.dauVet = null; capNhat(); }
  return { goc, dat, bo, capNhat, locLai, lamMoi, oTim, dsEl };
}
export function chonQuyen({ ten = 'Quyền được cấp', ds = [], daChon = [], tatCa = false, tinhNang }) {
  const ma = [...new Set([...ds, ...daChon])].filter((v) => typeof v === 'string' && v && v !== '*');
  const cacO = new Map(), daCo = new Set(daChon), hop = h('div', { class: 'ht-quyen ht-cot' });
  let oTatCa = null, gioiHan = 60;
  const oTim = h('input', { type: 'search', class: 'ht-tim', placeholder: 'Tìm quyền', 'aria-label': 'Tìm quyền', autocomplete: 'off', hidden: ma.length <= 8 });
  const thongBao = h('div', { class: 'ht-chu-phu', role: 'status' }), vung = h('div', { class: 'ht-cot' });
  function baoLuaChon() {
    if (oTatCa?.checked) { thongBao.textContent = 'Đã chọn tất cả quyền.'; return; }
    const so = [...cacO.values()].filter((m) => m.o.checked).length;
    thongBao.textContent = so ? `Đã chọn ${so} quyền.` : 'Hãy chọn ít nhất một quyền.';
  }
  if (tatCa) {
    const dong = oTich({ nhan: 'Tất cả quyền', gt: daCo.has('*') });
    oTatCa = dong.querySelector('input[type="checkbox"]');
    oTatCa?.addEventListener('change', () => { if (oTatCa.checked) for (const { o } of cacO.values()) o.checked = false; baoLuaChon(); });
    hop.append(dong);
  }
  for (const m of ma) {
    const nhan = nhanQuyen(m, tinhNang), dong = oTich({ nhan, gt: daCo.has(m) && !oTatCa?.checked });
    const o = dong.querySelector('input[type="checkbox"]'); if (!o) continue;
    o.addEventListener('change', () => { if (o.checked && oTatCa) oTatCa.checked = false; baoLuaChon(); });
    cacO.set(m, { dong, o, tim: khongDau(`${nhan} ${m}`) });
  }
  const xemThem = nut('Xem thêm', () => { gioiHan += 60; veQuyen(); });
  function veQuyen() {
    const tu = khongDau(oTim.value.trim()), loc = [...cacO.values()].filter((m) => !tu || m.tim.includes(tu));
    const muc = loc.slice(0, gioiHan).map((m) => m.dong);
    if (muc.length) { const nhom = nhomTich([{ ten, muc }]); for (const b of nhom.querySelectorAll('button')) b.type = 'button'; vung.replaceChildren(nhom); }
    else vung.replaceChildren(chuPhu(tu ? 'Không tìm thấy quyền phù hợp.' : 'Không có quyền để chọn.'));
    xemThem.hidden = loc.length <= gioiHan;
    if (!xemThem.hidden) xemThem.textContent = `Xem thêm (${loc.length - gioiHan})`;
  }
  oTim.addEventListener('input', () => { gioiHan = 60; veQuyen(); });
  oTim.addEventListener('keydown', (e) => { if (e.key === 'Enter' && !e.isComposing) { e.preventDefault(); veQuyen(); } });
  hop.append(oTim, vung, xemThem, thongBao); veQuyen(); baoLuaChon();
  return { goc: hop, lay: () => oTatCa?.checked ? ['*'] : [...cacO].filter(([, m]) => m.o.checked).map(([m]) => m) };
}
export function giuHopMotLan(tab, p, noiDung) {
  if (!tab.con() || !p?.dangHien()) return () => {};
  const khung = noiDung.closest('dialog') || p.phanTu.closest('dialog') || p.phanTu;
  let daBo = false, boDon = () => {};
  function dungHop(e) {
    if (daBo || !tab.con() || !p.dangHien() || !(e.target instanceof Element)) return false;
    const hopKhac = e.target.closest('dialog');
    if (hopKhac && hopKhac !== khung) return false;
    return khung === e.target || khung.contains(e.target);
  }
  function chan(e) {
    if (!dungHop(e)) return;
    if (e.type === 'keydown' && e.key !== 'Escape') return;
    if (['click', 'pointerdown', 'pointerup', 'mousedown', 'mouseup'].includes(e.type) && noiDung.contains(e.target)) return;
    e.preventDefault(); e.stopImmediatePropagation();
    if (['click', 'keydown', 'cancel'].includes(e.type)) toast('Hãy chờ nhận kết quả. Thông tin mới chỉ được cấp một lần.');
  }
  const suKien = ['click', 'pointerdown', 'pointerup', 'mousedown', 'mouseup', 'keydown', 'cancel'];
  for (const ten of suKien) window.addEventListener(ten, chan, true);
  function bo() { if (daBo) return; daBo = true; for (const ten of suKien) window.removeEventListener(ten, chan, true); boDon(); }
  boDon = tab.khiDon(bo); p.khiRa(bo);
  return bo;
}
let soBieuMau = 0;
export function bieuMau(tab, { ten, phu, than, nhan, gui, cha, nguyHiem = false, khiRa, maLenh = '', motLan = false }) {
  if (!tab.con()) return null;
  const id = `ht-bieu-mau-${++soBieuMau}`;
  const loiGui = h('div', { class: 'ht-loi-gui' }), vungCho = h('div', { class: 'ht-trang-thai', role: 'status' });
  const ruot = h('div', { class: 'ht-cot' }, ...(Array.isArray(than) ? than : [than]));
  for (const b of ruot.querySelectorAll('button')) b.type = 'button';
  const form = h('form', { id, class: 'ht-cot ht-bieu-mau', autocomplete: 'off', novalidate: true }, ruot, loiGui, vungCho);
  boSungTenDangNhap(form, tab.toi);
  const guiNut = h('button', { type: 'submit', class: nguyHiem ? 'nut nut-nguy-dam' : 'nut nut-chinh' }, nhan);
  guiNut.setAttribute('form', id);
  const p = tab.moHop({ ten, phu, than: form, chan: guiNut }, cha); if (!p) return null;
  let luot = 0, ban = false, daDong = false, ketThucCho = null, boGiuHop = null;
  function datBan(gt) {
    ban = gt; guiNut.disabled = gt; ruot.inert = gt;
    if (gt) { form.setAttribute('aria-busy', 'true'); guiNut.setAttribute('aria-busy', 'true'); }
    else { form.removeAttribute('aria-busy'); guiNut.removeAttribute('aria-busy'); }
  }
  function hienLoi(chu) {
    const bao = h('div', { class: 'chu-loi', role: 'alert', tabindex: '-1' }, chu);
    loiGui.replaceChildren(bao); bao.focus({ preventScroll: true }); bao.scrollIntoView({ block: 'nearest' });
  }
  async function guiBieuMau(e) {
    e.preventDefault();
    if ((e.submitter && e.submitter !== guiNut) || ban || daDong || !tab.con() || !p.dangHien()) return;
    if (dangGui(maLenh)) { hienLoi('Yêu cầu trước vẫn đang được xử lý. Hãy chờ kết quả.'); return; }
    const lan = ++luot, con = () => tab.con() && !daDong && lan === luot && p.dangHien();
    loiGui.replaceChildren(); vungCho.replaceChildren(); datBan(true);
    if (motLan) boGiuHop = giuHopMotLan(tab, p, form);
    ketThucCho = dangCho(tab, vungCho, 'Đang gửi', () => {
      if (!con()) return;
      vungCho.replaceChildren(chuPhu(motLan ? 'Đã dừng đếm thời gian. Hộp sẽ nhận kết quả khi máy chủ trả lời. Chưa thể gửi lại.' : 'Đã dừng chờ. Chưa thể gửi lại khi yêu cầu trước chưa kết thúc.'));
    }, { nhanDung: 'Dừng chờ', hoiDung: true, chuDung: motLan ? 'Yêu cầu đã gửi vẫn có thể hoàn thành. Hộp sẽ được giữ mở để bạn nhận thông tin chỉ cấp một lần.' : 'Máy chủ có thể vẫn đang xử lý. Dừng chờ không huỷ yêu cầu đã gửi.' });
    try { await voiKhoa(maLenh, () => gui(p, con)); }
    catch (err) { if (con() && err?.name !== 'AbortError') hienLoi(err?.message || 'Không gửi được. Vui lòng thử lại.'); }
    finally {
      if (lan === luot) {
        ketThucCho?.(); ketThucCho = null; boGiuHop?.(); boGiuHop = null;
        if (!daDong && tab.con()) { vungCho.replaceChildren(); datBan(false); }
      }
    }
  }
  form.addEventListener('submit', guiBieuMau);
  p.khiRa(() => { daDong = true; luot++; ketThucCho?.(); ketThucCho = null; boGiuHop?.(); boGiuHop = null; form.removeEventListener('submit', guiBieuMau); xoaNoiDung(form); khiRa?.(); });
  return p;
}
export function hienBiMat(tab, { ten, giaTri, phu, truoc, sau, cauHinh, cha }) {
  if (!tab.con()) return null;
  if (typeof giaTri !== 'string' || !giaTri) throw loi('Máy chủ không trả về thông tin cần chép.');
  const noiDung = h('div', { class: 'ht-bi-mat', tabindex: '0' }, giaTri); giaTri = '';
  async function chep(kemCauHinh) {
    if (!tab.con() || !p?.dangHien()) return;
    try {
      if (!navigator.clipboard?.writeText) throw loi('Không dùng được bộ nhớ tạm.');
      const chu = kemCauHinh && cauHinh ? cauHinh(noiDung.textContent) : noiDung.textContent;
      if (!chu) return;
      await navigator.clipboard.writeText(chu);
      if (tab.con() && p.dangHien()) toast('Đã chép.');
    } catch {
      if (!tab.con() || !p.dangHien()) return;
      const chon = window.getSelection(), vung = document.createRange();
      vung.selectNodeContents(noiDung); chon?.removeAllRanges(); chon?.addRange(vung);
      toast('Hãy chép phần đã chọn bằng tay.');
    }
  }
  const than = cot(chuPhu(phu || 'Chỉ hiện một lần. Hãy chép ngay trước khi đóng.'), truoc, noiDung, sau, cauHinh ? nut('Chép cả cấu hình', () => chep(true)) : null);
  const p = tab.moHop({ ten, than, chan: nut('Chép', () => chep(false), 'nut-chinh') }, cha);
  if (!p) { noiDung.textContent = ''; return null; }
  p.khiRa(() => { noiDung.textContent = ''; cauHinh = null; });
  return p;
}
export function hienKhoa(tab, ten, giaTri, phamVi, them) {
  const diaChi = new URL('v1', document.baseURI).href;
  return hienBiMat(tab, { ten, giaTri, truoc: cot(dongThongTin('Địa chỉ trên máy này', diaChi), dongThongTin('Quyền', chuQuyen(phamVi, tab.tinhNang)), them), cauHinh: (khoa) => `Base URL: ${diaChi}\nAPI Key: ${khoa}` });
}
export function chiTietKhoa(k, tinhNang, laKhach = false) {
  const thongTin = cot(
    dongThongTin('Mã khoá', k.id),
    dongThongTin('Trạng thái', k.bat === true ? 'Đang bật' : k.bat === false ? 'Đã tắt' : ''),
    dongThongTin('Quyền đã cấp', chuQuyen(k.pham_vi, tinhNang)),
    laKhach && Array.isArray(k.pham_vi_hieu_luc) ? dongThongTin('Quyền đang có hiệu lực', chuQuyen(k.pham_vi_hieu_luc, tinhNang) || 'Không có') : null,
    dongThongTin('Chủ khoá', k.chu_id), dongThongTin('Ngày tạo', ngayGio(k.tao_luc)),
    dongThongTin('Dùng lần cuối', ngayGio(k.dung_cuoi)),
    Number.isInteger(k.so_luot) ? dongThongTin('Số lượt dùng', k.so_luot) : null,
    dongThongTin('Vân tay', k.van_tay),
    laKhach ? dongThongTin('Hạn dùng', k.het_han ? ngayGio(k.het_han) : 'Không đặt hạn') : null,
    k.co_khoa_cu ? dongThongTin('Khoá cũ dùng đến', ngayGio(k.cu_het_han)) : null);
  thongTin.classList.add('ht-chi-tiet'); return thongTin;
}
export function hangCoMenu({ ten, phu, nhan, bam, phai }) {
  return hangMuc({ ten, phu, phai: h('span', { class: 'ht-viec-dong' }, phai, nutThem(nhan || `Tuỳ chọn cho ${ten}`, bam)) });
}
export function dongKhoa(k, tinhNang, bam) {
  const ten = k.nhan || k.id, hieuLuc = Array.isArray(k.pham_vi_hieu_luc) && !k.pham_vi_hieu_luc.length;
  return hangCoMenu({ ten, phu: noiChu(k.bat === true ? 'Đang bật' : k.bat === false ? 'Đã tắt' : '', hieuLuc && k.bat ? 'Chưa có quyền hiệu lực' : '', chuQuyen(k.pham_vi, tinhNang), k.het_han ? `Hạn: ${ngayGio(k.het_han)}` : '', Number.isInteger(k.so_luot) ? `${k.so_luot} lượt` : ''), nhan: `Quản lý khoá ${ten}`, bam });
}
