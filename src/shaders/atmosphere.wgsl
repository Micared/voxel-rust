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

// Distance from the middle of a tropical storm to its strongest wind. Matches cyclones.rs.
const EYE_WALL: f32 = 70.0;

// From 0 for a ragged tropical storm to 1 for a hurricane with an eye. Matches cyclones.rs.
fn storm_form() -> f32 {
    return smoothstep(0.5, 0.68, frame.storm_strength);
}

// What a tropical storm does to the clouds somewhere.
struct Swirl {
    // How much it takes over from other clouds.
    share: f32,
    // From 0 between the bands to 1 in the middle of one.
    band: f32,
    // Distance from the middle, in widths of the eye.
    distance: f32,
    // The place that the clouds here came from, before the storm wound them up.
    origin: vec2<f32>,
}

fn swirl_at(p: vec2<f32>) -> Swirl {
    var swirl: Swirl;
    if frame.storm_strength <= 0.01 {
        return swirl;
    }
    let offset = p - frame.storm_center;
    let d = max(length(offset) / EYE_WALL, 0.02);
    swirl.distance = d;
    swirl.share = smoothstep(0.0, 0.5, frame.storm_strength) * (1.0 - smoothstep(5.5, 9.0, d));
    // The same spiral as the rain in cyclones.rs.
    let form = storm_form();
    let angle = atan2(offset.y, offset.x) * frame.storm_hand + 0.5 * frame.storm_turn;
    let tight = 0.5 + 0.5 * sin(2.0 * (angle + 2.5 * log(d)));
    let side = 0.5 + 0.5 * offset.x / max(length(offset), 0.01);
    let loose = (0.5 + 0.5 * sin(angle + 1.1 * log(d))) * (0.35 + 0.65 * side);
    swirl.band = mix(loose, tight, form);
    let turn = mix(1.1, 2.5, form) * log(d) + 0.5 * frame.storm_turn;
    let c = cos(turn * frame.storm_hand);
    let s = sin(turn * frame.storm_hand);
    swirl.origin = vec2<f32>(c * offset.x - s * offset.y, s * offset.x + c * offset.y);
    return swirl;
}

// How much of the sky in some direction is hidden by the wall of cloud around a tropical
// storm, which can be seen from far away.
fn storm_bank(direction: vec3<f32>) -> f32 {
    if frame.storm_strength <= 0.01 {
        return 0.0;
    }
    let offset = frame.storm_center - frame.camera_position.xz;
    let distance = length(offset);
    let along = max(length(direction.xz), 0.001);
    let facing = dot(direction.xz / along, offset / max(distance, 1.0));
    let radius = 300.0;
    let share = min(distance, radius) / max(distance, radius);
    let side = sqrt(max(1.0 - share * share, 0.0));
    let edge = select(-1.6 * side, side, distance > radius);
    // Ragged at the top, and turning slowly.
    let spin = frame.time * 0.03 * frame.storm_hand;
    let h = direction.xz / along;
    let turned = vec2<f32>(cos(spin) * h.x + sin(spin) * h.y, cos(spin) * h.y - sin(spin) * h.x);
    let ragged = fractal_noise(turned * 5.0 + direction.y * 3.0);
    let form = storm_form();
    // Tropical storms are lower, with gaps between their towers.
    let top = min(230.0 / max(distance - 130.0, 1.0), 1.5)
        * mix(1.5 * ragged * ragged + 0.12, 0.65 + 0.7 * ragged, form);
    let slope = direction.y / along;
    return smoothstep(0.0, 0.5, frame.storm_strength) * mix(0.7, 1.0, form)
        * smoothstep(edge - 0.3, edge + 0.12, facing + (ragged - 0.5) * 0.2)
        * (1.0 - smoothstep(top * 0.55, top, slope))
        * (1.0 - smoothstep(900.0, 1500.0, distance));
}

// Colour of clear sky, without the sun itself.
fn clear_sky(direction: vec3<f32>) -> vec3<f32> {
    let sun_height = frame.sun_direction.y;
    // Blurred days have their nights mixed in.
    let day = smoothstep(-0.18, 0.2, sun_height) * (1.0 - 0.4 * frame.day_blur);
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
    let haze = smoothstep(-0.12, 0.1, sun_height) * pow(toward_sun, 14.0)
        * (1.0 - frame.day_blur);
    let haze_color = mix(vec3<f32>(1.0, 0.45, 0.14), vec3<f32>(1.0, 0.86, 0.66),
        smoothstep(0.05, 0.45, sun_height));
    color += haze_color * haze * 0.6;
    // A red giant hardly has any blue light for the air to scatter.
    color *= mix(vec3<f32>(1.0), vec3<f32>(1.35, 0.4, 0.16), frame.star);
    // On other planets the air has a colour of its own.
    let own = dot(color, vec3<f32>(0.3, 0.5, 0.2)) * frame.air.rgb * 1.2;
    color = mix(color, own, 0.8 * frame.leaves.w) * mix(vec3<f32>(1.0), frame.sunlight.rgb, 0.6);
    // Without air, the sky is black even by day.
    let left = mix(air_left(), frame.air.w, smoothstep(0.03, -0.16, direction.y));
    color *= mix(0.0012, 1.0, left);
    // A closed layer of cloud hides all of that, and is brightest overhead.
    let overcast = frame.ambient * (0.95 + 0.25 * up);
    color = mix(color, overcast, frame.cloudiness * 0.95);
    let bank = storm_bank(direction);
    if bank > 0.0 {
        let gray = dot(frame.ambient, vec3<f32>(0.21, 0.72, 0.07));
        let streaks = 0.75 + 0.5 * value_noise(vec2<f32>(dot(direction.xz, vec2<f32>(5.0, 3.0)), up * 9.0));
        // Darkest at the bottom, where the rain is.
        let tint = mix(vec3<f32>(0.66, 0.7, 0.75), vec3<f32>(0.42, 0.5, 0.53), storm_form());
        let wall = gray * tint * streaks * (0.8 + 0.9 * up);
        color = mix(color, wall, bank * 0.93);
    }
    let murk = sky_murk(direction);
    return add_murk(color, murk.x, murk.y);
}

fn add_clouds(direction: vec3<f32>, sky: vec3<f32>) -> vec3<f32> {
    if direction.y < 0.02 || frame.camera_position.y > CLOUD_HEIGHT - 5.0 || frame.heavens.w > 0.5 {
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
// The clouds of a hurricane hang lower, which takes a closer look.
const STORM_STEPS: i32 = 30;

fn cloud_base() -> f32 {
    return CLOUD_BASE - (12.0 * smoothstep(0.0, 0.4, frame.storm_strength) + 43.0 * storm_form())
        * (1.0 - smoothstep(300.0, 700.0, distance(frame.storm_center, frame.camera_position.xz)));
}
// The same where a tropical storm winds the clouds up into bands around a clear eye.
fn storm_density(p: vec3<f32>, height: f32, swirl: Swirl) -> f32 {
    let d = swirl.distance;
    let wall = exp(-(d - 1.0) * (d - 1.0) * 1.6);
    // The eye gets wider towards the top, like a stadium.
    let eye = 1.0 - smoothstep(0.45 + 0.3 * height, 0.7 + 0.45 * height, d);
    let form = storm_form();
    // Without an eye there's a shapeless heap of thunder clouds in the middle instead.
    let heap = exp(-d * d * 0.35);
    let loose_edge = 0.47 - 0.26 * swirl.band - 0.2 * heap + 0.12 * height;
    let tight_edge = 0.4 - 0.3 * swirl.band - 0.35 * wall + 1.3 * eye;
    let storm_edge = mix(loose_edge, tight_edge, form);
    let usual_edge = 0.5 - 0.36 * frame.cloudiness + 0.2 * height * height;
    var thickness = fractal_noise(swirl.origin * 0.013);
    if swirl.share < 1.0 {
        thickness = mix(fractal_noise(p.xz * 0.0042 + frame.cloud_drift), thickness, swirl.share);
    }
    // Ragged scraps hang down from the base.
    let billow = value_noise(p.xz * 0.045 + vec2<f32>(p.y * 0.05, -p.y * 0.035));
    let edge = mix(usual_edge, storm_edge, swirl.share) + billow * 0.12;
    return smoothstep(0.0, 0.16, thickness - edge) * smoothstep(0.0, 0.25, height + billow * 0.1);
}

// How thick the cloud is at a point, from 0 to 1.
fn cloud_density(p: vec3<f32>) -> f32 {
    let base = cloud_base();
    let height = (p.y - base) / (CLOUD_TOP - base);
    if height < 0.0 || height > 1.0 {
        return 0.0;
    }
    let swirl = swirl_at(p.xz);
    if swirl.share > 0.0 {
        return storm_density(p, height, swirl);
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
    if abs(direction.y) < 0.02 || frame.heavens.w > 0.5 {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let base = cloud_base();
    let to_base = (base - eye.y) / direction.y;
    let to_top = (CLOUD_TOP - eye.y) / direction.y;
    let start = max(min(to_base, to_top), 0.0);
    let end = min(max(to_base, to_top), start + 420.0);
    if end <= start {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let steps = select(CLOUD_STEPS, STORM_STEPS, frame.storm_strength > 0.01);
    let step = (end - start) / f32(steps);
    let jitter = fract(52.9829189 * fract(dot(pixel, vec2<f32>(0.06711056, 0.00583715))));
    // Thin edges light up when the sun is behind them.
    let toward = max(dot(direction, frame.light_direction), 0.0);
    let silver = 0.55 + 1.1 * pow(toward, 8.0);

    var light = vec3<f32>(0.0);
    var through = 1.0;
    for (var i = 0; i < steps; i++) {
        let p = eye + direction * (start + (f32(i) + jitter) * step);
        let density = cloud_density(p);
        if density > 0.01 {
            let shade = exp(-1.9 * cloud_density(p + frame.light_direction * 16.0));
            let height = (p.y - base) / (CLOUD_TOP - base);
            var lit = frame.ambient * (0.62 + 0.4 * height) + frame.light_color * 0.55 * shade * silver;
            let swirl = swirl_at(p.xz);
            if swirl.share > 0.0 {
                // Thick bands let little light through, and streaks show which way it turns.
                let streaks = fractal_noise(swirl.origin * 0.03);
                let tight = (0.52 + 0.55 * height) * (1.2 - 0.6 * swirl.band) * (0.35 + 1.4 * streaks);
                let loose = (0.72 + 0.4 * height) * (1.1 - 0.3 * swirl.band);
                let dark = mix(loose, tight, storm_form());
                lit *= mix(1.0, dark, swirl.share);
            }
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
    let haze = air_left() * (1.0 - exp(-length(offset) * (0.0009 + 0.0065 * frame.precipitation + 0.006 * frame.menace)));
    let far = 1.0 - exp(-pow(distance / (end * 0.72), 3.0));
    let edge = smoothstep(end * 0.8, end * 0.97, distance);
    let above = smoothstep(290.0, 410.0, frame.camera_position.y);
    let direction = normalize(vec3<f32>(offset.x, mix(max(offset.y, 0.0) + 0.001, offset.y, above), offset.z));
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
