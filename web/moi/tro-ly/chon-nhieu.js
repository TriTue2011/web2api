// Chọn nhiều mục để xoá trong Thư viện và Lịch sử trò chuyện.
// Mỗi mục mang data-chi-so ứng với vị trí trong danh sách đang hiện.
import { h, bieuTuong, hoi, toast } from '../bo-phan.js';
import { kho } from './chung.js';

export function chonNhieu({
  vung,
  dsHien,
  donVi,
  khiXoa,
  hoiXoa = hoi,
  conMo,
  layMocXoa,
  truocKhiXoa,
  sauKhiXoa,
}) {
  let dang = false;
  let daHuy = false;
  let phienChon = 0;
  let viecXoa = null;

  const chon = new Set();
  const huySuKien = new AbortController();
  const signal = huySuKien.signal;

  const so = h('span', {
    class: 'cn-so',
    'aria-live': 'polite',
  });

  const nutHet = h('button', {
    type: 'button',
    class: 'nut',
    'data-bam': 'chon-het',
    onclick: () => {
      if (daHuy || viecXoa || !dang) return;

      const ds = dsHien();

      if (chon.size === ds.length) {
        chon.clear();
      } else {
        for (const m of ds) {
          if (m?.id != null) chon.add(m.id);
        }
      }

      capNhat();
    },
  });

  const nutXoa = h('button', {
    type: 'button',
    class: 'nut nut-nguy-hiem',
    'data-bam': 'xoa-nhieu',
    onclick: () => { void xoa(); },
  });

  const nutXong = h('button', {
    type: 'button',
    class: 'nut',
    'data-bam': 'thoi-chon',
    onclick: () => tat(),
  }, 'Xong');

  const thanh = h('div', {
    class: 'thanh-chon-nhieu',
    hidden: true,
  }, so, nutHet, nutXoa, nutXong);

  const nut = h('button', {
    type: 'button',
    class: 'nut',
    'data-bam': 'chon-nhieu',
    'aria-label': 'Chọn để xoá',
    'aria-pressed': 'false',
    onclick: () => {
      if (daHuy) return;

      if (dang) {
        tat();
      } else {
        phienChon++;
        dang = true;
        capNhat();
      }
    },
  }, bieuTuong('chon'), 'Chọn');

  function dangConMo() {
    if (daHuy || !vung.isConnected) return false;

    if (typeof conMo === 'function') {
      try {
        return conMo() !== false;
      } catch {
        return false;
      }
    }

    return true;
  }

  // Mỗi lần thoát chế độ chọn là một phiên mới.
  // Kết quả xoá cũ không được tắt chế độ chọn vừa mở.
  function tat() {
    if (daHuy) return;

    phienChon++;
    viecXoa = null;
    dang = false;
    chon.clear();
    capNhat();
  }

  function capNhat() {
    if (daHuy) return;

    const ds = dsHien();
    const coDs = new Set(ds.map((m) => m.id));

    // Không giữ lựa chọn đã bị bộ lọc che khuất.
    for (const id of chon) {
      if (!coDs.has(id)) chon.delete(id);
    }

    if (!ds.length) {
      dang = false;
      chon.clear();
    }

    const dangXuLy = !!viecXoa && viecXoa.phien === phienChon;

    nut.disabled = !ds.length;
    nut.setAttribute('aria-pressed', String(dang));

    thanh.hidden = !dang;
    thanh.setAttribute('aria-busy', String(dangXuLy));

    vung.classList.toggle('dang-chon', dang);

    for (const el of vung.querySelectorAll('[data-chi-so]')) {
      const muc = ds[Number(el.dataset.chiSo)];
      const co = !!(dang && muc && chon.has(muc.id));

      el.classList.toggle('da-chon', co);

      const n = el.matches('button') ? el : el.querySelector('button');

      if (dang) n?.setAttribute('aria-pressed', String(co));
      else n?.removeAttribute('aria-pressed');
    }

    so.textContent = chon.size ? `Đã chọn ${chon.size}` : 'Bấm để chọn';

    nutHet.textContent = chon.size && chon.size === ds.length
      ? 'Bỏ chọn' : 'Chọn hết';

    nutXoa.textContent = chon.size && chon.size < ds.length
      ? `Xoá ${chon.size}` : 'Xoá tất cả';

    nutHet.disabled = !ds.length || dangXuLy;

    // Giữ tiêu điểm ở nút mở hộp xác nhận.
    // Chỉ khoá nút thật sau khi người dùng đồng ý.
    nutXoa.disabled = !ds.length || !!(dangXuLy && viecXoa.daDongY);
  }

  function conDungViec(viec) {
    return dangConMo()
      && dang
      && viecXoa === viec
      && phienChon === viec.phien;
  }

  function conDuMuc(bo) {
    const ds = dsHien();
    const hienTai = new Set(ds.map((m) => m.id));

    return bo.every((m) => hienTai.has(m.id));
  }

  async function xoa() {
    if (!dang || viecXoa || !dangConMo()) return;

    const ds = dsHien();
    const bo = chon.size
      ? ds.filter((m) => chon.has(m.id))
      : [...ds];

    if (!bo.length || bo.some((m) => m.id == null)) return;

    const het = bo.length === ds.length;
    const ten = `${bo.length} ${donVi()}`;

    const viec = {
      phien: phienChon,
      daDongY: false,
      moc: null,
      daBatDau: false,
      daXoa: false,
    };

    viecXoa = viec;
    capNhat();

    try {
      if (typeof layMocXoa === 'function') {
        viec.moc = layMocXoa(bo);
      }

      const dongY = await hoiXoa({
        ten: het ? 'Xoá tất cả?' : 'Xoá mục đã chọn?',
        nguyHiem: true,
        chu: `Xoá ${het ? `cả ${ten} đang hiện` : `${ten} đã chọn`} khỏi máy này? Không khôi phục được.`,
        nut: `Xoá ${ten}`,
      });

      // Có thể đã đổi ngăn hoặc rời trang trong lúc chờ xác nhận.
      if (!dongY || !conDungViec(viec)) return;

      if (!conDuMuc(bo)) {
        toast('Danh sách đã thay đổi. Hãy chọn lại mục cần xoá.');
        return;
      }

      if (typeof truocKhiXoa === 'function') {
        const choPhep = truocKhiXoa(bo, viec.moc);
        if (choPhep === false) return;
      }

      viec.daBatDau = true;
      viec.daDongY = true;
      capNhat();

      if (!conDungViec(viec)) return;

      await kho.xoaNhieu(bo.map((m) => m.id));
      viec.daXoa = true;

      // Việc ghi đã hoàn tất thì cập nhật đúng các mục đã xoá.
      // Không tự đóng popup hay dừng trình phát của phiên mới.
      const cungPhien = conDungViec(viec);

      if (dangConMo() && typeof khiXoa === 'function') {
        await khiXoa(bo, viec.moc, cungPhien);
      }

      if (!dangConMo() || viecXoa !== viec || phienChon !== viec.phien) return;

      tat();
      toast(`Đã xoá ${ten}.`);
    } catch (e) {
      if (dangConMo() && viecXoa === viec && phienChon === viec.phien) {
        toast(e?.message || 'Không xoá được.');
      }
    } finally {
      if (viec.daBatDau && typeof sauKhiXoa === 'function') {
        try {
          sauKhiXoa(bo, viec.moc, viec.daXoa);
        } catch {
          // Không làm gián đoạn việc dọn phiên chọn.
        }
      }

      if (!daHuy && viecXoa === viec) {
        viecXoa = null;
        capNhat();
      }
    }
  }

  // Khi đang chọn, bấm vào mục chỉ đổi lựa chọn.
  // Không mở ảnh, phát nhạc hoặc tải tệp.
  vung.addEventListener('click', (e) => {
    if (daHuy || !dang || !(e.target instanceof Element)) return;

    const muc = e.target.closest('[data-chi-so]');

    if (!muc || !vung.contains(muc)) return;

    e.preventDefault();
    e.stopPropagation();

    if (viecXoa) return;

    const id = dsHien()[Number(muc.dataset.chiSo)]?.id;

    if (id == null) return;

    if (!chon.delete(id)) chon.add(id);

    capNhat();
  }, { capture: true, signal });

  function huy() {
    if (daHuy) return;

    daHuy = true;
    phienChon++;
    viecXoa = null;
    dang = false;

    chon.clear();
    huySuKien.abort();

    vung.classList.remove('dang-chon');
  }

  capNhat();

  return { nut, thanh, capNhat, tat, huy };
}
