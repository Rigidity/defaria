//! The prospecting trial plays the live mod, including its natural deposits.
use super::*;
use defaria_client::chat::ChatLog;

fn readings(app: &App) -> Vec<&str> {
    app.world()
        .resource::<ChatLog>()
        .lines
        .iter()
        .map(|(line, _)| line.text.as_str())
        .filter(|text| text.starts_with("Fork"))
        .collect()
}

#[test]
fn fork_samples_both_sides_of_chunk_and_depth_boundaries() {
    let mut app = test_game(
        Script::parse(
            "mods trial-mods
camera 0.5 162.56 0.5 0 -89
settle
fill 0 160 0 0 160 0 stone
fill -5 150 -5 -5 150 -5 stone[ore=veyrite]
fill 3 149 0 3 149 0 stone[ore=luma]
fill 0 139 1 0 139 1 stone[ore=brindle]
fill 0 138 0 0 138 0 stone[ore=volcanite]
hotbar 1 prospect:fork
wait 6
hold MouseLeft 1
wait 4
hold MouseRight 1
wait 8",
        )
        .unwrap(),
    );
    run_more(&mut app, "");
    assert_eq!(
        readings(&app),
        ["Fork  |  0-10 down: Veyrite faint  |  11-21 down: Brindle strong, Luma steady"]
    );
    run_more(
        &mut app,
        "fill -5 139 -5 5 159 5 air\nwait 5\nhold MouseRight 1\nwait 8",
    );
    assert_eq!(
        readings(&app).last().copied(),
        Some("Fork  |  0-10 down: no signal  |  11-21 down: no signal")
    );
    // More than world.find returns. Don't rank a truncated sample.
    run_more(
        &mut app,
        "fill -2 155 -2 2 157 2 stone[ore=luma]\nwait 5\nhold MouseRight 1\nwait 8",
    );
    assert!(readings(&app).last().unwrap().contains("dense ore"));
    run_more(
        &mut app,
        "camera 0.5 162.56 0.5 0 80\nwait 5\nhold MouseRight 1\nwait 8",
    );
    assert!(
        app.world()
            .resource::<ChatLog>()
            .lines
            .iter()
            .any(|(line, _)| line.text == "Aim the fork at the ground.")
    );
}

#[test]
fn missing_lower_chunk_is_not_an_empty_sample() {
    let mut app = test_game(
        Script::parse(
            "mods trial-mods
camera -159.5 162.56 -159.5 0 -89
settle
fill -160 160 -160 -160 160 -160 stone
hotbar 1 prospect:fork
wait 6
hold MouseLeft 1
wait 4",
        )
        .unwrap(),
    );
    run_more(&mut app, "");
    // Keep just one diagonal chunk out of the server's lookup during use.
    // A real loading race would sometimes finish before the click arrived.
    let world = crate::headless::server(&mut app);
    world
        .resource_mut::<defaria_core::streaming::StreamingSettings>()
        .spawns_per_frame = 0;
    let (corner, _) = ChunkCoord::split(IVec3::new(-165, 139, -165));
    world.resource_mut::<ChunkMap>().remove(corner).unwrap();
    run_more(&mut app, "hold MouseRight 1\nwait 8");
    let lines = readings(&app);
    assert_eq!(lines.len(), 1);
    assert!(
        lines[0].contains("0-10 down: no signal  |  11-21 down: incomplete"),
        "{lines:?}"
    );
}

#[test]
fn meadow_walk_crafts_the_fork_and_mines_the_indicated_ore() {
    use defaria_core::{content::Content, inventory::Inventory};

    let text = include_str!("../../../scenarios/prospect.txt");
    let mut app = test_game(Script::parse(text).unwrap());
    run_more(&mut app, "");
    let lines = readings(&app);
    assert_eq!(lines.len(), 3);
    for (line, strength) in lines.iter().zip(["faint", "steady", "strong"]) {
        assert!(
            line.starts_with(&format!("Fork  |  0-10 down: Luma {strength}")),
            "{line}"
        );
    }

    let content = app.world().resource::<Content>();
    let fork = content.default_item("prospect:fork").unwrap();
    let ore = content
        .item("defaria:stone")
        .unwrap()
        .state(&[("rock", "defaria:ivrel"), ("ore", "defaria:luma")])
        .unwrap();
    let mut players = app
        .world_mut()
        .query_filtered::<&Inventory, With<LocalPlayer>>();
    let inventory = players.single(app.world()).unwrap();
    assert_eq!(inventory.count(fork), 1);
    assert_eq!(inventory.count(ore), 1, "{inventory:?}");
}

#[test]
fn mining_the_last_block_clears_its_signal() {
    let mut app = test_game(
        Script::parse(
            "mods trial-mods
camera 8.5 162.56 8.5 0 -89
settle
fill 8 160 8 8 160 8 stone
fill 9 160 8 9 160 8 stone[ore=luma]
give pickaxe 1
give prospect:fork 1
hotbar 1 pickaxe
hotbar 2 prospect:fork
wait 5
hold MouseLeft 1
wait 2
hold KeyC 1
wait 10
hold MouseRight 1
wait 8
camera 9.5 162.56 8.5 0 -89
hold Digit1 1
wait 5
hold MouseLeft 240
wait 8
camera 8.5 162.56 8.5 0 -89
hold Digit2 1
wait 5
hold MouseRight 1
wait 8",
        )
        .unwrap(),
    );
    run_more(&mut app, "");
    assert_eq!(
        readings(&app),
        [
            "Fork  |  0-10 down: Luma strong  |  11-21 down: no signal",
            "Fork  |  0-10 down: no signal  |  11-21 down: no signal",
        ]
    );
}

#[test]
fn fork_rechecks_reach_when_a_delayed_use_arrives() {
    use defaria_core::{
        content::{Content, Direction},
        game_mode::GameMode,
        identity::PlayerId,
    };
    use defaria_server::script::{ItemUsed, api::PlayerView};

    let mut app = test_game(
        Script::parse(
            "mods trial-mods
camera 8.5 162.56 8.5 0 -89
settle
fill 20 160 8 20 160 8 stone
hotbar 1 prospect:fork
wait 6",
        )
        .unwrap(),
    );
    run_more(&mut app, "");
    let world = crate::headless::server(&mut app);
    let (player, &id) = world
        .query_filtered::<(Entity, &PlayerId), With<Player>>()
        .single(world)
        .unwrap();
    let item = world
        .resource::<Content>()
        .default_item("prospect:fork")
        .unwrap();
    world.write_message(ItemUsed {
        player,
        item,
        copy: None,
        view: PlayerView {
            id: Some(id),
            pos: Vec3::new(20.5, 162.56, 8.5),
            look: Vec3::NEG_Y,
            mode: GameMode::Creative,
            sneaking: false,
            target: Some((IVec3::new(20, 160, 8), Some(Direction::Up))),
        },
    });
    run_more(&mut app, "wait 12");
    assert!(readings(&app).is_empty());
    assert!(
        app.world()
            .resource::<ChatLog>()
            .lines
            .iter()
            .any(|(line, _)| line.text == "Move closer to sample that spot.")
    );
}

#[test]
fn mixed_ores_can_span_two_chat_lines() {
    let mut text = String::from(
        "mods trial-mods\ncamera 8.5 162.56 8.5 0 -89\nsettle\nfill 8 160 8 8 160 8 stone\n",
    );
    for (index, ore) in [
        "aurex",
        "brindle",
        "cindral",
        "luma",
        "prism_salt",
        "silven",
        "veyrite",
        "volcanite",
    ]
    .iter()
    .enumerate()
    {
        for y in [159 - index, 148 - index] {
            text.push_str(&format!("fill 8 {y} 8 8 {y} 8 stone[ore={ore}]\n"));
        }
    }
    text.push_str(
        "hotbar 1 prospect:fork\nwait 6\nhold MouseLeft 1\nwait 4\nhold MouseRight 1\nwait 8",
    );
    let mut app = test_game(Script::parse(&text).unwrap());
    run_more(&mut app, "");
    let lines = readings(&app);
    assert_eq!(lines.len(), 2);
    for line in lines {
        assert_eq!(line.matches("strong").count(), 8, "{line}");
    }
}
