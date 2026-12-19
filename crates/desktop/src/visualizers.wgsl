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

fn strands(uv: vec2<f32>, base: vec4<f32>, mode: u32) -> vec4<f32> {
    let palette = array<vec3<f32>, 3>(swatch(7u), swatch(2u), swatch(3u));
    let finish = u32(rune_param(1u));
    let cfg = vec4(rune_param(0u), f32(finish >> 16u)/100., f32((finish >> 8u) & 255u)/100., f32(finish & 255u)/100.);
    let title = rune_param(4u); // end of title, -1 for enlarged preview
    let row = title >= 0.;
    let column = rune_param(62u);
    let credit = rune_param(63u);
    let playing = smoothstep(0.,1.,rune_param(5u));
    // Rows use the text colour as their mask, enlarged previews use the panel.
    let light = select(step(.5,base.r),1.-step(.5,base.r),row);
    let mist = mode == 7u;
    let tide = mode == 8u;
    let size = u_rune.size;
    let p = uv*size;

    // Leave room for the title and time. The lower edge can reach
    // further beneath the text. No blur pass touches the text or artwork.
    let inset = select(0., min(size.x*.40, max(148., size.x*.27)), row);
    let start = inset * select(1., .32, tide || mist);
    let end = size.x - select(0., 52., row);
    let x = (p.x-start)/max(1., end-start);
    let fade = smoothstep(0., .13, min(x, 1.-x));
    let ramp = clamp(.10*size.x, 26., 76.);
    let title_fade = smoothstep(title+2., title+ramp, p.x);
    let credit_fade = smoothstep(column-ramp, column, p.x) *
        (1.-smoothstep(column+credit, column+credit+ramp, p.x));
    let clear = title_fade * select(1., 1.-credit_fade, credit > 0.);
    let scale = clamp(size.y/44., 1., 2.5);
    var ink = vec3(0.);
    var total = 0.;
    for (var i = 0u; i < 3u; i++) {
        let wave = strand(x,i);
        let y = select(.50 + wave, .77 + .55*wave + .048*(f32(i)-1.), tide);
        let slope = dpdx(y) / max(.000001, abs(dpdy(uv.y)));
        let d = (uv.y-y)*size.y*inverseSqrt(1.+slope*slope);
        // Analytic soft edges stay inside the rounded row mask even when
        // the blur radius exceeds the distance between two strands.
        let width = (.76 + 5.3*cfg.y)*scale;
        let r = d / width;
        let core = exp2(-r*r);
        let halo = exp2(-abs(d)/(width + 3.*scale));
        var power = .75*core + .36*cfg.z*halo;
        if mist {
            let bloom = exp2(-.37*r*r);
            power = (.29*core + .30*bloom + .36*cfg.z*halo)*(.65 + 1.7*abs(wave));
        } else if tide {
            let depth = smoothstep(-width, width, d);
            power = .48*core + .27*cfg.z*halo + .23*depth;
        }
        ink += palette[i]*power;
        total += power;
    }
    let hue = (ink/max(.001,total) + .09*smoothstep(1.2, 2.4, total))*(1. - .51*light);
    let power = cfg.w*(.89 + .27*cfg.x);
    let alpha = fade*(1. - exp2(-1.9*total*power));
    if !row {
        return rune_from_srgb(vec4(mix(base.rgb, hue, alpha),base.a));
    }
    let ring = dots(p - vec2(22., size.y*.5), 1., playing);
    let behind = .12 + .88*smoothstep(.21, .46, abs(uv.y-.50));
    let safe = mix(behind, 1., clear);
    let opacity = alpha*safe*select(1., .7, mist)*playing;
    let tint = mix(palette[0],vec3(1.-light),.35);
    let wash = .04 + .09*exp2(-p.x/80.);
    let mask = min(1., base.a/.1);
    let color = mix(tint, hue, opacity/max(.001, opacity+wash));
    return rune_from_srgb(vec4(mix(color, vec3(1.-light), ring), mask*mix(wash+opacity,1.,ring)));
}

@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let uv = in.uv;
    let base = rune_sample_srgb(uv);
    let light = step(.5, base.r);
    let cfg = u_rune.params[14]; // response, travel seconds, separation, idle
    let mode = u32(u_rune.params[1].z);
    if mode == 9u { return cover_glow(uv, base); }
    if mode >= 6u {
        return strands(uv, base, mode);
    }
    let packed = u32(rune_param(60u));
    let density = f32(packed >> 16u)*.1;
    let glow_strength = f32((packed >> 8u) & 255u)*.01;
    let solo = packed & 255u; // 0 = full mix
    let cycles = rune_param(63u);
    let palette = array<vec3<f32>, 5>(swatch(7u), swatch(7u), swatch(61u), swatch(62u), swatch(62u));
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
        if solo != 0u && i+1u != solo { continue; }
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
        let offset = select(direction * cycles, 0., standing);
        let phase = 6.283185 * (density * path - offset) * (1. + .3*f) + 2.4*f;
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
        let power = (line + glow_strength*glow*smoothstep(0.,145.,u_rune.size.y)) * weight * (.67 + .78*kick);
        ink += palette[i] * power;
        total += power;
    }
    let hue = ink/max(.001,total) * (1. - .42*light);
    return rune_from_srgb(vec4(mix(base.rgb, hue, fade*min(1.,total)), base.a));
}
