// Tab Tài liệu: hỏi trong các tệp đã chọn, tệp lưu trên máy này.
import { h, bieuTuong, popup, hoi, trong, baoLoi, toast } from '../bo-phan.js';
import { taoChonModel } from './chon-model.js';
import { dsModel, nhanModel, chat, kho, MODEL_NHA, docTepBase64, taiBlob, dinhDangNgay } from './chung.js';

const TRAN_TEP = 20 * 1024 * 1024;
const KHOA_LOC = 'tro-ly/tai-lieu';

export function ve(cho, nguCanh) {
  let phien = 0;
  let phienNapModel = 0;
  let ac = null;
  let dangChay = false;
  let modelChat = [];
  // Chưa nạp xong danh sách model thì chưa cho gửi.
  let model = '';
  let muc = '';
  let daNapModel = false;
  let daHoiGuiDi = false;
  let dsTep = [];
  const daChon = new Set();
  const cm = taoChonModel({ khoa: 'tai-lieu', coMuc: true,
    doi: (v) => { model = v.model; muc = v.muc; daHoiGuiDi = false; } });

  const oHoi = h('input', {
    id: 'o-hoi-tep', type: 'text', placeholder: 'Hỏi về các tệp đã chọn…',
    'aria-label': 'Hỏi về các tệp đã chọn', style: 'flex:1;min-width:0',
    onkeydown: (e) => { if (e.key === 'Enter' && !e.isComposing) hoiTep(oHoi.value.trim()); },
  });
  function capNhatGoiY() {
    const n = daChon.size;
    const chu = n ? `Hỏi về ${n} tệp đã chọn` : 'Hỏi về các tệp đã chọn';
    oHoi.placeholder = chu + '…';
    oHoi.setAttribute('aria-label', chu);
  }
  const traLoi = h('div', { id: 'tra-loi-tep' });
  const oTim = h('input', {
    type: 'search', placeholder: 'Tìm tệp', 'aria-label': 'Tìm tệp', style: 'width:100%',
    oninput: () => {
      if (nguCanh && nguCanh.luuLoc) nguCanh.luuLoc(KHOA_LOC, { tim: oTim.value });
      veDanhSach();
    },
  });
  // Khôi phục từ khoá tìm của lần mở tab trước, trước khi vẽ danh sách.
  const locCu = nguCanh && nguCanh.docLoc ? nguCanh.docLoc(KHOA_LOC) : null;
  if (locCu && typeof locCu.tim === 'string') oTim.value = locCu.tim;
  const danhSach = h('div', { class: 'ds-tep', style: 'display:flex;flex-direction:column;gap:8px' });
  const tepAn = h('input', {
    type: 'file', id: 'them-tep', multiple: true, hidden: true,
    'aria-label': 'Thêm tệp', onchange: themTep,
  });
  const oModel = h('div', { class: 'hang-o-xo' });

  const nutGui = h('button', {
    class: 'nut nut-chinh', type: 'button', 'data-bam': 'gui', 'aria-label': 'Gửi',
    onclick: () => { if (dangChay) { if (ac) ac.abort(); } else hoiTep(oHoi.value.trim()); },
  }, bieuTuong('gui'), 'Gửi');

  function datNutGui(dang) {
    nutGui.replaceChildren(bieuTuong(dang ? 'dung' : 'gui'), dang ? 'Dừng' : 'Gửi');
    nutGui.setAttribute('aria-label', dang ? 'Dừng' : 'Gửi');
  }
  // Huỷ việc đang hỏi để chuyển sang tệp hoặc yêu cầu mới.
  function huyDangHoi() {
    if (!dangChay) return;
    phien++;
    if (ac) ac.abort();
    const md = traLoi.querySelector('md-chu');
    if (md?.getAttribute('chu') === 'Đang trả lời…') md.setAttribute('chu', 'Đã dừng theo yêu cầu.');
    ac = null;
    dangChay = false;
    datNutGui(false);
  }

  function sangTroChuyen(goiY) {
    try { sessionStorage.setItem('web2api_goi_y', goiY); } catch (e) { /* trình duyệt chặn */ }
    if (nguCanh && nguCanh.di) nguCanh.di('#/tro-ly/tro-chuyen');
    else location.hash = '#/tro-ly/tro-chuyen';
  }

  const thanhNhan = h('div', { class: 'thanh-nhan' },
    h('button', {
      class: 'nut nut-phu', type: 'button', 'aria-label': 'Thêm tệp',
      onclick: () => tepAn.click(),
    }, bieuTuong('them')),
    tepAn, oHoi, nutGui);

  cho.replaceChildren(h('div', { style: 'display:flex;flex-direction:column;gap:16px' },
    h('section', { class: 'the', style: 'display:flex;flex-direction:column;gap:12px' },
      h('h2', {}, 'Hỏi trong tài liệu'),
      thanhNhan,
      h('div', { class: 'hang', style: 'display:flex;flex-wrap:wrap;gap:8px' },
        h('button', {
          class: 'nut nut-phu nut-them-tep-cu', type: 'button',
          onclick: () => tepAn.click(),
        }, bieuTuong('them'), 'Thêm tệp'),
        h('button', { class: 'nut nut-phu', type: 'button', onclick: () => hoiTep('Tóm tắt các tệp đã chọn.') }, 'Tóm tắt'),
        h('button', { class: 'nut nut-phu', type: 'button', onclick: () => hoiTep('Dịch các tệp đã chọn sang tiếng Việt.') }, 'Dịch'),
        h('button', {
          class: 'nut nut-phu', type: 'button',
          onclick: () => sangTroChuyen('Soạn giúp anh một văn bản mới về: '),
        }, 'Soạn văn bản mới')),
      oModel,
      traLoi),
    h('section', { class: 'the', style: 'display:flex;flex-direction:column;gap:12px' },
      h('h2', {}, 'Tệp của anh'),
      h('p', { class: 'chu-phu' }, 'Lưu trên máy này'),
      h('button', {
        class: 'them-tep-hang', type: 'button',
        onclick: () => tepAn.click(),
      }, bieuTuong('them'), 'Thêm tệp'),
      oTim,
      danhSach)));

  if (nguCanh && nguCanh.datNutPhu) nguCanh.datNutPhu([]);
  capNhatGoiY();

  async function themTep() {
    for (const tep of tepAn.files) {
      if (tep.size > TRAN_TEP) {
        toast('Tệp «' + tep.name + '» quá 20 MB, không thêm được.');
        continue;
      }
      try {
        const ban = await kho.them({ loai: 'tep', ten: tep.name, blob: tep, kieu: tep.type || '' });
        daChon.add(ban.id);
      } catch (e) { toast(e.message); }
    }
    tepAn.value = '';
    capNhatGoiY();
    napTep();
  }

  async function napTep() {
    try { dsTep = await kho.ds('tep'); }
    catch (e) { danhSach.replaceChildren(baoLoi(e, napTep)); return; }
    const conLai = new Set(dsTep.map((t) => t.id));
    for (const id of daChon) if (!conLai.has(id)) daChon.delete(id);
    veDanhSach();
  }

  function taoHang(tep) {
    const oChon = h('input', {
      type: 'checkbox', checked: daChon.has(tep.id),
      'aria-label': 'Chọn ' + tep.ten,
      onchange: () => {
        if (oChon.checked) daChon.add(tep.id); else daChon.delete(tep.id);
        capNhatGoiY();
      },
    });
    // Vùng chọn 44px riêng, tách khỏi nút mở chi tiết nhận tiêu điểm.
    const vungChon = h('label', {
      class: 'hang-tep-chon',
      onclick: (e) => e.stopPropagation(),
    }, oChon);
    return h('div', {
      class: 'hang hang-tep', 'data-tep': tep.id,
      style: 'display:flex;gap:10px;align-items:center',
    },
      vungChon,
      h('button', {
        class: 'mo-tep', type: 'button',
        'aria-label': 'Mở chi tiết ' + tep.ten,
        onclick: () => {
          const hienTai = dsTep.find((t) => t.id === tep.id);
          if (hienTai) moTep(hienTai);
        },
      },
      h('span', { class: 'o-bieu-tuong' }, bieuTuong('tep')),
      h('span', { class: 'ten-tep-hang', style: 'flex:1;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap' }, tep.ten),
      h('span', { class: 'chu-phu co-tep-hang' }, window.Khung.dl(tep.blob ? tep.blob.size : 0)),
      h('span', { class: 'chu-phu ngay-tep-hang' }, dinhDangNgay(tep.luc))));
  }

  // Giữ hàng theo mã tệp: chỉ cập nhật ô đánh dấu và chữ của hàng còn
  // đó tại chỗ, chỉ di chuyển hàng khi thứ tự thực sự đổi.
  function veDanhSach() {
    capNhatGoiY();
    const tu = window.Khung.boDau(oTim.value.trim().toLowerCase());
    const ds = tu ? dsTep.filter((t) => window.Khung.boDau(t.ten.toLowerCase()).includes(tu)) : dsTep;
    if (!ds.length) {
      danhSach.replaceChildren(trong(dsTep.length ? 'Không thấy tệp nào khớp.' : 'Chưa có tệp nào. Bấm «Thêm tệp» để thêm.', null, 'tep'));
      return;
    }
    const hangCu = new Map();
    for (const hang of danhSach.querySelectorAll('[data-tep]')) hangCu.set(hang.dataset.tep, hang);
    const conLai = new Set();
    let truoc = null;
    for (const tep of ds) {
      conLai.add(tep.id);
      let hang = hangCu.get(tep.id);
      if (!hang) hang = taoHang(tep);
      const oChon = hang.querySelector('input[type="checkbox"]');
      if (oChon && oChon.checked !== daChon.has(tep.id)) oChon.checked = daChon.has(tep.id);
      const ten = hang.querySelector('.ten-tep-hang');
      if (ten && ten.textContent !== tep.ten) ten.textContent = tep.ten;
      const co = hang.querySelector('.co-tep-hang');
      const chuCo = window.Khung.dl(tep.blob ? tep.blob.size : 0);
      if (co && co.textContent !== chuCo) co.textContent = chuCo;
      const ngay = hang.querySelector('.ngay-tep-hang');
      const chuNgay = dinhDangNgay(tep.luc);
      if (ngay && ngay.textContent !== chuNgay) ngay.textContent = chuNgay;
      // Hàng đã đúng chỗ thì để nguyên, không tháo ra gắn lại.
      if (hang.parentNode !== danhSach || hang.previousElementSibling !== truoc) {
        if (truoc) truoc.after(hang);
        else danhSach.prepend(hang);
      }
      truoc = hang;
    }
    for (const [id, hang] of hangCu) if (!conLai.has(id)) hang.remove();
    for (const con of [...danhSach.children]) if (!con.dataset.tep) con.remove();
  }

  function moTep(tep) {
    const hop = popup({
      ten: tep.ten,
      than: h('div', { style: 'display:flex;flex-direction:column;gap:8px' },
        h('p', {}, 'Cỡ: ' + window.Khung.dl(tep.blob ? tep.blob.size : 0)),
        h('p', {}, 'Ngày thêm: ' + dinhDangNgay(tep.luc)),
        h('p', { class: 'chu-phu' }, 'Lưu trên máy này')),
      chan: h('div', { class: 'hang', style: 'display:flex;flex-wrap:wrap;gap:8px' },
        h('button', {
          class: 'nut nut-chinh', type: 'button',
          onclick: () => { huyDangHoi(); daChon.clear(); daChon.add(tep.id); veDanhSach(); hop.dong(); oHoi.focus(); },
        }, 'Hỏi tệp này'),
        h('button', {
          class: 'nut nut-phu', type: 'button',
          onclick: () => { huyDangHoi(); daChon.clear(); daChon.add(tep.id); veDanhSach(); hop.dong(); hoiTep('Tóm tắt tệp này.'); },
        }, 'Tóm tắt'),
        h('button', {
          class: 'nut nut-phu', type: 'button',
          onclick: () => { if (tep.blob) taiBlob(tep.blob, tep.ten); },
        }, bieuTuong('tai-ve'), 'Tải về'),
        h('button', {
          class: 'nut nut-nguy-hiem', type: 'button',
          onclick: async () => {
            if (await hoi({ ten: 'Xoá tệp', chu: 'Xoá «' + tep.ten + '» khỏi máy này? Không khôi phục được.', nut: 'Xoá tệp', nguyHiem: true })) {
              try { await kho.xoa(tep.id); }
              catch (e) {
                toast(e?.message || 'Không xoá được tệp.');
                await napTep();
                if (!dsTep.some((t) => t.id === tep.id)) hop.dong();
                return;
              }
              daChon.delete(tep.id);
              capNhatGoiY();
              hop.dong();
              napTep();
            }
          },
        }, bieuTuong('xoa'), 'Xoá tệp')),
    });
  }

  async function hoiTep(cau, luotCu = null) {
    if (dangChay) return;
    if (!cau) { toast('Chưa nhập câu hỏi.'); return; }
    const chon = luotCu?.chon ?? dsTep.filter((t) => daChon.has(t.id)).map((t) => ({ ...t }));
    if (!chon.length) { toast('Chưa chọn tệp nào. Đánh dấu chọn ít nhất một tệp.'); return; }
    if (!daNapModel) { toast('Đang tải danh sách model, anh chờ một chút nhé.'); return; }
    if (!(luotCu?.modelGui ?? model)) { toast('Chưa có model nào để chọn.'); return; }
    // Chốt model ngay từ đầu: đổi ô chọn trong lúc đọc tệp không đổi
    // nơi gửi và không qua mặt hộp xác nhận gửi tệp đi.
    const modelGui = luotCu?.modelGui ?? model;
    const mucGui = luotCu?.mucGui ?? muc;
    const quyenGui = JSON.stringify([modelGui, chon.map((t) => t.id)]);
    const ph = ++phien;
    dangChay = true;
    ac = new AbortController();
    const tinHieu = ac.signal;
    datNutGui(true);
    let md = null;
    let tong = '';
    async function kiemTraTepCu() {
      const conLai = new Set((await kho.ds('tep')).map((t) => t.id));
      const thieu = chon.find((t) => !conLai.has(t.id));
      if (thieu) throw new Error('Tệp «' + thieu.ten + '» không còn trong kho. Không thể thử lại.');
    }
    try {
      if (luotCu) {
        await kiemTraTepCu();
        if (ph !== phien || tinHieu.aborted) return;
      }
      if (modelGui !== MODEL_NHA && (luotCu || daHoiGuiDi !== quyenGui)) {
        const ten = nhanModel(modelChat.find((m) => m.id === modelGui) || modelGui);
        const dongY = await hoi({
          ten: 'Gửi tệp đi',
          chu: 'Tệp sẽ được gửi tới «' + ten + '» để trả lời. Tiếp tục?',
          nut: 'Tiếp tục',
        });
        if (!dongY || ph !== phien || tinHieu.aborted) return;
        daHoiGuiDi = quyenGui;
      }
      md = h('md-chu', { chu: 'Đang trả lời…' });
      traLoi.replaceChildren(md);
      const noiDung = [{ type: 'text', text: cau }];
      for (const tep of chon) {
        if (tinHieu.aborted || ph !== phien) return;
        const b64 = await docTepBase64(tep.blob, tinHieu);
        if (tinHieu.aborted || ph !== phien) return;
        noiDung.push({
          type: 'file',
          file: { filename: tep.ten, file_data: 'data:' + (tep.kieu || 'application/octet-stream') + ';base64,' + b64 },
        });
      }
      if (luotCu) {
        await kiemTraTepCu();
        if (ph !== phien || tinHieu.aborted) return;
      }
      await chat({
        model: modelGui, muc: mucGui || undefined, signal: tinHieu,
        tin: [{ role: 'user', content: noiDung, riengTu: modelGui === MODEL_NHA }],
        chu: (phan) => {
          if (ph !== phien) return;
          tong += phan;
          md.setAttribute('chu', tong);
        },
      });
      if (ph === phien && !tong) md.setAttribute('chu', 'Model không trả chữ nào.');
    } catch (e) {
      if (ph !== phien) return;
      if (e && e.name === 'AbortError') { if (md) md.setAttribute('chu', tong || 'Đã dừng theo yêu cầu.'); }
      else traLoi.replaceChildren(baoLoi(e, () => hoiTep(cau, { chon, modelGui, mucGui })));
    } finally {
      if (ph === phien) {
        dangChay = false;
        ac = null;
        datNutGui(false);
      }
    }
  }

  // Tải model trong chính phiên tab này; «Thử lại» không vẽ lại tab
  // nên hàm dọn đã đăng ký với chinh.js vẫn đúng.
  async function napModel() {
    const ph = ++phienNapModel;
    try { modelChat = await dsModel('chat'); }
    catch (e) { if (ph === phienNapModel) oModel.replaceChildren(baoLoi(e, napModel)); return; }
    if (ph !== phienNapModel) return;
    const chon = await cm.nap(modelChat);
    if (ph !== phienNapModel) return;
    daNapModel = true;
    model = chon.model;
    muc = chon.muc;
    if (modelChat.length) oModel.replaceChildren(cm.el);
    else oModel.replaceChildren();
  }

  napTep();
  napModel();

  return () => {
    phien++;
    phienNapModel++;
    if (ac) ac.abort();
    cm.don();
  };
}
export default { ve };
