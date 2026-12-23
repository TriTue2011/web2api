// Trang Camera nhà (module camera) — JS thuần, chống XSS bằng textContent/createElement.
// Bố cục theo khuôn vnc-xa: không gán HTML thô, không chèn chuỗi thành thẻ.
'use strict';
(() => {
  const MODULE = 'cameranha';
  const GOC = new URL('../../', location.href);
  const $ = (id) => document.getElementById(id);
  if (window.top !== window) document.documentElement.classList.add('trong-khung');

  let csrfToken = '';
  let dsCam = [];

  function the(ten, lop, chu) {
    const e = document.createElement(ten);
    if (lop) e.className = lop;
    if (chu !== undefined) e.textContent = chu;
    return e;
  }
  function thongBao(chu, loai) {
    const o = $('thong-bao'); o.className = 'bao' + (loai ? ' bao-' + loai : '');
    o.textContent = chu || ''; o.hidden = !chu;
  }
  function baoLoi(chu) { const o = $('loi'); o.textContent = chu || ''; o.hidden = !chu; }

  async function layCsrf() {
    if (csrfToken) return csrfToken;
    try {
      const r = await fetch(new URL('api/toi', GOC), { credentials: 'same-origin', cache: 'no-store' });
      if (r.ok) { const j = await r.json(); if (j && j.csrf) { csrfToken = j.csrf; return csrfToken; } }
    } catch (e) {}
    return '';
  }

  async function goi(duong, than) {
    const method = than === undefined ? 'GET' : 'POST';
    const hd = {};
    if (['POST', 'PUT', 'PATCH', 'DELETE'].includes(method)) {
      hd['Content-Type'] = 'application/json';
      const csrf = await layCsrf();
      if (csrf) hd['X-CSRF-Token'] = csrf;
    }
    const r = await fetch(new URL(duong, GOC), {
      method, headers: hd, credentials: 'same-origin',
      body: than === undefined ? undefined : JSON.stringify(than),
      cache: 'no-store',
    });
    let j = null;
    try { j = await r.json(); } catch (e) {}
    if (!r.ok) {
      const l = (j && j.error) || {};
      throw new Error(String(l.message || (j && j.loi) || ('Lỗi ' + r.status)).slice(0, 300));
    }
    return j;
  }

  const coHanhDong = (cam, ten) => (cam.tinh_nang || []).some((t) => t && (t.hanh_dong || t.ten) === ten);

  async function hanhDong(idTT, tenHD) {
    const kq = await goi('api/thiet-bi/' + encodeURIComponent(idTT) + '/hanh-dong', { hanh_dong: tenHD, tham_so: {} });
    return kq || {};
  }

  async function taiDanhSach() {
    baoLoi('');
    dsCam = [];
    try {
      const kq = await goi('api/thiet-bi?module=' + encodeURIComponent(MODULE));
      dsCam = ((kq && kq.thuc_the) || []).filter((e) => String(e.loai || '') === 'camera');
    } catch (e) {
      baoLoi('Không tải được danh sách camera: ' + e.message);
      return;
    }
    const vung = $('ds-cam');
    vung.replaceChildren();
    if (!dsCam.length) {
      vung.appendChild(the('p', 'phu', 'Chưa có camera nào (module chưa được cấu hình).'));
    }
    for (const cam of dsCam) {
      vung.appendChild(veTheCam(cam));
    }
    taiCanhBao();
  }

  function veTheCam(cam) {
    const hop = the('article', 'the-cam');
    hop.appendChild(the('h3', '', cam.ten || cam.id));
    if (cam.cho_xac_nhan) {
      // Hộp xác nhận (và nhập lại mật khẩu) chỉ có ở trang Nhà.
      const p = the('p', 'phu nho', 'Camera mới, cần quản trị xác nhận một lần trước khi dùng. ');
      const lk = the('a', '', 'Mở trang Nhà để xác nhận');
      lk.href = '../../Nha.dc.html#' + MODULE;
      lk.target = '_top';
      p.appendChild(lk);
      hop.appendChild(p);
      return hop;
    }
    if (!coHanhDong(cam, 'chup')) {
      hop.appendChild(the('p', 'phu nho', 'Chưa cho phép lấy ảnh. Bật «Cho phép tác nhân lấy ảnh cho AI» trong cấu hình module Camera nhà để chụp.'));
      return hop;
    }
    const hang = the('div', 'hang-nut');
    const nutChup = the('button', 'nut nut-nho', 'Chụp');
    nutChup.type = 'button';
    nutChup.addEventListener('click', () => chup(cam, hop, nutChup));
    hang.appendChild(nutChup);
    hop.appendChild(hang);
    const anh = the('img');
    anh.alt = 'Khung ảnh của ' + (cam.ten || cam.id);
    anh.hidden = true;
    hop.appendChild(anh);
    const phu = the('p', 'phu nho');
    hop.appendChild(phu);
    return hop;
  }

  async function chup(cam, hop, nut) {
    const anh = hop.querySelector('img');
    const phu = hop.querySelector('p.phu');
    thongBao('');
    nut.disabled = true;
    nut.textContent = 'Đang chụp…';
    try {
      const kq = await hanhDong(cam.id, 'chup');
      const tt = kq.trang_thai_moi || {};
      if (!tt.anh_base64) throw new Error(kq.cho_phe_duyet ? 'đang chờ quản trị duyệt' : 'không có ảnh');
      anh.src = 'data:image/jpeg;base64,' + tt.anh_base64;
      anh.hidden = false;
      phu.textContent = 'Chụp xong' + (Array.isArray(tt.kich_thuoc) ? ' — ' + tt.kich_thuoc.join('×') + ' px' : '');
    } catch (e) {
      thongBao('Chụp không được: ' + e.message, 'loi');
    }
    nut.disabled = false;
    nut.textContent = 'Chụp';
  }

  async function taiCanhBao() {
    const vung = $('ds-canh-bao');
    vung.replaceChildren();
    const dung = dsCam.filter((c) => !c.cho_xac_nhan);
    if (!dung.length) { vung.appendChild(the('p', 'phu', 'Chưa có camera nào dùng được.')); return; }
    // Mỗi camera chỉ trả cảnh báo của mình; bản Python trả chung nên bỏ mục trùng.
    const gom = new Map();
    let loi = '';
    for (const kq of await Promise.allSettled(dung.map((c) => hanhDong(c.id, 'canh_bao_moi_nhat')))) {
      if (kq.status === 'rejected') { loi = 'Không tải được cảnh báo của một vài camera.'; continue; }
      for (const cb of kq.value.canh_bao || []) gom.set([cb.id, cb.luc, cb.camera].join('|'), cb);
    }
    const ds = [...gom.values()].sort((a, b) => String(b.luc).localeCompare(String(a.luc)));
    if (loi || !ds.length) vung.appendChild(the('p', 'phu', loi || 'Chưa có cảnh báo nào.'));
    if (!ds.length) return;
    const ul = the('ul', 'ds-cb');
    for (const cb of ds) {
      const luc = new Date(cb.luc);
      ul.appendChild(the('li', '', [isNaN(luc) ? '' : luc.toLocaleString('vi-VN'), cb.loai || 'chuyển động', cb.camera].filter(Boolean).join(' · ')));
    }
    vung.appendChild(ul);
  }

  $('lam-moi').addEventListener('click', taiDanhSach);
  document.addEventListener('DOMContentLoaded', taiDanhSach);
})();
