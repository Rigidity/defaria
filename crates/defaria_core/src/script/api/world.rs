//! How a hook reaches the world, on either side: block handles
//! ([`BlockRef`]) and the `world` global are plain Lua values that reach
//! it through one function a call puts in the Lua state's app data for as
//! long as it lasts ([`with_world`]), made in the call's scope. So a
//! handle a script keeps past its call stops working: the function is
//! gone, and a handle from an earlier call is refused by its serial.
//!
//! What every side can read is here ([`read`], over any [`WorldView`]);
//! each side's call answers the rest. A client's answers nothing else
//! ([`call_read_only`]): its world is read-only. The server's
//! (`defaria_server::script::api`) changes blocks, keeps blocks' `data`
//! and reaches machines.

use std::sync::atomic::{AtomicU64, Ordering};

use bevy::{ecs::system::SystemParam, platform::collections::HashMap, prelude::*};
use mlua::{FromLuaMulti, Function, IntoLuaMulti, Lua, MultiValue, Scope, Table, Value};

use super::block::BlockRef;
use crate::{
    content::{
        BlockState, Content, Direction, ItemState,
        matcher::{block_matches, item_matches},
    },
    day::WorldTime,
    light::{ChunkLight, Light},
    mending::{Damage, MendClock},
    mining::FULL_DAMAGE,
    script::{CallError, Caller, ScriptRuntime},
    world::{Chunk, ChunkCoord, ChunkMap, VoxelFluid},
};

/// The running call's world function, as app data: looked up on every
/// world operation, so it's kept where that's cheapest.
struct CallWorld(Function);

/// Every call's serial, so a handle can tell its call is over.
static SERIAL: AtomicU64 = AtomicU64::new(1);

/// The serial of the call running in a Lua state, as app data.
#[derive(Debug, Clone, Copy)]
struct CallSerial(u64);

/// What a block handle or `world` asks of the call's world.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Op {
    Loaded,
    Id,
    Name,
    State,
    Stat,
    Damage,
    NeedsTool,
    SetState,
    SetDamage,
    Set,
    Data,
    BlockDef,
    ItemDef,
    MaterialDef,
    Light,
    Fluid,
    Time,
    Schedule,
    Scheduled,
    LaidItem,
    Storage,
    PlayerData,
    Is,
    ItemIs,
    Player,
    Players,
    PlaceFeature,
    Find,
    Drop,
    Destroy,
    PlaySound,
    ShowParticles,
    Weather,
    // A machine's own handle's, in its own hooks, which only the server
    // makes (`defaria_server::script::api::machine`).
    Active,
    SetActive,
    Status,
    SetStatus,
    Ports,
    SetPort,
    ResetPorts,
    TankNames,
    SlotNames,
    Energy,
    EnergyTake,
    EnergyGenerate,
    Tank,
    TankMove,
    TankPour,
    TankDraw,
    TankEvaporate,
    TankSprinkle,
    Slots,
    SlotGet,
    SlotCount,
    SlotMove,
    Drill,
}

impl Op {
    const ALL: [Op; 56] = [
        Op::Loaded,
        Op::Id,
        Op::Name,
        Op::State,
        Op::Stat,
        Op::Damage,
        Op::NeedsTool,
        Op::SetState,
        Op::SetDamage,
        Op::Set,
        Op::Data,
        Op::BlockDef,
        Op::ItemDef,
        Op::MaterialDef,
        Op::Light,
        Op::Fluid,
        Op::Time,
        Op::Schedule,
        Op::Scheduled,
        Op::LaidItem,
        Op::Storage,
        Op::PlayerData,
        Op::Is,
        Op::ItemIs,
        Op::Player,
        Op::Players,
        Op::PlaceFeature,
        Op::Find,
        Op::Drop,
        Op::Destroy,
        Op::PlaySound,
        Op::ShowParticles,
        Op::Weather,
        Op::Active,
        Op::SetActive,
        Op::Status,
        Op::SetStatus,
        Op::Ports,
        Op::SetPort,
        Op::ResetPorts,
        Op::TankNames,
        Op::SlotNames,
        Op::Energy,
        Op::EnergyTake,
        Op::EnergyGenerate,
        Op::Tank,
        Op::TankMove,
        Op::TankPour,
        Op::TankDraw,
        Op::TankEvaporate,
        Op::TankSprinkle,
        Op::Slots,
        Op::SlotGet,
        Op::SlotCount,
        Op::SlotMove,
        Op::Drill,
    ];

    /// Whether it's a machine handle's, for the machine the call is about.
    pub fn is_machine(self) -> bool {
        self as u8 >= Op::Active as u8
    }

    /// Whether [`read`] answers it: what every side can do.
    pub fn is_read(self) -> bool {
        !self.is_machine()
            && !matches!(
                self,
                Op::SetState
                    | Op::Set
                    | Op::SetDamage
                    | Op::Data
                    | Op::Schedule
                    | Op::Scheduled
                    | Op::LaidItem
                    | Op::Storage
                    | Op::PlayerData
                    | Op::Player
                    | Op::Players
                    | Op::PlaceFeature
                    | Op::Drop
                    | Op::Destroy
                    | Op::PlaySound
                    | Op::ShowParticles
                    | Op::Weather
            )
    }

    /// What a script calls it, for errors.
    fn name(self) -> &'static str {
        match self {
            Op::SetState => "block:set_state",
            Op::Set => "block:set",
            Op::SetDamage => "block:set_damage",
            Op::Data => "block.data",
            Op::Schedule => "block:schedule",
            Op::Scheduled => "block:scheduled",
            Op::LaidItem => "block:laid_item",
            Op::Storage => "storage",
            Op::PlayerData => "player.data",
            Op::Player => "a player's methods",
            Op::Players => "world.players",
            Op::PlaceFeature => "world.place_feature",
            Op::Drop => "world.drop",
            Op::Destroy => "block:destroy",
            Op::PlaySound => "world.play_sound",
            Op::ShowParticles => "world.show_particles",
            Op::Weather => "world.weather",
            _ => "a machine's handle",
        }
    }
}

/// Asks the current call's world for `op` at `pos`, for a handle made in
/// call `serial`.
pub fn world_op(
    lua: &Lua,
    serial: u64,
    op: Op,
    pos: IVec3,
    args: impl IntoLuaMulti,
) -> mlua::Result<Value> {
    let function = lua.app_data_ref::<CallWorld>().map(|world| world.0.clone());
    let Some(function) = function else {
        return Err(mlua::Error::runtime(
            "the world can only be reached while a hook runs",
        ));
    };
    // `with_world` turns the number back into the `Op` at that index of
    // `Op::ALL`, so each must be at its own number there; checked as the
    // game compiles.
    const _: () = {
        let mut i = 0;
        while i < Op::ALL.len() {
            assert!(Op::ALL[i] as usize == i, "`Op::ALL` is out of order");
            i += 1;
        }
    };
    function.call((serial, op as u8, pos.x, pos.y, pos.z, args))
}

/// The id of the mod whose scripts a Lua state runs, as its app data:
/// whose `storage` and `player.data` a call reaches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptMod(pub String);

/// Makes `storage` a global of `globals`: the running call's mod's
/// saved table (see [`Op::Storage`]), looked up when it's read, and nil
/// outside a hook (as a script loads). Only a missing global reaches it,
/// so the others cost nothing more.
pub(crate) fn add_lazy_globals(lua: &Lua, globals: &Table) -> mlua::Result<()> {
    let meta = lua.create_table()?;
    meta.raw_set(
        "__index",
        lua.create_function(|lua, (_, key): (Value, Value)| {
            let is_storage = matches!(&key, Value::String(key) if key.as_bytes() == b"storage");
            if !is_storage || lua.app_data_ref::<CallWorld>().is_none() {
                return Ok(Value::Nil);
            }
            world_op(lua, current_serial(lua), Op::Storage, IVec3::ZERO, ())
        })?,
    )?;
    // Shared, so no script may change it.
    meta.raw_set("__metatable", false)?;
    meta.set_readonly(true);
    globals.set_metatable(Some(meta))
}

/// Whether a hook is running in `lua` (rather than a script's top level
/// as it loads).
pub(crate) fn in_call(lua: &Lua) -> bool {
    lua.app_data_ref::<CallWorld>().is_some()
}

/// The serial of the call running in `lua`, for a new handle.
pub fn current_serial(lua: &Lua) -> u64 {
    lua.app_data_ref::<CallSerial>()
        .map_or(0, |serial| serial.0)
}

/// Runs `body` (which calls the hook) with the world reachable through
/// `dispatch`, which answers each [`Op`] a handle or `world` asks for, at
/// a position, with the script's arguments. Handles made in the call
/// work only in it. Call it in [`ScriptRuntime::call_scoped`]'s closure,
/// with the scope that gets.
pub fn with_world<'scope, 'env, R>(
    lua: &Lua,
    scope: &'scope Scope<'scope, 'env>,
    dispatch: impl Fn(&Lua, Op, IVec3, MultiValue) -> mlua::Result<Value> + 'env,
    body: impl FnOnce() -> mlua::Result<R>,
) -> mlua::Result<R> {
    let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
    lua.set_app_data(CallSerial(serial));
    let function = scope.create_function(
        move |lua, (from, op, x, y, z, args): (u64, u8, i32, i32, i32, MultiValue)| {
            if from != serial {
                return Err(mlua::Error::runtime(
                    "a block handle kept from an earlier call: handles last only as long as \
                     the hook they were given to",
                ));
            }
            let op = *Op::ALL
                .get(op as usize)
                .ok_or_else(|| mlua::Error::runtime("no such world operation"))?;
            dispatch(lua, op, IVec3::new(x, y, z), args)
        },
    )?;
    lua.set_app_data(CallWorld(function));
    let result = body();
    lua.remove_app_data::<CallWorld>();
    result
}

/// What every side's scripts can read of the world: the content, and the
/// loaded voxels' blocks, fluid and light.
pub trait WorldView {
    fn content(&self) -> &Content;
    /// The block at `pos`, if it's loaded.
    fn block(&self, pos: IVec3) -> Option<BlockState>;
    /// The fluid in the voxel at `pos`, if it's loaded and has some.
    fn fluid(&self, pos: IVec3) -> Option<VoxelFluid>;
    /// How damaged the block at `pos` is now.
    fn damage(&self, pos: IVec3) -> Damage;
    /// The light at `pos`, if it's loaded.
    fn light(&self, pos: IVec3) -> Option<Light>;
    /// The world's time, in ticks ([`WorldTime`]).
    fn time(&self) -> u64;
}

/// The loaded chunks, to read: what a client's scripts see of its copy
/// of the world (the server's see theirs through `Voxels`, which also
/// writes).
#[derive(SystemParam)]
pub struct ChunkReader<'w, 's> {
    pub content: Res<'w, Content>,
    time: Res<'w, WorldTime>,
    map: Res<'w, ChunkMap>,
    chunks: Query<'w, 's, (&'static Chunk, Option<&'static ChunkLight>)>,
}

impl ChunkReader<'_, '_> {
    fn at(&self, pos: IVec3) -> Option<(&Chunk, Option<&ChunkLight>, IVec3)> {
        let (coord, local) = ChunkCoord::split(pos);
        let (chunk, light) = self.chunks.get(self.map.get(coord)?).ok()?;
        Some((chunk, light, local))
    }
}

impl WorldView for ChunkReader<'_, '_> {
    fn content(&self) -> &Content {
        &self.content
    }

    fn block(&self, pos: IVec3) -> Option<BlockState> {
        self.at(pos).map(|(chunk, _, local)| chunk.at(local))
    }

    fn damage(&self, pos: IVec3) -> Damage {
        let clock = MendClock::new(&self.content, &self.time);
        (self.at(pos)).map_or([0; 2], |(chunk, _, local)| {
            clock.damage(chunk.damage_at(local))
        })
    }

    fn fluid(&self, pos: IVec3) -> Option<VoxelFluid> {
        self.at(pos)
            .and_then(|(chunk, _, local)| chunk.fluid_at(local))
    }

    fn light(&self, pos: IVec3) -> Option<Light> {
        let (_, light, local) = self.at(pos)?;
        light.map(|light| light.at(local))
    }

    fn time(&self) -> u64 {
        self.time.ticks
    }
}

/// Answers `op`, which must be one [`Op::is_read`] says is, from `view`.
pub fn read(
    lua: &Lua,
    view: &impl WorldView,
    op: Op,
    pos: IVec3,
    args: MultiValue,
) -> mlua::Result<Value> {
    debug_assert!(op.is_read(), "{op:?} isn't a read");
    let mut args = args.into_iter();
    let mut arg = move || args.next().unwrap_or(Value::Nil);
    let content = view.content();
    if op == Op::Time {
        return time_table(lua, content, view.time());
    }
    if op == Op::Find {
        return find(lua, view, pos, arg(), arg());
    }
    if op == Op::ItemIs {
        let item = item_from_lua(lua, content, arg())?;
        let matcher = super::matcher::from_lua(arg())?;
        let matches = item_matches(&matcher, "", content, item).map_err(mlua::Error::runtime)?;
        return Ok(Value::Boolean(matches));
    }
    if let Op::BlockDef | Op::ItemDef | Op::MaterialDef = op {
        let id: String = lua.unpack(arg())?;
        return match op {
            Op::BlockDef => block_def(lua, content, &id),
            Op::ItemDef => item_def(lua, content, &id),
            _ => material_def(lua, content, &id),
        };
    }
    let Some(state) = view.block(pos) else {
        return Ok(match op {
            Op::Loaded => Value::Boolean(false),
            _ => Value::Nil,
        });
    };
    let info = content.state(state);
    Ok(match op {
        Op::Loaded => Value::Boolean(true),
        Op::Id => lua.pack(content.block_of(state).id.as_str())?,
        Op::Name => lua.pack(info.name.as_str())?,
        Op::State => Value::Table(state_table(lua, &info.values)?),
        Op::Stat => {
            let name: String = lua.unpack(arg())?;
            lua.pack(info.stat(&name))?
        }
        // The more damaged half's, of two.
        Op::Damage => {
            let damage = view.damage(pos).into_iter().max().unwrap_or(0);
            Value::Number(f64::from(damage) / f64::from(FULL_DAMAGE))
        }
        Op::NeedsTool => tool_table(lua, info)?,
        Op::Light => match view.light(pos) {
            Some(light) => {
                let table = lua.create_table_with_capacity(0, 4)?;
                for (channel, name) in ["sky", "red", "green", "blue"].into_iter().enumerate() {
                    table.raw_set(name, light.get(channel))?;
                }
                Value::Table(table)
            }
            None => Value::Nil,
        },
        Op::Is => {
            let matcher = super::matcher::from_lua(arg())?;
            let matches =
                block_matches(&matcher, "", content, state).map_err(mlua::Error::runtime)?;
            Value::Boolean(matches)
        }
        Op::Fluid => match view.fluid(pos) {
            Some(fluid) => {
                let table = lua.create_table_with_capacity(0, 2)?;
                table.raw_set("id", content.block_of(fluid.kind).id.as_str())?;
                table.raw_set("amount", fluid.amount)?;
                Value::Table(table)
            }
            None => Value::Nil,
        },
        _ => unreachable!("{op:?} isn't a read"),
    })
}

/// Calls `hook` of script `script` for `caller` with the world in `view`
/// to read and nothing to change: a client's hooks. A block's `data` is
/// nil (a client isn't sent it), and changing a block is an error that
/// fails the hook, as any script error does. `args` makes the hook's
/// arguments.
pub fn call_read_only<A, R>(
    runtime: &mut ScriptRuntime,
    caller: Caller,
    script: &str,
    hook: &str,
    view: &impl WorldView,
    args: impl FnOnce(&Lua) -> mlua::Result<A>,
) -> Result<Option<R>, CallError>
where
    A: IntoLuaMulti,
    R: FromLuaMulti,
{
    if !runtime.has_hook(script, hook) {
        // Checked first, so a call that won't run sets nothing up.
        return runtime.call_with(caller, script, hook, ());
    }
    runtime.call_scoped(caller, script, hook, |lua, scope, function| {
        let dispatch = |lua: &Lua, op: Op, pos: IVec3, args: MultiValue| {
            if op.is_read() {
                read(lua, view, op, pos, args)
            } else if matches!(
                op,
                Op::Data | Op::Storage | Op::PlayerData | Op::Players | Op::Weather
            ) {
                // Kept on the server.
                Ok(Value::Nil)
            } else {
                Err(mlua::Error::runtime(format!(
                    "the world is read-only on a client: `{}` can't change it here (ask the \
                     server's scripts with `net.send`)",
                    op.name()
                )))
            }
        };
        with_world(lua, scope, dispatch, || function.call::<R>(args(lua)?))
    })
}

/// The furthest `world.find` looks, in blocks on each axis.
pub const MAX_FIND_RADIUS: i32 = 16;

/// The most blocks `world.find` hands back.
pub const MAX_FOUND: usize = 64;

/// `world.find(pos, radius, matcher)`: handles on the loaded blocks within
/// `radius` (at most [`MAX_FIND_RADIUS`]) of `pos` on each axis that
/// `matcher` matches, nearest first (then by position), at most
/// [`MAX_FOUND`].
fn find(
    lua: &Lua,
    view: &impl WorldView,
    center: IVec3,
    radius: Value,
    matcher: Value,
) -> mlua::Result<Value> {
    let radius: f64 = lua.unpack(radius)?;
    if radius.fract() != 0.0 || !(0.0..=MAX_FIND_RADIUS as f64).contains(&radius) {
        return Err(mlua::Error::runtime(format!(
            "`world.find` looks a whole number of blocks out, 0 to {MAX_FIND_RADIUS}"
        )));
    }
    let radius = radius as i32;
    // A step for every 64 voxels looked at.
    let side = (2 * radius + 1) as u64;
    crate::script::charge_steps(lua, side * side * side / 64)?;
    let matcher = super::matcher::from_lua(matcher)?;
    let content = view.content();
    let mut found = Vec::new();
    // Worked out once for each state there, of which there are few, rather
    // than for each of up to 35,937 voxels.
    let mut known: HashMap<BlockState, bool> = HashMap::default();
    for x in -radius..=radius {
        for y in -radius..=radius {
            for z in -radius..=radius {
                let offset = IVec3::new(x, y, z);
                let Some(state) = view.block(center + offset) else {
                    continue;
                };
                let matches = match known.get(&state) {
                    Some(&matches) => matches,
                    None => {
                        let matches = block_matches(&matcher, "", content, state)
                            .map_err(mlua::Error::runtime)?;
                        known.insert(state, matches);
                        matches
                    }
                };
                if matches {
                    found.push(offset);
                }
            }
        }
    }
    found.sort_by_key(|offset| (offset.length_squared(), offset.to_array()));
    let list = lua.create_table()?;
    for offset in found.into_iter().take(MAX_FOUND) {
        list.raw_push(BlockRef::create(lua, center + offset)?)?;
    }
    Ok(Value::Table(list))
}

/// The tool a block needs, `{ kind, level }`, or nil if it breaks by hand.
pub fn tool_table(lua: &Lua, state: &crate::content::State) -> mlua::Result<Value> {
    let Some(tool) = &state.tool else {
        return Ok(Value::Nil);
    };
    let table = lua.create_table_with_capacity(0, 2)?;
    table.raw_set("kind", tool.kind.as_str())?;
    table.raw_set("level", tool.level)?;
    Ok(Value::Table(table))
}

/// A state's property values as a table: `"true"` and `"false"` as
/// booleans, everything else as text.
pub fn state_table(lua: &Lua, values: &[(String, String)]) -> mlua::Result<Table> {
    let table = lua.create_table_with_capacity(0, values.len())?;
    for (name, value) in values {
        match value.as_str() {
            "true" => table.raw_set(name.as_str(), true)?,
            "false" => table.raw_set(name.as_str(), false)?,
            text => table.raw_set(name.as_str(), text)?,
        }
    }
    Ok(table)
}

/// `world.block_def(id)`: a block's id and properties, or nil.
fn block_def(lua: &Lua, content: &Content, id: &str) -> mlua::Result<Value> {
    let Some(block) = content.block(id) else {
        return Ok(Value::Nil);
    };
    let table = lua.create_table()?;
    table.raw_set("id", block.id.as_str())?;
    table.raw_set("name", content.state(block.default_state()).name.as_str())?;
    let properties = lua.create_table()?;
    for property in &block.properties {
        properties.raw_set(
            property.name.as_str(),
            lua.create_sequence_from(property.values.iter().map(String::as_str))?,
        )?;
    }
    table.raw_set("properties", properties)?;
    table.raw_set("script", block.script.as_deref())?;
    Ok(Value::Table(table))
}

/// The item state a script names: an item table (`{ id, state }`, as
/// hooks are given), or an id for its default state.
fn item_from_lua(lua: &Lua, content: &Content, value: Value) -> mlua::Result<ItemState> {
    let (id, state) = match value {
        Value::String(id) => (id.to_str()?.to_owned(), None),
        Value::Table(table) => (
            table.raw_get::<String>("id")?,
            table.raw_get::<Option<Table>>("state")?,
        ),
        _ => return Err(mlua::Error::runtime("an item is an item table or an id")),
    };
    let item = content
        .item(&id)
        .ok_or_else(|| mlua::Error::runtime(format!("there's no item `{id}`")))?;
    let mut values = Vec::new();
    if let Some(state) = state {
        for pair in state.pairs::<String, Value>() {
            let (name, value) = pair?;
            let value = match value {
                Value::Boolean(value) => value.to_string(),
                value => lua.unpack::<String>(value)?,
            };
            values.push((name, value));
        }
    }
    let pairs: Vec<(&str, &str)> = values
        .iter()
        .map(|(n, v)| (n.as_str(), v.as_str()))
        .collect();
    item.state(&pairs)
        .ok_or_else(|| mlua::Error::runtime(format!("item `{id}` has no such state")))
}

/// `world.item_def(id)`: an item's id, name, the block it places and its
/// tags, or nil.
fn item_def(lua: &Lua, content: &Content, id: &str) -> mlua::Result<Value> {
    let Some(item) = content.item(id) else {
        return Ok(Value::Nil);
    };
    let info = &content.item_states[item.first_state as usize];
    let table = lua.create_table()?;
    table.raw_set("id", item.id.as_str())?;
    table.raw_set("name", info.name.as_str())?;
    table.raw_set(
        "block",
        info.block.map(|state| content.block_of(state).id.as_str()),
    )?;
    table.raw_set("script", item.script.as_deref())?;
    table.raw_set(
        "tags",
        lua.create_sequence_from(item.tags.iter().map(String::as_str))?,
    )?;
    Ok(Value::Table(table))
}

/// `world.material_def(id)`: a material's id, name, tags and stats, or
/// nil.
fn material_def(lua: &Lua, content: &Content, id: &str) -> mlua::Result<Value> {
    let Some(material) = content.materials.get(id) else {
        return Ok(Value::Nil);
    };
    let table = lua.create_table()?;
    table.raw_set("id", material.id.as_str())?;
    table.raw_set("name", material.name.as_str())?;
    table.raw_set(
        "tags",
        lua.create_sequence_from(material.tags.iter().map(String::as_str))?,
    )?;
    let stats = lua.create_table()?;
    stats.raw_set("hardness", material.hardness)?;
    stats.raw_set("weight", material.weight)?;
    for (name, value) in &material.stats {
        stats.raw_set(name.as_str(), *value)?;
    }
    table.raw_set("stats", stats)?;
    Ok(Value::Table(table))
}

/// What `world.time()` says at `ticks` of the world's time: `{ ticks,
/// day, time, daylight }`, `day` counted from 1, `time` the time of day
/// (0 to 1, 0 midnight) and `daylight` how bright the sky's light is (0
/// to 1, see [`Sky::daylight`](crate::content::Sky::daylight)). With no
/// planet, it's always the first midnight, in full daylight.
fn time_table(lua: &Lua, content: &Content, ticks: u64) -> mlua::Result<Value> {
    let sky = content.planet().map(|planet| &planet.sky);
    let time = sky.map_or(0.0, |sky| sky.time_of_day(ticks as f64));
    let day = sky.map_or(1, |sky| sky.day_number(ticks));
    let daylight = crate::day::daylight(content, ticks);
    let table = lua.create_table_with_capacity(0, 4)?;
    table.raw_set("ticks", ticks)?;
    table.raw_set("day", day)?;
    if let Some(calendar) = content.planet().and_then(|p| p.calendar.as_ref()) {
        let (season, date, year) = calendar.date(day);
        table.raw_set("season", season.name.as_str())?;
        table.raw_set("season_day", date)?;
        table.raw_set(
            "season_progress",
            ((date - 1) as f64 + time) / f64::from(calendar.days),
        )?;
        table.raw_set("temperature", season.temperature)?;
        table.raw_set("year", year)?;
    }
    table.raw_set("time", time)?;
    table.raw_set("daylight", daylight)?;
    Ok(Value::Table(table))
}

/// The `world` global: `world.block(pos)`, `world.block_def(id)`,
/// `world.item_def(id)`, `world.material_def(id)` and `world.time()`.
/// Read-only.
pub(crate) fn world_table(lua: &Lua) -> mlua::Result<Table> {
    let table = lua.create_table()?;
    table.raw_set(
        "block",
        lua.create_function(|lua, args: MultiValue| {
            let pos = super::block::position(lua, args)?;
            BlockRef::loaded(lua, pos)
        })?,
    )?;
    table.raw_set(
        "block_def",
        lua.create_function(|lua, id: String| {
            world_op(lua, current_serial(lua), Op::BlockDef, IVec3::ZERO, id)
        })?,
    )?;
    table.raw_set(
        "item_def",
        lua.create_function(|lua, id: String| {
            world_op(lua, current_serial(lua), Op::ItemDef, IVec3::ZERO, id)
        })?,
    )?;
    table.raw_set(
        "item_is",
        lua.create_function(|lua, (item, matcher): (Value, Value)| {
            world_op(
                lua,
                current_serial(lua),
                Op::ItemIs,
                IVec3::ZERO,
                (item, matcher),
            )
        })?,
    )?;
    table.raw_set(
        "material_def",
        lua.create_function(|lua, id: String| {
            world_op(lua, current_serial(lua), Op::MaterialDef, IVec3::ZERO, id)
        })?,
    )?;
    table.raw_set(
        "place_feature",
        lua.create_function(|lua, (id, pos): (String, mlua::Vector)| {
            let pos = super::block::position(lua, MultiValue::from_vec(vec![Value::Vector(pos)]))?;
            world_op(lua, current_serial(lua), Op::PlaceFeature, pos, id)
        })?,
    )?;
    table.raw_set(
        "drop",
        lua.create_function(
            |lua, (id, at, count, properties, data): (Value, Value, Value, Value, Value)| {
                let (voxel, at) = super::block::place(at)?;
                let args = (at, id, count, properties, data);
                world_op(lua, current_serial(lua), Op::Drop, voxel, args)
            },
        )?,
    )?;
    for (name, op) in [
        ("play_sound", Op::PlaySound),
        ("show_particles", Op::ShowParticles),
    ] {
        table.raw_set(
            name,
            lua.create_function(move |lua, (id, at): (Value, Value)| {
                let (voxel, at) = super::block::place(at)?;
                let args = (at, id);
                world_op(lua, current_serial(lua), op, voxel, args)
            })?,
        )?;
    }
    table.raw_set(
        "find",
        lua.create_function(
            |lua, (pos, radius, matcher): (mlua::Vector, Value, Value)| {
                let pos =
                    super::block::position(lua, MultiValue::from_vec(vec![Value::Vector(pos)]))?;
                world_op(lua, current_serial(lua), Op::Find, pos, (radius, matcher))
            },
        )?,
    )?;
    table.raw_set(
        "weather",
        lua.create_function(|lua, args: MultiValue| {
            if args.is_empty() {
                return world_op(lua, current_serial(lua), Op::Weather, IVec3::ZERO, ());
            }
            let pos = super::block::position(lua, args)?;
            world_op(lua, current_serial(lua), Op::Weather, pos, true)
        })?,
    )?;
    table.raw_set(
        "players",
        lua.create_function(|lua, ()| {
            world_op(lua, current_serial(lua), Op::Players, IVec3::ZERO, ())
        })?,
    )?;
    table.raw_set(
        "time",
        lua.create_function(|lua, ()| {
            world_op(lua, current_serial(lua), Op::Time, IVec3::ZERO, ())
        })?,
    )?;
    let faces = lua.create_sequence_from(Direction::ALL.map(Direction::name))?;
    faces.set_readonly(true);
    table.raw_set("faces", faces)?;
    table.set_readonly(true);
    Ok(table)
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;

    use super::*;
    use crate::{
        content::{block, fixture},
        testing::{ChunkMapPlugin, insert_chunk},
        world::Voxels,
    };

    /// A client's scripts read how damaged a block is now, as the server's
    /// do.
    #[test]
    fn a_client_reads_damage_as_it_mends() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, ChunkMapPlugin))
            .insert_resource(fixture().clone());
        insert_chunk(&mut app, IVec3::ZERO, Chunk::filled(block("stone")));
        let pos = IVec3::ONE;
        let world = app.world_mut();
        (world.run_system_once(move |mut voxels: Voxels| voxels.set_damage(pos, [60_000, 0])))
            .unwrap();
        let mut read = |ticks| {
            world.resource_mut::<WorldTime>().ticks = ticks;
            (world.run_system_once(move |chunks: ChunkReader| chunks.damage(pos)[0])).unwrap()
        };
        assert_eq!(read(200), 60_000);
        assert!((1..60_000).contains(&read(500)));
        assert_eq!(read(2000), 0);
    }
}
