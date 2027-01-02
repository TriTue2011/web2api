import { h, hangMuc, trong, toast } from '../bo-phan.js';
import {
  goi, kiemMang, vongDoi, danhSach, danhBa, nut,
} from './chung2.js';
import { moCombo, cacVai } from './combo-popup.js';
import { bieuTuongHang } from './logo.js';

// Trạng thái chỉ là ảnh chụp lúc đọc.
// Không coi thứ tự cấu hình là bằng chứng một AI đã trả lời.
function khopTrangThai(combo, trangThai) {
  return trangThai
    && Array.isArray(trangThai.buoc)
    && trangThai.buoc.length === combo.buoc.length
    && trangThai.buoc.every((b, i) => (
      b.model === combo.buoc[i].model && b.bat === combo.buoc[i].bat
    ));
}

function tinhBuoc(b, t, ba, viec) {
  const ten = ba.ten(b.model, t?.module);
  const may = ba.tim(b.model, t?.module);
  const cauChi = viec ? t?.cau_chi?.[viec] : null;
  const haBac = viec ? t?.ha_bac?.[viec] : null;
  let lyDo = '';
  let nghi = false;
  let chuaRo = false;
  let giamUuTien = false;

  if (!b.bat) {
    lyDo = 'đã tắt';
    nghi = true;
  } else if (t?.dung_duoc === false) {
    lyDo = t.ly_do === 'buoc_tat' ? 'đã tắt' : 'không dùng được model';
    nghi = true;
  } else if (may?.het_luot === true) {
    lyDo = 'hết lượt';
    nghi = true;
  } else if (cauChi?.trang_thai === 'mo') {
    const giay = Math.ceil(cauChi.mo_con_lai_giay);
    lyDo = Number.isFinite(giay) && giay > 0
      ? `tạm nghỉ ${giay} giây sau lỗi`
      : 'tạm nghỉ sau lỗi';
    nghi = true;
  } else if (cauChi?.trang_thai === 'nua_mo') {
    lyDo = 'đang kiểm tra lại';
    chuaRo = true;
  } else if (haBac && haBac.con_lai_giay > 0) {
    lyDo = `giảm ưu tiên sau lỗi ${haBac.ma}`;
    giamUuTien = true;
  } else if (!t) {
    chuaRo = true;
  }

  return {
    ten, model: b.model, module: may, bat: b.bat, lyDo, nghi, chuaRo, giamUuTien,
    dungDuoc: t?.dung_duoc === true,
  };
}

function tongHop(combo, trangThai, ba) {
  const tt = khopTrangThai(combo, trangThai) ? trangThai : null;
  const viec = combo.kha_nang?.length === 1 ? combo.kha_nang[0] : null;
  const buoc = combo.buoc.map((b, i) => tinhBuoc(b, tt?.buoc[i], ba, viec));
  const bat = buoc.filter((b) => b.bat);
  const uuTien = buoc.find((b) => b.bat && b.dungDuoc
    && !b.nghi && !b.chuaRo && !b.giamUuTien);
  const dau = bat[0];

  let chu = '';
  let thay = false;
  if (!bat.length) {
    chu = 'Đã tắt tất cả các bước';
  } else if (uuTien && dau !== uuTien && (dau.nghi || dau.giamUuTien)) {
    chu = `${dau.ten} ${dau.lyDo}. ${uuTien.ten} có thể làm thay.`;
    thay = true;
  } else if (uuTien && dau === uuTien) {
    chu = `Ưu tiên ${uuTien.model}`;
  } else if (bat.every((b) => b.nghi)) {
    chu = bat.length === 1
      ? `${dau.ten} ${dau.lyDo}`
      : 'Các AI đang bật đều chưa dùng được';
  } else if (dau.lyDo) {
    chu = `${dau.ten} ${dau.lyDo}`;
  } else {
    chu = `Đã bật ${bat.length} trên ${buoc.length} bước`;
  }

  return { chu, thay, buoc, uuTien, tt };
}

function dayHang(ds, uuTien) {
  const day = h('span', { class: 'ai-cb-day-hang' });
  for (const [i, b] of ds.entries()) {
    if (i) day.append(h('span', {
      class: 'ai-cb-mui',
      'aria-hidden': 'true',
    }, '›'));

    const nhan = [
      b.ten, b.model, b.lyDo, b === uuTien ? 'Được ưu tiên' : '',
    ].filter(Boolean).join(' · ');
    const lop = [
      b.nghi ? 'ai-cb-nghi' : '',
      b === uuTien ? 'ai-cb-uu-tien' : '',
    ].filter(Boolean).join(' ');

    day.append(bieuTuongHang({
      ten: b.ten, module: b.module, model: b.model, nhan, lop,
    }));
  }
  return day;
}

function dayVai(combo, tong, ba) {
  const day = h('span', { class: 'ai-cb-day-vai' });
  for (const vai of cacVai) {
    const viet = vai.ma === 'viet';
    const ds = viet
      ? tong.buoc
      : (combo.nhom[vai.ma] || []).map((model) => ({
        ten: ba.ten(model),
        model,
        module: ba.tim(model),
        nghi: false,
      }));
    const chon = viet ? tong.uuTien : null;
    const dau = chon || ds.find((b) => !b.nghi) || ds[0];
    const nhan = ds.map((b) => b.model).join(', ');

    day.append(h('span', {
      class: 'ai-cb-vai',
      title: nhan || `${vai.ten}: bỏ trống`,
    },
    dau
      ? bieuTuongHang({
        ten: dau.ten, module: dau.module, model: dau.model, nhan,
        lop: [
          dau.nghi ? 'ai-cb-nghi' : '',
          chon ? 'ai-cb-uu-tien' : '',
        ].join(' '),
      })
      : h('span', { class: 'ai-cb-vai-trong', 'aria-label': 'Bỏ trống' }, '—'),
    h('span', { class: 'chu-phu' }, vai.ten)));
  }
  return day;
}

// Thẻ Chính phụ: hai nhóm có nhãn, dùng lại hàng biểu tượng của Bình đẳng.
function dayChinhPhu(combo, tong, ba) {
  const day = h('span', { class: 'ai-cb-day-vai' });
  const phu = (combo.phu || []).map((b) => tinhBuoc(
    typeof b === 'string' ? { model: b, bat: true } : b, null, ba, null));
  for (const [ten, ds, uuTien] of [
    ['Chính', tong.buoc, tong.uuTien],
    ['Phụ', phu, null],
  ]) {
    day.append(h('span', {
      class: 'ai-cb-vai',
      title: `${ten}: ${ds.map((b) => b.model).join(', ')}`,
    },
    h('span', { class: 'chu-phu' }, ten),
    dayHang(ds, uuTien)));
  }
  return day;
}

export function ve(cho, nguCanh) {
  const doi = vongDoi(nguCanh);
  let combos = [];
  let ba = danhBa();
  let trangThai = new Map();
  const canhBao = new Map();
  const dangGhi = new Set();

  const tai = h('div', { class: 'ai-p2-tai' });
  const tinhNang = h('div', { class: 'ai-p2-tai' });
  const taiTrangThai = h('div', { class: 'ai-p2-tai' });
  const baoKho = h('div', { class: 'ai-cb-bao-kho', hidden: true });
  const khongCo = h('div', { hidden: true });
  const the = h('section', { class: 'the ai-p2-the', hidden: true });
  const goc = h('div', { class: 'ai-p2 ai-cb' }, tai, khongCo, the);
  cho.replaceChildren(goc);

  const tao = nut('Tạo combo', () => sua(null), 'nut-chinh', {
    'data-bam': 'tao',
  });
  const capNhat = nut('Cập nhật', napTrangThai);

  const ds = danhSach({
    ma: 'ai-combo',
    nhan: 'Tìm combo hoặc model',
    khoa: (m) => m.combo.ten,
    chu: ({ combo, tong }) => [
      combo.ten,
      combo.mo_ta,
      ...combo.kha_nang,
      ...tong.buoc.map((b) => `${b.ten} ${b.model}`),
      ...(combo.phu || []).map((b) => (typeof b === 'string' ? b : b.model)),
      ...(combo.nhom
        ? cacVai.flatMap((v) => combo.nhom[v.ma] || [])
        : []),
    ].join(' '),
    dau: ({ combo, tong, bao, tenVai }) => JSON.stringify([
      combo, tong.chu, tong.thay, tong.buoc, tong.uuTien?.model, bao, tenVai,
    ]),
    rong: () => trong('Chưa có combo nào. Bấm «Tạo combo» để xếp các AI.'),
    veDong({ combo, tong, bao }, cu) {
      const ten = combo.ten;
      const tinhTrang = h('span', {
        class: tong.thay ? 'ai-cb-thay' : '',
      }, tong.chu);

      const dong = hangMuc({
        ten: h('strong', {}, ten),
        phu: h('span', { class: 'ai-cb-phu' },
          tinhTrang,
          bao ? h('span', { class: 'chu-loi' }, bao) : null),
        phai: combo.nhom
          ? dayVai(combo, tong, ba)
          : combo.phu?.length
            ? dayChinhPhu(combo, tong, ba)
            : dayHang(tong.buoc, tong.uuTien),
        bam: () => {
          const hienTai = combos.find((c) => c.ten === ten);
          if (hienTai) sua(hienTai);
        },
      });
      dong.classList.add('ai-cb-dong');
      dong.dataset.combo = ten;
      dong.setAttribute('aria-haspopup', 'dialog');

      if (cu) {
        cu.replaceChildren(...dong.childNodes);
        return cu;
      }
      return dong;
    },
  });

  the.append(
    h('div', { class: 'hang ai-p2-dau' },
      h('h2', {}, 'Danh sách combo'),
      capNhat, tao),
    baoKho, tinhNang, taiTrangThai, ds.goc,
  );

  function hienDanhSach() {
    if (!doi.con()) return;
    ds.dat(combos.map((combo) => {
      const tong = tongHop(combo, trangThai.get(combo.ten), ba);
      const tenVai = combo.nhom
        ? cacVai.flatMap((v) => (combo.nhom[v.ma] || []).map((m) => ba.ten(m)))
        : [];
      return { combo, tong, bao: canhBao.get(combo.ten), tenVai };
    }));
  }

  async function napTrangThai() {
    if (!doi.con()) return;
    if (!combos.length) {
      doi.boDoc(taiTrangThai);
      taiTrangThai.replaceChildren();
      taiTrangThai.hidden = true;
      capNhat.hidden = true;
      trangThai.clear();
      return;
    }
    capNhat.hidden = false;
    capNhat.disabled = true;
    await doi.doc(taiTrangThai,
      async () => kiemMang(await goi('api/combo/trang-thai'), 'trang_thai'),
      (dsMoi) => {
        trangThai = new Map(dsMoi.map((m) => [m.ten, m]));
        hienDanhSach();
      },
      {
        chu: 'Đang đọc tình trạng các AI…',
        thieu() {
          trangThai.clear();
          capNhat.hidden = true;
          hienDanhSach();
        },
        xong() {
          capNhat.disabled = false;
        },
      });
  }

  function napNhaCungCap() {
    return doi.doc(tinhNang,
      async () => kiemMang(await goi('api/tinh-nang'), 'modules'),
      (modules) => {
        ba = danhBa(modules);
        hienDanhSach();
      },
      { chu: 'Đang đọc tên nhà cung cấp…' });
  }

  function sapXep() {
    combos.sort((a, b) => a.ten.localeCompare(b.ten, 'vi'));
  }

  function sua(combo) {
    if (!doi.con()) return;
    if (combo && dangGhi.has(combo.ten)) {
      toast('Đang lưu combo này.');
      return;
    }

    const tong = combo ? tongHop(combo, trangThai.get(combo.ten), ba) : null;
    moCombo({
      doi,
      combo,
      tong,
      layDanhBa: () => ba,
      layCombos: () => combos,
      ghi: async (duLieu, xoa = false) => {
        const ten = duLieu.ten;
        if (!doi.con()) return null;
        if (dangGhi.has(ten)) throw new Error('Đang lưu combo này.');
        dangGhi.add(ten);

        try {
          const duong = `api/combo/${encodeURIComponent(ten)}`;
          const j = xoa
            ? await goi(duong, 'DELETE')
            : await goi(duong, 'PUT', duLieu);

          if (!doi.con()) return null;
          if (j?.ok !== true) throw new Error('Máy chủ chưa xác nhận thay đổi.');

          if (xoa) {
            combos = combos.filter((c) => c.ten !== ten);
            canhBao.delete(ten);
            trangThai.delete(ten);
          } else {
            if (!j.combo || j.combo.ten !== ten || !Array.isArray(j.combo.buoc)) {
              throw new Error('Không đọc được combo vừa lưu.');
            }
            const i = combos.findIndex((c) => c.ten === ten);
            if (i < 0) {
              combos.push(j.combo);
              sapXep();
            } else {
              combos[i] = j.combo;
            }

            trangThai.delete(ten);
            if (Array.isArray(j.bo_qua) && j.bo_qua.length) {
              const buoc = j.bo_qua.map((b) => b.buoc).join(', ');
              canhBao.set(ten, `Đã lưu. Chưa dùng được bước ${buoc}.`);
            } else {
              canhBao.delete(ten);
            }
          }
          hienDanhSach();
          void napTrangThai();
          return j;
        } finally {
          dangGhi.delete(ten);
        }
      },
    });
  }

  function nap() {
    khongCo.hidden = true;
    return doi.doc(tai,
      async () => {
        const j = await goi('api/combo');
        const dsMoi = kiemMang(j, 'combos');
        if (!dsMoi.every((c) => typeof c?.ten === 'string'
          && Array.isArray(c.buoc) && Array.isArray(c.kha_nang))) {
          throw new Error('Không đọc được danh sách combo.');
        }
        return j;
      },
      (j) => {
        combos = j.combos;
        the.hidden = false;
        baoKho.hidden = !(j.so_muc_hong > 0);
        if (!baoKho.hidden) {
          baoKho.replaceChildren(
            h('div', { class: 'loi', role: 'alert' },
              h('span', { class: 'chu-loi' },
                `Không đọc được ${j.so_muc_hong} mục trong kho combo.`),
              nut('Thử lại', nap)),
          );
        }
        hienDanhSach();
        void napNhaCungCap();
        void napTrangThai();
      },
      {
        chu: 'Đang đọc danh sách combo…',
        thieu() {
          the.hidden = true;
          khongCo.hidden = false;
          khongCo.replaceChildren(trong('Chưa có gì ở đây'));
        },
      });
  }

  void nap();
  return doi.don;
}
