//! The ship's screen: using (right clicking) a launch pad's controls shows
//! what the ship on it adds up to, before anything flies.
//!
//! - It says what keeps the ship from flying, in plain words, first; then
//!   its weight, lift, fuel and life support, with how to add fuel if more
//!   would take it somewhere; then each planet ships go
//!   to, nearest first, with the fuel it takes, what's short, and a
//!   warning if the ship couldn't come straight back.
//! - The server sends the ship's report as it changes (`ship::ShipReport`,
//!   from `defaria_server::ship`); where it gets to is worked out here by
//!   the same rules (`ship::trips`).
//! - It's a `frame::panel` at the right of the window, as tall as the frame
//!   other menus open in, rather than that frame, which would cover the ship:
//!   it's to be seen, outlined (`ship_outline`), which a button turns off and
//!   on. For the same reason the world isn't dimmed behind it. The minimap's
//!   corner, under the panel, is hidden meanwhile.
//! - E or Escape closes it, and it closes by itself when the controls
//!   go, or the player does, to another planet.
//! - Launching isn't built yet: its button does nothing, and the screen
//!   says so.

use bevy::{prelude::*, ui::InteractionDisabled, ui_widgets::Activate};

use crate::{
    frame::{self, Framed, button_row, dim_label, panel, spawn_close_button},
    input::actions::Actions,
    machine_screen::{Replaced, close_on_server, machine_name},
    net::{FromServer, ToServer},
    readouts::HudCorner,
    session::GameState,
    ship_outline::ShipOutline,
    ui::{
        UiScreen, UiTheme, button, fluid_name, format_count, format_fluid, screen::CloseScreens,
        scroll_panel, typing,
    },
};
use defaria_core::{
    content::{Content, FULL_FLUID},
    net::{ClientMessage, ServerMessage},
    settings::Action,
    ship::{Back, Problem, ShipReport, ShipStats, Short, Trip, trips},
};

/// How far the panel is from the window's edge.
const MARGIN: f32 = 24.0;

pub struct ShipScreenPlugin;

impl Plugin for ShipScreenPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<ShipScreen>()
            .add_observer(tell_the_server_it_closed)
            .add_systems(
                Update,
                (
                    (
                        open_ship_screen,
                        take_reports,
                        close_on_server::<ShipScreen>.in_set(CloseScreens),
                    )
                        .chain(),
                    close_ship_screen.run_if(not(typing)).in_set(CloseScreens),
                    (show_report, label_outline_button, clear_corner).after(CloseScreens),
                )
                    .chain(),
            );
    }
}

/// The screen's root: despawning it closes it.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Eq)]
#[reflect(Component)]
#[require(UiScreen, Shown)]
pub struct ShipScreen {
    /// The controls it was opened on.
    pub pos: IVec3,
}

/// The report the screen shows; `None` until the first comes.
#[derive(Component, Debug, Clone, Default, PartialEq)]
pub struct Shown(pub Option<ShipReport>);

/// Whether it can fly, at the top.
#[derive(Component, Debug, Clone, Copy)]
struct Verdict;

/// Where the report's lines go.
#[derive(Component, Debug, Clone, Copy)]
pub struct Report;

/// The words on the button that turns the outline off and on.
#[derive(Component, Debug, Clone, Copy)]
struct OutlineButton;

fn open_ship_screen(
    mut commands: Commands,
    mut messages: MessageReader<FromServer>,
    content: Res<Content>,
    theme: Res<UiTheme>,
    actions: Actions,
    open: Query<Entity, With<ShipScreen>>,
    mut outline: ResMut<ShipOutline>,
) {
    for FromServer(message) in messages.read() {
        let ServerMessage::OpenScreen { pos, state } = *message else {
            continue;
        };
        for screen in &open {
            // Replaced, not closed: the server's sending the new one.
            // Escape may close it this frame too.
            let mut screen = commands.entity(screen);
            screen.try_insert(Replaced).try_despawn();
        }
        if content.is_launch_control(state) {
            outline.show(pos);
            let key = actions.binding(Action::Inventory).label();
            let title = machine_name(&content, state);
            spawn_ship_screen(&mut commands, &theme, ShipScreen { pos }, &title, &key);
        }
    }
}

fn take_reports(mut messages: MessageReader<FromServer>, mut screens: Query<&mut Shown>) {
    for FromServer(message) in messages.read() {
        if let ServerMessage::Ship(report) = message {
            for mut shown in &mut screens {
                shown.0 = Some(report.clone());
            }
        }
    }
}

fn close_ship_screen(
    mut commands: Commands,
    actions: Actions,
    screens: Query<Entity, With<ShipScreen>>,
) {
    if actions.just_pressed(Action::Inventory) {
        for screen in &screens {
            // Escape may close it this frame too.
            commands.entity(screen).try_despawn();
        }
    }
}

/// The minimap and the lines under it go while the screen's open, which is
/// on their side of the window.
fn clear_corner(
    screens: Query<(), With<ShipScreen>>,
    corner: Option<Single<&mut Visibility, With<HudCorner>>>,
) {
    if let Some(mut corner) = corner {
        corner.set_if_neq(match screens.is_empty() {
            true => Visibility::Inherited,
            false => Visibility::Hidden,
        });
    }
}

fn tell_the_server_it_closed(
    closed: On<Remove<ShipScreen>>,
    screens: Query<(&ShipScreen, Has<Replaced>)>,
    mut to_server: MessageWriter<ToServer>,
) {
    if let Ok((screen, false)) = screens.get(closed.entity) {
        to_server.write(ToServer(ClientMessage::CloseScreen(screen.pos)));
    }
}

/// Spawns the screen `screen`, titled `title`. `key` closes it, as its
/// button says.
fn spawn_ship_screen(
    commands: &mut Commands,
    theme: &UiTheme,
    screen: ShipScreen,
    title: &str,
    key: &str,
) {
    commands
        .spawn((
            Name::new("Ship screen"),
            screen,
            Framed,
            DespawnOnExit(GameState::Playing),
            Node {
                position_type: PositionType::Absolute,
                width: percent(100),
                height: percent(100),
                justify_content: JustifyContent::FlexEnd,
                align_items: AlignItems::Center,
                padding: UiRect::right(px(MARGIN)),
                ..default()
            },
            // Over the hotbar, which stays clickable.
            Pickable::IGNORE,
        ))
        .with_children(|root| {
            panel(root, theme, title, px(frame::SIZE.y), |panel| {
                let top = Node {
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    flex_shrink: 0.0,
                    ..default()
                };
                panel.spawn(top).with_children(|top| {
                    top.spawn((
                        Verdict,
                        Text::default(),
                        theme.title_font(),
                        TextColor(theme.text_dim),
                    ));
                    top.spawn((OutlineButton, button(theme, HIDE)))
                        .observe(toggle_outline);
                });
                let list = Node {
                    // The panel's height, but for the rows over and under it.
                    height: percent(100),
                    min_width: px(0),
                    flex_grow: 1.0,
                    flex_direction: FlexDirection::Column,
                    row_gap: px(4),
                    ..default()
                };
                let extra = (Report, Name::new("Ship report"));
                scroll_panel(panel, theme, list, theme.slot_size, extra, |_| {});
                button_row(panel, |row| {
                    spawn_close_button(row, theme, key, "close");
                    let launching = Node {
                        align_items: AlignItems::Center,
                        column_gap: px(12),
                        ..default()
                    };
                    row.spawn(launching).with_children(|launching| {
                        launching.spawn(dim_label(theme, "Launching isn't built yet"));
                        launching.spawn((button(theme, "Launch"), InteractionDisabled));
                    });
                });
            });
        });
}

const HIDE: &str = "Hide outline";
const SHOW: &str = "Show outline";

fn toggle_outline(_: On<Activate>, screens: Query<&ShipScreen>, mut outline: ResMut<ShipOutline>) {
    if outline.shown() {
        outline.hide();
    } else if let Ok(screen) = screens.single() {
        outline.show(screen.pos);
    }
}

fn label_outline_button(
    outline: Res<ShipOutline>,
    buttons: Query<&Children, With<OutlineButton>>,
    mut labels: Query<&mut Text>,
) {
    let label = if outline.shown() { HIDE } else { SHOW };
    for &child in buttons.iter().flatten() {
        if let Ok(mut text) = labels.get_mut(child)
            && text.0 != label
        {
            text.0 = label.into();
        }
    }
}

/// Fills the screen with the report it was last sent.
fn show_report(
    mut commands: Commands,
    theme: Res<UiTheme>,
    content: Res<Content>,
    actions: Actions,
    screens: Query<&Shown, Changed<Shown>>,
    mut verdicts: Query<(&mut Text, &mut TextColor), With<Verdict>>,
    reports: Query<Entity, With<Report>>,
) {
    let Ok(Shown(Some(report))) = screens.single() else {
        return;
    };
    let sneak = actions.binding(Action::Sneak).label();
    let (words, tone) = verdict(&content, report);
    for (mut text, mut color) in &mut verdicts {
        text.0 = words.clone();
        color.0 = tone.color(&theme);
    }
    for entity in &reports {
        commands
            .entity(entity)
            .despawn_children()
            .with_children(|list| {
                for (n, line) in lines(&content, report, &sneak).into_iter().enumerate() {
                    spawn_line(list, &theme, line, n == 0);
                }
            });
    }
}

/// How a piece of text is meant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Plain,
    Dim,
    Good,
    Warning,
    Bad,
}

impl Tone {
    fn color(self, theme: &UiTheme) -> Color {
        match self {
            Self::Plain => theme.text,
            Self::Dim => theme.text_dim,
            Self::Good => theme.enough,
            Self::Warning => theme.made_first,
            Self::Bad => theme.missing,
        }
    }
}

/// A line of the report.
#[derive(Component, Debug, Clone, PartialEq)]
pub enum Line {
    Heading(String),
    /// A name on the left, and what it is on the right.
    Pair(String, String, Tone),
    /// Words of their own.
    Note(String, Tone),
    /// More about the line above, set in from it.
    Under(String, Tone),
}

fn spawn_line(list: &mut ChildSpawnerCommands, theme: &UiTheme, line: Line, first: bool) {
    let text = |text: &str, tone: Tone| {
        (
            Text::new(text),
            theme.text_font(),
            TextColor(tone.color(theme)),
        )
    };
    // As tall as its words: the list scrolls rather than squash it.
    let node = Node {
        flex_shrink: 0.0,
        ..default()
    };
    match &line {
        Line::Heading(words) => list.spawn((
            Text::new(words),
            theme.title_font(),
            TextColor(theme.text),
            Node {
                margin: UiRect::top(px(if first { 0.0 } else { 10.0 })),
                ..node
            },
        )),
        Line::Pair(name, value, tone) => list.spawn((
            Node {
                justify_content: JustifyContent::SpaceBetween,
                column_gap: px(16),
                ..node
            },
            children![text(name, Tone::Dim), text(value, *tone)],
        )),
        Line::Note(words, tone) => list.spawn((text(words, *tone), node)),
        Line::Under(words, tone) => list.spawn((
            text(words, *tone),
            Node {
                margin: UiRect::left(px(12)),
                ..node
            },
        )),
    }
    .insert(line);
}

/// Whether more fuel is all a trip takes.
fn fuel_does(trip: &Trip) -> bool {
    matches!(trip.short, Some(Short::By(_))) && trip.over.is_none()
}

/// Whether the ship flies, in a word or two.
pub fn verdict(content: &Content, report: &ShipReport) -> (String, Tone) {
    let Some(stats) = report.stats.filter(|_| report.problems.is_empty()) else {
        return ("Can't fly".into(), Tone::Bad);
    };
    let trips = trips(content, &stats);
    if trips.is_empty() {
        ("Nowhere to fly".into(), Tone::Warning)
    } else if trips.iter().any(|trip| trip.short.is_none()) {
        ("Ready to fly".into(), Tone::Good)
    } else if trips.iter().any(fuel_does) {
        ("Needs fuel".into(), Tone::Warning)
    } else {
        ("Can't get anywhere".into(), Tone::Warning)
    }
}

/// What the screen says of a ship, from the top down. `sneak` is the key
/// the player sneaks with.
pub fn lines(content: &Content, report: &ShipReport, sneak: &str) -> Vec<Line> {
    let mut lines = Vec::new();
    if !report.problems.is_empty() {
        lines.push(Line::Heading("Fix first".into()));
        let words = report.problems.iter().map(problem_words);
        lines.extend(words.map(|words| Line::Note(words, Tone::Bad)));
    }
    let Some(stats) = &report.stats else {
        return lines;
    };
    let gravity = content.gravity() as f32;
    lines.push(Line::Heading("The ship".into()));
    lines.extend(stat_lines(stats, gravity));
    if stats.lift <= 0.0 {
        // Nothing to burn fuel yet.
        return lines;
    }
    let trips = trips(content, stats);
    // Fuel weighs too: it's no help to a ship that's too heavy.
    let heavy = |problem: &Problem| matches!(problem, Problem::TooHeavy(_));
    if stats.fuel_room > 0.0
        && !report.problems.iter().any(heavy)
        && trips.iter().any(fuel_does)
        && let Some(how) = how_to_fuel(content, &report.fuels, sneak)
    {
        lines.push(Line::Note(how, Tone::Warning));
    }
    lines.push(Line::Heading("Where it could go".into()));
    if trips.is_empty() {
        let nowhere = "No other planet can be reached from here by ship";
        lines.push(Line::Note(nowhere.into(), Tone::Dim));
    }
    let lifts = report.problems.is_empty();
    lines.extend((trips.iter()).flat_map(|trip| trip_lines(stats, trip, lifts)));
    lines
}

fn stat_lines(stats: &ShipStats, gravity: f32) -> Vec<Line> {
    let short = |bad: bool| if bad { Tone::Bad } else { Tone::Plain };
    let (weight, lift) = (stats.weight(), stats.lift / gravity);
    let mut lines = vec![
        Line::Pair(
            "Weight, of what it lifts here".into(),
            format!("{} of {}", up(weight), down(lift)),
            short(weight > lift),
        ),
        Line::Pair(
            "Blocks + cargo and fuel + carried".into(),
            format!(
                "{} + {} + {}",
                part(stats.hull),
                part(stats.cargo),
                part(stats.carried)
            ),
            Tone::Dim,
        ),
        Line::Pair(
            "Travellers, of its life support".into(),
            format!("{} of {}", stats.travellers, stats.life_support),
            short(stats.travellers > stats.life_support),
        ),
        Line::Pair(
            "Blocks that would lift".into(),
            format_count(stats.blocks.into()),
            Tone::Plain,
        ),
    ];
    if stats.lift > 0.0 {
        // What's fuel is what the thrusters burn.
        let held = litres(stats.fuel);
        let room = litres(stats.fuel + stats.fuel_room);
        lines.insert(
            2,
            Line::Pair(
                "Fuel, of what its tanks can hold".into(),
                format!("{held} of {room}"),
                Tone::Plain,
            ),
        );
    }
    if stats.loose > 0 {
        let words = match stats.loose {
            1 => "1 other block here isn't joined to the seat, and would stay".to_owned(),
            n => format!("{n} other blocks here aren't joined to the seat, and would stay"),
        };
        lines.push(Line::Note(words, Tone::Warning));
    }
    lines
}

/// How to put fuel in its tanks: one of `fuels`, by id. With a bucket, by
/// holding `sneak`: without it, an empty one takes fuel out again.
fn how_to_fuel(content: &Content, fuels: &[String], sneak: &str) -> Option<String> {
    if fuels.is_empty() {
        return None;
    }
    let names: Vec<String> = fuels.iter().map(|id| fluid_name(content, id)).collect();
    let fuel = names.join(" or ");
    let bucket = (content.items.iter())
        .find(|item| item.fluid_capacity.is_some())
        .and_then(|item| content.default_item(&item.id))
        .and_then(|item| content.item_name(item));
    Some(match bucket {
        Some(bucket) => format!(
            "To add fuel: stand by a tank on the ship, hold {sneak} and right click it with a \
             {bucket} of {fuel}"
        ),
        None => {
            format!("To add fuel: pipe {fuel} into a tank on the ship, then take the pipe away")
        }
    })
}

/// `lifts`: nothing but fuel is in the way. Until then, no trip reads as
/// one it can make, and coming back is left for later.
fn trip_lines(stats: &ShipStats, trip: &Trip, lifts: bool) -> Vec<Line> {
    let mut lines = vec![Line::Pair(
        trip.to.name.clone(),
        match trip.short {
            Some(Short::Never) => "Out of reach".into(),
            _ => format!("{} of fuel", litres(trip.fuel)),
        },
        match trip.short {
            Some(_) => Tone::Bad,
            None if lifts => Tone::Good,
            None => Tone::Plain,
        },
    )];
    match trip.short {
        Some(short) => lines.push(Line::Under(
            match short {
                Short::By(fuel) if stats.fuel + stats.fuel_room <= 0.0 => {
                    format!(
                        "{} short, and it has no tank for fuel: add one",
                        litres(fuel)
                    )
                }
                Short::By(fuel) if stats.fuel_room <= 0.0 => {
                    format!(
                        "{} short, and its tanks are full: add more tanks",
                        litres(fuel)
                    )
                }
                Short::By(fuel) if fuel > stats.fuel_room => format!(
                    "{} short, and its tanks only take {} more: add more tanks",
                    litres(fuel),
                    litres(stats.fuel_room)
                ),
                Short::By(fuel) => format!("{} short", litres(fuel)),
                Short::Never => "Too far for these thrusters, however much fuel".into(),
            },
            Tone::Bad,
        )),
        None => {
            if let Some(back) = trip.back.filter(|_| lifts) {
                let why = match back {
                    Back::TooHeavy(over) => {
                        format!("it'd be {} too heavy to lift off there", up(over))
                    }
                    Back::Fuel(Short::By(fuel)) => format!("it'd be {} short", litres(fuel)),
                    Back::Fuel(Short::Never) => "it's too far for these thrusters".into(),
                };
                let words = format!("Warning: it couldn't come back as it is: {why}");
                lines.push(Line::Under(words, Tone::Warning));
            }
        }
    }
    if let Some(over) = trip.over.filter(|_| lifts) {
        let words = format!(
            "That much fuel would make it {} too heavy: add thrusters too",
            up(over)
        );
        lines.push(Line::Under(words, Tone::Bad));
    }
    lines
}

/// What to do about a problem.
pub fn problem_words(problem: &Problem) -> String {
    match *problem {
        Problem::NoPad => "There's no launch pad touching this: lay one next to it".into(),
        Problem::NotLoaded => "It's too far away to check: come closer".into(),
        Problem::PadShape => "The pad isn't a full rectangle: fill it in".into(),
        Problem::PadTooBig(most) => {
            format!("The pad's too big: it can be {most} blocks long and wide")
        }
        Problem::NoSeat => {
            "There's no seat over the pad: a ship is what's joined to its seat".into()
        }
        Problem::ManySeats(seats) => {
            format!("There are {seats} seats over the pad (outlined): a ship has one")
        }
        Problem::SticksOut(high) => format!(
            "It's joined to blocks outside the pad's space (outlined): take them away, or build \
             a bigger pad. A ship can be {high} high"
        ),
        Problem::NoRoom => {
            "There's no room for the pilot: leave the block over the seat empty".into()
        }
        Problem::Gaps(0) => "The seat's in the open: build a closed cabin around it".into(),
        Problem::Gaps(1) => "The cabin's open: it's missing a block (outlined)".into(),
        Problem::Gaps(gaps) => format!("The cabin's open: it's missing {gaps} blocks (outlined)"),
        Problem::AtEdge => "The cabin is open at the edge of the pad's space, where nothing \
                            can close it: build it further in"
            .into(),
        Problem::NoThruster => "Nothing lifts it: add a thruster".into(),
        Problem::TooHeavy(over) => {
            format!(
                "{} too heavy: add thrusters, or leave behind some cargo or some of what you \
                 carry",
                up(over)
            )
        }
        Problem::LifeSupport { travellers, room } => {
            format!("Life support for {room}, but {travellers} would travel: add more")
        }
    }
}

/// A weight, rounded up, so nothing over the lift reads as under it. (Less
/// what adding up rounds off.)
fn up(weight: f32) -> String {
    format_count((weight - 1e-3).ceil().max(0.0) as u64)
}

/// Part of a weight, to a tenth: rounded up, parts wouldn't add up to it.
fn part(weight: f32) -> String {
    let tenths = (weight * 10.0).round().max(0.0) as u64;
    match tenths % 10 {
        0 => format_count(tenths / 10),
        tenth => format!("{}.{tenth}", format_count(tenths / 10)),
    }
}

/// What's lifted, rounded down.
fn down(lift: f32) -> String {
    format_count((lift + 1e-3).floor().max(0.0) as u64)
}

/// Blocks of fuel in litres, as fluids are shown everywhere.
fn litres(blocks: f32) -> String {
    format_fluid((blocks * f32::from(FULL_FLUID) - 1e-2).ceil().max(0.0) as u64)
}

#[cfg(test)]
mod tests;
