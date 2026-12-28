// Logical points, sRGB-blended target, premultiplied output.
struct HoloUniforms {
    size: vec4<f32>,       // viewport size, pill size
    geom: vec4<f32>,       // center, corner radius, pixels per point
    anim: vec4<f32>,       // phase, voice, finish, emphasis
    weights: vec4<f32>,    // working, approval, pearl, error
    matrix: vec4<f32>,     // center, pitch, reveal
    bands: array<vec4<f32>, 7>, // 27 columns, then command tint
    panel: vec4<f32>,      // center relative to pill, size
    join: vec4<f32>,       // progress, direction, radius, throat width
    mercury: vec4<f32>,    // idle weight (-1 off), hover, pointer x, direction (0 in window)
    hare: vec4<f32>,       // offset, stretch, tilt
    details: vec4<f32>,    // lower/upper ear rotation, eye stretch, glow boost
    slot: vec4<f32>,       // hare center, width, Pearl theme flag
};

@group(0) @binding(0) var<uniform> u: HoloUniforms;
@group(0) @binding(1) var hare_art: texture_2d<f32>;
@group(0) @binding(2) var hare_sampler: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) point: vec2<f32>,
};

@vertex
fn holo_vertex(@builtin(vertex_index) idx: u32) -> VsOut {
    let margin = select(17.0, 1.0, u.anim.z >= 2.0 && u.mercury.x <= 0.0);
    let extent = u.size.zw * 0.5 + vec2<f32>(margin);
    let corner = vec2<f32>(f32(idx & 1u), f32(idx >> 1u));
    var lo = -extent;
    var hi = extent;
    if (u.join.x > 0.0) {
        let bounds = u.panel.zw * 0.5 + vec2<f32>(17.0);
        lo = min(lo, u.panel.xy - bounds);
        hi = max(hi, u.panel.xy + bounds);
    }
    let pt = u.geom.xy + mix(lo, hi, corner);
    var out: VsOut;
    out.pos = vec4<f32>((pt / u.size.xy * 2.0 - 1.0) * vec2<f32>(1.0, -1.0), 0.0, 1.0);
    out.point = pt;
    return out;
}

// Distance clockwise from top center, in turns. Project onto the two straight
// runs and quarter circle rather than taking a polar angle: on a long capsule
// that would bunch all the color changes around its center.
fn perimeter(p: vec2<f32>, straight: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - straight;
    let arc = r * 1.570796327;
    let quarter = straight.x + arc + straight.y;
    var s = abs(p.x);
    if (q.x > 0.0) {
        if (q.y > 0.0) {
            s = straight.x + r * atan2(q.x, q.y);
        } else {
            s = quarter - abs(p.y);
        }
    }
    s = select(s, 2.0 * quarter - s, p.y > 0.0);
    return select(s, 4.0 * quarter - s, p.x < 0.0) / (4.0 * quarter);
}

const TAU = 6.283185307;
const VIOLET = vec3<f32>(0.655, 0.545, 0.980);
const GOLD = vec3<f32>(0.990, 0.658, 0.222);
const CORAL = vec3<f32>(0.985, 0.413, 0.446);
const PEARL = vec3<f32>(0.922, 0.935, 1.000);

fn band(i: u32) -> f32 {
    return u.bands[i / 4u][i % 4u];
}

const AMETHYST = vec3<f32>(0.58, 0.32, 0.98);
const SILVER = vec3<f32>(0.98, 0.98, 1.0);

fn light_shell() -> bool {
    return u.slot.w > 0.0;
}

// Keep Mercury's highlights and shadows, not its shifting hues.
fn pill_foil(turn: f32, depth: f32, phase: f32, energy: f32) -> vec3<f32> {
    let film = foil(turn, depth, phase, energy);
    if (u.bands[6].w == 0.0) { return film; }
    return mix(AMETHYST, SILVER, smoothstep(0.42, 0.85, film.g));
}

fn dots(p: vec2<f32>, base: vec3<f32>, aa: f32) -> vec3<f32> {
    let pitch = u.matrix.z;
    if (pitch <= 0.0) { return base; }
    let point = (p - u.matrix.xy) / pitch;
    let cell = round(point);
    let row = abs(cell.y);
    if (abs(cell.x) > 13.0 || row > 3.0) { return base; }

    let i = u32(cell.x + 13.0);
    let reduced = u.anim.z == 3.0;
    let energy = band(i);
    let adjacent = max(band(max(i, 1u) - 1u), band(min(i + 1u, 26u)));
    let height = 3.4 * energy * u.matrix.w;
    let near = max(height, 2.65 * adjacent * u.matrix.w);
    let proximity = 0.28 * smoothstep(row - 1.4, row + 0.25, near);
    let body = smoothstep(row - 0.76, row + 0.22, height);
    let center = select(0.32 + 0.68 * smoothstep(0.0, 0.36, energy), 0.0, row > 0.0);
    let lit = select(select(max(body, proximity), center, row == 0.0), center, reduced);
    let light = lit * u.matrix.w;
    let radius = pitch * (0.205 + select(0.13 * light, 0.07, reduced));
    let dist = length(point - cell) * pitch;
    let coverage = 1.0 - smoothstep(radius - aa, radius + aa, dist);
    if (coverage == 0.0) { return base; }

    // A single foil reflection spans the grid. Only speech drives its height.
    let film = pill_foil(0.31 * cell.x / 26.0 + 0.1, 0.5 + cell.y * 0.06, u.anim.x, u.anim.y);
    let crest = smoothstep(0.66, 1.0, energy) * smoothstep(1.0, 3.0, row);
    let pigment = mix(film, PEARL, 0.16 + 0.8 * crest);
    if (light_shell()) {
        let contrast = mix(vec3<f32>(0.16, 0.11, 0.32), pigment, 0.46);
        return mix(base, mix(vec3<f32>(0.82, 0.82, 0.88), contrast, light), coverage * u.matrix.w);
    }
    let graphite = vec3<f32>(0.16, 0.17, 0.21);
    return mix(base, mix(graphite, pigment, light), coverage * u.matrix.w);
}

// Match Mercury.metal in logical points, measured inward from the silhouette.
fn mercury_width(x: f32, radius: f32, spread: f32) -> f32 {
    let straight = u.size.z * 0.5 - radius;
    let caps = smoothstep(straight - radius * 0.55, straight + radius, abs(x));
    if (u.mercury.w == 0.0) { return 1.55 + caps * 0.38 + spread * 0.3; }
    return clamp(radius * 0.09, 3.0, 4.5) + caps * 0.65 + spread * 0.45;
}

fn mercury_edge(d: f32, width: f32, aa: f32) -> f32 {
    let bevel = 1.0 - 0.72 * smoothstep(0.42, 1.0, -d / width);
    return smoothstep(-width - aa, -width + aa, d) * bevel;
}

// During the first 60 ms both reflections run toward the mark.
fn mercury_shell(p: vec2<f32>, d: f32, base: vec3<f32>, width: f32, aa: f32) -> vec3<f32> {
    let t = 1.0 - u.mercury.x;
    let rest = 1.0 - smoothstep(0.21, 0.64, t);
    if (rest == 0.0) { return base; }

    let half_size = u.size.zw * 0.5;
    let y = p.y / half_size.y;
    let hover = u.mercury.y;
    let pointer = u.mercury.z * hover;
    let catchlight = hover * (1.0 - smoothstep(0.0, 0.67, abs(p.x / half_size.x - pointer)));
    let gather = smoothstep(0.0, 0.21, t);
    let arc = smoothstep(-5.0, half_size.y - 3.0, abs(p.x) - (half_size.x - half_size.y));
    let travel = abs(p.x) - (1.0 - gather) * (half_size.x - 4.0);
    let pool = mix(arc, 1.0 - smoothstep(0.0, 16.0, abs(travel)), gather);
    let slope = y * clamp(p.x / 14.0, -1.0, 1.0) - 0.28 * pointer;
    let key = 1.0 - smoothstep(0.0, 0.79, abs(slope - 0.48));
    let fill = 1.0 - smoothstep(0.0, 0.55, abs(slope + 0.64));
    let flare = mix(0.23 + 0.77 * key + 0.42 * fill, 1.0, gather);

    let sky = clamp(0.5 - 0.5 * y, 0.0, 1.0);
    let ink = vec3<f32>(0.031, 0.034, 0.049) + vec3<f32>(0.045, 0.048, 0.066) * sky * sky;
    let sheen = (0.035 + 0.08 * sky + 0.09 * catchlight) * exp2(0.43 * min(0.0, d + width));
    var body = ink + PEARL * sheen;
    if (light_shell()) {
        let shade = exp2(0.44 * min(0.0, d + width));
        body = mix(vec3<f32>(0.941, 0.945, 0.985), vec3<f32>(1.0), sky);
        body += (0.085 * catchlight - 0.12) * PEARL * shade;
    }
    if (d > -width - aa) {
        let depth = clamp(-d / width, 0.0, 1.0);
        let crown = 0.35 + 0.15 * slope + 0.08 * pointer;
        let softbox = 1.0 - smoothstep(0.0, 0.37, abs(depth - crown));
        let glint = 1.0 - smoothstep(0.0, 0.13, abs(depth - crown));
        let echo = 1.0 - smoothstep(0.0, 0.18, abs(depth - 0.86));
        var metal = PEARL;
        if (u.anim.z > 0.0 && pool > 0.0) {
            let turn = 0.008 * p.x + 0.19 * y - 0.07 * pointer;
            metal = mix(pill_foil(turn, depth, 1.8 * gather, hover), PEARL, 0.39 + 0.48 * glint);
        }
        let light = 0.58 + flare * (0.30 * softbox + 0.22 * glint + 0.20 * echo);
        let lip = PEARL * (0.38 + 0.16 * sky + 0.32 * catchlight);
        var chrome = mix(lip, metal * light, pool);
        if (u.mercury.w == 0.0 || light_shell()) {
            let arc_turn = perimeter(p, vec2<f32>(half_size.x - half_size.y, 0.0), half_size.y);
            let film = pill_foil(arc_turn - 0.04 * pointer, depth, u.anim.x + gather, hover);
            let tint = select(PEARL, film, u.anim.z > 0.0);
            chrome = mix(tint, PEARL, 0.28 + 0.36 * glint) * (0.9 + 0.1 * flare);
            if (light_shell()) {
                chrome *= 0.71 + 0.26 * softbox;
            }
        }
        let highlight = 0.38 * (1.0 - smoothstep(0.0, 0.34, depth));
        body = mix(body, mix(chrome, PEARL, highlight), mercury_edge(d, width, aa));
    }
    return mix(base, body, rest);
}

// The chevron grows out of the same edge that will form the menu throat.
fn chevron(p: vec2<f32>, hover: f32, aa: f32) -> f32 {
    let point = vec2<f32>(abs(p.x), 0.5 * u.size.w - p.y * u.mercury.w);
    let tip = point - vec2<f32>(0.0, 0.65 + 2.35 * hover);
    let wing = vec2<f32>(1.5 + 2.5 * hover, 3.0 * hover);
    let edge = tip - wing * clamp(dot(tip, wing) / dot(wing, wing), 0.0, 1.0);
    return hover * (1.0 - smoothstep(0.73 - aa, 0.73 + aa, length(edge)));
}

// Inverse rotation about an artwork pivot. Work in canvas heights, not
// square UVs, so the 2093 x 1486 artwork never shears. Match Mercury.metal.
const CANVAS = vec2<f32>(2093.0 / 1486.0, 1.0);

fn unturn(p: vec2<f32>, pivot: vec2<f32>, angle: f32) -> vec2<f32> {
    let center = pivot * CANVAS;
    let v = p - center;
    let a = radians(angle);
    return center + cos(a) * v + sin(a) * vec2<f32>(v.y, -v.x);
}

fn layer(row: f32, p: vec2<f32>, pixels: f32) -> vec4<f32> {
    let uv = p / CANVAS;
    if (any(abs(uv - 0.5) > vec2<f32>(0.5))) { return vec4<f32>(0.0); }
    // At desktop scale the mouth can be thinner than a pixel. Filter over
    // that pixel's footprint so fine lines don't blink out during a bounce.
    let d = vec2<f32>(0.25 / pixels) / CANVAS / vec2<f32>(1.0, 5.0);
    let inset = 0.5 / 182.0 + d.y * 5.0;
    let at = vec2<f32>(uv.x, (row + clamp(uv.y, inset, 1.0 - inset)) / 5.0);
    if (pixels >= 91.0) { return textureSampleLevel(hare_art, hare_sampler, at, 0.0); }
    let cross = vec2<f32>(d.x, -d.y);
    return 0.25 * (textureSampleLevel(hare_art, hare_sampler, at + d, 0.0)
                 + textureSampleLevel(hare_art, hare_sampler, at - d, 0.0)
                 + textureSampleLevel(hare_art, hare_sampler, at + cross, 0.0)
                 + textureSampleLevel(hare_art, hare_sampler, at - cross, 0.0));
}

fn over_layer(base: vec3<f32>, art: vec4<f32>) -> vec3<f32> {
    return art.rgb + base * (1.0 - art.a);
}

fn mascot(local: vec2<f32>, size: f32, base: vec3<f32>) -> vec3<f32> {
    if (size <= 0.0 || any(abs(local) > vec2<f32>(0.85, 0.70) * size)) { return base; }
    let center = vec2<f32>(0.7166, 0.6905);
    let point = local / size + 0.5 * CANVAS - 0.80 * u.hare.xy;
    let pivot = center * CANVAS;
    let head = pivot + (unturn(point, center, u.hare.w) - pivot) / vec2<f32>(1.0 - u.hare.z, 1.0 + u.hare.z);
    let lower = unturn(head, vec2<f32>(0.5690, 0.5316), u.details.x);
    let upper = unturn(head, vec2<f32>(0.6312, 0.4240), u.details.y);
    let eye = vec2<f32>(head.x, 0.662 + (head.y - 0.662) / (1.0 + u.details.z));
    let pixels = size * u.geom.w;
    var color = over_layer(base, layer(0.0, head, pixels) * (0.36 + u.details.w));
    color = over_layer(color, layer(1.0, head, pixels));
    color = over_layer(color, layer(2.0, lower, pixels));
    color = over_layer(color, layer(3.0, upper, pixels));
    return over_layer(color, layer(4.0, eye, pixels));
}

fn face(p: vec2<f32>, base: vec3<f32>, aa: f32) -> vec3<f32> {
    let matrix = u.anim.z >= 2.0;
    if (u.mercury.x < 0.0) {
        var body = base;
        if (matrix) { body = dots(p, base, aa); }
        return mascot(p - u.slot.xy, u.slot.z * 0.94, body);
    }

    let t = 1.0 - u.mercury.x;
    let glide = smoothstep(0.21, 0.57, t);
    let hover = u.mercury.y * (1.0 - smoothstep(0.0, 0.21, t)) * (1.0 - smoothstep(0.0, 0.25, u.join.x));
    let radius = 0.5 * u.size.w;
    let inset = select(0.0, 14.0, u.mercury.w != 0.0);
    let x = -(0.5 * u.size.z - 1.10 * radius - inset) * glide;
    let local = p - vec2<f32>(x, 0.04 * radius * glide - 1.1 * hover * u.mercury.w);
    let gather = smoothstep(0.0, 0.21, t) * (1.0 - smoothstep(0.21, 0.53, t));
    // Leave clearance opposite the chevron even at the peak of a twitch.
    let size = radius * (1.80 - 0.10 * (gather + hover) - 0.57 * glide);
    var body = base;

    // A single filament unspools behind the hare and resolves into columns.
    // Its position depends only on transition progress, so reversal retraces it.
    if (t > 0.0 && t < 0.79 && u.anim.z > 0.0) {
        let lens = local * vec2<f32>(0.062, 0.082);
        body += VIOLET * (0.31 * gather * exp2(-dot(lens, lens)));
        let flow = u.matrix.w;
        let head = mix(x + 8.0, u.matrix.x + 13.0 * u.matrix.z, flow);
        let wake = smoothstep(-2.0, 10.0, local.x) * (1.0 - smoothstep(0.0, 6.0, p.x - head));
        let power = 4.0 * flow * (1.0 - flow) * wake;
        if (power > 0.0 && abs(p.y) < 5.0) {
            let thread = 1.0 - smoothstep(0.58 - aa, 0.58 + aa, abs(p.y));
            let pigment = pill_foil(0.003 * p.x + 0.058, 0.5, u.anim.x, u.anim.y);
            body = mix(body, pigment, power * (0.72 * thread + 0.23 * exp2(-abs(p.y))));
        }
    }
    if (matrix && u.matrix.w >= 1.0) {
        body = dots(p, body, aa);
    } else if (matrix && u.matrix.w > 0.0 && local.x > 8.0) {
        let along = (p.x - u.matrix.x) / (27.0 * u.matrix.z) + 0.5;
        let reveal = smoothstep(0.0, 0.42, u.matrix.w - 0.58 * clamp(along, 0.0, 1.0));
        body = mix(body, dots(p, body, aa), reveal * smoothstep(0.86 * radius, radius, local.x));
    }
    if (hover > 0.0 && u.mercury.w != 0.0) {
        let mark = select(PEARL, vec3<f32>(0.22, 0.16, 0.36), light_shell());
        body = mix(body, mark, 0.88 * chevron(p, hover, aa));
    }

    return mascot(local, size, body);
}

fn rounded(p: vec2<f32>, half_size: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - half_size + vec2<f32>(r);
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

// Blend the *distances* before painting. The two concave shoulders and the
// capsule share a single antialiased lip, including when the motion reverses.
fn fuse(a: f32, b: f32, k: f32) -> f32 {
    let t = max(k - abs(a - b), 0.0);
    return min(a, b) - 0.25 * t * t / k;
}

fn liquid(p: vec2<f32>, capsule: f32) -> vec4<f32> {
    let t = u.join.x;
    let axis = u.join.y;
    let throat = 0.5 * u.join.w;
    let half_body = u.panel.zw * 0.5;
    let near = axis * u.panel.y - half_body.y;
    let reach = 0.5 * (near + min(half_body.y, 13.0));
    let point = vec2<f32>(p.x, p.y * axis - reach);
    let bridge = rounded(point, vec2<f32>(throat, reach), min(7.0, reach));
    let body = rounded(p - u.panel.xy, half_body, min(u.join.z, min(half_body.x, half_body.y)));
    let tension = smoothstep(0.0, 0.22, t);
    let neck = fuse(capsule, bridge, 0.1 + 17.0 * tension);
    let d = fuse(neck, body, 0.1 + 19.0 * tension);
    if (d > 16.0) { return vec4<f32>(0.0); }

    let tone = clamp(0.5 - p.y / max(2.0 * u.panel.w, 1.0), 0.0, 1.0);
    let dark = vec3<f32>(0.031, 0.033, 0.049) + tone * vec3<f32>(0.027, 0.027, 0.033);
    let ink = select(dark, mix(vec3<f32>(0.94, 0.94, 0.98), SILVER, tone), light_shell());
    let mercury = u.mercury.x > 0.0 && capsule < 8.0;
    if (d < -12.0 && !mercury) { return vec4<f32>(ink, 1.0); }

    let aa = 0.60 / u.geom.w;
    let shoulder = vec2<f32>(abs(p.x) - throat, axis * p.y - near + 7.0);
    let lens = 1.0 - smoothstep(4.0, 49.0, length(shoulder));
    let pulse = 4.0 * t * (1.0 - t);
    let travel = abs(p.x - (1.9 * t - 0.95) * u.panel.z);
    let sweep = pulse * (1.0 - smoothstep(0.0, 98.0, travel));
    var rim = select(vec3<f32>(0.215, 0.22, 0.262), vec3<f32>(0.62, 0.61, 0.73), light_shell()) + tone * 0.084;
    var bevel = 1.0;
    var light = 0.0;
    if (u.anim.z > 0.0) {
        light = min(1.0, 0.78 * tension + 0.22 * lens + 0.66 * sweep);
        bevel += light * (0.55 + 2.0 * pulse);
        let arc = 0.005 * p.x + 0.013 * p.y + 0.16 * t;
        let metal = pill_foil(arc, clamp(-d / bevel, 0.0, 1.0), 5.0 * t, pulse);
        let chrome = mix(metal, PEARL, 0.23 + 0.27 * cos(0.28 * shoulder.y));
        rim = mix(rim, mix(chrome, PEARL, 0.32), light);
    }
    let lip = smoothstep(-bevel - aa, -bevel + aa, d);
    let shine = light * 0.18 * exp(-0.47 * max(-d - bevel, 0.0));
    var pigment = mix(ink + rim * shine, rim, lip);
    if (mercury) {
        // Use the fused distance here too: no second rim across the throat.
        let width = mercury_width(p.x, 0.5 * u.size.w, 0.0);
        let shell = mercury_shell(p, d, pigment, width, aa);
        pigment = mix(shell, pigment, smoothstep(0.0, 8.0, capsule));
    }
    let shadow = select(0.36, 0.16, light_shell()) * (1.0 - smoothstep(0.0, 16.0, d));
    return mix(vec4<f32>(0.0, 0.0, 0.0, shadow), vec4<f32>(pigment, 1.0), smoothstep(-aa, aa, -d));
}

@fragment
fn holo_fragment(in: VsOut) -> @location(0) vec4<f32> {
    let p = in.point - u.geom.xy;
    let half_size = u.size.zw * 0.5;
    let r = min(u.geom.z, min(half_size.x, half_size.y));
    let straight = half_size - vec2<f32>(r);
    let q = abs(p) - straight;
    let d = length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
    if (u.join.x > 0.0 && u.anim.w > 0.0 && r > 0.0) {
        var surface = liquid(p, d);
        if (d < 0.0) {
            surface = vec4<f32>(face(p, surface.rgb, 0.60 / u.geom.w), surface.a);
        }
        return surface;
    }
    if (d > 16.0 || u.anim.w == 0.0 || r <= 0.0) {
        return vec4<f32>(0.0);
    }

    if (u.anim.z >= 2.0 || u.mercury.x >= 0.0) {
        let aa = 0.60 / u.geom.w;
        var shadow = 0.32 * max(u.mercury.x, 0.0) * (1.0 - smoothstep(0.0, 15.0, d));
        var air = vec3<f32>(0.0);
        if ((u.mercury.w == 0.0 || light_shell()) && d > -aa) {
            if (light_shell()) {
                let lift = rounded(p - vec2<f32>(0.0, 4.0), half_size, r);
                shadow = 0.14 * max(u.mercury.x, 0.0) * (1.0 - smoothstep(-3.0, 12.0, lift));
                air = vec3<f32>(0.20, 0.17, 0.31) * shadow;
            } else {
                shadow *= 0.37;
                air = VIOLET * shadow;
            }
        }
        if (d >= aa) {
            return vec4<f32>(air, shadow);
        }
        let alpha = smoothstep(-aa, aa, -d);
        let graphite = vec3<f32>(0.18, 0.19, 0.225);
        let obsidian = vec3<f32>(0.035, 0.039, 0.055);
        let width = mercury_width(p.x, r, smoothstep(0.21, 0.57, 1.0 - u.mercury.x));
        var shell = mix(obsidian, graphite, mercury_edge(d, width, aa));
        if (light_shell()) {
            shell = mix(SILVER, vec3<f32>(0.61, 0.60, 0.73), mercury_edge(d, width, aa));
        }
        if (u.mercury.x > 0.0) {
            shell = mercury_shell(p, d, shell, width, aa);
        }
        let color = mix(vec4<f32>(air, shadow), vec4<f32>(face(p, shell, aa), 1.0), alpha);
        if (u.mercury.w == 0.0 && u.anim.w < 1.0) {
            let gray = dot(color.rgb, vec3<f32>(0.213, 0.715, 0.072));
            return vec4<f32>(vec3<f32>(gray), color.a) * u.anim.w;
        }
        return color;
    }

    let aa = 0.58 / u.geom.w;
    let y = clamp(0.5 - p.y / u.size.w, 0.0, 1.0);
    let dark = vec3<f32>(0.035, 0.037, 0.056) + vec3<f32>(0.043, 0.040, 0.053) * y * y;
    let ink = select(dark, mix(vec3<f32>(0.94, 0.945, 0.985), vec3<f32>(1.0), y), light_shell());
    if (d < -16.0) {
        return vec4<f32>(face(p, ink, aa), 1.0);
    }

    let work = u.weights.x;
    let approval = u.weights.y;
    let done = u.weights.z;
    let fault = u.weights.w;
    let iridescent = max(0.0, 1.0 - approval - done - fault);
    let voice = u.anim.y;
    let mercury = mercury_width(p.x, r, 1.0 - work);
    var width = mix(1.35, mercury, iridescent);
    var bloom = 0.0;
    var rim = VIOLET * iridescent + GOLD * approval + PEARL * done + CORAL * fault;
    if (u.anim.z > 0.0) {
        let phase = u.anim.x;
        let s = perimeter(p, straight, r);
        let a = TAU * s;

        // Speech gathers two moving pools of metal, compressing the bands
        // at their crests. The slower release lets them spread out again.
        let wave = 2.0 * a - phase + 0.72 * sin(3.0 * a + phase);
        let crest = 0.5 + 0.5 * cos(wave);
        let pool = crest * crest;
        let swell = 0.5 + 0.5 * sin(3.0 * a - phase + 1.15 * crest);
        let pull = (0.009 + 0.034 * voice) * sin(wave);

        // Positive distance lies behind the clockwise leading edge. Keep
        // both ends of the wake at zero across the wrap opposite the head.
        let lag = fract(phase / TAU - s + 0.5) - 0.5;
        let wake = work * smoothstep(-0.035, 0.01, lag) * (1.0 - smoothstep(0.01, 0.32, lag));
        let head = work * (1.0 - smoothstep(0.0, 0.038, abs(lag)));
        let gathering = voice * (0.25 + 1.45 * pool);
        width = iridescent * mercury + approval * (1.73 + 0.62 * swell)
            + done * (1.28 + 0.30 * crest) + fault * (1.70 + 0.25 * crest);
        if (work > 0.0) {
            width += work * pow(0.5 + 0.5 * cos(a - phase), 9.0);
        }

        // Sample the bevel only on the metal. The light on both sides
        // comes from its crown, not from the darker reflection at the lip.
        let depth = clamp(-d / width, 0.0, 1.0);
        let reflected = mix(depth, 0.4, smoothstep(0.0, 1.5, max(d, -d - width)));
        let film = pill_foil(s + pull, reflected, phase, min(voice + wake, 1.0));
        let shine = smoothstep(0.48, 0.98, film.g);
        let flowing = mix(film * (1.0 - 0.16 * work), VIOLET, 0.38 * wake);
        let leading = mix(flowing, PEARL, min(0.39 * wake + 0.9 * head, 1.0));
        let honey = mix(GOLD, vec3<f32>(1.0, 0.951, 0.782), 0.22 * crest + 0.78 * shine);
        let pearl = mix(vec3<f32>(0.715, 0.674, 0.911), PEARL, 0.29 + 0.47 * crest + 0.24 * shine);
        let coral = mix(CORAL, vec3<f32>(1.0, 0.750, 0.676), 0.31 * crest + 0.53 * shine);
        rim = leading * iridescent + honey * approval + pearl * done + coral * fault;
        bloom = iridescent * (0.082 + 0.075 * pool + 0.072 * shine)
            + 0.077 * gathering + 0.117 * wake + 0.063 * head
            + approval * (0.11 + 0.086 * shine) + 0.052 * done + 0.112 * fault;
    }
    rim *= u.anim.w;

    // One device pixel of coverage at each lip; the softer reflections do
    // not blur the silhouette or change the native input region.
    let coverage = 1.0 - smoothstep(-aa, aa, d);
    let edge = mix(smoothstep(-width - aa, -width + aa, d), mercury_edge(d, width, aa), iridescent);
    let outside = max(d, 0.0);
    let shadow = select(0.30, 0.15, light_shell()) * (1.0 - smoothstep(1.0, 14.0, outside));
    let halo = bloom * exp(-outside * 0.285) * (1.0 - smoothstep(10.0, 16.0, outside));
    let air = vec4<f32>(rim * halo, halo + shadow * (1.0 - halo));
    let inward = max(-d - width, 0.0);
    let sheen = (0.043 + 0.043 * y + 0.45 * bloom) * exp(-inward * 0.36);
    let body = ink + rim * sheen * smoothstep(-16.0, -10.0, d);
    return mix(air, vec4<f32>(face(p, mix(body, rim, edge), aa), 1.0), coverage);
}
