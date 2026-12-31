//! Each cell owns a jittered junction and its east and south connections.
//! Edges can stay near level or end a storey lower. Their reverse is the
//! way back up. A top junction can also send a ramp up to daylight.
//!
//! Rasterize only the parts of those curves and vaults over this chunk.
//! Work in integer world positions and small relative floats (including
//! on very deep visits). No walks from the surface, or neighboring chunks.

use super::*;
use defaria_core::{
    content::{Galleries, Noise3},
    perlin::Perlin,
};

const SIZE: i32 = CHUNK_SIZE as i32;
const MAX_PATH_HEIGHT: i32 = 20;
const MAX_ROOM_HEIGHT: i32 = 24;
const BANK_RADIUS: i32 = 7;
const SEAL_RADIUS: i32 = 5;
// The outermost bank column needs to see anything touching the seal.
pub(super) const BASIN_REACH: i32 = BANK_RADIUS + SEAL_RADIUS;

pub(super) struct Network {
    seed: u64,
    def: Galleries,
    sea: i32,
    regions: Vec<density::Field>,
    rough: Perlin,
    pub(super) spawn: IVec2,
}

#[derive(Clone, Copy, Debug)]
struct Junction {
    pos: IVec3,
    key: u64,
}

/// A vertical half-open run of air, before combining intersections.
#[derive(Clone, Copy)]
struct Cut {
    floor: i32,
    roof: i32,
    region: usize,
    room: Option<Junction>,
}

fn roll(key: u64) -> f32 {
    (key >> 40) as f32 / 16_777_216.
}

/// Spend some of the horizontal run on two uneven shelves. Removing
/// their length from both progress and run leaves at least one block
/// of travel per block of rise, even between the closest junctions.
fn climb(t: f32, run: f32, rise: i32, key: u64) -> i32 {
    let spare = (run - rise.abs() as f32).max(0.);
    let shelf = |start: f32, width: f32| (t * run - start * run).clamp(0., width);
    let first = spare * (0.14 + 0.16 * roll(key));
    let second = spare * (0.16 + 0.14 * roll(key.rotate_left(28)));
    let travel = t * run
        - shelf(0.08 + 0.14 * roll(key.rotate_left(12)), first)
        - shelf(0.54 + 0.14 * roll(key.rotate_left(46)), second);
    (rise as f32 * (travel / (run - first - second))).round() as i32
}

impl Network {
    pub(super) fn new(seed: u64, def: &Galleries, sea: i32) -> Self {
        let mut salt = seed ^ 0xB017_1E55;
        let regions = def
            .habitats
            .iter()
            .map(|_| {
                density::Field::new(
                    splitmix64(&mut salt),
                    Noise3 {
                        scale: def.scale,
                        squash: def.squash,
                        octaves: 2,
                    },
                )
            })
            .collect();
        Self {
            seed,
            def: def.clone(),
            sea,
            regions,
            spawn: crate::spawn::Start::default().feet.floor().as_ivec3().xz(),
            rough: Perlin::new(seed ^ 0x3A95_0501),
        }
    }

    fn depth(&self, y: i32) -> f32 {
        ((self.sea - y) as f32 / self.def.depth).clamp(0., 1.)
    }

    fn region(&self, p: IVec3) -> usize {
        let depth = self.depth(p.y);
        let mut best = f32::NEG_INFINITY;
        let mut region = 0;
        for (i, (field, h)) in self.regions.iter().zip(&self.def.habitats).enumerate() {
            let score = field.at(p) + h.bias + h.deep * depth;
            if score > best {
                best = score;
                region = i;
            }
        }
        region
    }

    fn junction(&self, cell: IVec3) -> Junction {
        let spacing = self.def.spacing;
        let mut key = hash(self.seed ^ splitmix64(&mut (cell.y as u64)), cell.x, cell.z);
        let jitter = |key: &mut u64, radius: i32| {
            (splitmix64(key) % (2 * radius + 1) as u64) as i32 - radius
        };
        let mut shift = || spacing / 2 + jitter(&mut key, Galleries::HORIZONTAL_JITTER);
        let x = cell.x * spacing + shift();
        let z = cell.z * spacing + shift();
        let y = self.sea - self.def.start - cell.y * self.def.drop
            + jitter(&mut key, Galleries::VERTICAL_JITTER);
        let pos = IVec3::new(x, y, z);
        Junction { pos, key }
    }

    /// Bound the search by one edge plus its sideways excursion. The
    /// widest chamber and jitter can reach into the adjacent cell.
    fn visit(
        &self,
        min: IVec2,
        max: IVec2,
        low: i32,
        high: i32,
        mouths_only: bool,
        mut emit: impl FnMut(IVec2, Cut),
    ) {
        let d = &self.def;
        let top = self.sea - d.start;
        let reach_up = MAX_ROOM_HEIGHT.max(MAX_PATH_HEIGHT) + Galleries::VERTICAL_JITTER;
        let first = ((top - high - 8).div_euclid(d.drop) - 1).max(0);
        let last = if mouths_only {
            0
        } else {
            (top - low + reach_up).div_euclid(d.drop).max(0)
        };
        let s = IVec2::splat(d.spacing);
        let a = min.div_euclid(s) - 1;
        let b = max.div_euclid(s) + 1;
        for y in first..=last {
            for x in a.x..=b.x {
                for z in a.y..=b.y {
                    let cell = IVec3::new(x, y, z);
                    let start = self.junction(cell);
                    let mut key = start.key;
                    if y == 0 && roll(splitmix64(&mut key)) < d.entrances {
                        let dir =
                            [IVec3::X, IVec3::Z, IVec3::NEG_X, IVec3::NEG_Z][(key % 4) as usize];
                        let mut end = start;
                        end.pos += dir * d.spacing;
                        end.pos.y = self.sea + d.exit_height;
                        self.path(start, end, key, min, max, &mut emit);
                    }
                    if mouths_only || low > top + reach_up {
                        continue;
                    }
                    if start.pos.y <= high && start.pos.y + MAX_ROOM_HEIGHT >= low {
                        self.room(start, min, max, &mut emit);
                    }
                    for dir in [IVec3::X, IVec3::Z] {
                        let descends = roll(splitmix64(&mut key)) < d.descent;
                        let end = self.junction(cell + dir + IVec3::Y * i32::from(descends));
                        if start.pos.y.min(end.pos.y) <= high
                            && start.pos.y.max(end.pos.y) + MAX_PATH_HEIGHT >= low
                        {
                            self.path(start, end, key, min, max, &mut emit);
                        }
                    }
                }
            }
        }
    }

    fn noise(&self, at: IVec2, y: i32) -> f32 {
        self.rough
            .get3(at.x as f32 * 0.123, y as f32 * 0.097, at.y as f32 * 0.123)
    }

    fn room(&self, j: Junction, min: IVec2, max: IVec2, emit: &mut impl FnMut(IVec2, Cut)) {
        let center = j.pos.xz();
        if (center.clamp(min, max) - center).abs().max_element() > 40 {
            return;
        }
        let region = self.region(j.pos);
        let h = &self.def.habitats[region];
        let radius = h.radius * (0.84 + 0.36 * roll(j.key));
        let stretch = 0.72 + 0.52 * roll(j.key.rotate_left(19));
        let reach = (radius * 1.65).ceil() as i32;
        let a = min.max(center - reach);
        let b = max.min(center + reach);
        for x in a.x..=b.x {
            for z in a.y..=b.y {
                let at = IVec2::new(x, z);
                let delta = (at - center).as_vec2();
                let rough = self.noise(at, j.pos.y);
                // Offset lobes and ribs break up concentric walls and
                // raised rings. The sheltered, level pool rim stays intact.
                let ribs = self.noise(at + IVec2::new(37, -29), j.pos.y + 7);
                let r =
                    (delta * Vec2::new(stretch, 1.)).length() / radius + rough * 0.39 + ribs * 0.14;
                if r >= 1. && delta.length_squared() > BANK_RADIUS.pow(2) as f32 {
                    continue;
                }
                let rise = ((r - 0.48) * 5. + ribs * 4.).clamp(0., 4.).round() as i32;
                let vault = (1. - r * r).max(0.).sqrt();
                let height = (h.height * (vault + rough * 0.32 - ribs * 0.26)).round() as i32;
                let floor = j.pos.y
                    + if delta.length_squared() <= BANK_RADIUS.pow(2) as f32 {
                        0
                    } else {
                        rise
                    };
                emit(
                    at,
                    Cut {
                        floor,
                        roof: (j.pos.y + height.min(MAX_ROOM_HEIGHT))
                            .max(floor + 3)
                            .min(self.sea - 2),
                        region,
                        room: Some(j),
                    },
                );
            }
        }
    }

    /// Slice along the major axis. A smooth double bend gives the passage
    /// its turns without creating vertical shafts or breaks at bends.
    fn path(
        &self,
        a: Junction,
        b: Junction,
        key: u64,
        min: IVec2,
        max: IVec2,
        emit: &mut impl FnMut(IVec2, Cut),
    ) {
        let delta = b.pos - a.pos;
        let swap = delta.z.abs() > delta.x.abs();
        let axes = |v: IVec2| if swap { v.yx() } else { v };
        let (p, q) = (axes(a.pos.xz()), axes(b.pos.xz()));
        let (min, max) = (axes(min), axes(max));
        if max.x < p.x.min(q.x)
            || min.x > p.x.max(q.x)
            || min.y > p.y.max(q.y) + 44
            || max.y < p.y.min(q.y) - 44
        {
            return;
        }
        let (from, to) = (self.region(a.pos), self.region(b.pos));
        let (ha, hb) = (&self.def.habitats[from], &self.def.habitats[to]);
        let bend = 22. * roll(key.rotate_left(17)) - 11.;
        let wave = 20. * roll(key.rotate_left(37)) - 10.;
        let daylight = b.pos.y > self.sea;
        let (landing, slope) = if daylight {
            (Galleries::EXIT_LANDING, Galleries::EXIT_GRADE)
        } else {
            (Galleries::PATH_LANDING, Galleries::PATH_GRADE)
        };
        let run = (q.x - p.x).abs() as f32 * slope;
        for x in min.x.max(p.x.min(q.x))..=max.x.min(p.x.max(q.x)) {
            let t = (x - p.x) as f32 / (q.x - p.x) as f32;
            let turn = (t * std::f32::consts::PI).sin();
            let mut cross =
                (q.y - p.y) as f32 * t + turn * bend + (t * std::f32::consts::TAU).sin() * wave;
            // Fan the ramp away from the arm underneath it before they
            // diverge vertically. Otherwise their shared landing can
            // become a one-way drop where their roofs separate.
            if daylight && t < 0.5 {
                let fan = (t * std::f32::consts::TAU).sin();
                cross += (bend + wave).signum() * 13. * fan * fan;
            }
            let center = p.y + cross.round() as i32;
            let grade = ((t - landing) / slope).clamp(0., 1.);
            let base = a.pos.y + climb(grade, run, delta.y, key);
            let outcrop = self.noise(axes(IVec2::new(x, center)), a.pos.y);
            let flare = if daylight { (t - 0.5).max(0.) } else { 0. };
            let width = ha.width.lerp(hb.width, t) * (1. + flare + outcrop * 0.55);
            let height = ha.height.lerp(hb.height, t);
            for z in min.y.max(center - 10)..=max.y.min(center + 10) {
                let at = axes(IVec2::new(x, z));
                let n = self.noise(at, base);
                let across = (z - p.y) as f32 - cross;
                let edge = across.abs() / width + n * 0.52;
                // Keep a winding strip clear. Raise broken shoulders
                // independently on either side so steps taper into the
                // walls instead of cutting straight across the passage.
                let shoulder = (across.abs() - 1.65).max(0.);
                if edge >= 1. && shoulder > 0. {
                    continue;
                }
                let erosion = self.noise(at + IVec2::new(-13, 41), a.pos.y);
                let bank = shoulder * (0.62 + erosion * 1.3) + n * shoulder.min(1.);
                let floor = base + bank.clamp(0., 4.).round() as i32;
                let arch = 0.65 + flare * 0.65 - 0.43 * edge * edge - erosion * 0.32;
                let roof = (base
                    + (height * arch).round().clamp(4., MAX_PATH_HEIGHT as f32) as i32)
                    .max(floor + 3);
                emit(
                    at,
                    Cut {
                        floor,
                        roof,
                        region: if t < 0.5 { from } else { to },
                        room: None,
                    },
                );
            }
        }
    }
}

impl Network {
    fn mouth_ceiling(&self) -> i32 {
        self.sea + self.def.exit_height + MAX_PATH_HEIGHT
    }

    /// Only ramps reach daylight. Let trees and stones see their mouths
    /// before deciding where to grow.
    pub(super) fn mouths(&self, origin: IVec2, columns: &mut [Column]) {
        self.visit(
            origin,
            origin + SIZE - 1,
            self.sea,
            self.mouth_ceiling(),
            true,
            |at, cut| {
                let local = at - origin;
                let column = &mut columns[(local.x + local.y * SIZE) as usize];
                let y = column.top - 1;
                if let Some(c) = &mut column.caves {
                    c.open |= cut.floor <= y && y < cut.roof.min(c.gallery_roof);
                }
            },
        );
    }

    /// Distant land samples one point in each coarse cell. Like its
    /// surface, sample this column alone, without building a chunk plan.
    pub(super) fn far_mouth(&self, at: IVec3, floor: i32) -> bool {
        if !(self.sea..self.mouth_ceiling()).contains(&at.y) || at.y >= self.roof(at.xz(), floor) {
            return false;
        }
        let mut open = false;
        self.visit(
            at.xz(),
            at.xz(),
            self.sea,
            self.mouth_ceiling(),
            true,
            |_, cut| open |= (cut.floor..cut.roof).contains(&at.y),
        );
        open
    }

    pub(super) fn carve(
        &self,
        terrain: &Terrain,
        chunk: &mut Chunk,
        plan: &Plan,
        origin: IVec3,
        section: &geology::Section<'_>,
    ) {
        if origin.y > self.mouth_ceiling() {
            return;
        }
        let mut columns: [Vec<Cut>; CHUNK_SIZE * CHUNK_SIZE] = std::array::from_fn(|_| Vec::new());
        // Include a block above and below for growth on shared faces.
        self.visit(
            origin.xz(),
            origin.xz() + SIZE - 1,
            origin.y - 2,
            origin.y + SIZE + 2,
            false,
            |at, mut cut| {
                let p = at - origin.xz();
                let i = (p.x + p.y * SIZE) as usize;
                let column = &plan.ground.columns[i];
                let c = column.caves.unwrap();
                cut.roof = cut.roof.min(c.gallery_roof).min(column.top + 1);
                if cut.floor < column.top
                    && cut.floor < cut.roof
                    && cut.roof >= origin.y - 1
                    && cut.floor <= origin.y + SIZE + 2
                {
                    columns[i].push(cut);
                }
            },
        );
        // Eligibility belongs to the entire pool, never just this
        // chunk's part of it.
        let mut basins = HashMap::new();
        for (i, cuts) in columns.iter_mut().enumerate() {
            if cuts.is_empty() {
                continue;
            }
            let at = origin.xz() + IVec2::new(i as i32 % SIZE, i as i32 / SIZE);
            let column = plan.ground.columns[i];
            let world = |y| IVec3::new(at.x, y, at.y);
            let local =
                |y: i32| ((origin.y..origin.y + SIZE).contains(&y)).then(|| world(y) - origin);
            // Paths through a vault can't plant inside one another. The
            // chamber owns shared floors, irrespective of traversal order.
            cuts.sort_by_key(|c| c.room.is_some());
            // Seal the basin even when the vault below rises into the
            // bank or a different branch would pass under the water.
            if let Some(j) = cuts.iter().filter_map(|c| c.room).find(|j| {
                (j.pos.xz() - at).length_squared() <= SEAL_RADIUS.pow(2)
                    && (origin.y - 1..=origin.y + SIZE + 2).contains(&j.pos.y)
            }) {
                for c in cuts.iter_mut() {
                    if c.floor < j.pos.y {
                        c.roof = c.roof.min(j.pos.y - 2);
                    }
                }
                cuts.retain(|c| c.roof > c.floor);
            }
            let open = |y| cuts.iter().any(|c| (c.floor..c.roof).contains(&y));
            for cut in cuts.iter() {
                for y in cut.floor.max(origin.y)..cut.roof.min(origin.y + SIZE) {
                    chunk.set_at(world(y) - origin, BlockState::AIR);
                }
            }
            for cut in cuts.iter() {
                let h = &self.def.habitats[cut.region];
                let mut rng = hash(self.seed ^ cut.floor as u64, at.x, at.y);
                if let Some(pos) = local(cut.roof - 1)
                    && cut.roof <= column.band.floor()
                    && !open(cut.roof)
                    && let Some(block) = h.hanging
                    && roll(rng) < h.chance
                {
                    chunk.set_at(pos, block);
                }
                if cut.floor > column.band.floor() || open(cut.floor - 1) {
                    continue;
                }
                let mut growth = h.plant.filter(|_| roll(splitmix64(&mut rng)) < h.chance);
                if let Some(j) = cut.room {
                    let distance = (at - j.pos.xz()).as_vec2().length();
                    let depth = self.sea - j.pos.y;
                    let n = self.noise(at, j.pos.y);
                    let bank = distance + n * 2.5;
                    let basin = h.fluid.filter(|_| {
                        depth >= h.below as i32
                            && roll(j.key.rotate_left(43)) < h.pool_chance
                            && distance <= BANK_RADIUS as f32
                            && *basins
                                .entry(j.pos)
                                .or_insert_with(|| room_for_basin(terrain, plan, j.pos))
                    });
                    let waterline =
                        (2.8 + roll(j.key.rotate_left(31)) * 1.3) * (h.pool_radius / 4.);
                    let wet = basin.filter(|_| distance <= h.pool_radius && bank < waterline);
                    let mut floor = h.floor;
                    if let Some(ore) = h.deposit
                        && depth >= h.below as i32
                        && (3.5..8.5).contains(&bank)
                        && n > 0.12
                        && roll(splitmix64(&mut rng))
                            < h.richness[0].lerp(h.richness[1], self.depth(j.pos.y))
                    {
                        floor = ore;
                    }
                    let mantle = distance <= BANK_RADIUS as f32 || floor != h.floor || n > -0.08;
                    if let Some(pos) = local(cut.floor - 1) {
                        if let Some(fluid) = wet {
                            chunk.set_at(pos, BlockState::AIR);
                            chunk.start_fluid_at(
                                pos,
                                VoxelFluid::of(fluid, terrain.blocks.sea.fill),
                                FULL_FLUID,
                            );
                        } else if mantle {
                            // Thin the mantle into patches on the outer
                            // ledges, leaving some of the host rock visible.
                            let block = if floor == h.floor {
                                floor
                            } else {
                                section.at(floor, world(cut.floor - 1))
                            };
                            chunk.set_at(pos, block);
                        }
                    }
                    if wet.is_some() {
                        growth = None;
                    } else if (basin.is_some() || h.fluid.is_none())
                        && mantle
                        && floor == h.floor
                        && bank < 6.8
                        && let Some(fringe) = h.fringe
                        && roll(splitmix64(&mut rng)) < h.fringe_chance
                    {
                        growth = Some(fringe);
                    }
                }
                if let Some(pos) = local(cut.floor) {
                    chunk.set_at(pos, growth.unwrap_or(BlockState::AIR));
                }
            }
        }
    }
}

/// A plan sees the entire basin and its rim. An older pool in the way
/// wins, even when it's across the chunk boundary.
fn room_for_basin(terrain: &Terrain, plan: &Plan, center: IVec3) -> bool {
    let column = terrain.column_at(center.x, center.z);
    if column.caves.unwrap().gallery_roof <= center.y {
        return false;
    }
    if terrain
        .settled(center.xz() - SEAL_RADIUS, center.xz() + SEAL_RADIUS)
        .iter()
        .any(|site| site.min.y <= center.y + 1 && site.min.y + site.size.y > center.y - 2)
    {
        return false;
    }
    !plan.pools.iter().any(|pool| {
        pool.fluid.iter().chain(&pool.air).any(|p| {
            let d = (*p - center).abs();
            d.y <= 3 && d.x.max(d.z) <= SEAL_RADIUS
        })
    })
}

impl Network {
    pub(super) fn growth(&self) -> impl Iterator<Item = BlockState> + '_ {
        self.def
            .habitats
            .iter()
            .flat_map(|h| [h.plant, h.hanging, h.fringe])
            .flatten()
    }

    pub(super) fn roof(&self, at: IVec2, lowest: i32) -> i32 {
        if lowest < self.sea || (at - self.spawn).as_vec2().length() < self.def.clearing as f32 {
            lowest - 2
        } else {
            i32::MAX
        }
    }
}

#[cfg(test)]
mod tests;
