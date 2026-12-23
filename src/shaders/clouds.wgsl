// Draws the clouds at half size, because they're soft anyway. Gives their light, and in
// alpha how much of the sky still shows through. sky.wgsl adds them to the sky.
@fragment
fn fs_clouds(in: Fullscreen) -> @location(0) vec4<f32> {
    // Don't bother where no sky shows in any pixel this one will be blended into.
    let size = vec2<i32>(textureDimensions(scene_depth));
    let first = vec2<i32>(in.uv * vec2<f32>(size)) - 2;
    var shows = false;
    for (var i = 0; i < 16 && !shows; i++) {
        let pixel = clamp(first + vec2<i32>(i % 4, i / 4), vec2<i32>(0), size - 1);
        shows = textureLoad(scene_depth, pixel, 0) >= 1.0;
    }
    if !shows {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let direction = normalize(world_position(in.uv, 1.0) - frame.camera_position);
    return deep_clouds(direction, in.position.xy);
}
