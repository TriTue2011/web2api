// Hàm dùng chung cho ba tab: Nhật ký, Kết nối, Tài nguyên.
import { h as hGoc, popup, hoi, toast, baoLoi, trong, mo404 } from '../bo-phan.js';

export { popup, hoi, toast, baoLoi, trong, mo404 };

// h gốc in cả con null/undefined thành chữ «null»/«undefined» trên màn.
// Bọc lại: bỏ con rỗng (kể cả trong mảng lồng), bỏ thuộc tính rỗng,
// số 0 vẫn giữ. Mọi chỗ gọi h(...) trong ba tab đều qua đây.
function locCon(con, ra) {
  for (const c of con) {
    if (c === null || c === undefined || c === false) continue;
    if (Array.isArray(c)) { locCon(c, ra); continue; }
    ra.push(c);
  }
  return ra;
}
export function h(the, thuocTinh, ...con) {
  const tt = {};
  if (thuocTinh && typeof thuocTinh === 'object' && !(thuocTinh instanceof Node)) {
    for (const [k, v] of Object.entries(thuocTinh)) {
      if (v !== null && v !== undefined && v !== false) tt[k] = v;
    }
  } else if (thuocTinh !== null && thuocTinh !== undefined && thuocTinh !== false) {
    con.unshift(thuocTinh);
  }
  return hGoc(the, tt, ...locCon(con, []));
}

// Gọi API, trả thẳng phần dữ liệu. Lỗi để nơi gọi hiện đúng chỗ.
export async function goi(duong, method = 'GET', json = null) {
  const tuyChon = { method };
  if (json !== null) tuyChon.json = json;
  const r = await window.Khung.goi(duong, tuyChon);
  return r ? r.j : null;
}

// Theo dõi việc rời tab: sau mỗi lần chờ phải hỏi conSong() trước khi vẽ hay báo.
export function theoDoi(nguCanh) {
  let song = true;
  let luot = 0;
  return {
    conSong() {
      const t = nguCanh && nguCanh.tinHieuHuy;
      return song && !(t && (t.huy === true || t.aborted === true));
    },
    luotMoi() { return ++luot; },
    dungLuot(n) { return song && n === luot; },
    dung() { song = false; luot++; }
  };
}

// Hiện lỗi vào đúng một vùng: 404/501 thì ẩn vùng, lỗi khác có nút Thử lại.
export function hienLoi(vung, e, thuLai) {
  vung.replaceChildren();
  if (typeof mo404 === 'function' && mo404(e)) {
    vung.hidden = true;
    return true;
  }
  vung.hidden = false;
  vung.append(baoLoi(e, thuLai));
  return false;
}

// Mọi vùng đều ẩn vì 404/501 thì hiện một câu ngắn, không để trang trắng.
export function neuTrongHet(cacVung, choTrong) {
  const het = cacVung.every((v) => v.hidden);
  choTrong.hidden = !het;
  if (het && !choTrong.children.length) {
    choTrong.append(trong('Chưa có gì ở đây.'));
  }
  return het;
}

export function chu(v) {
  return v === null || v === undefined ? '' : String(v);
}

export function so(v, le = 1) {
  return typeof v === 'number' && Number.isFinite(v)
    ? v.toLocaleString('vi-VN', { maximumFractionDigits: le })
    : null;
}

export function dungLuong(byte) {
  if (typeof byte !== 'number' || !Number.isFinite(byte)) return null;
  const donVi = ['B', 'KB', 'MB', 'GB', 'TB'];
  let n = byte, i = 0;
  while (Math.abs(n) >= 1024 && i < donVi.length - 1) { n /= 1024; i++; }
  return so(n, i === 0 ? 0 : 1) + ' ' + donVi[i];
}

export function gio(iso) {
  if (typeof iso !== 'string' || !iso) return '';
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? iso : d.toLocaleString('vi-VN');
}

// Một dòng thông tin: nhãn trái, giá trị phải, trên một hàng.
export function dong(nhan, giaTri) {
  if (giaTri === null || giaTri === undefined || giaTri === '') return null;
  if (!nhan) return null;
  return h('div', { class: 'ht-dong' },
    h('span', { class: 'ht-nhan' }, nhan),
    h('span', { class: 'ht-gia-tri' }, chu(giaTri)));
}

// Khối mã có nút Chép.
export function khoiMa(noiDung) {
  if (typeof noiDung !== 'string' || !noiDung) return null;
  const nut = h('button', { type: 'button', class: 'ht-nut-phu' }, 'Chép');
  nut.addEventListener('click', async () => {
    try { await navigator.clipboard.writeText(noiDung); toast('Đã chép'); }
    catch { toast('Không chép được, hãy chọn chữ rồi chép tay'); }
  });
  return h('div', { class: 'ht-ma' }, h('pre', {}, noiDung), nut);
}

export function nutChinh(chuNut, khiBam) {
  const b = h('button', { type: 'button', class: 'ht-nut-chinh' }, chuNut);
  b.addEventListener('click', () => khiBam(b));
  return b;
}

export function nutPhu(chuNut, khiBam) {
  const b = h('button', { type: 'button', class: 'ht-nut-phu' }, chuNut);
  b.addEventListener('click', () => khiBam(b));
  return b;
}

// Khoá nút trong lúc gửi, xong mở lại.
export async function khoaNut(nut, viec) {
  if (nut.disabled) return;
  nut.disabled = true;
  try { await viec(); } finally { nut.disabled = false; }
}
