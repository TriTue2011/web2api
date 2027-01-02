import {
  h, toast, trong, baoLoi, mo404
} from '../bo-phan.js';
import {
  mang, duongModule, oNhap, oBiMat, nhanO, ghiChu, khoi,
  nhomNut, daHuy, tenLoai
} from './chung.js';
import {
  vanBan, laBanGhi, maMuc, tachDoiSo, duLieuLoi,
  goiModule, loiMayChu, daRoi, baoThayDoi, hopModule,
  oChonModule, dongModule, bangModule, danhSachMa,
  quyenModule, danhSachTrongHop, moCaiModule
} from './cai-module.js';
import {
  moNguonGit, moDanhSachGit
} from './nguon-git.js';
import {
  moTuXa, moMoHinh, moThuChat
} from './tu-xa.js';

let soMenuQuanLy = 0;

function tenMuc(m) {
  return vanBan(m?.ten) || maMuc(m);
}

function laTuXa(m) {
  return m?.tu_xa === true || m?.tuXa === true ||
    m?.nguon === 'tu_xa';
}

function laBanMoi(m) {
  return m?.trang_thai === 'moi' ||
    m?.git?.trang_thai === 'moi' ||
    m?.thongBao?.trang_thai === 'moi' ||
    m?.chuaCai === true;
}

function laCapNhat(m) {
  return m?.trang_thai === 'co_ban_moi' ||
    m?.git?.trang_thai === 'co_ban_moi' ||
    m?.thongBao?.trang_thai === 'co_ban_moi' ||
    m?.coBanMoi === true || m?.cho_duyet_quyen === true;
}

function ghepMuc(m) {
  const catalog = m?.catalog || m?.danhMuc || {};
  const daCai = laBanGhi(m?.daCai) ? m.daCai : {};
  const tinhNang = m?.tinhNang || {};
  const git = m?.git || m?.thongBao || m?.thong_bao || {};
  return { ...git, ...catalog, ...tinhNang, ...daCai, ...m };
}

function maTruong(x) {
  if (typeof x === 'string') return x.trim();
  if (!laBanGhi(x)) return '';
  return vanBan(x.khoa) || vanBan(x.ma) || vanBan(x.ten);
}

function nhanTruong(x, ma) {
  if (!laBanGhi(x)) return ma;
  return vanBan(x.nhan) || vanBan(x.tieu_de) ||
    (x.khoa ? vanBan(x.ten) : '') || ma;
}

function kieuTruong(x) {
  if (!laBanGhi(x)) return '';
  return vanBan(x.kieu) || vanBan(x.loai);
}

function laKhoaBiMat(ma, kieu) {
  return kieu === 'bi_mat' || kieu === 'danh_sach_bi_mat' ||
    /(?:api[_-]?keys?|token|password|secret|cookie|mat_khau|bi_mat|khoa)/i.test(ma);
}

function layTruong(duLieu) {
  const truong = duLieu?.truong_cau_hinh;
  if (Array.isArray(truong)) return truong;
  if (laBanGhi(truong)) {
    return Object.entries(truong).map(([khoa, giaTri]) =>
      laBanGhi(giaTri) ? { ...giaTri, khoa } : { khoa }
    );
  }
  return [];
}

function cacMaPhuThuoc(m) {
  return mang(m?.can_module).map(x => typeof x === 'string'
    ? { id: x, ten: x } : x
  ).filter(x => laBanGhi(x) && maMuc(x));
}

function dongNhapBiMat(hop, nhan, khiDoi) {
  const o = oBiMat({ autocomplete: 'new-password' });
  const goc = nhanO(nhan, o);
  o.addEventListener('input', khiDoi);
  hop.don(() => { o.value = ''; });
  return { o, goc };
}

function truongDanhSach(hop, ten, khiDoi) {
  const cacO = new Set();
  const cacDong = h('div', { class: 'ht-cot' });
  const goc = h('div', { class: 'ht-cot' });
  let thuTu = 0;

  function them(datTieuDiem) {
    const { o, goc: nhap } = dongNhapBiMat(hop, `${ten} ${++thuTu}`, khiDoi);
    const dong = h('div', { class: 'ht-dong-khoa' });
    const bo = hop.nut('Bỏ dòng', () => {
      o.value = '';
      cacO.delete(o);
      dong.remove();
      khiDoi();
      if (!cacO.size) them(true);
    });
    cacO.add(o);
    dong.append(nhap, bo);
    cacDong.append(dong);
    if (datTieuDiem) o.focus();
  }

  them(false);
  goc.append(cacDong, hop.nut('Thêm dòng', () => them(true)));

  return {
    goc,
    lay() {
      const ds = [...cacO].map(o => o.value.trim()).filter(Boolean);
      return ds.length ? ds : undefined;
    },
    xoa() {
      for (const o of cacO) o.value = '';
    },
    dau() {
      return cacO.values().next().value;
    }
  };
}

function taoTruong(hop, x, giaTri, daCauHinh, khiDoi) {
  const ma = maTruong(x);
  if (!ma) return null;
  const ten = nhanTruong(x, ma);
  const kieu = kieuTruong(x);
  const batBuoc = x?.bat_buoc === true;
  const biMat = laKhoaBiMat(ma, kieu);
  const nhan = batBuoc ? `${ten} (bắt buộc)` : ten;
  const moTa = vanBan(x?.mo_ta);
  const coCu = daCauHinh && Object.hasOwn(giaTri, ma);

  if (kieu === 'danh_sach_bi_mat' || ma === 'api_keys') {
    const nhieu = truongDanhSach(hop, nhan, khiDoi);
    const goc = h('div', { class: 'ht-cot' },
      nhieu.goc,
      ...(moTa ? [ghiChu(moTa)] : []),
      ...(daCauHinh ? [
        ghiChu('Để trống nếu không muốn gửi danh sách mới.')
      ] : [])
    );
    return { ...nhieu, ma, goc, batBuoc, coCu, biMat: true, nhieu: true };
  }

  if (kieu === 'boolean' && !biMat) {
    const tich = oChonModule(nhan, giaTri[ma] === true, khiDoi);
    return {
      ma, batBuoc, coCu, biMat: false, goc: tich.goc,
      lay: () => tich.o.checked,
      dau: () => tich.o,
      xoa() {}
    };
  }

  const o = biMat || kieu !== 'chuoi'
    ? oBiMat({ autocomplete: 'new-password' })
    : oNhap({ autocomplete: 'off' });

  if (kieu === 'chuoi' && !biMat && typeof giaTri[ma] === 'string') {
    o.value = giaTri[ma];
  }
  const huongDan = [];
  if (moTa) huongDan.push(moTa);
  if (daCauHinh && (biMat || kieu !== 'chuoi')) {
    huongDan.push('Để trống nếu không muốn thay.');
  }
  o.addEventListener('input', () => {
    o.setCustomValidity('');
    khiDoi();
  });
  hop.don(() => {
    if (o.type === 'password') o.value = '';
  });

  return {
    ma, batBuoc, coCu, biMat: biMat || kieu !== 'chuoi',
    goc: nhanO(nhan, o, huongDan.join(' ')),
    lay() {
      if (o.type === 'password' && !o.value.trim()) return undefined;
      if (!o.value && !batBuoc && !coCu) return undefined;
      return o.value;
    },
    dau: () => o,
    xoa() {
      if (o.type === 'password') o.value = '';
    }
  };
}

function veKetQuaKhoa(j) {
  const ds = mang(j?.ket_qua_tung_khoa);
  if (!ds.length) return null;
  const dung = ds.filter(x => x?.ok === true).length;
  const loi = ds.filter(x => x?.ok === false).length;
  const noiDung = [];
  if (dung) noiDung.push(`${dung} khoá dùng được`);
  if (loi) noiDung.push(`${loi} khoá không dùng được`);
  return noiDung.length ? ghiChu(noiDung.join(' · '), loi ? 'canh-bao' : '') : null;
}

function veCauHinh(hop, ctx, m, j, sau, sauKhiLuu) {
  const id = maMuc(m);
  const ds = layTruong(j);
  if (!ds.length) return null;

  const giaTri = laBanGhi(j?.gia_tri) ? j.gia_tri : {};
  const daCauHinh = j?.da_cau_hinh === true;
  const bieuMau = h('div', { class: 'ht-bieu-mau ht-cot' });
  const ketQua = h('div', { class: 'ht-ket-qua', 'aria-live': 'polite' });
  const tinChungChi = h('div', { class: 'ht-cot' });
  const cacTruong = [];
  let veHienTai = null;
  let phienNhap = 0;

  function doi() {
    phienNhap++;
    veHienTai = null;
    tinChungChi.replaceChildren();
  }

  for (const x of ds) {
    const truong = taoTruong(hop, x, giaTri, daCauHinh, doi);
    if (!truong || cacTruong.some(y => y.ma === truong.ma)) continue;
    cacTruong.push(truong);
    bieuMau.append(truong.goc);
  }
  if (!cacTruong.length) return null;

  function xoaBiMat() {
    veHienTai = null;
    for (const truong of cacTruong) truong.xoa();
    tinChungChi.replaceChildren();
  }

  function layCauHinh() {
    const cacCap = [];
    for (const truong of cacTruong) {
      const gt = truong.lay();
      if (truong.batBuoc && !daCauHinh &&
          (gt === undefined || gt === '')) {
        const o = truong.dau();
        if (o) {
          o.setCustomValidity('Hãy điền thông tin bắt buộc này.');
          o.reportValidity();
          o.focus();
          o.addEventListener('input', () => o.setCustomValidity(''), {
            once: true
          });
        }
        return null;
      }
      if (gt !== undefined) cacCap.push([truong.ma, gt]);
    }
    return Object.fromEntries(cacCap);
  }

  function moiTinChungChi(duLieu, phien) {
    const ve = vanBan(duLieu?.ve);
    if (!ve) return false;
    veHienTai = ve;
    const ma = oBiMat({ autocomplete: 'off' });
    const nhan = nhanO('Mã xác nhận chứng chỉ', ma,
      'Chỉ nhập mã sau khi đã đối chiếu với máy bạn tin cậy.');
    const xacNhan = hop.nut('Tin chứng chỉ và thử lại', async b => {
      if (phien !== phienNhap || !veHienTai) {
        tinChungChi.replaceChildren();
        return;
      }
      if (!ma.value.trim()) {
        ma.setCustomValidity('Hãy nhập mã xác nhận.');
        ma.reportValidity();
        ma.focus();
        return;
      }
      if (!await hop.hoi({
        ten: 'Tin chứng chỉ này?',
        chu: `Chỉ tiếp tục nếu bạn đã kiểm tra chứng chỉ của ${tenMuc(m)}.`,
        nut: 'Tin và thử lại'
      })) return;
      const cauHinh = layCauHinh();
      if (!cauHinh || phien !== phienNhap) return;
      const json = {
        cau_hinh: cauHinh,
        ve: veHienTai,
        ma_hien_thi: ma.value.trim()
      };
      ma.value = '';
      veHienTai = null;
      await gui(b, 'tin-chung-chi', json, phien);
    }, 'nut-chinh');

    ma.addEventListener('input', () => ma.setCustomValidity(''));
    hop.don(() => { ma.value = ''; });
    tinChungChi.replaceChildren(
      khoi('Kiểm tra chứng chỉ',
        ghiChu('Chưa xác minh được chứng chỉ của nguồn.', 'canh-bao'),
        nhan, xacNhan
      )
    );
    return true;
  }

  async function xuLy(j, phien) {
    if (!hop.song() || phien !== phienNhap) return;
    const tinhTrang = veKetQuaKhoa(j);
    if (j?.ok !== true) {
      const choXacNhan = moiTinChungChi(j?.tin_chung_chi, phien);
      ketQua.replaceChildren(
        ...[tinhTrang].filter(Boolean),
        ...(!choXacNhan ? [
          ghiChu('Không lưu được cấu hình. Hãy kiểm tra lại thông tin đã nhập.', 'loi')
        ] : [])
      );
      return;
    }

    xoaBiMat();
    ketQua.replaceChildren(...[tinhTrang].filter(Boolean));
    toast(`Đã lưu cấu hình ${tenMuc(m)}`);
    sauKhiLuu?.(j);
    await baoThayDoi(ctx, sau, id, j);
  }

  async function gui(b, duoi, json, phien) {
    await hop.gui(b, ketQua, 'Đang kiểm tra và lưu cấu hình…',
      async () => {
        try {
          return await goiModule(duongModule(id, duoi), 'POST', json, [400]);
        } finally {
          delete json.cau_hinh;
          delete json.ve;
          delete json.ma_hien_thi;
        }
      },
      j => xuLy(j, phien),
      {
        biMat: true,
        an: bieuMau,
        loi: async e => {
          const j = duLieuLoi(e);
          if (j?.ok !== false && !j?.tin_chung_chi) return false;
          await xuLy(j, phien);
          return true;
        }
      }
    );
  }

  const luu = hop.nut('Kiểm tra và lưu', async b => {
    const cauHinh = layCauHinh();
    if (!cauHinh) return;
    if (daCauHinh && cacTruong.some(x =>
      x.nhieu && Object.hasOwn(cauHinh, x.ma)
    )) {
      if (!await hop.hoi({
        ten: 'Gửi danh sách khoá mới?',
        chu: `Máy chủ sẽ kiểm tra danh sách mới cho ${tenMuc(m)}. Các khoá cũ có thể bị thay.`,
        nut: 'Gửi danh sách',
        nguyHiem: true
      })) return;
    }
    const phien = phienNhap;
    veHienTai = null;
    tinChungChi.replaceChildren();
    await gui(b, 'cai', { cau_hinh: cauHinh }, phien);
  }, 'nut-chinh');

  hop.don(xoaBiMat);
  bieuMau.append(luu, ketQua, tinChungChi);
  return khoi('Cấu hình', bieuMau);
}

/*
 * Máy chủ không đặt khuôn chung cho sức khoẻ. Chỉ đưa lên màn
 * các số đo và cờ đơn giản, không in nguyên phản hồi của module.
 */
function veSucKhoe(j) {
  if (!laBanGhi(j)) return ghiChu('Đã nhận phản hồi kiểm tra.');
  const cacDong = [];
  for (const [ma, gt] of Object.entries(j)) {
    if (/(?:token|secret|key|khoa|password|cookie|mat_khau|bi_mat|ma_xac_nhan)/i.test(ma)) {
      continue;
    }
    if (typeof gt !== 'boolean' && !Number.isFinite(gt)) continue;
    const nhan = ma.replaceAll('_', ' ').trim();
    if (!nhan || nhan.length > 100) continue;
    const hienThi = typeof gt === 'boolean' ? gt ? 'Có' : 'Không' :
      gt.toLocaleString('vi-VN', { maximumFractionDigits: 3 });
    cacDong.push(dongModule(
      nhan.slice(0, 1).toUpperCase() + nhan.slice(1), hienThi
    ));
  }
  return cacDong.length
    ? bangModule(...cacDong)
    : ghiChu('Đã nhận phản hồi kiểm tra.');
}

function phanSucKhoe(hop, m) {
  const vung = h('div', { class: 'ht-cot' });
  const ketQua = h('div', { class: 'ht-ket-qua', 'aria-live': 'polite' });
  const kiemTra = hop.nut('Kiểm tra sức khoẻ', b =>
    hop.gui(b, ketQua, 'Đang kiểm tra sức khoẻ…',
      () => goiModule(duongModule(m.id, 'suc-khoe')),
      j => ketQua.replaceChildren(veSucKhoe(j)),
      { an: vung, ghi: false }
    )
  );
  vung.append(kiemTra, ketQua);
  return vung;
}

function noiDungGo(m) {
  if (laTuXa(m)) {
    return 'Đăng ký nguồn từ xa sẽ bị xoá khỏi w2a. Không có cách hoàn tác trong trang này.';
  }
  if (m.nguon === 'anh') {
    return 'Cấu hình sẽ bị xoá. Mã module đi kèm máy chủ vẫn còn.';
  }
  if (m.nguon === 'du_lieu') {
    return 'Thư mục module trên đĩa dữ liệu sẽ bị gỡ. Module phụ thuộc không tự bị gỡ. Không có cách hoàn tác.';
  }
  return 'Module sẽ bị gỡ theo nơi lưu của nó. Không có cách hoàn tác trong trang này.';
}

/*
 * Nút ba chấm mở danh sách việc ngay trong hộp chi tiết.
 * Giữ nguyên nút, vị trí và tiêu điểm khi mở hoặc thu danh sách.
 * Chỉ tạo hộp xác nhận khi người dùng chọn việc nguy hiểm.
 */
function phanQuanLy(hop, ctx, m, sau, dau, khiXoaKhoa) {
  const id = maMuc(m);
  const ten = tenMuc(m);
  const tuXa = laTuXa(m);
  const trongAnh = !tuXa && m.nguon === 'anh';
  const maMenu = `ht-quan-ly-module-${++soMenuQuanLy}`;

  const goc = h('div', {
    class: 'ht-vung',
    id: maMenu
  });
  const cacNut = h('div', {
    class: 'ht-menu',
    role: 'group',
    'aria-label': `Quản lý ${ten}`
  });
  const ketQua = h('div', {
    class: 'ht-ket-qua',
    'aria-live': 'polite'
  });

  let daCauHinh = m.da_cau_hinh === true;
  let coDuongXoaKhoa = !tuXa;
  let coDuongGo = true;
  let dangMo = false;
  let dangGui = false;
  let daGo = false;

  const duocXoaKhoa = () =>
    !daGo && coDuongXoaKhoa && daCauHinh;

  const duocGo = () =>
    !daGo && coDuongGo && (!trongAnh || daCauHinh);

  function veChuaGo(j) {
    ketQua.replaceChildren(khoi('Chưa thể gỡ module',
      ghiChu('Các module sau vẫn cần module này:', 'canh-bao'),
      danhSachMa(j.dang_duoc_can_boi)
    ));
  }

  function datMo(giaTri) {
    if (!hop.song() || daGo) return;

    dangMo = giaTri && (duocXoaKhoa() || duocGo());
    mo.setAttribute('aria-expanded', String(dangMo));

    if (dangMo) {
      if (cacNut.parentNode !== goc) goc.append(cacNut);
    } else {
      cacNut.remove();
    }
  }

  const mo = hop.nut('…', b => {
    datMo(!dangMo);
    b.focus({ preventScroll: true });
  }, 'nut-icon', {
    'aria-label': `Quản lý ${ten}`,
    'aria-expanded': 'false',
    'aria-controls': maMenu,
    title: `Quản lý ${ten}`,
    'data-bam': 'mo-quan-ly-module'
  });

  const xoaKhoa = hop.nut('Xoá cấu hình và khoá', async b => {
    if (dangGui || !duocXoaKhoa()) return;

    dangGui = true;
    try {
      if (!await hop.hoi({
        ten: `Xoá cấu hình ${ten}?`,
        chu: 'Toàn bộ cấu hình và khoá của module sẽ bị xoá. Bản đang chạy sẽ dừng. Mã module vẫn còn. Không thể khôi phục cấu hình đã xoá.',
        nut: 'Xoá cấu hình',
        nguyHiem: true
      })) return;

      if (!hop.hien() || !duocXoaKhoa()) return;

      await hop.gui(b, ketQua, 'Đang xoá cấu hình…',
        () => goiModule(duongModule(id, 'khoa'), 'DELETE'),
        async j => {
          if (!hop.song() || daGo) return;
          if (j?.ok !== true || j.id !== id) {
            throw loiMayChu(j, 'Không xoá được cấu hình.');
          }

          const nhan = j.da_xoa
            ? 'Đã xoá cấu hình và khoá.'
            : 'Không còn cấu hình để xoá.';

          datMo(false);
          capNhat(false);
          ketQua.replaceChildren(ghiChu(nhan));
          khiXoaKhoa?.();

          if (mo.isConnected) {
            mo.focus({ preventScroll: true });
          }

          toast(nhan);
          await baoThayDoi(ctx, sau, id, j);
        },
        {
          an: () => {
            coDuongXoaKhoa = false;
            veNut();
          }
        }
      );
    } finally {
      dangGui = false;
    }
  }, 'nut-nguy');

  const go = hop.nut(trongAnh ? 'Gỡ cấu hình' : 'Gỡ module', async b => {
    if (dangGui || !duocGo()) return;

    dangGui = true;
    try {
      if (!await hop.hoi({
        ten: `Gỡ ${ten}?`,
        chu: noiDungGo(m),
        nut: trongAnh ? 'Gỡ cấu hình' : 'Gỡ module',
        nguyHiem: true
      })) return;

      if (!hop.hien() || !duocGo()) return;

      await hop.gui(b, ketQua, 'Đang gỡ module…',
        () => goiModule(duongModule(id), 'DELETE', undefined, [409]),
        async j => {
          if (!hop.song() || daGo) return;
          if (j?.ma === 'module_dang_duoc_can') {
            veChuaGo(j);
            return;
          }
          if (j?.ok !== true || j.id !== id) {
            throw loiMayChu(j, 'Không gỡ được module.');
          }

          daGo = true;
          const nhan = trongAnh
            ? `Đã gỡ cấu hình ${ten}` : `Đã gỡ ${ten}`;
          const goiY = mang(j?.hoi_giu_phu_thuoc)
            .filter(ma => typeof ma === 'string' && ma.trim());

          const cacPhan = [h('strong', {}, nhan)];
          if (vanBan(j.ghi_chu)) cacPhan.push(ghiChu(j.ghi_chu));
          if (vanBan(j.canh_bao)) {
            cacPhan.push(ghiChu(j.canh_bao, 'canh-bao'));
          }

          if (goiY.length) {
            const ds = danhSachTrongHop(hop, {
              ds: [...new Set(goiY)].map(ma => ({
                id: ma,
                ten: ctx.lay?.(ma)?.ten || ma
              })),
              khoa: x => x.id,
              tim: x => `${x.ten} ${x.id}`,
              nhanTim: 'Tìm module được giữ lại',
              ve: x => hop.nut(x.ten, () =>
                moModule(ctx, { id: x.id }, sau))
            });

            cacPhan.push(khoi('Module không còn được yêu cầu',
              ghiChu('Các module này vẫn được giữ lại. Bạn có thể mở từng mục để xem.'),
              ds.goc
            ));
          }

          const xong = hop.nut('Xong', () => hop.dong(), 'nut-chinh');
          hop.than.replaceChildren(...cacPhan);
          hop.chan.replaceChildren(xong);
          xong.focus({ preventScroll: true });

          toast(nhan);
          await baoThayDoi(ctx, sau, id, j);
        },
        {
          an: () => {
            coDuongGo = false;
            veNut();
          },
          loi: e => {
            const j = duLieuLoi(e);
            if (j?.ma !== 'module_dang_duoc_can') return false;
            veChuaGo(j);
            return true;
          }
        }
      );
    } finally {
      dangGui = false;
    }
  }, 'nut-nguy');

  function veNut() {
    if (!hop.song() || daGo) return;

    // Không dựng nút rỗng hay để nút ẩn trong danh sách thao tác.
    if (duocXoaKhoa()) {
      if (xoaKhoa.parentNode !== cacNut) cacNut.prepend(xoaKhoa);
    } else {
      xoaKhoa.remove();
    }

    if (duocGo()) {
      if (go.parentNode !== cacNut) cacNut.append(go);
    } else {
      go.remove();
    }

    if (!cacNut.childElementCount) {
      datMo(false);
      mo.remove();
      return;
    }

    // Không thay nút khi kết quả đọc cấu hình về muộn.
    if (mo.parentNode !== dau) dau.prepend(mo);
  }

  function capNhat(giaTri) {
    if (!hop.song() || daGo) return;
    daCauHinh = giaTri === true;
    m.da_cau_hinh = daCauHinh;
    veNut();
  }

  veNut();

  return {
    goc,
    ketQua,
    capNhat,
    daGo: () => daGo
  };
}

function veThongTin(hop, ctx, m, sau) {
  const cacPhan = [];
  const moTa = vanBan(m.mo_ta);
  if (moTa) cacPhan.push(ghiChu(moTa));
  const loai = vanBan(m.loai);
  const ten = vanBan(m.loai_ten) || (loai ? tenLoai(loai) : '');
  const phienBan = vanBan(m.phien_ban) || vanBan(m.phien_ban_cu);
  const thongTin = [
    dongModule('Mã module', maMuc(m)),
    dongModule('Loại', ten),
    dongModule('Phiên bản', phienBan),
    dongModule('Tiền tố', m.tien_to),
    dongModule('Nguồn', laTuXa(m) ? 'Từ xa' :
      m.nguon === 'anh' ? 'Đi kèm máy chủ' :
      m.nguon === 'du_lieu' ? 'Đĩa dữ liệu' : ''),
    dongModule('Nguồn Git', m.nguon_id)
  ].filter(Boolean);

  if (thongTin.length) cacPhan.push(bangModule(...thongTin));
  if (m.cho_duyet_loi === true) {
    cacPhan.push(ghiChu('Không đọc được bản đang chờ duyệt.', 'loi'));
  }
  if (m.trang_thai === 'nguon_da_go') {
    cacPhan.push(ghiChu('Nguồn Git của module này đã bị gỡ.', 'canh-bao'));
  }
  if (m.trang_thai === 'loi_manifest') {
    cacPhan.push(ghiChu(vanBan(m.ly_do) ||
      'Không đọc được thông tin khai báo của module.', 'loi'));
  }

  const phuThuoc = cacMaPhuThuoc(m);
  if (phuThuoc.length) {
    const ds = danhSachTrongHop(hop, {
      ds: phuThuoc,
      khoa: x => x.id,
      tim: x => `${x.id} ${vanBan(x.ten)}`,
      nhanTim: 'Tìm module cần dùng',
      ve: x => hop.nut(tenMuc(x), () => moModule(ctx, x, sau))
    });
    cacPhan.push(khoi('Module cần dùng', ds.goc));
  }

  if (m.quyen != null) {
    cacPhan.push(khoi('Quyền xin', quyenModule(m.quyen)));
  }
  if (mang(m.cung_cap).length) {
    cacPhan.push(khoi('Khả năng', danhSachMa(m.cung_cap)));
  }
  return h('div', { class: 'ht-cot' }, ...cacPhan);
}

function coTroChuyen(m) {
  return mang(m?.cung_cap).includes('chat') ||
    m?.loai === 'ai' || laTuXa(m);
}

function veChiTiet(hop, ctx, m, sau) {
  if (!hop.song()) return;
  const id = maMuc(m);
  const thongTin = veThongTin(hop, ctx, m, sau);
  const cauHinh = h('div', { class: 'ht-cot' });
  const dau = h('div', { class: 'ht-hang' });
  const tinhTrang = h('div', {
    class: 'ht-tinh-trang',
    'aria-live': 'polite'
  });
  const thaoTac = h('div', { class: 'ht-hang-nut' });
  const daCai = !laBanMoi(m);
  const capNhat = laCapNhat(m);

  const quanLy = daCai ? phanQuanLy(hop, ctx, m, sau, dau, () => {
    m.da_cau_hinh = false;
    veTrangThai();
    void docCauHinh();
  }) : null;

  function veTrangThai() {
    if (!hop.song() || quanLy?.daGo()) return;

    const cacTrangThai = [];
    if (laTuXa(m) && typeof m.bat === 'boolean') {
      cacTrangThai.push(m.bat ? 'Đang bật' : 'Đang tắt');
    }
    if (m.can_cau_hinh === true && m.da_cau_hinh === false) {
      cacTrangThai.push('Cần cấu hình');
    } else if (m.da_cau_hinh === true) {
      cacTrangThai.push('Đã kết nối');
    }
    if (m.cho_duyet_quyen === true) cacTrangThai.push('Chờ duyệt quyền');
    else if (capNhat) cacTrangThai.push('Có bản mới');
    if (!daCai) cacTrangThai.push('Chưa cài');

    const chu = cacTrangThai.join(' · ');
    if (tinhTrang.textContent !== chu) tinhTrang.textContent = chu;

    if (chu) {
      if (tinhTrang.parentNode !== dau) dau.append(tinhTrang);
    } else {
      tinhTrang.remove();
    }
  }

  function docCauHinh() {
    if (!daCai || laTuXa(m) || quanLy?.daGo()) {
      return Promise.resolve();
    }

    return hop.doc(cauHinh, () => goiModule(
      duongModule(id, 'cau-hinh')
    ), j => {
      if (!hop.song() || quanLy?.daGo()) return null;

      if (typeof j?.da_cau_hinh === 'boolean') {
        m.da_cau_hinh = j.da_cau_hinh;
        quanLy?.capNhat(j.da_cau_hinh);
        veTrangThai();
      }
      return veCauHinh(hop, ctx, m, j, sau, () => {
        if (!hop.song() || quanLy?.daGo()) return;
        m.da_cau_hinh = true;
        quanLy?.capNhat(true);
        veTrangThai();
      });
    });
  }

  veTrangThai();

  // Đặt nút quản lý trước phần nội dung có thể dài hoặc đang nạp.
  // Bấm nút không thay thân hộp và không tạo bậc hộp mới.
  hop.than.replaceChildren(dau);
  if (quanLy) {
    hop.than.append(quanLy.goc, quanLy.ketQua);
  }
  hop.than.append(thongTin);
  hop.chan.replaceChildren();

  if (laBanMoi(m) || capNhat) {
    const nhan = m.cho_duyet_quyen ? 'Xem bản chờ duyệt' :
      laBanMoi(m) ? 'Xem kế hoạch cài' : 'Xem bản mới';
    hop.chan.append(hop.nut(nhan, () => moCaiModule(ctx, m,
      async (ma, j) => {
        if (hop.song() && ma === id) hop.dong();
        await baoThayDoi(ctx, sau, ma, j);
      }
    ), 'nut-chinh'));
  }

  if (!daCai) return;

  if (!laTuXa(m)) {
    hop.than.append(cauHinh);
    void docCauHinh();
  }

  if (coTroChuyen(m)) {
    thaoTac.append(
      hop.nut('Mô hình', () => moMoHinh(ctx, m, sau)),
      hop.nut('Thử trò chuyện', () => moThuChat(ctx, m))
    );
  }

  if (laTuXa(m) && typeof m.bat === 'boolean') {
    const bao = h('div', { class: 'ht-ket-qua', 'aria-live': 'polite' });
    const bat = oChonModule('Bật module', m.bat, async (gt, o) => {
      const truoc = m.bat;
      if (!gt && !await hop.hoi({
        ten: `Tắt ${tenMuc(m)}?`,
        chu: 'Các yêu cầu mới sẽ không dùng được module này cho đến khi bật lại.',
        nut: 'Tắt module',
        nguyHiem: true
      })) {
        o.checked = truoc;
        return;
      }
      if (!hop.song() || quanLy?.daGo()) return;
      o.disabled = true;
      try {
        const j = await goiModule(duongModule(id, 'bat-tat'), 'POST', {
          bat: gt
        });
        if (!hop.song() || quanLy?.daGo()) return;
        if (j?.ok !== true || typeof j.bat !== 'boolean') {
          throw loiMayChu(j, 'Không đổi được trạng thái module.');
        }
        m.bat = j.bat;
        o.checked = j.bat;
        bao.replaceChildren();
        veTrangThai();
        toast(j.bat ? 'Đã bật module.' : 'Đã tắt module.');
        await baoThayDoi(ctx, sau, id, j);
      } catch (e) {
        if (!hop.song() || quanLy?.daGo() || daHuy(e)) return;
        o.checked = truoc;
        if (mo404(e)) {
          bat.goc.hidden = true;
        } else {
          bao.replaceChildren(baoLoi(e, () => {
            if (hop.song() && !quanLy?.daGo()) o.click();
          }));
        }
      } finally {
        if (hop.song()) o.disabled = false;
      }
    });
    hop.than.append(bat.goc, bao);
  }

  if (thaoTac.childElementCount) hop.than.append(thaoTac);
  hop.than.append(phanSucKhoe(hop, m));
}

function timTrongNguCanh(ctx, id) {
  for (const bang of [ctx?.theoId, ctx?.moduleTheoId, ctx?.banDo]) {
    if (bang instanceof Map && bang.has(id)) return bang.get(id);
    if (laBanGhi(bang) && Object.hasOwn(bang, id)) return bang[id];
  }
  for (const ds of [ctx?.danhSach, ctx?.modules, ctx?.ds]) {
    if (!Array.isArray(ds)) continue;
    const m = ds.find(x => maMuc(x) === id);
    if (m) return m;
  }
  return null;
}

async function timModule(id) {
  const cacDuong = [
    'api/modules',
    'api/modules/catalog',
    'api/modules/thong-bao',
    'api/tinh-nang'
  ];
  const kq = await Promise.allSettled(cacDuong.map(duong => goiModule(duong)));
  const cacLoi = kq.filter(x => x.status === 'rejected' && !mo404(x.reason));
  const lay = i => kq[i].status === 'fulfilled' ? kq[i].value : null;
  const daCai = mang(lay(0)?.modules).find(x => x?.id === id);
  const catalog = mang(lay(1)?.modules).find(x => x?.id === id);
  const git = mang(lay(2)?.danh_sach).find(x => x?.id === id);
  const tinhNang = mang(lay(3)?.modules).find(x => x?.id === id);

  if (!daCai && !catalog && !git && !tinhNang) {
    if (cacLoi.length) throw cacLoi[0].reason;
    return null;
  }
  return {
    ...git, ...catalog, ...tinhNang, ...daCai, id,
    git, catalog, tinhNang,
    chuaCai: !daCai && !catalog && git?.trang_thai === 'moi'
  };
}

export function moModule(...doiSo) {
  const { ctx, m, sau } = tachDoiSo(...doiSo);
  const id = maMuc(m);
  if (!id || daRoi(ctx)) return;
  const trongDanhSach = timTrongNguCanh(ctx, id);
  const duLieu = ghepMuc({ ...(trongDanhSach || {}), ...m, id });
  const hop = hopModule(ctx, tenMuc(duLieu) || id);
  const coChiTiet = Boolean(
    duLieu.nguon || duLieu.catalog || duLieu.git || duLieu.tinhNang ||
    typeof duLieu.da_cau_hinh === 'boolean' ||
    typeof duLieu.tu_xa === 'boolean' || duLieu.trang_thai
  );

  if (coChiTiet) {
    try {
      veChiTiet(hop, ctx, duLieu, sau);
    } catch (e) {
      hop.than.replaceChildren(baoLoi(e, () => {
        hop.dong();
        moModule(ctx, { id }, sau);
      }));
    }
  } else {
    const vung = h('div', { class: 'ht-cot' });
    hop.than.append(vung);
    void hop.doc(vung, () => timModule(id), j => {
      if (!j) return trong('Không tìm thấy module này.');
      veChiTiet(hop, ctx, ghepMuc(j), sau);
    }, {
      an: () => hop.than.replaceChildren(trong('Chưa có gì ở đây'))
    });
  }
  return hop;
}

export function moThemModule(...doiSo) {
  const { ctx, sau } = tachDoiSo(...doiSo);
  if (daRoi(ctx)) return;
  const hop = hopModule(ctx, 'Thêm module');
  const git = h('div', { class: 'ht-cot' });
  const nguon = h('div', { class: 'ht-cot' });
  const tuXa = h('div', { class: 'ht-cot' });
  const choTrong = h('div', {});
  let soPhanXong = 0;

  hop.than.append(git, nguon, tuXa, choTrong);

  function xemTrong() {
    soPhanXong++;
    if (soPhanXong >= 3 && git.hidden && nguon.hidden && tuXa.hidden) {
      choTrong.replaceChildren(trong('Chưa có gì ở đây'));
    }
  }

  void hop.doc(git, () => goiModule('api/modules/thong-bao'), j => {
    const cacBan = mang(j?.danh_sach).filter(x => x?.trang_thai === 'moi');
    if (!cacBan.length) return null;
    const ds = danhSachTrongHop(hop, {
      ds: cacBan,
      khoa: x => `${x.nguon_id}/${x.id}`,
      tim: x => [x.ten, x.id, x.mo_ta, x.loai_ten, x.nguon_id]
        .map(vanBan).join(' '),
      nhanTim: 'Tìm module để cài',
      ve: x => h('div', { class: 'ht-dong-nguon' },
        h('div', { class: 'ht-cot' },
          h('strong', {}, tenMuc(x)),
          ...(vanBan(x.mo_ta) ? [
            h('span', { class: 'ht-mo-ta' }, x.mo_ta)
          ] : []),
          h('span', { class: 'ht-meta' },
            [x.nguon_id, x.phien_ban_moi].map(vanBan).filter(Boolean).join(' · ')
          )
        ),
        hop.nut('Xem kế hoạch', () => moCaiModule(ctx, x,
          async (ma, kq) => {
            if (hop.song() && ma === x.id) {
              ds.bo(`${x.nguon_id}/${x.id}`);
            }
            await baoThayDoi(ctx, sau, ma, kq);
          }
        ))
      )
    });
    return khoi('Cài từ Git', ds.goc);
  }, { ketThuc: xemTrong });

  void hop.doc(nguon, () => goiModule('api/nguon-git'), () =>
    hop.nut('Quản lý nguồn Git', () => moNguonGit(ctx, sau)),
  { ketThuc: xemTrong });

  void hop.doc(tuXa, () => goiModule('api/modules/tu-xa/preset'), () =>
    hop.nut('Thêm module từ xa', () => moTuXa(ctx, sau), 'nut-chinh'),
  { ketThuc: xemTrong });

  return hop;
}

export function moQuanLyModule(...doiSo) {
  const { ctx, sau } = tachDoiSo(...doiSo);
  if (daRoi(ctx)) return;
  const hop = hopModule(ctx, 'Quản lý module');
  const cacNguon = h('div', { class: 'ht-cot' });
  const cacBan = h('div', { class: 'ht-cot' });
  const ketQua = h('div', { class: 'ht-ket-qua', 'aria-live': 'polite' });
  const nap = hop.nut('Nạp lại module', async b => {
    await hop.gui(b, ketQua, 'Đang nạp lại module…',
      () => goiModule('api/modules/nap-lai', 'POST'),
      async j => {
        const loi = mang(j?.loi);
        const cacDong = [];
        for (const [k, nhan] of [
          ['them', 'Đã thêm'], ['doi', 'Đã đổi'], ['go', 'Đã gỡ']
        ]) {
          if (Number.isInteger(j?.[k])) {
            cacDong.push(dongModule(nhan, j[k]));
          } else if (Array.isArray(j?.[k]) && j[k].length) {
            const ds = danhSachMa(j[k]);
            if (ds) cacDong.push(khoi(nhan, ds));
          }
        }
        if (loi.length) {
          const ds = loi.map(x => vanBan(x?.ly_do)).filter(Boolean);
          cacDong.push(khoi('Lỗi khi nạp',
            ghiChu(`Có ${loi.length} mục không đọc được.`, 'loi'),
            ...(ds.length ? [danhSachMa(ds)] : [])
          ));
        }
        ketQua.replaceChildren(...cacDong.filter(Boolean));
        toast(loi.length ? 'Đã nạp lại, có mục gặp lỗi.' : 'Đã nạp lại module.');
        await baoThayDoi(ctx, sau, '', j);
      }
    );
  }, 'nut-chinh');

  hop.than.append(cacNguon, cacBan, ketQua);
  hop.chan.append(nap);

  void hop.doc(cacNguon, () => goiModule('api/nguon-git'), () =>
    hop.nut('Quản lý nguồn Git', () => moNguonGit(ctx, sau))
  );

  void hop.doc(cacBan, () => goiModule('api/modules/thong-bao'), j => {
    if (!mang(j?.danh_sach).length) return null;
    return hop.nut('Xem module từ Git', () => moDanhSachGit(ctx, sau));
  });

  return hop;
}

export function moCauHinhModule(...doiSo) {
  return moModule(...doiSo);
}

export {
  moNguonGit, moDanhSachGit, moTuXa, moMoHinh, moThuChat, moCaiModule
};

export const moChiTietModule = moModule;
export const moPopupModule = moModule;
export const popupModule = moModule;
export const moChiTiet = moModule;
export const xemModule = moModule;
export const moCauHinh = moCauHinhModule;
export const moThem = moThemModule;
export const themModule = moThemModule;
export const moQuanLy = moQuanLyModule;
export const quanLyModule = moQuanLyModule;
export const moCaiTuGit = moDanhSachGit;
export const moThemTuXa = moTuXa;
export default moModule;
