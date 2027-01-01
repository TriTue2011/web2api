import {
    h, goi, duongModule, gocTaiKhoan, tenHang,
    nut, khoaNut, oTim, oChon, oTich, khopTim, cum, cot, phu,
    capDanhSach, taoPhanTrang, dangCho, trong, baoLoi, mo404,
    toast, hoi, moCuaSo, thongBaoLoi, docPhan
} from './chung.js';

export function moHang(x, m) {
    if (!x.vong.song() || !m) return;

    const than = h('div', { class: 'ai-hop-hang' });
    const chan = h('div', { class: 'ai-chan-hop' });
    const thanh = h('div', {
        class: 'ai-ngan-hang',
        'aria-label': 'Nội dung nhà cung cấp'
    });
    const noi = h('div', { class: 'ai-noi-ngan' });
    const phanChan = h('div', { class: 'ai-viec-chan' });

    const cacNgan = m.chuaThuocHang
        ? [{ ma: 'tai-khoan', ten: 'Tài khoản' }]
        : [
            { ma: 'tai-khoan', ten: 'Tài khoản' },
            { ma: 'model', ten: 'Model' },
            { ma: 'cai-dat', ten: 'Cài đặt' }
        ];

    const daAn = new Set();
    const nutNgan = new Map();
    let dangMo = '';
    let vongNgan = null;

    const chon = oChon('Chọn ngăn', cacNgan.map(n => ({
        gt: n.ma,
        chu: n.ten
    })), 'tai-khoan', ma => moNgan(ma));

    chon.setAttribute('data-chon-ngan', '');
    chon.classList.add('ai-chon-ngan');

    for (const ngan of cacNgan) {
        const n = nut(ngan.ten, () => moNgan(ngan.ma), 'ai-nut-loc');
        nutNgan.set(ngan.ma, n);
        thanh.append(n);
    }

    than.append(thanh, chon, noi);

    const dong = nut('Đóng', () => cuaSo.dong());
    chan.append(phanChan, dong);

    const cuaSo = moCuaSo(x.vong, {
        ten: tenHang(m),
        than,
        chan,
        rong: 900
    });

    function capThanh() {
        const hien = cacNgan.filter(n => !daAn.has(n.ma));
        for (const [ma, n] of nutNgan) {
            n.hidden = daAn.has(ma);
            n.setAttribute('aria-pressed', String(ma === dangMo));
        }
        chon.replaceChildren(...hien.map(n =>
            h('option', { value: n.ma }, n.ten)
        ));
        chon.value = dangMo;
        thanh.hidden = hien.length < 2;
        chon.hidden = hien.length < 2;
    }

    function anNgan(ma) {
        if (!cuaSo.vong.song()) return;
        daAn.add(ma);
        const tiep = cacNgan.find(n => !daAn.has(n.ma));
        if (dangMo === ma) {
            dangMo = '';
            vongNgan?.don();
            phanChan.replaceChildren();
            if (tiep) moNgan(tiep.ma);
            else noi.replaceChildren(trong('Chưa có gì ở đây'));
        }
        capThanh();
    }

    async function moNgan(ma, batBuoc = false) {
        if (!cuaSo.vong.song() || daAn.has(ma) ||
            !cacNgan.some(n => n.ma === ma)) return;
        if (!batBuoc && ma === dangMo) return;
        vongNgan?.don();
        const vong = cuaSo.vong.con();
        vongNgan = vong;
        dangMo = ma;
        capThanh();
        phanChan.replaceChildren();
        noi.replaceChildren(dangCho());
        const ctx = {
            x, m, vong, cuaSo, noi, phanChan,
            an: () => anNgan(ma),
            moNgan
        };
        try {
            if (ma === 'tai-khoan') {
                if (x.an.has('ds')) { anNgan(ma); return; }
                const mod = await import('./tai-khoan.js');
                if (!vong.song()) return;
                noi.replaceChildren();
                const don = mod.veTaiKhoan(ctx);
                if (typeof don === 'function') vong.khiDon(don);
            } else if (ma === 'model' && m.id) {
                veModel(ctx);
            } else if (ma === 'cai-dat' && m.id) {
                veCaiDat(ctx);
            }
        } catch (e) {
            if (!vong.song()) return;
            if (mo404(e)) anNgan(ma);
            else noi.replaceChildren(baoLoi(e, () => moNgan(ma, true)));
        }
    }

    x.theo(cuaSo.vong, phan => {
        if (phan === 'ds' && x.an.has('ds')) anNgan('tai-khoan');
    });

    if (x.an.has('ds')) daAn.add('tai-khoan');
    const dau = cacNgan.find(n => !daAn.has(n.ma));
    capThanh();
    if (dau) moNgan(dau.ma);
    else noi.replaceChildren(trong('Chưa có gì ở đây'));
}

function veModel(ctx) {
    const { m, vong, noi } = ctx;
    const goc = h('div', { class: 'ai-model ai-cot' });
    const thanh = h('div', { class: 'ai-thanh-model' });
    const choLoi = h('div', { class: 'ai-loi-phan' });
    const choTai = h('div', {}, dangCho());
    const dangBat = h('div', { class: 'ai-ds-model' });
    const dangTat = h('div', { class: 'ai-ds-model' });
    const rong = h('div', { class: 'ai-rong' });
    const boSung = h('div', { class: 'ai-cot' });
    const thu = h('div', { class: 'ai-ket-qua-thu', 'aria-live': 'polite' });

    let duLieu = null;
    let tu = '';
    let moTat = false;
    let lanDoc = 0;
    let lanThu = 0;
    let vongThu = null;
    let hangDoi = Promise.resolve();
    let dangLamMoi = false;
    let anThu = false;
    let daDocBoSung = false;
    let coBoSung = false;
    let danhSachBoSung = [];
    let toiDaBoSung = null;
    let loiBoSung = null;
    let lanBoSung = 0;
    let dangLuuBoSung = false;

    const tim = oTim('Tìm model', giaTri => {
        tu = giaTri;
        phanTrang.datLai();
        capNhat();
    });
    tim.setAttribute('name', `ai-tim-model-${m.id}`);

    const lamMoi = nut('Lấy lại danh sách', async () => {
        if (dangLamMoi) return;
        dangLamMoi = true;
        const chuCu = lamMoi.textContent;
        lamMoi.textContent = 'Đang lấy…';
        try {
            await hangDoi;
            if (!vong.song()) return;
            if (m.tu_xa) {
                await goi(duongModule(m.id, 'lam-moi-model'), 'POST');
                if (!vong.song()) return;
            }
            const thanhCong = await nap();
            if (thanhCong && vong.song()) {
                await napBoSung();
                if (vong.song()) toast('Đã lấy lại danh sách model.');
            }
        } catch (e) {
            if (!vong.song()) return;
            if (mo404(e)) lamMoi.hidden = true;
            else {
                choLoi.hidden = false;
                choLoi.replaceChildren(baoLoi(e, () => lamMoi.click()));
            }
        } finally {
            dangLamMoi = false;
            lamMoi.textContent = chuCu;
        }
    });

    const nutTat = nut('Đang tắt', () => {
        moTat = !moTat;
        capNhat();
    }, 'ai-nut-mo-tat');

    const phanTrang = taoPhanTrang(capNhat);

    tim.hidden = true;
    nutTat.hidden = true;
    choLoi.hidden = true;
    rong.hidden = true;
    thu.hidden = true;
    thanh.hidden = true;
    boSung.hidden = true;

    thanh.append(tim, lamMoi);
    goc.append(thanh, choLoi, choTai, thu, dangBat, nutTat, dangTat,
        phanTrang.them, rong, boSung);
    noi.replaceChildren(goc);

    async function nap() {
        const lan = ++lanDoc;
        if (!vong.song()) return false;
        choLoi.hidden = true;
        if (!duLieu) choTai.hidden = false;
        try {
            const j = await goi(duongModule(m.id, 'model'));
            if (!vong.song() || lan !== lanDoc) return false;
            if (!Array.isArray(j?.models)) {
                throw new Error('Không đọc được danh sách model.');
            }
            duLieu = j;
            choTai.hidden = true;
            thanh.hidden = false;
            capNhat();
            if (!daDocBoSung) {
                daDocBoSung = true;
                napBoSung();
            }
            return true;
        } catch (e) {
            if (!vong.song() || lan !== lanDoc) return false;
            choTai.hidden = true;
            if (mo404(e)) ctx.an();
            else {
                choLoi.hidden = false;
                choLoi.replaceChildren(baoLoi(e, nap));
            }
            return false;
        }
    }

    function chuanBoSung(j) {
        if (!Array.isArray(j?.models)) {
            throw new Error('Không đọc được danh sách model bổ sung.');
        }
        return {
            models: j.models
                .filter(a => typeof a?.id === 'string' && a.id)
                .map(a => typeof a.nhan === 'string' && a.nhan
                    ? { id: a.id, nhan: a.nhan }
                    : { id: a.id }),
            toiDa: Number.isFinite(j.toi_da) ? j.toi_da : null
        };
    }

    async function napBoSung() {
        const lan = ++lanBoSung;
        if (!vong.song()) return;
        try {
            const j = await goi(duongModule(m.id, 'model-bo-sung'));
            if (!vong.song() || lan !== lanBoSung) return;
            const chuan = chuanBoSung(j);
            danhSachBoSung = chuan.models;
            toiDaBoSung = chuan.toiDa;
            coBoSung = true;
            loiBoSung = null;
            capNhat();
        } catch (e) {
            if (!vong.song() || lan !== lanBoSung) return;
            if (mo404(e)) {
                coBoSung = false;
                danhSachBoSung = [];
                toiDaBoSung = null;
                loiBoSung = null;
                boSung.hidden = true;
                boSung.replaceChildren();
                delete boSung.aiDanhSach;
            } else {
                loiBoSung = e;
                veBoSung();
            }
        }
    }

    /* Đọc lại mới nhất rồi mới đổi một dòng, gửi toàn bộ danh sách mới. */
    async function luuBoSung(doi, thongBao) {
        if (dangLuuBoSung || !vong.song()) return false;
        dangLuuBoSung = true;
        khoaBoSung(true);
        try {
            const moiNhat = chuanBoSung(
                await goi(duongModule(m.id, 'model-bo-sung')));
            if (!vong.song()) return false;
            danhSachBoSung = moiNhat.models;
            toiDaBoSung = moiNhat.toiDa;
            const dsMoi = doi([...moiNhat.models], moiNhat.toiDa);
            if (!dsMoi) { veBoSung(); return false; }
            const j = await goi(duongModule(m.id, 'model-bo-sung'), 'PUT', {
                models: dsMoi.map(a => a.nhan
                    ? { id: a.id, nhan: a.nhan }
                    : { id: a.id })
            });
            if (!vong.song()) return false;
            const chuan = chuanBoSung(j);
            danhSachBoSung = chuan.models;
            toiDaBoSung = chuan.toiDa;
            coBoSung = true;
            loiBoSung = null;
            toast(thongBao);
            capNhat();
            return true;
        } catch (e) {
            if (!vong.song()) return false;
            if (mo404(e)) {
                coBoSung = false;
                boSung.hidden = true;
                boSung.replaceChildren();
                delete boSung.aiDanhSach;
                return false;
            }
            throw e;
        } finally {
            dangLuuBoSung = false;
            khoaBoSung(false);
            veBoSung();
        }
    }

    function khoaBoSung(khoa) {
        if (!boSung.aiThem) return;
        const du = toiDaBoSung !== null &&
            danhSachBoSung.length >= toiDaBoSung;
        khoaNut(boSung.aiThem, khoa || du);
        boSung.aiId.disabled = khoa || du;
        boSung.aiNhan.disabled = khoa || du;
        for (const n of boSung.querySelectorAll('[data-bo-model]')) {
            khoaNut(n, khoa);
        }
    }

    function dungBoSung() {
        const tieuDe = h('strong', {}, 'Model bổ sung');
        const trangThai = phu('');
        const danhSach = h('div', { class: 'ai-ds-model' });
        const trang = taoPhanTrang(veBoSung);

        const oId = h('input', {
            class: 'ai-o', type: 'text', autocomplete: 'off',
            spellcheck: 'false', autocapitalize: 'off',
            maxlength: '128', 'aria-label': 'Mã model bổ sung',
            placeholder: 'Mã model'
        });
        const oNhan = h('input', {
            class: 'ai-o', type: 'text', autocomplete: 'off',
            'aria-label': 'Tên hiện của model bổ sung',
            placeholder: 'Tên hiện (không bắt buộc)'
        });
        const loi = h('div', { class: 'ai-loi-chu', role: 'alert' });
        loi.hidden = true;

        const them = nut('Thêm model', async () => {
            const id = oId.value.trim();
            const nhan = oNhan.value.trim();
            loi.hidden = true;
            if (!id || id.length > 128) {
                loi.hidden = false;
                loi.textContent = 'Mã model cần dài từ 1 đến 128 ký tự.';
                oId.focus();
                return;
            }
            if (danhSachBoSung.some(a => a.id === id)) {
                loi.hidden = false;
                loi.textContent = 'Model này đã có trong danh sách bổ sung.';
                oId.focus();
                return;
            }
            if (toiDaBoSung !== null &&
                danhSachBoSung.length >= toiDaBoSung) {
                loi.hidden = false;
                loi.textContent =
                    `Đã đủ ${toiDaBoSung} model bổ sung. Hãy bỏ bớt trước.`;
                return;
            }
            const xong = await luuBoSung((ds, toiDa) => {
                if (ds.some(a => a.id === id)) {
                    loi.hidden = false;
                    loi.textContent =
                        'Model này đã có trong danh sách bổ sung.';
                    return null;
                }
                if (toiDa !== null && ds.length >= toiDa) {
                    loi.hidden = false;
                    loi.textContent =
                        `Đã đủ ${toiDa} model bổ sung. Hãy bỏ bớt trước.`;
                    return null;
                }
                ds.push(nhan ? { id, nhan } : { id });
                return ds;
            }, 'Đã thêm model bổ sung.');
            if (xong && vong.song()) {
                oId.value = '';
                oNhan.value = '';
                oId.focus();
            }
        }, 'ai-chinh');

        const form = h('form', {
            class: 'ai-bieu-mau ai-cot', autocomplete: 'off',
            'aria-label': 'Thêm model bổ sung'
        },
            h('label', { class: 'ai-truong' },
                h('span', {}, 'Mã model'), oId),
            h('label', { class: 'ai-truong' },
                h('span', {}, 'Tên hiện (không bắt buộc)'), oNhan),
            loi,
            cum(them)
        );
        form.addEventListener('submit', e => {
            e.preventDefault();
            them.click();
        });

        boSung.aiDanhSach = danhSach;
        boSung.aiTrangThai = trangThai;
        boSung.aiTrang = trang;
        boSung.aiId = oId;
        boSung.aiNhan = oNhan;
        boSung.aiThem = them;
        boSung.replaceChildren(tieuDe, trangThai, danhSach,
            trang.them, form);
    }

    function veBoSung() {
        if (!vong.song() || !duLieu) return;
        if (loiBoSung) {
            boSung.hidden = false;
            delete boSung.aiDanhSach;
            boSung.replaceChildren(
                h('strong', {}, 'Model bổ sung'),
                baoLoi(loiBoSung, napBoSung)
            );
            return;
        }
        if (!coBoSung) {
            boSung.hidden = true;
            return;
        }
        if (!boSung.aiDanhSach) dungBoSung();
        boSung.hidden = false;

        const du = toiDaBoSung !== null &&
            danhSachBoSung.length >= toiDaBoSung;
        boSung.aiTrangThai.textContent = toiDaBoSung !== null
            ? du
                ? `Đã đủ ${toiDaBoSung} model bổ sung. Hãy bỏ bớt để thêm.`
                : `${danhSachBoSung.length} trên ${toiDaBoSung} model bổ sung.`
            : danhSachBoSung.length
                ? `${danhSachBoSung.length} model bổ sung.`
                : 'Chưa có model bổ sung.';

        const hien = danhSachBoSung.filter(a =>
            khopTim(`${a.id} ${a.nhan || ''}`, tu));

        capDanhSach(
            boSung.aiDanhSach,
            boSung.aiTrang.lay(hien),
            a => a.id,
            a => {
                const ma = h('strong', {});
                const nhan = phu('');
                const bo = nut('Bỏ', async () => {
                    const id = dong.aiModel.id;
                    const dongY = await hoi({
                        ten: 'Bỏ model bổ sung?',
                        chu: `Bỏ ${id} khỏi danh sách model bổ sung.`,
                        nut: 'Bỏ model',
                        nguyHiem: true
                    });
                    if (!dongY || !vong.song()) return;
                    await luuBoSung(ds => {
                        if (!ds.some(muc => muc.id === id)) {
                            toast('Model này đã được bỏ.');
                            return null;
                        }
                        return ds.filter(muc => muc.id !== id);
                    }, 'Đã bỏ model bổ sung.');
                }, 'ai-nut-nhe');
                bo.setAttribute('data-bo-model', '');
                const dong = h('div', { class: 'ai-dong-model' },
                    cot(ma, nhan), bo);
                dong.aiSua = moi => {
                    dong.aiModel = moi;
                    ma.textContent = moi.id;
                    const chu = moi.nhan || '';
                    nhan.textContent = chu;
                    nhan.hidden = !chu || chu === moi.id;
                    bo.setAttribute('aria-label',
                        `Bỏ model bổ sung ${moi.id}`);
                };
                dong.aiSua(a);
                return dong;
            },
            (dong, a) => dong.aiSua(a)
        );
        khoaBoSung(dangLuuBoSung);
    }

    function ghiModel(taoNoiDung, thongBao) {
        const viec = async () => {
            if (!vong.song() || !duLieu) return false;
            const noiDung = taoNoiDung(duLieu);
            if (!noiDung) return false;
            ++lanDoc;
            try {
                const j = await goi(duongModule(m.id, 'model'), 'PUT', noiDung);
                if (!vong.song()) return false;
                if (j?.ok !== true || !Array.isArray(j.models)) {
                    throw new Error('Không lưu được lựa chọn model.');
                }
                duLieu = j;
                capNhat();
                toast(j.bo_qua?.length
                    ? 'Có model không còn trong danh sách.'
                    : thongBao);
                return true;
            } catch (e) {
                if (!vong.song()) return false;
                if (mo404(e)) { ctx.an(); return false; }
                throw e;
            }
        };
        const ketQua = hangDoi.then(viec, viec);
        hangDoi = ketQua.catch(() => false);
        return ketQua;
    }

    async function doiBat(model, bat) {
        if (!bat) {
            const dongY = await hoi({
                ten: 'Tắt model?',
                chu: `Không dùng ${model.id} cho các lượt gọi mới.`,
                nut: 'Tắt model',
                nguyHiem: true
            });
            if (!dongY || !vong.song()) return false;
        }
        return ghiModel(j => {
            if (!j.models.find(a => a.id === model.id)) return null;
            const tat = new Set(j.tat || []);
            if (bat) tat.delete(model.id);
            else tat.add(model.id);
            return { tat: [...tat] };
        }, bat ? 'Đã bật model.' : 'Đã tắt model.');
    }

    function datMacDinh(model) {
        return ghiModel(j => {
            const co = j.models.find(a => a.id === model.id);
            if (!co?.bat) {
                toast('Hãy bật model trước.');
                return null;
            }
            return { mac_dinh: { ...(j.mac_dinh || {}), [co.nhom]: co.id } };
        }, 'Đã đặt model mặc định.');
    }

    function dungThu() {
        ++lanThu;
        vongThu?.don();
        vongThu = null;
        thu.replaceChildren();
        thu.hidden = true;
    }

    async function thuModel(model) {
        if (!vong.song() || anThu) return;
        dungThu();
        const vu = vong.con();
        vongThu = vu;
        const lan = ++lanThu;
        const batDau = Date.now();
        const thoiGian = phu('Đang chờ trả lời…');
        const dung = nut('Dừng chờ', () => {
            dungThu();
            toast('Đã dừng chờ. Máy chủ có thể vẫn đang thử.');
        });
        const tienDo = h('progress', {
            class: 'ai-tien-do', 'aria-label': 'Đang thử model'
        });
        function dem() {
            if (!vu.song() || lan !== lanThu) return;
            const giay = Math.floor((Date.now() - batDau) / 1000);
            thoiGian.textContent = `Đang chờ · đã ${giay} giây`;
            vu.hen(dem, 1000);
        }
        thu.hidden = false;
        thu.replaceChildren(
            cum(h('strong', {}, model.id), dung), tienDo, thoiGian);
        vu.hen(dem, 1000);
        try {
            const j = await goi(duongModule(m.id, 'thu-chat'), 'POST', {
                model: model.id
            });
            if (!vu.song() || lan !== lanThu) return;
            vu.don();
            vongThu = null;
            thu.replaceChildren(
                cum(h('strong', {}, j.model || model.id),
                    nut('Đóng kết quả', dungThu)),
                h('div', { class: j.ok ? 'ai-thanh-cong' : 'ai-loi-chu' },
                    j.ok
                        ? j.tra_loi_ngan || 'Đã nhận phản hồi.'
                        : j.thong_diep_ngan || 'Model không trả lời được.')
            );
            if (Number.isFinite(j.do_tre_ms)) {
                thu.append(phu(
                    `Thời gian trả lời: ${j.do_tre_ms} mili giây`));
            }
        } catch (e) {
            if (!vu.song() || lan !== lanThu) return;
            vu.don();
            vongThu = null;
            if (mo404(e)) {
                anThu = true;
                thu.hidden = true;
                capNhat();
            } else {
                thu.replaceChildren(baoLoi(e, () => thuModel(model)));
            }
        }
    }

    function coTheThu(model) {
        const chat = model.nhom === 'chat' ||
            (Array.isArray(model.kha_nang) && model.kha_nang.includes('chat'));
        const tienTo = typeof m.tien_to === 'string' ? m.tien_to : '';
        return !anThu && chat && Boolean(tienTo) &&
            model.id.startsWith(`${tienTo}/`);
    }

    function taoDong(model) {
        const dong = h('div', { class: 'ai-dong-model' });
        const tich = oTich(model.id, model.bat, bat =>
            doiBat(dong.aiModel, bat));
        const macDinh = nut('Đặt mặc định', () =>
            datMacDinh(dong.aiModel), 'ai-nut-nhe');
        const nhanMacDinh = h('span',
            { class: 'ai-nhan-mac-dinh' }, 'Mặc định');
        const thuNut = nut('Thử', () =>
            thuModel(dong.aiModel), 'ai-thu-model');
        const viec = h('div', { class: 'ai-viec-model' },
            nhanMacDinh, macDinh, thuNut);
        dong.append(tich.dong, viec);
        dong.aiSua = moi => {
            dong.aiModel = moi;
            if (!tich.o.disabled) tich.o.checked = Boolean(moi.bat);
            thuNut.hidden = !moi.bat || !coTheThu(moi);
            macDinh.hidden = !moi.bat || Boolean(moi.mac_dinh);
            nhanMacDinh.hidden = !moi.mac_dinh;
            viec.hidden = !moi.bat;
            dong.classList.toggle('ai-model-tat', !moi.bat);
        };
        dong.aiSua(model);
        return dong;
    }

    function capNhat() {
        if (!vong.song() || !duLieu) return;
        const tatCa = duLieu.models.filter(model =>
            typeof model?.id === 'string' && model.id);
        tim.hidden = tatCa.length <= 6 &&
            danhSachBoSung.length <= 8 && !tu;
        const loc = tatCa.filter(model =>
            khopTim(`${model.id} ${model.nhom || ''}`, tu));
        const bat = loc.filter(model => model.bat);
        const tat = loc.filter(model => !model.bat);
        const hienTat = moTat || Boolean(tu.trim());
        const hien = phanTrang.lay(hienTat ? [...bat, ...tat] : bat);
        capDanhSach(dangBat, hien.filter(model => model.bat),
            model => model.id, taoDong,
            (dong, model) => dong.aiSua(model));
        capDanhSach(dangTat, hien.filter(model => !model.bat),
            model => model.id, taoDong,
            (dong, model) => dong.aiSua(model));
        nutTat.hidden = !tat.length || Boolean(tu.trim());
        nutTat.textContent = moTat
            ? `Thu gọn ${tat.length} model đang tắt`
            : `Đang tắt ${tat.length} model`;
        nutTat.setAttribute('aria-expanded', String(hienTat));
        dangTat.hidden = !hienTat || !tat.length;
        dangBat.hidden = !bat.length;
        veBoSung();
        rong.hidden = Boolean(loc.length) || coBoSung ||
            (!boSung.hidden && !loiBoSung);
        if (!rong.hidden) {
            rong.replaceChildren(trong(tu.trim()
                ? 'Không tìm thấy model phù hợp.'
                : 'Chưa có model.'));
        }
    }

    vong.khiDon(() => {
        ++lanDoc;
        ++lanThu;
        ++lanBoSung;
        duLieu = null;
        danhSachBoSung = [];
        loiBoSung = null;
        vongThu?.don();
    });

    nap();
}

/* Đọc thẳng khoa của từng trường; không đoán từ giá trị khác. */
function docTruongCauHinh(j) {
    const khaiBao = Array.isArray(j?.truong_cau_hinh)
        ? j.truong_cau_hinh
        : [];
    const giaTri = j?.gia_tri && typeof j.gia_tri === 'object' &&
        !Array.isArray(j.gia_tri) ? j.gia_tri : {};
    const ds = [];
    const daCo = new Set();
    for (const truong of khaiBao) {
        if (!truong || typeof truong !== 'object' ||
            Array.isArray(truong)) continue;
        const khoa = typeof truong.khoa === 'string'
            ? truong.khoa.trim() : '';
        if (!khoa || daCo.has(khoa) || khoa === '__proto__' ||
            khoa === 'prototype' || khoa === 'constructor') continue;
        daCo.add(khoa);
        ds.push({
            khoa,
            nhan: typeof truong.nhan === 'string' && truong.nhan.trim()
                ? truong.nhan.trim() : khoa,
            kieu: typeof truong.kieu === 'string' ? truong.kieu : '',
            biMat: truong.kieu === 'bi_mat' ||
                truong.kieu === 'danh_sach_bi_mat',
            moTa: typeof truong.mo_ta === 'string' ? truong.mo_ta : '',
            batBuoc: Boolean(truong.bat_buoc),
            macDinh: truong.mac_dinh,
            giaTri: Object.hasOwn(giaTri, khoa) ? giaTri[khoa] : undefined
        });
    }
    return ds;
}

function chuGiaTri(gt) {
    if (gt === undefined || gt === null || gt === '') return '';
    if (Array.isArray(gt)) return gt.length ? `${gt.length} mục` : '';
    if (typeof gt === 'object') return '';
    return String(gt);
}

function veCaiDat(ctx) {
    const { x, m, vong, noi } = ctx;
    const goc = h('div', { class: 'ai-cai-dat ai-cot' });
    const phanBat = h('div', { class: 'ai-phan-cai-dat' });
    const phanDangNhap = h('div', { class: 'ai-phan-cai-dat' });
    const phanCauHinh = h('div', { class: 'ai-phan-cai-dat' });
    const cacPhan = [phanBat, phanDangNhap, phanCauHinh];
    goc.append(...cacPhan);
    noi.replaceChildren(goc);

    let conDoc = 0;
    function kiemTra() {
        if (!vong.song() || conDoc > 0) return;
        if (cacPhan.every(phan => phan.hidden || !phan.childElementCount)) {
            ctx.an();
        }
    }

    if (m.tu_xa) {
        const bat = oTich('Bật nhà cung cấp', m.bat !== false, async gt => {
            if (!gt) {
                const dongY = await hoi({
                    ten: 'Tắt nhà cung cấp?',
                    chu: `Các lượt gọi mới sẽ không dùng ${tenHang(m)}.`,
                    nut: 'Tắt nhà cung cấp',
                    nguyHiem: true
                });
                if (!dongY || !vong.song()) return false;
            }
            try {
                const j = await goi(duongModule(m.id, 'bat-tat'), 'POST',
                    { bat: gt });
                if (!vong.song()) return false;
                if (j?.ok !== true || typeof j.bat !== 'boolean') {
                    throw new Error('Không đổi được trạng thái nhà cung cấp.');
                }
                x.capHang(m.id, { bat: j.bat });
                bat.o.checked = j.bat;
                toast(j.bat ? 'Đã bật nhà cung cấp.'
                    : 'Đã tắt nhà cung cấp.');
                return true;
            } catch (e) {
                if (!vong.song()) return false;
                if (mo404(e)) {
                    phanBat.hidden = true;
                    kiemTra();
                    return false;
                }
                throw e;
            }
        });
        phanBat.append(bat.dong);
    } else {
        phanBat.hidden = true;
    }

    function docCaiDat(phan, duong, ve) {
        conDoc++;
        let daXong = false;
        function xong() {
            if (!daXong) { daXong = true; conDoc--; }
            kiemTra();
        }
        docPhan(vong, phan, async () => {
            try {
                return await goi(duong);
            } catch (e) {
                if (!mo404(e) && !daXong) { daXong = true; conDoc--; }
                throw e;
            }
        }, j => { ve(j); xong(); }, xong);
    }

    if (m.dang_nhap_tu_dong) {
        docCaiDat(phanDangNhap, `${gocTaiKhoan}/tu-dang-nhap-lai`, j => {
            if (typeof j?.bat !== 'boolean') {
                phanDangNhap.hidden = true;
                return;
            }
            const tuDong = oTich(
                'Tự đăng nhập lại cho mọi nhà cung cấp', j.bat,
                async gt => {
                    if (!gt) {
                        const dongY = await hoi({
                            ten: 'Dừng tự đăng nhập lại?',
                            chu: 'Máy sẽ không tự đăng nhập lại cho các nhà cung cấp.',
                            nut: 'Dừng tự đăng nhập',
                            nguyHiem: true
                        });
                        if (!dongY || !vong.song()) return false;
                    }
                    try {
                        const kq = await goi(
                            `${gocTaiKhoan}/tu-dang-nhap-lai`, 'PUT',
                            { bat: gt });
                        if (!vong.song()) return false;
                        if (typeof kq?.bat !== 'boolean') {
                            throw new Error('Chưa lưu được lựa chọn.');
                        }
                        tuDong.o.checked = kq.bat;
                        toast('Đã lưu cách đăng nhập lại.');
                        return true;
                    } catch (e) {
                        if (!vong.song()) return false;
                        if (mo404(e)) {
                            phanDangNhap.hidden = true;
                            kiemTra();
                            return false;
                        }
                        throw e;
                    }
                });
            phanDangNhap.append(tuDong.dong);
        });
    } else {
        phanDangNhap.hidden = true;
    }

    docCaiDat(phanCauHinh, duongModule(m.id, 'cau-hinh'), j => {
        const cacTruong = docTruongCauHinh(j);
        if (!cacTruong.length) {
            phanCauHinh.hidden = true;
            return;
        }
        phanCauHinh.hidden = false;

        const form = h('form', {
            class: 'ai-bieu-mau ai-cot', autocomplete: 'off',
            'aria-label': 'Cấu hình nhà cung cấp'
        });
        const nhanDien = h('input', {
            type: 'text', name: 'username', autocomplete: 'username',
            'aria-label': 'Mã nhà cung cấp', tabindex: '-1'
        });
        nhanDien.hidden = true;
        nhanDien.readOnly = true;
        nhanDien.value = m.id;

        const cacO = new Map();
        const loi = h('div', { class: 'ai-loi-chu', role: 'alert' });
        loi.hidden = true;

        form.append(nhanDien,
            h('h3', { class: 'ai-tieu-de-nho' }, 'Cấu hình nhà cung cấp'),
            phu('Chỉ điền phần muốn thay đổi. Để trống để giữ giá trị cũ.'));

        for (const truong of cacTruong) {
            const nhan = truong.batBuoc
                ? `${truong.nhan} (bắt buộc)` : truong.nhan;
            const o = h('input', {
                class: 'ai-o',
                type: truong.biMat ? 'password' : 'text',
                name: `ai-cau-hinh-${truong.khoa}`,
                autocomplete: truong.biMat ? 'new-password' : 'off',
                spellcheck: 'false',
                autocapitalize: 'off',
                'aria-label': nhan
            });
            cacO.set(truong.khoa, { o, truong });

            /* Bí mật không hiện giá trị; chỉ nói đã đặt hay chưa đặt. */
            let trangThai;
            if (truong.biMat) {
                trangThai = chuGiaTri(truong.giaTri)
                    ? 'Đã đặt. Để trống để giữ nguyên.'
                    : 'Chưa đặt';
            } else {
                const hienTai = chuGiaTri(truong.giaTri);
                const macDinh = chuGiaTri(truong.macDinh);
                trangThai = hienTai
                    ? `Hiện tại: ${hienTai}`
                    : macDinh
                        ? `Chưa đặt. Mặc định: ${macDinh}`
                        : 'Chưa đặt';
            }

            const dong = h('label', { class: 'ai-truong' },
                h('span', {}, nhan), o, phu(trangThai));
            if (truong.moTa) dong.append(phu(truong.moTa));
            form.append(dong);
        }

        function xoaGiaTri() {
            for (const { o } of cacO.values()) o.value = '';
        }

        const luu = nut('Kiểm tra và lưu', async () => {
            if (!vong.song()) return;
            const cauHinh = Object.create(null);
            for (const [khoa, { o, truong }] of cacO) {
                if (!o.value.trim()) continue;
                cauHinh[khoa] = truong.kieu === 'danh_sach_bi_mat'
                    ? { them: [o.value] }
                    : o.value;
            }
            if (!Object.keys(cauHinh).length) {
                loi.hidden = false;
                loi.textContent = 'Hãy điền giá trị cần thay đổi.';
                cacO.values().next().value?.o.focus();
                return;
            }
            loi.hidden = true;
            luu.textContent = 'Đang kiểm tra…';
            try {
                const kq = await goi(duongModule(m.id, 'cai'), 'POST',
                    { cau_hinh: cauHinh });
                if (!vong.song()) return;
                if (kq?.ok !== true) {
                    loi.hidden = false;
                    loi.textContent = 'Cấu hình chưa được chấp nhận.';
                    return;
                }
                xoaGiaTri();
                x.capHang(m.id, { da_lien_ket: true });
                toast('Đã kiểm tra và lưu cấu hình.');
            } catch (e) {
                if (!vong.song()) return;
                if (mo404(e)) {
                    phanCauHinh.hidden = true;
                    xoaGiaTri();
                    kiemTra();
                } else {
                    loi.hidden = false;
                    loi.textContent = thongBaoLoi(e);
                }
            } finally {
                luu.textContent = 'Kiểm tra và lưu';
                for (const khoa of Object.keys(cauHinh)) {
                    delete cauHinh[khoa];
                }
            }
        }, 'ai-chinh');

        form.addEventListener('submit', e => {
            e.preventDefault();
            luu.click();
        });
        form.append(loi, cum(luu));
        phanCauHinh.append(form);

        vong.khiDon(() => {
            xoaGiaTri();
            nhanDien.value = '';
            cacO.clear();
        });
    });

    kiemTra();
}
