// Hàm dùng chung của ba tab Kênh.
import {
  h, popup, hoi, toast, cho, baoLoi, trong, mo404, hangMuc, oXo,
} from '../bo-phan.js';

export const CAC_VAI = [
  { gt: 'chi_xem', chu: 'Chỉ xem' },
  { gt: 'nguoi_dung', chu: 'Người dùng' },
  { gt: 'quan_tri', chu: 'Quản trị' },
];

export function chu(v) {
  return typeof v === 'string' ? v.trim() : '';
}

export function mang(v) {
  if (!Array.isArray(v)) {
    throw new Error('Máy chủ trả về danh sách không đúng dạng.');
  }
  return v;
}

export function tenVai(ma) {
  return CAC_VAI.find((v) => v.gt === ma)?.chu || 'Chưa xác định quyền';
}

export function maDuong(v) {
  if (typeof v !== 'string' || !v.trim() || v === '.' || v === '..'
    || /[\/\\\u0000-\u001f]/.test(v)) {
    throw new Error('Mã mục không hợp lệ.');
  }
  try {
    return encodeURIComponent(v);
  } catch {
    throw new Error('Không đọc được mã mục.');
  }
}

const dinhDangGio = new Intl.DateTimeFormat('vi-VN', {
  hour: '2-digit',
  minute: '2-digit',
  day: '2-digit',
  month: '2-digit',
  year: 'numeric',
  hourCycle: 'h23',
});

export function gio(v) {
  const t = Date.parse(chu(v));
  return Number.isFinite(t) ? dinhDangGio.format(t) : 'Không rõ thời điểm';
}

export function noiChu(...cacChu) {
  return cacChu.map(chu).filter(Boolean).join(' · ');
}

export function boDau(v) {
  const s = String(v ?? '').toLocaleLowerCase('vi-VN');
  return String(window.Khung.boDau(s)).replaceAll('đ', 'd').trim();
}

export async function goi(duong, method = 'GET', json) {
  const tuyChon = { method };
  if (json !== undefined) tuyChon.json = json;
  const { j } = await window.Khung.goi(duong, tuyChon);
  return j;
}

export function thongDiep(e) {
  return chu(e?.message) || 'Không thực hiện được. Vui lòng thử lại.';
}

// Nút chỉ nhận hàm. Không đưa nội dung người dùng vào mã sự kiện.
export function nut(ten, bam, lop = '') {
  const el = h('button', {
    type: 'button',
    class: `nut ${lop}`.trim(),
    onclick: async (e) => {
      if (el.disabled) return;
      try {
        await bam(el, e);
      } catch (loi) {
        if (el.isConnected && loi?.name !== 'AbortError') {
          toast(thongDiep(loi));
        }
      }
    },
  }, ten);
  return el;
}

export function truong(nhan, o, phu = '') {
  return h('label', { class: 'kn-truong' },
    h('span', { class: 'nhan-o' }, nhan),
    o,
    phu ? h('span', { class: 'chu-phu' }, phu) : null);
}

export function khoi(ten, ...noiDung) {
  return h('section', { class: 'the kn-khoi' },
    ten ? h('h2', {}, ten) : null,
    noiDung);
}

export function canhBao(noiDung) {
  return h('div', { class: 'kn-canh-bao', role: 'status' }, noiDung);
}

export function khoaDich(x) {
  return JSON.stringify([x.module, x.kenh_id]);
}

export function tenDich(x, coKenh = true) {
  const ten = chu(x.ten) || chu(x.kenh_id);
  const bot = chu(x.bot);
  return noiChu(
    ten,
    bot && bot !== ten ? bot : '',
    coKenh ? chu(x.module) : '',
  );
}

export function cacModule(ds) {
  const ketQua = new Map();
  for (const m of mang(ds)) {
    const id = chu(m?.id);
    if (!id || id === '.' || id === '..' || /[\/\\]/.test(id)) continue;
    if (!ketQua.has(id)) {
      ketQua.set(id, {
        ...m,
        id,
        ten: chu(m.ten) || id,
      });
    }
  }
  return ketQua;
}

// Mỗi phần đọc độc lập. Một phần hỏng không làm mất các phần còn lại.
export function taoTrang(choVe, nguCanh = {}) {
  const goc = h('div', { class: 'kn-trang' });
  const rong = trong('Chưa có gì ở đây.');
  rong.classList.add('kn-rong');
  rong.hidden = true;
  goc.append(rong);
  choVe.replaceChildren(goc);

  let daDon = false;
  const cacPhan = new Set();
  const cacHop = new Set();
  const cacHamDon = new Set();
  const dangGhi = new Set();

  function con() {
    return !daDon && !nguCanh?.tinHieuHuy?.huy;
  }

  function khiDon(ham) {
    if (typeof ham !== 'function') return;
    if (daDon) {
      try { ham(); } catch {
        // Phần này đã được dọn.
      }
      return;
    }
    cacHamDon.add(ham);
  }

  function hienRong() {
    if (!con()) return;
    rong.hidden = [...cacPhan].some((p) => p.childNodes.length > 0);
  }

  // Giữ nguyên nút gốc của từng phần khi chỉ nội dung bên trong đổi.
  function phan() {
    const el = h('div', { class: 'kn-phan', hidden: true });
    cacPhan.add(el);
    goc.insertBefore(el, rong);

    function dat(...ds) {
      if (!con()) return;
      const moi = ds.flat(Infinity).filter(
        (x) => x !== null && x !== undefined && x !== false,
      );
      const giong = moi.length === el.childNodes.length
        && moi.every((x, i) => x === el.childNodes[i]);
      if (!giong) el.replaceChildren(...moi);
      el.hidden = !el.childNodes.length;
      hienRong();
    }

    dat.phanTu = el;
    return dat;
  }

  // Lượt đọc sau luôn thắng lượt trước của cùng một phần.
  function doc(dat, duong, hien, tuyChon = {}) {
    let luot = 0;

    async function nap(nhe = false) {
      const so = ++luot;
      const hopLe = () => con() && luot === so
        && (!tuyChon.con || tuyChon.con());

      if (!hopLe()) return;
      if (nhe !== true) dat(cho(tuyChon.chuCho || 'Đang tải…'));

      try {
        const diaChi = typeof duong === 'function' ? duong() : duong;
        const j = await goi(diaChi);
        if (!hopLe()) return;
        await hien(j);
      } catch (e) {
        if (!hopLe() || e?.name === 'AbortError') return;
        if (mo404(e)) {
          dat();
          if (tuyChon.an) tuyChon.an(e);
          return;
        }
        dat(baoLoi(e, () => nap()));
        if (tuyChon.loi) tuyChon.loi(e);
      }
    }

    nap.huy = () => { luot++; };
    khiDon(nap.huy);
    return nap;
  }

  function hop(thamSo, cha = null) {
    if (!con() || (cha && !cha.dangHien())) return null;

    const p = cha ? cha.vao(thamSo) : popup(thamSo);
    if (!p) return null;

    p.phanTu.classList.add('kn-hop');
    cacHop.add(p);
    p.khiRa(() => cacHop.delete(p));
    return p;
  }

  // Hộp xác nhận có thể là một bậc con của hộp đang mở.
  async function xacNhan(thamSo) {
    if (!con()) return false;

    const truoc = new Set(document.querySelectorAll('dialog[open]'));
    const ketQua = hoi({ nguyHiem: true, ...thamSo });
    const moi = [...document.querySelectorAll('dialog[open]')]
      .find((el) => !truoc.has(el));

    function dong() {
      if (moi?.open) moi.close();
    }

    if (moi) cacHamDon.add(dong);
    try {
      const dongY = await ketQua;
      return con() && dongY;
    } finally {
      cacHamDon.delete(dong);
    }
  }

  // Khoá theo bản ghi để hai lần bấm không ghi đè lên nhau.
  async function ghi(nutBam, khoa, viec) {
    if (!con() || nutBam?.disabled) return false;
    if (dangGhi.has(khoa)) {
      toast('Mục này đang được cập nhật.');
      return false;
    }

    dangGhi.add(khoa);
    if (nutBam) {
      nutBam.disabled = true;
      nutBam.setAttribute('aria-busy', 'true');
    }

    try {
      const ketQua = await viec();
      return con() && ketQua !== false;
    } catch (e) {
      if (con() && e?.name !== 'AbortError') toast(thongDiep(e));
      return false;
    } finally {
      dangGhi.delete(khoa);
      if (nutBam) {
        nutBam.disabled = false;
        nutBam.removeAttribute('aria-busy');
      }
    }
  }

  function don() {
    if (daDon) return;
    daDon = true;
    for (const ham of cacHamDon) {
      try { ham(); } catch {
        // Tiếp tục dọn những phần khác.
      }
    }
    for (const p of [...cacHop].reverse()) {
      try { p.dong(); } catch {
        // Hộp có thể đã đóng cùng hộp cha.
      }
    }
    cacHamDon.clear();
    cacHop.clear();
    cacPhan.clear();
    dangGhi.clear();
    goc.remove();
  }

  return {
    goc, con, phan, doc, hop, xacNhan, ghi, khiDon, don,
    dangGhi: (khoa) => dangGhi.has(khoa),
  };
}

// Ô tìm và bộ lọc có tên ổn định để vỏ trang giữ chỗ đang xem.
export function oTim(ma, nhan) {
  return h('input', {
    type: 'search',
    name: ma,
    class: 'o-nhap kn-tim',
    'aria-label': nhan,
    'data-o-tim': ma,
    placeholder: nhan,
    autocomplete: 'off',
  });
}

// Lọc không dấu, chia từng lượt 60 mục và chỉ thay dòng đã đổi.
export function danhSach({
  ma,
  tim = 'Tìm kiếm',
  luonTim = false,
  khoa,
  chuTim,
  hang,
  bam,
  veDong,
  chuKy = (x) => JSON.stringify(x),
  theo,
  nhanLoc = 'Lọc',
  tatCa = 'Tất cả',
  tenLoc = (v) => v,
  rong = 'Chưa có mục nào.',
} = {}) {
  const goc = h('div', { class: 'kn-danh-sach' });
  const dau = h('div', { class: 'kn-bo-loc' });
  const timKiem = oTim(ma, tim);
  const cacDong = h('div', { class: 'kn-cac-dong' });
  const trongDS = h('div', { class: 'kn-ds-trong', role: 'status' });
  const them = nut('Xem thêm', () => {
    gioiHan += 60;
    ve();
  }, 'kn-xem-them');

  let ds = [];
  let gioiHan = 60;
  let loc = null;
  let chon = null;
  let cacGiaTri = '';
  const daVe = new Map();

  dau.append(timKiem);

  if (theo) {
    loc = oXo({
      nhan: nhanLoc,
      muc: [{ gt: '', chu: tatCa }],
      gt: '',
      doi: () => {
        gioiHan = 60;
        ve();
      },
    });
    chon = loc.querySelector('select');
    chon.name = `${ma}-loc`;
    chon.dataset.boLoc = `${ma}-loc`;
    dau.append(loc);
  }

  goc.append(dau, cacDong, trongDS, them);

  function capNhatLoc() {
    if (!chon) return;

    const cacMa = [...new Set(ds.map((x) => chu(theo(x))).filter(Boolean))];
    cacMa.sort((a, b) => tenLoc(a).localeCompare(tenLoc(b), 'vi'));
    const muc = cacMa.map((v) => [v, tenLoc(v)]);
    const dauHieu = JSON.stringify(muc);
    if (dauHieu !== cacGiaTri) {
      const cu = chon.value;
      cacGiaTri = dauHieu;
      chon.replaceChildren(
        h('option', { value: '' }, tatCa),
        ...muc.map(([gt, ten]) => h('option', { value: gt }, ten)),
      );
      chon.value = cacMa.includes(cu) ? cu : '';
    }
    loc.hidden = !cacMa.length;
  }

  function taoDong(x, cu) {
    if (veDong) return veDong(x, cu?.el);

    const thamSo = hang(x);
    return hangMuc({
      ...thamSo,
      bam: bam
        ? (e) => {
          const muc = daVe.get(khoa(x));
          if (muc) return bam(muc.x, e);
        }
        : undefined,
    });
  }

  function ve() {
    const tu = boDau(timKiem.value);
    const giaTri = chon?.value || '';
    const khop = ds.filter((x) => {
      if (giaTri && theo(x) !== giaTri) return false;
      return !tu || boDau(chuTim(x)).includes(tu);
    });

    const hien = khop.slice(0, gioiHan);
    const canGiu = new Set(hien.map(khoa));

    for (const [id, muc] of daVe) {
      if (canGiu.has(id)) continue;
      muc.el.remove();
      daVe.delete(id);
    }

    let viTri = 0;
    for (const x of hien) {
      const id = khoa(x);
      const dauHieu = chuKy(x);
      let muc = daVe.get(id);

      if (!muc) {
        muc = { x, dauHieu, el: taoDong(x) };
        daVe.set(id, muc);
      } else if (muc.dauHieu !== dauHieu) {
        const moi = taoDong(x, muc);

        if (!veDong && moi.tagName === muc.el.tagName) {
          // Giữ chính nút đã mở hộp để trả tiêu điểm về đúng dòng.
          muc.el.className = moi.className;
          muc.el.replaceChildren(...moi.childNodes);
        } else if (moi !== muc.el) {
          const coTieuDiem = muc.el.contains(document.activeElement);
          muc.el.replaceWith(moi);
          muc.el = moi;
          if (coTieuDiem) {
            const dich = moi.matches('button,input,select')
              ? moi : moi.querySelector('button,input,select');
            dich?.focus({ preventScroll: true });
          }
        }

        muc.x = x;
        muc.dauHieu = dauHieu;
      } else {
        muc.x = x;
      }

      const cu = cacDong.children[viTri];
      if (cu !== muc.el) cacDong.insertBefore(muc.el, cu || null);
      viTri++;
    }

    them.hidden = khop.length <= gioiHan;
    trongDS.hidden = khop.length > 0;

    if (!khop.length) {
      const cau = ds.length
        ? 'Không có mục phù hợp. Hãy đổi từ tìm hoặc bộ lọc.'
        : rong;
      if (trongDS.dataset.cau !== cau) {
        trongDS.dataset.cau = cau;
        trongDS.replaceChildren(trong(cau));
      }
    }
  }

  timKiem.addEventListener('input', () => {
    gioiHan = 60;
    ve();
  });

  function dat(dsMoi) {
    ds = mang(dsMoi);
    timKiem.hidden = !luonTim && ds.length <= 8 && !timKiem.value;
    capNhatLoc();
    dau.hidden = timKiem.hidden && (!loc || loc.hidden);
    ve();
  }

  dat([]);

  return {
    phanTu: goc,
    tim: timKiem,
    loc: chon,
    dat,
    ve,
    layDong: (id) => daVe.get(id)?.el || null,
  };
}
