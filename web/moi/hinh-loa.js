// Hình loa theo đúng loại máy thật. Màu ở đây là màu của máy, không phải màu giao diện, nên không đổi theo bộ màu.
const NS = 'http://www.w3.org/2000/svg';
let dem = 0;

function ve(the, tt = {}, ...con) {
  const e = document.createElementNS(NS, the);
  for (const [k, v] of Object.entries(tt)) e.setAttribute(k, v);
  e.append(...con);
  return e;
}
const moc = (tt, ...muc) => ve('linearGradient', tt, ...muc.map(([o, c, a = 1]) => ve('stop', { offset: o, 'stop-color': c, 'stop-opacity': a })));
const tron = (ds, tt) => ds.map(([cx, cy, r]) => ve('circle', { cx, cy, r, ...tt }));

// Phicomm R1: trụ xám đen, vòng chấm trắng trên mặt, ba hàng lỗ quanh thân, đèn hắt dưới đáy.
function r1(id, phat) {
  const mat = Array.from({ length: 24 }, (_, i) => { const g = (i * Math.PI) / 12; return [100 + 41 * Math.cos(g), 47 + 11.5 * Math.sin(g), 1.8]; });
  const lo = [0, 1, 2].flatMap((h) => Array.from({ length: 15 }, (_, i) => { const g = ((i + (h % 2) / 2 + 0.5) * Math.PI) / 15.5; return [100 - 48 * Math.cos(g), 97 + h * 13 + 7 * Math.sin(g), 0.7 + 1.2 * Math.sin(g)]; }));
  return [
    ve('defs', {},
      moc({ id: id + 't' }, [0, '#4a5160'], [0.4, '#666d7b'], [0.8, '#23262d'], [1, '#1b1e24']),
      moc({ id: id + 'd' }, [0, '#e04fc0'], [0.5, '#5a5be0'], [1, '#4fc4d8']),
      ve('filter', { id: id + 'm', x: '-30%', y: '-80%', width: '160%', height: '260%' }, ve('feGaussianBlur', { stdDeviation: 7 }))),
    ve('ellipse', { cx: 100, cy: 166, rx: 62, ry: 17, fill: `url(#${id}d)`, filter: `url(#${id}m)`, opacity: phat ? 0.95 : 0.25 }),
    ve('path', { d: 'M50 47V162A50 14 0 0 0 150 162V47Z', fill: `url(#${id}t)` }),
    ...tron(lo, { fill: '#9aa0ac', opacity: 0.55 }),
    ve('ellipse', { cx: 100, cy: 47, rx: 50, ry: 15, fill: '#262a32', stroke: '#eef0f4', 'stroke-width': 1.2 }),
    ...tron(mat, { fill: '#f2f3f6' }),
    ve('ellipse', { cx: 100, cy: 47, rx: 13, ry: 4, fill: '#15171c', stroke: '#eef0f4', 'stroke-width': 0.8 }),
  ];
}

// Google Home Mini: hình viên sỏi dẹt, nửa trên bọc vải xám, đế nhựa trắng, bốn chấm đèn thẳng hàng ở giữa mặt.
function mini(id, phat) {
  return [
    ve('defs', {},
      ve('radialGradient', { id: id + 'v', cx: '42%', cy: '28%', r: '80%' }, ve('stop', { offset: 0, 'stop-color': '#c9ccd1' }), ve('stop', { offset: 0.6, 'stop-color': '#a2a6ad' }), ve('stop', { offset: 1, 'stop-color': '#72767e' })),
      moc({ id: id + 'n', x2: 0, y2: 1 }, [0, '#f1f2f4'], [1, '#b9bcc2']),
      ve('pattern', { id: id + 's', width: 5, height: 5, patternUnits: 'userSpaceOnUse', patternTransform: 'rotate(38)' }, ve('path', { d: 'M0 2.5H5M2.5 0V5', stroke: '#5f636b', 'stroke-width': 0.7, opacity: 0.45 }))),
    ve('ellipse', { cx: 100, cy: 148, rx: 66, ry: 8, fill: '#000000', opacity: 0.28 }),
    ve('path', { d: 'M24 112C26 136 58 147 100 147S174 136 176 112Z', fill: `url(#${id}n)` }),
    ...[`url(#${id}v)`, `url(#${id}s)`].map((fill) => ve('path', { d: 'M23 112C21 82 56 63 100 63S179 82 177 112C172 125 140 131 100 131S28 125 23 112Z', fill })),
    ...tron([[79, 92, 3.6], [93, 92, 3.6], [107, 92, 3.6], [121, 92, 3.6]], { fill: '#ffffff', opacity: phat ? 1 : 0.35 }),
  ];
}

function tivi(id, phat) {
  return [
    ve('defs', {}, moc({ id: id + 'h', x2: 1, y2: 1 }, [0, '#2f5d8c'], [1, '#3a2c66'])),
    ve('rect', { x: 14, y: 42, width: 172, height: 102, rx: 5, fill: '#17191e', stroke: '#5b606b', 'stroke-width': 1.5 }),
    ve('rect', { x: 20, y: 48, width: 160, height: 89, rx: 2, fill: phat ? `url(#${id}h)` : '#23262d' }),
    ve('path', { d: 'M58 144L48 160M142 144L152 160', stroke: '#5b606b', 'stroke-width': 5, 'stroke-linecap': 'round' }),
  ];
}

function manHinh(id, phat) {
  return [
    ve('defs', {}, moc({ id: id + 'h', x2: 1, y2: 1 }, [0, '#2f5d8c'], [1, '#3a2c66'])),
    ve('path', { d: 'M66 140H134L146 162H54Z', fill: '#8b909a' }),
    ve('rect', { x: 30, y: 44, width: 140, height: 98, rx: 10, fill: '#e4e6ea' }),
    ve('rect', { x: 39, y: 53, width: 122, height: 80, rx: 3, fill: phat ? `url(#${id}h)` : '#23262d' }),
  ];
}

function thanh() {
  return [
    ve('rect', { x: 8, y: 84, width: 184, height: 34, rx: 12, fill: '#2b2f37', stroke: '#5b606b', 'stroke-width': 1.2 }),
    ...tron(Array.from({ length: 66 }, (_, i) => [24 + (i % 22) * 7.2, 93 + Math.floor(i / 22) * 8, 1.4]), { fill: '#7d838f' }),
  ];
}

// Chưa biết loại máy: hình loa trung tính, không giả làm máy nào.
function chung(id, phat) {
  return [
    ve('rect', { x: 58, y: 34, width: 84, height: 132, rx: 14, fill: '#2b2f37', stroke: '#6a707c', 'stroke-width': 1.5 }),
    ...tron([[100, 68, 15], [100, 120, 29]], { fill: '#1a1d22', stroke: '#6a707c', 'stroke-width': 2 }),
    ...tron([[100, 68, 5], [100, 120, 10]], { fill: phat ? '#9aa3b5' : '#535965' }),
  ];
}

const HINH = { r1: [r1, 'Phicomm R1'], 'google-mini': [mini, 'Google Home Mini'], tivi: [tivi, 'Tivi'], 'man-hinh': [manHinh, 'Màn hình thông minh'], thanh: [thanh, 'Loa thanh'], chung: [chung, 'Loa khác'] };
const NHO = 'web2api_hinh_loa';
const doc = () => { try { return JSON.parse(localStorage.getItem(NHO)) || {}; } catch { return {}; } };

export const CAC_HINH = Object.entries(HINH).map(([gt, [, chu]]) => ({ gt, chu }));

/** Loại hình của một thiết bị: người dùng đã chọn, rồi hãng và đời máy do máy chủ báo, rồi loại thiết bị. */
export function loaiHinh(tb) {
  const chon = doc()[tb.id];
  if (HINH[chon]) return chon;
  const t = tb.thuoc_tinh || {};
  const may = `${t.hang || ''} ${t.doi_may || ''}`.toLowerCase();
  if (/phicomm/.test(may)) return 'r1';
  if (/(google|nest)[ a-z]* mini/.test(may)) return 'google-mini';
  if (/nest hub|echo show/.test(may)) return 'man-hinh';
  if (/soundbar/.test(may)) return 'thanh';
  return t.device_class === 'tv' ? 'tivi' : 'chung';
}

export function chonHinh(id, loai) {
  localStorage.setItem(NHO, JSON.stringify({ ...doc(), [id]: loai }));
}

/** SVG vuông 200x200, co giãn theo khung chứa. `phat`: đang phát thì đèn của máy sáng. */
export function hinhLoa(loai, { phat = false } = {}) {
  const [dung, ten] = HINH[loai] || HINH.chung;
  return ve('svg', { viewBox: '0 0 200 200', role: 'img', 'aria-label': ten, width: '100%', height: '100%' }, ...dung(`loa${++dem}`, phat));
}
