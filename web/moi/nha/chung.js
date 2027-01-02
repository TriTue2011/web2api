// Lọc, xếp, câu chữ trạng thái và gửi lệnh cho thiết bị trong nhà.
import { popup, toast, h } from '../bo-phan.js';
import { lenh, docThietBi } from '../thiet-bi.js';

const K = window.Khung;

export const LOAI_DIEU_KHIEN = ['light', 'switch', 'fan', 'climate', 'cover', 'media_player', 'lock', 'water_heater', 'valve', 'input_boolean', 'cong_tac', 'khoa_cua'];
export const LOAI_CAM_BIEN = ['sensor', 'binary_sensor', 'cam_bien'];
export const LOAI_CANH = ['scene', 'script'];
export const DEVICE_CLASS_CAM_BIEN = ['temperature', 'humidity', 'illuminance', 'occupancy', 'presence', 'motion', 'door', 'window', 'opening', 'garage_door', 'smoke', 'gas', 'moisture', 'carbon_monoxide', 'carbon_dioxide', 'pm25', 'power'];

export const tinhNang = (tb) => (Array.isArray(tb?.tinh_nang) ? tb.tinh_nang : []);
// Chỉ tính năng người dùng được phép: bỏ chi_quan_tri ở mọi đường
// (thẻ, popup, lệnh hàng loạt) qua một danh sách chung này, trừ khi
// người đang đăng nhập là quản trị; không biết vai thì bỏ như cũ.
const laQuanTri = () => (K.toi?.vai || K.vai) === 'admin';
export const tinhNangDuocPhep = (tb) => tinhNang(tb)
  .filter((t) => laQuanTri() || !t.chi_quan_tri);
export const timTinhNang = (tb, ten) => tinhNangDuocPhep(tb).find((t) => t.hanh_dong === ten);
export const coBatTat = (tb) => !!(timTinhNang(tb, 'bat') && timTinhNang(tb, 'tat'));
export const deviceClass = (tb) => tb?.thuoc_tinh?.device_class || '';
export const matTin = (tb) => !!(tb?.trang_thai?.mat_ket_noi || tb?.trang_thai?.hop_le === false);

export function nhomCua(tb) {
  if (!tb) return null;
  if (LOAI_CANH.includes(tb.loai)) return 'canh';
  if (LOAI_DIEU_KHIEN.includes(tb.loai) && tinhNang(tb).length) return 'dieu-khien';
  if (LOAI_CAM_BIEN.includes(tb.loai) && DEVICE_CLASS_CAM_BIEN.includes(deviceClass(tb))) return 'cam-bien';
  return null;
}
export const laDieuKhien = (tb) => nhomCua(tb) === 'dieu-khien';
export const laCamBien = (tb) => nhomCua(tb) === 'cam-bien';
export const laCanh = (tb) => nhomCua(tb) === 'canh';

// Thứ tự điều khiển: đèn, rèm, quạt, điều hoà, loa tivi, ổ cắm và công tắc, bình nóng lạnh, khoá.
const THU_TU = { light: 0, cover: 1, fan: 2, climate: 3, media_player: 4, switch: 5, input_boolean: 5, cong_tac: 5, water_heater: 6, lock: 7, khoa_cua: 7, valve: 8 };
export function sapXepDieuKhien(ds) {
  return [...ds].sort((a, b) => (THU_TU[a.loai] ?? 9) - (THU_TU[b.loai] ?? 9)
    || String(a.ten || '').localeCompare(String(b.ten || ''), 'vi'));
}
export const sapXepTen = (ds) => [...ds].sort((a, b) => String(a.ten || '').localeCompare(String(b.ten || ''), 'vi'));

export function bieuTuongThietBi(tb) {
  const dc = deviceClass(tb);
  const theoDc = {
    temperature: 'nhiet-do', humidity: 'do-am', illuminance: 'anh-sang',
    occupancy: 'co-nguoi', presence: 'co-nguoi', motion: 'co-nguoi',
    door: 'cua', window: 'cua', opening: 'cua', garage_door: 'cua',
    smoke: 'khoi', gas: 'ga', moisture: 'nuoc', carbon_monoxide: 'ga',
    carbon_dioxide: 'ga', pm25: 'khoi', power: 'dien',
  };
  if (theoDc[dc]) return theoDc[dc];
  const theoLoai = {
    light: 'den', cover: 'rem', fan: 'quat', climate: 'dieu-hoa',
    media_player: 'loa', switch: 'o-cam', input_boolean: 'o-cam', cong_tac: 'o-cam',
    water_heater: 'binh-nong', lock: 'khoa', khoa_cua: 'khoa', valve: 'van',
    scene: 'canh', script: 'canh', sensor: 'cam-bien', binary_sensor: 'cam-bien', cam_bien: 'cam-bien',
  };
  return theoLoai[tb?.loai] || 'cam-bien';
}

// Hình loa cho vòng âm lượng trong popup.
export function loaiHinh(tb) {
  return tb?.thuoc_tinh?.hinh_loa || tb?.thuoc_tinh?.loai_hinh || 'loa';
}

export const soViet = (v, le = 1) => {
  const n = Number(v);
  if (!Number.isFinite(n)) return String(v ?? '');
  return n.toLocaleString('vi-VN', { minimumFractionDigits: 0, maximumFractionDigits: le });
};

const GIA_TRI_BAT = ['on', 'open', 'opened', 'playing', 'heat', 'cool', 'dry', 'fan_only', 'heat_cool', 'auto', 'unlocked', 'true', 'bat', 'mo'];
const GIA_TRI_TAT = ['off', 'closed', 'paused', 'idle', 'standby', 'locked', 'false', 'tat', 'dong'];

// Ba trường hợp: true đang bật, false đang tắt, null chưa nhận diện
// (giữ nguyên chữ máy chủ, không đoán là tắt/đóng/vắng).
export function trangThaiBat(tb) {
  const tt = tb?.trang_thai || {};
  if (tb?.loai === 'cover' && Number.isFinite(Number(tt.vi_tri)) && tt.vi_tri !== null && tt.vi_tri !== '') {
    return Number(tt.vi_tri) > 0;
  }
  const g = tt.gia_tri;
  if (g === true) return true;
  if (g === false) return false;
  if (g === null || g === undefined || g === '') return null;
  const s = String(g).toLowerCase();
  if (GIA_TRI_BAT.includes(s)) return true;
  if (GIA_TRI_TAT.includes(s)) return false;
  return null;
}
export const dangBat = (tb) => trangThaiBat(tb) === true;

function phutTu(luc) {
  const t = Date.parse(luc || '');
  if (!Number.isFinite(t)) return null;
  return Math.max(0, Math.round((Date.now() - t) / 60000));
}
function gioPhut(luc) {
  const t = new Date(luc || '');
  if (Number.isNaN(t.getTime())) return '';
  return `${t.getHours()}:${String(t.getMinutes()).padStart(2, '0')}`;
}

// Phần trăm theo thang máy chủ khai trong schema của tham số ứng với
// khoá trạng thái (maximum 1 là thang 0–1, maximum 100 là phần trăm).
// Không có schema thì coi giá trị là phần trăm, không suy từ độ lớn.
export function phanTramTrangThai(tb, khoa) {
  const tt = tb?.trang_thai || {};
  const v = Number(tt[khoa]);
  if (!Number.isFinite(v) || tt[khoa] === null || tt[khoa] === '') return null;
  for (const tn of tinhNang(tb)) {
    for (const { ten, schema } of thamSoCua(tn)) {
      const muc = mucSauKhiLam(tn, ten);
      if ((muc && muc.khoa === khoa) || ten === khoa) {
        const max = Number(schema.maximum);
        if (Number.isFinite(max) && max > 0) return (v / max) * 100;
      }
    }
  }
  return v;
}

export function chuTrangThai(tb) {
  const tt = tb?.trang_thai || {};
  if (tb?.cho_xac_nhan) return 'Cần anh xác nhận';
  if (matTin(tb)) return 'Mất tín hiệu';
  const dc = deviceClass(tb);
  const g = tt.gia_tri;
  const bat = trangThaiBat(tb);
  if (['lock', 'khoa_cua'].includes(tb?.loai)) {
    const s = String(g ?? '').toLowerCase();
    if (s === 'locked' || s === 'khoa') return 'Đang khoá';
    if (s === 'unlocked' || s === 'mo_khoa') return 'Đang mở khoá';
  }
  if (['occupancy', 'presence', 'motion'].includes(dc)) {
    if (bat === true) {
      const p = phutTu(tt.luc);
      return p === null ? 'Có người' : `Có người, ${p} phút`;
    }
    if (bat === false) {
      const gio = gioPhut(tt.luc);
      return gio ? `Vắng từ ${gio}` : 'Vắng';
    }
    return g !== null && g !== undefined && g !== '' ? String(g) : 'Chưa rõ trạng thái';
  }
  if (['door', 'window', 'opening', 'garage_door'].includes(dc)) {
    if (bat === true) {
      const p = phutTu(tt.luc);
      return p === null ? 'Đang mở' : `Đang mở ${p} phút`;
    }
    if (bat === false) return 'Đang đóng';
    return g !== null && g !== undefined && g !== '' ? String(g) : 'Chưa rõ trạng thái';
  }
  if (laCamBien(tb) && g !== null && g !== undefined && g !== '') {
    const donVi = tt.don_vi || (dc === 'temperature' ? '°C' : dc === 'humidity' ? '%' : dc === 'illuminance' ? ' lux' : '');
    const so = Number(g);
    return Number.isFinite(so) ? `${soViet(so)}${donVi}` : String(g);
  }
  if (tb?.loai === 'cover' && Number.isFinite(Number(tt.vi_tri)) && tt.vi_tri !== null && tt.vi_tri !== '') {
    return `Mở ${soViet(tt.vi_tri, 0)}%`;
  }
  if (tb?.loai === 'climate') {
    const dat = tt.nhiet_do_dat ?? tt.target_temperature;
    if (Number.isFinite(Number(dat)) && bat !== null) {
      return `${bat ? 'Đang bật' : 'Đang tắt'} · ${soViet(dat)}°C`;
    }
  }
  if (tb?.loai === 'media_player') {
    const phanTram = phanTramTrangThai(tb, 'am_luong');
    if (phanTram !== null && bat !== null) {
      return `${bat ? 'Đang phát' : 'Đang tắt'} · ${soViet(phanTram, 0)}%`;
    }
  }
  if (tb?.loai === 'light' && bat === true) {
    const phanTram = phanTramTrangThai(tb, 'do_sang');
    if (phanTram !== null) return `Đang bật · ${soViet(phanTram, 0)}%`;
  }
  if (bat !== null) return bat ? 'Đang bật' : 'Đang tắt';
  if (g !== null && g !== undefined && g !== '') return String(g);
  return 'Chưa rõ trạng thái';
}

// Nguy hiểm nếu THIẾT BỊ hoặc TÍNH NĂNG sắp gửi nguy hiểm; mức của
// tính năng không che mất mức của thiết bị. Khoá/bếp/van/bình nóng/
// cửa cuốn luôn hỏi.
export function nguyHiem(tb, tn) {
  if (tb?.rui_ro === 'nguy_hiem' || tn?.rui_ro === 'nguy_hiem') return true;
  if (['lock', 'khoa_cua', 'valve', 'water_heater'].includes(tb?.loai)) return true;
  const ten = K.boDau(String(tb?.ten || '')).toLowerCase();
  return /(^|\s)(bep|van|binh nong|cua cuon|khoa)(\s|$)/.test(ten);
}

// Hộp xác nhận tự dựng bằng popup để phiên tab đăng ký và đóng được
// khi rời tab (hoi chỉ trả Promise, không có tay cầm đóng).
// Đăng ký gắn với một thẻ phiên: phiên cũ hoàn tất muộn không gỡ
// được đăng ký của phiên mới (lỗi 10).
let dangKyHopXacNhan = null;
export function datDangKyHopXacNhan(fn) {
  if (!fn) return null;
  const the = { fn };
  dangKyHopXacNhan = the;
  return the;
}
export function goDangKyHopXacNhan(the) {
  if (the && dangKyHopXacNhan === the) dangKyHopXacNhan = null;
}
export function hoiDangKy({ ten, chu, nut, nguyHiem: nguy }) {
  return new Promise((xong) => {
    let daXong = false;
    const chot = (v) => { if (!daXong) { daXong = true; xong(v); } };
    const p = popup({
      ten, than: h('p', {}, chu),
      chan: [
        h('button', { class: 'nut', type: 'button', onclick: () => { chot(false); p.dong(); } }, 'Huỷ'),
        h('button', {
          class: nguy ? 'nut nut-do' : 'nut nut-chinh', type: 'button',
          onclick: () => { chot(true); p.dong(); },
        }, nut || 'Đồng ý'),
      ],
    });
    dangKyHopXacNhan?.fn?.(p);
    p.phanTu?.addEventListener('close', () => chot(false));
  });
}

export async function xacNhanNeuCan(tb, chuHanhDong, tn) {
  if (!nguyHiem(tb, tn)) return true;
  return hoiDangKy({
    ten: tb.ten || 'Thiết bị',
    chu: `${chuHanhDong} «${tb.ten || 'thiết bị này'}»? Việc này cần anh xác nhận.`,
    nut: chuHanhDong, nguyHiem: true,
  });
}

const nghi = (ms) => new Promise((r) => setTimeout(r, ms));
const khopGiaTri = (a, b) => (Array.isArray(b) ? b.some((x) => khopGiaTri(a, x)) : String(a) === String(b));

// Mọi đường đọc lại trạng thái sau lệnh phải báo qua một mối chung:
// popup.js đăng ký hàm ghi nhận ở đây (tránh vòng nhập), hàm đó huỷ
// ngay mục chờ khi bản hợp lệ báo mất tín hiệu hoặc cần xác nhận,
// kể cả khi bản sau đó lại báo đã kết nối (luật 4).
let ghiNhanTrangThai = null;
export function datGhiNhanTrangThai(fn) {
  ghiNhanTrangThai = fn || null;
}

// Gửi lệnh rồi đọc lại tới khi trạng thái khớp sau_khi_lam.gia_tri (có thể là
// mảng trạng thái đích). Hạn 8 giây áp cho cả lần đọc đang chờ.
// Độ mới của một bản đọc là lúc BẮT ĐẦU yêu cầu, không phải lúc nhận:
// bản đọc cũ về muộn không được coi là mới hơn bản định kỳ đã chấp
// nhận trong lúc chờ (lỗi 5). Hết hạn vẫn trả bản đọc riêng cuối cùng
// kèm lucDoc để nơi gọi so: bản nào bắt đầu đọc muộn hơn thì vẽ bản đó.
export async function guiVaCho(tb, hanh_dong, tham_so, xac_nhan, tnCho) {
  const tn = tnCho || timTinhNang(tb, hanh_dong);
  await lenh(tb.id, hanh_dong, tham_so, xac_nhan);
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
      // Ghi nhận NGAY từng bản đọc, không đợi lệnh xong: bản báo mất
      // tín hiệu/cần xác nhận huỷ mục chờ tại chỗ, bản nối lại sau
      // đó không hồi sinh được mục đã huỷ.
      ghiNhanTrangThai?.(tb.id, cuoi, lucBatDauDoc);
    }
    const song = cuoi && !matTin(cuoi);
    if (song && (mong === undefined || khopGiaTri(cuoi?.trang_thai?.gia_tri, mong))) {
      return { tb: cuoi, khop: true, lucDoc: lucDocCuoi };
    }
    if (Date.now() >= han) return { tb: cuoi, khop: false, lucDoc: lucDocCuoi };
    await nghi(Math.min(700, Math.max(0, han - Date.now())));
  }
}

// Bật/tắt ngay từ thẻ hoặc đầu popup. Trả {tb, khop} hoặc null nếu huỷ.
// thongBao: nơi gọi trong dialog truyền hàm hiện thông báo trong dialog.
// layMoiNhat(id): tra lại bản mới nhất sau khi đồng ý, kiểm tra lại
// kết nối, chờ xác nhận, quyền, hành động đã duyệt và phiên còn sống.
export async function batTatThietBi(tb, thongBao, layMoiNhat, conSong) {
  const bat = !dangBat(tb);
  const chu = bat ? 'Bật' : 'Tắt';
  const hanh = bat ? 'bat' : 'tat';
  let tn = timTinhNang(tb, hanh);
  if (!(await xacNhanNeuCan(tb, chu, tn))) return null;
  if (conSong && !conSong()) return null;
  if (layMoiNhat) {
    const moi = layMoiNhat(tb.id);
    if (!moi || matTin(moi) || moi.cho_xac_nhan) return null;
    tn = timTinhNang(moi, hanh);
    if (!tn) return null;
    tb = moi;
  }
  const kq = await guiVaCho(tb, hanh, undefined, nguyHiem(tb, tn), tn);
  if (!kq.khop) (thongBao || toast)('Thiết bị chưa trả lời');
  return kq;
}

const NHAN_HANH_DONG = {
  bat: 'Bật', tat: 'Tắt', mo: 'Mở', dong: 'Đóng', dung: 'Dừng',
  phat: 'Phát', tam_dung: 'Tạm dừng',
  kich_hoat: 'Kích hoạt', chay: 'Chạy', khoa: 'Khoá', mo_khoa: 'Mở khoá',
  dat_do_sang: 'Độ sáng', dat_vi_tri: 'Vị trí', dat_nhiet_do: 'Nhiệt độ',
  dat_am_luong: 'Âm lượng', dat_toc_do: 'Tốc độ', dat_mau: 'Màu',
};
export function nhanHanhDong(tn) {
  if (tn?.mo_ta) return tn.mo_ta;
  const ten = tn?.hanh_dong || '';
  if (NHAN_HANH_DONG[ten]) return NHAN_HANH_DONG[ten];
  const chu = ten.replace(/_/g, ' ').trim();
  return chu ? chu[0].toUpperCase() + chu.slice(1) : 'Làm';
}

// Chuẩn hoá tham_so (JSON Schema object hoặc bảng tham số thẳng).
export function thamSoCua(tn) {
  const ts = tn?.tham_so;
  if (!ts || typeof ts !== 'object') return [];
  const bang = ts.properties && typeof ts.properties === 'object' ? ts.properties : ts;
  return Object.entries(bang)
    .filter(([, s]) => s && typeof s === 'object' && !Array.isArray(s))
    .map(([ten, schema]) => ({ ten, schema }));
}

// Máy chủ nói rõ chỗ đọc: sau_khi_lam = {"do_sang": {"ten":"độ sáng",
// "tham_so":"muc_sang", …}} nghĩa là tham số muc_sang ứng với
// trang_thai.do_sang. Không tìm được thì trả undefined (để trống,
// không vẽ số 0 hay số nhỏ nhất như số thật).
function mucSauKhiLam(tn, ten) {
  const skl = tn?.sau_khi_lam;
  if (!skl || typeof skl !== 'object') return null;
  for (const [khoa, v] of Object.entries(skl)) {
    if (v && typeof v === 'object' && v.tham_so === ten) return { khoa, ...v };
  }
  return null;
}

export function giaTriThamSo(tb, tn, ten) {
  const tt = tb?.trang_thai || {};
  const muc = mucSauKhiLam(tn, ten);
  if (muc) return tt[muc.khoa];
  if (tt[ten] !== undefined) return tt[ten];
  return undefined;
}

// Nhãn tham số: sau_khi_lam[khoá].ten viết hoa chữ đầu, không có mới dùng
// mo_ta. Không dùng description, không bao giờ hiện tên hàm.
export function nhanThamSo(tb, tn, ten) {
  const muc = mucSauKhiLam(tn, ten);
  const chu = muc?.ten || tn?.mo_ta || 'Giá trị';
  return chu[0].toUpperCase() + chu.slice(1);
}
