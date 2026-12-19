// The three ranked RGB colours are exact 24-bit integers in float slots.
// The same palette is used for preview rows and the actual playing track.
fn swatch(index: u32) -> vec3<f32> {
    let c = u32(rune_param(index));
    return vec3<f32>(f32(c >> 16u), f32((c >> 8u) & 255u), f32(c & 255u))/255.;
}

// Keep the circling highlight during loading. As audio starts, successive
// groups of six dots leave the centre and dissolve at the outer edge.
fn dots(p: vec2<f32>, speed: f32, playing: f32) -> f32 {
    let r = length(p);
    if r > 14. || r < .01 { return 0.; }
    let direction = atan2(p.y,p.x);
    let t = u_rune.time * speed;
    var ring = 0.;
    if playing < 1. && r > 5. && r < 11. {
        let step = 6.2831853/12.;
        let i = round(direction/step);
        let angle = i*step;
        let phase = fract(t*.82 - i/12.);
        let head = smoothstep(0., .09, phase)*exp2(-4.*max(0., phase-.09));
        let dist = distance(p, (8.+2.*playing)*vec2(cos(angle),sin(angle)));
        ring = (1. - smoothstep(.62 + head*.70, 1.58 + head*.70, dist))*(.29 + .71*head);
    }
    var outward = 0.;
    if playing > 0. {
        let step = 6.2831853/6.;
        for (var i = 0; i < 2; i++) {
            let age = fract(t*.83 + .5*f32(i));
            let offset = .5*step*f32(i);
            let angle = round((direction-offset)/step)*step + offset;
            let dist = distance(p, (1.+11.5*age)*vec2(cos(angle),sin(angle)));
            let fade = smoothstep(0.,.20,age)*(1.-smoothstep(.59,1.,age));
            let size = .66 + .92*sin(3.141593*age);
            outward = max(outward, fade*(1.-smoothstep(size-.5,size+.5,dist)));
        }
    }
    return mix(ring, outward, playing);
}

fn pool(uv: vec2<f32>, angle: f32, spread: f32, pulse: f32) -> f32 {
    let center = vec2(.5) + vec2(.42,.48)*vec2(cos(angle),sin(angle));
    let radius = vec2(.28,1.02)*spread*(.93+.25*pulse);
    let d = (uv-center)/radius;
    return exp2(-dot(d,d))*(.35+.60*pulse);
}

fn cover_glow(uv: vec2<f32>, base: vec4<f32>) -> vec4<f32> {
    let light = rune_param(5u);
    let row = rune_param(4u) > .5;
    let settings = u_rune.params[3]; // spread, drift speed, dot speed
    let playing = smoothstep(0.,1.,rune_param(16u));
    let fill = rune_param(17u);
    let pulse = min(vec3(1.), u_rune.params[2].xyz*rune_param(0u))*playing;
    let t = u_rune.time*settings.y;
    // One slow orbit per 26 seconds. Warp the overlap gently, independently
    // of the music, so even a quiet passage keeps moving.
    let angle = 3.65 + t*.24;
    let pos = uv + vec2(.045*sin(uv.y*3.1 + t*.61 + uv.x*5.),
                        .19*sin(uv.x*9. - t*.76) + .10*cos(uv.x*5.+t*.43));
    let w = vec3(pool(pos,angle,settings.x,pulse.x),
                 pool(pos,angle+2.0943951,settings.x,pulse.y),
                 pool(pos,angle+4.1887902,settings.x,pulse.z));
    let first = swatch(7u);
    let blend = w*w + .08*w;
    let color = (first*blend.x + swatch(2u)*blend.y + swatch(3u)*blend.z)
        / max(.00001, blend.x+blend.y+blend.z);
    // A dim moving wash is visible immediately. A stronger layer follows
    // measured progress, with a feathered leading edge and no time estimate.
    let edge = mix(-.045,1.045,fill);
    let revealed = 1.-(1.-playing)*smoothstep(edge-.045,edge+.045,uv.x);
    let strength = rune_param(1u)*(.105+.58*length(w))*mix(.48,1.,revealed);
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
    let p = (uv* u_rune.size) - vec2(22.,u_rune.size.y*.5);
    let ring = select(0.,dots(p,settings.z,playing),row);
    let foreground = mix(first,vec3(1.-light),.76);
    let mask = select(base.a,min(1.,base.a/.1),row);
    return rune_from_srgb(vec4(mix(bg,foreground,ring),mask*mix(.89,1.,ring)));
}
