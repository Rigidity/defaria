//! Quests on the client (see `defaria_core::quest`): the quest screen,
//! the tracked quest on the HUD, and a notice when one is done.
//!
//! - The server sends the player's [`QuestLog`] as they join and when it
//!   changes (`ServerMessage::Quests`); it's kept in [`Quests`]. A quest
//!   done since the last log shows a notice at the top of the screen for
//!   a few seconds.
//! - J opens and closes the quest screen, while no other screen is open
//!   (Escape closes it too). On the left, the quest lines, each quest in
//!   it marked done, open or later (it follows quests not done yet); on
//!   the right, the quest picked: its text, its goals and how far each
//!   is, what it follows and what it gives, and a **Track** button for
//!   an open one.
//! - At the side of the HUD, the tracked quest and its next goal: the one
//!   the player tracked, while it's open, or else the first open quest.
//!
//! Quests are read from `Content` as they're shown, so a world with other
//! mods (joining a server) shows its own.

use bevy::{
    picking::{events::PointerClick, pointer::PointerButton},
    prelude::*,
};

use crate::{
    net::FromServer,
    session::GameState,
    ui::{ItemSlot, UiScreen, UiTheme, button, item_slot, scroll_panel, typing},
};
use defaria_core::{
    content::{Content, Quest},
    net::ServerMessage,
    quest::QuestLog,
};

/// How long a quest's notice shows, in seconds.
pub const NOTICE_TIME: f32 = 4.0;
/// The most notices shown at once; the rest wait their turn.
pub const MAX_NOTICES: usize = 2;
/// How wide the list of quests is, in logical pixels.
const LIST_WIDTH: f32 = 260.0;
/// How wide the quest picked is shown, in logical pixels.
const DETAILS_WIDTH: f32 = 420.0;
/// How tall the screen's panel is, in logical pixels.
const PANEL_HEIGHT: f32 = 440.0;
/// How wide the HUD's quest is, at most, in logical pixels.
const HUD_WIDTH: f32 = 300.0;

pub struct QuestScreenPlugin;

impl Plugin for QuestScreenPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Quests>()
            .init_resource::<TrackedQuest>()
            .init_resource::<PickedQuest>()
            .register_type::<QuestScreen>()
            .register_type::<QuestRow>()
            .register_type::<QuestHud>()
            .register_type::<QuestNotice>()
            .add_systems(Startup, (spawn_hud, spawn_notices))
            .init_resource::<NoticeQueue>()
            // Left, and again on entering: a world joined has its own.
            .add_systems(OnEnter(GameState::Playing), forget_quests)
            .add_systems(OnExit(GameState::Playing), forget_quests)
            .add_systems(
                Update,
                (
                    take_quests,
                    toggle_quest_screen.run_if(not(typing)),
                    (show_rows, show_details, show_hud, show_notices),
                )
                    .chain(),
            );
    }
}

/// The local player's quests, as the server last sent them: `None` until
/// it has.
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct Quests(pub Option<QuestLog>);

/// The quest the player chose to track on the HUD, by id.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct TrackedQuest(pub Option<String>);

/// The quest picked on the quest screen, by id.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct PickedQuest(pub Option<String>);

/// The quest screen's root; despawning it closes the screen.
#[derive(Component, Reflect, Debug, Clone, Copy)]
#[reflect(Component)]
#[require(UiScreen)]
pub struct QuestScreen;

/// A quest's row in the screen's list: its index in `Content::quests`.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub struct QuestRow(pub usize);

/// Where the quest picked is shown on the screen.
#[derive(Component, Debug, Clone, Copy)]
struct QuestDetails;

/// The screen's **Track** button.
#[derive(Component, Debug, Clone, Copy)]
pub struct TrackButton;

/// The tracked quest at the side of the HUD.
#[derive(Component, Reflect, Debug, Clone, Copy)]
#[reflect(Component)]
pub struct QuestHud;

/// The text of the [`QuestHud`]: its quest's title, or its next goal.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum HudText {
    Title,
    Goal,
}

/// Where the notices go, at the top of the screen.
#[derive(Component, Debug, Clone, Copy)]
struct Notices;

/// The titles of the quests done whose notices wait for room, first
/// first.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct NoticeQueue(pub std::collections::VecDeque<String>);

/// A notice that a quest is done: the seconds it has left.
#[derive(Component, Reflect, Debug, Clone, Copy)]
#[reflect(Component)]
pub struct QuestNotice(pub f32);

/// Where a quest is for the player.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Done,
    Open,
    /// It follows quests not done yet.
    Later,
}

impl Status {
    pub fn of(log: &QuestLog, content: &Content, quest: &Quest) -> Self {
        if log.is_done(quest) {
            Status::Done
        } else if log.is_open(content, quest) {
            Status::Open
        } else {
            Status::Later
        }
    }

    fn label(self) -> &'static str {
        match self {
            Status::Done => "done",
            Status::Open => "open",
            Status::Later => "later",
        }
    }
}

/// The quest the HUD shows: the tracked one while it's open, or else the
/// first open quest, as an index into `Content::quests`.
pub fn hud_quest(log: &QuestLog, content: &Content, tracked: &TrackedQuest) -> Option<usize> {
    let tracked = (tracked.0.as_deref())
        .and_then(|id| content.quest_index(id))
        .filter(|&i| log.is_open(content, &content.quests[i]));
    tracked.or_else(|| log.open(content).next())
}

/// A goal as a line: its text, and how far it is for a goal of more than
/// one.
pub fn goal_line(log: &QuestLog, quest: &Quest, goal: usize) -> String {
    let def = &quest.goals[goal];
    if def.count > 1 {
        format!("{} ({}/{})", def.text, log.progress(quest, goal), def.count)
    } else {
        def.text.clone()
    }
}

/// The first goal of `quest` not met yet.
pub fn next_goal(log: &QuestLog, quest: &Quest) -> Option<usize> {
    (0..quest.goals.len()).find(|&goal| !log.is_met(quest, goal))
}

/// The quests done in `now` that weren't in `before`, in content order.
pub fn newly_done<'a>(
    before: &QuestLog,
    now: &QuestLog,
    content: &'a Content,
) -> impl Iterator<Item = &'a Quest> {
    (content.quests.iter()).filter(|quest| now.is_done(quest) && !before.is_done(quest))
}

/// Keeps the log the server sends, and shows a notice for each quest done
/// since the last one. (The first log a world sends is what the player
/// had: nothing in it is news.)
fn take_quests(
    mut from_server: MessageReader<FromServer>,
    mut quests: ResMut<Quests>,
    content: Res<Content>,
    mut queue: ResMut<NoticeQueue>,
) {
    for FromServer(message) in from_server.read() {
        let ServerMessage::Quests(log) = message else {
            continue;
        };
        if let Some(before) = &quests.0 {
            for quest in newly_done(before, log, &content) {
                queue.0.push_back(quest.title.clone());
            }
        }
        quests.0 = Some(log.clone());
    }
}

/// A new world has no quests until its server says.
fn forget_quests(
    mut commands: Commands,
    mut quests: ResMut<Quests>,
    mut tracked: ResMut<TrackedQuest>,
    mut picked: ResMut<PickedQuest>,
    mut queue: ResMut<NoticeQueue>,
    notices: Query<Entity, With<QuestNotice>>,
) {
    queue.0.clear();
    for notice in &notices {
        commands.entity(notice).despawn();
    }
    quests.set_if_neq(Quests::default());
    tracked.set_if_neq(TrackedQuest::default());
    picked.set_if_neq(PickedQuest::default());
}

fn spawn_notices(mut commands: Commands) {
    commands.spawn((
        Name::new("Quest notices"),
        Notices,
        Node {
            position_type: PositionType::Absolute,
            width: percent(100),
            top: px(24),
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            row_gap: px(6),
            ..default()
        },
        Pickable::IGNORE,
        // Over the screens.
        GlobalZIndex(2),
    ));
}

/// A notice that quest `title` is done.
fn notice(theme: &UiTheme, title: &str) -> impl Bundle {
    (
        QuestNotice(NOTICE_TIME),
        Node {
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            padding: UiRect::axes(px(theme.panel_padding), px(theme.panel_padding / 2.0)),
            border: UiRect::all(px(1)),
            ..default()
        },
        BackgroundColor(theme.panel),
        BorderColor::all(theme.progress),
        Pickable::IGNORE,
        children![
            (
                Text::new("Quest done"),
                theme.text_font(),
                TextColor(theme.text_dim),
                Pickable::IGNORE,
            ),
            (
                Text::new(title),
                theme.title_font(),
                TextColor(theme.text),
                Pickable::IGNORE,
            ),
        ],
    )
}

/// Counts each notice down, takes it away when it's up, and shows those
/// waiting as there's room, [`MAX_NOTICES`] at most.
fn show_notices(
    mut commands: Commands,
    time: Res<Time>,
    theme: Res<UiTheme>,
    mut queue: ResMut<NoticeQueue>,
    mut notices: Query<(Entity, &mut QuestNotice)>,
    roots: Query<Entity, With<Notices>>,
) {
    let mut shown = 0;
    for (entity, mut notice) in &mut notices {
        notice.0 -= time.delta_secs();
        if notice.0 <= 0.0 {
            commands.entity(entity).despawn();
        } else {
            shown += 1;
        }
    }
    let Ok(root) = roots.single() else {
        return;
    };
    while shown < MAX_NOTICES
        && let Some(title) = queue.0.pop_front()
    {
        commands.entity(root).with_child(notice(&theme, &title));
        shown += 1;
    }
}

fn spawn_hud(mut commands: Commands, theme: Res<UiTheme>) {
    let text = |which, font: TextFont, color| {
        (
            which,
            Text::default(),
            font,
            TextColor(color),
            TextShadow {
                offset: Vec2::splat(1.0),
                ..default()
            },
            Pickable::IGNORE,
        )
    };
    commands.spawn((
        Name::new("Quest HUD"),
        QuestHud,
        Node {
            position_type: PositionType::Absolute,
            top: px(16),
            right: px(16),
            max_width: px(HUD_WIDTH),
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::FlexEnd,
            row_gap: px(4),
            display: Display::None,
            ..default()
        },
        Pickable::IGNORE,
        children![
            text(HudText::Title, theme.title_font(), theme.text),
            text(HudText::Goal, theme.text_font(), theme.text),
        ],
    ));
}

/// The HUD shows the tracked quest's title and next goal, or nothing
/// while there's no open quest.
fn show_hud(
    quests: Res<Quests>,
    tracked: Res<TrackedQuest>,
    content: Res<Content>,
    mut huds: Query<&mut Node, With<QuestHud>>,
    mut texts: Query<(&HudText, &mut Text)>,
) {
    if !(quests.is_changed() || tracked.is_changed() || content.is_changed()) {
        return;
    }
    let shown = (quests.0.as_ref()).and_then(|log| {
        let quest = &content.quests[hud_quest(log, &content, &tracked)?];
        let goal = next_goal(log, quest).map(|goal| goal_line(log, quest, goal));
        Some((quest.title.clone(), goal.unwrap_or_default()))
    });
    let display = if shown.is_some() {
        Display::Flex
    } else {
        Display::None
    };
    for mut node in &mut huds {
        node.display = display;
    }
    let (title, goal) = shown.unwrap_or_default();
    for (which, mut text) in &mut texts {
        text.0 = match which {
            HudText::Title => title.clone(),
            HudText::Goal => goal.clone(),
        };
    }
}

pub fn toggle_quest_screen(
    mut commands: Commands,
    keys: Res<ButtonInput<KeyCode>>,
    open: Query<Entity, With<QuestScreen>>,
    screens: Query<(), With<UiScreen>>,
    theme: Res<UiTheme>,
    content: Res<Content>,
    quests: Res<Quests>,
    tracked: Res<TrackedQuest>,
    mut picked: ResMut<PickedQuest>,
) {
    if !keys.just_pressed(KeyCode::KeyJ) {
        return;
    }
    if let Some(screen) = open.iter().next() {
        // Escape may close it this frame too.
        commands.entity(screen).try_despawn();
        return;
    }
    if !screens.is_empty() {
        return;
    }
    // What's picked stays picked; at first, what the HUD shows.
    if picked
        .0
        .as_deref()
        .and_then(|id| content.quest(id))
        .is_none()
    {
        let log = quests.0.clone().unwrap_or_default();
        let first =
            hud_quest(&log, &content, &tracked).or((!content.quests.is_empty()).then_some(0));
        picked.0 = first.map(|i| content.quests[i].id.clone());
    }
    spawn_quest_screen(&mut commands, &theme, &content);
}

/// The quest lines, each with its quests' indices: those that follow
/// fewer quests first (by the longest chain of `after`s before them),
/// then in load order. Lines are in the order of their first quests.
pub fn lines(content: &Content) -> Vec<(&str, Vec<usize>)> {
    let mut order: Vec<usize> = (0..content.quests.len()).collect();
    let depths = depths(content);
    order.sort_by_key(|&i| depths[i]);
    let mut lines: Vec<(&str, Vec<usize>)> = Vec::new();
    for i in order {
        let quest = &content.quests[i];
        match lines.iter_mut().find(|(line, _)| *line == quest.line) {
            Some((_, quests)) => quests.push(i),
            None => lines.push((&quest.line, vec![i])),
        }
    }
    lines
}

/// How long the longest chain of `after`s before each quest is. (Content
/// has no circles of them.)
fn depths(content: &Content) -> Vec<usize> {
    fn depth(i: usize, content: &Content, known: &mut [Option<usize>]) -> usize {
        if let Some(depth) = known[i] {
            return depth;
        }
        let depth = (content.quests[i].after.iter())
            .map(|&after| depth(after, content, known) + 1)
            .max()
            .unwrap_or(0);
        known[i] = Some(depth);
        depth
    }
    let mut known = vec![None; content.quests.len()];
    (0..content.quests.len())
        .map(|i| depth(i, content, &mut known))
        .collect()
}

/// Spawns the quest screen: the list on the left, the quest picked on
/// the right (filled by [`show_details`]).
pub fn spawn_quest_screen(commands: &mut Commands, theme: &UiTheme, content: &Content) {
    commands
        .spawn((
            Name::new("Quests"),
            QuestScreen,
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
                    border: UiRect::all(px(1)),
                    height: px(PANEL_HEIGHT),
                    ..default()
                },
                BackgroundColor(theme.panel),
                BorderColor::all(theme.panel_border),
            ))
            .with_children(|panel| {
                scroll_panel(
                    panel,
                    theme,
                    Node {
                        width: px(LIST_WIDTH),
                        height: px(PANEL_HEIGHT - 2.0 * theme.panel_padding),
                        flex_direction: FlexDirection::Column,
                        row_gap: px(4),
                        ..default()
                    },
                    theme.font_size * 2.0,
                    Name::new("Quest list"),
                    |list| {
                        if content.quests.is_empty() {
                            list.spawn((
                                Text::new("No quests"),
                                theme.text_font(),
                                TextColor(theme.text_dim),
                            ));
                        }
                        for (n, (line, quests)) in lines(content).into_iter().enumerate() {
                            list.spawn((
                                Text::new(line),
                                theme.title_font(),
                                TextColor(theme.text),
                                Node {
                                    margin: UiRect::top(px(if n == 0 { 0.0 } else { 10.0 })),
                                    ..default()
                                },
                            ));
                            for i in quests {
                                list.spawn(quest_row(theme, i, &content.quests[i].title))
                                    .observe(pick_row);
                            }
                        }
                    },
                );
                // Scrolling, for a quest with much to say.
                scroll_panel(
                    panel,
                    theme,
                    Node {
                        width: px(DETAILS_WIDTH),
                        height: px(PANEL_HEIGHT - 2.0 * theme.panel_padding),
                        flex_direction: FlexDirection::Column,
                        row_gap: px(8),
                        ..default()
                    },
                    theme.font_size * 2.0,
                    QuestDetails,
                    |_| {},
                );
            });
        });
}

/// A quest's row in the list: its status, then its title.
fn quest_row(theme: &UiTheme, index: usize, title: &str) -> impl Bundle {
    (
        Name::new(format!("Quest {title}")),
        QuestRow(index),
        Node {
            column_gap: px(8),
            padding: UiRect::axes(px(6), px(3)),
            border: UiRect::all(px(1)),
            ..default()
        },
        BackgroundColor(Color::NONE),
        BorderColor::all(Color::NONE),
        children![
            (
                RowStatus,
                Text::default(),
                theme.text_font(),
                TextColor(theme.text_dim),
                Node {
                    min_width: px(theme.font_size * 3.5),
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

/// A row's status text.
#[derive(Component, Debug, Clone, Copy)]
struct RowStatus;

/// A row's title.
#[derive(Component, Debug, Clone, Copy)]
struct RowTitle;

/// A click on a row picks its quest.
fn pick_row(
    click: On<PointerClick>,
    rows: Query<&QuestRow>,
    content: Res<Content>,
    mut picked: ResMut<PickedQuest>,
) {
    if click.button != PointerButton::Primary {
        return;
    }
    if let Ok(&QuestRow(i)) = rows.get(click.entity)
        && let Some(quest) = content.quests.get(i)
    {
        picked.set_if_neq(PickedQuest(Some(quest.id.clone())));
    }
}

/// Each row shows its quest's status, and the picked one is framed.
fn show_rows(
    quests: Res<Quests>,
    picked: Res<PickedQuest>,
    content: Res<Content>,
    theme: Res<UiTheme>,
    mut rows: Query<(
        Ref<QuestRow>,
        &Children,
        &mut BorderColor,
        &mut BackgroundColor,
    )>,
    mut statuses: Query<(&mut Text, &mut TextColor), With<RowStatus>>,
    mut titles: Query<&mut TextColor, (With<RowTitle>, Without<RowStatus>)>,
) {
    let changed = quests.is_changed() || picked.is_changed();
    if !changed && !rows.iter().any(|(row, ..)| row.is_added()) {
        return;
    }
    let log = quests.0.clone().unwrap_or_default();
    for (row, children, mut border, mut background) in &mut rows {
        if !(changed || row.is_added()) {
            continue;
        }
        let Some(quest) = content.quests.get(row.0) else {
            continue;
        };
        let status = Status::of(&log, &content, quest);
        let is_picked = picked.0.as_deref() == Some(quest.id.as_str());
        *border = BorderColor::all(if is_picked {
            theme.slot_selected
        } else {
            Color::NONE
        });
        background.0 = if is_picked { theme.slot } else { Color::NONE };
        for &child in children {
            if let Ok((mut text, mut color)) = statuses.get_mut(child) {
                text.0 = status.label().into();
                // Done in the colour of progress made.
                color.0 = match status {
                    Status::Done => theme.progress,
                    Status::Open => theme.text,
                    Status::Later => theme.text_dim,
                };
            }
            // Only the open ones stand out.
            if let Ok(mut color) = titles.get_mut(child) {
                color.0 = match status {
                    Status::Open => theme.text,
                    Status::Done | Status::Later => theme.text_dim,
                };
            }
        }
    }
}

/// Fills the right of the screen with the quest picked, as it's opened
/// and whenever what it shows changes.
fn show_details(
    mut commands: Commands,
    quests: Res<Quests>,
    picked: Res<PickedQuest>,
    tracked: Res<TrackedQuest>,
    content: Res<Content>,
    theme: Res<UiTheme>,
    details: Query<(Entity, Ref<QuestDetails>)>,
) {
    let changed = quests.is_changed() || picked.is_changed() || tracked.is_changed();
    for (entity, added) in &details {
        if !(changed || added.is_added()) {
            continue;
        }
        let mut details = commands.entity(entity);
        details.despawn_related::<Children>();
        let Some(i) = picked.0.as_deref().and_then(|id| content.quest_index(id)) else {
            continue;
        };
        let log = quests.0.clone().unwrap_or_default();
        let shown = hud_quest(&log, &content, &tracked);
        details.with_children(|details| {
            quest_details(details, &theme, &content, &log, i, shown == Some(i));
        });
    }
}

/// What the screen says of quest `i`.
fn quest_details(
    details: &mut ChildSpawnerCommands,
    theme: &UiTheme,
    content: &Content,
    log: &QuestLog,
    i: usize,
    on_hud: bool,
) {
    let quest = &content.quests[i];
    let status = Status::of(log, content, quest);
    let dim = |text: String| {
        (
            Text::new(text),
            theme.text_font(),
            TextColor(theme.text_dim),
        )
    };
    details.spawn((
        Text::new(&quest.title),
        theme.title_font(),
        TextColor(theme.text),
    ));
    details.spawn(dim(format!("{} · {}", quest.line, status.label())));
    if !quest.text.is_empty() {
        details.spawn((
            Text::new(&quest.text),
            theme.text_font(),
            TextColor(theme.text),
        ));
    }
    if status == Status::Later {
        let after: Vec<&str> = (quest.after.iter())
            .map(|&a| &content.quests[a])
            .filter(|before| !log.is_done(before))
            .map(|before| before.title.as_str())
            .collect();
        details.spawn(dim(format!("After: {}", after.join(", "))));
    }
    details.spawn((
        Text::new("Goals"),
        theme.title_font(),
        TextColor(theme.text),
    ));
    for goal in 0..quest.goals.len() {
        let met = log.is_met(quest, goal);
        let mark = if met { "[x]" } else { "[ ]" };
        details.spawn((
            Text::new(format!("{mark} {}", goal_line(log, quest, goal))),
            theme.text_font(),
            TextColor(if met { theme.text_dim } else { theme.text }),
        ));
    }
    if !quest.rewards.is_empty() {
        details.spawn((
            Text::new("Rewards"),
            theme.title_font(),
            TextColor(theme.text),
        ));
        details
            .spawn(Node {
                column_gap: px(theme.slot_gap),
                row_gap: px(theme.slot_gap),
                flex_wrap: FlexWrap::Wrap,
                ..default()
            })
            .with_children(|row| {
                for &(item, count) in &quest.rewards {
                    row.spawn(item_slot(
                        theme,
                        ItemSlot {
                            item: Some(item),
                            count,
                            ..default()
                        },
                    ));
                }
            });
    }
    if status == Status::Open {
        if on_hud {
            details.spawn(dim("Shown on the HUD".into()));
        } else {
            details
                .spawn(Node {
                    align_self: AlignSelf::FlexStart,
                    ..default()
                })
                .with_children(|row| {
                    row.spawn((Name::new("Track"), TrackButton, button(theme, "Track")))
                        .observe(track_picked);
                });
        }
    }
}

/// **Track** shows the quest picked on the HUD.
fn track_picked(
    click: On<PointerClick>,
    picked: Res<PickedQuest>,
    mut tracked: ResMut<TrackedQuest>,
) {
    if click.button != PointerButton::Primary {
        return;
    }
    tracked.set_if_neq(TrackedQuest(picked.0.clone()));
}

#[cfg(test)]
mod tests;
