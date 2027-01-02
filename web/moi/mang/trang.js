// Trang Mạng nhận diện tab từ danh mục thực thể.
import { h, cho, baoLoi, trong, mo404 } from '../bo-phan.js';
import {
  nhanDien, daDocDanhMuc, coTab, loiNhanDien,
  theoDoiDanhMuc, nut,
} from './chung.js';

const danhMuc = [
  {
    ma: 'may',
    ten: 'Máy trong mạng',
    tenDt: 'Máy trong mạng',
    nap: () => import('./may.js'),
    can: () => coTab('may'),
  },
  {
    ma: 'duong',
    ten: 'Đường mạng',
    tenDt: 'Đường mạng',
    nap: () => import('./duong.js'),
    can: () => coTab('duong'),
  },
  {
    ma: 'chan',
    ten: 'Chặn quảng cáo',
    tenDt: 'Chặn quảng cáo',
    nap: () => import('./chan.js'),
    can: () => coTab('chan'),
  },
];

// Điều kiện của trang dựa trên thực thể thật.
// Không chuyển hàm kiểm tra thực thể thành mã tính năng của vỏ.
const tabNghiepVu = danhMuc.map((muc) => ({
  ma: muc.ma,
  ten: muc.ten,
  tenDt: muc.tenDt,
  nap: muc.nap,
}));

function layTab() {
  return tabNghiepVu.filter((muc, i) => danhMuc[i].can());
}

const trangTrong = {
  ma: 'mang',
  ten: 'Mạng',
  tenDt: 'Mạng',
  nap: async () => ({ ve: veTrangTrong }),
};

const trang = {
  ten: 'Mạng',
  tab: [],
};

// Giữ nguyên mảng đã giao cho vỏ.
// Khi nguồn đọc lại thành công, không giữ mãi danh sách tab cũ.
function dongBoTab() {
  const ds = layTab();
  const moi = ds.length ? ds : [trangTrong];

  const giong = trang.tab.length === moi.length
    && trang.tab.every((muc, i) => muc.ma === moi[i].ma);

  if (!giong) {
    trang.tab.splice(0, trang.tab.length, ...moi);
  }

  return ds;
}

let daMoTrangTrong = false;

// Vùng báo lỗi không phải là một tab nghiệp vụ.
// Không dựng dữ liệu thay thế khi máy chủ chưa trả thực thể.
function veTrangTrong(noi, nguCanh) {
  let daHuy = false;
  let dangDoc = false;
  let luotDoc = 0;
  let donTab = null;

  const goc = h('div', { class: 'mg-trang' });
  noi.replaceChildren(goc);

  function con(luot) {
    return !daHuy
      && !nguCanh?.tinHieuHuy?.huy
      && luot === luotDoc;
  }

  function hienTrong() {
    goc.replaceChildren(trong('Chưa có gì ở đây'));
  }

  function hienLoi(e) {
    if (!e || mo404(e)) {
      hienTrong();
      return;
    }

    goc.replaceChildren(baoLoi(e, thuLai));
  }

  function dung(luot) {
    if (!con(luot) || !dangDoc) return;

    luotDoc++;
    dangDoc = false;

    goc.replaceChildren(trong(
      'Đã dừng chờ đọc dữ liệu.',
      nut('Đọc lại', thuLai),
    ));
  }

  async function moTab(ds, luot) {
    if (!con(luot)) return;

    const hienTai = window.location.hash.split('?')[0];
    const maCu = hienTai.split('/')[2];

    const dich = ds.find((muc) => muc.ma === maCu) || ds[0];

    if (!dich) {
      hienTrong();
      return;
    }

    const duong = `#/mang/${dich.ma}`;

    if (hienTai === '#/mang' || hienTai.startsWith('#/mang/')) {
      // Để vỏ dựng lại hàng tab và ô chọn trên điện thoại.
      // Không thêm một bước thừa vào lịch sử trình duyệt.
      window.location.replace(
        hienTai === duong ? '#/mang' : duong,
      );
      return;
    }

    const moDun = await dich.nap();
    if (!con(luot)) return;

    const don = await moDun.ve(noi, nguCanh);

    if (!con(luot)) {
      if (typeof don === 'function') don();
      return;
    }

    donTab = typeof don === 'function' ? don : null;
  }

  async function thuLai() {
    if (daHuy || dangDoc || nguCanh?.tinHieuHuy?.huy) return;

    const luot = ++luotDoc;
    dangDoc = true;

    goc.replaceChildren(
      h('div', { class: 'mg-dang-tai' },
        cho('Đang đọc thiết bị…'),
        nut('Dừng', () => dung(luot))),
    );

    try {
      await nhanDien();

      if (!con(luot)) return;

      const ds = dongBoTab();

      if (ds.length) {
        await moTab(ds, luot);
        return;
      }

      const loi = loiNhanDien();

      if (loi) hienLoi(loi);
      else hienTrong();
    } catch (e) {
      if (!con(luot)) return;

      if (goc.parentElement !== noi) {
        noi.replaceChildren(goc);
      }

      hienLoi(e);
    } finally {
      if (con(luot)) dangDoc = false;
    }
  }

  const ds = dongBoTab();
  const loi = loiNhanDien();

  if (ds.length) {
    const luot = ++luotDoc;

    void moTab(ds, luot).catch((e) => {
      if (con(luot)) hienLoi(e);
    });
  } else if (!daDocDanhMuc() || daMoTrangTrong) {
    // Mô đun được trình duyệt giữ lại khi chuyển trang.
    // Lần mở sau phải kiểm tra lại nếu lần trước chưa có dữ liệu.
    void thuLai();
  } else if (loi) {
    hienLoi(loi);
  } else {
    hienTrong();
  }

  daMoTrangTrong = true;

  return () => {
    if (daHuy) return;

    daHuy = true;
    luotDoc++;
    dangDoc = false;

    const don = donTab;
    donTab = null;

    if (typeof don === 'function') {
      try {
        don();
      } catch {
        // Vùng nội dung đã đóng.
      }
    }
  };
}

// Danh sách tab thuộc mô đun trang, không thuộc một tab đang mở.
// Chỉ đăng ký một lần trong suốt thời gian trang được nạp.
theoDoiDanhMuc(dongBoTab);

// Hoàn tất nhận diện trước khi vỏ chọn tab đầu tiên.
// Nếu mô đun được nạp sớm, vùng nội dung sẽ đọc khi được mở.
if (typeof window.Khung?.goi === 'function') {
  await nhanDien();
}

dongBoTab();

export default trang;
