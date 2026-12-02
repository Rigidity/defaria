//! Mining: holding left click breaks the block under the crosshair after a
//! time set by its hardness.
//!
//! - A block takes [`break_time`] seconds of holding to break: its state's
//!   hardness times [`SECONDS_PER_HARDNESS`]. A block with no hardness
//!   breaks on the frame it's targeted.
//! - Tools change it ([`mining_rule`]): a block may name the kind of tool
//!   that suits it, which mines it [its speed](crate::content::ToolStats)
//!   times faster, and a level it needs. A block that needs a tool takes
//!   [`UNSUITED`] times as long without one of its kind and level, and
//!   gives nothing.
//! - Creative players break any block at once, with or without a tool:
//!   a click breaks the target, and holding on breaks the next every
//!   [`CREATIVE_REPEAT`].
//! - Releasing the button, looking at another block, the block changing
//!   (say, to another state), unlocking the cursor or opening a screen
//!   starts over.
//! - Keep holding and the next block under the crosshair starts once
//!   [`BREAK_DELAY`] has passed, so one click can't sweep through a row
//!   of blocks that break at once.
//! - The click that locks the cursor mines nothing, even if it's held.
//!
//! Breaking blocks is the server's (`defaria_server::mining`); this is
//! what both sides know of it. [`Mining`], on a player, says whether it holds the button
//! ([`Mining::holding`], which `mining_input` sets from the mouse for the
//! local player), which block is being mined and how far along it is, for
//! the cracks drawn on it and for `inspect`.

use std::time::Duration;

use bevy::prelude::*;

use crate::content::{BlockState, Content, ItemState};

/// Seconds of mining per point of hardness. Stone, at a hardness of 1.5,
/// takes a little over a second.
pub const SECONDS_PER_HARDNESS: f32 = 0.75;

/// How long after a block breaks holding on starts on the next one.
pub const BREAK_DELAY: Duration = Duration::from_millis(250);

/// How often holding the button breaks the next block in creative,
/// where blocks break at once. Short enough to clear a wall quickly,
/// long enough that a quick click breaks one block, not two. Tuned by
/// feel; retune after a playtest.
pub const CREATIVE_REPEAT: Duration = Duration::from_millis(200);

/// How many times as long a block that needs a tool takes to mine
/// without it.
pub const UNSUITED: f32 = 3.0;

/// How long a block of this hardness takes to break, in seconds.
pub fn break_time(hardness: f32) -> f32 {
    hardness.max(0.0) * SECONDS_PER_HARDNESS
}

/// How mining a block goes with what's in hand.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MiningRule {
    /// Seconds it takes to break.
    pub seconds: f32,
    /// Whether breaking it gives its item.
    pub drops: bool,
}

/// How mining `state` goes with `held` in hand: faster with a tool of the
/// kind it names, and, if it needs a level, slow and giving nothing
/// without a tool of that kind and level. A `creative` player breaks
/// anything at once.
pub fn mining_rule(
    content: &Content,
    state: BlockState,
    held: Option<ItemState>,
    creative: bool,
) -> MiningRule {
    if creative {
        return MiningRule {
            seconds: 0.0,
            drops: true,
        };
    }
    let seconds = break_time(content.state(state).hardness);
    let Some(wants) = content.block_of(state).tool.as_ref() else {
        return MiningRule {
            seconds,
            drops: true,
        };
    };
    let tool = held
        .and_then(|item| content.tool(item))
        .filter(|tool| tool.kind == wants.kind);
    match (tool, wants.level) {
        (Some(tool), level) if level.is_none_or(|level| tool.level >= level) => MiningRule {
            seconds: seconds / tool.speed,
            drops: true,
        },
        (_, None) => MiningRule {
            seconds,
            drops: true,
        },
        (_, Some(_)) => MiningRule {
            seconds: seconds * UNSUITED,
            drops: false,
        },
    }
}

/// Where mining progresses and blocks break.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct MiningSystems;

/// The block a player is mining, if any, and how far along it is.
#[derive(Component, Reflect, Debug, Clone, Copy, Default, PartialEq)]
#[reflect(Component)]
pub struct Mining {
    /// Whether the player holds the break button, and it counts: for the
    /// local player, pressed while playing with the cursor locked. Mining
    /// starts over whenever it isn't.
    pub holding: bool,
    /// The block being mined, and its state now: in a voxel of two
    /// halves, the half being mined.
    pub target: Option<(IVec3, BlockState)>,
    /// From 0 when mining starts to 1 when the block breaks.
    pub progress: f32,
    /// What's left of [`BREAK_DELAY`] (or [`CREATIVE_REPEAT`]).
    pub delay: Duration,
    /// How long the target has been mined; `progress` is this over its
    /// break time.
    pub elapsed: Duration,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::{block, fixture};

    fn pickaxe(head: &str) -> ItemState {
        let item = fixture().item("fixture:pickaxe").unwrap();
        item.state(&[("head", &format!("fixture:{head}"))]).unwrap()
    }

    fn axe() -> ItemState {
        fixture().default_item("fixture:axe").unwrap()
    }

    /// The fixture's tools read their heads' stats (iron 6 times faster,
    /// level 2; stone 4, level 1; a head with neither, the default 2, 0).
    #[test]
    fn tools_take_their_heads_stats() {
        let content = fixture();
        let tool = |item| content.tool(item).unwrap();
        assert_eq!(
            (tool(pickaxe("iron")).speed, tool(pickaxe("iron")).level),
            (6.0, 2.0)
        );
        assert_eq!(
            (tool(pickaxe("stone")).speed, tool(pickaxe("stone")).level),
            (4.0, 1.0)
        );
        assert_eq!(
            (tool(pickaxe("copper")).speed, tool(pickaxe("copper")).level),
            (2.0, 0.0)
        );
        assert_eq!(tool(axe()).kind, "axe");
        assert!(
            content
                .tool(content.default_item("fixture:stick").unwrap())
                .is_none()
        );
    }

    /// A block that needs a tool (the fixture's cobblestone: a level 1
    /// pickaxe) is mined its speed times faster with one, and slowly,
    /// giving nothing, by hand, with another kind or with too low a
    /// level. One that only suits a tool (a log, an axe) is faster with
    /// it and the same without. Others don't care.
    #[test]
    fn tools_mine_what_suits_them() {
        let content = fixture();
        let cobble = block("cobblestone");
        let base = break_time(content.state(cobble).hardness);
        let rule = |state, held| mining_rule(content, state, held, false);
        assert_eq!(
            rule(cobble, Some(pickaxe("iron"))),
            MiningRule {
                seconds: base / 6.0,
                drops: true
            }
        );
        let slow = MiningRule {
            seconds: base * UNSUITED,
            drops: false,
        };
        assert_eq!(rule(cobble, None), slow);
        assert_eq!(rule(cobble, Some(axe())), slow);
        assert_eq!(rule(cobble, Some(pickaxe("copper"))), slow, "level 0");
        // Creative players break anything at once, with anything.
        for held in [None, Some(axe()), Some(pickaxe("iron"))] {
            assert_eq!(
                mining_rule(content, cobble, held, true),
                MiningRule {
                    seconds: 0.0,
                    drops: true
                }
            );
        }

        let log = block("log");
        let base = break_time(content.state(log).hardness);
        assert_eq!(rule(log, Some(axe())).seconds, base / 6.0);
        assert_eq!(
            rule(log, None),
            MiningRule {
                seconds: base,
                drops: true
            }
        );
        let stone = block("stone");
        let base = break_time(content.state(stone).hardness);
        assert_eq!(rule(stone, Some(pickaxe("iron"))).seconds, base);
    }
}
