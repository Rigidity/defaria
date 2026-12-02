//! Notices at the top of the screen: a quest done (`quest_screen`), a
//! clue found (`journal`). Anything queues one ([`NoticeQueue`]); each
//! shows for [`NOTICE_TIME`] seconds, [`MAX_NOTICES`] at once at most,
//! the rest waiting their turn.

use std::collections::VecDeque;

use bevy::prelude::*;

use crate::{session::GameState, ui::UiTheme};

/// How long a notice shows, in seconds.
pub const NOTICE_TIME: f32 = 4.0;
/// The most notices shown at once; the rest wait their turn.
pub const MAX_NOTICES: usize = 2;

pub struct NoticePlugin;

impl Plugin for NoticePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<NoticeQueue>()
            .register_type::<Notice>()
            .add_systems(Startup, spawn_notices)
            // What one world had to say isn't news in the next.
            .add_systems(OnEnter(GameState::Playing), forget_notices)
            .add_systems(OnExit(GameState::Playing), forget_notices)
            .add_systems(Update, show_notices);
    }
}

/// What a notice says: what happened (`Quest done`), and to what.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoticeText {
    pub heading: String,
    pub title: String,
}

/// The notices waiting for room, first first.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct NoticeQueue(pub VecDeque<NoticeText>);

impl NoticeQueue {
    /// Queues a notice of `title`, under `heading`.
    pub fn push(&mut self, heading: &str, title: &str) {
        self.0.push_back(NoticeText {
            heading: heading.to_owned(),
            title: title.to_owned(),
        });
    }
}

/// A notice shown: the seconds it has left.
#[derive(Component, Reflect, Debug, Clone, Copy)]
#[reflect(Component)]
pub struct Notice(pub f32);

/// Where the notices go, at the top of the screen.
#[derive(Component, Debug, Clone, Copy)]
pub struct Notices;

pub fn spawn_notices(mut commands: Commands) {
    commands.spawn((
        Name::new("Notices"),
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

pub fn forget_notices(
    mut commands: Commands,
    mut queue: ResMut<NoticeQueue>,
    notices: Query<Entity, With<Notice>>,
) {
    queue.0.clear();
    for notice in &notices {
        commands.entity(notice).despawn();
    }
}

/// A notice's panel.
fn notice(theme: &UiTheme, text: &NoticeText) -> impl Bundle {
    (
        Notice(NOTICE_TIME),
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
                Text::new(&text.heading),
                theme.text_font(),
                TextColor(theme.text_dim),
                Pickable::IGNORE,
            ),
            (
                Text::new(&text.title),
                theme.title_font(),
                TextColor(theme.text),
                Pickable::IGNORE,
            ),
        ],
    )
}

/// Counts each notice down, takes it away when it's up, and shows those
/// waiting as there's room, [`MAX_NOTICES`] at most.
pub fn show_notices(
    mut commands: Commands,
    time: Res<Time>,
    theme: Res<UiTheme>,
    mut queue: ResMut<NoticeQueue>,
    mut notices: Query<(Entity, &mut Notice)>,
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
        && let Some(text) = queue.0.pop_front()
    {
        commands.entity(root).with_child(notice(&theme, &text));
        shown += 1;
    }
}
