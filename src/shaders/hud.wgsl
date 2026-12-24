// Everything flat on the screen. Comes after common.wgsl, for the time and the noise.
@group(1) @binding(0) var letters: texture_2d<f32>;
@group(1) @binding(1) var letter_sampler: sampler;

// What to draw, by the number of the texture. Matches hud.rs. From 0 up, it's a block texture.
const BOX: i32 = -2;
const SHADOW: i32 = -3;
const LETTER: i32 = -4;
const GLOBE: i32 = -5;
const GLOW: i32 = -6;
const CONTOURS: i32 = -7;
const VIGNETTE: i32 = -8;
const WATER_PICTURE: i32 = 14;

struct HudCorner {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) @interpolate(flat) kind: i32,
    // Different for everything. For boxes, it's half the size, the radius and the border.
    @location(3) @interpolate(flat) shape: vec4<f32>,
}

@vertex
fn vs_hud(
    @location(0) position: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) kind: i32,
    @location(4) shape: vec4<f32>,
) -> HudCorner {
    return HudCorner(vec4<f32>(position, 0.0, 1.0), color, uv, kind, shape);
}

// Distance to the edge of a box with round corners, in pixels. Negative inside.
fn box_distance(p: vec2<f32>, half: vec2<f32>, radius: f32) -> f32 {
    let q = abs(p) - half + radius;
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - radius;
}

// Water in a slot, with light playing on it.
fn little_water(uv: vec2<f32>) -> vec3<f32> {
    let play = caustics(uv * 1.9 + 3.0);
    let deep = mix(vec3<f32>(0.09, 0.42, 0.52), vec3<f32>(0.01, 0.13, 0.24), uv.y);
    return deep + vec3<f32>(0.35, 0.55, 0.55) * play * 0.22;
}

// A planet, lit from the top left. `shape` holds something random, how much of it is sea, how
// thick its air is, and whether it has bands of cloud instead of land.
fn globe(p: vec2<f32>, color: vec3<f32>, shape: vec4<f32>) -> vec4<f32> {
    let away = length(p);
    let pixel = fwidth(p.x) * 1.2;
    let solid = 1.0 - smoothstep(1.0 - pixel, 1.0, away);
    let rim = shape.z * smoothstep(1.35, 1.0, away) * 0.35;
    if away > 1.0 {
        return vec4<f32>(mix(color, vec3<f32>(0.45, 0.65, 1.0), 0.6), rim);
    }
    let normal = vec3<f32>(p, sqrt(max(1.0 - away * away, 0.0)));
    // It turns slowly.
    let turn = frame.time * 0.05 + shape.x;
    let around = vec2<f32>(atan2(normal.x, normal.z) + turn, asin(clamp(normal.y, -1.0, 1.0)));
    var surface = color;
    if shape.w > 0.5 {
        let swirl = value_noise(around * vec2<f32>(3.0, 9.0) + shape.x);
        surface *= 0.65 + 0.7 * value_noise(vec2<f32>(shape.x * 7.0, around.y * 11.0 + swirl * 0.9));
    } else {
        let land = fractal_noise(around * 2.1 + shape.x * 5.0);
        let is_sea = smoothstep(land - 0.04, land + 0.04, shape.y);
        let rough = 0.6 + 0.8 * fractal_noise(around * 6.0 + 11.0);
        surface = mix(color * rough, vec3<f32>(0.015, 0.09, 0.26), is_sea);
        let clouds = smoothstep(0.5, 0.75, fractal_noise(around * 3.0 + vec2<f32>(turn * 0.6, 40.0))) * shape.z;
        surface = mix(surface, vec3<f32>(0.8), clouds * 0.75);
        // The sun glints on its seas.
        let glint = pow(max(dot(normal, normalize(vec3<f32>(-0.42, -0.42, 1.2))), 0.0), 60.0);
        surface += is_sea * (1.0 - clouds) * glint * 0.5;
    }
    let sun = max(dot(normal, normalize(vec3<f32>(-0.6, -0.55, 0.6))), 0.0);
    let haze = pow(1.0 - normal.z, 3.0) * shape.z * vec3<f32>(0.3, 0.5, 0.9) * sun;
    return vec4<f32>(surface * (0.03 + 1.15 * sun) + haze, max(solid, rim));
}

@fragment
fn fs_hud(in: HudCorner) -> @location(0) vec4<f32> {
    let painted = textureSample(block_textures, block_sampler, in.uv, max(in.kind, 0)).rgb;
    let edge = textureSample(letters, letter_sampler, in.uv).r;
    if in.kind >= 0 {
        if in.kind == WATER_PICTURE {
            return vec4<f32>(in.color.rgb * little_water(in.uv), in.color.a * 0.94);
        }
        return vec4<f32>(in.color.rgb * painted, in.color.a);
    }
    switch in.kind {
        case BOX: {
            let away = box_distance(in.uv, in.shape.xy, in.shape.z);
            var share = clamp(0.5 - away, 0.0, 1.0);
            if in.shape.w > 0.0 {
                share *= clamp(0.5 + away + in.shape.w, 0.0, 1.0);
            }
            return vec4<f32>(in.color.rgb, in.color.a * share);
        }
        case SHADOW: {
            let away = box_distance(in.uv, in.shape.xy, in.shape.z);
            let share = 1.0 - smoothstep(-in.shape.w * 0.4, in.shape.w, away);
            return vec4<f32>(in.color.rgb, in.color.a * share * share);
        }
        case LETTER: {
            // Slightly bolder than the font, which keeps thin lines readable over anything.
            let share = clamp((edge - 0.485) * in.shape.x + 0.5, 0.0, 1.0);
            return vec4<f32>(in.color.rgb, in.color.a * share);
        }
        case GLOBE: {
            let planet = globe(in.uv, in.color.rgb, in.shape);
            return vec4<f32>(planet.rgb, planet.a * in.color.a);
        }
        case GLOW: {
            // A star: a small white disc, and light all around it.
            let away = length(in.uv);
            let core = 1.0 - smoothstep(in.shape.x * 0.7, in.shape.x, away);
            let halo = pow(max(1.0 - away, 0.0), 3.0) * 0.6;
            return vec4<f32>(mix(in.color.rgb, vec3<f32>(1.0), core * 0.55), in.color.a * max(core, halo));
        }
        case CONTOURS: {
            // Lines of equal height, like those on a map.
            let half = in.shape.xy;
            let inside = clamp(0.5 - box_distance(in.uv, half, in.shape.z), 0.0, 1.0);
            let p = in.uv / in.shape.w;
            let height = fractal_noise(p * 0.011 + vec2<f32>(7.3, 2.1) + frame.time * 0.004) * 15.0;
            let line = abs(fract(height) - 0.5) / max(fwidth(height), 0.0001);
            let from_corner = clamp(1.0 - length((in.uv - half * vec2<f32>(1.0, -1.0)) / half) * 0.62, 0.0, 1.0);
            return vec4<f32>(in.color.rgb, in.color.a * inside * (1.0 - smoothstep(0.3, 1.2, line)) * from_corner);
        }
        case VIGNETTE: {
            let away = length((in.uv - 0.5) * vec2<f32>(1.0, 0.85)) * 1.6;
            return vec4<f32>(in.color.rgb, in.color.a * smoothstep(0.35, 1.15, away));
        }
        default: {
            return in.color;
        }
    }
}
