//! Builds the body of an evolved creature out of its genes, and works out what it can do.

use std::f32::consts::PI;

use glam::{Mat4, Vec3};

use crate::{
    evolution::{Gait, Gene, Genes},
    mesh::MeshData,
    mobs::Kind,
    textures::Texture,
};

/// What a body is capable of.
#[derive(Clone, Copy, Debug)]
pub struct Form {
    pub half_width: f32,
    pub height: f32,
    /// Usual speed, in blocks per second.
    pub speed: f32,
    /// The fastest it can go, when it has to.
    pub top_speed: f32,
    pub health: f32,
    /// Damage that a blow does, or a stone.
    pub strength: f32,
}

/// Sizes of the parts of a body, in blocks.
struct Build {
    scale: f32,
    length: f32,
    width: f32,
    depth: f32,
    legs: f32,
    neck: f32,
    head: f32,
}

impl Build {
    fn new(kind: Kind, genes: Genes) -> Self {
        let get = |gene| genes.get(gene);
        let size = get(Gene::Size);
        let scale = match kind {
            Kind::Beast => 0.6 + 1.25 * size,
            Kind::Critter => 0.3 + 0.7 * size,
            Kind::Flier if genes.gait(kind) == Gait::Soar => 0.5 + 1.0 * size,
            Kind::Flier => 0.3 + 0.8 * size,
            Kind::Swimmer => 0.3 + 1.1 * size,
            Kind::Stalker => 0.65 + 0.9 * size,
            _ => 0.6 + 0.8 * size,
        };
        let bulk = get(Gene::Bulk);
        // Something with only two legs stands more upright, so its body is shorter.
        let upright = if genes.pairs() == 1 { 0.68 } else { 0.9 + 0.12 * genes.pairs() as f32 };
        let low = if kind == Kind::Lurker { 0.45 } else { 1.0 };
        Self {
            scale,
            length: scale * upright * (0.85 + 0.2 * get(Gene::Tail)),
            width: scale * (0.32 + 0.3 * bulk),
            depth: scale * (0.36 + 0.28 * bulk),
            legs: scale * (0.22 + 0.75 * get(Gene::Legs)) * low,
            neck: scale * 1.05 * get(Gene::Neck).powf(1.3),
            head: scale * (0.2 + 0.2 * get(Gene::Head)),
        }
    }
}

pub fn form(kind: Kind, genes: Genes) -> Form {
    let build = Build::new(kind, genes);
    let get = |gene| genes.get(gene);
    let (size, armor, speed) = (get(Gene::Size), get(Gene::Armor), get(Gene::Speed));
    let (half_width, height) = match kind {
        Kind::Swimmer | Kind::Flier => (build.scale * 0.24, build.scale * 0.45),
        _ => (build.width * 0.55 + 0.04, build.legs + build.depth + 0.35 * build.neck + 0.3 * build.head),
    };
    let usual = match kind {
        Kind::Beast | Kind::Critter => 0.8 + 1.0 * speed,
        Kind::Swimmer => 1.0 + 1.3 * speed,
        Kind::Flier => 2.0 + 1.6 * speed,
        Kind::Lurker => 2.1 + 1.0 * speed,
        _ => 2.5 + 1.6 * speed,
    };
    // Hunters are never quite as fast as someone who runs from them.
    let hunts = kind.is_monster();
    Form {
        half_width: half_width.clamp(0.12, 0.85),
        height: height.clamp(0.25, 2.9),
        speed: usual,
        top_speed: match genes.gait(kind) {
            Gait::Run if hunts => 4.8 + 2.2 * speed,
            Gait::Run => 6.0 + 4.5 * speed,
            Gait::Hop if hunts => 4.2 + 2.0 * speed,
            Gait::Hop => 4.5 + 3.5 * speed,
            Gait::Wing if hunts => 4.6 + 2.2 * speed,
            Gait::Wing => 4.5 + 3.5 * speed,
            Gait::Soar => 5.5 + 4.0 * speed,
            Gait::Flutter => 2.2 * usual,
            _ => 3.0 * usual,
        },
        health: match kind {
            Kind::Beast => 16.0 + 42.0 * size + 22.0 * armor,
            Kind::Critter => 6.0 + 22.0 * size + 14.0 * armor,
            Kind::Swimmer | Kind::Flier => 5.0 + 18.0 * size + 10.0 * armor,
            _ => 30.0 + 34.0 * size + 20.0 * armor,
        },
        strength: if kind.is_monster() { 5.0 + 9.0 * get(Gene::Bite) } else { 0.0 },
    }
}

/// What a creature is doing at the moment.
pub struct Pose {
    /// Where it stands and the way it faces.
    pub body: Mat4,
    /// How big it is, compared to a grown one.
    pub grown: f32,
    pub stride: f32,
    pub effort: f32,
    pub clock: f32,
    /// How far its head is down, and how far along a blow is, both from 0 to 1.
    pub graze: f32,
    pub reach: f32,
    pub on_ground: bool,
    pub climb: f32,
    /// How fast it moves over the ground, in blocks per second.
    pub pace: f32,
    pub daylight: f32,
}

/// How much of a gallop there is in the way something moves, from 0 to 1.
pub fn gallop(gait: Gait, pace: f32) -> f32 {
    if gait == Gait::Run { ((pace - 2.5) / 2.5).clamp(0.0, 1.0) } else { 0.0 }
}

/// Adds boxes of one creature to a mesh.
struct Sculptor<'a> {
    mesh: &'a mut MeshData,
    /// Hue, strength and lightness.
    color: [f32; 3],
    daylight: f32,
}

impl Sculptor<'_> {
    /// A box between two corners, lighter or darker than the rest.
    fn add(&mut self, place: Mat4, a: Vec3, b: Vec3, texture: Texture, lighter: f32) {
        let [hue, strength, light] = self.color;
        let color = [hue, strength, (light + lighter).clamp(0.05, 1.0)];
        self.mesh.add_tinted(place, a.min(b), a.max(b), texture, self.daylight, color);
    }

    /// The same, in a colour of its own, and glowing by itself from 0 to 1.
    fn add_plain(&mut self, place: Mat4, a: Vec3, b: Vec3, texture: Texture, heat: f32) {
        self.mesh.add_shape(place, a.min(b), a.max(b), [texture as u16; 6], self.daylight, heat);
    }
}

fn at(x: f32, y: f32, z: f32) -> Mat4 {
    Mat4::from_translation(Vec3::new(x, y, z))
}

/// Shape of a skin by what covers it.
fn hide(genes: Genes) -> Texture {
    let get = |gene| genes.get(gene);
    match () {
        _ if get(Gene::Armor) > 0.62 => Texture::Shell,
        _ if get(Gene::Pattern) > 0.7 => Texture::Stripes,
        _ if get(Gene::Pattern) > 0.42 => Texture::Spots,
        _ if get(Gene::Plumes) > 0.55 => Texture::Feathers,
        _ if get(Gene::Fur) > 0.35 => Texture::Fur,
        _ if get(Gene::Fur) < 0.16 => Texture::Scales,
        _ => Texture::BareSkin,
    }
}

pub fn add_to(mesh: &mut MeshData, kind: Kind, genes: Genes, pose: &Pose) {
    let color = [Gene::Hue, Gene::Color, Gene::Light].map(|gene| genes.get(gene));
    let color = [color[0], color[1] * 0.7, 0.14 + 0.72 * color[2]];
    let mut sculptor = Sculptor { mesh, color, daylight: pose.daylight };
    let body = pose.body * Mat4::from_scale(Vec3::splat(pose.grown));
    match kind {
        Kind::Swimmer => add_swimmer(&mut sculptor, genes, body, pose),
        Kind::Flier => add_flier(&mut sculptor, genes, body, pose),
        _ => add_walker(&mut sculptor, kind, genes, body, pose),
    }
}

/// A head with everything on it, that begins at a joint and looks towards negative Z.
fn add_head(sculptor: &mut Sculptor, kind: Kind, genes: Genes, joint: Mat4, size: f32, pose: &Pose) {
    let get = |gene| genes.get(gene);
    let hunts = kind.is_monster();
    let skin = hide(genes);
    let half = size * 0.5;
    let deep = size * 1.05;
    sculptor.add(joint, Vec3::new(-half, -half, -deep), Vec3::new(half, half, size * 0.12), skin, 0.05);

    // A snout for grazing, or jaws that open for a bite.
    let snout = size * (0.15 + 0.75 * get(Gene::Snout));
    let wide = half * (0.75 - 0.25 * get(Gene::Snout));
    sculptor.add(joint, Vec3::new(-wide, -half * 0.55, -deep - snout), Vec3::new(wide, half * 0.25, -deep), Texture::BareSkin, 0.1);
    let gape = if hunts { 0.12 + 0.45 * pose.reach + 0.04 * (pose.clock * 2.6).sin() } else { 0.1 * pose.graze * (pose.clock * 7.0).sin().abs() };
    let jaw = joint * at(0.0, -half * 0.55, -deep * 0.6) * Mat4::from_rotation_x(-gape);
    sculptor.add(jaw, Vec3::new(-wide * 0.9, -half * 0.35, -deep * 0.4 - snout * 0.92), Vec3::new(wide * 0.9, 0.0, 0.0), Texture::BareSkin, -0.05);
    if get(Gene::Bite) > 0.3 {
        let tooth = size * 0.2 * get(Gene::Bite);
        for side in [-1.0f32, 1.0] {
            let x = side * wide * 0.72;
            sculptor.add_plain(joint, Vec3::new(x - size * 0.045, -half * 0.55 - tooth, -deep - snout * 0.95), Vec3::new(x + size * 0.045, -half * 0.5, -deep - snout * 0.75), Texture::Horn, 0.0);
        }
    }

    // Two eyes, or four for those that need all the light they can get.
    let eye = size * (0.1 + 0.16 * get(Gene::Eyes));
    let rows = if get(Gene::Eyes) > 0.72 { 2 } else { 1 };
    let glows = hunts || get(Gene::Glow) > 0.5;
    let (texture, heat) = if glows { (Texture::EyeGlow, 0.9) } else { (Texture::CreatureEye, 0.0) };
    for side in [-1.0f32, 1.0] {
        for row in 0..rows {
            let shrink = 1.0 - 0.35 * row as f32;
            let (y, z) = (half * (0.3 + 0.75 * row as f32 * 0.8), -deep * (0.72 - 0.3 * row as f32));
            let y = y.min(half - eye * shrink * 0.5);
            let x = side * half;
            sculptor.add_plain(
                joint,
                Vec3::new(x - side * size * 0.03, y - eye * 0.5 * shrink, z - eye * 0.5 * shrink),
                Vec3::new(x + side * size * 0.035, y + eye * 0.5 * shrink, z + eye * 0.5 * shrink),
                texture,
                heat,
            );
        }
    }

    let ears = get(Gene::Ears);
    if ears > 0.15 {
        let flick = (pose.clock * 1.3).sin().powi(9) * 0.3;
        for side in [-1.0f32, 1.0] {
            let ear = joint * at(side * half * 0.9, half * 0.7, -size * 0.12) * Mat4::from_rotation_z(-side * (0.75 + flick));
            sculptor.add(ear, Vec3::new(-size * 0.1, 0.0, -size * 0.04), Vec3::new(size * 0.1 + size * 0.12 * ears, size * (0.2 + 0.85 * ears), size * 0.04), Texture::BareSkin, 0.08);
        }
    }

    // One horn in the middle, two at the sides, or a pair with branches.
    let horns = get(Gene::Horns);
    if horns > 0.38 {
        let long = size * (0.35 + 1.5 * (horns - 0.3));
        let thick = size * 0.09;
        let style = genes.0[Gene::Horns as usize] % 3;
        if style == 0 {
            let horn = joint * at(0.0, half * 0.5, -deep * 0.85) * Mat4::from_rotation_x(-0.6);
            sculptor.add_plain(horn, Vec3::new(-thick, 0.0, -thick), Vec3::new(thick, long, thick), Texture::Horn, 0.0);
        } else {
            for side in [-1.0f32, 1.0] {
                let horn = joint * at(side * half * 0.55, half * 0.9, -size * 0.3) * Mat4::from_rotation_z(-side * 0.55);
                sculptor.add_plain(horn, Vec3::new(-thick, 0.0, -thick), Vec3::new(thick, long, thick), Texture::Horn, 0.0);
                if style == 1 {
                    let tip = horn * at(0.0, long, 0.0) * Mat4::from_rotation_z(side * 0.95);
                    sculptor.add_plain(tip, Vec3::new(-thick * 0.8, 0.0, -thick * 0.8), Vec3::new(thick * 0.8, long * 0.6, thick * 0.8), Texture::Horn, 0.0);
                } else {
                    for up in [0.4, 0.75] {
                        let branch = horn * at(0.0, long * up, 0.0) * Mat4::from_rotation_x(-0.9);
                        sculptor.add_plain(branch, Vec3::new(-thick * 0.6, 0.0, -thick * 0.6), Vec3::new(thick * 0.6, long * 0.4, thick * 0.6), Texture::Horn, 0.0);
                    }
                }
            }
        }
    }
}

/// A tail in a few pieces that swing after each other.
fn add_tail(sculptor: &mut Sculptor, genes: Genes, root: Mat4, long: f32, thick: f32, wag: f32, droop: f32) {
    let skin = hide(genes);
    let mut joint = root;
    for i in 0..3 {
        joint = joint * Mat4::from_rotation_y(wag * (1.0 + 0.4 * i as f32)) * Mat4::from_rotation_x(droop * if i == 0 { 1.0 } else { -0.25 });
        let half = thick * (0.5 - 0.13 * i as f32);
        sculptor.add(joint, Vec3::new(-half, -half, -half * 0.5), Vec3::new(half, half, long / 3.0 + half * 0.3), skin, -0.03 * i as f32);
        joint *= at(0.0, 0.0, long / 3.0);
    }
    if genes.get(Gene::Glow) > 0.5 {
        let half = thick * 0.42;
        sculptor.add_plain(joint, Vec3::splat(-half), Vec3::splat(half), Texture::EyeGlow, 0.9);
    } else if genes.get(Gene::Fur) > 0.6 {
        let half = thick * 0.5;
        sculptor.add(joint, Vec3::splat(-half), Vec3::new(half, half, thick * 0.9), Texture::Fur, 0.12);
    }
}

/// A pair of wings with two joints each, that are either spread or folded along the body.
/// `root` is in the middle of the back, `half` is how far out they begin.
fn add_wings(sculptor: &mut Sculptor, genes: Genes, root: Mat4, half: f32, span: f32, wide: f32, beat: f32, is_folded: bool) {
    let cover = if genes.get(Gene::Fur) > genes.get(Gene::Plumes) { Texture::BareSkin } else { Texture::Feathers };
    let thin = 0.018 * span.max(0.5);
    for side in [-1.0f32, 1.0] {
        let shoulder = root * at(side * half, 0.0, 0.0);
        if is_folded {
            let flank = shoulder * Mat4::from_rotation_x(-0.12);
            sculptor.add(flank, Vec3::new(0.0, -wide * 0.75, 0.0), Vec3::new(side * thin * 2.5, thin, span * 0.55), cover, 0.08);
            sculptor.add(flank, Vec3::new(side * thin, -wide * 0.5, span * 0.3), Vec3::new(side * thin * 3.5, thin * 0.5, span * 0.8), cover, -0.08);
            continue;
        }
        let shoulder = shoulder * Mat4::from_rotation_z(side * (0.12 + 0.6 * beat));
        let inner = span * 0.5;
        sculptor.add(shoulder, Vec3::new(0.0, -thin, 0.0), Vec3::new(side * inner, thin, wide), cover, 0.08);
        let tip = shoulder * at(side * inner, 0.0, 0.0) * Mat4::from_rotation_z(side * (0.35 * beat - 0.12));
        sculptor.add(tip, Vec3::new(0.0, -thin * 0.8, wide * 0.06), Vec3::new(side * inner * 0.7, thin * 0.8, wide * 0.85), cover, -0.04);
        // Feathers at the end stand apart.
        for i in 0..3 {
            let z = wide * (0.08 + 0.26 * i as f32);
            sculptor.add(tip, Vec3::new(side * inner * 0.7, -thin * 0.6, z), Vec3::new(side * inner * (1.05 - 0.1 * i as f32), thin * 0.6, z + wide * 0.18), cover, -0.14);
        }
    }
}

fn add_walker(sculptor: &mut Sculptor, kind: Kind, genes: Genes, body: Mat4, pose: &Pose) {
    let get = |gene| genes.get(gene);
    let build = Build::new(kind, genes);
    let Build { scale, length, width, depth, legs, neck, head } = build;
    let skin = hide(genes);
    let pairs = genes.pairs();
    let gait = genes.gait(kind);
    let gallop = gallop(gait, pose.pace);
    let flies = gait == Gait::Wing && !pose.on_ground;
    let body = match gait {
        // Up a wall, with its belly against it.
        Gait::Climb if !pose.on_ground && pose.climb > 1.0 => body * at(0.0, depth * 0.4, 0.0) * Mat4::from_rotation_x(1.25),
        Gait::Wing if flies => body * at(0.0, legs * 0.5, 0.0) * Mat4::from_rotation_x((pose.climb * 0.06).clamp(-0.35, 0.35)) * at(0.0, legs * -0.5, 0.0),
        // The back goes up and down in a gallop, and a hopper leans into every hop.
        Gait::Run => body * at(0.0, legs, 0.0) * Mat4::from_rotation_x(pose.stride.sin() * 0.13 * gallop) * at(0.0, -legs, 0.0),
        Gait::Hop if !pose.on_ground => body * at(0.0, legs, 0.0) * Mat4::from_rotation_x((pose.climb * 0.04).clamp(-0.3, 0.3)) * at(0.0, -legs, 0.0),
        _ => body,
    };
    let bob = (pose.stride * 2.0).sin().abs() * (0.03 + 0.07 * gallop) * scale * pose.effort;
    let trunk = body * at(0.0, legs + bob, 0.0);
    // Those with two legs lean back a little, and rock as they walk.
    let trunk = if pairs == 1 { trunk * Mat4::from_rotation_x(0.35) } else { trunk };
    let (half, long) = (width * 0.5, length * 0.5);
    sculptor.add(trunk, Vec3::new(-half, 0.0, -long), Vec3::new(half, depth, long), skin, 0.0);
    sculptor.add(trunk, Vec3::new(-half * 0.86, -depth * 0.06, -long * 0.94), Vec3::new(half * 0.86, depth * 0.1, long * 0.92), Texture::BareSkin, 0.18);
    // Shoulders.
    sculptor.add(trunk, Vec3::new(-half * 0.8, depth * 0.55, -long * 1.08), Vec3::new(half * 0.8, depth * 1.1, -long * 0.1), skin, 0.03);

    let fur = get(Gene::Fur);
    if fur > 0.5 {
        // A coat that hangs down.
        let shag = scale * 0.13 * fur;
        sculptor.add(trunk, Vec3::new(-half - shag * 0.55, -shag * 1.6, -long * 0.96), Vec3::new(half + shag * 0.55, depth * 0.9, long * 1.03), Texture::Fur, 0.06);
    }
    let armor = get(Gene::Armor);
    if armor > 0.4 {
        // Plates along the back, that slide over each other.
        for i in 0..4 {
            let z = -long * 0.95 + length * 0.245 * i as f32;
            let up = depth * (1.05 + 0.03 * (i % 2) as f32);
            sculptor.add(trunk, Vec3::new(-half * 1.12, depth * 0.45, z), Vec3::new(half * 1.12, up + scale * 0.05, z + length * 0.27), Texture::Shell, -0.1);
            if armor > 0.6 {
                let spike = scale * 0.22 * armor;
                sculptor.add_plain(trunk, Vec3::new(-scale * 0.03, up, z + length * 0.1), Vec3::new(scale * 0.03, up + spike, z + length * 0.17), Texture::Horn, 0.0);
            }
        }
    }
    if gait == Gait::Wing {
        let root = trunk * at(0.0, depth * 0.95, -long * 0.7);
        let span = scale * (0.95 + 0.9 * get(Gene::Plumes));
        // Harder on the way up than on the way down.
        let effort = (0.45 + 0.2 * pose.climb).clamp(0.25, 1.0);
        let beat = (pose.clock * 8.5 / scale.max(0.4).sqrt()).sin() * effort;
        add_wings(sculptor, genes, root, half * 0.8, span, length * 0.55, beat, !flies);
    } else if get(Gene::Plumes) > 0.5 && kind != Kind::Lurker {
        // Too small to fly with, but good for showing off.
        let flap = if pose.on_ground { 0.12 + 0.06 * (pose.clock * 2.0).sin() } else { 0.9 + 0.6 * (pose.clock * 20.0).sin() };
        for side in [-1.0f32, 1.0] {
            let wing = trunk * at(side * half, depth * 0.85, -long * 0.3) * Mat4::from_rotation_z(side * flap);
            sculptor.add(wing, Vec3::new(0.0, -depth * 0.7, 0.0), Vec3::new(side * scale * 0.07, 0.0, length * 0.65), Texture::Feathers, 0.1);
        }
    }

    let thick = scale * (0.075 + 0.075 * get(Gene::Bulk));
    for pair in 0..pairs {
        let z = if pairs == 1 { length * 0.06 } else { (pair as f32 / (pairs - 1) as f32 - 0.5) * length * 0.76 };
        for side in [-1.0f32, 1.0] {
            // Neighbouring legs swing the other way.
            let phase = if (pair % 2 == 0) == (side < 0.0) { 0.0 } else { PI };
            // In a gallop, the ones in front reach out together, and then the ones behind.
            let phase = if gallop > 0.4 && pairs > 1 { PI * 0.85 * pair as f32 + 0.25 * side } else { phase };
            let step = (pose.stride + phase).sin() * pose.effort * (0.6 + 0.12 * gallop);
            let (swing, tuck) = match gait {
                _ if flies => (-1.0, 0.5),
                // Both at once: back when it takes off, and forward to land.
                Gait::Hop if pose.on_ground => (0.0, 0.0),
                Gait::Hop => ((-pose.climb * 0.13).clamp(-0.9, 0.6), 0.45),
                _ => (step, 0.0),
            };
            if kind == Kind::Lurker {
                // Out to the side and then down, like a crab.
                let hip = trunk * at(side * half, depth * 0.35, z) * Mat4::from_rotation_y(swing * 0.7);
                let out = scale * 0.34;
                sculptor.add(hip, Vec3::new(0.0, -thick * 0.45, -thick * 0.45), Vec3::new(side * out, thick * 0.45, thick * 0.45), Texture::Shell, -0.04);
                sculptor.add(hip, Vec3::new(side * (out - thick * 0.6), -legs - depth * 0.33, -thick * 0.35), Vec3::new(side * (out + thick * 0.3), thick * 0.5, thick * 0.35), Texture::Shell, -0.12);
                continue;
            }
            let hip = body * at(side * (half - thick * 0.45), legs + bob, z) * Mat4::from_rotation_x(swing);
            let knee = legs * 0.5;
            sculptor.add(hip, Vec3::new(-thick * 0.62, -knee, -thick * 0.65), Vec3::new(thick * 0.62, depth * 0.25, thick * 0.65), skin, -0.04);
            // The lower half bends as the foot comes forward.
            let bend = if flies || gait == Gait::Hop { tuck } else { ((pose.stride + phase).cos().max(0.0) * (0.7 + 0.5 * gallop) * pose.effort).min(1.3) };
            let shin = hip * at(0.0, -knee, 0.0) * Mat4::from_rotation_x(-bend);
            sculptor.add(shin, Vec3::new(-thick * 0.45, -knee, -thick * 0.45), Vec3::new(thick * 0.45, 0.0, thick * 0.45), Texture::BareSkin, -0.1);
            sculptor.add(shin, Vec3::new(-thick * 0.55, -knee, -thick * 0.95), Vec3::new(thick * 0.55, -knee + thick * 0.45, thick * 0.5), Texture::BareSkin, -0.2);
        }
    }
    if kind == Kind::Stalker || kind == Kind::Spitter {
        // Arms for hitting or throwing.
        let raise = if kind == Kind::Spitter { 0.6 + 1.9 * pose.reach } else { 0.45 + 1.3 * pose.reach };
        for side in [-1.0f32, 1.0] {
            let arm = trunk * at(side * half * 1.05, depth * 0.75, -long * 0.85) * Mat4::from_rotation_x(raise);
            let reach = scale * 0.55;
            sculptor.add(arm, Vec3::new(-thick * 0.45, -reach, -thick * 0.45), Vec3::new(thick * 0.45, thick * 0.4, thick * 0.45), skin, -0.05);
            for claw in [-0.3, 0.3] {
                sculptor.add_plain(arm, Vec3::new(thick * claw - scale * 0.015, -reach - scale * 0.16, -scale * 0.02), Vec3::new(thick * claw + scale * 0.015, -reach, scale * 0.02), Texture::Horn, 0.0);
            }
            if kind == Kind::Spitter && side > 0.0 && pose.reach < 0.8 {
                sculptor.add_plain(arm, Vec3::new(-scale * 0.1, -reach - scale * 0.2, -scale * 0.1), Vec3::new(scale * 0.1, -reach, scale * 0.1), Texture::Stone, 0.0);
            }
        }
    }

    let tail = get(Gene::Tail);
    if tail > 0.12 {
        let root = trunk * at(0.0, depth * 0.72, long * 0.96);
        let wag = (pose.clock * 1.7).sin() * 0.14 + (pose.stride).sin() * 0.12 * pose.effort;
        add_tail(sculptor, genes, root, scale * (0.2 + 1.1 * tail), scale * 0.17, wag, 0.75 - 0.6 * tail);
    }

    // The neck goes down for a bite of grass, as far as it takes.
    let down = 1.15 + 0.4 * get(Gene::Legs);
    let lean = 0.62 - 0.3 * get(Gene::Neck);
    let angle = -lean - (down + 0.6 * get(Gene::Neck)) * pose.graze;
    let root = trunk * at(0.0, depth * 0.86, -long * 0.9) * Mat4::from_rotation_x(angle + if pairs == 1 { -0.35 } else { 0.0 });
    let thin = head * (0.36 + 0.12 * get(Gene::Bulk));
    let up = neck + head * 0.35;
    sculptor.add(root, Vec3::new(-thin, -head * 0.35, -thin), Vec3::new(thin, up, thin), skin, 0.02);
    if get(Gene::Plumes) > 0.35 || fur > 0.7 {
        // A mane.
        let crest = if fur > 0.7 { Texture::Fur } else { Texture::Feathers };
        sculptor.add(root, Vec3::new(-thin * 0.5, 0.0, thin * 0.9), Vec3::new(thin * 0.5, up + head * 0.55, thin * 1.7), crest, 0.2);
    }
    // The head stays level, more or less.
    let nod = (pose.clock * 1.1).sin() * 0.04;
    let joint = root * at(0.0, up + head * 0.2, 0.0) * Mat4::from_rotation_x(-angle * 0.75 - 0.5 * pose.graze + nod);
    add_head(sculptor, kind, genes, joint, head, pose);
}

fn add_swimmer(sculptor: &mut Sculptor, genes: Genes, body: Mat4, pose: &Pose) {
    let get = |gene| genes.get(gene);
    let build = Build::new(Kind::Swimmer, genes);
    let scale = build.scale;
    let is_flat = pose.on_ground;
    let (roll, lift) = if is_flat { (1.5, 0.1) } else { (0.0, 0.22) };
    let middle = body
        * at(0.0, lift * scale, 0.0)
        * Mat4::from_rotation_z(roll)
        * Mat4::from_rotation_x((pose.climb * 0.35).clamp(-0.5, 0.5));
    let long = scale * (0.4 + 0.22 * get(Gene::Tail));
    let (half, tall) = (scale * (0.07 + 0.12 * get(Gene::Bulk)), scale * (0.12 + 0.12 * get(Gene::Head)));
    let skin = hide(genes);
    let skin = if matches!(skin, Texture::Fur | Texture::BareSkin | Texture::Feathers) { Texture::Scales } else { skin };
    sculptor.add(middle, Vec3::new(-half, -tall, -long * 0.6), Vec3::new(half, tall, long * 0.5), skin, 0.0);
    sculptor.add(middle, Vec3::new(-half * 0.85, -tall * 1.12, -long * 0.5), Vec3::new(half * 0.85, -tall * 0.6, long * 0.4), Texture::BareSkin, 0.22);
    sculptor.add(middle, Vec3::new(-half * 0.8, -tall * 0.7, -long * 0.6 - scale * (0.08 + 0.3 * get(Gene::Snout))), Vec3::new(half * 0.8, tall * 0.55, -long * 0.6), skin, 0.06);
    let eye = scale * (0.03 + 0.05 * get(Gene::Eyes));
    let glows = get(Gene::Glow) > 0.45;
    for side in [-1.0f32, 1.0] {
        let x = side * half;
        let (texture, heat) = if glows { (Texture::EyeGlow, 0.9) } else { (Texture::CreatureEye, 0.0) };
        sculptor.add_plain(middle, Vec3::new(x - side * 0.01, tall * 0.35 - eye, -long * 0.48 - eye), Vec3::new(x + side * scale * 0.02, tall * 0.35 + eye, -long * 0.48 + eye), texture, heat);
        // Fins that paddle, and more of them with more pairs of limbs.
        for pair in 0..genes.pairs().min(3) {
            let z = -long * 0.25 + long * 0.3 * pair as f32;
            let stroke = 0.5 + 0.35 * (pose.clock * 5.0 + pair as f32).sin();
            let fin = middle * at(x, -tall * 0.35, z) * Mat4::from_rotation_z(-side * stroke);
            let reach = scale * (0.1 + 0.32 * get(Gene::Fins));
            sculptor.add(fin, Vec3::new(0.0, -scale * 0.012, 0.0), Vec3::new(side * reach, scale * 0.012, scale * 0.17), Texture::BareSkin, 0.1);
        }
    }
    let crest = scale * (0.06 + 0.35 * get(Gene::Fins));
    sculptor.add(middle, Vec3::new(-scale * 0.014, tall, -long * 0.2), Vec3::new(scale * 0.014, tall + crest, long * 0.25), Texture::BareSkin, 0.12);
    if get(Gene::Horns) > 0.5 {
        let spear = scale * 0.7 * get(Gene::Horns);
        sculptor.add_plain(middle, Vec3::new(-scale * 0.02, 0.0, -long * 0.6 - spear), Vec3::new(scale * 0.02, scale * 0.04, -long * 0.6), Texture::Horn, 0.0);
    }
    let wag = (pose.clock * 8.0).sin() * (0.2 + 0.16 * pose.effort);
    let tail = middle * at(0.0, 0.0, long * 0.46) * Mat4::from_rotation_y(wag);
    sculptor.add(tail, Vec3::new(-half * 0.6, -tall * 0.55, 0.0), Vec3::new(half * 0.6, tall * 0.55, long * 0.4), skin, -0.04);
    let end = tail * at(0.0, 0.0, long * 0.36) * Mat4::from_rotation_y(wag);
    let fan = tall * (0.9 + 1.1 * get(Gene::Fins));
    sculptor.add(end, Vec3::new(-scale * 0.014, -fan, 0.0), Vec3::new(scale * 0.014, fan, scale * 0.24), Texture::BareSkin, 0.12);
}

fn add_flier(sculptor: &mut Sculptor, genes: Genes, body: Mat4, pose: &Pose) {
    let get = |gene| genes.get(gene);
    let build = Build::new(Kind::Flier, genes);
    let scale = build.scale;
    let middle = body * at(0.0, scale * 0.25, 0.0) * Mat4::from_rotation_x((pose.climb * 0.2).clamp(-0.4, 0.4));
    let skin = hide(genes);
    let (half, long) = (scale * (0.1 + 0.08 * get(Gene::Bulk)), scale * 0.3);
    sculptor.add(middle, Vec3::new(-half, -half, -long), Vec3::new(half, half, long), skin, 0.0);
    sculptor.add(middle, Vec3::new(-half * 0.8, -half * 1.15, -long * 0.8), Vec3::new(half * 0.8, -half * 0.6, long * 0.7), Texture::BareSkin, 0.2);
    // Big wings beat slowly, and those that soar mostly hold them still.
    let soars = genes.gait(Kind::Flier) == Gait::Soar;
    let span = scale * (0.4 + if soars { 1.15 } else { 0.8 } * get(Gene::Plumes));
    let beat = (pose.clock * (20.0 - 11.0 * get(Gene::Plumes)) / scale.max(0.4).sqrt() * 0.9).sin();
    let flapping = if soars { ((pose.clock * 0.55).sin() * 2.0 - 1.0 + pose.climb * 0.5).clamp(0.06, 0.9) } else { 1.0 };
    let beat = if pose.on_ground { 0.0 } else { beat * flapping };
    let wing_pairs = if genes.pairs() > 2 { 2 } else { 1 };
    let cover = if get(Gene::Fur) > get(Gene::Plumes) { Texture::BareSkin } else { Texture::Feathers };
    for pair in 0..wing_pairs {
        let root = middle * at(0.0, half * 0.6, -long * 0.55 + long * 0.75 * pair as f32);
        add_wings(sculptor, genes, root, half * 0.9, span, scale * 0.34, if pair == 0 { beat } else { -beat }, pose.on_ground);
    }
    // Legs, that are tucked away in the air.
    for side in [-1.0f32, 1.0] {
        let thin = scale * 0.022;
        let leg = middle * at(side * half * 0.5, -half * 0.8, long * 0.15) * Mat4::from_rotation_x(if pose.on_ground { 0.0 } else { -1.35 });
        let long = scale * 0.25 - half * 0.8;
        sculptor.add_plain(leg, Vec3::new(-thin, -long, -thin), Vec3::new(thin, 0.0, thin), Texture::Horn, 0.0);
        sculptor.add_plain(leg, Vec3::new(-thin * 2.0, -long, -thin * 4.5), Vec3::new(thin * 2.0, -long + thin * 1.4, thin), Texture::Horn, 0.0);
    }
    let tail = scale * (0.12 + 0.6 * get(Gene::Tail));
    let root = middle * at(0.0, 0.0, long * 0.9) * Mat4::from_rotation_x(0.12 + 0.08 * beat);
    sculptor.add(root, Vec3::new(-half * 0.9, -scale * 0.015, 0.0), Vec3::new(half * 0.9, scale * 0.015, tail), cover, 0.12);
    let neck = scale * 0.3 * get(Gene::Neck);
    let joint = middle * at(0.0, half * 0.6 + neck * 0.4, -long * 0.9 - neck * 0.8);
    if neck > scale * 0.05 {
        sculptor.add(middle, Vec3::new(-half * 0.4, 0.0, -long - neck), Vec3::new(half * 0.4, half * 0.8 + neck * 0.4, -long * 0.8), skin, 0.02);
    }
    add_head(sculptor, Kind::Flier, genes, joint, build.head * 0.75, pose);
}
