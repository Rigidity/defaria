//! The map screen: the whole map, to look over, from edge to edge of the
//! window, with its title and the button to close it at the top, as a menu's
//! frame has them, and the rest in pods along the bottom.
//!
//! - M opens it where the player is, and closes it (Escape does too).
//! - Dragging moves it, as do the player's movement keys and the arrows
//!   while they're held, and the wheel zooms about the pointer, a step at
//!   a time, as the buttons do about the middle.
//! - The pod at the bottom left says the coordinates of the block the pointer's over, and
//!   the height of the land there where it's been explored.
//! - Clicking a place marks it, and clicking a waypoint changes it
//!   ([`super::waypoint_editor`]).
//!
//! The world goes on while it's open, as with the other screens.

use bevy::{
    input::mouse::MouseScrollUnit,
    picking::events::{PointerClick, PointerDrag, PointerScroll},
    prelude::*,
};
use defaria_core::{net::ServerMessage, player::LocalPlayer, settings::Action};

use super::{
    draw::{MapView, OnMap, block_at},
    minimap::{ArrowImage, player_arrow},
    store::WorldMap,
    waypoint_editor::{WaypointEditor, mark_on_click},
};
use crate::{
    frame::{FrameTitle, dim_label, title_line},
    input::actions::Actions,
    net::FromServer,
    session::GameState,
    ui::{UiPointer, UiScreen, UiTheme, button, button_node},
};

/// The zooms there are, in logical pixels a block.
const ZOOMS: [f32; 6] = [0.25, 0.5, 1.0, 2.0, 4.0, 8.0];
/// How far a touchpad scrolls for a step of zoom, in logical pixels.
const SCROLL_STEP: f32 = 60.0;
/// How fast the keys move it, in logical pixels a second: at any zoom, as
/// fast to look at, and further over the land the more of it shows.
const KEYS_SPEED: f32 = 700.0;
/// The longest a frame counts for, in seconds, so a slow one doesn't jump.
const LONGEST_FRAME: f32 = 0.1;
/// How far down the line is that the title and the button to close are on.
const TITLE_LINE: f32 = 36.0;
/// Between the pods and the window's edges, and how tall the pods are.
const POD_INSET: f32 = 16.0;
const POD_HEIGHT: f32 = 44.0;
/// How wide and tall a zoom button is.
const ZOOM_BUTTON: f32 = 32.0;

/// The map screen's root; despawning it closes it.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
#[require(UiScreen)]
pub struct MapScreen;

/// The part of the screen that shows the map.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct MapCanvas {
    /// How far the wheel's turned towards the next step of zoom, in steps.
    scrolled: f32,
    /// Whether the keys that move it have all been up since it opened: one
    /// still held from walking doesn't take it off the player.
    keys_let_go: bool,
}

/// A pod over the map: what's under it isn't what the pointer's on.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct MapPod;

/// The line in the bottom left pod saying where the pointer is.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct MapPointerText;

/// The zoom the screen was last at, kept while the game runs: a place in
/// [`ZOOMS`].
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct MapZoom(usize);

impl Default for MapZoom {
    fn default() -> Self {
        Self(3)
    }
}

/// `view` zoomed to `zoom`, with the block `offset` logical pixels from its
/// middle staying where it is.
fn zoomed(view: MapView, zoom: f32, offset: Vec2) -> MapView {
    let offset = offset.as_dvec2();
    let block = view.center + offset / f64::from(view.zoom);
    MapView {
        center: block - offset / f64::from(zoom),
        zoom,
    }
}

pub fn toggle_map(
    origin: crate::origin::Origin,
    mut commands: Commands,
    actions: Actions,
    open: Query<Entity, With<MapScreen>>,
    screens: Query<(), With<UiScreen>>,
    editing: Query<(), With<WaypointEditor>>,
    player: Option<Single<&Transform, With<LocalPlayer>>>,
    theme: Res<UiTheme>,
    zoom: Res<MapZoom>,
    arrow: Res<ArrowImage>,
) {
    // Not from under a waypoint being changed.
    if !actions.just_pressed(Action::Map) || !editing.is_empty() {
        return;
    }
    if let Some(screen) = open.iter().next() {
        // Escape may close it this frame too.
        commands.entity(screen).try_despawn();
        return;
    }
    if let Some(player) = player
        && screens.is_empty()
    {
        let view = MapView {
            center: origin.world(player.translation).xz(),
            zoom: ZOOMS[zoom.0],
        };
        let title = FrameTitle {
            name: "Map".into(),
            close: actions.binding(Action::Map).label(),
            ..default()
        };
        let keys = movement_keys(&actions);
        spawn_map_screen(&mut commands, &theme, &title, &keys, view, &arrow);
    }
}

/// A map of the last planet closes as the player comes to another, and so
/// does a waypoint being made on it.
pub fn close_on_another_planet(
    mut commands: Commands,
    mut messages: MessageReader<FromServer>,
    screens: Query<Entity, Or<(With<MapScreen>, With<WaypointEditor>)>>,
) {
    let arrived = (messages.read())
        .any(|FromServer(message)| matches!(message, ServerMessage::Planet { .. }));
    if arrived {
        for screen in &screens {
            commands.entity(screen).try_despawn();
        }
    }
}

/// A pod along the bottom of the map, with `left` and `right` as far as it
/// is from the window's sides.
fn pod(theme: &UiTheme, left: Val, right: Val) -> impl Bundle {
    (
        MapPod,
        Node {
            position_type: PositionType::Absolute,
            bottom: px(POD_INSET),
            left,
            right,
            height: px(POD_HEIGHT),
            padding: UiRect::horizontal(px(16)),
            column_gap: px(8),
            align_items: AlignItems::Center,
            border: UiRect::all(px(theme.panel_edge)),
            border_radius: BorderRadius::MAX,
            ..default()
        },
        BackgroundColor(theme.panel),
        BorderColor::all(theme.panel_border),
    )
}

fn spawn_map_screen(
    commands: &mut Commands,
    theme: &UiTheme,
    title: &FrameTitle,
    keys: &str,
    view: MapView,
    arrow: &ArrowImage,
) {
    commands
        .spawn((
            Name::new("Map"),
            MapScreen,
            DespawnOnExit(GameState::Playing),
            Node {
                position_type: PositionType::Absolute,
                width: percent(100),
                height: percent(100),
                ..default()
            },
            // Solid: none of the world shows where nothing's explored.
            BackgroundColor(theme.panel.with_alpha(1.0)),
        ))
        .with_children(|root| {
            root.spawn((
                Name::new("Map canvas"),
                MapCanvas::default(),
                view,
                Node {
                    position_type: PositionType::Absolute,
                    width: percent(100),
                    height: percent(100),
                    overflow: Overflow::clip(),
                    ..default()
                },
                children![(player_arrow(theme, arrow), OnMap(view.center))],
            ))
            .observe(drag_the_map)
            .observe(scroll_the_map)
            .observe(mark_on_click);
            // The rest is over the map, and in the pointer's way to it.
            root.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    top: px(TITLE_LINE),
                    left: px(0),
                    right: px(0),
                    ..default()
                },
                Pickable::IGNORE,
            ))
            .with_children(|line| title_line(line, theme, title));
            root.spawn((
                Name::new("Map pointer"),
                // Till the pointer's on the map.
                Visibility::Hidden,
                pod(theme, px(POD_INSET), auto()),
                children![(
                    MapPointerText,
                    Text::default(),
                    TextLayout::no_wrap(),
                    theme.text_font(),
                    TextColor(theme.text),
                )],
            ));
            root.spawn((Name::new("Map controls"), pod(theme, auto(), px(POD_INSET))))
                .with_children(|row| {
                    row.spawn(dim_label(
                        theme,
                        format!("Click to mark a place, drag or {keys} to move, scroll to zoom"),
                    ));
                    let round = Node {
                        width: px(ZOOM_BUTTON),
                        height: px(ZOOM_BUTTON),
                        padding: UiRect::ZERO,
                        margin: UiRect::left(px(8)),
                        ..button_node(theme)
                    };
                    row.spawn((Name::new("Zoom out"), button(theme, "-")))
                        .insert(round.clone())
                        .observe(zoom_button(-1));
                    row.spawn((Name::new("Zoom in"), button(theme, "+")))
                        .insert(Node {
                            margin: UiRect::ZERO,
                            ..round
                        })
                        .observe(zoom_button(1));
                    row.spawn((Name::new("Centre on me"), button(theme, "Centre on me")))
                        .observe(centre_on_the_player);
                });
        });
}

/// The actions that move the map, each with the arrow that does too and
/// which way it goes: east, then south.
const KEYS: [(Action, KeyCode, Vec2); 4] = [
    (Action::Forward, KeyCode::ArrowUp, Vec2::NEG_Y),
    (Action::Left, KeyCode::ArrowLeft, Vec2::NEG_X),
    (Action::Back, KeyCode::ArrowDown, Vec2::Y),
    (Action::Right, KeyCode::ArrowRight, Vec2::X),
];

/// What the keys that move the map are called: "WASD", as they're bound, or
/// the arrows, where the player's own would take too long to say.
fn movement_keys(actions: &Actions) -> String {
    let labels = KEYS.map(|(action, ..)| actions.binding(action).label());
    if labels.iter().all(|label| label.chars().count() == 1) {
        labels.concat()
    } else {
        "arrow keys".to_owned()
    }
}

/// Moves the map while the player's movement keys, or the arrows, are held.
pub fn move_with_the_keys(
    time: Res<Time<Real>>,
    actions: Actions,
    keys: Res<ButtonInput<KeyCode>>,
    editing: Query<(), With<WaypointEditor>>,
    mut views: Query<(&mut MapView, &mut MapCanvas)>,
) {
    // Not under a waypoint being changed.
    if !editing.is_empty() {
        return;
    }
    for (mut view, mut canvas) in &mut views {
        let held = |&(action, arrow, _): &(Action, KeyCode, Vec2)| {
            actions.pressed(action) || keys.pressed(arrow)
        };
        if !canvas.keys_let_go {
            canvas.keys_let_go = !KEYS.iter().any(held);
            continue;
        }
        let way: Vec2 = KEYS.iter().filter(|key| held(key)).map(|key| key.2).sum();
        if way != Vec2::ZERO {
            let seconds = time.delta_secs().min(LONGEST_FRAME);
            let moved = way.normalize() * KEYS_SPEED * seconds / view.zoom;
            view.center += moved.as_dvec2();
        }
    }
}

fn drag_the_map(drag: On<PointerDrag>, scale: Res<UiScale>, mut views: Query<&mut MapView>) {
    if let Ok(mut view) = views.get_mut(drag.entity) {
        // The drag is in the window's pixels, and the zoom in the UI's.
        let moved = drag.delta.as_dvec2() / f64::from(scale.0 * view.zoom);
        view.center -= moved;
    }
}

/// Zooms `view` by `steps` about `offset` from its middle.
fn step_zoom(view: &mut MapView, zoom: &mut MapZoom, steps: i32, offset: Vec2) {
    let next = (zoom.0 as i32 + steps).clamp(0, ZOOMS.len() as i32 - 1) as usize;
    if next != zoom.0 {
        zoom.0 = next;
        *view = zoomed(*view, ZOOMS[next], offset);
    }
}

fn scroll_the_map(
    mut scroll: On<PointerScroll>,
    pointer: UiPointer,
    mut zoom: ResMut<MapZoom>,
    mut views: Query<(
        &mut MapView,
        &mut MapCanvas,
        &ComputedNode,
        &UiGlobalTransform,
    )>,
) {
    let Ok((mut view, mut canvas, node, at)) = views.get_mut(scroll.entity) else {
        return;
    };
    scroll.propagate(false);
    canvas.scrolled += match scroll.unit {
        MouseScrollUnit::Line => scroll.y,
        MouseScrollUnit::Pixel => scroll.y * node.inverse_scale_factor / SCROLL_STEP,
    };
    let steps = canvas.scrolled.trunc();
    canvas.scrolled -= steps;
    if steps != 0.0 {
        let offset = offset_in(node, at, pointer.position()).unwrap_or_default();
        step_zoom(&mut view, &mut zoom, steps as i32, offset);
    }
}

fn zoom_button(
    steps: i32,
) -> impl Fn(On<PointerClick>, ResMut<MapZoom>, Single<&mut MapView, With<MapCanvas>>) {
    move |click, mut zoom, mut view| {
        if click.button == PointerButton::Primary {
            step_zoom(&mut view, &mut zoom, steps, Vec2::ZERO);
        }
    }
}

fn centre_on_the_player(
    click: On<PointerClick>,
    origin: crate::origin::Origin,
    player: Single<&Transform, With<LocalPlayer>>,
    mut view: Single<&mut MapView, With<MapCanvas>>,
) {
    if click.button == PointerButton::Primary {
        view.center = origin.world(player.translation).xz();
    }
}

/// How far `pointer` is from the middle of a node, in logical pixels, if
/// it's over it.
pub fn offset_in(
    node: &ComputedNode,
    at: &UiGlobalTransform,
    pointer: Option<Vec2>,
) -> Option<Vec2> {
    let offset = pointer? - at.translation * node.inverse_scale_factor;
    let half = node.size() * node.inverse_scale_factor / 2.0;
    offset.abs().cmple(half).all().then_some(offset)
}

/// Says what's under the pointer. On a pod, it goes on saying what was
/// before.
pub fn say_where_the_pointer_is(
    pointer: UiPointer,
    map: Res<WorldMap>,
    canvases: Query<(&MapView, &ComputedNode, &UiGlobalTransform), With<MapCanvas>>,
    pods: Query<(&ComputedNode, &UiGlobalTransform), With<MapPod>>,
    mut texts: Query<(&mut Text, &ChildOf), With<MapPointerText>>,
    mut shown: Query<&mut Visibility>,
) {
    let Ok((view, node, at)) = canvases.single() else {
        return;
    };
    let pointer = pointer.position();
    if (pods.iter()).any(|(node, at)| offset_in(node, at, pointer).is_some()) {
        return;
    }
    let said = offset_in(node, at, pointer).map_or_else(String::new, |offset| {
        let block = block_at(view, offset).floor().as_ivec2();
        match map.top(block) {
            Some(top) => format!("X {}  Y {}  Z {}", block.x, top.height, block.y),
            None => format!("X {}  Z {}", block.x, block.y),
        }
    });
    for (mut text, pod) in &mut texts {
        if let Ok(mut pod) = shown.get_mut(pod.0) {
            pod.set_if_neq(if said.is_empty() {
                Visibility::Hidden
            } else {
                Visibility::Inherited
            });
        }
        if text.0 != said {
            text.0.clone_from(&said);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::PlayerSettings;
    use bevy::{math::DVec2, time::TimeUpdateStrategy};
    use defaria_core::settings::Binding;
    use std::time::Duration;

    /// An app with the map open at the start, its frames `millis` long.
    fn open(millis: u64) -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                millis,
            )))
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<PlayerSettings>()
            .add_systems(Update, move_with_the_keys);
        app.world_mut().spawn((MapCanvas::default(), VIEW));
        app.update();
        app
    }

    const VIEW: MapView = MapView {
        center: DVec2::ZERO,
        zoom: 2.0,
    };

    /// Where the map's middle is after `keys` are held for `frames`.
    fn held(app: &mut App, keys: &[KeyCode], frames: u32) -> DVec2 {
        let mut input = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        input.release_all();
        for &key in keys {
            input.press(key);
        }
        for _ in 0..frames {
            app.update();
        }
        let mut views = app.world_mut().query::<&MapView>();
        views.single(app.world()).unwrap().center
    }

    /// The keys move the map as fast whatever the frame rate, over more of
    /// the land zoomed out, and no faster diagonally.
    #[test]
    fn the_keys_move_the_map() {
        let half = f64::from(KEYS_SPEED) / 2.0;
        for (millis, frames) in [(5, 100), (50, 10)] {
            let mut app = open(millis);
            let north = held(&mut app, &[KeyCode::KeyW], frames);
            assert!(
                north.abs_diff_eq(DVec2::new(0.0, -half / 2.0), 0.01),
                "{north}"
            );
            let back = held(&mut app, &[KeyCode::ArrowDown], frames);
            assert!(back.abs_diff_eq(DVec2::ZERO, 0.01), "{back}");
            let mut views = app.world_mut().query::<&mut MapView>();
            views.single_mut(app.world_mut()).unwrap().zoom = 0.5;
            let east = held(&mut app, &[KeyCode::KeyD, KeyCode::KeyS], frames);
            assert!((east.length() - half * 2.0).abs() < 0.01, "{east}");
            assert!(east.x > 0.0 && east.y > 0.0, "{east}");
        }
        // Both ways at once is neither.
        let mut app = open(5);
        let still = held(&mut app, &[KeyCode::KeyA, KeyCode::ArrowRight], 9);
        assert_eq!(still, DVec2::ZERO);
    }

    /// They're the player's own keys, with the arrows always there.
    #[test]
    fn the_keys_are_the_players_own() {
        let mut app = open(50);
        let says = |app: &mut App| {
            app.world_mut()
                .run_system_cached(|actions: Actions| movement_keys(&actions))
                .unwrap()
        };
        assert_eq!(says(&mut app), "WASD");
        let mut settings = app.world_mut().resource_mut::<PlayerSettings>();
        let bindings = &mut settings.0.bindings;
        bindings.set(Action::Forward, Binding::Key(KeyCode::KeyZ));
        assert_eq!(says(&mut app), "ZASD");
        assert_eq!(held(&mut app, &[KeyCode::KeyW], 5), DVec2::ZERO);
        assert!(held(&mut app, &[KeyCode::KeyZ], 5).y < 0.0);
        assert!(held(&mut app, &[KeyCode::ArrowDown], 9).y > 0.0);
        let mut settings = app.world_mut().resource_mut::<PlayerSettings>();
        let bindings = &mut settings.0.bindings;
        bindings.set(Action::Forward, Binding::Mouse(MouseButton::Back));
        assert_eq!(says(&mut app), "arrow keys");
    }

    /// A key held from walking as the map opened waits to be let go, and
    /// none moves it under a waypoint being changed.
    #[test]
    fn keys_that_are_not_for_the_map_leave_it() {
        let mut app = open(50);
        let mut canvases = app.world_mut().query::<&mut MapCanvas>();
        canvases.single_mut(app.world_mut()).unwrap().keys_let_go = false;
        assert_eq!(held(&mut app, &[KeyCode::KeyW], 5), DVec2::ZERO);
        assert_eq!(held(&mut app, &[], 2), DVec2::ZERO);
        assert!(held(&mut app, &[KeyCode::KeyW], 5).y < 0.0);

        let mut app = open(50);
        app.world_mut().spawn(WaypointEditor::default());
        assert_eq!(held(&mut app, &[KeyCode::KeyW], 5), DVec2::ZERO);
    }

    /// Zooming keeps what's under the pointer there, in and out again.
    #[test]
    fn zooming_keeps_the_block_under_the_pointer() {
        let mut view = MapView {
            center: DVec2::new(100.0, -50.0),
            zoom: ZOOMS[3],
        };
        let mut zoom = MapZoom(3);
        let offset = Vec2::new(200.0, -80.0);
        let under = block_at(&view, offset);
        let start = view;
        step_zoom(&mut view, &mut zoom, 2, offset);
        assert_eq!(view.zoom, 8.0);
        assert!(block_at(&view, offset).abs_diff_eq(under, 1e-9));
        assert_ne!(view.center, start.center);
        step_zoom(&mut view, &mut zoom, -2, offset);
        assert_eq!(view, start);
        // No further than the last step, where it stays put.
        step_zoom(&mut view, &mut zoom, -99, offset);
        assert_eq!((view.zoom, zoom), (ZOOMS[0], MapZoom(0)));
        let furthest = view;
        step_zoom(&mut view, &mut zoom, -1, offset);
        assert_eq!(view, furthest);
    }
}
