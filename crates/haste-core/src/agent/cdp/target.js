({ inspect, typing, selector, x, y, text }) => {
    // Runs in an isolated world. Retain the actual DOM node, not just a selector
    // that a re-render can resolve to a different control after approval.
    const resolve = () => {
        const node = selector !== undefined ? document.querySelector(selector)
            : typing ? document.activeElement : document.elementFromPoint(x, y);
        if (!node) throw new Error('Target not found');
        const el = typing ? node : node.closest('a[href],button,input,textarea,select,label,[role="button"],[role="link"],[role="tab"]') || node;
        const control = el.control || el;
        const style = getComputedStyle(el);
        const rect = el.getBoundingClientRect();
        if (!rect.width || !rect.height || style.visibility !== 'visible' || style.pointerEvents === 'none' ||
            el.closest('[inert],[aria-disabled=true],:disabled') || control.matches(':disabled,[aria-disabled=true]')) {
            throw new Error('Target is hidden or disabled');
        }
        if (control.type === 'file') throw new Error('File pickers are not background controls');
        if (typing && (el.readOnly || !(el.isContentEditable || el.localName === 'textarea' ||
            (el.localName === 'input' && /^(text|search|tel|url|password|email|number)$/.test(el.type))))) {
            throw new Error('Target is not an editable text field');
        }
        const labelled = (el.getAttribute('aria-labelledby') || '').split(/\s+/).map(id => document.getElementById(id)?.innerText);
        const labels = [el.getAttribute('aria-label'), ...labelled, !el.isContentEditable && el.innerText,
            ...Array.from(control.labels || [], l => l.innerText), el.title, control.alt, control.placeholder,
            el.localName === 'input' && /^(submit|reset|button)$/.test(el.type) && el.value, control.name];
        const info = {
            label: [...new Set(labels.filter(Boolean).map(s => s.trim()))].join(' ').trim(),
            tag: el.localName, role: el.getAttribute('role') || '',
            type: control.localName === 'button' && !control.form ? 'button' : control.type || '',
            href: el.href || control.getAttribute('formaction') || control.form?.action || '',
        };
        const key = JSON.stringify({ typing, selector, x, y, url: location.href, info });
        return { el, control, info, key };
    };

    const target = resolve();
    if (inspect) {
        globalThis.hasteTarget = target;
        return target.info;
    }
    const previous = globalThis.hasteTarget;
    delete globalThis.hasteTarget;
    const verify = current => {
        if (previous?.el !== current.el || previous.control !== current.control || previous.key !== current.key) {
            throw new Error('Target changed after inspection; inspect again');
        }
    };
    verify(target);
    const { el } = target;
    if (typing) {
        el.focus({ preventScroll: true });
        verify(resolve());
        if (document.activeElement !== el) throw new Error('Target did not receive focus');
        const read = () => el.isContentEditable ? el.innerText : el.value;
        const before = read();
        const expected = el.isContentEditable || el.selectionStart === null ? null :
            before.slice(0, el.selectionStart) + text + before.slice(el.selectionEnd);
        // Keep focus validation and insertion in one renderer turn. This uses
        // Chromium's editing transaction, not the OS keyboard or clipboard.
        if (!document.execCommand('insertText', false, text)) throw new Error('Text insertion was rejected');
        const after = read();
        if (!el.isConnected || (expected === null ? after === before || !after.includes(text) : after !== expected)) {
            throw new Error('Could not verify the inserted text; inspect before acting again');
        }
        return { status: 'typed', changed: after !== before };
    }

    if (selector !== undefined) el.scrollIntoView({ behavior: 'instant', block: 'center', inline: 'center' });
    if (el.matches('input,textarea,[contenteditable]')) el.focus({ preventScroll: true });
    verify(resolve());
    const r = el.getBoundingClientRect();
    const clientX = x ?? r.x + r.width / 2;
    const clientY = y ?? r.y + r.height / 2;
    if (!el.contains(document.elementFromPoint(clientX, clientY))) throw new Error('Target is covered or outside the viewport');
    let delivered = false;
    const observe = event => { if (event.target === el) delivered = true; };
    window.addEventListener('click', observe, true);
    try {
        if (selector !== undefined && typeof el.click === 'function') el.click();
        else el.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true, clientX, clientY }));
    } finally {
        window.removeEventListener('click', observe, true);
    }
    if (!delivered) throw new Error('Click delivery could not be verified; inspect before acting again');
    // Dispatch is observable; a resulting business action is not.
    return { status: 'clicked' };
}
