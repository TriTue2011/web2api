// Robot nhỏ dễ thương, dùng chung cho đăng nhập và trò chuyện.
// robot(canvas, { giam, be }) -> { datTrangThai, datMieng, datCamXuc, huy }
import { taoVongVe } from './chung.js';

const TRANG_THAI = ['cho', 'chao', 'nhin', 'che-mat', 'nghi', 'loi', 'vui'];
const CAM_XUC = ['binh-thuong', 'vui', 'buon', 'ngac-nhien', 'lo', 'to-mo'];

export function robot(canvas, { giam = false, be = true } = {}) {
  let trangThai = 'cho';
  let camXuc = 'binh-thuong';
  let miengDich = 0;
  let miengHien = 0;
  let chuotX = 0;
  let chuotY = 0;
  let batDauTrangThai = performance.now() / 1000;
  canvas.dataset.trangThai = trangThai;

  function khiChuot(e) {
    chuotX = Math.max(-1, Math.min(1, (e.clientX / Math.max(1, window.innerWidth)) * 2 - 1));
    chuotY = Math.max(-1, Math.min(1, (e.clientY / Math.max(1, window.innerHeight)) * 2 - 1));
  }
  if (!giam && window.matchMedia && window.matchMedia('(pointer:fine)').matches) {
    window.addEventListener('pointermove', khiChuot, { passive: true });
  }

  const vong = taoVongVe(canvas, {
    giam,
    khoiTao(T, scene) {
      scene.add(new T.HemisphereLight(0xeaf4ff, 0x16264a, 1.25));
      scene.add(new T.AmbientLight(0xffffff, 0.45));
      const denChinh = new T.DirectionalLight(0xffffff, 1.6);
      denChinh.position.set(2.5, 4.5, 4);
      scene.add(denChinh);
      const denXanh = new T.PointLight(0x3f9cff, 14, 12);
      denXanh.position.set(0, 0.5, 2.6);
      scene.add(denXanh);
      const denDo = new T.PointLight(0xff5555, 0, 10);
      denDo.position.set(0, 2.2, 2.8);
      scene.add(denDo);

      const trang = new T.MeshStandardMaterial({ color: 0xf7faff, roughness: 0.32, metalness: 0.04 });
      const trangMo = new T.MeshStandardMaterial({ color: 0xdfe9f7, roughness: 0.45, metalness: 0.03 });
      const kinh = new T.MeshPhysicalMaterial({ color: 0x07111f, roughness: 0.12, metalness: 0.15, clearcoat: 0.8 });
      const xanh = new T.MeshBasicMaterial({ color: 0x63d8ff });
      const xanhMo = new T.MeshBasicMaterial({ color: 0x2f9fe8, transparent: true, opacity: 0.85, blending: T.AdditiveBlending, depthWrite: false });
      const toi = new T.MeshStandardMaterial({ color: 0x243650, roughness: 0.5 });

      const goc = new T.Group();
      scene.add(goc);
      const thanRobot = new T.Group();
      goc.add(thanRobot);

      if (be) {
        const beTron = new T.Mesh(new T.CylinderGeometry(1.18, 1.36, 0.16, 56), toi);
        beTron.position.y = 0.08;
        beTron.scale.z = 0.82;
        goc.add(beTron);
        for (const [r, o] of [[1.12, 0.95], [0.84, 0.75], [0.56, 0.6]]) {
          const v = new T.Mesh(new T.TorusGeometry(r, 0.03, 10, 80),
            new T.MeshBasicMaterial({ color: 0x63d8ff, transparent: true, opacity: o, blending: T.AdditiveBlending, depthWrite: false }));
          v.position.y = 0.18;
          v.rotation.x = Math.PI / 2;
          v.scale.y = 0.82;
          goc.add(v);
        }
        const cot = new T.Mesh(new T.CylinderGeometry(0.55, 0.95, 0.7, 36, 1, true),
          new T.MeshBasicMaterial({ color: 0x63d8ff, transparent: true, opacity: 0.09, blending: T.AdditiveBlending, depthWrite: false, side: T.DoubleSide }));
        cot.position.y = 0.5;
        goc.add(cot);
      }

      // Chân ngắn.
      for (const s of [-1, 1]) {
        const chan = new T.Mesh(new T.CapsuleGeometry(0.16, 0.22, 6, 16), trangMo);
        chan.position.set(0.34 * s, 0.38, 0.05);
        thanRobot.add(chan);
        const ban = new T.Mesh(new T.SphereGeometry(0.2, 24, 16), trang);
        ban.scale.set(1.15, 0.55, 1.45);
        ban.position.set(0.34 * s, 0.22, 0.16);
        thanRobot.add(ban);
      }
      // Thân tròn nhỏ.
      const than = new T.Mesh(new T.SphereGeometry(0.72, 40, 30), trang);
      than.scale.set(1, 1.08, 0.88);
      than.position.y = 1.08;
      thanRobot.add(than);
      const bung = new T.Mesh(new T.SphereGeometry(0.52, 32, 24), trangMo);
      bung.scale.set(1, 1.05, 0.55);
      bung.position.set(0, 1.02, 0.42);
      thanRobot.add(bung);

      // Ngôi nhà phát sáng trên ngực: mái và thân bằng nét ống.
      const nha = new T.Group();
      nha.position.set(0, 1.12, 0.78);
      thanRobot.add(nha);
      function net(diem, banKinh = 0.035) {
        const duong = new T.CatmullRomCurve3(diem.map(([x, y]) => new T.Vector3(x, y, 0)));
        return new T.Mesh(new T.TubeGeometry(duong, 24, banKinh, 8, false), xanh);
      }
      nha.add(net([[-0.24, 0.02], [0, 0.24], [0.24, 0.02]]));
      nha.add(net([[-0.17, 0.05], [-0.17, -0.2], [0.17, -0.2], [0.17, 0.05]]));
      const cua = new T.Mesh(new T.CircleGeometry(0.055, 20), xanh);
      cua.position.set(0, -0.1, 0.01);
      nha.add(cua);

      // Tay: nhóm quay ở vai để vẫy và che mắt.
      function lamTay(s) {
        const vai = new T.Group();
        vai.position.set(0.68 * s, 1.38, 0.08);
        const tay = new T.Mesh(new T.CapsuleGeometry(0.15, 0.42, 6, 18), trang);
        tay.position.y = -0.34;
        vai.add(tay);
        const banTay = new T.Mesh(new T.SphereGeometry(0.19, 24, 18), trang);
        banTay.scale.set(1, 1.1, 0.75);
        banTay.position.y = -0.68;
        vai.add(banTay);
        vai.rotation.z = 0.28 * s;
        thanRobot.add(vai);
        return vai;
      }
      const tayTrai = lamTay(-1);
      const tayPhai = lamTay(1);

      // Đầu bầu dục, mặt kính đen cong.
      const dau = new T.Group();
      dau.position.y = 2.18;
      thanRobot.add(dau);
      const voDau = new T.Mesh(new T.SphereGeometry(0.86, 48, 36), trang);
      voDau.scale.set(1.08, 0.92, 0.92);
      dau.add(voDau);
      const mat = new T.Mesh(new T.SphereGeometry(0.72, 48, 32), kinh);
      mat.scale.set(1.05, 0.78, 0.62);
      mat.position.set(0, -0.02, 0.38);
      dau.add(mat);
      // Vệt sáng trên kính.
      const vet = new T.Mesh(new T.SphereGeometry(0.16, 20, 14),
        new T.MeshBasicMaterial({ color: 0xffffff, transparent: true, opacity: 0.28, blending: T.AdditiveBlending, depthWrite: false }));
      vet.scale.set(1.8, 0.45, 0.3);
      vet.position.set(-0.34, 0.34, 0.78);
      vet.rotation.z = -0.5;
      dau.add(vet);

      // Tai nghe viền xanh sáng.
      const vongTai = new T.Mesh(new T.TorusGeometry(0.88, 0.055, 12, 64, Math.PI), trangMo);
      vongTai.position.y = 0.12;
      dau.add(vongTai);
      for (const s of [-1, 1]) {
        const tai = new T.Group();
        tai.position.set(0.94 * s, 0.02, 0);
        const op = new T.Mesh(new T.CylinderGeometry(0.3, 0.3, 0.2, 36), trang);
        op.rotation.z = Math.PI / 2;
        tai.add(op);
        const vien = new T.Mesh(new T.TorusGeometry(0.3, 0.035, 10, 44), xanh);
        vien.rotation.y = Math.PI / 2;
        vien.position.x = 0.11 * s;
        tai.add(vien);
        const loiTai = new T.Mesh(new T.CircleGeometry(0.17, 28), xanhMo);
        loiTai.rotation.y = s > 0 ? Math.PI / 2 : -Math.PI / 2;
        loiTai.position.x = 0.12 * s;
        tai.add(loiTai);
        dau.add(tai);
      }
      // Ăng ten nhỏ có chấm sáng.
      const anten = new T.Mesh(new T.CapsuleGeometry(0.035, 0.22, 4, 10), trangMo);
      anten.position.set(0.28, 0.86, 0);
      anten.rotation.z = -0.25;
      dau.add(anten);
      const chamAnten = new T.Mesh(new T.SphereGeometry(0.085, 18, 14), xanh);
      chamAnten.position.set(0.36, 1.02, 0);
      dau.add(chamAnten);

      // Mắt cong hình cung.
      function lamMat(s) {
        const m = new T.Mesh(new T.TorusGeometry(0.14, 0.032, 10, 28, Math.PI), xanh.clone());
        m.position.set(0.3 * s, 0.08, 0.82);
        dau.add(m);
        return m;
      }
      const matTrai = lamMat(-1);
      const matPhai = lamMat(1);
      // Ba chấm khi đang nghĩ.
      const cham = [];
      for (let i = -1; i <= 1; i += 1) {
        const c = new T.Mesh(new T.SphereGeometry(0.055, 16, 12), xanh.clone());
        c.position.set(i * 0.22, 0.02, 0.84);
        c.visible = false;
        dau.add(c);
        cham.push(c);
      }
      // Miệng cười; mở miệng bằng cách kéo dọc và hiện khoang miệng.
      const mieng = new T.Mesh(new T.TorusGeometry(0.16, 0.03, 10, 28, Math.PI), xanh.clone());
      mieng.position.set(0, -0.22, 0.82);
      mieng.rotation.z = Math.PI;
      dau.add(mieng);
      const khoang = new T.Mesh(new T.SphereGeometry(0.13, 24, 18),
        new T.MeshBasicMaterial({ color: 0x9feaff }));
      khoang.position.set(0, -0.3, 0.8);
      khoang.scale.set(1, 0.05, 0.35);
      dau.add(khoang);
      // Má hồng rất nhẹ.
      for (const s of [-1, 1]) {
        const ma = new T.Mesh(new T.CircleGeometry(0.09, 20),
          new T.MeshBasicMaterial({ color: 0xff9db4, transparent: true, opacity: 0.35, depthWrite: false }));
        ma.position.set(0.52 * s, -0.2, 0.76);
        ma.scale.set(1.3, 0.7, 1);
        dau.add(ma);
      }

      const mauMat = new T.Color(0x63d8ff);
      const mauDich = new T.Color(0x63d8ff);
      let nhayKeTiep = 2.2;
      let nhayBatDau = -1;
      // Giá trị hiện tại để chuyển trạng thái mượt.
      const hien = { y: 0, dauX: 0, dauY: 0, dauZ: 0, tayT: 0.28, tayP: -0.28, tayTX: 0, tayPX: 0, matY: 1, miengY: 1 };

      return {
        capNhat(gio, dt, dungYen) {
          const k = dungYen ? 1 : Math.min(1, dt * 7);
          const tTrangThai = gio - (batDauTrangThai - (performance.now() / 1000 - gio));
          miengHien += (miengDich - miengHien) * (dungYen ? 1 : Math.min(1, dt * 18));

          let y = Math.sin(gio * 2.1) * 0.035;
          let dauX = Math.sin(gio * 0.9) * 0.03;
          let dauY = chuotX * 0.22;
          let dauZ = Math.sin(gio * 0.55) * 0.045;
          let tayT = 0.28 + Math.sin(gio * 2.1) * 0.06;
          let tayP = -0.28 - Math.sin(gio * 2.1) * 0.06;
          let tayTX = 0;
          let tayPX = 0;
          let matY = 1;
          let miengY = 1;
          mauDich.set(0x63d8ff);
          denDo.intensity += ((trangThai === 'loi' ? 9 : 0) - denDo.intensity) * k;

          if (trangThai === 'chao') {
            tayP = -2.45;
            tayPX = Math.sin(gio * 9) * 0.45;
            dauZ = 0.12;
            y += Math.abs(Math.sin(gio * 4)) * 0.05;
          } else if (trangThai === 'nhin') {
            dauX = 0.28;
            dauY = 0.35;
            tayT = 0.55; tayP = -0.55;
          } else if (trangThai === 'che-mat') {
            tayT = -0.55; tayP = 0.55;
            tayTX = -2.25; tayPX = -2.25;
            dauX = 0.14;
          } else if (trangThai === 'nghi') {
            dauZ = 0.16;
            dauX = -0.06;
            y += Math.sin(gio * 3.2) * 0.025;
          } else if (trangThai === 'loi') {
            dauY = Math.sin(Math.min(1, tTrangThai / 0.7) * Math.PI * 5) * 0.32 * Math.max(0, 1 - tTrangThai / 0.9);
            dauX = 0.24;
            matY = 0.45;
            miengY = -0.55;
            mauDich.set(0xff8a8a);
            tayT = 0.12; tayP = -0.12;
          } else if (trangThai === 'vui') {
            y += Math.abs(Math.sin(gio * 6.5)) * 0.24;
            tayT = 2.5; tayP = -2.5;
            dauZ = Math.sin(gio * 6.5) * 0.08;
            miengY = 1.35;
          }

          // Cảm xúc chồng lên trạng thái.
          if (camXuc === 'vui') { miengY = Math.max(miengY, 1.3); dauZ += 0.06; }
          if (camXuc === 'buon') { dauX += 0.22; matY = Math.min(matY, 0.5); miengY = -0.6; }
          if (camXuc === 'ngac-nhien') { dauX -= 0.14; matY = 1.35; miengY = 0.25; }
          if (camXuc === 'lo') { dauZ += Math.sin(gio * 7) * 0.025; matY = Math.min(matY, 0.65); miengY = 0.35; }
          if (camXuc === 'to-mo') { dauZ += 0.2; dauY += 0.18; matY = 1.15; }

          // Chớp mắt không đều.
          if (!dungYen && trangThai !== 'nghi') {
            if (nhayBatDau < 0 && gio >= nhayKeTiep) nhayBatDau = gio;
            if (nhayBatDau >= 0) {
              const p = (gio - nhayBatDau) / 0.22;
              if (p >= 1) {
                nhayBatDau = -1;
                nhayKeTiep = gio + 1.7 + Math.random() * 2.8;
              } else matY *= Math.max(0.08, Math.abs(p - 0.5) * 2);
            }
          }

          hien.y += (y - hien.y) * k;
          hien.dauX += ((dauX + chuotY * 0.08) - hien.dauX) * k;
          hien.dauY += (dauY - hien.dauY) * k;
          hien.dauZ += (dauZ - hien.dauZ) * k;
          hien.tayT += (tayT - hien.tayT) * k;
          hien.tayP += (tayP - hien.tayP) * k;
          hien.tayTX += (tayTX - hien.tayTX) * k;
          hien.tayPX += (tayPX - hien.tayPX) * k;
          hien.matY += (matY - hien.matY) * (dungYen ? 1 : Math.min(1, dt * 16));
          hien.miengY += (miengY - hien.miengY) * k;

          thanRobot.position.y = hien.y;
          thanRobot.rotation.y = chuotX * 0.06;
          dau.rotation.set(hien.dauX, hien.dauY, hien.dauZ);
          tayTrai.rotation.z = -hien.tayT;
          tayPhai.rotation.z = -hien.tayP;
          tayTrai.rotation.x = hien.tayTX;
          tayPhai.rotation.x = hien.tayPX;

          const dangNghi = trangThai === 'nghi';
          matTrai.visible = matPhai.visible = !dangNghi;
          cham.forEach((c, i) => {
            c.visible = dangNghi;
            const nhay = dungYen ? 1 : 0.65 + Math.max(0, Math.sin(gio * 6 - i * 0.9)) * 0.75;
            c.scale.setScalar(nhay);
            c.position.y = 0.02 + (dungYen ? 0 : Math.max(0, Math.sin(gio * 6 - i * 0.9)) * 0.06);
          });
          matTrai.scale.y = matPhai.scale.y = Math.max(0.06, hien.matY);
          matTrai.rotation.z = camXuc === 'buon' || trangThai === 'loi' ? 0.35 : 0;
          matPhai.rotation.z = camXuc === 'buon' || trangThai === 'loi' ? -0.35 : 0;

          mauMat.lerp(mauDich, k);
          for (const m of [matTrai, matPhai, mieng, ...cham]) m.material.color.copy(mauMat);
          xanh.color.copy(mauMat);
          denXanh.color.copy(mauMat);

          // Miệng: datMieng mở khoang miệng, cảm xúc đổi độ cong.
          const mo = Math.max(0, Math.min(1, miengHien));
          khoang.scale.y = 0.05 + mo * 1.15;
          khoang.visible = mo > 0.03;
          mieng.visible = mo <= 0.55;
          mieng.scale.y = Math.max(0.15, Math.abs(hien.miengY)) * (1 - mo * 0.5);
          mieng.rotation.z = hien.miengY < 0 ? 0 : Math.PI;
          mieng.position.y = hien.miengY < 0 ? -0.38 : -0.22;
          nha.scale.setScalar(1 + Math.sin(gio * 2.4) * 0.03);
          chamAnten.scale.setScalar(1 + Math.sin(gio * 3.4) * 0.14);
        },
        huy() {},
      };
    },
  });

  return {
    datTrangThai(t) {
      if (!TRANG_THAI.includes(t)) return;
      trangThai = t;
      batDauTrangThai = performance.now() / 1000;
      canvas.dataset.trangThai = t;
      vong.yeuCauVe();
    },
    datMieng(muc) {
      const n = Number(muc);
      miengDich = Number.isFinite(n) ? Math.max(0, Math.min(1, n)) : 0;
      vong.yeuCauVe();
    },
    datCamXuc(t) {
      if (!CAM_XUC.includes(t)) return;
      camXuc = t;
      vong.yeuCauVe();
    },
    huy() {
      window.removeEventListener('pointermove', khiChuot);
      vong.huy();
    },
  };
}
