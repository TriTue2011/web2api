// Tab Trực tiếp: lưới ảnh chụp nhỏ mỗi 60 giây, tối đa 3 lệnh cùng lúc,
// chỉ chụp trang đang xem; nhãn là giờ chụp, không ghi «Trực tiếp».
import { h, bieuTuong, baoLoi } from '../bo-phan.js';
import {
  napCamera, khoiTrongCamera, chupAnh, canhBaoCua, gioChup, chaySongSong, moPopupCamera,
} from './chung.js';

const MUC_HIEN = [
  ['tu-dong', 'Tự động'], ['1-lon', '1 lớn còn lại nhỏ'], ['4', '4 camera'],
  ['9', '9 camera'], ['16', '16 camera'], ['danh-sach', 'Danh sách'],
  ['dt-1', 'Điện thoại 1 cột'], ['dt-2', 'Điện thoại 2 cột'],
];
const nho = (khoa, macDinh) => {
  try { return localStorage.getItem(khoa) || macDinh; } catch { return macDinh; }
};
const ghiNho = (khoa, gt) => { try { localStorage.setItem(khoa, gt); } catch { /* bỏ qua */ } };
const manHep = () => window.matchMedia('(max-width: 767px)').matches;
const KHOA_TRANG = '#/camera/truc-tiep';

export async function ve(cho, nguCanh) {
  let song = true;
  // Tín hiệu huỷ từ vỏ: rời trang khi veTab chưa xong cũng dừng ngay.
  const conSong = () => song && !nguCanh.tinHieuHuy?.huy;
  let ds = [];
  let phatTheo = new Map();
  let hien = nho('web2api_camera_hien', 'tu-dong');
  if (!MUC_HIEN.some(([ma]) => ma === hien)) hien = 'tu-dong';
  // Số cột điện thoại nhớ riêng theo máy, dùng khi dựng lưới.
  let cotDt = nho('web2api_camera_cot_dt', '2') === '1' ? 1 : 2;
  if (hien === 'dt-1' || hien === 'dt-2') cotDt = hien === 'dt-1' ? 1 : 2;
  let phong = nho('web2api_camera_phong', '');
  // Trang đang xem nhớ theo tab, khôi phục trước lần vẽ đầu.
  let trang = Math.max(0, Number(nguCanh.docLoc?.(KHOA_TRANG)?.trang) || 0);
  const anhTheo = new Map(); // id -> {url, luc, loi}
  const canhBaoTheo = new Map(); // id -> {chu, loi} lần cập nhật gần nhất
  let popupDangMo = null;
  let hen = null;
  // Hàng đợi chụp CHUNG của tab: tối đa 3 lệnh chạy, không xếp trùng
  // camera đang chờ/đang chụp; đổi trang/phòng huỷ việc chưa gửi.
  const hangCho = new Map(); // id -> {tb, luot, tuDong}
  const dangChup = new Set();
  // Thời điểm gửi lệnh TỰ ĐỘNG gần nhất theo camera: ô ra vào màn
  // hình không tự chụp lại trước 60 giây.
  const tuDongLuc = new Map();
  let luotHienThi = 0;
  let luotCanhBao = 0;
  const oNhinThay = new Set();
  let theoDoiO = null;

  const oHien = h('select', { 'data-hien': '', 'aria-label': 'Hiện' },
    MUC_HIEN.map(([ma, chu]) => h('option', { value: ma, selected: ma === hien }, chu)));
  oHien.value = hien;
  const oPhong = h('select', { 'aria-label': 'Phòng', hidden: true });
  const nutChupLai = h('button', { class: 'nut', type: 'button', 'data-bam': 'chup-lai-ca-trang' },
    bieuTuong('lap', 18), 'Chụp lại');
  const hangTren = h('div', { class: 'cam-hang-tren' },
    h('label', { class: 'o-xo' }, h('span', { class: 'nhan-xo' }, 'Hiện'), oHien),
    oPhong, nutChupLai);
  const vungThan = h('div', { class: 'cam-than' });
  const vungTrang = h('div', { class: 'cam-thanh-trang', 'data-trang': '' });
  cho.replaceChildren(h('div', { class: 'cam-trang' }, hangTren, vungThan, vungTrang));
  nguCanh.datNutPhu(h('span', {}));

  const dsPhong = () => [...new Set(ds.map((t) => t.khu).filter(Boolean))]
    .sort((a, b) => a.localeCompare(b, 'vi'));
  const dsLoc = () => (phong ? ds.filter((t) => t.khu === phong) : ds);
  // Tự động trên 16 camera cũng chia trang, mỗi trang 16.
  const soMoiTrang = () => (hien === 'danh-sach' || hien.startsWith('dt-') ? Infinity
    : hien === 'tu-dong' ? (dsLoc().length > 16 ? 16 : Infinity)
      : hien === '1-lon' ? 5 : Number(hien));
  const dsTrang = () => {
    const tatCa = dsLoc();
    const moi = soMoiTrang();
    if (!Number.isFinite(moi)) return tatCa;
    const soTrang = Math.max(1, Math.ceil(tatCa.length / moi));
    trang = Math.min(trang, soTrang - 1);
    return tatCa.slice(trang * moi, trang * moi + moi);
  };
  const soCot = (n) => (hien === '1-lon' ? 3
    : hien.startsWith('dt-') ? cotDt
      : hien !== 'tu-dong' ? Math.sqrt(Number(hien))
        : n <= 1 ? 1 : n <= 4 ? 2 : n <= 9 ? 3 : 4);
  const luuTrang = () => nguCanh.luuLoc?.(KHOA_TRANG, { trang });

  async function chupMot(tb, luot, tuDong) {
    dangChup.add(tb.id);
    if (tuDong) tuDongLuc.set(tb.id, Date.now());
    try {
      // chupAnh đã giải mã xong mới trả: ảnh hỏng rơi vào catch,
      // ảnh cũ và giờ cũ được giữ nguyên.
      const kq = await chupAnh(tb, false);
      if (!conSong()) { URL.revokeObjectURL(kq.url); return; }
      const cu = anhTheo.get(tb.id);
      anhTheo.set(tb.id, { url: kq.url, luc: kq.luc, loi: null });
      if (cu?.url && cu.url !== kq.url) URL.revokeObjectURL(cu.url);
    } catch (e) {
      if (!conSong()) return;
      const cu = anhTheo.get(tb.id);
      anhTheo.set(tb.id, {
        url: cu?.url || null, luc: cu?.luc || null,
        loi: (e && e.message) || 'Không chụp được ảnh.',
      });
    } finally {
      dangChup.delete(tb.id);
      if (conSong() && luot === luotHienThi) capNhatO(tb);
      chayHangCho();
    }
  }
  function chayHangCho() {
    while (conSong() && !document.hidden && dangChup.size < 3 && hangCho.size) {
      const [id, muc] = hangCho.entries().next().value;
      hangCho.delete(id);
      // Việc của lượt hiển thị cũ (đổi trang/phòng) không gửi nữa.
      if (muc.luot !== luotHienThi) continue;
      if (!dsTrang().some((t) => t.id === id)) continue;
      if (muc.tuDong) {
        // Lệnh tự động chỉ gửi khi ô còn thật sự nhìn thấy và đã
        // quá 60 giây từ lần tự động trước; lệnh thủ công không bị chặn.
        if (!oNhinThay.has(id)) continue;
        if (Date.now() - (tuDongLuc.get(id) || 0) < 60000) continue;
      }
      chupMot(muc.tb, muc.luot, muc.tuDong);
    }
  }
  function xepChup(tb, tuDong = false) {
    if (!conSong() || document.hidden) return;
    if (dangChup.has(tb.id) || hangCho.has(tb.id)) return;
    if (tuDong && Date.now() - (tuDongLuc.get(tb.id) || 0) < 60000) return;
    hangCho.set(tb.id, { tb, luot: luotHienThi, tuDong });
    chayHangCho();
  }
  // Chụp tự động chỉ ô đang nhìn thấy; nút Chụp lại cả trang là lệnh
  // rõ ràng của người dùng nên xếp mọi ô của trang đang xem.
  const chupTuDong = () => {
    for (const tb of dsTrang()) if (oNhinThay.has(tb.id)) xepChup(tb, true);
  };
  const chupTrang = () => { for (const tb of dsTrang()) xepChup(tb); };

  // Cảnh báo gần nhất cho Danh sách: đọc một lần khi vào và mỗi 60 giây,
  // mỗi camera một lệnh; lỗi lần gần nhất lưu riêng, không giả thành công.
  // Mỗi lượt gắn với chế độ/phòng/số lượt: đổi hiển thị thì dừng ngay.
  async function napCanhBaoDanhSach() {
    const luot = ++luotCanhBao;
    const phongLuc = phong;
    const conDung = () => conSong() && !document.hidden && hien === 'danh-sach'
      && phong === phongLuc && luot === luotCanhBao;
    await chaySongSong(dsLoc().map((tb) => async () => {
      try {
        const cb = await canhBaoCua(tb);
        if (conDung()) {
          canhBaoTheo.set(tb.id, { chu: cb[0] ? String(cb[0].loai ?? '') : '', loi: null });
        }
      } catch (e) {
        if (conDung()) {
          const cu = canhBaoTheo.get(tb.id);
          canhBaoTheo.set(tb.id, {
            chu: cu?.chu || '',
            loi: (e && e.message) || 'Không lấy được cảnh báo.',
          });
        }
      }
    }), 3, conDung);
    if (conDung()) {
      for (const tb of dsLoc()) capNhatO(tb);
    }
  }

  function oCamera(tb, oLon) {
    const a = anhTheo.get(tb.id);
    const con = [];
    if (a?.loi && manHep() && !a.url) {
      // Điện thoại, lỗi và chưa có ảnh: «Không trả lời» dưới biểu
      // tượng, hàng dưới dành trọn cho tên camera.
      con.push(h('div', {
        class: 'cam-o-trong cam-o-loi-dt',
        style: 'flex-direction:column;gap:6px',
      }, bieuTuong('camera', 32), h('span', { class: 'chu-phu' }, 'Không trả lời')));
      con.push(h('div', { class: 'cam-nhan-o' },
        h('span', { class: 'cam-ten-o' }, tb.ten || 'Camera')));
    } else if (a?.loi && !manHep()) {
      // Máy tính, ô lỗi: biểu tượng, dòng chữ, nút Thử lại xếp giữa ô,
      // không khung đỏ đè lên biểu tượng ở góc trên.
      con.push(h('div', { class: 'cam-o-loi' },
        bieuTuong('camera', 32),
        h('span', {}, a.loi),
        h('button', {
          class: 'nut nut-nho', type: 'button',
          onclick: (e) => { e.stopPropagation(); xepChup(tb); },
        }, 'Thử lại')));
      const gio = a?.luc ? gioChup(a.luc) : null;
      con.push(h('div', { class: 'cam-nhan-o' },
        h('span', { class: 'cam-ten-o' }, tb.ten || 'Camera'),
        gio ? h('span', { class: 'cam-gio-o' }, gio) : null));
    } else {
      if (a?.url) con.push(h('img', { class: 'cam-anh-o', src: a.url, alt: tb.ten || 'Camera' }));
      else con.push(h('div', { class: 'cam-o-trong' }, bieuTuong('camera', 32)));
      if (a?.loi && manHep()) {
        // Còn ảnh cũ hợp lệ: giữ ảnh và giờ, chỉ nhãn lỗi nhỏ ở góc.
        con.push(h('span', { class: 'cam-loi-nho' }, 'Không trả lời'));
      }
      // Điện thoại giờ chụp chỉ giờ và phút để tên đủ chỗ.
      const gio = a?.luc ? (manHep() ? gioChup(a.luc).slice(0, 5) : gioChup(a.luc)) : null;
      con.push(h('div', { class: 'cam-nhan-o' },
        h('span', { class: 'cam-ten-o' }, tb.ten || 'Camera'),
        gio ? h('span', { class: 'cam-gio-o' }, gio) : null));
      // Ô đang lỗi đã có nút Thử lại giữa ô; vẽ thêm Chụp lại/Phóng to
      // sẽ đè lên nhau, nên chỉ vẽ khi không lỗi
      // (bấm vào ô vẫn mở popup; điện thoại ẩn hai nút này bằng CSS).
      if (!a?.loi) {
        con.push(h('div', { class: 'cam-nut-o' },
          h('button', {
            class: 'nut nut-nho', type: 'button', 'aria-label': `Chụp lại ${tb.ten || ''}`,
            onclick: (e) => { e.stopPropagation(); xepChup(tb); },
          }, bieuTuong('lap', 16), h('span', { class: 'cam-chu-nut-o' }, 'Chụp lại')),
          h('button', {
            class: 'nut nut-nho', type: 'button', 'aria-label': `Phóng to ${tb.ten || ''}`,
            onclick: (e) => { e.stopPropagation(); moPopup(tb); },
          }, bieuTuong('phong-to', 16), h('span', { class: 'cam-chu-nut-o' }, 'Phóng to'))));
      }
    }
    return h('div', {
      class: oLon ? 'cam-o cam-o-lon' : 'cam-o', 'data-camera': tb.id,
      role: 'button', tabindex: 0, 'aria-label': `Mở ${tb.ten || 'camera'}`,
      onclick: () => moPopup(tb),
      // Chỉ phím của chính ô; nút con tự xử lý Enter/phím cách.
      onkeydown: (e) => {
        if (e.target !== e.currentTarget) return;
        if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); moPopup(tb); }
      },
    }, con);
  }

  function hangDanhSach(tb) {
    const a = anhTheo.get(tb.id);
    const cb = canhBaoTheo.get(tb.id);
    // Cột giờ riêng, chỉ giờ chụp. Lỗi chụp và lỗi cảnh báo nằm ở
    // vùng chữ co giãn dưới tên, trạng thái lỗi đứng ĐẦU dòng để
    // không bị cắt mất ở màn hẹp; dòng được xuống hàng, không cắt.
    const chuGio = a?.luc ? gioChup(a.luc) : '';
    const dongPhu = [];
    if (a?.loi) dongPhu.push(a.loi);
    if (cb?.loi) {
      dongPhu.push(cb.chu ? `Chưa cập nhật được cảnh báo · ${cb.chu}` : cb.loi);
    } else if (cb?.chu) {
      dongPhu.push(cb.chu);
    }
    return h('button', {
      class: 'cam-hang-danh-sach', type: 'button', 'data-camera': tb.id,
      onclick: () => moPopup(tb),
    },
    a?.url ? h('img', { class: 'cam-anh-nho', src: a.url, alt: '' })
      : h('span', { class: 'cam-anh-nho cam-o-trong' }, bieuTuong('camera', 20)),
    h('span', { class: 'cam-chu-danh-sach' },
      h('span', { class: 'cam-ten-danh-sach' }, tb.ten || 'Camera'),
      dongPhu.length
        ? h('span', { class: 'chu-phu cam-canh-bao-gan' }, dongPhu.join(' · '))
        : null),
    h('span', { class: 'chu-phu cam-gio-danh-sach' }, chuGio));
  }

  // Chỉ thay đúng ô/hàng của camera vừa đổi; ô đang có tiêu điểm thì thay
  // ruột chứ không thay ô, và trả tiêu điểm về nút tương đương.
  function capNhatO(tb) {
    const el = vungThan.querySelector(`[data-camera="${CSS.escape(tb.id)}"]`);
    if (!el) return;
    const dangTieuDiem = el.contains(document.activeElement);
    const nhanTieuDiem = dangTieuDiem ? document.activeElement.getAttribute('aria-label') : null;
    const moi = hien === 'danh-sach' ? hangDanhSach(tb)
      : oCamera(tb, el.classList.contains('cam-o-lon'));
    el.className = moi.className;
    el.replaceChildren(...moi.childNodes);
    if (dangTieuDiem) {
      const dich = nhanTieuDiem
        ? el.querySelector(`[aria-label="${CSS.escape(nhanTieuDiem)}"]`) : null;
      (dich || el).focus();
    }
  }

  function moPopup(tb) {
    const loc = dsLoc();
    popupDangMo = moPopupCamera(loc, Math.max(0, loc.findIndex((t) => t.id === tb.id)), phatTheo,
      (idCuoi) => {
        popupDangMo = null;
        if (!conSong() || !idCuoi) return;
        // Về đúng trang chứa camera vừa xem, cuộn tới và đặt tiêu điểm.
        const viTri = dsLoc().findIndex((t) => t.id === idCuoi);
        if (viTri < 0) return;
        const moi = soMoiTrang();
        if (Number.isFinite(moi)) {
          const trangMoi = Math.floor(viTri / moi);
          if (trangMoi !== trang) { trang = trangMoi; luuTrang(); veThan(false); }
        }
        const el = vungThan.querySelector(`[data-camera="${CSS.escape(idCuoi)}"]`);
        if (el) { el.scrollIntoView({ block: 'nearest' }); el.focus(); }
      });
  }

  function veThanhTrang() {
    const tatCa = dsLoc();
    const moi = soMoiTrang();
    if (!Number.isFinite(moi) || tatCa.length <= moi) { vungTrang.replaceChildren(); return; }
    const soTrang = Math.ceil(tatCa.length / moi);
    const nut = [];
    for (let i = 0; i < soTrang; i++) {
      nut.push(h('button', {
        class: 'nut nut-nho', type: 'button', 'aria-current': i === trang ? 'page' : null,
        onclick: () => { trang = i; luuTrang(); veThan(true); },
      }, String(i + 1)));
    }
    vungTrang.replaceChildren(...nut);
  }

  function veThan(chupLai) {
    if (!conSong()) return;
    // Lượt hiển thị mới: huỷ mọi việc chụp chưa gửi của lượt cũ và
    // lượt lấy cảnh báo Danh sách cũ.
    luotHienThi++;
    luotCanhBao++;
    hangCho.clear();
    oNhinThay.clear();
    if (theoDoiO) theoDoiO.disconnect();
    if (!ds.length) { vungThan.replaceChildren(khoiTrongCamera()); vungTrang.replaceChildren(); return; }
    const loc = dsTrang();
    luuTrang();
    if (!loc.length) {
      vungThan.replaceChildren(khoiTrongCamera());
    } else if (hien === 'danh-sach') {
      vungThan.replaceChildren(h('div', { class: 'cam-danh-sach' }, loc.map(hangDanhSach)));
    } else {
      const luoi = h('div', {
        class: 'cam-luoi',
        style: `--cam-cot:${soCot(loc.length)};--cam-cot-dt:${cotDt}`,
      }, loc.map((tb, i) => oCamera(tb, hien === '1-lon' && i === 0)));
      vungThan.replaceChildren(luoi);
    }
    veThanhTrang();
    // Chỉ ô giao thật với vùng cuộn mới được chụp tự động, không mở rộng.
    if (typeof IntersectionObserver === 'function') {
      theoDoiO = new IntersectionObserver((muc) => {
        for (const m of muc) {
          const id = m.target.dataset.camera;
          if (m.isIntersecting) {
            oNhinThay.add(id);
            const tb = dsTrang().find((t) => t.id === id);
            if (tb) xepChup(tb, true);
          } else oNhinThay.delete(id);
        }
      }, { root: document.getElementById('noi-dung-tab'), rootMargin: '0px' });
      vungThan.querySelectorAll('[data-camera]').forEach((el) => theoDoiO.observe(el));
    } else {
      for (const tb of loc) oNhinThay.add(tb.id);
      chupTuDong();
    }
    if (chupLai && hien === 'danh-sach') chupTuDong();
  }

  function veOPhong() {
    const phongDs = dsPhong();
    oPhong.hidden = phongDs.length < 2;
    if (phong && !phongDs.includes(phong)) phong = '';
    oPhong.replaceChildren(
      h('option', { value: '' }, 'Mọi phòng'),
      ...phongDs.map((p) => h('option', { value: p, selected: p === phong }, p)));
    oPhong.value = phong;
    oPhong.setAttribute('aria-label', 'Phòng');
  }

  oHien.addEventListener('change', () => {
    hien = oHien.value; trang = 0; luuTrang();
    ghiNho('web2api_camera_hien', hien);
    if (hien === 'dt-1' || hien === 'dt-2') {
      cotDt = hien === 'dt-1' ? 1 : 2;
      ghiNho('web2api_camera_cot_dt', String(cotDt));
    }
    veThan(true);
    if (hien === 'danh-sach') napCanhBaoDanhSach();
  });
  oPhong.addEventListener('change', () => {
    phong = oPhong.value; trang = 0; luuTrang();
    ghiNho('web2api_camera_phong', phong);
    veThan(true);
    if (hien === 'danh-sach') napCanhBaoDanhSach();
  });
  nutChupLai.addEventListener('click', chupTrang);

  // Thử lại trong cùng vòng đời tab: hàm dọn dưới đây vẫn là của lượt này.
  async function napBanDau() {
    vungThan.replaceChildren(h('p', { class: 'chu-phu' }, 'Đang tải camera…'));
    try {
      ({ ds, phatTheo } = await napCamera());
    } catch (e) {
      if (conSong()) vungThan.replaceChildren(baoLoi(e, napBanDau));
      return;
    }
    // Đã rời trang trong lúc chờ: không vẽ, không gửi lệnh nào nữa.
    if (!conSong()) return;
    veOPhong();
    veThan(true);
    if (hien === 'danh-sach') napCanhBaoDanhSach();
    if (!hen) {
      hen = setInterval(() => {
        if (!conSong() || document.hidden) return;
        chupTuDong();
        if (hien === 'danh-sach') napCanhBaoDanhSach();
      }, 60000);
    }
  }
  await napBanDau();
  return () => {
    song = false;
    luotHienThi++;
    luotCanhBao++;
    hangCho.clear();
    if (hen) clearInterval(hen);
    if (theoDoiO) theoDoiO.disconnect();
    // Rời tab đóng popup ngay: mic và hẹn chụp dừng theo sự kiện close.
    popupDangMo?.dong();
    popupDangMo = null;
    for (const a of anhTheo.values()) if (a.url) URL.revokeObjectURL(a.url);
  };
}
