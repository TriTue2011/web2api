// Trang Đời sống: Lịch và nhắc việc, Chi tiêu, Tin tức và thời tiết, Học tập.
// Tab chỉ hiện khi mô-đun chứa nó đã cài; danh sách chưa đọc được thì vẫn hiện để trong tab còn báo lỗi và thử lại.
import { napDoiSong, tim, timDu } from './chung.js';

const khiCo = (xet) => async () => {
  try {
    return !!xet((await napDoiSong()).congCu);
  } catch {
    return true;
  }
};

export default {
  ten: 'Đời sống',
  tab: [
    { ma: 'lich', ten: 'Lịch và nhắc việc', nap: () => import('./lich.js'),
      can: khiCo((ds) => tim(ds, 'su_kien_sap_toi') || timDu(ds, ['them', 'xong', 'xem'])) },
    { ma: 'chi-tieu', ten: 'Chi tiêu', nap: () => import('./chi-tieu.js'),
      can: khiCo((ds) => tim(ds, 'xem_ngan_sach')) },
    { ma: 'tin-tuc', ten: 'Tin tức và thời tiết', nap: () => import('./tin-tuc.js') },
    { ma: 'hoc-tap', ten: 'Học tập', nap: () => import('./hoc-tap.js'),
      can: khiCo((ds) => timDu(ds, ['ra_de', 'cham_de']) || timDu(ds, ['luu_de', 'liet_ke_de'])) },
  ],
};
