// Trang Hệ thống: module, kỹ năng, người dùng, bảo mật, phiên, sao lưu, nhật ký, kết nối, tài nguyên.
export default {
  ten: 'Hệ thống',
  tab: [
    { ma: 'module', ten: 'Module', nap: () => import('./module.js') },
    { ma: 'ky-nang', ten: 'Kỹ năng', nap: () => import('./ky-nang.js') },
    { ma: 'nguoi-dung', ten: 'Người dùng', nap: () => import('./nguoi-dung.js') },
    { ma: 'bao-mat', ten: 'Bảo mật', nap: () => import('./bao-mat.js') },
    { ma: 'phien', ten: 'Phiên đăng nhập', nap: () => import('./phien.js') },
    { ma: 'sao-luu', ten: 'Sao lưu', nap: () => import('./sao-luu.js') },
    { ma: 'nhat-ky', ten: 'Nhật ký', nap: () => import('./nhat-ky.js') },
    { ma: 'ket-noi', ten: 'Kết nối', nap: () => import('./ket-noi.js') },
    { ma: 'tai-nguyen', ten: 'Tài nguyên', nap: () => import('./tai-nguyen.js') },
  ],
};
