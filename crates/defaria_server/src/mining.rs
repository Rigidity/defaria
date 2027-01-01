//! Mining: hits on the block under each player's crosshair, which damage
//! it and break it (see `defaria_core::mining` for the rules, and
//! [`Mining`], which both sides know).
//!
//! A frame's hits go through three steps: [`strike`] aims each and works
//! out what it does ([`IncomingHits`]), mods' scripts change that
//! ([`HitFilter`]), and [`land_hits`] does it to the world, taking up a
//! crate or the like with what it holds ([`packed`]). A hit that
//! fells a tree goes through two more: scripts change what comes down
//! ([`FellFilter`]), and [`felling::fell_trees`] brings it down.

use std::sync::Arc;

use bevy::{platform::collections::HashMap, prelude::*};

use defaria_core::effect::{BlockEffect, BlockEffectKind};
use defaria_core::mining::{
    Aimed, Blocked, FULL_DAMAGE, HitBlocked, Mining, MiningSystems, aim, damage_share, hit_damage,
    hit_wear, tool_slot, wear_for, why_blocked, wielded,
};

use crate::{
    block_edit::{BlockEditSystems, DropRng},
    dropped_item::drop_resting,
    laid_item::{self, NewlyLaid},
    packed::{self, PlacedContents},
    support::{around, leave_drops, unsupported},
    tool_heat::ToolHeatPlugin,
};
use defaria_core::{
    content::{BlockState, Content, ItemState},
    game_mode::{GameMode, give_all, harvest, item_for_block, rolled, with_all},
    hotbar::{ActiveSlot, Hotbar, held},
    inventory::{Inventory, ItemStack, packed::Packed},
    player::{Eyes, Player},
    settings::ToolSwitch,
    tool_heat::{Pace, ToolHeats, busy, pace},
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
            .init_resource::<HitContents>()
            .init_resource::<PlacedContents>()
            .add_message::<BlockMined>()
            .add_message::<HitLanded>()
            .add_message::<HitBlocked>()
            .add_message::<BlockEffect>()
            .add_observer(give_the_player_mining)
            .add_plugins(ToolHeatPlugin)
            .add_systems(Update, pay_for_hits.after(MiningSystems))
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
                        (
                            land_hits.run_if(not(hits_a_block_entity)),
                            land_hits_on_block_entities.run_if(hits_a_block_entity),
                        )
                            .after(HitFilter)
                            .before(FellFilter),
                        felling::fell_trees.after(FellFilter),
                    )
                        .in_set(MiningSystems)
                        .after(BlockEditSystems)
                        .before(RemeshChunks),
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
    /// Which copy of it, if it's unique: the one that wears.
    pub copy: Option<u64>,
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
    /// What's in the player's hand, and which copy of a unique item.
    pub item: Option<ItemState>,
    pub copy: Option<u64>,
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
#[derive(Component, Reflect, Debug, Default, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub struct SwitchTools(pub ToolSwitch);

fn give_the_player_mining(add: On<Add<Player>>, mut commands: Commands) {
    commands
        .entity(add.entity)
        .insert(Mining::default())
        .insert_if_new(SwitchTools::default());
}

/// Only successful survival hits draw energy, including a tree cut.
fn pay_for_hits(
    content: Res<Content>,
    mut hits: MessageReader<HitLanded>,
    mut worn: Query<&mut defaria_core::worn::Worn>,
) {
    for hit in hits.read() {
        let cost = defaria_core::portable::hit_cost(&content, hit.item, hit.seconds);
        if cost > 0
            && let Ok(mut pack) = worn.get_mut(hit.player)
        {
            defaria_core::portable::spend(&content, &mut pack, cost);
        }
    }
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
    worn: Query<&defaria_core::worn::Worn>,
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
                && let Some(switches) = switches
                && match switches.0 {
                    ToolSwitch::Never => false,
                    ToolSwitch::Always => true,
                    ToolSwitch::ToolsOnly => defaria_core::hotbar::held_item(
                        hotbar,
                        **active,
                        Some(inventory),
                        GameMode::Survival,
                    )
                    .and_then(|item| content.tool(item))
                    .is_some(),
                }
                && let Some(slot) =
                    tool_slot(&content, aimed.state, hotbar, **active, inventory, heats)
            {
                **active = slot;
            }
            let held = hand.and_then(|(hotbar, active)| match carrier {
                Some((inventory, &mode)) => held(hotbar, *active, Some(inventory), mode),
                None => held(hotbar, *active, None, GameMode::Creative),
            });
            // A broken tool is as good as nothing in hand, to all that
            // follows.
            let inventory = carrier.map(|(inventory, _)| inventory);
            let in_hand = held.map(|held| held.item);
            let item = match creative {
                true => in_hand,
                false => wielded(&content, inventory, held),
            };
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
                let cost = defaria_core::portable::hit_cost(&content, item, seconds);
                let rule = if !creative
                    && cost > 0
                    && worn
                        .get(player)
                        .ok()
                        .and_then(|w| defaria_core::portable::supply(&content, w))
                        .is_none_or(|(_, cell)| cell.charge < cost)
                {
                    Err(Blocked::NoPower)
                } else {
                    rule
                };
                IncomingHit {
                    player,
                    pos,
                    part,
                    state,
                    item,
                    copy: held.filter(|_| item.is_some()).and_then(|held| held.copy),
                    damage: rule.unwrap_or(0.0),
                    wear: hit_wear(&content, state, item),
                    blocked: (rule.err())
                        .map(|blocked| why_blocked(&content, state, in_hand, item, blocked)),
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

/// What the blocks hit this frame hold that would go with them, by voxel:
/// each one with a block entity, `None` for one that holds nothing.
#[derive(Resource, Debug, Default)]
struct HitContents {
    held: HashMap<IVec3, Option<Arc<Packed>>>,
    /// The items lying in those that are items put down ([`laid_item`]).
    laid: HashMap<IVec3, ItemStack>,
    /// Those broken with what they held given to who broke them, which is to
    /// be gone from the block.
    taken: Vec<(IVec3, BlockState)>,
    /// Those broken with the item lying there given to who broke them.
    taken_up: Vec<IVec3>,
}

fn hits_a_block_entity(hits: Res<IncomingHits>, content: Res<Content>) -> bool {
    (hits.0.iter()).any(|hit| content.block_of(hit.state).has_block_entity())
}

/// [`land_hits`], when one is on a block with a block entity: what that
/// holds is read, given and emptied with nothing between, so none of it's
/// ever in two places ([`packed`]).
fn land_hits_on_block_entities(world: &mut World) {
    // One placed this frame has no block entity to read yet: it's hit from
    // the next.
    world.resource_scope(|world, mut hits: Mut<IncomingHits>| {
        let placed = &world.resource::<PlacedContents>().0;
        let laid = world.get_resource::<NewlyLaid>();
        let new = |pos| placed.contains_key(&pos) || laid.is_some_and(|laid| laid.is_at(pos));
        hits.0.retain(|hit| !new(hit.pos));
    });
    let content = world.resource::<Content>();
    let on: Vec<(IVec3, BlockState)> = (world.resource::<IncomingHits>().0.iter())
        .filter(|hit| content.block_of(hit.state).has_block_entity())
        .map(|hit| (hit.pos, hit.state))
        .collect();
    let laid = (on.iter())
        .filter_map(|&(pos, _)| Some((pos, laid_item::lying_at(world, pos)?)))
        .collect();
    let held = (on.into_iter())
        .map(|(pos, state)| (pos, packed::pack(world, pos, state)))
        .collect();
    let mut contents = world.resource_mut::<HitContents>();
    contents.held = held;
    contents.laid = laid;
    if let Err(error) = world.run_system_cached(land_hits) {
        error!("hits couldn't land: {error}");
    }
    let mut contents = world.resource_mut::<HitContents>();
    contents.held.clear();
    contents.laid.clear();
    for (pos, state) in std::mem::take(&mut contents.taken) {
        packed::empty(world, pos, state);
    }
    let mut contents = world.resource_mut::<HitContents>();
    for pos in std::mem::take(&mut contents.taken_up) {
        laid_item::take_from(world, pos);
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
    mut contents: ResMut<HitContents>,
    placed: Res<PlacedContents>,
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
        let before = damage[hit.part];
        let left = FULL_DAMAGE - before;
        let busy = busy(&content, hit.item, hit.heat, hit.seconds);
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
                voxels.hit(pos, hit.part, before, busy);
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
        let held = contents.held.get(&pos).filter(|_| whole.parts().len() == 1);
        let laid = contents.laid.get(&pos);
        // What breaking it gives them, if this hit may have to know.
        let breaks = damage[hit.part] == FULL_DAMAGE;
        let mut roll = rng.0;
        let given = (carriers.get(player).ok())
            .filter(|_| share > 0 && (breaks || held.is_some()))
            .map(|_| {
                let held = held.and_then(Option::as_ref);
                gives(
                    &content,
                    state,
                    hit.item,
                    held,
                    laid,
                    hit.creative,
                    &mut roll,
                )
            });
        // One that would go with what it holds has to be one they can carry
        // from the first hit, not only the last: a tube may be filling it.
        let container = given.as_ref().filter(|given| {
            let goes_along =
                given.laid || packed::own_item(&content, state, &given.stacks).is_some();
            held.is_some() && !hit.creative && goes_along
        });
        let too_heavy = container
            .zip(carriers.get(player).ok())
            .and_then(|(given, (inventory, _))| too_heavy(&content, inventory, &given.stacks));
        let kind = if share == 0 {
            why = hit.blocked;
            BlockEffectKind::Blocked
        } else if too_heavy.is_some() {
            why = too_heavy;
            BlockEffectKind::Blocked
        } else if !breaks {
            // Check the current pack after scripts and earlier hits. The
            // final hit checks the actual roll, including the targeted log
            // of a tree. Extra logs can still fall to the ground.
            // A container was already checked with its actual contents.
            if container.is_none()
                && !hit.creative
                && let Ok((inventory, _)) = carriers.get(player)
                && !defaria_core::game_mode::pickup_fits(&content, inventory, state, hit.item)
            {
                if before > 0 {
                    voxels.hit(pos, hit.part, before, busy);
                }
                why = Some(Blocked::Full);
                BlockEffectKind::Blocked
            } else {
                voxels.hit(pos, hit.part, damage[hit.part], busy);
                BlockEffectKind::Hit
            }
        } else if let Some(given) = {
            rng.0 = roll;
            break_block(
                &content,
                &mut voxels,
                player,
                carriers.get_mut(player).ok(),
                pos,
                whole,
                state,
                hit.item,
                given,
                &placed,
                &mut rng.0,
                &mut commands,
            )
        } {
            if given.held {
                contents.taken.push((pos, state));
            }
            if given.laid {
                contents.taken_up.push(pos);
            }
            mined.write(BlockMined {
                player,
                pos,
                old: state,
            });
            BlockEffectKind::Broken
        } else {
            voxels.hit(pos, hit.part, before, busy);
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
                copy: hit.copy,
                wear: cut.map_or_else(
                    || wear_for(&content, hit.item, hit.wear, share.min(left), hardness),
                    |cut| cut.wear,
                ),
                seconds: hit.seconds,
            });
        }
    }
}

/// What breaking a block gives who does.
#[derive(Default)]
struct Given {
    stacks: Vec<ItemStack>,
    /// Whether what it held goes with it: whether an item placing it again
    /// is among them, which has it in.
    held: bool,
    /// Whether the item lying there is among them.
    laid: bool,
}

/// What breaking `state` with `tool` in hand gives who does, rolled from
/// `rng`, with what it `held`. In creative it's the item that has that in
/// alone, if it held anything. The item `laid` there, if one is, is given
/// too, in creative as well.
fn gives(
    content: &Content,
    state: BlockState,
    tool: Option<ItemState>,
    held: Option<&Arc<Packed>>,
    laid: Option<&ItemStack>,
    creative: bool,
    rng: &mut u64,
) -> Given {
    let mut stacks = match creative {
        true => (item_for_block(content, state).filter(|_| held.is_some()))
            .map(ItemStack::one)
            .into_iter()
            .collect(),
        false => rolled(content, state, tool, rng),
    };
    let taken = held.is_some_and(|held| packed::put_in(content, state, held, &mut stacks));
    if creative && !taken {
        stacks.clear();
    }
    stacks.extend(laid.cloned());
    Given {
        stacks,
        held: taken,
        laid: laid.is_some(),
    }
}

/// Why a player can't take up `gives`, if they can't carry it all.
fn too_heavy(content: &Content, inventory: &Inventory, gives: &[ItemStack]) -> Option<Blocked> {
    if with_all(inventory, content, gives).is_some() {
        return None;
    }
    Some(Blocked::TooHeavy {
        weight: gives.iter().map(|stack| stack.weight(content)).sum(),
        room: inventory.spare_weight(content).unwrap_or(f32::INFINITY),
    })
}

/// Breaks the part `state` of the block `whole` at `pos`, giving who mined
/// it with `tool` in hand what it [`gives`]. Returns what they were given,
/// but for its stacks, which they have now, or `None` if it isn't broken: in
/// survival what it drops has to fit in their inventory, or it stays put.
fn break_block(
    content: &Content,
    voxels: &mut Voxels,
    player: Entity,
    mut carrier: Option<(Mut<Inventory>, &GameMode)>,
    pos: IVec3,
    whole: VoxelBlock,
    state: BlockState,
    tool: Option<ItemState>,
    given: Option<Given>,
    placed: &PlacedContents,
    rng: &mut u64,
    commands: &mut Commands,
) -> Option<Given> {
    let mut given = given.unwrap_or_default();
    let stacks = std::mem::take(&mut given.stacks);
    if let Some((inventory, _)) = &mut carrier
        && !stacks.is_empty()
    {
        give_all(inventory, content, stacks).ok()?;
    }
    // The other half stays.
    remove_mined(content, voxels, pos, state, content.without(whole, state));
    harvest_resting(
        content,
        voxels,
        player,
        carrier.map(|(inventory, mode)| (inventory.into_inner(), *mode)),
        pos,
        tool,
        placed,
        rng,
        commands,
    );
    Some(given)
}

/// Read ownership before removal clears it. A log item carries no tree
/// membership, even if placed back in the same spot.
pub(crate) fn remove_mined(
    content: &Content,
    voxels: &mut Voxels,
    pos: IVec3,
    state: BlockState,
    remaining: BlockState,
) -> bool {
    let spill = voxels.tree_parts_at(pos).find_map(|(stem, log)| {
        if !log || stem.grown_at.is_some() {
            return None;
        }
        let defaria_core::content::Feature::Tree(tree) = content.feature(&stem.feature)? else {
            return None;
        };
        tree.log_fluid
            .as_ref()
            .filter(|drop| drop.logs.contains(&state))
    });
    if !voxels.set(pos, remaining) {
        return false;
    }
    if let Some(spill) = spill {
        voxels.pour(pos, spill.fluid, spill.amount);
    }
    true
}

fn harvest_resting(
    content: &Content,
    voxels: &mut Voxels,
    player: Entity,
    mut carrier: Option<(&mut Inventory, GameMode)>,
    pos: IVec3,
    held: Option<ItemState>,
    placed: &PlacedContents,
    rng: &mut u64,
    commands: &mut Commands,
) {
    // What rested on it and needed it (a flower on grass, a wire on a
    // wall) breaks with it, into the same inventory if it fits.
    for pos in around(pos) {
        // One placed this frame with something in it isn't theirs: it breaks
        // in `support`, and drops as it was.
        if placed.0.contains_key(&pos) {
            continue;
        }
        if let Some(resting) = unsupported(content, voxels, pos) {
            if content.block_of(resting).has_block_entity() {
                let stacks = rolled(content, resting, held, rng);
                let miner = carrier.as_ref().map(|(_, mode)| (player, *mode));
                drop_resting(commands, content, pos, resting, stacks, miner);
                voxels.set(pos, BlockState::AIR);
                continue;
            }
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

#[cfg(test)]
mod tests;
