const CLOUD_HEIGHT: f32 = 260.0;

// Colour of clear sky, without the sun itself.
fn clear_sky(direction: vec3<f32>) -> vec3<f32> {
    let sun_height = frame.sun_direction.y;
    let day = smoothstep(-0.18, 0.2, sun_height);
    let up = max(direction.y, 0.0);
    let toward_sun = max(dot(direction, frame.sun_direction), 0.0);

    let zenith = mix(vec3<f32>(0.002, 0.004, 0.012), vec3<f32>(0.09, 0.3, 0.95), day);
    let horizon = mix(vec3<f32>(0.007, 0.012, 0.028), vec3<f32>(0.72, 1.05, 1.5), day);
    var color = mix(horizon, zenith, pow(up, 0.5));

    // Sunrise and sunset glow, strongest near the horizon on the sun's side.
    let dusk = exp(-pow(sun_height * 5.0, 2.0));
    let glow = dusk * pow(1.0 - up, 2.5) * (0.3 + 0.7 * pow(toward_sun, 2.0));
    color = mix(color, vec3<f32>(1.7, 0.5, 0.12), glow * 0.92);
    // Haze lit up around the sun.
    let haze = smoothstep(-0.12, 0.1, sun_height) * pow(toward_sun, 14.0);
    let haze_color = mix(vec3<f32>(1.0, 0.45, 0.14), vec3<f32>(1.0, 0.86, 0.66),
        smoothstep(0.05, 0.45, sun_height));
    return color + haze_color * haze * 0.6;
}

fn add_clouds(direction: vec3<f32>, sky: vec3<f32>) -> vec3<f32> {
    if direction.y < 0.02 || frame.camera_position.y > CLOUD_HEIGHT - 5.0 {
        return sky;
    }
    let distance = (CLOUD_HEIGHT - frame.camera_position.y) / direction.y;
    let p = (frame.camera_position.xz + direction.xz * distance) * 0.0042
        + vec2<f32>(frame.time * 0.004, 0.0);
    let thickness = fractal_noise(p);
    let cover = smoothstep(0.47, 0.72, thickness);
    // Thinner cloud on the sun's side means more light gets in.
    let sunward = fractal_noise(p + frame.light_direction.xz * 0.18);
    let lit = clamp(0.55 + (thickness - sunward) * 2.8, 0.1, 1.0);
    let color = frame.ambient * 0.85 + frame.light_color * 0.3 * lit;
    return mix(sky, color, cover * 0.9 * smoothstep(0.02, 0.25, direction.y));
}

// Fades distant things into the sky, which also hides the edge of the world.
fn add_fog(color: vec3<f32>, position: vec3<f32>) -> vec3<f32> {
    // Under water, the last step adds murk instead.
    if frame.underwater > 0.5 {
        return color;
    }
    let offset = position - frame.camera_position;
    let distance = length(offset.xz);
    let end = frame.view_distance;
    let haze = 1.0 - exp(-length(offset) * 0.0009);
    let far = 1.0 - exp(-pow(distance / (end * 0.72), 3.0));
    let edge = smoothstep(end * 0.8, end * 0.97, distance);
    let direction = normalize(vec3<f32>(offset.x, max(offset.y, 0.0) + 0.001, offset.z));
    return mix(color, clear_sky(direction), max(max(haze, far), edge));
}

// How much sunlight reaches one point in a shadow map.
fn sample_shadow(cascade: i32, uv: vec2<f32>, depth: f32) -> f32 {
    return textureSampleCompareLevel(shadow_maps, shadow_sampler, uv, cascade, depth);
}

// How much sunlight reaches a surface, from 0 to 1, with soft edges.
fn surface_shadow(position: vec3<f32>, normal: vec3<f32>) -> f32 {
    for (var i = 0; i < 3; i++) {
        // Sampling slightly off the surface stops it from shadowing itself.
        let start = position + normal * (frame.cascade_texels[i] * 1.6 + 0.01);
        let p = (frame.cascades[i] * vec4<f32>(start, 1.0)).xyz;
        if all(abs(p.xy) < vec2<f32>(0.98)) && p.z < 1.0 {
            let uv = p.xy * vec2<f32>(0.5, -0.5) + 0.5;
            var total = 0.0;
            for (var y = -1; y <= 1; y++) {
                for (var x = -1; x <= 1; x++) {
                    let offset = vec2<f32>(f32(x), f32(y)) * 1.2 / 2048.0;
                    total += sample_shadow(i, uv + offset, p.z - 0.0002);
                }
            }
            return total / 9.0;
        }
    }
    return 1.0;
}

// The same for a point in mid-air, quicker and with hard edges.
fn air_shadow(position: vec3<f32>) -> f32 {
    for (var i = 0; i < 3; i++) {
        let p = (frame.cascades[i] * vec4<f32>(position, 1.0)).xyz;
        if all(abs(p.xy) < vec2<f32>(0.98)) && p.z < 1.0 {
            return sample_shadow(i, p.xy * vec2<f32>(0.5, -0.5) + 0.5, p.z);
        }
    }
    return 1.0;
}
