// Quyền nhắn tin và danh tính đăng nhập là hai sổ riêng.
import {
  h, hangMuc, oXo, toast, trong, cho, mo404, baoLoi,
} from '../bo-phan.js';
import {
  taoTrang, danhSach, chu, mang, goi, maDuong, nut, truong,
  noiChu, gio, cacModule, canhBao,
} from './chung.js';
import { quanLyNguoi } from './quyen-nguoi.js';

const TRANG_THAI = new Map([
  ['chua_dang_nhap', 'Chưa đăng nhập'],
  ['dang_nhap', 'Đã đăng nhập'],
  ['can_nguoi', 'Cần người đăng nhập tiếp'],
  ['het_han', 'Đã hết hạn đăng nhập'],
]);

function tenDanhTinh(x) {
  return chu(x.nhan) || chu(x.email) || x.id;
}

function nhanDangNhap(x) {
  return TRANG_THAI.get(x.trang_thai_dang_nhap) || 'Chưa rõ trạng thái';
}

function docDanhTinh(x) {
  if (!x || typeof x !== 'object' || !chu(x.id) || !Array.isArray(x.gan)) {
    throw new Error('Không đọc được một danh tính đăng nhập.');
  }

  return {
    ...x,
    id: chu(x.id),
    email: chu(x.email),
    nhan: chu(x.nhan),
    ngay_tao: chu(x.ngay_tao),
    ho_so_trinh_duyet: chu(x.ho_so_trinh_duyet),
    gan: [...new Set(x.gan.map(chu).filter(Boolean))],
  };
}

function docSo(j) {
  return mang(j?.danh_tinh).map(docDanhTinh);
}

function quanLyDanhTinh(t) {
  const dat = t.phan();
  const so = new Map();
  let tienIch = new Map();
  let daDocTienIch = false;
  let phienSo = 0;

  const dau = h('div', { class: 'kn-dau-khoi' },
    h('h2', {}, 'Danh tính đăng nhập'));
  const tacVu = h('div', { class: 'kn-tac-vu' });
  const vungTienIch = h('div', { class: 'kn-phan-phu' });
  const vungCanhBao = h('div', {
    class: 'kn-phan-phu',
    'aria-live': 'polite',
  });

  const them = nut('Thêm danh tính', () => moTao(), 'nut-chinh');
  const chuaGan = nut('Chưa gán theo tiện ích', () => {
    moChonTienIch(null, [...tienIch.values()], (m, p) => {
      moChuaGan(m, p);
    });
  });

  chuaGan.hidden = true;
  tacVu.append(chuaGan, them);
  dau.append(tacVu);

  function tenTienIch(id) {
    return tienIch.get(id)?.ten || id;
  }

  const danhTinh = danhSach({
    ma: 'kn-danh-tinh',
    tim: 'Tìm tên, email hoặc tiện ích',
    khoa: (x) => x.id,
    chuTim: (x) => [
      x.nhan, x.email, x.id, ...x.gan, ...x.gan.map(tenTienIch),
    ].join(' '),
    chuKy: (x) => JSON.stringify([x, x.gan.map(tenTienIch)]),
    theo: (x) => x.gan.length ? 'da-gan' : 'chua-gan',
    nhanLoc: 'Liên kết',
    tatCa: 'Tất cả',
    tenLoc: (v) => v === 'da-gan' ? 'Đã gán' : 'Chưa gán',
    rong: 'Chưa có danh tính. Hãy thêm email để dùng khi đăng nhập.',
    hang: (x) => ({
      ten: tenDanhTinh(x),
      phu: noiChu(
        x.nhan && x.email ? x.email : '',
        x.gan.length ? x.gan.map(tenTienIch).join(', ') : 'Chưa gán tiện ích',
      ),
      phai: nhanDangNhap(x),
      trangThai: x.trang_thai_dang_nhap === 'dang_nhap'
        ? 'tot'
        : x.trang_thai_dang_nhap === 'can_nguoi' ? 'cho' : 'tat',
    }),
    bam: (x) => moChiTiet(x.id),
  });

  const khung = h('section', { class: 'the kn-khoi kn-danh-tinh' },
    dau,
    h('p', { class: 'chu-phu' },
      'Một email có thể dùng cho nhiều tiện ích. Đây là hồ sơ đăng nhập, không phải quyền nhắn tin.'),
    vungTienIch,
    vungCanhBao,
    danhTinh.phanTu);

  function veSo() {
    if (!t.con()) return;
    danhTinh.dat([...so.values()]);
  }

  function capNhat(x) {
    const moi = docDanhTinh(x);
    so.set(moi.id, moi);
    phienSo++;
    veSo();
    return moi;
  }

  function datTienIch(...con) {
    vungTienIch.replaceChildren(...con);
    vungTienIch.hidden = !con.length;
  }

  const napTienIch = t.doc(datTienIch, 'api/modules', (j) => {
    tienIch = cacModule(j?.modules);
    daDocTienIch = true;
    chuaGan.hidden = !tienIch.size;
    datTienIch(...(chu(j?.canh_bao) ? [canhBao(j.canh_bao)] : []));
    veSo();
  }, {
    chuCho: 'Đang đọc danh sách tiện ích…',
    an: () => {
      tienIch.clear();
      daDocTienIch = true;
      chuaGan.hidden = true;
      veSo();
    },
    loi: () => {
      daDocTienIch = false;
      chuaGan.hidden = true;
    },
  });

  const napSo = t.doc(dat, 'api/danh-tinh', (j) => {
    const ds = docSo(j);
    so.clear();
    for (const x of ds) so.set(x.id, x);
    phienSo++;
    veSo();
    dat(khung);
    void napTienIch();
  });

  function moChonTienIch(cha, ds, chon) {
    if (!ds.length || !t.con()) return;

    let p;
    const danhMuc = danhSach({
      ma: 'kn-chon-tien-ich',
      tim: 'Tìm tiện ích',
      khoa: (x) => x.id,
      chuTim: (x) => `${x.ten} ${x.id}`,
      hang: (x) => ({
        ten: x.ten,
        phu: x.ten !== x.id ? x.id : '',
      }),
      bam: (x) => {
        if (p?.dangHien()) return chon(x, p);
      },
    });

    danhMuc.dat(ds);
    p = t.hop({
      ten: 'Chọn tiện ích',
      than: danhMuc.phanTu,
    }, cha);
  }

  function moTao(moduleMacDinh = '', cha = null, sauKhiTao = null) {
    if (!t.con()) return;

    let p;
    let moduleId = moduleMacDinh;

    const email = h('input', {
      type: 'email',
      class: 'o-nhap',
      required: true,
      maxlength: 254,
      autocomplete: 'off',
      inputmode: 'email',
      autocapitalize: 'none',
      spellcheck: 'false',
    });
    const nhan = h('input', {
      type: 'text',
      class: 'o-nhap',
      maxlength: 100,
      autocomplete: 'off',
    });

    // Hiện lỗi ngay dưới ô nhập. Không chỉ dựa vào lời nhắc của trình duyệt.
    function taoLoiNhap(o, id) {
      const loi = h('div', {
        id,
        class: 'chu-loi chu-nho',
        role: 'alert',
        'aria-atomic': 'true',
        hidden: true,
      });

      function xoaLoi() {
        loi.textContent = '';
        loi.hidden = true;
        o.removeAttribute('aria-invalid');
        o.removeAttribute('aria-describedby');
      }

      function hienLoi(noiDung) {
        loi.hidden = false;
        loi.textContent = noiDung;
        o.setAttribute('aria-invalid', 'true');
        o.setAttribute('aria-describedby', id);
        o.focus({ preventScroll: true });

        const vung = o.closest('.kn-truong');
        if (vung?.isConnected) {
          vung.scrollIntoView({
            block: 'nearest',
            inline: 'nearest',
          });
        }
      }

      o.addEventListener('input', xoaLoi);
      return { phanTu: loi, hienLoi, xoaLoi };
    }

    const loiEmail = taoLoiNhap(email, 'kn-loi-email-danh-tinh');
    const loiNhan = taoLoiNhap(nhan, 'kn-loi-nhan-danh-tinh');

    const truongEmail = truong('Email (bắt buộc)', email);
    const truongNhan = truong('Tên gợi nhớ, nếu cần', nhan);
    truongEmail.append(loiEmail.phanTu);
    truongNhan.append(loiNhan.phanTu);

    const vungChon = h('div', { class: 'kn-phan-phu' });
    const giaiThich = h('p', { class: 'chu-phu' });

    const luu = nut('Tạo', async (el) => {
      if (!p?.dangHien() || !t.con()) return;

      const diaChi = email.value.trim();
      const tenGoi = nhan.value.trim();
      email.value = diaChi;

      loiEmail.xoaLoi();
      loiNhan.xoaLoi();

      if (!diaChi) {
        loiEmail.hienLoi('Hãy nhập địa chỉ email để tạo danh tính.');
        return;
      }

      if (diaChi.length > 254) {
        loiEmail.hienLoi('Địa chỉ email không được dài quá 254 ký tự.');
        return;
      }

      if (!email.validity.valid
        || !/^[^\s@]{1,64}@[^\s@]{1,253}\.[^\s@.]{1,63}$/.test(diaChi)) {
        loiEmail.hienLoi('Hãy nhập địa chỉ email hợp lệ, có tên miền đầy đủ.');
        return;
      }

      if (tenGoi.length > 100) {
        loiNhan.hienLoi('Tên gợi nhớ không được dài quá 100 ký tự.');
        return;
      }

      if (/[\u0000-\u001f]/.test(tenGoi)) {
        loiNhan.hienLoi('Tên gợi nhớ chứa ký tự không hợp lệ.');
        return;
      }

      const duLieu = { email: diaChi, nhan: tenGoi };
      const coGan = !!moduleId;
      if (coGan) duLieu.module_id = moduleId;

      await t.ghi(el, `tao-danh-tinh:${diaChi.toLowerCase()}`, async () => {
        let j;

        try {
          j = await goi(
            coGan ? 'api/danh-tinh/tao-va-gan' : 'api/danh-tinh',
            'POST',
            duLieu,
          );
        } catch (e) {
          if (!t.con() || !p.dangHien()) return false;

          if (e?.code === 'email_da_ton_tai' || e?.code === 'email_ton_tai') {
            loiEmail.hienLoi('Email này đã có trong danh sách danh tính.');
            return false;
          }

          if (e?.code === 'invalid_email') {
            loiEmail.hienLoi('Địa chỉ email chưa hợp lệ. Hãy kiểm tra lại.');
            return false;
          }

          throw e;
        }

        if (!t.con()) return;
        const moi = capNhat(j?.danh_tinh);
        if (p.dangHien()) p.dong();
        if (sauKhiTao) sauKhiTao(moi);

        toast(coGan
          ? j.da_co_san
            ? 'Đã gán tiện ích vào danh tính có sẵn.'
            : 'Đã tạo danh tính và gán tiện ích.'
          : 'Đã tạo danh tính.');
      });
    }, 'nut-chinh');

    function doiLuaChon() {
      luu.textContent = moduleId ? 'Tạo và gán' : 'Tạo';
      giaiThich.textContent = moduleId
        ? 'Nếu email đã có, máy chủ dùng lại danh tính đó và giữ tên cũ. Thao tác này không đăng nhập.'
        : 'Thao tác này chỉ tạo bản ghi. Bạn có thể gán tiện ích sau.';
    }

    function veChon() {
      vungChon.replaceChildren();
      if (moduleMacDinh) {
        vungChon.append(hangMuc({
          ten: 'Tiện ích',
          phai: tenTienIch(moduleMacDinh),
        }));
      } else if (daDocTienIch && tienIch.size) {
        if (tienIch.size <= 8) {
          vungChon.append(oXo({
            nhan: 'Tiện ích',
            muc: [
              { gt: '', chu: 'Gán sau' },
              ...[...tienIch.values()].map((m) => ({
                gt: m.id,
                chu: m.ten,
              })),
            ],
            gt: moduleId,
            doi: (v) => {
              moduleId = v;
              doiLuaChon();
            },
          }));
        } else {
          const chon = nut(moduleId ? 'Đổi tiện ích' : 'Chọn tiện ích', () => {
            moChonTienIch(p, [...tienIch.values()], (m, con) => {
              moduleId = m.id;
              con.dong();
              veChon();
            });
          });

          vungChon.append(hangMuc({
            ten: moduleId ? tenTienIch(moduleId) : 'Gán tiện ích sau',
            phai: chon,
          }));

          if (moduleId) {
            vungChon.append(nut('Gán sau', () => {
              moduleId = '';
              veChon();
            }));
          }
        }
      }
      vungChon.hidden = !vungChon.childNodes.length;
      doiLuaChon();
    }

    veChon();

    const than = h('div', { class: 'kn-bieu-mau' },
      truongEmail,
      truongNhan,
      vungChon,
      giaiThich);

    p = t.hop({
      ten: 'Thêm danh tính',
      than,
      chan: luu,
    }, cha);

    p?.khiRa(() => {
      email.value = '';
      nhan.value = '';
      loiEmail.xoaLoi();
      loiNhan.xoaLoi();
    });
  }

  function moChiTiet(id) {
    const banDau = so.get(id);
    if (!banDau || !t.con()) return;

    const khoa = `danh-tinh:${id}`;
    if (t.dangGhi(khoa)) {
      toast('Danh tính này đang được cập nhật.');
      return;
    }

    let p;
    const thongTin = h('div', { class: 'kn-thong-tin' });
    const lienKet = h('div', { class: 'kn-lien-ket' });
    const tacVuKhac = h('div', { class: 'kn-tac-vu' });
    const ghiChu = h('p', { class: 'chu-phu' });

    const ganThem = nut('Gán thêm', () => {
      const x = so.get(id);
      if (!x || !p?.dangHien()) return;

      const ds = [...tienIch.values()].filter((m) => !x.gan.includes(m.id));
      if (!ds.length) {
        toast('Không còn tiện ích nào để gán.');
        return;
      }

      moChonTienIch(p, ds, async (m, con) => {
        const nutChon = con.phanTu.querySelector(':focus');
        const el = nutChon?.matches('button.hang-muc') ? nutChon : null;

        await t.ghi(el, khoa, async () => {
          const j = await goi(
            `api/danh-tinh/${maDuong(id)}/gan`,
            'POST',
            { module_id: m.id },
          );

          if (!t.con()) return;
          capNhat(j?.danh_tinh);
          if (con.dangHien()) con.dong();
          if (p.dangHien()) veChiTiet();
          toast('Đã gán tiện ích.');
        });
      });
    }, 'nut-chinh');

    const xoa = nut('Xoá danh tính', async (el) => {
      const x = so.get(id);
      if (!x || !p?.dangHien() || x.gan.length) return;

      const luuY = x.ho_so_do_nhan
        ? 'Hồ sơ trình duyệt đã nhận sẽ được giữ lại.'
        : x.ho_so_trinh_duyet
          ? 'Máy chủ sẽ thử đóng hồ sơ trình duyệt.'
          : '';

      const dongY = await t.xacNhan({
        ten: 'Xoá danh tính?',
        chu: `Xoá ${tenDanhTinh(x)}? ${luuY} Không thể hoàn tác.`,
        nut: 'Xoá',
      });

      if (!dongY || !p.dangHien() || so.get(id)?.gan.length) return;

      await t.ghi(el, khoa, async () => {
        const j = await goi(`api/danh-tinh/${maDuong(id)}`, 'DELETE');
        if (!t.con()) return;

        so.delete(id);
        phienSo++;
        veSo();
        if (p.dangHien()) p.dong();

        vungCanhBao.replaceChildren();
        if (chu(j?.canh_bao)) {
          vungCanhBao.append(canhBao(j.canh_bao));
        }
        toast('Đã xoá danh tính.');
      });
    }, 'nut-nguy');

    async function go(idTienIch, el) {
      const x = so.get(id);
      if (!x || !p?.dangHien() || !x.gan.includes(idTienIch)) return;

      const dongY = await t.xacNhan({
        ten: 'Gỡ liên kết?',
        chu: `Gỡ ${tenTienIch(idTienIch)} khỏi ${tenDanhTinh(x)}? Danh tính và hồ sơ trình duyệt vẫn được giữ.`,
        nut: 'Gỡ',
      });

      if (!dongY || !p.dangHien()) return;

      await t.ghi(el, khoa, async () => {
        const j = await goi(
          `api/danh-tinh/${maDuong(id)}/go`,
          'POST',
          { module_id: idTienIch },
        );

        if (!t.con()) return;
        capNhat(j?.danh_tinh);
        if (p.dangHien()) veChiTiet();
        toast('Đã gỡ liên kết.');
      });
    }

    const dsGan = danhSach({
      ma: 'kn-tien-ich-da-gan',
      tim: 'Tìm tiện ích đã gán',
      khoa: (m) => m.id,
      chuTim: (m) => `${m.ten} ${m.id}`,
      rong: 'Chưa gán tiện ích nào.',
      hang: (m) => ({
        ten: m.ten,
        phu: m.ten !== m.id ? m.id : '',
        phai: nut('Gỡ', (el) => go(m.id, el), 'nut-nguy'),
      }),
    });

    function veChiTiet() {
      const x = so.get(id);
      if (!x) return;

      thongTin.replaceChildren(
        hangMuc({
          ten: tenDanhTinh(x),
          phu: x.nhan && x.email ? x.email : '',
          phai: nhanDangNhap(x),
        }),
      );

      if (x.ngay_tao) {
        thongTin.append(hangMuc({
          ten: 'Ngày tạo',
          phai: gio(x.ngay_tao),
        }));
      }

      if (x.ho_so_trinh_duyet) {
        thongTin.append(hangMuc({
          ten: 'Hồ sơ trình duyệt',
          phu: x.ho_so_do_nhan ? 'Hồ sơ có sẵn đã được nhận' : '',
          phai: x.ho_so_trinh_duyet,
        }));
      }

      dsGan.dat(x.gan.map((ma) => ({ id: ma, ten: tenTienIch(ma) })));
      ganThem.hidden = ![...tienIch.keys()].some((ma) => !x.gan.includes(ma));
      xoa.hidden = !!x.gan.length;
      ghiChu.hidden = !x.gan.length;
      ghiChu.textContent = 'Muốn xoá danh tính, hãy gỡ các liên kết trước.';
    }

    lienKet.append(h('h3', {}, 'Tiện ích đã gán'), dsGan.phanTu);
    tacVuKhac.append(xoa);
    veChiTiet();

    p = t.hop({
      ten: 'Danh tính đăng nhập',
      than: h('div', { class: 'kn-bieu-mau' },
        thongTin,
        lienKet,
        ghiChu,
        tacVuKhac),
      chan: ganThem,
    });
  }

  // Chưa gán được xét riêng cho tiện ích đang chọn.
  // Một danh tính ở đây vẫn có thể đã gán cho tiện ích khác.
  function moChuaGan(m, cha) {
    let p;
    let luot = 0;
    let ds = [];
    const daGanTrongHop = new Set();
    const noiDung = h('div', { class: 'kn-phan-phu' });

    const danhMuc = danhSach({
      ma: 'kn-chua-gan',
      tim: 'Tìm tên hoặc email',
      khoa: (x) => x.id,
      chuTim: (x) => `${x.nhan} ${x.email}`,
      rong: 'Không còn danh tính nào chưa gán cho tiện ích này.',
      hang: (x) => ({
        ten: tenDanhTinh(x),
        phu: noiChu(
          x.nhan && x.email ? x.email : '',
          x.gan.map(tenTienIch).join(', '),
        ),
        phai: nut('Gán', (el) => gan(x, el)),
      }),
    });

    function ve() {
      danhMuc.dat(ds.filter((x) => !daGanTrongHop.has(x.id)));
    }

    async function gan(x, el) {
      if (!p?.dangHien() || daGanTrongHop.has(x.id)) return;

      await t.ghi(el, `danh-tinh:${x.id}`, async () => {
        const j = await goi(
          `api/danh-tinh/${maDuong(x.id)}/gan`,
          'POST',
          { module_id: m.id },
        );

        if (!t.con()) return;
        capNhat(j?.danh_tinh);
        daGanTrongHop.add(x.id);
        if (p.dangHien()) ve();
        toast('Đã gán tiện ích.');
      });
    }

    const tao = nut('Tạo và gán', () => {
      moTao(m.id, p, (x) => {
        daGanTrongHop.add(x.id);
        if (p?.dangHien()) ve();
      });
    }, 'nut-chinh');

    p = t.hop({
      ten: 'Danh tính chưa gán',
      phu: m.ten,
      than: noiDung,
      chan: tao,
    }, cha);

    if (!p) return;

    async function nap() {
      const lan = ++luot;
      const phien = phienSo;
      noiDung.replaceChildren(cho('Đang đọc danh tính chưa gán…'));
      tao.hidden = true;

      try {
        const query = new URLSearchParams({ module_id: m.id });
        const j = await goi(`api/danh-tinh/chua-gan?${query}`);
        if (!t.con() || !p.dangHien() || lan !== luot) return;

        if (phien !== phienSo) {
          await nap();
          return;
        }

        ds = docSo(j);
        ve();
        noiDung.replaceChildren(danhMuc.phanTu);
        tao.hidden = false;
      } catch (e) {
        if (!t.con() || !p.dangHien() || lan !== luot) return;

        if (mo404(e)) {
          p.dong();
          if (e?.code === 'module_chua_cai') {
            toast('Tiện ích này chưa được cài.');
          }
          return;
        }

        noiDung.replaceChildren(baoLoi(e, nap));
      }
    }

    p.khiRa(() => { luot++; });
    void nap();
  }

  void napSo();
}

export function ve(cho, nguCanh) {
  const t = taoTrang(cho, nguCanh);
  quanLyNguoi(t);
  quanLyDanhTinh(t);
  return t.don;
}
