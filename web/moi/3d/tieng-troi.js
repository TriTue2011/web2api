// Tiếng trời dùng chung: mưa, mưa phùn, dông, bão, gió rét.
// Tệp lặp nằm ở web/3d/tieng/<trời>.m4a (cùng gốc tài nguyên với canh.json).
const TROI_CO_TIENG = new Set(['mua', 'mua-phun', 'dong', 'bao', 'gio-ret']);
const AM_LUONG = 0.5;
const kep = (x, a, b) => Math.max(a, Math.min(b, x));

export function tiengTroi() {
  let bat = true;
  try { bat = localStorage.getItem('tieng_canh') !== '0'; } catch { /* Mặc định bật. */ }
  let song = true;
  let troiMuon = '';
  let mucTong = AM_LUONG;
  let ctx = null;
  let tong = null;
  let hienTai = null; // { ten, nguon, gain }
  let daCuChi = false;
  let phien = 0;
  const demTep = new Map(); // ten -> Promise<ArrayBuffer|null>
  const demGiaiMa = new Map(); // ten -> Promise<AudioBuffer|null>

  function luu() {
    try { localStorage.setItem('tieng_canh', bat ? '1' : '0'); } catch { /* Vẫn đổi trong phiên này. */ }
  }
  function taiTep(ten) {
    if (!demTep.has(ten)) {
      demTep.set(ten, (async () => {
        try {
          const r = await fetch(new URL(`../../3d/tieng/${ten}.m4a`, import.meta.url), { credentials: 'same-origin' });
          if (!r.ok) return null;
          return await r.arrayBuffer();
        } catch { return null; }
      })());
    }
    return demTep.get(ten);
  }
  function giaiMa(ten) {
    if (!demGiaiMa.has(ten)) {
      demGiaiMa.set(ten, (async () => {
        const duLieu = await taiTep(ten);
        if (!duLieu || !ctx) return null;
        try { return await ctx.decodeAudioData(duLieu.slice(0)); } catch { return null; }
      })());
    }
    return demGiaiMa.get(ten);
  }
  function taoCtx() {
    if (ctx) return true;
    const AC = window.AudioContext || window.webkitAudioContext;
    if (!AC) return false;
    try {
      ctx = new AC();
      tong = ctx.createGain();
      tong.gain.value = 0;
      tong.connect(ctx.destination);
      return true;
    } catch { ctx = null; tong = null; return false; }
  }
  function datTong(giay) {
    if (!ctx || !tong) return;
    const t = ctx.currentTime;
    try {
      tong.gain.cancelScheduledValues(t);
      tong.gain.setValueAtTime(tong.gain.value, t);
      tong.gain.linearRampToValueAtTime(bat ? mucTong : 0, t + Math.max(0.01, giay));
    } catch { /* Giữ mức cũ. */ }
  }
  function dungNguon(muc, giay) {
    if (!muc || !ctx) return;
    const t = ctx.currentTime;
    try {
      muc.gain.gain.cancelScheduledValues(t);
      muc.gain.gain.setValueAtTime(muc.gain.gain.value, t);
      muc.gain.gain.linearRampToValueAtTime(0, t + Math.max(0.01, giay));
      muc.nguon.stop(t + giay + 0.05);
    } catch { /* Đã dừng. */ }
    setTimeout(() => { try { muc.nguon.disconnect(); muc.gain.disconnect(); } catch { /* Đã gỡ. */ } }, giay * 1000 + 120);
  }
  async function phat(giayVao) {
    if (!song || !bat || !daCuChi || document.hidden) return;
    const ten = TROI_CO_TIENG.has(troiMuon) ? troiMuon : '';
    if (!ten) {
      phien += 1;
      if (hienTai) { dungNguon(hienTai, 1.5); hienTai = null; }
      return;
    }
    if (hienTai?.ten === ten) { datTong(giayVao); return; }
    if (!taoCtx()) return;
    const so = ++phien;
    try { await ctx.resume(); } catch { return; }
    if (!song || !bat || so !== phien || troiMuon !== ten || document.hidden) return;
    const dem = await giaiMa(ten);
    if (!dem) {
      demGiaiMa.delete(ten); demTep.delete(ten);
      if (song && so === phien && troiMuon === ten && hienTai) { dungNguon(hienTai, 1.5); hienTai = null; }
      return;
    }
    if (!song || !bat || so !== phien || troiMuon !== ten || document.hidden) return;
    if (hienTai?.ten === ten) { datTong(giayVao); return; }
    let nguon; let gain;
    try {
      nguon = ctx.createBufferSource();
      nguon.buffer = dem;
      nguon.loop = true;
      gain = ctx.createGain();
      gain.gain.value = 0;
      nguon.connect(gain);
      gain.connect(tong);
      nguon.start();
    } catch { return; }
    const cu = hienTai;
    hienTai = { ten, nguon, gain };
    const t = ctx.currentTime;
    try {
      gain.gain.setValueAtTime(0, t);
      gain.gain.linearRampToValueAtTime(1, t + Math.max(0.01, giayVao));
    } catch { gain.gain.value = 1; }
    datTong(giayVao);
    if (cu) dungNguon(cu, 1.5);
  }
  function cuChi() {
    if (!song || daCuChi) return;
    daCuChi = true;
    goCuChi();
    if (bat) phat(1).catch(() => {});
  }
  function goCuChi() {
    removeEventListener('pointerdown', cuChi, true);
    removeEventListener('keydown', cuChi, true);
    removeEventListener('touchstart', cuChi, true);
  }
  function anHien() {
    if (!song) return;
    if (document.hidden) { ctx?.suspend().catch(() => {}); }
    else if (bat && daCuChi) {
      if (ctx) ctx.resume().then(() => { if (song && bat && !document.hidden) phat(hienTai ? 0.3 : 1).catch(() => {}); }).catch(() => {});
      else phat(1).catch(() => {});
    }
  }
  addEventListener('pointerdown', cuChi, true);
  addEventListener('keydown', cuChi, true);
  addEventListener('touchstart', cuChi, true);
  document.addEventListener('visibilitychange', anHien);

  return {
    dat(troi) {
      if (!song) return;
      const moi = typeof troi === 'string' ? troi : '';
      if (moi === troiMuon) return;
      troiMuon = moi;
      if (TROI_CO_TIENG.has(moi)) taiTep(moi).catch(() => {});
      if (bat && daCuChi) phat(1.5).catch(() => {});
      else if (!TROI_CO_TIENG.has(moi) && hienTai) { phien += 1; dungNguon(hienTai, 1.5); hienTai = null; }
    },
    bat() {
      if (!song) return;
      bat = true; luu();
      daCuChi = true; goCuChi();
      phat(1).catch(() => {});
    },
    tat() {
      if (!song) return;
      bat = false; luu();
      phien += 1;
      datTong(0.3);
      if (hienTai) { dungNguon(hienTai, 0.3); hienTai = null; }
    },
    dangBat() { return song && bat; },
    ha(muc, giay = 0.6) {
      if (!song || !Number.isFinite(Number(muc))) return;
      mucTong = kep(Number(muc), 0, AM_LUONG);
      datTong(Number.isFinite(Number(giay)) ? Math.max(0.01, Number(giay)) : 0.6);
    },
    huy() {
      if (!song) return;
      song = false;
      phien += 1;
      goCuChi();
      document.removeEventListener('visibilitychange', anHien);
      if (hienTai) { dungNguon(hienTai, 0.05); hienTai = null; }
      if (ctx) { const c = ctx; ctx = null; tong = null; c.close().catch(() => {}); }
    },
  };
}
