// Tab Kết nối: địa chỉ gọi vào, hướng dẫn nối, công cụ, nguồn tìm kiếm.
import { h, hoi, toast, trong, goi, theoDoi, hienLoi, neuTrongHet, chu, dong, khoiMa, nutChinh, nutPhu } from './chung3.js';

const TEN_NGUON = {
  da_dat: 'Đã đặt tay', bien_moi_truong: 'Từ biến môi trường', suy_ra: 'Máy tự suy ra'
};

function chuChiTiet(v, tienTo, dongRa) {
  if (v === null || v === undefined || v === '') return;
  if (Array.isArray(v)) {
    if (!v.length) { if (tienTo) dongRa.push(tienTo + ': (trống)'); return; }
    v.forEach((m, i) => chuChiTiet(m, tienTo + '[' + i + ']', dongRa));
  } else if (typeof v === 'object') {
    const muc = Object.entries(v);
    if (!muc.length) { if (tienTo) dongRa.push(tienTo + ': (trống)'); return; }
    for (const [k, m] of muc) chuChiTiet(m, tienTo ? tienTo + '.' + k : k, dongRa);
  } else {
    dongRa.push(tienTo + ': ' + String(v));
  }
}

export function ve(cho, nguCanh) {
  const td = theoDoi(nguCanh);
  const vungDiaChi = h('section', { class: 'ht-the' });
  const vungKetNoi = h('section', { class: 'ht-the' });
  const vungCongCu = h('section', { class: 'ht-the' });
  const vungTimKiem = h('section', { class: 'ht-the' });
  const choTrong = h('div', {});
  choTrong.hidden = true;
  const cacVung = [vungDiaChi, vungKetNoi, vungCongCu, vungTimKiem];
  cho.append(h('div', { class: 'ht-ket-noi' }, ...cacVung, choTrong));
  const xong = () => { if (td.conSong()) neuTrongHet(cacVung, choTrong); };
  let luotDiaChi = 0, luotKetNoi = 0;
  let dangGhiDiaChi = false;

  async function ghiDiaChi(url, nutLuu, nutXoa, o, daLuu) {
    if (dangGhiDiaChi) return;
    if (url === null) {
      const ok = await hoi({
        ten: 'Bỏ địa chỉ đã đặt',
        chu: 'Bỏ địa chỉ đã đặt' + (daLuu ? ' «' + daLuu + '»' : '') + '? Máy sẽ dùng lại địa chỉ từ biến môi trường hoặc tự suy ra.',
        nut: 'Bỏ địa chỉ', nguyHiem: true
      });
      if (!ok || !td.conSong() || dangGhiDiaChi) return;
    }
    dangGhiDiaChi = true;
    nutLuu.disabled = true; nutXoa.disabled = true; o.disabled = true;
    // Chỉ bỏ lượt đọc địa chỉ cũ. Lượt đọc hướng dẫn đang bay vẫn đúng
    // với địa chỉ đang có hiệu lực cho tới khi ghi thành công.
    luotDiaChi++;
    let thanhCong = false;
    try {
      await goi('api/dia-chi', 'PUT', { url });
      thanhCong = true;
      if (!td.conSong()) return;
      toast(url === null ? 'Đã bỏ địa chỉ đã đặt' : 'Đã lưu địa chỉ');
      // Giữ khoá nút cũ (vẫn nhớ địa chỉ cũ) cho tới khi napDiaChi dựng
      // xong phần mới hoặc hiện lỗi thay thế; không mở khoá ở finally.
      napDiaChi(); napKetNoi();
    } catch (e) {
      if (td.conSong()) {
        hienLoi(vungDiaChi, e, napDiaChi);
        // Ghi hỏng: địa chỉ cũ vẫn có hiệu lực, đọc lại hướng dẫn theo nó.
        napKetNoi();
        xong();
      }
    } finally {
      dangGhiDiaChi = false;
      if (!thanhCong && td.conSong()) { nutLuu.disabled = false; nutXoa.disabled = false; o.disabled = false; }
    }
  }

  async function napDiaChi() {
    const luot = ++luotDiaChi;
    try {
      const d = await goi('api/dia-chi');
      if (!td.conSong() || luot !== luotDiaChi) return;
      const daLuu = chu(d && d.url);
      const o = h('input', { type: 'url', class: 'ht-o ht-o-rong', value: daLuu, 'aria-label': 'Địa chỉ gọi vào' });
      const nutLuu = nutChinh('Lưu địa chỉ', () => ghiDiaChi(o.value.trim(), nutLuu, nutXoa, o, daLuu));
      const nutXoa = nutPhu('Bỏ địa chỉ đã đặt', () => ghiDiaChi(null, nutLuu, nutXoa, o, daLuu));
      if (dangGhiDiaChi) { nutLuu.disabled = true; nutXoa.disabled = true; o.disabled = true; }
      vungDiaChi.hidden = false;
      vungDiaChi.replaceChildren(...[
        h('h3', {}, 'Địa chỉ để máy khác gọi vào'),
        dong('Đang dùng', d && d.url),
        dong('Nguồn', TEN_NGUON[d && d.nguon] || chu(d && d.nguon)),
        ...(Array.isArray(d && d.canh_bao) ? d.canh_bao.filter((c) => chu(c)).map((c) => h('p', { class: 'ht-canh-bao' }, chu(c))) : []),
        o,
        h('div', { class: 'ht-hang-nut' }, nutLuu, nutXoa)
      ].filter(Boolean));
    } catch (e) {
      if (td.conSong() && luot === luotDiaChi) hienLoi(vungDiaChi, e, napDiaChi);
    } finally { if (luot === luotDiaChi) xong(); }
  }

  function khoiHuongDan(ten, muc) {
    if (!muc || typeof muc !== 'object') return null;
    const con = [
      h('h4', {}, ten),
      muc.mo_ta ? h('p', { class: 'ht-phu' }, chu(muc.mo_ta)) : null,
      dong('Địa chỉ gốc', muc.base_url),
      khoiMa(muc.curl), khoiMa(muc.python)
    ].filter(Boolean);
    return con.length > 1 ? h('div', { class: 'ht-muc' }, ...con) : null;
  }

  async function napKetNoi() {
    const luot = ++luotKetNoi;
    try {
      const d = await goi('api/ket-noi');
      if (!td.conSong() || luot !== luotKetNoi) return;
      vungKetNoi.hidden = false;
      vungKetNoi.replaceChildren(...[
        h('h3', {}, 'Cách nối ứng dụng khác'),
        dong('Địa chỉ gốc', d && d.base_url),
        ...(Array.isArray(d && d.canh_bao) ? d.canh_bao.filter((c) => chu(c)).map((c) => h('p', { class: 'ht-canh-bao' }, chu(c))) : []),
        khoiMa(d && d.curl), khoiMa(d && d.python),
        khoiHuongDan('Trong nhà', d && d.trong_nha),
        khoiHuongDan('Qua tên miền', d && d.qua_domain)
      ].filter(Boolean));
    } catch (e) {
      if (td.conSong() && luot === luotKetNoi) hienLoi(vungKetNoi, e, napKetNoi);
    } finally { if (luot === luotKetNoi) xong(); }
  }

  async function napCongCu() {
    try {
      const d = await goi('api/cong-cu');
      if (!td.conSong()) return;
      const ds = d && Array.isArray(d.data) ? d.data : [];
      vungCongCu.hidden = false;
      let hien = 60;
      let loc = '';
      const danhSach = h('div', { class: 'ht-danh-sach' });
      const nutThem = nutPhu('Xem thêm', () => { hien += 60; veDanhSach(); });
      const boDau = (s) => (window.Khung && window.Khung.boDau ? window.Khung.boDau(s) : s).toLowerCase();
      function mucCongCu(t) {
        const f = (t && t.function) || {};
        const x = (t && t.x_web2api) || {};
        const dongRa = [];
        chuChiTiet(f.parameters, '', dongRa);
        const chiTiet = dongRa.length
          ? h('details', { class: 'ht-chi-tiet-cong-cu' },
              h('summary', {}, 'Tham số cần truyền'),
              h('pre', { class: 'ht-chi-tiet' }, dongRa.join('\n')))
          : null;
        const con = [
          dong(chu(f.name), [chu(x.loai), chu(x.hanh_dong), chu(x.rui_ro)].filter(Boolean).join(' · ')),
          f.description ? h('p', { class: 'ht-phu' }, chu(f.description)) : null,
          chiTiet
        ].filter(Boolean);
        return con.length ? h('div', { class: 'ht-muc' }, ...con) : null;
      }
      function veDanhSach() {
        const dsLoc = loc ? ds.filter((t) => {
          const f = (t && t.function) || {};
          const x = (t && t.x_web2api) || {};
          return boDau([chu(f.name), chu(f.description), chu(x.loai), chu(x.hanh_dong)].join(' ')).includes(boDau(loc));
        }) : ds;
        danhSach.replaceChildren(...dsLoc.slice(0, hien).map(mucCongCu).filter(Boolean));
        if (!dsLoc.length) danhSach.append(trong(ds.length ? 'Không có công cụ nào khớp.' : 'Chưa có công cụ nào.'));
        nutThem.hidden = dsLoc.length <= hien;
      }
      const con = [h('h3', {}, 'Công cụ máy khác gọi được')];
      if (ds.length > 8) {
        const oTim = h('input', { type: 'search', class: 'ht-o ht-o-rong', placeholder: 'Tìm công cụ', 'aria-label': 'Tìm công cụ' });
        oTim.addEventListener('input', () => { loc = oTim.value.trim(); hien = 60; veDanhSach(); });
        con.push(oTim);
      }
      con.push(danhSach, nutThem);
      if (d && d.bi_cat) con.push(h('p', { class: 'ht-phu' }, 'Danh sách đã bị cắt bớt.'));
      vungCongCu.replaceChildren(...con);
      veDanhSach();
    } catch (e) {
      if (td.conSong()) hienLoi(vungCongCu, e, napCongCu);
    } finally { xong(); }
  }

  async function napTimKiem() {
    try {
      const d = await goi('api/tim-kiem/nguon');
      if (!td.conSong()) return;
      const ds = d && Array.isArray(d.nguon) ? d.nguon : [];
      vungTimKiem.hidden = false;
      vungTimKiem.replaceChildren(...[
        h('h3', {}, 'Nguồn tìm kiếm'),
        ds.length ? null : trong('Chưa có nguồn tìm kiếm nào.'),
        ...ds.map((n) => dong(
          chu(n && (n.ten || n.id)),
          [chu(n && n.tien_to), n && n.da_cau_hinh ? 'Đã cấu hình' : 'Chưa cấu hình'].filter(Boolean).join(' · ')))
      ].filter(Boolean));
    } catch (e) {
      if (td.conSong()) hienLoi(vungTimKiem, e, napTimKiem);
    } finally { xong(); }
  }

  napDiaChi(); napKetNoi(); napCongCu(); napTimKiem();
  return () => td.dung();
}

export default { ve };
