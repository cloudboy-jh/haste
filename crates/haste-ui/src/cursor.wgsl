// Local points, straight sRGB materials, premultiplied output.
struct CursorUniforms {
    info: vec4f, // viewport, phase in radians, opacity
    tip: vec4f,  // position and reflection about the hotspot
    flow: vec4f, // travel direction, pull, arrival time
    click: f32,
    scale: f32,
    holographic: f32,
    segments: u32,
    trail: array<vec4f, 17>, // xy, arc length from head, remaining life
};

@group(0) @binding(0) var<uniform> u: CursorUniforms;

struct VsOut {
    @builtin(position) pos: vec4f,
    @location(0) local: vec3f,
    @location(1) @interpolate(flat) layer: u32,
};

@vertex
fn cursor_vertex(@builtin(vertex_index) idx: u32, @builtin(instance_index) layer: u32) -> VsOut {
    var out: VsOut;
    out.layer = layer;
    let side = f32(idx % 2u) * 2.0 - 1.0;
    var xy: vec2f;
    if (layer == 0u) {
        let i = idx / 2u;
        let station = u.trail[i];
        let tangent = u.trail[max(i, 1u) - 1u].xy - u.trail[min(i + 1u, u.segments)].xy;
        let normal = vec2f(-tangent.y, tangent.x) / max(length(tangent), 0.001);
        let extent = u.trail[u.segments].z;
        let along = 1.0 - station.z / extent;
        let across = side * (1.4 + 3.4 * along);
        out.local = vec3f(across, along, station.w * smoothstep(0.0, 15.0, extent));
        xy = station.xy + normal * across;
    } else {
        let corner = vec2f(side, f32(idx / 2u) * 2.0 - 1.0);
        var p = vec2f(9.0, 12.0) + corner * vec2f(16.0, 19.0);
        if (u.click > 0.0) { p = corner * 32.0; }
        out.local = vec3f(p, 0.0);
        xy = u.tip.xy + p * u.tip.zw;
    }
    out.pos = vec4f(xy / u.info.xy * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0), 0.0, 1.0);
    return out;
}

const INK = vec3f(0.042, 0.038, 0.069);
const PEARL = vec3f(0.974, 0.969, 1.0);

fn metal(turn: f32, depth: f32, energy: f32) -> vec3f {
    if (u.holographic < 0.5) { return vec3f(0.741, 0.669, 0.991); }
    return foil(turn, depth, u.info.z, energy);
}

fn over(back: vec4f, color: vec3f, alpha: f32) -> vec4f {
    return back * (1.0 - alpha) + vec4f(color * alpha, alpha);
}

fn coverage(d: f32, aa: f32) -> f32 {
    return 1.0 - smoothstep(-aa, aa, d);
}

// A swept arrow with eased shoulders, an angled heel and an exact (0,0) tip.
const ARROW = array<vec2f, 16>(
    vec2f(7.8, 5.95), vec2f(18.45, 13.0), vec2f(18.73, 13.85),
    vec2f(18.10, 14.50), vec2f(12.5, 15.1), vec2f(11.78, 15.75),
    vec2f(15.20, 22.35), vec2f(14.92, 23.31), vec2f(11.34, 25.02),
    vec2f(10.37, 24.68), vec2f(7.12, 18.0), vec2f(6.25, 17.77),
    vec2f(2.35, 21.72), vec2f(1.41, 21.90), vec2f(0.91, 21.14), vec2f(0.0),
);

// Signed distance and true perimeter coordinate, including both concave cuts.
fn contour(p: vec2f) -> vec2f {
    var a = vec2f(0.0);
    var closest = 1e6;
    var inside = false;
    var perimeter = 0.0;
    var along = 0.0;
    for (var i = 0u; i < 16u; i++) {
        let b = ARROW[i];
        let edge = b - a;
        let delta = p - a;
        let len2 = dot(edge, edge);
        let len = sqrt(len2);
        let t = clamp(dot(delta, edge) / len2, 0.0, 1.0);
        let q = delta - t * edge;
        let d2 = dot(q, q);
        if (d2 < closest) {
            closest = d2;
            along = perimeter + t * len;
        }
        if ((a.y > p.y) != (b.y > p.y)) {
            if ((edge.x * delta.y > edge.y * delta.x) == (edge.y > 0.0)) {
                inside = !inside;
            }
        }
        perimeter += len;
        a = b;
    }
    return vec2f(select(1.0, -1.0, inside) * sqrt(closest), along / perimeter);
}

fn ribbon(local: vec3f, aa: f32) -> vec4f {
    let t = local.y;
    let width = (1.45 + 0.95 * u.flow.z) * t * (1.35 - 0.35 * t);
    let d = abs(local.x);
    let body = coverage(d - width, aa);
    let ridge = coverage(abs(local.x - width * 0.38) - 0.34 * t, aa);
    let depth = clamp(0.5 + local.x / (2.0 * width + 0.2), 0.0, 1.0);
    let tint = metal(0.4 * (1.0 - t) + 0.13 * depth, depth, u.flow.z);
    let color = mix(tint, PEARL, 0.64 * ridge * u.holographic);
    let alpha = (0.57 * body + 0.29 * ridge + 0.12 * exp2(-d)) * t * local.z;
    return vec4f(color, 1.0) * alpha;
}

@fragment
fn cursor_fragment(in: VsOut) -> @location(0) vec4f {
    let aa = 0.62 / u.scale;
    if (in.layer == 0u) { return ribbon(in.local, aa) * u.info.w; }

    let p = in.local.xy;
    var pixel = vec4f(0.0);
    var lens = 0.0;
    var caustic = 0.0;
    if (u.click > 0.0) {
        // Refract the pointer's own finish, never sample the user's desktop.
        // The two sides of the wavefront split into cool and warm reflections.
        let radius = length(p);
        let wave = radius - (1.5 + 23.0 * u.click * (2.0 - u.click));
        let life = smoothstep(0.0, 0.14, u.click) * (1.0 - u.click);
        let slope = wave * exp2(-0.26 * wave * wave);
        lens = slope * life;
        caustic = exp2(-1.6 * wave * wave) * life;
        if (abs(wave) < 4.0) {
            let angle = atan2(p.y, p.x + 0.0001) * 0.159155;
            let tint = metal(angle + 0.12 * lens, 0.4, 1.0);
            let split = mix(vec3f(0.55, 0.80, 1.0), vec3f(1.0, 0.65, 0.91), smoothstep(-0.7, 0.7, wave));
            let edge = mix(tint, split, 0.55 * u.holographic);
            pixel = over(pixel, INK, coverage(abs(wave) - 1.65, aa) * life * 0.38);
            pixel = over(pixel, edge, coverage(abs(wave) - 1.12, aa) * life * 0.74);
            pixel = over(pixel, PEARL, caustic * 0.78);
        }
    }
    if (any(abs(p - vec2f(9.0, 12.0)) > vec2f(16.0, 19.0))) { return pixel * u.info.w; }

    let shape = contour(p);
    let d = shape.x;
    if (d > 6.0) { return pixel * u.info.w; }

    // Carry only the remaining energy of the glide across the rim. A short
    // redirect or a stationary confirmation must not light up the whole tip.
    let facing = dot((p - vec2f(7.4, 12.2)) * u.tip.zw, u.flow.xy) / 11.0;
    let rear = smoothstep(-0.55, 0.95, -facing) * u.flow.z;
    let sweep = facing + 1.5 - 3.0 * u.flow.w;
    let glint = exp2(-6.0 * sweep * sweep) * u.flow.w * u.flow.z;
    let energy = min(1.0, u.flow.z + glint + caustic);
    let width = 1.63 + 0.92 * rear + 0.37 * glint + 0.26 * lens;
    let depth = clamp((0.58 - d) / width, 0.0, 1.0);
    let turn = shape.y + 0.12 * rear - 0.057 * glint + 0.12 * lens;
    let tint = metal(turn, depth, energy);
    let pearl = (0.47 * glint + 0.32 * rear + 0.53 * caustic) * u.holographic;
    let rim = mix(tint, PEARL, min(1.0, pearl));

    // A dark outer keyline separates the foil from light windows. Inside it,
    // two obsidian planes meet at a narrow polished ridge along the shaft.
    let falloff = exp2(-max(0.0, d) * 0.91);
    pixel = over(pixel, INK, 0.52 * falloff);
    pixel = over(pixel, rim, (0.17 + 0.26 * rear) * falloff * u.holographic);
    pixel = over(pixel, INK, coverage(d - 1.43, aa));
    let keel = p.x - 0.51 * p.y + 0.85 * lens;
    let facet = 0.067 * smoothstep(-0.45, 0.45, keel) + 0.11 * exp2(-1.6 * abs(keel));
    let polish = 0.20 * exp2(-abs(d + width)) + 0.38 * caustic;
    let face = INK + vec3f(0.71, 0.72, 0.95) * facet + rim * polish;
    pixel = over(pixel, face, coverage(d, aa));
    pixel = over(pixel, rim, coverage(abs(d - 0.58 + 0.5 * width) - 0.5 * width, aa));
    return pixel * u.info.w;
}
