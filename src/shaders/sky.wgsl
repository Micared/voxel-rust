// The clouds, already drawn at half size.
@group(1) @binding(0) var clouds: texture_2d<f32>;
@group(1) @binding(1) var cloud_sampler: sampler;

// Draws whatever sky isn't covered by blocks.
@fragment
fn fs_sky(in: Fullscreen) -> @location(0) vec4<f32> {
    let direction = normalize(world_position(in.uv, 1.0) - frame.camera_position);
    var color = clear_sky(direction);

    let murk = sky_murk(direction);
    let clear = pow(1.0 - frame.cloudiness, 2.0) * exp(-murk.x - murk.y) * (1.0 - storm_bank(direction));
    let night = smoothstep(0.05, -0.2, frame.sun_direction.y) * clear;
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

    let sun = smoothstep(0.9993, 0.9996, dot(direction, frame.sun_direction)) * clear;
    color += vec3<f32>(1.0, 0.8, 0.5) * sun * 45.0 * smoothstep(-0.05, 0.02, direction.y);
    let moon = smoothstep(0.9994, 0.9997, dot(direction, -frame.sun_direction)) * clear;
    color += vec3<f32>(0.75, 0.83, 1.0) * moon * 2.2 * smoothstep(-0.02, 0.05, direction.y);

    // Raindrops bend sunlight back at about 42 degrees, red on the outside. It takes
    // fresh rain, and a sun that's out but low.
    let angle = degrees(acos(clamp(dot(direction, -frame.sun_direction), -1.0, 1.0)));
    let band = (angle - 40.0) / 2.4;
    if band > 0.0 && band < 1.0 {
        let hues = clamp(vec3<f32>(
            1.0 - abs(band - 0.85) * 3.2,
            1.0 - abs(band - 0.5) * 3.2,
            1.0 - abs(band - 0.18) * 3.2,
        ), vec3<f32>(0.0), vec3<f32>(1.0));
        let strength = smoothstep(0.35, 0.9, frame.wetness) * clear
            * smoothstep(0.0, 0.12, frame.sun_direction.y) * smoothstep(-0.02, 0.06, direction.y);
        color += hues * strength * 0.4;
    }

    let cloud = textureSampleLevel(clouds, cloud_sampler, in.uv, 0.0);
    return vec4<f32>(color * cloud.a + cloud.rgb, 1.0);
}
