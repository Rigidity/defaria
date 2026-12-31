//! What rain leaves lying: puddles on level ground, and water in hollows
//! (`puddles` and `hollows` of the planet's `weather`), wherever it's open
//! to the sky.
//!
//! It isn't drops that ran together, but worked out from how much rain the
//! whole planet's land has had ([`Soaked`]), so the land is the same
//! wherever anyone stood while it rained, whether or not it's simulated:
//!
//! - **Puddles** are where a noise over the land is highest, a film deep,
//!   more of them the wetter it is. They're the same ones every time.
//! - **Hollows** (see [`puddle`](super::puddle)) rise by what has fallen,
//!   all over their floor alike, up to a depth.
//!
//! Each loaded chunk remembers how much of that it's had ([`RainHad`],
//! saved with it), and is given the rest when it's gone over: soon after it
//! loads, and, a share at a time ([`PASS_SECONDS`]), each time the land has
//! got a step wetter or drier ([`SPREADS`], a film's depth of rain). So
//! water somebody took isn't put back but by rain that falls after. All of
//! it is fluid made or gone, and counted ([`FluidStats::rained`] and
//! [`FluidStats::evaporated`]).
//!
//! What's left gives flow nothing to do, but where a hollow somebody took
//! from fills unevenly. Nor is it an edit: a chunk nothing else changed
//! isn't saved again for it, but comes back as it was saved and is given
//! the rest again (which is counted again too).

use std::collections::VecDeque;

use bevy::prelude::*;

use defaria_core::{
    content::{BlockState, Climate, Content, FULL_FLUID, Fluid, Puddles},
    day::{WorldTime, daylight},
    light::ChunkLight,
    perlin::{Perlin, splitmix64},
    weather::{Soaked, Weather},
    world::{
        AwaitingNeighbours, CHUNK_SIZE, Chunk, ChunkCoord, ChunkMap, RainHad, VoxelFluid, Voxels,
    },
};

use super::{
    FluidStats, WorldCells,
    evaporation::EvaporationSpeed,
    flow::{AROUND, Cell, CellView, Reaction},
    puddle::{HollowSearch, Rest, rest},
    rain::{CHUNKS_ABOVE, Rainfall, landing},
};
use crate::worldgen::TerrainSettings;

/// How many steps puddles spread in, from none to as many as there are.
const SPREADS: u8 = 8;
/// About how long going over every loaded chunk takes, in seconds, once the
/// land is a step wetter or drier.
const PASS_SECONDS: f32 = 20.0;
/// The most chunks that have just loaded gone over in a tick.
const LOADED_PER_TICK: usize = 16;

/// The chunks waiting to be gone over, and where the planet's puddles are.
#[derive(Resource, Debug, Default)]
pub struct Soaking {
    /// Whole fluid units of precipitation this step, from the same
    /// saved cumulative rainfall as hollows. No rounding per frame.
    caught: u64,
    /// What a chunk that has had all the rain so far has had.
    now: RainHad,
    /// The rain's fluid.
    fluid: BlockState,
    patches: Option<Patches>,
    /// Chunks just loaded, with those around them.
    loaded: VecDeque<ChunkCoord>,
    /// Those a hollow in which may reach into land that hasn't loaded:
    /// they're gone over again once more has.
    cut_short: Vec<ChunkCoord>,
    /// The rest of those that hadn't had what `passing` says, as the pass
    /// under way began.
    pass: VecDeque<ChunkCoord>,
    passing: RainHad,
    /// How many of `pass` are gone over a second, and are owed.
    pace: f32,
    owed: f32,
}

impl Soaking {
    /// Whether a film of `kind` at `pos` is a puddle's, in a chunk that's
    /// `had` that rain: they don't dry a film at a time, but as the chunk is
    /// gone over.
    pub fn keeps(&self, kind: BlockState, pos: IVec3, had: RainHad) -> bool {
        kind == self.fluid
            && had.spread > 0
            && (self.patches.as_ref()).is_some_and(|patches| patches.from(pos.xz()) <= had.spread)
    }
}

/// Where a planet's puddles are: the highest parts of a noise over it.
#[derive(Debug)]
struct Patches {
    seed: u64,
    puddles: Puddles,
    noise: Perlin,
    /// How high the noise is at least where puddles are, after each step
    /// they've spread.
    least: [f32; SPREADS as usize],
}

impl Patches {
    /// How many places the noise is looked at, to find how high it is over
    /// a share of the land.
    const SAMPLES: usize = 4096;

    fn new(seed: u64, puddles: Puddles) -> Self {
        let noise = Perlin::new(seed ^ 0x9d2c_5680_ca3b_1f07);
        // Spread evenly over all the noise there is before it repeats.
        let mut heights: Vec<f32> = (0..Self::SAMPLES)
            .map(|i| {
                let at = |step: f64| ((i as f64 * step).fract() * 256.0) as f32;
                noise.fbm(at(0.754_877_666), at(0.569_840_291), 2)
            })
            .collect();
        heights.sort_by(|a, b| b.total_cmp(a));
        let least = std::array::from_fn(|step| {
            let share = puddles.cover * (step + 1) as f32 / f32::from(SPREADS);
            match heights.get((share * Self::SAMPLES as f32) as usize) {
                Some(&height) => height,
                None => f32::NEG_INFINITY,
            }
        });
        Self {
            seed,
            puddles,
            noise,
            least,
        }
    }

    /// How many steps puddles have spread when they first reach `column`:
    /// more than [`SPREADS`], if they never do.
    fn from(&self, column: IVec2) -> u8 {
        let at = (column.as_vec2() + 0.5) / self.puddles.spacing;
        let height = self.noise.fbm(at.x, at.y, 2);
        let steps = self.least.iter().take_while(|&&least| height < least);
        steps.count() as u8 + 1
    }
}

/// What a chunk that has had all of `soaked` has had.
fn had(soaked: &Soaked, climate: &Climate, film: u16) -> RainHad {
    let steps = |of: f64| (of * f64::from(FULL_FLUID) / f64::from(film.max(1))) as u32;
    let spread = |puddles: Puddles| soaked.wet / puddles.after * f64::from(SPREADS);
    RainHad {
        risen: climate.hollows.map_or(0, |_| steps(soaked.fallen)),
        spread: (climate.puddles).map_or(0, |puddles| spread(puddles) as u8),
    }
}

/// Wets the land as it rains, and dries it as films dry.
pub(super) fn soak(
    time: Res<Time>,
    world_time: Option<Res<WorldTime>>,
    speed: Option<Res<EvaporationSpeed>>,
    weather: Option<Res<Weather>>,
    settings: Option<Res<TerrainSettings>>,
    content: Res<Content>,
    mut soaked: ResMut<Soaked>,
    mut soaking: ResMut<Soaking>,
) {
    soaking.caught = 0;
    let climate = content.planet().and_then(|planet| planet.weather.as_ref());
    let Some((climate, fluid)) =
        climate.and_then(|climate| Some((climate, content.state(climate.fluid).fluid.as_ref()?)))
    else {
        return;
    };
    let rain = f64::from(weather.map_or(0.0, |weather| weather.rain));
    let light = world_time.map_or(1.0, |now| daylight(&content, now.ticks));
    let speed = speed.map_or(1.0, |speed| speed.0) * light;
    let seconds = time.delta_secs_f64();
    let fell = climate.rate * rain * seconds;
    let dried = f64::from(fluid.evaporation * speed) * (1.0 - rain) * seconds;
    let most = climate.puddles.map_or(0.0, |puddles| puddles.after);
    let next = Soaked {
        fallen: soaked.fallen + fell,
        wet: (soaked.wet + fell - dried).clamp(0.0, most),
    };
    let units = |fallen: f64| (fallen * f64::from(FULL_FLUID)) as u64;
    soaking.caught = units(next.fallen).saturating_sub(units(soaked.fallen));
    soaked.set_if_neq(next);

    let seed = settings.map_or(0, |settings| settings.seed);
    let made_for = soaking.patches.as_ref().map(|p| (p.seed, p.puddles));
    if made_for != climate.puddles.map(|puddles| (seed, puddles)) {
        soaking.patches = climate.puddles.map(|puddles| Patches::new(seed, puddles));
    }
    soaking.fluid = climate.fluid;
    soaking.now = had(&soaked, climate, fluid.film);
}

/// Rain goes to one place in a column. A collector or soil intercepts
/// it before puddles and reactions, even if full (excess runs off).
pub(super) fn intercepts(content: &Content, voxels: &Voxels, at: IVec3) -> bool {
    use defaria_core::content::Irrigation;
    matches!(
        voxels
            .get(at)
            .and_then(|state| content.machine(state))
            .and_then(|m| m.irrigation),
        Some(Irrigation::Collector | Irrigation::Soil)
    )
}

/// Nonempty chunks above this one, including the chunk itself, highest
/// first. The same search bounds apply to tanks, hollows and puddles.
fn rain_layers<'a>(voxels: &'a Voxels, coord: ChunkCoord) -> impl Iterator<Item = i32> + 'a {
    (coord.0.y..=coord.0.y + CHUNKS_ABOVE)
        .rev()
        .filter(move |&y| {
            voxels
                .chunk(ChunkCoord(coord.0.with_y(y)))
                .is_some_and(|chunk| {
                    chunk.voxels().uniform() != Some(BlockState::AIR)
                        || chunk.fluids().next().is_some()
                })
        })
}

/// Only newly fallen rain, on simulated plots. Reusing landing handles
/// plants, leaves, transparent roofs and stacked catchers like other rain.
pub(super) fn collect(
    soaking: Res<Soaking>,
    content: Res<Content>,
    map: Res<ChunkMap>,
    lights: Query<&ChunkLight>,
    voxels: Voxels,
    mut stats: ResMut<FluidStats>,
    mut tanks: Query<
        (
            &crate::block_entity::BlockEntity,
            &mut defaria_core::machine::Tanks,
        ),
        Without<crate::simulation::Frozen>,
    >,
) {
    if soaking.caught == 0 {
        return;
    }
    let Some(climate) = content.planet().and_then(|p| p.weather.as_ref()) else {
        return;
    };
    let fluid = &content.block_of(climate.fluid).id;
    for (entity, mut tanks) in &mut tanks {
        let pos = entity.pos;
        if voxels.retiring(pos)
            || !intercepts(&content, &voxels, pos)
            || !tanks
                .0
                .first()
                .is_some_and(|tank| tank.takes(fluid) && tank.room() > 0)
        {
            continue;
        }
        let coord = ChunkCoord::split(pos).0;
        let size = CHUNK_SIZE as i32;
        let heights = rain_layers(&voxels, coord)
            .flat_map(|layer| (layer * size..(layer + 1) * size).rev())
            .take_while(|y| *y >= pos.y);
        if landing(pos.xz(), heights, &content, &map, &lights, &voxels) == Some(pos) {
            stats.rained += tanks.0[0].fill(fluid, soaking.caught);
        }
    }
}

/// Notes the chunks that have loaded, once those around them have.
pub(super) fn note_loaded(
    mut completed: RemovedComponents<AwaitingNeighbours>,
    added: Query<&ChunkCoord, (Added<Chunk>, Without<AwaitingNeighbours>)>,
    chunks: Query<&ChunkCoord, (With<Chunk>, Without<AwaitingNeighbours>)>,
    mut soaking: ResMut<Soaking>,
) {
    let completed = completed.read().filter_map(|chunk| chunks.get(chunk).ok());
    let soaking = &mut *soaking;
    let before = soaking.loaded.len();
    soaking.loaded.extend(added.iter().chain(completed));
    if soaking.loaded.len() > before {
        soaking.loaded.extend(soaking.cut_short.drain(..));
    }
}

/// Goes over the chunks that are due, leaving in each what of the rain it
/// hasn't had.
pub(super) fn go_over_chunks(
    time: Res<Time>,
    content: Res<Content>,
    map: Res<ChunkMap>,
    lights: Query<&'static ChunkLight>,
    waiting: Query<&ChunkCoord, With<AwaitingNeighbours>>,
    all: Query<&ChunkCoord, Without<AwaitingNeighbours>>,
    mut soaking: ResMut<Soaking>,
    mut rainfall: ResMut<Rainfall>,
    mut stats: ResMut<FluidStats>,
    mut cells: WorldCells,
) {
    let climate = content.planet().and_then(|planet| planet.weather.as_ref());
    let Some((climate, fluid)) =
        climate.and_then(|climate| Some((climate, content.state(climate.fluid).fluid.as_ref()?)))
    else {
        soaking.loaded.clear();
        return;
    };
    let soaking = &mut *soaking;
    let now = soaking.now;
    let stale = |cells: &WorldCells, coord: ChunkCoord| {
        (cells.voxels.chunk(coord)).is_some_and(|chunk| chunk.rain != now)
    };
    if soaking.pass.is_empty() && soaking.passing != now {
        // In no order anyone could see.
        let mut due: Vec<(u64, ChunkCoord)> = (all.iter())
            .filter(|&&coord| stale(&cells, coord))
            .map(|&coord| {
                let [x, y, z] = coord.0.to_array().map(|n| u64::from(n.cast_unsigned()));
                (splitmix64(&mut (x ^ y << 24 ^ z << 40)), coord)
            })
            .collect();
        due.sort_unstable_by_key(|&(order, coord)| (order, coord.0.to_array()));
        soaking.pace = due.len() as f32 / PASS_SECONDS;
        soaking.owed = 0.0;
        soaking.pass = due.into_iter().map(|(_, coord)| coord).collect();
        soaking.passing = now;
    }
    let mut due = Vec::new();
    while due.len() < LOADED_PER_TICK
        && let Some(coord) = soaking.loaded.pop_front()
    {
        if stale(&cells, coord) {
            due.push(coord);
        }
    }
    soaking.owed += soaking.pace * time.delta_secs();
    let share = (soaking.owed as usize).min(soaking.pass.len());
    soaking.owed -= share as f32;
    due.extend(soaking.pass.drain(..share));

    for coord in due {
        // (One whose neighbours have gone waits for them to load again.)
        let gone = |entity| waiting.contains(entity);
        if map.get(coord).is_none_or(gone) || !stale(&cells, coord) {
            continue;
        }
        let mut land = Land {
            coord,
            climate,
            fluid,
            content: &content,
            map: &map,
            lights: &lights,
            patches: soaking.patches.as_ref(),
            cells: &mut cells,
            wake: &mut rainfall.wake,
        };
        if let Some((rained, dried)) = land.go_over(now) {
            stats.rained += rained;
            stats.evaporated += dried;
        } else if !soaking.cut_short.contains(&coord) {
            soaking.cut_short.push(coord);
        }
    }
}

/// A chunk being gone over.
struct Land<'a, 'w, 's, 'lw, 'ls> {
    coord: ChunkCoord,
    climate: &'a Climate,
    fluid: &'a Fluid,
    content: &'a Content,
    map: &'a ChunkMap,
    lights: &'a Query<'lw, 'ls, &'static ChunkLight>,
    patches: Option<&'a Patches>,
    cells: &'a mut WorldCells<'w, 's>,
    wake: &'a mut Vec<IVec3>,
}

impl Land<'_, '_, '_, '_, '_> {
    /// Leaves the rain in the chunk that it hasn't had of `now`, and takes
    /// what has dried up. Returns how much it left and took; none, doing
    /// nothing, if it can't tell yet what's a hollow
    /// ([`HollowSearch::cut_short`]).
    fn go_over(&mut self, now: RainHad) -> Option<(u64, u64)> {
        let chunk = self.cells.voxels.chunk(self.coord)?;
        let before = chunk.rain;
        // Rain lies on what's solid, not in it.
        let solid = (chunk.voxels().uniform())
            .is_some_and(|block| self.content.state(block).fluid_room == 0);
        // (More than now, in a chunk saved after the world last was.)
        let more_risen = now.risen > before.risen;
        let (mut leaves, mut dries) = (Vec::new(), Vec::new());
        if !solid && (more_risen || before.spread != now.spread) {
            let layers: Vec<_> = rain_layers(&self.cells.voxels, self.coord).collect();
            let mut hollows = HollowSearch::new(self.climate.hollows.map_or(0, |h| h.floor));
            let origin = self.coord.origin();
            let size = CHUNK_SIZE as i32;
            for column in (0..size).flat_map(|z| (0..size).map(move |x| IVec2::new(x, z))) {
                let column = origin.xz() + column;
                let from = (self.patches).map_or(u8::MAX, |patches| patches.from(column));
                let (was, is) = (from <= before.spread, from <= now.spread);
                if was == is && !more_risen {
                    continue;
                }
                let Some(pos) = self.lies(column, &layers) else {
                    continue;
                };
                let wetter = is && !was;
                if more_risen || wetter {
                    let more = self.more(pos, [before.risen, now.risen], wetter, &mut hollows);
                    leaves.extend((more > 0).then_some((pos, more)));
                }
                if was && !is {
                    dries.push(pos);
                }
            }
            if hollows.cut_short {
                return None;
            }
        }
        self.cells.voxels.had_rain(self.coord, now);
        let left = leaves.iter().map(|&(_, more)| u64::from(more)).sum();
        for (pos, more) in leaves {
            self.leave(pos, more);
        }
        let dried = dries.into_iter().map(|pos| u64::from(self.dry(pos))).sum();
        Some((left, dried))
    }

    /// The voxel of this chunk that rain on `column` would lie in, if it's
    /// in it.
    fn lies(&self, column: IVec2, layers: &[i32]) -> Option<IVec3> {
        let size = CHUNK_SIZE as i32;
        let bottom = self.coord.origin().y;
        let heights = (layers.iter())
            .flat_map(|layer| (layer * size..(layer + 1) * size).rev())
            // The ground under a chunk's lowest voxels is in the one below.
            .chain([bottom - 1]);
        let voxels = &self.cells.voxels;
        let landed = landing(column, heights, self.content, self.map, self.lights, voxels)?;
        let pos = lies_on(landed, self.climate.fluid, voxels);
        (ChunkCoord::split(pos).0 == self.coord).then_some(pos)
    }

    /// How much more rain lies at `pos`: in a hollow, what has fallen since
    /// it had risen the first of `risen` steps, up to the second; on level
    /// ground, a puddle, if there's one now (`wetter`).
    fn more(&self, pos: IVec3, risen: [u32; 2], wetter: bool, hollows: &mut HollowSearch) -> u16 {
        if intercepts(self.content, &self.cells.voxels, pos - IVec3::Y) {
            return 0;
        }
        let kind = self.climate.fluid;
        let held = u32::from(self.cells.voxels.fluid_amount(pos));
        let film = u32::from(self.fluid.film);
        let more = match rest(&Loaded(self.cells), kind, pos, hollows) {
            Some(Rest::Hollow) => {
                let depth = u32::from(self.climate.hollows.map_or(0, |hollows| hollows.depth));
                let [before, now] = risen.map(|steps| steps.saturating_mul(film));
                // Its first depth's worth, whatever it holds: some may have
                // flowed in from a part of it that had its share sooner.
                let first = now.min(depth).saturating_sub(before);
                // And what it lacks of that since, if somebody took it.
                let since = now.saturating_sub(before) - first;
                let more = first + since.min(depth.saturating_sub(held + first));
                let more = more.min(self.share(pos, depth, hollows));
                // Where nothing flows, no more than this voxel lacks itself.
                match self.cells.cell(pos) {
                    Some(_) => more,
                    None => more.min(depth.saturating_sub(held)),
                }
            }
            Some(Rest::Film) if wetter => film.saturating_sub(1).saturating_sub(held),
            _ => 0,
        };
        // (Where it would react, drops land: see `rain`.)
        if more == 0 || self.reacts(pos) {
            return 0;
        }
        more.min(u32::from(FULL_FLUID).saturating_sub(held)) as u16
    }

    /// The most that each voxel of this chunk in the hollow at `pos` may be
    /// given: an even share of what fills the whole of it to `depth`.
    fn share(&self, pos: IVec3, depth: u32, hollows: &HollowSearch) -> u32 {
        let Some(hollow) = hollows.at(pos) else {
            return 0;
        };
        let here = |&&at: &&IVec3| ChunkCoord::split(at).0 == self.coord;
        let here = hollow.floor.iter().filter(here).count() as u32;
        let lacks = (depth * hollow.floor.len() as u32).saturating_sub(hollow.held);
        lacks / here.max(1)
    }

    /// Leaves `more` rain at `pos`.
    fn leave(&mut self, pos: IVec3, more: u16) {
        let amount = self.cells.voxels.fluid_amount(pos) + more;
        let fluid = VoxelFluid::of(self.climate.fluid, amount);
        self.cells.voxels.rain_fluid(pos, fluid);
        // Level already, but in a hollow somebody took from, or part of
        // which is in a chunk not gone over yet.
        if amount >= self.fluid.film && self.cells.cell(pos).is_some() {
            self.wake.push(pos);
        }
    }

    /// Takes the puddle at `pos`, dried up, if there's one: a film, not the
    /// top of a pond. Returns how much.
    fn dry(&mut self, pos: IVec3) -> u16 {
        let kind = self.climate.fluid;
        let voxels = &mut self.cells.voxels;
        let is = |pos| (voxels.get_with_fluid(pos)?.1).filter(|fluid| fluid.kind == kind);
        let film = is(pos).filter(|fluid| fluid.amount < self.fluid.film);
        match film {
            Some(film) if is(pos - IVec3::Y).is_none() => {
                voxels.rain_fluid(pos, None);
                film.amount
            }
            _ => 0,
        }
    }

    /// Whether the rain at `pos` would touch a fluid it reacts with.
    fn reacts(&self, pos: IVec3) -> bool {
        touches_reacting(&Loaded(self.cells), self.climate.fluid, pos)
    }
}

/// The loaded world, chunks out of the simulation's reach and all: rain
/// lies in them as anywhere.
struct Loaded<'a, 'w, 's>(&'a WorldCells<'w, 's>);

impl CellView for Loaded<'_, '_, '_> {
    fn cell(&self, pos: IVec3) -> Option<Cell> {
        let (state, fluid) = self.0.voxels.get_with_fluid(pos)?;
        Some(super::cell_of(&self.0.content, state, fluid))
    }

    fn reaction(&self, a: BlockState, b: BlockState) -> Option<Reaction> {
        self.0.reaction(a, b)
    }
}

/// Where rain that lands on the voxel at `landed` lies: in it, if there's
/// room there with some of the same fluid (a puddle), or else over it.
pub(super) fn lies_on(landed: IVec3, kind: BlockState, voxels: &Voxels) -> IVec3 {
    let in_it = (voxels.fluid_amount(landed) > 0)
        && (voxels.room_for(landed, kind)).is_some_and(|room| room > 0);
    if in_it { landed } else { landed + IVec3::Y }
}

/// Whether `kind` at `pos` would touch a fluid it reacts with.
pub(super) fn touches_reacting(cells: &impl CellView, kind: BlockState, pos: IVec3) -> bool {
    AROUND.iter().any(|&offset| {
        matches!(
            cells.cell(pos + offset),
            Some(Cell::Fluid(other, ..)) if cells.reaction(kind, other).is_some()
        )
    })
}

#[cfg(test)]
mod tests;
