//! What shows the waypoints ([`super::waypoints`]) and the player's
//! gravestones ([`super::graves`]): a small diamond of each one's colour,
//! on the maps ([`OnMap`], the minimap keeping those off it at its edge)
//! and over the place itself in the world, with how far it is and, near
//! the crosshair, its name.
//!
//! The map screen shows every one, those hidden faint, so they can be
//! found and shown again; a setting turns the rest off.

use bevy::{prelude::*, transform::helper::TransformHelper};
use defaria_core::content::Content;

use super::{
    draw::{HeldAtEdge, MapView, OnMap},
    graves::Graves,
    minimap::Minimap,
    screen::MapCanvas,
    waypoint_editor::edit_on_click,
    waypoints::{WaypointId, Waypoints},
};
use crate::{fly_camera::EyeView, settings::PlayerSettings, ui::UiTheme};

/// How wide a marker is before it's turned on its corner, in logical
/// pixels.
const SIZE: f32 = 8.0;
/// How wide the area around a marker is that can be clicked.
const CLICK_SIZE: f32 = 20.0;
/// How tall each line of the text under a marker is, and how far under its
/// middle the first starts.
const LINE: f32 = 26.0;
const UNDER: f32 = 10.0;
/// How wide the text under a marker may get.
const TEXT_WIDTH: f32 = 240.0;
/// How far from the crosshair a marker in the world says its name, in
/// logical pixels.
const NAMED_WITHIN: f32 = 60.0;
/// How near the player a marker in the world goes, in blocks, so it isn't
/// in their face at the place itself.
const NEAREST: f32 = 4.0;
/// How see-through a hidden waypoint's marker is on the map screen.
const HIDDEN_ALPHA: f32 = 0.45;

/// What shows a waypoint or a gravestone somewhere.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct Marker;

/// A marker over its place in the world.
#[derive(Component, Reflect, Debug, Clone, Copy)]
#[reflect(Component)]
pub struct InWorld {
    /// Where it is: the middle of the top of its block.
    pub at: bevy::math::DVec3,
    name: Entity,
    distance: Entity,
}

/// The HUD's layer of markers in the world.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct WorldMarkers;

pub fn spawn_world_markers(mut commands: Commands) {
    commands.spawn((
        Name::new("Waypoints in the world"),
        WorldMarkers,
        Node {
            position_type: PositionType::Absolute,
            width: percent(100),
            height: percent(100),
            overflow: Overflow::clip(),
            ..default()
        },
        // Under the rest of the HUD.
        GlobalZIndex(-2),
        Pickable::IGNORE,
    ));
}

/// A node with no size, put wherever the marker's middle goes.
fn at_a_point() -> impl Bundle {
    (
        Node {
            position_type: PositionType::Absolute,
            left: px(0),
            top: px(0),
            width: px(0),
            height: px(0),
            ..default()
        },
        UiTransform::IDENTITY,
        Pickable::IGNORE,
    )
}

/// A square `size` wide around the middle of a marker.
fn around_the_middle(size: f32) -> Node {
    Node {
        position_type: PositionType::Absolute,
        left: px(-size / 2.0),
        top: px(-size / 2.0),
        width: px(size),
        height: px(size),
        align_items: AlignItems::Center,
        justify_content: JustifyContent::Center,
        ..default()
    }
}

fn diamond(color: Color) -> impl Bundle {
    let edge = Color::BLACK.with_alpha(color.alpha());
    (
        Node {
            width: px(SIZE),
            height: px(SIZE),
            border: UiRect::all(px(1)),
            ..default()
        },
        UiTransform::from_rotation(Rot2::FRAC_PI_4),
        BackgroundColor(color),
        BorderColor::all(edge),
        Pickable::IGNORE,
    )
}

/// A line of text centred under the middle of a marker, the `line`th from
/// the top.
fn text_under(theme: &UiTheme, text: String, color: Color, line: f32) -> impl Bundle {
    (
        Node {
            position_type: PositionType::Absolute,
            left: px(-TEXT_WIDTH / 2.0),
            top: px(UNDER + line * LINE),
            width: px(TEXT_WIDTH),
            justify_content: JustifyContent::Center,
            ..default()
        },
        Pickable::IGNORE,
        // Dark behind it, whatever it's over.
        children![(
            Text::new(text),
            theme.text_font(),
            TextColor(color),
            Node {
                padding: UiRect::axes(px(8), px(1)),
                border_radius: BorderRadius::MAX,
                ..default()
            },
            BackgroundColor(theme.pod.with_alpha(theme.pod.alpha() * color.alpha())),
            Pickable::IGNORE,
        )],
    )
}

/// What a marker shows: a waypoint, or one of the player's gravestones.
struct Mark {
    /// The waypoint, which can be clicked to change it.
    waypoint: Option<WaypointId>,
    name: String,
    block: IVec3,
    color: Color,
    shown: bool,
}

impl Mark {
    /// The middle of the top of its block.
    fn place(&self) -> bevy::math::DVec3 {
        self.block.as_dvec3() + bevy::math::DVec3::new(0.5, 1.0, 0.5)
    }
}

/// Everything marked on the planet: gravestones last, over the rest.
fn marks(
    theme: &UiTheme,
    waypoints: &Waypoints,
    graves: &Graves,
    content: Option<&Content>,
) -> Vec<Mark> {
    let waypoints = waypoints.iter().map(|(id, waypoint)| Mark {
        waypoint: Some(id),
        name: waypoint.name.clone(),
        block: waypoint.block(),
        color: theme.waypoint_color(waypoint.color),
        shown: waypoint.shown,
    });
    // Called what the planet's own is.
    let called = content
        .and_then(|content| Some(content.state(content.grave()?).name.clone()))
        .unwrap_or_default();
    let graves = graves.0.iter().map(|&block| Mark {
        waypoint: None,
        name: called.clone(),
        block,
        color: theme.grave,
        shown: true,
    });
    waypoints.chain(graves).collect()
}

/// Makes the markers again whenever what they show changes, the setting
/// does or a map opens.
pub fn make_markers(
    mut commands: Commands,
    theme: Res<UiTheme>,
    (waypoints, graves): (Res<Waypoints>, Res<Graves>),
    content: Option<Res<Content>>,
    settings: Res<PlayerSettings>,
    mut last_shown: Local<bool>,
    opened: Query<(), Added<MapView>>,
    maps: Query<(Entity, Has<Minimap>, Has<MapCanvas>), With<MapView>>,
    worlds: Query<Entity, With<WorldMarkers>>,
    old: Query<Entity, With<Marker>>,
) {
    let shown = settings.0.show_waypoints;
    let changed = waypoints.is_changed() || graves.is_changed();
    if !changed && *last_shown == shown && opened.is_empty() {
        return;
    }
    *last_shown = shown;
    for marker in &old {
        commands.entity(marker).try_despawn();
    }
    for mark in marks(&theme, &waypoints, &graves, content.as_deref()) {
        for (map, minimap, canvas) in &maps {
            if minimap && shown && mark.shown {
                on_the_minimap(&mut commands, map, &mark);
            } else if canvas {
                on_the_map(&mut commands, map, &theme, &mark);
            }
        }
        if shown && mark.shown {
            for world in &worlds {
                in_the_world(&mut commands, world, &theme, &mark);
            }
        }
    }
}

fn on_the_minimap(commands: &mut Commands, map: Entity, mark: &Mark) {
    commands.spawn((
        Marker,
        ChildOf(map),
        at_a_point(),
        OnMap(mark.place().xz()),
        HeldAtEdge(SIZE),
        children![(
            around_the_middle(SIZE),
            Pickable::IGNORE,
            children![diamond(mark.color)]
        )],
    ));
}

fn on_the_map(commands: &mut Commands, map: Entity, theme: &UiTheme, mark: &Mark) {
    let alpha = if mark.shown { 1.0 } else { HIDDEN_ALPHA };
    commands
        .spawn((
            Name::new(mark.name.clone()),
            Marker,
            ChildOf(map),
            at_a_point(),
            OnMap(mark.place().xz()),
        ))
        .with_children(|marker| {
            let mut area = marker.spawn((
                around_the_middle(CLICK_SIZE),
                children![diamond(mark.color.with_alpha(alpha))],
            ));
            match mark.waypoint {
                Some(id) => {
                    area.observe(edit_on_click(id));
                }
                None => {
                    area.insert(Pickable::IGNORE);
                }
            }
            let text = theme.text.with_alpha(alpha);
            marker.spawn(text_under(theme, mark.name.clone(), text, 0.0));
        });
}

fn in_the_world(commands: &mut Commands, world: Entity, theme: &UiTheme, mark: &Mark) {
    let name = commands
        .spawn(text_under(theme, mark.name.clone(), theme.text, 1.0))
        .id();
    let distance = commands
        .spawn(text_under(theme, String::new(), theme.text, 0.0))
        .id();
    commands
        .spawn((
            Name::new(mark.name.clone()),
            Marker,
            ChildOf(world),
            at_a_point(),
            // Until it's been put where it goes.
            Visibility::Hidden,
            InWorld {
                at: mark.place(),
                name,
                distance,
            },
            children![(
                around_the_middle(SIZE),
                Pickable::IGNORE,
                children![diamond(mark.color)]
            )],
        ))
        .add_children(&[name, distance]);
}

/// How a distance in blocks reads: `85 m`, or `1.2 km`.
fn distance_text(blocks: f32) -> String {
    match blocks.round() as u32 {
        blocks @ ..1000 => format!("{blocks} m"),
        _ => format!("{:.1} km", blocks / 1000.0),
    }
}

/// `at`, in the UI's pixels, moved to the nearest of the screen's own, of
/// which there are `scale` to each.
fn whole_pixels(at: Vec2, scale: f32) -> Vec2 {
    (at * scale).round() / scale
}

/// Puts the markers in the world over their places as the camera sees them
/// this frame.
pub fn place_in_the_world(
    origin: crate::origin::Origin,
    cameras: Query<(Entity, &Camera), With<EyeView>>,
    transforms: TransformHelper,
    scale: Res<UiScale>,
    mut markers: Query<(&InWorld, &mut UiTransform, &mut Visibility)>,
    children: Query<&Children>,
    mut texts: Query<&mut Text>,
    mut visible: Query<&mut Visibility, Without<InWorld>>,
) {
    if markers.is_empty() {
        return;
    }
    let Some((camera, view)) = (cameras.iter().next()).and_then(|(entity, camera)| {
        Some((camera, transforms.compute_global_transform(entity).ok()?))
    }) else {
        return;
    };
    let eye = view.translation();
    // The camera answers in the window's pixels, and nodes go by the UI's.
    let middle = camera.logical_viewport_size().unwrap_or_default() / scale.0 / 2.0;
    let screens = camera.target_scaling_factor().unwrap_or(1.0) * scale.0;
    for (marker, mut transform, mut visibility) in &mut markers {
        let at = origin.local(marker.at);
        let far = at.distance(eye);
        let seen = (far >= NEAREST)
            .then(|| camera.world_to_viewport(&view, at).ok())
            .flatten();
        let Some(at) = seen.map(|at| at / scale.0) else {
            visibility.set_if_neq(Visibility::Hidden);
            continue;
        };
        visibility.set_if_neq(Visibility::Inherited);
        // So its text stays sharp.
        let sharp = whole_pixels(at, screens);
        let translation = Val2::px(sharp.x, sharp.y);
        if transform.translation != translation {
            transform.translation = translation;
        }
        let named = if at.distance(middle) <= NAMED_WITHIN {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if let Ok(mut name) = visible.get_mut(marker.name) {
            name.set_if_neq(named);
        }
        let said = distance_text(far);
        let line = children
            .get(marker.distance)
            .ok()
            .and_then(|line| line.first());
        if let Some(mut text) = line.and_then(|&line| texts.get_mut(line).ok())
            && text.0 != said
        {
            text.0 = said;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A marker's on one of the screen's pixels where the interface has one
    /// and a half to each of its own, and as near its place as they go.
    #[test]
    fn markers_go_on_the_screens_pixels() {
        for (place, scale) in [(151.3, 1.5), (152.0, 1.5), (99.6, 1.0), (77.2, 3.0)] {
            let at = whole_pixels(Vec2::splat(place / scale), scale) * scale;
            assert!((at.x - place.round()).abs() < 1e-3, "{place}: {at}");
        }
    }

    #[test]
    fn distances_read_in_metres_then_kilometres() {
        for (blocks, text) in [
            (4.4, "4 m"),
            (999.4, "999 m"),
            (999.6, "1.0 km"),
            (12_340.0, "12.3 km"),
        ] {
            assert_eq!(distance_text(blocks), text);
        }
    }
}
