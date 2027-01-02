// Trang Nhạc và loa: Nghe nhạc, Danh sách, Loa. Báo thức, Giọng đọc thêm vào đây khi máy chủ có mã.
import { napNhac } from './chung.js';

const khiCo = (xet) => async () => {
  try {
    return !!xet(await napNhac());
  } catch {
    return true;
  }
};

export default {
  ten: 'Nhạc và loa',
  tab: [
    { ma: 'nghe', ten: 'Nghe nhạc', nap: () => import('./nghe.js'),
      can: khiCo(({ xem, dieuKhien }) => xem && dieuKhien) },
    { ma: 'danh-sach', ten: 'Danh sách', nap: () => import('./danh-sach.js'),
      can: khiCo(({ xem, dieuKhien }) => xem && dieuKhien) },
    { ma: 'loa', ten: 'Loa', nap: () => import('./loa.js') },
  ],
};
