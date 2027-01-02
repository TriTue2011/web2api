// Nói một chiều qua loa camera (trang loa sẽ dùng lại phần mic này).
// Hỏi lại trước, đồng ý mới xin mic; tiếng hạ về 8 kHz một kênh, mã A-law,
// gửi mỗi 400 ms lần lượt, chậm quá 2 giây thì bỏ đoạn cũ.
import { h, bieuTuong, hoi, toast } from './bo-phan.js';
import { lenh } from './thiet-bi.js';

const MAU_MOI_DOAN = 3200; // 400 ms ở 8 kHz

function maALaw(mau) {
  // mau: số thực -1..1, trả một byte A-law theo G.711:
  // mẫu dương đặt bit 0x80 rồi mới XOR 0x55.
  let x = Math.max(-1, Math.min(1, mau)) * 32767;
  const dau = x >= 0 ? 0x80 : 0;
  if (x < 0) x = -x;
  let mu;
  if (x >= 256) {
    mu = 7;
    for (let m = 0x4000; !(x & m) && mu > 0; m >>= 1) mu--;
  } else mu = 0;
  const mantissa = mu === 0 ? (x >> 4) & 0x0f : (x >> (mu + 3)) & 0x0f;
  return (dau | (mu << 4) | mantissa) ^ 0x55;
}

function base64TuByte(byte) {
  let nhi = '';
  for (let i = 0; i < byte.length; i += 8192) {
    nhi += String.fromCharCode(...byte.subarray(i, i + 8192));
  }
  return btoa(nhi);
}

export function taoNoi() {
  let muc = null; // mục camera_phat đang ứng với camera đang xem
  let phien = null;
  let dangMo = false; // đang xin mic/mở phiên, chưa thu tiếng
  let luongMic = null;
  let ctx = null;
  let nutXuLy = null;
  let tatMic = false;
  let batDauLuc = 0;
  let henDongHo = null;
  // Hàng gửi và cờ gửi riêng từng phiên: lượt cũ không điều khiển phiên mới.
  let hangGui = [];
  let dangGuiLuot = 0;
  let loiGuiLienTiep = 0;
  let mauCho = []; // mẫu 8 kHz đang gom cho đủ một đoạn
  let mauDu = []; // mẫu gốc còn thừa chưa đủ một bước hạ tần
  let viTriDoc = 0; // vị trí đọc trong mauDu khi hạ tần
  // Mỗi lượt bắt đầu lấy một số; dong() tăng số để lượt đang chờ ở bất kỳ
  // await nào cũng biết mình đã bị huỷ và tự dọn, không mở mic/phiên nữa.
  let luot = 0;

  const chuDai = h('span', { class: 'cam-chu-dang-noi' }, '');
  const nutTatMic = h('button', { class: 'nut', type: 'button', 'data-bam': 'tat-mic' }, 'Tắt mic');
  const nutKetThuc = h('button', {
    class: 'nut nut-nguy-dam', type: 'button', 'data-bam': 'ket-thuc',
  }, 'Kết thúc');
  const dai = h('div', { class: 'cam-dai-noi', hidden: true }, chuDai, nutTatMic, nutKetThuc);
  const ghiChu = h('p', { class: 'chu-phu cam-ghi-chu-noi', hidden: true },
    'Trình duyệt chỉ cho dùng mic khi mở trang bằng địa chỉ https');
  const nut = h('button', {
    class: 'nut cam-nut-noi', type: 'button', 'data-bam': 'noi', hidden: true, 'aria-label': 'Nói',
  }, bieuTuong('mic', 18), h('span', { class: 'cam-chu-nut-popup' }, 'Nói'));

  function veNut() {
    // Đang mở/đang nói thì ẩn hẳn nút Nói, dải điều khiển thay chỗ.
    nut.hidden = !muc || !!phien || dangMo;
    const anToan = window.isSecureContext;
    nut.disabled = !anToan;
    ghiChu.hidden = !muc || anToan;
  }

  function datMuc(mucMoi) {
    if ((phien || dangMo) && mucMoi?.id !== muc?.id) dong();
    muc = mucMoi;
    veNut();
  }

  async function guiHang(luotNay) {
    if (dangGuiLuot === luotNay) return;
    dangGuiLuot = luotNay;
    try {
      while (luot === luotNay && phien && hangGui.length) {
        // Bỏ đoạn đã thu quá 2 giây trước khi gửi.
        const bayGio = Date.now();
        while (hangGui.length && bayGio - hangGui[0].luc > 2000) hangGui.shift();
        if (!hangGui.length) break;
        const doan = hangGui.shift();
        const phienNay = phien;
        const mucNay = muc;
        try {
          // Loa là thứ nguy hiểm nên máy chủ đòi xác nhận ở TỪNG lệnh; người dùng đã đồng ý lúc mở.
          await lenh(mucNay.id, 'bo_dam_them', { phien: phienNay, alaw_b64: base64TuByte(doan.byte) }, true);
          // Thành công của phiên cũ không được sửa bộ đếm của phiên mới.
          if (luot !== luotNay || phien !== phienNay) break;
          loiGuiLienTiep = 0;
        } catch (e) {
          if (luot !== luotNay || !phien || phien !== phienNay) break;
          loiGuiLienTiep++;
          const ma = e?.ma;
          // Lỗi nghiệp vụ trong phản hồi 200 ({ok:false}) không có mã
          // HTTP, chỉ có .code/.message: phiên đã hết hạn hay không hợp
          // lệ đều rơi vào đây, gửi tiếp cũng không qua được nên dừng
          // ngay. Mất kết nối, hết quyền, phiên hết hạn theo mã HTTP
          // cũng vậy. Lỗi HTTP khác báo ngay từng lần, ba lần liên
          // tiếp thì dừng, không thu tiếp trong im lặng.
          const loiNghiepVu = ma === undefined || ma === null;
          const phienHong = /phien|session|het.?han|expired|invalid/i
            .test(String(e?.code || ''));
          if (loiNghiepVu || phienHong || ma === 0 || ma === 401 || ma === 403
            || ma === 404 || ma === 409 || ma === 410 || loiGuiLienTiep >= 3) {
            toast((e && e.message) || 'Mất kết nối tới camera, đã dừng nói.');
            dong();
            break;
          }
          toast((e && e.message) || 'Chưa gửi được tiếng tới camera.');
        }
      }
    } finally {
      if (dangGuiLuot === luotNay) dangGuiLuot = 0;
    }
  }

  function nhanMau(mauGoc, tanSoGoc) {
    // Chỉ thu khi phiên đã mở thành công và dải dừng đã hiện.
    if (!phien || tatMic) return;
    // Hạ về 8 kHz bằng trung bình các mẫu trong mỗi bước, bỏ mẫu gây rè.
    const buoc = tanSoGoc / 8000;
    const mau = mauDu.concat(Array.from(mauGoc));
    while (viTriDoc + buoc <= mau.length) {
      const dau = viTriDoc, cuoi = viTriDoc + buoc;
      let tong = 0;
      for (let i = Math.floor(dau); i < Math.ceil(cuoi); i++) {
        const trong = Math.min(cuoi, i + 1) - Math.max(dau, i);
        if (trong > 0) tong += mau[i] * trong;
      }
      mauCho.push(tong / buoc);
      viTriDoc = cuoi;
      if (mauCho.length >= MAU_MOI_DOAN) {
        const byte = new Uint8Array(MAU_MOI_DOAN);
        for (let k = 0; k < MAU_MOI_DOAN; k++) byte[k] = maALaw(mauCho[k]);
        mauCho = [];
        hangGui.push({ byte, luc: Date.now() });
        guiHang(luot);
      }
    }
    const giuTu = Math.floor(viTriDoc);
    mauDu = mau.slice(giuTu);
    viTriDoc -= giuTu;
  }

  function veDongHo() {
    const giay = Math.floor((Date.now() - batDauLuc) / 1000);
    const gio = `${Math.floor(giay / 60)}:${String(giay % 60).padStart(2, '0')}`;
    // Màn hẹp chỉ chấm trạng thái và thời gian, đủ chỗ hai nút.
    chuDai.textContent = window.matchMedia('(max-width: 767px)').matches
      ? `● ${gio}` : `Đang nói ${gio}`;
  }

  async function batDau() {
    if (!muc || phien || dangMo) return;
    const mucNay = muc;
    const luotNay = ++luot;
    const conSong = () => luot === luotNay;
    let luongNay = null;
    let ctxNay = null;
    const donLuotNay = () => {
      if (luongNay) luongNay.getTracks().forEach((t) => t.stop());
      if (ctxNay) ctxNay.close().catch(() => {});
    };
    const dongY = await hoi({
      ten: 'Nói qua camera',
      chu: 'Người ở camera sẽ nghe được tiếng anh',
      nut: 'Nói',
    });
    if (!dongY || !conSong()) return;
    dangMo = true;
    loiGuiLienTiep = 0;
    veNut();
    try {
      luongNay = await navigator.mediaDevices.getUserMedia({ audio: true });
      if (!conSong()) { donLuotNay(); return; }
      luongMic = luongNay;
      // Chuẩn bị bộ xử lý nhưng CHƯA nối nguồn mic: tiếng chỉ bắt đầu
      // chảy sau khi phiên mở xong và dải dừng đã hiện.
      ctxNay = new AudioContext();
      ctx = ctxNay;
      const tanSo = ctxNay.sampleRate;
      await ctxNay.resume();
      if (!conSong()) { donLuotNay(); return; }
      await ctxNay.audioWorklet.addModule(new URL('./mic-xu-ly.js', import.meta.url));
      if (!conSong()) { donLuotNay(); return; }
      const nutNay = new AudioWorkletNode(ctxNay, 'mic-xu-ly');
      nutXuLy = nutNay;
      nutNay.port.onmessage = (e) => { if (nutXuLy === nutNay) nhanMau(e.data, tanSo); };
      const j = await lenh(mucNay.id, 'bo_dam_mo', undefined, true);
      const phienNay = j?.phien ?? j?.trang_thai_moi?.phien;
      if (!conSong()) {
        // Đã bị huỷ trong lúc chờ máy chủ: đóng ngay phiên vừa mở.
        if (phienNay !== undefined && phienNay !== null) {
          lenh(mucNay.id, 'bo_dam_dong', { phien: phienNay }, true).catch(() => {});
        }
        donLuotNay();
        return;
      }
      if (phienNay === undefined || phienNay === null) throw new Error('Camera không mở được phiên nói.');
      // Gán phiên và hiện dải dừng NGAY khi mở xong: đóng popup từ đây
      // luôn gửi bo_dam_dong, rồi mới nối nguồn mic để bắt đầu thu.
      phien = phienNay;
      dangMo = false;
      tatMic = false;
      nutTatMic.textContent = 'Tắt mic';
      batDauLuc = Date.now();
      dai.hidden = false;
      veDongHo();
      henDongHo = setInterval(veDongHo, 500);
      veNut();
      const nguon = ctxNay.createMediaStreamSource(luongNay);
      nguon.connect(nutNay);
      // Nối tới đầu ra qua nút tắt tiếng: không nối thì trình duyệt có thể
      // không kéo đồ thị tiếng, bộ xử lý chỉ chạy một lúc rồi ngừng gửi mẫu.
      const tatTieng = ctxNay.createGain();
      tatTieng.gain.value = 0;
      nutNay.connect(tatTieng);
      tatTieng.connect(ctxNay.destination);
    } catch (e) {
      if (!conSong()) { donLuotNay(); return; }
      toast((e && e.message) || 'Không dùng được mic.');
      dong();
    }
  }

  // Tắt mic và gửi bo_dam_dong ngay (đóng popup, đổi trang, ẩn tab, mất mạng).
  function dong() {
    luot++; // huỷ lượt đang chờ ở bất kỳ await nào
    const phienCu = phien;
    const mucCu = muc;
    phien = null;
    dangMo = false;
    hangGui = []; mauCho = []; mauDu = []; viTriDoc = 0;
    clearInterval(henDongHo); henDongHo = null;
    dai.hidden = true;
    // Gửi đóng phiên trước khi dọn mic, để lệnh đi ngay cả khi dọn dẹp chậm.
    if (phienCu !== null && phienCu !== undefined && mucCu) {
      lenh(mucCu.id, 'bo_dam_dong', { phien: phienCu }, true).catch(() => {});
    }
    if (nutXuLy) {
      nutXuLy.port.onmessage = null;
      try { nutXuLy.disconnect(); } catch { /* bỏ qua */ }
      nutXuLy = null;
    }
    if (ctx) { ctx.close().catch(() => {}); ctx = null; }
    if (luongMic) { luongMic.getTracks().forEach((t) => t.stop()); luongMic = null; }
    veNut();
  }

  nut.addEventListener('click', batDau);
  nutKetThuc.addEventListener('click', dong);
  nutTatMic.addEventListener('click', () => {
    tatMic = !tatMic;
    nutTatMic.textContent = tatMic ? 'Bật mic' : 'Tắt mic';
    if (luongMic) luongMic.getAudioTracks().forEach((t) => { t.enabled = !tatMic; });
    if (tatMic) {
      // Bỏ mọi mẫu/đoạn chưa gửi: tắt mic là tiếng cũ không đi nữa.
      hangGui = []; mauCho = []; mauDu = []; viTriDoc = 0;
    }
  });
  // Mất mạng là dong() chạy trước khi lệnh gửi kịp báo lỗi, nên phải
  // báo lý do ngay tại đây; toast đặt trong hộp thoại đang mở trên
  // cùng nên người dùng thấy được trên popup camera.
  const khiOffline = () => {
    if (phien || dangMo) toast('Mất kết nối tới camera, đã dừng nói.');
    dong();
  };
  const khiAnTab = () => { if (document.hidden) dong(); };
  window.addEventListener('offline', khiOffline);
  document.addEventListener('visibilitychange', khiAnTab);

  // Popup đóng thì gọi: gỡ chỗ nghe để mở đóng nhiều lần không gắn chồng.
  function huy() {
    dong();
    window.removeEventListener('offline', khiOffline);
    document.removeEventListener('visibilitychange', khiAnTab);
  }

  veNut();
  return { nut, dai, ghiChu, datMuc, dong, huy };
}
