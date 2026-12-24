//! The compass along the top of the screen, and the world reader below it, which tells where
//! things worth knowing about are: dangerous weather, volcanoes, friends and the way back.

use glam::{IVec2, Vec2, Vec3, Vec4};

use crate::{
    air,
    cyclones::HURRICANE,
    geology::Vent,
    hud::{AMBER, FAINT, Hud, INK, LETTER_HEIGHT},
    storms::Storms,
    world::World,
};

/// How far away volcanoes are noticed, in blocks, and how far to walk before looking again.
const VOLCANO_REACH: f32 = 1500.0;
const LOOK_AGAIN_AFTER: f32 = 120.0;
/// The way back isn't worth showing from closer than this.
const HOME_REACH: f32 = 40.0;
/// Things closer than this are simply here.
const HERE: f32 = 25.0;
/// Weather covers a lot of ground.
const WEATHER_HERE: f32 = 130.0;
/// Most lines on the screen.
const MOST_LINES: usize = 4;
/// How quickly marks follow what they stand for, per second.
const FOLLOWING: f32 = 4.0;

/// Degrees that fit on the compass, and its size in units of a letter's pixels.
const SPAN: f32 = 180.0;
const WIDTH: f32 = 200.0;
const TOP: f32 = 13.0;
const HEIGHT: f32 = 13.0;

/// What something is, with the most urgent first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Disaster,
    Eruption,
    Cyclone,
    Weather,
    Friend,
    Volcano,
    Home,
}

impl Kind {
    fn color(self) -> Vec4 {
        match self {
            Kind::Disaster => Vec4::new(1.0, 0.05, 0.05, 1.0),
            Kind::Eruption => Vec4::new(1.0, 0.12, 0.03, 1.0),
            Kind::Cyclone => Vec4::new(0.95, 0.1, 0.6, 1.0),
            Kind::Weather => Vec4::new(1.0, 0.7, 0.05, 1.0),
            Kind::Friend => Vec4::new(0.15, 0.9, 0.3, 1.0),
            Kind::Volcano => Vec4::new(0.9, 0.35, 0.1, 1.0),
            Kind::Home => Vec4::new(0.3, 0.65, 1.0, 1.0),
        }
    }

    fn here(self) -> f32 {
        if self == Kind::Weather { WEATHER_HERE } else { HERE }
    }
}

#[derive(Clone, Debug)]
struct Sighting {
    kind: Kind,
    label: String,
    at: Vec2,
}

impl Sighting {
    fn describe(&self, viewer: Vec2) -> String {
        let away = self.at - viewer;
        let distance = away.length();
        if distance < self.kind.here() {
            return format!("{} - HERE", self.label);
        }
        // Rounded, so the last digit isn't always flickering.
        let distance = if distance > 100.0 { (distance / 10.0).round() * 10.0 } else { distance };
        format!("{} - {distance:.0} BLOCKS {}", self.label, air::compass(away))
    }
}

pub struct Reader {
    pub is_open: bool,
    seen: Vec<Sighting>,
    vents: Vec<Vent>,
    looked_from: Option<Vec2>,
    home: Option<Vec2>,
}

impl Reader {
    pub fn new() -> Self {
        Self {
            is_open: true,
            seen: Vec::new(),
            vents: Vec::new(),
            looked_from: None,
            home: None,
        }
    }

    /// Looks around for things. `danger` is a disaster that's going on, and `erupting` the
    /// middle of a volcano that's at work.
    pub fn update(
        &mut self,
        world: &World,
        storms: &Storms,
        danger: Option<(&'static str, Vec2)>,
        erupting: Option<IVec2>,
        friends: Vec<(String, Vec3)>,
        viewer: Vec3,
        dt: f32,
    ) {
        if !self.is_open {
            self.seen.clear();
            return;
        }
        let spot = flat(viewer);
        if self.looked_from.is_none_or(|from| from.distance(spot) > LOOK_AGAIN_AFTER) {
            self.looked_from = Some(spot);
            self.vents = world.vents_near(viewer, VOLCANO_REACH);
        }
        let home = *self.home.get_or_insert_with(|| flat(world.start()) + 0.5);

        let mut found = Vec::new();
        let mut add = |kind, label: &str, at| {
            found.push(Sighting { kind, label: label.to_string(), at });
        };
        if let Some((name, at)) = danger {
            add(Kind::Disaster, name, at);
        }
        for storm in storms.cyclones_near(viewer) {
            let name = if storm.strength > HURRICANE { "HURRICANE EYE" } else { "TROPICAL STORM" };
            add(Kind::Cyclone, name, storm.center);
        }
        for &(name, at) in storms.strong_weather() {
            add(Kind::Weather, name, at);
        }
        for vent in &self.vents {
            let is_erupting = Some(vent.middle) == erupting;
            let (kind, name) =
                if is_erupting { (Kind::Eruption, "ERUPTION") } else { (Kind::Volcano, "VOLCANO") };
            add(kind, name, vent.middle.as_vec2() + 0.5);
        }
        for (name, at) in &friends {
            add(Kind::Friend, name, flat(*at));
        }
        if home.distance(spot) > HOME_REACH {
            add(Kind::Home, "SPAWN", home);
        }

        found.sort_by(|a, b| {
            let away = |sighting: &Sighting| sighting.at.distance(spot);
            a.kind.cmp(&b.kind).then(away(a).total_cmp(&away(b)))
        });
        // Only the closest of each.
        let mut nearest: Vec<Sighting> = Vec::new();
        for mut sighting in found {
            let is_same = |other: &&Sighting| other.kind == sighting.kind && other.label == sighting.label;
            if nearest.iter().find(is_same).is_some() {
                continue;
            }
            let before = self.seen.iter().find(is_same).map(|old| old.at);
            if let Some(before) = before {
                sighting.at = before.lerp(sighting.at, 1.0 - (-FOLLOWING * dt).exp());
            }
            nearest.push(sighting);
        }
        self.seen = nearest;
    }

    /// Draws the compass for someone who looks along `forward`.
    pub fn draw(&self, hud: &mut Hud, viewer: Vec3, forward: Vec3) {
        let scale = hud.scale();
        let units = hud.size() / scale;
        // Leave room for the numbers at the top left.
        let width = WIDTH.min(units.x - 340.0).max(90.0);
        let middle = (units.x / 2.0).round();
        let left = middle - width / 2.0;
        let heading = bearing(flat(forward));


        let (strip, long) = (Vec2::new(left, TOP) * scale, Vec2::new(width, HEIGHT) * scale);
        hud.rounded(strip, long, 3.0 * scale, Vec4::new(0.008, 0.008, 0.009, 0.6));
        hud.outline(strip, long, 3.0 * scale, (scale * 0.4).max(1.0), FAINT.with_w(0.4));
        let mut mark = |x: f32, y: f32, size: Vec2, color: Vec4| {
            hud.rectangle((Vec2::new(x, y) * scale).round(), size * scale, color);
        };
        let across = |degrees: f32| turn(degrees - heading) / SPAN * width;
        let fade = |x: f32| ((width / 2.0 - x.abs()) / 14.0).clamp(0.0, 1.0);
        for step in 0..24 {
            let degrees = step as f32 * 15.0;
            let x = across(degrees);
            if x.abs() < width / 2.0 {
                let height = if step % 3 == 0 { 3.0 } else { 2.0 };
                let color = INK.with_w(0.6 * fade(x));
                mark(middle + x - 0.5, TOP + HEIGHT - height, Vec2::new(1.0, height), color);
            }
        }
        // Where the player is looking.
        mark(middle - 0.6, TOP - 1.5, Vec2::new(1.2, 5.0), AMBER);

        // Things that are out of sight wait at the end that's the shortest way round.
        let spot = flat(viewer);
        for sighting in self.seen.iter().rev() {
            let away = sighting.at - spot;
            if away.length() < 1.0 {
                continue;
            }
            let x = across(bearing(away));
            let end = width / 2.0 - 2.0;
            let is_outside = x.abs() > end;
            let color = sighting.kind.color().with_w(if is_outside { 0.55 } else { 1.0 });
            let x = middle + x.clamp(-end, end);
            let place = Vec2::new(x, TOP + HEIGHT + 1.5) * scale;
            hud.disc(place, 2.6 * scale, Vec4::new(0.0, 0.0, 0.0, color.w));
            hud.disc(place, 1.8 * scale, color);
        }

        for (i, name) in ["N", "NE", "E", "SE", "S", "SW", "W", "NW"].into_iter().enumerate() {
            let x = across(i as f32 * 45.0);
            if x.abs() < width / 2.0 - 4.0 {
                let color = if i == 0 { AMBER } else { INK };
                let corner = Vec2::new(middle + x, TOP + 4.0) * scale
                    - Vec2::X * Hud::text_width(scale, name) / 2.0;
                hud.letters(corner.round(), scale, name, color.with_w(fade(x)));
            }
        }
        let degrees = heading.round() as i32 % 360;
        let direction = format!("{} {degrees}", air::compass(flat(forward)));
        centered(hud, 5.0, &direction);

        for (i, sighting) in self.seen.iter().take(MOST_LINES).enumerate() {
            // The spaces leave room for a mark in the same colour as the one on the compass.
            let text = format!("    {}", sighting.describe(spot));
            let y = TOP + HEIGHT + 9.0 + 9.0 * i as f32;
            let corner = centered(hud, y, &text);
            let half = LETTER_HEIGHT as f32 * 0.5 * scale;
            hud.disc(corner + half, half * 0.85, sighting.kind.color());
        }
    }
}

/// Writes a line in the middle, and gives its corner.
fn centered(hud: &mut Hud, y: f32, text: &str) -> Vec2 {
    let scale = hud.scale();
    let x = (hud.size().x - Hud::text_width(scale, text)) / 2.0;
    let corner = Vec2::new(x, y * scale).round();
    hud.text(corner, scale, text);
    corner
}

fn flat(point: Vec3) -> Vec2 {
    Vec2::new(point.x, point.z)
}

/// Degrees clockwise from north, from 0 to 360. North is towards negative Z.
fn bearing(direction: Vec2) -> f32 {
    direction.x.atan2(-direction.y).to_degrees().rem_euclid(360.0)
}

/// The shortest way to turn by an angle, from -180 to 180 degrees.
fn turn(degrees: f32) -> f32 {
    (degrees + 180.0).rem_euclid(360.0) - 180.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storms::Forecast;

    #[test]
    fn bearings_go_round_like_a_compass() {
        assert_eq!(bearing(Vec2::NEG_Y), 0.0);
        assert!((bearing(Vec2::X) - 90.0).abs() < 0.01);
        assert!((bearing(Vec2::Y) - 180.0).abs() < 0.01);
        assert!((bearing(Vec2::NEG_X) - 270.0).abs() < 0.01);
        assert_eq!(turn(350.0), -10.0);
        assert_eq!(turn(-350.0), 10.0);
    }

    #[test]
    fn the_reader_points_at_storms_friends_and_home() {
        let world = World::new(crate::SEED);
        let mut storms = Storms::new(crate::SEED);
        storms.set_forecast(Forecast::Hurricane);
        let viewer = world.start() + Vec3::new(300.0, 0.0, 0.0);
        storms.update(&world, viewer, 0.5, 0.1);
        let mut reader = Reader::new();
        let friend = ("ANNA".to_string(), viewer - Vec3::Z * 50.0);
        let clock = std::time::Instant::now();
        reader.update(&world, &storms, None, None, vec![friend.clone()], viewer, 0.1);
        println!("first look took {:?}", clock.elapsed());
        let spot = flat(viewer);
        let lines: Vec<String> = reader.seen.iter().map(|seen| seen.describe(spot)).collect();
        println!("{lines:?}");
        assert!(lines[0].starts_with("HURRICANE EYE - "));
        assert!(lines.contains(&"ANNA - 50 BLOCKS NORTH".to_string()));
        assert!(lines.iter().any(|line| line.starts_with("SPAWN - 300 BLOCKS WEST")));
        reader.is_open = false;
        reader.update(&world, &storms, None, None, vec![friend], viewer, 0.1);
        assert!(reader.seen.is_empty());
    }
}
