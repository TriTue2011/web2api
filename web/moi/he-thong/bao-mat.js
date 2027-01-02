// Bảo mật tài khoản và các thiết lập dành cho quản trị viên.
import { h, oTich, toast, hangMuc, trong } from '../bo-phan.js';
import { K, taoTab, voiTaiKhoan, taiQuyen, goi, loi, maDuong, kiemDanhSach, danhSach, nut, hang, cot, chuPhu, truong, matKhau, bieuMau, hienBiMat, hienKhoa, dongThongTin, noiChu, chuQuyen, chonQuyen, quyenDaCai, dongKhoa, chiTietKhoa, voiKhoa } from './chung2.js';
const HAI_LOP = 'api/toi/2fa', KHOA_TOI = 'api/toi/khoa', KHOA_DANG_NHAP = 'api/bao-mat/khoa-dang-nhap';
const MAT_KHAU_XEM = 'api/trinh-duyet/mat-khau-vnc', MAN_HINH = 'api/trinh-duyet/man-hinh';
function oMa() { return h('input', { type: 'text', autocomplete: 'one-time-code', spellcheck: 'false', autocapitalize: 'none' }); }
function doiMatKhau(tab, batHaiLop) {
  const bangChung = batHaiLop ? oMa() : matKhau({ autocomplete: 'current-password' });
  const moi = matKhau({ autocomplete: 'new-password' }), lap = matKhau({ autocomplete: 'new-password' });
  bieuMau(tab, { ten: 'Đổi mật khẩu', nhan: 'Đổi mật khẩu',
    than: [truong(batHaiLop ? 'Mã hai lớp hoặc mã khôi phục' : 'Mật khẩu hiện tại', bangChung), truong('Mật khẩu mới', moi, 'Dùng ít nhất 12 ký tự.'), truong('Nhập lại mật khẩu mới', lap)],
    gui: async (p, con) => {
      const chung = batHaiLop ? bangChung.value.trim() : bangChung.value;
      if (!chung) throw loi(batHaiLop ? 'Hãy nhập mã hai lớp hoặc mã khôi phục.' : 'Hãy nhập mật khẩu hiện tại.');
      if ([...moi.value].length < 12) throw loi('Mật khẩu mới cần ít nhất 12 ký tự.');
      if (moi.value !== lap.value) throw loi('Hai lần nhập mật khẩu mới không khớp.');
      const json = batHaiLop ? { ma_2fa: chung, mat_khau_moi: moi.value } : { mat_khau_cu: chung, mat_khau_moi: moi.value };
      try { await goi('api/toi/mat-khau', 'POST', json); if (!con()) return; p.dong(); toast('Đã đổi mật khẩu.'); }
      finally { json.mat_khau_moi = ''; if ('ma_2fa' in json) json.ma_2fa = ''; if ('mat_khau_cu' in json) json.mat_khau_cu = ''; }
    } });
}
function hienMaKhoiPhuc(tab, j) {
  const ds = j?.ma_khoi_phuc;
  if (!Array.isArray(ds) || !ds.length || ds.some((ma) => typeof ma !== 'string' || !ma)) return false;
  let chu = ds.join('\n'); ds.fill('');
  try { hienBiMat(tab, { ten: 'Mã khôi phục', giaTri: chu, phu: 'Hãy chép và cất các mã này ở nơi an toàn. Mỗi mã chỉ dùng một lần.' }); return true; }
  finally { chu = ''; }
}
function xacNhanHaiLop(tab, biMat, capNhat) {
  const khoa = h('div', { class: 'ht-bi-mat', tabindex: '0' }, biMat); biMat = '';
  const ma = oMa(); ma.inputMode = 'numeric';
  let p;
  const chep = nut('Chép', async () => {
    if (!p?.dangHien() || !khoa.textContent) return;
    try { await navigator.clipboard.writeText(khoa.textContent); if (tab.con() && p.dangHien()) toast('Đã chép khoá xác thực.'); }
    catch {
      if (!tab.con() || !p.dangHien()) return;
      const vung = document.createRange(); vung.selectNodeContents(khoa);
      const chon = window.getSelection(); chon?.removeAllRanges(); chon?.addRange(vung);
      toast('Hãy chép phần đã chọn bằng tay.');
    }
  });
  p = bieuMau(tab, { ten: 'Bật xác thực hai lớp', nhan: 'Xác nhận và bật',
    than: [chuPhu('1. Mở ứng dụng xác thực. Chọn nhập khoá bằng chữ, theo thời gian.'), khoa, chep, truong('2. Nhập mã 6 số đang hiện trong ứng dụng', ma)],
    khiRa: () => { khoa.textContent = ''; ma.value = ''; },
    gui: async (hop, con) => {
      const giaTri = ma.value.replace(/\s+/g, '');
      if (!/^\d{6}$/.test(giaTri)) throw loi('Hãy nhập đủ 6 số từ ứng dụng xác thực.');
      const j = await goi(`${HAI_LOP}/xac-nhan`, 'POST', { ma: giaTri }); if (!con()) return;
      khoa.textContent = ''; hop.dong(); if (!tab.con()) return;
      capNhat(true);
      toast(hienMaKhoiPhuc(tab, j) ? 'Đã bật xác thực hai lớp.' : 'Đã bật hai lớp. Máy chủ không trả về mã khôi phục.');
    } });
}
function batDauHaiLop(tab, capNhat) {
  const mk = matKhau({ autocomplete: 'current-password' });
  bieuMau(tab, { ten: 'Bật xác thực hai lớp', nhan: 'Tiếp tục',
    than: [chuPhu('Bạn cần một ứng dụng xác thực trên điện thoại.'), truong('Mật khẩu hiện tại', mk)],
    gui: async (p, con) => {
      if (!mk.value) throw loi('Hãy nhập mật khẩu hiện tại.');
      const j = await goi(`${HAI_LOP}/bat-dau`, 'POST', { mat_khau: mk.value });
      if (!con()) return;
      if (typeof j?.bi_mat !== 'string' || !j.bi_mat) throw loi('Máy chủ không trả về khoá để thêm vào ứng dụng.');
      let biMat = j.bi_mat; j.bi_mat = ''; if ('uri' in j) j.uri = '';
      try { p.dong(); if (tab.con()) xacNhanHaiLop(tab, biMat, capNhat); } finally { biMat = ''; }
    } });
}
function quanLyHaiLop(tab, taoLai, capNhat) {
  const mk = matKhau({ autocomplete: 'current-password' }), ma = oMa();
  bieuMau(tab, { ten: taoLai ? 'Tạo lại mã khôi phục' : 'Tắt xác thực hai lớp', nhan: taoLai ? 'Tạo lại mã' : 'Tắt hai lớp', nguyHiem: true,
    than: [truong('Mật khẩu hiện tại', mk), truong('Mã hai lớp hoặc mã khôi phục', ma)],
    gui: async (p, con) => {
      if (!mk.value || !ma.value.trim()) throw loi('Hãy nhập cả mật khẩu và mã xác thực.');
      const dongY = await tab.xacNhan({ ten: taoLai ? 'Thay các mã khôi phục?' : 'Tắt xác thực hai lớp?', chu: taoLai ? 'Các mã khôi phục cũ sẽ không dùng được nữa.' : 'Tài khoản của bạn sẽ không còn lớp bảo vệ thứ hai khi đăng nhập.', nut: taoLai ? 'Tạo lại' : 'Tắt hai lớp', nguyHiem: true });
      if (!dongY || !con()) return;
      const j = await goi(`${HAI_LOP}/${taoLai ? 'tao-lai-ma-khoi-phuc' : 'tat'}`, 'POST', { mat_khau: mk.value, ma: ma.value.trim() });
      if (!con()) return; p.dong(); if (!tab.con()) return;
      capNhat(taoLai);
      if (taoLai) toast(hienMaKhoiPhuc(tab, j) ? 'Đã tạo lại mã khôi phục.' : 'Máy chủ không trả về mã khôi phục mới.');
      else toast('Đã tắt xác thực hai lớp.');
    } });
}
function phanTaiKhoan(tab) {
  let batHaiLop = typeof tab.batHaiLop === 'boolean' ? tab.batHaiLop : tab.toi?.bat_2fa === true;
  let taiHaiLop;
  const ten = tab.toi?.ten_dang_nhap || tab.toi?.id || '';
  tab.themPhan(h('section', { class: 'the ht-phan' }, h('div', { class: 'ht-dau' }, h('h2', {}, 'Tài khoản của tôi'), ten ? h('span', { class: 'chu-phu ht-dem' }, ten) : null, nut('Đổi mật khẩu', () => doiMatKhau(tab, batHaiLop)))));
  function ghiNhan(bat) { batHaiLop = bat; tab.batHaiLop = bat; tab.toi = { ...tab.toi, bat_2fa: bat }; }
  function capNhat(bat) { ghiNhan(bat); if (tab.con()) void taiHaiLop(); void K.napToi().catch(() => {}); }
  taiHaiLop = tab.phan('Xác thực hai lớp', async () => {
    const j = await goi(HAI_LOP);
    if (typeof j?.bat !== 'boolean') throw loi('Không đọc được trạng thái xác thực hai lớp.');
    return j;
  }, (j) => {
    ghiNhan(j.bat);
    if (!j.bat) return hangMuc({ ten: 'Chưa bật', phu: 'Khi đăng nhập, bạn sẽ cần thêm mã từ ứng dụng xác thực.', phai: nut('Bật', () => batDauHaiLop(tab, capNhat), 'nut-chinh') });
    return cot(hangMuc({ ten: 'Đang bật', phu: Number.isInteger(j.so_ma_khoi_phuc_con_lai) ? `Còn ${j.so_ma_khoi_phuc_con_lai} mã khôi phục` : null, trangThai: 'tot' }),
      hang(nut('Tạo lại mã khôi phục', () => quanLyHaiLop(tab, true, capNhat)), nut('Tắt hai lớp', () => quanLyHaiLop(tab, false, capNhat), 'nut-nguy')));
  });
  return () => batHaiLop;
}
function taoKhoaToi(tab, tai) {
  const ten = h('input', { type: 'text', autocomplete: 'off', spellcheck: 'false' });
  const quanTri = tab.toi?.vai === 'admin';
  const ds = quanTri ? quyenDaCai(tab.tinhNang) : Array.isArray(tab.toi?.pham_vi_toi_da) ? tab.toi.pham_vi_toi_da : [];
  const quyen = chonQuyen({ ds, daChon: ds.length ? [ds[0]] : [], tatCa: quanTri, tinhNang: tab.tinhNang });
  bieuMau(tab, { ten: 'Tạo khoá API của tôi', nhan: 'Tạo khoá', than: [truong('Tên ứng dụng', ten, 'Có thể để trống.'), quyen.goc],
    gui: async (p, con) => {
      const phamVi = quyen.lay();
      if (!phamVi.length) throw loi('Hãy chọn ít nhất một quyền.');
      if (!quanTri && phamVi.some((v) => !ds.includes(v))) throw loi('Quyền đã chọn vượt quá giới hạn của tài khoản.');
      const j = await goi(KHOA_TOI, 'POST', { nhan: ten.value.trim() || 'Khoá của tôi', pham_vi: phamVi });
      if (!con()) return;
      if (!j?.khoa || typeof j.khoa_tho !== 'string' || !j.khoa_tho) throw loi('Không nhận được khoá API mới.');
      let moi = j.khoa_tho; j.khoa_tho = '';
      try { p.dong(); if (!tab.con()) return; hienKhoa(tab, 'Khoá API của tôi', moi, j.khoa.pham_vi || phamVi); toast('Đã tạo khoá API.'); void tai(); }
      finally { moi = ''; }
    } });
}
function moKhoaToi(tab, k, tai, ds) {
  const ten = k.nhan || k.id; let p;
  async function thuHoi() {
    const dongY = await tab.xacNhan({ ten: 'Thu hồi khoá API?', chu: `Thu hồi khoá «${ten}»? Các ứng dụng dùng khoá này sẽ phải đổi khoá.`, nut: 'Thu hồi', nguyHiem: true });
    if (!dongY || !p.dangHien()) return;
    await goi(`${KHOA_TOI}/${maDuong(k.id)}`, 'DELETE'); if (!tab.con()) return;
    if (p.dangHien()) p.dong(); ds.bo(k.id); toast('Đã thu hồi khoá API.'); await tai();
  }
  p = tab.moHop({ ten: 'Khoá API của tôi', than: cot(dongThongTin('Tên khoá', ten), chiTietKhoa(k, tab.tinhNang)), chan: nut('Thu hồi khoá', thuHoi, 'nut-nguy') });
}
function phanKhoaToi(tab) {
  let tai; const so = h('span', { class: 'ht-dem chu-phu' });
  const tao = nut('Tạo khoá', () => taoKhoaToi(tab, tai), 'nut-chinh', { 'data-bam': 'tao' });
  const ds = danhSach({ ma: 'ht-khoa-ca-nhan', ten: 'khoá API', khoa: (k) => k.id,
    tim: (k) => noiChu(k.nhan, k.id, chuQuyen(k.pham_vi, tab.tinhNang)),
    rong: 'Bạn chưa có khoá API. Hãy tạo khoá cho ứng dụng cần dùng.',
    ve: (k) => dongKhoa(k, tab.tinhNang, () => moKhoaToi(tab, k, tai, ds)) });
  tai = tab.phan('Khoá API của tôi', async () => {
    const j = await goi(KHOA_TOI);
    return kiemDanhSach(j?.khoa).map((k) => ({ id: k.id, nhan: k.nhan, bat: k.bat, pham_vi: k.pham_vi, tao_luc: k.tao_luc, dung_cuoi: k.dung_cuoi, so_luot: k.so_luot }));
  }, (moi) => { so.textContent = `${moi.length} khoá`; return ds.dat(moi); }, so, tao);
  return ds;
}
function nhanKhoaDangNhap(m) { return m.loai === 'ip' ? m.ip || '' : m.loai === 'cap_ip_ten' ? noiChu(m.ten, m.ip) : m.ten || ''; }
function phuKhoaDangNhap(m) {
  const loai = m.loai === 'ip' ? 'Địa chỉ IP' : m.loai === 'cap_ip_ten' ? 'Tài khoản từ địa chỉ IP' : 'Tài khoản';
  const giay = m.con_lai_giay;
  if (!Number.isFinite(giay) || giay < 0) return loai;
  return `${loai} · còn ${giay < 60 ? `${giay} giây` : `${Math.ceil(giay / 60)} phút`}`;
}
function phanKhoaDangNhap(tab) {
  let tai; const so = h('span', { class: 'ht-dem chu-phu' });
  const lamMoi = nut('Làm mới', () => tai());
  const boTatCa = nut('Bỏ chặn tất cả', () => boChan({ loai: 'tat_ca' }), 'nut-nguy');
  async function boChan(json, ten) {
    const tatCa = json.loai === 'tat_ca';
    const dongY = await tab.xacNhan({ ten: tatCa ? 'Bỏ chặn tất cả?' : 'Bỏ chặn đăng nhập?', chu: tatCa ? 'Cho phép thử đăng nhập lại từ tất cả tài khoản và địa chỉ đang bị chặn?' : `Cho phép «${ten}» thử đăng nhập lại?`, nut: 'Bỏ chặn', nguyHiem: true });
    if (!dongY || !tab.con()) return;
    const j = await goi(`${KHOA_DANG_NHAP}/bo-chan`, 'POST', json); if (!tab.con()) return;
    toast(Number.isInteger(j?.da_bo) ? `Đã bỏ chặn ${j.da_bo} mục.` : 'Đã gửi yêu cầu bỏ chặn.');
    await tai();
  }
  const ds = danhSach({ ma: 'ht-khoa-dang-nhap', ten: 'tài khoản hoặc địa chỉ IP', khoa: (m) => m.maDong,
    tim: (m) => noiChu(nhanKhoaDangNhap(m), phuKhoaDangNhap(m)),
    rong: 'Không có tài khoản hay địa chỉ nào đang bị chặn.',
    ve: (m) => {
      let thaoTac = null;
      if (m.loai === 'ip' && typeof m.ip === 'string' && m.ip.trim()) thaoTac = nut('Bỏ chặn', () => boChan({ loai: 'ip', ip: m.ip }, m.ip), 'nut-nho');
      else if (['tai_khoan', 'cap_ip_ten'].includes(m.loai) && typeof m.ten === 'string' && m.ten.trim())
        thaoTac = nut(m.loai === 'cap_ip_ten' ? 'Gỡ cho tài khoản' : 'Bỏ chặn', () => boChan({ loai: 'tai_khoan', ten: m.ten }, m.ten), 'nut-nho');
      return hangMuc({ ten: nhanKhoaDangNhap(m), phu: phuKhoaDangNhap(m), phai: thaoTac });
    } });
  const than = cot(chuPhu('Các mục bị khoá tạm thời do đăng nhập sai nhiều lần.'), ds.goc, hang(boTatCa));
  tai = tab.phan('Khoá đăng nhập', async () => {
    const j = await goi(KHOA_DANG_NHAP), mang = kiemDanhSach(j?.khoa), lan = new Map();
    return mang.map((m) => {
      if (!m || typeof m !== 'object' || !['ip', 'tai_khoan', 'cap_ip_ten'].includes(m.loai) || !nhanKhoaDangNhap(m)) throw loi('Không đọc được một mục trong danh sách bị chặn.');
      const khoa = JSON.stringify([m.loai, m.ten, m.ip]), soLan = lan.get(khoa) || 0; lan.set(khoa, soLan + 1);
      return { maDong: `${khoa}:${soLan}`, loai: m.loai, ip: m.ip, ten: m.ten, con_lai_giay: m.con_lai_giay };
    });
  }, (moi) => { so.textContent = `${moi.length} đang chặn`; boTatCa.hidden = !moi.length; ds.dat(moi); return than; }, so, lamMoi);
}
function phanCongQuanTri(tab) {
  tab.phan('Địa chỉ quản trị', async () => {
    const j = await goi('api/bao-mat/trang-thai');
    if (typeof j?.cong_ip_quan_tri_trong !== 'boolean' || !Number.isInteger(j?.so_mang)) throw loi('Không đọc được trạng thái cổng quản trị.');
    return j;
  }, (j) => cot(dongThongTin('Số mạng đã cấu hình', j.so_mang),
    j.cong_ip_quan_tri_trong && j.bang_ron ? h('p', { class: 'ht-canh-bao', role: 'status' }, j.bang_ron) : null));
}
function datMatKhauXem(tab, daDat, taiMatKhau, taiManHinh) {
  const mk = matKhau({ autocomplete: 'new-password', maxlength: '8' });
  bieuMau(tab, { ten: daDat ? 'Đổi mật khẩu màn hình' : 'Đặt mật khẩu màn hình', nhan: daDat ? 'Đổi mật khẩu' : 'Đặt mật khẩu',
    than: [truong('Mật khẩu màn hình từ xa', mk, 'Dùng từ 1 đến 8 ký tự không dấu, không có khoảng trắng.'), chuPhu('Khi đặt mật khẩu, các phiên xem màn hình đăng nhập sẽ bị thu hồi.')],
    gui: async (p, con) => {
      if (!/^[!-~]{1,8}$/.test(mk.value)) throw loi('Chỉ dùng từ 1 đến 8 ký tự không dấu, không có khoảng trắng.');
      const dongY = await tab.xacNhan({ ten: 'Đặt mật khẩu màn hình?', chu: 'Các phiên xem màn hình đăng nhập hiện có sẽ bị ngắt.', nut: 'Đặt mật khẩu', nguyHiem: true });
      if (!dongY || !con()) return;
      const j = await goi(MAT_KHAU_XEM, 'PUT', { mat_khau: mk.value }); if (!con()) return;
      p.dong(); if (!tab.con()) return;
      toast(j?.da_nap_lai ? 'Đã đặt mật khẩu và nạp lại dịch vụ.' : 'Đã đặt mật khẩu. Dịch vụ chưa báo đã nạp lại.');
      await Promise.allSettled([taiMatKhau(), taiManHinh()]);
    } });
}
// Trạng thái hai lớp lấy từ phần đã xác nhận, không suy từ trường
// bat_2fa có thể vắng trong thông tin tài khoản. Máy chủ báo
// can_ma_2fa thì chuyển ngay sang ô nhập mã.
async function xemMatKhau(tab, epHaiLop = null) {
  let haiLop = epHaiLop;
  if (haiLop === null) {
    const toi = await K.napToi(); if (!tab.con()) return;
    if (!toi) { K.chuyenDangNhap(); return; }
    tab.toi = { ...tab.toi, ...toi };
    haiLop = typeof toi.bat_2fa === 'boolean' ? toi.bat_2fa
      : typeof tab.batHaiLop === 'boolean' ? tab.batHaiLop : false;
    if (typeof toi.bat_2fa === 'boolean') tab.batHaiLop = toi.bat_2fa;
  }
  const chung = haiLop ? oMa() : matKhau({ autocomplete: 'current-password' });
  bieuMau(tab, { ten: 'Xem mật khẩu màn hình', nhan: 'Hiện mật khẩu',
    than: [chuPhu('Hãy xác thực lại cho riêng lần xem này.'), truong(haiLop ? 'Mã xác thực hai lớp' : 'Mật khẩu quản trị viên', chung)],
    gui: async (p, con) => {
      const giaTri = haiLop ? chung.value.trim() : chung.value;
      if (!giaTri) throw loi(haiLop ? 'Hãy nhập mã xác thực.' : 'Hãy nhập mật khẩu quản trị viên.');
      const json = haiLop ? { ma_2fa: giaTri } : { mat_khau: giaTri };
      let j;
      try { j = await goi(`${MAT_KHAU_XEM}/hien`, 'POST', json); }
      catch (e) {
        if (!haiLop && e?.code === 'can_ma_2fa' && con()) {
          tab.batHaiLop = true; p.dong();
          if (tab.con()) { toast('Tài khoản đang bật hai lớp. Hãy nhập mã xác thực.'); await xemMatKhau(tab, true); }
          return;
        }
        throw e;
      } finally { if ('ma_2fa' in json) json.ma_2fa = ''; if ('mat_khau' in json) json.mat_khau = ''; }
      if (!con()) return;
      if (typeof j?.mat_khau !== 'string' || !j.mat_khau) throw loi('Không nhận được mật khẩu màn hình.');
      let giaTriHien = j.mat_khau; j.mat_khau = '';
      try { p.dong(); if (!tab.con()) return; hienBiMat(tab, { ten: 'Mật khẩu màn hình', giaTri: giaTriHien, phu: 'Đóng hộp để ẩn mật khẩu.' }); }
      finally { giaTriHien = ''; }
    } });
}
function phanManHinh(tab) {
  let taiMatKhau, taiManHinh;
  // Khoá ở cấp phần, sống qua các lần vẽ lại do Làm mới.
  const MA_LENH = 'ht-bat-tat-man-hinh';
  taiMatKhau = tab.phan('Mật khẩu màn hình từ xa', async () => {
    const j = await goi(`${MAT_KHAU_XEM}/trang-thai`);
    if (typeof j?.da_dat !== 'boolean') throw loi('Không đọc được trạng thái mật khẩu màn hình.');
    return j;
  }, (j) => cot(
    hangMuc({ ten: j.da_dat ? 'Đã đặt mật khẩu' : 'Chưa đặt mật khẩu', phai: nut(j.da_dat ? 'Đổi' : 'Đặt', () => datMatKhauXem(tab, j.da_dat, taiMatKhau, taiManHinh)) }),
    j.da_dat ? hang(nut('Hiện mật khẩu', () => xemMatKhau(tab))) : null));
  taiManHinh = tab.phan('Màn hình xem trình duyệt', async () => {
    const j = await goi(`${MAN_HINH}/trang-thai`);
    if (typeof j?.bat !== 'boolean' || typeof j?.dang_chay !== 'boolean') throw loi('Không đọc được trạng thái màn hình.');
    return j;
  }, (j) => {
    const chon = oTich({ nhan: 'Bật màn hình từ xa', phu: j.dang_chay ? 'Màn hình đang chạy.' : 'Màn hình không chạy.', gt: j.bat,
      doi: (bat) => voiKhoa(MA_LENH, async () => {
        // Không tự chặn theo mật khẩu màn hình: hợp đồng chỉ đòi
        // mật khẩu khi cấp vé xem, máy chủ quyết định ở tuyến này.
        if (!bat) {
          const dongY = await tab.xacNhan({ ten: 'Tắt màn hình từ xa?', chu: 'Người đang xem màn hình đăng nhập sẽ bị ngắt kết nối.', nut: 'Tắt màn hình', nguyHiem: true });
          if (!dongY) throw new DOMException('Đã huỷ.', 'AbortError');
        }
        if (!tab.con()) return;
        const kq = await goi(`${MAN_HINH}/bat-tat`, 'POST', { bat });
        if (!tab.con()) return;
        toast(kq?.bat !== bat || kq.dang_chay !== bat || !kq.da_ap_dung ? 'Đã gửi lựa chọn. Hãy kiểm tra trạng thái thực tế.' : bat ? 'Đã bật màn hình.' : 'Đã tắt màn hình.');
        await taiManHinh();
      }) });
    return cot(chon, hang(nut('Làm mới trạng thái', () => taiManHinh())));
  });
}
export function ve(cho, nguCanh) {
  const tab = taoTab(cho, nguCanh);
  voiTaiKhoan(tab, (toi) => {
    if (!tab.con()) return;
    phanTaiKhoan(tab);
    const khoa = phanKhoaToi(tab);
    if (toi.vai === 'admin') { phanKhoaDangNhap(tab); phanManHinh(tab); phanCongQuanTri(tab); taiQuyen(tab, () => khoa.lamMoi()); }
  });
  return tab.don;
}
