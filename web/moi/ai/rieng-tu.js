import {
  h, oTich, hangMuc, bieuTuong, toast, trong, mo404,
} from '../bo-phan.js';
import {
  goi, vongDoi, nut, truong, loiNhap, boDau, chuPhu,
} from './chung2.js';

function kiemCaiDat(j) {
  if (typeof j?.che_chu !== 'boolean'
    || typeof j?.tep_ra_ngoai !== 'boolean'
    || !Array.isArray(j?.tu_rieng)
    || !j.tu_rieng.every((v) => typeof v === 'string')) {
    throw new Error('Không đọc được cài đặt riêng tư.');
  }
  return j;
}

// Không đưa chữ riêng vào thuộc tính, ô tìm dùng chung hoặc bộ nhớ trình duyệt.
function oChuRieng(soDong, nhan) {
  return h('textarea', {
    class: 'o-nhap ai-rt-o-chu',
    rows: soDong,
    autocomplete: 'off',
    autocorrect: 'off',
    autocapitalize: 'off',
    spellcheck: 'false',
    'aria-label': nhan,
  });
}

function docCacTu(o) {
  const dong = o.value.split(/\r\n?|\n/u);
  const ds = [];
  const daCo = new Set();
  let soMuc = 0;
  let viTri = 0;

  for (const [i, giaTri] of dong.entries()) {
    const chu = giaTri.trim();
    const batDau = viTri;
    viTri += giaTri.length + 1;
    if (!chu) continue;

    soMuc++;
    const doDai = Array.from(chu).length;
    let loi = '';

    if (soMuc > 200) {
      loi = 'Danh sách chỉ nhận tối đa 200 dòng có chữ.';
    } else if (doDai < 2 || doDai > 200) {
      loi = `Dòng ${i + 1} cần có từ 2 đến 200 ký tự.`;
    } else if (/[\[\]\p{Cc}]/u.test(chu)) {
      loi = `Dòng ${i + 1} có dấu ngoặc vuông hoặc ký tự điều khiển.`;
    }

    if (loi) {
      o.focus();
      o.setSelectionRange(batDau, batDau + giaTri.length);
      loiNhap(o, loi);
      return null;
    }

    if (!daCo.has(chu)) {
      daCo.add(chu);
      ds.push(chu);
    }
  }
  return ds;
}

function moTuRieng(doi, layCaiDat, luuTu) {
  const o = oChuRieng(9, 'Tên và chữ cần che thêm');
  o.value = layCaiDat().tu_rieng.join('\n');

  const dem = h('span', { class: 'chu-phu', role: 'status' });
  const loi = h('div', { class: 'chu-loi', role: 'alert', hidden: true });
  const oTim = h('input', {
    type: 'text',
    class: 'o-nhap',
    autocomplete: 'off',
    autocorrect: 'off',
    autocapitalize: 'off',
    spellcheck: 'false',
    placeholder: 'Tìm trong danh sách',
    'aria-label': 'Tìm trong danh sách',
  });
  const ketQuaTim = h('span', { class: 'chu-phu', role: 'status' });
  const timTiep = nut('Tìm tiếp', tim);
  const thanhTim = h('div', { class: 'ai-rt-tim', hidden: true },
    h('div', { class: 'hang' }, oTim, timTiep),
    ketQuaTim);
  let viTriTim = -1;
  let conHop;
  let dangGhi = false;

  function capNhatDem() {
    const ds = o.value.split('\n').map((s) => s.trim()).filter(Boolean);
    const soKhac = new Set(ds).size;
    const trung = ds.length - soKhac;
    dem.textContent = trung
      ? `${ds.length} trên 200 dòng · ${trung} dòng trùng`
      : `${ds.length} trên 200 dòng`;
    dem.classList.toggle('chu-loi', ds.length > 200);
    thanhTim.hidden = ds.length <= 8 && !oTim.value;
    loi.hidden = true;
    loi.textContent = '';
    o.setCustomValidity('');
    viTriTim = -1;
    ketQuaTim.textContent = '';
  }

  function tim() {
    const tu = boDau(oTim.value);
    if (!tu) {
      ketQuaTim.textContent = 'Hãy nhập chữ cần tìm.';
      oTim.focus();
      return;
    }
    const ds = o.value.split('\n');
    const dung = [];
    let viTri = 0;
    for (const dong of ds) {
      if (boDau(dong).includes(tu)) {
        dung.push({ dau: viTri, cuoi: viTri + dong.length });
      }
      viTri += dong.length + 1;
    }

    if (!dung.length) {
      ketQuaTim.textContent = 'Không tìm thấy.';
      return;
    }
    viTriTim = (viTriTim + 1) % dung.length;
    const muc = dung[viTriTim];
    o.focus();
    o.setSelectionRange(muc.dau, muc.cuoi);
    const soDongTruoc = o.value.slice(0, muc.dau).split('\n').length - 1;
    const caoDong = parseFloat(getComputedStyle(o).lineHeight);
    if (Number.isFinite(caoDong)) {
      o.scrollTop = Math.max(0, soDongTruoc * caoDong - o.clientHeight / 3);
    }
    ketQuaTim.textContent = `${viTriTim + 1} trên ${dung.length} kết quả`;
  }

  o.addEventListener('input', capNhatDem);
  oTim.addEventListener('input', () => {
    viTriTim = -1;
    ketQuaTim.textContent = '';
  });
  oTim.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' && !e.isComposing) {
      e.preventDefault();
      tim();
    }
  });

  const than = h('div', { class: 'ai-p2 ai-p2-cot ai-rt-sua' },
    chuPhu('Mỗi dòng một tên hoặc cụm từ. Dùng từ 2 đến 200 ký tự, không có dấu ngoặc vuông.'),
    thanhTim,
    truong('Tên và chữ cần che', o),
    dem, loi);

  const luu = nut('Lưu', gui, 'nut-chinh');
  conHop = doi.mo({
    ten: 'Chữ cần che thêm',
    than,
    chan: [
      nut('Huỷ', () => conHop.hop.dong()),
      luu,
    ],
  });
  if (!conHop) return;

  conHop.them(() => {
    o.value = '';
    oTim.value = '';
    ketQuaTim.textContent = '';
    loi.textContent = '';
  });

  async function gui() {
    if (!conHop.con() || dangGhi) return;
    const ds = docCacTu(o);
    if (!ds) return;
    const cu = layCaiDat().tu_rieng;
    if (cu.length === ds.length && cu.every((s, i) => s === ds[i])) {
      conHop.hop.dong();
      return;
    }

    const conLai = new Set(ds);
    const bo = cu.filter((s) => !conLai.has(s)).length;
    if (bo) {
      const dongY = await conHop.xacNhan({
        ten: 'Bỏ chữ khỏi danh sách che?',
        chu: `Có ${bo} cụm từ sẽ bị bỏ khỏi danh sách che thêm. Những cụm từ này có thể xuất hiện trong nội dung gửi cho AI ngoài nhà.`,
        nut: 'Bỏ và lưu',
        nguyHiem: true,
      });
      if (!dongY || !conHop.con()) return;
    }

    dangGhi = true;
    luu.disabled = true;
    luu.textContent = 'Đang lưu…';
    o.readOnly = true;
    loi.hidden = true;
    try {
      await luuTu(ds);
      if (!conHop.con()) return;
      conHop.hop.dong();
      toast('Đã lưu danh sách chữ cần che.');
    } catch (e) {
      if (!conHop.con() || e?.name === 'AbortError') return;
      if (mo404(e)) {
        conHop.hop.dong();
        return;
      }
      loi.textContent = e?.message || 'Không lưu được danh sách chữ cần che.';
      loi.hidden = false;
      loi.scrollIntoView({ block: 'nearest' });
    } finally {
      if (conHop.con()) {
        dangGhi = false;
        o.readOnly = false;
        luu.disabled = false;
        luu.textContent = 'Lưu';
      }
    }
  }

  capNhatDem();
}

function moThuChe(doi, dangChe, khiThieu) {
  const o = oChuRieng(4, 'Câu cần thử che');
  const ketQua = h('div', {
    class: 'ai-rt-ket-qua',
    'aria-live': 'polite',
  });
  const soByte = h('span', { class: 'chu-phu' });
  const maHoa = new TextEncoder();
  let conHop;
  let luot = 0;

  const thu = nut('Thử che', gui, 'nut-chinh');
  const xoa = nut('Xoá chữ', () => {
    o.value = '';
    doiChu();
    o.focus();
  });

  const than = h('div', { class: 'ai-p2 ai-p2-cot ai-rt-thu' },
    h('p', { class: 'chu-phu' },
      'Chỉ thử bộ che chữ với danh sách đã lưu. Không gọi AI.'),
    dangChe === false
      ? h('p', { class: 'ai-rt-luu-y' },
        'Tự che đang tắt. Kết quả dưới đây chỉ cho biết bộ che sẽ thay chữ thế nào khi bật.')
      : null,
    truong('Câu cần thử', o),
    h('div', { class: 'hang ai-rt-thanh-chu' }, soByte, xoa),
    ketQua);

  conHop = doi.mo({
    ten: 'Thử che',
    than,
    chan: [
      nut('Đóng', () => conHop.hop.dong()),
      thu,
    ],
  });
  if (!conHop) return;

  function doiChu() {
    luot++;
    conHop.boDoc(ketQua);
    ketQua.replaceChildren();
    ketQua.removeAttribute('aria-busy');
    ketQua.hidden = true;
    o.setCustomValidity('');
    const n = maHoa.encode(o.value).byteLength;
    soByte.textContent = `${n.toLocaleString('vi-VN')} trên 200.000 byte`;
    soByte.classList.toggle('chu-loi', n > 200000);
    thu.disabled = n > 200000;
    xoa.disabled = !o.value;
  }

  async function gui() {
    if (!conHop.con() || thu.disabled) return;
    if (maHoa.encode(o.value).byteLength > 200000) {
      loiNhap(o, 'Câu thử dài quá 200.000 byte.');
      return;
    }
    const lan = ++luot;
    thu.disabled = true;

    function moKhoa() {
      if (conHop.con() && lan === luot) thu.disabled = false;
    }

    await conHop.doc(ketQua,
      async () => {
        if (lan !== luot || !conHop.con()) {
          throw new DOMException('', 'AbortError');
        }
        thu.disabled = true;
        const j = await goi('api/rieng-tu/thu', 'POST', { van_ban: o.value });
        if (typeof j?.gui_di !== 'string') {
          throw new Error('Không đọc được kết quả che chữ.');
        }
        return j.gui_di;
      },
      (chu) => {
        if (lan !== luot) return;
        const hien = h('div', { class: 'ai-rt-ban-che' });
        hien.textContent = chu;
        return h('div', { class: 'ai-p2-cot' },
          h('strong', {}, dangChe === true ? 'Nội dung sau khi che' : 'Kết quả thử che'),
          hien,
          chu === '' ? chuPhu('Kết quả là một đoạn trống.') : null);
      },
      {
        chu: 'Đang thử che…',
        choDung: true,
        khiDung: moKhoa,
        thieu() {
          khiThieu();
          conHop.hop.dong();
        },
        xong: moKhoa,
      });
  }

  o.addEventListener('input', doiChu);
  o.addEventListener('keydown', (e) => {
    if ((e.ctrlKey || e.metaKey) && e.key === 'Enter' && !e.isComposing) {
      e.preventDefault();
      void gui();
    }
  });

  conHop.them(() => {
    luot++;
    o.value = '';
    ketQua.replaceChildren();
    soByte.textContent = '';
  });

  doiChu();
}

export function ve(cho, nguCanh) {
  const doi = vongDoi(nguCanh);
  let caiDat = null;
  let coThu = true;
  let coGhi = true;
  const dangGhi = new Set();

  const tai = h('div', { class: 'ai-p2-tai' });
  const vungCaiDat = h('div', { class: 'ai-rt-danh-sach' });
  const vungThu = h('div', { class: 'ai-rt-thu-hang' });
  const khongCo = h('div', { hidden: true });
  const the = h('section', { class: 'the ai-p2-the ai-rt-the', hidden: true },
    h('h2', {}, 'Khi hỏi AI ngoài nhà'),
    vungCaiDat, vungThu);
  const goc = h('div', { class: 'ai-p2 ai-p2-cot ai-rt' },
    tai, the, khongCo);
  cho.replaceChildren(goc);

  const dem = h('span', { class: 'chu-phu' });

  function hienTrang() {
    if (!doi.con()) return;
    const coCaiDat = !!caiDat && coGhi;
    vungCaiDat.hidden = !coCaiDat;
    vungThu.hidden = !coThu;
    the.hidden = !coCaiDat && !coThu;
    const rong = the.hidden && !tai.querySelector('.loi') && !tai.querySelector('.dang-cho');
    khongCo.hidden = !rong;
    if (rong) khongCo.replaceChildren(trong('Chưa có gì ở đây'));
    else khongCo.replaceChildren();
  }

  function capNhatDem() {
    if (!caiDat) return;
    dem.textContent = `${caiDat.tu_rieng.length} cụm từ`;
  }

  async function luuTruong(ten, giaTri) {
    if (!doi.con() || !caiDat || !coGhi) {
      throw new DOMException('', 'AbortError');
    }
    if (dangGhi.has(ten)) {
      throw new Error('Mục này đang được lưu. Vui lòng đợi.');
    }

    dangGhi.add(ten);
    try {
      const j = kiemCaiDat(await goi('api/rieng-tu', 'PUT', {
        [ten]: giaTri,
      }));
      if (!doi.con() || !caiDat) throw new DOMException('', 'AbortError');

      if (ten !== 'tu_rieng' && j[ten] !== giaTri) {
        throw new Error('Máy chủ chưa lưu lựa chọn này.');
      }

      // Mỗi lần chỉ ghi trường vừa đổi.
      // Phản hồi đến muộn không thay lựa chọn ở dòng khác.
      caiDat[ten] = j[ten];
      if (ten === 'tu_rieng') capNhatDem();
      return j[ten];
    } catch (e) {
      if (mo404(e)) {
        coGhi = false;
        hienTrang();
        throw new DOMException('', 'AbortError');
      }
      throw e;
    } finally {
      dangGhi.delete(ten);
    }
  }

  function veCaiDat() {
    if (!caiDat || !doi.con()) return;

    const che = oTich({
      nhan: 'Tự che thông tin riêng',
      phu: 'Che chữ trong cuộc trò chuyện gửi cho AI ngoài nhà.',
      gt: caiDat.che_chu,
      async doi(bat) {
        if (!bat) {
          const dongY = await doi.xacNhan({
            ten: 'Tắt che thông tin riêng?',
            chu: 'Thông tin riêng trong câu hỏi có thể được gửi nguyên văn cho AI ngoài nhà, kể cả những tên và chữ đã thêm vào danh sách che.',
            nut: 'Tắt che',
            nguyHiem: true,
          });
          if (!dongY) throw new DOMException('', 'AbortError');
        }
        await luuTruong('che_chu', bat);
        if (doi.con()) toast(bat ? 'Đã bật che thông tin riêng.' : 'Đã tắt che thông tin riêng.');
      },
    });

    const tu = hangMuc({
      ten: 'Tên và chữ cần che thêm',
      phai: h('span', { class: 'ai-rt-dem' }, dem, bieuTuong('phai', 18)),
      bam() {
        if (!doi.con() || !caiDat) return;
        if (dangGhi.has('tu_rieng')) {
          toast('Đang lưu danh sách chữ cần che.');
          return;
        }
        moTuRieng(doi, () => caiDat,
          (ds) => luuTruong('tu_rieng', ds));
      },
    });
    tu.setAttribute('aria-haspopup', 'dialog');

    const tep = oTich({
      nhan: 'Cho gửi tệp, ảnh và giọng nói',
      phu: 'Áp dụng khi gửi cho AI ngoài nhà.',
      gt: caiDat.tep_ra_ngoai,
      async doi(bat) {
        if (!bat) {
          const dongY = await doi.xacNhan({
            ten: 'Chặn gửi tệp ra ngoài?',
            chu: 'Tệp, ảnh và giọng nói sẽ không được gửi cho AI ngoài nhà.',
            nut: 'Chặn gửi',
            nguyHiem: true,
          });
          if (!dongY) throw new DOMException('', 'AbortError');
        }
        await luuTruong('tep_ra_ngoai', bat);
        if (doi.con()) {
          toast(bat
            ? 'Đã cho phép gửi tệp, ảnh và giọng nói.'
            : 'Đã chặn gửi tệp, ảnh và giọng nói ra ngoài.');
        }
      },
    });

    capNhatDem();
    vungCaiDat.replaceChildren(che, tu, tep);
  }

  function veThu() {
    if (!coThu) {
      vungThu.replaceChildren();
      return;
    }
    const thu = hangMuc({
      ten: 'Thử che',
      phu: 'Nhập một câu để xem chữ sau khi che.',
      phai: bieuTuong('phai', 18),
      bam() {
        if (!doi.con()) return;
        moThuChe(doi, caiDat?.che_chu, () => {
          coThu = false;
          veThu();
          hienTrang();
        });
      },
    });
    thu.setAttribute('aria-haspopup', 'dialog');
    vungThu.replaceChildren(thu);
  }

  async function nap() {
    if (!doi.con()) return;
    khongCo.hidden = true;
    await doi.doc(tai,
      async () => kiemCaiDat(await goi('api/rieng-tu')),
      (j) => {
        caiDat = j;
        veCaiDat();
        veThu();
        hienTrang();
      },
      {
        chu: 'Đang đọc cài đặt riêng tư…',
        thieu() {
          caiDat = null;
          coThu = false;
          vungCaiDat.replaceChildren();
          vungThu.replaceChildren();
        },
        loi() {
          veThu();
        },
        xong: hienTrang,
      });
  }

  doi.them(() => {
    if (caiDat) caiDat.tu_rieng = [];
    caiDat = null;
    dangGhi.clear();
    vungCaiDat.replaceChildren();
    vungThu.replaceChildren();
    dem.textContent = '';
  });

  void nap();
  return doi.don;
}
