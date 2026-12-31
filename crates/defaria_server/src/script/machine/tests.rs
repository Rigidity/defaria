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
    machine::{EnergyBuffer, MachineStatus, Slots, Tanks},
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

const HEAPER: &str = r#"
-- Moves what's in `input` onto `heap`, which has as many slots as it needs,
-- and what's in `heap` to `output`, once.
function on_tick(m)
    if m.data.before then return end
    m.data.before = #m.slots.heap
    m.data.on = m.slots.input:move(1, m.slots.heap)
    m.data.after = #m.slots.heap
    m.data.weight = m.slots.heap.weight
    m.data.limit = m.slots.heap.max_weight
    m.data.none = m.slots.input.max_weight == nil
    m.data.off = m.slots.heap:move(1, "output", 7)
    m.data.count = m.slots.heap:count()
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
        ], slots: { items: 1 }"#,
        "ticks: 0",
    );
    let probe = machine_file(
        "probe",
        r#"slots: { items: 1 }, energy: { capacity: 100 },
            drill: { blocks: "fixture:stone", radius: 0, depth: 2, energy: 10 }"#,
        "",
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
    let heaper = machine_file(
        "heaper",
        "slots: { input: 1, heap: { max_weight: 60 }, output: 1 }",
        "",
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
    let wrecker = machine_file("wrecker", "", "");
    let ghost = machine_file("ghost", "slots: { store: 1 }", "");
    test_mods(&[
        (
            "blocks/replacing.json5",
            &machine_file("replacing", "tanks: { supply: { capacity: 1 } }", ""),
        ),
        (
            "scripts/replacing.luau",
            r#"
function on_use(m)
    local old = m.tanks.supply
    assert(m:destroy())
    assert(m:set("fixture:test_plot"))
    assert(not pcall(function() old:evaporate(20) end))
    assert(not pcall(function() m.tanks.supply:draw("east", 20) end))
    m:neighbour("up"):set("fixture:stone")
end
"#,
        ),
        ("blocks/probe.json5", &probe),
        (
            "scripts/probe.luau",
            r#"
function on_tick(m)
    if m.energy.stored == 0 or m.data.done then return end
    m.data.first = m:drill()
    m.data.again = pcall(function() m:drill() end)
    m.data.done = true
end
function on_use(m)
    m.data.outside = pcall(function() m:drill() end)
end
"#,
        ),
        ("blocks/router.json5", &router),
        (
            "scripts/router.luau",
            r#"
function on_tick(m)
    m.data.ticks += 1
    if m.data.ticks == 1 then
        assert(m:set_port("fixture:item", "west", "input", "up"))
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
    end
end
"#,
        ),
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
        ("blocks/heaper.json5", &heaper),
        ("blocks/reacher.json5", &reacher),
        ("blocks/stretcher.json5", &stretcher),
        ("blocks/meter.json5", &meter),
        ("blocks/oven.json5", &oven),
        ("scripts/counter.luau", COUNTER),
        ("scripts/thief.luau", THIEF),
        ("scripts/forger.luau", FORGER),
        ("scripts/dynamo.luau", DYNAMO),
        ("scripts/mover.luau", MOVER),
        ("scripts/heaper.luau", HEAPER),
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
    app_with(())
}

fn app_with<M>(plugins: impl bevy::app::Plugins<M>) -> App {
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
            ScriptPlugin,
            MachineScriptPlugin,
            crate::catch_up::CatchUpPlugin,
        ))
        .init_resource::<defaria_core::day::WorldTime>();
    app.add_plugins(plugins);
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

/// A group limited by weight takes and gives items like any other, and says
/// what it holds and may hold.
#[test]
fn a_group_limited_by_weight_grows_as_scripts_move_items() {
    let mut app = app();
    let at = v(4, 4, 4);
    set(&mut app, &[(at, block("test:heaper"))]);
    let e = entity(&app, at);
    let mut slots = app.world_mut().get_mut::<Slots>(e).unwrap();
    let input = slots.group_mut("input").unwrap();
    // Stone is 2 each: 30 of them are all it may hold.
    assert_eq!(ItemStack::one(stone()).weight(content()), 2.0);
    assert_eq!(input.insert(content(), ItemStack::new(stone(), 40)), None);
    ticks(&mut app, 2);
    assert_eq!(int(&app, at, "before"), 0);
    assert_eq!(int(&app, at, "on"), 30);
    assert_eq!(int(&app, at, "after"), 1);
    assert_eq!(int(&app, at, "weight"), 60);
    assert_eq!(int(&app, at, "limit"), 60);
    assert_eq!(data(&app, at)["none"], Value::Bool(true));
    assert_eq!((int(&app, at, "off"), int(&app, at, "count")), (7, 23));
    let slots = app.world().get::<Slots>(e).unwrap();
    let held = |name: &str| slots.group(name).unwrap().total();
    assert_eq!((held("input"), held("heap"), held("output")), (10, 23, 7));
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
    // Time stands still while it catches up, so nothing else runs.
    app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
        Duration::ZERO,
    ));
    app.update();
    app.world_mut()
        .resource_mut::<defaria_core::day::WorldTime>()
        .ticks = 10_000;
    let chunk = app
        .world()
        .resource::<ChunkMap>()
        .get(ChunkCoord(IVec3::ZERO))
        .unwrap();
    // 90 seconds behind.
    app.world_mut()
        .entity_mut(chunk)
        .insert(crate::streaming::SimulatedUntil(10_000 - 1_800));
    for _ in 0..3 {
        app.update();
    }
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

fn charge_borer(app: &mut App, at: IVec3, joules: u64) {
    let e = entity(app, at);
    let filled = app
        .world_mut()
        .get_mut::<EnergyBuffer>(e)
        .unwrap()
        .fill(joules);
    assert_eq!(filled, joules);
}

fn bored_voxel(app: &mut App, pos: IVec3) -> BlockState {
    app.world_mut()
        .run_system_once(move |voxels: Voxels| voxels.get(pos).unwrap())
        .unwrap()
}

fn borer_status(app: &App, pos: IVec3) -> &str {
    &app.world()
        .get::<MachineStatus>(entity(app, pos))
        .unwrap()
        .0
}

#[test]
fn drilling_needs_room_and_power_and_takes_the_exact_block_once() {
    let mut app = app();
    let at = v(6, 8, 6);
    let shallow = at + v(1, -1, 1);
    let deep = at + v(-1, -3, -1);
    let ore = content()
        .block_state(
            "fixture:stone",
            &[("rock", "fixture:granite"), ("ore", "fixture:gold")],
        )
        .unwrap();
    set(
        &mut app,
        &[
            (at, block("fixture:borer")),
            (shallow, ore),
            (deep, block("fixture:stone")),
        ],
    );
    let e = entity(&app, at);
    charge_borer(&mut app, at, 99);
    ticks(&mut app, 3);
    assert_eq!(borer_status(&app, at), "power");
    assert_eq!(bored_voxel(&mut app, shallow), ore);
    assert_eq!(stored(&app, at), 99);

    charge_borer(&mut app, at, 201);
    ticks(&mut app, 4);
    assert_eq!(borer_status(&app, at), "full");
    assert_eq!(bored_voxel(&mut app, shallow), BlockState::AIR);
    assert_eq!(bored_voxel(&mut app, deep), block("fixture:stone"));
    assert_eq!(stored(&app, at), 200);
    // A blocked output must not keep waking a sleeping item network.
    let changed = |app: &App| {
        app.world()
            .entity(e)
            .get_ref::<Slots>()
            .unwrap()
            .last_changed()
    };
    let full = changed(&app);
    ticks(&mut app, 3);
    assert_eq!(changed(&app), full);
    let take = |app: &mut App| app.world_mut().get_mut::<Slots>(e).unwrap().0[0].slots[0].take();
    let item = defaria_core::game_mode::item_for_block(content(), ore).unwrap();
    assert_eq!(take(&mut app), Some(ItemStack::one(item)));

    ticks(&mut app, 3);
    assert_eq!(bored_voxel(&mut app, deep), BlockState::AIR);
    assert_eq!(take(&mut app), Some(ItemStack::one(stone())));
    assert_eq!(borer_status(&app, at), "empty");
    assert_eq!(stored(&app, at), 100);
    assert_eq!(app.world().resource::<EnergyReport>().used, 200);
}

#[test]
fn drilling_sweeps_each_layer_north_to_south_and_west_to_east() {
    let mut app = app();
    let at = v(6, 8, 6);
    let row = [at + v(0, -1, -1), at + v(1, -1, -1), at + v(-1, -1, 0)];
    let rock = block("fixture:stone");
    set(
        &mut app,
        &[
            (at, block("fixture:borer")),
            (row[0], rock),
            (row[1], rock),
            (row[2], rock),
        ],
    );
    let e = entity(&app, at);
    charge_borer(&mut app, at, 300);
    for (i, pos) in row.into_iter().enumerate() {
        ticks(&mut app, 3);
        assert_eq!(bored_voxel(&mut app, pos), BlockState::AIR);
        for &next in &row[i + 1..] {
            assert_eq!(bored_voxel(&mut app, next), rock);
        }
        let taken = app.world_mut().get_mut::<Slots>(e).unwrap().0[0].slots[0].take();
        assert_eq!(taken, Some(ItemStack::one(stone())));
    }
}

#[test]
fn drilling_through_a_surface_detail_takes_only_the_ground() {
    let at = v(6, 8, 6);
    // Inside the shaft, and above its first layer beside the borer.
    for trace in [at - IVec3::Y, at + IVec3::X] {
        drill_through_trace(at, trace);
    }
}

fn drill_through_trace(at: IVec3, trace: IVec3) {
    let mut app = app_with(crate::support::SupportPlugin);
    let ground = trace - IVec3::Y;
    set(
        &mut app,
        &[
            (at, block("fixture:borer")),
            (ground, block("fixture:stone")),
            (trace, block("fixture:trace")),
            (trace, block("fixture:water")),
        ],
    );
    assert_eq!(bored_voxel(&mut app, trace), block("fixture:trace"));
    charge_borer(&mut app, at, 400);
    ticks(&mut app, 2);
    assert_eq!(borer_status(&app, at), "blocked");
    assert_eq!(stored(&app, at), 400);
    app.world_mut()
        .run_system_once(move |mut voxels: Voxels| {
            assert!(voxels.set_fluid(trace, None));
        })
        .unwrap();
    ticks(&mut app, 2);
    assert_eq!(stored(&app, at), 300);
    assert_eq!(bored_voxel(&mut app, ground), BlockState::AIR);
    assert_eq!(bored_voxel(&mut app, trace), BlockState::AIR);
}

#[test]
fn drilling_leaves_a_surface_detail_outside_its_column_alone() {
    let mut app = app_with(crate::support::SupportPlugin);
    let at = v(6, 8, 6);
    let ground = at - IVec3::Y;
    let side = ground + IVec3::X;
    let mark = content()
        .block_state("fixture:trace", &[("on", "west")])
        .unwrap();
    let stone = block("fixture:stone");
    set(
        &mut app,
        &[(at, block("fixture:borer")), (ground, stone), (side, mark)],
    );
    charge_borer(&mut app, at, 400);
    ticks(&mut app, 2);
    assert_eq!(borer_status(&app, at), "blocked");
    assert_eq!(stored(&app, at), 400);
    assert_eq!(bored_voxel(&mut app, ground), stone);
    assert_eq!(bored_voxel(&mut app, side), mark);
}

#[test]
fn drilling_cannot_reach_through_obstacles_or_beyond_its_shaft() {
    let mut app = app();
    let at = v(6, 8, 6);
    let rock = block("fixture:stone");
    let below = at - IVec3::Y;
    let wet = below + IVec3::X;
    let wired = below + IVec3::Z;
    let outside = below - IVec3::X * 2;
    let too_deep = at + v(-1, -4, -1);
    set(
        &mut app,
        &[
            (at, block("fixture:borer")),
            (below, block("fixture:crate")),
            (below - IVec3::Y, rock),
            (wet, block("fixture:water")),
            (wet - IVec3::Y, rock),
            (wired, rock),
            (wired + IVec3::Y, block("fixture:wire")),
            (outside, rock),
            (too_deep, rock),
        ],
    );
    charge_borer(&mut app, at, 400);
    ticks(&mut app, 6);
    assert_eq!(borer_status(&app, at), "blocked");
    assert_eq!(stored(&app, at), 400);
    assert_eq!(bored_voxel(&mut app, below), block("fixture:crate"));
    assert_eq!(fluid_at(&mut app, wet), FULL_FLUID as u64);
    for pos in [below - IVec3::Y, wet - IVec3::Y, wired, outside, too_deep] {
        assert_eq!(bored_voxel(&mut app, pos), rock);
    }
}

#[test]
fn two_machines_overlapping_a_thawing_shaft_mine_and_pay_only_once() {
    use crate::simulation::FrozenChunks;
    let mut app = app();
    let a = v(6, 1, 6);
    let b = a + IVec3::X * 2;
    let at = a + v(1, -2, 0);
    set(
        &mut app,
        &[(a, block("fixture:borer")), (b, block("fixture:borer"))],
    );
    for machine in [a, b] {
        charge_borer(&mut app, machine, 200);
    }
    ticks(&mut app, 2);
    assert_eq!(borer_status(&app, a), "unloaded");
    let coord = ChunkCoord::split(at).0.0;
    spawn(&mut app, coord, Chunk::default());
    app.insert_resource(FrozenChunks::of([coord]));
    set(&mut app, &[(at, block("fixture:stone"))]);
    ticks(&mut app, 2);
    assert_eq!(bored_voxel(&mut app, at), block("fixture:stone"));
    assert_eq!(stored(&app, a) + stored(&app, b), 400);
    app.insert_resource(FrozenChunks::default());
    ticks(&mut app, 4);
    let count = |pos| app.world().get::<Slots>(entity(&app, pos)).unwrap().0[0].total();
    assert_eq!(count(a) + count(b), 1);
    assert_eq!(stored(&app, a) + stored(&app, b), 300);
    assert_eq!(bored_voxel(&mut app, at), BlockState::AIR);
}

#[test]
fn drilling_is_limited_to_one_cut_in_the_machines_own_tick() {
    let mut app = app();
    let at = v(4, 8, 4);
    let rock = block("fixture:stone");
    set(
        &mut app,
        &[
            (at, block("test:probe")),
            (at - IVec3::Y, rock),
            (at - IVec3::Y * 2, rock),
        ],
    );
    charge_borer(&mut app, at, 100);
    ticks(&mut app, 2);
    app.world_mut().write_message(BlockUsed {
        pos: at,
        player: None,
    });
    ticks(&mut app, 3);
    let records = data(&app, at);
    assert_eq!(records["first"], Value::Text("mined".into()));
    assert_eq!(records["again"], Value::Bool(false));
    assert_eq!(records["outside"], Value::Bool(false));
    assert_eq!(bored_voxel(&mut app, at - IVec3::Y * 2), rock);
    assert_eq!(stored(&app, at), 90);
}

#[test]
fn drilling_waits_for_the_replacement_machines_own_parts() {
    let mut app = app();
    let at = in_slot(v(2, 8, 2), 0, 1)[0];
    let below = at - IVec3::Y;
    let stone = block("fixture:stone");
    set(&mut app, &[(at, block("test:probe")), (below, stone)]);
    charge_borer(&mut app, at, 100);
    // Between a voxel edit and the Update that rebuilds its parts.
    let world = app.world_mut();
    world
        .run_system_once(move |mut voxels: Voxels| {
            assert!(voxels.set(at, block("fixture:borer")));
        })
        .unwrap();
    world.resource_mut::<NetworkClock>().due = true;
    world.run_system_once(note_replacements).unwrap();
    world.run_system_once(run_machine_ticks).unwrap();
    assert_eq!(bored_voxel(&mut app, below), stone);
    assert_eq!(stored(&app, at), 100);
    app.update();
    assert_eq!(stored(&app, at), 0);
    charge_borer(&mut app, at, 100);
    ticks(&mut app, 3);
    assert_eq!(bored_voxel(&mut app, below), BlockState::AIR);
    assert_eq!(stored(&app, at), 0);
}

#[test]
fn a_recipe_cannot_finish_on_a_replacement_before_its_parts_are_rebuilt() {
    let mut app = app();
    let pos = v(4, 4, 4);
    set(&mut app, &[(pos, block("test:oven"))]);
    let world = app.world_mut();
    world.write_message(RecipeFinished {
        pos,
        recipe: "fixture:smelt_ore[ore=fixture:iron]".into(),
    });
    world
        .run_system_once(move |mut voxels: Voxels| {
            assert!(voxels.set(pos, BlockState::AIR));
            assert!(voxels.set(pos, block("test:oven")));
        })
        .unwrap();
    world.run_system_once(note_replacements).unwrap();
    world.run_system_once(run_recipe_hooks).unwrap();
    assert_eq!(int(&app, pos, "done"), 0);
}

#[test]
fn a_sprinkler_shares_only_its_supply_driest_first_and_loss_is_counted() {
    use crate::fluid::FluidStats;
    let mut app = app();
    app.init_resource::<FluidStats>();
    let source = IVec3::splat(3);
    let dry = source + IVec3::new(1, 0, 1);
    let damp = source - IVec3::X;
    let far = source + 2 * IVec3::Z;
    let plot = block("fixture:test_plot");
    set(
        &mut app,
        &[
            (source, block("fixture:test_sprinkler")),
            (dry, plot),
            (damp, plot),
            (far, plot),
            (source - IVec3::Z, plot),
        ],
    );
    let add = |app: &mut App, pos, amount| {
        let ent = entity(app, pos);
        assert_eq!(
            app.world_mut().get_mut::<Tanks>(ent).unwrap().0[0].fill("fixture:water", amount),
            amount
        );
    };
    let held = |app: &App, pos| {
        app.world()
            .get::<Tanks>(entity(app, pos))
            .unwrap()
            .total("fixture:water")
    };
    let click = |app: &mut App, pos| {
        app.world_mut()
            .write_message(BlockUsed { pos, player: None });
        app.update();
        app.update();
    };
    add(&mut app, damp, 20);
    add(&mut app, source, 79);
    click(&mut app, source);
    assert_eq!(int(&app, source, "moved"), 79);
    assert_eq!(held(&app, dry), 60);
    assert_eq!(held(&app, damp), 39);
    assert_eq!(held(&app, far), 0);
    assert_eq!(held(&app, source - IVec3::Z), 0); // Outside the script’s footprint.
    assert_eq!(held(&app, source), 0);
    add(&mut app, source, 100);
    click(&mut app, source);
    assert_eq!(int(&app, source, "moved"), 21);
    assert_eq!(held(&app, damp), 60);
    assert_eq!(held(&app, source), 79);
    click(&mut app, source);
    assert_eq!(int(&app, source, "moved"), 0);
    click(&mut app, damp);
    assert_eq!(held(&app, damp), 40);
    assert_eq!(app.world().resource::<FluidStats>().evaporated, 20);
}

#[test]
fn irrigation_stops_at_the_edge_of_simulation_and_resumes_after_thaw() {
    use crate::simulation::FrozenChunks;
    let mut app = app();
    spawn(&mut app, IVec3::X, Chunk::default());
    let bed = IVec3::new(defaria_core::world::CHUNK_SIZE as i32, 3, 3);
    let source = bed - IVec3::X;
    set(
        &mut app,
        &[
            (source, block("fixture:test_sprinkler")),
            (bed, block("fixture:test_plot")),
        ],
    );
    let [sprinkler, soil] = [source, bed].map(|pos| entity(&app, pos));
    app.world_mut().get_mut::<Tanks>(sprinkler).unwrap().0[0].fill("fixture:water", 80);
    for (frozen, received) in [(true, 0), (false, 60)] {
        app.insert_resource(FrozenChunks::of(frozen.then_some(IVec3::X)));
        app.world_mut().write_message(BlockUsed {
            pos: source,
            player: None,
        });
        app.update();
        app.update();
        let amount = |id| app.world().get::<Tanks>(id).unwrap().total("fixture:water");
        assert_eq!(amount(soil), received);
        assert_eq!(amount(sprinkler), 80 - received);
    }
}

#[test]
fn a_sprinkler_waits_for_replaced_plots_even_when_the_same_kind_is_put_back() {
    let mut app = app();
    let source = IVec3::splat(3);
    let bed = source + IVec3::X;
    let plot = block("fixture:test_plot");
    set(
        &mut app,
        &[(source, block("fixture:test_sprinkler")), (bed, plot)],
    );
    let sprinkler = entity(&app, source);
    let soil = entity(&app, bed);
    let world = app.world_mut();
    world.get_mut::<Tanks>(sprinkler).unwrap().0[0].fill("fixture:water", 80);
    world
        .run_system_once(move |mut voxels: Voxels| {
            assert!(voxels.set(bed, BlockState::AIR));
            assert!(voxels.set(bed, plot));
        })
        .unwrap();
    world.write_message(BlockUsed {
        pos: source,
        player: None,
    });
    world.run_schedule(FixedUpdate);
    assert_eq!(
        world
            .get::<Tanks>(sprinkler)
            .unwrap()
            .total("fixture:water"),
        80
    );
    assert_eq!(world.get::<Tanks>(soil).unwrap().total("fixture:water"), 0);
    app.update();
    assert_ne!(entity(&app, bed), soil);
    app.world_mut().write_message(BlockUsed {
        pos: source,
        player: None,
    });
    app.world_mut().run_schedule(FixedUpdate);
    assert_eq!(
        app.world()
            .get::<Tanks>(sprinkler)
            .unwrap()
            .total("fixture:water"),
        20
    );
}

#[test]
fn a_script_cannot_operate_the_tanks_of_a_replaced_machine() {
    let mut app = app();
    app.init_resource::<crate::fluid::FluidStats>();
    let pos = IVec3::splat(3);
    set(
        &mut app,
        &[
            (pos, block("test:replacing")),
            (pos + IVec3::X, block("fixture:water")),
        ],
    );
    let old = entity(&app, pos);
    let world = app.world_mut();
    world.get_mut::<Tanks>(old).unwrap().0[0].fill("fixture:water", 80);
    world.write_message(BlockUsed { pos, player: None });
    world.run_schedule(FixedUpdate);
    assert_eq!(world.get::<Tanks>(old).unwrap().total("fixture:water"), 80);
    assert_eq!(world.resource::<crate::fluid::FluidStats>().evaporated, 0);
    assert_eq!(bored_voxel(&mut app, pos), block("fixture:test_plot"));
    // Only placed if both attempts returned errors.
    assert_eq!(
        bored_voxel(&mut app, pos + IVec3::Y),
        block("fixture:stone")
    );
}
