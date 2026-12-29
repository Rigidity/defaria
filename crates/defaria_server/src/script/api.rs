//! What the server's hooks are handed besides what every side reads
//! (`defaria_core::script::api`: block handles, the `world` global):
//! changing blocks, blocks' `data`, machines' handles on themselves
//! ([`MachineRef`]), and players and items. Hooks are called with
//! [`ScriptWorld::call`], which sets them up for the call and saves what
//! changed. Documented for modders in `docs/scripting.md`.

mod machine;
mod player;
mod value;
mod world;

use bevy::prelude::*;
use mlua::{Lua, MultiValue, Table};

pub use machine::{EnergyRef, MachineRef, SlotsRef, TankRef};
pub use player::{PlayerAction, PlayerActions, ScriptPlayers};
pub use value::{MAX_DATA_BYTES, table_from_lua};
pub use world::{ScriptWorld, WorldCall};

use crate::block_edit::DropRng;
use defaria_core::{
    content::{Content, Direction, ItemState, StateName},
    effect::{BlockEffect, ParticlesAt, SoundAt},
    game_mode::GameMode,
    identity::PlayerId,
    inventory::ItemStack,
    script::api::{BlockRef, Op, current_serial, world_op},
};

pub(super) fn plugin(app: &mut App) {
    player::plugin(app);
    script_world_needs(app);
}

/// Adds what a [`ScriptWorld`] can't do without, whatever other features
/// the app has.
pub(crate) fn script_world_needs(app: &mut App) {
    app.init_resource::<DropRng>()
        .add_message::<BlockEffect>()
        .add_message::<SoundAt>()
        .add_message::<ParticlesAt>();
}

/// The handle a hook on the block at `pos` gets: a [`MachineRef`] for a
/// machine, a [`BlockRef`] for anything else.
pub fn handle(lua: &Lua, pos: IVec3, machine: bool) -> mlua::Result<mlua::AnyUserData> {
    if machine {
        MachineRef::create(lua, pos)
    } else {
        BlockRef::create(lua, pos)
    }
}

/// A player, as a hook's `player` argument sees them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerView {
    /// Their id, which `net.send` sends to: their key's hash, the same
    /// every time they play. `None` for a player without one (a test's).
    pub id: Option<PlayerId>,
    /// Their eyes.
    pub pos: Vec3,
    /// The way they look.
    pub look: Vec3,
    pub mode: GameMode,
    pub sneaking: bool,
    /// The block under their crosshair and the face of it they look at,
    /// if any.
    pub target: Option<(IVec3, Option<Direction>)>,
}

impl PlayerView {
    /// A player as a script sees them, from their parts, looking at
    /// nothing.
    pub fn of(
        id: Option<&PlayerId>,
        body: Option<(
            &Transform,
            &defaria_core::player::Player,
            &defaria_core::player::Look,
        )>,
        mode: Option<&GameMode>,
    ) -> Self {
        use defaria_core::player::eyes;
        Self {
            id: id.copied(),
            pos: body.map_or(Vec3::ZERO, |(t, p, l)| eyes(t, p, l).translation),
            look: body.map_or(Vec3::NEG_Z, |(t, p, l)| *eyes(t, p, l).forward()),
            mode: mode.copied().unwrap_or_default(),
            sneaking: body.is_some_and(|(_, player, _)| player.sneaking),
            target: None,
        }
    }
}

/// `player` as a table: `id` (what `net.send` sends to), `pos` and
/// `look` (vectors), `mode` (`"creative"` or `"survival"`), `sneaking`,
/// and `target` (the block they look at, a handle, or nil) with `face`,
/// the face of it they look at. Its `data` (their saved table for the
/// running mod), `stats`, `item` (what's in their hand) and methods
/// (`give`, `take`, `count`, `damage`, `teleport`, `tell`, ...; see
/// [`ScriptPlayers`]) reach them through the call's world, by id.
pub fn player_table(lua: &Lua, player: &PlayerView) -> mlua::Result<Table> {
    let table = lua.create_table()?;
    if let Some(id) = player.id {
        let serial = current_serial(lua);
        let id = id.to_string();
        let meta = lua.create_table()?;
        meta.raw_set(
            "__index",
            lua.create_function(move |lua, (_, key): (mlua::Value, mlua::Value)| {
                let mlua::Value::String(key) = key else {
                    return Ok(mlua::Value::Nil);
                };
                let key = key.to_str()?.to_string();
                match key.as_str() {
                    "data" => world_op(lua, serial, Op::PlayerData, IVec3::ZERO, id.as_str()),
                    "stats" | "item" => {
                        let args = (id.as_str(), key.as_str());
                        world_op(lua, serial, Op::Player, IVec3::ZERO, args)
                    }
                    "give" | "take" | "count" | "items" | "damage" | "teleport" | "tell"
                    | "complete" | "progress" | "find_clue" | "knows_clue" | "heat_tool"
                    | "change_stat" | "learn" | "wear_tool" | "quest_done" | "notify" => {
                        let id = id.clone();
                        let method = lua.create_function(
                            move |lua, (_, args): (mlua::Value, MultiValue)| {
                                let mut all = MultiValue::new();
                                all.push_back(mlua::Value::String(lua.create_string(&id)?));
                                all.push_back(mlua::Value::String(lua.create_string(&key)?));
                                all.extend(args);
                                world_op(lua, serial, Op::Player, IVec3::ZERO, all)
                            },
                        )?;
                        Ok(mlua::Value::Function(method))
                    }
                    _ => Ok(mlua::Value::Nil),
                }
            })?,
        )?;
        meta.raw_set("__metatable", false)?;
        meta.set_readonly(true);
        table.set_metatable(Some(meta))?;
    }
    // 64 hex digits.
    table.raw_set("id", player.id.map(|id| id.to_string()))?;
    let v = |v: Vec3| mlua::Vector::new(v.x, v.y, v.z);
    table.raw_set("pos", v(player.pos))?;
    table.raw_set("look", v(player.look))?;
    let mode = if player.mode.is_creative() {
        "creative"
    } else {
        "survival"
    };
    table.raw_set("mode", mode)?;
    table.raw_set("sneaking", player.sneaking)?;
    if let Some((pos, face)) = player.target {
        table.raw_set("target", BlockRef::create(lua, pos)?)?;
        table.raw_set("face", face.map(Direction::name))?;
    }
    Ok(table)
}

/// An item as a table: `id`, `name` and `state` (its property values).
pub fn item_table(lua: &Lua, content: &Content, item: ItemState) -> mlua::Result<Table> {
    let table = lua.create_table()?;
    if let (Some(def), Some(info)) = (content.item_of(item), content.item_state(item)) {
        table.raw_set("id", def.id.as_str())?;
        table.raw_set("name", info.name.as_str())?;
        let state = lua.create_table()?;
        for (name, value) in &info.values {
            state.raw_set(name.as_str(), value.as_str())?;
        }
        table.raw_set("state", state)?;
    }
    Ok(table)
}

/// The item of `stack` as [`item_table`] has it, with its `count`, and
/// `broken` for a tool that's worn through. One no loaded mod defines has the `id` it was saved with, and no `state`.
pub fn stack_table(lua: &Lua, content: &Content, stack: &ItemStack) -> mlua::Result<Table> {
    let table = item_table(lua, content, stack.item)?;
    if let Some(missing) = &stack.data.missing {
        table.raw_set("id", StateName::id_of(missing))?;
        table.raw_set("name", "Missing item")?;
        table.raw_set("state", lua.create_table()?)?;
    }
    table.raw_set("count", stack.count)?;
    if defaria_core::durability::is_broken(content, stack) {
        table.raw_set("broken", true)?;
    }
    Ok(table)
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::content::fixture;

    /// A script sees an item no loaded mod defines by the id it had.
    #[test]
    fn a_missing_item_has_its_id() {
        let lua = Lua::new();
        let mut gem = ItemStack::new(ItemState::MISSING, 3);
        gem.data.missing = Some("gone:gem[cut=round]".into());
        let table = stack_table(&lua, fixture(), &gem).unwrap();
        assert_eq!(table.get::<String>("id").unwrap(), "gone:gem");
        assert_eq!(table.get::<String>("name").unwrap(), "Missing item");
        assert_eq!(table.get::<u32>("count").unwrap(), 3);
        assert!(table.get::<Table>("state").unwrap().is_empty());
    }
}
