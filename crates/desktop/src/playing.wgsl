// Bass to treble, sampled at the current mpv playback position.
fn meter(p: vec2<f32>) -> f32 {
    let band = round(p.x / 4.0);
    if abs(band) > 2.0 { return 0.0; }
    let levels = array<f32, 5>(u_rune.params[1].x, u_rune.params[1].y, u_rune.params[1].z, u_rune.params[1].w, u_rune.params[2].x);
    let height = 0.8 + 10.0 * levels[u32(band + 2.0)];
    let d = length(vec2(p.x - 4.0 * band, max(abs(p.y) - height, 0.0)));
    return 1.0 - smoothstep(0.75, 1.65, d);
}

@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let p = in.uv * u_rune.size;
    let t = u_rune.time * (6.2831853 / 6.0);
    // Reuse the rounded row mask, including fractional pixels at non-integer zoom.
    let mask = min(1.0, rune_sample(in.uv).a / u_rune.params[0].a);
    let accent = rune_linear_to_srgb(u_rune.params[0].rgb);
    let bars = meter(p - vec2(22.0, u_rune.size.y * 0.5));
    let bands = u_rune.params[1];
    let energy = vec3(bands.x, (bands.y + bands.z) * 0.5, (bands.w + u_rune.params[2].x) * 0.5);

    // Keep the crest below the text and taper it before the duration.
    let x = p.x * 0.023;
    let y = u_rune.size.y - p.y;
    let envelope = smoothstep(0.06, 0.42, in.uv.x) * smoothstep(18.0, 100.0, u_rune.size.x - p.x);
    let a = sin(x - t * 2.0);
    let b = sin(x * 1.61 - t + 1.2);
    let c = sin(x * 0.72 + t);
    let peaks = vec3(1.0) + energy * vec3(6.0 + 4.2*a + 1.6*b, 6.0 + 4.0*b + 2.4*c, 6.0 + 4.6*c - 2.0*a);
    let dist = abs(vec3(y) - peaks);
    let glow = exp2(-dist * 0.31);
    let lines = 1.0 - smoothstep(vec3(0.0), vec3(1.25), dist);
    let wave = dot(lines + glow * 0.58, energy * vec3(0.34, 0.22, 0.16)) * envelope;
    let wash = 0.035 + 0.10 * exp2(-p.x / 85.0) + 0.08 * envelope * exp2(-y / 13.0);
    let tint = mix(accent, vec3(0.06, 0.78, 0.59), 0.50 + 0.35*b);
    return rune_from_srgb(vec4(mix(tint, accent, bars), mask * mix(wash + wave, 1.0, bars)));
}
