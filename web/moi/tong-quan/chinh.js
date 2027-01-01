// Trang Tổng quan: khung robot trái trên, chữ bên phải, một danh sách gộp.
import {
  h, bieuTuong, hangMuc, oSo, cho as dangCho, baoLoi, mo404, toast,
} from '../bo-phan.js';
import {
  chu, datChu, nguoiHienTai, cacNguon, layDuLieu, timDuong,
} from './chung.js';
import { robotTongQuan } from './robot.js';

const GIAN_DOC = 30000;
const gioPhut = new Intl.DateTimeFormat('vi-VN', {
  hour: '2-digit', minute: '2-digit', hourCycle: 'h23',
});
const ngayThang = new Intl.DateTimeFormat('vi-VN', {
  weekday: 'long', day: '2-digit', month: '2-digit', year: 'numeric',
});
const vietHoaDau = (v) => (v ? v[0].toLocaleUpperCase('vi-VN') + v.slice(1) : '');
function loiChao(gio) {
  if (gio < 5) return 'Chào buổi đêm';
  if (gio < 11) return 'Chào buổi sáng';
  if (gio < 14) return 'Chào buổi trưa';
  if (gio < 18) return 'Chào buổi chiều';
  return 'Chào buổi tối';
}

function theTroLy(nguoi, conHoatDong) {
  const chao = h('h2', { class: 'tq-loi-chao' });
  const gio = h('time', { class: 'tq-gio' });
  const ngay = h('time', { class: 'tq-ngay' });
  const tinhTrang = h('div', {
    class: 'tq-tinh-trang', role: 'status', 'aria-live': 'polite', 'aria-atomic': 'true',
  }, dangCho('Đang kiểm tra tình trạng…'));
  const hoi = h('input', {
    class: 'tq-cau-hoi', type: 'text', placeholder: 'Hỏi hoặc ra lệnh…',
    'aria-label': 'Hỏi hoặc ra lệnh cho Trợ lý', autocomplete: 'off', enterkeyhint: 'send',
  });
  const gui = h('button', {
    class: 'nut nut-chinh tq-gui', type: 'submit',
    'aria-label': 'Gửi cho Trợ lý', title: 'Gửi cho Trợ lý', disabled: true,
  }, h('span', {}, 'Gửi'), bieuTuong('gui', 20));
  const doiCau = () => { gui.disabled = !hoi.value.trim(); };
  hoi.addEventListener('input', doiCau);
  hoi.addEventListener('change', doiCau);
  hoi.addEventListener('compositionend', doiCau);
  hoi.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' && (e.isComposing || e.keyCode === 229)) e.preventDefault();
  });
  const form = h('form', {
    class: 'tq-form', autocomplete: 'off',
    onsubmit: (e) => {
      e.preventDefault();
      if (!conHoatDong()) return;
      const cau = hoi.value.trim();
      if (!cau) { doiCau(); hoi.focus(); return; }
      gui.disabled = true;
      try {
        sessionStorage.setItem('web2api_cau_cho', cau);
        window.location.hash = '#/tro-ly/tro-chuyen';
      } catch { doiCau(); toast('Không chuyển được câu hỏi. Vui lòng thử lại.'); hoi.focus(); }
    },
  }, hoi, gui);
  const goc = h('section', { class: 'tq-tro-ly', 'aria-label': 'Trợ lý' },
    h('div', { class: 'tq-chao' }, chao, tinhTrang),
    h('div', { class: 'tq-dong-ho' }, gio, ngay), form);
  function capNhatGio() {
    const bayGio = new Date(), ten = nguoi.ten ? `, ${nguoi.ten}` : '';
    datChu(chao, `${loiChao(bayGio.getHours())}${ten}`);
    datChu(gio, gioPhut.format(bayGio));
    datChu(ngay, vietHoaDau(ngayThang.format(bayGio)));
    const hai = (v) => String(v).padStart(2, '0');
    gio.dateTime = `${hai(bayGio.getHours())}:${hai(bayGio.getMinutes())}`;
    ngay.dateTime = `${bayGio.getFullYear()}-${hai(bayGio.getMonth() + 1)}-${hai(bayGio.getDate())}`;
  }
  function baoTinhTrang(noiDung, loai = '') {
    datChu(tinhTrang, noiDung);
    if (tinhTrang.dataset.loai !== loai) tinhTrang.dataset.loai = loai;
  }
  capNhatGio();
  return { goc, capNhatGio, baoTinhTrang };
}

// Giữ tiêu điểm theo khoá khi dựng lại danh sách/dải số.
function giuTieuDiem(khung, veLai) {
  const dang = document.activeElement;
  const khoa = dang && khung.contains(dang) ? dang.dataset?.khoa : null;
  veLai();
  if (khoa && !dang.isConnected) {
    khung.querySelector(`[data-khoa="${CSS.escape(khoa)}"]`)?.focus({ preventScroll: true });
  }
}

function taoDanhSachGop(moMuc) {
  const danhSach = h('div', { class: 'tq-danh-sach' });
  const them = h('button', {
    type: 'button', class: 'nut tq-xem-them', hidden: true,
  }, 'Xem thêm');
  const goc = h('section', {
    class: 'tq-nhom tq-gop', 'aria-label': 'Chờ anh xử lý và đang có vấn đề', hidden: true,
  }, danhSach, them);
  let duLieu = [], moHet = false;
  function ve() {
    giuTieuDiem(danhSach, () => {
      const hien = moHet ? duLieu : duLieu.slice(0, 4);
      danhSach.replaceChildren(...hien.map((muc) => {
        const dong = hangMuc({
          ten: muc.ten, phu: muc.phu,
          phai: muc.dich ? bieuTuong('phai', 20) : null,
          bam: muc.dich ? (e) => moMuc(muc.dich, e.currentTarget) : undefined,
        });
        dong.classList.add('tq-dong');
        if (muc.laVanDe) dong.classList.add('tq-dong-van-de');
        dong.dataset.khoa = muc.khoa;
        return dong;
      }));
    });
    goc.hidden = !duLieu.length;
    const con = duLieu.length - 4;
    them.hidden = moHet || con <= 0;
    if (!them.hidden) them.textContent = `Xem thêm ${con} mục`;
  }
  them.addEventListener('click', () => { moHet = true; ve(); });
  return {
    goc,
    capNhat(ds) {
      if (ds.length <= 4) moHet = false;
      duLieu = ds; ve();
    },
  };
}

const DICH_SO = [
  [/^den|^cua|^nhiet/, '#/nha/chinh'],
  [/^may|^mang/, '#/mang/chinh'],
  [/^troi/, '#/doi-song/chinh'],
];
// Máy chủ có thể lồng kết quả trong ket_qua (như tin-tuc.js); lỗi
// chưa đặt nơi cũng có thể về trong kết quả thay vì ném ra.
const moBoc = (j) => (j && typeof j === 'object' && j.ket_qua && typeof j.ket_qua === 'object'
  ? j.ket_qua : j);
function loiTuKetQua(j) {
  const ds = [], daThay = new Set();
  const gom = (v) => {
    if (typeof v === 'string') { if (v.trim()) ds.push(v); return; }
    if (!v || typeof v !== 'object' || daThay.has(v)) return;
    daThay.add(v);
    for (const c of [v.loi, v.message, v.error, v.chi_tiet, v.detail, v.thong_bao,
      v.du_lieu, v.ket_qua]) gom(c);
  };
  gom(j);
  const chuLoi = ds.find((c) => c.includes('Chưa biết xem thời tiết ở đâu')) || ds[0];
  return chuLoi ? new Error(chuLoi) : null;
}

function taoDaiSo(moTroi) {
  const goc = h('section', {
    class: 'tq-dai-so', 'aria-label': 'Tình trạng trong nhà', hidden: true,
  });
  function capNhat(ds) {
    const ds5 = ds.slice(0, 5);
    giuTieuDiem(goc, () => {
      goc.replaceChildren(...ds5.map((muc) => {
        const o = oSo({ nhan: muc.nhan, so: muc.so, donVi: muc.donVi });
        o.classList.add('tq-chi-so');
        o.dataset.khoa = muc.khoa;
        const dich = muc.dich || DICH_SO.find(([re]) => re.test(muc.khoa))?.[1];
        if (muc.khoa === 'troi') {
          // Ô Trời luôn bấm được: mở popup thời tiết ngay tại đây,
          // kể cả khi đã có đích chuyển trang.
          if (dich) o.dataset.dich = dich;
          o.tabIndex = 0; o.setAttribute('role', 'button');
          o.addEventListener('click', () => { void moTroi(); });
          o.addEventListener('keydown', (e) => {
            if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); void moTroi(); }
          });
        } else if (dich) {
          o.dataset.dich = dich; o.tabIndex = 0; o.setAttribute('role', 'button');
          o.addEventListener('click', () => { window.location.hash = dich; });
          o.addEventListener('keydown', (e) => {
            if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); window.location.hash = dich; }
          });
        }
        return o;
      }));
    });
    goc.hidden = !ds5.length;
  }
  return { goc, capNhat };
}

export function ve(cho, nguCanh = {}) {
  let daHuy = false, henDoc = 0, henGio = 0, henHetHan = 0, luotMo = 0;
  let troiTuRobot = null;
  let popupTroi = null, dangMoTroi = false, luotTroi = 0;
  const nguoi = nguoiHienTai(nguCanh);
  const nguon = cacNguon(nguoi);
  const conHoatDong = () => !daHuy && !nguCanh.tinHieuHuy?.huy;
  const troLy = theTroLy(nguoi, conHoatDong);

  async function moMuc(dich, nut) {
    if (!conHoatDong() || nut.disabled) return;
    const luot = ++luotMo;
    nut.disabled = true; nut.setAttribute('aria-busy', 'true');
    try {
      const duong = await timDuong(dich);
      // Không phụ thuộc nút DOM cũ: danh sách có thể đã dựng lại.
      if (!conHoatDong() || luot !== luotMo) return;
      window.location.hash = duong;
    } catch {
      if (conHoatDong() && luot === luotMo) toast('Không mở được mục này. Vui lòng thử lại.');
    } finally {
      if (nut.isConnected) { nut.disabled = false; nut.removeAttribute('aria-busy'); }
    }
  }

  // Ghi ô Trời từ bay_gio: robot báo và popup đổi nơi dùng chung.
  function datTroi(bayGio) {
    const chuTroi = chu(bayGio?.chu);
    const nhiet = bayGio?.nhiet === null || bayGio?.nhiet === undefined
      || (typeof bayGio.nhiet === 'string' && !bayGio.nhiet.trim())
      ? NaN : Number(bayGio.nhiet);
    if (!chuTroi && !Number.isFinite(nhiet)) return false;
    const dinhDang = new Intl.NumberFormat('vi-VN', { maximumFractionDigits: 2 });
    troiTuRobot = {
      khoa: 'troi', nhan: 'Trời',
      so: chuTroi || dinhDang.format(nhiet),
      ...(chuTroi && Number.isFinite(nhiet)
        ? { donVi: `${dinhDang.format(nhiet)}°C` }
        : chuTroi ? {} : { donVi: '°C' }),
    };
    return true;
  }

  // Bấm ô Trời: nạp popup và chung Đời sống lúc bấm, đọc 7 ngày rồi
  // mở ngay tại Tổng quan; không có công cụ thì chuyển trang như cũ.
  async function moTroi() {
    if (!conHoatDong() || dangMoTroi || popupTroi) return;
    dangMoTroi = true;
    const luot = ++luotTroi;
    const conSong = () => conHoatDong() && luot === luotTroi;
    try {
      const [{ moThoiTiet }, { napDoiSong, timDu, goi }] = await Promise.all([
        import('../doi-song/thoi-tiet.js'),
        import('../doi-song/chung.js'),
      ]);
      if (!conSong()) return;
      const { congCu } = await napDoiSong();
      if (!conSong()) return;
      const tb = timDu(congCu, ['canh_bao', 'xem']);
      if (!tb) { window.location.hash = '#/doi-song/chinh'; return; }
      let duLieu = null, loi = null;
      try {
        const goc = await goi(tb, 'xem', { so_ngay: 7, so_lieu: true }, conSong);
        const j = moBoc(goc);
        const d = j?.du_lieu || j;
        if (d && (d.bay_gio || Array.isArray(d.ngay))) duLieu = d;
        else loi = loiTuKetQua(goc);
      } catch (e) {
        if (!conSong()) return;
        loi = e;
      }
      if (!conSong()) return;
      const p = moThoiTiet({
        tb, duLieu, loi, quanTri: nguoi.quanTri, conSong,
        khiDoi(duLieuMoi) {
          if (!conSong()) return;
          datTroi(duLieuMoi?.bay_gio);
          capNhat();
        },
      });
      if (!conSong()) { try { p?.dong?.(); } catch { /* đã rời trang */ } return; }
      popupTroi = p || null;
      p?.phanTu?.addEventListener('close', () => {
        if (popupTroi === p) popupTroi = null;
      });
    } catch {
      if (conSong()) toast('Không mở được thời tiết. Vui lòng thử lại.');
    } finally {
      dangMoTroi = false;
    }
  }

  const gop = taoDanhSachGop(moMuc);
  const daiSo = taoDaiSo(moTroi);
  const khoiLoi = h('div', { class: 'tq-cac-loi', hidden: true });
  const loiDaVe = new Map();
  const dangPhat = h('div', { class: 'tq-dang-phat', hidden: true });

  const choRobot = h('div', { class: 'tq-cho-robot' });
  const cotPhai = h('div', { class: 'tq-cot-phai' }, troLy.goc, gop.goc);
  const dauHang = h('div', { class: 'tq-dau-hang' }, choRobot, cotPhai);
  const goc = h('div', { class: 'tq-trang' }, dauHang, daiSo.goc, dangPhat, khoiLoi);
  cho.replaceChildren(goc);
  const robot = robotTongQuan(choRobot, {
    giam: nguCanh.giam === true,
    baoTroi(bayGio) {
      // null: nguồn thời tiết mất quyền/không còn, xoá ô Trời cũ.
      if (bayGio === null) {
        if (troiTuRobot) { troiTuRobot = null; capNhat(); }
        return;
      }
      if (datTroi(bayGio)) capNhat();
    },
  });

  function veLoi() {
    let dem = 0;
    for (const muc of nguon) {
      const noiDung = muc.loi || muc.ketQua?.loiDoc;
      const cu = loiDaVe.get(muc.ma);
      if (!noiDung) {
        if (cu) { cu.el.remove(); loiDaVe.delete(muc.ma); }
        continue;
      }
      dem++;
      if (cu?.noiDung === noiDung) {
        const nut = cu.el.querySelector('[data-bam="thu-lai"]');
        if (nut) nut.disabled = muc.dangDoc;
        continue;
      }
      const el = baoLoi(new Error(noiDung), async () => {
        if (!conHoatDong() || muc.dangDoc) return;
        await docMotNguon(muc, true);
      });
      el.classList.add('tq-loi-nguon');
      if (cu) cu.el.replaceWith(el); else khoiLoi.append(el);
      loiDaVe.set(muc.ma, { el, noiDung });
    }
    khoiLoi.hidden = dem === 0;
  }
  function veTinhTrang(soViec, soVanDe) {
    const conCho = nguon.some((m) => m.trangThai === 'cho');
    const coLoi = nguon.some((m) => m.loi || m.ketQua?.loiDoc);
    const thieu = nguon.some((m) => m.trangThai === 'an' || m.ketQua?.thieu);
    const coDuLieu = nguon.some((m) => m.ketQua !== null);
    if (soVanDe || soViec) {
      const ds = [];
      if (soVanDe) ds.push(`${soVanDe} vấn đề`);
      if (soViec) ds.push(`${soViec} việc chờ xử lý`);
      troLy.baoTinhTrang(`Có ${ds.join(' và ')}.${coLoi ? ' Một số mục chưa đọc được.' : ''}`,
        soVanDe ? 'canh-bao' : 'cho');
      return;
    }
    if (conCho) { troLy.baoTinhTrang('Đang kiểm tra tình trạng…'); return; }
    if (coLoi) { troLy.baoTinhTrang('Chưa đọc được một số mục.', 'cho'); return; }
    if (!coDuLieu) { troLy.baoTinhTrang('Chưa có gì ở đây'); return; }
    if (thieu || !nguoi.quanTri || !nguoi.docThietBi) {
      troLy.baoTinhTrang('Chưa thấy vấn đề trong các mục đã đọc.'); return;
    }
    troLy.baoTinhTrang('Mọi thứ đang ổn', 'tot');
  }
  function capNhat() {
    if (!conHoatDong()) return;
    const dsViec = [], dsVanDe = [], dsSo = [];
    const hienTai = Date.now();
    let hanGanNhat = Infinity;
    const tenThietBi = nguon.find((m) => m.ma === 'thiet-bi')?.ketQua?.tenThietBi;
    let coDangPhat = false;
    for (const muc of nguon) {
      const kq = muc.ketQua;
      if (!kq) continue;
      for (const dong of kq.viec) {
        if (Number.isFinite(dong.hetHan)) {
          if (dong.hetHan <= hienTai) continue;
          hanGanNhat = Math.min(hanGanNhat, dong.hetHan);
        }
        const ten = dong.thucThe && tenThietBi?.get(dong.thucThe);
        dsViec.push(ten ? { ...dong, phu: ten } : dong);
      }
      dsVanDe.push(...kq.vanDe);
      dsSo.push(...kq.chiSo);
      if (kq.dangPhat) {
        coDangPhat = true;
        dangPhat.hidden = false;
        dangPhat.textContent = `Đang phát: ${chu(kq.dangPhat.ten) || kq.dangPhat}`;
      }
    }
    if (!coDangPhat) { dangPhat.hidden = true; dangPhat.textContent = ''; }
    if (troiTuRobot && !dsSo.some((m) => m.khoa === 'troi')) dsSo.push(troiTuRobot);
    const maTroiNha = nguon.find((m) => m.ma === 'thiet-bi')?.ketQua?.troiNha;
    if (maTroiNha) robot.troiNha?.(maTroiNha);
    gop.capNhat([
      ...dsVanDe.map((m) => ({ ...m, laVanDe: true })),
      ...dsViec,
    ]);
    // Chỉ đối chiếu robot khi từng số đo máy chủ đọc hợp lệ; số đo
    // hỏng/thiếu không phải bằng chứng vấn đề tương ứng đã hết.
    const nguonMay = nguon.find((m) => m.ma === 'he-thong');
    if (!nguonMay) robot.suKien([], true);
    else if (nguonMay.trangThai === 'xong' && nguonMay.ketQua) {
      robot.suKien(dsVanDe, nguonMay.ketQua.mayHopLe || false);
    } else if (nguonMay.trangThai === 'an') robot.suKien([], true);
    else robot.suKien(dsVanDe, false);
    daiSo.capNhat(dsSo);
    veLoi();
    veTinhTrang(dsViec.length, dsVanDe.length);
    clearTimeout(henHetHan); henHetHan = 0;
    if (!document.hidden && Number.isFinite(hanGanNhat)) {
      henHetHan = window.setTimeout(() => {
        if (conHoatDong() && !document.hidden) capNhat();
      }, Math.min(2147483647, Math.max(1, hanGanNhat - Date.now() + 1)));
    }
  }
  async function docMotNguon(muc, thuLai = false) {
    if (!conHoatDong() || document.hidden || muc.biChan || muc.dangDoc) return;
    const luot = ++muc.luot;
    muc.dangDoc = true;
    if (thuLai || muc.loi || muc.ketQua?.loiDoc) veLoi();
    try {
      const ketQua = await layDuLieu(muc);
      if (!conHoatDong() || muc.luot !== luot) return;
      muc.ketQua = ketQua; muc.loi = null; muc.trangThai = 'xong';
    } catch (e) {
      if (!conHoatDong() || muc.luot !== luot) return;
      // Giữ kết quả cũ khi lỗi tạm thời; mất quyền/không còn nguồn
      // thì xoá dữ liệu cũ của nguồn đó khỏi màn hình.
      const ma = Number(e?.ma ?? e?.status);
      if (ma === 403 || mo404(e)) {
        muc.trangThai = 'an'; muc.loi = null; muc.ketQua = null;
        if (ma === 403) muc.biChan = true;
      } else {
        muc.trangThai = 'loi';
        muc.loi = `Không đọc được mục ${muc.ten.toLocaleLowerCase('vi-VN')}.`;
      }
    } finally {
      if (conHoatDong() && muc.luot === luot) { muc.dangDoc = false; capNhat(); }
    }
  }
  function docTatCa() {
    if (!conHoatDong() || document.hidden) return;
    for (const muc of nguon) {
      if (muc.biChan || muc.dangDoc) continue;
      void docMotNguon(muc).catch(() => {
        if (!conHoatDong()) return;
        muc.dangDoc = false; muc.trangThai = 'loi';
        muc.loi = `Không đọc được mục ${muc.ten.toLocaleLowerCase('vi-VN')}.`;
        veLoi(); troLy.baoTinhTrang('Chưa đọc được một số mục.', 'cho');
      });
    }
  }
  function henDongHo() {
    clearTimeout(henGio);
    if (!conHoatDong() || document.hidden) return;
    troLy.capNhatGio();
    henGio = window.setTimeout(henDongHo, 60000 - Date.now() % 60000 + 20);
  }
  function dungHen() {
    clearInterval(henDoc); clearTimeout(henGio); clearTimeout(henHetHan);
    henDoc = henGio = henHetHan = 0;
  }
  function doiHienThi() {
    dungHen();
    if (!conHoatDong()) return;
    if (document.hidden) {
      for (const muc of nguon) if (muc.dangDoc) { muc.luot++; muc.dangDoc = false; }
      return;
    }
    henDongHo(); capNhat(); docTatCa();
    henDoc = window.setInterval(() => {
      if (conHoatDong() && !document.hidden) docTatCa();
    }, GIAN_DOC);
  }
  document.addEventListener('visibilitychange', doiHienThi);
  doiHienThi();
  return function don() {
    if (daHuy) return;
    daHuy = true; luotMo++; luotTroi++;
    const p = popupTroi; popupTroi = null;
    try { p?.dong?.(); } catch { /* popup đã đóng */ }
    robot.huy(); dungHen();
    document.removeEventListener('visibilitychange', doiHienThi);
    for (const muc of nguon) {
      muc.luot++; muc.dangDoc = false; muc.ketQua = null; muc.loi = null;
    }
    loiDaVe.clear();
  };
}
