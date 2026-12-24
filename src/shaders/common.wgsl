// Shared by everything that draws the world. Matches `FrameUniform` in scene.rs.
struct Frame {
    view_projection: mat4x4<f32>,
    inverse_view_projection: mat4x4<f32>,
    cascades: array<mat4x4<f32>, 3>,
    // Size of one shadow map pixel in blocks, for each map.
    cascade_texels: vec4<f32>,
    camera_position: vec3<f32>,
    // Seconds since the start.
    time: f32,
    sun_direction: vec3<f32>,
    // 1 when the camera is under water, otherwise 0.
    underwater: f32,
    light_direction: vec3<f32>,
    // Distance where the world ends, in blocks.
    view_distance: f32,
    light_color: vec3<f32>,
    // Weather, all from 0 to 1.
    cloudiness: f32,
    ambient: vec3<f32>,
    wetness: f32,
    // Window size in pixels.
    viewport: vec2<f32>,
    snow_cover: f32,
    // Rain and snow together, and then rain alone.
    precipitation: f32,
    rain: f32,
    // Speed of the wind, in blocks per second.
    wind: f32,
    // How far it has carried the clouds, in units of their pattern.
    cloud_drift: vec2<f32>,
    // How thick the fog is, and the height where it starts to thin out.
    fog: f32,
    fog_base: f32,
    dust: f32,
    // How much hot air shimmers.
    shimmer: f32,
    // The tropical storm that shapes the clouds: its middle, how strong it is from 0 to 1,
    // which way round it goes as 1 or -1, and how far it has turned in radians.
    storm_center: vec2<f32>,
    storm_strength: f32,
    storm_hand: f32,
    storm_turn: f32,
    // How dark and wild it makes everything around the camera.
    menace: f32,
    // How much days that race by blur into one another, from 0 to 1.
    day_blur: f32,
    // How far the sun has swollen into a red giant, from 0 to 1.
    star: f32,
    // Where a tornado touches the ground, and how strong it is from 0 to 1.
    tornado: vec4<f32>,
    // Its age in seconds, something random, how thin and loose it has got, and 1 at sea.
    tornado_look: vec4<f32>,
    // Where a tsunami began, and which way it goes.
    surge: vec4<f32>,
    // How far its front has come, half its width, how far away the shore is, and how much it
    // still churns, from 0 to 1.
    surge_look: vec4<f32>,
    // Colour of sunlight and how large the sun looks, and colour of the air and how thick it is.
    sunlight: vec4<f32>,
    air: vec4<f32>,
    // Colour of plants, and 1 on planets other than home.
    leaves: vec4<f32>,
    // Which galaxy this is from 0 to 1, the number of moons, which star, and 1 without any clouds.
    heavens: vec4<f32>,
}

// How much air there is to glow, which gets less far above the clouds.
fn air_left() -> f32 {
    return frame.air.w * (1.0 - 0.97 * smoothstep(290.0, 410.0, frame.camera_position.y));
}

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var block_textures: texture_2d_array<f32>;
@group(0) @binding(2) var block_sampler: sampler;
@group(0) @binding(3) var shadow_maps: texture_depth_2d_array;
@group(0) @binding(4) var shadow_sampler: sampler_comparison;

struct Fullscreen {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

// One big triangle that covers the whole screen, at the far end of the depth range.
@vertex
fn vs_fullscreen(@builtin(vertex_index) index: u32) -> Fullscreen {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    var out: Fullscreen;
    out.position = vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 1.0, 1.0);
    out.uv = uv;
    return out;
}

// The world position seen at a point on the screen.
fn world_position(uv: vec2<f32>, depth: f32) -> vec3<f32> {
    let clip = vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), depth, 1.0);
    let world = frame.inverse_view_projection * clip;
    return world.xyz / world.w;
}

// How sensitive the viewer's eyes are. They adjust to the night, though not completely.
fn exposure() -> f32 {
    return mix(1.7, 0.4, smoothstep(-0.25, 0.04, frame.sun_direction.y));
}

fn hash(p: vec2<f32>) -> f32 {
    var q = fract(vec3<f32>(p.xyx) * 0.1031);
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}

fn value_noise(p: vec2<f32>) -> f32 {
    let cell = floor(p);
    let f = fract(p);
    let t = f * f * (3.0 - 2.0 * f);
    let near = mix(hash(cell), hash(cell + vec2<f32>(1.0, 0.0)), t.x);
    let far = mix(hash(cell + vec2<f32>(0.0, 1.0)), hash(cell + vec2<f32>(1.0, 1.0)), t.x);
    return mix(near, far, t.y);
}

// A net of lines around cells that slowly change shape, from 0 inside them to 1 on the lines.
fn web(p: vec2<f32>, time: f32) -> f32 {
    let cell = floor(p);
    let f = fract(p);
    var nearest = 9.0;
    var second = 9.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let step = vec2<f32>(f32(x), f32(y));
            let turn = vec2<f32>(hash(cell + step), hash(cell + step + 71.7)) * 6.2832;
            let away = length(step + 0.5 + 0.42 * sin(turn + time * 1.3) - f);
            if away < nearest {
                second = nearest;
                nearest = away;
            } else if away < second {
                second = away;
            }
        }
    }
    return 1.0 - smoothstep(0.0, 0.42, second - nearest);
}

// Bright moving lines where waves focus sunlight onto whatever is under water.
fn caustics(p: vec2<f32>) -> f32 {
    let t = frame.time;
    let bend = vec2<f32>(value_noise(p * 0.8 + t * 0.4), value_noise(p * 0.8 + 31.0 - t * 0.35)) * 0.9;
    let wide = web(p * 0.72 + bend, t * 0.9);
    let fine = web(p * 1.35 - bend + 13.0, t * 1.2);
    // Brightest where two lines cross.
    return wide * wide * 0.75 + fine * fine * fine * 0.45 + wide * fine * 0.9;
}
// Rings spreading from raindrops on water, as the slope of the surface.
fn rain_ripples(p: vec2<f32>) -> vec2<f32> {
    var slope = vec2<f32>(0.0);
    for (var i = 0; i < 3; i++) {
        let q = p * (1.5 + f32(i) * 0.8) + f32(i) * 11.3;
        let cell = floor(q);
        let time = frame.time * 1.4 + hash(cell) * 9.0;
        // Every ring in a cell starts somewhere new.
        let round = floor(time);
        let age = fract(time);
        let middle = vec2<f32>(hash(cell + round * 1.3), hash(cell + round * 2.1 + 5.0)) * 0.4 + 0.3;
        let offset = fract(q) - middle;
        let distance = length(offset);
        let wave = distance - age * 0.3;
        let ring = sin(wave * 60.0) * smoothstep(0.06, 0.0, abs(wave)) * (1.0 - age);
        slope += offset / max(distance, 0.01) * ring;
    }
    return slope * frame.rain;
}

fn fractal_noise(start: vec2<f32>) -> f32 {
    var p = start;
    var total = 0.0;
    var amplitude = 0.5;
    for (var i = 0; i < 5; i++) {
        total += value_noise(p) * amplitude;
        amplitude *= 0.5;
        p = mat2x2<f32>(1.6, 1.2, -1.2, 1.6) * p + 17.3;
    }
    return total;
}
