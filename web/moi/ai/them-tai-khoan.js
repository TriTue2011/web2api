import {
    h, goi, kho, gocTaiKhoan, tenHang, tenTaiKhoan, tenDuong,
    nut, khoaNut, oNhap, oChon, oTich, oTim, khopTim, cum, phu,
    capDanhSach, taoPhanTrang, dangCho, baoLoi, mo404,
    toast, hoi, thongBaoLoi
} from './chung.js';

/* Giữ đường nhập cũ cho các tệp đang dùng hàm này. */
export { docNhan } from './chung.js';

export function chonDichDung(bang, nhom, loai, daCo = []) {
    const key = `${nhom}|${loai}`;
    const ds = bang?.dich_dung_theo_nhom_loai?.[key];
    const dong = h('div', { class: 'ai-cot' });
    const cacO = new Map();

    if (!Array.isArray(ds) || !ds.length) {
        dong.hidden = true;
        return { dong, lay: () => [] };
    }

    dong.append(h('strong', {}, 'Dùng cho'));

    for (const ma of [...new Set(ds)]) {
        if (typeof ma !== 'string' || !ma) continue;
        const co = daCo.includes(ma);
        const tich = oTich(tenDuong(bang, ma), co);
        if (co) {
            tich.o.disabled = true;
            tich.o.setAttribute('data-khoa', '');
        }
        cacO.set(ma, tich.o);
        dong.append(tich.dong);
    }

    if (daCo.length) {
        dong.append(phu('Có thể thêm đường dùng. Các đường đã lưu vẫn được giữ.'));
    }

    function lay() {
        return [...cacO].filter(([, o]) => o.checked).map(([ma]) => ma);
    }

    return { dong, lay };
}

function tenKieu(bang, ma) {
    const ten = {
        mat_khau: 'Mật khẩu',
        khoa_api: 'Khoá API',
        token: 'Mã truy cập',
        cookie: 'Chuỗi phiên'
    };
    return bang?.ten_kieu_bi_mat?.[ma] || ten[ma] || ma;
}

function cacKieu(bang) {
    const hopLe = new Set(['mat_khau', 'khoa_api', 'token', 'cookie']);
    if (!Array.isArray(bang?.kieu_bi_mat)) return [];
    return [...new Set(bang.kieu_bi_mat)].filter(ma => hopLe.has(ma));
}

function nhomCuaHang(x, m) {
    const nhom = new Set(
        x.taiKhoan(m).map(t => t.nhom).filter(ma => typeof ma === 'string' && ma)
    );
    if (nhom.size === 1) return [...nhom][0];
    if (Array.isArray(x.bang?.nhom) && x.bang.nhom.includes(m.id)) {
        return m.id;
    }
    return '';
}

function emailHopLe(email) {
    return email.length <= 254 &&
        /^[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}$/.test(email);
}

function kiemTraKhoaOtp(chu) {
    const khoa = chu.trim().replace(/[\s-]/g, '').toUpperCase();
    if (!khoa) return '';
    if (!/^[A-Z2-7]{16,128}={0,6}$/.test(khoa)) {
        throw new Error('Hãy nhập khoá tạo mã OTP, không nhập mã dùng một lần.');
    }
    return khoa;
}

export function veThemTaiKhoan(s) {
    const { x, vong, noi, chan } = s;
    const thanh = h('div', { class: 'ai-cum' });
    const cho = h('div', { class: 'ai-them-tai-khoan' });
    const loiBang = h('div', { class: 'ai-cot' });
    let nhanh = null;
    let dangMo = '';
    let dangGui = false;

    const mot = nut('Một tài khoản', () => mo('mot'), 'ai-nut-loc');
    const nhieu = nut('Dán nhiều dòng', () => mo('nhieu'), 'ai-nut-loc');
    thanh.append(mot, nhieu);
    noi.append(thanh, loiBang, cho);

    function khoaGui(khoa) {
        dangGui = khoa;
        khoaNut(mot, khoa);
        khoaNut(nhieu, khoa);
    }

    function mo(ma, batBuoc = false) {
        if (!vong.song() || dangGui || (!batBuoc && ma === dangMo)) return;
        nhanh?.don();
        nhanh = vong.con();
        dangMo = ma;
        mot.setAttribute('aria-pressed', String(ma === 'mot'));
        nhieu.setAttribute('aria-pressed', String(ma === 'nhieu'));

        chan.replaceChildren();
        cho.replaceChildren();

        const ctx = {
            ...s,
            vong: nhanh,
            noi: cho,
            khoaGui,
            anDangNhieu() {
                if (!vong.song()) return;
                nhieu.hidden = true;
                thanh.hidden = true;
                khoaGui(false);
                mo('mot', true);
            }
        };

        if (ma === 'mot') veMot(ctx);
        else veNhieu(ctx);
    }

    function capBang() {
        if (!vong.song()) return;
        loiBang.replaceChildren();
        const e = x.loi.get('bang');
        if (e) {
            loiBang.append(baoLoi(e, () => x.nap('bang')));
        } else if (x.dangDoc.has('bang') && !x.bang) {
            loiBang.append(dangCho());
        }
    }

    x.theo(vong, phan => {
        if (phan !== 'bang' || !vong.song()) return;
        capBang();

        if (dangMo === 'mot' && !dangGui) {
            const coNoiDung = [...cho.querySelectorAll('input')].some(o =>
                o.type !== 'checkbox' && o.value
            );
            if (!coNoiDung) mo('mot', true);
        }
    });

    vong.khiDon(() => {
        nhanh?.don();
        chan.replaceChildren();
    });

    capBang();
    mo('mot');
}

function veMot(s) {
    const { x, m, vong, noi, chan } = s;
    const bang = x.bang || {};
    const nhom = nhomCuaHang(x, m);
    const dsKieu = cacKieu(bang);

    const taiKhoanCu = x.taiKhoan(m).filter(t => t.loai !== 'nhap');
    const kieuDaCo = [...new Set(
        taiKhoanCu.map(t => t.kieu_bi_mat).filter(Boolean)
    )];

    let kieu = kieuDaCo.length === 1 && dsKieu.includes(kieuDaCo[0])
        ? kieuDaCo[0]
        : dsKieu.includes('mat_khau')
            ? 'mat_khau'
            : dsKieu[0] || 'mat_khau';

    const form = h('form', {
        class: 'ai-bieu-mau ai-cot',
        autocomplete: 'off'
    });
    const cacTruong = h('div', { class: 'ai-cac-truong' });
    const cacThem = h('div', { class: 'ai-cot' });
    const thongTinThem = h('details', {},
        h('summary', {}, 'Thông tin thêm'),
        cacThem
    );
    const loi = h('div', { class: 'ai-loi-chu', role: 'alert' });

    const nhan = oNhap('Tên gợi nhớ', { maxlength: '120' });
    const email = oNhap('Email', {
        type: 'email',
        maxlength: '254',
        autocomplete: 'off',
        autocapitalize: 'off',
        spellcheck: 'false'
    });
    const diaChi = oNhap('Địa chỉ', {
        type: 'text',
        maxlength: '2048',
        autocapitalize: 'off',
        spellcheck: 'false'
    });
    const bacGoi = oNhap('Bậc gói', { maxlength: '64' });

    const biMat = oNhap(tenKieu(bang, kieu), {
        type: 'password',
        autocomplete: 'new-password',
        maxlength: kieu === 'mat_khau' ? '256' : '4096',
        autocapitalize: 'off',
        spellcheck: 'false'
    });
    const otp = oNhap('Khoá tạo mã OTP', {
        type: 'password',
        autocomplete: 'new-password',
        maxlength: '256',
        autocapitalize: 'off',
        spellcheck: 'false'
    });

    const nhanBiMat = biMat.dong.querySelector('span');
    const ghiChuBiMat = phu('');
    const datKieu = h('div', { class: 'ai-cot' });
    const phanLoai = h('div', { class: 'ai-cot' });
    const dich = h('div', { class: 'ai-cot' });
    const phanDanhTinh = h('div', { class: 'ai-cot' });
    const phanHoSo = h('div', { class: 'ai-cot' });

    let loai = '';
    let dichChinh = '';
    let cacDich = null;
    let dangNhapBang = '';
    let taiKhoanDanhTinh = '';
    let cachDangNhap = '';
    let dangGui = false;

    const hoSo = oNhap('Mã hồ sơ', {
        maxlength: '64',
        autocomplete: 'off',
        autocapitalize: 'off'
    });

    const dangNhapSau = oTich('Đăng nhập ngay sau khi lưu', false);
    const giaiThich = phu('Mặc định chỉ lưu tài khoản. Máy chưa đăng nhập ngay.');

    function capKieu() {
        const matKhau = kieu === 'mat_khau';
        nhanBiMat.textContent = tenKieu(bang, kieu);
        biMat.o.maxLength = matKhau ? 256 : 4096;
        biMat.o.value = '';
        otp.o.value = '';
        otp.dong.hidden = !matKhau;
        phanDanhTinh.hidden = !matKhau || !phanDanhTinh.childElementCount;
        phanHoSo.hidden = !matKhau || !phanHoSo.childElementCount;

        const hoTro = m.dang_nhap_tu_dong && matKhau;
        dangNhapSau.dong.hidden = !hoTro;
        if (!hoTro) dangNhapSau.o.checked = false;

        ghiChuBiMat.textContent = matKhau
            ? m.khong_can_mat_khau
                ? 'Nhà cung cấp có hỗ trợ đăng nhập không cần mật khẩu.'
                : 'Không bắt buộc nhập khoá OTP.'
            : 'Có thể để trống email nếu tài khoản không dùng email.';

        giaiThich.textContent = hoTro
            ? 'Mặc định chỉ lưu. Chọn ô trên nếu muốn đăng nhập ngay.'
            : 'Máy chỉ lưu tài khoản.';
    }

    if (dsKieu.length > 1) {
        /*
         * Ô xổ nhận trọn chiều ngang của hàng.
         * Không đặt thêm nhãn dài cạnh ô xổ trên màn hình hẹp.
         * Giá trị đang chọn đã cho biết loại thông tin cần nhập.
         */
        const o = oChon('Thông tin đăng nhập', dsKieu.map(ma => ({
            gt: ma,
            chu: tenKieu(bang, ma)
        })), kieu, gt => {
            if (!vong.song() || dangGui || kieu === gt) return;
            kieu = gt;
            capKieu();
        });

        datKieu.append(o);
    }

    function capDich() {
        dich.replaceChildren();
        dichChinh = '';
        const key = `${nhom}|${loai}`;
        const ds = bang.dich_dung_theo_nhom_loai?.[key];

        if (!Array.isArray(ds) || !ds.length) {
            cacDich = null;
            return;
        }

        const chon = oChon('Đường dùng chính', [
            { gt: '', chu: 'Theo cài đặt của nhà cung cấp' },
            ...ds.filter(ma => typeof ma === 'string' && ma).map(ma => ({
                gt: ma, chu: tenDuong(bang, ma)
            }))
        ], '', gt => { dichChinh = gt; });

        cacDich = chonDichDung(bang, nhom, loai);
        dich.append(
            h('label', { class: 'ai-truong' },
                h('span', {}, 'Đường dùng chính'), chon
            ),
            cacDich.dong
        );
    }

    const cacLoai = bang.loai_theo_nhom?.[nhom];
    if (Array.isArray(cacLoai) && cacLoai.length) {
        const ds = cacLoai.filter(ma => typeof ma === 'string' && ma);
        const cu = [...new Set(
            taiKhoanCu.map(t => t.loai_tai_khoan).filter(Boolean)
        )];

        if (cu.length === 1 && ds.includes(cu[0])) loai = cu[0];

        const chonLoai = oChon('Loại tài khoản', [
            { gt: '', chu: 'Theo nhà cung cấp' },
            ...ds.map(ma => ({
                gt: ma,
                chu: bang.ten_loai?.[ma] || ma
            }))
        ], loai, ma => {
            loai = ma;
            capDich();
        });

        phanLoai.append(h('label', { class: 'ai-truong' },
            h('span', {}, 'Loại tài khoản'), chonLoai
        ));
    }

    capDich();

    const cauHinhDangNhap = bang.dang_nhap_bang;
    const cacCach = Array.isArray(cauHinhDangNhap?.tuy_chon)
        ? cauHinhDangNhap.tuy_chon.filter(a =>
            typeof a?.id === 'string' && a.id && typeof a.nhan === 'string'
        )
        : [];

    if (cacCach.length) {
        const dsDanhTinh = h('div', { class: 'ai-cot' });
        const o = oChon('Đăng nhập bằng', [
            { gt: '', chu: 'Theo nhà cung cấp' },
            ...cacCach.map(a => ({ gt: a.id, chu: a.nhan }))
        ], '', gt => {
            dangNhapBang = gt;
            taiKhoanDanhTinh = '';
            dsDanhTinh.replaceChildren();

            if (!gt || gt !== cauHinhDangNhap.qua_tai_khoan_luu) return;

            const ds = (x.ds || []).filter(t =>
                t.nhom === cauHinhDangNhap.nhom_tai_khoan_luu &&
                t.trang_thai !== 'tam_dung' &&
                !t.bi_cam
            );

            if (!ds.length) {
                dsDanhTinh.append(phu('Chưa có tài khoản đăng nhập phù hợp.'));
                return;
            }

            const chon = oChon('Tài khoản đăng nhập', [
                { gt: '', chu: 'Chọn tài khoản đã lưu' },
                ...ds.map(t => ({ gt: t.id, chu: tenTaiKhoan(t) }))
            ], '', ma => { taiKhoanDanhTinh = ma; });

            dsDanhTinh.append(h('label', { class: 'ai-truong' },
                h('span', {}, 'Tài khoản đăng nhập'), chon
            ));
        });

        phanDanhTinh.append(h('label', { class: 'ai-truong' },
            h('span', {}, 'Đăng nhập bằng'), o
        ), dsDanhTinh);
    }

    const hoTro = Array.isArray(m.cach_dang_nhap_ho_tro)
        ? m.cach_dang_nhap_ho_tro.filter(ma => typeof ma === 'string' && ma)
        : [];

    if (hoTro.length) {
        const o = oChon('Cách đăng nhập', [
            { gt: '', chu: 'Theo nhà cung cấp' },
            ...hoTro.map(ma => ({
                gt: ma,
                chu: cacCach.find(a => a.id === ma)?.nhan || ma
            }))
        ], '', ma => {
            cachDangNhap = ma;
            hoSo.dong.hidden = !ma;
            if (!ma) hoSo.o.value = '';
        });

        hoSo.dong.hidden = true;
        phanHoSo.append(
            h('label', { class: 'ai-truong' },
                h('span', {}, 'Cách đăng nhập'), o
            ),
            hoSo.dong
        );
    }

    cacTruong.append(email.dong, nhan.dong, biMat.dong, otp.dong);
    cacThem.append(
        bacGoi.dong,
        diaChi.dong,
        phanLoai,
        dich,
        phanDanhTinh,
        phanHoSo
    );

    const luu = nut('Lưu tài khoản', gui, 'ai-chinh');
    const cacO = [
        email.o, nhan.o, biMat.o, otp.o, diaChi.o, bacGoi.o, hoSo.o
    ];

    function xoaBiMat() {
        biMat.o.value = '';
        otp.o.value = '';
    }

    function baoTruong(o, chu) {
        o.setAttribute('aria-invalid', 'true');
        if (thongTinThem.contains(o)) thongTinThem.open = true;
        o.focus();
        throw new Error(chu);
    }

    function taoNoiDung() {
        for (const o of cacO) o.removeAttribute('aria-invalid');
        const e = email.o.value.trim().toLowerCase();
        const matKhau = kieu === 'mat_khau';

        if (e && !emailHopLe(e)) {
            baoTruong(email.o, 'Email chưa đúng. Hãy kiểm tra lại.');
        }

        const dungHoSo = matKhau && cachDangNhap && hoSo.o.value.trim();
        if (matKhau && !e && !dungHoSo) {
            baoTruong(email.o, 'Hãy nhập email của tài khoản.');
        }

        if (!matKhau && !biMat.o.value.trim()) {
            baoTruong(
                biMat.o,
                `Hãy nhập ${tenKieu(bang, kieu).toLocaleLowerCase('vi')}.`
            );
        }

        if (matKhau && !m.khong_can_mat_khau &&
            !dungHoSo && !biMat.o.value.trim()) {
            baoTruong(biMat.o, 'Hãy nhập mật khẩu.');
        }

        const j = {
            module_id: m.id,
            nhan: nhan.o.value.trim()
        };
        if (e) j.email = e;
        if (diaChi.o.value.trim()) j.dia_chi = diaChi.o.value.trim();
        if (bacGoi.o.value.trim()) j.bac_goi = bacGoi.o.value.trim();
        if (loai) j.loai_tai_khoan = loai;
        if (dichChinh) j.dich_dung = dichChinh;

        const dsDich = cacDich?.lay() || [];
        if (dsDich.length) j.dung_cho = dsDich;

        if (matKhau) {
            if (biMat.o.value) j.mat_khau = biMat.o.value;

            if (otp.o.value.trim()) {
                try {
                    j.totp_secret = kiemTraKhoaOtp(otp.o.value);
                } catch (e) {
                    baoTruong(otp.o, thongBaoLoi(e));
                }
            }

            if (dangNhapBang) {
                j.dang_nhap_bang = dangNhapBang;
                if (dangNhapBang === cauHinhDangNhap?.qua_tai_khoan_luu) {
                    if (!taiKhoanDanhTinh) {
                        thongTinThem.open = true;
                        throw new Error('Hãy chọn tài khoản dùng để đăng nhập.');
                    }
                    j.tai_khoan_dnh_id = taiKhoanDanhTinh;
                }
            }
            if (cachDangNhap) j.cach_dang_nhap = cachDangNhap;
            if (dungHoSo) j.ho_so = hoSo.o.value.trim();
        } else {
            j.kieu_bi_mat = kieu;
            j.bi_mat = biMat.o.value;
        }

        return j;
    }

    async function gui() {
        if (dangGui || !vong.song()) return;
        loi.textContent = '';
        let j;

        try {
            j = taoNoiDung();
        } catch (e) {
            loi.textContent = thongBaoLoi(e);
            return;
        }

        const dangNhap = !dangNhapSau.dong.hidden && dangNhapSau.o.checked;
        dangGui = true;
        s.khoaGui(true);
        luu.textContent = 'Đang lưu…';

        const oKieu = datKieu.querySelector('select');
        if (oKieu) oKieu.disabled = true;

        try {
            const kq = await goi(kho, 'POST', j);
            if (!vong.song()) return;

            if (!kq?.tai_khoan?.id) {
                throw new Error('Máy chưa xác nhận tài khoản đã lưu.');
            }

            xoaBiMat();
            x.capTaiKhoan(kq.tai_khoan);
            x.nap('duong');
            toast('Đã lưu tài khoản.');
            s.sauLuu(kq.tai_khoan, dangNhap);
        } catch (e) {
            if (!vong.song()) return;
            if (mo404(e)) {
                luu.hidden = true;
                x.nap('hang');
            } else {
                loi.textContent = thongBaoLoi(e);
            }
        } finally {
            if (j) {
                delete j.mat_khau;
                delete j.bi_mat;
                delete j.totp_secret;
            }
            dangGui = false;
            if (vong.song()) {
                s.khoaGui(false);
                if (oKieu) oKieu.disabled = false;
                luu.textContent = 'Lưu tài khoản';
            }
        }
    }

    form.addEventListener('submit', e => {
        e.preventDefault();
        luu.click();
    });

    form.append(
        datKieu,
        cacTruong,
        ghiChuBiMat,
        thongTinThem,
        dangNhapSau.dong,
        giaiThich,
        loi
    );

    noi.append(form);
    chan.append(luu);
    capKieu();

    vong.khiDon(() => {
        for (const o of cacO) o.value = '';
    });
}

function veNhieu(s) {
    const { x, m, vong, noi, chan } = s;

    const vanBan = h('textarea', {
        class: 'ai-o',
        rows: '6',
        autocomplete: 'off',
        autocapitalize: 'off',
        spellcheck: 'false',
        'aria-label': 'Danh sách tài khoản cần lưu'
    });
    const ghiChu = phu(
        'Mỗi dòng gồm email và mật khẩu, ngăn bằng dấu |. Có thể thêm khoá OTP ở cột thứ ba.'
    );
    const ghiChuThem = phu(
        'Dòng bắt đầu bằng dấu # được bỏ qua. Dán phiên theo dạng email|cookie=giá trị. Máy chỉ lưu, không tự đăng nhập.'
    );
    const loi = h('div', { class: 'ai-loi-chu', role: 'alert' });
    const xemTruoc = h('div', { class: 'ai-xem-truoc' });
    const tomTat = h('strong', { 'aria-live': 'polite' });
    const ketQua = h('div', { class: 'ai-ds-ket-qua' });
    const ghiChuLuu = phu('');
    const loiDoc = h('div', { class: 'ai-cot' });

    let phienBan = 0;
    let daXem = -1;
    let dangGui = false;
    let dsKetQua = [];
    let dsDung = [];
    let tu = '';
    let daLuu = false;

    const tim = oTim('Tìm theo số dòng hoặc kết quả', gt => {
        tu = gt;
        trang.datLai();
        veDong();
    });

    const trang = taoPhanTrang(veDong);
    const kiemTra = nut('Xem trước', docDan);
    const luu = nut('Chỉ lưu', gui, 'ai-chinh');
    const veDanhSach = nut('Về danh sách', s.ra, 'ai-chinh');

    const xoaNoiDung = nut('Xoá nội dung đã dán', () => {
        vanBan.value = '';
        thayDoi();
        vanBan.focus();
    });

    xemTruoc.hidden = true;
    luu.hidden = true;
    veDanhSach.hidden = true;
    xoaNoiDung.hidden = true;

    /*
     * Hai nút thuộc cùng một màn hình.
     * Giữ chúng trong chân hộp suốt vòng đời màn hình.
     * Sau khi lưu một lô, việc dán lô mới chỉ đổi nút đang hiện.
     */
    function capChan() {
        if (!vong.song()) return;

        if (luu.parentNode !== chan || veDanhSach.parentNode !== chan) {
            chan.replaceChildren(luu, veDanhSach);
        }

        const coTheLuu = !daLuu &&
            daXem === phienBan &&
            dsDung.length > 0;

        luu.hidden = !coTheLuu;
        veDanhSach.hidden = !daLuu;

        if (!dangGui) {
            luu.textContent = 'Chỉ lưu';

            if (coTheLuu) {
                luu.setAttribute(
                    'aria-label',
                    `Chỉ lưu ${dsDung.length} tài khoản`
                );
            } else {
                luu.removeAttribute('aria-label');
            }
        }
    }

    function xoaDuLieu() {
        for (const dong of dsDung) {
            if (dong.noiDung) {
                delete dong.noiDung.mat_khau;
                delete dong.noiDung.bi_mat;
                delete dong.noiDung.totp_secret;
                delete dong.noiDung.email;
            }
        }
        dsDung = [];
        dsKetQua = [];
    }

    function thayDoi() {
        if (!vong.song() || dangGui) return;

        phienBan++;
        daXem = -1;
        daLuu = false;
        xoaDuLieu();
        tu = '';
        tim.value = '';
        loi.textContent = '';
        loiDoc.replaceChildren();
        xemTruoc.hidden = true;
        kiemTra.hidden = false;
        xoaNoiDung.hidden = !vanBan.value;
        ketQua.replaceChildren();
        tomTat.textContent = '';
        ghiChuLuu.textContent = '';
        trang.datLai();
        trang.them.hidden = true;
        capChan();
    }

    function veDong() {
        if (!vong.song()) return;

        const ds = dsKetQua.filter(d => khopTim(
            `Dòng ${d.dong} ${d.chu}`, tu
        ));

        capDanhSach(
            ketQua,
            trang.lay(ds),
            d => d.dong,
            d => {
                const nhan = h('strong', {}, `Dòng ${d.dong}`);
                const chu = phu(d.chu);
                const dong = h('div', { class: 'ai-dong-ket-qua' }, nhan, chu);
                dong.aiSua = moi => {
                    nhan.textContent = `Dòng ${moi.dong}`;
                    if (chu.textContent !== moi.chu) chu.textContent = moi.chu;
                    chu.classList.toggle('ai-loi-chu', moi.loai === 'loi');
                    chu.classList.toggle('ai-thanh-cong', moi.loai === 'luu');
                };
                dong.aiSua(d);
                return dong;
            },
            (dong, d) => dong.aiSua(d)
        );

        tim.hidden = dsKetQua.length <= 8 && !tu;
    }

    function docDong(dong, chu, loai) {
        const cacCot = chu.split('|').map(a => a.trim());
        const email = (cacCot[0] || '').toLowerCase();

        if (!emailHopLe(email)) {
            throw new Error('Email chưa đúng.');
        }

        const noiDung = { module_id: m.id, email };

        if (loai === 'dang_nhap_lai') {
            throw new Error(
                'Dòng chỉ có email. Hãy chọn tài khoản đã lưu để đăng nhập lại.'
            );
        }

        if (loai === 'cookie') {
            if (cacCot.length !== 2 || !/^cookie=/i.test(cacCot[1])) {
                throw new Error('Chuỗi phiên chưa đúng.');
            }
            const cookie = cacCot[1].slice(7);
            if (!cookie || Array.from(cookie).length > 4096) {
                throw new Error('Chuỗi phiên trống hoặc quá dài.');
            }
            noiDung.kieu_bi_mat = 'cookie';
            noiDung.bi_mat = cookie;
        } else if (loai === 'mat_khau') {
            if (cacCot.length < 2 || cacCot.length > 4) {
                throw new Error('Số cột chưa đúng.');
            }
            if (!cacCot[1] || Array.from(cacCot[1]).length > 256) {
                throw new Error('Mật khẩu trống hoặc quá dài.');
            }
            if (cacCot[3] && cacCot[3].toLowerCase() !== 'false') {
                throw new Error('Không thể lưu lựa chọn hộp thư ở chế độ chỉ lưu.');
            }
            noiDung.mat_khau = cacCot[1];
            if (cacCot[2]) noiDung.totp_secret = kiemTraKhoaOtp(cacCot[2]);
        } else {
            throw new Error('Chưa nhận biết được loại tài khoản.');
        }

        return { dong, noiDung };
    }

    async function docDan() {
        if (!vong.song() || dangGui) return;
        if (!vanBan.value.trim()) {
            loi.textContent = 'Hãy dán danh sách tài khoản.';
            vanBan.focus();
            return;
        }

        const lan = ++phienBan;
        const noiDung = vanBan.value;
        loi.textContent = '';
        loiDoc.replaceChildren();
        xoaDuLieu();
        daXem = -1;
        daLuu = false;
        capChan();
        xemTruoc.hidden = false;
        tomTat.textContent = 'Đang kiểm tra từng dòng…';
        ghiChuLuu.textContent = '';
        ketQua.replaceChildren();
        tim.hidden = true;
        trang.them.hidden = true;
        kiemTra.textContent = 'Đang kiểm tra…';

        try {
            const j = await goi(`${gocTaiKhoan}/dan-hang-loat`, 'POST', {
                module_id: m.id,
                van_ban: noiDung
            });

            if (!vong.song() || lan !== phienBan) return;

            if (!Array.isArray(j.tai_khoan) ||
                !Array.isArray(j.loi) ||
                !Array.isArray(j.bo_trung)) {
                throw new Error('Không đọc được kết quả kiểm tra.');
            }

            const dongVanBan = noiDung.split(/\r?\n/);
            const ds = [];

            for (const a of j.tai_khoan) {
                const chu = dongVanBan[a.dong - 1] || '';
                try {
                    const noiDungDong = docDong(a.dong, chu, a.loai);
                    dsDung.push(noiDungDong);
                    ds.push({
                        dong: a.dong,
                        loai: 'dung',
                        chu: a.loai === 'cookie'
                            ? 'Có chuỗi phiên hợp lệ về định dạng.'
                            : 'Đủ thông tin để lưu.'
                    });
                } catch (e) {
                    ds.push({
                        dong: a.dong,
                        loai: 'loi',
                        chu: thongBaoLoi(e)
                    });
                }
            }

            for (const a of j.loi) {
                ds.push({
                    dong: a.dong,
                    loai: 'loi',
                    chu: a.loi || 'Dòng chưa đúng.'
                });
            }

            for (const a of j.bo_trung) {
                ds.push({
                    dong: a.dong,
                    loai: 'trung',
                    chu: 'Trùng email. Đã bỏ qua.'
                });
            }

            dsKetQua = ds.sort((a, b) => a.dong - b.dong);
            dsDung.sort((a, b) => a.dong - b.dong);
            daXem = lan;
            const soLoi = ds.filter(d => d.loai === 'loi').length;

            tomTat.textContent = `${dsDung.length} dòng có thể lưu · ${soLoi} dòng sai · ${j.bo_trung.length} dòng trùng`;

            ghiChuLuu.textContent = dsDung.length
                ? 'Chỉ lưu các dòng hợp lệ. Tài khoản trùng thông tin đã lưu có thể được cập nhật.'
                : 'Hãy sửa các dòng chưa đúng rồi xem trước lại.';

            capChan();
            trang.datLai();
            veDong();
        } catch (e) {
            if (!vong.song() || lan !== phienBan) return;
            xemTruoc.hidden = true;
            daXem = -1;
            xoaDuLieu();
            capChan();

            if (mo404(e)) {
                s.anDangNhieu();
            } else {
                loiDoc.replaceChildren(baoLoi(e, docDan));
            }
        } finally {
            if (vong.song()) kiemTra.textContent = 'Xem trước';
        }
    }

    async function gui() {
        if (!vong.song() || dangGui || daLuu) return;
        if (daXem !== phienBan || !dsDung.length) {
            loi.textContent = 'Hãy xem trước danh sách trước khi lưu.';
            return;
        }

        const lan = phienBan;
        const dongY = await hoi({
            ten: 'Lưu danh sách tài khoản?',
            chu: `Lưu ${dsDung.length} tài khoản của ${tenHang(m)}. Thông tin trùng với tài khoản cũ có thể được cập nhật. Máy chưa đăng nhập ngay.`,
            nut: 'Chỉ lưu'
        });

        if (!dongY || !vong.song() ||
            lan !== phienBan || daXem !== lan || daLuu) return;

        dangGui = true;
        s.khoaGui(true);
        khoaNut(kiemTra, true);
        khoaNut(xoaNoiDung, true);
        vanBan.readOnly = true;
        luu.textContent = 'Đang lưu…';
        loi.textContent = '';

        try {
            const j = await goi(kho, 'POST', {
                tai_khoan: dsDung.map(d => d.noiDung)
            });

            if (!vong.song() || lan !== phienBan) return;
            if (!Array.isArray(j.luu) || !Array.isArray(j.loi)) {
                throw new Error('Chưa nhận được kết quả lưu từng dòng.');
            }

            const loiTheoDong = new Map(j.loi.map(a => [a.dong, a.ma]));
            const ketQuaTheoDong = new Map();

            for (let i = 0; i < dsDung.length; i++) {
                const goc = dsDung[i].dong;
                const ma = loiTheoDong.get(i + 1);

                if (ma) {
                    const chu = ma === 'invalid_email'
                        ? 'Email không hợp lệ.'
                        : ma === 'khong_tim_thay'
                            ? 'Không tìm thấy tài khoản.'
                            : 'Thông tin chưa được chấp nhận.';

                    ketQuaTheoDong.set(goc, { dong: goc, loai: 'loi', chu });
                } else {
                    ketQuaTheoDong.set(goc, {
                        dong: goc,
                        loai: 'luu',
                        chu: 'Đã lưu.'
                    });
                }
            }

            const ketQuaMoi = dsKetQua.map(
                d => ketQuaTheoDong.get(d.dong) || d
            );

            daLuu = true;
            daXem = -1;
            vanBan.value = '';
            xoaDuLieu();
            dsKetQua = ketQuaMoi;

            kiemTra.hidden = true;
            xoaNoiDung.hidden = true;

            tomTat.textContent = `Đã lưu ${j.luu.length} tài khoản · ${j.loi.length} dòng không lưu được`;
            ghiChuLuu.textContent = 'Máy chưa đăng nhập. Có thể dán danh sách mới hoặc trở về danh sách tài khoản.';

            veDong();
            capChan();

            if (j.luu.length) {
                await x.napTaiKhoan();
                if (!vong.song() || lan !== phienBan) return;
            }

            toast(`Đã lưu ${j.luu.length} tài khoản.`);
        } catch (e) {
            if (!vong.song() || lan !== phienBan) return;
            if (mo404(e)) {
                daXem = -1;
                xoaDuLieu();
                xemTruoc.hidden = true;
                capChan();
                x.nap('hang');
            } else {
                loi.textContent = thongBaoLoi(e);
            }
        } finally {
            dangGui = false;
            if (vong.song()) {
                s.khoaGui(false);
                khoaNut(kiemTra, false);
                khoaNut(xoaNoiDung, false);
                vanBan.readOnly = false;
                capChan();
            }
        }
    }

    vanBan.addEventListener('input', thayDoi);
    xemTruoc.append(tomTat, ghiChuLuu, tim, ketQua, trang.them);

    noi.append(
        ghiChu,
        ghiChuThem,
        h('label', { class: 'ai-truong' },
            h('span', {}, 'Danh sách tài khoản'),
            vanBan
        ),
        cum(kiemTra, xoaNoiDung),
        loi,
        loiDoc,
        xemTruoc
    );

    capChan();

    vong.khiDon(() => {
        ++phienBan;
        vanBan.removeEventListener('input', thayDoi);
        vanBan.value = '';
        xoaDuLieu();
        ketQua.replaceChildren();
        luu.remove();
        veDanhSach.remove();
    });
}
