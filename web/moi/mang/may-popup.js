// Thông tin và lệnh của từng máy trong mạng.
import {
  h, hangMuc, oXo, bieuTuong, toast,
} from '../bo-phan.js';
import {
  NHOM_MAY, co, hopLe, giaTri, nut, tocDo, ngayGio,
  thoiLuong, nhapTocDo, oNhapSo,
} from './chung.js';

function thongTin(ten, giaTri) {
  if (giaTri === null || giaTri === undefined || giaTri === '') return null;
  return hangMuc({
    ten,
    phai: h('span', { class: 'mg-gia-tri' }, giaTri),
  });
}

function tenMay(m) {
  return m.ten || m.mac || 'Máy trong mạng';
}

function chanConLai(tb) {
  if (!hopLe(tb)) return '';
  const giay = tb.thuoc_tinh?.chan_con_lai_giay;
  if (!Number.isFinite(giay) || giay < 0) return '';
  return thoiLuong(giay);
}

function thongTinMay(m, router) {
  const a = router?.thuoc_tinh || {};
  const gioiHan = hopLe(router) ? a.gioi_han_mbit : null;
  const conLai = chanConLai(router);
  const tenTuKhai = [...new Set(
    [...m.cacRouter, ...m.cacWifi]
      .map((tb) => String(tb.thuoc_tinh?.ten_may_tu_khai || '').trim())
      .filter((ten) => ten && ten !== m.ten),
  )];
  const cacDong = [
    m.ten !== m.mac ? thongTin('MAC', m.mac) : null,
    thongTin('Địa chỉ IP', m.diaChi.join(', ')),
    thongTin('Tên máy tự khai', tenTuKhai.join(', ')),
    thongTin('Cổng', a.cong),
    thongTin('Băng tần WiFi', m.bangTan),
    thongTin('Mức sóng', m.song !== null ? `${m.song} dBm` : ''),
    thongTin('Nhóm máy', a.nhom_may),
    thongTin('Lần cuối thấy', ngayGio(a.lan_cuoi_thay)),
    thongTin('Nhận', m.coNhan ? tocDo(m.nhan) : ''),
    thongTin('Gửi', m.coGui ? tocDo(m.gui) : ''),
    thongTin('Thời gian chặn còn lại', conLai),
  ];
  if (gioiHan) {
    if (Number.isFinite(gioiHan.tai_xuong)) {
      cacDong.push(thongTin('Giới hạn tải xuống',
        gioiHan.tai_xuong === 0 ? 'Không giới hạn' : tocDo(gioiHan.tai_xuong)));
    }
    if (Number.isFinite(gioiHan.tai_len)) {
      cacDong.push(thongTin('Giới hạn tải lên',
        gioiHan.tai_len === 0 ? 'Không giới hạn' : tocDo(gioiHan.tai_len)));
    }
  }
  if (a.ghi_chu && !gioiHan && !conLai && a.ghi_chu !== a.nhom_may) {
    cacDong.push(thongTin('Ghi chú', a.ghi_chu));
  }
  return h('div', { class: 'mg-thong-tin-may' }, cacDong);
}

function tenVaDiaChi(m) {
  return h('div', { class: 'mg-ten-va-dia-chi' },
    h('strong', {}, tenMay(m)),
    m.mac && m.mac !== m.ten ? h('span', { class: 'chu-phu' }, m.mac) : null);
}

function bangChonNhom(tb, nhan = 'Nhóm máy') {
  const hienTai = tb.thuoc_tinh?.nhom_may;
  const nhomCu = NHOM_MAY.includes(hienTai) ? hienTai : '';
  const goc = oXo({
    nhan,
    muc: [
      { gt: '', chu: nhomCu ? `Giữ nhóm ${nhomCu}` : 'Giữ như cũ' },
      ...NHOM_MAY.map((ten) => ({ gt: ten, chu: ten })),
    ],
    gt: '',
  });
  const sel = goc.querySelector('select');
  return { goc, sel };
}

function moDatTen(v, hop, m, tb) {
  const tenCu = m.ten === m.mac ? '' : m.ten;
  const o = h('input', {
    type: 'text', class: 'o-nhap', name: 'ten', value: tenCu,
    required: true, autocomplete: 'off', placeholder: 'Nhập tên máy',
  });
  const luu = nut('Lưu tên', async (n) => {
    const ten = o.value.trim();
    o.setCustomValidity('');
    if (!ten) o.setCustomValidity('Hãy nhập tên máy.');
    else if ([...ten].length > 60) o.setCustomValidity('Tên dài tối đa 60 ký tự.');
    if (!o.reportValidity()) return;
    await v.gui(n, tb, 'dat_ten', { ten }, {
      ten: tenMay(m), nhan: 'Lưu tên',
      chu: `Tên trên router sẽ đổi thành “${ten}”.`, hop,
    });
  }, 'nut-chinh');
  o.addEventListener('input', () => o.setCustomValidity(''));
  o.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' && !e.isComposing) {
      e.preventDefault();
      luu.click();
    }
  });
  hop.vao({
    ten: 'Đặt tên máy',
    than: h('div', { class: 'mg-cum' },
      tenVaDiaChi(m),
      h('label', { class: 'mg-truong' },
        h('span', { class: 'nhan-o' }, 'Tên mới'), o),
      h('p', { class: 'chu-phu' }, 'Tên dài tối đa 60 ký tự.')),
    chan: [luu],
  });
}

function moXepNhom(v, hop, m, tb) {
  const nhomCu = tb.thuoc_tinh?.nhom_may;
  const chon = oXo({
    nhan: 'Nhóm',
    muc: [
      { gt: '', chu: 'Chọn nhóm' },
      ...NHOM_MAY.map((ten) => ({ gt: ten, chu: ten })),
    ],
    gt: NHOM_MAY.includes(nhomCu) ? nhomCu : '',
  });
  const sel = chon.querySelector('select');
  sel.required = true;
  const luu = nut('Xếp nhóm', async (n) => {
    if (!sel.reportValidity() || !NHOM_MAY.includes(sel.value)) return;
    const nhom = sel.value;
    await v.gui(n, tb, 'xep_nhom', { nhom }, {
      ten: tenMay(m), nhan: 'Xếp nhóm',
      chu: `Máy sẽ vào nhóm “${nhom}”. `
        + 'Tốc độ của nhóm sẽ thay giới hạn riêng. '
        + 'Việc này không tự cho phép máy ra mạng.',
      hop,
    });
  }, 'nut-chinh');
  hop.vao({
    ten: 'Xếp nhóm máy',
    than: h('div', { class: 'mg-cum' },
      tenVaDiaChi(m), chon,
      h('p', { class: 'chu-phu' },
        'Máy sẽ dùng giới hạn tốc độ của nhóm. '
        + 'Việc này không tự cho phép máy ra mạng.')),
    chan: [luu],
  });
}

function moChoPhep(v, hop, m, tb) {
  const chon = bangChonNhom(tb);
  const conLai = chanConLai(tb);
  const choPhep = nut('Cho phép', async (n) => {
    const nhom = chon.sel.value;
    const thamSo = nhom ? { nhom } : {};
    await v.gui(n, tb, 'cho_phep', thamSo, {
      ten: tenMay(m), nhan: 'Cho phép',
      chu: 'Máy được ra Internet. Router sẽ gỡ chặn riêng.'
        + (nhom ? ` Máy sẽ vào nhóm “${nhom}”.` : ''),
      hop,
    });
  }, 'nut-chinh');
  hop.vao({
    ten: 'Cho phép ra mạng',
    than: h('div', { class: 'mg-cum' },
      tenVaDiaChi(m),
      conLai ? h('p', {}, `Thời gian chặn còn lại: ${conLai}.`) : null,
      chon.goc,
      h('p', { class: 'chu-phu' },
        'Nếu không chọn nhóm mới, máy sẽ giữ nhóm cũ. '
        + 'Máy thuộc nhóm Dùng nhờ sẽ được tính lại hạn.')),
    chan: [choPhep],
  });
}

function moGioiHan(v, hop, m, tb) {
  const toc = nhapTocDo(hopLe(tb) ? tb.thuoc_tinh?.gioi_han_mbit : null);
  const luu = nut('Lưu giới hạn', async (n) => {
    const thamSo = toc.lay();
    if (!thamSo) return;
    const xuong = thamSo.tai_xuong === 0 ? 'không giới hạn' : tocDo(thamSo.tai_xuong);
    const len = thamSo.tai_len === 0 ? 'không giới hạn' : tocDo(thamSo.tai_len);
    await v.gui(n, tb, 'gioi_han_toc_do', thamSo, {
      ten: tenMay(m), nhan: 'Lưu giới hạn',
      chu: `Tải xuống: ${xuong}. Tải lên: ${len}.`, hop,
    });
  }, 'nut-chinh');
  hop.vao({
    ten: 'Giới hạn tốc độ',
    than: h('div', { class: 'mg-cum' }, tenVaDiaChi(m), toc.goc),
    chan: [luu],
  });
}

function mocSangMai() {
  const sangMai = new Date();
  sangMai.setDate(sangMai.getDate() + 1);
  sangMai.setHours(6, 0, 0, 0);
  return sangMai.getTime();
}

function phutToiMoc(moc) {
  return Math.ceil((moc - Date.now()) / 60000);
}

function moChan(v, hop, m, tb) {
  const rieng = oNhapSo({
    nhan: 'Số phút chặn', ten: 'phut', min: 1, max: 43200,
  });
  rieng.goc.hidden = true;
  rieng.o.disabled = true;
  const kieu = oXo({
    nhan: 'Thời hạn',
    muc: [
      { gt: 'gio', chu: '1 giờ' },
      { gt: 'sang', chu: 'Tới 6 giờ sáng mai' },
      { gt: 'mai', chu: 'Tới khi mở lại' },
      { gt: 'phut', chu: 'Nhập số phút' },
    ],
    gt: 'gio',
    doi: (gt) => {
      const nhap = gt === 'phut';
      rieng.goc.hidden = !nhap;
      rieng.o.disabled = !nhap;
      if (nhap) rieng.o.focus({ preventScroll: true });
    },
  });
  const sel = kieu.querySelector('select');
  const chan = nut('Chặn', async (n) => {
    let layPhut;
    let han;
    switch (sel.value) {
      case 'gio':
        layPhut = () => 60;
        han = 'trong 1 giờ';
        break;
      case 'sang': {
        const moc = mocSangMai();
        layPhut = () => phutToiMoc(moc);
        han = 'tới 6 giờ sáng mai';
        break;
      }
      case 'mai':
        layPhut = () => 0;
        han = 'tới khi cho phép lại';
        break;
      case 'phut': {
        if (!rieng.o.reportValidity()) return;
        const phut = rieng.o.valueAsNumber;
        layPhut = () => phut;
        han = `trong ${phut} phút`;
        break;
      }
      default:
        return;
    }
    const phutDuKien = layPhut();
    // phut: 0 chỉ có nghĩa «tới khi mở lại»; mốc sáng mai đã qua
    // thì phải từ chối, không được biến thành chặn vô hạn.
    if (sel.value === 'sang' && phutDuKien <= 0) {
      toast('Mốc 6 giờ sáng mai đã qua. Hãy chọn thời hạn khác.');
      return;
    }
    if (!Number.isInteger(phutDuKien) || phutDuKien < 0 || phutDuKien > 43200) {
      toast('Thời gian chặn không hợp lệ.');
      return;
    }
    await v.gui(n, tb, 'chan', () => {
      const phut = layPhut();
      if (sel.value === 'sang' && phut <= 0) {
        throw new Error('Mốc 6 giờ sáng mai đã qua. Hãy chọn thời hạn khác.');
      }
      if (!Number.isInteger(phut) || phut < 0 || phut > 43200) {
        throw new Error('Thời gian chặn không hợp lệ.');
      }
      return { phut };
    }, {
      ten: tenMay(m), nhan: 'Chặn',
      chu: `Máy sẽ bị chặn Internet ${han}. `
        + 'Router sẽ cắt các kết nối IPv4 đang mở của máy này.',
      hoiThem: true, hop,
    });
  }, 'nut-nguy-dam');
  hop.vao({
    ten: 'Chặn Internet',
    than: h('div', { class: 'mg-cum' },
      tenVaDiaChi(m), kieu, rieng.goc,
      h('p', { class: 'chu-phu' },
        'Máy sẽ mất Internet. Các kết nối IPv4 đang mở sẽ bị cắt.')),
    chan: [chan],
  });
}

function moViecKhac(v, hop, m, tb) {
  const viec = h('div', { class: 'mg-cum mg-viec-khac' });
  if (co(tb, 'dat_ten')) {
    viec.append(nut('Đặt tên máy', () => moDatTen(v, hop, m, tb)));
  }
  if (co(tb, 'xep_nhom')) {
    viec.append(nut('Xếp nhóm', () => moXepNhom(v, hop, m, tb)));
  }
  if (co(tb, 'xoa_khoi_router')) {
    viec.append(nut('Xoá khỏi router', async (n) => {
      await v.gui(n, tb, 'xoa_khoi_router', {}, {
        ten: tenMay(m), nhan: 'Xoá khỏi router',
        chu: 'Router sẽ xoá bản ghi cấp địa chỉ của máy này. '
          + 'Máy có thể mất kết nối. Khi vào lại, máy sẽ được coi là máy mới. '
          + 'Không thể khôi phục bản ghi cũ bằng thao tác này.',
        hoiThem: true, hop,
      });
    }, 'nut-nguy'));
  }
  hop.vao({
    ten: 'Việc khác',
    than: h('div', { class: 'mg-cum' }, tenVaDiaChi(m), viec),
  });
}

function nutKhac(v, hop, m, tb) {
  const n = nut(bieuTuong('ba-cham'), () => moViecKhac(v, hop, m, tb), 'nut-icon');
  n.setAttribute('aria-label', `Việc khác của ${tenMay(m)}`);
  n.title = 'Việc khác';
  return n;
}

function cacLenh(v, hop, m, tb) {
  if (!tb || !tb.tinh_nang?.length) return null;
  const ds = h('div', { class: 'mg-viec mg-lenh-may' });
  if (co(tb, 'cho_phep')) {
    const quyen = hopLe(tb) ? tb.thuoc_tinh?.quyen_ra_mang : null;
    const nhan = quyen === 'chan' || quyen === 'tu_choi_dia_chi'
      ? 'Cho phép lại' : 'Cho phép';
    ds.append(nut(nhan, () => moChoPhep(v, hop, m, tb),
      quyen === 'duoc_phep' ? '' : 'nut-chinh'));
  }
  if (co(tb, 'gioi_han_toc_do')) {
    ds.append(nut('Giới hạn tốc độ', () => moGioiHan(v, hop, m, tb)));
  }
  if (co(tb, 'chan')) {
    ds.append(nut('Chặn', () => moChan(v, hop, m, tb), 'nut-nguy'));
  }
  if (['dat_ten', 'xep_nhom', 'xoa_khoi_router'].some((ma) => co(tb, ma))) {
    ds.append(nutKhac(v, hop, m, tb));
  }
  return ds.childElementCount ? ds : null;
}

function trangThaiRouter(tb) {
  const quyen = hopLe(tb) ? tb.thuoc_tinh?.quyen_ra_mang : null;
  switch (quyen) {
    case 'chan': return 'Đã chặn';
    case 'cho_duyet': return 'Chờ duyệt';
    case 'tu_choi_dia_chi': return 'Bị từ chối địa chỉ';
    case 'duoc_phep': return 'Được phép ra mạng';
    default:
      if (giaTri(tb) === 'len') return 'Đang nối';
      if (giaTri(tb) === 'xuong') return 'Vắng';
      return '';
  }
}

export function moMay(v, m) {
  if (!v.con()) return;
  const dau = h('div', { class: 'mg-dau-may' },
    h('strong', { class: 'mg-ten-may' }, tenMay(m)),
    m.trangThai !== '—'
      ? h('span', { class: `trang-thai-${m.mau}` }, m.trangThai)
      : null);
  const than = h('div', { class: 'mg-cum mg-chi-tiet-may' }, dau);
  const hop = v.mo({ ten: 'Thông tin máy', than });
  if (!hop) return;
  const router = m.router;
  const lenhChinh = cacLenh(v, hop, m, router);
  if (lenhChinh) than.append(lenhChinh);
  than.append(thongTinMay(m, router));
  for (const tb of m.cacRouter) {
    if (tb.id === router?.id) continue;
    const lenh = cacLenh(v, hop, m, tb);
    const nhan = tb.ten && tb.ten !== m.ten ? tb.ten : tb.module;
    const them = h('section', { class: 'mg-cum mg-router-khac' },
      h('h3', {}, nhan),
      thongTin('Trạng thái', trangThaiRouter(tb)),
      thongTin('Địa chỉ IP', tb.thuoc_tinh?.ip),
      thongTin('Cổng', tb.thuoc_tinh?.cong),
      thongTin('Nhóm máy', tb.thuoc_tinh?.nhom_may),
      thongTin('Thời gian chặn còn lại', chanConLai(tb)),
      lenh);
    than.append(them);
  }
}
