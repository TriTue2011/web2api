// Cảnh nhà dùng chung. Ảnh, phim và chân robot cùng nhận một tâm bệ.
// Hạt mưa luôn vẽ trên phim; đèn nhà đổi theo giờ và thời tiết.
const DUONG_JSON = new URL('../../3d/canh.json', import.meta.url);
const BE_MAC_DINH = [0.18, 0.87, 0.30];
const TI_LE_MAC_DINH = 1672 / 941;
const BUOI_CHUAN = new Set(['binh-minh', 'ngay', 'hoang-hon', 'dem']);
const TROI_CHUAN = new Set(['quang', 'nang-gat', 'may', 'mua-phun', 'mua', 'dong', 'bao', 'suong', 'gio-ret', 'cau-vong']);
const TROI_HAT_LUON = new Set(['mua', 'dong', 'bao', 'mua-phun', 'gio-ret']);
const CANH_SANG = new Set(['ngay-mua', 'ngay-dong', 'ngay-bao', 'ngay-suong', 'ngay-mua-phun']);
const CANH_KHUYA = new Set(['dem-quang', 'dem-may', 'dem-mua', 'dem-mua-phun', 'dem-dong', 'dem-bao', 'dem-suong', 'dem-gio-ret']);
const kep = (x, a, b) => Math.max(a, Math.min(b, x));
const ngau = (a, b) => a + Math.random() * (b - a);
const laDienThoai = () => matchMedia('(pointer: coarse)').matches && (navigator.maxTouchPoints || 0) > 0 && Math.min(screen.width || 9999, screen.height || 9999) < 768;
function phut(chu) {
  const m = /^(\d{1,2}):(\d{2})$/.exec(String(chu || '').trim());
  if (!m) return null;
  const gio = Number(m[1]); const p = Number(m[2]);
  return gio <= 24 && p < 60 ? gio * 60 + p : null;
}
function trongKhoang(x, tu, den, tinhDen = false) {
  const truocDen = tinhDen ? x <= den : x < den;
  return tu <= den ? x >= tu && truocDen : x >= tu || truocDen;
}
function ngayLe(muc, ngay) {
  const tu = String(muc?.tu_ngay || '').trim();
  const den = String(muc?.den_ngay || '').trim();
  if (!/^\d{2}-\d{2}$/.test(tu) || !/^\d{2}-\d{2}$/.test(den)) return false;
  const thang = String(ngay.getMonth() + 1).padStart(2, '0');
  const ngaySo = String(ngay.getDate()).padStart(2, '0');
  return trongKhoang(`${thang}-${ngaySo}`, tu, den, true);
}
function duongTep(ten) {
  if (typeof ten !== 'string' || !ten.trim()) return '';
  try {
    const u = new URL(ten, DUONG_JSON);
    const thuMuc = new URL('./', DUONG_JSON);
    if (u.origin !== location.origin || !u.pathname.startsWith(thuMuc.pathname) || u.username || u.password) return '';
    return u.href;
  } catch { return ''; }
}
function docBe(muc) {
  if (!Array.isArray(muc?.be) || muc.be.length < 3) return BE_MAC_DINH.slice();
  const a = muc.be.slice(0, 3).map(Number);
  if (!a.every(Number.isFinite) || a[0] <= 0 || a[0] >= 1 || a[1] <= 0 || a[1] >= 1 || a[2] <= 0 || a[2] > 1) return BE_MAC_DINH.slice();
  return a;
}
function chuanHoaDs(v) {
  if (Array.isArray(v)) return v.filter((x) => x && typeof x === 'object');
  if (v && typeof v === 'object') return Object.entries(v).map(([ma, muc]) => (muc && typeof muc === 'object' ? { ma, ...muc } : { ma }));
  return [];
}
function phuKin(w, h, tiLe, be, dich) {
  const [bx, by, bw] = be;
  const doc = !!dich.doc;
  const giua = dich.giua === true ? 1 : kep(Number(dich.giua) || 0, 0, 1);
  const x = kep(dich.x, 0, w); const y = kep(dich.y, 0, h);
  const nen = Math.max(w, x / bx, (w - x) / (1 - bx), y * tiLe / by);
  const rongDoc = Math.max(nen, Math.min(h * 0.75 * tiLe, w * 0.94 / bw));
  // Bệ sát đáy ảnh mà phủ kín tới đáy màn thì phải phóng tới 9 lần, nền nhoè hết: chỉ phóng
  // vừa đủ, phần sàn còn thiếu dưới bệ để mặt nạ mờ dần vào nền tối.
  const rongGiua = Math.max(nen, h * tiLe, Math.min((h - y) * tiLe / (1 - by), h * tiLe * 1.15));
  // Nội suy liên tục (theo log để tốc độ phóng đều) thay vì nhảy khi giua đổi.
  const rong = doc ? Math.exp(Math.log(rongDoc) + (Math.log(rongGiua) - Math.log(rongDoc)) * giua) : rongGiua;
  const cao = rong / tiLe;
  const lechX = kep(bx * rong - x, 0, Math.max(0, rong - w));
  const lechY = by * cao - y;
  return { x: bx * rong - lechX, y: by * cao - lechY, rong: bw * rong, caoAnh: cao, tren: -lechY, ngang: rong > w + 0.01 ? 100 * lechX / (rong - w) : 50, day: cao - lechY, doc, giua };
}

export function canh(khung, tuyChon = {}) {
  if (!khung) return { dat() {}, capNhat() {}, huy() {}, layBe: () => BE_MAC_DINH.slice() };
  const giam = tuyChon.giam ?? matchMedia('(prefers-reduced-motion: reduce)').matches;
  const mang = navigator.connection;
  const tietKiem = !!mang?.saveData || /(^|-)2g$/.test(mang?.effectiveType || '');
  const duocPhim = !giam && !tietKiem;
  const dungNghe = new AbortController();
  const nghe = (vat, ten, ham) => vat.addEventListener(ten, ham, { signal: dungNghe.signal });
  let song = true; let duLieu = null;
  let gioMuon = tuyChon.gio; let troiMuon = tuyChon.troi;
  let buoiHien = gioMuon === 'khuya' ? 'dem' : (BUOI_CHUAN.has(gioMuon) ? gioMuon : 'dem');
  let troiHien = TROI_CHUAN.has(troiMuon) ? troiMuon : 'quang';
  let beHien = BE_MAC_DINH.slice(); let khoaCanh = ''; let soAnh = 0;
  let anhHien = null; let anhCho = null; let anhCu = null; let henBoAnh = 0;
  let phim = null; let duongPhim = ''; let phimDaChay = false;
  let hieuUngMuon = ''; let hieuUngHien = ''; let phimDungTroi = false;
  let w = 1; let h = 1; let tinBe = null;
  let denHien = ''; let denCho = null; let soDen = 0;
  // Đích bệ đang hiển thị (đã nội suy) và đích thô mới nhất từ viTri().
  // Nội suy cả x, y, cao lẫn giua: chỉ nội suy giua thì x/y/cao nhảy ngay ở
  // khung đầu, còn rongDoc/rongGiua phụ thuộc x/y nên cảnh vẫn giật phóng.
  // cao là chiều cao robot do viTri() tính; phải giữ xuyên suốt tới doiBe,
  // thiếu nó thì datBe() nhận NaN và bỏ qua mọi lần cập nhật.
  let dichHien = null; let dichTu = null; let dichDen = null; let dichLuc = 0; let henGiua = 0;
  if (!khung.id) khung.id = 'canh';
  if (getComputedStyle(khung).position === 'static') khung.style.position = 'relative';
  khung.style.overflow = 'hidden';
  khung.style.backgroundColor = 'var(--nen)';
  khung.style.isolation = 'isolate';
  khung.setAttribute('aria-hidden', 'true');
  khung.dataset.gio = buoiHien; khung.dataset.troi = troiHien;
  khung.dataset.be = beHien.join(','); khung.dataset.den = '';
  const moDan = giam ? 'none' : 'opacity 1.5s ease';
  function taoLop(the, tang) {
    const e = document.createElement(the);
    e.setAttribute('aria-hidden', 'true');
    Object.assign(e.style, { position: 'absolute', left: '0', top: '0', width: '100%', height: '100%', pointerEvents: 'none', objectFit: 'cover', zIndex: String(tang) });
    return e;
  }
  const vai = taoLop('canvas', 4);
  khung.append(vai);
  const truoc = tuyChon.truoc && tuyChon.truoc.tagName === 'CANVAS' ? tuyChon.truoc : null;
  if (truoc) truoc.style.pointerEvents = 'none';
  let ve = null; let veTruoc = null;
  try { ve = vai.getContext('2d'); } catch { /* Chỉ hiện cảnh. */ }
  try { veTruoc = truoc?.getContext('2d'); } catch { /* Lớp gần vẽ chung. */ }
  const mau = getComputedStyle(khung);
  const layMau = (ten) => mau.getPropertyValue(ten).trim() || 'white';
  const bangMau = { nuoc: layMau('--phu'), sang: layMau('--chu'), xanh: layMau('--nhan-chu'), nang: layMau('--cam'), la: layMau('--luc'), toi: layMau('--nen') };
  function dichBe() {
    const [bx, by] = beHien; const doc = w < h;
    const macDinh = { x: doc ? w / 2 : bx * w, y: doc && tuyChon.dangNhap ? h * 0.47 : by * h, cao: h * 0.52, doc: doc && !!tuyChon.dangNhap, giua: false };
    if (typeof tuyChon.viTri !== 'function') return macDinh;
    try {
      const d = tuyChon.viTri({ rong: w, cao: h, be: beHien.slice() });
      if (d && Number.isFinite(d.x) && Number.isFinite(d.y)) return { ...macDinh, ...d };
    } catch { /* Dùng mặc định. */ }
    return macDinh;
  }
  const chuanDich = (d) => ({ x: d.x, y: d.y, cao: Number.isFinite(d.cao) && d.cao > 0 ? d.cao : h * 0.52, doc: !!d.doc, giua: d.giua === true ? 1 : kep(Number(d.giua) || 0, 0, 1), lau: Number(d.lau) > 0 ? Number(d.lau) : 350 });
  function datViTriBe() {
    if (!song) return;
    const dichTho = chuanDich(dichBe());
    if (!dichHien || giam) {
      dichHien = dichTho; dichDen = dichTho; dichTu = dichTho;
      if (henGiua) { cancelAnimationFrame(henGiua); henGiua = 0; }
    } else if (dichTho.x !== dichDen.x || dichTho.y !== dichDen.y || dichTho.cao !== dichDen.cao || dichTho.giua !== dichDen.giua || dichTho.doc !== dichDen.doc) {
      // Đổi bố cục (vd dời về giữa khi đăng nhập đúng): bắt đầu từ đúng
      // vị trí đang thấy, kể cả khi đang dở một đoạn nội suy trước.
      // Đổi cỡ màn thuần tuý cũng qua đây nhưng đích mới tỉ lệ theo màn
      // nên nội suy 350ms vẫn dính bệ, không nhảy.
      dichTu = { ...dichHien }; dichDen = dichTho; dichLuc = performance.now();
      if (!henGiua) {
        const buoc = () => {
          henGiua = 0;
          if (!song) return;
          datViTriBe();
          if (song && dichHien !== dichDen) henGiua = requestAnimationFrame(buoc);
        };
        henGiua = requestAnimationFrame(buoc);
      }
    }
    if (dichHien !== dichDen) {
      const t = kep((performance.now() - dichLuc) / (dichDen.lau || 350), 0, 1);
      const em = t * t * (3 - 2 * t);
      dichHien = t >= 1 ? dichDen : {
        x: dichTu.x + (dichDen.x - dichTu.x) * em,
        y: dichTu.y + (dichDen.y - dichTu.y) * em,
        cao: dichTu.cao + (dichDen.cao - dichTu.cao) * em,
        doc: dichTu.doc || dichDen.doc,
        giua: dichTu.giua + (dichDen.giua - dichTu.giua) * em,
      };
    }
    const dich = dichHien;
    if (anhCu) datLop(anhCu, dich);
    if (anhCho) datLop(anhCho, dich);
    if (denCho) datLop(denCho, dich);
    khung.querySelectorAll('.lop-den').forEach((e) => datLop(e, dich));
    const pAnh = datLop(anhHien, dich);
    const pPhim = phim ? datLop(phim, dich) : null;
    const p = phimDaChay && pPhim ? pPhim : pAnh;
    tinBe = { x: p.x, y: p.y, cao: dich.cao, rong: p.rong };
    khung.dataset.be = beHien.join(',');
    khung.dataset.beX = String(Math.round(p.x));
    khung.dataset.beY = String(Math.round(p.y));
    khung.style.setProperty('--be-x', `${p.x}px`);
    khung.style.setProperty('--be-y', `${p.y}px`);
    khung.style.setProperty('--be-w', `${p.rong}px`);
    if (typeof tuyChon.doiBe === 'function') {
      try { tuyChon.doiBe(beHien.slice(), { ...tinBe }); } catch { /* Cảnh vẫn chạy. */ }
    }
  }
  function tiLeLop(e) {
    if (!e) return TI_LE_MAC_DINH;
    if (e.tagName === 'VIDEO' && e.videoWidth && e.videoHeight) return e.videoWidth / e.videoHeight;
    if (e.naturalWidth && e.naturalHeight) return e.naturalWidth / e.naturalHeight;
    return TI_LE_MAC_DINH;
  }
  function datLop(e, dich) {
    const p = phuKin(w, h, tiLeLop(e), beHien, dich);
    if (!e) return p;
    e.style.height = `${p.caoAnh}px`; e.style.top = `${p.tren}px`;
    e.style.objectPosition = `${p.ngang}% 50%`;
    if (p.day < h - 1) {
      const batDau = kep((p.y - p.tren) / p.caoAnh * 100 + 3, 0, 99);
      const matNa = `linear-gradient(to bottom, black ${batDau}%, transparent 100%)`;
      e.style.maskImage = matNa; e.style.webkitMaskImage = matNa;
    } else { e.style.maskImage = 'none'; e.style.webkitMaskImage = 'none'; }
    return p;
  }
  function docCo() { const r = khung.getBoundingClientRect(); w = Math.max(1, r.width); h = Math.max(1, r.height); }
  function capNhat() { docCo(); datViTriBe(); return tinBe ? { ...tinBe } : null; }
  function boAnhCu() { clearTimeout(henBoAnh); henBoAnh = 0; if (anhCu) { anhCu.remove(); anhCu = null; } }
  function hienAnh(duong) {
    const so = ++soAnh;
    if (anhCho) { anhCho.onload = null; anhCho.onerror = null; anhCho.remove(); anhCho = null; }
    if (!duong) return;
    if (anhHien?.dataset.duong === duong) { boAnhCu(); anhHien.style.opacity = '1'; datViTriBe(); return; }
    const tam = taoLop('img', 1);
    tam.alt = ''; tam.decoding = 'async'; tam.draggable = false;
    tam.dataset.duong = duong; tam.style.opacity = '0';
    anhCho = tam; khung.insertBefore(tam, vai); datLop(tam, dichHien || chuanDich(dichBe()));
    let daXong = false;
    const xong = () => {
      if (daXong || !song || so !== soAnh || anhCho !== tam || !tam.naturalWidth) return;
      daXong = true; tam.onload = null; tam.onerror = null;
      boAnhCu(); anhCu = anhHien; anhHien = tam; anhCho = null;
      datViTriBe();
      if (giam || !anhCu) { tam.style.transition = 'none'; tam.style.opacity = '1'; boAnhCu(); return; }
      anhCu.style.zIndex = '0'; anhCu.style.opacity = '1';
      tam.style.transition = moDan; void tam.offsetWidth; tam.style.opacity = '1';
      henBoAnh = setTimeout(() => { if (song && so === soAnh) boAnhCu(); }, 1550);
    };
    tam.onload = xong;
    tam.onerror = () => {
      if (!song || so !== soAnh) return;
      tam.remove(); anhCho = null;
      const macDinh = duongTep('nen-nha.webp');
      if (!anhHien && duong !== macDinh) hienAnh(macDinh);
    };
    tam.src = duong;
    if (tam.complete && tam.naturalWidth) xong();
  }
  // Đèn nhà: lớp phủ trên phim, dưới hạt, cùng khung với phim.
  function henBoDen(e) {
    clearTimeout(e._henBoDen);
    e.dataset.boDen = '1';
    e._henBoDen = setTimeout(() => { if (e.dataset.boDen === '1') e.remove(); }, giam ? 0 : 1550);
  }
  function giuDen(e) { clearTimeout(e._henBoDen); e._henBoDen = 0; delete e.dataset.boDen; }
  function tanDenCu(tru = null) {
    khung.querySelectorAll('.lop-den').forEach((e) => {
      if (e === tru) return;
      e.style.transition = moDan; e.style.opacity = '0'; henBoDen(e);
    });
  }
  function datDen(buoi, troi, ngay) {
    const khoa = `${buoi}-${troi}`;
    const phutNgay = ngay.getHours() * 60 + ngay.getMinutes();
    const gioKhuya = gioMuon === 'khuya' || phutNgay >= 23 * 60 || phutNgay < 4 * 60 + 30;
    let loai = '';
    if (CANH_SANG.has(khoa)) loai = 'sang';
    else if (CANH_KHUYA.has(khoa) && gioKhuya) loai = 'khuya';
    const so = ++soDen;
    if (!loai) {
      tanDenCu();
      denCho = null; denHien = ''; khung.dataset.den = '';
      return;
    }
    const duong = duongTep(`den/${khoa}-${loai}.webp`);
    if (!duong) { tanDenCu(); denCho = null; denHien = ''; khung.dataset.den = ''; return; }
    const dangCo = khung.querySelector(`.lop-den[data-duong="${CSS.escape(duong)}"]`);
    if (dangCo) {
      giuDen(dangCo);
      dangCo.style.transition = moDan; dangCo.style.opacity = '1';
      tanDenCu(dangCo);
      denCho = null; denHien = loai; khung.dataset.den = loai; datViTriBe(); return;
    }
    const img = taoLop('img', 3);
    img.className = 'lop-den'; img.alt = ''; img.decoding = 'async'; img.draggable = false;
    img.dataset.duong = duong; img.style.opacity = '0';
    img.style.mixBlendMode = loai === 'sang' ? 'screen' : 'multiply';
    img.style.transition = moDan;
    denCho = img;
    khung.insertBefore(img, vai);
    datLop(img, dichHien || chuanDich(dichBe()));
    img.onload = () => {
      if (!song || so !== soDen || denCho !== img || !img.naturalWidth) return;
      datViTriBe();
      void img.offsetWidth;
      img.style.opacity = '1';
      denHien = loai; khung.dataset.den = loai;
      tanDenCu(img);
      denCho = null;
    };
    img.onerror = () => {
      if (!song || so !== soDen || denCho !== img) return;
      img.remove(); denCho = null;
      tanDenCu();
      denHien = ''; khung.dataset.den = '';
    };
    img.src = duong;
    if (img.complete && img.naturalWidth) img.onload();
  }
  const hieuUngCanVe = () => (phimDaChay && phimDungTroi && !TROI_HAT_LUON.has(hieuUngMuon) ? '' : hieuUngMuon);
  function dungPhim() {
    phimDaChay = false; duongPhim = '';
    if (!phim) return;
    const cu = phim; phim = null;
    cu.pause(); cu.removeAttribute('src');
    try { cu.load(); } catch { /* Đã gỡ. */ }
    cu.remove();
  }
  function chayPhim(p) {
    if (!song || !p || phim !== p || document.hidden) return;
    try {
      p.play().catch(() => {
        if (song && phim === p && !document.hidden) { phimDaChay = false; p.style.opacity = '0'; datHieuUng(hieuUngMuon); }
      });
    } catch { phimDaChay = false; p.style.opacity = '0'; datHieuUng(hieuUngMuon); }
  }
  function hienPhim(ten) {
    const duong = duocPhim ? duongTep(ten) : '';
    if (!duong) { dungPhim(); datHieuUng(hieuUngMuon); datViTriBe(); return; }
    if (phim && duong === duongPhim) { datHieuUng(hieuUngCanVe()); chayPhim(phim); return; }
    dungPhim();
    const p = taoLop('video', 2);
    phim = p; duongPhim = duong;
    p.muted = true; p.defaultMuted = true; p.loop = true; p.playsInline = true;
    p.autoplay = !document.hidden; p.preload = document.hidden ? 'none' : 'auto';
    p.disablePictureInPicture = true;
    p.setAttribute('muted', ''); p.setAttribute('playsinline', '');
    p.tabIndex = -1; p.style.opacity = '0'; p.style.transition = moDan;
    p.addEventListener('loadedmetadata', () => { if (song && phim === p) datViTriBe(); });
    p.addEventListener('playing', () => {
      if (!song || phim !== p) return;
      if (document.hidden) { p.pause(); return; }
      phimDaChay = true; datViTriBe(); p.style.opacity = '1';
      datHieuUng(hieuUngCanVe());
    });
    p.addEventListener('error', () => {
      if (!song || phim !== p) return;
      dungPhim(); datViTriBe(); datHieuUng(hieuUngMuon);
    });
    khung.insertBefore(p, vai);
    datViTriBe(); datHieuUng(hieuUngMuon);
    p.src = duong;
    if (!document.hidden) chayPhim(p);
  }
  let hat = []; let toe = []; let khungVe = 0; let lanCuoi = 0;
  let chopLuc = -Infinity; let chopToi = Infinity;
  function taoHat() {
    hat = []; toe = [];
    if (!ve || giam || !hieuUngHien) return;
    const rong = vai.width; const cao = vai.height;
    const dienThoai = laDienThoai();
    const tran = dienThoai ? 450 : 900;
    const matDo = { mua: 1600, dong: 1200, bao: 1200, 'mua-phun': 1800 }[hieuUngHien];
    const soMua = matDo ? Math.min(tran, Math.max(24, Math.round(w * h / matDo))) : 0;
    const them = (n, tao, tranRieng = 160) => {
      for (let i = 0; i < n && hat.length < tranRieng; i += 1) {
        const p = tao(i);
        if (p && Number.isFinite(p.x) && Number.isFinite(p.y)) hat.push(p);
      }
    };
    const mua = (n, toc, xien) => {
      for (let i = 0; i < n; i += 1) {
        const lop = i % 20 < 9 ? 0 : (i % 20 < 16 ? 1 : 2);
        const he = [0.55, 0.8, 1.15][lop];
        const dai = lop === 0 ? ngau(10, 14) : (lop === 1 ? ngau(15, 20) : ngau(21, 26));
        const vy = toc * he * ngau(0.75, 1.25);
        let vx = xien * he * ngau(0.7, 1.3);
        if (hieuUngHien === 'bao') vx = vy * Math.tan(ngau(35, 50) * Math.PI / 180);
        hat.push({ loai: 'mua', lop, x: ngau(-60, rong), y: ngau(-cao, cao), vx, vy, dai, a: lop === 0 ? ngau(0.25, 0.38) : (lop === 1 ? ngau(0.4, 0.55) : ngau(0.55, 0.7)), net: [1, 1.3, 1.8][lop], daToe: false });
      }
    };
    // Lá có trần riêng: mưa đạt trần không được chặn lá.
    const la = (n, bao) => them(n, () => ({ loai: 'la', lop: 1, x: ngau(0, rong), y: ngau(-cao, cao), vx: bao ? ngau(130, 260) : ngau(30, 90), vy: ngau(14, 42), r: ngau(3, 7), goc: ngau(0, Math.PI * 2), quay: ngau(-2, 2), mau: bao ? bangMau.la : bangMau.nang, a: ngau(0.35, 0.8) }), hat.length + n);
    switch (hieuUngHien) {
      case 'mua-phun':
        for (let i = 0; i < soMua; i += 1) {
          const lop = i % 3;
          hat.push({ loai: 'phun', lop, x: ngau(0, rong), y: ngau(0, cao), vx: ngau(-8, 14), vy: ngau(18, 55) * [0.6, 0.85, 1.15][lop], r: ngau(0.8, 2), a: ngau(0.25, 0.6), pha: ngau(0, 6.28), dai: ngau(5, 9), net: 1 });
        }
        break;
      case 'mua': mua(soMua, 620, 130); break;
      case 'dong': mua(soMua, 900, 220); chopToi = Math.max(performance.now() + ngau(2000, 8000), chopLuc + 8000); break;
      case 'bao': mua(soMua, 760, 560); la(Math.min(dienThoai ? 36 : 60, Math.round(w * h / 30000)), true); break;
      case 'suong':
        them(24, (i) => ({ loai: 'suong', lop: i % 3, x: ngau(-rong * 0.3, rong), y: cao * ngau(0.35, 0.95), r: ngau(rong * 0.18, rong * 0.4), vx: [6, 13, 24][i % 3], a: ngau(0.05, 0.13) }));
        break;
      case 'gio-ret': la(Math.min(120, Math.max(18, Math.round(w * h / 12000))), false); break;
      case 'may': them(14, () => ({ loai: 'may', lop: 0, x: ngau(-rong * 0.2, rong), y: cao * ngau(0.02, 0.4), r: ngau(40, 130), vx: ngau(5, 16), a: ngau(0.05, 0.14) })); break;
      case 'cau-vong': them(70, () => ({ loai: 'lap', lop: 0, x: ngau(0, rong), y: ngau(0, cao * 0.85), r: ngau(0.8, 2.2), pha: ngau(0, 6.28), a: ngau(0.3, 0.9) })); break;
      case 'nang-gat': case 'quang':
        if (buoiHien === 'dem') them(120, () => ({ loai: 'sao', lop: 0, x: ngau(0, rong), y: ngau(0, cao * 0.65), r: ngau(0.6, 1.8), pha: ngau(0, 6.28), a: ngau(0.3, 0.95) }));
        else them(26, () => ({ loai: 'nang', lop: 0, x: ngau(0, rong), y: ngau(0, cao), r: ngau(1, 2.6), pha: ngau(0, 6.28), a: ngau(0.08, 0.28) }));
        break;
      default: break;
    }
  }
  function manMo(ctx, mauVe, doMo, rong, cao) {
    const g = ctx.createLinearGradient(0, cao * 0.35, 0, cao);
    g.addColorStop(0, 'transparent'); g.addColorStop(1, mauVe);
    ctx.globalAlpha = doMo; ctx.fillStyle = g; ctx.fillRect(0, 0, rong, cao); ctx.globalAlpha = 1;
  }
  function veHat(bayGio) {
    khungVe = 0;
    if (!song || document.hidden || !hieuUngHien || giam || !ve) return;
    const dienThoai = laDienThoai();
    if (dienThoai && bayGio - lanCuoi < 33 && lanCuoi) { khungVe = requestAnimationFrame(veHat); return; }
    const dt = kep((bayGio - lanCuoi) / 1000 || 0.016, 0, 0.05);
    lanCuoi = bayGio;
    const rong = vai.width; const cao = vai.height; const t = bayGio / 1000;
    const heDiem = rong / Math.max(1, w); // điểm canvas trên một điểm CSS
    const conBao = hieuUngHien === 'bao' ? 0.72 + 0.28 * Math.sin(t * Math.PI * 2 / 4.5) : 1;
    ve.clearRect(0, 0, rong, cao); ve.globalAlpha = 1;
    if (veTruoc && truoc) veTruoc.clearRect(0, 0, truoc.width, truoc.height);
    if (hieuUngHien === 'mua-phun' || hieuUngHien === 'suong') manMo(ve, bangMau.nuoc, hieuUngHien === 'suong' ? 0.20 : 0.10, rong, cao);
    if (hieuUngHien === 'cau-vong') {
      ve.lineWidth = Math.max(3, cao * 0.012); ve.globalAlpha = 0.17;
      [bangMau.nang, bangMau.sang, bangMau.la, bangMau.xanh].forEach((m, i) => {
        ve.strokeStyle = m; ve.beginPath();
        ve.arc(rong * 0.5, cao * 1.02, cao * (0.86 - i * 0.016), Math.PI, 2 * Math.PI); ve.stroke();
      });
      ve.globalAlpha = 1;
    }
    if ((hieuUngHien === 'nang-gat' || hieuUngHien === 'quang') && buoiHien !== 'dem') {
      const manh = hieuUngHien === 'nang-gat';
      const g = ve.createLinearGradient(0, 0, rong * 0.7, cao);
      g.addColorStop(0, bangMau.nang); g.addColorStop(1, 'transparent');
      ve.globalAlpha = manh ? 0.16 : 0.08; ve.fillStyle = g; ve.fillRect(0, 0, rong, cao); ve.globalAlpha = 1;
    }
    if (hieuUngHien === 'dong') {
      if (bayGio >= chopToi && bayGio - chopLuc >= 8000) { chopLuc = bayGio; chopToi = bayGio + ngau(8000, 16000); }
      const qua = bayGio - chopLuc;
      if (qua >= 0 && qua < 140) { ve.fillStyle = bangMau.sang; ve.globalAlpha = 0.13 * (1 - qua / 140); ve.fillRect(0, 0, rong, cao); ve.globalAlpha = 1; }
    }
    for (const p of hat) {
      if (p.loai === 'mua' || p.loai === 'phun') {
        const heCon = p.loai === 'mua' ? conBao : 1;
        p.x += p.vx * heCon * heDiem * dt; p.y += p.vy * heDiem * dt;
        if (p.y >= cao * 0.80 && !p.daToe && toe.length < (dienThoai ? 50 : 90) && (p.lop === 2 || Math.random() < 0.5)) {
          p.daToe = true;
          toe.push({ x: p.x, y: Math.min(p.y, cao - 2), r: 2, a: p.a, lop: p.lop });
        }
        if (p.y > cao + 30) { p.y = ngau(-60, -10); p.x = ngau(-60, rong); p.daToe = false; }
        if (p.x > rong + 60) p.x = -60;
        if (p.x < -80) p.x = rong + 20;
      } else if (p.loai === 'la') {
        p.x += p.vx * conBao * heDiem * dt; p.y += (p.vy + Math.sin(t * 2 + p.goc) * 16) * heDiem * dt; p.goc += p.quay * dt;
        if (p.x > rong + 20 || p.y > cao + 20) { p.x = ngau(-rong * 0.3, 0); p.y = ngau(0, cao * 0.7); }
      } else if (p.loai === 'suong' || p.loai === 'may') {
        p.x += p.vx * heDiem * dt; if (p.x - p.r > rong) p.x = -p.r;
      }
    }
    for (let lop = 0; lop < 3; lop += 1) {
      const ctx = lop === 2 && veTruoc ? veTruoc : ve;
      const tiLeX = lop === 2 && truoc ? truoc.width / rong : 1;
      const tiLeY = lop === 2 && truoc ? truoc.height / cao : 1;
      ctx.strokeStyle = bangMau.nuoc;
      ctx.lineWidth = [1, 1.3, 1.8][lop] * heDiem * tiLeX;
      ctx.globalAlpha = [0.32, 0.48, 0.62][lop];
      ctx.beginPath();
      let coNet = false;
      for (const p of hat) {
        if ((p.loai !== 'mua' && p.loai !== 'phun') || p.lop !== lop) continue;
        if (hieuUngHien === 'bao' && Math.random() > conBao + 0.25) continue;
        const vx = p.vx * conBao; const vy = p.vy;
        const dai = (p.dai || 12) * heDiem; const doDai = Math.hypot(vx, vy) || 1;
        ctx.moveTo(p.x * tiLeX, p.y * tiLeY);
        ctx.lineTo((p.x - vx / doDai * dai) * tiLeX, (p.y - vy / doDai * dai) * tiLeY);
        coNet = true;
      }
      if (coNet) ctx.stroke();
      ctx.globalAlpha = 1;
    }
    toe = toe.filter((v) => v.a > 0.02);
    for (const v of toe) {
      v.r += dt * 22; v.a -= dt * 1.6;
      const ctx = v.lop === 2 && veTruoc ? veTruoc : ve;
      const tiLeX = v.lop === 2 && truoc ? truoc.width / rong : 1;
      const tiLeY = v.lop === 2 && truoc ? truoc.height / cao : 1;
      ctx.strokeStyle = bangMau.nuoc; ctx.lineWidth = heDiem * tiLeX;
      ctx.globalAlpha = kep(v.a, 0, 0.7);
      ctx.beginPath(); ctx.ellipse(v.x * tiLeX, v.y * tiLeY, v.r * heDiem * tiLeX, v.r * 0.32 * heDiem * tiLeY, 0, 0, 6.29); ctx.stroke();
      ctx.globalAlpha = 1;
    }
    for (const p of hat) {
      if (p.loai === 'mua' || p.loai === 'phun') continue;
      ve.globalAlpha = kep(p.a, 0, 1);
      if (p.loai === 'la') {
        ve.save(); ve.translate(p.x, p.y); ve.rotate(p.goc); ve.fillStyle = p.mau;
        ve.beginPath(); ve.ellipse(0, 0, p.r * heDiem, p.r * 0.45 * heDiem, 0, 0, 6.29); ve.fill(); ve.restore();
      } else if (p.loai === 'suong' || p.loai === 'may') {
        if (![p.x, p.y, p.r].every(Number.isFinite) || p.r <= 0) continue;
        const g = ve.createRadialGradient(p.x, p.y, 0, p.x, p.y, p.r);
        g.addColorStop(0, p.loai === 'may' ? bangMau.sang : bangMau.nuoc); g.addColorStop(1, 'transparent');
        ve.fillStyle = g; ve.beginPath(); ve.ellipse(p.x, p.y, p.r, p.r * 0.36, 0, 0, 6.29); ve.fill();
      } else {
        ve.globalAlpha = kep(p.a * (0.55 + 0.45 * Math.sin(t * 2.2 + p.pha)), 0, 1);
        ve.fillStyle = p.loai === 'nang' ? bangMau.nang : bangMau.sang;
        ve.beginPath(); ve.arc(p.x, p.y, p.r * heDiem, 0, 6.29); ve.fill();
      }
    }
    ve.globalAlpha = 1;
    khungVe = requestAnimationFrame(veHat);
  }
  function chayHieuUng() {
    if (khungVe) cancelAnimationFrame(khungVe);
    khungVe = 0;
    if (!ve) return;
    ve.clearRect(0, 0, vai.width, vai.height);
    if (veTruoc && truoc) veTruoc.clearRect(0, 0, truoc.width, truoc.height);
    if (song && !giam && hieuUngHien && !document.hidden) { lanCuoi = performance.now(); khungVe = requestAnimationFrame(veHat); }
  }
  function datHieuUng(ten) {
    const moi = giam ? '' : (ten || '');
    if (moi === hieuUngHien) return;
    hieuUngHien = moi; taoHat(); chayHieuUng();
  }
  function doiCo() {
    if (!song) return;
    docCo();
    const tiLe = Math.min(1.5, window.devicePixelRatio || 1);
    const rong = Math.max(1, Math.round(w * tiLe));
    const cao = Math.max(1, Math.round(h * tiLe));
    if (vai.width !== rong || vai.height !== cao) { vai.width = rong; vai.height = cao; taoHat(); chayHieuUng(); }
    if (truoc && (truoc.width !== rong || truoc.height !== cao)) { truoc.width = rong; truoc.height = cao; }
    datViTriBe();
  }
  const dsBuoi = () => chuanHoaDs(duLieu?.buoi);
  const dsTroi = () => chuanHoaDs(duLieu?.troi);
  const mucTroi = (ma) => dsTroi().find((t) => t?.ma === ma);
  function buoiTheoGio(ngay) {
    const gio = ngay.getHours() * 60 + ngay.getMinutes();
    for (const b of dsBuoi()) {
      if (!b || typeof b.ma !== 'string') continue;
      let tu = phut(b.tu); let den = phut(b.den);
      const mua = b.theo_mua;
      if (mua && trongKhoang(ngay.getMonth() + 1, Number(mua.tu_thang), Number(mua.den_thang), true)) { tu = phut(mua.tu) ?? tu; den = phut(mua.den) ?? den; }
      if (tu !== null && den !== null && trongKhoang(gio, tu, den)) return b.ma;
    }
    return 'dem';
  }
  function troiDaLuu() {
    try {
      const j = JSON.parse(localStorage.getItem('troi_ngoai') || 'null');
      const tuoi = Date.now() - Number(j?.luc);
      if (Number.isFinite(tuoi) && tuoi >= 0 && tuoi < 3 * 3600000 && (mucTroi(j?.ma) || TROI_CHUAN.has(j?.ma))) return j.ma;
    } catch { /* Trời quang. */ }
    return 'quang';
  }
  function chonCanh(buoi, troi, ngay) {
    const ds = chuanHoaDs(duLieu?.phim);
    const muc = mucTroi(troi);
    const gan = Array.isArray(muc?.gan) ? muc.gan : [];
    for (const ma of [...new Set([troi, ...gan, 'quang'])]) {
      const hop = ds.filter((m) => m?.buoi === buoi && m?.troi === ma);
      const chon = hop.find((m) => ngayLe(m, ngay)) || hop.find((m) => !m.tu_ngay && !m.den_ngay);
      if (chon) return { muc: chon, dungTroi: ma === troi };
    }
    return { muc: null, dungTroi: false };
  }
  function apDung() {
    if (!song) return;
    const ngay = new Date();
    const buoi = gioMuon === 'khuya' ? 'dem'
      : ((BUOI_CHUAN.has(gioMuon) || dsBuoi().some((b) => b?.ma === gioMuon)) ? gioMuon : buoiTheoGio(ngay));
    const troi = (TROI_CHUAN.has(troiMuon) || mucTroi(troiMuon)) ? troiMuon : troiDaLuu();
    const { muc, dungTroi } = chonCanh(buoi, troi, ngay);
    const buoiMuc = dsBuoi().find((b) => b?.ma === buoi);
    const anh = duongTep(muc?.anh || buoiMuc?.anh || 'nen-nha.webp') || duongTep('nen-nha.webp');
    const beMoi = docBe(muc);
    const hieuUng = mucTroi(troi)?.hieu_ung ?? troi;
    const phutNgay = ngay.getHours() * 60 + ngay.getMinutes();
    const gioKhuya = gioMuon === 'khuya' || phutNgay >= 23 * 60 || phutNgay < 4 * 60 + 30;
    const khoa = JSON.stringify([buoi, troi, muc?.tep || '', anh, hieuUng, beMoi, dungTroi, gioKhuya]);
    const troiCu = troiHien;
    buoiHien = buoi; troiHien = troi;
    khung.dataset.gio = buoiHien; khung.dataset.troi = troiHien;
    if (troiCu !== troiHien || !khoaCanh) {
      try { tuyChon.doiTroi?.(troiHien); } catch { /* Tiếng không chặn cảnh. */ }
    }
    if (khoa === khoaCanh) { datViTriBe(); return; }
    khoaCanh = khoa; beHien = beMoi;
    khung.dataset.be = beHien.join(',');
    hieuUngMuon = hieuUng;
    phimDungTroi = dungTroi && !!muc?.tep;
    datViTriBe(); hienAnh(anh); hienPhim(muc?.tep || ''); datDen(buoi, troi, ngay);
    taoHat(); chayHieuUng();
  }
  function anHien() {
    if (!song) return;
    if (document.hidden) { if (khungVe) cancelAnimationFrame(khungVe); khungVe = 0; phim?.pause(); }
    else { apDung(); chayPhim(phim); chayHieuUng(); }
  }
  nghe(document, 'visibilitychange', anHien);
  nghe(window, 'storage', (e) => { if (e.key === 'troi_ngoai' && !TROI_CHUAN.has(troiMuon) && !mucTroi(troiMuon)) apDung(); });
  let theoDoiCo = null;
  if (typeof ResizeObserver === 'function') { theoDoiCo = new ResizeObserver(doiCo); theoDoiCo.observe(khung); }
  else nghe(window, 'resize', doiCo);
  doiCo(); apDung();
  const henPhut = setInterval(apDung, 60000);
  const dungDoc = new AbortController();
  fetch(DUONG_JSON, { cache: 'no-cache', credentials: 'same-origin', signal: dungDoc.signal })
    .then((r) => (r.ok ? r.json() : null))
    .then((j) => { if (!song || !j || typeof j !== 'object') return; duLieu = j; khoaCanh = ''; apDung(); })
    .catch(() => { /* Giữ buổi và trời đang cần. */ });
  function huy() {
    if (!song) return;
    song = false; soAnh += 1; soDen += 1;
    clearInterval(henPhut); clearTimeout(henBoAnh);
    if (khungVe) cancelAnimationFrame(khungVe);
    if (henGiua) cancelAnimationFrame(henGiua);
    khungVe = 0; henGiua = 0;
    dungDoc.abort(); dungNghe.abort(); theoDoiCo?.disconnect();
    dungPhim();
    for (const a of [anhCho, anhHien, anhCu]) { if (!a) continue; a.onload = null; a.onerror = null; a.remove(); }
    khung.querySelectorAll('.lop-den').forEach((e) => { clearTimeout(e._henBoDen); e.remove(); });
    anhCho = null; anhHien = null; anhCu = null; denCho = null;
    hat = []; toe = [];
    if (veTruoc && truoc) veTruoc.clearRect(0, 0, truoc.width, truoc.height);
    vai.remove();
  }
  return {
    dat({ gio, troi } = {}) {
      if (gio !== undefined) gioMuon = gio;
      if (troi !== undefined) troiMuon = troi;
      apDung();
      return { gio: buoiHien, troi: troiHien, be: beHien.slice(), den: denHien };
    },
    capNhat,
    layBe: () => beHien.slice(),
    layViTriBe: () => (tinBe ? { ...tinBe } : null),
    huy,
  };
}
