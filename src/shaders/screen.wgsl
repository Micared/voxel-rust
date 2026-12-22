// What has been drawn so far.
@group(1) @binding(0) var scene_color: texture_2d<f32>;
@group(1) @binding(1) var scene_depth: texture_depth_2d;
@group(1) @binding(2) var smooth_sampler: sampler;

fn depth_at(uv: vec2<f32>) -> f32 {
    let size = vec2<i32>(textureDimensions(scene_depth));
    let pixel = clamp(vec2<i32>(uv * vec2<f32>(size)), vec2<i32>(0), size - 1);
    return textureLoad(scene_depth, pixel, 0);
}

fn color_at(uv: vec2<f32>) -> vec3<f32> {
    return textureSampleLevel(scene_color, smooth_sampler, uv, 0.0).rgb;
}
