//! Rain on fluids it reacts with (lava): while it's raining
//! (`weather::Weather`), drops of the planet's rain fluid (`weather` in its
//! `planets/` file, a `Climate`) fall around each player, as much as its
//! `rate` and the rain's strength say, and those that touch one land and
//! react with it, however little there is of it. That's fluid made from
//! nothing, so it's counted ([`FluidStats::rained`]). The rest are let go,
//! made and counted nowhere: what rain leaves lying on the land is
//! [`soak`](super::soak)'s.
//!
//! They fall only within [`RainSettings::radius`] of a player (as hard
//! where two players' squares overlap as anywhere), a drop
//! ([`RainSettings::drop`]) at a time on a column picked at random, and
//! never more than [`MAX_DROPS_PER_TICK`] a tick.
//!
//! A drop lands on the highest voxel in its column that isn't empty air
//! (or, where it is, on the voxel above it) under open sky: the voxel
//! above the first thing in the column has full sky light. It falls
//! through what nothing collides with (a torch, a tuft) and through
//! leaves, onto the ground under them. Only loaded chunks are
//! searched, from a few chunks above the player down to well below it.

use bevy::prelude::*;

use super::{
    FluidStats, WorldCells,
    flow::CellView,
    soak::{lies_on, touches_reacting},
};
use defaria_core::{
    content::{BlockState, Content, FULL_FLUID, MAX_LIGHT},
    fluid::FluidView,
    light::{ChunkLight, SKY},
    perlin::splitmix64,
    player::Player,
    weather::Weather,
    world::{CHUNK_SIZE, ChunkCoord, ChunkMap, VoxelFluid, Voxels},
};

/// The most drops that land in one fixed tick, all players together.
pub const MAX_DROPS_PER_TICK: usize = 64;
/// How many chunks above a player's a drop's column is searched from.
pub(super) const CHUNKS_ABOVE: i32 = 8;
/// How many chunks below a player's it's searched down to.
const CHUNKS_BELOW: i32 = 24;

/// Where and how rain lands.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
#[reflect(Resource)]
pub struct RainSettings {
    /// How far from a player, in blocks along each axis, drops land: the
    /// square of columns twice this plus one across.
    pub radius: i32,
    /// How much a drop is, in thousandths of a block.
    pub drop: u16,
}

impl Default for RainSettings {
    fn default() -> Self {
        Self {
            radius: 48,
            drop: 50,
        }
    }
}

/// The drops owed, carried over between ticks, and the dice that pick
/// where they land.
#[derive(Resource, Debug)]
pub struct Rainfall {
    owed: f64,
    dice: u64,
    /// Where rain has landed on a fluid it reacts with, or raised a
    /// hollow's, for [`wake_rained`] to wake flow around.
    pub(super) wake: Vec<IVec3>,
}

impl Default for Rainfall {
    fn default() -> Self {
        Self {
            owed: 0.0,
            dice: 0x4a1f_d40b,
            wake: Vec::new(),
        }
    }
}

impl Rainfall {
    /// A number from `0` to `below - 1`.
    fn pick(&mut self, below: i32) -> i32 {
        (splitmix64(&mut self.dice) % below.max(1) as u64) as i32
    }
}

/// Drops the rain owed since the last tick around each player.
pub(super) fn rain(
    time: Res<Time>,
    weather: Option<Res<Weather>>,
    settings: Res<RainSettings>,
    mut rainfall: ResMut<Rainfall>,
    mut stats: ResMut<FluidStats>,
    players: Query<&defaria_core::physics::Body, With<Player>>,
    content: Res<Content>,
    map: Res<ChunkMap>,
    lights: Query<&ChunkLight>,
    // (Chunks out of the simulation's reach aren't loaded to these, so no
    // rain stays there: it couldn't flow.)
    mut cells: WorldCells,
) {
    let Some(rain) = weather
        .map(|weather| weather.rain)
        .filter(|rain| *rain > 0.0)
    else {
        rainfall.owed = 0.0;
        return;
    };
    let Some(planet) = content.planet() else {
        return;
    };
    let Some(climate) = planet.weather.as_ref() else {
        return;
    };
    let across = settings.radius * 2 + 1;
    let columns = f64::from(across) * f64::from(across);
    // Drops a second around one player.
    let per_player = climate.rate * f64::from(rain) * columns * f64::from(FULL_FLUID)
        / f64::from(settings.drop.max(1));
    let around: Vec<IVec3> = players
        .iter()
        .map(|body| body.position.floor().as_ivec3())
        .collect();
    if around.is_empty() {
        return;
    }
    rainfall.owed += per_player * around.len() as f64 * time.delta_secs_f64();
    let due = rainfall.owed.floor();
    rainfall.owed -= due;
    // Past the most a tick drops, the rest is let go rather than owed,
    // so a long frame doesn't bring a downpour after it.
    for _ in 0..(due as usize).min(MAX_DROPS_PER_TICK) {
        let which = rainfall.pick(around.len() as i32) as usize;
        let player = around[which];
        let column = IVec2::new(
            player.x - settings.radius + rainfall.pick(across),
            player.z - settings.radius + rainfall.pick(across),
        );
        // Where players' squares overlap, only the first's drops land,
        // so rain falls as hard however many players stand together.
        let earlier = around[..which]
            .iter()
            .any(|other| (column - other.xz()).abs().max_element() <= settings.radius);
        if earlier {
            continue;
        }
        let near = player.y.div_euclid(CHUNK_SIZE as i32);
        let Some(landed) = landing(
            column,
            searched(column, near, &map),
            &content,
            &map,
            &lights,
            &cells.voxels,
        ) else {
            continue;
        };
        if super::soak::intercepts(&content, &cells.voxels, landed) {
            continue;
        }
        stats.rained += u64::from(fall_onto(
            &mut cells,
            landed,
            climate.fluid,
            settings.drop,
            &mut rainfall.wake,
        ));
    }
}

/// The heights a drop on `column` falls through near chunk height `near`,
/// from the highest chunk loaded there.
fn searched(column: IVec2, near: i32, map: &ChunkMap) -> impl Iterator<Item = i32> + use<> {
    let size = CHUNK_SIZE as i32;
    let chunk = column.div_euclid(IVec2::splat(size));
    let top = (near - CHUNKS_BELOW..=near + CHUNKS_ABOVE)
        .rev()
        .find(|&y| {
            map.get(ChunkCoord(IVec3::new(chunk.x, y, chunk.y)))
                .is_some()
        });
    let bottom = (near - CHUNKS_BELOW) * size;
    top.into_iter()
        .flat_map(move |top| (bottom..(top + 1) * size).rev())
}

/// Puts a drop, `amount` of `kind`, on the voxel at `landed`, if it touches
/// a fluid it reacts with there. Returns how much of it landed. It's
/// written as flow writes, so the chunks it's drawn in are redrawn and
/// resent within flow's budget, not at once, and flow is woken around it
/// (`wake`, by [`wake_rained`]) to react.
fn fall_onto(
    cells: &mut WorldCells,
    landed: IVec3,
    kind: BlockState,
    amount: u16,
    wake: &mut Vec<IVec3>,
) -> u16 {
    let pos = lies_on(landed, kind, &cells.voxels);
    // (Out of the simulation's reach, it couldn't react.)
    if cells.cell(pos).is_none() || !touches_reacting(&*cells, kind, pos) {
        return 0;
    }
    let held = cells.voxels.fluid_amount(pos);
    let added = amount.min(cells.voxels.room_for(pos, kind).unwrap_or(0));
    if added > 0 {
        let fluid = VoxelFluid::of(kind, held + added);
        cells.voxels.flow_fluid(pos, fluid);
        wake.push(pos);
    }
    added
}

/// Wakes flow around where rain made fluid that can move.
pub(super) fn wake_rained(
    mut rainfall: ResMut<Rainfall>,
    mut sim: ResMut<super::FluidSim>,
    cells: FluidView,
) {
    if rainfall.wake.is_empty() {
        return;
    }
    let cells = cells.reader();
    for pos in rainfall.wake.drain(..) {
        sim.sim.wake_around(&cells, pos);
    }
}

/// Where a drop on `column` lands, falling through the voxels at
/// `heights`, from the highest: the first that isn't empty air and doesn't
/// let rain through, if the first thing it meets from above (that or what
/// it fell through) has full sky light above it. Rain falls through what
/// nothing collides with (a torch, a tuft) and through what dims light
/// without stopping it (leaves), so it lands on the ground under them.
/// None if one of them isn't loaded, or it's under something.
pub(super) fn landing(
    column: IVec2,
    heights: impl IntoIterator<Item = i32>,
    content: &Content,
    map: &ChunkMap,
    lights: &Query<&ChunkLight>,
    voxels: &Voxels,
) -> Option<IVec3> {
    let open_sky = |pos: IVec3| {
        let (coord, local) = ChunkCoord::split(pos);
        map.get(coord)
            .and_then(|entity| lights.get(entity).ok())
            .is_some_and(|light| light.at(local).get(SKY) == MAX_LIGHT)
    };
    let mut met = false;
    for y in heights {
        let pos = IVec3::new(column.x, y, column.y);
        let (block, fluid) = voxels.get_with_fluid(pos)?;
        if block == BlockState::AIR && fluid.is_none() {
            continue;
        }
        // The first thing in the column must be under open sky.
        if !met && !open_sky(pos + IVec3::Y) {
            return None;
        }
        met = true;
        let state = content.state(block);
        if fluid.is_some() || !(state.collision.is_empty() || state.light_filter > 0) {
            return Some(pos);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::fluid::{
        FluidSettings, FluidSim, LoadedToWake, SeaBalance, note_loaded_chunks, run_flow,
        wake_around_edits, wake_loaded_chunks,
    };
    use defaria_core::{
        content::{Climate, RainLook, block, fixture},
        light::Light,
        testing::{chunk_app, insert_chunk},
        world::Chunk,
    };

    /// Water raining at 0.01 blocks a second a column, as hard as it
    /// goes.
    fn content() -> Content {
        let mut content = fixture().clone();
        content.planets.first_mut().unwrap().weather = Some(Climate {
            fluid: block("water"),
            rate: 0.01,
            dry: 20..=40,
            wet: 20..=40,
            strength: 1.0..=1.0,
            gloom: 0.0,
            sound: None,
            puddles: None,
            hollows: None,
            look: RainLook::default(),
            variants: vec![],
        });
        content
    }

    /// Flow and rain alone, raining `rain` hard on a player at `player`,
    /// within `radius`.
    fn app(strength: f32, player: IVec3, radius: i32) -> App {
        let mut app = chunk_app(content(), Duration::from_millis(50));
        app.insert_resource(Weather {
            kind: None,
            rain: strength,
            until: None,
        })
        .insert_resource(RainSettings { radius, drop: 50 })
        .init_resource::<Rainfall>()
        .init_resource::<FluidSettings>()
        .init_resource::<FluidStats>()
        .init_resource::<FluidSim>()
        .init_resource::<SeaBalance>()
        .init_resource::<LoadedToWake>()
        .add_systems(
            Update,
            (wake_around_edits, note_loaded_chunks, wake_loaded_chunks).chain(),
        )
        .add_systems(FixedUpdate, (super::rain, wake_rained, run_flow).chain());
        app.world_mut().spawn(defaria_core::player::player(
            player.as_dvec3() + 0.5,
            default(),
        ));
        app
    }

    fn run(app: &mut App, seconds: f32) {
        for _ in 0..(seconds / 0.05) as usize {
            app.update();
        }
    }

    /// A stone floor at y 0, lit by the full sky above it but for the
    /// `roofed` columns, which have a stone roof at y 5; and a hollow,
    /// three by three and two deep, at `hollow`'s middle, if any.
    fn floor(roofed: &[IVec2], hollow: Option<IVec2>) -> (Chunk, ChunkLight) {
        let mut chunk = Chunk::filled(BlockState::AIR);
        let mut light = ChunkLight::default();
        for x in 0..16 {
            for z in 0..16 {
                for y in 0..=2 {
                    chunk.set(x, y, z, block("stone"));
                }
                for y in 3..16 {
                    light.set_at(
                        IVec3::new(x as i32, y, z as i32),
                        Light::new(MAX_LIGHT, [0; 3]),
                    );
                }
            }
        }
        for column in roofed {
            chunk.set(column.x as usize, 5, column.y as usize, block("stone"));
            for y in 3..5 {
                light.set_at(
                    IVec3::new(column.x, y, column.y),
                    Light::new(MAX_LIGHT - 1, [0; 3]),
                );
            }
        }
        if let Some(middle) = hollow {
            for x in middle.x - 1..=middle.x + 1 {
                for z in middle.y - 1..=middle.y + 1 {
                    for y in 1..=2i32 {
                        chunk.set(x as usize, y as usize, z as usize, BlockState::AIR);
                        light.set_at(IVec3::new(x, y, z), Light::new(MAX_LIGHT, [0; 3]));
                    }
                }
            }
        }
        (chunk, light)
    }

    /// The fluid in the chunk at the origin: its total, and the voxels
    /// holding any, by position.
    fn water(app: &App) -> (u64, Vec<(IVec3, u16)>) {
        let entity = app
            .world()
            .resource::<ChunkMap>()
            .get(ChunkCoord(IVec3::ZERO))
            .unwrap();
        let chunk = app.world().get::<Chunk>(entity).unwrap();
        let voxels: Vec<(IVec3, u16)> = chunk
            .fluids()
            .map(|(index, fluid)| (Chunk::position_of(index), fluid.amount))
            .collect();
        let total = voxels.iter().map(|(_, amount)| u64::from(*amount)).sum();
        (total, voxels)
    }

    fn rained(app: &App) -> u64 {
        app.world().resource::<FluidStats>().rained
    }

    /// The first drop on lava reacts with it, though it's thinner than a
    /// film: it boils off, turning the lava to stone.
    #[test]
    fn the_first_drop_on_lava_reacts() {
        // On one column, a drop every five seconds.
        let pool = IVec3::new(8, 2, 8);
        let mut app = app(1.0, IVec3::new(8, 3, 8), 0);
        let (mut chunk, light) = floor(&[], None);
        chunk.set(8, 2, 8, BlockState::AIR);
        chunk.fill_fluid_at(pool, block("lava"));
        insert_chunk(&mut app, IVec3::ZERO, (chunk, light));
        run(&mut app, 7.0);
        assert_eq!(rained(&app), 50, "one drop");
        assert_eq!(water(&app), (0, vec![]), "no water, and no lava");
        let stats = app.world().resource::<FluidStats>();
        assert_eq!(stats.reacted, u64::from(FULL_FLUID) + 50);
        let entity = app
            .world()
            .resource::<ChunkMap>()
            .get(ChunkCoord(IVec3::ZERO));
        let chunk = app.world().get::<Chunk>(entity.unwrap()).unwrap();
        assert_eq!(chunk.at(pool), block("stone"));
    }

    /// Rain lands nowhere in chunks out of the simulation's reach, not even
    /// on lava, which couldn't cool, nor beside lava that's in reach.
    #[test]
    fn no_rain_lands_in_frozen_chunks() {
        for frozen in [IVec3::ZERO, IVec3::X] {
            let mut app = app(1.0, IVec3::new(16, 3, 8), 7);
            app.insert_resource(crate::simulation::FrozenChunks::of([frozen]));
            // A row of lava along the first's edge with the second, walled
            // in on its own side.
            let (mut chunk, light) = floor(&[], None);
            for z in 0..16 {
                chunk.set(14, 3, z, block("stone"));
                chunk.fill_fluid_at(IVec3::new(15, 3, z as i32), block("lava"));
            }
            insert_chunk(&mut app, IVec3::ZERO, (chunk, light));
            insert_chunk(&mut app, IVec3::X, floor(&[], None));
            let held = |app: &App| -> Vec<_> {
                let entity = app.world().resource::<ChunkMap>().get(ChunkCoord(frozen));
                let chunk = app.world().get::<Chunk>(entity.unwrap()).unwrap();
                chunk.fluids().collect()
            };
            let before = held(&app);
            run(&mut app, 5.0);
            assert_eq!(held(&app), before, "{frozen}");
            // (On the lava, if that's in reach.)
            assert_eq!(rained(&app) > 0, frozen == IVec3::X);
        }
    }
}
