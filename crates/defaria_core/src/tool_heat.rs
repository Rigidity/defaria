//! Tools that heat up as they work: a drill (its `tool.heat`,
//! [`HeatStats`]).
//!
//! - Each hit that does damage heats the tool by the time it took, and it
//!   cools while it isn't working. From [`HeatStats::hot`] up it hits
//!   [`HeatStats::speed`] times as often. That changes nothing else about
//!   its hits, so a block takes as many, and as much wear, hot or cold.
//! - Heated all the way (1) it overheats: it does nothing while it vents
//!   ([`HeatStats::vent`]), which leaves it cold.
//! - The heat is the player's to keep ([`ToolHeats`]), one for each kind
//!   of item they've worked with lately, so a drill put away cools (or
//!   vents) as it would in hand, and is as hot as that when it's back. It
//!   isn't saved: a tool is cold when its player joins.
//!
//! The server heats tools as hits land (`defaria_server::mining`) and tells
//! the player's client, and both cool them ([`cool_tools`]), so a client
//! hears only of hits.

use bevy::prelude::*;

use crate::{
    content::{Content, HeatStats, ItemState},
    mining::interval,
};

/// How long after a hit is over the tool starts to cool, in seconds. Hits
/// land on frames, so the next is often a little late: without this a tool
/// would cool between them, the more the slower the frames, and some never
/// overheat.
pub const SETTLE: f32 = 0.1;

/// The heat a tool overheats at.
const OVERHEATED: f32 = 1.0;

/// How hot one of a player's tools is.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ToolHeat {
    pub item: ItemState,
    /// 0 (cold) to 1.
    pub heat: f32,
    /// Seconds it still vents for, having overheated.
    pub venting: f32,
    /// Seconds until it starts to cool, unless it hits again: what its last
    /// hit took, and [`SETTLE`].
    pub working: f32,
}

impl ToolHeat {
    fn cold(item: ItemState) -> Self {
        Self {
            item,
            heat: 0.0,
            venting: 0.0,
            working: 0.0,
        }
    }

    /// `seconds` go by without another hit.
    fn pass(&mut self, stats: &HeatStats, seconds: f32) {
        if self.venting > 0.0 {
            self.venting = (self.venting - seconds).max(0.0);
            self.heat = self.venting / stats.vent;
            return;
        }
        let idle = (seconds - self.working).max(0.0);
        self.working = (self.working - seconds).max(0.0);
        self.heat = (self.heat - stats.cooling * idle).max(0.0);
    }

    /// Heats it by `amount` (cools it, if that's less than 0), and
    /// overheats it at the top.
    fn add(&mut self, stats: &HeatStats, amount: f32) {
        if self.venting > 0.0 {
            return;
        }
        self.heat = (self.heat + amount).clamp(0.0, OVERHEATED);
        // A hair's leeway for hits that don't add up exactly.
        if self.heat >= OVERHEATED - 1e-4 {
            self.heat = OVERHEATED;
            self.venting = stats.vent;
            self.working = 0.0;
        }
    }

    pub fn is_cold(&self) -> bool {
        self.heat <= 0.0 && self.venting <= 0.0
    }
}

/// How hot a player's tools are: those that aren't cold.
#[derive(Component, Reflect, Debug, Clone, Default, PartialEq)]
#[reflect(Component)]
pub struct ToolHeats(pub Vec<ToolHeat>);

impl ToolHeats {
    /// How hot `item` is.
    pub fn of(&self, item: ItemState) -> ToolHeat {
        let known = self.0.iter().find(|tool| tool.item == item);
        known.copied().unwrap_or(ToolHeat::cold(item))
    }

    /// Takes `heat` as how hot its tool is.
    pub fn set(&mut self, heat: ToolHeat) {
        self.0.retain(|tool| tool.item != heat.item);
        if !heat.is_cold() {
            self.0.push(heat);
        }
    }

    /// `item` did a hit that took `seconds`. How hot that leaves it, if it
    /// heats at all.
    pub fn work(&mut self, content: &Content, item: ItemState, seconds: f32) -> Option<ToolHeat> {
        let stats = content.tool(item)?.heat?;
        let mut heat = self.of(item);
        if heat.venting <= 0.0 {
            heat.working = seconds + SETTLE;
        }
        heat.add(&stats, stats.heating * seconds);
        self.set(heat);
        Some(heat)
    }

    /// Heats `item` by `amount`, or cools it by one less than 0: what
    /// scripts do. How hot that leaves it, if it heats at all.
    pub fn add(&mut self, content: &Content, item: ItemState, amount: f32) -> Option<ToolHeat> {
        let stats = content.tool(item)?.heat?;
        let mut heat = self.of(item);
        heat.add(&stats, amount);
        self.set(heat);
        Some(heat)
    }

    /// `seconds` go by: tools cool and vent.
    fn pass(&mut self, content: &Content, seconds: f32) {
        self.0.retain_mut(|tool| {
            let Some(stats) = content.tool(tool.item).and_then(|tool| tool.heat) else {
                return false;
            };
            tool.pass(&stats, seconds);
            !tool.is_cold()
        });
    }
}

/// Cools every player's tools.
pub fn cool_tools(time: Res<Time>, content: Res<Content>, mut players: Query<&mut ToolHeats>) {
    for mut heats in &mut players {
        if !heats.0.is_empty() {
            heats.pass(&content, time.delta_secs());
        }
    }
}

/// How long a hit that takes `seconds`, with `held` in hand `heat` hot,
/// keeps its player from the next: what it takes, and if it overheats the
/// tool, as long as that vents.
pub fn busy(content: &Content, held: Option<ItemState>, heat: f32, seconds: f32) -> f32 {
    let vent = held.and_then(|item| {
        let stats = content.tool(item)?.heat?;
        let mut after = ToolHeat {
            heat,
            ..ToolHeat::cold(item)
        };
        after.add(&stats, stats.heating * seconds);
        Some(after.venting)
    });
    seconds + vent.unwrap_or(0.0)
}

/// How a hit made now with an item goes: how long it takes, in seconds,
/// and how hot the item is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pace {
    pub seconds: f32,
    pub heat: f32,
}

/// How a hit with `held` in hand goes, whatever it hits, or `None` while
/// that vents and makes none. In `creative` heat is nothing to it.
pub fn pace(
    content: &Content,
    held: Option<ItemState>,
    heats: Option<&ToolHeats>,
    creative: bool,
) -> Option<Pace> {
    let seconds = interval(content, held, creative);
    let stats = held.and_then(|item| content.tool(item)?.heat);
    let (Some(item), Some(stats), Some(heats), false) = (held, stats, heats, creative) else {
        return Some(Pace { seconds, heat: 0.0 });
    };
    let ToolHeat { heat, venting, .. } = heats.of(item);
    if venting > 0.0 {
        return None;
    }
    let speed = if heat >= stats.hot { stats.speed } else { 1.0 };
    Some(Pace {
        seconds: seconds / speed,
        heat,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        mining::CREATIVE_REPEAT,
        testing::{HAND_INTERVAL, test_content},
    };

    /// Heats fully in 4 seconds of work, cools in 1, vents for 2, and is
    /// twice as fast from half way.
    fn content() -> (Content, ItemState) {
        let content = test_content(&[(
            "items/borer.json5",
            r#"{ texture: "fixture:moss", tool: { kind: "pickaxe", damage: 0.1, interval: 0.1,
                 heat: { heating: 0.25, cooling: 1, hot: 0.5, speed: 2, vent: 2 } } }"#,
        )]);
        let borer = content.default_item("test:borer").unwrap();
        (content, borer)
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    /// Work heats it, and time cools it, but not the time its last hit
    /// took.
    #[test]
    fn it_heats_as_it_works_and_cools_after() {
        let (content, borer) = content();
        let mut heats = ToolHeats::default();
        for _ in 0..10 {
            heats.work(&content, borer, 0.1);
            heats.pass(&content, 0.1);
        }
        assert!(close(heats.of(borer).heat, 0.25), "{heats:?}");
        // Not at once, then a tenth in each tenth of a second.
        heats.pass(&content, SETTLE);
        assert!(close(heats.of(borer).heat, 0.25), "{heats:?}");
        heats.pass(&content, 0.2);
        assert!(close(heats.of(borer).heat, 0.05), "{heats:?}");
        heats.pass(&content, 0.1);
        assert_eq!(heats, ToolHeats::default(), "cold tools aren't kept");
        // What doesn't heat isn't either.
        let stick = content.default_item("fixture:stick").unwrap();
        assert_eq!(heats.work(&content, stick, 1.0), None);
        assert_eq!(heats, ToolHeats::default());
    }

    /// At the top it vents, all of its time whatever's done meanwhile, and
    /// is cold after.
    #[test]
    fn it_overheats_and_vents() {
        let (content, borer) = content();
        let mut heats = ToolHeats::default();
        for _ in 0..40 {
            assert_eq!(heats.of(borer).venting, 0.0);
            heats.work(&content, borer, 0.1);
            heats.pass(&content, 0.1);
        }
        assert!(close(heats.of(borer).venting, 1.9), "{heats:?}");
        heats.add(&content, borer, -1.0);
        heats.work(&content, borer, 0.1);
        heats.pass(&content, 1.8);
        assert!(heats.of(borer).venting > 0.05);
        heats.pass(&content, 0.2);
        assert_eq!(heats, ToolHeats::default());
    }

    /// It hits more often from where it says it's hot, and not at all
    /// while it vents. In creative it's as any other item.
    #[test]
    fn hot_is_faster() {
        let (content, borer) = content();
        let at = |heat, venting, creative| {
            let heats = ToolHeats(vec![ToolHeat {
                heat,
                venting,
                ..ToolHeat::cold(borer)
            }]);
            pace(&content, Some(borer), Some(&heats), creative).map(|pace| pace.seconds)
        };
        assert_eq!(at(0.49, 0.0, false), Some(0.1));
        assert_eq!(at(0.5, 0.0, false), Some(0.05));
        assert_eq!(at(1.0, 0.5, false), None);
        assert_eq!(at(1.0, 0.5, true), Some(CREATIVE_REPEAT));
        assert_eq!(
            pace(&content, None, None, false).unwrap().seconds,
            HAND_INTERVAL
        );
    }
}
