//! What a player with a wrench in hand is shown of lines, and the cables
//! every player's told of.

use bevy::ecs::system::RunSystemOnce;

use super::*;
use crate::network::spans::PickedPole;
use crate::server::looked_at::tests::{
    app, app_in, iron_wire, look_at, look_at_height, reach_east, v,
};
use defaria_core::{
    cables::Cable,
    content::{BlockState, Direction, PortRole, block, fixture},
    hotbar::{ActiveSlot, Hotbar},
    net::ClientLink,
    testing::{insert_chunk, test_content, unload_chunk},
    world::Chunk,
};

/// Puts `item` in the player's hand, in creative.
fn hold(app: &mut App, item: &str) {
    let item = fixture().default_item(item).unwrap();
    let mut hotbar = Hotbar::default();
    hotbar.0[0] = Some(item);
    let mut players = (app.world_mut()).query_filtered::<Entity, With<Connection>>();
    let player = players.single(app.world()).unwrap();
    app.world_mut().entity_mut(player).insert((
        hotbar,
        ActiveSlot(0),
        Inventory::default(),
        GameMode::Creative,
    ));
}

/// What the client's last shown of lines after `frames`.
fn shown(app: &mut App, client: &mut ClientLink, frames: u32) -> Option<Option<LineView>> {
    let mut last = None;
    for _ in 0..frames {
        app.update();
        for message in client.receive() {
            if let ServerMessage::LineView(view) = message {
                last = Some(view);
            }
        }
    }
    last
}

/// A generator, a wire with an iron piece in it, a branch and two lots of
/// lamps.
fn line() -> Vec<(IVec3, BlockState)> {
    let mut voxels = vec![(v(2, 4, 4), block("creative_generator"))];
    voxels.extend((3..13).map(|x| (v(x, 4, 4), block("wire"))));
    voxels.push((v(6, 4, 4), iron_wire()));
    voxels.extend(
        [5, 3]
            .into_iter()
            .flat_map(|y| (8..13).map(move |x| v(x, y, 4)))
            .map(|at| (at, block("powered_lamp"))),
    );
    voxels
}

/// With a wrench in hand the line's shown, going from the generator to the
/// lamps, marked where it's full; with nothing in hand, it isn't.
#[test]
fn a_line_shows_which_way_it_goes_and_where_its_full() {
    let (mut app, mut client) = app(line());
    look_at(&mut app, &mut client, v(4, 4, 4));
    hold(&mut app, "fixture:stone");
    assert_eq!(shown(&mut app, &mut client, 40), None, "no wrench in hand");
    hold(&mut app, "fixture:wrench");
    let view = shown(&mut app, &mut client, 40).unwrap().unwrap();
    let [line] = &view.lines[..] else {
        panic!("{view:?}");
    };
    assert_eq!(fixture().networks[line.network].id, "fixture:electric");
    assert!(line.moving);
    assert_eq!(line.trouble, [v(6, 4, 4)]);
    // Every row of wires goes east, whichever way round it's listed.
    let goes = |run: &LineRun| (run.path.last().unwrap().x - run.path[0].x) * i32::from(run.way);
    assert!(line.runs.iter().all(|run| goes(run) > 0), "{line:?}");
    let port = |pos| *view.ports.iter().find(|port| port.pos == pos).unwrap();
    let generator = port(v(2, 4, 4));
    assert_eq!(
        (generator.role, generator.face),
        (PortRole::Produce, Direction::East)
    );
    assert_eq!(port(v(9, 5, 4)).role, PortRole::Consume);

    // Looking away, it lingers, then goes.
    look_at(&mut app, &mut client, v(4, 14, 4));
    assert_eq!(shown(&mut app, &mut client, 100), None, "still shown");
    assert_eq!(shown(&mut app, &mut client, 300), Some(None));
}

/// A line that's stopped, as part of it isn't loaded, doesn't move.
#[test]
fn a_stopped_line_stands_still() {
    let mut voxels = line();
    voxels.push((v(13, 4, 4), block("wire")));
    let (mut app, mut client) = app(voxels);
    hold(&mut app, "fixture:wrench");
    reach_east(&mut app, block("wire"));
    look_at(&mut app, &mut client, v(4, 4, 4));
    let moving = |app: &mut App, client: &mut ClientLink| {
        let view = shown(app, client, 40).unwrap().unwrap();
        only_line(&view, "fixture:electric").moving
    };
    assert!(moving(&mut app, &mut client));
    // Just stopped, so some of what moved is still counted.
    unload_chunk(&mut app, IVec3::X);
    crate::network::remembered::forget_unloaded(app.world_mut(), IVec3::X);
    assert!(!moving(&mut app, &mut client));
}

/// Of a row that goes far off and comes back, only what's near is shown.
#[test]
fn a_long_row_is_shown_where_its_near() {
    // East, north, and back west, 200 away.
    let mut path: Vec<IVec3> = (0..200).map(|x| v(x, 0, 0)).collect();
    path.extend((1..10).map(|z| v(199, 0, z)));
    path.extend((0..200).rev().map(|x| v(x, 0, 10)));
    let parts: Vec<(IVec3, IVec3)> = parts_near(&path, v(10, 0, 0))
        .map(|part| (part[0], *part.last().unwrap()))
        .collect();
    assert_eq!(
        parts,
        [(v(0, 0, 0), v(59, 0, 0)), (v(59, 0, 10), v(0, 0, 10))]
    );
    // A cable from near to far is.
    let cable = [v(40, 0, 0), v(64, 0, 0)];
    assert_eq!(parts_near(&cable, v(0, 0, 0)).count(), 1);
}

/// Players hear of a cable once it's strung and once it's gone.
#[test]
fn players_are_told_of_cables() {
    // One end is in land they have, the other isn't.
    let (a, b) = (v(11, 4, 4), v(18, 4, 4));
    let pole = block("power_pole");
    let (mut app, mut client) = app(vec![(a, pole)]);
    insert_chunk(&mut app, IVec3::X, Chunk::default());
    app.update();
    let put = move |app: &mut App, state: BlockState| {
        app.world_mut()
            .run_system_once(move |mut world: defaria_core::world::Voxels| {
                assert!(world.set(b, state));
            })
            .unwrap();
    };
    put(&mut app, pole);
    let told = |client: &mut ClientLink| -> Option<Vec<Cable>> {
        (client.receive().into_iter())
            .filter_map(|message| match message {
                ServerMessage::Cables { cables, .. } => Some(cables),
                _ => None,
            })
            .next_back()
    };
    let mut players = app.world_mut().query_filtered::<Entity, With<Connection>>();
    let player = players.single(app.world()).unwrap();
    (app.world_mut().entity_mut(player)).insert(PickedPole::default());
    for _ in 0..20 {
        app.update();
    }
    // Only of those in land they have.
    assert_eq!(told(&mut client).unwrap_or_default(), []);
    let mut players = app.world_mut().query::<&mut Connection>();
    (players.single_mut(app.world_mut()).unwrap())
        .sent
        .insert(IVec3::ZERO);
    for _ in 0..20 {
        app.update();
    }
    let cables = told(&mut client).unwrap();
    assert_eq!(cables.len(), 1);
    assert_eq!(cables[0].ends.map(|(pos, _)| pos), [a, b]);
    put(&mut app, BlockState::AIR);
    for _ in 0..20 {
        app.update();
    }
    assert_eq!(told(&mut client).unwrap(), []);
}

/// The one line in what's shown, of this kind of network.
fn only_line(view: &LineView, kind: &str) -> Line {
    let [line] = &view.lines[..] else {
        panic!("{view:?}");
    };
    assert_eq!(fixture().networks[line.network].id, kind);
    line.clone()
}

/// Every row that goes east or west goes east.
fn goes_east(line: &Line) -> bool {
    let goes = |run: &LineRun| (run.path.last().unwrap().x - run.path[0].x) * i32::from(run.way);
    !line.runs.is_empty() && line.runs.iter().all(|run| goes(run) > 0)
}

/// Tubes are shown from what gives to what takes, and where an item's
/// stuck in them.
#[test]
fn a_line_of_tubes_shows_which_way_it_goes_and_whats_stuck() {
    let gold = [("frame", "fixture:gold")];
    let gold = fixture().block_state("fixture:tube", &gold).unwrap();
    for taker in ["crate", "store"] {
        let taker_at = v(9, 4, 4);
        let mut voxels = vec![(v(4, 6, 4), block("item_source")), (taker_at, block(taker))];
        voxels.extend((4..10).map(|x| (v(x, 5, 4), gold)));
        let (mut app, mut client) = app(voxels);
        look_at_height(&mut app, &mut client, v(6, 5, 4), 0.5);
        // What's built with shows lines too.
        hold(&mut app, "fixture:tube");
        let view = shown(&mut app, &mut client, 40).unwrap().unwrap();
        let line = only_line(&view, "fixture:item");
        assert!(line.moving);
        assert!(goes_east(&line), "{line:?}");
        let role = |pos| view.ports.iter().find(|port| port.pos == pos).unwrap().role;
        assert_eq!(role(v(4, 6, 4)), PortRole::Output);
        assert_eq!(role(taker_at), PortRole::Input);

        app.world_mut()
            .run_system_once(move |mut world: Voxels| {
                assert!(world.set(taker_at, BlockState::AIR));
            })
            .unwrap();
        for _ in 0..200 {
            app.update();
        }
        look_at_height(&mut app, &mut client, v(6, 5, 4), 0.5);
        let view = shown(&mut app, &mut client, 40).unwrap_or_else(|| {
            let mut players = app.world_mut().query::<&Shown>();
            players.single(app.world()).unwrap().said.clone()
        });
        let line = only_line(&view.unwrap(), "fixture:item");
        assert!(!line.moving);
        let mut carried = app.world_mut().query::<&Carried>();
        let stuck: Vec<IVec3> = carried.iter(app.world()).map(|item| item.tube).collect();
        assert!(!stuck.is_empty());
        assert!(line.trouble.iter().all(|at| stuck.contains(at)));
        assert!(!line.trouble.is_empty());
    }
}

/// Pipes that carry all they can are marked at the slowest of them.
#[test]
fn a_line_of_pipes_shows_where_its_slowest() {
    use defaria_core::machine::Tanks;
    let pipe = |metal: &str| {
        let metal = format!("fixture:{metal}");
        fixture()
            .block_state("fixture:pipe", &[("metal", &metal)])
            .unwrap()
    };
    let (pump, slow) = (v(2, 4, 4), v(5, 4, 4));
    let outlet = fixture().block_state("fixture:outlet", &[("facing", "east")]);
    let mut voxels = vec![(pump, block("pump")), (v(9, 4, 4), outlet.unwrap())];
    voxels.extend((3..9).map(|x| (v(x, 4, 4), pipe("copper"))));
    voxels.push((slow, pipe("iron")));
    let (mut app, mut client) = app(voxels);
    look_at_height(&mut app, &mut client, v(4, 4, 4), 0.5);
    hold(&mut app, "fixture:wrench");
    let mut view = None;
    for _ in 0..200 {
        let entity = app.world().resource::<BlockEntities>().get(pump).unwrap();
        let mut tanks = app.world_mut().get_mut::<Tanks>(entity).unwrap();
        tanks.0[0].fill("fixture:water", 1000);
        if let Some(Some(said)) = shown(&mut app, &mut client, 1) {
            view = Some(said);
        }
    }
    let line = only_line(&view.unwrap(), "fixture:fluid");
    assert!(line.moving && goes_east(&line), "{line:?}");
    assert_eq!(line.trouble, [slow]);
}

/// A tank takes where a pump gives, so pipes into one go its way too.
#[test]
fn a_line_into_a_tank_goes_to_it() {
    use defaria_core::machine::Tanks;
    let (pump, tank) = (v(2, 4, 4), v(8, 5, 4));
    let mut voxels = vec![(pump, block("pump")), (tank, block("tank"))];
    voxels.extend((3..9).map(|x| (v(x, 4, 4), block("pipe"))));
    let (mut app, mut client) = app(voxels);
    look_at_height(&mut app, &mut client, v(4, 4, 4), 0.5);
    hold(&mut app, "fixture:wrench");
    let entity = app.world().resource::<BlockEntities>().get(pump).unwrap();
    let mut tanks = app.world_mut().get_mut::<Tanks>(entity).unwrap();
    tanks.0[0].fill("fixture:water", 1000);
    let view = shown(&mut app, &mut client, 40).unwrap().unwrap();
    let line = only_line(&view, "fixture:fluid");
    assert!(goes_east(&line), "{line:?}");
    let role = |pos| view.ports.iter().find(|port| port.pos == pos).unwrap().role;
    assert_eq!(role(tank), PortRole::Store);
}

/// A machine that's joined to nothing shows where it can be.
#[test]
fn a_machine_shows_the_ports_nothings_joined_to() {
    let at = v(4, 4, 4);
    let (mut app, mut client) = app(vec![(at, block("assembler"))]);
    look_at_height(&mut app, &mut client, at, 0.5);
    hold(&mut app, "fixture:wrench");
    let view = shown(&mut app, &mut client, 40).unwrap().unwrap();
    assert_eq!(view.lines, []);
    assert!(view.ports.iter().all(|port| port.pos == at && !port.joined));
    let of = |kind: &str| {
        let ports = view.ports.iter();
        ports
            .filter(|port| fixture().networks[port.network].id == kind)
            .count()
    };
    assert_eq!((of("fixture:electric"), of("fixture:item")), (4, 2));
}

/// What goes along a line is worked out again as soon as it changes, though
/// it's kept for a few ticks otherwise.
#[test]
fn a_line_thats_built_onto_is_shown_as_it_is() {
    let at = v(4, 4, 4);
    let (mut app, _client) = app(line());
    for _ in 0..40 {
        app.update();
    }
    let runs = |app: &mut App| {
        let view = app
            .world_mut()
            .run_system_once(move |lines: Lines| lines.view(at))
            .unwrap();
        only_line(&view.unwrap(), "fixture:electric").runs.len()
    };
    let before = runs(&mut app);
    app.world_mut()
        .run_system_once(|mut world: Voxels| {
            for z in 5..8 {
                assert!(world.set(v(4, 4, z), block("wire")));
            }
        })
        .unwrap();
    app.update();
    assert!(runs(&mut app) > before);
}

/// A kind of network whose mod gives it no `color` is marked nowhere.
#[test]
fn networks_without_a_color_arent_shown() {
    let content = test_content(&[
        (
            "networks/plain.json5",
            r#"{ name: "Plain", solver: "energy" }"#,
        ),
        (
            "blocks/cord.json5",
            r#"{ model: "fixture:cube", textures: { all: "fixture:crate_side" },
                 properties: { connect: { connections: true } },
                 conduit: { network: "plain", capacity: 0, throughput: 100 } }"#,
        ),
        (
            "blocks/plug.json5",
            r#"{ model: "fixture:cube", textures: { all: "fixture:crate_side" },
                 machine: { ports: [{ faces: ["east", "up"], network: "plain", role: "produce" }],
                            energy: { capacity: 100, generate: 20 } } }"#,
        ),
    ]);
    let state = |id: &str| content.default_state(id).unwrap();
    let mut voxels = vec![(v(2, 4, 4), state("test:plug"))];
    voxels.extend((3..8).map(|x| (v(x, 4, 4), state("test:cord"))));
    let (mut app, mut client) = app_in(content, voxels);
    hold(&mut app, "fixture:wrench");
    for pos in [v(5, 4, 4), v(2, 4, 4)] {
        look_at(&mut app, &mut client, pos);
        assert_eq!(shown(&mut app, &mut client, 40), None);
    }
}

/// A player who puts the wrench away has no pole picked any more.
#[test]
fn putting_the_wrench_away_lets_go_of_the_pole() {
    let at = v(3, 4, 4);
    let (mut app, _client) = app(vec![(at, block("power_pole"))]);
    let picked = |app: &mut App| {
        let mut players = app.world_mut().query::<&PickedPole>();
        players.single(app.world()).unwrap().0
    };
    hold(&mut app, "fixture:wrench");
    let mut players = app.world_mut().query_filtered::<Entity, With<Connection>>();
    let player = players.single(app.world()).unwrap();
    (app.world_mut().entity_mut(player)).insert(PickedPole(Some(at)));
    app.update();
    assert_eq!(picked(&mut app), Some(at));
    hold(&mut app, "fixture:stone");
    app.update();
    assert_eq!(picked(&mut app), None);
}

/// Of very many machines on a line, only the nearest ports are shown.
#[test]
fn a_wall_of_machines_shows_its_nearest_ports() {
    // Two walls of wires, each with lamps on both sides.
    let mut voxels = vec![(v(0, 4, 4), block("creative_generator"))];
    for (x, y) in (1..16).flat_map(|x| (0..16).map(move |y| (x, y))) {
        voxels.extend([4, 7].map(|z| (v(x, y, z), block("wire"))));
        voxels.extend([3, 5, 6, 8].map(|z| (v(x, y, z), block("powered_lamp"))));
    }
    voxels.extend((4..8).map(|z| (v(0, 8, z), block("wire"))));
    let (mut app, mut client) = app(voxels);
    let at = v(8, 15, 8);
    look_at(&mut app, &mut client, at);
    hold(&mut app, "fixture:wrench");
    let view = shown(&mut app, &mut client, 40).unwrap().unwrap();
    assert_eq!(view.ports.len(), MOST_PORTS);
    assert!(view.ports.iter().any(|port| port.pos == at));
}

/// The fixture's test land, `chunks` of it in a row to the east.
fn row_of_chunks(chunks: i32, voxels: Vec<(IVec3, BlockState)>) -> App {
    let (mut app, _client) = app(Vec::new());
    for x in 1..chunks {
        insert_chunk(&mut app, v(x, 0, 0), defaria_core::world::Chunk::default());
    }
    app.update();
    app.world_mut()
        .run_system_once(move |mut world: Voxels| {
            for &(pos, state) in &voxels {
                assert!(world.set(pos, state), "{pos} isn't loaded");
            }
        })
        .unwrap();
    for _ in 0..150 {
        app.update();
    }
    app
}

/// Of a tangle of wires, only so many rows are shown, and so many points,
/// the nearest first.
#[test]
fn a_tangle_shows_only_its_nearest_rows() {
    let floor = (0..80).flat_map(|x| (0..16).map(move |z| (v(x, 4, z), block("wire"))));
    let mut app = row_of_chunks(5, floor.collect());
    let at = v(8, 4, 8);
    let (all, few) = app
        .world_mut()
        .run_system_once(move |lines: Lines| {
            let id = lines.networks.at(at).unwrap();
            let mut left = Left {
                runs: 1000,
                points: 10,
            };
            (lines.view(at), lines.line(id, at, &mut left))
        })
        .unwrap();
    let all = only_line(&all.unwrap(), "fixture:electric");
    assert_eq!(all.runs.len(), MOST_RUNS);
    let furthest = |line: &Line| {
        let nearest = |run: &LineRun| {
            let apart = |end: &IVec3| (end - at).abs().max_element();
            run.path.iter().map(apart).min().unwrap()
        };
        line.runs.iter().map(nearest).max().unwrap()
    };
    // (A square of them this big has more rows than that.)
    assert!(furthest(&all) <= 8, "{}", furthest(&all));
    let few = few.unwrap();
    assert_eq!(few.runs.len(), 5);
    assert!(furthest(&few) <= 1, "{few:?}");
}

/// Where a line's full is marked only if it's near.
#[test]
fn trouble_far_off_isnt_shown() {
    let full = v(70, 4, 4);
    let mut voxels = vec![(v(75, 4, 4), block("creative_generator"))];
    voxels.extend((3..75).map(|x| (v(x, 4, 4), block("wire"))));
    voxels.push((full, iron_wire()));
    let lamps = [3, 5]
        .into_iter()
        .flat_map(|y| (3..9).map(move |x| v(x, y, 4)));
    voxels.extend(lamps.map(|at| (at, block("powered_lamp"))));
    let mut app = row_of_chunks(5, voxels);
    let mut trouble = |at: IVec3| {
        let view = app
            .world_mut()
            .run_system_once(move |lines: Lines| lines.view(at));
        only_line(&view.unwrap().unwrap(), "fixture:electric").trouble
    };
    assert_eq!(trouble(v(40, 4, 4)), [full]);
    assert_eq!(trouble(v(10, 4, 4)), []);
}
