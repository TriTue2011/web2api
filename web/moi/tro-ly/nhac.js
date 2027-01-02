// Tab Nhạc: tạo nhạc, nghe tại chỗ, lịch sử lưu trên máy này.
import { h, bieuTuong, oXo, popup, bangPhai, hoi, trong, baoLoi, toast, trinhPhat } from '../bo-phan.js';
import { taoChonModel } from './chon-model.js';
import { laAiNha, dsModel, chat, goiV1, kho, nhomTheoNgay, dinhDangNgay, taiBlob } from './chung.js';

const giaTri = (o) => (o && (o.value ?? o.querySelector?.('select')?.value)) || '';
function nhom(ds) {
  const g = nhomTheoNgay(ds);
  if (Array.isArray(g)) return g.map((x) => Array.isArray(x) ? { nhan: x[0], muc: x[1] } : { nhan: x.nhan || x.ten || '', muc: x.muc || x.ds || [] });
  return [...g].map(([nhan, muc]) => ({ nhan, muc }));
}
const fmtDai = (s) => (s == null ? '' : `${Math.floor(s / 60)}:${String(Math.round(s % 60)).padStart(2, '0')}`);
function tenNhac(duoi) {
  const d = new Date();
  const gio = d.toLocaleTimeString('vi-VN', { hour: '2-digit', minute: '2-digit', hourCycle: 'h23' });
  const ngay = d.toLocaleDateString('vi-VN', { day: '2-digit', month: '2-digit' });
  return `Nhạc ${gio}, ${ngay}.${duoi}`;
}

export function ve(cho, nguCanh) {
  let song = true;
  let phien = 0, ac = null, hen = null, url = null, phat = null, phatPopup = null, bp = null;
  // Viết lời dùng phiên và bộ huỷ riêng, không huỷ việc đang tạo nhạc.
  let phienViet = 0, acViet = null;
  let dangTao = false, popupNhac = null;
  let models = [], modelsChat = [], oKieu, oNgonNgu;
  const cm = taoChonModel({ khoa: 'nhac', doi: () => {} });

  const oTa = h('textarea', { id: 'o-ta', class: 'o-nhap', rows: 5, placeholder: 'Ví dụ: piano nhẹ buổi sáng, có tiếng mưa', 'aria-label': 'Tả bài nhạc, hoặc viết lời bài hát' });
  const ketQua = h('div', { id: 'ket-qua', 'data-trang-thai': 'trong' });
  const nutTao = h('button', { type: 'button', class: 'nut nut-chinh', 'data-bam': 'tao', onclick: () => tao() }, bieuTuong('nhac'), 'Tạo');
  // Trạng thái AI viết lời: hiện khi đang chạy, có nút Dừng riêng.
  const vungViet = h('div', { class: 'hang-nut', role: 'status' });
  const trai = h('section', { class: 'the' },
    h('h2', { class: 'tieu-de-tao' }, 'Tạo nhạc'), h('label', { for: 'o-ta', class: 'nhan-o' }, 'Tả bài nhạc, hoặc viết lời bài hát'), oTa,
    h('div', { class: 'hang-nut-phu-tao' },
      h('button', { type: 'button', class: 'nut', 'aria-label': 'Nhờ AI viết lời', onclick: () => vietLoi() },
        bieuTuong('tro-ly'), h('span', { class: 'chu-day' }, 'Nhờ AI viết lời'), h('span', { class: 'chu-ngan' }, 'AI viết lời'))),
    vungViet,
    h('div', { class: 'hang-o-xo', id: 'o-xo-nhac' }),
    h('div', { class: 'hang-nut' }, nutTao));
  const phai = h('section', { class: 'the' }, h('h2', {}, 'Kết quả'), ketQua);
  cho.replaceChildren(h('div', { class: 'hai-cot' }, trai, phai));
  nguCanh.datNutPhu(h('button', { type: 'button', class: 'nut', 'data-bam': 'lich-su', onclick: () => lichSu() },
    bieuTuong('lich-su'), 'Lịch sử nhạc'));

  function trangThai(tt, ...con) { ketQua.dataset.trangThai = tt; ketQua.replaceChildren(...con.filter(Boolean)); }
  trangThai('trong', trong('Chưa có bài nhạc nào. Tả bài nhạc rồi bấm Tạo.', null, 'nhac'));

  // Tải danh sách model: lỗi mạng thì báo lỗi kèm Thử lại, chỉ khi tải
  // thành công mà danh sách rỗng mới nói «Chưa có trên bản này».
  let loiNap = null;
  async function napModel() {
    nutTao.disabled = true;
    try {
      [models, modelsChat] = await Promise.all([Promise.resolve(dsModel('nhac')), Promise.resolve(dsModel('chat'))]);
    } catch (e) {
      if (!song) return;
      models = []; modelsChat = [];
      nutTao.disabled = true;
      loiNap?.remove();
      loiNap = baoLoi(e, () => napModel());
      trai.append(loiNap);
      return;
    }
    if (!song) return;
    loiNap?.remove(); loiNap = null;
    await cm.nap(models);
    if (!song) return;
    oNgonNgu = oXo({ nhan: 'Ngôn ngữ', gt: 'Tiếng Việt', muc: [
      { gt: 'Tiếng Việt', chu: 'Tiếng Việt' }, { gt: 'Tiếng Anh', chu: 'Tiếng Anh' }] });
    // Kiểu «Không lời» thì ẩn ô Ngôn ngữ, hai ô không nói ngược nhau.
    oKieu = oXo({ nhan: 'Kiểu', gt: 'co-loi',
      muc: [{ gt: 'co-loi', chu: 'Có lời' }, { gt: 'khong-loi', chu: 'Không lời' }],
      doi: (v) => { oNgonNgu.style.display = v === 'khong-loi' ? 'none' : ''; } });
    trai.querySelector('#o-xo-nhac').replaceChildren(cm.el, oKieu, oNgonNgu);
    if (!models.length) {
      nutTao.disabled = true;
      trai.append(h('p', { class: 'chu-phu' }, 'Chưa có trên bản này: chưa nơi nào nhận tạo nhạc'));
    } else {
      nutTao.disabled = dangTao;
    }
  }
  napModel();

  function dungHen() { if (hen) { clearInterval(hen); hen = null; } }
  function giaiPhong() { phat?.huy?.(); phat = null; phatPopup?.huy?.(); phatPopup = null; if (url) { URL.revokeObjectURL(url); url = null; } }
  function dungTao(baoDaDung = true) {
    phien++; ac?.abort(); dungHen();
    dangTao = false;
    nutTao.disabled = !models.length;
    if (baoDaDung) trangThai('trong', trong('Đã dừng tạo nhạc.', null, 'nhac'));
  }

  async function vietLoi() {
    const taGoc = oTa.value;
    const ta = taGoc.trim();
    if (!ta) { toast('Anh tả bài nhạc trước đã.'); oTa.focus(); return; }
    const m = modelsChat.find((x) => !laAiNha(x.id));
    if (!m) { toast('Chưa có model chat nào ngoài AI trong nhà để viết lời.'); return; }
    const p = ++phienViet; acViet?.abort(); acViet = new AbortController();
    vungViet.replaceChildren(
      h('span', { class: 'chu-phu' }, 'Đang viết lời…'),
      h('button', { type: 'button', class: 'nut', 'data-bam': 'dung-viet',
        onclick: () => { phienViet++; acViet?.abort(); vungViet.replaceChildren(); } },
        bieuTuong('dung'), 'Dừng'));
    let chu = '';
    try {
      await chat({ model: m.id, signal: acViet.signal,
        tin: [{ role: 'user', content: 'Viết lời bài hát ngắn theo ý sau, chỉ trả lời bài hát, không giải thích:\n' + ta }],
        chu: (phan) => { chu += phan; } });
      if (!song || p !== phienViet) return;
      // Chỉ ghi đè khi ô tả chưa bị sửa trong lúc chờ, không xoá chữ vừa gõ.
      if (chu.trim() && oTa.value === taGoc) { oTa.value = chu.trim(); toast('Đã viết lời.'); }
      else if (chu.trim()) toast('Anh đã sửa ô tả nên em không ghi đè lời mới.');
    } catch (e) { if (song && p === phienViet && e?.name !== 'AbortError') toast(e.message || 'Không viết lời được.'); }
    finally { if (p === phienViet) vungViet.replaceChildren(); }
  }

  async function tao() {
    if (nutTao.disabled) return;
    const ta = oTa.value.trim();
    if (!ta) { toast('Anh tả bài nhạc trước đã.'); oTa.focus(); return; }
    const model = cm.lay().model;
    if (!model) { toast('Chưa có trên bản này: chưa nơi nào nhận tạo nhạc'); return; }
    const coLoi = giaTri(oKieu) !== 'khong-loi';
    const prompt = coLoi ? `${ta}\n(Kiểu: có lời, ngôn ngữ: ${giaTri(oNgonNgu) || 'Tiếng Việt'})` : `${ta}\n(Kiểu: không lời)`;
    const p = ++phien; ac?.abort(); ac = new AbortController(); giaiPhong();
    const batDau = Date.now(); dangTao = true; nutTao.disabled = true;
    const giay = h('span', {}, 'đã 0 giây');
    hen = setInterval(() => { giay.textContent = `đã ${Math.floor((Date.now() - batDau) / 1000)} giây`; }, 500);
    trangThai('dang',
      h('div', { class: 'thanh-chay', role: 'progressbar', 'aria-label': 'Đang tạo nhạc' }, h('div', { class: 'thanh-chay-trong' })),
      h('p', {}, 'Đang tạo nhạc… ', giay),
      h('button', { type: 'button', class: 'nut', 'data-bam': 'dung-tao', onclick: () => dungTao() },
        bieuTuong('dung'), 'Dừng'));
    try {
      // Dùng goiV1 chung: 401 vì khoá nhà cung cấp không đẩy sang đăng nhập.
      const r = await goiV1('v1/audio/music', { model, prompt }, ac.signal);
      const blob = await r.blob();
      if (p !== phien) return;
      if (!blob.size) throw new Error('Máy chủ không trả âm thanh nào.');
      const duoi = (blob.type.split('/')[1] || 'mp3').replace('mpeg', 'mp3');
      // Câu tả không phải lời bài hát: chỉ ghi cờ có lời, không lưu thành loi.
      const muc = { loai: 'nhac', ten: tenNhac(duoi), luc: Date.now(), blob, kieu: blob.type,
        du: { ta, coLoi, loi: '', doDai: null } };
      try { muc.id = (await kho.them(muc))?.id || muc.id; } catch (e) { toast(e.message || 'Không lưu được vào kho trên máy này.'); }
      if (p !== phien) return;
      veKetQua(muc);
    } catch (e) {
      if (p !== phien || e?.name === 'AbortError') return;
      trangThai('loi', baoLoi(e, () => tao()));
    } finally { if (p === phien) { dungHen(); dangTao = false; nutTao.disabled = !models.length; } }
  }

  function bia() {
    return h('div', { class: 'bia-nhac', 'aria-hidden': 'true' }, bieuTuong('nhac', 48));
  }

  function veKetQua(muc) {
    giaiPhong(); url = URL.createObjectURL(muc.blob);
    // Nút Phóng to ở hàng dưới là nút duy nhất, trình phát nhỏ không tự vẽ thêm.
    phat = trinhPhat({ src: url, loai: 'nhac', ten: muc.ten, khongPhongTo: true });
    trangThai('xong', bia(),
      h('p', {}, muc.ten, muc.du?.doDai ? h('span', { class: 'chu-phu' }, ` · ${fmtDai(muc.du.doDai)}`) : null),
      phat,
      h('div', { class: 'hang-nut' },
        h('button', { type: 'button', class: 'nut', 'data-bam': 'phong-to', onclick: () => phongTo(muc) }, bieuTuong('phong-to'), 'Phóng to'),
        h('button', { type: 'button', class: 'nut', onclick: () => taiBlob(muc.blob, muc.ten) }, bieuTuong('tai-ve'), 'Tải về')));
  }

  function phongTo(muc) {
    // Dừng trình phát nhỏ trước, chuyển vị trí và trạng thái phát sang
    // popup để không nghe hai nguồn chồng nhau.
    const mediaNho = phat?.media;
    const dangPhat = !!(mediaNho && !mediaNho.paused && !mediaNho.ended);
    const viTri = mediaNho?.currentTime || 0;
    mediaNho?.pause?.();
    phatPopup?.huy?.();
    phatPopup = trinhPhat({ src: url, loai: 'nhac', ten: muc.ten, phongTo: true, lapSan: !!mediaNho?.loop });
    const mediaLon = phatPopup?.media;
    if (mediaLon) {
      const datViTri = () => { try { mediaLon.currentTime = viTri; } catch { /* chưa sẵn sàng */ } };
      if (mediaLon.readyState >= 1) datViTri();
      else mediaLon.addEventListener('loadedmetadata', datViTri, { once: true });
      if (dangPhat) mediaLon.play?.()?.catch?.(() => {});
    }
    // Dữ liệu cũ lưu câu tả vào loi mà chưa có cờ coLoi: không hiện thành lời bài hát.
    const loi = (muc.du?.loi && !(muc.du.coLoi === undefined && muc.du.loi === muc.du.ta)) ? muc.du.loi : '';
    popupNhac?.dong();
    popupNhac = popup({ ten: muc.ten, rong: 900,
      than: h('div', {}, bia(), phatPopup,
        loi ? h('div', {}, h('h3', {}, 'Lời bài hát'), h('p', { style: 'white-space:pre-wrap' }, loi)) : null),
      chan: h('button', { type: 'button', class: 'nut', onclick: () => taiBlob(muc.blob, muc.ten) }, bieuTuong('tai-ve'), 'Tải về') });
    popupNhac.phanTu.addEventListener('close', () => {
      phatPopup?.huy?.(); phatPopup = null; popupNhac = null;
    });
  }

  async function lichSu() {
    const khoaLoc = 'tro-ly/nhac/lich-su';
    const locCu = nguCanh.docLoc?.(khoaLoc) || {};
    const oTim = h('input', { type: 'search', class: 'o-nhap', placeholder: 'Tìm bài nhạc…', 'aria-label': 'Tìm bài nhạc' });
    oTim.value = typeof locCu.tim === 'string' ? locCu.tim : '';
    let loc = ['tat-ca', 'hom-nay', '7', '30'].includes(locCu.loc) ? locCu.loc : 'tat-ca';
    let cuon = Number(locCu.cuon) || 0;
    const oThoiGian = oXo({ nhan: 'Thời gian', gt: loc, doi: (v) => { loc = v; doiLoc(); }, muc: [
      { gt: 'tat-ca', chu: 'Tất cả' }, { gt: 'hom-nay', chu: 'Hôm nay' }, { gt: '7', chu: '7 ngày' }, { gt: '30', chu: '30 ngày' }] });
    const than = h('div', {}, h('p', { class: 'chu-phu' }, 'Lưu trên máy này'),
      h('div', { style: 'display:flex;flex-direction:column;gap:8px' }, oTim, oThoiGian),
      h('div', { class: 'ls-than' }));
    oTim.addEventListener('input', doiLoc);
    bp = bangPhai({ ten: 'Lịch sử nhạc', than });
    let vungCuon = than.querySelector('.ls-than');
    while (vungCuon && vungCuon !== document.body && !/auto|scroll/.test(getComputedStyle(vungCuon).overflowY)) {
      vungCuon = vungCuon.parentElement;
    }
    if (!vungCuon || vungCuon === document.body) vungCuon = than;
    function luuLoc() {
      nguCanh.luuLoc?.(khoaLoc, { tim: oTim.value, loc, cuon });
    }
    function doiLoc() {
      cuon = 0;
      vungCuon.scrollTop = 0;
      luuLoc();
      ve();
    }
    vungCuon.addEventListener('scroll', () => {
      if (!than.isConnected) return;
      cuon = vungCuon.scrollTop;
      luuLoc();
    }, { passive: true });
    let ds = [];
    try { ds = await kho.ds('nhac'); } catch (e) { than.querySelector('.ls-than').replaceChildren(baoLoi(e, lichSu)); return; }
    function ve() {
      const tu = loc === 'hom-nay' ? new Date().setHours(0, 0, 0, 0) : loc === 'tat-ca' ? 0 : Date.now() - Number(loc) * 864e5;
      const q = window.Khung?.boDau?.(oTim.value) || '';
      const locDs = ds.filter((m) => m.luc >= tu && (!q || (window.Khung?.boDau?.(m.ten + ' ' + (m.du?.ta || '')) || '').includes(q)));
      const vung = than.querySelector('.ls-than');
      if (!locDs.length) { vung.replaceChildren(trong('Chưa có bài nhạc nào trong khoảng này.', null, 'nhac')); return; }
      vung.replaceChildren(...nhom(locDs).flatMap(({ nhan, muc }) => [
        h('h3', {}, nhan),
        ...muc.map((m) => h('div', { class: 'hang-ls', 'data-muc': '', 'data-loai': 'nhac' },
          h('button', { type: 'button', class: 'nut nut-icon', 'aria-label': `Nghe ${m.ten}`,
            onclick: () => {
              if (dangTao) dungTao(false);
              popupNhac?.dong();
              veKetQua(m); bp?.dong();
            } }, bieuTuong('phat')),
          h('span', {}, h('span', {}, m.ten), h('br'),
            h('span', { class: 'chu-phu' }, [(m.du?.coLoi || m.du?.loi) ? 'Có lời' : 'Không lời', m.du?.doDai ? fmtDai(m.du.doDai) : '', dinhDangNgay(m.luc)].filter(Boolean).join(' · '))))),
      ]), h('button', { type: 'button', class: 'nut', onclick: () => { bp?.dong(); nguCanh.di('#/tro-ly/thu-vien/nhac'); } }, 'Xem tất cả trong Thư viện'));
    }
    ve();
    requestAnimationFrame(() => {
      if (song && than.isConnected) vungCuon.scrollTop = cuon;
    });
  }

  return () => {
    song = false;
    cm.don();
    phien++; phienViet++;
    ac?.abort(); acViet?.abort();
    dungHen();
    popupNhac?.dong(); popupNhac = null;
    bp?.dong?.();
    giaiPhong();
  };
}
