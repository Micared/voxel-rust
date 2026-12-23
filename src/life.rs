//! Health, hunger and breath in survival, and the bars that show them.

use glam::{Vec2, Vec4};

use crate::{
    hud::Hud,
    pack::Pack,
    save::{Reader, put_mod_blocks},
};

/// How much there is of everything.
pub const FULL: f32 = 100.0;
/// Food left after coming back to life.
const FOOD_AFTER_DEATH: f32 = 60.0;

/// Food used per second, and how much more while running.
const HUNGER: f32 = 0.05;
const RUNNING_HUNGER: f32 = 0.07;
/// Wounds only heal above this much food. Healing per second, and the food that takes.
const HEALS_ABOVE: f32 = 35.0;
const HEALING: f32 = 1.2;
const HEALING_HUNGER: f32 = 0.25;
/// Damage per second from hunger, which stops short of being deadly, and from drowning.
const STARVING: f32 = 1.0;
const STARVES_TO: f32 = 10.0;
const DROWNING: f32 = 14.0;
/// Seconds that a breath lasts, and that it takes to catch one.
const BREATH_TIME: f32 = 16.0;
const RECOVERY_TIME: f32 = 2.0;

/// Falls that end slower than this do no harm, in blocks per second. That's about four blocks.
const SAFE_SPEED: f32 = 15.2;
const FALL_DAMAGE: f32 = 5.2;

/// Height of the bars, in units of a letter's pixels.
const BAR_HEIGHT: f32 = 8.0;
/// Room that the bars need above the hotbar.
pub const BARS: f32 = BAR_HEIGHT + 2.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Life {
    pub health: f32,
    pub food: f32,
    pub breath: f32,
}

impl Default for Life {
    fn default() -> Self {
        Self {
            health: FULL,
            food: FULL,
            breath: FULL,
        }
    }
}

impl Life {
    pub fn after_death() -> Self {
        Self {
            food: FOOD_AFTER_DEATH,
            ..Self::default()
        }
    }

    pub fn is_over(&self) -> bool {
        self.health <= 0.0
    }

    /// Passes some time, and gives the damage done by a lack of air.
    pub fn update(&mut self, is_running: bool, is_underwater: bool, dt: f32) -> f32 {
        if self.is_over() {
            return 0.0;
        }
        self.food -= (HUNGER + if is_running { RUNNING_HUNGER } else { 0.0 }) * dt;
        if self.food > HEALS_ABOVE && self.health < FULL {
            self.health = (self.health + HEALING * dt).min(FULL);
            self.food -= HEALING_HUNGER * dt;
        }
        self.food = self.food.max(0.0);
        if self.food == 0.0 && self.health > STARVES_TO {
            self.health = (self.health - STARVING * dt).max(STARVES_TO);
        }
        let change = if is_underwater { -1.0 / BREATH_TIME } else { 1.0 / RECOVERY_TIME };
        self.breath = (self.breath + change * FULL * dt).clamp(0.0, FULL);
        if self.breath == 0.0 { DROWNING * dt } else { 0.0 }
    }

    pub fn eat(&mut self, food: f32) {
        self.food = (self.food + food).min(FULL);
    }

    /// Draws the bars above the hotbar, whose top left corner and width are given in pixels.
    pub fn draw(&self, hud: &mut Hud, corner: Vec2, width: f32, scale: f32, protection: f32) {
        let size = Vec2::new((width / 2.0 - scale).floor(), BAR_HEIGHT * scale);
        let top = corner - Vec2::Y * BARS * scale;
        let mut bar = |place: Vec2, size: Vec2, share: f32, color: Vec4, text: &str| {
            hud.rectangle(place, size, Vec4::new(0.0, 0.0, 0.0, 0.55));
            hud.rectangle(place, Vec2::new((size.x * share.clamp(0.0, 1.0)).round(), size.y), color);
            hud.letters(place + Vec2::new(3.0, 1.5) * scale, scale, text, Vec4::ONE);
        };
        let health = self.health.ceil();
        let armor = protection * 100.0;
        let text = if armor > 0.0 {
            format!("HEALTH {health:.0} - ARMOR {armor:.0}%")
        } else {
            format!("HEALTH {health:.0}")
        };
        bar(top, size, self.health / FULL, Vec4::new(0.42, 0.015, 0.03, 0.9), &text);
        let right = top + Vec2::X * (width - size.x);
        let text = if self.food <= 0.0 {
            "STARVING".to_string()
        } else {
            format!("FOOD {:.0}", self.food.ceil())
        };
        bar(right, size, self.food / FULL, Vec4::new(0.42, 0.17, 0.01, 0.9), &text);
        if self.breath < FULL {
            // Out of the way of the names in the middle.
            let short = Vec2::new((size.x * 0.5).round(), size.y);
            let above = right + Vec2::new(size.x - short.x, -BARS * scale);
            bar(above, short, self.breath / FULL, Vec4::new(0.02, 0.2, 0.42, 0.9), "AIR");
        }
    }
}

/// Damage from hitting the ground at some speed.
pub fn fall_damage(speed: f32) -> f32 {
    ((speed - SAFE_SPEED) * FALL_DAMAGE).max(0.0)
}

/// Damage from a blast at some distance, in blocks.
pub fn blast_damage(distance: f32, reach: f32) -> f32 {
    130.0 * (1.0 - distance / reach).max(0.0)
}

/// Everything about a player that only matters in survival.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Survivor {
    /// Without this, nothing can hurt the player and blocks never run out.
    pub is_on: bool,
    pub life: Life,
    pub pack: Pack,
}

impl Survivor {
    pub fn put(&self, bytes: &mut Vec<u8>) {
        bytes.push(self.is_on as u8);
        for number in [self.life.health, self.life.food, self.life.breath] {
            bytes.extend(number.to_le_bytes());
        }
        self.pack.put(bytes);
    }

    pub fn read(reader: &mut Reader) -> Option<Self> {
        let [is_on] = reader.take()?;
        let mut number = || reader.f32().map(|number| number.clamp(0.0, FULL));
        let life = Life {
            health: number()?,
            food: number()?,
            breath: number()?,
        };
        Some(Self {
            is_on: is_on != 0,
            life,
            pack: Pack::read(reader)?,
        })
    }

    /// For keeping apart from any world, as visitors do.
    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        put_mod_blocks(&mut bytes, self.pack.mod_blocks().collect());
        self.put(&mut bytes);
        bytes
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let mut reader = Reader::new(bytes);
        reader.mod_blocks()?;
        let survivor = Self::read(&mut reader)?;
        reader.rest().is_empty().then_some(survivor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 0.1;

    fn pass(life: &mut Life, seconds: f32, is_running: bool, is_underwater: bool) {
        for _ in 0..(seconds / DT) as u32 {
            life.health -= life.update(is_running, is_underwater, DT);
        }
    }

    #[test]
    fn hunger_healing_and_breath() {
        let mut life = Life { health: 40.0, ..Life::default() };
        pass(&mut life, 60.0, false, false);
        assert_eq!(life.health, FULL);
        assert!((75.0..98.0).contains(&life.food), "{} food", life.food);
        // Someone who never eats gets weak, but lives.
        pass(&mut life, 3600.0, true, false);
        assert_eq!((life.food, life.health), (0.0, STARVES_TO));
        life.eat(500.0);
        assert_eq!(life.food, FULL);
        pass(&mut life, 100.0, false, false);
        pass(&mut life, 14.0, false, true);
        assert!(life.health > 99.0 && life.breath < 20.0);
        pass(&mut life, 12.0, false, true);
        assert!(life.is_over());
    }

    #[test]
    fn falls_and_blasts_hurt_as_much_as_they_should() {
        let after = |blocks: f32| fall_damage((2.0f32 * 28.0 * blocks).sqrt());
        assert_eq!(after(4.0), 0.0);
        assert!((10.0..60.0).contains(&after(9.0)), "{}", after(9.0));
        assert!(after(26.0) > FULL);
        assert!(blast_damage(1.0, 9.0) > FULL && blast_damage(9.5, 9.0) == 0.0);
    }

    #[test]
    fn visitors_keep_their_things() {
        let mut survivor = Survivor { is_on: true, ..Survivor::default() };
        survivor.life.health = 12.5;
        survivor.pack.add(crate::chunk::Block::Granite.into(), 130);
        assert_eq!(Survivor::decode(&survivor.encode()), Some(survivor.clone()));
        assert_eq!(Survivor::decode(&survivor.encode()[1..]), None);
    }
}
