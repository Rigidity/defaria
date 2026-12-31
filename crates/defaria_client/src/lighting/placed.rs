//! Color correction for placed lights. The server's block levels are
//! still authoritative for gameplay, sky and ordinary primaries. But
//! subtracting distance separately from a weaker channel loses the tint.
//! Carry that channel along the same paths at the peak's strength here.
//!
//! For source levels c <= p and cost d, B(c-d) <= B(c)*B(p-d)/B(p)
//! for our zero-based exponential B. So the corrected values only ever
//! add to the old ones. We need no second flood for ordinary white or primaries.
//! Only chunks reached by a mixed or extended source keep the extra three bytes per
//! voxel, regardless of how many tints overlap.

use super::{EXTRA, brightness, reach, tint};

use bevy::{
    platform::collections::{HashMap, HashSet},
    prelude::*,
    tasks::{ComputeTaskPool, ParallelSlice},
};
use defaria_core::light::Light;
use defaria_core::{
    content::Content,
    light::{DIRECTIONS, LightTable, Lit, MAX_LIGHT, opposite, part_full_dim},
    world::{CHUNK_SIZE, CHUNK_VOLUME, Chunk, ChunkArray, ChunkCoord, FLUID_STEPS, MARGIN},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Sample {
    base: Light,
    extra: Extra,
}

impl From<Light> for Sample {
    fn from(base: Light) -> Self {
        Self {
            base,
            extra: default(),
        }
    }
}

impl Sample {
    pub fn at(base: Light, colors: Option<&Colors>, pos: IVec3) -> Self {
        let extra = colors.map_or_else(Extra::default, |c| c.at(Chunk::index_of(pos)));
        Self { base, extra }
    }

    /// A thin fall borrows the light in the air beside it. Filter that
    /// sample by the fall's own depth, independent of the fluid (if any)
    /// in the neighbouring cell. Only the combined tint is available here.
    pub fn borrowed(mut self, dim: u8) -> Self {
        if dim != 0 && self.extra.air != [0; 3] {
            let levels = self.extra.air.map(|v| f32::from(v) / 17.);
            let color = tint(Vec3::from_array(levels));
            self.extra.under = faded(
                color
                    .truncate()
                    .to_array()
                    .map(|v| (v * 255.).round() as u8),
                (color.w.round() as u8).saturating_sub(dim),
            );
        }
        self
    }

    pub fn max(mut self, other: Self) -> Self {
        for c in 0..4 {
            self.base.set(c, self.base.get(c).max(other.base.get(c)));
        }
        raise(&mut self.extra.air, other.extra.air);
        raise(&mut self.extra.under, other.extra.under);
        self
    }

    pub fn levels(self, dim: u8) -> [u8; 4] {
        let mut result = std::array::from_fn(|i| self.base.get(i).saturating_sub(dim) * 17);
        let extra = if dim > 0 {
            self.extra.under
        } else {
            self.extra.air
        };
        for i in 0..3 {
            result[i + 1] = result[i + 1].max(extra[i]);
        }
        result
    }
}

type Rgb = [u8; 3];

const MAX_REACH: u8 = MAX_LIGHT + EXTRA;
// Each source sits in the middle chunk. A path loses at least one
// level per step, so it cannot walk off the corresponding grid.
const SHORT: usize = 3usize.pow(3);
const LONG: usize = 5usize.pow(3);
const _: () = assert!(MAX_LIGHT as usize <= CHUNK_SIZE && MAX_REACH as usize <= 2 * CHUNK_SIZE);

/// Supplement to the original levels, in the same fractional levels
/// already used by vertices (17 steps per level).
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
struct Extra {
    pub air: Rgb,
    pub under: Rgb,
}

/// Most chunks only catch the edge of a pool. Allocate a row of
/// CHUNK_SIZE voxels at a time, with zero denoting an untouched row.
#[derive(PartialEq, Eq)]
pub(crate) struct Colors {
    rows: [u16; CHUNK_VOLUME / CHUNK_SIZE],
    values: Vec<[Rgb; CHUNK_SIZE]>,
    under: HashMap<u16, Rgb>,
}

impl Colors {
    fn new() -> Self {
        Self {
            rows: [0; CHUNK_VOLUME / CHUNK_SIZE],
            values: Vec::new(),
            under: default(),
        }
    }

    fn put(&mut self, index: usize, color: Rgb, level: u8, dim: u8, extended: bool) {
        let faded = if extended { extended_fade } else { faded };
        let row = &mut self.rows[index / CHUNK_SIZE];
        if *row == 0 {
            self.values.push([[0; 3]; CHUNK_SIZE]);
            *row = self.values.len() as u16;
        }
        let entry = &mut self.values[*row as usize - 1][index % CHUNK_SIZE];
        raise(entry, faded(color, level));
        if dim != 0 {
            raise(
                self.under.entry(index as u16).or_default(),
                faded(color, level.saturating_sub(dim)),
            );
        }
    }

    // Each source contributes a channel-wise maximum. The fluid depth
    // (hence whether a separate underwater sample exists) belongs to the
    // destination voxel and is the same in every batch.
    fn merge(&mut self, other: Self) {
        for (row, src) in other.rows.into_iter().enumerate() {
            if src == 0 {
                continue;
            }
            let values = other.values[src as usize - 1];
            let dst = &mut self.rows[row];
            if *dst == 0 {
                self.values.push(values);
                *dst = self.values.len() as u16;
            } else {
                for (a, b) in self.values[*dst as usize - 1].iter_mut().zip(values) {
                    raise(a, b);
                }
            }
        }
        for (i, rgb) in other.under {
            raise(self.under.entry(i).or_default(), rgb);
        }
    }

    fn at(&self, index: usize) -> Extra {
        let row = self.rows[index / CHUNK_SIZE];
        if row == 0 {
            return Extra::default();
        }
        let air = self.values[row as usize - 1][index % CHUNK_SIZE];
        Extra {
            air,
            under: self.under.get(&(index as u16)).copied().unwrap_or(air),
        }
    }

    fn row(&self, row: usize) -> Option<&[Rgb; CHUNK_SIZE]> {
        let index = self.rows[row].checked_sub(1)?;
        Some(&self.values[index as usize])
    }

    fn changed(
        before: Option<&Self>,
        after: Option<&Self>,
        coord: ChunkCoord,
        margin: i32,
        dirty: &mut HashSet<ChunkCoord>,
    ) {
        let mut seen = 0u32;
        let dry =
            before.is_none_or(|c| c.under.is_empty()) && after.is_none_or(|c| c.under.is_empty());
        for row in 0..CHUNK_VOLUME / CHUNK_SIZE {
            let old = before.and_then(|c| c.row(row));
            let new = after.and_then(|c| c.row(row));
            if (dry && old == new) || (old.is_none() && new.is_none()) {
                continue;
            }
            for x in 0..CHUNK_SIZE {
                let i = row * CHUNK_SIZE + x;
                if old.map_or([0; 3], |r| r[x]) == new.map_or([0; 3], |r| r[x])
                    && (dry
                        || before.map_or_else(Extra::default, |c| c.at(i)).under
                            == after.map_or_else(Extra::default, |c| c.at(i)).under)
                {
                    continue;
                }
                let p = Chunk::position_of(i);
                let edge = p.map(|v| {
                    if v < margin {
                        0
                    } else if v >= CHUNK_SIZE as i32 - margin {
                        2
                    } else {
                        1
                    }
                });
                let bit = 1 << (edge.x + 3 * edge.y + 9 * edge.z);
                if seen & bit == 0 {
                    seen |= bit;
                    dirty.extend(ChunkCoord::within(coord.origin() + p, margin));
                }
            }
        }
    }
}

#[derive(Resource, Default)]
pub(crate) struct Tints {
    sources: HashMap<ChunkCoord, Vec<Ray>>,
    extended: HashMap<ChunkCoord, Vec<Ray>>,
    field: HashMap<ChunkCoord, Colors>,
    flood: Flood,
    table: Option<LightTable>,
}

impl Tints {
    pub fn get(&self, coord: ChunkCoord) -> Option<&Colors> {
        self.field.get(&coord)
    }

    /// An edit (including closing a path, losing a chunk or removing a
    /// source) can affect a second ring only near an extended source. A
    /// weaker channel changing needn't change any of the server's levels.
    /// `is_loaded` must match `read(coord).is_some()` without fetching
    /// every tinted chunk just to check for unloads.
    pub fn refresh<'a>(
        &mut self,
        content: &Content,
        reset: bool,
        mut changed: HashSet<ChunkCoord>,
        is_loaded: impl Fn(ChunkCoord) -> bool,
        read: impl Fn(ChunkCoord) -> Option<&'a Chunk> + Sync,
        dirty: &mut HashSet<ChunkCoord>,
    ) {
        if reset {
            *self = default();
        }
        self.field.retain(|&coord, _| {
            let loaded = is_loaded(coord);
            if !loaded {
                changed.insert(coord);
            }
            loaded
        });
        if changed.is_empty() {
            return;
        }
        let mut affected = HashSet::new();
        for &coord in &changed {
            self.sources.remove(&coord);
            // Remember the old reach even if the last source disappears.
            if self.extended.remove(&coord).is_some() {
                affected.extend(coord.around(2));
            }
            if let Some(chunk) = read(coord) {
                let (lamps, extended) = emitters(content, chunk);
                if !lamps.is_empty() {
                    self.sources.insert(coord, lamps);
                }
                if !extended.is_empty() {
                    self.extended.insert(coord, extended);
                }
            }
        }
        if self.sources.is_empty() && self.extended.is_empty() && self.field.is_empty() {
            return;
        }

        for coord in changed {
            if !self.extended.is_empty() && coord.around(2).any(|c| self.extended.contains_key(&c))
            {
                affected.extend(coord.around(2));
            } else if coord
                .around(1)
                .any(|c| self.sources.contains_key(&c) || self.field.contains_key(&c))
            {
                affected.extend(coord.around(1));
            }
        }
        let table = self.table.get_or_insert_with(|| LightTable::new(content));
        let mut next = HashMap::new();
        self.flood
            .refresh::<SHORT>(&self.sources, &affected, table, content, &read, &mut next);
        self.flood
            .refresh::<LONG>(&self.extended, &affected, table, content, &read, &mut next);
        for coord in affected {
            let before = self.field.remove(&coord);
            let after = next.remove(&coord);
            if before.is_none() && after.is_none() {
                continue;
            }
            // Dry faces only sample the adjacent layer. Fluids can
            // sample out to the normal margin plus a thin fall.
            let wet = coord.around(1).any(|c| {
                read(c).is_some_and(|chunk|
                !matches!(chunk.fluid_layer(), ChunkArray::Uniform((f,_)) if f.is_air()))
            });
            Colors::changed(
                before.as_ref(),
                after.as_ref(),
                coord,
                if wet { MARGIN + 1 } else { 1 },
                dirty,
            );
            if let Some(colors) = after {
                self.field.insert(coord, colors);
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Ray {
    address: u32,
    color: Rgb,
    strength: u8,
}

fn unit(rgb: Rgb) -> Rgb {
    tint(Vec3::from_array(rgb.map(f32::from)))
        .truncate()
        .to_array()
        .map(|v| (v * 255.).round() as u8)
}

/// Light escaping a closed face directly onto an exposed film.
pub(crate) fn one_step(rgb: Rgb, extended: bool) -> Rgb {
    let peak = rgb[0].max(rgb[1]).max(rgb[2]);
    if extended && peak > 0 {
        return extended_fade(unit(rgb), reach(peak, true) - 1);
    }
    if peak <= 1 {
        return [0; 3];
    }
    faded(unit(rgb), peak - 1)
}

fn emitters(content: &Content, chunk: &Chunk) -> (Vec<Ray>, Vec<Ray>) {
    let mut long = Vec::new();
    let mut rays = Vec::new();
    if let ChunkArray::Uniform(block) = chunk.voxels()
        && let ChunkArray::Uniform((fluid, _)) = chunk.fluid_layer()
        && content.state(*block).light == [0; 3]
        && content.state(*fluid).light == [0; 3]
    {
        return (rays, long);
    }
    for (index, (block, (fluid, _))) in chunk
        .voxels()
        .iter()
        .zip(chunk.fluid_layer().iter())
        .enumerate()
    {
        for state in [block, fluid] {
            let source = content.state(*state);
            let rgb = source.light;
            let peak = rgb[0].max(rgb[1]).max(rgb[2]);
            if peak == 0 {
                continue;
            }
            if source.extended_light || rgb.iter().any(|&c| c > 0 && c < peak) {
                let (rays, center) = if source.extended_light {
                    (&mut long, LONG / 2)
                } else {
                    (&mut rays, SHORT / 2)
                };
                rays.push(Ray {
                    address: (center * CHUNK_VOLUME + index) as u32,
                    color: unit(rgb),
                    strength: reach(peak, source.extended_light),
                });
            }
        }
    }
    (rays, long)
}

/// Brightest first. Once an equal or stronger ray has carried as much
/// of a color here, no downstream filter can make this one win. A
/// weaker, more saturated ray can still win, so don't discard it just
/// because a stronger light passed through.
#[derive(Default)]
struct Flood {
    buckets: [Vec<Ray>; MAX_REACH as usize + 1],
    best: Vec<Rgb>,
}

fn raise(dest: &mut Rgb, other: Rgb) -> bool {
    let old = *dest;
    for i in 0..3 {
        dest[i] = dest[i].max(other[i]);
    }
    *dest != old
}

/// The chunks are consecutive, the source chunk in the middle.
/// One step from each local index, including strides across a chunk
/// boundary. A level-15 lamp dies before it can step out of this box.
fn strides(side: i32) -> &'static [[i32; 6]] {
    use std::sync::LazyLock;
    static SHORT_STEPS: LazyLock<Vec<[i32; 6]>> = LazyLock::new(|| build(3));
    static LONG_STEPS: LazyLock<Vec<[i32; 6]>> = LazyLock::new(|| build(5));
    fn build(side: i32) -> Vec<[i32; 6]> {
        (0..CHUNK_VOLUME)
            .map(|index| {
                DIRECTIONS.map(|delta| {
                    let (offset, local) = ChunkCoord::split(Chunk::position_of(index) + delta);
                    let c = offset.0;
                    (c.x + side * c.y + side * side * c.z) * CHUNK_VOLUME as i32
                        + Chunk::index_of(local) as i32
                        - index as i32
                })
            })
            .collect()
    }
    if side == 3 { &SHORT_STEPS } else { &LONG_STEPS }
}

fn extended_fade(color: Rgb, budget: u8) -> Rgb {
    // A budget of 14 or less loses half a level per step.
    if budget >= 2 * EXTRA {
        return faded(color, budget - EXTRA);
    }
    if budget.is_multiple_of(2) {
        return faded(color, budget / 2);
    }
    use std::sync::LazyLock;
    static HALF: LazyLock<[[u8; 256]; EXTRA as usize]> =
        LazyLock::new(|| std::array::from_fn(|i| fade_row(super::power(i as f32 + 0.5))));
    color.map(|v| HALF[budget as usize / 2][v as usize])
}

fn faded(color: Rgb, level: u8) -> Rgb {
    use std::sync::LazyLock;
    static LEVELS: LazyLock<[[u8; 256]; MAX_LIGHT as usize + 1]> =
        LazyLock::new(|| std::array::from_fn(|level| fade_row(brightness(level as u8))));
    color.map(|v| LEVELS[level as usize][v as usize])
}

fn fade_row(peak: f32) -> [u8; 256] {
    std::array::from_fn(|t| {
        let power = peak * t as f32 / 255.;
        let black = super::LEVEL_FALLOFF.powi(MAX_LIGHT as i32);
        let value = MAX_LIGHT as f32 - (power * (1. - black) + black).log(super::LEVEL_FALLOFF);
        (value * 17.).round() as u8
    })
}

impl Flood {
    // Separate floods so a short ray cannot prune a longer, dimmer one.
    fn refresh<'a, const N: usize>(
        &mut self,
        sources: &HashMap<ChunkCoord, Vec<Ray>>,
        affected: &HashSet<ChunkCoord>,
        table: &LightTable,
        content: &Content,
        read: &(impl Fn(ChunkCoord) -> Option<&'a Chunk> + Sync),
        out: &mut HashMap<ChunkCoord, Colors>,
    ) {
        if sources.is_empty() {
            return;
        }
        let side = if N == SHORT { 3 } else { 5 };
        let radius = side / 2;
        let mut groups = HashSet::new();
        for &target in affected {
            groups.extend(target.around(radius).filter(|c| sources.contains_key(c)));
        }
        let spread =
            |flood: &mut Flood, center: ChunkCoord, out: &mut HashMap<ChunkCoord, Colors>| {
                let chunks: [_; N] = std::array::from_fn(|i| {
                    let i = i as i32;
                    let coord = ChunkCoord(
                        center.0 + IVec3::new(i % side, i / side % side, i / (side * side))
                            - IVec3::splat(radius),
                    );
                    Some((coord, read(coord)?, affected.contains(&coord)))
                });
                flood.spread(&sources[&center], table, content, &chunks, out);
            };
        // Each source chunk floods independently. Keep small edits serial
        // and bound the scratch grids for a large streaming update.
        // Each grid alone takes 324 KiB for short or 1500 KiB for long rays.
        const MIN_BATCH: usize = 16;
        const MAX_BATCHES: usize = 6;
        if groups.len() >= 2 * MIN_BATCH
            && let Some(pool) = ComputeTaskPool::try_get()
            && pool.thread_num() > 1
        {
            let groups: Vec<_> = groups.into_iter().collect();
            let size = groups
                .len()
                .div_ceil(pool.thread_num().min(MAX_BATCHES))
                .max(MIN_BATCH);
            for batch in groups.par_chunk_map(pool, size, |_, batch| {
                let mut flood = Flood::default();
                let mut partial = HashMap::new();
                for &center in batch {
                    spread(&mut flood, center, &mut partial);
                }
                partial
            }) {
                for (coord, colors) in batch {
                    if let Some(existing) = out.get_mut(&coord) {
                        existing.merge(colors);
                    } else {
                        out.insert(coord, colors);
                    }
                }
            }
        } else {
            for center in groups {
                spread(self, center, out);
            }
        }
    }

    fn spread<const N: usize>(
        &mut self,
        lamps: &[Ray],
        table: &LightTable,
        content: &Content,
        chunks: &[Option<(ChunkCoord, &Chunk, bool)>; N],
        out: &mut HashMap<ChunkCoord, Colors>,
    ) {
        let offsets = strides(if N == SHORT { 3 } else { 5 });
        let mut result: [_; N] = std::array::from_fn(|i| {
            let (coord, _, write) = chunks[i]?;
            if write { out.remove(&coord) } else { None }
        });

        // Process by the level offered to neighbours, after the cost
        // of leaving. All offers to a given cell then encounter the
        // same entry filter, so they also arrive brightest first.
        let mut enter = |ray: Ray, voxel: Lit, level: u8, buckets: &mut [Vec<Ray>]| {
            let addr = ray.address as usize;
            let slot = addr / CHUNK_VOLUME;
            let index = addr % CHUNK_VOLUME;
            let Some((_, chunk, write)) = chunks[slot] else {
                return;
            };
            if write {
                let dim = if !voxel.fluid.is_air()
                    && voxel.amount < content.state(voxel.block).fluid_room
                {
                    part_full_dim(
                        content.state(voxel.fluid).light_filter,
                        chunk.fluid_step_at(Chunk::position_of(index)),
                        FLUID_STEPS,
                    )
                } else {
                    0
                };
                result[slot].get_or_insert_with(Colors::new).put(
                    index,
                    ray.color,
                    level,
                    dim,
                    N == LONG,
                );
            }
            let offer = table.offered(voxel, level, 1, 0);
            if offer > 0 {
                buckets[offer as usize].push(ray);
            }
        };
        let Some((center_coord, center, write_center)) = chunks[N / 2] else {
            return;
        };
        for &lamp in lamps {
            // A lamp outside the changed region only matters if its
            // shortest unobstructed path could reach a rewritten chunk.
            if !write_center {
                let p = Chunk::position_of(lamp.address as usize % CHUNK_VOLUME);
                let origin = center_coord.origin();
                if !chunks.iter().flatten().any(|&(coord, _, write)| {
                    if !write {
                        return false;
                    }
                    let min = coord.origin() - origin;
                    let closest = p.clamp(min, min + IVec3::splat(CHUNK_SIZE as i32 - 1));
                    (p - closest).abs().element_sum() < i32::from(lamp.strength)
                }) {
                    continue;
                }
            }
            let voxel = Lit::at(center, lamp.address as usize % CHUNK_VOLUME);
            enter(lamp, voxel, lamp.strength, &mut self.buckets);
        }
        if self.buckets.iter().any(|b| !b.is_empty()) {
            self.best.resize(N * CHUNK_VOLUME, [0; 3]);
            self.best.fill([0; 3]);
        }
        for offer in (1..if N == SHORT { MAX_LIGHT } else { MAX_REACH }).rev() {
            while let Some(ray) = self.buckets[offer as usize].pop() {
                let addr = ray.address as usize;
                let index = addr % CHUNK_VOLUME;
                let Some((_, from, _)) = chunks[addr / CHUNK_VOLUME] else {
                    continue;
                };
                let source = ray.strength != 0;
                let voxel = Lit::at(from, index);
                for (direction, delta) in offsets[index].into_iter().enumerate() {
                    let next = addr.wrapping_add_signed(delta as isize);
                    let best = &mut self.best[next];
                    if (0..3).all(|i| best[i] >= ray.color[i]) {
                        continue;
                    }
                    let Some((_, to, _)) = chunks[next / CHUNK_VOLUME] else {
                        continue;
                    };
                    if !source && table.closed(voxel, direction) {
                        continue;
                    }
                    let dest = Lit::at(to, next % CHUNK_VOLUME);
                    if table.closed(dest, opposite(direction)) {
                        continue;
                    }
                    let level = table.entering(dest, offer);
                    if level != 0 {
                        raise(best, ray.color);
                        enter(
                            Ray {
                                address: next as u32,
                                color: ray.color,
                                strength: 0,
                            },
                            dest,
                            level,
                            &mut self.buckets,
                        );
                    }
                }
            }
        }
        for (chunk, colors) in chunks.iter().zip(result) {
            if let (Some((coord, _, _)), Some(colors)) = (chunk, colors) {
                out.insert(*coord, colors);
            }
        }
    }
}

#[cfg(test)]
mod tests;
