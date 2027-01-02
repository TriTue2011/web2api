// Tab Nhật ký: lọc theo mức, kênh, chữ; xem chi tiết; tự cập nhật; xoá bản cũ.
import { h, popup, hoi, toast, baoLoi, trong, mo404, goi, theoDoi, hienLoi, chu, gio, nutPhu } from './chung3.js';

const MUC = [
  ['', 'Mọi mức'], ['thong_tin', 'Thông tin'], ['canh_bao', 'Cảnh báo'],
  ['loi', 'Lỗi'], ['go_loi', 'Gỡ lỗi']
];
const TEN_MUC = {};
for (const [ma, ten] of MUC) TEN_MUC[ma] = ten;
const SO_MOI_TRANG = 60;

function mocHopLe(v) {
  if (typeof v !== 'string' || !v) return null;
  const m = /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2})(?::(\d{2})(\.\d+)?)?(Z|[+-]\d{2}:?\d{2})?$/.exec(v);
  if (!m) return null;
  const nam = +m[1], thang = +m[2], ngay = +m[3], gioPhut = +m[4], phut = +m[5];
  const giay = m[6] === undefined ? 0 : +m[6];
  if (thang < 1 || thang > 12 || gioPhut > 23 || phut > 59 || giay > 59) return null;
  const d = new Date(Date.UTC(nam, thang - 1, ngay));
  if (d.getUTCFullYear() !== nam || d.getUTCMonth() !== thang - 1 || d.getUTCDate() !== ngay) return null;
  if (m[8] && m[8] !== 'Z') {
    const so = m[8].replace(':', '');
    if (+so.slice(1, 3) > 23 || +so.slice(3, 5) > 59) return null;
  }
  return Number.isNaN(new Date(v).getTime()) ? null : v;
}

function chuChiTiet(b) {
  const dong = [];
  const di = (v, tienTo) => {
    if (v === null || v === undefined || v === '') return;
    if (Array.isArray(v)) v.forEach((m, i) => di(m, tienTo + '[' + i + ']'));
    else if (typeof v === 'object') {
      for (const [k, m] of Object.entries(v)) di(m, tienTo ? tienTo + '.' + k : k);
    } else dong.push(tienTo + ': ' + String(v));
  };
  di(b, '');
  return dong.length ? dong.join('\n') : 'Không có thêm chi tiết.';
}

function khoaBanGhi(b) {
  const chuan = (v) => {
    if (Array.isArray(v)) return v.map(chuan);
    if (v && typeof v === 'object') {
      const ra = {};
      for (const k of Object.keys(v).sort()) ra[k] = chuan(v[k]);
      return ra;
    }
    return v === undefined ? null : v;
  };
  try { return JSON.stringify(chuan(b)); } catch { return chu(b && b.bam) + '|' + chu(b && b.luc) + '|' + chu(b && b.kenh) + '|' + chu(b && b.tom_tat); }
}

function oNhap(kieu, lop, nhan) {
  const o = document.createElement('input');
  o.type = kieu;
  o.className = lop;
  o.setAttribute('aria-label', nhan);
  return o;
}
function oXoDon(lop, nhan, cacMuc) {
  const o = document.createElement('select');
  o.className = lop;
  o.setAttribute('aria-label', nhan);
  for (const [gt, ten] of cacMuc) {
    const muc = document.createElement('option');
    muc.value = gt;
    muc.textContent = ten;
    o.append(muc);
  }
  return o;
}

export function ve(cho, nguCanh) {
  const td = theoDoi(nguCanh);
  let mocCuoi = null;
  let het = true;
  let dangTaiThem = false;
  let dangTaiDau = false;
  let dangXoa = false;
  let hen = null;
  let henTim = null;
  let phienBan = 0;
  // Phiên riêng của tự cập nhật: «Xem thêm» thành công cũng tăng nó,
  // để phản hồi tự cập nhật bắt đầu trước đó không đè danh sách mới.
  let phienTuCapNhat = 0;
  let dangTuCapNhat = false;
  let dangHien = [];
  let khongHoTro = false;

  const goc = h('div', { class: 'ht-nhat-ky ht-the' });
  cho.append(goc);

  const oTim = oNhap('search', 'ht-o', 'Tìm trong nhật ký');
  oTim.placeholder = 'Tìm trong tóm tắt';
  const oMuc = oXoDon('ht-o', 'Lọc theo mức', MUC);
  const oKenh = oXoDon('ht-o', 'Lọc theo kênh', [['', 'Mọi kênh']]);
  const oNgay = oNhap('number', 'ht-o ht-o-ngay', 'Xoá bản ghi cũ hơn số ngày');
  oNgay.min = '1';
  oNgay.max = '36500';
  oNgay.value = '30';

  const vungLoi = h('div', {});
  const vungLoiKenh = h('div', {});
  const vungChuoi = h('div', {});
  const danhSach = h('div', { class: 'ht-danh-sach' });
  const nutThem = nutPhu('Xem thêm', (b) => { taiThem(b); });
  nutThem.hidden = true;
  const nutMoi = nutPhu('Làm mới', (b) => { taiDau(b); });
  const nutXoa = nutPhu('Xoá bản cũ', (b) => { xoa(b); });
  const nutDongMoi = nutPhu('Có dòng mới, bấm để xem', async (b) => {
    b.hidden = true;
    await taiDau(null);
    if (td.conSong()) danhSach.scrollIntoView({ block: 'start' });
  });
  nutDongMoi.classList.add('ht-nut-dong-moi');
  nutDongMoi.hidden = true;
  // Vùng bọc cao 0, dính ở đầu: nút hiện hay ẩn đều không đổi chiều
  // cao bố cục, nên dòng đang đọc không bị đẩy xuống.
  const vungNutDongMoi = h('div', { class: 'ht-vung-nut-moi' }, nutDongMoi);

  const thanhLoc = h('div', { class: 'ht-thanh' }, oTim, oMuc, oKenh, nutMoi);
  const thanhXoa = h('div', { class: 'ht-thanh' },
    h('span', { class: 'ht-nhan' }, 'Xoá bản ghi cũ hơn'),
    oNgay, h('span', { class: 'ht-nhan' }, 'ngày'), nutXoa);
  goc.append(
    h('h3', {}, 'Nhật ký'), thanhLoc, vungLoiKenh, thanhXoa,
    vungChuoi, vungLoi, vungNutDongMoi, danhSach, nutThem);
  danhSach.append(trong('Đang tải nhật ký…'));

  function xetTrong404() {
    if (!khongHoTro) return;
    const conDung =
      (!vungChuoi.hidden && vungChuoi.children.length > 0) ||
      (!vungLoiKenh.hidden && vungLoiKenh.children.length > 0);
    danhSach.replaceChildren(...(conDung ? [] : [trong('Chưa có gì ở đây.')]));
  }
  function chuaCo() {
    khongHoTro = true;
    dangHien = [];
    mocCuoi = null;
    het = true;
    clearInterval(hen);
    hen = null;
    clearTimeout(henTim);
    henTim = null;
    thanhLoc.hidden = true;
    thanhXoa.hidden = true;
    nutThem.hidden = true;
    nutDongMoi.hidden = true;
    vungLoi.replaceChildren();
    xetTrong404();
  }

  function duong(truoc, gioiHan) {
    const q = new URLSearchParams();
    if (oMuc.value) q.set('muc', oMuc.value);
    if (oKenh.value) q.set('kenh', oKenh.value);
    if (oTim.value.trim()) q.set('q', oTim.value.trim());
    if (truoc) q.set('truoc', truoc);
    q.set('gioi_han', String(gioiHan || SO_MOI_TRANG));
    return 'api/nhat-ky?' + q.toString();
  }

  function dongBanGhi(b) {
    const nut = h('button', { type: 'button', class: 'ht-muc-dong' },
      h('span', { class: 'ht-gio' }, gio(b && b.luc)),
      h('span', { class: 'ht-the-muc' }, TEN_MUC[b && b.muc] || chu(b && b.muc)),
      h('span', { class: 'ht-kenh' }, chu(b && b.kenh)),
      h('span', { class: 'ht-tom-tat' }, chu(b && b.tom_tat)));
    nut.addEventListener('click', () => {
      popup({ ten: 'Chi tiết nhật ký', than: h('pre', { class: 'ht-chi-tiet' }, chuChiTiet(b)) });
    });
    return nut;
  }

  function capNhatNutThem() {
    nutThem.hidden = khongHoTro || het || dangTaiDau;
    nutThem.disabled = dangTaiThem;
  }

  function mocTuTrang(mang, mocDung) {
    const cuoi = mang[mang.length - 1];
    const mocMoi = cuoi ? mocHopLe(cuoi.luc) : null;
    return mocMoi && mocMoi !== mocDung ? mocMoi : null;
  }

  async function taiDau(nut) {
    if (!td.conSong() || khongHoTro) return;
    const phien = ++phienBan;
    phienTuCapNhat++;
    dangTaiDau = true;
    dangTaiThem = false;
    mocCuoi = null;
    het = true;
    capNhatNutThem();
    if (nut) nut.disabled = true;
    try {
      const ds = await goi(duong(null));
      if (!td.conSong() || phien !== phienBan) return;
      nutDongMoi.hidden = true;
      vungLoi.replaceChildren(); vungLoi.hidden = false;
      const mang = Array.isArray(ds) ? ds : [];
      dangHien = mang.slice();
      danhSach.replaceChildren(...mang.map(dongBanGhi));
      if (!mang.length) danhSach.append(trong('Chưa có dòng nhật ký nào khớp.'));
      mocCuoi = mocTuTrang(mang, null);
      het = mang.length === 0 || !mocCuoi;
      if (!hen && !khongHoTro && td.conSong()) hen = setInterval(tuCapNhat, 15000);
    } catch (e) {
      if (!td.conSong() || phien !== phienBan) return;
      if (typeof mo404 === 'function' && mo404(e)) { chuaCo(); return; }
      dangHien = [];
      danhSach.replaceChildren();
      hienLoi(vungLoi, e, () => { taiDau(null); });
    } finally {
      if (phien === phienBan) {
        dangTaiDau = false;
        capNhatNutThem();
        if (nut && td.conSong()) nut.disabled = false;
      }
    }
  }

  async function taiThem(nut) {
    if (!td.conSong() || khongHoTro || dangTaiDau || dangTaiThem || het || !mocCuoi) return;
    const phien = phienBan;
    const mocDung = mocCuoi;
    dangTaiThem = true;
    capNhatNutThem();
    try {
      const ds = await goi(duong(mocDung));
      if (!td.conSong() || phien !== phienBan) return;
      // Danh sách sắp đổi: mọi lượt tự cập nhật đã bắt đầu trước đây
      // đều dựa trên danh sách cũ, phải bỏ kết quả của chúng.
      phienTuCapNhat++;
      vungLoi.replaceChildren(); vungLoi.hidden = false;
      const mang = Array.isArray(ds) ? ds : [];
      for (const b of mang) {
        dangHien.push(b);
        danhSach.append(dongBanGhi(b));
      }
      mocCuoi = mocTuTrang(mang, mocDung);
      het = mang.length === 0 || !mocCuoi;
    } catch (e) {
      if (!td.conSong() || phien !== phienBan) return;
      if (typeof mo404 === 'function' && mo404(e)) { chuaCo(); return; }
      hienLoi(vungLoi, e, () => { taiThem(null); });
    } finally {
      if (phien === phienBan) {
        dangTaiThem = false;
        capNhatNutThem();
      }
    }
  }

  // Đoạn khớp có định danh đáng tin khi mọi bản ghi trong đoạn đều có
  // băm không rỗng: khi đó đoạn ở giữa cửa sổ không thể là các bản
  // trùng tình cờ, và số dòng đứng trước nó đếm được chính xác.
  function doanCoBam(dsMoi, tu, soLuong) {
    if (soLuong <= 0) return false;
    for (let j = tu; j < tu + soLuong; j++) {
      const b = dsMoi[j];
      if (!b || typeof b.bam !== 'string' || !b.bam) return false;
    }
    return true;
  }

  // Điểm nối: số bản ghi mới đứng trước danh sách cũ.
  // docHetCaHai chỉ đúng khi danh sách cũ đã đọc hết (het) và phản hồi
  // mới cũng ngắn hơn trần 500: khi đó hai danh sách cùng là toàn bộ
  // nhật ký khớp lọc, đối chiếu từ cuối mới cho độ lệch đúng. Danh
  // sách cũ còn trang chưa xem thì phải tìm đoạn khớp, không suy từ
  // hiệu độ dài.
  function viTriNoi(dsMoi, docHetCaHai) {
    if (!dangHien.length) return -1;
    const khoaCu = dangHien.map(khoaBanGhi);
    const khoaMoi = dsMoi.map(khoaBanGhi);
    if (docHetCaHai) {
      if (khoaMoi.length < khoaCu.length) return -1;
      const lech = khoaMoi.length - khoaCu.length;
      for (let j = 0; j < khoaCu.length; j++) {
        if (khoaMoi[lech + j] !== khoaCu[j]) return -1;
      }
      return lech;
    }
    // Toàn bộ danh sách đang hiện khớp chính xác phần đầu phản hồi:
    // không có dòng mới nào đứng trước, giữ nguyên kể cả khi thiếu băm.
    // Đây là trường hợp thường gặp nhất khi nhật ký không đổi mà người
    // dùng đã «Xem thêm» nhiều trang; đòi băm ở đây khiến mỗi lượt tự
    // cập nhật đọc tới trần rồi cắt danh sách về trang đầu.
    if (khoaMoi.length >= khoaCu.length) {
      let khopDau = 0;
      while (khopDau < khoaCu.length && khoaMoi[khopDau] === khoaCu[khopDau]) khopDau++;
      if (khopDau === khoaCu.length) return 0;
    }
    // Toàn bộ danh sách đang hiện khớp một đoạn ở giữa cửa sổ và đoạn
    // đó có băm đầy đủ: nhận, chỉ thêm các dòng đứng trước đoạn.
    // Khớp nhiều chỗ thì mơ hồ (bản ghi trùng), không nhận.
    let noiGiua = -1;
    let soChoKhop = 0;
    for (let i = 0; i + khoaCu.length <= khoaMoi.length; i++) {
      if (khoaMoi[i] !== khoaCu[0]) continue;
      let khop = 0;
      while (khop < khoaCu.length && khoaMoi[i + khop] === khoaCu[khop]) khop++;
      if (khop === khoaCu.length) { soChoKhop++; noiGiua = i; }
    }
    if (soChoKhop === 1 && doanCoBam(dsMoi, noiGiua, khoaCu.length)) return noiGiua;
    if (soChoKhop > 1) return -2;
    // Phần đầu danh sách cũ khớp tới cuối cửa sổ đầy.
    for (let i = 0; i < khoaMoi.length; i++) {
      if (khoaMoi[i] !== khoaCu[0]) continue;
      let khop = 0;
      while (i + khop < khoaMoi.length && khop < khoaCu.length &&
             khoaMoi[i + khop] === khoaCu[khop]) khop++;
      if (khop > 0 && i + khop === khoaMoi.length) return i;
    }
    return -1;
  }

  function noiDangTin(dsMoi, noi, docHetCaHai) {
    if (noi < 0) return false;
    if (docHetCaHai) return true;
    // Khớp trọn ở đầu: không thêm gì, không cần băm để tin.
    if (noi === 0) return true;
    // Đã thấy cả phần sau danh sách cũ (khớp trọn ở giữa cửa sổ).
    if (noi + dangHien.length < dsMoi.length) return doanCoBam(dsMoi, noi, dangHien.length);
    if (noi + dangHien.length === dsMoi.length && doanCoBam(dsMoi, noi, dangHien.length)) return true;
    const khop = dsMoi.length - noi;
    if (khop < Math.min(10, dangHien.length)) return false;
    return dsMoi.slice(noi).some((b) => b && typeof b.bam === 'string' && b.bam);
  }

  // Phản hồi giống hệt phần đầu đang hiện: không có gì mới để báo.
  function giongDau(dsMoi) {
    if (dsMoi.length < Math.min(dangHien.length, 500)) return false;
    const n = Math.min(dangHien.length, dsMoi.length);
    for (let i = 0; i < n; i++) {
      if (khoaBanGhi(dsMoi[i]) !== khoaBanGhi(dangHien[i])) return false;
    }
    return true;
  }

  // Tự cập nhật chỉ đọc một lần trang đầu, tối đa 500 dòng. Nối chắc
  // chắn được thì thêm dòng mới lên đầu và giữ chỗ cuộn; không chắc
  // thì để yên danh sách, mốc trang và lượt «Xem thêm», chỉ hiện nút.
  // Đọc hỏng thì bỏ qua lượt này, kể cả khi danh sách đang rỗng:
  // không thay khối trống bằng lỗi.
  async function tuCapNhat() {
    if (!td.conSong() || khongHoTro || dangTuCapNhat || dangTaiDau || document.hidden) return;
    dangTuCapNhat = true;
    const phien = phienBan;
    const phienTu = phienTuCapNhat;
    const conDung = () => td.conSong() && !khongHoTro && phien === phienBan &&
      phienTu === phienTuCapNhat && !dangTaiDau;
    try {
      const dsMoi = await goi(duong(null, 500));
      if (!conDung() || !Array.isArray(dsMoi)) return;
      if (!dangHien.length) {
        // Chưa có dòng nào đang hiện: chỉ thay khối trống sau khi đọc
        // thành công và thật sự có dòng khớp lọc.
        if (!dsMoi.length) return;
        nutDongMoi.hidden = true;
        vungLoi.replaceChildren(); vungLoi.hidden = false;
        dangHien = dsMoi.slice();
        danhSach.replaceChildren(...dsMoi.map(dongBanGhi));
        mocCuoi = mocTuTrang(dsMoi, null);
        het = dsMoi.length < 500 || !mocCuoi;
        capNhatNutThem();
        return;
      }
      const docHetCaHai = het && dsMoi.length < 500;
      const noi = viTriNoi(dsMoi, docHetCaHai);
      if (noiDangTin(dsMoi, noi, docHetCaHai)) {
        const moi = dsMoi.slice(0, noi);
        if (!moi.length) { nutDongMoi.hidden = true; return; }
        nutDongMoi.hidden = true;
        const cuon = cho.scrollTop;
        const caoCu = danhSach.scrollHeight;
        if (!danhSach.querySelector('.ht-muc-dong')) danhSach.replaceChildren();
        dangHien = moi.concat(dangHien);
        for (const b of [...moi].reverse()) danhSach.prepend(dongBanGhi(b));
        if (cuon > 0) cho.scrollTop = cuon + (danhSach.scrollHeight - caoCu);
        capNhatNutThem();
        return;
      }
      if (!giongDau(dsMoi)) nutDongMoi.hidden = false;
    } catch { /* đọc hỏng thì bỏ qua, lượt sau thử lại */ }
    finally { dangTuCapNhat = false; }
  }

  async function napKenh() {
    try {
      const ds = await goi('api/nhat-ky/kenh');
      if (!td.conSong() || !Array.isArray(ds)) return;
      vungLoiKenh.replaceChildren(); vungLoiKenh.hidden = false;
      oKenh.hidden = false;
      const dangChon = oKenh.value;
      oKenh.replaceChildren();
      const mucDau = document.createElement('option');
      mucDau.value = '';
      mucDau.textContent = 'Mọi kênh';
      oKenh.append(mucDau);
      for (const k of ds) {
        if (k && typeof k.kenh === 'string' && k.kenh) {
          const muc = document.createElement('option');
          muc.value = k.kenh;
          muc.textContent = k.kenh + (typeof k.so_dong === 'number' ? ' (' + k.so_dong + ')' : '');
          oKenh.append(muc);
        }
      }
      oKenh.value = dangChon;
    } catch (e) {
      if (!td.conSong()) return;
      if (typeof mo404 === 'function' && mo404(e)) { oKenh.hidden = true; vungLoiKenh.replaceChildren(); return; }
      vungLoiKenh.hidden = false;
      vungLoiKenh.replaceChildren(baoLoi(e, napKenh));
    } finally { xetTrong404(); }
  }

  async function napChuoi() {
    try {
      const d = await goi('api/nhat-ky/chuoi');
      if (!td.conSong() || !d || typeof d !== 'object') return;
      vungChuoi.hidden = false;
      const chuDong = d.ok
        ? 'Chuỗi băm nguyên vẹn' + (typeof d.so_ban_ghi === 'number' ? ' · ' + d.so_ban_ghi + ' bản ghi' : '')
        : 'Chuỗi băm có lỗi' + (typeof d.so_loi === 'number' ? ' · ' + d.so_loi + ' lỗi' : '');
      vungChuoi.replaceChildren(h('p', { class: d.ok ? 'ht-phu' : 'ht-canh-bao' }, chuDong));
    } catch (e) {
      if (!td.conSong()) return;
      if (typeof mo404 === 'function' && mo404(e)) { vungChuoi.hidden = true; vungChuoi.replaceChildren(); return; }
      hienLoi(vungChuoi, e, napChuoi);
    } finally { xetTrong404(); }
  }

  async function xoa(nut) {
    if (dangXoa || khongHoTro) return;
    const ngay = Number(oNgay.value);
    if (!Number.isFinite(ngay) || ngay < 1 || ngay > 36500) {
      toast('Số ngày phải từ 1 đến 36500');
      oNgay.focus();
      return;
    }
    dangXoa = true;
    nut.disabled = true;
    try {
      const ok = await hoi({
        ten: 'Xoá nhật ký cũ',
        chu: 'Xoá mọi bản ghi cũ hơn ' + ngay + ' ngày? Việc này không hoàn tác được.',
        nut: 'Xoá', nguyHiem: true
      });
      if (!ok || !td.conSong()) return;
      const r = await goi('api/nhat-ky?truoc_ngay=' + encodeURIComponent(ngay), 'DELETE');
      if (!td.conSong()) return;
      toast('Đã xoá ' + chu(r && typeof r.da_xoa === 'number' ? r.da_xoa : 0) + ' bản ghi');
      await taiDau(null);
      napChuoi();
    } catch (e) {
      if (td.conSong()) hienLoi(vungLoi, e, () => { xoa(nut); });
    } finally {
      dangXoa = false;
      if (td.conSong()) nut.disabled = false;
    }
  }

  oTim.addEventListener('input', () => {
    if (khongHoTro) return;
    nutDongMoi.hidden = true;
    phienBan++;
    phienTuCapNhat++;
    dangTaiThem = false;
    dangTaiDau = true;
    mocCuoi = null;
    het = true;
    capNhatNutThem();
    clearTimeout(henTim);
    henTim = setTimeout(() => { if (td.conSong()) taiDau(null); }, 350);
  });
  oMuc.addEventListener('change', () => { nutDongMoi.hidden = true; taiDau(null); });
  oKenh.addEventListener('change', () => { nutDongMoi.hidden = true; taiDau(null); });

  napKenh();
  napChuoi();
  taiDau(null);
  hen = setInterval(tuCapNhat, 15000);

  return () => { phienBan++; phienTuCapNhat++; td.dung(); clearInterval(hen); clearTimeout(henTim); goc.remove(); };
}

export default { ve };
