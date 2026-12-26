//! The map screen: the whole map, to look over, from edge to edge of the
//! window with a bar along the bottom.
//!
//! - M opens it where the player is, and closes it (Escape does too).
//! - Dragging moves it, and the wheel zooms about the pointer, a step at
//!   a time, as the buttons do about the middle.
//! - The bar says the coordinates of the block the pointer's over, and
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
    input::actions::Actions,
    net::FromServer,
    session::GameState,
    ui::{UiPointer, UiScreen, UiTheme, button},
};

/// The zooms there are, in logical pixels a block.
const ZOOMS: [f32; 6] = [0.25, 0.5, 1.0, 2.0, 4.0, 8.0];
/// How far a touchpad scrolls for a step of zoom, in logical pixels.
const SCROLL_STEP: f32 = 60.0;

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
}

/// The bar along the bottom, over the map.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct MapBar;

/// The line in the bar saying where the pointer is.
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
            center: player.translation.xz().as_dvec2(),
            zoom: ZOOMS[zoom.0],
        };
        spawn_map_screen(&mut commands, &theme, view, &arrow);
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

fn spawn_map_screen(commands: &mut Commands, theme: &UiTheme, view: MapView, arrow: &ArrowImage) {
    let bar = Node {
        width: percent(100),
        align_items: AlignItems::Center,
        column_gap: px(10),
        padding: UiRect::all(px(theme.panel_padding)),
        border: UiRect::top(px(1)),
        ..default()
    };
    let text = |text: &str, color| (Text::new(text), theme.text_font(), TextColor(color));
    commands
        .spawn((
            Name::new("Map"),
            MapScreen,
            DespawnOnExit(GameState::Playing),
            Node {
                position_type: PositionType::Absolute,
                width: percent(100),
                height: percent(100),
                align_items: AlignItems::FlexEnd,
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
            // Over the map, and in the pointer's way to what's under it.
            root.spawn((
                Name::new("Map bar"),
                MapBar,
                bar,
                BackgroundColor(theme.panel),
                BorderColor::all(theme.panel_border),
            ))
            .with_children(|row| {
                row.spawn((MapPointerText, text("", theme.text)));
                row.spawn(Node {
                    flex_grow: 1.0,
                    ..default()
                });
                row.spawn(text(
                    "Click to mark a place, drag to move, scroll to zoom",
                    theme.text_dim,
                ));
                row.spawn((Name::new("Zoom out"), button(theme, "-")))
                    .observe(zoom_button(-1));
                row.spawn((Name::new("Zoom in"), button(theme, "+")))
                    .observe(zoom_button(1));
                row.spawn((Name::new("Centre on me"), button(theme, "Centre on me")))
                    .observe(centre_on_the_player);
            });
        });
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
    player: Single<&Transform, With<LocalPlayer>>,
    mut view: Single<&mut MapView, With<MapCanvas>>,
) {
    if click.button == PointerButton::Primary {
        view.center = player.translation.xz().as_dvec2();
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

/// Says what's under the pointer, unless that's the bar.
pub fn say_where_the_pointer_is(
    pointer: UiPointer,
    map: Res<WorldMap>,
    canvases: Query<(&MapView, &ComputedNode, &UiGlobalTransform), With<MapCanvas>>,
    bars: Query<(&ComputedNode, &UiGlobalTransform), With<MapBar>>,
    mut texts: Query<&mut Text, With<MapPointerText>>,
) {
    let Ok((view, node, at)) = canvases.single() else {
        return;
    };
    let pointer = pointer.position();
    let on_the_bar = (bars.iter()).any(|(node, at)| offset_in(node, at, pointer).is_some());
    let over = offset_in(node, at, pointer).filter(|_| !on_the_bar);
    let said = over.map_or_else(String::new, |offset| {
        let block = block_at(view, offset).floor().as_ivec2();
        match map.top(block) {
            Some(top) => format!("X {}  Y {}  Z {}", block.x, top.height, block.y),
            None => format!("X {}  Z {}", block.x, block.y),
        }
    });
    for mut text in &mut texts {
        if text.0 != said {
            text.0.clone_from(&said);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::math::DVec2;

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
