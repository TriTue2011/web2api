// Trang Trợ lý và Studio: sáu tab, nạp lười từng tab.
export default {
  ten: 'Trợ lý và Studio',
  tab: [
    { ma: 'tro-chuyen', ten: 'Trò chuyện', tenDt: 'Trò chuyện', nap: () => import('./tro-chuyen.js') },
    { ma: 'anh', ten: 'Ảnh', tenDt: 'Tạo ảnh', nap: () => import('./anh.js') },
    { ma: 'video', ten: 'Video', tenDt: 'Tạo video', nap: () => import('./video.js') },
    { ma: 'nhac', ten: 'Nhạc', tenDt: 'Tạo nhạc', nap: () => import('./nhac.js') },
    { ma: 'tai-lieu', ten: 'Tài liệu', tenDt: 'Tài liệu', nap: () => import('./tai-lieu.js') },
    { ma: 'thu-vien', ten: 'Thư viện', tenDt: 'Thư viện', nap: () => import('./thu-vien.js') },
  ],
};
