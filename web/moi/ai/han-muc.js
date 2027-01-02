import { h, hangMuc, trong } from '../bo-phan.js';
import {
  goi, vongDoi, danhSach, kiemMang, nut,
} from './chung2.js';
import { bieuTuongHang, lamDuocAI } from './logo.js';

// Hợp đồng hiện có chỉ cho biết tình trạng hết lượt của từng hãng.
// Không lấy số tài khoản, cửa sổ hoặc lượng dùng từ trường chưa được mô tả.
export function ve(cho, nguCanh) {
  const doi = vongDoi(nguCanh);
  const tai = h('div', { class: 'ai-p2-tai' });
  const noiDung = h('div', { class: 'ai-p2-noi-dung', hidden: true });
  const khongCo = h('div', { hidden: true });
  const goc = h('div', { class: 'ai-p2 ai-hm' }, tai, noiDung, khongCo);
  cho.replaceChildren(goc);

  const lamMoi = nut('Cập nhật', nap);
  const ds = danhSach({
    ma: 'ai-han-muc',
    nhan: 'Tìm nhà cung cấp',
    khoa: (m) => m.id,
    chu: (m) => `${m.ten} ${m.id} ${m.tien_to}`,
    dau: (m) => JSON.stringify([m.ten, m.da_lien_ket, m.het_luot]),
    rong: 'Chưa có nhà cung cấp AI.',
    veDong(m) {
      let tinhTrang = 'Chưa rõ hạn mức';
      let mau = 'tat';

      if (!m.da_lien_ket) {
        tinhTrang = 'Chưa liên kết';
      } else if (m.het_luot === true) {
        tinhTrang = 'Hết lượt';
        mau = 'cho';
      }

      const ten = m.ten || m.id;
      const dong = hangMuc({
        ten: h('span', { class: 'ai-hm-ten' },
          bieuTuongHang({ ten, module: m }),
          h('span', {}, ten)),
        phai: tinhTrang,
        trangThai: mau,
      });
      dong.classList.add('ai-hm-dong');
      return dong;
    },
  });

  const the = h('section', { class: 'the ai-p2-the' },
    h('div', { class: 'hang ai-p2-dau' },
      h('h2', {}, 'Lượt của từng hãng'),
      lamMoi),
    ds.goc);
  noiDung.append(the);

  async function nap() {
    if (!doi.con() || lamMoi.disabled) return;
    lamMoi.disabled = true;
    khongCo.hidden = true;

    await doi.doc(tai,
      async () => {
        const j = await goi('api/tinh-nang');
        const modules = kiemMang(j, 'modules');
        const daCo = new Set();
        return modules.filter((m) => {
          if (!m || typeof m.id !== 'string'
            || !m.id || daCo.has(m.id) || !lamDuocAI(m)) return false;
          daCo.add(m.id);
          return true;
        });
      },
      (modules) => {
        noiDung.hidden = false;
        ds.dat(modules);
      },
      {
        chu: 'Đang đọc hạn mức…',
        thieu() {
          noiDung.hidden = true;
          khongCo.hidden = false;
          khongCo.replaceChildren(trong('Chưa có gì ở đây'));
        },
        xong() {
          lamMoi.disabled = false;
        },
      });
  }

  void nap();
  return doi.don;
}
