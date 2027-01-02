// Bộ màu của web. Chạy ngay trong <head> để trang không chớp màu cũ. Màu thật ở mau.css.
(() => {
  const DS = [['theo-may', 'Theo máy'],
  ['xanh-dem', 'Xanh đêm'],
  ['tim-than', 'Tím than'],
  ['vang', 'Vàng'],
  ['sang', 'Sáng'],
  ['toi', 'Tối'],
  ['nua-dem', 'Nửa đêm'],
  ['den-tuyen', 'Đen tuyền'],
  ['giay-cu', 'Giấy cũ'],
  ['rung-dem', 'Rừng đêm'],
  ['hong-phan', 'Hồng phấn'],
  ['bien-xanh', 'Biển xanh'],
  ['tuong-phan', 'Tương phản cao']];
  const KHOA = 'web2api_mau', sang = matchMedia('(prefers-color-scheme: light)');
  const lay = () => { try { const m = localStorage.getItem(KHOA); return DS.some((x) => x[0] === m) ? m : 'xanh-dem'; } catch { return 'xanh-dem'; } };
  const ap = (m = lay()) => {
    document.documentElement.dataset.mau = m === 'theo-may' ? (sang.matches ? 'sang' : 'toi') : m;
    let meta = document.querySelector('meta[name="theme-color"]');
    if (!meta) { meta = document.createElement('meta'); meta.name = 'theme-color'; document.head.append(meta); }
    const nen = getComputedStyle(document.documentElement).getPropertyValue('--nen').trim();
    if (nen) meta.content = nen;
  };
  const dat = (m) => { try { localStorage.setItem(KHOA, m); } catch { /* trình duyệt chặn lưu: chỉ đổi cho lần này */ } ap(m); };
  sang.addEventListener('change', () => ap());
  addEventListener('storage', (e) => { if (e.key === KHOA) ap(); }); // đổi ở tab khác thì tab này đổi theo
  ap();
  window.MauNen = { ds: DS, lay, dat };
})();
