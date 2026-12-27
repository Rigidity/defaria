use super::*;
use crate::{
    frame::{button_row, dim_label, spawn_close_button},
    ui::{TextField, text_field},
};
use bevy::{ui::InteractionDisabled, ui_widgets::Activate};

#[derive(Component, Default)]
struct Choice(usize);
#[derive(Component)]
struct Aim;
#[derive(Component)]
struct Summary;
#[derive(Component)]
struct Launch;

pub(super) fn plugin(app: &mut App) {
    app.add_systems(Update, offer.after(CloseScreens));
}

pub(super) fn controls(panel: &mut ChildSpawnerCommands, theme: &UiTheme, key: &str) {
    button_row(panel, |row| {
        row.spawn((Choice::default(), button(theme, "Next planet")))
            .observe(next);
        row.spawn((
            Summary,
            Text::default(),
            theme.text_font(),
            TextColor(theme.text),
        ));
    });
    button_row(panel, |row| {
        row.spawn(dim_label(theme, "Land near  X Y Z"));
        row.spawn((Aim, text_field(theme, 245., "Use suggested site", 32)));
    });
    button_row(panel, |row| {
        spawn_close_button(row, theme, key, "close");
        row.spawn((Launch, button(theme, "Launch"), InteractionDisabled))
            .observe(launch);
    });
}

fn next(_: On<Activate>, mut choices: Query<&mut Choice>) {
    for mut choice in &mut choices {
        choice.0 = choice.0.wrapping_add(1);
    }
}

fn selected<'a>(content: &'a Content, shown: &Shown, choice: &Choice) -> Option<Trip<'a>> {
    let trips = trips(content, shown.0.as_ref()?.stats.as_ref()?);
    trips.get(choice.0.checked_rem(trips.len())?).copied()
}

pub(crate) fn point(text: &str, default: IVec3) -> Option<IVec3> {
    coordinates(text, default).filter(|&aim| defaria_core::content::Space::valid_aim(aim))
}

fn coordinates(text: &str, default: IVec3) -> Option<IVec3> {
    if text.trim().is_empty() {
        return Some(default);
    }
    let mut values = text.split_whitespace();
    let mut number = || values.next()?.parse().ok();
    let aim = IVec3::new(number()?, number()?, number()?);
    values.next().is_none().then_some(aim)
}

fn offer(
    mut commands: Commands,
    content: Res<Content>,
    screens: Query<Ref<Shown>>,
    choices: Query<Ref<Choice>>,
    fields: Query<Ref<TextField>, With<Aim>>,
    mut captions: Query<&mut Text, With<Summary>>,
    buttons: Query<Entity, With<Launch>>,
) {
    let (Ok(shown), Ok(choice), Ok(field)) = (screens.single(), choices.single(), fields.single())
    else {
        return;
    };
    if !shown.is_changed() && !choice.is_changed() && !field.is_changed() {
        return;
    }
    let mut enabled = false;
    let summary = if let Some(trip) = selected(&content, &shown, &choice) {
        let space = trip.to.space.unwrap();
        if let Some(aim) = point(&field.value, space.landing) {
            enabled =
                trip.short.is_none() && shown.0.as_ref().is_some_and(|r| r.problems.is_empty());
            format!(
                "{}\n{}  ·  {} s  ·  {} {} {}",
                trip.to.name,
                litres(trip.fuel),
                space.flight_seconds,
                aim.x,
                aim.y,
                aim.z
            )
        } else if coordinates(&field.value, space.landing).is_some() {
            format!("{}\nOutside the playable world", trip.to.name)
        } else {
            format!("{}\nEnter three whole numbers", trip.to.name)
        }
    } else {
        "No destination".into()
    };
    for mut text in &mut captions {
        text.0 = summary.clone()
    }
    for entity in &buttons {
        if enabled {
            commands.entity(entity).remove::<InteractionDisabled>();
        } else {
            commands.entity(entity).insert(InteractionDisabled);
        }
    }
}

fn launch(
    _: On<Activate>,
    mut messages: MessageWriter<ToServer>,
    content: Res<Content>,
    screens: Query<(&ShipScreen, &Shown)>,
    choices: Query<&Choice>,
    fields: Query<&TextField, With<Aim>>,
) {
    let (Ok((screen, shown)), Ok(choice), Ok(field)) =
        (screens.single(), choices.single(), fields.single())
    else {
        return;
    };
    if let Some(trip) = selected(&content, shown, choice)
        && trip.short.is_none()
        && shown.0.as_ref().is_some_and(|r| r.problems.is_empty())
        && let Some(aim) = point(&field.value, trip.to.space.unwrap().landing)
    {
        messages.write(ToServer(ClientMessage::Launch {
            control: screen.pos,
            to: trip.to.id.clone(),
            aim,
        }));
    }
}

#[test]
fn choose_a_landing_point() {
    assert_eq!(point("", IVec3::Y), Some(IVec3::Y));
    assert_eq!(point("1  -2345 0", IVec3::Y), Some(IVec3::new(1, -2345, 0)));
    for invalid in ["1 2", "1.2 3 4", "-2147483648 1 1", "1 2 3 4"] {
        assert_eq!(point(invalid, IVec3::ZERO), None);
    }
}
