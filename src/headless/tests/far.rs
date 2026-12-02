//! Distant land through the whole game: once the world around the
//! player has settled, the client has the distant land the server sends,
//! every level of it, drawn, and where the loaded chunks are drawn it's
//! hidden under them; flying far, it follows.

use bevy::platform::collections::HashSet;
use bevy::prelude::*;
use defaria_client::{
    far::{FarLevels, FarOverride, FarPieces, FarTiles},
    settings::PlayerSettings,
};
use defaria_core::{
    far::{self, Tile},
    streaming::StreamingSettings,
};

/// The tiles the client has.
fn tiles(app: &App) -> HashSet<Tile> {
    app.world()
        .resource::<FarTiles>()
        .0
        .keys()
        .copied()
        .collect()
}

#[test]
fn distant_land_comes_with_the_world_and_follows_the_player() {
    let mut app = crate::headless::test_game(crate::headless::Script::parse("settle\n").unwrap());
    app.insert_resource(FarOverride(3));
    crate::headless::settle(&mut app);
    let settings = app.world().resource::<StreamingSettings>().clone();
    assert_eq!(app.world().resource::<FarLevels>().0, 3);
    let have = tiles(&app);
    for level in 1..=3 {
        assert!(
            have.iter().any(|tile| tile.level == level),
            "no level {level}"
        );
    }
    // Settled means meshed, and none of it beyond its level's reach.
    let world = app.world();
    for (&tile, &entity) in &world.resource::<FarTiles>().0 {
        assert!(
            world.get::<FarPieces>(entity).is_some(),
            "{tile:?} not meshed"
        );
        let size = 1 << tile.level;
        let column = tile.coord.xz();
        let center = IVec2::new(4, 5); // the start's chunk column
        let nearest = center.clamp(column * size, column * size + size - 1) - center;
        assert!(nearest.length_squared() <= far::radius(settings.surface, tile.level).pow(2) + 2);
    }
    // Far east: the distant land there, and none of what was here.
    crate::headless::run_more(&mut app, "camera 6000 120 0 0 0\nsettle\n");
    let moved = tiles(&app);
    assert!(!moved.is_empty());
    assert!(moved.is_disjoint(&have), "kept tiles from where it was");
}

/// Distant land is off unless the player turns it on, and turning it on
/// and off while playing brings it and takes it all away; fewer levels
/// take the coarser ones away. In single player every level can be had.
#[test]
fn distant_land_is_off_by_default_and_follows_the_setting() {
    let mut app = crate::headless::test_game(crate::headless::Script::parse("settle\n").unwrap());
    crate::headless::settle(&mut app);
    let far_entities = |app: &mut App| {
        let mut query = app.world_mut().query::<&defaria_client::far::FarTile>();
        query.iter(app.world()).count()
    };
    assert!(tiles(&app).is_empty());
    assert_eq!(far_entities(&mut app), 0);
    assert_eq!(app.world().resource::<FarLevels>().0, 0);
    // On, one level: it comes.
    let set = |app: &mut App, levels: u8| {
        let mut settings = app.world_mut().resource_mut::<PlayerSettings>();
        settings.0.distant_land = levels;
    };
    // The most: the player's own server makes them all.
    set(&mut app, defaria_core::far::MAX_LEVELS);
    crate::headless::run_more(&mut app, "wait 5\n");
    assert_eq!(
        app.world().resource::<FarLevels>().0,
        defaria_core::far::MAX_LEVELS
    );
    set(&mut app, 1);
    crate::headless::run_more(&mut app, "wait 5\nsettle\n");
    assert_eq!(app.world().resource::<FarLevels>().0, 1);
    let have = tiles(&app);
    assert!(!have.is_empty());
    assert!(have.iter().all(|tile| tile.level == 1));
    // Off: it all goes.
    set(&mut app, 0);
    crate::headless::run_more(&mut app, "wait 5\nsettle\n");
    assert_eq!(app.world().resource::<FarLevels>().0, 0);
    assert!(tiles(&app).is_empty());
    assert_eq!(far_entities(&mut app), 0);
}
