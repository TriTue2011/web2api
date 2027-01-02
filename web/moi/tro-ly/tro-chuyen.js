// Tab Trò chuyện.
import { chonNhieu } from './chon-nhieu.js';
import { taoChonModel } from './chon-model.js';
import { h, bieuTuong, popup, bangPhai, hoi, trong, baoLoi, toast } from '../bo-phan.js';
import { dsModel, nhanModel, chat, guiForm, goiV1, kho, laAiNha, laRiengTu, docTepBase64, nhomTheoNgay, dinhDangNgay } from './chung.js';

const GOI_Y = ['Nhà có bao nhiêu đèn?', 'Hôm nay có lịch gì?', 'Ai vừa về nhà?'];
const KHOA_LICH_SU = 'tro-ly/lich-su';

export function ve(cho, nguCanh) {
  let phien = 0;
  let phienCuoc = 0; // đổi mỗi lần chuyển cuộc: việc cũ về muộn bị bỏ
  let dongTab = false;
  let ac = null;
  let dangChay = false;
  let modelChat = [];
  let modelNghe = [];
  let modelNoi = [];
  let model = '';
  let muc = ''; // mức suy nghĩ gửi kèm, rỗng là mặc định của model
  let tuDoc = false;
  let cuocId = null;
  let luot = [];
  let dinhKem = [];
  let ghiAm = null;
  let dangMoMic = false;
  let huyGhi = false;
  let phienMic = 0;
  let acMic = null;
  let tieng = null;
  let phienDoc = 0;
  let acDoc = null;
  let acTep = null;
  let dangDocTep = 0;
  let micKhaDung = false;
  const dsBangMo = new Set(); // mọi bảng phải đang mở, đóng hết khi rời tab
  const dsPopupMo = new Set(); // mọi popup lựa chọn đang mở, đóng hết khi rời tab
  let trongEl = null;

  const cm = taoChonModel({ khoa: 'chat', coMuc: true, dangVien: true, doi: (v) => { model = v.model; muc = v.muc; } });

  const khung = h('div', { class: 'khung-hoi-thoai', style: 'overflow-y:auto;flex:1;min-height:0;display:flex;flex-direction:column;gap:16px;padding:4px' });
  const vungDinhKem = h('div', { class: 'hang', style: 'display:flex;flex-wrap:wrap;gap:8px;max-width:100%;min-height:0;max-height:min(160px,25%);overflow-y:auto' });
  const oHoi = h('textarea', {
    id: 'o-hoi', rows: '1', placeholder: 'Hỏi hoặc ra lệnh…',
    'aria-label': 'Hỏi hoặc ra lệnh',
    style: 'min-width:0;min-height:44px;flex-shrink:1;resize:none;max-height:136px;overflow-y:auto',
    oninput: () => {
      oHoi.style.height = 'auto';
      oHoi.style.height = Math.min(oHoi.scrollHeight, 136) + 'px';
      capNhatThanhNhan();
    },
    onkeydown: (e) => {
      if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) { e.preventDefault(); gui(); }
    },
  });
  const tepAn = h('input', { type: 'file', multiple: true, hidden: true, 'aria-label': 'Thêm tệp hoặc ảnh', onchange: themTep });
  const nutMic = h('button', { class: 'nut nut-phu', type: 'button', 'aria-label': 'Nói để nhập', onclick: bamMic }, bieuTuong('mic'));
  nutMic.hidden = true;
  const nutGui = h('button', {
    class: 'nut nut-chinh', type: 'button', 'data-bam': 'gui', 'aria-label': 'Gửi',
    onclick: () => { if (dangChay) dung(); else gui(); },
  }, bieuTuong('gui'), 'Gửi');

  function capNhatThanhNhan() {
    const coChu = oHoi.value.trim().length > 0;
    // Đang ghi hoặc đang mở mic thì nút mic luôn bấm được để dừng,
    // kể cả khi đã gõ chữ, đính kèm tệp hay đang chờ trả lời.
    nutMic.style.display = micKhaDung ? '' : 'none';
    nutMic.setAttribute('aria-label', ghiAm ? 'Dừng ghi âm' : 'Nói để nhập');
    nutGui.disabled = !dangChay && ((!coChu && !dinhKem.length) || dangDocTep > 0);
    nutGui.style.opacity = nutGui.disabled ? '0.5' : '';
    nutGui.setAttribute('aria-label', dangChay ? 'Dừng' : 'Gửi');
  }
  const nutMoi = h('button', {
    class: 'nut nut-chinh', type: 'button', 'data-bam': 'xuong-tin-moi',
    style: 'display:none;position:absolute;left:50%;transform:translateX(-50%);bottom:8px;z-index:5',
    onclick: () => cuon(),
  }, 'Xuống tin mới');

  const thanhNhan = h('div', { class: 'thanh-nhan thanh-nhan-hai-hang', style: 'flex:0 1 auto;min-height:0;overflow-y:auto' },
    oHoi,
    h('div', { class: 'hang-duoi-nhan', style: 'flex:none;position:sticky;bottom:0;background:inherit' },
      h('button', {
        class: 'nut nut-phu', type: 'button', 'aria-label': 'Thêm tệp hoặc ảnh',
        onclick: () => tepAn.click(),
      }, bieuTuong('them')),
      cm.el,
      h('span', { class: 'cm-day' }),
      tepAn, nutMic, nutGui));
  const than = h('div', { style: 'display:flex;flex-direction:column;gap:12px;height:100%;min-height:0;position:relative;overflow-y:auto' },
    h('div', { style: 'display:flex;flex-direction:column;flex:1;min-height:0;position:relative;overflow:hidden' },
      khung, nutMoi),
    vungDinhKem, thanhNhan);
  cho.replaceChildren(than);
  try {
    const goiY = sessionStorage.getItem('web2api_goi_y');
    if (goiY) {
      oHoi.value = goiY;
      oHoi.dispatchEvent(new Event('input'));
      sessionStorage.removeItem('web2api_goi_y');
    }
  } catch (e) { /* trình duyệt chặn */ }
  capNhatThanhNhan();

  const ganCuoi = () => khung.scrollHeight - khung.scrollTop - khung.clientHeight <= 80;
  const hienNutMoi = () => { nutMoi.style.display = 'inline-flex'; };
  const anNutMoi = () => { nutMoi.style.display = 'none'; };
  function cuon() { khung.scrollTop = khung.scrollHeight; anNutMoi(); }
  khung.addEventListener('scroll', () => { if (ganCuoi()) anNutMoi(); }, { passive: true });

  // Giữ nguyên phần tử của từng lượt: chỉ thêm, thay hoặc gỡ phần tử
  // của lượt vừa đổi, không tháo tin không liên quan khỏi DOM nên
  // vùng chữ đang chọn và tiêu điểm được giữ nguyên.
  function veLuot(cuoi = false) {
    const gan = ganCuoi();
    const choCu = khung.scrollTop;
    if (!luot.length) {
      if (!trongEl) {
        trongEl = h('div', { class: 'trong-tro-chuyen' },
          h('div', { class: 'bieu-tuong-lon', 'aria-hidden': 'true' }, bieuTuong('tro-ly', 44)),
          h('h2', {}, 'Hôm nay anh cần gì?'),
          GOI_Y.map((cau) => h('button', {
            class: 'goi-y-hang', type: 'button', 'data-goi-y': cau,
            onclick: () => { oHoi.value = cau; capNhatThanhNhan(); gui(); },
          }, bieuTuong('tro-ly', 20), h('span', { class: 'chu-goi-y' }, cau),
            h('span', { class: 'mui-ten', 'aria-hidden': 'true' }, bieuTuong('phai', 18)))));
      }
      if (khung.children.length !== 1 || khung.children[0] !== trongEl) {
        khung.replaceChildren(trongEl);
      }
      anNutMoi();
      return;
    }
    const dsEl = [];
    for (const t of luot) {
      if (!t._elNguoi) {
        const kem = (t.dinhKem || []).map((d) => h('div', { class: 'chu-phu' }, d.ten));
        t._elNguoi = h('div', { class: 'tin nguoi', style: 'align-self:flex-end;max-width:85%' }, t.hoi, kem);
      }
      dsEl.push(t._elNguoi);
      if (t.tra || t.dang) {
        if (!t._elMay) {
          t._md = h('md-chu', { chu: t.tra || 'Đang trả lời…' });
          t._elMay = h('div', { class: 'tin may', style: 'align-self:flex-start;max-width:85%;display:flex;gap:10px' },
            h('span', { class: 'o-bieu-tuong' }, bieuTuong('tro-ly')), t._md);
        } else if (t._md.getAttribute('chu') !== (t.tra || 'Đang trả lời…')) {
          t._md.setAttribute('chu', t.tra || 'Đang trả lời…');
        }
        dsEl.push(t._elMay);
      }
      // Lỗi nằm trong trạng thái lượt nên vẽ lại không làm mất khối lỗi.
      if (t.loi) {
        if (!t._elLoi) {
          t._elLoi = baoLoi(t.loi, () => {
            // Thử lại bằng dữ liệu riêng của lượt lỗi và model gốc của
            // lượt đó: không ghi đè bản nháp đang soạn, nội dung từng
            // thuộc AI trong nhà không sang model khác.
            if (dangChay) { toast('Đang chờ trả lời, anh đợi lượt này xong rồi thử lại nhé.'); return; }
            const i = luot.indexOf(t);
            if (i < 0) return;
            luot.splice(i, 1);
            veLuot();
            gui({ cau: t.cauThuLai || t.hoi || '', kem: t.kemThuLai || [], model: t.model, muc: t.muc });
          });
        }
        dsEl.push(t._elLoi);
      }
    }
    // Gỡ phần tử không còn thuộc lượt nào, rồi chèn phần tử mới đúng
    // vị trí; phần tử đã đúng chỗ không bị di chuyển.
    const canGiu = new Set(dsEl);
    for (const el of [...khung.children]) if (!canGiu.has(el)) el.remove();
    dsEl.forEach((el, i) => {
      if (khung.children[i] !== el) {
        khung.insertBefore(el, khung.children[i] || null);
      }
    });
    if (cuoi || gan) cuon();
    else { khung.scrollTop = choCu; hienNutMoi(); }
  }

  function veDinhKem() {
    vungDinhKem.replaceChildren(...dinhKem.map((d, i) =>
      h('span', {
        class: 'the-nho',
        style: 'display:inline-flex;gap:6px;align-items:center;max-width:100%;min-width:0',
      },
      h('span', {
        style: 'flex:1;min-width:0;white-space:nowrap;overflow:hidden;text-overflow:ellipsis',
      }, d.ten),
      h('button', {
        class: 'nut nut-phu', type: 'button', 'aria-label': 'Bỏ ' + d.ten,
        style: 'flex:none;width:44px;min-width:44px;height:44px;padding:0',
        onclick: () => { dinhKem.splice(i, 1); veDinhKem(); capNhatThanhNhan(); },
      }, bieuTuong('dong')))));
    capNhatThanhNhan();
  }

  async function themTep() {
    const pc = phienCuoc;
    if (!acTep) acTep = new AbortController();
    const tinHieu = acTep.signal;
    const dsTep = Array.from(tepAn.files);
    tepAn.value = '';
    dangDocTep++;
    capNhatThanhNhan();
    try {
      for (const tep of dsTep) {
        try {
          const b64 = await docTepBase64(tep, tinHieu);
          // Đã chuyển cuộc trong lúc đọc: tệp của cuộc cũ không sang cuộc mới.
          if (pc !== phienCuoc || dongTab) return;
          dinhKem.push({ ten: tep.name, kieu: tep.type || 'application/octet-stream', duLieu: 'data:' + (tep.type || 'application/octet-stream') + ';base64,' + b64 });
        } catch (e) {
          if (pc !== phienCuoc || dongTab || (e && e.name === 'AbortError')) return;
          toast(e.message);
        }
      }
    } finally {
      if (pc === phienCuoc && !dongTab) {
        dangDocTep--;
        veDinhKem();
      }
    }
  }

  async function luuCuoc() {
    if (!luot.length) return;
    const pc = phienCuoc;
    const idLuc = cuocId;
    // Lưu cả tên tệp đính kèm để mở lại vẫn thấy đã gửi gì.
    const du = {
      luot: luot.map((t) => ({
        hoi: t.hoi, tra: t.tra, model: t.model, riengTu: t.riengTu,
        dinhKem: (t.dinhKem || []).map((d) => ({ ten: d.ten, kieu: d.kieu })),
      })),
    };
    try {
      // Cập nhật nội dung không đổi tên đã lưu (kể cả tên người dùng đặt).
      if (idLuc) await kho.sua(idLuc, { luc: Date.now(), du });
      else {
        const ten = (luot[0].hoi || (luot[0].dinhKem && luot[0].dinhKem[0] && luot[0].dinhKem[0].ten) || 'Cuộc trò chuyện').slice(0, 80);
        const ban = await kho.them({ loai: 'chat', ten, du });
        // Chỉ nhận mã khi vẫn ở đúng cuộc chưa có mã này.
        if (pc === phienCuoc && cuocId === idLuc) cuocId = ban.id;
      }
    } catch (e) { toast(e.message); }
  }

  function dung() { if (ac) ac.abort(); }

  // Dừng đọc tiếng: huỷ yêu cầu đang chờ, dừng phát, thu hồi blob.
  function dungDoc() {
    phienDoc++;
    if (acDoc) acDoc.abort();
    acDoc = null;
    if (tieng) {
      const cu = tieng;
      tieng = null;
      cu.pause();
      URL.revokeObjectURL(cu.src);
    }
  }

  async function docThanhTieng(chu, modelTraLoi) {
    // Câu trả lời của AI trong nhà là riêng tư: không chuyển sang model
    // đọc tiếng nói khác.
    if (!tuDoc || !modelNoi.length || !chu.trim() || laAiNha(modelTraLoi)) return;
    dungDoc();
    const ph = phienDoc;
    acDoc = new AbortController();
    try {
      const r = await goiV1('v1/audio/speech', { model: modelNoi[0].id, input: chu }, acDoc.signal);
      const blob = await r.blob();
      if (ph !== phienDoc || !tuDoc || dongTab) return;
      tieng = new Audio(URL.createObjectURL(blob));
      const nay = tieng;
      nay.onended = () => {
        if (tieng === nay) tieng = null;
        URL.revokeObjectURL(nay.src);
      };
      await nay.play();
    } catch (e) {
      if (e && e.name === 'AbortError') return;
      if (ph === phienDoc && !dongTab) toast('Không đọc được câu trả lời: ' + e.message);
    }
  }

  // Huỷ ghi âm mà không gửi nhận dạng (rời tab, chuyển cuộc).
  function huyGhiAm() {
    phienMic++;
    if (acMic) acMic.abort();
    acMic = null;
    if (ghiAm) {
      huyGhi = true;
      try { ghiAm.stop(); } catch (e) { /* đã dừng */ }
      ghiAm.stream.getTracks().forEach((t) => t.stop());
    }
  }

  // Kết thúc phiên hiện tại rồi chuyển cuộc: huỷ yêu cầu, đặt lại nút
  // gửi, bỏ đính kèm và tiếng của cuộc cũ.
  function chuyenCuoc(idMoi, luotMoi) {
    phien++;
    phienCuoc++;
    dung();
    ac = null;
    dangChay = false;
    nutGui.replaceChildren(bieuTuong('gui'), 'Gửi');
    dinhKem = [];
    dangDocTep = 0;
    veDinhKem();
    if (acTep) acTep.abort();
    acTep = null;
    huyGhiAm();
    dungDoc();
    cuocId = idMoi;
    luot = luotMoi;
    veLuot(true);
    capNhatThanhNhan();
  }

  // thuLai: {cau, kem, model} của lượt lỗi, gửi thẳng không qua ô soạn.
  async function gui(thuLai) {
    const cau = thuLai ? (thuLai.cau || '').trim() : oHoi.value.trim();
    const kem = thuLai ? (thuLai.kem || []) : dinhKem;
    const modelGui = thuLai ? thuLai.model : model;
    const mucGui = thuLai ? thuLai.muc : muc;
    if (dangChay || (!thuLai && dangDocTep > 0) || (!cau && !kem.length)) return;
    if (!modelGui) { toast('Chưa có model nào để chọn.'); return; }
    const ph = ++phien;
    if (!thuLai) {
      dinhKem = []; veDinhKem();
      oHoi.value = ''; oHoi.style.height = 'auto';
    }
    const luotMoi = { hoi: cau, tra: '', model: modelGui, riengTu: laAiNha(modelGui), muc: mucGui, dinhKem: kem, dang: true };
    luot.push(luotMoi);
    veLuot(true);
    dangChay = true;
    nutGui.replaceChildren(bieuTuong('dung'), 'Dừng');
    capNhatThanhNhan();
    ac = new AbortController();
    const tin = [];
    for (const t of luot.slice(0, -1)) {
      const riengTu = laRiengTu(t);
      tin.push({ role: 'user', content: t.hoi, riengTu });
      if (t.tra) tin.push({ role: 'assistant', content: t.tra, riengTu });
    }
    let noiDung = cau;
    if (kem.length) {
      noiDung = [{ type: 'text', text: cau }];
      for (const d of kem) {
        if (d.kieu.startsWith('image/')) noiDung.push({ type: 'image_url', image_url: { url: d.duLieu } });
        else noiDung.push({ type: 'file', file: { filename: d.ten, file_data: d.duLieu } });
      }
    }
    tin.push({ role: 'user', content: noiDung, riengTu: luotMoi.riengTu });
    try {
      await chat({
        model: modelGui, muc: mucGui, tin, signal: ac.signal,
        chu: (phan) => {
          if (ph !== phien) return;
          const gan = ganCuoi();
          luotMoi.tra += phan;
          if (luotMoi._md) luotMoi._md.setAttribute('chu', luotMoi.tra);
          if (gan) cuon(); else hienNutMoi();
        },
      });
      if (ph !== phien) return;
      if (!luotMoi.tra) luotMoi.tra = 'Model không trả chữ nào.';
      docThanhTieng(luotMoi.tra, luotMoi.model);
    } catch (e) {
      if (ph !== phien) return;
      if (e && e.name === 'AbortError') luotMoi.tra = luotMoi.tra || 'Đã dừng theo yêu cầu.';
      else {
        luotMoi.tra = luotMoi.tra || '';
        luotMoi.loi = e;
        luotMoi.cauThuLai = cau;
        luotMoi.kemThuLai = kem;
      }
    } finally {
      if (ph === phien) {
        luotMoi.dang = false;
        dangChay = false;
        ac = null;
        nutGui.replaceChildren(bieuTuong('gui'), 'Gửi');
        capNhatThanhNhan();
        veLuot();
        luuCuoc();
      }
    }
  }

  async function bamMic() {
    if (ghiAm) { ghiAm.stop(); return; }
    // Khoá ngay từ trước lần chờ đầu tiên: bấm nhanh hai lần chỉ mở
    // một phiên mic.
    if (dangMoMic || !modelNghe.length) return;
    dangMoMic = true;
    capNhatThanhNhan();
    const pm = ++phienMic;
    const pc = phienCuoc;
    let luong;
    try {
      let daHoi = false;
      try { daHoi = !!localStorage.getItem('web2api_mic_da_hoi'); } catch (e) { /* trình duyệt chặn */ }
      if (!daHoi) {
        const dongY = await hoi({
          ten: 'Gửi tiếng nói đi nhận dạng',
          chu: 'Tiếng nói sẽ được gửi tới nơi cung cấp model «' + nhanModel(modelNghe[0]) + '» để đổi thành chữ. Tiếp tục?',
          nut: 'Tiếp tục',
        });
        if (!dongY || dongTab || pm !== phienMic) return;
        try { localStorage.setItem('web2api_mic_da_hoi', '1'); } catch (e) { /* trình duyệt chặn */ }
      }
      try { luong = await navigator.mediaDevices.getUserMedia({ audio: true }); }
      catch (e) {
        if (!dongTab && pm === phienMic) toast('Không mở được mic. Kiểm tra quyền dùng mic của trình duyệt.');
        return;
      }
      // Đã rời tab hoặc chuyển cuộc trong lúc chờ quyền: tắt mic ngay.
      if (dongTab || pm !== phienMic || pc !== phienCuoc) {
        luong.getTracks().forEach((t) => t.stop());
        return;
      }
      const manh = [];
      huyGhi = false;
      ghiAm = new MediaRecorder(luong);
      const may = ghiAm;
      may.ondataavailable = (e) => { if (e.data.size) manh.push(e.data); };
      may.onerror = (e) => {
        may.onstop = null;
        luong.getTracks().forEach((t) => t.stop());
        if (ghiAm !== may) return;
        ghiAm = null;
        nutMic.replaceChildren(bieuTuong('mic'));
        capNhatThanhNhan();
        if (!huyGhi && !dongTab && pm === phienMic) toast('Không ghi âm được: ' + ((e.error && e.error.message) || 'Lỗi bộ ghi âm.'));
      };
      may.onstop = async () => {
        luong.getTracks().forEach((t) => t.stop());
        if (ghiAm === may) ghiAm = null;
        nutMic.replaceChildren(bieuTuong('mic'));
        capNhatThanhNhan();
        // Huỷ khi rời tab/chuyển cuộc: bỏ bản ghi, không gửi nhận dạng.
        if (huyGhi || dongTab || pm !== phienMic) return;
        if (!manh.length) { toast('Không ghi âm được, thử nói lại.'); return; }
        // Kiểu thực của trình duyệt (Safari ghi MP4), đuôi tệp theo kiểu.
        const kieu = (may.mimeType || (manh[0] && manh[0].type) || 'audio/webm').split(';')[0];
        const duoi = kieu.includes('mp4') ? 'm4a' : kieu.includes('ogg') ? 'ogg'
          : kieu.includes('wav') ? 'wav' : kieu.includes('mpeg') ? 'mp3' : 'webm';
        const form = new FormData();
        form.append('model', modelNghe[0].id);
        form.append('file', new Blob(manh, { type: kieu }), 'ghi-am.' + duoi);
        acMic = new AbortController();
        try {
          const r = await guiForm('v1/audio/transcriptions', form, acMic.signal);
          const j = await r.json();
          // Kết quả của cuộc trước không nối vào câu hỏi của cuộc mới.
          if (dongTab || pm !== phienMic || pc !== phienCuoc) return;
          const chu = (j && (j.text || j.transcript)) || '';
          if (chu) { oHoi.value = (oHoi.value ? oHoi.value + ' ' : '') + chu; oHoi.dispatchEvent(new Event('input')); }
          else toast('Không nghe rõ, thử nói lại.');
        } catch (e) {
          if (e && e.name === 'AbortError') return;
          if (!dongTab && pm === phienMic) toast(e.message);
        }
      };
      may.start();
      nutMic.replaceChildren(bieuTuong('dung'));
      capNhatThanhNhan();
      toast('Đang ghi, bấm nút mic lần nữa để dừng.');
    } catch (e) {
      if (luong) luong.getTracks().forEach((t) => t.stop());
      if (!dongTab && pm === phienMic) {
        huyGhi = true;
        ghiAm = null;
        nutMic.replaceChildren(bieuTuong('mic'));
        toast('Không bắt đầu được ghi âm: ' + e.message);
      }
    } finally {
      dangMoMic = false;
      capNhatThanhNhan();
    }
  }

  function moLichSu() {
    // Nhớ từ khoá tìm và vị trí cuộn của ngăn lịch sử qua cơ chế chung.
    const loc = (nguCanh && nguCanh.docLoc && nguCanh.docLoc(KHOA_LICH_SU)) || {};
    const oTim = h('input', { type: 'search', placeholder: 'Tìm cuộc trò chuyện', 'aria-label': 'Tìm cuộc trò chuyện', style: 'width:100%' });
    if (typeof loc.tim === 'string') oTim.value = loc.tim;
    const danhSach = h('div', { style: 'display:flex;flex-direction:column;gap:12px' });
    let dsHien = [];
    let lanDau = true;
    let lanChon = 0;
    const nhieu = chonNhieu({
      vung: danhSach, dsHien: () => dsHien, donVi: () => 'cuộc trò chuyện',
      khiXoa: async (bo) => {
        if (bo.some((c) => c.id === cuocId)) chuyenCuoc(null, []);
        await nap();
      },
    });
    const bang = bangPhai({
      ten: 'Lịch sử trò chuyện',
      than: h('div', { style: 'display:flex;flex-direction:column;gap:12px' },
        h('p', { class: 'chu-phu' }, 'Lưu trên máy này'),
        oTim,
        h('div', { class: 'hang-nut' }, h('button', {
          class: 'nut nut-chinh', type: 'button', style: 'flex:1',
          onclick: () => { chuyenCuoc(null, []); bang.dong(); },
        }, bieuTuong('them'), 'Cuộc mới'), nhieu.nut),
        nhieu.thanh,
        danhSach),
    });
    dsBangMo.add(bang);
    bang.phanTu.addEventListener('close', () => dsBangMo.delete(bang), { once: true });
    const vungCuon = bang.phanTu.querySelector('.than-bang');
    const luuLocLs = () => {
      if (nguCanh && nguCanh.luuLoc) {
        nguCanh.luuLoc(KHOA_LICH_SU, { tim: oTim.value, cuon: vungCuon ? vungCuon.scrollTop : 0 });
      }
    };
    if (vungCuon) vungCuon.addEventListener('scroll', luuLocLs, { passive: true });
    function hangHien(id) {
      const i = dsHien.findIndex((x) => x.id === id);
      const hang = i < 0 ? null : danhSach.querySelector('.hang-lich-su-cuoc[data-chi-so="' + i + '"]');
      return { i, hang };
    }
    function goHang(c) {
      const { i, hang } = hangHien(c.id);
      if (!hang) return;
      dsHien.splice(i, 1);
      const truoc = hang.previousElementSibling;
      const sau = hang.nextElementSibling;
      hang.remove();
      if (truoc && truoc.tagName === 'H3' && (!sau || sau.tagName === 'H3')) truoc.remove();
      for (const el of danhSach.querySelectorAll('[data-chi-so]')) {
        const j = Number(el.getAttribute('data-chi-so'));
        if (j > i) el.setAttribute('data-chi-so', String(j - 1));
      }
      nhieu.capNhat();
      if (!dsHien.length) nap();
    }
    async function nap() {
      let ds = [];
      try { ds = await kho.ds('chat'); } catch (e) { danhSach.replaceChildren(baoLoi(e, nap)); return; }
      const tong = ds.length;
      const tu = window.Khung.boDau(oTim.value.trim().toLowerCase());
      if (tu) ds = ds.filter((c) => window.Khung.boDau((c.ten || '').toLowerCase()).includes(tu));
      danhSach.replaceChildren();
      dsHien = ds;
      if (!ds.length) {
        lanDau = false;
        nhieu.capNhat();
        danhSach.append(trong(tong
          ? 'Không thấy cuộc trò chuyện nào khớp từ khoá.'
          : 'Chưa có cuộc trò chuyện nào.'));
        return;
      }
      for (const nhom of nhomTheoNgay(ds)) {
        danhSach.append(h('h3', {}, nhom.ten));
        for (const c of nhom.muc) {
          // Mỗi cuộc MỘT hàng: tên chiếm phần còn lại, cuối hàng là nút
          // ba chấm mở Đổi tên, Xoá — không rơi nút xuống hàng thứ hai.
          const chuTen = h('span', { style: 'flex:1;min-width:0;white-space:nowrap;overflow:hidden;text-overflow:ellipsis' }, c.ten);
          const hang = h('div', { class: 'hang-lich-su-cuoc', 'data-chi-so': String(ds.indexOf(c)) },
            h('button', {
              class: 'nut nut-phu', type: 'button',
              style: 'flex:1;min-width:0;text-align:left;justify-content:flex-start;overflow:hidden',
              onclick: async () => {
                const lan = ++lanChon;
                if (cuocId === c.id) { bang.dong(); return; }
                const pc = phienCuoc;
                let moi;
                try { moi = (await kho.ds('chat')).find((x) => x.id === c.id); }
                catch (e) { if (lan === lanChon) toast(e.message); return; }
                if (lan !== lanChon || dongTab || pc !== phienCuoc || !dsBangMo.has(bang) || !bang.phanTu.isConnected) return;
                if (!moi) { toast('Cuộc trò chuyện không còn tồn tại.'); goHang(c); return; }
                if (cuocId === c.id) { bang.dong(); return; }
                chuyenCuoc(moi.id, ((moi.du && moi.du.luot) || []).map((t) => ({
                  hoi: t.hoi, tra: t.tra, model: t.model, riengTu: t.riengTu,
                  dinhKem: (t.dinhKem || []).map((d) => ({ ten: d.ten, kieu: d.kieu })),
                })));
                bang.dong();
              },
            },
            chuTen,
            h('span', { class: 'chu-phu', style: 'flex:none' }, dinhDangNgay(c.luc))),
            h('button', {
              class: 'nut nut-icon', type: 'button', 'aria-label': 'Thêm lựa chọn ' + c.ten,
              style: 'flex:none',
              onclick: () => {
                const p = popup({
                  ten: c.ten,
                  khiDong: () => dsPopupMo.delete(p),
                  than: h('div', { class: 'menu-thiet-bi' },
                    h('button', {
                      class: 'nut', type: 'button',
                      onclick: async () => {
                        p.dong();
                        const ten = prompt('Tên mới cho cuộc trò chuyện', c.ten);
                        if (ten && ten.trim()) {
                          try { await kho.sua(c.id, { ten: ten.trim() }); }
                          catch (e) { toast(e.message); await nap(); return; }
                          const { i, hang } = hangHien(c.id);
                          if (!hang) { await nap(); return; }
                          const nutThem = hang.querySelector('.nut-icon');
                          dsHien[i].ten = ten.trim();
                          hang.querySelector('.nut-phu > span').textContent = dsHien[i].ten;
                          nutThem.setAttribute('aria-label', 'Thêm lựa chọn ' + dsHien[i].ten);
                          const tuTim = window.Khung.boDau(oTim.value.trim().toLowerCase());
                          if (tuTim && !window.Khung.boDau(dsHien[i].ten.toLowerCase()).includes(tuTim)) goHang(c);
                          else nutThem.focus({ preventScroll: true });
                        }
                      },
                    }, 'Đổi tên'),
                    h('button', {
                      class: 'nut nut-nguy-hiem', type: 'button',
                      onclick: async () => {
                        p.dong();
                        if (await hoi({ ten: 'Xoá cuộc trò chuyện', chu: 'Xoá «' + c.ten + '»? Không khôi phục được.', nut: 'Xoá', nguyHiem: true })) {
                          try { await kho.xoa(c.id); }
                          catch (e) { toast(e.message); await nap(); return; }
                          // Xoá cuộc đang mở: huỷ yêu cầu và đặt lại như chuyển cuộc.
                          if (cuocId === c.id) chuyenCuoc(null, []);
                          goHang(c);
                        }
                      },
                    }, 'Xoá')),
                });
                dsPopupMo.add(p);
                if (p.phanTu) p.phanTu.addEventListener('close', () => dsPopupMo.delete(p), { once: true });
              },
            }, bieuTuong('ba-cham')));
          danhSach.append(hang);
        }
      }
      nhieu.capNhat();
      // Khôi phục vị trí cuộn sau khi danh sách đã vẽ xong.
      if (lanDau && vungCuon && Number(loc.cuon) > 0) {
        requestAnimationFrame(() => { vungCuon.scrollTop = Number(loc.cuon) || 0; });
      }
      lanDau = false;
    }
    oTim.addEventListener('input', () => { loc.cuon = 0; luuLocLs(); nap(); });
    nap();
  }

  function moCachTraLoi() {
    const thanBang = h('div', { style: 'display:flex;flex-direction:column;gap:16px' });
    if (modelNoi.length) {
      const oDoc = h('input', {
        type: 'checkbox', checked: tuDoc,
        onchange: () => { tuDoc = oDoc.checked; if (!tuDoc) dungDoc(); },
      });
      thanBang.append(h('label', { class: 'hang', style: 'display:flex;gap:10px;align-items:center' },
        oDoc, 'Tự đọc câu trả lời thành tiếng'));
      thanBang.append(h('p', { class: 'chu-phu' },
        'Câu trả lời của AI trong nhà không được gửi đi đọc, để giữ riêng tư.'));
    } else {
      thanBang.append(h('p', { class: 'chu-phu' }, 'Chưa có trên bản này: chưa nơi nào nhận đọc thành tiếng.'));
    }
    const bang = bangPhai({ ten: 'Cách trả lời', than: thanBang });
    dsBangMo.add(bang);
    bang.phanTu.addEventListener('close', () => dsBangMo.delete(bang), { once: true });
  }

  if (nguCanh && nguCanh.datNutPhu) {
    nguCanh.datNutPhu([
      h('button', { class: 'nut nut-phu', type: 'button', 'data-bam': 'lich-su', onclick: moLichSu },
        bieuTuong('lich-su'), 'Lịch sử trò chuyện'),
      h('button', { class: 'nut nut-phu', type: 'button', onclick: moCachTraLoi },
        bieuTuong('cai-dat'), 'Cách trả lời'),
    ]);
  }

  // Tải model theo đời sống của tab, không theo phiên cuộc: chuyển
  // cuộc trong lúc tải không làm mất model và mic. «Thử lại» chỉ tải
  // lại model trong chính phiên tab này, không vẽ lại tab.
  async function napModel() {
    try {
      [modelChat, modelNghe, modelNoi] = await Promise.all([
        dsModel('chat'), dsModel('nghe').catch(() => []), dsModel('noi').catch(() => []),
      ]);
    } catch (e) {
      if (!dongTab) khung.replaceChildren(baoLoi(e, napModel));
      return;
    }
    if (dongTab) return;
    const chon = await cm.nap(modelChat);
    if (dongTab) return;
    model = chon.model;
    muc = chon.muc;
    micKhaDung = !!(modelNghe.length && navigator.mediaDevices && typeof navigator.mediaDevices.getUserMedia === 'function' && window.MediaRecorder);
    nutMic.hidden = !micKhaDung;
    capNhatThanhNhan();
    veLuot(true);
  }
  napModel();

  return () => {
    dongTab = true;
    phien++;
    phienCuoc++;
    dung();
    if (acTep) acTep.abort();
    huyGhiAm();
    dungDoc();
    cm.don();
    // Bảng và popup gắn thẳng vào body: đóng hết mọi bảng/popup đang
    // mở khi rời tab, kể cả bảng mở chồng nhau.
    for (const p of dsPopupMo) { try { p.dong(); } catch (e) { /* đã đóng */ } }
    dsPopupMo.clear();
    for (const b of dsBangMo) { try { b.dong(); } catch (e) { /* đã đóng */ } }
    dsBangMo.clear();
    if (nguCanh && nguCanh.datNutPhu) nguCanh.datNutPhu([]);
  };
}
export default { ve };
