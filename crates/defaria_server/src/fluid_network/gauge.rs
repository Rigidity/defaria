//! Tanks that show how full they are: a machine with a `gauge` sets its
//! `level` property (values `0` to some number) to how full the tank it
//! names is, rounded up so any fluid shows, and its `fluid` property to
//! the fluid it holds, where that's one of its values; one that isn't
//! shows as an empty tank, rather than as another fluid. The block draws
//! each state as it likes.

use bevy::prelude::*;

use crate::block_entity::BlockEntity;
use defaria_core::{
    content::{BlockState, Content},
    machine::{Tank, Tanks},
    world::Voxels,
};

/// The state of `state`'s block showing its gauge's tank, out of `tanks`,
/// or `state` itself if it has no gauge.
pub fn showing(content: &Content, state: BlockState, tanks: &[Tank]) -> BlockState {
    let Some(gauge) = content.state(state).machine.as_ref().and_then(|m| m.gauge) else {
        return state;
    };
    let Some(tank) = tanks.get(gauge.tank) else {
        return state;
    };
    let block = content.block_of(state);
    let mut values: Vec<(String, String)> = content.state(state).values.clone();
    if let Some(p) = gauge.level {
        let level = &block.properties[p];
        let top = level
            .values
            .iter()
            .filter_map(|v| v.parse::<u64>().ok())
            .max()
            .unwrap_or(0);
        let undrawn = |p: usize| {
            (tank.fluid.as_ref()).is_some_and(|fluid| !block.properties[p].values.contains(fluid))
        };
        let shown = if tank.capacity == 0 || tank.amount == 0 || gauge.fluid.is_some_and(undrawn) {
            0
        } else {
            (tank.amount * top).div_ceil(tank.capacity).min(top)
        };
        let shown = shown.to_string();
        if level.values.contains(&shown) {
            values[p].1 = shown;
        }
    }
    if let (Some(p), Some(fluid)) = (gauge.fluid, tank.fluid.as_deref())
        && block.properties[p]
            .values
            .iter()
            .any(|value| value == fluid)
    {
        values[p].1 = fluid.into();
    }
    if values == content.state(state).values {
        return state;
    }
    let pairs: Vec<(&str, &str)> = values
        .iter()
        .map(|(n, v)| (n.as_str(), v.as_str()))
        .collect();
    block.state(&pairs).unwrap_or(state)
}

/// Puts each machine whose tanks changed in the state that shows them.
pub(super) fn show_levels(
    machines: Query<(&BlockEntity, &Tanks), Changed<Tanks>>,
    content: Res<Content>,
    mut voxels: Voxels,
) {
    for (entity, tanks) in &machines {
        let Some(state) = voxels.get(entity.pos) else {
            continue;
        };
        let shown = showing(&content, state, &tanks.0);
        if shown != state {
            voxels.update(entity.pos, shown);
        }
    }
}
