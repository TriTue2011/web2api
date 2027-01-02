// Gọi máy chủ cho trang đăng nhập. Giữ đúng đường, thân gửi và câu chữ của trang cũ.
const K = () => window.Khung;

async function gui(duong, than) {
  const res = await fetch(duong, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(than),
    credentials: 'same-origin',
    cache: 'no-store',
  });
  let j = null;
  try { j = await res.json(); } catch { j = null; }
  return { ma: res.status, ok: res.ok, j };
}

export function duongVe() {
  const p = new URLSearchParams(location.search).get('ve');
  return K().duongVeHopLe(p);
}

// Trả {loai:'xong'|'can-2fa'|'loi', loi, ve}
export async function dangNhap(ten, matKhau) {
  let r;
  try {
    r = await gui('api/dang-nhap', { ten_dang_nhap: ten, mat_khau: matKhau });
  } catch {
    return { loai: 'loi', loi: 'Lỗi kết nối tới máy chủ. Vui lòng thử lại.', matLienLac: true };
  }
  const { ma, ok, j } = r;
  if (ok && j && j.ok) {
    if (j.csrf) K().datCsrf(j.csrf);
    return { loai: 'xong' };
  }
  if (j && j.error && j.error.code === 'can_ma_2fa') {
    return { loai: 'can-2fa', ve: (j.error && j.error.ve) || (j && j.ve) || '' };
  }
  let loi = 'Sai tên đăng nhập hoặc mật khẩu.';
  if (ma === 503) loi = (j && j.error && j.error.message) || 'Kho tài khoản hoặc phiên không đọc được. Hãy khôi phục từ bản sao lưu.';
  else if (ma === 429) loi = (j && j.error && j.error.message) || 'Đăng nhập sai quá nhiều lần. Vui lòng thử lại sau.';
  else if (j && j.error && j.error.code === 'account_locked') loi = j.error.message || 'Tài khoản đang bị khoá tạm thời do đăng nhập sai nhiều lần.';
  else if (j && j.error && j.error.message) loi = j.error.message;
  return { loai: 'loi', loi, khoa: !!(j && j.error && j.error.code === 'account_locked') || ma === 429 };
}

export async function xacThuc2fa(ve, ma) {
  let r;
  try {
    r = await gui('api/dang-nhap/2fa', { ve, ma });
  } catch {
    return { loai: 'loi', loi: 'Lỗi kết nối tới máy chủ. Vui lòng thử lại.', matLienLac: true };
  }
  const { ok, j } = r;
  if (ok && j && j.ok) {
    if (j.csrf) K().datCsrf(j.csrf);
    return { loai: 'xong' };
  }
  if (j && j.error && j.error.code === 've_khong_hop_le') {
    return { loai: 've-het-han', loi: 'Vé xác thực đã hết hạn hoặc không hợp lệ. Vui lòng đăng nhập lại.' };
  }
  return { loai: 'loi', loi: (j && j.error && j.error.message) || 'Mã xác thực không chính xác.' };
}
