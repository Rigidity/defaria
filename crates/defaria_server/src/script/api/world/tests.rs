//! The world edits the engine runs for scripts (`world.place_feature`)
//! and `world.find`, in a world of one chunk of stone below air.

use std::{sync::OnceLock, time::Duration};

use bevy::ecs::system::RunSystemOnce;

use crate::{
    block_entity::BlockEntityPlugin,
    script::{BlockUsed, ScriptPlugin, hooks::HookSettings, storage::ScriptStorage},
};
use bevy::prelude::*;
use defaria_core::{
    block_entity::Value as Plain,
    content::{BlockState, Content, load::order},
    mining::FULL_DAMAGE,
    script::{Caller, ScriptRuntime, ScriptSettings, Side, source::ScriptSources},
    testing::{chunk_app, insert_chunk, test_mods},
    world::{Chunk, Voxels},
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

fn mods() -> Vec<defaria_core::content::load::ModFiles> {
    let block = r#"{ model: "fixture:cube", textures: { all: "fixture:lamp" }, replaceable: true, script: "SCRIPT" }"#;
    let tree = r#"{type:"tree",log:{block:"fixture:log"},leaves:{block:"LEAF"},
        forms:[{trunk:[3,3],crown:{layers:[]},top:"cross"}]}"#;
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
        ("scripts/planter.luau", PLANTER),
        ("scripts/greedy.luau", GREEDY),
        ("scripts/far.luau", FAR),
        ("blocks/distant.json5", &block.replace("SCRIPT", "distant")),
        ("scripts/distant.luau", DISTANT),
        (
            "blocks/searcher.json5",
            &block.replace("SCRIPT", "searcher"),
        ),
        ("scripts/searcher.luau", SEARCHER),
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
    app.update();
    app
}

const AT: IVec3 = IVec3::new(8, 4, 8);

fn use_at(app: &mut App, id: &str) {
    let state = state(id);
    app.world_mut()
        .run_system_once(move |mut voxels: Voxels| voxels.set(AT, state))
        .unwrap();
    app.update();
    app.world_mut().write_message(BlockUsed {
        pos: AT,
        player: None,
    });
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
