import {
  h, hangMuc, oSo, oTich, bieuTuong, toast, trong, mo404,
} from '../bo-phan.js';
import {
  goi, duongMay, kiemMang, vongDoi, danhSach,
  nut, truong, oNhap, loiNhap, chuPhu,
} from './chung2.js';

function so(v) {
  return typeof v === 'number' && Number.isFinite(v);
}

function dinhDang(v) {
  return v.toLocaleString('vi-VN', { maximumFractionDigits: 2 });
}

function diaChiCongKhai(chu) {
  if (typeof chu !== 'string' || !chu.trim()) return '';
  try {
    const u = new URL(chu);
    if (!['http:', 'https:'].includes(u.protocol)) return '';
    if (u.username || u.password || u.search || u.hash) return '';
    return chu.trim();
  } catch {
    return '';
  }
}

// Chỉ hiện các số đo thực sự có mặt trong phản hồi.
function cacCard(ds) {
  const goc = h('div', { class: 'ai-may-cac-card' });
  for (const card of ds || []) {
    if (!card || typeof card.ten !== 'string') continue;
    const muc = [];

    if (so(card.vram_dung_mb) && so(card.vram_tong_mb)) {
      muc.push(h('span', { class: 'ai-may-so-card' },
        h('strong', {}, dinhDang(card.vram_dung_mb)),
        ` / ${dinhDang(card.vram_tong_mb)} MB bộ nhớ`));
    }
    if (so(card.tai_pct)) {
      muc.push(h('span', { class: 'ai-may-so-card' },
        h('strong', {}, `${dinhDang(card.tai_pct)}%`), ' tải'));
    }
    if (so(card.nhiet_c)) {
      muc.push(h('span', { class: 'ai-may-so-card' },
        h('strong', {}, `${dinhDang(card.nhiet_c)} °C`)));
    }

    if (!muc.length) continue;
    goc.append(h('div', { class: 'ai-may-card' },
      h('strong', { class: 'ai-may-ten-card' }, card.ten),
      h('div', { class: 'hang ai-may-so-card-hang' }, muc)));
  }
  return goc;
}

function cacViec(hangDoi) {
  if (!hangDoi || !so(hangDoi.dang_chay) || !so(hangDoi.cho)) return null;
  return h('div', { class: 'hang ai-may-cac-so' },
    oSo({ nhan: 'Đang chạy', so: hangDoi.dang_chay }),
    oSo({ nhan: 'Đang chờ', so: hangDoi.cho }));
}

// Phim và quả cầu dùng chung vòng đời của tab.
function nhanVat(doi) {
  const anh = h('img', {
    class: 'ai-may-nhan-vat',
    alt: '',
    src: './3d/tro-ly.webp',
  });
  const phim = h('video', {
    class: 'ai-may-nhan-vat',
    muted: true,
    loop: true,
    playsinline: true,
    autoplay: true,
    preload: 'none',
    poster: './3d/tro-ly.webp',
    hidden: true,
    'aria-hidden': 'true',
  });
  phim.muted = true;
  phim.defaultMuted = true;

  const canvas = h('canvas', {
    class: 'ai-may-qua-cau',
    width: 240,
    height: 240,
    hidden: true,
    'aria-hidden': 'true',
  });
  const goc = h('div', {
    class: 'ai-may-hinh',
    'aria-hidden': 'true',
  }, anh, phim, canvas);

  const giam = window.matchMedia('(prefers-reduced-motion: reduce)');
  const hep = window.matchMedia('(max-width: 359px)');
  let phimHong = false;
  let anhHong = false;
  let coNguon = false;
  let hien = false;
  let trangThai = null;
  let cau = null;
  let dangNap = false;
  let cauHong = false;
  let luotPhim = 0;

  function huyCau() {
    const cu = cau;
    cau = null;
    canvas.hidden = true;
    if (cu) {
      try { cu.huy(); } catch {
        // Không làm gián đoạn việc đóng trang.
      }
    }
  }

  function canCau() {
    return doi.con() && hien && !document.hidden && !hep.matches
      && !giam.matches && !!trangThai && !cauHong;
  }

  async function napCau() {
    if (!canCau() || dangNap || cau) return;
    dangNap = true;
    try {
      const m = await import('../3d/qua-cau.js');
      if (!canCau()) return;
      if (typeof m.quaCau !== 'function') {
        cauHong = true;
        return;
      }
      canvas.hidden = false;
      const moi = m.quaCau(canvas, {});
      if (!moi || typeof moi.datTrangThai !== 'function'
        || typeof moi.huy !== 'function') {
        moi?.huy?.();
        throw new Error('Không mở được hình quả cầu.');
      }
      if (!canCau()) {
        moi.huy();
        canvas.hidden = true;
        return;
      }
      cau = moi;
      cau.datTrangThai(trangThai);
    } catch {
      cauHong = true;
      huyCau();
    } finally {
      dangNap = false;
    }
  }

  function capNhatCau() {
    if (!canCau()) {
      huyCau();
      return;
    }
    if (!cau) {
      void napCau();
      return;
    }
    try {
      cau.datTrangThai(trangThai);
    } catch {
      cauHong = true;
      huyCau();
    }
  }

  function dungPhim() {
    luotPhim++;
    phim.autoplay = false;
    try { phim.pause(); } catch {
      // Phim có thể chưa sẵn sàng.
    }
  }

  function vePhim() {
    const duocPhat = doi.con() && hien && !document.hidden
      && !giam.matches && !phimHong;

    if (!duocPhat) {
      dungPhim();
      phim.hidden = true;
      anh.hidden = anhHong;
      return;
    }

    if (!coNguon) {
      coNguon = true;
      phim.src = './3d/tro-ly.mp4';
    }
    phim.autoplay = true;
    phim.muted = true;
    phim.hidden = false;
    anh.hidden = true;

    const luot = ++luotPhim;
    try {
      const choPhat = phim.play();
      choPhat?.catch(() => {
        if (!doi.con() || luot !== luotPhim) return;
        phim.hidden = true;
        anh.hidden = anhHong;
      });
    } catch {
      phim.hidden = true;
      anh.hidden = anhHong;
    }
  }

  function dongBo() {
    vePhim();
    capNhatCau();
  }

  function loiPhim() {
    phimHong = true;
    dungPhim();
    phim.hidden = true;
    anh.hidden = anhHong;
  }

  function loiAnh() {
    anhHong = true;
    anh.hidden = true;
  }

  phim.addEventListener('error', loiPhim);
  anh.addEventListener('error', loiAnh);
  document.addEventListener('visibilitychange', dongBo);
  giam.addEventListener('change', dongBo);
  hep.addEventListener('change', capNhatCau);

  doi.them(() => {
    document.removeEventListener('visibilitychange', dongBo);
    giam.removeEventListener('change', dongBo);
    hep.removeEventListener('change', capNhatCau);
    phim.removeEventListener('error', loiPhim);
    anh.removeEventListener('error', loiAnh);
    dungPhim();
    huyCau();
    try {
      phim.removeAttribute('src');
      phim.load();
    } catch {
      // Không còn dùng phim sau khi rời tab.
    }
  });

  return {
    goc,
    hien(bat) {
      if (hien === bat) return;
      hien = bat;
      dongBo();
    },
    datTrangThai(gt) {
      trangThai = ['chay', 'nghi', 'dung', 'loi'].includes(gt) ? gt : null;
      capNhatCau();
    },
  };
}

// Hàng đợi nhỏ để không hỏi tất cả các máy cùng lúc.
function hangDoiDoc(doi, toiDa = 3) {
  const ds = [];
  let dangChay = 0;

  function tiep() {
    if (!doi.con()) return;
    while (dangChay < toiDa && ds.length) {
      const viec = ds.shift();
      if (!viec.con()) {
        viec.huy();
        continue;
      }
      dangChay++;
      Promise.resolve()
        .then(viec.lam)
        .then(viec.xong, viec.loi)
        .finally(() => {
          dangChay--;
          tiep();
        })
        .catch(() => {});
    }
  }

  doi.them(() => {
    for (const viec of ds.splice(0)) viec.huy();
  });

  return (lam, con) => new Promise((xong, loi) => {
    ds.push({
      lam,
      con,
      xong,
      loi,
      huy() {
        loi(new DOMException('', 'AbortError'));
      },
    });
    tiep();
  });
}

function thongBaoThu(j) {
  const dong = h('div', {
    class: 'ai-may-tra-loi',
    role: j.ok ? 'status' : 'alert',
  });
  if (j.ok) {
    dong.append(h('strong', {}, 'Đã nhận phản hồi.'));
    if (typeof j.tra_loi_ngan === 'string' && j.tra_loi_ngan) {
      dong.append(h('div', { class: 'ai-may-noi-dung' }, j.tra_loi_ngan));
    }
  } else {
    dong.append(h('span', { class: 'chu-loi' },
      j.thong_diep_ngan || 'Máy AI không trả lời được.'));
  }
  const phu = [];
  if (j.model) phu.push(j.model);
  if (so(j.do_tre_ms)) phu.push(`${dinhDang(j.do_tre_ms)} ms`);
  if (phu.length) dong.append(chuPhu(phu.join(' · ')));
  return dong;
}

function moThu(doi, may, model, khiThieu) {
  let conHop;
  const ketQua = h('div', { class: 'ai-may-ket-qua' });
  const than = h('div', { class: 'ai-p2 ai-p2-cot' },
    h('strong', {}, may.ten || may.id),
    model ? chuPhu(model) : chuPhu('Máy chủ tự chọn model.'),
    h('p', {}, 'Máy chủ sẽ gửi một câu thử ngắn. Lần thử có thể tốn lượt.'),
    ketQua);

  const thu = nut('Gửi câu thử', gui, 'nut-chinh');

  async function gui() {
    if (!conHop?.con() || thu.disabled) return;
    thu.disabled = true;

    function moKhoa() {
      if (conHop.con()) thu.disabled = false;
    }

    await conHop.doc(ketQua,
      async () => {
        thu.disabled = true;
        const j = await goi(`${duongMay(may.id)}/thu-chat`, 'POST',
          model ? { model } : {});
        if (typeof j?.ok !== 'boolean') {
          throw new Error('Không đọc được kết quả thử.');
        }
        return j;
      },
      (j) => {
        thu.textContent = 'Thử lại';
        return thongBaoThu(j);
      },
      {
        chu: 'Đang chờ AI trả lời…',
        choDung: true,
        hoiDung: `Dừng chờ câu trả lời của «${may.ten || may.id}»? Máy chủ có thể vẫn xử lý câu thử.`,
        khiDung: moKhoa,
        thieu() {
          khiThieu();
          conHop.hop.dong();
        },
        xong: moKhoa,
      });
  }

  conHop = doi.mo({
    ten: 'Thử một câu',
    than,
    chan: [
      nut('Đóng', () => conHop.hop.dong()),
      thu,
    ],
  });
}

function moModel(doi, may, khiThieu, coThu, thieuThu) {
  const tai = h('div', { class: 'ai-p2-tai' });
  const noiDung = h('div', { class: 'ai-may-ds-model', hidden: true });
  const than = h('div', { class: 'ai-p2 ai-p2-cot' }, tai, noiDung);
  const conHop = doi.mo({
    ten: 'Model đang có',
    phu: may.ten || may.id,
    than,
  });
  if (!conHop) return;

  let danhSachModel = [];
  const ds = danhSach({
    ma: `ai-may-model-${may.id}`,
    nhan: 'Tìm model',
    nguong: 6,
    khoa: (m) => m.id,
    chu: (m) => `${m.id} ${m.nhom} ${(m.kha_nang || []).join(' ')}`,
    dau: (m) => JSON.stringify([m, coThu()]),
    rong: 'Máy chưa trả về model nào.',
    veDong(m) {
      const phu = [
        m.nhom,
        m.mac_dinh ? 'Mặc định' : '',
        m.bat === false ? 'Đang tắt' : '',
      ].filter(Boolean).join(' · ');
      const thu = coThu() && m.bat === true;
      return hangMuc({
        ten: m.id,
        phu,
        phai: thu ? 'Thử' : null,
        bam: thu ? () => moThu(conHop, may, m.id, () => {
          thieuThu();
          ds.dat(danhSachModel);
        }) : undefined,
      });
    },
  });

  noiDung.append(ds.goc);
  void conHop.doc(tai,
    async () => kiemMang(await goi(`${duongMay(may.id)}/model`), 'models'),
    (models) => {
      const daCo = new Set();
      danhSachModel = models.filter((m) => {
        if (typeof m?.id !== 'string' || !m.id || daCo.has(m.id)) return false;
        daCo.add(m.id);
        return true;
      });
      noiDung.hidden = false;
      ds.dat(danhSachModel);
    },
    {
      chu: 'Đang hỏi danh sách model…',
      choDung: true,
      thieu() {
        khiThieu();
        conHop.hop.dong();
      },
    });
}

function moDoGPU(doi, may, diaChi, khiDo, khiThieu) {
  const ketQua = h('div', { class: 'ai-may-ket-qua' });
  const than = h('div', { class: 'ai-p2 ai-p2-cot' },
    h('strong', {}, may.ten || may.id),
    chuPhu(diaChi),
    ketQua);
  let conHop;
  const capNhat = nut('Đo lại', doLai, 'nut-chinh');

  conHop = doi.mo({
    ten: 'Card đồ hoạ và hàng đợi',
    than,
    chan: [nut('Đóng', () => conHop.hop.dong()), capNhat],
  });
  if (!conHop) return;

  function hienKetQua(j) {
    const goc = h('div', { class: 'ai-p2-cot' });
    if (!j.ok) {
      goc.append(h('p', { class: 'chu-loi', role: 'alert' },
        'Không đọc được tình trạng máy.'));
      return goc;
    }

    if (j.telemetry?.ok === true) {
      const viec = cacViec(j.hang_doi);
      if (viec) goc.append(viec);
      const card = cacCard(j.gpu);
      if (card.childElementCount) goc.append(card);
    }

    const daNap = new Set(Array.isArray(j.mo_hinh_da_nap) ? j.mo_hinh_da_nap : []);
    const tatCa = [...new Set([
      ...(Array.isArray(j.mo_hinh) ? j.mo_hinh : []),
      ...daNap,
    ])];

    if (tatCa.length) {
      const ds = danhSach({
        ma: `ai-may-do-model-${may.id}`,
        nhan: 'Tìm model',
        khoa: (id) => id,
        chu: (id) => id,
        veDong: (id) => hangMuc({
          ten: id,
          phai: daNap.has(id) ? 'Đã nạp' : null,
          trangThai: daNap.has(id) ? 'tot' : undefined,
        }),
      });
      ds.dat(tatCa);
      goc.append(h('h3', {}, 'Model trên máy'), ds.goc);
    }

    if (!goc.childElementCount) {
      goc.append(trong('Chưa có số đo hoặc danh sách model.'));
    }
    return goc;
  }

  async function doLai() {
    if (!conHop.con() || capNhat.disabled) return;
    capNhat.disabled = true;
    function moKhoa() {
      if (conHop.con()) capNhat.disabled = false;
    }

    await conHop.doc(ketQua,
      async () => {
        capNhat.disabled = true;
        const j = await goi('api/modules/do-nut-gpu', 'POST', {
          base_url: diaChi,
        });
        if (typeof j?.ok !== 'boolean') {
          throw new Error('Không đọc được số đo của máy.');
        }
        return j;
      },
      (j) => {
        khiDo(j);
        return hienKetQua(j);
      },
      {
        chu: 'Đang đo trên máy AI…',
        choDung: true,
        khiDung: moKhoa,
        thieu() {
          khiThieu();
          conHop.hop.dong();
        },
        xong: moKhoa,
      });
  }

  void doLai();
}

function moThemMay(doi, daThem, daCo, thieu) {
  const id = oNhap('', { autocapitalize: 'none' });
  const tienTo = oNhap('', { autocapitalize: 'none' });
  const diaChi = oNhap('', {
    type: 'url',
    inputmode: 'url',
    autocapitalize: 'none',
  });
  const khoa = oNhap('', {
    type: 'password',
    autocomplete: 'new-password',
    autocapitalize: 'none',
  });
  const model = oNhap('', { autocapitalize: 'none' });

  const vungKiem = h('div', { class: 'ai-may-ket-qua' });
  const vungLoi = h('div', { class: 'ai-may-ket-qua', role: 'alert' });
  const vungTieuDe = h('div', { class: 'ai-p2-cot' });
  const cacTieuDe = [];
  let conHop;
  let daKiem = false;
  let dangLuu = false;
  let lanDoi = 0;

  const kiem = nut('Kiểm tra', kiemTra, 'nut-chinh');
  const luu = nut('Lưu máy', luuMay, 'nut-chinh', { disabled: true });
  const huy = nut('Huỷ', () => conHop.hop.dong());

  function doiNhap() {
    if (!conHop?.con() || dangLuu) return;
    lanDoi++;
    daKiem = false;
    luu.disabled = true;
    kiem.disabled = false;
    kiem.classList.add('nut-chinh');
    conHop.boDoc(vungKiem);
    vungKiem.removeAttribute('aria-busy');
    vungKiem.replaceChildren();
    vungLoi.replaceChildren();
  }

  function themTieuDe() {
    const ten = oNhap('', {
      'aria-label': 'Tên trường gửi kèm',
      autocapitalize: 'none',
    });
    const giaTri = oNhap('', {
      type: 'password',
      autocomplete: 'new-password',
      'aria-label': 'Giá trị trường gửi kèm',
      autocapitalize: 'none',
    });
    const muc = { ten, giaTri };
    const dong = h('div', { class: 'ai-may-tieu-de' },
      truong('Tên trường', ten),
      truong('Giá trị', giaTri),
      nut('Bỏ', () => {
        giaTri.value = '';
        const i = cacTieuDe.indexOf(muc);
        if (i >= 0) cacTieuDe.splice(i, 1);
        dong.remove();
        doiNhap();
      }, 'nut-nho'));
    cacTieuDe.push(muc);
    ten.addEventListener('input', doiNhap);
    giaTri.addEventListener('input', doiNhap);
    vungTieuDe.append(dong);
    ten.focus();
    doiNhap();
  }

  const nangCao = h('details', { class: 'ai-cb-chi-tiet' },
    h('summary', {}, 'Kiểm tra thêm'),
    h('div', { class: 'ai-p2-cot' },
      truong('Tên model cần kiểm tra', model, 'Có thể để trống.'),
      vungTieuDe,
      nut('Thêm trường gửi kèm', themTieuDe)));

  // Ô khoá/mật khẩu phải nằm trong form; Enter không gửi trang
  // mà gọi đúng nút đang dùng được: đã kiểm tra thì Lưu máy,
  // chưa kiểm tra thì Kiểm tra (nút Lưu đang bị khoá).
  const than = h('form', {
    class: 'ai-p2 ai-p2-cot ai-may-them',
    autocomplete: 'off',
    onsubmit(e) {
      e.preventDefault();
      if (!luu.disabled) luu.click();
      else if (!kiem.disabled) kiem.click();
    },
  },
    h('div', { class: 'ai-may-hai-o' },
      truong('Mã máy', id),
      truong('Tiền tố model', tienTo)),
    truong('Địa chỉ máy AI', diaChi),
    truong('Khoá API', khoa, 'Để trống nếu máy không cần khoá.'),
    nangCao,
    h('div', { class: 'hang ai-may-kiem' }, kiem),
    vungKiem,
    vungLoi);

  conHop = doi.mo({
    ten: 'Thêm máy AI',
    phu: 'Kiểm tra kết nối trước khi lưu.',
    than,
    chan: [huy, luu],
  });
  if (!conHop) return;

  for (const o of [id, tienTo, diaChi, khoa, model]) {
    o.addEventListener('input', doiNhap);
  }

  conHop.them(() => {
    khoa.value = '';
    model.value = '';
    for (const muc of cacTieuDe) {
      muc.giaTri.value = '';
      muc.ten.value = '';
    }
    cacTieuDe.length = 0;
  });

  function docDuLieu() {
    const ma = id.value.trim();
    const tien = tienTo.value.trim();
    const url = diaChiCongKhai(diaChi.value.trim());

    if (!ma || ma === '.' || ma === '..' || /[\/\\\s]/u.test(ma)) {
      loiNhap(id, 'Hãy nhập mã máy, không có dấu cách hay dấu gạch chéo.');
      return null;
    }
    if (daCo(ma)) {
      loiNhap(id, 'Mã máy này đã có.');
      return null;
    }
    if (!tien || !/^[A-Za-z0-9][A-Za-z0-9._-]{0,40}$/.test(tien)) {
      loiNhap(tienTo, 'Tiền tố bắt đầu bằng chữ hoặc số và dài tối đa 41 ký tự.');
      return null;
    }
    if (!url) {
      loiNhap(diaChi,
        'Nhập địa chỉ HTTP hoặc HTTPS, không kèm mật khẩu, phần truy vấn hay dấu #.');
      return null;
    }

    const chung = { base_url: url };
    if (khoa.value.trim()) chung.api_key = khoa.value.trim();

    const header = Object.create(null);
    const daDung = new Set();
    for (const muc of cacTieuDe) {
      const ten = muc.ten.value.trim();
      const giaTri = muc.giaTri.value;
      if (!ten && !giaTri) continue;
      if (!ten || /[\s:\r\n]/u.test(ten) || daDung.has(ten.toLowerCase())) {
        nangCao.open = true;
        loiNhap(muc.ten, 'Tên trường không hợp lệ hoặc bị trùng.');
        return null;
      }
      if (!giaTri || /[\r\n]/u.test(giaTri)) {
        nangCao.open = true;
        loiNhap(muc.giaTri, 'Hãy nhập giá trị trên một dòng.');
        return null;
      }
      daDung.add(ten.toLowerCase());
      header[ten] = giaTri;
    }
    if (daDung.size) chung.header_them = header;

    const thu = { ...chung };
    if (model.value.trim()) thu.model = model.value.trim();

    return {
      thu,
      luu: { ...chung, id: ma, tien_to: tien },
    };
  }

  async function kiemTra() {
    if (!conHop.con() || kiem.disabled || dangLuu) return;
    const duLieu = docDuLieu();
    if (!duLieu) return;

    const luot = ++lanDoi;
    daKiem = false;
    kiem.disabled = true;
    luu.disabled = true;
    vungLoi.replaceChildren();

    function moKhoa() {
      if (conHop.con() && luot === lanDoi) kiem.disabled = false;
    }

    await conHop.doc(vungKiem,
      async () => {
        if (luot !== lanDoi) throw new DOMException('', 'AbortError');
        kiem.disabled = true;
        const j = await goi('api/modules/tu-xa/kiem-tra', 'POST', duLieu.thu);
        if (typeof j?.ok !== 'boolean') {
          throw new Error('Không đọc được kết quả kiểm tra.');
        }
        return j;
      },
      (j) => {
        if (luot !== lanDoi) return;
        if (!j.ok) {
          const thongBao = {
            khoa: 'Máy không chấp nhận khoá API.',
            han_muc: 'Máy đã hết lượt hoặc đang giới hạn yêu cầu.',
            dia_chi: 'Không đọc được danh sách model tại địa chỉ này.',
            mo_hinh: 'Không tìm thấy model cần kiểm tra.',
          };
          const lyDo = Object.hasOwn(thongBao, j.loai)
            ? thongBao[j.loai] : 'Không kết nối được với máy AI.';
          return h('p', { class: 'chu-loi', role: 'alert' }, lyDo);
        }

        daKiem = true;
        luu.disabled = false;
        kiem.classList.remove('nut-chinh');
        const phu = [];
        if (so(j.so_model)) phu.push(`${j.so_model} model`);
        if (so(j.do_tre_ms)) phu.push(`${dinhDang(j.do_tre_ms)} ms`);
        if (j.mo_hinh_co === true) phu.push('Đã tìm thấy model cần kiểm tra');

        return h('div', { class: 'ai-may-tra-loi', role: 'status' },
          h('strong', { class: 'trang-thai-tot' }, 'Kết nối được.'),
          phu.length ? chuPhu(phu.join(' · ')) : null);
      },
      {
        chu: 'Đang kiểm tra kết nối…',
        choDung: true,
        khiDung: moKhoa,
        thieu() {
          thieu();
          conHop.hop.dong();
        },
        xong: moKhoa,
      });
  }

  async function luuMay() {
    if (!conHop.con() || dangLuu || !daKiem || luu.disabled) return;
    const duLieu = docDuLieu();
    if (!duLieu) return;

    dangLuu = true;
    luu.disabled = true;
    luu.textContent = 'Đang lưu…';
    than.setAttribute('inert', '');
    than.setAttribute('aria-busy', 'true');
    vungLoi.replaceChildren();

    try {
      const j = await goi('api/modules/tu-xa', 'POST', duLieu.luu);
      if (!doi.con()) return;
      if (j?.ok !== true) throw new Error('Máy chủ chưa xác nhận đăng ký máy.');

      if (conHop.con()) conHop.hop.dong();
      if (j.suc_khoe?.ok === false) {
        toast('Đã lưu máy. Lần kiểm tra sau khi lưu không thành công.');
      } else if (j.suc_khoe?.loi) {
        toast('Đã lưu máy nhưng chưa cập nhật được sổ model.');
      } else {
        toast('Đã thêm máy AI.');
      }
      daThem();
    } catch (e) {
      if (!conHop.con()) return;
      if (mo404(e)) {
        thieu();
        conHop.hop.dong();
        return;
      }

      const chu = e?.code === 'duplicate_id'
        ? 'Mã máy đã được dùng.'
        : e?.code === 'duplicate_prefix'
          ? 'Tiền tố model đã được dùng.'
          : e?.message || 'Không lưu được máy AI.';
      vungLoi.replaceChildren(h('p', { class: 'chu-loi' }, chu));
      vungLoi.scrollIntoView({ block: 'nearest' });
    } finally {
      if (conHop.con()) {
        dangLuu = false;
        than.removeAttribute('inert');
        than.removeAttribute('aria-busy');
        luu.disabled = !daKiem;
        luu.textContent = 'Lưu máy';
      }
    }
  }
}

export function ve(cho, nguCanh) {
  const doi = vongDoi(nguCanh);
  const hinh = nhanVat(doi);
  const choDoc = hangDoiDoc(doi);
  const cacMay = new Map();
  let modules = [];
  let daCoDanhSach = false;
  let daDocHeThong = false;
  let coCard = false;
  let coThem = true;
  let dangNap = false;
  let lanNap = 0;

  const soMay = h('div', { class: 'hang ai-may-cac-so' });
  const tinhTrang = h('div', { class: 'chu-phu ai-may-tom-tat', role: 'status' });
  const taiMay = h('div', { class: 'ai-p2-tai' });
  const taiCard = h('div', { class: 'ai-p2-tai' });
  const vungCard = h('section', { class: 'the ai-p2-the', hidden: true });
  const khongCo = h('div', { hidden: true });

  const them = nut('Thêm máy', () => {
    moThemMay(doi, () => { void napMay(); },
      (id) => cacMay.has(id),
      () => {
        coThem = false;
        them.hidden = true;
        capNhatDau();
      });
  }, 'nut-chinh', { 'data-bam': 'tao' });

  const capNhat = nut('Cập nhật', () => {
    if (dangNap) return;
    void napMay(true);
    void napCard();
  });

  const dau = h('section', { class: 'the ai-p2-the ai-may-dau', hidden: true },
    hinh.goc,
    h('div', { class: 'ai-may-dau-chu' },
      h('h2', {}, 'Máy AI'),
      soMay,
      tinhTrang,
      h('div', { class: 'hang ai-may-dau-nut' }, capNhat, them)));

  const ds = danhSach({
    ma: 'ai-trong-nha',
    nhan: 'Tìm máy AI',
    khoa: (m) => m.id,
    chu: (m) => {
      const banGhi = cacMay.get(m.id);
      return `${m.ten} ${m.id} ${m.tien_to} ${banGhi?.diaChi || ''}`;
    },
    dau: (m) => cacMay.get(m.id),
    rong: () => trong('Chưa có máy AI. Bấm «Thêm máy» để kết nối.'),
    veDong(m) {
      const banGhi = cacMay.get(m.id);
      if (!banGhi) return h('div', { hidden: true });
      if (!banGhi.dong) {
        banGhi.dong = taoDong(banGhi);
        if (banGhi.bat) void docSucKhoe(banGhi);
      }
      return banGhi.dong;
    },
  });

  const vungMay = h('section', { class: 'the ai-p2-the ai-may-ds', hidden: true },
    ds.goc);
  const goc = h('div', { class: 'ai-p2 ai-p2-cot ai-trong-nha' },
    dau, taiMay, taiCard, vungCard, vungMay, khongCo);
  cho.replaceChildren(goc);

  function capNhatDau() {
    if (!doi.con()) return;
    const tatCa = [...cacMay.values()];
    const bat = tatCa.filter((m) => m.bat);
    const dangChay = bat.filter((m) => m.trangThai === 'chay');
    const nghi = bat.filter((m) => m.trangThai === 'nghi');
    const loi = bat.filter((m) => m.trangThai === 'loi');
    const coKetNoi = bat.filter((m) => m.ok === true);
    const coNoiDung = daCoDanhSach || coCard;

    dau.hidden = !coNoiDung;
    hinh.hien(coNoiDung);
    them.hidden = !daCoDanhSach || !coThem;
    vungMay.hidden = !daCoDanhSach || (!modules.length && !coThem);

    const cacSo = [];
    if (daCoDanhSach) {
      cacSo.push(oSo({ nhan: 'Máy đã bật', so: bat.length }));
      if (coKetNoi.length) {
        cacSo.push(oSo({ nhan: 'Kết nối được', so: coKetNoi.length }));
      }
    }
    soMay.replaceChildren(...cacSo);
    soMay.hidden = !cacSo.length;

    let trangThai = null;
    let chu = '';
    if (dangChay.length) {
      trangThai = 'chay';
      chu = `${dangChay.length} máy đang xử lý công việc.`;
    } else if (loi.length) {
      trangThai = 'loi';
      chu = `${loi.length} máy không kết nối được.`;
    } else if (bat.length && nghi.length === bat.length) {
      trangThai = 'nghi';
      chu = 'Các máy đang nghỉ.';
    } else if (tatCa.length && !bat.length) {
      trangThai = 'dung';
      chu = 'Các máy đều đã tắt.';
    }

    tinhTrang.textContent = chu;
    tinhTrang.hidden = !chu;
    hinh.datTrangThai(trangThai);

    const coLoi = taiMay.querySelector('.loi') || taiCard.querySelector('.loi');
    const rong = !coNoiDung && daDocHeThong && !dangNap && !coLoi;
    khongCo.hidden = !rong;
    if (rong) khongCo.replaceChildren(trong('Chưa có gì ở đây'));
    else khongCo.replaceChildren();
  }

  function conMay(banGhi) {
    return doi.con() && cacMay.get(banGhi.may.id) === banGhi;
  }

  function veSucKhoe(banGhi) {
    if (!conMay(banGhi) || !banGhi.dong) return;
    const m = banGhi.may;
    const j = banGhi.sucKhoe;
    const duLieu = [];

    banGhi.ten.textContent = m.ten || m.id;
    banGhi.dia.textContent = banGhi.diaChi;
    banGhi.dia.hidden = !banGhi.diaChi;
    banGhi.trang.className = 'ai-may-tinh-trang chu-phu';

    if (!banGhi.bat) {
      banGhi.trang.textContent = 'Đã tắt';
    } else if (banGhi.ok === false) {
      banGhi.trang.textContent = 'Không kết nối được';
      banGhi.trang.classList.add('chu-loi');
    } else if (banGhi.ok === true) {
      banGhi.trang.textContent = 'Kết nối được';
      banGhi.trang.classList.add('trang-thai-tot');
    } else {
      banGhi.trang.textContent = banGhi.dangDoc ? '' : 'Đã bật';
    }

    if (banGhi.bat && j) {
      const khoa = Array.isArray(j.khoa) ? j.khoa[0] : null;
      if (j.ok === true && so(khoa?.so_model)) {
        duLieu.push(`${khoa.so_model} model`);
      }
      const tre = so(j.do_tre_ms) ? j.do_tre_ms : khoa?.do_tre_ms;
      if (so(tre)) duLieu.push(`${dinhDang(tre)} ms`);
    }

    banGhi.phu.textContent = duLieu.join(' · ');
    banGhi.phu.hidden = !duLieu.length;
    banGhi.doGPU.hidden = !(banGhi.bat && banGhi.may.la_nut_gpu === true
      && banGhi.diaChi && banGhi.coDo);
    banGhi.model.hidden = !banGhi.bat || !banGhi.coModel;
    banGhi.thu.hidden = !banGhi.bat || !banGhi.coThu;
    banGhi.lamMoi.hidden = !banGhi.bat || !banGhi.coSucKhoe;
    banGhi.lamMoi.disabled = banGhi.dangDoc;
    banGhi.soDo.replaceChildren();

    if (banGhi.bat && j?.la_nut_gpu === true) {
      if (j.lan_cuoi_thay && j.hang_doi) {
        const viec = cacViec(j.hang_doi);
        if (viec) banGhi.soDo.append(viec);
      }
      if (Array.isArray(j.gpu) && j.gpu.length) {
        const card = cacCard(j.gpu);
        if (card.childElementCount) banGhi.soDo.append(card);
      }
    }
    banGhi.soDo.hidden = !banGhi.soDo.childElementCount;
    capNhatDau();
  }

  function nhanSucKhoe(banGhi, j) {
    if (!conMay(banGhi)) return;
    banGhi.sucKhoe = j;
    banGhi.ok = j.ok;
    banGhi.diaChi = diaChiCongKhai(j.base_url);
    banGhi.trangThai = null;
    if (j.bat === false) {
      banGhi.bat = false;
      banGhi.trangThai = 'dung';
    } else if (j.ok === false) {
      banGhi.trangThai = 'loi';
    } else if (j.la_nut_gpu === true && j.lan_cuoi_thay
      && so(j.hang_doi?.dang_chay)) {
      banGhi.trangThai = j.hang_doi.dang_chay > 0 ? 'chay' : 'nghi';
    }
    veSucKhoe(banGhi);
  }

  async function docSucKhoe(banGhi) {
    if (!conMay(banGhi) || !banGhi.bat || !banGhi.coSucKhoe) return;

    const luot = ++banGhi.luot;
    const dung = () => conMay(banGhi) && banGhi.luot === luot && banGhi.bat;
    banGhi.dangDoc = true;
    veSucKhoe(banGhi);

    function xong() {
      if (!conMay(banGhi) || banGhi.luot !== luot) return;
      banGhi.dangDoc = false;
      veSucKhoe(banGhi);
    }

    await doi.doc(banGhi.tai,
      async () => {
        if (!dung()) throw new DOMException('', 'AbortError');
        banGhi.dangDoc = true;
        banGhi.lamMoi.disabled = true;
        const j = await choDoc(
          () => goi(`${duongMay(banGhi.may.id)}/suc-khoe`),
          dung,
        );
        if (typeof j?.ok !== 'boolean' || typeof j.base_url !== 'string') {
          throw new Error('Không đọc được tình trạng của máy AI.');
        }
        return j;
      },
      (j) => {
        if (dung()) nhanSucKhoe(banGhi, j);
      },
      {
        chu: 'Đang kiểm tra máy…',
        choDung: true,
        hoiDung: `Dừng chờ kết quả kiểm tra «${banGhi.may.ten || banGhi.may.id}»?`,
        khiDung: xong,
        thieu() {
          if (!dung()) return;
          banGhi.coSucKhoe = false;
          banGhi.sucKhoe = null;
          banGhi.ok = null;
          banGhi.trangThai = null;
        },
        loi() {
          if (!dung()) return;
          banGhi.sucKhoe = null;
          banGhi.ok = null;
          banGhi.trangThai = null;
        },
        xong,
      });
  }

  function ngatDoc(banGhi) {
    banGhi.luot++;
    banGhi.dangDoc = false;
    if (banGhi.tai) {
      doi.boDoc(banGhi.tai);
      banGhi.tai.replaceChildren();
      banGhi.tai.removeAttribute('aria-busy');
    }
  }

  function moTacVu(banGhi) {
    if (!conMay(banGhi)) return;
    const m = banGhi.may;
    const ten = m.ten || m.id;
    const than = h('div', { class: 'ai-p2 ai-p2-cot' });
    const conHop = doi.mo({
      ten: 'Quản lý máy AI',
      phu: ten,
      than,
    });
    if (!conHop) return;

    const batTat = oTich({
      nhan: 'Bật máy AI',
      gt: banGhi.bat,
      tat: banGhi.dangGhi,
      async doi(bat) {
        if (!conHop.con() || !conMay(banGhi) || banGhi.dangGhi) {
          throw new DOMException('', 'AbortError');
        }
        if (!bat) {
          const dongY = await conHop.xacNhan({
            ten: 'Tắt máy AI?',
            chu: `Các yêu cầu mới sẽ không dùng «${ten}» cho tới khi bật lại.`,
            nut: 'Tắt máy',
            nguyHiem: true,
          });
          if (!dongY || !conHop.con()) throw new DOMException('', 'AbortError');
        }

        banGhi.dangGhi = true;
        go.disabled = true;
        try {
          const j = await goi(`${duongMay(m.id)}/bat-tat`, 'POST', { bat });
          if (!conMay(banGhi)) throw new DOMException('', 'AbortError');
          if (j?.ok !== true || j.bat !== bat) {
            throw new Error('Máy chủ chưa xác nhận thay đổi.');
          }

          ngatDoc(banGhi);
          banGhi.bat = j.bat;
          banGhi.sucKhoe = null;
          banGhi.ok = null;
          banGhi.trangThai = bat ? null : 'dung';
          banGhi.coSucKhoe = true;
          veSucKhoe(banGhi);
          if (bat) void docSucKhoe(banGhi);
          toast(bat ? 'Đã bật máy AI.' : 'Đã tắt máy AI.');
        } catch (e) {
          if (mo404(e)) {
            batTat.hidden = true;
            banGhi.coBatTat = false;
            throw new DOMException('', 'AbortError');
          }
          throw e;
        } finally {
          banGhi.dangGhi = false;
          if (conHop.con()) go.disabled = false;
        }
      },
    });

    const go = nut('Gỡ máy', async () => {
      if (!conHop.con() || banGhi.dangGhi || !conMay(banGhi)) return;
      const dongY = await conHop.xacNhan({
        ten: 'Gỡ máy AI?',
        chu: `Gỡ cấu hình kết nối của «${ten}». Không thể hoàn tác. Muốn dùng lại phải thêm máy từ đầu.`,
        nut: 'Gỡ máy',
        nguyHiem: true,
      });
      if (!dongY || !conHop.con() || !conMay(banGhi)) return;

      banGhi.dangGhi = true;
      go.disabled = true;
      go.textContent = 'Đang gỡ…';
      try {
        const j = await goi(duongMay(m.id), 'DELETE');
        if (!conMay(banGhi)) return;
        if (j?.ok !== true) throw new Error('Máy chủ chưa xác nhận gỡ máy.');
        ngatDoc(banGhi);
        cacMay.delete(m.id);
        modules = modules.filter((x) => x.id !== m.id);
        ds.dat(modules);
        capNhatDau();
        if (conHop.con()) conHop.hop.dong();
        toast(j.canh_bao || 'Đã gỡ máy AI.');
      } catch (e) {
        if (!conHop.con()) return;
        if (mo404(e)) {
          go.hidden = true;
          banGhi.coGo = false;
        } else {
          toast(e?.message || 'Không gỡ được máy AI.');
        }
      } finally {
        banGhi.dangGhi = false;
        if (conHop.con()) {
          go.disabled = false;
          go.textContent = 'Gỡ máy';
        }
      }
    }, 'nut-nguy');

    batTat.hidden = !banGhi.coBatTat;
    go.hidden = !banGhi.coGo;
    go.disabled = banGhi.dangGhi;
    than.append(
      hangMuc({ ten: 'Mã máy', phai: m.id }),
      m.tien_to ? hangMuc({ ten: 'Tiền tố model', phai: m.tien_to }) : h('span', { hidden: true }),
      batTat,
      go,
    );
    conHop.them(() => {
      if (banGhi.menu) banGhi.menu.hidden = !banGhi.coGo && !banGhi.coBatTat;
    });
  }

  function taoDong(banGhi) {
    const m = banGhi.may;
    const ten = m.ten || m.id;
    banGhi.ten = h('strong', {}, ten);
    banGhi.dia = h('span', { class: 'chu-phu ai-may-dia', hidden: true });
    banGhi.trang = h('span', { class: 'chu-phu ai-may-tinh-trang' });
    banGhi.phu = h('span', { class: 'chu-phu', hidden: true });
    banGhi.tai = h('div', { class: 'ai-p2-tai' });
    banGhi.soDo = h('div', { class: 'ai-may-so-do', hidden: true });

    banGhi.menu = nut(bieuTuong('ba-cham'), () => moTacVu(banGhi), 'nut-icon', {
      'aria-label': `Quản lý ${ten}`,
      title: 'Quản lý máy',
      'aria-haspopup': 'dialog',
    });

    function thieuThu() {
      banGhi.coThu = false;
      banGhi.thu.hidden = true;
    }

    banGhi.model = nut('Model', () => {
      moModel(doi, banGhi.may,
        () => {
          banGhi.coModel = false;
          banGhi.model.hidden = true;
        },
        () => banGhi.coThu, thieuThu);
    }, 'nut-nho', { 'aria-label': `Xem model của ${ten}` });

    banGhi.thu = nut('Thử một câu', () => {
      moThu(doi, banGhi.may, '', thieuThu);
    }, 'nut-nho', { 'aria-label': `Thử một câu với ${ten}` });

    banGhi.lamMoi = nut('Kiểm tra', () => docSucKhoe(banGhi), 'nut-nho', {
      'aria-label': `Kiểm tra ${ten}`,
    });

    banGhi.doGPU = nut('Đo GPU', () => {
      const dia = banGhi.diaChi;
      if (!dia || !banGhi.bat) return;
      const luot = banGhi.luot;
      moDoGPU(doi, banGhi.may, dia, (j) => {
        if (!conMay(banGhi) || !banGhi.bat || banGhi.luot !== luot) return;
        if (j.telemetry?.ok === true && so(j.hang_doi?.dang_chay)) {
          banGhi.trangThai = j.hang_doi.dang_chay > 0 ? 'chay' : 'nghi';
          capNhatDau();
        }
      }, () => {
        banGhi.coDo = false;
        banGhi.doGPU.hidden = true;
      });
    }, 'nut-nho', {
      hidden: true,
      'aria-label': `Đo card đồ hoạ của ${ten}`,
    });

    const dong = h('article', { class: 'ai-may-dong' },
      h('div', { class: 'ai-may-hang-dau' },
        h('div', { class: 'ai-may-ten' },
          banGhi.ten,
          banGhi.dia),
        banGhi.trang,
        banGhi.menu),
      banGhi.phu,
      banGhi.tai,
      banGhi.soDo,
      h('div', { class: 'hang ai-may-nut' },
        banGhi.model, banGhi.thu, banGhi.doGPU, banGhi.lamMoi));
    banGhi.dong = dong;
    veSucKhoe(banGhi);
    return dong;
  }

  function doiDanhSach(dsMoi, lamMoi) {
    const co = new Set();
    const moi = [];

    for (const m of dsMoi) {
      if (!m || typeof m.id !== 'string' || !m.id || co.has(m.id)) continue;
      if (m.tu_xa !== true || (m.loai !== 'ai' && m.la_nut_gpu !== true)) continue;
      co.add(m.id);
      moi.push(m);
      let banGhi = cacMay.get(m.id);

      if (!banGhi) {
        banGhi = {
          may: m,
          bat: m.bat !== false,
          ok: null,
          trangThai: null,
          diaChi: '',
          sucKhoe: null,
          dong: null,
          luot: 0,
          dangDoc: false,
          dangGhi: false,
          coModel: true,
          coThu: true,
          coDo: true,
          coSucKhoe: true,
          coBatTat: true,
          coGo: true,
        };
        cacMay.set(m.id, banGhi);
      } else if (!banGhi.dangGhi) {
        const vuaBat = !banGhi.bat;
        banGhi.may = m;
        banGhi.bat = m.bat !== false;
        if (banGhi.dong) {
          veSucKhoe(banGhi);
          if ((lamMoi || vuaBat) && banGhi.bat) {
            banGhi.coSucKhoe = true;
            void docSucKhoe(banGhi);
          }
        }
      }
    }

    for (const [id, banGhi] of cacMay) {
      if (co.has(id)) continue;
      // Tuyến tính năng bỏ qua máy đã tắt.
      // Giữ dòng vừa tắt để người dùng có thể bật lại trong tab này.
      if (!banGhi.bat || banGhi.dangGhi) {
        moi.push(banGhi.may);
        continue;
      }
      ngatDoc(banGhi);
      cacMay.delete(id);
    }
    modules = moi;
    daCoDanhSach = true;
    ds.dat(modules);
    capNhatDau();
  }

  async function napMay(lamMoi = false) {
    if (!doi.con()) return;
    const luot = ++lanNap;
    dangNap = true;
    capNhat.disabled = true;
    khongCo.hidden = true;

    await doi.doc(taiMay,
      async () => kiemMang(await goi('api/tinh-nang'), 'modules'),
      (dsMoi) => {
        if (luot === lanNap) doiDanhSach(dsMoi, lamMoi);
      },
      {
        chu: 'Đang đọc danh sách máy AI…',
        thieu() {
          daCoDanhSach = false;
          for (const banGhi of cacMay.values()) ngatDoc(banGhi);
          cacMay.clear();
          modules = [];
          ds.dat([]);
        },
        xong() {
          if (luot !== lanNap) return;
          dangNap = false;
          capNhat.disabled = false;
          capNhatDau();
        },
      });
  }

  async function napCard() {
    if (!doi.con()) return;
    await doi.doc(taiCard,
      () => goi('api/he-thong'),
      (j) => {
        if (j?.gpu !== null && !Array.isArray(j?.gpu)) {
          throw new Error('Không đọc được thông tin card đồ hoạ.');
        }
        const card = cacCard(j.gpu || []);
        coCard = card.childElementCount > 0;
        vungCard.hidden = !coCard;
        if (coCard) {
          vungCard.replaceChildren(h('h2', {}, 'Card đồ hoạ của máy chủ'), card);
        } else {
          vungCard.replaceChildren();
        }
      },
      {
        chu: 'Đang đọc card đồ hoạ…',
        thieu() {
          coCard = false;
          vungCard.hidden = true;
          vungCard.replaceChildren();
        },
        xong() {
          daDocHeThong = true;
          capNhatDau();
        },
      });
  }

  doi.them(() => {
    for (const banGhi of cacMay.values()) ngatDoc(banGhi);
    cacMay.clear();
    modules = [];
  });

  void napMay();
  void napCard();
  return doi.don;
}
