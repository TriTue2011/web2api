// Quản lý người dùng web và khoá API của khách.
import {
  h, toast, oTich, oXo, trong,
} from '../bo-phan.js';

import {
  taoTab, voiTaiKhoan, taiQuyen, goi, loi, maDuong, kiemDanhSach,
  danhSach, nut, nutCanQuyen, cot, chuPhu, truong, matKhau,
  bieuMau, hienBiMat, hienKhoa, dongThongTin, noiChu, ngayGio,
  chuQuyen, chonQuyen, quyenDaCai, moduleDichVu,
  hangCoMenu, dongKhoa, chiTietKhoa, voiKhoa, giuHopMotLan,
} from './chung2.js';

const DUONG_NGUOI = 'api/nguoi-dung';
const DUONG_KHOA = 'api/khoa-khach';

function tenNguoi(u) {
  return u.ten_dang_nhap || u.id;
}

function tenVai(vai) {
  if (vai === 'admin') return 'Quản trị viên';
  if (vai === 'user') return 'Người dùng';

  return vai || '';
}

// Chỉ tạo mật khẩu khi người quản trị để trống ô nhập.
function taoMatKhau() {
  const duLieu = new Uint8Array(24);

  try {
    crypto.getRandomValues(duLieu);

    return btoa(String.fromCharCode(...duLieu))
      .replaceAll('+', '-')
      .replaceAll('/', '_')
      .replaceAll('=', '');
  } finally {
    duLieu.fill(0);
  }
}

function themNguoi(tab, tai) {
  if (!tab.con() || !tab.tinhNang) return;

  const ten = h('input', {
    type: 'text',
    name: 'username',
    autocomplete: 'username',
    autocapitalize: 'none',
    spellcheck: 'false',
  });

  const mk = matKhau({
    name: 'new-password',
    autocomplete: 'new-password',
  });

  const quyen = chonQuyen({
    ten: 'Quyền tối đa',
    ds: quyenDaCai(tab.tinhNang),
    daChon: ['chat'],
    tinhNang: tab.tinhNang,
  });

  const vungQuyen = cot(
    quyen.goc,
    chuPhu('Người dùng chỉ tạo được khoá trong các quyền này.'),
  );

  let vai = 'user';

  const chonVai = oXo({
    nhan: 'Vai trò',
    muc: [
      { gt: 'user', chu: 'Người dùng' },
      { gt: 'admin', chu: 'Quản trị viên' },
    ],
    gt: vai,
    doi: (v) => {
      vai = v;
      vungQuyen.hidden = vai === 'admin';
    },
  });

  bieuMau(tab, {
    ten: 'Thêm người dùng',
    nhan: 'Tạo tài khoản',
    maLenh: 'ht-tao-nguoi-dung',
    motLan: true,
    than: [
      truong('Tên đăng nhập', ten, 'Để trống để máy chủ tự đặt tên.'),
      truong('Mật khẩu', mk, 'Từ 12 ký tự. Để trống để tự tạo.'),
      chonVai,
      vungQuyen,
    ],
    gui: async (p, con) => {
      const tenNhap = ten.value.trim();
      const vaiChon = vai;

      const quyenChon = vaiChon === 'admin'
        ? ['*']
        : quyen.lay();

      if (!quyenChon.length) {
        throw loi('Hãy chọn ít nhất một quyền.');
      }

      if (mk.value && [...mk.value].length < 12) {
        throw loi('Mật khẩu cần ít nhất 12 ký tự.');
      }

      if (vaiChon === 'admin') {
        const dongY = await tab.xacNhan({
          ten: 'Tạo quản trị viên?',
          chu: tenNhap
            ? `Tài khoản «${tenNhap}» sẽ được quản trị hệ thống.`
            : 'Tài khoản mới sẽ được quản trị hệ thống.',
          nut: 'Tạo quản trị viên',
          nguyHiem: true,
        });

        if (!dongY || !con()) return;
      }

      let matKhauMoi = mk.value || taoMatKhau();

      const json = {
        vai: vaiChon,
        ten_dang_nhap: tenNhap || null,
        mat_khau: matKhauMoi,
        pham_vi_toi_da: quyenChon,
      };

      try {
        const j = await goi(DUONG_NGUOI, 'POST', json);

        if (!tab.con()) return;

        if (!j?.nguoi_dung) {
          throw loi('Chưa nhận được thông tin tài khoản vừa tạo.');
        }

        const tenMoi = j.ten_dang_nhap || j.nguoi_dung.ten_dang_nhap
          || tenNhap || j.nguoi_dung.id;

        const vaiMoi = tenVai(j.nguoi_dung.vai || vaiChon);

        if (p.dangHien()) p.dong();

        if (!tab.con()) return;

        hienBiMat(tab, {
          ten: 'Tài khoản vừa tạo',
          giaTri: matKhauMoi,
          phu: 'Hãy chép mật khẩu ngay. Đóng hộp là không xem lại ở đây được.',
          truoc: cot(
            dongThongTin('Tên đăng nhập', tenMoi),
            dongThongTin('Vai trò', vaiMoi),
            h('strong', {}, 'Mật khẩu'),
          ),
          cauHinh: (v) => [
            `Tên đăng nhập: ${tenMoi}`,
            `Mật khẩu: ${v}`,
            `Vai trò: ${vaiMoi}`,
          ].join('\n'),
        });

        toast('Đã tạo tài khoản.');
        void tai();
      } finally {
        json.mat_khau = '';
        matKhauMoi = '';
      }
    },
  });
}

function moNguoi(tab, u, tai, ds, nutTao) {
  const ten = tenNguoi(u);
  const duong = `${DUONG_NGUOI}/${maDuong(u.id)}`;
  const maLenh = `ht-nguoi-dung:${u.id}`;

  let p;
  let than;

  async function sua(json, thongBao) {
    await goi(duong, 'PATCH', json);

    if (!tab.con()) return;

    if (p.dangHien()) p.dong();

    toast(thongBao);
    await tai();
  }

  async function doiTrangThai(bat) {
    return voiKhoa(maLenh, async () => {
      if (!bat) {
        const dongY = await tab.xacNhan({
          ten: 'Khoá tài khoản?',
          chu: `Khoá tài khoản «${ten}»? Người này sẽ không đăng nhập được.`,
          nut: 'Khoá tài khoản',
          nguyHiem: true,
        });

        if (!dongY || !p.dangHien()) {
          throw new DOMException('Đã huỷ.', 'AbortError');
        }
      }

      if (!tab.con() || !p.dangHien()) return;

      await sua({ bat }, bat ? 'Đã mở khoá tài khoản.' : 'Đã khoá tài khoản.');
    });
  }

  async function doiVai() {
    const vaiMoi = u.vai === 'admin' ? 'user' : 'admin';

    const dongY = await tab.xacNhan({
      ten: 'Đổi vai trò?',
      chu: `Đổi «${ten}» thành ${tenVai(vaiMoi).toLocaleLowerCase('vi-VN')}?`,
      nut: 'Đổi vai trò',
      nguyHiem: true,
    });

    if (!dongY || !p.dangHien()) return;

    await sua({ vai: vaiMoi }, 'Đã đổi vai trò.');
  }

  async function datLai() {
    const dongY = await tab.xacNhan({
      ten: 'Đặt lại mật khẩu?',
      chu: `Thay mật khẩu của «${ten}»? Người này sẽ phải dùng mật khẩu mới.`,
      nut: 'Đặt lại',
      nguyHiem: true,
    });

    if (!dongY || !p.dangHien() || !tab.con()) return;

    const boGiu = giuHopMotLan(tab, p, than);

    let j;
    let moi = '';

    try {
      j = await goi(`${duong}/dat-lai-mat-khau`, 'POST');

      if (!tab.con()) return;

      if (typeof j?.mat_khau_moi !== 'string' || !j.mat_khau_moi) {
        throw loi('Máy chủ không trả về mật khẩu mới.');
      }

      moi = j.mat_khau_moi;
      j.mat_khau_moi = '';

      boGiu();

      if (p.dangHien()) p.dong();

      if (!tab.con()) return;

      hienBiMat(tab, {
        ten: 'Mật khẩu mới',
        giaTri: moi,
        truoc: dongThongTin('Tài khoản', ten),
        cauHinh: (v) => [
          `Tài khoản: ${ten}`,
          `Mật khẩu mới: ${v}`,
        ].join('\n'),
      });

      toast('Đã đặt lại mật khẩu.');
      void tai();
    } finally {
      boGiu();

      if (j && typeof j === 'object') {
        j.mat_khau_moi = '';
      }

      moi = '';
    }
  }

  async function tatHaiLop() {
    const dongY = await tab.xacNhan({
      ten: 'Tắt xác thực hai lớp?',
      chu: `Tắt lớp bảo vệ thứ hai của tài khoản «${ten}»?`,
      nut: 'Tắt hai lớp',
      nguyHiem: true,
    });

    if (!dongY || !p.dangHien()) return;

    await goi(`${duong}/tat-2fa`, 'POST');

    if (!tab.con()) return;

    if (p.dangHien()) p.dong();

    toast('Đã tắt xác thực hai lớp.');
    await tai();
  }

  async function xoa() {
    const dongY = await tab.xacNhan({
      ten: 'Xoá người dùng?',
      chu: `Xoá tài khoản «${ten}» khỏi hệ thống?`,
      nut: 'Xoá tài khoản',
      nguyHiem: true,
    });

    if (!dongY || !p.dangHien()) return;

    await goi(duong, 'DELETE');

    if (!tab.con()) return;

    const dangXem = p.dangHien();

    if (dangXem) p.dong();

    ds.bo(u.id, nutTao, dangXem);

    toast('Đã xoá tài khoản.');
    await tai();
  }

  const thongTin = cot(
    dongThongTin('Tên đăng nhập', ten),
    dongThongTin('Mã người dùng', u.id),
    dongThongTin('Vai trò', tenVai(u.vai)),
    dongThongTin('Ngày tạo', ngayGio(u.tao_luc)),
    typeof u.bat_2fa === 'boolean'
      ? dongThongTin('Xác thực hai lớp', u.bat_2fa ? 'Đang bật' : 'Đã tắt')
      : null,
    u.vai !== 'admin' && Array.isArray(u.pham_vi_toi_da)
      ? dongThongTin('Quyền tối đa',
        chuQuyen(u.pham_vi_toi_da, tab.tinhNang) || 'Không có')
      : null,
  );

  thongTin.classList.add('ht-chi-tiet');

  than = cot(
    thongTin,
    typeof u.bat === 'boolean' ? oTich({
      nhan: 'Cho phép đăng nhập',
      gt: u.bat,
      doi: doiTrangThai,
    }) : null,
    h('div', { class: 'ht-menu' },
      ['admin', 'user'].includes(u.vai)
        ? nut(u.vai === 'admin'
          ? 'Đổi thành người dùng'
          : 'Đổi thành quản trị viên', doiVai, '', {}, maLenh)
        : null,
      nut('Đặt lại mật khẩu', datLai, '', {}, maLenh),
      u.bat_2fa === true
        ? nut('Tắt xác thực hai lớp', tatHaiLop, 'nut-nguy', {}, maLenh)
        : null,
      nut('Xoá tài khoản', xoa, 'nut-nguy', {}, maLenh)),
  );

  p = tab.moHop({
    ten: 'Quản lý người dùng',
    than,
  });
}

function phanNguoiDung(tab) {
  let tai;

  const tao = nutCanQuyen(tab, 'Thêm người dùng',
    () => themNguoi(tab, tai), 'nut-chinh', {
      'data-bam': 'tao',
    });

  const so = h('span', { class: 'ht-dem chu-phu' });

  const ds = danhSach({
    ma: 'ht-nguoi-dung',
    ten: 'người dùng',
    khoa: (u) => u.id,
    tim: (u) => noiChu(
      u.id,
      tenNguoi(u),
      tenVai(u.vai),
      chuQuyen(u.pham_vi_toi_da, tab.tinhNang),
    ),
    rong: 'Chưa có người dùng. Hãy thêm tài khoản đầu tiên.',
    ve: (u) => hangCoMenu({
      ten: tenNguoi(u),
      phu: noiChu(
        tenVai(u.vai),
        u.bat === false ? 'Đã khoá' : u.bat === true ? 'Đang bật' : '',
        u.bat_2fa === true ? 'Có hai lớp' : '',
      ),
      nhan: `Quản lý tài khoản ${tenNguoi(u)}`,
      bam: () => moNguoi(tab, u, tai, ds, tao),
    }),
  });

  tai = tab.phan('Người dùng web', async () => {
    const j = await goi(DUONG_NGUOI);
    const nguoi = kiemDanhSach(j?.nguoi_dung);

    return nguoi.map((u) => ({
      id: u.id,
      ten_dang_nhap: u.ten_dang_nhap,
      vai: u.vai,
      bat: u.bat,
      bat_2fa: u.bat_2fa,
      tao_luc: u.tao_luc,
      pham_vi_toi_da: u.pham_vi_toi_da,
    }));
  }, (moi) => {
    so.textContent = `${moi.length} tài khoản`;

    return ds.dat(moi);
  }, so, tao);

  return tai;
}

function gioDiaPhuong(iso) {
  if (!iso) return '';

  const d = new Date(iso);

  if (!Number.isFinite(d.getTime())) return '';

  const bu = d.getTimezoneOffset() * 60000;

  return new Date(d.getTime() - bu).toISOString().slice(0, 16);
}

function docHan(o, taoMoi) {
  if (o.validity.badInput) {
    throw loi('Hãy nhập đủ ngày và giờ hết hạn.');
  }

  if (!o.value) return null;

  const d = new Date(o.value);

  if (!Number.isFinite(d.getTime())) {
    throw loi('Hãy kiểm tra lại ngày và giờ hết hạn.');
  }

  if (taoMoi && d.getTime() <= Date.now()) {
    throw loi('Hạn của khoá mới phải ở tương lai.');
  }

  return d.toISOString();
}

function laKhoaDichVu(k) {
  return Array.isArray(k?.pham_vi)
    && k.pham_vi.length > 0
    && k.pham_vi.every((v) =>
      typeof v === 'string' && v.startsWith('tich_hop@'));
}

function maLenhKhoa(k) {
  return k ? `ht-khoa-khach:${k.id}` : 'ht-tao-khoa-khach';
}

// Lấy bí mật đúng một lần rồi xoá khỏi đối tượng phản hồi.
// Không đưa bí mật vào danh sách hay thuộc tính của phần tử.
function nhanKhoaMoi(tab, j, {
  p, cha, ten, dichVu, them, thongBao, tai,
}) {
  let biMat = '';

  try {
    if (!tab.con()) return;

    if (j?.ok !== true || typeof j.khoa?.khoa !== 'string'
      || !j.khoa.khoa) {
      throw loi('Máy chủ không trả về khoá mới.');
    }

    biMat = j.khoa.khoa;
    delete j.khoa.khoa;

    if (p?.dangHien()) p.dong();
    if (cha?.dangHien()) cha.dong();

    if (!tab.con()) return;

    if (dichVu) {
      hienBiMat(tab, {
        ten,
        giaTri: biMat,
        truoc: cot(
          dongThongTin('Được dùng cho',
            chuQuyen(j.khoa.pham_vi, tab.tinhNang)),
          them,
        ),
      });
    } else {
      hienKhoa(tab, ten, biMat, j.khoa.pham_vi, them);
    }

    toast(thongBao);
    void tai();
  } finally {
    if (j?.khoa && typeof j.khoa === 'object') {
      delete j.khoa.khoa;
    }

    biMat = '';
  }
}

function suaKhoa(tab, tai, k = null, dichVu = false, cha = null) {
  if (!tab.con()) return;

  // Không dựng danh sách chọn từ dữ liệu tính năng chưa tải xong.
  if (!tab.tinhNang) {
    toast('Hãy chờ tải xong danh sách quyền.');
    return;
  }

  const taoMoi = !k;

  const nhan = h('input', {
    type: 'text',
    name: 'nhan',
    autocomplete: 'off',
    spellcheck: 'false',
  });

  nhan.value = k?.nhan || '';

  const han = h('input', {
    type: 'datetime-local',
    name: 'het_han',
  });

  const hanCu = gioDiaPhuong(k?.het_han);

  han.value = hanCu;

  const tinhNang = tab.tinhNang;

  const dsMa = dichVu
    ? moduleDichVu(tinhNang).map((m) => `tich_hop@${m.id}`)
    : quyenDaCai(tinhNang);

  const cu = Array.isArray(k?.pham_vi) ? [...k.pham_vi] : [];

  const quyen = chonQuyen({
    ten: dichVu ? 'Module được phép dùng' : 'Quyền truy cập',
    ds: dsMa,
    daChon: taoMoi ? (dichVu ? [] : ['chat']) : cu,
    tatCa: !dichVu,
    tinhNang,
  });

  const ten = taoMoi
    ? (dichVu ? 'Tạo khoá dịch vụ ngoài' : 'Tạo khoá khách')
    : 'Sửa khoá khách';

  bieuMau(tab, {
    ten,
    cha,
    maLenh: maLenhKhoa(k),
    motLan: taoMoi,
    nhan: taoMoi ? 'Tạo khoá' : 'Lưu thay đổi',
    than: [
      truong('Tên khoá', nhan, 'Dùng tên người hoặc ứng dụng để dễ nhận ra.'),
      quyen.goc,
      truong('Hết hạn lúc', han, 'Giờ địa phương. Để trống nếu không đặt hạn.'),
      dichVu ? chuPhu('Khoá này dùng cho các module được chọn.') : null,
    ],
    gui: async (p, con) => {
      const tenNhap = nhan.value.trim();
      const pv = quyen.lay();

      if (!pv.length) {
        throw loi(dichVu
          ? 'Hãy chọn ít nhất một module.'
          : 'Hãy chọn ít nhất một quyền.');
      }

      if (!taoMoi && [...tenNhap].length > 200) {
        throw loi('Tên khoá không được dài quá 200 ký tự.');
      }

      if (taoMoi) {
        const j = await goi(DUONG_KHOA, 'POST', {
          nhan: tenNhap || (dichVu ? 'Khoá dịch vụ ngoài' : 'Khoá khách'),
          pham_vi: pv,
          het_han: docHan(han, true),
        });

        nhanKhoaMoi(tab, j, {
          p,
          cha,
          ten: dichVu ? 'Khoá dịch vụ ngoài' : 'Khoá khách mới',
          dichVu,
          thongBao: 'Đã tạo khoá.',
          tai,
        });

        return;
      }

      const thayDoi = {};

      if (tenNhap !== (k.nhan || '')) {
        thayDoi.nhan = tenNhap;
      }

      if (han.value !== hanCu || han.validity.badInput) {
        thayDoi.het_han = docHan(han, false);
      }

      if (pv.length !== cu.length || pv.some((v) => !cu.includes(v))) {
        thayDoi.pham_vi = pv;
      }

      if (!Object.keys(thayDoi).length) {
        p.dong();
        toast('Không có thay đổi.');
        return;
      }

      await goi(`${DUONG_KHOA}/${maDuong(k.id)}`, 'PATCH', thayDoi);

      if (!tab.con()) return;

      if (con()) {
        p.dong();

        if (cha?.dangHien()) cha.dong();
      }

      toast('Đã lưu khoá khách.');
      await tai();
    },
  });
}

function xoayKhoa(tab, tai, k, cha) {
  const ten = k.nhan || k.id;

  const giay = h('input', {
    type: 'number',
    min: '0',
    max: '2592000',
    step: '1',
    inputmode: 'numeric',
    value: '604800',
  });

  bieuMau(tab, {
    ten: 'Xoay khoá',
    cha,
    maLenh: maLenhKhoa(k),
    motLan: true,
    nhan: 'Tạo khoá thay thế',
    nguyHiem: true,
    than: [
      dongThongTin('Khoá', ten),
      truong('Cho phép dùng khoá cũ thêm bao nhiêu giây?', giay,
        'Từ 0 đến 2.592.000 giây. Nhập 0 để ngừng dùng khoá cũ ngay.'),
      chuPhu('Chỉ giữ được một khoá cũ. Xoay tiếp sẽ thay khoá cũ trước đó.'),
    ],
    gui: async (p, con) => {
      const tg = giay.valueAsNumber;

      if (!Number.isInteger(tg) || tg < 0 || tg > 2592000) {
        throw loi('Hãy nhập số giây nguyên từ 0 đến 2.592.000.');
      }

      const dongY = await tab.xacNhan({
        ten: 'Thay khoá đang dùng?',
        chu: tg === 0
          ? `Khoá «${ten}» hiện tại sẽ ngừng dùng ngay.`
          : `Khoá «${ten}» hiện tại chỉ dùng thêm được ${tg.toLocaleString('vi-VN')} giây.`,
        nut: 'Xoay khoá',
        nguyHiem: true,
      });

      if (!dongY || !con()) return;

      const j = await goi(`${DUONG_KHOA}/${maDuong(k.id)}/xoay`, 'POST', {
        cu_giay: tg,
      });

      const hanCu = tg === 0
        ? chuPhu('Khoá cũ đã ngừng dùng.')
        : dongThongTin('Khoá cũ dùng đến', ngayGio(j?.khoa?.cu_het_han));

      const dichVu = laKhoaDichVu(j?.khoa);

      nhanKhoaMoi(tab, j, {
        p,
        cha,
        ten: dichVu ? 'Khoá dịch vụ mới' : 'Khoá thay thế',
        dichVu,
        them: hanCu,
        thongBao: 'Đã xoay khoá.',
        tai,
      });
    },
  });
}

function moKhoa(tab, k, tai, ds, nutTao) {
  const ten = k.nhan || k.id;
  const duong = `${DUONG_KHOA}/${maDuong(k.id)}`;
  const maLenh = maLenhKhoa(k);

  let p;

  async function batTat(bat) {
    return voiKhoa(maLenh, async () => {
      if (!bat) {
        const dongY = await tab.xacNhan({
          ten: 'Tắt khoá khách?',
          chu: `Các ứng dụng dùng khoá «${ten}» sẽ không gọi được bằng khoá này.`,
          nut: 'Tắt khoá',
          nguyHiem: true,
        });

        if (!dongY || !p.dangHien()) {
          throw new DOMException('Đã huỷ.', 'AbortError');
        }
      }

      if (!tab.con() || !p.dangHien()) return;

      await goi(duong, 'PATCH', { bat });

      if (!tab.con()) return;

      if (p.dangHien()) p.dong();

      toast(bat ? 'Đã bật khoá.' : 'Đã tắt khoá.');
      await tai();
    });
  }

  async function thuHoi() {
    const dongY = await tab.xacNhan({
      ten: 'Thu hồi khoá?',
      chu: `Xoá khoá «${ten}» và cả khoá cũ thuộc bản ghi này? Không thể hoàn tác.`,
      nut: 'Thu hồi',
      nguyHiem: true,
    });

    if (!dongY || !p.dangHien()) return;

    const j = await goi(duong, 'DELETE');

    if (!tab.con()) return;

    const dangXem = p.dangHien();

    if (dangXem) p.dong();

    // Chọn dòng bên cạnh trước khi bỏ dòng vừa thu hồi.
    ds.bo(k.id, nutTao, dangXem);

    toast(j?.da_xoa === false
      ? 'Khoá này không còn tồn tại.'
      : 'Đã thu hồi khoá.');

    await tai();
  }

  const sua = nutCanQuyen(tab, 'Sửa tên, quyền và hạn dùng',
    () => suaKhoa(tab, tai, k, laKhoaDichVu(k), p));

  const chiTiet = chiTietKhoa(k, tab.tinhNang, true);

  p = tab.moHop({
    ten: 'Quản lý khoá khách',
    than: cot(
      dongThongTin('Tên khoá', ten),
      chiTiet,
      oTich({
        nhan: 'Bật khoá',
        gt: k.bat === true,
        doi: batTat,
      }),
      h('div', { class: 'ht-menu' },
        sua,
        nut('Xoay khoá', () => xoayKhoa(tab, tai, k, p)),
        nut('Thu hồi khoá', thuHoi, 'nut-nguy', {}, maLenh)),
    ),
  });

  if (!p) {
    sua.boChoQuyen?.();
    return;
  }

  let boCho = () => {};

  if (!tab.tinhNang) {
    boCho = tab.khiCoQuyen((tn) => {
      if (!tab.con() || !p.dangHien()) return;

      chiTiet.replaceWith(chiTietKhoa(k, tn, true));
    });
  }

  p.khiRa(() => {
    boCho();
    sua.boChoQuyen?.();
  });
}

function phanKhoaKhach(tab) {
  let tai;

  const so = h('span', { class: 'ht-dem chu-phu' });

  const tao = nutCanQuyen(tab, 'Tạo khoá khách', () => suaKhoa(tab, tai),
    'nut-chinh', { 'data-bam': 'tao' });

  const taoDichVu = nutCanQuyen(tab, 'Tạo khoá dịch vụ ngoài',
    () => suaKhoa(tab, tai, null, true));

  const vungDichVu = h('div', {
    class: 'ht-hang',
    hidden: true,
  }, taoDichVu);

  const ds = danhSach({
    ma: 'ht-khoa-khach',
    ten: 'khoá khách',
    khoa: (k) => k.id,
    tim: (k) => noiChu(
      k.id,
      k.nhan,
      k.chu_id,
      k.van_tay,
      chuQuyen(k.pham_vi, tab.tinhNang),
    ),
    rong: 'Chưa có khoá khách. Hãy tạo khoá cho người hoặc ứng dụng cần dùng.',
    ve: (k) => dongKhoa(k, tab.tinhNang,
      () => moKhoa(tab, k, tai, ds, tao)),
  });

  const than = cot(vungDichVu, ds.goc);

  tai = tab.phan('Khoá API của khách', async () => {
    const j = await goi(DUONG_KHOA);

    return kiemDanhSach(j?.khoa).map((k) => ({
      id: k.id,
      nhan: k.nhan,
      bat: k.bat,
      pham_vi: k.pham_vi,
      pham_vi_hieu_luc: k.pham_vi_hieu_luc,
      chu_id: k.chu_id,
      tao_luc: k.tao_luc,
      dung_cuoi: k.dung_cuoi,
      so_luot: k.so_luot,
      van_tay: k.van_tay,
      het_han: k.het_han,
      cu_het_han: k.cu_het_han,
      co_khoa_cu: k.co_khoa_cu,
    }));
  }, (moi) => {
    so.textContent = `${moi.length} khoá`;

    ds.dat(moi);
    vungDichVu.hidden = !moduleDichVu(tab.tinhNang).length;

    return than;
  }, so, tao);

  return {
    tai,
    capNhatQuyen() {
      if (!tab.con()) return;

      vungDichVu.hidden = !moduleDichVu(tab.tinhNang).length;
      ds.lamMoi();
    },
  };
}

export function ve(cho, nguCanh) {
  const tab = taoTab(cho, nguCanh);

  voiTaiKhoan(tab, (toi) => {
    if (!tab.con()) return;

    if (toi.vai !== 'admin') {
      tab.themPhan(trong('Mục này chỉ dành cho quản trị viên.'));
      return;
    }

    phanNguoiDung(tab);

    const khoa = phanKhoaKhach(tab);

    taiQuyen(tab, () => khoa.capNhatQuyen());
  });

  return tab.don;
}
