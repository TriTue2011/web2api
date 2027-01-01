// Danh sách Module. Ghép danh mục, tình trạng đã cài và các nguồn Git.
import {
  h, bieuTuong, khungHai, hangMuc, oTich, cho, mo404, baoLoi, trong, toast,
} from '../bo-phan.js';
import {
  K, mang, chu, doiTuong, cacMa, maDuong, duongModule, goi,
  phamVi, daHuy, loiHuy, thongDiep, nut, oNhap, ghiChu, xacNhan,
  danhSach, tenLoai, cacPhuThuoc, moTaNgan,
} from './chung.js';

const PHAN = {
  modules: {
    ten: 'Module đã cài',
    duong: 'api/modules',
    mang: 'modules',
  },
  catalog: {
    ten: 'Danh mục module',
    duong: 'api/modules/catalog',
    mang: 'modules',
  },
  tinhNang: {
    ten: 'Tính năng',
    duong: 'api/tinh-nang',
    mang: 'modules',
  },
  thongBao: {
    ten: 'Bản mới từ Git',
    duong: 'api/modules/thong-bao',
    mang: 'danh_sach',
  },
  gitChinh: {
    ten: 'Nguồn Git chính',
    duong: 'api/nguon-git',
  },
  gitPhu: {
    ten: 'Các nguồn Git',
    duong: 'api/nguon-git/nguon',
    mang: 'nguon',
  },
};

function maHopLe(v) {
  const id = chu(v);
  if (!id) return '';
  try {
    maDuong(id);
    return id;
  } catch {
    return '';
  }
}

function theoMa(ds) {
  const bang = new Map();
  for (const m of mang(ds)) {
    if (!doiTuong(m)) continue;
    const id = maHopLe(m.id);
    if (id) bang.set(id, m);
  }
  return bang;
}

function phienBan(v) {
  if (typeof v === 'string') return chu(v);
  if (Number.isFinite(v)) return String(v);
  return '';
}

function thongTinGit(thongBao) {
  const bang = new Map();
  for (const g of mang(thongBao?.danh_sach)) {
    if (!doiTuong(g)) continue;
    const id = maHopLe(g.id);
    if (!id) continue;
    if (!bang.has(id)) bang.set(id, []);
    bang.get(id).push(g);
  }
  return bang;
}

function loaiCua(c, m, t, g, laGpu) {
  if (laGpu) return 'gpu';
  return chu(c?.loai) || chu(t?.loai) || chu(m?.loai)
    || chu(g?.loai) || 'khac';
}

function layNhomCon(info) {
  const n = info?.nhom_con;
  if (!doiTuong(n) || !chu(n.id)) return null;
  return {
    id: chu(n.id),
    ten: chu(n.ten) || chu(n.id),
    thuTu: Number.isFinite(n.thu_tu) ? n.thu_tu : null,
  };
}

function trangThaiCua(x) {
  const ds = [];
  let mau = '';

  if (x.choDuyetLoi) {
    ds.push('Lỗi đọc bản chờ duyệt');
    mau = 'loi';
  } else if (x.choDuyet) {
    ds.push('Chờ duyệt quyền');
    mau = 'cho';
  }

  if (x.coBanMoi) {
    const ban = [...new Set(x.git
      .filter((g) => g.trang_thai === 'co_ban_moi')
      .map((g) => phienBan(g.phien_ban_moi))
      .filter(Boolean))];
    ds.push(ban.length === 1 ? `Có bản mới ${ban[0]}` : 'Có bản mới');
    if (!mau) mau = 'cho';
  }

  if (x.loiGit && !x.daCai && !x.chuaCai) {
    ds.push('Lỗi thông tin cài đặt');
    mau = 'loi';
  } else if (x.chuaCai) {
    ds.push('Chưa cài');
    if (!mau) mau = 'tat';
  } else if (x.tuXa && x.bat === false) {
    ds.push('Đã tắt');
    if (!mau) mau = 'tat';
  } else if (x.canCauHinh) {
    ds.push('Cần cấu hình');
    if (!mau) mau = 'cho';
  } else if (x.lienKet) {
    ds.push('Đã liên kết');
    if (!mau) mau = 'tot';
  } else if (x.daCai) {
    ds.push(x.banGhi?.can_cau_hinh === false ? 'Chờ liên kết' : 'Đã cài');
  }

  if (x.nguonDaGo) {
    ds.push('Nguồn đã gỡ');
    if (!mau) mau = 'cho';
  }
  if (x.tinhNang?.het_luot === true) {
    ds.push('Không còn trả lời');
    mau = 'loi';
  }
  return { chu: ds.join(' · '), mau };
}

function ghepDuLieu(dl) {
  const catalog = theoMa(dl.catalog?.modules);
  const modules = theoMa(dl.modules?.modules);
  const tinhNang = theoMa(dl.tinhNang?.modules);
  const git = thongTinGit(dl.thongBao);
  const moiNhat = new Set(cacMa(dl.thongBao?.moi_nhat));
  const loai = new Map();

  for (const l of mang(dl.tinhNang?.loai)) {
    if (chu(l?.ma)) loai.set(l.ma, l);
  }

  const ids = new Set([
    ...catalog.keys(),
    ...modules.keys(),
    ...tinhNang.keys(),
    ...git.keys(),
    ...moiNhat,
  ]);

  const ds = [];
  for (const id of ids) {
    if (!maHopLe(id)) continue;
    const c = catalog.get(id);
    const m = modules.get(id);
    const t = tinhNang.get(id);
    const cacBan = git.get(id) || [];
    const g = cacBan.find((b) => b.trang_thai === 'co_ban_moi')
      || cacBan.find((b) => b.trang_thai === 'moi')
      || cacBan[0];

    const laGpu = t?.la_nut_gpu === true || m?.la_nut_gpu === true;
    const tuXa = t?.tu_xa === true || m?.tu_xa === true
      || m?.nguon === 'tu_xa' || laGpu;
    const nguon = chu(c?.nguon) || chu(m?.nguon);
    const coBanMoi = cacBan.some((b) => b.trang_thai === 'co_ban_moi');
    const nguonDaGo = cacBan.some((b) => b.trang_thai === 'nguon_da_go');
    const loiGit = cacBan.some((b) => b.trang_thai === 'loi_manifest');
    const daCai = !!c || !!t || tuXa || moiNhat.has(id)
      || nguon === 'anh' || nguon === 'du_lieu'
      || coBanMoi || nguonDaGo;
    const chuaCai = !daCai && cacBan.some((b) => b.trang_thai === 'moi');
    const lienKet = t?.da_lien_ket === true
      || m?.da_cau_hinh === true || c?.da_cau_hinh === true;
    const truong = mang(c?.truong_cau_hinh);
    const canCauHinh = daCai && !tuXa && !lienKet
      && (m?.can_cau_hinh === true
        || (typeof m?.can_cau_hinh !== 'boolean'
          && truong.some((v) => v?.bat_buoc === true)));

    // Chỉ nguồn từ xa có đường bật tắt. Không dùng trạng thái liên kết thay cho cờ bật.
    let bat = null;
    if (tuXa) {
      if (typeof m?.bat === 'boolean') bat = m.bat;
      else if (typeof t?.bat === 'boolean') bat = t.bat;
      else if (t?.tu_xa === true) bat = true;
    }

    const maLoai = loaiCua(c, m, t, g, laGpu);
    const l = loai.get(maLoai);
    const ten = chu(c?.ten) || chu(m?.ten) || chu(t?.ten) || chu(g?.ten) || id;
    const moTa = chu(c?.mo_ta) || chu(m?.mo_ta) || chu(g?.mo_ta);
    const info = c || m || t || g || {};
    const can = Array.isArray(c?.can_module)
      ? cacPhuThuoc(c)
      : Array.isArray(m?.can_module)
        ? cacPhuThuoc(m) : cacPhuThuoc(g);

    const x = {
      id,
      ten,
      moTa,
      loai: maLoai,
      tenLoai: chu(l?.ten) || chu(c?.loai_ten) || chu(g?.loai_ten)
        || tenLoai(maLoai),
      thuTu: [l?.thu_tu, c?.loai_thu_tu, g?.loai_thu_tu]
        .find(Number.isFinite) ?? null,
      nhomCon: layNhomCon(c) || layNhomCon(g),
      phienBan: phienBan(c?.phien_ban) || phienBan(m?.phien_ban)
        || phienBan(g?.phien_ban_cu)
        || (!daCai ? phienBan(g?.phien_ban_moi) : ''),
      nguon,
      tuXa,
      laGpu,
      bat,
      daCai,
      chuaCai,
      lienKet,
      canCauHinh,
      coBanMoi,
      nguonDaGo,
      loiGit,
      moiNhat: moiNhat.has(id),
      choDuyet: m?.cho_duyet_quyen === true,
      choDuyetLoi: m?.cho_duyet_loi === true,
      cungCap: cacMa(c?.cung_cap ?? t?.cung_cap ?? g?.cung_cap),
      can,
      duocCan: [],
      canThieu: [],
      catalog: c,
      banGhi: m,
      tinhNang: t,
      git: cacBan,
      taiNguyen: c?.tai_nguyen ?? g?.tai_nguyen,
      dungLuongGit: Number.isFinite(g?.dung_luong) ? g.dung_luong : null,
      goiCan: cacMa(c?.yeu_cau_goi ?? g?.yeu_cau_goi),
      tienTo: chu(info.tien_to) || chu(t?.tien_to),
    };
    x.trangThai = trangThaiCua(x);
    ds.push(x);
  }

  const bang = new Map(ds.map((x) => [x.id, x]));
  for (const x of ds) {
    for (const id of x.can) {
      const nen = bang.get(id);
      if (nen && id !== x.id) nen.duocCan.push(x.id);
      if (!nen?.daCai) x.canThieu.push(id);
    }
  }

  ds.sort((a, b) =>
    (a.thuTu ?? Infinity) - (b.thuTu ?? Infinity)
    || a.tenLoai.localeCompare(b.tenLoai, 'vi')
    || (a.nhomCon?.thuTu ?? Infinity) - (b.nhomCon?.thuTu ?? Infinity)
    || a.ten.localeCompare(b.ten, 'vi')
    || a.id.localeCompare(b.id, 'vi'));

  return { ds, bang };
}

function taoNhom(ds, coThongBao) {
  const cacLoai = new Map();
  for (const x of ds) {
    const ma = `loai:${x.loai}`;
    if (!cacLoai.has(ma)) {
      cacLoai.set(ma, { ma, ten: x.tenLoai, so: 0, thuTu: x.thuTu });
    }
    cacLoai.get(ma).so++;
  }

  const loai = [...cacLoai.values()].sort((a, b) =>
    (a.thuTu ?? Infinity) - (b.thuTu ?? Infinity)
    || a.ten.localeCompare(b.ten, 'vi'));

  const trangThai = [
    { ma: 'da-cai', ten: 'Đã cài', so: ds.filter((m) => m.daCai).length },
  ];
  if (coThongBao) {
    trangThai.push(
      {
        ma: 'ban-moi',
        ten: 'Có bản mới',
        so: ds.filter((m) => m.coBanMoi).length,
      },
      {
        ma: 'chua-cai',
        ten: 'Chưa cài',
        so: ds.filter((m) => m.chuaCai).length,
      },
    );
  }
  trangThai.push({
    ma: 'cau-hinh',
    ten: 'Cần cấu hình',
    so: ds.filter((m) => m.canCauHinh).length,
  });

  return [
    {
      ma: 'tat-ca',
      muc: [{ ma: 'tat-ca', ten: 'Tất cả', so: ds.length }],
    },
    { ma: 'loai', ten: 'Theo loại', muc: loai },
    { ma: 'trang-thai', ten: 'Theo tình trạng', muc: trangThai },
  ];
}

function dungNgan(m, ma) {
  if (ma === 'da-cai') return m.daCai;
  if (ma === 'chua-cai') return m.chuaCai;
  if (ma === 'ban-moi') return m.coBanMoi;
  if (ma === 'cau-hinh') return m.canCauHinh;
  if (ma.startsWith('loai:')) return m.loai === ma.slice(5);
  return true;
}

function maTuDuong() {
  const moi = location.hash.match(/^#\/he-thong\/module\/([^/?#]+)\/?$/);
  const cu = location.hash.match(/^#module-([^/?#]+)$/);
  const phan = moi?.[1] || cu?.[1];
  if (!phan) return '';
  try {
    return maHopLe(decodeURIComponent(phan));
  } catch {
    return '';
  }
}

function suaDuong(hash) {
  try {
    history.replaceState(history.state, '', `${location.pathname}${location.search}${hash}`);
  } catch {
    // Không đổi đường nếu trình duyệt không cho ghi lịch sử.
  }
}

function loiQuet(dl) {
  const ds = [];
  const canhBao = chu(dl.modules?.canh_bao);
  if (canhBao) ds.push(canhBao);

  for (const l of mang(dl.catalog?.loi)) {
    if (typeof l === 'string' && chu(l)) {
      ds.push(chu(l));
      continue;
    }
    const muc = chu(l?.thu_muc);
    const lyDo = chu(l?.ly_do);
    if (muc || lyDo) ds.push([muc, lyDo].filter(Boolean).join(': '));
    else ds.push('Có module không đọc được thông tin.');
  }

  const hong = mang(dl.modules?.modules)
    .filter((m) => m?.id === null && typeof m?.hong === 'string').length;
  if (hong) ds.push(`Có ${hong} bản ghi module bị hỏng.`);
  return [...new Set(ds)];
}

export function ve(choDat, nguCanh) {
  const ctx = phamVi(nguCanh);
  ctx.dl = Object.create(null);
  ctx.ds = [];
  ctx.bang = new Map();
  ctx.thieu = new Set();
  ctx.loi = new Map();
  ctx.anhDo = null;
  ctx.luotDo = 0;
  ctx.dangGhi = new Set();
  ctx.lay = (id) => ctx.bang.get(id) || null;

  let ngan = 'tat-ca';
  let maCon = '';
  let daDocLanDau = false;
  let lanMo = 0;
  let hopGoc = null;
  let dangMoDuong = '';
  let daThuMoDuong = false;

  const luotDoc = new Map();
  const dangDoc = new Set();
  const cacLoi = new Map();
  const cacNguon = Object.keys(PHAN);

  const loiDau = h('div', { class: 'ht-cot ht-vung' });
  const canhBao = h('div', { class: 'ht-cot ht-vung' });
  const tin = h('div', { class: 'ht-vung', 'aria-live': 'polite' });
  const choDau = cho('Đang đọc danh sách module…');
  const choGhi = h('div', { class: 'ht-vung' });
  const loiMo = h('div', { class: 'ht-vung' });
  const trangRong = h('div', { class: 'ht-vung', hidden: true });

  const tim = oNhap({
    type: 'search',
    placeholder: 'Tìm module',
    'aria-label': 'Tìm module',
    'data-o-tim': 'ht-module',
    name: 'ht-tim-module',
  });

  const locCon = h('select', {
    class: 'ht-loc-con',
    'aria-label': 'Nhóm con',
    'data-loc': 'ht-nhom-con',
    name: 'ht-nhom-con',
    hidden: true,
    onchange: () => {
      maCon = locCon.value;
      apDungLoc();
    },
  });

  const nutThem = nut('Thêm module', () => moThem(ctx), 'nut-chinh', {
    'data-bam': 'them-module',
  });

  const nutQuanLy = nut(bieuTuong('ba-cham'), () => moQuanLy(ctx),
    'nut-icon', {
      'aria-label': 'Quản lý module và nguồn Git',
      title: 'Quản lý module và nguồn Git',
      'data-bam': 'quan-ly-module',
    });

  const congCu = h('div', { class: 'ht-cong-cu' },
    tim, nutThem, nutQuanLy);
  const loc = h('div', { class: 'ht-loc', hidden: true }, locCon);

  const dsHien = danhSach({
    oTim: tim,
    luonTim: true,
    khoa: (m) => m.id,
    chuTim: (m) => [
      m.ten, m.id, m.moTa, m.tenLoai, m.nhomCon?.ten,
      m.tienTo, ...m.cungCap,
    ].filter(Boolean).join(' '),
    dau: (m) => JSON.stringify([
      m.ten, m.moTa, m.phienBan, m.trangThai.chu, m.trangThai.mau,
      m.bat, m.tuXa, m.nhomCon?.ten, m.canThieu,
      m.cungCap, m.laGpu,
    ]),
    veDong,
    khiTrong: ({ coTim, tong }) => {
      if (!tong && dangDoc.size) return null;
      if (!tong) {
        if (ctx.loi.size) return null;
        return trong('Chưa có module. Chọn «Thêm module» để bắt đầu.');
      }
      return trong(coTim
        ? 'Không có module khớp từ khoá.'
        : 'Không có module trong nhóm này.');
    },
  });

  const phai = h('div', { class: 'ht-cot' },
    congCu, loc, choGhi, tin, canhBao, loiMo, dsHien.phanTu);

  const hai = khungHai({
    nhan: 'Lọc module',
    nhom: [],
    chon: ngan,
    than: phai,
    doi: (ma) => {
      ngan = ma;
      maCon = '';
      veLocCon();
      apDungLoc();
    },
  });
  hai.hidden = true;

  const goc = h('div', { class: 'ht-module ht-cot' },
    choDau, loiDau, trangRong, hai);

  choDat.replaceChildren(goc);

  ctx.hai = hai;
  ctx.vungCho = choGhi;
  ctx.danhSachDangXem = () => dsHien.dangXem();
  ctx.nganDangXem = () => ngan;
  ctx.tenNgan = () => {
    if (maCon && locCon.selectedOptions[0]) {
      return locCon.selectedOptions[0].textContent;
    }
    const muc = hai.querySelector('.khung-hai-muc[aria-current="page"] .khung-hai-ten');
    return muc?.textContent || 'Tất cả';
  };

  ctx.bao = (noiDung, node) => {
    if (!ctx.con()) return;
    const dong = h('div', { class: 'ht-tin', role: 'status' },
      h('span', {}, noiDung),
      node || null,
      nut(bieuTuong('dong'), () => tin.replaceChildren(), 'nut-icon', {
        'aria-label': 'Đóng thông báo',
      }));
    tin.replaceChildren(dong);
  };

  ctx.chonNgan = (ma) => {
    if (!ctx.con() || !hai.datChon(ma)) return false;
    ngan = ma;
    maCon = '';
    veLocCon();
    apDungLoc();
    return true;
  };

  function apDungLoc() {
    dsHien.loc((m) => dungNgan(m, ngan)
      && (!maCon || m.nhomCon?.id === maCon));
  }

  function veLocCon() {
    const bang = new Map();
    if (ngan.startsWith('loai:')) {
      for (const m of ctx.ds) {
        if (!dungNgan(m, ngan) || !m.nhomCon) continue;
        const n = m.nhomCon;
        if (!bang.has(n.id)) bang.set(n.id, { ...n, so: 0 });
        bang.get(n.id).so++;
      }
    }
    const ds = [...bang.values()].sort((a, b) =>
      (a.thuTu ?? Infinity) - (b.thuTu ?? Infinity)
      || a.ten.localeCompare(b.ten, 'vi'));
    if (!bang.has(maCon)) maCon = '';

    const cacMuc = [
      { ma: '', ten: 'Mọi nhóm con' },
      ...ds.map((n) => ({ ma: n.id, ten: `${n.ten} (${n.so})` })),
    ];
    const kyHieu = JSON.stringify(cacMuc);
    if (locCon.dataset.htMuc !== kyHieu) {
      locCon.replaceChildren(...cacMuc.map((n) =>
        h('option', { value: n.ma }, n.ten)));
      locCon.dataset.htMuc = kyHieu;
    }
    locCon.value = maCon;
    locCon.hidden = !ds.length;
    loc.hidden = !ds.length;
  }

  function veDong(m) {
    const phu = [];
    const moTa = moTaNgan(m.moTa);
    if (moTa) phu.push(h('span', { class: 'ht-mo-ta' }, moTa));
    else if (m.cungCap.length) {
      phu.push(h('span', { class: 'ht-mo-ta' },
        `Cung cấp: ${m.cungCap.join(', ')}`));
    } else if (m.laGpu) {
      phu.push(h('span', { class: 'ht-mo-ta' }, 'Máy GPU từ xa.'));
    } else if (m.tuXa) {
      phu.push(h('span', { class: 'ht-mo-ta' }, 'Dịch vụ từ xa.'));
    }

    const phien = m.phienBan ? `Bản ${m.phienBan}` : '';
    const meta = [phien, m.nhomCon?.ten].filter(Boolean);
    if (meta.length) {
      phu.push(h('span', { class: 'ht-meta' }, meta.join(' · ')));
    }
    if (m.trangThai.chu) {
      phu.push(h('span', {
        class: `ht-tinh-trang${m.trangThai.mau
          ? ` trang-thai-${m.trangThai.mau}` : ''}`,
      }, m.trangThai.chu));
    }

    const mo = hangMuc({
      ten: m.ten,
      phu: phu.length ? phu : null,
      bam: () => ctx.moModule(m.id, ctx),
    });
    mo.dataset.o = m.id;
    mo.dataset.bam = 'mo-module';
    mo.setAttribute('aria-haspopup', 'dialog');

    const dong = h('div', {
      class: 'ht-dong-module',
      dataset: { module: m.id },
    }, mo);

    if (m.tuXa && typeof m.bat === 'boolean') {
      const tich = oTich({
        nhan: 'Bật',
        gt: m.bat,
        doi: (bat) => doiBatTat(m.id, bat),
      });
      tich.classList.add('ht-bat-module');
      tich.querySelector('input').setAttribute('aria-label', `Bật ${m.ten}`);
      dong.append(tich);
    }

    return dong;
  }

  async function doiBatTat(id, bat) {
    const m = ctx.lay(id);
    if (!ctx.con() || !m?.tuXa || typeof m.bat !== 'boolean') throw loiHuy();
    if (ctx.dangGhi.has(id)) throw new Error('Module này đang được cập nhật.');

    ctx.dangGhi.add(id);
    try {
      if (!bat) {
        const dongY = await xacNhan(ctx, {
          ten: 'Tắt module?',
          chu: `Tạm dừng «${m.ten}». Các ứng dụng đang dùng module này có thể không gọi được.`,
          nut: 'Tắt',
          nguyHiem: true,
        });
        if (!dongY) throw loiHuy();
      }
      if (!ctx.con()) throw loiHuy();

      const j = await goi(duongModule(id, 'bat-tat'), 'POST', { bat });
      if (!ctx.con()) throw loiHuy();
      if (j?.ok !== true || j.id !== id || j.bat !== bat) {
        throw new Error('Máy chủ chưa xác nhận thay đổi.');
      }

      const capNhat = (ds) => {
        for (const ban of mang(ds)) {
          if (ban?.id === id) ban.bat = j.bat;
        }
      };
      capNhat(ctx.dl.modules?.modules);
      capNhat(ctx.dl.tinhNang?.modules);
      m.bat = j.bat;
      m.trangThai = trangThaiCua(m);
      dsHien.capNhat();

      toast(`${bat ? 'Đã bật' : 'Đã tắt'} ${m.ten}.`);
      await taiLai('modules', 'tinhNang');
    } catch (e) {
      if (mo404(e) && ctx.con()) {
        const x = ctx.lay(id);
        if (x) {
          x.bat = null;
          dsHien.capNhat();
        }
        throw loiHuy();
      }
      throw e;
    } finally {
      ctx.dangGhi.delete(id);
    }
  }

  ctx.doiBatTat = doiBatTat;

  function veLoi() {
    for (const [ma, node] of cacLoi) {
      if (ctx.loi.has(ma)) continue;
      node.remove();
      cacLoi.delete(ma);
    }
    for (const [ma, e] of ctx.loi) {
      const cu = cacLoi.get(ma);
      if (cu?.loiGoc === e) continue;

      const noiDung = new Error(`${PHAN[ma].ten}: ${thongDiep(e)}`);
      const node = baoLoi(noiDung, () => taiLai(ma));
      node.loiGoc = e;
      if (cu) cu.replaceWith(node);
      else loiDau.append(node);
      cacLoi.set(ma, node);
    }
    loiDau.hidden = !ctx.loi.size;
  }

  function veCanhBao() {
    const ds = loiQuet(ctx.dl);
    const noiDung = ds.join('\n');
    if (canhBao.textContent === noiDung) return;
    canhBao.replaceChildren();
    if (noiDung) {
      canhBao.append(ghiChu(noiDung, 'ht-canh-bao'));
    }
  }

  function capNhat() {
    if (!ctx.con()) return;
    const ketQua = ghepDuLieu(ctx.dl);
    ctx.ds = ketQua.ds;
    ctx.bang = ketQua.bang;

    const coDuLieu = ['modules', 'catalog', 'tinhNang', 'thongBao']
      .some((ma) => !!ctx.dl[ma]);
    const coGit = !!ctx.dl.gitChinh || !!ctx.dl.gitPhu;

    choDau.hidden = !dangDoc.size || coDuLieu || coGit;
    hai.hidden = !coDuLieu && !coGit;
    goc.setAttribute('aria-busy', String(dangDoc.size > 0));
    veLoi();

    const tatCaAn = !dangDoc.size && !coDuLieu && !coGit && !ctx.loi.size;
    trangRong.hidden = !tatCaAn;
    if (tatCaAn && !trangRong.childNodes.length) {
      trangRong.append(trong('Chưa có gì ở đây'));
    }

    if (hai.hidden) return;
    const nhom = taoNhom(ctx.ds, !!ctx.dl.thongBao);
    const cacMaNgan = new Set(nhom.flatMap((n) => n.muc.map((m) => m.ma)));
    if (!cacMaNgan.has(ngan)) {
      ngan = 'tat-ca';
      maCon = '';
    }

    hai.datNhom(nhom);
    hai.datChon(ngan);
    veLocCon();
    veCanhBao();
    dsHien.dat(ctx.ds, (m) => dungNgan(m, ngan)
      && (!maCon || m.nhomCon?.id === maCon));

    nutThem.hidden = !coGit && !ctx.dl.modules && !ctx.dl.thongBao;
    nutQuanLy.hidden = !coGit && !coDuLieu;
  }

  async function docMot(ma) {
    const phan = PHAN[ma];
    if (!phan || !ctx.con()) return;

    const lan = (luotDoc.get(ma) || 0) + 1;
    luotDoc.set(ma, lan);
    dangDoc.add(ma);
    try {
      const j = await goi(phan.duong);
      if (!ctx.con() || luotDoc.get(ma) !== lan) return;
      if (!doiTuong(j) || (phan.mang && !Array.isArray(j[phan.mang]))) {
        throw new Error('Máy chủ trả dữ liệu không đọc được.');
      }
      ctx.dl[ma] = j;
      ctx.thieu.delete(ma);
      ctx.loi.delete(ma);
    } catch (e) {
      if (!ctx.con() || luotDoc.get(ma) !== lan || daHuy(e)) return;
      if (mo404(e)) {
        delete ctx.dl[ma];
        ctx.thieu.add(ma);
        ctx.loi.delete(ma);
      } else {
        ctx.thieu.delete(ma);
        ctx.loi.set(ma, e);
      }
    } finally {
      if (ctx.con() && luotDoc.get(ma) === lan) dangDoc.delete(ma);
    }
  }

  async function taiLai(...ten) {
    if (!ctx.con()) return;
    const ds = ten.length ? [...new Set(ten)].filter((ma) => PHAN[ma]) : cacNguon;
    if (!ds.length) return;
    const cacLan = ds.map((ma) => docMot(ma));
    goc.setAttribute('aria-busy', 'true');

    if (!daDocLanDau) {
      await Promise.all(cacLan.map(async (lan) => {
        await lan;
        if (ctx.con()) capNhat();
      }));
    } else {
      await Promise.all(cacLan);
    }
    if (!ctx.con()) return;
    daDocLanDau = true;
    capNhat();
    await moTheoDuong();
  }

  ctx.taiLai = taiLai;

  // Nạp hộp thoại khi người dùng cần, không nạp trước các biểu mẫu quản trị.
  async function moHop(cha, ham, ma = '') {
    if (!cha.hien()) return null;
    const lan = ++lanMo;
    loiMo.replaceChildren();

    try {
      const thuVien = await import('./module-popup.js');
      if (!ctx.con() || !cha.hien() || lan !== lanMo) return null;

      const p = ham(thuVien);
      if (!p) return null;

      if (cha === ctx) {
        hopGoc = p;
        dangMoDuong = ma;
        p.don(() => {
          if (hopGoc !== p) return;
          hopGoc = null;
          dangMoDuong = '';
          if (ctx.con() && ma && maTuDuong() === ma) {
            suaDuong('#/he-thong/module');
          }
        });
      }
      return p;
    } catch (e) {
      if (!ctx.con() || lan !== lanMo || daHuy(e)) return null;
      if (cha === ctx) {
        loiMo.replaceChildren(baoLoi(
          new Error('Không mở được phần quản lý module.'),
          () => moHop(cha, ham, ma),
        ));
      } else if (cha.hien()) {
        toast('Không mở được chi tiết. Vui lòng thử lại.');
      }
      return null;
    }
  }

  ctx.moModule = async (id, cha = ctx) => {
    if (!cha.hien()) return null;
    const x = ctx.lay(id);
    if (!x) {
      toast('Không tìm thấy module này trong danh sách hiện tại.');
      return null;
    }
    const p = await moHop(cha,
      (thuVien) => thuVien.moModule(ctx, ctx.lay(id) || x, cha), id);
    if (p && cha === ctx && ctx.con()) {
      suaDuong(`#/he-thong/module/${maDuong(id)}`);
    }
    return p;
  };

  function moThem(cha) {
    return moHop(cha, (thuVien) => thuVien.moThem(ctx, cha));
  }

  function moQuanLy(cha) {
    return moHop(cha, (thuVien) => thuVien.moQuanLy(ctx, cha));
  }

  ctx.moThem = moThem;
  ctx.moQuanLy = moQuanLy;

  async function moTheoDuong() {
    if (!ctx.con() || !daDocLanDau || dangDoc.size) return;
    const id = maTuDuong();
    if (!id) {
      daThuMoDuong = false;
      return;
    }
    if (hopGoc && dangMoDuong === id) return;
    if (daThuMoDuong && !ctx.lay(id)) return;

    if (!ctx.lay(id)) {
      if (!ctx.loi.size && ctx.ds.length) {
        daThuMoDuong = true;
        loiMo.replaceChildren(ghiChu(
          'Không tìm thấy module được yêu cầu.', 'ht-canh-bao'));
      }
      return;
    }

    daThuMoDuong = true;
    if (hopGoc) hopGoc.dong();
    const dong = dsHien.dong(id);
    dong?.querySelector('button')?.focus({ preventScroll: true });
    await ctx.moModule(id, ctx);
  }

  function doiDuong() {
    if (!ctx.con()) return;
    const id = maTuDuong();
    if (!id && hopGoc && dangMoDuong) {
      hopGoc.dong();
      return;
    }
    daThuMoDuong = false;
    void moTheoDuong().catch((e) => {
      if (ctx.con() && !daHuy(e)) toast(thongDiep(e));
    });
  }

  window.addEventListener('hashchange', doiDuong);
  ctx.don(() => {
    lanMo++;
    window.removeEventListener('hashchange', doiDuong);
    for (const [ma, lan] of luotDoc) luotDoc.set(ma, lan + 1);
    dangDoc.clear();
    dsHien.huy();
    hai.huy();
    ctx.dangGhi.clear();
    ctx.anhDo = null;
    ctx.ds = [];
    ctx.bang.clear();
    ctx.dl = Object.create(null);
  });

  void taiLai().catch((e) => {
    if (!ctx.con() || daHuy(e)) return;
    choDau.hidden = true;
    loiDau.hidden = false;
    loiDau.replaceChildren(baoLoi(e, () => taiLai()));
  });

  return () => ctx.huy();
}
