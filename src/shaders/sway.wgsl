// Set on the texture number of anything that moves in the wind. Matches mesh.rs.
const SWAYS: u32 = 256u;

fn sway(position: vec3<f32>, texture: u32, time: f32) -> vec3<f32> {
    if (texture & SWAYS) == 0u {
        return position;
    }
    let phase = time * 1.6 + dot(position, vec3<f32>(0.7, 0.5, 0.9));
    let push = vec3<f32>(sin(phase), 0.5 * sin(phase * 1.3 + 1.0), cos(phase * 0.9 + 2.0));
    return position + push * 0.045;
}
