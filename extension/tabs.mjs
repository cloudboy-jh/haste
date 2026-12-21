// Only the native port calls this module. No page scripts or page messaging.
import { displaySelector } from "./display.mjs";

class Refusal extends Error {}
function requireThat(condition, reason) {
    if (!condition) throw new Refusal(reason);
}
const validId = id => Number.isInteger(id) && id > 0 && id <= 2147483647;
const active = win => win.tabs.find(tab => tab.active);
const unique = ids => new Set(ids).size === ids.length;
const newTabPage = url => ["about:blank", "chrome://newtab/", "brave://newtab/", "chrome://new-tab-page/"].includes(url);

function address(value) {
    if (typeof value !== "string" || !/^https?:\/\/[^/]/i.test(value) || /[\s\\\x00-\x1f\x7f]/.test(value)) return;
    let url;
    try { url = new URL(value); } catch { return; }
    if (!url.username && !url.password) return url;
}

const fields = new Set(["browser", "op", "count", "index", "direction", "url", "window_id", "display", "displays"]);
function validate(args) {
    const { browser, op, count, index, direction, url, window_id } = args;
    requireThat(Object.keys(args).every(key => fields.has(key) &&
        (args[key] !== null || key === "display" || key === "displays")), "invalid");
    requireThat(browser === "brave" || browser === "chrome", "invalid");
    // Separate operation: an older worker must reject this rather than open
    // the profile's custom new-tab page or ignore a safety constraint.
    if (op === "remote_blank") {
        requireThat(browser === "brave" && count === 1 && Object.keys(args).length === 3, "invalid");
        return;
    }
    requireThat(["list", "localhost", "create", "reopen", "switch", "close", "navigate", "reload", "back", "forward"].includes(op), "invalid");
    requireThat(validId(count) && count <= 20 && (count === 1 || ["create", "close", "reopen"].includes(op)), "invalid");
    requireThat(window_id == null || validId(window_id), "invalid");
    requireThat(index == null || (validId(index) && !["list", "localhost", "create", "reopen"].includes(op)), "invalid");
    requireThat(direction === undefined || (index === undefined &&
        ((op === "switch" && ["last", "next", "previous"].includes(direction)) ||
         (op === "close" && direction === "last"))), "invalid");
    requireThat(op !== "switch" || direction != null || index != null, "invalid");
    requireThat(url == null ? op !== "navigate" : (["create", "navigate"].includes(op) && address(url)), "invalid");
}

function validateWindow(win, windowId, matches) {
    requireThat(validId(win.id) && (windowId == null || windowId === win.id) && win.type === "normal" &&
        win.incognito === false && typeof win.focused === "boolean", "blocked");
    if (matches) requireThat(matches(win), "display");
    requireThat(win.tabs?.filter(tab => tab.active).length === 1 && unique(win.tabs.map(tab => tab.id)) &&
        win.tabs.every((tab, i) => validId(tab.id) && tab.windowId === win.id && tab.index === i &&
            !tab.incognito && typeof tab.active === "boolean"), "stale");
    return win;
}

async function snapshot(api, windowId, matches) {
    return validateWindow(await api.windows.get(windowId, { populate: true }), windowId, matches);
}

// Discovery can enumerate windows; mutations must have one unambiguous target.
// Never substitute the last focused window for a missing or ambiguous target.
async function candidates(api, windowId, matches, listing) {
    if (windowId !== undefined) return [await snapshot(api, windowId, matches)];
    const populate = listing || !matches;
    const windows = await api.windows.getAll({ windowTypes: ["normal"], populate });
    const selected = [];
    for (const win of windows) {
        if (win.incognito || win.type !== "normal" || (win.state === "minimized" && (matches || !listing))) continue;
        if (matches) {
            const belongs = matches(win);
            requireThat(belongs !== undefined, "display");
            if (!belongs) continue;
        }
        requireThat(validId(win.id), "stale");
        selected.push(win);
    }
    requireThat(selected.length, matches ? "display" : "not_found");
    if (listing) return selected.map(win => validateWindow(win, win.id, matches));
    requireThat(selected.length === 1, matches ? "display" : "ambiguous");
    const [win] = selected;
    return [populate ? validateWindow(win, win.id, matches) : await snapshot(api, win.id, matches)];
}

function sameWindow(before, after, selected = active(before).id) {
    return before.focused === after.focused && active(after).id === selected;
}

function unchanged(before, after, selected) {
    return sameWindow(before, after, selected) && before.tabs.length === after.tabs.length &&
        before.tabs.every((tab, i) => tab.id === after.tabs[i].id);
}

function list(windows, local) {
    const tabs = [];
    for (const win of windows) {
        for (const tab of win.tabs) {
            const url = address(tab.url);
            if (local && (tab.pendingUrl || !["localhost", "127.0.0.1", "[::1]"].includes(url?.hostname))) continue;
            tabs.push({ id: tab.id, window_id: win.id, index: tab.index + 1, active: tab.active, origin: url?.origin ?? "(internal)" });
        }
    }
    requireThat(tabs.length, "not_found");
    requireThat(unique(tabs.map(tab => tab.id)), "stale");
    const window_id = tabs.every(tab => tab.window_id === tabs[0].window_id) ? tabs[0].window_id : null;
    return { completed: 1, ids: [], tabs, window_id };
}

// A pending URL, error page, or API acceptance alone is not a committed navigation.
async function committed(api, tabId, destination, previous) {
    const deadline = performance.now() + 4000;
    do {
        const frame = await api.webNavigation.getFrame({ tabId, frameId: 0 });
        if (frame && !frame.errorOccurred && frame.documentId && (!destination || frame.url === destination) &&
            (!previous || previous.documentId !== frame.documentId || previous.url !== frame.url)) return frame.url;
        await new Promise(resolve => setTimeout(resolve, 50));
    } while (performance.now() < deadline);
    return false;
}

// sessions.restore can activate a tab or restore an entire window. Reopen only
// verified web addresses, in inactive tabs, once per closed session ID.
async function recent(api, count, windowId) {
    const entries = await api.sessions.getRecentlyClosed({ maxResults: api.sessions.MAX_SESSION_RESULTS });
    const { reopened = [] } = await api.storage.session.get("reopened");
    const consumed = reopened.filter(id => entries.some(entry => entry.tab?.sessionId === id));
    const tabs = entries.flatMap(entry => entry.tab && !consumed.includes(entry.tab.sessionId) ? [entry.tab] : []).slice(0, count);
    requireThat(tabs.length === count, "not_found");
    requireThat(tabs.every(tab => tab.sessionId && !tab.incognito && (address(tab.url) || newTabPage(tab.url)) &&
        (!validId(tab.windowId) || tab.windowId === windowId)) && unique(tabs.map(tab => tab.sessionId)), "blocked");
    return { tabs, consumed };
}

async function create(api, win, args, read, signal) {
    const closed = args.op === "reopen" ? await recent(api, args.count, win.id) : undefined;
    const original = new Set(win.tabs.map(tab => tab.id));
    const created = new Map();
    for (let i = 0; i < args.count; i++) {
        if (i > 0 || closed || args.display) {
            const fresh = await read();
            requireThat(sameWindow(win, fresh) && fresh.tabs.length === original.size + created.size &&
                fresh.tabs.every(tab => original.has(tab.id) || created.has(tab.id)), "stale");
        }
        const url = address(closed ? closed.tabs[i].url : args.url)?.href;
        // Reserve before dispatch. A broken reply must not reopen this same
        // session again when the next request asks for the last closed tab.
        if (closed) {
            closed.consumed.push(closed.tabs[i].sessionId);
            await api.storage.session.set({ reopened: closed.consumed });
        }
        signal?.throwIfAborted();
        let tab;
        try {
            const destination = args.op === "remote_blank" ? "about:blank" : url;
            tab = await api.tabs.create({ windowId: win.id, active: false, ...(destination && { url: destination }) });
        } catch {
            break; // Inspect the delta, never repeat a possibly delivered request.
        }
        if (!validId(tab.id) || original.has(tab.id) || created.has(tab.id) || tab.windowId !== win.id || tab.active !== false) break;
        created.set(tab.id, url);
    }
    const verified = new Set();
    await Promise.all(Array.from(created, async ([id, url]) => {
        if (!url || await committed(api, id, url) === url) verified.add(id);
    }));
    // chrome.tabs.create may resolve with an empty URL while the built-in
    // new tab page is pending. Observe the same IDs; never create replacements.
    const deadline = performance.now() + 1200;
    let after;
    for (;;) {
        after = await read();
        requireThat(sameWindow(win, after), "unverified");
        const pending = after.tabs.some(tab => created.has(tab.id) && !created.get(tab.id) &&
            (!tab.url || newTabPage(tab.pendingUrl)));
        if (!pending || performance.now() >= deadline) break;
        signal?.throwIfAborted();
        await new Promise(resolve => setTimeout(resolve, 30));
    }
    const ids = after.tabs.filter(tab => {
        if (!verified.has(tab.id) || tab.active) return false;
        const url = created.get(tab.id);
        if (url) return !tab.pendingUrl && tab.url === url;
        return !tab.pendingUrl && (args.op === "remote_blank" ? tab.url === "about:blank" : newTabPage(tab.url));
    }).map(tab => tab.id);
    const exact = after.tabs.length === original.size + ids.length &&
        after.tabs.every(tab => original.has(tab.id) || verified.has(tab.id));
    return { ids, completed: ids.length, code: exact && ids.length === args.count ? "ok" : ids.length && ids.length < args.count ? "partial" : "unverified" };
}

async function close(api, win, target, count, read, signal) {
    const targets = win.tabs.slice(target.index, target.index + count);
    requireThat(targets.length === count && count < win.tabs.length, "blocked");
    requireThat(!targets.some(tab => tab.pinned || tab.audible || (tab.active && win.focused)), "blocked");
    const removed = targets.map(tab => tab.id);
    // Never silently retarget an index after the strip or window focus changed.
    const fresh = await read();
    requireThat(unchanged(win, fresh), "stale");
    for (const tab of targets) {
        const current = fresh.tabs[tab.index];
        requireThat(!current.pinned && !current.audible, "blocked");
        requireThat(!current.pendingUrl && current.url === tab.url, "stale");
    }
    signal?.throwIfAborted();
    try { await api.tabs.remove(removed); } catch { /* Check actual survivors below. */ }
    const after = await read();
    const live = new Set((await api.tabs.query({})).map(tab => tab.id));
    const ids = removed.filter(id => !live.has(id));
    const selected = ids.includes(active(win).id) ? active(after).id : active(win).id;
    const remaining = win.tabs.filter(tab => !ids.includes(tab.id));
    requireThat(unchanged({ ...win, tabs: remaining }, after, selected), "unverified");
    return { ids, completed: ids.length, code: ids.length === count ? "ok" : ids.length ? "partial" : "unverified" };
}

async function change(api, win, target, { op, url }, read, signal) {
    // Changing the selected tab is permitted only in a background window.
    requireThat((!win.focused || (op !== "switch" && !target.active)) && !target.audible &&
        (op !== "switch" || !active(win).audible), "blocked");
    const previous = op === "switch" ? undefined : await api.webNavigation.getFrame({ tabId: target.id, frameId: 0 });
    requireThat(op === "switch" || (previous?.documentId && previous.url === target.url), "stale");
    const fresh = await read();
    requireThat(unchanged(win, fresh), "stale");
    requireThat(!fresh.tabs[target.index].audible && (op !== "switch" || !active(fresh).audible), "blocked");
    const current = fresh.tabs[target.index];
    requireThat(!current.pendingUrl && current.url === target.url, "stale");
    requireThat(op === "switch" || !current.pinned, "blocked");
    const destination = address(url)?.href;
    signal?.throwIfAborted();
    switch (op) {
        case "switch": await api.tabs.update(target.id, { active: true }); break;
        case "navigate": await api.tabs.update(target.id, { url: destination }); break;
        case "reload": await api.tabs.reload(target.id); break;
        case "back": await api.tabs.goBack(target.id); break;
        case "forward": await api.tabs.goForward(target.id); break;
    }
    const expected = op === "reload" ? previous.url : destination;
    const observed = previous ? await committed(api, target.id, expected, previous) : target.url;
    requireThat(observed, "unverified");
    const after = await read();
    requireThat(unchanged(win, after, op === "switch" ? target.id : active(win).id), "unverified");
    const final = after.tabs[target.index];
    requireThat(!final.pendingUrl && final.url === observed, "unverified");
    return { completed: 1, ids: [target.id] };
}

export async function execute(api, { id, protocol, command }, signal) {
    // The new envelope has no top-level args, so older workers refuse it
    // rather than ignoring a new selector and acting on the active tab.
    const args = { count: 1, ...command };
    const result = { id, requested: args?.count, completed: 0, ids: [], code: "ok" };
    try {
        requireThat(protocol === 2 && typeof id === "string" && /^[a-f0-9]{32}$/.test(id), "invalid");
        if (args.op === "status") {
            return { id, protocol, browser: args.browser, extension_id: api.runtime.id };
        }
        validate(args);
        let matches;
        if (args.display !== undefined || args.displays !== undefined) {
            matches = displaySelector(args.display, args.displays);
            requireThat(matches, "display");
        }
        const listing = args.op === "list" || args.op === "localhost";
        const windows = await candidates(api, args.window_id, matches, listing);
        if (listing) return Object.assign(result, list(windows, args.op === "localhost"));
        const [win] = windows;
        const read = () => snapshot(api, win.id, matches);
        result.window_id = win.id;
        const { op, direction, index, count } = args;
        if (op === "remote_blank") {
            // After entering create even a stale/blocked snapshot can mean a
            // tab was created. Only pre-dispatch refusals are definite.
            try {
                Object.assign(result, await create(api, win, args, read, signal));
            } catch {
                result.code = "uncertain";
            }
        } else if (op === "create" || op === "reopen" || (op === "navigate" && index == null)) {
            Object.assign(result, await create(api, win, args, read, signal));
        } else {
            const n = win.tabs.length;
            const current = active(win).index;
            const position = direction === "last" ? n - count : direction === "next" ? (current + 1) % n :
                direction === "previous" ? (current + n - 1) % n : index == null ? current : index - 1;
            const target = win.tabs[position];
            requireThat(target, "not_found");
            Object.assign(result, op === "close" ? await close(api, win, target, count, read, signal) :
                await change(api, win, target, args, read, signal));
        }
    } catch (error) {
        result.code = error instanceof Refusal ? error.message : "uncertain";
    }
    return result;
}
