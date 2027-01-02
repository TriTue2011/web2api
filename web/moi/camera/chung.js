// Dùng chung cho trang Camera: nạp camera, chụp ảnh, cảnh báo, popup camera.
// Chưa có luồng hình: chỉ ảnh chụp, nhãn ghi giờ chụp, không ghi «Trực tiếp».
import { h, bieuTuong, popup, trong } from '../bo-phan.js';
import { lenh } from '../thiet-bi.js';
import { taoNoi } from '../noi.js';

const K = window.Khung;

const coHanhDong = (tb, ten) => (tb?.tinh_nang || []).some((t) => t.hanh_dong === ten);

// Chỉ lấy mục có hành động chup; hơn trăm mục phụ không có tinh_nang bị bỏ.
// Loa camera là mục camera_phat, mã cam.phat_cong ứng với cam.cong.
export async function napCamera() {
  const { j } = await K.goi('api/thiet-bi?loai=camera');
  const ds = (Array.isArray(j?.thuc_the) ? j.thuc_the : [])
    .filter((t) => coHanhDong(t, 'chup'))
    .sort((a, b) => String(a.ten || '').localeCompare(String(b.ten || ''), 'vi'));
  const phatTheo = new Map();
  try {
    const r = await K.goi('api/thiet-bi?loai=camera_phat');
    for (const p of (Array.isArray(r.j?.thuc_the) ? r.j.thuc_the : [])) {
      const i = String(p.id || '').indexOf('.');
      if (i < 0) continue;
      const sau = p.id.slice(i + 1);
      if (sau.startsWith('phat_')) phatTheo.set(`${p.id.slice(0, i)}.${sau.slice(5)}`, p);
    }
  } catch { /* không có loa camera thì popup không vẽ nút Nói */ }
  return { ds, phatTheo };
}

export function khoiTrongCamera() {
  return trong('Chưa có camera nào xem được',
    h('a', { class: 'nut nut-chinh', href: '#/he-thong/module' }, 'Thêm camera'));
}

function blobTuBase64(b64, dinhDang) {
  const nhi = atob(b64);
  const byte = new Uint8Array(nhi.length);
  for (let i = 0; i < nhi.length; i++) byte[i] = nhi.charCodeAt(i);
  return new Blob([byte], { type: dinhDang || 'image/jpeg' });
}

// Chụp một ảnh: ro=true là ảnh rõ (popup), false là ảnh nhỏ (lưới).
// Giải mã xong mới trả về: ảnh hỏng thì ném lỗi, nơi gọi giữ ảnh cũ
// và giờ cũ, không thay bằng ảnh không hiện được.
export async function chupAnh(tb, ro) {
  const j = await lenh(tb.id, ro ? 'chup' : 'chup_cho_ai');
  const m = j?.trang_thai_moi || j || {};
  if (!m.anh_base64) throw new Error('Camera không trả ảnh.');
  const blob = blobTuBase64(m.anh_base64, m.dinh_dang);
  const url = URL.createObjectURL(blob);
  try {
    const thu = new Image();
    thu.src = url;
    await thu.decode();
  } catch {
    URL.revokeObjectURL(url);
    throw new Error('Ảnh camera gửi về bị hỏng.');
  }
  return { url, blob, luc: m.luc || new Date().toISOString() };
}

export async function canhBaoCua(tb) {
  const j = await lenh(tb.id, 'canh_bao_moi_nhat');
  return Array.isArray(j?.canh_bao) ? j.canh_bao : [];
}

export function gioChup(luc) {
  const t = new Date(luc || '');
  if (Number.isNaN(t.getTime())) return '';
  const hai = (n) => String(n).padStart(2, '0');
  return `${hai(t.getHours())}:${hai(t.getMinutes())}:${hai(t.getSeconds())}`;
}

// Chạy tối đa `toiDa` việc cùng lúc; conSong kiểm tra trước từng việc
// còn trong hàng đợi (rời tab/ẩn tab thì không gửi lệnh nữa).
export async function chaySongSong(viec, toiDa = 3, conSong) {
  let i = 0;
  const tho = async () => {
    while (i < viec.length) {
      if (conSong && !conSong()) return;
      await viec[i++]();
    }
  };
  await Promise.all(Array.from({ length: Math.min(toiDa, viec.length) }, tho));
}

// Popup camera: ảnh rõ lúc mở rồi mỗi 5 giây, lệnh trước chưa xong thì
// không gửi lệnh sau; đóng popup hay ẩn tab thì dừng ngay.
// khiDong(idCameraCuoi) gọi khi đóng để nơi gọi về đúng mục vừa xem.
export function moPopupCamera(ds, viTri, phatTheo, khiDong) {
  let i = Math.min(Math.max(0, viTri), Math.max(0, ds.length - 1));
  let song = true;
  let dangChup = false;
  // Yêu cầu chụp rõ ràng (Thử lại, đổi camera) đến trong lúc lệnh trước
  // chưa xong thì ghi nhớ một lần, lệnh trước xong là chụp tiếp ngay
  // cho camera đang xem; lượt hẹn 5 giây thì bỏ qua, không xếp hàng.
  let choChup = false;
  let urlHien = null;
  let blobHien = null;
  let lucHien = null;
  let idAnhHien = null; // ảnh đang hiện thuộc camera nào
  let hen = null;
  let luotCanhBao = 0;

  const anh = h('img', { class: 'cam-anh-lon', alt: '' });
  const chuGio = h('span', { class: 'chu-phu cam-gio-popup' }, '');
  const chuLoi = h('p', { class: 'chu-loi cam-loi-popup', role: 'alert', hidden: true });
  const vungCanhBao = h('div', { class: 'cam-canh-bao-popup' });
  const noi = taoNoi();
  // Chữ nút bọc trong span riêng: màn hẹp ẩn chữ, chỉ còn biểu tượng
  // kèm aria-label, hàng nút không tràn thành hai hàng.
  const nutTruoc = h('button', {
    class: 'nut', type: 'button', 'data-bam': 'camera-truoc', 'aria-label': 'Camera trước',
  }, bieuTuong('trai', 18), h('span', { class: 'cam-chu-nut-popup' }, 'Camera trước'));
  const nutSau = h('button', {
    class: 'nut', type: 'button', 'data-bam': 'camera-sau', 'aria-label': 'Camera sau',
  }, h('span', { class: 'cam-chu-nut-popup' }, 'Camera sau'), bieuTuong('phai', 18));
  const nutLuu = h('button', {
    class: 'nut', type: 'button', 'data-bam': 'luu-anh', 'aria-label': 'Lưu ảnh',
  }, bieuTuong('tai-ve', 18), h('span', { class: 'cam-chu-nut-popup' }, 'Lưu ảnh'));
  const nutToanMan = h('button', {
    class: 'nut', type: 'button', 'data-bam': 'toan-man-hinh', 'aria-label': 'Toàn màn hình',
  }, bieuTuong('phong-to', 18), h('span', { class: 'cam-chu-nut-popup' }, 'Toàn màn hình'));
  // Thử lại hiện khi chụp lỗi (ô điện thoại không có nút này).
  const nutThuLai = h('button', {
    class: 'nut', type: 'button', 'data-bam': 'thu-lai', 'aria-label': 'Thử lại', hidden: true,
  }, bieuTuong('lap', 18), h('span', { class: 'cam-chu-nut-popup' }, 'Thử lại'));
  nutThuLai.addEventListener('click', () => chup(true));
  // Lớp điều khiển nằm TRONG vùng ảnh: khi phóng kín (CSS hay toàn màn
  // hình thật) nút Thu nhỏ và dải mic vẫn trên ảnh, chạm được.
  const nutThuNho = h('button', {
    class: 'nut', type: 'button', 'data-bam': 'thu-nho', 'aria-label': 'Thu nhỏ',
  }, bieuTuong('thu-nho', 18), h('span', {}, 'Thu nhỏ'));
  const lopPhong = h('div', { class: 'cam-lop-phong', hidden: true }, nutThuNho);
  const vungAnh = h('div', { class: 'cam-vung-anh' }, anh, lopPhong);
  const than = h('div', { class: 'cam-popup-than' },
    vungAnh, chuLoi,
    h('div', { class: 'cam-hang-nut' }, nutTruoc, nutSau, nutLuu, nutToanMan, nutThuLai, noi.nut),
    noi.dai, noi.ghiChu, vungCanhBao);

  const tb = () => ds[i];

  function veDau() {
    const tieuDe = p.phanTu.querySelector('.tieu-de h2');
    if (tieuDe) tieuDe.textContent = tb()?.ten || 'Camera';
    anh.alt = tb()?.ten || 'Camera';
    chuGio.textContent = lucHien && idAnhHien === tb()?.id ? gioChup(lucHien) : '';
    const phu = p.phanTu.querySelector('.tieu-de .chu-phu');
    if (phu) phu.replaceChildren(chuGio);
    nutTruoc.disabled = ds.length < 2;
    nutSau.disabled = ds.length < 2;
    // Chỉ cho lưu khi ảnh đang hiện đúng của camera đang xem.
    nutLuu.disabled = !(blobHien && idAnhHien === tb()?.id);
    noi.datMuc(phatTheo?.get(tb()?.id) || null);
  }

  async function chup(yeuCau = false) {
    if (!song || document.hidden) return;
    if (dangChup) {
      // Không gửi chồng lệnh, nhưng cũng không nuốt yêu cầu: đổi camera
      // hay bấm Thử lại lúc lệnh cũ chưa về thì chụp tiếp khi lệnh cũ xong,
      // nếu không camera mới phải chờ tới lượt hẹn 5 giây sau.
      if (yeuCau) choChup = true;
      return;
    }
    dangChup = true;
    nutThuLai.disabled = true;
    const idLucGui = tb()?.id;
    try {
      const kq = await chupAnh(tb(), true);
      if (!song || tb()?.id !== idLucGui) { URL.revokeObjectURL(kq.url); return; }
      const cu = urlHien;
      urlHien = kq.url; blobHien = kq.blob; lucHien = kq.luc; idAnhHien = idLucGui;
      anh.src = urlHien;
      chuLoi.hidden = true;
      nutThuLai.hidden = true;
      if (cu && cu !== urlHien) URL.revokeObjectURL(cu);
      veDau();
    } catch (e) {
      if (song && tb()?.id === idLucGui) {
        chuLoi.textContent = (e && e.message) || 'Không chụp được ảnh.';
        chuLoi.hidden = false;
        nutThuLai.hidden = false;
      }
    } finally {
      dangChup = false;
      nutThuLai.disabled = false;
      if (choChup) {
        choChup = false;
        if (song && !document.hidden) chup(true);
      }
    }
  }

  async function napCanhBao() {
    const luot = ++luotCanhBao;
    const idLucGui = tb()?.id;
    try {
      const dsCb = (await canhBaoCua(tb())).slice(0, 3);
      if (!song || luot !== luotCanhBao || tb()?.id !== idLucGui) return;
      vungCanhBao.replaceChildren(...dsCb.map((cb) => h('div', { class: 'cam-dong-canh-bao' },
        bieuTuong('camera', 18),
        h('span', { class: 'cam-loai-canh-bao' }, String(cb.loai ?? '')),
        h('span', { class: 'chu-phu' }, gioChup(cb.luc)))));
    } catch {
      // Lỗi của lượt/camera cũ không xoá cảnh báo camera đang xem.
      if (song && luot === luotCanhBao && tb()?.id === idLucGui) vungCanhBao.replaceChildren();
    }
  }

  function doiCamera(buoc) {
    noi.dong();
    i = (i + buoc + ds.length) % ds.length;
    // Dọn ảnh, giờ và cảnh báo của camera trước: không hiện/lưu nhầm
    // dưới tên camera mới trong lúc chờ ảnh mới.
    if (urlHien) URL.revokeObjectURL(urlHien);
    urlHien = null; blobHien = null; lucHien = null; idAnhHien = null;
    anh.removeAttribute('src');
    chuLoi.hidden = true;
    nutThuLai.hidden = true;
    vungCanhBao.replaceChildren();
    veDau();
    chup(true);
    napCanhBao();
  }
  nutTruoc.addEventListener('click', () => doiCamera(-1));
  nutSau.addEventListener('click', () => doiCamera(1));
  nutLuu.addEventListener('click', () => {
    if (!blobHien || idAnhHien !== tb()?.id) return;
    const ten = K.boDau(String(tb()?.ten || 'camera')).toLowerCase()
      .replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '') || 'camera';
    const gio = (lucHien ? gioChup(lucHien) : gioChup(new Date())).replace(/:/g, '');
    const a = h('a', { href: urlHien, download: `${ten}-${gio}.jpg` });
    document.body.append(a); a.click(); a.remove();
  });
  // Toàn màn hình: API thật nếu có; Safari iPhone không có cho div thì
  // phóng ảnh phủ kín vùng hiển thị bằng CSS, bấm lại để thoát.
  // Cả hai đường đều đưa dải mic vào lớp trong vùng ảnh.
  let phongKin = false;
  const capNhatLopPhong = () => {
    const dangPhong = phongKin || document.fullscreenElement === vungAnh;
    lopPhong.hidden = !dangPhong;
    if (dangPhong) lopPhong.append(noi.dai);
    else than.insertBefore(noi.dai, noi.ghiChu);
  };
  const datPhongKin = (bat) => {
    phongKin = bat;
    vungAnh.classList.toggle('cam-phong-kin', bat);
    nutToanMan.setAttribute('aria-label', bat ? 'Thu nhỏ' : 'Toàn màn hình');
    nutToanMan.replaceChildren(bieuTuong(bat ? 'thu-nho' : 'phong-to', 18),
      h('span', { class: 'cam-chu-nut-popup' }, bat ? 'Thu nhỏ' : 'Toàn màn hình'));
    capNhatLopPhong();
  };
  nutThuNho.addEventListener('click', () => {
    if (document.fullscreenElement) document.exitFullscreen().catch(() => {});
    if (phongKin) datPhongKin(false);
  });
  document.addEventListener('fullscreenchange', capNhatLopPhong);
  nutToanMan.addEventListener('click', async () => {
    if (document.fullscreenElement) { document.exitFullscreen().catch(() => {}); return; }
    if (phongKin) { datPhongKin(false); return; }
    if (vungAnh.requestFullscreen) {
      try { await vungAnh.requestFullscreen(); return; } catch { /* rơi xuống CSS */ }
    }
    datPhongKin(true);
  });

  const khiAnTab = () => { if (document.hidden) { choChup = false; noi.dong(); } };
  document.addEventListener('visibilitychange', khiAnTab);

  // Nút đóng và mũi tên quay lại do khung popup lo ở mọi khổ màn,
  // trang không tự thêm hay ẩn hiện nút của khung.
  const p = popup({ ten: tb()?.ten || 'Camera', phu: ' ', than, rong: 1100 });
  p.phanTu.classList.add('cam-popup');
  veDau();
  chup(true);
  napCanhBao();
  hen = setInterval(chup, 5000);
  p.phanTu.addEventListener('close', () => {
    song = false;
    choChup = false;
    clearInterval(hen);
    document.removeEventListener('visibilitychange', khiAnTab);
    document.removeEventListener('fullscreenchange', capNhatLopPhong);
    if (phongKin) datPhongKin(false);
    noi.huy();
    if (urlHien) URL.revokeObjectURL(urlHien);
    khiDong?.(tb()?.id);
  });
  return p;
}
