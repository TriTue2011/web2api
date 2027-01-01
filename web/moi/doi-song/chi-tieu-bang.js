// Bảng phải và popup của tab Chi tiêu: sổ kỳ, sửa khoản, hũ và lương,
// tạm ứng, biểu đồ, gợi ý tỷ lệ.
import { h, popup, bangPhai, hoi, trong, toast, oXo } from '../bo-phan.js';
import {
  coHanh, goi, baoLoiNho, tien, tienDu, taoOTien, docTien, maCuaLuc,
  ngayChu, lucChu, thangChu, menuBaCham, nutBaCham,
} from './chung.js';

const K = window.Khung;
const chuSach = (v) => (v === null || v === undefined ? '' : String(v));
const nguonCho = (ctx, hanhDong) => (coHanh(ctx.doc, hanhDong) ? ctx.doc
  : coHanh(ctx.ghi, hanhDong) ? ctx.ghi : null);
async function goiCho(ctx, hanhDong, thamSo) {
  const tb = nguonCho(ctx, hanhDong);
  if (!tb) throw new Error('Chưa có trên bản này');
  return goi(tb, hanhDong, thamSo, ctx.conSong);
}
const hangForm = (nhan, o) => h('label', { class: 'ds-hang-form' }, h('span', {}, nhan), o);

// Popup vượt tổng theo hình 6.2k, dùng cho cả ghi mới lẫn sửa khoản:
// tên khoản, số tiền, còn lại, mức vượt, ô chọn hũ, nút Không ghi.
function hoiVuotTongSua(ctx, thamSo, g, canhBao) {
  return new Promise((giai) => {
    const dsHu = ctx.duLieu?.hu || [];
    const huDangChon = thamSo.hu
      || dsHu.find((x) => g?.hu === x.id || g?.hu === x.ten)?.id || '';
    const conLai = Number(ctx.duLieu?.tong_con_lai) || 0;
    // Sửa khoản: phần tăng thêm so với khoản cũ mới là phần ăn vào
    // số còn lại; ghi mới thì toàn bộ số tiền.
    const tangThem = Math.max(0, (Number(thamSo.so_tien) || 0)
      - (Number(g?.so_tien) || 0));
    const vuot = Math.max(0, tangThem - conLai);
    const oHu = h('select', { 'aria-label': 'Ghi vào hũ' },
      !dsHu.some((x) => x.id === huDangChon) && g?.hu
        ? h('option', { value: '', selected: true }, `Giữ hũ cũ: ${chuSach(g.hu)}`) : null,
      dsHu.map((x) => h('option', {
        value: x.id, selected: x.id === huDangChon,
      }, x.ten || x.id)));
    if (huDangChon) oHu.value = huDangChon;
    let daTra = false;
    const tra = (v) => { if (!daTra) { daTra = true; giai(v); } };
    const p = ctx.theoPopup(popup({
      ten: 'Khoản này vượt tổng kỳ',
      than: h('div', { class: 'ds-form' },
        h('p', {}, `${chuSach(thamSo.ghi_chu ?? g?.ghi_chu) || 'Khoản chi'} · ${tien(thamSo.so_tien)}`),
        canhBao ? h('p', {}, chuSach(canhBao)) : null,
        h('p', {}, `Còn lại ${tien(conLai)}`),
        h('p', { class: 'ds-vuot' }, `Nếu ghi, vượt ${tien(vuot)}`),
        h('label', { class: 'ds-hang-form' }, h('span', {}, 'Ghi vào hũ'), oHu),
        h('p', { class: 'chu-phu' }, 'Chưa ghi gì vào sổ.')),
      chan: [
        h('button', {
          class: 'nut', type: 'button',
          onclick: () => { tra(null); p.dong(); },
        }, 'Không ghi'),
        h('button', {
          class: 'nut nut-chinh', type: 'button',
          onclick: () => { tra(oHu.value); p.dong(); },
        }, 'Vẫn ghi'),
      ],
    }));
    p.phanTu.addEventListener('close', () => tra(null));
  });
}

async function ghiSuaChi(ctx, thamSo, g) {
  let j = await goiCho(ctx, 'sua_chi', thamSo);
  if (j && j.can_xac_nhan) {
    const huChon = await hoiVuotTongSua(ctx, thamSo, g, j.canh_bao);
    if (huChon === null || !ctx.conSong()) return false;
    j = await goiCho(ctx, 'sua_chi', {
      ...thamSo,
      ...(huChon ? { hu: huChon } : {}),
      xac_nhan_vuot_tong: true,
    });
  }
  return !(j && j.da_sua === false);
}

// Popup sửa một khoản, dùng chung cho sổ kỳ và «Khoản gần đây».
export function moSuaKhoan(ctx, g, xongXong) {
  if (!ctx.conSong()) return;
  const dsHu = ctx.duLieu?.hu || [];
  const huKhop = dsHu.find((x) => g.hu === x.id || g.hu === x.ten);
  const oHu = h('select', { 'aria-label': 'Hũ' },
    !huKhop && g.hu
      ? h('option', { value: '', selected: true }, `Giữ hũ cũ: ${chuSach(g.hu)}`) : null,
    dsHu.map((x) => h('option', {
      value: x.id, selected: !!huKhop && x.id === huKhop.id,
    }, x.ten || x.id)));
  if (huKhop) oHu.value = huKhop.id;
  const oTien = taoOTien({ nhan: 'Số tiền', giaTri: g.so_tien });
  const oGhiChu = h('input', {
    type: 'text', value: chuSach(g.ghi_chu), 'aria-label': 'Ghi chú',
  });
  const oNgay = h('input', {
    type: 'date', value: maCuaLuc(g.thoi_gian), 'aria-label': 'Ngày',
  });
  const loi = h('p', { class: 'chu-loi', role: 'alert' });
  let dangGui = false;
  const nutLuu = h('button', { class: 'nut nut-chinh', type: 'button' }, 'Lưu');
  const nutHuy = h('button', { class: 'nut', type: 'button' }, 'Huỷ');
  const nutXoa = h('button', { class: 'nut nut-nguy', type: 'button' }, 'Xoá');
  const nutTach = g.loai === 'chi' && nguonCho(ctx, 'tach_chi')
    ? h('button', { class: 'nut', type: 'button' }, 'Tách thành nhiều hũ') : null;
  const pp = ctx.theoPopup(popup({
    ten: 'Sửa khoản',
    than: h('div', { class: 'ds-form' },
      hangForm('Số tiền', oTien),
      g.loai === 'chi' ? hangForm('Hũ', oHu) : null,
      hangForm('Ngày', oNgay), hangForm('Ghi chú', oGhiChu),
      nutTach, loi),
    chan: [nutXoa, nutHuy, nutLuu],
  }));
  nutHuy.addEventListener('click', () => pp.dong());
  if (nutTach) nutTach.addEventListener('click', () => {
    pp.dong(); moTachKhoan(ctx, g, xongXong);
  });
  nutXoa.addEventListener('click', async () => {
    if (dangGui || !ctx.conSong()) return;
    if (!(await hoi({
      ten: 'Xoá khoản',
      chu: `Xoá khoản ${tien(g.so_tien)} «${chuSach(g.ghi_chu)}»?`,
      nut: 'Xoá', nguyHiem: true,
    })) || !ctx.conSong()) return;
    dangGui = true; nutXoa.disabled = true;
    try {
      if (g.loai === 'chi') await goiCho(ctx, 'xoa_chi', { id: g.id });
      else await goiCho(ctx, 'xoa_ky', { loai: g.loai, id: g.id });
      pp.dong();
      if (xongXong) await xongXong();
      toast('Đã xoá khoản.');
    } catch (e) { loi.textContent = (e && e.message) || 'Chưa xoá được.'; }
    finally { dangGui = false; nutXoa.disabled = false; }
  });
  nutLuu.addEventListener('click', async () => {
    if (dangGui || !ctx.conSong()) return;
    const soTien = oTien.lay();
    if (soTien === null) return;
    dangGui = true; nutLuu.disabled = true;
    try {
      let xong = true;
      if (g.loai === 'chi') {
        xong = await ghiSuaChi(ctx, {
          id: g.id, so_tien: soTien,
          ...(oHu.value ? { hu: oHu.value } : {}),
          ghi_chu: oGhiChu.value.trim(), ngay: oNgay.value,
        }, g);
      } else {
        await goiCho(ctx, 'sua_ky', {
          loai: g.loai, id: g.id, so_tien: soTien,
          mo_ta: oGhiChu.value.trim(), ngay: oNgay.value,
        });
      }
      if (!ctx.conSong()) return;
      if (xong) {
        pp.dong();
        if (xongXong) await xongXong();
        toast('Đã lưu khoản.');
      }
    } catch (e) {
      loi.textContent = (e && e.message) || 'Chưa lưu được, anh thử lại nhé.';
    } finally { dangGui = false; nutLuu.disabled = false; }
  });
  return pp;
}

export function moTachKhoan(ctx, g, xongXong) {
  if (!ctx.conSong()) return;
  const dsHu = ctx.duLieu?.hu || [];
  const cacPhan = [];
  const vungPhan = h('div', { class: 'ds-cac-phan' });
  const chuCon = h('p', { class: 'chu-phu', role: 'status' });
  const nutLuu = h('button', { class: 'nut nut-chinh', type: 'button' }, 'Tách khoản');
  const capNhat = () => {
    const tong = cacPhan.reduce((s, ph) => s + (docTien(ph.oTien.input.value) || 0), 0);
    const con = Number(g.so_tien) - tong;
    chuCon.textContent = con === 0
      ? 'Đã đủ tổng khoản gốc.'
      : con > 0 ? `Còn thiếu ${tien(con)}.` : `Đang thừa ${tien(-con)}.`;
    nutLuu.disabled = con !== 0
      || cacPhan.some((ph) => !docTien(ph.oTien.input.value));
  };
  const themPhan = (giaTri) => {
    const oHu = h('select', { 'aria-label': 'Hũ' },
      dsHu.map((x) => h('option', { value: x.id }, x.ten || x.id)));
    const oTien = taoOTien({ nhan: 'Số tiền phần', giaTri });
    oTien.input.addEventListener('input', capNhat);
    const oGhiChu = h('input', {
      type: 'text', placeholder: 'Ghi chú', 'aria-label': 'Ghi chú phần',
    });
    const ph = { oHu, oTien, oGhiChu };
    const hang = h('div', { class: 'ds-hang-phan' }, oHu, oTien, oGhiChu,
      h('button', {
        class: 'nut nut-icon', type: 'button', 'aria-label': 'Bỏ phần này',
        onclick: () => {
          if (cacPhan.length <= 2) return;
          cacPhan.splice(cacPhan.indexOf(ph), 1);
          hang.remove(); capNhat();
        },
      }, '×'));
    cacPhan.push(ph);
    vungPhan.append(hang);
    capNhat();
  };
  themPhan(Math.floor(Number(g.so_tien) / 2));
  themPhan(Number(g.so_tien) - Math.floor(Number(g.so_tien) / 2));
  let dangGui = false;
  const pp = ctx.theoPopup(popup({
    ten: 'Tách thành nhiều hũ', rong: 720,
    than: h('div', { class: 'ds-form' },
      h('p', {}, `Khoản gốc ${tien(g.so_tien)}.`), vungPhan,
      h('button', {
        class: 'nut', type: 'button', onclick: () => themPhan(''),
      }, 'Thêm phần'),
      chuCon),
    chan: [nutLuu],
  }));
  capNhat();
  nutLuu.addEventListener('click', async () => {
    if (dangGui || !ctx.conSong()) return;
    const danhSach = cacPhan.map((ph) => ({
      hu: ph.oHu.value, so_tien: ph.oTien.lay(),
      ...(ph.oGhiChu.value.trim() ? { ghi_chu: ph.oGhiChu.value.trim() } : {}),
    }));
    if (danhSach.some((x) => x.so_tien === null)) return;
    dangGui = true; nutLuu.disabled = true;
    try {
      await goiCho(ctx, 'tach_chi', { id: g.id, danh_sach: danhSach });
      if (!ctx.conSong()) return;
      pp.dong();
      if (xongXong) await xongXong();
      toast('Đã tách khoản.');
    } catch (e) { baoLoiNho(e); }
    finally { dangGui = false; capNhat(); }
  });
}

export function moSoKy(ctx) {
  if (!ctx.conSong()) return;
  let loai = 'chi';
  let huLoc = '';
  let timChu = '';
  const oTim = h('input', {
    type: 'search', placeholder: 'Tìm khoản', 'aria-label': 'Tìm khoản',
  });
  const vungLoc = h('div', { class: 'ds-loc-so' });
  const vungDs = h('div', { class: 'ds-so-ky-ds' });
  const than = h('div', { class: 'ds-so-ky' }, vungLoc, vungDs);
  const p = ctx.theoPopup(bangPhai({
    ten: `Sổ kỳ ${thangChu(ctx.thang)}`, than,
  }));
  const xongXong = async () => { await ctx.napLai(); veDs(); };

  const cacKhoan = () => {
    if (loai === 'chi') {
      return (ctx.lichSu?.giao_dich || []).map((g) => ({
        ...g, id: chuSach(g.id ?? g.ma), loai: 'chi',
        ghi_chu: chuSach(g.ghi_chu), hu: chuSach(g.hu),
        thoi_gian: chuSach(g.thoi_gian),
      }));
    }
    const ds = loai === 'thu_nhap_them'
      ? ctx.duLieu?.thu_nhap_them : ctx.duLieu?.chi_phi_dac_biet;
    return (ds || []).map((g) => ({
      ...g, id: chuSach(g.id ?? g.ma), loai,
      ghi_chu: chuSach(g.mo_ta ?? g.ghi_chu), hu: '',
      thoi_gian: chuSach(g.thoi_gian),
    }));
  };

  async function xoaKhoan(g) {
    if (!(await hoi({
      ten: 'Xoá khoản',
      chu: `Xoá khoản ${tien(g.so_tien)} «${chuSach(g.ghi_chu)}»?`,
      nut: 'Xoá', nguyHiem: true,
    })) || !ctx.conSong()) return;
    try {
      if (g.loai === 'chi') await goiCho(ctx, 'xoa_chi', { id: g.id });
      else await goiCho(ctx, 'xoa_ky', { loai: g.loai, id: g.id });
      await xongXong();
    } catch (e) { baoLoiNho(e); }
  }

  function veLoc() {
    vungLoc.replaceChildren(...[
      oXo({
        nhan: 'Loại', gt: loai,
        muc: [
          { gt: 'chi', chu: 'Khoản chi' },
          { gt: 'thu_nhap_them', chu: 'Thu nhập thêm' },
          { gt: 'chi_phi_dac_biet', chu: 'Chi phí lớn' },
        ],
        doi: (v) => { loai = v; veLoc(); veDs(); },
      }),
      loai === 'chi' ? oXo({
        nhan: 'Hũ', gt: huLoc,
        muc: [{ gt: '', chu: 'Mọi hũ' },
          ...(ctx.duLieu?.hu || []).map((x) => ({ gt: x.id, chu: x.ten || x.id }))],
        doi: (v) => { huLoc = v; veDs(); },
      }) : null,
      oTim,
    ].filter(Boolean));
  }

  function veDs() {
    if (!ctx.conSong()) return;
    const timBoDau = K.boDau(timChu).toLowerCase();
    const ds = cacKhoan()
      .filter((g) => g.id !== '')
      .filter((g) => !huLoc || g.hu === huLoc
        || (ctx.duLieu?.hu || []).some((x) => x.id === huLoc && g.hu === x.ten))
      .filter((g) => !timBoDau
        || K.boDau(`${g.ghi_chu} ${g.hu}`).toLowerCase().includes(timBoDau))
      .sort((a, b) => String(b.thoi_gian).localeCompare(String(a.thoi_gian)));
    const theoNgay = new Map();
    for (const g of ds) {
      const ma = maCuaLuc(g.thoi_gian);
      if (!theoNgay.has(ma)) theoNgay.set(ma, []);
      theoNgay.get(ma).push(g);
    }
    vungDs.replaceChildren(...[
      ctx.lichSu?.con_nua && loai === 'chi'
        ? h('p', { class: 'chu-phu' }, 'Chỉ hiện 300 khoản mới nhất') : null,
      ...(ds.length ? [...theoNgay.entries()].map(([ma, cacG]) =>
        h('section', { class: 'ds-nhom-ngay' },
          h('div', { class: 'ds-dau-nhom-ngay' },
            h('strong', {}, ngayChu(ma)),
            h('span', { class: 'chu-phu' },
              tien(cacG.reduce((s, g) => s + (Number(g.so_tien) || 0), 0)))),
          cacG.map((g) => h('div', { class: 'ds-hang-khoan', 'data-khoan': g.id },
            h('span', { class: 'ds-chu-khoan' },
              h('span', {}, g.ghi_chu || 'Khoản'),
              h('span', { class: 'chu-phu' },
                [g.hu, lucChu(g.thoi_gian)].filter(Boolean).join(' · '))),
            h('strong', { title: tienDu(g.so_tien) }, tien(g.so_tien)),
            nutBaCham('Thêm lựa chọn', () => menuBaCham(g.ghi_chu || 'Khoản', [
              { chu: 'Sửa', lam: () => moSuaKhoan(ctx, g, xongXong) },
              g.loai === 'chi' && nguonCho(ctx, 'tach_chi')
                ? { chu: 'Tách thành nhiều hũ', lam: () => moTachKhoan(ctx, g, xongXong) }
                : null,
              { chu: 'Xoá', nguyHiem: true, lam: () => xoaKhoan(g) },
            ], ctx.theoPopup))))))
        : [trong('Chưa có khoản nào khớp.', null, 'doi-song')]),
    ].filter(Boolean));
  }
  // Giữ nguyên ô tìm khi gõ, chỉ vẽ lại danh sách, để không đứt bộ gõ.
  oTim.addEventListener('input', () => { timChu = oTim.value; veDs(); });
  veLoc();
  veDs();
  return p;
}

export async function moHuVaLuong(ctx) {
  if (!ctx.conSong()) return;
  const than = h('div', { class: 'ds-hu-luong' }, h('p', { class: 'chu-phu' }, 'Đang tải…'));
  const p = ctx.theoPopup(bangPhai({ ten: 'Hũ và lương', than }));
  let dsHu = [];
  try {
    if (nguonCho(ctx, 'xem_hu')) {
      const j = await goiCho(ctx, 'xem_hu', {});
      dsHu = Array.isArray(j?.hu) ? j.hu : [];
    }
  } catch (e) { baoLoiNho(e); }
  if (!dsHu.length) dsHu = (ctx.duLieu?.hu || []).map((x) => ({ ...x }));
  if (!ctx.conSong()) return;

  const oLuong = taoOTien({ nhan: 'Lương', giaTri: ctx.duLieu?.luong || '' });
  const oNgayBatDau = h('input', {
    type: 'number', min: 1, max: 28, value: ctx.duLieu?.ngay_bat_dau || 1,
    'aria-label': 'Ngày bắt đầu kỳ',
  });
  // Máy chủ không trả ngưỡng thật thì để trống, không tự điền mặc định.
  const nguongCu = Array.isArray(ctx.duLieu?.nguong)
    && ctx.duLieu.nguong.length ? ctx.duLieu.nguong : null;
  const oNguong = [0, 1, 2].map((i) => h('input', {
    type: 'number', min: 0, max: 200,
    value: nguongCu && nguongCu[i] !== undefined
      ? Math.round(Number(nguongCu[i]) * 100) : '',
    placeholder: '—',
    'aria-label': `Ngưỡng báo ${i + 1} phần trăm`,
  }));
  const cacHang = [];
  const chuTong = h('p', { class: 'ds-tong-ty-le', role: 'status' });
  const capNhatTong = () => {
    const tong = cacHang.reduce((s, r) => s + (Number(r.oTyLe.value) || 0), 0);
    const lech = Math.round((tong - 100) * 10) / 10;
    chuTong.textContent = lech === 0
      ? 'Tổng 100%'
      : `Tổng ${Math.round(tong * 10) / 10}% · ${lech > 0 ? 'thừa' : 'thiếu'} ${Math.abs(lech)}%`;
    chuTong.classList.toggle('ds-tong-dung', lech === 0);
    chuTong.classList.toggle('ds-tong-lech', lech !== 0);
  };
  const bangHu = h('div', { class: 'ds-bang-hu' },
    h('div', { class: 'ds-hang-hu-sua ds-dau-bang-hu' },
      h('span', {}, 'Hũ'), h('span', {}, 'Tỷ lệ %'),
      h('span', {}, 'Thứ tự bù'), h('span', {}, 'Chi phí lớn'), h('span', {}, '')),
    dsHu.map((x) => {
      const oTyLe = h('input', {
        type: 'number', min: 0, max: 100, step: '0.1', value: x.ty_le ?? '',
        'aria-label': `Tỷ lệ ${x.ten || ''}`,
      });
      const oBu = h('input', {
        type: 'number', min: 0, value: x.thu_tu_bu ?? '',
        'aria-label': `Thứ tự bù ${x.ten || ''}`,
      });
      const oDacBiet = h('input', {
        type: 'number', min: 0, value: x.thu_tu_dac_biet ?? '',
        'aria-label': `Thứ tự chi phí lớn ${x.ten || ''}`,
      });
      oTyLe.addEventListener('input', capNhatTong);
      cacHang.push({ goc: x, oTyLe, oBu, oDacBiet });
      return h('div', { class: 'ds-hang-hu-sua' },
        h('span', { class: 'ds-ten-hu', title: x.ten || '' }, x.ten || x.id),
        oTyLe, oBu, oDacBiet,
        nguonCho(ctx, 'xoa_hu') ? h('button', {
          class: 'nut nut-icon', type: 'button', 'aria-label': `Xoá hũ ${x.ten || ''}`,
          onclick: async (e) => {
            const nut = e.currentTarget;
            if (nut.disabled) return;
            if (!(await hoi({
              ten: 'Xoá hũ',
              chu: `Xoá hũ «${x.ten || ''}»? Lịch sử các khoản đã ghi vẫn được giữ.`,
              nut: 'Xoá hũ', nguyHiem: true,
            })) || !ctx.conSong()) return;
            nut.disabled = true;
            try {
              await goiCho(ctx, 'xoa_hu', { id: x.id });
              await ctx.napLai(); p.dong(); moHuVaLuong(ctx);
            } catch (err) { nut.disabled = false; baoLoiNho(err); }
          },
        }, '×') : h('span', {}));
    }));
  capNhatTong();

  const oTenMoi = h('input', {
    type: 'text', placeholder: 'Tên hũ mới', 'aria-label': 'Tên hũ mới',
  });
  const oTyLeMoi = h('input', {
    type: 'number', min: 0, max: 100, step: '0.1', placeholder: 'Tỷ lệ %',
    'aria-label': 'Tỷ lệ hũ mới',
  });
  let dangGui = false;
  const nutLuu = h('button', { class: 'nut nut-chinh', type: 'button' }, 'Lưu');
  nutLuu.addEventListener('click', async () => {
    if (dangGui || !ctx.conSong()) return;
    dangGui = true; nutLuu.disabled = true;
    try {
      const luongMoi = oLuong.input.value.trim() ? oLuong.lay() : null;
      if (oLuong.input.value.trim() && luongMoi === null) return;
      const ngayMoi = Math.min(28, Math.max(1, Number(oNgayBatDau.value) || 1));
      const nguongDaSua = oNguong.some((o, i) => {
        const cu = nguongCu && nguongCu[i] !== undefined
          ? String(Math.round(Number(nguongCu[i]) * 100)) : '';
        return o.value.trim() !== cu;
      });
      const cauHinh = {};
      if (luongMoi !== (ctx.duLieu?.luong ?? null)) cauHinh.luong = luongMoi;
      if (ngayMoi !== (ctx.duLieu?.ngay_bat_dau || 1)) cauHinh.ngay_bat_dau = ngayMoi;
      if (nguongDaSua && oNguong.every((o) => o.value.trim() !== '')) {
        cauHinh.nguong = oNguong.map((o) => (Number(o.value) || 0) / 100);
      }
      if (Object.keys(cauHinh).length && nguonCho(ctx, 'luu_cau_hinh')) {
        await goiCho(ctx, 'luu_cau_hinh', cauHinh);
      }
      for (const r of cacHang) {
        const doi = {};
        if (Number(r.oTyLe.value) !== Number(r.goc.ty_le)) doi.ty_le = Number(r.oTyLe.value);
        if (r.oBu.value !== '' && Number(r.oBu.value) !== Number(r.goc.thu_tu_bu)) {
          doi.thu_tu_bu = Number(r.oBu.value);
        }
        if (r.oDacBiet.value !== ''
          && Number(r.oDacBiet.value) !== Number(r.goc.thu_tu_dac_biet)) {
          doi.thu_tu_dac_biet = Number(r.oDacBiet.value);
        }
        if (!Object.keys(doi).length) continue;
        try {
          await goiCho(ctx, 'sua_hu', { id: r.goc.id, ...doi });
          Object.assign(r.goc, doi);
        } catch (e) {
          toast(`Chưa lưu được hũ «${r.goc.ten || r.goc.id}»: `
            + `${(e && e.message) || 'có lỗi xảy ra'}`);
          await ctx.napLai();
          return;
        }
      }
      if (!ctx.conSong()) return;
      await ctx.napLai(); p.dong(); toast('Đã lưu hũ và lương.');
    } catch (e) { baoLoiNho(e); }
    finally { dangGui = false; nutLuu.disabled = false; }
  });

  let dangThemHu = false;
  than.replaceChildren(...[
    h('div', { class: 'ds-form' },
      hangForm('Lương', oLuong),
      hangForm('Ngày bắt đầu kỳ', oNgayBatDau),
      h('div', { class: 'ds-hang-form' },
        h('span', {}, 'Ngưỡng báo %'),
        h('span', { class: 'ds-ba-nguong' }, oNguong))),
    bangHu, chuTong,
    nguonCho(ctx, 'them_hu') ? h('div', { class: 'ds-them-hu' },
      oTenMoi, oTyLeMoi,
      h('button', {
        class: 'nut', type: 'button',
        onclick: async (e) => {
          const nut = e.currentTarget;
          if (dangThemHu || !oTenMoi.value.trim() || !ctx.conSong()) return;
          dangThemHu = true; nut.disabled = true;
          try {
            await goiCho(ctx, 'them_hu', {
              ten: oTenMoi.value.trim(), ty_le: Number(oTyLeMoi.value) || 0,
              thu_tu_bu: dsHu.length + 1, thu_tu_dac_biet: dsHu.length + 1,
            });
            await ctx.napLai(); p.dong(); moHuVaLuong(ctx);
          } catch (err) { dangThemHu = false; nut.disabled = false; baoLoiNho(err); }
        },
      }, 'Thêm hũ')) : null,
    h('div', { class: 'ds-chan-bang' }, nutLuu),
  ].filter(Boolean));
  return p;
}

export async function moTamUng(ctx) {
  if (!ctx.conSong()) return;
  const than = h('div', { class: 'ds-tam-ung' }, h('p', { class: 'chu-phu' }, 'Đang tải…'));
  const p = ctx.theoPopup(bangPhai({ ten: 'Tạm ứng công ty', than }));
  const nap = async () => {
    let d;
    try { d = await goiCho(ctx, 'xem_cong_ty', {}); }
    catch (e) {
      than.replaceChildren(trong((e && e.message) || 'Chưa đọc được tạm ứng.', null, 'doi-song'));
      return;
    }
    if (!ctx.conSong()) return;
    const oLoai = h('select', { 'aria-label': 'Loại dòng' },
      h('option', { value: 'tam_ung' }, 'Tạm ứng'),
      h('option', { value: 'chi' }, 'Chi công ty'));
    const oTien = taoOTien({ nhan: 'Số tiền' });
    const oMoTa = h('input', { type: 'text', placeholder: 'Mô tả', 'aria-label': 'Mô tả' });
    let dangGui = false;
    than.replaceChildren(...[
      h('p', { class: 'ds-so-du' },
        'Số dư ', h('strong', { title: tienDu(d?.so_du) }, tien(d?.so_du))),
      d?.dien_giai ? h('p', { class: 'chu-phu' }, chuSach(d.dien_giai)) : null,
      (d?.giao_dich || []).length
        ? h('div', { class: 'ds-ds-khoan' }, d.giao_dich.map((g) =>
          h('div', { class: 'ds-hang-khoan' },
            h('span', { class: 'ds-chu-khoan' },
              h('span', {}, chuSach(g.mo_ta)
                || (g.loai === 'tam_ung' ? 'Tạm ứng' : 'Chi công ty')),
              h('span', { class: 'chu-phu' }, lucChu(g.thoi_gian))),
            h('strong', { title: tienDu(g.so_tien) }, tien(g.so_tien)),
            nutBaCham('Thêm lựa chọn', () => menuBaCham(chuSach(g.mo_ta) || 'Dòng tạm ứng', [
              {
                chu: 'Sửa',
                lam: () => {
                  const oTienSua = taoOTien({ nhan: 'Số tiền', giaTri: g.so_tien });
                  const oMoTaSua = h('input', {
                    type: 'text', value: chuSach(g.mo_ta), 'aria-label': 'Mô tả',
                  });
                  let dangLuu = false;
                  const pp = ctx.theoPopup(popup({
                    ten: 'Sửa dòng tạm ứng',
                    than: h('div', { class: 'ds-form' },
                      hangForm('Số tiền', oTienSua), hangForm('Mô tả', oMoTaSua)),
                    chan: [h('button', {
                      class: 'nut nut-chinh', type: 'button',
                      onclick: async (e) => {
                        const nut = e.currentTarget;
                        if (dangLuu) return;
                        const v = oTienSua.lay();
                        if (v === null || !ctx.conSong()) return;
                        dangLuu = true; nut.disabled = true;
                        try {
                          await goiCho(ctx, 'cong_ty_sua', {
                            id: g.id, so_tien: v, mo_ta: oMoTaSua.value.trim(),
                          });
                          pp.dong(); await nap();
                        } catch (err) {
                          dangLuu = false; nut.disabled = false; baoLoiNho(err);
                        }
                      },
                    }, 'Lưu')],
                  }));
                },
              },
              {
                chu: 'Xoá', nguyHiem: true,
                lam: async () => {
                  if (!(await hoi({
                    ten: 'Xoá dòng', chu: `Xoá dòng ${tien(g.so_tien)}?`,
                    nut: 'Xoá', nguyHiem: true,
                  })) || !ctx.conSong()) return;
                  try { await goiCho(ctx, 'cong_ty_xoa', { id: g.id }); await nap(); }
                  catch (e) { baoLoiNho(e); }
                },
              },
            ], ctx.theoPopup)))))
        : h('p', { class: 'chu-phu' }, 'Chưa có dòng tạm ứng nào.'),
      h('div', { class: 'ds-them-tam-ung' }, oLoai, oTien, oMoTa,
        h('button', {
          class: 'nut nut-chinh', type: 'button',
          onclick: async (e) => {
            const nut = e.currentTarget;
            if (dangGui || !ctx.conSong()) return;
            const v = oTien.lay();
            if (v === null) return;
            dangGui = true; nut.disabled = true;
            try {
              await goiCho(ctx,
                oLoai.value === 'tam_ung' ? 'cong_ty_tam_ung' : 'cong_ty_chi',
                { so_tien: v, mo_ta: oMoTa.value.trim() });
              await nap();
            } catch (err) { dangGui = false; nut.disabled = false; baoLoiNho(err); }
          },
        }, 'Thêm')),
      (d?.giai_chi || []).length ? h('section', {},
        h('h3', {}, 'Các lần đã giải chi'),
        d.giai_chi.map((g) => h('div', { class: 'ds-hang-khoan' },
          h('span', { class: 'ds-chu-khoan' },
            h('span', {}, lucChu(g.thoi_gian)),
            h('span', { class: 'chu-phu' },
              `Tạm ứng ${tien(g.tong_tam_ung)} · chi ${tien(g.tong_chi)}`)),
          h('strong', { title: tienDu(g.so_du) }, tien(g.so_du))))) : null,
      nguonCho(ctx, 'giai_chi') ? h('button', {
        class: 'nut nut-chinh ds-nut-giai-chi', type: 'button',
        onclick: async (e) => {
          const nut = e.currentTarget;
          if (nut.disabled) return;
          if (!(await hoi({
            ten: 'Giải chi kỳ này',
            chu: `Giải chi kỳ này với số dư ${tien(d?.so_du)}?`,
            nut: 'Giải chi',
          })) || !ctx.conSong()) return;
          nut.disabled = true;
          try {
            await goiCho(ctx, 'giai_chi', {});
            await nap(); toast('Đã giải chi kỳ này.');
          } catch (err) { nut.disabled = false; baoLoiNho(err); }
        },
      }, 'Giải chi kỳ này') : null,
    ].filter(Boolean));
  };
  await nap();
  return p;
}

function bieuDoCot(cacCot, nhan) {
  const SVG_NS = 'http://www.w3.org/2000/svg';
  const boc = h('div', { class: 'ds-boc-cot' });
  const chuSo = h('p', { class: 'chu-phu ds-so-cot', role: 'status' },
    'Chạm vào một cột để xem số.');
  const svg = document.createElementNS(SVG_NS, 'svg');
  svg.setAttribute('class', 'ds-svg-cot');
  svg.setAttribute('viewBox', '0 0 640 220');
  svg.setAttribute('role', 'img');
  svg.setAttribute('aria-label', nhan);
  const caoNhat = Math.max(1, ...cacCot.map((c) => Number(c.giaTri) || 0));
  const rongCot = 640 / Math.max(1, cacCot.length);
  cacCot.forEach((c, i) => {
    const cao = ((Number(c.giaTri) || 0) / caoNhat) * 170;
    const rect = document.createElementNS(SVG_NS, 'rect');
    rect.setAttribute('x', String(i * rongCot + rongCot * 0.2));
    rect.setAttribute('y', String(190 - cao));
    rect.setAttribute('width', String(rongCot * 0.6));
    rect.setAttribute('height', String(Math.max(0, cao)));
    rect.setAttribute('class', 'ds-cot-bieu-do');
    const title = document.createElementNS(SVG_NS, 'title');
    title.textContent = `${c.nhan}: ${tienDu(c.giaTri)}`;
    rect.append(title);
    // Vùng chạm phủ cả ô cột, chạm là hiện số ngay dưới biểu đồ.
    const vung = document.createElementNS(SVG_NS, 'rect');
    vung.setAttribute('x', String(i * rongCot));
    vung.setAttribute('y', '0');
    vung.setAttribute('width', String(rongCot));
    vung.setAttribute('height', '190');
    vung.setAttribute('class', 'ds-vung-cham-cot');
    vung.setAttribute('tabindex', '0');
    vung.setAttribute('role', 'button');
    vung.setAttribute('aria-label', `${c.nhan}: ${tienDu(c.giaTri)}`);
    const hien = () => { chuSo.textContent = `${c.nhan}: ${tienDu(c.giaTri)}`; };
    vung.addEventListener('click', hien);
    vung.addEventListener('focus', hien);
    vung.addEventListener('keydown', (e) => {
      if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); hien(); }
    });
    svg.append(rect, vung);
    const chu = document.createElementNS(SVG_NS, 'text');
    chu.setAttribute('x', String(i * rongCot + rongCot / 2));
    chu.setAttribute('y', '212');
    chu.setAttribute('text-anchor', 'middle');
    chu.setAttribute('class', 'ds-chu-cot');
    chu.textContent = c.nhan;
    svg.append(chu);
  });
  const truc = document.createElementNS(SVG_NS, 'line');
  truc.setAttribute('x1', '0'); truc.setAttribute('x2', '640');
  truc.setAttribute('y1', '190'); truc.setAttribute('y2', '190');
  truc.setAttribute('class', 'ds-truc-bieu-do');
  svg.append(truc);
  boc.append(svg, chuSo);
  return boc;
}

export async function moBieuDo(ctx) {
  if (!ctx.conSong()) return;
  const than = h('div', { class: 'ds-bieu-do' }, h('p', { class: 'chu-phu' }, 'Đang tải…'));
  const p = ctx.theoPopup(popup({ ten: 'Biểu đồ', than, rong: 820 }));
  try {
    const d = await goiCho(ctx, 'thong_ke', { so_ky: 6 });
    if (!ctx.conSong()) return;
    const ky = Array.isArray(d?.ky) ? d.ky : [];
    const theoNgay = Array.isArray(d?.theo_ngay) ? d.theo_ngay : [];
    than.replaceChildren(
      h('h3', {}, 'Chi theo 6 kỳ'),
      bieuDoCot(ky.map((k) => ({ nhan: thangChu(k.thang), giaTri: k.tong_chi })), 'Chi theo 6 kỳ'),
      h('table', { class: 'ds-bang' },
        h('thead', {}, h('tr', {}, h('th', {}, 'Kỳ'), h('th', {}, 'Đã chi'), h('th', {}, 'Thu nhập'))),
        h('tbody', {}, ky.map((k) => h('tr', {},
          h('td', {}, thangChu(k.thang)),
          h('td', { title: tienDu(k.tong_chi) }, tien(k.tong_chi)),
          h('td', { title: tienDu(k.thu_nhap) }, tien(k.thu_nhap)))))),
      h('h3', {}, 'Chi theo ngày của kỳ này'),
      bieuDoCot(theoNgay.map((n) => ({
        nhan: String(Number(String(n.ngay).slice(8)) || chuSach(n.ngay)), giaTri: n.tong,
      })), 'Chi theo ngày của kỳ này'),
      h('table', { class: 'ds-bang' },
        h('thead', {}, h('tr', {}, h('th', {}, 'Ngày'), h('th', {}, 'Đã chi'))),
        h('tbody', {}, theoNgay.map((n) => h('tr', {},
          h('td', {}, ngayChu(n.ngay)),
          h('td', { title: tienDu(n.tong) }, tien(n.tong)))))));
  } catch (e) {
    than.replaceChildren(trong((e && e.message) || 'Chưa đọc được biểu đồ.', null, 'doi-song'));
  }
  return p;
}

export async function moGoiY(ctx) {
  if (!ctx.conSong()) return;
  const than = h('div', { class: 'ds-goi-y' }, h('p', { class: 'chu-phu' }, 'Đang tải…'));
  const p = ctx.theoPopup(popup({ ten: 'Gợi ý tỷ lệ', than, rong: 720 }));
  try {
    const d = await goiCho(ctx, 'de_xuat', {});
    if (!ctx.conSong()) return;
    than.replaceChildren(...[
      d?.de_xuat ? h('p', {}, chuSach(d.de_xuat))
        : h('p', { class: 'chu-phu' }, 'Chưa có gợi ý.'),
      d && d.co_du_lieu_ba_ky === false
        ? h('p', { class: 'chu-phu' }, 'Chưa đủ ba kỳ dữ liệu nên gợi ý còn ít căn cứ.') : null,
      Array.isArray(d?.phan_bo) && d.phan_bo.length
        ? h('table', { class: 'ds-bang' },
          h('thead', {}, h('tr', {},
            h('th', {}, 'Hũ'), h('th', {}, 'Đang đặt'), h('th', {}, 'Theo chi thật'))),
          h('tbody', {}, d.phan_bo.map((x) => h('tr', {},
            h('td', {}, chuSach(x.ten)),
            h('td', {}, `${Math.round(Number(x.dang_dat) || 0)}%`),
            h('td', {}, `${Math.round(Number(x.theo_chi_that) || 0)}%`)))))
        : null,
    ].filter(Boolean));
  } catch (e) {
    than.replaceChildren(trong((e && e.message) || 'Chưa đọc được gợi ý.', null, 'doi-song'));
  }
  return p;
}
