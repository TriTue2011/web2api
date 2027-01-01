// Phim robot có hai nửa: màu ở trên, mặt nạ ở dưới. Màu đã nhân sẵn alpha.
const GOC = new URL('../../3d/robot/', import.meta.url);
const tep = (ten) => new URL(ten, GOC).href;
const TRANG_THAI = new Set(['cho', 'chao', 'nhin', 'che-mat', 'nghi', 'loi', 'vui']);
// Hình thật 1200x600: robot cao 54%, chân 95%, đầu 41%, ngực 62%.
export const HINH_ROBOT = { rong: 1200, cao: 600, tiLeCao: 0.54, chan: 0.95, dau: 0.41, nguc: 0.62 };
function taoBoVe(vai) {
  const gl = vai.getContext('webgl', { alpha: true, premultipliedAlpha: true, antialias: false, depth: false, stencil: false, preserveDrawingBuffer: true, powerPreference: 'low-power' });
  if (!gl) return null;
  const taiNguyen = [];
  const giu = (vat, xoa) => { if (!vat) throw new Error('Không tạo được hình.'); taiNguyen.push(() => xoa.call(gl, vat)); return vat; };
  function huy() { while (taiNguyen.length) { try { taiNguyen.pop()(); } catch {} } }
  function dich(loai, ma) {
    const bo = giu(gl.createShader(loai), gl.deleteShader);
    gl.shaderSource(bo, ma); gl.compileShader(bo);
    if (!gl.getShaderParameter(bo, gl.COMPILE_STATUS)) throw new Error('Không dựng được hình.');
    return bo;
  }
  try {
    const dinh = dich(gl.VERTEX_SHADER, `attribute vec2 diem; varying vec2 uv; void main(){ gl_Position=vec4(diem,0.0,1.0); uv=vec2(diem.x*0.5+0.5,0.5-diem.y*0.5); }`);
    const manh = dich(gl.FRAGMENT_SHADER, `precision mediump float; uniform sampler2D phim; varying vec2 uv; void main(){ vec2 p=vec2(uv.x, clamp(uv.y*0.5, 0.00047, 0.49953)); vec3 rgb=texture2D(phim,p).rgb; float a=texture2D(phim,p+vec2(0.0,0.5)).r; gl_FragColor=vec4(rgb,a); }`);
    const chuongTrinh = giu(gl.createProgram(), gl.deleteProgram);
    gl.attachShader(chuongTrinh, dinh); gl.attachShader(chuongTrinh, manh); gl.linkProgram(chuongTrinh);
    if (!gl.getProgramParameter(chuongTrinh, gl.LINK_STATUS)) throw new Error('Không ghép được hình.');
    gl.useProgram(chuongTrinh);
    const dem = giu(gl.createBuffer(), gl.deleteBuffer);
    gl.bindBuffer(gl.ARRAY_BUFFER, dem);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
    const diem = gl.getAttribLocation(chuongTrinh, 'diem');
    gl.enableVertexAttribArray(diem); gl.vertexAttribPointer(diem, 2, gl.FLOAT, false, 0, 0);
    const anh = giu(gl.createTexture(), gl.deleteTexture);
    gl.activeTexture(gl.TEXTURE0); gl.bindTexture(gl.TEXTURE_2D, anh);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, false);
    gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
    gl.uniform1i(gl.getUniformLocation(chuongTrinh, 'phim'), 0);
    gl.disable(gl.BLEND); gl.viewport(0, 0, vai.width, vai.height);
    return {
      ve(phim) {
        if (gl.isContextLost() || phim.readyState < 2 || !phim.videoWidth || !phim.videoHeight) return false;
        gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, phim);
        gl.drawArrays(gl.TRIANGLES, 0, 3);
        return gl.getError() === gl.NO_ERROR;
      },
      huy,
    };
  } catch { huy(); return null; }
}
export function robotPhim(khung, { giam } = {}) {
  const itDong = giam ?? matchMedia('(prefers-reduced-motion: reduce)').matches;
  const chiAnh = !!itDong || !!navigator.connection?.saveData;
  let song = true; let boVe = null; let hong = false; let dangPhat = null;
  let phimCho = null; let phimBien = null; let phimHam = null; let tenHam = '';
  let daNapSau = false; let daBien = false; let viec = null; let soViec = 0;
  let soKhung = 0; let henKhung = 0; let kieuHen = ''; let phimHen = null;
  let henAnh = 0; let xongAnh = null; let henCho = 0;
  let be = { x: 0, y: 0, cao: 0 }; let tiengBienHam = false;
  const phimDaTao = new Set();
  const goNghe = new AbortController();
  const nghe = (vat, ten, ham) => vat.addEventListener(ten, ham, { signal: goNghe.signal });
  const bong = document.createElement('div'); bong.className = 'bong-chan';
  const anh = document.createElement('img');
  anh.className = 'anh-robot'; anh.alt = ''; anh.draggable = false; anh.decoding = 'async'; anh.src = tep('cho.webp');
  const vai = document.createElement('canvas');
  vai.className = 'phim-robot'; vai.width = HINH_ROBOT.rong; vai.height = HINH_ROBOT.cao; vai.style.opacity = '0';
  const lop = document.createElement('div'); lop.className = 'hinh-robot'; lop.append(anh, vai);
  khung.replaceChildren(bong, lop);
  khung.setAttribute('aria-hidden', 'true');
  khung.dataset.phim = 'anh'; khung.dataset.trangThai ||= 'cho';
  khung.classList.toggle('robot-tinh', chiAnh);
  let anhCuoi = null; let anhCuoiSan = null;
  const bao = (ten, chiTiet) => { if (song) khung.dispatchEvent(new CustomEvent(ten, { detail: chiTiet })); };
  function taoAnhCuoi() {
    if (anhCuoi) return anhCuoi;
    anhCuoi = new Image(); anhCuoi.alt = ''; anhCuoi.className = 'anh-robot anh-robot-cuoi';
    anhCuoi.draggable = false; anhCuoi.decoding = 'async'; anhCuoi.style.opacity = '0';
    anhCuoiSan = new Promise((xong) => {
      anhCuoi.addEventListener('load', () => xong(true), { once: true });
      anhCuoi.addEventListener('error', () => xong(false), { once: true });
    });
    lop.insertBefore(anhCuoi, vai); anhCuoi.src = tep('cuoi.webp');
    return anhCuoi;
  }
  if (chiAnh) taoAnhCuoi();
  function datTrangThai(t) {
    if (!song || !TRANG_THAI.has(t)) return;
    if (khung.dataset.trangThai === t && (t === 'loi' || t === 'chao')) { khung.dataset.trangThai = 'cho'; void lop.offsetWidth; }
    khung.dataset.trangThai = t;
  }
  function datBe({ x, y, cao } = {}) {
    if (!song || ![x, y, cao].every(Number.isFinite) || cao <= 0) return;
    be = { x, y, cao };
    const caoKhung = cao / HINH_ROBOT.tiLeCao; const rongKhung = caoKhung * HINH_ROBOT.rong / HINH_ROBOT.cao;
    khung.style.position = 'absolute';
    khung.style.width = `${rongKhung}px`; khung.style.height = `${caoKhung}px`;
    khung.style.left = `${x - rongKhung / 2}px`; khung.style.top = `${y - caoKhung * HINH_ROBOT.chan}px`;
    khung.style.setProperty('--chan-x', `${x}px`);
    khung.style.setProperty('--chan-y', `${y}px`);
    khung.style.setProperty('--cao-robot', `${cao}px`);
    khung.style.setProperty('--cao-khung-robot', `${caoKhung}px`);
  }
  function hienAnh(cuoi = false) {
    if (!song) return false;
    khung.dataset.phim = 'anh'; vai.style.opacity = '0'; anh.style.opacity = '1';
    if (cuoi) {
      taoAnhCuoi();
      if (anhCuoi.complete && anhCuoi.naturalWidth) { anhCuoi.style.opacity = '1'; anh.style.opacity = '0'; return true; }
      anhCuoiSan.then((ok) => { if (ok && song && daBien && khung.dataset.phim === 'anh') { anhCuoi.style.opacity = '1'; anh.style.opacity = '0'; } });
      return false;
    }
    if (anhCuoi) anhCuoi.style.opacity = '0';
    return true;
  }
  function huyHenKhung() {
    soKhung += 1;
    if (henKhung) {
      if (kieuHen === 'phim' && phimHen?.cancelVideoFrameCallback) { try { phimHen.cancelVideoFrameCallback(henKhung); } catch {} }
      else cancelAnimationFrame(henKhung);
    }
    henKhung = 0; phimHen = null; kieuHen = '';
  }
  function dungPhat() { huyHenKhung(); if (dangPhat) dangPhat.pause(); dangPhat = null; }
  function boPhim(p) {
    if (!p) return;
    p.pause(); p.removeAttribute('src');
    try { p.load(); } catch {}
    p.remove(); phimDaTao.delete(p);
  }
  // Hẹn giờ chỉ đếm lúc trang hiện.
  function henGio(ms, ham) {
    const h = { con: ms, moc: 0, id: 0, ham, xong: false };
    h.chay = () => { if (h.xong || h.id || document.hidden) return; h.moc = performance.now(); h.id = setTimeout(() => { h.id = 0; h.xong = true; ham(); }, Math.max(0, h.con)); };
    h.dung = () => { if (h.id) { clearTimeout(h.id); h.id = 0; h.con -= performance.now() - h.moc; } };
    h.huy = () => { h.xong = true; if (h.id) clearTimeout(h.id); h.id = 0; };
    h.chay(); return h;
  }
  function ketThuc(v, daChay, hetPhim = false) {
    if (!v || viec !== v) return;
    v.henSanSang?.huy(); v.henTran?.huy(); viec = null;
    if (dangPhat === v.phim) dungPhat();
    if (v.loai === 'ham') {
      // Giữ khung cuối đường hầm phủ màn; trang tự loé rồi chuyển.
      if (phimHam && daChay) phimHam.style.opacity = '1';
      if (song) khung.dataset.phim = daChay ? 'ham' : (daBien && !hong ? 'bien' : 'anh');
    } else if (v.loai === 'bien' && (!daChay || !v.daHien)) hienAnh(true);
    v.xong(!!daChay && hetPhim !== false ? !!daChay : false);
  }
  function hongBoVe() {
    if (!song || hong) return;
    hong = true; clearTimeout(henCho); dungPhat();
    if (viec) ketThuc(viec, false);
    hienAnh(daBien);
    boVe?.huy(); boVe = null;
    for (const p of [...phimDaTao]) boPhim(p);
    phimCho = null; phimBien = null; phimHam = null; tenHam = '';
  }
  const chonTenHam = () => (window.innerHeight > window.innerWidth ? 'ham-doc' : 'ham');
  function taoPhim(ten, lap = false) {
    const p = document.createElement('video');
    const coTieng = tiengBienHam && (ten === 'bien' || ten === 'ham' || ten === 'ham-doc');
    p.muted = !coTieng; p.defaultMuted = !coTieng;
    p.playsInline = true; p.loop = lap; p.preload = 'auto'; p.disablePictureInPicture = true;
    if (!coTieng) p.setAttribute('muted', '');
    p.setAttribute('playsinline', ''); p.setAttribute('aria-hidden', 'true'); p.tabIndex = -1;
    if (ten === 'ham' || ten === 'ham-doc') {
      p.className = 'phim-ham';
      Object.assign(p.style, { position: 'fixed', inset: '0', width: '100%', height: '100%', objectFit: 'cover', objectPosition: '50% 50%', pointerEvents: 'none', zIndex: '20', opacity: '0' });
      document.body.append(p);
    } else {
      p.className = 'nguon-robot';
      Object.assign(p.style, { position: 'absolute', width: '1px', height: '1px', left: '-10000px', top: '0', pointerEvents: 'none', opacity: '0' });
      khung.append(p);
    }
    phimDaTao.add(p);
    const sanSang = () => { if (song && !hong && viec?.phim === p) thuPhat(viec); };
    nghe(p, 'loadeddata', sanSang); nghe(p, 'canplay', sanSang);
    nghe(p, 'playing', () => {
      if (!song || document.hidden || dangPhat !== p) return;
      if (p === phimHam && viec?.loai === 'ham' && !viec.daHien) {
        viec.daHien = true; viec.henSanSang?.huy(); batTran(viec);
        khung.dataset.phim = 'ham'; p.style.opacity = '1';
        bao('robot-phat', { loai: 'ham', thoiLuong: p.duration, giay: p.currentTime });
      }
    });
    nghe(p, 'ended', () => { if (viec?.phim === p) ketThuc(viec, viec.daHien, true); });
    nghe(p, 'error', () => {
      if (!song || !phimDaTao.has(p)) return;
      if (p === phimCho && !daNapSau) { hongBoVe(); return; }
      if (viec?.phim === p) ketThuc(viec, false);
      if (dangPhat === p) { dungPhat(); hienAnh(daBien); }
    });
    p.src = tep(`${ten}.mp4`);
    return p;
  }
  function batTiengBienHam() {
    tiengBienHam = true;
    for (const p of [phimBien, phimHam]) {
      if (!p) continue;
      p.muted = false; p.defaultMuted = false; p.removeAttribute('muted');
    }
    if (phimCho) { phimCho.muted = true; phimCho.defaultMuted = true; }
  }
  function doiHamNeuCan() {
    if (!song || hong || chiAnh || !daNapSau || !phimHam) return;
    if (viec?.loai === 'ham' && viec.daHien) return;
    const ten = chonTenHam();
    if (ten === tenHam) return;
    const cu = phimHam;
    if (dangPhat === cu) dungPhat();
    phimHam = null; tenHam = ''; boPhim(cu);
    try { tenHam = ten; phimHam = taoPhim(ten); } catch {
      tenHam = ''; phimHam = null;
      if (viec?.loai === 'ham') ketThuc(viec, false);
      return;
    }
    if (viec?.loai === 'ham') { viec.phim = phimHam; viec.daBatDau = false; thuPhat(viec); }
  }
  function napPhimSau() {
    if (daNapSau || !song || hong || chiAnh) return;
    daNapSau = true; clearTimeout(henCho);
    try {
      phimBien = taoPhim('bien'); tenHam = chonTenHam(); phimHam = taoPhim(tenHam);
      if (tiengBienHam) batTiengBienHam();
      if (viec && !viec.phim) { viec.phim = viec.loai === 'bien' ? phimBien : phimHam; thuPhat(viec); }
    } catch { if (viec) ketThuc(viec, false); }
  }
  function batTran(v) {
    if (v.henTran) return;
    // Trần tính từ khung đầu tiên hiện, không tính lúc chờ tải.
    v.henTran = henGio(v.tran, () => { if (viec === v) ketThuc(v, false); });
  }
  function daVe(p, giay) {
    if (p === phimCho) {
      if (khung.dataset.phim !== 'cho') { khung.dataset.phim = 'cho'; vai.style.opacity = '1'; anh.style.opacity = '0'; }
      napPhimSau(); return;
    }
    const v = viec;
    if (!v || v.phim !== p || v.loai !== 'bien') return;
    if (!v.daHien) {
      v.daHien = true; v.henSanSang?.huy(); batTran(v);
      khung.dataset.phim = 'bien'; vai.style.opacity = '1'; anh.style.opacity = '0';
      if (anhCuoi) anhCuoi.style.opacity = '0';
      bao('robot-phat', { loai: 'bien', thoiLuong: p.duration, giay });
    }
    bao('robot-khung', { loai: 'bien', giay, thoiLuong: p.duration });
    if (!v.daDungDay) {
      const moc = Number.isFinite(p.duration) ? Math.min(4.6, p.duration * 0.72) : 4.2;
      if (giay >= moc) { v.daDungDay = true; bao('robot-dung-day', { giay }); }
    }
  }
  function theoKhung(p) {
    huyHenKhung();
    const so = soKhung; let lucCuoi = -1;
    const conChay = () => song && !hong && !document.hidden && dangPhat === p && so === soKhung;
    function ve(giay) {
      if (!conChay() || giay === lucCuoi || p.readyState < 2) return;
      try {
        if (!boVe?.ve(p)) { if (p.readyState >= 2 && p.videoWidth) hongBoVe(); return; }
        lucCuoi = giay; daVe(p, giay);
      } catch { hongBoVe(); }
    }
    function hen() {
      if (!conChay()) return;
      phimHen = p;
      if (typeof p.requestVideoFrameCallback === 'function') {
        kieuHen = 'phim';
        henKhung = p.requestVideoFrameCallback((_, duLieu) => { if (!conChay()) return; henKhung = 0; ve(duLieu.mediaTime); hen(); });
      } else {
        kieuHen = 'man';
        henKhung = requestAnimationFrame(() => { if (!conChay()) return; henKhung = 0; ve(p.currentTime); hen(); });
      }
    }
    hen();
  }
  function phat(p, daThuCam = false) {
    if (!song || hong || !p || document.hidden) return;
    if (dangPhat !== p) { dungPhat(); dangPhat = p; }
    if (p !== phimHam) theoKhung(p);
    try {
      const lan = p.play();
      lan?.catch(() => {
        if (!song || document.hidden || dangPhat !== p) return;
        if (!p.muted && !daThuCam) { p.muted = true; p.defaultMuted = true; phat(p, true); return; }
        if (viec?.phim === p) ketThuc(viec, false);
        else if (p === phimCho) hongBoVe();
      });
    } catch {
      if (!p.muted && !daThuCam) { p.muted = true; phat(p, true); return; }
      if (viec?.phim === p) ketThuc(viec, false); else hongBoVe();
    }
  }
  function thuPhat(v) {
    if (!song || hong || viec !== v || v.daBatDau || document.hidden) return;
    const p = v.phim;
    if (!p) return;
    if (p.error) { ketThuc(v, false); return; }
    if (p.readyState < 2) return;
    v.daBatDau = true;
    try { if (p.ended || p.currentTime > 0.05) p.currentTime = 0; phat(p); } catch { ketThuc(v, false); }
  }
  function motLan(loai, tran) {
    if (!song || hong || chiAnh) return Promise.resolve(false);
    if (viec) ketThuc(viec, false);
    return new Promise((xong) => {
      const v = { so: ++soViec, loai, phim: loai === 'bien' ? phimBien : phimHam, daBatDau: false, daHien: false, daDungDay: false, henSanSang: null, henTran: null, tran, xong };
      viec = v;
      v.henSanSang = henGio(600, () => { if (viec !== v || v.daHien) return; if (v.loai === 'bien') dungPhat(); ketThuc(v, false); });
      thuPhat(v);
    });
  }
  function bien() {
    if (!song) return Promise.resolve(false);
    if (viec?.loai === 'bien') return Promise.resolve(false);
    daBien = true;
    if (chiAnh || hong || !boVe) {
      dungPhat(); taoAnhCuoi();
      if (xongAnh) xongAnh(false);
      clearTimeout(henAnh);
      return new Promise((xong) => {
        xongAnh = xong;
        let daXong = false;
        const ket = () => { if (daXong) return; daXong = true; clearTimeout(henAnh); if (xongAnh === xong) xongAnh = null; xong(false); };
        const hienRoiDem = () => { if (daXong || !song) return; hienAnh(true); henAnh = setTimeout(ket, 500); };
        // Chờ ảnh hiện thật, tối đa 2 giây, rồi mới đếm 500ms.
        henAnh = setTimeout(ket, 2500);
        Promise.race([anhCuoiSan, new Promise((r) => setTimeout(() => r(false), 2000))]).then((ok) => {
          if (daXong) return;
          clearTimeout(henAnh);
          if (ok) hienRoiDem(); else ket();
        });
      });
    }
    return motLan('bien', 12000);
  }
  function ham() {
    if (!song || chiAnh || hong || !boVe || !daNapSau) return Promise.resolve(false);
    doiHamNeuCan();
    if (!phimHam) return Promise.resolve(false);
    return motLan('ham', 4000);
  }
  function anHien() {
    if (!song) return;
    if (document.hidden) {
      huyHenKhung(); dangPhat?.pause();
      viec?.henSanSang?.dung(); viec?.henTran?.dung();
      return;
    }
    viec?.henSanSang?.chay(); viec?.henTran?.chay();
    if (viec) { if (viec.daBatDau && viec.phim) phat(viec.phim); else thuPhat(viec); }
    else if (!daBien && phimCho && !hong) phat(phimCho);
  }
  nghe(document, 'visibilitychange', anHien);
  nghe(window, 'resize', doiHamNeuCan);
  nghe(window, 'orientationchange', doiHamNeuCan);
  nghe(vai, 'webglcontextlost', (e) => { e.preventDefault(); hongBoVe(); });
  if (!chiAnh) {
    try {
      boVe = taoBoVe(vai);
      if (boVe) {
        phimCho = taoPhim('cho', true);
        henCho = setTimeout(() => { if (song && !daNapSau && !document.hidden) hongBoVe(); }, 12000);
        phat(phimCho);
      } else hongBoVe();
    } catch { hongBoVe(); }
  }
  function huy() {
    if (!song) return;
    song = false;
    clearTimeout(henCho); clearTimeout(henAnh);
    if (xongAnh) { xongAnh(false); xongAnh = null; }
    if (viec) ketThuc(viec, false);
    goNghe.abort(); dungPhat();
    for (const p of [...phimDaTao]) boPhim(p);
    boVe?.huy(); boVe = null;
    anh.removeAttribute('src'); anhCuoi?.removeAttribute('src');
    bong.remove(); lop.remove();
    khung.classList.remove('robot-tinh');
  }
  return { bien, ham, datTrangThai, datBe, batTiengBienHam, huy, layBe: () => ({ ...be }) };
}
