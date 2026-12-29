//! Decide again at each landed hit, after scripts and earlier players'
//! hits. The cracks are ordinary block damage, so changing axes,
//! sneaking and logs mending need no private mining session.

use super::*;
use crate::dropped_item::drop_item;
use defaria_core::{
    content::{
        Feature,
        schema::{FelledLogsDef, SneakingCutDef, TooWornDef},
    },
    durability::durability,
    game_mode,
    inventory::ItemStack,
    world::Stem,
};

pub(super) struct Cut {
    pub share: u16,
    pub wear: u32,
    pub stem: Stem,
    pub others: Vec<IVec3>,
}

/// A tree about to come down, all of it at once.
#[derive(Debug, Clone, PartialEq)]
pub struct Fell {
    /// The hit that finished it.
    pub hit: IncomingHit,
    pub stem: Stem,
    /// The logs that come down, the one hit first. None is a tree that
    /// stays up.
    pub logs: Vec<IVec3>,
    /// How much it wears the tool in hand.
    pub wear: u32,
    pub drops: FelledDrops,
    /// What the log hit drops, rolled already, as it had to fit in the
    /// player's inventory.
    pub(super) rolled: Vec<ItemStack>,
}

/// Where the logs of a felled tree go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FelledDrops {
    /// To the player, and in the world what doesn't fit.
    #[default]
    Player,
    /// In the world, where each log was.
    World,
    /// Nowhere.
    None,
}

/// The trees this frame's hits fell, before they come down: what
/// [`FellFilter`] changes.
#[derive(Resource, Debug, Default)]
pub struct IncomingFells(pub Vec<Fell>);

/// Where scripts change the trees about to come down (`script::fell`).
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct FellFilter;

/// What chopping the remaining fraction of one log normally costs.
/// Count full hits arithmetically, even for a very weak modded tool.
fn cost(content: &Content, hit: &IncomingHit, state: BlockState, left: u16) -> Option<u64> {
    let hardness = content.state(state).hardness;
    let normal = damage_share(hit.damage, hardness);
    // A mod's material mix can overflow to infinite hardness. A log
    // that takes no damage cannot be included in a whole-stem cut.
    if normal == 0 {
        return None;
    }
    let per_hit = hit_wear(content, state, hit.item);
    let wear = |share| u64::from(wear_for(content, hit.item, per_hit, share, hardness));
    Some(
        u64::from(left / normal) * wear(normal)
            + if left.is_multiple_of(normal) {
                0
            } else {
                wear(left % normal)
            },
    )
}

pub(super) fn plan(
    content: &Content,
    voxels: &Voxels,
    inventory: &Inventory,
    player: &Player,
    hit: &IncomingHit,
    left: u16,
    coming: &[Fell],
) -> Option<Cut> {
    if hit.creative || hit.damage <= 0.0 {
        return None;
    }
    let stem = (voxels.tree_parts_at(hit.pos)).find_map(|(stem, log)| log.then_some(stem))?;
    let Feature::Tree(tree) = content.feature(&stem.feature)? else {
        return None;
    };
    let felling = tree.felling.as_ref()?;
    let fells = match felling.sneaking {
        SneakingCutDef::Log => !player.sneaking,
        SneakingCutDef::Tree => true,
        SneakingCutDef::Only => player.sneaking,
    };
    if !fells {
        return None;
    }
    let item = hit.item?;
    let aimed = content.state(hit.state);
    if aimed.block != content.state(tree.log).block || !content.tool(item)?.is(&felling.tool) {
        return None;
    }
    // The axe may be gone since the hit.
    let available = match hit.copy {
        Some(copy) => durability(content, inventory.copy(copy)?),
        None if inventory.count(item) == 0 => return None,
        None => None,
    };
    let hardness = aimed.hardness;
    let target = cost(content, hit, hit.state, left)?;
    // Each other log, with what cutting it costs.
    let mut others = Vec::new();
    // All original positions, including below the cut and across gaps.
    // A missing chunk means we can't price the tree. Cut just this log.
    let logs = if stem.is_shaped() {
        let (logs, missing) = voxels.logs_of(stem);
        missing.is_empty().then_some(logs)?
    } else {
        (0..stem.height).map(|y| stem.root + IVec3::Y * y).collect()
    };
    for pos in logs {
        let state = voxels.get(pos)?;
        let falls = match felling.logs {
            FelledLogsDef::All => pos != hit.pos,
            FelledLogsDef::Above => pos.y > hit.pos.y,
        };
        // Another player's, by a hit this frame.
        let taken = || coming.iter().any(|fell| fell.logs.contains(&pos));
        if falls && voxels.trees_at(pos).any(|owner| owner == stem) && !taken() {
            // An updated axis or connection can change a state without
            // replacing the log. Never bypass a different tool requirement.
            let log = content.state(state);
            if log.block != aimed.block || log.tool != aimed.tool {
                return None;
            }
            let wear = cost(content, hit, state, FULL_DAMAGE - voxels.damage(pos)[0])?;
            others.push((pos, (wear as f64 * f64::from(felling.wear)).round() as u64));
        }
    }
    let total = |others: &[(IVec3, u64)]| {
        (others.iter()).fold(target, |total, (_, wear)| total.saturating_add(*wear))
    };
    let mut total_wear = total(&others);
    // The most a hit that doesn't finish the cut may wear the tool.
    let mut most = u64::MAX;
    if let Some(left) = available.map(|d| u64::from(d.left))
        && total_wear > left
    {
        match felling.too_worn {
            TooWornDef::Log => return None,
            // It breaks as the tree falls, not before.
            TooWornDef::Tree => most = left.saturating_sub(1),
            TooWornDef::Part => {
                // The lower of two as near, so it's the same every time.
                others.sort_by_key(|(pos, _)| {
                    let away = (*pos - hit.pos).abs();
                    (away.element_sum(), pos.to_array())
                });
                while total_wear > left {
                    others.pop()?;
                    total_wear = total(&others);
                }
            }
        }
    }
    if others.is_empty() {
        return None;
    }
    let factor = 1.0 + felling.cost * others.len() as f32;
    let share =
        damage_share(hit.damage, hardness * factor).min(FULL_DAMAGE.div_ceil(felling.min_hits));
    if share == 0 {
        return None;
    }
    // Debit ordinary hits as the cut saves them. Until a whole normal
    // hit has been saved the axe owes it still. On the finishing swing
    // charge all outstanding hits, including the other logs, exactly once.
    let wear = if share >= left {
        total_wear
    } else {
        (target - cost(content, hit, hit.state, left - share)?).min(most)
    };
    Some(Cut {
        share,
        wear: wear.min(u32::MAX.into()) as u32,
        stem: stem.clone(),
        others: others.into_iter().map(|(pos, _)| pos).collect(),
    })
}

/// Brings down the trees felled this frame, as the scripts left them.
pub(super) fn fell_trees(
    content: Res<Content>,
    placed: Res<PlacedContents>,
    mut fells: ResMut<IncomingFells>,
    mut inventories: Query<&mut Inventory>,
    mut commands: Commands,
    mut voxels: Voxels,
    mut rng: ResMut<DropRng>,
    mut mined: MessageWriter<BlockMined>,
    mut landed: MessageWriter<HitLanded>,
    mut effects: MessageWriter<BlockEffect>,
) {
    for fell in fells.0.drain(..) {
        let Fell {
            hit,
            stem,
            logs,
            wear,
            drops,
            mut rolled,
        } = fell;
        let Ok(mut inventory) = inventories.get_mut(hit.player) else {
            continue;
        };
        let log = content.state(hit.state).block;
        // A script may have made some of them another block itself.
        let still = |pos, state| {
            content.state(state).block == log && voxels.trees_at(pos).any(|owner| *owner == stem)
        };
        // The log hit may be half of its voxel.
        let aimed = voxels.block(hit.pos).and_then(|whole| {
            let state = *whole.parts().get(hit.part)?;
            still(hit.pos, state).then_some((whole, state))
        });
        let logs: Vec<(IVec3, BlockState)> = (logs.into_iter())
            .filter_map(|pos| {
                let state = match aimed {
                    Some((_, state)) if pos == hit.pos => state,
                    _ => voxels.get(pos).filter(|&state| still(pos, state))?,
                };
                Some((pos, state))
            })
            .collect();
        for &(pos, state) in &logs {
            let stacks = if pos == hit.pos {
                std::mem::take(&mut rolled)
            } else {
                game_mode::rolled(&content, state, hit.item, &mut rng.0)
            };
            for stack in stacks {
                let rest = match drops {
                    FelledDrops::Player => inventory.add(&content, stack),
                    FelledDrops::World => Some(stack),
                    FelledDrops::None => None,
                };
                if let Some(rest) = rest {
                    drop_item(&mut commands, rest, pos.as_dvec3() + 0.5, default());
                }
            }
            match aimed {
                // The other half stays.
                Some((whole, _)) if pos == hit.pos => {
                    voxels.set(pos, content.without(whole, state));
                }
                _ => {
                    voxels.set(pos, BlockState::AIR);
                }
            }
            harvest_resting(
                &content,
                &mut voxels,
                hit.player,
                Some((&mut inventory, GameMode::Survival)),
                pos,
                hit.item,
                &placed,
                &mut rng.0,
                &mut commands,
            );
        }
        let cut_the_one_hit = logs.iter().any(|&(pos, _)| pos == hit.pos);
        // Scripts can have it stand, however often it's hit: each hit still
        // puts its mending off.
        if aimed.is_some() && !cut_the_one_hit {
            let share = voxels.damage(hit.pos)[hit.part];
            let busy = busy(&content, hit.item, hit.heat, hit.seconds);
            voxels.hit(hit.pos, hit.part, share, busy);
        }
        for &(pos, state) in logs.iter().filter(|(pos, _)| *pos != hit.pos) {
            effects.write(BlockEffect {
                pos,
                state,
                kind: BlockEffectKind::Broken,
            });
        }
        if cut_the_one_hit {
            mined.write(BlockMined {
                player: hit.player,
                pos: hit.pos,
                old: hit.state,
            });
        }
        let does_something = !logs.is_empty() || wear > 0;
        // (Nothing to show where a script took it away itself.)
        if let Some((_, state)) = aimed {
            effects.write(BlockEffect {
                pos: hit.pos,
                state,
                kind: if cut_the_one_hit {
                    BlockEffectKind::Broken
                } else if does_something {
                    BlockEffectKind::Hit
                } else {
                    BlockEffectKind::Blocked
                },
            });
        }
        if does_something {
            landed.write(HitLanded {
                player: hit.player,
                item: hit.item,
                copy: hit.copy,
                wear,
                seconds: hit.seconds,
            });
        }
    }
}
