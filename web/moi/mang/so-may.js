// Sổ máy: gộp bản ghi sổ theo MAC vào danh sách máy, popup máy lạ và báo máy lạ.
import { h, hangMuc, toast } from '../bo-phan.js';
import { nut, khoaMac, chuTim, ngayGio } from './chung.js';
import { moMay } from './may-popup.js';

const goi = (duong, tuyChon) => window.Khung.goi(duong, tuyChon);

// Nguyên nhân gốc lỗi 3: khoá ghi nằm trong taoSoMay() nên mỗi
// lần mở lại tab lại có khoá mới, trong khi PUT cũ vẫn đang chạy
// và rời tab không huỷ nó. Khoá phải ở phạm vi mô đun, sống qua
// các lần chuyển tab, và chỉ mở khi yêu cầu ghi trước đã kết
// thúc (khoaForm(false) trong finally của chính yêu cầu đó).
// Khoá mở popup cũng vậy, để không đọc cấu hình chen ngang lúc
// một lần mở trước còn đang chờ.
let dangGhiBao = false;
let dangMoBao = false;

function maLoi(e) {
  return e?.ma ?? e?.status ?? e?.statusCode ?? e?.response?.status;
}

export function anSo(e) {
  const ma = Number(maLoi(e));
  return ma === 403 || ma === 501;
}

function lucChu(luc) {
  if (!luc) return '';
  const tuongDoi = window.Khung.tuongDoi;
  if (typeof tuongDoi === 'function') {
    try {
      const chu = tuongDoi(luc);
      if (chu) return String(chu);
    } catch { /* dùng ngày giờ bên dưới */ }
  }
  return ngayGio(luc);
}

function lanDau(so) {
  return so?.lan_dau || so?.lan_dau_thay || so?.thay_lan_dau || '';
}

function lanCuoi(so) {
  return so?.lan_cuoi || so?.lan_cuoi_thay || so?.thay_lan_cuoi || '';
}

function hangMay(so) {
  return so?.hang || so?.nha_san_xuat || so?.hang_san_xuat || so?.vendor || '';
}

function tenGoiY(so) {
  return String(so?.ten || so?.ten_tu_khai || '').trim();
}

export function taoSoMay(v, khiDoi) {
  let dsSo = null;
  let trangThai = null;
  let dangDoc = false;
  let canDocLai = false;
  let luotDoc = 0;
  let voHieu = false;
  const cacHop = new Set();

  const baoNut = nut('Báo máy lạ', () => moBao());
  baoNut.hidden = true;

  const dongTamDung = h('div', { class: 'mg-viec', hidden: true },
    h('span', { class: 'chu-phu' }, 'Quét máy lạ đang tạm dừng.'),
    nut('Quét tiếp', async (n) => {
      n.disabled = true;
      try {
        const { j } = await goi('api/so-thiet-bi/tiep-tuc', { method: 'POST', json: {} });
        if (voHieu || !v.con()) return;
        trangThai = { ...(trangThai || {}), ...(j || {}), tam_dung: j?.tam_dung ?? false };
        voHieuHoaDoc();
        veDau(); khiDoi();
        toast('Đã quét tiếp.');
        await docLai(true);
      } catch (e) {
        if (anSo(e)) anHan();
        else toast(e?.message || 'Chưa quét tiếp được.');
      } finally { n.disabled = false; }
    }));

  const dau = h('div', { class: 'mg-cum' }, dongTamDung,
    h('div', { class: 'mg-viec' }, baoNut));
  dau.hidden = true;

  function moHop(tuyChon) {
    const hop = v.mo(tuyChon);
    if (hop) {
      cacHop.add(hop);
      hop.khiRa?.(() => cacHop.delete(hop));
    }
    return hop;
  }

  function anHan() {
    voHieu = true;
    luotDoc++;
    canDocLai = false;
    dsSo = null;
    trangThai = null;
    dau.hidden = true;
    baoNut.hidden = true;
    dongTamDung.hidden = true;
    for (const hop of [...cacHop].reverse()) hop.dong?.();
    cacHop.clear();
    khiDoi();
  }

  function veDau() {
    const hien = !voHieu && Array.isArray(dsSo);
    dau.hidden = !hien;
    baoNut.hidden = !hien;
    dongTamDung.hidden = !(hien && trangThai?.tam_dung);
  }

  function voHieuHoaDoc() {
    luotDoc++;
    if (dangDoc) canDocLai = true;
  }

  async function docLai(baoLoiDoc = false) {
    if (voHieu || !v.con()) return;
    if (dangDoc) { canDocLai = true; return; }
    dangDoc = true;
    try {
      do {
        canDocLai = false;
        const luot = ++luotDoc;
        try {
          const [so, tt] = await Promise.all([
            goi('api/so-thiet-bi', { method: 'GET' }),
            goi('api/so-thiet-bi/trang-thai', { method: 'GET' }),
          ]);
          if (voHieu || !v.con()) return;
          if (luot !== luotDoc) continue;
          dsSo = Array.isArray(so?.j) ? so.j : (so?.j?.ds || so?.j?.may || []);
          trangThai = tt?.j || {};
          veDau(); khiDoi();
        } catch (e) {
          if (voHieu || !v.con()) return;
          if (luot !== luotDoc) continue;
          if (anSo(e)) { anHan(); return; }
          if (!Array.isArray(dsSo)) dau.hidden = true;
          if (baoLoiDoc) toast('Đã làm xong nhưng chưa đọc lại được dữ liệu mới nhất.');
        }
      } while (canDocLai && !voHieu && v.con());
    } finally { dangDoc = false; }
  }

  function capNhatBanGhi(soMoi, macCu) {
    if (!Array.isArray(dsSo)) return;
    const khoa = khoaMac(soMoi?.mac || macCu);
    if (!khoa) return;
    const i = dsSo.findIndex((x) => khoaMac(x?.mac) === khoa);
    const ban = soMoi && typeof soMoi === 'object' && soMoi.mac
      ? soMoi
      : { ...(i >= 0 ? dsSo[i] : { mac: macCu }), ...(soMoi || {}), mac: soMoi?.mac || macCu };
    if (i >= 0) dsSo[i] = ban; else dsSo.push(ban);
    voHieuHoaDoc();
    veDau(); khiDoi();
  }

  function gop(cacMay) {
    if (voHieu || !Array.isArray(dsSo)) return cacMay;
    const theoMac = new Map();
    for (const so of dsSo) {
      const khoa = khoaMac(so?.mac);
      if (khoa && !theoMac.has(khoa)) theoMac.set(khoa, so);
    }
    const daDung = new Set();
    const ketQua = cacMay.map((m) => {
      const khoa = khoaMac(m.mac);
      const so = khoa ? theoMac.get(khoa) : null;
      if (!so) return m;
      daDung.add(khoa);
      const la = so.trang_thai === 'la';
      const dauLuc = lanDau(so);
      const tenSo = String(so.ten || '').trim();
      return {
        ...m, so, la,
        ten: tenSo || m.ten,
        phu: la && dauLuc
          ? [m.phu, `thấy lần đầu ${lucChu(dauLuc)}`].filter(Boolean).join(' · ')
          : m.phu,
        tim: chuTim([m.tim, tenSo, tenGoiY(so), so.ip, hangMay(so)].filter(Boolean).join(' ')),
      };
    });
    for (const [khoa, so] of theoMac) {
      if (daDung.has(khoa)) continue;
      const la = so.trang_thai === 'la';
      const ten = tenGoiY(so) || so.mac || 'Máy lạ';
      const dauLuc = lanDau(so);
      ketQua.push({
        ma: khoa, mac: so.mac || '', ten,
        router: null, wifi: null, cacRouter: [], cacWifi: [],
        diaChi: so.ip ? [so.ip] : [], nhom: '', quyen: null,
        choDuyet: false, biChan: false, dangNoi: false, vang: false,
        cong: '', bangTan: null, song: null,
        trangThai: la ? 'Máy lạ' : '—', mau: la ? 'cho' : 'tat',
        phu: [so.ip, la && dauLuc ? `thấy lần đầu ${lucChu(dauLuc)}` : '']
          .filter(Boolean).join(' · '),
        nhan: null, gui: null, coNhan: false, coGui: false,
        so, la,
        tim: chuTim([ten, so.mac, khoa, so.ip, hangMay(so)].filter(Boolean).join(' ')),
      });
    }
    return ketQua
      .map((m, i) => [m, i])
      .sort((a, b) => (Number(!!b[0].la) - Number(!!a[0].la)) || (a[1] - b[1]))
      .map(([m]) => m);
  }

  function moMayLa(m) {
    if (voHieu) return;
    const so = m.so || {};
    const thucThe = [...(m.cacRouter || []), ...(m.cacWifi || [])];
    const tenKhai = thucThe.map((tb) => String(tb.thuoc_tinh?.ten_may_tu_khai || '').trim())
      .find(Boolean) || '';
    const goiY = tenGoiY(so) || tenKhai || (m.ten !== m.mac ? m.ten : '');
    const cuoiTuDanhMuc = thucThe.map((tb) => tb.thuoc_tinh?.lan_cuoi_thay)
      .filter(Boolean).sort().at(-1) || '';
    const dong = (ten, gt) => (gt
      ? hangMuc({ ten, phai: h('span', { class: 'mg-gia-tri' }, String(gt)) })
      : null);
    const oTen = h('input', {
      type: 'text', class: 'o-nhap', name: 'ten',
      value: String(so.ten || goiY || ''), maxLength: 60,
      autocomplete: 'off', placeholder: 'Đặt tên cho máy này',
      'aria-label': 'Tên máy',
    });
    let hop;
    const chot = nut('Là máy nhà mình', async (n) => {
      const ten = oTen.value.trim();
      const json = { trang_thai: 'quen' };
      if (ten) json.ten = ten;
      else if (so.ten) json.ten = null;
      n.disabled = true;
      try {
        const { j } = await goi(`api/so-thiet-bi/${encodeURIComponent(so.mac || m.mac)}`,
          { method: 'PATCH', json });
        if (voHieu || !v.con()) return;
        capNhatBanGhi(j?.may || j?.ban_ghi || j || { trang_thai: 'quen', ten: ten || null },
          so.mac || m.mac);
        toast('Đã ghi là máy nhà mình.');
        hop?.dong();
        await docLai(true);
      } catch (e) {
        if (anSo(e)) anHan();
        else toast(e?.message || 'Chưa chốt được máy này.');
      } finally { n.disabled = false; }
    }, 'nut-chinh');
    oTen.addEventListener('keydown', (e) => {
      if (e.key === 'Enter' && !e.isComposing) { e.preventDefault(); chot.click(); }
    });
    const chan = [chot];
    if (m.router || m.wifi || thucThe.length) {
      chan.unshift(nut('Quản lý máy', () => { hop?.dong(); moMay(v, m); }));
    }
    hop = moHop({
      ten: 'Máy lạ',
      than: h('div', { class: 'mg-cum mg-chi-tiet-may' },
        h('div', { class: 'mg-thong-tin-may' },
          dong('Tên gợi ý', goiY),
          dong('Địa chỉ IP', so.ip || m.diaChi?.join(', ')),
          dong('MAC', so.mac || m.mac),
          dong('Hãng', hangMay(so)),
          dong('Thấy lần đầu', lucChu(lanDau(so))),
          dong('Thấy lần cuối', lucChu(lanCuoi(so) || cuoiTuDanhMuc)),
          dong('Trạng thái mạng', m.trangThai && m.trangThai !== '—' ? m.trangThai : '')),
        h('label', { class: 'mg-truong' },
          h('span', { class: 'nhan-o' }, 'Tên máy'), oTen)),
      chan,
    });
  }

  async function moBao() {
    if (voHieu) return;
    if (dangGhiBao || dangMoBao) {
      toast('Đang lưu cấu hình báo máy lạ, hãy chờ một chút.');
      return;
    }
    dangMoBao = true;
    let cauHinh;
    try {
      const { j } = await goi('api/so-thiet-bi/bao', { method: 'GET' });
      cauHinh = j || {};
    } catch (e) {
      dangMoBao = false;
      if (anSo(e)) anHan();
      else toast(e?.message || 'Chưa đọc được cấu hình báo máy lạ.');
      return;
    }
    if (voHieu || !v.con()) { dangMoBao = false; return; }
    const khoa = (d) => `${d.module}/${d.kenh_id}`;
    const chonDuoc = cauHinh.co_the_chon || [];
    const khoaChonDuoc = new Set(chonDuoc.map(khoa));
    const dichCu = cauHinh.dich || [];
    const dangChon = new Set(dichCu.map(khoa));
    const oBat = h('input', { type: 'checkbox' });
    oBat.checked = !!cauHinh.bat;
    const cacKenh = chonDuoc.map((k) => {
      const o = h('input', { type: 'checkbox' });
      o.checked = dangChon.has(khoa(k));
      return { k, o, hopLe: true,
        nhan: h('label', { class: 'mg-viec' }, o,
          h('span', {}, `${k.ten || k.kenh_id} (${k.module})`)) };
    });
    for (const d of dichCu) {
      if (khoaChonDuoc.has(khoa(d))) continue;
      const o = h('input', { type: 'checkbox' });
      o.checked = true;
      cacKenh.push({ k: d, o, hopLe: false,
        nhan: h('label', { class: 'mg-viec' }, o,
          h('span', {}, `${d.ten || d.kenh_id} (${d.module}) — không còn hợp lệ, bỏ tích để xoá khỏi cấu hình`)) });
    }
    const oNgauNhien = h('select', { class: 'o-nhap', 'aria-label': 'Máy tự đổi địa chỉ MAC' },
      ...[['gop', 'Gộp lại một tin'], ['co', 'Báo từng máy'], ['khong', 'Không báo']]
        .map(([gt, chu]) => h('option', { value: gt }, chu)));
    oNgauNhien.value = ['gop', 'co', 'khong'].includes(cauHinh.bao_mac_ngau_nhien)
      ? cauHinh.bao_mac_ngau_nhien : 'gop';
    const dichDaChon = () => cacKenh.filter((x) => x.o.checked);
    const thanGui = () => ({
      bat: oBat.checked,
      bao_mac_ngau_nhien: oNgauNhien.value,
      dich: dichDaChon().map((x) => ({ module: x.k.module, kenh_id: x.k.kenh_id })),
    });
    let hop;
    let hopConMo = true;
    const cacO = [oBat, oNgauNhien, ...cacKenh.map((x) => x.o)];
    let nutLuu; let nutThu;
    function khoaForm(khoaLai) {
      dangGhiBao = khoaLai;
      for (const o of cacO) o.disabled = khoaLai;
      if (nutLuu) nutLuu.disabled = khoaLai;
      if (nutThu) nutThu.disabled = khoaLai;
    }
    function kiemTra() {
      if (dichDaChon().some((x) => !x.hopLe)) {
        toast('Hãy bỏ tích nơi nhận không còn hợp lệ trước khi lưu.');
        return false;
      }
      return true;
    }
    const luu = async () => {
      await goi('api/so-thiet-bi/bao', { method: 'PUT', json: thanGui() });
    };
    nutLuu = nut('Lưu', async () => {
      if (dangGhiBao || !kiemTra()) return;
      khoaForm(true);
      try {
        await luu();
        if (voHieu || !v.con()) return;
        toast('Đã lưu cấu hình báo máy lạ.');
        hop?.dong();
      } catch (e) {
        if (anSo(e)) anHan();
        else toast(e?.message || 'Chưa lưu được cấu hình báo.');
      } finally { khoaForm(false); }
    }, 'nut-chinh');
    nutThu = nut('Gửi thử', async () => {
      if (dangGhiBao || !kiemTra()) return;
      if (!dichDaChon().length) {
        toast('Hãy chọn ít nhất một nơi nhận trước khi gửi thử.');
        return;
      }
      khoaForm(true);
      try {
        const dongY = await v.hoi({
          ten: 'Gửi thử?',
          chu: 'Sẽ lưu cấu hình đang chọn rồi gửi một tin thử tới các nơi nhận đã chọn.',
          nut: 'Gửi thử',
        });
        if (!dongY || voHieu || !v.con() || !hopConMo) return;
        await luu();
        if (voHieu || !v.con() || !hopConMo) return;
        const { j } = await goi('api/so-thiet-bi/bao/thu', { method: 'POST', json: {} });
        if (voHieu || !v.con()) return;
        if (j?.ok) toast(`Đã gửi tin thử tới ${(j.ket_qua || []).length} nơi.`);
        else toast('Có nơi không nhận được tin thử.');
      } catch (e) {
        if (anSo(e)) anHan();
        else toast(e?.message || 'Chưa gửi thử được.');
      } finally { khoaForm(false); }
    });
    hop = moHop({
      ten: 'Báo máy lạ',
      than: h('div', { class: 'mg-cum' },
        h('label', { class: 'mg-viec' }, oBat, h('span', {}, 'Bật báo khi có máy lạ')),
        cacKenh.length
          ? h('div', { class: 'mg-cum' }, ...cacKenh.map((x) => x.nhan))
          : h('p', { class: 'chu-phu' },
            'Chưa có kênh nhắn tin nào. Cài một module nhắn tin ở trang Module trước.'),
        h('label', { class: 'mg-truong' },
          h('span', { class: 'nhan-o' }, 'Máy tự đổi địa chỉ MAC (iPhone, Android)'),
          oNgauNhien)),
      chan: [nutThu, nutLuu],
    });
    dangMoBao = false;
    hop?.khiRa?.(() => { hopConMo = false; });
  }

  void docLai();
  return { dau, gop, moMayLa, docLai };
}
