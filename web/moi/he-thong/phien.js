// Phiên đăng nhập web hiện tại và thông tin phiên của module.
import {
  h, toast, oXo,
} from '../bo-phan.js';

import {
  K, taoTab, goi, loi, kiemDanhSach, danhSach,
  nut, cot, hang, chuPhu, dongThongTin, ngayGio,
  noiChu, hangCoMenu,
} from './chung2.js';

function tenTrangThai(giaTri) {
  switch (giaTri) {
    case 'can_dang_nhap':
      return 'Cần đăng nhập';

    case 'chua_ro':
    case null:
    case undefined:
    case '':
      return 'Chưa rõ tình trạng';

    default:
      return typeof giaTri === 'string'
        ? giaTri.replaceAll('_', ' ')
        : 'Chưa rõ tình trạng';
  }
}

function tenTaiKhoan(p) {
  return typeof p.tai_khoan === 'string' && p.tai_khoan.trim()
    ? p.tai_khoan
    : 'Không có tên tài khoản';
}

function maHopLe(ma) {
  return typeof ma === 'string' && ma !== '' && ma !== '.' && ma !== '..';
}

function thoiDiem(giaTri) {
  if (typeof giaTri !== 'string' || !giaTri.trim()) return '';
  if (!Number.isFinite(Date.parse(giaTri))) return '';

  return ngayGio(giaTri);
}

function chiTietPhien(p) {
  const than = cot(
    dongThongTin('Module', p.module),
    dongThongTin('Tình trạng', tenTrangThai(p.trang_thai)),
    dongThongTin('Đã lưu', thoiDiem(p.luc_luu)),
    dongThongTin('Lần kiểm gần nhất', thoiDiem(p.luc_kiem)),
    dongThongTin('Hết hạn', thoiDiem(p.het_han)),
    Number.isInteger(p.so_lan_loi) && p.so_lan_loi >= 0
      ? dongThongTin('Số lần lỗi', p.so_lan_loi)
      : null,
    chuPhu('Đây là thông tin đã lưu. Máy chủ chưa kiểm tra phiên với dịch vụ.'),
  );

  than.classList.add('ht-chi-tiet-phien');

  return than;
}

function phanPhienWeb(tab) {
  const loiWeb = h('div', {
    class: 'ht-loi-gui',
    role: 'alert',
  });

  const dangXuat = nut('Đăng xuất', async () => {
    if (!tab.con()) return;

    loiWeb.replaceChildren();

    try {
      const dongY = await tab.xacNhan({
        ten: 'Đăng xuất phiên hiện tại?',
        chu: 'Bạn sẽ phải đăng nhập lại trên trình duyệt này. Các phiên xem màn hình liên quan cũng sẽ bị thu hồi.',
        nut: 'Đăng xuất',
        nguyHiem: true,
      });

      if (!dongY || !tab.con()) return;

      await K.dangXuat();
    } catch (e) {
      if (!tab.con()) return;

      loiWeb.textContent = e?.message
        || 'Không đăng xuất được. Hãy thử lại.';
    }
  }, 'nut-nguy', {}, 'ht-dang-xuat-hien-tai');

  tab.themPhan(h('section', { class: 'the ht-phan' },
    h('div', { class: 'ht-dau' },
      h('h2', {}, 'Phiên hiện tại'),
      dangXuat,
    ),
    chuPhu('Bạn đang đăng nhập trên trình duyệt này.'),
    loiWeb,
  ));
}

function phanPhienModule(tab) {
  let tatCa = [];
  let hopDangMo = null;
  let giaTriLoc = 'tat-ca';
  let tai;
  const dangXoa = new Set();

  const dem = h('span', {
    class: 'ht-dem chu-phu',
  });

  const boLoc = oXo({
    nhan: 'Tình trạng',
    muc: [
      { gt: 'tat-ca', chu: 'Tất cả' },
      { gt: 'can-dang-nhap', chu: 'Cần đăng nhập' },
      { gt: 'con-lai', chu: 'Các phiên khác' },
    ],
    gt: giaTriLoc,
    doi: (gt) => {
      giaTriLoc = gt;
      ds.locLai();
    },
  });

  const oLoc = boLoc.matches?.('select')
    ? boLoc
    : boLoc.querySelector('select');

  if (oLoc) {
    oLoc.setAttribute('data-bo-loc', 'ht-phien-module');
  }

  function phuHop(p) {
    const gt = oLoc?.value || giaTriLoc;

    if (gt === 'can-dang-nhap') {
      return p.trang_thai === 'can_dang_nhap';
    }

    if (gt === 'con-lai') {
      return p.trang_thai !== 'can_dang_nhap';
    }

    return true;
  }

  function dongPhien(p) {
    const ten = tenTaiKhoan(p);
    const han = thoiDiem(p.het_han);

    return hangCoMenu({
      ten,
      phu: noiChu(
        p.module,
        tenTrangThai(p.trang_thai),
        han ? `Hết hạn ${han}` : '',
      ),
      nhan: `Xem phiên ${ten} của ${p.module}`,
      bam: (e, mo) => moChiTiet(p, mo),
    });
  }

  const ds = danhSach({
    ma: 'ht-phien-module',
    ten: 'tài khoản hoặc module',
    khoa: (p) => p.maDong,
    tim: (p) => noiChu(
      tenTaiKhoan(p),
      p.module,
      tenTrangThai(p.trang_thai),
    ),
    loc: phuHop,
    dau: boLoc,
    rong: 'Chưa có phiên tài khoản nào được lưu.',
    ve: dongPhien,
  });

  ds.dsEl.setAttribute('aria-label', 'Phiên tài khoản đã lưu');

  const than = cot(
    chuPhu('Đây là các phiên module lưu trên máy, không phải các thiết bị đăng nhập web.'),
    ds.goc,
  );

  function moChiTiet(p, nutMo) {
    if (!tab.con()) return;

    const muc = tatCa.find((m) => m.maDong === p.maDong);

    if (!muc || hopDangMo?.hop?.dangHien()) return;

    const ten = tenTaiKhoan(muc);
    const loiGui = h('div', {
      class: 'ht-loi-gui',
      role: 'alert',
    });
    const noiDung = cot(chiTietPhien(muc), loiGui);

    let hop;
    let daDong = false;
    const dangMo = {
      hop: null,
      maDong: muc.maDong,
      dauVet: JSON.stringify(muc),
      noiDung,
      loiGui,
    };

    const dong = nut('Đóng', () => hop?.dong());
    const chan = hang(dong);

    function conHien() {
      return tab.con()
        && !daDong
        && hopDangMo === dangMo
        && hop?.dangHien();
    }

    async function xoaPhien() {
      if (!conHien() || dangXoa.has(muc.maDong)) return;

      loiGui.replaceChildren();

      try {
        const dongY = await tab.xacNhan({
          ten: `Xoá phiên của ${ten}?`,
          chu: `Sẽ xoá tệp phiên của tài khoản ${ten} trong module ${muc.module} trên máy này. Không thể hoàn tác. Việc này không xác nhận đã đăng xuất khỏi dịch vụ.`,
          nut: 'Xoá phiên',
          nguyHiem: true,
        });

        if (!dongY || !conHien()) return;

        if (!tatCa.some((m) => m.maDong === muc.maDong)) return;
        if (dangXoa.has(muc.maDong)) return;

        dangXoa.add(muc.maDong);

        const duong = 'api/phien/'
          + encodeURIComponent(muc.module)
          + '/'
          + encodeURIComponent(muc.tai_khoan);

        const j = await goi(duong, 'DELETE');

        if (!tab.con()) return;

        if (j?.ok !== true) {
          throw loi('Máy chủ chưa xác nhận đã xoá phiên.');
        }

        const dangXem = conHien();

        tatCa = tatCa.filter((m) => m.maDong !== muc.maDong);
        dem.textContent = `${tatCa.length} phiên`;
        ds.bo(muc.maDong);

        if (dangXem) hop.dong();

        toast(`Đã xoá phiên của ${ten}.`);

        await tai();
      } catch (e) {
        if (!tab.con()) return;

        const chu = e?.ma === 404 || e?.code === 404 || e?.status === 404
          ? 'Không tìm thấy phiên này. Hãy mở lại danh sách.'
          : e?.message || 'Không xoá được phiên. Hãy thử lại.';

        if (conHien()) {
          loiGui.textContent = chu;
        } else if (!hopDangMo?.hop?.dangHien()) {
          toast(chu);
        }
      } finally {
        dangXoa.delete(muc.maDong);
      }
    }

    if (maHopLe(muc.module) && maHopLe(muc.tai_khoan)) {
      if (dangXoa.has(muc.maDong)) {
        noiDung.append(chuPhu('Đang chờ kết quả xoá phiên.'));
      } else {
        chan.append(nut('Xoá phiên', xoaPhien, 'nut-nguy'));
      }
    }

    // Tên tài khoản trong nội dung tệp không phải mã đường dẫn.
    // Không dùng tên hiển thị để xoá hay kiểm tra một tệp phiên.
    hop = tab.moHop({
      ten,
      than: noiDung,
      chan,
    });

    if (!hop) return;

    dangMo.hop = hop;
    hopDangMo = dangMo;

    hop.khiRa(() => {
      daDong = true;

      if (hopDangMo === dangMo) {
        hopDangMo = null;
      }

      if (tab.con() && nutMo?.isConnected
        && !document.querySelector('dialog[open]')) {
        nutMo.focus({ preventScroll: true });
      }
    });
  }

  function capNhatHop() {
    const dangMo = hopDangMo;

    if (!dangMo?.hop?.dangHien()) return;

    const muc = tatCa.find((m) => m.maDong === dangMo.maDong);

    if (!muc) {
      dangMo.hop.dong();

      if (tab.con()) {
        toast('Phiên này không còn trong danh sách.');
      }

      return;
    }

    const dauVet = JSON.stringify(muc);

    if (dauVet !== dangMo.dauVet) {
      dangMo.dauVet = dauVet;
      dangMo.noiDung.replaceChildren(chiTietPhien(muc), dangMo.loiGui);
    }
  }

  const lamMoi = nut('Làm mới', () => tai(), '', {
    'data-ht-tu-cho': '',
  });

  tai = tab.phan('Phiên tài khoản của module', async () => {
    const j = await goi('api/phien');
    const mang = kiemDanhSach(j?.phien);

    const soLan = new Map();

    return mang.map((p) => {
      if (!p || typeof p !== 'object'
        || typeof p.module !== 'string') {
        throw loi('Không đọc được thông tin của một số phiên.');
      }

      // Mã này chỉ phân biệt các dòng trên màn hình.
      // Không gửi mã dòng hoặc tên tài khoản làm mã tệp lên máy chủ.
      const khoa = JSON.stringify([
        p.module,
        typeof p.tai_khoan === 'string' ? p.tai_khoan : null,
      ]);

      const lan = soLan.get(khoa) || 0;

      soLan.set(khoa, lan + 1);

      return {
        maDong: `${khoa}:${lan}`,
        module: p.module,
        tai_khoan: typeof p.tai_khoan === 'string'
          ? p.tai_khoan
          : null,
        luc_luu: typeof p.luc_luu === 'string' ? p.luc_luu : null,
        luc_kiem: typeof p.luc_kiem === 'string' ? p.luc_kiem : null,
        het_han: typeof p.het_han === 'string' ? p.het_han : null,
        trang_thai: typeof p.trang_thai === 'string'
          ? p.trang_thai
          : null,
        so_lan_loi: Number.isInteger(p.so_lan_loi)
          ? p.so_lan_loi
          : null,
      };
    });
  }, (moi) => {
    tatCa = moi;

    dem.textContent = `${moi.length} phiên`;

    ds.dat(moi);
    capNhatHop();

    return than;
  }, dem, lamMoi);

  tab.khiDon(() => {
    hopDangMo = null;
    tatCa = [];
    dangXoa.clear();
  });
}

export function ve(cho, nguCanh) {
  const tab = taoTab(cho, nguCanh);

  phanPhienWeb(tab);
  phanPhienModule(tab);

  return tab.don;
}
