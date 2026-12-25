#include <metal_stdlib>
using namespace metal;

namespace haste {
constant float3 pearl = float3(0.922, 0.935, 1.000);
constant float3 coral = float3(0.985, 0.413, 0.446);

// Match the desktop command finish without carrying over the spectral hues.
float3 amethyst(float light) {
    return mix(float3(0.58, 0.32, 0.98), float3(0.98, 0.98, 1.0), light);
}

// crates/haste-ui/src/foil.wgsl, straight sRGB. Keep the two counter-moving
// folds, dark horizon and narrow pearl glint in the same space as the desktop.
float3 foil(float turn, float depth, float phase, float energy, bool command) {
    float a = turn * 6.283185307;
    float bevel = depth - 0.5;
    float swell = sin(2.0 * a - phase + 0.62 * sin(a + phase));
    float twist = sin(3.0 * a + phase + swell * (0.82 + 0.46 * energy));
    float tilt = bevel * (0.46 + 0.48 * twist);
    float film = 0.67 * swell + 0.48 * twist + tilt;
    float3 cool = mix(float3(0.536, 0.305, 0.988), float3(0.275, 0.632, 1.000),
                      smoothstep(0.16, 0.90, -film));
    float3 warm = mix(float3(0.795, 0.696, 1.000), float3(0.998, 0.546, 0.807),
                      smoothstep(0.32, 0.92, film));
    float3 pigment = mix(cool, warm, smoothstep(-0.08, 0.24, film));
    float reflection = film + 0.17 * sin(5.0 * a - phase + twist);
    float horizon = 1.0 - smoothstep(0.0, 0.23, abs(reflection + 0.23));
    float highlight = 1.0 - smoothstep(0.0, 0.40, abs(reflection));
    float glint = 1.0 - smoothstep(0.0, 0.105, abs(reflection));
    float ridge = 1.0 - smoothstep(0.0, 0.34, abs(bevel + 0.14 - 0.16 * swell));
    float3 chrome = pigment * (0.98 - 0.26 * horizon - 0.38 * bevel * bevel);
    float light = 0.23 * ridge + (0.36 + 0.16 * energy) * highlight + 0.66 * glint;
    float3 finish = mix(chrome, float3(0.978, 0.985, 1.000), saturate(light));
    return command ? amethyst(smoothstep(0.42, 0.85, finish.g)) : finish;
}

float4 over(float4 base, float3 pigment, float alpha) {
    return mix(base, float4(pigment, 1.0), alpha);
}

// One reflection spans all 27 x 7 cells. As in holo.wgsl, only energy from
// this column and its immediate neighbors can illuminate an outer row.
float4 dots(float4 base, float2 point, float aa, float reveal, float4 motion,
            device const float *bands, bool command) {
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
    float center = row == 0.0 ? 0.32 + 0.68 * smoothstep(0.0, 0.36, energy) : 0.0;
    float light = (reduced || row == 0.0 ? center : max(body, proximity)) * reveal;
    float radius = 0.205 + (reduced ? 0.07 : 0.13 * light);
    float coverage = 1.0 - smoothstep(radius - aa, radius + aa, length(point - cell));
    if (coverage == 0.0) return base;
    float3 film = foil(0.31 * cell.x / 26.0 + 0.1, 0.5 + cell.y * 0.06, motion.y, motion.z, command);
    float crest = smoothstep(0.66, 1.0, energy) * smoothstep(1.0, 3.0, row);
    float3 pigment = mix(film, pearl, 0.16 + 0.8 * crest);
    float3 graphite = float3(0.16, 0.17, 0.21);
    float along = saturate(point.x / 27.0 + 0.5);
    float wake = smoothstep(0.0, 0.42, reveal - 0.58 * along);
    return over(base, mix(graphite, pigment, light), coverage * reveal * wake);
}

// Same uniform scale and optical offset per clip as holo.wgsl.
float3 hareFit(int index) {
    if (index < 24) return float3(1.04, 0.030, 0.010);
    if (index < 48) return float3(1.05, 0.048, 0.014);
    if (index < 72) return float3(1.07, 0.022, 0.0);
    if (index < 96) return float3(1.06, 0.055, 0.0);
    if (index < 120) return float3(1.04, 0.020, 0.010);
    return float3(1.11, 0.0, 0.010);
}

float4 tile(texture2d<half> atlas, float2 point, int index) {
    constexpr sampler s(coord::normalized, address::clamp_to_edge, filter::linear);
    float3 fit = hareFit(index);
    float2 uv = (point - fit.yz) / fit.x + 0.5;
    if (any(abs(uv - 0.5) > 0.5)) return 0.0;
    // Clamp to texel centers so linear filtering cannot pick up the next clip.
    constexpr float inset = 0.5 / 128.0;
    float2 origin = float2(index % 12, index / 12);
    return float4(atlas.sample(s, (origin + clamp(uv, inset, 1.0 - inset)) / 12.0, level(0)));
}

float4 hare(float4 base, texture2d<half> atlas, float2 point, float3 frames) {
    if (any(abs(point) > 0.63)) return base;
    float4 pixel = tile(atlas, point, int(frames.y));
    if (frames.z < 1.0) {
        pixel = mix(tile(atlas, point, int(frames.x)), pixel, smoothstep(0.0, 1.0, frames.z));
    }
    // SwiftUI supplies premultiplied samples. Preserve the artist's finish.
    return pixel + base * (1.0 - pixel.a);
}

// holo.wgsl: clockwise distance around a rounded rectangle, in turns.
float perimeter(float2 p, float2 straight, float radius) {
    float2 q = abs(p) - straight;
    float quarter = straight.x + 0.5 * M_PI_F * radius + straight.y;
    float s = abs(p.x);
    if (q.x > 0.0) {
        s = q.y > 0.0 ? straight.x + radius * atan2(q.x, q.y) : quarter - abs(p.y);
    }
    if (p.y > 0.0) s = 2.0 * quarter - s;
    return (p.x < 0.0 ? -s : s) / (4.0 * quarter);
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

float3 chrome(float3 ink, float turn, float edge, float aa, float width,
              float light, float glow, float4 motion, float3 surface, bool command) {
    float angle = turn * 6.283185307;
    float beam = surface.x * pow(0.5 + 0.5 * cos(angle - motion.y), 9.0);
    float pool = 0.5 + 0.5 * sin(2.0 * angle - motion.y + 0.72 * sin(3.0 * angle + motion.y));
    width += beam + pool * (0.35 + 0.65 * motion.z);
    float depth = saturate(edge / width);
    float3 film = foil(turn, depth, motion.y, motion.z, command);
    film = mix(film, surface.y > 0.0 ? pearl : coral, abs(surface.y) * 0.8);
    film = mix(film, pearl, beam * 0.8);
    // Catch light on the outer lip and roll the inner bevel into the black shell.
    film = mix(film, pearl, 0.38 * (1.0 - smoothstep(0.0, 0.34, depth)));
    float rim = (1.0 - smoothstep(width - aa, width + aa, edge))
              * (1.0 - 0.72 * smoothstep(0.42, 1.0, depth));
    float shine = (glow + 0.18 * beam) * exp2(-max(0.0, edge - width) / 2.5);
    return mix(ink + film * shine, film, saturate(light + beam + abs(surface.y)) * rim);
}

// Panel width, reach and shoulder highlights are functions of the same
// reversible reveal as pill.rs::liquid_panel, not independent animations.
float4 liquid(float2 p, float radius, float straight, float aa, float open,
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

    float blend = t > 0.0 ? smoothstep(-5.0, 14.0, -capsule) : 0.0;
    float3 color = 0.0;
    if (blend < 1.0) {
        float y = p.y / radius;
        color = mix(float3(0.092, 0.092, 0.118), float3(0.018, 0.019, 0.030), smoothstep(-1.0, 0.35, y));
        color += 0.026 * smoothstep(0.55, 1.0, y);
        if (edge < 16.0) {
            float caps = smoothstep(straight - radius * 0.55, straight + radius, abs(p.x));
            float width = clamp(radius * 0.09, 3.0, 4.5) + caps * 0.65 + open * 0.45;
            float turn = perimeter(p, float2(straight, 0.0), radius);
            color = chrome(color, turn, edge, aa, width, 0.54 + 0.30 * caps + 0.18 * open,
                           0.06 + 0.12 * caps, motion, surface, command);
        }
    }
    if (blend > 0.0) {
        float tone = saturate(0.5 - local.y / max(4.0 * extent.y, 1.0));
        float3 ink = float3(0.031, 0.033, 0.049) + tone * float3(0.027, 0.027, 0.033);
        if (edge < 16.0) {
            float2 shoulder = float2(abs(p.x) - throat, p.y - near + 7.0);
            float lens = 1.0 - smoothstep(4.0, 49.0, length(shoulder));
            float pulse = 4.0 * t * (1.0 - t);
            float travel = abs(p.x - (3.8 * t - 1.9) * extent.x);
            float sweep = pulse * (1.0 - smoothstep(0.0, 98.0, travel));
            float light = saturate((0.66 + 0.33 * pulse) * lens + 0.66 * sweep);
            float turn = perimeter(local, extent - corner, corner);
            ink = chrome(ink, turn, edge, aa, 1.65 + light * (1.7 + 2.0 * pulse),
                         0.63 + 0.37 * light, 0.06 + 0.15 * light, motion, surface, false);
        }
        color = mix(color, ink, blend);
    }
    return float4(color, smoothstep(-aa, aa, edge));
}
} // namespace haste

// Same liquid, foil and geometry as the closed frame below. SwiftUI can
// composite the stationary artwork without resampling it at the film rate.
[[stitchable]] half4 hasteRestingFilm(float2 position, float4 bounds, float phase,
                                     float scale, float4 layout) {
    float width = min(bounds.z, layout.x);
    if (width < 8.0 || layout.y < 4.0) return half4(0.0);
    float aa = 0.60 / scale;
    float radius = min(layout.y * 0.5, width * 0.22) - aa;
    float straight = min(width * 0.5 - aa, radius * 2.42) - radius;
    float2 p = position - bounds.xy - 0.5 * float2(bounds.z, layout.y);
    float4 body = haste::liquid(p, radius, straight, aa, 0.0, float4(0.0, phase, 0.0, 0.0),
                                float3(0.0, 0.0, scale), layout, bounds.zw, false);
    return half4(float4(body.rgb * body.a, body.a));
}

[[stitchable]] half4 hasteRestingHare(float2 position, float4 bounds, texture2d<half> atlas,
                                     float tile, float scale, float width) {
    float radius = min(bounds.w * 0.5, min(width, bounds.z) * 0.22) - 0.60 / scale;
    if (radius <= 0.0) return half4(0.0);
    float2 point = (position - bounds.xy - 0.5 * bounds.zw) / (1.88 * radius);
    if (any(abs(point) > 0.63)) return half4(0.0);
    return half4(haste::tile(atlas, point, int(tile)));
}

// The Metal frame stays mounted at full width so the shell, mark and dots
// share a reversible clock, independent of SwiftUI layout and the mic tap.
[[stitchable]] half4 hasteMercury(float2 position, float4 bounds, texture2d<half> atlas,
                                  float3 frames, float4 motion, float3 surface, float4 layout, float3 mode,
                                  device const float *bands, int count) {
    float width = min(bounds.z, layout.x);
    if (width < 8.0 || layout.y < 4.0) return half4(0.0);
    float2 p = position - bounds.xy - 0.5 * float2(bounds.z, layout.y);
    float aa = 0.60 / surface.z;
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
    float full = width * mix(0.50, 0.38, compact) - aa;
    float halfWidth = mix(idle, full, open) - 2.0 * gather;
    float straight = max(0.0, halfWidth - radius);
    float4 body = haste::liquid(p, radius, straight, aa, open, motion, surface, layout, bounds.zw, command);
    if (body.a == 0.0 || p.y > radius) return half4(float4(body.rgb * body.a, body.a));
    float4 result = float4(body.rgb, 1.0);
    // Center the pair when the height limits pitch. With live words the last
    // cell ends at 52% of the full pill; SwiftUI owns the 54–92% interval.
    float mark = mix(radius, min(radius, width * 0.12), words);
    float left = -full + radius * mix(1.0, 0.92, words);
    float right = mix(full - radius * 0.55, width * 0.02, words);
    // Reserve the forward paw and gallop stride even while switching modes.
    float span = right - left - mark * 0.96;
    float pitch = min(span / 27.0, radius / 4.5);
    float inset = 0.5 * (span - 27.0 * pitch);
    // The seated pose fills the tile vertically. Keep both ears inside the rim.
    float size = mix(radius * (1.88 - 0.08 * gather), mark * 1.66, glide);
    float x = (left + inset + full - halfWidth) * glide;
    float2 local = p - float2(x, 0.0);
    if (reveal > 0.0) {
        float2 matrix = p - float2(right - inset - 13.5 * pitch, 0.0);
        float head = mix(-13.0, 13.0, reveal) * pitch;
        float wake = smoothstep(-14.0, -12.0, matrix.x / pitch)
            * (1.0 - smoothstep(0.0, 1.5, (matrix.x - head) / pitch));
        float power = 4.0 * reveal * (1.0 - reveal) * wake;
        if (power > 0.0 && abs(p.y) < pitch) {
            float3 pigment = haste::foil(0.012 * p.x / pitch + 0.058, 0.5, motion.y, motion.z, command);
            result = haste::over(result, pigment, power * exp2(-abs(p.y) / 1.2));
        }
        float clear = smoothstep(0.53, 0.58, local.x / size);
        if (clear > 0.0) {
            result = mix(result, haste::dots(result, matrix / pitch, aa / pitch, reveal, motion, bands, command), clear);
        }
    }
    result = haste::hare(result, atlas, local / size, frames);
    return half4(result * body.a);
}
