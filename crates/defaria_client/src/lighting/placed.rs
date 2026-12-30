//! Rendering supplement to server light. Carry each source's tint at
//! peak strength, and extend bright sources including white and primaries.
//! Both corrections only add to the server levels. A filter or detour
//! spends the same path budget as on the server before the visual fade.

use super::tint;
use super::{BRIGHT, EXTRA, KNEE};
use bevy::{
    platform::collections::{HashMap, HashSet},
    prelude::*,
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
const RADIUS: i32 = (MAX_REACH as usize - 1).div_ceil(CHUNK_SIZE) as i32;
const SIDE: i32 = 2 * RADIUS + 1;
const SLOTS: usize = SIDE.pow(3) as usize;
const CENTER: usize = SLOTS / 2;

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
        let row = &mut self.rows[index / CHUNK_SIZE];
        if *row == 0 {
            self.values.push([[0; 3]; CHUNK_SIZE]);
            *row = self.values.len() as u16;
        }
        let entry = &mut self.values[*row as usize - 1][index % CHUNK_SIZE];
        raise(entry, fade(color, level, extended));
        if dim != 0 {
            raise(
                self.under.entry(index as u16).or_default(),
                fade(color, level.saturating_sub(dim), extended),
            );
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
    field: HashMap<ChunkCoord, Colors>,
    flood: Flood,
    table: Option<LightTable>,
}

impl Tints {
    pub fn get(&self, coord: ChunkCoord) -> Option<&Colors> {
        self.field.get(&coord)
    }

    /// An edit (including closing a path, losing a chunk or removing a
    /// source) can only affect chunks within RADIUS. A
    /// weaker channel changing needn't change any of the server's levels.
    pub fn refresh<'a>(
        &mut self,
        content: &Content,
        reset: bool,
        mut changed: HashSet<ChunkCoord>,
        read: impl Fn(ChunkCoord) -> Option<&'a Chunk>,
        dirty: &mut HashSet<ChunkCoord>,
    ) {
        if reset {
            *self = default();
        }
        self.field.retain(|&coord, _| {
            let loaded = read(coord).is_some();
            if !loaded {
                changed.insert(coord);
            }
            loaded
        });
        if changed.is_empty() {
            return;
        }
        for &coord in &changed {
            self.sources.remove(&coord);
            if let Some(chunk) = read(coord) {
                let lamps = emitters(content, chunk);
                if !lamps.is_empty() {
                    self.sources.insert(coord, lamps);
                }
            }
        }
        if self.sources.is_empty() && self.field.is_empty() {
            return;
        }

        // Include old fields for removal and sources for newly opened paths.
        // A second ring is only needed on an axis, never two at once.
        let nearby = |center: ChunkCoord| {
            center.around(RADIUS).filter(move |c| {
                let gap = ((c.0 - center.0).abs() - IVec3::ONE).max(IVec3::ZERO);
                gap.element_sum() * (CHUNK_SIZE as i32) < i32::from(MAX_REACH)
            })
        };
        let mut affected = HashSet::new();
        for coord in changed {
            // Newly opened paths must start at an existing lit neighbour
            // or a new emitter. A removed chunk can leave a lit neighbour.
            if self.sources.contains_key(&coord)
                || coord.around(1).any(|c| self.field.contains_key(&c))
            {
                affected.extend(nearby(coord).filter(|&c| read(c).is_some()));
            }
        }
        let mut groups = HashSet::new();
        for &target in &affected {
            groups.extend(nearby(target).filter(|c| self.sources.contains_key(c)));
        }
        let table = self.table.get_or_insert_with(|| LightTable::new(content));
        let mut next = HashMap::new();
        for center in groups {
            let chunks: [_; SLOTS] = std::array::from_fn(|i| {
                let i = i as i32;
                let coord = ChunkCoord(
                    center.0 + IVec3::new(i % SIDE, i / SIDE % SIDE, i / (SIDE * SIDE))
                        - IVec3::splat(RADIUS),
                );
                Some((coord, read(coord)?, affected.contains(&coord)))
            });
            // Different curves can cross. Prune dominated rays only within
            // the same curve, then combine their faded contributions.
            for extended in [false, true] {
                let lamps = &self.sources[&center];
                if lamps.iter().any(|l| (l.strength > MAX_LIGHT) == extended) {
                    self.flood
                        .spread(lamps, extended, table, content, &chunks, &mut next);
                }
            }
        }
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
pub(crate) fn one_step(rgb: Rgb) -> Rgb {
    let peak = rgb[0].max(rgb[1]).max(rgb[2]);
    if peak <= 1 {
        return [0; 3];
    }
    faded(unit(rgb), peak - 1)
}

fn emitters(content: &Content, chunk: &Chunk) -> Vec<Ray> {
    let mut rays = Vec::new();
    if let ChunkArray::Uniform(block) = chunk.voxels()
        && let ChunkArray::Uniform((fluid, _)) = chunk.fluid_layer()
        && content.state(*block).light == [0; 3]
        && content.state(*fluid).light == [0; 3]
    {
        return rays;
    }
    for (index, (block, (fluid, _))) in chunk
        .voxels()
        .iter()
        .zip(chunk.fluid_layer().iter())
        .enumerate()
    {
        for state in [block, fluid] {
            let rgb = content.state(*state).light;
            let peak = rgb[0].max(rgb[1]).max(rgb[2]);
            if peak >= BRIGHT || rgb.iter().any(|&c| c > 0 && c < peak) {
                rays.push(Ray {
                    address: (CENTER * CHUNK_VOLUME + index) as u32,
                    color: unit(rgb),
                    strength: super::reach(f32::from(peak)) as u8,
                });
            }
        }
    }
    rays
}

/// Brightest first. Once an equal or stronger ray has carried as much
/// of a color here, no downstream filter can make this one win. A
/// weaker, more saturated ray can still win, so don't discard it just
/// because a stronger light passed through.
#[derive(Default)]
struct Flood {
    buckets: [Vec<Ray>; MAX_REACH as usize + 1],
    // Reuse only the chunks a flood actually visited. Clearing the whole
    // five-chunk cube for every little glow costs more than spreading it.
    best: Vec<Vec<Rgb>>,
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
fn strides() -> &'static [[i32; 6]] {
    use std::sync::LazyLock;
    static STEPS: LazyLock<Vec<[i32; 6]>> = LazyLock::new(|| {
        (0..CHUNK_VOLUME)
            .map(|index| {
                DIRECTIONS.map(|delta| {
                    let (offset, local) = ChunkCoord::split(Chunk::position_of(index) + delta);
                    let c = offset.0;
                    (c.x + SIDE * c.y + SIDE * SIDE * c.z) * CHUNK_VOLUME as i32
                        + Chunk::index_of(local) as i32
                        - index as i32
                })
            })
            .collect()
    });
    &STEPS
}

fn faded(color: Rgb, level: u8) -> Rgb {
    fade(color, level, false)
}

fn fade(color: Rgb, budget: u8, extended: bool) -> Rgb {
    use std::sync::LazyLock;
    type Curve = [[u8; 256]; MAX_REACH as usize + 1];
    static LEVELS: LazyLock<[Curve; 2]> = LazyLock::new(|| {
        std::array::from_fn(|extended| {
            std::array::from_fn(|level| {
                std::array::from_fn(|t| {
                    let remaining = level as f32;
                    let level = if extended == 1 {
                        (remaining - f32::from(EXTRA))
                            .max(remaining * f32::from(KNEE) / f32::from(KNEE + EXTRA))
                    } else {
                        remaining
                    };
                    let power = super::power(level) * t as f32 / 255.;
                    let black = super::LEVEL_FALLOFF.powi(MAX_LIGHT as i32);
                    let value =
                        MAX_LIGHT as f32 - (power * (1. - black) + black).log(super::LEVEL_FALLOFF);
                    (value * 17.).round() as u8
                })
            })
        })
    });
    color.map(|v| LEVELS[extended as usize][budget as usize][v as usize])
}

impl Flood {
    fn spread(
        &mut self,
        lamps: &[Ray],
        extended: bool,
        table: &LightTable,
        content: &Content,
        chunks: &[Option<(ChunkCoord, &Chunk, bool)>; SLOTS],
        out: &mut HashMap<ChunkCoord, Colors>,
    ) {
        let offsets = strides();
        let mut result: [_; SLOTS] = std::array::from_fn(|i| {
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
                result[slot]
                    .get_or_insert_with(Colors::new)
                    .put(index, ray.color, level, dim, extended);
            }
            let offer = table.offered(voxel, level, 1, 0);
            if offer > 0 {
                buckets[offer as usize].push(ray);
            }
        };
        let Some((center_coord, center, write_center)) = chunks[CENTER] else {
            return;
        };
        for &lamp in lamps {
            if (lamp.strength > MAX_LIGHT) != extended {
                continue;
            }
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
            self.best.resize_with(SLOTS, Vec::new);
            for chunk in &mut self.best {
                chunk.clear();
            }
        }
        for offer in (1..MAX_REACH).rev() {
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
                    let best = &mut self.best[next / CHUNK_VOLUME];
                    if best.is_empty() {
                        best.resize(CHUNK_VOLUME, [0; 3]);
                    }
                    let best = &mut best[next % CHUNK_VOLUME];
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
