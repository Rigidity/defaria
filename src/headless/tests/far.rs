//! Distant land through the whole game: once the world around the
//! player has settled, the client has the distant land the server sends,
//! every level of it, drawn, and where the loaded chunks are drawn it's
//! hidden under them; flying far, it follows.

use bevy::platform::collections::HashSet;
use bevy::prelude::*;
use defaria_client::far::{FarPieces, FarTiles};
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
    crate::headless::settle(&mut app);
    let settings = app.world().resource::<StreamingSettings>().clone();
    assert!(settings.far > 0);
    let have = tiles(&app);
    for level in 1..=settings.far {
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
