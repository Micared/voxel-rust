@group(0) @binding(1) var block_textures: texture_2d_array<f32>;
@group(0) @binding(2) var block_sampler: sampler;

struct HudCorner {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) uv: vec2<f32>,
    // Negative for a plain colour.
    @location(2) @interpolate(flat) layer: i32,
}

@vertex
fn vs_hud(
    @location(0) position: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) layer: i32,
) -> HudCorner {
    return HudCorner(vec4<f32>(position, 0.0, 1.0), color, uv, layer);
}

@fragment
fn fs_hud(in: HudCorner) -> @location(0) vec4<f32> {
    let painted = textureSample(block_textures, block_sampler, in.uv, max(in.layer, 0)).rgb;
    let texture = select(painted, vec3<f32>(1.0), in.layer < 0);
    return vec4<f32>(in.color.rgb * texture, in.color.a);
}
