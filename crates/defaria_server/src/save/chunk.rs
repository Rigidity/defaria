//! The on-disk form of one chunk. See `docs/world-format.md`.
//!
//! Block states are saved by name (`defaria:stone`, `defaria:log[axis=x]`),
//! not by their index in [`Content::states`], since that index changes
//! whenever a mod adds, removes or reorders blocks. Each chunk has a
//! palette of the names it uses and stores every voxel as a bit-packed
//! index into it, using as few bits as the palette needs (none for a chunk
//! of one block, such as all air or all stone). That's then
//! zlib-compressed. Each voxel's fluid is saved the same way: a palette of
//! the fluids the chunk holds, after "none", an index per voxel into it,
//! and then the amounts of the fluid that isn't a full block. A voxel
//! holding two halves (a double slab) is saved as the engine's
//! `combined` state for their axis, and its halves, each an index into
//! the palette, in a list of their own after the voxels. The damage of
//! the blocks that have some is a list too, at the end.
//!
//! The payload starts with the world's time ([`WorldTime`] ticks) when the
//! chunk was saved, which is as far as it was simulated: what catching up
//! on load (#129) goes by.
//!
//! The blob starts with a format byte, so a future format can still read
//! chunks saved by this one.
//!
//! [`WorldTime`]: defaria_core::day::WorldTime

use bevy::{
    platform::collections::{HashMap, HashSet},
    prelude::*,
};

use crate::block_entity::{read_text, read_value, write_text, write_value};
use defaria_core::{
    block_entity::{BlockEntityData, SavedPart, Value},
    content::{BlockState, COMBINED, Content, Direction, FULL_FLUID, State, StateName, split_axis},
    mining::FULL_DAMAGE,
    world::{CHUNK_VOLUME, Chunk, Damage, SavedEntity, Stem, TreePiece, VoxelFluid},
};

/// The chunk format this build writes.
pub const CHUNK_FORMAT: u8 = 10;
/// The most entities a saved chunk may hold, against damaged data.
const MAX_ENTITIES: usize = 1 << 16;
/// How hard zlib tries: 0 (store) to 10. 6 is its usual default; it's
/// nearly as small as the slowest levels on voxel data and much faster.
const COMPRESSION_LEVEL: u8 = 6;

/// Converts between block states and the names they're saved under.
#[derive(Debug, Clone)]
pub struct StateNames {
    /// By state index.
    names: Vec<String>,
    by_name: HashMap<String, BlockState>,
    /// Each block's default state, by block id, for a saved state whose
    /// properties don't exist any more.
    by_block: HashMap<String, BlockState>,
    /// Whether each state is a fluid's, by state index.
    fluids: Vec<bool>,
    /// Each state's `fluid_room`, by state index.
    rooms: Vec<u16>,
    /// The side of its voxel each state fills half of, if it's a half,
    /// by state index.
    halves: Vec<Option<Direction>>,
    /// The `combined` block's states, by axis, if any mod has halves.
    combined: Option<[BlockState; 3]>,
}

impl StateNames {
    pub fn new(content: &Content) -> Self {
        let name = |state: &State| {
            StateName::new(
                &content.blocks[state.block].id,
                state.values.iter().cloned(),
            )
            .to_string()
        };
        let names: Vec<String> = content.states.iter().map(name).collect();
        let by_name = names
            .iter()
            .enumerate()
            .map(|(i, name)| (name.clone(), BlockState(i as u16)))
            .collect();
        let by_block = content
            .blocks
            .iter()
            .filter(|block| block.id != COMBINED)
            .map(|block| (block.id.clone(), block.default_state()))
            .collect();
        Self {
            names,
            by_name,
            by_block,
            fluids: content
                .states
                .iter()
                .map(|state| state.is_fluid())
                .collect(),
            rooms: content
                .states
                .iter()
                .map(|state| state.fluid_room)
                .collect(),
            halves: content.states.iter().map(|state| state.half).collect(),
            combined: content.combined_states(),
        }
    }

    /// The `combined` state of a voxel holding `low` and `high`, in that
    /// order, if they still fill its opposite halves.
    fn combined(&self, low: BlockState, high: BlockState) -> Option<BlockState> {
        let side = |state: BlockState| self.halves.get(state.0 as usize).copied().flatten();
        Some(self.combined?[split_axis(side(low)?, side(high)?)?])
    }

    /// Whether `state` is a `combined` one, which only a voxel's halves
    /// make.
    fn is_combined(&self, state: BlockState) -> bool {
        self.combined.is_some_and(|states| states.contains(&state))
    }

    /// How much fluid `state` leaves room for (see `fluid_room`).
    pub fn fluid_room(&self, state: BlockState) -> u16 {
        self.rooms.get(state.0 as usize).copied().unwrap_or(0)
    }

    /// Whether `state` is a fluid's.
    pub fn is_fluid(&self, state: BlockState) -> bool {
        self.fluids.get(state.0 as usize).copied().unwrap_or(false)
    }

    /// Whether a block with this id is defined.
    pub fn has_block(&self, id: &str) -> bool {
        self.by_block.contains_key(id)
    }

    pub fn name(&self, state: BlockState) -> &str {
        self.names.get(state.0 as usize).unwrap_or(&self.names[0])
    }

    /// The id of the block of `state`.
    pub fn block_id(&self, state: BlockState) -> &str {
        StateName::id_of(self.name(state))
    }

    /// The state saved as `name`. A block that's gone (its mod was removed)
    /// comes back as air; a state whose properties changed comes back as its
    /// block's default state.
    pub fn state(&self, name: &str) -> BlockState {
        if let Some(&state) = self.by_name.get(name) {
            return state;
        }
        self.by_block
            .get(StateName::id_of(name))
            .copied()
            .unwrap_or(BlockState::AIR)
    }
}

/// Encodes a chunk, simulated until `ticks` of the world's time. See the
/// module docs.
pub fn encode(chunk: &Chunk, ticks: u64, names: &StateNames) -> Vec<u8> {
    let mut palette: Vec<BlockState> = Vec::new();
    let mut palette_index: HashMap<BlockState, u32> = HashMap::new();
    let indices: Vec<u32> = chunk
        .voxels()
        .iter()
        .map(|&state| {
            *palette_index.entry(state).or_insert_with(|| {
                palette.push(state);
                palette.len() as u32 - 1
            })
        })
        .collect();
    // Each voxel of two halves, in voxel order, with its halves in the
    // palette too.
    let mut halves: Vec<(usize, [BlockState; 2])> = chunk.halves().collect();
    halves.sort_unstable_by_key(|&(index, _)| index);
    let halves: Vec<(usize, [u32; 2])> = halves
        .into_iter()
        .map(|(index, parts)| {
            let entries = parts.map(|state| {
                *palette_index.entry(state).or_insert_with(|| {
                    palette.push(state);
                    palette.len() as u32 - 1
                })
            });
            (index, entries)
        })
        .collect();

    let mut payload = Vec::new();
    write_varint(&mut payload, ticks);
    write_varint(&mut payload, palette.len() as u64);
    for &state in &palette {
        let name = names.name(state).as_bytes();
        write_varint(&mut payload, name.len() as u64);
        payload.extend_from_slice(name);
    }
    pack(&mut payload, &indices, bits_for(palette.len()));
    write_varint(&mut payload, halves.len() as u64);
    for (index, [low, high]) in halves {
        write_varint(&mut payload, index as u64);
        write_varint(&mut payload, low as u64);
        write_varint(&mut payload, high as u64);
    }

    // Fluid: its palette, after "none" at 0, and an index per voxel into
    // it; then the amounts that aren't full, in voxel order.
    let mut fluids: Vec<BlockState> = Vec::new();
    let mut fluid_indices = vec![0; CHUNK_VOLUME];
    let mut partial = Vec::new();
    for (index, fluid) in chunk.fluids() {
        let entry = match fluids.iter().position(|&kind| kind == fluid.kind) {
            Some(entry) => entry,
            None => {
                fluids.push(fluid.kind);
                fluids.len() - 1
            }
        };
        fluid_indices[index] = entry as u32 + 1;
        if fluid.amount < FULL_FLUID {
            partial.push((index, fluid.amount));
        }
    }
    write_varint(&mut payload, fluids.len() as u64);
    for &kind in &fluids {
        write_text(&mut payload, names.name(kind));
    }
    pack(&mut payload, &fluid_indices, bits_for(fluids.len() + 1));
    write_varint(&mut payload, partial.len() as u64);
    for (index, amount) in partial {
        write_varint(&mut payload, index as u64);
        write_varint(&mut payload, amount as u64);
    }

    // Block entities, in voxel order too.
    let mut entities: Vec<(usize, &BlockEntityData)> = chunk.block_entities().collect();
    entities.sort_unstable_by_key(|&(index, _)| index);
    write_varint(&mut payload, entities.len() as u64);
    for (index, data) in entities {
        write_varint(&mut payload, index as u64);
        write_text(&mut payload, &data.kind);
        write_varint(&mut payload, data.parts.len() as u64);
        for (key, part) in &data.parts {
            write_text(&mut payload, key);
            write_varint(&mut payload, part.version as u64);
            write_value(&mut payload, &part.value);
        }
    }

    // Scheduled ticks, in voxel order: each voxel's, and the world tick
    // it's due at.
    let mut scheduled: Vec<(usize, u64)> = chunk.scheduled().collect();
    scheduled.sort_unstable();
    write_varint(&mut payload, scheduled.len() as u64);
    for (index, due) in scheduled {
        write_varint(&mut payload, index as u64);
        write_varint(&mut payload, due);
    }
    // Tree pieces use the existing named entity records. Older saves
    // have none, so their player builds are never mistaken for trees.
    write_varint(
        &mut payload,
        (chunk.entities().len() + chunk.trees.len()) as u64,
    );
    for piece in &chunk.trees {
        write_text(&mut payload, "tree");
        write_value(&mut payload, &save_tree(piece));
    }
    for entity in chunk.entities() {
        write_text(&mut payload, &entity.kind);
        write_value(&mut payload, &entity.data);
    }
    // Damaged blocks, in voxel order.
    let mut damaged: Vec<(usize, Damage)> = chunk.damaged().collect();
    damaged.sort_unstable();
    write_varint(&mut payload, damaged.len() as u64);
    for (index, [low, high]) in damaged {
        write_varint(&mut payload, index as u64);
        write_varint(&mut payload, low.into());
        write_varint(&mut payload, high.into());
    }

    let mut blob = vec![CHUNK_FORMAT];
    blob.extend(miniz_oxide::deflate::compress_to_vec_zlib(
        &payload,
        COMPRESSION_LEVEL,
    ));
    blob
}

/// Whether `blob` is a chunk in a newer format than this build reads.
pub fn is_newer(blob: &[u8]) -> bool {
    blob.first().is_some_and(|&format| format > CHUNK_FORMAT)
}

/// Decodes a chunk saved by [`encode`], and the world's time it was
/// simulated until.
pub fn decode(blob: &[u8], names: &StateNames) -> Result<(Chunk, u64), String> {
    let (&format, compressed) = blob.split_first().ok_or("empty chunk")?;
    if format != CHUNK_FORMAT {
        return Err(format!(
            "chunk format {format} isn't one this build reads (it reads {CHUNK_FORMAT})"
        ));
    }
    let payload = miniz_oxide::inflate::decompress_to_vec_zlib(compressed)
        .map_err(|error| format!("chunk doesn't decompress: {error:?}"))?;
    let mut reader = Reader::new(&payload);
    let ticks = reader.varint()?;

    // Each voxel's state, and the halves of each voxel of two.
    let palette_len = reader.length(3 * CHUNK_VOLUME)?;
    if palette_len == 0 {
        return Err("the chunk's palette is empty".into());
    }
    let mut palette = Vec::with_capacity(palette_len);
    for _ in 0..palette_len {
        let len = reader.length(1024)?;
        let name =
            std::str::from_utf8(reader.bytes(len)?).map_err(|_| "a block name isn't UTF-8")?;
        palette.push(names.state(name));
    }
    let bits = bits_for(palette_len);
    let packed = reader.bytes(packed_len(bits))?;
    let mut voxels = Vec::with_capacity(CHUNK_VOLUME);
    for index in unpack(packed, bits) {
        voxels.push(
            *palette
                .get(index as usize)
                .ok_or("a voxel is off the palette")?,
        );
    }
    let mut chunk = Chunk::from_voxels(voxels).expect("unpack yields a chunk's worth");
    // Two halves, each still a half on its side, share their voxel; of two
    // that don't fit together any more (a mod changed one), or one that's
    // gone, what's left of them stays.
    // Where one that was the high half is the whole block now.
    let mut only_high = HashSet::new();
    let halves = reader.length(CHUNK_VOLUME)?;
    for _ in 0..halves {
        let index = reader.length(CHUNK_VOLUME - 1)?;
        let mut part = || -> Result<BlockState, String> {
            let entry = reader.length(palette_len - 1)?;
            Ok(palette[entry])
        };
        let (low, high) = (part()?, part()?);
        let pos = Chunk::position_of(index);
        match names.combined(low, high) {
            Some(state) => chunk.set_halves_at(pos, state, [low, high]),
            None if low.is_air() => {
                only_high.insert(pos);
                chunk.set_at(pos, high);
            }
            None => chunk.set_at(pos, low),
        }
    }
    // A voxel can't be `combined` without its halves.
    if palette.iter().any(|&state| names.is_combined(state)) {
        for index in 0..CHUNK_VOLUME {
            let pos = Chunk::position_of(index);
            if names.is_combined(chunk.at(pos)) && chunk.halves_at(pos).is_none() {
                chunk.set_at(pos, BlockState::AIR);
            }
        }
    }

    let fluid_count = reader.length(CHUNK_VOLUME)?;
    let mut fluids = vec![None];
    for _ in 0..fluid_count {
        let name = read_text(&mut reader)?;
        // A fluid that's gone, or isn't one any more, is gone from the
        // voxels it was in.
        let kind = names.state(&name);
        fluids.push(names.is_fluid(kind).then_some(kind));
    }
    let bits = bits_for(fluids.len());
    let entries: Vec<u32> = unpack(reader.bytes(packed_len(bits))?, bits).collect();
    let mut amounts: Vec<Option<VoxelFluid>> = Vec::with_capacity(CHUNK_VOLUME);
    for &entry in &entries {
        let kind = *fluids
            .get(entry as usize)
            .ok_or("a voxel's fluid is off the palette")?;
        amounts.push(kind.map(VoxelFluid::full));
    }
    let partial = reader.length(CHUNK_VOLUME)?;
    for _ in 0..partial {
        let index = reader.length(CHUNK_VOLUME - 1)?;
        let amount = reader.length(FULL_FLUID as usize - 1)?;
        if amount == 0 {
            return Err("a voxel has no fluid in it".into());
        }
        if entries[index] == 0 {
            return Err("a voxel without fluid has an amount of it".into());
        }
        // Nothing to set for a fluid that's gone.
        if let Some(fluid) = &mut amounts[index] {
            fluid.amount = amount as u16;
        }
    }
    // A block that's a fluid now (a mod gave it `fluid`) becomes air
    // holding a full voxel of it, unless the voxel has a fluid already.
    if palette.iter().any(|&state| names.is_fluid(state)) {
        for (index, fluid) in amounts.iter_mut().enumerate() {
            let pos = Chunk::position_of(index);
            let state = chunk.at(pos);
            if names.is_fluid(state) {
                chunk.set_at(pos, BlockState::AIR);
                fluid.get_or_insert(VoxelFluid::full(state));
            }
        }
    }
    for (index, fluid) in amounts.into_iter().enumerate() {
        let Some(fluid) = fluid else {
            continue;
        };
        // No more than its block leaves room for now: a mod may have
        // given it less since it was saved.
        let pos = Chunk::position_of(index);
        let room = names.fluid_room(chunk.at(pos));
        let fluid = VoxelFluid::of(fluid.kind, fluid.amount.min(room));
        chunk.start_fluid_at(pos, fluid, room);
    }
    chunk.redraw_fluid_lying_on_itself(|block| names.fluid_room(block));

    let entities = reader.length(CHUNK_VOLUME)?;
    for _ in 0..entities {
        let index = reader.length(CHUNK_VOLUME - 1)?;
        let kind = read_text(&mut reader)?;
        let count = reader.length(usize::MAX)?;
        let mut data = BlockEntityData {
            kind,
            parts: default(),
        };
        for _ in 0..count {
            let key = read_text(&mut reader)?;
            let version = reader.length(u32::MAX as usize)? as u32;
            let value = read_value(&mut reader)?;
            data.parts.insert(key, SavedPart { version, value });
        }
        let pos = Chunk::position_of(index);
        // Kept only while its voxel is still the block that had it: a
        // block that's gone has become air.
        if !names.has_block(&data.kind) {
            warn!("dropped a `{}` block entity: no mod defines it", data.kind);
        } else if names.block_id(chunk.at(pos)) != data.kind {
            warn!(
                "dropped a `{}` block entity: its voxel is another block",
                data.kind
            );
        } else {
            chunk.set_block_entity_at(pos, data);
        }
    }

    let scheduled = reader.length(CHUNK_VOLUME)?;
    for _ in 0..scheduled {
        let index = reader.length(CHUNK_VOLUME - 1)?;
        let due = reader.varint()?;
        chunk.set_scheduled_at(Chunk::position_of(index), due);
    }
    let entities = reader.length(MAX_ENTITIES)?;
    for _ in 0..entities {
        let kind = read_text(&mut reader)?;
        let data = read_value(&mut reader)?;
        if kind == "tree" {
            if let Some(piece) = load_tree(data, &chunk) {
                chunk.trees.push(piece);
            }
        } else {
            chunk.push_entity(SavedEntity { kind, data });
        }
    }
    let damaged = reader.length(CHUNK_VOLUME)?;
    for _ in 0..damaged {
        let index = reader.length(CHUNK_VOLUME - 1)?;
        let mut share = || {
            reader
                .length(FULL_DAMAGE as usize - 1)
                .map(|share| share as u16)
        };
        let [low, high] = [share()?, share()?];
        let pos = Chunk::position_of(index);
        // A block that's gone has become air, and a half that's gone
        // takes its damage with it.
        let damage = match chunk.halves_at(pos) {
            Some(_) => [low, high],
            None if only_high.contains(&pos) => [high, 0],
            None => [low, 0],
        };
        if !chunk.at(pos).is_air() {
            chunk.set_damage_at(pos, damage);
        }
    }
    if !reader.is_done() {
        return Err("chunk has trailing bytes".into());
    }
    Ok((chunk, ticks))
}

fn save_tree(piece: &TreePiece) -> Value {
    let Stem {
        feature,
        root,
        height,
        hold,
        reach,
        grown_at,
    } = &piece.stem;
    let mut fields = vec![
        Value::Text(feature.clone()),
        Value::Int(root.x.into()),
        Value::Int(root.y.into()),
        Value::Int(root.z.into()),
        Value::Int((*height).into()),
        Value::List(piece.parts.iter().map(|&i| Value::Int(i.into())).collect()),
    ];
    if let Some(tick) = grown_at {
        fields.push(Value::Int(tick.cast_signed()));
    }
    if piece.stem.is_shaped() {
        let logs = piece.logs.iter().map(|&i| Value::Int(i.into()));
        let limbs = [*hold, *reach].map(|n| Value::Int(n.into()));
        fields.push(Value::List(limbs.into_iter().chain(logs).collect()));
    }
    Value::List(fields)
}

fn load_tree(data: Value, chunk: &Chunk) -> Option<TreePiece> {
    use Value::{Int, List, Text};
    let List(fields) = data else { return None };
    let [
        Text(id),
        Int(x),
        Int(y),
        Int(z),
        Int(height),
        List(indices),
        rest @ ..,
    ] = fields.as_slice()
    else {
        return None;
    };
    let (grown_at, shape) = match rest {
        [] => (None, None),
        [Int(tick)] => (Some(tick.cast_unsigned()), None),
        [List(shape)] => (None, Some(shape)),
        [Int(tick), List(shape)] => (Some(tick.cast_unsigned()), Some(shape)),
        _ => return None,
    };
    let (hold, reach, logs) = match shape.map(Vec::as_slice) {
        None => (0, 0, &[][..]),
        Some([Int(hold), Int(reach), logs @ ..]) if *hold > 0 => (
            u8::try_from(*hold).ok()?,
            u8::try_from(*reach)
                .ok()
                .filter(|&reach| i32::from(reach) <= defaria_core::content::MAX_TREE_REACH)?,
            logs,
        ),
        Some(_) => return None,
    };
    let root = IVec3::new(
        (*x).try_into().ok()?,
        (*y).try_into().ok()?,
        (*z).try_into().ok()?,
    );
    let height = i32::try_from(*height).ok()?;
    let margin = 2 * defaria_core::content::MAX_TRUNK;
    if !(1..=defaria_core::content::MAX_TRUNK).contains(&height)
        || root.min_element() < i32::MIN + margin
        || root.max_element() > i32::MAX - margin
    {
        return None;
    }
    let mut parts = std::collections::BTreeSet::new();
    for index in indices {
        let Int(i) = index else { return None };
        let i = usize::try_from(*i).ok()?;
        if i >= CHUNK_VOLUME {
            return None;
        }
        if !chunk.get_index(i).is_air() {
            parts.insert(i as u16);
        }
    }
    let mut standing = std::collections::BTreeSet::new();
    for index in logs {
        let Int(i) = index else { return None };
        let i = u16::try_from(*i).ok()?;
        if usize::from(i) >= CHUNK_VOLUME {
            return None;
        }
        // Only of what's still part of it.
        if parts.contains(&i) {
            standing.insert(i);
        }
    }
    (!parts.is_empty()).then(|| TreePiece {
        stem: Stem {
            feature: id.clone(),
            grown_at,
            root,
            height,
            hold,
            reach,
        },
        parts,
        logs: standing,
    })
}

/// Bits per voxel for a palette of `len` entries: 0 for one entry.
fn bits_for(len: usize) -> u32 {
    usize::BITS - (len.max(1) - 1).leading_zeros()
}

fn packed_len(bits: u32) -> usize {
    (CHUNK_VOLUME * bits as usize).div_ceil(8)
}

/// Appends `values`, `bits` each, least significant bit first.
fn pack(out: &mut Vec<u8>, values: &[u32], bits: u32) {
    if bits == 0 {
        return;
    }
    let start = out.len();
    out.resize(start + packed_len(bits), 0);
    let packed = &mut out[start..];
    let mut bit = 0usize;
    for &value in values {
        for b in 0..bits {
            if value & (1 << b) != 0 {
                packed[bit / 8] |= 1 << (bit % 8);
            }
            bit += 1;
        }
    }
}

fn unpack(packed: &[u8], bits: u32) -> impl Iterator<Item = u32> + '_ {
    (0..CHUNK_VOLUME).map(move |i| {
        let mut value = 0;
        for b in 0..bits as usize {
            let bit = i * bits as usize + b;
            value |= (((packed[bit / 8] >> (bit % 8)) & 1) as u32) << b;
        }
        value
    })
}

/// LEB128: seven bits a byte, lowest first, the top bit set on all but the
/// last.
pub fn write_varint(out: &mut Vec<u8>, mut value: u64) {
    loop {
        let byte = (value & 0x7F) as u8;
        value >>= 7;
        if value == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

/// Reads what the `write_*` functions wrote, failing on anything truncated
/// or out of range instead of panicking.
pub struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }

    pub fn is_done(&self) -> bool {
        self.at == self.data.len()
    }

    pub fn bytes(&mut self, len: usize) -> Result<&'a [u8], String> {
        let end = self
            .at
            .checked_add(len)
            .filter(|&end| end <= self.data.len());
        let end = end.ok_or("data ends early")?;
        let bytes = &self.data[self.at..end];
        self.at = end;
        Ok(bytes)
    }

    pub fn varint(&mut self) -> Result<u64, String> {
        let mut value = 0u64;
        for shift in (0..64).step_by(7) {
            let byte = self.bytes(1)?[0];
            value |= ((byte & 0x7F) as u64) << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err("a number is too long".into())
    }

    /// A varint no larger than `max`.
    pub fn length(&mut self, max: usize) -> Result<usize, String> {
        let value = self.varint()?;
        if value > max as u64 {
            return Err(format!("{value} is out of range (at most {max})"));
        }
        Ok(value as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The chunk alone.
    fn decode_chunk(blob: &[u8], names: &StateNames) -> Result<Chunk, String> {
        decode(blob, names).map(|(chunk, _)| chunk)
    }
    use defaria_core::{
        content::{block, fixture, grass},
        world::VoxelBlock,
    };

    fn names() -> StateNames {
        StateNames::new(fixture())
    }

    #[test]
    fn terrain_and_replanted_trees_keep_distinct_owners_on_reload() {
        let mut chunk = Chunk::default();
        let pos = IVec3::ONE;
        chunk.set_at(pos, block("leaves"));
        for grown_at in [None, Some(0), Some(42)] {
            let stem = Stem {
                hold: 0,
                reach: 0,
                feature: "fixture:oak".into(),
                root: IVec3::ZERO,
                height: 6,
                grown_at,
            };
            chunk.mark_tree(pos, &stem);
            let saved = save_tree(&chunk.trees[0]);
            let Value::List(fields) = &saved else {
                unreachable!()
            };
            assert_eq!(fields.len(), if grown_at.is_some() { 7 } else { 6 });
            assert_eq!(load_tree(saved, &chunk).unwrap().stem, stem);
            assert_eq!(chunk.trees.len(), 1);
        }
    }

    /// A shaped tree is saved with which of its parts are logs. One with a
    /// trunk is written as it always was.
    #[test]
    fn a_shaped_tree_is_saved_with_its_logs() {
        for grown_at in [None, Some(7)] {
            let stem = Stem {
                feature: "fixture:bent".into(),
                root: IVec3::new(3, 2, 3),
                height: 4,
                hold: 3,
                reach: 1,
                grown_at,
            };
            let mut chunk = Chunk::default();
            let (log, branch, leaf) = (stem.root, IVec3::new(4, 5, 3), IVec3::new(5, 5, 3));
            for pos in [log, branch] {
                chunk.set_at(pos, block("log"));
                chunk.mark_log(pos, &stem);
            }
            chunk.set_at(leaf, block("leaves"));
            chunk.mark_tree(leaf, &stem);
            let names = names();
            let (read, _) = decode(&encode(&chunk, 5, &names), &names).unwrap();
            assert_eq!(read.trees, chunk.trees);
            let parts: Vec<bool> = [log, branch, leaf]
                .map(|pos| read.tree_parts_at(pos).next().unwrap().1)
                .into();
            assert_eq!(parts, [true, true, false]);

            let mut trunk = Chunk::default();
            trunk.set_at(log, block("log"));
            trunk.mark_log(
                log,
                &Stem {
                    hold: 0,
                    reach: 0,
                    ..stem
                },
            );
            let Value::List(fields) = save_tree(&trunk.trees[0]) else {
                unreachable!()
            };
            assert_eq!(fields.len(), 6 + usize::from(grown_at.is_some()));
        }
    }

    /// What a shaped tree adds to its record is read only if it's whole. A
    /// log that's gone since is left out.
    #[test]
    fn a_shaped_trees_broken_record_is_left_out() {
        use Value::{Int, List};
        let stem = Stem {
            feature: "fixture:bent".into(),
            root: IVec3::new(3, 2, 3),
            height: 4,
            hold: 3,
            reach: 1,
            grown_at: None,
        };
        let mut chunk = Chunk::default();
        chunk.set_at(stem.root, block("log"));
        chunk.mark_log(stem.root, &stem);
        let List(fields) = save_tree(&chunk.trees[0]) else {
            unreachable!()
        };
        let log = i64::from(*chunk.trees[0].logs.first().unwrap());
        let read = |shape: Vec<Value>| {
            let mut fields = fields.clone();
            *fields.last_mut().unwrap() = List(shape);
            load_tree(List(fields), &chunk)
        };
        let whole = read(vec![Int(3), Int(1), Int(log)]).unwrap();
        assert_eq!(whole, chunk.trees[0]);
        let gone = read(vec![Int(3), Int(1), Int(log), Int(log + 1)]).unwrap();
        assert_eq!(gone, chunk.trees[0]);
        let reach = i64::from(defaria_core::content::MAX_TREE_REACH);
        for broken in [
            vec![],
            vec![Int(3)],
            vec![Int(0), Int(1), Int(log)],
            vec![Int(256), Int(1), Int(log)],
            vec![Int(3), Int(-1), Int(log)],
            vec![Int(3), Int(reach + 1), Int(log)],
            vec![Int(3), Int(1), Int(-1)],
            vec![Int(3), Int(1), Int(CHUNK_VOLUME as i64)],
            vec![Int(3), Int(1), Value::Text("log".into())],
        ] {
            assert!(read(broken.clone()).is_none(), "{broken:?}");
        }
    }

    #[test]
    fn chunks_round_trip() {
        let names = names();
        let mut busy = Chunk::default();
        // Every state there is, so the palette needs several bits.
        let states = fixture().states.len();
        for (i, pos) in (0..CHUNK_VOLUME).map(Chunk::position_of).enumerate() {
            // A fluid in the voxel's fluid, in air. Two halves' state goes
            // only with its halves.
            let state = BlockState((i * 7 % states) as u16);
            if !fixture().is_combined(state) {
                busy.put(pos, state);
            }
        }
        let mut sparse = Chunk::default();
        sparse.set(3, 4, 5, block("lamp"));
        // Scheduled ticks, one far off.
        sparse.set_scheduled_at(IVec3::new(3, 4, 5), 1234);
        sparse.set_scheduled_at(IVec3::new(15, 15, 15), 1 << 40);
        // Entities saved with it.
        for n in 0..2 {
            sparse.push_entity(SavedEntity {
                kind: "item".into(),
                data: defaria_core::block_entity::Value::List(vec![
                    defaria_core::block_entity::Value::Int(n),
                    defaria_core::block_entity::Value::Float(0.5),
                ]),
            });
        }
        // Damaged blocks, one of them two halves.
        let mut damaged = Chunk::filled(block("stone"));
        damaged.set_damage_at(IVec3::ZERO, [1, 0]);
        damaged.set_damage_at(IVec3::new(15, 3, 9), [u16::MAX - 1, 0]);
        let half = |half| {
            let id = "fixture:slab(fixture:stone)";
            fixture().block_state(id, &[("half", half)]).unwrap()
        };
        let both = fixture().combine(half("bottom"), half("top")).unwrap();
        let VoxelBlock::Halves(halves) = both else {
            panic!("not two halves");
        };
        let at = IVec3::new(4, 4, 4);
        damaged.set_halves_at(at, fixture().voxel_state(both).unwrap(), halves);
        damaged.set_damage_at(at, [300, 40_000]);
        let decoded = decode_chunk(&encode(&damaged, 0, &names), &names).unwrap();
        assert_eq!(decoded.damage_at(at), [300, 40_000]);
        // Water, some of it not full, and some of it in slabs; lava.
        let mut pond = Chunk::default();
        let water = |amount| VoxelFluid::of(block("water"), amount);
        for x in 0..16 {
            pond.fill_fluid_at(IVec3::new(x, 0, 0), block("water"));
        }
        pond.set_fluid_at(IVec3::new(2, 0, 0), water(1), FULL_FLUID);
        pond.set_fluid_at(IVec3::new(9, 0, 0), water(FULL_FLUID - 1), FULL_FLUID);
        pond.set(4, 0, 0, block("slab(stone)"));
        pond.start_fluid_at(IVec3::new(4, 0, 0), water(FULL_FLUID / 2), FULL_FLUID / 2);
        pond.fill_fluid_at(IVec3::new(0, 5, 0), block("lava"));
        // A chunk that once had fluid, and has none now.
        let mut drained = Chunk::default();
        drained.fill_fluid_at(IVec3::ONE, block("water"));
        drained.set_fluid_at(IVec3::ONE, None, FULL_FLUID);
        let decoded = decode_chunk(&encode(&drained, 0, &names), &names).unwrap();
        assert_eq!(decoded.fluids().count(), 0);
        assert_eq!(
            decoded.fluid_layer().heap_bytes(),
            0,
            "saved without the layer"
        );
        for chunk in [
            busy,
            sparse,
            damaged,
            pond,
            Chunk::default(),
            Chunk::filled(block("stone")),
        ] {
            assert_eq!(
                decode_chunk(&encode(&chunk, 0, &names), &names).unwrap(),
                chunk
            );
        }
    }

    /// A chunk loaded from a save draws a sliver lying on a full voxel of
    /// its fluid at no height, as it was drawn when saved, and one lying on
    /// less of it at least a step high.
    #[test]
    fn slivers_load_drawn_as_they_lie() {
        let names = names();
        let water = block("water");
        let mut chunk = Chunk::default();
        chunk.fill_fluid_at(IVec3::new(3, 3, 3), water);
        chunk.start_fluid_at(IVec3::new(3, 4, 3), VoxelFluid::of(water, 30), FULL_FLUID);
        chunk.start_fluid_at(IVec3::new(6, 3, 6), VoxelFluid::of(water, 900), FULL_FLUID);
        chunk.start_fluid_at(IVec3::new(6, 4, 6), VoxelFluid::of(water, 30), FULL_FLUID);
        let decoded = decode_chunk(&encode(&chunk, 0, &names), &names).unwrap();
        assert_eq!(decoded.fluid_step_at(IVec3::new(3, 4, 3)), 0, "on water");
        assert_eq!(decoded.fluid_step_at(IVec3::new(6, 4, 6)), 1, "on 900");
    }

    /// A voxel of two halves is saved as the engine's state for their
    /// axis, with its halves by name, and comes back as the same two; a
    /// half that's gone leaves the other, and two that don't fit together
    /// any more leave the first.
    #[test]
    fn double_slabs_are_saved_as_their_halves() {
        let content = fixture();
        let slab = |id: &str, values: &[(&str, &str)]| content.block_state(id, values).unwrap();
        let bottom = slab(
            "fixture:slab(fixture:stone)",
            &[("half", "bottom"), ("rock", "fixture:granite")],
        );
        let top = slab(
            "fixture:slab(fixture:planks)",
            &[("half", "top"), ("wood", "fixture:birch")],
        );
        let both = content.combine(bottom, top).unwrap();
        let state = content.voxel_state(both).unwrap();
        let VoxelBlock::Halves(halves) = both else {
            unreachable!()
        };
        let names = names();
        assert_eq!(names.name(state), "combined[axis=y]");
        let mut chunk = Chunk::default();
        chunk.set_halves_at(IVec3::new(1, 2, 3), state, halves);
        chunk.set_damage_at(IVec3::new(1, 2, 3), [500, 700]);
        chunk.set(2, 2, 3, bottom);
        chunk.set(3, 2, 3, top);
        // Halves whose block isn't anywhere else in the chunk still name
        // theirs.
        chunk.set_halves_at(
            IVec3::new(4, 2, 3),
            state,
            [
                slab("fixture:slab(fixture:thatch)", &[("half", "bottom")]),
                top,
            ],
        );
        let saved = encode(&chunk, 0, &names);
        assert_eq!(decode_chunk(&saved, &names).unwrap(), chunk);

        // Loaded by content without the planks slab, or where the stone
        // slab's halves have swapped round, each voxel keeps what it can.
        let mut changed = content.clone();
        let planks = content.state(top).block;
        changed.blocks[planks].id = "fixture:gone".into();
        let without = StateNames::new(&changed);
        let loaded = decode_chunk(&saved, &without).unwrap();
        assert_eq!(
            loaded.block_at(IVec3::new(1, 2, 3)),
            VoxelBlock::One(bottom)
        );
        assert_eq!(loaded.damage_at(IVec3::new(1, 2, 3)), [500, 0]);
        assert_eq!(loaded.at(IVec3::new(3, 2, 3)), BlockState::AIR);
        // Without the stone slab, the low half, the planks top stays.
        let mut changed = content.clone();
        changed.blocks[content.state(bottom).block].id = "fixture:gone".into();
        let loaded = decode_chunk(&saved, &StateNames::new(&changed)).unwrap();
        assert_eq!(loaded.block_at(IVec3::new(1, 2, 3)), VoxelBlock::One(top));
        // Its own damage, not the one that's gone's.
        assert_eq!(loaded.damage_at(IVec3::new(1, 2, 3)), [700, 0]);
        let mut swapped = content.clone();
        for state in &mut swapped.states {
            if state.half == Some(Direction::Down) {
                state.half = Some(Direction::Up);
            }
        }
        let loaded = decode_chunk(&saved, &StateNames::new(&swapped)).unwrap();
        assert_eq!(
            loaded.block_at(IVec3::new(1, 2, 3)),
            VoxelBlock::One(bottom)
        );
        // The engine's block isn't a name of its own.
        assert_eq!(
            names.state(defaria_core::content::COMBINED),
            BlockState::AIR
        );
        // A voxel of the engine's state with no halves listed is air.
        let mut payload = Vec::new();
        // Simulated until tick 0.
        write_varint(&mut payload, 0);
        write_varint(&mut payload, 1);
        write_text(&mut payload, "combined[axis=y]");
        for _ in 0..7 {
            // No halves, no fluid (and so no fluid bits), no partial
            // amounts, no block entities, no scheduled ticks, no entities,
            // no damage.
            write_varint(&mut payload, 0);
        }
        let mut blob = vec![CHUNK_FORMAT];
        blob.extend(miniz_oxide::deflate::compress_to_vec_zlib(&payload, 6));
        assert_eq!(decode_chunk(&blob, &names).unwrap(), Chunk::default());
    }

    /// A chunk of one block costs a few bytes, and terrain-like chunks
    /// compress to a small fraction of their 8 KiB in memory.
    #[test]
    fn chunks_are_small() {
        let names = names();
        for chunk in [Chunk::default(), Chunk::filled(block("stone"))] {
            let blob = encode(&chunk, 0, &names);
            assert!(
                blob.len() < 64,
                "{} bytes for a one-block chunk",
                blob.len()
            );
        }

        let mut ground = Chunk::default();
        for pos in (0..CHUNK_VOLUME).map(Chunk::position_of) {
            let height = 6 + (pos.x + pos.z) % 3;
            let state = match pos.y {
                y if y < height - 3 => block("stone"),
                y if y < height - 1 => block("soil"),
                y if y < height => grass(),
                _ => BlockState::AIR,
            };
            ground.set_at(pos, state);
        }
        let blob = encode(&ground, 0, &names);
        assert!(blob.len() < 400, "{} bytes for a ground chunk", blob.len());
    }

    /// States are saved by name, so they survive their index changing.
    #[test]
    fn states_are_saved_by_name() {
        let names = names();
        assert_eq!(names.name(BlockState::AIR), "air");
        assert_eq!(
            names.name(block("soil")),
            "fixture:soil[soil=fixture:dirt,turf=none]"
        );
        assert_eq!(
            names.name(block("stone")),
            "fixture:stone[ore=none,rock=fixture:stone]"
        );
        for i in 0..fixture().states.len() {
            let state = BlockState(i as u16);
            assert_eq!(names.state(names.name(state)), state);
        }
        let log = fixture().block("fixture:log").unwrap();
        let x = log.state(&[("axis", "x")]).unwrap();
        assert_eq!(names.name(x), "fixture:log[axis=x,wood=fixture:oak]");
        // Gone, and changed.
        assert_eq!(names.state("othermod:thing"), BlockState::AIR);
        assert_eq!(
            names.state("fixture:log[axis=sideways]"),
            log.default_state()
        );
    }

    #[test]
    fn bad_chunks_are_errors_not_panics() {
        let names = names();
        let mut lamp = Chunk::default();
        lamp.set(1, 1, 1, block("lamp"));
        let good = encode(&lamp, 0, &names);
        assert!(decode_chunk(&[], &names).is_err());
        assert!(decode_chunk(&[CHUNK_FORMAT + 1], &names).is_err());
        assert!(is_newer(&[CHUNK_FORMAT + 1]));
        assert!(!is_newer(&good));
        assert!(decode_chunk(&good[..good.len() - 2], &names).is_err());
        // Valid zlib around a truncated payload.
        let mut payload = Vec::new();
        write_varint(&mut payload, 3);
        let mut blob = vec![CHUNK_FORMAT];
        blob.extend(miniz_oxide::deflate::compress_to_vec_zlib(&payload, 6));
        assert!(decode_chunk(&blob, &names).is_err());
    }

    /// A fluid amount out of range, for a voxel without fluid, or off the
    /// end, is an error; a fluid that's gone is dropped, and one over the
    /// room its block leaves now is cut down to it.
    #[test]
    fn bad_fluid_amounts_are_errors() {
        let names = names();
        let in_block = |block: &str, fluid: &str, at: usize, amounts: &[(u64, u64)]| {
            let mut payload = Vec::new();
            // Simulated until tick 0.
            write_varint(&mut payload, 0);
            write_varint(&mut payload, 1);
            write_text(&mut payload, block);
            // No voxels of two halves.
            write_varint(&mut payload, 0);
            // One fluid, at voxel `at` (a bit a voxel).
            write_varint(&mut payload, 1);
            write_text(&mut payload, fluid);
            let mut bits = vec![0; CHUNK_VOLUME];
            bits[at] = 1;
            pack(&mut payload, &bits, 1);
            write_varint(&mut payload, amounts.len() as u64);
            for &(index, amount) in amounts {
                write_varint(&mut payload, index);
                write_varint(&mut payload, amount);
            }
            // No block entities, no scheduled ticks, no entities, nor damage.
            write_varint(&mut payload, 0);
            write_varint(&mut payload, 0);
            write_varint(&mut payload, 0);
            write_varint(&mut payload, 0);
            let mut blob = vec![CHUNK_FORMAT];
            blob.extend(miniz_oxide::deflate::compress_to_vec_zlib(&payload, 6));
            decode_chunk(&blob, &names)
        };
        let chunk = |fluid: &str, at: usize, amounts: &[(u64, u64)]| {
            in_block(names.name(BlockState::AIR), fluid, at, amounts)
        };
        let water = |amounts: &[(u64, u64)]| chunk("fixture:water", 5, amounts);
        let ok = water(&[(5, 300)]).unwrap();
        let at = Chunk::position_of(5);
        assert_eq!(ok.fluid_at(at), VoxelFluid::of(block("water"), 300));
        assert_eq!(water(&[]).unwrap().fluid_amount_at(at), FULL_FLUID);
        assert!(water(&[(5, 0)]).is_err(), "no fluid");
        assert!(water(&[(5, FULL_FLUID as u64)]).is_err(), "full isn't kept");
        assert!(water(&[(6, 300)]).is_err(), "no fluid there");
        assert!(water(&[(CHUNK_VOLUME as u64, 1)]).is_err(), "off the end");
        let gone = chunk("gone:goo", 5, &[(5, 300)]).unwrap();
        assert_eq!(gone.fluids().count(), 0, "a fluid that's gone");
        let stone = chunk("fixture:stone", 5, &[]).unwrap();
        assert_eq!(stone.fluids().count(), 0, "not a fluid");
        let slab = names.name(block("slab(stone)"));
        let capped = in_block(slab, "fixture:water", 5, &[]).unwrap();
        assert_eq!(capped.fluid_amount_at(at), FULL_FLUID / 2, "a slab's half");
        let solid = in_block("fixture:stone", "fixture:water", 5, &[]).unwrap();
        assert_eq!(solid.fluids().count(), 0, "no room in stone");
        // A block that's a fluid now is air with it in.
        let lava = in_block("fixture:lava", "fixture:water", 5, &[]).unwrap();
        let other = Chunk::position_of(6);
        assert_eq!(lava.at(other), BlockState::AIR);
        assert_eq!(lava.fluid_at(other), Some(VoxelFluid::full(block("lava"))));
        assert_eq!(lava.fluid_at(at), Some(VoxelFluid::full(block("water"))));
    }

    #[test]
    fn varints_round_trip() {
        let mut out = Vec::new();
        let values = [0, 1, 127, 128, 300, u32::MAX as u64, u64::MAX];
        for v in values {
            write_varint(&mut out, v);
        }
        let mut reader = Reader::new(&out);
        for v in values {
            assert_eq!(reader.varint().unwrap(), v);
        }
        assert!(reader.is_done());
        assert_eq!(bits_for(1), 0);
        assert_eq!(bits_for(2), 1);
        assert_eq!(bits_for(5), 3);
        assert_eq!(bits_for(256), 8);
        assert_eq!(bits_for(257), 9);
    }
}
