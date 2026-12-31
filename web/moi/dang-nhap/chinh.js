// Biểu mẫu hoạt động ngay. Cảnh, phim và tiếng được nạp riêng sau đó.
import { duongVe, dangNhap, xacThuc2fa } from './api.js';
const goc = document.getElementById('dang-nhap');
const giam = matchMedia('(prefers-reduced-motion: reduce)').matches;
const tietKiem = !!navigator.connection?.saveData;
const itDong = giam || tietKiem;
const vv = window.visualViewport;
const thamSo = new URLSearchParams(location.search);
const el = (the, lop, chu) => { const e = document.createElement(the); if (lop) e.className = lop; if (chu !== undefined) e.textContent = chu; return e; };
const kep = (x, a, b) => Math.max(a, Math.min(b, x));
const anTrangTri = (e) => { e.setAttribute('aria-hidden', 'true'); return e; };
// Hình robot thật 1200x600, dùng chung một chỗ.
// dau: 0.41 chỉ đúng cho robot đã biến hình; khi đang chờ (cho.mp4, robot lơ lửng)
// đỉnh đầu dao động 0,298 tới 0,363 chiều cao khung, nên phải lấy 0,298.
const HINH = { tiLeCao: 0.54, chan: 0.95, dau: 0.41, dauCho: 0.298, nguc: 0.62, tiLeKhung: 2 };
HINH.heSoDauCho = (HINH.chan - HINH.dauCho) / HINH.tiLeCao;
const caoKhungTu = (caoRobot) => caoRobot / HINH.tiLeCao;
// index.html chờ lời hứa này rồi mở web ngay trong trang.
let baoDaVao; export const daVao = new Promise((r) => { baoDaVao = r; });
function vaoWeb() {
  let ve = ''; try { ve = duongVe(); } catch {}
  const u = new URL(ve || './', location.href), nha = new URL('./', location.href).pathname;
  const trongTrang = ['', 'index.html', 'Web-moi.dc.html', 'Dang-nhap.dc.html'].some((t) => u.pathname === nha + t);
  if (!trongTrang) { location.replace(u.href); return; }
  history.replaceState(null, '', nha + (u.hash || location.hash));
  don(); goc.remove(); baoDaVao();
}
goc.dataset.mau = 'xanh-dem';
const canhEl = anTrangTri(el('div')); canhEl.id = 'canh';
// Cảnh nạp bất đồng bộ: ghi sẵn buổi/trời được yêu cầu để dataset không
// undefined trong lúc chờ mô-đun cảnh; canh.js sẽ ghi đè bằng giá trị thật.
{
  const gioYeuCau = thamSo.get('gio');
  const troiYeuCau = thamSo.get('troi');
  canhEl.dataset.gio = gioYeuCau === 'khuya' ? 'dem'
    : (['binh-minh', 'ngay', 'hoang-hon', 'dem'].includes(gioYeuCau) ? gioYeuCau : 'dem');
  canhEl.dataset.troi = ['quang', 'nang-gat', 'may', 'mua-phun', 'mua', 'dong', 'bao', 'suong', 'gio-ret', 'cau-vong'].includes(troiYeuCau) ? troiYeuCau : 'quang';
  canhEl.dataset.den = '';
}
const lopMo = anTrangTri(el('div', 'lop-mo'));
const robotEl = anTrangTri(el('div'));
robotEl.id = 'robot'; robotEl.dataset.trangThai = 'cho'; robotEl.dataset.phim = 'anh';
const anhDau = el('img', 'anh-robot');
anhDau.alt = ''; anhDau.draggable = false; anhDau.src = './3d/robot/cho.webp';
robotEl.append(anhDau);
const muaTruocEl = anTrangTri(el('canvas', 'mua-truoc'));
const bong = el('div', 'bong');
const loiRobot = anTrangTri(el('span')); loiRobot.id = 'loi-robot';
const loiDoc = el('span', 'chi-doc');
loiDoc.setAttribute('aria-live', 'polite'); loiDoc.setAttribute('aria-atomic', 'true');
bong.append(loiRobot, loiDoc);
const cumThe = el('div', 'cum-the');
const the = el('main', 'the-dn'); the.id = 'khung-dn';
const quaCau = anTrangTri(el('div')); quaCau.id = 'qua-cau';
const longCau = el('div', 'long-cau');
const cauTinh = el('img', 'cau-tinh'); cauTinh.alt = ''; cauTinh.draggable = false;
cauTinh.src = './3d/robot/qua-cau.webp';
cauTinh.addEventListener('error', () => cauTinh.classList.add('cau-tinh-css'), { once: true });
longCau.append(cauTinh); quaCau.append(longCau);
const tenSp = el('p', 'ten-sp', 'Nhà thông minh');
const tieuDe = el('h1', '', 'Đăng nhập'); tieuDe.id = 'h-dang-nhap';
the.setAttribute('aria-labelledby', tieuDe.id);
const phu = el('p', 'phu loi-dan', 'Nhập tên đăng nhập và mật khẩu để tiếp tục.');
const dauThe = el('header', 'dau-the'); dauThe.append(tenSp, tieuDe, phu);
const form = el('form', 'form-dn'); form.noValidate = true; form.method = 'post'; form.autocomplete = 'on';
const phanCuon = el('div', 'phan-cuon');
function taoO(id, ten, loai, tuDien, goiY) { const o = el('input', 'o'); o.id = id; o.name = ten; o.type = loai; o.autocomplete = tuDien; o.spellcheck = false; o.autocapitalize = 'none'; o.placeholder = goiY; return o; }
function taoTruong(chu, o) { const d = el('div', 'truong'); const nhan = el('label', '', chu); nhan.htmlFor = o.id; d.append(nhan, o); return d; }
const oTen = taoO('o-ten', 'username', 'text', 'username', 'Tên đăng nhập'); oTen.enterKeyHint = 'next';
const oMk = taoO('o-mat-khau', 'password', 'password', 'current-password', 'Mật khẩu'); oMk.enterKeyHint = 'go';
const nutMat = el('button', 'nut-mat');
nutMat.type = 'button'; nutMat.dataset.bam = 'hien-mat-khau';
nutMat.setAttribute('aria-label', 'Hiện mật khẩu'); nutMat.setAttribute('aria-pressed', 'false'); nutMat.title = 'Hiện mật khẩu';
function taoMat() {
  const ns = 'http://www.w3.org/2000/svg'; const svg = document.createElementNS(ns, 'svg');
  svg.setAttribute('viewBox', '0 0 24 24'); svg.setAttribute('width', '22'); svg.setAttribute('height', '22');
  svg.setAttribute('fill', 'none'); svg.setAttribute('stroke', 'currentColor'); svg.setAttribute('stroke-width', '1.8');
  svg.setAttribute('stroke-linecap', 'round'); svg.setAttribute('stroke-linejoin', 'round'); svg.setAttribute('aria-hidden', 'true');
  const themNet = (d, lop) => { const p = document.createElementNS(ns, 'path'); p.setAttribute('d', d); if (lop) p.setAttribute('class', lop); svg.append(p); };
  themNet('M2 12s3.6-7 10-7 10 7 10 7-3.6 7-10 7S2 12 2 12Z');
  themNet('M15 12a3 3 0 1 1-6 0 3 3 0 1 1 6 0');
  themNet('M4 4l16 16', 'net-gach');
  return svg;
}
nutMat.append(taoMat());
const bocMk = el('div', 'boc-mk'); bocMk.append(oMk, nutMat);
const truongTen = taoTruong('Tên đăng nhập', oTen);
const truongMk = el('div', 'truong');
const nhanMk = el('label', '', 'Mật khẩu'); nhanMk.htmlFor = 'o-mat-khau';
truongMk.append(nhanMk, bocMk);
const khuBuoc1 = el('div', 'khu-buoc'); khuBuoc1.append(truongTen, truongMk);
const khuBuoc2 = el('div', 'khu-buoc'); khuBuoc2.id = 'khung-ma-2fa'; khuBuoc2.hidden = true;
const hangNhan2fa = el('div', 'hang-nhan');
const nhan2fa = el('label', '', 'Mã xác thực hai bước'); nhan2fa.htmlFor = 'o-ma-2fa';
const nutChuyen = el('button', 'nut-chu', 'Dùng mã khôi phục');
nutChuyen.type = 'button'; nutChuyen.id = 'nut-chuyen-kieu-2fa';
hangNhan2fa.append(nhan2fa, nutChuyen);
const oMa = taoO('o-ma-2fa', 'one-time-code', 'text', 'one-time-code', 'Mã 6 chữ số');
oMa.inputMode = 'numeric'; oMa.pattern = '[0-9]*'; oMa.maxLength = 6; oMa.enterKeyHint = 'go';
const goiYMa = el('p', 'phu nho', 'Nhập mã 6 chữ số từ ứng dụng xác thực trên điện thoại.');
goiYMa.id = 'goi-y-2fa'; oMa.setAttribute('aria-describedby', goiYMa.id);
const oKhoiPhuc = taoO('o-ma-khoi-phuc', 'recovery-code', 'text', 'off', 'Mã khôi phục (16 ký tự)');
oKhoiPhuc.enterKeyHint = 'go'; oKhoiPhuc.hidden = true;
const goiYKp = el('p', 'phu nho', 'Nhập một trong 10 mã khôi phục đã lưu (dùng một lần).');
goiYKp.id = 'goi-y-khoi-phuc'; goiYKp.hidden = true; oKhoiPhuc.setAttribute('aria-describedby', goiYKp.id);
khuBuoc2.append(hangNhan2fa, oMa, goiYMa, oKhoiPhuc, goiYKp);
const baoLoi = el('p', 'bao-loi'); baoLoi.id = 'thong-bao-loi'; baoLoi.setAttribute('role', 'alert'); baoLoi.hidden = true;
const nutDn = el('button', 'nut-chinh', 'Đăng nhập'); nutDn.type = 'submit'; nutDn.id = 'nut-dang-nhap';
const nutQuayLai = el('button', 'nut-phu', 'Quay lại đăng nhập');
nutQuayLai.type = 'button'; nutQuayLai.id = 'nut-quay-lai-dn'; nutQuayLai.hidden = true;
const chanThe = el('div', 'chan-the'); chanThe.append(nutDn, nutQuayLai);
phanCuon.append(dauThe, khuBuoc1, khuBuoc2, baoLoi);
form.append(phanCuon, chanThe); the.append(form); cumThe.append(the, quaCau);
let tiengBat = true;
try { tiengBat = localStorage.getItem('tieng_canh') !== '0'; } catch {}
const nutTieng = el('button', 'nut-tieng');
nutTieng.type = 'button'; nutTieng.dataset.bam = 'tieng';
function taoLoa() {
  const ns = 'http://www.w3.org/2000/svg'; const svg = document.createElementNS(ns, 'svg');
  svg.setAttribute('viewBox', '0 0 24 24'); svg.setAttribute('width', '22'); svg.setAttribute('height', '22');
  svg.setAttribute('fill', 'none'); svg.setAttribute('stroke', 'currentColor'); svg.setAttribute('stroke-width', '1.8');
  svg.setAttribute('stroke-linecap', 'round'); svg.setAttribute('stroke-linejoin', 'round'); svg.setAttribute('aria-hidden', 'true');
  const themNet = (d, lop) => { const p = document.createElementNS(ns, 'path'); p.setAttribute('d', d); if (lop) p.setAttribute('class', lop); svg.append(p); };
  themNet('M11 5 6 9H3v6h3l5 4V5Z');
  themNet('M15.5 8.5a5 5 0 0 1 0 7', 'song-am');
  themNet('M18.5 5.5a9 9 0 0 1 0 13', 'song-am');
  themNet('M4 4l16 16', 'net-gach');
  return svg;
}
nutTieng.append(taoLoa());
let tiengApi = null;
function datNutTieng() { const chu = tiengBat ? 'Tắt tiếng' : 'Bật tiếng'; nutTieng.setAttribute('aria-pressed', String(tiengBat)); nutTieng.setAttribute('aria-label', chu); nutTieng.title = chu; }
datNutTieng();
nutTieng.addEventListener('click', () => {
  tiengBat = !tiengBat;
  try { localStorage.setItem('tieng_canh', tiengBat ? '1' : '0'); } catch {}
  datNutTieng();
  if (tiengBat) tiengApi?.bat(); else tiengApi?.tat();
});
document.getElementById('cho-tai')?.remove(); // chữ chờ trong HTML, xem index.html
goc.append(canhEl, lopMo, robotEl, muaTruocEl, bong, cumThe, nutTieng);
let dangGui = false; let daGui = false; let daThanhCong = false;
let can2fa = false; let ve2fa = ''; let dungKhoiPhuc = false;
let tenDaNhap = ''; let luotGui = 0; let daHuy = false;
let robotApi = null; let canhApi = null; let phimCau = null;
let henGo = 0; let henChao = 0; let henNhip = 0; let henLoi = 0;
let henBoTri = 0; let henCuon = 0; let henMat = 0;
let quanSatThe = null; let dangBay = false; let tienDo = 0;
let datDichCuoi = false; let mocLui = 0; let beHien = { x: 0, y: 0, cao: 0 };
let capNhatBay = null;
const cacO = [oTen, oMk, oMa, oKhoiPhuc];
function datTrangThai(t) {
  if (daThanhCong && t !== 'vui') return;
  try { if (robotApi) robotApi.datTrangThai(t); else robotEl.dataset.trangThai = t; } catch { robotEl.dataset.trangThai = t; }
  quaCau.dataset.trangThai = t;
  if (phimCau) { try { phimCau.playbackRate = t === 'nghi' ? 1.8 : 1; } catch {} }
  if (t === 'loi' && !itDong) { clearTimeout(henLoi); quaCau.classList.remove('cau-loi'); void quaCau.offsetWidth; quaCau.classList.add('cau-loi'); henLoi = setTimeout(() => quaCau.classList.remove('cau-loi'), 600); }
}
function robotNoi(chu, goTungChu = true) {
  clearInterval(henGo); loiDoc.textContent = chu;
  if (itDong || !goTungChu) { loiRobot.textContent = chu; henSapXep(); return; }
  const kyTu = Array.from(chu); let i = 0; loiRobot.textContent = '';
  henGo = setInterval(() => { i += 1; loiRobot.textContent = kyTu.slice(0, i).join(''); henSapXep(); if (i >= kyTu.length) clearInterval(henGo); }, 28);
}
function nhipCau() { if (itDong || daThanhCong) return; clearTimeout(henNhip); quaCau.classList.remove('cau-nhip'); void longCau.offsetWidth; quaCau.classList.add('cau-nhip'); henNhip = setTimeout(() => quaCau.classList.remove('cau-nhip'), 260); }
function napCau() {
  if (itDong || daHuy) return;
  const p = el('video', 'phim-cau'); phimCau = p;
  p.muted = true; p.defaultMuted = true; p.loop = true; p.playsInline = true; p.preload = 'auto'; p.disablePictureInPicture = true;
  p.setAttribute('muted', ''); p.setAttribute('playsinline', ''); p.setAttribute('aria-hidden', 'true'); p.tabIndex = -1;
  function giuAnh() { if (phimCau !== p) return; quaCau.classList.remove('co-phim-cau'); p.pause(); p.removeAttribute('src'); try { p.load(); } catch {} p.remove(); phimCau = null; }
  p.addEventListener('playing', () => { if (phimCau !== p || daHuy) return; if (document.hidden) { p.pause(); return; } quaCau.classList.add('co-phim-cau'); });
  p.addEventListener('error', giuAnh, { once: true });
  longCau.append(p);
  p.src = new URL('../../3d/robot/qua-cau.mp4', import.meta.url).href;
  if (!document.hidden) { try { p.play().catch(giuAnh); } catch { giuAnh(); } }
}
function anHienCau() { if (!phimCau || daHuy) return; if (document.hidden || quaCau.hidden) phimCau.pause(); else { try { phimCau.play().catch(() => {}); } catch {} } }
document.addEventListener('visibilitychange', anHienCau);
let rongDau = Math.round(innerWidth); let caoDau = Math.max(innerHeight, vv?.height || 0);
let docDau = rongDau <= caoDau; let rongMan = rongDau; let caoMan = caoDau; let manDoc = docDau;
let banPhim = false; let dangGo = false;
const coO = () => cacO.includes(document.activeElement);
function giuOTrongTam() {
  cancelAnimationFrame(henCuon);
  henCuon = requestAnimationFrame(() => {
    henCuon = 0; if (daThanhCong || daHuy) return;
    const o = document.activeElement; if (!cacO.includes(o) || o.hidden) return;
    const r = o.getBoundingClientRect(); const v = phanCuon.getBoundingClientRect();
    if (r.bottom > v.bottom - 4) phanCuon.scrollTop += r.bottom - v.bottom + 4;
    else if (r.top < v.top + 4) phanCuon.scrollTop -= v.top - r.top + 4;
  });
}
function doMan() {
  const rong = Math.max(1, Math.round(vv?.width || innerWidth));
  const cao = Math.max(1, Math.round(vv?.height || innerHeight));
  const doiHuong = Math.abs(rong - rongDau) > Math.max(70, rongDau * 0.25);
  if (doiHuong && !daThanhCong) { rongDau = rong; caoDau = Math.max(cao, innerHeight); docDau = rong <= caoDau; }
  if (!coO() && !dangGo && !banPhim && !daThanhCong) { caoDau = Math.max(caoDau, cao, innerHeight); if (cao >= rong * 1.12) docDau = true; }
  const sutMan = caoDau - cao > Math.min(120, caoDau * 0.20);
  banPhim = !daThanhCong && (((coO() || dangGo) && (sutMan || (rong <= 480 && cao <= 460))) || (sutMan && rong <= 600 && docDau));
  rongMan = rong; caoMan = cao;
  manDoc = banPhim ? (docDau || rong <= 480) : (rong <= cao || (rong <= 480 && cao >= 300));
  if (!banPhim && doiHuong) docDau = manDoc;
  document.body.classList.toggle('ban-phim', banPhim);
  goc.dataset.doc = manDoc ? '1' : '0';
  goc.dataset.thap = !manDoc && cao < 480 ? '1' : '0';
  goc.dataset.gon = cao < 740 || rong < 350 ? '1' : '0';
  goc.dataset.ratThap = cao < 330 ? '1' : '0';
  goc.style.setProperty('--cao-man', `${cao}px`); goc.style.setProperty('--rong-man', `${rong}px`);
  goc.style.setProperty('--tren-man', `${Math.max(0, vv?.offsetTop || 0)}px`);
  goc.style.setProperty('--trai-man', `${Math.max(0, vv?.offsetLeft || 0)}px`);
}
function choBong() {
  // Đo bóng thật (đã xuống dòng) + nút loa, để không cắt chữ.
  const caoBong = bong.offsetHeight || 44;
  return banPhim ? 8 : caoBong + 18;
}
function tinhDich(rong, cao, be) {
  const doc = manDoc; const ngangThap = !doc && cao < 480;
  const rGoc = goc.getBoundingClientRect(); const rThe = cumThe.getBoundingClientRect();
  const rongTrai = Math.max(1, rThe.left - rGoc.left - 16); const trenThe = rThe.top - rGoc.top;
  const coCau = quaCau.offsetWidth / 2 || (doc ? 104 : 132);
  const tren = choBong();
  let x; let y; let caoRobot;
  if (doc) {
    x = rong / 2;
    if (banPhim) { const k = Math.max(38, trenThe - coCau * 0.44); y = Math.max(42, k * 0.96); caoRobot = Math.max(32, Math.min(cao * 0.24, (y - 6) / HINH.heSoDauCho)); }
    else { y = Math.min(cao * 0.47, Math.max(cao * 0.30, trenThe - coCau * 0.50 - 10)); caoRobot = Math.min(cao * 0.34, Math.max(48, y - tren), rong * 0.76); }
  } else {
    const phanTrai = Math.max(100, rongTrai);
    x = Math.min(phanTrai * 0.50, Math.max(be[0] * rong, phanTrai * 0.31));
    y = Math.min(cao * 0.97, Math.max(cao * 0.78, cao * be[1]));
    caoRobot = Math.max(40, Math.min(cao * (ngangThap ? 0.60 : 0.52), phanTrai * 0.74, y - tren));
    x = kep(x, Math.min(phanTrai * 0.42, caoRobot * 0.39), phanTrai * 0.56);
  }
  if (!banPhim) {
    // Đỉnh đầu khi chờ cao hơn caoRobot theo heSoDauCho: đáy bóng phải ở trên
    // đỉnh đầu ít nhất 8px và đỉnh bóng không ra khỏi màn (cách mép trên 8px).
    // Hết chỗ phía trên thì thu nhỏ robot vừa đủ thay vì để bóng đè đầu.
    const caoBong = bong.offsetHeight || 44;
    caoRobot = Math.min(caoRobot, Math.max(24, (y - caoBong - 16) / HINH.heSoDauCho));
  }
  // Cuối: cả người (93% khung) nằm trọn trong màn. Màn dọc: lúc đứng dậy thân chỉ rộng
  // 35% khung nên để khung to; dang cánh chỉ lùi máy một chút, đầu cánh tràn mép màn.
  const chanCuoi = cao * (doc ? 0.84 : Math.min(0.97, Math.max(0.90, be[1])));
  const khungDoc = Math.max(rong * 0.75, Math.min(rong * (mocLui ? 1.10 : 1.35), cao * (mocLui ? 0.52 : 0.62)));
  const caoCuoi = Math.min(doc ? khungDoc : Infinity, chanCuoi * 0.98 / HINH.chan) * HINH.tiLeCao;
  const cuoi = { x: rong / 2, y: chanCuoi, cao: caoCuoi };
  const t = datDichCuoi ? 1 : tienDo;
  return { x: x + (cuoi.x - x) * t, y: y + (cuoi.y - y) * t, cao: caoRobot + (cuoi.cao - caoRobot) * t, doc: doc && t < 1, giua: t >= 1, lau: mocLui && performance.now() - mocLui < 200 ? 1100 : 350 };
}
function datRobot(be, p) {
  beHien = { x: p.x, y: p.y, cao: Math.max(24, p.cao) };
  if (robotApi) robotApi.datBe(beHien);
  else { const cao = caoKhungTu(beHien.cao); const rong = cao * HINH.tiLeKhung; robotEl.style.width = `${rong}px`; robotEl.style.height = `${cao}px`; robotEl.style.left = `${beHien.x - rong / 2}px`; robotEl.style.top = `${beHien.y - cao * HINH.chan}px`; }
  // Khi đang chờ đỉnh đầu ở dauCho (0,298) chứ không phải dau (0,41).
  const dau = beHien.y - beHien.cao * (daThanhCong ? 1 : HINH.heSoDauCho);
  const r = cumThe.getBoundingClientRect(); const g = goc.getBoundingClientRect();
  const rongToiDa = manDoc ? rongMan - 24 : Math.max(100, r.left - g.left - 24);
  let rongBong = Math.min(manDoc ? 300 : 320, rongToiDa);
  const rLoa = nutTieng.getBoundingClientRect();
  const caoBongDau = bong.offsetHeight || 44;
  const dayDau = Math.max(caoBongDau + 8, dau - 8);
  const ngangLoa = dayDau > rLoa.top - g.top && dayDau - caoBongDau < rLoa.bottom - g.top;
  if (ngangLoa) rongBong = Math.min(rongBong, Math.max(80, rLoa.left - g.left - 16));
  const tamBong = kep(beHien.x, rongBong / 2 + 8, rongToiDa - rongBong / 2 + 8);
  bong.style.maxWidth = `${rongBong}px`;
  const rongBongThat = bong.offsetWidth || rongBong;
  const caoBong = bong.offsetHeight || 44;
  let tam = manDoc ? rongMan / 2 : tamBong;
  const dayBong = Math.max(caoBong + 8, dau - 8);
  if (dayBong > rLoa.top - g.top && dayBong - caoBong < rLoa.bottom - g.top) tam = Math.min(tam, rLoa.left - g.left - 8 - rongBongThat / 2);
  tam = Math.max(rongBongThat / 2 + 8, tam);
  bong.style.left = `${tam}px`;
  bong.style.top = `${dayBong}px`;
  bong.style.setProperty('--duoi-bong', `${beHien.x - tam}px`);
  goc.style.setProperty('--tam-be-y', `${beHien.y}px`);
  capNhatBay?.();
  // Đặt maxWidth có thể làm lời xuống thêm dòng (vd chữ 130%): chiều cao
  // bóng vừa đo khác lúc tinhDich() đo thì tính lại một khung nữa, để
  // robot thu vừa và đáy bóng vẫn trên đỉnh đầu, không cắt phía trên.
  if (caoBong !== caoBongDau) henSapXep();
}
function boTri() { if (daHuy) return; doMan(); if (canhApi) canhApi.capNhat(); else { const be = [0.18, 0.87, 0.30]; datRobot(be, tinhDich(rongMan, caoMan, be)); } if (banPhim) giuOTrongTam(); }
function henSapXep() { if (henBoTri || daHuy) return; henBoTri = requestAnimationFrame(() => { henBoTri = 0; boTri(); }); }
addEventListener('resize', henSapXep); vv?.addEventListener('resize', henSapXep); vv?.addEventListener('scroll', henSapXep);
if (typeof ResizeObserver === 'function') { quanSatThe = new ResizeObserver(henSapXep); quanSatThe.observe(cumThe); }
function hienMat(hien) { oMk.type = hien ? 'text' : 'password'; const chu = hien ? 'Ẩn mật khẩu' : 'Hiện mật khẩu'; nutMat.setAttribute('aria-label', chu); nutMat.setAttribute('aria-pressed', String(hien)); nutMat.title = chu; }
function datDangGui(v) { dangGui = v; form.setAttribute('aria-busy', String(v)); nutDn.disabled = v; nutMat.disabled = v; nutChuyen.disabled = v; nutQuayLai.disabled = v; for (const o of cacO) o.readOnly = v; nutDn.textContent = v ? 'Đang xác thực…' : (can2fa ? 'Xác thực' : 'Đăng nhập'); if (v) datTrangThai('nghi'); }
function xoaLoi() { baoLoi.hidden = true; baoLoi.textContent = ''; the.classList.remove('co-loi'); for (const o of cacO) o.removeAttribute('aria-invalid'); }
function hienLoi(chu, cauNoi, o) {
  if (daThanhCong || daHuy) return;
  baoLoi.textContent = chu; baoLoi.hidden = false; the.classList.add('co-loi');
  if (o) { o.setAttribute('aria-invalid', 'true'); o.focus({ preventScroll: true }); }
  datTrangThai('loi'); robotNoi(cauNoi || chu); henSapXep();
  requestAnimationFrame(() => { if (daHuy || baoLoi.hidden) return; if (phanCuon.scrollHeight > phanCuon.clientHeight) { const r = baoLoi.getBoundingClientRect(); const v = phanCuon.getBoundingClientRect(); if (r.bottom > v.bottom) phanCuon.scrollTop += r.bottom - v.bottom + 4; if (banPhim) giuOTrongTam(); } });
}
function datKieuMa(khoiPhuc) {
  dungKhoiPhuc = khoiPhuc;
  oMa.hidden = khoiPhuc; goiYMa.hidden = khoiPhuc; oMa.disabled = khoiPhuc || !can2fa;
  oKhoiPhuc.hidden = !khoiPhuc; goiYKp.hidden = !khoiPhuc; oKhoiPhuc.disabled = !khoiPhuc || !can2fa;
  nhan2fa.textContent = khoiPhuc ? 'Mã khôi phục dự phòng' : 'Mã xác thực hai bước';
  nhan2fa.htmlFor = khoiPhuc ? 'o-ma-khoi-phuc' : 'o-ma-2fa';
  nutChuyen.textContent = khoiPhuc ? 'Dùng mã 6 chữ số' : 'Dùng mã khôi phục';
  oMa.value = ''; oKhoiPhuc.value = '';
}
function veBuoc1() {
  can2fa = false; ve2fa = ''; oMk.value = ''; hienMat(false);
  khuBuoc1.hidden = false; khuBuoc1.inert = false; khuBuoc2.hidden = true; khuBuoc2.inert = true;
  oTen.disabled = false; oMk.disabled = false; nutQuayLai.hidden = true;
  datKieuMa(false); phu.textContent = 'Nhập tên đăng nhập và mật khẩu để tiếp tục.';
  the.dataset.buoc = '1'; phanCuon.scrollTop = 0; datDangGui(false); henSapXep();
}
function sangBuoc2(ve) {
  can2fa = true; ve2fa = ve; oMk.value = ''; hienMat(false);
  khuBuoc1.hidden = true; khuBuoc1.inert = true; oTen.disabled = true; oMk.disabled = true;
  khuBuoc2.hidden = false; khuBuoc2.inert = false; nutQuayLai.hidden = false;
  datKieuMa(false); phu.textContent = 'Nhập mã xác thực để vào nhà.';
  the.dataset.buoc = '2'; phanCuon.scrollTop = 0; datDangGui(false); datTrangThai('nhin');
  robotNoi('Còn một bước nữa thôi, nhập mã giúp mình nhé.');
  oMa.focus({ preventScroll: true }); henSapXep();
}
nutMat.addEventListener('click', () => {
  if (dangGui) return;
  const hien = oMk.type === 'password'; const dau = oMk.selectionStart; const cuoi = oMk.selectionEnd;
  hienMat(hien); oMk.focus({ preventScroll: true });
  try { oMk.setSelectionRange(dau, cuoi); } catch {}
  datTrangThai(hien ? 'nhin' : 'che-mat');
});
for (const o of cacO) {
  o.addEventListener('focus', () => { clearTimeout(henMat); dangGo = true; if (!dangGui && baoLoi.hidden) datTrangThai(o === oMk && oMk.type === 'password' ? 'che-mat' : 'nhin'); henSapXep(); giuOTrongTam(); });
  o.addEventListener('input', () => { if (dangGui || daThanhCong) return; xoaLoi(); datTrangThai(o === oMk && oMk.type === 'password' ? 'che-mat' : 'nhin'); nhipCau(); henSapXep(); });
  o.addEventListener('blur', () => { clearTimeout(henMat); henMat = setTimeout(() => { dangGo = coO(); if (!dangGo && !dangGui && baoLoi.hidden) datTrangThai('cho'); henSapXep(); }, 100); });
}
nutChuyen.addEventListener('click', () => { if (dangGui || !can2fa) return; datKieuMa(!dungKhoiPhuc); xoaLoi(); (dungKhoiPhuc ? oKhoiPhuc : oMa).focus({ preventScroll: true }); datTrangThai('nhin'); phanCuon.scrollTop = 0; henSapXep(); });
nutQuayLai.addEventListener('click', () => { if (dangGui) return; luotGui += 1; veBuoc1(); xoaLoi(); robotNoi('Mình quay lại từ đầu nhé.'); oTen.focus({ preventScroll: true }); });
function chuanBiTieng() { if (tiengBat) { try { robotApi?.batTiengBienHam?.(); tiengApi?.ha?.(0.15); } catch {} } }
function khoiPhucTieng() { if (tiengBat) { try { tiengApi?.ha?.(1); } catch {} } }
function thanhCong() {
  if (daThanhCong) return;
  daThanhCong = true; daGui = true; dangGui = true;
  let xong = false; let henTran = 0; let henCham = 0; let henBay = 0; let henLo = 0;
  let loiChao = null; let goiY = null; let lopChop = null;
  let daChao = false; let daBay = false; let mocDau = 0; let conTran = 17500; let mocTran = 0;
  function henTranChay() { if (xong || henTran || document.hidden) return; mocTran = performance.now(); henTran = setTimeout(vaoNha, Math.max(0, conTran)); }
  function henTranDung() { if (henTran) { clearTimeout(henTran); henTran = 0; conTran -= performance.now() - mocTran; } }
  function khiAnHien() { if (document.hidden) henTranDung(); else henTranChay(); }
  function vaoNha() {
    if (xong) return; xong = true;
    clearTimeout(henTran); clearTimeout(henCham); clearTimeout(henLo); cancelAnimationFrame(henBay);
    removeEventListener('pointerdown', boQua, true); removeEventListener('keydown', boQua, true); removeEventListener('click', boQua, true);
    document.removeEventListener('visibilitychange', khiAnHien);
    robotEl.removeEventListener('robot-phat', khiPhat); robotEl.removeEventListener('robot-dung-day', chaoTen); robotEl.removeEventListener('robot-khung', khiKhung);
    capNhatBay = null;
    try { tiengApi?.huy(); } catch {} tiengApi = null;
    try { sessionStorage.setItem('robot_ha_canh', String(Date.now())); } catch {}
    goiY?.remove(); lopChop?.remove(); delete document.body.dataset.bien; document.body.classList.remove('ban-phim');
    vaoWeb();
  }
  function boQua(e) { if (xong) return; if (e.type === 'click' && performance.now() - mocDau < 40) return; e.preventDefault(); vaoNha(); }
  function chaoTen() { if (xong || daChao || itDong) return; daChao = true; loiChao = el('p', 'chao-ten'); loiChao.textContent = tenDaNhap ? `Xin chào, ${tenDaNhap}` : 'Xin chào'; loiChao.setAttribute('role', 'status'); goc.append(loiChao); }
  function chamNguc(x, y, co) { if (xong || itDong) return; const loe = anTrangTri(el('div', 'loe-nguc')); loe.style.left = `${x}px`; loe.style.top = `${y}px`; loe.style.width = `${co}px`; loe.style.height = `${co}px`; goc.append(loe); quaCau.hidden = true; phimCau?.pause(); setTimeout(() => loe.remove(), 200); }
  // Quả cầu bay theo đúng thời gian phim: t = giay/0,92, không theo đồng hồ riêng.
  let bay = null;
  function dichNguc() {
    // Ngực theo toạ độ và chiều cao thực tế vừa truyền cho datBe() ở khung
    // hiện hành (beHien), không theo đích cuối: canh.js còn nội suy bệ
    // 350ms nên đích cuối đi trước robot đang thấy, nhất là khi xoay màn.
    const caoKhung = caoKhungTu(beHien.cao);
    return { x: beHien.x, y: beHien.y - caoKhung * (HINH.chan - HINH.nguc), caoKhung };
  }
  function veBay(t) {
    if (!bay || xong) return;
    const d = dichNguc(); bay.x1 = d.x; bay.y1 = d.y; bay.caoKhung = d.caoKhung;
    const s = 1 - t;
    const x = s * s * bay.x0 + 2 * s * t * bay.xDk + t * t * d.x;
    const y = s * s * bay.y0 + 2 * s * t * bay.yDk + t * t * d.y;
    const tiLeCuoi = kep(d.caoKhung * 0.09 / (bay.rong / 2), 0.13, 0.48);
    const tiLe = 1 + (tiLeCuoi - 1) * t * t;
    quaCau.style.transform = `translate3d(${x - bay.x0}px,${y - bay.y0}px,0) scale(${tiLe})`;
    bay.t = t;
    if (t >= 1 && !bay.daCham) { bay.daCham = true; chamNguc(d.x, d.y, Math.max(90, d.caoKhung * 0.40)); }
  }
  function batDauBay(giay = 0) {
    if (daBay || xong || itDong) return; daBay = true;
    const r = quaCau.getBoundingClientRect(); const g = goc.getBoundingClientRect();
    const x0 = r.left - g.left + r.width / 2; const y0 = r.top - g.top + r.height / 2; const rong = r.width;
    if (!rong || !robotApi) { quaCau.hidden = true; return; }
    goc.append(quaCau); quaCau.classList.add('cau-dang-bay');
    Object.assign(quaCau.style, { position: 'absolute', left: `${x0 - rong / 2}px`, top: `${y0 - rong / 2}px`, width: `${rong}px`, height: `${rong}px`, translate: 'none' });
    const d = dichNguc();
    bay = { x0, y0, rong, x1: d.x, y1: d.y, caoKhung: d.caoKhung, t: 0, daCham: false,
      xDk: (x0 + d.x) / 2 + (manDoc ? -rongMan * 0.18 : 0),
      yDk: Math.min(y0, d.y) - Math.min(caoMan * 0.22, 175) };
    capNhatBay = () => { if (bay && !bay.daCham) veBay(bay.t); };
    veBay(kep(giay / 0.92, 0, 1));
  }
  function khiKhung(e) {
    if (xong || e.detail?.loai !== 'bien') return;
    if (!mocLui && manDoc && e.detail.giay >= 4.7) { mocLui = performance.now(); try { if (canhApi) canhApi.capNhat(); else boTri(); } catch { vaoNha(); return; } }
    if (!daBay) batDauBay(e.detail.giay || 0);
    else veBay(kep((e.detail.giay || 0) / 0.92, 0, 1));
  }
  function khiPhat(e) {
    if (xong) return;
    try {
      if (e.detail?.loai === 'bien') batDauBay(e.detail.giay || 0);
      else if (e.detail?.loai === 'ham') { tiengApi?.ha?.(0, 1.5); if (loiChao) loiChao.hidden = true; if (lopChop) lopChop.classList.add('chop-tan'); }
    } catch { vaoNha(); }
  }
  function doiTam(luc) {
    if (xong || daHuy) return;
    const t = kep((luc - mocDau) / 350, 0, 1); tienDo = 1 - Math.pow(1 - t, 3); dangBay = t < 1;
    if (t >= 1) datDichCuoi = true;
    try { if (canhApi) canhApi.capNhat(); else boTri(); } catch { vaoNha(); return; }
    if (t < 1) henBay = requestAnimationFrame(doiTam);
  }
  async function phatChuyenCanh() {
    try {
      if (!robotApi) { vaoNha(); return; }
      chuanBiTieng();
      const coBien = await robotApi.bien(); if (xong) return;
      if (itDong || !coBien) { vaoNha(); return; }
      chaoTen();
      lopChop = anTrangTri(el('div', 'chop-man chop-dau')); document.body.append(lopChop);
      const coHam = await robotApi.ham(); if (xong) return;
      if (!coHam) { vaoNha(); return; }
      lopChop.className = 'chop-man chop-cuoi'; henLo = setTimeout(vaoNha, 200);
    } catch { vaoNha(); }
  }
  try {
    mocDau = performance.now(); nutDn.disabled = true; nutDn.textContent = 'Thành công';
    the.classList.remove('co-loi'); form.setAttribute('aria-busy', 'false');
    clearInterval(henGo); clearTimeout(henChao); clearTimeout(henNhip); clearTimeout(henLoi);
    datTrangThai('vui'); document.body.dataset.bien = 'dang'; document.body.classList.remove('ban-phim'); the.inert = true;
    if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
    dangGo = false; banPhim = false;
    addEventListener('pointerdown', boQua, true); addEventListener('keydown', boQua, true); addEventListener('click', boQua, true);
    document.addEventListener('visibilitychange', khiAnHien);
    robotEl.addEventListener('robot-phat', khiPhat); robotEl.addEventListener('robot-dung-day', chaoTen); robotEl.addEventListener('robot-khung', khiKhung);
    henTranChay();
    if (!itDong) { henCham = setTimeout(() => { if (!xong) { goiY = el('p', 'cham-vao', 'Chạm để vào ngay'); document.body.append(goiY); } }, 1000); dangBay = true; henBay = requestAnimationFrame(doiTam); }
    else quaCau.hidden = true;
    phatChuyenCanh().catch(vaoNha);
  } catch { vaoNha(); }
}
form.addEventListener('submit', async (e) => {
  e.preventDefault();
  if (dangGui || daThanhCong || daHuy) return;
  xoaLoi();
  if (can2fa) {
    const o = dungKhoiPhuc ? oKhoiPhuc : oMa; const ma = o.value.trim();
    if (!ma) { hienLoi(dungKhoiPhuc ? 'Vui lòng nhập mã khôi phục.' : 'Vui lòng nhập mã 6 chữ số.', '', o); return; }
    daGui = true; const so = ++luotGui; chuanBiTieng();
    datDangGui(true); const veGui = ve2fa; oMa.value = ''; oKhoiPhuc.value = '';
    let r;
    try { r = await xacThuc2fa(veGui, ma); } catch { r = { loai: 'loi', loi: 'Lỗi kết nối tới máy chủ. Vui lòng thử lại.', matLienLac: true }; }
    if (so !== luotGui || daHuy || daThanhCong) return;
    if (r.loai === 'xong') { ve2fa = ''; thanhCong(); return; }
    khoiPhucTieng();
    if (r.loai === 've-het-han') { veBuoc1(); hienLoi(r.loi, 'Vé đã hết hạn rồi, mình đăng nhập lại nhé.', oTen); return; }
    datDangGui(false);
    hienLoi(r.loi, r.matLienLac ? 'Mình chưa nối được tới máy chủ, bạn thử lại nhé.' : r.loi === 'Mã xác thực không chính xác.' ? 'Mã chưa đúng, bạn xem lại giúp mình nhé.' : r.loi, o);
    return;
  }
  const ten = oTen.value.trim(); const mk = oMk.value;
  if (!ten || !mk) { hienLoi('Sai tên đăng nhập hoặc mật khẩu.', 'Bạn nhập đủ tên và mật khẩu giúp mình nhé.', ten ? oMk : oTen); return; }
  daGui = true; const so = ++luotGui; chuanBiTieng();
  tenDaNhap = ten; datDangGui(true);
  let r;
  try { const yeuCau = dangNhap(ten, mk); oMk.value = ''; hienMat(false); r = await yeuCau; }
  catch { oMk.value = ''; hienMat(false); r = { loai: 'loi', loi: 'Lỗi kết nối tới máy chủ. Vui lòng thử lại.', matLienLac: true }; }
  if (so !== luotGui || daHuy || daThanhCong) return;
  if (r.loai === 'xong') { thanhCong(); return; }
  if (r.loai === 'can-2fa') { khoiPhucTieng(); sangBuoc2(r.ve); return; }
  khoiPhucTieng(); datDangGui(false);
  hienLoi(r.loi, r.matLienLac ? 'Mình chưa nối được tới máy chủ, bạn thử lại nhé.' : r.khoa ? 'Bạn chờ một lúc rồi thử lại nhé.' : r.loi === 'Sai tên đăng nhập hoặc mật khẩu.' ? 'Tên hoặc mật khẩu chưa đúng, bạn xem lại nhé.' : r.loi, oMk);
});
veBuoc1(); boTri(); robotNoi('Xin chào! Mời bạn đăng nhập nhé.');
if (matchMedia('(pointer: fine)').matches && !matchMedia('(max-width: 767px)').matches) oTen.focus({ preventScroll: true });
async function napTieng() {
  try {
    const m = await import('../3d/tieng-troi.js');
    if (daHuy) return;
    tiengApi = m.tiengTroi(); tiengBat = tiengApi.dangBat(); datNutTieng();
    tiengApi.dat(canhEl.dataset.troi || thamSo.get('troi') || 'quang');
  } catch {}
}
async function napCanh() {
  try {
    const m = await import('../3d/canh.js');
    if (daHuy) return;
    canhApi = m.canh(canhEl, {
      giam, dangNhap: true, truoc: muaTruocEl,
      gio: thamSo.get('gio') || undefined, troi: thamSo.get('troi') || undefined,
      viTri: ({ rong, cao, be }) => tinhDich(rong, cao, be),
      doiBe(be, p) { if (!daHuy) datRobot(be, p); },
      doiTroi(troi) { tiengApi?.dat(troi); },
    });
    boTri();
  } catch { canhEl.classList.add('canh-tinh'); }
}
async function napRobot() {
  try {
    const m = await import('../3d/robot-phim.js');
    if (daHuy || daThanhCong) return;
    const trangThai = robotEl.dataset.trangThai;
    robotApi = m.robotPhim(robotEl, { giam }); robotApi.datBe(beHien);
    if (dangGui || !baoLoi.hidden || coO()) datTrangThai(trangThai);
    else { datTrangThai('chao'); henChao = setTimeout(() => { if (!dangGui && !coO() && baoLoi.hidden && !daThanhCong) datTrangThai('cho'); }, 1300); }
    henSapXep();
  } catch { robotEl.dataset.phim = 'anh'; if (!robotEl.querySelector('img')) robotEl.replaceChildren(anhDau); }
}
requestAnimationFrame(() => {
  if (daHuy) return;
  napTieng().catch(() => {}); napCanh().catch(() => {}); napRobot().catch(() => {});
  try { napCau(); } catch {}
});
function don() {
  if (daHuy) return;
  daHuy = true; luotGui += 1;
  clearInterval(henGo); clearTimeout(henChao); clearTimeout(henNhip); clearTimeout(henLoi); clearTimeout(henMat);
  cancelAnimationFrame(henBoTri); cancelAnimationFrame(henCuon);
  quanSatThe?.disconnect();
  removeEventListener('resize', henSapXep); vv?.removeEventListener('resize', henSapXep); vv?.removeEventListener('scroll', henSapXep);
  document.removeEventListener('visibilitychange', anHienCau);
  if (phimCau) { phimCau.pause(); phimCau.removeAttribute('src'); try { phimCau.load(); } catch {} phimCau.remove(); phimCau = null; }
  try { tiengApi?.huy(); } catch {} tiengApi = null;
  try { robotApi?.huy(); } catch {}
  try { canhApi?.huy(); } catch {}
  ve2fa = ''; tenDaNhap = ''; oMk.value = ''; oMa.value = ''; oKhoiPhuc.value = '';
}
addEventListener('pagehide', (e) => { if (!e.persisted) don(); });
addEventListener('pageshow', (e) => { if (e.persisted && !daHuy) { henSapXep(); anHienCau(); } });
