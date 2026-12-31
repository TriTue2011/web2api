// Hộp quản trị module và các bước cài từ Git.
import {
  h, oTich, toast, trong, baoLoi, mo404,
} from '../bo-phan.js';
import {
  K, chu, mang, doiTuong, cacMa, maDuong, duongModule,
  goi, nut, khoi, ghiChu, nhomNut, danhSach,
  dongThongTin, bangThongTin, danhSachQuyen, nhanQuyen,
  coQuyenKhongDocDuoc, cacPhuThuoc, taiNguyenKhaiBao,
  nutMoTrang, choViec, xacNhan, daHuy, loiHuy, thongDiep,
} from './chung.js';

const GOC = Symbol('Ngữ cảnh trang');
const CHA = Symbol('Hộp cha');
const HOP = Symbol('Hộp hiện tại');

export function vanBan(v) {
  if (typeof v === 'string') return v.trim();
  return Number.isFinite(v) ? String(v) : '';
}

export const laBanGhi = doiTuong;

export function maMuc(m) {
  return typeof m === 'string' ? chu(m) : chu(m?.id);
}

function laPhamVi(x) {
  return doiTuong(x)
    && typeof x.con === 'function'
    && typeof x.hop === 'function';
}

function gocCua(ctx) {
  return ctx?.[GOC] || ctx;
}

function chaCua(ctx) {
  const p = ctx?.[HOP];
  if (p?.con()) return p;
  return ctx?.[CHA] || gocCua(ctx);
}

function banGit(m, nguon) {
  const ds = mang(m?.git);
  if (nguon) {
    const dung = ds.find(x => x?.nguon_id === nguon);
    if (dung) return dung;
  }
  return ds.find(x => x?.trang_thai === 'co_ban_moi')
    || ds.find(x => x?.trang_thai === 'moi')
    || ds[0]
    || (doiTuong(m?.git) ? m.git : null);
}

// Danh sách chính dùng tên trường giao diện.
// Hộp chi tiết cần cả trường gốc của máy chủ và đúng bản Git.
function chuanHoaMuc(goc, muc) {
  if (!doiTuong(muc)) return {};
  const id = maMuc(muc);
  if (!id) return { ...muc };

  const x = goc?.lay?.(id);
  const laDongGit = typeof muc.trang_thai === 'string'
    && typeof muc.nguon_id === 'string'
    && !muc.catalog && !muc.banGhi;

  const git = laDongGit ? muc
    : banGit(x || muc, chu(muc.nguon_id));
  const c = x?.catalog || muc.catalog;
  const b = x?.banGhi || muc.banGhi;
  const t = x?.tinhNang || muc.tinhNang;

  const kq = {
    ...(doiTuong(git) ? git : {}),
    ...(doiTuong(c) ? c : {}),
    ...(doiTuong(t) ? t : {}),
    ...(doiTuong(b) ? b : {}),
    ...(x || {}),
    ...muc,
    id,
  };

  if (git) kq.git = git;
  else delete kq.git;

  if (x) {
    kq.ten = chu(x.ten) || chu(muc.ten) || id;
    kq.mo_ta = chu(x.moTa) || chu(git?.mo_ta) || chu(kq.mo_ta);
    kq.loai_ten = chu(x.tenLoai) || chu(kq.loai_ten);
    kq.phien_ban = x.phienBan || kq.phien_ban;
    kq.tien_to = x.tienTo || kq.tien_to;
    kq.cung_cap = x.cungCap;
    kq.can_module = x.can;
    kq.tu_xa = x.tuXa;
    kq.da_cau_hinh = typeof b?.da_cau_hinh === 'boolean'
      ? b.da_cau_hinh
      : typeof c?.da_cau_hinh === 'boolean'
        ? c.da_cau_hinh : x.lienKet;
    kq.can_cau_hinh = typeof b?.can_cau_hinh === 'boolean'
      ? b.can_cau_hinh : x.canCauHinh;
    kq.cho_duyet_quyen = x.choDuyet;
    kq.cho_duyet_loi = x.choDuyetLoi;
    kq.bat = x.bat;
    kq.chuaCai = x.chuaCai;
    kq.coBanMoi = x.coBanMoi;

    if (x.daCai && !laDongGit && git?.trang_thai === 'moi') {
      delete kq.trang_thai;
      delete kq.git;
    }
  }

  if (laDongGit) {
    kq.git = muc;
    kq.nguon_id = muc.nguon_id;
    kq.trang_thai = muc.trang_thai;
    kq.phien_ban_moi = muc.phien_ban_moi;
    kq.quyen = muc.quyen;
    kq.commit = muc.commit;
    kq.chuaCai = muc.trang_thai === 'moi';
  }

  return kq;
}

// Các hộp con nhận ngữ cảnh riêng. Không thay ngữ cảnh của tab.
export function tachDoiSo(...doiSo) {
  const [dau, ...con] = doiSo;
  const goc = gocCua(dau);
  let cha = chaCua(dau);
  let muc = {};
  let sau;

  for (const x of con) {
    if (typeof x === 'function') {
      sau = x;
    } else if (laPhamVi(x)) {
      cha = x;
    } else if (typeof x === 'string') {
      muc = { id: x };
    } else if (doiTuong(x)) {
      muc = x;
    }
  }

  const ctx = Object.create(goc || null);
  ctx[GOC] = goc;
  ctx[CHA] = cha;
  ctx[HOP] = null;

  return {
    ctx,
    m: chuanHoaMuc(goc, muc),
    sau,
  };
}

export function daRoi(ctx) {
  const goc = gocCua(ctx);
  const cha = chaCua(ctx);
  return !goc || !goc.con?.() || !cha?.con?.()
    || !!goc.nguCanh?.tinHieuHuy?.huy;
}

export function duLieuLoi(e) {
  if (doiTuong(e?.j)) return e.j;
  return null;
}

export function loiMayChu(j, macDinh = 'Máy chủ chưa xác nhận thay đổi.') {
  const e = new Error(chu(j?.thong_diep) || macDinh);
  e.code = chu(j?.ma) || chu(j?.ma_loi) || chu(j?.error?.code);
  e.j = j;
  return e;
}

// Một số lỗi là lời mời xác nhận, không phải kết quả cài thành công.
export async function goiModule(duong, method = 'GET', json, chapNhan = []) {
  try {
    return await goi(duong, method, json, chapNhan);
  } catch (e) {
    const j = duLieuLoi(e);
    if (chapNhan.includes(Number(e?.ma)) && j) return j;
    throw e;
  }
}

export async function baoThayDoi(ctx, sau, id, ketQua) {
  const goc = gocCua(ctx);
  if (!goc?.con?.()) return;
  try {
    if (typeof sau === 'function') {
      await sau(id, ketQua);
    } else if (typeof goc.taiLai === 'function') {
      if (ketQua?.nguonGit) {
        await goc.taiLai('gitChinh', 'gitPhu', 'thongBao');
      } else {
        await goc.taiLai('modules', 'catalog', 'tinhNang', 'thongBao');
      }
    }
  } catch (e) {
    if (goc.con() && !daHuy(e)) {
      toast('Đã ghi thay đổi nhưng chưa đọc lại được danh sách.');
    }
  }
}

export function oChonModule(nhan, gt, doi) {
  let o;
  const goc = oTich({
    nhan,
    gt: gt === true,
    doi: (v) => doi?.(v, o),
  });
  o = goc.querySelector('input[type="checkbox"]');
  if (!o) throw new Error('Không tạo được ô tích.');
  return { goc, o };
}

export function dongModule(nhan, giaTri) {
  if (giaTri instanceof Node) return dongThongTin(nhan, giaTri);
  if (typeof giaTri === 'boolean') {
    return dongThongTin(nhan, giaTri ? 'Có' : 'Không');
  }
  const v = vanBan(giaTri);
  return v ? dongThongTin(nhan, v) : null;
}

export function bangModule(...cacDong) {
  return bangThongTin(...cacDong);
}

export function danhSachMa(ds) {
  const cacMuc = mang(ds).map(x => {
    if (typeof x === 'string') return chu(x);
    return chu(x?.ten) || chu(x?.id);
  }).filter(Boolean);

  if (!cacMuc.length) return null;
  if (cacMuc.length <= 8) {
    return h('ul', { class: 'ht-liet-ke' },
      cacMuc.map(x => h('li', {}, x)));
  }

  const bang = danhSach({
    tenTim: 'Tìm trong danh sách',
    khoa: x => x.viTri,
    chuTim: x => x.ten,
    veDong: x => h('div', { class: 'ht-buoc' }, x.ten),
    khiTrong: () => trong('Không có mục khớp từ khoá.'),
  });
  bang.dat(cacMuc.map((ten, viTri) => ({ ten, viTri })));
  return bang.phanTu;
}

export function quyenModule(ds) {
  if (!Array.isArray(ds)) {
    return ghiChu('Không đọc được danh sách quyền.', 'ht-canh-bao');
  }
  if (ds.length <= 8) {
    return danhSachQuyen(ds, 'Không có quyền nào trong danh sách.');
  }

  const bang = danhSach({
    tenTim: 'Tìm quyền',
    khoa: x => x.viTri,
    chuTim: x => x.ten,
    veDong: x => h('div', { class: 'ht-buoc' }, x.ten),
    khiTrong: () => trong('Không có quyền khớp từ khoá.'),
  });
  bang.dat(ds.map((q, viTri) => ({
    viTri,
    ten: nhanQuyen(q) || 'Có quyền chưa đọc được nội dung.',
  })));
  return bang.phanTu;
}

export function danhSachTrongHop(hop, {
  ds = [],
  khoa = x => x.id,
  tim = x => x.ten,
  ve,
  nhanTim = 'Tìm trong danh sách',
  rong = 'Chưa có gì ở đây',
} = {}) {
  let duLieu = mang(ds);
  const bang = danhSach({
    tenTim: nhanTim,
    khoa,
    chuTim: tim,
    veDong: ve,
    khiTrong: ({ coTim }) => trong(
      coTim ? 'Không có mục khớp từ khoá.' : rong
    ),
  });
  bang.dat(duLieu);
  hop.don(() => {
    duLieu = [];
    bang.huy();
  });

  return {
    goc: bang.phanTu,
    capNhat(moi) {
      if (!hop.song()) return;
      duLieu = mang(moi);
      bang.dat(duLieu);
    },
    bo(ma) {
      if (!hop.song()) return;
      duLieu = duLieu.filter(x => String(khoa(x)) !== String(ma));
      bang.dat(duLieu);
    },
    dong: bang.dong,
    dangXem: bang.dangXem,
  };
}

function loiAnToan(e, biMat) {
  if (!biMat) return e;
  const ma = Number(e?.ma);
  const tin = ma === 400
    ? 'Thông tin chưa hợp lệ. Hãy kiểm tra lại các ô đã nhập.'
    : ma === 409
      ? 'Thông tin trùng hoặc đã thay đổi. Hãy kiểm tra lại.'
      : ma === 429
        ? 'Đã gửi quá nhiều lần. Hãy chờ một lát.'
        : 'Không thực hiện được. Hãy kiểm tra lại thông tin và thử lại.';
  const loi = new Error(tin);
  if (Number.isFinite(ma)) loi.ma = ma;
  return loi;
}

// Dùng trực tiếp hộp chung. Mỗi lần vào tạo một bậc có vòng đời riêng.
export function hopModule(ctx, ten, phu = '') {
  if (daRoi(ctx)) throw loiHuy();
  const cha = chaCua(ctx);
  if (!cha?.hien?.()) throw loiHuy();

  const than = h('div', { class: 'ht-chi-tiet' });
  const chan = h('div', { class: 'ht-hang-nut' });
  const p = cha.hop({ ten, phu, than, chan });
  if (!p) throw loiHuy();

  const truoc = ctx[HOP];
  ctx[HOP] = p;

  const luotDoc = new WeakMap();
  const luotGui = new WeakMap();
  const vungDoc = new WeakMap();

  p.than = than;
  p.chan = chan;
  p.song = () => p.con();
  p.hoi = tuyChon => xacNhan(p, tuyChon);
  p.nut = (nhan, bam, lop = '', thuocTinh = {}) =>
    nut(nhan, (b, e) => {
      if (!p.hien()) return;
      return bam(b, e);
    }, lop, thuocTinh);

  p.don(() => {
    if (ctx[HOP] === p) ctx[HOP] = truoc || null;
  });

  // Đọc lại đúng vùng. Giữ danh sách cũ trong lúc chờ máy chủ.
  p.doc = async function doc(vung, lay, ve, tuyChon = {}) {
    if (!p.con()) return;
    const lan = (luotDoc.get(vung) || 0) + 1;
    luotDoc.set(vung, lan);
    const con = () => p.con() && luotDoc.get(vung) === lan;
    const tai = () => doc(vung, lay, ve, tuyChon);
    let choDoc = vungDoc.get(vung);
    if (!choDoc) {
      choDoc = h('div', { class: 'ht-vung' });
      vungDoc.set(vung, choDoc);
    }

    vung.hidden = false;
    if (!vung.contains(choDoc)) vung.append(choDoc);
    vung.setAttribute('aria-busy', 'true');

    try {
      const j = await choViec(p, choDoc,
        tuyChon.nhan || 'Đang đọc…', lay);
      if (!con()) return;

      const noiDung = await ve(j);
      if (!con()) return;
      if (noiDung === null) {
        vung.replaceChildren();
        vung.hidden = true;
        tuyChon.an?.();
      } else if (noiDung instanceof Node) {
        if (!vung.contains(noiDung) || vung.firstElementChild !== noiDung) {
          vung.replaceChildren(noiDung);
        }
      } else if (Array.isArray(noiDung)) {
        vung.replaceChildren(...noiDung.filter(Boolean));
      }
      return j;
    } catch (e) {
      if (!con()) return;
      if (daHuy(e)) {
        choDoc.replaceChildren(p.nut('Đọc lại', tai));
      } else if (mo404(e)) {
        vung.replaceChildren();
        vung.hidden = true;
        tuyChon.an?.();
      } else {
        choDoc.replaceChildren(baoLoi(loiAnToan(e, tuyChon.biMat), tai));
      }
    } finally {
      if (con()) {
        vung.removeAttribute('aria-busy');
        if (!choDoc.childNodes.length) choDoc.remove();
        try {
          tuyChon.ketThuc?.();
        } catch {
          // Không làm hỏng các phần đọc độc lập.
        }
      }
    }
  };

  // Mỗi vùng kết quả chỉ nhận phản hồi của lượt mới nhất.
  p.gui = async function gui(b, vung, nhan, guiDi, xuLy, tuyChon = {}) {
    if (!p.hien()) return;
    const lan = (luotGui.get(vung) || 0) + 1;
    luotGui.set(vung, lan);
    const con = () => p.con() && luotGui.get(vung) === lan;

    vung.hidden = false;
    vung.setAttribute('aria-busy', 'true');
    try {
      const j = await choViec(p, vung, nhan, guiDi, {
        ghi: tuyChon.ghi !== false,
      });
      if (!con()) return;
      await xuLy(j);
      return j;
    } catch (e) {
      if (!con()) return;
      if (daHuy(e)) {
        vung.replaceChildren(ghiChu(tuyChon.ghi === false
          ? 'Đã dừng chờ.'
          : 'Đã dừng chờ. Máy chủ vẫn có thể hoàn tất việc đã gửi.'));
        return;
      }
      if (typeof tuyChon.loi === 'function') {
        try {
          if (await tuyChon.loi(e)) return;
        } catch (loi) {
          e = loi;
        }
      }
      if (!con()) return;
      if (mo404(e)) {
        if (typeof tuyChon.an === 'function') tuyChon.an();
        else if (tuyChon.an instanceof Node) tuyChon.an.hidden = true;
        else if (b) b.hidden = true;
        vung.replaceChildren();
        return;
      }
      const loi = loiAnToan(e, tuyChon.biMat);
      vung.replaceChildren(baoLoi(loi, () => {
        if (p.hien() && b?.isConnected && !b.disabled) b.click();
      }));
    } finally {
      if (con()) vung.removeAttribute('aria-busy');
    }
  };

  return p;
}

function duongCaiGit(id) {
  return `api/nguon-git/cai/${maDuong(id)}`;
}

function kiemKeHoach(j, id) {
  if (!Array.isArray(j?.ke_hoach)) {
    throw new Error('Không đọc được thứ tự cài module.');
  }

  const ds = [];
  const daCo = new Set();
  for (const ma of j.ke_hoach) {
    if (typeof ma !== 'string' || !ma || ma !== ma.trim()
        || ma === id || daCo.has(ma)) {
      throw new Error('Kế hoạch cài không hợp lệ.');
    }
    maDuong(ma);
    daCo.add(ma);
    ds.push(ma);
  }
  return ds;
}

function tenBuoc(goc, id) {
  return chu(goc.lay?.(id)?.ten) || id;
}

function gitCuaBuoc(goc, id, nguon) {
  return mang(goc.dl?.thongBao?.danh_sach).find(x =>
    x?.id === id && x?.nguon_id === nguon
    && ['moi', 'co_ban_moi'].includes(x.trang_thai)
  );
}

function thongTinBan(x) {
  if (!doiTuong(x)) return null;
  const cu = vanBan(x.phien_ban_cu);
  const moi = vanBan(x.phien_ban_moi) || vanBan(x.phien_ban);
  const phien = cu && moi ? `${cu} → ${moi}` : moi || cu;
  const ds = [
    dongModule('Nguồn Git', x.nguon_id),
    dongModule('Kho Git', x.repo),
    dongModule('Phiên bản', phien),
    dongModule('Bản mã', x.sha_commit || x.commit?.sha),
    dongModule('Người gửi', x.commit?.tac_gia),
    dongModule('Nội dung', x.commit?.thong_diep),
  ];
  if (Number.isFinite(x.dung_luong)) {
    ds.push(dongModule('Dung lượng', K.dl(x.dung_luong)));
  }
  return bangModule(...ds);
}

function veBuoc(goc, id, viTri, x, chinh) {
  const ten = chu(x?.ten) || tenBuoc(goc, id);
  const ds = [
    h('strong', {}, `${viTri}. ${ten}`),
  ];
  if (ten !== id) ds.push(ghiChu(id));

  if (x) {
    const phien = vanBan(x.phien_ban_moi);
    if (phien) ds.push(ghiChu(`Bản ${phien}`));
    if (chu(x.mo_ta)) ds.push(ghiChu(x.mo_ta));
    if (Array.isArray(x.quyen)) {
      ds.push(khoi('Quyền xin', quyenModule(x.quyen)));
    }
    const goiCan = cacMa(x.yeu_cau_goi);
    if (goiCan.length) {
      ds.push(khoi('Gói cần có', danhSachMa(goiCan)));
    }
    const taiNguyen = taiNguyenKhaiBao({
      taiNguyen: x.tai_nguyen,
      dungLuongGit: Number.isFinite(x.dung_luong) ? x.dung_luong : null,
    });
    if (taiNguyen) ds.push(taiNguyen);
  }

  if (!chinh && !x) {
    ds.push(ghiChu('Module cần cài trước.'));
  }
  return h('div', { class: 'ht-buoc' }, ...ds.filter(Boolean));
}

function nguonHopLe(x) {
  return doiTuong(x)
    && !!chu(x.id)
    && !!chu(x.nguon_id)
    && ['moi', 'co_ban_moi'].includes(x.trang_thai);
}

// Chỉ gửi mã xác nhận sau khi người dùng đã xem đúng lời mời.
export function moCaiModule(...doiSo) {
  const { ctx, m, sau } = tachDoiSo(...doiSo);
  if (daRoi(ctx)) return;
  const goc = gocCua(ctx);
  const id = maMuc(m);
  if (!id) return;
  maDuong(id);

  const ten = chu(m.ten) || id;
  const hop = hopModule(ctx, `Cài ${ten}`);
  const chonNguon = h('div', { class: 'ht-cot' });
  const noiDung = h('div', { class: 'ht-ke-hoach' });
  const thongBao = h('div', { class: 'ht-ket-qua', 'aria-live': 'polite' });
  const xacNhanBuoc = h('div', { class: 'ht-cot' });
  const ketQua = h('div', { class: 'ht-ket-qua', 'aria-live': 'polite' });
  hop.than.append(chonNguon, noiDung, thongBao, xacNhanBuoc, ketQua);

  const cacBan = mang(goc.dl?.thongBao?.danh_sach)
    .filter(x => x?.id === id && nguonHopLe(x));

  const mucGoc = doiSo[1];
  const tuDanhSachNguon = doiTuong(mucGoc)
    && typeof mucGoc.trang_thai === 'string'
    && typeof mucGoc.nguon_id === 'string'
    && !mucGoc.banGhi && !mucGoc.catalog;

  let ban = cacBan.find(x => x.nguon_id === m.nguon_id)
    || (nguonHopLe(m.git) ? m.git : null)
    || cacBan[0] || m;
  let nguon = chu(ban.nguon_id);
  let keHoach = [];
  let theoKeHoach = false;
  let dangGui = false;
  let daXong = false;
  let luot = 0;
  let luaChon = null;
  let loiMoi = null;
  const cacMaXacNhan = new Map();
  const daCai = new Set();

  hop.don(() => {
    luot++;
    cacMaXacNhan.clear();
    loiMoi = null;
    keHoach = [];
    daCai.clear();
    xacNhanBuoc.replaceChildren();
    ketQua.replaceChildren();
  });

  function xoaLoiMoi() {
    loiMoi = null;
    xacNhanBuoc.replaceChildren();
    cacMaXacNhan.clear();
  }

  function baoDaCai(ds) {
    for (const ma of cacMa(ds)) daCai.add(ma);
    if (!daCai.size) return;
    thongBao.replaceChildren(khoi('Đã cài trước đó',
      danhSachMa([...daCai].map(ma => tenBuoc(goc, ma))),
      ghiChu('Các module đã cài không tự bị gỡ khi bước sau gặp lỗi.')
    ));
  }

  function veNutCai() {
    if (!hop.song() || daXong) return;
    const capNhat = ban.trang_thai === 'co_ban_moi'
      || m.cho_duyet_quyen === true;
    const nhan = capNhat ? 'Cập nhật' : 'Cài';
    hop.chan.replaceChildren(
      hop.nut(nhan, b => guiCai(b), 'nut-chinh')
    );
  }

  function veKeHoach() {
    const cacBuoc = [...keHoach, id];
    const cacPhan = [];
    const thongTin = thongTinBan(ban);
    if (thongTin) cacPhan.push(thongTin);

    if (chu(ban.ghi_chu)) cacPhan.push(ghiChu(ban.ghi_chu));
    if (chu(ban.ly_do)) cacPhan.push(ghiChu(ban.ly_do, 'ht-canh-bao'));

    if (theoKeHoach && keHoach.length) {
      cacPhan.push(ghiChu(
        'Máy chủ sẽ cài lần lượt. Module cần dùng được cài trước.'
      ));
    } else if (!theoKeHoach) {
      cacPhan.push(ghiChu(
        'Cài trực tiếp từ nguồn đã chọn. Module cần dùng không được tự cài.'
      ));
    }

    const cacDong = cacBuoc.map((ma, i) => ({
      id: ma,
      thuTu: i + 1,
      x: ma === id ? ban : gitCuaBuoc(goc, ma, 'chinh'),
      ten: tenBuoc(goc, ma),
    }));

    if (cacDong.length > 8) {
      const ds = danhSachTrongHop(hop, {
        ds: cacDong,
        khoa: x => x.id,
        tim: x => `${x.id} ${x.ten}`,
        nhanTim: 'Tìm trong kế hoạch cài',
        ve: x => veBuoc(goc, x.id, x.thuTu, x.x, x.id === id),
      });
      cacPhan.push(khoi('Thứ tự cài', ds.goc));
    } else {
      cacPhan.push(khoi('Thứ tự cài',
        ...cacDong.map(x => veBuoc(
          goc, x.id, x.thuTu, x.x, x.id === id
        ))
      ));
    }

    if (!theoKeHoach) {
      const can = cacPhuThuoc(ban);
      if (can.length) {
        const thieu = can.filter(ma => !goc.lay?.(ma)?.daCai);
        cacPhan.push(khoi('Module cần dùng',
          danhSachMa(can.map(ma => tenBuoc(goc, ma)))
        ));
        if (thieu.length) {
          cacPhan.push(khoi('Chưa thấy trong danh sách đã cài',
            ...thieu.map(ma => {
              const x = goc.lay?.(ma);
              return x
                ? hop.nut(x.ten, () => goc.moModule(ma, hop))
                : ghiChu(ma);
            })
          ));
        }
      }
    }

    cacPhan.push(ghiChu(
      'Hãy kiểm tra nguồn và quyền trước khi tiếp tục. Không có lệnh hoàn tác bản đã cài.'
    ));
    veNutCai();
    return h('div', { class: 'ht-ke-hoach' }, ...cacPhan.filter(Boolean));
  }

  async function napKeHoach() {
    if (!hop.song() || dangGui || daXong) return;
    const lan = ++luot;
    xoaLoiMoi();
    hop.chan.replaceChildren();
    ketQua.replaceChildren();
    noiDung.replaceChildren();
    noiDung.hidden = false;
    keHoach = [];
    theoKeHoach = false;

    if (ban.trang_thai === 'nguon_da_go'
        || ban.trang_thai === 'loi_manifest') {
      noiDung.replaceChildren(ghiChu(
        chu(ban.ly_do) || 'Không đọc được thông tin cài đặt.',
        'ht-canh-bao'
      ));
      return;
    }

    // Kế hoạch của máy chủ chỉ tính từ nguồn chính.
    // Không dùng kế hoạch nguồn chính để cài mã của nguồn phụ.
    const canChonNguon = cacBan.length > 1;
    const trucTiep = (nguon && nguon !== 'chinh')
      || canChonNguon || m.cho_duyet_quyen === true;

    if (trucTiep) {
      noiDung.replaceChildren(veKeHoach());
      return;
    }

    await hop.doc(noiDung,
      () => goiModule(duongModule(id, 'ke-hoach-cai')),
      j => {
        if (!hop.song() || lan !== luot) return;
        keHoach = kiemKeHoach(j, id);
        theoKeHoach = true;
        return veKeHoach();
      },
      {
        nhan: 'Đang đọc kế hoạch cài…',
        an: () => {
          if (!hop.song() || lan !== luot) return;
          hop.chan.replaceChildren();
          if (nguonHopLe(ban) && nguon !== 'chinh') {
            theoKeHoach = false;
            noiDung.hidden = false;
            noiDung.replaceChildren(veKeHoach());
          } else {
            thongBao.replaceChildren(trong('Chưa có gì ở đây'));
          }
        },
      }
    );
  }

  function docLai(nhan) {
    if (!hop.song()) return;
    xoaLoiMoi();
    ketQua.replaceChildren(ghiChu(nhan, 'ht-canh-bao'));
    hop.chan.replaceChildren(
      hop.nut('Đọc lại kế hoạch', napKeHoach, 'nut-chinh')
    );
  }

  function veLoiMoi(j, kieu) {
    if (!hop.song()) return;
    const chiTiet = doiTuong(j?.chi_tiet) ? j.chi_tiet : j;
    const ma = chu(j?.buoc_loi) || chu(chiTiet?.id);
    if (!ma || (ma !== id && !keHoach.includes(ma))
        || chu(chiTiet?.id) !== ma) {
      docLai('Lời mời xác nhận không khớp với kế hoạch.');
      return;
    }

    const duyet = kieu === 'can_duyet_quyen';
    const quyen = duyet ? chiTiet?.diff?.them : chiTiet?.quyen;
    const sha = chu(chiTiet?.sha_commit);
    const maXacNhan = chu(chiTiet?.ma_xac_nhan);

    if (!sha || (!duyet && !maXacNhan)
        || coQuyenKhongDocDuoc(quyen)) {
      docLai('Không đọc đủ thông tin để xác nhận an toàn.');
      return;
    }

    loiMoi = {
      id: ma,
      duyet,
      sha,
      quyen,
      maXacNhan,
    };

    const tenMuc = tenBuoc(goc, ma);
    const cacPhan = [
      h('strong', {}, tenMuc),
      thongTinBan(chiTiet),
      khoi(duyet ? 'Quyền xin thêm' : 'Quyền xin',
        quyenModule(quyen)),
    ].filter(Boolean);

    if (duyet) {
      cacPhan.push(ghiChu(
        'Bản này đang chờ duyệt. Chỉ đồng ý nếu bạn chấp nhận các quyền trên.',
        'ht-canh-bao'
      ));
    }

    xacNhanBuoc.replaceChildren(khoi(
      duyet ? 'Duyệt bản cập nhật' : 'Xác nhận cài mới',
      ...cacPhan
    ));
    ketQua.replaceChildren();

    const dongY = hop.nut(duyet ? 'Duyệt quyền' : 'Xác nhận cài',
      async b => {
        const moi = loiMoi;
        if (!moi || dangGui || daXong) return;
        if (moi.duyet) {
          const chapNhan = await hop.hoi({
            ten: `Duyệt quyền cho ${tenMuc}?`,
            chu: 'Bản cập nhật sẽ được áp dụng với đúng các quyền vừa xem.',
            nut: 'Duyệt và cập nhật',
          });
          if (!chapNhan || !hop.song() || loiMoi !== moi) return;
        }
        await guiCai(b, moi);
      }, 'nut-chinh');

    hop.chan.replaceChildren(dongY);
    xacNhanBuoc.scrollIntoView({ block: 'nearest', inline: 'nearest' });
    dongY.focus({ preventScroll: true });
  }

  async function thanhCong(j) {
    if (!hop.song() || daXong) return;
    daXong = true;
    xoaLoiMoi();

    const chinh = doiTuong(j.chinh) ? j.chinh : j;
    const thieu = cacMa(chinh.can_module_thieu);
    const daCapNhat = ban.trang_thai === 'co_ban_moi'
      || chinh.duyet_quyen === true;
    const nhan = `${daCapNhat ? 'Đã cập nhật' : 'Đã cài'} ${ten}`;
    const muc = {
      ...m,
      loai: chu(ban.loai) || chu(m.loai),
    };

    const cacPhan = [h('strong', {}, nhan)];
    const phien = vanBan(chinh.phien_ban);
    if (phien) cacPhan.push(ghiChu(`Bản ${phien}`));

    if (thieu.length) {
      cacPhan.push(khoi('Còn thiếu module cần dùng',
        danhSachMa(thieu.map(ma => tenBuoc(goc, ma)))
      ));
    }

    hop.than.replaceChildren(...cacPhan);
    const mo = nutMoTrang(muc, hop);
    hop.chan.replaceChildren(...[
      mo,
      hop.nut('Xong', () => hop.dong(), mo ? '' : 'nut-chinh'),
    ].filter(Boolean));

    toast(nhan);
    goc.bao?.(nhan, nutMoTrang(muc));
    let daBao = false;
    const bao = () => {
      if (daBao || !goc.con()) return;
      daBao = true;
      void baoThayDoi(ctx, sau, id, j).catch(() => {});
    };

    // Cập nhật danh sách ngay. Chỉ đóng bậc cha khi đã xem kết quả.
    if (typeof sau === 'function') {
      hop.don(() => {
        if (goc.con()) goc.hen(bao, 0);
      });
      try {
        await goc.taiLai('modules', 'catalog', 'tinhNang', 'thongBao');
      } catch {
        if (hop.song()) {
          hop.than.append(ghiChu(
            'Đã cài nhưng chưa đọc lại được danh sách.',
            'ht-canh-bao'
          ));
        }
      }
    } else {
      bao();
    }
  }

  async function xuLy(j, moi) {
    if (!hop.song() || daXong) return;
    if (!doiTuong(j)) throw new Error('Không đọc được kết quả cài.');

    baoDaCai(j.da_cai);
    if (j.ok === true) {
      const ma = chu(j.id);
      if (moi?.duyet && moi.id !== id) {
        if (ma !== moi.id) throw new Error('Bản duyệt không đúng module.');
        daCai.add(ma);
        baoDaCai([]);
        xoaLoiMoi();
        toast(`Đã duyệt ${tenBuoc(goc, ma)}.`);
        await goc.taiLai('modules', 'catalog', 'tinhNang', 'thongBao');
        if (hop.song()) {
          docLai('Đã duyệt bước phụ thuộc. Hãy xem lại kế hoạch còn lại.');
        }
        return;
      }
      if (ma !== id) throw new Error('Kết quả không đúng module đã chọn.');
      await thanhCong(j);
      return;
    }

    const ma = chu(j.ma);
    if (ma === 'ke_hoach_cu') {
      docLai('Kế hoạch cài đã thay đổi. Hãy đọc lại trước khi tiếp tục.');
      return;
    }

    if (ma === 'can_xac_nhan_cai_moi' || ma === 'can_duyet_quyen') {
      veLoiMoi(j, ma);
      return;
    }

    if (mang(j.da_cai).length) {
      docLai('Một số bước đã hoàn tất. Hãy đọc lại kế hoạch trước khi thử tiếp.');
      return;
    }

    throw loiMayChu(j, 'Không cài được module. Hãy kiểm tra nguồn và phiên bản.');
  }

  async function guiCai(b, moi = null) {
    if (!hop.hien() || dangGui || daXong) return;
    if (moi && moi !== loiMoi) return;
    const lan = luot;
    dangGui = true;
    if (luaChon) luaChon.disabled = true;
    let json;
    let duong;

    try {
      if (moi?.duyet) {
        duong = duongCaiGit(moi.id);
        json = {
          chap_nhan_quyen_them: moi.quyen,
          sha_commit: moi.sha,
          xac_nhan_lan_2: true,
        };
      } else if (theoKeHoach) {
        duong = 'api/modules/cai-theo-ke-hoach';
        if (moi) cacMaXacNhan.set(moi.id, moi.maXacNhan);
        json = {
          id_: id,
          ke_hoach: [...keHoach],
        };
        if (cacMaXacNhan.size) {
          json.ma_xac_nhan_theo_id = Object.fromEntries(cacMaXacNhan);
        }
      } else {
        duong = duongCaiGit(id);
        json = {};
        if (nguon) json.nguon_id = nguon;
        if (moi) {
          json.xac_nhan = true;
          json.ma_xac_nhan = moi.maXacNhan;
        }
      }

      await hop.gui(b, ketQua, moi?.duyet
        ? 'Đang duyệt quyền…' : 'Đang cài module…',
      async () => {
        try {
          return await goiModule(duong, 'POST', json, [409]);
        } finally {
          delete json.ma_xac_nhan;
          delete json.ma_xac_nhan_theo_id;
        }
      },
      async j => {
        if (!hop.song() || luot !== lan) return;
        if (moi) {
          loiMoi = null;
          cacMaXacNhan.delete(moi.id);
        }
        await xuLy(j, moi);
      },
      {
        loi: async e => {
          const j = duLieuLoi(e);
          if (j?.ma === 'ke_hoach_cu'
              || j?.ma === 'can_xac_nhan_cai_moi'
              || j?.ma === 'can_duyet_quyen'
              || mang(j?.da_cai).length) {
            await xuLy(j, moi);
            return true;
          }

          if (Number(e?.ma) === 409 && !j) {
            docLai('Không đọc được lời mời xác nhận. Hãy đọc lại kế hoạch.');
            return true;
          }
          if (moi) {
            docLai('Chưa xác nhận được bước cài. Hãy đọc lại kế hoạch.');
            return true;
          }
          return false;
        },
        an: () => {
          hop.chan.replaceChildren();
          noiDung.hidden = true;
          xacNhanBuoc.replaceChildren();
          thongBao.replaceChildren(trong('Chưa có gì ở đây'));
        },
      });
    } finally {
      dangGui = false;
      if (hop.song() && luaChon) luaChon.disabled = false;
      if (json) {
        delete json.ma_xac_nhan;
        delete json.ma_xac_nhan_theo_id;
      }
    }
  }

  if (cacBan.length > 1 && !tuDanhSachNguon) {
    luaChon = h('select', {
      'aria-label': 'Nguồn cài module',
      class: 'o-nhap',
    }, cacBan.map(x => h('option', { value: x.nguon_id },
      [x.nguon_id, vanBan(x.phien_ban_moi)].filter(Boolean).join(' · ')
    )));
    luaChon.value = nguon;
    luaChon.addEventListener('change', () => {
      if (dangGui || !hop.hien()) return;
      const x = cacBan.find(y => y.nguon_id === luaChon.value);
      if (!x) return;
      nguon = x.nguon_id;
      ban = x;
      thongBao.replaceChildren();
      void napKeHoach().catch(e => {
        if (hop.song() && !daHuy(e)) {
          noiDung.replaceChildren(baoLoi(e, napKeHoach));
        }
      });
    });
    chonNguon.append(h('label', { class: 'ht-truong' },
      h('span', {}, 'Nguồn cài module'), luaChon));
  }

  void napKeHoach().catch(e => {
    if (hop.song() && !daHuy(e)) {
      noiDung.replaceChildren(baoLoi(
        new Error(thongDiep(e)), napKeHoach
      ));
    }
  });

  return hop;
}

export default moCaiModule;
