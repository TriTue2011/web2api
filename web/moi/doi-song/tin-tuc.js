// Tab Tin tức và thời tiết: dải bốn ô gọn, danh sách tin, popup chi tiết.
import { h, bieuTuong, popup, bangPhai, trong, baoLoi, oXo } from '../bo-phan.js';
import {
  napDoiSong, tim, timDu, goi, baoLoiNho, thamSoEnum, lucChu, soChu,
} from './chung.js';
import { nguoiHienTai } from '../tong-quan/chung.js';
import { moThoiTiet, bieuThoiTiet, laChuaDatNoiXem } from './thoi-tiet.js';

const K = window.Khung;
// Nhớ riêng từng khối: giờ đọc và chuyên mục của tin. Khối lỗi hay
// chưa đọc xong không vào bộ nhớ, nên quay lại tab sẽ đọc lại.
// Chuyên mục người dùng vừa chọn nhớ riêng, không lấy theo bản nhớ
// thành công của chuyên mục trước: chọn B mà B lỗi thì mở lại vẫn
// ở B và đọc lại B, không tự trở về A.
let dem = {};
let demChuyenMuc = null;

const moBoc = (j) => (j && typeof j === 'object' && j.ket_qua && typeof j.ket_qua === 'object'
  ? j.ket_qua : j);

const so = (v) => (v === null || v === undefined || v === '' ? null : Number(v));
const chuSo = (v) => {
  const n = so(v);
  return n === null || !Number.isFinite(n) ? '' : soChu(Math.round(n));
};
const chuGiaVang = (v) => {
  const n = so(v);
  if (n === null || !Number.isFinite(n)) return '';
  const trieu = Math.abs(n) >= 1000000 ? n / 1000000 : n;
  const s = (Math.round(trieu * 10) / 10).toFixed(1).replace('.', ',');
  return `${s.endsWith(',0') ? s.slice(0, -2) : s} triệu`;
};
const chuGiaBang = (v) => {
  const n = so(v);
  if (n === null || !Number.isFinite(n)) return '';
  if (Math.abs(n) >= 1000000) return soChu(Math.round(n));
  const s = (Math.round(n * 10) / 10).toFixed(1).replace('.', ',');
  return s.endsWith(',0') ? s.slice(0, -2) : s;
};
function chuTangGiam(hienTai, lanTruoc) {
  const a = so(hienTai), b = so(lanTruoc);
  if (a === null || b === null || !Number.isFinite(a) || !Number.isFinite(b)) return '';
  const chenh = Math.abs(b) < Math.abs(a) / 2 ? b : a - b;
  if (!chenh) return 'Không đổi';
  const donVi = Math.abs(a) < 1000 ? ' triệu' : ' đ';
  const s = Math.abs(a) < 1000
    ? (Math.round(Math.abs(chenh) * 10) / 10).toFixed(1).replace('.', ',').replace(/,0$/, '')
    : soChu(Math.abs(Math.round(chenh)));
  return `${chenh > 0 ? '▲' : '▼'} ${s}${donVi}`;
}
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
  let nguon = {};
  let khoi = {
    thoiTiet: { duLieu: null, loi: null },
    vang: { duLieu: null, loi: null },
    xang: { duLieu: null, loi: null },
    doLa: { duLieu: null, loi: null },
    tin: { duLieu: null, loi: null },
  };
  let chuyenMuc = demChuyenMuc ?? dem.tin?.chuyenMuc ?? '';
  const luotKhoi = {};

  const coKhoiNao = () => Object.values(nguon).some(Boolean);
  const quanTri = nguoiHienTai(nguCanh).quanTri;

  async function docKhoi(ten) {
    const tb = nguon[ten];
    if (!tb) return;
    const luot = (luotKhoi[ten] = (luotKhoi[ten] || 0) + 1);
    const mucLucBatDau = chuyenMuc;
    if (ten === 'tin') demChuyenMuc = mucLucBatDau;
    let duLieu = null;
    try {
      let j;
      if (ten === 'thoiTiet') {
        j = moBoc(await goi(tb, 'xem', { so_ngay: 7, so_lieu: true }, conSong));
        if (laChuaDatNoiXem(j)) throw new Error('Chưa biết xem thời tiết ở đâu.');
        const d = j?.du_lieu || j;
        duLieu = d && (d.bay_gio || Array.isArray(d.ngay)) ? d : null;
      } else if (ten === 'vang') {
        j = moBoc(await goi(tb, 'vang', { so_lieu: true }, conSong));
        duLieu = Array.isArray(j?.hang) ? j : null;
      } else if (ten === 'xang') {
        j = moBoc(await goi(tb, 'xang_dau', { so_lieu: true }, conSong));
        duLieu = Array.isArray(j?.xang) ? j : null;
      } else if (ten === 'doLa') {
        j = moBoc(await goi(tb, 'ty_gia', {}, conSong));
        duLieu = Array.isArray(j?.ty_gia) ? j : null;
      } else if (ten === 'tin') {
        j = moBoc(await goi(tb, 'tin_moi',
          { so: 10, so_lieu: true, ...(mucLucBatDau ? { muc: mucLucBatDau } : {}) }, conSong));
        duLieu = Array.isArray(j?.bai) ? j : null;
      }
      if (luot !== luotKhoi[ten] || (ten === 'tin' && mucLucBatDau !== chuyenMuc)) return;
      khoi[ten].duLieu = duLieu;
      khoi[ten].loi = null;
      if (duLieu) {
        dem[ten] = {
          luc: Date.now(),
          duLieu: JSON.parse(JSON.stringify(duLieu)),
          ...(ten === 'tin' ? { chuyenMuc: mucLucBatDau } : {}),
        };
      } else delete dem[ten];
    } catch (e) {
      if (e && e.code === 'da-huy') throw e;
      if (luot !== luotKhoi[ten] || (ten === 'tin' && mucLucBatDau !== chuyenMuc)) return;
      khoi[ten].loi = e;
      // Bản nhớ của chuyên mục khác không được thay cho chuyên mục
      // đang lỗi: bỏ nó đi để lần mở sau đọc lại đúng chuyên mục này.
      if (!khoi[ten].duLieu
        || (ten === 'tin' && (dem.tin?.chuyenMuc || '') !== mucLucBatDau)) {
        delete dem[ten];
      }
    }
    if (conSong()) veLai();
  }

  function oGia(ten, nhan, gia, tangGiam, khiBam, bieu) {
    const loi = khoi[ten].loi;
    const chuaDatNoiXem = ten === 'thoiTiet' && loi && laChuaDatNoiXem(loi);
    return h('div', { class: 'ds-o-dai' },
      h('button', {
        class: 'ds-nut-o-dai', type: 'button',
        ...(ten === 'thoiTiet' ? { 'data-thoi-tiet': '' } : { 'data-gia': ten === 'doLa' ? 'do-la' : ten }),
        onclick: khiBam,
      },
      bieu ? bieuTuong(bieu, 26) : null,
      h('span', { class: 'ds-chu-o-dai' },
        h('span', { class: 'ds-nhan-o-dai' }, chuaDatNoiXem ? 'Thời tiết' : nhan),
        h('span', { class: 'ds-gia-o-dai' },
          chuaDatNoiXem
            ? (quanTri ? 'Bấm để đặt địa điểm' : 'Chưa đặt địa điểm')
            : loi ? 'Chưa đọc được' : gia || 'Chưa có số'),
        tangGiam ? h('span', { class: 'chu-phu ds-tang-giam' }, tangGiam) : null),
      h('span', { class: 'ds-mui-ten-xo', 'aria-hidden': 'true' }, '▾')),
      loi && !chuaDatNoiXem ? h('button', {
        class: 'nut ds-nut-thu-lai', type: 'button',
        onclick: () => docKhoi(ten).catch(baoLoiNho),
      }, 'Thử lại') : null);
  }

  // Thẻ thời tiết luôn bấm mở được popup, kể cả chưa đặt nơi hay đọc
  // lỗi: phần đặt địa điểm nằm ngay trong popup đó.
  function moPopupThoiTiet() {
    theoPopup(moThoiTiet({
      tb: nguon.thoiTiet,
      duLieu: khoi.thoiTiet.duLieu,
      loi: khoi.thoiTiet.loi,
      quanTri,
      khiDoi: (moi) => {
        khoi.thoiTiet = { duLieu: moi, loi: null };
        dem.thoiTiet = {
          luc: Date.now(),
          duLieu: JSON.parse(JSON.stringify(moi)),
        };
        veLai();
      },
      conSong,
    }));
  }

  function moVang() {
    const d = khoi.vang.duLieu;
    if (!d) return;
    let hangChon = '';
    let donVi = 'luong';
    let moLoai = '';
    const than = h('div', { class: 'ds-bang-gia' });
    const gia = (v) => {
      const n = so(v);
      if (n === null) return '';
      return chuGiaBang(donVi === 'chi' ? n / 10 : n);
    };
    const veBang = (chonLai) => {
      const ds = d.hang.filter((x) => !hangChon || x.ma === hangChon);
      than.replaceChildren(
        h('div', { class: 'ds-hang-loc-gia' },
          oXo({
            nhan: 'Hãng', gt: hangChon,
            muc: [{ gt: '', chu: 'Mọi hãng' }, ...d.hang.map((x) => ({ gt: x.ma, chu: x.ten || x.ma }))],
            doi: (v) => { hangChon = v; veBang(); },
          }),
          oXo({
            nhan: 'Đơn vị', gt: donVi,
            muc: [{ gt: 'luong', chu: 'Theo lượng' }, { gt: 'chi', chu: 'Theo chỉ' }],
            doi: (v) => { donVi = v; veBang(); },
          })),
        h('table', { class: 'ds-bang' },
          h('thead', {}, h('tr', {},
            h('th', {}, 'Hãng'), h('th', {}, 'Mua vào'), h('th', {}, 'Bán ra'), h('th', {}, 'So hôm qua'))),
          h('tbody', {}, ds.flatMap((x) => [
            h('tr', {},
              h('td', {}, h('button', {
                class: 'ds-nut-hang-vang', type: 'button', 'data-hang-vang': x.ma,
                'aria-expanded': String(moLoai === x.ma),
                onclick: () => {
                  moLoai = moLoai === x.ma ? '' : x.ma;
                  veBang(`[data-hang-vang="${CSS.escape(String(x.ma))}"]`);
                },
              }, x.ten || x.ma)),
              h('td', {}, gia(x.mua)),
              h('td', {}, x.ban === null || x.ban === undefined ? 'Chỉ mua vào' : gia(x.ban)),
              h('td', {}, chuTangGiam(x.ban, x.hom_qua))),
            ...(moLoai === x.ma ? (x.loai || []).map((l) => h('tr', { class: 'ds-hang-loai-vang' },
              h('td', {}, l.ten || ''), h('td', {}, gia(l.mua)),
              h('td', {}, l.ban === null || l.ban === undefined ? 'Chỉ mua vào' : gia(l.ban)),
              h('td', {}, ''))) : []),
          ]))),
        h('p', { class: 'chu-phu' },
          [d.hang[0]?.nguon, d.hang[0]?.luc ? lucChu(d.hang[0].luc) : ''].filter(Boolean).join(' · ')),
        Array.isArray(d.khong_lay_duoc) && d.khong_lay_duoc.length
          ? h('p', { class: 'chu-phu' },
            `Chưa lấy được giá của: ${d.khong_lay_duoc.map((x) => x.ten || x.ma || x).join(', ')}`)
          : null);
      if (chonLai) requestAnimationFrame(() => than.querySelector(chonLai)?.focus());
    };
    veBang();
    theoPopup(popup({ ten: 'Giá vàng', than, rong: 760 }));
  }

  function moXang() {
    const d = khoi.xang.duLieu;
    if (!d) return;
    const lucCapNhat = d.luc_cap_nhat ? lucChu(d.luc_cap_nhat) : '';
    theoPopup(popup({
      ten: 'Giá xăng dầu', rong: 760,
      than: h('div', { class: 'ds-bang-gia' },
        h('table', { class: 'ds-bang' },
          h('thead', {}, h('tr', {},
            h('th', {}, 'Loại'), h('th', {}, 'Vùng 1'), h('th', {}, 'Vùng 2'), h('th', {}, 'So kỳ trước'))),
          h('tbody', {}, d.xang.map((x) => h('tr', { 'data-loai-xang': x.ten || '' },
            h('td', {}, x.ten || ''), h('td', {}, chuSo(x.vung1)),
            h('td', {}, chuSo(x.vung2)), h('td', {}, chuTangGiam(x.vung1, x.ky_truoc)))))),
        d.luc_cap_nhat ? h('p', { class: 'chu-phu' },
          lucCapNhat ? `Cập nhật ${lucCapNhat}` : String(d.luc_cap_nhat)) : null),
    }));
  }

  function moDoLa() {
    const d = khoi.doLa.duLieu;
    if (!d) return;
    theoPopup(popup({
      ten: 'Tỷ giá', rong: 760,
      than: h('div', { class: 'ds-bang-gia' },
        h('table', { class: 'ds-bang' },
          h('thead', {}, h('tr', {},
            h('th', {}, 'Đồng tiền'), h('th', {}, 'Mua vào'),
            h('th', {}, 'Chuyển khoản'), h('th', {}, 'Bán ra'))),
          h('tbody', {}, d.ty_gia.map((x) => h('tr', {},
            h('td', {}, [x.ma, x.ten].filter(Boolean).join(' · ')),
            h('td', {}, chuSo(x.mua)), h('td', {}, chuSo(x.chuyen_khoan)),
            h('td', {}, chuSo(x.ban))))))),
    }));
  }

  function moTin(bai) {
    if (!conSong()) return;
    const diaChi = bai.dia_chi ? K.lienKetAnToan(bai.dia_chi) : null;
    theoPopup(bangPhai({
      ten: 'Tin tức',
      than: h('article', { class: 'ds-bai-tin' },
        h('h2', {}, bai.tieu_de || ''),
        h('p', { class: 'chu-phu' }, [bai.nguon, bai.luc ? lucChu(bai.luc) : ''].filter(Boolean).join(' · ')),
        bai.tom_tat ? h('p', {}, bai.tom_tat) : null,
        diaChi ? h('a', {
          class: 'nut nut-chinh', href: diaChi, target: '_blank', rel: 'noopener noreferrer',
        }, 'Đọc bài gốc') : null),
    }));
  }

  function veLai() {
    if (!conSong()) return;
    if (!coKhoiNao()) {
      cho.replaceChildren(trong('Chưa có trên bản này', null, 'doi-song'));
      return;
    }
    const oDai = [];
    if (nguon.thoiTiet) {
      const d = khoi.thoiTiet.duLieu;
      const homNayTt = d?.ngay?.[0];
      const nhietBayGio = d?.bay_gio?.nhiet != null ? `${Math.round(d.bay_gio.nhiet)}°` : '';
      const gia = homNayTt
        ? [nhietBayGio,
           (homNayTt.thap != null && homNayTt.cao != null
             ? `Hôm nay ${Math.round(homNayTt.thap)}° tới ${Math.round(homNayTt.cao)}°` : 'Hôm nay')
           + (homNayTt.mua != null ? `, mưa ${Math.round(homNayTt.mua)}%` : '')]
            .filter(Boolean).join(' · ')
        : nhietBayGio;
      oDai.push(oGia('thoiTiet', d?.bay_gio?.chu || 'Thời tiết', gia, '',
        moPopupThoiTiet, bieuThoiTiet(d?.bay_gio?.ma ?? homNayTt?.ma)));
    }
    if (nguon.vang) {
      const hangVang = khoi.vang.duLieu?.hang || [];
      const sjcThat = hangVang.find((x) =>
        String(x.ma || '').toUpperCase().includes('SJC')
        || String(x.ten || '').toUpperCase().includes('SJC'));
      const hangChonVang = sjcThat || hangVang[0];
      const tenHangVang = hangChonVang?.ten || hangChonVang?.ma;
      const nhanVang = sjcThat ? 'Vàng SJC' : tenHangVang ? `Vàng ${tenHangVang}` : 'Vàng';
      oDai.push(oGia('vang', nhanVang, hangChonVang?.ban !== undefined && hangChonVang?.ban !== null
        ? chuGiaVang(hangChonVang.ban) : '',
      hangChonVang ? chuTangGiam(hangChonVang.ban, hangChonVang.hom_qua) : '', moVang, 'doi-song'));
    }
    if (nguon.xang) {
      const ron = khoi.xang.duLieu?.xang?.find((x) => String(x.ten || '').includes('95'))
        || khoi.xang.duLieu?.xang?.[0];
      oDai.push(oGia('xang', ron?.ten || 'Xăng RON 95', ron?.vung1 !== undefined
        ? `${chuSo(ron.vung1)} đ` : '', ron ? chuTangGiam(ron.vung1, ron.ky_truoc) : '', moXang, 'dien'));
    }
    if (nguon.doLa) {
      const usd = khoi.doLa.duLieu?.ty_gia?.find((x) => String(x.ma || '').toUpperCase() === 'USD')
        || khoi.doLa.duLieu?.ty_gia?.[0];
      oDai.push(oGia('doLa', 'Đô la', usd?.ban !== undefined ? `${chuSo(usd.ban)} đ` : '',
        '', moDoLa, 'tep'));
    }

    let phanTin = null;
    if (nguon.tin) {
      const enumMuc = thamSoEnum(nguon.tin, 'tin_moi', 'muc');
      const cacMuc = khoi.tin.duLieu?.cac_muc;
      const mucTuMayChu = (Array.isArray(cacMuc) ? cacMuc : [])
        .filter((x) => x && typeof x === 'object' && x.ma !== null && x.ma !== undefined && x.ma !== '')
        .map((x) => ({ gt: x.ma, chu: x.ten || String(x.ma) }));
      const muc = mucTuMayChu.length ? mucTuMayChu : enumMuc.map((x) => (typeof x === 'object'
        ? { gt: x.gt ?? x.ma ?? x.value ?? '', chu: x.chu ?? x.ten ?? x.nhan ?? String(x.gt ?? x.ma ?? '') }
        : { gt: x, chu: String(x) }));
      const bai = khoi.tin.duLieu?.bai || [];
      phanTin = h('section', { class: 'ds-tin' },
        h('div', { class: 'ds-dau-tin' },
          h('h2', {}, 'Tin mới'),
          muc.length ? oXo({
            nhan: 'Chuyên mục', gt: chuyenMuc,
            muc: [{ gt: '', chu: 'Mọi chuyên mục' }, ...muc],
            doi: (v) => {
              chuyenMuc = v; demChuyenMuc = v;
              docKhoi('tin').catch(baoLoiNho);
            },
          }) : null),
        khoi.tin.loi
          ? baoLoi(khoi.tin.loi, () => docKhoi('tin').catch(baoLoiNho))
          : bai.length
            ? h('div', { class: 'ds-ds-tin' }, bai.map((b) => h('button', {
              class: 'ds-hang-tin', type: 'button', 'data-tin': b.ma,
              onclick: () => moTin(b),
            },
            h('span', { class: 'ds-chu-tin' },
              h('span', { class: 'ds-tieu-de-tin' }, b.tieu_de || ''),
              h('span', { class: 'chu-phu' },
                [b.nguon, b.luc ? lucChu(b.luc) : ''].filter(Boolean).join(' · ')),
              b.tom_tat ? h('span', { class: 'ds-tom-tat-tin' }, b.tom_tat) : null))))
            : trong('Chưa có tin nào.', null, 'doi-song'));
    }

    cho.replaceChildren(h('div', { class: 'ds-tin-tuc' },
      oDai.length ? h('section', { class: 'the ds-dai-gia' }, oDai) : null,
      phanTin));
  }

  async function khoiTao() {
    cho.replaceChildren(h('p', { class: 'chu-phu' }, 'Đang tải tin tức…'));
    try {
      ({ congCu } = await napDoiSong());
      if (!conSong()) return;
      nguon = {
        thoiTiet: timDu(congCu, ['canh_bao', 'xem']),
        vang: tim(congCu, 'vang'),
        xang: tim(congCu, 'xang_dau'),
        doLa: tim(congCu, 'ty_gia'),
        tin: tim(congCu, 'tin_moi'),
      };
      const canDoc = [];
      for (const ten of Object.keys(nguon)) {
        if (!nguon[ten]) continue;
        const nho = dem[ten];
        const conMoi = nho && nho.duLieu && Date.now() - nho.luc < 10 * 60 * 1000
          && (ten !== 'tin' || (nho.chuyenMuc || '') === chuyenMuc);
        if (conMoi) khoi[ten] = { duLieu: JSON.parse(JSON.stringify(nho.duLieu)), loi: null };
        else canDoc.push(ten);
      }
      veLai();
      await Promise.all(canDoc.map((t) => docKhoi(t).catch(() => {})));
    } catch (e) {
      if (conSong()) cho.replaceChildren(baoLoi(e, khoiTao));
    }
  }
  await khoiTao();
  return () => {
    song = false;
    for (const ten of Object.keys(luotKhoi)) luotKhoi[ten] += 1;
    for (const p of [...dsPopup]) p.dong();
    dsPopup.clear();
  };
}
