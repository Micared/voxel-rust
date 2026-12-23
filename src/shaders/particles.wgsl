// Rain, snow, lightning, smoke, ash and sparks.
struct Particle {
    @builtin(position) clip: vec4<f32>,
    @location(0) alpha: f32,
    @location(1) color: vec3<f32>,
    @location(2) glow: f32,
    @location(3) offset: vec2<f32>,
    @location(4) position: vec3<f32>,
}

@vertex
fn vs_particle(
    @location(0) position: vec3<f32>,
    @location(1) alpha: f32,
    @location(2) color: vec3<f32>,
    @location(3) glow: f32,
    @location(4) offset: vec2<f32>,
) -> Particle {
    var out: Particle;
    out.clip = frame.view_projection * vec4<f32>(position, 1.0);
    out.alpha = alpha;
    out.color = color;
    out.glow = glow;
    out.offset = offset;
    out.position = position;
    return out;
}

@fragment
fn fs_particle(in: Particle) -> @location(0) vec4<f32> {
    let lit = add_fog(in.color * (frame.ambient * 1.5 + frame.light_color * 0.3), in.position, 1.0);
    let shining = in.color * 12.0 / exposure();
    // Round things have no hard edge.
    let edge = 1.0 - smoothstep(0.25, 1.0, length(in.offset));
    return vec4<f32>(mix(lit, shining, in.glow), in.alpha * edge);
}