// Ghép máy cùng MAC từ router và bộ phát WiFi.
import { h, khungHai, hangMuc } from '../bo-phan.js';
import {
  taoTab, duoi, giaTri, hopLe, co, nut, datChu,
  khoaMac, chuTim, laTocDoMay, tocDo, danhSach,
} from './chung.js';
import { moMay } from './may-popup.js';
import { taoSoMay } from './so-may.js';

function tenKhai(tb) {
  return String(tb?.thuoc_tinh?.ten_may_tu_khai || '').trim();
}

function tenHien(tb, mac) {
  const ten = String(tb?.ten || '').trim();
  if (!ten || ten === tb.id || khoaMac(ten) === khoaMac(mac)) return '';
  return ten;
}

function chonRouter(ds) {
  return ds.find((tb) => tb.tinh_nang?.length && hopLe(tb))
    || ds.find((tb) => tb.tinh_nang?.length)
    || ds.find(hopLe) || ds[0] || null;
}

function chonWifi(ds) {
  return ds.find((tb) => giaTri(tb) === 'len')
    || ds.find(hopLe) || ds[0] || null;
}

function mayTuDanhMuc(ds) {
  const cacMay = new Map();
  const cacTocDo = new Map();
  for (const tb of ds) {
    const tt = tb.thuoc_tinh || {};
    if (laTocDoMay(tb)) {
      const ma = duoi(tb);
      const khop = /^kc_(.+)_(nhan_mbit|gui_mbit)$/.exec(ma);
      if (!khop) continue;
      const mac = khoaMac(tt.mac_may || khop[1]);
      if (!mac) continue;
      let theoMac = cacTocDo.get(tb.module);
      if (!theoMac) { theoMac = new Map(); cacTocDo.set(tb.module, theoMac); }
      const toc = theoMac.get(mac) || {};
      if (khop[2] === 'nhan_mbit') toc.nhan = tb; else toc.gui = tb;
      theoMac.set(mac, toc);
      continue;
    }
    if (tb.loai !== 'may_mang') continue;
    const mac = String(tt.mac || '').trim();
    const ma = khoaMac(mac) || `${tb.module}:${tb.id}`;
    let m = cacMay.get(ma);
    if (!m) { m = { ma, mac, router: [], wifi: [] }; cacMay.set(ma, m); }
    if (tt.nguon === 'wifi') m.wifi.push(tb); else m.router.push(tb);
  }
  const ketQua = [];
  for (const m of cacMay.values()) {
    const router = chonRouter(m.router);
    const wifi = chonWifi(m.wifi);
    const a = router?.thuoc_tinh || {};
    const b = wifi?.thuoc_tinh || {};
    const nguon = [...m.router, ...m.wifi];
    const toc = router ? cacTocDo.get(router.module)?.get(m.ma) : null;
    const ten = tenHien(router, m.mac) || tenKhai(router)
      || tenHien(wifi, m.mac) || tenKhai(wifi)
      || m.mac || router?.ten || wifi?.ten || 'Máy chưa có tên';
    const quyen = hopLe(router) ? a.quyen_ra_mang : null;
    const choDuyet = quyen === 'cho_duyet';
    const biChan = quyen === 'chan' || quyen === 'tu_choi_dia_chi';
    const dangNoi = nguon.some((tb) => giaTri(tb) === 'len');
    const vang = !dangNoi && nguon.some((tb) => giaTri(tb) === 'xuong');
    const diaChi = [...new Set(nguon.map((tb) => tb.thuoc_tinh?.ip).filter(Boolean))];
    const nhom = String(a.nhom_may || '').trim();
    const cong = a.cong || '';
    const bangTan = hopLe(wifi) ? b.bang_tan : null;
    const song = hopLe(wifi) && Number.isFinite(b.rssi) ? b.rssi : null;
    let trangThai = ''; let mau = 'tat';
    if (choDuyet) { trangThai = 'Chờ duyệt'; mau = 'cho'; }
    else if (quyen === 'tu_choi_dia_chi') { trangThai = 'Bị từ chối địa chỉ'; mau = 'cho'; }
    else if (biChan) { trangThai = 'Đã chặn'; mau = 'cho'; }
    else if (dangNoi) { trangThai = 'Đang nối'; mau = 'tot'; }
    else if (vang) { trangThai = 'Vắng'; }
    else { trangThai = '—'; }
    const thongTinNoi = [...diaChi, cong,
      bangTan ? `WiFi ${bangTan}` : wifi && hopLe(wifi) ? 'WiFi' : '',
      song !== null ? `${song} dBm` : ''].filter(Boolean);
    const tuTim = [ten, m.mac, m.ma, ...diaChi,
      ...nguon.map(tenKhai), ...nguon.map((tb) => tenHien(tb, m.mac)), nhom].filter(Boolean);
    ketQua.push({
      ma: m.ma, mac: m.mac, ten, router, wifi,
      cacRouter: m.router, cacWifi: m.wifi, diaChi, nhom, quyen,
      choDuyet, biChan, dangNoi, vang, cong, bangTan, song,
      trangThai, mau, phu: thongTinNoi.join(' · '),
      nhan: hopLe(router) ? giaTri(toc?.nhan) : null,
      gui: hopLe(router) ? giaTri(toc?.gui) : null,
      coNhan: !!toc?.nhan, coGui: !!toc?.gui,
      tim: chuTim(tuTim.join(' ')),
    });
  }
  ketQua.sort((a, b) => Number(b.choDuyet) - Number(a.choDuyet));
  return ketQua;
}

function taoNhom(ds) {
  const cacNhom = new Map();
  for (const m of ds) {
    if (!m.nhom) continue;
    cacNhom.set(m.nhom, (cacNhom.get(m.nhom) || 0) + 1);
  }
  const dsNhom = [...cacNhom.entries()]
    .sort(([a], [b]) => a.localeCompare(b, 'vi'))
    .map(([ten, so]) => ({ ma: `nhom:${ten}`, ten, so }));
  const dem = (ham) => ds.filter(ham).length;
  const soLa = dem((m) => m.la);
  // Số đếm nào chỉ tính được khi nguồn của nó còn liên lạc.
  // «Chờ duyệt» và «Đã chặn» lấy quyền ra mạng từ router:
  // router mất liên lạc thì để trống, dù WiFi vẫn báo máy nối.
  // «Đang nối» và «Vắng» tính được từ bất kỳ nguồn nào còn tốt.
  const tuDanhMuc = ds.filter((m) => m.router || m.wifi);
  const routerTot = tuDanhMuc.some((m) => (m.cacRouter || []).some(hopLe));
  const nguonTot = tuDanhMuc.some((m) =>
    [...(m.cacRouter || []), ...(m.cacWifi || [])].some(hopLe));
  const soRouter = (ham) => (routerTot ? dem(ham) : undefined);
  const soNoi = (ham) => (nguonTot ? dem(ham) : undefined);
  return [
    { ma: 'trang-thai', ten: 'Máy trong mạng', muc: [
      { ma: 'tat-ca', ten: 'Tất cả', so: ds.length },
      ...(soLa ? [{ ma: 'may-la', ten: 'Máy lạ', so: soLa }] : []),
      { ma: 'cho', ten: 'Chờ duyệt', so: soRouter((m) => m.choDuyet) },
      { ma: 'noi', ten: 'Đang nối', so: soNoi((m) => m.dangNoi) },
      { ma: 'chan', ten: 'Đã chặn', so: soRouter((m) => m.biChan) },
      { ma: 'vang', ten: 'Vắng', so: soNoi((m) => m.vang) },
    ] },
    { ma: 'nhom-may', ten: 'Nhóm máy', muc: dsNhom },
  ];
}

function thuocNhom(m, ma) {
  switch (ma) {
    case 'may-la': return !!m.la;
    case 'cho': return m.choDuyet;
    case 'noi': return m.dangNoi;
    case 'chan': return m.biChan;
    case 'vang': return m.vang;
    case 'tat-ca': return true;
    default: return ma === `nhom:${m.nhom}`;
  }
}

function timMay(m, q) {
  if (m.tim.includes(q)) return true;
  if (q.includes('.') && !/^[a-f0-9]{4}(?:\.[a-f0-9]{4}){2}$/.test(q)) return false;
  if (!/^[a-f0-9:.\s-]+$/.test(q)) return false;
  const mac = khoaMac(q);
  return !!mac && mac.length <= 12 && /^[a-f0-9]+$/.test(mac)
    && khoaMac(m.mac).includes(mac);
}

function taoDongMay(v, muc, soMay) {
  let m = muc;
  const ten = h('span', { class: 'mg-ten-may' });
  const phu = h('span', { class: 'mg-dia-chi' });
  const nhom = h('span', { class: 'mg-nhom-may' });
  const nhan = h('span', { class: 'mg-toc-nhan' });
  const gui = h('span', { class: 'mg-toc-gui' });
  const toc = h('span', { class: 'mg-toc-may' }, nhan, gui);
  const thai = h('span', { class: 'mg-thai-may' });
  const phai = h('span', { class: 'mg-phai-may' }, nhom, toc, thai);
  const chiTiet = hangMuc({
    ten, phu, phai,
    bam: () => (m.la ? soMay.moMayLa(m) : moMay(v, m)),
  });
  chiTiet.classList.add('mg-mo-may');
  chiTiet.addEventListener('click', (e) => e.stopPropagation());
  const viec = h('div', { class: 'mg-viec mg-duyet-nhanh' });
  const el = h('div', { class: 'mg-dong-may' }, chiTiet, viec);
  let choPhep = null;
  function capNhat(moi) {
    m = moi;
    el.dataset.maMay = String(m.ma);
    chiTiet.dataset.maMay = String(m.ma);
    datChu(ten, m.ten);
    datChu(phu, m.phu);
    datChu(nhom, m.nhom);
    const thaiChu = m.la
      ? ['Máy lạ', !['—', 'Máy lạ'].includes(m.trangThai) ? m.trangThai : ''].filter(Boolean).join(' · ')
      : m.trangThai;
    datChu(thai, thaiChu);
    phu.hidden = !m.phu;
    nhom.hidden = !m.nhom;
    nhan.hidden = !m.coNhan;
    gui.hidden = !m.coGui;
    toc.hidden = !m.coNhan && !m.coGui;
    datChu(nhan, m.coNhan ? `Nhận ${tocDo(m.nhan)}` : '');
    datChu(gui, m.coGui ? `Gửi ${tocDo(m.gui)}` : '');
    thai.className = `mg-thai-may trang-thai-${m.la ? 'cho' : m.mau}`;
    el.classList.toggle('mg-cho-duyet', m.choDuyet || !!m.la);
    el.classList.toggle('mg-may-vang', m.vang && !m.choDuyet && !m.la);
    chiTiet.setAttribute('aria-label',
      [m.ten, m.phu, m.nhom, thaiChu].filter(Boolean).join('. '));
    const duocDuyet = m.choDuyet && co(m.router, 'cho_phep');
    if (duocDuyet && !choPhep) {
      choPhep = nut('Cho phép', async (n) => {
        const hien = m;
        await v.gui(n, hien.router, 'cho_phep', {}, {
          ten: hien.ten, nhan: 'Cho phép',
          chu: 'Máy được ra Internet. Router sẽ gỡ chặn riêng của máy này.',
        });
      }, 'nut-chinh');
      viec.append(choPhep);
    }
    if (!duocDuyet && choPhep) { choPhep.remove(); choPhep = null; }
    if (choPhep) choPhep.setAttribute('aria-label', `Cho phép ${m.ten}`);
    viec.hidden = !duocDuyet;
  }
  capNhat(m);
  return { el, capNhat };
}

export function ve(cho, nguCanh) {
  return taoTab(cho, nguCanh, 'may', (v) => {
    let cacMay = [];
    let thucTheCuoi = null;
    let dangChon = 'tat-ca';
    let dauCauTruc = '';
    const soMay = taoSoMay(v, () => {
      if (thucTheCuoi) veLai(thucTheCuoi);
    });
    const ds = danhSach({
      ten: 'mg-tim-may',
      nhanTim: 'Tìm tên, địa chỉ hoặc MAC',
      luonTim: true,
      tao: (m) => taoDongMay(v, m, soMay),
      tim: timMay,
      loiTrong: 'Nhóm này chưa có máy.',
      lop: 'mg-danh-sach-may',
    });
    const noiDung = h('section', {
      class: 'the mg-the-may', 'aria-label': 'Danh sách máy',
    }, soMay.dau, ds);
    const khung = khungHai({
      nhom: taoNhom([]), chon: dangChon, nhan: 'Lọc máy', than: noiDung,
      doi: (ma) => { dangChon = String(ma); loc(true); },
    });
    v.than.append(khung);
    v.khiDon(() => {
      khung.huy(); ds.huy(); cacMay = []; thucTheCuoi = null;
    });
    function loc(datLai = false) {
      if (!v.con()) return;
      ds.dat(cacMay.filter((m) => thuocNhom(m, dangChon)), datLai);
    }
    // Chỉ số đếm đổi mà danh mục lọc giữ nguyên thì sửa số ngay
    // tại chỗ. Dựng lại khung hai cột sẽ thay cả vùng nội dung,
    // làm mất nút máy đang bấm và mất tiêu điểm.
    function capNhatSo(nhom) {
      const theoMa = new Map();
      for (const g of nhom) for (const x of g.muc) theoMa.set(x.ma, x);
      for (const el of khung.querySelectorAll('.khung-hai-muc')) {
        const muc = theoMa.get(el.dataset.ngan);
        if (!muc) continue;
        const oSo = el.querySelector('.khung-hai-so');
        if (oSo) datChu(oSo, muc.so == null ? '' : String(muc.so));
      }
      const sel = khung.querySelector('select[data-chon-ngan]');
      if (sel) {
        for (const luaChon of sel.options) {
          const muc = theoMa.get(luaChon.value);
          if (!muc) continue;
          const chu = muc.so == null ? muc.ten : `${muc.ten} (${muc.so})`;
          if (luaChon.textContent !== chu
            && (luaChon.textContent === muc.ten
              || luaChon.textContent.startsWith(`${muc.ten} (`))) {
            luaChon.textContent = chu;
          }
        }
      }
    }
    // Nguyên nhân gốc của «mất nút»: khi cấu trúc lọc đổi (ví dụ
    // mục «Máy lạ» xuất hiện sau khi sổ máy đọc xong, đúng lúc
    // người dùng bấm một máy lạ), khung.datNhom() dựng lại cả
    // khung hai cột, thay vùng thân và đặt lại ngăn đang chọn.
    // Nút máy vừa bấm bị gỡ khỏi trang, popup mất nút để trả
    // tiêu điểm. Vì vậy không gọi datNhom nữa sau lần đầu: chỉ
    // thêm, bớt, đổi số của từng mục lọc ngay tại chỗ, giữ
    // nguyên vùng thân, danh sách và mọi nút máy trong đó.
    function dongBoNhom(nhom) {
      const cacMuc = nhom.flatMap((g) => g.muc);
      const theoMa = new Map(cacMuc.map((x) => [x.ma, x]));
      const cacEl = [...khung.querySelectorAll('.khung-hai-muc')];
      if (!cacEl.length) return false;
      // Bớt mục lọc không còn tồn tại.
      for (const el of cacEl) {
        if (!theoMa.has(el.dataset.ngan)) el.remove();
      }
      const conLai = new Map(
        [...khung.querySelectorAll('.khung-hai-muc')]
          .map((el) => [el.dataset.ngan, el]));
      // Thêm mục lọc mới bằng cách chép một mục có sẵn, đặt đúng
      // vị trí theo thứ tự mới, và tự gắn việc bấm cho mục chép
      // (bản chép không mang theo trình nghe của mục gốc).
      let truoc = null;
      for (const muc of cacMuc) {
        let el = conLai.get(muc.ma);
        if (!el) {
          const mau = truoc || khung.querySelector('.khung-hai-muc');
          if (!mau) return false;
          el = mau.cloneNode(true);
          el.dataset.ngan = muc.ma;
          el.classList.remove('chon');
          el.removeAttribute('aria-current');
          const tenEl = el.querySelector('.khung-hai-ten');
          if (tenEl) datChu(tenEl, muc.ten);
          else if (el.firstChild) el.firstChild.textContent = muc.ten;
          el.addEventListener('click', () => {
            if (!v.con()) return;
            dangChon = muc.ma;
            for (const x of khung.querySelectorAll('.khung-hai-muc')) {
              x.classList.toggle('chon', x.dataset.ngan === dangChon);
            }
            const sel = khung.querySelector('select[data-chon-ngan]');
            if (sel && [...sel.options].some((o) => o.value === dangChon)) {
              sel.value = dangChon;
            }
            loc(true);
          });
          if (truoc) truoc.after(el);
          else mau.before(el);
          conLai.set(muc.ma, el);
        } else if (truoc && truoc.nextElementSibling !== el
          && el.parentElement === truoc.parentElement) {
          truoc.after(el);
        }
        truoc = el;
      }
      // Ô xổ trên điện thoại: thêm, bớt lựa chọn tại chỗ, giữ
      // nguyên lựa chọn đang dùng nếu còn tồn tại.
      const sel = khung.querySelector('select[data-chon-ngan]');
      if (sel) {
        for (const luaChon of [...sel.options]) {
          if (!theoMa.has(luaChon.value)) luaChon.remove();
        }
        let truocOpt = null;
        for (const muc of cacMuc) {
          let opt = [...sel.options].find((o) => o.value === muc.ma);
          if (!opt) {
            opt = h('option', { value: muc.ma }, muc.ten);
            if (truocOpt) truocOpt.after(opt);
            else sel.prepend(opt);
          } else if (truocOpt && truocOpt.nextElementSibling !== opt) {
            truocOpt.after(opt);
          }
          truocOpt = opt;
        }
        if (theoMa.has(dangChon)) sel.value = dangChon;
      }
      capNhatSo(nhom);
      return true;
    }
    function veLai(thucThe) {
      // Nhớ nút máy đang có tiêu điểm để trả lại đúng nút đó
      // nếu một lượt vẽ lại làm nó rời khỏi trang.
      const dangBam = document.activeElement;
      const maDangBam = dangBam?.dataset?.maMay
        || dangBam?.closest?.('[data-ma-may]')?.dataset?.maMay
        || '';
      cacMay = soMay.gop(mayTuDanhMuc(thucThe));
      const nhom = taoNhom(cacMay);
      const cauTruc = JSON.stringify(
        nhom.map((g) => [g.ma, g.muc.map((x) => x.ma)]));
      if (cauTruc !== dauCauTruc) {
        const lanDau = !dauCauTruc;
        dauCauTruc = cauTruc;
        if (lanDau || !dongBoNhom(nhom)) {
          // Chỉ lần đầu mới dựng khung. Giữ nguyên lọc đang chọn
          // nếu còn tồn tại và gắn lại vùng thân nếu khung đã
          // thay nó, để danh sách không biến mất khỏi trang.
          const truoc = dangChon;
          khung.datNhom(nhom);
          const conTonTai = nhom.some((g) => g.muc.some((x) => x.ma === truoc));
          dangChon = conTonTai ? truoc : (khung.dataset.nganHienTai || 'tat-ca');
          if (!noiDung.isConnected) khung.datThan(noiDung);
          const sel = khung.querySelector('select[data-chon-ngan]');
          if (sel && [...sel.options].some((o) => o.value === dangChon)) {
            sel.value = dangChon;
          }
        }
      } else {
        capNhatSo(nhom);
      }
      if (dangChon === 'may-la' && !cacMay.some((m) => m.la)) dangChon = 'tat-ca';
      if (!noiDung.isConnected) khung.datThan(noiDung);
      loc();
      if (maDangBam && dangBam && !dangBam.isConnected
        && !document.querySelector('dialog[open]')) {
        const nutMoi = [...ds.querySelectorAll('[data-ma-may]')]
          .find((el) => el.dataset.maMay === maDangBam
            && el.classList.contains('mg-mo-may'));
        nutMoi?.focus({ preventScroll: true });
      }
    }
    return (thucThe) => { thucTheCuoi = thucThe; veLai(thucThe); };
  });
}
