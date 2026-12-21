#include <metal_stdlib>
using namespace metal;

namespace haste {
constant float3 pearl = float3(0.922, 0.935, 1.000);
constant float3 violet = float3(0.655, 0.545, 0.980);
constant float3 coral = float3(0.985, 0.413, 0.446);

// crates/haste-ui/src/foil.wgsl, straight sRGB. Keep the two counter-moving
// folds, dark horizon and narrow pearl glint in the same space as the desktop.
float3 foil(float turn, float depth, float phase, float energy) {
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
    return mix(chrome, float3(0.978, 0.985, 1.000), saturate(light));
}

float4 over(float4 base, float3 pigment, float alpha) {
    return mix(base, float4(pigment, 1.0), alpha);
}

// One reflection spans all 27 x 7 cells. As in holo.wgsl, only energy from
// this column and its immediate neighbors can illuminate an outer row.
float4 dots(float4 base, float2 point, float aa, float reveal, float4 motion,
            device const float *bands) {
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
    float3 film = foil(0.31 * cell.x / 26.0 + 0.1, 0.5 + cell.y * 0.06, motion.y, motion.z);
    float crest = smoothstep(0.66, 1.0, energy) * smoothstep(1.0, 3.0, row);
    float3 pigment = mix(film, pearl, 0.16 + 0.8 * crest);
    float3 graphite = float3(0.16, 0.17, 0.21);
    float along = saturate(point.x / 27.0 + 0.5);
    float wake = smoothstep(0.0, 0.42, reveal - 0.58 * along);
    return over(base, mix(graphite, pigment, light), coverage * reveal * wake);
}

float4 hare(float4 base, texture2d<half> icon, float2 uv, float opacity,
            float phase, float4 surface) {
    if (any(abs(uv - 0.5) > 0.5)) return base;
    constexpr sampler s(coord::normalized, address::clamp_to_zero, filter::linear);
    float4 pixel = float4(icon.sample(s, uv, level(0)));
    if (pixel.a == 0.0) return base;
    float3 metal = pixel.rgb / pixel.a;
    float turn = 0.37 * (uv.x - 0.5) + 0.16 * (uv.y - 0.5);
    if (surface.x > 0.0) {
        float lag = fract(phase / 6.283185307 - turn + 0.5) - 0.5;
        float wake = smoothstep(-0.035, 0.01, lag) * (1.0 - smoothstep(0.01, 0.32, lag));
        float head = 1.0 - smoothstep(0.0, 0.038, abs(lag));
        metal = mix(mix(metal, violet, 0.38 * wake), pearl, saturate(0.39 * wake + 0.9 * head));
    } else {
        // Move a soft highlight over the printed colors, leaving dark details intact.
        float glint = 1.0 - smoothstep(0.0, 0.05, abs(turn - surface.z));
        metal = mix(metal, pearl, 0.16 * glint * smoothstep(0.12, 0.65, metal.b));
    }
    metal = mix(metal, surface.y > 0.0 ? pearl : coral, 0.74 * abs(surface.y));
    return over(base, metal, pixel.a * opacity);
}
// Follow the two straight edges and semicircles at constant speed. A polar
// angle alone would race along the sides as the capsule unfolds.
float perimeter(float2 p, float straight, float radius) {
    float arc = M_PI_F * radius;
    float distance = clamp(p.x, -straight, straight) + straight;
    if (abs(p.x) > straight) {
        float angle = atan2(abs(p.x) - straight, abs(p.y));
        distance += sign(p.x) * radius * angle;
    }
    return (p.y < 0.0 ? distance : 4.0 * straight + arc - distance)
        / (4.0 * straight + 2.0 * arc);
}

float3 shell(float2 p, float radius, float straight, float edge, float aa,
             float open, float4 motion, float4 surface) {
    float y = p.y / radius;
    float3 top = float3(0.092, 0.092, 0.118);
    float3 ink = mix(top, float3(0.018, 0.019, 0.030), smoothstep(-1.0, 0.35, y));
    ink += 0.026 * smoothstep(0.55, 1.0, y);
    if (edge > 16.0) return ink;

    float turn = perimeter(p, straight, radius);
    float phase = surface.x > 0.0 ? motion.y : surface.z + motion.y * open;
    float work = 0.5 + 0.5 * cos(turn * 6.283185307 - phase);
    float beam = surface.x * pow(work, 9.0);
    float caps = smoothstep(straight - radius * 0.55, straight + radius, abs(p.x));
    float light = saturate(0.54 + caps * 0.30 + open * 0.18 + beam + abs(surface.y));
    float width = clamp(radius * 0.09, 3.0, 4.5) + caps * 0.65 + open * 0.45 + beam;
    float depth = saturate(edge / width);
    float3 film = foil(turn, depth, phase, motion.z);
    film = mix(film, surface.y > 0.0 ? pearl : coral, abs(surface.y) * 0.8);
    film = mix(film, pearl, beam * 0.8);
    // Catch light on the outer lip and roll the inner bevel into the black shell.
    film = mix(film, pearl, 0.38 * (1.0 - smoothstep(0.0, 0.34, depth)));
    float rim = (1.0 - smoothstep(width - aa, width + aa, edge))
              * (1.0 - 0.72 * smoothstep(0.42, 1.0, depth));
    float shine = (0.06 + 0.12 * caps + 0.18 * beam) * exp2(-max(0.0, edge - width) / 2.5);
    return mix(ink + film * shine, film, light * rim);
}
} // namespace haste

// The Metal frame stays mounted at full width so the shell, mark and dots
// share a reversible clock, independent of SwiftUI layout and the mic tap.
[[stitchable]] half4 hasteMercury(float2 position, float4 bounds, texture2d<half> mask,
                                  float4 motion, float4 surface, device const float *bands, int count) {
    float2 p = position - bounds.xy - 0.5 * bounds.zw;
    float aa = 0.60 / surface.w;
    if (bounds.z < 8.0 || bounds.w < 4.0) return half4(0.0);
    float t = motion.x;
    float gather = smoothstep(0.0, 0.060, t) * (1.0 - smoothstep(0.060, 0.149, t));
    float open = smoothstep(0.025, 0.270, t);
    float glide = smoothstep(0.045, 0.230, t);
    float reveal = smoothstep(0.100, 0.265, t);
    float radius = min(bounds.w * 0.5, bounds.z * 0.22) - aa;
    float idle = min(bounds.z * 0.5 - aa, radius * 2.42);
    float halfWidth = mix(idle, bounds.z * 0.5 - aa, open) - 2.0 * gather;
    float straight = max(0.0, halfWidth - radius);
    float edge = radius - length(float2(max(abs(p.x) - straight, 0.0), p.y));
    if (edge < -aa) return half4(0.0);
    float3 shell = haste::shell(p, radius, straight, edge, aa, open, motion, surface);
    float4 result = float4(shell, 1.0);
    float size = radius * (1.94 - 0.08 * gather - 0.66 * glide);
    float x = -(halfWidth - radius) * glide;
    float2 local = p - float2(x, 0.0);
    if (reveal > 0.0) {
        float inset = radius * 0.55;
        float pitch = min((bounds.z - 2.0 * radius - inset) / 28.0, radius / 4.5);
        float2 matrix = p - float2(radius - inset * 0.5, 0.0);
        float head = mix(-13.0, 13.0, reveal) * pitch;
        float wake = smoothstep(-14.0, -12.0, matrix.x / pitch)
            * (1.0 - smoothstep(0.0, 1.5, (matrix.x - head) / pitch));
        float power = 4.0 * reveal * (1.0 - reveal) * wake;
        if (power > 0.0 && abs(p.y) < pitch) {
            float3 pigment = haste::foil(0.012 * p.x / pitch + 0.058, 0.5, motion.y, motion.z);
            result = haste::over(result, pigment, power * exp2(-abs(p.y) / 1.2));
        }
        result = haste::dots(result, matrix / pitch, aa / pitch, reveal, motion, bands);
    }
    result = haste::hare(result, mask, local / size + 0.5, 1.0, motion.y, surface);
    return half4(result * smoothstep(-aa, aa, edge));
}
