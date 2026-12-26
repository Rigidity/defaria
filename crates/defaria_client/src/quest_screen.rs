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
    frame::{FrameTitle, RIGHT_COLUMNS, columns_width, dim_label, frame, frame_root},
    input::actions::Actions,
    map::minimap,
    net::FromServer,
    notice::NoticeQueue,
    readouts::HudCorner,
    session::GameState,
    ui::{
        ItemSlot, Mark, PickRow, Prominent, UiScreen, UiTheme, button, item_slot, mark, pick_row,
        row::{ROW_GAP, ROW_HEIGHT},
        scroll_panel, typing,
    },
};
use defaria_core::{
    content::{Content, Quest},
    net::ServerMessage,
    quest::QuestLog,
    settings::Action,
};

pub struct QuestScreenPlugin;

impl Plugin for QuestScreenPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Quests>()
            .init_resource::<TrackedQuest>()
            .init_resource::<PickedQuest>()
            .register_type::<QuestScreen>()
            .register_type::<QuestRow>()
            .register_type::<QuestHud>()
            // Under the lines others add to the corner in `Startup`.
            .add_systems(PostStartup, spawn_hud)
            // Left, and again on entering: a world joined has its own.
            .add_systems(OnEnter(GameState::Playing), forget_quests)
            .add_systems(OnExit(GameState::Playing), forget_quests)
            .add_systems(
                Update,
                (
                    take_quests,
                    toggle_quest_screen.run_if(not(typing)),
                    (show_rows, show_details, show_hud),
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

/// Where the quest picked is shown on the screen, and under it, where it's
/// tracked from.
#[derive(Component, Debug, Clone, Copy)]
struct QuestDetails;
#[derive(Component, Debug, Clone, Copy)]
struct QuestFooter;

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

    /// The circle at its row's start, and by a goal.
    fn mark(self) -> Mark {
        match self {
            Status::Done => Mark::Done,
            Status::Open => Mark::Open,
            Status::Later => Mark::Later,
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
                queue.push("Quest done", &quest.title);
            }
        }
        quests.0 = Some(log.clone());
    }
}

/// A new world has no quests until its server says.
fn forget_quests(
    mut quests: ResMut<Quests>,
    mut tracked: ResMut<TrackedQuest>,
    mut picked: ResMut<PickedQuest>,
) {
    quests.set_if_neq(Quests::default());
    tracked.set_if_neq(TrackedQuest::default());
    picked.set_if_neq(PickedQuest::default());
}

fn spawn_hud(mut commands: Commands, theme: Res<UiTheme>, corner: Single<Entity, With<HudCorner>>) {
    let text = |which, font: TextFont, color| {
        (
            which,
            Text::default(),
            font,
            TextColor(color),
            Pickable::IGNORE,
        )
    };
    commands.spawn((
        Name::new("Quest HUD"),
        QuestHud,
        ChildOf(*corner),
        Node {
            margin: UiRect::top(px(8)),
            // As the minimap over it, clear of the menus' frame.
            width: px(minimap::ACROSS),
            padding: UiRect::axes(px(12), px(8)),
            flex_direction: FlexDirection::Column,
            row_gap: px(4),
            border_radius: BorderRadius::all(px(theme.row_radius)),
            display: Display::None,
            ..default()
        },
        BackgroundColor(theme.pod),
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
    actions: Actions,
    open: Query<Entity, With<QuestScreen>>,
    screens: Query<(), With<UiScreen>>,
    theme: Res<UiTheme>,
    content: Res<Content>,
    quests: Res<Quests>,
    tracked: Res<TrackedQuest>,
    mut picked: ResMut<PickedQuest>,
) {
    if !actions.just_pressed(Action::Quests) {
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
    let key = actions.binding(Action::Quests).label();
    spawn_quest_screen(&mut commands, &theme, &content, key);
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
/// the right (filled by [`show_details`]). `key` closes it, as its frame
/// says.
pub fn spawn_quest_screen(
    commands: &mut Commands,
    theme: &UiTheme,
    content: &Content,
    key: String,
) {
    let title = FrameTitle {
        name: "Quests".into(),
        close: key,
        ..default()
    };
    let list = |half: &mut ChildSpawnerCommands| {
        let list = Node {
            flex_direction: FlexDirection::Column,
            flex_grow: 1.0,
            height: percent(100),
            row_gap: px(ROW_GAP),
            ..default()
        };
        let line = ROW_HEIGHT + ROW_GAP;
        scroll_panel(half, theme, list, line, Name::new("Quest list"), |list| {
            if content.quests.is_empty() {
                list.spawn(dim_label(theme, "No quests"));
            }
            for (n, (line, quests)) in lines(content).into_iter().enumerate() {
                list.spawn(list_heading(theme, line, n == 0));
                for i in quests {
                    list.spawn((QuestRow(i), pick_row(theme)))
                        .insert(Name::new(format!("Quest {}", content.quests[i].title)))
                        .with_children(|row| {
                            row.spawn(mark(Mark::None));
                            row.spawn((RowTitle, dim_label(theme, &content.quests[i].title)));
                        })
                        .observe(pick_quest);
                }
            }
        });
    };
    let details = |half: &mut ChildSpawnerCommands| {
        // Scrolling, for a quest with much to say.
        let node = Node {
            flex_direction: FlexDirection::Column,
            width: px(columns_width(theme, RIGHT_COLUMNS)
                - theme.scrollbar_gap
                - theme.scrollbar_width),
            height: percent(100),
            row_gap: px(8),
            ..default()
        };
        scroll_panel(
            half,
            theme,
            node,
            theme.font_size * 2.0,
            QuestDetails,
            |_| {},
        );
        half.spawn((
            QuestFooter,
            Node {
                height: px(40),
                flex_shrink: 0.0,
                justify_content: JustifyContent::FlexEnd,
                align_items: AlignItems::Center,
                ..default()
            },
        ));
    };
    (commands.spawn((
        Name::new("Quests"),
        QuestScreen,
        DespawnOnExit(GameState::Playing),
        frame_root(theme),
    )))
    .with_children(|root| frame(root, theme, title, (), list, details));
}

/// The heading over some of a list's rows.
pub fn list_heading(theme: &UiTheme, text: &str, first: bool) -> impl Bundle {
    (
        Text::new(text),
        theme.title_font(),
        TextColor(theme.text),
        Node {
            margin: UiRect::top(px(if first { 0.0 } else { 10.0 })),
            ..default()
        },
        Pickable::IGNORE,
    )
}

/// A row's title.
#[derive(Component, Debug, Clone, Copy)]
struct RowTitle;

/// A click on a row picks its quest.
fn pick_quest(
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

/// Each row's mark says its quest's status, and the picked one is marked.
fn show_rows(
    quests: Res<Quests>,
    picked: Res<PickedQuest>,
    content: Res<Content>,
    theme: Res<UiTheme>,
    mut rows: Query<(Ref<QuestRow>, &Children, &mut PickRow)>,
    mut marks: Query<&mut Mark>,
    mut titles: Query<&mut TextColor, With<RowTitle>>,
) {
    let changed = quests.is_changed() || picked.is_changed();
    if !changed && !rows.iter().any(|(row, ..)| row.is_added()) {
        return;
    }
    let log = quests.0.clone().unwrap_or_default();
    for (row, children, mut pick) in &mut rows {
        let Some(quest) = content.quests.get(row.0) else {
            continue;
        };
        let status = Status::of(&log, &content, quest);
        let is_picked = picked.0.as_deref() == Some(quest.id.as_str());
        pick.set_if_neq(PickRow { picked: is_picked });
        // Only the open ones stand out.
        let color = match status {
            Status::Open => theme.text,
            Status::Done | Status::Later => theme.text_dim,
        };
        for &child in children {
            if let Ok(mut mark) = marks.get_mut(child) {
                mark.set_if_neq(status.mark());
            }
            if let Ok(mut title) = titles.get_mut(child) {
                title.set_if_neq(TextColor(color));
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
    footers: Query<Entity, With<QuestFooter>>,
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
        details.with_children(|details| {
            quest_details(details, &theme, &content, &log, i);
        });
        let shown = hud_quest(&log, &content, &tracked) == Some(i);
        let open = log.is_open(&content, &content.quests[i]);
        for footer in &footers {
            let mut footer = commands.entity(footer);
            footer.despawn_related::<Children>();
            footer.with_children(|footer| match (open, shown) {
                (true, true) => {
                    footer.spawn(dim_label(&theme, "Shown under the minimap"));
                }
                (true, false) => {
                    footer
                        .spawn((
                            Name::new("Track"),
                            TrackButton,
                            Prominent,
                            button(&theme, "Track"),
                        ))
                        .observe(track_picked);
                }
                (false, _) => {}
            });
        }
    }
}

/// What the screen says of quest `i`.
fn quest_details(
    details: &mut ChildSpawnerCommands,
    theme: &UiTheme,
    content: &Content,
    log: &QuestLog,
    i: usize,
) {
    let quest = &content.quests[i];
    let status = Status::of(log, content, quest);
    details.spawn((
        Text::new(&quest.title),
        theme.title_font(),
        TextColor(theme.text),
    ));
    let line = format!("{} · {}", quest.line, status.label());
    details.spawn(dim_label(theme, line));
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
        details.spawn(dim_label(theme, format!("After: {}", after.join(", "))));
    }
    details.spawn(list_heading(theme, "Goals", false));
    for (goal, def) in quest.goals.iter().enumerate() {
        let met = log.is_met(quest, goal);
        let color = if met { theme.text_dim } else { theme.text };
        details
            .spawn(Node {
                column_gap: px(10),
                align_items: AlignItems::Center,
                ..default()
            })
            .with_children(|row| {
                row.spawn(mark(if met { Mark::Done } else { Mark::Open }));
                row.spawn((
                    Text::new(&def.text),
                    theme.text_font(),
                    TextColor(color),
                    Node {
                        flex_grow: 1.0,
                        flex_basis: px(0),
                        ..default()
                    },
                ));
                if def.count > 1 {
                    let so_far = format!("{} of {}", log.progress(quest, goal), def.count);
                    row.spawn(dim_label(theme, so_far));
                }
            });
    }
    if !quest.rewards.is_empty() {
        details.spawn(list_heading(theme, "Rewards", false));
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
