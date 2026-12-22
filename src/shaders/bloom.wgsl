// Spreads light from bright areas by shrinking the picture in steps, then blending the
// small copies back into the larger ones.
@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var smooth_sampler: sampler;

struct Fullscreen {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_fullscreen(@builtin(vertex_index) index: u32) -> Fullscreen {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    var out: Fullscreen;
    out.position = vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
    out.uv = uv;
    return out;
}

fn tap(uv: vec2<f32>) -> vec3<f32> {
    // Capping single bright pixels stops them from flickering.
    return min(textureSampleLevel(source, smooth_sampler, uv, 0.0).rgb, vec3<f32>(30.0));
}

@fragment
fn fs_shrink(in: Fullscreen) -> @location(0) vec4<f32> {
    let pixel = 1.0 / vec2<f32>(textureDimensions(source));
    let color = tap(in.uv + pixel * vec2<f32>(-1.0, -1.0))
        + tap(in.uv + pixel * vec2<f32>(1.0, -1.0))
        + tap(in.uv + pixel * vec2<f32>(-1.0, 1.0))
        + tap(in.uv + pixel * vec2<f32>(1.0, 1.0));
    return vec4<f32>(color * 0.25, 1.0);
}

@fragment
fn fs_grow(in: Fullscreen) -> @location(0) vec4<f32> {
    let pixel = 1.0 / vec2<f32>(textureDimensions(source));
    var color = vec3<f32>(0.0);
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let weight = f32((2 - abs(x)) * (2 - abs(y))) / 16.0;
            color += tap(in.uv + pixel * vec2<f32>(f32(x), f32(y))) * weight;
        }
    }
    return vec4<f32>(color, 1.0);
}
