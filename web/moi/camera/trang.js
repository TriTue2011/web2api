// Trang Camera: Trực tiếp, Sự kiện. Xem lại, Người và xe quen thêm vào đây khi máy chủ có mã.
export default {
  ten: 'Camera',
  tab: [
    { ma: 'truc-tiep', ten: 'Trực tiếp', nap: () => import('./truc-tiep.js') },
    { ma: 'su-kien', ten: 'Sự kiện', nap: () => import('./su-kien.js') },
  ],
};
