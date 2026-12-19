// The three ranked RGB colours are exact 24-bit integers in float slots.
// The same palette is used for preview rows and the actual playing track.
fn swatch(index: u32) -> vec3<f32> {
    let c = u32(rune_param(index));
    return vec3<f32>(f32(c >> 16u), f32((c >> 8u) & 255u), f32(c & 255u))/255.;
}

fn dots(p: vec2<f32>, speed: f32) -> f32 {
    let r = length(p);
    if r < 5. || r > 11. { return 0.; }
    // A soft highlight circulates over a fixed ring of twelve dots.
    let step = 6.2831853/12.;
    let i = round(atan2(p.y,p.x)/step);
    let angle = i*step;
    let phase = fract(u_rune.time*speed*.82 - i/12.);
    let head = smoothstep(0., .09, phase)*exp2(-4.*max(0., phase-.09));
    let dist = distance(p, 8.*vec2(cos(angle),sin(angle)));
    let dot = 1. - smoothstep(.62 + head*.70, 1.58 + head*.70, dist);
    return dot*(.29 + .71*head);
}

fn bloom(uv: vec2<f32>, center: vec2<f32>, radius: vec2<f32>) -> f32 {
    let d = (uv-center)/radius;
    return exp2(-dot(d,d));
}

fn cover_glow(uv: vec2<f32>, base: vec4<f32>) -> vec4<f32> {
    let light = rune_param(5u);
    let row = rune_param(4u) > .5;
    let settings = u_rune.params[3]; // spread, drift speed, spinner speed
    let pulse = min(vec3(1.), u_rune.params[2].xyz*rune_param(0u));
    let t = u_rune.time*settings.y;
    let radius = vec2(.25, .92)*settings.x;
    // Bass, mids and treble expand and brighten three overlapping pools.
    let left = bloom(uv,vec2(.13+.055*sin(.63*t), .12+.35*cos(.75*t)),radius*(.90+.32*pulse.x));
    let middle = bloom(uv,vec2(.50+.09*cos(.49*t), .94+.27*sin(.61*t)),radius*(.94+.34*pulse.y));
    let right = bloom(uv,vec2(.87+.07*sin(.55*t), .25+.40*sin(.71*t)),radius*(.93+.30*pulse.z));
    let w = vec3(left,middle,right)*(.25+.74*pulse);
    let first = swatch(7u);
    // Keep each hue distinct at the centre, with smooth transitions
    // wherever the pools overlap.
    let blend = w*w + .08*w;
    let color = (first*blend.x + swatch(2u)*blend.y + swatch(3u)*blend.z)
        / max(.00001, blend.x+blend.y+blend.z);
    let strength = rune_param(1u)*(.11+.64*length(w));
    let ink = vec3(light);
    let tone = mix(vec3(.045+.93*light), color, min(.90,strength));
    // Bound the entire gradient, including overlapping peaks. Text sits
    // above this layer, with no gaps cut out around individual labels.
    let linear = rune_srgb_to_linear(tone);
    let luminance = dot(linear,vec3(.2126,.7152,.0722));
    let contrast = abs(luminance-light);
    let limit = mix(.10,.40,light);
    let over = max(0., contrast/limit - .65);
    let adjust = (over*over) / ((over+.35)*(over+.65));
    let bg = rune_linear_to_srgb(mix(linear,ink,adjust));
    let p = (uv* u_rune.size) - vec2(22.,u_rune.size.y*.5);
    let ring = select(0.,dots(p,settings.z),row);
    let foreground = mix(first,vec3(1.-light),.76);
    let mask = select(base.a,min(1.,base.a/.1),row);
    return rune_from_srgb(vec4(mix(bg,foreground,ring),mask*mix(.89,1.,ring)));
}
