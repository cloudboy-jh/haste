// Straight sRGB. One turn along the silhouette, depth from the outside lip
// (0) to the inside lip (1). Both the path and the phase (radians) wrap.
fn foil(turn: f32, depth: f32, phase: f32, energy: f32) -> vec3<f32> {
    let a = turn * 6.283185307;
    let bevel = depth - 0.5;

    // Counter-moving folds bend the reflected light across the bevel. Their
    // interference stretches a reflection, then splits it into two glints.
    let swell = sin(2.0 * a - phase + 0.62 * sin(a + phase));
    let twist = sin(3.0 * a + phase + swell * (0.82 + 0.46 * energy));
    let tilt = bevel * (0.46 + 0.48 * twist);
    let film = 0.67 * swell + 0.48 * twist + tilt;
    let violet = vec3<f32>(0.536, 0.305, 0.988);
    let blue = vec3<f32>(0.275, 0.632, 1.000);
    let rose = vec3<f32>(0.998, 0.546, 0.807);
    let lavender = vec3<f32>(0.795, 0.696, 1.000);
    let pearl = vec3<f32>(0.978, 0.985, 1.000);
    let cool = mix(violet, blue, smoothstep(0.16, 0.90, -film));
    let warm = mix(lavender, rose, smoothstep(0.32, 0.92, film));
    let pigment = mix(cool, warm, smoothstep(-0.08, 0.24, film));

    // A dark reflected horizon next to the softbox keeps the metal legible
    // even when the entire cross section is only two device pixels wide.
    let reflection = film + 0.17 * sin(5.0 * a - phase + twist);
    let horizon = 1.0 - smoothstep(0.0, 0.23, abs(reflection + 0.23));
    let highlight = 1.0 - smoothstep(0.0, 0.40, abs(reflection));
    let glint = 1.0 - smoothstep(0.0, 0.105, abs(reflection));
    let ridge = 1.0 - smoothstep(0.0, 0.34, abs(bevel + 0.14 - 0.16 * swell));
    let chrome = pigment * (0.98 - 0.26 * horizon - 0.38 * bevel * bevel);
    let light = 0.23 * ridge + (0.36 + 0.16 * energy) * highlight + 0.66 * glint;
    return mix(chrome, pearl, min(light, 1.0));
}
