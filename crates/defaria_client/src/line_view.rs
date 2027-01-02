//! The lines on what the player looks at while they hold a wrench, or a
//! conduit to build with ([`LineView`]), drawn over the world in each
//! network's own colour: marks go along them the way things go, moving
//! while something does; each machine's ports are squares on its faces,
//! with an arrow in or out; and where a line's full, or something's stuck
//! in it, is boxed.

use bevy::{
    gizmos::config::{GizmoConfig, GizmoConfigGroup, GizmoLineConfig},
    prelude::*,
};

use crate::{
    crosshair::BlockOutlineSystems, fly_camera::FlyCameraSystems, net::FromServer, origin::Origin,
    session::GameState, ui::UiTheme,
};
use defaria_core::{
    content::Content,
    line_view::{Line, LinePort, LineView},
    net::ServerMessage,
    player::{Eyes, LocalPlayer},
};

/// How far apart the marks along a line are, in blocks, and how fast they
/// go while something moves along it.
const APART: f32 = 2.0;
const SPEED: f32 = 2.5;
/// How long a mark's arms are.
const ARM: f32 = 0.22;
/// How far from the player marks are drawn, in blocks: further off they're
/// specks.
const MARKS_WITHIN: f32 = 32.0;
/// How wide a port's square is, and how long its arrow.
const PORT: f32 = 0.5;
const ARROW: f32 = 0.45;
/// How see-through a line with nothing moving is, and a port nothing's
/// joined to.
const STILL: f32 = 0.55;

pub struct LineViewPlugin;

impl Plugin for LineViewPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ShownLines>()
            .insert_gizmo_config(
                LineShapes,
                GizmoConfig {
                    line: GizmoLineConfig {
                        width: 4.0,
                        joints: GizmoLineJoint::Round(4),
                        ..default()
                    },
                    // Seen through what's in front: most lines are behind
                    // or under something.
                    depth_bias: -1.0,
                    ..default()
                },
            )
            .add_systems(OnExit(GameState::Playing), forget)
            .add_systems(
                Update,
                (hear_of_lines, draw_lines)
                    .chain()
                    .in_set(BlockOutlineSystems)
                    .after(FlyCameraSystems),
            );
    }
}

/// The lines' gizmos.
#[derive(Reflect, GizmoConfigGroup, Debug, Clone, Copy, Default)]
pub struct LineShapes;

/// The lines shown now.
#[derive(Resource, Debug, Default, PartialEq)]
pub struct ShownLines(pub Option<LineView>);

fn forget(mut shown: ResMut<ShownLines>) {
    shown.0 = None;
}

fn hear_of_lines(mut messages: MessageReader<FromServer>, mut shown: ResMut<ShownLines>) {
    for FromServer(message) in messages.read() {
        match message {
            ServerMessage::LineView(view) => shown.0.clone_from(view),
            ServerMessage::ChunksOf { .. } => shown.0 = None,
            _ => {}
        }
    }
}

/// Where marks go along a path of this length, `time` seconds on.
fn marks(length: f32, time: f32, moving: bool) -> impl Iterator<Item = f32> {
    let first = match moving {
        true => (time * SPEED).rem_euclid(APART),
        false => APART / 2.0,
    };
    (0..)
        .map(move |i| first + i as f32 * APART)
        .take_while(move |&at| at <= length)
}

/// Where `along` a path is, and which way it goes there.
fn at(points: &[Vec3], along: f32) -> Option<(Vec3, Vec3)> {
    let mut left = along;
    for ends in points.windows(2) {
        let length = ends[0].distance(ends[1]);
        if left <= length && length > 0.0 {
            let way = (ends[1] - ends[0]) / length;
            return Some((ends[0] + way * left, way));
        }
        left -= length;
    }
    None
}

fn draw_lines(
    origin: Origin,
    time: Res<Time>,
    content: Res<Content>,
    theme: Res<UiTheme>,
    shown: Res<ShownLines>,
    eyes: Option<Single<Eyes, With<LocalPlayer>>>,
    mut gizmos: Gizmos<LineShapes>,
) {
    let (Some(view), Some(eyes)) = (&shown.0, eyes) else {
        return;
    };
    let eye = origin.local(eyes.transform().translation);
    let color = |network: usize| {
        (content.networks.get(network))
            .and_then(|n| n.color)
            .unwrap_or(theme.text)
    };
    let middle = |pos: IVec3| (pos - origin.offset()).as_vec3() + Vec3::splat(0.5);
    for line in &view.lines {
        draw_line(
            &mut gizmos,
            line,
            color(line.network),
            eye,
            time.elapsed_secs(),
            &middle,
        );
        for &pos in &line.trouble {
            gizmos.cube(
                Transform::from_translation(middle(pos)).with_scale(Vec3::splat(1.04)),
                theme.missing,
            );
        }
    }
    for port in &view.ports {
        draw_port(&mut gizmos, port, color(port.network), middle(port.pos));
    }
}

fn draw_line(
    gizmos: &mut Gizmos<LineShapes>,
    line: &Line,
    color: Color,
    eye: Vec3,
    time: f32,
    middle: &impl Fn(IVec3) -> Vec3,
) {
    let color = match line.moving {
        true => color,
        false => color.with_alpha(STILL),
    };
    for run in &line.runs {
        let mut points: Vec<Vec3> = run.path.iter().map(|&pos| middle(pos)).collect();
        gizmos.linestrip(points.iter().copied(), color);
        if run.way == 0 {
            continue;
        }
        if run.way < 0 {
            points.reverse();
        }
        let length = points
            .windows(2)
            .map(|ends| ends[0].distance(ends[1]))
            .sum();
        for mark in marks(length, time, line.moving) {
            let Some((tip, way)) = at(&points, mark) else {
                continue;
            };
            if tip.distance(eye) > MARKS_WITHIN {
                continue;
            }
            arrowhead(gizmos, tip, way, eye, color);
        }
    }
}

/// Two arms back from `tip`, flat toward the eye.
fn arrowhead(gizmos: &mut Gizmos<LineShapes>, tip: Vec3, way: Vec3, eye: Vec3, color: Color) {
    let across = way
        .cross(eye - tip)
        .normalize_or(way.any_orthonormal_vector());
    let arm = |side: f32| tip - way * ARM + across * side * ARM;
    gizmos.linestrip([arm(1.0), tip, arm(-1.0)], color);
}

fn draw_port(gizmos: &mut Gizmos<LineShapes>, port: &LinePort, color: Color, middle: Vec3) {
    let out = port.face.normal().as_vec3();
    let (u, v) = out.any_orthonormal_pair();
    // Just off the face.
    let face = middle + out * 0.52;
    let color = match port.joined {
        true => color,
        false => color.with_alpha(STILL),
    };
    let corner = |a: f32, b: f32| face + (u * a + v * b) * PORT / 2.0;
    let corners = [
        (1.0, 1.0),
        (1.0, -1.0),
        (-1.0, -1.0),
        (-1.0, 1.0),
        (1.0, 1.0),
    ];
    gizmos.linestrip(corners.map(|(a, b)| corner(a, b)), color);
    let mut arrow = |from: Vec3, to: Vec3| {
        gizmos.line(from, to, color);
        let way = (to - from).normalize_or(out);
        for side in [u, v] {
            let arm = |way_out: f32| to - way * ARM * 0.6 + side * way_out * ARM * 0.6;
            gizmos.linestrip([arm(1.0), to, arm(-1.0)], color);
        }
    };
    let far = face + out * ARROW;
    if port.role.takes() {
        arrow(far, face);
    }
    if port.role.gives() {
        arrow(face, far);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_go_along_the_path_and_round_its_turns() {
        let points = [Vec3::ZERO, Vec3::X * 3.0, Vec3::new(3.0, 0.0, 4.0)];
        assert_eq!(at(&points, 1.0), Some((Vec3::X, Vec3::X)));
        assert_eq!(at(&points, 5.0), Some((Vec3::new(3.0, 0.0, 2.0), Vec3::Z)));
        assert_eq!(at(&points, 8.0), None);
        // Still ones stay where they are; moving ones go forward.
        let still = |time| marks(7.0, time, false).collect::<Vec<_>>();
        assert_eq!(still(0.0), still(3.3));
        let first = |time| marks(7.0, time, true).next().unwrap();
        assert!(first(0.2) > first(0.1));
    }
}
