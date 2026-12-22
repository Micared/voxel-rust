struct WaterVertex {
    @builtin(position) clip: vec4<f32>,
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
}

@vertex
fn vs_water(
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
) -> WaterVertex {
    var out: WaterVertex;
    out.position = position;
    out.clip = frame.view_projection * vec4<f32>(position, 1.0);
    out.normal = normal;
    return out;
}

fn wave_height(p: vec2<f32>) -> f32 {
    let t = frame.time;
    return value_noise(p * 0.55 + vec2<f32>(t * 0.5, t * 0.3)) * 0.55
        + value_noise(p * 1.3 + vec2<f32>(-t * 0.6, t * 0.5)) * 0.28
        + value_noise(p * 3.1 + vec2<f32>(t * 0.9, -t * 0.8)) * 0.12;
}

fn wave_normal(p: vec2<f32>, distance: f32) -> vec3<f32> {
    let step = 0.1;
    let here = wave_height(p);
    let slope = vec2<f32>(
        wave_height(p + vec2<f32>(step, 0.0)) - here,
        wave_height(p + vec2<f32>(0.0, step)) - here,
    ) / step;
    // Distant waves are smaller than a pixel, so they average out flat.
    let strength = 0.16 / (1.0 + distance * 0.025);
    return normalize(vec3<f32>(-slope.x * strength, 1.0, -slope.y * strength));
}

// Follows a reflected ray across the picture. Gives the colour it hits, and how far to
// trust it, which is zero if the ray leaves the screen.
fn trace_reflection(start: vec3<f32>, direction: vec3<f32>) -> vec4<f32> {
    var travelled = 0.3;
    var step = 0.35;
    for (var i = 0; i < 44; i++) {
        let p = start + direction * travelled;
        let clip = frame.view_projection * vec4<f32>(p, 1.0);
        if clip.w <= 0.0 {
            break;
        }
        let uv = clip.xy / clip.w * vec2<f32>(0.5, -0.5) + 0.5;
        if any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0)) {
            break;
        }
        let depth = depth_at(uv);
        if depth < 1.0 {
            let behind = distance(p, frame.camera_position)
                - distance(world_position(uv, depth), frame.camera_position);
            if behind > 0.0 && behind < step * 2.0 + 0.4 {
                let edge = min(uv, 1.0 - uv);
                let trust = smoothstep(0.0, 0.08, min(edge.x, edge.y));
                return vec4<f32>(color_at(uv), trust);
            }
        }
        travelled += step;
        step *= 1.11;
    }
    return vec4<f32>(0.0);
}

@fragment
fn fs_water(in: WaterVertex) -> @location(0) vec4<f32> {
    let to_water = in.position - frame.camera_position;
    let distance_to_water = length(to_water);
    let view = to_water / distance_to_water;
    let uv = in.clip.xy / frame.viewport;

    var normal = in.normal;
    if normal.y > 0.5 {
        normal = wave_normal(in.position.xz, distance_to_water);
    }
    let from_below = dot(view, in.normal) > 0.0;

    // Look through the surface, bent by the waves, unless that would pick up
    // something standing in front of the water.
    var bent = uv + normal.xz * 0.35 / (1.0 + distance_to_water * 0.12);
    var floor_position = world_position(bent, depth_at(bent));
    if distance(floor_position, frame.camera_position) < distance_to_water {
        bent = uv;
        floor_position = world_position(uv, depth_at(uv));
    }
    let through = color_at(bent);
    if from_below {
        return vec4<f32>(through * 0.92, 1.0);
    }

    // Water soaks up red light first, then green, and scatters a little back.
    let shadow = surface_shadow(in.position, vec3<f32>(0.0, 1.0, 0.0));
    let depth = min(distance(floor_position, in.position), 60.0);
    let scattered = vec3<f32>(0.012, 0.1, 0.13)
        * (frame.ambient + frame.light_color * 0.3 * (0.3 + 0.7 * shadow));
    var color = through * exp(-depth * vec3<f32>(0.42, 0.13, 0.09))
        + scattered * (1.0 - exp(-depth * 0.22));

    var bounce = reflect(view, normal);
    bounce.y = abs(bounce.y);
    let sky = add_clouds(bounce, clear_sky(bounce));
    let traced = trace_reflection(in.position, bounce);
    let reflected = mix(sky, traced.rgb, traced.a);
    let fresnel = 0.02 + 0.98 * pow(1.0 - max(dot(-view, normal), 0.0), 5.0);
    color = mix(color, reflected, fresnel);

    // Sun glitter.
    let glint = pow(max(dot(bounce, frame.light_direction), 0.0), 500.0);
    color += frame.light_color * glint * 5.0 * shadow;
    // A faint line of foam where the water meets the shore.
    let foam = smoothstep(0.3, 0.0, depth) * value_noise(in.position.xz * 5.0 + frame.time * 0.4);
    color += foam * 0.25 * (frame.ambient + frame.light_color * shadow * 0.4);

    return vec4<f32>(add_fog(color, in.position), 1.0);
}
