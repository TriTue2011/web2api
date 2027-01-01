// Các tab của trang Kênh. Quyền vào trang do vỏ quản trị kiểm tra.
export default {
  ten: 'Kênh',
  tab: [
    {
      ma: 'kenh',
      ten: 'Kênh',
      tenDt: 'Kênh',
      nap: () => import('./kenh.js'),
      can: null,
    },
    {
      ma: 'quyen',
      ten: 'Quyền',
      tenDt: 'Quyền',
      nap: () => import('./quyen.js'),
      can: null,
    },
    {
      ma: 'thong-bao',
      ten: 'Thông báo',
      tenDt: 'Thông báo',
      nap: () => import('./thong-bao.js'),
      can: null,
    },
  ],
};
