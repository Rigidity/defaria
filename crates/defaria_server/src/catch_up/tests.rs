use std::{path::Path, time::Duration};

use bevy::{ecs::system::RunSystemOnce, time::TimeUpdateStrategy};

use super::*;
use crate::{
    block_entity::{BlockEntities, BlockEntityPlugin},
    connections::ConnectionsPlugin,
    machine::MachinePlugin,
    network::{NetworkClock, NetworkCorePlugin, energy::EnergyPlugin},
    recipe::RecipePlugin,
    testing::{HOME, move_loader, world_app},
};
use defaria_core::{
    block_entity::BlockEntityPart,
    content::{BlockState, ItemState, block, block_with, fixture},
    inventory::ItemStack,
    testing::temp_folder,
    world::{ChunkMap, Voxels},
};

/// Where the furnace goes, by [`HOME`].
const POS: IVec3 = IVec3::new(8, 40, 8);
/// Where the player goes, so the furnace's chunk unloads.
const FAR: Vec3 = Vec3::new(8.0, 40.0, -16.0 * 100.0);

fn app(folder: Option<&Path>, settings: CatchUpSettings) -> App {
    let mut app = world_app(fixture().clone())
        .plugins((
            BlockEntityPlugin,
            ConnectionsPlugin,
            NetworkCorePlugin,
            MachinePlugin,
            EnergyPlugin,
            RecipePlugin,
            CatchUpPlugin,
        ))
        .resource(settings)
        // A fixed step a frame, so no frame holds two network ticks and
        // a loaded run's ticks can be counted exactly.
        .resource(TimeUpdateStrategy::ManualDuration(Duration::from_micros(
            15_625,
        )))
        .folder(folder)
        .build();
    app.update();
    app
}

fn set(app: &mut App, voxels: &[(IVec3, BlockState)]) {
    let voxels = voxels.to_vec();
    app.world_mut()
        .run_system_once(move |mut world: Voxels| {
            for &(pos, state) in &voxels {
                assert!(world.set(pos, state), "{pos} isn't loaded");
            }
        })
        .unwrap();
    app.update();
    app.update();
}

fn ore() -> ItemState {
    fixture()
        .item("fixture:stone")
        .unwrap()
        .state(&[("rock", "fixture:stone"), ("ore", "fixture:iron")])
        .unwrap()
}

fn entity(app: &App, pos: IVec3) -> Entity {
    app.world().resource::<BlockEntities>().get(pos).unwrap()
}

/// An electric furnace on its own at [`POS`], with `ores` iron ores in
/// and a full buffer: it smelts on what it holds, with no network.
fn furnace(app: &mut App, ores: u32) {
    set(app, &[(POS, block("electric_furnace"))]);
    let e = entity(app, POS);
    let mut slots = app.world_mut().get_mut::<Slots>(e).unwrap();
    let left = (slots.group_mut("input").unwrap()).insert(fixture(), ItemStack::new(ore(), ores));
    assert!(left.is_none());
    let mut energy = app.world_mut().get_mut::<EnergyBuffer>(e).unwrap();
    energy.stored = energy.capacity;
}

/// What the machine at `pos` holds and how far its recipe has got.
fn parts(app: &App, pos: IVec3) -> (RecipeProgress, Slots, EnergyBuffer) {
    let e = entity(app, pos);
    let world = app.world();
    (
        world.get::<RecipeProgress>(e).unwrap().clone(),
        world.get::<Slots>(e).unwrap().clone(),
        *world.get::<EnergyBuffer>(e).unwrap(),
    )
}

/// Runs exactly `n` network ticks.
fn ticks(app: &mut App, n: u64) {
    let until = app.world().resource::<NetworkClock>().ticks + n;
    while app.world().resource::<NetworkClock>().ticks < until {
        app.update();
    }
    assert_eq!(app.world().resource::<NetworkClock>().ticks, until);
}

/// As the machine's chunk loading `missed` ticks behind the world's time
/// would, with time standing still so nothing else runs: catches it up.
fn load_behind(app: &mut App, pos: IVec3, missed: u64) {
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO));
    app.update();
    let now = 1_000_000;
    app.world_mut().resource_mut::<WorldTime>().ticks = now;
    let chunk = (app.world().resource::<ChunkMap>())
        .get(ChunkCoord::split(pos).0)
        .unwrap();
    app.world_mut()
        .entity_mut(chunk)
        .insert(SimulatedUntil(now - missed));
    for _ in 0..3 {
        app.update();
    }
}

/// A furnace with ore and energy that missed some time comes back with
/// exactly what it would have made running loaded that long: its slots,
/// its energy and its recipe's progress. Part way through an ore, and
/// long enough that its buffer runs dry.
#[test]
fn a_furnace_catches_up_exactly_as_it_would_have_run() {
    for (missed, dry) in [(207, false), (30 * u64::from(TICKS_PER_SECOND), true)] {
        let mut loaded = app(None, default());
        furnace(&mut loaded, 10);
        ticks(&mut loaded, missed);

        let mut behind = app(None, default());
        furnace(&mut behind, 10);
        load_behind(&mut behind, POS, missed);

        let (progress, slots, energy) = parts(&behind, POS);
        assert_eq!(
            (progress.clone(), slots.clone(), energy),
            parts(&loaded, POS),
            "{missed} ticks"
        );
        assert!(slots.0[1].total() > 0, "{slots:?}");
        assert!(slots.0[0].total() > 0, "{slots:?}");
        let ran_dry = progress.status == RecipeStatus::NoEnergy;
        assert_eq!(ran_dry, dry, "{missed} ticks: {progress:?}");
        if !dry {
            assert!(progress.ticks > 0);
        }
    }
}

/// Everything a machine has, for comparing two runs.
fn everything(
    app: &App,
    pos: IVec3,
) -> (
    Option<RecipeProgress>,
    Option<Slots>,
    Option<Tanks>,
    Option<EnergyBuffer>,
) {
    let e = entity(app, pos);
    let world = app.world();
    (
        world.get::<RecipeProgress>(e).cloned(),
        world.get::<Slots>(e).cloned(),
        world.get::<Tanks>(e).cloned(),
        world.get::<EnergyBuffer>(e).copied(),
    )
}

/// Runs a machine `setup` makes, alone at [`POS`], `missed` ticks loaded
/// and caught up on `missed` ticks, and checks they end the same.
fn compare(name: &str, missed: u64, setup: impl Fn(&mut App)) {
    let mut loaded = app(None, default());
    setup(&mut loaded);
    ticks(&mut loaded, missed);
    let mut behind = app(None, default());
    setup(&mut behind);
    load_behind(&mut behind, POS, missed);
    assert_eq!(
        everything(&behind, POS),
        everything(&loaded, POS),
        "{name}, {missed} ticks"
    );
}

/// A creative generator fills its own buffer as it would have loaded.
#[test]
fn a_generator_catches_up() {
    for missed in [37, 2000] {
        compare("creative generator", missed, |app| {
            set(app, &[(POS, block("creative_generator"))]);
            let e = entity(app, POS);
            app.world_mut().get_mut::<EnergyBuffer>(e).unwrap().stored = 0;
        });
    }
}

/// A powered lamp alone pays for its light from its buffer until it's
/// dry, as it would have loaded.
#[test]
fn a_lamp_catches_up() {
    for missed in [47, 2000] {
        compare("powered lamp", missed, |app| {
            set(app, &[(POS, block("powered_lamp"))]);
            let e = entity(app, POS);
            let mut energy = app.world_mut().get_mut::<EnergyBuffer>(e).unwrap();
            energy.stored = energy.capacity.min(150);
        });
    }
}

/// A combustion generator burning logs into its own buffer catches up
/// as it would have run: part way through a log, and long enough that
/// its buffer fills and it stops with logs left.
#[test]
fn a_fuel_generator_catches_up() {
    for missed in [93, 60 * u64::from(TICKS_PER_SECOND)] {
        compare("combustion generator", missed, |app| {
            set(app, &[(POS, block("combustion_generator"))]);
            let e = entity(app, POS);
            let log = fixture().default_item("fixture:log").unwrap();
            let mut slots = app.world_mut().get_mut::<Slots>(e).unwrap();
            let left = (slots.group_mut("fuel").unwrap()).insert(fixture(), ItemStack::new(log, 3));
            assert!(left.is_none());
        });
    }
}

/// What's made up is capped: a furnace that missed far longer than the
/// cap makes what the cap's worth would.
#[test]
fn catching_up_is_capped() {
    let cap = CatchUpSettings { max_seconds: 10 };
    let mut loaded = app(None, cap);
    furnace(&mut loaded, 10);
    ticks(&mut loaded, 10 * u64::from(TICKS_PER_SECOND));

    let mut behind = app(None, cap);
    furnace(&mut behind, 10);
    load_behind(&mut behind, POS, 1_000 * u64::from(TICKS_PER_SECOND));
    assert_eq!(parts(&behind, POS), parts(&loaded, POS));
}

/// A machine on a network doesn't catch up: what it would have been
/// given or taken depends on chunks that may not have run.
#[test]
fn a_networked_machine_doesnt_catch_up() {
    let mut app = app(None, default());
    // Its back (north, as it faces south by default) joins a wire.
    let facing_south = block_with("electric_furnace", &[("facing", "south")]);
    set(&mut app, &[(POS, facing_south)]);
    furnace(&mut app, 10);
    set(
        &mut app,
        &[(POS, facing_south), (POS - IVec3::Z, block("wire"))],
    );
    let ports = app.world().get::<Ports>(entity(&app, POS)).unwrap();
    assert!(ports.0.iter().any(|link| link.network.is_some()));
    let before = parts(&app, POS);
    load_behind(&mut app, POS, 600);
    assert_eq!(parts(&app, POS), before);
}

/// A far furnace without a chunk loader has its ingots when the player
/// comes back: its chunk saved how far it had run, and makes up the rest
/// as it loads.
#[test]
fn a_far_furnace_has_its_ingots_when_you_come_back() {
    let folder = temp_folder("catch-up-furnace");
    let mut app = app(Some(&folder), default());
    furnace(&mut app, 5);
    move_loader(&mut app, FAR);
    assert!(app.world().resource::<BlockEntities>().get(POS).is_none());
    // A minute passes while it's away.
    app.world_mut().resource_mut::<WorldTime>().ticks += 60 * u64::from(TICKS_PER_SECOND);
    move_loader(&mut app, HOME);
    for _ in 0..3 {
        app.update();
    }
    let (progress, slots, _) = parts(&app, POS);
    assert_eq!(slots.0[0].total(), 0, "{slots:?}");
    assert_eq!(slots.0[1].total(), 5, "{slots:?}");
    assert_eq!(progress.recipe, None);
}

/// [`run_alone`] stops early once nothing more can happen, so an hour
/// of an empty machine costs nothing much.
#[test]
fn an_idle_machine_catches_up_quickly() {
    let content = fixture();
    let state = block("electric_furnace");
    let mut progress = RecipeProgress::new(state, content).unwrap();
    let mut slots = Slots::new(state, content).unwrap();
    let mut energy = EnergyBuffer::new(state, content).unwrap();
    let started = std::time::Instant::now();
    run_alone(
        content,
        3600 * u64::from(TICKS_PER_SECOND),
        Alone {
            progress: Some(&mut progress),
            slots: Some(&mut slots),
            energy: Some(&mut energy),
            ..default()
        },
        &mut 0,
    );
    assert!(started.elapsed() < Duration::from_millis(50));
    assert_eq!(progress.status, RecipeStatus::Idle);
}

/// A chunk that unloads again on the very frame it catches up (the player
/// passing by at the edge of their range) keeps what it made: its save
/// has it.
#[test]
fn passing_by_keeps_the_missed_time() {
    use crate::streaming::ChunkLoader;
    use defaria_core::streaming::StreamingSettings;

    let folder = temp_folder("catch-up-pass-by");
    let mut app = app(Some(&folder), default());
    app.world_mut()
        .resource_mut::<StreamingSettings>()
        .unloads_per_frame = 100_000;
    furnace(&mut app, 5);
    move_loader(&mut app, FAR);
    app.world_mut().resource_mut::<WorldTime>().ticks += 60 * u64::from(TICKS_PER_SECOND);
    let walk_to = |app: &mut App, to: Vec3| {
        let mut loaders = app.world_mut().query::<(&mut Transform, &ChunkLoader)>();
        for (mut transform, loader) in loaders.iter_mut(app.world_mut()) {
            if loader.drawn {
                transform.translation = to;
            }
        }
    };
    // Back only until the furnace's chunk spawns, and straight away again.
    walk_to(&mut app, HOME);
    let mut frames = 0;
    while app.world().resource::<BlockEntities>().get(POS).is_none() {
        app.update();
        frames += 1;
        assert!(frames < 5000, "never loaded");
    }
    walk_to(&mut app, FAR);
    let mut frames = 0;
    while app.world().resource::<BlockEntities>().get(POS).is_some() {
        app.update();
        frames += 1;
        assert!(frames < 5000, "never unloaded");
    }
    move_loader(&mut app, HOME);
    for _ in 0..3 {
        app.update();
    }
    let (progress, slots, _) = parts(&app, POS);
    assert_eq!(slots.0[0].total(), 0, "{slots:?} {progress:?}");
    assert_eq!(slots.0[1].total(), 5, "{slots:?}");
}

/// Stopping the game on the frame a chunk loaded behind, or just after,
/// doesn't lose its catching up: it's saved caught up.
#[test]
fn stopping_as_a_chunk_loads_behind_keeps_the_missed_time() {
    for extra in 0..3 {
        let folder = temp_folder("catch-up-exit");
        {
            let mut app = app(Some(&folder), default());
            furnace(&mut app, 5);
            move_loader(&mut app, FAR);
            app.world_mut().resource_mut::<WorldTime>().ticks += 60 * u64::from(TICKS_PER_SECOND);
            let mut loaders = app
                .world_mut()
                .query::<(&mut Transform, &crate::streaming::ChunkLoader)>();
            for (mut transform, loader) in loaders.iter_mut(app.world_mut()) {
                if loader.drawn {
                    transform.translation = HOME;
                }
            }
            let mut frames = 0;
            while app.world().resource::<BlockEntities>().get(POS).is_none() {
                app.update();
                frames += 1;
                assert!(frames < 5000, "never loaded");
            }
            for _ in 0..extra {
                app.update();
            }
            app.world_mut().write_message(AppExit::Success);
            app.update();
        }
        let mut app = app(Some(&folder), default());
        for _ in 0..3 {
            app.update();
        }
        let (_, slots, _) = parts(&app, POS);
        assert_eq!(slots.0[0].total(), 0, "{extra} frames: {slots:?}");
        assert_eq!(slots.0[1].total(), 5, "{extra} frames: {slots:?}");
    }
}
