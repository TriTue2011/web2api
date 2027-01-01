// Tab Học tập: ra đề, làm bài từng câu một, gợi ý ba bậc, nộp bài,
// đề đã lưu. Đáp án đúng (dap_an) không bao giờ hiện trước khi nộp;
// chỉ các lựa chọn ở trường riêng lua_chon mới được vẽ thành nút chọn.
import { h, bieuTuong, hoi, trong, baoLoi, toast, oXo } from '../bo-phan.js';
import { napDoiSong, coHanh, timDu, goi, baoLoiNho } from './chung.js';

const moBoc = (j) => {
  let ra = j;
  for (let i = 0; i < 4; i += 1) {
    if (!ra || typeof ra !== 'object' || !ra.ket_qua || typeof ra.ket_qua !== 'object'
      || Array.isArray(ra.ket_qua) || !Object.keys(ra.ket_qua).length) break;
    ra = ra.ket_qua;
  }
  return ra;
};
const chuSach = (v) => (v === null || v === undefined ? '' : String(v));

function timDe(j) {
  const goc = moBoc(j);
  const ung = [goc, goc?.de, goc?.du_lieu, moBoc(goc?.de), moBoc(goc?.du_lieu)];
  for (const d of ung) {
    if (!d || typeof d !== 'object') continue;
    let cau = d.cau_hoi;
    if (cau && typeof cau === 'object' && !Array.isArray(cau)) {
      cau = Object.entries(cau).map(([id, c]) => (
        c && typeof c === 'object' ? { id: c.id ?? id, ...c } : { id, de_bai: c }));
    }
    if (Array.isArray(cau) && cau.length) return { ...d, cau_hoi: cau };
  }
  return null;
}

export async function ve(cho, nguCanh) {
  let song = true;
  const conSong = () => song && !(nguCanh.tinHieuHuy && nguCanh.tinHieuHuy.huy);
  nguCanh.datNutPhu(h('span', {}));

  let congCu = [];
  let nguonDe = null;
  let nguonKho = null;
  let lop = '5';
  let mon = '';
  let dsMon = [];
  let soCau = '5';
  let doKho = 'trung_binh';
  let de = null;
  let traLoi = {};
  let capGoiY = {};
  let chuGoiY = {};
  let ketQua = null;
  let deDaLuu = [];
  let cauHienTai = 0;
  let dangNop = false;
  let dangRa = false;
  let luotRa = 0;
  let luotNop = 0;

  const vungChon = h('div', { class: 'ds-hang-chon-hoc' });
  const vungBai = h('div', { class: 'ds-bai-hoc' });
  const vungKho = h('div', { class: 'ds-ds-de' });

  const dangLamDo = () => !!de && !ketQua
    && Object.values(traLoi).some((v) => String(v || '').trim());

  async function hoiBoBai(viec) {
    if (!dangLamDo()) return true;
    const dongY = await hoi({
      ten: viec, chu: 'Bài đang làm dở sẽ mất. Anh tiếp tục chứ?', nut: 'Tiếp tục',
    });
    return dongY && conSong();
  }
  nguCanh.datChanRoi?.(() => hoiBoBai('Rời bài đang làm'));
  const khiSapRoi = (e) => {
    if (dangLamDo()) { e.preventDefault(); e.returnValue = ''; }
  };
  window.addEventListener('beforeunload', khiSapRoi);

  async function napMon() {
    dsMon = [];
    if (nguonDe && coHanh(nguonDe, 'mon_theo_lop')) {
      try {
        const j = moBoc(await goi(nguonDe, 'mon_theo_lop', { lop: Number(lop) }, conSong));
        dsMon = Array.isArray(j?.mon)
          ? j.mon.filter((m) => m && m.ma !== null && m.ma !== undefined) : [];
      } catch (e) { if (e && e.code === 'da-huy') throw e; }
    }
    if (!dsMon.some((m) => String(m.ma) === mon)) mon = dsMon[0] ? String(dsMon[0].ma) : '';
  }

  function datDeMoi(d) {
    de = d; traLoi = {}; capGoiY = {}; chuGoiY = {};
    ketQua = null; cauHienTai = 0; luotNop += 1;
    veBai();
  }

  function veChon() {
    const oChuDe = h('input', {
      type: 'text', class: 'ds-chu-de', placeholder: 'Chủ đề (không bắt buộc)',
      'aria-label': 'Chủ đề',
    });
    oChuDe.value = veChon.chuDe || '';
    oChuDe.addEventListener('input', () => { veChon.chuDe = oChuDe.value; });
    // Hai nút dựng theo đúng trạng thái đang ra đề hiện tại, để vẽ lại
    // hàng chọn giữa chừng không làm mất nút Dừng hay mở khoá nút Ra đề.
    const nutRa = h('button', {
      class: 'nut nut-chinh', type: 'button', 'data-bam': 'ra-de', disabled: dangRa,
    }, bieuTuong('tro-ly', 18), 'Ra đề');
    const nutDung = h('button', {
      class: 'nut', type: 'button', 'data-bam': 'dung-ra-de', hidden: !dangRa,
      onclick: () => {
        luotRa += 1; dangRa = false;
        nutRa.disabled = false; nutDung.hidden = true;
        vungBai.replaceChildren(h('p', { class: 'chu-phu' }, 'Đã dừng ra đề.'));
        if (de) veBai();
      },
    }, 'Dừng');
    nutRa.addEventListener('click', async () => {
      if (dangRa || dangNop || !conSong() || !nguonDe) return;
      if (!(await hoiBoBai('Ra đề mới'))) return;
      const luot = ++luotRa;
      dangRa = true; nutRa.disabled = true; nutDung.hidden = false;
      vungBai.replaceChildren(h('p', { class: 'chu-phu' }, 'Đang ra đề…'));
      try {
        const j = await goi(nguonDe, 'ra_de', {
          lop: Number(lop), ...(mon ? { mon } : {}),
          ...(oChuDe.value.trim() ? { chu_de: oChuDe.value.trim() } : {}),
          so_cau: Number(soCau), do_kho: doKho,
        }, conSong);
        if (luot !== luotRa || !conSong()) return;
        const d = timDe(j);
        if (!d) throw new Error('Máy chủ chưa trả đề.');
        datDeMoi({ ...d, quiz_id: d.quiz_id || moBoc(j)?.quiz_id || j?.quiz_id });
      } catch (e) {
        if (luot === luotRa && conSong()) {
          vungBai.replaceChildren(baoLoi(e, () => nutRa.click()));
        }
      } finally {
        if (luot === luotRa) {
          dangRa = false;
          // Hàng chọn có thể đã bị vẽ lại trong lúc chờ (đổi lớp):
          // cập nhật cả nút đang thật sự trên màn, không chỉ nút cũ.
          nutRa.disabled = false; nutDung.hidden = true;
          const nutRaTrenMan = vungChon.querySelector('[data-bam="ra-de"]');
          const nutDungTrenMan = vungChon.querySelector('[data-bam="dung-ra-de"]');
          if (nutRaTrenMan) nutRaTrenMan.disabled = false;
          if (nutDungTrenMan) nutDungTrenMan.hidden = true;
        }
      }
    });
    vungChon.replaceChildren(...[
      oXo({
        nhan: 'Lớp', gt: lop,
        muc: Array.from({ length: 12 }, (_, i) => ({ gt: String(i + 1), chu: `Lớp ${i + 1}` })),
        doi: async (v) => {
          lop = v;
          // Đổi lớp là đổi ý: huỷ lượt ra đề của lớp cũ, kết quả về
          // muộn không được ghi đè, và hai nút trở về trạng thái rảnh.
          if (dangRa) {
            luotRa += 1; dangRa = false;
            vungBai.replaceChildren(h('p', { class: 'chu-phu' }, 'Đã dừng ra đề.'));
            if (de) veBai();
          }
          try { await napMon(); } catch (e) { baoLoiNho(e); }
          if (conSong()) veChon();
        },
      }),
      dsMon.length ? oXo({
        nhan: 'Môn', gt: mon,
        muc: dsMon.map((m) => ({ gt: String(m.ma), chu: chuSach(m.nhan) || String(m.ma) })),
        doi: (v) => { mon = v; },
      }) : null,
      oXo({
        nhan: 'Số câu', gt: soCau,
        muc: [3, 5, 10].map((n) => ({ gt: String(n), chu: `${n} câu` })),
        doi: (v) => { soCau = v; },
      }),
      oXo({
        nhan: 'Độ khó', gt: doKho,
        muc: [
          { gt: 'de', chu: 'Dễ' }, { gt: 'trung_binh', chu: 'Vừa' }, { gt: 'kho', chu: 'Khó' },
        ],
        doi: (v) => { doKho = v; },
      }),
      oChuDe, nutRa, nutDung,
    ].filter(Boolean));
  }

  function veBai(chonLai) {
    if (!de) {
      vungBai.replaceChildren(h('p', { class: 'chu-phu' },
        'Chọn lớp và môn rồi bấm Ra đề để bắt đầu luyện tập.'));
      return;
    }
    const cauHoi = (de.cau_hoi || []).filter((c) => c && typeof c === 'object');
    cauHienTai = Math.min(Math.max(0, cauHienTai), Math.max(0, cauHoi.length - 1));
    const c = cauHoi[cauHienTai];
    const demDaTra = () => cauHoi
      .filter((x) => String(traLoi[x.id] || '').trim()).length;
    const chuTienDo = h('span', { class: 'chu-phu' });
    const capNhatTienDo = () => {
      chuTienDo.textContent = ` · đã trả lời ${demDaTra()}/${cauHoi.length} câu`;
    };
    capNhatTienDo();

    const nutNop = h('button', {
      class: 'nut nut-chinh', type: 'button', 'data-bam': 'nop-bai', disabled: dangNop,
    }, bieuTuong('gui', 18), dangNop ? 'Đang chấm…' : 'Nộp bài');
    nutNop.addEventListener('click', async () => {
      if (dangNop || ketQua || !conSong()) return;
      const deNop = de;
      const luot = ++luotNop;
      dangNop = true; veBai();
      try {
        if (nguonKho && coHanh(nguonKho, 'luu_de')) {
          await goi(nguonKho, 'luu_de', { quiz_id: deNop.quiz_id, de: deNop }, conSong);
        }
        if (luot !== luotNop || de !== deNop || !conSong()) return;
        const answers = {};
        for (const x of cauHoi) answers[x.id] = traLoi[x.id] || '';
        const j = moBoc(await goi(nguonDe, 'cham_de',
          { quiz_id: deNop.quiz_id, answers }, conSong));
        if (luot !== luotNop || de !== deNop || !conSong()) return;
        ketQua = moBoc(j?.ket_qua || j);
        dangNop = false; veBai();
        napKho().catch(baoLoiNho);
      } catch (e) {
        if (luot === luotNop && de === deNop) baoLoiNho(e);
      } finally {
        if (luot === luotNop) { dangNop = false; if (conSong() && de === deNop) veBai(); }
      }
    });

    const chiTiet = new Map((ketQua?.chi_tiet || []).filter(Boolean).map((x) => [x.id, x]));
    const phanCau = [];
    if (c) {
      const deBai = chuSach(c.de_bai ?? c.cau_hoi ?? c.noi_dung ?? c.ten);
      const luaChon = Array.isArray(c.lua_chon) ? c.lua_chon
        : Array.isArray(c.cac_lua_chon) ? c.cac_lua_chon : null;
      const vungGoiY = h('div', { class: 'ds-goi-y-hoc' },
        chuGoiY[c.id] ? h('p', { class: 'chu-phu' }, chuGoiY[c.id]) : null);
      const cap = capGoiY[c.id] || 0;
      const nutGoiY = coHanh(nguonDe, 'goi_y') && !ketQua ? h('button', {
        class: 'nut', type: 'button', 'data-bam': 'goi-y-hoc', disabled: cap >= 3,
        onclick: async () => {
          const capMoi = Math.min(3, (capGoiY[c.id] || 0) + 1);
          capGoiY[c.id] = capMoi;
          nutGoiY.disabled = true;
          try {
            const j = moBoc(await goi(nguonDe, 'goi_y', {
              cau_hoi: deBai,
              goi_y_dap_an: Array.isArray(c.dap_an) ? '' : chuSach(c.dap_an),
              cap: capMoi,
            }, conSong));
            const chu = chuSach(j?.goi_y || j?.chu
              || (typeof j?.ket_qua === 'string' ? j.ket_qua : ''));
            chuGoiY[c.id] = chu ? `Gợi ý bậc ${capMoi}: ${chu}`
              : 'Chưa có gợi ý cho câu này.';
            if (conSong()) veBai('[data-bam="goi-y-hoc"]');
          } catch (e) { baoLoiNho(e); nutGoiY.disabled = false; }
        },
      }, cap >= 3 ? 'Đã hết gợi ý' : cap ? `Gợi ý bậc ${cap + 1}` : 'Gợi ý') : null;
      const ct = chiTiet.get(c.id);
      let oTraLoi = null;
      if (!luaChon) {
        oTraLoi = h('textarea', {
          class: 'ds-o-tra-loi', rows: 2,
          'aria-label': `Trả lời câu ${cauHienTai + 1}`,
          placeholder: 'Ghi câu trả lời của em…', disabled: !!ketQua || dangNop,
          oninput: (e) => { traLoi[c.id] = e.target.value; capNhatTienDo(); },
        });
        oTraLoi.value = traLoi[c.id] || '';
      }
      phanCau.push(h('div', { class: 'ds-cau-hoi' },
        h('p', { class: 'ds-de-bai' }, `Câu ${cauHienTai + 1}. ${deBai}`),
        luaChon
          ? h('div', { class: 'ds-dap-an' }, ...luaChon.map((lc, chiSo) => {
            const chu = typeof lc === 'object' && lc !== null
              ? (lc.chu ?? lc.nhan ?? lc.ma ?? '') : lc;
            const gt = typeof lc === 'object' && lc !== null
              ? chuSach(lc.ma ?? lc.chu ?? lc.nhan ?? '') : chuSach(lc);
            return h('button', {
              class: `nut ds-lua-chon${traLoi[c.id] === gt ? ' ds-lua-chon-chon' : ''}`,
              type: 'button', 'aria-pressed': String(traLoi[c.id] === gt),
              'data-lua-chon': chiSo,
              disabled: !!ketQua || dangNop,
              onclick: () => { traLoi[c.id] = gt; veBai(`[data-lua-chon="${chiSo}"]`); },
            }, chuSach(chu));
          }))
          : oTraLoi,
        ...[nutGoiY, vungGoiY,
          ct ? h('p', { class: 'ds-nhan-xet-hoc' },
            [ct.khen, ct.phan_hoi].map(chuSach).filter(Boolean).join(' ')
            || (ct.dung ? 'Đúng rồi.' : 'Câu này chưa đúng, em xem lại nhé.')) : null,
        ].filter(Boolean)));
    }

    const nutTruoc = h('button', {
      class: 'nut', type: 'button', 'data-bam': 'cau-truoc', disabled: cauHienTai <= 0,
      onclick: () => { cauHienTai -= 1; veBai('[data-bam="cau-truoc"]'); },
    }, 'Câu trước');
    const nutSau = h('button', {
      class: 'nut', type: 'button', 'data-bam': 'cau-sau',
      disabled: cauHienTai >= cauHoi.length - 1,
      onclick: () => { cauHienTai += 1; veBai('[data-bam="cau-sau"]'); },
    }, 'Câu sau');

    vungBai.replaceChildren(...[
      h('p', { class: 'ds-tien-do-hoc' },
        [de.chu_de, de.mon, de.lop ? `Lớp ${de.lop}` : ''].map(chuSach).filter(Boolean).join(' · ')
        || 'Bài luyện tập', chuTienDo),
      ...phanCau,
      h('div', { class: 'ds-hang-nut-hoc' },
        nutTruoc,
        h('span', { class: 'chu-phu' }, `Câu ${cauHienTai + 1} trên ${cauHoi.length}`),
        nutSau),
      ketQua
        ? h('div', { class: 'ds-ket-qua-hoc' },
          h('p', { class: 'ds-diem-hoc' },
            ketQua.diem_trung_binh !== undefined && ketQua.diem_trung_binh !== null
              ? `Điểm trung bình: ${ketQua.diem_trung_binh}` : 'Đã chấm xong.'),
          ketQua.can_on_lai ? h('p', { class: 'chu-phu' },
            `Cần ôn lại: ${Array.isArray(ketQua.can_on_lai)
              ? ketQua.can_on_lai.map(chuSach).filter(Boolean).join(', ')
              : chuSach(ketQua.can_on_lai)}`) : null)
        : h('div', { class: 'ds-hang-nut-hoc' }, nutNop),
    ].filter(Boolean));
    if (chonLai) {
      requestAnimationFrame(() => {
        const dich = vungBai.querySelector(chonLai);
        if (dich && !dich.disabled) dich.focus();
      });
    }
  }

  async function napKho() {
    deDaLuu = [];
    if (!nguonKho) { veKho(); return; }
    const j = moBoc(await goi(nguonKho, 'liet_ke_de', {}, conSong));
    const ma = Array.isArray(j?.danh_sach)
      ? j.danh_sach.filter((m) => m !== null && m !== undefined).slice(0, 10) : [];
    for (const m of ma) {
      let d = null;
      if (coHanh(nguonKho, 'doc_de')) {
        try {
          const jd = await goi(nguonKho, 'doc_de', { quiz_id: m }, conSong);
          d = timDe(jd);
        } catch (e) { if (e && e.code === 'da-huy') throw e; }
      }
      deDaLuu.push({ ma: m, de: d });
    }
    if (conSong()) veKho();
  }

  function veKho() {
    if (!nguonKho) {
      vungKho.replaceChildren(h('p', { class: 'chu-phu' }, 'Chưa có trên bản này'));
      return;
    }
    if (!deDaLuu.length) {
      vungKho.replaceChildren(h('p', { class: 'chu-phu' },
        'Chưa có đề nào đã lưu. Nộp bài xong đề sẽ nằm ở đây.'));
      return;
    }
    vungKho.replaceChildren(...deDaLuu.map(({ ma, de: d }) =>
      h('div', { class: 'ds-hang-de' },
        h('span', { class: 'ds-ten-de' },
          d ? [d.chu_de, d.mon, d.lop ? `Lớp ${d.lop}` : '']
            .map(chuSach).filter(Boolean).join(' · ') || chuSach(ma)
            : chuSach(ma)),
        ...[d ? h('button', {
          class: 'nut', type: 'button', disabled: dangNop,
          onclick: async () => {
            if (dangNop) return;
            if (!(await hoiBoBai('Làm lại đề đã lưu'))) return;
            datDeMoi({ ...d, quiz_id: d.quiz_id || ma });
          },
        }, 'Làm lại') : null,
        coHanh(nguonKho, 'xoa_de') ? h('button', {
          class: 'nut nut-icon', type: 'button', 'aria-label': 'Xoá đề đã lưu',
          onclick: async (e) => {
            const nut = e.currentTarget;
            if (nut.disabled) return;
            if (!(await hoi({
              ten: 'Xoá đề', chu: 'Xoá đề đã lưu này chứ?', nut: 'Xoá', nguyHiem: true,
            })) || !conSong()) return;
            nut.disabled = true;
            try {
              await goi(nguonKho, 'xoa_de', { quiz_id: ma }, conSong);
              await napKho(); toast('Đã xoá đề.');
            } catch (err) { nut.disabled = false; baoLoiNho(err); }
          },
        }, bieuTuong('xoa')) : null,
        ].filter(Boolean))));
  }

  async function khoiTao() {
    cho.replaceChildren(h('p', { class: 'chu-phu' }, 'Đang tải học tập…'));
    try {
      ({ congCu } = await napDoiSong());
      if (!conSong()) return;
      nguonDe = timDu(congCu, ['ra_de', 'cham_de']);
      nguonKho = timDu(congCu, ['luu_de', 'liet_ke_de']);
      if (!nguonDe && !nguonKho) {
        cho.replaceChildren(trong('Chưa có trên bản này', null, 'doi-song'));
        return;
      }
      cho.replaceChildren(h('div', { class: 'ds-hoc-tap' },
        h('section', { class: 'the ds-luyen-tap' },
          h('h2', {}, 'Luyện tập'), vungChon, vungBai),
        h('aside', { class: 'the ds-de-da-luu' },
          h('h2', {}, 'Đề đã lưu'), vungKho)));
      if (nguonDe) { await napMon(); veChon(); veBai(); }
      else vungBai.replaceChildren(h('p', { class: 'chu-phu' }, 'Chưa có trên bản này'));
      await napKho();
    } catch (e) {
      if (conSong()) cho.replaceChildren(baoLoi(e, khoiTao));
    }
  }
  await khoiTao();
  return () => {
    song = false; luotRa += 1; luotNop += 1;
    window.removeEventListener('beforeunload', khiSapRoi);
  };
}
