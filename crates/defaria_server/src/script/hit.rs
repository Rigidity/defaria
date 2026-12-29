//! `on_hit`: scripts deciding what a player's hits do, as they're about to
//! land ([`HitFilter`]; see `crate::mining`).
//!
//! In survival, each hit is asked about in turn: the block's script's
//! `on_hit(block, player, hit)`, the script of the item in hand's
//! `on_hit(item, player, hit, block)`, and each main script's
//! `on_block_hit(block, player, hit)`. What one returns is how much
//! hardness the hit takes off, which the next gets as `hit.damage`: 0 (or
//! `false`) for none, and nothing leaves it as it was. A hit with
//! something that can't damage the block is asked about too, with a
//! `damage` of 0, so a script can let it.

use bevy::prelude::*;
use mlua::{Lua, Table, Value};

use super::{
    ScriptIndex,
    api::{PlayerView, ScriptWorld, handle, item_table, player_table},
    hooks::state_info,
    main::Body,
};
use crate::mining::{HitFilter, IncomingHit, IncomingHits};
use defaria_core::{
    content::Content,
    inventory::model::Held,
    script::{
        Caller, ScriptRuntime,
        hook::{ON_BLOCK_HIT, ON_HIT},
    },
};

pub(super) fn plugin(app: &mut App) {
    // Also added by its own plugin, which apps with scripts may not have.
    app.init_resource::<IncomingHits>()
        .add_systems(Update, filter_hits.in_set(HitFilter));
}

/// Asks the scripts what each of this frame's hits should do.
fn filter_hits(
    mut incoming: ResMut<IncomingHits>,
    players: Query<Body>,
    runtime: Option<ResMut<ScriptRuntime>>,
    index: Option<Res<ScriptIndex>>,
    mut world: ScriptWorld,
) {
    let (Some(mut runtime), Some(index)) = (runtime, index) else {
        return;
    };
    if incoming.0.is_empty() {
        return;
    }
    let mains: Vec<String> = (runtime.mains_with_hook(ON_BLOCK_HIT).into_iter())
        .map(String::from)
        .collect();
    for hit in incoming.0.iter_mut().filter(|hit| !hit.creative) {
        // One that can't be mined can't be whatever a script says.
        if !world.content.is_mineable(hit.state) {
            continue;
        }
        let Ok((id, body, mode)) = players.get(hit.player) else {
            continue;
        };
        let view = PlayerView::of(id, body, mode);
        let machine = world.content.state(hit.state).machine.is_some();
        let pos = hit.pos;

        if let Some(script) = index.block_hook(&world.content, hit.state, ON_HIT) {
            let result = world.call::<_, Value>(
                &mut runtime,
                Caller::Block(pos),
                script,
                ON_HIT,
                Some(pos),
                |lua, content| {
                    Ok((
                        handle(lua, pos, machine)?,
                        player_table(lua, &view)?,
                        hit_table(lua, content, hit)?,
                    ))
                },
            );
            hit.damage = said(result, hit.damage);
        }
        if let Some(item) = hit.item
            && let Some(script) = index.item_hit(&world.content, item)
            && let Some(kind) = world.content.item_state(item).map(|info| info.item)
        {
            let held = Held {
                item,
                copy: hit.copy,
            };
            // A unique item's copy has its `data`, as in `on_use`.
            let call = world.begin(Some(pos));
            let result =
                runtime.call_scoped(Caller::Item(kind), script, ON_HIT, |lua, scope, hook| {
                    call.run::<_, Value>(lua, scope, hook, |lua, content| {
                        let table = item_table(lua, content, item)?;
                        if let Some(data) = call.copy_table(lua, hit.player, held)? {
                            table.raw_set("data", data)?;
                        }
                        Ok((
                            table,
                            player_table(lua, &view)?,
                            hit_table(lua, content, hit)?,
                            handle(lua, pos, false)?,
                        ))
                    })
                });
            hit.damage = said(result, hit.damage);
        }
        for main in &mains {
            let result = world.call::<_, Value>(
                &mut runtime,
                Caller::script(main, None),
                main,
                ON_BLOCK_HIT,
                Some(pos),
                |lua, content| {
                    Ok((
                        handle(lua, pos, false)?,
                        player_table(lua, &view)?,
                        hit_table(lua, content, hit)?,
                    ))
                },
            );
            hit.damage = said(result, hit.damage);
        }
    }
}

/// `hit` as a hook sees it: the `damage` it does, the `item` in hand (nil
/// for none), its `heat` and `block`, the block hit (the half, in a voxel
/// of two).
fn hit_table(lua: &Lua, content: &Content, hit: &IncomingHit) -> mlua::Result<Table> {
    let table = lua.create_table()?;
    table.raw_set("damage", hit.damage)?;
    table.raw_set("heat", hit.heat)?;
    if let Some(item) = hit.item {
        table.raw_set("item", item_table(lua, content, item)?)?;
    }
    table.raw_set("block", state_info(lua, content, hit.state)?)?;
    Ok(table)
}

/// How much damage a hook said a hit does, which was going to do
/// `damage`: that still, if it said nothing, or failed.
fn said<E>(result: Result<Option<Value>, E>, damage: f32) -> f32 {
    match result {
        Ok(Some(Value::Boolean(false))) => 0.0,
        Ok(Some(Value::Integer(said))) => (said as f32).max(0.0),
        Ok(Some(Value::Number(said))) if said.is_finite() => (said as f32).max(0.0),
        _ => damage,
    }
}

#[cfg(test)]
mod tests;
