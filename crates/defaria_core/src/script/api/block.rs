//! [`BlockRef`]: a script's handle on a block, by position.

use bevy::prelude::*;
use mlua::{
    AnyUserData, Lua, MetaMethod, MultiValue, ObjectLike, Table, UserData, UserDataFields, Value,
    Vector,
};

use super::world::{Op, current_serial, world_op};
use crate::content::{Block, BlockState, Direction};

/// A block, as a script sees it: its position, and through the call it
/// was made in, its id, state, stats and data, and changing it.
///
/// - `block.pos`: its position, a vector.
/// - `block.id`, `block.name`: its block's id and its state's name.
/// - `block.state`: its property values, a table (`true`/`false` for
///   those that are `"true"`/`"false"`).
/// - `block.data`: its block entity's data, a table that's saved when the
///   hook returns, or nil for a block with no block entity.
/// - `block.light`: the light in its voxel, `{ sky, red, green, blue }`
///   from 0 to 15, or nil where there's none worked out.
/// - `block.damage`: how damaged it is, from 0 to nearly 1, where it would
///   break (of two halves, the more damaged's). It mends by itself.
/// - `block.tool`: the tool it needs, `{ kind, level }`, or nil for one
///   that breaks by hand.
/// - `block:stat(name)`: a stat of its state, or nil.
/// - `block:is(matcher)`: whether its state is one a matcher matches (as
///   in mod files: `"defaria:soil"`, `"#rock"`, `{ block, when }`, ...).
/// - `block:set_state { prop = value }`: changes some of its properties.
/// - `block:set(id, { prop = value }?)`: makes it another block.
/// - `block:destroy({ drops = true }?)`: breaks it, as mining does.
/// - `block:set_damage(share)`: sets how damaged it is, both halves
///   of two.
/// - `block:neighbour(face)`: the block next to it on that face, or nil
///   if it isn't loaded.
/// - `block:schedule(ticks)`: runs its `on_scheduled` that many world
///   ticks later.
/// - `block:scheduled()`: the ticks until then, or nil if it hasn't asked.
///
/// Changes return whether the block changed, and are allowed only within
/// one step of the block the hook is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockRef {
    pub pos: IVec3,
    serial: u64,
}

impl BlockRef {
    /// A handle on the block at `pos`, for the call running in `lua`.
    pub fn create(lua: &Lua, pos: IVec3) -> mlua::Result<AnyUserData> {
        lua.create_userdata(BlockRef {
            pos,
            serial: current_serial(lua),
        })
    }

    /// A handle on the block at `pos`, or nil if it isn't loaded.
    pub fn loaded(lua: &Lua, pos: IVec3) -> mlua::Result<Value> {
        let serial = current_serial(lua);
        if world_op(lua, serial, Op::Loaded, pos, ())? != Value::Boolean(true) {
            return Ok(Value::Nil);
        }
        Ok(Value::UserData(Self::create(lua, pos)?))
    }
}

/// A property value a script gave, as it's written in content.
fn value_text(name: &str, value: Value) -> mlua::Result<String> {
    Ok(match value {
        Value::Boolean(b) => b.to_string(),
        Value::Integer(n) => n.to_string(),
        Value::Number(n) if n.fract() == 0.0 => (n as i64).to_string(),
        Value::String(text) => text.to_str()?.to_string(),
        other => {
            return Err(mlua::Error::runtime(format!(
                "property `{name}` can't be a {}",
                other.type_name()
            )));
        }
    })
}

/// The state of `block` with property values `values`, but those in
/// `changes` set.
pub fn changed_state(
    block: &Block,
    values: &[(String, String)],
    changes: &Table,
) -> mlua::Result<BlockState> {
    let mut values = values.to_vec();
    for pair in changes.pairs::<String, Value>() {
        let (name, value) = pair?;
        let text = value_text(&name, value)?;
        let property = block
            .properties
            .iter()
            .find(|p| p.name == name)
            .ok_or_else(|| {
                mlua::Error::runtime(format!("block `{}` has no property `{name}`", block.id))
            })?;
        if !property.values.contains(&text) {
            return Err(mlua::Error::runtime(format!(
                "block `{}`'s `{name}` can't be `{text}`: it's one of {}",
                block.id,
                property.values.join(", ")
            )));
        }
        if let Some(slot) = values.iter_mut().find(|(n, _)| *n == name) {
            slot.1 = text;
        }
    }
    let pairs: Vec<(&str, &str)> = values
        .iter()
        .map(|(n, v)| (n.as_str(), v.as_str()))
        .collect();
    block
        .state(&pairs)
        .ok_or_else(|| mlua::Error::runtime("no such state"))
}

/// A position as a vector.
pub fn vector(pos: IVec3) -> Vector {
    Vector::new(pos.x as f32, pos.y as f32, pos.z as f32)
}

/// A position from a vector or three numbers, rounded down to the block.
pub fn position(lua: &Lua, args: MultiValue) -> mlua::Result<IVec3> {
    let args: Vec<Value> = args.into_iter().collect();
    let pos = match args.as_slice() {
        [Value::Vector(v), ..] => Vec3::new(v.x(), v.y(), v.z()),
        [x, y, z, ..] => Vec3::new(
            lua.unpack::<f32>(x.clone())?,
            lua.unpack::<f32>(y.clone())?,
            lua.unpack::<f32>(z.clone())?,
        ),
        _ => {
            return Err(mlua::Error::runtime(
                "a position is a vector, or three numbers",
            ));
        }
    };
    in_bounds(pos.floor()).map(|pos| pos.as_ivec3())
}

/// `pos`, or an error for one no world reaches.
fn in_bounds(pos: Vec3) -> mlua::Result<Vec3> {
    if pos.is_finite() && pos.abs().max_element() <= MAX_COORD as f32 {
        Ok(pos)
    } else {
        Err(mlua::Error::runtime(format!(
            "there's no block at ({}, {}, {}): positions are at most {MAX_COORD} from the \
             origin on each axis",
            pos.x, pos.y, pos.z
        )))
    }
}

/// A place in the world, for something that isn't a block (an item
/// lying there): a vector is the very place, and a block's handle the
/// middle of the block.
/// Pass the integer voxel separately. A handle's centre need never go
/// through a single-precision vector.
pub fn place(value: Value) -> mlua::Result<(IVec3, Option<Vector>)> {
    match value {
        Value::Vector(at) => {
            let pos = in_bounds(Vec3::new(at.x(), at.y(), at.z()))?;
            Ok((pos.floor().as_ivec3(), Some(at)))
        }
        _ => {
            if let Value::UserData(handle) = value
                && let Some(pos) = handle_pos(&handle)
            {
                in_bounds(pos.as_vec3())?;
                return Ok((pos, None));
            }
            Err(mlua::Error::runtime("a place is a vector, or a block"))
        }
    }
}

/// The furthest a position a script gives may be from the origin on each
/// axis, 2^30: so far that no world reaches it, and near enough that the
/// difference of two positions never overflows.
const MAX_COORD: i32 = 1 << 30;

/// A face from its name: `up`, `down`, `north`, `south`, `east` or `west`.
pub fn face_named(name: &str) -> mlua::Result<Direction> {
    Direction::from_name(name).ok_or_else(|| {
        mlua::Error::runtime(format!(
            "there's no face `{name}`: it's up, down, north, south, east or west"
        ))
    })
}

/// A handle on a block by position, made in some call: a [`BlockRef`], or
/// a machine's handle, which is a block handle and more.
pub trait Located: 'static {
    fn pos(&self) -> IVec3;
    fn serial(&self) -> u64;

    fn op(&self, lua: &Lua, op: Op, args: impl mlua::IntoLuaMulti) -> mlua::Result<Value> {
        world_op(lua, self.serial(), op, self.pos(), args)
    }
}

impl Located for BlockRef {
    fn pos(&self) -> IVec3 {
        self.pos
    }

    fn serial(&self) -> u64 {
        self.serial
    }
}

/// A block handle's fields: `pos`, `id`, `name`, `state`, `data`, `light`,
/// `fluid`, `damage` and `tool`.
pub fn add_block_fields<T: Located, F: UserDataFields<T>>(fields: &mut F) {
    fields.add_field_method_get("pos", |_, block| Ok(vector(block.pos())));
    fields.add_field_method_get("id", |lua, block| block.op(lua, Op::Id, ()));
    fields.add_field_method_get("name", |lua, block| block.op(lua, Op::Name, ()));
    fields.add_field_method_get("state", |lua, block| block.op(lua, Op::State, ()));
    fields.add_field_method_get("data", |lua, block| block.op(lua, Op::Data, ()));
    fields.add_field_method_get("light", |lua, block| block.op(lua, Op::Light, ()));
    fields.add_field_method_get("fluid", |lua, block| block.op(lua, Op::Fluid, ()));
    fields.add_field_method_get("damage", |lua, block| block.op(lua, Op::Damage, ()));
    fields.add_field_method_get("tool", |lua, block| block.op(lua, Op::NeedsTool, ()));
}

/// A block handle's methods: `stat`, `is`, `set_state`, `set`, `destroy`,
/// `set_damage`, `neighbour`, and
/// comparing and printing handles.
pub fn add_block_methods<T: Located, M: mlua::UserDataMethods<T>>(methods: &mut M) {
    methods.add_method("stat", |lua, block, name: String| {
        block.op(lua, Op::Stat, name)
    });
    methods.add_method("set_state", |lua, block, values: Table| {
        block.op(lua, Op::SetState, values)
    });
    methods.add_method(
        "set",
        |lua, block, (id, values): (String, Option<Table>)| block.op(lua, Op::Set, (id, values)),
    );
    methods.add_method("destroy", |lua, block, options: Option<Table>| {
        block.op(lua, Op::Destroy, options)
    });
    methods.add_method("set_damage", |lua, block, share: Value| {
        block.op(lua, Op::SetDamage, share)
    });
    methods.add_method("schedule", |lua, block, ticks: Value| {
        block.op(lua, Op::Schedule, ticks)
    });
    methods.add_method("scheduled", |lua, block, ()| {
        block.op(lua, Op::Scheduled, ())
    });
    methods.add_method("laid_item", |lua, block, ()| {
        block.op(lua, Op::LaidItem, ())
    });
    methods.add_method("is", |lua, block, matcher: Value| {
        block.op(lua, Op::Is, matcher)
    });
    methods.add_method("neighbour", |lua, block, face: String| {
        let face = face_named(&face)?;
        BlockRef::loaded(lua, block.pos() + face.normal())
    });
    methods.add_meta_method(MetaMethod::Eq, |_, block, other: AnyUserData| {
        Ok(handle_pos(&other) == Some(block.pos()))
    });
    methods.add_meta_method(MetaMethod::ToString, |_, block, ()| {
        let IVec3 { x, y, z } = block.pos();
        Ok(format!("block at ({x}, {y}, {z})"))
    });
}

/// The position of a block handle, or of any handle that is one and more
/// (a machine's, which has a block handle's `pos`).
pub fn handle_pos(handle: &AnyUserData) -> Option<IVec3> {
    if let Ok(block) = handle.borrow::<BlockRef>() {
        return Some(block.pos);
    }
    let pos: Vector = handle.get("pos").ok()?;
    Some(Vec3::new(pos.x(), pos.y(), pos.z()).as_ivec3())
}

impl UserData for BlockRef {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        add_block_fields(fields);
    }

    fn add_methods<M: mlua::UserDataMethods<Self>>(methods: &mut M) {
        add_block_methods(methods);
    }
}
