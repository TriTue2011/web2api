// Tab Lịch và nhắc việc: một tuần trên màn chính, popup cả tháng, nhắc hẹn.
import { h, bieuTuong, popup, hoi, trong, baoLoi, toast } from '../bo-phan.js';
import {
  napDoiSong, coHanh, thamSoTran, tim, timDu, goi, baoLoiNho, homNay, congNgay, dauTuan,
  thangCua, themThang, ngayTrongThang, thuNgan, thuChu, ngayChu, ngayNgan,
  thangChu, maCuaLuc, gioChu, lucDayDu, mauTheoMa, menuBaCham, nutBaCham,
} from './chung.js';

const K = window.Khung;

export async function ve(cho, nguCanh) {
  let song = true;
  const conSong = () => song && !(nguCanh.tinHieuHuy && nguCanh.tinHieuHuy.huy);
  const dsPopup = new Set();
  const theoPopup = (p) => {
    if (!p) return p;
    dsPopup.add(p);
    p.phanTu.addEventListener('close', () => dsPopup.delete(p));
    return p;
  };
  nguCanh.datNutPhu(h('span', {}));
  nguCanh.datChanRoi?.(async () => !cauDangGo.trim() || ((await hoi({
    ten: 'Rời tab Lịch', chu: 'Câu đang gõ dở sẽ mất. Anh tiếp tục chứ?', nut: 'Tiếp tục',
  })) && conSong()));

  let congCu = [];
  let nguonSuKien = null;
  let nguonNhac = null;
  let nguonAm = null;
  let suKien = [];
  let nhac = [];
  let loiSuKien = null;
  let loiNhac = null;
  let modelNha = '';
  let ngayChon = homNay();
  let dauTuanChon = dauTuan(ngayChon);
  let cauDangGo = '';
  let dapTroLy = '';
  let dangGuiCau = false;
  let luotGuiCau = 0;
  const amTheoNgay = new Map();
  const thangAmDaNap = new Set();
  const thangAmDangNap = new Map();
  const dangXong = new Set();
  let cauDangGui = '';
  let khoangDaTai = null;
  let khoangDangTai = null;
  let viecTai;
  // Ngày cuối mà danh sách sự kiện đang có chắc chắn đủ.
  let suKienDen = '';
  let dangTaiKhoang = false;
  let luotTaiKhoang = 0;

  const mucSuKien = () => suKien.map((s) => ({
    loai: 'su-kien', id: s.id || `${s.tieu_de}-${s.bat_dau}`, ten: s.tieu_de || 'Sự kiện',
    luc: s.bat_dau, ma: maCuaLuc(s.bat_dau), caNgay: !!s.ca_ngay,
    phu: [s.dia_diem, s.lich].filter(Boolean).join(' · '), nhanAm: false, goc: s,
  }));
  const mucNhac = () => nhac.map((n) => {
    const am = !!(n.lap && (n.lap.kieu === 'thang_am' || n.lap.kieu === 'nam_am'));
    return {
      loai: 'nhac', id: n.id, ten: n.noi_dung || 'Nhắc việc', luc: n.luc,
      ma: maCuaLuc(n.luc), caNgay: false,
      phu: am ? 'Âm lịch' : '', nhanAm: am,
      xong: !!n.xong, goc: n,
    };
  });
  const tatCaMuc = () => [...mucSuKien(), ...mucNhac()]
    .sort((a, b) => String(a.luc).localeCompare(String(b.luc)));
  const mucTrongNgay = (ma) => tatCaMuc().filter((m) => m.ma === ma);

  async function napAm(thang) {
    // Đang tải thì chờ đúng yêu cầu đó, dù tháng đã được đánh dấu đã nạp.
    if (thangAmDangNap.has(thang)) return thangAmDangNap.get(thang);
    if (!nguonAm || thangAmDaNap.has(thang)) return false;
    thangAmDaNap.add(thang);
    const [nam, th] = thang.split('-').map(Number);
    const viec = (async () => {
      let coMoi = false;
      try {
        const j = await goi(nguonAm, 'thang', { nam, thang: th }, conSong);
        for (const n of (Array.isArray(j?.ngay) ? j.ngay : [])) {
          if (n && n.duong) {
            if (!amTheoNgay.has(n.duong)) coMoi = true;
            amTheoNgay.set(n.duong, n);
          }
        }
      } catch { thangAmDaNap.delete(thang); }
      thangAmDangNap.delete(thang);
      return coMoi;
    })();
    thangAmDangNap.set(thang, viec);
    return viec;
  }
  const napAmChoNgay = (cacNgay) => Promise.all(
    [...new Set(cacNgay.map(thangCua))].map(napAm));

  const chuAm = (ma, dayDu) => {
    const a = amTheoNgay.get(ma);
    if (!a || !a.ngay_am) return '';
    if (Number(a.ngay_am) === 1) return `1/${a.thang_am}`;
    return dayDu ? `${a.ngay_am}/${a.thang_am}` : String(a.ngay_am);
  };
  const laNgayAmDacBiet = (ma) => {
    const a = amTheoNgay.get(ma);
    return a && (Number(a.ngay_am) === 1 || Number(a.ngay_am) === 15);
  };

  // Ngày âm về muộn: chỉ sửa chữ trên ô đang có, không dựng lại màn,
  // nên tiêu điểm bàn phím không bao giờ bị mất.
  function capNhatAmTaiCho() {
    if (!conSong()) return;
    for (const o of cho.querySelectorAll('[data-ngay]')) {
      const ma = o.dataset.ngay;
      const oAm = o.querySelector('.ds-am-ngay');
      if (oAm) {
        oAm.textContent = chuAm(ma) || ' ';
        oAm.classList.toggle('ds-am-dac-biet', !!laNgayAmDacBiet(ma));
      }
      o.setAttribute('aria-label',
        `${ngayChu(ma)}${chuAm(ma, true) ? `, âm lịch ${chuAm(ma, true)}` : ''}`);
    }
    const tieuDe = cho.querySelector('.ds-tieu-de-ngay');
    if (tieuDe) {
      tieuDe.textContent = `${thuChu(ngayChon)}, ${ngayNgan(ngayChon)}`
        + (chuAm(ngayChon, true) ? ` · âm lịch ${chuAm(ngayChon, true)}` : '');
    }
  }

  // Gọi chồng nhau thì mọi nơi cùng chờ lượt mới nhất: lượt cũ bị bỏ, vẽ theo nó là vẽ dữ liệu cũ.
  async function napDuLieu(tuCan, denCan) {
    viecTai = taiMotLuot(tuCan, denCan);
    await choTaiXong();
  }
  async function choTaiXong() {
    let viec;
    while (viec !== viecTai) { viec = viecTai; await viec; }
  }
  async function taiMotLuot(tuCan, denCan) {
    const luot = ++luotTaiKhoang;
    const tu = [khoangDaTai?.tu, khoangDangTai?.tu, tuCan, congNgay(homNay(), -62)]
      .filter(Boolean).sort()[0];
    const den = [khoangDaTai?.den, khoangDangTai?.den, denCan, congNgay(homNay(), 93)]
      .filter(Boolean).sort().at(-1);
    khoangDangTai = { tu, den };
    dangTaiKhoang = true;
    const viec = [];
    if (nguonSuKien) {
      const tran = (ten) => thamSoTran(nguonSuKien, 'su_kien_sap_toi', ten);
      const canNgay = Math.max(31,
        Math.ceil((Date.parse(den) - Date.parse(homNay())) / 86400000));
      const soNgay = Math.min(canNgay, tran('so_ngay'));
      const toiDa = Math.min(200, tran('toi_da'));
      viec.push(goi(nguonSuKien, 'su_kien_sap_toi', { so_ngay: soNgay, toi_da: toiDa }, conSong)
        .then((j) => {
          if (luot !== luotTaiKhoang) return;
          suKien = Array.isArray(j?.ket_qua?.su_kien) ? j.ket_qua.su_kien : [];
          // Nhận đủ trần số mục thì từ ngày của mục cuối trở đi có thể đã bị cắt.
          const cuoi = suKien.length >= toiDa
            ? suKien.map((s) => maCuaLuc(s.bat_dau)).filter(Boolean).sort().at(-1) : '';
          suKienDen = cuoi ? congNgay(cuoi, -1) : congNgay(homNay(), soNgay);
          loiSuKien = null;
        })
        .catch((e) => {
          if (luot === luotTaiKhoang && (!e || e.code !== 'da-huy')) loiSuKien = e;
        }));
    }
    if (nguonNhac) {
      viec.push(goi(nguonNhac, 'xem', { tu, den }, conSong)
        .then((j) => {
          if (luot !== luotTaiKhoang) return;
          nhac = Array.isArray(j?.nhac) ? j.nhac : []; loiNhac = null;
        })
        .catch((e) => {
          if (luot === luotTaiKhoang && (!e || e.code !== 'da-huy')) loiNhac = e;
        }));
    }
    try {
      await Promise.all(viec);
    } finally {
      if (luot === luotTaiKhoang) {
        dangTaiKhoang = false; khoangDaTai = khoangDangTai; khoangDangTai = null;
      }
    }
  }
  // Lời nói rõ phần sự kiện chưa xem được trong khoảng này; đủ thì rỗng.
  const thieuSuKien = (tu, den) => {
    if (!nguonSuKien || loiSuKien || dangTaiKhoang || !suKienDen) return '';
    if (den > suKienDen) return `Sự kiện lịch mới xem được tới ${ngayNgan(suKienDen)}.`;
    return tu < homNay() ? 'Sự kiện lịch của ngày đã qua không xem lại được.' : '';
  };
  const canTaiKhoang = (tu, den) => !khoangDaTai
    || tu < khoangDaTai.tu || den > khoangDaTai.den;

  async function kiemModelNha() {
    try {
      const { j } = await K.goi('v1/models');
      const ds = Array.isArray(j?.data) ? j.data : Array.isArray(j?.models) ? j.models : [];
      modelNha = ds.find((m) => m?.trong_nha === true)?.id || '';
    } catch { modelNha = ''; }
  }

  function hangMuc(m, gon) {
    // Cùng một nhắc hiện ở hai chỗ thì khoá mọi nút cùng mã tới khi tải lại.
    const khoaNutCungMa = (khoa) => {
      for (const nut of cho.querySelectorAll('.ds-o-xong')) {
        if (nut.dataset.xongId === String(m.id)) nut.disabled = khoa;
      }
    };
    const nutXong = m.loai === 'nhac' ? h('button', {
      class: `ds-o-xong${m.xong ? ' ds-da-xong' : ''}`, type: 'button',
      'data-xong-id': m.id, disabled: dangXong.has(m.id),
      'aria-label': m.xong ? 'Đã xong' : `Đánh dấu xong: ${m.ten}`,
      onclick: async (e) => {
        e.stopPropagation();
        if (m.xong || dangXong.has(m.id) || !nguonNhac || !conSong()) return;
        dangXong.add(m.id); khoaNutCungMa(true);
        try {
          await goi(nguonNhac, 'xong', { id: m.id }, conSong);
          await napDuLieu();
          dangXong.delete(m.id);
          veLai();
        } catch (err) {
          dangXong.delete(m.id); khoaNutCungMa(false); baoLoiNho(err);
        }
      },
    }, bieuTuong('chon', 16)) : null;
    return h('div', {
      class: `ds-hang-viec${m.xong ? ' ds-viec-xong' : ''}`, role: 'button', tabindex: 0,
      'aria-label': m.ten,
      onclick: () => moMuc(m),
      onkeydown: (e) => {
        if (e.target === e.currentTarget && (e.key === 'Enter' || e.key === ' ')) {
          e.preventDefault(); moMuc(m);
        }
      },
    },
    h('span', { class: 'ds-gio-viec' }, m.caNgay ? 'Cả ngày' : (gioChu(m.luc) || '')),
    h('span', { class: 'ds-vach-viec', style: `background:${mauTheoMa(m.id)}` }),
    h('span', { class: 'ds-chu-viec' },
      h('span', { class: 'ds-ten-viec' }, m.ten),
      m.phu && !(gon && m.nhanAm)
        ? h('span', { class: 'chu-phu ds-phu-viec' }, m.phu) : null),
    gon && m.nhanAm ? h('span', { class: 'ds-nhan-am' }, 'Âm lịch') : null,
    nutXong);
  }

  function moMuc(m) {
    if (!conSong()) return;
    if (m.loai === 'su-kien') {
      const s = m.goc;
      theoPopup(popup({
        ten: m.ten,
        than: h('div', { class: 'ds-chi-tiet' },
          h('p', {}, lucDayDu(s.bat_dau) + (s.ket_thuc ? ` – ${lucDayDu(s.ket_thuc)}` : '')),
          s.dia_diem ? h('p', {}, s.dia_diem) : null,
          s.lich ? h('p', { class: 'chu-phu' }, s.lich) : null,
          s.mo_ta ? h('p', {}, s.mo_ta) : null),
      }));
      return;
    }
    moSuaNhac(m.goc);
  }

  function moSuaNhac(goc) {
    if (!nguonNhac || !conSong()) return;
    const laMoi = !goc;
    const lapCu = goc?.lap || { kieu: 'khong' };
    const theoAmBanDau = lapCu.kieu === 'thang_am' || lapCu.kieu === 'nam_am';
    const oViec = h('input', { type: 'text', value: goc?.noi_dung || '', 'aria-label': 'Việc' });
    const oTheo = h('select', { 'aria-label': 'Theo lịch' },
      h('option', { value: 'duong', selected: !theoAmBanDau }, 'Dương'),
      h('option', { value: 'am', selected: theoAmBanDau }, 'Âm'));
    const oNgay = h('input', {
      type: 'date', value: goc ? maCuaLuc(goc.luc) : ngayChon, 'aria-label': 'Ngày',
    });
    const oLuc = h('input', {
      type: 'time', value: (goc && gioChu(goc.luc)) || '08:00', 'aria-label': 'Lúc',
    });
    const cacLap = [
      ['khong', 'Không lặp'], ['ngay', 'Hằng ngày'], ['thu', 'Hằng tuần'],
      ['thang', 'Hằng tháng'], ['nam', 'Hằng năm'],
      ['thang_am', 'Hằng tháng âm'], ['nam_am', 'Hằng năm âm'],
    ];
    const oLap = h('select', { 'aria-label': 'Lặp lại' },
      cacLap.map(([gt, chu]) => h('option', { value: gt, selected: lapCu.kieu === gt }, chu)));
    oLap.value = lapCu.kieu || 'khong';
    const cacMocNhac = [[0, 'Đúng lúc'], [5, 'Trước 5 phút'], [15, 'Trước 15 phút'],
      [30, 'Trước 30 phút'], [60, 'Trước 1 giờ'], [1440, 'Trước 1 ngày']];
    const coMocCu = Array.isArray(goc?.nhac_truoc) && goc.nhac_truoc.length > 0;
    const mocDau = coMocCu ? Number(goc.nhac_truoc[0]) : 0;
    if (!cacMocNhac.some(([gt]) => gt === mocDau)) {
      cacMocNhac.push([mocDau, mocDau >= 60 && mocDau % 60 === 0
        ? `Trước ${mocDau / 60} giờ` : `Trước ${mocDau} phút`]);
    }
    const oNhacTruoc = h('select', { 'aria-label': 'Nhắc trước' },
      cacMocNhac.map(([gt, chu]) => h('option', {
        value: gt, selected: mocDau === gt,
      }, chu)));
    oNhacTruoc.value = String(mocDau);
    // Chỉ coi là đã sửa «Nhắc trước» khi người dùng thật sự đổi ô xổ.
    // Nhắc có nhac_truoc: [] mà không đụng vào ô này thì giữ nguyên [].
    let daSuaNhacTruoc = false;
    oNhacTruoc.addEventListener('change', () => { daSuaNhacTruoc = true; });
    const lapBanDau = oLap.value;
    const ngayBanDau = oNgay.value;
    const oNhuan = h('select', { 'aria-label': 'Năm có tháng nhuận' },
      h('option', { value: 'chinh', selected: lapCu.nhuan !== 'ca_hai' }, 'Chỉ tháng chính'),
      h('option', { value: 'ca_hai', selected: lapCu.nhuan === 'ca_hai' }, 'Cả hai tháng'));
    const hangNhuan = h('label', { class: 'ds-hang-form' },
      h('span', {}, 'Năm có tháng nhuận'), oNhuan);
    const dongBoAm = () => {
      const am = oTheo.value === 'am';
      hangNhuan.hidden = !am;
      if (am && !['thang_am', 'nam_am'].includes(oLap.value)) oLap.value = 'thang_am';
      if (!am && ['thang_am', 'nam_am'].includes(oLap.value)) oLap.value = 'khong';
    };
    oTheo.addEventListener('change', dongBoAm);
    oLap.addEventListener('change', () => {
      oTheo.value = ['thang_am', 'nam_am'].includes(oLap.value) ? 'am' : 'duong';
      dongBoAm();
    });
    const oGhiChu = h('textarea', { rows: 2, 'aria-label': 'Ghi chú' });
    oGhiChu.value = goc?.ghi_chu || goc?.mo_ta || '';
    const loi = h('p', { class: 'chu-loi', role: 'alert' });
    const hang = (nhan, o) => h('label', { class: 'ds-hang-form' }, h('span', {}, nhan), o);
    const than = h('div', { class: 'ds-form' },
      hang('Việc', oViec), hang('Theo lịch', oTheo), hang('Ngày', oNgay),
      hang('Lúc', oLuc), hang('Lặp lại', oLap),
      goc ? h('div', { class: 'ds-hang-form' },
        h('span', {}, 'Lần tới'), h('span', {}, lucDayDu(goc.luc))) : null,
      hang('Nhắc trước', oNhacTruoc), hangNhuan, hang('Ghi chú', oGhiChu), loi);
    dongBoAm();

    let dangGui = false;
    const khongSuaDuoc = !laMoi && !coHanh(nguonNhac, 'sua');
    if (khongSuaDuoc) loi.textContent = 'Nguồn này chưa sửa được.';
    const nutLuu = h('button', { class: 'nut nut-chinh', type: 'button' }, 'Lưu');
    const nutXong = !laMoi ? h('button', { class: 'nut', type: 'button' }, 'Đã xong') : null;
    const nutBa = !laMoi && coHanh(nguonNhac, 'xoa')
      ? nutBaCham('Thêm lựa chọn', () => {
        menuBaCham(goc.noi_dung || 'Nhắc việc', [{
          chu: 'Xoá nhắc việc', nguyHiem: true,
          lam: async () => {
            if (!(await hoi({
              ten: 'Xoá nhắc việc', chu: `Xoá «${goc.noi_dung || ''}»?`,
              nut: 'Xoá', nguyHiem: true,
            })) || !conSong()) return;
            try {
              await goi(nguonNhac, 'xoa', { id: goc.id }, conSong);
              p.dong(); await napDuLieu(); veLai();
            } catch (e) { baoLoiNho(e); }
          },
        }], theoPopup);
      }) : null;
    const p = theoPopup(popup({
      ten: laMoi ? 'Thêm việc' : 'Nhắc việc', than,
      chan: [nutBa, nutXong, khongSuaDuoc ? null : nutLuu].filter(Boolean),
    }));

    nutLuu.addEventListener('click', async () => {
      if (dangGui || khongSuaDuoc || !conSong()) return;
      if (!oViec.value.trim() || !oNgay.value) {
        loi.textContent = 'Anh ghi việc và ngày đã nhé.'; return;
      }
      dangGui = true; nutLuu.disabled = true;
      try {
        const [nam, thang, ngay] = oNgay.value.split('-').map(Number);
        const thu = ((new Date(Date.UTC(nam, thang - 1, ngay)).getUTCDay() + 6) % 7) + 1;
        const kieu = oLap.value;
        const lap = { kieu };
        const khongDoiLap = !laMoi && kieu === lapBanDau && oNgay.value === ngayBanDau;
        if (kieu === 'thu') {
          lap.thu = khongDoiLap && Array.isArray(lapCu.thu) && lapCu.thu.length
            ? [...lapCu.thu] : [thu];
        }
        if (['thang', 'thang_am', 'nam', 'nam_am'].includes(kieu)) {
          if (khongDoiLap && lapCu.ngay !== undefined) {
            lap.ngay = lapCu.ngay;
            if (lapCu.thang !== undefined) lap.thang = lapCu.thang;
          } else if (oTheo.value === 'am') {
            await napAm(thangCua(oNgay.value));
            const a = amTheoNgay.get(oNgay.value);
            if (!a || !a.ngay_am || !a.thang_am) {
              throw new Error('Chưa đổi được sang ngày âm, anh thử lại nhé.');
            }
            lap.ngay = Number(a.ngay_am);
            if (kieu === 'nam_am') lap.thang = Number(a.thang_am);
          } else {
            lap.ngay = ngay;
            if (kieu === 'nam') lap.thang = thang;
          }
        }
        if (oTheo.value === 'am') lap.nhuan = oNhuan.value;
        const nhacTruoc = !laMoi && !daSuaNhacTruoc && Array.isArray(goc.nhac_truoc)
          ? [...goc.nhac_truoc] : [Number(oNhacTruoc.value)];
        const thamSo = {
          ...(laMoi ? {} : { id: goc.id }),
          noi_dung: oViec.value.trim(),
          luc: `${oNgay.value}T${oLuc.value || '08:00'}:00+07:00`,
          lap, nhac_truoc: nhacTruoc,
          ghi_chu: oGhiChu.value.trim(),
        };
        await goi(nguonNhac, laMoi ? 'them' : 'sua', thamSo, conSong);
        p.dong(); await napDuLieu(); veLai(); toast('Đã lưu nhắc việc.');
      } catch (e) {
        dangGui = false; nutLuu.disabled = false;
        loi.textContent = (e && e.message) || 'Chưa lưu được, anh thử lại nhé.';
      }
    });
    if (nutXong) nutXong.addEventListener('click', async () => {
      if (dangGui || !conSong()) return;
      dangGui = true; nutXong.disabled = true;
      try {
        await goi(nguonNhac, 'xong', { id: goc.id }, conSong);
        p.dong(); await napDuLieu(); veLai();
      } catch (e) { dangGui = false; nutXong.disabled = false; baoLoiNho(e); }
    });
  }

  function moCaThang() {
    if (!conSong()) return;
    let thang = thangCua(ngayChon);
    let luotThang = 0;
    const than = h('div', { class: 'ds-ca-thang' });
    const chan = nguonNhac ? [h('button', {
      class: 'nut nut-chinh', type: 'button',
      onclick: () => { p.dong(); moSuaNhac(null); },
    }, 'Thêm việc')] : undefined;
    const p = theoPopup(popup({ ten: 'Lịch tháng', than, chan, rong: 860 }));
    p.phanTu.classList.add('ds-popup-thang');

    const veThang = async (chonLai) => {
      const luot = ++luotThang;
      const thangVe = thang;
      const dau = `${thangVe}-01`;
      const batDau = dauTuan(dau);
      const soTuan = Math.ceil(((new Date(`${dau}T12:00:00Z`).getUTCDay() + 6) % 7
        + ngayTrongThang(thangVe)) / 7);
      const cacNgay = Array.from({ length: soTuan * 7 }, (_, i) => congNgay(batDau, i));
      await Promise.all([
        napAmChoNgay(cacNgay),
        canTaiKhoang(cacNgay[0], cacNgay[cacNgay.length - 1])
          ? napDuLieu(cacNgay[0], cacNgay[cacNgay.length - 1]) : choTaiXong(),
      ]);
      if (luot !== luotThang || thangVe !== thang || !conSong() || !p.phanTu.open) return;
      const oNgay = cacNgay.map((ma) => {
        const ds = mucTrongNgay(ma);
        return h('button', {
          class: `ds-o-thang${thangCua(ma) !== thangVe ? ' ds-o-ngoai-thang' : ''}`
            + `${ma === homNay() ? ' ds-o-hom-nay' : ''}${ma === ngayChon ? ' ds-o-chon' : ''}`,
          type: 'button', 'data-ngay-thang': ma,
          'aria-label': `${ngayChu(ma)}${chuAm(ma, true) ? `, âm lịch ${chuAm(ma, true)}` : ''}`,
          onclick: () => {
            ngayChon = ma; dauTuanChon = dauTuan(ma); p.dong(); veLai();
            requestAnimationFrame(() => cho.querySelector(`[data-ngay="${ma}"]`)?.focus());
          },
          onkeydown: (e) => {
            const buoc = { ArrowLeft: -1, ArrowRight: 1, ArrowUp: -7, ArrowDown: 7 }[e.key];
            if (!buoc) return;
            e.preventDefault();
            const dich = congNgay(ma, buoc);
            if (thangCua(dich) !== thang) {
              thang = thangCua(dich);
              veThang(`[data-ngay-thang="${dich}"]`);
            } else than.querySelector(`[data-ngay-thang="${dich}"]`)?.focus();
          },
        },
        h('span', { class: 'ds-so-ngay-thang' }, String(Number(ma.slice(8)))),
        chuAm(ma, true) ? h('span', {
          class: `ds-am-thang${laNgayAmDacBiet(ma) ? ' ds-am-dac-biet' : ''}`,
        }, chuAm(ma, true)) : null,
        ds.slice(0, 2).map((m) => h('span', { class: 'ds-viec-thang' }, m.ten)),
        ds.length > 2 ? h('span', { class: 'ds-viec-thang chu-phu' }, `+${ds.length - 2}`) : null);
      });
      than.replaceChildren(
        h('div', { class: 'ds-dau-thang' },
          h('button', {
            class: 'nut nut-icon', type: 'button', 'aria-label': 'Tháng trước',
            'data-bam': 'thang-truoc',
            onclick: () => { thang = themThang(thang, -1); veThang('[data-bam="thang-truoc"]'); },
          }, bieuTuong('trai')),
          h('strong', {}, thangChu(thangVe)),
          h('button', {
            class: 'nut nut-icon', type: 'button', 'aria-label': 'Tháng sau',
            'data-bam': 'thang-sau',
            onclick: () => { thang = themThang(thang, 1); veThang('[data-bam="thang-sau"]'); },
          }, bieuTuong('phai')),
          h('button', {
            class: 'nut', type: 'button', 'data-bam': 'hom-nay-thang',
            onclick: () => { thang = thangCua(homNay()); veThang('[data-bam="hom-nay-thang"]'); },
          }, 'Hôm nay')),
        h('div', { class: 'ds-luoi-thang' }, oNgay),
        ...[loiSuKien, loiNhac].filter(Boolean).map((e) => baoLoi(e, async () => {
          await napDuLieu(cacNgay[0], cacNgay[cacNgay.length - 1]); veThang(); veLai();
        })),
        ...[thieuSuKien(dau, congNgay(`${themThang(thangVe, 1)}-01`, -1))].filter(Boolean)
          .map((chu) => h('p', { class: 'chu-phu' }, chu)));
      if (chonLai) than.querySelector(chonLai)?.focus({ preventScroll: true });
    };
    veThang();
  }

  function veLai(chonLai) {
    if (!conSong()) return;
    if (!nguonSuKien && !nguonNhac) {
      cho.replaceChildren(trong('Chưa có trên bản này', null, 'doi-song'));
      return;
    }
    const cacNgayTuan = Array.from({ length: 7 }, (_, i) => congNgay(dauTuanChon, i));
    const denCan = congNgay(ngayChon, 31);
    if (!dangTaiKhoang && canTaiKhoang(cacNgayTuan[0], denCan)) {
      napDuLieu(cacNgayTuan[0], denCan)
        .then(() => { if (conSong()) veLai(chonLai); });
    }
    napAmChoNgay(cacNgayTuan).then((kq) => {
      if (conSong() && kq.some(Boolean)) capNhatAmTaiCho();
    });
    const thangTuan = thangChu(thangCua(ngayChon));
    const oTuan = cacNgayTuan.map((ma) => h('button', {
      class: `ds-o-ngay${ma === homNay() ? ' ds-o-hom-nay' : ''}${ma === ngayChon ? ' ds-o-chon' : ''}`,
      type: 'button', 'data-ngay': ma, 'aria-pressed': String(ma === ngayChon),
      'aria-label': `${ngayChu(ma)}${chuAm(ma, true) ? `, âm lịch ${chuAm(ma, true)}` : ''}`,
      onclick: () => { ngayChon = ma; veLai(`[data-ngay="${ma}"]`); },
    },
    h('span', { class: 'ds-thu-ngay' }, thuNgan(ma)),
    h('span', { class: 'ds-so-ngay' }, String(Number(ma.slice(8)))),
    h('span', {
      class: `ds-am-ngay${laNgayAmDacBiet(ma) ? ' ds-am-dac-biet' : ''}`,
    }, chuAm(ma) || ' '),
    mucTrongNgay(ma).length ? h('span', { class: 'ds-cham-viec' }) : h('span', { class: 'ds-cham-trong' })));

    const viecNgay = mucTrongNgay(ngayChon);
    const thieuNgay = thieuSuKien(ngayChon, ngayChon);
    const thieuSapToi = thieuSuKien(congNgay(ngayChon, 1), denCan);
    const oThem = h('input', {
      type: 'text', 'data-o-them': '', 'aria-label': 'Thêm bằng một câu',
      placeholder: 'Thêm bằng một câu: mai 8 giờ đi khám', value: cauDangGo,
      oninput: (e) => { cauDangGo = e.target.value; },
    });
    const dap = h('p', { class: 'ds-dap-tro-ly', role: 'status' }, dapTroLy);
    const datDap = (chu) => { dapTroLy = chu; dap.textContent = chu; };
    const nutDung = h('button', {
      class: 'nut', type: 'button', 'data-bam': 'dung-gui-cau', hidden: !dangGuiCau,
      onclick: async () => {
        luotGuiCau += 1; dangGuiCau = false;
        // Dừng là thôi chờ: xoá câu đang gửi để không gửi lại thành hai nhắc,
        // nhưng giữ câu mới đang gõ dở nếu ô đã khác câu vừa gửi.
        if (cauDangGo.trim() === cauDangGui) { cauDangGo = ''; oThem.value = ''; }
        cauDangGui = '';
        nutGui.disabled = false; nutDung.hidden = true;
        datDap('Đã thôi chờ, nhắc có thể đã được đặt');
        await napDuLieu();
        if (conSong()) veLai();
      },
    }, 'Dừng');
    const guiCau = async () => {
      const cau = cauDangGo.trim();
      if (!cau || dangGuiCau || !conSong()) return;
      cauDangGui = cau;
      const luot = ++luotGuiCau;
      dangGuiCau = true; nutGui.disabled = true; nutDung.hidden = false;
      datDap('Đang gửi cho trợ lý…');
      try {
        const { j } = await K.goi('v1/chat/completions', {
          method: 'POST',
          json: { model: modelNha, messages: [{ role: 'user', content: cau }] },
        });
        if (luot !== luotGuiCau || !conSong()) return;
        datDap(j?.choices?.[0]?.message?.content || 'Trợ lý đã nhận câu của anh.');
        // Chỉ xoá khi ô vẫn là câu vừa gửi; câu mới đang gõ phải giữ nguyên.
        if (cauDangGo.trim() === cau) { cauDangGo = ''; oThem.value = ''; }
        await napDuLieu();
        if (luot !== luotGuiCau || !conSong()) return;
        // Tắt cờ đang gửi TRƯỚC khi vẽ lại, kẻo nút mới vẫn bị khoá
        // và nút Dừng vẫn hiện dù việc đã xong.
        dangGuiCau = false;
        veLai();
      } catch (e) {
        if (luot === luotGuiCau) {
          datDap((e && e.message) || 'Chưa gửi được, anh thử lại nhé.');
        }
      } finally {
        if (luot === luotGuiCau) {
          dangGuiCau = false; cauDangGui = '';
          nutGui.disabled = false; nutDung.hidden = true;
          // Lịch đã vẽ lại trong lúc chờ thì mấy nút trên là bản cũ: vẽ lại theo trạng thái mới.
          if (!nutGui.isConnected && conSong()) veLai();
        }
      }
    };
    const nutGui = h('button', {
      class: 'nut nut-chinh', type: 'button', onclick: guiCau, disabled: dangGuiCau,
    }, bieuTuong('gui', 18), 'Gửi');
    oThem.addEventListener('keydown', (e) => { if (e.key === 'Enter') guiCau(); });

    const sapToi = tatCaMuc().filter((m) => m.ma > ngayChon && m.ma <= congNgay(ngayChon, 31));
    const lapLai = [];
    const daThay = new Set();
    for (const n of nhac) {
      if (n.lap && n.lap.kieu && n.lap.kieu !== 'khong' && !daThay.has(n.id)) {
        daThay.add(n.id); lapLai.push(mucNhac().find((m) => m.id === n.id));
      }
    }
    const thuLai = async () => { await napDuLieu(); veLai(); };

    // Đang gõ thì vẽ lại vẫn để con trỏ đúng chỗ cũ, không nhảy về nút.
    const oCu = document.activeElement;
    const dangGo = oCu && cho.contains(oCu) && oCu.matches('[data-o-them]')
      ? [oCu.selectionStart, oCu.selectionEnd] : null;
    cho.replaceChildren(h('div', { class: 'ds-lich' },
      h('section', { class: 'the ds-the-lich' },
        h('div', { class: 'ds-dau-lich' },
          h('button', {
            class: 'nut nut-icon', type: 'button', 'aria-label': 'Tuần trước',
            'data-bam': 'tuan-truoc',
            onclick: () => {
              dauTuanChon = congNgay(dauTuanChon, -7); ngayChon = dauTuanChon;
              veLai('[data-bam="tuan-truoc"]');
            },
          }, bieuTuong('trai')),
          h('button', {
            class: 'nut ds-ten-thang', type: 'button', 'data-bam': 'ca-thang',
            'aria-label': `Mở lịch ${thangTuan}`, onclick: moCaThang,
          }, thangTuan, h('span', { class: 'ds-mui-ten-xo', 'aria-hidden': 'true' }, '▾')),
          h('button', {
            class: 'nut nut-icon', type: 'button', 'aria-label': 'Tuần sau',
            'data-bam': 'tuan-sau',
            onclick: () => {
              dauTuanChon = congNgay(dauTuanChon, 7); ngayChon = dauTuanChon;
              veLai('[data-bam="tuan-sau"]');
            },
          }, bieuTuong('phai')),
          h('button', {
            class: 'nut', type: 'button', 'data-bam': 'hom-nay-lich',
            onclick: () => {
              ngayChon = homNay(); dauTuanChon = dauTuan(ngayChon);
              veLai('[data-bam="hom-nay-lich"]');
            },
          }, 'Hôm nay')),
        h('div', {
          class: 'ds-tuan', 'data-tuan': '',
          onclick: (e) => { if (!e.target.closest('button')) moCaThang(); },
        }, oTuan),
        loiSuKien ? baoLoi(loiSuKien, thuLai) : null,
        loiNhac ? baoLoi(loiNhac, thuLai) : null,
        h('h2', { class: 'ds-tieu-de-ngay' },
          `${thuChu(ngayChon)}, ${ngayNgan(ngayChon)}`
          + (chuAm(ngayChon, true) ? ` · âm lịch ${chuAm(ngayChon, true)}` : '')),
        viecNgay.length
          ? h('div', { class: 'ds-ds-viec' }, viecNgay.map((m) => hangMuc(m)))
          : dangTaiKhoang ? h('p', { class: 'chu-phu' }, 'Đang tải…')
            : (loiSuKien || loiNhac) ? null
              : h('p', { class: 'chu-phu' }, thieuNgay ? 'Ngày này chưa có nhắc việc.' : 'Ngày này chưa có việc nào.'),
        thieuNgay ? h('p', { class: 'chu-phu' }, thieuNgay) : null,
        modelNha && nguonNhac
          ? h('div', { class: 'ds-them-cau' }, oThem, nutGui, nutDung, dap) : null),
      h('aside', { class: 'ds-cot-phai-lich' },
        h('section', { class: 'the ds-the-phai' },
          h('h2', {}, 'Sắp tới'),
          sapToi.length
            ? h('div', { class: 'ds-ds-viec' }, sapToi.slice(0, 12).map((m) => h('div', {},
              h('div', { class: 'chu-phu ds-ngay-sap-toi' }, ngayChu(m.ma)), hangMuc(m, true))))
            : dangTaiKhoang ? h('p', { class: 'chu-phu' }, 'Đang tải…')
              : (loiSuKien || loiNhac) ? null
                : h('p', { class: 'chu-phu' }, thieuSapToi ? 'Chưa thấy việc nào.' : 'Chưa có việc nào trong 31 ngày tới.'),
          thieuSapToi ? h('p', { class: 'chu-phu' }, thieuSapToi) : null),
        h('section', { class: 'the ds-the-phai' },
          h('h2', {}, 'Nhắc lặp lại'),
          lapLai.length
            ? h('div', { class: 'ds-ds-viec' }, lapLai.map((m) => hangMuc(m, true)))
            : dangTaiKhoang ? h('p', { class: 'chu-phu' }, 'Đang tải…')
              : loiNhac ? null : h('p', { class: 'chu-phu' }, 'Chưa có nhắc lặp lại.')))));
    if (dangGo && oThem.isConnected) { oThem.focus({ preventScroll: true }); oThem.setSelectionRange(...dangGo); }
    else if (chonLai) requestAnimationFrame(() => cho.querySelector(chonLai)?.focus());
  }

  async function khoiTao() {
    cho.replaceChildren(h('p', { class: 'chu-phu' }, 'Đang tải lịch…'));
    try {
      ({ congCu } = await napDoiSong());
      if (!conSong()) return;
      nguonSuKien = tim(congCu, 'su_kien_sap_toi');
      nguonNhac = timDu(congCu, ['them', 'xong', 'xem']);
      nguonAm = tim(congCu, 'thang');
      await Promise.all([napDuLieu(), kiemModelNha()]);
      if (conSong()) veLai();
    } catch (e) {
      if (conSong()) cho.replaceChildren(baoLoi(e, khoiTao));
    }
  }
  await khoiTao();
  return () => {
    song = false;
    luotGuiCau += 1;
    for (const p of [...dsPopup]) p.dong();
    dsPopup.clear();
  };
}
