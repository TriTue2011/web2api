// Biểu đồ một chỉ số. Không tải phông chữ hay thư viện bên ngoài.
import { h, toast } from './bo-phan.js';

const SVG_NS = 'http://www.w3.org/2000/svg';

function svg(the, thuocTinh = {}, chu) {
  const el = document.createElementNS(SVG_NS, the);
  for (const [k, v] of Object.entries(thuocTinh)) {
    if (v !== null && v !== undefined) el.setAttribute(k, String(v));
  }
  if (chu !== undefined) el.textContent = String(chu);
  return el;
}

function soHopLe(v) {
  if (v === null || v === undefined || typeof v === 'boolean') return null;
  if (typeof v === 'string' && !v.trim()) return null;
  const so = Number(v);
  return Number.isFinite(so) ? so : null;
}

function layThoiGian(t) {
  if (t instanceof Date) {
    const so = t.getTime();
    return Number.isFinite(so) ? so : null;
  }
  if (typeof t === 'string') {
    const chu = t.trim();
    if (!chu) return null;
    const gio = /^([01]?\d|2[0-3]):([0-5]\d)(?::([0-5]\d))?$/.exec(chu);
    if (gio) {
      const d = new Date();
      d.setHours(Number(gio[1]), Number(gio[2]), Number(gio[3] || 0), 0);
      return d.getTime();
    }
    if (!/^-?\d+(?:\.\d+)?$/.test(chu)) {
      const ms = Date.parse(chu);
      return Number.isFinite(ms) ? ms : null;
    }
  }
  const so = soHopLe(t);
  if (so === null) return null;
  const ms = Math.abs(so) < 100000000000 ? so * 1000 : so;
  return Number.isFinite(new Date(ms).getTime()) ? ms : null;
}

function chuanHoa(diem) {
  if (!Array.isArray(diem)) return [];
  const ds = [];
  for (const d of diem) {
    if (!d) continue;
    const t = layThoiGian(d.t);
    const v = soHopLe(d.v);
    if (t === null || v === null) continue;
    ds.push({ t, v });
  }
  ds.sort((a, b) => a.t - b.t);
  return ds;
}

const soDayDu = new Intl.NumberFormat('vi-VN', {
  maximumSignificantDigits: 12,
});

const soRutGon = new Intl.NumberFormat('vi-VN', {
  notation: 'compact',
  maximumSignificantDigits: 3,
});

const soKhoaHoc = new Intl.NumberFormat('vi-VN', {
  notation: 'scientific',
  maximumSignificantDigits: 3,
});

const gioPhut = new Intl.DateTimeFormat('vi-VN', {
  hour: '2-digit',
  minute: '2-digit',
  hourCycle: 'h23',
});

const gioGiay = new Intl.DateTimeFormat('vi-VN', {
  hour: '2-digit',
  minute: '2-digit',
  second: '2-digit',
  hourCycle: 'h23',
});

const ngayThang = new Intl.DateTimeFormat('vi-VN', {
  day: '2-digit',
  month: '2-digit',
});

const ngayGio = new Intl.DateTimeFormat('vi-VN', {
  day: '2-digit',
  month: '2-digit',
  year: 'numeric',
  hour: '2-digit',
  minute: '2-digit',
  second: '2-digit',
  hourCycle: 'h23',
});

function gioTruc(t, khoang) {
  if (khoang >= 86400000) return ngayThang.format(t);
  if (khoang < 60000) return gioGiay.format(t);
  return gioPhut.format(t);
}

function gioChiTiet(t) {
  return ngayGio.format(t);
}

function gioiHan(so, nho, lon) {
  return Math.min(lon, Math.max(nho, so));
}

function timGanNhat(ds, t) {
  let trai = 0;
  let phai = ds.length - 1;
  while (trai < phai) {
    const giua = Math.floor((trai + phai) / 2);
    if (ds[giua].t < t) trai = giua + 1;
    else phai = giua;
  }
  if (trai > 0 && Math.abs(ds[trai - 1].t - t) <= Math.abs(ds[trai].t - t)) {
    return trai - 1;
  }
  return trai;
}

function mienSo(ds, thap, cao, cot) {
  let nho = Infinity;
  let lon = -Infinity;
  for (const d of ds) {
    nho = Math.min(nho, d.v);
    lon = Math.max(lon, d.v);
  }

  const duoi = soHopLe(thap);
  const tren = soHopLe(cao);
  let min = duoi === null ? nho : Math.min(duoi, nho);
  let max = tren === null ? lon : Math.max(tren, lon);

  if (cot && duoi === null) min = Math.min(0, min);
  if (cot && tren === null) max = Math.max(0, max);

  if (min === max) {
    const le = Math.abs(min) * 0.05 || 1;
    min -= le;
    max += le;
  } else if (!cot) {
    const le = (max - min) * 0.06;
    if (duoi === null) min -= le;
    if (tren === null) max += le;
  }

  return { min, max, nho, lon };
}

function dinhDangTruc(v, buoc) {
  const bac = Math.abs(buoc) > 0 ? Math.floor(Math.log10(Math.abs(buoc))) : 0;
  const soLe = gioiHan(1 - bac, 0, 10);
  const giaTri = Math.abs(v) < Math.abs(buoc) * 0.000001 ? 0 : v;
  if (Math.abs(giaTri) >= 1000000) return soRutGon.format(giaTri);
  if (giaTri !== 0 && Math.abs(giaTri) < 0.0000001) return soKhoaHoc.format(giaTri);
  return giaTri.toLocaleString('vi-VN', { maximumFractionDigits: soLe });
}

export function bieuDo({
  diem = [],
  donVi = '',
  ten = '',
  khoang = [],
  chon,
  doiKhoang,
  thap,
  cao,
  dang = 'duong',
} = {}) {
  const laCot = dang === 'cot';
  const nhan = ten || 'Biểu đồ';
  const don = String(donVi || '').trim();
  const dsKhoang = Array.isArray(khoang) ? khoang.filter((x) => x && x.ma != null) : [];
  let dangChon = dsKhoang.find((x) => String(x.ma) === String(chon))?.ma
    ?? dsKhoang[0]?.ma;
  let ds = [];
  let viTri = -1;
  let khungVe = 0;
  let luotDoi = 0;
  let daHuy = false;
  let rongCu = -1;
  let coChuCu = -1;
  let toaDo = null;

  const goc = h('figure', { class: 'bieu-do', 'aria-label': nhan });
  const dau = h('div', { class: 'bd-dau' });
  const hangKhoang = h('div', {
    class: 'bd-khoang',
    role: 'group',
    'aria-label': 'Khoảng thời gian',
    'data-hang-truot': '',
  });
  const vung = h('div', { class: 'bd-vung' });
  const hinh = svg('svg', {
    class: 'bd-hinh',
    xmlns: SVG_NS,
    role: 'img',
    tabindex: '0',
    'aria-label': nhan,
    'aria-keyshortcuts': 'ArrowLeft ArrowRight Home End',
    preserveAspectRatio: 'none',
  });
  const thieu = h('div', {
    class: 'bd-thieu chu-phu',
    role: 'status',
  }, 'Chưa đủ dữ liệu để vẽ');
  const chiTiet = h('output', {
    class: 'bd-chi-tiet',
    'aria-live': 'polite',
    'aria-atomic': 'true',
  });
  const huongDan = h('span', { class: 'chi-doc-man-hinh' },
    'Dùng phím mũi tên trái và phải để xem từng điểm.');
  const tomTat = h('span', { class: 'chi-doc-man-hinh' });
  const maRieng = typeof crypto.randomUUID === 'function'
    ? crypto.randomUUID()
    : `${Date.now()}-${Math.random().toString(36).slice(2)}`;
  tomTat.id = `bd-tom-tat-${maRieng}`;
  huongDan.id = `bd-huong-dan-${maRieng}`;
  hinh.setAttribute('aria-describedby', `${tomTat.id} ${huongDan.id}`);

  if (ten || don) {
    const tieuDe = h('figcaption', { class: 'bd-ten' });
    if (ten) tieuDe.append(h('span', {}, ten));
    if (don) tieuDe.append(h('span', { class: 'bd-don-vi chu-phu' }, don));
    dau.append(tieuDe);
  }

  function giaTri(v) {
    return `${soDayDu.format(v)}${don ? ` ${don}` : ''}`;
  }

  function dongBoKhoang() {
    for (const nut of hangKhoang.querySelectorAll('button')) {
      nut.setAttribute('aria-pressed', String(nut.dataset.khoang === String(dangChon)));
    }
  }

  async function chonKhoang(muc) {
    if (daHuy || String(muc.ma) === String(dangChon)) return;
    const cu = dangChon;
    const luot = ++luotDoi;
    dangChon = muc.ma;
    dongBoKhoang();
    if (typeof doiKhoang !== 'function') return;

    hangKhoang.setAttribute('aria-busy', 'true');
    try {
      const ketQua = await doiKhoang(muc.ma);
      if (daHuy || luot !== luotDoi) return;
      if (Array.isArray(ketQua)) capNhat(ketQua);
    } catch (e) {
      if (daHuy || luot !== luotDoi) return;
      dangChon = cu;
      dongBoKhoang();
      toast(e?.message || 'Không đổi được khoảng thời gian.');
    } finally {
      if (!daHuy && luot === luotDoi) hangKhoang.removeAttribute('aria-busy');
    }
  }

  if (dsKhoang.length) {
    for (const muc of dsKhoang) {
      hangKhoang.append(h('button', {
        class: 'nut nut-nho bd-nut-khoang',
        type: 'button',
        'data-khoang': String(muc.ma),
        'aria-pressed': String(String(muc.ma) === String(dangChon)),
        onclick: () => { void chonKhoang(muc); },
      }, muc.ten || String(muc.ma)));
    }
    dau.append(hangKhoang);
  }

  if (dau.childNodes.length) goc.append(dau);
  vung.append(hinh, thieu);
  goc.append(vung, chiTiet, tomTat, huongDan);

  const veChu = document.createElement('canvas').getContext('2d');
  const vach = svg('line', { class: 'bd-vach', 'aria-hidden': 'true' });
  const cham = svg('circle', { class: 'bd-cham', r: 4, 'aria-hidden': 'true' });

  function anDau() {
    viTri = -1;
    vach.setAttribute('visibility', 'hidden');
    cham.setAttribute('visibility', 'hidden');
    chiTiet.textContent = '';
  }

  function hienDau(i) {
    if (!toaDo || ds.length < 2) return;
    const moi = gioiHan(i, 0, ds.length - 1);
    const d = ds[moi];
    const x = toaDo.x(d, moi);
    const y = toaDo.y(d.v);
    viTri = moi;

    vach.setAttribute('x1', String(x));
    vach.setAttribute('x2', String(x));
    vach.setAttribute('y1', String(toaDo.tren));
    vach.setAttribute('y2', String(toaDo.duoi));
    vach.setAttribute('visibility', 'visible');
    cham.setAttribute('cx', String(x));
    cham.setAttribute('cy', String(y));
    cham.setAttribute('visibility', 'visible');

    const chu = `${gioChiTiet(d.t)} · ${giaTri(d.v)}`;
    if (chiTiet.textContent !== chu) chiTiet.textContent = chu;
  }

  function doChu(chu, coChu) {
    return veChu ? veChu.measureText(chu).width : String(chu).length * coChu * 0.65;
  }

  function ve() {
    khungVe = 0;
    if (daHuy || ds.length < 2) return;

    const rong = Math.floor(vung.getBoundingClientRect().width || vung.clientWidth);
    if (rong < 1) return;

    const kieu = getComputedStyle(hinh);
    const coChu = parseFloat(kieu.fontSize) || 14;
    const caoHinh = Math.max(190, Math.ceil(coChu * 12));
    rongCu = rong;
    coChuCu = coChu;

    if (veChu) veChu.font = `${kieu.fontWeight} ${coChu}px ${kieu.fontFamily}`;

    hinh.setAttribute('viewBox', `0 0 ${rong} ${caoHinh}`);
    hinh.setAttribute('width', '100%');
    hinh.setAttribute('height', String(caoHinh));

    const { min, max, nho, lon } = mienSo(ds, thap, cao, laCot);
    const khoangSo = max - min;
    const dauGio = ds[0].t;
    const cuoiGio = ds.at(-1).t;
    const khoangGio = cuoiGio - dauGio;
    const soVach = 4;
    const buoc = khoangSo / soVach;
    const nhanSo = [];

    for (let i = 0; i <= soVach; i++) {
      const v = min + buoc * i;
      let chu = dinhDangTruc(v, buoc);
      const rongToiDa = Math.max(36, rong * 0.33);
      if (doChu(chu, coChu) > rongToiDa) chu = soRutGon.format(v);
      if (doChu(chu, coChu) > rongToiDa) chu = soKhoaHoc.format(v);
      nhanSo.push({ v, chu });
    }

    const chuDai = Math.max(...nhanSo.map((m) => doChu(m.chu, coChu)));
    const trai = Math.ceil(chuDai) + 10;
    const phai = Math.max(trai + 1, rong - 7);
    const tren = Math.ceil(coChu * 0.85) + 4;
    const duoi = caoHinh - Math.ceil(coChu * 2) - 4;
    const rongVe = phai - trai;
    const caoVe = duoi - tren;
    const leCot = laCot ? Math.min(18, rongVe / (ds.length * 2)) : 0;

    const x = (d, i) => {
      const tyLe = khoangGio > 0
        ? (d.t - dauGio) / khoangGio
        : i / Math.max(1, ds.length - 1);
      return trai + leCot + tyLe * Math.max(1, rongVe - leCot * 2);
    };

    const y = (v) => {
      const tyLe = khoangSo > 0 ? (v - min) / khoangSo : 0.5;
      return duoi - gioiHan(tyLe, 0, 1) * caoVe;
    };

    toaDo = { trai, phai, tren, duoi, x, y, dauGio, khoangGio, leCot };

    const chuTomTat = `Nhỏ nhất: ${giaTri(nho)}. Lớn nhất: ${giaTri(lon)}. `
      + `Mới nhất: ${giaTri(ds.at(-1).v)}, lúc ${gioChiTiet(ds.at(-1).t)}.`;
    tomTat.textContent = chuTomTat;
    hinh.setAttribute('aria-label', `${nhan}. ${chuTomTat}`);

    const noiDung = document.createDocumentFragment();
    noiDung.append(svg('title', {}, nhan));
    noiDung.append(svg('desc', {}, chuTomTat));

    const luoi = svg('g', { class: 'bd-luoi', 'aria-hidden': 'true' });
    const truc = svg('g', { class: 'bd-truc', 'aria-hidden': 'true' });

    for (const m of nhanSo) {
      const yy = y(m.v);
      luoi.append(svg('line', {
        x1: trai, x2: phai, y1: yy, y2: yy,
        'vector-effect': 'non-scaling-stroke',
      }));
      truc.append(svg('text', {
        x: trai - 7,
        y: yy,
        'text-anchor': 'end',
        'dominant-baseline': 'central',
      }, m.chu));
    }

    const chuDau = gioTruc(dauGio, khoangGio);
    const chuCuoi = gioTruc(cuoiGio, khoangGio);
    const rongGio = Math.max(doChu(chuDau, coChu), doChu(chuCuoi, coChu));
    const soMoc = gioiHan(Math.floor(rongVe / (rongGio + 24)) + 1, 2, 6);
    let ketThucChu = -Infinity;

    for (let i = 0; i < soMoc; i++) {
      const tyLe = i / (soMoc - 1);
      const t = dauGio + khoangGio * tyLe;
      const xx = trai + rongVe * tyLe;
      const chu = gioTruc(t, khoangGio);
      const doDai = doChu(chu, coChu);
      const neo = i === 0 ? 'start' : i === soMoc - 1 ? 'end' : 'middle';
      const batDauChu = neo === 'start' ? xx : neo === 'end' ? xx - doDai : xx - doDai / 2;
      const laCuoi = i === soMoc - 1;

      if (batDauChu < ketThucChu + 8) continue;
      if (!laCuoi && i !== 0 && batDauChu + doDai + 12 > phai - doChu(chuCuoi, coChu)) {
        continue;
      }

      truc.append(svg('text', {
        x: xx,
        y: duoi + coChu + 8,
        'text-anchor': neo,
      }, chu));
      ketThucChu = batDauChu + doDai;

      luoi.append(svg('line', {
        x1: xx,
        x2: xx,
        y1: tren,
        y2: duoi,
        'vector-effect': 'non-scaling-stroke',
      }));
    }

    noiDung.append(luoi, truc);

    if (laCot) {
      const nhomCot = svg('g', { class: 'bd-cot', 'aria-hidden': 'true' });
      const mocKhong = y(gioiHan(0, min, max));
      const rongMacDinh = Math.min(36, rongVe / ds.length * 0.72);

      for (let i = 0; i < ds.length; i++) {
        const d = ds[i];
        const xx = x(d, i);
        const yy = y(d.v);
        const cachTrai = i > 0 ? xx - x(ds[i - 1], i - 1) : Infinity;
        const cachPhai = i + 1 < ds.length ? x(ds[i + 1], i + 1) - xx : Infinity;
        const cach = Math.min(cachTrai, cachPhai);
        const rongCot = Math.max(0.5, Math.min(
          rongMacDinh,
          cach > 0 ? cach * 0.8 : rongMacDinh,
          leCot * 2,
        ));
        nhomCot.append(svg('rect', {
          x: xx - rongCot / 2,
          y: Math.min(yy, mocKhong),
          width: rongCot,
          height: Math.abs(mocKhong - yy),
          rx: Math.min(3, rongCot / 3),
        }));
      }
      noiDung.append(nhomCot);
    } else {
      const duong = ds.map((d, i) => {
        const xx = x(d, i).toFixed(2);
        const yy = y(d.v).toFixed(2);
        return `${i === 0 ? 'M' : 'L'}${xx} ${yy}`;
      }).join(' ');
      noiDung.append(svg('path', {
        class: 'bd-duong',
        d: duong,
        fill: 'none',
        'stroke-width': 2,
        'stroke-linecap': 'round',
        'stroke-linejoin': 'round',
        'vector-effect': 'non-scaling-stroke',
        'aria-hidden': 'true',
      }));
    }

    noiDung.append(vach, cham);
    hinh.replaceChildren(noiDung);
    if (viTri >= 0) hienDau(viTri);
    else anDau();
  }

  function henVe() {
    if (!daHuy && !khungVe) khungVe = requestAnimationFrame(ve);
  }

  function theoConTro(e) {
    if (!toaDo || ds.length < 2) return;
    const khung = hinh.getBoundingClientRect();
    if (khung.width <= 0) return;

    const xx = (e.clientX - khung.left) * rongCu / khung.width;
    const { trai, phai, dauGio, khoangGio, leCot } = toaDo;
    const tyLe = gioiHan(
      (xx - trai - leCot) / Math.max(1, phai - trai - leCot * 2),
      0,
      1,
    );

    const i = khoangGio > 0
      ? timGanNhat(ds, dauGio + khoangGio * tyLe)
      : Math.round(tyLe * (ds.length - 1));
    hienDau(i);
  }

  const huySuKien = new AbortController();
  const signal = huySuKien.signal;

  hinh.addEventListener('pointerdown', (e) => {
    if (e.button !== 0) return;
    theoConTro(e);
  }, { signal });

  hinh.addEventListener('pointermove', (e) => {
    if (e.pointerType === 'touch' && e.buttons === 0) return;
    theoConTro(e);
  }, { signal });

  hinh.addEventListener('pointerleave', (e) => {
    if (e.pointerType === 'mouse' && document.activeElement !== hinh) anDau();
  }, { signal });

  hinh.addEventListener('pointercancel', anDau, { signal });

  hinh.addEventListener('focus', () => {
    if (viTri < 0) hienDau(ds.length - 1);
  }, { signal });

  hinh.addEventListener('blur', anDau, { signal });

  hinh.addEventListener('keydown', (e) => {
    if (ds.length < 2) return;
    if (e.key === 'Escape') {
      anDau();
      return;
    }
    if (!['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(e.key)) return;
    e.preventDefault();

    let i = viTri < 0 ? ds.length - 1 : viTri;
    if (e.key === 'ArrowLeft') i--;
    if (e.key === 'ArrowRight') i++;
    if (e.key === 'Home') i = 0;
    if (e.key === 'End') i = ds.length - 1;
    hienDau(i);
  }, { signal });

  const theoDoi = new ResizeObserver(() => {
    if (daHuy || ds.length < 2) return;
    const rong = Math.floor(vung.getBoundingClientRect().width);
    const chu = parseFloat(getComputedStyle(hinh).fontSize) || 14;
    if (rong !== rongCu || chu !== coChuCu) henVe();
  });
  theoDoi.observe(vung);

  function capNhat(diemMoi) {
    if (daHuy) return;
    const mocCu = viTri >= 0 ? ds[viTri]?.t : null;
    ds = chuanHoa(diemMoi);
    toaDo = null;
    const duDiem = ds.length >= 2;

    thieu.hidden = duDiem;
    chiTiet.hidden = !duDiem;
    hinh.toggleAttribute('hidden', !duDiem);
    huongDan.hidden = !duDiem;
    anDau();

    if (!duDiem) {
      cancelAnimationFrame(khungVe);
      khungVe = 0;
      hinh.replaceChildren();
      hinh.setAttribute('aria-label', nhan);
      tomTat.textContent = ds.length === 1
        ? `Giá trị mới nhất: ${giaTri(ds[0].v)}, lúc ${gioChiTiet(ds[0].t)}.`
        : '';
      return;
    }

    if (mocCu !== null && mocCu !== undefined) {
      viTri = timGanNhat(ds, mocCu);
    }
    const { nho, lon } = mienSo(ds, thap, cao, laCot);
    const tom = `Nhỏ nhất: ${giaTri(nho)}. Lớn nhất: ${giaTri(lon)}. `
      + `Mới nhất: ${giaTri(ds.at(-1).v)}, lúc ${gioChiTiet(ds.at(-1).t)}.`;
    tomTat.textContent = tom;
    hinh.setAttribute('aria-label', `${nhan}. ${tom}`);
    henVe();
  }

  goc.capNhat = capNhat;
  goc.huy = () => {
    if (daHuy) return;
    daHuy = true;
    luotDoi++;
    cancelAnimationFrame(khungVe);
    theoDoi.disconnect();
    huySuKien.abort();
    ds = [];
    toaDo = null;
  };

  capNhat(diem);
  return goc;
}
