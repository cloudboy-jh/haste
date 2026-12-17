import test from "node:test";
import assert from "node:assert/strict";
import { execute } from "./tabs.mjs";

function fixture() {
    const calls = [];
    const win = { id: 7, incognito: false, type: "normal", focused: true, tabs: [] };
    const add = (id, url, active = false) => {
        const tab = { id, windowId: win.id, index: win.tabs.length, active, url, documentId: `page-${id}` };
        win.tabs.push(tab);
        return structuredClone(tab);
    };
    add(31, "https://example.org/private?token=secret", true);
    add(32, "http://localhost:9000/path");
    add(33, "http://localhost.attacker.test/path");
    const get = id => win.tabs.find(tab => tab.id === id);
    const api = {
        windows: {
            getLastFocused: async () => structuredClone(win),
            get: async id => { assert.equal(id, win.id); return structuredClone(win); },
        },
        tabs: {
            async create(options) {
                calls.push(options);
                return add(100 + win.tabs.length, options.url ?? "chrome://newtab/", options.active);
            },
            async update(id, options) {
                calls.push({ id, ...options });
                if (options.active) win.tabs.forEach(tab => { tab.active = tab.id === id; });
                if (options.url) Object.assign(get(id), { url: options.url, documentId: "updated" });
            },
            async remove(ids) {
                calls.push(ids);
                win.tabs = win.tabs.filter(tab => !ids.includes(tab.id));
                win.tabs.forEach((tab, i) => { tab.index = i; });
                if (!win.tabs.some(tab => tab.active)) win.tabs[0].active = true;
            },
            async query() { return structuredClone(win.tabs); },
        },
        webNavigation: { getFrame: async ({ tabId }) => structuredClone(get(tabId)) },
    };
    const run = args => execute(api, { id: "request", args: { browser: "brave", count: 1, ...args } });
    return { api, calls, win, run, add };
}

test("creates exactly three inactive tabs in the specified existing window", async () => {
    const { api, win, calls, run } = fixture();
    api.windows.getLastFocused = () => { throw new Error("must not guess another window"); };
    const result = await run({ op: "create", count: 3, window_id: 7 });
    assert.deepEqual(calls, Array(3).fill({ windowId: 7, active: false }));
    assert.deepEqual(result, { id: "request", code: "ok", requested: 3, completed: 3, ids: [103, 104, 105], window_id: 7 });
    assert.deepEqual(win.tabs.filter(t => t.active).map(t => t.id), [31]);
});

test("a rejected creation stops the batch and reports only surviving IDs", async () => {
    const { api, run } = fixture();
    const create = api.tabs.create;
    let attempts = 0;
    api.tabs.create = opts => {
        if (++attempts === 2) throw new Error("interrupted");
        return create(opts);
    };
    const result = await run({ op: "create", count: 3 });
    assert.equal(attempts, 2);
    assert.equal(result.code, "partial");
    assert.deepEqual(result.ids, [103]);
    assert.equal(result.completed, 1);
});

test("does not count stale, duplicate, relocated or unrelated tabs as its own", async () => {
    for (const modify of [
        tab => { tab.id = 32; },
        tab => { tab.id = 103; },
        tab => { tab.windowId = 8; },
        (_, f) => { f.win.tabs.pop(); f.add(500, "https://example.org/"); },
        (_, f) => { f.add(500, "https://example.org/"); },
        (_, f) => { f.win.tabs[0].active = false; f.win.tabs[1].active = true; },
        (_, f) => { f.win.focused = false; },
    ]) {
        const f = fixture();
        const create = f.api.tabs.create;
        f.api.tabs.create = async opts => {
            const tab = await create(opts);
            if (f.calls.length === 2) modify(tab, f);
            return tab;
        };
        const result = await f.run({ op: "create", count: 2 });
        assert.notEqual(result.code, "ok");
        assert.ok(result.ids.every(id => id === 103 || id === 104));
    }
});

test("refuses unsafe targets, URLs, selectors and counts before mutation", async () => {
    const { run, calls, win } = fixture();
    for (const args of [
        { op: "close" }, { op: "switch", direction: "next" }, { op: "reload" },
        { op: "navigate", url: "javascript:alert(1)" }, { op: "create", url: "https://user:password@example.org/" },
        { op: "navigate", url: "file:///private" }, { op: "create", count: 21 }, { op: "create", count: -2 },
        { op: "create", index: 1 }, { op: "switch", index: 1, direction: "next" }, { op: "close", index: 4 },
    ]) assert.notEqual((await run(args)).code, "ok");
    win.incognito = true;
    assert.equal((await run({ op: "create" })).code, "blocked");
    win.incognito = false;
    win.focused = false;
    assert.equal((await run({ op: "close", count: 3 })).code, "blocked");
    assert.deepEqual(calls, []);
});

test("media that starts playing before dispatch is protected", async () => {
    for (const op of ["close", "reload", "navigate", "back", "forward", "switch"]) {
        const { api, win, calls, run } = fixture();
        win.focused = false;
        const get = api.windows.get;
        api.windows.get = id => { win.tabs[1].audible = true; return get(id); };
        const result = await run({ op, index: 2, ...(op === "navigate" && { url: "https://example.org/" }) });
        assert.equal(result.code, "blocked", op);
        assert.deepEqual(calls, []);
    }
});

test("switch wraps only inside a still-background window", async () => {
    const { api, win, calls, run } = fixture();
    win.focused = false;
    assert.deepEqual((await run({ op: "switch", direction: "previous" })).ids, [33]);
    assert.deepEqual((await run({ op: "switch", direction: "next" })).ids, [31]);
    const get = api.windows.get;
    api.windows.get = id => { win.focused = true; return get(id); };
    assert.equal((await run({ op: "switch", index: 2 })).code, "stale");
    assert.deepEqual(calls, [{ id: 33, active: true }, { id: 31, active: true }]);
});

test("close checks exact survivors across windows, including selected background tabs", async () => {
    const { win, calls, run } = fixture();
    win.focused = false;
    const result = await run({ op: "close", count: 2 });
    assert.equal(result.code, "ok");
    assert.deepEqual(calls, [[31, 32]]);
    assert.deepEqual(result.ids, [31, 32]);
    assert.equal(win.tabs[0].id, 33);
    assert.equal(win.tabs[0].active, true);
    const moved = fixture();
    moved.api.tabs.query = async () => [...moved.win.tabs, { id: 32, windowId: 8 }];
    assert.notEqual((await moved.run({ op: "close", index: 2 })).code, "ok");
});

test("list discloses origins only; localhost requires an exact loopback name", async () => {
    const { run, add } = fixture();
    add(34, "http://[::1]:8000/priv");
    const list = await run({ op: "list" });
    assert.deepEqual(list.tabs[0], { index: 1, id: 31, active: true, origin: "https://example.org" });
    const local = await run({ op: "localhost" });
    assert.deepEqual(local.tabs.map(t => t.origin), ["http://localhost:9000", "http://[::1]:8000"]);
});

test("navigate opens an inactive tab unless an index explicitly selects a safe target", async () => {
    const { run, calls } = fixture();
    const args = { op: "navigate", url: "https://example.org" };
    assert.equal((await run(args)).code, "ok");
    assert.equal((await run({ ...args, index: 1 })).code, "blocked");
    assert.equal((await run({ ...args, index: 2 })).code, "ok");
    assert.deepEqual(calls, [{ windowId: 7, active: false, url: "https://example.org/" }, { id: 32, url: "https://example.org/" }]);
});

test("back, forward and reload verify document change without selecting the target", async () => {
    const { api, run, win } = fixture();
    for (const [op, method] of [["back", "goBack"], ["forward", "goForward"], ["reload", "reload"]]) {
        api.tabs[method] = async id => {
            assert.equal(id, 32);
            win.tabs[1].documentId = op;
        };
        assert.equal((await run({ op, index: 2 })).code, "ok");
        assert.equal(win.tabs[0].active, true);
    }
});

test("reopen copies eligible recently closed URLs once, never restores or activates a window", async () => {
    const { api, calls, run } = fixture();
    const session = {};
    api.storage = { session: { get: async () => session, set: async data => Object.assign(session, data) } };
    api.sessions = { getRecentlyClosed: async () => [
        { window: { id: 8 } },
        { tab: { sessionId: "a", url: "https://example.org/a" } },
        { tab: { sessionId: "b", url: "https://example.org/b" } },
    ] };
    assert.equal((await run({ op: "reopen", count: 2 })).code, "ok");
    assert.equal((await run({ op: "reopen" })).code, "not_found");
    assert.deepEqual(calls, ["a", "b"].map(path => ({ windowId: 7, active: false, url: `https://example.org/${path}` })));
});

const left = { x: -2560, y: 0, width: 2560, height: 1440, scale: 1.25, primary: false };
const primary = { x: 0, y: 0, width: 3840, height: 2160, scale: 2, primary: true };
const right = { x: 3840, y: 0, width: 1920, height: 1080, scale: 1, primary: false };
const displays = [left, primary, right];

function monitors() {
    const f = fixture();
    const { api, win } = f;
    Object.assign(win, { left: -2000, top: 40, width: 1280, height: 800, focused: false, state: "normal" });
    Object.assign(win.tabs[0], { url: "https://www.youtube.com/watch?v=playing", audible: true });
    const foreground = { ...win, id: 8, left: 40, focused: true, tabs: [
        { id: 41, index: 0, windowId: 8, active: true, audible: true, url: "https://www.youtube.com/watch?v=live" },
    ] };
    const windows = [foreground, win];
    api.windows.getLastFocused = () => { throw new Error("must not fall back to focus"); };
    api.windows.getAll = async () => structuredClone(windows);
    api.windows.get = async id => structuredClone(windows.find(w => w.id === id));
    return { ...f, foreground, windows };
}

test("opens two distinct repositories on the negative display, preserving both playing tabs and focus", async () => {
    const { api, win, calls, foreground } = monitors();
    const playing = structuredClone(win.tabs[0]);
    const other = structuredClone(foreground);
    const repos = ["https://github.com/example/one", "https://github.com/example/two"];
    for (const url of repos) {
        const args = { browser: "brave", op: "create", url, display: { ...left }, displays };
        const result = await execute(api, { id: "request", args: { browser: "brave", on_display: args } });
        assert.equal(result.code, "ok");
        assert.equal(result.window_id, 7);
        assert.deepEqual(result.ids, [win.tabs.at(-1).id]);
        assert.deepEqual(win.tabs.filter(tab => tab.active), [playing]);
        assert.deepEqual(foreground, other);
        assert.equal(win.focused, false);
    }
    assert.deepEqual(calls, repos.map(url => ({ windowId: 7, url, active: false })));
    assert.deepEqual(win.tabs.slice(-2).map(tab => tab.url), repos);
});

test("the right display starts after the primary's DIP width, not its physical width", async () => {
    const { run, win, calls } = monitors();
    win.left = 2000;
    const args = { browser: "chrome", op: "create", display: right, displays };
    assert.equal((await run(args)).code, "ok");
    assert.equal((await run({ ...args, window_id: 8 })).code, "display");
    assert.deepEqual(calls, [{ windowId: 7, active: false }]);
});

test("rejects incomplete, inconsistent, ambiguous or minimized display selections without guessing", async () => {
    const { run, win, windows, calls } = monitors();
    const args = { op: "create", display: left, displays };
    for (const bad of [
        { displays: undefined }, { display: undefined }, { display: null },
        { display: { ...left, scale: 1 } }, { displays: [primary, right] },
        { displays: [left, primary, { ...right, scale: 0 }] },
        { displays: [left, primary, { ...right, x: 3400 }] },
        { displays: [...displays, { ...left }] },
    ]) assert.equal((await run({ ...args, ...bad })).code, "display");
    for (const state of ["minimized", undefined]) {
        win.state = state;
        assert.equal((await run(args)).code, "display");
    }
    win.state = "normal";
    win.left = -win.width / 2;
    assert.equal((await run(args)).code, "display");
    win.left = -2000;
    windows.push({ ...win, id: 9 });
    assert.equal((await run(args)).code, "display");
    assert.deepEqual(calls, []);
    assert.equal((await run({ ...args, window_id: 7 })).code, "ok");
    assert.deepEqual(calls, [{ windowId: 7, active: false }]);
});

test("a window crossing displays before dispatch or during a batch stops further creation", async () => {
    for (const moveAfter of [0, 1]) {
        const { api, run, win, calls } = monitors();
        const get = api.windows.get;
        let reads = 0;
        api.windows.get = id => {
            if (++reads > 1 && calls.length === moveAfter) win.left = 50;
            return get(id);
        };
        const reply = await run({ op: "create", count: 2, display: left, displays });
        assert.notEqual(reply.code, "ok");
        assert.equal(reply.completed, 0);
        assert.equal(calls.length, moveAfter);
    }
});

test("an active playing source cannot be switched away, even if playback begins during selection", async () => {
    const { api, run, win, calls } = monitors();
    win.tabs[0].audible = false;
    const get = api.windows.get;
    let reads = 0;
    api.windows.get = id => {
        if (++reads === 2) win.tabs[0].audible = true;
        return get(id);
    };
    assert.equal((await run({ op: "switch", index: 2, display: left, displays })).code, "blocked");
    assert.deepEqual(calls, []);
});

test("create must observe the requested destination in the committed frame and final strip", async () => {
    for (const field of ["url", "pendingUrl"]) {
        const { api, run, win } = monitors();
        const frame = api.webNavigation.getFrame;
        api.webNavigation.getFrame = async request => {
            const committed = await frame(request);
            win.tabs.at(-1)[field] = "https://github.com/example/other";
            return committed;
        };
        const result = await run({ op: "create", display: left, displays, url: "https://github.com/example/requested" });
        assert.equal(result.code, "unverified");
        assert.equal(result.completed, 0);
        assert.deepEqual(result.ids, []);
    }
});
