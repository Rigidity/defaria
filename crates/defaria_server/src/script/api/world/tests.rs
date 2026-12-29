//! The world edits the engine runs for scripts (`world.place_feature`)
//! and `world.find`, in a world of one chunk of stone below air.

use std::{sync::OnceLock, time::Duration};

use bevy::ecs::system::RunSystemOnce;

use crate::{
    block_entity::BlockEntityPlugin,
    dropped_item::DroppedItem,
    script::{BlockUsed, ScriptPlugin, hooks::HookSettings, storage::ScriptStorage},
};
use bevy::prelude::*;
use defaria_core::{
    block_entity::Value as Plain,
    content::{BlockState, Content, load::order},
    effect::{BlockEffect, BlockEffectKind, ParticlesAt, SoundAt},
    mining::FULL_DAMAGE,
    physics::Body,
    script::{Caller, ScriptRuntime, ScriptSettings, Side, source::ScriptSources},
    testing::{chunk_app, insert_chunk, test_mods, unload_chunk},
    world::{Chunk, ChunkCoord, ChunkMap, KeptVoxel, VoxelBlock, Voxels},
};

const PLANTER: &str = r#"
-- Grows an oak from itself, and finds the logs nearest it.
function on_use(block)
    storage.placed = world.place_feature("fixture:oak", block.pos)
    local logs = world.find(block.pos, 4, "fixture:log")
    storage.logs = #logs
    storage.nearest = #logs > 0 and logs[1].pos == block.pos
    storage.stone = #world.find(block.pos, 1, "fixture:stone")
end
"#;

/// Puts stone in the voxels above it and east of it.
const LAYER: &str = r#"
function on_use(block)
    storage.up = block:neighbour("up"):set("fixture:stone")
    storage.east = block:neighbour("east"):set("fixture:stone")
end
"#;

/// Grows a tree with branches, in the shape of a structure.
const BENDER: &str = r#"
function on_use(block)
    storage.placed = world.place_feature("fixture:bent_oak", block.pos)
end
"#;

/// Plants ferns, which face at random, as the terrain's do.
const GARDENER: &str = r#"
function on_use(block)
    for i = 1, 4 do
        world.place_feature("fixture:fern", block.pos + vector.create(i, 0, 0))
    end
end
"#;

const GREEDY: &str = r#"
function on_use(block)
    for i = 1, 5 do
        log.info("placing", i)
        world.place_feature("fixture:oak", block.pos + vector.create(0, 0, i * 3))
    end
end
"#;

const FAR: &str = r#"
function on_use(block)
    world.find(block.pos, 17, "fixture:log")
end
"#;

const DISTANT: &str = r#"
function on_use(block)
    world.place_feature("fixture:oak", block.pos + vector.create(17, 0, 0))
end
"#;

const SEARCHER: &str = r#"
function on_use(block)
    for i = 1, 400 do
        world.find(block.pos, 16, "fixture:log")
    end
end
"#;

/// Says how far above it are the logs lying along x, and those that don't.
const SORTER: &str = r#"
function on_use(block)
    local function heights(matcher)
        local found = {}
        for i, log in world.find(block.pos, 4, matcher) do
            found[i] = log.pos.y - block.pos.y
        end
        return table.concat(found, " ")
    end
    local function lying(axis)
        return { block = "fixture:log", when = { axis = axis } }
    end
    storage.along = heights(lying("x"))
    storage.others = heights({ lying("y"), lying("z") })
end
"#;

/// Searches as far as it may 100 times, for a block, and for a tag or a
/// block.
const SURVEYOR: &str = r##"
function on_use(block)
    for i = 1, 50 do
        world.find(block.pos, 16, "fixture:log")
        world.find(block.pos, 16, { "#no_such_tag", { block = "fixture:log" } })
    end
end
"##;

/// Sets the damage of the block under it, and reads it back.
const HAMMER: &str = r#"
function on_use(block)
    local below = block:neighbour("down")
    storage.tool = below.tool and below.tool.kind .. below.tool.level
    storage.none = block.tool == nil
    storage.air = block:neighbour("up"):set_damage(0.5)
    storage.changed = below:set_damage(0.5)
    storage.same = below:set_damage(0.5)
    storage.half = math.abs(below.damage - 0.5) < 0.0001
    below:set_damage(-1)
    storage.whole = below.damage == 0
    storage.nan = pcall(function() below:set_damage(0 / 0) end)
    below:set_damage(2)
end
"#;

/// Drops items beside it and on it, and says which it could.
const DROPPER: &str = r#"
function on_use(block)
    storage.one = world.drop("fixture:lamp", block.pos + vector.create(2.5, 1.25, 0.5))
    storage.logs = world.drop("fixture:log", block:neighbour("up"), 3, { wood = "fixture:birch" })
    storage.sword = world.drop("fixture:sword", block, 1, nil, { title = "First" })
    storage.none = world.drop("fixture:lamp", block, 0)
    storage.unloaded = world.drop("fixture:lamp", block.pos + vector.create(500, 0, 0))
end
"#;

/// Breaks a block and then drops, one more than a call may between them.
const SPILLER: &str = r#"
function on_use(block)
    block:neighbour("down"):destroy()
    for i = 1, 16 do
        world.drop("fixture:lamp", block)
    end
end
"#;

/// Breaks the block under it for its drops, the ones beside it, and then
/// itself.
const BREAKER: &str = r#"
function on_use(block)
    storage.below = block:neighbour("down"):destroy({ drops = true })
    storage.gone = block:neighbour("down").id
    storage.east = block:neighbour("east"):destroy()
    storage.air = block:neighbour("west"):destroy({ drops = true })
    storage.typo = pcall(function() block:destroy({ drop = true }) end)
    storage.far = pcall(function()
        world.block(block.pos - vector.create(0, 2, 0)):destroy()
    end)
    storage.itself = block:destroy({ drops = true })
end
"#;

/// Shows itself and is heard, then more than a call may.
const CLANKER: &str = r#"
function on_use(block)
    world.play_sound("fixture:stone", block)
    world.show_particles("fixture:steam", block.pos + vector.create(0.5, 1, 0.5))
    local unknown = pcall(world.play_sound, "fixture:nope", block)
    local unseen = pcall(world.show_particles, "fixture:nope", block)
    local nowhere = pcall(world.play_sound, "fixture:stone", "here")
    log.info(unknown, unseen, nowhere)
    for i = 1, 13 do
        world.play_sound("fixture:stone", block)
    end
end
"#;

/// Breaks a gravestone, which would lose what it holds.
const ROBBER: &str = r#"
function on_use(block)
    block:neighbour("down"):destroy({ drops = true })
end
"#;

/// Breaks itself for its item, having counted this use.
const TALLY: &str = r#"
function on_use(block)
    block.data.uses = (block.data.uses or 0) + 1
    block:destroy({ drops = true })
end
"#;

fn mods() -> Vec<defaria_core::content::load::ModFiles> {
    let block = r#"{ model: "fixture:cube", textures: { all: "fixture:lamp" }, replaceable: true, script: "SCRIPT" }"#;
    let tree = r#"{type:"tree",log:{block:"fixture:log"},leaves:{block:"LEAF"},
        forms:[{trunk:[3,3],crown:{layers:[]},top:"cross"}]}"#;
    let scripted = |script: &str| {
        r#"{type:"tree",log:{block:"fixture:log"},leaves:{block:"fixture:leaves"},
            forms:[{script:"SCRIPT"}]}"#
            .replace("SCRIPT", script)
    };
    test_mods(&[
        ("blocks/pair.json5", &block.replace("SCRIPT", "pair")),
        (
            "scripts/pair.luau",
            r#"
            function on_use(block)
                local root = block.pos + vector.create(0, 9, 0)
                world.place_feature("test:first", root)
                world.place_feature("test:second", root + vector.create(2, 0, 0))
                world.place_feature("test:wet", root + vector.create(-4, 0, 0))
            end
        "#,
        ),
        ("features/first.json5", &tree.replace("LEAF", "test:soft")),
        ("features/wet.json5", &tree.replace("LEAF", "fixture:water")),
        (
            "features/second.json5",
            &tree.replace("LEAF", "fixture:leaves"),
        ),
        (
            "blocks/soft.json5",
            r#"{model:"fixture:cube",textures:{all:"fixture:lamp"},replaceable:true,fluid_room:1}"#,
        ),
        ("blocks/planter.json5", &block.replace("SCRIPT", "planter")),
        ("blocks/greedy.json5", &block.replace("SCRIPT", "greedy")),
        ("blocks/far.json5", &block.replace("SCRIPT", "far")),
        ("blocks/hammer.json5", &block.replace("SCRIPT", "hammer")),
        ("scripts/hammer.luau", HAMMER),
        ("blocks/dropper.json5", &block.replace("SCRIPT", "dropper")),
        ("scripts/dropper.luau", DROPPER),
        ("blocks/spiller.json5", &block.replace("SCRIPT", "spiller")),
        ("scripts/spiller.luau", SPILLER),
        (
            "blocks/standing.json5",
            r#"{ model: "fixture:cube", textures: { all: "fixture:lamp" },
                 support: { blocks: ["test:breaker"] } }"#,
        ),
        ("blocks/breaker.json5", &block.replace("SCRIPT", "breaker")),
        ("scripts/breaker.luau", BREAKER),
        ("blocks/clanker.json5", &block.replace("SCRIPT", "clanker")),
        ("scripts/clanker.luau", CLANKER),
        (
            "blocks/tally.json5",
            r#"{ model: "fixture:cube", textures: { all: "fixture:lamp" },
                 script: "tally", block_entity: {} }"#,
        ),
        ("scripts/tally.luau", TALLY),
        ("blocks/robber.json5", &block.replace("SCRIPT", "robber")),
        ("scripts/robber.luau", ROBBER),
        ("scripts/planter.luau", PLANTER),
        (
            "blocks/gardener.json5",
            &block.replace("SCRIPT", "gardener"),
        ),
        ("scripts/gardener.luau", GARDENER),
        ("blocks/layer.json5", &block.replace("SCRIPT", "layer")),
        ("scripts/layer.luau", LAYER),
        ("blocks/bender.json5", &block.replace("SCRIPT", "bender")),
        ("scripts/bender.luau", BENDER),
        ("features/scripted.json5", &scripted("scripted")),
        ("features/failing.json5", &scripted("failing")),
        (
            "scripts/scripted.luau",
            "function on_shape(tree) for y = 0, 2 do tree:log(vector.create(y, y, 0)) end end",
        ),
        (
            "scripts/failing.luau",
            "function on_shape(tree) tree:log(vector.create(0, 0, 9)) end",
        ),
        ("blocks/grower.json5", &block.replace("SCRIPT", "grower")),
        (
            "scripts/grower.luau",
            "function on_use(block) \
             storage.failed = world.place_feature('test:failing', block.pos + vector.create(0, 1, 0)) \
             storage.placed = world.place_feature('test:scripted', block.pos + vector.create(0, 1, 0)) \
             end",
        ),
        ("scripts/greedy.luau", GREEDY),
        ("scripts/far.luau", FAR),
        ("blocks/distant.json5", &block.replace("SCRIPT", "distant")),
        ("scripts/distant.luau", DISTANT),
        (
            "blocks/searcher.json5",
            &block.replace("SCRIPT", "searcher"),
        ),
        ("scripts/searcher.luau", SEARCHER),
        ("blocks/sorter.json5", &block.replace("SCRIPT", "sorter")),
        ("scripts/sorter.luau", SORTER),
        (
            "blocks/surveyor.json5",
            &block.replace("SCRIPT", "surveyor"),
        ),
        ("scripts/surveyor.luau", SURVEYOR),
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

fn state(id: &str) -> BlockState {
    content().default_state(id).unwrap()
}

/// Stone up to y = 3, air above, in chunk (0, 0, 0) and the one above.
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
        .add_plugins((BlockEntityPlugin, ScriptPlugin));
    let mut ground = Chunk::default();
    for x in 0..16 {
        for z in 0..16 {
            for y in 0..4 {
                ground.set(x, y, z, state("fixture:stone"));
            }
        }
    }
    insert_chunk(&mut app, IVec3::ZERO, ground);
    insert_chunk(&mut app, IVec3::Y, Chunk::default());
    app.init_resource::<Shown>().add_systems(Last, note_shown);
    app.update();
    app
}

/// What clients were to be shown, in order.
#[derive(Resource, Debug, Default)]
struct Shown {
    effects: Vec<BlockEffect>,
    sounds: Vec<SoundAt>,
    particles: Vec<ParticlesAt>,
}

fn note_shown(
    mut shown: ResMut<Shown>,
    mut effects: MessageReader<BlockEffect>,
    mut sounds: MessageReader<SoundAt>,
    mut particles: MessageReader<ParticlesAt>,
) {
    shown.effects.extend(effects.read());
    shown.sounds.extend(sounds.read());
    shown.particles.extend(particles.read());
}

const AT: IVec3 = IVec3::new(8, 4, 8);

fn use_at(app: &mut App, id: &str) {
    use_block(app, id, AT);
}

fn use_block(app: &mut App, id: &str, pos: IVec3) {
    let state = state(id);
    app.world_mut()
        .run_system_once(move |mut voxels: Voxels| voxels.set(pos, state))
        .unwrap();
    app.update();
    app.world_mut()
        .write_message(BlockUsed { pos, player: None });
    for _ in 0..3 {
        app.update();
    }
}

fn get(app: &mut App, pos: IVec3) -> BlockState {
    app.world_mut()
        .run_system_once(move |voxels: Voxels| voxels.get(pos).unwrap())
        .unwrap()
}

fn stored(app: &App, key: &str) -> Plain {
    app.world().resource::<ScriptStorage>().0["test"][key].clone()
}

fn disabled(app: &App) -> bool {
    app.world()
        .resource::<ScriptRuntime>()
        .is_disabled(Caller::Block(AT))
}

/// Has the voxel at `pos` hold a block no mod defines.
fn keep_missing(app: &mut App, pos: IVec3) {
    app.world_mut()
        .run_system_once(move |map: Res<ChunkMap>, mut chunks: Query<&mut Chunk>| {
            let (coord, local) = ChunkCoord::split(pos);
            let missing = KeptVoxel {
                block: vec!["gone:wall".into()],
                ..default()
            };
            let mut chunk = chunks.get_mut(map.get(coord).unwrap()).unwrap();
            chunk.keep_at(local, missing);
        })
        .unwrap();
}

fn is_kept(app: &mut App, pos: IVec3) -> bool {
    app.world_mut()
        .run_system_once(move |voxels: Voxels| voxels.kept(pos).is_some())
        .unwrap()
}

/// Scripts can't lose what no mod defines: a block isn't set in its place,
/// and a tree grows round it, or not at all where its trunk would go.
#[test]
fn scripts_leave_blocks_no_mod_defines() {
    let mut app = app();
    let up = AT + IVec3::Y;
    keep_missing(&mut app, up);
    use_at(&mut app, "test:layer");
    assert_eq!(stored(&app, "up"), Plain::Bool(false));
    assert_eq!(stored(&app, "east"), Plain::Bool(true));
    assert!(is_kept(&mut app, up) && get(&mut app, up).is_air());

    use_at(&mut app, "test:planter");
    assert_eq!(stored(&app, "placed"), Plain::Int(0), "in the trunk's way");
    assert!(is_kept(&mut app, up));

    // Beside the trunk, where the crown would have a leaf.
    let grown = |app: &mut App| {
        app.world_mut()
            .run_system_once(|voxels: Voxels| {
                (0..12)
                    .map(|y| AT + IVec3::new(1, y, 0))
                    .find(|&pos| voxels.trees_at(pos).count() > 0)
            })
            .unwrap()
    };
    let mut clear = self::app();
    use_at(&mut clear, "test:planter");
    let leaf = grown(&mut clear).expect("a leaf beside the trunk");
    let mut app = self::app();
    keep_missing(&mut app, leaf);
    use_at(&mut app, "test:planter");
    assert_ne!(stored(&app, "placed"), Plain::Int(0));
    assert!(is_kept(&mut app, leaf) && get(&mut app, leaf).is_air());
}

/// A block feature with `random` properties is placed in any of their
/// states, not only its first.
#[test]
fn a_placed_block_feature_takes_any_of_its_states() {
    let mut app = app();
    use_at(&mut app, "test:gardener");
    let ferns: Vec<BlockState> = (1..=4)
        .map(|x| get(&mut app, AT + IVec3::new(x, 0, 0)))
        .collect();
    let block = content().block("fixture:fern").unwrap();
    assert!(ferns.iter().all(|&fern| block.states().any(|s| s == fern)));
    assert!(ferns.iter().any(|&fern| fern != ferns[0]), "{ferns:?}");
}

#[test]
fn growing_through_a_replaceable_leaf_keeps_both_crowns() {
    let mut app = app();
    // The crowns cross into the upper chunk. One cell already holds
    // an identical player-placed leaf.
    let placed = AT + IVec3::new(-1, 12, 0);
    let wet = AT + IVec3::new(-4, 12, 0);
    app.world_mut()
        .run_system_once(move |mut voxels: Voxels| {
            voxels.set(placed, state("test:soft"));
            voxels.set(wet, state("test:soft"));
        })
        .unwrap();
    use_at(&mut app, "test:pair");
    app.world_mut()
        .run_system_once(move |voxels: Voxels| {
            assert_eq!(voxels.get(placed), Some(state("test:soft")));
            assert_eq!(voxels.trees_at(placed).count(), 0);
            assert_eq!(voxels.get(wet), Some(state("test:soft")));
            assert!(voxels.get_with_fluid(wet).unwrap().1.is_some());
            assert_eq!(voxels.trees_at(wet).count(), 0);
            let shared = AT + IVec3::new(1, 12, 0);
            assert_eq!(voxels.get(shared), Some(state("test:soft")));
            assert_eq!(voxels.trees_at(shared).count(), 2);
        })
        .unwrap();
}

#[test]
fn regrowing_a_narrower_oak_only_supports_the_new_crown() {
    use crate::leaf_decay::LeafDecayPlugin;
    use defaria_core::day::WorldTime;

    let mut app = app();
    app.add_plugins(LeafDecayPlugin);
    // At this root the fixture grows two six-log oaks, first the
    // wide form at tick 10 and then the narrow form at tick 11.
    app.world_mut().resource_mut::<WorldTime>().ticks = 10;
    use_at(&mut app, "test:planter");
    let outer = AT + IVec3::new(3, 4, 0);
    let shared = AT + IVec3::new(1, 4, 0);
    let leaves = state("fixture:leaves");
    assert_eq!(get(&mut app, outer), leaves);
    assert_eq!(get(&mut app, shared), leaves);
    app.world_mut()
        .run_system_once(|mut voxels: Voxels| {
            assert_eq!(voxels.trees_at(AT).next().unwrap().height, 6);
            for y in 0..6 {
                voxels.set(AT + IVec3::Y * y, BlockState::AIR);
            }
        })
        .unwrap();
    app.world_mut().resource_mut::<WorldTime>().ticks = 11;
    use_at(&mut app, "test:planter");
    for tick in 12..100 {
        app.world_mut().resource_mut::<WorldTime>().ticks = tick;
        app.update();
    }
    assert_eq!(get(&mut app, AT + IVec3::Y * 5), state("fixture:log"));
    assert_eq!(get(&mut app, shared), leaves);
    assert_eq!(get(&mut app, outer), BlockState::AIR);
    app.world_mut()
        .run_system_once(move |voxels: Voxels| {
            let current = voxels.trees_at(AT).next().unwrap();
            assert_eq!(current.height, 6);
            assert!(voxels.trees_at(shared).eq([current]));
        })
        .unwrap();
}

/// A shaped tree grows from a script too, its logs known for its own, and
/// only with room for every one of them.
#[test]
fn a_placed_shaped_tree_needs_room_for_its_branches() {
    let mut app = app();
    use_at(&mut app, "test:bender");
    assert_eq!(stored(&app, "placed"), Plain::Int(110));
    let logs = app
        .world_mut()
        .run_system_once(|voxels: Voxels| {
            let stem = voxels.trees_at(AT).next().unwrap();
            let (logs, missing) = voxels.logs_of(stem);
            assert!(missing.is_empty() && logs.iter().all(|log| voxels.is_log_of(stem, *log)));
            logs
        })
        .unwrap();
    assert_eq!(logs.len(), 18);
    // Stone where its furthest log goes.
    let furthest = logs
        .iter()
        .max_by_key(|log| (**log - AT).xz().abs().max_element());
    let furthest = *furthest.unwrap();
    let mut app = self::app();
    app.world_mut()
        .run_system_once(move |mut voxels: Voxels| {
            voxels.set(furthest, state("fixture:stone"));
        })
        .unwrap();
    use_at(&mut app, "test:bender");
    assert_eq!(stored(&app, "placed"), Plain::Int(0));
}

/// So does one a script shapes. One whose script fails places nothing,
/// and the script that asked for it goes on.
#[test]
fn a_placed_tree_may_be_shaped_by_a_script() {
    let mut app = app();
    use_at(&mut app, "test:grower");
    assert!(!disabled(&app));
    assert_eq!(stored(&app, "failed"), Plain::Int(0));
    assert_eq!(stored(&app, "placed"), Plain::Int(3));
    app.world_mut()
        .run_system_once(|voxels: Voxels| {
            let stem = voxels.trees_at(AT + IVec3::Y).next().unwrap();
            let up = |y| AT + IVec3::new(y, y + 1, 0);
            assert_eq!(voxels.logs_of(stem).0, [up(0), up(1), up(2)]);
        })
        .unwrap();
}

#[test]
fn a_placed_feature_grows_as_the_terrain_would_into_room_only() {
    let mut app = app();
    use_at(&mut app, "test:planter");
    assert!(!disabled(&app));
    let log = |app: &mut App, y| content().state(get(app, AT.with_y(y))).block;
    let log_block = content().state(state("fixture:log")).block;
    // A trunk from the planter's voxel (replaceable) up, on the stone.
    for y in 4..8 {
        assert_eq!(log(&mut app, y), log_block, "y = {y}");
    }
    assert_eq!(get(&mut app, AT.with_y(3)), state("fixture:stone"));
    let Plain::Int(placed) = stored(&app, "placed") else {
        panic!()
    };
    assert!(placed > 10, "{placed}");
    // Found nearest first: the trunk's foot, where the planter was.
    assert_eq!(stored(&app, "nearest"), Plain::Bool(true));
    let Plain::Int(logs) = stored(&app, "logs") else {
        panic!()
    };
    assert!((4..=5).contains(&logs), "{logs}");
    // Below it: the stone within one block on each axis, 3 by 3.
    assert_eq!(stored(&app, "stone"), Plain::Int(9));
}

#[test]
fn a_search_tells_apart_the_states_of_one_block() {
    let mut app = app();
    let log = &content().blocks[content().state(state("fixture:log")).block];
    for (up, axis) in (1..).zip(["x", "y", "x", "z"]) {
        let log = log.state(&[("axis", axis)]).unwrap();
        app.world_mut()
            .run_system_once(move |mut voxels: Voxels| voxels.set(AT.with_y(AT.y + up), log))
            .unwrap();
    }
    use_at(&mut app, "test:sorter");
    assert!(!disabled(&app));
    assert_eq!(stored(&app, "along"), Plain::Text("1 3".into()));
    assert_eq!(stored(&app, "others"), Plain::Text("2 4".into()));
}

#[test]
fn a_few_features_a_call_and_a_bounded_search() {
    let mut app = app();
    use_at(&mut app, "test:greedy");
    assert!(disabled(&app), "the fifth is an error");
    let logged: Vec<String> = (app.world().resource::<ScriptRuntime>().log_lines())
        .into_iter()
        .map(|line| line.message)
        .collect();
    assert_eq!(
        logged.last().map(String::as_str),
        Some("placing 5"),
        "after four"
    );
    let mut app = self::app();
    use_at(&mut app, "test:far");
    assert!(disabled(&app), "17 is too far");
}

/// A tree needs room for its whole trunk: none grows in water, or under a
/// ceiling, and nothing else of it is placed.
#[test]
fn a_tree_without_room_for_its_trunk_places_nothing() {
    for blocked in ["water", "ceiling"] {
        let mut app = app();
        let pos = match blocked {
            "water" => AT + IVec3::Y,
            _ => AT + IVec3::Y * 2,
        };
        let state = state(if blocked == "water" {
            "fixture:water"
        } else {
            "fixture:stone"
        });
        app.world_mut()
            .run_system_once(move |mut voxels: Voxels| voxels.set(pos, state))
            .unwrap();
        // Water just above the planter, in the trunk's way (or a ceiling).
        use_at(&mut app, "test:planter");
        assert_eq!(stored(&app, "placed"), Plain::Int(0), "{blocked}");
        assert_eq!(stored(&app, "logs"), Plain::Int(0), "{blocked}");
    }
}

/// Its crown would be in a chunk that isn't loaded, as those around a
/// sapling may not be yet when its own loads.
#[test]
fn a_tree_reaching_into_unloaded_land_waits_for_it() {
    let mut app = app();
    let root = AT + IVec3::Y * 9;
    unload_chunk(&mut app, IVec3::Y);
    use_at(&mut app, "test:pair");
    assert_eq!(get(&mut app, root), BlockState::AIR);
    insert_chunk(&mut app, IVec3::Y, Chunk::default());
    use_at(&mut app, "test:pair");
    assert_eq!(get(&mut app, root), state("fixture:log"));
    assert_eq!(get(&mut app, root + IVec3::Y * 3), state("test:soft"));
}

#[test]
fn a_feature_far_from_the_hook_is_an_error() {
    let mut app = app();
    use_at(&mut app, "test:distant");
    assert!(disabled(&app));
}

/// Searching charges steps for what it looks at: 400 searches of radius
/// 16 (561 steps each) run past a call's 100,000.
#[test]
fn searching_costs_steps() {
    let mut app = app();
    use_at(&mut app, "test:searcher");
    assert!(disabled(&app));
    let steps = app.world().resource::<ScriptRuntime>().steps_spent();
    assert!(steps >= ScriptSettings::untimed().step_budget, "{steps}");
}

/// `block:set_damage` sets a block's damage as a share of it, both halves'
/// of two, never enough to break it, and says whether that changed it;
/// `block.damage` and `block.tool` read it.
#[test]
fn scripts_read_and_set_damage() {
    let mut app = app();
    let below = AT - IVec3::Y;
    use_at(&mut app, "test:hammer");
    assert!(!disabled(&app));
    assert_eq!(stored(&app, "tool"), Plain::Text("pickaxe0".into()));
    assert_eq!(stored(&app, "none"), Plain::Bool(true));
    assert_eq!(stored(&app, "air"), Plain::Bool(false));
    assert_eq!(stored(&app, "changed"), Plain::Bool(true));
    assert_eq!(stored(&app, "same"), Plain::Bool(false));
    assert_eq!(stored(&app, "half"), Plain::Bool(true));
    assert_eq!(stored(&app, "whole"), Plain::Bool(true));
    assert_eq!(stored(&app, "nan"), Plain::Bool(false));
    let damage = |app: &mut App| {
        app.world_mut()
            .run_system_once(move |voxels: Voxels| voxels.damage(below))
            .unwrap()
    };
    assert_eq!(damage(&mut app), [FULL_DAMAGE - 1, 0]);

    let half = |half| {
        let id = "fixture:slab(fixture:stone)";
        content().block_state(id, &[("half", half)]).unwrap()
    };
    let both = content().combine(half("bottom"), half("top")).unwrap();
    app.world_mut()
        .run_system_once(move |mut voxels: Voxels| voxels.set_block(below, both))
        .unwrap();
    use_at(&mut app, "test:hammer");
    assert_eq!(damage(&mut app), [FULL_DAMAGE - 1; 2]);
}

/// Every item lying in the world: which, how many and where.
fn lying(app: &mut App) -> Vec<(String, u32, Vec3)> {
    let world = app.world_mut();
    let mut items: Vec<_> = (world.query::<(&DroppedItem, &Body)>().iter(world))
        .map(|(item, body)| {
            let name = content().saved_item_name(item.stack.item).unwrap();
            (name, item.stack.count, body.position.as_vec3())
        })
        .collect();
    items.sort_by(|a, b| a.0.cmp(&b.0));
    items
}

/// `world.drop` puts items in the world where it's told, with their
/// properties and data, only where it's loaded.
#[test]
fn scripts_drop_items() {
    let mut app = app();
    use_at(&mut app, "test:dropper");
    assert!(!disabled(&app));
    let middle = AT.as_vec3() + Vec3::splat(0.5);
    let items = lying(&mut app);
    let what: Vec<_> = (items.iter()).map(|(id, n, _)| (id.as_str(), *n)).collect();
    let sword = content().default_item("fixture:sword").unwrap();
    let sword_name = content().saved_item_name(sword).unwrap();
    assert_eq!(
        what,
        [
            ("fixture:lamp", 1),
            ("fixture:log[wood=fixture:birch]", 3),
            (sword_name.as_str(), 1),
        ]
    );
    // A vector is the place itself, a block its middle. (Nothing moves
    // them here: the test has no `DroppedItemPlugin`.)
    assert_eq!(items[0].2, AT.as_vec3() + Vec3::new(2.5, 1.25, 0.5));
    assert_eq!(items[1].2, middle + Vec3::Y);
    assert_eq!(items[2].2, middle);
    let world = app.world_mut();
    let data = (world.query::<&DroppedItem>().iter(world))
        .find(|item| item.stack.item == sword)
        .and_then(|item| item.stack.data.table.clone());
    assert_eq!(data.unwrap()["title"], Plain::Text("First".into()));
    for (key, done) in [
        ("one", true),
        ("logs", true),
        ("sword", true),
        ("none", false),
        ("unloaded", false),
    ] {
        assert_eq!(stored(&app, key), Plain::Bool(done), "{key}");
    }
}

/// A call drops and breaks only so many times between them: the one past
/// that is an error.
#[test]
fn a_call_drops_so_many_times() {
    let mut app = app();
    use_at(&mut app, "test:spiller");
    assert!(disabled(&app));
    assert_eq!(lying(&mut app).len(), 15, "those before it lie there");
}

/// `block:destroy` breaks a block as mining does: shown, and for its drops
/// if asked, with those of what stood on it.
#[test]
fn scripts_break_blocks() {
    let mut app = app();
    let (below, east, tuft) = (AT - IVec3::Y, AT + IVec3::X, AT + IVec3::Y);
    // A lamp that needs what's under it stands on the breaker.
    let standing = state("test:standing");
    app.world_mut()
        .run_system_once(move |mut voxels: Voxels| {
            voxels.set(east, state("fixture:lamp"));
            voxels.set(AT, state("test:breaker"));
            voxels.set(tuft, standing);
        })
        .unwrap();
    use_at(&mut app, "test:breaker");
    assert!(!disabled(&app));
    for pos in [below, east, AT, tuft] {
        assert_eq!(get(&mut app, pos), BlockState::AIR, "{pos}");
    }
    let items = lying(&mut app);
    let what: Vec<_> = (items.iter()).map(|(id, n, _)| (id.as_str(), *n)).collect();
    assert_eq!(
        what,
        [
            ("fixture:stone[ore=none,rock=fixture:stone]", 1),
            ("test:breaker", 1),
            ("test:standing", 1)
        ],
        "not the lamp's, broken without `drops`"
    );
    assert_eq!(items[0].2, below.as_vec3() + Vec3::splat(0.5));
    let shown = &app.world().resource::<Shown>().effects;
    let shown: Vec<_> = (shown.iter()).map(|e| (e.pos, e.state, e.kind)).collect();
    assert_eq!(
        shown,
        [
            (below, "fixture:stone"),
            (east, "fixture:lamp"),
            (AT, "test:breaker")
        ]
        .map(|(pos, id)| (pos, state(id), BlockEffectKind::Broken))
    );
    assert_eq!(stored(&app, "gone"), Plain::Text("air".into()));
    for (key, done) in [
        ("below", true),
        ("east", true),
        ("air", false),
        ("typo", false),
        ("far", false),
        ("itself", true),
    ] {
        assert_eq!(stored(&app, key), Plain::Bool(done), "{key}");
    }
}

/// Breaking a voxel of two halves breaks both, each shown and giving its
/// own.
#[test]
fn both_halves_of_two_are_broken() {
    let mut app = app();
    let below = AT - IVec3::Y;
    let half = |of: &str, half: &str| {
        let id = format!("fixture:slab({of})");
        content().block_state(&id, &[("half", half)]).unwrap()
    };
    let halves = [
        half("fixture:stone", "bottom"),
        half("fixture:thatch", "top"),
    ];
    app.world_mut()
        .run_system_once(move |mut voxels: Voxels| {
            assert!(voxels.set_block(below, VoxelBlock::Halves(halves)));
        })
        .unwrap();
    use_at(&mut app, "test:breaker");
    assert_eq!(get(&mut app, below), BlockState::AIR);
    let slabs = lying(&mut app).into_iter().map(|(id, n, _)| (id, n));
    let slabs: Vec<_> = slabs.filter(|(id, _)| id.contains("slab")).collect();
    assert_eq!(slabs.len(), 2, "{slabs:?}");
    let shown = &app.world().resource::<Shown>().effects;
    let shown: Vec<_> = (shown.iter().filter(|e| e.pos == below))
        .map(|e| e.state)
        .collect();
    assert_eq!(shown, halves);
}

/// A gravestone isn't a script's to break: what it holds would be lost.
#[test]
fn a_gravestone_isnt_broken() {
    let mut app = app();
    let (below, grave) = (AT - IVec3::Y, content().grave().unwrap());
    app.world_mut()
        .run_system_once(move |mut voxels: Voxels| voxels.set(below, grave))
        .unwrap();
    use_at(&mut app, "test:robber");
    assert!(disabled(&app));
    assert_eq!(get(&mut app, below), grave);
}

/// `world.play_sound` and `world.show_particles` are heard and seen where
/// they're told, so many a call: here the last is one too many, those
/// that name nothing counting too.
#[test]
fn scripts_play_sounds_and_show_particles() {
    let mut app = app();
    use_at(&mut app, "test:clanker");
    assert!(disabled(&app), "the 17th is an error");
    // (A failed hook keeps no `storage`: what it says is in the log.)
    let logged: Vec<String> = (app.world().resource::<ScriptRuntime>().log_lines())
        .into_iter()
        .map(|line| line.message)
        .collect();
    assert_eq!(logged.last().map(String::as_str), Some("false false false"));
    let middle = AT.as_dvec3() + 0.5;
    let shown = app.world().resource::<Shown>();
    let sound = content().sound("fixture:stone").unwrap();
    assert_eq!(shown.sounds, vec![SoundAt { at: middle, sound }; 13]);
    let [steam] = shown.particles[..] else {
        panic!("{:?}", shown.particles)
    };
    assert_eq!(steam.at, middle + bevy::math::DVec3::Y * 0.5);
    let effect = &content().particles[steam.effect as usize];
    assert_eq!(effect.id, "fixture:steam");
}

/// A block at the last voxel before a chunk edge keeps its centre,
/// even where that centre isn't representable by Luau vectors.
#[test]
fn scripts_keep_far_block_handles_in_their_own_chunk() {
    let mut app = app();
    let pos = IVec3::new(8_388_623, 4, 8);
    insert_chunk(&mut app, ChunkCoord::split(pos).0.0, Chunk::default());
    let middle = pos.as_dvec3() + 0.5;
    use_block(&mut app, "test:dropper", pos);
    assert_eq!(stored(&app, "sword"), Plain::Bool(true));
    let world = app.world_mut();
    assert!(
        world
            .query_filtered::<&Body, With<DroppedItem>>()
            .iter(world)
            .any(|body| body.position == middle)
    );
    use_block(&mut app, "test:clanker", pos);
    assert_eq!(app.world().resource::<Shown>().sounds[0].at, middle);
}

/// How long `world.find` takes over 35,937 loaded voxels, a call. Run it
/// by name, with `--ignored --nocapture`.
#[test]
#[ignore = "a measurement, not a check"]
fn measure_find() {
    let mut app = app();
    let mut ground = Chunk::default();
    for (i, id) in ["fixture:stone", "fixture:soil", "fixture:planks"]
        .into_iter()
        .cycle()
        .take(16 * 16 * 16)
        .enumerate()
    {
        ground.set(i % 16, i / 16 % 16, i / 256, state(id));
    }
    for at in 0..27 {
        let coord = IVec3::new(at % 3, at / 3 % 3, at / 9) - IVec3::ONE;
        if coord != IVec3::ZERO && coord != IVec3::Y {
            insert_chunk(&mut app, coord, ground.clone());
        }
    }
    use_at(&mut app, "test:surveyor");
    for _ in 0..5 {
        app.world_mut().write_message(BlockUsed {
            pos: AT,
            player: None,
        });
        let started = std::time::Instant::now();
        app.update();
        app.update();
        println!("{:.3} ms a call", started.elapsed().as_secs_f64() * 10.0);
    }
    assert!(!disabled(&app));
}

/// The item a block breaks into has its `data` as the script left it, not as
/// it was before.
#[test]
fn a_block_destroyed_keeps_the_data_its_script_just_set() {
    let mut app = app();
    use_at(&mut app, "test:tally");
    assert!(get(&mut app, AT).is_air());
    let mut items = app.world_mut().query::<&DroppedItem>();
    let item = items.single(app.world()).unwrap();
    let packed = item.stack.data.packed.as_ref().unwrap();
    let data = packed.contents.parts["data"].value.as_table().unwrap();
    assert_eq!(data["uses"], Plain::Int(1));
}
