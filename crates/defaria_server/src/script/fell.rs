//! `on_fell`: scripts deciding what happens as a player fells a tree
//! ([`FellFilter`]; see `crate::mining`).
//!
//! Asked once for each tree, by the hit that finishes it, before anything
//! of it changes: the tree's own script's `on_fell(tree, player)`, then
//! each main script's `on_tree_fell(tree, player)`. What one returns
//! changes what comes down, which the next gets as `tree`: `false` leaves
//! the tree up, a table may say other `logs`, `wear` and `drops`, and
//! nothing leaves it as it was.

use bevy::prelude::*;
use mlua::{Lua, Table, Value};

use super::{
    ScriptIndex,
    api::{PlayerView, ScriptWorld, handle, item_table, player_table},
    main::Body,
};
use crate::mining::{Fell, FellFilter, FelledDrops, IncomingFells};
use defaria_core::{
    content::Content,
    durability::{WEAR_PER_USE, wear_units},
    script::{
        Caller, ScriptRuntime,
        api::{handle_pos, place, vector},
        hook::{ON_FELL, ON_TREE_FELL},
    },
};

pub(super) fn plugin(app: &mut App) {
    // Also added by its own plugin, which apps with scripts may not have.
    app.init_resource::<IncomingFells>()
        .add_systems(Update, filter_fells.in_set(FellFilter));
}

/// Asks the scripts what comes down of each tree felled this frame.
fn filter_fells(
    mut incoming: ResMut<IncomingFells>,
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
    let mains = runtime.mains_with_hook(ON_TREE_FELL);
    let mains: Vec<String> = mains.into_iter().map(String::from).collect();
    for fell in &mut incoming.0 {
        let Ok((id, body, mode)) = players.get(fell.hit.player) else {
            continue;
        };
        let view = PlayerView::of(id, body, mode);
        let own = (index.tree_fell(&fell.stem.feature)).map(|script| (script, ON_FELL));
        let mains = mains.iter().map(|main| (main.as_str(), ON_TREE_FELL));
        for (script, hook) in own.into_iter().chain(mains) {
            let call = (world.begin(Some(fell.hit.pos))).reaching(fell.logs.clone());
            let result = runtime.call_scoped(
                Caller::script(script, None),
                script,
                hook,
                |lua, scope, function| {
                    let said = call.run::<_, Value>(lua, scope, function, |lua, content| {
                        Ok((tree_table(lua, content, fell)?, player_table(lua, &view)?))
                    })?;
                    said_of(said, fell)
                },
            );
            // One that fails leaves it as it was.
            match result {
                Ok(Some(Said::Stays)) => {
                    fell.logs.clear();
                    fell.wear = 0;
                    break;
                }
                Ok(Some(Said::Falls { logs, wear, drops })) => {
                    fell.logs = logs;
                    fell.wear = wear;
                    fell.drops = drops;
                }
                _ => {}
            }
        }
    }
}

/// `fell` as a hook sees it: the tree's `id` and `root`, the `logs` coming
/// down, the `block` that was hit, the `item` in hand, the uses it `wear`s
/// it by and where its `drops` go.
fn tree_table(lua: &Lua, content: &Content, fell: &Fell) -> mlua::Result<Table> {
    let table = lua.create_table()?;
    table.raw_set("id", fell.stem.feature.as_str())?;
    table.raw_set("root", vector(fell.stem.root))?;
    table.raw_set("block", handle(lua, fell.hit.pos, false)?)?;
    let logs = lua.create_table()?;
    for &log in &fell.logs {
        logs.raw_push(handle(lua, log, false)?)?;
    }
    table.raw_set("logs", logs)?;
    if let Some(item) = fell.hit.item {
        table.raw_set("item", item_table(lua, content, item)?)?;
    }
    table.raw_set("wear", f64::from(fell.wear) / f64::from(WEAR_PER_USE))?;
    let drops = match fell.drops {
        FelledDrops::Player => "player",
        FelledDrops::World => "world",
        FelledDrops::None => "none",
    };
    table.raw_set("drops", drops)?;
    Ok(table)
}

/// What a hook said happens to a tree.
enum Said {
    Stays,
    Falls {
        logs: Vec<IVec3>,
        wear: u32,
        drops: FelledDrops,
    },
}

/// Where the log a hook named is: a block handle, or a position.
fn log_pos(log: Value) -> mlua::Result<IVec3> {
    // A handle's middle would be rounded far from the origin.
    let handle = log.as_userdata().and_then(handle_pos);
    handle.map_or_else(|| Ok(place(log)?.floor().as_ivec3()), Ok)
}

/// What `said`, returned by a hook, makes of `fell`, or why it can't be.
fn said_of(said: Value, fell: &Fell) -> mlua::Result<Said> {
    let wrong = |what: String| Err(mlua::Error::runtime(what));
    let table = match said {
        Value::Nil | Value::Boolean(true) => {
            return Ok(Said::Falls {
                logs: fell.logs.clone(),
                wear: fell.wear,
                drops: fell.drops,
            });
        }
        Value::Boolean(false) => return Ok(Said::Stays),
        Value::Table(table) => table,
        other => {
            return wrong(format!(
                "a felled tree's hook returns nothing, `false` or a table, not a {}",
                other.type_name()
            ));
        }
    };
    for pair in table.pairs::<Value, Value>() {
        let key = pair?.0.to_string()?;
        if !["logs", "wear", "drops"].contains(&key.as_str()) {
            return wrong(format!(
                "a felled tree's hook returned `{key}`: it's `logs`, `wear` or `drops`"
            ));
        }
    }
    let logs = match table.raw_get::<Value>("logs")? {
        Value::Nil => fell.logs.clone(),
        Value::Table(said) => {
            let said = (said.sequence_values::<Value>())
                .map(|log| log_pos(log?))
                .collect::<mlua::Result<Vec<_>>>()?;
            if let Some(pos) = said.iter().find(|pos| !fell.logs.contains(pos)) {
                return wrong(format!(
                    "the block at ({}, {}, {}) isn't one of the tree's `logs`",
                    pos.x, pos.y, pos.z
                ));
            }
            // In the order they'd have fallen in.
            let falls = fell.logs.iter().filter(|log| said.contains(log));
            falls.copied().collect()
        }
        other => {
            return wrong(format!(
                "`logs` is a list of the tree's logs, not a {}",
                other.type_name()
            ));
        }
    };
    let wear = match table.raw_get::<Option<f32>>("wear")? {
        None => fell.wear,
        Some(uses) if uses.is_finite() && uses >= 0.0 => wear_units(uses),
        Some(uses) => return wrong(format!("a `wear` of {uses}: it's 0 or more uses")),
    };
    let drops = match table.raw_get::<Option<String>>("drops")?.as_deref() {
        None => fell.drops,
        Some("player") => FelledDrops::Player,
        Some("world") => FelledDrops::World,
        Some("none") => FelledDrops::None,
        Some(other) => {
            return wrong(format!(
                "`drops` of `{other}`: it's \"player\", \"world\" or \"none\""
            ));
        }
    };
    Ok(Said::Falls { logs, wear, drops })
}

#[cfg(test)]
mod tests;
