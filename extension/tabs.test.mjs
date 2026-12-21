import test from "node:test";
import assert from "node:assert/strict";
import { execute } from "./tabs.mjs";

const id = "0123456789abcdef0123456789abcdef";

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
            getAll: async () => [structuredClone(win)],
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
    const run = (args, signal) => execute(api, { id, protocol: 2, command: { browser: "brave", count: 1, ...args } }, signal);
    return { api, calls, win, run, add };
}

test("remote blank uses one explicit about:blank without changing selection or focus", async () => {
    const { win, run, calls } = fixture();
    win.focused = false;
    assert.deepEqual(await run({ op: "remote_blank" }), {
        id, requested: 1, completed: 1, code: "ok", ids: [103], window_id: 7,
    });
    assert.deepEqual(calls, [{ windowId: 7, active: false, url: "about:blank" }]);
    assert.equal(win.focused, false);
    assert.deepEqual(win.tabs.filter(tab => tab.active).map(tab => tab.id), [31]);
});

test("remote blank cannot target an address, selector, different browser or ambiguous window", async () => {
    const { win, api, run, calls } = fixture();
    for (const override of [{ url: "https://example.org" }, { browser: "chrome" }, { window_id: 7 }, { count: 2 }]) {
        assert.equal((await run({ op: "remote_blank", ...override })).code, "invalid");
    }
    api.windows.getAll = async () => [win, { ...win, id: 8 }];
    assert.equal((await run({ op: "remote_blank" })).code, "ambiguous");
    assert.deepEqual(calls, []);
});

test("remote blank never retries or confirms a changed, lost or redirected tab", async () => {
    for (const change of [
        (win, tab) => { tab.id = 31; },
        (win, tab) => { tab.windowId = 8; },
        win => { win.tabs.at(-1).url = "brave://newtab/"; },
        win => { win.tabs[0].active = false; win.tabs.at(-1).active = true; },
        win => { win.focused = false; },
        win => { win.incognito = true; },
        () => { throw new Error("lost reply"); },
    ]) {
        const { win, api, run, calls } = fixture();
        const create = api.tabs.create;
        api.tabs.create = async options => {
            const tab = await create(options);
            change(win, tab);
            return tab;
        };
        const result = await run({ op: "remote_blank" });
        assert.ok(["uncertain", "unverified"].includes(result.code));
        assert.equal(calls.length, 1);
    }
});

test("creates exactly three inactive tabs in the specified existing window", async () => {
    const { api, win, calls, run } = fixture();
    api.windows.getAll = () => { throw new Error("must not guess another window"); };
    const result = await run({ op: "create", count: 3, window_id: 7 });
    assert.deepEqual(calls, Array(3).fill({ windowId: 7, active: false }));
    assert.deepEqual(result, { id, code: "ok", requested: 3, completed: 3, ids: [103, 104, 105], window_id: 7 });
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
    assert.equal((await run({ op: "create", window_id: 7 })).code, "blocked");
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
    assert.deepEqual(list.tabs[0], { index: 1, id: 31, window_id: 7, active: true, origin: "https://example.org" });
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
        const result = await execute(api, { id, protocol: 2, command: args });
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

test("last two closes the right edge rather than the selection, and never the whole strip", async () => {
    const { calls, run, win } = fixture();
    assert.equal((await run({ op: "close", count: 3, direction: "last" })).code, "blocked");
    assert.equal((await run({ op: "close", count: 2, direction: "next" })).code, "invalid");
    assert.equal((await run({ op: "close", count: 2, index: 2, direction: "last" })).code, "invalid");
    const result = await run({ op: "close", count: 2, direction: "last" });
    assert.equal(result.code, "ok");
    assert.deepEqual(calls, [[32, 33]]);
    assert.deepEqual(result.ids, [32, 33]);
    assert.equal(win.tabs[0].id, 31);
});

test("discovery identifies localhost in a different window and never guesses a mutation target", async () => {
    const { run, calls, foreground } = monitors();
    for (const args of [{ op: "close", direction: "last" }, { op: "create" }, { op: "switch", index: 2 }]) {
        assert.equal((await run(args)).code, "ambiguous");
    }
    assert.deepEqual(calls, []);
    const found = await run({ op: "localhost" });
    assert.equal(found.window_id, 7);
    assert.equal(found.tabs[0].id, 32);
    foreground.tabs[0].url = "https://localhost:3000/?password=private";
    const multiple = await run({ op: "localhost" });
    assert.equal(multiple.window_id, null);
    assert.deepEqual(multiple.tabs.map(tab => tab.window_id), [8, 7]);
    assert.equal(JSON.stringify(multiple).includes("private"), false);
    assert.equal((await run({ op: "localhost", window_id: 8 })).tabs[0].id, 41);
});

test("lost native port stops the next creation, even with no pending response", async () => {
    const { api, run, calls } = fixture();
    const connection = new AbortController();
    const create = api.tabs.create;
    api.tabs.create = async options => {
        const created = await create(options);
        connection.abort();
        return created;
    };
    const result = await run({ op: "create", count: 3 }, connection.signal);
    assert.notEqual(result.code, "ok");
    assert.equal(calls.length, 1);
});

test("rejects stale envelopes and unknown selectors before any tab API call", async () => {
    const { api, calls, run } = fixture();
    const command = { browser: "brave", op: "create" };
    assert.equal((await execute(api, { id, args: command })).code, "invalid");
    assert.equal((await execute(api, { id: "", protocol: 2, command })).code, "invalid");
    assert.equal((await run({ ...command, monitor: "left" })).code, "invalid");
    assert.deepEqual(calls, []);
});

test("a status challenge returns only identity and never reads a tab", async () => {
    const api = { runtime: { id: "abcdefghijklmnopabcdefghijklmnop" } };
    const command = { browser: "chrome", op: "status" };
    assert.deepEqual(await execute(api, { id, protocol: 2, command }),
        { id, protocol: 2, browser: "chrome", extension_id: api.runtime.id });
});

test("an intervening navigation cannot be reported as the requested one or closed by stale index", async () => {
    const { api, run, win, calls } = fixture();
    const frame = api.webNavigation.getFrame;
    api.webNavigation.getFrame = async args => {
        const committed = await frame(args);
        if (calls.length) win.tabs[1].pendingUrl = "https://example.org/unrelated";
        return committed;
    };
    assert.equal((await run({ op: "navigate", index: 2, url: "https://example.org" })).code, "unverified");
    assert.equal((await run({ op: "close", index: 2 })).code, "stale");
    assert.equal(calls.length, 1);
});

test("a lost create acknowledgement does not repeat the same recent session", async () => {
    const { api, run, calls } = fixture();
    const session = {};
    api.storage = { session: { get: async () => session, set: async data => Object.assign(session, data) } };
    api.sessions = { getRecentlyClosed: async () => [{ tab: { sessionId: "a", url: "https://example.org/a" } }] };
    const create = api.tabs.create;
    api.tabs.create = async options => { await create(options); throw new Error("lost reply"); };
    assert.equal((await run({ op: "reopen" })).code, "unverified");
    assert.equal((await run({ op: "reopen" })).code, "not_found");
    assert.equal(calls.length, 1);
});

test("a pending new tab is observed without replay; an unrelated destination never counts", async () => {
    const { api, run, calls, win } = fixture();
    const get = api.windows.get;
    let reads = 0;
    api.windows.get = async id => {
        const snapshot = await get(id);
        if (!reads++) Object.assign(snapshot.tabs.at(-1), { url: "", pendingUrl: "chrome://newtab/" });
        return snapshot;
    };
    assert.equal((await run({ op: "create" })).code, "ok");
    assert.equal(calls.length, 1);
    const create = api.tabs.create;
    api.tabs.create = async options => {
        const result = await create(options);
        win.tabs.at(-1).url = "https://example.org/unrelated";
        return result;
    };
    assert.equal((await run({ op: "create" })).code, "unverified");
    assert.equal(calls.length, 2);
});

test("reopen never substitutes a tab from a different known window", async () => {
    const { api, run, calls } = fixture();
    api.storage = { session: { get: async () => ({}) } };
    api.sessions = { getRecentlyClosed: async () => [
        { tab: { sessionId: "a", windowId: 8, url: "https://example.org/" } },
        { tab: { sessionId: "b", windowId: 7, url: "https://example.net/" } },
    ] };
    assert.equal((await run({ op: "reopen", window_id: 7 })).code, "blocked");
    assert.deepEqual(calls, []);
});
