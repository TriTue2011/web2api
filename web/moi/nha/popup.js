// Popup thiết bị. Các nút và ô chỉnh lấy từ tính năng máy chủ trả về.
import { h, bieuTuong, popup } from '../bo-phan.js';
import { hinhLoa } from '../hinh-loa.js';
import { datPhongThietBi, xacNhanThietBi, docThietBi, lenh } from '../thiet-bi.js';
import {
  tinhNangDuocPhep, thamSoCua, giaTriThamSo, nhanThamSo, chuTrangThai, dangBat, matTin, coBatTat,
  bieuTuongThietBi, loaiHinh, soViet, nhanHanhDong, xacNhanNeuCan, nguyHiem,
  batTatThietBi, laCamBien, deviceClass, datGhiNhanTrangThai,
} from './chung.js';

const K = window.Khung;
const laSo = (s) => s?.type === 'number' || s?.type === 'integer'
  || Number.isFinite(s?.minimum) || Number.isFinite(s?.maximum);
const laMau = (ten, s) => {
  if (laSo(s) || /nhiet_do_mau|color_temp/i.test(ten)) return false;
  if (s?.type === 'array') return s.maxItems === 3 || /rgb/i.test(ten);
  return s?.type === 'string' && (s.format === 'color' || /^(mau|color|rgb)$/i.test(ten)
    || /màu|color|rgb/i.test(s?.description || ''));
};
const phucTap = (ten, s) => !laMau(ten, s)
  && (s?.type === 'object' || s?.type === 'array');
const buoc = (s, macDinh = 1) => Number(s?.multipleOf) > 0 ? Number(s.multipleOf) : macDinh;
const kep = (v, min, max) => Math.min(max, Math.max(min, v));
const lamTronBuoc = (v, s) => {
  const b = Number(s?.multipleOf) > 0 ? Number(s.multipleOf) : (s?.type === 'integer' ? 1 : 0);
  return b ? Number((Math.round(v / b) * b).toPrecision(12)) : v;
};

function laThamSoRieng(tn, ten, khoaTrangThai, tenRieng, mauHanhDong) {
  if (tenRieng.includes(ten)) return true;
  const skl = tn?.sau_khi_lam;
  if (skl && typeof skl === 'object') {
    for (const [khoa, v] of Object.entries(skl)) {
      if (khoa === khoaTrangThai && v && typeof v === 'object' && v.tham_so === ten) return true;
    }
  }
  return mauHanhDong.test(tn?.hanh_dong || '') && /^(muc|gia_tri|value)$/.test(ten);
}
const laViTriRem = (tn, ten) => laThamSoRieng(tn, ten, 'vi_tri',
  ['vi_tri', 'position'], /vi_tri|position/);
const laNhietDoDat = (tn, ten) => !/nhiet_do_mau|color_temp/.test(ten)
  && !/nhiet_do_mau|color_temp/.test(tn?.hanh_dong || '')
  && laThamSoRieng(tn, ten, 'nhiet_do_dat',
    ['nhiet_do_dat', 'target_temperature', 'nhiet_do'], /nhiet_do|temperature/);
const laAmLuong = (tn, ten) => laThamSoRieng(tn, ten, 'am_luong',
  ['am_luong', 'volume', 'muc_am_luong'], /am_luong|volume/);

function hexTuRgb(v) {
  if (Array.isArray(v) && v.length >= 3) {
    return '#' + v.slice(0, 3)
      .map((n) => kep(Math.round(Number(n) || 0), 0, 255).toString(16).padStart(2, '0'))
      .join('');
  }
  if (typeof v === 'string' && /^#[0-9a-f]{6}$/i.test(v)) return v;
  return null;
}
function rgbTuHex(hex) {
  return [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16));
}

// Hàng chờ chung theo thiết bị: mỗi thiết bị một lúc một lệnh gửi.
const guiTheoId = new Map();
const mucChuaGui = new Set();
let seqMuc = 0;
// Popup đang mở đăng ký ở đây: lệnh do popup cũ gửi kết thúc (kể cả
// hỏng) thì popup mới của cùng thiết bị phải bỏ mức đang gửi đã hết
// hiệu lực và vẽ lại từ trạng thái thật, không giữ mức cũ trong bộ nhớ.
// Kèm bản đọc thật và mốc bắt đầu đọc (nếu có) để phiên mới cập nhật
// được cả khi phiên cũ đã rời tab và không ghi vào danh sách của nó.
const ngheXongLenh = new Set();
function baoXongLenh(id, hanh, tbMoi, lucDoc) {
  for (const nghe of [...ngheXongLenh]) {
    try { nghe(id, hanh, tbMoi, lucDoc); } catch { /* Một popup hỏng không chặn popup khác. */ }
  }
}

function trangThaiGui(id) {
  let tt = guiTheoId.get(id);
  if (!tt) {
    tt = {
      luot: 0, dangGui: false, dangXuLy: false, hangCho: new Map(), thamCho: new Map(),
      thamDangGui: new Map(),
      xacNhanDangGui: false, xacNhanDaGui: false, xacNhanBam: undefined, xacNhanLuot: 0,
      postDangChay: false, docQuyenDangChay: false,
      moiNhat: null, lucMoiNhat: 0, daGo: false, lucDanhSach: 0,
      phienMat: 0,
    };
    guiTheoId.set(id, tt);
  }
  return tt;
}

function ghiNhanMoiNhat(id, tb, lucBatDauDoc) {
  if (!id || !tb) return false;
  const tt = trangThaiGui(id);
  const luc = lucBatDauDoc ?? Date.now();
  if (luc < tt.lucMoiNhat) return false;
  tt.moiNhat = tb;
  tt.lucMoiNhat = luc;
  tt.daGo = false;
  if (matTin(tb) || tb.cho_xac_nhan) {
    tt.phienMat++;
    const daHuy = [...tt.hangCho.values()];
    for (const muc of daHuy) huyMucCho(muc);
    tt.thamCho.clear();
    // Mục chờ bị huỷ ở đây không đi qua đường kết thúc lệnh nào nữa
    // (nơi đang kiểm tra thấy daNhanGui rồi thoát), nên báo ngay cho
    // popup đang mở xoá mức nhớ của hành động đó và vẽ lại từ trạng
    // thái thật, trừ khi đã có mục chờ mới hơn cùng hành động.
    for (const muc of daHuy) baoXongLenh(id, muc.hanh);
  }
  return true;
}
datGhiNhanTrangThai(ghiNhanMoiNhat);

function datLaiXacNhan(tt) {
  if (tt.xacNhanDaGui || tt.xacNhanDangGui) tt.xacNhanLuot++;
  tt.xacNhanDaGui = false;
  tt.xacNhanBam = undefined;
}
export function capNhatTrangThaiXacNhan(dsMoi, lucDoc) {
  const luc = lucDoc || Date.now();
  for (const tb of dsMoi || []) {
    if (!tb?.id) continue;
    if (!ghiNhanMoiNhat(tb.id, tb, luc)) continue;
    if (tb.cho_xac_nhan) continue;
    const tt = guiTheoId.get(tb.id);
    if (tt) datLaiXacNhan(tt);
  }
}
export function capNhatDanhSachThietBi(dsMoi, lucDoc) {
  const luc = lucDoc || Date.now();
  const idCon = new Set((dsMoi || []).map((t) => t?.id).filter(Boolean));
  for (const [id, tt] of [...guiTheoId]) {
    if (luc < tt.lucDanhSach) continue;
    tt.lucDanhSach = luc;
    if (idCon.has(id)) continue;
    tt.phienMat++;
    const daHuy = [...tt.hangCho.values()];
    for (const muc of daHuy) huyMucCho(muc);
    tt.thamCho.clear();
    tt.moiNhat = null;
    tt.lucMoiNhat = luc;
    tt.daGo = true;
    datLaiXacNhan(tt);
    for (const muc of daHuy) baoXongLenh(id, muc.hanh);
    if (!tt.dangGui && !tt.dangXuLy && !tt.postDangChay && !tt.docQuyenDangChay) {
      guiTheoId.delete(id);
    }
  }
  capNhatTrangThaiXacNhan(dsMoi, luc);
}

export function danhDauHetPhienTab(phien) {
  if (!phien) return;
  for (const muc of mucChuaGui) {
    if (muc.phien !== phien) continue;
    muc.hetPhien = true;
    if (muc.hen !== null) {
      if (typeof muc.hen === 'number') clearTimeout(muc.hen);
      muc.hen = null;
    }
    tiepHangChoThietBi(muc.id);
  }
}

function theoDoiRoiTrang() {
  if (mucChuaGui.size !== 1) return;
  window.addEventListener('pagehide', chotKhiRoiTrang);
  window.addEventListener('beforeunload', chotKhiRoiTrang);
}
function boMucCho(muc) {
  if (muc.hen !== null && typeof muc.hen === 'number') clearTimeout(muc.hen);
  muc.hen = null;
  if (muc.tt.hangCho.get(muc.hanh) === muc) muc.tt.hangCho.delete(muc.hanh);
  // Mức chờ của chính mục này hết hiệu lực cùng lúc mục rời hàng chờ,
  // dù mục bị huỷ, kiểm tra trước khi gửi hỏng, hay sắp được gửi
  // (khi gửi, thamDangGui giữ mức đó). Không phụ thuộc đăng ký hẹn
  // của popup đã đóng. Mức mới hơn có tham số khác nên không bị xoá.
  if (muc.tt.thamCho.get(muc.hanh) === muc.tham
    && !muc.tt.hangCho.has(muc.hanh)) {
    muc.tt.thamCho.delete(muc.hanh);
  }
  mucChuaGui.delete(muc);
  if (!mucChuaGui.size) {
    window.removeEventListener('pagehide', chotKhiRoiTrang);
    window.removeEventListener('beforeunload', chotKhiRoiTrang);
  }
}
function huyMucCho(muc) {
  if (muc.daNhanGui) return;
  muc.daNhanGui = true;
  boMucCho(muc);
  muc.xong(false);
}

function cungNhomTraiNguoc(a, b) {
  if (a === b) return true;
  if (['bat', 'tat'].includes(a) && ['bat', 'tat'].includes(b)) return true;
  return false;
}

function chotKhiRoiTrang() {
  const theoThietBi = new Map();
  for (const muc of mucChuaGui) {
    if (muc.tt.hangCho.get(muc.hanh) !== muc || muc.daNhanGui) continue;
    if (!theoThietBi.has(muc.id)) theoThietBi.set(muc.id, []);
    theoThietBi.get(muc.id).push(muc);
  }
  for (const dsMuc of theoThietBi.values()) {
    const tt = dsMuc[0].tt;
    const ban = tt.dangGui || tt.dangXuLy || tt.postDangChay || tt.docQuyenDangChay;
    const mucChon = ban ? null
      : dsMuc.reduce((tot, m) => (!tot || m.seq > tot.seq ? m : tot), null);
    for (const muc of dsMuc) {
      if (muc.daNhanGui) continue;
      muc.daNhanGui = true;
      boMucCho(muc);
      if (muc !== mucChon || tt.daGo) { muc.xong(false); continue; }
      let duocGui;
      try { duocGui = muc.kiemTra(); } catch { muc.xong(false); continue; }
      if (!duocGui) { muc.xong(false); continue; }
      try {
        Promise.resolve(lenh(muc.id, muc.hanh, muc.tham,
          duocGui.nguy && muc.daDuyet, { keepalive: true }))
          .then(() => muc.xong(true), () => muc.xong(false));
      } catch { muc.xong(false); }
    }
  }
}

export function tiepHangChoThietBi(id) {
  const tt = guiTheoId.get(id);
  if (!tt || tt.dangGui || tt.dangXuLy || !tt.hangCho.size) return;
  for (const muc of [...tt.hangCho.values()]) {
    if (muc.hen !== null || muc.daNhanGui) continue;
    if (muc.khoaGui.has(id)) return;
    if (tt.hangCho.get(muc.hanh) !== muc) continue;
    tt.dangXuLy = true;
    muc.khoaGui.add(id);
    (async () => {
      try {
        for (;;) {
          const seqLucDoc = muc.seq;
          let duocGui;
          try {
            duocGui = muc.hetPhien ? await muc.kiemTraTuoi() : muc.kiemTra();
          } catch {
            if (muc.daNhanGui) return;
            if (muc.seq !== seqLucDoc) {
              if (muc.hen !== null) return;
              continue;
            }
            muc.daNhanGui = true;
            boMucCho(muc);
            muc.xong(false);
            // Kiểm tra hỏng: mục chờ bị loại mà không có bản đọc mới
            // nào tới (danh sách định kỳ không đổi thì không gọi
            // capNhatTb), nên báo ngay cho popup đang mở xoá mức nhớ
            // của hành động này, trừ khi đã có mục chờ mới hơn.
            baoXongLenh(id, muc.hanh);
            return;
          }
          if (muc.daNhanGui) return;
          if (muc.seq !== seqLucDoc) {
            if (muc.hen !== null) return;
            continue;
          }
          if (muc.hen !== null) return;
          muc.daNhanGui = true;
          boMucCho(muc);
          if (!duocGui) {
            muc.xong(false);
            baoXongLenh(id, muc.hanh);
            return;
          }
          const gui = muc.gui;
          const tham = muc.tham;
          tt.dangXuLy = false;
          muc.khoaGui.delete(id);
          gui(duocGui, tham).then(muc.xong, () => muc.xong(false));
          return;
        }
      } finally {
        if (tt.dangXuLy) {
          tt.dangXuLy = false;
          muc.khoaGui.delete(id);
          tiepHangChoThietBi(id);
        }
      }
    })();
    return;
  }
}

export function huyChoThietBi(id, chiCacMuc) {
  const tt = guiTheoId.get(id);
  if (!tt) return;
  for (const muc of [...tt.hangCho.values()]) {
    if (chiCacMuc && chiCacMuc.get(muc) !== muc.seq) continue;
    if (tt.thamCho.get(muc.hanh) === muc.tham) tt.thamCho.delete(muc.hanh);
    huyMucCho(muc);
  }
}

export async function lenhDocQuyen(id, lam) {
  const tt = trangThaiGui(id);
  if (tt.dangGui || tt.dangXuLy) return { ban: true };
  const chup = new Map([...tt.hangCho.values()].map((m) => [m, m.seq]));
  const luot = ++tt.luot;
  tt.dangGui = true;
  tt.docQuyenDangChay = true;
  try {
    const kq = await lam();
    if (kq) huyChoThietBi(id, chup);
    return { ban: false, kq };
  } catch (e) {
    huyChoThietBi(id, chup);
    throw e;
  } finally {
    tt.docQuyenDangChay = false;
    if (luot === tt.luot) {
      tt.dangGui = false;
      if (tt.daGo && !tt.hangCho.size) guiTheoId.delete(id);
      else tiepHangChoThietBi(id);
    }
  }
}

const nghi = (ms) => new Promise((r) => setTimeout(r, ms));
const khopGiaTri = (a, b) => (Array.isArray(b) ? b.some((x) => khopGiaTri(a, x)) : String(a) === String(b));

async function guiVaChoRieng(ttGui, tb, hanh, tham, xacNhan, tn) {
  ttGui.postDangChay = true;
  try {
    await lenh(tb.id, hanh, tham, xacNhan);
  } finally {
    ttGui.postDangChay = false;
  }
  const mong = tn?.sau_khi_lam?.gia_tri;
  const han = Date.now() + 8000;
  let cuoi = null, lucDocCuoi = 0;
  for (;;) {
    const conLai = han - Date.now();
    if (conLai <= 0) return { tb: cuoi, khop: false, lucDoc: lucDocCuoi };
    const lucBatDauDoc = Date.now();
    const doc = await Promise.race([
      docThietBi(tb.id).then((v) => ({ v }), (e) => ({ e })),
      nghi(conLai).then(() => null),
    ]);
    if (doc === null) return { tb: cuoi, khop: false, lucDoc: lucDocCuoi };
    if (doc.e) throw doc.e;
    if (doc.v) {
      cuoi = doc.v;
      lucDocCuoi = lucBatDauDoc;
      ghiNhanMoiNhat(tb.id, cuoi, lucBatDauDoc);
    }
    const song = cuoi && !matTin(cuoi);
    if (song && (mong === undefined || khopGiaTri(cuoi?.trang_thai?.gia_tri, mong))) {
      return { tb: cuoi, khop: true, lucDoc: lucDocCuoi };
    }
    if (Date.now() >= han) return { tb: cuoi, khop: false, lucDoc: lucDocCuoi };
    await nghi(Math.min(700, Math.max(0, han - Date.now())));
  }
}

export function moPopupThietBi(tbBanDau, tuyChon = {}) {
  let tb = tbBanDau;
  const idThietBi = tbBanDau.id;
  const conSong = () => !tuyChon.conSong || tuyChon.conSong();
  const dangKyHop = (p) => { tuyChon.dangKyHop?.(p); return p; };
  const khoaGui = tuyChon.khoaGui || new Set();
  const ttGui = trangThaiGui(idThietBi);
  let lucDocHienTai = tuyChon.lucDoc || 0;
  ghiNhanMoiNhat(idThietBi, tbBanDau, lucDocHienTai);
  const chuHop = {};
  const loiEl = h('div', { class: 'loi loi-popup', role: 'alert', hidden: true });
  const dauEl = h('div', { class: 'dau-popup-thiet-bi' });
  const than = h('div', { class: 'popup-thiet-bi-than' });
  let dongRoi = false;
  let daChot = false;
  let pPopup = null;
  let dangTuongTac = false;
  let veCho = false;
  // Đã xoá mức nhớ theo bản đọc thật nhưng chưa vẽ lại được vì lệnh
  // khác đang chạy: giữ cờ này tới khi lệnh đó kết thúc (kể cả hỏng,
  // kể cả thuộc hành động khác) rồi vẽ lại từ trạng thái thật.
  let canVeLai = false;
  const huyKeoDs = new Set();

  const khiThaTay = () => {
    if (!dangTuongTac) return;
    dangTuongTac = false;
    if (veCho && !dongRoi) {
      veCho = false;
      setTimeout(() => { if (!dongRoi && conSong()) ve(); }, 0);
    }
  };
  than.addEventListener('pointerdown', () => { dangTuongTac = true; });
  window.addEventListener('pointerup', khiThaTay);
  window.addEventListener('pointercancel', khiThaTay);

  const mucDangChinh = new Map();
  const mucLoa = new Map();
  const henDs = new Map();
  const duyetTheoHanh = new Map();
  const nhapThamSo = new Map();

  const baoLoi = (e) => {
    if (dongRoi || !conSong()) return;
    loiEl.textContent = (e && e.message) || 'Không làm được, anh thử lại nhé.';
    loiEl.hidden = false;
  };
  const xoaLoi = () => { loiEl.hidden = true; loiEl.textContent = ''; };
  const thongBao = (chu) => {
    if (!pPopup || dongRoi || !conSong()) return;
    pPopup.phanTu.querySelectorAll('.toast').forEach((t) => t.remove());
    const t = h('div', { class: 'toast', role: 'status' }, chu);
    pPopup.phanTu.append(t);
    setTimeout(() => t.remove(), 3500);
  };
  const layMoiNhat = () => {
    if (!tuyChon.layMoiNhat) return tb;
    const moi = tuyChon.layMoiNhat(idThietBi);
    if (!moi || moi.id !== idThietBi) return null;
    tb = moi;
    return tb;
  };
  const capNhat = (moi, lucDoc) => {
    if (!conSong() || !moi || moi.id !== idThietBi) return;
    const luc = lucDoc || Date.now();
    if (luc < lucDocHienTai) return;
    ghiNhanMoiNhat(idThietBi, moi, luc);
    if (tuyChon.capNhat) {
      const hien = tuyChon.capNhat(moi, false, luc);
      if (hien?.id === idThietBi) tb = hien;
      else if (tuyChon.layMoiNhat) {
        const moiNhat = tuyChon.layMoiNhat(idThietBi);
        if (!moiNhat) return;
        tb = moiNhat;
      } else return;
    } else tb = moi;
    lucDocHienTai = Math.max(lucDocHienTai, luc);
  };

  function guiNgayHen(roiTab = false) {
    if (daChot) {
      if (roiTab) danhDauHetPhienTab(tuyChon.phien);
      return;
    }
    // Huỷ kéo dở dang trước khi chốt: mục chờ độc lập vẫn nằm nguyên
    // trong hàng chờ (kéo không huỷ nó) nên chỉ cần thả hẹn của nó.
    for (const huyKeo of [...huyKeoDs]) huyKeo(false);
    daChot = true;
    for (const muc of ttGui.hangCho.values()) {
      if (muc.chuHop !== chuHop) continue;
      if (roiTab) muc.hetPhien = true;
      if (muc.hen !== null) {
        if (typeof muc.hen === 'number') clearTimeout(muc.hen);
        muc.hen = null;
      }
    }
    if (roiTab) danhDauHetPhienTab(tuyChon.phien);
    tiepHangChoThietBi(idThietBi);
  }
  function huyHen(moc) {
    if (!moc || henDs.get(moc.hanh) !== moc) return;
    henDs.delete(moc.hanh);
    const muc = ttGui.hangCho.get(moc.hanh);
    if (muc && muc.moc === moc) huyMucCho(muc);
  }
  function xongMotLenh(luot) {
    if (luot !== ttGui.luot) return;
    ttGui.dangGui = false;
    khoaGui.delete(idThietBi);
    try { if (conSong()) tuyChon.khiXongLenh?.(idThietBi); }
    finally {
      if (ttGui.daGo && !ttGui.hangCho.size) guiTheoId.delete(idThietBi);
      else tiepHangChoThietBi(idThietBi);
    }
  }
  function boMucChinhCu(hanh) {
    if (ttGui.hangCho.has(hanh)) return;
    for (const khoa of [...mucLoa.keys()]) {
      if (khoa.startsWith(`${hanh}:`)) mucLoa.delete(khoa);
    }
    for (const khoa of [...mucDangChinh.keys()]) {
      if (khoa.startsWith(`${hanh}:`)) mucDangChinh.delete(khoa);
    }
  }
  // Lệnh của popup khác (đã đóng) vừa kết thúc: bỏ mức chỉnh đang nhớ
  // nếu không còn mục chờ mới hơn, rồi vẽ lại từ trạng thái thật.
  // Có bản đọc thật kèm theo thì ghi vào danh sách của phiên này
  // trước (phiên cũ không ghi được), không lấy lại mức cũ từ danh sách.
  const ngheXong = (id, hanh, tbMoi, lucDoc) => {
    if (id !== idThietBi || dongRoi || !conSong()) return;
    if (ttGui.hangCho.has(hanh)) return;
    const coMuc = [...mucLoa.keys(), ...mucDangChinh.keys()]
      .some((khoa) => khoa.startsWith(`${hanh}:`));
    if (tbMoi && tbMoi.id === idThietBi && (lucDoc || 0) >= lucDocHienTai) {
      capNhat(tbMoi, lucDoc);
      if (!coMuc && !canVeLai) { ve(); return; }
    } else if (!coMuc && !canVeLai) return;
    else layMoiNhat();
    boMucChinhCu(hanh);
    ve();
  };
  ngheXongLenh.add(ngheXong);

  async function guiDaDuyet(hanh, tham, duocGui) {
    const luot = ++ttGui.luot;
    ttGui.dangGui = true;
    khoaGui.add(idThietBi);
    if (tham) ttGui.thamDangGui.set(hanh, tham);
    if (!dongRoi && conSong()) xoaLoi();
    try {
      const kq = await guiVaChoRieng(ttGui, duocGui.tb, hanh, tham, duocGui.nguy, duocGui.tn);
      if (ttGui.thamDangGui.get(hanh) === tham) ttGui.thamDangGui.delete(hanh);
      if (ttGui.thamCho.get(hanh) === tham && !ttGui.hangCho.has(hanh)) {
        ttGui.thamCho.delete(hanh);
      }
      // Cập nhật trạng thái thật vào danh sách TRƯỚC khi báo các popup
      // đang mở: popup mới xoá mức cũ rồi vẽ lại từ danh sách, nên
      // danh sách phải đã chứa mức thật, không phải mức trước lệnh.
      // Phiên này đã rời tab thì capNhat bỏ qua, nên chuyển thẳng bản
      // đọc thật kèm mốc cho popup phiên mới qua baoXongLenh.
      if (luot === ttGui.luot && conSong() && kq.tb) capNhat(kq.tb, kq.lucDoc);
      baoXongLenh(idThietBi, hanh, kq.tb, kq.lucDoc);
      if (luot !== ttGui.luot) return true;
      if (conSong()) {
        if (!kq.tb && !layMoiNhat()) return true;
        boMucChinhCu(hanh);
        if (!kq.khop) thongBao('Thiết bị chưa trả lời');
        if (!dongRoi) ve();
      }
      return true;
    } catch (e) {
      if (ttGui.thamDangGui.get(hanh) === tham) ttGui.thamDangGui.delete(hanh);
      if (ttGui.thamCho.get(hanh) === tham && !ttGui.hangCho.has(hanh)) {
        ttGui.thamCho.delete(hanh);
      }
      baoXongLenh(idThietBi, hanh);
      if (luot !== ttGui.luot) return true;
      if (conSong() && !dongRoi) { boMucChinhCu(hanh); baoLoi(e); ve(); }
      return false;
    } finally { xongMotLenh(luot); }
  }

  async function gui(hanh, tham, cho = 0, moc = null) {
    if (dongRoi || daChot || !conSong() || !layMoiNhat()
      || tb.cho_xac_nhan || matTin(tb) || ttGui.daGo) return false;
    const tnDau = tinhNangDuocPhep(tb).find((t) => t.hanh_dong === hanh);
    if (!tnDau) return false;
    const hanhDs = new Set(tinhNangDuocPhep(tb).map((t) => t.hanh_dong));
    const coRem = tinhNangDuocPhep(tb).some((tn) => thamSoCua(tn)
      .some(({ ten, schema }) => laViTriRem(tn, ten) && laSo(schema)))
      || (hanhDs.has('mo') && hanhDs.has('dong'));
    const coLoa = tinhNangDuocPhep(tb).some((tn) => thamSoCua(tn)
      .some(({ ten, schema }) => laAmLuong(tn, ten) && laSo(schema)))
      || hanhDs.has('phat') || hanhDs.has('tam_dung');
    const laRemLenh = ['mo', 'dong'].includes(hanh)
      || (hanh === 'dung' && coRem)
      || thamSoCua(tnDau).some(({ ten }) => laViTriRem(tnDau, ten));
    const laPhatLenh = ['phat', 'tam_dung'].includes(hanh)
      || (hanh === 'dung' && coLoa && !coRem);
    const bamDau = tb.bam_dinh_nghia;
    let daDuyet = false;
    if (nguyHiem(tb, tnDau)) {
      let loiDuyet = duyetTheoHanh.get(hanh);
      if (!loiDuyet) {
        loiDuyet = xacNhanNeuCan(tb, nhanHanhDong(tnDau), tnDau);
        duyetTheoHanh.set(hanh, loiDuyet);
      }
      try { daDuyet = await loiDuyet; }
      catch (e) { baoLoi(e); return false; }
      finally {
        if (duyetTheoHanh.get(hanh) === loiDuyet) duyetTheoHanh.delete(hanh);
      }
      if (!daDuyet || dongRoi || daChot || !conSong()) return false;
    }
    if (moc && henDs.get(hanh) !== moc) return false;
    if (tham) ttGui.thamCho.set(hanh, tham);
    const kiemTraTren = (moi) => {
      if (!moi || moi.cho_xac_nhan || matTin(moi) || ttGui.daGo) return null;
      const tn = tinhNangDuocPhep(moi).find((t) => t.hanh_dong === hanh);
      if (!tn) return null;
      if (bamDau != null && moi.bam_dinh_nghia !== bamDau) return null;
      const nguy = nguyHiem(moi, tn);
      if (nguy && !daDuyet) return null;
      return { tb: moi, tn, nguy };
    };
    const kiemTra = () => {
      const cuaPhien = layMoiNhat();
      const chung = ttGui.moiNhat;
      const dung = chung && ttGui.lucMoiNhat > lucDocHienTai ? chung : cuaPhien;
      return kiemTraTren(dung);
    };
    const kiemTraTuoi = async () => {
      const lucBatDauDoc = Date.now();
      const doc = await docThietBi(idThietBi);
      if (ttGui.daGo && ttGui.lucMoiNhat > lucBatDauDoc) return null;
      if (ttGui.moiNhat && ttGui.lucMoiNhat > lucBatDauDoc) {
        return kiemTraTren(ttGui.moiNhat);
      }
      ghiNhanMoiNhat(idThietBi, doc, lucBatDauDoc);
      return kiemTraTren(doc);
    };
    const hien = kiemTra();
    if (!hien) return false;
    for (const cu of [...ttGui.hangCho.values()]) {
      if (cu.hanh === hanh) continue;
      const cuRem = cu.laRem ?? ['mo', 'dong'].includes(cu.hanh);
      const cuPhat = cu.laPhat ?? ['phat', 'tam_dung'].includes(cu.hanh);
      const bo = (hanh === 'dung' && laRemLenh)
        || (laRemLenh && cuRem)
        || (laPhatLenh && cuPhat)
        || cungNhomTraiNguoc(hanh, cu.hanh);
      if (bo) {
        if (ttGui.thamCho.get(cu.hanh) === cu.tham) ttGui.thamCho.delete(cu.hanh);
        huyMucCho(cu);
      }
    }
    if (hanh === 'dung' && laRemLenh) ttGui.thamCho.clear();
    return new Promise((xong) => {
      const cu = ttGui.hangCho.get(hanh);
      if (cu && !cu.daNhanGui) {
        cu.tham = tham;
        cu.laRem = laRemLenh;
        cu.laPhat = laPhatLenh;
        cu.daDuyet = cu.daDuyet || daDuyet;
        cu.nguyDaDuyet = cu.nguyDaDuyet || nguyHiem(tb, tnDau);
        cu.kiemTra = kiemTra;
        cu.kiemTraTuoi = kiemTraTuoi;
        cu.chuHop = chuHop;
        cu.phien = tuyChon.phien;
        cu.khoaGui = khoaGui;
        cu.hetPhien = false;
        cu.seq = ++seqMuc;
        cu.moc = moc || cu.moc;
        cu.gui = (duocGui, thamGui) => guiDaDuyet(hanh, thamGui, duocGui);
        const xongCu = cu.xong;
        cu.xong = (ok) => { xongCu(ok); xong(ok); };
        if (cu.hen !== null) {
          if (typeof cu.hen === 'number') clearTimeout(cu.hen);
          cu.hen = null;
        }
        if (cho > 0) {
          cu.hen = setTimeout(() => {
            if (ttGui.hangCho.get(hanh) !== cu) return;
            cu.hen = null;
            tiepHangChoThietBi(idThietBi);
          }, cho);
        } else tiepHangChoThietBi(idThietBi);
        return;
      }
      const muc = {
        id: idThietBi, tt: ttGui, chuHop, phien: tuyChon.phien, hanh, tham, daDuyet,
        laRem: laRemLenh, laPhat: laPhatLenh,
        nguyDaDuyet: nguyHiem(tb, tnDau),
        khoaGui, moc, hen: null, kiemTra, kiemTraTuoi,
        hetPhien: false, daNhanGui: false, seq: ++seqMuc,
        gui: (duocGui, thamGui) => guiDaDuyet(hanh, thamGui, duocGui),
        xong,
      };
      ttGui.hangCho.set(hanh, muc);
      mucChuaGui.add(muc);
      theoDoiRoiTrang();
      if (cho > 0) {
        muc.hen = setTimeout(() => {
          if (ttGui.hangCho.get(hanh) !== muc) return;
          muc.hen = null;
          tiepHangChoThietBi(idThietBi);
        }, cho);
      } else tiepHangChoThietBi(idThietBi);
    });
  }

  function giaTriHien(tn, ten) {
    const cho = ttGui.hangCho.get(tn.hanh_dong)?.tham?.[ten]
      ?? ttGui.thamCho.get(tn.hanh_dong)?.[ten]
      ?? ttGui.thamDangGui.get(tn.hanh_dong)?.[ten];
    if (cho !== undefined) return cho;
    const nhap = nhapThamSo.get(tn.hanh_dong);
    if (nhap && nhap[ten] !== undefined) return nhap[ten];
    return giaTriThamSo(tb, tn, ten);
  }

  function chuanBiThamSo(tn, ten, giaTri) {
    const ts = thamSoCua(tn).filter(({ ten: t, schema }) => !phucTap(t, schema));
    const nen = ttGui.hangCho.get(tn.hanh_dong)?.tham
      || ttGui.thamCho.get(tn.hanh_dong)
      || ttGui.thamDangGui.get(tn.hanh_dong) || {};
    const nhap = nhapThamSo.get(tn.hanh_dong) || {};
    const bang = { ...nhap, ...nen };
    for (const { ten: t } of ts) {
      if (bang[t] === undefined) {
        const gt = giaTriThamSo(tb, tn, t);
        if (gt !== undefined) bang[t] = gt;
      }
    }
    bang[ten] = giaTri;
    const batBuoc = Array.isArray(tn.tham_so?.required) ? tn.tham_so.required : [];
    const thieu = batBuoc.filter((t) => bang[t] === undefined);
    if (thieu.length) {
      nhapThamSo.set(tn.hanh_dong, { ...nhap, [ten]: giaTri });
      return { tham: null, thieu };
    }
    nhapThamSo.delete(tn.hanh_dong);
    return { tham: bang, thieu: [] };
  }
  function baoThieu(tn, thieu) {
    const nhan = thieu.map((t) => nhanThamSo(tb, tn, t).toLowerCase());
    thongBao(`Còn thiếu ${nhan.join(', ')}. Anh chọn thêm nhé.`);
  }
  async function guiThamSo(tn, ten, giaTri) {
    const { tham, thieu } = chuanBiThamSo(tn, ten, giaTri);
    if (!tham) { baoThieu(tn, thieu); return false; }
    const ok = await gui(tn.hanh_dong, tham);
    if (!ok && !henDs.has(tn.hanh_dong)
      && ttGui.thamCho.get(tn.hanh_dong) === tham
      && !ttGui.hangCho.has(tn.hanh_dong)) ttGui.thamCho.delete(tn.hanh_dong);
    return ok;
  }
  function henGuiThamSo(tn, ten, giaTri, ms, xong) {
    const { tham, thieu } = chuanBiThamSo(tn, ten, giaTri);
    if (!tham) { baoThieu(tn, thieu); xong?.(false); return null; }
    const hanh = tn.hanh_dong;
    const moc = { hanh };
    henDs.set(hanh, moc);
    const ketThuc = (ok) => {
      if (henDs.get(hanh) !== moc) return;
      henDs.delete(hanh);
      if (!ok && ttGui.thamCho.get(hanh) === tham
        && !ttGui.hangCho.has(hanh)) ttGui.thamCho.delete(hanh);
      xong?.(ok);
    };
    gui(hanh, tham, ms, moc).then(ketThuc, () => ketThuc(false));
    return moc;
  }

  function nutBatTat() {
    const bat = dangBat(tb);
    return h('button', {
      class: `nut-icon-thiet-bi${bat ? ' bat' : ''}${matTin(tb) ? ' mat-tin' : ''}${ttGui.dangGui ? ' dang-xoay' : ''}`,
      type: 'button', 'data-bam': 'bat-tat', 'aria-pressed': String(bat),
      'aria-label': `${bat ? 'Tắt' : 'Bật'} ${tb.ten || ''}`,
      disabled: matTin(tb) || !coBatTat(tb) || !!tb.cho_xac_nhan,
      onclick: async () => {
        if (dongRoi || !conSong() || ttGui.dangGui || ttGui.dangXuLy || khoaGui.has(tb.id)) return;
        if (!layMoiNhat() || tb.cho_xac_nhan || matTin(tb) || !coBatTat(tb)) return;
        xoaLoi();
        let daMat = false;
        try {
          const { ban, kq } = await lenhDocQuyen(tb.id, async () => {
            khoaGui.add(tb.id);
            try {
              return await batTatThietBi(tb, thongBao, tuyChon.layMoiNhat,
                () => conSong() && !dongRoi);
            } finally { khoaGui.delete(tb.id); }
          });
          if (ban || !conSong()) return;
          if (kq?.tb) capNhat(kq.tb, kq.lucDoc);
          else if (!layMoiNhat()) daMat = true;
        } catch (e) { baoLoi(e); }
        finally {
          if (conSong()) tuyChon.khiXongLenh?.(idThietBi);
          if (daMat) pPopup?.dong();
          else if (!dongRoi && conSong()) ve();
        }
      },
    }, bieuTuong(bieuTuongThietBi(tb), 24));
  }

  function menuBaCham() {
    const thanMenu = h('div', { class: 'menu-thiet-bi' },
      h('button', {
        class: 'nut', type: 'button',
        onclick: () => { pMenu.dong(); doiPhong(); },
      }, 'Đổi phòng'));
    const pMenu = dangKyHop(popup({ ten: tb.ten || 'Thiết bị', than: thanMenu }));
  }
  function doiPhong() {
    const phongDs = tuyChon.phongDs || [];
    const oPhong = phongDs.length
      ? h('select', { 'aria-label': 'Phòng' },
        h('option', { value: '' }, 'Chưa xếp phòng'),
        phongDs.map((p) => h('option', { value: p, selected: p === tb.khu }, p)))
      : h('input', { 'aria-label': 'Tên phòng', value: tb.khu || '', placeholder: 'Tên phòng' });
    if (phongDs.length) oPhong.value = tb.khu || '';
    const loiPhong = h('p', { class: 'chu-loi', role: 'alert' });
    const nutLuu = h('button', {
      class: 'nut nut-chinh', type: 'button',
      onclick: async () => {
        if (!conSong()) { p.dong(); return; }
        const khuGui = oPhong.value;
        oPhong.disabled = true;
        nutLuu.disabled = true;
        try {
          await datPhongThietBi(tb.id, khuGui);
          if (!conSong()) return;
          const hien = layMoiNhat();
          if (hien) capNhat({ ...hien, khu: khuGui }, Date.now());
          p.dong();
          if (!dongRoi) ve();
        } catch (e) {
          if (!conSong()) return;
          oPhong.disabled = false;
          nutLuu.disabled = false;
          loiPhong.textContent = (e && [404, 405, 501].includes(e.ma))
            ? 'Chưa có trên bản này' : ((e && e.message) || 'Không lưu được.');
        }
      },
    }, 'Lưu');
    const p = dangKyHop(popup({
      ten: 'Đổi phòng',
      than: h('div', { class: 'xep-phong-don' }, h('p', {}, tb.ten || ''), oPhong, loiPhong),
      chan: [
        h('button', { class: 'nut', type: 'button', onclick: () => p.dong() }, 'Huỷ'),
        nutLuu,
      ],
    }));
  }

  function thanhKeo(tn, ten, s, nhan) {
    const min = Number(s.minimum ?? 0), max = Number(s.maximum ?? 100);
    const gtDau = Number(giaTriHien(tn, ten));
    const coGt = Number.isFinite(gtDau);
    const gt = coGt ? kep(gtDau, min, max) : min;
    const so = h('span', { class: 'so-tham-so' }, coGt ? soViet(gt) : '—');
    const keo = h('input', {
      type: 'range', min, max, step: buoc(s), value: gt,
      'data-tham-so': ten, 'aria-label': nhan,
    });
    keo.addEventListener('input', () => { so.textContent = soViet(Number(keo.value)); });
    keo.addEventListener('change', () => {
      guiThamSo(tn, ten, lamTronBuoc(Number(keo.value), s));
    });
    return h('div', { class: 'hang-tham-so' },
      h('span', { class: 'nhan-tham-so' }, nhan), keo, so);
  }
  function oXoThamSo(tn, ten, s, nhan) {
    const gt = giaTriHien(tn, ten);
    const nhanEnum = {};
    for (const phan of String(s.description || '').split(',')) {
      const i = phan.indexOf(':');
      if (i > 0) nhanEnum[phan.slice(0, i).trim()] = phan.slice(i + 1).trim();
    }
    const chuMuc = (v) => {
      const chu = nhanEnum[String(v)] || String(v);
      return chu ? chu[0].toUpperCase() + chu.slice(1) : chu;
    };
    const coGt = gt !== undefined && (s.enum || []).some((v) => String(v) === String(gt));
    const sel = h('select', { 'data-tham-so': ten, 'aria-label': nhan },
      coGt ? null : h('option', { value: '', selected: true }, 'Chưa rõ'),
      (s.enum || []).map((v) => h('option',
        { value: String(v), selected: coGt && String(v) === String(gt) }, chuMuc(v))));
    sel.value = coGt ? String(gt) : '';
    sel.addEventListener('change', () => {
      if (!sel.value) return;
      const goc = (s.enum || []).find((v) => String(v) === sel.value);
      guiThamSo(tn, ten, goc !== undefined ? goc : sel.value);
    });
    return h('div', { class: 'hang-tham-so' },
      h('span', { class: 'nhan-tham-so' }, nhan), sel);
  }
  function oMau(tn, ten, s, nhan) {
    const o = h('input', { type: 'color', 'data-tham-so': ten, 'aria-label': nhan });
    const mau = hexTuRgb(giaTriHien(tn, ten));
    if (mau) o.value = mau;
    o.addEventListener('change', () => guiThamSo(tn, ten,
      s.type === 'array' ? rgbTuHex(o.value) : o.value));
    return h('div', { class: 'hang-tham-so' },
      h('span', { class: 'nhan-tham-so' }, nhan), o);
  }
  function dieuKhienThamSo(tn, ten, s) {
    const nhan = nhanThamSo(tb, tn, ten);
    if (Array.isArray(s.enum)) return oXoThamSo(tn, ten, s, nhan);
    if (laSo(s) && Number.isFinite(s.minimum) && Number.isFinite(s.maximum)) {
      return thanhKeo(tn, ten, s, nhan);
    }
    if (laMau(ten, s)) return oMau(tn, ten, s, nhan);
    if (s.type === 'boolean') {
      const o = h('input', {
        type: 'checkbox', 'data-tham-so': ten, 'aria-label': nhan,
        checked: !!giaTriHien(tn, ten),
      });
      o.addEventListener('change', () => guiThamSo(tn, ten, o.checked));
      return h('label', { class: 'hang-tham-so' },
        h('span', { class: 'nhan-tham-so' }, nhan), o);
    }
    if (laSo(s) || s.type === 'string') {
      const o = h('input', {
        type: laSo(s) ? 'number' : 'text', 'data-tham-so': ten, 'aria-label': nhan,
        value: giaTriHien(tn, ten) ?? '',
      });
      const nut = h('button', {
        class: 'nut', type: 'button',
        onclick: () => guiThamSo(tn, ten, laSo(s) ? Number(o.value) : o.value),
      }, 'Gửi');
      return h('div', { class: 'hang-tham-so' },
        h('span', { class: 'nhan-tham-so' }, nhan), o, nut);
    }
    return null;
  }

  function veRem(tn, ten, s) {
    const min = Number(s.minimum ?? 0), max = Number(s.maximum ?? 100);
    const gtDau = Number(giaTriHien(tn, ten));
    const coGt = Number.isFinite(gtDau);
    const gt = coGt ? kep(gtDau, min, max) : min;
    const man = h('div', { class: 'man-rem' });
    const so = h('span', { class: 'so-tham-so' }, coGt ? `${soViet(gt, 0)}%` : '—');
    const datMan = (v) => {
      man.style.height = `${100 - ((v - min) / (max - min || 1)) * 100}%`;
    };
    datMan(gt);
    const keo = h('input', {
      type: 'range', class: 'thanh-doc', min, max, step: buoc(s), value: gt,
      'data-tham-so': ten, 'aria-label': 'Vị trí rèm',
    });
    keo.addEventListener('input', () => {
      datMan(Number(keo.value));
      so.textContent = `${soViet(Number(keo.value), 0)}%`;
    });
    keo.addEventListener('change', () => {
      guiThamSo(tn, ten, lamTronBuoc(Number(keo.value), s));
    });
    const nutTheo = (chu, hanh, giaTri) => h('button', {
      class: 'nut', type: 'button',
      onclick: () => {
        const co = tinhNangDuocPhep(tb).find((t) => t.hanh_dong === hanh);
        if (co && !thamSoCua(co).length) gui(hanh);
        else guiThamSo(tn, ten, giaTri);
      },
    }, chu);
    const coDung = tinhNangDuocPhep(tb).some((t) =>
      t.hanh_dong === 'dung' && !thamSoCua(t).length);
    return h('div', { class: 've-rem' },
      h('div', { class: 'cua-so' }, man),
      h('div', { class: 'cot-rem' }, keo, so),
      h('div', { class: 'hang-nut-rem' },
        nutTheo('Mở', 'mo', max),
        coDung ? h('button', {
          class: 'nut', type: 'button', onclick: () => gui('dung'),
        }, 'Dừng') : null,
        nutTheo('Đóng', 'dong', min)));
  }

  function veDieuHoa(tn, ten, s) {
    const min = Number(s.minimum ?? 16), max = Number(s.maximum ?? 30);
    const b = buoc(s, s.type === 'integer' ? 1 : 0.5);
    const khoa = `${tn.hanh_dong}:${ten}`;
    let muc = mucDangChinh.get(khoa);
    if (!muc) {
      const cho = ttGui.hangCho.get(tn.hanh_dong)?.tham?.[ten]
        ?? ttGui.thamCho.get(tn.hanh_dong)?.[ten]
        ?? ttGui.thamDangGui.get(tn.hanh_dong)?.[ten]
        ?? nhapThamSo.get(tn.hanh_dong)?.[ten];
      const gtDau = Number(cho ?? giaTriThamSo(tb, tn, ten));
      muc = { gt: Number.isFinite(gtDau) ? kep(gtDau, min, max) : null, hen: null, lan: 0 };
      mucDangChinh.set(khoa, muc);
    }
    const so = h('span', { class: 'so-dieu-hoa' },
      muc.gt === null ? '—' : `${soViet(muc.gt)}°C`);
    const doi = (delta) => {
      if (dongRoi || daChot || !conSong()) return;
      muc.gt = kep(Math.round(((muc.gt ?? min) + delta) / b) * b, min, max);
      so.textContent = `${soViet(muc.gt)}°C`;
      const lan = ++muc.lan;
      if (muc.hen) huyHen(muc.hen);
      muc.hen = henGuiThamSo(tn, ten, lamTronBuoc(muc.gt, s), 600, () => {
        if (muc.lan !== lan) return;
        muc.hen = null;
        if (mucDangChinh.get(khoa) === muc) mucDangChinh.delete(khoa);
        if (!dongRoi && conSong()) ve();
      });
    };
    return h('div', { class: 've-dieu-hoa' },
      h('button', {
        class: 'nut nut-icon', type: 'button', 'aria-label': 'Giảm nhiệt độ',
        onclick: () => doi(-b),
      }, '−'),
      so,
      h('button', {
        class: 'nut nut-icon', type: 'button', 'aria-label': 'Tăng nhiệt độ',
        onclick: () => doi(b),
      }, '+'));
  }

  function veLoa(tn, ten, s) {
    const min = Number(s.minimum ?? 0), max = Number(s.maximum ?? 100);
    const khoa = `${tn.hanh_dong}:${ten}`;
    let muc = mucLoa.get(khoa);
    if (!muc) {
      const cho = ttGui.hangCho.get(tn.hanh_dong)?.tham?.[ten]
        ?? ttGui.thamCho.get(tn.hanh_dong)?.[ten]
        ?? ttGui.thamDangGui.get(tn.hanh_dong)?.[ten]
        ?? nhapThamSo.get(tn.hanh_dong)?.[ten];
      const gtDau = Number(cho ?? giaTriThamSo(tb, tn, ten));
      muc = {
        phanTram: Number.isFinite(gtDau)
          ? kep(((gtDau - min) / (max - min || 1)) * 100, 0, 100) : 0,
        coGt: Number.isFinite(gtDau), henPhim: null, lan: 0, truocKeo: null,
        choTruocKeo: null,
      };
      mucLoa.set(khoa, muc);
    }
    const vongTron = 2 * Math.PI * 80;
    const cung = document.createElementNS('http://www.w3.org/2000/svg', 'circle');
    const nen = document.createElementNS('http://www.w3.org/2000/svg', 'circle');
    const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
    svg.setAttribute('viewBox', '0 0 180 180');
    svg.setAttribute('class', 'vong-am-luong');
    for (const [c, lop] of [[nen, 'vong-nen'], [cung, 'vong-chay']]) {
      c.setAttribute('cx', 90); c.setAttribute('cy', 90); c.setAttribute('r', 80);
      c.setAttribute('class', lop);
      svg.append(c);
    }
    cung.setAttribute('stroke-dasharray', `${vongTron * 0.75} ${vongTron}`);
    const so = h('span', { class: 'so-am-luong' },
      muc.coGt ? `${Math.round(muc.phanTram)}%` : '—');
    const vong = h('div', {
      class: 'vong-loa', 'data-vong': '', role: 'slider', tabindex: 0,
      'aria-label': 'Âm lượng', 'aria-valuemin': 0, 'aria-valuemax': 100,
      'aria-valuenow': Math.round(muc.phanTram),
    }, svg, h('div', { class: 'hinh-loa-giua' },
      hinhLoa(loaiHinh(tb), { phat: dangBat(tb) })), so);
    const veVong = () => {
      cung.setAttribute('stroke-dashoffset',
        String(vongTron * 0.75 * (1 - muc.phanTram / 100)));
      so.textContent = muc.coGt ? `${Math.round(muc.phanTram)}%` : '—';
      vong.setAttribute('aria-valuenow', String(Math.round(muc.phanTram)));
    };
    veVong();
    const giaTriMuc = () => kep(
      lamTronBuoc(min + (muc.phanTram / 100) * (max - min), s), min, max);
    const xongChinh = (lan) => {
      if (lan !== muc.lan || muc.henPhim || mucLoa.get(khoa) !== muc) return;
      mucLoa.delete(khoa);
      if (!dongRoi && conSong()) ve();
    };
    let keo = false;
    const tuDiem = (e) => {
      const r = vong.getBoundingClientRect();
      const dx = e.clientX - (r.left + r.width / 2);
      const dy = e.clientY - (r.top + r.height / 2);
      const goc = Math.atan2(dy, dx) * 180 / Math.PI;
      let tu = goc - 135;
      if (tu < 0) tu += 360;
      muc.phanTram = tu > 270 ? (tu < 315 ? 100 : 0) : kep((tu / 270) * 100, 0, 100);
      muc.coGt = true;
      veVong();
    };
    // Huỷ kéo: KHÔNG dựng lại lệnh từ bản sao. Mục chờ cùng hành động
    // chưa từng bị huỷ khi bắt đầu kéo, chỉ bị tạm dừng hẹn, nên thả
    // hẹn cho chính mục đó gửi với lần duyệt và tham số mới nhất của
    // nó (kể cả lựa chọn người dùng đổi trong lúc kéo). Mục đã bị huỷ
    // vì mất tín hiệu/cần xác nhận/bị gỡ thì không còn trong hàng chờ
    // và không được hồi sinh.
    const huyKeo = (veLai = true) => {
      if (!keo) return;
      keo = false;
      huyKeoDs.delete(huyKeo);
      const cho = muc.choTruocKeo;
      muc.truocKeo = null;
      muc.choTruocKeo = null;
      muc.lan++;
      if (mucLoa.get(khoa) === muc) mucLoa.delete(khoa);
      if (cho && ttGui.hangCho.get(tn.hanh_dong) === cho && cho.hen === 'keo') {
        cho.hen = null;
        tiepHangChoThietBi(idThietBi);
      }
      if (veLai && !dongRoi && conSong()) ve();
    };
    vong.addEventListener('pointerdown', (e) => {
      if (dongRoi || daChot || !conSong() || matTin(tb) || tb.cho_xac_nhan) return;
      const thamDangGui = ttGui.thamDangGui.get(tn.hanh_dong);
      const gtHieuLuc = Number(thamDangGui?.[ten] ?? giaTriThamSo(tb, tn, ten));
      muc.truocKeo = Number.isFinite(gtHieuLuc)
        ? { phanTram: kep(((gtHieuLuc - min) / (max - min || 1)) * 100, 0, 100), coGt: true, gt: gtHieuLuc }
        : { phanTram: 0, coGt: false, gt: undefined };
      if (muc.henPhim) { henDs.delete(tn.hanh_dong); muc.henPhim = null; }
      // Giữ nguyên mục chờ cùng hành động cùng lần duyệt của nó; chỉ
      // tạm dừng hẹn để nó không gửi mức cũ giữa lúc kéo. Thả tay thì
      // guiThamSo ghép tham số độc lập của mục này với mức mới; huỷ
      // kéo thì thả hẹn cho mục này gửi như đã duyệt.
      const cho = ttGui.hangCho.get(tn.hanh_dong) || null;
      muc.choTruocKeo = cho;
      if (cho && cho.hen !== null && cho.hen !== 'keo') {
        if (typeof cho.hen === 'number') clearTimeout(cho.hen);
        cho.hen = 'keo';
      }
      muc.lan++;
      keo = true;
      huyKeoDs.add(huyKeo);
      vong.setPointerCapture?.(e.pointerId);
      tuDiem(e);
    });
    vong.addEventListener('pointermove', (e) => { if (keo) tuDiem(e); });
    vong.addEventListener('pointerup', () => {
      if (!keo) return;
      keo = false;
      huyKeoDs.delete(huyKeo);
      muc.truocKeo = null;
      // Giữ mục chờ đã duyệt trước lúc kéo tới khi biết mức mới có
      // được duyệt không: mức mới bị huỷ thì thả hẹn 'keo' cho đúng
      // mục đó gửi; mức mới được duyệt thì gui đã dùng lại chính mục
      // đó với mức mới nên điều kiện dưới không còn đúng.
      const choTruocKeo = muc.choTruocKeo;
      muc.choTruocKeo = null;
      const lan = ++muc.lan;
      guiThamSo(tn, ten, giaTriMuc()).then((ok) => {
        if (!ok && choTruocKeo
          && ttGui.hangCho.get(tn.hanh_dong) === choTruocKeo
          && choTruocKeo.hen === 'keo') {
          choTruocKeo.hen = null;
          tiepHangChoThietBi(idThietBi);
        }
        xongChinh(lan);
      }, () => xongChinh(lan));
    });
    vong.addEventListener('pointercancel', () => huyKeo(true));
    vong.addEventListener('keydown', (e) => {
      if (dongRoi || daChot || !conSong() || matTin(tb) || tb.cho_xac_nhan) return;
      const buocPhim = {
        ArrowRight: 5, ArrowUp: 5, ArrowLeft: -5, ArrowDown: -5,
      }[e.key];
      if (!buocPhim) return;
      e.preventDefault();
      muc.phanTram = kep(muc.phanTram + buocPhim, 0, 100);
      muc.coGt = true;
      veVong();
      const lan = ++muc.lan;
      if (muc.henPhim) huyHen(muc.henPhim);
      let moc = null;
      moc = henGuiThamSo(tn, ten, giaTriMuc(), 300, () => {
        if (muc.henPhim !== moc) return;
        muc.henPhim = null;
        xongChinh(lan);
      });
      muc.henPhim = moc;
    });
    const hanhChinh = dangBat(tb) ? 'tam_dung' : 'phat';
    const hanhDuPhong = dangBat(tb) ? 'phat' : 'tam_dung';
    const coHanh = (hanh) => tinhNangDuocPhep(tb).some((t) => t.hanh_dong === hanh);
    const dsHanh = [
      [coHanh(hanhChinh) ? hanhChinh : hanhDuPhong, dangBat(tb) ? 'dung' : 'phat'],
      ['dung', 'dong'],
    ];
    const nutPhatDung = dsHanh.map(([hanh, icon]) => {
      const tn2 = tinhNangDuocPhep(tb).find((t) => t.hanh_dong === hanh);
      if (!tn2) return null;
      return h('button', {
        class: 'nut', type: 'button', onclick: () => gui(hanh),
      }, bieuTuong(icon, 18), nhanHanhDong(tn2));
    }).filter(Boolean);
    return h('div', { class: 've-loa' }, vong,
      nutPhatDung.length ? h('div', { class: 'hang-nut-loa' }, nutPhatDung) : null);
  }

  function veCamBien() {
    const tt = tb.trang_thai || {};
    const chip = [h('span', {
      class: 'chip-chi-so', 'data-chi-so': deviceClass(tb) || 'cam-bien',
    }, bieuTuong(bieuTuongThietBi(tb), 18), chuTrangThai(tb))];
    for (const [k, v] of Object.entries(tt)) {
      if (['gia_tri', 'don_vi', 'hop_le', 'luc', 'mat_ket_noi'].includes(k)) continue;
      if (typeof v === 'number') chip.push(h('span', {
        class: 'chip-chi-so',
      }, `${k.replace(/_/g, ' ')} ${soViet(v)}`));
    }
    const luc = tt.luc ? new Date(tt.luc) : null;
    const vungBieuDo = h('div', { class: 'vung-bieu-do' },
      h('p', { class: 'chu-phu' }, 'Đang tải lịch sử…'));
    (async () => {
      try {
        const den = new Date(), tu = new Date(den.getTime() - 24 * 3600 * 1000);
        const { j } = await K.goi(`api/thiet-bi/${encodeURIComponent(tb.id)}/lich-su?tu=${encodeURIComponent(tu.toISOString())}&den=${encodeURIComponent(den.toISOString())}`);
        const ds = Array.isArray(j) ? j : (j?.diem || j?.lich_su || j?.muc || []);
        const diem = ds.map((d) => Number(d.gia_tri ?? d.value ?? d.so)).filter(Number.isFinite);
        if (!vungBieuDo.isConnected || dongRoi || !conSong()) return;
        if (diem.length < 2) {
          vungBieuDo.replaceChildren(h('p', {
            class: 'chu-phu',
          }, 'Chưa có dữ liệu lịch sử.'));
          return;
        }
        const min = Math.min(...diem), max = Math.max(...diem);
        const khoang = (max - min) || 1;
        const duong = diem.map((v, i) =>
          `${(i / (diem.length - 1)) * 300},${76 - ((v - min) / khoang) * 68}`).join(' ');
        const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
        svg.setAttribute('viewBox', '0 0 300 84');
        svg.setAttribute('class', 'bieu-do-cam-bien');
        svg.setAttribute('role', 'img');
        svg.setAttribute('aria-label', 'Biểu đồ 24 giờ qua');
        const poly = document.createElementNS('http://www.w3.org/2000/svg', 'polyline');
        poly.setAttribute('points', duong);
        svg.append(poly);
        vungBieuDo.replaceChildren(svg,
          h('p', { class: 'chu-phu' },
            `Thấp nhất ${soViet(min)} · Cao nhất ${soViet(max)}`));
      } catch (e) {
        if (!vungBieuDo.isConnected || dongRoi || !conSong()) return;
        vungBieuDo.replaceChildren(h('p', { class: 'chu-phu' },
          [404, 405, 501].includes(e?.ma)
            ? 'Chưa có trên bản này' : ((e && e.message) || 'Không tải được lịch sử.')));
      }
    })();
    return h('div', { class: 'phan-cam-bien' },
      h('div', { class: 'hang-chip' }, chip),
      luc && !Number.isNaN(luc.getTime())
        ? h('p', { class: 'chu-phu' },
          `Cập nhật ${luc.getHours()}:${String(luc.getMinutes()).padStart(2, '0')}`)
        : null,
      vungBieuDo);
  }

  function ve() {
    if (dongRoi || !conSong()) return;
    if (dangTuongTac) { veCho = true; return; }
    canVeLai = false;
    if (!tb.cho_xac_nhan) {
      datLaiXacNhan(ttGui);
    } else if (ttGui.xacNhanDaGui && ttGui.xacNhanBam !== tb.bam_dinh_nghia) {
      datLaiXacNhan(ttGui);
    }
    const boPhong = window.matchMedia('(max-width: 767px)').matches
      && ((tb.khu && tb.khu === tuyChon.phongDangXem)
        || (!tb.khu && tuyChon.phongDangXem === '__chua_xep__'));
    dauEl.replaceChildren(
      coBatTat(tb) || !laCamBien(tb) ? nutBatTat()
        : h('span', { class: 'nut-icon-thiet-bi' }, bieuTuong(bieuTuongThietBi(tb), 24)),
      h('div', { class: 'chu-trang-thai-popup' },
        h('div', { class: 'ten-popup-thiet-bi' }, tb.ten || 'Thiết bị'),
        h('div', { class: 'chu-phu' },
          boPhong ? chuTrangThai(tb) : `${chuTrangThai(tb)} · ${tb.khu || 'Chưa xếp phòng'}`)),
      h('button', {
        class: 'nut nut-icon', type: 'button', 'aria-label': 'Thêm lựa chọn',
        onclick: menuBaCham,
      }, bieuTuong('ba-cham')));
    const phan = [loiEl];
    if (tb.cho_xac_nhan) {
      const daGuiBamNay = ttGui.xacNhanDaGui
        && ttGui.xacNhanBam === tb.bam_dinh_nghia;
      const nutXacNhan = h('button', {
        class: 'nut nut-chinh', type: 'button', 'data-bam': 'xac-nhan',
        disabled: ttGui.xacNhanDangGui,
        onclick: async () => {
          if (ttGui.xacNhanDangGui || dongRoi || !conSong()) return;
          if (!layMoiNhat() || !tb.cho_xac_nhan) return;
          const bam = tb.bam_dinh_nghia;
          const luotXacNhan = ttGui.xacNhanLuot;
          const daGui = ttGui.xacNhanDaGui && ttGui.xacNhanBam === bam;
          ttGui.xacNhanDangGui = true;
          nutXacNhan.disabled = true;
          xoaLoi();
          try {
            if (!daGui) {
              await xacNhanThietBi(tb.id, bam);
              if (ttGui.xacNhanLuot === luotXacNhan) {
                ttGui.xacNhanDaGui = true;
                ttGui.xacNhanBam = bam;
              }
            }
            const lucDoc = Date.now();
            const moi = await docThietBi(tb.id);
            if (moi && conSong()) capNhat(moi, lucDoc);
            if (moi && !moi.cho_xac_nhan) {
              datLaiXacNhan(ttGui);
            } else if (moi && moi.bam_dinh_nghia !== bam) {
              datLaiXacNhan(ttGui);
            }
          } catch (e) {
            if (ttGui.xacNhanLuot === luotXacNhan
              && ttGui.xacNhanDaGui && ttGui.xacNhanBam === bam) {
              nutXacNhan.textContent = 'Đọc lại';
              baoLoi(new Error('Đã xác nhận, nhưng chưa đọc lại được trạng thái. Anh bấm Đọc lại nhé.'));
            } else baoLoi(e);
          } finally {
            ttGui.xacNhanDangGui = false;
            nutXacNhan.disabled = false;
            if (!dongRoi && conSong()) ve();
          }
        },
      }, daGuiBamNay ? 'Đọc lại' : 'Xác nhận');
      phan.push(h('div', { class: 'hang-xac-nhan' },
        h('span', {}, 'Cần anh xác nhận'), nutXacNhan));
    }
    const coRem = tinhNangDuocPhep(tb).some((tn) => thamSoCua(tn)
      .some(({ ten, schema }) => laViTriRem(tn, ten) && laSo(schema)));
    const coLoa = tinhNangDuocPhep(tb).some((tn) => thamSoCua(tn)
      .some(({ ten, schema }) => laAmLuong(tn, ten) && laSo(schema)));
    const boQua = new Set(['bat', 'tat']);
    if (coRem) for (const x of ['mo', 'dung', 'dong']) boQua.add(x);
    if (coLoa) for (const x of ['phat', 'tam_dung', 'dung']) boQua.add(x);
    const daDung = new Set();
    const nutThuong = [];
    for (const tn of tinhNangDuocPhep(tb)) {
      if (boQua.has(tn.hanh_dong)) continue;
      const ts = thamSoCua(tn).filter(({ ten, schema }) => !phucTap(ten, schema));
      if (thamSoCua(tn).length && !ts.length) continue;
      if (!ts.length) {
        nutThuong.push(h('button', {
          class: 'nut', type: 'button', onclick: () => gui(tn.hanh_dong),
        }, nhanHanhDong(tn)));
        continue;
      }
      for (const { ten, schema } of ts) {
        const khoa = `${tn.hanh_dong}:${ten}`;
        if (daDung.has(khoa)) continue;
        daDung.add(khoa);
        let el = null;
        if (laViTriRem(tn, ten) && laSo(schema)) el = veRem(tn, ten, schema);
        else if (laNhietDoDat(tn, ten) && laSo(schema)) el = veDieuHoa(tn, ten, schema);
        else if (laAmLuong(tn, ten) && laSo(schema)) el = veLoa(tn, ten, schema);
        else el = dieuKhienThamSo(tn, ten, schema);
        if (el) phan.push(el);
      }
    }
    if (nutThuong.length) phan.push(h('div', { class: 'hang-nut-thiet-bi' }, nutThuong));
    if (laCamBien(tb)) phan.push(veCamBien());
    than.replaceChildren(...phan);
    if (tb.cho_xac_nhan || matTin(tb)) {
      than.querySelectorAll('button, input, select').forEach((el) => {
        if (el.dataset.bam !== 'xac-nhan') el.disabled = true;
      });
      than.querySelectorAll('[data-vong]').forEach((el) => {
        el.removeAttribute('tabindex');
        el.setAttribute('aria-disabled', 'true');
      });
    }
  }

  ve();
  const p = popup({ ten: tb.ten || 'Thiết bị', than, rong: 560 });
  pPopup = p;
  p.tbId = tb.id;
  p.phanTu.classList.add('popup-thiet-bi');
  p.chotLenh = guiNgayHen;
  const dongGoc = p.dong.bind(p);
  p.dong = () => { guiNgayHen(); dongGoc(); };
  p.phanTu.addEventListener('close', () => {
    guiNgayHen();
    dongRoi = true;
    ngheXongLenh.delete(ngheXong);
    window.removeEventListener('pointerup', khiThaTay);
    window.removeEventListener('pointercancel', khiThaTay);
  }, { once: true });
  p.capNhatTb = (moi, lucDoc) => {
    if (!moi || moi.id !== idThietBi || dongRoi || !conSong()) return;
    const luc = lucDoc || Date.now();
    if (luc < lucDocHienTai) return;
    lucDocHienTai = luc;
    ghiNhanMoiNhat(idThietBi, moi, luc);
    tb = moi;
    if (!tb.cho_xac_nhan || (ttGui.xacNhanDaGui
      && ttGui.xacNhanBam !== tb.bam_dinh_nghia)) {
      datLaiXacNhan(ttGui);
    }
    // Số thật vừa đọc về thắng mức nhớ theo từng hành động: hành động
    // nào không còn chờ, không đang gửi chính nó, không hẹn gộp và
    // không đang kéo thì xoá mức nhớ của nó, kể cả khi một lệnh độc
    // lập khác (Phát) đang chạy. Hành động đang dở giữ nguyên mức.
    // Xoá mức nhớ mà chưa vẽ lại được (lệnh khác đang chạy) thì ghi
    // cờ canVeLai: vòng đang hiện vẫn giữ biến mức cũ, nên khi lệnh
    // đang chạy kết thúc, kể cả hỏng và thuộc hành động khác,
    // ngheXong phải vẽ lại dù hành động đó không có mức nhớ riêng.
    let daXoaMuc = false;
    if (!huyKeoDs.size) {
      for (const bang of [mucLoa, mucDangChinh]) {
        for (const [khoa, muc] of [...bang]) {
          const hanh = khoa.slice(0, khoa.indexOf(':'));
          if (ttGui.hangCho.has(hanh) || ttGui.thamCho.has(hanh)
            || ttGui.thamDangGui.has(hanh) || henDs.has(hanh)
            || muc.henPhim || muc.hen) continue;
          bang.delete(khoa);
          daXoaMuc = true;
        }
      }
    }
    if (!ttGui.dangGui && !henDs.size) ve();
    else if (matTin(tb) || tb.cho_xac_nhan) ve();
    else if (daXoaMuc) canVeLai = true;
  };
  const dauPopup = p.phanTu.querySelector('.popup-dau');
  if (dauPopup) {
    dauPopup.querySelector('.tieu-de')?.classList.add('an-tieu-de-popup');
    const nutX = dauPopup.querySelector('.nut-dong-popup');
    dauPopup.insertBefore(dauEl, nutX || null);
  }
  return p;
}
