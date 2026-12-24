//! Mining: hits on the block under each player's crosshair, which damage
//! it and break it (see `defaria_core::mining` for the rules, and
//! [`Mining`], which both sides know).
//!
//! A frame's hits go through three steps: [`strike`] aims each and works
//! out what it does ([`IncomingHits`]), mods' scripts change that
//! ([`HitFilter`]), and [`land_hits`] does it to the world. A hit that
//! fells a tree goes through two more: scripts change what comes down
//! ([`FellFilter`]), and [`felling::fell_trees`] brings it down.

use bevy::prelude::*;

use defaria_core::effect::{BlockEffect, BlockEffectKind};
use defaria_core::mining::{
    Aimed, Blocked, FULL_DAMAGE, HitBlocked, Mining, MiningSystems, aim, damage_share, hit_damage,
    hit_wear, mend, tool_slot, wear_for,
};

use crate::{
    block_edit::{BlockEditSystems, DropRng},
    support::{around, leave_drops, unsupported},
    tool_heat::ToolHeatPlugin,
};
use defaria_core::{
    content::{BlockState, Content, ItemState},
    game_mode::{GameMode, harvest, rolled, use_up, with_all},
    hotbar::{ActiveSlot, Hotbar, held_item},
    inventory::Inventory,
    player::{Eyes, Player},
    tool_heat::{Pace, ToolHeats, pace},
    use_action::{UseAction, UseStep},
    world::{RemeshChunks, VoxelBlock, Voxels},
};

mod felling;
pub use felling::{Fell, FellFilter, FelledDrops, IncomingFells};

pub struct MiningPlugin;

impl Plugin for MiningPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<Mining>()
            .register_type::<SwitchTools>()
            .init_resource::<DropRng>()
            .init_resource::<IncomingHits>()
            .init_resource::<IncomingFells>()
            .add_message::<BlockMined>()
            .add_message::<HitLanded>()
            .add_message::<HitBlocked>()
            .add_message::<BlockEffect>()
            .add_observer(give_the_player_mining)
            .add_plugins(ToolHeatPlugin)
            .configure_sets(
                Update,
                (HitFilter, FellFilter).chain().in_set(MiningSystems),
            )
            .add_systems(
                Update,
                (
                    // After placing, so the two edits on one frame always
                    // land in the same order. Before remeshing, so a break
                    // shows this frame.
                    (
                        strike.before(HitFilter),
                        land_hits.after(HitFilter).before(FellFilter),
                        felling::fell_trees.after(FellFilter),
                    )
                        .in_set(MiningSystems)
                        .after(BlockEditSystems)
                        .before(RemeshChunks),
                    mend_block.in_set(UseStep::Mend),
                ),
            );
    }
}

/// A player mined the block at `pos`, which was `old` (the half of two
/// they mined, in a voxel of two). Not sent for what broke with it.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockMined {
    pub player: Entity,
    pub pos: IVec3,
    pub old: BlockState,
}

/// A survival player's hit damaged a block.
#[derive(Message, Debug, Clone, Copy, PartialEq)]
pub struct HitLanded {
    pub player: Entity,
    /// What was in their hand, and how much the hit wears it (see
    /// `durability`): 0 where the block needs no tool.
    pub item: Option<ItemState>,
    pub wear: u32,
    /// Seconds until their next can land: how long it kept them busy.
    pub seconds: f32,
}

/// A hit about to land.
#[derive(Debug, Clone, PartialEq)]
pub struct IncomingHit {
    pub player: Entity,
    pub pos: IVec3,
    /// Which of its [`VoxelBlock::parts`] it's on, and that part's state.
    pub part: usize,
    pub state: BlockState,
    /// What's in the player's hand.
    pub item: Option<ItemState>,
    /// How much hardness it takes off, 0 for a hit that does nothing.
    pub damage: f32,
    /// How much it wears `item`, if it does any damage.
    pub wear: u32,
    /// Why it does nothing, if the block and what's in hand say so.
    pub blocked: Option<Blocked>,
    /// How hot `item` is, 0 to 1 (see `tool_heat`).
    pub heat: f32,
    /// Seconds until the player's next hit can land.
    pub seconds: f32,
    pub creative: bool,
}

/// This frame's hits, before they land: what [`HitFilter`] changes.
#[derive(Resource, Debug, Default)]
pub struct IncomingHits(pub Vec<IncomingHit>);

/// Where scripts change the hits about to land (`script::hit`).
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct HitFilter;

/// Whether a player's hits switch them to a tool that works
/// ([`tool_slot`]): their client's `switch_tools` setting.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub struct SwitchTools(pub bool);

impl Default for SwitchTools {
    fn default() -> Self {
        Self(true)
    }
}

fn give_the_player_mining(add: On<Add<Player>>, mut commands: Commands) {
    commands
        .entity(add.entity)
        .insert(Mining::default())
        .insert_if_new(SwitchTools::default());
}

/// Aims a hit at the block under the crosshair of each player whose next
/// one may land, first putting a tool that works in their hand if theirs
/// doesn't. The server does that, not the client, so that hit is judged by
/// the item it's made with, and the client is told
/// (`server::send_player_state`). A player whose tool is venting hits
/// nothing until it has.
fn strike(
    time: Res<Time>,
    content: Res<Content>,
    mut miners: Query<(
        Entity,
        Eyes,
        &mut Mining,
        Option<(&Inventory, &GameMode)>,
        Option<(&Hotbar, &mut ActiveSlot)>,
        Option<&SwitchTools>,
        Option<&ToolHeats>,
    )>,
    voxels: Voxels,
    mut hits: ResMut<IncomingHits>,
) {
    hits.0.clear();
    for (player, eyes, mut mining, carrier, mut hand, switches, heats) in &mut miners {
        let mut now = *mining;
        // A miner with no game mode (some tests' bare players) mines by
        // survival's rules, giving nothing.
        let creative = carrier.is_some_and(|(_, mode)| mode.is_creative());
        if now.strikes(time.delta_secs(), creative) {
            let aimed = aim(&content, &eyes.transform(), &voxels);
            if let (Some(aimed), Some((hotbar, active)), Some((inventory, _))) =
                (aimed, &mut hand, carrier)
                && !creative
                && switches.is_some_and(|switches| switches.0)
                && let Some(slot) =
                    tool_slot(&content, aimed.state, hotbar, **active, inventory, heats)
            {
                **active = slot;
            }
            let item = hand.and_then(|(hotbar, active)| match carrier {
                Some((inventory, &mode)) => held_item(hotbar, *active, Some(inventory), mode),
                None => hotbar.item(*active),
            });
            let Some(Pace { seconds, heat }) = pace(&content, item, heats, creative) else {
                now.waits();
                mining.set_if_neq(now);
                continue;
            };
            let hit = aimed.map(|Aimed { pos, part, state }| {
                let rule = match creative && content.is_mineable(state) {
                    true => Ok(f32::INFINITY),
                    false => hit_damage(&content, state, item, seconds),
                };
                IncomingHit {
                    player,
                    pos,
                    part,
                    state,
                    item,
                    damage: rule.unwrap_or(0.0),
                    wear: hit_wear(&content, state, item),
                    blocked: rule.err(),
                    heat,
                    seconds,
                    creative,
                }
            });
            hits.0.extend(hit);
            // A swing at nothing takes as long as one that hits, as the
            // player sees their hand do.
            now.struck(seconds);
        }
        mining.set_if_neq(now);
    }
}

/// Does what this frame's hits do: damages each block hit, and breaks
/// those with none of their hardness left, but for the logs of trees that
/// come down whole ([`IncomingFells`]).
fn land_hits(
    content: Res<Content>,
    mut hits: ResMut<IncomingHits>,
    mut fells: ResMut<IncomingFells>,
    // What a miner gets for it, in survival.
    mut carriers: Query<(&mut Inventory, &GameMode)>,
    players: Query<&Player>,
    mut commands: Commands,
    mut voxels: Voxels,
    mut rng: ResMut<DropRng>,
    mut mined: MessageWriter<BlockMined>,
    mut landed: MessageWriter<HitLanded>,
    mut blocked: MessageWriter<HitBlocked>,
    mut effects: MessageWriter<BlockEffect>,
) {
    for hit in hits.0.drain(..) {
        let IncomingHit {
            player, pos, state, ..
        } = hit;
        // Coming down already, by another hit this frame.
        if fells.0.iter().any(|fell| fell.logs.contains(&pos)) {
            continue;
        }
        // Gone since it was aimed: another hit this frame broke it, or a
        // script changed it.
        let Some(whole) = voxels
            .block(pos)
            .filter(|whole| whole.parts().get(hit.part) == Some(&state))
        else {
            continue;
        };
        let mut damage = voxels.damage(pos);
        let hardness = content.state(state).hardness;
        let left = FULL_DAMAGE - damage[hit.part];
        let cut = carriers.get(player).ok().and_then(|(inventory, _)| {
            let player = players.get(player).ok()?;
            felling::plan(&content, &voxels, inventory, player, &hit, left, &fells.0)
        });
        let share = cut
            .as_ref()
            .map_or_else(|| damage_share(hit.damage, hardness), |cut| cut.share);
        damage[hit.part] = damage[hit.part].saturating_add(share);
        if damage[hit.part] == FULL_DAMAGE
            && let Some(cut) = &cut
            && let Ok((inventory, _)) = carriers.get(player)
        {
            let rolled = rolled(&content, state, hit.item, &mut rng.0);
            if with_all(inventory, &content, &rolled).is_some() {
                fells.0.push(Fell {
                    logs: [pos]
                        .into_iter()
                        .chain(cut.others.iter().copied())
                        .collect(),
                    stem: cut.stem.clone(),
                    wear: cut.wear,
                    drops: FelledDrops::default(),
                    rolled,
                    hit,
                });
            } else {
                blocked.write(HitBlocked {
                    player,
                    pos,
                    state,
                    why: Blocked::Full,
                });
                effects.write(BlockEffect {
                    pos,
                    state,
                    kind: BlockEffectKind::Blocked,
                });
            }
            continue;
        }
        let mut why = None;
        let kind = if share == 0 {
            why = hit.blocked;
            BlockEffectKind::Blocked
        } else if damage[hit.part] < FULL_DAMAGE {
            voxels.set_damage(pos, damage);
            BlockEffectKind::Hit
        } else if break_block(
            &content,
            &mut voxels,
            carriers.get_mut(player).ok(),
            pos,
            whole,
            state,
            hit.item,
            &mut rng.0,
            &mut commands,
        ) {
            mined.write(BlockMined {
                player,
                pos,
                old: state,
            });
            BlockEffectKind::Broken
        } else {
            why = Some(Blocked::Full);
            BlockEffectKind::Blocked
        };
        if let Some(why) = why {
            blocked.write(HitBlocked {
                player,
                pos,
                state,
                why,
            });
        }
        effects.write(BlockEffect { pos, state, kind });
        if kind != BlockEffectKind::Blocked && !hit.creative {
            landed.write(HitLanded {
                player,
                item: hit.item,
                wear: cut.map_or_else(
                    || wear_for(&content, hit.item, hit.wear, share.min(left), hardness),
                    |cut| cut.wear,
                ),
                seconds: hit.seconds,
            });
        }
    }
}

/// Breaks the part `state` of the block `whole` at `pos`, giving what it
/// drops to who mined it with `held` in hand, and returns whether it broke:
/// in survival what it drops has to fit in their inventory, or it stays
/// put.
fn break_block(
    content: &Content,
    voxels: &mut Voxels,
    mut carrier: Option<(Mut<Inventory>, &GameMode)>,
    pos: IVec3,
    whole: VoxelBlock,
    state: BlockState,
    held: Option<ItemState>,
    rng: &mut u64,
    commands: &mut Commands,
) -> bool {
    if let Some((inventory, mode)) = &mut carrier
        && harvest(**mode, inventory, content, state, held, rng).is_err()
    {
        return false;
    }
    // The other half stays.
    voxels.set(pos, content.without(whole, state));
    harvest_resting(
        content,
        voxels,
        carrier.map(|(inventory, mode)| (inventory.into_inner(), *mode)),
        pos,
        held,
        rng,
        commands,
    );
    true
}

fn harvest_resting(
    content: &Content,
    voxels: &mut Voxels,
    mut carrier: Option<(&mut Inventory, GameMode)>,
    pos: IVec3,
    held: Option<ItemState>,
    rng: &mut u64,
    commands: &mut Commands,
) {
    // What rested on it and needed it (a flower on grass, a wire on a
    // wall) breaks with it, into the same inventory if it fits.
    for pos in around(pos) {
        if let Some(resting) = unsupported(content, voxels, pos) {
            // What didn't fit, or `None` with nobody to carry it.
            let left = carrier.as_mut().map(|(inventory, mode)| {
                harvest(*mode, inventory, content, resting, held, rng)
                    .err()
                    .unwrap_or_default()
            });
            voxels.set(pos, BlockState::AIR);
            // That's lost, unless it `drops_unsupported`.
            let drops = || left.unwrap_or_else(|| rolled(content, resting, held, rng));
            leave_drops(content, resting, drops, pos, commands);
        }
    }
}

/// Mends the damaged block each player uses with something that mends it
/// in hand, using one up.
fn mend_block(
    content: Res<Content>,
    mut players: Query<(
        &mut UseAction,
        &Hotbar,
        &ActiveSlot,
        Option<&mut Inventory>,
        Option<&GameMode>,
    )>,
    mut voxels: Voxels,
    mut effects: MessageWriter<BlockEffect>,
) {
    for (mut action, hotbar, active, inventory, mode) in &mut players {
        let (Some(using), Some(item)) = (action.pending(), hotbar.item(*active)) else {
            continue;
        };
        let Some(mend) = mend(&content, &voxels, &using, item) else {
            continue;
        };
        let mode = mode.copied().unwrap_or_default();
        if !use_up(mode, inventory.map(Mut::into_inner), item) {
            continue;
        }
        action.claim();
        voxels.set_damage(mend.pos, mend.damage);
        effects.write(BlockEffect {
            pos: mend.pos,
            state: mend.state,
            kind: BlockEffectKind::Mended,
        });
    }
}

#[cfg(test)]
mod tests;
