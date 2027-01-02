// Trạng thái và thống kê của bộ chặn quảng cáo.
import {
  h, hangMuc, oSo, oXo, trong,
} from '../bo-phan.js';
import {
  taoTab, duoi, giaTri, hopLe, laBaoVe,
  co, nut, datChu, so, thoiLuong, ngayGio,
  danhSach, capNhatDong,
} from './chung.js';

const CHI_SO = [
  { ma: 'tong_truy_van', ten: 'Tổng truy vấn' },
  { ma: 'so_bi_chan', ten: 'Bị chặn' },
  { ma: 'ti_le_chan', ten: 'Tỉ lệ chặn', donVi: '%' },
  {
    ma: 'thoi_gian_xu_ly_trung_binh',
    ten: 'Xử lý trung bình',
    donVi: 'giây',
  },
  { ma: 'so_bo_loc_dang_bat', ten: 'Danh sách đang bật' },
];

const THOI_HAN = [
  { gt: '600', chu: '10 phút' },
  { gt: '3600', chu: '1 giờ' },
  { gt: '0', chu: 'Tới khi bật lại' },
];

const soGiay = new Intl.NumberFormat('vi-VN', {
  maximumSignificantDigits: 8,
});

function chiaTheoNguon(ds) {
  const cacNguon = new Map();

  for (const tb of ds) {
    if (!laBaoVe(tb)) continue;

    cacNguon.set(tb.module, {
      ma: tb.module,
      baoVe: tb,
      camBien: new Map(),
    });
  }

  for (const tb of ds) {
    const nguon = cacNguon.get(tb.module);
    if (!nguon || tb.loai !== 'cam_bien') continue;
    nguon.camBien.set(duoi(tb), tb);
  }

  const ketQua = [...cacNguon.values()];

  for (const nguon of ketQua) {
    nguon.nhieuNguon = ketQua.length > 1;
  }

  return ketQua;
}

function taoChiSo(muc) {
  const el = oSo({
    nhan: muc.ten,
    so: '—',
    donVi: muc.donVi,
  });

  const giaTriEl = el.querySelector('.o-so-so');
  const donViEl = el.querySelector('.o-so-don-vi');

  function capNhat(m) {
    const gt = giaTri(m.tb);
    let chu = '—';

    if (Number.isFinite(gt)) {
      chu = m.ma === 'thoi_gian_xu_ly_trung_binh'
        ? soGiay.format(gt)
        : so(gt);
    }

    datChu(giaTriEl, chu);
    if (donViEl) donViEl.hidden = !Number.isFinite(gt);
  }

  capNhat(muc);
  return { el, capNhat };
}

function taoBangThongKe({ ten, khoa, nhanTim, tenTim }) {
  const tieuDe = h('h3', {}, ten);

  function taoDong(muc) {
    const chu = h('bdi', { class: 'mg-ten-thong-ke' });
    const lan = h('span', { class: 'mg-so-lan' });

    const el = hangMuc({
      ten: chu,
      phai: lan,
    });

    function capNhat(m) {
      // Tên do thiết bị gửi lên chỉ được hiển thị dưới dạng chữ.
      datChu(chu, m.ten);
      datChu(lan, Number.isFinite(m.soLan)
        ? `${so(m.soLan)} lần`
        : '—');
    }

    capNhat(muc);
    return { el, capNhat };
  }

  const ds = danhSach({
    ten: tenTim,
    nhanTim,
    tao: taoDong,
    loiTrong: 'Chưa có dữ liệu thống kê.',
    lop: 'mg-ds-thong-ke',
  });

  const el = h('section', {
    class: 'the mg-bang-thong-ke',
    'aria-label': ten,
  }, tieuDe, ds);

  function dat(muc) {
    if (!Array.isArray(muc)) {
      el.hidden = true;
      ds.dat([]);
      return;
    }

    el.hidden = false;

    const soLanGap = new Map();
    const cacMuc = [];

    for (const x of muc) {
      if (!x || typeof x[khoa] !== 'string') continue;

      const tenMuc = x[khoa];
      const lan = soLanGap.get(tenMuc) || 0;
      soLanGap.set(tenMuc, lan + 1);

      cacMuc.push({
        ma: JSON.stringify([tenMuc, lan]),
        ten: tenMuc,
        tim: tenMuc,
        soLan: x.so_lan,
      });
    }

    ds.dat(cacMuc);
  }

  return {
    el,
    dat,
    huy: () => ds.huy(),
  };
}

function taoDaiBaoVe(v) {
  let tb = null;
  let maNguon = '';
  let mocHetHan = null;
  let mocDaDocLai = '';
  let dauThoiHan = '';
  let hen = 0;
  let daHuy = false;

  const ten = h('strong', { class: 'mg-ten-bao-ve' });
  const nguon = h('span', { class: 'chu-phu', hidden: true });
  const thoiHan = h('span', { class: 'chu-phu', hidden: true });

  const trai = h('div', { class: 'mg-bao-ve-trai' },
    ten, nguon, thoiHan);

  const luaChon = oXo({
    nhan: 'Tắt trong',
    muc: THOI_HAN,
    gt: THOI_HAN[0].gt,
  });

  const sel = luaChon.querySelector('select');

  const doi = nut('Tắt', async (n) => {
    if (!tb || !co(tb, 'bao_ve')) return;

    const hienTai = giaTri(tb);
    if (hienTai !== 'bat' && hienTai !== 'tat') return;

    const bat = hienTai === 'tat';
    const thamSo = { bat };
    let chu;

    if (bat) {
      chu = 'Bộ chặn quảng cáo sẽ hoạt động lại cho cả nhà.';
    } else {
      const han = THOI_HAN.find((x) => x.gt === sel.value);
      if (!han) return;

      const giay = Number(han.gt);
      thamSo.thoi_gian_giay = giay;

      chu = giay === 0
        ? 'Cả nhà sẽ ngừng được bảo vệ bằng bộ lọc DNS cho tới khi bạn bật lại.'
        : `Cả nhà sẽ ngừng được bảo vệ bằng bộ lọc DNS trong ${han.chu}.`;
    }

    await v.gui(n, tb, 'bao_ve', thamSo, {
      ten: maNguon
        ? `Chặn quảng cáo · ${maNguon}`
        : 'Chặn quảng cáo cho cả nhà',
      nhan: bat ? 'Bật' : 'Tắt',
      chu,
      hoiThem: !bat,
    });
  });

  const viec = h('div', { class: 'mg-viec mg-bao-ve-viec' }, luaChon, doi);
  const el = h('section', { class: 'the mg-dai-bao-ve' }, trai, viec);

  function dungDem() {
    clearTimeout(hen);
    hen = 0;
  }

  function veThoiHan() {
    dungDem();

    if (daHuy || !v.con() || !tb || document.hidden) return;

    if (giaTri(tb) !== 'tat') {
      thoiHan.hidden = true;
      datChu(thoiHan, '');
      return;
    }

    const giayBao = tb.thuoc_tinh?.tu_bat_lai_sau_giay;

    if (!Number.isFinite(giayBao) || giayBao <= 0) {
      thoiHan.hidden = true;
      datChu(thoiHan, '');
      return;
    }

    thoiHan.hidden = false;

    const conLai = Math.ceil((mocHetHan - Date.now()) / 1000);

    if (conLai > 0) {
      datChu(thoiHan, `Tự bật lại sau ${thoiLuong(conLai)}.`);
      hen = setTimeout(veThoiHan, 1000);
      return;
    }

    // Hết thời gian dự tính không phải là xác nhận thiết bị đã bật.
    const luc = ngayGio(tb.trang_thai?.luc);

    datChu(thoiHan, luc
      ? `Lúc ${luc}, còn ${thoiLuong(giayBao)} trước khi tự bật lại.`
      : 'Đang chờ trạng thái bật lại.');

    if (mocDaDocLai !== dauThoiHan) {
      mocDaDocLai = dauThoiHan;
      void v.doc(true);
    }
  }

  function khiHien() {
    if (document.hidden) {
      dungDem();
      return;
    }

    if (!daHuy && v.con()) veThoiHan();
  }

  document.addEventListener('visibilitychange', khiHien);

  function capNhat(muc) {
    tb = muc.baoVe;
    maNguon = muc.nhieuNguon ? tb.module : '';

    const gt = giaTri(tb);
    const dangBat = gt === 'bat';
    const dangTat = gt === 'tat';
    const duocDoi = (dangBat || dangTat) && co(tb, 'bao_ve');

    datChu(nguon, maNguon);
    nguon.hidden = !maNguon;

    datChu(ten, dangBat
      ? 'Đang chặn quảng cáo cho cả nhà'
      : dangTat
        ? 'Đang tắt chặn quảng cáo'
        : 'Chặn quảng cáo');

    ten.classList.toggle('trang-thai-tot', dangBat);
    ten.classList.toggle('trang-thai-cho', dangTat);

    viec.hidden = !duocDoi;
    luaChon.hidden = !duocDoi || !dangBat;
    doi.hidden = !duocDoi;

    datChu(doi, dangBat ? 'Tắt' : 'Bật lại');

    doi.classList.toggle('nut-chinh', dangTat);
    doi.classList.toggle('nut-nguy', dangBat);

    const giay = tb.thuoc_tinh?.tu_bat_lai_sau_giay;
    const dau = JSON.stringify([
      tb.id,
      gt,
      tb.trang_thai?.luc,
      giay,
    ]);

    if (dau !== dauThoiHan) {
      dauThoiHan = dau;
      const luc = Date.parse(tb.trang_thai?.luc);

      mocHetHan = dangTat && Number.isFinite(giay) && giay > 0
        ? (Number.isFinite(luc) ? luc : Date.now()) + giay * 1000
        : null;
    }

    veThoiHan();
  }

  function huy() {
    daHuy = true;
    dungDem();
    document.removeEventListener('visibilitychange', khiHien);
  }

  return { el, capNhat, huy };
}

function taoNguon(v, muc) {
  const dai = taoDaiBaoVe(v);
  const dsChiSo = new Map();
  const chiSo = h('div', {
    class: 'mg-chi-so',
    'aria-label': 'Thống kê chặn quảng cáo',
  });

  const mien = taoBangThongKe({
    ten: 'Tên miền bị chặn nhiều',
    khoa: 'mien',
    nhanTim: 'Tìm tên miền',
    tenTim: `mg-tim-mien-${muc.ma}`,
  });

  const may = taoBangThongKe({
    ten: 'Máy hỏi nhiều',
    khoa: 'may_khach',
    nhanTim: 'Tìm tên máy',
    tenTim: `mg-tim-may-hoi-${muc.ma}`,
  });

  const bang = h('div', { class: 'mg-hai-bang' }, mien.el, may.el);

  const rong = h('div', { hidden: true },
    trong('Chưa có dữ liệu thống kê.'));

  const el = h('section', {
    class: 'mg-nguon-chan',
    'aria-label': 'Chặn quảng cáo',
  }, dai.el, chiSo, bang, rong);

  function capNhat(moi) {
    dai.capNhat(moi);

    const ds = [];

    for (const cauHinh of CHI_SO) {
      const tb = moi.camBien.get(cauHinh.ma);
      if (!tb) continue;

      ds.push({
        ...cauHinh,
        tb,
      });
    }

    capNhatDong(chiSo, dsChiSo, ds, taoChiSo);
    chiSo.hidden = !ds.length;

    const tt = hopLe(moi.baoVe)
      ? moi.baoVe.thuoc_tinh || {}
      : {};

    mien.dat(tt.top_mien_bi_chan);
    may.dat(tt.top_may_khach);

    bang.hidden = mien.el.hidden && may.el.hidden;
    rong.hidden = !hopLe(moi.baoVe) || !bang.hidden || !!ds.length;
  }

  function huy() {
    dai.huy();
    mien.huy();
    may.huy();
    dsChiSo.clear();
  }

  capNhat(muc);
  return { el, capNhat, huy };
}

export function ve(cho, nguCanh) {
  return taoTab(cho, nguCanh, 'chan', (v) => {
    const cacNguon = new Map();
    const vung = h('div', { class: 'mg-cac-nguon-chan' });

    v.than.append(vung);

    v.khiDon(() => {
      for (const nguon of cacNguon.values()) nguon.huy();
      cacNguon.clear();
    });

    return (thucThe) => {
      const ds = chiaTheoNguon(thucThe);

      capNhatDong(
        vung,
        cacNguon,
        ds,
        (m) => taoNguon(v, m),
      );
    };
  }, 30000);
}
