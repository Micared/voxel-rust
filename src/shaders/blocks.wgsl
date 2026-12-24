// Set on the texture number of things that glint. Matches textures.rs.
const GLINTS: u32 = 512u;
// Set on gray pictures that get a colour of their own.
const TINTED: u32 = 1024u;

// Numbers of pictures in textures.rs.
const WATER: u32 = 14u;
const ICE: u32 = 33u;

// Whether a picture shows something green that grows, by its number in textures.rs.
fn is_plant(layer: u32) -> bool {
    return layer < 4u || (layer >= 10u && layer <= 13u) || layer == 15u || layer == 16u;
}

// A colour from its hue, and its strength and lightness squeezed into one number.
fn tint_of(hue: f32, packed: f32) -> vec3<f32> {
    let level = round(packed * 255.0);
    let strength = floor(level / 16.0) / 15.0;
    let light = (level % 16.0) / 15.0;
    let wave = clamp(abs(fract(hue + vec3<f32>(0.0, 2.0 / 3.0, 1.0 / 3.0)) * 6.0 - 3.0) - 1.0, vec3<f32>(0.0), vec3<f32>(1.0));
    let color = light + strength * min(light, 1.0 - light) * (2.0 * wave - 1.0);
    return pow(color, vec3<f32>(2.0));
}

struct BlockVertex {
    @builtin(position) clip: vec4<f32>,
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    // Texture number and flags.
    @location(3) @interpolate(flat) texture: u32,
    @location(4) openness: f32,
    @location(5) daylight: f32,
    @location(6) glow: f32,
    @location(7) heat: f32,
    @location(8) gleam: f32,
}

@vertex
fn vs_block(
    @location(0) position: vec3<f32>,
    // Direction, and then heat.
    @location(1) normal: vec4<f32>,
    // Position on the texture, openness and daylight.
    @location(2) surface: vec4<f32>,
    @location(3) texture: u32,
    // Light from lava and from crystals.
    @location(4) glow: vec2<f32>,
) -> BlockVertex {
    var out: BlockVertex;
    out.position = sway(position, texture, frame.time, frame.wind);
    out.clip = frame.view_projection * vec4<f32>(out.position, 1.0);
    out.normal = normal.xyz;
    out.uv = surface.xy;
    out.texture = texture;
    out.openness = surface.z;
    out.daylight = surface.w;
    out.glow = glow.x;
    out.heat = normal.w;
    out.gleam = glow.y;
    return out;
}

// A warm lantern carried by the viewer, which only shows where daylight is missing.
fn lantern(position: vec3<f32>, normal: vec3<f32>, daylight: f32) -> vec3<f32> {
    let offset = frame.camera_position - position;
    let distance = length(offset);
    let facing = 0.3 + 0.7 * max(dot(normal, offset / max(distance, 0.001)), 0.0);
    let dark = (1.0 - daylight) * (1.0 - daylight);
    let light = vec3<f32>(1.0, 0.77, 0.54) * 1.4 * facing / (1.0 + distance * distance * 0.012);
    // A trace of light everywhere keeps the shapes of large caverns visible.
    return (light + vec3<f32>(0.018, 0.021, 0.028)) * dark / exposure();
}

// Ice is clear enough to see cracks and bubbles inside, which slide past behind its smooth face.
fn icy(color: vec3<f32>, position: vec3<f32>, normal: vec3<f32>, view: vec3<f32>, light: vec3<f32>, direct: vec3<f32>, open: f32) -> vec3<f32> {
    let inside = refract(view, normal, 1.0 / 1.31);
    let deep = max(-dot(inside, normal), 0.2);
    var total = 0.0;
    for (var i = 1; i <= 3; i++) {
        let p = position + inside / deep * 0.16 * f32(i);
        // The two directions along this face.
        var q = p.xz;
        if abs(normal.x) > 0.5 {
            q = p.zy;
        } else if abs(normal.z) > 0.5 {
            q = p.xy;
        }
        let bend = vec2<f32>(value_noise(q * 1.7), value_noise(q * 1.7 + 9.0));
        let crack = pow(web(q * 0.55 + bend * 0.8 + f32(i) * 5.3, 0.0), 14.0);
        let bubble = smoothstep(0.83, 0.9, value_noise(q * 9.0 + f32(i) * 17.0)) * 0.3;
        total += (crack * 0.75 + bubble) / f32(i);
    }
    // From far away they're too small to see one by one.
    total = mix(0.12, total, exp(-distance(position, frame.camera_position) * 0.045));
    let clear = mix(color, vec3<f32>(0.1, 0.3, 0.42) * light, 0.55);
    let cracked = clear + vec3<f32>(0.5, 0.62, 0.68) * light * total * 0.5;
    // Skates, wind and thaw leave it slightly uneven.
    let ground = position.xz * 2.3 + position.y;
    let uneven = (vec2<f32>(value_noise(ground), value_noise(ground + 40.0)) - 0.5) * 0.05;
    let face = normalize(normal + vec3<f32>(uneven.x, 0.0, uneven.y));
    let bounce = reflect(view, face);
    let fresnel = 0.03 + 0.97 * pow(1.0 - max(dot(-view, face), 0.0), 5.0);
    let shine = direct * pow(max(dot(bounce, frame.light_direction), 0.0), 260.0) * 4.0;
    return mix(cracked, clear_sky(bounce), fresnel * open * 0.9) + shine * open;
}

@fragment
fn fs_block(in: BlockVertex) -> @location(0) vec4<f32> {
    var albedo = textureSample(block_textures, block_sampler, in.uv, in.texture & 255u).rgb;
    let view = normalize(in.position - frame.camera_position);
    var glow = in.glow;
    var gleam = in.gleam;
    if (in.texture & TINTED) != 0u {
        albedo *= tint_of(glow, gleam) * 1.75;
        glow = 0.0;
        gleam = 0.0;
    } else if frame.leaves.w > 0.0 && is_plant(in.texture & 255u) {
        // The same leaves in the colour that suits this star. Soil on the sides stays as it is.
        let green = select(smoothstep(0.0, 0.05, albedo.g - max(albedo.r * 0.95, albedo.b)), 1.0, abs(in.normal.y) > 0.5);
        let shade = dot(albedo, vec3<f32>(0.3, 0.5, 0.2)) * 2.4;
        albedo = mix(albedo, frame.leaves.rgb * shade, 0.85 * green * frame.leaves.w);
    }

    // Rain and snow only reach what's under the open sky.
    let up = max(in.normal.y, 0.0);
    let exposed = smoothstep(0.85, 1.0, in.daylight);
    let ground = in.position.xz;
    var snow = 0.0;
    if frame.snow_cover * up * exposed > 0.0 {
        let drift = value_noise(ground * 0.9) * 0.6 + value_noise(ground * 4.0) * 0.4;
        snow = smoothstep(drift - 0.12, drift + 0.12, frame.snow_cover * 1.25 - 0.12)
            * up * exposed;
        albedo = mix(albedo, vec3<f32>(0.84, 0.88, 0.94), snow);
    }
    let wet = frame.wetness * exposed * (1.0 - snow);
    var puddle = 0.0;
    if wet * up > 0.0 {
        puddle = wet * up * smoothstep(0.55, 0.68, value_noise(ground * 0.32));
    }
    albedo *= 1.0 - 0.3 * wet - 0.2 * puddle;

    var facing = max(dot(in.normal, frame.light_direction), 0.0);
    if facing * in.daylight > 0.0 {
        facing *= surface_shadow(in.position, in.normal);
    }
    // Shadow maps only reach so far, so make sure no sun gets into distant caves.
    let direct = frame.light_color * facing * smoothstep(0.0, 0.1, in.daylight);
    let from_sky = frame.ambient * (0.7 + 0.3 * in.normal.y);
    // A little sunlight comes back up off the ground.
    let bounced = frame.light_color * 0.07 * (0.6 - 0.4 * in.normal.y);
    let from_lava = vec3<f32>(1.0, 0.3, 0.07) * 1.3 * glow * glow / exposure();
    let indirect = (from_sky + bounced) * in.daylight * in.daylight + from_lava
        + vec3<f32>(0.42, 0.34, 1.0) * 1.5 * gleam * gleam / exposure()
        + lantern(in.position, in.normal, in.daylight);
    let light = direct * (0.5 + 0.5 * in.openness) + indirect * in.openness;
    var color = albedo * light;
    if in.heat < 0.0 {
        // Crystals shine from within, and slowly pulse.
        let pulse = 0.85 + 0.15 * sin(frame.time * 0.8 + dot(floor(in.position / 6.0), vec3<f32>(2.0, 3.0, 5.0)));
        color = color * 0.4 + albedo * 0.5 * pulse / exposure();
    }
    if in.heat > 0.0 {
        // Hot things glow, from dull red up to bright orange, and lava churns slowly.
        let drift = vec2<f32>(frame.time * 0.12, frame.time * 0.07);
        let churn = 0.65 + 0.7 * value_noise(ground * 0.7 + in.position.y * 0.9 + drift);
        // Pale parts of the texture are the hottest, and dark parts are crust.
        let bright = smoothstep(0.15, 1.0, albedo.r) * churn;
        let ember = mix(vec3<f32>(0.16, 0.008, 0.002), vec3<f32>(1.9, 0.34, 0.03), bright);
        color = color * (1.0 - 0.85 * in.heat) + ember * in.heat * in.heat / exposure();
    }
    if (in.texture & SWAYS) != 0u {
        // Leaves are thin enough for sunlight to shine through, a little yellower.
        let behind = max(-dot(in.normal, frame.light_direction), 0.0);
        let against = pow(max(dot(view, frame.light_direction), 0.0), 5.0);
        let open = smoothstep(0.55, 1.0, in.daylight);
        color += albedo * vec3<f32>(1.25, 1.1, 0.45) * frame.light_color * open
            * (behind * 0.22 + against * 0.45);
    }
    if (in.texture & GLINTS) != 0u {
        // Scattered pixels flash as the light, or the viewer, moves.
        let pixel = floor(in.uv * 16.0) + floor(in.position.xz + in.position.yy * 3.0) * 16.0;
        let facet = hash(pixel);
        let turn = dot(view, vec3<f32>(17.0, 23.0, 13.0)) + frame.time * 0.6 + facet * 40.0;
        let flash = step(0.86, hash(pixel + 7.7)) * pow(max(sin(turn), 0.0), 14.0);
        color += (albedo * 3.0 + 0.4) * light * flash;
    }
    if wet * up > 0.01 {
        // Wet ground mirrors the sky, most of all in puddles.
        var ripple = rain_ripples(ground) * 0.12 * puddle;
        // The wind ruffles puddles a little.
        let drift = ground * 5.0 + frame.time * vec2<f32>(1.1, 0.8);
        ripple += (vec2<f32>(value_noise(drift), value_noise(drift + 23.0)) - 0.5) * min(0.012 + frame.wind * 0.003, 0.05) * puddle;
        let bounce = reflect(view, normalize(vec3<f32>(ripple.x, 1.0, ripple.y)));
        let fresnel = 0.02 + 0.98 * pow(1.0 - max(bounce.y, 0.0), 5.0);
        color = mix(color, add_clouds(bounce, clear_sky(bounce)), fresnel * mix(0.2 * wet, 0.95, puddle) * up);
        color += direct * pow(max(dot(bounce, frame.light_direction), 0.0), 900.0) * 9.0 * puddle;
    }
    let picture = in.texture & 255u;
    if picture == ICE && (in.texture & TINTED) == 0u {
        color = icy(color, in.position, in.normal, view, light, direct, in.daylight * (1.0 - snow));
    } else if picture == WATER {
        // Held in a hand, or drawn anywhere else that isn't really a lake.
        let bounce = reflect(view, in.normal);
        let fresnel = 0.02 + 0.98 * pow(1.0 - max(dot(-view, in.normal), 0.0), 5.0);
        let glitter = caustics(in.uv * 2.6 + in.normal.xz * 3.0);
        let body = mix(vec3<f32>(0.012, 0.11, 0.16), vec3<f32>(0.05, 0.3, 0.36), glitter * 0.5);
        color = mix(body * light, clear_sky(bounce) * in.daylight, fresnel) + direct * glitter * 0.08;
    }
    return vec4<f32>(add_fog(color, in.position, in.daylight), 1.0);
}
