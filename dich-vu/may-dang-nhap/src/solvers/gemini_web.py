# NGUỒN: TriTue2011/chatgpt2api@d879b034fa21 — captcha-solver/src/solvers/gemini_web.py (chép từ c2a, KHÔNG viết lại; đã thay danh tính thật của nhà bằng ví dụ). Chỗ chỉnh cho web2api đánh dấu «# W2A:».
"""Gemini Web (gemini.google.com) capability handlers.

Reuses the persistent Chrome profile from BrowserPool — caller MUST have
already onboarded the profile via gemini_web_login.start_gemini_web_login.

Capabilities (added incrementally — start with chat, expand later):
  • chat(profile, prompt, timeout) → text response
  • generate_image(profile, prompt) → image URL  [Phase B]
  • analyze_image(profile, prompt, image_url) → text  [Phase C]

DOM scraping approach: type into the contenteditable prompt input, click
Send, wait for the response stream to finish, scrape the assistant text.

Gemini's DOM selectors change with A/B tests, so handlers prefer
attribute-based / text-content matchers and fall back to multiple
candidate selectors.
"""

from __future__ import annotations

import asyncio
import json
import logging
import time
from typing import Any

from ..browser_pool import pool

logger = logging.getLogger(__name__)


_GEMINI_HOME = "https://gemini.google.com/app"

# Selectors for the prompt textarea (contenteditable div in Gemini's React UI).
_PROMPT_INPUT_SELECTORS = (
    'div[contenteditable=true][role=textbox]',
    'rich-textarea div[contenteditable=true]',
    '[contenteditable=true].ql-editor',
    'div.text-input-field div[contenteditable=true]',
)

# Selectors for the Send button.
_SEND_BUTTON_SELECTORS = (
    'button[aria-label*="Send"]',
    'button[aria-label*="Gửi"]',
    'button[mat-icon-button][aria-label*="ubmit"]',
    'send-button button',
)

# Selectors for the assistant response container (where text streams in).
_RESPONSE_SELECTORS = (
    'message-content',
    'model-response message-content',
    '.markdown',
    '.model-response-text',
)


async def _start_new_chat(page) -> None:
    """Click 'New chat' on gemini.google.com to clear conversation state
    without paying for a full page.goto round-trip (~5-15s on cold network).

    Strategy (best-effort, never raises):
      1. aria-label match in Vietnamese / English — Gemini A/B-tests labels.
      2. Fallback: client-side replaceState back to /app so the React router
         clears the conversation without an HTTP navigation.
    """
    try:
        clicked = await page.evaluate(
            """() => {
                const clean = s => (s || '').normalize('NFD').replace(/[̀-ͯ]/g, '').toLowerCase();
                const btn = Array.from(document.querySelectorAll('button, a[role=button]')).find(b => {
                    const al = clean(b.getAttribute('aria-label') || '');
                    const tx = clean(b.innerText || '');
                    return al.includes('new chat') || al.includes('cuoc tro chuyen moi')
                        || al.includes('tro chuyen moi') || tx.includes('cuoc tro chuyen moi')
                        || tx.includes('new chat');
                });
                if (!btn) return false;
                btn.click();
                return true;
            }"""
        )
        if clicked:
            await asyncio.sleep(0.8)
            return
        # SPA fallback: rewrite URL + dispatch popstate so Angular router rebuilds /app.
        await page.evaluate(
            """() => {
                if (location.pathname !== '/app') {
                    history.replaceState(null, '', '/app');
                    window.dispatchEvent(new PopStateEvent('popstate'));
                }
            }"""
        )
        await asyncio.sleep(0.5)
    except Exception as exc:
        logger.debug("gemini_web: _start_new_chat best-effort failed: %s", exc)


async def _wait_for_ready(page, timeout: int = 30) -> None:
    """Wait for the Gemini app to hydrate (prompt input visible)."""
    deadline = time.time() + timeout
    while time.time() < deadline:
        ready = await page.evaluate("""
            () => {
                const ces = Array.from(document.querySelectorAll('[contenteditable=true]'));
                return ces.some(e => e.offsetWidth > 200 && e.offsetHeight > 0);
            }
        """)
        if ready:
            return
        await asyncio.sleep(0.5)
    raise RuntimeError(f"Gemini app didn't hydrate within {timeout}s")


async def _inject_prompt(page, prompt: str) -> None:
    """Click into the Quill (ql-editor) prompt input + type via keyboard.

    Gemini uses Quill which listens to real keyboard events (not Slate's
    beforeinput). The InputEvent trick we use for Flow's Slate editor
    leaves Quill's internal data model empty — Send button stays
    disabled and submit fires with empty text.

    Sequence:
      1. JS focus + caret placement (works through overlays).
      2. Playwright locator.click() to give Quill a real focus event.
      3. page.keyboard.type — keystrokes that Quill registers.
    """
    # JS focus first (immune to overlays, guarantees the right element).
    ok = await page.evaluate(
        """() => {
            const ces = Array.from(document.querySelectorAll('[contenteditable=true]'));
            const target = ces
                .map(e => ({e, w: e.offsetWidth, h: e.offsetHeight}))
                .filter(x => x.w > 200 && x.h > 0)
                .sort((a, b) => (b.w * b.h) - (a.w * a.h))[0];
            if (!target) return false;
            target.e.focus();
            const sel = window.getSelection();
            const range = document.createRange();
            range.selectNodeContents(target.e);
            range.collapse(false);
            sel.removeAllRanges();
            sel.addRange(range);
            return true;
        }"""
    )
    if not ok:
        raise RuntimeError("Could not find/focus Gemini prompt input")

    # Real mouse click to activate Quill's event listeners.
    try:
        await page.locator("rich-textarea div[contenteditable=true], div[contenteditable=true][role=textbox]").first.click(timeout=5000)
    except Exception as exc:
        logger.warning("gemini_web: mouse click into prompt failed: %s — keys may go to wrong target", str(exc)[:120])

    # Inject the prompt via native insertText command.
    # This is instant and triggers Quill's document listeners properly.
    injected = await page.evaluate(
        """(text) => {
            const ces = Array.from(document.querySelectorAll('[contenteditable=true]'));
            const target = ces
                .map(e => ({e, w: e.offsetWidth, h: e.offsetHeight}))
                .filter(x => x.w > 200 && x.h > 0)
                .sort((a, b) => (b.w * b.h) - (a.w * a.h))[0];
            if (!target) return false;
            target.e.focus();
            
            // Clear existing text first
            document.execCommand('selectAll', false, null);
            document.execCommand('delete', false, null);
            
            // Use execCommand to insert the entire text instantly
            return document.execCommand('insertText', false, text);
        }""",
        prompt,
    )
    if not injected:
        logger.warning("gemini_web: execCommand('insertText') failed, falling back to keyboard.type")
        await page.keyboard.type(prompt, delay=0)
    await asyncio.sleep(0.4)


async def _click_send(page) -> bool:
    """Click the Send button — try multiple selectors, fall back to
    JS-dispatched click on any aria-label-marked submit button."""
    for sel in _SEND_BUTTON_SELECTORS:
        try:
            loc = page.locator(sel).first
            await loc.click(timeout=4000)
            logger.info("gemini_web: clicked send via %s", sel)
            return True
        except Exception:
            continue
    # JS fallback — find any button with aria-label containing Send/Gửi
    clicked = await page.evaluate("""
        () => {
            const btn = Array.from(document.querySelectorAll('button')).find(b => {
                const al = (b.getAttribute('aria-label') || '').toLowerCase();
                return /send|gửi|submit/.test(al);
            });
            if (!btn) return false;
            btn.click();
            return true;
        }
    """)
    if clicked:
        logger.info("gemini_web: clicked send via JS fallback")
        return True
    return False


# W2A: A3/A4/B6/B7 — chờ lượt trả lời VỪA GỬI kết thúc bằng tín hiệu của
# giao diện (nút Dừng/tiến trình biến mất sau khi đã thấy đang sinh, hoặc
# nút hành động dưới câu trả lời hiện ra), không đoán bằng chữ đứng yên và
# không dò từ khoá trong nội dung: «Critical thinking.» là câu trả lời thật.
# Phần tử trạng thái (progressbar/aria-busy/role=status) đọc riêng, không
# trộn vào chữ trả lời. Hết giờ chưa xác nhận xong thì báo lỗi, không trả
# đoạn dở và không kèm nội dung riêng trong câu lỗi.
_DOC_LUOT = """() => {
    // Giữ đủ selector dự phòng bản cũ từng hỗ trợ: giao diện có thể chỉ vẽ
    // câu trả lời bằng .model-response-text/.markdown/response-content mà
    // không có model-response/message-content.
    // Xét MỌI selector rồi chọn phần tử đứng sau cùng trong trang: lượt cũ
    // vẽ bằng model-response còn lượt mới chỉ có .markdown thì dừng ở
    // selector đầu tiên có phần tử sẽ luôn thấy lượt cũ. Phần tử lồng nhau
    // (message-content/.markdown trong model-response) chỉ lấy phần tử
    // ngoài cùng, rồi mới gắn định danh ở dưới.
    const ung_vien = [];
    for (const sel of ['model-response', 'message-content',
                       '.model-response-text', '.markdown',
                       '[data-test-id="response-content"]',
                       '.conversation-container .response']) {
        for (const e of document.querySelectorAll(sel)) {
            if (!ung_vien.some(x => x.e === e)) ung_vien.push({e, sel});
        }
    }
    const luots = ung_vien.filter(x => !ung_vien.some(
        y => y.e !== x.e && y.e.contains(x.e)));
    luots.sort((a, b) => (a.e.compareDocumentPosition(b.e)
        & Node.DOCUMENT_POSITION_FOLLOWING) ? -1 : 1);
    const cuoi_obj = luots.length ? luots[luots.length - 1] : null;
    const cuoi = cuoi_obj ? cuoi_obj.e : null;
    const sel_dung = cuoi_obj ? cuoi_obj.sel : '';
    // Định danh riêng của lượt cuối, gắn ngay trên phần tử: vòng chờ bám
    // định danh này để biết lượt vừa gửi đã xuất hiện, không suy từ chữ
    // đổi hay số lượng lượt (lượt cũ sửa chữ không thành lượt mới).
    if (cuoi && !cuoi.__w2a_luot) {
        window.__w2a_dem_luot = (window.__w2a_dem_luot || 0) + 1;
        cuoi.__w2a_luot = window.__w2a_dem_luot;
    }
    let text = '';
    if (cuoi) {
        const cac_sel = ['message-content', '.model-response-text', '.markdown',
                         '[data-test-id="response-content"]'];
        const trang_thai = '[role="status"], [role="progressbar"], [aria-busy="true"]';
        // Chỉ đọc cả lượt khi không có vùng chữ riêng, tránh lẫn chữ nút.
        const co_vung_chu = cuoi.querySelector(cac_sel.join(','));
        const ban = cuoi.cloneNode(true);
        ban.querySelectorAll(trang_thai).forEach(e => e.remove());
        ban.style.cssText = 'position:fixed;left:-10000px;top:0;width:800px;'
            + 'opacity:0;pointer-events:none;';
        document.body.appendChild(ban);
        if (!co_vung_chu) {
            text = (ban.innerText || '').trim();
        } else {
            // Vùng đầu có thể rỗng sau khi bỏ trạng thái: thử tiếp trong cùng lượt.
            for (const sel of cac_sel) {
                for (const mc of ban.querySelectorAll(sel)) {
                    text = (mc.innerText || '').trim();
                    if (text) break;
                }
                if (text) break;
            }
        }
        ban.remove();
    }
    const nut_dung = Array.from(document.querySelectorAll('button')).some(b => {
        const nhan = (b.getAttribute('aria-label') || '').toLowerCase();
        return b.offsetParent !== null && (nhan.includes('stop') || nhan.includes('dừng'));
    });
    // Selector dự phòng có thể là phần tử chữ thuần, nút hành động/trạng thái
    // nằm ở phần tử cha: xét cả cha, nhưng chỉ khi cha chứa đúng một lượt
    // (cha là cả cuộc trò chuyện thì nút Copy của lượt cũ không tính).
    const cha = cuoi && cuoi.parentElement &&
        cuoi.parentElement.querySelectorAll(sel_dung).length === 1
        ? cuoi.parentElement : null;
    const vung = cuoi ? [cuoi, cha].filter(Boolean) : [];
    const trang_thai = vung.some(v => v.querySelector &&
        v.querySelector('[role="progressbar"], [aria-busy="true"]'));
    const nut_hanh_dong = vung.some(v => v.querySelectorAll && Array.from(
        v.querySelectorAll('button')).some(b => {
            const nhan = (b.getAttribute('aria-label') || '').toLowerCase();
            return b.offsetParent !== null && /copy|sao chép|like|thích|share|chia sẻ/.test(nhan);
        }));
    return {text, so_luot: luots.length,
            dinh_danh: cuoi ? cuoi.__w2a_luot : null,
            dang_sinh_luot: trang_thai, nut_dung, nut_hanh_dong};
}"""


async def _dau_luot(page) -> dict:
    """Chụp lượt trả lời cuối TRƯỚC khi gửi, để vòng chờ bám đúng lượt mới."""
    try:
        dau = await page.evaluate(_DOC_LUOT)
        if isinstance(dau, dict):
            return dau
    except Exception:  # noqa: BLE001 - không chụp được thì vòng chờ tự bám
        pass
    return {"text": "", "so_luot": 0}


async def _wait_for_response_complete(page, timeout: int = 90, truoc: dict | None = None) -> str:
    """Chờ lượt trả lời vừa gửi xong hẳn rồi trả chữ của lượt đó.

    ``truoc`` là dấu lượt chụp trước khi gửi (``_dau_luot``): lượt mới
    nhận diện bằng định danh gắn trên phần tử, chữ của lượt cũ không bao
    giờ được trả thay. Chỉ trả khi lượt mới có chữ, không còn dấu đang
    sinh của chính lượt đó, VÀ có tín hiệu hoàn tất dương tính của lượt
    đó: đã thấy lượt này đang sinh rồi dừng, hoặc nút hành động dưới câu
    trả lời của lượt này đã hiện. Thiếu tín hiệu thì chờ tới hết giờ rồi
    báo lỗi, không kèm đoạn dở.
    """
    truoc = truoc or {"text": "", "so_luot": 0, "dinh_danh": None}
    deadline = time.time() + timeout
    last_text = ""
    stable_count = 0
    da_sinh = False
    while time.time() < deadline:
        await asyncio.sleep(0.4)
        trang_thai = await page.evaluate(_DOC_LUOT)
        if not isinstance(trang_thai, dict):
            continue
        text = trang_thai.get("text") or ""
        dinh_danh = trang_thai.get("dinh_danh")
        luot_moi = dinh_danh is not None and dinh_danh != truoc.get("dinh_danh")
        # Nút Dừng là của khung soạn, không nằm trong lượt; chỉ tính nó
        # cho lượt này khi lượt mới đã xuất hiện, trạng thái trong lượt
        # thì luôn là của lượt cuối đang đọc.
        dang_sinh = bool(trang_thai.get("dang_sinh_luot")) \
            or (luot_moi and bool(trang_thai.get("nut_dung")))
        if luot_moi and dang_sinh:
            da_sinh = True
        xong = not dang_sinh and (da_sinh or bool(trang_thai.get("nut_hanh_dong")))
        if not (luot_moi and text and xong):
            stable_count = 0
            last_text = text if luot_moi else ""
            continue
        if text == last_text:
            stable_count += 1
            if stable_count >= 2:
                return text
        else:
            stable_count = 0
            last_text = text
    raise RuntimeError(f"Gemini didn't finish a response within {timeout}s")


async def _activate_tool(page, tool_name: str) -> bool:
    """Open the '+' (Thêm tệp) menu and click a tool by Vietnamese name.

    Gemini Free's image gen / canvas / deep research are NOT
    auto-detected from natural language — they're TOOLS that must
    be activated from the composer's + menu BEFORE typing the prompt.
    After activation a chip ('Hình ảnh' / ...) appears below
    the input to confirm the mode.

    Tool names (case-insensitive substring match):
      'Tạo hình ảnh'   → image generation (Imagen)
      'Canvas'         → canvas mode
      'Deep Research'  → deep research mode
      'Tải tệp lên'    → upload file (also works via input[type=file])
    """
    # 1. Open + menu via Playwright real mouse click.
    # Gemini renames this button across versions: 'Thêm tệp' (old) →
    # 'Nội dung tải lên và công cụ' (current 2026-05) → may change again.
    # Match by Vietnamese/English keywords in the aria-label.
    plus_selectors = [
        'button[aria-label*="Nội dung tải lên"]',
        'button[aria-label*="công cụ"]',
        'button[aria-label="Thêm tệp"]',
        'button[aria-label*="Add file"]',
        'button[aria-label*="Upload"]',
        'button[aria-label*="Attach"]',
        'button[aria-label*="Tools"]',
    ]
    plus_opened = False
    try:
        opened = await page.evaluate(
            """() => {
                const clean = (str) => (str || '').normalize("NFD").replace(/[\u0300-\u036f]/g, "").toLowerCase();
                const btn = Array.from(document.querySelectorAll('button')).find(b => {
                    const al = clean(b.getAttribute('aria-label') || '');
                    return al.includes('tai len') || al.includes('cong cu') || al.includes('them tep') 
                        || al.includes('add file') || al.includes('upload') || al.includes('attach') 
                        || al.includes('tools') || al.includes('plus');
                });
                if (!btn) return false;
                btn.click();
                return true;
            }"""
        )
        if opened:
            logger.info("gemini_web: opened + menu via JS click")
            plus_opened = True
    except Exception as exc:
        logger.warning("gemini_web: plus menu JS click failed: %s", exc)

    if not plus_opened:
        for sel in plus_selectors:
            try:
                await page.locator(sel).first.click(timeout=3000)
                logger.info("gemini_web: opened + menu via %s", sel)
                plus_opened = True
                break
            except Exception as e:
                logger.warning("gemini_web: plus selector %s failed: %s", sel, str(e)[:150])
                continue
    if not plus_opened:
        labels = await page.evaluate(
            """() => {
                return Array.from(document.querySelectorAll('button'))
                    .map(b => `aria-label: "${b.getAttribute('aria-label') || ''}", text: "${(b.innerText || '').trim()}"`)
                    .filter(t => t);
            }"""
        )
        logger.warning("gemini_web: open + menu — no selector matched. Available buttons: %s", json.dumps(labels, ensure_ascii=False))
        return False

    # 2. Wait for Angular Material menu to render (cdk-overlay-pane).
    for _ in range(20):
        await asyncio.sleep(0.2)
        pane_visible = await page.evaluate(
            """() => {
                const pane = document.querySelector('.cdk-overlay-pane, [role=menu], mat-menu-content');
                return !!(pane && pane.offsetWidth > 0);
            }"""
        )
        if pane_visible:
            break

    # 3. Click menu item via Playwright (real click — JS .click() doesn't
    #    trigger the Angular Material item ripple/selection consistently).
    selectors = [
        f'.cdk-overlay-pane button:has-text("{tool_name}")',
        f'.cdk-overlay-pane [role=menuitem]:has-text("{tool_name}")',
        f'[role=menu] button:has-text("{tool_name}")',
        f'[role=menu] [role=menuitem]:has-text("{tool_name}")',
        f'mat-menu-content button:has-text("{tool_name}")',
        f'button:has-text("{tool_name}")',
    ]
    for sel in selectors:
        try:
            await page.locator(sel).first.click(timeout=2500)
            logger.info("gemini_web: activated tool '%s' via %s", tool_name, sel)
            await asyncio.sleep(0.8)
            return True
        except Exception:
            continue

    # 4. JS fallback with full mouse event sequence.
    clicked = await page.evaluate(
        """(name) => {
            const clean = (str) => (str || '').normalize("NFD").replace(/[\u0300-\u036f]/g, "").toLowerCase();
            const t = clean(name);
            const items = Array.from(document.querySelectorAll(
                '.cdk-overlay-pane button, .cdk-overlay-pane [role=menuitem], '
                + '[role=menu] button, [role=menu] [role=menuitem], '
                + 'button[mat-menu-item], .mat-mdc-menu-item'
            ));
            for (const el of items) {
                if (el.offsetWidth === 0) continue;
                if (clean(el.innerText || '').includes(t)) {
                    const r = el.getBoundingClientRect();
                    const opts = {bubbles:true, cancelable:true, clientX: r.left+r.width/2, clientY: r.top+r.height/2, button:0};
                    el.dispatchEvent(new PointerEvent('pointerdown', opts));
                    el.dispatchEvent(new MouseEvent('mousedown', opts));
                    el.dispatchEvent(new PointerEvent('pointerup', opts));
                    el.dispatchEvent(new MouseEvent('mouseup', opts));
                    el.click();
                    return (el.innerText || '').slice(0, 60);
                }
            }
            // Diagnostic: log all visible menu items so future failures know what's there.
            const visible = Array.from(document.querySelectorAll('.cdk-overlay-pane button, .cdk-overlay-pane [role=menuitem]'))
                .filter(e => e.offsetWidth > 0)
                .map(e => (e.innerText || '').slice(0, 40).trim())
                .filter(t => t);
            return '__DEBUG__:' + JSON.stringify(visible);
        }""",
        tool_name,
    )
    if clicked and not clicked.startswith('__DEBUG__'):
        logger.info("gemini_web: activated tool '%s' via JS fallback (%s)", tool_name, clicked)
        await asyncio.sleep(0.8)
        return True
    if clicked.startswith('__DEBUG__'):
        logger.warning("gemini_web: tool '%s' not found. Menu had: %s",
                        tool_name, clicked[len('__DEBUG__:'):])
    return False


async def _wait_for_image(page, timeout: int = 120) -> list[str]:
    """Poll the latest message-content for <img> tags, return their URLs.

    Gemini renders generated images as <img src="..."> inside the last
    assistant response. Image gen typically takes 15-40s after submit.
    """
    deadline = time.time() + timeout
    while time.time() < deadline:
        await asyncio.sleep(2.0)
        urls = await page.evaluate(
            """() => {
                // Find the LAST assistant response container.
                const candidates = [
                    'message-content',
                    '.model-response-text',
                    '.markdown',
                    '[data-test-id="response-content"]',
                    'model-response',
                    '.conversation-container .response',
                ];
                let lastResponse = null;
                for (const sel of candidates) {
                    const nodes = document.querySelectorAll(sel);
                    if (nodes.length > 0) { lastResponse = nodes[nodes.length - 1]; break; }
                }
                if (!lastResponse) return [];
                // Extract <img> URLs, filtering out tiny icons (< 100px).
                return Array.from(lastResponse.querySelectorAll('img'))
                    .filter(img => {
                        const src = img.src || '';
                        const isIcon = src.includes('google.com/maps') || src.includes('favicon') || img.closest('.avatar') || img.closest('user-avatar') || img.classList.contains('avatar') || img.className.includes('icon');
                        if (isIcon) return false;
                        return img.naturalWidth >= 100 || img.naturalHeight >= 100 || img.width >= 100 || src.includes('googleusercontent.com') || src.startsWith('data:image/');
                    })
                    .map(img => img.src)
                    .filter(src => src && (src.startsWith('http') || src.startsWith('data:image/') || src.startsWith('blob:')));
            }"""
        )
        if urls and len(urls) > 0:
            return urls
    return []


def _anh_dung_duoc(url: str) -> bool:
    """Ảnh trả cho khách phải là URL http(s) hoặc data ảnh CÓ dữ liệu."""
    if url.startswith(("http://", "https://")):
        return True
    if url.startswith("data:image/") and "," in url:
        return bool(url.split(",", 1)[1].strip())
    return False


async def generate_image(
    profile: str,
    prompt: str,
    count: int = 1,
    timeout: int = 120,
    headless: bool = False,
) -> dict[str, Any]:
    """Generate image(s) via gemini.google.com (Imagen).

    Workflow (confirmed via real Gemini Web UI):
      1. Click + menu → activate 'Tạo hình ảnh' tool (badge appears)
      2. Type prompt → Send
      3. Wait for <img> tags in the response container

    Without step 1 Gemini just chats back the description — doesn't
    actually generate. count parameter is appended to the prompt as
    a hint to Imagen.

    Returns:
        {"images": [{"url", "mime"}, ...], "count": int, "elapsed_ms": int}
    """
    full_prompt = f"{prompt} ({count} ảnh)" if count > 1 else prompt

    started = time.time()
    async with pool.page(profile=profile, headless=headless) as page:
        if not page.url.endswith("gemini.google.com/app"):
            await page.goto(_GEMINI_HOME, wait_until="domcontentloaded", timeout=30_000)
        await _wait_for_ready(page, timeout=30)

        # 1. Activate the image tool from the + menu.
        activated = await _activate_tool(page, "Tạo hình ảnh")
        if not activated:
            raise RuntimeError(
                "Không bật được tool 'Tạo hình ảnh' (account có thể chưa có Imagen)"
            )

        # 2. Type prompt + send.
        await _inject_prompt(page, full_prompt)
        await asyncio.sleep(0.4)
        sent = await _click_send(page)
        if not sent:
            raise RuntimeError("Could not click Gemini Send button")

        urls = await _wait_for_image(page, timeout=timeout)
        if not urls:
            try:
                import os
                os.makedirs("/data/debug", exist_ok=True)
                await page.screenshot(path="/data/debug/gemini_error.png")
                html = await page.content()
                with open("/data/debug/gemini_error.html", "w", encoding="utf-8") as f:
                    f.write(html)
                logger.info("gemini_web: saved debug screenshot and HTML to /data/debug/")
            except Exception as e:
                logger.warning("gemini_web: failed to take error debug info: %s", e)

            text = await page.evaluate(
                """() => {
                    const n = document.querySelectorAll('message-content');
                    if (!n.length) return '';
                    return (n[n.length-1].innerText || '').slice(0, 300);
                }"""
            )
            raise RuntimeError(
                f"Không có ảnh sinh trong {timeout}s. Gemini có thể từ chối: {text!r}"
            )

        converted_urls = []
        for url in urls:
            if url.startswith("blob:"):
                try:
                    data_uri = await page.evaluate(f"""async () => {{
                        const img = document.querySelector(`img[src="{url}"]`);
                        if (!img) throw new Error("Img element not found");
                        const canvas = document.createElement('canvas');
                        canvas.width = img.naturalWidth || img.width || 1024;
                        canvas.height = img.naturalHeight || img.height || 1024;
                        const ctx = canvas.getContext('2d');
                        ctx.drawImage(img, 0, 0, canvas.width, canvas.height);
                        return canvas.toDataURL('image/jpeg', 0.95);
                    }}""")
                    converted_urls.append(data_uri)
                except Exception as e:
                    # URL blob: chỉ dùng được trong trình duyệt đã tạo nó;
                    # giữ lại là trả ảnh hỏng cho khách ngoài trình duyệt.
                    logger.warning("gemini_web: failed to convert blob URL: %s", e)
            else:
                converted_urls.append(url)
        # Chỉ đếm ảnh khách ngoài trình duyệt dùng được: data ảnh phải có
        # dữ liệu thật (``data:,``/``data:image/png;base64,`` là rỗng),
        # URL phải là http(s); blob chưa chuyển được đã bị loại ở trên.
        converted_urls = [u for u in converted_urls if _anh_dung_duoc(u)]
        if not converted_urls:
            raise RuntimeError("Gemini sinh ảnh nhưng không chuyển được ảnh nào sang dữ liệu dùng được")
        
        # Detect mime from URL prefix.
        images = []
        for url in converted_urls:
            if url.startswith("data:image/"):
                mime = url.split(";", 1)[0].replace("data:", "")
            else:
                mime = "image/jpeg"  # googleusercontent CDN serves JPEG
            images.append({"url": url, "mime": mime})

        return {
            "images": images,
            "count": len(images),
            "elapsed_ms": int((time.time() - started) * 1000),
        }


# Câu Gemini từ chối vì THIẾU tiện ích YouTube Music (điều kiện tài khoản, không
# phải lỗi tạm). Bắt sớm để khỏi chờ hết giờ rồi mới báo timeout mơ hồ. Các biến
# thể đo thật 31/07: "cần kết nối với YouTube Music", "bạn cần đồng ý với các
# điều khoản và điều kiện của YouTube Music". Bắt bằng: có "youtube music" VÀ
# một từ khoá kích hoạt (kết nối/đồng ý/điều khoản/bật/connect/enable/terms/agree).
_YTMUSIC_KICH_HOAT = ("kết nối", "ket noi", "đồng ý", "dong y", "điều khoản",
                      "dieu khoan", "bật", "kích hoạt", "connect", "enable",
                      "terms", "agree", "sign in", "đăng nhập")


def _la_can_ytmusic(text: str) -> bool:
    low = (text or "").lower()
    return "youtube music" in low and any(k in low for k in _YTMUSIC_KICH_HOAT)


async def _wait_for_music(page, timeout: int = 220) -> str:
    """Chờ THẺ NHẠC (Lyria), trả URL mp4. Ném RuntimeError nếu Gemini báo cần bật
    tiện ích YouTube Music (bắt sớm, không chờ hết giờ).

    Đo thật trên gemini.google.com 31/07/2026: gõ "tạo bản nhạc …" rồi gửi
    (không cần bật tool), ~100s sau hiện <video> ~420×420 src
    `contribution.usercontent.google.com/download?c=…` = mp4 (audio + bìa động).
    NHƯNG tài khoản CHƯA kết nối YouTube Music thì trả lời "Trước tiên, bạn cần
    kết nối với YouTube Music để bật tiện ích này." — cần chủ máy bật tay.
    """
    deadline = time.time() + timeout
    while time.time() < deadline:
        await asyncio.sleep(4.0)
        got = await page.evaluate(
            """() => {
                for (const v of document.querySelectorAll('video')) {
                    const s = v.src || '';
                    if (s && /usercontent\\.google\\.com\\/download|contribution\\.usercontent/.test(s)) {
                        return {src: s};
                    }
                }
                const mc = document.querySelectorAll('message-content');
                const txt = mc.length ? (mc[mc.length-1].innerText || '') : '';
                return {src: '', text: txt.slice(0, 300)};
            }"""
        )
        if got.get("src"):
            return got["src"]
        if _la_can_ytmusic(got.get("text") or ""):
            raise RuntimeError(
                "Tài khoản Gemini này CHƯA kết nối YouTube Music nên chưa tạo được "
                "nhạc. Chủ máy cần vào gemini.google.com bằng tài khoản đó, bật/"
                "kết nối tiện ích YouTube Music một lần, rồi thử lại.")
    return ""


async def generate_music(
    profile: str,
    prompt: str,
    timeout: int = 240,
    headless: bool = False,
) -> dict[str, Any]:
    """Tạo NHẠC qua gemini.google.com (Lyria) — trả về mp4 (audio + bìa động).

    Vì sao phải đi trình duyệt: công cụ nhạc Lyria CHỈ giao diện web kích hoạt
    được; qua HTTP API model chỉ trả chữ hoặc bịa link (đo thật 31/07). Web tự
    nhận ý "tạo nhạc" từ câu, không cần bật tool như ảnh.

    Trả: {"video": {"b64": "data:video/mp4;base64,…", "url": <cdn>, "title": …},
          "elapsed_ms": int}. Ném RuntimeError nếu web từ chối / quá giờ.
    """
    # PHẢI bắt đầu bằng "Tạo nhạc" — đây là điểm mấu chốt (chủ máy chỉ 31/07).
    # Đo thật: prompt bắt đầu "Tạo một bản nhạc…" → Gemini SINH nhạc (ra thẻ mp4);
    # prompt bắt đầu "một bản nhạc…" / "nhạc lofi…" → Gemini hiểu là PHÁT nhạc,
    # gạ kết nối YouTube Music. Chỉ cần neo động từ "tạo" ở đầu là hết. KHÔNG liên
    # quan model Lyria hay tiện ích gì — Flash/Lite thường tự sinh được.
    p = (prompt or "").strip()
    if not p.lower().startswith(("tạo", "tao", "sáng tác", "sang tac", "viết nhạc")):
        p = "Tạo một bản nhạc: " + p
    prompt = p

    started = time.time()
    async with pool.page(profile=profile, headless=headless) as page:
        if not page.url.endswith("gemini.google.com/app"):
            await page.goto(_GEMINI_HOME, wait_until="domcontentloaded", timeout=30_000)
        await _wait_for_ready(page, timeout=30)

        await _inject_prompt(page, prompt)
        await asyncio.sleep(0.4)
        if not await _click_send(page):
            raise RuntimeError("Không bấm được nút Gửi của Gemini")

        src = await _wait_for_music(page, timeout=timeout)
        if not src:
            text = await page.evaluate(
                """() => {
                    const n = document.querySelectorAll('message-content');
                    return n.length ? (n[n.length-1].innerText || '').slice(0, 300) : '';
                }"""
            )
            raise RuntimeError(f"Không có nhạc sinh trong {timeout}s. Gemini có thể "
                               f"từ chối: {text!r}")

        # Tải mp4 NGAY TRONG TRANG (có cookie phiên) → data URL base64.
        title = await page.evaluate(
            """() => {
                const n = document.querySelectorAll('message-content');
                const t = n.length ? (n[n.length-1].innerText || '') : '';
                return t.slice(0, 80).replace(/\\n/g, ' ').trim();
            }"""
        )
        # Tải mp4 bằng REQUEST CONTEXT của trình duyệt (page.context.request):
        # nó chia sẻ cookie phiên VÀ không vướng CORS như fetch() trong trang.
        # Đo thật 31/07: fetch() trong trang trả blob RỖNG vì file nằm ở
        # contribution.usercontent.google.com (chéo miền với gemini.google.com).
        b64 = await _tai_mp4(page, src)

        return {
            "video": {"b64": b64, "url": src, "title": title or "Bản nhạc"},
            "elapsed_ms": int((time.time() - started) * 1000),
        }


async def _tai_mp4(page, src: str) -> str:
    """Tải MP4 qua request context, trả data URL; rỗng/lỗi thì ném lỗi.

    Context được pool giữ nóng và tái sử dụng (``BrowserPool.page``/
    ``get`` giữ entry trong ``_contexts``), nên phản hồi phải được
    ``dispose()`` ở mọi đường, không thì thân mỗi MP4 ở lại bộ nhớ của
    APIRequestContext (A7). Nhật ký chỉ ghi mã HTTP/loại lỗi, không ghi
    nguyên ngoại lệ (có thể kèm URL có chữ ký hay nội dung riêng).
    """
    import base64 as _b64

    resp = None
    try:
        resp = await page.context.request.get(src, timeout=90_000)
        body = await resp.body() if resp.ok else None
    except Exception as exc:  # noqa: BLE001 - đổi thành lỗi an toàn cho khách
        logger.warning("gemini_web music: tải mp4 lỗi %s", type(exc).__name__)
        raise RuntimeError(
            f"Gemini sinh nhạc nhưng không tải được mp4 ({type(exc).__name__})"
        ) from None
    else:
        if not resp.ok:
            logger.warning("gemini_web music: tải mp4 HTTP %s", resp.status)
            raise RuntimeError(
                f"Gemini sinh nhạc nhưng không tải được mp4 (HTTP {resp.status})")
        if not body:
            raise RuntimeError(
                "Gemini sinh nhạc nhưng không tải được mp4 (thân phản hồi rỗng)")
        logger.info("gemini_web music: tải mp4 %d bytes", len(body))
        return "data:video/mp4;base64," + _b64.b64encode(body).decode()
    finally:
        if resp is not None:
            try:
                await resp.dispose()
            except Exception:  # noqa: BLE001 - giải phóng best-effort
                pass


async def _tai_anh_cong_khai(image: str) -> tuple[bytes, str]:
    """Tải ảnh từ URL công khai, kiểm + ghim IP ở mọi chặng chuyển hướng.

    Mỗi chặng dùng một ``httpx.AsyncClient`` MỚI: URL đã ghim IP nên httpx
    chọn cookie theo IP, không theo Host gốc — hai tên miền dùng chung IP
    thì cookie miền thứ nhất đặt sẽ bị gửi sang miền thứ hai nếu dùng chung
    một client. Ảnh công khai không cần cookie, nên không gửi cookie nào.
    Tên miền trả nhiều IP công khai thì thử lần lượt khi IP trước không kết
    nối được.
    """
    from urllib.parse import urljoin

    import httpx

    from ..workspaces import ghim_cac_dich_cong_khai

    # Some CDNs (Wikipedia, etc) reject default httpx UA — send a
    # browser-like UA so downloads don't 403.
    headers = {
        "User-Agent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) "
                      "AppleWebKit/537.36 (KHTML, like Gecko) "
                      "Chrome/130.0.0.0 Safari/537.36",
        "Accept": "image/avif,image/webp,image/png,image/*,*/*;q=0.8",
    }
    dich = image
    for _ in range(6):
        # Ghim kết nối vào IP đã kiểm công khai (kèm Host/SNI gốc): kiểm DNS
        # xong rồi để httpx tự phân giải lại là mở khe DNS đổi đáp án giữa
        # kiểm và kết nối, ở mọi chặng.
        loi_ket_noi = None
        for url_ghim, host_header, sni in await ghim_cac_dich_cong_khai(dich):
            try:
                # trust_env=False: proxy trong biến môi trường sẽ tự phân
                # giải lại tên miền và kết nối tới đích chưa kiểm, phá
                # ghim IP ở trên; kết nối phải đi thẳng tới IP đã kiểm.
                async with httpx.AsyncClient(timeout=30, follow_redirects=False,
                                             trust_env=False,
                                             headers=headers) as client:
                    r = await client.get(
                        url_ghim,
                        headers={"Host": host_header},
                        extensions={"sni_hostname": sni} if sni else {},
                    )
                break
            except (httpx.ConnectError, httpx.ConnectTimeout) as exc:
                loi_ket_noi = exc
        else:
            raise loi_ket_noi
        if r.status_code in (301, 302, 303, 307, 308) and r.headers.get("location"):
            dich = urljoin(dich, r.headers["location"])
            continue
        r.raise_for_status()
        mime = (r.headers.get("content-type") or "image/png").split(";")[0].strip()
        return r.content, mime
    raise ValueError("URL ảnh chuyển hướng quá nhiều lần")


async def analyze_image(
    profile: str,
    image: str,
    prompt: str = "Phân tích nội dung ảnh này một cách chi tiết.",
    timeout: int = 120,
    headless: bool = False,
) -> dict[str, Any]:
    """Upload an image to gemini.google.com and ask a question about it.

    Args:
        image: either a `data:image/<mime>;base64,<...>` data URL or an
               https URL to an image. The captcha-solver downloads it
               and uploads it to Gemini.
        prompt: text question to ask alongside the image.

    Returns:
        {"text": <Gemini's analysis>, "elapsed_ms": int}
    """
    import base64
    import os
    import tempfile

    # 1. Resolve image → temp file on disk (Playwright set_input_files
    #    requires a real path).
    if image.startswith("data:"):
        header, b64 = image.split(",", 1)
        mime = header.split(";")[0].replace("data:", "")
        data = base64.b64decode(b64)
    elif image.startswith(("http://", "https://")):
        # Chỉ tải từ địa chỉ công khai: URL nội bộ tải được ở đây sẽ bị đính
        # kèm vào phiên Gemini và gửi ra ngoài. Kiểm đích ban đầu VÀ từng
        # lần chuyển hướng bằng cùng chính sách với workspace.
        data, mime = await _tai_anh_cong_khai(image)
    else:
        raise ValueError("image must be data: URL or http(s) URL")

    ext = mime.split("/")[1] if "/" in mime else "png"
    tmp = tempfile.NamedTemporaryFile(suffix=f".{ext}", delete=False)
    tmp.write(data)
    tmp.close()

    started = time.time()
    try:
        async with pool.page(profile=profile, headless=headless) as page:
            if not page.url.endswith("gemini.google.com/app"):
                await page.goto(_GEMINI_HOME, wait_until="domcontentloaded", timeout=30_000)
            await _wait_for_ready(page, timeout=30)

            # 2. Gemini's file input is created LAZILY by the + menu's
            #    'Tải tệp lên' / 'Thêm ảnh và tệp' items — it doesn't
            #    exist in the DOM at page load. We use Playwright's
            #    expect_file_chooser to intercept the native file dialog
            #    that opens when we click the menu item, then upload via
            #    that chooser (works even when the underlying <input>
            #    never makes it into the visible DOM).
            try:
                async with page.expect_file_chooser(timeout=15_000) as fc_info:
                    activated = await _activate_tool(page, "Tải tệp lên")
                    if not activated:
                        # Some Gemini builds label it 'Thêm ảnh và tệp'.
                        activated = await _activate_tool(page, "Thêm ảnh")
                file_chooser = await fc_info.value
                await file_chooser.set_files(tmp.name)
                logger.info("gemini_web: uploaded image %s (mime=%s) via file chooser",
                            tmp.name, mime)
            except Exception as exc:
                # Fall back: maybe the input IS in the DOM after we open
                # the + menu. Try direct set_input_files.
                logger.warning("gemini_web: file_chooser flow failed (%s) — trying direct input", str(exc)[:120])
                try:
                    await page.locator('input[type="file"]').first.set_input_files(tmp.name, timeout=5000)
                    logger.info("gemini_web: uploaded image %s via input[type=file]", tmp.name)
                except Exception as exc2:
                    raise RuntimeError(
                        f"Không upload được ảnh: chooser={exc} | input={exc2}"
                    ) from exc2

            # 3. Wait for thumbnail / preview to appear.
            await asyncio.sleep(4.0)

            # 4. Type prompt + send.
            await _inject_prompt(page, prompt)
            await asyncio.sleep(0.4)
            truoc = await _dau_luot(page)
            sent = await _click_send(page)
            if not sent:
                raise RuntimeError("Không click được nút Send sau khi upload")

            # 5. Wait for response (longer timeout — vision often takes 20-40s).
            text = await _wait_for_response_complete(page, timeout=timeout, truoc=truoc)
            return {
                "text": text,
                "elapsed_ms": int((time.time() - started) * 1000),
            }
    finally:
        try:
            os.unlink(tmp.name)
        except Exception:
            pass


async def list_models(profile: str, headless: bool = True, timeout: int = 30) -> list[dict[str, Any]]:
    """Scrape the model picker on gemini.google.com.

    Gemini Web has no public "list models" API. The picker is rendered
    inside a Material-style menu — we open the menu, read the rendered
    button labels, then close it. Returns rows like
        [{"id": "gmw/gemini-2.5-pro", "title": "2.5 Pro"}, ...]
    with the prefix normalized to `gmw/`. Empty list on any error
    (logged-out profile, picker missing, layout change) so /v1/models
    can fall back to the static catalogue without erroring out.
    """
    import re

    def _slug(label: str) -> str:
        s = re.sub(r"[^a-z0-9]+", "-", label.lower()).strip("-")
        return s or "unknown"

    async with pool.page(profile=profile, headless=headless) as page:
        if not page.url.endswith("gemini.google.com/app"):
            await page.goto(_GEMINI_HOME, wait_until="domcontentloaded", timeout=timeout * 1000)
        try:
            await _wait_for_ready(page, timeout=15)
        except Exception:
            pass

        # Scrape with JS instead of Playwright locators — Google's Angular
        # build rotates role attributes (`menuitemradio` / `menuitem` /
        # nothing at all) often enough that selector-only approaches are
        # fragile. We rely on the picker labels following a stable text
        # pattern ("2.5 Pro", "3.1 Flash", "Deep Think", "Imagen") and
        # filter by visibility so we don't pick up off-screen content.
        scraped = await page.evaluate(
            """
            async () => {
                const sleep = ms => new Promise(r => setTimeout(r, ms));
                // Find the picker button. Try stable attrs first, fall
                // back to any button whose label looks model-like.
                const allButtons = Array.from(document.querySelectorAll('button'));
                const stable = allButtons.find(b =>
                    b.getAttribute('data-test-id') === 'bard-mode-menu-button'
                );
                const fuzzy = allButtons.find(b => {
                    const t = (b.innerText || b.getAttribute('aria-label') || '').trim();
                    return /\\b(model|2\\.5|3\\.|3\\b|flash|pro|deep think|imagen)\\b/i.test(t)
                        && b.offsetParent !== null;
                });
                const picker = stable || fuzzy;
                if (!picker) return { error: 'picker_not_found', sample: allButtons.slice(0, 5).map(b => (b.innerText || '').slice(0, 40)) };
                picker.click();
                await sleep(1500);
                // After the picker opens, harvest visible text that matches
                // the model-name pattern. Use a Set to dedupe across nested
                // wrappers that often repeat the same label.
                const visible = el => {
                    const r = el.getBoundingClientRect();
                    return r.width > 0 && r.height > 0;
                };
                const out = new Set();
                for (const el of document.querySelectorAll('*')) {
                    if (!visible(el)) continue;
                    if (el.children.length > 3) continue;  // skip wrapper nodes
                    const text = (el.innerText || '').trim();
                    if (text.length < 2 || text.length > 60) continue;
                    // Match the model-name patterns the picker uses:
                    //   chat tiers: 2.5/3.1/3 + Flash/Pro/Deep Think/Thinking
                    //   image gens: Imagen N, Nano Banana (Pro / N)
                    if (/^(?:\\d+\\.?\\d*\\s+)?(?:Flash(?:-Lite| Extended)?|Pro(?: Thinking| with Deep Think)?|Deep Think|Imagen \\d+|Nano Banana(?: \\d+| Pro)?)\\b/i.test(text)) {
                        out.add(text);
                    }
                }
                // Close the picker before returning.
                document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
                return { models: Array.from(out) };
            }
            """
        )
        labels: list[str] = []
        if isinstance(scraped, dict):
            if scraped.get("error"):
                logger.info("gemini_web list_models: %s sample=%r",
                            scraped["error"], scraped.get("sample"))
            for m in (scraped.get("models") or []):
                cleaned = " ".join(str(m).split())
                if cleaned and 2 <= len(cleaned) < 60:
                    labels.append(cleaned)

    # Augment picker output with everything the passive tracker has
    # observed in past RPC responses (image / music / video tools never
    # appear in the dropdown, but their model names show up in the
    # wrb.fr footer the first time the user actually invokes them).
    try:
        from .model_tracker import list_seen as _list_seen
        for tracked in _list_seen("gemini_web", profile):
            labels.append(tracked)
    except Exception:
        pass

    # Gemini's picker renders each tier twice: once as the bare model
    # name (e.g. "3.1 Flash-Lite") and once as name + tagline ("3.1
    # Flash-Lite Câu trả lời nhanh nhất"). Keep the short form. Match
    # is on the first 1-3 tokens of model-shaped text.
    import re as _re
    short_pattern = _re.compile(
        r"^("
        r"(?:\d+(?:\.\d+)?\s+)?(?:Flash(?:-Lite| Extended)?|Pro(?: Thinking)?|Deep Think)"
        r"|Imagen\s+\d+"
        r"|Nano Banana(?:\s+\d+| Pro)?"
        r")",
        _re.IGNORECASE,
    )
    out = []
    seen_titles = set()
    seen_slugs = set()
    for raw_label in labels:
        # Strip secondary descriptor on newline.
        candidate = raw_label.split("\n")[0].strip() if "\n" in raw_label else raw_label
        m = short_pattern.match(candidate)
        title = m.group(1).strip() if m else candidate.strip()
        if not title:
            continue
        # Canonicalize whitespace so "3.1  Flash" and "3.1 Flash" dedupe.
        canonical = " ".join(title.split()).lower()
        if canonical in seen_titles:
            continue
        seen_titles.add(canonical)
        slug = _slug(title)
        if slug in seen_slugs:
            continue
        seen_slugs.add(slug)
        out.append({
            "id": f"gmw/{slug}",
            "title": title,
            "raw_slug": slug,
        })
    return out


async def get_plan(profile: str, headless: bool = True, timeout: int = 30) -> dict[str, Any]:
    """Detect the Gemini Web subscription tier for `profile`.

    No public API for this — gemini.google.com encodes the plan in the
    page header / left rail ("Gemini", "Gemini Advanced", "Gemini AI
    Pro", "Gemini Ultra"). Open the app, harvest visible text,
    classify with a vocabulary regex. Returns
        {"plan": "free|plus|pro|ultra", "label": "<raw label>"}
    Plan="free" is the fallback when nothing premium-shaped is on
    the page.
    """
    import re
    async with pool.page(profile=profile, headless=headless) as page:
        if not page.url.endswith("gemini.google.com/app"):
            await page.goto(_GEMINI_HOME, wait_until="domcontentloaded", timeout=timeout * 1000)
        try:
            await _wait_for_ready(page, timeout=15)
        except Exception:
            pass
        await asyncio.sleep(1.5)
        # The plan label is in the header area — collect everything
        # visible in the top-left brand region and the user account
        # menu. Inner_text on the whole body is cheap and reliable.
        body_text = ""
        try:
            body_text = (await page.locator("body").inner_text(timeout=2000)) or ""
        except Exception:
            pass
    raw = body_text or ""
    raw_lower = raw.lower()
    # Order matters — match the most specific tier first.
    if re.search(r"\bgemini\s+ultra\b", raw_lower):
        return {"plan": "ultra", "label": "Gemini Ultra"}
    if re.search(r"\bgemini\s+ai\s+pro\b", raw_lower) or re.search(r"\bgemini\s+pro\b", raw_lower):
        return {"plan": "pro", "label": "Gemini AI Pro"}
    if re.search(r"\bgemini\s+advanced\b", raw_lower) or re.search(r"\bgemini\s+plus\b", raw_lower):
        return {"plan": "plus", "label": "Gemini Advanced"}
    return {"plan": "free", "label": "Gemini"}


async def chat(profile: str, prompt: str, timeout: int = 90, headless: bool = False) -> dict[str, Any]:
    """Send a single prompt to gemini.google.com and return its response.

    Returns:
        {
          "text": <assistant response>,
          "elapsed_ms": int,
          "stages": {goto, ready, inject, send, response} — per-stage ms,
        }

    Profile must already be logged in via gemini_web_login.
    Each call opens a fresh chat (no history) — for multi-turn, the
    caller passes the previous messages in `prompt` as serialized text.

    The `stages` map is what makes the slow-call diagnosis possible —
    if elapsed_ms is high we want to know whether it was the
    page open (cold profile, network), waiting for the chat UI to
    hydrate (auth flicker, server-side delay), or actually waiting on
    Gemini to finish streaming (long prompts, big tools).
    """
    started = time.time()
    stages: dict[str, int] = {}
    def _mark(name: str, since: float) -> float:
        stages[name] = int((time.time() - since) * 1000)
        return time.time()
    async with pool.page(profile=profile, headless=headless) as page:
        t0 = time.time()
        # Warm-pool: only cold-load if Chrome isn't already on gemini.google.com.
        # When the tab is alive on /app or /app/c/<convo>, click "New chat" — ~200ms
        # vs the 5-15s of a full page.goto + hydrate cycle.
        if "gemini.google.com" not in (page.url or ""):
            await page.goto(_GEMINI_HOME, wait_until="domcontentloaded", timeout=30_000)
        else:
            await _start_new_chat(page)
        t1 = _mark("goto_ms", t0)
        await _wait_for_ready(page, timeout=30)
        t2 = _mark("ready_ms", t1)

        await _inject_prompt(page, prompt)
        await asyncio.sleep(0.4)
        t3 = _mark("inject_ms", t2)

        truoc = await _dau_luot(page)
        sent = await _click_send(page)
        if not sent:
            raise RuntimeError("Could not click Gemini Send button")
        t4 = _mark("send_ms", t3)

        text = await _wait_for_response_complete(page, timeout=timeout, truoc=truoc)
        _mark("response_ms", t4)
        return {
            "text": text,
            "elapsed_ms": int((time.time() - started) * 1000),
            "stages": stages,
        }
