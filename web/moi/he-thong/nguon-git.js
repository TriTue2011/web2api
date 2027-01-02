import { h, toast, trong, mo404 } from '../bo-phan.js';
import {
  mang, maDuong, ngayGio, so, oNhap, oBiMat, nhanO,
  ghiChu, khoi, nhomNut
} from './chung.js';
import {
  vanBan, laBanGhi, tachDoiSo, goiModule, daRoi,
  baoThayDoi, hopModule, oChonModule, dongModule, bangModule,
  danhSachTrongHop, moCaiModule
} from './cai-module.js';

const DUONG = 'api/nguon-git';
const CAC_NGUON = `${DUONG}/nguon`;

function ngay(v) {
  return v == null ? '' : ngayGio(v);
}

function duongNguon(id) {
  return `${CAC_NGUON}/${maDuong(id)}`;
}

function tenNguon(x) {
  return vanBan(x?.repo) || vanBan(x?.id);
}

function nguonKhoa(x) {
  const ma = x?.token_nguon || x?.nguon_token;
  if (ma === 'bien_moi_truong') return 'Dùng khoá của máy chủ';
  if (ma === 'da_luu') return 'Đã lưu khoá riêng';
  return '';
}

function thongTinBanGhi(commit) {
  if (!laBanGhi(commit)) return null;
  const cacDong = [
    dongModule('Bản mã', commit.sha),
    dongModule('Người gửi', commit.tac_gia),
    dongModule('Nội dung', commit.thong_diep),
    dongModule('Thời gian', ngay(commit.thoi_gian)),
    dongModule('Chữ ký', typeof commit.da_xac_minh === 'boolean'
      ? commit.da_xac_minh ? 'Đã xác minh' : 'Chưa xác minh'
      : '')
  ].filter(Boolean);
  return cacDong.length ? bangModule(...cacDong) : null;
}

function veTrangThai(x) {
  if (!laBanGhi(x)) return null;
  const ban = thongTinBanGhi(x.commit);
  const cacDong = [
    dongModule('Kiểm tra lần cuối', ngay(x.kiem_luc)),
    dongModule('Số module', Number.isInteger(x.so_module) ? so(x.so_module) : ''),
    dongModule('Lượt còn lại', Number.isInteger(x.han_muc_con)
      ? so(x.han_muc_con) : ''),
    dongModule('Đặt lại hạn mức', ngay(x.reset_luc)),
    dongModule('Thử lại lúc', ngay(x.thu_lai_luc))
  ].filter(Boolean);
  const cacPhan = [];
  if (cacDong.length) cacPhan.push(bangModule(...cacDong));
  if (ban) cacPhan.push(ban);
  if (vanBan(x.loi)) cacPhan.push(ghiChu(vanBan(x.loi), 'loi'));
  if (vanBan(x.canh_bao)) {
    cacPhan.push(ghiChu(vanBan(x.canh_bao), 'canh-bao'));
  }
  return cacPhan.length ? h('div', { class: 'ht-cot' }, ...cacPhan) : null;
}

function hopLeTen(v) {
  return v !== '.' && v !== '..' && /^[a-zA-Z0-9._-]+$/.test(v);
}

function hopLeDuong(v) {
  return v.length > 0 && new TextEncoder().encode(v).length <= 200 &&
    v.split('/').every(hopLeTen);
}

function kiemTra(o, dieuKien, loi) {
  o.setCustomValidity(dieuKien ? '' : loi);
  if (dieuKien) return true;
  o.reportValidity();
  o.focus();
  return false;
}

function nhapChu(giaTri, thuocTinh = {}) {
  const o = oNhap({ autocomplete: 'off', ...thuocTinh });
  o.value = vanBan(giaTri);
  o.addEventListener('input', () => o.setCustomValidity(''));
  return o;
}

function moSuaNguon(ctx, x, { chinh = false, moi = false, sau } = {}) {
  const hop = hopModule(ctx, chinh ? 'Nguồn Git chính' :
    moi ? 'Thêm nguồn Git' : `Sửa nguồn ${tenNguon(x)}`);
  const id = nhapChu(x?.id, { maxlength: 32, required: true });
  const repo = nhapChu(x?.repo, { required: true });
  const nhanh = nhapChu(x?.nhanh ?? 'main', { required: true });
  const thuMuc = nhapChu(x?.thu_muc ?? 'modules', { required: true });
  const chuKy = nhapChu(x?.chu_ky_giay ?? 300, {
    type: 'number', min: 1, max: 86400, step: 1,
    inputmode: 'numeric', required: true
  });
  const token = oBiMat({ autocomplete: 'new-password' });
  const tuDong = oChonModule('Tự cài module mới', x?.tu_dong === true);
  const chuKySo = oChonModule(
    'Chỉ tự động khi chữ ký đã được xác minh',
    x?.yeu_cau_chu_ky === true
  );
  const coKhoaLuu = !moi && x?.token_nguon === 'da_luu';
  const xoa = coKhoaLuu ? oChonModule('Xoá khoá đã lưu', false, bat => {
    token.disabled = bat;
    if (bat) token.value = '';
  }) : null;
  const ketQua = h('div', { class: 'ht-ket-qua', 'aria-live': 'polite' });
  const bieuMau = h('div', { class: 'ht-bieu-mau ht-cot' });

  if (moi && !chinh) {
    bieuMau.append(nhanO('Mã nguồn', id,
      'Tối đa 32 ký tự. Dùng chữ thường, số, dấu gạch ngang hoặc gạch dưới.'));
  } else if (!chinh) {
    bieuMau.append(dongModule('Mã nguồn', x.id));
  }

  bieuMau.append(
    nhanO('Kho Git', repo, 'Ghi tên chủ kho, dấu / rồi tên kho.'),
    h('div', { class: 'ht-luoi-form' },
      nhanO('Nhánh', nhanh),
      nhanO('Thư mục module', thuMuc)
    ),
    nhanO('Chu kỳ kiểm tra (giây)', chuKy, 'Từ 1 đến 86.400 giây.'),
    tuDong.goc,
    chuKySo.goc,
    nhanO(moi ? 'Khoá truy cập' : 'Khoá truy cập mới', token,
      moi ? 'Có thể để trống.' : 'Để trống để giữ khoá hiện tại.')
  );

  if (nguonKhoa(x)) bieuMau.append(ghiChu(nguonKhoa(x)));
  if (xoa) bieuMau.append(xoa.goc);
  if (x?.nguon === 'bien_moi_truong' ||
      x?.token_nguon === 'bien_moi_truong') {
    bieuMau.append(ghiChu(
      'Cấu hình hoặc khoá do máy chủ đặt có thể được ưu tiên.'
    ));
  }
  bieuMau.append(ghiChu(
    'Bản cập nhật cần thêm quyền vẫn phải được duyệt.'
  ));

  hop.than.append(bieuMau, ketQua);
  hop.don(() => { token.value = ''; });

  function layDuLieu() {
    const ma = id.value.trim();
    const kho = repo.value.trim();
    const nhanhMoi = nhanh.value.trim();
    const thuMucMoi = thuMuc.value.trim();
    const giay = Number(chuKy.value);

    if (moi && !chinh && !kiemTra(id,
      /^[a-z0-9][a-z0-9_-]{0,31}$/.test(ma) && ma !== 'chinh',
      'Mã nguồn chưa đúng hoặc đã dành cho nguồn chính.')) return null;

    if (!kiemTra(repo,
      kho.split('/').length === 2 && kho.split('/').every(hopLeTen),
      'Hãy nhập đúng tên chủ kho và tên kho.')) return null;

    if (!kiemTra(nhanh, hopLeDuong(nhanhMoi),
      'Tên nhánh chưa đúng hoặc dài quá 200 byte.')) return null;

    if (!kiemTra(thuMuc, hopLeDuong(thuMucMoi),
      'Tên thư mục chưa đúng hoặc dài quá 200 byte.')) return null;

    if (!kiemTra(chuKy,
      Number.isInteger(giay) && giay >= 1 && giay <= 86400,
      'Hãy nhập số nguyên từ 1 đến 86.400.')) return null;

    const json = {
      repo: kho,
      nhanh: nhanhMoi,
      thu_muc: thuMucMoi,
      chu_ky_giay: giay,
      tu_dong: tuDong.o.checked,
      yeu_cau_chu_ky: chuKySo.o.checked
    };
    if (moi && !chinh) json.id = ma;
    if (xoa?.o.checked) json.token = null;
    else if (token.value.trim()) json.token = token.value.trim();
    return json;
  }

  const luu = hop.nut(moi && !chinh ? 'Thêm nguồn' : 'Lưu', async b => {
    const json = layDuLieu();
    if (!json) return;

    if (json.token === null) {
      const dongY = await hop.hoi({
        ten: 'Xoá khoá đã lưu?',
        chu: `Xoá khoá truy cập đã lưu của ${tenNguon(x)}? Không thể lấy lại khoá này.`,
        nut: 'Xoá khoá',
        nguyHiem: true
      });
      if (!dongY) return;
    }

    const doiKho = !moi && x?.repo && (
      json.repo !== x.repo || json.nhanh !== x.nhanh ||
      json.thu_muc !== x.thu_muc
    );
    if (doiKho) {
      const dongY = await hop.hoi({
        ten: 'Đổi nơi lấy module?',
        chu: `Danh sách đã đọc từ ${tenNguon(x)} sẽ bị bỏ. Máy chủ sẽ đọc lại nguồn mới.`,
        nut: 'Đổi nguồn',
        nguyHiem: true
      });
      if (!dongY) return;
    }

    const duong = chinh ? DUONG : moi ? CAC_NGUON : duongNguon(x.id);
    const method = !chinh && moi ? 'POST' : 'PUT';

    await hop.gui(b, ketQua, 'Đang lưu nguồn…',
      async () => {
        try {
          return await goiModule(duong, method, json);
        } finally {
          delete json.token;
        }
      },
      async j => {
        token.value = '';
        toast(moi && !chinh ? 'Đã thêm nguồn Git.' : 'Đã lưu nguồn Git.');
        hop.dong();
        await sau?.(j);
      },
      { nhanh: true, biMat: true }
    );
  }, 'nut-chinh');

  hop.chan.append(luu);
  return hop;
}

function thongTinNguon(x) {
  return bangModule(
    dongModule('Mã nguồn', x?.id),
    dongModule('Nhánh', x?.nhanh),
    dongModule('Thư mục', x?.thu_muc),
    dongModule('Chu kỳ', Number.isInteger(x?.chu_ky_giay)
      ? `${so(x.chu_ky_giay)} giây` : ''),
    dongModule('Tự cài', typeof x?.tu_dong === 'boolean'
      ? x.tu_dong ? 'Có' : 'Không' : ''),
    dongModule('Yêu cầu chữ ký', typeof x?.yeu_cau_chu_ky === 'boolean'
      ? x.yeu_cau_chu_ky ? 'Có' : 'Không' : ''),
    dongModule('Khoá truy cập', nguonKhoa(x))
  );
}

export function moDanhSachGit(...doiSo) {
  const { ctx, m, sau } = tachDoiSo(...doiSo);
  if (daRoi(ctx)) return;
  const idNguon = vanBan(m?.nguon_id);
  const hop = hopModule(ctx, idNguon ? `Module từ ${idNguon}` : 'Cài từ Git');
  const vung = h('div', { class: 'ht-cot' });
  hop.than.append(vung);
  let danhSach;

  async function nap() {
    await hop.doc(vung, () => goiModule('api/modules/thong-bao'), j => {
      const cacBan = mang(j?.danh_sach).filter(x =>
        laBanGhi(x) && x.id && (!idNguon || x.nguon_id === idNguon)
      );

      if (!cacBan.length) {
        return trong('Không có module mới hoặc bản cập nhật trong nguồn này.');
      }

      const ds = cacBan.map((x, i) => ({
        ...x,
        viTri: i
      }));

      if (danhSach) {
        danhSach.capNhat(ds);
        return danhSach.goc;
      }

      danhSach = danhSachTrongHop(hop, {
        ds,
        khoa: x => `${x.nguon_id}/${x.id}/${x.viTri}`,
        tim: x => [x.ten, x.id, x.mo_ta, x.nguon_id, x.loai_ten]
          .map(vanBan).join(' '),
        nhanTim: 'Tìm module trong nguồn',
        ve: x => {
          const ten = vanBan(x.ten) || x.id;
          const noiDung = h('div', { class: 'ht-cot' },
            h('strong', {}, ten)
          );
          const meta = [
            x.nguon_id, x.phien_ban_moi, x.loai_ten
          ].map(vanBan).filter(Boolean);
          if (meta.length) {
            noiDung.append(h('span', { class: 'ht-meta' }, meta.join(' · ')));
          }
          if (vanBan(x.mo_ta)) {
            noiDung.append(h('span', { class: 'ht-mo-ta' }, x.mo_ta));
          }
          const dong = h('div', { class: 'ht-dong-nguon' }, noiDung);
          if (['moi', 'co_ban_moi'].includes(x.trang_thai)) {
            dong.append(hop.nut(
              x.trang_thai === 'moi' ? 'Xem kế hoạch' : 'Xem bản mới',
              () => moCaiModule(ctx, x, async (id, kq) => {
                if (hop.song()) await nap();
                await baoThayDoi(ctx, sau, id, kq);
              })
            ));
          } else {
            const loi = x.trang_thai === 'nguon_da_go'
              ? 'Nguồn đã gỡ' : 'Không đọc được thông tin module.';
            noiDung.append(ghiChu(vanBan(x.ly_do) || loi,
              x.trang_thai === 'loi_manifest' ? 'loi' : 'canh-bao'));
          }
          return dong;
        }
      });
      return danhSach.goc;
    }, {
      an: () => {
        hop.chan.replaceChildren();
        hop.than.replaceChildren(trong('Chưa có gì ở đây'));
      }
    });
  }

  hop.chan.append(hop.nut('Đọc lại danh sách', nap));
  void nap();
  return hop;
}

export function moNguonGit(...doiSo) {
  const { ctx, sau } = tachDoiSo(...doiSo);
  if (daRoi(ctx)) return;
  const hop = hopModule(ctx, 'Nguồn Git');
  const chinh = h('div', { class: 'ht-cot' });
  const phu = h('div', { class: 'ht-cot' });
  const thongBao = h('div', { class: 'ht-ket-qua', 'aria-live': 'polite' });
  const choTrong = h('div', {});
  const choThem = h('div', { class: 'ht-hang-nut' });
  let xongChinh = false;
  let xongPhu = false;
  let danhSach;
  let nguonPhu = [];
  let coChinh = false;

  hop.than.append(chinh, phu, choThem, thongBao, choTrong);

  function kiemTraTrong() {
    if (!hop.song() || !xongChinh || !xongPhu) return;
    if (chinh.hidden && phu.hidden) {
      choTrong.replaceChildren(trong('Chưa có gì ở đây'));
      hop.chan.replaceChildren();
    } else {
      choTrong.replaceChildren();
    }
  }

  async function sauKhiLuu() {
    if (!hop.song()) return;
    thongBao.replaceChildren(ghiChu(
      'Máy chủ sẽ kiểm tra nguồn. Hãy đọc lại để xem kết quả.'
    ));
    await Promise.all([napChinh(), napPhu()]);
    await baoThayDoi(ctx, sau, '', { nguonGit: true });
  }

  function moDanhSach(id) {
    moDanhSachGit(ctx, { nguon_id: id }, async (ma, kq) => {
      if (hop.song()) await Promise.all([napChinh(), napPhu()]);
      await baoThayDoi(ctx, sau, ma, kq);
    });
  }

  function napChinh() {
    xongChinh = false;
    return hop.doc(chinh, () => goiModule(DUONG), j => {
      const x = j?.cau_hinh;
      coChinh = laBanGhi(x);
      const nutSua = hop.nut(coChinh ? 'Sửa nguồn chính' : 'Đặt nguồn chính',
        () => moSuaNguon(ctx, x || {}, {
          chinh: true, moi: !coChinh, sau: sauKhiLuu
        })
      );
      if (!coChinh) {
        return khoi('Nguồn chính', trong('Chưa đặt nguồn Git chính.', nutSua));
      }
      const trangThai = veTrangThai(j.trang_thai);
      return khoi('Nguồn chính',
        h('strong', {}, tenNguon(x)),
        thongTinNguon(x),
        ...[trangThai].filter(Boolean),
        nhomNut(nutSua, hop.nut('Xem module', () => moDanhSach('chinh')))
      );
    }, {
      ketThuc: () => {
        xongChinh = true;
        kiemTraTrong();
      }
    });
  }

  function veNguonPhu(x) {
    const ten = tenNguon(x);
    const trangThai = veTrangThai(x);
    const ketQua = h('div', { class: 'ht-ket-qua', 'aria-live': 'polite' });
    const thaoTac = h('div', { class: 'ht-menu ht-cot' });
    thaoTac.hidden = true;

    // Dùng kiểu nút biểu tượng để giữ vùng chạm 44 × 44.
    // Không cho hàng nút co nút ba chấm khi thiếu chỗ.
    const moMenu = hop.nut('…', b => {
      const mo = thaoTac.hidden;
      thaoTac.hidden = !mo;
      b.setAttribute('aria-expanded', String(mo));
      b.focus({ preventScroll: true });

      if (mo) {
        thaoTac.scrollIntoView({
          block: 'nearest',
          inline: 'nearest'
        });
      }
    }, 'nut-icon', {
      'aria-label': `Quản lý nguồn ${ten}`,
      'aria-expanded': 'false',
      title: `Quản lý nguồn ${ten}`,
      'data-bam': 'quan-ly-nguon-git'
    });

    const sua = hop.nut('Sửa nguồn', () => moSuaNguon(ctx, x, {
      sau: sauKhiLuu
    }));

    const go = hop.nut('Gỡ nguồn', async b => {
      if (!await hop.hoi({
        ten: `Gỡ nguồn ${ten}?`,
        chu: 'Nguồn phụ và khoá riêng đã lưu sẽ bị xoá. Module đã cài vẫn còn. Khoá do máy chủ đặt không bị xoá.',
        nut: 'Gỡ nguồn',
        nguyHiem: true
      })) return;
      await hop.gui(b, ketQua, 'Đang gỡ nguồn…',
        () => goiModule(duongNguon(x.id), 'DELETE'),
        async j => {
          if (j?.ok !== true) throw new Error('Không gỡ được nguồn.');
          nguonPhu = nguonPhu.filter(y => y.id !== x.id);
          danhSach?.bo(x.id);
          toast(`Đã gỡ nguồn ${ten}`);
          await baoThayDoi(ctx, sau, '', { nguonGit: true });
        },
        { nhanh: true }
      );
    }, 'nut-nguy');

    thaoTac.append(sua, go);

    const chiTiet = h('details', {},
      h('summary', {}, 'Thông tin nguồn'),
      h('div', { class: 'ht-cot' },
        thongTinNguon(x), ...[trangThai].filter(Boolean))
    );

    return h('div', { class: 'ht-dong-nguon ht-cot' },
      h('div', { class: 'ht-hang' },
        h('div', { class: 'ht-cot' },
          h('strong', {}, ten),
          h('span', { class: 'ht-meta' },
            [x.id, Number.isInteger(x.so_module)
              ? `${so(x.so_module)} module` : ''].filter(Boolean).join(' · ')
          )
        ),
        nhomNut(hop.nut('Xem module', () => moDanhSach(x.id)), moMenu)
      ),
      thaoTac, chiTiet, ketQua
    );
  }

  function napPhu() {
    xongPhu = false;
    return hop.doc(phu, () => goiModule(CAC_NGUON), j => {
      const moi = mang(j?.nguon).filter(x =>
        laBanGhi(x) && x.id && x.id !== 'chinh'
      );
      const cu = new Map(nguonPhu.map(x => [x.id, x]));
      nguonPhu = moi.map(x => {
        const truoc = cu.get(x.id);
        if (!truoc) return x;
        const cacTruong = [
          'repo', 'nhanh', 'thu_muc', 'chu_ky_giay', 'tu_dong',
          'yeu_cau_chu_ky', 'token_nguon', 'so_module', 'loi'
        ];
        return cacTruong.every(k => truoc[k] === x[k]) &&
          truoc.commit?.sha === x.commit?.sha &&
          truoc.commit?.da_xac_minh === x.commit?.da_xac_minh ? truoc : x;
      });

      if (!danhSach) {
        danhSach = danhSachTrongHop(hop, {
          ds: nguonPhu,
          khoa: x => x.id,
          tim: x => [x.id, x.repo, x.nhanh, x.thu_muc].join(' '),
          ve: veNguonPhu,
          nhanTim: 'Tìm nguồn Git',
          rong: 'Chưa thêm nguồn phụ.'
        });
      } else {
        danhSach.capNhat(nguonPhu);
      }

      if (!choThem.childElementCount) {
        choThem.append(hop.nut('Thêm nguồn phụ',
          () => moSuaNguon(ctx, {}, { moi: true, sau: sauKhiLuu })
        ));
      }
      choThem.hidden = false;
      if (phu.contains(danhSach.goc)) return;
      return khoi('Nguồn phụ', danhSach.goc);
    }, {
      an: () => { choThem.hidden = true; },
      ketThuc: () => {
        xongPhu = true;
        kiemTraTrong();
      }
    });
  }

  const docLai = hop.nut('Đọc lại trạng thái', async b => {
    b.disabled = true;
    try {
      thongBao.replaceChildren();
      await Promise.all([napChinh(), napPhu()]);
      if (hop.song() && (!chinh.hidden || !phu.hidden)) {
        toast('Đã đọc lại trạng thái nguồn.');
      }
    } finally {
      if (hop.song()) b.disabled = false;
    }
  });

  hop.chan.append(docLai);
  void Promise.all([napChinh(), napPhu()]).catch(e => {
    if (hop.song() && !mo404(e)) {
      thongBao.replaceChildren(ghiChu('Không đọc được trạng thái nguồn.', 'loi'));
    }
  });
  return hop;
}

export const quanLyNguonGit = moNguonGit;
export const moQuanLyNguonGit = moNguonGit;
export const moQuanLyNguon = moNguonGit;
export const moNguon = moNguonGit;
export const moGit = moNguonGit;
export const moCaiTuGit = moDanhSachGit;
export const moKhoGit = moDanhSachGit;
export default moNguonGit;
