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
    let night = max(smoothstep(0.05, -0.2, frame.sun_direction.y), 0.8 * (1.0 - air_left())) * clear;
    if night > 0.0 && direction.y > 0.0 {
        // Each star sits somewhere inside its own cell of the sky.
        let sky_position = direction.xz / (1.0 + direction.y) * 130.0;
        let cell = floor(sky_position);
        let star = vec2<f32>(hash(cell), hash(cell + 71.3)) * 0.8 + 0.1;
        let brightness = pow(hash(cell + 13.7), 18.0);
        let twinkle = 0.75 + 0.25 * sin(frame.time * 3.0 + hash(cell) * 40.0);
        let point = smoothstep(0.12, 0.0, distance(fract(sky_position), star));
        color += point * brightness * twinkle * night * smoothstep(0.0, 0.25, direction.y) * 1.6;
        // The rest of the galaxy, seen from the inside.
        let turn = frame.heavens.x * 6.28;
        let pole = normalize(vec3<f32>(cos(turn + 0.9), 0.42, sin(turn + 0.9)));
        let off = dot(direction, pole);
        let clumps = fractal_noise(sky_position * 0.055 + frame.heavens.z);
        let band = exp(-pow(off / 0.2, 2.0)) * smoothstep(0.22, 0.75, clumps);
        let tint = vec3<f32>(0.62 + 0.3 * cos(turn), 0.62 + 0.2 * cos(turn - 2.1), 0.8 + 0.2 * cos(turn + 2.1));
        color += tint * band * night * smoothstep(0.0, 0.2, direction.y) * 0.085;
    }

    // It swells to many times its size, and its light gets dimmer and redder.
    let rim = mix(1.0 - 0.0007 * frame.sunlight.w * frame.sunlight.w, 0.93, frame.star);
    let sun = smoothstep(rim, rim + mix(0.0003, 0.006, frame.star), dot(direction, frame.sun_direction)) * clear * (1.0 - frame.day_blur);
    let sun_color = mix(vec3<f32>(1.0, 0.8, 0.5) * 45.0, vec3<f32>(3.2, 0.75, 0.16), sqrt(frame.star));
    color += sun_color * frame.sunlight.rgb * sun * smoothstep(-0.05, 0.02, direction.y);
    for (var i = 0; i < i32(frame.heavens.y + 0.5); i++) {
        // The others trail behind the first one, and look larger.
        let place = normalize(-frame.sun_direction + f32(i) * vec3<f32>(0.42, 0.16, -0.55));
        let edge = 0.9994 - 0.0004 * f32(i);
        let moon = smoothstep(edge, edge + 0.0003, dot(direction, place)) * clear * (1.0 - frame.day_blur);
        let shade = mix(vec3<f32>(0.75, 0.83, 1.0), vec3<f32>(0.85, 0.62, 0.45), f32(i) * 0.5);
        color += shade * moon * (2.2 - 0.6 * f32(i)) * smoothstep(-0.02, 0.05, direction.y);
    }

    // When days race by, the sun is everywhere on its path at once.
    let off_path = dot(direction, vec3<f32>(0.0, -0.4907, 0.8713));
    let wide = 1.0 + 24.0 * frame.star;
    let arc = exp(-pow(off_path / (0.012 * wide), 2.0)) + 0.14 * exp(-pow(off_path / (0.08 * (1.0 + 2.0 * frame.star)), 2.0));
    let low = mix(vec3<f32>(1.0, 0.5, 0.2), vec3<f32>(1.0, 0.88, 0.66), smoothstep(0.0, 0.4, direction.y));
    color += low * mix(vec3<f32>(1.0), vec3<f32>(0.9, 0.3, 0.1), frame.star) * frame.sunlight.rgb * arc * 2.4 * frame.day_blur * clear * smoothstep(-0.03, 0.04, direction.y);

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
