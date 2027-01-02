// Tab Theo phòng: chỉ số, điều khiển, cảm biến và cảnh.
// Hỏi lại mỗi 10 giây khi trang đang hiện. Chỉ thay thẻ đổi.
import { h, bieuTuong, popup, toast, trong, baoLoi } from '../bo-phan.js';
import { moPopupThietBi, tiepHangChoThietBi, capNhatTrangThaiXacNhan, capNhatDanhSachThietBi, danhDauHetPhienTab, lenhDocQuyen } from './popup.js';
import { moXepPhong } from './xep-phong.js';
import {
  nhomCua, laDieuKhien, laCamBien, laCanh, sapXepDieuKhien, sapXepTen,
  bieuTuongThietBi, chuTrangThai, dangBat, matTin, coBatTat, deviceClass,
  batTatThietBi, guiVaCho, xacNhanNeuCan, nguyHiem, nhanHanhDong, soViet,
  tinhNangDuocPhep, timTinhNang, trangThaiBat, hoiDangKy, datDangKyHopXacNhan,
  goDangKyHopXacNhan,
} from './chung.js';

const K = window.Khung;
const KHOA_PHONG = 'web2api_phong';
const CHUA_XEP = '__chua_xep__';
const CA_NHA = '__ca_nha__';

export async function ve(cho, nguCanh) {
  let song = true;
  // Thẻ phiên của lần mở tab này: mọi mục lệnh chờ sinh ra trong
  // phiên đều mang thẻ này, kể cả của popup đã đóng, để lúc rời
  // tab đánh dấu hết phiên cho tất cả.
  const phienTab = {};
  let ds = [];
  let loiModule = null;
  let phong = null;
  let tim = '';
  let hienMoiThu = false;
  let gioiHan = 60;
  const dangGui = new Set();
  const theTheoId = new Map();
  const chipTheoMa = new Map();
  let idChipHienTai = [];
  const phienTb = new Map();
  const lucCapNhat = new Map();
  let dangNap = false;
  let luotNap = 0;
  let observer = null;
  const hopThoai = new Set();
  let popupDangMo = null;

  const theoDoiHop = (p) => {
    if (!p) return p;
    if (!song) {
      p.dong?.();
      return p;
    }
    hopThoai.add(p);
    p.phanTu?.addEventListener('close', () => hopThoai.delete(p), { once: true });
    return p;
  };

  const theDangKy = datDangKyHopXacNhan(theoDoiHop);

  const oPhong = h('select', { 'data-chon-phong': '', 'aria-label': 'Chọn phòng' });
  const oTim = h('input', {
    type: 'search', class: 'o-nhap', 'aria-label': 'Tìm thiết bị',
    placeholder: window.matchMedia('(max-width: 767px)').matches ? 'Tìm' : 'Tìm thiết bị',
  });
  const nutBaCham = h('button', {
    class: 'nut nut-icon', type: 'button', 'aria-label': 'Thêm lựa chọn',
  }, bieuTuong('ba-cham'));
  const hangTren = h('div', { class: 'hang-tren-nha' }, oPhong, oTim, nutBaCham);
  const vungCanhBao = h('div', {});
  const vungLoiNap = h('div', {});
  const vungChip = h('div', { class: 'hang-chip-nha' });
  const vungThan = h('div', { class: 'than-nha' });
  cho.replaceChildren(h('div', { class: 'trang-nha' },
    hangTren, vungCanhBao, vungLoiNap, vungChip, vungThan));
  nguCanh.datNutPhu(h('span', {}));

  const khoaLoc = () => `web2api_nha_loc_${phong}`;

  function luuLoc() {
    if (!phong) return;
    try {
      sessionStorage.setItem(khoaLoc(), JSON.stringify({ tim, hienMoiThu }));
    } catch { /* Trình duyệt không cho lưu. */ }
  }

  function khoiPhucLoc() {
    tim = '';
    hienMoiThu = false;
    try {
      const loc = JSON.parse(sessionStorage.getItem(khoaLoc()) || 'null');
      if (loc) {
        tim = loc.tim || '';
        hienMoiThu = !!loc.hienMoiThu;
      }
    } catch { /* Dùng lựa chọn ban đầu. */ }
    oTim.value = tim;
  }

  const phongDs = () => [...new Set(ds.map((t) => t.khu).filter(Boolean))]
    .sort((a, b) => a.localeCompare(b, 'vi'));
  const lienQuan = (t) => nhomCua(t) !== null;
  const trongPhong = (t, p = phong) => p === CA_NHA
    || (p === CHUA_XEP ? !t.khu : t.khu === p);
  const khopTim = (t) => !tim || K.boDau(String(t.ten || '')).toLowerCase()
    .includes(K.boDau(tim).toLowerCase());

  function chonPhongBanDau() {
    let nho = null;
    try {
      nho = sessionStorage.getItem(KHOA_PHONG);
    } catch { /* Dùng phòng có nhiều thiết bị nhất. */ }
    const dsPhong = phongDs();
    if (nho && (nho === CA_NHA || nho === CHUA_XEP || dsPhong.includes(nho))) return nho;
    let tot = null, nhieu = -1;
    for (const p of dsPhong) {
      const n = ds.filter((t) => t.khu === p && lienQuan(t)).length;
      if (n > nhieu) {
        nhieu = n;
        tot = p;
      }
    }
    return tot || CA_NHA;
  }

  let chuKyPhong = '';

  function veOPhong() {
    const chuaXep = ds.filter((t) => !t.khu && lienQuan(t)).length;
    const muc = [
      { gt: CA_NHA, chu: 'Cả nhà' },
      ...phongDs().map((p) => ({ gt: p, chu: p })),
      { gt: CHUA_XEP, chu: `Chưa xếp phòng (${chuaXep})` },
    ];
    const chuKy = muc.map((m) => `${m.gt}=${m.chu}`).join('|');
    if (chuKy !== chuKyPhong) {
      chuKyPhong = chuKy;
      oPhong.replaceChildren(...muc.map((m) => h('option', { value: m.gt }, m.chu)));
    }
    oPhong.value = phong;
  }

  function capNhatTb(moi, tuHoiDinhKy = false, lucDoc) {
    if (!song || !moi?.id) return null;
    const i = ds.findIndex((t) => t.id === moi.id);
    const cu = i >= 0 ? ds[i] : null;
    const luc = lucDoc || Date.now();
    const lucCu = lucCapNhat.get(moi.id) || 0;

    if (luc < lucCu) {
      const the = theTheoId.get(moi.id);
      if (the && cu) veThe(the, cu);
      return cu;
    }

    if (!tuHoiDinhKy && !cu) return null;

    // Truyền lúc BẮT ĐẦU đọc, không lấy lúc nhận (lỗi 3).
    capNhatTrangThaiXacNhan([moi], luc);
    lucCapNhat.set(moi.id, luc);
    if (!tuHoiDinhKy) {
      phienTb.set(moi.id, (phienTb.get(moi.id) || 0) + 1);
    }
    if (i >= 0) ds[i] = moi;
    else ds.push(moi);

    const the = theTheoId.get(moi.id);
    if (the) veThe(the, moi);
    popupDangMo?.capNhatTb?.(moi, luc);

    const idChipTruoc = idChipHienTai.join('|');
    veChip();
    if ((cu?.khu ?? undefined) !== moi.khu
      || (laCamBien(moi) && cu && matTin(cu) !== matTin(moi))
      || idChipTruoc !== idChipHienTai.join('|')) {
      veOPhong();
      veThan();
    }
    return moi;
  }

  function moPopup(tb) {
    if (!song || !tb || matTin(tb)) return;
    const p = theoDoiHop(moPopupThietBi(tb, {
      capNhat: capNhatTb,
      // Lúc bắt đầu đọc ra bản tb này, để popup không nâng mốc cũ.
      lucDoc: lucCapNhat.get(tb.id) || 0,
      phongDs: phongDs(),
      phongDangXem: phong,
      phien: phienTab,
      layMoiNhat: (id) => ds.find((t) => t.id === id),
      khoaGui: dangGui,
      conSong: () => song,
      dangKyHop: theoDoiHop,
      khiXongLenh: (id) => {
        if (!song) return;
        const hien = ds.find((t) => t.id === id);
        const the = theTheoId.get(id);
        if (the && hien) veThe(the, hien);
        veChip();
      },
    }));
    popupDangMo = p;
    p.phanTu.addEventListener('close', () => {
      if (popupDangMo === p) popupDangMo = null;
    }, { once: true });
  }

  function nhaKhoa(id) {
    dangGui.delete(id);
    try {
      if (!song) return;
      const hien = ds.find((t) => t.id === id);
      const the = theTheoId.get(id);
      if (the && hien) veThe(the, hien);
    } finally {
      tiepHangChoThietBi(id);
    }
  }

  async function bamBatTat(tb) {
    if (!song || !tb || matTin(tb)) return;
    if (tb.cho_xac_nhan) {
      moPopup(tb);
      return;
    }
    if (dangGui.has(tb.id)) return;
    try {
      // Qua khoá chung theo thiết bị: lệnh phiên cũ đang gửi hay
      // đang đọc kiểm tra thì không chen ngang; mức chờ gộp cũ bị
      // huỷ vì bấm bật/tắt là ý sau cùng.
      const { ban, kq } = await lenhDocQuyen(tb.id, async () => {
        dangGui.add(tb.id);
        const the = theTheoId.get(tb.id);
        const hien = ds.find((t) => t.id === tb.id) || tb;
        if (the) veThe(the, hien);
        try {
          return await batTatThietBi(
            hien,
            (chu) => { if (song) toast(chu); },
            (id) => ds.find((t) => t.id === id),
            () => song,
          );
        } finally {
          nhaKhoa(tb.id);
        }
      });
      if (ban) return;
      if (song && kq?.tb) capNhatTb(kq.tb, false, kq.lucDoc);
    } catch (e) {
      if (song) toast((e && e.message) || 'Không làm được, anh thử lại nhé.');
    } finally {
      if (song) veChip();
    }
  }

  function chuTrangThaiThe(tb) {
    const chu = chuTrangThai(tb);
    if (!window.matchMedia('(max-width: 767px)').matches) return chu;
    const i = chu.indexOf(' · ');
    if (i > 0 && /\d/.test(chu.slice(i + 3))) return chu.slice(i + 3);
    return chu
      .replace('Cần anh xác nhận', 'Cần xác nhận')
      .replace(/^Có người, \d+ phút$/, 'Có người')
      .replace(/^Đang mở (\d+) phút$/, 'Mở $1 phút')
      .replace(/^Vắng từ /, 'Vắng ')
      .replace('Đang mở khoá', 'Mở khoá')
      .replace('Chưa rõ trạng thái', 'Chưa rõ');
  }

  function veThe(the, tb) {
    const bat = dangBat(tb);
    const mat = matTin(tb);
    const gui = dangGui.has(tb.id);
    the.dataset.thietBi = tb.id;
    the.className = `the-thiet-bi${bat ? ' bat' : ''}${mat ? ' mat-tin' : ''}`;
    const coBat = coBatTat(tb) && laDieuKhien(tb);
    if (!the._nutIcon || the._coBat !== coBat) {
      the._coBat = coBat;
      the._nutIcon = h('button', { type: 'button' });
      the._nutMo = h('button', {
        class: 'vung-mo-popup', type: 'button', 'data-bam': 'mo-popup',
        onclick: () => moPopup(ds.find((t) => t.id === the.dataset.thietBi) || tb),
      }, h('span', { class: 'ten-thiet-bi' }),
      h('span', { class: 'chu-phu dong-nho-thiet-bi' }));
      the.replaceChildren(the._nutIcon, the._nutMo);
    }
    const nutIcon = the._nutIcon;
    nutIcon.className = `nut-icon-thiet-bi${bat ? ' bat' : ''}${mat ? ' mat-tin' : ''}${gui ? ' dang-xoay' : ''}`;
    nutIcon.disabled = mat;
    nutIcon.setAttribute('aria-disabled', String(mat || gui));
    nutIcon.replaceChildren(bieuTuong(bieuTuongThietBi(tb), 22));
    if (coBat) {
      nutIcon.dataset.bam = 'bat-tat';
      nutIcon.setAttribute('aria-pressed', String(bat));
      nutIcon.setAttribute('aria-label', `${bat ? 'Tắt' : 'Bật'} ${tb.ten || ''}`);
      nutIcon.onclick = () => bamBatTat(ds.find((t) => t.id === tb.id) || tb);
    } else {
      nutIcon.dataset.bam = 'mo-popup';
      nutIcon.removeAttribute('aria-pressed');
      nutIcon.setAttribute('aria-label', `Mở ${tb.ten || 'thiết bị'}`);
      nutIcon.onclick = () => moPopup(ds.find((t) => t.id === tb.id) || tb);
    }
    const nutMo = the._nutMo;
    nutMo.disabled = mat;
    nutMo.setAttribute('aria-label', `Mở ${tb.ten || 'thiết bị'}`);
    nutMo.children[0].textContent = tb.ten || 'Thiết bị';
    nutMo.children[1].textContent = gui && !mat ? 'Đang gửi…' : chuTrangThaiThe(tb);
    return the;
  }

  function layThe(tb) {
    let the = theTheoId.get(tb.id);
    if (!the) {
      the = h('div', {});
      theTheoId.set(tb.id, the);
    }
    return veThe(the, tb);
  }

  function camBienPhong() {
    return ds.filter((t) => laCamBien(t) && trongPhong(t) && !matTin(t));
  }

  function veChip() {
    const cb = camBienPhong();
    const chip = [];
    const trungBinh = (dc) => {
      const nhom = new Map();
      for (const t of cb.filter((x) => deviceClass(x) === dc)) {
        const g = t.trang_thai?.gia_tri;
        if (g === null || g === undefined || g === '') continue;
        let so = Number(g);
        if (!Number.isFinite(so)) continue;
        let donVi = String(t.trang_thai?.don_vi || '').trim();
        if (dc === 'temperature' && /f/i.test(donVi)) {
          so = (so - 32) * 5 / 9;
          donVi = '°C';
        }
        if (dc === 'temperature' && !donVi) donVi = '°C';
        if (dc === 'humidity' && !donVi) donVi = '%';
        if (dc === 'illuminance' && !donVi) donVi = 'lux';
        if (!nhom.has(donVi)) nhom.set(donVi, []);
        nhom.get(donVi).push(so);
      }
      let tot = null;
      for (const [donVi, dsSo] of nhom) {
        if (!tot || dsSo.length > tot.dsSo.length) tot = { donVi, dsSo };
      }
      return tot ? {
        so: tot.dsSo.reduce((a, b) => a + b, 0) / tot.dsSo.length,
        donVi: tot.donVi,
      } : null;
    };
    const dauTien = (dc) => cb.find((t) => deviceClass(t) === dc
      && t.trang_thai?.gia_tri !== null && t.trang_thai?.gia_tri !== undefined
      && t.trang_thai?.gia_tri !== '');
    const nhiet = trungBinh('temperature');
    if (nhiet) chip.push({
      ma: 'nhiet-do', icon: 'nhiet-do',
      chu: `${soViet(nhiet.so)}${nhiet.donVi}`, tb: dauTien('temperature'),
    });
    const am = trungBinh('humidity');
    if (am) chip.push({
      ma: 'do-am', icon: 'do-am',
      chu: `${soViet(am.so, 0)}${am.donVi}`, tb: dauTien('humidity'),
    });
    const coNguoi = cb.filter((t) => ['occupancy', 'presence', 'motion'].includes(deviceClass(t)));
    if (coNguoi.length) {
      const thay = coNguoi.find((t) => dangBat(t) || t.trang_thai?.gia_tri === true);
      const vangRo = !thay && coNguoi.every((t) => trangThaiBat(t) === false);
      chip.push({
        ma: 'co-nguoi', icon: 'co-nguoi',
        chu: thay ? 'Có người' : vangRo ? 'Vắng' : 'Chưa rõ',
        tb: thay || coNguoi[0],
      });
    }
    const sang = trungBinh('illuminance');
    if (sang) chip.push({
      ma: 'anh-sang', icon: 'anh-sang',
      chu: `${soViet(sang.so, 0)} ${sang.donVi}`, tb: dauTien('illuminance'),
    });
    const nutChip = chip.slice(0, 4).map((c) => {
      let nut = chipTheoMa.get(c.ma);
      if (!nut) {
        nut = h('button', {
          class: 'chip-nha', type: 'button', 'data-chi-so': c.ma,
        }, bieuTuong(c.icon, 18), h('span', {}));
        chipTheoMa.set(c.ma, nut);
      }
      if (nut.children[1].textContent !== c.chu) nut.children[1].textContent = c.chu;
      nut.onclick = () => c.tb && moPopup(ds.find((t) => t.id === c.tb.id) || c.tb);
      return nut;
    });
    if (vungChip.children.length !== nutChip.length
      || nutChip.some((nut, i) => vungChip.children[i] !== nut)) {
      vungChip.replaceChildren(...nutChip);
    }
    idChipHienTai = chip.slice(0, 4).map((c) => c.tb?.id).filter(Boolean);
    return idChipHienTai;
  }

  async function tatCaPhong() {
    if (!song) return;
    const phongLucHoi = phong;
    const dsPhong = ds.filter((t) => trongPhong(t, phongLucHoi) && laDieuKhien(t));
    const boQua = dsPhong.filter((t) => dangBat(t) && t.rui_ro === 'ghi' && coBatTat(t)
      && (matTin(t) || t.cho_xac_nhan));
    const canTat = dsPhong.filter((t) => dangBat(t) && t.rui_ro === 'ghi' && coBatTat(t)
      && !matTin(t) && !t.cho_xac_nhan);
    if (!canTat.length) {
      toast(boQua.length
        ? `Không tắt được: ${boQua.map((t) => t.ten || t.id).join(', ')} (mất tín hiệu hoặc chờ xác nhận).`
        : 'Không có gì đang bật để tắt.');
      return;
    }
    const nguyHiemDs = canTat.filter((t) => nguyHiem(t, timTinhNang(t, 'tat')));
    const idNguyHiemDaDuyet = new Set(nguyHiemDs.map((t) => t.id));
    const dongY = await hoiDangKy({
      ten: 'Tắt cả phòng',
      chu: `Tắt ${canTat.length} thiết bị đang bật trong phòng này?`
        + (nguyHiemDs.length
          ? ` Trong đó có thiết bị cần xác nhận: ${nguyHiemDs.map((t) => t.ten || t.id).join(', ')}.`
          : ''),
      nut: 'Tắt cả phòng',
      nguyHiem: nguyHiemDs.length > 0,
    });
    if (!dongY || !song) return;
    const hong = boQua.map((t) => `${t.ten || t.id} (mất tín hiệu hoặc chờ xác nhận)`);
    for (const tbCu of canTat) {
      if (!song) return;
      const tb = ds.find((t) => t.id === tbCu.id);
      const tn = tb && timTinhNang(tb, 'tat');
      if (!tb || !trongPhong(tb, phongLucHoi) || tb.rui_ro !== 'ghi' || !tn
        || !dangBat(tb) || matTin(tb) || tb.cho_xac_nhan || dangGui.has(tb.id)
        || (nguyHiem(tb, tn) && !idNguyHiemDaDuyet.has(tb.id))) {
        if (tb && dangBat(tb)) hong.push(tb.ten || tb.id);
        continue;
      }
      try {
        const { ban, kq } = await lenhDocQuyen(tb.id, async () => {
          // Kiểm tra lại trong khoá: trạng thái có thể đã đổi
          // trong lúc chờ các thiết bị trước.
          const moi = ds.find((t) => t.id === tb.id);
          const tnMoi = moi && timTinhNang(moi, 'tat');
          if (!moi || !trongPhong(moi, phongLucHoi) || moi.rui_ro !== 'ghi' || !tnMoi
            || !dangBat(moi) || matTin(moi) || moi.cho_xac_nhan
            || (nguyHiem(moi, tnMoi) && !idNguyHiemDaDuyet.has(moi.id))) {
            return null;
          }
          dangGui.add(moi.id);
          const the = theTheoId.get(moi.id);
          if (the) veThe(the, moi);
          try {
            return await guiVaCho(moi, 'tat', undefined,
              nguyHiem(moi, tnMoi) && idNguyHiemDaDuyet.has(moi.id), tnMoi);
          } finally {
            nhaKhoa(moi.id);
          }
        });
        if (ban) {
          hong.push(`${tb.ten || tb.id} (đang bận nhận lệnh khác)`);
          continue;
        }
        if (!kq) {
          const hien = ds.find((t) => t.id === tb.id);
          if (hien && dangBat(hien)) hong.push(tb.ten || tb.id);
          continue;
        }
        if (song && kq.tb) capNhatTb(kq.tb, false, kq.lucDoc);
        if (!kq.khop) hong.push(`${tb.ten || tb.id} (thiết bị chưa trả lời)`);
      } catch (e) {
        hong.push(`${tb.ten || tb.id}: ${(e && e.message) || 'không tắt được'}`);
      }
    }
    if (!song) return;
    veChip();
    toast(hong.length ? `Không tắt được: ${hong.join('; ')}` : 'Đã tắt cả phòng.');
  }

  async function chayCanh(id) {
    if (!song) return;
    let tb = ds.find((t) => t.id === id);
    if (!tb || dangGui.has(tb.id) || matTin(tb)) return;
    if (tb.cho_xac_nhan) {
      moPopup(tb);
      return;
    }
    let tn = tinhNangDuocPhep(tb).find((t) => ['kich_hoat', 'chay', 'bat'].includes(t.hanh_dong));
    if (!tn) {
      toast('Chưa có trên bản này');
      return;
    }
    const hanhDaChon = tn.hanh_dong;
    const daHoiNguyHiem = nguyHiem(tb, tn);
    if (!(await xacNhanNeuCan(tb, nhanHanhDong(tn), tn))) return;
    if (!song) return;
    tb = ds.find((t) => t.id === id);
    if (!tb || dangGui.has(tb.id) || matTin(tb) || tb.cho_xac_nhan) return;
    tn = timTinhNang(tb, hanhDaChon);
    if (!tn) {
      toast('Chưa có trên bản này');
      return;
    }
    if (nguyHiem(tb, tn) && !daHoiNguyHiem) return;
    try {
      const { ban, kq } = await lenhDocQuyen(tb.id, async () => {
        const moi = ds.find((t) => t.id === id);
        const tnMoi = moi && timTinhNang(moi, hanhDaChon);
        if (!moi || matTin(moi) || moi.cho_xac_nhan || !tnMoi
          || (nguyHiem(moi, tnMoi) && !daHoiNguyHiem)) return null;
        dangGui.add(moi.id);
        try {
          return await guiVaCho(moi, tnMoi.hanh_dong, undefined, nguyHiem(moi, tnMoi), tnMoi);
        } finally {
          nhaKhoa(moi.id);
        }
      });
      if (ban || !kq || !song) return;
      if (kq.tb) capNhatTb(kq.tb, false, kq.lucDoc);
      toast(kq.khop ? `Đã chạy «${tb.ten || 'cảnh'}».` : 'Thiết bị chưa trả lời');
    } catch (e) {
      if (song) toast((e && e.message) || 'Không chạy được cảnh này.');
    }
  }

  function veThan() {
    if (!song) return;
    if (observer) {
      observer.disconnect();
      observer = null;
    }
    const idChip = new Set(veChip());
    if (!ds.length) {
      vungThan.replaceChildren(trong(
        'Chưa có thiết bị nào. Anh nối thiết bị ở Bộ tích hợp để bắt đầu nhé.', null, 'nha',
      ));
      return;
    }
    const dsTrongPhong = ds.filter((t) => trongPhong(t) && khopTim(t));
    const dieuKhien = sapXepDieuKhien(dsTrongPhong.filter(laDieuKhien));
    const camBien = sapXepTen(dsTrongPhong.filter((t) => laCamBien(t) && !idChip.has(t.id)));
    const canh = sapXepTen(dsTrongPhong.filter(laCanh));
    const khac = hienMoiThu ? sapXepTen(dsTrongPhong.filter((t) => !lienQuan(t))) : [];
    const phan = [];
    let conLai = gioiHan;
    const layMotPhan = (danhSach) => {
      const lay = danhSach.slice(0, Math.max(0, conLai));
      conLai -= lay.length;
      return lay;
    };
    if (dieuKhien.length) {
      phan.push(h('div', { class: 'dau-muc-nha' },
        h('h2', {}, 'Điều khiển'),
        h('button', {
          class: 'nut nut-nho', type: 'button', 'data-bam': 'tat-ca-phong',
          onclick: () => tatCaPhong(),
        }, 'Tắt cả phòng')));
      phan.push(h('div', { class: 'luoi-thiet-bi' }, layMotPhan(dieuKhien).map(layThe)));
    }
    if (camBien.length) {
      phan.push(h('h2', { class: 'tieu-de-muc-nha' }, 'Cửa và cảm biến khác'));
      phan.push(h('div', { class: 'luoi-thiet-bi' }, layMotPhan(camBien).map(layThe)));
    }
    if (khac.length) {
      phan.push(h('h2', { class: 'tieu-de-muc-nha' }, 'Mọi thứ'));
      phan.push(h('div', { class: 'ds-hang-nha' }, layMotPhan(khac).map(layThe)));
    }
    if (canh.length) {
      phan.push(h('h2', { class: 'tieu-de-muc-nha' }, 'Cảnh'));
      phan.push(h('div', { class: 'hang-canh' }, canh.map((tb) => h('button', {
        class: 'nut nut-canh', type: 'button', 'data-thiet-bi': tb.id,
        disabled: matTin(tb),
        onclick: () => chayCanh(tb.id),
      }, bieuTuong('canh', 18), tb.ten || 'Cảnh'))));
    }
    const tong = dieuKhien.length + camBien.length + khac.length;
    if (!phan.length) {
      phan.push(trong(tim ? 'Không thấy thiết bị nào khớp.' : 'Phòng này chưa có thiết bị.', null, 'nha'));
    }
    if (tong > gioiHan) {
      const moc = h('div', { class: 'moc-ve-them' }, 'Đang vẽ thêm…');
      phan.push(moc);
      if (typeof IntersectionObserver === 'function') {
        observer = new IntersectionObserver((muc) => {
          if (song && moc.isConnected && muc.some((m) => m.isIntersecting)) {
            gioiHan += 60;
            veThan();
          }
        }, { rootMargin: '400px' });
        requestAnimationFrame(() => {
          if (song && moc.isConnected) observer?.observe(moc);
        });
      } else {
        gioiHan = tong;
        requestAnimationFrame(() => song && veThan());
      }
    }
    vungThan.replaceChildren(...phan);
  }

  function veCanhBao() {
    if (!loiModule || (Array.isArray(loiModule) && !loiModule.length)) {
      vungCanhBao.replaceChildren();
      return;
    }
    const chu = Array.isArray(loiModule)
      ? loiModule.map((l) => l?.message || l?.loi || String(l)).join('\n')
      : String(loiModule?.message || loiModule?.loi || loiModule);
    vungCanhBao.replaceChildren(h('button', {
      class: 'dong-canh-bao', type: 'button',
      onclick: () => theoDoiHop(popup({
        ten: 'Lỗi bộ tích hợp', than: h('p', { class: 'chu-nguyen-dong' }, chu),
      })),
    }, bieuTuong('cai-dat', 16), 'Một bộ tích hợp đang lỗi. Bấm để xem.'));
  }

  async function nap(lanDau) {
    if (!song || (dangNap && !lanDau)) return;
    const luot = ++luotNap;
    dangNap = true;
    const phienLucBatDau = new Map(phienTb);
    // Lúc bắt đầu đọc: mọi ghi nhận trạng thái từ danh sách này
    // đều mang mốc này, bản về sau mà đọc trước không đè bản mới.
    const lucDoc = Date.now();
    try {
      const { j } = await K.goi('api/thiet-bi');
      if (!song || luot !== luotNap) return;
      vungLoiNap.replaceChildren();
      const moi = Array.isArray(j?.thuc_the) ? j.thuc_the : [];
      // Danh sách đầy đủ: thiết bị đã bị gỡ thì huỷ lệnh chờ và
      // xoá trạng thái lưu của nó (lỗi 4), kèm mốc bắt đầu đọc.
      capNhatDanhSachThietBi(moi, lucDoc);
      loiModule = j?.loi_module || null;
      const daDoiTrongLucNap = (id) =>
        (phienTb.get(id) || 0) !== (phienLucBatDau.get(id) || 0);

      if (lanDau || !ds.length) {
        const giuLai = new Map(ds.filter((t) => daDoiTrongLucNap(t.id))
          .map((t) => [t.id, t]));
        ds = moi.map((t) => giuLai.get(t.id) || t);
        for (const t of ds) {
          if (!giuLai.has(t.id)) lucCapNhat.set(t.id, lucDoc);
        }
        const canKhoiPhuc = phong === null;
        if (canKhoiPhuc) {
          phong = chonPhongBanDau();
          khoiPhucLoc();
          nguCanh.datKhoaCuon?.(`#/nha/theo-phong/${phong}`);
        }
        veOPhong();
        veCanhBao();
        veThan();
        if (canKhoiPhuc) nguCanh.khoiPhucCuon?.(`#/nha/theo-phong/${phong}`);
        const tbMo = popupDangMo && ds.find((t) => t.id === popupDangMo.tbId);
        if (tbMo) popupDangMo.capNhatTb(tbMo, lucCapNhat.get(tbMo.id));
        return;
      }

      const moiSach = moi.filter((t) => !daDoiTrongLucNap(t.id));
      const cuTheoId = new Map(ds.map((t) => [t.id, t]));
      const idMoi = new Set(moi.map((t) => t.id));
      const cauTrucDoi = cuTheoId.size !== idMoi.size
        || [...idMoi].some((id) => !cuTheoId.has(id))
        || moiSach.some((t) => cuTheoId.get(t.id)?.khu !== t.khu);

      if (cauTrucDoi) {
        const giuLai = new Map(ds.filter((t) => daDoiTrongLucNap(t.id))
          .map((t) => [t.id, t]));
        ds = moi.map((t) => giuLai.get(t.id) || t);
        for (const t of ds) {
          if (!giuLai.has(t.id)) lucCapNhat.set(t.id, lucDoc);
        }
        for (const id of cuTheoId.keys()) {
          if (!idMoi.has(id)) {
            lucCapNhat.delete(id);
            theTheoId.delete(id);
            phienTb.delete(id);
            dangGui.delete(id);
          }
        }
        veOPhong();
        veCanhBao();
        veThan();
        const tbMo = popupDangMo && ds.find((t) => t.id === popupDangMo.tbId);
        if (tbMo) popupDangMo.capNhatTb(tbMo, lucCapNhat.get(tbMo.id));
        return;
      }

      for (const t of moiSach) {
        const cu = cuTheoId.get(t.id);
        if (JSON.stringify(cu) !== JSON.stringify(t)) {
          capNhatTb(t, true, lucDoc);
        } else {
          lucCapNhat.set(t.id, lucDoc);
          if (/phút/.test(chuTrangThai(t))) {
            const the = theTheoId.get(t.id);
            if (the) veThe(the, t);
          }
        }
      }
      veCanhBao();
    } catch (e) {
      if (!song || luot !== luotNap) return;
      if (lanDau) {
        vungThan.replaceChildren(baoLoi(e, () => nap(true)));
        return;
      }
      vungLoiNap.replaceChildren(h('div', { class: 'dong-canh-bao', role: 'alert' },
        bieuTuong('cai-dat', 16),
        `Chưa cập nhật được trạng thái: ${(e && e.message) || 'mất liên lạc với máy chủ'}. Danh sách dưới đây có thể đã cũ.`));
    } finally {
      if (luot === luotNap) dangNap = false;
    }
  }

  oPhong.addEventListener('change', () => {
    luuLoc();
    phong = oPhong.value;
    try {
      sessionStorage.setItem(KHOA_PHONG, phong);
    } catch { /* Trình duyệt không cho lưu. */ }
    khoiPhucLoc();
    gioiHan = 60;
    nguCanh.datKhoaCuon?.(`#/nha/theo-phong/${phong}`);
    veThan();
    nguCanh.khoiPhucCuon?.(`#/nha/theo-phong/${phong}`);
  });

  oTim.addEventListener('input', () => {
    tim = oTim.value;
    luuLoc();
    gioiHan = 60;
    veThan();
  });

  nutBaCham.addEventListener('click', () => {
    const thanMenu = h('div', { class: 'menu-thiet-bi' },
      h('button', {
        class: 'nut', type: 'button',
        onclick: () => {
          pMenu.dong();
          theoDoiHop(moXepPhong(ds, phongDs(), {
            xong: () => { if (song) nap(true); },
          }));
        },
      }, 'Xếp phòng'),
      h('button', {
        class: 'nut', type: 'button', 'aria-pressed': String(hienMoiThu),
        onclick: () => {
          hienMoiThu = !hienMoiThu;
          luuLoc();
          gioiHan = 60;
          pMenu.dong();
          veThan();
        },
      }, hienMoiThu ? 'Ẩn mọi thứ' : 'Hiện mọi thứ'));
    const pMenu = theoDoiHop(popup({ ten: 'Theo phòng', than: thanMenu }));
  });

  vungThan.replaceChildren(h('p', { class: 'chu-phu' }, 'Đang tải thiết bị…'));
  await nap(true);
  const hen = setInterval(() => {
    if (song && !document.hidden) nap(false);
  }, 10000);

  return () => {
    if (!song) return;
    clearInterval(hen);
    if (observer) observer.disconnect();
    const cacHop = [...hopThoai];
    // Đánh dấu hết phiên cho mọi mục chờ của phiên tab này, kể cả
    // mục của popup đã đóng, trước khi vô hiệu phiên.
    danhDauHetPhienTab(phienTab);
    for (const p of cacHop) p.chotLenh?.(true);
    for (const p of cacHop.reverse()) p.dong?.();
    song = false;
    ++luotNap;
    hopThoai.clear();
    popupDangMo = null;
    goDangKyHopXacNhan(theDangKy);
  };
}
