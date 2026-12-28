#include <metal_stdlib>
using namespace metal;

namespace haste {
constant float3 pearl = float3(0.922, 0.935, 1.000);
constant float3 coral = float3(0.985, 0.413, 0.446);

// The same thin film runs around the cap and deck. Sample in glass space:
// no seam at the shoulders or jump at the start of a perimeter.
float3 foil(float2 point, float phase, bool command) {
    float wave = 0.052 * point.x + 0.033 * point.y;
    float fold = sin(wave + phase + 0.9 * sin(1.63 * wave - phase));
    float gleam = sin(2.3 * wave + 0.8 * fold - phase);
    if (command) {
        return mix(float3(0.30, 0.18, 0.62), float3(0.75, 0.67, 0.96),
                   0.4 + 0.34 * fold + 0.16 * gleam);
    }
    float3 cool = float3(0.45, 0.62, 0.76);
    float3 warm = float3(0.77, 0.66, 0.66);
    float3 lilac = float3(0.61, 0.56, 0.78);
    return mix(lilac, fold < 0.0 ? cool : warm, abs(fold)) + 0.035 * gleam;
}

float4 over(float4 base, float3 pigment, float alpha) {
    return mix(base, float4(pigment, 1.0), alpha);
}

// On Pearl the wave is graphite, not a pale reflection on a white field.
// Command keeps its two-tone amethyst/silver palette in either appearance.
float3 signal(float2 cell, float phase, bool command, bool light) {
    float wave = 0.5 + 0.5 * sin(0.55 * cell.x + 0.21 * cell.y + phase);
    if (command) {
        return light ? mix(float3(0.20, 0.11, 0.37), float3(0.47, 0.29, 0.79), wave)
                     : mix(float3(0.64, 0.51, 0.97), pearl, wave);
    }
    return light ? mix(float3(0.10, 0.11, 0.17), float3(0.30, 0.28, 0.48), wave)
                 : mix(float3(0.61, 0.64, 0.88), pearl, wave);
}

// Only energy from this column and its neighbors may light an outer row.
float4 dots(float4 base, float2 point, float aa, float reveal, float4 motion,
            device const float *bands, bool command, bool light) {
    float2 cell = round(point);
    float row = abs(cell.y);
    if (abs(cell.x) > 13.0 || row > 3.0) return base;
    int i = int(cell.x) + 13;
    bool reduced = motion.w > 0.0;
    float energy = reduced ? motion.z : bands[i];
    float adjacent = max(bands[max(i - 1, 0)], bands[min(i + 1, 26)]);
    float height = 3.4 * energy * reveal;
    float neighbor = max(height, 2.65 * adjacent * reveal);
    float proximity = 0.28 * smoothstep(row - 1.4, row + 0.25, neighbor);
    float body = smoothstep(row - 0.76, row + 0.22, height);
    float center = row == 0.0 ? 0.46 + 0.54 * smoothstep(0.0, 0.25, energy) : 0.0;
    float strength = (reduced || row == 0.0 ? center : max(body, proximity)) * reveal;
    float radius = 0.19 + (reduced ? 0.07 : 0.14 * strength);
    float coverage = 1.0 - smoothstep(radius - aa, radius + aa, length(point - cell));
    if (coverage == 0.0) return base;
    float3 pigment = signal(cell, motion.y, command, light);
    float3 quiet = light ? float3(0.74, 0.74, 0.79) : float3(0.16, 0.16, 0.21);
    float along = saturate(point.x / 27.0 + 0.5);
    float wake = smoothstep(0.0, 0.42, reveal - 0.58 * along);
    return over(base, mix(quiet, pigment, strength), coverage * reveal * wake);
}

// Inverse transforms in canvas heights, with normalized pivots from the art.
constant float2 canvas = float2(2093.0 / 1486.0, 1.0);

float2 unturn(float2 p, float2 pivot, float angle) {
    float2 center = pivot * canvas;
    float2 v = p - center;
    float a = angle * (M_PI_F / 180.0);
    return center + cos(a) * v + sin(a) * float2(v.y, -v.x);
}

float4 layer(texture2d<half> layers, float row, float2 p, float4 base, float opacity = 1.0) {
    constexpr sampler s(coord::normalized, address::clamp_to_edge, filter::linear);
    float2 uv = p / canvas;
    if (any(abs(uv - 0.5) > 0.5)) return base;
    float y = clamp(uv.y, 0.5 / 182.0, 1.0 - 0.5 / 182.0);
    float4 art = opacity * float4(layers.sample(s, float2(uv.x, (row + y) / 5.0), level(0)));
    return art + base * (1.0 - art.a);
}

float4 hare(float4 base, texture2d<half> layers, float2 point, float4 body, float4 details) {
    if (any(abs(point) > float2(0.85, 0.70))) return base;
    float2 center = float2(0.7166, 0.6905);
    point += 0.5 * canvas - 0.80 * body.xy;
    float2 pivot = center * canvas;
    float2 head = pivot + (unturn(point, center, body.w) - pivot) / float2(1.0 - body.z, 1.0 + body.z);
    float2 lower = unturn(head, float2(0.5690, 0.5316), details.x);
    float2 upper = unturn(head, float2(0.6312, 0.4240), details.y);
    float2 eye = float2(head.x, 0.662 + (head.y - 0.662) / (1.0 + details.z));
    float4 color = layer(layers, 0.0, head, base, 0.36 + details.w);
    color = layer(layers, 1.0, head, color);
    color = layer(layers, 2.0, lower, color);
    color = layer(layers, 3.0, upper, color);
    return layer(layers, 4.0, eye, color);
}

// Distances are positive inside. Fuse the three distances *before* shading
// so there is no horizontal lip where the neck meets either surface.
float rounded(float2 p, float2 extent, float radius) {
    float2 q = abs(p) - extent + radius;
    return radius - length(max(q, 0.0)) - min(max(q.x, q.y), 0.0);
}

float fuse(float a, float b, float tension) {
    float overlap = max(tension - abs(a - b), 0.0);
    return max(a, b) + 0.25 * overlap * overlap / tension;
}

// Cross section in points: outside keyline, silver lip, opal band, inner
// reflection. Use one profile over the fused distance, even during reversal.
float3 chrome(float3 ink, float2 point, float edge, float deck, float4 motion,
              float result, bool command, bool light) {
    float3 film = foil(point, motion.y, command);
    film = mix(film, result > 0.0 ? pearl : coral, abs(result) * 0.8);
    float d = edge / (1.0 + 0.17 * motion.z);
    if (!light) d *= 1.0 + 1.45 * deck;
    float3 lip = command ? float3(0.85, 0.79, 1.0) : float3(0.99, 0.99, 1.0);
    float3 key = command ? float3(0.30, 0.24, 0.52) : float3(0.35, 0.39, 0.52);
    float3 reflected = mix(key, lip, smoothstep(-0.04, 0.35, d));
    reflected = mix(reflected, film, smoothstep(0.58, 1.62, d));
    reflected = mix(reflected, lip, 0.46 * smoothstep(1.62, 3.0, d));
    float strength = 1.0 - smoothstep(1.72, light ? 4.5 : 4.9, d);
    if (!light) strength *= 1.0 - 0.42 * deck;
    return mix(ink, reflected, strength);
}

float3 glass(float2 p, float radius, float edge, float phase, bool command, bool light) {
    float y = p.y / radius;
    if (command) {
        if (!light) {
            return float3(0.057, 0.039, 0.122) + float3(0.062, 0.036, 0.13) * exp2(-edge / 8.0);
        }
        float crease = edge + 2.3 * sin(0.070 * p.x + phase) + 1.5 * sin(0.11 * p.y - phase);
        float ripple = powr(0.5 + 0.5 * cos(0.59 * crease), 4.0);
        return mix(float3(0.96, 0.95, 0.995), float3(0.83, 0.80, 0.94), smoothstep(0.03, 1.0, y))
             + 0.027 * ripple - float3(0.14, 0.16, 0.055) * exp2(-edge / 5.0);
    }
    if (light) {
        return mix(float3(1.0), float3(0.89, 0.90, 0.96), smoothstep(-0.22, 1.0, y))
             - float3(0.027, 0.024, 0.008) * exp2(-edge / 8.0);
    }
    return float3(0.032, 0.035, 0.055) + float3(0.12, 0.12, 0.15) * exp2(-edge / 6.0);
}

// Surface uniforms: outcome pulse, display scale, light appearance.
float4 liquid(float2 p, float radius, float straight, float aa,
              float4 motion, float3 surface, float4 layout, float2 bounds, bool command) {
    float capsule = radius - length(float2(max(abs(p.x) - straight, 0.0), p.y));
    float edge = capsule;
    float t = saturate(layout.z);
    float throat = clamp((straight + radius) * 0.74, 21.0, 72.0);
    float2 extent = 0.0;
    float2 local = 0.0;
    float corner = 0.0;
    float near = 0.0;
    if (t > 0.0) {
        near = 0.5 * layout.y + layout.w * smoothstep(0.0, 0.35, t);
        extent.x = mix(throat, 0.5 * bounds.x - aa, smoothstep(0.06, 0.82, t));
        extent.y = 0.5 * max(0.0, bounds.y - layout.y - layout.w - aa) * smoothstep(0.0, 0.93, t);
        corner = min(26.0, min(extent.x, extent.y));
        local = p - float2(0.0, near + extent.y);
        float reach = 0.5 * (near + min(extent.y, 13.0));
        float bridge = rounded(p - float2(0.0, reach), float2(throat, reach), min(7.0, reach));
        float tension = smoothstep(0.0, 0.22, t);
        edge = fuse(edge, bridge, 0.1 + 24.0 * tension);
        edge = fuse(edge, rounded(local, extent, corner), 0.1 + 26.0 * tension);
    }
    if (edge < -aa) return float4(0.0);

    bool light = surface.z > 0.0;
    float deck = t > 0.0 ? smoothstep(-3.0, 18.0, -capsule) : 0.0;
    float3 color = 0.0;
    if (deck < 1.0) color = glass(p, radius, edge, motion.y, command, light);
    if (deck > 0.0) {
        float3 panel;
        if (light) {
            float across = saturate(0.5 + local.x / bounds.x);
            float down = saturate(0.5 + local.y / max(2.0 * extent.y, 1.0));
            float shade = 0.046 * down + 0.016 * across + 0.060 * exp2(-max(0.0, p.y - near) / 9.0);
            panel = float3(1.0) - float3(1.0, 1.0, 0.54) * shade;
        } else {
            panel = float3(0.039, 0.043, 0.063) + 0.028 * exp2(-edge / 4.0);
        }
        color = mix(color, panel, deck);
    }
    if (edge < 6.0) {
        color = chrome(color, p, edge, deck, motion, surface.x, command, light);
    }
    return float4(color, smoothstep(-aa, aa, edge));
}
} // namespace haste

// The closed deck is static, separate from the occasional ear flick.
[[stitchable]] half4 hasteRestingFilm(float2 position, float4 bounds, float phase,
                                     float scale, float light, float4 layout) {
    float width = min(bounds.z, layout.x);
    if (width < 8.0 || layout.y < 4.0) return half4(0.0);
    float aa = 0.60 / scale;
    float radius = min(layout.y * 0.5, width * 0.22) - aa;
    float straight = min(width * 0.5 - aa, radius * 2.42) - radius;
    float2 p = position - bounds.xy - 0.5 * float2(bounds.z, layout.y);
    float4 body = haste::liquid(p, radius, straight, aa, float4(0.0, phase, 0.0, 0.0),
                                float3(0.0, scale, light), layout, bounds.zw, false);
    return half4(float4(body.rgb * body.a, body.a));
}

[[stitchable]] half4 hasteRestingHare(float2 position, float4 bounds, texture2d<half> layers,
                                     float upper, float scale, float width) {
    float radius = min(bounds.w * 0.5, min(width, bounds.z) * 0.22) - 0.60 / scale;
    if (radius <= 0.0) return half4(0.0);
    float2 point = (position - bounds.xy - 0.5 * bounds.zw) / (1.80 * radius);
    return half4(haste::hare(0.0, layers, point, 0.0, float4(0.0, upper, 0.0, 0.0)));
}

// The Metal frame stays mounted at full width so the shell, mark and dots
// share a reversible clock, independent of SwiftUI layout and the mic tap.
[[stitchable]] half4 hasteMercury(float2 position, float4 bounds, texture2d<half> layers,
                                  float4 pose, float4 details, float4 motion, float3 surface, float4 layout, float3 mode,
                                  device const float *bands, int count) {
    float width = min(bounds.z, layout.x);
    if (width < 8.0 || layout.y < 4.0) return half4(0.0);
    float2 p = position - bounds.xy - 0.5 * float2(bounds.z, layout.y);
    float aa = 0.60 / surface.y;
    float t = motion.x;
    float gather = smoothstep(0.0, 0.060, t) * (1.0 - smoothstep(0.060, 0.149, t));
    float open = smoothstep(0.025, 0.270, t);
    float glide = smoothstep(0.045, 0.230, t);
    float reveal = smoothstep(0.100, 0.265, t);
    float radius = min(layout.y * 0.5, width * 0.22) - aa;
    float idle = min(width * 0.5 - aa, radius * 2.42);
    float compact = smoothstep(0.0, 1.0, mode.x);
    float words = smoothstep(0.0, 1.0, mode.y);
    bool command = mode.z > 0.0;
    float full = width * mix(0.50, 0.43, compact) - aa;
    float halfWidth = mix(idle, full, open) - 2.0 * gather;
    float straight = max(0.0, halfWidth - radius);
    float4 body = haste::liquid(p, radius, straight, aa, motion, surface, layout, bounds.zw, command);
    if (body.a == 0.0 || p.y > radius) return half4(float4(body.rgb * body.a, body.a));
    float4 result = float4(body.rgb, 1.0);
    // Live words get the trailing 55–95% of the pill. Lay out all 27
    // columns in the remaining space without cropping the ears.
    float left = -full + 1.10 * radius;
    float right = mix(full - radius * 0.76, width * 0.03, words);
    float span = right - left - radius * 0.98;
    float pitch = min(span / 27.0, radius / 4.5);
    float inset = 0.5 * (span - 27.0 * pitch);
    float size = radius * (1.80 - 0.10 * gather - 0.57 * glide);
    float x = (left + inset + full - halfWidth) * glide;
    float2 local = p - float2(x, 0.04 * radius * glide);
    if (reveal > 0.0) {
        float2 matrix = p - float2(right - inset - 13.5 * pitch, 0.0);
        float head = mix(-13.0, 13.0, reveal) * pitch;
        float wake = smoothstep(-14.0, -12.0, matrix.x / pitch)
            * (1.0 - smoothstep(0.0, 1.5, (matrix.x - head) / pitch));
        float power = 4.0 * reveal * (1.0 - reveal) * wake;
        if (power > 0.0 && abs(p.y) < pitch) {
            float3 pigment = haste::signal(matrix / pitch, motion.y, command, surface.z > 0.0);
            result = haste::over(result, pigment, power * exp2(-abs(p.y) / 1.2));
        }
        float clear = smoothstep(0.66, 0.71, local.x / size);
        if (clear > 0.0) {
            result = mix(result, haste::dots(result, matrix / pitch, aa / pitch, reveal, motion,
                                              bands, command, surface.z > 0.0), clear);
        }
    }
    result = haste::hare(result, layers, local / size, pose, details);
    return half4(result * body.a);
}
