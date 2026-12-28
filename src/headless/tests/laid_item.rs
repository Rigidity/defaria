//! Items put down through the whole game: with Shift and right click, seen
//! and named by the client, kept in the save, and taken up as they were.

use bevy::prelude::*;
use defaria_client::{
    dynamic_light::ReplicaHandLight, looked_at::LookedAtPanel, replication::Replica,
};
use defaria_core::{
    content::fixture,
    inventory::{Inventory, ItemStack},
    player::{LocalPlayer, Player},
    replication::Kind,
    save::{DataFolder, WorldFolder},
    testing::temp_folder,
};
use defaria_server::{block_entity::BlockEntities, laid_item::LaidItem};

use crate::headless::{Script, finish_saving, run_more, server, settle, test_game};

/// Where things are put down, on the platform.
const SPOT: IVec3 = IVec3::new(41, 101, 41);

/// Over a clear platform, looking down at [`SPOT`]'s ground.
const OVER: &str = "camera 41.5 102.56 41.5 0 -89\nwait 2\n";

const SCENE: &str = "fill 36 100 36 46 100 46 stone\nfill 36 101 36 46 110 46 air\nwait 2\n\
    hold MouseLeft 1  # lock the cursor\nwait 1\nhold KeyC 1\nwait 30\n";

const LAY: &str = "press ShiftLeft\nwait 2\nhold MouseRight 1\nwait 2\nrelease ShiftLeft\nwait 5\n";

fn lying(app: &mut App) -> Option<ItemStack> {
    let world = server(app);
    let entity = world.resource::<BlockEntities>().get(SPOT)?;
    world.get::<LaidItem>(entity)?.stack.clone()
}

/// Whether the player carries `stack`, as the client has it too.
fn carries(app: &mut App, stack: &ItemStack) -> bool {
    let world = server(app);
    let mut players = world.query_filtered::<&Inventory, With<Player>>();
    let has = |inventory: &Inventory| inventory.entries().contains(stack);
    let theirs = has(players.single(world).unwrap());
    let mut players = (app.world_mut()).query_filtered::<&Inventory, With<LocalPlayer>>();
    assert_eq!(has(players.single(app.world()).unwrap()), theirs);
    theirs
}

/// What the client draws lying there: which item, and where.
fn drawn(app: &mut App) -> Vec<(Kind, IVec3)> {
    let mut replicas = app.world_mut().query::<(&Replica, &Transform)>();
    let replicas = replicas.iter(app.world());
    replicas
        .filter(|(replica, _)| replica.kind.is_still())
        .map(|(replica, at)| (replica.kind, at.translation.floor().as_ivec3()))
        .collect()
}

fn named(app: &mut App) -> Option<String> {
    let mut panels = app.world_mut().query::<&LookedAtPanel>();
    let panel = panels.single(app.world()).unwrap();
    panel.shows.as_ref().map(|shows| shows.name.clone())
}

/// A worn chainsaw put down is drawn there and named, is still there once
/// the world's been saved and played again, and comes back as worn.
#[test]
fn a_tool_put_down_is_there_after_a_save() {
    let folder = temp_folder("laid-item");
    let data = temp_folder("laid-item-data");
    let game = |script: &str| {
        let mut app = test_game(Script::parse(OVER).unwrap());
        app.insert_resource(WorldFolder(folder.clone()))
            .insert_resource(DataFolder(data.clone()));
        settle(&mut app);
        run_more(&mut app, script);
        app
    };
    let mut app = game(SCENE);
    run_more(
        &mut app,
        "give chainsaw 1\nhotbar 1 chainsaw\nhold Digit1 1\nwait 1\nwear 5\nwait 3",
    );
    run_more(&mut app, LAY);
    let saw = lying(&mut app).expect("it's lying there");
    assert_eq!(saw.count, 1);
    assert!(saw.data.wear > 0, "{saw:?}");
    assert!(!carries(&mut app, &saw), "it's there, not here");
    assert_eq!(drawn(&mut app), [(Kind::Laid(saw.item), SPOT)]);
    let name = fixture().item_name(saw.item).unwrap().to_owned();
    assert_eq!(named(&mut app), Some(name.clone()));
    run_more(&mut app, "command save\nwait 2");
    finish_saving(&mut app);
    drop(app);

    let mut app = game(OVER);
    run_more(&mut app, "wait 5");
    assert_eq!(lying(&mut app), Some(saw.clone()));
    assert_eq!(drawn(&mut app), [(Kind::Laid(saw.item), SPOT)]);
    assert_eq!(named(&mut app), Some(name));
    run_more(
        &mut app,
        "hold MouseLeft 1\nwait 2\nhold MouseLeft 60\nwait 5",
    );
    assert_eq!(lying(&mut app), None);
    assert_eq!(drawn(&mut app), []);
    assert!(carries(&mut app, &saw), "as worn as it was");
}

/// A lamp put down lights the ground around it on the client, and stops
/// once it's taken up; with Shift, a bucket is put down where there's no
/// water, still full.
#[test]
fn a_lamp_lights_where_it_lies_and_a_bucket_stays_full() {
    let mut app = test_game(Script::parse(OVER).unwrap());
    settle(&mut app);
    run_more(&mut app, SCENE);
    run_more(
        &mut app,
        "give hand_lamp 1\nhotbar 1 hand_lamp\nhold Digit1 1\nwait 3",
    );
    let lights = |app: &mut App| {
        let mut lights = app
            .world_mut()
            .query_filtered::<(), With<ReplicaHandLight>>();
        lights.iter(app.world()).count()
    };
    assert_eq!(lights(&mut app), 0);
    run_more(&mut app, LAY);
    let lamp = lying(&mut app).expect("it's lying there");
    assert_eq!(
        lamp.item,
        fixture().default_item("fixture:hand_lamp").unwrap()
    );
    assert_eq!(lights(&mut app), 1);
    run_more(&mut app, "hold MouseLeft 60\nwait 5");
    assert_eq!((lying(&mut app), lights(&mut app)), (None, 0));

    run_more(
        &mut app,
        "give bucket 1 water 1\nhotbar 2 bucket\nhold Digit2 1\nwait 3",
    );
    run_more(&mut app, LAY);
    let bucket = lying(&mut app).expect("it's lying there");
    assert_eq!(
        bucket.item,
        fixture().default_item("fixture:bucket").unwrap()
    );
    assert!(bucket.data.fluid.is_some(), "still full: {bucket:?}");
    // With the lamp beside it, each is called what it is.
    let beside = |x: f32| format!("camera {x} 102.56 41.5 0 -89\nwait 3\n");
    run_more(&mut app, &format!("{}hold Digit1 1\nwait 3", beside(42.5)));
    run_more(&mut app, LAY);
    let name = |item| Some(fixture().item_name(item).unwrap().to_owned());
    assert_eq!(named(&mut app), name(lamp.item));
    run_more(&mut app, &beside(41.5));
    assert_eq!(named(&mut app), name(bucket.item));
    run_more(&mut app, "hold MouseLeft 60\nwait 5");
    assert!(carries(&mut app, &bucket));
}
