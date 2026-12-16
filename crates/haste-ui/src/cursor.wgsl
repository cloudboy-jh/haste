// Haste agent cursor + fading iridescent ribbon trail + click ripple (WGSL).
//
// Drawn in a 100% click-through overlay so Haste's visual pointer glides smoothly
// to each tool action without ever touching the user's real OS cursor or focus.

struct CursorUniforms {
    // (viewport_w, viewport_h, phase_rad, opacity)
    info: vec4<f32>,
    arc0: vec4<f32>,
    // (to_x, to_y, progress 0..1, ripple 0..1) in logical px
    arc1: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: CursorUniforms;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn cursor_vertex(@builtin(vertex_index) idx: u32) -> VsOut {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 3.0, -1.0),
        vec2<f32>(-1.0,  3.0),
    );
    let p = positions[idx];
    var out: VsOut;
    out.pos = vec4<f32>(p, 0.0, 1.0);
    out.uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    return out;
}

fn holo_palette(t_in: f32) -> vec3<f32> {
    let t = fract(t_in);
    let c_cyan   = vec3<f32>(0.133, 0.827, 0.933);
    let c_mint   = vec3<f32>(0.369, 0.918, 0.831);
    let c_violet = vec3<f32>(0.655, 0.545, 0.980);
    let c_pink   = vec3<f32>(0.957, 0.447, 0.714);
    let c_gold   = vec3<f32>(0.992, 0.902, 0.541);
    let s = t * 5.0;
    if (s < 1.0) { return mix(c_cyan, c_mint, smoothstep(0.0, 1.0, s)); }
    if (s < 2.0) { return mix(c_mint, c_violet, smoothstep(0.0, 1.0, s - 1.0)); }
    if (s < 3.0) { return mix(c_violet, c_pink, smoothstep(0.0, 1.0, s - 2.0)); }
    if (s < 4.0) { return mix(c_pink, c_gold, smoothstep(0.0, 1.0, s - 3.0)); }
    return mix(c_gold, c_cyan, smoothstep(0.0, 1.0, s - 4.0));
}

fn quad_bezier(p0: vec2<f32>, p1: vec2<f32>, p2: vec2<f32>, t: f32) -> vec2<f32> {
    let inv = 1.0 - t;
    return inv * inv * p0 + 2.0 * inv * t * p1 + t * t * p2;
}

fn dist_segment(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let h = clamp(dot(pa, ba) / max(dot(ba, ba), 1e-4), 0.0, 1.0);
    return length(pa - ba * h);
}

// True 4-vertex polygon SDF (concave notched arrowhead, tip at (0, 0)),
// with zero interior seam between sub-triangles.
fn sd_pointer(p: vec2<f32>) -> f32 {
    var v = array<vec2<f32>, 4>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(17.5, 13.5),
        vec2<f32>(8.2, 15.2),
        vec2<f32>(2.2, 21.5),
    );
    var d = dot(p - v[0], p - v[0]);
    var s = 1.0;
    for (var i = 0; i < 4; i = i + 1) {
        let j = (i + 3) % 4;
        let e = v[j] - v[i];
        let w = p - v[i];
        let b = w - e * clamp(dot(w, e) / dot(e, e), 0.0, 1.0);
        d = min(d, dot(b, b));
        let c0 = p.y >= v[i].y;
        let c1 = p.y < v[j].y;
        let c2 = e.x * w.y > e.y * w.x;
        if ((c0 && c1 && c2) || (!c0 && !c1 && !c2)) {
            s = -s;
        }
    }
    return s * sqrt(d);
}

@fragment
fn cursor_fragment(in: VsOut) -> @location(0) vec4<f32> {
    let vp = u.info.xy;
    let phase = u.info.z;
    let opacity = clamp(u.info.w, 0.0, 1.0);
    if (opacity <= 0.001) {
        return vec4<f32>(0.0);
    }

    let pt = in.uv * vp;
    let p0 = u.arc0.xy;
    let p1 = u.arc0.zw;
    let p2 = u.arc1.xy;
    let prog = clamp(u.arc1.z, 0.0, 1.0);
    let ripple = clamp(u.arc1.w, 0.0, 1.0);

    var rgb = vec3<f32>(0.0);
    var a = 0.0;

    // 1. Continuous fading iridescent ribbon trail sampled along the Bezier arc.
    let head_t = prog;
    let tail_t = max(0.0, head_t - 0.72);
    var prev_pt = quad_bezier(p0, p1, p2, tail_t);
    var min_d = 1e6;
    var best_frac = 0.0;
    for (var i = 1; i <= 40; i = i + 1) {
        let frac = f32(i) / 40.0;
        let t = mix(tail_t, head_t, frac);
        let cur_pt = quad_bezier(p0, p1, p2, t);
        let d_seg = dist_segment(pt, prev_pt, cur_pt);
        if (d_seg < min_d) {
            min_d = d_seg;
            best_frac = frac;
        }
        prev_pt = cur_pt;
    }
    let width = mix(0.9, 4.0, best_frac);
    let core = (1.0 - smoothstep(width * 0.45, width + 1.5, min_d)) * best_frac * best_frac * 0.90;
    let glow = exp(-min_d / (6.5 + best_frac * 6.0)) * best_frac * 0.28;
    let trail_col = holo_palette(best_frac * 0.9 + phase * 0.22);
    let trail_a = clamp(core + glow, 0.0, 0.92);
    rgb = trail_col * trail_a;
    a = trail_a;

    // 2. Click ripple ring at the target when arriving.
    if (ripple > 0.01) {
        let r_dist = length(pt - p2);
        let ring_r = 6.0 + ripple * 24.0;
        let ring_w = 1.8 * (1.0 - ripple * 0.5);
        let ring_mask = 1.0 - smoothstep(0.0, 1.6, abs(r_dist - ring_r) - ring_w * 0.5);
        let ring_a = ring_mask * (1.0 - ripple) * 0.85;
        let ring_col = holo_palette(phase * 0.4 + 0.1);
        rgb = rgb * (1.0 - ring_a) + ring_col * ring_a;
        a = ring_a + a * (1.0 - ring_a);
    }

    // 3. Obsidian agent pointer with holographic iridescent rim at current head.
    let head = quad_bezier(p0, p1, p2, head_t);
    let dp = sd_pointer(pt - head);

    let shadow_a = smoothstep(8.0, 0.0, dp - 1.0) * 0.45 * step(0.0, dp);
    let body_mask = 1.0 - smoothstep(-0.6, 0.6, dp);
    let rim_mask = 1.0 - smoothstep(0.0, 0.9, abs(dp + 0.35) - 1.15);

    let ptr_col = holo_palette(atan2((pt - head).y, (pt - head).x) / 6.2831853 + phase * 0.3);
    let obsidian = vec3<f32>(0.043, 0.047, 0.068);

    rgb = rgb * (1.0 - shadow_a);
    a = shadow_a + a * (1.0 - shadow_a);

    rgb = rgb * (1.0 - body_mask) + obsidian * body_mask;
    a = body_mask + a * (1.0 - body_mask);

    rgb = rgb * (1.0 - rim_mask) + ptr_col * rim_mask;
    a = rim_mask + a * (1.0 - rim_mask);

    return vec4<f32>(rgb * opacity, a * opacity);
}
