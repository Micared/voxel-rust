struct WaterVertex {
    @builtin(position) clip: vec4<f32>,
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) daylight: f32,
}

@vertex
fn vs_water(
    @location(0) position: vec3<f32>,
    @location(1) normal: vec4<f32>,
    @location(2) surface: vec4<f32>,
) -> WaterVertex {
    var out: WaterVertex;
    out.daylight = surface.w;
    out.position = position;
    out.clip = frame.view_projection * vec4<f32>(position, 1.0);
    out.normal = normal.xyz;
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
    let strength = 0.16 * min(0.55 + frame.wind * 0.09, 2.4) / (1.0 + distance * 0.025);
    return normalize(vec3<f32>(-slope.x * strength, 1.0, -slope.y * strength));
}

// Waves carried along by a current. Two copies take turns drifting and starting over, each
// while the other one covers for it.
fn drifting_normal(p: vec2<f32>, flow: vec2<f32>, distance: f32) -> vec3<f32> {
    let a = fract(frame.time * 0.7);
    let b = fract(frame.time * 0.7 + 0.5);
    let first = wave_normal(p - flow * a * 1.3, distance);
    let second = wave_normal(p + 7.3 - flow * b * 1.3, distance);
    let blended = mix(first, second, abs(2.0 * a - 1.0));
    // Faster water is rougher.
    let rough = 1.0 + length(flow);
    return normalize(vec3<f32>(blended.x * rough, blended.y, blended.z * rough));
}

// How white the water is where it rushes downhill or falls, from 0 to 1.
fn white_water(position: vec3<f32>, flow: vec2<f32>, is_surface: bool) -> f32 {
    let t = frame.time;
    if is_surface {
        // Patches drift along with the current, in turns like the waves.
        let a = fract(t * 0.7);
        let b = fract(t * 0.7 + 0.5);
        let first = value_noise((position.xz - flow * a * 1.3) * 7.0);
        let second = value_noise((position.xz + 7.3 - flow * b * 1.3) * 7.0);
        let patches = mix(first, second, abs(2.0 * a - 1.0));
        return smoothstep(0.4, 1.0, length(flow)) * smoothstep(0.45, 0.85, patches) * 0.45;
    }
    let across = position.x + position.z;
    let streaks = value_noise(vec2<f32>(across * 7.0, position.y * 1.1 + t * 6.5)) * 0.6
        + value_noise(vec2<f32>(across * 17.0, position.y * 2.3 + t * 9.0)) * 0.4;
    return smoothstep(0.42, 0.75, streaks) * 0.5;
}

// Follows a reflected ray across the picture. Gives the colour it hits, and how far to
// trust it, which is zero if the ray leaves the screen.
fn trace_reflection(start: vec3<f32>, direction: vec3<f32>) -> vec4<f32> {
    var travelled = 0.3;
    var step = 0.35;
    let clip_start = frame.view_projection * vec4<f32>(start, 1.0);
    let clip_direction = frame.view_projection * vec4<f32>(direction, 0.0);
    for (var i = 0; i < 44; i++) {
        let p = start + direction * travelled;
        let clip = clip_start + clip_direction * travelled;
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

    // The normal of the surface holds the direction of the current instead.
    let is_surface = in.normal.y > 0.5;
    let flow = in.normal.xz;
    var normal = in.normal;
    if is_surface {
        let ripple = rain_ripples(in.position.xz) * 0.16 * smoothstep(0.85, 1.0, in.daylight)
            / (1.0 + distance_to_water * 0.05);
        if dot(flow, flow) > 0.001 {
            normal = drifting_normal(in.position.xz, flow, distance_to_water);
        } else {
            normal = wave_normal(in.position.xz, distance_to_water);
        }
        normal = normalize(normal + vec3<f32>(ripple.x, 0.0, ripple.y));
    }
    let from_below = select(dot(view, in.normal) > 0.0, view.y > 0.0, is_surface);

    // Look through the surface, bent by the waves, unless that would pick up
    // something standing in front of the water. Thin water hardly bends it at all.
    let thickness = distance(world_position(uv, depth_at(uv)), in.position);
    let bend = 0.35 * (1.0 - exp(-thickness * 0.7));
    var bent = uv + normal.xz * bend / (1.0 + distance_to_water * 0.12);
    var floor_position = world_position(bent, depth_at(bent));
    if distance(floor_position, frame.camera_position) < distance_to_water {
        bent = uv;
        floor_position = world_position(uv, depth_at(uv));
    }
    var through = color_at(bent);
    if !from_below {
        // Focused by the waves, and fading as the water gets deeper.
        let sunk = max(in.position.y - floor_position.y, 0.0);
        let strength = smoothstep(0.0, 0.8, sunk) * exp(-sunk * 0.16)
            * smoothstep(0.0, 0.15, frame.light_direction.y) * (1.0 - frame.cloudiness)
            * in.daylight * exp(-distance_to_water * 0.015);
        through *= 1.0 + caustics(floor_position.xz) * 0.55 * strength;
    }
    if from_below {
        return vec4<f32>(through * 0.92, 1.0);
    }

    // Water soaks up red light first, then green, and scatters a little back.
    let daylight = in.daylight * in.daylight;
    let shadow = surface_shadow(in.position, vec3<f32>(0.0, 1.0, 0.0))
        * smoothstep(0.0, 0.1, in.daylight);
    let depth = min(distance(floor_position, in.position), 60.0);
    let scattered = vec3<f32>(0.012, 0.1, 0.13)
        * (frame.ambient + frame.light_color * 0.3 * (0.3 + 0.7 * shadow)) * daylight;
    var color = through * exp(-depth * vec3<f32>(0.42, 0.13, 0.09))
        + scattered * (1.0 - exp(-depth * 0.22));

    var bounce = reflect(view, normal);
    bounce.y = abs(bounce.y);
    let fresnel = 0.02 + 0.98 * pow(1.0 - max(dot(-view, normal), 0.0), 5.0);
    // Looking steeply down, reflections are too faint to make out what's in them.
    var traced = vec4<f32>(0.0);
    let clearness = smoothstep(0.022, 0.03, fresnel);
    if clearness > 0.0 {
        traced = trace_reflection(in.position, bounce);
        traced.a *= clearness;
    }
    var reflected = traced.rgb;
    if traced.a < 1.0 {
        let sky = add_clouds(bounce, clear_sky(bounce)) * daylight;
        reflected = mix(sky, traced.rgb, traced.a);
    }
    color = mix(color, reflected, fresnel);

    // Sun glitter.
    // The sides of falling water are too rough to mirror the sun.
    let glint = select(0.0, pow(max(dot(bounce, frame.light_direction), 0.0), 500.0), is_surface);
    color += frame.light_color * glint * 5.0 * shadow;
    // A faint line of foam where the water meets the shore.
    let foam = smoothstep(0.3, 0.0, depth) * value_noise(in.position.xz * 5.0 + frame.time * 0.4);
    let foam_light = frame.ambient * daylight + frame.light_color * shadow * 0.4;
    color += foam * 0.25 * foam_light;
    color = mix(color, foam_light * 0.9, white_water(in.position, flow, is_surface));

    return vec4<f32>(add_fog(color, in.position, in.daylight), 1.0);
}
