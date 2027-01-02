// Trang Tổng quan dùng chung cho mọi tài khoản đã đăng nhập.
export default {
  ten: 'Tổng quan',
  tab: [
    {
      ma: 'chinh',
      ten: 'Tổng quan',
      tenDt: 'Tổng quan',
      nap: () => import('./chinh.js'),
      can: null,
    },
  ],
};
