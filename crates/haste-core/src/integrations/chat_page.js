(request) => {
    const result = (status, fields) => JSON.stringify({ status, ...fields });
    const { site, op, text, url, previous } = request;
    const grok = site === 'grok';
    if (window !== window.top || window.fence || document.prerendering ||
        (!grok && site !== 'chatgpt') || location.origin !== `https://${site}.com` ||
        location.protocol !== 'https:' || document.contentType !== 'text/html') return result('denied');
    if (!URL.canParse(url)) return result('denied');
    const original = new URL(url);
    if (original.origin !== location.origin || original.protocol !== 'https:' || original.username || original.password) {
        return result('denied');
    }
    // Only a read-only post-send check can follow creation of a conversation.
    if (location.href !== url && !(op === 'verify' && original.pathname === '/' &&
        /^\/c\/[\w-]+\/?$/.test(location.pathname))) return result('changed');

    const visible = el => !el.closest('[hidden],[inert],[aria-hidden="true"]') &&
        el.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true }) &&
        el.getClientRects().length > 0;
    const all = (selector, root = document) => Array.from(root.querySelectorAll(selector)).filter(visible);
    const user = grok ? '[data-testid="user-message"]' : '[data-message-author-role="user"]';
    const assistant = grok ? '[data-testid="assistant-message"]' : '[data-message-author-role="assistant"]';
    const turn = el => el.closest(grok ? '[id^="response-"]' : '[data-testid^="conversation-turn-"],article') || el;
    const responding = () => {
        if (all('button:is([data-testid="stop-button"],[data-testid="chat-stop"],'
            + '[aria-label="Stop" i],[aria-label="Stop generating" i],[aria-label="Stop response" i]),'
            + '.result-streaming,[data-is-streaming="true"],[data-streaming="true"]').length) return true;
        const latest = document.querySelectorAll(assistant);
        if (!latest.length) return false;
        const last = latest[latest.length - 1];
        const container = turn(last);
        const bar = container.querySelector('.action-buttons');
        return (bar && !bar.querySelector('button')) || container.matches('[aria-busy="true"]') ||
            last.matches('[aria-busy="true"]') || last.querySelector('[aria-busy="true"]') ||
            (last.querySelector('.result-thinking') && !container.querySelector('[data-testid*="copy"],[data-testid*="turn-action"]'));
    };

    // Read the message, not speaker labels, reasoning panels, or toolbar controls.
    const message = el => {
        const skip = '.sr-only,.thinking-container,.result-thinking,.action-buttons,button,script,style,[aria-hidden="true"],[hidden]';
        const content = node => {
            if (node.nodeType === Node.TEXT_NODE) return node.data;
            if (!(node instanceof HTMLElement) || node.matches(skip)) return '';
            if (node.localName === 'br') return '\n';
            if (!node.querySelector(skip)) return node.innerText;
            let value = '';
            for (const child of node.childNodes) {
                const part = content(child);
                if (!part) continue;
                if (value && child instanceof HTMLElement && getComputedStyle(child).display === 'block') value += '\n';
                value += part;
            }
            return value;
        };
        return content(el).trim();
    };
    const submissions = expected => {
        const users = all(user);
        const target = expected.trim();
        let count = 0, latest = false;
        for (const el of users) {
            latest = message(el) === target;
            if (latest) count++;
        }
        return { count, latest };
    };

    if (op !== 'verify' && all('dialog[open],[aria-modal="true"]').length) return result('denied');
    if (op !== 'verify' && responding()) return result('busy');
    if (op === 'read') {
        const last = all(`${user},${assistant}`).at(-1);
        if (!last) return result('missing');
        if (!last.matches(assistant)) return result('busy');
        const blocks = all('.markdown', last).filter(el => !el.closest('.result-thinking,.thinking-container'));
        const answer = blocks.length ? blocks.map(message).join('\n\n').trim() : message(last);
        return answer ? result('ok', { text: answer }) : result('missing');
    }

    const selector = grok
        ? '.ProseMirror[contenteditable="true"],textarea:is([data-testid="grok-compose-input"],'
            + '[aria-label="Ask Grok anything" i],[placeholder*="Grok" i],[placeholder="Ask anything" i])'
        : 'textarea#prompt-textarea,[contenteditable="true"]:is(#prompt-textarea,.ProseMirror[role="textbox"])';
    const editors = all(selector).filter(el => !el.closest(`${user},${assistant},[role="dialog"],dialog`));
    if (editors.length !== 1) return result('missing');
    const editor = editors[0];
    const area = editor instanceof HTMLTextAreaElement;
    const form = editor.closest('form');
    const scope = form || editor.closest('[data-testid="composer"],.query-bar') || document;
    if (op !== 'verify' && (editor.readOnly || editor.closest(':disabled,[aria-disabled="true"]'))) return result('denied');
    // Do not include existing attachments, chips or other non-text draft data in an approved send.
    if (editor.querySelector('img,video,audio,[contenteditable="false"],input,button') ||
        all('[data-testid="composer-attachment"],[data-testid="attachment-preview"],'
            + 'button[aria-label^="Remove attachment" i],button[aria-label^="Remove file" i]', scope).length ||
        Array.from(scope.querySelectorAll('input[type="file"]')).some(el => el.files.length)) return result('draft');

    // Preserve exact whitespace, including blank paragraphs. A final br is the
    // caret placeholder in an empty paragraph or after a real hard break.
    const plain = root => {
        let value = '';
        for (const node of root.childNodes) {
            if (node.nodeType === Node.TEXT_NODE) value += node.data;
            else if (node instanceof HTMLElement) {
                if (node.previousSibling && node.matches('p,div')) value += '\n';
                if (node.localName === 'br') {
                    if (node.nextSibling) value += '\n';
                } else value += plain(node);
            }
        }
        return value;
    };
    const draft = () => area ? editor.value : plain(editor);
    const before = draft();
    if (op === 'draft') return before.trim() ? result('ok', { text: before }) : result('missing');
    const occupied = before || (!area && editor.textContent);
    if (op === 'prepare') return result(occupied ? 'draft' : 'ok');
    if (typeof text !== 'string' || !text.trim()) return result('denied');
    if (op === 'verify') {
        if (before || !Number.isSafeInteger(previous) || previous < 0) return result('uncertain');
        const { count, latest } = submissions(text);
        return result(latest && count > previous ? 'ok' : 'uncertain');
    }
    if (op === 'fill') {
        if (occupied) return result('draft');
    } else if (before !== text) return result('changed');

    if (op === 'send') {
        const buttons = all('button:is([data-testid="send-button"],[aria-label="Send" i],'
            + '[aria-label="Send prompt" i],[aria-label="Send message" i]'
            + (grok ? ',[data-testid="chat-submit"],[aria-label="Submit" i]' : '') + ')', scope)
            .filter(el => el.form === form && !el.closest(`${user},${assistant},dialog,[role="dialog"],a[href]`));
        if (!buttons.length) return result('busy');
        if (buttons.length !== 1) return result('missing');
        const button = buttons[0];
        if (button.hasAttribute('formaction') || button.hasAttribute('formtarget') ||
            (form && new URL(form.action).origin !== location.origin)) return result('denied');
        if (button.closest(':disabled,[aria-disabled="true"]') || getComputedStyle(button).pointerEvents === 'none') {
            return result('busy');
        }
        const { count } = submissions(text);
        // Dispatch exactly once. Only a subsequent verify can establish submission.
        button.click();
        return result('ok', { previous: count });
    }
    if (op !== 'fill' && op !== 'clear') return result('denied');
    const value = op === 'clear' ? '' : text.replace(/\r\n?/g, '\n');
    if (!area && editor.editor?.commands?.setContent) {
        // TipTap accepts a document, avoiding HTML interpretation and focus/selection changes.
        const content = value.split('\n').map(line => ({
            type: 'paragraph', content: line ? [{ type: 'text', text: line }] : [],
        }));
        if (!editor.editor.commands.setContent({ type: 'doc', content })) return result('uncertain');
    } else {
        if (area) {
            // Bypass React's per-instance value tracker so its input listener sees the change.
            Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').set.call(editor, value);
        } else {
            // ProseMirror observes mutations to the editable document. Never select or focus it.
            editor.replaceChildren(...value.split('\n').map(line => {
                const p = document.createElement('p');
                if (line) p.textContent = line;
                else p.append(document.createElement('br'));
                return p;
            }));
        }
        editor.dispatchEvent(new InputEvent('input', {
            bubbles: true, composed: true, inputType: value ? 'insertText' : 'deleteContentBackward', data: value || null,
        }));
    }
    return result(editor.isConnected && location.href === url && draft() === value ? 'ok' : 'uncertain');
}