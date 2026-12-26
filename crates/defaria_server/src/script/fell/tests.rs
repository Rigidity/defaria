//! What scripts do to trees as they're felled, in a world of one chunk
//! with no rendering: each tree of the `test` mod has a script of its own,
//! and a main script hears of every one.

use std::{sync::OnceLock, time::Duration};

use bevy::ecs::system::RunSystemOnce;

use super::*;
use crate::{
    block_entity::BlockEntityPlugin,
    dropped_item::DroppedItem,
    durability::DurabilityPlugin,
    mining::{BlockMined, HitLanded, MiningPlugin},
    script::{ScriptPlugin, hooks::HookSettings, storage::PlayerScriptData},
};
use defaria_core::{
    block_entity::Value as Plain,
    content::{BlockState, ItemState, load::order},
    day::WorldTime,
    effect::{BlockEffect, BlockEffectKind},
    game_mode::GameMode,
    hotbar::{ActiveSlot, Hotbar},
    identity::PlayerId,
    inventory::{Inventory, ItemStack},
    mining::Mining,
    player::{Player, tests::local_player_at},
    script::{ScriptSettings, Side, source::ScriptSources},
    testing::{chunk_app, insert_chunk, test_mods},
    world::{Chunk, ChunkCoord, Stem, Voxels},
};

/// The trees, by name, with what their `on_fell` does.
const TREES: [(&str, &str); 12] = [
    // Counts its calls in the player's data, and says what it's told.
    (
        "told",
        r#"player.data.fells = (player.data.fells or 0) + 1
        player.data.told = `{tree.id} {tree.root} {tree.block.pos} {#tree.logs} {tree.wear}` ..
            ` {tree.drops} {tree.item.id} {tree.logs[1].id}`"#,
    ),
    (
        "stays",
        "player.data.fells = (player.data.fells or 0) + 1 return false",
    ),
    (
        "stump",
        r#"local logs = {}
        for _, log in tree.logs do
            if log.pos.y > tree.root.y then table.insert(logs, log) end
        end
        return { logs = logs, wear = 0.5, drops = "world" }"#,
    ),
    ("gone", r#"return { drops = "none", wear = 0 }"#),
    // Beyond a step from the log hit, and one it takes itself.
    (
        "planks",
        r#"for _, log in tree.logs do log:set("fixture:planks") end return false"#,
    ),
    ("fails", r#"error("boom")"#),
    ("misspelt", "return { drop = 'none' }"),
    ("one", "return { logs = tree.block }"),
    // Still the tree's logs, so they come down.
    (
        "turns",
        r#"for _, log in tree.logs do log:set_state({ axis = "x" }) end"#,
    ),
    // Takes it down its own way, however tall.
    (
        "breaks",
        "for _, log in tree.logs do log:destroy({ drops = true }) end return false",
    ),
    (
        "elsewhere",
        "return { logs = { tree.root + vector.create(1, 0, 0) } }",
    ),
    (
        "far",
        r#"world.block(tree.root + vector.create(3, 0, 0)):set("fixture:planks")"#,
    ),
];

/// The main script lets trees with a tool that isn't iron stand, and
/// counts what it's told comes down.
const RULES: &str = r#"
function on_tree_fell(tree, player)
    player.data.logs = #tree.logs
    player.data.drops = tree.drops
    if tree.item.state.head ~= "fixture:iron" then
        return false
    end
end
"#;

fn content() -> &'static (Content, ScriptSources) {
    static CONTENT: OnceLock<(Content, ScriptSources)> = OnceLock::new();
    CONTENT.get_or_init(|| {
        let mut files = Vec::new();
        for (name, body) in TREES {
            files.push((
                format!("features/{name}.json5"),
                format!(
                    r#"{{ type: "tree", log: {{ block: "fixture:log" }},
                         leaves: {{ block: "fixture:leaves" }}, script: "{name}",
                         felling: {{ tool: "axe", cost: 0.3 }},
                         forms: [{{ trunk: [4, 4], crown: {{ layers: [] }} }}] }}"#
                ),
            ));
            files.push((
                format!("scripts/{name}.luau"),
                format!("function on_fell(tree, player)\n{body}\nend"),
            ));
        }
        let files: Vec<(&str, &str)> = (files.iter())
            .map(|(path, text)| (path.as_str(), text.as_str()))
            .collect();
        let mods = || {
            let mut mods = test_mods(&files);
            mods.push(defaria_core::content::load::ModFiles::new(
                "test-mods/rules",
                r#"{ id: "rules", name: "Rules", side: "server", main: "rules",
                     dependencies: ["fixture"] }"#,
                &[("scripts/rules.luau", RULES)],
            ));
            mods
        };
        let content = Content::from_mods(mods());
        assert!(content.errors.is_empty(), "{:#?}", content.errors);
        let sources = ScriptSources::from_mods(&order(mods(), &mut Vec::new()));
        assert!(sources.errors.is_empty(), "{:?}", sources.errors);
        (content, sources)
    })
}

/// The log a player looks at, the second of the tree's four.
const TARGET: IVec3 = IVec3::new(5, 1, 5);
const HEIGHT: i32 = 4;

fn axe(head: &str) -> ItemState {
    let axe = content().0.item("fixture:axe").unwrap();
    axe.state(&[("head", &format!("fixture:{head}"))]).unwrap()
}

fn log() -> BlockState {
    content().0.default_state("fixture:log").unwrap()
}

/// A chunk with a tree of feature `test:<name>`, and a player looking at
/// [`TARGET`] with an axe in hand.
fn app(name: &str, head: &str) -> (App, Entity) {
    tall_app(name, head, HEIGHT)
}

/// [`app`] with a tree `height` tall, in as many chunks as it takes.
fn tall_app(name: &str, head: &str, height: i32) -> (App, Entity) {
    let (content, sources) = content();
    let mut app = chunk_app(content.clone(), Duration::from_millis(50));
    let runtime = ScriptRuntime::new(Side::Server, sources.clone(), ScriptSettings::untimed());
    assert!(
        runtime.load_errors().is_empty(),
        "{:?}",
        runtime.load_errors()
    );
    app.add_plugins(AssetPlugin::default())
        .insert_resource(ScriptSettings::untimed())
        .insert_resource(HookSettings::untimed())
        .insert_resource(runtime)
        .add_plugins((
            BlockEntityPlugin,
            ScriptPlugin,
            MiningPlugin,
            DurabilityPlugin,
        ));
    let stem = Stem {
        hold: 0,
        reach: 0,
        feature: format!("test:{name}"),
        root: TARGET - IVec3::Y,
        height,
        grown_at: None,
    };
    let mut chunks = vec![Chunk::default(); height.div_euclid(16) as usize + 1];
    for y in 0..height {
        let pos = stem.root + IVec3::Y * y;
        let (coord, local) = ChunkCoord::split(pos);
        let chunk = &mut chunks[coord.0.y as usize];
        chunk.set_at(local, log());
        chunk.mark_tree(local, &stem);
    }
    for (y, chunk) in chunks.into_iter().enumerate() {
        insert_chunk(&mut app, IVec3::Y * y as i32, chunk);
    }
    let mut inventory = Inventory::new();
    inventory.add(content, ItemStack::one(axe(head)));
    let mut hotbar = Hotbar::default();
    hotbar.assign(0, Some(axe(head)));
    let player = app
        .world_mut()
        .spawn((
            local_player_at(Transform::from_xyz(2.5, 1.5, 5.5).looking_to(Vec3::X, Vec3::Y)),
            PlayerId([5; 32]),
            Name::new("Ada"),
            inventory,
            hotbar,
            ActiveSlot::default(),
            GameMode::Survival,
            PlayerScriptData::default(),
        ))
        .id();
    app.update();
    app.update();
    (app, player)
}

/// The blocks mined and the effects shown so far, in order.
#[derive(Resource, Default)]
struct Seen {
    mined: Vec<(IVec3, BlockState)>,
    effects: Vec<(IVec3, BlockEffectKind)>,
}

fn see(app: &mut App) {
    let world = app.world_mut();
    let mined: Vec<_> = (world.resource_mut::<Messages<BlockMined>>().drain())
        .map(|mined| (mined.pos, mined.old))
        .collect();
    let effects: Vec<_> = (world.resource_mut::<Messages<BlockEffect>>().drain())
        .map(|effect| (effect.pos, effect.kind))
        .collect();
    let mut seen = world.get_resource_or_init::<Seen>();
    seen.mined.extend(mined);
    seen.effects.extend(effects);
}

/// Clicks `times`, waiting for each hit to land. Returns the wear of each
/// that did something.
fn chop(app: &mut App, player: Entity, times: usize) -> Vec<u32> {
    let hold = |app: &mut App, holding| {
        let mut mining = app.world_mut().get_mut::<Mining>(player).unwrap();
        mining.hold(holding);
    };
    let mut wear = Vec::new();
    for _ in 0..times {
        hold(app, true);
        app.update();
        let mut landed = app.world_mut().resource_mut::<Messages<HitLanded>>();
        wear.extend(landed.drain().map(|hit| hit.wear));
        see(app);
        hold(app, false);
        for _ in 0..6 {
            app.update();
        }
    }
    wear
}

fn at(app: &mut App, pos: IVec3) -> BlockState {
    (app.world_mut())
        .run_system_once(move |voxels: Voxels| voxels.get(pos).unwrap())
        .unwrap()
}

/// The tree's column, from the root up.
fn column(app: &mut App) -> Vec<String> {
    (0..HEIGHT)
        .map(|y| at(app, TARGET.with_y(y)))
        .map(|state| content().0.block_of(state).id.clone())
        .collect()
}

/// What the player's script data says for `key` in mod `of`.
fn data(app: &mut App, player: Entity, of: &str, key: &str) -> Plain {
    let data = app.world().get::<PlayerScriptData>(player).unwrap();
    data.0[of][key].clone()
}

/// How many logs the player carries, and how many lie in the world.
fn logs(app: &mut App, player: Entity) -> (u32, u32) {
    let content = &content().0;
    let log = content.default_item("fixture:log").unwrap();
    let carried = app.world().get::<Inventory>(player).unwrap().count(log);
    let mut dropped = app.world_mut().query::<&DroppedItem>();
    let dropped = (dropped.iter(app.world()))
        .filter(|item| item.stack.item == log)
        .map(|item| item.stack.count)
        .sum();
    (carried, dropped)
}

const LOG: &str = "fixture:log";
const AIR: &str = "air";

/// Both hooks are asked once, by the hit that finishes the tree, and
/// saying nothing fells it as it would have been.
#[test]
fn scripts_hear_of_a_tree_once_as_it_falls() {
    let (mut app, player) = app("told", "iron");
    assert_eq!(chop(&mut app, player, 1), [0]);
    assert_eq!(column(&mut app), [LOG; 4]);
    let told = app.world().get::<PlayerScriptData>(player).unwrap();
    assert!(told.0.is_empty(), "{told:?}");
    assert_eq!(chop(&mut app, player, 1), [4000]);
    assert_eq!(column(&mut app), [AIR; 4]);
    assert_eq!(logs(&mut app, player), (4, 0));
    assert_eq!(data(&mut app, player, "test", "fells"), Plain::Int(1));
    let told = "test:told 5, 0, 5 5, 1, 5 4 4 player fixture:axe fixture:log";
    assert_eq!(
        data(&mut app, player, "test", "told"),
        Plain::Text(told.into())
    );
    assert_eq!(data(&mut app, player, "rules", "logs"), Plain::Int(4));
    // One block mined, the log hit, and every log seen to break, it last.
    let seen = app.world().resource::<Seen>();
    assert_eq!(seen.mined, [(TARGET, log())]);
    let broken = [0, 2, 3, 1].map(|y| (TARGET.with_y(y), BlockEffectKind::Broken));
    assert_eq!(seen.effects[0], (TARGET, BlockEffectKind::Hit));
    assert_eq!(seen.effects[1..], broken);
}

/// `false` leaves the tree up, costs nothing, and leaves the log's cracks
/// as they were, so the next hit asks again. Mains aren't asked about it.
#[test]
fn a_script_can_keep_a_tree_up() {
    let (mut app, player) = app("stays", "iron");
    assert_eq!(chop(&mut app, player, 3), [0]);
    assert_eq!(column(&mut app), [LOG; 4]);
    assert_eq!(logs(&mut app, player), (0, 0));
    assert_eq!(data(&mut app, player, "test", "fells"), Plain::Int(2));
    let data = app.world().get::<PlayerScriptData>(player).unwrap();
    assert!(!data.0.contains_key("rules"), "{data:?}");
    let seen = app.world().resource::<Seen>();
    assert!(seen.mined.is_empty());
    let (hit, blocked) = (BlockEffectKind::Hit, BlockEffectKind::Blocked);
    assert_eq!(
        seen.effects,
        [hit, blocked, blocked].map(|kind| (TARGET, kind))
    );
}

/// A log of a tree that's kept up doesn't mend while it's still being hit.
#[test]
fn hits_on_a_tree_kept_up_put_mending_off() {
    let (mut app, player) = app("stays", "iron");
    chop(&mut app, player, 1);
    let damage = |app: &mut App| {
        (app.world_mut())
            .run_system_once(|voxels: Voxels| voxels.damage(TARGET))
            .unwrap()
    };
    let once = damage(&mut app);
    assert!(once[0] > 0);
    for _ in 0..4 {
        app.world_mut().resource_mut::<WorldTime>().ticks += 8 * 20;
        assert_eq!(chop(&mut app, player, 1), [0; 0]);
        assert_eq!(damage(&mut app), once);
    }
    app.world_mut().resource_mut::<WorldTime>().ticks += 20 * 20;
    assert!(damage(&mut app)[0] < once[0], "left alone, it mends");
}

/// A main script has a say over any mod's trees.
#[test]
fn a_main_script_can_keep_any_tree_up() {
    let (mut app, player) = app("told", "copper");
    chop(&mut app, player, 6);
    assert_eq!(column(&mut app), [LOG; 4]);
    assert_eq!(logs(&mut app, player), (0, 0));
}

/// Which logs come down, where they go and what it costs are a script's to
/// say, and the next script is told them.
#[test]
fn a_script_says_which_logs_fall_where_and_for_how_much() {
    let (mut app, player) = app("stump", "iron");
    assert_eq!(chop(&mut app, player, 2), [0, 500]);
    assert_eq!(column(&mut app), [LOG, AIR, AIR, AIR]);
    assert_eq!(logs(&mut app, player), (0, 3));
    assert_eq!(data(&mut app, player, "rules", "logs"), Plain::Int(3));
    let drops = data(&mut app, player, "rules", "drops");
    assert_eq!(drops, Plain::Text("world".into()));

    let (mut app, player) = self::app("gone", "iron");
    assert_eq!(chop(&mut app, player, 2), [0, 0]);
    assert_eq!(column(&mut app), [AIR; 4]);
    assert_eq!(logs(&mut app, player), (0, 0));
}

/// A tree's script may change any of its logs, however far from the one
/// hit, but nothing else out of reach.
#[test]
fn a_script_can_change_the_logs_itself_and_nothing_further() {
    let (mut app, player) = app("planks", "iron");
    assert_eq!(chop(&mut app, player, 2), [0]);
    assert_eq!(column(&mut app), ["fixture:planks"; 4]);
    assert_eq!(logs(&mut app, player), (0, 0));

    let (mut app, player) = self::app("far", "iron");
    chop(&mut app, player, 2);
    assert!(at(&mut app, TARGET + IVec3::new(3, -1, 0)).is_air());
    assert_eq!(column(&mut app), [AIR; 4]);
}

/// A log a script only turned is still one of the tree's: the one hit and
/// the rest alike.
#[test]
fn logs_a_script_turned_still_fall() {
    let (mut app, player) = app("turns", "iron");
    assert_eq!(chop(&mut app, player, 2), [0, 4000]);
    assert_eq!(column(&mut app), [AIR; 4]);
    assert_eq!(logs(&mut app, player), (4, 0));
    assert_eq!(app.world().resource::<Seen>().mined.len(), 1);
}

/// A script can break every log of the tallest tree itself.
#[test]
fn a_script_can_take_a_tall_tree_down_its_own_way() {
    // More than any other hook may break in a call.
    let (mut app, player) = tall_app("breaks", "iron", 20);
    let wear = chop(&mut app, player, 20);
    assert!(wear.len() < 20 && wear.iter().all(|wear| *wear < 20_000));
    assert_eq!(column(&mut app), [AIR; 4]);
    assert!(at(&mut app, TARGET.with_y(19)).is_air());
    assert_eq!(logs(&mut app, player), (0, 20));
}

/// A script that fails, or returns what isn't the tree's logs or isn't
/// anything it can say, leaves the tree to fall as it would have.
#[test]
fn a_failing_script_leaves_the_tree_to_fall() {
    for name in ["fails", "elsewhere", "misspelt", "one"] {
        let (mut app, player) = app(name, "iron");
        assert_eq!(chop(&mut app, player, 2), [0, 4000], "{name}");
        assert_eq!(column(&mut app), [AIR; 4], "{name}");
        assert_eq!(logs(&mut app, player), (4, 0), "{name}");
    }
}

/// A tree whose first log doesn't fit isn't felled, and no script is told
/// it is.
#[test]
fn no_script_is_asked_about_a_tree_that_cant_be_taken() {
    let (mut app, player) = app("told", "iron");
    let content = &content().0;
    let room = defaria_core::inventory::model::item_weight(content, axe("iron"));
    let mut inventory = Inventory::new().with_max_weight(room);
    inventory.add(content, ItemStack::one(axe("iron")));
    app.world_mut().entity_mut(player).insert(inventory);
    chop(&mut app, player, 4);
    assert_eq!(column(&mut app), [LOG; 4]);
    let data = app.world().get::<PlayerScriptData>(player).unwrap();
    assert!(data.0.is_empty(), "{data:?}");
}

/// Sneaking, which cuts one log of these trees, fells nothing to ask about.
#[test]
fn cutting_one_log_isnt_felling() {
    let (mut app, player) = app("stays", "iron");
    app.world_mut().get_mut::<Player>(player).unwrap().sneaking = true;
    chop(&mut app, player, 2);
    assert_eq!(column(&mut app), [LOG, AIR, LOG, LOG]);
}
