// Haste · Soft flow, world anchor. Adapted from Rune's fill/common shaders
// (1e75a0a8c7cf8de0794aeadb7e03a8b705e78040) via the Haste material lab.
// MIT License
//
// Copyright (c) 2026 Anomaly
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in all
// copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
// SOFTWARE.

fn pcg(v: u32) -> u32 {
    let s = v * 747796405u + 2891336453u;
    let w = ((s >> ((s >> 28u) + 4u)) ^ s) * 277803737u;
    return (w >> 22u) ^ w;
}

fn grad2(c: vec2<i32>, seed: u32) -> vec2<f32> {
    let hash = pcg(bitcast<u32>(c.x) ^ pcg(bitcast<u32>(c.y) ^ pcg(seed)));
    let a = f32(hash >> 8u) * (6.2831853 / 16777216.0);
    return vec2<f32>(cos(a), sin(a));
}

fn gnoise(p: vec2<f32>, seed: u32) -> f32 {
    let i = vec2<i32>(floor(p));
    let f = fract(p);
    let u = f * f * f * (f * (f * 6.0 - vec2<f32>(15.0)) + vec2<f32>(10.0));
    let a = dot(grad2(i, seed), f);
    let b = dot(grad2(i + vec2<i32>(1, 0), seed), f - vec2<f32>(1.0, 0.0));
    let c = dot(grad2(i + vec2<i32>(0, 1), seed), f - vec2<f32>(0.0, 1.0));
    let d = dot(grad2(i + vec2<i32>(1), seed), f - vec2<f32>(1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y) * 1.41421;
}

fn flow_height(p: vec2<f32>, t: f32) -> f32 {
    let rot = mat2x2<f32>(0.8, 0.6, -0.6, 0.8);
    return gnoise(p + vec2<f32>(0.0, t * 0.11), 3u)
        + 0.5 * gnoise(rot * p * 2.03 - vec2<f32>(t * 0.07, 0.0), 17u);
}

fn gauss(x: f32, w: f32) -> f32 {
    return exp(-x * x / (w * w));
}

// All three pigments and softboxes are sampled by one reflected normal.
fn haste_studio(r: vec3<f32>) -> vec3<f32> {
    let holofilm = 0.99;
    let violet = mix(vec3<f32>(0.32), vec3<f32>(0.42, 0.23, 0.94), holofilm);
    let blue = mix(vec3<f32>(0.60), vec3<f32>(0.22, 0.68, 1.0), holofilm);
    let rose = mix(vec3<f32>(0.57), vec3<f32>(1.0, 0.43, 0.72), holofilm);
    let pearl = vec3<f32>(0.97, 0.99, 1.0);
    let a = dot(r, normalize(vec3<f32>(0.76, 0.57, 0.31)));
    let b = dot(r, normalize(vec3<f32>(-0.64, 0.54, 0.55)));
    let c = dot(r, normalize(vec3<f32>(0.32, -0.84, 0.44)));
    var env = vec3<f32>(0.039, 0.042, 0.054);
    env += violet * (0.44 * gauss(a + 0.24, 0.45));
    env += blue * (0.78 * gauss(b - 0.65, 0.32));
    env += rose * (0.69 * gauss(c - 0.64, 0.32));
    env += pearl * (0.46 * gauss(a - 0.48, 0.22) + 0.23 * gauss(c + 0.81, 0.22));
    env += pearl * (1.22 * gauss(a - 0.48, 0.073) * smoothstep(-0.45, 0.35, r.z)
        + 1.52 * smoothstep(0.89, 0.987, b)
        + 1.08 * gauss(c + 0.66, 0.068) * smoothstep(-0.4, 0.52, r.x)
        + 0.92 * smoothstep(0.91, 0.98, c));
    return 0.5 * pow(2.0 * env, vec3<f32>(1.16));
}

fn soft_flow(q: vec2<f32>, half_size: vec2<f32>, straight: vec2<f32>, depth: f32,
             t: f32, brightness: f32) -> vec3<f32> {
    let v = q - clamp(q, -straight, straight);
    let rim = clamp(1.0 - depth / 7.5, 0.0, 0.92);
    var tilt = v / max(0.01, length(v)) * rim / sqrt(1.0 - rim * rim)
        + q / half_size * vec2<f32>(0.55, 1.0) * 0.75;
    let world = (q + vec2<f32>(261.12, 56.32)) / 126.0;
    let warp = vec2<f32>(gnoise(world * 0.6 + vec2<f32>(t * 0.05, 1.7), 7u),
                         gnoise(world * 0.6 + vec2<f32>(4.3, -t * 0.06), 11u)) * 0.9;
    let p = world + warp;
    let h = flow_height(p, t);
    let grad = (vec2<f32>(flow_height(p + vec2<f32>(0.04, 0.0), t),
                          flow_height(p + vec2<f32>(0.0, 0.04), t)) - vec2<f32>(h)) / 0.04;
    let k = 0.27 * 0.42 * (1.0 - 0.6 * rim * rim);
    tilt -= grad * k;
    let n = normalize(vec3<f32>(tilt, 1.0));
    let r = reflect(vec3<f32>(0.0, 0.0, -1.0), n);
    let cs = cos(-0.12);
    let sn = sin(-0.12);
    let env = haste_studio(normalize(vec3<f32>(mat2x2<f32>(cs, sn, -sn, cs) * r.xy, r.z)));

    // #e9ecf0 in linear light, lit by white. Tone-map before sRGB blending.
    let tint = vec3<f32>(0.81484657, 0.83879901, 0.87136712);
    let grazing = 1.0 - n.z;
    var f = mix(tint, vec3<f32>(1.0), pow(grazing, 5.0));
    let ph = 1.6 * grazing + 0.35 * h;
    let film = vec3<f32>(0.5) + 0.5 * cos(6.2831853 * (vec3<f32>(ph) + vec3<f32>(0.0, 0.33, 0.67)));
    let strength = clamp(smoothstep(0.04, 0.45, grazing) + length(grad) * k * 0.8, 0.0, 1.0);
    f *= mix(vec3<f32>(1.0), vec3<f32>(0.55) + 0.9 * film, 0.19 * strength);
    var col = f * env * brightness;
    col = min(col, vec3<f32>(0.78)) + 0.22 * (vec3<f32>(1.0)
        - exp(-max(col - vec3<f32>(0.78), vec3<f32>(0.0)) / 0.22));
    return select(12.92 * col, 1.055 * pow(col, vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055),
                  col > vec3<f32>(0.0031308));
}
