struct BlockVertex {
    @builtin(position) clip: vec4<f32>,
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) @interpolate(flat) layer: u32,
    @location(4) openness: f32,
}

@vertex
fn vs_block(
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) texture: u32,
    @location(4) openness: f32,
) -> BlockVertex {
    var out: BlockVertex;
    out.position = sway(position, texture, frame.time);
    out.clip = frame.view_projection * vec4<f32>(out.position, 1.0);
    out.normal = normal;
    out.uv = uv;
    out.layer = texture & 255u;
    out.openness = openness;
    return out;
}

@fragment
fn fs_block(in: BlockVertex) -> @location(0) vec4<f32> {
    let albedo = textureSample(block_textures, block_sampler, in.uv, in.layer).rgb;
    var facing = max(dot(in.normal, frame.light_direction), 0.0);
    if facing > 0.0 {
        facing *= surface_shadow(in.position, in.normal);
    }
    let direct = frame.light_color * facing;
    let from_sky = frame.ambient * (0.7 + 0.3 * in.normal.y);
    // A little sunlight comes back up off the ground.
    let bounced = frame.light_color * 0.07 * (0.6 - 0.4 * in.normal.y);
    let light = direct * (0.5 + 0.5 * in.openness) + (from_sky + bounced) * in.openness;
    return vec4<f32>(add_fog(albedo * light, in.position), 1.0);
}

// Draws whatever sky isn't covered by blocks.
@fragment
fn fs_sky(in: Fullscreen) -> @location(0) vec4<f32> {
    let direction = normalize(world_position(in.uv, 1.0) - frame.camera_position);
    var color = clear_sky(direction);

    let night = smoothstep(0.05, -0.2, frame.sun_direction.y);
    if night > 0.0 && direction.y > 0.0 {
        // Each star sits somewhere inside its own cell of the sky.
        let sky_position = direction.xz / (1.0 + direction.y) * 130.0;
        let cell = floor(sky_position);
        let star = vec2<f32>(hash(cell), hash(cell + 71.3)) * 0.8 + 0.1;
        let brightness = pow(hash(cell + 13.7), 18.0);
        let twinkle = 0.75 + 0.25 * sin(frame.time * 3.0 + hash(cell) * 40.0);
        let point = smoothstep(0.12, 0.0, distance(fract(sky_position), star));
        color += point * brightness * twinkle * night * smoothstep(0.0, 0.25, direction.y) * 1.6;
    }

    let sun = smoothstep(0.9993, 0.9996, dot(direction, frame.sun_direction));
    color += vec3<f32>(1.0, 0.8, 0.5) * sun * 45.0 * smoothstep(-0.05, 0.02, direction.y);
    let moon = smoothstep(0.9994, 0.9997, dot(direction, -frame.sun_direction));
    color += vec3<f32>(0.75, 0.83, 1.0) * moon * 2.2 * smoothstep(-0.02, 0.05, direction.y);

    return vec4<f32>(add_clouds(direction, color), 1.0);
}
