// Quả cầu lưới hạt phát sáng trên bệ, dùng ở thẻ «Máy AI» và xem thử riêng.
// quaCau(canvas, { giam }) -> { datTrangThai, huy }
import { taoVongVe } from './chung.js';

const TRANG_THAI = ['chay', 'nghi', 'dung', 'loi'];
const SO_HAT = 700;

export function quaCau(canvas, { giam = false } = {}) {
  let trangThai = 'chay';
  canvas.dataset.trangThai = trangThai;

  const vong = taoVongVe(canvas, {
    giam,
    khoiTao(T, scene) {
      scene.add(new T.HemisphereLight(0xd9ecff, 0x0a1830, 1.1));
      scene.add(new T.AmbientLight(0xffffff, 0.4));
      const den = new T.PointLight(0x3f8cff, 18, 14);
      den.position.set(0, 2.4, 3.4);
      scene.add(den);

      const goc = new T.Group();
      scene.add(goc);
      const cau = new T.Group();
      cau.position.y = 1.85;
      goc.add(cau);

      const mauDich = {
        chay: new T.Color(0x63c8ff),
        nghi: new T.Color(0xb78cff),
        dung: new T.Color(0x8a94a6),
        loi: new T.Color(0xff6b6b),
      };
      const mauHien = mauDich.chay.clone();

      // Khoảng 700 hạt rải đều trên mặt cầu (xoắn Fibonacci).
      const banKinh = 1.28;
      const viTriGoc = new Float32Array(SO_HAT * 3);
      const viTri = new Float32Array(SO_HAT * 3);
      const gocVang = Math.PI * (3 - Math.sqrt(5));
      for (let i = 0; i < SO_HAT; i += 1) {
        const y = 1 - (i / (SO_HAT - 1)) * 2;
        const r = Math.sqrt(Math.max(0, 1 - y * y));
        const th = gocVang * i;
        viTriGoc[i * 3] = Math.cos(th) * r * banKinh;
        viTriGoc[i * 3 + 1] = y * banKinh;
        viTriGoc[i * 3 + 2] = Math.sin(th) * r * banKinh;
      }
      viTri.set(viTriGoc);
      const hinhHat = new T.BufferGeometry();
      hinhHat.setAttribute('position', new T.Float32BufferAttribute(viTri, 3));
      const vatHat = new T.PointsMaterial({
        color: mauHien.clone(), size: 0.045, transparent: true, opacity: 0.95,
        blending: T.AdditiveBlending, depthWrite: false,
      });
      cau.add(new T.Points(hinhHat, vatHat));

      // Đường mảnh nối các hạt gần nhau.
      const doan = [];
      for (let i = 0; i < SO_HAT; i += 1) {
        let ganNhat = -1;
        let khoangNho = Infinity;
        for (let j = i + 1; j < SO_HAT; j += 1) {
          const dx = viTriGoc[i * 3] - viTriGoc[j * 3];
          const dy = viTriGoc[i * 3 + 1] - viTriGoc[j * 3 + 1];
          const dz = viTriGoc[i * 3 + 2] - viTriGoc[j * 3 + 2];
          const d = dx * dx + dy * dy + dz * dz;
          if (d < khoangNho) { khoangNho = d; ganNhat = j; }
        }
        if (ganNhat >= 0 && khoangNho < 0.09) doan.push(i, ganNhat);
      }
      const viTriDoan = new Float32Array(doan.length * 3);
      doan.forEach((chiSo, n) => {
        viTriDoan[n * 3] = viTriGoc[chiSo * 3];
        viTriDoan[n * 3 + 1] = viTriGoc[chiSo * 3 + 1];
        viTriDoan[n * 3 + 2] = viTriGoc[chiSo * 3 + 2];
      });
      const hinhDoan = new T.BufferGeometry();
      hinhDoan.setAttribute('position', new T.Float32BufferAttribute(viTriDoan, 3));
      const vatDoan = new T.LineBasicMaterial({
        color: mauHien.clone(), transparent: true, opacity: 0.28,
        blending: T.AdditiveBlending, depthWrite: false,
      });
      cau.add(new T.LineSegments(hinhDoan, vatDoan));

      // Lõi sáng mờ ở giữa.
      const loiVat = new T.MeshBasicMaterial({
        color: mauHien.clone(), transparent: true, opacity: 0.14,
        blending: T.AdditiveBlending, depthWrite: false,
      });
      cau.add(new T.Mesh(new T.SphereGeometry(0.72, 28, 20), loiVat));

      // Hai vòng nghiêng quay quanh.
      const vatVong = new T.MeshBasicMaterial({
        color: mauHien.clone(), transparent: true, opacity: 0.75,
        blending: T.AdditiveBlending, depthWrite: false,
      });
      const vong1 = new T.Mesh(new T.TorusGeometry(1.62, 0.018, 8, 96), vatVong);
      vong1.rotation.x = Math.PI / 2.35;
      cau.add(vong1);
      const vong2 = new T.Mesh(new T.TorusGeometry(1.78, 0.014, 8, 96), vatVong);
      vong2.rotation.x = Math.PI / 1.85;
      vong2.rotation.y = 0.7;
      cau.add(vong2);

      // Bệ sáng bên dưới.
      const toi = new T.MeshStandardMaterial({ color: 0x22344f, roughness: 0.5 });
      const beTron = new T.Mesh(new T.CylinderGeometry(1.05, 1.22, 0.16, 48), toi);
      beTron.position.y = 0.08;
      beTron.scale.z = 0.82;
      goc.add(beTron);
      for (const r of [1.02, 0.72, 0.44]) {
        const v = new T.Mesh(new T.TorusGeometry(r, 0.028, 10, 72), vatVong);
        v.position.y = 0.18;
        v.rotation.x = Math.PI / 2;
        v.scale.y = 0.82;
        goc.add(v);
      }
      const cotSang = new T.Mesh(
        new T.CylinderGeometry(0.5, 0.85, 0.55, 32, 1, true),
        new T.MeshBasicMaterial({
          color: mauHien.clone(), transparent: true, opacity: 0.1,
          blending: T.AdditiveBlending, depthWrite: false, side: T.DoubleSide,
        }),
      );
      cotSang.position.y = 0.45;
      goc.add(cotSang);

      let tocDo = 0.25;
      return {
        capNhat(gio, dt, dungYen) {
          const dichToc = trangThai === 'nghi' ? 1.15
            : trangThai === 'dung' ? 0.015
              : trangThai === 'loi' ? 0.12 : 0.25;
          tocDo += (dichToc - tocDo) * (dungYen ? 1 : Math.min(1, dt * 4));
          if (!dungYen) {
            cau.rotation.y += tocDo * dt;
            vong1.rotation.z += tocDo * 0.9 * dt;
            vong2.rotation.z -= tocDo * 0.7 * dt;
          }
          cau.position.y = 1.85 + (trangThai === 'dung' ? 0 : Math.sin(gio * 1.4) * 0.05);

          // Hạt gợn sóng khi đang nghĩ, còn lại về đúng mặt cầu.
          const song = trangThai === 'nghi' && !dungYen;
          for (let i = 0; i < SO_HAT; i += 1) {
            const heSo = song
              ? 1 + Math.sin(gio * 4.2 + viTriGoc[i * 3 + 1] * 3.4 + i * 0.012) * 0.045
              : 1;
            viTri[i * 3] = viTriGoc[i * 3] * heSo;
            viTri[i * 3 + 1] = viTriGoc[i * 3 + 1] * heSo;
            viTri[i * 3 + 2] = viTriGoc[i * 3 + 2] * heSo;
          }
          hinhHat.attributes.position.needsUpdate = true;

          mauHien.lerp(mauDich[trangThai], dungYen ? 1 : Math.min(1, dt * 5));
          vatHat.color.copy(mauHien);
          vatDoan.color.copy(mauHien);
          vatVong.color.copy(mauHien);
          loiVat.color.copy(mauHien);
          cotSang.material.color.copy(mauHien);
          den.color.copy(mauHien);
          const sang = trangThai === 'dung' ? 0.45 : 0.95;
          vatHat.opacity += (sang - vatHat.opacity) * (dungYen ? 1 : Math.min(1, dt * 5));
        },
        huy() {},
      };
    },
  });

  return {
    datTrangThai(t) {
      if (!TRANG_THAI.includes(t)) return;
      trangThai = t;
      canvas.dataset.trangThai = t;
      vong.yeuCauVe();
    },
    huy() { vong.huy(); },
  };
}
