// Only the native port calls this module. No page scripts or page messaging.
import { displaySelector } from "./display.mjs";

class Refusal extends Error {}
function requireThat(condition, reason) {
    if (!condition) throw new Refusal(reason);
}
const validId = id => Number.isSafeInteger(id) && id > 0;
const active = win => win.tabs.find(tab => tab.active);
const unique = ids => new Set(ids).size === ids.length;

function address(value) {
    if (typeof value !== "string" || !/^https?:\/\//i.test(value) || /[\s\\]/.test(value)) return;
    let url;
    try { url = new URL(value); } catch { return; }
    if (!url.username && !url.password) return url;
}

function validate({ browser, op, count, index, direction, url, window_id }) {
    requireThat(browser === "brave" || browser === "chrome", "invalid");
    requireThat(["list", "localhost", "create", "reopen", "switch", "close", "navigate", "reload", "back", "forward"].includes(op), "invalid");
    requireThat(validId(count) && count <= 20 && (count === 1 || ["create", "close", "reopen"].includes(op)), "invalid");
    requireThat(window_id == null || validId(window_id), "invalid");
    requireThat(index == null || (validId(index) && !["list", "localhost", "create", "reopen"].includes(op)), "invalid");
    requireThat(direction == null || (op === "switch" && index == null && ["last", "next", "previous"].includes(direction)), "invalid");
    requireThat(op !== "switch" || direction != null || index != null, "invalid");
    requireThat(url == null ? op !== "navigate" : (["create", "navigate"].includes(op) && address(url)), "invalid");
}

async function chooseWindow(api, matches) {
    const windows = await api.windows.getAll({ windowTypes: ["normal"] });
    let selected;
    for (const win of windows) {
        if (win.incognito || win.type !== "normal" || win.state === "minimized") continue;
        const belongs = matches(win);
        requireThat(belongs !== undefined, "display");
        if (!belongs) continue;
        requireThat(selected === undefined && validId(win.id), "display");
        selected = win.id;
    }
    requireThat(selected !== undefined, "display");
    return selected;
}

async function snapshot(api, windowId, matches) {
    const win = windowId == null
        ? await api.windows.getLastFocused({ populate: true, windowTypes: ["normal"] })
        : await api.windows.get(windowId, { populate: true });
    requireThat(validId(win.id) && (windowId == null || windowId === win.id) && win.type === "normal" &&
        win.incognito === false && typeof win.focused === "boolean", "blocked");
    if (matches) requireThat(matches(win), "display");
    requireThat(win.tabs?.filter(tab => tab.active).length === 1 && unique(win.tabs.map(tab => tab.id)) &&
        win.tabs.every((tab, i) => validId(tab.id) && tab.windowId === win.id && tab.index === i), "stale");
    return win;
}

function sameWindow(before, after, selected = active(before).id) {
    return before.focused === after.focused && active(after).id === selected;
}

function unchanged(before, after, selected) {
    return sameWindow(before, after, selected) && before.tabs.length === after.tabs.length &&
        before.tabs.every((tab, i) => tab.id === after.tabs[i].id);
}

function list(win, local) {
    const tabs = [];
    for (const tab of win.tabs) {
        const url = address(tab.url);
        if (local && !["localhost", "127.0.0.1", "[::1]"].includes(url?.hostname)) continue;
        tabs.push({ id: tab.id, index: tab.index + 1, active: tab.active, origin: url?.origin ?? "(internal)" });
    }
    requireThat(tabs.length, "not_found");
    return { completed: 1, ids: [], tabs };
}

// A pending URL, error page, or API acceptance alone is not a committed navigation.
async function committed(api, tabId, destination, previous) {
    const deadline = performance.now() + 4000;
    do {
        const frame = await api.webNavigation.getFrame({ tabId, frameId: 0 });
        if (frame && !frame.errorOccurred && frame.documentId && (!destination || frame.url === destination) &&
            (!previous || previous.documentId !== frame.documentId || previous.url !== frame.url)) return true;
        await new Promise(resolve => setTimeout(resolve, 50));
    } while (performance.now() < deadline);
    return false;
}

// sessions.restore can activate a tab or restore an entire window. Reopen only
// verified web addresses, in inactive tabs, once per closed session ID.
async function recent(api, count) {
    const entries = await api.sessions.getRecentlyClosed({ maxResults: api.sessions.MAX_SESSION_RESULTS });
    const { reopened = [] } = await api.storage.session.get("reopened");
    const consumed = reopened.filter(id => entries.some(entry => entry.tab?.sessionId === id));
    const tabs = entries.flatMap(entry => entry.tab && !consumed.includes(entry.tab.sessionId) ? [entry.tab] : []).slice(0, count);
    requireThat(tabs.length === count, "not_found");
    requireThat(tabs.every(tab => tab.sessionId && !tab.incognito && address(tab.url)) && unique(tabs.map(tab => tab.sessionId)), "blocked");
    return { tabs, consumed };
}

async function create(api, win, args, read) {
    const closed = args.op === "reopen" ? await recent(api, args.count) : undefined;
    const original = new Set(win.tabs.map(tab => tab.id));
    const created = new Map();
    for (let i = 0; i < args.count; i++) {
        if (i > 0 || closed || args.display) {
            const fresh = await read();
            requireThat(sameWindow(win, fresh) && fresh.tabs.length === original.size + created.size &&
                fresh.tabs.every(tab => original.has(tab.id) || created.has(tab.id)), "stale");
        }
        const url = address(closed ? closed.tabs[i].url : args.url)?.href;
        let tab;
        try {
            tab = await api.tabs.create({ windowId: win.id, active: false, ...(url && { url }) });
        } catch {
            break; // Inspect the delta, never repeat a possibly delivered request.
        }
        if (!validId(tab.id) || original.has(tab.id) || created.has(tab.id) || tab.windowId !== win.id || tab.active !== false) break;
        created.set(tab.id, url);
        if (closed) {
            closed.consumed.push(closed.tabs[i].sessionId);
            await api.storage.session.set({ reopened: closed.consumed });
        }
    }
    const verified = new Set();
    await Promise.all(Array.from(created, async ([id, url]) => {
        if (!url || await committed(api, id, url)) verified.add(id);
    }));
    const after = await read();
    requireThat(sameWindow(win, after), "unverified");
    const ids = after.tabs.filter(tab => verified.has(tab.id) && !tab.active &&
        (!created.get(tab.id) || (!tab.pendingUrl && tab.url === created.get(tab.id)))).map(tab => tab.id);
    const exact = after.tabs.length === original.size + ids.length &&
        after.tabs.every(tab => original.has(tab.id) || verified.has(tab.id));
    return { ids, completed: ids.length, code: exact && ids.length === args.count ? "ok" : ids.length && ids.length < args.count ? "partial" : "unverified" };
}

async function close(api, win, target, count, read) {
    const targets = win.tabs.slice(target.index, target.index + count);
    requireThat(targets.length === count && count < win.tabs.length, "blocked");
    requireThat(!targets.some(tab => tab.pinned || tab.audible || (tab.active && win.focused)), "blocked");
    const removed = targets.map(tab => tab.id);
    // Never silently retarget an index after the strip or window focus changed.
    const fresh = await read();
    requireThat(unchanged(win, fresh), "stale");
    requireThat(!fresh.tabs.some(tab => removed.includes(tab.id) && (tab.pinned || tab.audible)), "blocked");
    try { await api.tabs.remove(removed); } catch { /* Check actual survivors below. */ }
    const after = await read();
    const live = new Set((await api.tabs.query({})).map(tab => tab.id));
    const ids = removed.filter(id => !live.has(id));
    const selected = ids.includes(active(win).id) ? active(after).id : active(win).id;
    const remaining = win.tabs.filter(tab => !ids.includes(tab.id));
    requireThat(unchanged({ ...win, tabs: remaining }, after, selected), "unverified");
    return { ids, completed: ids.length, code: ids.length === count ? "ok" : ids.length ? "partial" : "unverified" };
}

async function change(api, win, target, { op, url }, read) {
    // Changing the selected tab is permitted only in a background window.
    requireThat((!win.focused || (op !== "switch" && !target.active)) && !target.audible &&
        (op !== "switch" || !active(win).audible), "blocked");
    const previous = op === "switch" ? undefined : await api.webNavigation.getFrame({ tabId: target.id, frameId: 0 });
    requireThat(op === "switch" || previous?.documentId, "stale");
    const fresh = await read();
    requireThat(unchanged(win, fresh), "stale");
    requireThat(!fresh.tabs[target.index].audible && (op !== "switch" || !active(fresh).audible), "blocked");
    const destination = address(url)?.href;
    switch (op) {
        case "switch": await api.tabs.update(target.id, { active: true }); break;
        case "navigate": await api.tabs.update(target.id, { url: destination }); break;
        case "reload": await api.tabs.reload(target.id); break;
        case "back": await api.tabs.goBack(target.id); break;
        case "forward": await api.tabs.goForward(target.id); break;
    }
    const expected = op === "reload" ? previous.url : destination;
    if (previous) requireThat(await committed(api, target.id, expected, previous), "unverified");
    const after = await read();
    requireThat(unchanged(win, after, op === "switch" ? target.id : active(win).id), "unverified");
    return { completed: 1, ids: [target.id] };
}

export async function execute(api, { id, args }) {
    if (args?.op === undefined && args?.on_display?.browser === args?.browser && args?.on_display?.display) {
        args = args.on_display;
    }
    if (args && args.count === undefined) args = { ...args, count: 1 };
    const result = { id, requested: args?.count, completed: 0, ids: [], code: "ok" };
    try {
        validate(args);
        let matches;
        let windowId = args.window_id;
        if (args.display !== undefined || args.displays !== undefined) {
            matches = displaySelector(args.display, args.displays);
            requireThat(matches, "display");
            windowId ??= await chooseWindow(api, matches);
        }
        const win = await snapshot(api, windowId, matches);
        const read = () => snapshot(api, win.id, matches);
        result.window_id = win.id;
        const { op, direction, index, count } = args;
        if (op === "list" || op === "localhost") {
            Object.assign(result, list(win, op === "localhost"));
        } else if (op === "create" || op === "reopen" || (op === "navigate" && index == null)) {
            Object.assign(result, await create(api, win, args, read));
        } else {
            const n = win.tabs.length;
            const current = active(win).index;
            const position = direction === "last" ? n - 1 : direction === "next" ? (current + 1) % n :
                direction === "previous" ? (current + n - 1) % n : index == null ? current : index - 1;
            const target = win.tabs[position];
            requireThat(target, "not_found");
            Object.assign(result, op === "close" ? await close(api, win, target, count, read) : await change(api, win, target, args, read));
        }
    } catch (error) {
        result.code = error instanceof Refusal ? error.message : "uncertain";
    }
    return result;
}
