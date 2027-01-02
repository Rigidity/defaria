//! Ships on launch pads through the whole game: building one, using the
//! pad's controls, and what the screen says and outlines as it's built.

use bevy::{
    ecs::system::RunSystemOnce,
    prelude::*,
    text::TextLayoutInfo,
    ui::UiGlobalTransform,
    window::{CursorGrabMode, CursorOptions},
};
use defaria_client::{
    hotbar_ui::HotbarRoot,
    machine_screen::MachineScreen,
    net::ToServer,
    notice::{MAX_NOTICES, NOTICE_TIME, Notice, NoticeQueue},
    readouts::HudCorner,
    settings::PlayerSettings,
    ship_outline::ShipOutline,
    ship_screen::{Line, Report, ShipScreen, Tone},
    ui::UiButton,
};
use defaria_core::{
    block_edit::Hit,
    content::Content,
    inventory::Inventory,
    net::ClientMessage,
    player::Player,
    settings::InterfaceSize,
    ship::{Problem, trips},
    use_action::Use,
    world::Voxels,
};
use defaria_server::{ship::Ships, streaming::WorldSource};

use crate::headless::{Script, run_more, server, server_world, settle, test_game};

/// A 5 by 5 pad in the air in front of the player, with a sealed ship on
/// it: a box of planks on two thrusters and a tank, with a seat, life
/// support and a crate inside, two thousand litres of fuel, and the player
/// looking down at the pad's controls, beside its near edge.
fn game() -> App {
    game_at(None)
}

fn game_at(folder: Option<&std::path::Path>) -> App {
    let mut app = test_game(Script::parse("camera 64.5 72.7 93.9 0 -80\nwait 2").unwrap());
    if let Some(folder) = folder {
        app.insert_resource(defaria_core::save::WorldFolder(folder.into()))
            .insert_resource(defaria_core::save::DataFolder(
                folder.with_extension("data"),
            ));
    }
    settle(&mut app);
    run_more(
        &mut app,
        "fill 58 66 80 70 80 95 air\n\
         fill 62 70 88 66 70 92 launch_pad\n\
         fill 64 70 93 64 70 93 launch_controller\n\
         fill 62 72 88 66 75 92 planks\n\
         fill 63 73 89 65 74 91 air\n\
         fill 63 71 90 63 71 90 thruster\n\
         fill 65 71 90 65 71 90 thruster\n\
         fill 64 71 90 64 71 90 tank\n\
         fill 64 73 90 64 73 90 ship_seat\n\
         fill 63 73 89 63 73 89 crate\n\
         fill 65 73 91 65 73 91 life_support\n\
         wait 2\n\
         put 64 71 90 fluid 2 water\n\
         wait 2\n\
         hold MouseLeft 1\n\
         wait 1",
    );
    empty_pack(&mut app);
    app
}

/// The player carries nothing, not what new players start with, and is the
/// one returned (the server's).
fn empty_pack(app: &mut App) -> Entity {
    let world = server(app);
    let mut players = world.query_filtered::<(Entity, &mut Inventory), With<Player>>();
    let (player, mut inventory) = players.single_mut(world).unwrap();
    *inventory = Inventory::new();
    player
}

fn is_open(app: &mut App) -> bool {
    let mut screens = app.world_mut().query::<&ShipScreen>();
    screens.iter(app.world()).count() > 0
}

fn lines(app: &mut App) -> Vec<Line> {
    let mut lines = app.world_mut().query::<&Line>();
    lines.iter(app.world()).cloned().collect()
}

fn says(app: &mut App, words: &str) -> bool {
    lines(app).iter().any(|line| match line {
        Line::Heading(text) | Line::Note(text, _) | Line::Under(text, _) => text.contains(words),
        Line::Pair(left, right, _) => left.contains(words) || right.contains(words),
    })
}

fn text_shown(app: &mut App, words: &str) -> bool {
    let mut texts = app.world_mut().query::<&Text>();
    texts.iter(app.world()).any(|text| text.0 == words)
}

/// Whether the corner with the minimap shows.
fn corner_shown(app: &mut App) -> bool {
    let mut corners = (app.world_mut()).query_filtered::<&InheritedVisibility, With<HudCorner>>();
    corners.single(app.world()).unwrap().get()
}

#[test]
fn the_controls_show_the_ship_as_it_is_built() {
    let mut app = game();
    run_more(&mut app, "hold MouseRight 1\nwait 5");
    assert!(is_open(&mut app), "the screen didn't open");
    let mut cursors = app.world_mut().query::<&CursorOptions>();
    let cursor = cursors.single(app.world()).unwrap().grab_mode;
    assert_eq!(cursor, CursorGrabMode::None);
    assert!(!says(&mut app, "Fix first"), "{:#?}", lines(&mut app));
    assert!(says(&mut app, "Rock World"));
    assert!(says(&mut app, "2,000 L"));
    assert!(text_shown(&mut app, "Next planet"));
    assert!(!corner_shown(&mut app), "the minimap's under the screen");
    let outline = app.world().resource::<ShipOutline>();
    assert!(!outline.ship.lines.is_empty());
    assert!(outline.problems.lines.is_empty());

    // A hole in the cabin, while it's open: said and outlined.
    run_more(&mut app, "fill 66 74 90 66 74 90 air\nwait 40");
    assert!(says(&mut app, "it's missing a block (outlined)"));
    assert!(text_shown(&mut app, "Can't fly"));
    let outline = app.world().resource::<ShipOutline>();
    assert_eq!(outline.problems.lines.len(), 12);
    let content = app.world().resource::<Content>();
    let pad = content.default_state("fixture:launch_pad").unwrap();
    let pad = content.launch_pad(pad).unwrap();
    assert_eq!(outline.ship.color, pad.ship_color);
    assert_eq!(outline.problems.color, pad.problem_color);
    let middle = outline.problems.lines.iter().map(|(a, b)| (a + b) / 2.0);
    let middle = middle.sum::<Vec3>() / 12.0;
    assert!(middle.distance(Vec3::new(66.5, 74.5, 90.5)) < 0.01);

    // Something in its crate, as it's put there.
    let weight = |app: &mut App| {
        (lines(app).iter())
            .find_map(|line| match line {
                Line::Pair(name, words, _) if name.starts_with("Weight") => Some(words.clone()),
                _ => None,
            })
            .unwrap()
    };
    let before = weight(&mut app);
    run_more(&mut app, "put 63 73 89 items 20 stone\nwait 40");
    assert_ne!(weight(&mut app), before);

    // The outline stays once it closes, until its controls go; and they
    // open it again.
    run_more(&mut app, "hold KeyE 1\nwait 3");
    assert!(!is_open(&mut app));
    assert!(app.world().resource::<ShipOutline>().shown());
    assert!(corner_shown(&mut app));
    run_more(&mut app, "hold MouseRight 1\nwait 5");
    assert!(is_open(&mut app), "it opens only once");
    assert!(says(&mut app, "The ship"));
    run_more(&mut app, "hold Escape 1\nwait 3");
    assert!(!is_open(&mut app));
    run_more(&mut app, "fill 64 70 93 64 70 93 air\nwait 40");
    assert!(!app.world().resource::<ShipOutline>().shown());
}

/// What's in the cabin isn't outlined, whatever it is: loose stones in a
/// corner, a crate, the seat.
#[test]
fn whats_inside_the_ship_isnt_outlined() {
    let mut app = game();
    run_more(&mut app, "hold MouseRight 1\nwait 40");
    let lines = |app: &App| app.world().resource::<ShipOutline>().ship.lines.clone();
    let before = lines(&app);
    // Well inside the hull, a block thick.
    let inside = |at: Vec3| {
        at.cmpgt(Vec3::new(62.5, 72.5, 88.5)).all() && at.cmplt(Vec3::new(66.5, 75.5, 92.5)).all()
    };
    assert!(
        before
            .iter()
            .all(|&(from, to)| !inside(from) && !inside(to))
    );
    run_more(&mut app, "fill 63 74 89 63 74 89 loose_stone\nwait 40");
    assert!(!says(&mut app, "Fix first"));
    assert_eq!(lines(&app).len(), before.len());
    // Nor are any on the outside, which have no collision either.
    run_more(&mut app, "fill 64 76 90 64 76 90 loose_stone\nwait 40");
    assert_eq!(lines(&app).len(), before.len());
}

/// Building on the pad and the seat takes no Shift: neither opens anything.
#[test]
fn blocks_are_placed_on_the_pad_and_the_seat() {
    let mut app = game();
    run_more(
        &mut app,
        "fill 62 71 88 66 76 92 air\nfill 64 71 90 64 71 90 ship_seat\nwait 2\n\
         give stone 10\nhotbar 1 stone\nwait 2",
    );
    let stone = |app: &mut App, at: IVec3| {
        let world = server(app);
        world
            .run_system_once(move |content: Res<Content>, voxels: Voxels| {
                voxels.get(at) == content.default_state("fixture:stone")
            })
            .unwrap()
    };
    run_more(
        &mut app,
        "camera 63.5 73.5 93.5 0 -50\nwait 2\nhold MouseRight 1\nwait 5",
    );
    assert!(!is_open(&mut app));
    assert!(stone(&mut app, IVec3::new(63, 71, 91)));
    // The side of the seat.
    run_more(
        &mut app,
        "camera 64.5 73.5 93.5 0 -42\nwait 2\nhold MouseRight 1\nwait 5",
    );
    assert!(!is_open(&mut app));
    assert!(stone(&mut app, IVec3::new(64, 71, 91)));
}

#[test]
fn a_ship_over_its_pads_limit_is_refused() {
    let mut app = game();
    // The fixture's pad is good for 6 blocks high: these go to 7.
    run_more(
        &mut app,
        "fill 64 76 90 64 77 90 planks\nwait 2\nhold MouseRight 1\nwait 5",
    );
    assert!(says(&mut app, "outside the pad's space"));
    assert!(text_shown(&mut app, "Can't fly"));
    let outline = app.world().resource::<ShipOutline>();
    assert_eq!(outline.problems.lines.len(), 12);
}

/// The outline stays until the player's far away, and a crate opened
/// meanwhile is on its own.
#[test]
fn the_outline_stays_while_the_players_near() {
    let mut app = game();
    run_more(&mut app, "hold MouseRight 1\nwait 5\nhold KeyE 1\nwait 3");
    assert!(!is_open(&mut app));
    run_more(
        &mut app,
        "camera 64.5 74.6 91.4 40 -40\nwait 2\nhold MouseRight 1\nwait 5",
    );
    assert!(!is_open(&mut app));
    let mut machines = app.world_mut().query::<&MachineScreen>();
    assert_eq!(machines.iter(app.world()).count(), 1);
    assert!(app.world().resource::<ShipOutline>().shown());
    run_more(&mut app, "hold KeyE 1\ncamera 64.5 74.6 160 0 0\nwait 40");
    assert!(!app.world().resource::<ShipOutline>().shown());
}

/// Uses that reach the server before either screen shows: the last one's is
/// open, on its own, and nothing's left of the other on either side.
#[test]
fn a_ships_screen_and_a_machines_replace_each_other() {
    let mut app = game();
    let (controls, crate_) = (IVec3::new(64, 70, 93), IVec3::new(63, 73, 89));
    let use_block = |app: &mut App, block: IVec3| {
        let using = Use {
            eyes: Transform::default().into(),
            target: Some(Hit {
                block,
                normal: IVec3::Y,
                shape_box: 0,
                at: Vec3::new(0.5, 1.0, 0.5),
            }),
            sneak: false,
            on_item: false,
        };
        app.world_mut().write_message(ToServer(ClientMessage::Use {
            using,
            tick: 0,
            edit: None,
        }));
        app.update();
    };
    let open = |app: &mut App| {
        let mut machines = app.world_mut().query::<&MachineScreen>();
        let machines = machines.iter(app.world()).count();
        (is_open(app), machines)
    };
    use_block(&mut app, controls);
    use_block(&mut app, crate_);
    run_more(&mut app, "wait 5");
    assert_eq!(open(&mut app), (false, 1));
    // Were the ship's still open on the server, its controls going would
    // close the crate's.
    run_more(&mut app, "fill 64 70 93 64 70 93 air\nwait 40");
    assert_eq!(open(&mut app), (false, 1));

    run_more(&mut app, "fill 64 70 93 64 70 93 launch_controller\nwait 2");
    use_block(&mut app, crate_);
    use_block(&mut app, controls);
    run_more(&mut app, "wait 5");
    assert_eq!(open(&mut app), (true, 0));
    run_more(&mut app, "fill 63 73 89 63 73 89 air\nwait 40");
    assert_eq!(open(&mut app), (true, 0));
}

/// A player sent to another planet leaves the ship and its screen behind.
#[test]
fn going_to_another_planet_closes_the_screen() {
    let mut app = game();
    run_more(&mut app, "hold MouseRight 1\nwait 5");
    assert!(is_open(&mut app));
    run_more(&mut app, "wait 1\nplanet fixture:rocks\nwait 10");
    let planet = server_world(&app).resource::<Content>().planet();
    assert_eq!(planet.unwrap().id, "fixture:rocks");
    assert!(!is_open(&mut app));
}

/// The screen closes when the controls go; without the pad, it says so.
#[test]
fn the_screen_closes_with_its_controls() {
    let mut app = game();
    run_more(&mut app, "hold MouseRight 1\nwait 5");
    assert!(is_open(&mut app));
    run_more(&mut app, "fill 62 70 88 66 70 92 air\nwait 40");
    assert!(says(&mut app, "no launch pad touching this"));
    run_more(&mut app, "fill 64 70 93 64 70 93 air\nwait 40");
    assert!(!is_open(&mut app));
}

/// Where a node with `T` is, in the window's pixels.
fn bounds_of<T: Component>(app: &mut App) -> Vec<Rect> {
    let mut nodes =
        (app.world_mut()).query_filtered::<(&ComputedNode, &UiGlobalTransform), With<T>>();
    (nodes.iter(app.world()))
        .map(|(node, at)| Rect::from_center_size(at.translation, node.size))
        .collect()
}

/// Where the button whose words, or the first of them, are `label` is.
fn button_at(app: &mut App, label: &str) -> Rect {
    let world = app.world_mut();
    let mut buttons =
        world.query_filtered::<(Entity, &ComputedNode, &UiGlobalTransform), With<UiButton>>();
    let mut texts = world.query::<&Text>();
    let mut children = world.query::<&Children>();
    let (texts, children) = (texts.query(world), children.query(world));
    (buttons.iter(world))
        .find(|&(button, ..)| {
            (children.iter_descendants(button))
                .any(|child| texts.get(child).is_ok_and(|text| text.0 == label))
        })
        .map(|(_, node, at)| Rect::from_center_size(at.translation, node.size))
        .unwrap_or_else(|| panic!("no {label} button"))
}

fn click(app: &mut App, at: Rect) {
    let at = at.center();
    let script = format!("cursor {} {}\nwait 2\nhold MouseLeft 1\nwait 3", at.x, at.y);
    run_more(app, &script);
}

/// Everything's in the window, clear of the hotbar and of the ship in the
/// middle, and words aren't squashed onto each other, whatever size the
/// window and the interface are.
#[test]
fn the_screen_is_laid_out_in_the_window() {
    let mut app = game();
    run_more(
        &mut app,
        "fill 66 74 90 66 74 90 air\nwait 2\nhold MouseRight 1\nwait 5",
    );
    let mut queue = app.world_mut().resource_mut::<NoticeQueue>();
    for _ in 0..MAX_NOTICES {
        queue.push("Quest done", "Something with a long name, to be in the way");
    }
    use InterfaceSize::{Large, Medium, Small};
    for (width, height, interface, pixel) in [
        (1280, 720, Large, 1.0),
        (1920, 1080, Large, 1.5),
        (1920, 1080, Small, 1.0),
        (2560, 1440, Large, 2.0),
        (2560, 1440, Medium, 1.5),
        (1440, 1440, Large, 1.0),
    ] {
        let world = app.world_mut();
        let mut windows = world.query::<&mut Window>();
        let mut window = windows.single_mut(world).unwrap();
        window.resolution.set_physical_resolution(width, height);
        (world.resource_mut::<PlayerSettings>().0).interface_size = interface;
        run_more(&mut app, "wait 5");
        // They stay for every size.
        let mut notices = app.world_mut().query::<&mut Notice>();
        for mut notice in notices.iter_mut(app.world_mut()) {
            notice.0 = NOTICE_TIME;
        }
        let case = format!("{interface:?} in {width}x{height}");
        assert_eq!(app.world().resource::<UiScale>().0, pixel, "{case}");
        laid_out(&mut app, UVec2::new(width, height).as_vec2(), &case);

        // Its buttons are where they're drawn.
        click_through(&mut app);
        assert!(is_open(&mut app), "{case}");
    }
    let close = button_at(&mut app, "close");
    click(&mut app, close);
    assert!(!is_open(&mut app));
}

fn laid_out(app: &mut App, window: Vec2, case: &str) {
    let list = bounds_of::<Report>(app)[0];
    let buttons = ["close", "Hide outline", "Launch"].map(|label| button_at(app, label));
    // The panel, with its title, which stands out of its top.
    let world = app.world_mut();
    let mut screens = world.query_filtered::<&Children, With<ShipScreen>>();
    let panel = screens.single(world).unwrap()[0];
    let children = |of: Entity| world.get::<Children>(of).unwrap();
    let title = children(*children(panel).last().unwrap())[0];
    let [panel, title] = [panel, title].map(|entity| {
        let node = world.get::<ComputedNode>(entity).unwrap();
        let at = world.get::<UiGlobalTransform>(entity).unwrap();
        Rect::from_center_size(at.translation, node.size)
    });
    assert!(title.min.y < panel.min.y, "{case}: {title:?} on {panel:?}");
    let screen = panel.union(title);
    for part in buttons.iter().chain([&list]) {
        let within = panel.contains(part.min) && panel.contains(part.max);
        assert!(within, "{case}: {part:?} in {panel:?}");
    }
    let within = Rect::from_corners(Vec2::ZERO, window);
    assert!(
        within.contains(screen.min) && within.contains(screen.max),
        "{case}: {screen:?}"
    );
    assert!(screen.min.x > window.x / 2.0, "{case}: over the ship");
    let notices = bounds_of::<Notice>(app);
    assert_eq!(notices.len(), MAX_NOTICES, "{case}");
    // Whose row the pods beside the hotbar are in too.
    let hotbar = bounds_of::<HotbarRoot>(app);
    for rect in [notices, hotbar].concat() {
        assert!(!rect.is_empty(), "{case}: {rect:?}");
        let over = screen.intersect(rect);
        assert!(over.is_empty(), "{case}: {screen:?} over {rect:?}");
    }
    for rect in &buttons {
        let over = list.intersect(*rect);
        assert!(over.is_empty(), "{case}: {list:?} over {rect:?}");
    }

    // Each line is as tall as its words, and within the list.
    let world = app.world_mut();
    let mut words = world.query::<(&TextLayoutInfo, &ComputedNode, &ChildOf, Has<Line>)>();
    for (text, node, parent, line) in words.iter(world) {
        if line || world.get::<Line>(parent.parent()).is_some() {
            assert!(
                text.size.y <= node.size.y + 0.5,
                "{case}: {text:?} in {node:?}"
            );
        }
    }
    let mut shown = bounds_of::<Line>(app);
    shown.sort_by(|a, b| a.min.y.total_cmp(&b.min.y));
    assert!(shown.len() > 8, "{case}: {shown:?}");
    for pair in shown.windows(2) {
        assert!(
            pair[0].max.y <= pair[1].min.y + 0.5,
            "{case}: {pair:?} overlap"
        );
    }
    for line in &shown {
        let within = line.min.x >= list.min.x - 0.5 && line.max.x <= list.max.x + 0.5;
        assert!(within, "{case}: {line:?} in {list:?}");
    }
}

/// The outline's button works. With a gap in the hull Launch stays off.
fn click_through(app: &mut App) {
    let hide = button_at(app, "Hide outline");
    click(app, hide);
    assert!(!app.world().resource::<ShipOutline>().shown());
    let show = button_at(app, "Show outline");
    click(app, show);
    assert!(app.world().resource::<ShipOutline>().shown());
    let launch = button_at(app, "Launch");
    click(app, launch);
}

#[test]
fn problems_read_as_bad() {
    let mut app = game();
    run_more(
        &mut app,
        "fill 64 73 90 64 73 90 air\nwait 2\nhold MouseRight 1\nwait 5",
    );
    let seat = lines(&mut app)
        .into_iter()
        .find(|line| matches!(line, Line::Note(..)));
    assert!(
        matches!(&seat, Some(Line::Note(words, Tone::Bad)) if words.contains("no seat")),
        "{seat:?}"
    );
}

/// The trial's sample ships, on the shipyard planet, add up to what each is
/// there to show, as a pilot with a full pack finds them.
#[test]
fn the_shipyards_ships_show_what_each_is_for() {
    let script = "mods trial-mods\nplanet ship:yard\nwait 2";
    let mut app = test_game(Script::parse(script).unwrap());
    settle(&mut app);
    let start = defaria_core::player::start_pose().0.floor().as_ivec3().xz();
    let terrain = server_world(&app).resource::<WorldSource>().terrain.clone();
    let yards = terrain.unwrap().structures(start - 100, start + 100);
    let yard = (yards.iter())
        .min_by_key(|yard| (yard.min + yard.size / 2).xz().distance_squared(start))
        .unwrap();
    let above = yard.min + IVec3::new(20, 12, 20);
    run_more(
        &mut app,
        &format!("camera {} {} {} 0 -30", above.x, above.y, above.z),
    );
    settle(&mut app);

    let pilot = empty_pack(&mut app);
    let world = server(&mut app);
    let mut reports = (0..5).map(|i| {
        let pad = yard.min + IVec3::new(9 * i, 0, 2);
        let controls = pad + IVec3::new(if i == 4 { 0 } else { 2 }, 1, 5);
        let there = world
            .run_system_once(move |content: Res<Content>, voxels: Voxels| {
                (voxels.get(controls)).is_some_and(|state| content.is_launch_control(state))
            })
            .unwrap();
        assert!(there, "ship {i} has no controls");
        world
            .run_system_once(move |content: Res<Content>, ships: Ships| {
                let report = ships.report(&content, controls, pilot);
                let flies = report.stats.is_some_and(|stats| {
                    let routes = trips(&content, &stats);
                    if i == 0 {
                        assert!(
                            routes
                                .iter()
                                .any(|trip| trip.to.id == "ship:far" && trip.short.is_some())
                        );
                    }
                    routes.iter().any(|trip| trip.short.is_none())
                });
                (report, flies)
            })
            .unwrap()
    });
    let (ready, flies) = reports.next().unwrap();
    assert_eq!(ready.problems, []);
    assert!(flies);
    let stats = ready.stats.unwrap();
    // The proposal's first ship, less its pilot's pack.
    assert_eq!(
        (stats.weight(), stats.lift, stats.fuel),
        (87.0, 300.0, 16.0)
    );
    let (one_thruster, _) = reports.next().unwrap();
    let stats = one_thruster.stats.unwrap();
    let mut packed = stats;
    packed.carried = 100.0;
    assert_eq!(stats.problems(1.0), []);
    assert_eq!(packed.problems(1.0), [Problem::TooHeavy(33.0)]);
    let (gaps, flies) = reports.next().unwrap();
    assert_eq!(gaps.problems, [Problem::Gaps(2)]);
    assert!(!flies, "it has no fuel either");
    let (heavy, _) = reports.next().unwrap();
    assert!(
        matches!(heavy.problems[..], [Problem::TooHeavy(_)]),
        "{heavy:?}"
    );
    let (wing, _) = reports.next().unwrap();
    assert_eq!(wing.problems, [Problem::SticksOut(16)]);
}

mod flight {
    use super::*;
    use defaria_core::{
        identity::PlayerId,
        inventory::ItemStack,
        machine::{EnergyBuffer, Slots, Tanks},
        net::link,
        physics::Body,
        recipe::RecipeProgress,
        save::{DataFolder, WorldFolder},
        testing::temp_folder,
    };
    use defaria_server::{
        block_entity::{BlockEntities, BlockEntityParts},
        fluid_network::FluidNet,
        network::{Carried, NetworkMap, Networks},
        server::{Connection, Incoming, Joining},
        ship::flight::Flights,
    };
    const CONTROL: IVec3 = IVec3::new(64, 70, 93);
    const TANK: IVec3 = IVec3::new(64, 71, 90);
    const CRATE: IVec3 = IVec3::new(63, 73, 89);
    const OVEN: IVec3 = IVec3::new(62, 76, 88);
    const PIPE: IVec3 = IVec3::new(64, 76, 88);
    const TUBE: IVec3 = IVec3::new(64, 76, 92);
    const ROCKS: &str = "fixture:rocks";

    fn machine(world: &World, pos: IVec3) -> Entity {
        world
            .resource::<BlockEntities>()
            .get(pos)
            .unwrap_or_else(|| panic!("no machine at {pos}"))
    }

    fn wait_for(app: &mut App, predicate: impl Fn(&App) -> bool) {
        for _ in 0..1500 {
            if predicate(app) {
                return;
            }
            app.update();
        }
        panic!(
            "no flight progress on {:?}, screen {:?}",
            server_world(app)
                .resource::<Content>()
                .planet()
                .map(|p| p.id.clone()),
            lines(app)
        );
    }

    fn launch(app: &mut App) {
        run_more(app, "hold MouseRight 1\nwait 10");
        let at = button_at(app, "Launch");
        click(app, at);
        wait_for(app, |app| {
            !server_world(app).resource::<Flights>().ships.is_empty()
        });
    }

    fn arrive(app: &mut App) {
        wait_for(app, |app| {
            app.world().resource::<Content>().planet().unwrap().id == ROCKS
        });
        run_more(app, "wait 4");
        settle(app);
        assert_eq!(
            server_world(app).resource::<Content>().planet().unwrap().id,
            ROCKS
        );
        assert!(!is_open(app));
        let mut screens = app.world_mut().query::<&defaria_client::ui::UiScreen>();
        assert_eq!(screens.iter(app.world()).count(), 0);
    }

    fn landed_tank(app: &mut App) -> IVec3 {
        let world = server(app);
        let mut query =
            world.query_filtered::<&defaria_server::block_entity::BlockEntity, With<Tanks>>();
        query.single(world).unwrap().pos
    }

    #[test]
    fn crew_and_factory_travel_once() {
        use defaria_core::{
            content::{Direction, PortRole},
            machine::sides::{Side, Sides},
            player::Look,
        };
        use defaria_server::machine::MachinePorts;

        let mut app = game();
        let pilot = empty_pack(&mut app);
        // A roof overhead, an item in a tube, fluid in the pipes and a
        // working furnace. None of the machinery runs while detached.
        run_more(
            &mut app,
            "fill 58 79 82 70 79 95 stone\n\
            fill 62 76 88 62 76 88 electric_furnace\n\
            fill 63 76 88 63 76 88 tube\n\
            fill 64 76 88 65 76 88 pipe\n\
            fill 64 76 92 64 76 92 tube\n\
            wait 5\nput 64 71 90 fluid 14 water\nput 63 73 89 items 3 stone\nwait 3",
        );
        let (mut client, link) = link();
        let id = PlayerId([47; 32]);
        server(&mut app).resource_mut::<Incoming>().0.push(Joining {
            id,
            name: "Crew".into(),
            link,
            in_process: true,
        });
        run_more(&mut app, "wait 3");
        let world = server(&mut app);
        let crew = world
            .query::<(Entity, &PlayerId)>()
            .iter(world)
            .find(|(_, p)| **p == id)
            .unwrap()
            .0;
        world
            .get_mut::<Body>(crew)
            .unwrap()
            .teleport(bevy::math::DVec3::new(65.5, 73., 89.5));
        world.entity_mut(crew).insert(Inventory::new());
        let content = world.resource::<Content>().clone();
        let oven = machine(world, OVEN);
        // The tube only connects through the inlet assigned with the wrench.
        let furnace = content
            .machine(content.default_state("fixture:electric_furnace").unwrap())
            .unwrap();
        let inlet = Side {
            kind: content.network("fixture:item").unwrap(),
            face: furnace.local_face(Direction::East),
            source: Some((Direction::Up, PortRole::Input)),
        };
        assert!(world.get_mut::<Sides>(oven).unwrap().set(furnace, inlet));
        let check_inlet = |world: &World, pos: IVec3| {
            let net = world.resource::<Networks>().at(pos + IVec3::X).unwrap();
            let ports = world.resource::<MachinePorts>().on(net);
            assert_eq!(ports.len(), 1);
            assert_eq!(ports[0].entity, Some(machine(world, pos)));
            assert_eq!(ports[0].face, Direction::East);
            assert_eq!(ports[0].role, PortRole::Input);
            assert!(ports[0].customized);
        };
        let ore = content
            .item("fixture:stone")
            .unwrap()
            .state(&[("rock", "fixture:stone"), ("ore", "fixture:iron")])
            .unwrap();
        world
            .get_mut::<Slots>(oven)
            .unwrap()
            .group_mut("input")
            .unwrap()
            .insert(&content, ItemStack::new(ore, 10));
        world.get_mut::<EnergyBuffer>(oven).unwrap().stored = 10000;
        let weigh = |world: &mut World| {
            world
                .run_system_once(move |ships: Ships, c: Res<Content>| {
                    ships.report(&c, CONTROL, pilot).stats.unwrap().cargo
                })
                .unwrap()
        };
        let dry = weigh(world);
        let net = world.resource::<Networks>().at(PIPE).unwrap();
        world
            .resource_mut::<NetworkMap<FluidNet>>()
            .get_mut(net)
            .add("fixture:water", 333);
        let wet = weigh(world);
        assert!((wet - dry - 0.333 * content.fluid_weight("fixture:water")).abs() < 1e-3);
        world.spawn(Carried {
            tube: TUBE,
            behind: TUBE - IVec3::X,
            stack: ItemStack::new(ore, 1),
            along: 0.5,
            ahead: vec![],
            to: None,
        });
        assert!((weigh(world) - wet - ItemStack::new(ore, 1).weight(&content)).abs() < 1e-3);
        run_more(&mut app, "wait 15");
        client.receive();
        let world = server(&mut app);
        check_inlet(world, OVEN);
        assert!(world.get::<RecipeProgress>(oven).unwrap().recipe.is_some());
        let expected = world
            .run_system_once(move |ships: Ships, content: Res<Content>| {
                let stats = ships.report(&content, CONTROL, pilot).stats.unwrap();
                assert_eq!(stats.travellers, 2);
                let trip = trips(&content, &stats)[0];
                assert_eq!(trip.to.id, ROCKS);
                16000 - defaria_core::ship::fuel_litres(trip.fuel)
            })
            .unwrap();
        run_more(&mut app, "hold MouseRight 1\nwait 10");
        let facing = Look {
            yaw: 0.75,
            pitch: -0.25,
        };
        {
            use defaria_server::ship::flight::{Request, check};
            let world = server(&mut app);
            let feet = world.get::<Body>(crew).unwrap().position;
            // A flying passenger fits crouched under the roof, but would
            // arrive standing, with their head in a plank.
            world
                .get_mut::<Body>(crew)
                .unwrap()
                .teleport(feet + bevy::math::DVec3::Y * 0.6);
            let request = Request {
                pilot,
                control: CONTROL,
                to: ROCKS.into(),
                aim: IVec3::new(64, 33, 92),
            };
            assert_eq!(
                check(world, &request).err(),
                Some("Every passenger needs room to stand")
            );
            world.get_mut::<Body>(crew).unwrap().teleport(feet);
            world
                .entity_mut(crew)
                .insert(defaria_server::spawn::PlaceOnGround);
            assert_eq!(
                check(world, &request).err(),
                Some("A passenger isn't ready")
            );
            world
                .entity_mut(crew)
                .remove::<defaria_server::spawn::PlaceOnGround>()
                .insert(facing);
            for (entity, reason) in [
                (crew, "A passenger isn't ready"),
                (pilot, "Pilot unavailable"),
            ] {
                let before = *world.get::<Look>(entity).unwrap();
                world.get_mut::<Look>(entity).unwrap().pitch = f32::NAN;
                assert_eq!(check(world, &request).err(), Some(reason));
                world.entity_mut(entity).insert(before);
            }
        }
        let button = button_at(&mut app, "Launch");
        click(&mut app, button);
        wait_for(&mut app, |app| {
            !server_world(app).resource::<Flights>().ships.is_empty()
        });
        let world = server(&mut app);
        let broken = temp_folder("ship-bad-tube");
        std::fs::create_dir_all(&broken).unwrap();
        let mut data = serde_json::to_value(world.resource::<Flights>()).unwrap();
        let registry = world.resource::<BlockEntityParts>();
        let refuses = |log: &serde_json::Value| {
            std::fs::write(broken.join("flights.json5"), log.to_string()).unwrap();
            Flights::open(Some(&broken), &content, registry).is_err()
        };
        assert!(!refuses(&data));
        let mut changed = data.clone();
        changed["ships"][0]["passengers"][0]["file"]["position"] = serde_json::Value::Null;
        assert!(refuses(&changed), "missing passenger position");
        let mut changed = data.clone();
        changed["ships"][0]["passengers"][0]["feet"] = serde_json::json!([3.5, 2.6, 1.5]);
        assert!(
            refuses(&changed),
            "the standing passenger intersects the roof"
        );
        let mut changed = data.clone();
        let shipment = &mut changed["ships"][0]["items"][0];
        shipment["fluid"] = serde_json::json!("fixture:water");
        shipment["amount"] = serde_json::json!(1000);
        assert!(
            refuses(&changed),
            "a stack that cannot hold the saved fluid"
        );
        let mut changed = data.clone();
        let blocks = changed["ships"][0]["blocks"].as_array_mut().unwrap();
        let saved_machine = blocks
            .iter_mut()
            .find(|b| !b["parts"]["slots"].is_null())
            .unwrap();
        saved_machine["parts"]["data"] = serde_json::json!({"version":999,"value":{"switched":5}});
        assert!(refuses(&changed), "newer script data");
        let mut changed = data.clone();
        let blocks = changed["ships"][0]["blocks"].as_array_mut().unwrap();
        let foot = blocks.iter_mut().find(|b| b["offset"][1] == 0).unwrap();
        let names = defaria_server::save::chunk::StateNames::new(&content);
        let wire = content.default_state("fixture:wire").unwrap();
        foot["states"] = serde_json::json!([names.name(wire)]);
        foot["parts"] = serde_json::json!({});
        assert!(refuses(&changed), "support left behind");
        data["ships"][0]["items"][0]["tube"] = serde_json::json!([999, 0, 0]);
        assert!(refuses(&data));
        assert_eq!(world.query::<&Connection>().iter(world).count(), 0);
        assert!(world.resource::<BlockEntities>().get(TANK).is_none());
        world
            .run_system_once(|v: Voxels, c: Res<Content>| {
                assert!(v.get(TANK).unwrap().is_air());
                assert!(c.launch_pad(v.get(TANK - IVec3::Y).unwrap()).is_some());
                assert!(c.is_launch_control(v.get(CONTROL).unwrap()));
            })
            .unwrap();
        // The pilot stays connected. A crew member reconnects in flight
        // on a new link, whose first planet and chunks must agree.
        use defaria_core::net::ServerMessage;
        assert!(
            client
                .receive()
                .iter()
                .any(|m| matches!(m, ServerMessage::LiftOff { visit: 1, .. }))
        );
        drop(client);
        run_more(&mut app, "wait 4");
        let (mut reconnected, link) = defaria_core::net::link();
        assert!(
            server(&mut app)
                .resource_mut::<Flights>()
                .rejoin(Joining {
                    id,
                    name: "Crew".into(),
                    link,
                    in_process: true,
                })
                .is_none()
        );
        arrive(&mut app);
        let messages = reconnected.receive();
        assert!(messages.iter().any(|m| matches!(
            m,
            ServerMessage::LiftOff {
                control: None,
                visit: 0,
                ..
            }
        )));
        assert!(
            messages
                .iter()
                .any(|m| matches!(m,ServerMessage::Planet{id,visit:0} if id==ROCKS))
        );
        assert!(
            messages
                .iter()
                .any(|m| matches!(m, ServerMessage::ChunksOf { visit: 0 }))
        );
        assert!(
            messages
                .iter()
                .any(|m| matches!(m, ServerMessage::Chunk { .. }))
        );
        let delta = landed_tank(&mut app) - TANK;
        let world = server(&mut app);
        let players: Vec<_> = world
            .query_filtered::<(&PlayerId, &Body, &Look), With<Connection>>()
            .iter(world)
            .collect();
        assert_eq!(players.len(), 2);
        for (player, body, look) in players {
            let local = body.position.floor().as_ivec3() - delta;
            assert_eq!(local.y, 73);
            if *player == id {
                assert_eq!(local, IVec3::new(65, 73, 89));
                assert_eq!(*look, facing);
            }
        }
        let tank = machine(world, TANK + delta);
        assert_eq!(world.get::<Tanks>(tank).unwrap().0[0].amount, expected);
        assert_eq!(
            world
                .get::<Slots>(machine(world, CRATE + delta))
                .unwrap()
                .total(),
            3
        );
        let oven = machine(world, OVEN + delta);
        check_inlet(world, OVEN + delta);
        let slots = world.get::<Slots>(oven).unwrap();
        let progress = world.get::<RecipeProgress>(oven).unwrap();
        assert_eq!(slots.total() + u64::from(progress.recipe.is_some()), 10);
        let net = world.resource::<Networks>().at(PIPE + delta).unwrap();
        assert_eq!(
            world.resource::<Networks>().at(PIPE + delta + IVec3::X),
            Some(net)
        );
        assert_eq!(
            world
                .resource::<NetworkMap<FluidNet>>()
                .get(net)
                .unwrap()
                .total(),
            333
        );
        assert_eq!(
            world
                .query::<&defaria_server::dropped_item::DroppedItem>()
                .iter(world)
                .count(),
            0
        );
        let item = world.query::<&Carried>().single(world).unwrap();
        assert_eq!((item.tube, item.stack.item), (TUBE + delta, ore));
        let stored = world.get::<EnergyBuffer>(oven).unwrap().stored;
        run_more(&mut app, "wait 30");
        assert!(server_world(&app).get::<EnergyBuffer>(oven).unwrap().stored < stored);
    }

    #[test]
    fn disconnect_and_reload_during_lift_off() {
        use defaria_core::{testing::crate_of, worn::Worn};
        use defaria_server::{laid_item::LaidItem, network::spans::SpanEdits};
        let folder = temp_folder("ship-in-flight");
        let mut app = game_at(Some(&folder));
        run_more(
            &mut app,
            "give stone 7\nput 64 71 90 fluid 14 water\nput 63 73 89 items 4 stone\n\
            fill 65 73 90 65 73 90 laid_item\n\
            fill 62 76 88 62 76 88 power_pole\n\
            fill 66 76 88 66 76 88 power_pole\n\
            fill 66 76 92 66 76 92 power_pole\nwait 3",
        );
        // Three poles on the roof, in a row. The cable to the last is down.
        let poles = [(62, 88), (66, 88), (66, 92)].map(|(x, z)| IVec3::new(x, 76, z));
        let cables = |world: &World, from: IVec3| -> Vec<[IVec3; 2]> {
            let all = world.resource::<Networks>().cables();
            all.map(|(a, b)| [a - from, b - from]).collect()
        };
        assert_eq!(cables(server_world(&app), IVec3::ZERO).len(), 2);
        let mut edits = server(&mut app).resource_mut::<SpanEdits>();
        edits.take_down(poles[1], poles[2]);
        run_more(&mut app, "wait 2");
        let strung = cables(server_world(&app), TANK);
        assert_eq!(strung, [[poles[0] - TANK, poles[1] - TANK]]);
        use defaria_core::{
            day::WorldTime,
            world::{ChunkCoord, ChunkMap},
        };
        use defaria_server::script::schedule::{ScheduleQueue, Scheduled, ScheduledTicks};
        let world = server(&mut app);
        let content = world.resource::<Content>().clone();
        let pilot = world
            .query_filtered::<Entity, With<Player>>()
            .single(world)
            .unwrap();
        let weigh = |world: &mut World| {
            world
                .run_system_once(move |ships: Ships, content: Res<Content>| {
                    ships.report(&content, CONTROL, pilot).stats.unwrap()
                })
                .unwrap()
        };
        let before = weigh(world);
        let satchel = ItemStack::one(content.default_item("fixture:satchel").unwrap());
        world
            .get_mut::<Worn>(pilot)
            .unwrap()
            .0
            .insert("back".to_owned(), satchel.clone());
        let nested = crate_of(
            &content,
            &[ItemStack::new(
                content.default_item("fixture:stone").unwrap(),
                3,
            )],
        );
        let storage = machine(world, CRATE);
        assert_eq!(
            world.get_mut::<Slots>(storage).unwrap().0[0].insert(&content, nested.clone()),
            None
        );
        let laid_pos = IVec3::new(65, 73, 90);
        let laid = machine(world, laid_pos);
        let tool = ItemStack::one(content.default_item("fixture:wrench").unwrap());
        world.get_mut::<LaidItem>(laid).unwrap().stack = Some(tool.clone());
        let loaded = weigh(world);
        assert!(
            (loaded.cargo - before.cargo - nested.weight(&content) - tool.weight(&content)).abs()
                < 1e-3
        );
        assert!((loaded.carried - before.carried - satchel.weight(&content)).abs() < 1e-3);
        let registry = world.resource::<BlockEntityParts>().clone();
        let roof = IVec3::new(64, 75, 90);
        server(&mut app)
            .run_system_once(
                move |mut v: Voxels,
                      c: Res<Content>,
                      map: Res<ChunkMap>,
                      mut ticks: Query<&mut ScheduledTicks>,
                      mut queue: ResMut<ScheduleQueue>,
                      time: Res<WorldTime>| {
                    v.set_damage(roof, [12345, 0]);
                    let (coord, local) = ChunkCoord::split(roof);
                    ticks.get_mut(map.get(coord).unwrap()).unwrap().put(
                        &mut queue,
                        roof,
                        local,
                        Scheduled {
                            due: time.ticks + 100000,
                            block: c.state(v.get(roof).unwrap()).block,
                        },
                    );
                },
            )
            .unwrap();
        launch(&mut app);
        // Exit between frames after a fixed tick. The next frame rotates
        // the message buffers before the integrated server checks for exit.
        use bevy::ecs::message::{MessageRegistry, ShouldUpdateMessages};
        app.world_mut()
            .resource_mut::<MessageRegistry>()
            .should_update = ShouldUpdateMessages::Ready;
        app.world_mut().write_message(AppExit::Success);
        app.update();
        // A background save at launch can otherwise hide a missed exit.
        let server_app = app
            .world()
            .non_send::<crate::IntegratedServer>()
            .app()
            .unwrap();
        assert_eq!(server_app.should_exit(), Some(AppExit::Success));
        drop(app);
        let path = folder.join("flights.json5");
        assert!(path.exists());
        let log =
            Flights::open(Some(&folder), defaria_core::content::fixture(), &registry).unwrap();
        assert_eq!(log.ships.len(), 1);
        assert!(log.ships[0].remaining > 0.);
        // A broken log must never be treated as an empty one.
        let broken = temp_folder("ship-bad-log");
        std::fs::create_dir_all(&broken).unwrap();
        std::fs::copy(&path, broken.join("flights.json5")).unwrap();
        let dest = defaria_core::save::planet_folder(&broken, ROCKS);
        std::fs::create_dir_all(&dest).unwrap();
        let info = dest.join("planet.json5");
        std::fs::write(&info, "{format:999}").unwrap();
        assert!(
            Flights::open(Some(&broken), defaria_core::content::fixture(), &registry)
                .err()
                .unwrap()
                .contains("newer")
        );
        std::fs::remove_file(info).unwrap();
        let mut data: serde_json::Value =
            json5::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let mut bad_gear = data.clone();
        bad_gear["ships"][0]["passengers"][0]["file"]["worn"]["back"]["count"] =
            serde_json::json!(2);
        std::fs::write(broken.join("flights.json5"), bad_gear.to_string()).unwrap();
        assert!(Flights::open(Some(&broken), defaria_core::content::fixture(), &registry).is_err());
        let mut smaller = data.clone();
        let blocks = smaller["ships"][0]["blocks"].as_array_mut().unwrap();
        let crate_block = blocks
            .iter_mut()
            .find(|b| !b["parts"]["slots"]["value"]["items"].is_null())
            .unwrap();
        crate_block["parts"]["slots"]["value"]["items"]
            .as_array_mut()
            .unwrap()
            .pop();
        std::fs::write(broken.join("flights.json5"), smaller.to_string()).unwrap();
        assert!(
            Flights::open(Some(&broken), defaria_core::content::fixture(), &registry).is_ok(),
            "adding empty slots preserves the saved stacks"
        );
        let mut changed = data.clone();
        changed["ships"][0]["passengers"][0]["file"]["inventory"][0]["fluid"] =
            serde_json::json!({"fluid":"fixture:water","amount":1000});
        std::fs::write(broken.join("flights.json5"), changed.to_string()).unwrap();
        assert!(Flights::open(Some(&broken), defaria_core::content::fixture(), &registry).is_err());
        let mut changed = data.clone();
        let slots = changed["ships"][0]["blocks"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|b| !b["parts"]["slots"].is_null())
            .unwrap();
        slots["parts"]["slots"]["version"] = serde_json::json!(999);
        std::fs::write(broken.join("flights.json5"), changed.to_string()).unwrap();
        assert!(Flights::open(Some(&broken), defaria_core::content::fixture(), &registry).is_err());
        // Its cables are between its own blocks, and a flight from before
        // they were kept has none.
        for (cables, opens) in [
            (serde_json::json!([[[0, 0, 0], [99, 0, 0]]]), false),
            (serde_json::Value::Null, true),
        ] {
            let mut changed = data.clone();
            let ship = changed["ships"][0].as_object_mut().unwrap();
            assert_eq!(ship["cables"].as_array().unwrap().len(), 1);
            match cables.is_null() {
                true => ship.remove("cables"),
                false => ship.insert("cables".into(), cables),
            };
            std::fs::write(broken.join("flights.json5"), changed.to_string()).unwrap();
            let log = Flights::open(Some(&broken), defaria_core::content::fixture(), &registry);
            assert_eq!(log.is_ok(), opens);
        }
        data["ships"][0]["blocks"][1]["offset"] = data["ships"][0]["blocks"][0]["offset"].clone();
        std::fs::write(broken.join("flights.json5"), data.to_string()).unwrap();
        assert!(Flights::open(Some(&broken), defaria_core::content::fixture(), &registry).is_err());
        // A returning passenger's old file must not start another planet
        // after the world has already refused this flight.
        let passenger = &data["ships"][0]["passengers"][0];
        let id = serde_json::from_value(passenger["id"].clone()).unwrap();
        let path = defaria_server::save::player::path(&broken, id);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, passenger["file"].to_string()).unwrap();
        let mut planets = crate::planets::Planets::start(Box::new(move |app, planet| {
            assert!(planet.is_none());
            app.insert_resource(defaria_core::content::fixture().clone())
                .insert_resource(WorldFolder(broken.clone()))
                .init_resource::<Incoming>();
        }));
        assert!(planets.refused().is_some());
        let (_client, link) = link();
        planets.join(Joining {
            id,
            link,
            name: "Returning".into(),
            in_process: true,
        });
        assert!(planets.first().world().resource::<Incoming>().0.is_empty());
        for _ in 0..2 {
            let mut app = test_game(Script::parse("wait 2").unwrap());
            app.insert_resource(WorldFolder(folder.clone()))
                .insert_resource(DataFolder(folder.with_extension("data")));
            settle(&mut app);
            arrive(&mut app);
            let pos = landed_tank(&mut app);
            let world = server(&mut app);
            assert_eq!(
                cables(world, pos),
                strung,
                "the cables it left with, and no others"
            );
            let storage = world
                .get::<Slots>(machine(world, pos + CRATE - TANK))
                .unwrap();
            assert_eq!(storage.total(), 5);
            assert_eq!(
                storage.0[0].slots[1].as_ref().unwrap().data.packed,
                nested.data.packed
            );
            let laid = world
                .get::<LaidItem>(machine(world, pos + laid_pos - TANK))
                .unwrap();
            assert_eq!(laid.stack.as_ref(), Some(&tool));
            let worn = world
                .query_filtered::<&Worn, With<Connection>>()
                .single(world)
                .unwrap();
            assert_eq!(worn.0["back"].item, satchel.item);
            let landed = roof + pos - TANK;
            world
                .run_system_once(
                    move |v: Voxels,
                          map: Res<ChunkMap>,
                          ticks: Query<&ScheduledTicks>,
                          time: Res<WorldTime>| {
                        assert_eq!(v.damage(landed), [12345, 0]);
                        let (coord, local) = ChunkCoord::split(landed);
                        let due = ticks
                            .get(map.get(coord).unwrap())
                            .unwrap()
                            .get(local)
                            .unwrap()
                            .due;
                        assert!((90000..=100000).contains(&(due - time.ticks)));
                    },
                )
                .unwrap();
            let stone = world
                .resource::<Content>()
                .default_item("fixture:stone")
                .unwrap();
            assert_eq!(
                world
                    .query_filtered::<&Inventory, With<Connection>>()
                    .single(world)
                    .unwrap()
                    .count(stone),
                7
            );
            let tank = world.get::<Tanks>(machine(world, pos)).unwrap();
            assert!((11000..14000).contains(&tank.0[0].amount));
            app.world_mut().write_message(AppExit::Success);
            app.update();
            drop(app);
            assert!(
                Flights::open(Some(&folder), defaria_core::content::fixture(), &registry)
                    .unwrap()
                    .ships
                    .is_empty()
            );
        }
    }

    #[test]
    fn a_passengers_pack_closes_and_a_late_chunk_cant_redraw_the_ship() {
        use defaria_client::{
            inventory_screen::screen::InventoryScreen,
            net::{ChunkReceived, FromServer},
        };
        use defaria_core::{net::ServerMessage, world::ChunkCoord};
        let mut app = game();
        run_more(&mut app, "hold KeyE 1\nwait 4");
        let mut packs = app.world_mut().query::<&InventoryScreen>();
        assert!(packs.single(app.world()).is_ok());
        let tank = app
            .world_mut()
            .run_system_once(|v: Voxels| v.get(TANK).unwrap())
            .unwrap();
        assert!(!tank.is_air());
        app.world_mut()
            .write_message(FromServer(ServerMessage::LiftOff {
                control: Some(CONTROL),
                to: ROCKS.into(),
                seconds: 2.,
                visit: 1,
            }));
        app.update();
        assert!(packs.iter(app.world()).next().is_none());
        app.world_mut()
            .run_system_once(move |mut v: Voxels| {
                assert!(v.get(TANK).unwrap().is_air());
                v.set(TANK, tank);
            })
            .unwrap();
        app.world_mut()
            .write_message(ChunkReceived(ChunkCoord::split(TANK).0.0));
        app.update();
        app.world_mut()
            .run_system_once(|v: Voxels| assert!(v.get(TANK).unwrap().is_air()))
            .unwrap();
    }

    #[test]
    fn a_ships_glass_is_put_in_order_where_it_is_as_it_lifts_off() {
        use defaria_client::{
            meshing::{
                ChunkParts,
                draw_order::{LandCube, MovingCube},
            },
            net::FromServer,
        };
        use defaria_core::{net::ServerMessage, world::CHUNK_SIZE};
        let mut app = game();
        run_more(&mut app, "fill 64 74 88 64 74 88 glass\nwait 4");
        app.world_mut()
            .write_message(FromServer(ServerMessage::LiftOff {
                control: Some(CONTROL),
                to: ROCKS.into(),
                seconds: 2.,
                visit: 1,
            }));
        app.update();
        let mut moving = app
            .world_mut()
            .query::<(&ChildOf, &MovingCube, Has<LandCube>)>();
        let mut heights = Vec::new();
        for _ in 0..2 {
            run_more(&mut app, "wait 20");
            let world = app.world();
            let cubes: Vec<_> = moving.iter(world).collect();
            assert!(!cubes.is_empty(), "nothing orders the ship's glass");
            for (piece, cube, land) in &cubes {
                assert!(!land, "the ship's glass is ordered as land");
                let piece = piece.parent();
                assert!(world.get::<ChunkParts>(piece).is_some());
                // Where it's drawn this frame, not where it was before.
                let corner = world.get::<GlobalTransform>(piece).unwrap().translation();
                assert_eq!(cube.middle, corner + CHUNK_SIZE as f32 / 2.);
            }
            heights.push(cubes[0].1.whole.y);
        }
        assert!(heights[1] > heights[0], "it doesn't rise: {heights:?}");
    }

    /// The cables of a ship don't hang where it was as it lifts off; those
    /// it leaves behind do.
    #[test]
    fn a_ship_takes_its_cables_out_of_the_air() {
        use defaria_client::cables::{Hanging, Strung};
        let mut app = game();
        run_more(
            &mut app,
            "fill 62 76 88 62 76 88 power_pole\n\
             fill 66 76 88 66 76 88 power_pole\n\
             fill 58 70 84 58 76 84 power_pole\n\
             fill 66 70 82 66 76 82 power_pole\n\
             put 64 71 90 fluid 14 water\nwait 15",
        );
        let ends = |app: &App| -> Vec<[IVec3; 2]> {
            let strung = app.world().resource::<Strung>();
            let cables = strung.cables.iter();
            cables.map(|cable| cable.ends.map(|end| end.0)).collect()
        };
        let aboard = |ends: &[IVec3; 2]| ends.iter().any(|end| end.z == 88);
        // One between the two that stay, whatever else was strung.
        let [a, b] = [IVec3::new(58, 76, 84), IVec3::new(66, 76, 82)];
        let mut edits =
            server(&mut app).resource_mut::<defaria_server::network::spans::SpanEdits>();
        edits.string(a, b);
        run_more(&mut app, "wait 15");
        let before = ends(&app);
        assert!(before.iter().filter(|ends| aboard(ends)).count() > 1);
        assert!(!before.iter().all(aboard));
        launch(&mut app);
        run_more(&mut app, "wait 5");
        let left = ends(&app);
        assert!(!left.is_empty() && !left.iter().any(aboard), "{left:?}");
        let world = app.world_mut();
        let drawn = world.query::<&Hanging>().iter(world).count();
        assert_eq!(drawn, left.len());
    }

    /// The player's look can change mid-flight (a server putting them
    /// somewhere). The shot of the ship stays where it was.
    #[test]
    fn turning_the_player_mid_flight_doesnt_turn_the_shot() {
        use defaria_client::{fly_camera::FlyCamera, net::FromServer};
        use defaria_core::{
            net::ServerMessage,
            player::{LocalPlayer, Look},
        };
        let mut app = game();
        app.world_mut()
            .write_message(FromServer(ServerMessage::LiftOff {
                control: Some(CONTROL),
                to: ROCKS.into(),
                seconds: 2.,
                visit: 1,
            }));
        run_more(&mut app, "wait 10");
        let mut cameras = app
            .world_mut()
            .query_filtered::<&GlobalTransform, With<FlyCamera>>();
        let before = cameras.single(app.world()).unwrap().rotation();
        let mut looks = app
            .world_mut()
            .query_filtered::<&mut Look, With<LocalPlayer>>();
        looks.single_mut(app.world_mut()).unwrap().yaw += 2.;
        app.update();
        let after = cameras.single(app.world()).unwrap().rotation();
        let turned = before.angle_between(after);
        assert!(turned < 0.1, "the shot turned by {turned}");
    }

    #[test]
    fn another_pilot_can_launch_while_the_passenger_is_still_loading() {
        use defaria_client::{net::FromServer, ui::UiScreen};
        use defaria_core::net::ServerMessage;
        let mut app = game();
        let flight = |visit| {
            FromServer(ServerMessage::LiftOff {
                control: None,
                to: ROCKS.into(),
                seconds: 2.,
                visit,
            })
        };
        app.world_mut().write_message(flight(1));
        app.update();
        for visit in [2, 3] {
            app.world_mut().write_message(flight(visit));
        }
        app.world_mut()
            .write_message(FromServer(ServerMessage::LandingBlocked {
                visit: 3,
                suggested: IVec3::ZERO,
                aim: IVec3::ONE,
            }));
        app.update();
        let mut screens = app.world_mut().query::<&UiScreen>();
        assert_eq!(screens.iter(app.world()).count(), 1);
        assert!(text_shown(
            &mut app,
            "Landing blocked near 1 1 1. Waiting for room or a new site."
        ));
    }

    #[test]
    fn packing_errors_leave_the_ship_intact() {
        use defaria_server::ship::flight::{self, Request};
        let mut app = game();
        let pilot = empty_pack(&mut app);
        run_more(
            &mut app,
            "fill 64 76 88 65 76 88 pipe\nput 64 71 90 fluid 14 water\nwait 4\nhold MouseRight 1\nwait 6",
        );
        let world = server(&mut app);
        let request = Request {
            pilot,
            control: CONTROL,
            to: ROCKS.into(),
            aim: IVec3::new(64, 33, 92),
        };
        let try_launch = |world: &mut World| {
            let ready = flight::check(world, &request).unwrap();
            let reason = flight::launch(world, &request, ready).err().unwrap();
            assert_eq!(
                world.get::<Tanks>(machine(world, TANK)).unwrap().0[0].amount,
                16000
            );
            assert!(world.get::<Connection>(pilot).is_some());
            reason
        };
        let tank = machine(world, TANK);
        let ready = flight::check(world, &request).unwrap();
        world.get_mut::<Tanks>(tank).unwrap().0[0].amount = u64::MAX;
        assert!(
            flight::launch(world, &request, ready)
                .err()
                .unwrap()
                .contains("more than can be saved")
        );
        assert_eq!(world.get::<Tanks>(tank).unwrap().0[0].amount, u64::MAX);
        assert!(world.get::<Connection>(pilot).is_some());
        world.get_mut::<Tanks>(tank).unwrap().0[0].amount = 16000;
        let ready = flight::check(world, &request).unwrap();
        let net = world.resource::<Networks>().at(PIPE).unwrap();
        let too_much = i64::MAX as u64 + 1;
        world
            .resource_mut::<NetworkMap<FluidNet>>()
            .get_mut(net)
            .add("fixture:water", too_much);
        assert!(
            flight::launch(world, &request, ready)
                .err()
                .unwrap()
                .contains("pipes hold more")
        );
        assert_eq!(
            world
                .resource_mut::<NetworkMap<FluidNet>>()
                .get_mut(net)
                .take("fixture:water", too_much),
            too_much
        );
        assert_eq!(world.get::<Tanks>(tank).unwrap().0[0].amount, 16000);
        // A stale tube item at a block that's no longer a tube.
        let item = world
            .resource::<Content>()
            .default_item("fixture:stone")
            .unwrap();
        let stale = world
            .spawn(Carried {
                tube: CRATE,
                behind: CRATE + IVec3::X,
                stack: ItemStack::new(item, 1),
                along: 1.,
                ahead: vec![],
                to: None,
            })
            .id();
        assert!(try_launch(world).contains("tubes"));
        assert!(world.despawn(stale));
        let feet = world.get::<Body>(pilot).unwrap().position;
        world
            .get_mut::<Body>(pilot)
            .unwrap()
            .teleport(feet + bevy::math::DVec3::X * 100.);
        assert!(
            flight::check(world, &request)
                .err()
                .unwrap()
                .contains("Stay by")
        );
        world.get_mut::<Body>(pilot).unwrap().teleport(feet);
        run_more(&mut app, "fill 64 71 91 64 71 91 wire[on=down]\nwait 6");
        assert!(try_launch(server(&mut app)).contains("launch pad"));
    }

    #[test]
    fn a_late_machine_change_travels_before_the_next_save_pass() {
        use defaria_server::ship::flight::{self, Request};
        let mut app = game();
        let pilot = empty_pack(&mut app);
        run_more(
            &mut app,
            "put 64 71 90 fluid 14 water\nwait 3\nhold MouseRight 1\nwait 6",
        );
        let world = server(&mut app);
        let request = Request {
            pilot,
            control: CONTROL,
            to: ROCKS.into(),
            aim: IVec3::new(64, 33, 92),
        };
        // As a script can do after the saved parts were updated this frame.
        let item = world
            .resource::<Content>()
            .default_item("fixture:stone")
            .unwrap();
        let storage = machine(world, CRATE);
        world.get_mut::<Slots>(storage).unwrap().0[0].slots[0] = Some(ItemStack::new(item, 6));
        let ready = flight::check(world, &request).unwrap();
        let ship = flight::launch(world, &request, ready).unwrap();
        world.resource_mut::<Flights>().ships.push(ship);
        arrive(&mut app);
        let pos = landed_tank(&mut app) + CRATE - TANK;
        let world = server(&mut app);
        assert_eq!(world.get::<Slots>(machine(world, pos)).unwrap().total(), 6);
    }

    #[test]
    fn a_ship_neither_leaves_nor_lands_where_changes_wont_save() {
        use defaria_server::{save::region, streaming::WorldSource};
        for source in [true, false] {
            let folder = temp_folder("ship-read-only");
            let planet = if source {
                &defaria_core::content::fixture().planets[0].id
            } else {
                ROCKS
            };
            let regions = defaria_core::save::planet_folder(&folder, planet).join("regions");
            std::fs::create_dir_all(&regions).unwrap();
            let path = regions.join(region::file_name(IVec3::ZERO));
            let newer = [
                b"DFRG".as_slice(),
                &(region::REGION_FORMAT + 1).to_le_bytes(),
            ]
            .concat();
            std::fs::write(&path, &newer).unwrap();
            let mut app = game_at(Some(&folder));
            run_more(
                &mut app,
                "put 64 71 90 fluid 14 water\nwait 3\nhold MouseRight 1\nwait 8",
            );
            let button = button_at(&mut app, "Launch");
            click(&mut app, button);
            let reason = if source {
                "launch site can't be saved"
            } else {
                "No safe landing"
            };
            wait_for(&mut app, |app| {
                app.world()
                    .resource::<defaria_client::chat::ChatLog>()
                    .lines
                    .iter()
                    .any(|(line, _)| line.text.contains(reason))
            });
            let world = server(&mut app);
            assert_eq!(
                world
                    .resource::<WorldSource>()
                    .folder
                    .as_ref()
                    .unwrap()
                    .join("regions")
                    == regions,
                source
            );
            assert!(world.resource::<Flights>().ships.is_empty());
            assert_eq!(
                world.get::<Tanks>(machine(world, TANK)).unwrap().0[0].amount,
                16000
            );
            app.world_mut().write_message(AppExit::Success);
            app.update();
            drop(app);
            assert_eq!(std::fs::read(path).unwrap(), newer);
        }
    }

    #[test]
    fn opening_the_hull_while_the_site_loads_cancels_launch() {
        let mut app = game();
        run_more(
            &mut app,
            "put 64 71 90 fluid 14 water\nwait 2\nhold MouseRight 1\nwait 8",
        );
        app.world_mut()
            .write_message(ToServer(ClientMessage::Launch {
                control: CONTROL,
                to: ROCKS.into(),
                aim: IVec3::new(64, 33, 92),
            }));
        wait_for(&mut app, |app| {
            app.world()
                .non_send::<crate::IntegratedServer>()
                .planets()
                .unwrap()
                .app(ROCKS)
                .is_some()
        });
        server(&mut app)
            .run_system_once(|mut v: Voxels| {
                assert!(v.set(
                    IVec3::new(62, 74, 90),
                    defaria_core::content::BlockState::AIR
                ))
            })
            .unwrap();
        wait_for(&mut app, |app| {
            app.world()
                .resource::<defaria_client::chat::ChatLog>()
                .lines
                .iter()
                .any(|(line, _)| line.text.contains("Ship not ready"))
        });
        let world = server(&mut app);
        assert!(world.resource::<Flights>().ships.is_empty());
        assert_eq!(
            world.get::<Tanks>(machine(world, TANK)).unwrap().0[0].amount,
            16000
        );
    }

    #[test]
    fn impossible_site_leaves_the_ship_and_fuel_alone() {
        let mut app = game();
        run_more(
            &mut app,
            "put 64 71 90 fluid 14 water\nwait 2\nhold MouseRight 1\nwait 8",
        );
        app.world_mut()
            .write_message(ToServer(ClientMessage::Launch {
                control: CONTROL,
                to: ROCKS.into(),
                aim: IVec3::new(0, 2000, 0),
            }));
        wait_for(&mut app, |app| {
            app.world()
                .resource::<defaria_client::chat::ChatLog>()
                .lines
                .iter()
                .any(|(line, _)| line.text.contains("No safe landing"))
        });
        let world = server(&mut app);
        assert!(world.resource::<Flights>().ships.is_empty());
        assert_eq!(
            world.get::<Tanks>(machine(world, TANK)).unwrap().0[0].amount,
            16000
        );
        assert!(is_open(&mut app));
    }

    #[test]
    fn sample_ship_flies_from_the_yard_with_the_starting_pack() {
        let mut app = test_game(Script::parse("mods trial-mods\nwait 2").unwrap());
        settle(&mut app);
        run_more(&mut app, "wait 1\nplanet ship:yard\nwait 5\nsettle");
        let start = defaria_core::player::start_pose().0.floor().as_ivec3().xz();
        let terrain = server_world(&app)
            .resource::<WorldSource>()
            .terrain
            .clone()
            .unwrap();
        let yards = terrain.structures(start - 100, start + 100);
        let yard = yards
            .iter()
            .min_by_key(|yard| (yard.min + yard.size / 2).xz().distance_squared(start))
            .unwrap();
        let at = yard.min + IVec3::new(2, 1, 7);
        run_more(
            &mut app,
            &format!(
                "camera {}.5 {}.7 {}.9 0 -80\nsettle\nwait 5\nhold MouseLeft 1\nwait 2\nhold MouseRight 1\nwait 22",
                at.x,
                at.y + 2,
                at.z
            ),
        );
        // Keep the selection visible even while the pilot is typing a point.
        let field = bounds_of::<defaria_client::ui::TextField>(&mut app)[0];
        click(&mut app, field);
        run_more(&mut app, "type 6\nwait 3");
        let next = button_at(&mut app, "Next planet");
        click(&mut app, next);
        assert!(text_shown(&mut app, "Eshara\nEnter three whole numbers"));
        click(&mut app, field);
        run_more(&mut app, "hold End 1\nhold Backspace 1\nwait 3");
        let launch = button_at(&mut app, "Launch");
        click(&mut app, launch);
        wait_for(&mut app, |app| {
            app.world().resource::<Content>().planet().unwrap().id == "defaria:near"
        });
        run_more(&mut app, "wait 10\nsettle");
        let pos = landed_tank(&mut app);
        let world = server(&mut app);
        let tank = world.get::<Tanks>(machine(world, pos)).unwrap();
        assert!((1..16000).contains(&tank.0[0].amount));
        let player = world
            .query_filtered::<&Body, With<Connection>>()
            .single(world)
            .unwrap();
        assert_eq!(
            player.position.floor().as_ivec3(),
            pos + IVec3::new(1, 2, 1)
        );
        let visit = app.world().resource::<defaria_client::net::PlanetVisit>();
        assert_eq!((visit.planet, visit.chunks), (Some(2), Some(2)));
        assert!(
            app.world()
                .resource::<defaria_core::streaming::StreamingStatus>()
                .settled
        );
    }

    #[test]
    fn blocked_during_flight_can_retarget_between_two_enclosed_decks() {
        use bevy::math::DVec3;
        let mut app = game();
        run_more(&mut app, "put 64 71 90 fluid 14 water\nwait 3");
        let pilot = empty_pack(&mut app);
        let cost = server(&mut app)
            .run_system_once(move |ships: Ships, c: Res<Content>| {
                defaria_core::ship::fuel_litres(
                    trips(&c, &ships.report(&c, CONTROL, pilot).stats.unwrap())[0].fuel,
                )
            })
            .unwrap();
        launch(&mut app);
        {
            let mut server = app.world_mut().non_send_mut::<crate::IntegratedServer>();
            let world = server.planet_mut(ROCKS).unwrap().world_mut();
            // The whole search area has become occupied after the preflight check.
            world.spawn(Body::new(DVec3::new(64., 0., 92.), DVec3::splat(64.), 0.));
        }
        run_more(&mut app, "wait 150");
        assert_eq!(server_world(&app).resource::<Flights>().ships.len(), 1);
        assert!(text_shown(
            &mut app,
            "Landing blocked near 64 33 92. Waiting for room or a new site."
        ));
        run_more(&mut app, "hold Escape 1\nwait 3");
        assert!(app.world().resource::<defaria_client::pause::Paused>().0);
        let time = server_world(&app).resource::<Flights>().ships[0].remaining;
        run_more(&mut app, "wait 8");
        assert_eq!(
            server_world(&app).resource::<Flights>().ships[0].remaining,
            time
        );
        run_more(&mut app, "hold Escape 1\nwait 3");
        assert!(!app.world().resource::<defaria_client::pause::Paused>().0);
        // The first (impossible) landing point and the next have no
        // overlap. Load a real patch high above the terrain and enclose it.
        let aim = IVec3::new(64, 2048, 92);
        let site = defaria_server::ship::Site::new(aim, 4, &[IVec3::ZERO, IVec3::splat(5)]).0;
        let loaders = app
            .world_mut()
            .non_send_mut::<crate::IntegratedServer>()
            .planet_mut(ROCKS)
            .map(|p| site.load(p.world_mut()))
            .unwrap();
        wait_for(&mut app, |app| {
            site.loaded(
                app.world()
                    .non_send::<crate::IntegratedServer>()
                    .planets()
                    .unwrap()
                    .app(ROCKS)
                    .unwrap()
                    .world(),
            )
        });
        {
            let mut server = app.world_mut().non_send_mut::<crate::IntegratedServer>();
            let world = server.planet_mut(ROCKS).unwrap().world_mut();
            world
                .run_system_once(move |mut voxels: Voxels, c: Res<Content>| {
                    let stone = c.default_state("fixture:stone").unwrap();
                    for y in [-1, 5, 11] {
                        for x in -3..=3 {
                            for z in -3..=3 {
                                voxels.set(aim + IVec3::new(x, y, z), stone);
                            }
                        }
                    }
                })
                .unwrap();
            for entity in loaders {
                world.despawn(entity);
            }
        }
        let field = bounds_of::<defaria_client::ui::TextField>(&mut app)[0];
        click(&mut app, field);
        run_more(&mut app, "type 64 2048 92\nwait 3");
        let retry = button_at(&mut app, "Try this site");
        click(&mut app, retry);
        arrive(&mut app);
        assert_eq!(landed_tank(&mut app), aim);
        let world = server(&mut app);
        assert_eq!(
            world.get::<Tanks>(machine(world, aim)).unwrap().0[0].amount,
            16000 - cost
        );
        world
            .run_system_once(move |v: Voxels, c: Res<Content>| {
                for y in [-1, 5, 11] {
                    assert_eq!(v.get(aim + IVec3::Y * y), c.default_state("fixture:stone"));
                }
            })
            .unwrap();
    }
}
