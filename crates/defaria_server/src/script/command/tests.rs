//! Commands two `server` mods' scripts register, run as the console and
//! as a player would.

use std::{sync::OnceLock, time::Duration};

use bevy::math::DVec3;

use super::*;
use crate::{
    block_entity::BlockEntityPlugin,
    command::{Operators, Source, run as run_line},
    script::ScriptPlugin,
};
use defaria_core::{
    content::{
        Content,
        load::{ModFiles, order},
    },
    game_mode::GameMode,
    identity::PlayerId,
    player::{Look, player},
    script::{ScriptSettings, Side, source::ScriptSources},
    testing::{chunk_app, test_mods},
};

const TOOLS: &str = r#"
commands.register("greet", "<name>", function(player, args)
    local from = if player then "a player" else "the console"
    return "hello " .. args[1] .. " from " .. from
end, { ops = false })

commands.register("refuse", "", function()
    return false, "no way"
end)

commands.register("boom", "", function()
    error("kaboom")
end)

commands.register("count", "", function()
    return 5
end)

commands.register("yes", "", function()
    return true
end)

-- The engine's: left out.
commands.register("fill", "", function()
    return "mine"
end)
"#;

const OTHER: &str = r#"
-- Taken by `tools`, which loads first: left out.
commands.register("greet", "", function()
    return "the other one"
end)
"#;

fn mods() -> Vec<ModFiles> {
    let mut mods = test_mods(&[]);
    for (id, script) in [("tools", TOOLS), ("utools", OTHER)] {
        mods.push(ModFiles::new(
            &format!("test-mods/{id}"),
            &format!(r#"{{ id: "{id}", name: "{id}", side: "server", main: "main" }}"#),
            &[("scripts/main.luau", script)],
        ));
    }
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

fn app() -> App {
    let mut app = chunk_app(content().clone(), Duration::from_millis(50));
    let sources = ScriptSources::from_mods(&order(mods(), &mut Vec::new()));
    let runtime = ScriptRuntime::new(Side::Server, sources, ScriptSettings::untimed());
    assert!(
        runtime.load_errors().is_empty(),
        "{:?}",
        runtime.load_errors()
    );
    app.add_plugins(AssetPlugin::default())
        .insert_resource(runtime)
        .init_resource::<Operators>()
        .add_plugins((BlockEntityPlugin, ScriptPlugin));
    app.update();
    app
}

fn console(app: &mut App, line: &str) -> CommandReply {
    run_line(app.world_mut(), Source::Console, line)
}

#[test]
fn a_mods_command_runs_and_answers() {
    let mut app = app();
    let reply = console(&mut app, "greet Ada");
    assert!(reply.ok, "{}", reply.text);
    assert_eq!(reply.text, "hello Ada from the console");
    let reply = console(&mut app, "/refuse");
    assert!(!reply.ok);
    assert_eq!(reply.text, "no way");
}

#[test]
fn only_the_first_of_a_name_counts_and_never_the_engines() {
    let mut app = app();
    let commands = app.world().resource::<ScriptCommands>();
    assert_eq!(commands.get("greet").unwrap().mod_id, "tools");
    assert!(commands.get("fill").is_none());
    let help = console(&mut app, "help");
    assert!(help.text.contains(", greet <name>"), "{}", help.text);
    let unknown = console(&mut app, "jump");
    assert!(!unknown.ok);
    assert!(unknown.text.contains("unknown command"), "{}", unknown.text);
}

#[test]
fn a_failing_command_is_off_until_the_scripts_reload() {
    let mut app = app();
    let reply = console(&mut app, "boom");
    assert!(!reply.ok);
    assert!(reply.text.contains("kaboom"), "{}", reply.text);
    let again = console(&mut app, "boom");
    assert!(again.text.contains("off until"), "{}", again.text);
    // Others still run.
    assert!(console(&mut app, "greet Ada").ok);
    // Reloaded, it runs again (and fails again).
    app.world_mut().resource_mut::<ScriptRuntime>().reload(None);
    let generation = app.world().resource::<ScriptRuntime>().generation();
    app.world_mut()
        .write_message(ScriptsReloaded { generation });
    app.update();
    let reply = console(&mut app, "boom");
    assert!(reply.text.contains("kaboom"), "{}", reply.text);
    assert_eq!(
        app.world()
            .resource::<ScriptCommands>()
            .get("greet")
            .unwrap()
            .mod_id,
        "tools"
    );
}

#[test]
fn one_players_failure_doesnt_turn_a_command_off_for_others() {
    let mut app = app();
    let spawn = |app: &mut App, n: u8| {
        app.world_mut()
            .spawn((
                PlayerId([n; 32]),
                player(DVec3::new(0.5, 50.0, 0.5), Look::default()),
                GameMode::Survival,
            ))
            .id()
    };
    let (ada, bo) = (spawn(&mut app, 3), spawn(&mut app, 4));
    // No name: `greet` fails for Ada.
    assert!(!run_line(app.world_mut(), Source::Player(ada), "greet").ok);
    let again = run_line(app.world_mut(), Source::Player(ada), "greet Cy");
    assert!(again.text.contains("off until"), "{}", again.text);
    assert!(run_line(app.world_mut(), Source::Player(bo), "greet Cy").ok);
    assert!(console(&mut app, "greet Cy").ok);
}

#[test]
fn whatever_a_command_returns_reads_as_lua_says_it() {
    let mut app = app();
    assert_eq!(console(&mut app, "count").text, "5");
    assert_eq!(console(&mut app, "yes").text, "");
}

#[test]
fn players_need_to_be_operators_unless_the_command_says() {
    let mut app = app();
    let ada = app
        .world_mut()
        .spawn((
            PlayerId([3; 32]),
            player(DVec3::new(0.5, 50.0, 0.5), Look::default()),
            GameMode::Survival,
        ))
        .id();
    let reply = run_line(app.world_mut(), Source::Player(ada), "greet Bo");
    assert!(reply.ok, "{}", reply.text);
    assert_eq!(reply.text, "hello Bo from a player");
    let reply = run_line(app.world_mut(), Source::Player(ada), "refuse");
    assert!(!reply.ok);
    assert!(reply.text.contains("not allowed"), "{}", reply.text);
}

#[test]
fn commands_are_registered_as_scripts_load_and_not_on_a_client() {
    let sources = ScriptSources::from_mods(&order(mods(), &mut Vec::new()));
    let client = ScriptRuntime::new(Side::Client, sources, ScriptSettings::untimed());
    assert!(client.commands().is_empty());
    assert!(
        client.load_errors().is_empty(),
        "{:?}",
        client.load_errors()
    );
}
