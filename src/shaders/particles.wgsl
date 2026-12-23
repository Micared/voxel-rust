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

// What a drop of water has around it: the sky, and the darker ground.
fn around_drop(direction: vec3<f32>) -> vec3<f32> {
    let ground = frame.ambient * vec3<f32>(0.46, 0.49, 0.48) + frame.light_color * 0.05;
    let above = normalize(vec3<f32>(direction.x, max(direction.y, 0.0) + 0.001, direction.z));
    return mix(ground, clear_sky(above) * 1.3, smoothstep(-0.12, 0.06, direction.y));
}

// A drop is a tiny lens. Light bends on its way in and again on its way out, so the world inside
// is upside down, with the sky at the bottom. `up` is the direction of its long side.
fn water_drop(offset: vec2<f32>, up: vec3<f32>, position: vec3<f32>) -> vec3<f32> {
    let toward = normalize(frame.camera_position - position);
    let side = normalize(cross(up, toward));
    let z = sqrt(max(1.0 - dot(offset, offset), 0.0));
    let normal = normalize(side * offset.x + cross(toward, side) * offset.y + toward * z);
    let inside = refract(-toward, normal, 1.0 / 1.33);
    let far_side = normal - 2.0 * dot(normal, inside) * inside;
    let out = refract(inside, -far_side, 1.33);
    let mirrored = reflect(-toward, normal);
    let shine = 0.02 + 0.98 * pow(1.0 - z, 5.0);
    let glint = pow(max(dot(mirrored, frame.light_direction), 0.0), 90.0) * (1.0 - frame.cloudiness);
    return mix(around_drop(out), around_drop(mirrored), shine) + frame.light_color * glint * 3.0;
}

@fragment
fn fs_particle(in: Particle) -> @location(0) vec4<f32> {
    // Water is marked by a glow that nothing else has, and its colour is really a direction.
    if in.glow > 1.5 {
        let size = length(in.offset);
        if size > 1.0 {
            discard;
        }
        let water = add_fog(water_drop(in.offset, in.color, in.position), in.position, 1.0);
        return vec4<f32>(water, in.alpha * (1.0 - smoothstep(0.75, 1.0, size)));
    }
    let lit = add_fog(in.color * (frame.ambient * 1.5 + frame.light_color * 0.3), in.position, 1.0);
    let shining = in.color * 12.0 / exposure();
    // Round things have no hard edge.
    let edge = 1.0 - smoothstep(0.25, 1.0, length(in.offset));
    return vec4<f32>(mix(lit, shining, in.glow), in.alpha * edge);
}