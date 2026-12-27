//! Notices at the top of the screen: a quest done (`quest_screen`), a
//! clue found (`journal`), what a mod's script says (`player:notify`,
//! [`ServerMessage::Notice`]). Anything queues one ([`NoticeQueue`]); each
//! shows for [`NOTICE_TIME`] seconds, [`MAX_NOTICES`] at once at most,
//! the rest waiting their turn. While a menu's open they're beside its
//! frame, not over its title. They're in a column at the top of the
//! screen ([`HudTop`]), which what the player looks at is in too
//! (`looked_at`), under them, so neither covers the other.

use std::collections::VecDeque;

use bevy::prelude::*;

use crate::{
    frame::{BESIDE, Framed},
    net::{FromServer, ReceiveSystems},
    session::GameState,
    ui::UiTheme,
};
use defaria_core::net::ServerMessage;

/// How long a notice shows, in seconds.
pub const NOTICE_TIME: f32 = 4.0;
/// The most notices shown at once; the rest wait their turn.
pub const MAX_NOTICES: usize = 2;
/// The most notices waiting for one from the server to join them: a
/// script that never stops notifying doesn't leave a line of them that
/// lasts for minutes. What the game itself queues always waits.
const MAX_WAITING: usize = 8;

pub struct NoticePlugin;

impl Plugin for NoticePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<NoticeQueue>()
            .register_type::<Notice>()
            .add_message::<FromServer>()
            .add_systems(Startup, spawn_notices)
            // What one world had to say isn't news in the next.
            .add_systems(OnEnter(GameState::Playing), forget_notices)
            .add_systems(OnExit(GameState::Playing), forget_notices)
            .add_systems(PreUpdate, notices_from_the_server.after(ReceiveSystems))
            .add_systems(Update, show_notices)
            // Once a menu has opened or closed.
            .add_systems(PostUpdate, make_way.before(bevy::ui::UiSystems::Prepare));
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

/// The column in the middle of the top of the screen.
#[derive(Component, Debug, Clone, Copy)]
pub struct HudTop;

/// Where the notices go, first in it.
#[derive(Component, Debug, Clone, Copy)]
pub struct Notices;

/// From the window's top to [`HudTop`], and between the things in it.
pub const TOP: f32 = 12.0;
pub const GAP: f32 = 6.0;
/// From the window's side to the notices beside a menu.
const SIDE: f32 = 8.0;

pub fn spawn_notices(mut commands: Commands) {
    let column = Node {
        flex_direction: FlexDirection::Column,
        align_items: AlignItems::Center,
        row_gap: px(GAP),
        ..default()
    };
    commands.spawn((
        Name::new("Top of the HUD"),
        HudTop,
        Node {
            position_type: PositionType::Absolute,
            width: percent(100),
            top: px(TOP),
            ..column.clone()
        },
        Pickable::IGNORE,
        // Over the screens.
        GlobalZIndex(2),
        children![(Name::new("Notices"), Notices, column, Pickable::IGNORE)],
    ));
}

/// The notices are in the middle of the top, or while a menu's open, at the
/// left of its frame.
fn make_way(menus: Query<(), With<Framed>>, mut roots: Query<&mut Node, With<HudTop>>) {
    let (left, width) = if menus.is_empty() {
        (px(0), percent(100))
    } else {
        (px(SIDE), px(BESIDE - 2.0 * SIDE))
    };
    for mut root in &mut roots {
        if root.width != width {
            root.left = left;
            root.width = width;
        }
    }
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

/// Queues what the server's scripts say.
fn notices_from_the_server(
    mut messages: MessageReader<FromServer>,
    mut queue: ResMut<NoticeQueue>,
) {
    for FromServer(message) in messages.read() {
        if let ServerMessage::Notice { heading, title } = message
            && queue.0.len() < MAX_WAITING
        {
            queue.push(heading, title);
        }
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
            border: UiRect::all(px(theme.panel_edge)),
            border_radius: BorderRadius::all(px(theme.panel_radius)),
            ..default()
        },
        BackgroundColor(theme.panel),
        BorderColor::all(theme.slot_selected),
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A menu opening moves the notices out of its frame's way, and closing
    /// it puts them back.
    #[test]
    fn notices_make_way_for_a_menu() {
        let mut app = App::new();
        app.add_systems(Startup, spawn_notices)
            .add_systems(Update, make_way);
        let right = |app: &mut App| {
            app.update();
            let mut roots = app.world_mut().query_filtered::<&Node, With<HudTop>>();
            let root = roots.single(app.world()).unwrap();
            (root.left, root.width)
        };
        let middle = (px(0), percent(100));
        right(&mut app);
        assert_eq!(right(&mut app).1, middle.1);
        let menu = app.world_mut().spawn(Framed).id();
        let (Val::Px(left), Val::Px(width)) = right(&mut app) else {
            panic!("not beside the frame");
        };
        assert!(left + width < BESIDE);
        app.world_mut().despawn(menu);
        assert_eq!(right(&mut app), middle);
    }

    /// What the server's scripts say is queued, only so many waiting;
    /// what the game itself queues still is.
    #[test]
    fn notices_from_the_server_wait_their_turn() {
        let mut app = App::new();
        app.init_resource::<NoticeQueue>()
            .add_message::<FromServer>()
            .add_systems(Update, notices_from_the_server);
        for i in 0..MAX_WAITING + 3 {
            app.world_mut()
                .write_message(FromServer(ServerMessage::Notice {
                    heading: "Signal found".into(),
                    title: format!("Relay {i}"),
                }));
        }
        app.update();
        let mut queue = app.world_mut().resource_mut::<NoticeQueue>();
        assert_eq!(queue.0.len(), MAX_WAITING);
        let first = NoticeText {
            heading: "Signal found".into(),
            title: "Relay 0".into(),
        };
        assert_eq!(queue.0.front(), Some(&first));
        queue.push("Quest done", "First Light");
        assert_eq!(queue.0.len(), MAX_WAITING + 1);
    }
}
