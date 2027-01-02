// Hàm dùng chung của trang Hệ thống.
import {
  h, popup, hoi, toast, cho, mo404, baoLoi, trong, hangMuc, oSo, oXo,
} from '../bo-phan.js';

export const K = window.Khung;

export function mang(v) {
  return Array.isArray(v) ? v : [];
}

export function chu(v) {
  return typeof v === 'string' ? v.trim() : '';
}

export function doiTuong(v) {
  return v !== null && typeof v === 'object' && !Array.isArray(v);
}

export function cacMa(v) {
  return [...new Set(mang(v).map(chu).filter(Boolean))];
}

export function maDuong(id) {
  const ma = chu(id);
  if (!ma || ma === '.' || ma === '..' || /[/\\\u0000-\u001f]/.test(ma)) {
    throw new Error('Mã không hợp lệ.');
  }
  return encodeURIComponent(ma);
}

export function duongModule(id, duoi = '') {
  return `api/modules/${maDuong(id)}${duoi ? `/${duoi}` : ''}`;
}

export function so(v, le = 2) {
  return Number.isFinite(v)
    ? v.toLocaleString('vi-VN', { maximumFractionDigits: le })
    : '';
}

export function ngayGio(v) {
  if (v === null || v === undefined || v === '') return '';
  const d = new Date(v);
  if (!Number.isFinite(d.getTime())) return '';
  return d.toLocaleString('vi-VN');
}

export function timKhongDau(v) {
  return K.boDau(String(v ?? '').trim().toLocaleLowerCase('vi'))
    .replace(/đ/g, 'd');
}

export function loiHuy() {
  return new DOMException('Đã dừng chờ.', 'AbortError');
}

export function daHuy(e) {
  return e?.name === 'AbortError';
}

export function thongDiep(e, macDinh = 'Không thực hiện được. Vui lòng thử lại.') {
  return chu(e?.message) || macDinh;
}

// Giữ phản hồi cần xác nhận. Không đưa phản hồi vào nhật ký.
export async function goi(duong, method = 'GET', json, chapNhan = []) {
  const tuyChon = { method };
  if (json !== undefined) tuyChon.json = json;
  if (chapNhan.length) tuyChon.chapNhan = chapNhan;

  const { ma, j } = await K.goi(duong, tuyChon);
  if (ma >= 400) {
    let tin = chu(j?.thong_diep) || chu(j?.loi);
    if (!tin) {
      try {
        tin = K.thongDiep(j, ma);
      } catch {
        tin = '';
      }
    }
    const e = new Error(tin || `Máy chủ trả lỗi ${ma}.`);
    e.ma = ma;
    e.code = chu(j?.ma) || chu(j?.ma_loi) || chu(j?.error?.code);
    e.j = j;
    throw e;
  }
  return j;
}

// Mỗi tab và mỗi bậc hộp thoại có vòng đời riêng.
export function phamVi(nguCanh = {}, cha = null, tayCam = null) {
  let daDong = false;
  const cacHamDon = new Set();

  const p = {
    nguCanh,
    tayCam,
    con() {
      return !daDong
        && !nguCanh?.tinHieuHuy?.huy
        && (!cha || cha.con());
    },
    hien() {
      return p.con() && (!tayCam || tayCam.dangHien());
    },
    don(ham) {
      if (typeof ham !== 'function') return () => {};
      if (!p.con()) {
        try { ham(); } catch {
          // Vẫn dọn các phần còn lại.
        }
        return () => {};
      }
      cacHamDon.add(ham);
      return () => cacHamDon.delete(ham);
    },
    huy() {
      if (daDong) return;
      daDong = true;
      for (const ham of [...cacHamDon].reverse()) {
        try { ham(); } catch {
          // Vẫn dọn các phần còn lại.
        }
      }
      cacHamDon.clear();
      boKhoiCha?.();
    },
    dong() {
      if (daDong) return;
      p.huy();
      tayCam?.dong();
    },
    hop(noiDung) {
      if (!p.hien()) return null;
      const cam = tayCam ? tayCam.vao(noiDung) : popup(noiDung);
      if (!cam) return null;
      const con = phamVi(nguCanh, p, cam);
      cam.khiRa(() => con.huy());
      return con;
    },
    hen(ham, ms) {
      if (!p.con()) return () => {};
      const ma = setTimeout(() => {
        bo();
        if (!p.con()) return;
        try {
          Promise.resolve(ham()).catch((e) => {
            if (p.hien() && !daHuy(e)) toast(thongDiep(e));
          });
        } catch (e) {
          if (p.hien() && !daHuy(e)) toast(thongDiep(e));
        }
      }, ms);
      const bo = p.don(() => clearTimeout(ma));
      return () => {
        clearTimeout(ma);
        bo();
      };
    },
  };

  let boKhoiCha;
  if (cha) boKhoiCha = cha.don(() => p.dong());
  return p;
}

// Chỉ khoá nút đang gửi.
export function nut(ten, bam, lop = '', thuocTinh = {}) {
  const n = h('button', {
    type: 'button',
    class: `nut ht-nut ${lop}`.trim(),
    ...thuocTinh,
  }, ten);

  n.addEventListener('click', async (e) => {
    if (n.disabled || n.dataset.htDang === '1') return;
    n.dataset.htDang = '1';
    try {
      const kq = bam(n, e);
      if (kq && typeof kq.then === 'function') {
        n.disabled = true;
        n.setAttribute('aria-busy', 'true');
        await kq;
      }
    } catch (loi) {
      if (n.isConnected && !daHuy(loi)) toast(thongDiep(loi));
    } finally {
      delete n.dataset.htDang;
      n.disabled = false;
      n.removeAttribute('aria-busy');
    }
  });
  return n;
}

export function nhanO(nhan, o, phu) {
  return h('label', { class: 'ht-truong' },
    h('span', {}, nhan),
    o,
    phu ? h('span', { class: 'chu-phu' }, phu) : null);
}

export function oNhap(thuocTinh = {}) {
  return h('input', {
    class: 'o-nhap',
    type: 'text',
    autocomplete: 'off',
    spellcheck: 'false',
    ...thuocTinh,
  });
}

export function oBiMat(thuocTinh = {}) {
  return oNhap({
    type: 'password',
    autocomplete: 'new-password',
    ...thuocTinh,
  });
}

export function xoaBiMat(p, ...cacO) {
  p.don(() => {
    for (const o of cacO) {
      if (o) o.value = '';
    }
  });
}

export function dongThongTin(nhan, giaTri) {
  if (giaTri === undefined || giaTri === null || giaTri === '') return null;
  return h('div', { class: 'ht-thong-tin' },
    h('dt', {}, nhan),
    h('dd', {}, giaTri));
}

export function bangThongTin(...cacDong) {
  const ds = cacDong.flat(Infinity).filter(Boolean);
  return ds.length ? h('dl', { class: 'ht-bang' }, ds) : null;
}

export function ghiChu(noiDung, loai = '') {
  if (!noiDung) return null;
  const lop = loai === 'loi' ? 'chu-loi'
    : loai === 'canh-bao' ? 'ht-canh-bao' : loai;
  return h('div', {
    class: `ht-ghi-chu ${lop}`.trim(),
    role: lop === 'chu-loi' ? 'alert' : 'status',
  }, noiDung);
}

export function khoi(ten, ...noiDung) {
  return h('section', { class: 'ht-khoi' },
    ten ? h('h3', {}, ten) : null,
    ...noiDung);
}

export function nhomNut(...noiDung) {
  return h('div', { class: 'ht-hang-nut' }, ...noiDung);
}

// Xác nhận ở đúng bậc hộp đang mở.
export async function xacNhan(p, tuyChon) {
  if (!p.hien()) return false;
  const truoc = new Set(document.querySelectorAll('dialog[open]'));
  const ketQua = hoi(tuyChon);
  const moi = [...document.querySelectorAll('dialog[open]')]
    .find((d) => !truoc.has(d));
  const bo = moi
    ? p.don(() => {
      if (moi.open) moi.close();
    })
    : () => {};
  try {
    const dongY = await ketQua;
    return !!dongY && p.con();
  } finally {
    bo();
  }
}

const viecDangCho = new WeakMap();

// Dừng chờ không đồng nghĩa với hoàn tác việc đã gửi.
export async function choViec(p, vung, nhan, ham, { ghi = false } = {}) {
  if (!p.con()) throw loiHuy();
  viecDangCho.get(vung)?.();

  const batDau = performance.now();
  const dongCho = cho(nhan);
  const thoiGian = h('span', { class: 'chu-phu' });
  const thanh = h('progress', {
    class: 'ht-tien-do',
    'aria-label': nhan,
  });
  let huyCho;
  let daXong = false;
  const dungCho = new Promise((_, tuChoi) => {
    huyCho = () => {
      if (!daXong) tuChoi(loiHuy());
    };
  });

  const dung = nut('Dừng', async () => {
    const dongY = await xacNhan(p, {
      ten: 'Dừng chờ?',
      chu: ghi
        ? 'Trang sẽ ngừng chờ kết quả. Máy chủ vẫn có thể hoàn tất việc đã gửi.'
        : 'Trang sẽ bỏ qua kết quả của lần này.',
      nut: 'Dừng',
      nguyHiem: true,
    });
    if (dongY && !daXong) huyCho();
  });

  const dong = h('div', { class: 'ht-cho-viec' },
    h('div', { class: 'ht-cho-chu' }, dongCho, thoiGian),
    dung, thanh);
  vung.replaceChildren(dong);
  const capNhat = () => {
    const giay = Math.floor((performance.now() - batDau) / 1000);
    thoiGian.textContent = giay > 0 ? `Đã ${giay} giây` : '';
  };
  const hen = setInterval(capNhat, 1000);
  const bo = p.don(huyCho);
  viecDangCho.set(vung, huyCho);

  try {
    const kq = await Promise.race([
      Promise.resolve().then(() => {
        if (!p.con()) throw loiHuy();
        return ham();
      }),
      dungCho,
    ]);
    if (!p.con() || viecDangCho.get(vung) !== huyCho) throw loiHuy();
    return kq;
  } finally {
    daXong = true;
    clearInterval(hen);
    bo();
    if (viecDangCho.get(vung) === huyCho) {
      viecDangCho.delete(vung);
      dong.remove();
    }
  }
}

// Mỗi phần đọc độc lập. Lỗi ở một phần không xoá phần khác.
export function docPhan(p, vung, {
  nhan = 'Đang đọc…',
  doc,
  ve,
  khiAn,
  khiLoi,
  dungDuoc = false,
} = {}) {
  let luot = 0;

  async function tai() {
    if (!p.con()) return;
    const lan = ++luot;
    vung.hidden = false;
    if (!dungDuoc) vung.replaceChildren(cho(nhan));
    try {
      const j = dungDuoc
        ? await choViec(p, vung, nhan, doc)
        : await doc();
      if (!p.con() || lan !== luot) return;

      const noiDung = ve(j, tai);
      if (noiDung instanceof Node) {
        vung.replaceChildren(noiDung);
      } else if (Array.isArray(noiDung)) {
        vung.replaceChildren(...noiDung.filter(Boolean));
      } else if (noiDung === null) {
        vung.replaceChildren();
        vung.hidden = true;
      }
    } catch (e) {
      if (!p.con() || lan !== luot) return;
      if (daHuy(e)) {
        vung.replaceChildren(nut('Đọc lại', tai));
        return;
      }
      if (mo404(e)) {
        vung.replaceChildren();
        vung.hidden = true;
        khiAn?.();
      } else {
        vung.replaceChildren(baoLoi(e, tai));
        khiLoi?.(e);
      }
    }
  }

  p.don(() => { luot++; });
  void tai();
  return tai;
}

// Giữ nguyên từng dòng không đổi và nút phân trang đang có tiêu điểm.
export function danhSach({
  tenTim = 'Tìm trong danh sách',
  khoa = (m) => m.id,
  chuTim = (m) => m.ten,
  dau = (m) => JSON.stringify(m),
  veDong,
  khiTrong = () => trong('Chưa có gì ở đây'),
  oTim,
  luonTim = false,
} = {}) {
  const buoc = 60;
  const tim = oTim || oNhap({
    type: 'search',
    placeholder: tenTim,
    'aria-label': tenTim,
  });
  const vung = h('div', { class: 'ht-danh-sach' });
  const cacDong = h('div', { class: 'ht-cac-dong' });
  const rong = h('div', { class: 'ht-rong', hidden: true });
  const boNho = new Map();
  let duLieu = [];
  let gioiHan = buoc;
  let loc = () => true;
  let dsKhop = [];
  let tuKhoaCu = timKhongDau(tim.value);
  let daDon = false;

  const them = nut('Xem thêm', () => {
    if (daDon) return;

    const thuGon = gioiHan >= dsKhop.length;
    const viTriCu = gioiHan;
    gioiHan = thuGon ? buoc : gioiHan + buoc;
    capNhat();

    if (thuGon) {
      them.focus({ preventScroll: true });
      them.scrollIntoView({ block: 'nearest', inline: 'nearest' });
      return;
    }

    // Bàn phím đi tiếp từ dòng vừa được mở, không nhảy qua cả lượt.
    if (them.matches(':focus-visible')) {
      const muc = dsKhop[viTriCu];
      const dong = muc && boNho.get(String(khoa(muc)))?.phanTu;
      const dich = dong?.matches?.('button,input,select,a[href]')
        ? dong : dong?.querySelector?.('button,input,select,a[href]');
      dich?.focus({ preventScroll: true });
    }
  }, 'ht-xem-them', {
    hidden: true,
    'data-bam': 'xem-them',
    'aria-expanded': 'false',
  });

  if (!oTim) vung.append(tim);
  vung.append(cacDong, rong, them);

  function capNhat() {
    if (daDon) return;
    const q = timKhongDau(tim.value);
    if (q !== tuKhoaCu) {
      tuKhoaCu = q;
      gioiHan = buoc;
    }

    dsKhop = duLieu.filter((m) =>
      loc(m) && (!q || timKhongDau(chuTim(m)).includes(q)));

    const hien = dsKhop.slice(0, gioiHan);
    const canGiu = new Set(hien.map((m) => String(khoa(m))));

    for (const [ma, dong] of boNho) {
      if (canGiu.has(ma)) continue;
      dong.phanTu.remove();
      boNho.delete(ma);
    }

    let viTri = 0;
    for (const m of hien) {
      const ma = String(khoa(m));
      const kyHieu = dau(m);
      let dong = boNho.get(ma);
      if (!dong || dong.dau !== kyHieu) {
        const cu = dong?.phanTu;
        const tieuDiem = cu?.contains(document.activeElement);
        const laO = tieuDiem && document.activeElement?.matches('input,select');
        const phanTu = veDong(m);
        if (!(phanTu instanceof Node)) continue;
        if (cu) cu.replaceWith(phanTu);
        dong = { phanTu, dau: kyHieu };
        boNho.set(ma, dong);
        if (tieuDiem) {
          const chon = laO ? 'input,select' : 'button,input,select,a[href]';
          const dich = phanTu.matches?.(chon)
            ? phanTu : phanTu.querySelector?.(chon);
          dich?.focus({ preventScroll: true });
        }
      }
      const cu = cacDong.children[viTri];
      if (cu !== dong.phanTu) cacDong.insertBefore(dong.phanTu, cu || null);
      viTri++;
    }

    tim.hidden = !luonTim && duLieu.length <= 8 && !tim.value;

    // Khi đã mở hết, giữ nút cũ và đổi việc của nó thành thu gọn.
    // Không ẩn nút chỉ vì lượt cuối có ít hơn 60 dòng.
    const coNhieu = dsKhop.length > buoc;
    const daMoHet = coNhieu && gioiHan >= dsKhop.length;
    const nhanNut = daMoHet ? 'Thu gọn' : 'Xem thêm';
    if (them.textContent !== nhanNut) them.textContent = nhanNut;
    them.hidden = !coNhieu;
    them.setAttribute('aria-expanded', String(gioiHan > buoc));
    them.dataset.bam = daMoHet ? 'thu-gon-danh-sach' : 'xem-them';

    rong.hidden = dsKhop.length > 0;
    if (!dsKhop.length) {
      const noiDung = khiTrong({ coTim: !!q, tong: duLieu.length });
      if (noiDung) rong.replaceChildren(noiDung);
      else rong.replaceChildren();
    } else if (rong.childNodes.length) {
      rong.replaceChildren();
    }
  }

  function timLai() {
    capNhat();
  }

  tim.addEventListener('input', timLai);
  tim.addEventListener('search', timLai);

  return {
    phanTu: vung,
    tim,
    dat(ds, boLoc) {
      duLieu = mang(ds);
      if (typeof boLoc === 'function') loc = boLoc;
      capNhat();
    },
    loc(boLoc) {
      loc = typeof boLoc === 'function' ? boLoc : () => true;
      gioiHan = buoc;
      capNhat();
    },
    capNhat,
    dangXem() {
      return dsKhop.slice();
    },
    dong(ma) {
      return boNho.get(String(ma))?.phanTu || null;
    },
    huy() {
      daDon = true;
      tim.removeEventListener('input', timLai);
      tim.removeEventListener('search', timLai);
      boNho.clear();
      duLieu = [];
      dsKhop = [];
    },
  };
}

export function tenLoai(ma) {
  const ds = new Map([
    ['ai', 'AI'],
    ['nha', 'Nhà'],
    ['thiet_bi', 'Thiết bị'],
    ['kenh', 'Kênh'],
    ['tien_ich', 'Tiện ích'],
    ['gpu', 'Máy GPU'],
    ['khac', 'Khác'],
  ]);
  return ds.get(ma) || chu(ma).replaceAll('_', ' ') || 'Khác';
}

export function trangModule(m) {
  const ma = chu(m?.loai);
  if (ma === 'ai' || ma === 'gpu') return { ten: 'AI', href: '#/ai' };
  if (ma === 'nha' || ma === 'thiet_bi') return { ten: 'Nhà', href: '#/nha' };
  if (ma === 'kenh') return { ten: 'Kênh', href: '#/kenh' };
  return null;
}

export function nutMoTrang(m, p) {
  const trang = trangModule(m);
  if (!trang) return null;
  return h('a', {
    class: 'nut nut-chinh ht-nut',
    href: trang.href,
    onclick: () => p?.dong(),
  }, `Mở trang ${trang.ten}`);
}

export function tenModule(ctx, id) {
  return ctx.lay(id)?.ten || id;
}

export function cacPhuThuoc(info) {
  if (Array.isArray(info?.can_module)) return cacMa(info.can_module);
  return cacMa(mang(info?.quyen)
    .filter((q) => q?.loai === 'can_module')
    .map((q) => q.ten));
}

export function moTaNgan(v) {
  const dong = chu(v).split(/\r?\n/)[0].trim();
  const cau = dong.match(/^.*?[.!?](?=\s|$)/)?.[0] || dong;
  if (cau.length <= 150) return cau;
  const cat = cau.slice(0, 149);
  const cach = cat.lastIndexOf(' ');
  return `${cach > 80 ? cat.slice(0, cach) : cat}…`;
}

export function nhanQuyen(q) {
  if (typeof q === 'string') return chu(q);
  if (!doiTuong(q)) return '';
  const loai = new Map([
    ['mang_ra', 'Gọi ra ngoài'],
    ['yeu_cau_goi', 'Gói cần cài'],
    ['can_module', 'Module cần có'],
    ['cung_cap', 'Khả năng cung cấp'],
    ['tai_nguyen', 'Tài nguyên'],
  ]);
  const ma = chu(q.loai);
  const ten = chu(q.ten) || chu(q.mo_ta);
  const tang = q.tang_tu != null && q.tang_len != null
    && ['number', 'string'].includes(typeof q.tang_tu)
    && ['number', 'string'].includes(typeof q.tang_len)
    ? ` (từ ${q.tang_tu} lên ${q.tang_len})` : '';
  return [loai.get(ma) || ma, ten].filter(Boolean).join(': ') + tang;
}

export function danhSachQuyen(ds, khiRong = '') {
  const quyen = mang(ds);
  if (!quyen.length) {
    return khiRong ? h('p', { class: 'chu-phu' }, khiRong) : null;
  }

  const cacDong = quyen.map((q) => nhanQuyen(q));
  return h('ul', { class: 'ht-liet-ke' },
    cacDong.map((ten) => h('li', {},
      ten || 'Có quyền chưa đọc được nội dung.')));
}

export function coQuyenKhongDocDuoc(ds) {
  return !Array.isArray(ds) || ds.some((q) => !nhanQuyen(q));
}

// Dung lượng gói Git là byte. Đơn vị trên đĩa chưa được xác nhận.
export function taiNguyenKhaiBao(m) {
  const t = m?.taiNguyen;
  const ds = [];
  if (Number.isFinite(m?.dungLuongGit)) {
    ds.push(dongThongTin('Gói tải về', K.dl(m.dungLuongGit)));
  }
  if (doiTuong(t)) {
    if (Number.isFinite(t.ram_them_mb)) {
      ds.push(dongThongTin('RAM cần thêm', `${so(t.ram_them_mb)} MB`));
    }
    if (Number.isFinite(t.dia_mb)) {
      ds.push(dongThongTin('Đĩa cần có', `${so(t.dia_mb)} MB`));
    }
    if (typeof t.gpu === 'boolean') {
      ds.push(dongThongTin('Card đồ hoạ', t.gpu ? 'Cần có' : 'Không cần'));
    }
  }
  return bangThongTin(ds);
}

export function canhBaoTaiNguyen(m, may) {
  if (!doiTuong(may)) return null;
  const t = m?.taiNguyen;
  const ramMay = may.ram?.may?.trong;
  const gioiHan = may.ram?.container?.gioi_han;
  const daDung = may.ram?.container?.dang_dung;
  const cacMuc = [];
  if (Number.isFinite(ramMay)) cacMuc.push(ramMay);
  if (Number.isFinite(gioiHan) && Number.isFinite(daDung)) {
    cacMuc.push(Math.max(0, gioiHan - daDung));
  }

  const thieu = [];
  if (Number.isFinite(t?.ram_them_mb) && cacMuc.length) {
    const con = Math.min(...cacMuc);
    if (t.ram_them_mb * 1024 * 1024 > con) {
      thieu.push(`RAM còn khoảng ${K.dl(con)}`);
    }
  }

  const diaCon = may.dia?.trong;
  if (Number.isFinite(diaCon)) {
    const diaCan = Number.isFinite(t?.dia_mb)
      ? t.dia_mb * 1024 * 1024 : m?.dungLuongGit;
    if (Number.isFinite(diaCan) && diaCan > diaCon) {
      thieu.push(`đĩa còn ${K.dl(diaCon)}`);
    }
  }
  return thieu.length
    ? ghiChu(`Máy có thể thiếu tài nguyên: ${thieu.join('; ')}.`, 'ht-canh-bao')
    : null;
}

export function nhanNguonDo(nguon) {
  if (nguon === 'do') return 'Đã đo';
  if (nguon === 'do_mot_phan') return 'Đo một phần';
  if (nguon === 'chua_do') return 'Chưa đo';
  return '';
}

export function dongGpu(g) {
  if (!doiTuong(g)) return null;
  const ds = [];
  if (Number.isFinite(g.vram_dung_mb) && Number.isFinite(g.vram_tong_mb)) {
    ds.push(`Bộ nhớ ${so(g.vram_dung_mb)} / ${so(g.vram_tong_mb)} MB`);
  } else if (Number.isFinite(g.vram_tong_mb)) {
    ds.push(`Bộ nhớ ${so(g.vram_tong_mb)} MB`);
  }
  if (Number.isFinite(g.nhiet_c)) ds.push(`${so(g.nhiet_c)} °C`);
  if (Number.isFinite(g.tai_pct)) ds.push(`Tải ${so(g.tai_pct)}%`);
  if (!chu(g.ten) && !ds.length) return null;
  return hangMuc({
    ten: chu(g.ten) || 'Card đồ hoạ',
    phu: ds.join(' · '),
  });
}

// Dùng chung ảnh đo gần nhất của tab. Không tự đo khi đổi nhóm.
export function khoiDoModule(ctx, p, layDanhSach) {
  const ketQua = h('div', { class: 'ht-cot' });
  const dangCho = h('div', { class: 'ht-vung' });
  const loi = h('div', { class: 'ht-vung' });
  const luc = h('span', { class: 'chu-phu' });
  const nutDo = nut(ctx.anhDo ? 'Đo lại' : 'Đo ngay', doLai);
  const dau = h('div', { class: 'ht-hang' }, nutDo, luc);
  const goc = h('div', { class: 'ht-cot' }, dau, dangCho, loi, ketQua);
  let dsDong = null;
  let dangDo = false;
  let xep = 'ram_mb';
  let luot = 0;

  function ve() {
    if (!p.con()) return;
    const anh = ctx.anhDo;
    const ds = mang(layDanhSach()).filter((m) => m.daCai);
    if (!anh) return;

    const lucDo = ngayGio(anh.luc);
    luc.textContent = lucDo ? `Đo lúc ${lucDo}` : '';
    nutDo.textContent = 'Đo lại';

    const coSo = ds.map((m) => ({
      id: m.id,
      ten: m.ten,
      do: doiTuong(anh.module) && Object.hasOwn(anh.module, m.id)
        ? anh.module[m.id] : null,
    })).filter((m) => doiTuong(m.do));

    const coRam = coSo.filter((m) => Number.isFinite(m.do.ram_mb));
    const coCpu = coSo.filter((m) => Number.isFinite(m.do.cpu_pct));
    const tongRam = coRam.reduce((a, m) => a + m.do.ram_mb, 0);
    const tongCpu = coCpu.reduce((a, m) => a + m.do.cpu_pct, 0);

    const cacO = [];
    if (coRam.length) {
      cacO.push(oSo({ nhan: 'RAM', so: so(tongRam), donVi: 'MiB' }));
    }
    if (coCpu.length) {
      cacO.push(oSo({ nhan: 'CPU', so: so(tongCpu), donVi: '%' }));
    }
    const thieu = coRam.length < ds.length || coCpu.length < ds.length
      || coSo.some((m) => m.do.nguon === 'do_mot_phan');

    const noiDung = [];
    if (cacO.length) {
      noiDung.push(h('div', { class: 'ht-hang' }, cacO));
      if (thieu) {
        noiDung.push(h('div', { class: 'chu-phu' },
          'Tổng chỉ tính các phần máy chủ đo được.'));
      }
    }

    if (ds.length === 1) {
      const m = coSo[0]?.do;
      const nguon = nhanNguonDo(m?.nguon);
      if (nguon) noiDung.push(h('div', { class: 'chu-phu' }, nguon));
      if (chu(m?.gpu)) noiDung.push(ghiChu(m.gpu, 'ht-canh-bao'));
      if (Number.isFinite(m?.nap_mb)) {
        noiDung.push(dongThongTin('RAM khai báo khi nạp', `${so(m.nap_mb)} MiB`));
      }
    } else if (coRam.length || coCpu.length) {
      const muc = [];
      if (coRam.length) muc.push({ gt: 'ram_mb', chu: 'RAM' });
      if (coCpu.length) muc.push({ gt: 'cpu_pct', chu: 'CPU' });
      if (!muc.some((m) => m.gt === xep)) xep = muc[0].gt;

      const sapXep = oXo({
        nhan: 'Dùng nhiều nhất',
        muc,
        gt: xep,
        doi: (v) => {
          xep = v;
          veXepHang();
        },
      });
      noiDung.push(sapXep);

      if (!dsDong) {
        dsDong = danhSach({
          tenTim: 'Tìm module đã đo',
          chuTim: (m) => `${m.ten} ${m.id}`,
          veDong: (m) => hangMuc({
            ten: m.ten,
            phu: nhanNguonDo(m.nguon),
            phai: m.nhan,
            bam: () => ctx.moModule(m.id, p),
          }),
        });
        p.don(() => dsDong?.huy());
      }

      function veXepHang() {
        const hang = coSo
          .filter((m) => Number.isFinite(m.do[xep]))
          .sort((a, b) => b.do[xep] - a.do[xep])
          .map((m) => ({
            id: m.id,
            ten: m.ten,
            nguon: m.do.nguon,
            nhan: xep === 'ram_mb'
              ? `${so(m.do.ram_mb)} MiB`
              : `${so(m.do.cpu_pct)}%`,
          }));
        dsDong.dat(hang);
      }

      veXepHang();
      noiDung.push(dsDong.phanTu);
    }

    if (!cacO.length && !noiDung.length) {
      noiDung.push(trong('Chưa có số đo cho các module này.'));
    }

    if (ds.length > 1) {
      const gpu = mang(anh.tong?.gpu).map(dongGpu).filter(Boolean);
      if (gpu.length) noiDung.push(khoi('Card đồ hoạ của máy', gpu));
    }

    ketQua.replaceChildren(...noiDung.filter(Boolean));
  }

  async function doLai() {
    if (!p.hien() || dangDo) return;
    const lan = ++luot;
    const lanChung = (ctx.luotDo || 0) + 1;
    ctx.luotDo = lanChung;
    dangDo = true;
    loi.replaceChildren();
    try {
      const j = await choViec(p, dangCho, 'Đang đo tài nguyên…',
        () => goi('api/he-thong/do-tai-nguyen', 'POST'));
      if (!p.con() || lan !== luot || ctx.luotDo !== lanChung) return;
      if (!doiTuong(j?.module)) throw new Error('Không đọc được số đo.');
      ctx.anhDo = j;
      ve();
      if (p.hien()) toast('Đã đo tài nguyên.');
    } catch (e) {
      if (!p.con() || lan !== luot || daHuy(e)) return;
      if (mo404(e)) {
        goc.hidden = true;
        ctx.khongCoDo = true;
        return;
      }
      const err = Number(e?.ma) === 429
        ? new Error('Đo quá gần nhau. Vui lòng chờ một lát.')
        : e;
      loi.replaceChildren(baoLoi(err, doLai));
    } finally {
      if (lan === luot) dangDo = false;
    }
  }

  p.don(() => { luot++; });
  if (ctx.khongCoDo) goc.hidden = true;
  else ve();
  return goc;
}
