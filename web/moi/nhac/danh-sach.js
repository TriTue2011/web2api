// Tab Danh sách: lưới thẻ playlist, popup bài, tạo mới (trống hoặc nhập liên kết).
import { h, bieuTuong, popup, hoi, toast, baoLoi, trong } from '../bo-phan.js';
import {
  napNhac, khoiChuaCai, coHanh, guiLenh, baoLoiLenh, bia, gio, thoiLuongChu,
  maNgan, loaDaChonNho, nhoLoaDaChon, menuBaCham, matTin,
} from './chung.js';

const K = window.Khung;
const KHOA_LOC = 'nhac-danh-sach';

export async function ve(cho, nguCanh) {
  let song = true;
  const conSong = () => song && !(nguCanh.tinHieuHuy && nguCanh.tinHieuHuy.huy);
  let loa = [];
  let xem = null;
  let dieuKhien = null;
  let danhSach = [];
  const dsPopup = new Set();
  const theoPopup = (p) => {
    if (!p) return p;
    dsPopup.add(p);
    p.phanTu.addEventListener('close', () => dsPopup.delete(p));
    return p;
  };
  let tim = nguCanh.docLoc(KHOA_LOC)?.tim || '';

  const oTim = h('input', {
    type: 'search', placeholder: 'Tìm danh sách', 'aria-label': 'Tìm danh sách',
    value: tim,
  });
  const nutMoi = h('button', { class: 'nut nut-chinh', type: 'button', 'data-bam': 'danh-sach-moi' },
    bieuTuong('them', 18), 'Danh sách mới');
  const vungThan = h('div', {});
  cho.replaceChildren(h('div', { class: 'nl-danh-sach' },
    h('div', { class: 'nl-hang-tren' }, oTim, nutMoi), vungThan));
  nguCanh.datNutPhu(h('span', {}));

  async function napDanhSach() {
    if (!xem || !coHanh(xem, 'danh_sach_playlist')) { danhSach = []; return; }
    const j = await guiLenh(xem, 'danh_sach_playlist', undefined, undefined, conSong);
    danhSach = Array.isArray(j?.danh_sach) ? j.danh_sach : [];
  }

  async function phatThang(pl) {
    if (!conSong()) return;
    if (!dieuKhien || !coHanh(dieuKhien, 'phat_playlist')) return;
    const ma = loaDaChonNho().find((m) => loa.some((t) => maNgan(t.id) === m && !matTin(t)));
    if (!ma) { moDanhSach(pl); return; }
    try {
      await guiLenh(dieuKhien, 'phat_playlist', { playlist_id: pl.id, thiet_bi: [ma] }, undefined, conSong);
      toast('Đang phát.');
    } catch (e) { baoLoiLenh(e); }
  }

  function moDanhSach(pl) {
    if (!conSong()) return;
    const dsLoa = loa.filter((t) => !matTin(t));
    const oLoa = h('select', { 'aria-label': 'Nơi phát' },
      dsLoa.map((t) => h('option', { value: maNgan(t.id) }, t.ten || maNgan(t.id))));
    const daChon = loaDaChonNho().find((ma) => dsLoa.some((t) => maNgan(t.id) === ma));
    if (daChon) oLoa.value = daChon;
    const phat = async (chiSo, tron) => {
      if (!conSong()) return;
      if (!dieuKhien || !coHanh(dieuKhien, 'phat_playlist')) return;
      if (!oLoa.value) { toast('Chưa có loa nào để phát.'); return; }
      try {
        await guiLenh(dieuKhien, 'phat_playlist', {
          playlist_id: pl.id, thiet_bi: [oLoa.value],
          ...(chiSo !== undefined ? { chi_so: chiSo } : {}),
          ...(tron ? { tron: true } : {}),
        }, undefined, conSong);
        nhoLoaDaChon([oLoa.value]);
        toast('Đang phát.');
        p.dong();
      } catch (e) { baoLoiLenh(e); }
    };
    const coPhat = !!(dieuKhien && coHanh(dieuKhien, 'phat_playlist'));
    const hangBai = (bai, i) => {
      const ruot = [
        bia(bai.title),
        h('span', { class: 'nl-chu-bai' },
          h('span', { class: 'nl-ten-bai' }, bai.title || ''),
          h('span', { class: 'chu-phu nl-phu-bai' },
            [bai.channel, bai.duration ? gio(bai.duration) : ''].filter(Boolean).join(' · '))),
      ];
      return coPhat
        ? h('button', {
          class: 'nl-hang-bai nl-nut-bai-pl', type: 'button',
          onclick: () => phat(i, false),
        }, ruot)
        : h('div', { class: 'nl-hang-bai' }, ruot);
    };
    const than = h('div', { class: 'nl-popup-danh-sach' },
      (pl.items || []).length
        ? h('div', { class: 'nl-ds-bai-pl' }, (pl.items || []).map(hangBai))
        : trong('Danh sách này chưa có bài nào.'));
    const p = theoPopup(popup({
      ten: pl.name || 'Danh sách', than, rong: 720,
      chan: [
        h('label', { class: 'o-xo' }, h('span', { class: 'nhan-xo' }, 'Nơi phát'), oLoa),
        coPhat
          ? h('button', { class: 'nut', type: 'button', onclick: () => phat(undefined, true) }, 'Trộn bài')
          : null,
        coPhat
          ? h('button', {
            class: 'nut nut-chinh', type: 'button', 'data-bam': 'phat-danh-sach',
            onclick: () => phat(undefined, false),
          }, 'Phát') : null,
      ].filter(Boolean),
    }));
    p.phanTu.classList.add('nl-popup-pl');
    // Nút đóng/quay lại do khung chung lo ở mọi khổ màn; trang không tự gỡ.
  }

  function veThan() {
    if (!conSong()) return;
    const timBoDau = K.boDau(tim).toLowerCase();
    const loc = danhSach.filter((pl) => !timBoDau
      || K.boDau(pl.name || '').toLowerCase().includes(timBoDau));
    if (!loc.length) {
      vungThan.replaceChildren(trong(danhSach.length
        ? 'Không thấy danh sách nào khớp.'
        : xem && !coHanh(xem, 'danh_sach_playlist')
          ? 'Chưa có trên bản này: chưa đọc được danh sách nhạc.'
          : 'Chưa có danh sách nào. Anh bấm Danh sách mới nhé.'));
      return;
    }
    vungThan.replaceChildren(h('div', { class: 'nl-luoi-danh-sach' },
      loc.map((pl) => {
        const tongGiay = (pl.items || []).reduce((s, b) => s + (Number(b.duration) || 0), 0);
        return h('div', {
          class: 'the nl-the-danh-sach', 'data-danh-sach': pl.id,
          role: 'button', tabindex: 0, 'aria-label': `Mở ${pl.name || 'danh sách'}`,
          onclick: () => moDanhSach(pl),
          onkeydown: (e) => {
            if (e.target !== e.currentTarget) return;
            if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); moDanhSach(pl); }
          },
        },
        bia(pl.name, true),
        h('div', { class: 'nl-chu-danh-sach' },
          h('div', { class: 'nl-ten-danh-sach' }, pl.name || 'Danh sách'),
          h('div', { class: 'chu-phu' },
            [`${(pl.items || []).length} bài`, thoiLuongChu(tongGiay)].filter(Boolean).join(', '))),
        h('button', {
          class: 'nut nut-icon', type: 'button', 'aria-label': 'Thêm lựa chọn',
          onclick: (e) => {
            e.stopPropagation();
            theoPopup(menuBaCham(pl.name || 'Danh sách', [
              dieuKhien && coHanh(dieuKhien, 'xoa_playlist') ? {
                chu: 'Xoá danh sách', nguyHiem: true,
                lam: async () => {
                  if (!conSong()) return;
                  if (!(await hoi({
                    ten: 'Xoá danh sách', chu: `Xoá danh sách «${pl.name || ''}»?`,
                    nut: 'Xoá', nguyHiem: true,
                  }))) return;
                  if (!conSong()) return;
                  try {
                    await guiLenh(dieuKhien, 'xoa_playlist', { playlist_id: pl.id }, undefined, conSong);
                    await napDanhSach(); veThan();
                  } catch (e2) { baoLoiLenh(e2); }
                },
              } : null,
            ]));
          },
        }, bieuTuong('ba-cham')),
        dieuKhien && coHanh(dieuKhien, 'phat_playlist')
          ? h('button', {
            class: 'nut nut-chinh nl-nut-phat-tron', type: 'button',
            'aria-label': `Phát ${pl.name || ''}`,
            onclick: (e) => { e.stopPropagation(); phatThang(pl); },
          }, bieuTuong('phat')) : null);
      })));
  }

  function moTaoMoi() {
    if (!conSong()) return;
    const oTen = h('input', { type: 'text', placeholder: 'Tên danh sách', 'aria-label': 'Tên danh sách' });
    const oLienKet = h('textarea', {
      rows: 3, placeholder: 'Dán liên kết playlist hay mã chia sẻ', 'aria-label': 'Liên kết playlist',
    });
    const loi = h('p', { class: 'chu-loi', role: 'alert' });
    let dangGui = false;
    const xong = async (lam) => {
      if (dangGui || !conSong()) return;
      dangGui = true;
      for (const nut of than.querySelectorAll('button')) nut.disabled = true;
      try {
        await lam();
        p.dong();
        await napDanhSach(); veThan();
      } catch (e) {
        dangGui = false;
        for (const nut of than.querySelectorAll('button')) nut.disabled = false;
        if (!(e && e.code === 'da-huy')) loi.textContent = (e && e.message) || 'Không tạo được danh sách.';
      }
    };
    const than = h('div', { class: 'nl-tao-danh-sach' },
      h('label', { class: 'nhan-o' }, 'Tên danh sách'), oTen,
      dieuKhien && coHanh(dieuKhien, 'tao_playlist')
        ? h('button', {
          class: 'nut nut-chinh', type: 'button', 'data-bam': 'tao-trong',
          onclick: () => {
            if (!oTen.value.trim()) { loi.textContent = 'Anh đặt tên cho danh sách đã nhé.'; return; }
            xong(() => guiLenh(dieuKhien, 'tao_playlist', { ten: oTen.value.trim() }, undefined, conSong));
          },
        }, 'Tạo trống') : null,
      dieuKhien && coHanh(dieuKhien, 'nhap_playlist')
        ? h('div', { class: 'nl-nhap-danh-sach' },
          h('label', { class: 'nhan-o' }, 'Hoặc dán liên kết playlist hay mã chia sẻ'),
          oLienKet,
          h('button', {
            class: 'nut', type: 'button', 'data-bam': 'nhap-danh-sach',
            onclick: () => {
              if (!oLienKet.value.trim()) { loi.textContent = 'Anh dán liên kết vào đã nhé.'; return; }
              xong(() => guiLenh(dieuKhien, 'nhap_playlist', {
                text: oLienKet.value.trim(),
                ...(oTen.value.trim() ? { ten: oTen.value.trim() } : {}),
              }, undefined, conSong));
            },
          }, 'Nhập danh sách')) : null,
      loi);
    const p = theoPopup(popup({ ten: 'Danh sách mới', than }));
  }
  nutMoi.addEventListener('click', moTaoMoi);
  oTim.addEventListener('input', () => {
    tim = oTim.value;
    nguCanh.luuLoc(KHOA_LOC, { tim });
    veThan();
  });

  async function khoiTao() {
    cho.replaceChildren(h('div', { class: 'nl-danh-sach' },
      h('div', { class: 'nl-hang-tren' }, oTim, nutMoi), vungThan));
    nguCanh.datNutPhu(h('span', {}));
    vungThan.replaceChildren(h('p', { class: 'chu-phu' }, 'Đang tải danh sách…'));
    try {
      ({ loa, xem, dieuKhien } = await napNhac());
      if (!conSong()) return;
      if (xem && dieuKhien) await napDanhSach();
    } catch (e) {
      if (conSong()) cho.replaceChildren(baoLoi(e, khoiTao));
      return;
    }
    if (!conSong()) return;
    if (!xem || !dieuKhien) {
      cho.replaceChildren(khoiChuaCai());
      return;
    }
    veThan();
  }
  await khoiTao();
  return () => {
    song = false;
    for (const p of [...dsPopup]) p.dong();
    dsPopup.clear();
  };
}
