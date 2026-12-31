//! Scheduled ticks on a test block, in a world of two chunks with no
//! rendering, with the world's time set by hand.

use std::{sync::OnceLock, time::Duration};

use bevy::ecs::system::RunSystemOnce;

use super::*;
use crate::{
    block_entity::{BlockEntityPlugin, ChunkSaver},
    script::{BlockUsed, ScriptPlugin, hooks::HookSettings, storage::ScriptStorage},
};
use defaria_core::{
    block_entity::Value,
    content::{BlockState, load::order},
    script::{Caller, ScriptRuntime, ScriptSettings, Side, source::ScriptSources},
    testing::{chunk_app, insert_chunk, test_mods, unload_chunk},
    world::Voxels,
};

const TIMER: &str = r#"
-- Placed, it asks for a tick 5 later; the tick lights it, and counts.
function on_placed(block)
    block:schedule(5)
end

-- Using it asks for one 10 later instead.
function on_use(block)
    storage.before = block:scheduled()
    storage.none = block:neighbour("up"):scheduled() == nil
    block:schedule(10)
    storage.after = block:scheduled()
end

function on_scheduled(block)
    block:set_state { lit = true }
end
"#;

const BAD: &str = r#"
function on_use(block)
    block:schedule(0)
end

function on_placed(block)
    block:neighbour("up"):neighbour("up"):schedule(1)
end
"#;

/// The clock's script: it lights when its tick comes, and asks for the
/// next. Using it is an error.
const CLOCK: &str = r#"
function on_placed(block)
    block:schedule(5)
end

function on_use(block)
    error("boom")
end

function on_scheduled(block)
    block:set_state { lit = true }
    block:schedule(5)
end
"#;

fn mods() -> Vec<defaria_core::content::load::ModFiles> {
    mods_with_clock(CLOCK)
}

/// The mods, with `clock` as the clock's script.
fn mods_with_clock(clock: &str) -> Vec<defaria_core::content::load::ModFiles> {
    let lamp = r#"{ model: "fixture:cube", textures: { all: "fixture:lamp" }, script: "SCRIPT", properties: { lit: { values: ["false", "true"] } } }"#;
    test_mods(&[
        ("blocks/timer.json5", &lamp.replace("SCRIPT", "timer")),
        ("blocks/bad.json5", &lamp.replace("SCRIPT", "bad")),
        ("blocks/swapper.json5", &lamp.replace("SCRIPT", "swapper")),
        ("blocks/clock.json5", &lamp.replace("SCRIPT", "clock")),
        ("blocks/remaker.json5", &lamp.replace("SCRIPT", "remaker")),
        ("scripts/clock.luau", clock),
        ("scripts/remaker.luau", REMAKER),
        ("scripts/swapper.luau", SWAPPER),
        ("scripts/timer.luau", TIMER),
        ("scripts/bad.luau", BAD),
    ])
}

fn content() -> &'static Content {
    static CONTENT: OnceLock<Content> = OnceLock::new();
    CONTENT.get_or_init(|| {
        let content = Content::from_mods(mods());
        assert!(content.errors.is_empty(), "{:#?}", content.errors);
        content
    })
}

fn state(id: &str, values: &[(&str, &str)]) -> BlockState {
    content().block_state(id, values).unwrap()
}

/// The scripts over two empty chunks, (0, 0, 0) and the one above it,
/// at world tick 100, which only moves when a test moves it.
fn app() -> App {
    let mut app = chunk_app(content().clone(), Duration::from_millis(50));
    let sources = ScriptSources::from_mods(&order(mods(), &mut Vec::new()));
    app.add_plugins(AssetPlugin::default())
        .insert_resource(ScriptSettings::untimed())
        .insert_resource(HookSettings::untimed())
        .insert_resource(ScriptRuntime::new(
            Side::Server,
            sources,
            ScriptSettings::untimed(),
        ))
        .add_plugins((BlockEntityPlugin, ScriptPlugin))
        .insert_resource(WorldTime { ticks: 100 });
    for coord in [IVec3::ZERO, IVec3::Y] {
        insert_chunk(&mut app, coord, Chunk::default());
    }
    app.update();
    app
}

fn set(app: &mut App, pos: IVec3, state: BlockState) {
    app.world_mut()
        .run_system_once(move |mut voxels: Voxels| voxels.set(pos, state))
        .unwrap();
}

fn get(app: &mut App, pos: IVec3) -> BlockState {
    app.world_mut()
        .run_system_once(move |voxels: Voxels| voxels.get(pos).unwrap())
        .unwrap()
}

fn frames(app: &mut App, n: usize) {
    for _ in 0..n {
        app.update();
    }
}

fn at_tick(app: &mut App, ticks: u64) {
    app.world_mut().resource_mut::<WorldTime>().ticks = ticks;
    frames(app, 2);
}

/// The scheduled ticks chunk (0, 0, 0) keeps: each voxel's position and
/// when it's due.
fn scheduled(app: &mut App) -> Vec<(IVec3, u64)> {
    let entity = app
        .world()
        .resource::<ChunkMap>()
        .get(ChunkCoord(IVec3::ZERO));
    let Some(ticks) = entity.and_then(|e| app.world().get::<ScheduledTicks>(e)) else {
        return Vec::new();
    };
    let mut ticks: Vec<_> = (ticks.0.iter())
        .map(|(&index, tick)| (Chunk::position_of(index as usize), tick.due))
        .collect();
    ticks.sort_by_key(|&(pos, due)| (due, pos.to_array()));
    ticks
}

const AT: IVec3 = IVec3::new(4, 4, 4);

fn lit() -> BlockState {
    state("test:timer", &[("lit", "true")])
}

#[test]
fn a_scheduled_tick_runs_its_hook_when_its_due_and_not_before() {
    let mut app = app();
    set(&mut app, AT, state("test:timer", &[]));
    frames(&mut app, 3);
    assert_eq!(scheduled(&mut app), [(AT, 105)]);
    at_tick(&mut app, 104);
    assert_eq!(get(&mut app, AT), state("test:timer", &[]));
    at_tick(&mut app, 105);
    assert_eq!(get(&mut app, AT), lit());
    // Run, it's gone.
    assert!(scheduled(&mut app).is_empty());
}

#[test]
fn a_later_call_replaces_the_voxels_tick() {
    let mut app = app();
    set(&mut app, AT, state("test:timer", &[]));
    frames(&mut app, 3);
    app.world_mut().write_message(BlockUsed {
        pos: AT,
        player: None,
    });
    frames(&mut app, 3);
    assert_eq!(scheduled(&mut app), [(AT, 110)]);
    // What the script was told of each: ticks from now, or nil.
    let storage = &app.world().resource::<ScriptStorage>().0["test"];
    assert_eq!(storage["before"], Value::Int(5));
    assert_eq!(storage["after"], Value::Int(10));
    assert_eq!(storage["none"], Value::Bool(true));
    at_tick(&mut app, 105);
    assert_eq!(get(&mut app, AT), state("test:timer", &[]));
    at_tick(&mut app, 110);
    assert_eq!(get(&mut app, AT), lit());
}

#[test]
fn another_block_in_the_voxel_drops_its_tick() {
    let mut app = app();
    set(&mut app, AT, state("test:timer", &[]));
    frames(&mut app, 3);
    set(&mut app, AT, state("fixture:stone", &[]));
    frames(&mut app, 2);
    assert!(scheduled(&mut app).is_empty());
    // A timer back in its place doesn't get the old one; it asks anew.
    set(&mut app, AT, state("test:timer", &[]));
    frames(&mut app, 3);
    assert_eq!(scheduled(&mut app), [(AT, 105)]);
    // Another state of the same block keeps it.
    set(&mut app, AT, lit());
    frames(&mut app, 2);
    assert_eq!(scheduled(&mut app), [(AT, 105)]);
}

#[test]
fn ticks_are_saved_with_the_chunk_and_run_when_it_loads() {
    let mut app = app();
    set(&mut app, AT, state("test:timer", &[]));
    frames(&mut app, 3);
    let entity = app
        .world()
        .resource::<ChunkMap>()
        .get(ChunkCoord(IVec3::ZERO))
        .unwrap();
    let saved = app
        .world_mut()
        .run_system_once(move |saver: ChunkSaver| saver.chunk(entity))
        .unwrap()
        .unwrap();
    assert_eq!(
        saved.scheduled().collect::<Vec<_>>(),
        [(Chunk::index_of(AT), 105)]
    );
    unload_chunk(&mut app, IVec3::ZERO);
    // Due while it was unloaded: nothing ran.
    at_tick(&mut app, 200);
    // Loaded again, long after: it runs, once, with no catching up.
    insert_chunk(&mut app, IVec3::ZERO, saved);
    frames(&mut app, 3);
    assert_eq!(get(&mut app, AT), lit());
    assert!(scheduled(&mut app).is_empty());
}

#[test]
fn bad_ticks_and_blocks_out_of_reach_are_errors() {
    let mut app = app();
    set(&mut app, AT, state("test:bad", &[]));
    frames(&mut app, 3);
    // Two blocks up is out of the hook's reach.
    let runtime = app.world().resource::<ScriptRuntime>();
    assert!(runtime.is_disabled(Caller::Block(AT)));
    let mut app = app_with_bad_use();
    app.world_mut().write_message(BlockUsed {
        pos: AT,
        player: None,
    });
    frames(&mut app, 3);
    assert!(
        app.world()
            .resource::<ScriptRuntime>()
            .is_disabled(Caller::Block(AT))
    );
    assert!(scheduled(&mut app).is_empty());
}

/// A `test:bad` at [`AT`] whose `on_placed` failed and was enabled again,
/// to try its `on_use`.
fn app_with_bad_use() -> App {
    let mut app = app();
    set(&mut app, AT, state("test:bad", &[]));
    frames(&mut app, 3);
    app.world_mut()
        .resource_mut::<ScriptRuntime>()
        .enable(Caller::Block(AT));
    app
}

const SWAPPER: &str = r#"
-- Asks for a tick, then becomes a timer in the same hook: the tick was
-- the swapper's, so the timer doesn't get it.
function on_use(block)
    block:schedule(7)
    block:set("test:timer")
end
"#;

#[test]
fn a_tick_asked_for_before_the_block_changes_is_dropped() {
    let mut app = app();
    set(&mut app, AT, state("test:swapper", &[]));
    frames(&mut app, 3);
    app.world_mut().write_message(BlockUsed {
        pos: AT,
        player: None,
    });
    frames(&mut app, 3);
    // The timer placed asked for its own, from its `on_placed`.
    assert_eq!(get(&mut app, AT), state("test:timer", &[]));
    assert_eq!(scheduled(&mut app), [(AT, 105)]);
}

#[test]
fn a_tick_waiting_for_its_hook_is_still_saved() {
    let mut app = app();
    set(&mut app, AT, state("test:timer", &[]));
    frames(&mut app, 3);
    // No hooks run at all: the due tick waits.
    app.world_mut().resource_mut::<HookSettings>().max_per_tick = 0;
    at_tick(&mut app, 105);
    assert_eq!(get(&mut app, AT), state("test:timer", &[]));
    assert_eq!(scheduled(&mut app), [(AT, 105)]);
    app.world_mut().resource_mut::<HookSettings>().max_per_tick = 1024;
    frames(&mut app, 2);
    assert_eq!(get(&mut app, AT), lit());
    assert!(scheduled(&mut app).is_empty());
}

#[test]
fn a_queued_tick_waits_if_its_chunk_froze_while_it_was_pending() {
    use crate::simulation::{ChunkThawed, FrozenChunks};
    let mut app = app();
    set(&mut app, AT, state("test:timer", &[]));
    frames(&mut app, 3);
    app.world_mut().resource_mut::<HookSettings>().max_per_tick = 0;
    at_tick(&mut app, 105);
    app.insert_resource(FrozenChunks::of([IVec3::ZERO]));
    app.world_mut().resource_mut::<HookSettings>().max_per_tick = 1024;
    frames(&mut app, 2);
    assert_eq!(get(&mut app, AT), state("test:timer", &[]));
    assert_eq!(scheduled(&mut app), [(AT, 105)]);
    app.insert_resource(FrozenChunks::default());
    app.world_mut()
        .write_message(ChunkThawed(ChunkCoord(IVec3::ZERO)));
    frames(&mut app, 2);
    assert_eq!(get(&mut app, AT), lit());
    assert!(scheduled(&mut app).is_empty());
}

const REMAKER: &str = r#"
-- Breaks, puts a swapper where it was and asks for the swapper's tick.
function on_use(block)
    block:destroy()
    block:set("test:swapper")
    block:schedule(7)
end
"#;

/// The tick is the new block's, though the voxel was air in between.
#[test]
fn a_tick_asked_for_after_the_block_changes_is_kept() {
    let mut app = app();
    set(&mut app, AT, state("test:remaker", &[]));
    frames(&mut app, 3);
    app.world_mut().write_message(BlockUsed {
        pos: AT,
        player: None,
    });
    frames(&mut app, 3);
    assert_eq!(get(&mut app, AT), state("test:swapper", &[]));
    assert_eq!(scheduled(&mut app), [(AT, 107)]);
}

/// A block a script puts back where it was is a new one: it doesn't get
/// the tick the old one asked for.
#[test]
fn a_block_put_back_doesnt_get_the_old_ones_tick() {
    let mut app = app();
    set(&mut app, AT, state("test:clock", &[]));
    frames(&mut app, 3);
    assert_eq!(scheduled(&mut app), [(AT, 105)]);
    reload(
        &mut app,
        r#"
function on_use(block)
    block:destroy()
    block:set("test:clock")
end
"#,
    );
    app.world_mut().write_message(BlockUsed {
        pos: AT,
        player: None,
    });
    frames(&mut app, 3);
    assert_eq!(get(&mut app, AT), state("test:clock", &[]));
    assert!(scheduled(&mut app).is_empty());
}

/// Reloads the scripts, with `clock` as the clock's.
fn reload(app: &mut App, clock: &str) {
    let sources = ScriptSources::from_mods(&order(mods_with_clock(clock), &mut Vec::new()));
    let mut runtime = app.world_mut().resource_mut::<ScriptRuntime>();
    runtime.reload(Some(sources));
    let generation = runtime.generation();
    app.world_mut()
        .write_message(ScriptsReloaded { generation });
    frames(app, 3);
}

/// An app with a clock at [`AT`], its first tick due at 105.
fn app_with_clock() -> App {
    let mut app = app();
    set(&mut app, AT, state("test:clock", &[]));
    frames(&mut app, 3);
    assert_eq!(scheduled(&mut app), [(AT, 105)]);
    app
}

/// Its tick waited: with its script working again, the clock lights and
/// asks for the next.
fn assert_clock_carries_on(app: &mut App) {
    assert_eq!(get(app, AT), state("test:clock", &[]));
    assert_eq!(scheduled(app), [(AT, 105)]);
    reload(app, CLOCK);
    assert_eq!(get(app, AT), state("test:clock", &[("lit", "true")]));
    let next = app.world().resource::<WorldTime>().ticks + 5;
    assert_eq!(scheduled(app), [(AT, next)]);
}

#[test]
fn a_tick_waits_for_a_block_an_error_disabled() {
    let mut app = app_with_clock();
    app.world_mut().write_message(BlockUsed {
        pos: AT,
        player: None,
    });
    frames(&mut app, 3);
    let runtime = app.world().resource::<ScriptRuntime>();
    assert!(runtime.is_disabled(Caller::Block(AT)));
    at_tick(&mut app, 110);
    assert_clock_carries_on(&mut app);
}

#[test]
fn a_tick_waits_for_a_script_that_didnt_load() {
    let mut app = app_with_clock();
    reload(&mut app, "function on_scheduled(");
    at_tick(&mut app, 110);
    assert_clock_carries_on(&mut app);
}

/// The hook runs once, not every tick, and again once it's fixed.
#[test]
fn a_tick_whose_hook_fails_waits_for_the_scripts_to_reload() {
    let mut app = app_with_clock();
    reload(
        &mut app,
        r#"
function on_scheduled(block)
    log.info("tick")
    error("boom")
end
"#,
    );
    at_tick(&mut app, 110);
    at_tick(&mut app, 115);
    let runtime = app.world().resource::<ScriptRuntime>();
    assert_eq!(runtime.log_lines().len(), 1);
    assert_clock_carries_on(&mut app);
}

/// The tick a hook asked for before it failed is the one that waits, not
/// the one it ran for.
#[test]
fn a_tick_asked_for_by_a_hook_that_fails_is_kept() {
    let mut app = app_with_clock();
    reload(
        &mut app,
        r#"
function on_scheduled(block)
    block:schedule(40)
    error("boom")
end
"#,
    );
    at_tick(&mut app, 106);
    let ticks = scheduled(&mut app);
    assert_eq!(ticks.len(), 1);
    assert!(ticks[0].1 > 140, "{ticks:?}");
}

/// A script that no longer has the hook is done with its ticks.
#[test]
fn a_tick_with_no_hook_is_dropped() {
    let mut app = app_with_clock();
    reload(&mut app, "function on_placed(block) end");
    at_tick(&mut app, 110);
    assert!(scheduled(&mut app).is_empty());
}
