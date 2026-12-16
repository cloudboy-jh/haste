// Haste holographic pill GPU shader (WGSL).
//
// Renders a signed-distance rounded obsidian capsule with:
//   - soft outer holographic ambient glow modulated by live microphone RMS
//   - deep smoked ink-black body (#090A0E)
//   - subtle chrome top inner specular sheen (liquid-metal depth)
//   - flowing 1.75 px oil-slick iridescent rim (cyan -> mint -> violet -> pink -> pearl-gold)
//   - semantic mode shift for approvals (warm gold) and errors/limits (muted coral)

struct HoloUniforms {
    // (viewport_w, viewport_h, pill_w, pill_h) in logical px
    size: vec4<f32>,
    // (center_x, center_y, corner_radius, scale) in logical px
    geom: vec4<f32>,
    // (phase_rad, voice_level 0..1, mode 0..4, opacity 0..1)
    anim: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: HoloUniforms;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn holo_vertex(@builtin(vertex_index) idx: u32) -> VsOut {
    // Fullscreen triangle covering clip space [-1, 1].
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

fn sd_rounded_box(p: vec2<f32>, half_ext: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - half_ext + vec2<f32>(r, r);
    return length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - r;
}

// Smooth oil-slick holographic palette sampled from assets/app-icon/icon-256.png.
fn holo_palette(t_in: f32) -> vec3<f32> {
    let t = fract(t_in);
    let c_cyan   = vec3<f32>(0.133, 0.827, 0.933); // #22D3EE
    let c_mint   = vec3<f32>(0.369, 0.918, 0.831); // #5EEAD4
    let c_violet = vec3<f32>(0.655, 0.545, 0.980); // #A78BFA
    let c_pink   = vec3<f32>(0.957, 0.447, 0.714); // #F472B6
    let c_gold   = vec3<f32>(0.992, 0.902, 0.541); // #FDE68A
    let c_pearl  = vec3<f32>(0.880, 0.920, 0.975); // chrome flash

    let s = t * 6.0;
    if (s < 1.0) { return mix(c_cyan, c_mint, smoothstep(0.0, 1.0, s)); }
    if (s < 2.0) { return mix(c_mint, c_violet, smoothstep(0.0, 1.0, s - 1.0)); }
    if (s < 3.0) { return mix(c_violet, c_pink, smoothstep(0.0, 1.0, s - 2.0)); }
    if (s < 4.0) { return mix(c_pink, c_gold, smoothstep(0.0, 1.0, s - 3.0)); }
    if (s < 5.0) { return mix(c_gold, c_pearl, smoothstep(0.0, 1.0, s - 4.0)); }
    return mix(c_pearl, c_cyan, smoothstep(0.0, 1.0, s - 5.0));
}

@fragment
fn holo_fragment(in: VsOut) -> @location(0) vec4<f32> {
    let vp = u.size.xy;
    let pt = in.uv * vp;
    let center = u.geom.xy;
    let half_ext = u.size.zw * 0.5;
    let radius = min(u.geom.z, min(half_ext.x, half_ext.y));
    let rel = pt - center;

    let d = sd_rounded_box(rel, half_ext, radius);
    let phase = u.anim.x;
    let level = clamp(u.anim.y, 0.0, 1.0);
    let mode = u.anim.z;
    let opacity = clamp(u.anim.w, 0.0, 1.0);
    if (opacity <= 0.001) {
        return vec4<f32>(0.0);
    }

    // Perimeter angle + gentle wave ripple across x so the sheen glides like liquid chrome.
    let angle = atan2(rel.y * 2.2, rel.x) / 6.2831853;
    let wave = 0.07 * sin(rel.x * 0.025 - phase * 2.0);
    let holo_t = angle + phase * 0.16 + wave;
    var rim_rgb = holo_palette(holo_t);

    // Subtle secondary iridescent interference shimmer inside the border.
    let shimmer = 0.85 + 0.25 * sin(rel.x * 0.045 + phase * 3.2);
    rim_rgb = clamp(rim_rgb * shimmer, vec3<f32>(0.0), vec3<f32>(1.0));

    var glow_strength = 0.24 + level * 0.34;
    var rim_width = 1.65 + level * 0.55;

    // Mode 1: Working (steady directional sweep, calmer glow)
    if (mode > 0.5 && mode < 1.5) {
        let sweep = fract(rel.x / max(u.size.z, 1.0) - phase * 0.32);
        rim_rgb = holo_palette(sweep);
        glow_strength = 0.20;
        rim_width = 1.55;
    }
    // Mode 2: Needs Approval (warm pearl-gold / amber alert)
    else if (mode >= 1.5 && mode < 2.5) {
        let pulse = 0.5 + 0.5 * sin(phase * 2.6);
        let amber = vec3<f32>(0.961, 0.620, 0.043);
        let gold  = vec3<f32>(0.992, 0.902, 0.541);
        rim_rgb = mix(amber, gold, pulse);
        glow_strength = 0.24 + pulse * 0.14;
        rim_width = 1.8;
    }
    // Mode 3: Done (settled pearl-cyan)
    else if (mode >= 2.5 && mode < 3.5) {
        let cyan = vec3<f32>(0.133, 0.827, 0.933);
        let mint = vec3<f32>(0.369, 0.918, 0.831);
        rim_rgb = mix(cyan, mint, 0.5 + 0.5 * sin(rel.x * 0.02));
        glow_strength = 0.16;
        rim_width = 1.45;
    }
    // Mode 4: Error / Stuck / Limit (muted coral)
    else if (mode >= 3.5) {
        rim_rgb = vec3<f32>(0.973, 0.443, 0.443);
        glow_strength = 0.20;
        rim_width = 1.6;
    }

    // Soft dark drop shadow + ambient holographic halo outside the capsule.
    let shadow_alpha = smoothstep(14.0, 0.0, d - 1.5) * 0.42 * step(0.0, d);
    let halo_spread = 11.0 + level * 7.0;
    let halo_alpha = exp(-max(d, 0.0) / halo_spread) * glow_strength * smoothstep(-1.0, 1.5, d);

    // Smoked obsidian capsule body.
    let body_mask = 1.0 - smoothstep(-0.75, 0.75, d);
    let body_base = vec3<f32>(0.039, 0.043, 0.063); // #0A0B10
    // Faint vertical obsidian sheen + top chrome specular glint.
    let norm_y = clamp((rel.y + half_ext.y) / max(u.size.w, 1.0), 0.0, 1.0);
    let top_glint = pow(1.0 - norm_y, 5.0) * 0.095 * body_mask;
    let inner_holo = exp(min(d, 0.0) * 0.18) * (0.09 + level * 0.10) * body_mask;
    let body_rgb = body_base + vec3<f32>(top_glint) + rim_rgb * inner_holo;
    let body_alpha = body_mask * 0.94;

    // Crisp iridescent border sitting right on the capsule edge.
    let rim_band = 1.0 - smoothstep(0.0, 0.85, abs(d + 0.45) - rim_width * 0.5);
    let rim_alpha = rim_band * 0.96;

    // Composite premultiplied layers: shadow -> halo -> body -> rim.
    var rgb = vec3<f32>(0.0);
    var a = shadow_alpha;

    // Halo over shadow
    rgb = rgb * (1.0 - halo_alpha) + rim_rgb * halo_alpha;
    a = halo_alpha + a * (1.0 - halo_alpha);

    // Body over halo
    rgb = rgb * (1.0 - body_alpha) + body_rgb * body_alpha;
    a = body_alpha + a * (1.0 - body_alpha);

    // Rim over body
    rgb = rgb * (1.0 - rim_alpha) + rim_rgb * rim_alpha;
    a = rim_alpha + a * (1.0 - rim_alpha);

    return vec4<f32>(rgb * opacity, a * opacity);
}
