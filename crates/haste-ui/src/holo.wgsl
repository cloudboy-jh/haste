// Logical points, sRGB-blended target, premultiplied output.
struct HoloUniforms {
    size: vec4<f32>,       // viewport size, pill size
    geom: vec4<f32>,       // center, corner radius, pixels per point
    anim: vec4<f32>,       // clock, voice (or light for chrome), finish, emphasis
    weights: vec4<f32>,    // working, approval, pearl, error
};

@group(0) @binding(0) var<uniform> u: HoloUniforms;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) point: vec2<f32>,
};

@vertex
fn holo_vertex(@builtin(vertex_index) idx: u32) -> VsOut {
    // Only the rim finishes cast a halo.
    let margin = select(17.0, 1.0, u.anim.z == 2.0);
    let extent = u.size.zw * 0.5 + vec2<f32>(margin);
    let corner = vec2<f32>(f32(idx & 1u), f32(idx >> 1u));
    let pt = u.geom.xy + (corner * 2.0 - 1.0) * extent;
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

@fragment
fn holo_fragment(in: VsOut) -> @location(0) vec4<f32> {
    let p = in.point - u.geom.xy;
    let half_size = u.size.zw * 0.5;
    let r = min(u.geom.z, min(half_size.x, half_size.y));
    let straight = half_size - vec2<f32>(r);
    let q = abs(p) - straight;
    let d = length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
    if (d > 16.0 || u.anim.w == 0.0 || r <= 0.0) {
        return vec4<f32>(0.0);
    }

    if (u.anim.z == 2.0) {
        // The lab's 0.15 pt half-coverage at 4x, scaled to device pixels.
        let aa = 0.60 / u.geom.w;
        if (d >= aa) {
            return vec4<f32>(0.0);
        }
        let alpha = smoothstep(-aa, aa, -d);
        let rgb = soft_flow(p, half_size, straight, -d, u.anim.x, u.anim.y);
        return vec4<f32>(rgb * alpha, alpha);
    }

    let aa = 0.58 / u.geom.w;
    let y = clamp(0.5 - p.y / u.size.w, 0.0, 1.0);
    let ink = vec3<f32>(0.035, 0.037, 0.056) + vec3<f32>(0.043, 0.040, 0.053) * y * y;
    if (d < -16.0) {
        return vec4<f32>(ink, 1.0);
    }

    let work = u.weights.x;
    let approval = u.weights.y;
    let done = u.weights.z;
    let fault = u.weights.w;
    let iridescent = max(0.0, 1.0 - approval - done - fault);
    let voice = u.anim.y;
    var width = 1.35;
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
        width = iridescent * (1.47 + 0.81 * pool + 0.39 * swell) + gathering
            + 0.92 * wake + 0.47 * head + approval * (1.73 + 0.62 * swell)
            + done * (1.28 + 0.30 * crest) + fault * (1.70 + 0.25 * crest);

        // Sample the bevel only on the metal. The light on both sides
        // comes from its crown, not from the darker reflection at the lip.
        let depth = clamp(-d / width, 0.0, 1.0);
        let reflected = mix(depth, 0.4, smoothstep(0.0, 1.5, max(d, -d - width)));
        let film = foil(s + pull, reflected, phase, min(voice + wake, 1.0));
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
    let edge = smoothstep(-width - aa, -width + aa, d);
    let outside = max(d, 0.0);
    let shadow = 0.30 * (1.0 - smoothstep(1.0, 14.0, outside));
    let halo = bloom * exp(-outside * 0.285) * (1.0 - smoothstep(10.0, 16.0, outside));
    let air = vec4<f32>(rim * halo, halo + shadow * (1.0 - halo));
    let inward = max(-d - width, 0.0);
    let sheen = (0.043 + 0.043 * y + 0.45 * bloom) * exp(-inward * 0.36);
    let body = ink + rim * sheen * smoothstep(-16.0, -10.0, d);
    return mix(air, vec4<f32>(mix(body, rim, edge), 1.0), coverage);
}
