//! The profiler's panel on the HUD, there while its setting's on.

use std::time::Duration;

use bevy::{prelude::*, time::Real};

use super::graph::{self, COLUMNS, HITCH};
use crate::{session::GameState, settings::PlayerSettings, ui::UiTheme};
use defaria_core::profile::{Area, Frame, History, history};

/// How often the graphs and the words change: often enough to follow, and
/// for the words, to be read.
const GRAPH_EVERY: Duration = Duration::from_millis(100);
const WORDS_EVERY: Duration = Duration::from_millis(500);

/// How many of the client's and of the server's are listed, and how many
/// areas of each.
const FRAMES: usize = 3;
const TICKS: usize = 1;
const PARTS: usize = 3;
/// Time not accounted for is said however little else there's room for,
/// when it's this share of a frame.
const TELL_UNKNOWN: f32 = 0.1;

pub struct ViewPlugin;

impl Plugin for ViewPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<ProfilerPanel>()
            .register_type::<Graph>()
            .add_systems(
                Update,
                (
                    show_panel,
                    (draw_graphs, write_lines).run_if(any_with_component::<ProfilerPanel>),
                )
                    .chain()
                    .after(super::record_while_shown)
                    .run_if(resource_exists::<UiTheme>),
            );
    }
}

/// The profiler's panel.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct ProfilerPanel;

/// Whose frames a graph or lines are of.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub enum Graph {
    Client,
    Server,
}

impl Graph {
    fn height(self) -> usize {
        match self {
            Graph::Client => 60,
            Graph::Server => 36,
        }
    }

    fn frames(self, history: &History) -> &std::collections::VecDeque<Frame> {
        match self {
            Graph::Client => &history.frames,
            Graph::Server => &history.ticks,
        }
    }
}

/// How many milliseconds the top of a [`Graph`] is.
#[derive(Component, Debug, Clone, Copy)]
struct TopOf(Graph);

/// One of the lines about a [`Graph`]'s frames, by its place: its two
/// texts are its children.
#[derive(Component, Debug, Clone, Copy)]
struct LineOf(Graph, usize);

fn show_panel(
    mut commands: Commands,
    settings: Res<PlayerSettings>,
    state: Option<Res<State<GameState>>>,
    theme: Res<UiTheme>,
    images: Option<ResMut<Assets<Image>>>,
    panels: Query<Entity, With<ProfilerPanel>>,
) {
    let playing = state.is_some_and(|state| *state.get() == GameState::Playing);
    let show = settings.0.show_profiler && playing;
    if show != panels.is_empty() {
        return;
    }
    if !show {
        for panel in &panels {
            commands.entity(panel).despawn();
        }
        return;
    }
    let Some(mut images) = images else {
        return;
    };
    let text = |words: &str, color| (Text::new(words), theme.text_font(), TextColor(color));
    commands
        .spawn((
            Name::new("Frame profiler"),
            ProfilerPanel,
            Node {
                position_type: PositionType::Absolute,
                top: px(theme.slot_gap * 2.0),
                left: px(theme.slot_gap * 2.0),
                flex_direction: FlexDirection::Column,
                padding: UiRect::all(px(10)),
                row_gap: px(2),
                border_radius: BorderRadius::all(px(theme.row_radius)),
                ..default()
            },
            BackgroundColor(theme.panel),
            // Under the menus.
            GlobalZIndex(-1),
            Pickable::IGNORE,
        ))
        .with_children(|panel| {
            for of in [Graph::Client, Graph::Server] {
                let (title, beside) = match of {
                    Graph::Client => ("Frames", "Save it in Settings"),
                    Graph::Server => ("Server's ticks", ""),
                };
                let title = format!("{title}, last {} s", graph::SECONDS);
                panel.spawn(row(0.0)).with_children(|row| {
                    row.spawn(text(&title, theme.text));
                    row.spawn(text(beside, theme.text_dim));
                });
                panel
                    .spawn((
                        of,
                        ImageNode::new(images.add(graph::image(of.height()))),
                        Node {
                            width: px(COLUMNS as f32),
                            height: px(of.height() as f32),
                            ..default()
                        },
                        BackgroundColor(theme.field),
                        Pickable::IGNORE,
                    ))
                    .with_child((
                        TopOf(of),
                        text("", theme.text_dim),
                        Node {
                            position_type: PositionType::Absolute,
                            top: px(0),
                            padding: UiRect::horizontal(px(4)),
                            ..default()
                        },
                        // Over the columns behind it.
                        BackgroundColor(theme.pod.with_alpha(1.0)),
                    ));
                for place in 0..lines_of(of) {
                    panel
                        .spawn((
                            LineOf(of, place),
                            Node {
                                display: Display::None,
                                ..row(0.0)
                            },
                        ))
                        .with_children(|row| {
                            row.spawn(text("", theme.text));
                            row.spawn(text("", theme.text_dim));
                        });
                }
            }
        });
}

/// A line's two texts, at either end, `inset` from the left.
fn row(inset: f32) -> Node {
    Node {
        justify_content: JustifyContent::SpaceBetween,
        column_gap: px(8),
        padding: UiRect::left(px(inset)),
        ..default()
    }
}

fn lines_of(of: Graph) -> usize {
    let frames = match of {
        Graph::Client => FRAMES,
        Graph::Server => TICKS,
    };
    // One more part, for time that isn't accounted for.
    1 + frames * (1 + PARTS + 1)
}

fn draw_graphs(
    time: Res<Time<Real>>,
    mut since: Local<Option<Duration>>,
    theme: Res<UiTheme>,
    mut images: ResMut<Assets<Image>>,
    graphs: Query<(&Graph, &ImageNode)>,
    mut tops: Query<(&TopOf, &mut Text)>,
) {
    if !due(&mut since, time.elapsed(), GRAPH_EVERY) {
        return;
    }
    for (&of, node) in &graphs {
        let columns = {
            let history = history();
            graph::columns(of.frames(&history).iter(), history.now())
        };
        let top = graph::top(&columns);
        if let Some(mut image) = images.get_mut(&node.image) {
            image.data = Some(graph::paint(&columns, of.height(), top, &theme));
        }
        for (_, mut text) in tops.iter_mut().filter(|(top_of, _)| top_of.0 == of) {
            text.set_if_neq(Text(format!("{top} ms")));
        }
    }
}

/// Whether it's `every` since the last time it was, or
/// it's the first time.
fn due(last: &mut Option<Duration>, now: Duration, every: Duration) -> bool {
    let due = last.is_none_or(|last| now.saturating_sub(last) >= every);
    if due {
        *last = Some(now);
    }
    due
}

/// A line of the panel.
#[derive(Debug, Clone, PartialEq)]
struct Line {
    left: String,
    right: String,
    kind: LineKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LineKind {
    /// How it's going now.
    Now,
    Frame,
    /// A frame slow enough to be seen.
    Hitch,
    /// What some of the frame over it went on.
    Part,
}

/// What's said of `frames`: how they've been in the last second, then the
/// `count` slowest and what each went on.
fn lines(frames: &std::collections::VecDeque<Frame>, now: u64, count: usize) -> Vec<Line> {
    const SECOND: u64 = 1_000_000_000;
    let ago = |seconds: u64| now.saturating_sub(seconds * SECOND);
    let recent: Vec<&Frame> = (frames.iter().rev())
        .take_while(|frame| frame.at >= ago(1))
        .collect();
    // The middle one, which a slow frame among them doesn't move.
    let middle = |of: &dyn Fn(&Frame) -> Option<f32>| -> Option<f32> {
        let mut of: Vec<f32> = recent.iter().filter_map(|frame| of(frame)).collect();
        of.sort_by(f32::total_cmp);
        of.get(of.len() / 2).copied()
    };
    let gpu = |ms: Option<f32>| ms.map(|ms| format!("GPU {ms:.1} ms")).unwrap_or_default();
    let usual = middle(&|frame| Some(frame.ms));
    let mut lines = vec![Line {
        left: usual.map_or_else(
            || "Usually -".to_owned(),
            |ms| format!("Usually {ms:.1} ms"),
        ),
        right: gpu(middle(&|frame| frame.gpu)),
        kind: LineKind::Now,
    }];
    for frame in History::slowest(frames, ago(graph::SECONDS), count) {
        let seconds = now.saturating_sub(frame.at) / SECOND;
        let when = format!("{seconds} s ago");
        let right = match gpu(frame.gpu) {
            gpu if gpu.is_empty() => when,
            gpu => format!("{gpu}, {when}"),
        };
        lines.push(Line {
            left: format!("{:.1} ms", frame.ms),
            right,
            kind: if frame.ms >= HITCH {
                LineKind::Hitch
            } else {
                LineKind::Frame
            },
        });
        let areas = frame.areas();
        let (told, rest) = areas.split_at(areas.len().min(PARTS));
        let unknown = (rest.iter())
            .filter(|(area, ms)| *area == Area::Unknown && *ms >= frame.ms * TELL_UNKNOWN);
        lines.extend(told.iter().chain(unknown).map(|(area, ms)| Line {
            left: area.name().to_owned(),
            right: format!("{ms:.1}"),
            kind: LineKind::Part,
        }));
    }
    lines
}

fn write_lines(
    time: Res<Time<Real>>,
    mut since: Local<Option<Duration>>,
    theme: Res<UiTheme>,
    mut rows: Query<(&LineOf, &mut Node, &Children)>,
    mut texts: Query<(&mut Text, &mut TextColor)>,
) {
    let [client, server] = {
        let history = history();
        // Nothing to say till a frame has ended, and then at once.
        if history.frames.is_empty() || !due(&mut since, time.elapsed(), WORDS_EVERY) {
            return;
        }
        let now = history.now();
        [
            lines(&history.frames, now, FRAMES),
            lines(&history.ticks, now, TICKS),
        ]
    };
    for (&LineOf(of, place), mut node, children) in &mut rows {
        let lines = match of {
            Graph::Client => &client,
            Graph::Server => &server,
        };
        let line = lines.get(place);
        let wanted = match line {
            Some(line) => Node {
                margin: UiRect::top(px(match line.kind {
                    LineKind::Frame | LineKind::Hitch => 4,
                    LineKind::Now | LineKind::Part => 0,
                })),
                ..row(match line.kind {
                    LineKind::Part => 12.0,
                    LineKind::Now | LineKind::Frame | LineKind::Hitch => 0.0,
                })
            },
            None => Node {
                display: Display::None,
                ..row(0.0)
            },
        };
        node.set_if_neq(wanted);
        let Some(line) = line else {
            continue;
        };
        let left = match line.kind {
            LineKind::Now | LineKind::Frame => theme.text,
            LineKind::Hitch => theme.missing,
            LineKind::Part => theme.text_dim,
        };
        for (child, (words, color)) in
            (children.iter()).zip([(&line.left, left), (&line.right, theme.text_dim)])
        {
            if let Ok((mut text, mut shown)) = texts.get_mut(child) {
                if text.0 != *words {
                    text.0.clone_from(words);
                }
                shown.set_if_neq(TextColor(color));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: u64 = 1_000_000_000;

    /// The slowest first, with how long ago, the GPU's time once it's known
    /// and what it went on, time that isn't accounted for among it.
    #[test]
    fn the_slowest_frames_say_what_they_went_on() {
        let slow = Frame::told(
            90 * SECOND,
            Some(3.25),
            &[
                (Area::Meshing, 20.0),
                (Area::Fluids, 9.0),
                (Area::Interface, 7.0),
                (Area::Player, 6.0),
                (Area::Unknown, 5.0),
            ],
        );
        let quick = Frame::told(99 * SECOND + SECOND / 2, None, &[(Area::Drawing, 4.0)]);
        let old = Frame::told(10 * SECOND, None, &[(Area::Drawing, 400.0)]);
        // Too little of it unknown to say.
        let known = Frame::told(
            98 * SECOND,
            None,
            &[
                (Area::Meshing, 10.0),
                (Area::Fluids, 9.0),
                (Area::Interface, 8.0),
                (Area::Unknown, 1.0),
            ],
        );
        let lines = lines(&[old, slow, known, quick].into(), 100 * SECOND, 3);
        let said: Vec<_> = (lines.iter())
            .map(|line| (line.left.as_str(), line.right.as_str(), line.kind))
            .collect();
        use LineKind::{Frame as Quick, Hitch, Now, Part};
        assert_eq!(
            said,
            [
                ("Usually 4.0 ms", "", Now),
                ("47.0 ms", "GPU 3.2 ms, 10 s ago", Hitch),
                ("Terrain meshing", "20.0", Part),
                ("Fluids", "9.0", Part),
                ("Interface", "7.0", Part),
                ("Not accounted for", "5.0", Part),
                ("28.0 ms", "2 s ago", Quick),
                ("Terrain meshing", "10.0", Part),
                ("Fluids", "9.0", Part),
                ("Interface", "8.0", Part),
                ("4.0 ms", "0 s ago", Quick),
                ("Drawing", "4.0", Part),
            ]
        );
    }

    #[test]
    fn nothing_yet_says_so() {
        let lines = lines(&default(), 5, 3);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].left, "Usually -");
    }

    /// The panel's there only while it's on, in a world.
    #[test]
    fn the_panel_follows_its_setting() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::state::app::StatesPlugin))
            .init_resource::<UiTheme>()
            .init_resource::<PlayerSettings>()
            .init_resource::<Assets<Image>>()
            .insert_state(GameState::Menu)
            .add_plugins(ViewPlugin);
        let shown = |app: &mut App, on: bool, state: GameState| {
            app.world_mut()
                .resource_mut::<PlayerSettings>()
                .0
                .show_profiler = on;
            app.insert_state(state);
            app.update();
            let mut panels = app.world_mut().query::<&ProfilerPanel>();
            panels.iter(app.world()).count()
        };
        assert_eq!(shown(&mut app, false, GameState::Playing), 0);
        assert_eq!(shown(&mut app, true, GameState::Playing), 1);
        assert_eq!(shown(&mut app, true, GameState::Playing), 1);
        assert_eq!(shown(&mut app, true, GameState::Menu), 0);
        assert_eq!(shown(&mut app, true, GameState::Playing), 1);
        assert_eq!(shown(&mut app, false, GameState::Playing), 0);
    }
}
