// Tab Tài nguyên: CPU, RAM, ổ đĩa, card đồ hoạ, phiên bản và phép đo theo module.
import { h, toast, trong, mo404, goi, theoDoi, hienLoi, chu, so, dungLuong, gio, dong, nutChinh, nutPhu } from './chung3.js';

export function ve(cho, nguCanh) {
  const td = theoDoi(nguCanh);
  const vungChinh = h('section', { class: 'ht-the' });
  const vungDo = h('section', { class: 'ht-the' });
  vungDo.hidden = true;
  const choTrong = h('div', {});
  choTrong.hidden = true;
  let luotDo = 0;
  let chinhKhongHoTro = false;
  let doKhongHoTro = false;
  const nutDung = nutPhu('Dừng', () => {
    luotDo++;
    nutDung.hidden = true;
    nutDo.disabled = false;
    nutDo.textContent = 'Đo tài nguyên';
    toast('Đã ngừng chờ kết quả đo');
  });
  nutDung.hidden = true;
  const nutDo = nutChinh('Đo tài nguyên', (b) => doTaiNguyen(b));
  const hangNut = h('div', { class: 'ht-hang-nut' }, nutDo, nutDung);
  cho.append(h('div', { class: 'ht-tai-nguyen' }, hangNut, vungChinh, vungDo, choTrong));

  // Chỉ báo trống khi cả hai phần đều không có và không còn nút đo.
  function xetTrong() {
    const het = chinhKhongHoTro && doKhongHoTro;
    choTrong.hidden = !het;
    if (het && !choTrong.children.length) choTrong.append(trong('Chưa có gì ở đây.'));
  }

  function theGpu(ds) {
    if (!Array.isArray(ds) || !ds.length) return null;
    const con = ds.map((g) => dong(chu(g && g.ten),
      (typeof (g && g.vram_dung_mb) === 'number' && typeof (g && g.vram_tong_mb) === 'number')
        ? so(g.vram_dung_mb, 0) + ' / ' + so(g.vram_tong_mb, 0) + ' MB' : null)).filter(Boolean);
    return con.length ? h('div', { class: 'ht-muc' }, h('h4', {}, 'Card đồ hoạ'), ...con) : null;
  }

  async function nap() {
    try {
      const d = await goi('api/he-thong');
      if (!td.conSong()) return;
      chinhKhongHoTro = false;
      const ram = (d && d.ram) || {};
      const may = ram.may || {}, cont = ram.container || {};
      const cpu = (d && d.cpu) || {};
      const dia = (d && d.dia) || {};
      vungChinh.hidden = false;
      choTrong.hidden = true;
      vungChinh.replaceChildren(...[
        h('h3', {}, 'Máy đang chạy'),
        dong('Phiên bản', d && d.phien_ban),
        dong('Số nhân CPU', so(cpu.so_nhan_may, 0)),
        dong('Giới hạn CPU', so(cpu.gioi_han_container, 2)),
        dong('RAM máy', dungLuong(may.tong)),
        dong('RAM còn trống', dungLuong(may.trong)),
        dong('RAM được cấp', dungLuong(cont.gioi_han)),
        dong('RAM đang dùng', dungLuong(cont.dang_dung)),
        dong('Ổ đĩa', chu(dia.thu_muc)),
        dong('Dung lượng đĩa', dungLuong(dia.tong)),
        dong('Đĩa còn trống', dungLuong(dia.trong)),
        dia.loi ? h('p', { class: 'ht-canh-bao' }, 'Không đọc được đĩa: ' + chu(dia.loi)) : null,
        theGpu(d && d.gpu)
      ].filter(Boolean));
    } catch (e) {
      if (!td.conSong()) return;
      if (typeof mo404 === 'function' && mo404(e)) {
        // Chỉ ẩn phần thông tin máy; kết quả đo và nút đo giữ nguyên.
        chinhKhongHoTro = true;
        vungChinh.hidden = true;
        vungChinh.replaceChildren();
        xetTrong();
        return;
      }
      chinhKhongHoTro = false;
      hienLoi(vungChinh, e, nap);
    }
  }

  function veModule(module) {
    if (!module.length) return [trong('Chưa đo được module nào.')];
    let hien = 60;
    let loc = '';
    const danhSach = h('div', { class: 'ht-danh-sach' });
    const nutThem = nutPhu('Xem thêm', () => { hien += 60; ve(); });
    const boDau = (s) => (window.Khung && window.Khung.boDau ? window.Khung.boDau(s) : s).toLowerCase();
    function ve() {
      const ds = loc ? module.filter(([id]) => boDau(id).includes(boDau(loc))) : module;
      danhSach.replaceChildren(...ds.slice(0, hien).map(([id, m]) => {
        const con = [
          dong(id, [
            so(m && m.cpu_pct) !== null ? 'CPU ' + so(m.cpu_pct) + '%' : null,
            so(m && m.ram_mb) !== null ? 'RAM ' + so(m.ram_mb) + ' MB' : null,
            m && m.nguon === 'chua_do' ? 'Chưa đo được' : null
          ].filter(Boolean).join(' · ') || null),
          m && m.gpu ? h('p', { class: 'ht-canh-bao' }, chu(m.gpu)) : null
        ].filter(Boolean);
        return con.length ? h('div', { class: 'ht-muc' }, ...con) : null;
      }).filter(Boolean));
      if (!ds.length) danhSach.append(trong('Không có module nào khớp.'));
      nutThem.hidden = ds.length <= hien;
    }
    const con = [h('h4', {}, 'Theo module')];
    if (module.length > 8) {
      const oTim = h('input', { type: 'search', class: 'ht-o ht-o-rong', placeholder: 'Tìm module', 'aria-label': 'Tìm module' });
      oTim.addEventListener('input', () => { loc = oTim.value.trim(); hien = 60; ve(); });
      con.push(oTim);
    }
    con.push(danhSach, nutThem);
    ve();
    return con;
  }

  async function doTaiNguyen(nut) {
    if (nut.disabled || doKhongHoTro) return;
    const luot = ++luotDo;
    nut.disabled = true;
    nutDung.hidden = false;
    const cu = nut.textContent;
    nut.textContent = 'Đang đo…';
    try {
      const d = await goi('api/he-thong/do-tai-nguyen', 'POST');
      if (!td.conSong() || luot !== luotDo) return;
      const tong = (d && d.tong) || {};
      const module = (d && d.module && typeof d.module === 'object') ? Object.entries(d.module) : [];
      vungDo.hidden = false;
      choTrong.hidden = true;
      vungDo.replaceChildren(...[
        h('h3', {}, 'Kết quả đo'),
        dong('Lúc đo', gio(d && d.luc)),
        dong('Cửa sổ đo CPU', so(d && d.cua_so_cpu_giay, 2) !== null ? so(d.cua_so_cpu_giay, 2) + ' giây' : null),
        dong('RAM lõi đang dùng', so(tong.ram_loi_mb) !== null ? so(tong.ram_loi_mb) + ' MB' : null),
        dong('CPU lõi', so(tong.cpu_loi_pct) !== null ? so(tong.cpu_loi_pct) + '%' : null),
        theGpu(tong.gpu),
        ...veModule(module)
      ].filter(Boolean));
      toast('Đã đo xong');
    } catch (e) {
      if (!td.conSong() || luot !== luotDo) return;
      if (typeof mo404 === 'function' && mo404(e)) {
        doKhongHoTro = true;
        vungDo.hidden = true;
        vungDo.replaceChildren();
        hangNut.hidden = true;
        xetTrong();
        return;
      }
      hienLoi(vungDo, e, () => doTaiNguyen(nut));
    } finally {
      if (td.conSong() && luot === luotDo && !doKhongHoTro) {
        nut.disabled = false;
        nut.textContent = cu;
        nutDung.hidden = true;
      }
    }
  }

  nap();
  return () => { luotDo++; td.dung(); };
}

export default { ve };
