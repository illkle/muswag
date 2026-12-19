// params[0] = four low bands, params[1] = treble, history phase, style, light theme.
// The newest 50 ms sample is at the left. Interpolate between samples as
// they travel right, independently of mpv's playback clock and seeks.
fn past(index: u32) -> vec4<f32> {
    let v = u32(rune_param(8u + min(47u, index)));
    let low = f32(v & 31u);
    let mid = f32((v >> 5u) & 31u);
    let voice = f32((v >> 10u) & 31u);
    let edge = f32((v >> 15u) & 31u);
    let air = f32(v >> 20u);
    return vec4(low, mid, voice, edge) / 31.0 + vec4(0.,0.,0.,air / 15.);
}
fn history(x: f32) -> vec4<f32> {
    let age = 47. * x - u_rune.params[1].y;
    if age < 0. {
        let now = u_rune.params[0] + vec4(0.,0.,0.,u_rune.params[1].x);
        return mix(past(0u), now, -age);
    }
    let i = u32(age);
    return mix(past(i), past(i+1u), fract(age));
}
fn stroke(d: f32) -> f32 {
    return 0.78 * (1. - smoothstep(0.25, 1.15, abs(d))) + 0.32 * exp2(-abs(d)*0.46);
}
fn seed(p: vec2<f32>) -> f32 {
    return fract(52.982 * fract(dot(p,vec2(0.06711056, 0.00583715))));
}

// Drift lab. Keep all five bands separate, including the two treble bands.
// A quadratic spline smooths the 50 ms samples as they cross the preview.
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
fn drift(uv: vec2<f32>, style: u32, base: vec3<f32>, light: f32) -> vec3<f32> {
    // Slots 0–7 are shared with the gallery and 8–55 contain the history.
    let cfg = u_rune.params[14]; // response, travel seconds, separation, idle
    let shape = u_rune.params[15]; // density, glow, isolated band (-1 = all), cycles
    let mode = style & 15u;
    let green = (style & 16u) != 0u;
    let palette = array<vec3<f32>, 5>(
        vec3(.69,.96,.30), vec3(.16,.92,.68), vec3(.26,.79,1.),
        vec3(.675,.565,1.), vec3(1.,.475,.70)
    );
    let x = uv.x;
    let mirror = mode == 10u;
    let travel = select(x, abs(2.*x - 1.), mirror);
    let age = travel * cfg.y * 20. - u_rune.params[1].y;
    let fade = smoothstep(0., .045, min(x, 1.-x));
    let taper = .46 + .54*sin(3.141593*x);
    var ink = vec3(0.);
    var total = 0.;
    for (var i = 0u; i < 5u; i++) {
        let f = f32(i);
        if shape.z >= 0. && f != shape.z { continue; }
        let level = envelope(age,i);
        var signal = level;
        var weight = 1.;
        var path = travel;
        if mirror {
            // Round the point where the two halves meet.
            path = sqrt(travel*travel + .003);
        } else if mode == 9u {
            // Emphasize new attacks over sustained notes.
            let onset = max(0., level - envelope(age + 2.5, i));
            signal = .18*level + 1.8*onset;
        } else if mode == 11u {
            // Overlapping regions from bass on the left to air on the right.
            let dx = x - (.10 + .20*f);
            weight = exp2(-57.*dx*dx);
        }
        let phase = 6.283185 * (shape.x * path - shape.w) * (1. + .3*f) + 2.4*f;
        let carrier = .78*sin(phase) + .22*sin(phase*2. + f);
        let spread = cfg.z * select(1., weight, mode == 11u);
        let center = (.36 - .18*f)*spread;
        let amplitude = (.30*cfg.w + .36*cfg.x*signal) * (1. - .76*spread);
        let wave = center + (.48 - abs(center))*tanh(amplitude*carrier*taper*weight/(.48-abs(center)));
        let dist = abs(uv.y - .5 - wave)*u_rune.size.y;
        // Measure the stroke perpendicular to the curve to keep steep attacks legible.
        let slope = dpdx(wave) / max(.000001, abs(dpdy(uv.y)));
        let line = 1. - smoothstep(.3, 1.4, dist*inverseSqrt(1.+slope*slope));
        let glow = .52*exp2(-.42*dist) + .15*exp2(-.09*dist);
        let power = (line + shape.y*glow*smoothstep(0.,145.,u_rune.size.y)) * weight * (.67 + .6*signal*cfg.x);
        let jade = mix(vec3(.63,.95,.18), vec3(.12,.86,.54), f*.25);
        ink += select(palette[i], jade, green) * power;
        total += power;
    }
    let hue = ink/max(.001,total) * (1. - .42*light);
    return mix(base, hue, fade*min(1.,total));
}

@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let uv = in.uv;
    let size = u_rune.size;
    let p = (uv - vec2(.5))*size;
    let base = rune_sample_srgb(uv);
    let t = u_rune.time;
    let x = uv.x;
    let y = uv.y - .5;
    let bands = u_rune.params[0];
    let bass = bands.x;
    let mid = (bands.y + bands.z) * .5;
    let hi = (bands.w + u_rune.params[1].x) * .5;
    let energy = bass*.45 + mid*.35 + hi*.2;
    let mode = u32(u_rune.params[1].z);
    let light = u_rune.params[1].w;
    if mode >= 8u {
        return rune_from_srgb(vec4(drift(uv, mode, base.rgb, light), base.a));
    }
    let fade = smoothstep(0., .045, min(x,1.-x));
    let bell = sin(3.141593*x);
    var ink = vec3(.62,.95,.18);
    var strength = 0.;
    switch mode {
        case 0u: {
            // Drift: the three oscillators keep their phase through silence.
            let a = sin(14.*x - t*1.7);
            let b = sin(22.*x + t + .8);
            let c = sin(9.*x - t + 2.);
            let waves = (vec3(a,b,c)+.33*vec3(b,c,a)) * (.08 + .23*vec3(bass,mid,hi)) * bell;
            let d = (vec3(y) - waves)*size.y;
            ink = mix(vec3(.12,.86,.54),ink,.5+.5*a);
            strength = stroke(d.x) + .75*stroke(d.y) + .52*stroke(d.z);
        }
        case 1u: {
            // Echo: paired crests trace an amplitude envelope from left to right.
            let h = history(x);
            let amp = .034 + .031*sin(28.*x-2.*t) + dot(h,vec4(.19,.10,.08,.04));
            let d = (abs(y) - amp)*size.y;
            ink = mix(vec3(.13,.96,.8),vec3(.18,.48,1.),x);
            strength = stroke(d) + .44*(1.-smoothstep(-2.,0.,d)) + .15*stroke(p.y);
        }
        case 2u: {
            // Prism: interpolate the five bands across evenly spaced columns.
            let count = max(12.,floor(size.x/6.));
            let u = (floor(x*count)+.5)/count;
            let k = min(3u,u32(4.*u));
            let value = mix(rune_param(k),rune_param(k+1u),4.*u-f32(k));
            let height = .055 + .035*sin(16.*u+t) + value*(.26+.18*seed(vec2(floor(x*count),1.)));
            let dx = abs(fract(x*count)-.5)*size.x/count;
            let d = length(vec2(dx,max(0.,abs(p.y)-height*size.y+1.65)));
            ink = mix(vec3(.54,.42,1.),vec3(1.,.32,.68),u);
            strength = 1.-smoothstep(1.05,2.1,d) + .18*exp2(-abs(y)*5.);
        }
        case 3u: {
            // Orbit: concentric rings react to different bands.
            let q = p/size.y;
            let r = length(q);
            let angle = atan2(q.y,q.x+.00001);
            let radius = .28 + .095*bass;
            let a = radius + (.026+.046*mid)*sin(5.*angle+t*2.);
            let b = radius*.76 + .034*cos(3.*angle-t*2.7);
            let ticks = smoothstep(.5,.95,sin(44.*angle+t));
            let orbit = stroke((r-a)*size.y) + .8*stroke((r-b)*size.y)
                      + ticks*stroke((r-.41-.04*hi)*size.y);
            let path = (.04+.11*energy)*sin(46.*x-2.*t)*cos(13.*x+t);
            ink = mix(vec3(1.,.43,.17),vec3(1.,.84,.33),.5+.5*sin(angle+t));
            strength = orbit + .64*stroke((y-path)*size.y)*smoothstep(.42,.8,abs(q.x));
        }
        case 4u: {
            // Ripple: read the bass history by distance from the impact point.
            let r = length(vec2(p.x/size.x,y*.42));
            let h = history(1.88*r);
            let ring = sin(83.*r - 3.*t);
            let ridge = 1.-smoothstep(.03,.38,1.-ring);
            ink = mix(vec3(.42,.42,1.),vec3(.13,.9,1.),smoothstep(0.,.75,h.x));
            strength = (.17+.78*h.x)*(.32+.68*ridge) + .58*exp2(-r*22.) + .42*h.y;
        }
        case 5u: {
            // Aurora: overlapping, vertically fading sheets of light.
            let a = sin(10.*x+1.2*t) + .46*cos(23.*x-t);
            let b = cos(13.*x-t) + .33*sin(28.*x+t);
            let curtain = .84+.16*sin(212.*x+3.*a+t);
            let d = y-.12-(.074+.15*mid)*a;
            let e = y-.16-(.054+.11*hi)*b;
            let first = exp2(-abs(d)*select(31.,5.,d<0.));
            let second = exp2(-abs(e)*select(30.,6.,e<0.));
            ink = mix(vec3(.43,.32,1.),vec3(.08,.98,.79),first/(first+second+.001));
            strength = (first+second)*(.46+.36*energy)*curtain;
        }
        case 6u: {
            // Five lanes of cells. Treble at the top, bass at the bottom.
            let cell = vec2(x*47.-u_rune.params[1].y,uv.y*5.);
            let ix = u32(clamp(floor(cell.x),0.,47.));
            let band = u32(clamp(4.-floor(cell.y),0.,4.));
            let packed = u32(rune_param(8u+ix));
            let v = f32((packed>>(5u*band)) & 31u)/select(31.,15.,band==4u);
            let delta = abs(fract(cell)-.5);
            let mask = 1.-smoothstep(.33,.47,max(delta.x,delta.y));
            ink = mix(vec3(.83,.19,.53),vec3(1.,.82,.33),smoothstep(.18,.82,v));
            let idle = .09 + .065 * sin(13.*x + uv.y*3. - 2.*t);
            strength = (idle+.9*v)*mask+.17*v;
        }
        default: {
            // Sparks: independently moving layers with different particle speeds.
            for (var i=0u;i<3u;i++) {
                let f = f32(i);
                let speed = .38 + .29*f;
                let uv2 = vec2(p.x/(10.+f*4.)-t*speed,0.);
                let n = floor(uv2.x);
                let rnd = seed(vec2(n,43.*f));
                let drift = sin(9.*rnd + 8.*x + t*speed);
                let dy = (.08+.31*energy)*drift*(.35+.65*rnd);
                let dist = length(vec2((fract(uv2.x)-.5)*(10.+f*4.),(y-dy)*size.y));
                let intensity = .72+.32*f+.65*hi;
                strength += intensity*exp2(-dist*(1.9-.53*f))*(.66+.34*sin(t*3.+rnd*17.));
            }
            ink = mix(vec3(1.,.37,.43),vec3(1.,.82,.58),.5+.5*sin(9.*x-t));
            strength += .12*exp2(-abs(y)*7.);
        }
    }
    let hue = ink * (1.-.4*light);
    let color = mix(base.rgb,hue,clamp(fade*(.04+strength),0.,1.));
    return rune_from_srgb(vec4(color,base.a));
}
