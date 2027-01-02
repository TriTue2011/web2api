// Tab Chi tiêu theo hũ: tổng kỳ, thẻ/hàng hũ, khoản gần đây, ghi nhanh.
import { h, bieuTuong, popup, bangPhai, hoi, trong, baoLoi, toast, oXo } from '../bo-phan.js';
import {
  napDoiSong, coHanh, tim, goi, baoLoiNho, tien, tienDu, taoOTien, homNay,
  thangCua, themThang, thangChu, lucChu, mauTheoMa, thanh, menuBaCham,
  nutBaCham, phanTramChu, ngayChu,
} from './chung.js';
import { moSoKy, moHuVaLuong, moTamUng, moBieuDo, moGoiY, moSuaKhoan } from './chi-tieu-bang.js';

const soVuotHu = (x) => Math.max(
  -Number(x.con_lai) || 0,
  (Number(x.da_chi) || 0) - (Number(x.han_muc_hieu_luc ?? x.han_muc_truoc_bu) || 0), 0);
const laVuotHu = (x) => soVuotHu(x) > 0 || Number(x.ty_le_da_dung_phan_tram) > 100;
const chuSach = (v) => (v === null || v === undefined ? '' : String(v));

export async function ve(cho, nguCanh) {
  let song = true;
  const conSong = () => song && !(nguCanh.tinHieuHuy && nguCanh.tinHieuHuy.huy);
  const dsPopup = new Set();
  const theoPopup = (p) => {
    if (!p) return p;
    dsPopup.add(p);
    p.phanTu.addEventListener('close', () => dsPopup.delete(p));
    return p;
  };
  nguCanh.datNutPhu(h('span', {}));

  let congCu = [];
  let doc = null;
  let ghi = null;
  let thang = '';
  let kyHienTai = '';
  let duLieu = null;
  let lichSu = null;
  let loiLichSu = null;
  let huGhiNhanh = '';
  let luotDoc = 0;
  let bangMoiHu = null;
  const ctx = {
    get doc() { return doc; }, get ghi() { return ghi; },
    get thang() { return thang || duLieu?.thang || kyHienTai || thangCua(homNay()); },
    get duLieu() { return duLieu; }, get lichSu() { return lichSu; },
    get loiLichSu() { return loiLichSu; },
    conSong, theoPopup,
    napLai: async () => { await napDuLieu(); veLai(); },
  };

  async function napDuLieu() {
    const luot = ++luotDoc;
    const thamSo = thang ? { thang } : {};
    const j = await goi(doc, 'xem_ngan_sach', thamSo, conSong);
    if (luot !== luotDoc) return;
    duLieu = j && Array.isArray(j.hu) ? j : null;
    if (duLieu) {
      if (!thang && duLieu.thang) kyHienTai = duLieu.thang;
      if (!kyHienTai) kyHienTai = thangCua(homNay());
      const cb = duLieu.canh_bao;
      duLieu.canh_bao = (Array.isArray(cb) ? cb : cb ? [cb] : [])
        .map(chuSach).filter(Boolean);
    }
    lichSu = null;
    loiLichSu = null;
    const nguonLichSu = coHanh(doc, 'xem_lich_su') ? doc
      : coHanh(ghi, 'xem_lich_su') ? ghi : null;
    if (nguonLichSu) {
      try {
        const ls = await goi(nguonLichSu, 'xem_lich_su',
          { thang: thang || duLieu?.thang || kyHienTai }, conSong);
        if (luot !== luotDoc) return;
        lichSu = ls && Array.isArray(ls.giao_dich) ? ls : null;
        if (!lichSu) loiLichSu = new Error('Chưa đọc được lịch sử khoản chi.');
      } catch (e) {
        if (e && e.code === 'da-huy') throw e;
        if (luot === luotDoc) loiLichSu = e;
      }
    }
  }

  const laDienThoai = () => window.matchMedia('(max-width: 767px)').matches;
  const khiDoiCo = () => { if (conSong()) veLai(); };
  window.matchMedia('(max-width: 767px)').addEventListener('change', khiDoiCo);

  function huHienThi(dsHu) {
    const dienThoai = laDienThoai();
    const gioiHan = dienThoai ? 8 : 12;
    if (dsHu.length <= gioiHan) return { ds: dsHu, conLai: 0 };
    const soO = dienThoai ? 8 : 11;
    const uuTien = new Set(dsHu.filter((x) => laVuotHu(x)
      || Number(x.ty_le_da_dung_phan_tram) >= 80).map((x) => x.id));
    const an = new Set();
    const ungVien = dsHu.filter((x) => !uuTien.has(x.id))
      .sort((a, b) => (Number(b.con_lai) || 0) - (Number(a.con_lai) || 0));
    for (const x of ungVien) {
      if (dsHu.length - an.size <= soO) break;
      an.add(x.id);
    }
    if (dsHu.length - an.size > soO) {
      const conLaiDs = dsHu.filter((x) => !an.has(x.id))
        .sort((a, b) => (Number(b.con_lai) || 0) - (Number(a.con_lai) || 0));
      for (const x of conLaiDs) {
        if (dsHu.length - an.size <= soO) break;
        an.add(x.id);
      }
    }
    const ds = dsHu.filter((x) => !an.has(x.id));
    return { ds, conLai: dsHu.length - ds.length };
  }

  function theHu(x, gon) {
    const vuot = laVuotHu(x);
    const bu = Number(x.duoc_bu) || Number(x.da_nhuong) || 0;
    const bieu = h('span', {
      class: 'ds-bieu-hu', style: `background:${mauTheoMa(x.id)}`, 'aria-hidden': 'true',
    }, (String(x.ten || '?').trim()[0] || '?').toUpperCase());
    if (gon) {
      return h('button', {
        class: 'ds-hang-hu', type: 'button', 'data-hu': x.id, title: x.ten || '',
        onclick: () => moHu(x),
      }, bieu,
      h('span', { class: 'ds-ten-hu' }, x.ten || ''),
      thanh(x.ty_le_da_dung_phan_tram, vuot),
      h('span', { class: vuot ? 'ds-vuot' : 'ds-con-hu', title: tienDu(vuot ? soVuotHu(x) : x.con_lai) },
        vuot ? `Vượt ${tien(soVuotHu(x))}` : `Còn ${tien(x.con_lai)}`));
    }
    return h('button', {
      class: 'the ds-the-hu', type: 'button', 'data-hu': x.id, title: x.ten || '',
      onclick: () => moHu(x),
    },
    h('span', { class: 'ds-dau-hu' }, bieu,
      h('span', { class: 'ds-ten-hu' }, x.ten || ''),
      h('span', { class: 'chu-phu' }, phanTramChu(x.ty_le_da_dung_phan_tram))),
    thanh(x.ty_le_da_dung_phan_tram, vuot),
    h('span', { class: 'ds-so-hu' },
      h('span', { title: tienDu(x.da_chi) },
        bu ? `Bù hũ khác ${tien(bu)}` : `Đã chi ${tien(x.da_chi)}`),
      h('span', { class: vuot ? 'ds-vuot' : '', title: tienDu(vuot ? soVuotHu(x) : x.con_lai) },
        vuot ? `Vượt ${tien(soVuotHu(x))}` : `Còn ${tien(x.con_lai)}`)));
  }

  function moHu(x) {
    if (!conSong()) return;
    const khoan = (lichSu?.giao_dich || []).filter((g) => g.hu === x.ten || g.hu === x.id);
    const vuot = laVuotHu(x);
    const p = theoPopup(popup({
      ten: x.ten || 'Hũ', rong: 680,
      than: h('div', { class: 'ds-chi-tiet-hu' },
        h('p', {},
          `Hạn mức ${tien(x.han_muc_hieu_luc ?? x.han_muc_truoc_bu)} · đã chi ${tien(x.da_chi)} · `,
          h('span', { class: vuot ? 'ds-vuot' : '' },
            vuot ? `vượt ${tien(soVuotHu(x))}` : `còn ${tien(x.con_lai)}`)),
        thanh(x.ty_le_da_dung_phan_tram, vuot),
        (x.bu_tu || []).length
          ? h('p', { class: 'chu-phu' },
            `Lấy bù từ ${x.bu_tu.map((b) => `${chuSach(b.ten)} ${tien(b.so_tien)}`).join(', ')}`)
          : null,
        loiLichSu ? baoLoi(loiLichSu, async () => { p.dong(); await napDuLieu(); veLai(); })
          : khoan.length
            ? h('div', { class: 'ds-ds-khoan' }, khoan.map((g) => h('div', { class: 'ds-hang-khoan' },
              h('span', { class: 'ds-chu-khoan' },
                h('span', {}, g.ghi_chu || 'Khoản chi'),
                h('span', { class: 'chu-phu' }, lucChu(g.thoi_gian))),
              h('strong', { title: tienDu(g.so_tien) }, tien(g.so_tien)))))
            : h('p', { class: 'chu-phu' }, 'Kỳ này hũ chưa có khoản nào.')),
      chan: [
        h('button', {
          class: 'nut', type: 'button',
          onclick: () => { p.dong(); if (bangMoiHu) bangMoiHu.dong(); moHuVaLuong(ctx); },
        }, 'Sửa hũ'),
        ghi ? h('button', {
          class: 'nut nut-chinh', type: 'button',
          onclick: () => {
            huGhiNhanh = x.id; p.dong();
            if (bangMoiHu) { bangMoiHu.dong(); bangMoiHu = null; }
            veLai();
            requestAnimationFrame(() => cho.querySelector('[data-o-tien]')?.focus());
          },
        }, 'Ghi khoản mới') : null,
      ].filter(Boolean),
    }));
  }

  function moMoiHu() {
    if (!conSong() || !duLieu) return;
    const gon = duLieu.hu.length > 6;
    bangMoiHu = theoPopup(bangPhai({
      ten: `Tất cả ${duLieu.hu.length} hũ`,
      than: h('div', { class: 'ds-moi-hu' }, duLieu.hu.map((x) => {
        const nut = theHu(x, gon);
        nut.removeAttribute('data-hu');
        nut.setAttribute('data-hu-day-du', x.id);
        return nut;
      })),
    }));
    bangMoiHu.phanTu.addEventListener('close', () => { bangMoiHu = null; });
  }

  // Khoản ghi nhanh không có ngày nên luôn vào kỳ hiện tại. Popup hỏi
  // vượt tổng phải tính theo kỳ đó, không theo kỳ cũ đang mở xem:
  // đang xem kỳ cũ thì đọc lại ngân sách kỳ hiện tại trước khi hỏi.
  // Đọc không được thì không hiện số còn lại/vượt (thà thiếu còn hơn
  // hiện số của kỳ khác), chỉ hiện lời cảnh báo của máy chủ.
  async function duLieuKyGhi() {
    if (!thang) return duLieu;
    try {
      const j = await goi(doc, 'xem_ngan_sach', {}, conSong);
      return j && Array.isArray(j.hu) ? j : null;
    } catch (e) {
      if (e && e.code === 'da-huy') throw e;
      return null;
    }
  }

  function hoiVuotTong(hu, soTien, ghiChu, canhBao, kyGhi) {
    return new Promise((giai) => {
      const dsHu = kyGhi?.hu?.length ? kyGhi.hu : (duLieu?.hu || []);
      const coSo = kyGhi && kyGhi.tong_con_lai !== undefined
        && kyGhi.tong_con_lai !== null;
      const conLai = coSo ? Number(kyGhi.tong_con_lai) || 0 : null;
      const vuot = coSo ? Math.max(0, soTien - conLai) : null;
      const oHu = h('select', { 'aria-label': 'Ghi vào hũ' },
        dsHu.map((x) => h('option', { value: x.id, selected: x.id === hu }, x.ten || x.id)));
      oHu.value = hu;
      let daTra = false;
      const tra = (v) => { if (!daTra) { daTra = true; giai(v); } };
      const p = theoPopup(popup({
        ten: 'Khoản này vượt tổng kỳ',
        than: h('div', { class: 'ds-form' },
          h('p', {}, `${ghiChu || 'Khoản chi'} · ${tien(soTien)}`),
          canhBao ? h('p', {}, chuSach(canhBao)) : null,
          coSo ? h('p', {}, `Còn lại ${tien(conLai)}`) : null,
          coSo ? h('p', { class: 'ds-vuot' }, `Nếu ghi, vượt ${tien(vuot)}`) : null,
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

  async function ghiKhoan(hu, soTien, ghiChu) {
    let j = await goi(ghi, 'ghi_chi', {
      hu, so_tien: soTien, ...(ghiChu ? { ghi_chu: ghiChu } : {}),
    }, conSong);
    if (j && j.can_xac_nhan) {
      const kyGhi = await duLieuKyGhi();
      if (!conSong()) return false;
      const huChon = await hoiVuotTong(hu, soTien, ghiChu, j.canh_bao, kyGhi);
      if (!huChon || !conSong()) return false;
      j = await goi(ghi, 'ghi_chi', {
        hu: huChon, so_tien: soTien, ...(ghiChu ? { ghi_chu: ghiChu } : {}),
        xac_nhan_vuot_tong: true,
      }, conSong);
    }
    return !(j && j.da_ghi === false);
  }

  async function moTongKy() {
    if (!conSong() || !duLieu) return;
    const than = h('div', { class: 'ds-bieu-do' }, h('p', { class: 'chu-phu' }, 'Đang tải…'));
    const p = theoPopup(popup({ ten: `Kỳ ${thangChu(ctx.thang)}`, than, rong: 820 }));
    const nguon = coHanh(doc, 'thong_ke') ? doc : coHanh(ghi, 'thong_ke') ? ghi : null;
    if (!nguon) {
      than.replaceChildren(h('p', { class: 'chu-phu' }, 'Chưa có trên bản này'));
      return;
    }
    try {
      const d = await goi(nguon, 'thong_ke', { so_ky: 6 }, conSong);
      if (!conSong() || !p.phanTu.open) return;
      const theoNgay = (Array.isArray(d?.theo_ngay) ? d.theo_ngay : [])
        .filter((n) => n && n.ngay);
      const ky = Array.isArray(d?.ky) ? d.ky : [];
      let kieu = 'ngay';
      const ve = () => {
        if (kieu === 'sau-ky') {
          than.replaceChildren(
            oXo({
              nhan: 'Xem theo', gt: kieu,
              muc: [{ gt: 'ngay', chu: 'Theo ngày' }, { gt: 'sau-ky', chu: 'Sáu kỳ' }],
              doi: (v) => { kieu = v; ve(); },
            }),
            h('table', { class: 'ds-bang' },
              h('thead', {}, h('tr', {}, h('th', {}, 'Kỳ'), h('th', {}, 'Đã chi'), h('th', {}, 'Thu nhập'))),
              h('tbody', {}, ky.map((k) => h('tr', {},
                h('td', {}, thangChu(k.thang)),
                h('td', { title: tienDu(k.tong_chi) }, tien(k.tong_chi)),
                h('td', { title: tienDu(k.thu_nhap) }, tien(k.thu_nhap)))))));
          return;
        }
        const nganSach = Number(duLieu.tong_ngan_sach) || 0;
        const daChi = Number(duLieu.tong_da_chi) || 0;
        let congDon = 0;
        const diem = theoNgay.map((n) => {
          congDon += Number(n.tong) || 0;
          return { ngay: n.ngay, tong: congDon };
        });
        const soNgay = Math.max(1, diem.length);
        const deuCuoi = nganSach;
        const deuNay = nganSach * (soNgay / Math.max(soNgay, 30));
        const chenh = Math.abs(daChi - deuNay);
        const huNhieu = [...(duLieu.hu || [])]
          .sort((a, b) => (Number(b.da_chi) || 0) - (Number(a.da_chi) || 0))[0];
        const kyTruoc = ky.length > 1 ? ky[ky.length - 2] : null;
        const NS = 'http://www.w3.org/2000/svg';
        const svg = document.createElementNS(NS, 'svg');
        svg.setAttribute('class', 'ds-svg-cot');
        svg.setAttribute('viewBox', '0 0 640 220');
        svg.setAttribute('role', 'img');
        svg.setAttribute('aria-label', 'Đường đã chi cộng dồn theo ngày');
        const caoNhat = Math.max(1, nganSach, daChi, deuCuoi);
        const X = (i) => (diem.length <= 1 ? 320 : 20 + (i * 600) / (diem.length - 1));
        const Y = (v) => 190 - (Math.max(0, v) / caoNhat) * 170;
        const duong = (cacDiem, lop, dut) => {
          const pl = document.createElementNS(NS, 'polyline');
          pl.setAttribute('points', cacDiem.map(([x, y]) => `${x},${y}`).join(' '));
          pl.setAttribute('class', lop);
          pl.setAttribute('fill', 'none');
          if (dut) pl.setAttribute('stroke-dasharray', '6 5');
          const t = document.createElementNS(NS, 'title');
          t.textContent = dut ? `Chi đều tới ${tienDu(nganSach)}` : `Đã chi ${tienDu(daChi)}`;
          pl.append(t);
          svg.append(pl);
        };
        duong([[X(0), Y(0)], [X(Math.max(0, diem.length - 1)), Y(deuCuoi)]],
          'ds-duong-deu', true);
        if (diem.length) duong(diem.map((n, i) => [X(i), Y(n.tong)]), 'ds-duong-chi', false);
        const chuDeu = document.createElementNS(NS, 'text');
        chuDeu.setAttribute('x', '620'); chuDeu.setAttribute('y', String(Math.max(14, Y(deuCuoi) - 6)));
        chuDeu.setAttribute('text-anchor', 'end');
        chuDeu.setAttribute('class', 'ds-chu-cot');
        chuDeu.textContent = 'Chi đều';
        svg.append(chuDeu);
        than.replaceChildren(
          oXo({
            nhan: 'Xem theo', gt: kieu,
            muc: [{ gt: 'ngay', chu: 'Theo ngày' }, { gt: 'sau-ky', chu: 'Sáu kỳ' }],
            doi: (v) => { kieu = v; ve(); },
          }),
          svg,
          h('p', {}, daChi <= deuNay
            ? `Đang chi ít hơn mức đều ${tien(chenh)}.`
            : `Đang chi nhiều hơn mức đều ${tien(chenh)}.`),
          h('div', { class: 'ds-ba-so' },
            h('span', {}, 'Chi nhiều nhất ',
              h('strong', {}, huNhieu ? `${chuSach(huNhieu.ten)} ${tien(huNhieu.da_chi)}` : '—')),
            h('span', {}, 'Mỗi ngày ',
              h('strong', { title: tienDu(daChi / soNgay) }, tien(daChi / soNgay))),
            h('span', {}, 'Kỳ trước ',
              h('strong', {}, kyTruoc ? tien(kyTruoc.tong_chi) : '—'))),
          diem.length ? h('table', { class: 'ds-bang' },
            h('thead', {}, h('tr', {}, h('th', {}, 'Ngày'), h('th', {}, 'Cộng dồn'))),
            h('tbody', {}, diem.map((n) => h('tr', {},
              h('td', {}, ngayChu(n.ngay)),
              h('td', { title: tienDu(n.tong) }, tien(n.tong)))))) : null);
      };
      ve();
    } catch (e) {
      if (conSong()) than.replaceChildren(baoLoi(e, () => { p.dong(); moTongKy(); }));
    }
  }

  function boNhap(dsHu, tienSan) {
    if (!dsHu.some((x) => x.id === huGhiNhanh)) huGhiNhanh = dsHu[0].id;
    const oHu = h('select', { 'aria-label': 'Hũ' },
      dsHu.map((x) => h('option', { value: x.id, selected: x.id === huGhiNhanh }, x.ten || x.id)));
    oHu.value = huGhiNhanh;
    oHu.addEventListener('change', () => { huGhiNhanh = oHu.value; });
    const oTien = taoOTien({ nhan: 'Số tiền', dataOTien: true });
    if (tienSan) oTien.input.value = tienSan;
    const oGhiChu = h('input', {
      type: 'text', placeholder: 'Ghi chú', 'aria-label': 'Ghi chú',
    });
    let dangGui = false;
    const nutGhi = h('button', { class: 'nut nut-chinh', type: 'button', 'data-bam': 'ghi' }, 'Ghi');
    const ghiXong = { ham: null };
    nutGhi.addEventListener('click', async () => {
      if (dangGui || !conSong()) return;
      const soTien = oTien.lay();
      if (soTien === null) return;
      dangGui = true; nutGhi.disabled = true;
      try {
        const xong = await ghiKhoan(oHu.value, soTien, oGhiChu.value.trim());
        if (!conSong()) return;
        if (xong) {
          huGhiNhanh = oHu.value;
          oTien.xoa(); oGhiChu.value = '';
          if (ghiXong.ham) ghiXong.ham();
          await napDuLieu(); veLai(); toast('Đã ghi khoản chi.');
        }
      } catch (e) { baoLoiNho(e); }
      finally { dangGui = false; nutGhi.disabled = false; }
    });
    oGhiChu.addEventListener('keydown', (e) => { if (e.key === 'Enter') nutGhi.click(); });
    return { oHu, oTien, oGhiChu, nutGhi, ghiXong };
  }

  function hangGhiNhanh(dsHu) {
    if (!ghi || !dsHu.length) return null;
    if (laDienThoai()) {
      const oTien = taoOTien({ nhan: 'Số tiền', dataOTien: true });
      const moTam = () => {
        if (!conSong()) return;
        const bo = boNhap(dsHu, oTien.input.value.trim());
        const p = theoPopup(popup({
          ten: 'Ghi khoản chi',
          than: h('div', { class: 'ds-form' },
            h('label', { class: 'ds-hang-form' }, h('span', {}, 'Hũ'), bo.oHu),
            h('label', { class: 'ds-hang-form' }, h('span', {}, 'Số tiền'), bo.oTien),
            h('label', { class: 'ds-hang-form' }, h('span', {}, 'Ghi chú'), bo.oGhiChu)),
          chan: [bo.nutGhi],
        }));
        bo.ghiXong.ham = () => { oTien.xoa(); p.dong(); };
        requestAnimationFrame(() => bo.oTien.input.focus());
      };
      const nutGhi = h('button', {
        class: 'nut nut-chinh', type: 'button', 'data-bam': 'ghi', onclick: moTam,
      }, 'Ghi');
      oTien.input.addEventListener('click', moTam);
      return h('div', { class: 'the ds-ghi-nhanh ds-ghi-nhanh-dt', 'data-ghi-nhanh': '' },
        oTien, nutGhi);
    }
    const bo = boNhap(dsHu);
    return h('div', { class: 'the ds-ghi-nhanh', 'data-ghi-nhanh': '' },
      h('label', { class: 'o-xo ds-o-hu-nhanh' }, h('span', { class: 'nhan-xo' }, 'Hũ'), bo.oHu),
      bo.oTien, bo.oGhiChu, bo.nutGhi);
  }

  function veLai() {
    if (!conSong()) return;
    if (!doc || !duLieu) {
      cho.replaceChildren(trong('Chưa có trên bản này', null, 'doi-song'));
      return;
    }
    const kyNay = kyHienTai || thangCua(homNay());
    const kyChon = thang || kyNay;
    const laKyNay = kyChon === kyNay;
    const dsHu = duLieu.hu;
    const { ds: huHien, conLai } = huHienThi(dsHu);
    const gon = dsHu.length > 6;
    const soVuotTong = Math.max(-Number(duLieu.tong_con_lai) || 0,
      (Number(duLieu.tong_da_chi) || 0) - (Number(duLieu.tong_ngan_sach) || 0), 0);
    const vuotTong = soVuotTong > 0;
    const ganDay = [...(lichSu?.giao_dich || [])]
      .sort((a, b) => String(b.thoi_gian).localeCompare(String(a.thoi_gian))).slice(0, 6);

    const mucMenu = [
      (coHanh(doc, 'xem_cong_ty') || coHanh(ghi, 'xem_cong_ty'))
        ? { chu: 'Tạm ứng công ty', lam: () => moTamUng(ctx) } : null,
      (coHanh(doc, 'de_xuat') || coHanh(ghi, 'de_xuat'))
        ? { chu: 'Gợi ý tỷ lệ', lam: () => moGoiY(ctx) } : null,
      (coHanh(doc, 'thong_ke') || coHanh(ghi, 'thong_ke'))
        ? { chu: 'Biểu đồ', lam: () => moBieuDo(ctx) } : null,
    ].filter(Boolean);

    cho.replaceChildren(h('div', { class: 'ds-chi-tieu' },
      h('div', { class: 'ds-dau-chi-tieu' },
        oXo({
          nhan: 'Kỳ', gt: kyChon,
          muc: Array.from({ length: 12 }, (_, i) => {
            const t = themThang(kyNay, -i);
            return { gt: t, chu: i === 0 ? `Kỳ này · ${thangChu(t)}` : thangChu(t) };
          }),
          doi: async (v) => {
            thang = v === kyNay ? '' : v;
            try { await napDuLieu(); veLai(); } catch (e) { baoLoiNho(e); }
          },
        }),
        h('button', {
          class: 'nut', type: 'button', 'data-bam': 'hu-va-luong',
          onclick: () => moHuVaLuong(ctx),
        }, 'Hũ và lương'),
        mucMenu.length ? nutBaCham('Thêm lựa chọn', () =>
          menuBaCham('Chi tiêu', mucMenu, theoPopup)) : null),
      (duLieu.canh_bao || []).length
        ? h('div', { class: 'ds-canh-bao', role: 'status' },
          duLieu.canh_bao.map((c) => h('p', {}, c))) : null,
      h('button', {
        class: 'the ds-tong', type: 'button', 'data-tong': '',
        'aria-label': `Xem chi tiết kỳ ${thangChu(kyChon)}`,
        onclick: moTongKy,
      },
        h('span', { class: 'ds-nhan-tong' }, vuotTong ? 'Vượt' : 'Còn lại'),
        h('strong', {
          class: `ds-so-tong${vuotTong ? ' ds-vuot' : ''}`,
          title: tienDu(vuotTong ? soVuotTong : duLieu.tong_con_lai),
        }, tien(vuotTong ? soVuotTong : duLieu.tong_con_lai)),
        thanh(duLieu.ty_le_tong_da_dung_phan_tram, vuotTong),
        laKyNay && duLieu.so_ngay_con_lai !== undefined && duLieu.so_ngay_con_lai !== null
          ? h('span', { class: 'chu-phu' }, `${duLieu.so_ngay_con_lai} ngày tới kỳ lương`) : null,
        laKyNay && duLieu.trung_binh_moi_ngay_con_lai !== undefined
          && duLieu.trung_binh_moi_ngay_con_lai !== null
          ? h('span', { class: 'chu-phu', title: tienDu(duLieu.trung_binh_moi_ngay_con_lai) },
            `khoảng ${tien(duLieu.trung_binh_moi_ngay_con_lai)} mỗi ngày`) : null),
      h('div', { class: 'ds-hai-cot-chi' },
        h('section', { class: gon ? 'ds-luoi-hu-gon' : 'ds-luoi-hu' },
          huHien.map((x) => theHu(x, gon)),
          conLai ? h('button', {
            class: gon ? 'ds-hang-hu ds-nut-moi-hu' : 'the ds-the-hu ds-nut-moi-hu',
            type: 'button', 'data-bam': 'moi-hu', onclick: moMoiHu,
          }, `Xem tất cả ${dsHu.length} hũ`) : null),
        h('aside', { class: 'the ds-gan-day' },
          h('div', { class: 'ds-dau-gan-day' },
            h('h2', {}, 'Khoản gần đây'),
            h('button', {
              class: 'nut', type: 'button', 'data-bam': 'so-ky',
              onclick: () => moSoKy(ctx),
            }, 'Xem hết')),
          loiLichSu
            ? baoLoi(loiLichSu, async () => { await napDuLieu(); veLai(); })
            : ganDay.length
              ? h('div', { class: 'ds-ds-khoan' }, ganDay.map((g) => h('button', {
                class: 'ds-hang-khoan ds-hang-khoan-nut', type: 'button',
                'data-khoan': chuSach(g.id),
                onclick: () => moSuaKhoan(ctx, { ...g, loai: 'chi' }, async () => {
                  await napDuLieu(); veLai();
                }),
              },
                h('span', { class: 'ds-chu-khoan' },
                  h('span', {}, g.ghi_chu || 'Khoản chi'),
                  h('span', { class: 'chu-phu' },
                    [chuSach(g.hu), lucChu(g.thoi_gian)].filter(Boolean).join(' · '))),
                h('strong', { title: tienDu(g.so_tien) }, tien(g.so_tien)))))
              : h('p', { class: 'chu-phu' }, 'Kỳ này chưa có khoản nào.'))),
      hangGhiNhanh(dsHu)));
  }

  async function khoiTao() {
    cho.replaceChildren(h('p', { class: 'chu-phu' }, 'Đang tải chi tiêu…'));
    try {
      ({ congCu } = await napDoiSong());
      if (!conSong()) return;
      doc = tim(congCu, 'xem_ngan_sach');
      ghi = tim(congCu, 'ghi_chi');
      if (doc) await napDuLieu();
      if (conSong()) veLai();
    } catch (e) {
      if (conSong()) cho.replaceChildren(baoLoi(e, khoiTao));
    }
  }
  await khoiTao();
  return () => {
    song = false;
    luotDoc += 1;
    window.matchMedia('(max-width: 767px)').removeEventListener('change', khiDoiCo);
    for (const p of [...dsPopup]) p.dong();
    dsPopup.clear();
  };
}
