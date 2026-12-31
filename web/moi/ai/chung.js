import * as bp from '../bo-phan.js';

export const { h, popup, hoi, toast, baoLoi, trong } = bp;

export const kho = 'api/tai-khoan/da-luu';
export const gocTaiKhoan = 'api/tai-khoan';

export function maDuong(id) {
    return encodeURIComponent(String(id));
}

export function duongTaiKhoan(id, duoi = '') {
    return `${kho}/${maDuong(id)}${duoi ? `/${duoi}` : ''}`;
}

export function duongModule(id, duoi) {
    return `api/modules/${maDuong(id)}/${duoi}`;
}

export async function goi(duong, method = 'GET', json) {
    const tuyChon = { method };
    if (json !== undefined) tuyChon.json = json;
    const { j } = await window.Khung.goi(duong, tuyChon);
    return j;
}

export function mo404(e) {
    return typeof bp.mo404 === 'function'
        ? bp.mo404(e)
        : e?.ma === 404 || e?.ma === 501;
}

export function dangCho() {
    return typeof bp.cho === 'function'
        ? bp.cho()
        : h('div', { class: 'ai-phu', role: 'status' }, 'Đang tải…');
}

export function thongBaoLoi(e) {
    return typeof e?.message === 'string' && e.message
        ? e.message
        : 'Không thực hiện được. Hãy thử lại.';
}

export function chuTim(chu) {
    return window.Khung.boDau(String(chu ?? ''))
        .toLocaleLowerCase('vi')
        .trim();
}

export function khopTim(chu, tu) {
    const noiDung = chuTim(chu);
    return chuTim(tu).split(/\s+/).every(phan => noiDung.includes(phan));
}

export function thoiDiem(giay) {
    if (!Number.isFinite(giay) || giay <= 0) return '';
    const ngay = new Date(giay * 1000);
    if (!Number.isFinite(ngay.getTime())) return '';
    const homNay = new Date();
    const cungNgay = ngay.toDateString() === homNay.toDateString();
    return ngay.toLocaleString('vi-VN', {
        hour: '2-digit',
        minute: '2-digit',
        ...(cungNgay ? {} : { day: '2-digit', month: '2-digit' })
    });
}

/*
 * Máy chủ đã mã hoá nhãn trước khi trả về.
 * Chỉ giải mã một lượt. Không đưa nhãn vào trình đọc HTML.
 * Bản ghi gốc vẫn giữ nguyên để tránh giải mã hai lần.
 */
export function docNhan(chu) {
    const kyTu = {
        amp: '&',
        lt: '<',
        gt: '>',
        quot: '"',
        apos: "'"
    };

    return String(chu ?? '').replace(
        /&(amp|lt|gt|quot|apos|#[0-9]+|#[xX][0-9a-fA-F]+);/g,
        (goc, ma) => {
            if (Object.hasOwn(kyTu, ma)) return kyTu[ma];

            const heMuoiSau = ma[1] === 'x' || ma[1] === 'X';
            const so = Number.parseInt(
                ma.slice(heMuoiSau ? 2 : 1),
                heMuoiSau ? 16 : 10
            );

            if (!Number.isInteger(so) ||
                so <= 0 ||
                so > 0x10ffff ||
                (so >= 0xd800 && so <= 0xdfff)) {
                return goc;
            }

            return String.fromCodePoint(so);
        }
    );
}

export function tenTaiKhoan(t) {
    const nhan = docNhan(t.nhan);
    const email = t.email_che && t.email_che !== '…' ? t.email_che : '';
    return nhan || email || t.dia_chi_che || t.loai_hien_thi || t.id;
}

/* Dùng cùng nhãn hiển thị khi tìm trong danh sách và trong từng hãng. */
export function chuTimTaiKhoan(t) {
    return [
        docNhan(t.nhan),
        t.email_che,
        t.dia_chi_che,
        t.loai_hien_thi
    ].filter(Boolean).join(' ');
}

export function tenHang(m) {
    return typeof m.ten === 'string' && m.ten.trim() ? m.ten.trim() : m.id;
}

export function tenGoi(ma) {
    if (!ma || ma === 'khong_biet') return 'Chưa biết';
    if (ma === 'free') return 'Miễn phí';
    return ma;
}

export function tenDuong(bang, ma) {
    return bang?.ten_dich_dung?.[ma] || ma;
}

export function tenTrangThaiDuong(bang, ma) {
    const ten = {
        san_sang: 'Sẵn sàng',
        het_han_muc: 'Hết lượt',
        can_xac_minh_dien_thoai: 'Cần xác minh điện thoại',
        can_dang_nhap_lai: 'Cần đăng nhập lại',
        chua_lien_ket: 'Chưa liên kết',
        chua_co_phien: 'Chưa có phiên',
        can_phien_moi: 'Cần phiên mới'
    };
    return bang?.ten_trang_thai_duong?.[ma] || ten[ma] || 'Chưa biết';
}

export function lyDoDangNhap(ma) {
    const ten = {
        cho_2fa: 'Cần mã xác minh',
        sai_mat_khau: 'Sai mật khẩu',
        sai_khoa_2fa: 'Sai khoá OTP',
        gap_captcha: 'Cần xác minh trong trình duyệt',
        can_nguoi: 'Cần bạn xác minh',
        can_so_dien_thoai: 'Cần xác minh điện thoại',
        ngung_sau_hai_loi: 'Đã dừng sau hai lần lỗi',
        tai_khoan_bi_cam: 'Tài khoản bị khoá',
        tai_khoan_da_xoa: 'Tài khoản đã bị xoá',
        dang_chay: 'Đang đăng nhập',
        tam_dung: 'Đang tạm dừng',
        het_han_muc: 'Hết lượt',
        phien_chet: 'Phiên đã hết hạn',
        phien_rong: 'Chưa có phiên',
        cookie_khong_hop_le: 'Phiên không hợp lệ',
        phien_cua_tai_khoan_khac: 'Phiên thuộc tài khoản khác',
        khong_cho_2fa: 'Lượt này không còn chờ mã',
        ma_2fa_sai_dinh_dang: 'Mã cần có từ 6 đến 8 chữ số',
        khong_nhan_cookie: 'Không nhận phiên khi đăng nhập hàng loạt',
        module_chua_ho_tro_dang_nhap_tu_dong: 'Không hỗ trợ đăng nhập tự động',
        da_dung: 'Đã dừng',
        dang_nhap_that_bai: 'Đăng nhập không thành công',
        dich_vu_loi: 'Dịch vụ đang gặp lỗi',
        dang_ban: 'Dịch vụ đang bận',
        chua_cau_hinh: 'Chưa cấu hình đăng nhập',
        thieu_tai_khoan_nho: 'Thiếu tài khoản đăng nhập',
        qua_tran_thu: 'Đã thử quá nhiều lần',
        khong_luu_duoc: 'Không lưu được phiên'
    };
    return ten[ma] || '';
}

/* Mỗi lần mở ngăn có một vòng riêng. Việc cũ không được ghi lên ngăn mới. */
export function taoVong(conHieuLuc = () => true) {
    let daDon = false;
    const viecDon = new Set();

    function song() {
        return !daDon && conHieuLuc();
    }

    function khiDon(viec) {
        if (!song()) {
            viec();
            return () => {};
        }
        viecDon.add(viec);
        return () => viecDon.delete(viec);
    }

    function don() {
        if (daDon) return;
        daDon = true;
        for (const viec of [...viecDon].reverse()) {
            try {
                viec();
            } catch {
                /* Tiếp tục dọn các phần còn lại. */
            }
        }
        viecDon.clear();
    }

    function con() {
        const nhanh = taoVong(song);
        const bo = khiDon(nhanh.don);
        nhanh.khiDon(bo);
        return nhanh;
    }

    function hen(viec, ms) {
        if (!song()) return () => {};
        let bo = () => {};
        const ma = setTimeout(() => {
            bo();
            if (!song()) return;
            Promise.resolve()
                .then(viec)
                .catch(e => {
                    if (song()) toast(thongBaoLoi(e));
                });
        }, ms);
        bo = khiDon(() => clearTimeout(ma));
        return () => {
            clearTimeout(ma);
            bo();
        };
    }

    return { song, khiDon, don, con, hen };
}

export function nut(chu, bam, lop = '') {
    const n = h('button', {
        type: 'button',
        class: `ai-nut ${lop}`.trim()
    }, chu);

    n.addEventListener('click', async suKien => {
        if (n.disabled || n.getAttribute('aria-busy') === 'true') return;
        n.setAttribute('aria-busy', 'true');
        n.disabled = true;
        try {
            await bam(n, suKien);
        } catch (e) {
            if (n.isConnected) toast(thongBaoLoi(e));
        } finally {
            n.removeAttribute('aria-busy');
            if (!n.hasAttribute('data-khoa')) n.disabled = false;
        }
    });
    return n;
}

export function khoaNut(n, khoa) {
    n.toggleAttribute('data-khoa', Boolean(khoa));
    n.disabled = Boolean(khoa) || n.getAttribute('aria-busy') === 'true';
}

export function oTim(nhan, doi) {
    return h('input', {
        class: 'ai-o ai-tim',
        type: 'search',
        placeholder: nhan,
        'aria-label': nhan,
        autocomplete: 'off',
        oninput: e => doi(e.currentTarget.value)
    });
}

export function oNhap(nhan, thuocTinh = {}) {
    const o = h('input', {
        class: 'ai-o',
        type: 'text',
        autocomplete: 'off',
        ...thuocTinh
    });
    const dong = h('label', { class: 'ai-truong' },
        h('span', {}, nhan),
        o
    );
    return { o, dong };
}

export function oChon(nhan, muc, gt, doi) {
    const o = h('select', {
        class: 'ai-o ai-chon',
        'aria-label': nhan
    });
    for (const m of muc) {
        o.append(h('option', { value: String(m.gt) }, m.chu));
    }
    if (gt !== undefined && gt !== null) o.value = String(gt);
    if (doi) {
        o.addEventListener('change', () => {
            Promise.resolve()
                .then(() => doi(o.value, o))
                .catch(e => {
                    if (o.isConnected) toast(thongBaoLoi(e));
                });
        });
    }
    return o;
}

export function oTich(nhan, bat, doi) {
    let dong;
    let o;

    if (typeof bp.oTich === 'function') {
        dong = bp.oTich({ nhan, bat: Boolean(bat), doi: () => {} });
        o = dong?.querySelector?.('input[type="checkbox"]');
    }

    if (!o) {
        o = h('input', { type: 'checkbox' });
        dong = h('label', {}, o, h('span', {}, nhan));
    }

    dong.classList.add('ai-tich');
    o.checked = Boolean(bat);
    o.addEventListener('change', async () => {
        const moi = o.checked;
        if (!doi) return;
        o.disabled = true;
        try {
            const ketQua = await doi(moi, o);
            if (ketQua === false) o.checked = !moi;
        } catch (e) {
            o.checked = !moi;
            if (o.isConnected) toast(thongBaoLoi(e));
        } finally {
            if (!o.hasAttribute('data-khoa')) o.disabled = false;
        }
    });
    return { dong, o };
}

export function cum(...con) {
    return h('div', { class: 'ai-cum' }, ...con.filter(x => x != null));
}

export function cot(...con) {
    return h('div', { class: 'ai-cot' }, ...con.filter(x => x != null));
}

export function phu(chu) {
    return h('span', { class: 'ai-phu' }, chu);
}

export function dongThongTin(nhan, giaTri) {
    return h('div', { class: 'ai-thong-tin' },
        phu(nhan),
        h('span', {}, giaTri)
    );
}

/* Giữ nguyên phần tử của những dòng không đổi. */
export function capDanhSach(cho, ds, layMa, tao, sua) {
    const cu = new Map();
    for (const dong of cho.children) {
        if (dong.aiMa !== undefined) cu.set(dong.aiMa, dong);
    }

    const can = new Set(ds.map(layMa));
    for (const [ma, dong] of cu) {
        if (!can.has(ma)) dong.remove();
    }

    let ke = cho.firstElementChild;
    for (const muc of ds) {
        const ma = layMa(muc);
        let dong = cu.get(ma);
        if (!dong) {
            dong = tao(muc);
            dong.aiMa = ma;
        } else if (sua) {
            sua(dong, muc);
        }
        if (dong !== ke) cho.insertBefore(dong, ke);
        ke = dong.nextElementSibling;
    }
}

export function taoPhanTrang(veLai) {
    let toiDa = 60;
    const them = nut('Xem thêm', () => {
        toiDa += 60;
        veLai();
    }, 'ai-xem-them');
    them.hidden = true;

    function lay(ds) {
        them.hidden = ds.length <= toiDa;
        return ds.slice(0, toiDa);
    }

    function datLai() {
        toiDa = 60;
    }

    return { them, lay, datLai };
}

/* Mỗi khối đọc độc lập để lỗi một phần không che phần khác. */
export function docPhan(vong, cho, doc, ve, khiAn) {
    let luot = 0;

    async function nap() {
        const lan = ++luot;
        if (!vong.song()) return;
        cho.hidden = false;
        cho.replaceChildren(dangCho());
        try {
            const j = await doc();
            if (!vong.song() || lan !== luot) return;
            cho.replaceChildren();
            await ve(j, cho);
        } catch (e) {
            if (!vong.song() || lan !== luot) return;
            if (mo404(e)) {
                cho.replaceChildren();
                cho.hidden = true;
                khiAn?.();
                return;
            }
            cho.replaceChildren(baoLoi(e, nap));
        }
    }

    nap();
    return nap;
}

/* Dọn cả khi người dùng bấm nền hoặc nhấn Esc. */
export function moCuaSo(vongCha, tuyChon) {
    const vong = vongCha.con();
    const p = popup(tuyChon);
    const hop = tuyChon.than.closest('dialog');
    let daDong = false;

    function daDongCuaSo() {
        if (daDong) return;
        daDong = true;
        vong.don();
    }

    function dong() {
        if (daDong) return;
        daDong = true;
        try {
            p.dong();
        } finally {
            vong.don();
        }
    }

    if (hop) {
        hop.addEventListener('close', daDongCuaSo, { once: true });
        vong.khiDon(() => hop.removeEventListener('close', daDongCuaSo));
    }

    vong.khiDon(() => {
        if (!daDong) {
            daDong = true;
            p.dong();
        }
    });

    return { p, vong, dong, hop };
}

export function trangThaiTaiKhoan(t, duong = []) {
    const dn = t.dang_nhap || {};
    const maLoi = dn.ma_loi || '';
    const dsDuong = duong.length
        ? duong
        : Object.entries(t.trang_thai_duong || {}).map(([dich, d]) => ({
            dich,
            ...d
        }));

    const sanSang = dsDuong.some(d => d.trang_thai === 'san_sang');
    const het = dsDuong.filter(d => d.trang_thai === 'het_han_muc');
    const moc = het.map(d => d.moc_hoi_lai)
        .filter(x => Number.isFinite(x) && x > Date.now() / 1000)
        .sort((a, b) => a - b)[0];

    const canXacMinh = dsDuong.find(d =>
        d.trang_thai === 'can_xac_minh_dien_thoai'
    );
    const canLai = dsDuong.some(d =>
        d.trang_thai === 'can_dang_nhap_lai' ||
        d.trang_thai === 'can_phien_moi'
    );

    if (t.bi_cam || maLoi === 'tai_khoan_bi_cam') {
        return {
            ma: 'can',
            chu: 'Tài khoản bị khoá',
            viec: 'chi-tiet',
            can: true
        };
    }

    if (t.trang_thai === 'tam_dung') {
        return { ma: 'dung', chu: 'Tạm dừng', can: false };
    }

    if (maLoi === 'het_han_muc') {
        return { ma: 'het', chu: 'Hết lượt', moc, can: false };
    }

    if (maLoi === 'dang_chay') {
        return { ma: 'cho', chu: 'Đang đăng nhập', can: false };
    }

    if (dn.trang_thai === 'can_xu_ly' ||
        dn.trang_thai === 'loi' ||
        canXacMinh ||
        (!sanSang && canLai)) {
        let viec = 'dang-nhap';
        if (maLoi === 'cho_2fa') viec = 'nhap-ma';
        if (maLoi === 'sai_mat_khau') viec = 'mat-khau';
        if (maLoi === 'sai_khoa_2fa') viec = 'otp';
        if (canXacMinh || maLoi === 'can_so_dien_thoai') viec = 'lien-ket';
        return {
            ma: 'can',
            chu: lyDoDangNhap(maLoi) ||
                (canXacMinh ? 'Cần xác minh điện thoại' :
                    canLai ? 'Cần đăng nhập lại' : 'Cần xử lý'),
            viec,
            can: true
        };
    }

    if (sanSang) {
        return { ma: 'con', chu: 'Sẵn sàng', can: false };
    }

    if (het.length) {
        return { ma: 'het', chu: 'Hết lượt', moc, can: false };
    }

    if (dn.trang_thai === 'ok') {
        return { ma: 'chua-biet', chu: 'Đã đăng nhập', can: false };
    }

    return { ma: 'cho', chu: 'Chưa đăng nhập', can: false };
}

export function tongHopTaiKhoan(ds, layDuong) {
    const dem = {
        tong: ds.length,
        can: 0,
        con: 0,
        het: 0,
        cho: 0,
        dung: 0,
        'chua-biet': 0
    };
    for (const t of ds) {
        const tt = trangThaiTaiKhoan(t, layDuong(t.id));
        dem[tt.ma]++;
    }
    return dem;
}
