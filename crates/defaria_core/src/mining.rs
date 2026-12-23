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
//! - A survival player whose item can't damage the block they hit switches
//!   to the first in their hotbar that can ([`tool_slot`]; one that's
//!   venting only if no other can), unless they've turned that off (the
//!   `switch_tools` setting).
//! - A tool may heat up as it works, hit more often once it's hot, and do
//!   nothing while it vents, having overheated ([`tool_heat`]).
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
//! [`tool_heat`]: crate::tool_heat

use bevy::prelude::*;

use crate::{
    block_edit::crosshair_target,
    content::{BlockState, Content, ItemState},
    game_mode::{GameMode, item_for_block},
    hotbar::{ActiveSlot, HOTBAR_SLOTS, Hotbar, held_item},
    inventory::Inventory,
    tool_heat::{ToolHeats, pace},
    use_action::Use,
    world::{Damage, Voxels},
};

/// Seconds between hits by hand, and with a tool that doesn't say.
pub const HIT_INTERVAL: f32 = 0.25;

/// How much hardness a hit takes off a block that needs no tool, whatever
/// is in hand; less for a hit that takes less time than a hand's
/// ([`hit_damage`]).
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

/// Why hitting a block does nothing to it.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Blocked {
    /// It needs another kind of tool than what's in hand.
    Kind,
    /// It needs a higher level of the kind of tool in hand.
    Level,
    /// It can't be mined at all: a gravestone, which goes once it's
    /// emptied and would lose what it holds.
    Never,
    /// The hit would break it, but the player can't carry what it gives.
    Full,
}

/// A player's hit on `state`, at `pos`, did nothing, and why: written by
/// the server, which tells that player's client
/// ([`ServerMessage::HitBlocked`](crate::net::ServerMessage::HitBlocked)).
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct HitBlocked {
    pub player: Entity,
    pub pos: IVec3,
    pub state: BlockState,
    pub why: Blocked,
}

/// How much hardness a hit on `state` with `held` in hand takes off it, in
/// survival.
pub fn hit_rule(
    content: &Content,
    state: BlockState,
    held: Option<ItemState>,
) -> Result<f32, Blocked> {
    if content.is_grave(state) {
        return Err(Blocked::Never);
    }
    let Some(needs) = &content.state(state).tool else {
        return Ok(HAND_DAMAGE);
    };
    let tool = (held.and_then(|item| content.tool(item)))
        .filter(|tool| tool.is(&needs.kind))
        .ok_or(Blocked::Kind)?;
    match tool.works(needs) {
        true => Ok(tool.damage),
        false => Err(Blocked::Level),
    }
}

/// How much a hit that takes `seconds` does, by [`hit_rule`]: with a tool
/// that hits more often than a hand, less of what a hand does to a block
/// that needs none, so it breaks no faster.
pub fn hit_damage(
    content: &Content,
    state: BlockState,
    held: Option<ItemState>,
    seconds: f32,
) -> Result<f32, Blocked> {
    let damage = hit_rule(content, state, held)?;
    Ok(match content.state(state).tool {
        Some(_) => damage,
        None => damage * (seconds / HIT_INTERVAL).min(1.0),
    })
}

/// The hotbar slot to switch to for a hit on `state`: the first whose item
/// can damage it, if what's in hand can't ([`hit_rule`]) and any can. One
/// that's venting (by `heats`) hits nothing until it's done, so it's only
/// switched to if it's all there is.
pub fn tool_slot(
    content: &Content,
    state: BlockState,
    hotbar: &Hotbar,
    active: ActiveSlot,
    inventory: &Inventory,
    heats: Option<&ToolHeats>,
) -> Option<ActiveSlot> {
    let item = |slot| held_item(hotbar, slot, Some(inventory), GameMode::Survival);
    let works = |slot: &ActiveSlot| hit_rule(content, state, item(*slot)).is_ok();
    if works(&active) {
        return None;
    }
    let ready = |slot: &ActiveSlot| pace(content, item(*slot), heats, false).is_some();
    let mut slots = (0..HOTBAR_SLOTS).map(ActiveSlot).filter(works);
    let first = slots.next()?;
    Some(match ready(&first) {
        true => first,
        false => slots.find(ready).unwrap_or(first),
    })
}

/// How much a hit on `state` that does any damage wears what's in hand
/// ([`WEAR_PER_USE`](crate::durability::WEAR_PER_USE)): nothing unless
/// it's the kind of tool the block needs, nor on a block that breaks at
/// once.
pub fn hit_wear(content: &Content, state: BlockState, held: Option<ItemState>) -> u32 {
    let state = content.state(state);
    let Some(needs) = state.tool.as_ref().filter(|_| state.hardness > 0.0) else {
        return 0;
    };
    (held.and_then(|item| content.tool(item)))
        .filter(|tool| tool.is(&needs.kind))
        .map_or(0, |tool| tool.wear)
}

/// What a hit made with `held` that took `share` off a block of `hardness`
/// wears it: `wear`, or, for a tool held to the block
/// ([`ToolStats::steady`](crate::content::ToolStats::steady)), as much of
/// that as it did of the tool's own damage. So the beat that finishes a
/// block costs only what was left to do, and a block costs the same
/// however it's drilled.
pub fn wear_for(
    content: &Content,
    held: Option<ItemState>,
    wear: u32,
    share: u16,
    hardness: f32,
) -> u32 {
    let steady = (held.and_then(|item| content.tool(item)))
        .filter(|tool| tool.steady && tool.damage > 0.0 && wear > 0);
    let Some(tool) = steady else {
        return wear;
    };
    let dealt = f32::from(share) / f32::from(FULL_DAMAGE) * hardness;
    ((wear as f32 * dealt / tool.damage).round() as u32).max(1)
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
/// [`FULL_DAMAGE`], if it mends it: all of it for the block's own item;
/// for one of the material the block is made of, as much as the item's
/// `mends` says, or as the hardness of the block it places.
pub fn mending(content: &Content, state: BlockState, item: ItemState) -> Option<u16> {
    let mends = (content.item_state(item)?.mends.as_ref())
        .filter(|mends| content.made_of(state, &mends.material))
        .map(|mends| damage_share(mends.amount, content.state(state).hardness));
    if mends.is_some() {
        return mends;
    }
    if item_for_block(content, state) == Some(item) {
        return Some(FULL_DAMAGE);
    }
    let own = content.state(content.item_state(item)?.block?);
    (own.hardness > 0.0 && content.made_of(state, own.material.as_ref()?))
        .then(|| damage_share(own.hardness, content.state(state).hardness))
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
/// may land. The server's lands its hits; the client keeps its own
/// player's, which its hand swings by.
#[derive(Component, Reflect, Debug, Clone, Copy, Default, PartialEq)]
#[reflect(Component)]
pub struct Mining {
    /// Whether the player holds the break button, and it counts: for the
    /// local player, pressed while playing with the cursor locked.
    pub holding: bool,
    /// The button went down since the last hit: a click lands its hit even
    /// if it's let go before that may land.
    pub pressed: bool,
    /// Seconds until the next hit may land. Kept when the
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
    /// In `creative` a click waits for nothing; only holding on does.
    pub fn strikes(&mut self, delta: f32, creative: bool) -> bool {
        if creative && self.pressed {
            self.wait = 0.0;
        }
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

    /// What's in hand made no hit, venting (see `tool_heat`): the next may
    /// land once it can. Clicks meanwhile come to nothing.
    pub fn waits(&mut self) {
        self.pressed = false;
        self.wait = 0.0;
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
                    assert_eq!(rule.unwrap(), 1.0, "{kind} on {block:?}");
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
                assert_eq!(hit_rule(content, state, held), Ok(HAND_DAMAGE));
            }
        }
        let wear = |held| hit_wear(content, block("stone"), held);
        assert_eq!(wear(Some(tool("pickaxe", "iron"))), WEAR_PER_USE);
        assert_eq!((wear(Some(tool("axe", "iron"))), wear(None)), (0, 0));
    }

    /// A tool that hits more often than a hand breaks what needs none no
    /// faster than one: by as much less a hit.
    #[test]
    fn quick_tools_break_weak_things_at_a_hands_pace() {
        let content = quick();
        let quick = content.default_item("test:quick").unwrap();
        let leaves = content.default_state("fixture:leaves").unwrap();
        let hand = HAND_DAMAGE / HIT_INTERVAL;
        // As often as it hits, and hot.
        let interval = interval(&content, Some(quick), false);
        for seconds in [interval, interval / 2.0] {
            let pace = hit_damage(&content, leaves, Some(quick), seconds).unwrap() / seconds;
            assert!((pace - hand).abs() < 1e-5, "{pace}");
        }
        // One slower than a hand does what a hand does.
        assert_eq!(hit_damage(&content, leaves, None, 1.0), Ok(HAND_DAMAGE));
    }

    /// A tool held to a block, a tenth of a second a hit.
    fn quick() -> Content {
        crate::testing::test_content(&[(
            "items/quick.json5",
            r#"{ texture: "fixture:moss", unique: true, tool: { kind: "pickaxe", damage: 0.3,
                 interval: 0.1, durability: 100, wear: 0.5, steady: true } }"#,
        )])
    }

    /// What a hit of a tool held to the block costs goes by the damage it
    /// does; any other's costs what it costs.
    #[test]
    fn a_steady_tool_wears_by_the_damage_it_does() {
        let content = quick();
        let quick = content.default_item("test:quick");
        let cost =
            |held, wear, dealt: f32| wear_for(&content, held, wear, damage_share(dealt, 3.0), 3.0);
        assert_eq!(cost(quick, 500, 0.3), 500);
        assert_eq!(cost(quick, 500, 0.15), 250);
        assert_eq!(cost(quick, 500, 0.6), 1000);
        assert_eq!(cost(quick, 0, 0.3), 0);
        assert_eq!(cost(Some(tool("pickaxe", "iron")), 1000, 0.1), 1000);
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
                    let strikes = mining.strikes(1.0 / fps as f32, false);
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

    /// A block made of any wood is mended by any, and not by rock.
    #[test]
    fn any_material_a_block_may_be_made_of_mends_it() {
        let content = crate::testing::test_content(&[(
            "blocks/chest.json5",
            r##"{ model: "fixture:cube", textures: { all: "fixture:crate_side" }, hardness: 2,
                 made_of: "#wood" }"##,
        )]);
        let chest = content.default_state("test:chest").unwrap();
        let mends = |id: &str, values: &[(&str, &str)]| {
            let item = content.item(id).unwrap().state(values).unwrap();
            mending(&content, chest, item)
        };
        for wood in ["fixture:oak", "fixture:birch"] {
            assert!(
                mends("fixture:planks", &[("wood", wood)]).is_some(),
                "{wood}"
            );
        }
        assert_eq!(mends("fixture:cobblestone", &[]), None);
    }
}
