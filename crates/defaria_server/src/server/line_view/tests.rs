//! What a player with a wrench in hand is shown of lines, and the cables
//! every player's told of.

use bevy::ecs::system::RunSystemOnce;

use super::*;
use crate::network::spans::PickedPole;
use crate::server::looked_at::tests::{app, iron_wire, look_at, v};
use defaria_core::{
    content::{BlockState, Direction, PortRole, block, fixture},
    hotbar::{ActiveSlot, Hotbar},
    line_view::Cable,
    net::ClientLink,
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

/// Players hear of a cable once it's strung and once it's gone.
#[test]
fn players_are_told_of_cables() {
    let (a, b) = (v(3, 4, 4), v(12, 4, 4));
    let pole = block("power_pole");
    let (mut app, mut client) = app(vec![(a, pole), (b, pole)]);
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
    app.world_mut()
        .run_system_once(move |mut world: defaria_core::world::Voxels| {
            assert!(world.set(b, BlockState::AIR));
        })
        .unwrap();
    for _ in 0..20 {
        app.update();
    }
    assert_eq!(told(&mut client).unwrap(), []);
}
