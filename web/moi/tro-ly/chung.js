// Dùng chung cho trang Trợ lý: gọi AI và kho lưu trên máy này.
const K = () => window.Khung;
const MODEL_NHA = 'tro-ly/nha';
// AI local: mọi model chạy trong nhà, giữ nguyên tên. Có bao nhiêu cái thì cái nào cũng dùng đủ chức năng của nhà như nhau, vì câu hỏi
// đi qua trợ lý; giới hạn nằm ở tài khoản và kênh, máy chủ xét. `tro-ly/nha` chỉ là đường gọi, không hiện thành một model.
const aiNha = new Map();
export const laAiNha = (id) => id === MODEL_NHA || aiNha.has(id);
async function ganAiNha(ds) {
  const coTroLy = ds.some((m) => m.id === MODEL_NHA);
  for (const m of ds) if (m.trong_nha === true) aiNha.set(m.id, true); else aiNha.delete(m.id);
  if (!aiNha.size && coTroLy) {
    // Máy chủ chưa đánh dấu model trong nhà: chỉ biết model trợ lý đang dùng.
    try {
      const { j } = await K().goi('api/modules/tro-ly/cau-hinh');
      const id = j && j.gia_tri && j.gia_tri.model;
      if (ds.some((m) => m.id === id)) aiNha.set(id, false);
    } catch (e) { /* không đọc được cài đặt: giữ dòng của trợ lý */ }
  }
  return aiNha.size ? ds.filter((m) => m.id !== MODEL_NHA) : ds;
}
let nguoiHienTai = '';
export function datNguoi(id) { nguoiHienTai = id ? String(id) : ''; }
export function layNguoi() { return nguoiHienTai; }

export function nhanModel(m) {
  if (!m) return '';
  return (typeof m === 'string') ? m : (m.nhan || m.id || '');
}

let demModel = null;
export async function dsModel(khaNang) {
  if (!demModel) {
    demModel = (async () => {
      const { j } = await K().goi('v1/models');
      const ds = (j && Array.isArray(j.data)) ? j.data : [];
      return ganAiNha(ds.filter((m) => m && typeof m.id === 'string'));
    })();
    demModel.catch(() => { demModel = null; });
  }
  const tatCa = await demModel;
  const ds = tatCa.filter((m) => Array.isArray(m.kha_nang) && m.kha_nang.includes(khaNang));
  if (khaNang === 'chat') {
    ds.sort((a, b) => laAiNha(b.id) - laAiNha(a.id));
  }
  return ds;
}

async function csrf() {
  let c = K().layCsrf();
  if (!c) {
    const toi = await K().napToi();
    if (toi && toi.csrf) c = toi.csrf;
    if (toi && !nguoiHienTai) datNguoi(toi.id || toi.email || '');
  }
  return c;
}

async function kiemPhanHoi(r) {
  if (r.ok) return r;
  let j = null;
  try { j = await r.clone().json(); } catch (e) { j = null; }
  const code = j && j.error && j.error.code;
  // Chỉ phiên đăng nhập hết hiệu lực mới chuyển sang đăng nhập;
  // 401 invalid_api_key là khoá nhà cung cấp hỏng, báo tại chỗ để
  // giữ nguyên nội dung đang soạn.
  if (r.status === 401 && code === 'unauthorized') {
    K().chuyenDangNhap();
  }
  throw K().taoLoi(K().thongDiep(j, r.status), r.status, code);
}

export async function goiV1(duong, than, signal) {
  const hd = { 'Content-Type': 'application/json' };
  const c = await csrf();
  if (c) hd['X-CSRF-Token'] = c;
  const r = await fetch(duong, {
    method: 'POST', headers: hd, body: JSON.stringify(than),
    cache: 'no-store', credentials: 'same-origin', signal,
  });
  return kiemPhanHoi(r);
}

export async function guiForm(duong, form, signal) {
  const hd = {};
  const c = await csrf();
  if (c) hd['X-CSRF-Token'] = c;
  const r = await fetch(duong, {
    method: 'POST', headers: hd, body: form,
    cache: 'no-store', credentials: 'same-origin', signal,
  });
  return kiemPhanHoi(r);
}

export async function layV1(duong, signal) {
  const r = await fetch(duong, { credentials: 'same-origin', cache: 'no-store', signal });
  return kiemPhanHoi(r);
}

export function tinGio() {
  const chon = {
    weekday: 'long', day: '2-digit', month: '2-digit', year: 'numeric',
    hour: '2-digit', minute: '2-digit', hourCycle: 'h23', timeZoneName: 'longOffset',
  };
  const dd = new Intl.DateTimeFormat('vi-VN', chon);
  const tz = dd.resolvedOptions().timeZone || 'UTC';
  const p = {};
  for (const x of dd.formatToParts(new Date())) p[x.type] = x.value;
  return {
    role: 'system',
    content: 'Giờ hiện tại theo múi giờ của người dùng (' + tz + ', ' + p.timeZoneName + '): '
      + p.hour + ':' + p.minute + ', ' + p.weekday + ' ngày ' + p.day + '/' + p.month + '/' + p.year
      + '. Hỏi giờ, ngày, thứ thì dùng đúng giá trị này — không tự đoán, không tự tính sang múi giờ khác.',
  };
}

function chuTuNoiDung(c) {
  if (typeof c === 'string') return c;
  if (Array.isArray(c)) return c.map((p) => (typeof p === 'string' ? p : (p && (p.text || p.content)) || '')).join('');
  return '';
}

// tin: [{role, content, riengTu?}]. Lượt của AI trong nhà (riengTu) không gửi sang model khác.
// muc: mức suy nghĩ kiểu B; không có thì không gửi reasoning_effort.
export async function chat({ model, tin, signal, chu, muc }) {
  const loc = (tin || []).filter((t) => laAiNha(model) || !t.riengTu)
    .map((t) => ({ role: t.role, content: t.content }));
  let viTri = -1;
  for (let i = loc.length - 1; i >= 0; i--) if (loc[i].role === 'user') { viTri = i; break; }
  if (viTri >= 0) loc.splice(viTri, 0, tinGio());
  // Trợ lý chỉ đọc chữ: câu kèm ảnh, tệp thì hỏi thẳng model trong nhà đó.
  const quaTroLy = laAiNha(model) && typeof loc.at(-1)?.content === 'string';
  // Máy chủ đã đánh dấu trong nhà thì gửi thẳng mã thật; máy chủ cũ mới đi qua mã trợ lý.
  const than = { model: quaTroLy && aiNha.get(model) !== true ? MODEL_NHA : model, stream: true, messages: loc };
  if (muc) than.reasoning_effort = muc;
  const r = await goiV1('v1/chat/completions', than, signal);
  const kieu = (r.headers.get('content-type') || '').toLowerCase();
  let tong = '';
  const phat = (phan) => { if (phan) { tong += phan; if (chu) chu(phan); } };
  if (!kieu.includes('text/event-stream') || !r.body) {
    const text = await r.text();
    let c = text.trim();
    if (kieu.includes('json') || c.startsWith('{')) {
      const j = JSON.parse(text);
      if (j && j.error) throw K().taoLoi(j.error.message || 'Dịch vụ báo lỗi', 0, j.error.code);
      const lua = j && j.choices && j.choices[0];
      c = chuTuNoiDung(lua && ((lua.message && lua.message.content) || (lua.delta && lua.delta.content)));
    }
    phat(c);
    return tong;
  }
  const doc = r.body.getReader();
  const giai = new TextDecoder();
  let dem = '';
  const xuLyDong = (dong) => {
    const s = dong.trim();
    if (!s.startsWith('data:')) return;
    const du = s.slice(5).trim();
    if (!du || du === '[DONE]') return;
    let j;
    try { j = JSON.parse(du); } catch (e) { return; }
    if (j && j.error) throw K().taoLoi(j.error.message || 'Dịch vụ báo lỗi', 0, j.error.code);
    const lua = j && j.choices && j.choices[0];
    phat(chuTuNoiDung(lua && ((lua.delta && lua.delta.content) || (lua.message && lua.message.content))));
  };
  for (;;) {
    const { done, value } = await doc.read();
    if (done) break;
    dem += giai.decode(value, { stream: true });
    let i;
    while ((i = dem.indexOf('\n')) >= 0) {
      xuLyDong(dem.slice(0, i));
      dem = dem.slice(i + 1);
    }
  }
  dem += giai.decode();
  if (dem.trim()) xuLyDong(dem);
  return tong;
}

// ---------- Kho trên máy này (IndexedDB) ----------
const TEN_KHO = 'web2api_kho';
let khoMo = null;
function moKho() {
  if (khoMo) return khoMo;
  khoMo = new Promise((ok, hong) => {
    if (!window.indexedDB) { hong(new Error('Trình duyệt không cho lưu trên máy này.')); return; }
    const yc = indexedDB.open(TEN_KHO, 1);
    yc.onupgradeneeded = () => {
      const db = yc.result;
      if (!db.objectStoreNames.contains('muc')) {
        const bang = db.createObjectStore('muc', { keyPath: 'id' });
        bang.createIndex('nguoi_loai', ['nguoi', 'loai'], { unique: false });
      }
    };
    yc.onsuccess = () => ok(yc.result);
    yc.onerror = () => hong(new Error('Trình duyệt chặn lưu trên máy này, kết quả vẫn hiện nhưng không lưu được.'));
    yc.onblocked = () => hong(new Error('Kho trên máy này đang bị một thẻ khác giữ, thử đóng thẻ đó rồi tải lại.'));
  });
  khoMo.catch(() => { khoMo = null; });
  return khoMo;
}

async function nguoi() {
  if (!nguoiHienTai) {
    const toi = await K().napToi();
    if (toi) datNguoi(toi.id || toi.email || '');
  }
  // Chưa rõ người dùng thì không đọc, không ghi kho: dữ liệu dưới mã
  // rỗng sẽ lẫn giữa các phiên và người dùng khác nhau.
  if (!nguoiHienTai) throw new Error('Chưa xác định được người dùng. Đăng nhập lại rồi thử nhé.');
  return nguoiHienTai;
}

function loiKho(e) {
  if (e && (e.name === 'QuotaExceededError')) {
    return new Error('Máy này hết chỗ lưu, xoá bớt mục cũ trong Thư viện rồi thử lại.');
  }
  return (e instanceof Error && e.message) ? e
    : new Error('Không lưu được trên máy này, kết quả vẫn hiện nhưng sẽ mất khi tải lại trang.');
}

async function giaoDich(cheDo, lam) {
  const db = await moKho();
  return new Promise((ok, hong) => {
    const tx = db.transaction('muc', cheDo);
    const bang = tx.objectStore('muc');
    let ketQua;
    try { ketQua = lam(bang); } catch (e) { hong(loiKho(e)); return; }
    tx.oncomplete = () => ok(ketQua && ketQua.result !== undefined ? ketQua.result : ketQua);
    tx.onerror = () => hong(loiKho(tx.error));
    tx.onabort = () => hong(loiKho(tx.error));
  });
}

// Đọc, kiểm chủ từng mục và xoá trong cùng một giao dịch ghi: có mục
// không thuộc người hiện tại thì huỷ cả giao dịch, không xoá mục nào.
async function xoaCuaNguoi(dsId) {
  const ai = await nguoi();
  const db = await moKho();
  return new Promise((ok, hong) => {
    const tx = db.transaction('muc', 'readwrite');
    const bang = tx.objectStore('muc');
    let loi = null;
    let conCho = dsId.length;
    if (!conCho) { tx.oncomplete = () => ok(); return; }
    for (const id of dsId) {
      const yc = bang.get(id);
      yc.onsuccess = () => {
        if (loi) return;
        const ban = yc.result;
        if (!ban || ban.nguoi !== ai) {
          loi = new Error('Mục này không thuộc tài khoản đang đăng nhập nên không xoá được.');
          tx.abort();
          return;
        }
        if (--conCho === 0) dsId.forEach((ma) => bang.delete(ma));
      };
      yc.onerror = () => { if (!loi) loi = loiKho(tx.error || yc.error); };
    }
    tx.oncomplete = () => ok();
    tx.onabort = () => hong(loi || loiKho(tx.error));
    tx.onerror = () => { if (!loi) loi = loiKho(tx.error); };
  });
}

export const kho = {
  async them(muc) {
    const ban = {
      id: muc.id || (Date.now().toString(36) + Math.random().toString(36).slice(2, 10)),
      loai: muc.loai, ten: muc.ten || '', luc: muc.luc || Date.now(),
      blob: muc.blob || null, kieu: muc.kieu || (muc.blob && muc.blob.type) || '',
      nguoi: await nguoi(), du: muc.du || {},
    };
    await giaoDich('readwrite', (bang) => bang.add(ban));
    return ban;
  },
  // Đọc, kiểm chủ và ghi trong cùng một giao dịch: thẻ khác vừa xoá
  // mục thì put không tạo lại mục đã xoá.
  async sua(id, thay) {
    const ai = await nguoi();
    const db = await moKho();
    return new Promise((ok, hong) => {
      const tx = db.transaction('muc', 'readwrite');
      const bang = tx.objectStore('muc');
      let ban = null;
      let loi = null;
      const yc = bang.get(id);
      yc.onsuccess = () => {
        const cu = yc.result;
        if (!cu || cu.nguoi !== ai) {
          loi = new Error('Mục này không còn trong kho trên máy này.');
          tx.abort();
          return;
        }
        ban = Object.assign({}, cu, thay, { id: cu.id, nguoi: cu.nguoi });
        bang.put(ban);
      };
      yc.onerror = () => { loi = loiKho(tx.error || yc.error); };
      tx.oncomplete = () => ok(ban);
      tx.onabort = () => hong(loi || loiKho(tx.error));
      tx.onerror = () => { if (!loi) loi = loiKho(tx.error); };
    });
  },
  // Một giao dịch: hoặc xoá hết mục của chính người này, hoặc không mất mục nào.
  async xoaNhieu(ds) { await xoaCuaNguoi(ds || []); },
  async xoa(id) { await xoaCuaNguoi([id]); },
  async lay(id) {
    const ban = await giaoDich('readonly', (bang) => bang.get(id));
    if (!ban || ban.nguoi !== (await nguoi())) return null;
    return ban;
  },
  async ds(loai) {
    const ai = await nguoi();
    const ds = await giaoDich('readonly', (bang) =>
      bang.index('nguoi_loai').getAll(IDBKeyRange.only([ai, loai])));
    return (ds || []).sort((a, b) => b.luc - a.luc);
  },
};

// ---------- Tiện ích ----------
export function dinhDangNgay(luc) {
  const d = new Date(luc);
  const homNay = new Date(); homNay.setHours(0, 0, 0, 0);
  const ngay = new Date(d); ngay.setHours(0, 0, 0, 0);
  const chenh = Math.round((homNay - ngay) / 86400000);
  const gio = d.toLocaleTimeString('vi-VN', { hour: '2-digit', minute: '2-digit', hourCycle: 'h23' });
  if (chenh === 0) return 'Hôm nay ' + gio;
  if (chenh === 1) return 'Hôm qua ' + gio;
  return d.toLocaleDateString('vi-VN') + ' ' + gio;
}

export function nhomTheoNgay(ds) {
  const nhom = new Map();
  for (const muc of ds || []) {
    const d = new Date(muc.luc);
    const homNay = new Date(); homNay.setHours(0, 0, 0, 0);
    const ngay = new Date(d); ngay.setHours(0, 0, 0, 0);
    const chenh = Math.round((homNay - ngay) / 86400000);
    const ten = chenh === 0 ? 'Hôm nay' : chenh === 1 ? 'Hôm qua'
      : d.toLocaleDateString('vi-VN', { weekday: 'long', day: '2-digit', month: '2-digit', year: 'numeric' });
    if (!nhom.has(ten)) nhom.set(ten, []);
    nhom.get(ten).push(muc);
  }
  return [...nhom.entries()].map(([ten, muc]) => ({ ten, muc }));
}

export function taiBlob(blob, ten) {
  const url = URL.createObjectURL(blob);
  const a = document.createElement('a');
  a.href = url; a.download = ten || 'tep';
  document.body.append(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 4000);
}

export function blobTuB64(b64) {
  const sach = String(b64 || '').replace(/^data:[^,]*,/, '').replace(/\s/g, '');
  const nhi = atob(sach);
  const byte = new Uint8Array(nhi.length);
  for (let i = 0; i < nhi.length; i++) byte[i] = nhi.charCodeAt(i);
  let kieu = 'application/octet-stream';
  if (byte[0] === 0x89 && byte[1] === 0x50 && byte[2] === 0x4e && byte[3] === 0x47) kieu = 'image/png';
  else if (byte[0] === 0xff && byte[1] === 0xd8 && byte[2] === 0xff) kieu = 'image/jpeg';
  else if (nhi.startsWith('GIF8')) kieu = 'image/gif';
  else if (nhi.startsWith('RIFF') && nhi.slice(8, 12) === 'WEBP') kieu = 'image/webp';
  return new Blob([byte], { type: kieu });
}

export function docTepBase64(blob, signal) {
  return new Promise((ok, hong) => {
    if (signal && signal.aborted) { hong(new DOMException('Đã dừng.', 'AbortError')); return; }
    const doc = new FileReader();
    const huy = () => doc.abort();
    const don = () => { if (signal) signal.removeEventListener('abort', huy); };
    if (signal) signal.addEventListener('abort', huy, { once: true });
    doc.onload = () => { don(); ok(String(doc.result || '').split(',')[1] || ''); };
    doc.onerror = () => { don(); hong(new Error('Không đọc được tệp này.')); };
    doc.onabort = () => { don(); hong(new DOMException('Đã dừng.', 'AbortError')); };
    doc.readAsDataURL(blob);
  });
}

export const tienIch = { dinhDangNgay, nhomTheoNgay, taiBlob, blobTuB64, docTepBase64 };
