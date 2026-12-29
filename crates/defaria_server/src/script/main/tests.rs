//! Mods' main scripts' hooks, with a `server` mod, `rules`, whose main
//! script keeps what it hears in its storage, in a world of one chunk
//! with no rendering.

use std::{sync::OnceLock, time::Duration};

use bevy::{ecs::system::RunSystemOnce, math::DVec3};

use super::*;
use crate::{
    block_entity::BlockEntityPlugin,
    chat::ChatPlugin,
    script::{ScriptPlugin, storage::ScriptStorage},
    server::PlayerInputs,
    stats::{Damage, DamageCause, StatsPlugin},
};
use defaria_core::{
    block_entity::Value,
    chat::{ChatKind, ChatLine},
    content::{
        Content,
        load::{ModFiles, order},
    },
    net::{ClientLink, ClientMessage, ServerMessage, link},
    player::player,
    script::{ScriptSettings, Side, source::ScriptSources},
    stats::Stats,
    testing::{MAX_HEALTH, chunk_app, insert_chunk, test_mods},
    world::Chunk,
};

const RULES: &str = r#"
function on_player_joined(player)
    storage.joined = player.id
    storage.mode = player.mode
    storage.joins = (storage.joins or 0) + 1
end

function on_player_left(player)
    storage.left = player.id
end

function on_player_died(player)
    storage.died = (storage.died or 0) + 1
end

-- Falls hurt half as much; commands not at all.
function on_damage(player, amount, cause)
    storage.cause = cause
    if cause == "command" then
        return 0
    end
    return amount / 2
end

function on_block_mined(block, player, old)
    storage.mined = old.id
    block:set("fixture:glass")
end

function on_quest_done(player, quest)
    storage.quest = quest
    storage.quester = player.id
end

function on_ship_launched(here, to, x, y, z)
    storage.launch = to .. " " .. y
end

function on_ship_landed(here, from, x, y, z)
    storage.landed = from .. " " .. z
end

function on_clue_found(player, clue)
    storage.clue = clue
    storage.finder = player.id
end

function on_player_respawned(player)
    storage.respawned = (storage.respawned or 0) + 1
    storage.health = player.stats.health.value
end

function on_block_placed(block, player, placed)
    storage.placed = block.id .. " " .. placed.id .. " " .. player.id
    block:neighbour("up"):set("fixture:glass")
end

function on_crafted(player, item, count)
    player:tell("Made " .. item.name)
    storage.crafted = item.id .. " " .. count
end

function on_tool_broke(player, item)
    storage.broke = item.id
end

function on_item_eaten(player, item)
    storage.eaten = item.id
end

-- No shouting; and "boom" breaks the script.
function on_chat(player, text)
    if text == "boom" then
        error("boom")
    end
    return string.upper(text) ~= text
end
"#;

fn mods() -> Vec<ModFiles> {
    let mut mods = test_mods(&[]);
    mods.push(ModFiles::new(
        "test-mods/rules",
        r#"{ id: "rules", name: "Rules", side: "server", main: "rules", dependencies: ["fixture"] }"#,
        &[("scripts/rules.luau", RULES)],
    ));
    mods
}

fn content() -> &'static Content {
    static CONTENT: OnceLock<Content> = OnceLock::new();
    CONTENT.get_or_init(|| {
        let content = Content::from_mods(mods());
        assert!(content.errors.is_empty(), "{:#?}", content.errors);
        content
    })
}

const ADA: PlayerId = PlayerId([5; 32]);

fn app() -> App {
    let mut app = chunk_app(content().clone(), Duration::from_millis(50));
    let sources = ScriptSources::from_mods(&order(mods(), &mut Vec::new()));
    assert!(sources.errors.is_empty(), "{:?}", sources.errors);
    let runtime = ScriptRuntime::new(Side::Server, sources, ScriptSettings::untimed());
    assert!(
        runtime.load_errors().is_empty(),
        "{:?}",
        runtime.load_errors()
    );
    assert_eq!(runtime.mains_with_hook(ON_CHAT), ["rules:rules"]);
    app.add_plugins(AssetPlugin::default())
        .insert_resource(ScriptSettings::untimed())
        .insert_resource(HookSettings::untimed())
        .insert_resource(runtime)
        .add_plugins((BlockEntityPlugin, ScriptPlugin, StatsPlugin, ChatPlugin));
    insert_chunk(&mut app, IVec3::ZERO, Chunk::default());
    app.update();
    app
}

/// Ada joins, in survival: as a real join does, her game mode comes
/// after she does (from her file).
fn join(app: &mut App) -> (Entity, ClientLink) {
    let (client, server) = link();
    let ada = app
        .world_mut()
        .spawn((
            Name::new("Ada"),
            ADA,
            player(DVec3::new(0.5, 50.0, 0.5), Look::default()),
            Connection::new(server),
            PlayerInputs::new(true),
        ))
        .insert(GameMode::Survival)
        .id();
    frames(app, 3);
    (ada, client)
}

fn frames(app: &mut App, n: usize) {
    for _ in 0..n {
        app.update();
    }
}

fn stored(app: &App, key: &str) -> Option<Value> {
    let storage = app.world().resource::<ScriptStorage>();
    storage.0.get("rules")?.get(key).cloned()
}

fn health(app: &App, ada: Entity) -> f32 {
    app.world().get::<Stats>(ada).unwrap().health()
}

#[test]
fn players_joining_leaving_and_dying_are_heard() {
    let mut app = app();
    let (ada, _client) = join(&mut app);
    assert_eq!(stored(&app, "joined"), Some(Value::Text(ADA.to_string())));
    app.world_mut().despawn(ada);
    frames(&mut app, 2);
    assert_eq!(stored(&app, "left"), Some(Value::Text(ADA.to_string())));

    let (ada, _client) = join(&mut app);
    app.world_mut().write_message(Damage {
        target: ada,
        amount: 2.0 * MAX_HEALTH,
        cause: DamageCause::Fall("{player} hit the ground too hard".into()),
    });
    frames(&mut app, 3);
    assert_eq!(stored(&app, "died"), Some(Value::Int(1)));
}

#[test]
fn on_damage_changes_or_cancels_damage() {
    let mut app = app();
    let (ada, _client) = join(&mut app);
    app.world_mut().write_message(Damage {
        target: ada,
        amount: 30.0,
        cause: DamageCause::Fall("{player} hit the ground too hard".into()),
    });
    frames(&mut app, 2);
    assert_eq!(stored(&app, "cause"), Some(Value::Text("fall".into())));
    assert_eq!(health(&app, ada), MAX_HEALTH - 15.0);
    app.world_mut().write_message(Damage {
        target: ada,
        amount: 30.0,
        cause: DamageCause::Command,
    });
    frames(&mut app, 2);
    assert_eq!(stored(&app, "cause"), Some(Value::Text("command".into())));
    assert_eq!(health(&app, ada), MAX_HEALTH - 15.0);
}

#[test]
fn on_block_mined_hears_and_changes_the_block() {
    let mut app = app();
    let (ada, _client) = join(&mut app);
    let pos = IVec3::new(3, 3, 3);
    app.world_mut().write_message(BlockMined {
        player: ada,
        pos,
        old: content().default_state("fixture:stone").unwrap(),
    });
    frames(&mut app, 3);
    assert_eq!(
        stored(&app, "mined"),
        Some(Value::Text("fixture:stone".into()))
    );
    let glass = content().default_state("fixture:glass").unwrap();
    let chunk = app
        .world()
        .resource::<defaria_core::world::ChunkMap>()
        .get(defaria_core::world::ChunkCoord(IVec3::ZERO))
        .unwrap();
    assert_eq!(app.world().get::<Chunk>(chunk).unwrap().at(pos), glass);
}

#[test]
fn on_chat_drops_what_it_refuses() {
    let mut app = app();
    let (ada, mut client) = join(&mut app);
    client.receive();
    let line = |text: &str| ChatLine {
        kind: ChatKind::Said,
        from: Some("Ada".into()),
        text: text.into(),
    };
    let mut said = app.world_mut().resource_mut::<Said>();
    said.0.push((ada, line("hello")));
    said.0.push((ada, line("HELLO")));
    frames(&mut app, 2);
    let heard: Vec<String> = (client.receive().into_iter())
        .filter_map(|message| match message {
            ServerMessage::Chat(line) if line.kind == ChatKind::Said => Some(line.text),
            _ => None,
        })
        .collect();
    assert_eq!(heard, ["hello"]);
}

#[test]
fn a_main_that_isnt_a_script_is_reported() {
    let mut mods = test_mods(&[]);
    mods.push(ModFiles::new(
        "test-mods/rules",
        r#"{ id: "rules", name: "Rules", side: "server", main: "nowhere" }"#,
        &[("scripts/rules.luau", RULES)],
    ));
    let sources = ScriptSources::from_mods(&order(mods, &mut Vec::new()));
    assert_eq!(sources.errors.len(), 1, "{:?}", sources.errors);
    assert!(
        sources.errors[0].contains("rules:nowhere"),
        "{:?}",
        sources.errors
    );
    assert_eq!(sources.mods.last().unwrap().main, None);
}

#[test]
fn a_joining_player_is_seen_as_they_were_saved() {
    let mut app = app();
    join(&mut app);
    assert_eq!(stored(&app, "mode"), Some(Value::Text("survival".into())));
}

#[test]
fn joining_dead_isnt_dying() {
    let mut app = app();
    let (client, server) = link();
    app.world_mut().spawn((
        Name::new("Ada"),
        ADA,
        player(DVec3::new(0.5, 50.0, 0.5), Look::default()),
        GameMode::Survival,
        Connection::new(server),
        PlayerInputs::new(true),
        Dead::saved(None),
    ));
    frames(&mut app, 3);
    drop(client);
    assert_eq!(stored(&app, "joined"), Some(Value::Text(ADA.to_string())));
    assert_eq!(stored(&app, "died"), None);
}

#[test]
fn damage_that_isnt_taken_isnt_asked_about() {
    let mut app = app();
    let (ada, _client) = join(&mut app);
    *app.world_mut().get_mut::<GameMode>(ada).unwrap() = GameMode::Creative;
    app.world_mut().write_message(Damage {
        target: ada,
        amount: 30.0,
        cause: DamageCause::Fall("{player} hit the ground too hard".into()),
    });
    frames(&mut app, 2);
    assert_eq!(stored(&app, "cause"), None);
}

#[test]
fn a_failing_main_script_is_disabled_whole() {
    let mut app = app();
    let (ada, _client) = join(&mut app);
    assert_eq!(stored(&app, "joins"), Some(Value::Int(1)));
    let line = ChatLine {
        kind: ChatKind::Said,
        from: Some("Ada".into()),
        text: "boom".into(),
    };
    app.world_mut().resource_mut::<Said>().0.push((ada, line));
    frames(&mut app, 2);
    // Its other hooks stop too.
    join(&mut app);
    assert_eq!(stored(&app, "joins"), Some(Value::Int(1)));
}

/// A player who respawns is heard, with a new player's stats; one who leaves
/// dead isn't.
#[test]
fn players_respawning_are_heard() {
    let mut app = app();
    app.add_plugins((
        crate::spawn::SpawnPlugin,
        crate::respawn_point::RespawnPointPlugin,
    ));
    let feet = DVec3::new(32.5, 2., 0.5);
    app.insert_resource(crate::spawn::Start {
        feet,
        look: Default::default(),
    });
    let (ada, _client) = join(&mut app);
    let die = |app: &mut App, player: Entity| {
        app.world_mut().write_message(Damage {
            target: player,
            amount: 2.0 * MAX_HEALTH,
            cause: DamageCause::Fall("{player} hit the ground too hard".into()),
        });
        frames(app, 3);
        assert!(app.world().get::<Dead>(player).is_some());
    };
    die(&mut app, ada);
    assert_eq!(stored(&app, "respawned"), None);
    let sent = |app: &mut App, messages| {
        let mut connection = app.world_mut().get_mut::<Connection>(ada).unwrap();
        connection.set_inbox(messages);
    };
    sent(&mut app, vec![ClientMessage::Respawn]);
    app.update();
    sent(&mut app, Vec::new());
    frames(&mut app, 3);
    assert!(app.world().get::<Dead>(ada).is_none());
    assert_eq!(stored(&app, "respawned"), None, "still waiting for ground");
    let mut chunk = Chunk::default();
    let (coord, local) = defaria_core::world::ChunkCoord::split(IVec3::new(32, 1, 0));
    chunk.put(local, content().default_state("fixture:stone").unwrap());
    insert_chunk(&mut app, coord.0, chunk);
    frames(&mut app, 3);
    assert_eq!(stored(&app, "respawned"), Some(Value::Int(1)));
    let full = Some(Value::Int(MAX_HEALTH as i64));
    assert_eq!(stored(&app, "health"), full);

    die(&mut app, ada);
    app.world_mut().despawn(ada);
    frames(&mut app, 3);
    assert_eq!(stored(&app, "respawned"), Some(Value::Int(1)));
}

/// What players place, make, wear out and eat is heard, with the block or
/// the item it was; a placed block's hook can change the blocks by it.
#[test]
fn what_players_do_with_blocks_and_items_is_heard() {
    let mut app = app();
    let (player, _client) = join(&mut app);
    let pos = IVec3::new(3, 3, 3);
    let stone = content().default_state("fixture:stone").unwrap();
    let set = move |mut voxels: defaria_core::world::Voxels| voxels.set(pos, stone);
    assert!(app.world_mut().run_system_once(set).unwrap());
    let item = |id: &str| content().default_item(id).unwrap();
    let world = app.world_mut();
    // (Not what's in the voxel now, as a half of two isn't.)
    world.write_message(Placed {
        player,
        pos,
        block: content().default_state("fixture:soil").unwrap(),
    });
    world.write_message(Crafted {
        player,
        item: item("fixture:planks"),
        count: 4,
    });
    world.write_message(ToolBroke {
        player,
        item: item("fixture:pickaxe"),
    });
    world.write_message(Eaten {
        player,
        item: item("fixture:ration"),
    });
    frames(&mut app, 3);
    for (key, heard) in [
        ("placed", format!("fixture:stone fixture:soil {ADA}")),
        ("crafted", "fixture:planks 4".into()),
        ("broke", "fixture:pickaxe".into()),
        ("eaten", "fixture:ration".into()),
    ] {
        assert_eq!(stored(&app, key), Some(Value::Text(heard)), "{key}");
    }
    let above = move |voxels: defaria_core::world::Voxels| voxels.get(pos + IVec3::Y);
    assert_eq!(
        app.world_mut().run_system_once(above).unwrap(),
        content().default_state("fixture:glass")
    );
}

/// What a player did just before they left isn't told, since acting on them
/// would fail, and disable the script for everyone.
#[test]
fn a_player_leaving_before_their_hook_doesnt_disable_the_script() {
    let mut app = app();
    let (ada, _client) = join(&mut app);
    let planks = content().default_item("fixture:planks").unwrap();
    let made = |player| Crafted {
        player,
        item: planks,
        count: 4,
    };
    // As a disconnect can: after the craft was heard of, before the hook.
    app.world_mut().write_message(made(ada));
    app.world_mut()
        .run_system_once(collect_item_events)
        .unwrap();
    app.world_mut().despawn(ada);
    frames(&mut app, 3);
    assert_eq!(stored(&app, "crafted"), None);
    assert_eq!(stored(&app, "left"), Some(Value::Text(ADA.to_string())));
    let (ada, _client) = join(&mut app);
    app.world_mut().write_message(made(ada));
    frames(&mut app, 3);
    let crafted = Some(Value::Text("fixture:planks 4".into()));
    assert_eq!(stored(&app, "crafted"), crafted);
}

#[test]
fn on_quest_done_hears_quests_finished() {
    let mut app = app();
    let (ada, _client) = join(&mut app);
    let quest = content().quest_index("fixture:waystone").unwrap();
    app.world_mut()
        .write_message(QuestDone { player: ada, quest });
    frames(&mut app, 3);
    assert_eq!(
        stored(&app, "quest"),
        Some(Value::Text("fixture:waystone".into()))
    );
    assert_eq!(stored(&app, "quester"), Some(Value::Text(ADA.to_string())));
}

#[test]
fn on_clue_found_hears_clues_found() {
    let mut app = app();
    let (ada, _client) = join(&mut app);
    let clue = content().clue_index("fixture:plaque").unwrap();
    app.world_mut()
        .write_message(crate::clue::ClueFound { player: ada, clue });
    frames(&mut app, 3);
    assert_eq!(
        stored(&app, "clue"),
        Some(Value::Text("fixture:plaque".into()))
    );
    assert_eq!(stored(&app, "finder"), Some(Value::Text(ADA.to_string())));
}

#[test]
fn ships_tell_main_scripts_the_planet_and_seat() {
    let mut app = app();
    super::ship(
        app.world_mut(),
        false,
        "fixture:rocks",
        IVec3::new(1, -90, 3),
    );
    super::ship(app.world_mut(), true, "fixture:masses", IVec3::new(4, 5, 6));
    frames(&mut app, 3);
    assert_eq!(
        stored(&app, "launch"),
        Some(Value::Text("fixture:rocks -90".into()))
    );
    assert_eq!(
        stored(&app, "landed"),
        Some(Value::Text("fixture:masses 6".into()))
    );
}
