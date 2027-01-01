// Sao lưu cấu hình và khôi phục từ tệp đã xem trước.
import { h, toast, mo404, oXo } from '../bo-phan.js';
import { K, taoTab, nut, cot, hang, chuPhu, truong, matKhau, dongThongTin, ngayGio, danhSach, boSungTenDangNhap } from './chung2.js';
const TRAN_TEP = 3153987;
function loiNhan(chu, ma, code) { const e = new Error(chu); if (ma !== undefined) e.ma = ma; if (code !== undefined) e.code = code; return e; }
function laChuoi(giaTri) { return typeof giaTri === 'string' ? giaTri : ''; }
function danhSachChu(giaTri) { return Array.isArray(giaTri) ? giaTri.filter((m) => typeof m === 'string') : []; }
function noi(...phan) { return phan.filter((m) => typeof m === 'string' && m.trim()).join(' · '); }
function mocThoiGian(giaTri) { return typeof giaTri === 'string' && giaTri.trim() && Number.isFinite(Date.parse(giaTri)) ? ngayGio(giaTri) : ''; }
function tenTinhTrang(giaTri) { return { moi: 'Thêm mới', doi: 'Thay đổi', doi_bam: 'Thay giá trị khoá', doi_chu: 'Đổi chủ', giu_nguyen: 'Giữ nguyên' }[giaTri] || ''; }
function diaChiHienThi(giaTri) {
  if (typeof giaTri !== 'string' || !giaTri) return '';
  try { const d = new URL(giaTri); return ['http:', 'https:'].includes(d.protocol) ? d.origin + d.pathname : ''; } catch { return ''; }
}
function moTaNguon(nguon) {
  if (!nguon || typeof nguon !== 'object') return '';
  return noi(laChuoi(nguon.repo), nguon.nhanh ? `Nhánh ${laChuoi(nguon.nhanh)}` : '', nguon.thu_muc ? `Thư mục ${laChuoi(nguon.thu_muc)}` : '',
    Number.isInteger(nguon.chu_ky_giay) ? `Chu kỳ ${nguon.chu_ky_giay} giây` : '',
    typeof nguon.tu_dong === 'boolean' ? nguon.tu_dong ? 'Tự cập nhật' : 'Không tự cập nhật' : '',
    typeof nguon.yeu_cau_chu_ky === 'boolean' ? nguon.yeu_cau_chu_ky ? 'Yêu cầu chữ ký' : 'Không yêu cầu chữ ký' : '');
}
function loiPhanHoi(j, ma) {
  const code = j?.error?.code;
  const bang = {
    mat_khau_ngan: 'Mật khẩu tệp sao lưu cần ít nhất 12 ký tự.',
    mat_khau_khong_hop_le: 'Mật khẩu tệp sao lưu không hợp lệ.',
    sao_luu_qua_lon: 'Dữ liệu vượt giới hạn của gói sao lưu.',
    sao_luu_khong_hop_le: 'Không mở được gói sao lưu. Hãy kiểm tra tệp và mật khẩu.',
    duong_kho_khong_an_toan: 'Máy chủ không thể đọc hoặc ghi thư mục cấu hình an toàn.',
    chua_kiem_dung_tep: 'Tệp không khớp với bản đã xem trước. Hãy chọn và kiểm tra lại tệp.',
    khoi_phuc_xung_dot: 'Cấu hình hiện tại đã thay đổi. Hãy xem trước lại.',
    khoi_phuc_dang_chay: 'Máy chủ đang khôi phục. Hãy thử lại sau.',
    sao_luu_dang_ban: 'Máy chủ đang xử lý các gói khác. Hãy thử lại sau 5 giây.',
    khoi_phuc_loi_ghi: 'Không lưu được cấu hình trước khi khôi phục. Chưa ghi cấu hình mới.',
    khoi_phuc_da_hoan_tac: 'Khôi phục không thành công. Máy chủ đã hoàn tác các thay đổi.',
    csrf_token_invalid: 'Phiên làm việc cần được làm mới. Hãy tải lại trang.',
    step_up_required: 'Bạn cần xác nhận lại mật khẩu đăng nhập.',
  };
  let chu = bang[code] || '';
  if (code === 'khoi_phuc_hoan_tac_loi') chu = laChuoi(j?.error?.message) || 'Không hoàn tác được đầy đủ. Hãy kiểm tra bản cấu hình trước khi khôi phục.';
  if (!chu) { try { chu = K.thongDiep(j, ma); } catch { chu = ''; } }
  return loiNhan(chu || 'Máy chủ không hoàn thành yêu cầu. Hãy thử lại.', ma, code);
}
async function docLoi(phanHoi) { let j = null; try { j = await phanHoi.json(); } catch { j = null; } return loiPhanHoi(j, phanHoi.status); }
async function guiTep(duong, than, tinHieu) {
  const csrf = await K.layCsrf();
  if (tinHieu.aborted) throw new DOMException('Đã dừng.', 'AbortError');
  if (typeof csrf !== 'string' || !csrf) throw loiNhan('Không lấy được mã bảo vệ. Hãy tải lại trang.');
  const dungMau = than instanceof FormData, dau = new Headers();
  dau.set('X-CSRF-Token', csrf);
  if (!dungMau) dau.set('Content-Type', 'application/json');
  let phanHoi;
  try {
    phanHoi = await fetch(duong, { method: 'POST', credentials: 'same-origin', mode: 'same-origin', redirect: 'error', cache: 'no-store', headers: dau, body: dungMau ? than : JSON.stringify(than), signal: tinHieu });
  } catch (e) {
    if (tinHieu.aborted || e?.name === 'AbortError') throw e;
    throw loiNhan('Không kết nối được với máy chủ. Hãy thử lại.');
  }
  if (!phanHoi.ok) throw await docLoi(phanHoi);
  return phanHoi;
}
function tenTepTaiVe(phanHoi) {
  const khop = (phanHoi.headers.get('Content-Disposition') || '').match(/filename\s*=\s*"?((?:web2api-sao-luu-)\d{4}-\d{2}-\d{2}\.w2a)"?/i);
  return khop?.[1] || 'web2api-sao-luu.w2a';
}
// Gọi thẳng tuyến sao lưu và lấy tệp từ chính phản hồi thành công.
// Máy chủ đòi xác nhận lại (403 step_up_required) thì lần gọi đó chưa
// tạo tệp nào: nhờ Khung hỏi lại mật khẩu qua tuyến xác nhận lại, tuyến
// này không đổi dữ liệu gì, rồi mới gọi sao lưu lại một lần. Không dùng
// thao tác xoá hay sửa bất cứ thứ gì để kích hoạt việc hỏi mật khẩu.
async function nhanBanSao(duLieu, tinHieu, conLam) {
  for (let lan = 0; ; lan++) {
    let phanHoi;
    try {
      phanHoi = await guiTep('api/sao-luu', duLieu, tinHieu);
    } catch (e) {
      if (lan > 0 || e?.ma !== 403 || e?.code !== 'step_up_required') throw e;
      if (!conLam() || tinHieu.aborted) throw new DOMException('Đã dừng.', 'AbortError');
      await K.goi('api/toi/xac-nhan-lai', { method: 'POST', json: {} });
      if (!conLam() || tinHieu.aborted) throw new DOMException('Đã dừng.', 'AbortError');
      continue;
    }
    const loai = (phanHoi.headers.get('Content-Type') || '').split(';')[0].trim().toLowerCase();
    if (loai !== 'application/octet-stream') throw loiNhan('Máy chủ chưa trả về tệp sao lưu hợp lệ.');
    const tep = await phanHoi.blob();
    if (!tep.size || tep.size > TRAN_TEP) throw loiNhan('Kích thước tệp máy chủ trả về không hợp lệ.');
    return { tep, ten: tenTepTaiVe(phanHoi) };
  }
}
async function guiKhoiPhuc(tep, matKhauTep, cheDo, bam, tinHieu) {
  const than = new FormData();
  than.append('tep', tep); than.append('che_do', cheDo);
  if (matKhauTep) than.append('mat_khau', matKhauTep);
  if (cheDo === 'ap_dung') {
    if (!/^[a-f0-9]{64}$/.test(bam)) throw loiNhan('Hãy xem trước lại tệp trước khi khôi phục.');
    than.append('sha256', bam);
  }
  let phanHoi;
  try { phanHoi = await guiTep('api/khoi-phuc', than, tinHieu); } finally { than.delete('mat_khau'); }
  let j;
  try { j = await phanHoi.json(); } catch { throw loiNhan('Không đọc được kết quả máy chủ trả về.'); }
  if (j?.ok !== true) throw loiPhanHoi(j, phanHoi.status);
  if (cheDo === 'kiem') {
    if (j.che_do !== 'kiem' || typeof j.sha256 !== 'string' || !/^[a-f0-9]{64}$/.test(j.sha256)
      || typeof j.co_the_ap_dung !== 'boolean' || !Array.isArray(j.se_ap_dung) || !Array.isArray(j.se_bo)
      || !Array.isArray(j.tu_choi) || !Array.isArray(j.giu_lai) || !Array.isArray(j.modules_git)
      || !j.khac_biet || typeof j.khac_biet !== 'object' || Array.isArray(j.khac_biet))
      throw loiNhan('Kế hoạch khôi phục chưa đầy đủ. Không thể áp dụng.');
  } else if (!Array.isArray(j.da_ap_dung) || !Array.isArray(j.da_bo) || !Array.isArray(j.giu_lai)
    || !j.ban_truoc || typeof j.ban_truoc.thu_muc !== 'string')
    throw loiNhan('Chưa đọc được kết quả ghi. Hãy kiểm tra cấu hình trước khi thử lại.');
  return j;
}
function cacDongKeHoach(j) {
  const ds = [];
  const them = (nhom, ten, phu = '', muc = '') => { if (ten) ds.push({ id: ds.length, nhom, ten, phu, muc }); };
  for (const muc of j.tu_choi) them('Không thể áp dụng', noi(laChuoi(muc?.tep), laChuoi(muc?.id)), laChuoi(muc?.ly_do), 'loi');
  const khac = j.khac_biet, khoa = khac.khoa_khach;
  if (khoa?.kho_hien_tai_hong === true) them('Khoá khách', 'Không đọc được kho khoá hiện tại', 'Hãy kiểm tra kỹ trước khi thay kho.', 'canh-bao');
  for (const id of danhSachChu(khoa?.se_mat)) them('Khoá sẽ mất', id, 'Khoá hiện tại sẽ không còn trong danh sách.', 'canh-bao');
  for (const id of danhSachChu(khac.modules_se_go)) them('Module sẽ bị gỡ', id, '', 'canh-bao');
  for (const id of danhSachChu(khac.tu_xa_se_go)) them('Kết nối sẽ bị gỡ', id, '', 'canh-bao');
  if (Array.isArray(khoa?.khoa)) for (const k of khoa.khoa) {
    if (!k || typeof k.id !== 'string') continue;
    const canhBao = [];
    if (k.mo_rong_pham_vi === true) canhBao.push('Mở rộng quyền');
    if (k.bat_lai === true) canhBao.push('Bật lại khoá');
    if (k.bo_chu === true) canhBao.push('Bỏ hoặc đổi chủ');
    if (k.trung_khoa_khac === true) canhBao.push('Trùng với khoá khác');
    if (k.canh_bao) canhBao.push(laChuoi(k.canh_bao));
    const quyen = danhSachChu(k.pham_vi), han = mocThoiGian(k.het_han), hanCu = mocThoiGian(k.cu_het_han);
    const chuCu = Object.hasOwn(k, 'chu_id_hien_tai') && k.chu_id_hien_tai !== k.chu_id ? `Chủ hiện tại: ${laChuoi(k.chu_id_hien_tai) || 'Không có'}` : '';
    them('Khoá khách', noi(laChuoi(k.nhan), k.id), noi(tenTinhTrang(k.trang_thai),
      k.bat === true ? 'Bật' : k.bat === false ? 'Tắt' : '',
      quyen.length ? `Quyền: ${quyen.join(', ')}` : 'Không có quyền', chuCu,
      `Chủ sau khi ghi: ${laChuoi(k.chu_id) || 'Không có'}`, han ? `Hết hạn ${han}` : 'Không đặt hạn',
      k.co_khoa_cu === true ? hanCu ? `Khoá cũ đến ${hanCu}` : 'Có khoá cũ' : '', ...canhBao), canhBao.length ? 'canh-bao' : '');
  }
  for (const muc of j.giu_lai) them('Giữ giá trị hiện tại', noi(laChuoi(muc?.tep), laChuoi(muc?.truong)), laChuoi(muc?.ly_do));
  for (const tep of danhSachChu(j.se_ap_dung)) them('Tệp sẽ ghi', tep);
  for (const tep of danhSachChu(j.se_bo)) them('Tệp sẽ bỏ qua', tep);
  if (khac.nguon_git && typeof khac.nguon_git === 'object') {
    const nguon = khac.nguon_git;
    if (nguon.hien_tai) them('Nguồn Git', 'Hiện tại', moTaNguon(nguon.hien_tai));
    if (nguon.ban_sao_luu) them('Nguồn Git', 'Trong bản sao', moTaNguon(nguon.ban_sao_luu));
    them('Nguồn Git', nguon.se_ghi ? 'Sau khi khôi phục' : 'Không ghi cấu hình nguồn', nguon.se_ghi ? moTaNguon(nguon.se_ghi) : '');
  }
  if (Array.isArray(khac.tu_xa)) for (const muc of khac.tu_xa) {
    if (!muc || typeof muc.id !== 'string') continue;
    const cu = diaChiHienThi(muc.base_url_hien_tai), moi = diaChiHienThi(muc.base_url);
    them('Kết nối từ xa', noi(laChuoi(muc.ten), muc.id), noi(tenTinhTrang(muc.trang_thai),
      muc.tien_to ? `Tiền tố: ${laChuoi(muc.tien_to)}` : '', cu && cu !== moi ? `Hiện tại: ${cu}` : '', moi ? `Sau khi ghi: ${moi}` : ''));
  }
  if (Array.isArray(khac.modules)) for (const muc of khac.modules) {
    if (!muc || typeof muc.id !== 'string') continue;
    const truongDoi = danhSachChu(muc.truong_doi);
    them('Module', muc.id, noi(tenTinhTrang(muc.trang_thai), truongDoi.length ? `Thay đổi: ${truongDoi.join(', ')}` : ''));
  }
  for (const ten of danhSachChu(khac.combo)) them('Nhóm AI', ten);
  for (const tep of danhSachChu(khac.bi_mat)) them('Tệp bí mật', tep);
  for (const muc of j.modules_git) {
    if (!muc || typeof muc.id !== 'string') continue;
    const phienBan = typeof muc.sha_commit === 'string' && /^[a-f0-9]{40}$/.test(muc.sha_commit) ? `Mã phiên bản: ${muc.sha_commit}` : '';
    them('Thông tin module Git', muc.id, noi(phienBan, 'Gói không chứa mã nguồn module.'));
  }
  return ds;
}
function cacDongKetQua(j) {
  const ds = [];
  const them = (nhom, ten, phu = '') => { if (ten) ds.push({ id: ds.length, nhom, ten, phu, muc: '' }); };
  for (const tep of danhSachChu(j.da_ap_dung)) them('Đã ghi', tep);
  for (const tep of danhSachChu(j.da_bo)) them('Đã bỏ qua', tep);
  for (const muc of j.giu_lai) them('Đã giữ giá trị cũ', noi(laChuoi(muc?.tep), laChuoi(muc?.truong)), laChuoi(muc?.ly_do));
  return ds;
}
function bangDoiChieu(ds, maO) {
  const bang = danhSach({ ma: maO, ten: 'trong danh sách', khoa: (m) => m.id, tim: (m) => noi(m.nhom, m.ten, m.phu), rong: 'Không có mục nào.',
    ve: (muc) => {
      const lop = ['ht-cot'];
      if (muc.muc === 'loi') lop.push('ht-muc-loi');
      if (muc.muc === 'canh-bao') lop.push('ht-muc-canh-bao');
      return h('div', { class: lop.join(' ') }, hang(h('strong', {}, muc.ten), h('span', { class: 'ht-chu-phu' }, muc.nhom)), muc.phu ? chuPhu(muc.phu) : null);
    } });
  return bang.dat(ds);
}
function veKeHoach(j) {
  const duocGhi = j.co_the_ap_dung === true && j.tu_choi.length === 0;
  const than = h('div', { class: 'ht-cot ht-ket-qua' });
  const tongHop = hang(h('h3', {}, 'Xem trước'), h('span', { class: 'ht-dem' }, `${j.se_ap_dung.length} tệp sẽ ghi`));
  if (j.se_bo.length) tongHop.append(h('span', { class: 'ht-chu-phu' }, `${j.se_bo.length} tệp bỏ qua`));
  than.append(tongHop);
  than.append(!duocGhi
    ? h('div', { class: 'ht-muc-loi', role: 'alert' }, j.tu_choi.length ? `Có ${j.tu_choi.length} mục ngăn khôi phục. Hãy xem lý do bên dưới.` : 'Máy chủ không cho phép áp dụng bản sao này.')
    : h('div', { class: 'ht-muc-canh-bao' }, 'Khôi phục có thể thay cả danh sách trong từng tệp. Hãy kiểm tra các mục sẽ mất hoặc được cấp thêm quyền.'));
  if (typeof j.bi_mat === 'string' && j.bi_mat) than.append(dongThongTin('Bí mật', j.bi_mat));
  const khoa = j.khac_biet.khoa_khach;
  if (Number.isInteger(khoa?.so_khoa) && khoa.so_khoa >= 0) than.append(dongThongTin('Khoá khách trong bản sao', khoa.so_khoa));
  const ds = cacDongKeHoach(j);
  than.append(ds.length ? bangDoiChieu(ds, 'ht-sao-luu-ke-hoach') : chuPhu('Máy chủ không liệt kê thay đổi nào.'));
  return than;
}
function veKetQua(j) {
  const than = h('div', { class: 'ht-cot ht-ket-qua' });
  than.append(h('h3', {}, 'Đã khôi phục'), hang(h('span', {}, `${j.da_ap_dung.length} tệp đã ghi`), h('span', { class: 'ht-chu-phu' }, `${j.da_bo.length} tệp bỏ qua`)));
  if (typeof j.bi_mat === 'string' && j.bi_mat) than.append(dongThongTin('Bí mật', j.bi_mat));
  const truoc = j.ban_truoc;
  if (truoc.thu_muc) than.append(dongThongTin('Bản trước khi ghi', truoc.thu_muc));
  if (Number.isInteger(truoc.so_ban_giu) && Number.isInteger(truoc.toi_da))
    than.append(chuPhu(`Máy chủ đang giữ ${truoc.so_ban_giu} bản trước. Mức giữ là ${truoc.toi_da} bản.`));
  const ds = cacDongKetQua(j);
  if (ds.length) than.append(bangDoiChieu(ds, 'ht-sao-luu-ket-qua'));
  return than;
}
export function ve(cho, nguCanh) {
  const tab = taoTab(cho, nguCanh), conMo = tab.con;
  let lanChonTep = 0, keHoach = null, dangHoi = false, dangGhi = false, viecTao = null, viecKhoiPhuc = null;
  const lienKetTai = new Map(), cacPhan = h('div', { class: 'ht-luoi' });
  const phanTao = h('section', { class: 'the ht-phan' }), phanKhoiPhuc = h('section', { class: 'the ht-phan' });
  const choTao = h('div', { class: 'ht-trang-thai', role: 'status' }), choKhoiPhuc = h('div', { class: 'ht-trang-thai', role: 'status' });
  const loiTao = h('div', { class: 'ht-loi-gui', role: 'alert' }), loiKhoiPhuc = h('div', { class: 'ht-loi-gui', role: 'alert' });
  const ketQuaTao = h('div', { class: 'ht-cot', role: 'status' }), ketQuaKhoiPhuc = h('div', { class: 'ht-cot' });
  const mauTao = h('form', { class: 'ht-cot ht-bieu-mau', autocomplete: 'off', novalidate: true, 'aria-label': 'Tạo bản sao' });
  const mauKhoiPhuc = h('form', { class: 'ht-cot ht-bieu-mau', autocomplete: 'off', novalidate: true, 'aria-label': 'Xem trước bản sao' });
  const matKhauMoi = matKhau({ name: 'mat_khau_tep_moi', autocomplete: 'new-password' });
  const lapMatKhau = matKhau({ name: 'lap_mat_khau_tep', autocomplete: 'new-password' });
  const matKhauCu = matKhau({ name: 'mat_khau_tep', autocomplete: 'off' });
  const nhomMatKhau = cot(truong('Mật khẩu tệp sao lưu', matKhauMoi, 'Ít nhất 12 ký tự. Hãy cất mật khẩu để dùng khi khôi phục.'), truong('Nhập lại mật khẩu tệp', lapMatKhau));
  const giaiThich = h('div', { class: 'ht-chu-phu' });
  const loaiGoi = oXo({ nhan: 'Phần cần sao lưu', gt: 'bi-mat', doi: () => capNhatLoaiGoi(),
    muc: [{ gt: 'cau-hinh', chu: 'Chỉ cấu hình' }, { gt: 'bi-mat', chu: 'Cấu hình và bí mật' }, { gt: 'kem-phien', chu: 'Thêm cả phiên tài khoản' }] });
  const oLoaiGoi = loaiGoi.matches?.('select') ? loaiGoi : loaiGoi.querySelector('select');
  const oTep = h('input', { type: 'file', name: 'tep', accept: '.w2a,application/octet-stream', 'aria-label': 'Chọn một tệp sao lưu W2A' });
  const thongTinTep = h('div', { class: 'ht-chu-phu' });
  const nutTao = h('button', { type: 'submit', class: 'nut nut-chinh' }, 'Tạo và tải về');
  const nutKiem = h('button', { type: 'submit', class: 'nut nut-chinh' }, 'Xem trước');
  const nutApDung = nut('Khôi phục', apDung, 'nut-nguy-dam');
  const nutBo = nut('Bỏ xem trước', () => { if (!conMo() || dangHoi || dangGhi) return; boKeHoach(); loiKhoiPhuc.replaceChildren(); nutKiem.focus({ preventScroll: true }); });
  const thanhApDung = hang(nutBo, nutApDung); thanhApDung.hidden = true; nutApDung.hidden = true;
  mauTao.append(loaiGoi, giaiThich, nhomMatKhau, chuPhu('Gói lưu cấu hình và thông tin nguồn module. Không chứa mã nguồn module.'), nutTao);
  mauKhoiPhuc.append(truong('Tệp sao lưu', oTep, 'Chọn một tệp .w2a phiên bản 1.'), thongTinTep, truong('Mật khẩu của tệp', matKhauCu, 'Để trống nếu tệp không được mã hoá.'), nutKiem);
  boSungTenDangNhap(mauTao, tab.toi); boSungTenDangNhap(mauKhoiPhuc, tab.toi);
  phanTao.append(h('h2', {}, 'Tạo bản sao'), mauTao, choTao, loiTao, ketQuaTao);
  phanKhoiPhuc.append(h('h2', {}, 'Khôi phục'), mauKhoiPhuc, choKhoiPhuc, loiKhoiPhuc, thanhApDung, ketQuaKhoiPhuc);
  cacPhan.append(phanTao, phanKhoiPhuc);
  function capNhatLoaiGoi() {
    if (!conMo()) return;
    const loai = oLoaiGoi?.value || 'bi-mat', coMatKhau = loai !== 'cau-hinh';
    nhomMatKhau.hidden = !coMatKhau; matKhauMoi.disabled = !coMatKhau; lapMatKhau.disabled = !coMatKhau;
    if (!coMatKhau) {
      matKhauMoi.value = ''; lapMatKhau.value = ''; giaiThich.className = 'ht-canh-bao';
      giaiThich.textContent = 'Tệp không mã hoá. Máy chủ bỏ phần bí mật và phiên. Hãy cất tệp ở nơi an toàn.';
    } else {
      giaiThich.className = 'ht-chu-phu';
      giaiThich.textContent = loai === 'kem-phien' ? 'Tệp được mã hoá bằng mật khẩu. Máy chủ thu thập thêm các phiên có thể sao lưu.' : 'Tệp được mã hoá bằng mật khẩu. Không kèm phiên tài khoản.';
    }
    loiTao.replaceChildren();
  }
  function anPhan(phan) {
    phan.hidden = true;
    if (phan === phanTao) { matKhauMoi.value = ''; lapMatKhau.value = ''; }
    else { matKhauCu.value = ''; oTep.value = ''; boKeHoach(); }
    if (phanTao.hidden && phanKhoiPhuc.hidden) tab.anPhan(cacPhan);
  }
  function batDau(vung, chu, khiDung, laGhi = false) {
    const dieuKhien = new AbortController(), batDauLuc = performance.now();
    const thoiGian = h('span', { class: 'ht-chu-phu' }, 'Đã 0 giây');
    const tienDo = h('progress', { class: 'ht-tien-do', 'aria-label': chu });
    const viec = { dieuKhien, daXong: false, dangHoiDung: false, hen: null, vung };
    const dung = nut(laGhi ? 'Dừng chờ' : 'Dừng', async () => {
      if (!conMo() || viec.daXong || viec.dangHoiDung) return;
      viec.dangHoiDung = true;
      try {
        const dongY = await tab.xacNhan({ ten: laGhi ? 'Dừng chờ kết quả?' : 'Dừng việc này?', chu: laGhi ? 'Máy chủ có thể vẫn đang ghi cấu hình. Dừng chờ không hoàn tác các thay đổi.' : 'Trình duyệt sẽ ngừng chờ kết quả của yêu cầu này.', nut: laGhi ? 'Dừng chờ' : 'Dừng', nguyHiem: true });
        if (!dongY || !conMo() || viec.daXong) return;
        viec.dieuKhien.abort(); ketThuc(viec); khiDung();
      } catch (e) { if (conMo() && !viec.daXong) toast(e?.message || 'Không dừng được thao tác.'); }
      finally { viec.dangHoiDung = false; }
    });
    const trangThai = h('div', { class: 'ht-dang-cho' }, h('div', { class: 'ht-dang-cho-chu' }, chu), tienDo, hang(thoiGian, dung));
    if (laGhi) trangThai.append(chuPhu('Dừng chờ không dừng việc ghi trên máy chủ.'));
    vung.setAttribute('aria-busy', 'true'); vung.replaceChildren(trangThai);
    viec.hen = window.setInterval(() => {
      if (!conMo() || viec.daXong) return;
      thoiGian.textContent = `Đã ${Math.floor((performance.now() - batDauLuc) / 1000)} giây`;
    }, 1000);
    return viec;
  }
  function ketThuc(viec) {
    if (!viec || viec.daXong) return; viec.daXong = true;
    if (viec.hen !== null) { window.clearInterval(viec.hen); viec.hen = null; }
    viec.vung.removeAttribute('aria-busy'); viec.vung.replaceChildren();
  }
  function huyViec(viec) { if (!viec || viec.daXong) return; viec.dieuKhien.abort(); ketThuc(viec); }
  function viecConMo(viec) { return conMo() && !viec.daXong && !viec.dieuKhien.signal.aborted; }
  function thuHoiLienKet(url) {
    const hen = lienKetTai.get(url);
    if (hen !== undefined) { window.clearTimeout(hen); lienKetTai.delete(url); }
    URL.revokeObjectURL(url);
  }
  function taiVe(tep, ten) {
    const url = URL.createObjectURL(tep); let lienKet;
    try {
      lienKet = h('a', { href: url, download: ten, hidden: true });
      tab.goc.append(lienKet); lienKet.click();
      lienKetTai.set(url, window.setTimeout(() => thuHoiLienKet(url), 60000));
    } catch { thuHoiLienKet(url); throw loiNhan('Không bắt đầu được việc tải tệp. Hãy thử lại.'); }
    finally { lienKet?.remove(); }
  }
  async function taoBanSao() {
    if (!conMo() || viecTao) return;
    loiTao.replaceChildren(); ketQuaTao.replaceChildren();
    const loai = oLoaiGoi?.value || 'bi-mat', canMatKhau = loai !== 'cau-hinh';
    let mk = canMatKhau ? matKhauMoi.value.trim() : '';
    if (canMatKhau && Array.from(mk).length < 12) { loiTao.textContent = 'Hãy đặt mật khẩu tệp có ít nhất 12 ký tự.'; matKhauMoi.focus(); return; }
    if (canMatKhau && mk !== lapMatKhau.value.trim()) { loiTao.textContent = 'Hai mật khẩu tệp chưa giống nhau.'; lapMatKhau.focus(); return; }
    const duLieu = { mat_khau: canMatKhau ? mk : null, kem_phien: loai === 'kem-phien' };
    nutTao.disabled = true; nutTao.setAttribute('aria-busy', 'true');
    const viec = batDau(choTao, 'Đang tạo bản sao…', () => {
      if (viecTao !== viec) return; viecTao = null;
      nutTao.disabled = false; nutTao.removeAttribute('aria-busy'); choTao.textContent = 'Đã dừng chờ bản sao.';
    });
    viecTao = viec;
    try {
      const ketQua = await nhanBanSao(duLieu, viec.dieuKhien.signal, () => viecTao === viec && viecConMo(viec));
      if (viecTao !== viec || !viecConMo(viec)) return;
      taiVe(ketQua.tep, ketQua.ten);
      ketQuaTao.replaceChildren(dongThongTin('Đã tạo', ketQua.ten), chuPhu(`Dung lượng ${K.dl(ketQua.tep.size)}. Trình duyệt đã nhận yêu cầu tải tệp.`));
      if (matKhauMoi.value.trim() === mk) matKhauMoi.value = '';
      if (lapMatKhau.value.trim() === mk) lapMatKhau.value = '';
      toast('Đã tạo bản sao.');
    } catch (e) {
      if (viecTao !== viec || !viecConMo(viec)) return;
      if (mo404(e)) { anPhan(phanTao); return; }
      loiTao.textContent = e?.code === 'sao_luu_khong_hop_le' ? 'Máy chủ không đóng gói được bản sao. Hãy thử lại.' : e?.message || 'Không tạo được bản sao. Hãy thử lại.';
    } finally {
      duLieu.mat_khau = null; mk = '';
      if (viecTao === viec) { ketThuc(viec); viecTao = null; if (conMo()) { nutTao.disabled = false; nutTao.removeAttribute('aria-busy'); } }
    }
  }
  function boKeHoach() { keHoach = null; thanhApDung.hidden = true; nutApDung.hidden = true; nutKiem.textContent = 'Xem trước'; ketQuaKhoiPhuc.replaceChildren(); }
  function khiDoiTep() {
    if (!conMo() || dangGhi) return;
    lanChonTep++;
    if (viecKhoiPhuc) { huyViec(viecKhoiPhuc); viecKhoiPhuc = null; }
    nutKiem.disabled = false; nutKiem.removeAttribute('aria-busy');
    boKeHoach(); loiKhoiPhuc.replaceChildren(); choKhoiPhuc.replaceChildren();
    const tep = oTep.files?.[0];
    thongTinTep.textContent = tep ? K.dl(tep.size) : '';
    if (!tep) return;
    if (!tep.size) loiKhoiPhuc.textContent = 'Tệp đang trống. Hãy chọn một tệp khác.';
    else if (tep.size > TRAN_TEP) loiKhoiPhuc.textContent = `Tệp vượt giới hạn ${K.dl(TRAN_TEP)}.`;
  }
  function khiChonTep() { if (dangGhi) return; matKhauCu.value = ''; khiDoiTep(); }
  function layTep() {
    const ds = oTep.files;
    if (!ds || ds.length !== 1) throw loiNhan('Hãy chọn đúng một tệp sao lưu.');
    if (!ds[0].size) throw loiNhan('Tệp đang trống. Hãy chọn một tệp khác.');
    if (ds[0].size > TRAN_TEP) throw loiNhan(`Tệp vượt giới hạn ${K.dl(TRAN_TEP)}.`);
    return ds[0];
  }
  async function xemTruoc() {
    if (!conMo() || viecKhoiPhuc || dangHoi || dangGhi) return;
    loiKhoiPhuc.replaceChildren(); boKeHoach();
    let tep;
    try { tep = layTep(); } catch (e) { loiKhoiPhuc.textContent = e.message; oTep.focus(); return; }
    const lan = lanChonTep; let mk = matKhauCu.value.trim();
    nutKiem.disabled = true; nutKiem.setAttribute('aria-busy', 'true');
    const viec = batDau(choKhoiPhuc, 'Đang kiểm tra tệp…', () => {
      if (viecKhoiPhuc !== viec) return; viecKhoiPhuc = null;
      nutKiem.disabled = false; nutKiem.removeAttribute('aria-busy'); choKhoiPhuc.textContent = 'Đã dừng kiểm tra tệp.';
    });
    viecKhoiPhuc = viec;
    try {
      const j = await guiKhoiPhuc(tep, mk, 'kiem', '', viec.dieuKhien.signal);
      if (viecKhoiPhuc !== viec || !viecConMo(viec) || lan !== lanChonTep || oTep.files?.[0] !== tep) return;
      const noiDung = veKeHoach(j);
      keHoach = { tep, lan, bam: j.sha256, duocGhi: j.co_the_ap_dung === true && j.tu_choi.length === 0, soTep: j.se_ap_dung.length,
        soKhoaMat: danhSachChu(j.khac_biet?.khoa_khach?.se_mat).length,
        soModuleMat: danhSachChu(j.khac_biet?.modules_se_go).length,
        soKetNoiMat: danhSachChu(j.khac_biet?.tu_xa_se_go).length };
      ketQuaKhoiPhuc.replaceChildren(noiDung);
      thanhApDung.hidden = false; nutApDung.hidden = !keHoach.duocGhi; nutApDung.disabled = false;
      nutKiem.textContent = 'Xem trước lại';
      toast(keHoach.duocGhi ? 'Đã kiểm tra tệp. Chưa ghi cấu hình.' : 'Có mục ngăn khôi phục.');
    } catch (e) {
      if (viecKhoiPhuc !== viec || !viecConMo(viec)) return;
      boKeHoach();
      if (mo404(e)) { anPhan(phanKhoiPhuc); return; }
      loiKhoiPhuc.textContent = e?.message || 'Không kiểm tra được tệp. Hãy thử lại.';
    } finally {
      mk = '';
      if (viecKhoiPhuc === viec) { ketThuc(viec); viecKhoiPhuc = null; if (conMo()) { nutKiem.disabled = false; nutKiem.removeAttribute('aria-busy'); } }
    }
  }
  function dungKeHoach(ke) { return conMo() && keHoach === ke && ke?.duocGhi === true && ke.lan === lanChonTep && ke.tep === oTep.files?.[0] && /^[a-f0-9]{64}$/.test(ke.bam); }
  function khoaKhiGhi(khoa) { dangGhi = khoa; oTep.disabled = khoa; matKhauCu.disabled = khoa; nutKiem.disabled = khoa; nutBo.disabled = khoa; nutApDung.disabled = khoa; }
  async function apDung() {
    if (!conMo() || dangHoi || dangGhi || viecKhoiPhuc) return;
    const ke = keHoach;
    if (!dungKeHoach(ke)) { boKeHoach(); loiKhoiPhuc.textContent = 'Hãy xem trước lại tệp trước khi khôi phục.'; return; }
    dangHoi = true; loiKhoiPhuc.replaceChildren();
    try {
      const seMat = [];
      if (ke.soKhoaMat) seMat.push(`${ke.soKhoaMat} khoá khách`);
      if (ke.soModuleMat) seMat.push(`${ke.soModuleMat} module`);
      if (ke.soKetNoiMat) seMat.push(`${ke.soKetNoiMat} kết nối từ xa`);
      const canhBao = seMat.length ? ` Danh sách sẽ mất ${seMat.join(', ')}.` : '';
      if (!await tab.xacNhan({ ten: 'Khôi phục cấu hình?', chu: `Tệp ${ke.tep.name} dự kiến ghi ${ke.soTep} tệp cấu hình. Các danh sách hiện tại có thể bị thay thế.${canhBao}`, nut: 'Tiếp tục', nguyHiem: true }) || !dungKeHoach(ke)) return;
      if (!await tab.xacNhan({ ten: 'Xác nhận ghi lần cuối', chu: `Ghi cấu hình từ ${ke.tep.name} ngay bây giờ? Máy chủ sẽ kiểm tra lại tệp và lập lại kế hoạch. Không có nút hoàn tác sau khi ghi thành công.`, nut: 'Khôi phục ngay', nguyHiem: true }) || !dungKeHoach(ke)) return;
      await ghiKeHoach(ke);
    } catch (e) { if (conMo()) loiKhoiPhuc.textContent = e?.message || 'Không xác nhận được việc khôi phục.'; }
    finally { dangHoi = false; }
  }
  async function ghiKeHoach(ke) {
    if (!dungKeHoach(ke) || viecKhoiPhuc) return;
    let mk = matKhauCu.value.trim(); khoaKhiGhi(true);
    const viec = batDau(choKhoiPhuc, 'Đang khôi phục cấu hình…', () => {
      if (viecKhoiPhuc !== viec) return; viecKhoiPhuc = null;
      khoaKhiGhi(false); boKeHoach(); matKhauCu.value = '';
      loiKhoiPhuc.textContent = 'Đã dừng chờ. Chưa biết máy chủ ghi xong hay chưa. Hãy kiểm tra cấu hình trước khi thử lại.';
    }, true);
    viecKhoiPhuc = viec;
    try {
      const j = await guiKhoiPhuc(ke.tep, mk, 'ap_dung', ke.bam, viec.dieuKhien.signal);
      if (viecKhoiPhuc !== viec || !viecConMo(viec)) return;
      boKeHoach(); lanChonTep++; matKhauCu.value = ''; oTep.value = ''; thongTinTep.replaceChildren();
      ketQuaKhoiPhuc.replaceChildren(veKetQua(j)); toast('Đã khôi phục cấu hình.');
    } catch (e) {
      if (viecKhoiPhuc !== viec || !viecConMo(viec)) return;
      boKeHoach();
      if (mo404(e)) { anPhan(phanKhoiPhuc); return; }
      loiKhoiPhuc.textContent = e?.code === 'khoi_phuc_hoan_tac_loi' ? e.message
        : !e?.ma ? 'Chưa nhận được kết quả ghi. Hãy kiểm tra cấu hình trước khi thử lại.'
        : e?.message || 'Không khôi phục được. Hãy xem trước lại.';
    } finally {
      mk = '';
      if (viecKhoiPhuc === viec) { ketThuc(viec); viecKhoiPhuc = null; if (conMo()) khoaKhiGhi(false); }
    }
  }
  function khiDoiMatKhauMoi() { if (conMo()) loiTao.replaceChildren(); }
  function guiMauTao(e) {
    e.preventDefault(); if (!conMo() || nutTao.disabled || viecTao) return;
    void taoBanSao().catch(() => { if (!conMo()) return; loiTao.textContent = 'Không tạo được bản sao. Hãy thử lại.'; nutTao.disabled = false; nutTao.removeAttribute('aria-busy'); });
  }
  function guiMauKhoiPhuc(e) {
    e.preventDefault(); if (!conMo() || nutKiem.disabled || viecKhoiPhuc || dangHoi || dangGhi) return;
    void xemTruoc().catch(() => { if (!conMo()) return; loiKhoiPhuc.textContent = 'Không kiểm tra được tệp. Hãy thử lại.'; nutKiem.disabled = false; nutKiem.removeAttribute('aria-busy'); });
  }
  mauTao.addEventListener('submit', guiMauTao);
  mauKhoiPhuc.addEventListener('submit', guiMauKhoiPhuc);
  oTep.addEventListener('change', khiChonTep);
  matKhauCu.addEventListener('input', khiDoiTep);
  matKhauMoi.addEventListener('input', khiDoiMatKhauMoi);
  lapMatKhau.addEventListener('input', khiDoiMatKhauMoi);
  capNhatLoaiGoi();
  tab.themPhan(cacPhan);
  tab.khiDon(() => {
    lanChonTep++; keHoach = null;
    huyViec(viecTao); huyViec(viecKhoiPhuc); viecTao = null; viecKhoiPhuc = null;
    for (const url of [...lienKetTai.keys()]) thuHoiLienKet(url);
    mauTao.removeEventListener('submit', guiMauTao);
    mauKhoiPhuc.removeEventListener('submit', guiMauKhoiPhuc);
    oTep.removeEventListener('change', khiChonTep);
    matKhauCu.removeEventListener('input', khiDoiTep);
    matKhauMoi.removeEventListener('input', khiDoiMatKhauMoi);
    lapMatKhau.removeEventListener('input', khiDoiMatKhauMoi);
    matKhauMoi.value = ''; lapMatKhau.value = ''; matKhauCu.value = ''; oTep.value = '';
    ketQuaTao.replaceChildren(); ketQuaKhoiPhuc.replaceChildren();
  });
  return tab.don;
}
