//! [`ScriptWorld`]: what a server hook can reach of the world, and
//! calling a hook with it. What every side reads is
//! `defaria_core::script::api`'s ([`read`]); the server's call adds
//! changing blocks near the hook's own, blocks' `data`, and machines'
//! parts (`machine.rs`).

mod drill;

use std::cell::RefCell;

use bevy::{ecs::system::SystemParam, prelude::*};
use mlua::{FromLuaMulti, Function, IntoLuaMulti, Lua, MultiValue, Scope, Table, Value};

use super::{
    player::{ScriptPlayers, new_stack},
    value::table_from_lua,
};
use crate::{
    block_edit::DropRng,
    block_entity::{BlockData, BlockEntities},
    dropped_item::{drop_block, drop_item},
    laid_item::LaidItem,
    machine::Ports,
    network::{Networks, energy::EnergyReport},
    support::{around, unsupported},
};
use crate::{
    script::{
        schedule::{MAX_TICKS, ScheduleQueue, Scheduled, ScheduledTicks},
        storage::ScriptStorage,
    },
    simulation::FrozenChunks,
    streaming::ChunkEdited,
};
use defaria_core::identity::PlayerId;
use defaria_core::{
    content::{BlockState, Content},
    day::WorldTime,
    effect::{BlockEffect, BlockEffectKind, ParticlesAt, SoundAt},
    inventory::{ItemStack, model::Held},
    light::{ChunkLight, Light},
    machine::{EnergyBuffer, MachineActive, MachineStatus, Slots, Tanks},
    mending::Damage,
    mining::FULL_DAMAGE,
    script::{
        CallError, Caller, ScriptRuntime,
        api::{Op, ScriptMod, WorldView, changed_state, read, table_to_lua, with_world},
        charge_steps,
    },
    weather::Weather,
    world::{ChunkCoord, ChunkMap, VoxelBlock, VoxelFluid, Voxels},
};

/// The parts of a machine's block entity a machine handle reaches.
pub(super) type MachineParts = (
    Option<&'static mut EnergyBuffer>,
    Option<&'static mut Tanks>,
    Option<&'static mut Slots>,
    Option<&'static Ports>,
    Option<&'static mut defaria_core::machine::sides::Sides>,
    Option<&'static mut MachineActive>,
    Option<&'static mut MachineStatus>,
);

/// The world as hooks see it: blocks to read and change through
/// [`Voxels`] (so every change is an ordinary edit, with its
/// [`VoxelChanged`](defaria_core::world::VoxelChanged) or
/// [`PropertiesUpdated`](defaria_core::world::PropertiesUpdated)), the content,
/// the [`BlockData`] of block entities, a scripted block's `data`, and
/// the light. A machine's hooks also reach its own energy buffer, tanks
/// and slots, through the same methods the engine's solvers use.
#[derive(SystemParam)]
pub struct ScriptWorld<'w, 's> {
    pub content: Res<'w, Content>,
    time: Res<'w, WorldTime>,
    /// Left out in apps with no weather, such as some tests.
    weather: Option<Res<'w, Weather>>,
    pub voxels: Voxels<'w, 's>,
    block_entities: Res<'w, BlockEntities>,
    data: Query<'w, 's, &'static mut BlockData>,
    laid: Query<'w, 's, &'static LaidItem>,
    map: Res<'w, ChunkMap>,
    frozen: Option<Res<'w, FrozenChunks>>,
    lights: Query<'w, 's, &'static ChunkLight>,
    machines: Query<'w, 's, MachineParts>,
    networks: Option<Res<'w, Networks>>,
    fluid_stats: Option<ResMut<'w, crate::fluid::FluidStats>>,
    report: Option<ResMut<'w, EnergyReport>>,
    /// Loaded chunks' scheduled ticks, which `block:schedule` adds to and
    /// running one takes from.
    schedules: Query<'w, 's, &'static mut ScheduledTicks>,
    /// Left out in apps with no scheduled ticks, such as some tests:
    /// `block:schedule` is an error there.
    schedule_queue: Option<ResMut<'w, ScheduleQueue>>,
    edited: Option<ResMut<'w, Messages<ChunkEdited>>>,
    /// Each mod's `storage`; left out in apps with none, such as some
    /// tests, where `storage` is nil.
    storage: Option<ResMut<'w, ScriptStorage>>,
    /// What breaks blocks rolls their drops from, as mining does.
    drop_rng: ResMut<'w, DropRng>,
    effects: MessageWriter<'w, BlockEffect>,
    sounds: MessageWriter<'w, SoundAt>,
    particles: MessageWriter<'w, ParticlesAt>,
    commands: Commands<'w, 's>,
    /// The players playing: their `data`, inventories and the rest.
    pub players: ScriptPlayers<'w, 's>,
}

impl<'w, 's> ScriptWorld<'w, 's> {
    /// Calls `hook` of script `script` for `caller`, with the arguments
    /// `args` makes (block handles with [`BlockRef::create`]). While it
    /// runs, the script can change the blocks within one step of `origin`
    /// (that block and the six next to it), and read any loaded block.
    /// Whatever it leaves in the `data` of blocks is saved to their
    /// [`BlockData`] when the hook returns, if the hook succeeds.
    ///
    /// For arguments that borrow engine state as scoped userdata, use
    /// [`ScriptWorld::begin`] and [`ScriptRuntime::call_scoped`] instead.
    pub fn call<A, R>(
        &mut self,
        runtime: &mut ScriptRuntime,
        caller: Caller,
        script: &str,
        hook: &str,
        origin: Option<IVec3>,
        args: impl FnOnce(&Lua, &Content) -> mlua::Result<A>,
    ) -> Result<Option<R>, CallError>
    where
        A: IntoLuaMulti,
        R: FromLuaMulti,
    {
        if !runtime.has_hook(script, hook) {
            // Checked first, so a call that won't run sets nothing up.
            return runtime.call_with(caller, script, hook, ());
        }
        let call = self.begin(origin);
        runtime.call_scoped(caller, script, hook, |lua, scope, function| {
            call.run(lua, scope, function, args)
        })
    }

    /// Sets up a call that can change the blocks within one step of
    /// `origin`, to run inside [`ScriptRuntime::call_scoped`] with
    /// [`WorldCall::run`]:
    ///
    /// ```ignore
    /// let call = world.begin(Some(pos));
    /// runtime.call_scoped(caller, script, "on_tick", |lua, scope, hook| {
    ///     let machine = scope.create_userdata_ref_mut(&mut machine)?;
    ///     call.run(lua, scope, hook, |lua, _| Ok((BlockRef::create(lua, pos)?, machine)))
    /// })
    /// ```
    pub fn begin(&mut self, origin: Option<IVec3>) -> WorldCall<'_, 'w, 's> {
        let ScriptWorld {
            content,
            time,
            weather,
            voxels,
            block_entities,
            data,
            laid,
            map,
            frozen,
            lights,
            machines,
            networks,
            fluid_stats,
            report,
            schedules,
            schedule_queue,
            edited,
            storage,
            drop_rng,
            effects,
            sounds,
            particles,
            commands,
            players,
        } = self;
        WorldCall(RefCell::new(Call {
            content,
            time: time.ticks,
            weather: weather.as_deref(),
            voxels,
            block_entities,
            data,
            laid,
            map,
            frozen: frozen.as_deref(),
            lights,
            machines,
            networks: networks.as_deref(),
            fluid_stats: fluid_stats.as_deref_mut(),
            report: report.as_deref_mut(),
            schedules,
            schedule_queue: schedule_queue.as_deref_mut(),
            edited: edited.as_deref_mut(),
            storage: storage.as_deref_mut(),
            drop_rng: &mut drop_rng.0,
            effects,
            sounds,
            particles,
            commands,
            players,
            origin,
            used: None,
            also: Vec::new(),
            tables: Vec::new(),
            generate: 0,
            may_drill: false,
            features: 0,
            drops: 0,
            shown: 0,
        }))
    }

    /// The block state at `pos`, if it's loaded.
    pub fn get(&self, pos: IVec3) -> Option<BlockState> {
        self.voxels.get(pos)
    }

    /// Takes the scheduled tick of the voxel at `pos` that's due at
    /// `due`, for its hook to run: `None` if it's gone (the voxel became
    /// another block) or been replaced, so the hook shouldn't.
    pub fn take_scheduled(&mut self, pos: IVec3, due: u64) -> Option<Scheduled> {
        let (coord, local) = ChunkCoord::split(pos);
        // A hook can wait in the queue past the last simulated frame.
        // Leave its tick in the chunk for queue_thawed.
        if self.frozen.as_ref().is_some_and(|f| f.contains(coord.0)) {
            return None;
        }
        let mut ticks = self.schedules.get_mut(self.map.get(coord)?).ok()?;
        let taken = ticks.take(local, due)?;
        if let Some(edited) = self.edited.as_deref_mut() {
            edited.write(ChunkEdited { pos });
        }
        Some(taken)
    }

    /// Puts back `tick`, taken from the voxel at `pos` for a hook that
    /// failed, if the block it's for is still there: see
    /// [`ScheduledTicks::put_back`].
    pub fn put_back_scheduled(&mut self, pos: IVec3, tick: Scheduled) {
        let there = self.voxels.get(pos);
        if there.is_none_or(|state| self.content.state(state).block != tick.block) {
            return;
        }
        let (coord, local) = ChunkCoord::split(pos);
        if let Some(chunk) = self.map.get(coord)
            && let Ok(mut ticks) = self.schedules.get_mut(chunk)
        {
            ticks.put_back(local, tick);
        }
    }

    /// Whether the voxel at `pos` has its block entity yet. One placed
    /// this tick gets it when the frame's commands are applied.
    pub fn has_block_entity(&self, pos: IVec3) -> bool {
        self.live_entity(pos).is_some()
    }

    pub(in crate::script) fn live_entity(&self, pos: IVec3) -> Option<Entity> {
        self.block_entities
            .get(pos)
            .filter(|_| !self.voxels.retiring(pos))
    }
}

/// A call set up by [`ScriptWorld::begin`].
pub struct WorldCall<'a, 'w, 's>(RefCell<Call<'a, 'w, 's>>);

impl WorldCall<'_, '_, '_> {
    /// Lets the call change the blocks at `also` too, however far from
    /// its origin: the logs of a tree being felled.
    pub fn reaching(self, also: Vec<IVec3>) -> Self {
        self.0.borrow_mut().also = also;
        self
    }

    /// Lets the machine at the call's origin make up to `energy` with
    /// `m.energy:generate(n)` during the call: its definition's
    /// `max_generate` share of a network tick. Also allows one `m:drill()`
    /// on a machine equipped for it. Only `on_tick` has these allowances.
    pub fn machine_tick(self, energy: u64) -> Self {
        let mut call = self.0.borrow_mut();
        call.generate = energy;
        call.may_drill = true;
        drop(call);
        self
    }

    pub fn using(&self, player: Entity, held: Held) {
        self.0.borrow_mut().used = Some((player, held));
    }

    /// The `data` of the unique copy `player` `held`, as a hook it's
    /// used in gets it (`item.data`): the same table `player:items()`
    /// hands out in the call, kept when the hook returns as a block's is.
    /// `None` for an item that isn't unique, or a player without one.
    /// Call it in [`WorldCall::run`]'s `args`.
    pub fn copy_table(&self, lua: &Lua, player: Entity, held: Held) -> mlua::Result<Option<Table>> {
        let mut call = self.0.borrow_mut();
        let content = call.content;
        let Some((copy, data)) = call.players.copy_data(content, player, held) else {
            // None carried (the hotbar names a kind of item, not a copy):
            // what it starts with, kept nowhere.
            return match content.item_of(held.item) {
                Some(def) if def.unique => Ok(Some(table_to_lua(lua, &def.data)?)),
                _ => Ok(None),
            };
        };
        let kept = Kept::Item(player, copy);
        if let Some(table) = call.kept(&kept) {
            return Ok(Some(table));
        }
        let table = table_to_lua(lua, &data)?;
        call.tables.push((kept, table.clone()));
        Ok(Some(table))
    }

    /// Calls `hook` with the arguments `args` makes, with the world
    /// reachable while it runs, then saves the `data` it changed. Call it
    /// in [`ScriptRuntime::call_scoped`]'s closure, with what that gets.
    pub fn run<'scope, 'env, A, R>(
        &'env self,
        lua: &Lua,
        scope: &'scope Scope<'scope, 'env>,
        hook: &Function,
        args: impl FnOnce(&Lua, &Content) -> mlua::Result<A>,
    ) -> mlua::Result<R>
    where
        A: IntoLuaMulti,
        R: FromLuaMulti,
    {
        let content = self.0.borrow().content;
        let dispatch = move |lua: &Lua, op: Op, pos: IVec3, args: MultiValue| {
            self.0.borrow_mut().dispatch(lua, op, pos, args)
        };
        with_world(lua, scope, dispatch, || {
            args(lua, content)
                .and_then(|args| hook.call::<R>(args))
                .and_then(|result| self.0.borrow_mut().save_data().map(|()| result))
        })
    }
}

/// Where a table a call handed out is kept.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Kept {
    /// The `data` of the block entity at a position.
    Block(IVec3),
    /// A mod's `storage`.
    Storage(String),
    /// A player's `data` for a mod.
    Player(PlayerId, String),
    /// The `data` of a unique item's copy (`ItemData::copy`) in a
    /// player's inventory.
    Item(Entity, u64),
}

/// One call's view of the world.
pub(super) struct Call<'a, 'w, 's> {
    pub(super) content: &'a Content,
    /// The world's time as the call began.
    time: u64,
    weather: Option<&'a Weather>,
    pub(super) voxels: &'a mut Voxels<'w, 's>,
    pub(super) block_entities: &'a BlockEntities,
    data: &'a mut Query<'w, 's, &'static mut BlockData>,
    laid: &'a Query<'w, 's, &'static LaidItem>,
    map: &'a ChunkMap,
    pub(super) frozen: Option<&'a FrozenChunks>,
    lights: &'a Query<'w, 's, &'static ChunkLight>,
    pub(super) machines: &'a mut Query<'w, 's, MachineParts>,
    pub(super) networks: Option<&'a Networks>,
    pub(super) fluid_stats: Option<&'a mut crate::fluid::FluidStats>,
    pub(super) report: Option<&'a mut EnergyReport>,
    schedules: &'a mut Query<'w, 's, &'static mut ScheduledTicks>,
    schedule_queue: Option<&'a mut ScheduleQueue>,
    edited: Option<&'a mut Messages<ChunkEdited>>,
    storage: Option<&'a mut ScriptStorage>,
    drop_rng: &'a mut u64,
    effects: &'a mut MessageWriter<'w, BlockEffect>,
    sounds: &'a mut MessageWriter<'w, SoundAt>,
    particles: &'a mut MessageWriter<'w, ParticlesAt>,
    commands: &'a mut Commands<'w, 's>,
    players: &'a mut ScriptPlayers<'w, 's>,
    pub(super) origin: Option<IVec3>,
    /// The item-use hook must still wear this copy if the player switched slots.
    used: Option<(Entity, Held)>,
    /// More blocks it may change, wherever they are.
    also: Vec<IVec3>,
    /// The tables handed out to keep (blocks' `data`, `storage`,
    /// `player.data`), to save when the hook returns.
    tables: Vec<(Kept, Table)>,
    /// What the origin's machine may still make in this call.
    pub(super) generate: u64,
    /// One attempt in the machine’s own network tick.
    may_drill: bool,
    /// How many features the call has placed (`world.place_feature`).
    features: u32,
    /// How many times it has dropped items (`world.drop`) or broken a
    /// block (`block:destroy`).
    drops: u32,
    /// How many sounds it has played and particle effects it has shown.
    shown: u32,
}

impl Call<'_, '_, '_> {
    fn dispatch(&mut self, lua: &Lua, op: Op, pos: IVec3, args: MultiValue) -> mlua::Result<Value> {
        if op.is_machine() {
            return self.machine_op(lua, op, pos, args);
        }
        if op.is_read() {
            return read(lua, self, op, pos, args);
        }
        match op {
            Op::Storage => return self.storage_table(lua),
            Op::PlaceFeature => {
                let id: String = lua.unpack(args.into_iter().next().unwrap_or(Value::Nil))?;
                return Ok(Value::Integer(self.place_feature(lua, &id, pos)? as i64));
            }
            Op::Drop => return Ok(Value::Boolean(self.drop(lua, pos, args)?)),
            Op::PlaySound | Op::ShowParticles => {
                self.show(lua, op, pos, args)?;
                return Ok(Value::Nil);
            }
            Op::Player => {
                let what = args
                    .get(1)
                    .and_then(|what| what.as_string()?.to_str().ok().map(|s| s.to_string()));
                match what.as_deref() {
                    Some("items") => return self.items(lua, args),
                    Some("item") => return self.item_in_hand(lua, args),
                    _ => {}
                }
                return self.players.op(lua, self.content, self.used, args);
            }
            Op::Players => return self.players.list(lua),
            Op::Weather => {
                let Some(weather) = self.weather else {
                    return Ok(Value::Nil);
                };
                let table = lua.create_table()?;
                let local = !args.is_empty();
                let rain = if local
                    && weather.raining()
                    && (self.block(pos).is_none()
                        || self.light(pos + IVec3::Y).is_none_or(|light| {
                            light.get(defaria_core::light::SKY) != defaria_core::content::MAX_LIGHT
                        })
                        || defaria_core::weather::under_roof(self.content, pos, |at| {
                            self.block(at)
                        })) {
                    0.0
                } else {
                    weather.rain
                };
                let rate = self
                    .content
                    .planet()
                    .and_then(|p| p.weather.as_ref())
                    .map_or(0.0, |c| c.rate);
                table.raw_set("raining", rain > 0.0)?;
                table.raw_set("rain", rain)?;
                table.raw_set("rate", rate * f64::from(rain))?;
                table.raw_set("kind", weather.name())?;
                return Ok(Value::Table(table));
            }
            Op::PlayerData => {
                let id: String = lua.unpack(args.into_iter().next().unwrap_or(Value::Nil))?;
                return self.player_table(lua, &id);
            }
            _ => {}
        }
        let mut args = args.into_iter();
        let mut arg = move || args.next().unwrap_or(Value::Nil);
        let content = self.content;
        let Some(state) = self.voxels.get(pos) else {
            return Ok(match op {
                Op::SetState | Op::Set | Op::Destroy | Op::SetDamage | Op::Schedule => {
                    Value::Boolean(false)
                }
                _ => Value::Nil,
            });
        };
        let info = content.state(state);
        Ok(match op {
            Op::SetState => {
                self.check_writable(pos)?;
                let changes: Table = lua.unpack(arg())?;
                let after = with_values(content, state, &changes)?;
                // Fluid the new state leaves no room for would be pushed
                // aside, or deleted where there's no room around.
                let fluid = self.voxels.get_with_fluid(pos).and_then(|(_, fluid)| fluid);
                if fluid.is_some_and(|fluid| fluid.amount > content.state(after).fluid_room) {
                    // Fluid is only ever moved, so none is made or lost.
                    return Err(mlua::Error::runtime(
                        "`set_state` can't leave less room than the fluid in the voxel",
                    ));
                }
                Value::Boolean(self.voxels.update(pos, after))
            }
            Op::Set => {
                self.check_writable(pos)?;
                let id: String = lua.unpack(arg())?;
                let values: Option<Table> = lua.unpack(arg())?;
                let block = content
                    .block(&id)
                    .ok_or_else(|| mlua::Error::runtime(format!("there's no block `{id}`")))?;
                let base = block.default_state();
                let after = match &values {
                    Some(values) => with_values(content, base, values)?,
                    None => base,
                };
                // Fluid the new block leaves no room for would be pushed
                // aside, or deleted where there's no room around.
                let fluid = self.voxels.get_with_fluid(pos).and_then(|(_, fluid)| fluid);
                let spills =
                    fluid.is_some_and(|fluid| fluid.amount > content.state(after).fluid_room);
                if spills || content.state(after).is_fluid() {
                    // Fluid is only ever moved, so none is made or lost.
                    return Err(mlua::Error::runtime(
                        "`set` can't put fluid in a voxel or replace it: a machine's tanks \
                         pour and draw it",
                    ));
                }
                if content.state(after).block == info.block {
                    // Another state of the same block: not a new block.
                    Value::Boolean(self.voxels.update(pos, after))
                } else if content.block_of(after).has_block_entity()
                    && !content
                        .block_of(after)
                        .block_entity
                        .as_ref()
                        .is_some_and(|def| def.script_placeable)
                {
                    // A new block entity would come from nothing: a
                    // machine (a creative generator, an item source) made
                    // without being placed, which mining then gives.
                    return Err(mlua::Error::runtime(format!(
                        "`set` can't make `{id}`: it has a block entity, so only placing it \
                         makes one"
                    )));
                } else if content.block_of(state).has_block_entity() {
                    // Its block entity would go, with what it holds: a
                    // machine's contents, a pipe's fluid, its `data`.
                    return Err(mlua::Error::runtime(format!(
                        "`set` can't replace `{}`: it has a block entity, which would be lost \
                         with what it holds",
                        content.block_of(state).id
                    )));
                } else if self.voxels.kept(pos).is_some() {
                    // What no mod defines there would be lost for good.
                    Value::Boolean(false)
                } else {
                    self.tables.retain(|(at, _)| *at != Kept::Block(pos));
                    let set = self.voxels.set(pos, after) && after != state;
                    if set {
                        self.drop_scheduled(pos);
                    }
                    Value::Boolean(set)
                }
            }
            Op::Destroy => {
                self.check_writable(pos)?;
                let options: Option<Table> = lua.unpack(arg())?;
                Value::Boolean(self.destroy(pos, options)?)
            }
            Op::SetDamage => {
                self.check_writable(pos)?;
                let share: f64 = lua.unpack(arg())?;
                if !share.is_finite() {
                    return Err(mlua::Error::runtime(
                        "`set_damage` takes a share of the block, from 0 to 1",
                    ));
                }
                // Never quite broken: `block:destroy` is for that.
                let most = f64::from(FULL_DAMAGE);
                let share = (share.clamp(0.0, 1.0) * most).round().min(most - 1.0) as u16;
                let damage = match self.voxels.block(pos) {
                    // Nothing there to damage.
                    Some(block) if block.is_air() => [0; 2],
                    Some(VoxelBlock::Halves(_)) => [share; 2],
                    _ => [share, 0],
                };
                Value::Boolean(self.voxels.set_damage(pos, damage))
            }
            Op::Data => self.data_table(lua, pos)?.map_or(Value::Nil, Value::Table),

            Op::Schedule => {
                self.check_writable(pos)?;
                let ticks = match arg() {
                    Value::Integer(n) => Some(n),
                    Value::Number(n) if n.fract() == 0.0 => Some(n as i64),
                    _ => None,
                }
                .filter(|n| (1..=MAX_TICKS as i64).contains(n))
                .ok_or_else(|| {
                    mlua::Error::runtime(format!(
                        "`schedule` takes a whole number of ticks, 1 to {MAX_TICKS}"
                    ))
                })?;
                let tick = Scheduled {
                    due: self.time + ticks as u64,
                    block: info.block,
                };
                let (coord, local) = ChunkCoord::split(pos);
                let (Some(queue), Some(mut ticks)) = (
                    self.schedule_queue.as_deref_mut(),
                    (self.map.get(coord)).and_then(|chunk| self.schedules.get_mut(chunk).ok()),
                ) else {
                    return Err(mlua::Error::runtime("this world has no scheduled ticks"));
                };
                ticks.put(queue, pos, local, tick);
                if let Some(edited) = self.edited.as_deref_mut() {
                    edited.write(ChunkEdited { pos });
                }
                Value::Boolean(true)
            }
            Op::Scheduled => {
                let (coord, local) = ChunkCoord::split(pos);
                (self.map.get(coord))
                    .and_then(|chunk| self.schedules.get(chunk).ok())
                    .and_then(|ticks| ticks.get(local))
                    // One of a block that's since gone is about to be dropped.
                    .filter(|tick| tick.block == info.block)
                    .map_or(Value::Nil, |tick| {
                        Value::Integer(tick.due.saturating_sub(self.time) as i64)
                    })
            }
            Op::LaidItem => {
                let laid = (self.block_entities.get(pos))
                    .and_then(|entity| self.laid.get(entity).ok())
                    .and_then(|laid| laid.stack.as_ref());
                match laid {
                    Some(stack) => {
                        let item = super::stack_table(lua, content, stack)?;
                        if let Some(data) = stack.data.table(content, stack.item) {
                            item.raw_set("data", table_to_lua(lua, data)?)?;
                        }
                        Value::Table(item)
                    }
                    None => Value::Nil,
                }
            }
            _ => unreachable!("{op:?} is a read or a machine's"),
        })
    }

    /// `world.place_feature(id, pos)`: grows feature `id` from `pos` (the
    /// voxel above the ground) as the terrain would, as ordinary edits,
    /// into air and replaceable blocks without fluid or a block entity
    /// only, and says how many blocks it placed. A tree without room for its
    /// whole trunk, or for every log of a shape of its own, places nothing,
    /// and nor does one that reaches into land that isn't loaded, which
    /// would grow with part of its crown missing. At most
    /// [`MAX_FEATURES`] a call, within [`MAX_FEATURE_REACH`] of the call's
    /// origin, and a step a block.
    fn place_feature(&mut self, lua: &Lua, id: &str, pos: IVec3) -> mlua::Result<usize> {
        if self.features >= MAX_FEATURES {
            return Err(mlua::Error::runtime(format!(
                "`world.place_feature` places at most {MAX_FEATURES} features a call"
            )));
        }
        if let Some(origin) = self.origin
            && (pos - origin).abs().max_element() > MAX_FEATURE_REACH
        {
            return Err(mlua::Error::runtime(format!(
                "`world.place_feature` places a feature at most {MAX_FEATURE_REACH} blocks \
                 from the hook's block"
            )));
        }
        let content = self.content;
        let feature = content
            .feature(id)
            .ok_or_else(|| mlua::Error::runtime(format!("there's no feature `{id}`")))?;
        self.features += 1;
        // The same tree at the same place and time, run after run.
        let mut rng = (pos.x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ (pos.y as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
            ^ (pos.z as u64).wrapping_mul(0x1656_67B1_9E37_79F9)
            ^ self.time;
        let (blocks, stem) = match feature {
            defaria_core::content::Feature::Tree(tree) => {
                // One whose form's script fails doesn't grow, as on the
                // land. It's not the calling script's mistake.
                let Some((mut stem, blocks)) =
                    crate::worldgen::trees::grow_feature(pos, tree, &mut rng)
                else {
                    return Ok(0);
                };
                stem.grown_at = Some(self.time);
                (blocks, Some(stem))
            }
            defaria_core::content::Feature::Block(states) => {
                let pick = defaria_core::perlin::splitmix64(&mut rng) % states.len() as u64;
                (vec![(pos, states[pick as usize], true)], None)
            }
            defaria_core::content::Feature::Structure(_) => {
                return Err(mlua::Error::runtime(format!(
                    "`{id}` is a structure, which scripts can't place yet"
                )));
            }
            defaria_core::content::Feature::Vein(_) => {
                return Err(mlua::Error::runtime(format!(
                    "`{id}` is a vein, which scripts can't place yet"
                )));
            }
            defaria_core::content::Feature::Pool(_) => {
                return Err(mlua::Error::runtime(format!(
                    "`{id}` is a pool, which scripts can't place yet"
                )));
            }
            defaria_core::content::Feature::Rock(_) => {
                return Err(mlua::Error::runtime(format!(
                    "`{id}` is a rock formation, which scripts can't place yet"
                )));
            }
        };
        charge_steps(lua, blocks.len() as u64)?;
        if let Some((_, state, _)) =
            (blocks.iter()).find(|(_, state, _)| content.block_of(*state).has_block_entity())
        {
            return Err(mlua::Error::runtime(format!(
                "`{id}` places `{}`, which has a block entity: only placing it makes one",
                content.block_of(*state).id
            )));
        }
        let room = |voxels: &Voxels, at: IVec3, state: BlockState| {
            voxels.get_with_fluid(at).is_some_and(|(there, fluid)| {
                // A successful no-op set must never turn an existing
                // player block into part of the new tree.
                // Nor may it take the place of one no mod defines.
                fluid.is_none()
                    && voxels.kept(at).is_none()
                    && (stem.is_none() || there != state)
                    && content.state(there).replaceable
                    && !content.block_of(there).has_block_entity()
            })
        };
        // A tree grows only with room for all its logs (and a block
        // feature only into room): never in water, nor through a ceiling.
        let rooted = (blocks.iter())
            .filter(|(.., log)| *log)
            .all(|&(at, state, _)| room(self.voxels, at, state));
        let loaded = (blocks.iter()).all(|&(at, ..)| self.voxels.get(at).is_some());
        if !rooted || !loaded {
            return Ok(0);
        }
        let mut placed = 0;
        for (at, state, log) in blocks {
            // Keep the first crown's leaf and both supports, even if
            // that leaf is replaceable by ordinary placement.
            if let Some(stem) = &stem
                && !log
                && self.voxels.tree_parts_at(at).any(|(_, log)| !log)
            {
                self.voxels.mark_tree(at, stem);
                if let Some(edited) = self.edited.as_deref_mut() {
                    edited.write(ChunkEdited { pos: at });
                }
            } else if room(self.voxels, at, state) && self.voxels.set(at, state) {
                self.tables.retain(|(kept, _)| *kept != Kept::Block(at));
                // A fluid fills the voxel, possibly leaving an existing
                // block in place. Only claim a block we actually put here.
                if let Some(stem) = &stem
                    && self.voxels.get(at) == Some(state)
                {
                    if log {
                        self.voxels.mark_log(at, stem);
                    } else {
                        self.voxels.mark_tree(at, stem);
                    }
                }
                placed += 1;
            }
        }
        Ok(placed)
    }

    /// Counts another `world.drop` or `block:destroy`, or fails if the
    /// call has made [`MAX_DROPS`], and one for each block it may change
    /// besides those near it (a tree's logs).
    fn count_drop(&mut self) -> mlua::Result<()> {
        let most = MAX_DROPS + self.also.len() as u32;
        if self.drops >= most {
            return Err(mlua::Error::runtime(format!(
                "`world.drop` and `block:destroy` run at most {most} times a call"
            )));
        }
        self.drops += 1;
        Ok(())
    }

    /// `world.drop(id, at, count?, properties?, data?)`: drops that many of
    /// an item at `at`, in the voxel `voxel`. Returns whether it did: not
    /// where the world isn't loaded, nor none of it.
    fn drop(&mut self, lua: &Lua, voxel: IVec3, args: MultiValue) -> mlua::Result<bool> {
        let mut args = args.into_iter();
        let at = place(voxel, args.next());
        let id = args.next().unwrap_or(Value::Nil);
        let count = match args.next().unwrap_or(Value::Nil) {
            Value::Nil => Value::Integer(1),
            count => count,
        };
        let mut args = [id, count].into_iter().chain(args);
        let stack = new_stack(lua, self.content, "world.drop", || {
            args.next().unwrap_or(Value::Nil)
        })?;
        self.count_drop()?;
        if stack.count == 0 || self.map.get(ChunkCoord::split(voxel).0).is_none() {
            return Ok(false);
        }
        drop_item(self.commands, stack, at, default());
        Ok(true)
    }

    /// `world.play_sound(id, at)` and `world.show_particles(id, at)`: heard
    /// or seen at `at` by the players who have the world there.
    fn show(&mut self, lua: &Lua, op: Op, voxel: IVec3, args: MultiValue) -> mlua::Result<()> {
        let mut args = args.into_iter();
        let at = place(voxel, args.next());
        let id: String = lua.unpack(args.next().unwrap_or(Value::Nil))?;
        let content = self.content;
        let missing = |what| mlua::Error::runtime(format!("there's no {what} `{id}`"));
        if self.shown >= MAX_SHOWN {
            return Err(mlua::Error::runtime(format!(
                "`world.play_sound` and `world.show_particles` run at most {MAX_SHOWN} times \
                 a call"
            )));
        }
        self.shown += 1;
        if op == Op::PlaySound {
            let sound = content.sound(&id).ok_or_else(|| missing("sound"))?;
            self.sounds.write(SoundAt { at, sound });
        } else {
            let effect =
                (content.particle_effect(&id)).ok_or_else(|| missing("particle effect"))?;
            self.particles.write(ParticlesAt { at, effect });
        }
        Ok(())
    }

    /// `block:destroy({ drops = true }?)`: breaks the block at `pos` (both
    /// halves of two) as mining it does, with the bits and the sound of it, and what a
    /// machine's slots hold spilled. With `drops`, what mining it with
    /// nothing in hand gives lies where it was, and so for what stood on it and breaks with it.
    /// Returns whether there was a block to break.
    fn destroy(&mut self, pos: IVec3, options: Option<Table>) -> mlua::Result<bool> {
        let mut drops = false;
        for pair in options.iter().flat_map(|options| options.pairs()) {
            let (name, value): (String, bool) = pair?;
            if name != "drops" {
                return Err(mlua::Error::runtime(format!(
                    "`block:destroy` has no option `{name}`: it's `drops`"
                )));
            }
            drops = value;
        }
        let Some(block) = self.voxels.block(pos).filter(|block| !block.is_air()) else {
            return Ok(false);
        };
        if (block.parts().iter()).any(|&part| self.content.is_grave(part)) {
            return Err(mlua::Error::runtime(
                "`block:destroy` can't break a gravestone: what it holds would be lost",
            ));
        }
        self.count_drop()?;
        self.settle_data(pos, drops)?;
        for &state in block.parts() {
            self.effects.write(BlockEffect {
                pos,
                state,
                kind: BlockEffectKind::Broken,
            });
            if drops {
                drop_block(self.commands, self.content, pos, state, self.drop_rng);
            }
        }
        crate::mining::remove_mined(
            self.content,
            self.voxels,
            pos,
            block.parts()[0],
            BlockState::AIR,
        );
        self.drop_scheduled(pos);
        // As mining does: what rested on it breaks with it, giving what
        // it drops (`support` would break it for nothing, unless it
        // `drops_unsupported`).
        for pos in around(pos).filter(|_| drops) {
            if let Some(resting) = unsupported(self.content, self.voxels, pos) {
                self.settle_data(pos, true)?;
                drop_block(self.commands, self.content, pos, resting, self.drop_rng);
                self.voxels.set(pos, BlockState::AIR);
                self.drop_scheduled(pos);
            }
        }
        Ok(true)
    }

    /// Takes back the `data` table handed out for the block at `pos`, which is
    /// about to go, writing what the script made of it if it's `kept` in the
    /// item it drops.
    fn settle_data(&mut self, pos: IVec3, kept: bool) -> mlua::Result<()> {
        let handed = (self.tables.iter()).position(|(at, _)| *at == Kept::Block(pos));
        let Some((_, table)) = handed.map(|index| self.tables.remove(index)) else {
            return Ok(());
        };
        if kept
            && let entries = table_from_lua(&table, "data")?
            && let Some(entity) = self.block_entities.get(pos)
            && let Ok(mut data) = self.data.get_mut(entity)
        {
            data.0 = entries;
        }
        Ok(())
    }

    /// Drops the scheduled tick of the voxel at `pos`, whose block the
    /// script has replaced: at once, as the script may put another of its
    /// kind there and ask for a tick for that.
    fn drop_scheduled(&mut self, pos: IVec3) {
        let (coord, local) = ChunkCoord::split(pos);
        if let Some(chunk) = self.map.get(coord)
            && let Ok(mut ticks) = self.schedules.get_mut(chunk)
        {
            ticks.drop_at(local);
        }
    }

    /// Whether the call may change the block at `pos`: within one step of
    /// its origin, or one it was let change.
    fn check_writable(&self, pos: IVec3) -> mlua::Result<()> {
        if self.also.contains(&pos) {
            return Ok(());
        }
        check_writable(self.origin, pos)
    }

    /// The `data` table of the block entity at `pos`, the same one each
    /// time in a call. `None` if it has no [`BlockData`].
    fn data_table(&mut self, lua: &Lua, pos: IVec3) -> mlua::Result<Option<Table>> {
        if self.voxels.retiring(pos) {
            return Ok(None);
        }
        if let Some(table) = self.kept(&Kept::Block(pos)) {
            return Ok(Some(table));
        }
        let Some(data) = self
            .block_entities
            .get(pos)
            .and_then(|entity| self.data.get(entity).ok())
        else {
            return Ok(None);
        };
        let table = table_to_lua(lua, &data.0)?;
        if self.check_writable(pos).is_err() {
            // Out of the call's reach: a copy to read, which can't be
            // changed, and isn't saved.
            Self::set_readonly_deep(&table)?;
            return Ok(Some(table));
        }
        self.tables.push((Kept::Block(pos), table.clone()));
        Ok(Some(table))
    }

    /// The table handed out for `kept` already in this call, if any.
    fn kept(&self, kept: &Kept) -> Option<Table> {
        (self.tables.iter())
            .find(|(at, _)| at == kept)
            .map(|(_, table)| table.clone())
    }

    /// `player:items(what?, when?)`: what they carry, as item tables with
    /// `count`, and for a unique copy its `data`, kept when the hook
    /// returns, as a block's is.
    fn items(&mut self, lua: &Lua, args: MultiValue) -> mlua::Result<Value> {
        let mut args = args.into_iter();
        let id: String = lua.unpack(args.next().unwrap_or(Value::Nil))?;
        args.next();
        let what = args.next().unwrap_or(Value::Nil);
        let when = args.next().unwrap_or(Value::Nil);
        let Some((player, entries)) = self.players.entries(lua, self.content, &id, what, when)?
        else {
            return Ok(Value::Nil);
        };
        let list = lua.create_table()?;
        for stack in entries {
            list.raw_push(self.carried(lua, player, &stack)?)?;
        }
        Ok(Value::Table(list))
    }

    /// `player.item`: what's in their hand, as `player:items()` lists it,
    /// or nil.
    fn item_in_hand(&mut self, lua: &Lua, args: MultiValue) -> mlua::Result<Value> {
        let id: String = lua.unpack(args.into_iter().next().unwrap_or(Value::Nil))?;
        let Some((player, stack)) = self.players.in_hand(&id) else {
            return Ok(Value::Nil);
        };
        Ok(Value::Table(self.carried(lua, player, &stack)?))
    }

    /// `stack`, which `player` carries, as an item table with `count` and
    /// a unique copy's `data`.
    fn carried(&mut self, lua: &Lua, player: Entity, stack: &ItemStack) -> mlua::Result<Table> {
        let item = super::stack_table(lua, self.content, stack)?;
        if let Some(data) = stack.data.table(self.content, stack.item)
            && let Some(copy) = stack.data.copy
            && defaria_core::inventory::model::is_unique(self.content, stack.item)
        {
            let kept = Kept::Item(player, copy);
            let table = match self.kept(&kept) {
                Some(table) => table,
                None => {
                    let table = table_to_lua(lua, data)?;
                    self.tables.push((kept, table.clone()));
                    table
                }
            };
            item.raw_set("data", table)?;
        }
        Ok(item)
    }

    /// The running mod's `storage`, the same table each time in a call,
    /// or nil in a world without any.
    fn storage_table(&mut self, lua: &Lua) -> mlua::Result<Value> {
        let Some(mod_id) = lua.app_data_ref::<ScriptMod>().map(|m| m.0.clone()) else {
            return Ok(Value::Nil);
        };
        let kept = Kept::Storage(mod_id.clone());
        if let Some(table) = self.kept(&kept) {
            return Ok(Value::Table(table));
        }
        let Some(storage) = self.storage.as_deref() else {
            return Ok(Value::Nil);
        };
        let empty = default();
        let table = table_to_lua(lua, storage.0.get(&mod_id).unwrap_or(&empty))?;
        self.tables.push((kept, table.clone()));
        Ok(Value::Table(table))
    }

    /// Player `id`'s `data` for the running mod, the same table each time
    /// in a call, or nil if they aren't playing.
    fn player_table(&mut self, lua: &Lua, id: &str) -> mlua::Result<Value> {
        let Some(mod_id) = lua.app_data_ref::<ScriptMod>().map(|m| m.0.clone()) else {
            return Ok(Value::Nil);
        };
        let Ok(id) = id.parse::<PlayerId>() else {
            return Ok(Value::Nil);
        };
        let kept = Kept::Player(id, mod_id.clone());
        if let Some(table) = self.kept(&kept) {
            return Ok(Value::Table(table));
        }
        let Some(data) = self.players.script_data(id) else {
            return Ok(Value::Nil);
        };
        let empty = default();
        let table = table_to_lua(lua, data.0.get(&mod_id).unwrap_or(&empty))?;
        self.tables.push((kept, table.clone()));
        Ok(Value::Table(table))
    }

    /// The tables in a `data` table, and it, made read-only.
    fn set_readonly_deep(table: &Table) -> mlua::Result<()> {
        for pair in table.pairs::<Value, Value>() {
            if let (_, Value::Table(inner)) = pair? {
                Self::set_readonly_deep(&inner)?;
            }
        }
        table.set_readonly(true);
        Ok(())
    }

    /// Writes back each `data` table handed out, where it changed.
    /// All or nothing: if one can't be saved, none is.
    fn save_data(&mut self) -> mlua::Result<()> {
        let saved = std::mem::take(&mut self.tables)
            .into_iter()
            .map(|(kept, table)| {
                let what = match kept {
                    Kept::Block(_) => "data",
                    Kept::Storage(_) => "storage",
                    Kept::Player(..) => "player.data",
                    Kept::Item(..) => "item.data",
                };
                Ok((kept, table_from_lua(&table, what)?))
            })
            .collect::<mlua::Result<Vec<_>>>()?;
        for (kept, entries) in saved {
            match kept {
                Kept::Block(pos) => {
                    let Some(mut data) = self
                        .block_entities
                        .get(pos)
                        .and_then(|entity| self.data.get_mut(entity).ok())
                    else {
                        continue;
                    };
                    if data.0 != entries {
                        data.0 = entries;
                    }
                }
                Kept::Storage(mod_id) => {
                    if let Some(storage) = self.storage.as_deref_mut() {
                        keep(&mut storage.0, mod_id, entries);
                    }
                }
                Kept::Player(id, mod_id) => {
                    if let Some(mut data) = self.players.script_data(id) {
                        keep(&mut data.0, mod_id, entries);
                    }
                }
                Kept::Item(player, copy) => {
                    (self.players).set_copy_data(self.content, player, copy, entries);
                }
            }
        }
        Ok(())
    }
}

/// The place `world.drop` and the like send first of their arguments.
fn place(voxel: IVec3, arg: Option<Value>) -> bevy::math::DVec3 {
    match arg {
        Some(Value::Vector(at)) => Vec3::new(at.x(), at.y(), at.z()).as_dvec3(),
        Some(Value::Nil) => voxel.as_dvec3() + 0.5,
        _ => unreachable!("the `world` global sends a place"),
    }
}

/// Keeps `entries` as `mod_id`'s, where it changed; an empty table is no
/// entry.
fn keep(
    tables: &mut std::collections::BTreeMap<String, crate::script::storage::Table>,
    mod_id: String,
    entries: crate::script::storage::Table,
) {
    if entries.is_empty() {
        tables.remove(&mod_id);
    } else if tables.get(&mod_id) != Some(&entries) {
        tables.insert(mod_id, entries);
    }
}

/// The most features one call may place (`world.place_feature`): each is
/// a few hundred edits.
pub const MAX_FEATURES: u32 = 4;

/// The most times one call may drop items (`world.drop`) or break a block
/// (`block:destroy`), between them: what's dropped is an entity each.
pub const MAX_DROPS: u32 = 16;

/// The most sounds and particle effects one call may play and show,
/// between them: each is a message to every client near it.
pub const MAX_SHOWN: u32 = 16;

/// How far from a hook's block it may place a feature, on each axis.
pub const MAX_FEATURE_REACH: i32 = 16;

/// Whether a call with `origin` may change the block at `pos`: within one
/// step of it.
pub(super) fn check_writable(origin: Option<IVec3>, pos: IVec3) -> mlua::Result<()> {
    match origin {
        // In i64: any two positions' distance fits.
        Some(origin) if (pos.as_i64vec3() - origin.as_i64vec3()).abs().element_sum() <= 1 => Ok(()),
        _ => Err(mlua::Error::runtime(format!(
            "can't change the block at ({}, {}, {}): a hook can change only its own \
             block and the six next to it",
            pos.x, pos.y, pos.z
        ))),
    }
}

/// `state` with the property values in `changes` set.
fn with_values(content: &Content, state: BlockState, changes: &Table) -> mlua::Result<BlockState> {
    changed_state(
        content.block_of(state),
        &content.state(state).values,
        changes,
    )
}

impl WorldView for Call<'_, '_, '_> {
    fn content(&self) -> &Content {
        self.content
    }

    fn block(&self, pos: IVec3) -> Option<BlockState> {
        self.voxels.get(pos)
    }

    fn damage(&self, pos: IVec3) -> Damage {
        self.voxels.damage(pos)
    }

    fn fluid(&self, pos: IVec3) -> Option<VoxelFluid> {
        self.voxels.get_with_fluid(pos).and_then(|(_, fluid)| fluid)
    }

    fn light(&self, pos: IVec3) -> Option<Light> {
        let (coord, local) = ChunkCoord::split(pos);
        let chunk = self.map.get(coord)?;
        self.lights.get(chunk).ok().map(|light| light.at(local))
    }

    fn time(&self) -> u64 {
        self.time
    }
}

#[cfg(test)]
mod tests;
