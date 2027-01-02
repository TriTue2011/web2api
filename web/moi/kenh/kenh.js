// Danh sách kênh, nơi nhận, gửi thử, cấu hình và số liệu kênh vào.
import {
  h, khungHai, oSo, oXo, trong, baoLoi, mo404, toast,
} from '../bo-phan.js';
import {
  taoTrang, chu, mang, goi, maDuong, nut, truong, khoi, canhBao,
  danhSach, oTim, boDau, tenVai, cacModule, khoaDich, thongDiep,
} from './chung.js';

const KHA_NANG_KENH = new Set(['kenh_ra', 'kenh_vao', 'webhook', 'hoi_vong']);

function khaNang(m) {
  return Array.isArray(m?.cung_cap)
    ? m.cung_cap.filter((v) => typeof v === 'string') : [];
}

function tinhTrang(m) {
  if (m.het_luot === true) return 'Không còn phản hồi';
  if (m.da_lien_ket === true) return 'Đã liên kết';
  if (m.can_cau_hinh === true && m.da_cau_hinh === false) return 'Cần cài đặt';
  if (m.da_lien_ket === false) return 'Chưa liên kết';
  if (m.da_cau_hinh === true) return 'Đã cấu hình';
  if (m.da_cau_hinh === false) return 'Chưa cấu hình';
  return '';
}

function docDich(j) {
  const ds = new Map();
  for (const x of mang(j?.kenh)) {
    if (!chu(x?.module) || !chu(x?.kenh_id)) continue;
    const dich = {
      module: x.module, kenh_id: x.kenh_id,
      ten: chu(x.ten), bot: chu(x.bot),
    };
    ds.set(khoaDich(dich), dich);
  }
  return [...ds.values()];
}

// Đóng hộp chỉ dọn phần hiển thị; yêu cầu đã gửi vẫn được theo dõi.
function choThaoTac(t, p, vung, tenViec, luuY) {
  const batDau = Date.now();
  let daXong = false;
  let dangHoi = null;
  let hen = null;
  const thoiGian = h('span', { class: 'chu-phu' });
  const tienTrinh = h('progress', {
    class: 'kn-tien-trinh', 'aria-label': tenViec,
  });

  function don() {
    if (hen !== null) { window.clearInterval(hen); hen = null; }
    vung.replaceChildren();
    vung.hidden = true;
  }
  function veGio() {
    if (!t.con() || !p.dangHien()) { don(); return; }
    const giay = Math.floor((Date.now() - batDau) / 1000);
    thoiGian.textContent = `${tenViec} · đã ${giay} giây`;
  }
  const dung = nut('Dừng', async () => {
    if (daXong || dangHoi || !t.con() || !p.dangHien()) return;
    dangHoi = t.xacNhan({ ten: 'Dừng chờ?', chu: luuY, nut: 'Dừng chờ' });
    let dongY;
    try { dongY = await dangHoi; } finally { dangHoi = null; }
    if (!dongY || daXong || !t.con()) return;
    don();
    if (p.dangHien()) p.dong();
    toast('Đã dừng chờ. Máy chủ vẫn có thể xử lý yêu cầu.');
  }, 'nut-nguy');

  vung.replaceChildren(h('div', { class: 'kn-dang-lam' },
    h('div', { class: 'kn-dang-lam-chu' }, thoiGian, tienTrinh), dung));
  vung.hidden = false;
  hen = window.setInterval(veGio, 1000);
  veGio();
  p.khiRa(don);
  t.khiDon(don);
  return {
    async xong() {
      daXong = true;
      don();
      if (dangHoi) {
        try { await dangHoi; } catch { /* Hộp đã đóng khi rời tab. */ }
      }
      return t.con();
    },
  };
}

// Gửi thử: người dùng chỉ chọn nơi nhận và gõ tin.
// Chỉ gửi một bản nội dung trong trường noi_dung.
// Gửi hai bản dưới hai tên khác nhau làm thân yêu cầu phình gấp đôi
// và dễ vượt trần 16 KiB của máy chủ.
function moGuiThu(t, m, dsDich) {
  if (!t.con() || !dsDich.length) return;
  const khoa = `gui-thu:${m.id}`;
  if (t.dangGhi(khoa)) { toast('Đang gửi thử qua kênh này.'); return; }

  let p;
  const vungCho = h('div', { class: 'kn-phan-phu', hidden: true });
  const loi = h('div', { class: 'chu-loi', role: 'alert', hidden: true });
  const bao = (s) => { loi.textContent = s; loi.hidden = !s; };

  const mucDich = dsDich.map((d) => ({
    gt: khoaDich(d),
    chu: [d.ten || d.kenh_id, d.bot && d.bot !== (d.ten || d.kenh_id) ? d.bot : '']
      .filter(Boolean).join(' · '),
  }));
  const oDich = oXo({
    nhan: 'Nơi nhận', muc: mucDich, gt: mucDich[0].gt, doi: () => bao(''),
  });
  const chonDich = oDich.querySelector('select');

  const oTin = h('textarea', {
    class: 'o-nhap kn-noi-dung', rows: 4, maxlength: 4000,
    placeholder: 'Gõ tin muốn gửi thử…',
  });
  oTin.value = 'Tin gửi thử từ trang Kênh.';
  oTin.addEventListener('input', () => bao(''));

  const gui = nut('Gửi thử', async (el) => {
    if (!p?.dangHien() || !t.con()) return;
    const dich = dsDich.find((d) => khoaDich(d) === chonDich.value) || dsDich[0];
    const tin = oTin.value.trim();
    if (!tin) { bao('Hãy gõ nội dung tin trước khi gửi.'); oTin.focus(); return; }
    const than = {
      kenh_id: dich.kenh_id,
      noi_dung: { van_ban: tin },
    };
    if (dich.bot) than.bot = dich.bot;
    // Trần mặc định của máy chủ là 16 KiB cho toàn thân.
    // Kiểm tra theo byte thật trước khi gửi để không bị từ chối 413.
    if (new TextEncoder().encode(JSON.stringify(than)).length > 16 * 1024) {
      bao('Tin quá dài. Hãy rút ngắn nội dung rồi gửi lại.');
      oTin.focus();
      return;
    }
    bao('');

    await t.ghi(el, khoa, async () => {
      const dieuKhien = [chonDich, oTin].filter((x) => !x.disabled);
      dieuKhien.forEach((x) => { x.disabled = true; });
      const viec = choThaoTac(t, p, vungCho, 'Đang gửi thử',
        'Dừng chờ gửi thử? Tin vẫn có thể đã được gửi đi.');
      try {
        const j = await goi(`api/gui/${maDuong(m.id)}`, 'POST', than);
        if (j?.ok !== true) throw new Error('Kênh chưa xác nhận đã gửi.');
        if (!await viec.xong()) return false;
        if (p.dangHien()) p.dong();
        toast(`Đã gửi thử tới ${dich.ten || dich.kenh_id}.`);
        return true;
      } catch (e) {
        if (!await viec.xong()) return false;
        const thongBao = thongDiep(e);
        if (p.dangHien()) bao(thongBao);
        else toast(`Chưa gửi thử được qua kênh ${m.ten}. ${thongBao}`);
        return false;
      } finally {
        if (t.con() && p.dangHien()) {
          dieuKhien.forEach((x) => { x.disabled = false; });
        }
      }
    });
  }, 'nut-chinh');

  p = t.hop({
    ten: 'Gửi thử',
    phu: m.ten,
    than: h('div', { class: 'kn-bieu-mau' },
      oDich,
      truong('Nội dung tin', oTin),
      loi,
      vungCho),
    chan: gui,
  });
  p?.khiRa(() => { oTin.value = ''; });
}

// Chỉ dùng tên trường được khai báo trong khuôn cấu hình.
function docKhuon(j) {
  if (!Array.isArray(j?.truong_cau_hinh)) return [];
  const congKhai = j.gia_tri && typeof j.gia_tri === 'object'
    && !Array.isArray(j.gia_tri) ? j.gia_tri : {};
  const ketQua = new Map();
  for (const khaiBao of j.truong_cau_hinh) {
    let ma = ''; let nhan = ''; let batBuoc = false; let kieu = '';
    if (typeof khaiBao === 'string') {
      ma = chu(khaiBao);
    } else if (khaiBao && typeof khaiBao === 'object' && !Array.isArray(khaiBao)) {
      const giaTriChu = Object.values(khaiBao)
        .filter((v) => typeof v === 'string' && v.trim());
      const trung = [...new Set(giaTriChu.filter((v) => Object.hasOwn(congKhai, v)))];
      if (chu(khaiBao.khoa)) ma = chu(khaiBao.khoa);
      else if (trung.length === 1) ma = trung[0];
      if (!ma) continue;
      nhan = chu(khaiBao.nhan);
      batBuoc = khaiBao.bat_buoc === true;
      kieu = giaTriChu.find((v) => (
        v === 'chuoi' || v === 'bi_mat' || v === 'danh_sach_bi_mat')) || '';
    }
    if (!ma || ketQua.has(ma)
      || ['__proto__', 'prototype', 'constructor'].includes(ma)
      || /[\u0000-\u001f]/.test(ma)) continue;
    const giaTri = Object.hasOwn(congKhai, ma) ? congKhai[ma] : undefined;
    const coTheHien = kieu === 'chuoi' && typeof giaTri === 'string'
      && !/(mat_khau|bi_mat|token|cookie|secret|password|api_key|webhook|chu_ky)/i.test(ma);
    ketQua.set(ma, {
      ma, nhan: nhan || ma, batBuoc, kieu,
      hienChu: coTheHien, giaTri: coTheHien ? giaTri : '',
    });
  }
  return [...ketQua.values()];
}

function moCaiDat(t, m, j, sauKhiLuu) {
  if (!t.con()) return;
  const ds = docKhuon(j);
  if (!ds.length) return;
  const khoa = `cau-hinh:${m.id}`;
  if (t.dangGhi(khoa)) { toast('Kênh này đang lưu cài đặt.'); return; }

  let p;
  const cacO = new Map();
  const vungCho = h('div', { class: 'kn-phan-phu', hidden: true });
  const loi = h('div', { class: 'chu-loi', role: 'alert', hidden: true });
  const bao = (s) => { loi.textContent = s; loi.hidden = !s; };

  function taoTruong(f) {
    const laDanhSach = f.kieu === 'danh_sach_bi_mat';
    const batBuoc = f.batBuoc && j.da_cau_hinh !== true;
    const ten = `${f.nhan}${batBuoc ? ' (bắt buộc)' : ''}`;
    const vung = h('div', { class: 'kn-truong-cau-hinh' });
    const o = h('input', {
      class: 'o-nhap',
      type: f.hienChu ? 'text' : 'password',
      autocomplete: f.hienChu ? 'off' : 'new-password',
      required: batBuoc, autocapitalize: 'none', spellcheck: 'false',
    });
    o.value = f.giaTri;
    const cacGiaTri = [o];
    const cacDong = h('div', { class: 'kn-cac-o' });
    cacDong.append(truong(ten, o,
      !f.hienChu && j.da_cau_hinh === true ? 'Để trống nếu không đổi.' : ''));
    vung.append(cacDong);
    if (laDanhSach) {
      const them = nut('Thêm giá trị', () => {
        const moi = h('input', {
          type: 'password', class: 'o-nhap', autocomplete: 'new-password',
          autocapitalize: 'none', spellcheck: 'false',
          'aria-label': `Giá trị mới của ${f.nhan}`,
        });
        const dong = h('div', { class: 'kn-hang-nhap' }, moi);
        const bo = nut('Bỏ', () => {
          const i = cacGiaTri.indexOf(moi);
          if (i >= 0) cacGiaTri.splice(i, 1);
          moi.value = ''; dong.remove();
          them.focus({ preventScroll: true });
        });
        dong.append(bo);
        cacGiaTri.push(moi);
        cacDong.append(dong);
        moi.focus();
      });
      vung.append(them);
    }
    cacO.set(f.ma, { f, o, cacGiaTri, vung });
    return vung;
  }

  const danhMuc = danhSach({
    ma: 'kn-truong-cau-hinh', tim: 'Tìm mục cài đặt',
    khoa: (f) => f.ma, chuTim: (f) => `${f.nhan} ${f.ma}`,
    chuKy: (f) => f.ma,
    veDong: (f) => cacO.get(f.ma)?.vung || taoTruong(f),
  });
  danhMuc.dat(ds);

  const luu = nut('Lưu cài đặt', async (el) => {
    if (!p?.dangHien() || !t.con()) return;
    bao('');
    const cauHinh = Object.create(null);
    for (const f of ds) {
      const muc = cacO.get(f.ma);
      if (!muc) {
        if (f.batBuoc && j.da_cau_hinh !== true) {
          bao(`Hãy điền mục ${f.nhan}.`); return;
        }
        continue;
      }
      const { o, cacGiaTri } = muc;
      if (f.kieu === 'danh_sach_bi_mat') {
        const moi = cacGiaTri.map((x) => x.value).filter((v) => v.trim());
        if (f.batBuoc && j.da_cau_hinh !== true && !moi.length) {
          bao(`Hãy điền mục ${f.nhan}.`);
          if (o.isConnected) o.focus();
          return;
        }
        if (moi.length) cauHinh[f.ma] = moi;
        continue;
      }
      if (f.batBuoc && j.da_cau_hinh !== true && !o.value.trim()) {
        bao(`Hãy điền mục ${f.nhan}.`);
        if (o.isConnected) o.focus();
        return;
      }
      if (f.hienChu) { if (o.value !== f.giaTri) cauHinh[f.ma] = o.value; }
      else if (o.value.trim()) cauHinh[f.ma] = o.value;
    }
    if (!Object.keys(cauHinh).length) {
      bao('Bạn chưa thay đổi mục nào.'); return;
    }
    if (j.da_cau_hinh === true && ds.some((f) => (
      f.kieu === 'danh_sach_bi_mat' && Object.hasOwn(cauHinh, f.ma)))) {
      const dongY = await t.xacNhan({
        ten: 'Đổi danh sách bí mật?',
        chu: `Danh sách mới có thể thay thế các giá trị đang dùng của ${m.ten}. Hãy kiểm tra trước khi lưu.`,
        nut: 'Lưu',
      });
      if (!dongY || !t.con() || !p.dangHien()) return;
    }
    await t.ghi(el, khoa, async () => {
      const cacDieuKhien = [...danhMuc.phanTu
        .querySelectorAll('input,button,select')].filter((x) => !x.disabled);
      cacDieuKhien.forEach((x) => { x.disabled = true; });
      const viec = choThaoTac(t, p, vungCho, 'Đang kiểm tra cài đặt',
        'Dừng chờ cài đặt kênh? Máy chủ vẫn có thể lưu những thay đổi đã gửi.');
      try {
        const ketQua = await goi(`api/modules/${maDuong(m.id)}/cai`,
          'POST', { cau_hinh: cauHinh });
        if (ketQua?.ok !== true) {
          throw new Error('Kênh chưa chấp nhận cài đặt mới.');
        }
        if (!await viec.xong()) return false;
        if (p.dangHien()) p.dong();
        toast(`Đã lưu cài đặt kênh ${m.ten}.`);
        sauKhiLuu(m.id);
        return true;
      } catch (e) {
        if (!await viec.xong()) return false;
        if (mo404(e)) {
          toast(`Chưa lưu cài đặt kênh ${m.ten}. Máy chủ không hỗ trợ cài đặt kênh này.`);
          if (p.dangHien()) p.dong();
          sauKhiLuu(m.id, true);
          return false;
        }
        const thongBao = thongDiep(e);
        if (p.dangHien()) bao(thongBao);
        else toast(`Chưa lưu được cài đặt kênh ${m.ten}. ${thongBao}`);
        return false;
      } finally {
        for (const ten of Object.keys(cauHinh)) delete cauHinh[ten];
        if (t.con() && p.dangHien()) {
          cacDieuKhien.forEach((x) => { x.disabled = false; });
        }
      }
    });
  }, 'nut-chinh');

  p = t.hop({
    ten: 'Cài đặt kênh', phu: m.ten,
    than: h('div', { class: 'kn-bieu-mau' },
      h('p', { class: 'chu-phu' },
        'Chỉ gửi những mục đã thay đổi. Máy chủ sẽ kiểm tra trước khi lưu.'),
      danhMuc.phanTu, loi, vungCho),
    chan: luu,
  });
  p?.khiRa(() => {
    for (const muc of cacO.values()) {
      for (const o of muc.cacGiaTri) o.value = '';
    }
    cacO.clear();
  });
}

function veBoDem(j) {
  const cacSo = [
    ['nhan', 'Tin đã nhận'], ['trung', 'Tin trùng'],
    ['tu_choi', 'Bị từ chối'], ['vuot_han', 'Vượt hạn'],
    ['lenh_chay', 'Lệnh đã chạy'],
  ];
  const ds = cacSo.filter(([ma]) => Number.isInteger(j?.[ma]));
  if (!ds.length && j?.loi_kho !== true) {
    throw new Error('Không đọc được các bộ đếm của kênh vào.');
  }
  return h('section', { class: 'kn-khoi kn-thong-ke' },
    h('div', { class: 'kn-dau-khoi' },
      h('h2', {}, 'Kênh vào'),
      h('span', { class: 'chu-phu' }, 'Tính từ lúc máy chủ khởi động')),
    j.loi_kho === true
      ? h('div', { class: 'loi', role: 'alert' },
        h('span', { class: 'chu-loi' },
          'Không đọc được sổ quyền của kênh vào. Hãy kiểm tra kho dữ liệu.'))
      : null,
    h('div', { class: 'kn-dai-so' },
      ds.map(([ma, nhan]) => oSo({
        nhan, so: j[ma].toLocaleString('vi-VN'),
      }))));
}

function danhSachLenh() {
  const ds = danhSach({
    ma: 'kn-lenh', tim: 'Tìm lệnh hoặc ý nghĩa',
    khoa: (x) => x.ten,
    chuTim: (x) => `${x.ten} ${x.mo_ta} ${tenVai(x.vai_toi_thieu)}`,
    rong: 'Chưa có lệnh nào được công bố.',
    hang: (x) => ({
      ten: h('strong', { class: 'kn-ten-lenh' }, x.ten),
      phu: x.mo_ta,
      phai: x.vai_toi_thieu === 'quan_tri'
        ? 'Quản trị'
        : `Từ ${tenVai(x.vai_toi_thieu).toLocaleLowerCase('vi-VN')}`,
    }),
  });
  const el = khoi('Lệnh gõ được trong kênh',
    h('p', { class: 'chu-phu' },
      'Gõ lệnh trong cuộc trò chuyện riêng. Cột bên phải là vai tối thiểu.'),
    ds.phanTu);
  return {
    dat(j) {
      const cacLenh = new Map();
      for (const x of mang(j)) {
        if (!chu(x?.ten)) continue;
        cacLenh.set(x.ten, {
          ten: x.ten, mo_ta: chu(x.mo_ta),
          vai_toi_thieu: chu(x.vai_toi_thieu),
        });
      }
      ds.dat([...cacLenh.values()]);
      return el;
    },
  };
}

export function ve(choVe, nguCanh) {
  const t = taoTrang(choVe, nguCanh);
  const datTinhNang = t.phan();
  const datModule = t.phan();
  const datDich = t.phan();
  const datKhung = t.phan();
  const datSo = t.phan();
  const datLenh = t.phan();

  let tinhNang = new Map();
  let modules = new Map();
  let cacKenh = new Map();
  let dich = [];
  let coDanhSachDich = false;
  let daDocTinhNang = false;
  let daDocModule = false;
  let dangChon = '';
  let gioiHan = 60;
  let luotCauHinh = 0;
  let cauHinh = null;
  const khongCaiDuoc = new Set();

  const tim = oTim('kn-tim-kenh', 'Tìm kênh');
  const them = nut('Xem thêm', () => { gioiHan += 60; veDanhMuc(); },
    'kn-xem-them');
  const thanhTim = h('div', { class: 'kn-tim-kenh' }, tim, them);
  const goc = h('div', { class: 'kn-khung-kenh' }, thanhTim);
  const benPhai = h('section', { class: 'the kn-khoi kn-chi-tiet-kenh' });
  const trangThaiDt = h('span', { class: 'chu-phu kn-trang-thai-dt' });
  const tenKenh = h('h2', {}, 'Nơi nhận');
  const vungCauHinh = h('div', { class: 'kn-phan-phu' });
  const vungDich = h('div', { class: 'kn-phan-phu' });

  const nutGui = nut('Gửi thử', () => {
    const m = cacKenh.get(dangChon);
    if (m) moGuiThu(t, m, layDich(m.id));
  }, 'nut-chinh');
  nutGui.hidden = true;

  const nutCai = nut('Cài đặt kênh', () => {
    const m = cacKenh.get(dangChon);
    if (!m || !cauHinh || cauHinh.id !== m.id) return;
    moCaiDat(t, m, cauHinh, sauKhiLuu);
  });
  nutCai.hidden = true;

  const tacVu = h('div', { class: 'kn-tac-vu' }, nutGui, nutCai);
  const dau = h('div', { class: 'kn-dau-khoi' },
    h('div', { class: 'kn-ten-kenh' }, tenKenh, trangThaiDt), tacVu);
  benPhai.append(dau, vungCauHinh, vungDich);

  const khung = khungHai({
    nhan: 'Chọn kênh', nhom: [], than: benPhai,
    doi: (id) => { chonKenh(id); },
  });
  goc.append(khung);
  t.khiDon(() => { luotCauHinh++; khung.huy(); });

  let danhMucDich = null;
  let idDanhMuc = '';
  const layDich = (id) => dich.filter((x) => x.module === id);

  function veDich() {
    const m = cacKenh.get(dangChon);
    if (!m) { nutGui.hidden = true; return; }
    const ds = layDich(m.id);
    trangThaiDt.textContent = tinhTrang(m);
    trangThaiDt.hidden = !trangThaiDt.textContent;
    // Chỉ kênh khai báo gửi ra và đã có nơi nhận mới gửi thử được.
    nutGui.hidden = !(coDanhSachDich && ds.length
      && khaNang(m).includes('kenh_ra'));
    if (!coDanhSachDich) {
      vungDich.replaceChildren();
      vungDich.hidden = true;
      tenKenh.textContent = 'Kênh đang chọn';
      danhMucDich = null;
      idDanhMuc = '';
      return;
    }
    tenKenh.textContent = 'Nơi nhận';
    vungDich.hidden = false;
    if (idDanhMuc !== m.id || !danhMucDich) {
      idDanhMuc = m.id;
      danhMucDich = danhSach({
        ma: `kn-dich-${m.id}`, tim: 'Tìm nơi nhận hoặc bot',
        khoa: khoaDich,
        chuTim: (x) => `${x.ten} ${x.kenh_id} ${x.bot}`,
        rong: 'Chưa có nơi nhận nào được liệt kê cho kênh này.',
        hang: (x) => ({
          ten: x.ten || x.kenh_id,
          phu: x.ten && x.ten !== x.kenh_id ? x.kenh_id : '',
          phai: x.bot,
        }),
      });
      vungDich.replaceChildren(danhMucDich.phanTu);
    }
    danhMucDich.dat(ds);
  }

  async function napCauHinh(id) {
    const luot = ++luotCauHinh;
    const m = cacKenh.get(id);
    const con = () => t.con() && luot === luotCauHinh && dangChon === id;
    cauHinh = null;
    nutCai.hidden = true;
    vungCauHinh.replaceChildren();
    vungCauHinh.hidden = true;
    if (!m || m.tu_xa === true || khongCaiDuoc.has(id)) return;
    try {
      const j = await goi(`api/modules/${maDuong(id)}/cau-hinh`);
      if (!con()) return;
      if (j?.id !== id) {
        throw new Error('Máy chủ trả về cài đặt của kênh khác.');
      }
      if (!docKhuon(j).length) return;
      cauHinh = j;
      nutCai.hidden = false;
    } catch (e) {
      if (!con() || mo404(e)) return;
      vungCauHinh.hidden = false;
      vungCauHinh.replaceChildren(baoLoi(e, () => napCauHinh(id)));
    }
  }

  function chonKenh(id) {
    if (!t.con() || !cacKenh.has(id)) return;
    const daDoi = dangChon !== id;
    dangChon = id;
    veDich();
    if (daDoi) void napCauHinh(id);
  }

  function veDanhMuc() {
    if (!t.con()) return;
    const ds = [...cacKenh.values()];
    const tu = boDau(tim.value);
    const ketQua = ds.filter((m) => (
      !tu || boDau(`${m.ten} ${m.id} ${tinhTrang(m)}`).includes(tu)));
    const hien = ketQua.slice(0, gioiHan);
    tim.hidden = ds.length <= 8 && !tim.value;
    them.hidden = ketQua.length <= gioiHan;
    thanhTim.hidden = tim.hidden && them.hidden;
    if (!ds.length) {
      dangChon = '';
      luotCauHinh++;
      nutGui.hidden = true;
      nutCai.hidden = true;
      khung.datNhom([]);
      khung.hidden = true;
      if (daDocTinhNang || daDocModule) {
        datKhung(trong('Chưa có tiện ích nào khai báo khả năng gửi hoặc nhận tin.'));
      } else datKhung();
      return;
    }
    datKhung(goc);
    khung.hidden = false;
    if (!hien.length) {
      luotCauHinh++;
      dangChon = '';
      nutGui.hidden = true;
      nutCai.hidden = true;
      khung.datNhom([]);
      khung.datThan(trong('Không tìm thấy kênh phù hợp. Hãy đổi từ tìm.'));
      return;
    }
    khung.datNhom([{
      ma: 'kenh',
      muc: hien.map((m) => ({ ma: m.id, ten: m.ten, phu: tinhTrang(m) })),
    }]);
    if (benPhai.parentElement !== khung.querySelector('.khung-hai-than')) {
      khung.datThan(benPhai);
    }
    const id = khung.dataset.nganHienTai;
    if (id && cacKenh.has(id)) chonKenh(id);
  }

  function ghepKenh() {
    if (!t.con()) return;
    const moi = new Map();
    for (const id of new Set([...tinhNang.keys(), ...modules.keys()])) {
      const a = tinhNang.get(id);
      const b = modules.get(id);
      const cungCap = [...new Set([...khaNang(a), ...khaNang(b)])];
      if (!cungCap.some((v) => KHA_NANG_KENH.has(v))) continue;
      moi.set(id, {
        ...b, ...a, id,
        ten: chu(a?.ten) || chu(b?.ten) || id,
        cung_cap: cungCap,
      });
    }
    cacKenh = moi;
    veDanhMuc();
  }

  tim.addEventListener('input', () => { gioiHan = 60; veDanhMuc(); });

  const napTinhNang = t.doc(datTinhNang, 'api/tinh-nang', (j) => {
    tinhNang = cacModule(j?.modules);
    daDocTinhNang = true;
    datTinhNang();
    ghepKenh();
  }, {
    chuCho: 'Đang tìm các kênh…',
    an: () => { tinhNang.clear(); daDocTinhNang = false; ghepKenh(); },
  });

  const napModule = t.doc(datModule, 'api/modules', (j) => {
    modules = cacModule(j?.modules);
    daDocModule = true;
    datModule(...(chu(j?.canh_bao) ? [canhBao(j.canh_bao)] : []));
    ghepKenh();
  }, {
    chuCho: 'Đang đọc tình trạng tiện ích…',
    an: () => { modules.clear(); daDocModule = false; ghepKenh(); },
  });

  const napDich = t.doc(datDich, 'api/thong-bao', (j) => {
    dich = docDich(j);
    coDanhSachDich = true;
    datDich();
    veDich();
  }, {
    chuCho: 'Đang đọc nơi nhận…',
    an: () => { coDanhSachDich = false; dich = []; veDich(); },
    loi: () => { coDanhSachDich = false; dich = []; veDich(); },
  });

  function sauKhiLuu(id, khongHoTro = false) {
    if (!t.con()) return;
    if (khongHoTro) {
      khongCaiDuoc.add(id);
      if (dangChon === id) {
        luotCauHinh++;
        cauHinh = null;
        nutCai.hidden = true;
        vungCauHinh.replaceChildren();
        vungCauHinh.hidden = true;
      }
      return;
    }
    void napTinhNang(true);
    void napModule(true);
    void napDich(true);
    if (dangChon === id) void napCauHinh(id);
  }

  const napSo = t.doc(datSo, 'api/kenh-vao/trang-thai', (j) => {
    datSo(veBoDem(j));
  }, { chuCho: 'Đang đọc số liệu kênh vào…' });

  const lenh = danhSachLenh();
  const napLenh = t.doc(datLenh, 'api/kenh-vao/lenh', (j) => {
    datLenh(lenh.dat(j));
  }, { chuCho: 'Đang đọc danh sách lệnh…' });

  void napTinhNang();
  void napModule();
  void napDich();
  void napSo();
  void napLenh();
  return t.don;
}
