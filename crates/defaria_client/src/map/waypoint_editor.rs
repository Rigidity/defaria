//! Making a waypoint and changing one: a small screen with its name,
//! colour and whether it shows, opened by P for where the player stands,
//! by clicking a place on the map screen, or by clicking a waypoint there
//! to change or remove it. Nothing changes until it's saved.

use bevy::{
    input_focus::{FocusCause, InputFocus},
    picking::events::PointerClick,
    prelude::*,
};
use defaria_core::{physics::Body, player::LocalPlayer, settings::Action};

use super::{
    draw::{MapView, block_at},
    screen::{MapCanvas, offset_in},
    store::WorldMap,
    waypoints::{MAX_NAME, Waypoint, WaypointId, Waypoints},
};
use crate::{
    input::actions::Actions,
    readouts::feet_voxel,
    session::GameState,
    ui::{
        OverOtherScreens, PointerTravel, TextField, UiPointer, UiScreen, UiTheme, button,
        text_field::{TextFieldInput, text_field_holding},
    },
};

/// How wide the name's field is, in logical pixels.
const NAME_WIDTH: f32 = 300.0;
/// How wide a colour to pick is.
const SWATCH: f32 = 28.0;

/// The editor's root; despawning it closes it.
#[derive(Component, Reflect, Debug, Clone, Copy)]
#[reflect(Component)]
#[require(UiScreen, OverOtherScreens)]
pub struct WaypointEditor {
    /// The one being changed, if it isn't a new one.
    of: Option<WaypointId>,
    at: IVec3,
    color: u8,
    shown: bool,
}

/// A colour to pick, by its number.
#[derive(Component, Debug, Clone, Copy)]
pub struct Swatch(u8);

/// The button for whether it shows.
#[derive(Component, Debug, Clone, Copy)]
pub struct ShownButton;

fn shown_text(shown: bool) -> &'static str {
    if shown { "Shown: on" } else { "Shown: off" }
}

/// The marking key (P unless rebound) marks the block the player's feet
/// are in.
pub fn mark_where_the_player_is(
    mut commands: Commands,
    actions: Actions,
    theme: Res<UiTheme>,
    waypoints: Res<Waypoints>,
    player: Option<Single<&Body, With<LocalPlayer>>>,
) {
    if let Some(player) = player
        && actions.just_pressed(Action::Waypoint)
    {
        let at = feet_voxel(player.position).as_ivec3();
        open_for_new(&mut commands, &theme, &waypoints, at);
    }
}

/// Clicking the map (not dragging it) marks the block there, on the land
/// if it's been explored.
pub fn mark_on_click(
    click: On<PointerClick>,
    travel: Res<PointerTravel>,
    pointer: UiPointer,
    mut commands: Commands,
    theme: Res<UiTheme>,
    waypoints: Res<Waypoints>,
    map: Res<WorldMap>,
    player: Single<&Body, With<LocalPlayer>>,
    canvases: Query<(&MapView, &ComputedNode, &UiGlobalTransform), With<MapCanvas>>,
) {
    if click.button != PointerButton::Primary || !travel.is_click(click.button) {
        return;
    }
    let Ok((view, node, at)) = canvases.get(click.entity) else {
        return;
    };
    let Some(offset) = offset_in(node, at, pointer.position()) else {
        return;
    };
    let column = block_at(view, offset).floor().as_ivec2();
    let y = match map.top(column) {
        // Standing on it.
        Some(top) => i32::from(top.height) + 1,
        None => feet_voxel(player.position).y as i32,
    };
    let at = IVec3::new(column.x, y, column.y);
    open_for_new(&mut commands, &theme, &waypoints, at);
}

/// Clicking a waypoint on the map opens it.
pub fn edit_on_click(
    id: WaypointId,
) -> impl Fn(On<PointerClick>, Res<PointerTravel>, Commands, Res<UiTheme>, Res<Waypoints>) {
    move |mut click, travel, mut commands, theme, waypoints| {
        if click.button != PointerButton::Primary || !travel.is_click(click.button) {
            return;
        }
        click.propagate(false);
        if let Some(waypoint) = waypoints.get(id) {
            let free = waypoint.name.clone();
            open(&mut commands, &theme, Some(id), waypoint, free);
        }
    }
}

/// The colour after `last` of `colors`, which `last` may be past: the
/// file has whatever number it was given.
fn next_color(last: u8, colors: usize) -> u8 {
    ((usize::from(last) + 1) % colors.max(1)) as u8
}

fn open_for_new(commands: &mut Commands, theme: &UiTheme, waypoints: &Waypoints, at: IVec3) {
    let waypoint = Waypoint {
        name: String::new(),
        at: at.to_array(),
        // Each a different colour from the last.
        color: (waypoints.iter().last())
            .map_or(0, |(_, last)| next_color(last.color, theme.waypoints.len())),
        shown: true,
    };
    open(commands, theme, None, &waypoint, waypoints.free_name());
}

/// Opens the editor on `waypoint`, which is called `unnamed` if its name
/// is left empty.
fn open(
    commands: &mut Commands,
    theme: &UiTheme,
    of: Option<WaypointId>,
    waypoint: &Waypoint,
    unnamed: String,
) {
    let text = |text: String, color| (Text::new(text), theme.text_font(), TextColor(color));
    let at = waypoint.block();
    let editor = WaypointEditor {
        of,
        at,
        color: waypoint.color,
        shown: waypoint.shown,
    };
    commands
        .spawn((
            Name::new("Waypoint"),
            editor,
            DespawnOnExit(GameState::Playing),
            Node {
                position_type: PositionType::Absolute,
                width: percent(100),
                height: percent(100),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            // Over the map screen.
            GlobalZIndex(1),
            BackgroundColor(theme.backdrop),
        ))
        .with_children(|root| {
            root.spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    row_gap: px(10),
                    padding: UiRect::all(px(theme.panel_padding)),
                    border: UiRect::all(px(1)),
                    ..default()
                },
                // Solid: the map or the world's behind it.
                BackgroundColor(theme.panel.with_alpha(1.0)),
                BorderColor::all(theme.panel_border),
            ))
            .with_children(|panel| {
                let title = if of.is_some() {
                    "Waypoint"
                } else {
                    "New waypoint"
                };
                panel.spawn((Text::new(title), theme.title_font(), TextColor(theme.text)));
                panel.spawn((
                    Name::new("Waypoint name"),
                    text_field_holding(theme, NAME_WIDTH, unnamed, MAX_NAME, &waypoint.name),
                ));
                panel.spawn(text(
                    format!("X {}  Y {}  Z {}", at.x, at.y, at.z),
                    theme.text_dim,
                ));
                let row = Node {
                    column_gap: px(10),
                    justify_content: JustifyContent::SpaceBetween,
                    ..default()
                };
                panel.spawn(row.clone()).with_children(|row| {
                    for color in 0..theme.waypoints.len() as u8 {
                        row.spawn((
                            Name::new(format!("Waypoint colour {}", color + 1)),
                            Swatch(color),
                            Node {
                                width: px(SWATCH),
                                height: px(SWATCH),
                                border: UiRect::all(px(theme.slot_border)),
                                ..default()
                            },
                            BackgroundColor(theme.waypoint_color(color)),
                            BorderColor::all(theme.slot_edge),
                        ))
                        .observe(pick_the_color);
                    }
                });
                panel
                    .spawn((
                        Name::new("Waypoint shown"),
                        ShownButton,
                        button(theme, shown_text(waypoint.shown)),
                    ))
                    .observe(turn_shown);
                panel.spawn(row).with_children(|row| {
                    row.spawn((Name::new("Save waypoint"), button(theme, "Save")))
                        .observe(save_on_click);
                    if of.is_some() {
                        row.spawn((Name::new("Remove waypoint"), button(theme, "Remove")))
                            .observe(remove_on_click);
                    }
                    row.spawn((Name::new("Cancel waypoint"), button(theme, "Cancel")))
                        .observe(cancel_on_click);
                });
            });
        });
}

/// The name has the keyboard while it's open, so it can be typed at once,
/// and still after clicking anything else.
pub fn focus_the_name(
    editors: Query<Entity, With<WaypointEditor>>,
    children: Query<&Children>,
    inputs: Query<(), With<TextFieldInput>>,
    focus: Option<ResMut<InputFocus>>,
) {
    let Some(mut focus) = focus else {
        return;
    };
    for editor in &editors {
        let input = children
            .iter_descendants(editor)
            .find(|&node| inputs.contains(node));
        if let Some(input) = input
            && focus.get() != Some(input)
        {
            focus.set(input, FocusCause::Auto);
        }
    }
}

fn pick_the_color(
    click: On<PointerClick>,
    swatches: Query<&Swatch>,
    mut editor: Single<&mut WaypointEditor>,
) {
    if click.button == PointerButton::Primary
        && let Ok(swatch) = swatches.get(click.entity)
    {
        editor.color = swatch.0;
    }
}

fn turn_shown(click: On<PointerClick>, mut editor: Single<&mut WaypointEditor>) {
    if click.button == PointerButton::Primary {
        editor.shown = !editor.shown;
    }
}

/// The colour picked is framed, and the button says whether it shows.
pub fn show_the_choices(
    theme: Res<UiTheme>,
    editors: Query<&WaypointEditor, Changed<WaypointEditor>>,
    mut swatches: Query<(&Swatch, &mut BorderColor)>,
    buttons: Query<&Children, With<ShownButton>>,
    mut texts: Query<&mut Text>,
) {
    for editor in &editors {
        for (swatch, mut border) in &mut swatches {
            let picked = swatch.0 == editor.color;
            border.set_if_neq(BorderColor::all(if picked {
                theme.text
            } else {
                theme.slot_edge
            }));
        }
        for label in buttons.iter().flatten() {
            if let Ok(mut text) = texts.get_mut(*label) {
                text.0 = shown_text(editor.shown).into();
            }
        }
    }
}

/// Saves what's in the editor and closes it.
fn save(
    commands: &mut Commands,
    (entity, editor): (Entity, &WaypointEditor),
    typed: &str,
    waypoints: &mut Waypoints,
) {
    let typed = typed.trim();
    let name = match (typed, editor.of.and_then(|id| waypoints.get(id))) {
        ("", Some(old)) => old.name.clone(),
        ("", None) => waypoints.free_name(),
        (typed, _) => typed.into(),
    };
    let waypoint = Waypoint {
        name,
        at: editor.at.to_array(),
        color: editor.color,
        shown: editor.shown,
    };
    waypoints.put(editor.of, waypoint);
    commands.entity(entity).try_despawn();
}

/// What's typed in the field somewhere in `editor`.
fn typed<'a>(
    editor: Entity,
    children: &Query<&Children>,
    fields: &'a Query<&TextField>,
) -> &'a str {
    (children.iter_descendants(editor))
        .find_map(|node| fields.get(node).ok())
        .map_or("", |field| &field.value)
}

fn save_on_click(
    click: On<PointerClick>,
    mut commands: Commands,
    editor: Single<(Entity, &WaypointEditor)>,
    children: Query<&Children>,
    fields: Query<&TextField>,
    mut waypoints: ResMut<Waypoints>,
) {
    if click.button == PointerButton::Primary {
        let typed = typed(editor.0, &children, &fields);
        save(&mut commands, *editor, typed, &mut waypoints);
    }
}

pub fn save_on_enter(
    keys: Res<ButtonInput<KeyCode>>,
    mut commands: Commands,
    editors: Query<(Entity, &WaypointEditor)>,
    children: Query<&Children>,
    fields: Query<&TextField>,
    mut waypoints: ResMut<Waypoints>,
) {
    if !keys.just_pressed(KeyCode::Enter) && !keys.just_pressed(KeyCode::NumpadEnter) {
        return;
    }
    for editor in &editors {
        let typed = typed(editor.0, &children, &fields);
        save(&mut commands, editor, typed, &mut waypoints);
    }
}

fn remove_on_click(
    click: On<PointerClick>,
    mut commands: Commands,
    editor: Single<(Entity, &WaypointEditor)>,
    mut waypoints: ResMut<Waypoints>,
) {
    if click.button == PointerButton::Primary
        && let Some(id) = editor.1.of
    {
        waypoints.remove(id);
        commands.entity(editor.0).try_despawn();
    }
}

fn cancel_on_click(
    click: On<PointerClick>,
    mut commands: Commands,
    editor: Single<Entity, With<WaypointEditor>>,
) {
    if click.button == PointerButton::Primary {
        commands.entity(*editor).try_despawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_waypoint_has_the_next_colour() {
        assert_eq!(next_color(0, 8), 1);
        assert_eq!(next_color(7, 8), 0);
        // Whatever a file says.
        assert_eq!(next_color(u8::MAX, 8), 0);
    }
}
