// Cài đặt nơi nhận thông báo và xử lý các hành động đang chờ.
import {
  h, hangMuc, oTich, nhomTich, toast, trong,
} from '../bo-phan.js';
import {
  taoTrang, chu, mang, goi, maDuong, nut, gio, noiChu,
  danhSach, khoaDich, tenDich, canhBao, thongDiep,
} from './chung.js';

function tenTin(x) {
  return chu(x.ten) || x.ma;
}

function docSuKien(x) {
  if (!chu(x?.ma) || typeof x.bat !== 'boolean'
    || !Array.isArray(x.dich)) {
    throw new Error('Không đọc được một loại thông báo.');
  }

  const cacDich = new Map();
  for (const d of x.dich) {
    if (!chu(d?.module) || !chu(d?.kenh_id)) {
      throw new Error('Có nơi nhận thiếu mã kênh hoặc mã đích.');
    }

    const dich = {
      module: d.module,
      kenh_id: d.kenh_id,
      hop_le: d.hop_le === true,
    };
    cacDich.set(khoaDich(dich), dich);
  }

  return {
    ma: x.ma,
    ten: chu(x.ten),
    bat: x.bat,
    nguon: x.nguon,
    dich: [...cacDich.values()],
    khong_gui_vi: chu(x.khong_gui_vi),
    lan_cuoi: x.lan_cuoi && typeof x.lan_cuoi === 'object'
      ? {
        luc: chu(x.lan_cuoi.luc),
        ok: x.lan_cuoi.ok,
        loi: chu(x.lan_cuoi.loi),
      }
      : null,
  };
}

function docKenh(ds) {
  const ketQua = new Map();

  for (const x of mang(ds)) {
    if (!chu(x?.module) || !chu(x?.kenh_id)) continue;

    const dich = {
      module: x.module,
      kenh_id: x.kenh_id,
      ten: chu(x.ten),
      bot: chu(x.bot),
    };
    ketQua.set(khoaDich(dich), dich);
  }

  return ketQua;
}

function dauHieuCaiDat(x) {
  return JSON.stringify([x.ma, x.nguon, x.bat, x.dich]);
}

function lanGuiCuoi(x) {
  const lan = x.lan_cuoi;
  if (!lan) return h('span', {}, 'Chưa ghi nhận lần gửi nào');

  const luc = gio(lan.luc);

  if (lan.ok === true) {
    return h('span', { class: 'kn-gui-tot' },
      `Lần cuối: ${luc} · Gửi thành công`);
  }

  if (lan.ok === false) {
    return h('span', { class: 'chu-loi' },
      `Lần cuối: ${luc} · ${lan.loi || 'Gửi không thành công'}`);
  }

  return h('span', {}, `Lần cuối: ${luc} · Chưa rõ kết quả`);
}

// Giữ nguyên tham số và mã phiên bản của đề xuất đã xem.
function docHangCho(j) {
  const ds = [];
  const daCo = new Set();
  let coLoi = false;

  for (const x of mang(j?.hang_cho)) {
    if (!x || typeof x !== 'object' || !chu(x.id) || daCo.has(x.id)) {
      coLoi = true;
      continue;
    }

    if (x.id === '.' || x.id === '..' || /[\/\\\u0000-\u001f]/.test(x.id)) {
      coLoi = true;
      continue;
    }

    const thamSoHopLe = x.tham_so !== null
      && typeof x.tham_so === 'object'
      && !Array.isArray(x.tham_so);

    daCo.add(x.id);
    ds.push({
      id: x.id,
      ai_de_xuat: chu(x.ai_de_xuat),
      thuc_the: chu(x.thuc_the),
      hanh_dong: chu(x.hanh_dong),
      tham_so: thamSoHopLe ? x.tham_so : null,
      ly_do: chu(x.ly_do),
      luc: chu(x.luc),
      het_han: chu(x.het_han),
      bam: typeof x.bam === 'string' ? x.bam : '',
    });
  }

  return { ds, coLoi };
}

function tenViec(x) {
  return noiChu(x.hanh_dong, x.thuc_the) || 'Không rõ hành động';
}

// Không bỏ các giá trị bằng không, sai hoặc rỗng.
// Giá trị lồng nhau vẫn được hiện đầy đủ để kiểm tra trước khi duyệt.
function chuThamSo(giaTri) {
  if (giaTri === null) return 'Không có giá trị';
  if (giaTri === true) return 'Có';
  if (giaTri === false) return 'Không';

  if (typeof giaTri === 'string') {
    if (!giaTri.length) return 'Chuỗi rỗng';
    if (!giaTri.trim() || giaTri !== giaTri.trim()) {
      return JSON.stringify(giaTri);
    }
    return giaTri;
  }

  if (typeof giaTri === 'number') return String(giaTri);
  return JSON.stringify(giaTri);
}

// Mỗi lần gọi tạo một phần tử riêng cho danh sách hoặc hộp xác nhận.
function veThamSo(thamSo) {
  if (thamSo === null) {
    return h('div', { class: 'kn-han' },
      'Không đọc được tham số của hành động.');
  }

  const cacMuc = Object.entries(thamSo);
  if (!cacMuc.length) return null;

  const ds = h('dl', { class: 'kn-tham-so' });

  for (const [ten, giaTri] of cacMuc) {
    const nhan = h('dt', {});
    const noiDung = h('dd', {});

    nhan.textContent = ten || 'Tên trống';
    noiDung.textContent = chuThamSo(giaTri);

    ds.append(h('div', { class: 'kn-tham-so-dong' }, nhan, noiDung));
  }

  return ds;
}

function duThongTinDuyet(x) {
  return !!(x.ai_de_xuat && x.thuc_the && x.hanh_dong)
    && x.tham_so !== null;
}

// Đối chiếu cả nội dung đã hiện, không chỉ mã đề xuất.
function cungDeXuat(a, b) {
  return !!a && !!b
    && a.id === b.id
    && a.bam === b.bam
    && a.ai_de_xuat === b.ai_de_xuat
    && a.hanh_dong === b.hanh_dong
    && a.thuc_the === b.thuc_the
    && a.ly_do === b.ly_do
    && a.het_han === b.het_han
    && JSON.stringify(a.tham_so) === JSON.stringify(b.tham_so);
}

function quanLyPheDuyet(t) {
  const dat = t.phan();
  const hangCho = new Map();
  const daXuLy = new Set();
  const dangXacNhan = new Set();
  let coLoiBanGhi = false;
  let soLuotDocLai = 0;

  const ghiChu = canhBao(
    'Có đề xuất thiếu mã hoặc trùng mã. Những đề xuất đó không thể xử lý tại đây.',
  );

  const dsCho = danhSach({
    ma: 'kn-phe-duyet',
    tim: 'Tìm người đề xuất hoặc hành động',
    khoa: (x) => x.id,
    chuTim: (x) => [
      x.ai_de_xuat, x.hanh_dong, x.thuc_the, x.ly_do,
      ...Object.entries(x.tham_so || {}).map(([ten, giaTri]) => (
        `${ten} ${chuThamSo(giaTri)}`
      )),
    ].join(' '),
    veDong: (x) => {
      const coNoiDung = duThongTinDuyet(x);
      const duyet = nut('Duyệt', (el) => xuLy(x, true, el), 'nut-chinh');
      const tuChoi = nut('Từ chối', (el) => xuLy(x, false, el), 'nut-nguy');

      duyet.disabled = !coNoiDung;

      const thongTin = h('div', { class: 'kn-de-xuat-chu' },
        h('strong', {}, tenViec(x)),
        h('span', { class: 'chu-phu' },
          `Người đề xuất: ${x.ai_de_xuat || 'Không rõ'}`),
        veThamSo(x.tham_so),
        x.ly_do ? h('span', {}, x.ly_do) : null,
        h('span', { class: 'kn-han' },
          x.het_han ? `Hết hạn: ${gio(x.het_han)}` : 'Không rõ thời hạn'),
        !coNoiDung && x.tham_so !== null
          ? h('span', { class: 'kn-han' }, 'Thiếu thông tin để duyệt.')
          : null);

      return h('div', { class: 'kn-de-xuat' },
        thongTin,
        h('div', { class: 'kn-tac-vu kn-nut-duyet' }, tuChoi, duyet));
    },
  });

  const khoiCho = h('section', { class: 'the kn-khoi kn-cho-duyet' },
    h('h2', {}, 'Chờ duyệt'),
    ghiChu,
    dsCho.phanTu);

  function ve() {
    if (!t.con()) return;

    if (!hangCho.size && !coLoiBanGhi) {
      dat();
      return;
    }

    ghiChu.hidden = !coLoiBanGhi;
    dsCho.phanTu.hidden = !hangCho.size;
    dsCho.dat([...hangCho.values()]);
    dat(khoiCho);
  }

  const nap = t.doc(dat, 'api/phe-duyet', (j) => {
    const ketQua = docHangCho(j);
    coLoiBanGhi = ketQua.coLoi;
    hangCho.clear();

    for (const x of ketQua.ds) {
      if (!daXuLy.has(x.id)) hangCho.set(x.id, x);
    }

    ve();
  }, {
    chuCho: 'Đang kiểm tra việc chờ duyệt…',
    an: () => {
      hangCho.clear();
    },
  });

  async function docLai() {
    if (!t.con()) return;
    soLuotDocLai++;
    try {
      await nap(true);
    } finally {
      soLuotDocLai--;
    }
  }

  async function xuLy(x, dongY, el) {
    const khoa = `phe-duyet:${x.id}`;
    if (!t.con() || dangXacNhan.has(x.id)) return;

    if (soLuotDocLai || t.dangGhi(khoa)) {
      toast('Đang kiểm tra lại việc chờ duyệt.');
      return;
    }

    const hienTai = hangCho.get(x.id);
    if (!cungDeXuat(hienTai, x)) {
      toast('Đề xuất đã thay đổi. Hãy xem lại.');
      return;
    }

    if (dongY && !duThongTinDuyet(x)) return;

    const hetHan = Date.parse(x.het_han);
    if (Number.isFinite(hetHan) && hetHan <= Date.now()) {
      toast('Đề xuất đã đến thời hạn. Đang kiểm tra lại.');
      await docLai();
      return;
    }

    dangXacNhan.add(x.id);

    let xacNhan;
    try {
      xacNhan = await t.xacNhan({
        ten: dongY ? 'Duyệt hành động?' : 'Từ chối hành động?',
        chu: h('div', { class: 'kn-xac-nhan' },
          h('strong', {}, tenViec(x)),
          h('p', {}, `Người đề xuất: ${x.ai_de_xuat || 'Không rõ'}`),
          veThamSo(x.tham_so),
          x.ly_do ? h('p', {}, x.ly_do) : null,
          x.het_han ? h('p', {}, `Hết hạn: ${gio(x.het_han)}`) : null,
          h('p', {}, dongY
            ? 'Máy chủ sẽ thực hiện hành động này. Không có thao tác hoàn tác.'
            : 'Đề xuất sẽ bị xoá khỏi hàng chờ. Hành động sẽ không được thực hiện.')),
        nut: dongY ? 'Duyệt' : 'Từ chối',
        nguyHiem: true,
      });
    } finally {
      dangXacNhan.delete(x.id);
    }

    if (!xacNhan || !t.con()) return;

    if (soLuotDocLai || !cungDeXuat(hangCho.get(x.id), x)) {
      toast('Đề xuất không còn giống lúc bạn xem. Hãy kiểm tra lại.');
      return;
    }

    if (Number.isFinite(hetHan) && hetHan <= Date.now()) {
      toast('Đề xuất đã đến thời hạn. Đang kiểm tra lại.');
      await docLai();
      return;
    }

    await t.ghi(el, khoa, async () => {
      const duong = `api/phe-duyet/${maDuong(x.id)}/${dongY ? 'duyet' : 'tu-choi'}`;

      try {
        const j = dongY
          ? await goi(duong, 'POST', x.bam ? { bam: x.bam } : {})
          : await goi(duong, 'POST');

        if (!t.con()) return;

        if (j?.ok !== true || j.id !== x.id
          || (!dongY && j.da_tu_choi !== true)) {
          throw new Error('Máy chủ chưa xác nhận kết quả.');
        }

        daXuLy.add(x.id);
        hangCho.delete(x.id);
        ve();
        toast(dongY ? 'Máy chủ đã xử lý yêu cầu duyệt.' : 'Đã từ chối đề xuất.');
      } catch (e) {
        if (!t.con()) return false;

        if (Number(e?.ma) === 409) {
          toast('Đề xuất hoặc hành động đã thay đổi. Đang đọc lại hàng chờ.');
        } else if (Number(e?.ma) === 404) {
          toast('Đề xuất không còn hoặc đã hết hạn.');
        } else {
          toast(thongDiep(e));
        }

        // Máy chủ có thể đã lấy mục khỏi hàng chờ trước khi gặp lỗi.
        await docLai();
        return false;
      }
    });
  }

  void nap();
}

function quanLyThongBao(t) {
  const dat = t.phan();
  let suKien = new Map();
  let kenh = new Map();
  let coTheThem = [];
  let luotDoc = 0;

  function tenNoiNhan(d) {
    const x = kenh.get(khoaDich(d));
    if (!x) return noiChu(d.kenh_id, d.module);

    const ten = tenDich(x);
    const trung = [...kenh.values()].some((m) => (
      khoaDich(m) !== khoaDich(x) && tenDich(m) === ten
    ));

    return trung ? noiChu(ten, x.kenh_id) : ten;
  }

  function coDichDung(x) {
    return x.dich.some((d) => d.hop_le);
  }

  function canChon(x) {
    return x.bat && !coDichDung(x);
  }

  function danhSachDich(x) {
    if (!x.dich.length) return 'Chưa chọn nơi nhận';
    return x.dich.map((d) => {
      const ten = tenNoiNhan(d);
      return d.hop_le ? ten : `${ten} (không hợp lệ)`;
    }).join(', ');
  }

  function benPhai(x) {
    if (canChon(x)) {
      return h('span', { class: 'kn-chon-noi' }, 'Chọn nơi nhận');
    }

    return h('span', { class: 'kn-chu-nhan' }, 'Chỉnh');
  }

  function thongTinTin(x) {
    return h('span', { class: 'kn-tin-phu' },
      h('span', {}, `Gửi tới: ${danhSachDich(x)}`),
      lanGuiCuoi(x),
      canChon(x)
        ? h('span', { class: 'kn-han' },
          'Đang bật nhưng chưa có nơi nhận hợp lệ.')
        : null);
  }

  function huyDoiO() {
    // Báo cho ô tích chung trở về trạng thái đã lưu, không hiện lỗi giả.
    throw new DOMException('Giữ lựa chọn đã lưu.', 'AbortError');
  }

  function veDong(x, cu) {
    const dong = cu || h('div', { class: 'kn-dong-tin' });
    dong.classList.toggle('kn-thieu-dich', canChon(x));

    const gtCu = dong.dataset.bat;
    const oCu = dong.querySelector('.kn-bat');
    const matTieuDiem = oCu?.contains(document.activeElement);
    const nhanBat = `Bật thông báo ${tenTin(x)}`;

    if (!oCu || gtCu !== String(x.bat)) {
      // Tên loại tin đã hiện ở nút bên cạnh.
      const tich = oTich({
        gt: x.bat,
        doi: async (bat) => {
          const moi = suKien.get(x.ma);
          if (!t.con() || !moi) huyDoiO();

          if (bat && !coDichDung(moi)) {
            moSua(moi, { bat: true });
            huyDoiO();
          }

          if (moi.dich.some((d) => !d.hop_le)) {
            moSua(moi, { bat });
            huyDoiO();
          }

          const thanhCong = await luuTin(null, moi, bat, moi.dich);
          if (!thanhCong) huyDoiO();

          // Lần đọc lại có thể cho thấy trạng thái hiệu lực khác.
          if (suKien.get(x.ma)?.bat !== bat) huyDoiO();
          return true;
        },
      });

      tich.classList.add('kn-bat');

      const oBat = tich.querySelector('input[type="checkbox"]');
      oBat.setAttribute('aria-label', nhanBat);

      // Ô tích vẫn nằm trong nhãn thật và giữ nguyên vùng bấm.
      const vungChu = tich.querySelector('.o-tich-chu');
      if (vungChu) vungChu.hidden = true;

      if (oCu) oCu.replaceWith(tich);
      else dong.prepend(tich);
      dong.dataset.bat = String(x.bat);

      if (matTieuDiem) {
        oBat.focus({ preventScroll: true });
      }
    } else {
      // Tên có thể đổi dù trạng thái bật tắt vẫn giữ nguyên.
      const oBat = oCu.querySelector('input[type="checkbox"]');
      if (oBat && oBat.getAttribute('aria-label') !== nhanBat) {
        oBat.setAttribute('aria-label', nhanBat);
      }
    }

    const thongTin = hangMuc({
      ten: tenTin(x),
      phu: thongTinTin(x),
      phai: benPhai(x),
      trangThai: canChon(x) ? 'cho' : undefined,
      bam: () => {
        const moi = suKien.get(x.ma);
        if (moi) moSua(moi);
      },
    });

    const nutCu = dong.querySelector('button.hang-muc');
    if (nutCu) {
      nutCu.replaceChildren(...thongTin.childNodes);
      nutCu.className = thongTin.className;
    } else {
      dong.append(thongTin);
    }

    return dong;
  }

  const danhMuc = danhSach({
    ma: 'kn-thong-bao',
    tim: 'Tìm loại tin hoặc nơi nhận',
    khoa: (x) => x.ma,
    chuTim: (x) => `${x.ma} ${tenTin(x)} ${danhSachDich(x)}`,
    chuKy: (x) => JSON.stringify([x, x.dich.map(tenNoiNhan)]),
    veDong,
    rong: 'Chưa có loại tin nào được liệt kê.',
  });

  const them = nut('Thêm loại tin', () => moThem(), 'nut-chinh');
  const khoiTin = h('section', { class: 'the kn-khoi kn-thong-bao' },
    h('div', { class: 'kn-dau-khoi' },
      h('h2', {}, 'Loại tin'),
      them),
    danhMuc.phanTu);

  function ve() {
    if (!t.con()) return;
    them.hidden = !coTheThem.length;
    danhMuc.dat([...suKien.values()]);
    dat(khoiTin);
  }

  const nap = t.doc(dat, 'api/thong-bao', (j) => {
    const moi = new Map();
    const cacKenh = docKenh(j?.kenh);

    for (const x of mang(j?.su_kien)) {
      const tin = docSuKien(x);
      moi.set(tin.ma, tin);
    }

    const coThe = [...new Set(mang(j?.co_the_them)
      .filter((ma) => chu(ma) && !moi.has(ma)))];

    suKien = moi;
    kenh = cacKenh;
    coTheThem = coThe;
    luotDoc++;
    ve();
  }, {
    chuCho: 'Đang đọc cài đặt thông báo…',
    an: () => {
      suKien.clear();
      kenh.clear();
      coTheThem = [];
      luotDoc++;
    },
  });

  function chuaDoi(x, laMoi) {
    if (laMoi) return !suKien.has(x.ma) && coTheThem.includes(x.ma);
    const hienTai = suKien.get(x.ma);
    return hienTai && dauHieuCaiDat(hienTai) === dauHieuCaiDat(x);
  }

  function dongHop(p, cha) {
    if (p?.dangHien()) p.dong();
    if (cha?.dangHien()) cha.dong();
  }

  async function luuTin(el, x, bat, ds, p = null, cha = null, laMoi = false) {
    if (!t.con() || (p && !p.dangHien())) return false;

    if (!chuaDoi(x, laMoi)) {
      toast('Cài đặt đã thay đổi. Hãy mở lại loại tin này.');
      return false;
    }

    const cacDich = new Map();
    for (const d of ds) {
      if (!chu(d?.module) || !chu(d?.kenh_id)) continue;
      cacDich.set(khoaDich(d), {
        module: d.module,
        kenh_id: d.kenh_id,
      });
    }

    if (bat && !cacDich.size) {
      toast('Hãy chọn ít nhất một nơi nhận trước khi bật.');
      return false;
    }

    if (cacDich.size > 20) {
      toast('Mỗi loại tin chỉ được chọn tối đa 20 nơi nhận.');
      return false;
    }

    return t.ghi(el, `thong-bao:${x.ma}`, async () => {
      const j = await goi(
        `api/thong-bao/${maDuong(x.ma)}`,
        'PUT',
        { bat, dich: [...cacDich.values()] },
      );

      if (!t.con()) return false;
      if (j?.ma !== x.ma || typeof j.bat !== 'boolean'
        || !Array.isArray(j.dich)) {
        throw new Error('Máy chủ chưa trả về cài đặt đã lưu.');
      }

      dongHop(p, cha);
      toast(laMoi ? 'Đã thêm loại tin.' : 'Đã lưu cài đặt thông báo.');

      // Đọc lại để lấy nguồn, tình trạng đích và kết quả gửi thực tế.
      await nap(true);
      return t.con();
    });
  }

  async function dungChung(x, p, el) {
    if (!t.con() || !p.dangHien() || x.nguon !== 'rieng') return;

    const dongY = await t.xacNhan({
      ten: 'Dùng cài đặt chung?',
      chu: `Xoá cài đặt riêng của “${tenTin(x)}”? Đây không phải là tắt thông báo. Loại tin này có thể được gửi trở lại theo cài đặt chung.`,
      nut: 'Dùng chung',
    });

    if (!dongY || !p.dangHien()) return;

    if (!chuaDoi(x, false)) {
      toast('Cài đặt đã thay đổi. Hãy mở lại loại tin này.');
      return;
    }

    await t.ghi(el, `thong-bao:${x.ma}`, async () => {
      const j = await goi(`api/thong-bao/${maDuong(x.ma)}`, 'DELETE');
      if (!t.con()) return;

      if (j?.ok !== true) {
        throw new Error('Máy chủ chưa xác nhận xoá cài đặt riêng.');
      }

      if (p.dangHien()) p.dong();
      toast('Đã xoá cài đặt riêng.');
      await nap(true);
    });
  }

  function moSua(x, tuyChon = {}) {
    if (!t.con()) return;

    const {
      bat: batBanDau = x.bat,
      laMoi = false,
      cha = null,
    } = tuyChon;

    const khoa = `thong-bao:${x.ma}`;
    if (t.dangGhi(khoa)) {
      toast('Loại tin này đang được cập nhật.');
      return;
    }

    const phienMo = luotDoc;
    let p;
    let bat = batBanDau;
    const daChon = new Map();
    const khongHopLe = [];
    const noiNhan = new Map(kenh);

    for (const d of x.dich) {
      const id = khoaDich(d);
      if (!d.hop_le) {
        khongHopLe.push(d);
        continue;
      }

      // Giữ đích đang hợp lệ kể cả khi tiện ích tạm thiếu trong danh sách đọc.
      const muc = kenh.get(id) || {
        module: d.module,
        kenh_id: d.kenh_id,
        ten: '',
        bot: '',
      };
      daChon.set(id, muc);
      if (!noiNhan.has(id)) noiNhan.set(id, muc);
    }

    const nhac = h('div', {
      class: 'kn-nhac-chon',
      role: 'status',
      'aria-live': 'polite',
    });

    const luu = nut('Lưu', async (el) => {
      if (!p?.dangHien()) return;

      if (bat && !daChon.size) {
        toast('Hãy chọn ít nhất một nơi nhận.');
        return;
      }

      if (phienMo !== luotDoc && !chuaDoi(x, laMoi)) {
        toast('Cài đặt đã thay đổi. Hãy mở lại loại tin này.');
        return;
      }

      if (khongHopLe.length) {
        const dongY = await t.xacNhan({
          ten: 'Bỏ nơi nhận không hợp lệ?',
          chu: `Khi lưu “${tenTin(x)}”, các nơi nhận sau sẽ không được giữ: ${khongHopLe.map(tenNoiNhan).join(', ')}.`,
          nut: 'Lưu',
        });
        if (!dongY || !p.dangHien()) return;
      }

      await luuTin(el, x, bat, [...daChon.values()], p, cha, laMoi);
    }, 'nut-chinh');

    function veNhac() {
      const thieu = bat && !daChon.size;
      nhac.classList.toggle('kn-han', thieu || daChon.size > 20);
      nhac.textContent = thieu
        ? 'Hãy chọn nơi nhận trước khi bật.'
        : `Đã chọn ${daChon.size} trên tối đa 20 nơi nhận.`;
      luu.disabled = thieu || daChon.size > 20;
    }

    function taoO(d) {
      const id = khoaDich(d);
      const nhan = d.ten || d.kenh_id;
      const phu = noiChu(
        d.module,
        d.bot,
        d.ten && d.ten !== d.kenh_id ? d.kenh_id : '',
      );

      return oTich({
        nhan,
        phu,
        gt: daChon.has(id),
        doi: (chon) => {
          if (chon && !daChon.has(id) && daChon.size >= 20) {
            throw new Error('Đã chọn đủ 20 nơi nhận. Hãy bỏ bớt trước.');
          }
          if (chon) daChon.set(id, d);
          else daChon.delete(id);
          veNhac();
        },
      });
    }

    const oBat = oTich({
      nhan: 'Bật thông báo',
      gt: bat,
      doi: (v) => {
        bat = v;
        veNhac();
      },
    });

    const luaChon = [...noiNhan.values()];
    const vungChon = h('div', { class: 'kn-dich-thong-bao' });

    if (!luaChon.length) {
      vungChon.append(trong(
        'Chưa có nơi nhận nào được liệt kê. Hãy kiểm tra cài đặt kênh.',
      ));
    } else if (luaChon.length <= 8) {
      vungChon.append(nhomTich([{
        ten: 'Nơi nhận',
        muc: luaChon.map(taoO),
      }]));
    } else {
      const ds = danhSach({
        ma: 'kn-chon-dich-thong-bao',
        tim: 'Tìm nơi nhận, bot hoặc kênh',
        khoa: khoaDich,
        chuTim: (d) => `${d.ten} ${d.bot} ${d.module} ${d.kenh_id}`,
        veDong: taoO,
        rong: 'Chưa có nơi nhận.',
      });
      ds.dat(luaChon);
      vungChon.append(h('h3', {}, 'Nơi nhận'), ds.phanTu);
    }

    const than = h('div', { class: 'kn-bieu-mau' },
      h('div', { class: 'kn-ten-loai-tin' }, tenTin(x)),
      oBat,
      khongHopLe.length
        ? canhBao(`Nơi nhận không còn hợp lệ: ${khongHopLe.map(tenNoiNhan).join(', ')}.`)
        : null,
      nhac,
      vungChon);

    if (!laMoi && x.nguon === 'rieng') {
      than.append(h('div', { class: 'kn-dung-chung' },
        nut('Dùng cài đặt chung', (el) => dungChung(x, p, el)),
        h('p', { class: 'chu-phu' },
          'Xoá cài đặt riêng, không phải tắt thông báo. Tin có thể được gửi trở lại.')));
    }

    veNhac();

    p = t.hop({
      ten: laMoi ? 'Thêm loại tin' : 'Nơi nhận thông báo',
      than,
      chan: luu,
    }, cha);

    p?.khiRa(() => {
      daChon.clear();
      noiNhan.clear();
    });
  }

  function moThem() {
    if (!t.con() || !coTheThem.length) return;
    let p;

    const ds = danhSach({
      ma: 'kn-them-loai-tin',
      tim: 'Tìm loại tin',
      khoa: (x) => x.ma,
      chuTim: (x) => x.ma,
      hang: (x) => ({
        ten: x.ma,
        phai: h('span', { class: 'kn-chu-nhan' }, 'Chọn'),
      }),
      bam: (x) => {
        if (!p?.dangHien()) return;

        if (!coTheThem.includes(x.ma)) {
          toast('Loại tin này không còn trong danh sách có thể thêm.');
          return;
        }

        moSua({
          ma: x.ma,
          ten: '',
          bat: false,
          dich: [],
          lan_cuoi: null,
        }, {
          laMoi: true,
          bat: true,
          cha: p,
        });
      },
    });

    ds.dat(coTheThem.map((ma) => ({ ma })));
    p = t.hop({
      ten: 'Thêm loại tin',
      phu: 'Chọn loại tin của tiện ích muốn nhận thông báo.',
      than: ds.phanTu,
    });
  }

  void nap();
}

export function ve(cho, nguCanh) {
  const t = taoTrang(cho, nguCanh);
  quanLyPheDuyet(t);
  quanLyThongBao(t);
  return t.don;
}
