//! A player's survival stats: health now, and hunger, temperature,
//! radiation, hydration and the like as they come. Each is a value
//! between nothing and a maximum ([`Stat`]), of a kind ([`StatKind`]);
//! a player's are a [`Stats`] component, which the server keeps and
//! sends its client when it changes (`ServerMessage::Stats`), and which
//! the HUD shows a bar each of (`defaria_client::stats_hud`).
//!
//! What changes a stat is the server's (`defaria_server::stats`): damage
//! (a fall, a command) takes health, health comes back on its own, and a
//! player whose health runs out dies and respawns. A new stat is a
//! variant of [`StatKind`] with its name and maximum, the systems that
//! change it on the server, and its colour on the HUD; saving, sending
//! and showing it come with it.

use std::collections::BTreeMap;

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

/// What a stat measures.
#[derive(
    Reflect, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum StatKind {
    /// What damage takes; at none, the player dies.
    Health,
}

impl StatKind {
    /// Every kind, in the order the HUD shows them.
    pub const ALL: [StatKind; 1] = [StatKind::Health];

    /// What it's called, to show.
    pub fn name(self) -> &'static str {
        match self {
            StatKind::Health => "Health",
        }
    }

    /// The most a player has, and what a new (or respawned) one starts
    /// with.
    pub fn max(self) -> f32 {
        match self {
            StatKind::Health => MAX_HEALTH,
        }
    }
}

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
}

/// A player's stats, by kind. Every player the server has has every
/// kind; a client's local player has them once the server has said.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct Stats(pub BTreeMap<StatKind, Stat>);

impl Default for Stats {
    /// Every kind, full.
    fn default() -> Self {
        Self(
            StatKind::ALL
                .into_iter()
                .map(|kind| (kind, Stat::full(kind.max())))
                .collect(),
        )
    }
}

impl Stats {
    pub fn get(&self, kind: StatKind) -> Option<Stat> {
        self.0.get(&kind).copied()
    }

    pub fn get_mut(&mut self, kind: StatKind) -> Option<&mut Stat> {
        self.0.get_mut(&kind)
    }

    /// How much health is left; none without health.
    pub fn health(&self) -> f32 {
        self.get(StatKind::Health)
            .map_or(0.0, |health| health.value)
    }

    /// Whether health has run out.
    pub fn is_dead(&self) -> bool {
        self.health() <= 0.0
    }

    /// Every stat back to full.
    pub fn restore(&mut self) {
        *self = Self::default();
    }

    /// Stats with these values, saved (`players/<id>.json5`): each kind
    /// saved at its value, kept within its most; those not saved full.
    pub fn with_values(values: &BTreeMap<StatKind, f32>) -> Self {
        let mut stats = Self::default();
        for (kind, stat) in &mut stats.0 {
            if let Some(&value) = values.get(kind) {
                stat.value = if value.is_finite() {
                    value.clamp(0.0, stat.max)
                } else {
                    stat.max
                };
            }
        }
        stats
    }

    /// Each kind's value, to save.
    pub fn values(&self) -> BTreeMap<StatKind, f32> {
        self.0
            .iter()
            .map(|(&kind, stat)| (kind, stat.value))
            .collect()
    }
}

/// What took a player's health, which says how they died.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DamageCause {
    /// Landing too hard.
    Fall,
    /// A server command (`health`).
    Command,
}

impl DamageCause {
    /// How someone called `name` died of it, to tell everyone.
    pub fn death_message(self, name: &str) -> String {
        match self {
            DamageCause::Fall => format!("{name} hit the ground too hard"),
            DamageCause::Command => format!("{name} died"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn stats_start_full_and_die_at_no_health() {
        let mut stats = Stats::default();
        assert_eq!(stats.health(), MAX_HEALTH);
        assert!(!stats.is_dead());
        stats.get_mut(StatKind::Health).unwrap().change(-MAX_HEALTH);
        assert!(stats.is_dead());
        stats.restore();
        assert_eq!(stats.health(), MAX_HEALTH);
    }

    /// Saved values load kept within their most, a value that isn't a
    /// number loads full, and a kind not saved starts full.
    #[test]
    fn saved_values_round_trip_within_their_most() {
        let mut stats = Stats::default();
        stats.get_mut(StatKind::Health).unwrap().value = 42.5;
        assert_eq!(Stats::with_values(&stats.values()), stats);
        for (saved, loaded) in [(500.0, MAX_HEALTH), (-3.0, 0.0), (f32::NAN, MAX_HEALTH)] {
            let values = BTreeMap::from([(StatKind::Health, saved)]);
            assert_eq!(Stats::with_values(&values).health(), loaded);
        }
        assert_eq!(Stats::with_values(&BTreeMap::new()), Stats::default());
    }
}
