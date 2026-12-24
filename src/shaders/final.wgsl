@group(2) @binding(0) var bloom: texture_2d<f32>;
@group(2) @binding(1) var bloom_sampler: sampler;
// The share of the air in front of each pixel that's in the sun, at half size.
@group(2) @binding(2) var shafts: texture_2d<f32>;

const BLOOM_LEVELS: f32 = 6.0;

// Sunlight caught by the air between the camera and whatever is behind it. Shadows
// leave gaps, which show up as shafts of light.
fn light_shafts(direction: vec3<f32>, distance: f32, uv: vec2<f32>) -> vec3<f32> {
    let lit = textureSampleLevel(shafts, bloom_sampler, uv, 0.0).r * min(distance, SHAFT_DISTANCE);
    // Haze throws most light forwards, so shafts are brightest looking at the sun.
    let forward = dot(direction, frame.light_direction);
    let g = 0.72;
    let phase = (1.0 - g * g) / pow(1.0 + g * g - 2.0 * g * forward, 1.5) * 0.08 + 0.05;
    // Without air there's nothing for the light to catch on.
    let murk = max(air_left(), frame.underwater);
    return frame.light_color * lit * phase * murk * mix(0.0022, 0.012, frame.underwater);
}

// Squeezes bright light into what a screen can show, like film does (ACES curve).
fn tone_map(color: vec3<f32>) -> vec3<f32> {
    let mapped = color * (2.51 * color + 0.03) / (color * (2.43 * color + 0.59) + 0.14);
    return clamp(mapped, vec3<f32>(0.0), vec3<f32>(1.0));
}

// Brightness as the eye will see it, so very bright pixels don't take over.
fn visible_brightness(color: vec3<f32>) -> f32 {
    let light = dot(color, vec3<f32>(0.299, 0.587, 0.114)) * exposure();
    return light / (1.0 + light);
}

// Smooths jagged edges by blending along them (a small version of FXAA).
fn smooth_color(uv: vec2<f32>) -> vec3<f32> {
    let pixel = 1.0 / frame.viewport;
    let middle = color_at(uv);
    let m = visible_brightness(middle);
    let nw = visible_brightness(color_at(uv + pixel * vec2<f32>(-0.5, -0.5)));
    let ne = visible_brightness(color_at(uv + pixel * vec2<f32>(0.5, -0.5)));
    let sw = visible_brightness(color_at(uv + pixel * vec2<f32>(-0.5, 0.5)));
    let se = visible_brightness(color_at(uv + pixel * vec2<f32>(0.5, 0.5)));
    let darkest = min(m, min(min(nw, ne), min(sw, se)));
    let brightest = max(m, max(max(nw, ne), max(sw, se)));
    if brightest - darkest < max(0.03, brightest * 0.12) {
        return middle;
    }
    var along = vec2<f32>((sw + se) - (nw + ne), (nw + sw) - (ne + se));
    let shortest = min(abs(along.x), abs(along.y)) + (nw + ne + sw + se) * 0.03 + 0.004;
    along = clamp(along / shortest, vec2<f32>(-6.0), vec2<f32>(6.0)) * pixel;
    let near = 0.5 * (color_at(uv - along / 6.0) + color_at(uv + along / 6.0));
    let wide = near * 0.5 + 0.25 * (color_at(uv - along * 0.5) + color_at(uv + along * 0.5));
    let w = visible_brightness(wide);
    if w < darkest || w > brightest {
        return near;
    }
    return wide;
}

@fragment
fn fs_final(in: Fullscreen) -> @location(0) vec4<f32> {
    var uv = in.uv;
    if frame.underwater > 0.5 {
        let wobble = vec2<f32>(
            sin(uv.y * 22.0 + frame.time * 2.0),
            cos(uv.x * 18.0 + frame.time * 1.7),
        );
        uv = clamp(uv + wobble * 0.0025, vec2<f32>(0.001), vec2<f32>(0.999));
    }
    if frame.shimmer > 0.0 && frame.underwater < 0.5 {
        // Hot air close to the ground bends light, which shows in the distance.
        let seen = world_position(uv, depth_at(uv)) - frame.camera_position;
        let along = length(seen);
        let low = 1.0 - smoothstep(0.02, 0.16, abs(seen.y / along));
        let rise = vec2<f32>(uv.x * 70.0, uv.y * 110.0 + frame.time * 5.0);
        let bend = vec2<f32>(value_noise(rise), value_noise(rise + 57.0)) - 0.5;
        uv += bend * vec2<f32>(0.0035, 0.006) * frame.shimmer * low * smoothstep(20.0, 90.0, along);
        uv = clamp(uv, vec2<f32>(0.001), vec2<f32>(0.999));
    }
    let offset = world_position(uv, depth_at(uv)) - frame.camera_position;
    let distance = length(offset);

    var color = smooth_color(uv);
    if frame.underwater > 0.5 {
        let position = frame.camera_position + offset;
        // Only the bed, not the surface seen from below.
        let is_bed = smoothstep(0.0, -0.1, offset.y / distance);
        let strength = is_bed * smoothstep(0.0, 0.15, frame.light_direction.y)
            * (1.0 - frame.cloudiness);
        if strength > 0.01 {
            // The lines get blurrier further away.
            color *= 1.0 + (caustics(position.xz) - 0.25) * 0.95 * strength * exp(-distance * 0.03);
        }
        // Most light comes from above, so it's brighter up there and gloomy below.
        let up = offset.y / distance;
        let murk = vec3<f32>(0.008, 0.1, 0.145) * (frame.ambient + frame.light_color * 0.25) * mix(0.45, 1.5, smoothstep(-0.8, 0.9, up));
        color = color * exp(-distance * vec3<f32>(0.26, 0.075, 0.05))
            + murk * (1.0 - exp(-distance * 0.06));
    }
    color += light_shafts(offset / distance, distance, uv);
    let glow = textureSampleLevel(bloom, bloom_sampler, uv, 0.0).rgb / BLOOM_LEVELS;
    color = mix(color, glow, 0.09);

    color = tone_map(color * exposure());
    // Slightly richer colours, with a gentle boost in contrast.
    let gray = dot(color, vec3<f32>(0.2126, 0.7152, 0.0722));
    color = max(mix(vec3<f32>(gray), color, 1.03), vec3<f32>(0.0));
    color = mix(color, color * color * (3.0 - 2.0 * color), 0.25);
    let from_middle = distance_squared(in.uv);
    color *= 1.0 - from_middle * 0.35;
    // Faint noise hides banding in smooth skies.
    color += (hash(in.position.xy) - 0.5) / 255.0;
    return vec4<f32>(color, 1.0);
}

fn distance_squared(uv: vec2<f32>) -> f32 {
    let offset = uv - 0.5;
    return dot(offset, offset);
}

// Four short ticks around the middle of the screen, and a dot in it, six corners each.
@vertex
fn vs_crosshair(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(1.0, -1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, 1.0),
    );
    let scale = max(round(frame.viewport.y / 720.0), 1.0);
    let part = index / 6u;
    var middle = vec2<f32>(0.0);
    var extent = vec2<f32>(1.0);
    if part < 4u {
        let side = select(-1.0, 1.0, (part & 1u) == 1u);
        let is_flat = part < 2u;
        middle = select(vec2<f32>(0.0, side), vec2<f32>(side, 0.0), is_flat) * 8.0;
        extent = select(vec2<f32>(1.0, 3.0), vec2<f32>(3.0, 1.0), is_flat);
    }
    let pixels = (middle + corners[index % 6u] * extent) * scale;
    return vec4<f32>(pixels * 2.0 / frame.viewport, 0.0, 1.0);
}
// Blending inverts whatever is behind this, so it shows up against any colour.
@fragment
fn fs_crosshair() -> @location(0) vec4<f32> {
    return vec4<f32>(0.85);
}
