// Tab Loa: lưới thẻ loa, popup loa với vòng tiếng 260px và hình loa có sẵn.
import { h, bieuTuong, popup, toast, baoLoi, trong } from '../bo-phan.js';
import { hinhLoa, CAC_HINH, chonHinh } from '../hinh-loa.js';
import { loaiHinh } from '../nha/chung.js';
import {
  napNhac, coHanh, guiLenh, baoLoiLenh, maNgan, matTin, mucHien, thanhTieng,
  datTiengLoa,
} from './chung.js';

const kep = (v, min, max) => Math.min(max, Math.max(min, v));
const mucCuTatHet = new Map();
let daTatHet = false;
let dangTatHet = false;

export async function ve(cho, nguCanh) {
  let song = true;
  const conSong = () => song && !(nguCanh.tinHieuHuy && nguCanh.tinHieuHuy.huy);
  let loa = [];
  let xem = null;
  let dieuKhien = null;
  let phienDs = [];
  let henNap = null;
  let luotNap = 0;
  let dangNapDinhKy = false;
  let capNhatPopup = null;
  let popupHienHanh = null;
  // Popup đang mở đăng ký cách đồng bộ khi đổi loa thất bại, để lỗi
  // của lệnh do popup cũ gửi vẫn sửa được ô tích ở popup mới cùng phiên.
  let dongBoDoiLoaPopup = null;
  // Popup đang mở đăng ký cách đồng bộ ô tích sau mỗi lần đọc phiên
  // thành công, để trạng thái thật của máy chủ thắng lựa chọn cũ.
  let dongBoPopupSauNap = null;
  // Hàng đợi đổi loa sống ở cấp tab, không thuộc popup: đóng popup
  // (vẫn ở tab Loa) không được làm mất lựa chọn cuối đang chờ gửi.
  // Mỗi phiên giữ danh sách mới nhất; vòng gửi chạy tới khi danh sách
  // đã gửi trùng danh sách mới nhất. Chỉ rời tab mới huỷ, qua conSong().
  // Lệnh thành công mà đọc lại phiên hỏng: giữ tập vừa gửi trong
  // choXacNhan làm cơ sở cho lần tích tiếp theo, tới khi đọc phiên
  // thành công mới bỏ và đồng bộ theo máy chủ. Không lấy phiên cũ
  // (trước lệnh) làm cơ sở, kẻo loa vừa bỏ tích phát trở lại.
  const doiLoaTheoPhien = new Map();
  const dsPopup = new Set();
  const theoPopup = (p) => {
    if (!p) return p;
    dsPopup.add(p);
    p.phanTu.addEventListener('close', () => dsPopup.delete(p));
    return p;
  };
  // Hộp xác nhận thuộc tab: rời tab thì đóng với kết quả huỷ.
  function hoiTheo({ ten, chu, nut, nguyHiem }) {
    return new Promise((xong) => {
      let daTra = false;
      const tra = (v) => { if (!daTra) { daTra = true; p.dong(); xong(!!v); } };
      const p = theoPopup(popup({
        ten: ten || 'Xác nhận', rong: 460,
        than: h('div', { class: 'hoi-noi-dung' }, chu || ''),
        chan: [
          h('button', { class: 'nut', type: 'button', 'data-bam': 'huy', onclick: () => tra(false) }, 'Huỷ'),
          h('button', {
            class: nguyHiem ? 'nut nut-nguy-dam' : 'nut nut-chinh',
            type: 'button', 'data-bam': 'xac-nhan', onclick: () => tra(true),
          }, nut || 'Đồng ý'),
        ],
      }));
      const khiRa = () => { if (!daTra) { daTra = true; xong(false); } };
      if (typeof p.khiRa === 'function') p.khiRa(khiRa);
      else p.phanTu.addEventListener('close', khiRa, { once: true });
    });
  }
  const theTheoId = new Map();
  const luoi = h('div', { class: 'nl-luoi-loa' });
  const vungThan = h('div', {});
  const nutTatHet = h('button', {
    class: 'nut', type: 'button', 'data-bam': 'tat-tieng-tat-ca',
  }, bieuTuong(daTatHet ? 'tieng' : 'tat-tieng', 18),
  daTatHet ? 'Bật lại tiếng' : 'Tắt tiếng tất cả');
  cho.replaceChildren(h('div', { class: 'nl-loa' },
    h('div', { class: 'nl-hang-tren' }, nutTatHet), vungThan));
  nguCanh.datNutPhu(h('span', {}));

  const phienCuaLoa = (tb) => phienDs.find(
    (p) => (p.output_entity_ids || []).includes(maNgan(tb.id)));
  const dangPhat = (tb) => tb.trang_thai?.gia_tri === 'playing'
    || phienCuaLoa(tb)?.state === 'playing';
  const dongNho = (tb) => {
    if (matTin(tb)) return 'Mất tín hiệu';
    const bai = phienCuaLoa(tb)?.item?.title;
    if (bai) return bai;
    const gt = tb.trang_thai?.gia_tri;
    if (gt === 'playing') return 'Đang phát';
    if (gt === 'paused') return 'Tạm dừng';
    return 'Đang rảnh';
  };
  const veNutTatHet = () => {
    nutTatHet.replaceChildren(bieuTuong(daTatHet ? 'tieng' : 'tat-tieng', 18),
      daTatHet ? 'Bật lại tiếng' : 'Tắt tiếng tất cả');
    nutTatHet.disabled = dangTatHet;
  };

  async function napLai(dinhKy = false) {
    if (!conSong()) return false;
    if (dinhKy) {
      if (dangNapDinhKy) return false;
      dangNapDinhKy = true;
    }
    const luot = ++luotNap;
    try {
      const moi = await napNhac();
      // null nghĩa là đọc phiên hỏng: không biết trạng thái thật nên
      // giữ nguyên phienDs đã xác nhận gần nhất, khác hẳn danh sách
      // rỗng thật khi đọc thành công mà không còn phiên nào.
      let phienMoi = [];
      if (moi.xem && coHanh(moi.xem, 'cac_phien')) {
        try {
          const j = await guiLenh(moi.xem, 'cac_phien', undefined, undefined, conSong);
          phienMoi = Array.isArray(j?.cac_phien) ? j.cac_phien : null;
        } catch { phienMoi = null; }
      }
      if (!conSong() || luot !== luotNap) return false;
      ({ loa, xem, dieuKhien } = moi);
      if (phienMoi !== null) {
        phienDs = phienMoi;
        // Đọc được phiên thật rồi: tập vừa gửi chờ xác nhận hết vai
        // trò cơ sở. Mục đang gửi lệnh thì vòng gửi tự xoá sau khi
        // thấy lần đọc này; mục đã ngừng gửi thì xoá ngay tại đây để
        // đồng bộ ô tích bên dưới theo máy chủ.
        for (const [maPhien, muc] of [...doiLoaTheoPhien]) {
          if (!muc.dangGui && muc.choXacNhan) doiLoaTheoPhien.delete(maPhien);
        }
      }
      veThan();
      veNutTatHet();
      if (capNhatPopup) capNhatPopup();
      // Đọc phiên thành công mới đồng bộ ô tích của popup đang mở
      // với trạng thái thật; đọc hỏng thì không đụng vào popup.
      if (phienMoi !== null && dongBoPopupSauNap) dongBoPopupSauNap();
      return phienMoi !== null ? 'doc-duoc' : 'doc-hong';
    } finally {
      if (dinhKy) dangNapDinhKy = false;
    }
  }

  // Xếp một lựa chọn đổi loa. Lệnh đang gửi thì chỉ ghi đè danh sách
  // mới nhất trong hàng đợi của tab; vòng gửi tự gửi tiếp danh sách đó
  // sau khi lệnh trước xong, bất kể popup còn mở hay đã đóng.
  // Mỗi lần xếp tăng phienBan: lệnh cũ hỏng mà đã có lựa chọn mới hơn
  // thì không hoàn tác, không báo lỗi, gửi tiếp lựa chọn mới. Chỉ khi
  // danh sách hỏng vẫn là mới nhất mới đồng bộ lại ô tích và báo lỗi,
  // ưu tiên popup đang mở (kể cả popup mở lại sau khi lệnh được gửi).
  function xepDoiLoa(maPhien, ds, baoLoi) {
    if (!conSong() || !maPhien) return;
    let muc = doiLoaTheoPhien.get(maPhien);
    if (!muc) {
      muc = { ds: [...ds], dangGui: false, baoLoi: null, phienBan: 0, choXacNhan: null };
      doiLoaTheoPhien.set(maPhien, muc);
    }
    muc.ds = [...ds];
    muc.baoLoi = baoLoi || null;
    muc.phienBan++;
    if (muc.dangGui) return;
    muc.dangGui = true;
    (async () => {
      try {
        while (conSong()) {
          const dsGui = [...muc.ds];
          const phienBanGui = muc.phienBan;
          try {
            await guiLenh(dieuKhien, 'doi_loa',
              { phien: maPhien, thiet_bi: dsGui }, undefined, conSong);
          } catch (e) {
            if (!conSong()) break;
            // Đã có lựa chọn mới hơn đang chờ: giữ nguyên lựa chọn đó
            // và gửi tiếp, không để lỗi của lệnh cũ xoá mất nó.
            if (muc.phienBan !== phienBanGui) continue;
            const daDongBo = dongBoDoiLoaPopup
              ? dongBoDoiLoaPopup(maPhien, e) : false;
            if (!daDongBo && muc.baoLoi) muc.baoLoi(e);
            break;
          }
          if (!conSong()) break;
          // Gửi thành công: tập vừa gửi là cơ sở đúng nhất cho tới
          // khi đọc lại được phiên. Đọc hỏng thì giữ nguyên cơ sở
          // này, không đồng bộ ô tích từ phiên cũ trước lệnh.
          muc.choXacNhan = [...dsGui];
          const kqNap = await napLai().catch(() => 'doc-hong');
          if (kqNap === 'doc-duoc') muc.choXacNhan = null;
          if (!conSong()) break;
          // Gửi thành công rồi thì chỉ gửi tiếp khi tập loa mới nhất
          // khác tập vừa gửi. Tích thêm rồi bỏ tích trong lúc chờ làm
          // phienBan đổi nhưng tập cuối quay về như cũ: không gửi lại
          // lệnh giống hệt. So tập, không xét thứ tự; kiểm tra sau
          // napLai để bắt cả thay đổi trong lúc nạp lại.
          const cungTap = muc.ds.length === dsGui.length
            && muc.ds.every((ma) => dsGui.includes(ma));
          if (cungTap) break;
        }
      } finally {
        muc.dangGui = false;
        // Còn chờ xác nhận (đọc lại phiên hỏng) thì giữ mục lại:
        // lần tích tiếp theo lấy choXacNhan làm cơ sở, và lần đọc
        // phiên thành công kế tiếp sẽ xoá mục rồi đồng bộ theo
        // máy chủ. Xoá ngay tại đây là nguyên nhân loa vừa bỏ tích
        // bị tích lại từ phiên cũ.
        if (!muc.choXacNhan && doiLoaTheoPhien.get(maPhien) === muc) {
          doiLoaTheoPhien.delete(maPhien);
        }
        // Hết chờ và đã xác nhận được phiên thật: đồng bộ popup đang
        // mở, phòng khi lúc nạp lại còn bị chặn vì đang chờ đổi loa.
        // Chưa xác nhận được thì không đồng bộ từ phiên cũ.
        if (conSong() && !muc.choXacNhan && dongBoPopupSauNap) dongBoPopupSauNap();
      }
    })();
  }

  async function phatDungLoa(tb, hanhHien) {
    if (!conSong()) return;
    const hanh = hanhHien || (dangPhat(tb) ? 'tam_dung' : 'phat');
    if (!coHanh(tb, hanh)) return;
    try {
      await guiLenh(tb, hanh, undefined, undefined, conSong);
      await napLai();
    } catch (e) { baoLoiLenh(e); }
  }

  function dungThe(tb) {
    const vungHinh = h('span', { class: 'nl-hinh-loa-nho' });
    const muc = { hanhHien: 'phat' };
    const nutHinh = h('button', {
      class: 'nl-nut-hinh-loa', type: 'button',
      onclick: () => {
        const hien = loa.find((t) => t.id === tb.id) || tb;
        phatDungLoa(hien, muc.hanhHien);
      },
    }, vungHinh);
    const ten = h('span', { class: 'nl-ten-loa' }, '');
    const dong = h('span', { class: 'chu-phu nl-dong-nho-loa' }, '');
    const nutMo = h('button', {
      class: 'nl-chu-loa', type: 'button', 'data-bam': 'mo-popup',
      onclick: () => {
        const hien = loa.find((t) => t.id === tb.id) || tb;
        moPopupLoa(hien);
      },
    }, ten, dong);
    const day = h('div', { class: 'nl-day-the-loa' });
    const the = h('div', { class: 'the nl-the-loa', 'data-loa': tb.id },
      h('div', { class: 'nl-dau-the-loa' }, nutHinh, nutMo), day);
    return Object.assign(muc, { the, nutHinh, vungHinh, ten, dong, day, chuKyHinh: '', chuKyDay: '' });
  }

  function capNhatThe(muc, tb) {
    muc.the.className = `the nl-the-loa${matTin(tb) ? ' mat-tin' : ''}`;
    muc.hanhHien = dangPhat(tb) ? 'tam_dung' : 'phat';
    muc.nutHinh.setAttribute('aria-label',
      `${dangPhat(tb) ? 'Tạm dừng' : 'Phát'} ${tb.ten || ''}`);
    muc.nutHinh.disabled = matTin(tb) || !(coHanh(tb, 'phat') || coHanh(tb, 'tam_dung'));
    const chuKyHinh = `${loaiHinh(tb)}|${dangPhat(tb)}`;
    if (chuKyHinh !== muc.chuKyHinh) {
      muc.chuKyHinh = chuKyHinh;
      muc.vungHinh.replaceChildren(hinhLoa(loaiHinh(tb), { phat: dangPhat(tb) }));
    }
    muc.ten.textContent = tb.ten || maNgan(tb.id);
    muc.dong.textContent = dongNho(tb);
    const coThanh = !matTin(tb) && coHanh(tb, 'chinh_am_luong');
    const chuKyDay = coThanh ? 'co' : 'khong';
    if (chuKyDay !== muc.chuKyDay) {
      muc.chuKyDay = chuKyDay;
      muc.day.replaceChildren(...(coThanh
        ? [thanhTieng(tb, null, () => loa.find((t) => t.id === tb.id), conSong)] : []));
      muc.day.hidden = !coThanh;
    } else if (coThanh) {
      const keo = muc.day.querySelector('input[type="range"]');
      const so = muc.day.querySelector('.nl-so-tieng');
      if (keo && !keo.dataset.dangKeo) {
        const mucTieng = mucHien(tb) ?? 0;
        keo.value = String(mucTieng);
        if (so) so.textContent = String(mucTieng);
      }
    }
  }

  function veThan() {
    if (!conSong()) return;
    if (!loa.length) {
      theTheoId.clear();
      vungThan.replaceChildren(trong('Chưa có loa hay tivi nào.'));
      return;
    }
    if (vungThan.firstChild !== luoi) vungThan.replaceChildren(luoi);
    const sap = [...loa].sort((a, b) => Number(matTin(a)) - Number(matTin(b)));
    const conId = new Set(sap.map((tb) => tb.id));
    for (const [id, muc] of [...theTheoId]) {
      if (!conId.has(id)) { muc.the.remove(); theTheoId.delete(id); }
    }
    for (const tb of sap) {
      let muc = theTheoId.get(tb.id);
      if (!muc) { muc = dungThe(tb); theTheoId.set(tb.id, muc); }
      capNhatThe(muc, tb);
    }
    const dangTieuDiem = document.activeElement;
    sap.forEach((tb, i) => {
      const the = theTheoId.get(tb.id).the;
      if (luoi.children[i] !== the) luoi.insertBefore(the, luoi.children[i] || null);
    });
    if (dangTieuDiem && luoi.contains(dangTieuDiem)
      && document.activeElement !== dangTieuDiem) {
      dangTieuDiem.focus();
    }
  }

  nutTatHet.addEventListener('click', async () => {
    if (!conSong() || dangTatHet) return;
    const dungDuoc = loa.filter((t) => !matTin(t) && coHanh(t, 'chinh_am_luong'));
    dangTatHet = true;
    veNutTatHet();
    try {
      if (!daTatHet) {
        if (!(await hoiTheo({
          ten: 'Tắt tiếng tất cả', chu: 'Tắt tiếng mọi loa ngay bây giờ?',
          nut: 'Tắt tiếng tất cả', nguyHiem: true,
        }))) return;
        if (!conSong()) return;
        const mucTruoc = new Map(dungDuoc.map((tb) => [tb.id, mucHien(tb) ?? 0]));
        const kq = await Promise.allSettled(dungDuoc.map((tb) => datTiengLoa(tb, 0, conSong)));
        mucCuTatHet.clear();
        kq.forEach((r, i) => {
          if (r.status === 'fulfilled' && r.value === 'thanh-cong') {
            mucCuTatHet.set(dungDuoc[i].id, mucTruoc.get(dungDuoc[i].id));
          }
        });
        if (kq.some((r) => r.status === 'rejected' && r.reason?.code !== 'da-huy')) toast('Có loa chưa tắt được tiếng.');
        daTatHet = mucCuTatHet.size > 0;
      } else {
        const canKhoiPhuc = dungDuoc.filter((tb) => mucCuTatHet.has(tb.id));
        const kq = await Promise.allSettled(canKhoiPhuc.map(
          (tb) => datTiengLoa(tb, mucCuTatHet.get(tb.id), conSong)));
        kq.forEach((r, i) => {
          if (r.status === 'fulfilled' && r.value === 'thanh-cong') {
            mucCuTatHet.delete(canKhoiPhuc[i].id);
          }
        });
        if (kq.some((r) => r.status === 'rejected' && r.reason?.code !== 'da-huy')) toast('Có loa chưa bật lại được tiếng.');
        daTatHet = mucCuTatHet.size > 0;
      }
    } finally {
      dangTatHet = false;
      veNutTatHet();
    }
    if (!conSong()) return;
    await napLai().catch(() => {});
  });

  function vongTieng(tb, khiDoi, baoLoiPopup) {
    let phanTram = mucHien(tb) ?? 0;
    const R = 110;
    const chuVi = 2 * Math.PI * R;
    const NS = 'http://www.w3.org/2000/svg';
    const svg = document.createElementNS(NS, 'svg');
    svg.setAttribute('viewBox', '0 0 260 260');
    svg.setAttribute('class', 'nl-vong-svg');
    const nen = document.createElementNS(NS, 'circle');
    const cung = document.createElementNS(NS, 'circle');
    for (const [c, lop] of [[nen, 'nl-vong-nen'], [cung, 'nl-vong-chay']]) {
      c.setAttribute('cx', 130); c.setAttribute('cy', 130); c.setAttribute('r', R);
      c.setAttribute('class', lop); svg.append(c);
    }
    nen.setAttribute('stroke-dasharray', `${chuVi * 0.75} ${chuVi}`);
    cung.setAttribute('stroke-dasharray', `${chuVi * 0.75} ${chuVi}`);
    const cham = document.createElementNS(NS, 'circle');
    cham.setAttribute('r', 11);
    cham.setAttribute('class', 'nl-vong-cham');
    svg.append(cham);
    const so = h('span', { class: 'nl-so-vong' }, `${Math.round(phanTram)}%`);
    const vungHinh = h('div', { class: 'nl-hinh-loa-giua' },
      hinhLoa(loaiHinh(tb), { phat: dangPhat(tb) }));
    const vong = h('div', {
      class: 'nl-vong', 'data-vong': '', role: 'slider', tabindex: 0,
      'aria-label': `Âm lượng ${tb.ten || ''}`,
      'aria-valuemin': 0, 'aria-valuemax': 100, 'aria-valuenow': Math.round(phanTram),
    }, svg, vungHinh, so);
    const veVong = () => {
      cung.setAttribute('stroke-dashoffset', String(chuVi * 0.75 * (1 - phanTram / 100)));
      const goc = (135 + 270 * phanTram / 100) * Math.PI / 180;
      cham.setAttribute('cx', String(130 + R * Math.cos(goc)));
      cham.setAttribute('cy', String(130 + R * Math.sin(goc)));
      so.textContent = `${Math.round(phanTram)}%`;
      vong.setAttribute('aria-valuenow', String(Math.round(phanTram)));
    };
    veVong();
    const guiMuc = async () => {
      if (!conSong()) return;
      const muc = Math.round(phanTram);
      const tbHien = loa.find((t) => t.id === tb.id) || tb;
      try {
        await datTiengLoa(tbHien, muc, conSong);
        if (khiDoi) khiDoi();
      } catch (e) {
        phanTram = mucHien(loa.find((t) => t.id === tb.id) || tb) ?? 0;
        veVong();
        if (baoLoiPopup) baoLoiPopup(e); else baoLoiLenh(e);
      }
    };
    let keo = false;
    const tuDiem = (e) => {
      const r = vong.getBoundingClientRect();
      const dx = e.clientX - (r.left + r.width / 2);
      const dy = e.clientY - (r.top + r.height / 2);
      let tu = Math.atan2(dy, dx) * 180 / Math.PI - 135;
      if (tu < 0) tu += 360;
      phanTram = tu > 270 ? (tu < 315 ? 100 : 0) : kep((tu / 270) * 100, 0, 100);
      veVong();
    };
    vong.addEventListener('pointerdown', (e) => {
      keo = true; vong.setPointerCapture?.(e.pointerId); tuDiem(e);
    });
    vong.addEventListener('pointermove', (e) => { if (keo) tuDiem(e); });
    vong.addEventListener('pointerup', () => { if (keo) { keo = false; guiMuc(); } });
    let henPhim = null;
    vong.addEventListener('keydown', (e) => {
      const buocPhim = { ArrowRight: 5, ArrowUp: 5, ArrowLeft: -5, ArrowDown: -5 }[e.key];
      if (!buocPhim) return;
      e.preventDefault();
      phanTram = kep(phanTram + buocPhim, 0, 100);
      veVong();
      clearTimeout(henPhim);
      henPhim = setTimeout(guiMuc, 300);
    });
    vong.huyHen = () => { clearTimeout(henPhim); henPhim = null; };
    vong.veLaiHinh = () => vungHinh.replaceChildren(
      hinhLoa(loaiHinh(tb), { phat: dangPhat(tb) }));
    vong.datMuc = (muc) => { phanTram = muc; veVong(); };
    return vong;
  }

  function moPopupLoa(tb) {
    if (!conSong()) return;
    const chuLoi = h('p', { class: 'chu-loi', role: 'alert', hidden: true });
    const baoLoiPopup = (e) => {
      if (e && e.code === 'da-huy') return;
      // Popup đã đóng mà tab còn sống: lỗi lệnh chờ hiện bằng toast,
      // không ghi vào phần tử đã tháo khỏi màn.
      if (!conLaPopupHienHanh()) { baoLoiLenh(e); return; }
      chuLoi.textContent = (e && e.message) || 'Không làm được, anh thử lại nhé.';
      chuLoi.hidden = false;
      chuLoi.scrollIntoView({ block: 'nearest' });
    };
    const noiDung = h('div', {});
    const than = h('div', { class: 'nl-popup-loa-than' }, chuLoi, noiDung);
    let mucCu = null;
    let dsChonPhatCung = null;
    // Phiên popup đang vẽ, để biết phiên đã mất hay đổi khi nạp lại.
    let maPhienPopup = null;
    let p = null;
    const conLaPopupHienHanh = () => p && popupHienHanh === p && p.phanTu.open;
    // Cơ sở ô tích của một phiên: đang gửi thì ý mới nhất, đã gửi
    // thành công mà chưa đọc lại được thì tập vừa gửi, còn lại mới
    // tới phiên máy chủ đã đọc được.
    const dsCoSo = (phien, tbHien) => {
      const choDoi = phien ? doiLoaTheoPhien.get(phien.session_id) : null;
      if (choDoi?.dangGui) return choDoi.ds;
      if (choDoi?.choXacNhan) return choDoi.choXacNhan;
      return phien?.output_entity_ids || [maNgan(tbHien.id)];
    };
    // Đồng bộ khi đổi loa thất bại: chỉ nhận nếu popup này đang mở và
    // đang xem đúng phiên đó; trả true để vòng gửi không báo lỗi lần nữa
    // qua hàm của popup cũ. Tập loa lấy từ cơ sở đúng nhất: tập vừa
    // gửi thành công trước đó nếu chưa đọc lại được phiên, không lấy
    // phiên cũ trước lệnh đó.
    const dongBoKhiDoiLoaHong = (maPhien, e) => {
      if (!conSong() || !conLaPopupHienHanh()) return false;
      const tbHien = loa.find((t) => t.id === tb.id) || tb;
      const phien = phienCuaLoa(tbHien);
      if (!phien || phien.session_id !== maPhien) return false;
      dsChonPhatCung = new Set(
        doiLoaTheoPhien.get(maPhien)?.choXacNhan
        || phien.output_entity_ids || [maNgan(tbHien.id)]);
      veThanPopup();
      baoLoiPopup(e);
      return true;
    };
    // Sau mỗi lần đọc phiên thành công (và sau khi hàng đợi đổi loa
    // hết chờ): còn lựa chọn đang chờ gửi hoặc tập vừa gửi chưa xác
    // nhận thì giữ ô tích theo cơ sở đó; hết chờ mà tập loa thật khác
    // tập đang tích, hoặc phiên đã mất hay đổi, thì vẽ lại theo trạng
    // thái thật. Giống nhau thì không đụng vào popup, tránh mất tiêu
    // điểm và vòng tiếng mỗi nhịp nạp.
    const dongBoSauNap = () => {
      if (!conSong() || !conLaPopupHienHanh()) return;
      const tbHien = loa.find((t) => t.id === tb.id) || tb;
      const phien = phienCuaLoa(tbHien);
      const choDoi = phien ? doiLoaTheoPhien.get(phien.session_id) : null;
      if (choDoi?.dangGui || choDoi?.choXacNhan) return;
      const dsThat = new Set(phien?.output_entity_ids || [maNgan(tbHien.id)]);
      const khacTap = !dsChonPhatCung || dsChonPhatCung.size !== dsThat.size
        || [...dsThat].some((ma) => !dsChonPhatCung.has(ma));
      if (!khacTap && (phien?.session_id || null) === maPhienPopup) return;
      dsChonPhatCung = dsThat;
      veThanPopup();
    };
    const veDieuKhien = () => {
      const tbHien = loa.find((t) => t.id === tb.id) || tb;
      const phien = phienCuaLoa(tbHien);
      maPhienPopup = phien?.session_id || null;
      // Còn lựa chọn đổi loa đang chờ ở cấp tab thì ô tích theo lựa
      // chọn đó (kể cả khi vừa mở lại popup); đã gửi thành công mà
      // chưa đọc lại được thì theo tập vừa gửi, không quay về danh
      // sách cũ của phiên. Hết chờ mới đồng bộ với phiên mới nhất.
      const choDoi = phien ? doiLoaTheoPhien.get(phien.session_id) : null;
      if (dsChonPhatCung === null || !choDoi) {
        dsChonPhatCung = new Set(dsCoSo(phien, tbHien));
      }
      const bai = phien?.item?.title;
      const vong = coHanh(tbHien, 'chinh_am_luong')
        ? vongTieng(tbHien, veThan, baoLoiPopup) : null;
      let hanhChinh = 'phat';
      const nutChinh = h('button', { class: 'nut', type: 'button' });
      const capNhatNutChinh = () => {
        const tbMoi = loa.find((t) => t.id === tb.id) || tbHien;
        const dang = dangPhat(tbMoi);
        hanhChinh = coHanh(tbMoi, dang ? 'tam_dung' : 'phat')
          ? (dang ? 'tam_dung' : 'phat') : (dang ? 'phat' : 'tam_dung');
        nutChinh.replaceChildren(
          bieuTuong(hanhChinh === 'tam_dung' ? 'dung' : 'phat', 18),
          hanhChinh === 'tam_dung' ? 'Tạm dừng' : 'Phát');
        nutChinh.hidden = !(coHanh(tbMoi, 'phat') || coHanh(tbMoi, 'tam_dung'));
        if (vong) vong.veLaiHinh();
      };
      nutChinh.addEventListener('click', async () => {
        if (!conSong()) return;
        const tbMoi = loa.find((t) => t.id === tb.id) || tbHien;
        try {
          await guiLenh(tbMoi, hanhChinh, undefined, undefined, conSong);
          await napLai();
        } catch (e) { baoLoiPopup(e); }
      });
      capNhatNutChinh();
      if (!p || conLaPopupHienHanh()) capNhatPopup = capNhatNutChinh;
      const nutDung = coHanh(tbHien, 'dung')
        ? h('button', {
          class: 'nut', type: 'button',
          onclick: async () => {
            if (!conSong()) return;
            try {
              await guiLenh(loa.find((t) => t.id === tb.id) || tbHien,
                'dung', undefined, undefined, conSong);
              await napLai();
            } catch (e) { baoLoiPopup(e); }
          },
        }, bieuTuong('dong', 18), 'Dừng')
        : null;
      const loaKhac = loa.filter((t) => t.id !== tbHien.id && !matTin(t));
      const phatCung = loaKhac.length
        ? h('div', { class: 'nl-phat-cung' },
          h('h3', {}, 'Phát cùng'),
          phien && dieuKhien && coHanh(dieuKhien, 'doi_loa')
            ? loaKhac.map((t) => {
              const o = h('input', {
                type: 'checkbox',
                checked: dsChonPhatCung.has(maNgan(t.id)),
                'aria-label': `Phát cùng ${t.ten || ''}`,
              });
              o.addEventListener('change', () => {
                if (!conSong()) return;
                if (!dsChonPhatCung) {
                  dsChonPhatCung = new Set(dsCoSo(phien, tbHien));
                }
                if (o.checked) dsChonPhatCung.add(maNgan(t.id));
                else dsChonPhatCung.delete(maNgan(t.id));
                dsChonPhatCung.add(maNgan(tbHien.id));
                xepDoiLoa(phien.session_id, [...dsChonPhatCung], (e) => {
                  dsChonPhatCung = new Set(
                    doiLoaTheoPhien.get(phien.session_id)?.choXacNhan
                    || phienCuaLoa(loa.find((x) => x.id === tb.id) || tbHien)
                      ?.output_entity_ids || [maNgan(tbHien.id)]);
                  if (conSong() && conLaPopupHienHanh()) veThanPopup();
                  baoLoiPopup(e);
                });
              });
              return h('label', { class: 'nl-hang-phat-cung', 'data-phat-cung': maNgan(t.id) },
                o, h('span', {}, t.ten || maNgan(t.id)));
            })
            : h('p', { class: 'chu-phu' }, 'Chưa có phiên phát trên loa này.'))
        : null;
      const nutTatTieng = coHanh(tbHien, 'chinh_am_luong')
        ? h('button', {
          class: 'nut', type: 'button', 'data-bam': 'tat-tieng',
          onclick: async () => {
            if (!conSong()) return;
            const tbMoi = loa.find((t) => t.id === tb.id) || tbHien;
            try {
              if (mucCu === null) {
                const mucTruoc = mucHien(tbMoi) ?? 0;
                await datTiengLoa(tbMoi, 0, conSong);
                mucCu = mucTruoc;
              } else {
                await datTiengLoa(tbMoi, mucCu, conSong);
                mucCu = null;
              }
              if (conSong()) {
                veThan();
                if (conLaPopupHienHanh()) veThanPopup();
              }
            } catch (e) { baoLoiPopup(e); }
          },
        }, bieuTuong(mucCu === null ? 'tat-tieng' : 'tieng', 18),
        mucCu === null ? 'Tắt tiếng' : 'Bật lại tiếng')
        : null;
      return h('div', { class: 'nl-dieu-khien-loa' },
        vong,
        h('div', { class: 'nl-ben-phai-loa' },
          bai ? h('div', { class: 'nl-bai-loa' }, bai)
            : h('div', { class: 'chu-phu' }, dongNho(tbHien)),
          h('div', { class: 'nl-hang-nut-loa' }, nutChinh, nutDung),
          phatCung,
          nutTatTieng));
    };
    const CAC_NGAN = [
      { ma: 'dieu-khien', ten: 'Điều khiển', co: true, ve: veDieuKhien },
    ].filter((n) => n.co);
    let nganMo = CAC_NGAN[0].ma;
    const veThanPopup = () => {
      noiDung.querySelector('[data-vong]')?.huyHen?.();
      chuLoi.hidden = true;
      const ngan = CAC_NGAN.find((n) => n.ma === nganMo) || CAC_NGAN[0];
      noiDung.replaceChildren(...[
        CAC_NGAN.length > 1
          ? h('div', { class: 'hang-ngan' }, CAC_NGAN.map((n) => h('button', {
            class: 'the-ngan', type: 'button', 'aria-selected': String(n.ma === nganMo),
            onclick: () => { nganMo = n.ma; veThanPopup(); },
          }, n.ten)))
          : null,
        ngan.ve()].filter(Boolean));
    };
    veThanPopup();
    p = theoPopup(popup({ ten: tb.ten || 'Loa', than, rong: 820 }));
    popupHienHanh = p;
    dongBoDoiLoaPopup = dongBoKhiDoiLoaHong;
    dongBoPopupSauNap = dongBoSauNap;
    p.phanTu.classList.add('nl-popup-loa');
    p.phanTu.addEventListener('close', () => {
      noiDung.querySelector('[data-vong]')?.huyHen?.();
      // Đóng popup mà vẫn ở tab Loa thì KHÔNG đụng hàng đợi đổi loa ở
      // cấp tab: lựa chọn cuối vẫn được gửi sau lệnh đang chờ. Chỉ
      // rời tab mới huỷ, qua conSong() trong vòng gửi và hàm dọn.
      if (dongBoDoiLoaPopup === dongBoKhiDoiLoaHong) dongBoDoiLoaPopup = null;
      if (dongBoPopupSauNap === dongBoSauNap) dongBoPopupSauNap = null;
      if (popupHienHanh === p) { popupHienHanh = null; capNhatPopup = null; }
    });
    const nutBaCham = h('button', {
      class: 'nut nut-icon', type: 'button', 'aria-label': 'Thêm lựa chọn',
      onclick: () => {
        const mucHinh = (CAC_HINH || []).map((x) => (typeof x === 'string'
          ? { ma: x, ten: x } : { ma: x.ma ?? x.id ?? x.loai, ten: x.ten ?? x.ma ?? x.id }));
        const tbHien = loa.find((t) => t.id === tb.id) || tb;
        const oHinh = h('select', { 'aria-label': 'Hình loa' },
          mucHinh.map((m) => h('option',
            { value: m.ma, selected: String(m.ma) === String(loaiHinh(tbHien)) }, m.ten)));
        oHinh.value = String(loaiHinh(tbHien));
        oHinh.addEventListener('change', () => {
          chonHinh(tb.id, oHinh.value);
          pMenu.dong();
          if (conLaPopupHienHanh()) veThanPopup();
          veThan();
        });
        const pMenu = theoPopup(popup({
          ten: tb.ten || 'Loa',
          than: h('div', { class: 'nl-menu-loa' },
            h('label', { class: 'o-xo' },
              h('span', { class: 'nhan-xo' }, 'Hình loa'), oHinh)),
        }));
      },
    }, bieuTuong('ba-cham'));
    const dauPopup = p.phanTu.querySelector('.popup-dau');
    const nutX = dauPopup?.querySelector('.nut-dong-popup');
    if (dauPopup) dauPopup.insertBefore(nutBaCham, nutX || null);
    // Nút đóng/quay lại do khung chung lo ở mọi khổ màn; trang không tự gỡ.
    return p;
  }

  async function khoiTao() {
    cho.replaceChildren(h('div', { class: 'nl-loa' },
      h('div', { class: 'nl-hang-tren' }, nutTatHet), vungThan));
    nguCanh.datNutPhu(h('span', {}));
    veNutTatHet();
    vungThan.replaceChildren(h('p', { class: 'chu-phu' }, 'Đang tải loa…'));
    try {
      await napLai();
    } catch (e) {
      if (conSong()) cho.replaceChildren(baoLoi(e, khoiTao));
      return;
    }
    if (!conSong()) return;
    clearInterval(henNap);
    henNap = setInterval(async () => {
      if (!conSong() || document.hidden) return;
      veNutTatHet();
      try { await napLai(true); } catch { /* giữ trạng thái cũ */ }
    }, 10000);
  }
  await khoiTao();
  return () => {
    song = false;
    luotNap++;
    clearInterval(henNap);
    doiLoaTheoPhien.clear();
    capNhatPopup = null;
    popupHienHanh = null;
    dongBoDoiLoaPopup = null;
    dongBoPopupSauNap = null;
    for (const p of [...dsPopup]) {
      p.phanTu.querySelector('[data-vong]')?.huyHen?.();
      p.dong();
    }
    dsPopup.clear();
  };
}
