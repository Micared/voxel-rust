struct Cascade {
    matrix: mat4x4<f32>,
    time: f32,
    wind: f32,
}

@group(0) @binding(0) var<uniform> cascade: Cascade;

@vertex
fn vs_shadow(
    @location(0) position: vec3<f32>,
    @location(3) texture: u32,
) -> @builtin(position) vec4<f32> {
    return cascade.matrix * vec4<f32>(sway(position, texture, cascade.time, cascade.wind), 1.0);
}
