// Tab Nghe nhạc: đang phát bên trái, tìm bài bên phải, hàng đợi bảng phải.
import { h, bieuTuong, bangPhai, hoi, toast, baoLoi, trong } from '../bo-phan.js';
import { docThietBi } from '../thiet-bi.js';
import {
  napNhac, khoiChuaCai, coHanh, guiLenh, baoLoiLenh, bia, gio, maNgan, laTivi,
  loaDaChonNho, nhoLoaDaChon, popupChonLoa, menuBaCham, mucHien, nhoMucVuaDat, boMucCho, matTin,
} from './chung.js';

const nhoTim = { tuKhoa: '', nguon: 'youtube', ketQua: null, cuon: 0 };
const TEN_NGUON = { youtube: 'YouTube', zing: 'Zing', facebook: 'Facebook' };
const KHOA_LOC = 'nhac-nghe';

export async function ve(cho, nguCanh) {
  let song = true;
  const conSong = () => song && !(nguCanh.tinHieuHuy && nguCanh.tinHieuHuy.huy);
  let loa = [];
  let xem = null;
  let dieuKhien = null;
  let phienDs = [];
  let phienChon = null;
  let viTri = 0;
  let dangKeoTua = false;
  let dangKeoAm = false;
  const luotAmTheoPhien = new Map();
  let luotTua = 0;
  let loiPhienLienTiep = 0;
  let khungPhat = null;
  let moRongPhat = false;
  let hangDoi = { items: [], current: null, order: 'sequential' };
  let hangDoiDaTai = false;
  let hangDoiLoi = null;
  let hangDoiKhongHoTro = false;
  let luotHangDoi = 0;
  let luotTim = 0;
  let dangTaiTim = false;
  let dangHienKetQua = false;
  let luotPhien = 0;
  let dangNapPhienDinhKy = false;
  let chuKyTivi = null;
  let henPhien = null;
  let henDem = null;
  let bangHangDoi = null;
  const dsPopup = new Set();
  const theoPopup = (p) => {
    if (!p) return p;
    dsPopup.add(p);
    p.phanTu.addEventListener('close', () => dsPopup.delete(p));
    return p;
  };
  const locCu = nguCanh.docLoc(KHOA_LOC);
  if (locCu) {
    if (typeof locCu.tuKhoa === 'string') nhoTim.tuKhoa = locCu.tuKhoa;
    if (TEN_NGUON[locCu.nguon]) nhoTim.nguon = locCu.nguon;
  }
  const luuLocTim = () => nguCanh.luuLoc(KHOA_LOC,
    { tuKhoa: oTim.value, nguon: oNguon.value });

  const chuMatKetNoi = h('p', { class: 'chu-phu nl-mat-ket-noi', hidden: true },
    'Mất kết nối phần phát nhạc');
  const vungPhat = h('section', { class: 'the nl-the-phat', 'data-dang-phat': '' });
  const oNguon = h('select', { 'aria-label': 'Nguồn' },
    [['youtube', 'YouTube'], ['zing', 'Zing'], ['facebook', 'Facebook']]
      .map(([gt, chu]) => h('option', { value: gt, selected: gt === nhoTim.nguon }, chu)));
  oNguon.value = nhoTim.nguon;
  const oTim = h('input', {
    type: 'search', 'data-o-tim': '', value: nhoTim.tuKhoa,
    placeholder: 'Tên bài, ca sĩ hoặc dán liên kết', 'aria-label': 'Tìm bài',
  });
  const nutTim = h('button', {
    class: 'nut nut-chinh nl-nut-tim', type: 'button', 'data-bam': 'tim', 'aria-label': 'Tìm',
  }, bieuTuong('tim', 18), h('span', { class: 'nl-chu-nut-tim' }, 'Tìm'));
  const nutDungTim = h('button', {
    class: 'nut', type: 'button', 'data-bam': 'dung-tim', hidden: true,
  }, 'Dừng');
  const vungKetQua = h('div', { class: 'nl-ket-qua' });
  vungKetQua.addEventListener('scroll', () => {
    if (!dangTaiTim && dangHienKetQua) nhoTim.cuon = vungKetQua.scrollTop;
  }, { passive: true });
  const vungTim = h('section', { class: 'the nl-the-tim' },
    h('div', { class: 'nl-hang-tim' },
      h('div', { class: 'nl-o-tim-boc' }, oTim, nutTim, nutDungTim),
      h('label', { class: 'o-xo' }, h('span', { class: 'nhan-xo' }, 'Nguồn'), oNguon),
      h('span', { class: 'chu-phu nl-nhac-tim' }, 'Tên bài, ca sĩ hoặc dán liên kết')),
    vungKetQua);
  cho.replaceChildren(h('div', { class: 'nl-nghe-boc' },
    chuMatKetNoi, h('div', { class: 'nl-nghe' }, vungPhat, vungTim)));

  const nutHangDoi = h('button', { class: 'nut', type: 'button', 'data-bam': 'hang-doi' }, 'Hàng đợi');
  nguCanh.datNutPhu(nutHangDoi);
  const veNutHangDoi = () => {
    nutHangDoi.textContent = hangDoiDaTai && !hangDoiLoi && !hangDoiKhongHoTro
      ? `Hàng đợi ${hangDoi.items.length}` : 'Hàng đợi';
  };

  const phien = () => phienDs.find((p) => p.session_id === phienChon) || phienDs[0] || null;
  const loaTheoMa = (ma) => loa.find((t) => maNgan(t.id) === ma);
  const chonHienTai = () => loaDaChonNho()
    .filter((ma) => { const tb = loaTheoMa(ma); return tb && !matTin(tb); });
  const capNhatNutXem = () => {
    const ky = chonHienTai().filter((ma) => laTivi(loaTheoMa(ma))).join('|');
    if (ky !== chuKyTivi) {
      chuKyTivi = ky;
      if (dangHienKetQua && nhoTim.ketQua) veKetQua();
    }
  };
  // Hàm đọc chỉ trả dữ liệu; nơi gọi ghi vào trạng thái chung sau khi
  // xác nhận lượt đọc còn hiệu lực và tab còn sống.
  async function docLaiLoa(maLoa) {
    const trangThaiMoi = new Map();
    await Promise.all(maLoa.map(async (ma) => {
      if (!conSong()) return;
      const tb = loaTheoMa(ma);
      if (!tb) return;
      try {
        const moi = await docThietBi(tb.id);
        if (moi) trangThaiMoi.set(ma, moi);
      } catch { /* giữ trạng thái cũ */ }
    }));
    return trangThaiMoi;
  }
  function ghiLoaMoi(trangThaiMoi) {
    for (const [ma, moi] of trangThaiMoi) {
      const tb = loaTheoMa(ma);
      if (tb) loa[loa.indexOf(tb)] = { ...tb, ...moi };
    }
  }

  async function napPhien(dinhKy = false) {
    if (!conSong()) return;
    if (dinhKy) {
      if (dangNapPhienDinhKy) return;
      dangNapPhienDinhKy = true;
    }
    const luot = ++luotPhien;
    try {
      if (!xem || !coHanh(xem, 'cac_phien')) {
        const moi = await docLaiLoa(loaDaChonNho());
        if (!conSong() || luot !== luotPhien) return;
        ghiLoaMoi(moi);
        capNhatNutXem();
        return;
      }
      const j = await guiLenh(xem, 'cac_phien', undefined, undefined, conSong);
      if (!conSong() || luot !== luotPhien) return;
      const dsMoi = Array.isArray(j?.cac_phien) ? j.cac_phien : [];
      const maLoa = [...new Set([
        ...dsMoi.flatMap((p) => p.output_entity_ids || []),
        ...loaDaChonNho(),
      ])];
      const loaMoi = await docLaiLoa(maLoa);
      if (!conSong() || luot !== luotPhien) return;
      ghiLoaMoi(loaMoi);
      loiPhienLienTiep = 0;
      chuMatKetNoi.hidden = true;
      phienDs = dsMoi;
      if (!phienDs.some((p) => p.session_id === phienChon)) {
        phienChon = phienDs[0]?.session_id ?? null;
      }
      if (!dangKeoTua) viTri = Number(phien()?.position) || 0;
      vePhat();
      capNhatNutXem();
    } catch (e) {
      if (!conSong() || luot !== luotPhien) return;
      if (e && e.code === 'da-huy') return;
      loiPhienLienTiep++;
      if (loiPhienLienTiep >= 3) chuMatKetNoi.hidden = false;
    } finally {
      if (dinhKy) dangNapPhienDinhKy = false;
    }
  }
  async function napHangDoi() {
    if (!conSong()) return;
    const luot = ++luotHangDoi;
    if (!xem || !coHanh(xem, 'hang_doi_chung')) {
      hangDoiKhongHoTro = true;
      hangDoiDaTai = false;
      hangDoiLoi = null;
      veNutHangDoi();
      return;
    }
    hangDoiKhongHoTro = false;
    try {
      const j = await guiLenh(xem, 'hang_doi_chung', undefined, undefined, conSong);
      if (!conSong() || luot !== luotHangDoi) return;
      hangDoi = j?.hang_doi || hangDoi;
      hangDoiDaTai = true;
      hangDoiLoi = null;
      veNutHangDoi();
    } catch (e) {
      if (!conSong() || luot !== luotHangDoi) return;
      hangDoiLoi = e;
      veNutHangDoi();
    }
  }

  function dungKhungPhat(p) {
    const maPhien = p.session_id;
    const khoaBai = `${p.session_id}|${p.item.id || p.item.url || p.item.title || ''}`;
    const nutDieuKhien = (hanh, hinh, nhan, moc) => (dieuKhien && coHanh(dieuKhien, hanh)
      ? h('button', {
        class: 'nut nut-icon', type: 'button', 'aria-label': nhan, 'data-bam': moc,
        onclick: async () => {
          if (!conSong()) return;
          try {
            await guiLenh(dieuKhien, hanh, { phien: maPhien }, undefined, conSong);
            napPhien();
          } catch (e) { baoLoiLenh(e); }
        },
      }, hinh)
      : null);
    const nutPhatDung = h('button', {
      class: 'nut nut-chinh nl-nut-phat-dung', type: 'button',
      'aria-label': 'Phát', 'data-bam': 'phat-dung',
      onclick: async () => {
        if (!conSong()) return;
        const hienTai = phienDs.find((x) => x.session_id === maPhien);
        const hanh = hienTai?.state === 'playing' ? 'tam_dung' : 'phat';
        if (!dieuKhien || !coHanh(dieuKhien, hanh)) return;
        try {
          await guiLenh(dieuKhien, hanh, { phien: maPhien }, undefined, conSong);
          napPhien();
        } catch (e) { baoLoiLenh(e); }
      },
    }, bieuTuong('phat'));
    const thanhTua = h('input', {
      type: 'range', min: 0, max: 1, value: 0,
      'data-tua': '', 'aria-label': 'Tua bài', class: 'nl-keo-tua',
      disabled: !(dieuKhien && coHanh(dieuKhien, 'tua')),
    });
    const chuViTri = h('span', { class: 'nl-moc-gio' }, '0:00');
    const chuTong = h('span', { class: 'nl-moc-gio' }, '0:00');
    thanhTua.addEventListener('input', () => {
      dangKeoTua = true;
      chuViTri.textContent = gio(Number(thanhTua.value));
    });
    thanhTua.addEventListener('change', async () => {
      dangKeoTua = false;
      if (!conSong()) return;
      const luot = ++luotTua;
      const viTriCu = viTri;
      const viTriMoi = Number(thanhTua.value);
      viTri = viTriMoi;
      try {
        await guiLenh(dieuKhien, 'tua', { phien: maPhien, giay: viTriMoi }, undefined, conSong);
      } catch (e) {
        if (luot === luotTua && phienChon === maPhien && khungPhat?.khoa === khoaBai) {
          viTri = viTriCu;
          khungPhat.thanhTua.value = String(viTriCu);
          khungPhat.chuViTri.textContent = gio(viTriCu);
        }
        baoLoiLenh(e);
        napPhien();
      }
    });
    const soAm = h('span', { class: 'nl-so-tieng' }, '—');
    const thanhAm = h('input', {
      type: 'range', min: 0, max: 100, value: 0,
      'data-am-luong': '', 'aria-label': 'Âm lượng', class: 'nl-keo-tieng',
      disabled: !(dieuKhien && coHanh(dieuKhien, 'am_luong')),
    });
    thanhAm.addEventListener('input', () => {
      dangKeoAm = true;
      soAm.textContent = thanhAm.value;
    });
    thanhAm.addEventListener('change', async () => {
      dangKeoAm = false;
      if (!conSong()) return;
      const muc = Number(thanhAm.value);
      const luot = (luotAmTheoPhien.get(maPhien) || 0) + 1;
      luotAmTheoPhien.set(maPhien, luot);
      const hienTai = phienDs.find((x) => x.session_id === maPhien);
      const luotLoa = new Map();
      for (const ma of hienTai?.output_entity_ids || []) {
        const tb = loaTheoMa(ma);
        if (tb) luotLoa.set(tb.id, nhoMucVuaDat(tb.id, muc));
      }
      try {
        await guiLenh(dieuKhien, 'am_luong', { phien: maPhien, muc }, undefined, conSong);
      } catch (e) {
        for (const [id, l] of luotLoa) boMucCho(id, l);
        if (luot !== luotAmTheoPhien.get(maPhien)) return;
        // Hoàn tác trên khung hiện hành, không ghi vào khung đã tháo.
        if (phienChon === maPhien && khungPhat?.khoa === khoaBai) {
          const phienHien = phienDs.find((x) => x.session_id === maPhien);
          const mucDau = (phienHien?.output_entity_ids || [])
            .map((ma) => loaTheoMa(ma)).find((t) => t && mucHien(t) !== null);
          if (mucDau) {
            khungPhat.thanhAm.value = String(mucHien(mucDau));
            khungPhat.soAm.textContent = String(mucHien(mucDau));
          } else khungPhat.soAm.textContent = '—';
        }
        baoLoiLenh(e);
      }
    });
    const chuChonLoa = h('span', {}, 'Chọn loa');
    const nutChonLoa = h('button', {
      class: 'nut', type: 'button', 'data-bam': 'chon-loa',
      onclick: () => {
        if (!conSong()) return;
        if (!dieuKhien || !coHanh(dieuKhien, 'doi_loa')) return;
        const hienTai = phienDs.find((x) => x.session_id === maPhien);
        theoPopup(popupChonLoa({
          loa,
          daChon: (hienTai?.output_entity_ids || []).length
            ? hienTai.output_entity_ids : chonHienTai(),
          phien: maPhien, dieuKhien, conSong,
          khiXong: () => { napPhien(); if (dangHienKetQua) veKetQua(); },
        }));
      },
    }, bieuTuong('loa', 18), chuChonLoa);
    const chuMoRong = h('span', { class: 'nl-chu-mo-rong' }, 'Mở rộng');
    const nutMoRong = h('button', {
      class: 'nut nl-nut-mo-rong', type: 'button', 'data-bam': 'mo-rong-phat',
      'aria-expanded': 'false', 'aria-label': 'Mở rộng', title: 'Mở rộng',
      onclick: () => { moRongPhat = !moRongPhat; vePhat(); },
    }, bieuTuong('phong-to', 18), chuMoRong);
    const khung = {
      khoa: khoaBai,
      chuKyPhien: '',
      oPhien: null,
      vungPhien: h('div', { class: 'nl-vung-phien' }),
      biaQuay: h('div', { class: 'nl-bia-quay' }, bia(p.item.title, true)),
      tenBai: h('div', { class: 'nl-ten-bai-phat' }, ''),
      nhanNguon: h('span', { class: 'nl-nhan-nguon' }, ''),
      chuSi: h('span', { class: 'chu-phu' }, ''),
      dongLoa: h('div', { class: 'chu-phu nl-dong-loa' }, ''),
      nutPhatDung, nutChonLoa, thanhTua, chuViTri, chuTong, thanhAm, soAm, chuChonLoa, nutMoRong, chuMoRong,
    };
    vungPhat.replaceChildren(...[
      khung.vungPhien,
      khung.biaQuay,
      khung.tenBai,
      h('div', { class: 'nl-hang-nhan' }, khung.nhanNguon, khung.chuSi),
      khung.dongLoa,
      h('div', { class: 'nl-hang-dieu-khien' },
        nutDieuKhien('bai_truoc', bieuTuong('trai'), 'Bài trước', 'bai-truoc'),
        nutPhatDung,
        nutDieuKhien('bai_ke', bieuTuong('phai'), 'Bài kế', 'bai-ke'),
        nutDieuKhien('dung', h('span', { class: 'nl-hinh-vuong' }), 'Dừng hẳn', 'dung-han')),
      h('div', { class: 'nl-hang-tua' }, chuViTri, thanhTua, chuTong),
      h('div', { class: 'nl-hang-am' }, bieuTuong('tieng', 18), thanhAm, soAm),
      h('div', { class: 'nl-hang-nut-phat' }, nutChonLoa, nutMoRong)].filter(Boolean));
    return khung;
  }

  function vePhat() {
    if (!conSong()) return;
    const p = phien();
    if (!p || !p.item) {
      khungPhat = null;
      dangKeoTua = false;
      dangKeoAm = false;
      vungPhat.classList.remove('nl-co-ket-qua', 'nl-mo-rong');
      vungPhat.replaceChildren(trong(xem && !coHanh(xem, 'cac_phien')
        ? 'Chưa có trên bản này: chưa xem được phiên phát.'
        : 'Chưa phát bài nào. Anh tìm một bài ở bên cạnh rồi bấm Nghe nhé.'));
      return;
    }
    const khoa = `${p.session_id}|${p.item.id || p.item.url || p.item.title || ''}`;
    if (!khungPhat || khungPhat.khoa !== khoa) {
      dangKeoTua = false;
      dangKeoAm = false;
      viTri = Number(p.position) || 0;
      khungPhat = dungKhungPhat(p);
    }
    const k = khungPhat;
    vungPhat.classList.toggle('nl-co-ket-qua', !!(nhoTim.ketQua && nhoTim.ketQua.length));
    vungPhat.classList.toggle('nl-mo-rong', moRongPhat);
    k.chuMoRong.textContent = moRongPhat ? 'Thu gọn' : 'Mở rộng';
    k.nutMoRong.setAttribute('aria-label', moRongPhat ? 'Thu gọn' : 'Mở rộng');
    k.nutMoRong.title = moRongPhat ? 'Thu gọn' : 'Mở rộng';
    k.nutMoRong.setAttribute('aria-expanded', String(moRongPhat));
    const dangPhat = p.state === 'playing';
    const tong = Number(p.duration ?? p.item.duration) || 0;
    const tenLoa = (p.output_entity_ids || []).map((ma) => loaTheoMa(ma)?.ten || ma);
    const chuKy = phienDs.map((x) => x.session_id).join('|');
    if (chuKy !== k.chuKyPhien) {
      k.chuKyPhien = chuKy;
      if (phienDs.length > 1) {
        const oPhien = h('select', { 'aria-label': 'Phiên phát' },
          phienDs.map((x) => h('option',
            { value: x.session_id, selected: x.session_id === p.session_id },
            x.item?.title || 'Phiên phát')));
        oPhien.value = p.session_id;
        oPhien.addEventListener('change', () => {
          phienChon = oPhien.value;
          viTri = Number(phien()?.position) || 0;
          vePhat();
        });
        k.oPhien = oPhien;
        k.vungPhien.replaceChildren(oPhien);
      } else {
        k.oPhien = null;
        k.vungPhien.replaceChildren();
      }
    } else if (k.oPhien) {
      [...k.oPhien.options].forEach((luaChon, i) => {
        const ten = phienDs[i]?.item?.title || 'Phiên phát';
        if (luaChon.textContent !== ten) luaChon.textContent = ten;
      });
    }
    k.biaQuay.className = `nl-bia-quay${dangPhat ? ' dang-quay' : ''}`;
    k.tenBai.textContent = p.item.title || '';
    k.nhanNguon.textContent = TEN_NGUON[p.item.source] || String(p.item.source || '');
    k.nhanNguon.hidden = !p.item.source;
    k.chuSi.textContent = p.item.artist || '';
    k.chuSi.hidden = !p.item.artist;
    k.dongLoa.textContent = tenLoa.length > 1
      ? `${tenLoa[0]} và ${tenLoa.length - 1} loa nữa` : (tenLoa[0] || '');
    k.dongLoa.hidden = !tenLoa.length;
    k.chuChonLoa.textContent = window.matchMedia('(max-width: 767px)').matches && tenLoa.length
      ? k.dongLoa.textContent : 'Chọn loa';
    k.nutPhatDung.hidden = !(dieuKhien && coHanh(dieuKhien, dangPhat ? 'tam_dung' : 'phat'));
    k.nutChonLoa.hidden = !(dieuKhien && coHanh(dieuKhien, 'doi_loa'));
    k.nutPhatDung.replaceChildren(bieuTuong(dangPhat ? 'dung' : 'phat'));
    k.nutPhatDung.setAttribute('aria-label', dangPhat ? 'Tạm dừng' : 'Phát');
    k.chuTong.textContent = gio(tong);
    if (!dangKeoTua) {
      k.thanhTua.max = String(Math.max(1, tong));
      k.thanhTua.value = String(Math.min(viTri, tong || viTri));
      k.chuViTri.textContent = gio(viTri);
    }
    if (!dangKeoAm) {
      const mucDau = (p.output_entity_ids || [])
        .map((ma) => loaTheoMa(ma)).find((t) => t && mucHien(t) !== null);
      if (mucDau) {
        k.thanhAm.value = String(mucHien(mucDau));
        k.soAm.textContent = String(mucHien(mucDau));
        k.thanhAm.disabled = !(dieuKhien && coHanh(dieuKhien, 'am_luong'));
      } else {
        k.soAm.textContent = '—';
        k.thanhAm.disabled = true;
      }
    }
  }

  async function phatBai(bai, cheDo) {
    if (!conSong()) return;
    const lam = async (dsLoa) => {
      if (!conSong()) return;
      if (cheDo === 'hinh'
        && !dsLoa.some((ma) => { const tb = loaTheoMa(ma); return tb && !matTin(tb) && laTivi(tb); })) {
        toast('Loa đang chọn không có màn hình.');
        if (dangHienKetQua) veKetQua();
        return;
      }
      try {
        await guiLenh(dieuKhien, 'phat', {
          muc_tieu: bai.url || bai.id, nguon: bai.source || nhoTim.nguon,
          thiet_bi: dsLoa, che_do: cheDo,
        }, undefined, conSong);
        toast('Đang phát.');
        napPhien();
      } catch (e) { baoLoiLenh(e); }
    };
    const ds = chonHienTai();
    if (!ds.length) {
      theoPopup(popupChonLoa({
        loa, daChon: [], conSong,
        khiXong: (moi) => { nhoLoaDaChon(moi); if (dangHienKetQua) veKetQua(); lam(moi); },
      }));
    } else lam(ds);
  }

  async function themVaoDanhSach(bai) {
    if (!conSong()) return;
    if (!xem || !coHanh(xem, 'danh_sach_playlist')) {
      toast('Chưa có trên bản này: chưa đọc được danh sách nhạc.');
      return;
    }
    try {
      const j = await guiLenh(xem, 'danh_sach_playlist', undefined, undefined, conSong);
      if (!conSong()) return;
      const ds = Array.isArray(j?.danh_sach) ? j.danh_sach : [];
      if (!ds.length) { toast('Chưa có danh sách nào.'); return; }
      theoPopup(menuBaCham('Thêm vào danh sách', ds.map((pl) => ({
        chu: pl.name || 'Danh sách',
        lam: async () => {
          if (!conSong()) return;
          try {
            await guiLenh(dieuKhien, 'them_vao_playlist', {
              playlist_id: pl.id, muc_tieu: bai.url || bai.id,
              nguon: bai.source || nhoTim.nguon, tieu_de: bai.title || '',
            }, undefined, conSong);
            toast('Đã thêm vào danh sách.');
          } catch (e) { baoLoiLenh(e); }
        },
      }))));
    } catch (e) { baoLoiLenh(e); }
  }

  function veKetQua() {
    dangHienKetQua = true;
    if (!nhoTim.ketQua) {
      vungKetQua.replaceChildren(h('p', { class: 'chu-phu' },
        'Anh gõ tên bài, ca sĩ hoặc dán liên kết rồi bấm Tìm.'));
      return;
    }
    if (!nhoTim.ketQua.length) {
      vungKetQua.replaceChildren(trong('Không thấy bài nào khớp.'));
      return;
    }
    const coTivi = chonHienTai().some((ma) => laTivi(loaTheoMa(ma)));
    chuKyTivi = chonHienTai().filter((ma) => laTivi(loaTheoMa(ma))).join('|');
    vungKetQua.replaceChildren(...nhoTim.ketQua.map((bai) => h('div',
      { class: 'nl-hang-bai', 'data-bai': bai.id },
      bia(bai.title),
      h('div', { class: 'nl-chu-bai' },
        h('div', { class: 'nl-ten-bai' }, bai.title || ''),
        h('div', { class: 'chu-phu nl-phu-bai' },
          [bai.channel || bai.artist, bai.duration ? gio(bai.duration) : '']
            .filter(Boolean).join(' · '))),
      dieuKhien && coHanh(dieuKhien, 'phat')
        ? h('button', {
          class: 'nut nut-chinh', type: 'button', 'data-bam': 'nghe',
          onclick: () => phatBai(bai, 'tieng'),
        }, 'Nghe') : null,
      coTivi && dieuKhien && coHanh(dieuKhien, 'phat')
        ? h('button', {
          class: 'nut', type: 'button', 'data-bam': 'xem',
          onclick: () => phatBai(bai, 'hinh'),
        }, 'Xem') : null,
      h('button', {
        class: 'nut nut-icon', type: 'button', 'aria-label': 'Thêm lựa chọn',
        onclick: () => theoPopup(menuBaCham(bai.title || 'Bài hát', [
          dieuKhien && coHanh(dieuKhien, 'them_vao_hang_doi') ? {
            chu: 'Thêm vào hàng đợi',
            lam: async () => {
              if (!conSong()) return;
              try {
                await guiLenh(dieuKhien, 'them_vao_hang_doi', {
                  muc_tieu: bai.url || bai.id, nguon: bai.source || nhoTim.nguon,
                  tieu_de: bai.title || '', kenh: bai.channel || '',
                  thoi_luong: Number(bai.duration) || 0,
                }, undefined, conSong);
                toast('Đã thêm vào hàng đợi.');
                napHangDoi();
              } catch (e) { baoLoiLenh(e); }
            },
          } : null,
          dieuKhien && coHanh(dieuKhien, 'them_vao_playlist')
            && xem && coHanh(xem, 'danh_sach_playlist') ? {
              chu: 'Thêm vào danh sách', lam: () => themVaoDanhSach(bai),
            } : null,
          bai.url ? {
            chu: 'Chép liên kết',
            lam: async () => {
              try { await navigator.clipboard.writeText(bai.url); toast('Đã chép liên kết.'); }
              catch { toast('Không chép được liên kết.'); }
            },
          } : null,
        ])),
      }, bieuTuong('ba-cham')))));
    requestAnimationFrame(() => { vungKetQua.scrollTop = nhoTim.cuon; });
  }

  const cuonToiTim = () => {
    if (!window.matchMedia('(max-width: 767px)').matches) return;
    requestAnimationFrame(() => oTim.scrollIntoView({ block: 'start' }));
  };
  async function tim() {
    if (!conSong()) return;
    const luot = ++luotTim;
    nutTim.disabled = false;
    nutDungTim.hidden = true;
    nhoTim.tuKhoa = oTim.value.trim();
    nhoTim.nguon = oNguon.value;
    luuLocTim();
    if (!nhoTim.tuKhoa) { dangTaiTim = false; return; }
    if (nhoTim.nguon === 'facebook') {
      let hopLe = false;
      try {
        const u = new URL(nhoTim.tuKhoa);
        hopLe = (u.protocol === 'http:' || u.protocol === 'https:') && !!u.hostname;
      } catch { hopLe = false; }
      if (!hopLe) {
        dangTaiTim = false;
        dangHienKetQua = false;
        vungKetQua.replaceChildren(h('p', { class: 'chu-phu' },
          'Nguồn Facebook chỉ nhận liên kết. Anh dán liên kết vào rồi bấm Tìm nhé.'));
        cuonToiTim();
        return;
      }
    }
    nutTim.disabled = true;
    nutDungTim.hidden = false;
    if (!dangTaiTim && dangHienKetQua && nhoTim.ketQua) nhoTim.cuon = vungKetQua.scrollTop;
    dangTaiTim = true;
    dangHienKetQua = false;
    vungKetQua.replaceChildren(h('p', { class: 'chu-phu' }, 'Đang tìm…'));
    cuonToiTim();
    try {
      const j = await guiLenh(xem, 'tim', {
        tu_khoa: nhoTim.tuKhoa, nguon: nhoTim.nguon, gioi_han: 30,
      }, undefined, conSong);
      if (!conSong() || luot !== luotTim) return;
      nhoTim.ketQua = Array.isArray(j?.ket_qua) ? j.ket_qua : [];
      nhoTim.cuon = 0;
      moRongPhat = false;
      dangTaiTim = false;
      veKetQua();
      vePhat();
      cuonToiTim();
    } catch (e) {
      if (!conSong() || luot !== luotTim) return;
      dangTaiTim = false;
      if (e && e.code === 'da-huy') { veKetQua(); return; }
      dangHienKetQua = false;
      vungKetQua.replaceChildren(baoLoi(e, tim));
      cuonToiTim();
    } finally {
      if (luot === luotTim) {
        nutTim.disabled = false;
        nutDungTim.hidden = true;
        dangTaiTim = false;
      }
    }
  }
  nutTim.addEventListener('click', tim);
  nutDungTim.addEventListener('click', () => {
    luotTim++;
    dangTaiTim = false;
    nutTim.disabled = false;
    nutDungTim.hidden = true;
    veKetQua();
  });
  oTim.addEventListener('keydown', (e) => { if (e.key === 'Enter') tim(); });
  oTim.addEventListener('input', luuLocTim);
  oNguon.addEventListener('change', () => { nhoTim.nguon = oNguon.value; luuLocTim(); });

  function moHangDoi() {
    if (!conSong()) return;
    const than = h('div', { class: 'nl-hang-doi' });
    const veHang = () => {
      if (!conSong()) return;
      if (hangDoiKhongHoTro) {
        than.replaceChildren(trong('Chưa có trên bản này: chưa đọc được hàng đợi.'));
        return;
      }
      if (hangDoiLoi) {
        than.replaceChildren(baoLoi(hangDoiLoi, async () => {
          await napHangDoi();
          veHang();
        }));
        return;
      }
      if (!hangDoiDaTai) {
        than.replaceChildren(h('p', { class: 'chu-phu' }, 'Đang tải hàng đợi…'));
        return;
      }
      const dsLoa = () => {
        const p = phien();
        const ds = (p?.output_entity_ids || []).length ? p.output_entity_ids : chonHienTai();
        return ds.filter((ma) => { const tb = loaTheoMa(ma); return tb && !matTin(tb); });
      };
      const voiLoa = (lam) => {
        const ds = dsLoa();
        if (ds.length) { lam(ds); return; }
        theoPopup(popupChonLoa({
          loa, daChon: [], conSong,
          khiXong: (moi) => { nhoLoaDaChon(moi); if (dangHienKetQua) veKetQua(); lam(moi); },
        }));
      };
      than.replaceChildren(
        hangDoi.items.length ? h('div', { class: 'nl-ds-hang' },
          hangDoi.items.map((bai) => h('div', {
            class: `nl-hang-hang-doi${bai.uid === hangDoi.current ? ' dang-phat' : ''}`,
            'data-hang': bai.uid,
          },
          bia(bai.title),
          h('button', {
            class: 'nl-chu-bai nl-nut-bai', type: 'button',
            onclick: () => {
              if (!conSong()) return;
              voiLoa(async (ds) => {
                if (!conSong()) return;
                try {
                  await guiLenh(dieuKhien, 'phat_hang_doi',
                    { ma_bai: bai.uid, thiet_bi: ds }, undefined, conSong);
                  napPhien(); napHangDoi().then(veHang);
                } catch (e) { baoLoiLenh(e); }
              });
            },
          },
          h('span', { class: 'nl-ten-bai' }, bai.title || ''),
          h('span', { class: 'chu-phu nl-phu-bai' },
            [bai.channel, bai.duration ? gio(bai.duration) : ''].filter(Boolean).join(' · '))),
          dieuKhien && coHanh(dieuKhien, 'bo_khoi_hang_doi')
            ? h('button', {
              class: 'nut nut-icon', type: 'button', 'aria-label': 'Bỏ khỏi hàng đợi',
              onclick: async () => {
                if (!conSong()) return;
                try {
                  await guiLenh(dieuKhien, 'bo_khoi_hang_doi',
                    { ma_bai: bai.uid }, undefined, conSong);
                  await napHangDoi(); veHang();
                } catch (e) { baoLoiLenh(e); }
              },
            }, bieuTuong('xoa', 18)) : null)))
          : trong('Hàng đợi đang trống.'),
        h('div', { class: 'hang-nut' },
          dieuKhien && coHanh(dieuKhien, 'phat_hang_doi')
            ? h('button', {
              class: 'nut', type: 'button', 'data-bam': 'tron-bai',
              onclick: () => {
                if (!conSong()) return;
                voiLoa(async (ds) => {
                  if (!conSong()) return;
                  try {
                    await guiLenh(dieuKhien, 'phat_hang_doi',
                      { thiet_bi: ds, tron: true }, undefined, conSong);
                    napPhien();
                    await napHangDoi();
                    veHang();
                  } catch (e) { baoLoiLenh(e); }
                });
              },
            }, 'Trộn bài') : null,
          dieuKhien && coHanh(dieuKhien, 'xoa_het_hang_doi') && hangDoi.items.length
            ? h('button', {
              class: 'nut nut-nguy', type: 'button', 'data-bam': 'xoa-het',
              onclick: async () => {
                if (!conSong()) return;
                if (!(await hoi({
                  ten: 'Xoá hết hàng đợi', chu: 'Xoá hết các bài trong hàng đợi?',
                  nut: 'Xoá hết', nguyHiem: true,
                }))) return;
                if (!conSong()) return;
                try {
                  await guiLenh(dieuKhien, 'xoa_het_hang_doi',
                    undefined, undefined, conSong);
                  await napHangDoi(); veHang();
                } catch (e) { baoLoiLenh(e); }
              },
            }, 'Xoá hết') : null));
    };
    veHang();
    bangHangDoi = bangPhai({ ten: 'Hàng đợi', than });
    napHangDoi().then(veHang);
  }
  nutHangDoi.addEventListener('click', moHangDoi);

  async function khoiTao() {
    cho.replaceChildren(h('div', { class: 'nl-nghe-boc' },
      chuMatKetNoi, h('div', { class: 'nl-nghe' }, vungPhat, vungTim)));
    nguCanh.datNutPhu(nutHangDoi);
    vungPhat.replaceChildren(h('p', { class: 'chu-phu' }, 'Đang tải…'));
    try {
      ({ loa, xem, dieuKhien } = await napNhac());
    } catch (e) {
      if (conSong()) cho.replaceChildren(baoLoi(e, khoiTao));
      return;
    }
    if (!conSong()) return;
    if (!xem || !dieuKhien) {
      cho.replaceChildren(khoiChuaCai());
      nguCanh.datNutPhu(h('span', {}));
      return;
    }
    veKetQua();
    if (!coHanh(xem, 'cac_phien')) {
      vungPhat.replaceChildren(trong('Chưa có trên bản này: chưa xem được phiên phát.'));
    }
    await Promise.all([napPhien(), napHangDoi()]);
    if (!conSong()) return;
    clearInterval(henPhien);
    clearInterval(henDem);
    // Vòng định kỳ đợi lượt trước xong: lượt đang chờ thì nhịp sau bỏ qua.
    henPhien = setInterval(() => { if (conSong() && !document.hidden) napPhien(true); }, 10000);
    henDem = setInterval(() => {
      if (!conSong() || document.hidden || dangKeoTua) return;
      const p = phien();
      if (!p || p.state !== 'playing') return;
      const tong = Number(p.duration ?? p.item?.duration) || 0;
      viTri = tong ? Math.min(tong, viTri + 1) : viTri + 1;
      const k = khungPhat;
      if (k) { k.thanhTua.value = String(viTri); k.chuViTri.textContent = gio(viTri); }
    }, 1000);
  }
  await khoiTao();
  return () => {
    song = false;
    luotPhien++;
    luotHangDoi++;
    clearInterval(henPhien);
    clearInterval(henDem);
    if (bangHangDoi) { bangHangDoi.dong(); bangHangDoi = null; }
    for (const p of [...dsPopup]) p.dong();
    dsPopup.clear();
  };
}
