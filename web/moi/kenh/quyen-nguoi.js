// Người nhắn tin được nhận diện bằng cả mã kênh và mã người.
import {
  h, hangMuc, oXo, toast, bieuTuong,
} from '../bo-phan.js';
import {
  CAC_VAI, tenVai, chu, mang, goi, maDuong, gio, noiChu,
  danhSach, nut, truong, canhBao,
} from './chung.js';

const MA_KENH = /^[a-z0-9][a-z0-9_-]{1,40}$/;
const MA_NGUOI = /^[A-Za-z0-9._:@-]{1,64}$/;

function khoaNguoi(x) {
  return JSON.stringify([x.module, x.nguoi_id]);
}

function hopLe(x) {
  return x && typeof x === 'object'
    && typeof x.module === 'string'
    && typeof x.nguoi_id === 'string'
    && MA_KENH.test(x.module)
    && MA_NGUOI.test(x.nguoi_id);
}

function tenNguoi(x) {
  return chu(x.ten) || chu(x.ten_tu_khai) || x.nguoi_id;
}

function docNguoi(x) {
  if (!hopLe(x)) {
    throw new Error('Máy chủ trả về thông tin người dùng không đúng dạng.');
  }
  return {
    module: x.module,
    nguoi_id: x.nguoi_id,
    ten: chu(x.ten),
    vai: chu(x.vai),
  };
}

function tenKemMa(x) {
  const ten = tenNguoi(x);
  return ten === x.nguoi_id ? ten : `${ten} (${x.nguoi_id})`;
}

function nutMoQuyen() {
  return h('span', {
    class: 'kn-ba-cham',
    'aria-hidden': 'true',
  }, bieuTuong('ba-cham', 20));
}

export function quanLyNguoi(t) {
  const datLa = t.phan();
  const datNguoi = t.phan();

  const daChoPhep = new Map();
  const nguoiLa = new Map();
  const vuaDuyet = new Set();
  let daDocNguoi = false;
  let daDocLa = false;
  let coBanGhiLoi = false;

  const thongTinLa = h('p', { class: 'chu-phu' },
    'Tên do người gửi tự khai. Khi chưa được cho phép, bot sẽ im lặng.');

  const dsLa = danhSach({
    ma: 'kn-nguoi-la',
    tim: 'Tìm người lạ hoặc kênh',
    khoa: khoaNguoi,
    chuTim: (x) => `${x.ten_tu_khai} ${x.module} ${x.nguoi_id}`,
    rong: 'Không có người lạ đang chờ.',
    hang: (x) => ({
      ten: tenNguoi(x),
      phu: noiChu(
        x.module,
        chu(x.ten_tu_khai) ? x.nguoi_id : '',
        gio(x.lan_cuoi),
      ),
      phai: h('span', { class: 'kn-vai-va-nut' },
        Number.isInteger(x.so_lan)
          ? h('span', { class: 'chu-phu' }, `${x.so_lan} lần`)
          : null,
        h('span', { class: 'kn-chu-nhan' }, 'Xem')),
    }),
    bam: (x) => {
      if (!daDocNguoi) {
        toast('Cần đọc được danh sách quyền trước khi cho phép.');
        return;
      }
      const cu = daChoPhep.get(khoaNguoi(x));
      moNguoi(cu || x, !cu);
    },
  });

  const khoiLa = h('section', { class: 'the kn-khoi kn-nguoi-la' },
    h('h2', {}, 'Người lạ vừa nhắn'),
    thongTinLa,
    dsLa.phanTu);

  const dsNguoi = danhSach({
    ma: 'kn-nguoi',
    tim: 'Tìm tên hoặc mã người',
    luonTim: true,
    khoa: khoaNguoi,
    chuTim: (x) => [
      x.ten, x.nguoi_id, x.module, tenVai(x.vai),
    ].join(' '),
    theo: (x) => x.module,
    nhanLoc: 'Kênh',
    tatCa: 'Tất cả kênh',
    rong: 'Chưa cho phép ai. Khi có người lạ nhắn, bạn có thể duyệt ở phía trên.',
    hang: (x) => ({
      ten: tenNguoi(x),
      phu: noiChu(x.module, x.ten ? x.nguoi_id : ''),
      phai: h('span', { class: 'kn-vai-va-nut' },
        h('span', {}, tenVai(x.vai)),
        nutMoQuyen()),
      trangThai: CAC_VAI.some((v) => v.gt === x.vai) ? undefined : 'cho',
    }),
    bam: (x) => moNguoi(x, false),
  });

  const loiBanGhi = h('div', { class: 'kn-phan-phu', hidden: true });
  const khoiNguoi = h('section', { class: 'the kn-khoi kn-nguoi' },
    h('h2', {}, 'Người đã cho phép'),
    loiBanGhi,
    dsNguoi.phanTu);

  function veLa() {
    if (!t.con() || !daDocLa) return;

    // Sổ người lạ nằm trong bộ nhớ. Duyệt xong vẫn có thể còn bản ghi cũ.
    const conLai = [...nguoiLa.values()].filter((x) => {
      const khoa = khoaNguoi(x);
      return !daChoPhep.has(khoa) && !vuaDuyet.has(khoa);
    });

    if (!conLai.length) {
      datLa();
      return;
    }

    dsLa.dat(conLai);
    datLa(khoiLa);
  }

  function veNguoi() {
    if (!t.con() || !daDocNguoi) return;
    dsNguoi.dat([...daChoPhep.values()]);

    loiBanGhi.hidden = !coBanGhiLoi;
    if (coBanGhiLoi && !loiBanGhi.childNodes.length) {
      loiBanGhi.append(canhBao(
        'Có bản ghi thiếu mã hoặc trùng mã. Chỉ những mục đọc được mới hiện bên dưới.',
      ));
    }

    datNguoi(khoiNguoi);
    veLa();
  }

  const napNguoi = t.doc(datNguoi, 'api/kenh-vao/nguoi', (j) => {
    const ds = mang(j);
    const moi = new Map();
    coBanGhiLoi = false;

    for (const x of ds) {
      if (!hopLe(x)) {
        coBanGhiLoi = true;
        continue;
      }
      const khoa = khoaNguoi(x);
      if (moi.has(khoa)) {
        coBanGhiLoi = true;
        continue;
      }
      moi.set(khoa, docNguoi(x));
    }

    daChoPhep.clear();
    for (const [khoa, x] of moi) daChoPhep.set(khoa, x);

    daDocNguoi = true;
    veNguoi();
  }, {
    chuCho: 'Đang đọc danh sách quyền…',
    loi: () => {
      daDocNguoi = false;
      veLa();
    },
    an: () => {
      daDocNguoi = false;
      veLa();
    },
  });

  const napLa = t.doc(datLa, 'api/kenh-vao/la', (j) => {
    const ds = mang(j);
    nguoiLa.clear();

    for (const x of ds) {
      if (!hopLe(x)) continue;
      const khoa = khoaNguoi(x);

      if (!nguoiLa.has(khoa)) {
        nguoiLa.set(khoa, {
          module: x.module,
          nguoi_id: x.nguoi_id,
          ten_tu_khai: chu(x.ten_tu_khai),
          so_lan: x.so_lan,
          lan_cuoi: chu(x.lan_cuoi),
        });
      }
    }

    daDocLa = true;
    veLa();
  }, {
    chuCho: 'Đang đọc người lạ vừa nhắn…',
    an: () => {
      daDocLa = false;
      nguoiLa.clear();
    },
  });

  function moNguoi(x, laNguoiLa) {
    if (!t.con() || !daDocNguoi || !hopLe(x)) return;

    const khoa = khoaNguoi(x);
    const khoaGhi = `nguoi:${khoa}`;

    if (t.dangGhi(khoaGhi)) {
      toast('Quyền của người này đang được cập nhật.');
      return;
    }

    if (laNguoiLa && daChoPhep.has(khoa)) {
      moNguoi(daChoPhep.get(khoa), false);
      return;
    }

    let p;
    const ten = h('input', {
      class: 'o-nhap',
      type: 'text',
      maxlength: 60,
      autocomplete: 'off',
      placeholder: 'Có thể để trống',
    });
    ten.value = laNguoiLa ? chu(x.ten_tu_khai) : chu(x.ten);

    const vaiCu = chu(x.vai);
    const daBietVai = CAC_VAI.some((v) => v.gt === vaiCu);
    const giaTriDau = laNguoiLa ? 'chi_xem' : daBietVai ? vaiCu : '';

    const danhMucVai = !laNguoiLa && !daBietVai
      ? [{ gt: '', chu: 'Chọn vai' }, ...CAC_VAI]
      : CAC_VAI;

    const oVai = oXo({
      nhan: 'Vai',
      muc: danhMucVai,
      gt: giaTriDau,
      doi: () => veGiaiThich(),
    });
    const vai = oVai.querySelector('select');
    vai.required = true;
    const giaiThich = h('p', { class: 'chu-phu', 'aria-live': 'polite' });

    function veGiaiThich() {
      switch (vai.value) {
        case 'chi_xem':
          giaiThich.textContent = 'Chỉ dùng được các lệnh dành cho người xem.';
          break;
        case 'nguoi_dung':
          giaiThich.textContent = 'Dùng được các lệnh dành cho người dùng và người xem.';
          break;
        case 'quan_tri':
          giaiThich.textContent = 'Dùng được cả các lệnh dành cho quản trị.';
          break;
        default:
          giaiThich.textContent = 'Vai đang lưu chưa có mức quyền được xác định. Hãy chọn vai trước khi lưu.';
      }
    }

    veGiaiThich();

    const thongTin = h('div', { class: 'kn-thong-tin' },
      hangMuc({ ten: 'Kênh', phai: x.module }),
      hangMuc({ ten: 'Mã người gửi', phai: x.nguoi_id }));

    if (laNguoiLa) {
      if (x.ten_tu_khai) {
        thongTin.append(hangMuc({
          ten: 'Tên tự khai',
          phai: x.ten_tu_khai,
        }));
      }
      if (Number.isInteger(x.so_lan)) {
        thongTin.append(hangMuc({
          ten: 'Số lần nhắn',
          phai: String(x.so_lan),
        }));
      }
      thongTin.append(hangMuc({
        ten: 'Lần cuối',
        phai: gio(x.lan_cuoi),
      }));
    }

    const luu = nut(laNguoiLa ? 'Cho phép' : 'Lưu', async (el) => {
      if (!p?.dangHien() || !t.con()) return;
      const vaiMoi = vai.value;

      if (!CAC_VAI.some((v) => v.gt === vaiMoi)) {
        vai.reportValidity();
        return;
      }

      if (!ten.reportValidity()) return;

      const duLieu = {
        module: x.module,
        nguoi_id: x.nguoi_id,
        vai: vaiMoi,
        ten: ten.value.trim(),
      };

      const bacCu = CAC_VAI.findIndex((v) => v.gt === vaiCu);
      const bacMoi = CAC_VAI.findIndex((v) => v.gt === vaiMoi);

      if (!laNguoiLa && bacCu >= 0 && bacMoi < bacCu) {
        const dongY = await t.xacNhan({
          ten: 'Giảm quyền?',
          chu: `Đổi quyền của ${tenKemMa(x)} trên kênh ${x.module} từ ${tenVai(vaiCu)} thành ${tenVai(vaiMoi)}?`,
          nut: 'Đổi quyền',
        });
        if (!dongY || !p.dangHien()) return;
      }

      if (vaiMoi === 'quan_tri' && (laNguoiLa || vaiCu !== vaiMoi)) {
        const dongY = await t.xacNhan({
          ten: 'Cấp quyền quản trị?',
          chu: `${tenKemMa(x)} trên kênh ${x.module} sẽ dùng được các lệnh quản trị. Hãy kiểm tra mã người gửi trước khi cấp quyền.`,
          nut: 'Cấp quyền',
        });
        if (!dongY || !p.dangHien()) return;
      }

      await t.ghi(el, khoaGhi, async () => {
        const j = await goi('api/kenh-vao/nguoi', 'PUT', duLieu);
        if (!t.con()) return;

        const moi = docNguoi(j);
        if (khoaNguoi(moi) !== khoa) {
          throw new Error('Máy chủ trả về thông tin của người khác. Hãy mở lại danh sách.');
        }

        daChoPhep.set(khoa, moi);
        vuaDuyet.add(khoa);
        veNguoi();

        if (p.dangHien()) p.dong();
        toast(laNguoiLa ? 'Đã cho phép người này.' : 'Đã lưu quyền.');
      });
    }, 'nut-chinh');

    const go = nut('Gỡ quyền', async (el) => {
      if (!p?.dangHien() || laNguoiLa) return;

      const dongY = await t.xacNhan({
        ten: 'Gỡ quyền?',
        chu: `Gỡ quyền nhắn tin của ${tenKemMa(x)} trên kênh ${x.module}? Bot sẽ không trả lời người này cho đến khi được cho phép lại.`,
        nut: 'Gỡ quyền',
      });

      if (!dongY || !p.dangHien()) return;

      await t.ghi(el, khoaGhi, async () => {
        const duong = `api/kenh-vao/nguoi/${maDuong(x.module)}/${maDuong(x.nguoi_id)}`;
        await goi(duong, 'DELETE');
        if (!t.con()) return;

        daChoPhep.delete(khoa);
        vuaDuyet.delete(khoa);
        veNguoi();

        if (p.dangHien()) p.dong();
        toast('Đã gỡ quyền.');
      });
    }, 'nut-nguy');

    const coTheGo = !laNguoiLa
      && !x.nguoi_id.includes('..')
      && x.nguoi_id !== '.';

    const than = h('div', { class: 'kn-bieu-mau' },
      thongTin,
      laNguoiLa ? h('p', { class: 'chu-phu' },
        'Chưa cho phép thì bot sẽ im lặng. Tên tự khai chưa xác nhận được người gửi.') : null,
      truong('Tên gọi', ten),
      oVai,
      giaiThich,
      coTheGo ? h('div', { class: 'kn-tac-vu' }, go) : null,
      !laNguoiLa && !coTheGo
        ? canhBao('Mã người gửi không phù hợp với quy tắc gỡ quyền.')
        : null);

    p = t.hop({
      ten: laNguoiLa ? 'Duyệt người gửi' : 'Quyền nhắn tin',
      than,
      chan: luu,
    });

    p?.khiRa(() => {
      ten.value = '';
    });
  }

  void napNguoi();
  void napLa();
}
