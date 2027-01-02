// Tab Video: tạo video, hỏi tiến độ, xem tại chỗ, lịch sử lưu trên máy này.
import { h, bieuTuong, oXo, popup, bangPhai, hoi, trong, baoLoi, toast, trinhPhat } from '../bo-phan.js';
import { taoChonModel } from './chon-model.js';
import { dsModel, goiV1, layV1, kho, nhomTheoNgay, dinhDangNgay, taiBlob } from './chung.js';

const giaTri = (o) => (o && (o.value ?? o.querySelector?.('select')?.value)) || '';
function nhom(ds) {
  const g = nhomTheoNgay(ds);
  if (Array.isArray(g)) return g.map((x) => Array.isArray(x) ? { nhan: x[0], muc: x[1] } : { nhan: x.nhan || x.ten || '', muc: x.muc || x.ds || [] });
  return [...g].map(([nhan, muc]) => ({ nhan, muc }));
}
const fmtDai = (s) => {
  if (s == null) return '';
  const giay = Math.round(s);
  return `${Math.floor(giay / 60)}:${String(giay % 60).padStart(2, '0')}`;
};
function tenVideo() {
  const d = new Date();
  const gio = d.toLocaleTimeString('vi-VN', { hour: '2-digit', minute: '2-digit', hourCycle: 'h23' });
  const ngay = d.toLocaleDateString('vi-VN', { day: '2-digit', month: '2-digit' });
  return `Video ${gio}, ${ngay}.mp4`;
}

export function ve(cho, nguCanh) {
  let song = true;
  let phien = 0, ac = null, hen = null, url = null, phat = null, phatPopup = null, bp = null, hienTai = null;
  let dangTao = false, popupVideo = null;
  let models = [], oDai, oKho, daNapModel = false;
  const cm = taoChonModel({ khoa: 'video', doi: () => {} });
  let cacUrlLs = [], phienLs = 0;
  function thuHoiUrlLs() { cacUrlLs.forEach((ds) => ds.forEach((u) => URL.revokeObjectURL(u))); cacUrlLs = []; }

  const oTa = h('textarea', { id: 'o-ta', class: 'o-nhap', rows: 5, placeholder: 'Ví dụ: mây trôi trên hồ lúc bình minh', 'aria-label': 'Tả video anh muốn tạo' });
  const ketQua = h('div', { id: 'ket-qua', 'data-trang-thai': 'trong' });
  const nutTao = h('button', { type: 'button', class: 'nut nut-chinh', 'data-bam': 'tao', onclick: () => tao() }, bieuTuong('video'), 'Tạo');
  const vungLoiModel = h('div', {});
  const trai = h('section', { class: 'the' },
    h('h2', { class: 'tieu-de-tao' }, 'Tạo video'), h('label', { for: 'o-ta', class: 'nhan-o' }, 'Tả video anh muốn tạo'), oTa,
    h('div', { class: 'hang-o-xo', id: 'o-xo-video' }),
    vungLoiModel,
    h('div', { class: 'hang-nut' }, nutTao));
  const phai = h('section', { class: 'the' }, h('h2', {}, 'Kết quả'), ketQua);
  cho.replaceChildren(h('div', { class: 'hai-cot' }, trai, phai));
  nguCanh.datNutPhu(h('button', { type: 'button', class: 'nut', 'data-bam': 'lich-su', onclick: () => lichSu() },
    bieuTuong('lich-su'), 'Lịch sử video'));

  function trangThai(tt, ...con) { ketQua.dataset.trangThai = tt; ketQua.replaceChildren(...con.filter(Boolean)); }
  trangThai('trong', trong('Chưa có video nào. Tả video rồi bấm Tạo.'));

  // Tải lỗi thì báo lỗi có «Thử lại»; chỉ khi tải xong mà rỗng mới
  // nói «Chưa có trên bản này».
  async function napModel() {
    daNapModel = false; nutTao.disabled = true;
    vungLoiModel.replaceChildren();
    try { models = await Promise.resolve(dsModel('video')); }
    catch (e) {
      if (!song) return;
      nutTao.disabled = true;
      vungLoiModel.replaceChildren(baoLoi(e, napModel));
      return;
    }
    if (!song) return;
    await cm.nap(models);
    if (!song) return;
    daNapModel = true;
    oDai = oXo({ nhan: 'Độ dài', gt: '', muc: [{ gt: '', chu: 'Tự chọn' }, { gt: '4', chu: '4 giây' }, { gt: '6', chu: '6 giây' }, { gt: '8', chu: '8 giây' }] });
    oKho = oXo({ nhan: 'Khổ hình', gt: '', muc: [{ gt: '', chu: 'Tự chọn' }, { gt: '16:9', chu: '16:9' }, { gt: '9:16', chu: '9:16' }] });
    trai.querySelector('#o-xo-video').replaceChildren(cm.el, oDai, oKho);
    if (!models.length) { nutTao.disabled = true; vungLoiModel.replaceChildren(h('p', { class: 'chu-phu' }, 'Chưa có trên bản này: chưa nơi nào nhận tạo video')); }
    else if (!dangTao) nutTao.disabled = false;
  }
  napModel();

  function dungHen() { if (hen) { clearInterval(hen); hen = null; } }
  function giaiPhong() { phat?.huy?.(); phat = null; phatPopup?.huy?.(); phatPopup = null; if (url) { URL.revokeObjectURL(url); url = null; } }
  function dungTao(baoDaDung = true) {
    phien++; ac?.abort(); dungHen(); dangTao = false;
    nutTao.disabled = !daNapModel || !models.length;
    if (baoDaDung) trangThai('trong', trong('Đã dừng tạo video.'));
  }

  function choHoi(signal) {
    return new Promise((ok, loi) => {
      const t = setTimeout(() => { signal.removeEventListener('abort', huy); ok(); }, 3000);
      function huy() {
        clearTimeout(t);
        signal.removeEventListener('abort', huy);
        loi(new DOMException('abort', 'AbortError'));
      }
      if (signal.aborted) { huy(); return; }
      signal.addEventListener('abort', huy, { once: true });
    });
  }

  function doDoDai(blob, signal) {
    return new Promise((ok) => {
      const video = document.createElement('video');
      const u = URL.createObjectURL(blob);
      const t = setTimeout(xong, 5000);
      function xong() {
        clearTimeout(t);
        signal.removeEventListener('abort', xong);
        video.onloadedmetadata = video.onerror = null;
        const giay = video.duration;
        video.removeAttribute('src');
        URL.revokeObjectURL(u);
        ok(Number.isFinite(giay) && giay > 0 ? giay : null);
      }
      if (signal.aborted) { xong(); return; }
      signal.addEventListener('abort', xong, { once: true });
      video.preload = 'metadata';
      video.onloadedmetadata = video.onerror = xong;
      video.src = u;
    });
  }

  async function tao() {
    if (!daNapModel) { toast('Đang tải danh sách model, anh chờ một chút nhé.'); return; }
    const ta = oTa.value.trim();
    if (!ta) { toast('Anh tả video trước đã.'); oTa.focus(); return; }
    const model = cm.lay().model;
    if (!model) { toast('Chưa nơi nào nhận tạo video.'); return; }
    const p = ++phien; ac?.abort(); ac = new AbortController(); giaiPhong();
    const batDau = Date.now(); dangTao = true; nutTao.disabled = true;
    const chuTien = h('span', {}, 'đã 0 giây');
    const hienGiay = () => { chuTien.textContent = `đã ${Math.floor((Date.now() - batDau) / 1000)} giây`; };
    hen = setInterval(() => { if (!chuTien.dataset.coPhanTram) hienGiay(); }, 500);
    trangThai('dang',
      h('div', { class: 'thanh-chay', role: 'progressbar', 'aria-label': 'Đang tạo video' }, h('div', { class: 'thanh-chay-trong' })),
      h('p', {}, 'Đang tạo video… ', chuTien),
      h('button', { type: 'button', class: 'nut', 'data-bam': 'dung-tao', onclick: () => dungTao() },
        bieuTuong('dung'), 'Dừng'));
    try {
      const than = { model, prompt: ta };
      if (giaTri(oDai)) than.seconds = giaTri(oDai);
      if (giaTri(oKho)) than.aspect_ratio = giaTri(oKho);
      const r = await goiV1('v1/videos', than, ac.signal);
      let v = await r.json();
      if (!v?.id) throw new Error('Máy chủ không trả mã video.');
      let doDai = Number(v.seconds ?? v.duration);
      while (v.status !== 'completed') {
        if (p !== phien) return;
        if (v.status === 'failed') throw new Error('Tạo video thất bại: ' + (v.error?.message || 'không rõ lý do'));
        if (typeof v.progress === 'number') { chuTien.dataset.coPhanTram = '1'; chuTien.textContent = `${Math.round(v.progress)}%`; }
        else { delete chuTien.dataset.coPhanTram; hienGiay(); }
        await choHoi(ac.signal);
        if (p !== phien) return;
        const rr = await layV1(`v1/videos/${encodeURIComponent(v.id)}`, ac.signal);
        v = await rr.json();
        const giay = Number(v.seconds ?? v.duration);
        if (Number.isFinite(giay) && giay > 0) doDai = giay;
      }
      if (p !== phien) return;
      if (typeof v.progress !== 'number') { delete chuTien.dataset.coPhanTram; hienGiay(); }
      const rc = await layV1(`v1/videos/${encodeURIComponent(v.id)}/content`, ac.signal);
      const blob = await rc.blob();
      if (p !== phien) return;
      // Số máy chủ báo có thể là số đã yêu cầu: ưu tiên đo trên chính phim nhận được.
      const doThat = await doDoDai(blob, ac.signal);
      doDai = doThat > 0 ? doThat : (doDai > 0 ? doDai : null);
      if (p !== phien) return;
      const muc = { loai: 'video', ten: tenVideo(), luc: Date.now(), blob, kieu: blob.type || 'video/mp4',
        du: { ta, doDai } };
      try { muc.id = (await kho.them(muc))?.id || muc.id; } catch (e) { toast(e.message || 'Không lưu được vào kho trên máy này.'); }
      // Rời tab hay bấm Dừng lúc đang lưu thì không vẽ nữa.
      if (p !== phien) return;
      veKetQua(muc);
    } catch (e) {
      if (p !== phien || e?.name === 'AbortError') return;
      trangThai('loi', baoLoi(e, () => tao()));
    } finally { if (p === phien) { dungHen(); dangTao = false; nutTao.disabled = !daNapModel || !models.length; } }
  }

  function veKetQua(muc) {
    giaiPhong(); hienTai = muc; url = URL.createObjectURL(muc.blob);
    // Nút Phóng to ở hàng dưới là nút duy nhất, trình phát nhỏ không tự vẽ thêm.
    phat = trinhPhat({ src: url, loai: 'video', ten: muc.ten, khongPhongTo: true });
    trangThai('xong', phat,
      h('p', {}, muc.ten, muc.du?.doDai ? h('span', { class: 'chu-phu' }, ` · ${fmtDai(muc.du.doDai)}`) : null),
      h('div', { class: 'hang-nut' },
        h('button', { type: 'button', class: 'nut', 'data-bam': 'phong-to', onclick: () => phongTo(muc) }, bieuTuong('phong-to'), 'Phóng to'),
        h('button', { type: 'button', class: 'nut', onclick: () => taiBlob(muc.blob, muc.ten) }, bieuTuong('tai-ve'), 'Tải về'),
        h('button', { type: 'button', class: 'nut nut-nguy-hiem', onclick: () => xoa(muc) }, bieuTuong('xoa'), 'Xoá')));
  }

  function phongTo(muc) {
    // Dừng trình phát nhỏ, chuyển vị trí và trạng thái phát sang popup,
    // không để hai nguồn kêu chồng nhau.
    const mediaNho = phat?.media;
    const viTri = mediaNho?.currentTime || 0;
    const dangPhat = !!mediaNho && !mediaNho.paused && !mediaNho.ended;
    mediaNho?.pause?.();
    phatPopup?.huy?.();
    phatPopup = trinhPhat({ src: url, loai: 'video', ten: muc.ten, phongTo: true });
    popupVideo?.dong();
    popupVideo = popup({ ten: muc.ten, rong: 900, than: phatPopup,
      chan: h('div', { class: 'hang-nut' },
        h('button', { type: 'button', class: 'nut', onclick: () => taiBlob(muc.blob, muc.ten) }, bieuTuong('tai-ve'), 'Tải về'),
        h('button', { type: 'button', class: 'nut nut-nguy-hiem', onclick: () => xoa(muc) }, bieuTuong('xoa'), 'Xoá')) });
    popupVideo.phanTu.addEventListener('close', () => {
      phatPopup?.huy?.(); phatPopup = null; popupVideo = null;
    });
    const mediaLon = phatPopup?.media;
    if (mediaLon) {
      const datViTri = () => {
        try { mediaLon.currentTime = viTri; } catch { /* chưa sẵn sàng */ }
        if (dangPhat) mediaLon.play?.().catch?.(() => {});
      };
      if (mediaLon.readyState >= 1) datViTri();
      else mediaLon.addEventListener('loadedmetadata', datViTri, { once: true });
    }
  }

  async function xoa(muc) {
    const p = phien, mucCu = hienTai;
    if (!await hoi({ ten: 'Xoá video?', chu: `Xoá «${muc.ten}» khỏi máy này?`, nut: 'Xoá', nguyHiem: true })) return;
    try { if (muc.id != null) await kho.xoa(muc.id); } catch (e) { toast(e.message || 'Không xoá được.'); return; }
    if (!song || p !== phien || hienTai !== mucCu || mucCu !== muc || dangTao) return;
    // Đóng popup trước rồi mới giải phóng: không còn nút Tải về/Xoá
    // của video vừa xoá.
    popupVideo?.dong(); popupVideo = null;
    giaiPhong(); hienTai = null;
    trangThai('trong', trong('Đã xoá video.'));
    toast('Đã xoá.');
  }

  async function lichSu() {
    const khoaLoc = 'tro-ly-lich-su-video';
    const nho = nguCanh.docLoc(khoaLoc) || {};
    const oTim = h('input', { type: 'search', class: 'o-nhap', placeholder: 'Tìm video…', 'aria-label': 'Tìm video' });
    oTim.value = nho.tim || '';
    let loc = nho.loc || 'tat-ca', cuon = nho.cuon || 0;
    const luuLoc = () => nguCanh.luuLoc(khoaLoc, { tim: oTim.value, loc, cuon });
    const oThoiGian = oXo({ nhan: 'Thời gian', gt: loc, doi: (v) => { loc = v; cuon = 0; luuLoc(); ve(); }, muc: [
      { gt: 'tat-ca', chu: 'Tất cả' }, { gt: 'hom-nay', chu: 'Hôm nay' }, { gt: '7', chu: '7 ngày' }, { gt: '30', chu: '30 ngày' }] });
    const than = h('div', {}, h('p', { class: 'chu-phu' }, 'Lưu trên máy này'),
      h('div', { style: 'display:flex;flex-direction:column;gap:8px' }, oTim, oThoiGian),
      h('div', { class: 'ls-than' }));
    oTim.addEventListener('input', () => { cuon = 0; luuLoc(); ve(); });
    const phienDoc = ++phienLs;
    bp?.dong?.();
    const bang = bangPhai({ ten: 'Lịch sử video', than });
    bp = bang;
    const urlLs = [];
    cacUrlLs.push(urlLs);
    const thuHoi = () => { urlLs.forEach((u) => URL.revokeObjectURL(u)); urlLs.length = 0; };
    bang.phanTu.addEventListener('close', thuHoi);
    const conMo = () => song && phienDoc === phienLs && bang.phanTu?.isConnected;
    let vungCuon = than.querySelector('.ls-than');
    while (vungCuon !== bang.phanTu && !/auto|scroll/.test(getComputedStyle(vungCuon).overflowY)) vungCuon = vungCuon.parentElement;
    vungCuon.addEventListener('scroll', () => {
      if (conMo()) { cuon = vungCuon.scrollTop; luuLoc(); }
    });
    let ds = [];
    try { ds = await kho.ds('video'); } catch (e) { if (conMo()) than.querySelector('.ls-than').replaceChildren(baoLoi(e, lichSu)); return; }
    if (!conMo()) return;
    function ve() {
      if (!conMo()) return;
      thuHoi();
      const tu = loc === 'hom-nay' ? new Date().setHours(0, 0, 0, 0) : loc === 'tat-ca' ? 0 : Date.now() - Number(loc) * 864e5;
      const q = window.Khung?.boDau?.(oTim.value) || '';
      const locDs = ds.filter((m) => m.luc >= tu && (!q || (window.Khung?.boDau?.(m.ten + ' ' + (m.du?.ta || '')) || '').includes(q)));
      const vung = than.querySelector('.ls-than');
      requestAnimationFrame(() => { if (conMo()) vungCuon.scrollTop = cuon; });
      if (!locDs.length) { vung.replaceChildren(trong('Chưa có video nào trong khoảng này.')); return; }
      vung.replaceChildren(...nhom(locDs).flatMap(({ nhan, muc }) => [
        h('h3', {}, nhan),
        ...muc.map((m) => {
          const u = URL.createObjectURL(m.blob); urlLs.push(u);
          return h('button', { type: 'button', class: 'hang-ls', 'data-muc': '', 'data-loai': 'video',
            onclick: () => {
              if (dangTao) dungTao(false);
              popupVideo?.dong();
              veKetQua(m); bp?.dong();
            } },
            h('video', { src: u, muted: true, preload: 'metadata', style: 'width:96px;aspect-ratio:16/9;object-fit:cover;border-radius:8px' }),
            h('span', {}, h('span', {}, m.ten), h('br'),
              h('span', { class: 'chu-phu' }, [m.du?.doDai ? fmtDai(m.du.doDai) : '', dinhDangNgay(m.luc)].filter(Boolean).join(' · '))));
        }),
      ]), h('button', { type: 'button', class: 'nut', onclick: () => { bp?.dong(); nguCanh.di('#/tro-ly/thu-vien/video'); } }, 'Xem tất cả trong Thư viện'));
    }
    ve();
  }

  return () => {
    song = false; phien++; ac?.abort(); dungHen();
    cm.don();
    popupVideo?.dong(); popupVideo = null;
    phienLs++; bp?.dong?.(); thuHoiUrlLs(); giaiPhong();
  };
}
