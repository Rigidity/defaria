//! The map through the whole game: made of the land near the player as it
//! changes, kept by planet in the world's folder, and shown by the
//! minimap while its setting's on.

use bevy::{math::DVec2, prelude::*};
use defaria_client::{
    fly_camera::EyeView,
    map::{
        WORLD_MAPS,
        draw::{HeldAtEdge, MapView, OnMap},
        markers::InWorld,
        minimap::{Minimap, MinimapRing},
        screen::{MapCanvas, MapPointerText, MapScreen},
        store::WorldMap,
        tile::{TILE_SIZE, Top},
        waypoint_editor::WaypointEditor,
        waypoints::{Waypoint, Waypoints},
    },
    quest_screen::QuestHud,
    readouts::HudCorner,
    session::GameState,
    settings::PlayerSettings,
};
use defaria_core::{
    physics::Body,
    player::LocalPlayer,
    save::{DataFolder, WorldFolder, planet_folder_name},
    testing::temp_folder,
};

use super::{
    menus::{click, count},
    refused::exit,
};
use crate::headless::{Script, run_more, settle, test_game};

const HOME: &str = "fixture:home";
const MASSES: &str = "fixture:masses";

/// Frames enough for every column near the player to be worked out.
const EXPLORED: &str = "wait 120";

/// The top of the land at `x`, `z`, as the map has it.
fn top(app: &App, x: i32, z: i32) -> Option<Top> {
    let column = IVec2::new(x, z);
    let size = IVec2::splat(TILE_SIZE);
    let map = app.world().resource::<WorldMap>();
    let (tile, _) = map.get(column.div_euclid(size))?;
    let place = column.rem_euclid(size);
    tile.top(place.x, place.y)
}

/// Puts `top` on the map at `x`, `z`.
fn mark(app: &mut App, (x, z): (i32, i32), top: Top) {
    let column = IVec2::new(x, z);
    let size = IVec2::splat(TILE_SIZE);
    let place = column.rem_euclid(size);
    let mut map = app.world_mut().resource_mut::<WorldMap>();
    let changed = map.change(column.div_euclid(size), |tile| {
        tile.set(place.x, place.y, top)
    });
    assert_eq!(changed, Some(true));
}

/// The top at `x`, `z` once its tile has been read, if there is one.
fn kept(app: &mut App, (x, z): (i32, i32)) -> Option<Top> {
    let tile = IVec2::new(x, z).div_euclid(IVec2::splat(TILE_SIZE));
    let started = std::time::Instant::now();
    loop {
        let mut map = app.world_mut().resource_mut::<WorldMap>();
        map.want(tile);
        if !map.is_coming(tile) {
            return top(app, x, z);
        }
        assert!(started.elapsed().as_secs() < 30, "it never came");
        app.update();
    }
}

fn go_to(app: &mut App, planet: &str) {
    run_more(app, &format!("command planet {planet}\nwait 10"));
    settle(app);
    run_more(app, EXPLORED);
}

/// The minimap, the readouts and the tracked quest are one column, down the
/// right of the HUD in that order, so none is ever over another.
#[test]
fn the_huds_corner_stacks_what_it_shows() {
    let mut app = test_game(Script::parse("wait 1").unwrap());
    settle(&mut app);
    run_more(&mut app, "wait 5");
    let world = app.world_mut();
    let mut corners = world.query_filtered::<&Children, With<HudCorner>>();
    let lines = corners.single(world).unwrap().to_vec();
    let mut nodes = world.query::<(&ComputedNode, &bevy::ui::UiGlobalTransform)>();
    let shown: Vec<(Entity, Rect)> = (lines.iter())
        .filter_map(|&line| {
            let (node, at) = nodes.get(world, line).unwrap();
            (node.size.y > 0.0).then(|| (line, Rect::from_center_size(at.translation, node.size)))
        })
        .collect();
    let (first, _) = shown[0];
    let (last, _) = shown[shown.len() - 1];
    assert!(world.get::<MinimapRing>(first).is_some());
    assert!(world.get::<QuestHud>(last).is_some());
    assert!(shown.len() >= 4, "the coordinates and direction between");
    let right = shown[0].1.max.x;
    assert!(right > 1280.0 - 32.0, "at the right: {right}");
    for pair in shown.windows(2) {
        assert!(pair[0].1.max.y <= pair[1].1.min.y, "{pair:?}");
        assert_eq!(pair[1].1.max.x, right, "{pair:?}");
    }
}

/// The game stopping while in a world saves the map too, whatever part of
/// the frame it's told to in.
#[test]
fn the_map_is_saved_as_the_game_stops() {
    let folder = temp_folder("map-stops").join("world");
    let mut app = test_game(Script::parse("settle\nwait 60").unwrap());
    app.insert_resource(WorldFolder(folder.clone()));
    let started = std::time::Instant::now();
    while app.should_exit().is_none() {
        assert!(started.elapsed().as_secs() < 60, "it never stopped");
        app.update();
    }
    let maps = folder.join(WORLD_MAPS).join(planet_folder_name(HOME));
    let tiles = std::fs::read_dir(&maps).map_or(0, |files| files.count());
    assert!(tiles > 0, "nothing in {}", maps.display());
}

/// The map follows what's built and dug, is each planet's own, and is on
/// disk once the world's left, to come back with it.
#[test]
fn the_map_is_the_land_near_the_player_kept_by_planet() {
    let folder = temp_folder("map-e2e").join("world");
    let play = || {
        let mut app = test_game(Script::parse("wait 1").unwrap());
        app.insert_resource(WorldFolder(folder.clone()))
            .insert_resource(DataFolder(folder.with_extension("data")));
        settle(&mut app);
        run_more(&mut app, EXPLORED);
        app
    };
    let mut app = play();
    let mut body = app.world_mut().query_filtered::<&Body, With<LocalPlayer>>();
    let feet = body.single(app.world()).unwrap().position;
    let (x, z) = (feet.x.floor() as i32 + 5, feet.z.floor() as i32);
    let land = top(&app, x, z).expect("the land by the player is on the map");
    let y = i32::from(land.height) + 6;
    assert_eq!(top(&app, x + 2000, z), None, "never been there");

    // A roof is what's seen from above, until it goes.
    let fill = |app: &mut App, block: &str| {
        let (x1, z1) = (x + 1, z + 1);
        run_more(
            app,
            &format!("fill {x} {y} {z} {x1} {y} {z1} {block}\nwait 30"),
        );
    };
    fill(&mut app, "stone_bricks");
    let roof = top(&app, x, z).unwrap();
    assert_eq!(i32::from(roof.height), y);
    assert_ne!(roof.color, land.color);
    fill(&mut app, "air");
    assert_eq!(top(&app, x, z), Some(land));
    fill(&mut app, "stone_bricks");

    // Somewhere far off, which nothing but the map's own files brings
    // back: the land by the player is explored again anyway.
    let far = (x + 5000, z);
    let been = Top {
        color: [1, 2, 3],
        height: 77,
    };
    mark(&mut app, far, been);

    // Another planet has a map of its own, and this one's is as it was.
    go_to(&mut app, MASSES);
    assert_ne!(top(&app, x, z), Some(roof));
    assert_eq!(kept(&mut app, far), None);
    go_to(&mut app, HOME);
    assert_eq!(top(&app, x, z), Some(roof));
    assert_eq!(kept(&mut app, far), Some(been));

    // Leaving saves both, and the map comes back with the world.
    app.world_mut()
        .resource_mut::<NextState<GameState>>()
        .set(GameState::Menu);
    for _ in 0..3 {
        app.update();
    }
    assert_eq!(top(&app, x, z), None, "no world, no map");
    drop(app);
    for planet in [HOME, MASSES] {
        let maps = folder.join(WORLD_MAPS).join(planet_folder_name(planet));
        let tiles = std::fs::read_dir(&maps).unwrap().count();
        assert!(tiles > 0, "{planet}");
    }
    let mut app = play();
    assert_eq!(top(&app, x, z), Some(roof));
    assert_eq!(kept(&mut app, far), Some(been));
}

/// The minimap is around the player, and there only while its setting's
/// on.
#[test]
fn the_minimap_follows_the_player_and_its_setting() {
    let mut app = test_game(Script::parse("wait 1").unwrap());
    settle(&mut app);
    let minimap = |app: &mut App| {
        let mut minimaps = app.world_mut().query_filtered::<&MapView, With<Minimap>>();
        let center = minimaps.single(app.world()).unwrap().center;
        let mut rings = app.world_mut().query_filtered::<&Node, With<MinimapRing>>();
        let ring = rings.single(app.world()).unwrap();
        (ring.display != Display::None).then_some(center)
    };
    run_more(
        &mut app,
        "camera 1000000 90 -1000000 0 0\nwait 2\ncamera 1000111.999999 90 -1000012.5 0 0\nwait 5",
    );
    let center = minimap(&mut app).expect("on unless it's turned off");
    assert!(center.abs_diff_eq(DVec2::new(1_000_111.999_999, -1_000_012.5), 1e-8));
    (app.world_mut().resource_mut::<PlayerSettings>().0).show_minimap = false;
    run_more(&mut app, "wait 2");
    assert_eq!(minimap(&mut app), None);
}

/// M opens the map where the player is; it's dragged and zoomed about the
/// pointer, M closes it, and it opens again on the player at the zoom it
/// was left at.
#[test]
fn the_map_screen_is_dragged_and_zoomed() {
    let mut app = test_game(Script::parse("wait 1").unwrap());
    settle(&mut app);
    let view = |app: &mut App| {
        let mut views = app
            .world_mut()
            .query_filtered::<&MapView, With<MapCanvas>>();
        views.iter(app.world()).next().copied()
    };
    run_more(
        &mut app,
        "camera 40.5 90 -12.5 0 0\nhold MouseLeft 1\nwait 2",
    );
    assert_eq!(view(&mut app), None);
    run_more(&mut app, "hold KeyM 1\nwait 3\ncursor 500 300\nwait 2");
    let opened = view(&mut app).unwrap();
    assert!(opened.center.abs_diff_eq(DVec2::new(40.5, -12.5), 0.01));

    // From edge to edge of the window.
    let mut canvases = (app.world_mut()).query_filtered::<&ComputedNode, With<MapCanvas>>();
    let size = canvases.single(app.world()).unwrap().size;
    assert_eq!(size, Vec2::new(1280.0, 720.0));

    // It says where the pointer is, but for over its pods.
    let said = |app: &mut App| {
        let mut texts = (app.world_mut()).query_filtered::<&Text, With<MapPointerText>>();
        texts.single(app.world()).unwrap().0.clone()
    };
    assert!(said(&mut app).starts_with("X "), "{}", said(&mut app));
    let before = said(&mut app);
    run_more(&mut app, "cursor 1000 682\nwait 2");
    assert_eq!(said(&mut app), before);
    run_more(&mut app, "cursor 500 300\nwait 2");

    // The land goes with the pointer: the middle goes the other way.
    let zoom = f64::from(opened.zoom);
    run_more(
        &mut app,
        "press MouseLeft\nwait 2\ncursor 600 340\nwait 2\nrelease MouseLeft\nwait 2",
    );
    let dragged = view(&mut app).unwrap();
    let moved = (opened.center - dragged.center) * zoom;
    assert!(moved.abs_diff_eq(DVec2::new(100.0, 40.0), 0.01), "{moved}");

    // Zoomed out a step about the pointer, up and left of the middle.
    run_more(&mut app, "scroll -1\nwait 2");
    let zoomed = view(&mut app).unwrap();
    assert_eq!(zoomed.zoom * 2.0, dragged.zoom);
    assert!(zoomed.center.x > dragged.center.x);

    run_more(&mut app, "hold KeyM 1\nwait 3");
    assert_eq!(view(&mut app), None);
    run_more(&mut app, "hold KeyM 1\nwait 3");
    let again = view(&mut app).unwrap();
    assert_eq!(again.center, opened.center);
    assert_eq!(again.zoom, zoomed.zoom);

    // It's of this planet, so going to another closes it.
    go_to(&mut app, MASSES);
    assert_eq!(view(&mut app), None);
}

/// WASD and the arrows move the map while they're held, and not the player,
/// nor the map while a waypoint's named.
#[test]
fn the_keys_move_the_map_screen() {
    let mut app = test_game(Script::parse("wait 1").unwrap());
    settle(&mut app);
    let center = |app: &mut App| {
        let mut views = (app.world_mut()).query_filtered::<&MapView, With<MapCanvas>>();
        views.single(app.world()).unwrap().center
    };
    let feet = |app: &mut App| {
        let mut body = app.world_mut().query_filtered::<&Body, With<LocalPlayer>>();
        body.single(app.world()).unwrap().position
    };
    run_more(
        &mut app,
        "camera 40.5 90 -12.5 0 0\nhold MouseLeft 1\nwait 2\nhold KeyM 1\nwait 5",
    );
    let (opened, stood) = (center(&mut app), feet(&mut app));
    run_more(&mut app, "hold KeyD 30\nwait 2");
    let east = center(&mut app);
    assert!(east.x > opened.x + 50.0, "{opened} to {east}");
    assert_eq!(east.y, opened.y);
    run_more(&mut app, "hold ArrowLeft 30\nwait 2");
    assert!(center(&mut app).abs_diff_eq(opened, 0.1));
    assert_eq!(feet(&mut app), stood);

    // A place marked, and its name typed: the map stays, and so do the
    // letters.
    run_more(
        &mut app,
        "cursor 500 300\nwait 2\nhold MouseLeft 1\nwait 3\ntype wasd\n\
         hold KeyW 10\nhold ArrowLeft 10\nwait 2",
    );
    let before = center(&mut app);
    assert!(before.abs_diff_eq(opened, 0.1));
    run_more(&mut app, "hold Enter 1\nwait 3");
    let named = app.world().resource::<Waypoints>();
    assert_eq!(named.iter().next().unwrap().1.name, "wasdw");
    run_more(&mut app, "hold KeyW 10\nwait 2");
    assert!(center(&mut app).y < before.y);
}

/// Where the interface is two of the window's pixels to each of its own,
/// the land still goes with the pointer, and a waypoint in the world is
/// still over its place.
#[test]
fn the_map_goes_by_the_interfaces_pixels() {
    let mut app = test_game(Script::parse("wait 1").unwrap());
    settle(&mut app);
    let mut windows = app.world_mut().query::<&mut Window>();
    let mut window = windows.single_mut(app.world_mut()).unwrap();
    window.resolution.set_physical_resolution(2560, 1440);
    run_more(
        &mut app,
        "camera 1000040.5 90 -1000012.5 0 0\nhold MouseLeft 1\nwait 2\nhold KeyP 1\nwait 3\n\
         type Home\nwait 3\nhold Enter 1\nwait 3\ncamera 1000046.5 93 -999989.5 0 0\nwait 3",
    );
    assert_eq!(app.world().resource::<UiScale>().0, 2.0);
    let mut markers = app.world_mut().query::<(&InWorld, &UiTransform)>();
    let (marker, shown) = markers.single(app.world()).unwrap();
    let (at, shown) = (marker.at, shown.translation);
    use bevy::ecs::system::RunSystemOnce;
    let at = app
        .world_mut()
        .run_system_once(move |origin: defaria_client::origin::Origin| origin.local(at))
        .unwrap();
    let mut cameras =
        (app.world_mut()).query_filtered::<(&Camera, &GlobalTransform), With<EyeView>>();
    let (camera, eyes) = cameras.single(app.world()).unwrap();
    let place = camera.world_to_viewport(eyes, at).unwrap() / 2.0;
    let (Val::Px(x), Val::Px(y)) = (shown.x, shown.y) else {
        panic!("{shown:?}");
    };
    // To the nearest of the window's pixels.
    assert!(
        Vec2::new(x, y).abs_diff_eq(place, 0.26),
        "{x} {y}, not {place}"
    );
    assert!(
        place.distance(Vec2::ZERO) > 50.0,
        "it's away from the corner"
    );

    let center = |app: &mut App| {
        let mut views = (app.world_mut()).query_filtered::<&MapView, With<MapCanvas>>();
        let view = views.single(app.world()).unwrap();
        (view.center, f64::from(view.zoom))
    };
    run_more(&mut app, "hold KeyM 1\nwait 3\ncursor 500 300\nwait 2");
    let (opened, zoom) = center(&mut app);
    run_more(
        &mut app,
        "press MouseLeft\nwait 2\ncursor 600 340\nwait 2\nrelease MouseLeft\nwait 2",
    );
    let moved = (opened - center(&mut app).0) * zoom;
    assert!(moved.abs_diff_eq(DVec2::new(50.0, 20.0), 0.01), "{moved}");

    // A click marks the block that's under the pointer, a quarter of the
    // way across the window and three down it.
    run_more(
        &mut app,
        "cursor 640 1080\nwait 2\nhold MouseLeft 1\nwait 3\ntype Far\nwait 3\nhold Enter 1\nwait 3",
    );
    let (center, zoom) = center(&mut app);
    let under = (center + DVec2::new(-320.0, 180.0) / zoom).floor();
    let waypoints = app.world().resource::<Waypoints>();
    let (_, far) = waypoints.iter().last().unwrap();
    assert_eq!(far.name, "Far");
    assert_eq!(DVec2::new(far.at[0].into(), far.at[2].into()), under);
}

/// P marks where the player is; a click on the map marks the land there,
/// and one on a waypoint changes it. They're each planet's own, and come
/// back with the world.
#[test]
fn waypoints_are_marked_changed_and_kept_by_planet() {
    let folder = temp_folder("waypoints-e2e").join("world");
    let play = || {
        let mut app = test_game(Script::parse("wait 1").unwrap());
        app.insert_resource(WorldFolder(folder.clone()))
            .insert_resource(DataFolder(folder.with_extension("data")));
        settle(&mut app);
        run_more(&mut app, EXPLORED);
        app
    };
    let waypoints = |app: &App| -> Vec<Waypoint> {
        let waypoints = app.world().resource::<Waypoints>();
        waypoints
            .iter()
            .map(|(_, waypoint)| waypoint.clone())
            .collect()
    };
    let markers = |app: &mut App| {
        let mut markers = app.world_mut().query::<&InWorld>();
        markers.iter(app.world()).count()
    };
    let mut app = play();
    run_more(
        &mut app,
        "camera 40.5 90 -12.5 0 0\nhold MouseLeft 1\nwait 2\nhold KeyP 1\nwait 3\n\
         type Home\nwait 3\nhold Enter 1\nwait 3",
    );
    let marked = waypoints(&app);
    assert_eq!(marked.len(), 1, "{marked:?}");
    // The camera's the eyes; what's marked is at the feet.
    assert_eq!(
        (marked[0].name.as_str(), marked[0].at),
        ("Home", [40, 88, -13])
    );
    assert_eq!(markers(&mut app), 1);
    // It shows over its place, and not behind the player.
    let seen = |app: &mut App| {
        let mut markers = (app.world_mut()).query_filtered::<&InheritedVisibility, With<InWorld>>();
        markers.single(app.world()).unwrap().get()
    };
    run_more(&mut app, "camera 40.5 90 10.5 0 0\nwait 3");
    assert!(seen(&mut app), "it's straight ahead");
    run_more(&mut app, "camera 40.5 90 10.5 180 0\nwait 3");
    assert!(!seen(&mut app), "it's behind");
    run_more(&mut app, "camera 40.5 90 -12.5 0 0\nwait 3");
    settle(&mut app);
    run_more(&mut app, EXPLORED);

    // On the map, somewhere else, with no name typed.
    run_more(
        &mut app,
        "hold KeyM 1\nwait 3\ncursor 600 310\nwait 2\nhold MouseLeft 1\nwait 3\n\
         hold Enter 1\nwait 3",
    );
    let marked = waypoints(&app);
    assert_eq!(marked.len(), 2);
    assert_eq!(marked[1].name, "Waypoint 1");
    let [x, y, z] = marked[1].at;
    assert!(x < 40 && z < -13, "up and left of the player: {x} {z}");
    let land = top(&app, x, z).expect("the land there's explored");
    assert_eq!(y, i32::from(land.height) + 1);

    // The pointer's on it still: a click opens it, not a new one.
    run_more(
        &mut app,
        "hold MouseLeft 1\nwait 3\ntype !\nwait 3\nhold Enter 1\nwait 3",
    );
    let changed = waypoints(&app);
    assert_eq!(changed.len(), 2);
    assert_eq!(changed[1].name, "Waypoint 1!");
    assert_eq!(changed[1].at, marked[1].at);

    // The setting turns off all but the map screen's.
    let on_maps = |app: &mut App| {
        let mut held = app.world_mut().query::<(&OnMap, Has<HeldAtEdge>)>();
        let held = held.iter(app.world()).map(|(_, held)| held);
        let (minimap, screen): (Vec<_>, Vec<_>) = held.partition(|held| *held);
        // The player's arrow is on each map too.
        (minimap.len(), screen.len())
    };
    let (minimap, screen) = on_maps(&mut app);
    assert_eq!(minimap, 2);
    (app.world_mut().resource_mut::<PlayerSettings>().0).show_waypoints = false;
    run_more(&mut app, "wait 2");
    assert_eq!(markers(&mut app), 0);
    assert_eq!(on_maps(&mut app), (0, screen));
    (app.world_mut().resource_mut::<PlayerSettings>().0).show_waypoints = true;
    run_more(&mut app, "wait 2");
    assert_eq!(on_maps(&mut app), (minimap, screen));

    // Escape goes back from a waypoint to the map, changing nothing.
    let screens = |app: &mut App| (count::<MapScreen>(app), count::<WaypointEditor>(app));
    run_more(&mut app, "hold MouseLeft 1\nwait 3\ntype ?\nwait 3");
    assert_eq!(screens(&mut app), (1, 1));
    run_more(&mut app, "hold Escape 1\nwait 3");
    assert_eq!(screens(&mut app), (1, 0));
    assert_eq!(waypoints(&app), changed);
    run_more(&mut app, "hold Escape 1\nwait 3");
    assert_eq!(screens(&mut app), (0, 0));

    // One being made goes with the planet it's on.
    run_more(&mut app, "hold KeyP 1\nwait 3");
    assert_eq!(screens(&mut app), (0, 1));
    go_to(&mut app, MASSES);
    assert_eq!(screens(&mut app), (0, 0));
    assert_eq!(waypoints(&app), []);
    go_to(&mut app, HOME);
    assert_eq!(waypoints(&app), changed);
    // Leaving saves which planet the player's on.
    exit(app);
    assert_eq!(waypoints(&play()), changed);
}

/// The editor's buttons do as they say, and the name can still be typed
/// after clicking one.
#[test]
fn a_waypoint_is_changed_with_the_editors_buttons() {
    let mut app = test_game(Script::parse("wait 1").unwrap());
    settle(&mut app);
    let waypoints = |app: &App| -> Vec<Waypoint> {
        let waypoints = app.world().resource::<Waypoints>();
        (waypoints.iter().map(|(_, waypoint)| waypoint.clone())).collect()
    };
    run_more(
        &mut app,
        "camera 40.5 90 -12.5 0 0\nhold MouseLeft 1\nwait 2\nhold KeyP 1\nwait 3",
    );
    click(&mut app, "Cancel waypoint");
    assert_eq!(count::<WaypointEditor>(&mut app), 0);
    assert_eq!(waypoints(&app), []);

    run_more(&mut app, "hold KeyP 1\nwait 3");
    click(&mut app, "Waypoint colour 5");
    click(&mut app, "Waypoint shown");
    run_more(&mut app, "type Lake\nwait 3");
    click(&mut app, "Save waypoint");
    assert_eq!(count::<WaypointEditor>(&mut app), 0);
    let lake = Waypoint {
        name: "Lake".into(),
        at: [40, 88, -13],
        color: 4,
        shown: false,
    };
    assert_eq!(waypoints(&app), [lake]);
    let mut in_world = app.world_mut().query::<&InWorld>();
    assert_eq!(in_world.iter(app.world()).count(), 0, "it's hidden");

    // Hidden, it's on the map all the same, to change or remove.
    run_more(&mut app, "hold KeyM 1\nwait 5");
    // The bar's over the map: clicking it marks nothing.
    click(&mut app, "Centre on me");
    assert_eq!(count::<WaypointEditor>(&mut app), 0);
    click(&mut app, "Lake");
    assert_eq!(count::<WaypointEditor>(&mut app), 1);
    click(&mut app, "Remove waypoint");
    assert_eq!(count::<WaypointEditor>(&mut app), 0);
    assert_eq!(waypoints(&app), []);
}
