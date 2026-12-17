// chrome.windows uses Chromium screen DIPs. Windows monitor coordinates are
// physical: start at the primary and join adjacent edges, not scaled origins.
const fields = ["x", "y", "width", "height", "scale", "primary"];
const coordinate = n => Number.isInteger(n) && n >= -2147483648 && n <= 2147483647;
const extent = n => Number.isInteger(n) && n > 0 && n <= 4294967295;
function valid(d) {
    return d && Object.keys(d).length === fields.length && coordinate(d.x) && coordinate(d.y) &&
        extent(d.width) && extent(d.height) && coordinate(d.x + d.width) && coordinate(d.y + d.height) &&
        Number.isFinite(d.scale) && d.scale >= 1 && d.scale <= 5 && d.primary === (d.x === 0 && d.y === 0);
}

function overlap(a, b) {
    return [Math.min(a.x + a.width, b.x + b.width) - Math.max(a.x, b.x),
        Math.min(a.y + a.height, b.y + b.height) - Math.max(a.y, b.y)];
}

function dips(d) {
    return { x: 0, y: 0,
        width: Math.ceil((d.x + d.width) / d.scale) - Math.floor(d.x / d.scale),
        height: Math.ceil((d.y + d.height) / d.scale) - Math.floor(d.y / d.scale) };
}

function adjacent(parent, anchor, d) {
    const [w, h] = overlap(parent, d);
    if (!(w === 0 && h > 0 || h === 0 && w > 0)) return;
    const child = dips(d);
    // Preserve alignment along the shared edge (Chromium CalculateDisplayPlacement).
    const offset = (axis, size) => {
        const start = d[axis] - parent[axis];
        const end = start + d[size] - parent[size];
        const span = anchor[size] - child[size];
        if (end === 0 && start !== 0) return span;
        if (start >= 0) return Math.floor(start / parent.scale);
        if (end <= 0) return span - Math.floor(-end / parent.scale);
        return Math.floor(start / d.scale);
    };
    if (w === 0) {
        child.x = anchor.x + (d.x < parent.x ? -child.width : anchor.width);
        child.y = anchor.y + offset("y", "height");
    } else {
        child.x = anchor.x + offset("x", "width");
        child.y = anchor.y + (d.y < parent.y ? -child.height : anchor.height);
    }
    return child;
}

export function displaySelector(target, displays) {
    if (!valid(target) || !Array.isArray(displays) || !displays.every(valid)) return;
    const selected = displays.find(d => fields.every(field => d[field] === target[field]));
    const primary = displays.find(d => d.primary);
    if (!selected || !primary) return;
    const screens = new Map([[primary, dips(primary)]]);
    const pending = [primary];
    while (pending.length) {
        const parent = pending.pop();
        for (const d of displays) {
            if (screens.has(d)) continue;
            const child = adjacent(parent, screens.get(parent), d);
            if (!child) continue;
            for (const [other, rect] of screens) {
                if (other === parent) continue;
                const [w, h] = overlap(d, other);
                const [dw, dh] = overlap(child, rect);
                // No cloned screens, alternate parents or order-dependent overlaps.
                if ((w >= 0 && h >= 0) || (dw > 0 && dh > 0)) return;
            }
            screens.set(d, child);
            pending.push(d);
        }
    }
    if (screens.size !== displays.length) return;
    return ({ state, left, top, width, height }) => {
        if (!["normal", "maximized", "fullscreen"].includes(state) || !coordinate(left) || !coordinate(top) ||
            !extent(width) || !extent(height) || !coordinate(left + width) || !coordinate(top + height)) return;
        const bounds = { x: left, y: top, width, height };
        for (const [d, rect] of screens) {
            const [w, h] = overlap(bounds, rect);
            if (w > 0 && h > 0 && (w - 1) * (h - 1) > width * height / 2) return d === selected;
        }
    };
}
