//! Mining: hits on the block under each player's crosshair, which damage
//! it and break it (see `defaria_core::mining` for the rules, and
//! [`Mining`], which both sides know).
//!
//! A frame's hits go through three steps: [`strike`] aims each and works
//! out what it does ([`IncomingHits`]), mods' scripts change that
//! ([`HitFilter`]), and [`land_hits`] does it to the world.

use bevy::prelude::*;

use defaria_core::effect::{BlockEffect, BlockEffectKind};
use defaria_core::mining::{
    Aimed, FULL_DAMAGE, Mining, MiningSystems, aim, damage_share, hit_rule, interval, mend,
};

use crate::{
    block_edit::{BlockEditSystems, DropRng},
    support::{around, unsupported},
};
use defaria_core::{
    content::{BlockState, Content, ItemState},
    game_mode::{GameMode, harvest, has_one, use_up},
    hotbar::{ActiveSlot, Hotbar},
    inventory::Inventory,
    player::{Eyes, Player},
    use_action::{UseAction, UseStep},
    world::{RemeshChunks, VoxelBlock, Voxels},
};

pub struct MiningPlugin;

impl Plugin for MiningPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<Mining>()
            .init_resource::<DropRng>()
            .init_resource::<IncomingHits>()
            .add_message::<BlockMined>()
            .add_message::<HitLanded>()
            .add_message::<BlockEffect>()
            .add_observer(give_the_player_mining)
            .configure_sets(Update, HitFilter.in_set(MiningSystems))
            .add_systems(
                Update,
                (
                    // After placing, so the two edits on one frame always
                    // land in the same order. Before remeshing, so a break
                    // shows this frame.
                    (strike.before(HitFilter), land_hits.after(HitFilter))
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

fn give_the_player_mining(add: On<Add<Player>>, mut commands: Commands) {
    commands.entity(add.entity).insert(Mining::default());
}

/// Aims a hit at the block under the crosshair of each player whose next
/// one may land.
fn strike(
    time: Res<Time>,
    content: Res<Content>,
    mut miners: Query<(
        Entity,
        Eyes,
        &mut Mining,
        Option<(&Inventory, &GameMode)>,
        Option<(&Hotbar, &ActiveSlot)>,
    )>,
    voxels: Voxels,
    mut hits: ResMut<IncomingHits>,
) {
    hits.0.clear();
    for (player, eyes, mut mining, carrier, hand) in &mut miners {
        let mut now = *mining;
        if !now.holding && !now.pressed {
            now.target = None;
        }
        // A miner with no game mode (some tests' bare players) mines by
        // survival's rules, giving nothing.
        let creative = carrier.is_some_and(|(_, mode)| mode.is_creative());
        if creative && now.pressed {
            // Each click breaks a block at once; only holding on waits.
            now.wait = 0.0;
        }
        if now.strikes(time.delta_secs()) {
            // The hotbar names kinds of item: in hand is one the player has
            // (a creative player has everything).
            let item = hand
                .and_then(|(hotbar, active)| hotbar.item(*active))
                .filter(|&item| {
                    carrier.is_none_or(|(inventory, &mode)| has_one(mode, Some(inventory), item))
                });
            let seconds = interval(&content, item, creative);
            let hit =
                aim(&content, &eyes.transform(), &voxels).map(|Aimed { pos, part, state }| {
                    let rule = match creative && !content.is_grave(state) {
                        true => Ok((f32::INFINITY, 0)),
                        false => {
                            hit_rule(&content, state, item).map(|rule| (rule.damage, rule.wear))
                        }
                    };
                    now.target = rule.is_ok().then_some((pos, state));
                    let (damage, wear) = rule.unwrap_or_default();
                    IncomingHit {
                        player,
                        pos,
                        part,
                        state,
                        item,
                        damage,
                        wear,
                        seconds,
                        creative,
                    }
                });
            match hit {
                Some(hit) => {
                    hits.0.push(hit);
                    now.struck(seconds);
                }
                // A swing at nothing: the next block hit is hit at once.
                None => {
                    now.target = None;
                    now.pressed = false;
                    now.wait = 0.0;
                }
            }
        }
        mining.set_if_neq(now);
    }
}

/// Does what this frame's hits do: damages each block hit, and breaks
/// those with none of their hardness left.
fn land_hits(
    content: Res<Content>,
    mut hits: ResMut<IncomingHits>,
    // What a miner gets for it, in survival.
    mut carriers: Query<(&mut Inventory, &GameMode)>,
    mut voxels: Voxels,
    mut rng: ResMut<DropRng>,
    mut mined: MessageWriter<BlockMined>,
    mut landed: MessageWriter<HitLanded>,
    mut effects: MessageWriter<BlockEffect>,
) {
    for hit in hits.0.drain(..) {
        let IncomingHit {
            player, pos, state, ..
        } = hit;
        // Gone since it was aimed: another hit this frame broke it, or a
        // script changed it.
        let Some(whole) = voxels
            .block(pos)
            .filter(|whole| whole.parts().get(hit.part) == Some(&state))
        else {
            continue;
        };
        let mut damage = voxels.damage(pos);
        let share = damage_share(hit.damage, content.state(state).hardness);
        damage[hit.part] = damage[hit.part].saturating_add(share);
        let kind = if share == 0 {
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
            &mut rng.0,
        ) {
            mined.write(BlockMined {
                player,
                pos,
                old: state,
            });
            BlockEffectKind::Broken
        } else {
            BlockEffectKind::Blocked
        };
        effects.write(BlockEffect { pos, state, kind });
        if kind != BlockEffectKind::Blocked && !hit.creative {
            landed.write(HitLanded {
                player,
                item: hit.item,
                wear: hit.wear,
                seconds: hit.seconds,
            });
        }
    }
}

/// Breaks the part `state` of the block `whole` at `pos`, giving what it
/// drops to who mined it, and returns whether it broke: in survival what
/// it drops has to fit in their inventory, or it stays put.
fn break_block(
    content: &Content,
    voxels: &mut Voxels,
    mut carrier: Option<(Mut<Inventory>, &GameMode)>,
    pos: IVec3,
    whole: VoxelBlock,
    state: BlockState,
    rng: &mut u64,
) -> bool {
    if let Some((inventory, mode)) = &mut carrier
        && !harvest(**mode, inventory, content, state, rng)
    {
        return false;
    }
    // The other half stays.
    voxels.set(pos, content.without(whole, state));
    // What rested on it and needed it (a flower on grass, a wire on a
    // wall) breaks with it, into the same inventory if it fits.
    // (Otherwise `support` breaks it, giving nothing.)
    for pos in around(pos) {
        if let Some(resting) = unsupported(content, voxels, pos) {
            if let Some((inventory, mode)) = &mut carrier {
                harvest(**mode, inventory, content, resting, rng);
            }
            voxels.set(pos, BlockState::AIR);
        }
    }
    true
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
