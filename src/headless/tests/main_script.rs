//! A `server` mod's main script through the whole game: it hears the
//! player join and what they say, and drops what it refuses, while the
//! client, which never has a server mod, carries on as usual.

use bevy::prelude::*;
use defaria_client::{chat::ChatLog, net::ToServer};
use defaria_core::{
    chat::ChatKind,
    content::{
        Content,
        load::{ModFiles, order},
    },
    net::ClientMessage,
    script::{ScriptRuntime, ScriptSettings, ScriptSources, Side},
    testing::test_mods,
};
use defaria_server::script::ScriptIndex;

use crate::headless::{Multiplayer, test_multiplayer};

const RULES: &str = r#"
function on_player_joined(player)
    log.info("joined", player.id ~= nil)
    player:tell("welcome")
end

-- No shouting.
function on_chat(player, text)
    log.info("heard", text)
    return string.upper(text) ~= text
end
"#;

/// The test mods, and on the server only a `server` mod, `rules`.
fn mods(server: bool) -> Vec<ModFiles> {
    let mut mods = test_mods(&[]);
    if server {
        mods.push(ModFiles::new(
            "test-mods/rules",
            r#"{ id: "rules", name: "Rules", side: "server", main: "rules", dependencies: ["fixture"] }"#,
            &[("scripts/rules.luau", RULES)],
        ));
    }
    mods
}

fn game() -> Multiplayer {
    let runtime = |side, server| {
        let sources = ScriptSources::from_mods(&order(mods(server), &mut Vec::new()));
        ScriptRuntime::new(side, sources, ScriptSettings::untimed())
    };
    let mut game = test_multiplayer(1);
    let server_content = Content::from_mods(mods(true));
    assert!(
        server_content.errors.is_empty(),
        "{:?}",
        server_content.errors
    );
    let server = runtime(Side::Server, true);
    game.server
        .insert_resource(ScriptIndex::new(&server_content, &server))
        .insert_resource(server)
        .insert_resource(server_content);
    game.clients[0].insert_resource(runtime(Side::Client, false));
    game
}

fn said(app: &App) -> Vec<String> {
    let log = app.world().resource::<ChatLog>();
    (log.lines.iter())
        .filter(|(line, _)| line.kind == ChatKind::Said)
        .map(|(line, _)| line.text.clone())
        .collect()
}

#[test]
fn a_server_mods_main_script_hears_players_and_their_chat() {
    let mut game = game();
    game.settle();
    let logged: Vec<String> = (game.server.world().resource::<ScriptRuntime>().log_lines())
        .into_iter()
        .map(|line| line.message)
        .collect();
    assert!(logged.contains(&"joined true".into()), "{logged:?}");
    let log = game.clients[0].world().resource::<ChatLog>();
    assert!(
        log.lines.iter().any(|(line, _)| line.text == "welcome"),
        "told as they joined"
    );

    for text in ["hello", "HELLO"] {
        game.clients[0]
            .world_mut()
            .write_message(ToServer(ClientMessage::Chat(text.into())));
        for _ in 0..5 {
            game.update();
        }
    }
    assert_eq!(said(&game.clients[0]), ["hello"]);
}
