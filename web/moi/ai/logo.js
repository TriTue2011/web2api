const LOGO = new Set([
    'antigravity',
    'chatgpt',
    'claude',
    'claude-cli',
    'google',
    'grok',
    'meta',
    'muse',
    'openaicodex',
    'qwen'
]);

const VIEC_AI = new Set(['chat', 'anh', 'video', 'nhac', 'noi', 'nghe']);

export function lamDuocAI(m) {
    return Array.isArray(m?.cung_cap)
        && m.cung_cap.some(viec => VIEC_AI.has(viec));
}

function tenLogo(module, model) {
    const id = typeof module?.id === 'string' ? module.id : '';
    if (LOGO.has(id)) return id;

    const nhom = typeof module?.nhom?.id === 'string' ? module.nhom.id : '';
    if (LOGO.has(nhom)) return nhom;

    const maModel = typeof model === 'string' ? model : '';
    const tienTo = maModel.split('/')[0];
    if (LOGO.has(tienTo)) return tienTo;
    if (id.startsWith('qwen') || tienTo.startsWith('qwen')
        || maModel.startsWith('qwen')) return 'qwen';

    return '';
}

function chuCaiDau(ten) {
    const chu = String(ten ?? '').trim().match(/[\p{L}\p{N}]/u);
    return chu ? chu[0].toLocaleUpperCase('vi') : '?';
}

export function bieuTuongHang({ ten, module, model, nhan, lop, o } = {}) {
    const chu = chuCaiDau(ten || module?.ten || module?.id || model);
    const logo = tenLogo(module, model);

    function veChu() {
        if (o) {
            const el = document.createElement('span');
            el.className = 'ai-chu-dau';
            el.textContent = chu;
            return el;
        }
        const el = document.createElement('span');
        el.className = `ai-p2-chu-cai ${lop || ''}`.trim();
        el.textContent = chu;
        if (nhan) {
            el.title = nhan;
            el.setAttribute('aria-label', nhan);
        } else {
            el.setAttribute('aria-hidden', 'true');
        }
        return el;
    }

    if (!logo) return veChu();

    const anh = document.createElement('img');
    anh.alt = '';
    anh.src = `./logo/${logo}.svg`;
    anh.style.width = '70%';
    anh.style.height = '70%';
    anh.style.objectFit = 'contain';
    anh.style.display = 'block';
    anh.style.margin = 'auto';

    if (o) {
        anh.addEventListener('error', () => {
            anh.replaceWith(veChu());
        }, { once: true });
        return anh;
    }

    const el = document.createElement('span');
    el.className = `ai-p2-chu-cai ${lop || ''}`.trim();
    if (nhan) {
        el.title = nhan;
        el.setAttribute('aria-label', nhan);
    } else {
        el.setAttribute('aria-hidden', 'true');
    }
    anh.addEventListener('error', () => {
        el.replaceChildren(document.createTextNode(chu));
    }, { once: true });
    el.append(anh);
    return el;
}
