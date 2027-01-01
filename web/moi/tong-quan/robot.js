// Robot Tổng quan: một khung, một canvas WebGL, phim xếp đôi màu/mặt nạ.
import { canh } from '../3d/canh.js';
import { napDoiSong, timDu, goi } from '../doi-song/chung.js';

const THU_MUC = './3d/robot/';
const RONG = 1200, CAO = 560, HAN = 20000;
const DANG = {
  'ha-canh': { lap: false }, dung: { lap: true },
  'dang-canh': { lap: false }, 'giu-canh': { lap: true },
};
const SU_KIEN_GAP = {
  'may:dia': 'day-o',
  'may:ram': 'day-ram',
  'may:ram-ung-dung': 'day-ram',
};
const kep = (x, a, b) => Math.max(a, Math.min(b, x));
const tron = (a, b, t) => a + (b - a) * kep(t, 0, 1);
const muot = (t) => { t = kep(t, 0, 1); return t * t * (3 - 2 * t); };
const soThat = (v) => (v === null || v === undefined || (typeof v === 'string' && !v.trim())
  || typeof v === 'boolean' ? NaN : Number(v));

function maTroi(b) {
  if (!b || !Number.isFinite(soThat(b.ma))) return null;
  const ma = soThat(b.ma), nhiet = soThat(b.nhiet), gio = soThat(b.gio);
  const coNhiet = Number.isFinite(nhiet), coGio = Number.isFinite(gio);
  let ten = null;
  if (ma === 0 || ma === 1) ten = coNhiet && nhiet >= 35 ? 'nang-gat' : 'quang';
  else if (ma === 2 || ma === 3) ten = 'may';
  else if (ma === 45 || ma === 48) ten = 'suong';
  else if (ma >= 51 && ma <= 57) ten = 'mua-phun';
  else if ((ma >= 61 && ma <= 67) || (ma >= 80 && ma <= 82)) ten = 'mua';
  else if (ma >= 95 && ma <= 99) ten = 'dong';
  else if ((ma >= 71 && ma <= 77) || ma === 85 || ma === 86) ten = 'may';
  if (!ten) return null;
  const mua = ['mua-phun', 'mua', 'dong'].includes(ten);
  if (mua && coGio && gio >= 62) return 'bao';
  if (!mua && coNhiet && nhiet <= 13) return 'gio-ret';
  return ten;
}
// Mã Home Assistant nhóm về các loại trời canh.js nhận.
const TROI_HA_CANH = {
  'clear-night': 'quang', cloudy: 'may', exceptional: 'may',
  fog: 'suong', hail: 'mua', lightning: 'dong',
  'lightning-rainy': 'dong', partlycloudy: 'may', pouring: 'mua',
  rainy: 'mua', snowy: 'may', 'snowy-rainy': 'mua-phun', sunny: 'quang',
  windy: 'gio-ret', 'windy-variant': 'may',
};

function taoButVe(canvas) {
  const gl = canvas.getContext('webgl', {
    alpha: true, premultipliedAlpha: true, antialias: false,
    depth: false, stencil: false, preserveDrawingBuffer: false,
  });
  if (!gl) return null;
  const dich = (loai, ma) => {
    const s = gl.createShader(loai); gl.shaderSource(s, ma); gl.compileShader(s);
    if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error('shader');
    return s;
  };
  const chuong = (vs, fs) => {
    const p = gl.createProgram();
    gl.attachShader(p, dich(gl.VERTEX_SHADER, vs));
    gl.attachShader(p, dich(gl.FRAGMENT_SHADER, fs));
    gl.linkProgram(p);
    if (!gl.getProgramParameter(p, gl.LINK_STATUS)) throw new Error('link');
    return p;
  };
  let pPhim, pHat, dem, tex, demHat, coHinh = false, daKiem = false;
  // Hỏi vị trí biến một lần: hỏi trong vòng vẽ là bắt máy chờ card đồ hoạ từng khung.
  let cho = null;
  try {
    pPhim = chuong(
      'attribute vec2 v; void main(){gl_Position=vec4(v,0.,1.);}',
      `precision highp float; uniform sampler2D phim; uniform float mo;
       void main(){ vec2 uv=vec2(gl_FragCoord.x/1200.,(560.-gl_FragCoord.y)/1120.);
       vec3 mau=texture2D(phim,uv).rgb;
       float a=texture2D(phim,uv+vec2(0.,.5)).r*mo;
       gl_FragColor=vec4(min(mau,vec3(a)),a); }`);
    pHat = chuong(
      `attribute vec2 v; attribute float co; void main(){
       gl_Position=vec4(v,0.,1.); gl_PointSize=co; }`,
      `precision highp float; uniform vec4 mau; void main(){
       vec2 d=gl_PointCoord-.5; float a=smoothstep(.5,.05,length(d))*mau.a;
       gl_FragColor=vec4(mau.rgb*a,a); }`);
    dem = gl.createBuffer(); tex = gl.createTexture(); demHat = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, dem);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
    gl.bindTexture(gl.TEXTURE_2D, tex);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, false);
    gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
    gl.viewport(0, 0, RONG, CAO);
    gl.disable(gl.DEPTH_TEST);
    cho = {
      v: gl.getAttribLocation(pPhim, 'v'), phim: gl.getUniformLocation(pPhim, 'phim'), mo: gl.getUniformLocation(pPhim, 'mo'),
      hv: gl.getAttribLocation(pHat, 'v'), hco: gl.getAttribLocation(pHat, 'co'), mau: gl.getUniformLocation(pHat, 'mau'),
    };
  } catch { return null; }
  const hat = Array.from({ length: 26 }, () => ({
    x: Math.random(), y: Math.random(), toc: .02 + Math.random() * .045,
    co: 3 + Math.random() * 6, pha: Math.random() * 6.28,
  }));
  return {
    // hinhMoi: phim vừa sang khung khác. Chép cả khung phim lên card là việc nặng nhất, chỉ làm khi hình đổi.
    ve(phim, mo, mauHat, dt, hinhMoi) {
      if (gl.isContextLost()) throw new Error('lost');
      const san = phim && phim.readyState >= 2 && phim.videoWidth === RONG && phim.videoHeight === CAO * 2;
      // Chưa có hình mới mà đã có hình cũ: vẽ lại texture cũ, không xoá trống.
      gl.clearColor(0, 0, 0, 0); gl.clear(gl.COLOR_BUFFER_BIT);
      gl.disable(gl.BLEND);
      if (san || coHinh) {
        gl.useProgram(pPhim);
        gl.bindBuffer(gl.ARRAY_BUFFER, dem);
        const v = cho.v;
        gl.enableVertexAttribArray(v); gl.vertexAttribPointer(v, 2, gl.FLOAT, false, 0, 0);
        gl.activeTexture(gl.TEXTURE0); gl.bindTexture(gl.TEXTURE_2D, tex);
        if (san && (hinhMoi || !coHinh)) {
          gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, phim);
          coHinh = true;
        }
        gl.uniform1i(cho.phim, 0);
        gl.uniform1f(cho.mo, mo);
        gl.drawArrays(gl.TRIANGLES, 0, 3);
        gl.disableVertexAttribArray(v);
      }
      if (mauHat) {
        const du = [];
        for (const p of hat) {
          p.y -= p.toc * dt; if (p.y < -0.02) { p.y = 1.02; p.x = Math.random(); }
          du.push(p.x * 2 - 1 + Math.sin(p.pha + performance.now() / 900) * .01,
            1 - p.y * 2, p.co);
        }
        gl.enable(gl.BLEND); gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
        gl.useProgram(pHat);
        gl.bindBuffer(gl.ARRAY_BUFFER, demHat);
        gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(du), gl.DYNAMIC_DRAW);
        const v = cho.hv, c = cho.hco;
        gl.enableVertexAttribArray(v); gl.enableVertexAttribArray(c);
        gl.vertexAttribPointer(v, 2, gl.FLOAT, false, 12, 0);
        gl.vertexAttribPointer(c, 1, gl.FLOAT, false, 12, 8);
        gl.uniform4fv(cho.mau, mauHat);
        gl.drawArrays(gl.POINTS, 0, hat.length);
        gl.disableVertexAttribArray(v); gl.disableVertexAttribArray(c);
      }
      // getError bắt máy chờ card đồ hoạ: chỉ kiểm khung phim đầu tiên, sau đó dựa vào webglcontextlost.
      if (!daKiem && coHinh) { daKiem = true; if (gl.getError() !== gl.NO_ERROR) throw new Error('gl'); }
    },
    don() {
      if (gl.isContextLost()) return;
      gl.deleteTexture(tex); gl.deleteBuffer(dem); gl.deleteBuffer(demHat);
      gl.deleteProgram(pPhim); gl.deleteProgram(pHat);
      gl.getExtension('WEBGL_lose_context')?.loseContext();
    },
  };
}

export function robotTongQuan(cho, { giam = false, baoTroi = null } = {}) {
  const nghe = new AbortController(), { signal } = nghe;
  const giamMQ = matchMedia('(prefers-reduced-motion: reduce)');
  let haCanh = false;
  try {
    const moc = sessionStorage.getItem('robot_ha_canh');
    if (moc !== null) {
      sessionStorage.removeItem('robot_ha_canh');
      const tuoi = Date.now() - Number(moc);
      haCanh = Number.isFinite(tuoi) && tuoi >= 0 && tuoi <= HAN;
    }
  } catch { /* thôi */ }
  let mayYeu = false;
  try { mayYeu = sessionStorage.getItem('robot_may_yeu') === '1'; } catch { /* thôi */ }
  let tinh = giam || giamMQ.matches || !!navigator.connection?.saveData || mayYeu;

  const khung = document.createElement('div');
  khung.id = 'robot-tq'; khung.className = 'tq-robot';
  khung.dataset.dang = 'dung'; khung.dataset.nen = 'canh-nha';

  const lopCanh = document.createElement('div');
  lopCanh.className = 'tq-robot-canh'; lopCanh.setAttribute('aria-hidden', 'true');
  const lopBao = document.createElement('div');
  lopBao.className = 'tq-robot-nen-bao'; lopBao.setAttribute('aria-hidden', 'true');
  const anhBaoA = document.createElement('img');
  const anhBaoB = document.createElement('img');
  for (const a of [anhBaoA, anhBaoB]) { a.alt = ''; a.draggable = false; a.hidden = true; }
  anhBaoA.className = 'hien-anh';
  lopBao.append(anhBaoA, anhBaoB);
  let anhBaoHien = anhBaoA, anhBaoAn = anhBaoB, luotNen = 0;
  const vong = document.createElement('div');
  vong.className = 'tq-robot-vong'; vong.setAttribute('aria-hidden', 'true');
  const anh = document.createElement('img');
  anh.className = 'tq-robot-anh'; anh.alt = ''; anh.draggable = false;
  anh.src = `${THU_MUC}dung.webp`; anh.hidden = !tinh;
  const canvas = document.createElement('canvas');
  canvas.className = 'tq-robot-phim'; canvas.width = RONG; canvas.height = CAO;
  canvas.setAttribute('aria-hidden', 'true'); canvas.hidden = tinh;
  const muaTruoc = document.createElement('canvas');
  muaTruoc.className = 'tq-robot-mua-truoc';
  muaTruoc.setAttribute('aria-hidden', 'true');
  khung.append(lopCanh, lopBao, vong, anh, canvas, muaTruoc);
  cho.replaceChildren(khung);

  const dai = document.createElement('div');
  dai.className = 'tq-robot-loi-bao'; dai.hidden = true;
  dai.setAttribute('role', 'status'); dai.setAttribute('aria-live', 'polite');
  const chuBao = document.createElement('span'); chuBao.className = 'tq-robot-loi-bao-chu';
  const demBao = document.createElement('span'); demBao.className = 'tq-robot-loi-bao-dem';
  const nutBiet = document.createElement('button');
  nutBiet.type = 'button'; nutBiet.className = 'nut'; nutBiet.textContent = 'Đã biết';
  nutBiet.dataset.bam = 'robot-da-biet';
  dai.append(chuBao, demBao, nutBiet);
  (cho.closest('.tq-dau-hang') || cho).after(dai);

  let manDau = null;
  if (haCanh && !tinh) {
    manDau = document.createElement('div');
    manDau.className = 'tq-robot-man-dau'; manDau.setAttribute('aria-hidden', 'true');
    manDau.addEventListener('animationend', () => manDau?.remove(), { once: true, signal });
    document.body.append(manDau);
  }

  const phim = document.createElement('video');
  phim.muted = true; phim.defaultMuted = true; phim.playsInline = true;
  phim.preload = 'auto'; phim.disablePictureInPicture = true;
  phim.setAttribute('aria-hidden', 'true');

  let canhNha = null;
  try { canhNha = canh(lopCanh, { giam: tinh }); } catch { canhNha = null; }

  let daHuy = false, trongMan = true, dang = '', nen = 'canh-nha';
  let butVe = tinh ? null : taoButVe(canvas);
  if (!tinh && !butVe) { canvas.hidden = true; anh.hidden = false; }
  let raf = 0, lanVe = 0, daCham = false, song = null, moPhim = 1, moDich = 1;
  let henBao = 0, henTroi = 0, henCup = 0, luotDien = 0, luotPhat = 0;
  let hangBao = [], mucBao = null, tongBao = 0, soBao = 0;
  let vanDeGap = new Map(), blobDung = null, blobDangDung = null, henNap = null;
  let lucDocTroi = 0, maTroiNha = null, troiCongCuDuoc = false, congCuLoi = false;
  // Tỉ lệ và dáng của khung hình hợp lệ cuối: phim mới chưa có hình thì
  // texture cũ phải giữ hình học cũ, và khi khung đổi cỡ phải tính lại
  // giới hạn sải cánh theo dáng cũ chứ không theo dáng đang chờ.
  let tiHien = 1, dangHien = 'dung';
  const be = { x: .5, y: .85, w: .3 };
  // Mỗi cảnh có bệ ở chỗ khác nhau. Cảnh đổi thì robot trượt êm sang bệ mới, không nhảy;
  // vị trí mặc định canh.js đặt tạm lúc đang đọc danh sách cảnh thì bỏ qua.
  const BE_TAM = '0.18,0.87,0.3', beDich = { ...be };
  let daCoBe = false;

  function docBe() {
    const chuoi = String(lopCanh.dataset.be || ''), p = chuoi.split(',').map(Number);
    if (p.length < 3 || !p.every(Number.isFinite) || (daCoBe && chuoi === BE_TAM)) return;
    [beDich.x, beDich.y, beDich.w] = p;
    if (!daCoBe || !butVe) Object.assign(be, beDich);
    if (chuoi !== BE_TAM) daCoBe = true;
    datHinh();
  }
  function truotBe(dt) {
    const k = 1 - Math.exp(-dt / .25);
    for (const m of ['x', 'y', 'w']) be[m] = Math.abs(beDich[m] - be[m]) < .0005 ? beDich[m] : be[m] + (beDich[m] - be[m]) * k;
  }
  // Trời đổi sang mưa lúc vòng vẽ đang nghỉ thì phải đánh thức nó.
  const theoBe = new MutationObserver(() => { docBe(); if (dangMua() && trongMan && !document.hidden) chayVe(); });
  theoBe.observe(lopCanh, { attributes: true, attributeFilter: ['data-be', 'data-troi'] });

  function phimSan() {
    return phim.readyState >= 2 && phim.videoWidth === RONG && phim.videoHeight === CAO * 2;
  }
  function hinhHoc() {
    const W = khung.clientWidth || 460, H = khung.clientHeight || 400;
    // Hộp cảnh 16:9 phủ khung, dịch để tâm bệ ở 36% bề ngang, không hở mép.
    const boxW = Math.max(W, H * 16 / 9), boxH = boxW * 9 / 16;
    const boxX = kep(W * .36 - be.x * boxW, W - boxW, 0);
    const boxY = kep(H - boxH, H - boxH, 0);
    const caoNguoi = H * .78;
    const caoAnh0 = caoNguoi / .62, rongAnh0 = caoAnh0 * RONG / CAO;
    const saiCanh0 = rongAnh0 * 1190 / RONG;
    const mucTieu = nen === 'canh-nha' && dang === 'ha-canh' ? .68 : .94;
    const tiDang = Math.min(1, mucTieu * W / saiCanh0);
    let ti = 1;
    const t = phim.currentTime || 0;
    if (butVe && dang === 'dang-canh') ti = tron(1, tiDang, muot(t / 1.5));
    else if (butVe && dang === 'giu-canh') ti = tiDang;
    else if (butVe && dang === 'ha-canh') ti = tron(tiDang, 1, muot((t - .6) / .9));
    if (!butVe || phimSan()) { tiHien = ti; dangHien = dang || 'dung'; }
    else {
      const dangCanhCu = ['dang-canh', 'giu-canh', 'ha-canh'].includes(dangHien);
      const mucCu = nen === 'canh-nha' && dangHien === 'ha-canh' ? .68 : .94;
      const gioiHan = dangCanhCu ? Math.min(1, mucCu * W / saiCanh0) : 1;
      ti = Math.min(tiHien, gioiHan);
    }
    const rongAnh = rongAnh0 * ti, caoAnh = caoAnh0 * ti;
    let chanX, chanY;
    if (nen === 'canh-nha') {
      chanX = boxX + be.x * boxW;
      chanY = Math.min(boxY + be.y * boxH, H * .97);
    } else { chanX = W / 2; chanY = H * .82; }
    return { W, H, boxW, boxH, boxX, boxY, rongAnh, caoAnh, chanX, chanY };
  }
  let hinhCu = '';
  function datHinh() {
    if (!khung.isConnected && !khung.clientWidth) return null;
    const g = hinhHoc();
    // Không đổi thì không ghi lại kiểu: ghi mỗi khung là trình duyệt phải dàn trang lại mỗi khung.
    const hinhMoi = [g.W, g.H, g.boxW, g.boxX, g.boxY, g.rongAnh, g.chanX, g.chanY].map((x) => x.toFixed(2)).join();
    if (hinhMoi === hinhCu) return g;
    hinhCu = hinhMoi;
    lopCanh.style.width = `${g.boxW}px`; lopCanh.style.height = `${g.boxH}px`;
    lopCanh.style.left = `${g.boxX}px`; lopCanh.style.top = `${g.boxY}px`;
    for (const el of [canvas, anh]) {
      el.style.width = `${g.rongAnh}px`; el.style.height = `${g.caoAnh}px`;
      el.style.left = `${g.chanX - g.rongAnh / 2}px`;
      el.style.top = `${g.chanY - g.caoAnh * .966}px`;
    }
    vong.style.left = `${g.chanX}px`; vong.style.top = `${g.chanY}px`;
    if (muaTruoc.width !== g.W || muaTruoc.height !== g.H) {
      muaTruoc.width = g.W; muaTruoc.height = g.H;
    }
    return g;
  }
  const hatMua = Array.from({ length: 70 }, () => ({
    x: Math.random(), y: Math.random(), toc: .7 + Math.random() * .7,
  }));
  let conMua = false;
  const dangMua = () => !tinh && nen === 'canh-nha' && ['mua', 'dong', 'bao', 'mua-phun'].includes(lopCanh.dataset.troi || '');
  function veMuaTruoc(g, dt) {
    if (!dangMua() && !conMua) return;
    const ve = muaTruoc.getContext('2d'); if (!ve) return;
    ve.clearRect(0, 0, g.W, g.H);
    conMua = dangMua();
    if (!conMua) return;
    const troi = lopCanh.dataset.troi || '';
    const xien = troi === 'bao' ? 260 : troi === 'dong' ? 110 : 55;
    const toc = troi === 'mua-phun' ? 90 : 620;
    ve.strokeStyle = 'rgba(190,220,255,.5)'; ve.lineWidth = 1.1; ve.beginPath();
    for (const p of hatMua) {
      p.y += toc * p.toc * dt / g.H; p.x += xien * dt / g.W;
      if (p.y > 1.05) { p.y = -.05; p.x = Math.random(); }
      if (p.x > 1.05) p.x = -.05;
      const x = p.x * g.W, y = p.y * g.H, daiHat = troi === 'mua-phun' ? 4 : 15;
      ve.moveTo(x, y); ve.lineTo(x - xien * daiHat / toc, y - daiHat);
    }
    ve.stroke();
  }
  function toaSang() {
    if (daCham || tinh) return; daCham = true;
    song?.cancel();
    song = vong.animate([
      { opacity: 0, transform: 'translate(-50%,-50%) scale(.24)' },
      { opacity: 1, transform: 'translate(-50%,-50%) scale(.42)', offset: .14 },
      { opacity: 0, transform: 'translate(-50%,-50%) scale(1)' },
    ], { duration: 600, easing: 'ease-out' });
  }
  // Máy không theo nổi thì hạ dần: tắt phim cảnh nền trước (robot vẫn cử động), vẫn chậm mới đứng hình.
  // Hình tĩnh nhớ tới khi đóng tab: thà đứng hình còn hơn treo cả trang.
  let dauDo = 0, soKhung = 0, daTatCanh = false;
  function mayDuoi(now) {
    if (!dauDo) { dauDo = now; soKhung = 0; return false; }
    soKhung += 1;
    if (now - dauDo < 3000) return false;
    const moiGiay = soKhung * 1000 / (now - dauDo);
    dauDo = now; soKhung = 0;
    return moiGiay < 12;
  }
  function haCanhTinh() {
    daTatCanh = true;
    canhNha?.huy();
    try { canhNha = canh(lopCanh, { giam: true }); } catch { canhNha = null; }
  }
  function haHinhTinh() {
    tinh = true; Object.assign(be, beDich);
    try { sessionStorage.setItem('robot_may_yeu', '1'); } catch { /* thôi */ }
    veTinh(); canhNha?.capNhat();
    muaTruoc.getContext('2d')?.clearRect(0, 0, muaTruoc.width, muaTruoc.height); conMua = false;
  }
  let mocPhim = -1, nguonPhim = '', hatCu = false;
  function vongVe(now) {
    raf = 0;
    if (daHuy || document.hidden || !trongMan) return;
    if (butVe && mayDuoi(now)) {
      if (daTatCanh) { haHinhTinh(); return; }
      haCanhTinh();
    }
    // Phim 24 hình/giây: vẽ quá 30 lần mỗi giây chỉ làm nóng máy.
    if (now - lanVe < 30) { raf = requestAnimationFrame(vongVe); return; }
    const dt = kep((now - lanVe) / 1000 || .016, 0, .05); lanVe = now;
    const moCu = moPhim;
    moPhim += kep(moDich - moPhim, -dt / .15, dt / .15);
    truotBe(dt);
    const g = datHinh(); if (!g) return;
    if (butVe) {
      try {
        const mauHat = nen === 'day-o' ? [1, .72, .25, .55]
          : nen === 'day-ram' ? [1, .45, .15, .55] : null;
        const hinhMoi = phim.currentTime !== mocPhim || phim.src !== nguonPhim;
        if (hinhMoi || mauHat || hatCu || moCu !== moPhim) butVe.ve(phim, moPhim, tinh ? null : mauHat, dt, hinhMoi);
        hatCu = !!mauHat; // hết cảnh báo thì vẽ thêm một lần để xoá hạt
        if (phimSan()) { mocPhim = phim.currentTime; nguonPhim = phim.src; }
        if (dang === 'ha-canh' && phim.currentTime >= .46) toaSang();
      } catch { veTinh(); }
    }
    veMuaTruoc(g, dt);
    if (butVe || dangMua()) raf = requestAnimationFrame(vongVe);
  }
  function chayVe() { if (!raf && !daHuy) { lanVe = performance.now(); dauDo = 0; raf = requestAnimationFrame(vongVe); } }
  function dungVe() { if (raf) cancelAnimationFrame(raf); raf = 0; }

  function veTinh() {
    butVe?.don(); butVe = null;
    canvas.hidden = true; anh.hidden = false;
    phim.pause(); luotPhat++; henNap?.abort(); song?.cancel();
    clearTimeout(henCup); henCup = 0; moDich = 1; moPhim = 1; tiHien = 1; dangHien = 'dung';
    dang = 'dung'; khung.dataset.dang = 'dung';
    datHinh();
    // Phim lỗi (kể cả lúc hạ cánh) không được nuốt cảnh báo đang chờ.
    if (!mucBao && hangBao.length) hienBaoKeTiep();
  }
  function napSanDung() {
    henNap = new AbortController();
    fetch(`${THU_MUC}dung.mp4`, { signal: henNap.signal })
      .then((r) => (r.ok ? r.blob() : Promise.reject(new Error('x'))))
      .then((b) => { if (!daHuy) blobDung = URL.createObjectURL(b); })
      .catch(() => {});
  }
  function phat() {
    const luot = ++luotPhat;
    phim.play().catch((e) => {
      // AbortError do pause/đổi nguồn chủ động không phải lỗi phim.
      if (daHuy || luot !== luotPhat || e?.name === 'AbortError') return;
      if (document.hidden || !trongMan) return;
      veTinh();
    });
  }
  function dien(ten) {
    if (daHuy || !DANG[ten]) return;
    // Đổi phim (kể cả do phim cũ kết thúc) luôn kết thúc lượt làm mờ:
    // không để moDich=0 sót lại làm robot biến mất.
    clearTimeout(henCup); henCup = 0; luotDien++; moDich = 1;
    if (!butVe) { dang = 'dung'; khung.dataset.dang = 'dung'; datHinh(); return; }
    dang = ten; khung.dataset.dang = ten;
    if (ten === 'ha-canh') daCham = false;
    phim.loop = DANG[ten].lap;
    const blobCu = blobDangDung; blobDangDung = null;
    if (ten === 'dung' && blobDung) {
      phim.src = blobDung; blobDangDung = blobDung; blobDung = null;
    } else phim.src = `${THU_MUC}${ten}.mp4`;
    if (blobCu && blobCu !== blobDangDung) URL.revokeObjectURL(blobCu);
    phim.load(); mocPhim = -1;
    if (trongMan && !document.hidden) phat(); else luotPhat++;
    chayVe();
  }
  function cupCanh() {
    if (!butVe || dang === 'dung') { dien('dung'); return; }
    if (dang === 'ha-canh') return;
    const luot = ++luotDien;
    moDich = 0; chayVe();
    clearTimeout(henCup);
    henCup = setTimeout(() => {
      henCup = 0;
      if (daHuy || luot !== luotDien) return;
      dien('dung');
    }, 150);
  }
  function datNen(ten) {
    if (nen === ten) return;
    nen = ten; khung.dataset.nen = ten;
    const luot = ++luotNen;
    if (ten === 'canh-nha') {
      lopBao.classList.remove('hien'); lopCanh.classList.remove('an');
    } else {
      lopBao.dataset.ten = ten;
      const anhMoi = anhBaoAn, anhCu = anhBaoHien;
      anhMoi.hidden = true; anhMoi.classList.remove('hien-anh');
      anhMoi.onload = () => {
        if (daHuy || luot !== luotNen) return;
        anhMoi.hidden = false;
        requestAnimationFrame(() => {
          if (luot !== luotNen) return;
          anhMoi.classList.add('hien-anh'); anhCu.classList.remove('hien-anh');
          anhBaoHien = anhMoi; anhBaoAn = anhCu;
        });
      };
      anhMoi.onerror = () => {
        if (daHuy || luot !== luotNen) return;
        // Ảnh mới thiếu: ẩn cả ảnh cũ để lộ dải màu dự phòng đúng tông.
        anhMoi.hidden = true; anhMoi.classList.remove('hien-anh');
        anhCu.hidden = true; anhCu.classList.remove('hien-anh');
        anhBaoHien = anhMoi; anhBaoAn = anhCu;
      };
      anhMoi.src = `${THU_MUC}nen/${ten}.webp`;
      lopBao.classList.add('hien'); lopCanh.classList.add('an');
    }
    datHinh();
  }
  function daBaoDs() {
    try { const a = JSON.parse(sessionStorage.getItem('robot_da_bao') || '[]');
      return Array.isArray(a) ? a : []; } catch { return []; }
  }
  function ghiDaBao(ds) {
    try { sessionStorage.setItem('robot_da_bao', JSON.stringify(ds)); } catch {}
  }
  function capNhatDem() {
    tongBao = soBao + hangBao.length;
    demBao.textContent = tongBao > 1 ? `${soBao}/${tongBao}` : '';
  }
  function veChuBao() {
    if (mucBao) chuBao.textContent = [mucBao.ten, mucBao.phu].filter(Boolean).join(' · ');
  }
  function hienBaoKeTiep() {
    clearTimeout(henBao);
    mucBao = hangBao.shift() || null;
    if (!mucBao) { dai.hidden = true; soBao = 0; tongBao = 0; return; }
    soBao += 1;
    // Chỉ ghi đã báo khi dải lời báo thực sự hiện.
    const da = daBaoDs();
    if (!da.includes(mucBao.khoa)) ghiDaBao([...da, mucBao.khoa]);
    datNen(SU_KIEN_GAP[mucBao.khoa]);
    veChuBao(); capNhatDem();
    dai.hidden = false;
    // Hết 20 giây chỉ cụp cánh, giữ nguyên dải lời báo chưa xác nhận.
    henBao = setTimeout(() => { if (!daHuy && mucBao) cupCanh(); }, 20000);
  }
  function batDauBao() {
    if (dang === 'ha-canh' && butVe) return; // chờ hạ cánh xong (ended sẽ gọi lại)
    clearTimeout(henCup); henCup = 0; luotDien++; moDich = 1;
    if (butVe && dang !== 'giu-canh' && dang !== 'dang-canh') dien('dang-canh');
    if (!mucBao) hienBaoKeTiep();
  }
  function daBiet() {
    clearTimeout(henBao);
    if (hangBao.length) {
      // Huỷ lượt cụp cánh của mục trước và dang cánh lại cho mục sau.
      mucBao = null;
      batDauBao();
      return;
    }
    mucBao = null; dai.hidden = true; tongBao = 0; soBao = 0;
    const con = [...vanDeGap.values()][0];
    if (con) datNen(SU_KIEN_GAP[con.khoa]);
    if (dang === 'giu-canh' || dang === 'dang-canh') cupCanh();
  }
  nutBiet.addEventListener('click', daBiet, { signal });

  // hopLe: true = mọi số đo hợp lệ; false = chưa đọc được;
  // object = hợp lệ riêng từng khoá. Số đo hỏng không xoá cảnh báo
  // tương ứng, không xoá lịch sử đã báo, không tắt nền của nó.
  function suKien(ds, hopLe = true) {
    if (daHuy || hopLe === false) return;
    const khoaHopLe = (khoa) => hopLe === true || hopLe?.[khoa] === true;
    const gap = (Array.isArray(ds) ? ds : []).filter((m) => m && SU_KIEN_GAP[m.khoa]);
    const moi = new Map(gap.map((m) => [m.khoa, m]));
    const giuLai = [...vanDeGap.entries()]
      .filter(([khoa]) => !moi.has(khoa) && !khoaHopLe(khoa));
    const hieuLuc = new Map([...giuLai, ...moi]);
    // Lịch sử phiên cũng vậy: vừa mở lại trang, vanDeGap còn rỗng,
    // số đo chưa hợp lệ thì chưa được xoá khoá đã báo.
    ghiDaBao(daBaoDs().filter((k) => hieuLuc.has(k)
      || (Object.hasOwn(SU_KIEN_GAP, k) && !khoaHopLe(k))));
    vanDeGap = hieuLuc;
    // Cập nhật nội dung mục đang hiện/đang chờ, loại mục đã hết thật.
    hangBao = hangBao.filter((m) => hieuLuc.has(m.khoa)).map((m) => hieuLuc.get(m.khoa));
    if (mucBao && !hieuLuc.has(mucBao.khoa)) {
      clearTimeout(henBao); mucBao = null; dai.hidden = true;
      // Mục tự hết cũng phải dang cánh lại cho mục sau như bấm Đã biết.
      if (hangBao.length) batDauBao();
      else { soBao = 0; tongBao = 0; }
    } else if (mucBao) { mucBao = hieuLuc.get(mucBao.khoa); veChuBao(); }
    capNhatDem();
    if (!hieuLuc.size) {
      datNen('canh-nha');
      if (!mucBao && !hangBao.length && (dang === 'giu-canh' || dang === 'dang-canh')) cupCanh();
      return;
    }
    if (mucBao) datNen(SU_KIEN_GAP[mucBao.khoa]);
    else if (!hangBao.length) datNen(SU_KIEN_GAP[[...hieuLuc.values()][0].khoa]);
    const da = new Set(daBaoDs());
    const chua = gap.filter((m) => !da.has(m.khoa)
      && mucBao?.khoa !== m.khoa && !hangBao.some((x) => x.khoa === m.khoa));
    if (chua.length) {
      hangBao.push(...chua);
      capNhatDem();
      batDauBao();
    }
  }

  function apTroiNha() {
    if (daHuy || troiCongCuDuoc || !congCuLoi) return;
    const ma = maTroiNha && Object.hasOwn(TROI_HA_CANH, maTroiNha)
      ? TROI_HA_CANH[maTroiNha] : null;
    if (!ma) return;
    try { localStorage.setItem('troi_ngoai', JSON.stringify({ ma, luc: Date.now() })); } catch {}
    canhNha?.capNhat();
  }
  function troiNha(ma) {
    if (daHuy || typeof ma !== 'string' || !Object.hasOwn(TROI_HA_CANH, ma)) return;
    maTroiNha = ma;
    apTroiNha();
  }

  async function docTroi() {
    lucDocTroi = Date.now();
    try {
      const { congCu } = await napDoiSong();
      const tb = timDu(congCu, ['canh_bao', 'xem']);
      if (!tb || daHuy) { congCuLoi = true; apTroiNha(); return; }
      const kq = await goi(tb, 'xem', { so_ngay: 1, so_lieu: true }, () => !daHuy);
      const bayGio = kq?.du_lieu?.bay_gio || kq?.bay_gio;
      if (!bayGio || daHuy) { congCuLoi = true; apTroiNha(); return; }
      baoTroi?.(bayGio);
      const ma = maTroi(bayGio);
      if (!ma) { congCuLoi = true; apTroiNha(); return; }
      troiCongCuDuoc = true; congCuLoi = false;
      try { localStorage.setItem('troi_ngoai', JSON.stringify({ ma, luc: Date.now() })); } catch {}
      canhNha?.capNhat();
    } catch (e) {
      if (daHuy) return;
      congCuLoi = true;
      // Mất quyền/không còn nguồn: báo trang xoá ô Trời đã đọc trước đó,
      // lỗi tạm thời khác thì giữ nguyên.
      const maLoi = Number(e?.ma ?? e?.status ?? e?.code);
      if ([403, 404, 501].includes(maLoi)) {
        troiCongCuDuoc = false;
        baoTroi?.(null);
      }
      apTroiNha();
    }
  }
  function docTroiNeuCan() {
    if (!daHuy && !document.hidden && Date.now() - lucDocTroi >= 30 * 60000) void docTroi();
  }
  function tiepTucSong() {
    if (song?.playState === 'paused') song.play();
  }

  phim.addEventListener('ended', () => {
    if (daHuy || phim.loop) return;
    if (dang === 'ha-canh') {
      dien('dung');
      if (hangBao.length || mucBao) batDauBao();
    } else if (dang === 'dang-canh') dien(mucBao || hangBao.length ? 'giu-canh' : 'dung');
  }, { signal });
  phim.addEventListener('error', () => { if (dang && butVe) veTinh(); }, { signal });
  canvas.addEventListener('webglcontextlost', (e) => { e.preventDefault(); veTinh(); }, { signal });
  document.addEventListener('visibilitychange', () => {
    if (document.hidden) { luotPhat++; phim.pause(); dungVe(); song?.pause(); }
    else {
      // Đọc bù thời tiết không phụ thuộc khung có trong màn hay không.
      docTroiNeuCan();
      if (trongMan) {
        if (butVe) phat();
        tiepTucSong();
        chayVe();
      }
    }
  }, { signal });
  giamMQ.addEventListener?.('change', (e) => { if (e.matches) veTinh(); }, { signal });
  navigator.connection?.addEventListener?.('change', () => {
    if (navigator.connection.saveData) veTinh();
  }, { signal });

  const theoMan = new IntersectionObserver((ds) => {
    trongMan = !!ds[ds.length - 1]?.isIntersecting;
    if (!trongMan) { luotPhat++; phim.pause(); dungVe(); song?.pause(); }
    else if (!document.hidden) {
      if (butVe) phat();
      tiepTucSong();
      docTroiNeuCan();
      chayVe();
    }
  });
  theoMan.observe(khung);
  const theoCo = new ResizeObserver(() => { datHinh(); canhNha?.capNhat(); });
  theoCo.observe(khung);

  docBe(); datHinh();
  if (haCanh && butVe) { dien('ha-canh'); napSanDung(); }
  else dien('dung');
  chayVe();
  void docTroi();
  henTroi = setInterval(() => { if (!document.hidden) void docTroi(); }, 30 * 60000);

  return {
    dien, suKien, troiNha,
    huy() {
      if (daHuy) return; daHuy = true;
      clearTimeout(henBao); clearTimeout(henCup); clearInterval(henTroi);
      dungVe(); theoMan.disconnect(); theoCo.disconnect(); theoBe.disconnect();
      henNap?.abort();
      if (blobDung) URL.revokeObjectURL(blobDung);
      if (blobDangDung) URL.revokeObjectURL(blobDangDung);
      song?.cancel(); manDau?.remove();
      luotPhat++; phim.pause(); phim.removeAttribute('src'); try { phim.load(); } catch {}
      butVe?.don(); canhNha?.huy();
      nghe.abort(); dai.remove(); khung.remove();
    },
  };
}
