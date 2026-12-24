//! Machines that move fluid between their tank and the world: pumps draw
//! it from the fluid in front of them, outlets pour it out in front of
//! them. Both go through [`Voxels`], so flow wakes around what they change,
//! and nothing is made or lost.
//!
//! A machine is a pump if it has a `pump`, and an outlet if it has an
//! `outlet`, each a rate in blocks of fluid a second and the tank it
//! fills or drains. Its front is the side its `facing` property names.

use std::collections::VecDeque;

use bevy::{platform::collections::HashSet, prelude::*};

use super::solver::units_this_tick;
use crate::{block_entity::BlockEntity, network::NetworkClock};
use defaria_core::{
    content::{BlockState, Content, Direction, FULL_FLUID},
    machine::{MachineActive, Tanks},
    world::Voxels,
};

/// How many voxels a pump looks through for each block it reaches, from
/// the one in front of it, for fluid to draw: it reaches across the bed of
/// the pond it's draining, so it draws the thin film flow leaves there,
/// which doesn't run to it. This bounds what a pump costs each tick.
const LOOKS_A_BLOCK: usize = 8;

/// Draws up to `want` of fluid from the world into `tank`: from the voxel
/// at `pos` (in front of the pump), and from the fluid reached from it
/// through fluid and air, no higher than it, up to `reach` blocks away
/// (along the axes, added up) and [`LOOKS_A_BLOCK`] times as many voxels.
/// It draws one fluid, the first it finds that the tank takes, from the
/// front first, then from the top down. Returns how much it drew.
pub fn draw(
    voxels: &mut Voxels,
    content: &Content,
    pos: IVec3,
    want: u64,
    reach: u32,
    tank: &mut defaria_core::machine::Tank,
) -> u64 {
    let mut want = want.min(tank.room());
    if want == 0 {
        return 0;
    }
    // Fluid reaches through any voxel with room for it.
    let open = |state: BlockState| content.state(state).fluid_room > 0;
    if !voxels.get(pos).is_some_and(open) {
        return 0;
    }
    // Everything reachable, nearest first.
    let mut reached = vec![pos];
    let mut seen = HashSet::from([pos]);
    let mut queue = VecDeque::from([pos]);
    while let Some(at) = queue.pop_front() {
        for side in Direction::ALL {
            let next = at + side.normal();
            if reached.len() >= LOOKS_A_BLOCK * reach as usize
                || next.y > pos.y
                || (next - pos).abs().element_sum() > reach as i32
                || !seen.insert(next)
            {
                continue;
            }
            if voxels.get(next).is_some_and(open) {
                reached.push(next);
                queue.push_back(next);
            }
        }
    }
    let Some(kind) = reached.iter().find_map(|&at| {
        let (_, fluid) = voxels.get_with_fluid(at)?;
        let kind = fluid?.kind;
        tank.takes(&content.block_of(kind).id).then_some(kind)
    }) else {
        return 0;
    };
    let fluid = content.block_of(kind).id.clone();
    // The front first, then from the top down, so a pond drains as it
    // would: its surface falls.
    reached[1..].sort_by_key(|p| (-p.y, (*p - pos).abs().element_sum()));
    let mut drawn = 0;
    for at in reached {
        if want == 0 {
            break;
        }
        let here = voxels.get_with_fluid(at).and_then(|(_, fluid)| fluid);
        if here.is_none_or(|here| here.kind != kind) {
            continue;
        }
        let taken = voxels
            .drain(at, want.min(FULL_FLUID as u64) as u16)
            .map_or(0, |taken| taken.amount as u64);
        want -= taken;
        drawn += taken;
    }
    tank.fill(&fluid, drawn);
    drawn
}

/// Pours up to `want` of `tank`'s fluid into the world at `pos`: into
/// the room its block leaves (see `fluid_room`), alone or onto the same
/// fluid, as much as fits in the voxel. Returns how much it poured.
pub fn pour(
    voxels: &mut Voxels,
    content: &Content,
    pos: IVec3,
    want: u64,
    tank: &mut defaria_core::machine::Tank,
) -> u64 {
    let Some(fluid) = tank.fluid.clone() else {
        return 0;
    };
    let Some(kind) = content.default_state(&fluid) else {
        return 0;
    };
    let want = want.min(tank.amount).min(FULL_FLUID as u64);
    let poured = voxels.pour(pos, kind, want as u16) as u64;
    if poured == 0 {
        return 0;
    }
    tank.drain(poured)
}

/// Takes up to `want` of the fluid in the voxel at `pos`, and no other,
/// into `tank`, if the tank takes it: as much as the voxel holds and the
/// tank has room for. Returns how much it took.
pub fn take(
    voxels: &mut Voxels,
    content: &Content,
    pos: IVec3,
    want: u64,
    tank: &mut defaria_core::machine::Tank,
) -> u64 {
    let Some((_, Some(here))) = voxels.get_with_fluid(pos) else {
        return 0;
    };
    let fluid = content.block_of(here.kind).id.clone();
    if !tank.takes(&fluid) {
        return 0;
    }
    let taken = (here.amount as u64).min(want).min(tank.room());
    if taken == 0 {
        return 0;
    }
    let Some(taken) = voxels.drain(pos, taken as u16) else {
        return 0;
    };
    tank.fill(&fluid, taken.amount as u64)
}

/// Runs the pumps and outlets for this network tick. One is active
/// ([`MachineActive`], which puts it in its `active_state`) while it moves
/// fluid: on a tick it moves none, it stops, but a tick its rate leaves
/// nothing to move (a slow one, between its units) leaves it as it was. A
/// machine that burns fuel too is active as it burns, and one with recipes
/// as it runs them, which they say.
pub(super) fn run_pumps_and_outlets(
    clock: Res<NetworkClock>,
    content: Res<Content>,
    mut machines: Query<
        (&BlockEntity, &mut Tanks, Option<&mut MachineActive>),
        Without<crate::simulation::Frozen>,
    >,
    mut voxels: Voxels,
) {
    for (block, mut tanks, active) in &mut machines {
        let Some(state) = voxels.get(block.pos) else {
            continue;
        };
        let Some(machine) = content.state(state).machine.as_deref() else {
            continue;
        };
        if machine.pump.is_none() && machine.outlet.is_none() {
            continue;
        }
        let Some(side) = machine.front else {
            continue;
        };
        let target = block.pos + side.normal();
        // As `burn_fuel` has it: one that uses energy up isn't its to say.
        let burns = machine.burns.is_some() && machine.energy.is_none_or(|energy| energy.uses == 0);
        let says_itself = machine.recipes.is_some() || burns;
        let (mut wanted, mut moved) = (false, false);
        let pump = machine.pump.map(|pump| (pump.mover, Some(pump.reach)));
        let outlet = machine.outlet.map(|mover| (mover, None));
        for (mover, reach) in [pump, outlet].into_iter().flatten() {
            let Some(tank) = tanks.0.get(mover.tank) else {
                continue;
            };
            let mut tank = tank.clone();
            let want = units_this_tick(&clock, mover.rate as f64);
            wanted |= want > 0;
            moved |= match reach {
                Some(reach) => draw(&mut voxels, &content, target, want, reach, &mut tank),
                None => pour(&mut voxels, &content, target, want, &mut tank),
            } > 0;
            if tanks.0[mover.tank] != tank {
                tanks.0[mover.tank] = tank;
            }
        }
        if let Some(mut active) = active
            && wanted
            && !says_itself
        {
            active.set_if_neq(MachineActive(moved));
        }
    }
}
