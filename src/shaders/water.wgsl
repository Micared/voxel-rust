struct WaterVertex {
    @builtin(position) clip: vec4<f32>,
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) daylight: f32,
    // How deep still water is, from 0 at the shore to 1 where the bottom is far away.
    @location(3) deep: f32,
}

const GRAVITY: f32 = 9.8;
// How much light bends between water and air.
const DENSITY: f32 = 1.33;

@vertex
fn vs_water(
    @location(0) position: vec3<f32>,
    @location(1) normal: vec4<f32>,
    @location(2) surface: vec4<f32>,
) -> WaterVertex {
    var out: WaterVertex;
    out.daylight = surface.w;
    out.position = position;
    out.normal = normal.xyz;
    out.deep = 0.0;
    if normal.y > 0.5 {
        out.deep = surface.z;
        // Long waves really lift the surface, but only where nothing is close to it.
        out.position.y += swell(position.xz).x * surface.z;
    }
    out.clip = frame.view_projection * vec4<f32>(out.position, 1.0);
    return out;
}

// The height of the long waves, and their slope. Longer ones run faster, as they do at sea.
fn swell(p: vec2<f32>) -> vec3<f32> {
    let size = min(0.018 + frame.wind * 0.0065, 0.15);
    var total = vec3<f32>(0.0);
    var angle = 0.35;
    var number = 0.34;
    var share = 1.0;
    for (var i = 0; i < 4; i++) {
        let way = vec2<f32>(cos(angle), sin(angle));
        let phase = dot(way, p) * number - sqrt(GRAVITY * number) * frame.time + f32(i) * 1.7;
        total += vec3<f32>(sin(phase), way * number * cos(phase)) * size * share;
        angle += select(1.25, -1.9, (i & 1) == 0);
        number *= 1.42;
        share *= 0.72;
    }
    return total;
}

// The slope of all the small waves, and in z how uneven the ones are that are too small to see
// from here. `blur` is the size of a pixel on the water, in blocks.
fn chop(start: vec2<f32>, blur: f32, strength: f32) -> vec3<f32> {
    // Bent out of line a little, because real crests are never straight.
    let bend = vec2<f32>(value_noise(start * 0.31 + frame.time * 0.11), value_noise(start * 0.31 + 47.0 - frame.time * 0.09));
    var p = start + (bend - 0.5) * 2.6;
    var slope = vec2<f32>(0.0);
    var lost = 0.0;
    var number = 1.35;
    var size = 0.062;
    for (var i = 0; i < 14; i++) {
        // Mostly with the wind, and some of them across it.
        let angle = 0.6 + (fract(f32(i) * 0.618 + 0.2) - 0.5) * 3.0;
        let way = vec2<f32>(cos(angle), sin(angle));
        let phase = dot(way, p) * number - sqrt(GRAVITY * number) * frame.time * 0.8 + f32(i) * 2.4;
        // Pointed crests and flat troughs.
        let crest = exp(sin(phase) - 1.0);
        let push = cos(phase) * crest;
        let seen = exp(-0.5 * number * number * blur * blur);
        slope += way * push * size * seen * 1.7;
        lost += size * size * 0.55 * (1.0 - seen * seen);
        // Small waves ride on the bigger ones.
        p += way * push * 0.22 / number;
        number *= 1.27;
        size *= 0.965;
    }
    // Gusts leave dark, rough patches, with smooth water in between.
    let gust = 0.55 + 0.9 * value_noise(start * 0.045 + vec2<f32>(0.8, 0.55) * frame.time * 0.16);
    let force = strength * gust;
    return vec3<f32>(slope * force, lost * force * force);
}

// Waves carried along by a current. Two copies take turns drifting and starting over, each
// while the other one covers for it.
fn drifting_chop(p: vec2<f32>, flow: vec2<f32>, blur: f32, strength: f32) -> vec3<f32> {
    let a = fract(frame.time * 0.7);
    let b = fract(frame.time * 0.7 + 0.5);
    // Faster water is rougher.
    let rough = strength * (1.0 + 1.3 * length(flow));
    let first = chop(p - flow * a * 1.5, blur, rough);
    let second = chop(p + 7.3 - flow * b * 1.5, blur, rough);
    return mix(first, second, abs(2.0 * a - 1.0));
}

// Foam is a net of tiny bubbles that breaks open into holes. `cover` is how much there is.
fn lace(p: vec2<f32>, cover: f32) -> f32 {
    if cover <= 0.01 {
        return 0.0;
    }
    // Bent and torn enough that nobody sees the cells it's made of.
    let warp = vec2<f32>(fractal_noise(p * 1.3), fractal_noise(p * 1.3 + 19.0)) * 2.4;
    let net = web(p * 2.1 + warp, frame.time * 0.5) * 0.34 + web(p * 5.3 - warp * 1.7, frame.time * 0.7) * 0.26;
    let torn = fractal_noise(p * 2.2 + warp * 0.5 + 60.0);
    let bubbles = 0.6 + 0.4 * value_noise(p * 23.0);
    return smoothstep(1.0 - cover, 1.55 - cover, net + torn * 0.75) * bubbles;
}

// How white the water is where it rushes downhill or falls, from 0 to 1.
fn white_water(position: vec3<f32>, flow: vec2<f32>, is_surface: bool) -> f32 {
    let t = frame.time;
    let far = 1.0 / (1.0 + distance(position, frame.camera_position) * 0.02);
    if is_surface {
        let speed = smoothstep(0.35, 1.0, length(flow));
        if speed <= 0.0 {
            return 0.0;
        }
        // Patches drift along with the current, in turns like the waves.
        let a = fract(t * 0.7);
        let b = fract(t * 0.7 + 0.5);
        let first = lace((position.xz - flow * a * 1.5) * 1.6, speed * 0.72);
        let second = lace((position.xz + 7.3 - flow * b * 1.5) * 1.6, speed * 0.72);
        return mix(first, second, abs(2.0 * a - 1.0)) * 0.75 * mix(0.5, 1.0, far);
    }
    let across = position.x + position.z;
    // It speeds up on its way down, which pulls it into strands.
    let strands = value_noise(vec2<f32>(across * 6.0, position.y * 0.8 + t * 5.5)) * 0.55
        + value_noise(vec2<f32>(across * 15.0, position.y * 1.7 + t * 8.0)) * 0.3
        + value_noise(vec2<f32>(across * 34.0, position.y * 3.1 + t * 11.0)) * 0.15;
    // It comes down in uneven sheets, and blends together from far away.
    let sheets = value_noise(vec2<f32>(across * 0.45, position.y * 0.25 + t * 1.3));
    return smoothstep(0.36, 0.72, strands) * mix(0.3, 0.85, smoothstep(0.2, 0.75, sheets)) * mix(0.55, 1.0, far);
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
                // Go back in ever smaller steps to find just where it went in.
                var near = travelled - step;
                var far = travelled;
                var spot = uv;
                for (var j = 0; j < 5; j++) {
                    let middle = (near + far) * 0.5;
                    let there = clip_start + clip_direction * middle;
                    spot = there.xy / there.w * vec2<f32>(0.5, -0.5) + 0.5;
                    let seen = distance(world_position(spot, depth_at(spot)), frame.camera_position);
                    if distance(start + direction * middle, frame.camera_position) > seen {
                        far = middle;
                    } else {
                        near = middle;
                    }
                }
                let edge = min(spot, 1.0 - spot);
                let trust = smoothstep(0.0, 0.12, min(edge.x, edge.y));
                return vec4<f32>(color_at(spot), trust);
            }
        }
        travelled += step;
        step *= 1.11;
    }
    return vec4<f32>(0.0);
}

// What a tsunami does to the water somewhere: how much mud it carries, how much foam, and
// whether it moves the water there at all.
fn churned(position: vec3<f32>) -> vec3<f32> {
    if frame.surge_look.w <= 0.0 {
        return vec3<f32>(0.0);
    }
    let heading = frame.surge.zw;
    let offset = position.xz - frame.surge.xy;
    let along = dot(offset, heading);
    let across = dot(offset, vec2<f32>(-heading.y, heading.x));
    let behind = frame.surge_look.x - along;
    let half = frame.surge_look.y;
    let inside = (1.0 - smoothstep(half * 0.65, half * 0.95, abs(across))) * frame.surge_look.w
        * smoothstep(0.0, 30.0, along);
    let is_moved = select(0.0, 1.0, abs(across) < half && along > 0.0);
    if behind < -3.0 || inside <= 0.0 {
        return vec3<f32>(0.0, 0.0, is_moved);
    }
    // The pattern gets carried along, though not as fast as the front itself.
    // Counting the height as well lets it run on over small steps.
    let p = vec2<f32>(along - frame.surge_look.x * 0.6 - position.y * 0.9, across);
    let warp = vec2<f32>(value_noise(p * 0.23 + frame.time * 0.5), value_noise(p * 0.23 + 40.0 - frame.time * 0.4));
    let q = p * vec2<f32>(0.42, 0.3) + warp * 1.6;
    let clumps = fractal_noise(q * 2.3 + 9.0);
    let patches = fractal_noise(q * 0.45 + 31.0);
    let bubbles = value_noise(p * 3.7 + warp * 4.0);
    // White all along the front, and streaks of it for a long way behind.
    let front = smoothstep(-2.0, 1.5, behind) * (1.0 - smoothstep(7.0, 26.0, behind));
    let scum = smoothstep(0.5, 0.68, clumps * 0.6 + patches * 0.5) * (1.0 - smoothstep(20.0, 120.0, behind));
    // Thickest at the very foot of it, and torn into streaks further up.
    let foot = 1.0 - smoothstep(1.0, 6.0, behind);
    let torn = smoothstep(0.42 - 0.2 * foot, 0.64 - 0.1 * foot, clumps);
    let foam = max(front * torn, scum * 0.6) * (0.45 + 0.4 * bubbles + 0.25 * patches);
    // It picks up mud from the bottom where it gets shallow.
    let shore = frame.surge_look.z;
    let mud = smoothstep(-1.0, 9.0, behind) * smoothstep(shore - 45.0, shore + 15.0, along)
        * (0.8 + 0.2 * clumps);
    return vec3<f32>(vec2<f32>(mud, foam) * inside, is_moved);
}

// The surface seen from under water. The whole sky is squeezed into a round window overhead,
// and everywhere around that it's a mirror.
fn seen_from_below(position: vec3<f32>, view: vec3<f32>, normal: vec3<f32>, uv: vec2<f32>, daylight: f32) -> vec3<f32> {
    let facing = max(dot(view, normal), 0.0);
    let turned = DENSITY * DENSITY * (1.0 - facing * facing);
    let murk = vec3<f32>(0.01, 0.1, 0.14) * (frame.ambient + frame.light_color * 0.25) * daylight;
    let down = reflect(view, normal);
    let traced = trace_reflection(position, vec3<f32>(down.x, -abs(down.y), down.z));
    let mirrored = mix(murk, traced.rgb, traced.a * 0.8);
    if turned >= 1.0 {
        return mirrored;
    }
    let out = refract(view, -normal, DENSITY);
    let leaving = sqrt(1.0 - turned);
    let bounced = 0.02 + 0.98 * pow(1.0 - leaving, 5.0);
    let bent = clamp(uv + normal.xz * 0.12, vec2<f32>(0.001), vec2<f32>(0.999));
    var outside = clear_sky(out);
    outside = add_clouds(out, outside) * daylight;
    let sun = pow(max(dot(out, frame.light_direction), 0.0), 700.0);
    outside += frame.light_color * sun * 14.0 * (1.0 - frame.cloudiness);
    // Whatever stands on the shore shows up in the window too.
    if depth_at(bent) < 1.0 {
        outside = color_at(bent);
    }
    return mix(outside, mirrored, bounced);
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
    let is_flowing = dot(flow, flow) > 0.001;
    var normal = in.normal;
    // How uneven the surface is on a scale too small to see.
    var unevenness = 0.0;
    if is_surface {
        // Looking along the water, every pixel covers a long stretch of it.
        let blur = distance_to_water * 0.0011 / sqrt(max(abs(view.y), 0.04));
        // Ponds and puddles are sheltered, and the open sea isn't.
        let strength = mix(0.3, 1.0, in.deep) * min(0.55 + frame.wind * 0.075, 1.9);
        var waves: vec3<f32>;
        if is_flowing {
            waves = drifting_chop(in.position.xz, flow, blur, strength);
        } else {
            waves = chop(in.position.xz, blur, strength);
            waves += vec3<f32>(swell(in.position.xz).yz * in.deep, 0.0);
        }
        let ripple = rain_ripples(in.position.xz) * 0.16 * smoothstep(0.85, 1.0, in.daylight)
            / (1.0 + distance_to_water * 0.05);
        unevenness = waves.z;
        normal = normalize(vec3<f32>(ripple.x - waves.x, 1.0, ripple.y - waves.y));
    } else {
        // Falling water is full of lumps.
        let across = in.position.x + in.position.z;
        let q = vec2<f32>(across * 3.0, in.position.y * 1.1 + frame.time * 4.5);
        let lumps = vec2<f32>(value_noise(q), value_noise(q + 31.0)) - 0.5;
        normal = normalize(in.normal + vec3<f32>(lumps.x, lumps.y * 0.6, lumps.x) * 0.55);
        unevenness = 0.05;
    }
    let churn = churned(in.position);
    // Small steps between blocks shouldn't stand out on one big moving surface.
    let is_step = !is_surface && churn.z > 0.5;
    if is_step {
        normal = vec3<f32>(0.0, 1.0, 0.0);
    }
    let daylight = in.daylight * in.daylight;
    let from_below = select(dot(view, in.normal) > 0.0, view.y > 0.0, is_surface);
    if from_below {
        if is_surface {
            return vec4<f32>(seen_from_below(in.position, view, normal, uv, daylight), 1.0);
        }
        return vec4<f32>(color_at(uv + normal.xz * 0.02) * 0.92, 1.0);
    }

    // Look through the surface, bent by the waves, unless that would pick up
    // something standing in front of the water. Thin water hardly bends it at all.
    let thickness = distance(world_position(uv, depth_at(uv)), in.position);
    let bend = 0.17 * (1.0 - exp(-thickness * 0.5));
    var bent = uv + normal.xz * bend / (1.0 + distance_to_water * 0.1);
    var floor_position = world_position(bent, depth_at(bent));
    if distance(floor_position, frame.camera_position) < distance_to_water {
        bent = uv;
        floor_position = world_position(uv, depth_at(uv));
    }
    var through = color_at(bent);
    // Focused by the waves, and fading as the water gets deeper.
    let sunk = max(in.position.y - floor_position.y, 0.0);
    let focus = smoothstep(0.0, 0.8, sunk) * exp(-sunk * 0.14)
        * smoothstep(0.0, 0.15, frame.light_direction.y) * (1.0 - frame.cloudiness)
        * in.daylight * exp(-distance_to_water * 0.015);
    if focus > 0.01 {
        through *= 1.0 + (caustics(floor_position.xz) - 0.25) * 0.75 * focus;
    }

    // Water soaks up red light first, then green, and scatters a little blue back. Currents
    // carry some silt along.
    let shadow = surface_shadow(in.position, vec3<f32>(0.0, 1.0, 0.0))
        * smoothstep(0.0, 0.1, in.daylight);
    let depth = min(distance(floor_position, in.position), 60.0);
    let silty = select(0.0, 0.5 * length(flow), is_flowing);
    let soaked = mix(vec3<f32>(0.24, 0.088, 0.078), vec3<f32>(0.3, 0.2, 0.25), silty);
    let body = mix(vec3<f32>(0.012, 0.05, 0.066), vec3<f32>(0.042, 0.066, 0.05), silty);
    let lit = frame.ambient + frame.light_color * 0.3 * (0.3 + 0.7 * shadow);
    // Light shines through the thin tops of waves that stand against it.
    let against = pow(max(dot(view, frame.light_direction), 0.0), 3.0);
    let thin = clamp(length(normal.xz) * 2.2, 0.0, 1.0) * against * in.deep * shadow;
    let scattered = (body * lit + vec3<f32>(0.01, 0.09, 0.075) * frame.light_color * thin) * daylight;
    var color = through * exp(-depth * soaked) + scattered * (1.0 - exp(-depth * 0.17));

    if churn.x > 0.0 {
        let silt = vec3<f32>(0.2, 0.155, 0.1) * (frame.ambient + frame.light_color * (0.15 + 0.35 * shadow)) * daylight;
        // Where it's thin, the ground still shows through.
        color = mix(color, silt, churn.x * (0.45 + 0.5 * (1.0 - exp(-depth * 1.5))));
    }

    var bounce = reflect(view, normal);
    bounce.y = abs(bounce.y);
    bounce = normalize(bounce);
    // Rough water in the distance never turns into a perfect mirror.
    let spread = sqrt(unevenness);
    let facing = max(dot(-view, normal), 0.0);
    let fresnel = 0.02 + 0.98 * pow(1.0 - facing, 5.0 * exp(-2.69 * spread)) / (1.0 + 22.7 * pow(spread, 1.5));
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

    // Sun glitter: every wave that happens to face the right way flashes. Waves too small to
    // see spread it out into a wide, shining path.
    if is_surface {
        let halfway = normalize(frame.light_direction - view);
        let tilt = max(dot(halfway, normal), 0.001);
        let wide = 0.0011 + unevenness;
        let off = (1.0 - tilt * tilt) / (tilt * tilt);
        let share = exp(-off / (2.0 * wide)) / (6.2832 * wide * tilt * tilt * tilt * tilt);
        let mirror = 0.02 + 0.98 * pow(1.0 - max(dot(-view, halfway), 0.0), 5.0);
        let glitter = min(share * mirror / (4.0 * max(facing, 0.12)), 12.0);
        color += frame.light_color * glitter * shadow * (1.0 - 0.9 * frame.cloudiness)
            * smoothstep(0.0, 0.05, frame.light_direction.y);
    }

    let foam_light = (frame.ambient * daylight + frame.light_color * shadow * 0.45) * 0.85;
    var white = select(white_water(in.position, flow, is_surface), 0.0, is_step);
    if is_surface && !is_flowing {
        // Waves wash up and down the shore and leave foam behind.
        let place = in.position.xz;
        let wash = 0.5 + 0.5 * sin(frame.time * 0.9 + value_noise(place * 0.22) * 9.0);
        let close = 1.0 - smoothstep(0.12, 0.5 + 0.55 * wash, in.deep * 6.0);
        let shore = lace(place * 1.25, close * (0.4 + 0.22 * wash));
        // Whitecaps on the open sea, once the wind is strong enough.
        // They break along the tops of the long waves.
        let crest = swell(place).x / min(0.018 + frame.wind * 0.0065, 0.15);
        let caps = smoothstep(9.0, 22.0, frame.wind) * in.deep * smoothstep(0.1, 1.7, crest)
            * smoothstep(0.35, 0.75, value_noise(place * vec2<f32>(0.13, 0.27) - frame.time * vec2<f32>(0.3, 0.2)));
        white = max(shore * 0.7, lace(place * 1.1, caps * 0.95) * 0.8);
        white *= 1.0 / (1.0 + distance_to_water * 0.006);
    }
    white = max(white * (1.0 - churn.z), churn.y * 0.85);
    color = mix(color, foam_light, white);

    return vec4<f32>(add_fog(color, in.position, in.daylight), 1.0);
}
