// Đăng ký nguồn từ xa, kiểm tra kết nối và quản lý mô hình.
import {
  h, toast, trong, baoLoi, mo404,
} from '../bo-phan.js';
import {
  chu, mang, doiTuong, cacMa, so, ngayGio, duongModule,
  oNhap, oBiMat, nhanO, xoaBiMat, khoi, ghiChu, nhomNut,
  dongGpu, daHuy, nutMoTrang, goi, choViec,
  dongThongTin, bangThongTin,
} from './chung.js';
import {
  vanBan, maMuc, tachDoiSo, daRoi, hopModule,
  goiModule, loiMayChu, baoThayDoi, oChonModule,
  dongModule, bangModule, danhSachMa, danhSachTrongHop,
} from './cai-module.js';

const TU_XA = 'api/modules/tu-xa';

function tenMuc(m) {
  return chu(m?.ten) || maMuc(m);
}

function laTuXa(m) {
  return m?.tu_xa === true || m?.tuXa === true
    || m?.nguon === 'tu_xa' || m?.laGpu === true;
}

function kiemO(o, dieuKien, tin) {
  o.setCustomValidity(dieuKien ? '' : tin);
  if (dieuKien) return true;
  o.reportValidity();
  o.focus();
  return false;
}

function theoDoiO(o, doi) {
  o.addEventListener('input', () => {
    o.setCustomValidity('');
    doi?.();
  });
  return o;
}

function diaChiHopLe(v) {
  if (!v || /[?#\s]/.test(v)) return false;
  try {
    const url = new URL(v);
    return ['http:', 'https:'].includes(url.protocol)
      && !!url.hostname && !url.username && !url.password;
  } catch {
    return false;
  }
}

function phanDoTre(j) {
  return Number.isFinite(j?.do_tre_ms)
    ? dongModule('Độ trễ', `${so(j.do_tre_ms)} ms`) : null;
}

function veKiemTra(j) {
  if (!doiTuong(j) || typeof j.ok !== 'boolean') {
    throw new Error('Không đọc được kết quả kiểm tra.');
  }

  const noiDung = [];
  if (j.ok) {
    noiDung.push(h('strong', {}, 'Kết nối được.'));
  } else {
    const cacLoi = new Map([
      ['khoa', 'Nguồn không chấp nhận khoá truy cập.'],
      ['han_muc', 'Nguồn đã giới hạn lượt gọi.'],
      ['dia_chi', 'Không đọc được danh sách mô hình từ địa chỉ này.'],
      ['mo_hinh', 'Không tìm thấy mô hình đã nhập.'],
    ]);
    noiDung.push(ghiChu(
      cacLoi.get(j.loai) || 'Không kết nối được với nguồn.',
      'chu-loi'
    ));
  }

  const bang = bangModule(
    phanDoTre(j),
    Number.isInteger(j.so_model)
      ? dongModule('Số mô hình', so(j.so_model)) : null,
    j.mo_hinh_co === true
      ? dongModule('Mô hình đã nhập', 'Đã tìm thấy') : null
  );
  if (bang) noiDung.push(bang);
  return h('div', { class: 'ht-ket-qua' }, ...noiDung);
}

function veKetQuaGpu(j) {
  if (!doiTuong(j) || typeof j.ok !== 'boolean') {
    throw new Error('Không đọc được kết quả đo máy GPU.');
  }

  const noiDung = [];
  if (!j.ok) {
    noiDung.push(ghiChu(
      'Không xác nhận được máy GPU đang hoạt động.',
      'ht-canh-bao'
    ));
  } else {
    noiDung.push(h('strong', {}, chu(j.ten) || 'Đã nhận phản hồi của máy.'));
  }

  const bang = bangModule(
    dongModule('Mã máy', j.id),
    typeof j.co_w2a === 'boolean'
      ? dongModule('Có thông tin w2a', j.co_w2a) : null,
    phanDoTre(j),
    Number.isInteger(j.gioi_han_dong_thoi)
      ? dongModule('Số việc cùng lúc', so(j.gioi_han_dong_thoi)) : null,
    Number.isInteger(j.hang_doi?.dang_chay)
      ? dongModule('Đang chạy', so(j.hang_doi.dang_chay)) : null,
    Number.isInteger(j.hang_doi?.cho)
      ? dongModule('Đang chờ', so(j.hang_doi.cho)) : null,
    dongModule('Phiên bản', j.telemetry?.phien_ban)
  );

  if (bang) noiDung.push(bang);
  const gpu = mang(j.gpu).map(dongGpu).filter(Boolean);
  if (gpu.length) noiDung.push(khoi('Card đồ hoạ', ...gpu));

  const khaNang = cacMa(j.kha_nang);
  const moHinh = cacMa(j.mo_hinh);
  const daNap = cacMa(j.mo_hinh_da_nap);
  if (khaNang.length) noiDung.push(khoi('Khả năng', danhSachMa(khaNang)));
  if (moHinh.length) noiDung.push(khoi('Mô hình công bố', danhSachMa(moHinh)));
  if (daNap.length) noiDung.push(khoi('Đã nạp', danhSachMa(daNap)));

  return h('div', { class: 'ht-ket-qua' }, ...noiDung);
}

function taoHeader(hop, doi) {
  const cacDong = new Set();
  const vung = h('div', { class: 'ht-cot' });
  const them = hop.nut('Thêm dòng', () => themDong(true));
  const goc = h('details', {},
    h('summary', {}, 'Thông tin gửi kèm yêu cầu'),
    h('div', { class: 'ht-cot' }, vung, them)
  );

  function themDong(tieuDiem) {
    const ten = theoDoiO(oNhap(), doi);
    const giaTri = theoDoiO(oBiMat(), doi);
    const dong = h('div', { class: 'ht-buoc' });
    const muc = { ten, giaTri, dong };
    const bo = hop.nut('Bỏ dòng', () => {
      giaTri.value = '';
      ten.value = '';
      cacDong.delete(muc);
      dong.remove();
      doi();
      them.focus();
    });

    dong.append(
      nhanO('Tên trường', ten),
      nhanO('Giá trị', giaTri),
      bo
    );
    cacDong.add(muc);
    vung.append(dong);
    if (tieuDiem) ten.focus();
  }

  function lay() {
    const bang = new Map();
    for (const { ten, giaTri } of cacDong) {
      const ma = ten.value.trim();
      const gt = giaTri.value;
      if (!ma && !gt) continue;

      if (!kiemO(ten, !!ma && !/[\r\n:]/.test(ma),
        'Hãy nhập tên trường hợp lệ.')) return null;

      if (!kiemO(giaTri, !!gt && !/[\r\n]/.test(gt),
        'Hãy nhập giá trị trên một dòng.')) return null;

      const trung = [...bang.keys()].some(
        k => k.toLowerCase() === ma.toLowerCase()
      );
      if (!kiemO(ten, !trung, 'Tên trường này đã có.')) return null;
      bang.set(ma, gt);
    }
    return Object.fromEntries(bang);
  }

  function xoa() {
    for (const { ten, giaTri } of cacDong) {
      ten.value = '';
      giaTri.value = '';
    }
    cacDong.clear();
    vung.replaceChildren();
  }

  hop.don(xoa);
  return { goc, lay, xoa };
}

export function moTuXa(...doiSo) {
  const { ctx, sau } = tachDoiSo(...doiSo);
  if (daRoi(ctx)) return;

  const hop = hopModule(ctx, 'Thêm module từ xa');
  const bieuMau = h('div', { class: 'ht-bieu-mau' });
  const ketQua = h('div', { class: 'ht-ket-qua', 'aria-live': 'polite' });
  const baoLuu = h('div', { class: 'ht-ket-qua', 'aria-live': 'polite' });
  let phien = 0;
  let luotThu = 0;
  let daLuu = false;

  function doi() {
    phien++;
    luotThu++;
    if (ketQua.getAttribute('aria-busy') !== 'true') {
      ketQua.replaceChildren();
    }
  }

  const id = theoDoiO(oNhap({ required: true }), doi);
  const tienTo = theoDoiO(oNhap({ required: true }), doi);
  const url = theoDoiO(oNhap({
    type: 'url',
    required: true,
    inputmode: 'url',
    autocapitalize: 'none',
  }), doi);
  const khoa = theoDoiO(oBiMat(), doi);
  const moHinh = theoDoiO(oNhap({
    autocapitalize: 'none',
  }), doi);
  const header = taoHeader(hop, doi);

  xoaBiMat(hop, khoa);
  hop.don(() => {
    phien++;
    luotThu++;
  });

  function layKetNoi({ dangKy = false, gpu = false } = {}) {
    const diaChi = url.value.trim();
    if (!kiemO(url, diaChiHopLe(diaChi),
      'Hãy nhập địa chỉ HTTP hoặc HTTPS, không kèm tài khoản, dấu ? hoặc dấu #.')) {
      return null;
    }

    const json = { base_url: diaChi };
    if (khoa.value.trim()) json.api_key = khoa.value.trim();

    if (!gpu) {
      const cacTruong = header.lay();
      if (!cacTruong) return null;
      if (Object.keys(cacTruong).length) json.header_them = cacTruong;
    }

    if (dangKy) {
      const ma = id.value.trim();
      const tien = tienTo.value.trim();
      if (!kiemO(id, !!ma && ma !== '.' && ma !== '..'
          && !/[/\\\u0000-\u001f]/.test(ma),
        'Hãy nhập mã module hợp lệ.')) return null;

      if (!kiemO(tienTo, !!tien && !tien.includes('/'),
        'Hãy nhập tiền tố không có dấu /.')) return null;
      json.id = ma;
      json.tien_to = tien;
    } else if (!gpu && moHinh.value.trim()) {
      json.model = moHinh.value.trim();
    }

    return json;
  }

  function xoaDuLieuGui(json) {
    delete json.api_key;
    delete json.header_them;
  }

  async function thu(b, gpu) {
    if (!hop.hien() || daLuu) return;
    const json = layKetNoi({ gpu });
    if (!json) return;
    const lan = ++luotThu;
    const phienGui = phien;
    const duong = gpu ? 'api/modules/do-nut-gpu' : `${TU_XA}/kiem-tra`;

    try {
      await hop.gui(b, ketQua,
        gpu ? 'Đang đo máy GPU…' : 'Đang kiểm tra kết nối…',
        async () => {
          try {
            return await goiModule(duong, 'POST', json);
          } finally {
            xoaDuLieuGui(json);
          }
        },
        j => {
          if (!hop.song() || lan !== luotThu || phienGui !== phien) return;
          const noiDung = gpu ? veKetQuaGpu(j) : veKiemTra(j);
          ketQua.replaceChildren(noiDung);
        },
        {
          ghi: false,
          biMat: true,
          an: b,
        }
      );
    } finally {
      xoaDuLieuGui(json);
    }
  }

  const kiemTra = hop.nut('Kiểm tra kết nối', b => thu(b, false));
  const doGpu = hop.nut('Đo máy GPU', b => thu(b, true));

  const luu = hop.nut('Thêm module', async b => {
    if (daLuu) return;
    const json = layKetNoi({ dangKy: true });
    if (!json) return;
    const ma = json.id;
    const phienGui = phien;
    luotThu++;

    try {
      await hop.gui(b, baoLuu, 'Đang đăng ký module…',
        async () => {
          try {
            return await goiModule(TU_XA, 'POST', json);
          } finally {
            xoaDuLieuGui(json);
          }
        },
        async j => {
          if (!hop.song()) return;
          if (j?.ok !== true) throw loiMayChu(j, 'Không thêm được module.');
          daLuu = true;
          khoa.value = '';
          header.xoa();

          const cacPhan = [h('strong', {}, `Đã thêm ${ma}`)];
          if (doiTuong(j.suc_khoe)) {
            cacPhan.push(veKiemTra(j.suc_khoe));
            if (j.suc_khoe.ok === false) {
              cacPhan.push(ghiChu(
                'Module đã được đăng ký nhưng chưa kết nối được.',
                'ht-canh-bao'
              ));
            } else if (chu(j.suc_khoe.loi)) {
              cacPhan.push(ghiChu(
                'Đã kết nối nhưng máy chủ báo lỗi khi ghi kết quả.',
                'ht-canh-bao'
              ));
            }
          }

          if (phienGui !== phien) {
            cacPhan.push(ghiChu('Đã lưu theo thông tin lúc bấm nút.'));
          }

          hop.than.replaceChildren(...cacPhan);
          const xong = hop.nut('Xong', () => hop.dong(), 'nut-chinh');
          hop.chan.replaceChildren(xong);
          toast(`Đã thêm ${ma}.`);
          await baoThayDoi(ctx, sau, ma, j);

          if (!hop.song()) return;
          const m = ctx.lay?.(ma);
          const mo = m ? nutMoTrang(m, hop) : null;
          if (mo) hop.chan.replaceChildren(mo, xong);
        },
        {
          biMat: true,
          an: () => {
            b.hidden = true;
            bieuMau.hidden = true;
            hop.than.replaceChildren(trong('Chưa có gì ở đây'));
          },
          loi: e => {
            const code = chu(e?.code);
            if (code === 'duplicate_id') {
              kiemO(id, false, 'Mã module này đã được dùng.');
              return true;
            }
            if (code === 'duplicate_prefix') {
              kiemO(tienTo, false, 'Tiền tố này đã được dùng.');
              return true;
            }
            return false;
          },
        }
      );
    } finally {
      xoaDuLieuGui(json);
    }
  }, 'nut-chinh');

  bieuMau.append(
    h('div', { class: 'ht-luoi-form' },
      nhanO('Mã module', id),
      nhanO('Tiền tố', tienTo)
    ),
    nhanO('Địa chỉ gốc', url,
      'Dùng địa chỉ HTTP hoặc HTTPS của nguồn.'),
    nhanO('Khoá truy cập', khoa, 'Có thể để trống nếu nguồn không yêu cầu.'),
    header.goc,
    nhanO('Mô hình muốn kiểm tra', moHinh,
      'Không bắt buộc. Chỉ dùng khi kiểm tra kết nối.'),
    nhomNut(kiemTra, doGpu),
    ketQua,
    baoLuu
  );
  hop.than.append(bieuMau);
  hop.chan.append(luu);
  return hop;
}

function thongDiepThuChat(j) {
  const cacLoi = new Map([
    ['het_gio', 'Nguồn trả lời quá lâu.'],
    ['loi_ket_noi', 'Không kết nối được với nguồn.'],
    ['phan_hoi_qua_lon', 'Phản hồi của nguồn quá lớn.'],
    ['token_bi_tu_choi', 'Nguồn không chấp nhận khoá truy cập.'],
    ['bi_chan_chong_bot', 'Nguồn đã chặn yêu cầu.'],
    ['khong_tim_thay', 'Không tìm thấy mô hình hoặc đường gọi.'],
    ['het_han_muc', 'Nguồn đã hết lượt gọi.'],
    ['dich_vu_loi', 'Dịch vụ chưa trả lời được.'],
    ['loi_yeu_cau', 'Nguồn không chấp nhận yêu cầu.'],
    ['loi_khac', 'Không nhận được câu trả lời hợp lệ.'],
  ]);
  return cacLoi.get(j?.ma_loi) || 'Không thử trò chuyện được.';
}

export function moThuChat(...doiSo) {
  const { ctx, m } = tachDoiSo(...doiSo);
  const id = maMuc(m);
  if (!id || daRoi(ctx)) return;

  const hop = hopModule(ctx, `Thử trò chuyện với ${tenMuc(m)}`);
  const ketQua = h('div', { class: 'ht-ket-qua', 'aria-live': 'polite' });
  const moHinh = oNhap({ autocapitalize: 'none' });
  const tienTo = chu(m.tien_to) || chu(m.tienTo);
  let phien = 0;

  theoDoiO(moHinh, () => {
    phien++;
    if (ketQua.getAttribute('aria-busy') !== 'true') ketQua.replaceChildren();
  });

  const thu = hop.nut('Gửi thử', async b => {
    const model = moHinh.value.trim();
    if (model) {
      const viTri = model.indexOf('/');
      const dung = viTri > 0 && viTri < model.length - 1
        && (!tienTo || model.slice(0, viTri) === tienTo);
      if (!kiemO(moHinh, dung,
        'Hãy nhập đúng tiền tố, dấu / và mã mô hình.')) return;
    }

    const lan = ++phien;
    const json = model ? { model } : {};
    await hop.gui(b, ketQua, 'Đang chờ câu trả lời…',
      () => goiModule(duongModule(id, 'thu-chat'), 'POST', json),
      j => {
        if (!hop.song() || lan !== phien) return;
        if (!doiTuong(j) || typeof j.ok !== 'boolean') {
          throw new Error('Không đọc được kết quả trò chuyện.');
        }

        const cacPhan = [
          j.ok
            ? h('strong', {}, 'Đã nhận phản hồi.')
            : ghiChu(thongDiepThuChat(j), 'chu-loi'),
          bangModule(
            dongModule('Mô hình', j.model),
            phanDoTre(j),
            dongModule('Lần thử', ngayGio(j.lan_thu)),
            j.ok ? dongModule('Trả lời', j.tra_loi_ngan) : null
          ),
        ];
        ketQua.replaceChildren(...cacPhan.filter(Boolean));
      },
      {
        ghi: false,
        an: () => {
          hop.chan.replaceChildren();
          hop.than.replaceChildren(trong('Chưa có gì ở đây'));
        },
        loi: e => {
          if (Number(e?.ma) !== 429) return false;
          ketQua.replaceChildren(ghiChu(
            'Lượt thử trước chưa xong hoặc vừa kết thúc. Hãy chờ một lát.',
            'ht-canh-bao'
          ));
          return true;
        },
      }
    );
  }, 'nut-chinh');

  hop.than.append(
    ghiChu('Lần thử gửi yêu cầu thật và có thể tốn lượt sử dụng.'),
    nhanO('Mã mô hình', moHinh,
      tienTo
        ? `Có thể để trống. Nếu nhập, mã phải bắt đầu bằng ${tienTo}/.`
        : 'Để trống để máy chủ chọn mô hình.'),
    ketQua
  );
  hop.chan.append(thu);
  return hop;
}

function danhSachMoHinh(j) {
  if (!Array.isArray(j?.models)) {
    throw new Error('Không đọc được danh sách mô hình.');
  }

  const daCo = new Set();
  const ds = [];
  for (const x of j.models) {
    const id = chu(x?.id);
    if (!id || daCo.has(id)) continue;
    daCo.add(id);
    ds.push(x);
  }
  return ds;
}

function taoPhanMoHinh(hop, ctx, m, sau, khiAn) {
  const id = maMuc(m);
  const vung = h('div', { class: 'ht-cot' });
  const noiDung = h('div', { class: 'ht-cot' });
  const ketQua = h('div', { class: 'ht-ket-qua', 'aria-live': 'polite' });
  const tong = h('div', { class: 'ht-meta' });
  const cacNhom = h('div', { class: 'ht-cot' });
  const cacNut = h('div', { class: 'ht-hang-nut' });
  const bangChon = new Map();
  const tat = new Set();
  const macDinh = new Map();
  const tatCu = new Set();
  const macDinhCu = new Map();
  let ds = [];
  let danhSach;
  let phien = 0;
  let daDoi = false;
  let dangLuu = false;

  const luu = hop.nut('Lưu lựa chọn', luuLuaChon, 'nut-chinh');
  const bo = hop.nut('Bỏ thay đổi', () => {
    if (dangLuu) {
      toast('Đang lưu lựa chọn. Hãy chờ kết quả.');
      return;
    }

    tat.clear();
    macDinh.clear();
    for (const ma of tatCu) tat.add(ma);
    for (const [ma, model] of macDinhCu) macDinh.set(ma, model);
    phien++;
    daDoi = false;
    ketQua.replaceChildren();
    capNhatDong();
    veNhom();
    veTong();
    doiNut();
  });

  function doiNut() {
    luu.hidden = !daDoi && !dangLuu;
    bo.hidden = !daDoi;
  }

  function veTong() {
    const soBat = ds.filter(x => !tat.has(x.id)).length;
    tong.textContent = `${so(soBat)} trên ${so(ds.length)} mô hình đang bật`;
  }

  function coThayDoi() {
    if (tat.size !== tatCu.size || macDinh.size !== macDinhCu.size) return true;
    for (const ma of tat) {
      if (!tatCu.has(ma)) return true;
    }
    for (const [ma, model] of macDinh) {
      if (macDinhCu.get(ma) !== model) return true;
    }
    return false;
  }

  function doiLuaChon() {
    phien++;
    daDoi = coThayDoi();
    doiNut();
    veTong();
    if (!dangLuu) ketQua.replaceChildren();
  }

  function capNhatDong() {
    danhSach?.capNhat(ds.map(x => ({
      id: x.id,
      nhom: chu(x.nhom),
      bat: !tat.has(x.id),
      macDinh: macDinh.get(x.nhom) === x.id,
      khaNang: cacMa(x.kha_nang),
    })));
  }

  function veDong(x) {
    const tich = oChonModule(x.id, x.bat, async (bat, o) => {
      if (!hop.song()) return;
      const lucBam = phien;
      if (!bat) {
        const dongY = await hop.hoi({
          ten: `Tắt ${x.id}?`,
          chu: 'Mô hình này sẽ không được dùng sau khi bạn lưu lựa chọn.',
          nut: 'Tắt',
          nguyHiem: true,
        });
        if (!dongY || !hop.song() || lucBam !== phien) {
          o.checked = !tat.has(x.id);
          return;
        }
      }

      if (bat) tat.delete(x.id);
      else {
        tat.add(x.id);
        if (macDinh.get(x.nhom) === x.id) macDinh.delete(x.nhom);
      }

      doiLuaChon();
      veNhom();
      capNhatDong();
    });

    const nhan = [
      x.nhom,
      ...x.khaNang.filter(ma => ma !== x.nhom),
      x.macDinh ? 'Mặc định' : '',
    ].filter(Boolean);

    return h('div', { class: 'ht-buoc' },
      tich.goc,
      nhan.length ? h('span', { class: 'ht-meta' }, nhan.join(' · ')) : null
    );
  }

  function veNhom() {
    const nhom = new Map();
    for (const x of ds) {
      const ma = chu(x.nhom);
      if (!ma || tat.has(x.id)) continue;
      if (!nhom.has(ma)) nhom.set(ma, []);
      nhom.get(ma).push(x.id);
    }

    for (const [ma, muc] of bangChon) {
      if (nhom.has(ma)) continue;
      muc.goc.remove();
      bangChon.delete(ma);
    }

    for (const [ma, models] of nhom) {
      let muc = bangChon.get(ma);
      if (!muc) {
        const o = h('select', {
          class: 'o-nhap',
          'aria-label': `Mô hình mặc định cho ${ma}`,
        });
        const goc = nhanO(`Mặc định cho ${ma}`, o);
        o.addEventListener('change', () => {
          if (!hop.song()) return;
          if (o.value) macDinh.set(ma, o.value);
          else macDinh.delete(ma);
          doiLuaChon();
          capNhatDong();
        });
        muc = { o, goc, dau: '' };
        bangChon.set(ma, muc);
        cacNhom.append(goc);
      }
      const dau = JSON.stringify(models);
      if (dau !== muc.dau) {
        muc.o.replaceChildren(
          h('option', { value: '' }, 'Không đặt mặc định'),
          ...models.map(model => h('option', { value: model }, model))
        );
        muc.dau = dau;
      }
      muc.o.value = macDinh.get(ma) || '';
    }
    cacNhom.hidden = !nhom.size;
  }

  // Tách lựa chọn đã lưu khỏi lựa chọn đang sửa trên màn hình.
  function docLuaChon(j) {
    const models = danhSachMoHinh(j).filter(x =>
      typeof x.bat === 'boolean' && !!chu(x.nhom)
    );
    const cacMucTat = new Set();
    const cacMacDinh = new Map();

    for (const x of models) {
      if (!x.bat) cacMucTat.add(x.id);
      if (x.bat && x.mac_dinh === true) {
        cacMacDinh.set(x.nhom, x.id);
      }
    }

    if (doiTuong(j.mac_dinh)) {
      for (const [nhom, model] of Object.entries(j.mac_dinh)) {
        if (models.some(x => x.nhom === nhom && x.id === model && x.bat)) {
          cacMacDinh.set(nhom, model);
        }
      }
    }

    return { models, cacMucTat, cacMacDinh };
  }

  function ghiNhanDaLuu(luaChon) {
    tatCu.clear();
    macDinhCu.clear();
    for (const ma of luaChon.cacMucTat) tatCu.add(ma);
    for (const [ma, model] of luaChon.cacMacDinh) {
      macDinhCu.set(ma, model);
    }
  }

  function datDuLieu(j) {
    const luaChon = docLuaChon(j);
    ds = luaChon.models;
    ghiNhanDaLuu(luaChon);

    tat.clear();
    macDinh.clear();
    for (const ma of tatCu) tat.add(ma);
    for (const [ma, model] of macDinhCu) macDinh.set(ma, model);

    daDoi = false;
    phien++;
    doiNut();

    if (!danhSach) {
      danhSach = danhSachTrongHop(hop, {
        ds: [],
        khoa: x => x.id,
        tim: x => [x.id, x.nhom, ...x.khaNang].join(' '),
        nhanTim: 'Tìm mô hình',
        ve: veDong,
        rong: 'Chưa có mô hình trong danh sách.',
      });
      noiDung.append(tong, danhSach.goc, cacNhom, cacNut, ketQua);
      cacNut.append(luu, bo);
    }

    // Giữ danh sách, ô tìm và các dòng không thay đổi.
    capNhatDong();
    veNhom();
    veTong();
    tong.hidden = !ds.length;
    return noiDung;
  }

  async function luuLuaChon(b) {
    if (!daDoi || dangLuu || !hop.hien()) return;

    // Kết quả đọc bắt đầu trước khi lưu không được ghi đè lần lưu này.
    const lan = ++phien;
    const json = {
      tat: [...tat],
      mac_dinh: Object.fromEntries(macDinh),
    };
    dangLuu = true;

    try {
      await hop.gui(b, ketQua, 'Đang lưu lựa chọn…',
        () => goiModule(duongModule(id, 'model'), 'PUT', json),
        async j => {
          if (!hop.song()) return;
          if (j?.ok !== true) throw loiMayChu(j, 'Không lưu được lựa chọn.');

          if (lan !== phien) {
            // Chỉ cập nhật mốc đã lưu, không thay các ô vừa sửa.
            ghiNhanDaLuu(docLuaChon(j));
            daDoi = coThayDoi();
            doiNut();
            ketQua.replaceChildren(ghiChu(
              daDoi
                ? 'Đã lưu lựa chọn trước đó. Những thay đổi mới chưa được lưu.'
                : 'Đã lưu lựa chọn mô hình.',
              daDoi ? 'ht-canh-bao' : ''
            ));
            toast('Đã lưu lựa chọn mô hình.');
            await baoThayDoi(ctx, sau, id, j);
            return;
          }

          datDuLieu(j);
          const boQua = cacMa(j.bo_qua);
          if (boQua.length) {
            ketQua.replaceChildren(khoi('Mục không được áp dụng',
              danhSachMa(boQua)
            ));
          } else {
            ketQua.replaceChildren();
          }
          toast('Đã lưu lựa chọn mô hình.');
          await baoThayDoi(ctx, sau, id, j);
        },
        {
          an: () => {
            vung.hidden = true;
            khiAn?.();
          },
        }
      );
    } finally {
      dangLuu = false;
      if (hop.song()) doiNut();
    }
  }

  // Giữ mốc từ lúc người dùng yêu cầu đọc.
  // Không ghi đè lựa chọn phát sinh trong lúc chờ.
  async function nap(moc = phien) {
    if (!hop.song() || moc !== phien || dangLuu) return;

    const conDung = () =>
      hop.song() && moc === phien && !dangLuu;

    await hop.doc(vung,
      async () => {
        if (!conDung()) return;
        try {
          return await goiModule(duongModule(id, 'model'));
        } catch (e) {
          if (!conDung()) return;
          throw e;
        }
      },
      j => {
        if (!conDung()) return;
        return datDuLieu(j);
      },
      {
        nhan: 'Đang đọc mô hình…',
        an: khiAn,
        ketThuc: khiAn,
      }
    );
  }

  hop.don(() => {
    phien++;
    bangChon.clear();
    tat.clear();
    macDinh.clear();
    tatCu.clear();
    macDinhCu.clear();
    ds = [];
  });

  return {
    goc: vung,
    nap,
    daDoi: () => daDoi,
    dangLuu: () => dangLuu,
    moc: () => phien,
  };
}

function taoSoMoHinh(hop, m, khiAn) {
  const id = maMuc(m);
  const vung = h('div', { class: 'ht-cot' });
  const noiDung = h('div', { class: 'ht-cot' });
  const thongTin = h('div', { class: 'ht-vung' });
  let dsHien;
  let dauThongTin = '';

  function veDong(x) {
    const ten = chu(x.nhan) || x.id;
    const ds = [
      h('strong', {}, ten),
      chu(x.nhan) && x.nhan !== x.id ? ghiChu(x.id) : null,
      typeof x.con === 'boolean'
        ? ghiChu(x.con ? 'Còn thấy' : 'Không còn thấy') : null,
      bangModule(
        Number.isInteger(x.vang)
          ? dongModule('Số lần vắng', so(x.vang)) : null,
        dongModule('Thấy lần đầu', ngayGio(x.thay_dau)),
        dongModule('Thấy gần nhất', ngayGio(x.thay_cuoi))
      ),
    ];
    return h('div', { class: 'ht-buoc' }, ...ds.filter(Boolean));
  }

  function ve(j) {
    const ds = danhSachMoHinh(j);
    const chuKy = Number.isFinite(j.chu_ky_gio)
      ? `${so(j.chu_ky_gio)} giờ` : '';
    const lanCuoi = ngayGio(j.chay_cuoi);
    const dau = JSON.stringify([chuKy, lanCuoi]);

    if (dau !== dauThongTin) {
      const bang = bangModule(
        dongModule('Chu kỳ kiểm tra', chuKy),
        dongModule('Lần cập nhật sổ', lanCuoi)
      );
      thongTin.replaceChildren(...[bang].filter(Boolean));
      dauThongTin = dau;
    }

    if (!dsHien) {
      dsHien = danhSachTrongHop(hop, {
        ds,
        khoa: x => x.id,
        tim: x => `${x.id} ${chu(x.nhan)}`,
        nhanTim: 'Tìm trong sổ mô hình',
        ve: veDong,
        rong: 'Sổ chưa có mô hình.',
      });
      noiDung.append(thongTin, dsHien.goc);
    } else {
      // Chỉ cập nhật dòng thay đổi. Giữ ô tìm và số dòng đã mở.
      dsHien.capNhat(ds);
    }
    return noiDung;
  }

  function nap() {
    return hop.doc(vung,
      () => goiModule(duongModule(id, 'model-so')),
      ve,
      {
        nhan: 'Đang đọc sổ mô hình…',
        an: khiAn,
        ketThuc: khiAn,
      }
    );
  }

  return { goc: vung, nap };
}

function taoBoSung(hop, ctx, m, sau, khiAn, docLaiMoHinh) {
  const id = maMuc(m);
  const vung = h('div', { class: 'ht-cot' });
  const noiDung = h('div', { class: 'ht-cot' });
  const gioiHan = h('div', { class: 'ht-vung' });
  const ketQua = h('div', { class: 'ht-ket-qua', 'aria-live': 'polite' });
  let dsHien;
  let soCu = 0;
  let lanNhap = 0;
  let phienDuLieu = 0;
  let dangLuu = false;

  function moNhap() {
    const con = hopModule(ctx, 'Khai báo mô hình bổ sung');
    const o = h('textarea', {
      class: 'o-nhap',
      rows: 6,
      autocomplete: 'off',
      spellcheck: 'false',
      autocapitalize: 'none',
    });
    const bao = h('div', { class: 'ht-ket-qua', 'aria-live': 'polite' });
    const phienMo = ++lanNhap;
    let phienNhap = 0;

    o.addEventListener('input', () => {
      phienNhap++;
      o.setCustomValidity('');
    });
    con.don(() => { o.value = ''; });

    const luu = con.nut('Kiểm tra và lưu', async b => {
      if (dangLuu) return;

      let json;
      try {
        json = JSON.parse(o.value);
      } catch {
        kiemO(o, false, 'Nội dung JSON chưa đúng. Hãy kiểm tra lại.');
        return;
      }

      const phienGui = phienNhap;
      if (soCu > 0) {
        const dongY = await con.hoi({
          ten: `Thay danh sách của ${tenMuc(m)}?`,
          chu: 'Danh sách mô hình bổ sung đã lưu có thể bị thay bằng nội dung vừa nhập.',
          nut: 'Thay danh sách',
          nguyHiem: true,
        });
        if (!dongY || !con.song() || phienGui !== phienNhap) return;
      }

      dangLuu = true;
      phienDuLieu++;

      try {
        await con.gui(b, bao, 'Đang lưu mô hình bổ sung…',
          () => goiModule(duongModule(id, 'model-bo-sung'), 'PUT', json),
          async j => {
            if (!con.song() || !hop.song() || phienMo !== lanNhap) return;
            danhSachMoHinh(j);
            phienDuLieu++;
            ve(j);
            toast('Đã lưu mô hình bổ sung.');

            if (phienGui === phienNhap) {
              o.value = '';
              con.dong();
            } else {
              bao.replaceChildren(ghiChu(
                'Đã lưu nội dung trước đó. Nội dung vừa sửa chưa được lưu.',
                'ht-canh-bao'
              ));
            }

            if (!hop.song()) return;
            await docLaiMoHinh?.();
            await baoThayDoi(ctx, sau, id, j);
          },
          {
            biMat: true,
            an: () => {
              con.dong();
              vung.hidden = true;
              khiAn?.();
            },
          }
        );
      } finally {
        dangLuu = false;
        json = null;
      }
    }, 'nut-chinh');

    con.than.append(
      ghiChu(
        'Dán nội dung JSON theo khuôn khai báo của máy chủ. Không nhập khoá truy cập.'
      ),
      nhanO('Nội dung khai báo', o),
      bao
    );
    con.chan.append(luu);
  }

  function ve(j) {
    const ds = danhSachMoHinh(j);
    soCu = ds.length;
    if (Number.isInteger(j.toi_da)) {
      gioiHan.replaceChildren(ghiChu(
        `Tối đa ${so(j.toi_da)} mô hình bổ sung.`
      ));
    } else {
      gioiHan.replaceChildren();
    }

    if (!dsHien) {
      dsHien = danhSachTrongHop(hop, {
        ds,
        khoa: x => x.id,
        tim: x => `${x.id} ${chu(x.nhan)}`,
        nhanTim: 'Tìm mô hình bổ sung',
        ve: x => h('div', { class: 'ht-buoc' },
          h('strong', {}, chu(x.nhan) || x.id),
          chu(x.nhan) && x.nhan !== x.id ? ghiChu(x.id) : null
        ),
        rong: 'Chưa khai báo mô hình bổ sung.',
      });
      noiDung.append(
        gioiHan,
        dsHien.goc,
        hop.nut('Nhập danh sách', moNhap),
        ketQua
      );
    } else {
      dsHien.capNhat(ds);
    }
    return noiDung;
  }

  function nap() {
    if (!hop.song() || dangLuu) return Promise.resolve();
    const moc = phienDuLieu;
    const conDung = () =>
      hop.song() && moc === phienDuLieu && !dangLuu;

    return hop.doc(vung,
      async () => {
        if (!conDung()) return;
        try {
          return await goiModule(duongModule(id, 'model-bo-sung'));
        } catch (e) {
          if (!conDung()) return;
          throw e;
        }
      },
      j => {
        if (!conDung()) return;
        return ve(j);
      },
      {
        nhan: 'Đang đọc mô hình bổ sung…',
        an: khiAn,
        ketThuc: khiAn,
      }
    );
  }

  hop.don(() => {
    lanNhap++;
    phienDuLieu++;
  });

  return { goc: vung, nap };
}

// Máy chủ không quy định kiểu của hai trường kết quả.
// Chỉ hiện số hoặc danh sách khi đọc được đúng kiểu.
function ketQuaLamMoi(j) {
  const cacDong = [];
  const cacKhoi = [];

  for (const [ma, nhan] of [
    ['moi', 'Mới thấy'],
    ['khong_con', 'Không còn thấy'],
  ]) {
    const giaTri = j[ma];

    if (Number.isSafeInteger(giaTri) && giaTri >= 0) {
      cacDong.push(dongThongTin(nhan, so(giaTri)));
      continue;
    }

    if (Array.isArray(giaTri) && giaTri.length) {
      const danhSach = danhSachMa(giaTri);
      if (danhSach) cacKhoi.push(khoi(nhan, danhSach));
    }
  }

  const bang = bangThongTin(...cacDong);
  if (bang) cacKhoi.unshift(bang);

  if (!cacKhoi.length) return null;
  return khoi('Lần làm mới gần nhất', ...cacKhoi);
}

export function moMoHinh(...doiSo) {
  const { ctx, m, sau } = tachDoiSo(...doiSo);
  const id = maMuc(m);
  if (!id || daRoi(ctx)) return;

  const hop = hopModule(ctx, `Mô hình của ${tenMuc(m)}`);
  const choTrong = h('div', { class: 'ht-vung' });
  const ketQua = h('div', { class: 'ht-ket-qua', 'aria-live': 'polite' });
  const baoLuaChon = h('div', {
    class: 'ht-ket-qua',
    'aria-live': 'polite',
  });
  const cacNut = h('div', { class: 'ht-hang-nut' });

  // Vùng chờ và vùng lỗi tách khỏi kết quả đã đọc.
  // Bắt đầu lượt mới không làm mất danh sách đang xem.
  const choLamMoi = h('div', {
    class: 'ht-vung',
    'aria-live': 'polite',
  });
  const loiLamMoi = h('div', { class: 'ht-vung' });
  const baoLamMoi = h('div', {
    class: 'ht-ket-qua',
    'aria-live': 'polite',
  });

  let daDoc = false;
  let dangDocLai = false;
  let dangLamMoi = false;
  let luot = 0;
  let luotLamMoi = 0;
  let hoTroLamMoi = laTuXa(m);
  let nutLamMoi = null;

  const chinh = taoPhanMoHinh(hop, ctx, m, sau, capNhat);
  const soMuc = taoSoMoHinh(hop, m, capNhat);
  const boSung = taoBoSung(hop, ctx, m, sau, capNhat, async () => {
    if (!hop.song()) return;

    if (!chinh.daDoi() && !chinh.dangLuu()) {
      await chinh.nap();
    } else {
      baoLuaChon.replaceChildren(ghiChu(
        'Hãy lưu hoặc bỏ lựa chọn đang sửa trước khi đọc lại mô hình.',
        'ht-canh-bao'
      ));
    }
  });

  const soChiTiet = h('details', {},
    h('summary', {}, 'Sổ mô hình'),
    soMuc.goc
  );
  const boSungChiTiet = h('details', {},
    h('summary', {}, 'Mô hình bổ sung'),
    boSung.goc
  );

  function capNhat() {
    if (!hop.song()) return;

    soChiTiet.hidden = soMuc.goc.hidden;
    boSungChiTiet.hidden = boSung.goc.hidden;

    if (nutLamMoi) nutLamMoi.hidden = !hoTroLamMoi;

    if (!daDoc) return;

    const rong = chinh.goc.hidden && soMuc.goc.hidden
      && boSung.goc.hidden;

    if (rong) {
      if (!choTrong.childNodes.length) {
        choTrong.append(trong('Chưa có gì ở đây'));
      }
      cacNut.hidden = true;
      baoLamMoi.hidden = true;
      loiLamMoi.hidden = true;
    } else {
      choTrong.replaceChildren();
      cacNut.hidden = false;
      baoLamMoi.hidden = !hoTroLamMoi;
      loiLamMoi.hidden = !hoTroLamMoi;
    }
  }

  async function dongYDocLai(moc) {
    if (!hop.hien()) return false;

    if (chinh.dangLuu()) {
      toast('Đang lưu lựa chọn. Hãy chờ kết quả.');
      return false;
    }

    if (!chinh.daDoi()) return true;

    const dongY = await hop.hoi({
      ten: 'Bỏ lựa chọn chưa lưu?',
      chu: `Các lựa chọn mô hình của ${tenMuc(m)} chưa được lưu sẽ bị bỏ.`,
      nut: 'Bỏ và đọc lại',
      nguyHiem: true,
    });

    return dongY && hop.hien() && moc === chinh.moc()
      && !chinh.dangLuu();
  }

  async function docTatCa(moc = chinh.moc()) {
    if (!hop.song()) return;
    const lan = ++luot;

    await Promise.all([
      chinh.nap(moc),
      soMuc.nap(),
      boSung.nap(),
    ]);

    if (!hop.song() || lan !== luot) return;
    daDoc = true;
    capNhat();
  }

  const docLai = hop.nut('Đọc lại danh sách', async () => {
    if (dangLamMoi) {
      toast('Đang làm mới sổ. Hãy chờ kết quả.');
      return;
    }
    if (dangDocLai) return;

    dangDocLai = true;
    try {
      const moc = chinh.moc();
      if (!await dongYDocLai(moc)) return;
      if (!hop.hien() || moc !== chinh.moc()) return;

      ketQua.replaceChildren();
      baoLuaChon.replaceChildren();
      await docTatCa(moc);
    } finally {
      dangDocLai = false;
    }
  });
  cacNut.append(docLai);

  function anLamMoi() {
    if (!hop.song()) return;

    hoTroLamMoi = false;
    if (nutLamMoi) nutLamMoi.hidden = true;

    choLamMoi.replaceChildren();
    loiLamMoi.replaceChildren();
    baoLamMoi.replaceChildren();

    capNhat();
  }

  function thuLaiLamMoi() {
    if (!hop.hien() || !hoTroLamMoi || dangLamMoi || dangDocLai) {
      return;
    }

    if (nutLamMoi?.isConnected && !nutLamMoi.disabled) {
      nutLamMoi.click();
    }
  }

  async function lamMoiSo() {
    if (!hop.hien() || !hoTroLamMoi || dangLamMoi) return;

    if (dangDocLai) {
      toast('Đang đọc danh sách. Hãy chờ kết quả.');
      return;
    }

    dangLamMoi = true;

    // Giữ mốc trước khi hỏi và trước khi gửi yêu cầu.
    const moc = chinh.moc();
    const lan = ++luotLamMoi;

    function conDung() {
      return hop.song() && hoTroLamMoi && lan === luotLamMoi;
    }

    try {
      if (!await dongYDocLai(moc)) return;
      if (!conDung() || !hop.hien() || moc !== chinh.moc()) return;

      loiLamMoi.replaceChildren();
      baoLuaChon.replaceChildren();
      choLamMoi.setAttribute('aria-busy', 'true');

      // Dùng phần chờ chung để hiện thời gian và nút Dừng.
      // Dừng chờ không huỷ việc ghi sổ đã gửi tới máy chủ.
      const j = await choViec(
        hop,
        choLamMoi,
        'Đang kiểm tra mô hình từ xa…',
        () => goi(duongModule(id, 'lam-moi-model'), 'POST'),
        { ghi: true }
      );

      if (!conDung()) return;

      if (!doiTuong(j) || j.id !== id) {
        throw new Error('Máy chủ trả kết quả không đúng module.');
      }

      // Module không hỗ trợ chỉ trả mã module và cờ hỗ trợ.
      if (j.ho_tro === false) {
        anLamMoi();
        return;
      }

      if (j.ho_tro !== true || j.ket_qua !== 'ok') {
        throw new Error('Máy chủ chưa xác nhận việc làm mới sổ.');
      }

      // Kết quả ghi sổ đã thành công.
      // Lỗi đọc lại được xử lý riêng tại từng phần.
      const noiDung = ketQuaLamMoi(j);
      const giuLuaChon = moc !== chinh.moc() || chinh.dangLuu();

      if (!conDung()) return;

      // Không thay thân hộp, ô tìm hoặc danh sách đang mở.
      capNhat();
      if (noiDung) {
        baoLamMoi.replaceChildren(noiDung);
      } else {
        baoLamMoi.replaceChildren();
      }

      if (hop.hien()) toast('Đã làm mới sổ mô hình.');

      // Đọc sổ đã lưu. Không dùng kết quả ghi sổ làm danh sách mô hình.
      // Phần lựa chọn chỉ được đọc lại khi người dùng chưa sửa tiếp.
      await Promise.all([
        soMuc.nap(),
        giuLuaChon ? Promise.resolve() : chinh.nap(moc),
      ]);

      if (!conDung()) return;

      daDoc = true;
      capNhat();

      if (chinh.daDoi() && moc !== chinh.moc()) {
        baoLuaChon.replaceChildren(ghiChu(
          'Đã giữ những lựa chọn bạn vừa sửa.',
          'ht-canh-bao'
        ));
      }
    } catch (e) {
      if (!conDung()) return;

      if (daHuy(e)) {
        loiLamMoi.replaceChildren(ghiChu(
          'Đã dừng chờ. Máy chủ vẫn có thể hoàn tất việc ghi sổ.'
        ));
        return;
      }

      // Không hiện thao tác khi module không còn hoặc không hỗ trợ.
      if (mo404(e)) {
        anLamMoi();
        return;
      }

      // Giữ nguyên danh sách và kết quả lần thành công gần nhất.
      // Chỉ thử lại khi người dùng bấm nút trong khối lỗi.
      loiLamMoi.replaceChildren(baoLoi(e, thuLaiLamMoi));
    } finally {
      if (lan === luotLamMoi) {
        dangLamMoi = false;
        if (hop.song()) choLamMoi.removeAttribute('aria-busy');
      }
    }
  }

  if (hoTroLamMoi) {
    nutLamMoi = hop.nut('Làm mới sổ', lamMoiSo, '', {
      'data-bam': 'lam-moi-so-mo-hinh',
    });
    cacNut.append(nutLamMoi);
  }

  hop.than.append(
    chinh.goc,
    cacNut,
    choLamMoi,
    loiLamMoi,
    ketQua,
    baoLuaChon,
    baoLamMoi,
    soChiTiet,
    boSungChiTiet,
    choTrong
  );

  hop.don(() => {
    luot++;
    luotLamMoi++;
    dangDocLai = false;
    dangLamMoi = false;
    hoTroLamMoi = false;
    nutLamMoi = null;
  });

  async function napBanDau() {
    if (!hop.song() || dangDocLai || dangLamMoi) return;
    dangDocLai = true;

    try {
      await docTatCa();
    } catch (e) {
      if (!hop.song() || daHuy(e)) return;

      if (mo404(e)) {
        daDoc = true;
        capNhat();
        return;
      }

      ketQua.replaceChildren(baoLoi(e, napBanDau));
    } finally {
      dangDocLai = false;
    }
  }

  void napBanDau();
  return hop;
}

export default moTuXa;
