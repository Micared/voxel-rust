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
    padding: f32,
    ambient: vec3<f32>,
    padding2: f32,
    // Window size in pixels.
    viewport: vec2<f32>,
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
