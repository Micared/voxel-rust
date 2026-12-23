//! Sensors that measure the air, so that machines can tell what the weather is up to.
//!
//! Each has a list of settings that say when it's on. The number of the one that's picked is in
//! the upper half of the block's state.

use crate::{
    air,
    circuits::{ON, Part},
    moisture::saturation,
};

/// When a sensor is on. Changes in pressure are per minute.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Rule {
    Above(f32),
    Below(f32),
    Falling(f32),
    Rising(f32),
}

use Rule::{Above, Below, Falling, Rising};

const SETTINGS: usize = 16;

const PRESSURE: [Rule; SETTINGS] = [
    Falling(3.0),
    Falling(8.0),
    Rising(3.0),
    Rising(8.0),
    Below(970.0),
    Below(980.0),
    Below(990.0),
    Below(1000.0),
    Below(1005.0),
    Below(1010.0),
    Below(1015.0),
    Above(1015.0),
    Above(1020.0),
    Above(1025.0),
    Above(1030.0),
    Above(1040.0),
];
const HUMIDITY: [Rule; SETTINGS] = [
    Above(80.0),
    Above(90.0),
    Above(95.0),
    Below(90.0),
    Below(80.0),
    Below(70.0),
    Below(60.0),
    Below(50.0),
    Below(40.0),
    Below(30.0),
    Below(20.0),
    Above(30.0),
    Above(40.0),
    Above(50.0),
    Above(60.0),
    Above(70.0),
];
const TEMPERATURE: [Rule; SETTINGS] = [
    Above(20.0),
    Above(25.0),
    Above(30.0),
    Above(35.0),
    Below(30.0),
    Below(25.0),
    Below(20.0),
    Below(15.0),
    Below(10.0),
    Below(5.0),
    Below(0.0),
    Below(-10.0),
    Above(0.0),
    Above(5.0),
    Above(10.0),
    Above(15.0),
];
const WIND: [Rule; SETTINGS] = [
    Above(12.0),
    Above(15.0),
    Above(18.0),
    Above(21.0),
    Above(25.0),
    Below(18.0),
    Below(15.0),
    Below(12.0),
    Below(9.0),
    Below(6.0),
    Below(4.0),
    Below(2.0),
    Above(2.0),
    Above(4.0),
    Above(6.0),
    Above(9.0),
];

/// What a sensor measures, which signal wires carry as it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    /// The kind of sensor.
    pub part: Part,
    pub value: f32,
    /// How much it changes per minute, for what that's known of.
    pub change: Option<f32>,
}

impl Reading {
    fn unit(&self) -> &'static str {
        match self.part {
            Part::PressureSensor => " HPA",
            Part::HumiditySensor => "%",
            Part::TemperatureSensor => " C",
            _ => " M/S",
        }
    }

    /// Whether it's what a rule asks for. `is_on` tells whether it was a moment ago.
    pub fn meets(&self, rule: Rule, is_on: bool) -> bool {
        // Once it's on it takes a bit more to turn it off, or it would flicker.
        let slack = match (self.part, rule) {
            _ if !is_on => 0.0,
            (Part::TemperatureSensor, _) => 0.5,
            (Part::HumiditySensor, _) => 2.0,
            _ => 1.0,
        };
        match rule {
            Above(limit) => self.value > limit - slack,
            Below(limit) => self.value < limit + slack,
            Falling(limit) => self.change.is_some_and(|change| -change > limit - slack),
            Rising(limit) => self.change.is_some_and(|change| change > limit - slack),
        }
    }

    pub fn text(&self) -> String {
        let change = match self.change {
            None => String::new(),
            Some(change) if change < -0.5 => format!(" FALLING {:.0}/MIN", -change),
            Some(change) if change > 0.5 => format!(" RISING {change:.0}/MIN"),
            _ => " STEADY".to_string(),
        };
        format!("{:.0}{}{change}", self.value, self.unit())
    }
}

/// What the air is like.
#[derive(Clone, Copy, Debug)]
pub struct Air {
    /// At sea level, in hectopascals, and how much that changes per minute.
    pub pressure: f32,
    pub tendency: f32,
    /// Vapour in hectopascals.
    pub vapour: f32,
    /// Difference that the weather makes to the temperature, in degrees.
    pub chill: f32,
    /// Speed of the wind without its gusts, in blocks per second.
    pub wind: f32,
}

impl Default for Air {
    fn default() -> Self {
        Self { pressure: air::AVERAGE, tendency: 0.0, vapour: 10.0, chill: 0.0, wind: 0.0 }
    }
}

/// Moves the measured change in pressure towards the latest one, both per minute.
pub fn follow_tendency(tendency: f32, latest: f32, seconds: f32) -> f32 {
    tendency + (latest - tendency) * (1.0 - (-seconds / 12.0).exp())
}

fn settings(part: Part) -> Option<&'static [Rule; SETTINGS]> {
    Some(match part {
        Part::PressureSensor => &PRESSURE,
        Part::HumiditySensor => &HUMIDITY,
        Part::TemperatureSensor => &TEMPERATURE,
        Part::WindSensor => &WIND,
        _ => return None,
    })
}

pub fn rule(part: Part, state: u8) -> Option<Rule> {
    Some(settings(part)?[(state >> 4) as usize])
}

/// The state after turning a sensor to its next setting, or to the one before.
pub fn turned(state: u8, is_back: bool) -> u8 {
    let step: u8 = if is_back { 0xF0 } else { 0x10 };
    state.wrapping_add(step)
}

impl Air {
    /// What a sensor measures, where the usual temperature is this.
    fn measure(&self, part: Part, usual: f32) -> f32 {
        let temperature = usual + self.chill;
        match part {
            Part::PressureSensor => self.pressure,
            Part::HumiditySensor => (self.vapour / saturation(temperature)).min(1.0) * 100.0,
            Part::TemperatureSensor => temperature,
            _ => self.wind,
        }
    }

    pub fn reading(&self, part: Part, usual: f32) -> Reading {
        let change = (part == Part::PressureSensor).then_some(self.tendency);
        Reading { part, value: self.measure(part, usual), change }
    }

    /// Whether a sensor is on now.
    pub fn notices(&self, part: Part, state: u8, usual: f32) -> bool {
        rule(part, state).is_some_and(|rule| self.reading(part, usual).meets(rule, state & ON != 0))
    }

    /// What it says on a sensor.
    pub fn describe(&self, part: Part, state: u8, usual: f32) -> Option<String> {
        let rule = rule(part, state)?;
        let reading = self.reading(part, usual);
        let unit = reading.unit();
        let when = match rule {
            Above(limit) => format!("ABOVE {limit:.0}{unit}"),
            Below(limit) => format!("BELOW {limit:.0}{unit}"),
            Falling(limit) => format!("FALLING {limit:.0}/MIN"),
            Rising(limit) => format!("RISING {limit:.0}/MIN"),
        };
        let now = if state & ON != 0 { "ON" } else { "OFF" };
        Some(format!("{now} - {} - TURNS ON {when}", reading.text()))
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    const METERS: [Part; 4] =
        [Part::PressureSensor, Part::HumiditySensor, Part::TemperatureSensor, Part::WindSensor];

    #[test]
    fn every_setting_can_be_reached_and_is_different() {
        for part in METERS {
            let (mut state, mut seen) = (ON, Vec::new());
            for _ in 0..SETTINGS {
                let rule = rule(part, state).unwrap();
                assert!(!seen.contains(&rule), "{part:?} has {rule:?} twice");
                seen.push(rule);
                assert_eq!(turned(turned(state, false), true), state);
                state = turned(state, false);
                assert_eq!(state & 0x0F, ON);
            }
            assert_eq!(state, ON);
        }
    }

    #[test]
    fn sensors_notice_what_they_are_set_to() {
        let calm = Air::default();
        let storm = Air { pressure: 985.0, tendency: -9.0, vapour: 22.0, chill: 2.0, wind: 16.0 };
        for part in METERS {
            assert!(!calm.notices(part, 0, 18.0), "{part:?}");
        }
        for part in [Part::PressureSensor, Part::HumiditySensor, Part::WindSensor] {
            assert!(storm.notices(part, 0, 18.0), "{part:?}");
        }
        assert!(storm.notices(Part::TemperatureSensor, 0, 19.0));
        // It stays on for a little longer.
        let cooler = Air { chill: 0.7, ..storm };
        assert!(!cooler.notices(Part::TemperatureSensor, 0, 19.0));
        assert!(cooler.notices(Part::TemperatureSensor, ON, 19.0));
        let text = storm.describe(Part::PressureSensor, ON, 18.0).unwrap();
        assert_eq!(text, "ON - 985 HPA FALLING 9/MIN - TURNS ON FALLING 3/MIN");
        // The same air is more humid where it's colder.
        let damp = |usual| calm.measure(Part::HumiditySensor, usual);
        assert!(damp(8.0) > damp(20.0) + 20.0);
    }
}
