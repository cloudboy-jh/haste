// Recolour Rune's antialiased border mask. Rounding and device-pixel
// coverage stay identical to the static border while the shader warms up.
const stops = array<vec4<f32>, 10>(
    vec4<f32>(121, 183, 255, 0.00),
    vec4<f32>(231, 247, 255, 0.11),
    vec4<f32>(172, 133, 255, 0.24),
    vec4<f32>(255, 180, 228, 0.37),
    vec4<f32>(248, 243, 255, 0.49),
    vec4<f32>(153, 123, 255, 0.60),
    vec4<f32>(127, 216, 255, 0.71),
    vec4<f32>(240, 236, 255, 0.80),
    vec4<f32>(212, 147, 255, 0.91),
    vec4<f32>(121, 183, 255, 1.00),
);

@fragment
fn fs_main(input: RuneShaderIn) -> @location(0) vec4<f32> {
    let alpha = rune_sample(input.uv).a;
    if alpha == 0.0 { return vec4<f32>(0.0); }

    // A 112° reflection across a strip 220% as wide as the box.
    let axis = vec2<f32>(0.927184, 0.374607) * u_rune.size;
    let offset = 0.6 * (1.0 - cos(u_rune.time * 0.698132));
    let t = dot(input.uv + vec2<f32>(offset, 0.0), axis) / (2.2 * axis.x + axis.y);
    var i = 1u;
    while i < 9u && t > stops[i].w { i++; }
    let a = stops[i - 1u];
    let b = stops[i];
    let rgb = mix(a.rgb, b.rgb, (t - a.w) / (b.w - a.w)) / 255.0;
    return rune_from_srgb(vec4<f32>(rgb, alpha));
}
