// Dùng chung cho Hạn mức, Combo, AI trong nhà và Riêng tư.
import {
  h, popup, hoi, toast, cho, baoLoi, mo404, trong,
} from '../bo-phan.js';

export async function goi(duong, method = 'GET', json) {
  const thamSo = { method };
  if (json !== undefined) thamSo.json = json;

  const { ma, j } = await window.Khung.goi(duong, thamSo);
  if (Number(ma) >= 400) {
    const loi = new Error(
      window.Khung.thongDiep(j, ma) || 'Không thực hiện được yêu cầu.',
    );
    loi.ma = Number(ma);
    loi.code = j?.error?.code || j?.ma_loi || j?.ma;
    throw loi;
  }
  return j;
}

export function duongMay(id) {
  if (typeof id !== 'string' || !id || id === '.' || id === '..'
    || /[\/\\\u0000-\u001f]/u.test(id)) {
    throw new Error('Mã máy không hợp lệ.');
  }
  return `api/modules/${encodeURIComponent(id)}`;
}

export function boDau(chu) {
  return window.Khung.boDau(String(chu ?? '').toLocaleLowerCase('vi')).trim();
}

export function nut(chu, bam, lop = '', thuocTinh = {}) {
  const el = h('button', {
    type: 'button',
    class: `nut ${lop}`.trim(),
    ...thuocTinh,
  }, chu);

  el.addEventListener('click', async (e) => {
    if (el.disabled) return;
    try {
      await bam(e);
    } catch (loi) {
      if (el.isConnected && loi?.name !== 'AbortError') {
        toast(loi?.message || 'Không thực hiện được. Vui lòng thử lại.');
      }
    }
  });
  return el;
}

export function truong(nhan, o, phu) {
  return h('label', { class: 'ai-p2-truong' },
    h('span', { class: 'nhan-o' }, nhan),
    o,
    phu ? h('span', { class: 'chu-phu' }, phu) : null);
}

export function oNhap(gt = '', thuocTinh = {}) {
  const o = h('input', {
    class: 'o-nhap',
    autocomplete: 'off',
    spellcheck: 'false',
    ...thuocTinh,
  });
  o.value = String(gt ?? '');
  return o;
}

export function chuPhu(chu) {
  return h('span', { class: 'chu-phu' }, chu);
}

export function loiNhap(o, chu) {
  o.setCustomValidity(chu);
  o.reportValidity();
  o.focus();
  o.addEventListener('input', () => o.setCustomValidity(''), { once: true });
  return false;
}

export function kiemMang(j, truong) {
  if (!Array.isArray(j?.[truong])) {
    throw new Error('Máy chủ trả về danh sách không hợp lệ.');
  }
  return j[truong];
}

// Mỗi tab và mỗi bậc hộp thoại có một vòng đời riêng.
// Đọc lại cùng một phần sẽ bỏ kết quả của lần đọc trước.
export function vongDoi(nguCanh = {}, cha = null) {
  let daDon = false;
  const viecDon = new Set();
  const luotDoc = new WeakMap();

  function con() {
    return !daDon && !nguCanh?.tinHieuHuy?.huy && (!cha || cha.con());
  }

  function them(ham) {
    if (typeof ham !== 'function') return () => {};
    if (daDon) {
      try { ham(); } catch {
        // Phần này đã đóng.
      }
      return () => {};
    }
    viecDon.add(ham);
    return () => viecDon.delete(ham);
  }

  function don() {
    if (daDon) return;
    daDon = true;
    for (const ham of [...viecDon].reverse()) {
      try { ham(); } catch {
        // Vẫn dọn các phần còn lại.
      }
    }
    viecDon.clear();
  }

  function mo(thamSo) {
    if (!con()) return null;
    const hop = doi.hop ? doi.hop.vao(thamSo) : popup(thamSo);
    if (!hop) return null;

    const conHop = vongDoi(nguCanh, doi);
    conHop.hop = hop;
    const boDon = them(() => {
      conHop.don();
      hop.dong();
    });
    hop.khiRa(() => {
      conHop.don();
      boDon();
    });
    return conHop;
  }

  async function xacNhan(thamSo) {
    if (!con()) return false;
    const truoc = new Set(document.querySelectorAll('dialog[open]'));
    const ketQua = hoi(thamSo);
    const moi = [...document.querySelectorAll('dialog[open]')]
      .find((el) => !truoc.has(el));
    const go = them(() => {
      if (moi?.open) moi.close();
    });
    try {
      return (await ketQua) && con();
    } finally {
      go();
    }
  }

  function boDoc(vung) {
    const cu = luotDoc.get(vung);
    if (cu) cu.huy();
    luotDoc.delete(vung);
  }

  async function doc(vung, lay, nhan, tuyChon = {}) {
    if (!con()) return;
    boDoc(vung);

    let daHuy = false;
    let hen = 0;
    let goDon = () => {};

    const luot = {
      huy() {
        daHuy = true;
        clearInterval(hen);
        goDon();
      },
    };
    luotDoc.set(vung, luot);
    goDon = them(luot.huy);

    const dungLuot = () => con() && !daHuy && luotDoc.get(vung) === luot;
    const thuLai = () => doc(vung, lay, nhan, tuyChon);
    const batDau = performance.now();
    const dongCho = cho(tuyChon.chu || 'Đang tải…');

    vung.hidden = false;
    vung.setAttribute('aria-busy', 'true');
    vung.replaceChildren(dongCho);

    if (tuyChon.choDung) {
      const thoiGian = h('span', { class: 'chu-phu' });
      const dung = nut('Dừng', async () => {
        if (!dungLuot()) return;
        const dongY = await xacNhan({
          ten: 'Dừng chờ kết quả?',
          chu: tuyChon.hoiDung
            || 'Trang sẽ bỏ kết quả của lần này. Máy chủ có thể vẫn đang xử lý.',
          nut: 'Dừng',
          nguyHiem: true,
        });
        if (!dongY || !dungLuot()) return;
        boDoc(vung);
        vung.removeAttribute('aria-busy');
        vung.replaceChildren(
          h('div', { class: 'hang ai-p2-cho' },
            chuPhu('Đã dừng chờ kết quả.'),
            nut('Thử lại', thuLai)),
        );
        tuyChon.khiDung?.();
      });
      vung.replaceChildren(
        h('div', { class: 'hang ai-p2-cho' }, dongCho, thoiGian, dung),
      );
      hen = setInterval(() => {
        if (!dungLuot()) {
          clearInterval(hen);
          return;
        }
        const giay = Math.floor((performance.now() - batDau) / 1000);
        thoiGian.textContent = `Đã ${giay} giây`;
      }, 1000);
    }

    try {
      const j = await lay();
      if (!dungLuot()) return;
      vung.replaceChildren();
      const noiDung = nhan(j);
      if (!dungLuot()) return;
      if (noiDung instanceof Node) vung.replaceChildren(noiDung);
      else if (Array.isArray(noiDung)) vung.replaceChildren(...noiDung);
      vung.hidden = !vung.hasChildNodes();
    } catch (e) {
      if (!dungLuot()) return;
      if (mo404(e)) {
        vung.replaceChildren();
        vung.hidden = true;
        tuyChon.thieu?.(e);
      } else if (e?.name !== 'AbortError') {
        vung.hidden = false;
        vung.replaceChildren(baoLoi(e, thuLai));
        tuyChon.loi?.(e);
      }
    } finally {
      clearInterval(hen);
      goDon();
      if (dungLuot()) {
        vung.removeAttribute('aria-busy');
        luotDoc.delete(vung);
        tuyChon.xong?.();
      }
    }
  }

  const doi = { con, them, don, mo, xacNhan, doc, boDoc, hop: null };
  return doi;
}

// Giữ nguyên nút và dòng chưa đổi. Chỉ thêm những dòng cần hiển thị.
// Việc nhớ vị trí, ô tìm và bộ lọc thuộc về bộ định tuyến dùng chung.
export function danhSach({
  ma,
  nhan = 'Tìm kiếm',
  khoa,
  chu,
  veDong,
  dau = (m) => m,
  loc = () => true,
  rong = 'Chưa có gì ở đây',
  nguong = 8,
  lop = '',
} = {}) {
  let duLieu = [];
  let gioiHan = 60;
  const cacDong = new Map();

  const tim = oNhap('', {
    type: 'search',
    'aria-label': nhan,
    placeholder: nhan,
    'data-o-tim': ma,
    name: ma,
  });
  const thanh = h('div', { class: 'hang ai-p2-tim', hidden: true }, tim);
  const ds = h('div', { class: `ai-p2-ds ${lop}`.trim() });
  const khongCo = h('div', { hidden: true });
  const them = nut('Xem thêm', () => {
    const cu = ds.children.length;
    gioiHan += 60;
    ve();
    const moi = ds.children[cu];
    if (moi && them.hidden) {
      const dich = moi.matches('button,a,input,select')
        ? moi : moi.querySelector('button,a,input,select');
      dich?.focus({ preventScroll: true });
    }
  }, 'ai-p2-xem-them', { hidden: true });
  const goc = h('div', { class: 'ai-p2-danh-sach' }, thanh, ds, khongCo, them);

  function ve() {
    thanh.hidden = duLieu.length <= nguong && !tim.value;
    const tu = boDau(tim.value);
    const dung = duLieu.filter((m) => loc(m) && (!tu || boDau(chu(m)).includes(tu)));
    const hien = dung.slice(0, gioiHan);
    const can = new Set(hien.map(khoa));

    for (const [id, dong] of cacDong) {
      if (can.has(id)) continue;
      dong.el.remove();
      cacDong.delete(id);
    }

    for (const [i, m] of hien.entries()) {
      const id = khoa(m);
      const cu = cacDong.get(id);
      const dauMoi = dau(m);
      let el = cu?.el;
      if (!cu || cu.dau !== dauMoi) {
        const moi = veDong(m, el);
        if (!(moi instanceof Node)) continue;
        if (el && moi !== el) {
          const coTieuDiem = el.contains(document.activeElement);
          el.replaceWith(moi);
          if (coTieuDiem) {
            const dich = moi.matches('button,a,input,select')
              ? moi : moi.querySelector('button,a,input,select');
            dich?.focus({ preventScroll: true });
          }
        }
        el = moi;
        cacDong.set(id, { el, dau: dauMoi });
      }
      if (ds.children[i] !== el) ds.insertBefore(el, ds.children[i] || null);
    }

    them.hidden = dung.length <= gioiHan;
    khongCo.hidden = dung.length > 0;
    if (!dung.length) {
      const noiDung = duLieu.length
        ? trong('Không có mục phù hợp.')
        : typeof rong === 'function' ? rong() : trong(rong);
      khongCo.replaceChildren(noiDung);
    } else {
      khongCo.replaceChildren();
    }
  }

  function dat(moi) {
    duLieu = Array.isArray(moi) ? moi : [];
    ve();
  }

  function locLai() {
    gioiHan = 60;
    ve();
  }

  tim.addEventListener('input', locLai);
  tim.addEventListener('change', locLai);
  tim.addEventListener('search', locLai);

  return { goc, tim, thanh, ds, dat, ve, locLai };
}

// Tên hãng và tiền tố luôn lấy từ máy chủ hoặc mã model đang lưu.
export function danhBa(modules = []) {
  const theoId = new Map();
  const theoTienTo = new Map();

  for (const m of modules) {
    if (!m || typeof m.id !== 'string' || !m.id) continue;
    theoId.set(m.id, m);
    if (typeof m.tien_to === 'string' && m.tien_to) {
      theoTienTo.set(m.tien_to, m);
    }
  }

  function tim(model, id) {
    const tienTo = String(model || '').split('/')[0];
    return theoId.get(id) || theoTienTo.get(tienTo) || theoId.get(tienTo);
  }

  function ten(model, id) {
    const m = tim(model, id);
    return m?.ten || m?.id || id || String(model || '').split('/')[0] || 'AI';
  }

  return { theoId, theoTienTo, tim, ten };
}

export function chuCai(ten, moTa = '', lop = '') {
  const chu = Array.from(String(ten || '').trim())[0] || '?';
  return h('span', {
    class: `ai-p2-chu-cai ${lop}`.trim(),
    title: moTa || ten,
    'aria-label': moTa || ten,
    role: 'img',
  }, chu.toLocaleUpperCase('vi'));
}
