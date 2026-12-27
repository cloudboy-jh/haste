#include <metal_stdlib>
using namespace metal;

namespace running {
constant float tau = 2.0 * M_PI_F;

// Squared height and its negative half-gradient. Carry the slope through
// each join so the reflection flows over the neck without a seam.
float3 bead(float2 p, float2 center, float radius) {
    float2 d = p - center;
    return float3(radius * radius - dot(d, d), d);
}

float3 join(float3 a, float3 b, float tension) {
    float t = saturate(0.5 + 0.5 * (b.x - a.x) / tension);
    float3 result = mix(a, b, t);
    result.x += tension * t * (1.0 - t);
    return result;
}

float2 radial(float angle) { return float2(cos(angle), sin(angle)); }

float3 surface(float2 p, float seconds, float a) {
    float two = 0.0, three = 0.0, orbit = 0.0, weight = 0.0, ring = 0.0;
    float2 scale = 1.0;
    float t = fract(seconds / 3.0);
    if (seconds < 3.0) {
        two = smoothstep(0.0, 0.335, t) * (1.0 - smoothstep(0.695, 0.993, t));
        three = smoothstep(0.335, 0.655, t) * (1.0 - smoothstep(0.685, 0.995, t));
    } else if (seconds < 6.0) {
        orbit = smoothstep(0.018, 0.297, t) * (1.0 - smoothstep(0.733, 0.987, t));
    } else {
        // Recoil trades width for height without changing the projected area.
        float time = seconds - 6.0;
        weight = smoothstep(0.0, 0.22, time) * (1.0 - smoothstep(1.82, 3.0, time));
        float pressure = 0.341 * weight * exp(-0.98 * time) * cos(tau * (time - 0.241) / 1.025);
        scale = exp(float2(pressure, -pressure));
        ring = 0.034 * weight * exp(-1.45 * time) * sin(tau * (time - 0.07) / 0.59);
    }

    float tilt = -0.59 + 0.32 * sin(a - 0.28) + 0.17 * sin(2.0 * a + 0.35);
    float2 axis = radial(tilt);
    float2 across = float2(-axis.y, axis.x);
    float2 q = p * scale;
    float u = dot(q, axis), v = dot(q, across);
    float xWave = 1.0 - 0.57 * weight - 0.38 * orbit;
    float yWave = 1.0 - 0.48 * weight;
    float bend = 0.18 * (0.99 * sin(a + 0.6) + 0.26);
    float2 warped = float2(
        u + xWave * (0.053 * sin(4.6 * v + a) + 0.009 * cos(7.0 * u - 2.0 * v + a)),
        v + yWave * (bend * (u * u - 0.19) + 0.05 * sin(5.0 * u - a + 0.4)) + ring * (3.0 * q.x * q.x - 0.47));

    float2 first = float2(-0.052 - 0.258 * two - 0.06 * three, 0.045 * sin(2.0 * a) - 0.305 * three);
    float2 second = float2(0.22 + 0.405 * two - 0.112 * three, -0.076 * sin(a + 0.3) + 0.06 * cos(2.0 * a));
    float2 third = float2(-0.24 + 0.072 * sin(a - 0.43) + 0.19 * three, 0.16 + 0.055 * sin(a) + 0.466 * three);
    if (orbit > 0.0) {
        float turn = tau * (t - 0.195) / 0.61;
        float angle = turn - tilt - 0.26 * sin(turn) - 0.48;
        first = mix(first, 0.488 * radial(angle + 3.75), orbit);
        second = mix(second, 0.567 * radial(angle - 0.44), orbit);
        third = mix(third, 0.595 * radial(angle + 1.65), orbit);
    }
    float3 main = bead(warped, first, 0.67 - 0.162 * two - 0.122 * three + 0.016 * cos(2.0 * a + 0.4) - 0.317 * orbit);
    float3 small = bead(warped, second, 0.36 - 0.054 * two + 0.012 * sin(2.0 * a) - 0.052 * orbit);
    float3 tiny = bead(warped, third, 0.304 - 0.032 * two + 0.014 * sin(a + 0.8) - 0.027 * orbit);
    float3 merged = join(main, tiny, 0.17 - 0.068 * three - 0.065 * orbit);
    float3 h = join(merged, small, 0.21 - 0.10 * two - 0.09 * orbit);

    // Transform the slope back through the ripple, rotation and squeeze.
    float ripple = 0.009 * sin(7.0 * u - 2.0 * v + a);
    float du = h.y * (1.0 - 7.0 * ripple * xWave)
             + h.z * yWave * (2.0 * bend * u + 0.25 * cos(5.0 * u - a + 0.4));
    float dv = h.z + h.y * xWave * (0.053 * 4.6 * cos(4.6 * v + a) + 2.0 * ripple);
    float2 slope = du * axis + dv * across;
    slope.x += h.z * 6.0 * ring * q.x;
    return float3(h.x, slope * scale);
}

// Reflection bands in sRGB, from the upper rim down to the lower horizon.
constant float4 bands[] = {
    {0.000, 95,142,182}, {0.055,209,206,244}, {0.116,244,249,255}, {0.168,243,249,255},
    {0.250,164,189,228}, {0.380, 57, 60, 98}, {0.430, 22, 21, 51}, {0.465, 67, 68,117},
    {0.495,177,193,225}, {0.510,255,255,255}, {0.534,195,211,237}, {0.650,116,119,175},
    {0.735, 48, 42, 91}, {0.780, 98, 80,153}, {0.854,220,202,242}, {0.890,253,253,255},
    {0.946,146,180,226}, {1.000, 60, 94,144}
};

float3 chrome(float2 p, float3 n, float a) {
    float swell = sin(3.7 * n.x + 1.3 * n.y - a + 0.72 * sin(4.0 * p.y + a));
    float twist = sin(3.0 * n.y + 3.5 * n.x + a + 0.81 * swell);
    float wave = 0.62 * swell + 0.44 * twist;
    float ref = 0.49 + 0.445 * n.y - 0.116 * n.x + 0.086 * wave
              + 0.042 * sin(5.0 * p.x + 3.0 * p.y + a) + 0.045 * cos(6.0 * p.y - a);
    int hi = 1;
    while (hi < int(sizeof(bands) / sizeof(bands[0])) - 1 && bands[hi].x < ref) ++hi;
    float4 l = bands[hi - 1], r = bands[hi];
    float3 base = mix(l.yzw, r.yzw, smoothstep(l.x, r.x, ref));
    float hue = 3.9 * n.x + 1.3 * n.y + a + 1.8 * wave + 1.4;
    float harmonic = hue * (7.0 / 3.0);
    float3 film = float3(47.0 * cos(hue) + 14.0 * cos(harmonic),
                         33.0 * cos(hue + 2.094) + 14.0 * cos(harmonic - 2.094), 23.0 + 12.0 * sin(hue));
    float line = 0.77 * n.x + 0.29 * n.y + 0.46 + 0.13 * wave;
    float glint = 112.0 * exp(-178.0 * line * line) * smoothstep(0.2, 0.47, n.z);
    float rim = 197.0 * powr(saturate(1.0 - n.z), 4.0);
    return saturate((base + film * (0.67 + 0.33 * sin(6.0 * p.y - 4.0 * p.x + a)) + glint + rim) / 255.0);
}
} // namespace running

[[ stitchable ]] half4 hasteRunning(float2 position, float4 bounds, float seconds, float scale, float light) {
    float2 p = ((position - bounds.xy) / bounds.zw - 0.5) * 2.18;
    float phase = seconds * (running::tau / 9.0);
    float a = phase * 3.0 + 0.28 * sin(phase) - 0.14 * sin(2.0 * phase);
    float3 height = running::surface(p, seconds, a);
    float aa = 2.18 * max(length(height.yz), 0.01) / (bounds.z * scale);
    if (height.x <= -aa) return half4(0.0);
    float alpha = smoothstep(-aa, aa, height.x);
    float3 normal = normalize(float3(height.yz, sqrt(max(height.x, 0.000001))));
    float3 ink = running::chrome(p, normal, a);
    // Silvery highlights need a fine graphite keyline against Pearl.
    if (light > 0.0) {
        ink = mix(float3(0.29, 0.26, 0.45), ink, smoothstep(0.0, 2.6 * aa, height.x));
    }
    return half4(float4(ink * alpha, alpha));
}
