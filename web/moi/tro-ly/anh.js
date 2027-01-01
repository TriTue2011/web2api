// Tab Ảnh: tạo/sửa ảnh, kết quả, lịch sử lưu trên máy này.
import { h, bieuTuong, oXo, bangPhai, hoi, trong, baoLoi, toast, xemAnh } from '../bo-phan.js';
import { taoChonModel } from './chon-model.js';
import { laAiNha, dsModel, goiV1, guiForm, chat, kho, nhomTheoNgay, dinhDangNgay, taiBlob, blobTuB64 } from './chung.js';

const giaTri = (o) => (o && (o.value ?? o.querySelector?.('select')?.value)) || '';
function nhom(ds) {
  const g = nhomTheoNgay(ds);
  if (Array.isArray(g)) return g.map((x) => Array.isArray(x) ? { nhan: x[0], muc: x[1] } : { nhan: x.nhan || x.ten || '', muc: x.muc || x.ds || [] });
  return [...g].map(([nhan, muc]) => ({ nhan, muc }));
}
function tenAnh(duoi) {
  const d = new Date();
  const gio = d.toLocaleTimeString('vi-VN', { hour: '2-digit', minute: '2-digit', hourCycle: 'h23' });
  const ngay = d.toLocaleDateString('vi-VN', { day: '2-digit', month: '2-digit' });
  return `Ảnh ${gio}, ${ngay}.${duoi}`;
}

export function ve(cho, nguCanh) {
  let song = true;
  let phien = 0, ac = null, hen = null, urls = [], anhDs = [], chon = 0, mau = null, mauUrl = null, bp = null;
  // Viết lại lời tả dùng phiên và bộ huỷ riêng, không huỷ việc đang vẽ.
  let phienViet = 0, acViet = null, dangTao = false, popupAnh = null;
  let urlLsHienTai = [], phienLs = 0, daNapModel = false;
  const models = { anh: [], sua: [], chat: [] };
  let oKho, oSo;
  // Hai lựa chọn riêng: tạo ảnh và sửa ảnh, nhớ riêng từng việc.
  const cmAnh = taoChonModel({ khoa: 'anh', doi: () => {} });
  const cmSua = taoChonModel({ khoa: 'anh-sua', doi: () => {} });

  const oTa = h('textarea', { id: 'o-ta', class: 'o-nhap', rows: 5, placeholder: 'Ví dụ: vườn đêm có đèn lồng, tranh màu nước', 'aria-label': 'Tả ảnh anh muốn vẽ' });
  const ketQua = h('div', { id: 'ket-qua', 'data-trang-thai': 'trong' });
  const nutTao = h('button', { type: 'button', class: 'nut nut-chinh', 'data-bam': 'tao', onclick: () => tao() }, bieuTuong('anh'), 'Tạo');
  const vungViet = h('div', { class: 'hang-nut' });
  const vungLoiModel = h('div', {});
  const oMau = h('input', { type: 'file', accept: 'image/*', hidden: true, 'aria-label': 'Thêm ảnh mẫu',
    onchange: () => { mau = oMau.files?.[0] || null; if (mauUrl) URL.revokeObjectURL(mauUrl); mauUrl = mau ? URL.createObjectURL(mau) : null; veMau(); veOXoModel(); } });
  const vungMau = h('div', { class: 'anh-mau' });
  function veMau() {
    vungMau.replaceChildren(...(mau ? [
      h('img', { src: mauUrl, alt: 'Ảnh mẫu', style: 'width:72px;height:72px;object-fit:cover;border-radius:12px' }),
      h('span', {}, mau.name),
      h('button', { type: 'button', class: 'nut', 'aria-label': 'Bỏ ảnh mẫu', onclick: () => { mau = null; oMau.value = ''; if (mauUrl) { URL.revokeObjectURL(mauUrl); mauUrl = null; } veMau(); veOXoModel(); } }, bieuTuong('dong')),
    ] : []));
  }

  const trai = h('section', { class: 'the' },
    h('h2', { class: 'tieu-de-tao' }, 'Tạo ảnh'),
    h('label', { for: 'o-ta', class: 'nhan-o' }, 'Tả ảnh anh muốn vẽ'), oTa,
    h('div', { class: 'hang-nut-phu-tao' },
      h('button', { type: 'button', class: 'nut', 'aria-label': 'Thêm ảnh mẫu', onclick: () => oMau.click() },
        bieuTuong('them'), h('span', { class: 'chu-day' }, 'Thêm ảnh mẫu'), h('span', { class: 'chu-ngan' }, 'Ảnh mẫu')),
      h('button', { type: 'button', class: 'nut', 'aria-label': 'Nhờ AI viết lại lời tả', onclick: () => vietLai() },
        bieuTuong('tro-ly'), h('span', { class: 'chu-day' }, 'Nhờ AI viết lại lời tả'), h('span', { class: 'chu-ngan' }, 'AI viết lại'))),
    vungViet, vungMau, oMau,
    h('div', { class: 'hang-o-xo', id: 'o-xo-anh' }),
    vungLoiModel,
    h('div', { class: 'hang-nut' }, nutTao));
  const phai = h('section', { class: 'the' }, h('h2', {}, 'Kết quả'), ketQua);
  cho.replaceChildren(h('div', { class: 'hai-cot' }, trai, phai));

  nguCanh.datNutPhu(h('button', { type: 'button', class: 'nut', 'data-bam': 'lich-su', onclick: () => lichSu() },
    bieuTuong('lich-su'), 'Lịch sử ảnh'));

  function trangThai(tt, ...con) { ketQua.dataset.trangThai = tt; ketQua.replaceChildren(...con.filter(Boolean)); }
  trangThai('trong', trong('Chưa có ảnh nào. Tả ảnh rồi bấm Tạo.'));

  // Có ảnh mẫu thì ô xổ hiện danh sách sửa ảnh, bỏ mẫu thì quay lại
  // danh sách tạo ảnh; lựa chọn của từng danh sách được giữ riêng.
  function veOXoModel() {
    const vung = trai.querySelector('#o-xo-anh');
    if (!vung || !oKho) return;
    vung.replaceChildren((mau ? cmSua : cmAnh).el, oKho, oSo);
    if (!daNapModel) return;
    const thieuModel = !(mau ? models.sua : models.anh).length;
    nutTao.disabled = dangTao || thieuModel;
    vungLoiModel.replaceChildren();
    if (thieuModel) {
      vungLoiModel.replaceChildren(h('p', { class: 'chu-phu' }, mau ? 'Chưa có trên bản này: chưa nơi nào nhận sửa ảnh' : 'Chưa có trên bản này: chưa nơi nào nhận tạo ảnh'));
    }
  }

  async function napModel() {
    daNapModel = false; nutTao.disabled = true;
    vungLoiModel.replaceChildren();
    try {
      [models.anh, models.sua, models.chat] = await Promise.all([
        Promise.resolve(dsModel('anh')), Promise.resolve(dsModel('anh_sua')), Promise.resolve(dsModel('chat'))]);
    } catch (e) {
      // Lỗi mạng không phải thiếu tính năng: hiện lỗi kèm Thử lại,
      // khoá nút Tạo tới khi tải được danh sách nhà cung cấp.
      if (!song) return;
      nutTao.disabled = true;
      vungLoiModel.replaceChildren(baoLoi(e, () => napModel()));
      return;
    }
    if (!song) return;
    await Promise.all([cmAnh.nap(models.anh), cmSua.nap(models.sua)]);
    if (!song) return;
    daNapModel = true;
    oKho = oXo({ nhan: 'Khổ ảnh', muc: [
      { gt: '1536x1024', chu: 'Ngang 1536x1024' }, { gt: '1024x1024', chu: 'Vuông 1024x1024' }, { gt: '1024x1536', chu: 'Dọc 1024x1536' }], gt: '1536x1024' });
    oSo = oXo({ nhan: 'Số ảnh', muc: [1, 2, 3, 4].map((n) => ({ gt: String(n), chu: String(n) })), gt: '1' });
    veOXoModel();
  }
  napModel();

  async function vietLai() {
    const taGoc = oTa.value, ta = taGoc.trim();
    if (!ta) { toast('Anh tả ảnh trước đã.'); oTa.focus(); return; }
    const m = models.chat.find((x) => !laAiNha(x.id));
    if (!m) { toast('Chưa có model chat nào ngoài AI trong nhà để viết lại.'); return; }
    const p = ++phienViet; acViet?.abort(); acViet = new AbortController();
    let chu = '';
    vungViet.replaceChildren(
      h('span', { role: 'status' }, 'Đang viết lại lời tả…'),
      h('button', { type: 'button', class: 'nut', 'data-bam': 'dung-viet',
        onclick: () => { phienViet++; acViet?.abort(); vungViet.replaceChildren(); } },
        bieuTuong('dung'), 'Dừng'));
    try {
      await chat({ model: m.id, signal: acViet.signal,
        tin: [{ role: 'user', content: 'Viết lại lời tả ảnh sau cho rõ và giàu chi tiết, chỉ trả lời tả mới, không giải thích:\n' + ta }],
        chu: (phan) => { chu += phan; } });
      if (!song || p !== phienViet) return;
      if (chu.trim()) {
        // Chỉ ghi đè khi ô tả chưa bị sửa trong lúc chờ.
        if (oTa.value === taGoc) { oTa.value = chu.trim(); toast('Đã viết lại lời tả.'); }
        else toast('Anh vừa sửa lời tả nên em giữ nguyên chữ của anh.');
      }
    } catch (e) { if (song && p === phienViet && e?.name !== 'AbortError') toast(e.message || 'Không viết lại được.'); }
    finally { if (p === phienViet) vungViet.replaceChildren(); }
  }

  function dungHen() { if (hen) { clearInterval(hen); hen = null; } }
  // Dừng việc đang vẽ và bật lại nút Tạo ngay, kể cả khi kết quả cũ
  // về muộn cũng không ghi đè nữa.
  function dungTao(baoDaDung = true) {
    phien++; ac?.abort(); dungHen(); dangTao = false;
    nutTao.disabled = !daNapModel || !(mau ? models.sua : models.anh).length;
    if (baoDaDung) trangThai('trong', trong('Đã dừng vẽ.'));
  }
  function dangChay(batDau) {
    const giay = h('span', {}, 'đã 0 giây');
    hen = setInterval(() => { giay.textContent = `đã ${Math.floor((Date.now() - batDau) / 1000)} giây`; }, 500);
    trangThai('dang',
      h('div', { class: 'thanh-chay', role: 'progressbar', 'aria-label': 'Đang vẽ' }, h('div', { class: 'thanh-chay-trong' })),
      h('p', {}, 'Đang vẽ… ', giay),
      h('button', { type: 'button', class: 'nut', 'data-bam': 'dung-tao', onclick: () => dungTao() },
        bieuTuong('dung'), 'Dừng'));
  }

  async function tao(suaTu = null, banChup = null) {
    if (!daNapModel) { toast('Đang tải danh sách model, anh chờ một chút nhé.'); return; }
    const ta = banChup ? banChup.ta : oTa.value.trim();
    if (!ta) { toast('Anh tả ảnh trước đã.'); oTa.focus(); return; }
    const tepMau = banChup ? banChup.tepMau : suaTu || mau;
    // Sửa ảnh dùng nơi người dùng đã chọn trong danh sách sửa ảnh.
    const model = banChup ? banChup.model : (tepMau ? cmSua : cmAnh).lay().model;
    if (!model) { toast(tepMau ? 'Chưa nơi nào nhận sửa ảnh.' : 'Chưa nơi nào nhận tạo ảnh.'); return; }
    const yeuCau = banChup || { ta, tepMau, model, sua: !!tepMau, n: giaTri(oSo) || '1', size: giaTri(oKho) };
    const p = ++phien; ac?.abort(); ac = new AbortController();
    const batDau = Date.now(); dangTao = true; dangChay(batDau); nutTao.disabled = true;
    try {
      let j;
      if (yeuCau.sua) {
        const fd = new FormData();
        fd.append('image', tepMau); fd.append('prompt', ta); fd.append('model', model);
        fd.append('n', yeuCau.n); fd.append('size', yeuCau.size);
        const r = await guiForm('v1/images/edits', fd, ac.signal);
        j = await r.json().catch(() => null);
      } else {
        const r = await goiV1('v1/images/generations',
          { model, prompt: ta, n: Number(yeuCau.n), size: yeuCau.size, response_format: 'b64_json' }, ac.signal);
        j = await r.json();
      }
      if (p !== phien) return;
      const dsAnh = [];
      let soLoi = 0, loiAnh = null;
      for (const x of (j?.data || [])) {
        if (p !== phien) return;
        try {
          let blob;
          if (x?.b64_json) {
            const kq = blobTuB64(x.b64_json);
            blob = kq instanceof Blob ? kq : kq.blob;
          } else if (x?.url && window.Khung?.lienKetAnToan?.(x.url)) {
            const r2 = await fetch(x.url, { signal: ac.signal });
            if (!r2.ok) throw new Error(`Không tải được ảnh (HTTP ${r2.status}).`);
            blob = await r2.blob();
          } else throw new Error('Dữ liệu trả về không phải ảnh hợp lệ.');
          const mime = blob.type.split(';')[0].trim();
          if (!blob.size || (mime && mime !== 'application/octet-stream' && !mime.startsWith('image/'))) throw new Error('Dữ liệu trả về không phải ảnh hợp lệ.');
          const img = new Image();
          img.src = URL.createObjectURL(blob);
          try { await img.decode(); }
          catch (e) { throw new Error('Không đọc được ảnh trả về.'); }
          finally { URL.revokeObjectURL(img.src); }
          if (p !== phien) return;
          if (!mime || mime === 'application/octet-stream') {
            const dau = String.fromCharCode(...new Uint8Array(await blob.slice(0, 16).arrayBuffer()));
            let kieu;
            if (dau.startsWith('\x89PNG\r\n\x1a\n')) kieu = 'image/png';
            else if (dau.startsWith('\xff\xd8\xff')) kieu = 'image/jpeg';
            else if (dau.startsWith('RIFF') && dau.slice(8, 12) === 'WEBP') kieu = 'image/webp';
            else if (dau.startsWith('GIF87a') || dau.startsWith('GIF89a')) kieu = 'image/gif';
            else if (dau.slice(4, 12) === 'ftypavif' || dau.slice(4, 12) === 'ftypavis') kieu = 'image/avif';
            else if (dau.startsWith('BM')) kieu = 'image/bmp';
            else throw new Error('Không xác định được kiểu ảnh trả về.');
            blob = blob.slice(0, blob.size, kieu);
          }
          dsAnh.push({ blob, kieu: blob.type });
        } catch (e) {
          if (p !== phien || ac.signal.aborted) return;
          soLoi++;
          loiAnh = e;
        }
      }
      if (p !== phien) return;
      if (!dsAnh.length) throw loiAnh || new Error('Máy chủ không trả ảnh nào.');
      const giayVe = Math.max(1, Math.round((Date.now() - batDau) / 1000));
      anhDs = [];
      for (const a of dsAnh) {
        const duoi = (a.kieu.split('/')[1] || 'png').replace('jpeg', 'jpg');
        const ten = tenAnh(duoi);
        const muc = { loai: 'anh', ten, luc: Date.now(), blob: a.blob, kieu: a.kieu, du: { ta, giayVe } };
        try { muc.id = (await kho.them(muc))?.id || muc.id; } catch (e) { toast(e.message || 'Không lưu được vào kho trên máy này.'); }
        if (p !== phien) return;
        anhDs.push(muc);
      }
      if (p !== phien) return;
      chon = 0; veKetQua();
      if (soLoi) toast(`Có ${soLoi} ảnh lỗi, đã giữ lại ${dsAnh.length} ảnh hợp lệ.`);
    } catch (e) {
      if (p !== phien || e?.name === 'AbortError') return;
      trangThai('loi', baoLoi(e, () => tao(null, yeuCau)));
    } finally { if (p === phien) { dungHen(); dangTao = false; nutTao.disabled = !daNapModel || !(mau ? models.sua : models.anh).length; } }
  }

  function moXemAnh() {
    popupAnh?.dong();
    popupAnh = xemAnh({
      ds: anhDs.map((x, i) => ({ src: urls[i], ten: x.ten })), viTri: chon,
      chan: (i) => h('div', { class: 'hang-nut' },
        h('button', { type: 'button', class: 'nut', onclick: () => taiBlob(anhDs[i].blob, anhDs[i].ten) }, bieuTuong('tai-ve'), 'Tải về')),
      khiDong: (i, daDiChuyen) => {
        popupAnh = null;
        if (song && daDiChuyen) {
          chon = i; veKetQua();
          // veKetQua thay phần tử cũ nên đặt lại tiêu điểm vào ảnh mới.
          requestAnimationFrame(() => ketQua.querySelector('button')?.focus());
        }
      },
    });
  }

  function veKetQua() {
    urls.forEach((u) => URL.revokeObjectURL(u)); urls = anhDs.map((a) => URL.createObjectURL(a.blob));
    const a = anhDs[chon]; if (!a) return;
    const img = h('img', { src: urls[chon], alt: a.du?.ta || a.ten, class: 'anh-kq' });
    // Ảnh kết quả là nút thật: Tab tới rồi Enter hoặc Space cũng mở được.
    const nutAnh = h('button', { type: 'button', 'aria-label': 'Xem ảnh lớn',
      style: 'border:0;background:transparent;padding:0;cursor:zoom-in;width:100%',
      onclick: () => moXemAnh() }, img);
    trangThai('xong', nutAnh,
      anhDs.length > 1 ? h('div', { class: 'hang-anh-nho' },
        ...anhDs.map((x, i) => h('button', { type: 'button', class: 'nut' + (i === chon ? ' nut-chinh' : ''), 'aria-label': `Ảnh ${i + 1}`,
          onclick: () => { chon = i; veKetQua(); } },
          h('img', { src: urls[i], alt: '', style: 'width:64px;height:64px;object-fit:cover;border-radius:8px' })))) : null,
      h('p', {}, a.ten, a.du?.giayVe ? h('span', { class: 'chu-phu' }, ` · vẽ trong ${a.du.giayVe} giây`) : null),
      h('div', { class: 'hang-nut' },
        h('button', { type: 'button', class: 'nut', onclick: () => taiBlob(a.blob, a.ten) }, bieuTuong('tai-ve'), 'Tải về'),
        h('button', { type: 'button', class: 'nut', onclick: () => {
          // Chuyển ảnh thành ảnh mẫu và hiện danh sách sửa ảnh để
          // người dùng chọn nhà cung cấp trước khi gửi.
          mau = new File([a.blob], a.ten, { type: a.kieu });
          if (mauUrl) URL.revokeObjectURL(mauUrl);
          mauUrl = URL.createObjectURL(mau);
          veMau(); veOXoModel();
          toast('Đã đặt làm ảnh mẫu. Anh chọn model sửa ảnh rồi bấm Tạo.');
          oTa.focus();
        } }, bieuTuong('anh'), 'Sửa ảnh này'),
        h('button', { type: 'button', class: 'nut', onclick: () => tao() }, bieuTuong('lap'), 'Vẽ lại')));
  }

  async function lichSu() {
    const khoaLoc = 'tro-ly-lich-su-anh';
    const nho = nguCanh.docLoc(khoaLoc) || {};
    const oTim = h('input', { type: 'search', class: 'o-nhap', placeholder: 'Tìm ảnh…', 'aria-label': 'Tìm ảnh' });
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
    const bang = bangPhai({ ten: 'Lịch sử ảnh', than });
    bp = bang;
    const urlLs = [];
    urlLsHienTai.push(urlLs);
    const thuHoiLs = () => { urlLs.forEach((u) => URL.revokeObjectURL(u)); urlLs.length = 0; };
    bang.phanTu?.addEventListener?.('close', thuHoiLs);
    const conMo = () => song && phienDoc === phienLs && bang.phanTu?.isConnected;
    let vungCuon = than.querySelector('.ls-than');
    while (vungCuon !== bang.phanTu && !/auto|scroll/.test(getComputedStyle(vungCuon).overflowY)) vungCuon = vungCuon.parentElement;
    vungCuon.addEventListener('scroll', () => {
      if (conMo()) { cuon = vungCuon.scrollTop; luuLoc(); }
    });
    let ds = [];
    try { ds = await kho.ds('anh'); } catch (e) { if (conMo()) than.querySelector('.ls-than').replaceChildren(baoLoi(e, lichSu)); return; }
    if (!conMo()) return;
    function ve() {
      if (!conMo()) return;
      thuHoiLs();
      const tu = loc === 'hom-nay' ? new Date().setHours(0, 0, 0, 0) : loc === 'tat-ca' ? 0 : Date.now() - Number(loc) * 864e5;
      const q = window.Khung?.boDau?.(oTim.value) || oTim.value.toLowerCase();
      const locDs = ds.filter((m) => m.luc >= tu && (!q || (window.Khung?.boDau?.(m.ten + ' ' + (m.du?.ta || '')) || '').includes(q)));
      const vung = than.querySelector('.ls-than');
      requestAnimationFrame(() => { if (conMo()) vungCuon.scrollTop = cuon; });
      if (!locDs.length) { vung.replaceChildren(trong('Chưa có ảnh nào trong khoảng này.')); return; }
      vung.replaceChildren(...nhom(locDs).flatMap(({ nhan, muc }) => [
        h('h3', {}, nhan),
        h('div', { style: 'display:grid;grid-template-columns:1fr 1fr;gap:12px' }, ...muc.map((m) => {
          const u = URL.createObjectURL(m.blob); urlLs.push(u);
          return h('button', { type: 'button', class: 'the-anh-ls', 'data-muc': '', 'data-loai': 'anh',
            onclick: () => {
              // Chọn ảnh cũ thì dừng việc đang vẽ, không để nó đè lên.
              if (dangTao) dungTao(false);
              popupAnh?.dong();
              anhDs = [m]; chon = 0; veKetQua(); bp?.dong();
            } },
            h('img', { src: u, alt: m.du?.ta || m.ten, style: 'width:100%;aspect-ratio:1/1;aspect-ratio:4/3;object-fit:cover;border-radius:12px' }),
            h('span', {}, m.ten), h('span', { class: 'chu-phu' }, dinhDangNgay(m.luc)));
        })),
      ]), h('button', { type: 'button', class: 'nut', onclick: () => { bp?.dong(); nguCanh.di('#/tro-ly/thu-vien/anh'); } }, 'Xem tất cả trong Thư viện'));
    }
    ve();
  }

  return () => {
    song = false; phien++; phienViet++;
    ac?.abort(); acViet?.abort(); dungHen();
    cmAnh.don(); cmSua.don();
    popupAnh?.dong(); popupAnh = null;
    bp?.dong?.();
    phienLs++; urlLsHienTai.forEach((ds) => ds.forEach((u) => URL.revokeObjectURL(u))); urlLsHienTai = [];
    urls.forEach((u) => URL.revokeObjectURL(u));
    if (mauUrl) URL.revokeObjectURL(mauUrl);
  };
}
