//! Gravestones through the whole game: a survival player who dies leaves
//! what they carried in one where they died, and, respawned, walks back
//! and takes it all with a right click, which empties it away.

use bevy::prelude::*;
use defaria_client::{death::RespawnButton, map::markers::InWorld};
use defaria_core::{
    content::Content,
    inventory::Inventory,
    player::Player,
    world::{Chunk, ChunkCoord, ChunkMap},
};
use defaria_server::{block_entity::BlockEntities, grave::GraveItems, stats::Dead};

use crate::headless::{Script, run_more, server, settle, test_game};

/// The voxel the grave goes in: on the platform, under the player.
const GRAVE: IVec3 = IVec3::new(41, 101, 41);

fn carried(app: &mut App) -> (u32, u32, bool) {
    let world = server(app);
    let content = world.resource::<Content>().clone();
    let mut players = world.query_filtered::<(&Inventory, Has<Dead>), With<Player>>();
    let (inventory, dead) = players.single(world).unwrap();
    (
        inventory.count(content.default_item("fixture:stone").unwrap()),
        inventory.count(content.default_item("fixture:bucket").unwrap()),
        dead,
    )
}

fn block_at(app: &mut App, pos: IVec3) -> String {
    let world = server(app);
    let content = world.resource::<Content>();
    let (coord, local) = ChunkCoord::split(pos);
    let chunk = world.resource::<ChunkMap>().get(coord).unwrap();
    let state = world
        .get::<Chunk>(chunk)
        .unwrap()
        .voxels()
        .get(Chunk::index_of(local));
    content.block_of(state).id.clone()
}

fn grave_holds(app: &mut App) -> Option<usize> {
    let world = server(app);
    let entity = world.resource::<BlockEntities>().get(GRAVE)?;
    Some(world.get::<GraveItems>(entity)?.carried.entries().len())
}

#[test]
fn dying_leaves_a_grave_to_take_back() {
    let mut app = test_game(Script::parse("camera 41.5 102.56 41.5 0 -89\nwait 2").unwrap());
    settle(&mut app);
    run_more(
        &mut app,
        "fill 36 100 36 46 100 46 stone\nfill 36 101 36 46 110 46 air\nwait 2\n\
         hold MouseLeft 1  # lock the cursor\nwait 1\nhold KeyC 1\nwait 30\n\
         give stone 10\ngive bucket 1 water 1\nwait 2",
    );
    let before = carried(&mut app);
    assert!(before.0 >= 10 && before.1 == 1, "{before:?}");
    run_more(&mut app, "health 0\nwait 5");
    assert_eq!(carried(&mut app), (0, 0, true), "all of it left behind");
    assert_eq!(block_at(&mut app, GRAVE), "fixture:gravestone");
    assert!(grave_holds(&mut app).is_some_and(|stacks| stacks >= 2));
    let marked = |app: &mut App| {
        let mut markers = app.world_mut().query::<(&Name, &InWorld)>();
        let markers = markers.iter(app.world());
        markers
            .map(|(name, marker)| (name.to_string(), marker.at))
            .collect::<Vec<_>>()
    };
    let over = GRAVE.as_vec3() + Vec3::new(0.5, 1.0, 0.5);
    assert_eq!(
        marked(&mut app),
        [("Gravestone".to_string(), over.as_dvec3())]
    );

    // Respawn, far off at the start, then back to stand on the grave,
    // looking down at it, and take it all.
    let at = {
        let mut buttons = app
            .world_mut()
            .query_filtered::<&UiGlobalTransform, With<RespawnButton>>();
        buttons.single(app.world()).unwrap().translation
    };
    run_more(
        &mut app,
        &format!(
            "cursor {} {}\nwait 1\nhold MouseLeft 1\nwait 60",
            at.x, at.y
        ),
    );
    assert!(!carried(&mut app).2, "respawned");
    // Its marker is the planet's it's on, and there again on coming back.
    for (planet, markers) in [("fixture:masses", 0), ("fixture:home", 1)] {
        run_more(&mut app, &format!("command planet {planet}\nwait 10"));
        settle(&mut app);
        assert_eq!(marked(&mut app).len(), markers, "on {planet}");
    }
    run_more(
        &mut app,
        "camera 41.5 103.56 41.5 0 -89\nwait 60\nhold MouseRight 1\nwait 10",
    );
    assert_eq!(carried(&mut app), before, "taken back");
    assert_eq!(block_at(&mut app, GRAVE), "air", "emptied: gone");
    assert_eq!(marked(&mut app), [], "and so is its marker");
}
