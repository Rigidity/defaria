//! What scripts do to players' hits, in a world of one chunk with no
//! rendering: a mod with a block, an item and a main script that change
//! them.

use std::{sync::OnceLock, time::Duration};

use super::*;
use crate::{
    block_entity::{BlockData, BlockEntityPlugin},
    mining::{HitLanded, MiningPlugin},
    script::{ScriptPlugin, hooks::HookSettings},
};
use defaria_core::{
    content::{BlockState, ItemState, load::order},
    durability::WEAR_PER_USE,
    game_mode::GameMode,
    hotbar::{ActiveSlot, Hotbar},
    identity::PlayerId,
    inventory::{Inventory, ItemStack},
    mining::{Mining, damage_share},
    player::tests::local_player_at,
    script::{ScriptSettings, Side, source::ScriptSources},
    testing::{chunk_app, insert_chunk, test_mods},
    world::Chunk,
};

/// Needs an axe, but its script lets anything through, slowly, and says
/// what it was hit with.
const ICE: &str = r#"
function on_hit(block, player, hit)
    block.data.hit_with = hit.item and hit.item.id or "nothing"
    block.data.would_do = hit.damage
    block.data.heat = hit.heat
    return 0.25
end
"#;

/// Twice as hard on what's cracked, and counts its hits.
const PRYBAR: &str = r#"
function on_hit(item, player, hit, block)
    item.data.hits += 1
    if block.damage > 0 then
        return hit.damage * 2
    end
end
"#;

/// Nothing breaks logs; planks take what they'd take; a cobblestone, of
/// level 1, takes a tenth from anything; glass breaks the script; and it
/// would break bedrock, which nobody can mine.
const RULES: &str = r#"
function on_block_hit(block, player, hit)
    if hit.block.id == "fixture:log" then
        return false
    elseif hit.block.id == "fixture:cobblestone" then
        return hit.block.tool.level / 10
    elseif hit.block.id == "fixture:glass" then
        error("boom")
    elseif hit.block.id == "test:bedrock" then
        return 1
    end
end
"#;

fn content() -> &'static (Content, ScriptSources) {
    static CONTENT: OnceLock<(Content, ScriptSources)> = OnceLock::new();
    CONTENT.get_or_init(|| {
        let mods = || {
            let mut mods = test_mods(&[
                ("scripts/ice.luau", ICE),
                ("scripts/prybar.luau", PRYBAR),
                (
                    "blocks/ice.json5",
                    r#"{ model: "fixture:cube", textures: { all: "fixture:glass" }, hardness: 1,
                         tool: { kind: "axe" }, script: "ice", block_entity: { data: {} } }"#,
                ),
                (
                    "blocks/bedrock.json5",
                    r#"{ model: "fixture:cube", textures: { all: "fixture:glass" }, hardness: 1,
                         mineable: false }"#,
                ),
                (
                    "items/prybar.json5",
                    r#"{ texture: "fixture:moss", unique: true, script: "prybar", data: { hits: 0 },
                         tool: { kind: "axe", damage: 0.1, durability: 100 } }"#,
                ),
            ]);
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

/// An item, by its id, or a pickaxe with a copper head (level 0).
fn item(id: &str) -> ItemState {
    let content = &content().0;
    match id {
        "copper pickaxe" => (content.item("fixture:pickaxe").unwrap())
            .state(&[("head", "fixture:copper")])
            .unwrap(),
        id => content.default_item(id).unwrap(),
    }
}

const TARGET: IVec3 = IVec3::new(5, 1, 5);

/// A chunk with `target` at [`TARGET`], and a player looking at it with
/// `held` in hand.
fn app(target: &str, held: Option<&str>) -> (App, Entity) {
    let (content, sources) = content();
    let mut app = chunk_app(content.clone(), Duration::from_millis(50));
    let runtime = ScriptRuntime::new(Side::Server, sources.clone(), ScriptSettings::untimed());
    assert!(runtime.load_errors().is_empty());
    app.add_plugins(AssetPlugin::default())
        .insert_resource(ScriptSettings::untimed())
        .insert_resource(HookSettings::untimed())
        .insert_resource(runtime)
        .add_plugins((BlockEntityPlugin, ScriptPlugin, MiningPlugin));
    let mut chunk = Chunk::default();
    chunk.set_at(TARGET, content.default_state(target).unwrap());
    insert_chunk(&mut app, IVec3::ZERO, chunk);
    let mut inventory = Inventory::new();
    let mut hotbar = Hotbar::default();
    if let Some(held) = held {
        let item = item(held);
        inventory.add(content, ItemStack::one(item));
        hotbar.assign(0, Some(item));
    }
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
        ))
        .id();
    app.update();
    app.update();
    (app, player)
}

/// Clicks, and waits for the next hit to be free to land. Returns the wear
/// the hit cost, if it did any damage.
fn click(app: &mut App, player: Entity) -> Option<u32> {
    let hold = |app: &mut App, holding| {
        let mut mining = app.world_mut().get_mut::<Mining>(player).unwrap();
        mining.hold(holding);
    };
    hold(app, true);
    app.update();
    let mut landed = app.world_mut().resource_mut::<Messages<HitLanded>>();
    let wear = landed.drain().last().map(|hit| hit.wear);
    hold(app, false);
    for _ in 0..6 {
        app.update();
    }
    wear
}

fn target(app: &mut App) -> (BlockState, u16) {
    let mut chunks = app.world_mut().query::<&Chunk>();
    let chunk = chunks.single(app.world()).unwrap();
    (chunk.at(TARGET), chunk.damage_at(TARGET)[0].share)
}

/// A block's `on_hit` says how much a hit takes off it, even one with
/// something that couldn't damage it, which it's told.
#[test]
fn a_block_says_what_a_hit_does() {
    let (mut app, player) = app("test:ice", None);
    // No wear: there's no axe in hand to wear.
    assert_eq!(click(&mut app, player), Some(0));
    assert_eq!(target(&mut app).1, damage_share(0.25, 1.0));
    for _ in 0..3 {
        assert!(!target(&mut app).0.is_air());
        click(&mut app, player);
    }
    assert!(target(&mut app).0.is_air());
}

/// No script makes a hit break a block nobody can mine.
#[test]
fn scripts_cant_mine_what_cant_be_mined() {
    let (mut app, player) = app("test:bedrock", None);
    assert_eq!(click(&mut app, player), None);
    let (block, damage) = target(&mut app);
    assert!(!block.is_air());
    assert_eq!(damage, 0);
}

/// The item in hand's `on_hit` gets the block and what the hit would do,
/// and its copy's `data`; saying nothing leaves the hit as it was.
#[test]
fn an_item_says_what_its_hits_do() {
    let (mut app, player) = app("fixture:planks", Some("test:prybar"));
    assert!(click(&mut app, player).is_some());
    let one = damage_share(0.1, 1.0);
    assert_eq!(target(&mut app).1, one);
    click(&mut app, player);
    assert_eq!(target(&mut app).1, one + damage_share(0.2, 1.0));
    let item: ItemState = content().0.default_item("test:prybar").unwrap();
    let inventory = app.world().get::<Inventory>(player).unwrap();
    let data = &inventory.in_hand(item).unwrap().data;
    assert!(format!("{data:?}").contains("Int(2)"), "{data:?}");
}

/// A hook is told how hot the item in hand is, as the hit's made.
#[test]
fn a_hook_hears_how_hot_the_tool_is() {
    use defaria_core::{block_entity::Value as Plain, tool_heat::ToolHeats};
    let (mut app, player) = app("test:ice", Some("fixture:drill"));
    let heard = |app: &mut App| {
        let mut data = app.world_mut().query::<&BlockData>();
        match data.single(app.world()).unwrap().0["heat"] {
            Plain::Float(heat) => heat,
            Plain::Int(heat) => heat as f64,
            ref other => panic!("{other:?}"),
        }
    };
    click(&mut app, player);
    assert_eq!(heard(&mut app), 0.0);
    let mut heats = app.world_mut().get_mut::<ToolHeats>(player).unwrap();
    heats.add(&content().0, item("fixture:drill"), 0.75);
    click(&mut app, player);
    // Cooled since by a frame at most.
    assert!((0.6..=0.75).contains(&heard(&mut app)));
}

/// A main script's `on_block_hit` hears of every hit, and can stop one.
#[test]
fn a_main_script_can_stop_hits() {
    let (mut app, player) = app("fixture:log", Some("fixture:axe"));
    assert_eq!(click(&mut app, player), None);
    assert_eq!(target(&mut app).1, 0);
    // It leaves others be.
    let (mut app, player) = self::app("fixture:planks", Some("fixture:axe"));
    assert!(click(&mut app, player).is_some());
}

/// A hit a script lets through wears the tool if it's of the kind the
/// block needs, though its level is too low, and nothing else.
#[test]
fn hits_let_through_wear_the_right_kind_of_tool() {
    for (held, wear) in [("copper pickaxe", WEAR_PER_USE), ("fixture:axe", 0)] {
        let (mut app, player) = app("fixture:cobblestone", Some(held));
        assert_eq!(click(&mut app, player), Some(wear), "{held}");
        assert!(target(&mut app).1 > 0, "{held}");
    }
}

/// A script that fails leaves the hit as it was. Creative hits aren't
/// asked about.
#[test]
fn failing_scripts_and_creative_leave_hits_alone() {
    let (mut app, player) = app("fixture:glass", None);
    assert_eq!(click(&mut app, player), Some(0));
    assert!(target(&mut app).1 > 0);
    let (mut app, player) = self::app("fixture:log", None);
    app.world_mut()
        .entity_mut(player)
        .insert(GameMode::Creative);
    click(&mut app, player);
    assert!(target(&mut app).0.is_air());
}
