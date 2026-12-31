//! Structures as content: `structures/<name>.json5`, a saved box of block
//! states (with their block entities' data) that a `structure` feature
//! places in a planet's world (see "Structures" in `docs/modding.md`).
//! The server's `worldgen::structures` places them, and its `structure`
//! command saves one from the world ([`write_structure`]).

use std::collections::BTreeMap;

use bevy::prelude::*;

use super::{BlockState, Content, block_state, schema::StructureDef, state_name::StateName};
use crate::block_entity::{BlockEntityData, SavedPart, Value};

/// The most blocks a structure may be on each side.
pub const MAX_SIZE: i32 = 48;
/// The character in a structure's layers that leaves a voxel as it is.
pub const KEEP: char = ' ';

/// A structure, baked: its size and what it sets, by where in its box
/// (`x` east, `y` up, `z` south, from its lowest corner).
#[derive(Debug, Clone, PartialEq)]
pub struct Structure {
    pub id: String,
    pub size: IVec3,
    /// Every voxel it sets (air included), the rest left as they are.
    /// States that belong in the fluid layer when generating the box.
    pub fluids: Vec<BlockState>,
    pub blocks: Vec<(IVec3, BlockState)>,
    pub block_entities: Vec<(IVec3, BlockEntityData)>,
    /// [`Self::blocks`] turned 0 to 3 quarter turns (see
    /// [`Self::turned_pos`] and [`Content::turned`]), worked out once.
    pub turned: [Vec<(IVec3, BlockState)>; 4],
}

/// Bakes structure `id`, from mod `namespace`.
pub fn bake_structure(
    id: &str,
    def: &StructureDef,
    namespace: &str,
    content: &Content,
) -> Result<Structure, String> {
    let mut key = BTreeMap::new();
    for (symbol, name) in &def.key {
        let mut chars = symbol.chars();
        let (Some(symbol), None) = (chars.next(), chars.next()) else {
            return Err(format!("`key`: `{symbol}` isn't one character"));
        };
        if symbol == KEEP {
            return Err("`key`: a space leaves a voxel as it is; it can't name a block".into());
        }
        let state =
            named_state(name, namespace, content).map_err(|e| format!("`key` `{symbol}`: {e}"))?;
        key.insert(symbol, state);
    }
    let height = def.layers.len() as i32;
    let depth = def.layers.iter().map(Vec::len).max().unwrap_or(0) as i32;
    let width = (def.layers.iter().flatten())
        .map(|row| row.chars().count())
        .max()
        .unwrap_or(0) as i32;
    let size = IVec3::new(width, height, depth);
    if size.min_element() < 1 || size.max_element() > MAX_SIZE {
        return Err(format!(
            "its size is {width}×{height}×{depth}; each side must be 1 to {MAX_SIZE}"
        ));
    }
    let mut blocks = Vec::new();
    for (y, layer) in def.layers.iter().enumerate() {
        for (z, row) in layer.iter().enumerate() {
            for (x, symbol) in row.chars().enumerate() {
                if symbol == KEEP {
                    continue;
                }
                let state = key.get(&symbol).ok_or_else(|| {
                    format!(
                        "`layers` {} row {}: `{symbol}` isn't in `key`",
                        y + 1,
                        z + 1
                    )
                })?;
                blocks.push((IVec3::new(x as i32, y as i32, z as i32), *state));
            }
        }
    }
    let block_entities = (def.block_entities.iter().enumerate())
        .map(|(i, entity)| {
            let at = IVec3::from_array(entity.at);
            let here = blocks.iter().find(|(pos, _)| *pos == at);
            let Some((_, state)) = here else {
                return Err(format!(
                    "`block_entities` {}: nothing is set at {at} to have it",
                    i + 1
                ));
            };
            let kind = content.block_of(*state).id.clone();
            let parts = (entity.parts.iter())
                .map(|(key, part)| {
                    let saved = SavedPart {
                        version: part.version,
                        value: part.value.clone(),
                    };
                    (key.clone(), saved)
                })
                .collect();
            Ok((at, BlockEntityData { kind, parts }))
        })
        .collect::<Result<_, String>>()?;
    let mut structure = Structure {
        id: id.into(),
        size,
        blocks,
        fluids: key
            .values()
            .copied()
            .filter(|&state| content.state(state).fluid.is_some())
            .collect(),
        block_entities,
        turned: Default::default(),
    };
    structure.turned = std::array::from_fn(|turns| {
        let turns = turns as u8;
        (structure.blocks.iter())
            .map(|&(pos, state)| {
                (
                    structure.turned_pos(pos, turns),
                    content.turned(state, turns),
                )
            })
            .collect()
    });
    Ok(structure)
}

/// The block state `name` names, as saves do (`log[axis=y,wood=oak]`),
/// ids and material values without a mod taken to be `namespace`'s.
fn named_state(name: &str, namespace: &str, content: &Content) -> Result<BlockState, String> {
    let parsed = StateName::parse(name)?;
    if parsed.id == super::AIR && parsed.values.is_empty() {
        return Ok(BlockState::AIR);
    }
    if parsed.id == super::COMBINED {
        return Err("a voxel of two halves can't be in a structure yet".into());
    }
    let properties = parsed.values.into_iter().collect();
    block_state(&parsed.id, &properties, namespace, content)
}

impl Structure {
    /// Its size turned `turns` quarter turns about the vertical.
    pub fn turned_size(&self, turns: u8) -> IVec3 {
        if turns % 2 == 1 {
            IVec3::new(self.size.z, self.size.y, self.size.x)
        } else {
            self.size
        }
    }

    /// Where a voxel at `pos` in its box goes once it's turned `turns`
    /// quarter turns clockwise seen from above (north to east), in the
    /// turned box.
    pub fn turned_pos(&self, pos: IVec3, turns: u8) -> IVec3 {
        let (w, d) = (self.size.x - 1, self.size.z - 1);
        match turns % 4 {
            0 => pos,
            1 => IVec3::new(d - pos.z, pos.y, pos.x),
            2 => IVec3::new(w - pos.x, pos.y, d - pos.z),
            _ => IVec3::new(pos.z, pos.y, w - pos.x),
        }
    }
}

/// The sides properties name, in clockwise order seen from above.
const SIDES: [&str; 4] = ["north", "east", "south", "west"];

impl Content {
    /// `state` turned `turns` quarter turns clockwise seen from above: an
    /// `axis` of `x` and `z` swap on odd turns, and any property whose
    /// value is a side (`north`, `east`, `south`, `west`: a `facing`, a
    /// vertical slab's `half`) moves round. Anything else stays as it is.
    pub fn turned(&self, state: BlockState, turns: u8) -> BlockState {
        let turns = turns % 4;
        if turns == 0 {
            return state;
        }
        let info = self.state(state);
        let mut changed = false;
        let values: Vec<(String, String)> = (info.values.iter())
            .map(|(name, value)| {
                let turned = match name.as_str() {
                    "axis" if turns % 2 == 1 => match value.as_str() {
                        "x" => Some("z".to_string()),
                        "z" => Some("x".to_string()),
                        _ => None,
                    },
                    _ => SIDES
                        .iter()
                        .position(|side| side == value)
                        .map(|i| SIDES[(i + turns as usize) % 4].to_string()),
                };
                changed |= turned.is_some();
                (name.clone(), turned.unwrap_or_else(|| value.clone()))
            })
            .collect();
        if !changed {
            return state;
        }
        let pairs: Vec<(&str, &str)> = values
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        self.blocks[info.block].state(&pairs).unwrap_or(state)
    }

    /// The structure `id`, if a mod has one.
    pub fn structure(&self, id: &str) -> Option<&Structure> {
        self.structures.get(id)
    }
}

/// A structure file (`structures/<name>.json5`) for a box of the world:
/// `state(pos)` the block at each of its voxels (`pos` from its lowest
/// corner, every voxel of `size`) and `entity(pos)` its block entity's
/// data, if it has one. Air is written as air, so placing it clears what
/// was there. Errors if it uses more kinds of block than there are
/// characters to name them by.
pub fn write_structure(
    content: &Content,
    size: IVec3,
    state: impl Fn(IVec3) -> BlockState,
    entity: impl Fn(IVec3) -> Option<BlockEntityData>,
) -> Result<String, String> {
    const SYMBOLS: &str =
        ".#abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789!$%&*+-=?@^~<>/|";
    let mut symbols: BTreeMap<BlockState, char> = BTreeMap::new();
    let mut next = SYMBOLS.chars();
    let mut symbol_for = |state: BlockState| -> Result<char, String> {
        if let Some(&symbol) = symbols.get(&state) {
            return Ok(symbol);
        }
        let symbol = next
            .next()
            .ok_or_else(|| format!("it has more than {} kinds of block", SYMBOLS.len()))?;
        symbols.insert(state, symbol);
        Ok(symbol)
    };
    // Air first, as `.`.
    symbol_for(BlockState::AIR)?;
    let mut layers = Vec::new();
    let mut entities = Vec::new();
    for y in 0..size.y {
        let mut rows = Vec::new();
        for z in 0..size.z {
            let mut row = String::new();
            for x in 0..size.x {
                let pos = IVec3::new(x, y, z);
                row.push(symbol_for(state(pos))?);
                if let Some(data) = entity(pos) {
                    entities.push((pos, data));
                }
            }
            rows.push(row);
        }
        layers.push(rows);
    }
    let mut out =
        String::from("// Saved from the world with the `structure` command.\n{\n  key: {\n");
    for (state, symbol) in &symbols {
        let info = content.state(*state);
        let name =
            StateName::new(&content.blocks[info.block].id, info.values.iter().cloned()).to_string();
        out.push_str(&format!(
            "    {}: {},\n",
            quote(&symbol.to_string()),
            quote(&name)
        ));
    }
    out.push_str("  },\n  // Bottom up; each row runs east, rows run south.\n  layers: [\n");
    for rows in &layers {
        out.push_str("    [\n");
        for row in rows {
            out.push_str(&format!("      {},\n", quote(row)));
        }
        out.push_str("    ],\n");
    }
    out.push_str("  ],\n");
    if !entities.is_empty() {
        out.push_str("  block_entities: [\n");
        for (pos, data) in &entities {
            out.push_str(&format!(
                "    {{ at: [{}, {}, {}], parts: {{",
                pos.x, pos.y, pos.z
            ));
            for (key, part) in &data.parts {
                out.push_str(&format!(
                    " {}: {{ version: {}, value: {} }},",
                    quote(key),
                    part.version,
                    json(&part.value)
                ));
            }
            out.push_str(" } },\n");
        }
        out.push_str("  ],\n");
    }
    out.push_str("}\n");
    Ok(out)
}

/// `text` as a JSON string.
fn quote(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// `value` as JSON5: floats always with a point, so they read back as
/// floats.
fn json(value: &Value) -> String {
    match value {
        Value::Bool(b) => b.to_string(),
        Value::Int(i) => i.to_string(),
        Value::Float(f) if f.is_finite() => format!("{f:?}"),
        Value::Float(f) if f.is_nan() => "NaN".into(),
        Value::Float(f) => (if *f > 0.0 { "Infinity" } else { "-Infinity" }).into(),
        Value::Text(text) => quote(text),
        Value::List(items) => format!(
            "[{}]",
            items.iter().map(json).collect::<Vec<_>>().join(", ")
        ),
        Value::Table(table) => format!(
            "{{ {} }}",
            table
                .iter()
                .map(|(key, value)| format!("{}: {}", quote(key), json(value)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

#[cfg(test)]
mod tests;
