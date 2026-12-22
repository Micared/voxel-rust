@group(2) @binding(0) var bloom: texture_2d<f32>;
@group(2) @binding(1) var bloom_sampler: sampler;

const BLOOM_LEVELS: f32 = 6.0;
const SHAFT_STEPS: i32 = 24;
const SHAFT_DISTANCE: f32 = 150.0;

// Sunlight caught by the air between the camera and whatever is behind it. Shadows
// leave gaps, which show up as shafts of light.
fn light_shafts(direction: vec3<f32>, distance: f32, pixel: vec2<f32>) -> vec3<f32> {
    let length = min(distance, SHAFT_DISTANCE);
    let step = length / f32(SHAFT_STEPS);
    // Starting each pixel somewhere different hides the gaps between steps.
    let jitter = fract(52.9829189 * fract(dot(pixel, vec2<f32>(0.06711056, 0.00583715))));
    var lit = 0.0;
    for (var i = 0; i < SHAFT_STEPS; i++) {
        lit += air_shadow(frame.camera_position + direction * (f32(i) + jitter) * step);
    }
    // Haze throws most light forwards, so shafts are brightest looking at the sun.
    let forward = dot(direction, frame.light_direction);
    let g = 0.72;
    let phase = (1.0 - g * g) / pow(1.0 + g * g - 2.0 * g * forward, 1.5) * 0.08 + 0.05;
    return frame.light_color * lit * step * phase * mix(0.0022, 0.012, frame.underwater);
}

// Squeezes bright light into what a screen can show, like film does (ACES curve).
fn tone_map(color: vec3<f32>) -> vec3<f32> {
    let mapped = color * (2.51 * color + 0.03) / (color * (2.43 * color + 0.59) + 0.14);
    return clamp(mapped, vec3<f32>(0.0), vec3<f32>(1.0));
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
    let offset = world_position(uv, depth_at(uv)) - frame.camera_position;
    let distance = length(offset);

    var color = color_at(uv);
    if frame.underwater > 0.5 {
        let murk = vec3<f32>(0.01, 0.12, 0.17) * (frame.ambient + frame.light_color * 0.25);
        color = color * exp(-distance * vec3<f32>(0.24, 0.085, 0.06))
            + murk * (1.0 - exp(-distance * 0.07));
    }
    color += light_shafts(offset / distance, distance, in.position.xy);
    let glow = textureSampleLevel(bloom, bloom_sampler, uv, 0.0).rgb / BLOOM_LEVELS;
    color = mix(color, glow, 0.09);

    // Eyes adjust to the dark, though not completely.
    let day = smoothstep(-0.25, 0.04, frame.sun_direction.y);
    color = tone_map(color * mix(1.7, 0.4, day));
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

// Two thin bars in the middle of the screen, six corners each.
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
    var extent = vec2<f32>(10.0, 1.0);
    if index >= 6u {
        extent = extent.yx;
    }
    let pixels = corners[index % 6u] * extent;
    return vec4<f32>(pixels * 2.0 / frame.viewport, 0.0, 1.0);
}

// Blending inverts whatever is behind this, so it shows up against any colour.
@fragment
fn fs_crosshair() -> @location(0) vec4<f32> {
    return vec4<f32>(1.0);
}
