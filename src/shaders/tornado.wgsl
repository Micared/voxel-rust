// Draws a tornado as real, turning cloud: a funnel that hangs from a lowered patch of cloud,
// and a skirt of dust or spray where it touches down. Follows the view through all of it and
// adds up the light. Gives that light, and in alpha how much it hides.

fn hash_3d(p: vec3<f32>) -> f32 {
    var q = fract(p * 0.1031);
    q += dot(q, q.zyx + 31.32);
    return fract((q.x + q.y) * q.z);
}

fn noise_3d(p: vec3<f32>) -> f32 {
    let cell = floor(p);
    let f = fract(p);
    let t = f * f * (3.0 - 2.0 * f);
    let o = vec2<f32>(0.0, 1.0);
    let low = mix(
        mix(hash_3d(cell), hash_3d(cell + o.yxx), t.x),
        mix(hash_3d(cell + o.xyx), hash_3d(cell + o.yyx), t.x),
        t.y,
    );
    let high = mix(
        mix(hash_3d(cell + o.xxy), hash_3d(cell + o.yxy), t.x),
        mix(hash_3d(cell + o.xyy), hash_3d(cell + o.yyy), t.x),
        t.y,
    );
    return mix(low, high, t.z);
}

fn turned(p: vec2<f32>, angle: f32) -> vec2<f32> {
    let c = cos(angle);
    let s = sin(angle);
    return vec2<f32>(c * p.x - s * p.y, s * p.x + c * p.y);
}

// Height of the whole thing, up to just inside the clouds.
fn funnel_height() -> f32 {
    return max(CLOUD_BASE + 8.0 - frame.tornado.y, 80.0);
}

// Where the middle is at some height from 0 to 1, compared to where it touches the ground. It
// leans, and winds about more as it dies.
fn spine(h: f32) -> vec2<f32> {
    let age = frame.tornado_look.x;
    let seed = frame.tornado_look.y;
    let rope = frame.tornado_look.z;
    let sway = vec2<f32>(
        sin(age * 0.33 + h * 3.4 + seed) - sin(age * 0.33 + seed),
        cos(age * 0.27 + h * 2.9 + seed) - cos(age * 0.27 + seed),
    );
    let lean = vec2<f32>(cos(seed), sin(seed)) * 24.0 * h * h;
    return sway * (5.0 + 13.0 * rope) + lean;
}

// Which part of it is the cloud on top, from 0 to 1.
fn cloud_share(h: f32) -> f32 {
    return smoothstep(0.68, 0.92, h);
}

fn funnel_radius(h: f32) -> f32 {
    let strength = frame.tornado.w;
    let rope = frame.tornado_look.z;
    // It grows down out of the cloud, and lifts off again at the end.
    let tip = 0.95 - 1.35 * smoothstep(0.0, 0.8, strength);
    let reached = smoothstep(tip, tip + 0.3, h);
    let pipe = (5.6 + 19.0 * pow(h, 1.15)) * mix(0.4, 1.0, strength) * (1.0 - 0.45 * rope) * reached;
    let flare = smoothstep(0.62, 1.0, h);
    return pipe + 62.0 * flare * flare * smoothstep(0.0, 0.35, strength);
}

struct Whirl {
    funnel: f32,
    dust: f32,
    // Uneven patches, from 0 to 1.
    grain: f32,
    // Direction away from the middle.
    outward: vec2<f32>,
}

fn whirl_at(p: vec3<f32>, h: f32, offset: vec2<f32>, radius: f32) -> Whirl {
    var whirl: Whirl;
    let age = frame.tornado_look.x;
    let y = p.y - frame.tornado.y;
    let d = max(length(offset), 0.01);
    whirl.outward = offset / d;
    whirl.grain = 0.5;
    let share = cloud_share(h);
    if d < radius * 1.45 {
        // The pattern is wound around the funnel, and streams upwards as it turns.
        var n = 0.5;
        if share < 1.0 {
            let q = turned(offset, age * 2.7 + y * 0.075);
            n = noise_3d(vec3<f32>(q.x * 0.3, y * 0.055 - age * 0.7, q.y * 0.3)) * 0.6
                + noise_3d(vec3<f32>(q.x * 0.85, y * 0.17 - age * 1.5, q.y * 0.85)) * 0.4;
        }
        if share > 0.0 {
            // The cloud above turns much more slowly, in bands that spiral inwards.
            let q = turned(offset, age * 0.32 + log(d + 6.0) * 1.7);
            let broad = noise_3d(vec3<f32>(q.x * 0.055, y * 0.07, q.y * 0.055)) * 0.55
                + noise_3d(vec3<f32>(q.x * 0.15, y * 0.13 - age * 0.12, q.y * 0.15)) * 0.3
                + noise_3d(vec3<f32>(q.x * 0.4, y * 0.3, q.y * 0.4)) * 0.15;
            n = mix(n, broad, share);
        }
        let edge = 1.0 - d / max(radius, 0.01) + (n - 0.5) * mix(0.6, 1.3, share);
        whirl.funnel = smoothstep(0.0, mix(0.22, 0.4, share), edge) * (1.0 - smoothstep(0.98, 1.05, h));
        whirl.grain = n;
    }
    let touching = smoothstep(0.55, 0.95, frame.tornado.w);
    if y < 34.0 && d < 32.0 && touching > 0.0 {
        let q = turned(offset, age * 1.9 + d * 0.13);
        let n = noise_3d(vec3<f32>(q.x * 0.17, y * 0.16 - age * 1.0, q.y * 0.17)) * 0.6
            + noise_3d(vec3<f32>(q.x * 0.5, y * 0.45 - age * 1.9, q.y * 0.5)) * 0.4;
        // Thrown outwards low down, and drawn in further up.
        let reach = 16.0 + 14.0 * exp(-y * 0.1);
        let body = (1.0 - smoothstep(reach * 0.35, reach, d)) * exp(-max(y, 0.0) * 0.075)
            * (1.0 - smoothstep(16.0, 33.0, y));
        whirl.dust = clamp(body * 2.4, 0.0, 1.0) * smoothstep(0.27, 0.6, n + body * 0.15) * touching;
        if whirl.funnel < 0.1 {
            whirl.grain = n;
        }
    }
    return whirl;
}

@fragment
fn fs_tornado(in: Fullscreen) -> @location(0) vec4<f32> {
    let eye = frame.camera_position;
    let depth = depth_at(in.uv);
    let seen = world_position(in.uv, depth) - eye;
    let direction = normalize(seen);
    var limit = 1000.0;
    if depth < 1.0 {
        limit = length(seen);
    }

    // Only the part of the view inside a big upright cylinder matters.
    let height = funnel_height();
    let across = eye.xz - frame.tornado.xz;
    let a = max(dot(direction.xz, direction.xz), 0.00001);
    let b = dot(across, direction.xz);
    let c = dot(across, across) - 130.0 * 130.0;
    let inside = b * b - a * c;
    if inside <= 0.0 {
        discard;
    }
    let slant = select(direction.y, 0.0001, abs(direction.y) < 0.0001);
    let to_ground = (frame.tornado.y - 1.0 - eye.y) / slant;
    let to_top = (frame.tornado.y + height * 1.05 - eye.y) / slant;
    var t = max(max((-b - sqrt(inside)) / a, min(to_ground, to_top)), 0.0);
    let end = min(min((-b + sqrt(inside)) / a, max(to_ground, to_top)), limit);
    if t >= end {
        discard;
    }
    t += fract(52.9829189 * fract(dot(in.position.xy, vec2<f32>(0.06711056, 0.00583715)))) * 1.2;

    // Thick cloud is gray, whatever colour the sky is.
    let gray = vec3<f32>(dot(frame.ambient, vec3<f32>(0.21, 0.72, 0.07)));
    let ambient = mix(frame.ambient, gray * vec3<f32>(0.96, 1.0, 1.02), 0.8);
    let at_sea = frame.tornado_look.w;
    let soil = mix(vec3<f32>(0.5, 0.37, 0.24), vec3<f32>(0.85, 0.9, 0.93), at_sea);
    var light = vec3<f32>(0.0);
    var through = 1.0;
    var middle = 0.0;
    for (var i = 0; i < 96 && t < end; i++) {
        let p = eye + direction * t;
        let y = p.y - frame.tornado.y;
        let h = clamp(y / height, 0.0, 1.05);
        let offset = p.xz - frame.tornado.xz - spine(h);
        let d = length(offset);
        let radius = funnel_radius(h);
        var reach = radius * 1.45;
        if y < 34.0 {
            reach = max(reach, 27.0);
        }
        if d > reach {
            // Nothing here yet, so take bigger steps.
            t += max((d - reach) * 0.55, 1.2);
            continue;
        }
        let step = clamp(radius * 0.13, 0.7, 4.0);
        let whirl = whirl_at(p, h, offset, radius);
        let share = cloud_share(h);
        let thick = whirl.funnel * mix(0.6, 0.12, share) + whirl.dust * 0.34;
        if thick > 0.002 {
            // One side catches the sun, and hollows in the cloud stay dark.
            let facing = 0.5 + 0.5 * dot(vec3<f32>(whirl.outward.x, 0.0, whirl.outward.y), frame.light_direction);
            let hollow = 0.3 + 1.0 * smoothstep(0.25, 0.75, whirl.grain);
            let cloud_light = ambient * (0.2 + 0.26 * facing + 0.1 * h) * hollow
                + frame.light_color * 0.2 * facing * facing * hollow * (1.0 - 0.75 * share);
            let dust_light = ambient * (0.35 + 0.45 * facing) * hollow
                + frame.light_color * 0.25 * facing * hollow;
            // It carries soil up with it.
            let stain = mix(vec3<f32>(0.92, 0.93, 0.93), soil, 0.75 * (1.0 - smoothstep(0.0, 0.3, h)));
            let dustiness = whirl.dust * 0.34 / thick;
            let color = mix(cloud_light * stain, dust_light * soil, dustiness);
            let blocked = 1.0 - exp(-thick * step);
            light += color * blocked * through;
            middle += t * blocked * through;
            through *= 1.0 - blocked;
            if through < 0.02 {
                break;
            }
        }
        t += step;
    }
    let hidden = 1.0 - through;
    if hidden < 0.003 {
        discard;
    }
    let color = add_fog(light / hidden, eye + direction * (middle / hidden), 1.0);
    return vec4<f32>(color * hidden, hidden);
}
