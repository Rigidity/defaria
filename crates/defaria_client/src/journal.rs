//! The journal: the clues the player has found (see
//! `defaria_core::clue`), each with what it says and what it links to.
//!
//! - The server sends the player's [`ClueLog`] as they join and when it
//!   changes (`ServerMessage::Clues`); it's kept in [`Clues`]. A clue
//!   found since the last log shows a notice at the top of the screen
//!   (`notice`).
//! - L opens and closes the journal, while no other screen is open
//!   (Escape closes it too). Reading a block that holds a clue opens it
//!   at that clue (`ServerMessage::ReadClue`).
//! - On the left, the clues found, grouped by their place or thread,
//!   those found since the journal was last open marked new; on the
//!   right, the clue picked: its text, and the clues it links to, those
//!   not found yet unnamed.
//!
//! Clues are read from `Content` as they're shown, so a world with other
//! mods (joining a server) shows its own.

use std::collections::BTreeSet;

use bevy::{
    picking::{events::PointerClick, pointer::PointerButton},
    prelude::*,
};

use crate::{
    input::actions::Actions,
    net::FromServer,
    notice::NoticeQueue,
    session::GameState,
    ui::{UiScreen, UiTheme, scroll_panel, typing},
};
use defaria_core::{clue::ClueLog, content::Content, net::ServerMessage, settings::Action};

/// What a notice of a clue found says above its title.
pub const NOTICE_HEADING: &str = "Clue found";
/// How wide the list of clues is, in logical pixels.
const LIST_WIDTH: f32 = 260.0;
/// How wide the clue picked is shown, in logical pixels.
const DETAILS_WIDTH: f32 = 420.0;
/// How tall the journal's panel is, in logical pixels.
const PANEL_HEIGHT: f32 = 440.0;

pub struct JournalPlugin;

impl Plugin for JournalPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Clues>()
            .init_resource::<JournalSeen>()
            .init_resource::<PickedClue>()
            .register_type::<Journal>()
            .register_type::<ClueRow>()
            // Left, and again on entering: a world joined has its own.
            .add_systems(OnEnter(GameState::Playing), forget_clues)
            .add_systems(OnExit(GameState::Playing), forget_clues)
            .add_systems(
                Update,
                (
                    take_clues,
                    open_at_read,
                    toggle_journal.run_if(not(typing)),
                    fill_list,
                    (show_rows, show_details),
                )
                    .chain(),
            );
    }
}

/// The local player's clues, as the server last sent them: `None` until
/// it has.
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct Clues(pub Option<ClueLog>);

/// The clues the journal has shown, so those found since are marked new:
/// `None` in a new world until the server first says what's found, which
/// is all seen (nothing the player found before is news).
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct JournalSeen(pub Option<BTreeSet<String>>);

/// The clue picked in the journal, by id.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct PickedClue(pub Option<String>);

/// The journal's root; despawning it closes it.
#[derive(Component, Reflect, Debug, Clone, Default)]
#[reflect(Component)]
#[require(UiScreen)]
pub struct Journal {
    /// The clues new since it was last open, by id.
    pub new: BTreeSet<String>,
}

/// A clue's row in the journal's list: its index in `Content::clues`.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub struct ClueRow(pub usize);

/// Where the journal lists the clues found.
#[derive(Component, Debug, Clone, Copy)]
struct ClueList;

/// Where the clue picked is shown.
#[derive(Component, Debug, Clone, Copy)]
struct ClueDetails;

/// A row's mark: `new`, or nothing.
#[derive(Component, Debug, Clone, Copy)]
struct RowMark;

/// A row's title.
#[derive(Component, Debug, Clone, Copy)]
struct RowTitle;

/// The clues `log` holds, grouped by thread, each with its clues'
/// indices in `Content::clues`, in load order; threads in the order of
/// their first clue.
pub fn threads<'a>(log: &ClueLog, content: &'a Content) -> Vec<(&'a str, Vec<usize>)> {
    let mut threads: Vec<(&str, Vec<usize>)> = Vec::new();
    for (i, clue) in content.clues.iter().enumerate() {
        if !log.knows(&clue.id) {
            continue;
        }
        match threads
            .iter_mut()
            .find(|(thread, _)| *thread == clue.thread)
        {
            Some((_, clues)) => clues.push(i),
            None => threads.push((&clue.thread, vec![i])),
        }
    }
    threads
}

/// The clues found in `now` that weren't in `before`, in content order.
pub fn newly_found<'a>(
    before: &ClueLog,
    now: &ClueLog,
    content: &'a Content,
) -> impl Iterator<Item = &'a defaria_core::content::Clue> {
    (content.clues.iter()).filter(|clue| now.knows(&clue.id) && !before.knows(&clue.id))
}

/// Keeps the log the server sends, and shows a notice for each clue found
/// since the last one. (The first log a world sends is what the player
/// had: nothing in it is news, and it's all seen.)
fn take_clues(
    mut from_server: MessageReader<FromServer>,
    mut clues: ResMut<Clues>,
    mut seen: ResMut<JournalSeen>,
    content: Res<Content>,
    mut queue: ResMut<NoticeQueue>,
) {
    for FromServer(message) in from_server.read() {
        let ServerMessage::Clues(log) = message else {
            continue;
        };
        if let Some(before) = &clues.0 {
            for clue in newly_found(before, log, &content) {
                queue.push(NOTICE_HEADING, &clue.title);
            }
        }
        if seen.0.is_none() {
            seen.0 = Some(log.0.clone());
        }
        clues.0 = Some(log.clone());
    }
}

/// A new world has no clues until its server says.
fn forget_clues(
    mut clues: ResMut<Clues>,
    mut seen: ResMut<JournalSeen>,
    mut picked: ResMut<PickedClue>,
) {
    clues.set_if_neq(Clues::default());
    seen.set_if_neq(JournalSeen::default());
    picked.set_if_neq(PickedClue::default());
}

/// Opens the journal at the clue of a block the player read, or picks it
/// in the journal already open.
fn open_at_read(
    mut commands: Commands,
    mut from_server: MessageReader<FromServer>,
    open: Query<(), With<Journal>>,
    screens: Query<(), With<UiScreen>>,
    theme: Res<UiTheme>,
    content: Res<Content>,
    mut picked: ResMut<PickedClue>,
) {
    let mut opened = !open.is_empty();
    for FromServer(message) in from_server.read() {
        let ServerMessage::ReadClue(id) = message else {
            continue;
        };
        if content.clue(id).is_none() {
            continue;
        }
        if !opened && !screens.is_empty() {
            continue;
        }
        picked.set_if_neq(PickedClue(Some(id.clone())));
        if !opened {
            spawn_journal(&mut commands, &theme);
            opened = true;
        }
    }
}

fn toggle_journal(
    mut commands: Commands,
    actions: Actions,
    open: Query<Entity, With<Journal>>,
    screens: Query<(), With<UiScreen>>,
    theme: Res<UiTheme>,
    content: Res<Content>,
    clues: Res<Clues>,
    seen: Res<JournalSeen>,
    mut picked: ResMut<PickedClue>,
) {
    if !actions.just_pressed(Action::Journal) {
        return;
    }
    if let Some(journal) = open.iter().next() {
        // Escape may close it this frame too.
        commands.entity(journal).try_despawn();
        return;
    }
    if !screens.is_empty() {
        return;
    }
    // It opens on the first clue new since it was last open; with none,
    // what was picked stays picked while it's found, or else the first
    // in the list.
    let log = clues.0.clone().unwrap_or_default();
    let seen = seen.0.clone().unwrap_or_default();
    let listed: Vec<&str> = (threads(&log, &content).into_iter())
        .flat_map(|(_, clues)| clues)
        .map(|i| content.clues[i].id.as_str())
        .collect();
    let first_new = listed.iter().find(|id| !seen.contains(**id));
    let kept = (picked.0.as_deref()).filter(|id| log.knows(id) && content.clue(id).is_some());
    let pick = first_new.copied().or(kept).or(listed.first().copied());
    picked.set_if_neq(PickedClue(pick.map(str::to_owned)));
    spawn_journal(&mut commands, &theme);
}

/// Spawns the journal: the list on the left (filled by [`fill_list`]),
/// the clue picked on the right (filled by [`show_details`]).
pub fn spawn_journal(commands: &mut Commands, theme: &UiTheme) {
    commands
        .spawn((
            Name::new("Journal"),
            Journal::default(),
            DespawnOnExit(GameState::Playing),
            Node {
                position_type: PositionType::Absolute,
                width: percent(100),
                height: percent(100),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(theme.backdrop),
        ))
        .with_children(|root| {
            root.spawn((
                Node {
                    column_gap: px(theme.panel_padding),
                    padding: UiRect::all(px(theme.panel_padding)),
                    border: UiRect::all(px(theme.panel_edge)),
                    border_radius: BorderRadius::all(px(theme.panel_radius)),
                    height: px(PANEL_HEIGHT),
                    ..default()
                },
                BackgroundColor(theme.panel),
                BorderColor::all(theme.panel_border),
            ))
            .with_children(|panel| {
                let height = px(PANEL_HEIGHT - 2.0 * theme.panel_padding);
                scroll_panel(
                    panel,
                    theme,
                    Node {
                        width: px(LIST_WIDTH),
                        height,
                        flex_direction: FlexDirection::Column,
                        row_gap: px(4),
                        ..default()
                    },
                    theme.font_size * 2.0,
                    (Name::new("Clue list"), ClueList),
                    |_| {},
                );
                // Scrolling, for a clue with much to say.
                scroll_panel(
                    panel,
                    theme,
                    Node {
                        width: px(DETAILS_WIDTH),
                        height,
                        flex_direction: FlexDirection::Column,
                        row_gap: px(8),
                        ..default()
                    },
                    theme.font_size * 2.0,
                    (Name::new("Clue"), ClueDetails),
                    |_| {},
                );
            });
        });
}

/// Lists the clues found as the journal opens, and again as more are
/// found while it's open; those not seen before are marked new, and
/// seen from then on.
fn fill_list(
    mut commands: Commands,
    clues: Res<Clues>,
    content: Res<Content>,
    theme: Res<UiTheme>,
    mut seen: ResMut<JournalSeen>,
    mut journals: Query<&mut Journal>,
    lists: Query<(Entity, Ref<ClueList>)>,
) {
    for (entity, list) in &lists {
        if !(clues.is_changed() || list.is_added()) {
            continue;
        }
        let log = clues.0.clone().unwrap_or_default();
        // Until the server first says, nothing's been seen to be new.
        if let (Ok(mut journal), Some(seen)) = (journals.single_mut(), seen.0.as_mut()) {
            for id in &log.0 {
                if seen.insert(id.clone()) {
                    journal.new.insert(id.clone());
                }
            }
        }
        let mut list = commands.entity(entity);
        list.despawn_related::<Children>();
        list.with_children(|list| {
            let threads = threads(&log, &content);
            if threads.is_empty() {
                list.spawn((
                    Text::new("Nothing found yet"),
                    theme.text_font(),
                    TextColor(theme.text_dim),
                ));
            }
            for (n, (thread, indices)) in threads.into_iter().enumerate() {
                list.spawn((
                    Text::new(thread),
                    theme.title_font(),
                    TextColor(theme.text),
                    Node {
                        margin: UiRect::top(px(if n == 0 { 0.0 } else { 10.0 })),
                        ..default()
                    },
                ));
                for i in indices {
                    list.spawn(clue_row(&theme, i, &content.clues[i].title))
                        .observe(pick_row);
                }
            }
        });
    }
}

/// A clue's row in the list: its mark, then its title.
fn clue_row(theme: &UiTheme, index: usize, title: &str) -> impl Bundle {
    (
        Name::new(format!("Clue {title}")),
        ClueRow(index),
        Node {
            column_gap: px(8),
            padding: UiRect::axes(px(6), px(3)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(theme.row_radius)),
            ..default()
        },
        BackgroundColor(Color::NONE),
        BorderColor::all(Color::NONE),
        children![
            (
                RowMark,
                Text::default(),
                theme.text_font(),
                TextColor(theme.progress),
                Node {
                    min_width: px(theme.font_size * 2.5),
                    ..default()
                },
                Pickable::IGNORE,
            ),
            (
                RowTitle,
                Text::new(title),
                theme.text_font(),
                TextColor(theme.text),
                Pickable::IGNORE,
            ),
        ],
    )
}

/// A click on a row picks its clue.
fn pick_row(
    click: On<PointerClick>,
    rows: Query<&ClueRow>,
    content: Res<Content>,
    mut picked: ResMut<PickedClue>,
) {
    if click.button != PointerButton::Primary {
        return;
    }
    if let Ok(&ClueRow(i)) = rows.get(click.entity)
        && let Some(clue) = content.clues.get(i)
    {
        picked.set_if_neq(PickedClue(Some(clue.id.clone())));
    }
}

/// Each row says whether its clue is new, and the picked one is framed.
fn show_rows(
    picked: Res<PickedClue>,
    content: Res<Content>,
    theme: Res<UiTheme>,
    journals: Query<&Journal>,
    mut rows: Query<(
        Ref<ClueRow>,
        &Children,
        &mut BorderColor,
        &mut BackgroundColor,
    )>,
    mut marks: Query<&mut Text, With<RowMark>>,
) {
    let changed = picked.is_changed();
    let Ok(journal) = journals.single() else {
        return;
    };
    for (row, children, mut border, mut background) in &mut rows {
        if !(changed || row.is_added()) {
            continue;
        }
        let Some(clue) = content.clues.get(row.0) else {
            continue;
        };
        let is_picked = picked.0.as_deref() == Some(clue.id.as_str());
        *border = BorderColor::all(if is_picked {
            theme.slot_selected
        } else {
            Color::NONE
        });
        background.0 = if is_picked { theme.slot } else { Color::NONE };
        for &child in children {
            if let Ok(mut mark) = marks.get_mut(child) {
                mark.0 = if journal.new.contains(&clue.id) {
                    "new".into()
                } else {
                    String::new()
                };
            }
        }
    }
}

/// Fills the right of the journal with the clue picked, as it opens and
/// whenever what it shows changes.
fn show_details(
    mut commands: Commands,
    clues: Res<Clues>,
    picked: Res<PickedClue>,
    content: Res<Content>,
    theme: Res<UiTheme>,
    details: Query<(Entity, Ref<ClueDetails>)>,
) {
    let changed = clues.is_changed() || picked.is_changed();
    for (entity, added) in &details {
        if !(changed || added.is_added()) {
            continue;
        }
        let mut details = commands.entity(entity);
        details.despawn_related::<Children>();
        let log = clues.0.clone().unwrap_or_default();
        let Some(i) = (picked.0.as_deref())
            .filter(|id| log.knows(id))
            .and_then(|id| content.clue_index(id))
        else {
            continue;
        };
        details.with_children(|details| {
            clue_details(details, &theme, &content, &log, i);
        });
    }
}

/// What a link to clue `i` says: its title once found.
pub fn link_text(log: &ClueLog, content: &Content, i: usize) -> String {
    let clue = &content.clues[i];
    if log.knows(&clue.id) {
        clue.title.clone()
    } else {
        "Not found yet".into()
    }
}

/// What the journal says of clue `i`.
fn clue_details(
    details: &mut ChildSpawnerCommands,
    theme: &UiTheme,
    content: &Content,
    log: &ClueLog,
    i: usize,
) {
    let clue = &content.clues[i];
    let text = |text: String, color: Color| (Text::new(text), theme.text_font(), TextColor(color));
    details.spawn((
        Text::new(&clue.title),
        theme.title_font(),
        TextColor(theme.text),
    ));
    details.spawn(text(clue.thread.clone(), theme.text_dim));
    if !clue.text.is_empty() {
        details.spawn(text(clue.text.clone(), theme.text));
    }
    // Those found first.
    let mut links = content.clue_links(i);
    links.sort_by_key(|&link| !log.knows(&content.clues[link].id));
    if links.is_empty() {
        return;
    }
    details.spawn((
        Text::new("Linked to"),
        theme.title_font(),
        TextColor(theme.text),
    ));
    for link in links {
        let found = log.knows(&content.clues[link].id);
        let color = if found { theme.text } else { theme.text_dim };
        details.spawn(text(format!("- {}", link_text(log, content, link)), color));
    }
}

#[cfg(test)]
mod tests;
