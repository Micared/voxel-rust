const SHAFT_STEPS: i32 = 24;

// The share of the air between the camera and whatever is behind it that the sun shines
// on. Drawn at half size. The last step turns it into shafts of light.
@fragment
fn fs_shafts(in: Fullscreen) -> @location(0) vec4<f32> {
    let offset = world_position(in.uv, depth_at(in.uv)) - frame.camera_position;
    let distance = length(offset);
    let reach = offset * (min(distance, SHAFT_DISTANCE) / distance);
    // The path is just as straight on the shadow maps, so only its ends need working out.
    var starts: array<vec3<f32>, 3>;
    var steps: array<vec3<f32>, 3>;
    for (var i = 0; i < 3; i++) {
        starts[i] = (frame.cascades[i] * vec4<f32>(frame.camera_position, 1.0)).xyz;
        steps[i] = (frame.cascades[i] * vec4<f32>(reach, 0.0)).xyz;
    }
    // Starting each pixel somewhere different hides the gaps between steps.
    let jitter = fract(52.9829189 * fract(dot(in.position.xy, vec2<f32>(0.06711056, 0.00583715))));
    var lit = 0.0;
    var map = 0;
    for (var i = 0; i < SHAFT_STEPS; i++) {
        let along = (f32(i) + jitter) / f32(SHAFT_STEPS);
        var p = starts[map] + steps[map] * along;
        while map < 3 && (any(abs(p.xy) >= vec2<f32>(0.98)) || p.z >= 1.0) {
            map++;
            if map < 3 {
                p = starts[map] + steps[map] * along;
            }
        }
        if map == 3 {
            // Beyond the last map, everything counts as lit.
            lit += f32(SHAFT_STEPS - i);
            break;
        }
        lit += sample_shadow(map, p.xy * vec2<f32>(0.5, -0.5) + 0.5, p.z);
    }
    return vec4<f32>(lit / f32(SHAFT_STEPS), 0.0, 0.0, 1.0);
}
