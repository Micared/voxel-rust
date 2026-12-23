const CLOUD_HEIGHT: f32 = 260.0;

// How quickly fog and dust hide things, per block, and how many blocks further up there's only
// a third of them left.
const FOG_DENSITY: f32 = 0.05;
const DUST_DENSITY: f32 = 0.045;
const FOG_HEIGHT: f32 = 11.0;
const DUST_HEIGHT: f32 = 45.0;

// Average share of a layer between two heights, which are measured from its base.
fn layer_between(from_height: f32, to_height: f32, scale: f32) -> f32 {
    let a = max(from_height, 0.0) / scale;
    let b = max(to_height, 0.0) / scale;
    if abs(b - a) < 0.01 {
        return exp(-a);
    }
    return (exp(-a) - exp(-b)) / (b - a);
}

// Hides something behind the fog and dust in front of it, given how much there is of each.
fn add_murk(color: vec3<f32>, fog: f32, dust: f32) -> vec3<f32> {
    let total = fog + dust;
    if total <= 0.0001 {
        return color;
    }
    let brightness = dot(frame.ambient, vec3<f32>(0.21, 0.72, 0.07));
    let fog_color = frame.ambient * 1.25 + frame.light_color * 0.2;
    let dust_color = vec3<f32>(1.0, 0.68, 0.36) * (brightness * 1.15 + frame.light_color * 0.22);
    return mix((fog_color * fog + dust_color * dust) / total, color, exp(-total));
}

// The fog and dust between the camera and the sky.
fn sky_murk(direction: vec3<f32>) -> vec2<f32> {
    let height = max(frame.camera_position.y - frame.fog_base, 0.0);
    let slant = 1.0 / max(direction.y, 0.03);
    return vec2<f32>(
        frame.fog * FOG_DENSITY * FOG_HEIGHT * exp(-height / FOG_HEIGHT),
        frame.dust * DUST_DENSITY * DUST_HEIGHT * exp(-height / DUST_HEIGHT),
    ) * slant;
}

// Colour of clear sky, without the sun itself.
fn clear_sky(direction: vec3<f32>) -> vec3<f32> {
    let sun_height = frame.sun_direction.y;
    let day = smoothstep(-0.18, 0.2, sun_height);
    let up = max(direction.y, 0.0);
    let toward_sun = max(dot(direction, frame.sun_direction), 0.0);

    let zenith = mix(vec3<f32>(0.002, 0.004, 0.012), vec3<f32>(0.09, 0.3, 0.95), day);
    let horizon = mix(vec3<f32>(0.007, 0.012, 0.028), vec3<f32>(0.72, 1.05, 1.5), day);
    var color = mix(horizon, zenith, pow(up, 0.5));

    // Sunrise and sunset glow, strongest near the horizon on the sun's side.
    let dusk = exp(-pow(sun_height * 5.0, 2.0));
    let glow = dusk * pow(1.0 - up, 2.5) * (0.3 + 0.7 * pow(toward_sun, 2.0));
    color = mix(color, vec3<f32>(1.7, 0.5, 0.12), glow * 0.92);
    // Haze lit up around the sun.
    let haze = smoothstep(-0.12, 0.1, sun_height) * pow(toward_sun, 14.0);
    let haze_color = mix(vec3<f32>(1.0, 0.45, 0.14), vec3<f32>(1.0, 0.86, 0.66),
        smoothstep(0.05, 0.45, sun_height));
    color += haze_color * haze * 0.6;
    // A closed layer of cloud hides all of that, and is brightest overhead.
    let overcast = frame.ambient * (0.95 + 0.25 * up);
    let murk = sky_murk(direction);
    return add_murk(mix(color, overcast, frame.cloudiness * 0.95), murk.x, murk.y);
}

fn add_clouds(direction: vec3<f32>, sky: vec3<f32>) -> vec3<f32> {
    if direction.y < 0.02 || frame.camera_position.y > CLOUD_HEIGHT - 5.0 {
        return sky;
    }
    let distance = (CLOUD_HEIGHT - frame.camera_position.y) / direction.y;
    let p = (frame.camera_position.xz + direction.xz * distance) * 0.0042
        + frame.cloud_drift;
    let thickness = fractal_noise(p);
    let cover = smoothstep(0.47 - 0.35 * frame.cloudiness, 0.72 - 0.1 * frame.cloudiness, thickness);
    // Thinner cloud on the sun's side means more light gets in.
    let sunward = fractal_noise(p + frame.light_direction.xz * 0.18);
    let lit = clamp(0.55 + (thickness - sunward) * 2.8, 0.1, 1.0);
    let color = frame.ambient * 0.85 + frame.light_color * 0.3 * lit;
    return mix(sky, color, cover * 0.9 * smoothstep(0.02, 0.25, direction.y));
}

const CLOUD_BASE: f32 = 225.0;
const CLOUD_TOP: f32 = 285.0;
const CLOUD_STEPS: i32 = 20;

// How thick the cloud is at a point, from 0 to 1.
fn cloud_density(p: vec3<f32>) -> f32 {
    let height = (p.y - CLOUD_BASE) / (CLOUD_TOP - CLOUD_BASE);
    if height < 0.0 || height > 1.0 {
        return 0.0;
    }
    // This is `fractal_noise`, but it stops once even the finest detail couldn't make
    // the cloud thick enough to see.
    let lowest_edge = 0.5 - 0.36 * frame.cloudiness + 0.2 * height * height;
    var q = p.xz * 0.0042 + frame.cloud_drift;
    var thickness = 0.0;
    var amplitude = 0.5;
    for (var i = 0; i < 5; i++) {
        thickness += value_noise(q) * amplitude;
        if thickness + amplitude <= lowest_edge {
            return 0.0;
        }
        amplitude *= 0.5;
        q = mat2x2<f32>(1.6, 1.2, -1.2, 1.6) * q + 17.3;
    }
    // Billows that change with height, so the sides aren't straight walls.
    let billow = value_noise(p.xz * 0.045 + vec2<f32>(p.y * 0.05, -p.y * 0.035));
    let edge = lowest_edge + billow * 0.09;
    return smoothstep(0.0, 0.16, thickness - edge) * smoothstep(0.0, 0.12, height);
}

// Clouds with real depth, for looking at directly. Follows the view through the cloud
// layer and adds up the light that each step sends back. Gives that light, and in alpha
// how much of the sky still shows through.
fn deep_clouds(direction: vec3<f32>, pixel: vec2<f32>) -> vec4<f32> {
    let eye = frame.camera_position;
    if abs(direction.y) < 0.02 {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let to_base = (CLOUD_BASE - eye.y) / direction.y;
    let to_top = (CLOUD_TOP - eye.y) / direction.y;
    let start = max(min(to_base, to_top), 0.0);
    let end = min(max(to_base, to_top), start + 420.0);
    if end <= start {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let step = (end - start) / f32(CLOUD_STEPS);
    let jitter = fract(52.9829189 * fract(dot(pixel, vec2<f32>(0.06711056, 0.00583715))));
    // Thin edges light up when the sun is behind them.
    let toward = max(dot(direction, frame.light_direction), 0.0);
    let silver = 0.55 + 1.1 * pow(toward, 8.0);

    var light = vec3<f32>(0.0);
    var through = 1.0;
    for (var i = 0; i < CLOUD_STEPS; i++) {
        let p = eye + direction * (start + (f32(i) + jitter) * step);
        let density = cloud_density(p);
        if density > 0.01 {
            let shade = exp(-1.9 * cloud_density(p + frame.light_direction * 16.0));
            let height = (p.y - CLOUD_BASE) / (CLOUD_TOP - CLOUD_BASE);
            let lit = frame.ambient * (0.62 + 0.4 * height) + frame.light_color * 0.55 * shade * silver;
            let blocked = 1.0 - exp(-density * step * 0.07);
            light += lit * blocked * through;
            through *= 1.0 - blocked;
            if through < 0.02 {
                break;
            }
        }
    }
    let nearness = smoothstep(0.02, 0.2, abs(direction.y));
    // Fog and dust are in front of the clouds.
    let murk = sky_murk(direction);
    let seen = nearness * exp(-murk.x - murk.y);
    return vec4<f32>(light * seen, mix(1.0, through, seen));
}

// Fades distant things into the sky, which also hides the edge of the world. Without
// daylight, the air nearby has nothing to glow with.
fn add_fog(color: vec3<f32>, position: vec3<f32>, daylight: f32) -> vec3<f32> {
    // Under water, the last step adds murk instead.
    if frame.underwater > 0.5 {
        return color;
    }
    let offset = position - frame.camera_position;
    let distance = length(offset.xz);
    let end = frame.view_distance;
    let haze = 1.0 - exp(-length(offset) * (0.0009 + 0.0065 * frame.precipitation));
    let far = 1.0 - exp(-pow(distance / (end * 0.72), 3.0));
    let edge = smoothstep(end * 0.8, end * 0.97, distance);
    let direction = normalize(vec3<f32>(offset.x, max(offset.y, 0.0) + 0.001, offset.z));
    let glow = max(daylight, smoothstep(80.0, 180.0, distance));
    let sky = clear_sky(direction);
    let hazy = mix(color, sky, max(haze, far) * glow);
    let heights = vec2<f32>(frame.camera_position.y, position.y) - frame.fog_base;
    let murk = length(offset) * glow;
    let murky = add_murk(
        hazy,
        murk * frame.fog * FOG_DENSITY * layer_between(heights.x, heights.y, FOG_HEIGHT),
        murk * frame.dust * DUST_DENSITY * layer_between(heights.x, heights.y, DUST_HEIGHT),
    );
    return mix(murky, sky, edge);
}

// How much sunlight reaches one point in a shadow map.
fn sample_shadow(cascade: i32, uv: vec2<f32>, depth: f32) -> f32 {
    return textureSampleCompareLevel(shadow_maps, shadow_sampler, uv, cascade, depth);
}

// How much sunlight reaches a surface, from 0 to 1, with soft edges.
fn surface_shadow(position: vec3<f32>, normal: vec3<f32>) -> f32 {
    for (var i = 0; i < 3; i++) {
        // Sampling slightly off the surface stops it from shadowing itself.
        let start = position + normal * (frame.cascade_texels[i] * 1.6 + 0.01);
        let p = (frame.cascades[i] * vec4<f32>(start, 1.0)).xyz;
        if all(abs(p.xy) < vec2<f32>(0.98)) && p.z < 1.0 {
            let uv = p.xy * vec2<f32>(0.5, -0.5) + 0.5;
            var total = 0.0;
            for (var y = -1; y <= 1; y++) {
                for (var x = -1; x <= 1; x++) {
                    let offset = vec2<f32>(f32(x), f32(y)) * 1.2 / 2048.0;
                    total += sample_shadow(i, uv + offset, p.z - 0.0002);
                }
            }
            return total / 9.0;
        }
    }
    return 1.0;
}

// How far light shafts are followed, in blocks.
const SHAFT_DISTANCE: f32 = 150.0;
