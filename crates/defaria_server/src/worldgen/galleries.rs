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
const VAULT_HEIGHT: i32 = 68;
const CHASM_HEIGHT: i32 = 42;
const ROOT_REACH: i32 = 12;

fn seal(radius: f32) -> i32 {
    radius.ceil() as i32 + 1
}

fn bank_radius(radius: f32) -> i32 {
    (seal(radius) + 2).max(7)
}
// The outermost bank column needs to see anything touching the seal.
pub(super) const BASIN_REACH: i32 = 15 + 13;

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
            if h.landmark_chance > 0. || (h.min_depth > 0 && self.sea - p.y < h.min_depth as i32) {
                continue;
            }
            let score = field.at(p) + h.bias + h.deep * depth;
            if score > best {
                best = score;
                region = i;
            }
        }
        region
    }

    // Draw once per junction. Ineligible bands revert to the local rock
    // instead of increasing the odds of the next landmark in the list.
    fn candidate(&self, j: Junction) -> Option<usize> {
        let depth = self.sea - j.pos.y;
        let mut draw = roll(splitmix64(&mut (j.key ^ 0xBC71_2904)));
        for (i, h) in self.def.habitats.iter().enumerate() {
            if draw < h.landmark_chance {
                if depth >= h.min_depth as i32 && h.max_depth.is_none_or(|end| depth <= end as i32)
                {
                    return Some(i);
                }
                break;
            }
            draw -= h.landmark_chance;
        }
        None
    }

    fn room_region(&self, j: Junction) -> usize {
        self.candidate(j)
            .filter(|&kind| self.separated(j, kind))
            .unwrap_or_else(|| self.region(j.pos))
    }

    // Only a local minimum survives. Compare raw candidates, never other
    // winners, so chunks need neither recursion nor a shared generation order.
    fn separated(&self, j: Junction, kind: usize) -> bool {
        let d = &self.def;
        let radius = d.landmark_spacing as i32;
        if radius == 0 {
            return true;
        }
        // Horizontal jitter stays inside each cell. Round the vertical
        // offset to the nearest level to undo its much smaller jitter.
        let center = j.pos.xz().div_euclid(IVec2::splat(d.spacing));
        let level = (self.sea - d.start - j.pos.y + d.drop / 2).div_euclid(d.drop);
        let across = (radius + 2 * Galleries::HORIZONTAL_JITTER) / d.spacing;
        let levels = (radius + 2 * Galleries::VERTICAL_JITTER) / d.drop;
        for x in center.x - across..=center.x + across {
            for z in center.y - across..=center.y + across {
                for y in (level - levels).max(0)..=level + levels {
                    let other = self.junction(IVec3::new(x, y, z));
                    let rank = |p: Junction| (p.key, p.pos.to_array());
                    if rank(other) < rank(j)
                        && (other.pos - j.pos).length_squared() < radius * radius
                        && self.candidate(other) == Some(kind)
                    {
                        return false;
                    }
                }
            }
        }
        true
    }

    fn relief(&self, y: i32) -> f32 {
        self.def.relief_depths.map_or(0., |[start, end]| {
            (((self.sea - y) as f32 - start) / (end - start)).clamp(0., 1.)
        })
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
        let deep = d.relief_depths.is_some();
        let room_height = if deep { VAULT_HEIGHT } else { MAX_ROOM_HEIGHT };
        let path_height = if deep { CHASM_HEIGHT } else { MAX_PATH_HEIGHT };
        let drop = d.rift_depths[usize::from(deep)] as i32;
        let reach_up = room_height + Galleries::VERTICAL_JITTER;
        let first = ((top - high - drop - 8).div_euclid(d.drop) - 1).max(0);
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
                    if start.pos.y <= high && start.pos.y + room_height >= low {
                        self.room(start, min, max, &mut emit);
                    }
                    let branch = roll(start.key.rotate_left(29))
                        < d.branch_chance * self.relief(start.pos.y).sqrt();
                    for dir in [IVec3::X, IVec3::Z]
                        .into_iter()
                        .chain(branch.then_some(IVec3::X + IVec3::Z))
                    {
                        let descends = roll(splitmix64(&mut key)) < d.descent;
                        let end = self.junction(cell + dir + IVec3::Y * i32::from(descends));
                        if start.pos.y.min(end.pos.y) <= high + drop
                            && start.pos.y.max(end.pos.y) + path_height >= low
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

    // Each four-block square can seed one outcrop. Look over its edges
    // so the exposed rock around a seam continues across chunk borders.
    fn outcrop(&self, j: Junction, at: IVec2, rim: f32, richness: f32) -> Option<bool> {
        let mut exposed = false;
        let cell = IVec2::splat(4);
        let low = (at - 3).div_euclid(cell);
        let high = (at + 3).div_euclid(cell);
        for x in low.x..=high.x {
            for z in low.y..=high.y {
                let mut key = hash(j.key, x, z);
                if roll(key) >= richness {
                    continue;
                }
                let offset = IVec2::new((key & 3) as i32, ((key >> 2) & 3) as i32);
                let center = IVec2::new(x, z) * cell + offset;
                let d = (center - at).length_squared();
                if d > 9 {
                    continue;
                }
                let n = self.noise(center, j.pos.y);
                let bank = (center - j.pos.xz()).as_vec2().length() + n * 2.5;
                if n <= 0.12 || !(3.5..rim + 1.5).contains(&bank) {
                    continue;
                }
                let axis = if splitmix64(&mut key) & 1 == 0 {
                    IVec2::X
                } else {
                    IVec2::Y
                };
                if d == 0 || (center - at).abs() == axis {
                    return Some(true);
                }
                exposed |= d <= 5 || self.noise(at, j.pos.y) > 0.24;
            }
        }
        exposed.then_some(false)
    }

    /// Signed distance to a wandering channel or a lobed depression.
    /// Warp in local coordinates so the outline is stable far from spawn.
    fn shore(&self, j: Junction, delta: Vec2, radius: f32, channels: f32, rough: f32) -> f32 {
        let angle = roll(j.key.rotate_left(8)) * std::f32::consts::PI;
        let axis = Vec2::from_angle(angle);
        let p = Vec2::new(delta.dot(axis), delta.dot(axis.perp())) / radius;
        let phase = roll(j.key.rotate_left(35)) * std::f32::consts::TAU;
        let bend = (p.x * (2. + 4. * roll(j.key.rotate_left(15))) + phase).sin();
        let edge = if roll(j.key.rotate_left(21)) < channels {
            let width = 0.12 + 0.21 * roll(j.key.rotate_left(31));
            (p.y - 0.36 * bend).abs() - width - rough * 0.45
        } else {
            let stretch = 1.25 + roll(j.key.rotate_left(24));
            let warped = Vec2::new(p.x, (p.y - 0.21 * bend) * stretch);
            (warped.length() - 0.72 - 0.17 * phase.cos() - 0.78 * rough).min(p.length() - 0.18)
        };
        // Taper the ends before reaching the limit of the level floor.
        radius
            * edge
                .max(p.length() - 0.91 + 0.25 * rough)
                .max(p.length() - 1.)
    }

    fn room(&self, j: Junction, min: IVec2, max: IVec2, emit: &mut impl FnMut(IVec2, Cut)) {
        let center = j.pos.xz();
        let relief = self.relief(j.pos.y);
        // Even at minimum spacing this stays within the one-cell search halo.
        let limit = 40 + (relief.sqrt() * 32.).ceil() as i32;
        if (center.clamp(min, max) - center).abs().max_element() > limit {
            return;
        }
        let region = self.room_region(j);
        let h = &self.def.habitats[region];
        let bank = bank_radius(h.pool_radius);
        // Vary the expansion by junction so a crawl can still precede a giant hall.
        let scale = relief.sqrt() * (0.19 + 0.96 * roll(j.key.rotate_left(11)).powi(4));
        let radius = h.radius * (0.84 + 0.36 * roll(j.key)) * (1. + scale);
        let stretch = 0.72 + 0.52 * roll(j.key.rotate_left(19));
        let reach = ((radius * 1.65).ceil() as i32).max(bank).min(limit);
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
                if r >= 1. && delta.length_squared() > bank.pow(2) as f32 {
                    continue;
                }
                let mut rise = ((r - 0.48) * 5. + ribs * 4.).clamp(0., 4.).round() as i32;
                let vault = (1. - r * r).max(0.).sqrt();
                let mut height = h.height * (vault + rough * 0.32 - ribs * 0.26);
                if relief > 0. {
                    let outer = ((delta.length() - bank as f32) / 6.).clamp(0., 1.);
                    // A broad fault field leaves ascending benches. Isolated peaks
                    // join the roof, with a skirt of rock around each column.
                    let fault =
                        self.rough
                            .get3(x as f32 * 0.049, j.pos.y as f32 * 0.073, z as f32 * 0.049);
                    let spire =
                        ((ribs + fault * 0.45 - 0.54 + 0.29 * relief) * 6.).clamp(0., 1.) * outer;
                    if spire >= 1. {
                        continue;
                    }
                    height += scale * (34. * vault + 12. * fault);
                    let ledges = ((fault + 0.35) * 4.).clamp(0., 4.).floor();
                    rise += (outer * scale * ledges * 4. + spire * height.max(0.) * 0.68).round()
                        as i32;
                }
                let ceiling = MAX_ROOM_HEIGHT
                    + ((VAULT_HEIGHT - MAX_ROOM_HEIGHT) as f32 * relief.sqrt()) as i32;
                let height = (height.round() as i32).min(ceiling);
                rise = rise.min(ceiling - 3);
                let floor = j.pos.y
                    + if delta.length_squared() <= bank.pow(2) as f32 {
                        0
                    } else {
                        rise
                    };
                let roof = (j.pos.y + height).max(floor + 3).min(self.sea - 2);
                if floor >= roof {
                    continue;
                }
                emit(
                    at,
                    Cut {
                        floor,
                        roof,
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
        // Keep junction landings clear. A rift can cut the entire passage.
        let depth = self.depth(a.pos.y.max(b.pos.y));
        let relief = if daylight {
            0.
        } else {
            self.relief(a.pos.y.max(b.pos.y))
        };
        let rift = !daylight
            && roll(key.rotate_left(5)) < self.def.rift_chance * (depth * depth).max(relief.sqrt());
        let longitudinal = rift && roll(key.rotate_left(49)) < relief;
        let path_height = MAX_PATH_HEIGHT as f32 + (CHASM_HEIGHT - MAX_PATH_HEIGHT) as f32 * relief;
        let [shallow, deep] = self.def.rift_depths;
        let fall_depth = shallow as f32 * depth + (deep - shallow) as f32 * relief;
        let spans_rift = longitudinal && roll(key.rotate_left(23)) < self.def.arch_chance;
        let crossing = 0.37 + 0.26 * roll(key.rotate_left(36));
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
            let height = ha.height.lerp(hb.height, t) + turn * relief * if rift { 29. } else { 8. };
            let width = width + turn * relief * if rift { 2.5 } else { 0. };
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
                let roof =
                    (base + (height * arch).round().clamp(4., path_height) as i32).max(floor + 3);
                let mut floor = floor;
                if rift {
                    let offset = (t - 0.5) * (q.x - p.x) as f32 + n * 5. + across * 0.7;
                    let fall = if longitudinal {
                        // Meander between uneven banks. The two sides erode
                        // independently, leaving intermittent wall shelves.
                        let axis = across - width * 0.31 * outcrop;
                        let span = width * (0.74 + 0.36 * erosion + 0.25 * n).clamp(0.46, 1.1);
                        ((turn - 0.5) * 2.).clamp(0., 1.) * (1. - axis.abs() / span).clamp(0., 1.)
                    } else {
                        (1. - offset.abs() / (3. + 6. * depth)).clamp(0., 1.)
                    };
                    let bottom = floor - (fall_depth * fall.sqrt()).round() as i32;
                    // A short rib of native stone spans the fissure sideways.
                    // A second cut under it leaves thick haunches at each wall.
                    let along = (t - crossing) * (q.x - p.x) as f32 + across * 0.42 + 2. * n;
                    if spans_rift && along.abs() < 2.6 + erosion {
                        let underside = floor
                            - 3
                            - (across / width).powi(2).mul_add(12., n + 1.).round() as i32;
                        if bottom + 4 <= underside {
                            emit(
                                at,
                                Cut {
                                    floor: bottom,
                                    roof: underside,
                                    region: if t < 0.5 { from } else { to },
                                    room: None,
                                },
                            );
                        }
                    } else {
                        floor = bottom;
                    }
                }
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
        // Reserve no artificial floor. A cut rules out fluid in its air
        // and for six blocks above it. Include neighboring columns across
        // chunk boundaries so a lake always has intact banks as well.
        const BED: i32 = 6;
        const STRIDE: usize = CHUNK_SIZE + 4;
        // See the anchoring ceiling even when only the tips reach this chunk.
        let above = if self.def.habitats.iter().any(|h| {
            h.roots.is_some()
                && h.max_depth
                    .is_none_or(|d| self.sea - origin.y - SIZE - ROOT_REACH <= d as i32)
        }) {
            ROOT_REACH + 1
        } else {
            2
        };
        let mut hollow = [0u32; STRIDE * STRIDE];
        let index = |p: IVec2| (p.x + 2) as usize + (p.y + 2) as usize * STRIDE;
        // Bit zero is the floor block just below this chunk. Growth on
        // the bottom row must agree with water placed by the chunk below.
        let bit = |y: i32| 1u32 << (y - origin.y + 1).clamp(0, SIZE + 1);
        self.visit(
            origin.xz() - 2,
            origin.xz() + SIZE + 1,
            origin.y - BED - 1,
            origin.y + SIZE + above,
            false,
            |at, mut cut| {
                let p = at - origin.xz();
                hollow[index(p)] |= bit(cut.roof + BED) - bit(cut.floor);
                if p.min_element() < 0 || p.max_element() >= SIZE {
                    return;
                }
                let i = (p.x + p.y * SIZE) as usize;
                let column = &plan.ground.columns[i];
                let c = column.caves.unwrap();
                cut.roof = cut.roof.min(c.gallery_roof).min(column.top + 1);
                if cut.floor < column.top
                    && cut.floor < cut.roof
                    && cut.roof >= origin.y - 1
                    && cut.floor <= origin.y + SIZE + above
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
            let supported = |cell: IVec2, y| {
                let k = index(cell - origin.xz());
                let holes = hollow[k]
                    | hollow[k - 1]
                    | hollow[k + 1]
                    | hollow[k - STRIDE]
                    | hollow[k + STRIDE];
                holes & bit(y - 1) == 0
            };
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
                if let (Some(j), Some(root)) = (cut.room, h.roots)
                    && cut.roof <= column.band.floor()
                    && !open(cut.roof)
                {
                    // Broad tangles taper to individual strands. Stop above
                    // head height and keep the center of the junction clear.
                    let d = (at - j.pos.xz()).as_vec2().length();
                    let grain = self.noise(at + IVec2::new(-19, 57), j.pos.y);
                    let length = ((grain - 0.23) * 24. + roll(rng.rotate_left(17)) * 3.)
                        .round()
                        .clamp(0., ROOT_REACH as f32) as i32;
                    if d > 3. && length > 0 {
                        let tip = (cut.roof - length).max(cut.floor + 4);
                        for y in tip.max(origin.y)..cut.roof.min(origin.y + SIZE) {
                            chunk.set_at(world(y) - origin, root);
                        }
                    }
                }
                if cut.floor > column.band.floor() || open(cut.floor - 1) {
                    continue;
                }
                let mut growth = h.plant.filter(|_| roll(splitmix64(&mut rng)) < h.chance);
                if let Some(j) = cut.room {
                    let delta = (at - j.pos.xz()).as_vec2();
                    let distance = delta.length();
                    let rim = bank_radius(h.pool_radius) as f32;
                    let depth = self.sea - j.pos.y;
                    let n = self.noise(at, j.pos.y);
                    let basin = h.fluid.filter(|_| {
                        depth >= h.below as i32
                            && roll(j.key.rotate_left(43)) < h.pool_chance
                            && distance <= rim
                            && supported(at, j.pos.y)
                            && *basins.entry(j.pos).or_insert_with(|| {
                                room_for_basin(terrain, plan, j.pos, seal(h.pool_radius))
                            })
                    });
                    let shore = basin.map_or(f32::INFINITY, |_| {
                        self.shore(j, delta, h.pool_radius, h.channel_chance, n)
                    });
                    let wet = basin.filter(|_| shore < 0.);
                    // Broken patches follow the waterline, leaving bedrock
                    // exposed at inlets and wherever the floor falls away.
                    let mut mantle = if h.deposit.is_some() && h.fluid.is_some() {
                        basin.is_some()
                            && shore < 1.4 + 4.5 * self.noise(at + IVec2::new(18, 31), j.pos.y)
                            && distance < rim - 1.
                    } else {
                        distance <= rim || n > -0.08
                    };
                    let mut floor = h.floor;
                    let mut local_rock = h.local_floor;
                    if wet.is_none()
                        && depth >= h.below as i32
                        && let Some(ore) = h.deposit
                        && let Some(core) = self.outcrop(
                            j,
                            at,
                            rim,
                            h.richness[0].lerp(h.richness[1], self.depth(j.pos.y)),
                        )
                    {
                        local_rock = true;
                        floor = if core {
                            ore
                        } else {
                            terrain.blocks.ground.rock
                        };
                        mantle = true;
                    }
                    if let Some(pos) = local(cut.floor - 1) {
                        if let Some(fluid) = wet {
                            chunk.set_at(pos, BlockState::AIR);
                            chunk.start_fluid_at(
                                pos,
                                VoxelFluid::of(fluid, terrain.blocks.sea.fill),
                                FULL_FLUID,
                            );
                        } else if mantle {
                            // Resolve both the seam and its rim through the local strata.
                            let block = if !local_rock {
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
                        && distance < rim - 0.2
                        && let Some(fringe) = h.fringe
                        && roll(splitmix64(&mut rng)) < h.fringe_chance
                        // A marker needs an actual wet neighbor, even where
                        // the rest of the basin fell away into a lower vault.
                        && (h.fluid.is_none() || [IVec2::X, IVec2::NEG_X, IVec2::Y, IVec2::NEG_Y].into_iter().any(|d| {
                            supported(at+d, j.pos.y) && self.shore(j, delta+d.as_vec2(), h.pool_radius, h.channel_chance, self.noise(at+d,j.pos.y)) < 0.
                        }))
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
fn room_for_basin(terrain: &Terrain, plan: &Plan, center: IVec3, radius: i32) -> bool {
    let column = terrain.column_at(center.x, center.z);
    if column.caves.unwrap().gallery_roof <= center.y {
        return false;
    }
    if terrain
        .settled(center.xz() - radius, center.xz() + radius)
        .iter()
        .any(|site| site.min.y <= center.y + 1 && site.min.y + site.size.y > center.y - 2)
    {
        return false;
    }
    !plan.pools.iter().any(|pool| {
        pool.fluid.iter().chain(&pool.air).any(|p| {
            let d = (*p - center).abs();
            d.y <= 3 && d.x.max(d.z) <= radius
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
