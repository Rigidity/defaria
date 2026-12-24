//! Decide again at each landed hit, after scripts and earlier players'
//! hits. The cracks are ordinary permanent block damage, so changing
//! axes, sneaking and mending need no private mining session.

use super::*;
use crate::dropped_item::drop_item;
use defaria_core::{
    content::{
        Feature,
        schema::{FelledLogsDef, SneakingCutDef, TooWornDef},
    },
    durability::durability,
    inventory::ItemStack,
};

pub(super) struct Cut {
    pub share: u16,
    pub wear: u32,
    /// What it's cut with.
    held: Option<ItemState>,
    others: Vec<IVec3>,
}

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
) -> Option<Cut> {
    if hit.creative || hit.damage <= 0.0 {
        return None;
    }
    let stem = voxels.trees_at(hit.pos).find(|stem| stem.is_log(hit.pos))?;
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
    let available = durability(content, inventory.in_hand(item)?);
    let hardness = aimed.hardness;
    let target = cost(content, hit, hit.state, left)?;
    // Each other log, with what cutting it costs.
    let mut others = Vec::new();
    // All original positions, including below the cut and across gaps.
    // A missing chunk means we can't price the tree. Cut just this log.
    for y in 0..stem.height {
        let pos = stem.root + IVec3::Y * y;
        let state = voxels.get(pos)?;
        let falls = match felling.logs {
            FelledLogsDef::All => pos != hit.pos,
            FelledLogsDef::Above => pos.y > hit.pos.y,
        };
        if falls && voxels.trees_at(pos).any(|owner| owner == stem) {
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
        held: hit.item,
        others: others.into_iter().map(|(pos, _)| pos).collect(),
    })
}

impl Cut {
    /// The aimed log has already passed the normal inventory check.
    /// Extra logs that won't fit drop in the world.
    pub fn fell(
        &self,
        content: &Content,
        voxels: &mut Voxels,
        inventory: &mut Inventory,
        rng: &mut u64,
        commands: &mut Commands,
        effects: &mut MessageWriter<BlockEffect>,
    ) {
        for &pos in &self.others {
            let Some(state) = voxels.get(pos) else {
                continue;
            };
            if state.is_air() {
                continue;
            }
            for (item, count) in content.roll_drops_with(state, self.held, rng) {
                if let Some(rest) = inventory.add(content, ItemStack::new(item, count)) {
                    drop_item(commands, rest, pos.as_dvec3() + 0.5, default());
                }
            }
            voxels.set(pos, BlockState::AIR);
            harvest_resting(
                content,
                voxels,
                Some((inventory, GameMode::Survival)),
                pos,
                self.held,
                rng,
                commands,
            );
            effects.write(BlockEffect {
                pos,
                state,
                kind: BlockEffectKind::Broken,
            });
        }
    }
}
