//! Scripts acting on players through the player API, in a world of one
//! chunk with no rendering: a survival player, Ada, connected to a client.

use std::{sync::OnceLock, time::Duration};

use bevy::ecs::system::RunSystemOnce;

use super::*;
use crate::{
    block_entity::BlockEntityPlugin,
    script::{BlockUsed, ScriptPlugin, hooks::HookSettings, storage::ScriptStorage},
    server::PlayerInputs,
    stats::StatsPlugin,
};
use defaria_core::{
    block_entity::Value as Plain,
    content::{BlockState, load::order},
    net::{ClientLink, link},
    physics::Body,
    player::player,
    script::{Caller, ScriptRuntime, ScriptSettings, Side, source::ScriptSources},
    stats::MAX_HEALTH,
    testing::{chunk_app, insert_chunk, test_mods},
    world::{Chunk, Voxels},
};

const REWARDER: &str = r#"
function on_use(block, player)
    -- 5 copper ingots and 3 iron (the default).
    storage.given = player:give("fixture:ingot", 5, { metal = "fixture:copper" })
        + player:give("fixture:ingot", 3)
    storage.copper = player:count("fixture:ingot", { metal = "fixture:copper" })
    storage.all = player:count("fixture:ingot")
    -- Not 6 copper: nothing's taken.
    storage.too_many = player:take("fixture:ingot", 6, { metal = "fixture:copper" })
    -- 4 of any: the latest first, the 3 iron and a copper.
    storage.took = player:take("fixture:ingot", 4)
    -- Any matcher, as mod files write them.
    storage.listed = player:count({ "fixture:ingot", "fixture:stick" })
    storage.copper_left = player:count({ item = "fixture:ingot", when = { metal = "fixture:copper" } })
    storage.nothing = player:count("nobody:nothing")
    storage.health = player.stats.health.value
    storage.max = player.stats.health.max
    storage.playing = #world.players()
    storage.first = world.players()[1].id == player.id
    player:damage(10, "was zapped")
    player:teleport(vector.create(1.5, 100, 2.5))
    player:tell("well done")
end
"#;

const BAD: &str = r#"
function on_use(block, player)
    player:give("fixture:nothing", 1)
end
"#;

const GREEDY: &str = r#"
function on_use(block, player)
    player:give("fixture:axe", 4294967295)
end
"#;

fn mods() -> Vec<defaria_core::content::load::ModFiles> {
    let block = r#"{ model: "fixture:cube", textures: { all: "fixture:lamp" }, script: "SCRIPT" }"#;
    test_mods(&[
        (
            "blocks/rewarder.json5",
            &block.replace("SCRIPT", "rewarder"),
        ),
        ("blocks/bad.json5", &block.replace("SCRIPT", "bad")),
        ("scripts/rewarder.luau", REWARDER),
        ("scripts/bad.luau", BAD),
        ("blocks/greedy.json5", &block.replace("SCRIPT", "greedy")),
        ("scripts/greedy.luau", GREEDY),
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

const AT: IVec3 = IVec3::new(4, 4, 4);
const ADA: PlayerId = PlayerId([9; 32]);

fn app() -> (App, Entity, ClientLink) {
    let mut app = chunk_app(content().clone(), Duration::from_millis(50));
    let sources = ScriptSources::from_mods(&order(mods(), &mut Vec::new()));
    let runtime = ScriptRuntime::new(Side::Server, sources, ScriptSettings::untimed());
    assert!(
        runtime.load_errors().is_empty(),
        "{:?}",
        runtime.load_errors()
    );
    app.add_plugins(AssetPlugin::default())
        .insert_resource(ScriptSettings::untimed())
        .insert_resource(HookSettings::untimed())
        .insert_resource(runtime)
        .add_plugins((BlockEntityPlugin, ScriptPlugin, StatsPlugin));
    insert_chunk(&mut app, IVec3::ZERO, Chunk::default());
    let (client, server) = link();
    let ada = app
        .world_mut()
        .spawn((
            Name::new("Ada"),
            ADA,
            player(DVec3::new(0.5, 50.0, 0.5), Look::default()),
            GameMode::Survival,
            Inventory::new(),
            Connection::new(server),
            PlayerInputs::new(true),
        ))
        .id();
    app.update();
    (app, ada, client)
}

fn set(app: &mut App, pos: IVec3, state: BlockState) {
    app.world_mut()
        .run_system_once(move |mut voxels: Voxels| voxels.set(pos, state))
        .unwrap();
}

fn use_block(app: &mut App, id: &str) {
    set(app, AT, content().default_state(id).unwrap());
    app.update();
    app.world_mut().write_message(BlockUsed {
        pos: AT,
        player: Some(PlayerView {
            id: Some(ADA),
            pos: Vec3::ZERO,
            look: Vec3::NEG_Z,
            mode: GameMode::Survival,
            sneaking: false,
            target: None,
        }),
    });
    for _ in 0..3 {
        app.update();
    }
}

fn stored(app: &App, key: &str) -> Plain {
    app.world().resource::<ScriptStorage>().0["test"][key].clone()
}

fn ingot(metal: &str) -> ItemState {
    let when = vec![("metal".to_string(), metal.to_string())];
    matching(content(), "fixture:ingot", Some(&when)).unwrap()[0]
}

#[test]
fn scripts_reward_hurt_move_and_tell_a_player() {
    let (mut app, ada, mut client) = app();
    use_block(&mut app, "test:rewarder");
    assert!(
        !app.world()
            .resource::<ScriptRuntime>()
            .is_disabled(Caller::Block(AT))
    );
    assert_eq!(stored(&app, "given"), Plain::Int(8));
    assert_eq!(stored(&app, "copper"), Plain::Int(5));
    assert_eq!(stored(&app, "all"), Plain::Int(8));
    assert_eq!(stored(&app, "too_many"), Plain::Bool(false));
    assert_eq!(stored(&app, "took"), Plain::Bool(true));
    assert_eq!(stored(&app, "listed"), Plain::Int(4));
    assert_eq!(stored(&app, "copper_left"), Plain::Int(4));
    assert_eq!(stored(&app, "nothing"), Plain::Int(0));
    assert_eq!(stored(&app, "health"), Plain::Int(MAX_HEALTH as i64));
    assert_eq!(stored(&app, "max"), Plain::Int(MAX_HEALTH as i64));
    assert_eq!(stored(&app, "playing"), Plain::Int(1));
    assert_eq!(stored(&app, "first"), Plain::Bool(true));
    let inventory = app.world().get::<Inventory>(ada).unwrap();
    assert_eq!(inventory.count(ingot("fixture:copper")), 4);
    assert_eq!(inventory.count(ingot("fixture:iron")), 0);
    // Hurt, as the frame ended.
    let health = app.world().get::<Stats>(ada).unwrap().health();
    assert_eq!(health, MAX_HEALTH - 10.0);
    // Moved there.
    let feet = app.world().get::<Body>(ada).unwrap().position;
    assert!(
        (feet - DVec3::new(1.5, 100.0, 2.5)).length() < 1e-6,
        "{feet}"
    );
    // Told.
    let told = client.receive().into_iter().any(|message| {
        matches!(message, ServerMessage::Chat(ChatLine { kind: ChatKind::Notice, text, .. }) if text == "well done")
    });
    assert!(told);
}

#[test]
fn give_fits_the_weight_limit() {
    let (mut app, ada, _client) = app();
    app.world_mut()
        .get_mut::<Inventory>(ada)
        .unwrap()
        .max_weight = Some(0.0);
    use_block(&mut app, "test:rewarder");
    assert_eq!(stored(&app, "given"), Plain::Int(0));
    assert!(app.world().get::<Inventory>(ada).unwrap().is_empty());
}

#[test]
fn an_item_that_doesnt_exist_is_an_error() {
    let (mut app, ada, _client) = app();
    use_block(&mut app, "test:bad");
    assert!(
        app.world()
            .resource::<ScriptRuntime>()
            .is_disabled(Caller::Block(AT))
    );
    assert!(app.world().get::<Inventory>(ada).unwrap().is_empty());
}

#[test]
fn give_is_capped_however_much_fits() {
    let (mut app, ada, _client) = app();
    // Creative: no weight limit.
    *app.world_mut().get_mut::<GameMode>(ada).unwrap() = GameMode::Creative;
    use_block(&mut app, "test:greedy");
    assert!(
        app.world()
            .resource::<ScriptRuntime>()
            .is_disabled(Caller::Block(AT))
    );
    assert!(app.world().get::<Inventory>(ada).unwrap().is_empty());
}
