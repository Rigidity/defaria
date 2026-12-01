//! A player's survival stats: health, the engine's own, and the stats
//! mods define beside it (`stats/`, [`content::StatKind`]: hunger,
//! temperature and the like). Each is a value between nothing and a
//! maximum ([`Stat`]); a player's are a [`Stats`] component, which the
//! server keeps and sends its client when it changes
//! (`ServerMessage::Stats`), and which the HUD shows a bar each of
//! (`defaria_client::stats_hud`).
//!
//! What changes a stat is the server's (`defaria_server::stats`): damage
//! (a fall, a command, a stat at none) takes health, health comes back on
//! its own, each mod stat changes at its rate, and a player whose health
//! runs out dies and respawns.

use std::collections::BTreeMap;

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::content::Content;

/// Health's id among a player's stats (and in their save). Mods' stats
/// are `<mod>:<name>`, so never this.
pub const HEALTH: &str = "health";

/// A player's most health.
pub const MAX_HEALTH: f32 = 100.0;

/// How much of something a player has, out of a most.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Stat {
    pub value: f32,
    pub max: f32,
}

impl Stat {
    /// A full stat of `max`.
    pub fn full(max: f32) -> Self {
        Self { value: max, max }
    }

    /// How full it is, from 0 to 1.
    pub fn fraction(self) -> f32 {
        if self.max > 0.0 {
            (self.value / self.max).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// Changes it by `by`, kept between nothing and its most; returns how
    /// much it changed.
    pub fn change(&mut self, by: f32) -> f32 {
        let before = self.value;
        self.value = (self.value + by).clamp(0.0, self.max);
        self.value - before
    }

    /// Sets it to `value`, kept between nothing and its most, or full if
    /// `value` isn't a number.
    fn set_saved(&mut self, value: f32) {
        self.value = if value.is_finite() {
            value.clamp(0.0, self.max)
        } else {
            self.max
        };
    }
}

/// A player's stats: health, and one of each stat the mods define, by
/// id. Every player the server has has them; a client's local player has
/// them once the server has said.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct Stats {
    health: Stat,
    /// The mods' stats, by id.
    others: BTreeMap<String, Stat>,
}

impl Default for Stats {
    /// Full health, and no other stats.
    fn default() -> Self {
        Self {
            health: Stat::full(MAX_HEALTH),
            others: BTreeMap::new(),
        }
    }
}

impl Stats {
    /// Full health, and each stat `content` defines, full.
    pub fn new(content: &Content) -> Self {
        Self {
            health: Stat::full(MAX_HEALTH),
            others: (content.stats.iter())
                .map(|kind| (kind.id.clone(), Stat::full(kind.max)))
                .collect(),
        }
    }

    /// The stat with this id ([`HEALTH`], or a mod's).
    pub fn get(&self, id: &str) -> Option<Stat> {
        if id == HEALTH {
            Some(self.health)
        } else {
            self.others.get(id).copied()
        }
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut Stat> {
        if id == HEALTH {
            Some(&mut self.health)
        } else {
            self.others.get_mut(id)
        }
    }

    pub fn health_stat(&self) -> Stat {
        self.health
    }

    pub fn health_mut(&mut self) -> &mut Stat {
        &mut self.health
    }

    /// How much health is left.
    pub fn health(&self) -> f32 {
        self.health.value
    }

    /// Whether health has run out.
    pub fn is_dead(&self) -> bool {
        self.health() <= 0.0
    }

    /// Every stat back to full.
    pub fn restore(&mut self) {
        self.health.value = self.health.max;
        for stat in self.others.values_mut() {
            stat.value = stat.max;
        }
    }

    /// Each stat by id, health first.
    pub fn iter(&self) -> impl Iterator<Item = (&str, Stat)> {
        std::iter::once((HEALTH, self.health))
            .chain((self.others.iter()).map(|(id, stat)| (id.as_str(), *stat)))
    }

    /// The stats `content` defines with these values, saved
    /// (`players/<id>.json5`): each saved at its value, kept within its
    /// most; those not saved full, and those no mod defines now dropped.
    pub fn with_values(values: &BTreeMap<String, f32>, content: &Content) -> Self {
        let mut stats = Self::new(content);
        for (id, &value) in values {
            if let Some(stat) = stats.get_mut(id) {
                stat.set_saved(value);
            }
        }
        stats
    }

    /// Each stat's value, to save.
    pub fn values(&self) -> BTreeMap<String, f32> {
        (self.iter())
            .map(|(id, stat)| (id.to_string(), stat.value))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::fixture;

    #[test]
    fn a_stat_stays_between_nothing_and_its_most() {
        let mut health = Stat::full(100.0);
        assert_eq!(health.change(-30.0), -30.0);
        assert_eq!(health.fraction(), 0.7);
        assert_eq!(health.change(50.0), 30.0);
        assert_eq!(health.value, 100.0);
        assert_eq!(health.change(-500.0), -100.0);
        assert_eq!(health.value, 0.0);
        assert_eq!(Stat::full(0.0).fraction(), 0.0);
    }

    /// A player has health and each stat the mods define, all full, and
    /// dies at no health.
    #[test]
    fn stats_start_full_and_die_at_no_health() {
        let mut stats = Stats::new(fixture());
        assert_eq!(stats.health(), MAX_HEALTH);
        assert_eq!(stats.get("fixture:hunger"), Some(Stat::full(100.0)));
        assert_eq!(stats.get("fixture:nothing"), None);
        let ids: Vec<&str> = stats.iter().map(|(id, _)| id).collect();
        assert_eq!(ids, [HEALTH, "fixture:hunger"]);
        assert!(!stats.is_dead());
        stats.health_mut().change(-MAX_HEALTH);
        stats.get_mut("fixture:hunger").unwrap().change(-40.0);
        assert!(stats.is_dead());
        stats.restore();
        assert_eq!(stats, Stats::new(fixture()));
    }

    /// Saved values load kept within their most, a value that isn't a
    /// number loads full, a stat not saved starts full, and one no mod
    /// defines is dropped.
    #[test]
    fn saved_values_round_trip_within_their_most() {
        let content = fixture();
        let mut stats = Stats::new(content);
        stats.health_mut().value = 42.5;
        stats.get_mut("fixture:hunger").unwrap().value = 7.0;
        assert_eq!(Stats::with_values(&stats.values(), content), stats);
        for (saved, loaded) in [(500.0, MAX_HEALTH), (-3.0, 0.0), (f32::NAN, MAX_HEALTH)] {
            let values = BTreeMap::from([(HEALTH.to_string(), saved)]);
            assert_eq!(Stats::with_values(&values, content).health(), loaded);
        }
        let gone = BTreeMap::from([("gone:thirst".to_string(), 3.0)]);
        assert_eq!(Stats::with_values(&gone, content), Stats::new(content));
        assert_eq!(
            Stats::with_values(&BTreeMap::new(), content),
            Stats::new(content)
        );
    }
}
