// The three ranked RGB colours are exact 24-bit integers in float slots.
fn swatch(index: u32) -> vec3<f32> {
    let c = u32(rune_param(index));
    return vec3<f32>(f32(c >> 16u), f32((c >> 8u) & 255u), f32(c & 255u))/255.;
}

fn mark(p: vec2<f32>, center: vec2<f32>, size: f32, opacity: f32, pause: f32) -> f32 {
    let delta = abs(p-center);
    // Close the gaps gently as the dots touch.
    let dist = length(vec2(delta.x, max(0., delta.y - 1.1*pause*pause)));
    let radius = mix(size, 1.64, pause);
    return (1.-smoothstep(radius-.5,radius+.5,dist))*mix(opacity,1.,pause);
}

fn dots(p: vec2<f32>, t: f32, motion: f32, playing: f32, pause: f32) -> f32 {
    if dot(p,p) > 196. { return 0.; }
    var spinner = 0.;
    var outward = 0.;
    // Two groups of six, half a cycle and 30 degrees apart.
    for (var group = 0u; group < 2u; group++) {
        let age = fract(t*.83 + .5*f32(group));
        let radius = mix(8., 1.+11.5*age, motion);
        let fade = smoothstep(0.,.20,age)*(1.-smoothstep(.59,1.,age));
        let size = .66 + .92*sin(3.141593*age);
        for (var i = 0u; i < 6u; i++) {
            let spoke = 2u*i + group;
            let turn = f32(spoke)/12.;
            let angle = turn*6.2831853;
            let dir = vec2(cos(angle),sin(angle));
            // Count clockwise from the top to line up six dots per bar.
            let slot = (spoke + 3u) % 12u;
            let row = f32(min(slot, 11u-slot)) - 2.5;
            let bar = vec2(select(-3.2, 3.2, slot < 6u), row*2.52);
            let center = mix(radius*dir, bar, pause);
            outward = max(outward, mark(p,center,mix(1.37,size,motion),mix(1.,fade,motion),pause));
            if playing < 1. {
                let phase = fract(t*.82 - turn);
                let head = smoothstep(0., .09, phase)*exp2(-4.*max(0., phase-.09));
                let pos = mix((8.+2.*playing)*dir,bar,pause);
                spinner = max(spinner, mark(p,pos,1.10+head*.70,.29+.71*head,pause));
            }
        }
    }
    return mix(spinner,outward,playing);
}

fn pool(uv: vec2<f32>, angle: f32, pulse: f32) -> f32 {
    let center = vec2(.5) + vec2(.42,.48)*vec2(cos(angle),sin(angle));
    let radius = vec2(.28,1.02)*(.93+.25*pulse);
    let d = (uv-center)/radius;
    return exp2(-dot(d,d))*(.35+.60*pulse);
}

@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let uv = in.uv;
    let base = rune_sample_srgb(uv);
    let light = rune_param(3u);
    let signal = u_rune.params[1];
    let state = u_rune.params[2];
    let t = state.x;
    let fill = state.y;
    let playing = smoothstep(0.,1.,state.z);
    let pause = state.w;
    let pulse = signal.xyz*playing*(1.-pause);
    // One slow orbit per 26 seconds. Warp the overlap gently, independently
    // of the music, so even a quiet passage keeps moving.
    let angle = 3.65 + t*.24;
    let pos = uv + vec2(.045*sin(uv.y*3.1 + t*.61 + uv.x*5.),
                        .19*sin(uv.x*9. - t*.76) + .10*cos(uv.x*5.+t*.43));
    let w = vec3(pool(pos,angle,pulse.x),
                 pool(pos,angle+2.0943951,pulse.y),
                 pool(pos,angle+4.1887902,pulse.z));
    let first = swatch(0u);
    let blend = w*w + .08*w;
    let blended = (first*blend.x + swatch(1u)*blend.y + swatch(2u)*blend.z)
        / max(.00001, blend.x+blend.y+blend.z);
    // A blend of gold and cyan can turn green even after filtering the swatches.
    let color = vec3(blended.r, min(blended.g, max(blended.r, blended.b)), blended.b);
    // The feathered fill is independent of the spinner and sound onset.
    let edge = mix(-.045,1.045,fill);
    let revealed = 1.-smoothstep(edge-.045,edge+.045,uv.x);
    let strength = .90*(.105+.58*length(w))*mix(.48,1.,revealed)*mix(1.,.53,pause);
    let ink = vec3(light);
    let tone = mix(vec3(.045+.93*light), color, min(.90,strength));
    // Bound the entire gradient, including overlapping peaks.
    let linear = rune_srgb_to_linear(tone);
    let luminance = dot(linear,vec3(.2126,.7152,.0722));
    let contrast = abs(luminance-light);
    let limit = mix(.10,.40,light);
    let over = max(0., contrast/limit - .65);
    let adjust = (over*over) / ((over+.35)*(over+.65));
    let bg = rune_linear_to_srgb(mix(linear,ink,adjust));
    let p = (uv*u_rune.size) - vec2(22.,u_rune.size.y*.5);
    let ring = dots(p,t,signal.w,playing,pause);
    let foreground = mix(first,vec3(1.-light),.76);
    let mask = min(1.,base.a/.1);
    return rune_from_srgb(vec4(mix(bg,foreground,ring),mask*mix(.89,1.,ring)));
}
