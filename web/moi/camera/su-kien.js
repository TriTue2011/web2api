// Tab Sự kiện: gộp cảnh báo của mọi camera, mới nhất trước, hỏi lại 60 giây.
import { h, bieuTuong, baoLoi, trong } from '../bo-phan.js';
import { napCamera, khoiTrongCamera, canhBaoCua, gioChup, chaySongSong, moPopupCamera } from './chung.js';

const K = window.Khung;
const KHOA_TAB = '#/camera/su-kien';

function nhomNgay(luc) {
  const t = new Date(luc || '');
  if (Number.isNaN(t.getTime())) return 'Không rõ ngày';
  const homNay = new Date(); homNay.setHours(0, 0, 0, 0);
  const ngay = new Date(t); ngay.setHours(0, 0, 0, 0);
  const lech = Math.round((homNay - ngay) / 86400000);
  if (lech === 0) return 'Hôm nay';
  if (lech === 1) return 'Hôm qua';
  return `${t.getDate()}/${t.getMonth() + 1}/${t.getFullYear()}`;
}

export async function ve(cho, nguCanh) {
  let song = true;
  // Tín hiệu huỷ từ vỏ: rời trang khi veTab chưa xong cũng dừng ngay,
  // không lấy cảnh báo của tab cũ nữa.
  const conSong = () => song && !nguCanh.tinHieuHuy?.huy;
  let ds = [];
  let phatTheo = new Map();
  let suKien = [];
  let loiCamera = [];
  // Ô tìm và bộ lọc khôi phục theo khoá tab sau khi lựa chọn đã nạp.
  const locNho = nguCanh.docLoc?.(KHOA_TAB) || {};
  let tim = locNho.tim || '';
  let locCamera = locNho.locCamera || '';
  let locLoai = locNho.locLoai || '';
  // Chỉ lượt mà mọi camera đều trả thành công mới biết chắc loại nào
  // còn thật: lượt có camera lỗi thì giữ lựa chọn Loại đã chọn.
  let loaiDaBiet = false;
  let dangNap = false;
  let luotNap = 0;
  let hen = null;
  let popupDangMo = null;
  // Nút sự kiện theo id: giữ nguyên nút không đổi qua các lần cập nhật
  // để tiêu điểm bàn phím và nút mở popup không bị mất.
  const nutTheoId = new Map();
  const tieuDeTheoNhom = new Map();

  const oTim = h('input', {
    type: 'search', class: 'o-nhap', placeholder: 'Tìm sự kiện', 'aria-label': 'Tìm sự kiện',
    value: tim,
  });
  const oCamera = h('select', { 'aria-label': 'Camera' });
  const oLoai = h('select', { 'aria-label': 'Loại' });
  const hangTren = h('div', { class: 'cam-hang-tren cam-hang-loc' }, oTim, oCamera, oLoai);
  const vungBao = h('div', {});
  const vungThan = h('div', { class: 'cam-than' });
  cho.replaceChildren(h('div', { class: 'cam-trang' }, hangTren, vungBao, vungThan));
  nguCanh.datNutPhu(h('span', {}));
  const luuLoc = () => nguCanh.luuLoc?.(KHOA_TAB, { tim, locCamera, locLoai });

  function veLoc() {
    if (locCamera && !ds.some((t) => t.id === locCamera)) locCamera = '';
    oCamera.replaceChildren(
      h('option', { value: '' }, 'Mọi camera'),
      ...ds.map((t) => h('option', { value: t.id, selected: t.id === locCamera }, t.ten || t.id)));
    oCamera.value = locCamera;
    const loaiDs = [...new Set(suKien.map((s) => String(s.loai ?? '')).filter(Boolean))]
      .sort((a, b) => a.localeCompare(b, 'vi'));
    // Chỉ bỏ lựa chọn khi lượt gần nhất mọi camera đều trả thành công
    // mà loại đó thật sự không còn.
    if (loaiDaBiet && locLoai && !loaiDs.includes(locLoai)) locLoai = '';
    const hienLoai = locLoai && !loaiDs.includes(locLoai)
      ? [...loaiDs, locLoai] : loaiDs;
    oLoai.replaceChildren(
      h('option', { value: '' }, 'Mọi loại'),
      ...hienLoai.map((l) => h('option', { value: l, selected: l === locLoai }, l)));
    oLoai.value = locLoai;
  }

  function layNutSuKien(s) {
    let nut = nutTheoId.get(String(s.id));
    if (!nut) {
      nut = h('button', {
        class: 'cam-hang-su-kien', type: 'button', 'data-su-kien': s.id,
      },
      bieuTuong('camera', 20),
      h('span', { class: 'cam-loai-su-kien' }),
      h('span', { class: 'chu-phu cam-ten-su-kien' }),
      h('span', { class: 'chu-phu' }));
      nutTheoId.set(String(s.id), nut);
    }
    nut.children[1].textContent = String(s.loai ?? '');
    nut.children[2].textContent = s.tenCamera;
    nut.children[3].textContent = gioChup(s.luc);
    nut.onclick = () => {
      popupDangMo = moPopupCamera(ds, Math.max(0, ds.findIndex((t) => t.id === s.cameraId)), phatTheo,
        () => { popupDangMo = null; });
    };
    return nut;
  }

  function veThan() {
    if (!conSong()) return;
    if (!ds.length) { vungThan.replaceChildren(khoiTrongCamera()); return; }
    vungBao.replaceChildren(...(loiCamera.length
      ? [h('p', { class: 'cam-dong-bao-loi', role: 'alert' },
        `Không lấy được cảnh báo từ: ${loiCamera.join(', ')}`)]
      : []));
    const timBoDau = K.boDau(tim).toLowerCase();
    const loc = suKien.filter((s) => (!locCamera || s.cameraId === locCamera)
      && (!locLoai || String(s.loai ?? '') === locLoai)
      && (!timBoDau || K.boDau(`${s.loai ?? ''} ${s.tenCamera}`).toLowerCase().includes(timBoDau)));
    if (!loc.length) {
      vungThan.replaceChildren(trong(suKien.length
        ? 'Không thấy sự kiện nào khớp.' : 'Chưa có cảnh báo nào.'));
      return;
    }
    // Đối chiếu theo id: chỉ thêm/sửa/di chuyển/xoá đúng mục đổi,
    // nút không đổi giữ nguyên phần tử và tiêu điểm.
    const mongMuon = [];
    let nhomTruoc = null;
    for (const s of loc) {
      const nhom = nhomNgay(s.luc);
      if (nhom !== nhomTruoc) {
        let tieuDe = tieuDeTheoNhom.get(nhom);
        if (!tieuDe) {
          tieuDe = h('h2', { class: 'cam-tieu-de-ngay' }, nhom);
          tieuDeTheoNhom.set(nhom, tieuDe);
        }
        mongMuon.push(tieuDe);
        nhomTruoc = nhom;
      }
      mongMuon.push(layNutSuKien(s));
    }
    const tapMong = new Set(mongMuon);
    for (const con of [...vungThan.children]) {
      if (!tapMong.has(con)) con.remove();
    }
    mongMuon.forEach((el, i) => {
      const hienTai = vungThan.children[i];
      if (hienTai !== el) vungThan.insertBefore(el, hienTai || null);
    });
  }

  async function napSuKien() {
    // Không chồng lượt: lượt cũ về muộn không ghi đè lượt mới.
    if (dangNap || !conSong()) return;
    dangNap = true;
    const luot = ++luotNap;
    try {
      const theoId = new Map();
      const loi = [];
      let daGui = 0;
      await chaySongSong(ds.map((tb) => async () => {
        daGui++;
        try {
          for (const cb of await canhBaoCua(tb)) {
            if (cb?.id === undefined || cb?.id === null) continue;
            if (!theoId.has(String(cb.id))) {
              theoId.set(String(cb.id), {
                ...cb, cameraId: tb.id, tenCamera: tb.ten || String(cb.camera ?? tb.id),
              });
            }
          }
        } catch { loi.push(tb.ten || tb.id); }
      }), 3, () => conSong() && !document.hidden && luot === luotNap);
      if (!conSong() || luot !== luotNap) return;
      // Lượt bị gián đoạn (ẩn tab giữa chừng, chưa gửi đủ lệnh) không
      // phải căn cứ để xoá dữ liệu hay bộ lọc: giữ nguyên, chờ lượt sau.
      if (daGui < ds.length) return;
      suKien = [...theoId.values()]
        .sort((a, b) => (Date.parse(b.luc || '') || 0) - (Date.parse(a.luc || '') || 0));
      loiCamera = loi;
      // Có camera lỗi thì chưa biết loại của camera đó còn hay mất:
      // vẫn hiện sự kiện của camera khác, nhưng không xoá lựa chọn Loại.
      loaiDaBiet = loi.length === 0;
      veLoc();
      veThan();
    } finally { if (luot === luotNap) dangNap = false; }
  }

  oTim.addEventListener('input', () => { tim = oTim.value; luuLoc(); veThan(); });
  oCamera.addEventListener('change', () => { locCamera = oCamera.value; luuLoc(); veThan(); });
  oLoai.addEventListener('change', () => { locLoai = oLoai.value; luuLoc(); veThan(); });
  // Quay lại tab trình duyệt thì lấy dữ liệu ngay, không chờ hết 60 giây.
  const khiHienLai = () => { if (conSong() && !document.hidden && ds.length) napSuKien(); };
  document.addEventListener('visibilitychange', khiHienLai);

  // Thử lại trong cùng vòng đời tab: hàm dọn dưới đây vẫn là của lượt này.
  async function napBanDau() {
    vungThan.replaceChildren(h('p', { class: 'chu-phu' }, 'Đang tải sự kiện…'));
    try {
      ({ ds, phatTheo } = await napCamera());
    } catch (e) {
      if (conSong()) vungThan.replaceChildren(baoLoi(e, napBanDau));
      return;
    }
    // Đã rời trang trong lúc chờ: không vẽ, không lấy cảnh báo nữa.
    if (!conSong()) return;
    veLoc();
    await napSuKien();
    if (!conSong()) return;
    if (!hen) {
      hen = setInterval(() => { if (conSong() && !document.hidden) napSuKien(); }, 60000);
    }
  }
  await napBanDau();
  return () => {
    song = false;
    luotNap++;
    if (hen) clearInterval(hen);
    document.removeEventListener('visibilitychange', khiHienLai);
    // Rời tab đóng popup ngay: mic và hẹn chụp dừng theo sự kiện close.
    popupDangMo?.dong();
    popupDangMo = null;
  };
}
