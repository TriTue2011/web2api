// Trang Nhà: Theo phòng. Tự động, Nếp nhà, Điện nước, Nhật ký, Bộ tích hợp thêm vào đây khi máy chủ có mã.
export default {
  ten: 'Nhà',
  tab: [
    { ma: 'theo-phong', ten: 'Theo phòng', tenDt: 'Theo phòng', nap: () => import('./theo-phong.js') },
  ],
};
