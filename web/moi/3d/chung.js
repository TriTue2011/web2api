// Phần dùng chung cho mô đun 3D: nạp three.js, dựng cảnh, vòng vẽ tiết kiệm pin.
// taoVongVe(canvas, { giam, khoiTao }) -> { yeuCauVe, huy }
// khoiTao(T, scene, camera) -> { capNhat(gio, dt, dungYen), huy }
export function taoVongVe(canvas, { giam = false, khoiTao } = {}) {
  if (!canvas || typeof khoiTao !== 'function') throw new Error('Thiếu canvas hoặc hàm dựng cảnh.');
  let huyRoi = false;
  let T = null;
  let renderer = null;
  let scene = null;
  let camera = null;
  let vat = null;
  let raf = 0;
  let dangChay = false;
  let trongMan = true;
  let tiLe = Math.min(window.devicePixelRatio || 1, 2);
  let khungToiThieu = 0; // 0: tối đa 60 hình/giây, 1000/30: giảm còn 30
  let lanVeTruoc = 0;
  let gioBatDau = performance.now();
  let tongThoiGianKhung = 0;
  let soKhungDo = 0;
  let daHaTiLe = false;
  let daGiamToc = false;
  let canVeTinh = true;

  function coCanvas() {
    const r = canvas.getBoundingClientRect();
    return { rong: Math.max(1, Math.round(r.width)), cao: Math.max(1, Math.round(r.height)) };
  }
  function doiCo() {
    if (!renderer || !camera) return;
    const { rong, cao } = coCanvas();
    renderer.setPixelRatio(tiLe);
    renderer.setSize(rong, cao, false);
    camera.aspect = rong / cao;
    // Giữ nhân vật vừa khung ở cả màn hẹp lẫn rộng.
    camera.fov = camera.aspect < 0.8 ? 46 : camera.aspect < 1.2 ? 40 : 36;
    camera.updateProjectionMatrix();
    canVeTinh = true;
    yeuCauVe();
  }
  function veMotKhung(dungYen) {
    if (!renderer || !vat) return;
    const nay = performance.now();
    const dt = dungYen ? 0 : Math.min(0.05, Math.max(0.001, (nay - (lanVeTruoc || nay)) / 1000));
    lanVeTruoc = nay;
    vat.capNhat((nay - gioBatDau) / 1000, dt, dungYen);
    renderer.render(scene, camera);
  }
  function vong(nay) {
    raf = 0;
    if (huyRoi || giam || document.hidden || !trongMan || !renderer) { dangChay = false; return; }
    dangChay = true;
    if (khungToiThieu && nay - lanVeTruoc < khungToiThieu - 1) {
      raf = requestAnimationFrame(vong);
      return;
    }
    const batDau = performance.now();
    veMotKhung(false);
    const ton = performance.now() - batDau;
    if (soKhungDo < 60) {
      tongThoiGianKhung += ton;
      soKhungDo += 1;
      if (soKhungDo === 60 && tongThoiGianKhung / 60 > 32 && !daHaTiLe) {
        daHaTiLe = true;
        tiLe = Math.max(1, tiLe * 0.65);
        soKhungDo = 0;
        tongThoiGianKhung = 0;
        doiCo();
      } else if (soKhungDo === 60 && daHaTiLe && tongThoiGianKhung / 60 > 32 && !daGiamToc) {
        daGiamToc = true;
        khungToiThieu = 1000 / 30;
      }
    }
    raf = requestAnimationFrame(vong);
  }
  function batDau() {
    if (huyRoi || !renderer) return;
    if (giam) {
      if (canVeTinh) { canVeTinh = false; veMotKhung(true); }
      return;
    }
    if (!dangChay && !document.hidden && trongMan && !raf) raf = requestAnimationFrame(vong);
  }
  function yeuCauVe() {
    canVeTinh = true;
    batDau();
  }
  function khiAnHien() {
    if (document.hidden) {
      if (raf) cancelAnimationFrame(raf);
      raf = 0;
      dangChay = false;
    } else batDau();
  }
  function khiMatNgucanh(e) {
    e.preventDefault();
    if (raf) cancelAnimationFrame(raf);
    raf = 0;
    dangChay = false;
  }
  function khiCoLai() { doiCo(); batDau(); }

  const quanSatCo = typeof ResizeObserver === 'function' ? new ResizeObserver(doiCo) : null;
  if (quanSatCo) quanSatCo.observe(canvas);
  const quanSatMan = typeof IntersectionObserver === 'function'
    ? new IntersectionObserver((muc) => {
      trongMan = muc.some((m) => m.isIntersecting);
      if (!trongMan) {
        if (raf) cancelAnimationFrame(raf);
        raf = 0;
        dangChay = false;
      } else batDau();
    }, { threshold: 0.01 })
    : null;
  if (quanSatMan) quanSatMan.observe(canvas);
  document.addEventListener('visibilitychange', khiAnHien);
  canvas.addEventListener('webglcontextlost', khiMatNgucanh);
  canvas.addEventListener('webglcontextrestored', khiCoLai);

  import('../../3d/three.js').then((mod) => {
    if (huyRoi) return;
    T = mod;
    renderer = new T.WebGLRenderer({ canvas, alpha: true, antialias: true, powerPreference: 'low-power' });
    renderer.setClearColor(0x000000, 0);
    if ('outputColorSpace' in renderer && T.SRGBColorSpace) renderer.outputColorSpace = T.SRGBColorSpace;
    if (T.ACESFilmicToneMapping) { renderer.toneMapping = T.ACESFilmicToneMapping; renderer.toneMappingExposure = 1.05; }
    scene = new T.Scene();
    camera = new T.PerspectiveCamera(38, 1, 0.1, 60);
    camera.position.set(0, 1.75, 7.2);
    camera.lookAt(0, 1.55, 0);
    vat = khoiTao(T, scene, camera) || {};
    if (typeof vat.capNhat !== 'function') vat.capNhat = () => {};
    doiCo();
    batDau();
  }).catch((e) => {
    // Nơi gọi đã nhận vòng vẽ đồng bộ; báo lỗi qua sự kiện để trang tự ẩn canvas.
    if (!huyRoi) canvas.dispatchEvent(new CustomEvent('loi-3d', { detail: e }));
  });

  return {
    yeuCauVe,
    huy() {
      if (huyRoi) return;
      huyRoi = true;
      if (raf) cancelAnimationFrame(raf);
      document.removeEventListener('visibilitychange', khiAnHien);
      canvas.removeEventListener('webglcontextlost', khiMatNgucanh);
      canvas.removeEventListener('webglcontextrestored', khiCoLai);
      if (quanSatCo) quanSatCo.disconnect();
      if (quanSatMan) quanSatMan.disconnect();
      try { if (vat && vat.huy) vat.huy(); } catch { /* bỏ qua khi dọn */ }
      if (scene) {
        scene.traverse((o) => {
          if (o.geometry) o.geometry.dispose();
          const ds = Array.isArray(o.material) ? o.material : (o.material ? [o.material] : []);
          for (const m of ds) {
            for (const k of Object.keys(m)) {
              const v = m[k];
              if (v && v.isTexture) v.dispose();
            }
            m.dispose();
          }
        });
      }
      if (renderer) {
        renderer.dispose();
        if (renderer.forceContextLoss) renderer.forceContextLoss();
      }
      vat = null; scene = null; camera = null; renderer = null; T = null;
    },
  };
}
