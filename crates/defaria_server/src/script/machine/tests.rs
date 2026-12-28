//! Machines' scripts: test machines in a test mod, over chunks spawned by
//! hand, with the energy solver and recipes but no rendering. The base
//! game's solar panel is tested in the whole game, in `solar_panel`.

use std::{collections::BTreeMap, sync::OnceLock, time::Duration};

use bevy::ecs::system::RunSystemOnce;

use super::*;
use crate::{
    block_entity::{BlockData, BlockEntities, BlockEntityPlugin},
    connections::ConnectionsPlugin,
    machine::MachinePlugin,
    network::{
        NetworkCorePlugin,
        energy::{EnergyPlugin, EnergyReport},
    },
    recipe::RecipePlugin,
    script::{BlockUsed, ScriptPlugin},
};
use defaria_core::{
    block_entity::Value,
    content::{
        BlockState, FULL_FLUID, ItemState,
        load::{ModFiles, order},
    },
    inventory::ItemStack,
    light::{ChunkLight, Light},
    machine::{Burning, EnergyBuffer, MachineActive, MachineSpeed, MachineStatus, Slots, Tanks},
    recipe::RecipeProgress,
    script::{ScriptSettings, Side, source::ScriptSources},
    testing::{chunk_app, insert_chunk, test_mods, unload_chunk},
    world::{Chunk, ChunkCoord, ChunkMap, Voxels},
};

const COUNTER: &str = r#"
-- Counts its ticks; the one at x = 9 fails on its third.
function on_tick(m, dt)
    m.data.ticks += 1
    m.data.dt = dt
    if m.pos.x == 9 and m.data.ticks == 3 then
        error("boom")
    end
end
"#;

const THIEF: &str = r#"
-- Has no `max_generate`, and tries to make energy anyway.
function on_tick(m)
    m.data.made += m.energy:generate(1000)
    m.data.taken += m.energy:take(1)
end
"#;

const FORGER: &str = r#"
-- Tries to write its stored energy.
function on_tick(m)
    m.energy.stored = 1000000
end
"#;

const DYNAMO: &str = r#"
-- Makes as much as it's let, every tick.
function on_tick(m)
    m.data.made += m.energy:generate(1e9)
end

-- Making energy outside `on_tick` makes none.
function on_use(m)
    m.data.used = m.energy:generate(1e9)
    m.data.max = m.energy.max_generate
end
"#;

const MOVER: &str = r#"
-- Draws water from below into `a`, moves it on to `b`, and pours it out
-- on top; and moves items from `input` to `output`.
function on_tick(m)
    m.data.drawn += m.tanks.a:draw("down", 300)
    m.data.moved += m.tanks.a:move_to(m.tanks.b, 200)
    m.data.poured += m.tanks.b:pour("up", 100)
    m.data.items += m.slots.input:move(1, "output", 5)
    local first = m.slots.output:get(1)
    m.data.first = if first then first.id else ""
    m.data.slots = #m.slots.output
    m.data.sizes = m.slots.input.size * 1000 + m.slots.output.size
    m.data.ports = #m.ports
end
"#;

const REACHER: &str = r#"
-- Pours two blocks away, further than a machine may.
function on_tick(m)
    m.tanks.a:pour(world.block(m.pos + vector.create(2, 0, 0)), 1)
end
"#;

const STRETCHER: &str = r#"
-- Pours at a position no world reaches, or (the one at x = 8) at the
-- corner of the ones it can, without catching the error: `pcall` would
-- catch a crash too.
function on_tick(m)
    m.data.ticks += 1
    local corner = 2 ^ 30
    local at = if m.pos.x == 8
        then vector.create(corner, corner, corner)
        else vector.create(-3e9, 0, 0)
    m.tanks.a:pour(at, 1)
end
"#;

const METER: &str = r##"
-- Reads the light above it.
function on_tick(m)
    local light = m:neighbour("up").light
    m.data.sky = light.sky
    m.data.red = light.red
    m:set_active(light.sky > 10)
    local iron = world.material_def("fixture:iron")
    m.data.iron = iron.name
    m.data.metal = table.find(iron.tags, "metal") ~= nil
    m.data.nothing = world.material_def("nowhere") == nil
    m.data.cuttable = table.find(world.item_def("fixture:planks").tags, "cuttable") ~= nil
    m.data.is_meter = m:is("test:meter")
    m.data.is_planks = m:is({ "fixture:planks", "#cuttable" })
    m.data.not_planks = m:is({ ["not"] = "fixture:planks" })
    local birch = { item = "fixture:planks", when = { wood = "fixture:birch" } }
    m.data.birch = world.item_is({ id = "fixture:planks", state = { wood = "fixture:birch" } }, birch)
    m.data.oak = world.item_is("fixture:planks", birch)
    m.data.tagged = world.item_is("fixture:planks", "#cuttable")
    m.data.unqualified = not pcall(function() return m:is("meter") end)
    m.data.no_tag = m:is("#nothing_has_this")
    m.data.mixed = not pcall(function() return m:is({ "test:meter", when = {} }) end)
    m.data.number = not pcall(function() return m:is(5) end)
    m.data.wrong_key = not pcall(function() return m:is({ item = "fixture:planks" }) end)
    m.data.unknown_key = not pcall(function() return m:is({ blok = "test:meter" }) end)
    m.data.no_item = not pcall(function() return world.item_is("fixture:cheese", "#cuttable") end)
end
"##;

const OVEN: &str = r#"
-- Counts the recipes it finishes, and tries to put what it made back in
-- its input, where no recipe takes it.
function on_recipe_finished(m, recipe)
    m.data.done += 1
    m.data.last = recipe.id
    m.data.kind = recipe.tags[1]
    m.data.back += m.slots.output:move(1, "input")
end
"#;

const TALKER: &str = r#"
-- Says what it's doing, and stops saying it.
function on_tick(m)
    m.data.ticks += 1
    if m.data.ticks == 1 then
        m.data.none = m.status == nil
        m.data.changed = m:set_status("  Too\ndark\u{202E}  ")
        m.data.again = m:set_status("Too dark")
        m.data.said = m.status
    elseif m.data.ticks == 10 then
        m:set_status(string.rep("é", 100))
    elseif m.data.ticks == 20 then
        m:set_status(nil)
    end
end
"#;

const GOVERNOR: &str = r#"
-- Runs at the speed it's told to in its data, and writes down what it's
-- told of its speed and of what's around it.
function on_placed(m)
    m.data.first = m.speed
    m.data.changed = m:set_speed(m.data.wanted)
    m.data.again = m:set_speed(m.data.wanted)
    m.data.now = m.speed
end

function on_neighbour_changed(m)
    local up = m:neighbour("up")
    m.data.covered = up:covers("down")
    m.data.other = up:covers("up")
    m.data.hardness = world.block_def(up.id).stats.hardness or -1
end

function on_use(m)
    m.data.refused = not pcall(m.set_speed, m, 10.5)
        and not pcall(m.set_speed, m, -1)
        and not pcall(m.set_speed, m, 0 / 0)
    m.data.still = m.speed
end
"#;

const SPEEDLESS: &str = r#"
-- Runs no recipes and burns no fuel, so it has no speed.
function on_placed(m)
    m.data.none = m.speed == nil
    local ok, error = pcall(m.set_speed, m, 0.5)
    m.data.error = if ok then "" else tostring(error)
end
"#;

const CHARGER: &str = r#"
-- Only a block hook: it doesn't act over time, so its machine catches up.
function on_use(m)
    m.data.used += 1
end
"#;

const WRECKER: &str = r#"
-- Once there's a block on it, breaks the machine east of it for its
-- drops.
function on_tick(m)
    if m:neighbour("up").id ~= "air" then
        m:neighbour("east"):destroy({ drops = true })
    end
end
"#;

const GHOST: &str = r#"
-- Leaves planks if it ticks once it's broken.
function on_tick(m)
    if m.id ~= "test:ghost" then
        world.drop("fixture:planks", m)
    end
end
"#;

const CATCHER: &str = r#"
-- Hears how long it was away.
function on_catch_up(m, seconds)
    m.data.seconds = seconds
    m.data.calls += 1
end
"#;

fn machine_file(script: &str, machine: &str, data: &str) -> String {
    format!(
        r#"{{ model: "fixture:cube", textures: {{ all: "fixture:lamp" }}, script: "{script}",
            block_entity: {{ data: {{ {data} }} }}, machine: {{ {machine} }} }}"#
    )
}

const PORTS: &str =
    r#"ports: [{ faces: ["east", "west"], network: "fixture:electric", role: "consume" }]"#;

/// The fixture and mod `test`, with a machine for each script.
fn mods() -> Vec<ModFiles> {
    let router = machine_file(
        "router",
        r#"ports: [
            { faces: ["up"], network: "fixture:item", role: "input", filter: "fixture:planks" },
            { faces: ["down"], network: "fixture:item", role: "input", filter: "fixture:stone" }
        ], slots: { items: 1 }, energy: { capacity: 1000 }, burns: { stat: "fuel", power: 100 }"#,
        "ticks: 0",
    );
    let counter = machine_file(
        "counter",
        &format!("{PORTS}, energy: {{ capacity: 100, max_in: 10 }}"),
        "ticks: 0",
    );
    let thief = machine_file("thief", "energy: { capacity: 1000 }", "made: 0, taken: 0");
    let forger = machine_file("forger", "energy: { capacity: 1000 }", "");
    let dynamo = machine_file(
        "dynamo",
        "energy: { capacity: 1000, max_generate: 100 }",
        "made: 0",
    );
    let mover = machine_file(
        "mover",
        &format!(
            "{PORTS}, energy: {{ capacity: 10, max_in: 10 }}, tanks: {{ a: {{ capacity: 4 }}, b: {{ capacity: 4, accepts: [\"fixture:water\"] }} }}, slots: {{ input: 1, output: {{ count: 2, size: 20 }} }}"
        ),
        "drawn: 0, moved: 0, poured: 0, items: 0",
    );
    let reacher = machine_file("reacher", "tanks: { a: { capacity: 4 } }", "");
    let stretcher = machine_file("stretcher", "tanks: { a: { capacity: 4 } }", "ticks: 0");
    let meter = machine_file("meter", "", "");
    let oven = machine_file(
        "oven",
        &format!(
            r#"{PORTS}, energy: {{ capacity: 100000, max_in: 1000 }}, slots: {{ input: 1, output: 1 }}, recipes: "smelting""#
        ),
        "done: 0, back: 0",
    );
    let catcher = machine_file(
        "catcher",
        "energy: { capacity: 100 }",
        "seconds: 0, calls: 0",
    );
    let talker = machine_file("talker", "slots: { a: 1 }", "ticks: 0");
    let charger = machine_file(
        "charger",
        "energy: { capacity: 1000, generate: 100 }",
        "used: 0",
    );
    let governor = |wanted: f64| {
        machine_file(
            "governor",
            &format!(
                r#"{PORTS}, energy: {{ capacity: 100000, max_in: 1000 }}, slots: {{ input: 1, output: 1 }}, recipes: "smelting""#
            ),
            &format!("wanted: {wanted:?}"),
        )
    };
    let boiler = machine_file(
        "governor",
        r#"energy: { capacity: 100000 }, slots: { fuel: 1 }, burns: { stat: "fuel", power: 100 }"#,
        "wanted: 0.25",
    );
    let speedless = machine_file("speedless", "slots: { a: 1 }", "");
    let wrecker = machine_file("wrecker", "", "");
    let ghost = machine_file("ghost", "slots: { store: 1 }", "");
    test_mods(&[
        ("blocks/router.json5", &router),
        (
            "scripts/router.luau",
            r#"
function on_tick(m)
    m.data.ticks += 1
    if m.data.ticks == 1 then
        assert(m:set_port("fixture:item", "west", "input", "up"))
        assert(m:set_speed(0.5))
        assert(m:set_port("fixture:item", "down", "off"))
        assert(m:set_port("fixture:item", "up", "off"))
        assert(not m:set_port("fixture:item", "up", "output"))
    elseif m.data.ticks == 2 then
        m.data.face = m.ports[1].face
        assert(m.ports[1].source == "up")
        assert(m:set_port("fixture:item", "west", "input", "down"))
    elseif m.data.ticks == 3 then
        assert(m.ports[1].source == "down")
        assert(m:reset_ports())
        assert(m.speed == 0.5)
    end
end
"#,
        ),
        ("blocks/crawler.json5", &governor(0.25)),
        ("blocks/ambler.json5", &governor(0.75)),
        ("blocks/racer.json5", &governor(1.5)),
        ("blocks/stopped.json5", &governor(0.0)),
        ("blocks/boiler.json5", &boiler),
        (
            "items/kindling.json5",
            r#"{ name: "Kindling", texture: "fixture:glass", stats: { fuel: 1 } }"#,
        ),
        ("scripts/governor.luau", GOVERNOR),
        ("blocks/speedless.json5", &speedless),
        ("scripts/speedless.luau", SPEEDLESS),
        ("blocks/wrecker.json5", &wrecker),
        ("scripts/wrecker.luau", WRECKER),
        ("blocks/ghost.json5", &ghost),
        ("scripts/ghost.luau", GHOST),
        ("blocks/talker.json5", &talker),
        ("scripts/talker.luau", TALKER),
        ("blocks/charger.json5", &charger),
        ("scripts/charger.luau", CHARGER),
        ("blocks/catcher.json5", &catcher),
        ("scripts/catcher.luau", CATCHER),
        ("blocks/counter.json5", &counter),
        ("blocks/thief.json5", &thief),
        ("blocks/forger.json5", &forger),
        ("blocks/dynamo.json5", &dynamo),
        ("blocks/mover.json5", &mover),
        ("blocks/reacher.json5", &reacher),
        ("blocks/stretcher.json5", &stretcher),
        ("blocks/meter.json5", &meter),
        ("blocks/oven.json5", &oven),
        ("scripts/counter.luau", COUNTER),
        ("scripts/thief.luau", THIEF),
        ("scripts/forger.luau", FORGER),
        ("scripts/dynamo.luau", DYNAMO),
        ("scripts/mover.luau", MOVER),
        ("scripts/reacher.luau", REACHER),
        ("scripts/stretcher.luau", STRETCHER),
        ("scripts/meter.luau", METER),
        ("scripts/oven.luau", OVEN),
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

fn runtime() -> ScriptRuntime {
    let sources = ScriptSources::from_mods(&order(mods(), &mut Vec::new()));
    assert!(sources.errors.is_empty(), "{:?}", sources.errors);
    let runtime = ScriptRuntime::new(Side::Server, sources, ScriptSettings::untimed());
    assert!(
        runtime.load_errors().is_empty(),
        "{:?}",
        runtime.load_errors()
    );
    runtime
}

fn block(id: &str) -> BlockState {
    content().default_state(id).unwrap()
}

/// Machines, networks, energy, recipes and scripts over chunk (0, 0, 0),
/// dark but for what a test lights, stepping 10 ms a frame.
fn app() -> App {
    let mut app = chunk_app(content().clone(), Duration::from_millis(10));
    app.add_plugins(AssetPlugin::default())
        .insert_resource(ScriptSettings::untimed())
        .insert_resource(HookSettings::untimed())
        .insert_resource(runtime())
        .add_plugins((
            ConnectionsPlugin,
            NetworkCorePlugin,
            BlockEntityPlugin,
            MachinePlugin,
            EnergyPlugin,
            RecipePlugin,
            crate::burner::BurnerPlugin,
            ScriptPlugin,
            MachineScriptPlugin,
            crate::catch_up::CatchUpPlugin,
        ))
        .init_resource::<defaria_core::day::WorldTime>();
    spawn(&mut app, IVec3::ZERO, Chunk::default());
    app.update();
    app
}

fn spawn(app: &mut App, coord: IVec3, chunk: Chunk) {
    insert_chunk(app, coord, (chunk, ChunkLight::default()));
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

/// Runs frames until `n` more network ticks have run, with every
/// machine's `on_tick` for the last of them (they're spread over the
/// fixed steps after it). A frame is less than a fixed step, so it stops
/// on the step it means to.
fn ticks(app: &mut App, n: u64) {
    let until = app.world().resource::<NetworkClock>().ticks + n;
    while app.world().resource::<NetworkClock>().ticks < until
        || !app.world().resource::<MachineTickPhase>().tick_done()
    {
        app.update();
    }
    assert_eq!(app.world().resource::<NetworkClock>().ticks, until);
}

/// Runs frames until network tick `n` more is due, stopping on its own
/// fixed step: only the machines in its first slot have ticked.
fn to_network_tick(app: &mut App, n: u64) {
    let until = app.world().resource::<NetworkClock>().ticks + n;
    while app.world().resource::<NetworkClock>().ticks < until {
        app.update();
    }
}

/// `n` positions two apart in x and z from `from` (so machines there
/// don't touch), in chunk (0, 0, 0), whose machines tick in `slot`.
fn in_slot(from: IVec3, slot: u32, n: usize) -> Vec<IVec3> {
    let found: Vec<IVec3> = (0..64)
        .map(|i| from + IVec3::new(i % 8, 0, i / 8) * 2)
        .filter(|&pos| tick_slot(pos, 3) == slot)
        .take(n)
        .collect();
    assert_eq!(found.len(), n, "too few in slot {slot} from {from}");
    found
}

fn entity(app: &App, pos: IVec3) -> Entity {
    app.world()
        .resource::<BlockEntities>()
        .get(pos)
        .unwrap_or_else(|| panic!("no block entity at {pos}"))
}

fn data(app: &App, pos: IVec3) -> BTreeMap<String, Value> {
    app.world()
        .get::<BlockData>(entity(app, pos))
        .unwrap()
        .0
        .clone()
}

fn int(app: &App, pos: IVec3, key: &str) -> i64 {
    match data(app, pos).get(key) {
        Some(Value::Int(n)) => *n,
        Some(Value::Float(n)) => *n as i64,
        other => panic!("{key} at {pos} is {other:?}"),
    }
}

/// A number, whole or not: a whole one is an int once it's Lua's.
fn number(app: &App, pos: IVec3, key: &str) -> f64 {
    match data(app, pos).get(key) {
        Some(Value::Int(n)) => *n as f64,
        Some(Value::Float(n)) => *n,
        other => panic!("{key} at {pos} is {other:?}"),
    }
}

fn stored(app: &App, pos: IVec3) -> u64 {
    app.world()
        .get::<EnergyBuffer>(entity(app, pos))
        .unwrap()
        .stored
}

fn disabled(app: &App, pos: IVec3) -> bool {
    app.world()
        .resource::<ScriptRuntime>()
        .is_disabled(Caller::Block(pos))
}

fn v(x: i32, y: i32, z: i32) -> IVec3 {
    IVec3::new(x, y, z)
}

#[test]
fn the_index_knows_machines_hooks() {
    let index = ScriptIndex::new(content(), &runtime());
    let counter = index.block(content(), block("test:counter")).unwrap();
    assert!(counter.tick && !counter.recipe_finished);
    let oven = index.block(content(), block("test:oven")).unwrap();
    assert!(oven.recipe_finished && !oven.tick);
    assert!(index.any_tick());
    // With no scripts, no machine ticks, and none are looked through.
    let none = ScriptIndex::new(
        content(),
        &ScriptRuntime::new(Side::Server, Default::default(), default()),
    );
    assert!(!none.any_tick());
}

/// A script says what its machine's doing, on one line and cut to a
/// length that fits its screen, until it takes it back; it's saved. A
/// machine with no script has none.
#[test]
fn a_script_sets_its_machines_status() {
    let mut app = app();
    let at = v(4, 4, 4);
    set(&mut app, &[(at, block("test:talker"))]);
    ticks(&mut app, 5);
    let status = |app: &App| {
        let entity = app.world().resource::<BlockEntities>().get(at).unwrap();
        app.world().get::<MachineStatus>(entity).unwrap().clone()
    };
    let said = status(&app);
    assert_eq!(said.0, "Too dark");
    let data = data(&app, at);
    assert_eq!(data["none"], Value::Bool(true));
    assert_eq!(data["changed"], Value::Bool(true));
    assert_eq!(data["again"], Value::Bool(false));
    assert_eq!(data["said"], Value::Text("Too dark".into()));
    let state = block("test:talker");
    use defaria_core::block_entity::BlockEntityPart;
    let load = |state| MachineStatus::load(&said.save(content()), 1, state, content());
    assert_eq!(load(state), Some(said.clone()));
    assert_eq!(load(block("fixture:crate")), None);
    ticks(&mut app, 8);
    assert_eq!(
        status(&app).0,
        "é".repeat(defaria_core::machine::MAX_STATUS)
    );
    ticks(&mut app, 12);
    assert_eq!(status(&app), MachineStatus::default());
}

fn put(app: &mut App, pos: IVec3, group: &str, item: ItemState, count: u32) {
    let e = entity(app, pos);
    let mut slots = app.world_mut().get_mut::<Slots>(e).unwrap();
    let group = slots.group_mut(group).unwrap();
    assert!(
        group
            .insert(content(), ItemStack::new(item, count))
            .is_none()
    );
}

/// Catches the chunk up on `missed` ticks away, with time standing still
/// so nothing else runs.
fn catch_up(app: &mut App, missed: u64) {
    app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
        Duration::ZERO,
    ));
    app.update();
    // A non-aligned world clock, as after a restart or /time set.
    app.world_mut().resource_mut::<NetworkClock>().ticks += missed;
    let now = 10_001 + app.world().resource::<NetworkClock>().ticks;
    app.world_mut()
        .resource_mut::<defaria_core::day::WorldTime>()
        .ticks = now;
    let chunk = app
        .world()
        .resource::<ChunkMap>()
        .get(ChunkCoord(IVec3::ZERO))
        .unwrap();
    app.world_mut()
        .entity_mut(chunk)
        .insert(crate::streaming::SimulatedUntil(now - missed));
    for _ in 0..3 {
        app.update();
    }
}

/// Iron ore, which smelts in 80 ticks for 2 kJ.
fn iron_ore() -> ItemState {
    let stone = content().item("fixture:stone").unwrap();
    stone.state(&[("ore", "fixture:iron")]).unwrap()
}

/// Places a machine at `at` with eight ores and a full buffer.
fn smelter(app: &mut App, at: IVec3, id: &str) {
    set(app, &[(at, block(id))]);
    put(app, at, "input", iron_ore(), 8);
    let e = entity(app, at);
    app.world_mut().get_mut::<EnergyBuffer>(e).unwrap().stored = 100_000;
}

const OVEN_AT: IVec3 = IVec3::new(4, 4, 4);

/// A script sets how fast its machine smelts: at a quarter speed it makes
/// a quarter as many in the same time and uses a quarter of the energy,
/// so each still takes 2 kJ.
#[test]
fn a_script_sets_its_machines_speed() {
    let machines = [
        (v(2, 4, 4), "test:crawler", 0.25, 1),
        (v(5, 4, 4), "test:ambler", 0.75, 3),
        (v(8, 4, 4), "test:racer", 1.5, 6),
        (v(11, 4, 4), "test:stopped", 0.0, 0),
    ];
    let mut app = app();
    for (at, id, ..) in machines {
        smelter(&mut app, at, id);
    }
    // Their scripts have run by the next tick.
    ticks(&mut app, 1);
    for (at, id, speed, _) in machines {
        let data = data(&app, at);
        assert_eq!(number(&app, at, "first"), 1.0, "{id}");
        assert_eq!(data["changed"], Value::Bool(true), "{id}");
        assert_eq!(data["again"], Value::Bool(false), "{id}");
        assert_eq!(number(&app, at, "now"), speed, "{id}");
    }
    // 320 ticks smelt four at the usual speed.
    ticks(&mut app, 321);
    for (at, id, _, made) in machines {
        let slots = app.world().get::<Slots>(entity(&app, at)).unwrap();
        assert_eq!(slots.group("output").unwrap().total(), made, "{id}");
        let used = 100_000 - stored(&app, at);
        // The next has begun, a few ticks in.
        let most = made * 2000 + 200;
        assert!((made * 2000..=most).contains(&used), "{id}: {used}");
    }
}

/// A speed outside what's allowed is an error and changes nothing, and so
/// is any on a machine with nothing to run at it.
#[test]
fn a_wrong_speed_is_refused() {
    let mut app = app();
    let none = v(8, 4, 4);
    set(
        &mut app,
        &[
            (OVEN_AT, block("test:crawler")),
            (none, block("test:speedless")),
        ],
    );
    app.world_mut().write_message(BlockUsed {
        pos: OVEN_AT,
        player: None,
    });
    app.update();
    app.update();
    let governor = data(&app, OVEN_AT);
    assert_eq!(governor["refused"], Value::Bool(true));
    assert_eq!(governor["still"], Value::Float(0.25));
    let speedless = data(&app, none);
    assert_eq!(speedless["none"], Value::Bool(true));
    let Value::Text(error) = &speedless["error"] else {
        panic!("{speedless:?}");
    };
    assert!(error.contains("no speed"), "{error}");
}

/// A burner at a quarter speed makes a quarter of the power for four
/// times as long: the same energy from its fuel, and lit throughout. One
/// stopped part way goes dark, keeping what's left of its fuel.
#[test]
fn a_slow_burner_gets_as_much_from_its_fuel() {
    let mut app = app();
    set(&mut app, &[(OVEN_AT, block("test:boiler"))]);
    let kindling = content().default_item("test:kindling").unwrap();
    put(&mut app, OVEN_AT, "fuel", kindling, 2);
    let e = entity(&app, OVEN_AT);
    ticks(&mut app, 4);
    // 100 W for a second at the usual speed: 25 J a second at this one.
    for second in 1..=4 {
        ticks(&mut app, 20);
        let made = stored(&app, OVEN_AT);
        assert!((25 * second..=25 * second + 5).contains(&made), "{made}");
        assert!(app.world().get::<MachineActive>(e).unwrap().0);
    }
    app.world_mut()
        .entity_mut(e)
        .insert(MachineSpeed::of(0.0).unwrap());
    let (made, left) = (
        stored(&app, OVEN_AT),
        app.world().get::<Burning>(e).unwrap().clone(),
    );
    ticks(&mut app, 20);
    assert!(!app.world().get::<MachineActive>(e).unwrap().0);
    assert_eq!(stored(&app, OVEN_AT), made);
    assert_eq!(app.world().get::<Burning>(e).unwrap().clone(), left);
    // Both burn out in the end, 100 J each.
    app.world_mut()
        .entity_mut(e)
        .insert(MachineSpeed::of(1.5).unwrap());
    ticks(&mut app, 60);
    assert_eq!(stored(&app, OVEN_AT), 200);
}

/// A slow machine goes by its recipe on every tick, over what else calls
/// it active or not, so it doesn't blink on the ticks it does no work.
#[test]
fn a_slow_furnace_doesnt_blink() {
    let mut app = app();
    set(&mut app, &[(OVEN_AT, block("test:crawler"))]);
    let e = entity(&app, OVEN_AT);
    ticks(&mut app, 2);
    let stays = |app: &mut App, wanted: bool| {
        for tick in 0..8 {
            app.world_mut().entity_mut(e).insert(MachineActive(!wanted));
            ticks(app, 1);
            let active = app.world().get::<MachineActive>(e).unwrap().0;
            assert_eq!(active, wanted, "tick {tick}");
        }
    };
    stays(&mut app, false);
    app.world_mut().get_mut::<EnergyBuffer>(e).unwrap().stored = 100_000;
    put(&mut app, OVEN_AT, "input", iron_ore(), 1);
    ticks(&mut app, 4);
    stays(&mut app, true);
    // Waiting for power long enough darkens it, including on skipped ticks.
    app.world_mut().get_mut::<EnergyBuffer>(e).unwrap().stored = 0;
    ticks(&mut app, 14);
    stays(&mut app, false);
}

/// A slow burner whose buffer is all but full, drained as fast as it
/// makes, has room for its next tick of burning only by the time it comes:
/// it stays lit until then.
#[test]
fn a_slow_burner_with_a_full_buffer_doesnt_blink() {
    let mut app = app();
    set(&mut app, &[(OVEN_AT, block("test:boiler"))]);
    let e = entity(&app, OVEN_AT);
    let kindling = content().default_item("test:kindling").unwrap();
    put(&mut app, OVEN_AT, "fuel", kindling, 5);
    ticks(&mut app, 8);
    // A tick of burning makes 5 J, every fourth tick: 25 W. After
    // each there's room for 2 J more, and for 7 J by the next.
    let mut energy = app.world_mut().get_mut::<EnergyBuffer>(e).unwrap();
    energy.stored = energy.capacity - 2;
    for tick in 0..40 {
        let mut energy = app.world_mut().get_mut::<EnergyBuffer>(e).unwrap();
        energy.drain(crate::network::per_tick(25, tick));
        ticks(&mut app, 1);
        assert!(
            app.world().get::<MachineActive>(e).unwrap().0,
            "tick {tick}"
        );
    }
}

/// The speed is saved with the machine, and a machine saved without one
/// (or whose script is gone) has the usual one (or none).
#[test]
fn a_machines_speed_is_saved() {
    use defaria_core::block_entity::BlockEntityPart;
    let state = block("test:crawler");
    let speed = MachineSpeed::of(0.75).unwrap();
    let saved = speed.save(content());
    let load = |value: &Value, state| MachineSpeed::load(value, 1, state, content());
    assert_eq!(load(&saved, state), Some(speed));
    assert_eq!(MachineSpeed::new(state, content()), Some(default()));
    assert_eq!(load(&Value::Int(-5), state), Some(default()));
    assert_eq!(load(&saved, block("fixture:electric_furnace")), None);
}

/// A slowed machine whose chunk was away makes, and burns, what it would
/// have at the speed it was left at.
#[test]
fn a_slowed_machine_catches_up_at_its_speed() {
    let smelters = [
        (v(2, 4, 4), "test:crawler"),
        (v(5, 4, 4), "test:ambler"),
        (v(8, 4, 4), "test:racer"),
    ];
    let boiler = v(11, 4, 4);
    let start = || {
        let mut app = app();
        for (at, id) in smelters {
            smelter(&mut app, at, id);
        }
        set(&mut app, &[(boiler, block("test:boiler"))]);
        let kindling = content().default_item("test:kindling").unwrap();
        put(&mut app, boiler, "fuel", kindling, 5);
        ticks(&mut app, 1);
        app
    };
    let result = |app: &App, at| {
        let e = entity(app, at);
        let world = app.world();
        (
            world.get::<Slots>(e).unwrap().clone(),
            world.get::<RecipeProgress>(e).map(|recipe| recipe.ticks),
            world.get::<Burning>(e).cloned(),
            stored(app, at),
        )
    };
    let mut loaded = start();
    ticks(&mut loaded, 201);
    let mut away = start();
    catch_up(&mut away, 201);
    for (at, id) in smelters.into_iter().chain([(boiler, "test:boiler")]) {
        assert_eq!(result(&away, at), result(&loaded, at), "{id}");
    }
    // Ten seconds at a quarter of 100 W.
    let made = stored(&away, boiler);
    assert!((250..=260).contains(&made), "{made}");
}

/// A block says which of its sides it fills, and a definition has its
/// stats: glass fills them all, a slab only its bottom, a wire none.
#[test]
fn a_script_reads_what_covers_a_side_and_a_blocks_stats() {
    let mut app = app();
    let above = OVEN_AT + IVec3::Y;
    set(&mut app, &[(OVEN_AT, block("test:crawler"))]);
    for (id, covered, other) in [
        ("fixture:glass", true, true),
        ("fixture:slab(fixture:stone)", true, false),
        ("fixture:wire", false, false),
        ("air", false, false),
    ] {
        set(&mut app, &[(above, block(id))]);
        let data = data(&app, OVEN_AT);
        assert_eq!(data["covered"], Value::Bool(covered), "{id}");
        assert_eq!(data["other"], Value::Bool(other), "{id}");
        let hardness = content().state(block(id)).stat("hardness").unwrap_or(-1.0);
        assert_eq!(
            number(&app, OVEN_AT, "hardness"),
            f64::from(hardness),
            "{id}"
        );
    }
}

/// A script is told what a recipe took in the machine that ran it, not
/// what the recipe says.
#[test]
fn a_recipe_is_told_as_its_machine_runs_it() {
    let press = machine_file(
        "press",
        &format!(
            r#"{PORTS}, energy: {{ capacity: 100000, max_in: 1000 }}, slots: {{ input: 1, output: 1 }}, recipes: {{ tags: "smelting", speed: 2, energy: 3 }}"#
        ),
        "",
    )
    .replace(r#"script: "press","#, "");
    let content = Content::from_mods(test_mods(&[("blocks/press.json5", &press)]));
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    let press = content.default_state("test:press").unwrap();
    let oven = content.default_state("fixture:electric_furnace").unwrap();
    let id = "fixture:smelt_ore[ore=fixture:iron]";
    let lua = Lua::new();
    let told = |state| {
        let table = recipe_table(&lua, &content, state, id).unwrap();
        let number = |key: &str| table.get::<f64>(key).unwrap();
        (number("ticks"), number("energy"))
    };
    assert_eq!(told(oven), (80.0, 2000.0));
    assert_eq!(told(press), (40.0, 6000.0));
}

/// `on_tick` runs once a network tick, with the tick's length, and an
/// error in one machine's disables only that machine.
#[test]
fn machines_tick_and_an_error_disables_only_its_own() {
    let mut app = app();
    let (good, bad) = (v(4, 4, 4), v(9, 4, 4));
    set(
        &mut app,
        &[(good, block("test:counter")), (bad, block("test:counter"))],
    );
    let start = int(&app, good, "ticks");
    ticks(&mut app, 10);
    assert_eq!(int(&app, good, "ticks") - start, 10);
    assert_eq!(data(&app, good)["dt"], Value::Float(0.05));
    // It failed on its third tick, which left its data as it was, and it
    // runs no more.
    assert!(disabled(&app, bad));
    assert!(!disabled(&app, good));
    assert_eq!(int(&app, bad, "ticks"), 2);
    ticks(&mut app, 5);
    assert_eq!(int(&app, bad, "ticks"), 2);
    assert_eq!(int(&app, good, "ticks") - start, 15);
}

/// A machine with no `max_generate` makes nothing however it asks, and
/// one that writes its stored energy fails; neither has any energy, and
/// the books balance.
#[test]
fn a_script_cannot_make_energy_from_nothing() {
    let mut app = app();
    let (thief, forger) = (v(2, 4, 4), v(6, 4, 4));
    set(
        &mut app,
        &[(thief, block("test:thief")), (forger, block("test:forger"))],
    );
    ticks(&mut app, 20);
    assert_eq!(stored(&app, thief), 0);
    assert_eq!(int(&app, thief, "made"), 0);
    assert_eq!(int(&app, thief, "taken"), 0);
    assert!(!disabled(&app, thief));
    assert_eq!(stored(&app, forger), 0);
    assert!(disabled(&app, forger));
    assert_eq!(app.world().resource::<EnergyReport>().generated, 0);
}

/// A machine with `max_generate` makes no more than that a second, however
/// much it asks for, and nothing outside `on_tick`; and taking spends what
/// it holds.
#[test]
fn generating_is_capped_by_max_generate_and_only_in_on_tick() {
    let mut app = app();
    let dynamo = v(4, 4, 4);
    set(&mut app, &[(dynamo, block("test:dynamo"))]);
    let before = stored(&app, dynamo);
    ticks(&mut app, 20);
    // 100 W for a second.
    assert_eq!(stored(&app, dynamo) - before, 100);
    let report = app.world().resource::<EnergyReport>();
    assert_eq!(report.generated, stored(&app, dynamo));
    assert_eq!(int(&app, dynamo, "made") as u64, stored(&app, dynamo));

    app.world_mut().write_message(BlockUsed {
        pos: dynamo,
        player: None,
    });
    app.update();
    app.update();
    assert_eq!(int(&app, dynamo, "used"), 0);
    assert_eq!(int(&app, dynamo, "max"), 100);

    // Full, it makes nothing more.
    ticks(&mut app, 300);
    assert_eq!(stored(&app, dynamo), 1000);
    assert_eq!(app.world().resource::<EnergyReport>().generated, 1000);
}

fn fluid_at(app: &mut App, pos: IVec3) -> u64 {
    app.world_mut()
        .run_system_once(move |voxels: Voxels| voxels.fluid_amount(pos) as u64)
        .unwrap()
}

fn stone() -> ItemState {
    content().default_item("fixture:stone").unwrap()
}

/// Fluid drawn from the world, moved between tanks and poured back out,
/// and items moved between slot groups, are never more or less than
/// there were.
#[test]
fn tanks_and_slots_move_what_they_hold_and_nothing_more() {
    let mut app = app();
    let at = v(4, 4, 4);
    let (below, above) = (at - IVec3::Y, at + IVec3::Y);
    set(
        &mut app,
        &[(at, block("test:mover")), (below, block("fixture:water"))],
    );
    let e = entity(&app, at);
    app.world_mut()
        .get_mut::<Slots>(e)
        .unwrap()
        .group_mut("input")
        .unwrap()
        .insert(content(), ItemStack::new(stone(), 23));
    let total = |app: &mut App| {
        let tanks = app.world().get::<Tanks>(entity(app, at)).unwrap().clone();
        fluid_at(app, below) + fluid_at(app, above) + tanks.total("fixture:water")
    };
    assert_eq!(total(&mut app), FULL_FLUID as u64);
    for _ in 0..12 {
        ticks(&mut app, 1);
        assert_eq!(total(&mut app), FULL_FLUID as u64);
    }
    // It drew 300 a tick until the water was gone, moved 200 a tick and
    // poured 100: 1,200 poured would be more than there was.
    assert_eq!(int(&app, at, "drawn"), 1000);
    assert_eq!(int(&app, at, "moved"), 1000);
    assert_eq!(int(&app, at, "poured"), 1000);
    assert_eq!(fluid_at(&mut app, below), 0);
    assert_eq!(fluid_at(&mut app, above), 1000);

    let slots = app.world().get::<Slots>(entity(&app, at)).unwrap();
    assert_eq!(slots.group("input").unwrap().total(), 3);
    assert_eq!(
        slots.group("output").unwrap().slots,
        [
            Some(ItemStack::new(stone(), 10)),
            Some(ItemStack::new(stone(), 10))
        ]
    );
    assert_eq!(int(&app, at, "items"), 20);
    assert_eq!(data(&app, at)["first"], Value::Text("fixture:stone".into()));
    assert_eq!(int(&app, at, "slots"), 2);
    assert_eq!(int(&app, at, "sizes"), 100_020);
    assert_eq!(int(&app, at, "ports"), 2);
}

/// A tank pouring further than one step from its machine fails.
#[test]
fn a_machine_reaches_only_the_blocks_next_to_it() {
    let mut app = app();
    let at = v(4, 4, 4);
    set(&mut app, &[(at, block("test:reacher"))]);
    ticks(&mut app, 2);
    assert!(disabled(&app, at));
}

/// A machine another's script breaks drops as its own item, with what its
/// slots held in it, each once, and doesn't tick any more, though it was
/// due on the same step.
#[test]
fn a_machine_broken_by_another_drops_and_stops() {
    let mut app = app();
    let at = (0..14)
        .map(|x| v(x, 4, 4))
        .find(|&at| tick_slot(at, 3) == tick_slot(at + IVec3::X, 3))
        .unwrap();
    let ghost = at + IVec3::X;
    set(
        &mut app,
        &[(at, block("test:wrecker")), (ghost, block("test:ghost"))],
    );
    let e = entity(&app, ghost);
    let mut slots = app.world_mut().get_mut::<Slots>(e).unwrap();
    let store = slots.group_mut("store").unwrap();
    store.insert(content(), ItemStack::new(stone(), 12));
    set(&mut app, &[(at + IVec3::Y, block("fixture:stone"))]);
    ticks(&mut app, 3);
    assert!(app.world().resource::<BlockEntities>().get(ghost).is_none());
    let world = app.world_mut();
    let mut lying: Vec<_> = (world
        .query::<&crate::dropped_item::DroppedItem>()
        .iter(world))
    .map(|item| {
        let name = content().saved_item_name(item.stack.item).unwrap();
        (name, item.stack.count, item.stack.data.packed.clone())
    })
    .collect();
    let Some((own, 1, Some(packed))) = lying.pop() else {
        panic!("one ghost, with something in it");
    };
    assert_eq!(own, "test:ghost");
    assert!(lying.is_empty(), "{lying:?}");
    let [inside] = &packed.about.items[..] else {
        panic!("{:?}", packed.about);
    };
    assert_eq!((inside.item, inside.count), (stone(), 12));
}

/// Once a network tick's machines have used its steps, the rest skip
/// it, and the next tick starts with them, so every machine gets its
/// turn.
#[test]
fn machine_ticks_share_the_ticks_steps_in_turn() {
    let mut app = app();
    // In the same slot, so they share its steps.
    let counters: [IVec3; 3] = in_slot(v(0, 4, 0), 1, 3).try_into().unwrap();
    let counter = block("test:counter");
    set(&mut app, &counters.map(|pos| (pos, counter)));
    // Any call spends this, so one machine ticks a tick.
    app.world_mut()
        .resource_mut::<HookSettings>()
        .steps_per_tick = 1;
    let start = counters.map(|pos| int(&app, pos, "ticks"));
    ticks(&mut app, 6);
    for (pos, start) in counters.into_iter().zip(start) {
        assert_eq!(int(&app, pos, "ticks") - start, 2, "{pos}");
    }
}

/// Machines in one slot share its time too: once it's spent only the
/// first of them ticks, and the next tick starts with the rest.
#[test]
fn machine_ticks_share_the_ticks_time_in_turn() {
    let mut app = app();
    let counters: [IVec3; 3] = in_slot(v(0, 4, 0), 1, 3).try_into().unwrap();
    let counter = block("test:counter");
    set(&mut app, &counters.map(|pos| (pos, counter)));
    app.world_mut().resource_mut::<HookSettings>().time_per_tick = Duration::ZERO;
    let start = counters.map(|pos| int(&app, pos, "ticks"));
    ticks(&mut app, 6);
    for (pos, start) in counters.into_iter().zip(start) {
        assert_eq!(int(&app, pos, "ticks") - start, 2, "{pos}");
    }
}

/// Machines' `on_tick`s are spread over the fixed steps between network
/// ticks, so no one step runs them all; each still runs once a tick.
#[test]
fn machine_ticks_are_spread_over_the_steps_between_network_ticks() {
    let mut app = app();
    let mut counters = in_slot(v(0, 4, 0), 0, 2);
    counters.extend(in_slot(v(0, 6, 0), 1, 2));
    counters.extend(in_slot(v(0, 8, 0), 2, 2));
    let counter = block("test:counter");
    let placed: Vec<_> = counters.iter().map(|&pos| (pos, counter)).collect();
    set(&mut app, &placed);
    ticks(&mut app, 1);
    let start: Vec<i64> = counters
        .iter()
        .map(|&pos| int(&app, pos, "ticks"))
        .collect();
    let ticked = |app: &App| -> Vec<i64> {
        counters
            .iter()
            .zip(&start)
            .map(|(&pos, start)| int(app, pos, "ticks") - start)
            .collect()
    };
    // On the network tick's own step, only the first slot's.
    to_network_tick(&mut app, 1);
    assert_eq!(ticked(&app), [1, 1, 0, 0, 0, 0]);
    ticks(&mut app, 0);
    assert_eq!(ticked(&app), [1; 6]);
    ticks(&mut app, 4);
    assert_eq!(ticked(&app), [5; 6]);
}

/// A tank pouring at a position no world reaches, or so far that the
/// distance overflows, gets an error, not a crash.
#[test]
fn pouring_out_of_the_world_is_an_error() {
    let mut app = app();
    let (far, corner) = (v(4, 4, 4), v(8, 4, 4));
    let stretcher = block("test:stretcher");
    set(&mut app, &[(far, stretcher), (corner, stretcher)]);
    ticks(&mut app, 2);
    // Each failed (so its count wasn't saved), and is disabled.
    for at in [far, corner] {
        assert_eq!(int(&app, at, "ticks"), 0);
        assert!(disabled(&app, at));
    }
}

/// A machine's script reads the light, and sets it active.
#[test]
fn a_machine_reads_the_light_and_sets_itself_active() {
    let mut app = app();
    let at = v(4, 4, 4);
    let chunk = app
        .world()
        .resource::<ChunkMap>()
        .get(ChunkCoord(IVec3::ZERO))
        .unwrap();
    app.world_mut()
        .get_mut::<ChunkLight>(chunk)
        .unwrap()
        .set_at(at + IVec3::Y, Light::new(12, [3, 0, 0]));
    set(&mut app, &[(at, block("test:meter"))]);
    ticks(&mut app, 1);
    assert_eq!(int(&app, at, "sky"), 12);
    assert_eq!(int(&app, at, "red"), 3);
    let data = data(&app, at);
    assert_eq!(data["iron"], Value::Text("Iron".into()));
    assert_eq!(data["metal"], Value::Bool(true));
    assert_eq!(data["nothing"], Value::Bool(true));
    // A block's item is in its block's tags.
    assert_eq!(data["cuttable"], Value::Bool(true));
    // Matchers, as mod files write them.
    for (key, expected) in [
        ("is_meter", true),
        ("is_planks", false),
        ("not_planks", true),
        ("birch", true),
        ("oak", false),
        ("tagged", true),
        ("unqualified", true),
        ("no_tag", false),
        ("mixed", true),
        ("number", true),
        ("wrong_key", true),
        ("unknown_key", true),
        ("no_item", true),
    ] {
        assert_eq!(data[key], Value::Bool(expected), "{key}");
    }
    let active = app
        .world()
        .get::<defaria_core::machine::MachineActive>(entity(&app, at))
        .unwrap();
    assert!(active.0);
}

/// A machine whose network reaches into a chunk whose conduits aren't
/// known doesn't tick until it loads.
#[test]
fn a_machine_on_a_frozen_network_doesnt_tick() {
    let mut app = app();
    spawn(&mut app, IVec3::X, Chunk::default());
    app.update();
    let at = v(12, 4, 4);
    let mut voxels = vec![(at, block("test:counter"))];
    voxels.extend((13..20).map(|x| (v(x, 4, 4), block("fixture:wire"))));
    set(&mut app, &voxels);
    ticks(&mut app, 2);
    let saved = unload_chunk(&mut app, IVec3::X);
    crate::network::remembered::forget_unloaded(app.world_mut(), IVec3::X);
    app.update();
    let frozen = int(&app, at, "ticks");
    ticks(&mut app, 10);
    assert_eq!(int(&app, at, "ticks"), frozen);

    spawn(&mut app, IVec3::X, saved);
    app.update();
    app.update();
    ticks(&mut app, 10);
    assert!(int(&app, at, "ticks") >= frozen + 9);
}

/// A recipe machine's script hears of each recipe it finishes.
#[test]
fn finishing_a_recipe_runs_on_recipe_finished() {
    let mut app = app();
    let at = v(4, 4, 4);
    set(&mut app, &[(at, block("test:oven"))]);
    let ore = content()
        .item("fixture:stone")
        .unwrap()
        .state(&[("ore", "fixture:iron")])
        .unwrap();
    let e = entity(&app, at);
    app.world_mut()
        .get_mut::<Slots>(e)
        .unwrap()
        .group_mut("input")
        .unwrap()
        .insert(content(), ItemStack::new(ore, 2));
    app.world_mut().get_mut::<EnergyBuffer>(e).unwrap().stored = 100_000;
    // Each smelt takes 4 seconds: 80 ticks.
    ticks(&mut app, 79);
    assert_eq!(int(&app, at, "done"), 0);
    ticks(&mut app, 2);
    assert_eq!(int(&app, at, "done"), 1);
    let data = data(&app, at);
    assert_eq!(
        data["last"],
        Value::Text("fixture:smelt_ore[ore=fixture:iron]".into())
    );
    assert_eq!(data["kind"], Value::Text("smelting".into()));
    // Its script can't put the ingot in the input, as a tube or the
    // player's hand couldn't.
    assert_eq!(int(&app, at, "back"), 0);
    let slots = app.world().get::<Slots>(entity(&app, at)).unwrap();
    assert_eq!(slots.group("output").unwrap().total(), 1);
    ticks(&mut app, 80);
    assert_eq!(int(&app, at, "done"), 2);
    assert_eq!(int(&app, at, "back"), 0);
}

/// Machines that finish recipes on the same tick share that tick's pool
/// of steps: once it's spent the rest of their `on_recipe_finished`s wait
/// for the next tick, and none is lost.
#[test]
fn recipe_hooks_share_a_ticks_steps() {
    let mut app = app();
    let ovens: Vec<IVec3> = (0..3).map(|i| v(2 + 2 * i, 4, 4)).collect();
    set(
        &mut app,
        &ovens
            .iter()
            .map(|&pos| (pos, block("test:oven")))
            .collect::<Vec<_>>(),
    );
    let ore = content()
        .item("fixture:stone")
        .unwrap()
        .state(&[("ore", "fixture:iron")])
        .unwrap();
    for &pos in &ovens {
        let e = entity(&app, pos);
        app.world_mut()
            .get_mut::<Slots>(e)
            .unwrap()
            .group_mut("input")
            .unwrap()
            .insert(content(), ItemStack::new(ore, 1));
        app.world_mut().get_mut::<EnergyBuffer>(e).unwrap().stored = 100_000;
    }
    // Any call spends this, so one hook runs a tick.
    app.world_mut()
        .resource_mut::<HookSettings>()
        .steps_per_tick = 1;
    let done = |app: &App| ovens.iter().map(|&pos| int(app, pos, "done")).sum::<i64>();
    // They all finish on tick 80.
    ticks(&mut app, 79);
    assert_eq!(done(&app), 0);
    ticks(&mut app, 1);
    assert_eq!(done(&app), 1);
    ticks(&mut app, 1);
    assert_eq!(done(&app), 2);
    ticks(&mut app, 1);
    assert_eq!(done(&app), 3);
    ticks(&mut app, 5);
    assert_eq!(done(&app), 3);
}

/// A machine broken and replaced by another of its kind before the old
/// one's `on_recipe_finished` ran doesn't get the old one's.
#[test]
fn a_replaced_machine_doesnt_get_the_old_ones_recipe_hook() {
    let mut app = app();
    let ovens: Vec<IVec3> = (0..4).map(|i| v(2 + 2 * i, 4, 4)).collect();
    set(
        &mut app,
        &ovens
            .iter()
            .map(|&pos| (pos, block("test:oven")))
            .collect::<Vec<_>>(),
    );
    let ore = content()
        .item("fixture:stone")
        .unwrap()
        .state(&[("ore", "fixture:iron")])
        .unwrap();
    for &pos in &ovens {
        let e = entity(&app, pos);
        app.world_mut()
            .get_mut::<Slots>(e)
            .unwrap()
            .group_mut("input")
            .unwrap()
            .insert(content(), ItemStack::new(ore, 1));
        app.world_mut().get_mut::<EnergyBuffer>(e).unwrap().stored = 100_000;
    }
    // One hook a tick, so the last oven's waits three ticks.
    app.world_mut()
        .resource_mut::<HookSettings>()
        .steps_per_tick = 1;
    ticks(&mut app, 80);
    let last = *ovens.last().unwrap();
    let old = entity(&app, last);
    set(&mut app, &[(last, BlockState::AIR)]);
    set(&mut app, &[(last, block("test:oven"))]);
    assert_ne!(entity(&app, last), old);
    ticks(&mut app, 5);
    assert_eq!(int(&app, last, "done"), 0);
    for &pos in &ovens[..3] {
        assert_eq!(int(&app, pos, "done"), 1);
    }
}

/// Past its cap the queue of `on_recipe_finished`s drops new ones, so
/// machines finishing faster than their hooks run can't grow it forever.
#[test]
fn the_recipe_hook_queue_is_capped() {
    let mut pending = PendingRecipeHooks::default();
    for i in 0..MAX_WAITING + 10 {
        let done = RecipeFinished {
            pos: IVec3::new(i as i32, 0, 0),
            recipe: "test:r".into(),
        };
        pending.push(done, None);
    }
    assert_eq!(pending.hooks.len(), MAX_WAITING);
    assert!(pending.dropping.dropping());
}

/// A scripted machine whose script acts over time catches up only
/// through its script: one whose script defines `on_catch_up` is handed
/// the seconds its chunk missed, once; one whose script doesn't (the
/// counter) resumes unchanged. One with only block hooks catches up as
/// any machine does.
#[test]
fn scripted_machines_catch_up_only_through_on_catch_up() {
    let mut app = app();
    let (catcher, counter, charger) = (v(2, 4, 4), v(6, 4, 4), v(10, 4, 4));
    set(
        &mut app,
        &[
            (catcher, block("test:catcher")),
            (counter, block("test:counter")),
            (charger, block("test:charger")),
        ],
    );
    ticks(&mut app, 3);
    let counted = int(&app, counter, "ticks");
    catch_up(&mut app, 1_800);
    assert_eq!(int(&app, catcher, "calls"), 1);
    assert_eq!(int(&app, catcher, "seconds"), 90);
    assert_eq!(int(&app, counter, "ticks"), counted);
    // A script with only block hooks doesn't stop its machine catching
    // up: 90 seconds of 100 W fill its buffer.
    let energy = app
        .world()
        .get::<EnergyBuffer>(entity(&app, charger))
        .copied()
        .unwrap();
    assert_eq!(energy.stored, energy.capacity);
}

#[test]
fn a_script_reads_and_resets_its_own_machine_sides() {
    let mut app = app();
    let at = v(4, 4, 4);
    set(&mut app, &[(at, block("test:router"))]);
    ticks(&mut app, 4);
    assert!(!disabled(&app, at));
    assert_eq!(data(&app, at)["face"], Value::Text("west".into()));
    let ports = app
        .world()
        .get::<crate::machine::Ports>(entity(&app, at))
        .unwrap();
    assert_eq!(ports.0.len(), 2);
    assert_eq!(ports.0[0].face, defaria_core::content::Direction::Up);
}
