// Đọc và thu gọn dữ liệu cho trang Tổng quan.
const K = window.Khung;
const dinhDangSo = new Intl.NumberFormat('vi-VN', { maximumFractionDigits: 2 });
const dinhDangLuc = new Intl.DateTimeFormat('vi-VN', {
  day: '2-digit', month: '2-digit', hour: '2-digit', minute: '2-digit', hourCycle: 'h23',
});
export function chu(v) { return typeof v === 'string' ? v.trim() : ''; }
export function tuTim(v) {
  return K.boDau(chu(v).toLocaleLowerCase('vi-VN')).replace(/đ/g, 'd')
    .replace(/[_-]+/g, ' ').replace(/\s+/g, ' ').trim();
}
export function datChu(el, v) {
  const noiDung = String(v ?? '');
  if (el.textContent !== noiDung) el.textContent = noiDung;
}
function noi(...ds) { return ds.filter(Boolean).join(' · '); }
function luc(v) {
  if (!chu(v)) return '';
  const ms = Date.parse(v);
  return Number.isFinite(ms) ? dinhDangLuc.format(ms) : '';
}
function mang(v) {
  if (!Array.isArray(v)) throw new Error('Dữ liệu trả về không đúng dạng.');
  return v;
}
function banGhi(v) { return v !== null && typeof v === 'object' && !Array.isArray(v); }
function laSoDem(v) { return Number.isSafeInteger(v) && v >= 0; }
function phanTram(v) { return `${dinhDangSo.format(v)}%`; }
const soThat = (v) => (v === null || v === undefined || typeof v === 'boolean'
  || (typeof v === 'string' && !v.trim()) ? NaN : Number(String(v).replace(',', '.')));
const TROI_HA = {
  'clear-night': 'Đêm quang', cloudy: 'Nhiều mây', exceptional: 'Bất thường',
  fog: 'Sương mù', hail: 'Mưa đá', lightning: 'Dông',
  'lightning-rainy': 'Mưa dông', partlycloudy: 'Ít mây', pouring: 'Mưa to',
  rainy: 'Mưa', snowy: 'Tuyết', 'snowy-rainy': 'Mưa tuyết', sunny: 'Nắng',
  windy: 'Gió', 'windy-variant': 'Gió, nhiều mây',
};
// Mã Home Assistant thì dịch; mã lạ dạng mã (chữ thường, gạch ngang)
// thì trả null để không hiện ô «Trời»; chữ mô tả thường giữ nguyên.
function dichTroi(v) {
  const s = chu(v);
  if (!s) return '';
  if (Object.hasOwn(TROI_HA, s)) return TROI_HA[s];
  if (/^[a-z]+(?:-[a-z]+)*$/.test(s)) return null;
  return s;
}

export function nguoiHienTai(nguCanh = {}) {
  const toi = nguCanh.toi ?? nguCanh.nguoiDung ?? {};
  const ten = chu(toi.ten_hien_thi) || chu(toi.ten) || chu(nguCanh.tenNguoiDung);
  let quanTri = false;
  if (typeof nguCanh.quanTri === 'boolean') quanTri = nguCanh.quanTri;
  else if (typeof nguCanh.laQuanTri === 'boolean') quanTri = nguCanh.laQuanTri;
  else if (typeof toi.quan_tri === 'boolean') quanTri = toi.quan_tri;
  else if (typeof toi.la_quan_tri === 'boolean') quanTri = toi.la_quan_tri;
  else quanTri = toi.vai === 'admin';
  const phamVi = Array.isArray(toi.pham_vi) ? toi.pham_vi : null;
  const docThietBi = quanTri || !phamVi || phamVi.some((p) =>
    p === 'thiet_bi:doc' || p === 'thiet_bi:ghi'
    || p.startsWith?.('thiet_bi:doc:') || p.startsWith?.('thiet_bi:ghi:'));
  return { ten, quanTri, docThietBi };
}
function ketQua() { return { viec: [], vanDe: [], chiSo: [], thieu: false }; }
function tenThietBi(tb) { return chu(tb?.ten) || chu(tb?.id); }
function tenHanhDong(v) {
  const ten = chu(v); if (!ten) return '';
  const nhan = {
    bat: 'Bật', tat: 'Tắt', mo: 'Mở', dong: 'Đóng', khoa: 'Khoá',
    mo_khoa: 'Mở khoá', phat: 'Phát', dung: 'Dừng', tam_dung: 'Tạm dừng',
    khoi_dong_lai: 'Khởi động lại',
  };
  return Object.hasOwn(nhan, ten) ? nhan[ten] : ten.replace(/_/g, ' ');
}
function docPheDuyet(j) {
  const kq = ketQua();
  for (const [i, muc] of mang(j?.hang_cho).entries()) {
    if (!banGhi(muc)) { kq.thieu = true; continue; }
    const han = Date.parse(chu(muc.het_han));
    if (Number.isFinite(han) && han <= Date.now()) continue;
    const id = chu(muc.id), thucThe = chu(muc.thuc_the);
    const hanhDong = tenHanhDong(muc.hanh_dong);
    if (!id || !thucThe || !hanhDong) kq.thieu = true;
    kq.viec.push({
      khoa: `duyet:${id || i}`,
      ten: hanhDong ? `Chờ duyệt: ${hanhDong}` : 'Có yêu cầu chờ duyệt',
      phu: thucThe || 'Phê duyệt', thucThe,
      hetHan: Number.isFinite(han) ? han : null, dich: 'phe-duyet',
    });
  }
  return kq;
}
function docNguoiLa(j) {
  const kq = ketQua();
  for (const [i, muc] of mang(j).entries()) {
    if (!banGhi(muc)) { kq.thieu = true; continue; }
    const nguon = chu(muc.module), id = chu(muc.nguoi_id), ten = chu(muc.ten_tu_khai);
    const lan = laSoDem(muc.so_lan) && muc.so_lan > 1 ? `${dinhDangSo.format(muc.so_lan)} lần` : '';
    kq.viec.push({
      khoa: `la:${JSON.stringify([nguon, id || i])}`,
      ten: ten ? `Người lạ nhắn tin: ${ten}` : 'Người lạ nhắn tin',
      phu: noi(nguon, lan, luc(muc.lan_cuoi)) || 'Kênh vào', dich: 'nguoi-la',
    });
  }
  return kq;
}
function docTaiKhoan(j) {
  const kq = ketQua(); mang(j?.tai_khoan);
  if (!laSoDem(j?.can_xu_ly)) throw new Error('Không đọc được số tài khoản cần kiểm tra.');
  if (j.can_xu_ly > 0) kq.viec.push({
    khoa: 'ai:dang-nhap',
    ten: `${dinhDangSo.format(j.can_xu_ly)} tài khoản AI cần kiểm tra đăng nhập`,
    phu: 'AI · Tài khoản đã lưu', dich: 'tai-khoan',
  });
  return kq;
}
function docThongBao(j) {
  const kq = ketQua();
  for (const [i, muc] of mang(j?.su_kien).entries()) {
    if (!banGhi(muc) || typeof muc.bat !== 'boolean') { kq.thieu = true; continue; }
    if (!muc.bat) continue;
    const dich = Array.isArray(muc.dich) ? muc.dich : null;
    let lyDo = '';
    if (chu(muc.khong_gui_vi)) lyDo = 'Chưa gửi được thông báo';
    else if (dich && !dich.length) lyDo = 'Chưa có nơi nhận thông báo';
    else if (dich?.length && dich.every((d) => d?.hop_le === false)) lyDo = 'Nơi nhận không còn hợp lệ';
    else if (muc.lan_cuoi?.ok === false) lyDo = noi('Lần gửi gần nhất thất bại', luc(muc.lan_cuoi.luc));
    else if (dich?.some((d) => d?.hop_le === false)) lyDo = 'Có nơi nhận không còn hợp lệ';
    if (!dich) kq.thieu = true;
    if (!lyDo) continue;
    kq.vanDe.push({
      khoa: `thong-bao:${chu(muc.ma) || i}`,
      ten: chu(muc.ten) || chu(muc.ma) || 'Thông báo', phu: lyDo,
    });
  }
  return kq;
}
function tyLeTrong(v) {
  if (!Number.isFinite(v?.tong) || v.tong <= 0 || !Number.isFinite(v?.trong)
    || v.trong < 0 || v.trong > v.tong) return null;
  return v.trong / v.tong;
}
function docHeThong(j) {
  if (!banGhi(j) || !banGhi(j.dia) || !banGhi(j.ram)) {
    throw new Error('Không đọc được tình trạng máy chủ.');
  }
  const kq = ketQua(), dia = tyLeTrong(j.dia), ram = tyLeTrong(j.ram.may);
  // Tính hợp lệ riêng từng số đo: robot chỉ xoá cảnh báo khi đúng
  // số đo ấy đọc được và xác nhận đã hết.
  kq.mayHopLe = {
    'may:dia': !chu(j.dia.loi) && dia !== null,
    'may:ram': ram !== null,
    'may:ram-ung-dung': false,
  };
  if (chu(j.dia.loi)) { kq.thieu = true; kq.loiDoc = 'Không đọc được dung lượng ổ đĩa.'; }
  else if (dia === null) kq.thieu = true;
  else if (dia < 0.1) kq.vanDe.push({
    khoa: 'may:dia', ten: 'Ổ đĩa sắp đầy',
    phu: noi(`Còn ${phanTram(dia * 100)} trống`, chu(j.dia.thu_muc)),
  });
  if (ram === null) kq.thieu = true;
  else if (ram < 0.1) kq.vanDe.push({
    khoa: 'may:ram', ten: 'Máy chủ sắp hết bộ nhớ',
    phu: `Đã dùng ${phanTram((1 - ram) * 100)} RAM`,
  });
  const vung = j.ram.container;
  if (Number.isFinite(vung?.gioi_han) && vung.gioi_han > 0
    && Number.isFinite(vung?.dang_dung) && vung.dang_dung >= 0) {
    kq.mayHopLe['may:ram-ung-dung'] = true;
    const dung = vung.dang_dung / vung.gioi_han;
    if (dung > 0.9) kq.vanDe.push({
      khoa: 'may:ram-ung-dung', ten: 'Ứng dụng sắp hết bộ nhớ',
      phu: `Đã dùng ${phanTram(dung * 100)} mức RAM được cấp`,
    });
  } else if (vung !== null && vung !== undefined) kq.thieu = true;
  return kq;
}
function giaTriCon(v, cacTen) {
  if (!banGhi(v)) return undefined;
  for (const ten of cacTen) {
    if (Object.hasOwn(v, ten) && v[ten] !== null && v[ten] !== undefined) return v[ten];
  }
  return undefined;
}
// Trường và giá trị trạng thái riêng từng loại: đèn «online» chưa rõ
// bật/tắt, máy mạng «bat» chưa rõ nối hay không.
const TRUONG = {
  den: ['bat', 'dang_bat'],
  cua: ['mo', 'dang_mo', 'bat', 'dang_bat'],
  may: ['online', 'ket_noi', 'dang_ket_noi', 'connected'],
};
const BAT = {
  den: ['bat', 'dang bat', 'on', 'true', '1'],
  cua: ['mo', 'dang mo', 'open', 'bat', 'dang bat', 'true', '1'],
  may: ['online', 'ket noi', 'dang ket noi', 'connected', 'true', '1'],
};
const TAT = {
  den: ['tat', 'dang tat', 'off', 'false', '0'],
  cua: ['dong', 'dang dong', 'closed', 'close', 'tat', 'dang tat', 'false', '0'],
  may: ['offline', 'mat ket noi', 'disconnected', 'false', '0'],
};
function trangThaiLoai(v, loai) {
  if (banGhi(v)) {
    const con = giaTriCon(v, TRUONG[loai]);
    if (con !== undefined) return trangThaiLoai(con, loai);
    // Chỉ dùng gia_tri/trang_thai lồng khi không có trường riêng nào.
    const chung = giaTriCon(v, ['gia_tri', 'value', 'state', 'trang_thai']);
    if (chung !== undefined && !banGhi(chung)) return trangThaiLoai(chung, loai);
    return null;
  }
  if (v === true || v === 1) return true;
  if (v === false || v === 0) return false;
  const g = tuTim(v);
  if (BAT[loai].includes(g)) return true;
  if (TAT[loai].includes(g)) return false;
  return null; // unknown/unavailable/chuỗi của thuộc tính khác: chưa biết
}
function themSoDem(kq, khoa, nhan, ds) {
  if (!ds.length) return;
  const biet = ds.filter((v) => v !== null);
  if (biet.length !== ds.length) kq.thieu = true;
  if (!biet.length) return;
  const so = biet.filter(Boolean).length;
  if (biet.length !== ds.length) {
    // Có mục chưa rõ trạng thái: «≥ 0» vô nghĩa nên ẩn ô khi đếm được 0.
    if (!so) return;
    kq.chiSo.push({ khoa, nhan, so: `Ít nhất ${dinhDangSo.format(so)}` });
    return;
  }
  kq.chiSo.push({ khoa, nhan, so: dinhDangSo.format(so) });
}
function soNhiet(tt) {
  if (!banGhi(tt) || tt.hop_le === false) return null;
  let v = tt.gia_tri;
  const con = giaTriCon(v, ['nhiet_do', 'nhiet', 'temperature', 'gia_tri', 'value']);
  if (con !== undefined) v = con;
  v = soThat(v);
  if (!Number.isFinite(v)) return null;
  const donVi = chu(tt.don_vi).replace(/\s/g, '');
  if (['°F', '℉'].includes(donVi)) return (v - 32) * 5 / 9;
  return v;
}
function docThietBi(j) {
  const kq = ketQua();
  const ds = mang(j?.thuc_the), loi = mang(j?.loi_module);
  const den = [], cua = [], may = [], nhiet = [];
  let troi = null;
  const ten = new Map(); kq.tenThietBi = ten;

  for (const [i, muc] of loi.entries()) {
    if (!banGhi(muc)) { kq.thieu = true; continue; }
    const nguon = chu(muc.module);
    kq.vanDe.push({
      khoa: `nguon:${nguon || i}`,
      ten: nguon ? `Không đọc được thiết bị từ ${nguon}` : 'Lỗi nguồn thiết bị',
      phu: chu(muc.loi) || 'Không lấy được danh sách thiết bị.',
    });
  }
  // Máy mạng chờ duyệt / module cần cấu hình, nếu nguồn có cấp.
  for (const dsCho of [j?.may_cho_duyet, j?.may_mang_cho_duyet, j?.cho_duyet_may]) {
    if (!Array.isArray(dsCho)) continue;
    for (const [i, muc] of dsCho.entries()) {
      if (!banGhi(muc)) continue;
      kq.viec.push({
        khoa: `may-cho:${chu(muc.id) || chu(muc.mac) || i}`,
        ten: `Máy mạng chờ duyệt: ${chu(muc.ten) || chu(muc.mac) || chu(muc.id) || 'máy mới'}`,
        phu: noi(chu(muc.mac), chu(muc.ip)) || 'Mạng', dich: 'may-cho-duyet',
      });
    }
  }
  for (const dsCan of [j?.module_can_cau_hinh, j?.can_cau_hinh]) {
    if (!Array.isArray(dsCan)) continue;
    for (const [i, muc] of dsCan.entries()) {
      const tenModule = banGhi(muc) ? (chu(muc.ten) || chu(muc.module) || chu(muc.ma)) : chu(muc);
      if (!tenModule) continue;
      kq.viec.push({
        khoa: `cau-hinh:${tenModule || i}`,
        ten: `Cần cấu hình module ${tenModule}`,
        phu: banGhi(muc) ? (chu(muc.ly_do) || chu(muc.mo_ta) || 'Cấu hình') : 'Cấu hình',
        dich: 'cau-hinh-module',
      });
    }
  }

  for (const tb of ds) {
    if (!banGhi(tb)) { kq.thieu = true; continue; }
    const id = chu(tb.id), phong = chu(tb.khu);
    if (id) ten.set(id, noi(tenThietBi(tb), phong));
    const loai = tuTim(tb.loai);
    const moTaLoai = tuTim([tb.loai, tb.thuoc_tinh?.loai].filter(Boolean).join(' '));
    const moTa = tuTim([tb.loai, tb.ten, tb.id, tb.module, tb.nhom,
      tb.thuoc_tinh?.loai, tb.thuoc_tinh?.nhom_may].filter(Boolean).join(' '));
    const tt = banGhi(tb.trang_thai) && tb.trang_thai.hop_le !== false ? tb.trang_thai : null;
    const v = tt?.gia_tri;
    if (!tt || v === null || v === undefined) kq.thieu = true;

    // Thời tiết: chỉ theo LOẠI thực thể + cấu trúc bay_gio, không theo tên.
    const laTroi = /(^| )(thoi tiet|weather)( |$)/.test(moTaLoai)
      || loai === 'troi' || banGhi(v?.bay_gio) || banGhi(v?.du_lieu?.bay_gio);
    if (laTroi) {
      if (!troi && tt) {
        const goc = banGhi(v) ? v : {};
        const bayGio = banGhi(goc.bay_gio) ? goc.bay_gio
          : banGhi(goc.du_lieu?.bay_gio) ? goc.du_lieu.bay_gio : goc;
        const maTho = [bayGio.chu, bayGio.mo_ta, bayGio.ma, bayGio.trang_thai,
          bayGio.state, goc.chu, goc.ma, goc.trang_thai, goc.state,
          typeof v === 'string' && Number.isNaN(Number(v)) ? v : '']
          .map(chu).find((s) => Object.hasOwn(TROI_HA, s)) || '';
        const chuTho = chu(bayGio.chu) || chu(bayGio.mo_ta)
          || (typeof v === 'string' && Number.isNaN(Number(v)) ? chu(v) : '');
        const chuTroi = maTho ? TROI_HA[maTho] : dichTroi(chuTho);
        if (maTho && !kq.troiNha) kq.troiNha = maTho;
        const nhietTroi = soNhiet(tt)
          ?? (Number.isFinite(soThat(bayGio.nhiet)) ? soThat(bayGio.nhiet) : null);
        if (chuTroi || (chuTroi !== null && nhietTroi !== null)) {
          troi = {
            khoa: 'troi', nhan: 'Trời',
            so: chuTroi || dinhDangSo.format(nhietTroi),
            ...(chuTroi && nhietTroi !== null
              ? { donVi: `${dinhDangSo.format(nhietTroi)}°C` }
              : chuTroi ? {} : { donVi: '°C' }),
          };
        }
      }
      continue;
    }
    const laDen = /(^| )(den|anh sang|light|lighting)( |$)/.test(moTaLoai) || loai === 'den';
    if (laDen) { den.push(trangThaiLoai(v, 'den')); continue; }
    const laCua = /(^| )(cua|door)( |$)/.test(moTaLoai) || loai.includes('cam bien cua');
    if (laCua) { cua.push(trangThaiLoai(v, 'cua')); continue; }
    const donVi = chu(tt?.don_vi).replace(/\s/g, '');
    const laNhiet = moTaLoai.includes('nhiet') || ['°C', '°F', '℃', '℉'].includes(donVi);
    if (laNhiet) {
      const so = soNhiet(tt);
      if (so !== null) nhiet.push(so);
      continue;
    }
    // Máy mạng: loại mạng/client/host, thuộc tính nhom_may, hoặc module
    // mạng; loại trừ may_lanh/may_giat… (chữ may đứng đầu loại khác).
    const laMay = tb.thuoc_tinh?.nhom_may !== undefined
      || /(^| )(may tinh|thiet bi mang|client|host|may mang)( |$)/.test(loai)
      || loai === 'may'
      || (/(^| )(wifi|mang|mikrotik|router)( |$)/.test(tuTim(tb.module))
        && !loai.includes('cam bien') && loai !== 'cong cu'
        && !/^(may lanh|may giat|may say|may rua|may hut|may loc|may bom)/.test(loai));
    if (laMay) { may.push(trangThaiLoai(v, 'may')); continue; }
    // Thực thể có cờ chờ duyệt/cần cấu hình ngay trên bản ghi.
    if (tb.cho_duyet === true || tuTim(tb.trang_thai_duyet) === 'cho duyet') {
      kq.viec.push({
        khoa: `may-cho:${id || tenThietBi(tb)}`,
        ten: `Máy mạng chờ duyệt: ${tenThietBi(tb)}`, phu: phong || 'Mạng',
        dich: 'may-cho-duyet',
      });
    }
    if (tb.can_cau_hinh === true || tuTim(tb.trang_thai_cau_hinh) === 'can cau hinh') {
      kq.viec.push({
        khoa: `cau-hinh:${chu(tb.module) || id}`,
        ten: `Cần cấu hình: ${tenThietBi(tb)}`, phu: chu(tb.module) || 'Cấu hình',
        dich: 'cau-hinh-module',
      });
    }
  }

  themSoDem(kq, 'den', 'Đèn đang bật', den);
  themSoDem(kq, 'cua', 'Cửa đang mở', cua);
  if (nhiet.length) kq.chiSo.push({
    khoa: 'nhiet', nhan: 'Nhiệt độ trong nhà',
    so: dinhDangSo.format(nhiet.reduce((a, b) => a + b, 0) / nhiet.length), donVi: '°C',
  });
  themSoDem(kq, 'may', 'Máy đang nối mạng', may);
  if (troi) kq.chiSo.push(troi);
  if (loi.length) kq.thieu = true;
  return kq;
}

export function cacNguon(nguoi) {
  const ds = [];
  if (nguoi.docThietBi) ds.push({
    ma: 'thiet-bi', ten: 'Thiết bị trong nhà', duong: 'api/thiet-bi', doc: docThietBi,
  });
  ds.push({
    ma: 'thong-bao', ten: 'Thông báo', duong: 'api/thong-bao', doc: docThongBao,
  });
  if (nguoi.quanTri) ds.push(
    { ma: 'phe-duyet', ten: 'Yêu cầu chờ duyệt', duong: 'api/phe-duyet', doc: docPheDuyet },
    { ma: 'nguoi-la', ten: 'Người lạ nhắn tin', duong: 'api/kenh-vao/la', doc: docNguoiLa },
    { ma: 'tai-khoan', ten: 'Tài khoản AI', duong: 'api/tai-khoan/da-luu', doc: docTaiKhoan },
    { ma: 'he-thong', ten: 'Máy chủ', duong: 'api/he-thong', doc: docHeThong },
  );
  return ds.map((nguon) => ({
    ...nguon, trangThai: 'cho', ketQua: null, loi: null,
    luot: 0, dangDoc: false, biChan: false,
  }));
}
export async function layDuLieu(nguon) {
  const { ma, j } = await K.goi(nguon.duong, { method: 'GET' });
  if (Number(ma) >= 400) {
    const loi = new Error('Không đọc được dữ liệu.'); loi.ma = Number(ma); throw loi;
  }
  return nguon.doc(j);
}
const trangDich = {
  'he-thong': () => import('../he-thong/trang.js'),
  nha: () => import('../nha/trang.js'),
  kenh: () => import('../kenh/trang.js'),
  ai: () => import('../ai/trang.js'),
  mang: () => import('../mang/trang.js'),
};
const dichDen = {
  'phe-duyet': {
    trang: ['he-thong', 'nha', 'kenh'],
    tab: ['phe-duyet', 'cho-duyet', 'duyet'],
    ten: ['phe duyet', 'cho duyet', 'yeu cau cho duyet'],
  },
  'nguoi-la': {
    trang: ['kenh'], tab: ['nguoi-la', 'kenh-vao', 'nguoi', 'nguoi-dung'],
    ten: ['nguoi la', 'kenh vao', 'nguoi dung'],
  },
  'tai-khoan': {
    trang: ['ai'],
    tab: ['tai-khoan', 'tai-khoan-da-luu', 'da-luu', 'dang-nhap'],
    ten: ['tai khoan', 'tai khoan ai', 'tai khoan da luu', 'dang nhap'],
  },
  'may-cho-duyet': {
    trang: ['mang', 'he-thong'],
    tab: ['may-cho-duyet', 'cho-duyet', 'duyet-may', 'may'],
    ten: ['may cho duyet', 'cho duyet', 'duyet may', 'may mang'],
  },
  'cau-hinh-module': {
    trang: ['he-thong', 'nha'],
    tab: ['module', 'cau-hinh', 'cai-module'],
    ten: ['module', 'cau hinh', 'cai module'],
  },
};
export async function timDuong(dich) {
  const muc = dichDen[dich];
  if (!muc) throw new Error('Không tìm được trang cần mở.');
  for (const maTrang of muc.trang) {
    const nap = trangDich[maTrang];
    if (!nap) continue;
    let trang;
    try { trang = (await nap()).default; } catch { continue; }
    if (!Array.isArray(trang?.tab)) continue;
    let tab = null;
    for (const ma of muc.tab) {
      tab = trang.tab.find((t) => t.ma === ma);
      if (tab) break;
    }
    if (!tab) tab = trang.tab.find((t) =>
      muc.ten.includes(tuTim(t.ten)) || muc.ten.includes(tuTim(t.tenDt)));
    if (tab && chu(tab.ma)) return `#/${maTrang}/${encodeURIComponent(tab.ma)}`;
  }
  return `#/${muc.trang[0]}/${muc.tab[0]}`;
}
