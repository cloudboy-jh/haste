import { execute } from "./tabs.mjs";

// A native port keeps the MV3 worker alive. Reconnect the transport only:
// an interrupted command might already have taken effect and is never replayed.
let current;
let running = false;
function connect() {
    if (current || running) return;
    const port = chrome.runtime.connectNative("com.haste.tabs");
    current = port;
    port.onDisconnect.addListener(() => {
        void chrome.runtime.lastError;
        current = undefined;
        chrome.alarms.create("reconnect", { delayInMinutes: 0.5 });
    });
    port.onMessage.addListener(async request => {
        if (running || port !== current) return;
        running = true;
        try {
            const reply = await execute(chrome, request);
            if (port === current) port.postMessage(reply);
        } finally {
            running = false;
        }
    });
}

chrome.runtime.onStartup.addListener(connect);
chrome.runtime.onInstalled.addListener(connect);
chrome.alarms.onAlarm.addListener(connect);
connect();
