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
    cables::Strung, crosshair::BlockOutlineSystems, fly_camera::FlyCameraSystems, net::FromServer,
    origin::Origin, session::GameState, ui::UiTheme,
};
use defaria_core::{
    content::{BlockBox, Content},
    line_view::{Line, LinePort, LineView},
    net::ServerMessage,
    player::{Eyes, LocalPlayer},
    world::Voxels,
};

/// How far apart the marks along a line are, in blocks, and how fast they
/// go while something moves along it. Two, so that which a conduit is of
/// every other one along a line, whichever way it turns, says where the
/// marks on it are ([`phase`]).
const APART: f32 = 2.0;
const SPEED: f32 = 2.5;
/// How long a mark's arms are.
const ARM: f32 = 0.22;
/// How far from the player marks are drawn, in blocks: further off they're
/// specks.
const MARKS_WITHIN: f32 = 32.0;
/// The most marks along one row of conduits.
const MOST_MARKS: usize = 1000;
/// The most conduits of a straight row that are followed one by one.
const MOST_IN_A_ROW: i64 = 1024;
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

/// How far on from a mark's place the conduit at `start` is: the same along
/// every row that begins there as along the one that ends there, so marks go
/// on from one to the next, where machines side by side make each wire a row
/// of its own.
fn phase(start: IVec3) -> f64 {
    f64::from((start.x ^ start.y ^ start.z) & 1)
}

/// Where marks are along a path from the conduit at `start`, `time` seconds
/// on, and which way it goes there: those within [`MARKS_WITHIN`] of `eye`,
/// however long the path.
fn marks(points: &[Vec3], start: IVec3, eye: Vec3, time: f32, moving: bool) -> Vec<(Vec3, Vec3)> {
    let apart = f64::from(APART);
    let first = match moving {
        true => (f64::from(time) * f64::from(SPEED)).rem_euclid(apart),
        false => apart / 2.0,
    };
    let mut marks = Vec::new();
    // How far along the path each stretch begins.
    let mut before = phase(start);
    for ends in points.windows(2) {
        let length = ends[0].distance(ends[1]);
        let Some(way) = (ends[1] - ends[0]).try_normalize() else {
            continue;
        };
        // The part of it near the eye: either side of where it's nearest.
        let to_eye = eye - ends[0];
        let nearest = to_eye.dot(way);
        let beside = (to_eye - way * nearest).length();
        if beside < MARKS_WITHIN {
            let half = (MARKS_WITHIN * MARKS_WITHIN - beside * beside).sqrt();
            let (from, to) = ((nearest - half).max(0.0), (nearest + half).min(length));
            let mut next = ((before + f64::from(from) - first) / apart).ceil().max(0.0);
            loop {
                let along = (first + next * apart - before) as f32;
                // (One at its end is the next stretch's.)
                if along >= to || along < from || marks.len() > MOST_MARKS {
                    break;
                }
                marks.push((ends[0] + way * along, way));
                next += 1.0;
            }
        }
        before += f64::from(length);
    }
    marks
}

/// Adds `point` to `points`, in place of the last if it only carries it on.
fn add(points: &mut Vec<Vec3>, point: Vec3) {
    if let [.., before, last] = points[..] {
        let (way, on) = (last - before, point - last);
        if way.cross(on).length_squared() < 1e-9 && way.dot(on) >= 0.0 {
            points.pop();
        }
    }
    if points.last() != Some(&point) {
        points.push(point);
    }
}

/// Goes from the end of `points` through the conduits in a straight row from
/// `from` to `to`, where `middle` says the middle of each is: along at the
/// height of the one before, then across to its own, as a wire on the floor
/// goes up a pole at the pole.
fn follow(points: &mut Vec<Vec3>, from: IVec3, to: IVec3, middle: impl Fn(IVec3) -> Vec3) {
    let apart = to.saturating_sub(from);
    let steps = apart.as_i64vec3().abs().max_element();
    let way = apart.signum();
    let along = way.abs().as_vec3();
    if along.element_sum() == 1.0 && steps <= MOST_IN_A_ROW {
        for step in 1..=steps as i32 {
            let next = middle(from + way * step);
            let last = points.last().copied().unwrap_or(next);
            add(points, next * along + last * (Vec3::ONE - along));
            add(points, next);
        }
    } else {
        add(points, middle(to));
    }
}

fn draw_lines(
    origin: Origin,
    time: Res<Time>,
    content: Res<Content>,
    theme: Res<UiTheme>,
    shown: Res<ShownLines>,
    strung: Option<Res<Strung>>,
    voxels: Voxels,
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
    let corner = |pos: IVec3| pos.saturating_sub(origin.offset()).as_vec3();
    // What the conduit at `pos` is made of, its core first.
    let boxes = |pos: IVec3| -> &[BlockBox] {
        let state = voxels.get(pos);
        state.map_or(&[], |state| &content.state(state).collision)
    };
    let middle = |pos: IVec3| {
        let core = boxes(pos).first().unwrap_or(&BlockBox::FULL);
        corner(pos) + (core.min + core.max) / 2.0
    };
    // Along each cable as it hangs, and through the middles of the rest.
    let points = |path: &[IVec3]| -> Vec<Vec3> {
        let cable = |ends: &[IVec3]| {
            let apart = ends[0].saturating_sub(ends[1]).as_vec3();
            let far = apart.abs().max_element() > 1.0;
            let strung = strung.as_ref().filter(|_| far)?;
            strung.between(&content, &origin, ends[0], ends[1])
        };
        let mut points: Vec<Vec3> = path.first().map(|&pos| middle(pos)).into_iter().collect();
        for ends in path.windows(2) {
            match cable(ends) {
                Some(cable) => points.extend(cable),
                None => follow(&mut points, ends[0], ends[1], middle),
            }
        }
        points
    };
    for line in &view.lines {
        draw_line(
            &mut gizmos,
            line,
            color(line.network),
            eye,
            time.elapsed_secs(),
            &points,
        );
        for &pos in &line.trouble {
            let around = (boxes(pos).iter().copied()).reduce(|a, b| BlockBox {
                min: a.min.min(b.min),
                max: a.max.max(b.max),
            });
            let BlockBox { min, max } = around.unwrap_or(BlockBox::FULL);
            gizmos.cube(
                Transform::from_translation(corner(pos) + (min + max) / 2.0)
                    .with_scale(max - min + 0.06),
                theme.missing,
            );
        }
    }
    for port in &view.ports {
        // One nothing's joined to shows only on the sides that are seen, or
        // those of a machine with one on every side would hide it.
        let out = port.face.normal().as_vec3();
        let middle = corner(port.pos) + Vec3::splat(0.5);
        if !port.joined && (eye - middle).dot(out) < 0.5 {
            continue;
        }
        draw_port(&mut gizmos, port, color(port.network), middle);
    }
}

fn draw_line(
    gizmos: &mut Gizmos<LineShapes>,
    line: &Line,
    color: Color,
    eye: Vec3,
    time: f32,
    along: &impl Fn(&[IVec3]) -> Vec<Vec3>,
) {
    let color = match line.moving {
        true => color,
        false => color.with_alpha(STILL),
    };
    for run in &line.runs {
        let mut points = along(&run.path);
        gizmos.linestrip(points.iter().copied(), color);
        let start = match run.way {
            0 => None,
            1.. => run.path.first(),
            _ => {
                points.reverse();
                run.path.last()
            }
        };
        let Some(&start) = start else {
            continue;
        };
        for (tip, way) in marks(&points, start, eye, time, line.moving) {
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
        let marks = |time, moving| marks(&points, IVec3::ZERO, Vec3::ZERO, time, moving);
        // Still ones stay where they are; moving ones go forward.
        let still = [
            (Vec3::X, Vec3::X),
            (Vec3::X * 3.0, Vec3::Z),
            (Vec3::new(3.0, 0.0, 2.0), Vec3::Z),
        ];
        let near = |a: &[(Vec3, Vec3)], b: &[(Vec3, Vec3)]| {
            a.len() == b.len()
                && (a.iter().zip(b)).all(|(a, b)| a.0.distance(b.0) < 1e-4 && a.1 == b.1)
        };
        for time in [0.0, 3.3] {
            let found = marks(time, false);
            assert!(near(&found, &still), "{found:?}");
        }
        assert!(marks(0.2, true)[0].0.x > marks(0.1, true)[0].0.x);
    }

    /// A line lies along wires on the floor and goes up a pole at the pole,
    /// however long the row is.
    #[test]
    fn a_line_follows_what_it_goes_through() {
        let pole = IVec3::new(6, 0, 0);
        let middle = |pos: IVec3| {
            let height = if pos.x == pole.x { 0.5 } else { 0.0625 };
            pos.as_vec3() + Vec3::new(0.5, height, 0.5)
        };
        let line = |path: &[IVec3]| {
            let mut points = vec![middle(path[0])];
            for ends in path.windows(2) {
                follow(&mut points, ends[0], ends[1], middle);
            }
            points
        };
        let (start, up) = (IVec3::ZERO, pole + IVec3::Y * 3);
        let foot = Vec3::new(6.5, 0.0625, 0.5);
        assert_eq!(line(&[start, pole, up]), [middle(start), foot, middle(up)]);
        assert_eq!(line(&[pole, start]).last(), Some(&middle(start)));
        // One that's too long to follow goes straight there.
        let far = IVec3::new(i32::MAX, 0, 0);
        assert_eq!(line(&[start, far]), [middle(start), middle(far)]);
    }

    /// However far a path goes, only what's near the eye takes time.
    #[test]
    fn marks_are_only_near_the_eye() {
        let end = Vec3::X * 2e9;
        let eye = Vec3::new(0.0, 3.0, 0.0);
        let found = marks(&[-end, end], IVec3::ZERO, eye, 0.5, true);
        assert!(found.len() <= 1 + (2.0 * MARKS_WITHIN / APART) as usize);
        assert!(found.iter().all(|(at, _)| at.distance(eye) < 1000.0));
        assert!(marks(&[end, end * 1.1], IVec3::ZERO, eye, 0.5, true).is_empty());
        let found = marks(&[Vec3::ZERO, Vec3::X * 500.0], IVec3::ZERO, eye, 0.0, false);
        assert!((15..=17).contains(&found.len()), "{found:?}");
    }

    /// Where every wire of a row has a machine beside it, each is a row of
    /// its own, and the marks go on from one to the next, round turns too.
    #[test]
    fn marks_go_on_from_one_row_to_the_next() {
        let line = [
            IVec3::new(-2, 5, 3),
            IVec3::new(-1, 5, 3),
            IVec3::new(0, 5, 3),
            IVec3::new(0, 5, 2),
            IVec3::new(0, 4, 2),
            IVec3::new(1, 4, 2),
        ];
        let eye = line[0].as_vec3();
        let mut back = line;
        back.reverse();
        for line in [line, back] {
            let points: Vec<Vec3> = line.iter().map(|pos| pos.as_vec3()).collect();
            for (time, moving) in [(0.0, false), (0.1, true), (0.5, true), (0.9, true)] {
                let whole = marks(&points, line[0], eye, time, moving);
                let each: Vec<_> = (points.windows(2).zip(line))
                    .flat_map(|(ends, start)| marks(ends, start, eye, time, moving))
                    .collect();
                let near = (whole.iter().zip(&each)).all(|(a, b)| a.0.distance(b.0) < 1e-4);
                assert!(near && whole.len() == each.len(), "{whole:?} {each:?}");
                assert!((2..=3).contains(&each.len()), "{each:?}");
            }
        }
    }

    /// Another planet's are forgotten at once.
    #[test]
    fn another_planets_lines_go() {
        let mut app = App::new();
        app.add_message::<FromServer>()
            .init_resource::<ShownLines>()
            .add_systems(Update, hear_of_lines);
        let told = ServerMessage::LineView(Some(default()));
        app.world_mut().write_message(FromServer(told));
        app.update();
        assert!(app.world().resource::<ShownLines>().0.is_some());
        app.world_mut()
            .write_message(FromServer(ServerMessage::ChunksOf { visit: 2 }));
        app.update();
        assert_eq!(*app.world().resource::<ShownLines>(), default());
    }
}
