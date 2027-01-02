import {
    h, goi, kho, gocTaiKhoan, taoVong, dangCho, mo404, baoLoi, trong,
    nut, oTim, oChon, khopTim, tenHang, chuTimTaiKhoan,
    capDanhSach, taoPhanTrang, tongHopTaiKhoan, trangThaiTaiKhoan
} from './chung.js';
import { moHang } from './hang-popup.js';
import { bieuTuongHang, lamDuocAI } from './logo.js';

/*
 * Đây là mục quản lý các bản ghi chưa xác định được nhà cung cấp.
 * Không dùng mục này làm ID module khi gọi máy chủ.
 */
const chuaThuocHang = Object.freeze({
    id: '',
    ten: 'Tài khoản chưa thuộc hãng',
    chuaThuocHang: true
});

function taoDuLieu(vong) {
    const nghe = new Set();
    const luot = new Map();
    const loi = new Map();
    const an = new Set();
    const dangDoc = new Set();
    const theoHang = new Map();

    const x = {
        vong,
        hang: null,
        ds: null,
        bang: null,
        duong: null,
        loi,
        an,
        dangDoc,
        theo,
        baoDoi,
        nap,
        napTaiKhoan,
        taiKhoan,
        layDuong,
        trangThai,
        capTaiKhoan,
        boTaiKhoan,
        capHang
    };

    const nguon = {
        hang: {
            duong: 'api/tinh-nang',
            lay(j) {
                if (!Array.isArray(j?.modules)) {
                    throw new Error('Không đọc được danh sách nhà cung cấp.');
                }

                const daCo = new Set();
                return j.modules.filter(m => {
                    if (!lamDuocAI(m) ||
                        typeof m.id !== 'string' ||
                        !m.id ||
                        daCo.has(m.id)) return false;

                    daCo.add(m.id);
                    return true;
                }).map(m => ({ ...m }));
            }
        },
        ds: {
            duong: kho,
            lay(j) {
                if (!Array.isArray(j?.tai_khoan)) {
                    throw new Error('Không đọc được danh sách tài khoản.');
                }

                const daCo = new Set();
                return j.tai_khoan.filter(t => {
                    if (typeof t?.id !== 'string' ||
                        !t.id ||
                        daCo.has(t.id)) return false;

                    daCo.add(t.id);
                    return true;
                });
            }
        },
        bang: {
            duong: `${gocTaiKhoan}/bang-phan-loai`,
            lay: j => j
        },
        duong: {
            duong: `${gocTaiKhoan}/duong-dung`,
            lay(j) {
                if (!Array.isArray(j?.tai_khoan)) {
                    throw new Error('Không đọc được các đường đăng nhập.');
                }
                return new Map(j.tai_khoan.map(t => [t.id, t]));
            }
        }
    };

    /*
     * Chỉ ghép theo nhóm khi có đúng một hãng được xác định.
     * Không dùng tên hiển thị, tiền tố hoặc tên nguồn để đoán hãng.
     * Không sửa module_id trong bản ghi máy chủ.
     */
    function phanTaiKhoan() {
        theoHang.clear();

        if (!Array.isArray(x.hang) || !Array.isArray(x.ds)) return;

        const daCai = new Set(x.hang.map(m => m.id));
        const hangTheoNhom = new Map();

        for (const m of x.hang) theoHang.set(m.id, []);
        theoHang.set('', []);

        function ghiNhom(nhom, id) {
            if (typeof nhom !== 'string' || !nhom || !daCai.has(id)) return;

            if (!hangTheoNhom.has(nhom)) {
                hangTheoNhom.set(nhom, new Set());
            }
            hangTheoNhom.get(nhom).add(id);
        }

        /*
         * Dùng quan hệ nhóm và module đã được máy chủ ghi nhận
         * trên các tài khoản có đủ thông tin.
         */
        for (const t of x.ds) {
            if (t.module_id && t.nhom && daCai.has(t.module_id)) {
                ghiNhom(t.nhom, t.module_id);
            }
        }

        /*
         * Nếu mã nhóm được khai báo cũng chính là mã module,
         * ghi nhận thêm quan hệ này. Quan hệ xung đột sẽ không được ghép.
         */
        if (Array.isArray(x.bang?.nhom)) {
            for (const nhom of x.bang.nhom) {
                if (daCai.has(nhom)) ghiNhom(nhom, nhom);
            }
        }

        for (const t of x.ds) {
            if (t.module_id) {
                /*
                 * Không dựng thẻ cho module chưa cài.
                 * Không chuyển bản ghi có chủ rõ ràng sang hãng khác.
                 */
                if (daCai.has(t.module_id)) {
                    theoHang.get(t.module_id).push(t);
                }
                continue;
            }

            const ungVien = hangTheoNhom.get(t.nhom);
            const id = ungVien?.size === 1
                ? ungVien.values().next().value
                : '';

            theoHang.get(id).push(t);
        }
    }

    function theo(v, fn) {
        if (!v.song()) return;
        nghe.add(fn);
        v.khiDon(() => nghe.delete(fn));
    }

    function baoDoi(phan, id) {
        if (!vong.song()) return;
        for (const fn of [...nghe]) fn(phan, id);
    }

    async function nap(phan) {
        const cauHinh = nguon[phan];
        if (!cauHinh || !vong.song()) return;

        const lan = (luot.get(phan) || 0) + 1;
        luot.set(phan, lan);
        dangDoc.add(phan);
        loi.delete(phan);
        an.delete(phan);
        baoDoi('dang-doc', phan);

        try {
            const j = await goi(cauHinh.duong);
            if (!vong.song() || luot.get(phan) !== lan) return;
            x[phan] = cauHinh.lay(j);
        } catch (e) {
            if (!vong.song() || luot.get(phan) !== lan) return;

            if (mo404(e)) {
                an.add(phan);
                x[phan] = null;
            } else {
                loi.set(phan, e);
            }
        } finally {
            if (vong.song() && luot.get(phan) === lan) {
                dangDoc.delete(phan);

                if (phan === 'hang' || phan === 'ds' || phan === 'bang') {
                    phanTaiKhoan();
                }

                baoDoi(phan);
            }
        }
    }

    function napTaiKhoan() {
        return Promise.all([nap('ds'), nap('duong')]);
    }

    function taiKhoan(m) {
        if (!m) return [];
        if (m.chuaThuocHang) return theoHang.get('') || [];
        if (!m.id) return [];
        return theoHang.get(m.id) || [];
    }

    function layDuong(id) {
        const ds = x.duong?.get(id)?.duong;
        return Array.isArray(ds) ? ds : [];
    }

    function trangThai(t) {
        return trangThaiTaiKhoan(t, layDuong(t.id));
    }

    function huyLanDocCu(phan) {
        luot.set(phan, (luot.get(phan) || 0) + 1);
        dangDoc.delete(phan);
    }

    function capTaiKhoan(t) {
        if (!vong.song() || !t?.id) return;

        huyLanDocCu('ds');
        const ds = x.ds || [];
        const viTri = ds.findIndex(cu => cu.id === t.id);

        if (viTri < 0) {
            x.ds = [t, ...ds];
        } else {
            const moi = [...ds];
            moi[viTri] = { ...ds[viTri], ...t };
            x.ds = moi;
        }

        if (x.duong?.has(t.id)) {
            x.duong.delete(t.id);
            huyLanDocCu('duong');
        }

        phanTaiKhoan();
        baoDoi('ds', t.id);
    }

    function boTaiKhoan(id) {
        if (!vong.song()) return;

        huyLanDocCu('ds');
        huyLanDocCu('duong');
        x.ds = (x.ds || []).filter(t => t.id !== id);
        x.duong?.delete(id);

        phanTaiKhoan();
        baoDoi('ds', id);
    }

    function capHang(id, thayDoi) {
        if (!vong.song() || !id) return;

        const m = x.hang?.find(hang => hang.id === id);
        if (!m) return;

        Object.assign(m, thayDoi);
        phanTaiKhoan();
        baoDoi('hang', id);
    }

    vong.khiDon(() => {
        nghe.clear();
        theoHang.clear();
        x.ds = null;
        x.duong = null;
        x.bang = null;
        x.hang = null;
        loi.clear();
        dangDoc.clear();
        luot.clear();
    });

    return x;
}

function tinhTrangHang(m, dem, coDuLieu) {
    if (m.chuaThuocHang) {
        return `${dem.tong} tài khoản chưa xác định được hãng`;
    }

    if (m.tu_xa && m.bat === false) return 'Đang tắt';

    if (!coDuLieu) {
        if (m.het_luot) return 'Không còn trả lời';
        if (m.da_lien_ket) return 'Đã liên kết';
        return 'Chưa liên kết';
    }

    if (!dem.tong) {
        if (m.da_lien_ket) return m.het_luot ? 'Hết lượt' : 'Đã liên kết';
        return 'Chưa có tài khoản';
    }
    if (dem.dung === dem.tong) return 'Đã tạm dừng tất cả';

    if (dem.con || dem.het) {
        if (dem['chua-biet'] === 0) {
            return `${dem.con} trên ${dem.tong} còn lượt`;
        }
        return `${dem.con} sẵn sàng · ${dem.tong} tài khoản`;
    }

    if (dem.can === dem.tong) return 'Cần xử lý';
    if (dem.cho === dem.tong) return 'Chưa đăng nhập';

    return `${dem.tong} tài khoản`;
}

function tinhTrangBat(m) {
    if (m.chuaThuocHang) return null;
    if (m.tu_xa) return m.bat !== false;
    if (typeof m.bat === 'boolean') return m.bat;
    return null;
}

function thongTinHang(x, m) {
    const ds = x.taiKhoan(m);
    const dem = tongHopTaiKhoan(ds, x.layDuong);

    return {
        m,
        ds,
        dem,
        ten: tenHang(m),
        bat: tinhTrangBat(m),
        chu: tinhTrangHang(m, dem, Array.isArray(x.ds))
    };
}

function taoThe(x, muc) {
    const bieuCho = h('span', { 'aria-hidden': 'true' });
    const so = h('span', { class: 'ai-so-loi' });
    const ten = h('strong', { class: 'ai-ten-hang' });
    const chu = h('span', { class: 'ai-tinh-trang-hang' });
    const the = nut('', () => moHang(x, the.aiHang), 'ai-the-hang');
    let khoaBieu = '';

    the.append(
        h('span', { class: 'ai-bieu-hang' }, bieuCho, so),
        h('span', { class: 'ai-noi-the' }, ten, chu)
    );

    the.aiSua = moi => {
        the.aiHang = moi.m;

        const can = moi.dem.can;
        const soChu = can > 99 ? '99+' : String(can);
        const khoa = `${moi.m.id}|${moi.m.nhom?.id || ''}|${moi.ten}`;

        if (khoaBieu !== khoa) {
            khoaBieu = khoa;
            bieuCho.replaceChildren(bieuTuongHang({
                ten: moi.ten,
                module: moi.m,
                o: 'ai-bieu-hang'
            }));
        }

        if (ten.textContent !== moi.ten) ten.textContent = moi.ten;
        if (chu.textContent !== moi.chu) chu.textContent = moi.chu;
        if (so.textContent !== soChu) so.textContent = soChu;

        so.hidden = !can;
        so.setAttribute('aria-hidden', 'true');

        the.classList.toggle('ai-hang-tat', moi.bat === false);
        the.setAttribute('aria-label', [
            moi.ten,
            moi.chu,
            ...(can ? [`${can} tài khoản cần xử lý`] : [])
        ].join('. '));

        the.title = moi.ten;
    };

    the.aiSua(muc);
    return the;
}

export function ve(cho, nguCanh) {
    const vong = taoVong(() => !nguCanh?.tinHieuHuy?.huy);
    const x = taoDuLieu(vong);

    const goc = h('section', {
        class: 'ai-nha-cung-cap',
        'aria-label': 'Nhà cung cấp'
    });

    const cacLoi = h('div', { class: 'ai-cac-loi' });
    const dangTai = h('div', { class: 'ai-dang-tai' }, dangCho());
    const luoi = h('div', { class: 'ai-luoi-hang' });
    const rong = h('div', { class: 'ai-rong' });
    const boLoc = h('div', { class: 'ai-bo-loc' });
    const loai = h('div', { class: 'ai-bo-loc-loai' });
    const thanh = h('div', { class: 'ai-thanh-hang' });
    const phanTrang = taoPhanTrang(capNhat);

    let tu = '';
    let loc = 'tat-ca';
    let loaiDangChon = '';
    let dauLoai = '';
    let dauRong = '';
    let dsThe = [];

    const tim = oTim('Tìm nhà cung cấp, tài khoản', giaTri => {
        tu = giaTri;
        phanTrang.datLai();
        capNhat();
    });
    tim.setAttribute('name', 'ai-tim-nha-cung-cap');

    const cacNutLoc = new Map();
    const locDienThoai = oChon('Lọc nhà cung cấp', [], loc, gt => {
        loc = gt;
        phanTrang.datLai();
        capNhat();
    });

    locDienThoai.classList.add('ai-loc-dt');
    locDienThoai.setAttribute('name', 'ai-loc-nha-cung-cap');

    function taoNutLoc(ma, ten) {
        const n = nut(ten, () => {
            loc = ma;
            phanTrang.datLai();
            capNhat();
        }, 'ai-nut-loc');

        cacNutLoc.set(ma, n);
        boLoc.append(n);
    }

    taoNutLoc('tat-ca', 'Tất cả');
    taoNutLoc('can', 'Cần xử lý');
    taoNutLoc('bat', 'Đang bật');
    taoNutLoc('tat', 'Đang tắt');

    thanh.append(tim, boLoc, locDienThoai, loai);
    thanh.hidden = true;
    rong.hidden = true;
    luoi.hidden = true;

    goc.append(
        thanh,
        cacLoi,
        dangTai,
        luoi,
        rong,
        phanTrang.them
    );

    cho.replaceChildren(goc);

    const khoiLoi = new Map();
    const tenPhan = {
        hang: 'Nhà cung cấp',
        ds: 'Tài khoản',
        bang: 'Phân loại tài khoản',
        duong: 'Đường đăng nhập'
    };

    function capLoi() {
        for (const phan of Object.keys(tenPhan)) {
            const e = x.loi.get(phan);
            const cu = khoiLoi.get(phan);

            if (!e) {
                cu?.remove();
                khoiLoi.delete(phan);
                continue;
            }

            if (cu?.aiLoi === e) continue;

            const khoi = h('div', { class: 'ai-loi-phan' },
                h('strong', {}, tenPhan[phan]),
                baoLoi(e, () => x.nap(phan))
            );

            khoi.aiLoi = e;
            if (cu) cu.replaceWith(khoi);
            else cacLoi.append(khoi);

            khoiLoi.set(phan, khoi);
        }

        cacLoi.hidden = !khoiLoi.size;
    }

    function capLoai() {
        const dsLoai = new Set();

        for (const muc of dsThe) {
            for (const t of muc.ds) {
                if (t.loai_tai_khoan) dsLoai.add(t.loai_tai_khoan);
            }
        }

        const muc = [...dsLoai].map(ma => ({
            gt: ma,
            chu: x.bang?.ten_loai?.[ma] || ma
        })).sort((a, b) => a.chu.localeCompare(b.chu, 'vi'));

        const dau = JSON.stringify(muc);
        if (dau === dauLoai) return;
        dauLoai = dau;

        if (!dsLoai.has(loaiDangChon)) loaiDangChon = '';

        loai.hidden = !muc.length;
        loai.replaceChildren();

        if (!muc.length) return;

        const o = oChon('Loại tài khoản', [
            { gt: '', chu: 'Mọi loại tài khoản' },
            ...muc
        ], loaiDangChon, gt => {
            loaiDangChon = gt;
            phanTrang.datLai();
            capNhat();
        });

        o.setAttribute('name', 'ai-loai-tai-khoan');
        loai.append(o);
    }

    function capNutLoc() {
        const coTaiKhoan = Array.isArray(x.ds);
        const coBatTat = dsThe.some(m => m.bat !== null);
        const demCan = dsThe.reduce((tong, m) => tong + m.dem.can, 0);

        const cacMuc = [
            {
                gt: 'tat-ca',
                chu: `Tất cả ${dsThe.length}`,
                hien: true
            },
            {
                gt: 'can',
                chu: `Cần xử lý ${demCan}`,
                hien: coTaiKhoan
            },
            {
                gt: 'bat',
                chu: 'Đang bật',
                hien: coBatTat
            },
            {
                gt: 'tat',
                chu: 'Đang tắt',
                hien: coBatTat
            }
        ];

        if (!cacMuc.some(m => m.gt === loc && m.hien)) loc = 'tat-ca';

        for (const m of cacMuc) {
            const n = cacNutLoc.get(m.gt);
            n.hidden = !m.hien;

            if (n.textContent !== m.chu) n.textContent = m.chu;
            n.setAttribute('aria-pressed', String(loc === m.gt));
        }

        const hien = cacMuc.filter(m => m.hien);
        const dau = JSON.stringify(hien);

        if (locDienThoai.aiDau !== dau) {
            locDienThoai.aiDau = dau;
            locDienThoai.replaceChildren(...hien.map(m =>
                h('option', { value: m.gt }, m.chu)
            ));
        }

        locDienThoai.value = loc;
        locDienThoai.hidden = hien.length < 2;
        boLoc.hidden = hien.length < 2;
    }

    function datRong(chu) {
        if (dauRong === chu) return;
        dauRong = chu;

        rong.hidden = !chu;
        rong.replaceChildren();

        if (chu) rong.append(trong(chu));
    }

    function capNhat() {
        if (!vong.song()) return;

        capLoi();

        dangTai.hidden = Boolean(x.hang) ||
            x.an.has('hang') ||
            x.loi.has('hang');

        if (!x.hang) {
            thanh.hidden = true;
            luoi.hidden = true;
            phanTrang.them.hidden = true;

            datRong(x.an.has('hang') && !x.loi.size
                ? 'Chưa có gì ở đây'
                : '');

            return;
        }

        dsThe = x.hang.map(m => thongTinHang(x, m));

        /*
         * Chỉ hiện mục chưa thuộc hãng nếu có bản ghi thật.
         * Mỗi tài khoản chỉ xuất hiện trong một mục.
         */
        if (x.taiKhoan(chuaThuocHang).length) {
            dsThe.push(thongTinHang(x, chuaThuocHang));
        }

        capNutLoc();
        capLoai();
        thanh.hidden = !dsThe.length;

        const ds = dsThe.filter(muc => {
            if (loc === 'can' && !muc.dem.can) return false;
            if (loc === 'bat' && muc.bat !== true) return false;
            if (loc === 'tat' && muc.bat !== false) return false;

            if (loaiDangChon && !muc.ds.some(t =>
                t.loai_tai_khoan === loaiDangChon
            )) return false;

            if (!tu.trim()) return true;

            if (khopTim(`${muc.ten} ${muc.m.id}`, tu)) return true;

            return muc.ds.some(t => khopTim(chuTimTaiKhoan(t), tu));
        });

        capDanhSach(
            luoi,
            phanTrang.lay(ds),
            muc => muc.m.id,
            muc => taoThe(x, muc),
            (the, muc) => the.aiSua(muc)
        );

        luoi.hidden = !ds.length;

        if (!dsThe.length) {
            datRong('Chưa có nhà cung cấp AI nào.');
        } else if (!ds.length) {
            datRong('Không có nhà cung cấp phù hợp.');
        } else {
            datRong('');
        }
    }

    x.theo(vong, capNhat);

    x.nap('hang');
    x.nap('ds');
    x.nap('bang');
    x.nap('duong');

    return () => {
        vong.don();
        dsThe = [];
        khoiLoi.clear();
        cacNutLoc.clear();
    };
}
