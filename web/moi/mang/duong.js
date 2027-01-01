// Đường mạng, cổng, VPN và chính sách của router.
import {
  h, khungHai, hangMuc, oSo, oTich, nhomTich,
  trong, baoLoi, mo404, toast,
} from '../bo-phan.js';
import { bieuDo } from '../bieu-do.js';
import {
  taoTab, duoi, giaTri, co, nut, datChu,
  laCong, laPeer, laVpn, so, tocDo, thoiLuong,
  danhSach, nhapTocDo, oNhapSo, NHOM_ROUTER,
} from './chung.js';

// Các mẫu chỉ nằm trong bộ nhớ của trang đang mở.
// Đổi tab không làm mất mẫu. Tải lại trang sẽ bắt đầu kho mới.
const mauTocDoCong = new Map();

const TEN_NGAN = {
  router: 'Router',
  cong: 'Các cổng',
  vpn: 'VPN',
  'chinh-sach': 'Chính sách',
};

const TAI_NGUYEN = {
  router_cpu_phan_tram: { ten: 'CPU', donVi: '%' },
  router_ram_phan_tram: { ten: 'RAM đã dùng', donVi: '%' },
  router_nhiet_do_c: { ten: 'Nhiệt độ', donVi: '°C' },
  router_thoi_gian_chay_giay: { ten: 'Thời gian chạy', donVi: '' },
};

const CHINH_SACH = {
  cho_duyet: {
    ten: 'Cho máy mới chờ duyệt',
    bat: 'Các máy hiện có sẽ được duyệt. Máy mới phải chờ cho phép mới được ra Internet.',
    tat: 'Máy mới không phải chờ duyệt nữa. Các máy đã bị chặn riêng vẫn bị chặn.',
  },
  ep_dns: {
    ten: 'Ép DNS về máy nhà',
    bat: 'Router sẽ chuyển yêu cầu DNS về máy DNS trong nhà trên các mạng phù hợp. '
      + 'Nếu máy DNS không trả lời, việc vào mạng có thể bị gián đoạn. '
      + 'Không chuyển được DNS mã hoá.',
    tat: 'Router sẽ gỡ luật chuyển DNS và ngừng theo dõi luật này.',
  },
  vpn_song_song: {
    ten: 'Cho VPN chạy song song',
    bat: 'Từ lần bật VPN sau, router sẽ giữ các VPN khác đang chạy.',
    tat: 'Từ lần bật VPN sau, router có thể tắt các VPN khác đang chạy.',
  },
  vpn_tu_ve: {
    ten: 'VPN tự về đường chính',
    bat: 'Khi VPN mất kết nối, router sẽ tự tắt VPN đó để trở về đường chính.',
    tat: 'Router chỉ báo khi VPN mất kết nối. Máy đi qua VPN đó có thể mất Internet.',
  },
};

const DON_MAY = {
  don_may_vang: {
    ten: 'Tự xoá máy vắng',
    hanhDong: 'dat_ngay',
    thamSo: 'ngay',
    nhan: 'Số ngày vắng',
    donVi: 'ngày',
    max: 300,
  },
  don_may_cho: {
    ten: 'Tự xoá máy chờ duyệt',
    hanhDong: 'dat_gio',
    thamSo: 'gio',
    nhan: 'Số giờ vắng',
    donVi: 'giờ',
    max: 8760,
  },
};

function tenThucThe(tb, macDinh) {
  const ten = String(tb?.ten || '').trim();
  return ten && ten !== tb.id ? ten : macDinh;
}

function khoaNguon(tb, ma) {
  return JSON.stringify([tb.module, ma]);
}

function tenKemNguon(ten, tb, nhieuNguon) {
  return nhieuNguon && tb.module ? `${ten} · ${tb.module}` : ten;
}

function tenTheoMa(ma) {
  return String(ma || '').replaceAll('_', ' ').trim();
}

function noiChu(...ds) {
  return ds.filter((chu) => chu !== '' && chu != null).join(' · ');
}

function chiaNgan(ds) {
  const ketQua = {
    router: [],
    cong: [],
    vpn: [],
    'chinh-sach': [],
  };

  const cong = new Map();
  const peer = new Map();
  const nguon = new Set(ds.map((tb) => tb.module));
  const nhieuNguon = nguon.size > 1;

  for (const tb of ds) {
    const ma = duoi(tb);
    const thuocTinh = tb.thuoc_tinh || {};

    if (laCong(tb)) {
      const khop = /^cong_(.+)_(trang_thai|nhan_mbit|gui_mbit)$/.exec(ma);
      if (!khop) continue;

      const khoa = khoaNguon(tb, `cong:${khop[1]}`);
      let muc = cong.get(khoa);

      if (!muc) {
        const ten = thuocTinh.ten_cong || tenTheoMa(khop[1]);
        muc = {
          ma: khoa,
          loai: 'cong',
          ten: tenKemNguon(ten, tb, nhieuNguon),
          nguon: tb.module,
        };
        cong.set(khoa, muc);
      }

      if (khop[2] === 'trang_thai') muc.trangThai = tb;
      if (khop[2] === 'nhan_mbit') muc.nhan = tb;
      if (khop[2] === 'gui_mbit') muc.gui = tb;
      continue;
    }

    if (laPeer(tb)) {
      const khop = /^wg_(.+)_(ket_noi|bat_tay_giay)$/.exec(ma);
      if (!khop) continue;

      const khoa = khoaNguon(tb, `peer:${khop[1]}`);
      let muc = peer.get(khoa);

      if (!muc) {
        const ten = thuocTinh.ten_peer || tenThucThe(tb, 'Đầu nối VPN');
        muc = {
          ma: khoa,
          loai: 'peer',
          ten: tenKemNguon(ten, tb, nhieuNguon),
          nguon: tb.module,
        };
        peer.set(khoa, muc);
      }

      if (khop[2] === 'ket_noi') muc.ketNoi = tb;
      if (khop[2] === 'bat_tay_giay') muc.batTay = tb;
      continue;
    }

    if (laVpn(tb)) {
      const ten = tenThucThe(tb, tenTheoMa(ma.slice(4)));

      ketQua.vpn.push({
        ma: tb.id,
        loai: 'vpn',
        ten: tenKemNguon(ten, tb, nhieuNguon),
        tb,
      });
      continue;
    }

    if (ma === 'internet') {
      ketQua.router.push({
        ma: tb.id,
        loai: 'internet',
        ten: tenKemNguon('Đường Internet', tb, nhieuNguon),
        tb,
      });
      continue;
    }

    if (Object.hasOwn(TAI_NGUYEN, ma)) {
      const muc = TAI_NGUYEN[ma];

      ketQua.router.push({
        ma: tb.id,
        loai: 'tai-nguyen',
        ten: tenKemNguon(muc.ten, tb, nhieuNguon),
        donVi: muc.donVi,
        tb,
      });
      continue;
    }

    if (ma === 'de_rot_mang') {
      ketQua.router.push({
        ma: tb.id,
        loai: 'de-rot',
        ten: tenKemNguon('Dễ rớt mạng', tb, nhieuNguon),
        tb,
      });
      continue;
    }

    if (Object.hasOwn(CHINH_SACH, ma)) {
      ketQua['chinh-sach'].push({
        ma: tb.id,
        loai: 'chinh-sach',
        ten: tenKemNguon(CHINH_SACH[ma].ten, tb, nhieuNguon),
        tb,
      });
      continue;
    }

    if (Object.hasOwn(NHOM_ROUTER, ma)) {
      ketQua['chinh-sach'].push({
        ma: tb.id,
        loai: 'nhom',
        ten: tenKemNguon(NHOM_ROUTER[ma], tb, nhieuNguon),
        tb,
      });
      continue;
    }

    if (Object.hasOwn(DON_MAY, ma)) {
      ketQua['chinh-sach'].push({
        ma: tb.id,
        loai: 'don',
        ten: tenKemNguon(DON_MAY[ma].ten, tb, nhieuNguon),
        tb,
      });
    }
  }

  ketQua.cong.push(...cong.values());

  // Mã đầu nối và mã giao diện VPN không có trường liên kết.
  // Hiện riêng để không gán nhầm lần bắt tay cho một đường VPN.
  ketQua.vpn.push(...peer.values());

  const thuTuRouter = {
    internet: 0,
    'tai-nguyen': 1,
    'de-rot': 2,
  };

  const thuTuChinhSach = {
    'chinh-sach': 0,
    nhom: 1,
    don: 2,
  };

  ketQua.router.sort((a, b) => thuTuRouter[a.loai] - thuTuRouter[b.loai]);

  ketQua['chinh-sach'].sort((a, b) => {
    const lech = thuTuChinhSach[a.loai] - thuTuChinhSach[b.loai];
    if (lech) return lech;

    if (a.loai === 'chinh-sach') {
      const dsMa = Object.keys(CHINH_SACH);
      return dsMa.indexOf(duoi(a.tb)) - dsMa.indexOf(duoi(b.tb));
    }

    if (a.loai === 'nhom') {
      const dsMa = Object.keys(NHOM_ROUTER);
      return dsMa.indexOf(duoi(a.tb)) - dsMa.indexOf(duoi(b.tb));
    }

    return 0;
  });

  for (const muc of Object.values(ketQua)) {
    for (const m of muc) {
      m.tim = noiChu(m.ten, m.tb?.module || m.nguon, giaTri(m.tb));
    }
  }

  return ketQua;
}

function taoNgan(cacNgan) {
  const muc = [];

  for (const [ma, ten] of Object.entries(TEN_NGAN)) {
    const ds = cacNgan[ma];
    if (!ds?.length) continue;

    muc.push({
      ma,
      ten,
      so: ma === 'cong' ? ds.length : undefined,
    });
  }

  return [{ ma: 'duong-mang', muc }];
}

function doiMau(el, mau) {
  el.classList.remove(
    'trang-thai-tot',
    'trang-thai-cho',
    'trang-thai-tat',
    'trang-thai-loi',
  );

  if (mau) el.classList.add(`trang-thai-${mau}`);
}

function taoInternet(muc) {
  const ten = h('span');
  const trangThai = h('span', { class: 'mg-gia-tri' });

  const el = hangMuc({
    ten,
    phu: 'Theo đường đi chính trên router.',
    phai: trangThai,
  });

  el.classList.add('mg-internet');

  function capNhat(m) {
    const gt = giaTri(m.tb);
    datChu(ten, m.ten);
    datChu(trangThai, gt ?? '—');

    doiMau(trangThai,
      gt == null ? 'tat'
        : gt === 'Không còn đường nào' ? 'cho'
          : 'tot');
  }

  capNhat(muc);
  return { el, capNhat };
}

function taoTaiNguyen(muc) {
  const el = oSo({
    nhan: muc.ten,
    so: '—',
    donVi: muc.donVi || undefined,
  });

  el.classList.add('mg-tai-nguyen');

  const nhan = el.querySelector('.o-so-nhan');
  const giaTriEl = el.querySelector('.o-so-so');
  const donVi = el.querySelector('.o-so-don-vi');

  function capNhat(m) {
    const gt = giaTri(m.tb);
    datChu(nhan, m.ten);

    if (duoi(m.tb) === 'router_thoi_gian_chay_giay') {
      datChu(giaTriEl, thoiLuong(gt));
    } else {
      datChu(giaTriEl, so(gt));
    }

    if (donVi) donVi.hidden = !Number.isFinite(gt);
  }

  capNhat(muc);
  return { el, capNhat };
}

function trangThaiCong(tb) {
  const gt = giaTri(tb);
  if (gt === 'len') return { chu: 'Đang nối', mau: 'tot' };
  if (gt === 'xuong') return { chu: 'Không nối', mau: 'tat' };
  if (gt === 'tat') return { chu: 'Đã tắt', mau: 'tat' };
  return { chu: '—', mau: 'tat' };
}

// Mỗi điểm là một mẫu thật. Không điền số vào khoảng chưa đọc được.
function taoKhoMau(v) {
  const dangXem = new Set();

  function them(tb, lucNhan) {
    const gt = giaTri(tb);
    if (!Number.isFinite(gt)) return;

    const luc = Date.parse(tb.trang_thai?.luc);
    const t = Number.isFinite(luc) ? luc : lucNhan;
    const khoa = khoaNguon(tb, tb.id);

    let ds = mauTocDoCong.get(khoa);

    if (!ds) {
      ds = [];
      mauTocDoCong.set(khoa, ds);
    }

    const cuoi = ds.at(-1);

    // Không thêm lại mẫu cũ khi chuyển tab hoặc đọc lại danh mục.
    if (cuoi && t < cuoi.t) return;

    if (cuoi && t === cuoi.t) {
      cuoi.v = gt;
      return;
    }

    ds.push({ t, v: gt });
  }

  function nhan(ds) {
    if (!v.con()) return;

    const lucNhan = Date.now();

    for (const m of ds) {
      if (m.nhan) them(m.nhan, lucNhan);
      if (m.gui) them(m.gui, lucNhan);
    }

    for (const xem of dangXem) xem.capNhat();
  }

  function mo(m) {
    if (!v.con()) return;

    const than = h('div', { class: 'mg-cum mg-bieu-do-cong' });
    const cacDoThi = [];

    for (const [tb, ten] of [
      [m.nhan, 'Tốc độ nhận'],
      [m.gui, 'Tốc độ gửi'],
    ]) {
      if (!tb) continue;

      const khoa = khoaNguon(tb, tb.id);

      const doThi = bieuDo({
        ten,
        donVi: 'Mbit/s',
        diem: [...(mauTocDoCong.get(khoa) || [])],
        thap: 0,
      });

      cacDoThi.push({ khoa, doThi });
      than.append(doThi);
    }

    if (!cacDoThi.length) return;

    const hop = v.mo({
      ten: m.ten,
      phu: 'Từ lúc mở trang',
      than,
    });

    if (!hop) {
      for (const d of cacDoThi) d.doThi.huy();
      return;
    }

    let daHuy = false;

    const xem = {
      capNhat() {
        if (daHuy || !v.con()) return;

        for (const d of cacDoThi) {
          d.doThi.capNhat([...(mauTocDoCong.get(d.khoa) || [])]);
        }
      },

      huy() {
        if (daHuy) return;

        daHuy = true;
        dangXem.delete(xem);

        for (const d of cacDoThi) d.doThi.huy();
        cacDoThi.length = 0;
      },
    };

    dangXem.add(xem);
    hop.khiRa(() => xem.huy());
  }

  v.khiDon(() => {
    // Chỉ dọn biểu đồ đang mở. Kho mẫu còn dùng khi quay lại tab.
    for (const xem of [...dangXem]) xem.huy();
    dangXem.clear();
  });

  return { nhan, mo };
}

function taoCong(muc, khoMau) {
  let m = muc;

  const ten = h('span', { class: 'mg-ten-cong' });
  const tinhTrang = h('span', { class: 'mg-thai-cong' });
  const nhan = h('span');
  const gui = h('span');
  const toc = h('span', { class: 'mg-toc-cong' }, nhan, gui);

  const el = h('div', { class: 'mg-dong-cong' });

  let coBieuDo = null;
  let dong = null;

  function capNhat(moi) {
    m = moi;

    const coTocDo = !!(m.nhan || m.gui);

    if (coTocDo !== coBieuDo) {
      coBieuDo = coTocDo;

      dong = hangMuc({
        ten,
        phu: tinhTrang,
        phai: toc,
        bam: coBieuDo ? () => khoMau.mo(m) : undefined,
      });

      if (coBieuDo) {
        dong.title = 'Xem biểu đồ từ lúc mở trang';
        dong.setAttribute('aria-haspopup', 'dialog');
      }

      el.replaceChildren(dong);
    }

    const tt = trangThaiCong(m.trangThai);
    datChu(ten, m.ten);
    datChu(tinhTrang, tt.chu);
    doiMau(tinhTrang, tt.mau);

    tinhTrang.hidden = !m.trangThai;
    nhan.hidden = !m.nhan;
    gui.hidden = !m.gui;
    toc.hidden = !coTocDo;

    datChu(nhan, m.nhan ? `Nhận ${tocDo(giaTri(m.nhan))}` : '');
    datChu(gui, m.gui ? `Gửi ${tocDo(giaTri(m.gui))}` : '');

    if (coBieuDo) {
      const moTa = [
        m.ten,
        m.trangThai ? tt.chu : '',
        nhan.textContent,
        gui.textContent,
        'Xem biểu đồ từ lúc mở trang',
      ].filter(Boolean).join('. ');

      dong.setAttribute('aria-label', moTa);
    }
  }

  capNhat(m);
  return { el, capNhat };
}

function taoPeer(muc) {
  const ten = h('span');
  const batTay = h('span', { class: 'mg-bat-tay' });
  const trangThai = h('span');

  const el = hangMuc({
    ten,
    phu: batTay,
    phai: trangThai,
  });

  el.classList.add('mg-peer');

  function capNhat(m) {
    const gt = giaTri(m.ketNoi);
    const giay = giaTri(m.batTay);

    datChu(ten, m.ten);

    if (gt === 'len') {
      datChu(trangThai, 'Đang nối');
      doiMau(trangThai, 'tot');
    } else if (gt === 'xuong') {
      datChu(trangThai, 'Không nối');
      doiMau(trangThai, 'cho');
    } else {
      datChu(trangThai, '—');
      doiMau(trangThai, 'tat');
    }

    trangThai.hidden = !m.ketNoi;
    batTay.hidden = !m.batTay;

    if (Number.isFinite(giay)) {
      datChu(batTay, giay === 0
        ? 'Vừa bắt tay'
        : `Bắt tay lần cuối cách đây ${thoiLuong(giay)}`);
    } else {
      datChu(batTay, 'Lần bắt tay gần nhất: —');
    }
  }

  capNhat(muc);
  return { el, capNhat };
}

function dangBat(tb) {
  const gt = giaTri(tb);
  if (gt === 'Đang tắt') return false;
  if (gt === 'Đang bật') return true;

  if (typeof gt !== 'string') return null;

  if (gt.startsWith('Bật nhưng')
    || gt.startsWith('Mất kết nối')
    || gt.startsWith('Tạm mở')
    || gt.startsWith('Tạm bỏ')) {
    return true;
  }

  return null;
}

function hauQuaBatTat(m, bat) {
  const ma = duoi(m.tb);

  if (Object.hasOwn(CHINH_SACH, ma)) {
    return CHINH_SACH[ma][bat ? 'bat' : 'tat'];
  }

  if (bat) {
    return 'Router sẽ chờ VPN bắt tay rồi mới đưa máy qua đường này. '
      + 'Nếu không cho chạy song song, VPN khác có thể bị tắt. '
      + 'Kết nối Internet có thể bị gián đoạn.';
  }

  return 'Router sẽ ngừng đưa máy qua VPN này rồi tắt đường VPN. '
    + 'Các máy đang dùng đường này có thể bị gián đoạn kết nối.';
}

function taoBatTat(v, muc) {
  let m = muc;
  let dauCu = '';
  let o = null;

  const el = h('div', { class: 'mg-viec mg-bat-tat' });
  const noiDung = h('div', { class: 'mg-noi-dung-tich' });
  el.append(noiDung);

  function veMuc() {
    const gt = giaTri(m.tb);
    const bat = dangBat(m.tb);
    const hanhDong = bat === true ? 'tat' : 'bat';
    const duocDoi = bat !== null && co(m.tb, hanhDong);

    const dau = JSON.stringify([
      m.ten,
      gt,
      bat,
      duocDoi,
      m.tb.cho_xac_nhan,
      m.tb.bam_dinh_nghia,
      m.tb.rui_ro,
      m.tb.tinh_nang,
    ]);

    if (dau === dauCu) return;
    dauCu = dau;

    const canhBao = typeof gt === 'string'
      && gt !== 'Đang bật'
      && gt !== 'Đang tắt';

    if (!duocDoi) {
      const dong = hangMuc({
        ten: m.ten,
        phai: gt ?? '—',
        trangThai: canhBao ? 'cho' : bat ? 'tot' : 'tat',
      });

      noiDung.replaceChildren(dong);
      o = null;
      return;
    }

    const nhan = m.ten;
    const phu = canhBao ? gt : undefined;

    let nhap;

    const tich = oTich({
      nhan,
      phu,
      gt: bat,
      doi: async (moi) => {
        const tb = m.tb;
        const ma = moi ? 'bat' : 'tat';

        if (!co(tb, ma)) {
          throw new DOMException('Đã huỷ', 'AbortError');
        }

        const kq = await v.gui(nhap, tb, ma, {}, {
          ten: m.ten,
          nhan: moi ? 'Bật' : 'Tắt',
          chu: hauQuaBatTat(m, moi),
          hoiThem: true,
        });

        if (!v.con() || !kq) {
          throw new DOMException('Đã huỷ', 'AbortError');
        }

        const sau = v.lay(tb.id);

        if (!sau || dangBat(sau) !== moi) {
          if (v.con() && nhap.isConnected) {
            toast('Đã gửi lệnh. Router chưa báo trạng thái mới.');
          }
          throw new DOMException('Đang chờ trạng thái', 'AbortError');
        }

        return true;
      },
    });

    nhap = tich.querySelector('input');
    o = nhap;

    if (canhBao) tich.classList.add('mg-tich-canh-bao');

    const nhom = nhomTich([{ muc: [tich] }]);
    noiDung.replaceChildren(nhom);
  }

  function capNhat(moi) {
    const coTieuDiem = !!o && document.activeElement === o;
    m = moi;
    veMuc();

    if (coTieuDiem && o?.isConnected && !o.disabled) {
      o.focus({ preventScroll: true });
    }
  }

  capNhat(m);
  return { el, capNhat };
}

function moTocDoNhom(v, m) {
  const nhap = nhapTocDo();
  let hop;

  const luu = nut('Lưu tốc độ', async (n) => {
    const thamSo = nhap.lay();
    if (!thamSo) return;

    const xuong = thamSo.tai_xuong === 0
      ? 'không giới hạn'
      : tocDo(thamSo.tai_xuong);

    const len = thamSo.tai_len === 0
      ? 'không giới hạn'
      : tocDo(thamSo.tai_len);

    await v.gui(n, m.tb, 'dat_toc_do', thamSo, {
      ten: m.ten,
      nhan: 'Lưu tốc độ',
      chu: `Tải xuống: ${xuong}. Tải lên: ${len}. `
        + 'Giới hạn mới sẽ áp dụng cho các máy đang thuộc nhóm này.',
      hop,
    });
  }, 'nut-chinh');

  hop = v.mo({
    ten: 'Tốc độ nhóm',
    than: h('div', { class: 'mg-cum' },
      h('strong', {}, m.ten),
      giaTri(m.tb) != null
        ? h('p', { class: 'chu-phu' }, giaTri(m.tb))
        : null,
      nhap.goc,
      h('p', { class: 'chu-phu' },
        'Tốc độ mới sẽ áp dụng cho các máy đang thuộc nhóm.')),
    chan: [luu],
  });
}

function moHanDungNho(v, m) {
  const nhap = oNhapSo({
    nhan: 'Thời hạn dùng mạng, tính bằng giờ',
    ten: 'gio',
    max: 8760,
  });

  let hop;

  const luu = nut('Lưu thời hạn', async (n) => {
    if (!nhap.o.reportValidity()) return;

    const gio = nhap.o.valueAsNumber;

    await v.gui(n, m.tb, 'dat_gio', { gio }, {
      ten: m.ten,
      nhan: 'Lưu thời hạn',
      chu: gio === 0
        ? 'Máy được xếp vào nhóm từ nay sẽ không hết hạn. Máy đang có giữ hạn cũ.'
        : `Máy được xếp vào nhóm từ nay sẽ được dùng ${so(gio)} giờ. `
          + 'Máy đang có giữ hạn cũ.',
      hop,
    });
  }, 'nut-chinh');

  hop = v.mo({
    ten: 'Hạn dùng nhờ',
    than: h('div', { class: 'mg-cum' },
      h('strong', {}, m.ten),
      giaTri(m.tb) != null
        ? h('p', { class: 'chu-phu' }, giaTri(m.tb))
        : null,
      nhap.goc,
      h('p', { class: 'chu-phu' },
        'Nhập từ 0 đến 8.760 giờ. Nhập 0 để không hết hạn.'),
      h('p', {},
        'Chỉ áp dụng cho máy được xếp nhóm từ nay. Máy đang có giữ hạn cũ.')),
    chan: [luu],
  });
}

function moDonMay(v, m) {
  const quyTac = DON_MAY[duoi(m.tb)];
  if (!quyTac) return;

  const nhap = oNhapSo({
    nhan: quyTac.nhan,
    ten: quyTac.thamSo,
    max: quyTac.max,
  });

  let hop;

  const luu = nut('Lưu', async (n) => {
    if (!nhap.o.reportValidity()) return;

    const giaTriMoi = nhap.o.valueAsNumber;
    const thamSo = { [quyTac.thamSo]: giaTriMoi };

    const chu = giaTriMoi === 0
      ? 'Router sẽ ngừng tự xoá theo quy tắc này. '
        + 'Không thể khôi phục máy đã xoá.'
      : `Router sẽ tự xoá máy sau ${so(giaTriMoi)} ${quyTac.donVi} vắng. `
        + 'Máy được dọn trong những lần kiểm tra sau, không xoá ngay. '
        + 'Không thể khôi phục bản ghi đã xoá.';

    await v.gui(n, m.tb, quyTac.hanhDong, thamSo, {
      ten: m.ten,
      nhan: 'Lưu',
      chu,
      hoiThem: true,
      hop,
    });
  }, 'nut-chinh');

  hop = v.mo({
    ten: quyTac.ten,
    than: h('div', { class: 'mg-cum' },
      giaTri(m.tb) != null
        ? h('p', { class: 'chu-phu' }, giaTri(m.tb))
        : null,
      nhap.goc,
      h('p', { class: 'chu-phu' },
        `Nhập từ 0 đến ${so(quyTac.max)} ${quyTac.donVi}. `
        + 'Nhập 0 để tắt tự xoá.'),
      h('p', {},
        'Router sẽ dọn trong những lần kiểm tra sau. '
        + 'Không thể lấy lại bản ghi đã xoá.')),
    chan: [luu],
  });
}

function taoQuyTac(v, muc) {
  let m = muc;
  let dauCu = '';

  const ten = h('strong', { class: 'mg-ten-quy-tac' });
  const phu = h('span', { class: 'chu-phu' });
  const trai = h('div', { class: 'mg-quy-tac-trai' }, ten, phu);
  const viec = h('div', { class: 'mg-viec mg-nut-quy-tac' });
  const el = h('div', { class: 'mg-quy-tac' }, trai, viec);

  function capNhat(moi) {
    m = moi;

    datChu(ten, m.ten);
    datChu(phu, giaTri(m.tb) ?? '—');

    const dau = JSON.stringify([
      m.loai,
      m.tb.id,
      m.tb.tinh_nang,
      m.tb.cho_xac_nhan,
      m.tb.bam_dinh_nghia,
    ]);

    if (dau === dauCu) return;
    dauCu = dau;

    const cacNut = [];

    if (m.loai === 'nhom') {
      if (co(m.tb, 'dat_toc_do')) {
        cacNut.push(nut('Tốc độ', () => moTocDoNhom(v, m)));
      }

      if (duoi(m.tb) === 'nhom_nho' && co(m.tb, 'dat_gio')) {
        cacNut.push(nut('Thời hạn', () => moHanDungNho(v, m)));
      }
    } else if (m.loai === 'don') {
      const quyTac = DON_MAY[duoi(m.tb)];

      if (quyTac && co(m.tb, quyTac.hanhDong)) {
        cacNut.push(nut('Đặt hạn', () => moDonMay(v, m)));
      }
    }

    viec.replaceChildren(...cacNut);
    viec.hidden = !cacNut.length;
  }

  capNhat(m);
  return { el, capNhat };
}

function taoDongChanDoan(muc) {
  const moTa = h('span');
  const goiY = h('code', { class: 'mg-goi-y-lenh' });
  const el = h('div', { class: 'mg-muc-chan-doan' }, moTa, goiY);

  function capNhat(m) {
    datChu(moTa, m.chu);
    datChu(goiY, m.lenh);
    goiY.hidden = !m.lenh;
  }

  capNhat(muc);
  return { el, capNhat };
}

function taoDeRot(v, muc) {
  let m = muc;
  let luot = 0;
  let daHuy = false;
  let daKiemTra = false;
  let coLoiArp = false;
  let anKiemTra = false;
  let anSua = false;

  const ten = h('h3');
  const tinhTrang = h('span', { class: 'chu-phu' });
  const loi = h('div', { hidden: true });
  const viec = h('div', { class: 'mg-viec mg-nut-chan-doan' });

  const ketQua = danhSach({
    ten: 'mg-tim-chan-doan',
    nhanTim: 'Tìm trong kết quả kiểm tra',
    tao: taoDongChanDoan,
    loiTrong: 'Không thấy chỗ dễ rớt mạng.',
    lop: 'mg-ket-qua-chan-doan',
  });

  ketQua.hidden = true;

  const kiemTra = nut('Kiểm tra', (n) => xem(n));
  const sua = nut('Sửa ARP', (n) => suaArp(n), 'nut-nguy');

  viec.append(kiemTra, sua);

  const dau = h('div', { class: 'mg-dau-chan-doan' },
    h('div', { class: 'mg-ten-chan-doan' }, ten, tinhTrang),
    viec);

  const el = h('section', { class: 'mg-de-rot' }, dau, loi, ketQua);

  function con(lan) {
    return v.con() && !daHuy && lan === luot && el.isConnected;
  }

  function veNut() {
    // Hai việc dùng chung một thực thể: đang chạy một việc
    // thì khoá cả nút còn lại, không cho bấm chen ngang.
    const dangChay = v.dangGui(m.tb.id);
    kiemTra.disabled = dangChay;
    sua.disabled = dangChay;

    kiemTra.hidden = anKiemTra || !co(m.tb, 'xem');

    sua.hidden = anSua
      || !co(m.tb, 'sua_arp')
      || (!kiemTra.hidden && (!daKiemTra || !coLoiArp));

    viec.hidden = kiemTra.hidden && sua.hidden;
  }

  function hienLoi(e, thuLai, loai) {
    if (mo404(e)) {
      if (loai === 'xem') anKiemTra = true;
      else anSua = true;

      loi.hidden = true;
      loi.replaceChildren();
      veNut();
      return;
    }

    loi.hidden = false;
    loi.replaceChildren(baoLoi(e, thuLai));
  }

  async function xem(n) {
    // Kiểm tra bận TRƯỚC khi tăng lượt: bấm chen lúc «Sửa ARP»
    // đang chạy không được làm lượt sửa thành lỗi thời.
    if (daHuy || !co(m.tb, 'xem') || v.dangGui(m.tb.id)) return;

    const lan = ++luot;
    const tb = m.tb;
    loi.hidden = true;
    veNut();

    const j = await v.gui(n, tb, 'xem', {}, {
      ten: m.ten,
      nhan: 'Kiểm tra',
      chu: 'Router sẽ kiểm tra những cấu hình có thể làm mất kết nối. '
        + 'Việc kiểm tra không thay đổi cấu hình.',
      khiLoi: (e) => {
        if (con(lan)) hienLoi(e, () => xem(kiemTra), 'xem');
      },
    });

    veNut();
    if (!con(lan) || !j) return;

    if (!Array.isArray(j.muc)) {
      hienLoi(
        new Error('Không đọc được kết quả kiểm tra.'),
        () => xem(kiemTra),
        'xem',
      );
      return;
    }

    daKiemTra = true;
    coLoiArp = j.muc.some((x) => x.ma === 'arp_reply_only');

    const ds = j.muc.map((x, i) => ({
      ma: `${x.ma}:${i}`,
      chu: String(x.chu || ''),
      lenh: String(x.lenh || ''),
      tim: noiChu(x.chu, x.lenh),
    }));

    ketQua.dat(ds, true);
    ketQua.hidden = false;
    tinhTrang.hidden = true;
    veNut();

    toast('Đã kiểm tra đường mạng.');
  }

  async function suaArp(n) {
    if (daHuy || !co(m.tb, 'sua_arp') || v.dangGui(m.tb.id)) return;

    const lan = ++luot;
    loi.hidden = true;
    veNut();

    const j = await v.gui(n, m.tb, 'sua_arp', {}, {
      ten: m.ten,
      nhan: 'Sửa ARP',
      chu: 'Router sẽ đổi các cầu mạng nội bộ phù hợp từ chế độ chỉ trả lời '
        + 'sang ARP thường. Việc này thay đổi cách router tìm máy trong mạng. '
        + 'Không có lệnh hoàn tác.',
      hoiThem: true,
      khiLoi: (e) => {
        if (con(lan)) hienLoi(e, () => suaArp(sua), 'sua');
      },
    });

    veNut();
    if (!j || !con(lan)) return;

    ketQua.hidden = true;
    daKiemTra = false;
    coLoiArp = false;
    tinhTrang.hidden = false;
    veNut();
  }

  function capNhat(moi) {
    const dinhNghiaDoi = m.tb.bam_dinh_nghia !== moi.tb.bam_dinh_nghia
      || JSON.stringify(m.tb.tinh_nang) !== JSON.stringify(moi.tb.tinh_nang);

    m = moi;
    datChu(ten, m.ten);
    datChu(tinhTrang, giaTri(m.tb) ?? '—');

    if (dinhNghiaDoi && !v.dangGui(m.tb.id)) {
      luot++;
      daKiemTra = false;
      coLoiArp = false;
      anKiemTra = false;
      anSua = false;
      ketQua.hidden = true;
      tinhTrang.hidden = false;
      loi.hidden = true;
    }

    veNut();
  }

  function huy() {
    daHuy = true;
    luot++;
    ketQua.huy();
  }

  capNhat(m);
  return { el, capNhat, huy };
}

function taoDong(v, m, khoMau) {
  switch (m.loai) {
    case 'internet':
      return taoInternet(m);
    case 'tai-nguyen':
      return taoTaiNguyen(m);
    case 'cong':
      return taoCong(m, khoMau);
    case 'peer':
      return taoPeer(m);
    case 'vpn':
    case 'chinh-sach':
      return taoBatTat(v, m);
    case 'nhom':
    case 'don':
      return taoQuyTac(v, m);
    case 'de-rot':
      return taoDeRot(v, m);
    default:
      return trong('Chưa có gì ở đây');
  }
}

function taoNoiDungNgan(v, ma, khoMau) {
  const nhanTim = {
    router: 'Tìm thông tin router',
    cong: 'Tìm tên cổng',
    vpn: 'Tìm đường VPN',
    'chinh-sach': 'Tìm chính sách hoặc nhóm máy',
  };

  const ds = danhSach({
    ten: `mg-tim-${ma}`,
    nhanTim: nhanTim[ma],
    tao: (m) => taoDong(v, m, khoMau),
    lop: `mg-ds-${ma}`,
  });

  const el = h('section', {
    class: `the mg-noi-dung-ngan mg-ngan-${ma}`,
    'aria-label': TEN_NGAN[ma],
  }, ds);

  return {
    el,
    dat: (muc) => ds.dat(muc),
    huy: () => ds.huy(),
  };
}

export function ve(cho, nguCanh) {
  return taoTab(cho, nguCanh, 'duong', (v) => {
    let cacNgan = {};
    let dangChon = null;
    let dauDanhMuc = '';
    let daDatThan = false;

    const khoMau = taoKhoMau(v);
    const noiDung = new Map();

    const khung = khungHai({
      nhom: [],
      nhan: 'Chọn phần đường mạng',
      doi: (ma) => {
        if (!v.con()) return;
        dangChon = String(ma);
        hienNgan(true);
      },
    });

    v.than.append(khung);

    function hienNgan(doiNgan = false) {
      if (!v.con() || !dangChon) return;

      const ds = cacNgan[dangChon];
      if (!ds?.length) return;

      let muc = noiDung.get(dangChon);

      if (!muc) {
        muc = taoNoiDungNgan(v, dangChon, khoMau);
        noiDung.set(dangChon, muc);
      }

      muc.dat(ds);

      if (!daDatThan || doiNgan) {
        khung.datThan(muc.el);
        daDatThan = true;
      }
    }

    v.khiDon(() => {
      khung.huy();
      for (const muc of noiDung.values()) muc.huy();
      noiDung.clear();
      cacNgan = {};
    });

    return (thucThe) => {
      cacNgan = chiaNgan(thucThe);
      khoMau.nhan(cacNgan.cong);

      const nhom = taoNgan(cacNgan);
      const dau = JSON.stringify(nhom);
      const cu = dangChon;

      if (dau !== dauDanhMuc) {
        dauDanhMuc = dau;
        khung.datNhom(nhom);
        dangChon = khung.dataset.nganHienTai || null;
      }

      for (const [ma, muc] of noiDung) {
        if (cacNgan[ma]?.length) continue;

        muc.huy();
        noiDung.delete(ma);
      }

      if (!dangChon) {
        if (daDatThan) {
          khung.datThan(trong('Chưa có gì ở đây'));
          daDatThan = false;
        }
        return;
      }

      hienNgan(cu !== dangChon);
    };
  }, 15000);
}
