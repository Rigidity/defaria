//! Decide again at each landed hit, after scripts and earlier players'
//! hits. The cracks are ordinary permanent block damage, so changing
//! axes, sneaking and mending need no private mining session.

use super::*;
use crate::dropped_item::drop_item;
use defaria_core::{content::Feature, durability::durability, inventory::ItemStack};

pub(super) struct Cut {
    pub share: u16,
    pub wear: u32,
    others: Vec<IVec3>,
}

/// What chopping the remaining fraction of one log normally costs.
/// Count full hits arithmetically, even for a very weak modded tool.
fn cost(content: &Content, hit: &IncomingHit, left: u16, normal: u16) -> u64 {
    let hardness = content.state(hit.state).hardness;
    let wear = |share| u64::from(wear_for(content, hit.item, hit.wear, share, hardness));
    u64::from(left / normal) * wear(normal)
        + if left.is_multiple_of(normal) {
            0
        } else {
            wear(left % normal)
        }
}

pub(super) fn plan(
    content: &Content,
    voxels: &Voxels,
    inventory: &Inventory,
    player: &Player,
    hit: &IncomingHit,
    left: u16,
) -> Option<Cut> {
    if hit.creative || player.sneaking || hit.damage <= 0.0 {
        return None;
    }
    let stem = voxels.trees_at(hit.pos).find(|stem| stem.is_log(hit.pos))?;
    let Feature::Tree(tree) = content.feature(&stem.feature)? else {
        return None;
    };
    let item = hit.item?;
    if hit.state != tree.log || !content.tool(item)?.is(&tree.fell_with) {
        return None;
    }
    let available = durability(content, inventory.in_hand(item)?);
    let hardness = content.state(hit.state).hardness;
    let normal = damage_share(hit.damage, hardness);
    if normal == 0 {
        return None;
    }
    let mut total = cost(content, hit, left, normal);
    let mut others = Vec::new();
    // All original positions, including below the cut and across gaps.
    // A missing chunk means we can't price the tree. Cut just this log.
    for y in 0..stem.height {
        let pos = stem.root + IVec3::Y * y;
        let state = voxels.get(pos)?;
        if pos != hit.pos && state == tree.log && voxels.trees_at(pos).any(|owner| owner == stem) {
            others.push(pos);
            total += cost(content, hit, FULL_DAMAGE - voxels.damage(pos)[0], normal);
        }
    }
    if others.is_empty() || available.is_some_and(|d| total > u64::from(d.left)) {
        return None;
    }
    let factor = 1.0 + tree.felling_cost * others.len() as f32;
    let share = damage_share(hit.damage, hardness * factor).min(FULL_DAMAGE.div_ceil(2));
    // Debit ordinary hits as the cut saves them. Until a whole normal
    // hit has been saved the axe owes it still. On the finishing swing
    // charge all outstanding hits, including the other logs, exactly once.
    let wear = if share >= left {
        total
    } else {
        cost(content, hit, left, normal) - cost(content, hit, left - share, normal)
    };
    Some(Cut {
        share,
        wear: wear.min(u32::MAX.into()) as u32,
        others,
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
            for (item, count) in content.roll_drops(state, rng) {
                if let Some(rest) = inventory.add(content, ItemStack::new(item, count)) {
                    drop_item(commands, rest, pos.as_dvec3() + 0.5, default());
                }
            }
            voxels.set(pos, BlockState::AIR);
            effects.write(BlockEffect {
                pos,
                state,
                kind: BlockEffectKind::Broken,
            });
        }
    }
}
