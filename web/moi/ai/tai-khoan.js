import {
    h, goi, kho, gocTaiKhoan, duongTaiKhoan, tenHang, tenTaiKhoan,
    tenGoi, tenDuong, tenTrangThaiDuong, lyDoDangNhap, thoiDiem,
    nut, khoaNut, oTim, oNhap, oChon, oTich, khopTim, cum, cot, phu,
    dongThongTin, capDanhSach, taoPhanTrang, dangCho, trong, baoLoi,
    mo404, toast, hoi, thongBaoLoi, tongHopTaiKhoan,
    docNhan, chuTimTaiKhoan
} from './chung.js';

const duongLoat = `${gocTaiKhoan}/dang-nhap-hang-loat`;

function xacNhan(ten, chu, nutXacNhan) {
    return hoi({ ten, chu, nut: nutXacNhan, nguyHiem: true });
}

function coHang(m) {
    return Boolean(m && m.id && !m.chuaThuocHang);
}

/*
 * Nhóm chỉ dùng để sắp danh sách.
 * Chỉ đăng nhập khi máy chủ xác nhận đúng nhà cung cấp.
 */
function dungHang(m, t) {
    return Boolean(
        coHang(m) &&
        t &&
        typeof t.module_id === 'string' &&
        t.module_id.length > 0 &&
        t.module_id === m.id
    );
}

function coTheDangNhap(m, t) {
    return Boolean(
        dungHang(m, t) &&
        m.dang_nhap_tu_dong &&
        t.loai !== 'nhap' &&
        !t.bi_cam &&
        t.trang_thai !== 'tam_dung'
    );
}

function chuTrangThai(tt) {
    const moc = thoiDiem(tt.moc);
    return moc ? `${tt.chu} · hồi lúc ${moc}` : tt.chu;
}

function tenViec(tt, m, t) {
    if (t.loai === 'nhap' || !coHang(m)) return 'Chi tiết';
    if (tt.viec === 'mat-khau') return 'Đổi mật khẩu';
    if (tt.viec === 'otp') return 'Đổi khoá OTP';
    if (tt.viec === 'nhap-ma' && coTheDangNhap(m, t)) return 'Nhập mã';
    if (tt.viec === 'lien-ket' && dungHang(m, t)) return 'Xác minh';
    if (tt.viec === 'dang-nhap' && coTheDangNhap(m, t)) {
        return 'Đăng nhập lại';
    }
    return 'Chi tiết';
}

/*
 * Mỗi lần vào màn con có một vòng riêng.
 * Khi quay lại, giữ nguyên danh sách và các lựa chọn trước đó.
 */
function taoDieuHuong(ctx) {
    let man = null;

    function vao(ten, ve, nutMo = document.activeElement) {
        if (!ctx.vong.song() || man) return;

        const vong = ctx.vong.con();
        const noi = h('div', { class: 'ai-noi-dung-con' });
        const chan = h('div', { class: 'ai-chan-hop' });
        const viec = h('div', { class: 'ai-viec-chan' });
        const p = ctx.cuaSo.p;
        const thanCu = ctx.noi.closest('.ai-hop-hang');
        const chanCu = ctx.phanChan.closest('.ai-chan-hop');
        const coDieuHuong = typeof p.vao === 'function' &&
            typeof p.ra === 'function';

        let daRa = false;
        let theoDoi = null;

        function don() {
            if (daRa) return;
            daRa = true;
            theoDoi?.disconnect();

            for (const o of noi.querySelectorAll(
                'input[type="password"], textarea'
            )) {
                o.value = '';
            }

            vong.don();
            if (man?.noi === noi) man = null;
        }

        function ra() {
            if (daRa) return;
            don();

            if (!ctx.vong.song()) return;

            if (coDieuHuong) {
                p.ra();
            } else {
                if (noi.isConnected && thanCu) noi.replaceWith(thanCu);
                if (chan.isConnected && chanCu) chan.replaceWith(chanCu);
            }

            queueMicrotask(() => {
                if (!ctx.vong.song()) return;

                if (nutMo?.isConnected && !nutMo.disabled) {
                    nutMo.focus({ preventScroll: true });
                }
            });
        }

        const quayLai = nut('Quay lại', ra);
        chan.append(viec, quayLai);

        const s = {
            ...ctx,
            vong,
            noi,
            chan: viec,
            ra,
            quayLai
        };

        man = s;

        function baoHong(e) {
            if (!vong.song()) return;

            noi.replaceChildren(baoLoi(e, () => {
                ra();
                vao(ten, ve, nutMo);
            }));
        }

        try {
            if (coDieuHuong) {
                p.vao({ ten, than: noi, chan });
            } else {
                noi.append(h('h3', { class: 'ai-tieu-de-nho' }, ten));
                thanCu?.replaceWith(noi);
                chanCu?.replaceWith(chan);
            }

            if (ctx.cuaSo.hop) {
                theoDoi = new MutationObserver(() => {
                    if (!noi.isConnected && vong.song()) don();
                });

                theoDoi.observe(ctx.cuaSo.hop, {
                    childList: true,
                    subtree: true
                });
            }

            vong.khiDon(() => {
                theoDoi?.disconnect();

                if (man?.noi === noi) man = null;

                for (const o of noi.querySelectorAll(
                    'input[type="password"], textarea'
                )) {
                    o.value = '';
                }
            });

            Promise.resolve(ve(s)).catch(baoHong);
        } catch (e) {
            baoHong(e);
        }
    }

    return { vao };
}

export function veTaiKhoan(ctx) {
    const { x, m, vong, noi, phanChan } = ctx;
    const dieuHuong = taoDieuHuong(ctx);

    const goc = cot();
    const tai = h('div', {}, dangCho());
    const loi = h('div', { class: 'ai-cac-loi' });
    const phanLoc = h('div', {
        class: 'ai-bo-loc ai-bo-loc-tai-khoan'
    });
    const thanh = h('div', { class: 'ai-thanh-tai-khoan' });
    const thanhChon = h('div', { class: 'ai-thanh-chon-nhieu' });
    const danhSach = h('div', { class: 'ai-ds-tai-khoan' });
    const rong = h('div', { class: 'ai-rong' });
    const choLoat = h('div', { class: 'ai-cot' });
    const viecNhieu = h('div', { class: 'ai-cot' });

    let tu = '';
    let loc = 'tat-ca';
    let chonNhieu = false;
    let dangLam = false;

    const daChon = new Set();
    const cacNut = new Map();
    const cacLoi = new Map();
    const phanTrang = taoPhanTrang(capNhat);

    const tim = oTim('Tìm tài khoản', gt => {
        tu = gt;
        phanTrang.datLai();
        capNhat();
    });

    tim.setAttribute(
        'name',
        `ai-tim-tai-khoan-${m.id || 'chua-thuoc-hang'}`
    );

    const locDt = oChon('Lọc tài khoản', [], loc, gt => {
        loc = gt;
        phanTrang.datLai();
        capNhat();
    });

    locDt.classList.add('ai-loc-dt');
    locDt.setAttribute(
        'name',
        `ai-loc-tai-khoan-${m.id || 'chua-thuoc-hang'}`
    );

    const boLoc = [
        ['tat-ca', 'Tất cả'],
        ['can', 'Cần xử lý'],
        ['con', 'Còn lượt'],
        ['het', 'Hết lượt'],
        ['cho', 'Chờ đăng nhập'],
        ['dung', 'Tạm dừng'],
        ['chua-biet', 'Chưa rõ hạn mức']
    ];

    for (const [ma, ten] of boLoc) {
        const n = nut(ten, () => {
            loc = ma;
            phanTrang.datLai();
            capNhat();
        }, 'ai-nut-loc');

        cacNut.set(ma, n);
        phanLoc.append(n);
    }

    function moChiTiet(t, viec = '', nutMo) {
        if (!vong.song() || dangLam || !t) return;

        /*
         * Dùng bản ghi mới nhất. Không lấy quyền đăng nhập
         * từ vị trí của tài khoản trong danh sách hãng.
         */
        const moi = x.ds?.find(a => a.id === t.id);
        if (!moi) return;

        if (!dungHang(m, moi) &&
            ['dang-nhap', 'nhap-ma', 'lien-ket'].includes(viec)) {
            viec = '';
        }

        dieuHuong.vao(tenTaiKhoan(moi), s => {
            veChiTiet(s, moi, viec);
        }, nutMo);
    }

    function themTaiKhoan(nutMo) {
        if (!coHang(m) || dangLam) return;

        dieuHuong.vao('Thêm tài khoản', async s => {
            const cho = dangCho();
            s.noi.append(cho);

            const mod = await import('./them-tai-khoan.js');
            if (!s.vong.song()) return;

            cho.remove();

            mod.veThemTaiKhoan({
                ...s,
                sauLuu(t, dangNhap) {
                    if (!s.vong.song()) return;

                    s.ra();

                    if (!vong.song()) return;

                    if (dangNhap && t && coTheDangNhap(m, t)) {
                        moChiTiet(t, 'dang-nhap', nutMo);
                    }
                }
            });
        }, nutMo);
    }

    const them = nut('Thêm tài khoản', themTaiKhoan, 'ai-chinh');

    const chon = nut('Chọn nhiều', () => {
        if (dangLam) return;

        chonNhieu = !chonNhieu;
        daChon.clear();
        capNhat();
    });

    const soChon = h('strong', { 'aria-live': 'polite' });

    const chonTrang = nut('Chọn trang này', () => {
        if (dangLam) return;

        const cacDong = [...danhSach.children];
        const bo = cacDong.length > 0 &&
            cacDong.every(d => daChon.has(d.aiTaiKhoan.id));

        for (const dong of cacDong) {
            const id = dong.aiTaiKhoan.id;

            if (bo) daChon.delete(id);
            else daChon.add(id);
        }

        capThanhChon();
    });

    const tamDung = nut('Tạm dừng', () => doiNhieu('dung'));
    const batLai = nut('Bật lại', () => doiNhieu('bat'));
    const xoa = nut('Xoá', () => doiNhieu('xoa'), 'ai-nguy-hiem');

    const theoLoat = taoTheoDoiLoat(ctx, choLoat);

    thanh.append(tim, them);

    thanhChon.append(
        soChon,
        chonTrang,
        tamDung,
        batLai,
        xoa
    );

    phanChan.replaceChildren(chon);

    goc.append(
        tai,
        loi,
        phanLoc,
        locDt,
        thanh,
        thanhChon,
        viecNhieu,
        choLoat,
        danhSach,
        phanTrang.them,
        rong
    );

    noi.replaceChildren(goc);

    function layDaChon() {
        return x.taiKhoan(m).filter(t => daChon.has(t.id));
    }

    async function doiNhieu(viec) {
        if (dangLam || !vong.song()) return;

        let ds = layDaChon();

        if (viec === 'dung') {
            ds = ds.filter(t => t.trang_thai !== 'tam_dung');
        }

        if (viec === 'bat') {
            ds = ds.filter(t =>
                t.trang_thai === 'tam_dung' && !t.bi_cam
            );
        }

        if (!ds.length) {
            toast('Không có tài khoản phù hợp.');
            return;
        }

        const ten = viec === 'xoa'
            ? 'Xoá'
            : viec === 'dung'
                ? 'Tạm dừng'
                : 'Bật lại';

        const tenDaChon = ds.map(tenTaiKhoan);
        const tomTat = tenDaChon.slice(0, 6).join(', ');
        const conLai = ds.length > 6
            ? ` và ${ds.length - 6} tài khoản khác`
            : '';

        if (viec !== 'bat') {
            const dongY = await xacNhan(
                `${ten} ${ds.length} tài khoản?`,
                `${tomTat}${conLai}.${viec === 'xoa'
                    ? ' Các tài khoản bị xoá không thể khôi phục.'
                    : ' Máy sẽ không dùng các tài khoản này cho lượt mới.'}`,
                ten
            );

            if (!dongY || !vong.song() || dangLam) return;
        }

        dangLam = true;
        capThanhChon();

        const vu = vong.con();
        const tienDo = h('div', { class: 'ai-khoi-tien-do' });
        const thongTin = h('span', { role: 'status' });
        const loiHien = h('div', { class: 'ai-cot' });
        const thoiGian = phu('');
        const batDau = Date.now();

        const thanhTienDo = h('progress', {
            class: 'ai-tien-do',
            'aria-label': `Đang ${ten.toLocaleLowerCase('vi')} tài khoản`
        });

        let dung = false;
        let thanhCong = 0;
        let daLam = 0;

        function dem() {
            if (!vu.song()) return;

            const giay = Math.floor((Date.now() - batDau) / 1000);
            thoiGian.textContent = `Đã ${giay} giây`;
            vu.hen(dem, 1000);
        }

        const dungNut = nut('Dừng', async () => {
            const dongY = await xacNhan(
                'Dừng thao tác?',
                `Dừng ${ten.toLocaleLowerCase('vi')} các tài khoản còn chờ. Những thay đổi đã lưu vẫn được giữ.`,
                'Dừng'
            );

            if (!dongY || !vu.song()) return;

            dung = true;
            dungNut.hidden = true;
            thongTin.textContent = 'Đang đợi thao tác hiện tại kết thúc…';
        });

        tienDo.append(
            cum(thongTin, dungNut),
            thanhTienDo,
            thoiGian,
            loiHien
        );

        viecNhieu.replaceChildren(tienDo);
        dem();

        try {
            for (const t of ds) {
                if (dung || !vu.song()) break;

                thongTin.textContent =
                    `${ten}: ${tenTaiKhoan(t)} · ${daLam} trên ${ds.length} đã xử lý`;

                try {
                    if (viec === 'xoa') {
                        const j = await goi(
                            duongTaiKhoan(t.id),
                            'DELETE'
                        );

                        if (!vu.song()) return;

                        if (j?.da_xoa !== true) {
                            throw new Error('Chưa xoá được tài khoản.');
                        }

                        x.boTaiKhoan(t.id);
                    } else {
                        const j = await goi(
                            duongTaiKhoan(t.id, 'tam-dung'),
                            'POST',
                            { tam_dung: viec === 'dung' }
                        );

                        if (!vu.song()) return;

                        if (j?.tai_khoan?.id !== t.id) {
                            throw new Error('Chưa đổi được trạng thái.');
                        }

                        x.capTaiKhoan(j.tai_khoan);
                    }

                    daChon.delete(t.id);
                    thanhCong++;
                } catch (e) {
                    if (!vu.song()) return;

                    if (e?.ma === 404 && e?.code === 'khong_tim_thay') {
                        x.boTaiKhoan(t.id);
                        daChon.delete(t.id);

                        loiHien.append(phu(
                            `${tenTaiKhoan(t)} không còn trong danh sách.`
                        ));
                    } else if (mo404(e)) {
                        dung = true;
                        break;
                    } else {
                        loiHien.append(h('div', { class: 'ai-loi-chu' },
                            `${tenTaiKhoan(t)}: ${thongBaoLoi(e)}`
                        ));
                    }
                }

                daLam++;
            }

            if (!vu.song()) return;

            dungNut.hidden = true;
            thanhTienDo.hidden = true;
            thoiGian.hidden = true;

            thongTin.textContent =
                `${dung ? 'Đã dừng. ' : ''}Đã xử lý thành công ${thanhCong} trên ${ds.length} tài khoản.`;

            toast(thongTin.textContent);

            if (loiHien.childElementCount || dung) {
                tienDo.append(nut('Đóng kết quả', () => {
                    tienDo.remove();
                }));
            } else {
                tienDo.remove();
            }
        } finally {
            vu.don();
            dangLam = false;

            if (vong.song()) {
                if (!daChon.size) chonNhieu = false;
                capNhat();
                x.nap('duong');
            }
        }
    }

    function capThanhChon() {
        thanhChon.hidden = !chonNhieu;
        chon.textContent = chonNhieu ? 'Bỏ chọn' : 'Chọn nhiều';

        khoaNut(chon, dangLam);
        khoaNut(them, dangLam);

        if (!chonNhieu) return;

        const ds = layDaChon();
        soChon.textContent = `Đã chọn ${ds.length}`;

        const tatCa = danhSach.childElementCount > 0 &&
            [...danhSach.children].every(d =>
                daChon.has(d.aiTaiKhoan.id)
            );

        chonTrang.textContent = tatCa
            ? 'Bỏ chọn trang này'
            : 'Chọn trang này';

        khoaNut(chonTrang, dangLam || !danhSach.childElementCount);

        khoaNut(tamDung, dangLam || !ds.some(t =>
            t.trang_thai !== 'tam_dung'
        ));

        khoaNut(batLai, dangLam || !ds.some(t =>
            t.trang_thai === 'tam_dung' && !t.bi_cam
        ));

        khoaNut(xoa, dangLam || !ds.length);

        for (const dong of danhSach.children) {
            if (!dong.aiChon) continue;

            dong.aiChon.checked = daChon.has(dong.aiTaiKhoan.id);
            dong.aiChon.disabled = dangLam;
        }
    }

    function taoDong(t) {
        const dong = h('div', { class: 'ai-dong-tai-khoan' });
        const ten = h('span', { class: 'ai-ten-tai-khoan' });
        const tinhTrang = h('span', {
            class: 'ai-trang-thai-tai-khoan'
        });

        const mo = nut('', n => {
            moChiTiet(dong.aiTaiKhoan, '', n);
        }, 'ai-mo-tai-khoan');

        mo.append(ten, tinhTrang);

        const chonDong = oTich(tenTaiKhoan(t), false);
        chonDong.dong.classList.add('ai-chon-dong');
        dong.aiChon = chonDong.o;

        chonDong.o.addEventListener('change', () => {
            if (dangLam) return;

            const id = dong.aiTaiKhoan.id;

            if (chonDong.o.checked) daChon.add(id);
            else daChon.delete(id);

            capThanhChon();
        });

        const xuLy = nut('Chi tiết', n => {
            const taiKhoan = dong.aiTaiKhoan;
            const tt = x.trangThai(taiKhoan);

            const viec = taiKhoan.loai === 'nhap' || !coHang(m)
                ? ''
                : tt.viec;

            moChiTiet(taiKhoan, viec, n);
        });

        dong.append(mo, chonDong.dong, xuLy);

        dong.aiSua = moi => {
            const tt = x.trangThai(moi);
            const tenMoi = tenTaiKhoan(moi);
            dong.aiTaiKhoan = moi;

            if (ten.textContent !== tenMoi) ten.textContent = tenMoi;

            const chu = chuTrangThai(tt);

            if (tinhTrang.textContent !== chu) {
                tinhTrang.textContent = chu;
            }

            mo.hidden = chonNhieu;
            chonDong.dong.hidden = !chonNhieu;
            chonDong.o.checked = daChon.has(moi.id);
            chonDong.o.disabled = dangLam;
            chonDong.o.setAttribute('aria-label', `Chọn ${tenMoi}`);

            const noiDung = chonDong.dong.querySelector('span');

            if (noiDung && noiDung.textContent !== tenMoi) {
                noiDung.textContent = tenMoi;
            }

            xuLy.hidden = !tt.can || chonNhieu;

            const chuNut = tenViec(tt, m, moi);
            if (xuLy.textContent !== chuNut) xuLy.textContent = chuNut;

            xuLy.setAttribute('aria-label', `${chuNut}: ${tenMoi}`);

            dong.classList.toggle('ai-can-xu-ly', Boolean(tt.can));
        };

        dong.aiSua(t);
        return dong;
    }

    function capLoc(ds) {
        const dem = tongHopTaiKhoan(ds, x.layDuong);

        const muc = boLoc.map(([ma, ten]) => ({
            gt: ma,
            chu: `${ten} ${ma === 'tat-ca' ? dem.tong : dem[ma]}`,
            hien: ma === 'tat-ca' ||
                ma === 'can' ||
                dem[ma] > 0 ||
                ma === loc
        }));

        for (const a of muc) {
            const n = cacNut.get(a.gt);
            n.hidden = !a.hien;
            if (n.textContent !== a.chu) n.textContent = a.chu;
            n.setAttribute('aria-pressed', String(loc === a.gt));
        }

        const hien = muc.filter(a => a.hien);
        const dau = JSON.stringify(hien);

        if (dau !== locDt.aiDau) {
            locDt.aiDau = dau;

            locDt.replaceChildren(...hien.map(a =>
                h('option', { value: a.gt }, a.chu)
            ));
        }

        locDt.value = loc;
        phanLoc.hidden = !ds.length;
        locDt.hidden = !ds.length;
    }

    function capLoi() {
        for (const [ma, ten] of [
            ['ds', 'Danh sách tài khoản'],
            ['duong', 'Đường đăng nhập'],
            ['bang', 'Phân loại tài khoản']
        ]) {
            const e = x.loi.get(ma);
            const cu = cacLoi.get(ma);

            if (!e) {
                cu?.remove();
                cacLoi.delete(ma);
                continue;
            }

            if (cu?.aiLoi === e) continue;

            const khoi = cot(
                h('strong', {}, ten),
                baoLoi(e, () => x.nap(ma))
            );

            khoi.aiLoi = e;

            if (cu) cu.replaceWith(khoi);
            else loi.append(khoi);

            cacLoi.set(ma, khoi);
        }

        loi.hidden = !cacLoi.size;
    }

    function capNhat() {
        if (!vong.song()) return;

        if (x.an.has('ds')) {
            ctx.an();
            return;
        }

        capLoi();

        const co = Array.isArray(x.ds);

        tai.hidden = co || x.loi.has('ds');

        if (!co) {
            thanh.hidden = true;
            chon.hidden = true;
            thanhChon.hidden = true;
            phanLoc.hidden = true;
            locDt.hidden = true;
            danhSach.hidden = true;
            rong.hidden = true;
            phanTrang.them.hidden = true;
            return;
        }

        const ds = x.taiKhoan(m);
        const idCon = new Set(ds.map(t => t.id));

        for (const id of daChon) {
            if (!idCon.has(id)) daChon.delete(id);
        }

        if (!ds.length && !dangLam) chonNhieu = false;

        capLoc(ds);

        tim.hidden = ds.length <= 8 && !tu;
        chon.hidden = !ds.length;
        them.hidden = chonNhieu || !coHang(m);
        thanh.hidden = tim.hidden && them.hidden;

        const hien = ds.filter(t => {
            const tt = x.trangThai(t);

            if (loc !== 'tat-ca' && tt.ma !== loc) return false;

            return khopTim(
                `${chuTimTaiKhoan(t)} ${tt.chu}`,
                tu
            );
        }).sort((a, b) =>
            Number(x.trangThai(b).can) -
            Number(x.trangThai(a).can)
        );

        capDanhSach(
            danhSach,
            phanTrang.lay(hien),
            t => t.id,
            taoDong,
            (dong, t) => dong.aiSua(t)
        );

        danhSach.hidden = !hien.length;
        rong.hidden = Boolean(hien.length);

        if (!hien.length) {
            const chu = ds.length
                ? 'Không tìm thấy tài khoản phù hợp.'
                : m.chuaThuocHang
                    ? 'Không còn tài khoản chưa thuộc hãng.'
                    : 'Chưa có tài khoản. Hãy thêm tài khoản để bắt đầu.';

            if (rong.aiChu !== chu) {
                rong.aiChu = chu;
                rong.replaceChildren(trong(chu));
            }
        }

        capThanhChon();
    }

    x.theo(vong, capNhat);
    capNhat();

    if (coHang(m) && m.dang_nhap_tu_dong) {
        theoLoat.docLai();
    }

    return () => {
        daChon.clear();
        cacNut.clear();
        cacLoi.clear();
        theoLoat.don();
    };
}

/*
 * Theo dõi lượt máy chủ đang xử lý.
 * Tuyến trạng thái chỉ trả lượt hiện tại hoặc gần nhất.
 */
function taoTheoDoiLoat(ctx, cho) {
    const { x, m, vong } = ctx;

    let vongDoc = null;
    let id = '';
    let daChay = false;
    let dangDung = false;
    let ds = [];
    let tu = '';

    const khoi = h('div', { class: 'ai-khoi-tien-do' });
    const tong = h('strong', { role: 'status' });
    const dem = phu('');

    const tienDo = h('progress', {
        class: 'ai-tien-do',
        'aria-label': 'Đang đăng nhập hàng loạt'
    });

    const cacDong = h('div', { class: 'ai-ds-ket-qua' });

    const chiTiet = h('details', {},
        h('summary', {}, 'Kết quả từng tài khoản')
    );

    const loi = h('div', { class: 'ai-cot' });

    const tim = oTim('Tìm kết quả đăng nhập', gt => {
        tu = gt;
        trang.datLai();
        veDong();
    });

    const trang = taoPhanTrang(veDong);

    const dong = nut('Đóng kết quả', () => {
        don();
        cho.replaceChildren();
    });

    const dung = nut('Dừng', async () => {
        if (!id || dangDung || !vong.song()) return;

        const idCu = id;

        const dongY = await xacNhan(
            'Dừng đăng nhập hàng loạt?',
            `Dừng các tài khoản còn chờ của ${tenHang(m)}. Tài khoản đã lưu và phiên đã tạo vẫn được giữ.`,
            'Dừng'
        );

        if (!dongY || !vong.song() || idCu !== id) return;

        dangDung = true;

        try {
            const hienTai = await goi(`${duongLoat}/trang-thai`);

            if (!vong.song() || id !== idCu) return;

            if (hienTai.luot_id !== idCu ||
                hienTai.module_id !== m.id ||
                hienTai.trang_thai_luot !== 'dang_chay') {
                toast('Lượt đăng nhập đã thay đổi.');
                docLai();
                return;
            }

            const j = await goi(`${duongLoat}/dung`, 'POST');

            if (!vong.song() || id !== idCu) return;

            if (j?.ok) toast('Đã dừng các tài khoản còn chờ.');

            docLai(idCu);
        } catch (e) {
            if (!vong.song()) return;

            if (mo404(e)) {
                docLai();
            } else {
                toast(thongBaoLoi(e));
            }
        } finally {
            dangDung = false;
        }
    }, 'ai-nguy-hiem');

    chiTiet.append(tim, cacDong, trang.them);

    khoi.append(
        cum(tong, dung, dong),
        tienDo,
        dem,
        loi,
        chiTiet
    );

    function veDong() {
        const hien = ds.filter(t =>
            khopTim(`Dòng ${t.dong} ${t.ten} ${t.chu}`, tu)
        );

        capDanhSach(
            cacDong,
            trang.lay(hien),
            t => t.dong,
            t => {
                const ten = h('strong', {});
                const tt = phu('');

                const dong = h('div', {
                    class: 'ai-dong-ket-qua'
                }, cot(ten, tt));

                dong.aiSua = a => {
                    if (ten.textContent !== a.ten) ten.textContent = a.ten;
                    if (tt.textContent !== a.chu) tt.textContent = a.chu;

                    tt.classList.toggle(
                        'ai-loi-chu',
                        a.trangThai === 'loi'
                    );
                };

                dong.aiSua(t);
                return dong;
            },
            (dong, t) => dong.aiSua(t)
        );

        tim.hidden = ds.length <= 8 && !tu;
        chiTiet.hidden = !ds.length;
    }

    function docKetQua(a) {
        const trangThai = {
            cho: 'Đang chờ',
            dang_chay: 'Đang đăng nhập',
            xong: 'Đã đăng nhập',
            loi: 'Không thành công',
            bo_qua: 'Đã bỏ qua'
        };

        const mail = String(a.email || '');
        const tach = mail.lastIndexOf('@');

        return {
            dong: a.dong,
            ten: tach > 0
                ? `${mail.slice(0, 1)}***${mail.slice(tach)}`
                : `Dòng ${a.dong}`,
            chu: lyDoDangNhap(a.ma_loi) ||
                trangThai[a.trang_thai] ||
                'Chưa rõ kết quả',
            trangThai: a.trang_thai
        };
    }

    function don() {
        vongDoc?.don();
        vongDoc = null;
        id = '';
        ds = [];
        tu = '';
        daChay = false;
        tim.value = '';
        cacDong.replaceChildren();
        trang.datLai();
    }

    function docLai(idMongDoi = '') {
        vongDoc?.don();

        if (!vong.song() || !coHang(m)) return;

        const vu = vong.con();
        vongDoc = vu;

        async function doc() {
            if (!vu.song()) return;

            try {
                const j = await goi(`${duongLoat}/trang-thai`);

                if (!vu.song()) return;

                if (j.module_id !== m.id ||
                    (idMongDoi && j.luot_id !== idMongDoi)) {
                    if (daChay) x.napTaiKhoan();

                    don();
                    cho.replaceChildren();
                    return;
                }

                const chay = j.trang_thai_luot === 'dang_chay';

                if (!idMongDoi && !chay && !daChay) {
                    cho.replaceChildren();
                    return;
                }

                if (id && id !== j.luot_id) {
                    tu = '';
                    tim.value = '';
                    trang.datLai();
                }

                id = j.luot_id;

                const t = j.tom_tat;

                if (!t) {
                    throw new Error('Không đọc được tiến độ đăng nhập.');
                }

                if (khoi.parentNode !== cho) cho.replaceChildren(khoi);

                loi.replaceChildren();
                tong.textContent = chay
                    ? 'Đang đăng nhập'
                    : 'Đã xử lý xong';

                const thoiGian = Number.isFinite(j.bat_dau_luc)
                    ? Math.max(0, Math.floor(
                        (j.ket_thuc_luc || Date.now() / 1000) -
                        j.bat_dau_luc
                    ))
                    : null;

                dem.textContent = [
                    `${t.tong} tài khoản`,
                    `${t.xong} thành công`,
                    `${t.loi} lỗi`,
                    `${t.bo_qua} bỏ qua`,
                    ...(thoiGian !== null
                        ? [`đã ${thoiGian} giây`]
                        : [])
                ].join(' · ');

                tienDo.hidden = !chay;
                dung.hidden = !chay;
                dong.hidden = chay;

                ds = Array.isArray(j.ket_qua)
                    ? j.ket_qua.map(docKetQua)
                    : [];

                veDong();

                if (chay) {
                    daChay = true;
                    vu.hen(doc, 1800);
                } else if (daChay) {
                    daChay = false;
                    x.napTaiKhoan();
                    toast('Đã nhận kết quả đăng nhập hàng loạt.');
                }
            } catch (e) {
                if (!vu.song()) return;

                if (mo404(e)) {
                    cho.replaceChildren();
                    don();
                    return;
                }

                if (khoi.parentNode !== cho) cho.replaceChildren(khoi);

                tienDo.hidden = true;
                dung.hidden = !id;
                dong.hidden = false;
                chiTiet.hidden = !ds.length;

                loi.replaceChildren(
                    baoLoi(e, () => docLai(idMongDoi))
                );
            }
        }

        doc();
    }

    vong.khiDon(don);
    return { docLai, don };
}

function veChiTiet(s, banDau, viec) {
    const { x, m, vong, noi, chan } = s;

    let t = banDau;
    let chiTiet = null;
    let lanDoc = 0;
    let phienBanGhi = 0;
    let lanKiemTra = 0;
    let viecDangChay = null;
    let dangSua = null;
    let dangGhi = false;
    let anDangNhap = false;
    let anTheoDoi = false;
    let anTamDung = false;
    let anWeb = false;
    let anTienDoWeb = false;
    let anLienKet = false;
    let anLamMoi = false;

    const dau = h('div', { class: 'ai-dau-chi-tiet' });
    const ten = h('strong', {}, tenTaiKhoan(t));
    const tinhTrang = phu('');

    const tacVu = h('div', {
        class: 'ai-cot',
        'aria-live': 'polite'
    });

    const thongTin = h('div', { class: 'ai-khoi-nho' });
    const hanMuc = h('div', { class: 'ai-khoi-nho' });
    const duong = h('div', { class: 'ai-cot' });
    const luongDung = h('div', { class: 'ai-cot' });

    const haiCot = h('div', {
        class: 'ai-hai-cot'
    }, thongTin, hanMuc);

    const menu = h('details', {},
        h('summary', {}, 'Việc khác')
    );

    const cacViec = h('div', { class: 'ai-danh-sach-viec' });
    const cacDong = new Map();

    const dangNhap = nut('Đăng nhập lại', () => batDangNhap(false));
    const theoDoi = nut('Xem tiến độ đăng nhập', () => batDangNhap(true));
    const tamDung = nut('Tạm dừng', doiTamDung);

    const xoa = nut(
        'Xoá tài khoản',
        xoaTaiKhoan,
        'ai-nguy-hiem'
    );

    dau.append(ten, tinhTrang, dangNhap, tamDung);
    cacViec.append(theoDoi, xoa);
    menu.append(cacViec);

    noi.append(dau, tacVu, haiCot, duong, luongDung, menu);

    /*
     * Kiểm tra cả bản ghi đang xem và bản mới nhất trong danh sách.
     * Không dùng mã nhóm thay cho mã nhà cung cấp.
     */
    function dungHangHienTai() {
        if (!vong.song() || !dungHang(m, t)) return false;

        const moi = x.ds?.find(a => a.id === t.id);
        return dungHang(m, moi);
    }

    function duocDangNhap() {
        if (!dungHangHienTai()) return false;

        const moi = x.ds?.find(a => a.id === t.id);

        return coTheDangNhap(m, t) &&
            coTheDangNhap(m, moi);
    }

    function capDau() {
        const tt = x.trangThai(t);

        ten.textContent = tenTaiKhoan(t);
        tinhTrang.textContent = chuTrangThai(tt);
        tinhTrang.classList.toggle('ai-loi-chu', Boolean(tt.can));

        const dung = t.trang_thai === 'tam_dung';

        tamDung.textContent = dung ? 'Bật lại' : 'Tạm dừng';
        tamDung.hidden = anTamDung || Boolean(t.bi_cam && dung);

        const choDangNhap = duocDangNhap();

        dangNhap.hidden = anDangNhap || !choDangNhap;
        theoDoi.hidden = anTheoDoi || !choDangNhap;

        khoaNut(dangNhap, dangGhi || Boolean(viecDangChay));
        khoaNut(theoDoi, dangGhi || Boolean(viecDangChay));
    }

    /*
     * Mọi lần nhận bản ghi mới đều đổi phiên bản.
     * Không dựa vào mốc giây vì có thể lưu hai lần trong cùng một giây.
     */
    function capBanGhi(moi) {
        if (!vong.song() || !moi || moi.id !== t.id) return;

        ++phienBanGhi;
        t = { ...t, ...moi };

        x.capTaiKhoan(t);
        capDau();
        capGiaTri();
    }

    async function doiTamDung() {
        if (dangGhi) return;

        const dung = t.trang_thai !== 'tam_dung';

        if (dung && !await xacNhan(
            'Tạm dừng tài khoản?',
            `Máy sẽ không dùng ${tenTaiKhoan(t)} cho các lượt mới.`,
            'Tạm dừng'
        )) return;

        if (!vong.song() || dangGhi) return;

        dangGhi = true;
        capDau();

        try {
            const j = await goi(
                duongTaiKhoan(t.id, 'tam-dung'),
                'POST',
                { tam_dung: dung }
            );

            if (!vong.song()) return;

            if (j?.tai_khoan?.id !== t.id) {
                throw new Error('Chưa đổi được trạng thái.');
            }

            huyViec();
            capBanGhi(j.tai_khoan);
            veDuong();

            if (chiTiet) veHanMuc(chiTiet);

            x.nap('duong');

            toast(dung
                ? 'Đã tạm dừng tài khoản.'
                : 'Đã bật lại tài khoản.');
        } catch (e) {
            if (!vong.song()) return;

            if (e?.ma === 404 && e?.code === 'khong_tim_thay') {
                x.boTaiKhoan(t.id);
                s.ra();
                toast('Tài khoản không còn trong danh sách.');
            } else if (mo404(e)) {
                anTamDung = true;
                tamDung.hidden = true;
            } else {
                toast(thongBaoLoi(e));
            }
        } finally {
            dangGhi = false;
            if (vong.song()) capDau();
        }
    }

    async function xoaTaiKhoan() {
        if (dangGhi) return;

        const dongY = await xacNhan(
            'Xoá tài khoản?',
            `Xoá ${tenTaiKhoan(t)} và gỡ phiên đã lưu. Không thể hoàn tác.`,
            'Xoá tài khoản'
        );

        if (!dongY || !vong.song() || dangGhi) return;

        dangGhi = true;
        capDau();

        try {
            const j = await goi(duongTaiKhoan(t.id), 'DELETE');

            if (!vong.song()) return;

            if (j?.da_xoa !== true) {
                throw new Error('Chưa xoá được tài khoản.');
            }

            ++phienBanGhi;
            huyViec();
            x.boTaiKhoan(t.id);
            s.ra();
            toast('Đã xoá tài khoản.');
        } catch (e) {
            if (!vong.song()) return;

            if (e?.ma === 404 && e?.code === 'khong_tim_thay') {
                ++phienBanGhi;
                huyViec();
                x.boTaiKhoan(t.id);
                s.ra();
                toast('Tài khoản không còn trong danh sách.');
            } else if (mo404(e)) {
                xoa.hidden = true;
            } else {
                toast(thongBaoLoi(e));
            }
        } finally {
            dangGhi = false;
            if (vong.song()) capDau();
        }
    }

    function huyViec() {
        ++lanKiemTra;
        viecDangChay?.don();
        viecDangChay = null;
        tacVu.replaceChildren();

        if (vong.song()) capDau();
    }

    /*
     * Vòng này chỉ điều khiển việc chờ ở trình duyệt.
     * Không báo đã dừng máy chủ nếu không có tuyến dừng.
     */
    function batViec(tenViec, loiDung) {
        huyViec();

        const vu = vong.con();
        viecDangChay = vu;
        capDau();

        const khoi = h('div', { class: 'ai-khoi-tien-do' });
        const tieuDe = h('strong', {}, tenViec);
        const noiDung = cot();
        const trangThai = phu('Đang chờ…');
        const thoiGian = phu('');

        const thanh = h('progress', {
            class: 'ai-tien-do',
            'aria-label': tenViec
        });

        const dung = nut('Dừng theo dõi', async () => {
            const dongY = await xacNhan(
                'Dừng theo dõi?',
                `${loiDung} Máy chủ có thể vẫn tiếp tục xử lý.`,
                'Dừng theo dõi'
            );

            if (!dongY || !vu.song()) return;

            huyViec();
            toast('Đã dừng theo dõi.');
        });

        const batDau = Date.now();
        let dangCho = false;
        let boHenDem = () => {};

        function dem() {
            if (!vu.song() || !dangCho) return;

            const giay = Math.floor((Date.now() - batDau) / 1000);
            thoiGian.textContent = `Đã ${giay} giây`;

            boHenDem = vu.hen(dem, 1000);
        }

        function choTiep(chu) {
            if (!vu.song()) return;

            trangThai.textContent = chu;
            thanh.hidden = false;
            thoiGian.hidden = false;

            if (!dangCho) {
                dangCho = true;
                boHenDem();
                dem();
            }
        }

        function dungDem() {
            dangCho = false;
            boHenDem();
            thanh.hidden = true;
            thoiGian.hidden = true;
        }

        function xong(
            chu,
            thanhCong = true,
            huongDan = '',
            capLai = true
        ) {
            if (!vu.song()) return;

            dungDem();
            vu.don();

            if (viecDangChay === vu) viecDangChay = null;

            const ketQua = h('div', {
                class: thanhCong ? 'ai-thanh-cong' : 'ai-loi-chu',
                role: 'status'
            }, chu);

            const dong = nut('Đóng kết quả', () => {
                if (khoi.parentNode === tacVu) {
                    tacVu.replaceChildren();
                }
            });

            khoi.replaceChildren(cum(ketQua, dong));

            if (huongDan && huongDan !== chu) {
                khoi.append(phu(huongDan));
            }

            capDau();

            if (capLai) x.napTaiKhoan();
        }

        function loi(e, thuLai) {
            if (!vu.song()) return;

            dungDem();
            trangThai.textContent = '';

            noiDung.replaceChildren(baoLoi(e, () => {
                if (!vu.song()) return;

                noiDung.replaceChildren();
                choTiep('Đang kiểm tra…');

                Promise.resolve()
                    .then(thuLai)
                    .catch(err => {
                        if (vu.song()) loi(err, thuLai);
                    });
            }));
        }

        khoi.append(
            cum(tieuDe, dung),
            trangThai,
            thanh,
            thoiGian,
            noiDung
        );

        tacVu.replaceChildren(khoi);
        choTiep('Đang chờ…');

        vu.khiDon(boHenDem);

        return {
            vu,
            khoi,
            trangThai,
            noiDung,
            choTiep,
            dungDem,
            xong,
            loi
        };
    }

    /*
     * Mã khong_tim_thay khi đăng nhập có hai nghĩa.
     * Phải đọc lại kho trước khi kết luận tài khoản đã bị xoá.
     *
     * Một lượt đọc chỉ có giá trị khi bản ghi chưa thay đổi.
     * Kiểm tra trước cả nhánh xoá, nhánh cập nhật và nhánh báo lỗi.
     */
    async function kiemTraThieuThongTin(a) {
        const { vu } = a;
        if (!vu.song() || viecDangChay !== vu) return;

        const id = t.id;
        const phienLucDoc = phienBanGhi;
        const lan = ++lanKiemTra;

        function conHieuLuc() {
            if (!vu.song() ||
                viecDangChay !== vu ||
                lan !== lanKiemTra ||
                t.id !== id) {
                return false;
            }

            if (phienBanGhi !== phienLucDoc) {
                /*
                 * Đã có bản mới hơn. Không ghi lại dữ liệu cũ,
                 * không xoá tài khoản và không mở đè ô đang sửa.
                 */
                huyViec();
                return false;
            }

            return true;
        }

        a.noiDung.replaceChildren();
        a.choTiep('Đang kiểm tra thông tin tài khoản…');

        try {
            const j = await goi(kho);

            if (!conHieuLuc()) return;

            if (!Array.isArray(j?.tai_khoan)) {
                throw new Error('Không đọc được danh sách tài khoản.');
            }

            const moi = j.tai_khoan.find(ban => ban.id === id);

            if (!moi) {
                ++phienBanGhi;
                x.boTaiKhoan(id);
                s.ra();
                toast('Tài khoản không còn trong danh sách.');
                return;
            }

            if (moi.loai === 'nhap') {
                a.xong(
                    'Tài khoản này không hỗ trợ đăng nhập theo cách đã chọn.',
                    false,
                    '',
                    false
                );
                return;
            }

            /*
             * Không tiếp tục lượt đăng nhập theo hãng cũ
             * nếu bản ghi mới không còn xác nhận hãng đó.
             */
            if (!dungHang(m, moi)) {
                a.xong(
                    'Thông tin nhà cung cấp đã thay đổi.',
                    false,
                    'Hãy kiểm tra lại tài khoản trước khi đăng nhập.',
                    false
                );

                capBanGhi(moi);
                veDuong();
                return;
            }

            capBanGhi(moi);

            if (!vu.song()) return;

            anDangNhap = false;

            const dungMatKhau = !moi.kieu_bi_mat ||
                moi.kieu_bi_mat === 'mat_khau';

            const thieuMatKhau = dungMatKhau &&
                !m.khong_can_mat_khau &&
                moi.co_mat_khau === false &&
                !moi.co_bi_mat;

            if (thieuMatKhau) {
                a.xong(
                    'Tài khoản chưa lưu mật khẩu.',
                    false,
                    'Hãy điền mật khẩu mới, lưu lại rồi đăng nhập.',
                    false
                );

                if (!dangSua && !dangGhi) moSua('mat-khau');
            } else if (!dungMatKhau && moi.co_bi_mat === false) {
                a.xong(
                    'Tài khoản còn thiếu thông tin đăng nhập.',
                    false,
                    'Hãy cập nhật thông tin rồi thử lại.',
                    false
                );

                if (!dangSua && !dangGhi) moSua('bi-mat');
            } else {
                a.xong(
                    'Không tìm thấy thông tin cần để đăng nhập.',
                    false,
                    'Tài khoản vẫn còn trong danh sách. Hãy kiểm tra cách đăng nhập.',
                    false
                );
            }

            capDau();
            x.nap('duong');
        } catch (e) {
            if (!conHieuLuc()) return;

            if (mo404(e)) {
                a.xong(
                    'Chưa kiểm tra được thông tin tài khoản.',
                    false,
                    '',
                    false
                );
                return;
            }

            a.loi(e, () => kiemTraThieuThongTin(a));
        }
    }

    function batDangNhap(chiTheoDoi, noiKem = false) {
        if (!duocDangNhap() || dangGhi || viecDangChay) return;

        /*
         * Giữ mã nhà cung cấp đã được xác nhận trên bản ghi.
         * Không lấy mã từ thẻ hãng để thay cho mã còn thiếu.
         */
        const moduleId = t.module_id;
        const taiKhoanId = t.id;

        const a = batViec(
            'Đăng nhập',
            `Dừng theo dõi đăng nhập của ${tenTaiKhoan(t)}.`
        );

        const { vu } = a;

        let lanDocTrangThai = 0;
        let dangGuiMa = false;
        let dangChoMa = false;
        let daGuiMa = false;
        let daNhanLenh = chiTheoDoi;
        let dungHen = () => {};
        let oMa = null;
        let vongMa = null;

        function conDungTaiKhoan() {
            if (!vu.song() || viecDangChay !== vu) return false;

            if (t.id !== taiKhoanId ||
                t.module_id !== moduleId ||
                !duocDangNhap()) {
                huyViec();
                return false;
            }

            return true;
        }

        function huyHenDoc() {
            dungHen();
            dungHen = () => {};
        }

        function henDoc(ms = 1500) {
            huyHenDoc();

            if (!vu.song() || dangGuiMa || dangChoMa) return;

            dungHen = vu.hen(docTrangThai, ms);
        }

        function dongNhapMa() {
            dangChoMa = false;
            dangGuiMa = false;

            if (oMa) oMa.value = '';

            oMa = null;
            vongMa?.don();
            vongMa = null;
        }

        function baoLoiDoc(e) {
            if (!conDungTaiKhoan()) return;

            ++lanDocTrangThai;
            huyHenDoc();
            dongNhapMa();

            a.loi(e, () => {
                if (!conDungTaiKhoan()) return;

                dongNhapMa();
                a.choTiep('Đang kiểm tra lượt đăng nhập…');

                return docTrangThai();
            });
        }

        function hienNhapMa(huongDan) {
            if (!conDungTaiKhoan()) return;

            a.dungDem();
            a.trangThai.textContent =
                huongDan || 'Hãy nhập mã xác minh.';

            if (dangChoMa && oMa?.isConnected) return;

            dongNhapMa();
            huyHenDoc();

            dangChoMa = true;

            const nhanh = vu.con();
            vongMa = nhanh;

            const ma = oNhap('Mã xác minh', {
                type: 'password',
                inputmode: 'numeric',
                autocomplete: 'one-time-code',
                maxlength: '8',
                pattern: '[0-9]{6,8}',
                spellcheck: 'false'
            });

            oMa = ma.o;

            const loi = h('div', {
                class: 'ai-loi-chu',
                role: 'alert'
            });

            const gui = nut('Gửi mã', async () => {
                if (dangGuiMa ||
                    !nhanh.song() ||
                    !conDungTaiKhoan()) return;

                if (!/^[0-9]{6,8}$/.test(ma.o.value.trim())) {
                    loi.textContent = 'Mã cần có từ 6 đến 8 chữ số.';
                    ma.o.focus();
                    return;
                }

                dangGuiMa = true;
                loi.textContent = '';

                const noiDung = {
                    module_id: moduleId,
                    ma: ma.o.value.trim()
                };

                ma.o.value = '';
                ma.o.disabled = true;

                try {
                    const j = await goi(
                        duongTaiKhoan(taiKhoanId, 'ma-2fa'),
                        'POST',
                        noiDung
                    );

                    if (!nhanh.song() || !conDungTaiKhoan()) return;

                    if (!j?.thanh_cong) {
                        if (j?.ma_loi === 'khong_cho_2fa') {
                            dongNhapMa();

                            a.noiDung.replaceChildren();
                            a.choTiep('Đang kiểm tra kết quả…');
                            henDoc(500);
                            return;
                        }

                        loi.textContent = j?.huong_dan ||
                            lyDoDangNhap(j?.ma_loi) ||
                            'Không gửi được mã.';

                        ma.o.disabled = false;
                        ma.o.focus();
                        return;
                    }

                    daGuiMa = true;
                    daNhanLenh = true;
                    ++lanDocTrangThai;

                    dongNhapMa();
                    a.noiDung.replaceChildren();
                    a.choTiep('Đã gửi mã. Đang đợi xác nhận…');

                    henDoc(1500);
                } catch (e) {
                    if (!nhanh.song() || !conDungTaiKhoan()) return;

                    if (e?.ma === 404 &&
                        e?.code === 'khong_tim_thay') {
                        dongNhapMa();
                        await kiemTraThieuThongTin(a);
                    } else if (mo404(e)) {
                        dongNhapMa();
                        huyViec();
                    } else {
                        daNhanLenh = true;
                        baoLoiDoc(e);
                    }
                } finally {
                    delete noiDung.ma;

                    if (nhanh.song()) {
                        dangGuiMa = false;
                        ma.o.disabled = false;
                    }
                }
            }, 'ai-chinh');

            function bamPhim(e) {
                if (e.key !== 'Enter') return;

                e.preventDefault();
                gui.click();
            }

            ma.o.addEventListener('keydown', bamPhim);

            a.noiDung.replaceChildren(
                ma.dong,
                loi,
                cum(gui)
            );

            nhanh.khiDon(() => {
                ma.o.removeEventListener('keydown', bamPhim);
                ma.o.value = '';
            });

            ma.o.focus();
        }

        function xuLy(j) {
            if (!conDungTaiKhoan()) return;

            if (j?.thanh_cong || j?.giai_doan === 'thanh_cong') {
                dongNhapMa();
                a.xong('Đã đăng nhập.', true, j.huong_dan);
                napChiTiet();
                return;
            }

            if (j?.cho_2fa || j?.giai_doan === 'cho_2fa') {
                hienNhapMa(j.huong_dan || j.buoc);
                return;
            }

            if (j?.giai_doan === 'dang_chay' ||
                j?.dang_co_luot ||
                j?.ma_loi === 'dang_chay') {
                a.choTiep(
                    j.buoc || j.huong_dan || 'Đang đăng nhập…'
                );
                henDoc();
                return;
            }

            if (j?.giai_doan === 'khong_co_luot') {
                if (!daNhanLenh) {
                    henDoc();
                    return;
                }

                a.xong(
                    'Không có lượt đăng nhập đang chạy.',
                    false
                );

                return;
            }

            const chu = j?.huong_dan ||
                lyDoDangNhap(j?.ma_loi) ||
                j?.buoc ||
                (j?.can_nguoi
                    ? 'Cần bạn xác minh.'
                    : 'Đăng nhập không thành công.');

            dongNhapMa();
            a.xong(chu, false);

            if (!dangSua && !dangGhi) {
                if (j?.ma_loi === 'sai_mat_khau') {
                    moSua('mat-khau');
                }

                if (j?.ma_loi === 'sai_khoa_2fa') {
                    moSua('otp');
                }
            }
        }

        async function docTrangThai() {
            if (!conDungTaiKhoan() || dangGuiMa || dangChoMa) return;

            const luot = ++lanDocTrangThai;

            huyHenDoc();

            try {
                const query = new URLSearchParams({
                    module_id: moduleId
                });

                const j = await goi(
                    `${duongTaiKhoan(taiKhoanId, 'dang-nhap-trang-thai')}?${query}`
                );

                if (!conDungTaiKhoan() ||
                    luot !== lanDocTrangThai ||
                    dangChoMa ||
                    dangGuiMa) return;

                if (j?.ok === false) {
                    if (!daNhanLenh) {
                        henDoc(2000);
                        return;
                    }

                    baoLoiDoc(new Error(
                        j.huong_dan ||
                        lyDoDangNhap(j.ma_loi) ||
                        'Không đọc được tiến độ đăng nhập.'
                    ));

                    return;
                }

                if (!j || j.ok !== true) {
                    throw new Error(
                        'Không đọc được tiến độ đăng nhập.'
                    );
                }

                if (!daNhanLenh &&
                    !j.dang_co_luot &&
                    !j.cho_2fa) {
                    henDoc();
                    return;
                }

                xuLy(j);
            } catch (e) {
                if (!conDungTaiKhoan() || luot !== lanDocTrangThai) return;

                if (!daNhanLenh) {
                    henDoc(2000);
                    return;
                }

                if (e?.ma === 404 && e?.code === 'khong_tim_thay') {
                    dongNhapMa();
                    await kiemTraThieuThongTin(a);
                    return;
                }

                if (mo404(e)) {
                    anTheoDoi = true;
                    huyViec();
                    return;
                }

                baoLoiDoc(e);
            }
        }

        async function batDau() {
            if (!conDungTaiKhoan()) return;

            if (chiTheoDoi) {
                await docTrangThai();
                return;
            }

            a.choTiep('Đang bắt đầu đăng nhập…');
            henDoc(1500);

            try {
                const j = await goi(
                    duongTaiKhoan(taiKhoanId, 'dang-nhap'),
                    'POST',
                    {
                        module_id: moduleId,
                        noi_kem: Boolean(noiKem),
                        kiem_tra_lai: true
                    }
                );

                if (!conDungTaiKhoan()) return;

                daNhanLenh = true;

                if (daGuiMa || dangGuiMa) return;

                ++lanDocTrangThai;
                huyHenDoc();

                if (dangChoMa) {
                    if (j?.thanh_cong) {
                        xuLy(j);
                    } else if (j?.cho_2fa) {
                        a.trangThai.textContent =
                            j.huong_dan || 'Hãy nhập mã xác minh.';
                    }

                    return;
                }

                xuLy(j);
            } catch (e) {
                if (!conDungTaiKhoan()) return;

                daNhanLenh = true;

                if (daGuiMa || dangGuiMa) return;

                ++lanDocTrangThai;
                huyHenDoc();
                dongNhapMa();

                if (e?.ma === 404 && e?.code === 'khong_tim_thay') {
                    await kiemTraThieuThongTin(a);
                    return;
                }

                if (mo404(e)) {
                    anDangNhap = true;
                    huyViec();
                    x.napTaiKhoan();
                    return;
                }

                baoLoiDoc(e);
            }
        }

        vu.khiDon(() => {
            ++lanDocTrangThai;
            huyHenDoc();
            dongNhapMa();
        });

        batDau().catch(e => {
            if (vu.song()) baoLoiDoc(e);
        });
    }

    function veThongTin() {
        cacDong.clear();

        thongTin.replaceChildren(h('h3', {
            class: 'ai-tieu-de-nho'
        }, 'Thông tin đăng nhập'));

        if (t.email_che && t.email_che !== '…') {
            thongTin.append(dongThongTin('Email', t.email_che));
        }

        if (t.dia_chi_che) {
            thongTin.append(dongThongTin('Địa chỉ', t.dia_chi_che));
        }

        if (t.loai_hien_thi) {
            thongTin.append(dongThongTin('Loại', t.loai_hien_thi));
        }

        if (!dungHang(m, t) && t.nhom) {
            thongTin.append(dongThongTin(
                'Nhóm',
                x.bang?.ten_nhom?.[t.nhom] || t.nhom
            ));
        }

        if (t.loai === 'nhap') {
            thongTin.append(dongThongTin('Gói', tenGoi(t.bac_goi)));

            if (t.nhan) {
                thongTin.append(
                    dongThongTin('Tên gợi nhớ', docNhan(t.nhan))
                );
            }

            if (Array.isArray(t.dung_cho) && t.dung_cho.length) {
                thongTin.append(dongThongTin(
                    'Dùng cho',
                    t.dung_cho.map(ma =>
                        tenDuong(x.bang, ma)
                    ).join(', ')
                ));
            }

            return;
        }

        function themDong(ma, nhan, lay, chuNut = 'Sửa') {
            const giaTri = h('span', {
                class: 'ai-gia-tri'
            }, lay());

            const sua = nut(chuNut, () => moSua(ma), 'ai-nut-nhe');

            const dong = h('div', { class: 'ai-dong-sua' },
                phu(nhan),
                giaTri,
                sua
            );

            sua.setAttribute(
                'aria-label',
                `${chuNut} ${nhan.toLocaleLowerCase('vi')}`
            );

            cacDong.set(ma, { dong, giaTri, lay, sua });
            thongTin.append(dong);
        }

        themDong('nhan', 'Tên gợi nhớ', () =>
            docNhan(t.nhan) || 'Chưa đặt'
        );

        if (t.kieu_bi_mat === 'mat_khau' || !t.kieu_bi_mat) {
            themDong(
                'mat-khau',
                'Mật khẩu',
                () => t.co_mat_khau ? 'Đã lưu' : 'Chưa lưu',
                'Đổi'
            );
        } else {
            themDong(
                'bi-mat',
                x.bang?.ten_kieu_bi_mat?.[t.kieu_bi_mat] ||
                    'Thông tin đăng nhập',
                () => t.co_bi_mat ? 'Đã lưu' : 'Chưa lưu',
                'Đổi'
            );
        }

        themDong(
            'otp',
            'Khoá OTP',
            () => t.co_totp ? 'Đã lưu' : 'Chưa lưu',
            'Đổi'
        );

        themDong('goi', 'Bậc gói', () => tenGoi(t.bac_goi));

        const key = `${t.nhom || ''}|${t.loai_tai_khoan || ''}`;
        const dich = x.bang?.dich_dung_theo_nhom_loai?.[key];

        if (Array.isArray(dich) && dich.length) {
            themDong('dung-cho', 'Dùng cho', () =>
                (t.dung_cho || []).map(ma =>
                    tenDuong(x.bang, ma)
                ).join(', ') || 'Chưa chọn'
            );
        } else if (Array.isArray(t.dung_cho) && t.dung_cho.length) {
            thongTin.append(dongThongTin(
                'Dùng cho',
                t.dung_cho.map(ma =>
                    tenDuong(x.bang, ma)
                ).join(', ')
            ));
        }
    }

    function capGiaTri() {
        for (const a of cacDong.values()) {
            const chu = a.lay();

            if (a.giaTri.textContent !== chu) {
                a.giaTri.textContent = chu;
            }
        }
    }

    async function moSua(ma) {
        const muc = cacDong.get(ma);

        if (!muc || !vong.song() || dangGhi) return;

        if (dangSua?.ma === ma) {
            dangSua.o?.focus();
            return;
        }

        dangSua?.dong(false);

        const vu = vong.con();
        const form = h('div', { class: 'ai-bieu-mau-sua' });

        const loi = h('div', {
            class: 'ai-loi-chu',
            role: 'alert'
        });

        let o = null;
        let layNoiDung;
        let dangLuu = false;

        function dong(traTieuDiem = true) {
            if (o?.type === 'password') o.value = '';

            vu.don();
            form.remove();
            muc.sua.hidden = false;

            if (dangSua?.ma === ma) dangSua = null;

            if (traTieuDiem && muc.sua.isConnected) {
                muc.sua.focus({ preventScroll: true });
            }
        }

        muc.sua.hidden = true;
        muc.dong.append(form);

        dangSua = { ma, dong, o };

        vu.khiDon(() => {
            if (o?.type === 'password') o.value = '';
        });

        if (ma === 'dung-cho') {
            form.append(dangCho());

            try {
                const mod = await import('./them-tai-khoan.js');

                if (!vu.song()) return;

                const dich = mod.chonDichDung(
                    x.bang,
                    t.nhom || '',
                    t.loai_tai_khoan || '',
                    t.dung_cho || []
                );

                form.replaceChildren(dich.dong);

                o = dich.dong.querySelector('input:not(:disabled)');

                layNoiDung = () => {
                    const them = dich.lay().filter(gt =>
                        !(t.dung_cho || []).includes(gt)
                    );

                    if (!them.length) {
                        throw new Error(
                            'Hãy chọn thêm ít nhất một đường dùng.'
                        );
                    }

                    // Gửi trọn danh sách: máy chủ mới thay cả danh sách khi sửa theo mã, gửi riêng mục thêm là mất mục cũ.
                    return { dung_cho: [...(t.dung_cho || []), ...them] };
                };

                if (!o) {
                    form.append(
                        phu('Đã chọn tất cả đường dùng hiện có.'),
                        cum(nut('Đóng', () => dong()))
                    );
                    return;
                }
            } catch (e) {
                if (!vu.song()) return;

                form.replaceChildren(
                    baoLoi(e, () => {
                        dong(false);
                        moSua(ma);
                    }),
                    cum(nut('Huỷ', () => dong()))
                );

                return;
            }
        } else {
            const thongSo = {
                nhan: ['Tên gợi nhớ', 'text', 120],
                'mat-khau': ['Mật khẩu mới', 'password', 256],
                'bi-mat': [
                    `${x.bang?.ten_kieu_bi_mat?.[t.kieu_bi_mat] || 'Bí mật'} mới`,
                    'password',
                    4096
                ],
                otp: ['Khoá OTP mới', 'password', 256],
                goi: ['Bậc gói', 'text', 64]
            };

            const cauHinh = thongSo[ma];

            if (!cauHinh) {
                dong();
                return;
            }

            const [nhan, type, max] = cauHinh;

            const truong = oNhap(nhan, {
                type,
                maxlength: String(max),
                autocomplete: type === 'password'
                    ? 'new-password'
                    : 'off',
                spellcheck: 'false',
                autocapitalize: 'off'
            });

            o = truong.o;

            if (ma === 'nhan') o.value = docNhan(t.nhan);

            if (ma === 'goi') {
                o.value = t.bac_goi === 'khong_biet'
                    ? ''
                    : t.bac_goi || '';
            }

            form.append(truong.dong);

            if (ma === 'otp') {
                form.append(phu(
                    'Nhập khoá tạo mã, không nhập mã xác minh dùng một lần.'
                ));
            }

            if (type === 'password') {
                form.append(phu(
                    'Chỉ nhập giá trị mới. Không hiện lại giá trị đã lưu.'
                ));
            }

            layNoiDung = () => {
                if (ma === 'nhan') return { nhan: o.value.trim() };

                if (ma === 'goi') {
                    return {
                        bac_goi: o.value.trim() || 'khong_biet'
                    };
                }

                if (!o.value.trim()) {
                    throw new Error('Hãy điền giá trị mới.');
                }

                if (ma === 'mat-khau') {
                    return { mat_khau: o.value };
                }

                if (ma === 'bi-mat') {
                    return {
                        kieu_bi_mat: t.kieu_bi_mat,
                        bi_mat: o.value
                    };
                }

                if (ma === 'otp') {
                    const khoa = o.value.trim()
                        .replace(/[\s-]/g, '')
                        .toUpperCase();

                    if (!/^[A-Z2-7]{16,128}={0,6}$/.test(khoa)) {
                        throw new Error(
                            'Khoá OTP chưa đúng. Hãy kiểm tra lại.'
                        );
                    }

                    return { totp_secret: khoa };
                }

                return {};
            };
        }

        if (!vu.song()) return;

        if (dangSua?.ma === ma) dangSua.o = o;

        async function luu(noiDung) {
            if (!vu.song() || dangLuu || dangGhi) return;

            dangLuu = true;
            dangGhi = true;
            loi.textContent = '';

            khoaNut(huy, true);
            khoaNut(nutLuu, true);
            if (xoaOtp) khoaNut(xoaOtp, true);

            capDau();

            /*
             * Tuyến lưu ghi nhãn rỗng nếu bỏ qua trường nhãn.
             * Luôn lấy nhãn của bản mới nhất tại lúc gửi.
             */
            const banMoiNhat = x.ds?.find(a => a.id === t.id);

            if (!banMoiNhat) {
                for (const maBiMat of [
                    'mat_khau',
                    'bi_mat',
                    'totp_secret'
                ]) {
                    delete noiDung[maBiMat];
                }

                dangLuu = false;
                dangGhi = false;
                dong(false);
                s.ra();
                toast('Tài khoản không còn trong danh sách.');
                return;
            }

            const gui = {
                id: t.id,
                nhan: docNhan(banMoiNhat.nhan),
                ...noiDung
            };

            try {
                const j = await goi(kho, 'POST', gui);

                if (!vu.song()) return;

                if (j?.tai_khoan?.id !== t.id) {
                    throw new Error('Không lưu được tài khoản.');
                }

                /*
                 * Đổi phiên bản trước khi báo thay đổi cho danh sách.
                 * Lượt kiểm tra bắt đầu trước lần lưu này sẽ bị bỏ.
                 */
                capBanGhi(j.tai_khoan);
                dong();

                toast('Đã lưu thay đổi.');
                x.nap('duong');

                if (ma === 'goi' || ma === 'dung-cho') {
                    napChiTiet();
                }
            } catch (e) {
                if (!vu.song()) return;

                if (e?.ma === 404 && e?.code === 'khong_tim_thay') {
                    ++phienBanGhi;
                    huyViec();
                    dong(false);
                    x.boTaiKhoan(t.id);
                    s.ra();
                    toast('Tài khoản không còn trong danh sách.');
                } else if (mo404(e)) {
                    dong();
                    x.napTaiKhoan();
                } else {
                    loi.textContent = thongBaoLoi(e);
                }
            } finally {
                delete gui.mat_khau;
                delete gui.bi_mat;
                delete gui.totp_secret;

                delete noiDung.mat_khau;
                delete noiDung.bi_mat;
                delete noiDung.totp_secret;

                dangLuu = false;
                dangGhi = false;

                if (vu.song()) {
                    khoaNut(huy, false);
                    khoaNut(nutLuu, false);
                    if (xoaOtp) khoaNut(xoaOtp, false);
                }

                if (vong.song()) capDau();
            }
        }

        const nutLuu = nut('Lưu', async () => {
            try {
                await luu(layNoiDung());
            } catch (e) {
                if (!vu.song()) return;

                loi.textContent = thongBaoLoi(e);
                o?.focus();
            }
        }, 'ai-chinh');

        const huy = nut('Huỷ', () => {
            if (!dangLuu) dong();
        });

        const viec = cum(nutLuu, huy);
        let xoaOtp = null;

        if (ma === 'otp' && t.co_totp) {
            xoaOtp = nut('Xoá khoá OTP', async () => {
                const dongY = await xacNhan(
                    'Xoá khoá OTP?',
                    `Xoá khoá tạo mã của ${tenTaiKhoan(t)}. Máy sẽ không dùng được khoá này nữa.`,
                    'Xoá khoá'
                );

                if (dongY && vu.song()) {
                    await luu({ totp_secret: '' });
                }
            }, 'ai-nguy-hiem');

            viec.append(xoaOtp);
        }

        form.append(loi, viec);

        function bamPhim(e) {
            if (e.key === 'Enter' && o?.type !== 'checkbox') {
                e.preventDefault();
                nutLuu.click();
            }
        }

        o?.addEventListener('keydown', bamPhim);

        vu.khiDon(() => {
            o?.removeEventListener('keydown', bamPhim);
        });

        o?.focus();
    }

    function veHanMuc(j, canhBao = '') {
        const hm = j.han_muc;

        hanMuc.hidden = false;

        hanMuc.replaceChildren(h('h3', {
            class: 'ai-tieu-de-nho'
        }, 'Hạn mức'));

        if (!hm || typeof hm !== 'object') {
            hanMuc.append(phu('Chưa biết hạn mức.'));
            return;
        }

        const cacMuc = Array.isArray(hm.muc)
            ? hm.muc.filter(muc =>
                muc && typeof muc === 'object'
            )
            : [];

        if (!cacMuc.length) {
            hanMuc.append(phu('Chưa biết hạn mức.'));
        }

        const dsMuc = h('div', { class: 'ai-ds-han-muc' });

        for (const muc of cacMuc) {
            const o = h('div', { class: 'ai-cua-so-han-muc' });

            const ten = muc.ten_duong ||
                tenDuong(x.bang, muc.duong) ||
                '';

            if (ten) o.append(h('strong', {}, ten));

            const daCo = new Set([
                'duong',
                'ten_duong',
                'luc_do',
                'reset_luc',
                'cu'
            ]);

            const cacSo = Object.entries(muc).filter(([ma, gt]) =>
                !daCo.has(ma) &&
                typeof gt === 'number' &&
                Number.isFinite(gt) &&
                !/(?:khoa|token|cookie|secret|pass|email|id|ma_loi)/i.test(ma)
            );

            for (const [ma, gt] of cacSo) {
                const nhan = ma.replace(/_/g, ' ');

                o.append(dongThongTin(
                    nhan,
                    gt.toLocaleString('vi-VN')
                ));
            }

            if (Number.isFinite(muc.reset_luc) && muc.reset_luc > 0) {
                o.append(dongThongTin(
                    'Hồi lúc',
                    thoiDiem(muc.reset_luc)
                ));
            }

            if (Number.isFinite(muc.luc_do) && muc.luc_do > 0) {
                o.append(dongThongTin(
                    'Đo lúc',
                    thoiDiem(muc.luc_do)
                ));
            }

            if (muc.cu) o.append(phu('Số đo đã cũ.'));

            if (!cacSo.length && !muc.reset_luc && !muc.luc_do) {
                o.append(phu('Chưa có số đo rõ ràng.'));
            }

            dsMuc.append(o);
        }

        if (dsMuc.childElementCount) hanMuc.append(dsMuc);

        if (hm.cap_nhat_luc > 0) {
            hanMuc.append(dongThongTin(
                'Cập nhật',
                thoiDiem(hm.cap_nhat_luc)
            ));
        }

        if (hm.hoi_duoc &&
            !anLamMoi &&
            t.trang_thai !== 'tam_dung') {
            const bao = h('div', {
                class: 'ai-loi-chu',
                role: 'alert'
            });

            const lamMoi = nut('Làm mới hạn mức', async () => {
                const lan = ++lanDoc;
                lamMoi.textContent = 'Đang hỏi…';
                bao.textContent = '';

                try {
                    const kq = await goi(
                        duongTaiKhoan(t.id, 'chi-tiet/lam-moi'),
                        'POST'
                    );

                    if (!vong.song() || lan !== lanDoc) return;

                    if (kq?.chi_tiet?.id !== t.id) {
                        throw new Error('Không có kết quả hạn mức.');
                    }

                    chiTiet = kq.chi_tiet;
                    veHanMuc(chiTiet, kq.canh_bao || '');
                    veLuongDung(chiTiet);
                    veDuong();

                    toast('Đã nhận số đo hạn mức.');
                } catch (e) {
                    if (!vong.song() || lan !== lanDoc) return;

                    if (mo404(e)) {
                        anLamMoi = true;
                        lamMoi.hidden = true;
                    } else {
                        bao.textContent = thongBaoLoi(e);
                    }
                } finally {
                    lamMoi.textContent = 'Làm mới hạn mức';
                }
            });

            hanMuc.append(cum(lamMoi), bao);
        }

        if (canhBao) {
            hanMuc.append(h('div', {
                class: 'ai-canh-bao'
            }, canhBao));
        }

        if (Array.isArray(j.dung_chung)) {
            for (const muc of j.dung_chung) {
                if (!muc || muc.ap_dung === false) continue;

                const chu = muc.ap_dung === true
                    ? `Dùng chung với ${tenDuong(x.bang, muc.voi)}.`
                    : `Có thể dùng chung với ${tenDuong(x.bang, muc.voi)}.`;

                hanMuc.append(phu(
                    [chu, muc.ghi_chu].filter(Boolean).join(' ')
                ));
            }
        }
    }

    function veLuongDung(j) {
        const dung = j.dung;

        luongDung.replaceChildren();

        if (!dung) return;

        luongDung.append(h('h3', {
            class: 'ai-tieu-de-nho'
        }, 'Lượng dùng'));

        if (Number.isFinite(dung.hom_nay)) {
            luongDung.append(dongThongTin(
                'Hôm nay',
                `${dung.hom_nay.toLocaleString('vi-VN')} lượt`
            ));
        }

        if (Number.isFinite(dung['7_ngay'])) {
            luongDung.append(dongThongTin(
                'Bảy ngày',
                `${dung['7_ngay'].toLocaleString('vi-VN')} lượt`
            ));
        }

        if (dung.lan_dung_cuoi > 0) {
            luongDung.append(dongThongTin(
                'Lần dùng cuối',
                thoiDiem(dung.lan_dung_cuoi)
            ));
        }

        if (j.dang_nhap?.luc > 0) {
            luongDung.append(dongThongTin(
                'Lần đăng nhập cuối',
                thoiDiem(j.dang_nhap.luc)
            ));
        }

        if (Array.isArray(dung.theo_ngay) && dung.theo_ngay.length) {
            const ngay = h('details', {},
                h('summary', {}, 'Lượt dùng từng ngày')
            );

            for (const d of dung.theo_ngay) {
                if (typeof d?.ngay !== 'string' ||
                    !Number.isFinite(d.so_luot)) continue;

                ngay.append(dongThongTin(
                    d.ngay,
                    `${d.so_luot.toLocaleString('vi-VN')} lượt`
                ));
            }

            luongDung.append(ngay);
        }
    }

    async function napChiTiet() {
        if (t.loai === 'nhap' || !vong.song()) return;

        const lan = ++lanDoc;

        if (!chiTiet) {
            hanMuc.hidden = false;
            hanMuc.replaceChildren(dangCho());
        }

        try {
            const j = await goi(duongTaiKhoan(t.id, 'chi-tiet'));

            if (!vong.song() || lan !== lanDoc) return;

            if (j?.id !== t.id) {
                throw new Error('Không đọc được chi tiết tài khoản.');
            }

            chiTiet = j;

            veHanMuc(j);
            veLuongDung(j);
            veDuong();
        } catch (e) {
            if (!vong.song() || lan !== lanDoc) return;

            if (mo404(e)) {
                hanMuc.hidden = true;
                luongDung.replaceChildren();
            } else {
                hanMuc.hidden = false;
                hanMuc.replaceChildren(baoLoi(e, napChiTiet));
            }
        }
    }

    function veDuong() {
        if (!vong.song() || t.loai === 'nhap') return;

        const ds = x.layDuong(t.id);
        const duLieu = ds.length ? ds : chiTiet?.duong || [];

        duong.replaceChildren();

        if (x.loi.has('duong')) {
            duong.append(baoLoi(
                x.loi.get('duong'),
                () => x.nap('duong')
            ));
        }

        if (!Array.isArray(duLieu) || !duLieu.length) return;

        duong.append(h('h3', {
            class: 'ai-tieu-de-nho'
        }, 'Đường dùng'));

        const daDung = t.trang_thai === 'tam_dung';
        const daXacDinhHang = dungHangHienTai();
        const dsDuong = h('div', { class: 'ai-ds-duong' });

        for (const d of duLieu) {
            if (!d || typeof d.dich !== 'string') continue;

            const nhan = d.ten || tenDuong(x.bang, d.dich);
            const tt = tenTrangThaiDuong(x.bang, d.trang_thai);
            const moc = thoiDiem(d.moc_hoi_lai);

            const thongTin = cot(
                h('strong', {}, nhan),
                phu(moc ? `${tt} · hồi lúc ${moc}` : tt)
            );

            const dong = h('div', {
                class: 'ai-dong-duong'
            }, thongTin);

            const cacNut = cum();

            if (daXacDinhHang && d.dan_phien === true) {
                if (!daDung && !t.bi_cam && !anWeb) {
                    cacNut.append(nut(
                        'Mở phiên web',
                        () => moPhienWeb(false)
                    ));
                }

                if (!daDung && !t.bi_cam && !anTienDoWeb) {
                    cacNut.append(nut(
                        'Xem tiến độ',
                        () => moPhienWeb(true)
                    ));
                }

                if (d.trang_thai !== 'chua_co_phien') {
                    cacNut.append(nut(
                        'Gỡ phiên',
                        goPhien,
                        'ai-nguy-hiem'
                    ));
                }
            }

            if (daXacDinhHang &&
                !daDung &&
                !t.bi_cam &&
                !anLienKet &&
                d.bang_ma === true) {
                const canThuLai = [
                    'can_xac_minh_dien_thoai',
                    'can_dang_nhap_lai',
                    'chua_lien_ket'
                ].includes(d.trang_thai);

                cacNut.append(nut(
                    canThuLai ? 'Liên kết lại' : 'Liên kết bằng mã',
                    () => lienKet(d, canThuLai)
                ));
            }

            if (!daDung &&
                d.noi_kem === true &&
                duocDangNhap()) {
                cacNut.append(nut(
                    'Đăng nhập và nối thêm',
                    () => batDangNhap(false, true)
                ));
            }

            if (cacNut.childElementCount) dong.append(cacNut);

            dsDuong.append(dong);
        }

        duong.append(dsDuong);
    }

    async function goPhien() {
        if (dangGhi || !dungHangHienTai()) return;

        const dongY = await xacNhan(
            'Gỡ phiên web?',
            `Gỡ phiên web của ${tenTaiKhoan(t)}. Tài khoản vẫn được giữ nhưng không thể lấy lại phiên cũ.`,
            'Gỡ phiên'
        );

        if (!dongY || !dungHangHienTai() || dangGhi) return;

        dangGhi = true;
        capDau();

        try {
            const j = await goi(
                duongTaiKhoan(t.id, 'phien-web'),
                'DELETE'
            );

            if (!vong.song()) return;

            if (j?.ok !== true) {
                throw new Error('Không gỡ được phiên.');
            }

            huyViec();
            toast('Đã gỡ phiên web.');

            x.napTaiKhoan();
            napChiTiet();
        } catch (e) {
            if (!vong.song()) return;

            if (mo404(e)) {
                x.nap('duong');
            } else {
                toast(thongBaoLoi(e));
            }
        } finally {
            dangGhi = false;

            if (vong.song()) capDau();
        }
    }

    /*
     * Phân biệt lỗi gửi lệnh mở với lỗi đọc tiến độ.
     * Không gửi lại lệnh khi chưa biết lượt trước đã được nhận hay chưa.
     */
    function moPhienWeb(chiTheoDoi) {
        if (!dungHangHienTai() ||
            dangGhi ||
            t.bi_cam ||
            t.trang_thai === 'tam_dung') return;

        const a = batViec(
            'Phiên web',
            `Dừng theo dõi phiên web của ${tenTaiKhoan(t)}.`
        );

        const { vu } = a;
        const duongMo = duongTaiKhoan(t.id, 'phien-web/mo');

        let lan = 0;
        let dangGui = false;
        let daNhan = chiTheoDoi;
        let chuaRo = false;
        let huyHen = () => {};

        function conDungHang() {
            if (!vu.song() || viecDangChay !== vu) return false;

            if (!dungHangHienTai() ||
                t.bi_cam ||
                t.trang_thai === 'tam_dung') {
                huyViec();
                return false;
            }

            return true;
        }

        function henDoc(ms = 1800) {
            huyHen();

            if (!vu.song()) return;

            huyHen = vu.hen(doc, ms);
        }

        function anTinhNang(laLenhMo) {
            if (!vu.song()) return;

            if (laLenhMo) anWeb = true;
            else anTienDoWeb = true;

            huyViec();
            veDuong();
        }

        function moiMoLai() {
            if (!conDungHang()) return;

            a.dungDem();
            a.trangThai.textContent =
                'Máy chủ không có lượt mở phiên đang chạy.';

            const moLai = nut('Mở phiên web', async () => {
                if (!conDungHang() || dangGui) return;

                a.noiDung.replaceChildren();
                chuaRo = false;
                daNhan = false;

                await batDau();
            }, 'ai-chinh');

            a.noiDung.replaceChildren(
                phu('Bạn có thể gửi lại yêu cầu mở phiên.'),
                cum(moLai)
            );
        }

        async function doc() {
            if (!conDungHang() || dangGui) return;

            huyHen();

            const luot = ++lan;

            try {
                const j = await goi(duongMo);

                if (!conDungHang() || luot !== lan) return;

                if (j?.giai_doan === 'dang_chay') {
                    daNhan = true;
                    chuaRo = false;

                    a.choTiep(
                        j.huong_dan || 'Đang mở phiên web…'
                    );

                    henDoc();
                    return;
                }

                if (j?.giai_doan === 'thanh_cong') {
                    const chu = chuaRo
                        ? 'Lượt mở phiên gần nhất đã hoàn thành.'
                        : 'Đã xử lý phiên web.';

                    a.xong(chu, true, j.huong_dan);

                    napChiTiet();
                    return;
                }

                if (j?.giai_doan === 'khong_co_luot') {
                    if (chuaRo && !chiTheoDoi) {
                        moiMoLai();
                        return;
                    }

                    a.xong(
                        j.huong_dan || 'Không có lượt mở phiên web.',
                        false,
                        '',
                        false
                    );

                    return;
                }

                if (j?.giai_doan === 'loi') {
                    a.xong(
                        j.huong_dan || 'Không mở được phiên web.',
                        false
                    );

                    return;
                }

                throw new Error('Không đọc được tiến độ mở phiên web.');
            } catch (e) {
                if (!conDungHang() || luot !== lan) return;

                if (mo404(e)) {
                    anTinhNang(false);
                    return;
                }

                a.loi(e, doc);
            }
        }

        async function batDau() {
            if (!conDungHang() || dangGui) return;

            if (chiTheoDoi || daNhan || chuaRo) {
                await doc();
                return;
            }

            huyHen();

            const luot = ++lan;
            dangGui = true;

            a.noiDung.replaceChildren();
            a.choTiep('Đang gửi yêu cầu mở phiên web…');

            try {
                const j = await goi(duongMo, 'POST');

                if (!conDungHang() || luot !== lan) return;

                if (j?.ok !== true) {
                    chuaRo = true;

                    throw new Error(
                        'Chưa rõ máy chủ đã nhận yêu cầu hay chưa.'
                    );
                }

                daNhan = true;
                chuaRo = false;

                a.choTiep(
                    'Máy đã nhận yêu cầu. Đang chờ mở phiên…'
                );

                henDoc(1000);
            } catch (e) {
                if (!conDungHang() || luot !== lan) return;

                if (mo404(e)) {
                    anTinhNang(true);
                    return;
                }

                const chuaTaoLuot =
                    e?.ma === 503 ||
                    e?.ma === 400 ||
                    e?.ma === 403 ||
                    (e?.ma === 409 && e?.code === 'tam_dung');

                if (chuaTaoLuot) {
                    daNhan = false;
                    chuaRo = false;

                    a.loi(e, batDau);
                    return;
                }

                if (e?.ma === 409 && e?.code === 'dang_chay') {
                    daNhan = true;
                    chuaRo = false;

                    a.choTiep(
                        'Đã có lượt mở phiên. Đang xem tiến độ…'
                    );

                    henDoc(300);
                    return;
                }

                chuaRo = true;
                daNhan = false;

                a.loi(e, doc);
            } finally {
                dangGui = false;
            }
        }

        vu.khiDon(() => {
            ++lan;
            huyHen();
        });

        batDau().catch(e => {
            if (vu.song()) a.loi(e, doc);
        });
    }

    function lienKet(d, thuLai) {
        if (!dungHangHienTai() ||
            dangGhi ||
            t.bi_cam ||
            t.trang_thai === 'tam_dung' ||
            d.bang_ma !== true) return;

        const a = batViec(
            'Liên kết đường dùng',
            `Dừng theo dõi liên kết của ${tenTaiKhoan(t)}.`
        );

        const { vu } = a;

        let ma = '';
        let diaChi = '';
        let hetLuc = 0;
        let daDuyet = false;
        let dangKiemTra = false;
        let huyHen = () => {};

        const hienMa = h('strong', { class: 'ai-ma' });

        vu.khiDon(() => {
            huyHen();
            ma = '';
            diaChi = '';
            hienMa.textContent = '';
        });

        function conDungHang() {
            if (!vu.song() || viecDangChay !== vu) return false;

            if (!dungHangHienTai() ||
                t.bi_cam ||
                t.trang_thai === 'tam_dung') {
                huyViec();
                return false;
            }

            return true;
        }

        function hetHan() {
            return hetLuc > 0 && Date.now() / 1000 >= hetLuc;
        }

        function baoHetHan() {
            if (!vu.song()) return;

            a.xong(
                'Mã liên kết đã hết hạn. Hãy lấy mã mới.',
                false,
                '',
                false
            );
        }

        async function kiemTra() {
            if (!conDungHang() || dangKiemTra) return;

            if (hetHan()) {
                baoHetHan();
                return;
            }

            dangKiemTra = true;

            try {
                const j = await goi(
                    duongTaiKhoan(
                        t.id,
                        'lien-ket-codex/hoan-tat'
                    ),
                    'POST',
                    {}
                );

                if (!conDungHang()) return;

                if (j?.thanh_cong) {
                    a.xong('Đã liên kết đường dùng.');
                    napChiTiet();
                } else if (j?.dang_cho) {
                    a.choTiep(
                        j.huong_dan || 'Đang chờ duyệt mã…'
                    );

                    huyHen();
                    huyHen = vu.hen(kiemTra, 2500);
                } else {
                    a.xong(
                        j?.huong_dan ||
                            'Không hoàn tất được liên kết.',
                        false
                    );
                }
            } catch (e) {
                if (!conDungHang()) return;

                if (mo404(e)) {
                    anLienKet = true;
                    huyViec();
                    veDuong();
                    return;
                }

                a.dungDem();
                a.trangThai.textContent = thongBaoLoi(e);

                const thu = nut('Thử lại', () => {
                    thu.remove();
                    a.choTiep('Đang kiểm tra liên kết…');
                    return kiemTra();
                });

                a.noiDung.append(thu);
            } finally {
                dangKiemTra = false;
            }
        }

        async function batDau() {
            if (!conDungHang()) return;

            try {
                const j = await goi(
                    duongTaiKhoan(
                        t.id,
                        thuLai ? 'thu-lai-codex' : 'lien-ket-codex'
                    ),
                    'POST'
                );

                if (!conDungHang()) return;

                let url;

                try {
                    url = new URL(j.auth_url);
                } catch {
                    throw new Error(
                        'Địa chỉ duyệt mã không hợp lệ.'
                    );
                }

                if (url.protocol !== 'https:' ||
                    url.username ||
                    url.password ||
                    !window.Khung.lienKetAnToan(j.auth_url)) {
                    throw new Error(
                        'Địa chỉ duyệt mã không an toàn.'
                    );
                }

                ma = typeof j.ma_thiet_bi === 'string'
                    ? j.ma_thiet_bi
                    : '';

                if (!ma) {
                    throw new Error('Không nhận được mã liên kết.');
                }

                diaChi = url.href;
                hetLuc = j.het_luc;

                if (!Number.isFinite(hetLuc) || hetHan()) {
                    baoHetHan();
                    return;
                }

                hienMa.textContent = ma;
                a.dungDem();

                a.trangThai.textContent =
                    `Nhập mã trên trang duyệt của ${d.lien_ket || d.ten || tenHang(m)}.`;

                const chep = nut('Chép', async () => {
                    if (!ma || !conDungHang()) return;

                    if (hetHan()) {
                        baoHetHan();
                        return;
                    }

                    try {
                        await navigator.clipboard.writeText(ma);

                        if (vu.song()) toast('Đã chép mã.');
                    } catch {
                        if (vu.song()) {
                            toast('Hãy chọn mã rồi chép bằng tay.');
                        }
                    }
                });

                const mo = nut('Mở trang duyệt', () => {
                    if (!diaChi || !conDungHang()) return;

                    if (hetHan()) {
                        baoHetHan();
                        return;
                    }

                    window.open(
                        diaChi,
                        '_blank',
                        'noopener,noreferrer'
                    );
                }, 'ai-chinh');

                const daNhap = nut('Tôi đã duyệt mã', () => {
                    if (!conDungHang() || daDuyet) return;

                    if (hetHan()) {
                        baoHetHan();
                        return;
                    }

                    daDuyet = true;
                    daNhap.hidden = true;

                    a.choTiep('Đang kiểm tra liên kết…');

                    return kiemTra();
                });

                a.noiDung.replaceChildren(
                    h('div', { class: 'ai-ma-lien-ket' },
                        cum(hienMa, chep),
                        phu(`Trang duyệt: ${url.hostname}`),
                        phu(`Mã hết hạn lúc ${thoiDiem(hetLuc)}.`),
                        cum(mo, daNhap)
                    )
                );

                function henHetHan() {
                    if (!vu.song()) return;

                    if (hetHan()) {
                        baoHetHan();
                        return;
                    }

                    const cho = Math.max(
                        0,
                        hetLuc * 1000 - Date.now()
                    );

                    vu.hen(
                        henHetHan,
                        Math.min(cho + 100, 2147483647)
                    );
                }

                henHetHan();
            } catch (e) {
                if (!conDungHang()) return;

                if (mo404(e)) {
                    anLienKet = true;
                    huyViec();
                    veDuong();
                } else {
                    a.xong(
                        thongBaoLoi(e),
                        false,
                        '',
                        false
                    );
                }
            }
        }

        batDau().catch(e => {
            if (vu.song()) {
                a.xong(thongBaoLoi(e), false, '', false);
            }
        });
    }

    capDau();
    veThongTin();
    veDuong();

    if (t.loai === 'nhap') {
        hanMuc.hidden = true;
        veLuongDung(t);
    } else {
        napChiTiet();
    }

    x.theo(vong, (phan, idDoi) => {
        if (!vong.song()) return;

        if (phan === 'duong') {
            capDau();
            veDuong();
        } else if (phan === 'ds' && Array.isArray(x.ds)) {
            /*
             * Không làm mất hiệu lực lượt đọc của tài khoản này
             * khi người dùng chỉ sửa một tài khoản khác.
             */
            if (idDoi !== undefined && idDoi !== t.id) return;

            const moi = x.ds.find(a => a.id === t.id);

            if (!moi) {
                ++phienBanGhi;
                huyViec();
                s.ra();
                return;
            }

            const doiHang = moi.module_id !== t.module_id;

            const doiKieu = moi.kieu_bi_mat !== t.kieu_bi_mat ||
                moi.loai !== t.loai ||
                moi.nhom !== t.nhom ||
                moi.loai_tai_khoan !== t.loai_tai_khoan ||
                doiHang;

            /*
             * Danh sách tải lại cũng có thể mang bản ghi mới hơn.
             * Đổi phiên bản trước khi thay bản ghi đang xem.
             */
            if (moi !== t) ++phienBanGhi;

            t = moi;

            /*
             * Hãng thay đổi hoặc tài khoản không còn dùng được:
             * bỏ kết quả về muộn của lượt trước.
             */
            if (viecDangChay &&
                (doiHang ||
                    !dungHang(m, t) ||
                    t.loai === 'nhap' ||
                    t.bi_cam ||
                    t.trang_thai === 'tam_dung')) {
                huyViec();
            }

            capDau();

            if (doiKieu && !dangSua) {
                veThongTin();
            } else {
                capGiaTri();
            }

            if (doiHang || !dungHang(m, t)) {
                veDuong();
            }
        } else if (phan === 'bang') {
            if (!dangSua) veThongTin();
            else capGiaTri();

            veDuong();

            if (chiTiet) veHanMuc(chiTiet);
        }
    });

    if (t.loai !== 'nhap' && coHang(m)) {
        if (viec === 'mat-khau') {
            moSua('mat-khau');
        } else if (viec === 'otp') {
            moSua('otp');
        } else if (viec === 'nhap-ma' && duocDangNhap()) {
            batDangNhap(true);
        } else if (viec === 'dang-nhap' && duocDangNhap()) {
            batDangNhap(false);
        } else if (viec === 'lien-ket' && dungHangHienTai()) {
            const d = x.layDuong(t.id).find(a =>
                a.bang_ma === true &&
                [
                    'can_xac_minh_dien_thoai',
                    'can_dang_nhap_lai',
                    'chua_lien_ket'
                ].includes(a.trang_thai)
            );

            if (d && !t.bi_cam && t.trang_thai !== 'tam_dung') {
                lienKet(d, true);
            }
        }
    }

    vong.khiDon(() => {
        ++lanDoc;
        ++lanKiemTra;
        ++phienBanGhi;

        viecDangChay?.don();
        dangSua?.dong(false);

        viecDangChay = null;
        dangSua = null;
        chiTiet = null;

        cacDong.clear();
        chan.replaceChildren();

        for (const o of noi.querySelectorAll(
            'input[type="password"], textarea'
        )) {
            o.value = '';
        }
    });
}
