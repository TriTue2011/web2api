import {
  h, oTich, nhomTich, oXo, chonXo, hangMuc, toast, trong, mo404,
} from '../bo-phan.js';
import {
  goi, duongMay, kiemMang, nut, truong, oNhap, loiNhap,
  danhSach, chuPhu,
} from './chung2.js';

export const cacVai = [
  { ma: 'ke_hoach', ten: 'Kế hoạch' },
  { ma: 'viet', ten: 'Viết' },
  { ma: 'kiem', ten: 'Kiểm' },
  { ma: 'soat', ten: 'Soát' },
];

const TEN_CAM = new Set(['combo', 'trang-thai', 'vi-tri']);
const TEN_DUNG = /^[a-z0-9_-]{2,41}$/;
const MODEL_DUNG = /^[A-Za-z0-9][A-Za-z0-9._-]{0,40}\/[!-~]{1,200}$/;
const KHA_NANG_DUNG = /^[a-z][a-z0-9_]{0,30}$/;

function modelHopLe(model) {
  return MODEL_DUNG.test(model) && !model.startsWith('combo/');
}

function tenViec(ma) {
  const ten = {
    chat: 'Trò chuyện',
    anh: 'Tạo ảnh',
    video: 'Tạo video',
    nhac: 'Tạo nhạc',
    tim_kiem: 'Tìm kiếm',
  };
  return Object.hasOwn(ten, ma) ? ten[ma] : ma;
}

function tenVai(ma, huongDan) {
  return huongDan?.vi_tri?.find((v) => v.ma === ma)?.ten
    || cacVai.find((v) => v.ma === ma)?.ten
    || ma;
}

// Chỉ dùng danh sách model được API trả về.
// Gợi ý không được coi là danh sách đầy đủ của từng hãng.
function chonModel({
  doi, hienTai, layDanhBa, goiY, layCombos, chon, cam = new Set(),
}) {
  const maModel = oNhap(hienTai || '', {
    'aria-label': 'Mã model',
    autocapitalize: 'none',
  });
  const vungMay = h('div', { class: 'ai-cb-chon-may' });
  const vungTai = h('div', { class: 'ai-p2-tai' });
  const vungLoc = h('div', { class: 'hang ai-cb-loc-model' });
  const vungDs = h('div', { class: 'ai-cb-ds-model' });
  const than = h('div', { class: 'ai-p2 ai-p2-cot' },
    truong('Mã model', maModel, 'Nhập đầy đủ tiền tố và tên, cách nhau bằng dấu /.'),
    vungMay, vungLoc, vungTai, vungDs);

  let conHop;
  let locViec = '';
  let cacModel = [];
  let maMay = '';
  const ba = layDanhBa();

  function nhan(model) {
    if (!conHop?.con()) return;
    const gt = String(model || '').trim();
    if (!modelHopLe(gt)) {
      loiNhap(maModel, 'Mã model chưa đúng. Hãy kiểm tra tiền tố và tên.');
      return;
    }
    if (cam.has(gt)) {
      loiNhap(maModel, 'Model này đã ở nhóm kia. Một model chỉ ở một nhóm.');
      return;
    }
    chon(gt);
    conHop.hop.dong();
  }

  const dongY = nut('Chọn model', () => nhan(maModel.value), 'nut-chinh');
  conHop = doi.mo({
    ten: hienTai ? 'Đổi model' : 'Thêm AI',
    than,
    chan: [
      nut('Huỷ', () => conHop.hop.dong()),
      dongY,
    ],
  });
  if (!conHop) return;

  maModel.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' && !e.isComposing) {
      e.preventDefault();
      nhan(maModel.value);
    }
  });

  const ds = danhSach({
    ma: 'ai-combo-chon-model',
    nhan: 'Tìm model hoặc hãng',
    khoa: (m) => m.id,
    chu: (m) => `${m.id} ${m.ten} ${m.viec.join(' ')}`,
    dau: (m) => JSON.stringify(m),
    loc: (m) => !locViec || m.viec.includes(locViec),
    rong: 'Chưa có model để chọn. Có thể nhập mã model ở trên.',
    veDong(m) {
      const phu = [
        m.ten,
        m.viec.map(tenViec).join(', '),
        m.bat === false ? 'Đang tắt' : '',
      ].filter(Boolean).join(' · ');
      const dong = hangMuc({
        ten: m.id,
        phu,
        phai: cam.has(m.id)
          ? 'Đã ở nhóm kia'
          : m.id === hienTai ? 'Đang chọn' : 'Chọn',
        bam: () => nhan(m.id),
      });
      if (m.bat === false || cam.has(m.id)) dong.disabled = true;
      return dong;
    },
  });
  vungDs.append(ds.goc);

  function datModel(moi) {
    const map = new Map();
    for (const m of moi) {
      if (m?.id && !map.has(m.id)) map.set(m.id, m);
    }
    cacModel = [...map.values()];
    locViec = '';
    const viec = [...new Set(cacModel.flatMap((m) => m.viec))];
    vungLoc.replaceChildren();
    if (viec.length > 1) {
      vungLoc.append(oXo({
        nhan: 'Dùng cho',
        gt: '',
        muc: [
          { gt: '', chu: 'Tất cả' },
          ...viec.map((v) => ({
            gt: v,
            chu: `${tenViec(v)} (${cacModel.filter((m) => m.viec.includes(v)).length})`,
          })),
        ],
        doi(v) {
          locViec = v;
          ds.locLai();
        },
      }));
    }
    ds.tim.value = '';
    ds.dat(cacModel);
    ds.locLai();
    vungDs.hidden = false;
  }

  function deXuat() {
    const dsGoiY = (goiY || []).map((m) => ({
      id: m.model,
      ten: m.ten_module || ba.ten(m.model, m.module_id),
      viec: ['chat'],
      bat: true,
    }));
    const daLuu = [];
    for (const c of layCombos()) {
      for (const b of c.buoc) {
        daLuu.push({
          id: b.model,
          ten: ba.ten(b.model),
          viec: c.kha_nang || [],
        });
      }
      for (const b of c.phu || []) {
        const id = typeof b === 'string' ? b : b.model;
        daLuu.push({ id, ten: ba.ten(id), viec: c.kha_nang || [] });
      }
      if (c.nhom) {
        for (const v of cacVai) {
          if (v.ma === 'viet') continue;
          for (const id of c.nhom[v.ma] || []) {
            daLuu.push({ id, ten: ba.ten(id), viec: c.kha_nang || [] });
          }
        }
      }
    }
    datModel([...dsGoiY, ...daLuu]);
  }

  function doiMay(id) {
    maMay = id;
    conHop.boDoc(vungTai);
    vungTai.replaceChildren();
    vungTai.hidden = true;
    vungLoc.replaceChildren();
    vungDs.hidden = true;

    if (!id) {
      deXuat();
      return;
    }

    void conHop.doc(vungTai,
      async () => kiemMang(await goi(`${duongMay(id)}/model`), 'models'),
      (models) => {
        if (maMay !== id) return;
        datModel(models.map((m) => ({
          id: m.id,
          ten: ba.ten(m.id, id),
          viec: Array.isArray(m.kha_nang) ? m.kha_nang : [m.nhom].filter(Boolean),
          bat: m.bat,
        })));
      },
      {
        chu: 'Đang lấy danh sách model…',
        choDung: true,
        thieu() {
          vungDs.hidden = true;
          vungLoc.replaceChildren();
        },
      });
  }

  const modules = [...ba.theoId.values()].filter((m) => m.loai === 'ai');
  const hang = new Map(modules.map((m) => [m.id, m.ten || m.id]));
  for (const m of goiY || []) {
    if (m.module_id && !hang.has(m.module_id)) {
      hang.set(m.module_id, m.ten_module || m.module_id);
    }
  }
  if (hang.size) {
    const chonHang = oXo({
      nhan: 'Nguồn',
      gt: '',
      muc: [
        { gt: '', chu: 'Gợi ý và model đã lưu' },
        ...[...hang].map(([id, ten]) => ({ gt: id, chu: ten })),
      ],
      doi: doiMay,
    });
    vungMay.append(chonHang);
  }
  deXuat();
}

// Mỗi vai có danh sách kỹ năng riêng.
// Chỉ dùng những tên đã có trong combo hoặc do người quản trị nhập.
function suaKyNang({ doi, vai, ten, nhom, layCombos, capNhat, huongDan }) {
  const daChon = new Set(nhom.ky_nang?.[vai] || []);
  const tenDaBiet = new Set(daChon);

  for (const c of layCombos()) {
    if (!c.nhom?.ky_nang) continue;
    for (const ds of Object.values(c.nhom.ky_nang)) {
      if (!Array.isArray(ds)) continue;
      for (const k of ds) {
        if (typeof k === 'string' && k.trim()) tenDaBiet.add(k);
      }
    }
  }

  for (const ds of Object.values(nhom.ky_nang || {})) {
    if (Array.isArray(ds)) {
      for (const k of ds) tenDaBiet.add(k);
    }
  }

  const o = oNhap('', { 'aria-label': 'Tên kỹ năng' });
  const so = h('span', { class: 'chu-phu', role: 'status' });
  const vung = h('div', { class: 'ai-cb-ky-nang' });
  let conHop;

  function dem() {
    so.textContent = `Đã chọn ${daChon.size} kỹ năng`;
  }

  function oKyNang(k) {
    return oTich({
      nhan: k,
      gt: daChon.has(k),
      doi(bat) {
        if (bat) daChon.add(k);
        else daChon.delete(k);
        dem();
      },
    });
  }

  const ds = danhSach({
    ma: `ai-combo-ky-nang-${vai}`,
    nhan: 'Tìm kỹ năng',
    khoa: (k) => k,
    chu: (k) => k,
    dau: (k) => `${k}:${daChon.has(k)}`,
    rong: 'Nhập tên kỹ năng muốn dùng cho vai này.',
    veDong: oKyNang,
  });

  function hien() {
    const tatCa = [...tenDaBiet];
    if (tatCa.length > 8) {
      ds.dat(tatCa);
      vung.replaceChildren(ds.goc);
    } else if (tatCa.length) {
      vung.replaceChildren(nhomTich([{ muc: tatCa.map(oKyNang) }]));
    } else {
      vung.replaceChildren(trong('Nhập tên kỹ năng muốn dùng cho vai này.'));
    }
    dem();
  }

  function them() {
    const k = o.value.trim();
    if (!k) {
      loiNhap(o, 'Hãy nhập tên kỹ năng.');
      return;
    }
    tenDaBiet.add(k);
    daChon.add(k);
    o.value = '';
    ds.tim.value = '';
    hien();
    o.focus();
  }

  o.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' && !e.isComposing) {
      e.preventDefault();
      them();
    }
  });

  const than = h('div', { class: 'ai-p2 ai-p2-cot' },
    chuPhu(huongDan?.luu_y_ky_nang || 'Chọn kỹ năng cho phép AI dùng khi làm vai này.'),
    h('div', { class: 'hang ai-cb-them-ky-nang' },
      o, nut('Thêm', them)),
    so, vung);

  conHop = doi.mo({
    ten: `Kỹ năng: ${ten}`,
    than,
    chan: [
      nut('Huỷ', () => conHop.hop.dong()),
      nut('Áp dụng', () => {
        if (!conHop.con()) return;
        nhom.ky_nang ||= {};
        nhom.ky_nang[vai] = [...daChon];
        capNhat();
        conHop.hop.dong();
      }, 'nut-chinh'),
    ],
  });
  if (conHop) hien();
}

export function moCombo({
  doi, combo, tong, layDanhBa, layCombos, ghi,
}) {
  if (!doi.con()) return;

  const moi = !combo;
  const ban = moi
    ? { ten: '', mo_ta: '', kha_nang: ['chat'], buoc: [] }
    : structuredClone(combo);
  let nhom = ban.nhom ? structuredClone(ban.nhom) : {
    ke_hoach: [],
    kiem: [],
    soat: [],
    ky_nang: {},
  };

  let coNhom = !!ban.nhom;
  // Nhóm Phụ cùng khuôn bước với nhóm Chính; rỗng là Bình đẳng.
  ban.phu = (Array.isArray(ban.phu) ? ban.phu : [])
    .map((b) => (typeof b === 'string' ? { model: b, bat: true } : b));
  let chinhPhu = ban.phu.length > 0;
  let nhomHienTai = 'chinh';
  let vaiHienTai = 'viet';
  let huongDan = null;
  let goiY = [];
  let dangGhi = false;
  let dangKeo = null;
  let conHop;

  const ten = oNhap(ban.ten, {
    id: 'ten-combo-moi',
    autocapitalize: 'none',
    maxlength: 41,
    readonly: !moi,
  });
  const moTa = h('textarea', {
    class: 'o-nhap',
    rows: 2,
    autocomplete: 'off',
  });
  moTa.value = ban.mo_ta || '';

  const khaNang = oNhap(ban.kha_nang.join(', '), {
    autocapitalize: 'none',
  });

  const vungGoiY = h('div', { class: 'ai-cb-goi-y' });
  const vungTaiVai = h('div', { class: 'ai-p2-tai' });
  const vungVong = h('div', { class: 'ai-cb-so-vong' });
  const chonVai = h('div', { class: 'ai-cb-chon-vai' });
  const ghiChuVai = h('div', { class: 'ai-cb-ghi-vai chu-phu' });
  const vungBuoc = h('div', {
    class: 'ai-cb-cac-buoc',
    role: 'list',
    'aria-label': 'Thứ tự model',
  });
  const baoTrong = h('div', { class: 'ai-cb-trong chu-phu' });
  const bao = h('div', { class: 'chu-loi', role: 'alert', hidden: true });
  const tenDanhSach = h('h3', {});
  const vungNhom = h('div', { class: 'ai-cb-nhom' });
  const vungKieu = h('div', { class: 'ai-cb-kieu' });
  const giaiThichCP = h('div', { class: 'chu-phu', hidden: true },
    'Chính trả lời. Gặp câu khó thì Chính hỏi thêm nhóm Phụ.');
  const vungNhomCP = h('div', { class: 'ai-cb-chon-nhom-cp' });
  const vungTrangThai = h('div', { class: 'ai-cb-trang-thai' });
  // Nguyên nhân gốc: lớp chi-doc-man-hinh thu phần tử còn 1px và cắt chữ,
  // còn quy tắc ghi đè trong kieu-2.css viết ".ai-p2 .ai-cb-sua" (hai phần tử
  // lồng nhau) trong khi thân popup mang cả hai lớp trên cùng một phần tử,
  // nên quy tắc ấy không bao giờ khớp. Bỏ hẳn lớp chỉ-đọc-màn-hinh: đây là
  // dòng báo nhìn thấy được, để nó là khối thường, tự xuống dòng trọn chữ.
  const nhac = h('div', {
    class: 'ai-cb-nhac chu-phu',
    role: 'status',
    'aria-live': 'polite',
    hidden: true,
    style: 'display:block;min-width:0;max-width:100%;height:auto;'
      + 'overflow:visible;white-space:normal;overflow-wrap:anywhere;'
      + 'word-break:break-word;line-height:1.4',
  });
  function baoNhac(chu) {
    nhac.textContent = chu;
    nhac.hidden = !chu;
    if (chu) nhac.style.display = 'block';
  }
  const hangNut = h('div', { class: 'hang ai-cb-hanh-dong' });
  const themAI = nut('Thêm AI', () => moChon(null));
  const kyNang = nut('Kỹ năng', moKyNang);
  hangNut.append(themAI, kyNang);

  const oNhom = oTich({
    nhan: 'Viết mã theo nhóm',
    gt: coNhom,
    async doi(bat) {
      if (dangGhi) throw new DOMException('', 'AbortError');
      if (bat && chinhPhu) {
        thongBaoLoi('Combo Chính phụ không dùng nhóm viết mã. '
          + 'Hãy đổi về Bình đẳng trước.');
        throw new DOMException('', 'AbortError');
      }
      if (!bat && coNhom && (ban.nhom
        || nhom.ke_hoach?.length || nhom.kiem?.length || nhom.soat?.length
        || Object.values(nhom.ky_nang || {}).some((ds) => ds.length))) {
        const dongY = await conHop.xacNhan({
          ten: 'Bỏ nhóm viết mã?',
          chu: 'Khi lưu, combo sẽ bỏ ba vai phụ, số vòng và kỹ năng của nhóm. Các bước Viết vẫn còn.',
          nut: 'Bỏ nhóm',
          nguyHiem: true,
        });
        if (!dongY) throw new DOMException('', 'AbortError');
      }
      if (!conHop.con()) throw new DOMException('', 'AbortError');
      coNhom = bat;
      vaiHienTai = 'viet';
      hienNhom();
    },
  });

  const phanThem = h('details', { class: 'ai-cb-chi-tiet' },
    h('summary', {}, 'Mô tả và khả năng'),
    h('div', { class: 'ai-p2-cot' },
      truong('Mô tả', moTa, 'Tối đa 500 ký tự.'),
      truong('Mã khả năng', khaNang, 'Cách nhau bằng dấu phẩy. Có thể để trống.')));

  const than = h('div', { class: 'ai-p2 ai-p2-cot ai-cb-sua' },
    truong('Tên combo', ten,
      moi ? 'Dùng 2–41 chữ thường, số, dấu gạch dưới hoặc gạch ngang.'
        : `Tên gọi: combo/${ban.ten}`),
    phanThem,
    vungGoiY,
    oNhom,
    vungNhom,
    vungKieu,
    giaiThichCP,
    vungNhomCP,
    vungTaiVai,
    chonVai,
    h('div', { class: 'hang ai-p2-dau' }, tenDanhSach, vungVong),
    ghiChuVai,
    vungBuoc,
    baoTrong,
    hangNut,
    vungTrangThai,
    nhac,
    bao);

  const luu = nut('Lưu', luuCombo, 'nut-chinh', { 'data-bam': 'luu' });
  const huy = nut('Huỷ', () => conHop.hop.dong());
  const xoa = nut('Xoá combo', xoaCombo, 'nut-nguy', {
    'data-bam': 'xoa-combo',
  });

  conHop = doi.mo({
    ten: moi ? 'Tạo combo' : 'Sửa combo',
    phu: 'Dùng AI theo thứ tự từ trên xuống.',
    than,
    chan: moi ? [huy, luu] : [xoa, huy, luu],
  });
  if (!conHop) return;
  conHop.hop.phanTu.classList.add('ai-cb-hop');

  function dsHienTai() {
    // Cùng một thành phần danh sách cho cả Chính lẫn Phụ.
    if (chinhPhu && !coNhom && nhomHienTai === 'phu') {
      ban.phu ||= [];
      return ban.phu;
    }
    if (vaiHienTai === 'viet') return ban.buoc;
    nhom[vaiHienTai] ||= [];
    return nhom[vaiHienTai];
  }

  function maModel(b) {
    return typeof b === 'string' ? b : b.model;
  }

  function thongBaoLoi(chu) {
    bao.hidden = !chu;
    bao.textContent = chu || '';
    if (chu) bao.scrollIntoView({ block: 'nearest' });
  }

  function capNhatNut() {
    const ds = dsHienTai();
    themAI.disabled = ds.length >= 20 || dangGhi;
    themAI.title = ds.length >= 20 ? 'Mỗi danh sách có tối đa 20 model.' : '';
    kyNang.hidden = !coNhom;
    if (coNhom) {
      const so = nhom.ky_nang?.[vaiHienTai]?.length || 0;
      kyNang.textContent = `Kỹ năng (${so})`;
    }
    baoTrong.hidden = ds.length > 0;
    const vai = huongDan?.vi_tri?.find((v) => v.ma === vaiHienTai);
    baoTrong.textContent = coNhom && vai?.bo_trong
      ? vai.bo_trong
      : chinhPhu && !coNhom
        ? nhomHienTai === 'phu'
          ? 'Thêm AI đầu tiên cho nhóm Phụ.'
          : 'Thêm AI đầu tiên cho nhóm Chính.'
        : vaiHienTai === 'viet'
          ? 'Thêm AI đầu tiên để bắt đầu.'
          : 'Đang bỏ trống vai này.';
    for (const [i, dong] of [...vungBuoc.children].entries()) {
      dong.querySelector('.ai-cb-thu-tu').textContent = String(i + 1);
      const len = dong.querySelector('[data-bam="len"]');
      const xuong = dong.querySelector('[data-bam="xuong"]');
      len.disabled = i === 0;
      xuong.disabled = i === ds.length - 1;
      dong.setAttribute('aria-label', `Bước ${i + 1}: ${maModel(ds[i])}`);
    }
  }

  function doiCho(tu, den, dich) {
    if (dangGhi || tu === den) return;
    const ds = dsHienTai();
    if (tu < 0 || den < 0 || tu >= ds.length || den >= ds.length) return;
    const dong = vungBuoc.children[tu];
    const moc = vungBuoc.children[den];
    const [buoc] = ds.splice(tu, 1);
    ds.splice(den, 0, buoc);
    if (tu < den) moc.after(dong);
    else moc.before(dong);
    capNhatNut();
    const tieuDiem = dich && !dich.disabled
      ? dich : dong.querySelector('.ai-cb-doi-model');
    tieuDiem?.focus({ preventScroll: true });
    dong.scrollIntoView({ block: 'nearest' });
    baoNhac(`Đã chuyển ${maModel(buoc)} tới bước ${den + 1}.`);
  }

  function viTri(dong) {
    return [...vungBuoc.children].indexOf(dong);
  }

  function moChon(dong) {
    if (dangGhi) return;
    const vai = vaiHienTai;
    const ds = dsHienTai();
    const i = dong ? viTri(dong) : -1;
    if (dong && i < 0) return;

    const nhomKhac = chinhPhu && !coNhom
      ? (nhomHienTai === 'phu' ? ban.buoc : ban.phu || [])
      : [];
    const cam = new Set(nhomKhac.map(maModel));
    chonModel({
      doi: conHop,
      hienTai: i < 0 ? '' : maModel(ds[i]),
      layDanhBa,
      goiY,
      layCombos,
      cam,
      chon(model) {
        if (!conHop.con() || vai !== vaiHienTai || dangGhi) return;
        if (cam.has(model)) {
          thongBaoLoi('Một model không được ở cả nhóm Chính và nhóm Phụ.');
          return;
        }
        if (i >= 0) {
          if (vai === 'viet') ds[i].model = model;
          else ds[i] = model;
          const doiModel = dong.querySelector('.ai-cb-doi-model');
          doiModel.textContent = model;
          doiModel.title = `Đổi model ${model}`;
          doiModel.setAttribute('aria-label', `Đổi model ${model}`);
          dong.querySelector('.ai-cb-ten-hang').textContent = layDanhBa().ten(model);
          const trangThaiCu = dong.querySelector('.ai-cb-buoc-tt');
          if (trangThaiCu) trangThaiCu.remove();
          datNhanNut(dong, model);
        } else if (ds.length < 20) {
          const b = vai === 'viet' ? { model, bat: true } : model;
          ds.push(b);
          vungBuoc.append(taoDong(b));
        }
        capNhatNut();
        thongBaoLoi('');
      },
    });
  }

  function datNhanNut(dong, model) {
    for (const [ma, chu] of [
      ['len', `Đưa ${model} lên`],
      ['xuong', `Đưa ${model} xuống`],
      ['bo', `Bỏ ${model}`],
    ]) {
      const el = dong.querySelector(`[data-bam="${ma}"]`);
      if (el) {
        el.setAttribute('aria-label', chu);
        el.title = chu;
      }
    }
    const o = dong.querySelector('input[type="checkbox"]');
    if (o) o.setAttribute('aria-label', `Bật ${model}`);
  }

  function taoDong(b) {
    const model = maModel(b);
    const viet = vaiHienTai === 'viet';
    const thuTu = h('span', { class: 'ai-cb-thu-tu', 'aria-hidden': 'true' });
    const dong = h('div', {
      class: 'ai-cb-buoc',
      role: 'listitem',
      draggable: 'true',
    });

    const len = nut('↑', () => {
      const i = viTri(dong);
      doiCho(i, i - 1, len);
    }, 'nut-icon ai-cb-len', { 'data-bam': 'len' });

    const xuong = nut('↓', () => {
      const i = viTri(dong);
      doiCho(i, i + 1, xuong);
    }, 'nut-icon ai-cb-xuong', { 'data-bam': 'xuong' });

    const bo = nut('Bỏ', () => {
      if (dangGhi) return;
      const i = viTri(dong);
      if (i < 0) return;
      const ds = dsHienTai();
      const daBo = maModel(ds[i]);
      ds.splice(i, 1);
      dong.remove();
      capNhatNut();
      const ke = vungBuoc.children[Math.min(i, ds.length - 1)];
      const dich = ke?.querySelector('.ai-cb-doi-model') || themAI;
      dich.focus({ preventScroll: true });
      baoNhac(`Đã bỏ ${daBo} khỏi bản đang sửa.`);
    }, 'nut-nho', { 'data-bam': 'bo' });

    const doiModel = nut(model, () => moChon(dong), 'ai-cb-doi-model', {
      title: `Đổi model ${model}`,
      'aria-label': `Đổi model ${model}`,
    });
    const tenHang = h('span', { class: 'chu-phu ai-cb-ten-hang' },
      layDanhBa().ten(model));

    const tt = viet
      ? tong?.buoc?.find((m) => m.model === model && m.bat === b.bat)
      : null;

    const bat = viet ? oTich({
      nhan: 'Bật',
      gt: b.bat,
      doi(gt) {
        b.bat = gt;
        dong.classList.toggle('ai-cb-buoc-tat', !gt);
        dong.querySelector('.ai-cb-buoc-tt')?.remove();
      },
    }) : null;

    if (viet && !b.bat) dong.classList.add('ai-cb-buoc-tat');

    dong.append(
      thuTu,
      h('div', { class: 'ai-cb-buoc-ten' },
        tenHang, doiModel,
        tt?.lyDo && b.bat
          ? h('span', { class: 'chu-phu ai-cb-buoc-tt' }, tt.lyDo)
          : null),
      h('div', { class: 'ai-cb-buoc-nut' }, bat, len, xuong, bo),
    );
    datNhanNut(dong, model);

    dong.addEventListener('dragstart', (e) => {
      if (dangGhi || !e.dataTransfer) {
        e.preventDefault();
        return;
      }
      dangKeo = dong;
      e.dataTransfer.effectAllowed = 'move';
      e.dataTransfer.setData('text/plain', String(viTri(dong)));
      dong.classList.add('ai-cb-dang-keo');
    });
    dong.addEventListener('dragover', (e) => {
      if (!dangKeo || dangKeo === dong || dangKeo.parentElement !== vungBuoc) return;
      e.preventDefault();
      if (e.dataTransfer) e.dataTransfer.dropEffect = 'move';
    });
    dong.addEventListener('drop', (e) => {
      if (!dangKeo || dangKeo.parentElement !== vungBuoc) return;
      e.preventDefault();
      doiCho(viTri(dangKeo), viTri(dong));
      dangKeo.classList.remove('ai-cb-dang-keo');
      dangKeo = null;
    });
    dong.addEventListener('dragend', () => {
      dong.classList.remove('ai-cb-dang-keo');
      dangKeo = null;
    });
    return dong;
  }

  function hienBuoc() {
    dangKeo = null;
    const ds = dsHienTai();
    const vai = huongDan?.vi_tri?.find((v) => v.ma === vaiHienTai);
    tenDanhSach.textContent = coNhom
      ? tenVai(vaiHienTai, huongDan)
      : chinhPhu
        ? nhomHienTai === 'phu' ? 'Phụ' : 'Chính'
        : 'Thứ tự AI';

    ghiChuVai.replaceChildren();
    ghiChuVai.hidden = !coNhom || !vai;
    if (coNhom && vai) {
      ghiChuVai.append(
        h('p', {}, vai.lam_gi),
        h('details', { class: 'ai-cb-chi-tiet' },
          h('summary', {}, 'Cách chọn AI cho vai này'),
          h('p', {}, vai.nen_chon),
          h('p', {}, `Nhận: ${vai.nhan_gi}`),
          h('p', {}, `Giao: ${vai.giao_gi}`),
          h('p', {}, `Nếu bỏ trống: ${vai.bo_trong}`)),
      );
    }
    vungBuoc.replaceChildren(...ds.map(taoDong));
    capNhatNut();
  }

  function moKyNang() {
    if (!coNhom || dangGhi) return;
    suaKyNang({
      doi: conHop,
      vai: vaiHienTai,
      ten: tenVai(vaiHienTai, huongDan),
      nhom,
      layCombos,
      capNhat: capNhatNut,
      huongDan,
    });
  }

  function doiVai(ma) {
    if (!cacVai.some((v) => v.ma === ma) || dangGhi) return;
    vaiHienTai = ma;
    for (const el of chonVai.querySelectorAll('button[data-vai]')) {
      const chon = el.dataset.vai === ma;
      el.setAttribute('aria-selected', String(chon));
    }
    const sel = chonVai.querySelector('select');
    if (sel) sel.value = ma;
    hienBuoc();
  }

  function doiKieu(ma) {
    if (dangGhi || coNhom) return;
    const moiCP = ma === 'chinh_phu';
    if (moiCP === chinhPhu) return;
    chinhPhu = moiCP;
    if (chinhPhu) ban.phu ||= [];
    nhomHienTai = 'chinh';
    thongBaoLoi('');
    hienKieu();
    hienBuoc();
  }

  function doiNhomCP(ma) {
    if (dangGhi || !['chinh', 'phu'].includes(ma)) return;
    nhomHienTai = ma;
    hienKieu();
    hienBuoc();
  }

  // Lựa chọn kiểu và hai nhãn Chính/Phụ dùng lại thẻ ngắn/ô xổ của vai,
  // nên khổ hẹp vẫn theo cách xếp sẵn có, không thêm màu hay bề rộng cứng.
  function hienKieu() {
    vungKieu.hidden = coNhom;
    giaiThichCP.hidden = coNhom || !chinhPhu;
    vungNhomCP.hidden = coNhom || !chinhPhu;
    vungKieu.replaceChildren();
    vungNhomCP.replaceChildren();
    if (coNhom) return;

    const mucKieu = [
      { ma: 'binh_dang', ten: 'Bình đẳng' },
      { ma: 'chinh_phu', ten: 'Chính phụ' },
    ];
    const hangKieu = h('div', {
      class: 'hang-ngan',
      role: 'tablist',
      'aria-label': 'Kiểu combo',
    });
    for (const v of mucKieu) {
      hangKieu.append(h('button', {
        type: 'button',
        class: 'the-ngan',
        role: 'tab',
        'data-kieu': v.ma,
        'aria-selected': String((v.ma === 'chinh_phu') === chinhPhu),
        onclick: () => doiKieu(v.ma),
      }, v.ten));
    }
    vungKieu.append(hangKieu, chonXo({
      muc: mucKieu,
      gt: chinhPhu ? 'chinh_phu' : 'binh_dang',
      nhan: 'Kiểu combo',
      thuocTinh: { 'data-chon-ngan': '' },
      doi: doiKieu,
    }));
    if (!chinhPhu) return;

    const mucNhom = [
      { ma: 'chinh', ten: 'Chính' },
      { ma: 'phu', ten: 'Phụ' },
    ];
    const hangNhom = h('div', {
      class: 'hang-ngan',
      role: 'tablist',
      'aria-label': 'Nhóm model',
    });
    for (const v of mucNhom) {
      hangNhom.append(h('button', {
        type: 'button',
        class: 'the-ngan',
        role: 'tab',
        'data-nhom-cp': v.ma,
        'aria-selected': String(v.ma === nhomHienTai),
        onclick: () => doiNhomCP(v.ma),
      }, v.ten));
    }
    vungNhomCP.append(hangNhom, chonXo({
      muc: mucNhom,
      gt: nhomHienTai,
      nhan: 'Nhóm model',
      thuocTinh: { 'data-chon-ngan': '' },
      doi: doiNhomCP,
    }));
  }

  function hienNhom() {
    hienKieu();
    vungNhom.hidden = !coNhom;
    chonVai.hidden = !coNhom;
    vungVong.hidden = !coNhom;
    vungNhom.replaceChildren();
    chonVai.replaceChildren();
    vungVong.replaceChildren();

    if (coNhom) {
      const muc = cacVai.map((v) => ({
        ma: v.ma,
        ten: tenVai(v.ma, huongDan),
      }));

      const hang = h('div', {
        class: 'hang-ngan',
        role: 'tablist',
        'aria-label': 'Vai trong nhóm',
      });
      for (const v of muc) {
        hang.append(h('button', {
          type: 'button',
          class: 'the-ngan',
          role: 'tab',
          'data-vai': v.ma,
          'aria-selected': String(v.ma === vaiHienTai),
          onclick: () => doiVai(v.ma),
        }, v.ten));
      }
      chonVai.append(hang, chonXo({
        muc,
        gt: vaiHienTai,
        nhan: 'Vai trong nhóm',
        thuocTinh: { 'data-chon-ngan': '' },
        doi: doiVai,
      }));

      const toiDa = Number.isInteger(huongDan?.so_vong?.toi_da)
        ? Math.min(3, Math.max(0, huongDan.so_vong.toi_da)) : 3;
      const macDinh = huongDan?.so_vong?.mac_dinh;

      if (nhom.so_vong === undefined && Number.isInteger(macDinh)
        && macDinh >= 0 && macDinh <= toiDa) {
        nhom.so_vong = macDinh;
      }

      const luaChon = Array.from({ length: toiDa + 1 }, (_, i) => ({
        gt: String(i),
        chu: `${i}`,
      }));
      if (nhom.so_vong === undefined) {
        luaChon.unshift({ gt: '', chu: 'Theo máy chủ' });
      }

      vungVong.append(oXo({
        nhan: 'Số vòng sửa',
        gt: nhom.so_vong === undefined ? '' : String(nhom.so_vong),
        muc: luaChon,
        doi(gt) {
          if (gt === '') delete nhom.so_vong;
          else nhom.so_vong = Number(gt);
        },
      }));

      if (huongDan?.luu_y_ky_nang) {
        vungNhom.append(chuPhu(huongDan.luu_y_ky_nang));
      }
    }
    hienBuoc();
  }

  function hienGoiY(j) {
    goiY = kiemMang(j, 'goi_y').filter((m) => modelHopLe(m?.model));
    const vung = h('div', { class: 'ai-cb-de-xuat' });

    if (goiY.length) {
      const dung = nut('Dùng gợi ý', async () => {
        if (dangGhi) return;
        const ds = dsHienTai();
        const daCo = new Set(ds.map(maModel));
        const nhomKhac = chinhPhu && !coNhom
          ? new Set((nhomHienTai === 'phu' ? ban.buoc : ban.phu || [])
            .map(maModel))
          : new Set();
        const conLai = goiY.filter((m) => !daCo.has(m.model)
          && !nhomKhac.has(m.model));
        const them = conLai.slice(0, Math.max(0, 20 - ds.length));

        if (!them.length) {
          toast(ds.length >= 20
            ? 'Danh sách đã đủ 20 model.'
            : 'Các model gợi ý đã có trong danh sách.');
          return;
        }
        for (const m of them) {
          const b = vaiHienTai === 'viet' ? { model: m.model, bat: true } : m.model;
          ds.push(b);
          vungBuoc.append(taoDong(b));
        }
        capNhatNut();
        thongBaoLoi('');
        toast(`Đã thêm ${them.length} model vào bản đang sửa.`);
      });

      const chiTiet = h('details', { class: 'ai-cb-chi-tiet' },
        h('summary', {}, `Xem ${goiY.length} gợi ý`),
        j.nguyen_tac ? h('p', { class: 'chu-phu' }, j.nguyen_tac) : null);

      const dsGoiY = danhSach({
        ma: 'ai-combo-goi-y',
        nhan: 'Tìm trong gợi ý',
        khoa: (m) => m.model,
        chu: (m) => `${m.ten_module} ${m.model}`,
        veDong: (m) => hangMuc({
          ten: m.ten_module || m.module_id,
          phu: m.model,
        }),
      });
      dsGoiY.dat(goiY);
      chiTiet.append(dsGoiY.goc);
      vung.append(h('div', { class: 'hang' }, dung, chiTiet));
    } else {
      vung.append(chuPhu('Máy chủ chưa có model để gợi ý.'));
    }

    if (Array.isArray(j.bo_qua) && j.bo_qua.length) {
      const boQua = h('details', { class: 'ai-cb-chi-tiet' },
        h('summary', {}, `Đã bỏ qua ${j.bo_qua.length} nguồn`));
      const dsBoQua = danhSach({
        ma: 'ai-combo-bo-qua',
        nhan: 'Tìm nguồn đã bỏ qua',
        khoa: (m) => m.module_id,
        chu: (m) => `${m.module_id} ${m.ly_do}`,
        veDong: (m) => hangMuc({
          ten: layDanhBa().ten('', m.module_id),
          phu: m.ly_do,
        }),
      });
      dsBoQua.dat(j.bo_qua);
      boQua.append(dsBoQua.goc);
      vung.append(boQua);
    }
    return vung;
  }

  function hienTrangThai() {
    if (!tong?.tt) {
      vungTrangThai.hidden = true;
      return;
    }
    const ds = tong.buoc;
    const chiTiet = h('details', { class: 'ai-cb-chi-tiet' },
      h('summary', {}, 'Tình trạng lúc mở combo'));

    if (Number.isInteger(tong.tt.so_phien_dinh)) {
      chiTiet.append(hangMuc({
        ten: 'Phiên đang giữ cùng AI',
        phai: tong.tt.so_phien_dinh,
      }));
    }

    for (const [i, b] of ds.entries()) {
      const t = tong.tt.buoc[i];
      const phu = [];
      if (b.lyDo) phu.push(b.lyDo);
      else if (t.dung_duoc) phu.push('Đã nhận diện model');
      if (!t.dung_duoc && t.ly_do && t.ly_do !== 'buoc_tat') {
        phu.push(`Mã lỗi: ${t.ly_do}`);
      }

      const muc = h('div', { class: 'ai-cb-tt-buoc' },
        hangMuc({
          ten: `${i + 1}. ${b.model}`,
          phu: phu.join(' · '),
        }));

      for (const [viec, cc] of Object.entries(t.cau_chi || {})) {
        const trangThai = {
          dong: 'Không tạm ngắt',
          mo: 'Đang tạm ngắt',
          nua_mo: 'Đang kiểm tra lại',
        }[cc.trang_thai] || '';
        const noiDung = [trangThai];
        if (cc.mo_con_lai_giay > 0) {
          noiDung.push(`Còn ${Math.ceil(cc.mo_con_lai_giay)} giây`);
        }
        if (cc.probe_in_progress) noiDung.push('Đang thử kết nối');
        if (cc.consecutive_failures > 0) {
          noiDung.push(`${cc.consecutive_failures} lỗi liên tiếp`);
        }
        if (Number.isInteger(cc.so_thanh_cong)) {
          noiDung.push(`${cc.so_thanh_cong} lần thành công`);
        }
        if (Number.isInteger(cc.so_that_bai)) {
          noiDung.push(`${cc.so_that_bai} lần thất bại`);
        }
        muc.append(hangMuc({
          ten: tenViec(viec),
          phu: noiDung.filter(Boolean).join(' · '),
        }));
      }
      for (const [viec, ha] of Object.entries(t.ha_bac || {})) {
        if (!(ha.con_lai_giay > 0)) continue;
        muc.append(hangMuc({
          ten: `Giảm ưu tiên: ${tenViec(viec)}`,
          phu: `Lỗi ${ha.ma} · Còn ${Math.ceil(ha.con_lai_giay)} giây`,
        }));
      }
      chiTiet.append(muc);
    }
    vungTrangThai.replaceChildren(chiTiet);
  }

  function duLieuGui() {
    const id = ten.value.trim();
    if (!TEN_DUNG.test(id) || TEN_CAM.has(id)) {
      loiNhap(ten, 'Tên chưa hợp lệ hoặc đã được dành riêng.');
      return null;
    }
    if (moi && layCombos().some((c) => c.ten === id)) {
      loiNhap(ten, 'Tên combo này đã có. Hãy chọn tên khác.');
      return null;
    }
    if (moi && layDanhBa().theoTienTo.has(id)) {
      loiNhap(ten, 'Tên này trùng tiền tố của một nhà cung cấp.');
      return null;
    }
    if (Array.from(moTa.value).length > 500) {
      phanThem.open = true;
      loiNhap(moTa, 'Mô tả dài quá 500 ký tự.');
      return null;
    }

    const viec = khaNang.value.trim()
      ? khaNang.value.split(',').map((v) => v.trim())
      : [];
    if (viec.length > 20 || viec.some((v) => !KHA_NANG_DUNG.test(v))) {
      phanThem.open = true;
      loiNhap(khaNang,
        'Tối đa 20 mã. Mỗi mã bắt đầu bằng chữ thường, chỉ dùng chữ thường, số và dấu gạch dưới.');
      return null;
    }

    if (!ban.buoc.length || ban.buoc.length > 20) {
      if (coNhom) doiVai('viet');
      thongBaoLoi('Cần có từ 1 đến 20 bước AI.');
      themAI.focus();
      return null;
    }
    if (ban.buoc.some((b) => !modelHopLe(b.model))) {
      if (coNhom) doiVai('viet');
      thongBaoLoi('Có mã model chưa hợp lệ. Hãy đổi model đó.');
      return null;
    }
    if (chinhPhu) {
      const sangPhu = () => {
        if (!coNhom) {
          nhomHienTai = 'phu';
          hienKieu();
          hienBuoc();
        }
      };
      if (!ban.phu?.length || ban.phu.length > 20) {
        sangPhu();
        thongBaoLoi('Nhóm Phụ cần có từ 1 đến 20 bước AI.');
        themAI.focus();
        return null;
      }
      if (ban.phu.some((b) => !modelHopLe(maModel(b)))) {
        sangPhu();
        thongBaoLoi('Có mã model chưa hợp lệ ở nhóm Phụ. Hãy đổi model đó.');
        return null;
      }
      const chinh = new Set(ban.buoc.map(maModel));
      if (ban.phu.some((b) => chinh.has(maModel(b)))) {
        sangPhu();
        thongBaoLoi('Một model không được ở cả nhóm Chính và nhóm Phụ.');
        return null;
      }
    }
    if (coNhom) {
      for (const v of cacVai) {
        if (v.ma === 'viet') continue;
        const ds = nhom[v.ma] || [];
        if (ds.length > 20 || ds.some((m) => !modelHopLe(m))) {
          doiVai(v.ma);
          thongBaoLoi('Hãy kiểm tra lại danh sách model của vai này.');
          return null;
        }
      }
    }

    // Sao chép toàn bộ cấu hình gốc, kể cả trường chưa biết.
    // Không gửi các trường trạng thái lấy từ tuyến riêng.
    const gui = structuredClone(ban);
    gui.ten = id;
    gui.mo_ta = moTa.value;
    gui.kha_nang = viec;
    if (coNhom) {
      gui.nhom = structuredClone(nhom);
    } else if (combo?.nhom) {
      gui.nhom = null;
    } else {
      delete gui.nhom;
    }
    // Bình đẳng không gửi phu; Chính phụ gửi đủ nhóm Phụ.
    // Lưu hỏng vẫn theo đường cũ: hiện câu báo máy chủ, popup giữ nguyên nhập.
    if (chinhPhu) gui.phu = structuredClone(ban.phu);
    else delete gui.phu;
    return gui;
  }

  function khoaGui(bat, laXoa = false) {
    dangGhi = bat;
    luu.disabled = bat;
    xoa.disabled = bat;
    if (bat) {
      than.setAttribute('inert', '');
      than.setAttribute('aria-busy', 'true');
    } else {
      than.removeAttribute('inert');
      than.removeAttribute('aria-busy');
    }
    luu.textContent = bat && !laXoa ? 'Đang lưu…' : 'Lưu';
    xoa.textContent = bat && laXoa ? 'Đang xoá…' : 'Xoá combo';
  }

  async function luuCombo() {
    if (!conHop.con() || dangGhi) return;
    thongBaoLoi('');
    const gui = duLieuGui();
    if (!gui) return;
    khoaGui(true);
    try {
      const j = await ghi(gui);
      if (!conHop.con() || !j) return;
      conHop.hop.dong();
      toast(j.bo_qua?.length
        ? 'Đã lưu combo. Có bước chưa dùng được.'
        : 'Đã lưu combo.');
    } catch (e) {
      if (!conHop.con()) return;
      if (mo404(e)) {
        luu.hidden = true;
      } else {
        const chu = e?.code === 'unknown_skill'
          ? 'Có kỹ năng không tồn tại hoặc bị hỏng. Hãy kiểm tra từng vai.'
          : e?.message || 'Không lưu được combo.';
        thongBaoLoi(chu);
      }
    } finally {
      if (conHop.con()) khoaGui(false);
    }
  }

  async function xoaCombo() {
    if (!conHop.con() || dangGhi || moi) return;
    const dongY = await conHop.xacNhan({
      ten: 'Xoá combo?',
      chu: `Xoá «${ban.ten}» cùng thứ tự AI và cấu hình nhóm của combo này. Không thể hoàn tác.`,
      nut: 'Xoá combo',
      nguyHiem: true,
    });
    if (!dongY || !conHop.con() || dangGhi) return;
    thongBaoLoi('');
    khoaGui(true, true);
    try {
      const j = await ghi({ ten: ban.ten }, true);
      if (!conHop.con() || !j) return;
      conHop.hop.dong();
      toast('Đã xoá combo.');
    } catch (e) {
      if (!conHop.con()) return;
      if (mo404(e)) xoa.hidden = true;
      else thongBaoLoi(e?.message || 'Không xoá được combo.');
    } finally {
      if (conHop.con()) khoaGui(false);
    }
  }

  hienNhom();
  hienTrangThai();

  void conHop.doc(vungGoiY,
    () => goi('api/combo/goi-y'),
    hienGoiY,
    { chu: 'Đang lấy gợi ý…' });

  void conHop.doc(vungTaiVai,
    async () => {
      const j = await goi('api/combo/vi-tri');
      kiemMang(j, 'vi_tri');
      return j;
    },
    (j) => {
      huongDan = j;
      if (coNhom) hienNhom();
    },
    { chu: 'Đang đọc hướng dẫn cho các vai…' });
}
