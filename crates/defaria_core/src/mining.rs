//! Mining: hits on the block under the crosshair, each of which damages
//! it, until it breaks.
//!
//! - Left click hits the block under the crosshair, and holding it hits
//!   again every [`interval`]. Clicking can't hit faster than holding, so
//!   the two come to the same.
//! - A hit takes hardness off the block: a tool's [`damage`], or
//!   [`HAND_DAMAGE`] ([`hit_rule`]). It breaks once its hardness is gone; a
//!   block with none breaks on the first hit.
//! - The damage stays when the player stops: it's part of the world (see
//!   [`Chunk::damage_at`]), saved with it and the same for everyone, until
//!   the block breaks or is mended ([`mending`]). Each half of a voxel of
//!   two has its own.
//! - A block may need a tool (its [`State::tool`], from the material it's
//!   mostly made of): only one of that kind and level damages it. What
//!   can't damage a block does nothing to it ([`Blocked`]). A block that
//!   needs none breaks by hand, or with anything held.
//! - Creative players break any block at once, with or without a tool: a
//!   click breaks the target, and holding on breaks the next every
//!   [`CREATIVE_REPEAT`].
//! - The click that locks the cursor mines nothing, even if it's held.
//!
//! Damaging and breaking blocks is the server's
//! (`defaria_server::mining`); this is what both sides know of it.
//!
//! [`damage`]: crate::content::ToolStats::damage
//! [`Chunk::damage_at`]: crate::world::Chunk::damage_at
//! [`State::tool`]: crate::content::State::tool

use bevy::prelude::*;

use crate::{
    block_edit::crosshair_target,
    content::{BlockState, Content, ItemState},
    game_mode::item_for_block,
    use_action::Use,
    world::{Damage, Voxels},
};

/// Seconds between hits by hand, and with a tool that doesn't say.
pub const HIT_INTERVAL: f32 = 0.25;

/// How much hardness a hit takes off a block that needs no tool, whatever
/// is in hand.
pub const HAND_DAMAGE: f32 = 0.2;

/// How often holding the button breaks the next block in creative, in
/// seconds, where blocks break at once. Short enough to clear a wall
/// quickly, long enough that a quick click breaks one block, not two.
/// Tuned by feel; retune after a playtest.
pub const CREATIVE_REPEAT: f32 = 0.2;

/// The damage that breaks a block: what a block's damage is a share of,
/// so it holds whatever its hardness becomes.
pub const FULL_DAMAGE: u16 = u16::MAX;

/// `amount` of hardness as a share of a block of `hardness`, of
/// [`FULL_DAMAGE`]. Rounded up, so as many hits as it should take always
/// do.
pub fn damage_share(amount: f32, hardness: f32) -> u16 {
    if amount <= 0.0 {
        0
    } else if hardness <= amount {
        FULL_DAMAGE
    } else {
        let share = f64::from(amount) / f64::from(hardness);
        (share * f64::from(FULL_DAMAGE)).ceil() as u16
    }
}

/// `share` of a block of `hardness` as an amount of hardness.
pub fn damage_amount(share: u16, hardness: f32) -> f32 {
    f32::from(share) / f32::from(FULL_DAMAGE) * hardness
}

/// Why hitting a block does nothing to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blocked {
    /// It needs another kind of tool than what's in hand.
    Kind,
    /// It needs a higher level of the kind of tool in hand.
    Level,
    /// It can't be mined at all: a gravestone, which goes once it's
    /// emptied and would lose what it holds.
    Never,
}

/// What a hit does to a block.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HitRule {
    /// How much hardness it takes off.
    pub damage: f32,
    /// How much it wears the tool in hand
    /// ([`WEAR_PER_USE`](crate::durability::WEAR_PER_USE)): nothing where
    /// the block needs no tool.
    pub wear: u32,
}

/// What hitting `state` with `held` in hand does, in survival.
pub fn hit_rule(
    content: &Content,
    state: BlockState,
    held: Option<ItemState>,
) -> Result<HitRule, Blocked> {
    if content.is_grave(state) {
        return Err(Blocked::Never);
    }
    let state = content.state(state);
    let Some(needs) = &state.tool else {
        return Ok(HitRule {
            damage: HAND_DAMAGE,
            wear: 0,
        });
    };
    let tool = (held.and_then(|item| content.tool(item)))
        .filter(|tool| tool.is(&needs.kind))
        .ok_or(Blocked::Kind)?;
    if !tool.works(needs) {
        return Err(Blocked::Level);
    }
    Ok(HitRule {
        damage: tool.damage,
        // What breaks at once costs nothing.
        wear: if state.hardness > 0.0 { tool.wear } else { 0 },
    })
}

/// What a player's hits land on: a block, or the half of two under the
/// crosshair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Aimed {
    pub pos: IVec3,
    /// Which of the voxel's parts ([`VoxelBlock::parts`]) it is, and that
    /// part's state.
    ///
    /// [`VoxelBlock::parts`]: crate::world::VoxelBlock::parts
    pub part: usize,
    pub state: BlockState,
}

/// The block under the crosshair of a player with these eyes.
pub fn aim(content: &Content, eyes: &Transform, voxels: &Voxels) -> Option<Aimed> {
    let hit = crosshair_target(eyes, content, voxels)?;
    let block = voxels.block(hit.block)?;
    let part = block.part_index(hit.shape_box);
    Some(Aimed {
        pos: hit.block,
        part,
        state: block.parts()[part],
    })
}

/// Seconds between hits with `held` in hand, whatever they hit.
pub fn interval(content: &Content, held: Option<ItemState>, creative: bool) -> f32 {
    if creative {
        return CREATIVE_REPEAT;
    }
    (held.and_then(|item| content.tool(item))).map_or(HIT_INTERVAL, |tool| tool.interval)
}

/// How much damage one `item` takes back from `state`, as a share of
/// [`FULL_DAMAGE`], if it mends it: all of it for the block's own item, or
/// as much as the item's `mends` says for one of the material the block is
/// made of.
pub fn mending(content: &Content, state: BlockState, item: ItemState) -> Option<u16> {
    let mends = (content.item_state(item)?.mends.as_ref())
        .filter(|mends| content.state(state).material.as_ref() == Some(&mends.material))
        .map(|mends| damage_share(mends.amount, content.state(state).hardness));
    if mends.is_some() {
        return mends;
    }
    (item_for_block(content, state) == Some(item)).then_some(FULL_DAMAGE)
}

/// What a use mends: the block under the crosshair, or the half of two,
/// which is damaged and which the item in hand mends. A player sneaking
/// mends nothing, so they can place the item instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mend {
    pub pos: IVec3,
    /// The block mended, or the half.
    pub state: BlockState,
    /// The voxel's damage afterwards.
    pub damage: Damage,
}

/// What `using` with `item` in hand mends, if anything.
pub fn mend(content: &Content, voxels: &Voxels, using: &Use, item: ItemState) -> Option<Mend> {
    let hit = using.target.filter(|_| !using.sneak)?;
    let mut damage = voxels.damage(hit.block);
    if damage == [0; 2] {
        return None;
    }
    let block = voxels.block(hit.block)?;
    let part = block.part_index(hit.shape_box);
    if damage[part] == 0 {
        return None;
    }
    let state = block.parts()[part];
    damage[part] = damage[part].saturating_sub(mending(content, state, item)?);
    Some(Mend {
        pos: hit.block,
        state,
        damage,
    })
}

/// Where hits land and blocks break.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct MiningSystems;

/// A player's mining: whether it holds the button, and when its next hit
/// may land.
#[derive(Component, Reflect, Debug, Clone, Copy, Default, PartialEq)]
#[reflect(Component)]
pub struct Mining {
    /// Whether the player holds the break button, and it counts: for the
    /// local player, pressed while playing with the cursor locked.
    pub holding: bool,
    /// The button went down since the last hit: a click lands its hit even
    /// if it's let go before that may land.
    pub pressed: bool,
    /// The block it's hitting, or the half of two (the server's).
    pub target: Option<(IVec3, BlockState)>,
    /// Seconds until the next hit may land (the server's). Kept when the
    /// button's let go, so clicking is no faster than holding.
    pub wait: f32,
}

impl Mining {
    /// Presses or lets go of the button.
    pub fn hold(&mut self, holding: bool) {
        self.pressed |= holding && !self.holding;
        self.holding = holding;
    }

    /// Whether a hit lands this frame, `delta` seconds long, and counts
    /// the wait down. [`Mining::struck`] says how long the next one takes.
    pub fn strikes(&mut self, delta: f32) -> bool {
        // Past the end of a wait, what's over counts towards the next, so
        // how often hits land doesn't depend on the frame rate.
        self.wait = if self.wait > 0.0 {
            self.wait - delta
        } else {
            0.0
        };
        // A hair's leeway, for frames that don't add up to the wait exactly.
        let strikes = self.wait <= 1e-4 && (self.holding || self.pressed);
        if !strikes {
            self.wait = self.wait.max(0.0);
        }
        strikes
    }

    /// A hit landed: the next may in `interval` seconds.
    pub fn struck(&mut self, interval: f32) {
        self.pressed = false;
        // At most one behind, however long the frame was.
        self.wait = (self.wait + interval).max(1e-3);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        content::{block, fixture},
        durability::WEAR_PER_USE,
    };

    fn tool(kind: &str, head: &str) -> ItemState {
        let item = fixture().item(&format!("fixture:{kind}")).unwrap();
        item.state(&[("head", &format!("fixture:{head}"))]).unwrap()
    }

    fn state(id: &str, values: &[(&str, &str)]) -> BlockState {
        fixture()
            .block_state(&format!("fixture:{id}"), values)
            .unwrap()
    }

    /// The fixture's tools read their heads' stats (iron 1 damage, level
    /// 2; stone 0.7, level 1; a head with neither, the default 0.35, 0).
    #[test]
    fn tools_take_their_heads_stats() {
        let content = fixture();
        let stats = |item| {
            let tool = content.tool(item).unwrap();
            (tool.damage, tool.level)
        };
        assert_eq!(stats(tool("pickaxe", "iron")), (1.0, 2.0));
        assert_eq!(stats(tool("pickaxe", "stone")), (0.7, 1.0));
        assert_eq!(stats(tool("pickaxe", "copper")), (0.35, 0.0));
        assert!(content.tool(tool("axe", "iron")).unwrap().is("axe"));
        let stick = content.default_item("fixture:stick").unwrap();
        assert!(content.tool(stick).is_none());
    }

    /// Only the kind of tool a block's main material needs damages it;
    /// another kind, a hand or anything else does nothing.
    #[test]
    fn only_the_right_kind_of_tool_damages_a_block() {
        let content = fixture();
        let stick = content.default_item("fixture:stick").unwrap();
        for (block, right) in [
            (block("stone"), "pickaxe"),
            (block("log"), "axe"),
            (block("planks"), "axe"),
            (block("soil"), "shovel"),
        ] {
            for kind in ["pickaxe", "axe", "shovel"] {
                let rule = hit_rule(content, block, Some(tool(kind, "iron")));
                if kind == right {
                    assert_eq!(rule.unwrap().damage, 1.0, "{kind} on {block:?}");
                } else {
                    assert_eq!(rule, Err(Blocked::Kind), "{kind} on {block:?}");
                }
            }
            for held in [None, Some(stick)] {
                assert_eq!(hit_rule(content, block, held), Err(Blocked::Kind));
            }
        }
    }

    /// The level a block needs comes from its materials: iron ore in rock
    /// asks for more than the rock does. A block's own `tool.level` is
    /// over that. The right kind at too low a level does nothing.
    #[test]
    fn the_right_tool_at_too_low_a_level_does_nothing() {
        let content = fixture();
        let ore = |ore| state("stone", &[("ore", ore)]);
        let works = |state, head| hit_rule(content, state, Some(tool("pickaxe", head))).is_ok();
        for (state, needs) in [
            (block("stone"), 0),
            (ore("fixture:copper"), 0),
            (ore("fixture:iron"), 1),
            (ore("fixture:gold"), 2),
            // Its own `tool.level`.
            (block("cobblestone"), 1),
        ] {
            assert_eq!(works(state, "copper"), needs == 0, "{state:?}, level 0");
            assert_eq!(works(state, "stone"), needs <= 1, "{state:?}, level 1");
            assert!(works(state, "iron"), "{state:?}, level 2");
        }
        assert_eq!(
            hit_rule(content, ore("fixture:gold"), Some(tool("pickaxe", "stone"))),
            Err(Blocked::Level)
        );
    }

    /// What needs no tool breaks by hand, no faster and at no cost with
    /// one.
    #[test]
    fn what_needs_no_tool_breaks_by_hand() {
        let content = fixture();
        for state in [block("leaves"), block("daisy"), block("glass")] {
            for held in [None, Some(tool("pickaxe", "iron"))] {
                assert_eq!(
                    hit_rule(content, state, held),
                    Ok(HitRule {
                        damage: HAND_DAMAGE,
                        wear: 0
                    })
                );
            }
        }
        let rule = hit_rule(content, block("stone"), Some(tool("pickaxe", "iron")));
        assert_eq!(rule.unwrap().wear, WEAR_PER_USE);
    }

    /// As many hits as a block's hardness takes, never one more from
    /// rounding.
    #[test]
    fn shares_of_damage_add_up() {
        for hits in 1..200u32 {
            let share = u32::from(damage_share(1.0, hits as f32));
            assert!(share * hits >= u32::from(FULL_DAMAGE), "{hits}");
            assert!(share * (hits - 1) < u32::from(FULL_DAMAGE), "{hits}");
        }
        assert_eq!(damage_share(0.0, 1.0), 0);
        assert_eq!(damage_share(0.1, 0.0), FULL_DAMAGE);
        assert_eq!(damage_share(f32::INFINITY, 3.0), FULL_DAMAGE);
    }

    /// Hits land every interval, however long the frames are, and however
    /// the button's pressed: clicking on every other frame is no faster
    /// than holding, and no slower.
    #[test]
    fn clicking_is_no_faster_than_holding() {
        let hits = |fps: u32, click: bool| {
            let mut mining = Mining::default();
            (0..fps * 10)
                .filter(|frame| {
                    mining.hold(!click || frame % 2 == 0);
                    let strikes = mining.strikes(1.0 / fps as f32);
                    if strikes {
                        mining.struck(0.25);
                    }
                    strikes
                })
                .count()
        };
        for fps in [24, 60, 144] {
            for click in [false, true] {
                let hits = hits(fps, click);
                assert!((40..=41).contains(&hits), "{hits} at {fps}, click {click}");
            }
        }
    }

    /// A block's own item mends all of it; an item with `mends`, its
    /// amount, on blocks made of the material.
    #[test]
    fn a_blocks_own_material_mends_it() {
        let content = fixture();
        let casing = block("machine_casing");
        let own = item_for_block(content, casing).unwrap();
        assert_eq!(mending(content, casing, own), Some(FULL_DAMAGE));
        let ingot = |metal| {
            let item = content.item("fixture:ingot").unwrap();
            item.state(&[("metal", metal)]).unwrap()
        };
        // 1 of its hardness of 2.
        assert_eq!(
            mending(content, casing, ingot("fixture:iron")),
            Some(damage_share(1.0, 2.0))
        );
        assert_eq!(mending(content, casing, ingot("fixture:gold")), None);
        assert_eq!(mending(content, block("stone"), own), None);
    }
}
