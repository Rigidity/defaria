//! Rain: while it's raining (`weather::Weather`), drops of the planet's
//! rain fluid (`weather` in its `planets/` file, a `Climate`) land on
//! the ground under open sky around each player, as much as its `rate`
//! and the rain's strength say. That's fluid made from nothing, so it's
//! counted ([`FluidStats::rained`]), as evaporation counts what it takes.
//!
//! A drop stays only where it would come to rest (see [`puddle`]): as a
//! film on level ground, too thin to spread, or in a hollow, which fills to
//! its brim. What lands anywhere else (a slope, beside an
//! edge, a pond, the sea), and what a film or a hollow has no more room
//! for, is let go, made and counted nowhere: it soaks into the ground. So
//! rain leaves almost nothing for flow to do, however hard and long it
//! rains.
//!
//! Rain falls only within [`RainSettings::radius`] of a player (as hard
//! where two players' squares overlap as anywhere), a drop
//! ([`RainSettings::drop`]) at a time on a column picked at random, and
//! never more than [`MAX_DROPS_PER_TICK`] a tick.
//!
//! A drop lands on the highest voxel in its column that isn't empty air
//! (or, where it is, on the voxel above it) under open sky: the voxel
//! above the first thing in the column has full sky light. It falls
//! through what nothing collides with (a torch, a tuft) and through
//! leaves, onto the ground under them. On a fluid it reacts with (lava),
//! it lands however little there is of it. Only loaded chunks are
//! searched, from a few chunks above the player down to well below it.

use bevy::prelude::*;

use super::{
    FluidStats, WorldCells,
    flow::{AROUND, CellView},
    puddle::{self, Rest},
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
const CHUNKS_ABOVE: i32 = 8;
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
    /// Where rain has landed on a fluid it reacts with, or made a hollow's
    /// fluid deep enough to level, for [`wake_rained`] to wake flow around.
    wake: Vec<IVec3>,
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
    players: Query<&Transform, With<Player>>,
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
    let Some(climate) = planet.weather.clone() else {
        return;
    };
    let across = settings.radius * 2 + 1;
    let columns = f64::from(across) * f64::from(across);
    // Drops a second around one player.
    let per_player = climate.rate * f64::from(rain) * columns * f64::from(FULL_FLUID)
        / f64::from(settings.drop.max(1));
    let around: Vec<IVec3> = players
        .iter()
        .map(|transform| transform.translation.floor().as_ivec3())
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
        let Some(landing) = landing(column, player.y, &content, &map, &lights, &cells.voxels)
        else {
            continue;
        };
        let landed = fall_onto(
            &mut cells,
            &content,
            landing,
            climate.fluid,
            settings.drop,
            &mut rainfall.wake,
        );
        stats.rained += u64::from(landed);
    }
}

/// Puts a drop, `amount` of `kind`, where it lands: on whatever's in the
/// voxel at `landing`, as much of it as stays there (see [`puddle`]).
/// Returns how much that is. It's written as flow writes, so the chunks
/// it's drawn in are redrawn and resent within flow's budget, not at once.
/// Flow is woken around it (`wake`, by [`wake_rained`]) only if it has
/// something to do: it's in a hollow, deep enough to level, or touches a
/// fluid it reacts with (lava).
fn fall_onto(
    cells: &mut WorldCells,
    content: &Content,
    landing: IVec3,
    kind: BlockState,
    amount: u16,
    wake: &mut Vec<IVec3>,
) -> u16 {
    // Into what's there, if it has room for rain (a puddle), or onto it (the
    // ground, or a puddle in a hollow that's full to the voxel's top).
    let has_room = |pos: IVec3| {
        cells
            .voxels
            .room_for(pos, kind)
            .is_some_and(|room| room > 0)
    };
    let pos = if has_room(landing) {
        landing
    } else {
        landing + IVec3::Y
    };
    // Out of the simulation's reach, it couldn't react or level.
    if cells.cell(pos).is_none() {
        return 0;
    }
    let fluid_at = |pos| Some(cells.voxels.get_with_fluid(pos)?.1?.kind);
    let reacts = AROUND
        .iter()
        .filter_map(|&offset| fluid_at(pos + offset))
        .any(|other| content.reaction(kind, other).is_some());
    let film = (content.state(kind).fluid.as_ref()).map_or(0, |fluid| fluid.film);
    let held = cells.voxels.fluid_amount(pos);
    let most = if reacts {
        FULL_FLUID
    } else {
        match puddle::rest(&*cells, kind, pos) {
            Some(Rest::Hollow) => FULL_FLUID,
            // Once, so the films of a sheet are all as deep, and lie still
            // beside each other too.
            Some(Rest::Film) if held == 0 => film.saturating_sub(1),
            Some(Rest::Film) => 0,
            None => 0,
        }
    };
    let added = amount
        .min(most.saturating_sub(held))
        .min(cells.voxels.room_for(pos, kind).unwrap_or(0));
    if added == 0 {
        return 0;
    }
    let on_its_own = fluid_at(pos - IVec3::Y) == Some(kind);
    cells
        .voxels
        .flow_fluid(pos, VoxelFluid::of(kind, held + added));
    if reacts || held + added >= film || on_its_own {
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

/// Where a drop on `column` lands: the highest voxel in it that isn't
/// empty air and doesn't let rain through, if the first thing it meets
/// from above (that or what it fell through) has full sky light above
/// it. Rain falls through what nothing collides with (a torch, a tuft)
/// and through what dims light without stopping it (leaves), so it
/// lands on the ground under them. None if the column isn't loaded near
/// `height`, or is under something.
fn landing(
    column: IVec2,
    height: i32,
    content: &Content,
    map: &ChunkMap,
    lights: &Query<&ChunkLight>,
    voxels: &Voxels,
) -> Option<IVec3> {
    let size = CHUNK_SIZE as i32;
    let near = height.div_euclid(size);
    let chunk_of =
        |y: i32| ChunkCoord(IVec3::new(column.x, y, column.y).div_euclid(IVec3::splat(size)));
    let top = (near - CHUNKS_BELOW..=near + CHUNKS_ABOVE)
        .rev()
        .find(|&y| map.get(chunk_of(y * size)).is_some())?;
    let open_sky = |pos: IVec3| {
        let (coord, local) = ChunkCoord::split(pos);
        map.get(coord)
            .and_then(|entity| lights.get(entity).ok())
            .is_some_and(|light| light.at(local).get(SKY) == MAX_LIGHT)
    };
    let bottom = (near - CHUNKS_BELOW) * size;
    let mut met = false;
    let mut y = top * size + size - 1;
    while y >= bottom {
        let pos = IVec3::new(column.x, y, column.y);
        let (block, fluid) = voxels.get_with_fluid(pos)?;
        if block != BlockState::AIR || fluid.is_some() {
            // The first thing in the column must be under open sky.
            if !met && !open_sky(pos + IVec3::Y) {
                return None;
            }
            met = true;
            let state = content.state(block);
            let lets_through =
                fluid.is_none() && (state.collision.is_empty() || state.light_filter > 0);
            if !lets_through {
                return Some(pos);
            }
        }
        y -= 1;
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
            look: RainLook::default(),
        });
        content
    }

    /// Flow and rain alone, raining `rain` hard on a player at `player`,
    /// within `radius`.
    fn app(strength: f32, player: IVec3, radius: i32) -> App {
        let mut app = chunk_app(content(), Duration::from_millis(50));
        app.insert_resource(Weather {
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
        app.world_mut().spawn((
            Player::default(),
            Transform::from_translation(player.as_vec3() + 0.5),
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

    /// Rain lands on the floor under open sky, a film at the most, and every
    /// drop of it that stays is counted.
    #[test]
    fn rain_adds_counted_water() {
        let mut app = app(1.0, IVec3::new(8, 3, 8), 4);
        insert_chunk(&mut app, IVec3::ZERO, floor(&[], None));
        run(&mut app, 5.0);
        let (total, voxels) = water(&app);
        // 0.01 a second on each of 81 columns, for about 5 seconds, less
        // what fell on a column that had its film already.
        assert!((2000..=4000).contains(&total), "{total}");
        assert_eq!(total, rained(&app));
        for (pos, amount) in &voxels {
            assert_eq!(pos.y, 3, "on the floor: {pos}");
            // Around the player, and no further: a film doesn't spread.
            assert!(
                (4..=12).contains(&pos.x) && (4..=12).contains(&pos.z),
                "{pos}"
            );
            assert!(*amount < film(), "{amount} at {pos}");
        }
    }

    /// How thick the fixture's water has to be to spread.
    fn film() -> u16 {
        let water = fixture().state(block("water"));
        water.fluid.as_ref().unwrap().film
    }

    /// Rain on a hillside (steps a block high, some wide enough to hold a
    /// film) never gives flow anything to do, however long it falls, and
    /// stays only on the wide steps, back from their edges.
    #[test]
    fn rain_on_a_hillside_never_flows() {
        let mut chunk = Chunk::filled(BlockState::AIR);
        let mut light = ChunkLight::default();
        // Steps down towards the east: a wide one, then narrow ones.
        let height = |x: i32| if x < 8 { 8 } else { 8 - (x - 6) / 2 };
        for x in 0..16 {
            for z in 0..16 {
                for y in 0..16 {
                    let at = IVec3::new(x, y, z);
                    if y <= height(x) {
                        chunk.set(x as usize, y as usize, z as usize, block("stone"));
                    } else {
                        light.set_at(at, Light::new(MAX_LIGHT, [0; 3]));
                    }
                }
            }
        }
        let mut app = app(1.0, IVec3::new(8, 9, 8), 7);
        insert_chunk(&mut app, IVec3::ZERO, (chunk, light));
        for second in 0..60 {
            run(&mut app, 1.0);
            let active = app.world().resource::<FluidSim>().sim.active();
            assert_eq!(active, 0, "after {second} seconds");
        }
        let (total, voxels) = water(&app);
        assert!(total > 0);
        assert_eq!(total, rained(&app));
        for (pos, amount) in voxels {
            assert!(pos.y == 9 && pos.x < 6, "back from the edge: {pos}");
            assert!(amount < film(), "{amount} at {pos}");
        }
    }

    /// No rain lands under a roof, or when it isn't raining, or on a
    /// planet where it never does.
    #[test]
    fn rain_falls_only_from_open_sky() {
        let roof: Vec<IVec2> = (0..16)
            .flat_map(|x| (0..16).map(move |z| IVec2::new(x, z)))
            .collect();
        let mut app = app(1.0, IVec3::new(8, 3, 8), 4);
        insert_chunk(&mut app, IVec3::ZERO, floor(&roof, None));
        run(&mut app, 3.0);
        // On the roof, but never under it.
        let (_, voxels) = water(&app);
        assert!(voxels.iter().all(|(pos, _)| pos.y == 6), "{voxels:?}");
        assert!(rained(&app) > 0);

        let mut dry = app_with_floor(0.0);
        run(&mut dry, 3.0);
        assert_eq!(rained(&dry), 0);

        let mut never = app_with_floor(1.0);
        never
            .world_mut()
            .resource_mut::<Content>()
            .planets
            .first_mut()
            .unwrap()
            .weather = None;
        run(&mut never, 3.0);
        assert_eq!(rained(&never), 0);
    }

    fn app_with_floor(strength: f32) -> App {
        let mut app = app(strength, IVec3::new(8, 3, 8), 4);
        insert_chunk(&mut app, IVec3::ZERO, floor(&[], None));
        app
    }

    /// Rain falling into a hollow collects there: the drops add up until
    /// there's enough to spread, and the puddle levels across its floor.
    #[test]
    fn rain_fills_a_hollow() {
        let middle = IVec2::new(8, 8);
        let mut app = app(1.0, IVec3::new(8, 3, 8), 1);
        insert_chunk(&mut app, IVec3::ZERO, floor(&[], Some(middle)));
        // 0.01 a second on 9 columns: a ninth of a block deep in about
        // 11 seconds, over the hollow's floor.
        run(&mut app, 30.0);
        let (total, voxels) = water(&app);
        assert_eq!(total, rained(&app));
        assert!(total > 2000, "{total}");
        let floor: Vec<u16> = voxels
            .iter()
            .filter(|(pos, _)| pos.y == 1)
            .map(|(_, amount)| *amount)
            .collect();
        assert_eq!(floor.len(), 9, "the whole floor is wet: {voxels:?}");
        let (low, high) = (floor.iter().min().unwrap(), floor.iter().max().unwrap());
        assert!(high - low <= 60, "level: {floor:?}");
        // It all stayed in the hollow.
        assert!(voxels.iter().all(|(pos, _)| pos.y <= 2), "{voxels:?}");
    }

    /// A hollow whose floor is under water already fills on, level, to its
    /// brim, and no further: then the rain on it is let go.
    #[test]
    fn a_hollow_fills_to_its_brim() {
        let middle = IVec2::new(8, 8);
        let mut app = app(1.0, IVec3::new(8, 3, 8), 1);
        let (mut chunk, light) = floor(&[], Some(middle));
        for x in 7..=9 {
            for z in 7..=9 {
                chunk.fill_fluid_at(IVec3::new(x, 1, z), block("water"));
            }
        }
        insert_chunk(&mut app, IVec3::ZERO, (chunk, light));
        // A drop or two a column, none of them a film yet.
        run(&mut app, 4.0);
        let (_, voxels) = water(&app);
        let top: Vec<u16> = (voxels.iter().filter(|(pos, _)| pos.y == 2))
            .map(|(_, amount)| *amount)
            .collect();
        assert_eq!(top.len(), 9, "it spreads over the water: {voxels:?}");
        let (low, high) = (top.iter().min().unwrap(), top.iter().max().unwrap());
        assert!(high - low <= 60, "level, but for the last drop: {top:?}");

        // 9 blocks of room, at 0.09 a second, and as much again.
        run(&mut app, 200.0);
        let (total, voxels) = water(&app);
        assert!(voxels.iter().all(|(pos, _)| pos.y <= 2), "{voxels:?}");
        assert_eq!(total, 18 * u64::from(FULL_FLUID), "to the brim");
        assert_eq!(rained(&app), 9 * u64::from(FULL_FLUID));
        assert_eq!(app.world().resource::<FluidSim>().sim.active(), 0);
    }

    /// Rain lands nowhere in chunks out of the simulation's reach, not even
    /// on lava, which couldn't cool.
    #[test]
    fn no_rain_lands_in_a_frozen_chunk() {
        let (mut chunk, light) = floor(&[], None);
        for x in 4..8 {
            chunk.set(x, 2, 8, BlockState::AIR);
            chunk.fill_fluid_at(IVec3::new(x as i32, 2, 8), block("lava"));
        }
        let mut app = app(1.0, IVec3::new(8, 3, 8), 7);
        app.insert_resource(crate::simulation::FrozenChunks::of([IVec3::ZERO]));
        insert_chunk(&mut app, IVec3::ZERO, (chunk, light));
        run(&mut app, 5.0);
        assert_eq!(rained(&app), 0);
    }

    /// Rain on the sea, full water at its surface just under its level
    /// (12 on the fixture's planet), is let go.
    #[test]
    fn rain_on_the_sea_is_let_go() {
        let water = block("water");
        let mut chunk = Chunk::filled(BlockState::AIR);
        let mut light = ChunkLight::default();
        for x in 0..16 {
            for z in 0..16 {
                for y in 0..10 {
                    chunk.set(x, y, z, block("stone"));
                }
                for y in 10..12 {
                    chunk.fill_fluid_at(IVec3::new(x as i32, y, z as i32), water);
                }
                for y in 12..16 {
                    light.set_at(
                        IVec3::new(x as i32, y, z as i32),
                        Light::new(MAX_LIGHT, [0; 3]),
                    );
                }
            }
        }
        let mut app = app(1.0, IVec3::new(8, 12, 8), 4);
        insert_chunk(&mut app, IVec3::ZERO, (chunk, light));
        run(&mut app, 3.0);
        assert_eq!(rained(&app), 0);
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

    /// Rain falls through leaves and what nothing collides with (a
    /// daisy) to the ground, but not through glass.
    #[test]
    fn rain_falls_through_leaves_and_plants_but_not_glass() {
        let (mut chunk, light) = floor(&[], None);
        // A sheet of leaves over the west half, daisies under it and in
        // the east, and a glass roof over a quarter, big enough for films
        // to stay on its middle.
        for x in 0..16 {
            for z in 0..16 {
                chunk.set(x, 3, z, block("daisy"));
                if x < 8 {
                    chunk.set(x, 6, z, block("leaves"));
                }
                if x >= 8 && z >= 8 {
                    chunk.set(x, 6, z, block("glass"));
                }
            }
        }
        let mut app = app(1.0, IVec3::new(8, 3, 8), 7);
        insert_chunk(&mut app, IVec3::ZERO, (chunk, light));
        run(&mut app, 3.0);
        let (total, voxels) = water(&app);
        assert!(total > 0);
        assert_eq!(total, rained(&app));
        // On the ground under the leaves and daisies, and on the glass,
        // never on the leaves or under the glass.
        let on = |y: i32| voxels.iter().filter(move |(pos, _)| pos.y == y);
        assert!(on(3).any(|(pos, _)| pos.x < 8), "under the leaves");
        assert!(on(7).count() > 0, "on the glass");
        assert!(on(7).all(|(pos, _)| pos.x >= 8 && pos.z >= 8));
        assert!(voxels.iter().all(|(pos, _)| pos.y == 3 || pos.y == 7));
        assert!(
            !on(3).any(|(pos, _)| pos.x >= 8 && pos.z >= 8),
            "under the glass"
        );
    }

    /// Two players together get the rain one would: it doesn't fall
    /// twice as hard between them.
    #[test]
    fn rain_is_as_hard_however_many_stand_together() {
        let rained_with = |players: usize| {
            let mut app = app_with_floor(1.0);
            for _ in 1..players {
                app.world_mut().spawn((
                    Player::default(),
                    Transform::from_translation(Vec3::new(8.5, 3.5, 8.5)),
                ));
            }
            run(&mut app, 5.0);
            rained(&app)
        };
        let (one, two) = (rained_with(1), rained_with(2));
        assert!(one > 0);
        let ratio = two as f64 / one as f64;
        assert!((0.8..1.25).contains(&ratio), "{one} {two}");
    }
}
