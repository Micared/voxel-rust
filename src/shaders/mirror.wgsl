// Shows a picture from the headset in the window.
@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var smooth_sampler: sampler;
// How much of the picture's width and height to show.
@group(0) @binding(2) var<uniform> part: vec4<f32>;

struct Corner {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

// One triangle that's large enough to cover the window.
@vertex
fn vs_mirror(@builtin(vertex_index) index: u32) -> Corner {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return Corner(vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0), uv);
}

@fragment
fn fs_mirror(in: Corner) -> @location(0) vec4<f32> {
    return textureSample(picture, smooth_sampler, (in.uv - 0.5) * part.xy + 0.5);
}
