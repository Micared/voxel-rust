//! The screen for choosing where to travel: galaxies, their stars, and the planets around them.

use std::f32::consts::TAU;

use glam::{Vec2, Vec3, Vec4};

use crate::{
    cosmos::{self, Address, Class, Dice, GALAXIES, Nature, STARS, Star},
    hud::{AMBER, FAINT, Hud, INK, Look},
};

/// Sizes in units of a letter's pixels.
const PANEL: Vec2 = Vec2::new(320.0, 200.0);
const SKY: Vec2 = Vec2::new(5.0, 17.0);
const SKY_SIZE: Vec2 = Vec2::new(166.0, 166.0);
const LIST: Vec2 = Vec2::new(177.0, 36.0);
const ROW: Vec2 = Vec2::new(138.0, 13.0);
const TRAVEL: Vec2 = Vec2::new(177.0, 166.0);
const TRAVEL_SIZE: Vec2 = Vec2::new(138.0, 17.0);
const ARROW: Vec2 = Vec2::new(13.0, 11.0);
/// How close to a star the mouse has to be.
const REACH: f32 = 6.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Spot {
    Before,
    After,
    Star(u16),
    Planet(usize),
    Travel,
    Elsewhere,
}

pub struct StarMap {
    seed: u32,
    /// Where the player is.
    here: Address,
    galaxy: u16,
    stars: Vec<Star>,
    /// Faint stars that nobody can visit, with their brightness.
    dust: Vec<(Vec2, f32)>,
    star: u16,
    orbit: usize,
}

impl StarMap {
    pub fn open(seed: u32, here: Address) -> Self {
        let mut map = Self { seed, here, galaxy: 0, stars: Vec::new(), dust: Vec::new(), star: 0, orbit: 0 };
        map.show(here.galaxy);
        (map.star, map.orbit) = (here.star, here.orbit as usize);
        map
    }

    fn show(&mut self, galaxy: u16) {
        (self.galaxy, self.star, self.orbit) = (galaxy, 0, 0);
        self.stars = (0..STARS).map(|star| cosmos::star(self.seed, galaxy, star)).collect();
        let (arms, twist) = cosmos::arms(self.seed, galaxy);
        let mut dice = Dice::new(self.seed, galaxy as i32, 77);
        self.dust = (0..620)
            .map(|i| {
                let share = dice.roll().powf(0.8);
                let spread = Vec2::from_angle(dice.roll() * TAU) * dice.roll() * (0.05 + 0.1 * share);
                let place = cosmos::along_arm((i % arms as usize) as f32 / arms as f32, share, twist) + spread;
                (place, dice.between(0.12, 0.5) * (1.25 - share))
            })
            .collect();
        self.dust.extend((0..260).map(|_| {
            let far = dice.roll() * dice.roll() * 0.3;
            (Vec2::from_angle(dice.roll() * TAU) * far, dice.between(0.25, 0.7) * (1.0 - 2.2 * far))
        }));
    }

    fn layout(hud: &Hud) -> (f32, Vec2) {
        let fitting = (hud.size() * 0.97 / PANEL).min_element().floor();
        let scale = (hud.scale() + 1.0).min(fitting).max(1.0);
        (scale, ((hud.size() - PANEL * scale) * 0.5).floor())
    }

    fn star_place(star: &Star) -> Vec2 {
        SKY + SKY_SIZE * (0.5 + 0.43 * star.place)
    }

    fn planet(&self) -> Option<&Nature> {
        self.stars.get(self.star as usize)?.planets.get(self.orbit)
    }

    fn spot(&self, hud: &Hud, mouse: Vec2) -> Spot {
        let (scale, corner) = Self::layout(hud);
        let point = (mouse - corner) / scale;
        let is_in = |place: Vec2, size: Vec2| point.cmpge(place).all() && point.cmplt(place + size).all();
        if is_in(Vec2::new(5.0, 3.0), ARROW) {
            return Spot::Before;
        }
        if is_in(Vec2::new(SKY.x + SKY_SIZE.x - ARROW.x, 3.0), ARROW) {
            return Spot::After;
        }
        if is_in(TRAVEL, TRAVEL_SIZE) {
            return Spot::Travel;
        }
        if is_in(SKY, SKY_SIZE) {
            let away = |star: &Star| Self::star_place(star).distance(point);
            let nearest = (0..).zip(&self.stars).min_by(|(_, a), (_, b)| away(a).total_cmp(&away(b)));
            if let Some((number, _)) = nearest.filter(|(_, star)| away(star) < REACH) {
                return Spot::Star(number);
            }
        }
        let count = self.stars.get(self.star as usize).map_or(0, |star| star.planets.len());
        let row = (0..count).find(|&i| is_in(LIST + Vec2::Y * ROW.y * i as f32, ROW));
        row.map_or(Spot::Elsewhere, Spot::Planet)
    }

    /// Takes a click, and gives where to go if that's what it asks for.
    pub fn press(&mut self, hud: &Hud, mouse: Vec2) -> Option<Address> {
        match self.spot(hud, mouse) {
            Spot::Before => self.show((self.galaxy + GALAXIES - 1) % GALAXIES),
            Spot::After => self.show((self.galaxy + 1) % GALAXIES),
            Spot::Star(star) => {
                self.star = star;
                // The best place to look first is one where something lives.
                let planets = &self.stars[star as usize].planets;
                self.orbit = planets.iter().position(|planet| planet.has_life).unwrap_or(0);
            }
            Spot::Planet(orbit) => self.orbit = orbit,
            Spot::Travel => return self.planet().map(|planet| planet.address),
            Spot::Elsewhere => {}
        }
        None
    }

    /// `problem` is why travelling isn't possible at the moment, if so.
    pub fn draw(&self, hud: &mut Hud, mouse: Vec2, problem: Option<&str>) {
        let (scale, corner) = Self::layout(hud);
        let at = |place: Vec2| corner + place * scale;
        let pointed = self.spot(hud, mouse);
        hud.dim(0.6);
        hud.panel(corner, PANEL * scale, scale);
        hud.rounded(at(SKY), SKY_SIZE * scale, 3.0 * scale, Vec4::new(0.0015, 0.0017, 0.005, 1.0));
        hud.outline(at(SKY), SKY_SIZE * scale, 3.0 * scale, (scale * 0.4).max(1.0), FAINT.with_w(0.4));

        for (x, label, spot) in [(5.0, "<", Spot::Before), (SKY.x + SKY_SIZE.x - ARROW.x, ">", Spot::After)] {
            hud.button(at(Vec2::new(x, 3.0)), ARROW * scale, scale, Look::Button, pointed == spot);
            hud.letters(at(Vec2::new(x + 4.8, 6.0)), scale, label, INK);
        }
        let title = format!("{} - {} OF {GALAXIES}", cosmos::galaxy_name(self.seed, self.galaxy), self.galaxy + 1);
        let start = SKY.x + (SKY_SIZE.x - Hud::text_width(1.0, &title)) * 0.5;
        hud.letters(at(Vec2::new(start, 6.0)), scale, &title, INK);

        // The haze of the arms, in the colour of the galaxy.
        let hue = self.galaxy as f32 / GALAXIES as f32 * TAU;
        let tint = Vec3::new(0.7 + 0.3 * hue.cos(), 0.72 + 0.2 * (hue - 2.1).cos(), 0.85 + 0.15 * (hue + 2.1).cos());
        // Clouds of gas first, so faint that only many together show up.
        for &(place, light) in self.dust.iter().step_by(5) {
            let spot = SKY + SKY_SIZE * (0.5 + 0.40 * place);
            hud.glow(at(spot), 3.4 * scale, (tint * Vec3::new(0.7, 0.6, 1.0)).extend(light * 0.10));
        }
        for &(place, light) in &self.dust {
            let spot = SKY + SKY_SIZE * (0.5 + 0.43 * place);
            if spot.cmpgt(SKY).all() && spot.cmplt(SKY + SKY_SIZE - 1.0).all() {
                hud.disc(at(spot), scale * (0.25 + 0.45 * light), tint.extend(light));
            }
        }
        for (number, star) in (0..).zip(&self.stars) {
            let place = Self::star_place(star);
            let is_chosen = number == self.star;
            if is_chosen || pointed == Spot::Star(number) {
                let color = if is_chosen { AMBER } else { FAINT };
                hud.outline(at(place - 4.5), Vec2::splat(9.0) * scale, 4.5 * scale, (scale * 0.6).max(1.0), color);
            }
            let has_life = star.planets.iter().any(|planet| planet.has_life);
            let half = if has_life { 1.5 } else { 1.0 };
            hud.glow(at(place), half * scale, star.color.extend(1.0));
            if self.here.galaxy == self.galaxy && self.here.star == number {
                hud.letters(at(place + Vec2::new(6.0, -2.0)), scale, "YOU", Vec4::new(0.4, 1.0, 0.5, 1.0));
            }
        }

        let Some(star) = self.stars.get(self.star as usize) else {
            return;
        };
        hud.letters(at(Vec2::new(LIST.x, 17.0)), scale, &star.name, INK);
        hud.letters(at(Vec2::new(LIST.x, 25.0)), scale, star.kind, (star.color * 0.8).extend(1.0));
        for (i, planet) in star.planets.iter().enumerate() {
            let place = LIST + Vec2::Y * ROW.y * i as f32;
            let look = if i == self.orbit { Look::Button } else { Look::Row };
            let is_marked = i == self.orbit || pointed == Spot::Planet(i);
            hud.button(at(place), Vec2::new(ROW.x, ROW.y - 1.0) * scale, scale, look, is_marked);
            let size = if planet.class == Class::Giant { 9.0 } else { 4.0 + 2.5 * planet.gravity.min(1.5) };
            // How much of it is sea, and how thick its air is.
            let (sea, air) = match planet.class {
                Class::Mild => (0.5, 0.9),
                Class::Ocean => (0.72, 1.0),
                Class::Desert => (0.0, 0.45),
                Class::Frozen => (0.12, 0.35),
                Class::Barren | Class::Molten => (0.0, 0.0),
                Class::Giant => (0.0, 0.6),
            };
            let random = i as f32 * 2.7 + self.star as f32 * 1.3;
            let shape = Vec4::new(random, sea, air, (planet.class == Class::Giant) as u32 as f32);
            hud.globe(at(place + Vec2::new(8.5, 6.0)), size * 0.55 * scale, color_of(planet).truncate(), shape);
            let name = if planet.address == self.here { "YOU ARE HERE".to_string() } else { planet.class.name().to_string() };
            hud.letters(at(place + Vec2::new(17.0, 4.0)), scale, &format!("{} {name}", i + 1), INK);
            if planet.has_life {
                hud.letters(at(place + Vec2::new(ROW.x - 19.0, 4.0)), scale, "LIFE", Vec4::new(0.3, 0.95, 0.35, 1.0));
            }
        }
        if let Some(planet) = self.planet() {
            let top = LIST.y + ROW.y * 7.0 + 4.0;
            for (i, line) in planet.facts().iter().enumerate() {
                hud.letters(at(Vec2::new(LIST.x, top + 9.0 * i as f32)), scale, line, FAINT);
            }
            let can_go = problem.is_none() && planet.class != Class::Giant && planet.address != self.here;
            let look = if can_go { Look::Main } else { Look::Off };
            hud.button(at(TRAVEL), TRAVEL_SIZE * scale, scale, look, pointed == Spot::Travel);
            let label = match () {
                _ if planet.address == self.here => "YOU ARE HERE".to_string(),
                _ if planet.class == Class::Giant => "NOTHING TO LAND ON".to_string(),
                _ => format!("TRAVEL TO {}", planet.name()),
            };
            let start = (TRAVEL_SIZE.x - Hud::text_width(1.0, &label)) * 0.5;
            hud.letters(at(TRAVEL + Vec2::new(start, 6.0)), scale, &label, if can_go { INK } else { FAINT });
        }
        let help = problem.unwrap_or("CLICK A STAR, THEN A PLANET - BIG DOTS HAVE LIFE - P CLOSES THIS");
        hud.letters(at(Vec2::new(5.0, PANEL.y - 9.0)), scale, help, FAINT);
    }
}

fn color_of(planet: &Nature) -> Vec4 {
    match planet.class {
        Class::Mild => planet.leaves.lerp(Vec3::new(0.1, 0.25, 0.6), 0.35),
        Class::Ocean => Vec3::new(0.05, 0.22, 0.7),
        Class::Desert => Vec3::new(0.65, 0.4, 0.15),
        Class::Frozen => Vec3::new(0.65, 0.8, 0.95),
        Class::Barren => Vec3::new(0.25, 0.24, 0.23),
        Class::Molten => Vec3::new(0.9, 0.2, 0.03),
        Class::Giant => Vec3::new(0.6, 0.42, 0.3),
    }
    .extend(1.0)
}

#[cfg(test)]
mod tests {
    use glam::UVec2;

    use super::*;

    #[test]
    fn a_planet_takes_a_few_clicks() {
        let mut map = StarMap::open(crate::SEED, Address::default());
        for size in [UVec2::new(1280, 720), UVec2::new(2560, 1440), UVec2::new(800, 600)] {
            let mut hud = Hud::new(size);
            let (scale, corner) = StarMap::layout(&hud);
            let at = |place: Vec2| corner + place * scale;
            // The home planet is where one is already, so the first click only picks another one.
            assert_eq!(map.press(&hud, at(LIST + Vec2::new(20.0, ROW.y * 1.5))), None);
            assert_eq!(map.orbit, 1);
            let chosen = map.press(&hud, at(TRAVEL + 5.0)).unwrap();
            assert_eq!(chosen, Address { orbit: 1, ..Address::default() });
            map.press(&hud, at(Vec2::new(SKY.x + SKY_SIZE.x - 5.0, 6.0)));
            assert_eq!(map.galaxy, 1);
            let star = at(StarMap::star_place(&map.stars[9]));
            assert_eq!(map.press(&hud, star), None);
            assert_eq!(map.press(&hud, at(TRAVEL + 5.0)).map(|address| address.galaxy), Some(1));
            map.press(&hud, at(Vec2::splat(6.0)));
            assert_eq!(map.galaxy, 0);
            map.draw(&mut hud, Vec2::ZERO, None);
            assert!(hud.vertices.len() > 1000);
        }
    }
}
