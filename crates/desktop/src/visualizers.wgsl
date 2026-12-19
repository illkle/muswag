// Classic: slots 0–4 are the latest five levels, then history phase, mode and palette.
// The next 48 slots each hold a 50 ms sample, with the newest first.
fn band_at(i: u32, band: u32) -> f32 {
    let v = u32(rune_param(8u + min(i, 47u)));
    return f32((v >> (5u * band)) & 31u) / select(31., 15., band == 4u);
}
fn envelope(age: f32, band: u32) -> f32 {
    let sample = max(0., age + .5);
    let i = u32(sample);
    let k = fract(sample);
    let a = select(band_at(max(i, 1u) - 1u, band), rune_param(band), i == 0u);
    let b = band_at(i, band);
    let c = band_at(i+1u, band);
    return b + .5 * ((a-b)*(1.-k)*(1.-k) + (c-b)*k*k);
}
// Comparison: slots 8–61 hold three sets of 18 equally spaced heights.
// Interpolate adjacent segments with matching tangents at each knot.
fn strand(x: f32, i: u32) -> f32 {
    let p = clamp(x, 0., 1.) * 17.;
    let j = min(u32(p), 16u);
    let start = 8u + 18u * i;
    let a = rune_param(start + max(j, 1u) - 1u);
    let b = rune_param(start + j);
    let c = rune_param(start + j + 1u);
    let d = rune_param(start + min(17u, j + 2u));
    let t = p - f32(j);
    return b + .5*t*((c-a) + t*((2.*a - 5.*b + 4.*c - d) + t*(3.*(b-c) + d-a)));
}

fn strands(uv: vec2<f32>, base: vec4<f32>, light: f32) -> vec4<f32> {
    let palette = array<vec3<f32>, 3>(
        vec3(.70,.98,.28), vec3(.27,.93,.50), vec3(.09,.83,.63)
    );
    let energy = rune_param(0u);
    let glow = rune_param(1u);
    let scale = smoothstep(0., 140., u_rune.size.y);
    let fade = smoothstep(0., .065, min(uv.x, 1.-uv.x));
    var ink = vec3(0.);
    var total = 0.;
    for (var i = 0u; i < 3u; i++) {
        let wave = strand(uv.x, i);
        let slope = dpdx(wave) / max(.000001, abs(dpdy(uv.y)));
        let dist = abs(uv.y - .5 - wave)*u_rune.size.y*inverseSqrt(1.+slope*slope);
        let line = 1. - smoothstep(.18 + .12*scale, 1.12 + .30*scale, dist);
        let halo = (.23 + .20*scale)*exp2(-.55*dist) + .14*scale*exp2(-.14*dist);
        let power = (line + glow*halo)*(.82 + .28*energy);
        ink += palette[i]*power;
        total += power;
    }
    let highlight = .12*smoothstep(1.45, 2.6, total);
    let hue = (ink/max(.001,total) + highlight) * (1. - .48*light);
    return rune_from_srgb(vec4(mix(base.rgb, hue, fade*min(1.,total)), base.a));
}

@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let uv = in.uv;
    let base = rune_sample_srgb(uv);
    let light = step(.5, base.r);
    let cfg = u_rune.params[14]; // response, travel seconds, separation, idle
    let shape = u_rune.params[15]; // density, glow, isolated band (-1 = all), cycles
    let mode = u32(u_rune.params[1].z);
    if mode >= 6u {
        return strands(uv, base, light);
    }
    let green = u_rune.params[1].w > .5;
    let palette = array<vec3<f32>, 5>(
        vec3(.69,.96,.30), vec3(.16,.92,.68), vec3(.26,.79,1.),
        vec3(.675,.565,1.), vec3(1.,.475,.70)
    );
    let x = uv.x;
    let pulse = mode == 0u;
    let together = mode == 1u;
    let mirror = mode == 3u;
    let bands = mode == 4u;
    let standing = mode == 5u;
    let travel = select(x, abs(2.*x - 1.), mirror);
    let age = travel * cfg.y * 20. - u_rune.params[1].y;
    let fade = smoothstep(0., .045, min(x, 1.-x));
    let taper = .46 + .54*sin(3.141593*x);
    var ink = vec3(0.);
    var total = 0.;
    for (var i = 0u; i < 5u; i++) {
        let f = f32(i);
        if shape.z >= 0. && f != shape.z { continue; }
        var signal = rune_param(i);
        if !together && !standing {
            signal = envelope(age,i);
        }
        var weight = 1.;
        var path = travel;
        if pulse {
            // The moving packet loses energy as it crosses the preview.
            signal *= exp2(-1.6*travel);
        } else if mirror {
            path = sqrt(travel*travel + .003);
        } else if bands {
            let dx = x - (.10 + .20*f);
            weight = exp2(-57.*dx*dx);
        }
        // Counter-moving oscillators like the original Drift in Together.
        // On attacks, bend the phase as well as lifting the amplitude so
        // a hit is visible even if it arrives at a wave's zero crossing.
        // Standing uses a fixed spatial profile. Only amplitude and glow
        // follow the current band, with no phase shift or playback history.
        let direction = select(1., -1., together && i%2u == 1u);
        let offset = select(direction * shape.w, 0., standing);
        let phase = 6.283185 * (shape.x * path - offset) * (1. + .3*f) + 2.4*f;
        let kick = cfg.x * signal;
        let bend = select(0., .95*kick, pulse || together);
        let carrier = .84*sin(phase + bend) + .16*sin(phase*2. + f + bend);
        let spread = cfg.z * select(1., weight, bands);
        let center = (.36 - .18*f)*spread;
        let amplitude = (.30*cfg.w + select(.36, .51, pulse || together || standing)*kick) * (1. - .76*spread);
        let wave = center + (.48 - abs(center))*tanh(amplitude*carrier*taper*weight/(.48-abs(center)));
        let dist = abs(uv.y - .5 - wave)*u_rune.size.y;
        // Measure the stroke perpendicular to the curve to keep steep attacks legible.
        let slope = dpdx(wave) / max(.000001, abs(dpdy(uv.y)));
        let line = 1. - smoothstep(.3, 1.4, dist*inverseSqrt(1.+slope*slope));
        let glow = .52*exp2(-.42*dist) + .15*exp2(-.09*dist);
        let power = (line + shape.y*glow*smoothstep(0.,145.,u_rune.size.y)) * weight * (.67 + .78*kick);
        let jade = mix(vec3(.63,.95,.18), vec3(.12,.86,.54), f*.25);
        ink += select(palette[i], jade, green) * power;
        total += power;
    }
    let hue = ink/max(.001,total) * (1. - .42*light);
    return rune_from_srgb(vec4(mix(base.rgb, hue, fade*min(1.,total)), base.a));
}
